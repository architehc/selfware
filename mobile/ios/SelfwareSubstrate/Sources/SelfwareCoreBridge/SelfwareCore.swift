import CSelfwareMobileABI
import Foundation
import Security

// MARK: - C-ABI Enumerations

/// Matches `SW_MOBILE_PRIVACY_*` in `crates/selfware-mobile/include/selfware_mobile.h`.
public enum PrivacyMode: UInt8, Codable, CaseIterable, Sendable, Equatable {
    /// Air-gapped on-device execution only (0 cloud bytes, 0 LAN bytes).
    case sovereignDeviceOnly = 0
    /// Optional local RFC-1918 mTLS pairing with a user-owned Selfware desktop node.
    case allowPrivateLanPairing = 1

    public var displayName: String {
        switch self {
        case .sovereignDeviceOnly:
            return "Sovereign Device Only (Air-Gap)"
        case .allowPrivateLanPairing:
            return "Private LAN Pairing (Local mTLS)"
        }
    }
}

/// Mobile KV-cache quantization mode (default `RotatedQ4_0`, 4-bit normalized Sylvester FWHT).
public enum KvPrecision: UInt8, Codable, CaseIterable, Sendable, Equatable {
    case auto = 0
    case rotatedQ4_0 = 1
    case q8_0 = 2
    case f16 = 3

    public var label: String {
        switch self {
        case .auto:
            return "Auto (RotatedQ4_0 Preferred)"
        case .rotatedQ4_0:
            return "RotatedQ4_0 (4-bit FWHT)"
        case .q8_0:
            return "Q8_0 (8-bit)"
        case .f16:
            return "F16 (16-bit)"
        }
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        if let raw = try? container.decode(UInt8.self), let mode = KvPrecision(rawValue: raw) {
            self = mode
            return
        }
        if let text = try? container.decode(String.self) {
            switch text.lowercased() {
            case "auto": self = .auto
            case "rotatedq4_0", "rotated_q4_0", "q4_0": self = .rotatedQ4_0
            case "q8_0", "q8": self = .q8_0
            case "f16", "fp16": self = .f16
            default: self = .rotatedQ4_0
            }
            return
        }
        self = .rotatedQ4_0
    }
}

/// Matches `SW_MOBILE_EVENT_*` in `sw_mobile_on_lifecycle_event(SwMobileHandle* handle, uint32_t event_code)`.
public enum MobileLifecycleEvent: UInt8, Sendable, Equatable {
    case foreground = 0
    case background = 1
    case memoryWarning = 2
    case thermalChange = 3
}

/// Host thermal state levels mapped from `ProcessInfo.ThermalState`.
public enum MobileThermalLevel: UInt8, Sendable, Equatable, CaseIterable {
    case nominal = 0
    case fair = 1
    case serious = 2
    case critical = 3

    public var label: String {
        switch self {
        case .nominal: return "Nominal"
        case .fair: return "Fair"
        case .serious: return "Serious"
        case .critical: return "Critical"
        }
    }
}

// MARK: - Errors

public enum SelfwareCoreError: Error, LocalizedError, Equatable {
    case keychainFailure(OSStatus)
    case invalidVaultKeyLength(Int)
    case initializationFailed
    case handleDestroyed
    case nullResponse(operation: String)
    case decodingFailed(operation: String, detail: String)
    case backendError(String)

    public var errorDescription: String? {
        switch self {
        case .keychainFailure(let status):
            return "iOS Keychain vault key operation failed (OSStatus \(status))."
        case .invalidVaultKeyLength(let count):
            return "Vault key must be exactly 32 bytes (AES-256); received \(count) bytes."
        case .initializationFailed:
            return "sw_mobile_init returned NULL handle."
        case .handleDestroyed:
            return "SelfwareSubstrateClient handle has already been destroyed."
        case .nullResponse(let operation):
            return "Native C-ABI call '\(operation)' returned NULL."
        case .decodingFailed(let operation, let detail):
            return "Failed to decode JSON payload from '\(operation)': \(detail)"
        case .backendError(let message):
            return message
        }
    }
}

// MARK: - Secure Keychain 32-Byte AES-256 Vault Key Provisioning

/// Provisions and retrieves a hardware-isolated 32-byte AES-256 key from the iOS Keychain.
/// Uses `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly` and `kSecAttrSynchronizable = false`
/// so the key never leaves the device or synchronizes to iCloud Keychain.
public final class SelfwareKeychainVaultKey: Sendable {
    public static let defaultService = "design.selfware.substrate.vault"
    public static let defaultAccount = "aes256-master-key-v1"
    public static let keyLength = 32

    private let service: String
    private let account: String

    public init(service: String = defaultService, account: String = defaultAccount) {
        self.service = service
        self.account = account
    }

    /// Loads an existing 32-byte key from Keychain, or generates and stores a new one atomically.
    public func loadOrCreateKey32() throws -> Data {
        if let existing = try loadExistingKey() {
            guard existing.count == Self.keyLength else {
                throw SelfwareCoreError.invalidVaultKeyLength(existing.count)
            }
            return existing
        }

        var rawKey = Data(count: Self.keyLength)
        let randomStatus: Int32 = rawKey.withUnsafeMutableBytes { bytes in
            guard let baseAddress = bytes.baseAddress else { return errSecParam }
            return SecRandomCopyBytes(kSecRandomDefault, Self.keyLength, baseAddress)
        }
        guard randomStatus == errSecSuccess else {
            throw SelfwareCoreError.keychainFailure(randomStatus)
        }

        let addQuery: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecValueData as String: rawKey,
            // Strictly bound to this physical device; never synced to iCloud Keychain or backups.
            kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
            kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
        ]

        let addStatus = SecItemAdd(addQuery as CFDictionary, nil)
        if addStatus == errSecDuplicateItem {
            if let existing = try loadExistingKey(), existing.count == Self.keyLength {
                return existing
            }
        }
        guard addStatus == errSecSuccess else {
            throw SelfwareCoreError.keychainFailure(addStatus)
        }
        return rawKey
    }

    private func loadExistingKey() throws -> Data? {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
            kSecReturnData as String: kCFBooleanTrue as Any,
            kSecMatchLimit as String: kSecMatchLimitOne,
        ]

        var item: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &item)
        if status == errSecItemNotFound {
            return nil
        }
        guard status == errSecSuccess else {
            throw SelfwareCoreError.keychainFailure(status)
        }
        return item as? Data
    }

    #if os(macOS) || targetEnvironment(simulator)
    /// Development preview / unsigned simulator helper: attempts platform Keychain first, and ONLY if
    /// an unsigned macOS SwiftPM executable or unsigned iOS Simulator build lacks Keychain entitlements
    /// (`errSecMissingEntitlement`, `-34018`), falls back to an owner-only (`0600`), backup-excluded
    /// 32-byte key file inside the local vault directory. Physical iOS devices NEVER use this fallback.
    public func loadOrCreateKey32WithDevelopmentFallback(fallbackFileURL: URL) throws -> (key: Data, fromKeychain: Bool) {
        do {
            let keychainKey = try loadOrCreateKey32()
            return (keychainKey, true)
        } catch let error as SelfwareCoreError {
            guard case .keychainFailure(let status) = error else {
                throw error
            }
            var fallbackEligible: Set<OSStatus> = [
                errSecMissingEntitlement,
                errSecInteractionNotAllowed,
                errSecAuthFailed,
                errSecUserCanceled,
                errSecNotAvailable,
            ]
            #if os(macOS)
            fallbackEligible.insert(errSecNoSuchKeychain)
            #endif
            guard fallbackEligible.contains(status) else {
                throw error
            }
            let fm = FileManager.default
            if fm.fileExists(atPath: fallbackFileURL.path) {
                let existing = try Data(contentsOf: fallbackFileURL)
                guard existing.count == Self.keyLength else {
                    throw SelfwareCoreError.invalidVaultKeyLength(existing.count)
                }
                return (existing, false)
            }
            var rawKey = Data(count: Self.keyLength)
            let randomStatus: Int32 = rawKey.withUnsafeMutableBytes { bytes in
                guard let baseAddress = bytes.baseAddress else { return errSecParam }
                return SecRandomCopyBytes(kSecRandomDefault, Self.keyLength, baseAddress)
            }
            guard randomStatus == errSecSuccess else {
                throw SelfwareCoreError.keychainFailure(randomStatus)
            }
            try rawKey.write(to: fallbackFileURL, options: [.atomic])
            try fm.setAttributes([.posixPermissions: 0o600], ofItemAtPath: fallbackFileURL.path)
            var excluded = fallbackFileURL
            var values = URLResourceValues()
            values.isExcludedFromBackup = true
            try? excluded.setResourceValues(values)
            return (rawKey, false)
        }
    }
    #endif

    #if os(macOS)
    /// Preserved macOS alias forwarding to `loadOrCreateKey32WithDevelopmentFallback`.
    public func loadOrCreateKey32WithMacOSFallback(fallbackFileURL: URL) throws -> (key: Data, fromKeychain: Bool) {
        try loadOrCreateKey32WithDevelopmentFallback(fallbackFileURL: fallbackFileURL)
    }
    #endif

    /// Marks local model and vault directories as excluded from iCloud / Finder backups.
    public static func ensureBackupExcludedDirectory(at url: URL) throws {
        let fm = FileManager.default
        let alreadyExisted = fm.fileExists(atPath: url.path)
        if !alreadyExisted {
            try fm.createDirectory(at: url, withIntermediateDirectories: true)
        }
        var mutableURL = url
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        if alreadyExisted {
            try? mutableURL.setResourceValues(values)
        } else {
            try mutableURL.setResourceValues(values)
        }
    }
}

// MARK: - Dynamic Accent Color & Generic JSON Value Helpers

/// Safe `#RRGGBB` hex color parser that falls back deterministically to Selfware Amber (`#E07A24`).
public struct HexColor: Equatable, Hashable, Sendable {
    public static let amberFallback = HexColor(red: 0.878, green: 0.478, blue: 0.141, hex: "#E07A24")

    public let red: Double
    public let green: Double
    public let blue: Double
    public let hex: String

    public init(red: Double, green: Double, blue: Double, hex: String) {
        self.red = red
        self.green = green
        self.blue = blue
        self.hex = hex
    }

    /// Parses `#RRGGBB` (or 6-digit `RRGGBB`), returning `.amberFallback` for `nil` or malformed strings.
    public static func parse(_ raw: String?) -> HexColor {
        guard let raw else { return .amberFallback }
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        let body = trimmed.hasPrefix("#") ? String(trimmed.dropFirst()) : trimmed
        guard body.count == 6,
              body.allSatisfy({ $0.isHexDigit }),
              let rgb = UInt32(body, radix: 16)
        else {
            return .amberFallback
        }
        let r = Double((rgb >> 16) & 0xFF) / 255.0
        let g = Double((rgb >> 8) & 0xFF) / 255.0
        let b = Double(rgb & 0xFF) / 255.0
        return HexColor(red: r, green: g, blue: b, hex: "#\(body.uppercased())")
    }
}

/// Honest inference path identifier reported by `sw_mobile_voice_command`.
/// Never reports `.neuralLive` unless real on-device GGUF weights executed.
public enum InferenceMode: String, Codable, CaseIterable, Sendable, Equatable {
    case neuralLive = "neural_live"
    case offlineDeterministic = "offline_deterministic"

    public var displayBadge: String {
        switch self {
        case .neuralLive:
            return "Neural Live (FunctionGemma + LFM3 Metal)"
        case .offlineDeterministic:
            return "Offline Deterministic"
        }
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        let raw = (try? container.decode(String.self))?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        switch raw {
        case "neural_live", "neurallive", "live":
            self = .neuralLive
        default:
            self = .offlineDeterministic
        }
    }
}

/// Strictly `Sendable` dynamic JSON value for `RenderedAppState.collections`, `state_values`,
/// and typed action dispatch payloads.
public enum JsonValue: Codable, Equatable, Hashable, Sendable {
    case string(String)
    case number(Double)
    case bool(Bool)
    case null
    case array([JsonValue])
    case object([String: JsonValue])

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        if container.decodeNil() {
            self = .null
        } else if let b = try? container.decode(Bool.self) {
            self = .bool(b)
        } else if let n = try? container.decode(Double.self) {
            self = .number(n)
        } else if let s = try? container.decode(String.self) {
            self = .string(s)
        } else if let arr = try? container.decode([JsonValue].self) {
            self = .array(arr)
        } else if let obj = try? container.decode([String: JsonValue].self) {
            self = .object(obj)
        } else {
            self = .null
        }
    }

    public func encode(to encoder: Encoder) throws {
        var container = encoder.singleValueContainer()
        switch self {
        case .string(let s): try container.encode(s)
        case .number(let n): try container.encode(n)
        case .bool(let b): try container.encode(b)
        case .null: try container.encodeNil()
        case .array(let arr): try container.encode(arr)
        case .object(let obj): try container.encode(obj)
        }
    }

    public var stringValue: String {
        switch self {
        case .string(let s):
            return s
        case .number(let n):
            if n.rounded() == n && abs(n) < 1e15 {
                return String(Int64(n))
            }
            return String(n)
        case .bool(let b):
            return b ? "true" : "false"
        case .null:
            return ""
        case .array(let arr):
            return arr.map(\.stringValue).joined(separator: ", ")
        case .object(let obj):
            return obj.sorted(by: { $0.key < $1.key }).map { "\($0.key): \($0.value.stringValue)" }.joined(separator: ", ")
        }
    }

    public var doubleValue: Double? {
        switch self {
        case .number(let n): return n
        case .string(let s): return Double(s.trimmingCharacters(in: .whitespacesAndNewlines))
        case .bool(let b): return b ? 1.0 : 0.0
        default: return nil
        }
    }

    public var boolValue: Bool? {
        switch self {
        case .bool(let b): return b
        case .number(let n): return n != 0
        case .string(let s):
            switch s.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
            case "true", "1", "yes", "checked": return true
            case "false", "0", "no", "unchecked": return false
            default: return nil
            }
        default: return nil
        }
    }

    public static func fromAny(_ value: Any) -> JsonValue {
        if let v = value as? JsonValue {
            return v
        }
        if let b = value as? Bool {
            return .bool(b)
        }
        if let i = value as? Int {
            return .number(Double(i))
        }
        if let i64 = value as? Int64 {
            return .number(Double(i64))
        }
        if let u64 = value as? UInt64 {
            return .number(Double(u64))
        }
        if let d = value as? Double {
            return d.isFinite ? .number(d) : .null
        }
        if let f = value as? Float {
            return f.isFinite ? .number(Double(f)) : .null
        }
        if let s = value as? String {
            return .string(s)
        }
        if value is NSNull {
            return .null
        }
        if let num = value as? NSNumber {
            if CFGetTypeID(num) == CFBooleanGetTypeID() {
                return .bool(num.boolValue)
            }
            let d = num.doubleValue
            return d.isFinite ? .number(d) : .null
        }
        if let arr = value as? [Any] {
            return .array(arr.map(Self.fromAny))
        }
        if let dict = value as? [String: Any] {
            var out: [String: JsonValue] = [:]
            for (k, v) in dict {
                out[k] = Self.fromAny(v)
            }
            return .object(out)
        }
        return .string(String(describing: value))
    }

    public func toFoundationObject() -> Any {
        switch self {
        case .string(let s): return s
        case .number(let n): return n
        case .bool(let b): return b
        case .null: return NSNull()
        case .array(let arr): return arr.map { $0.toFoundationObject() }
        case .object(let obj): return obj.mapValues { $0.toFoundationObject() }
        }
    }
}

// MARK: - Declarative UI & Substrate Codable Models

/// All 24 native declarative widget types rendered at 120 Hz by `SubstrateRendererView`
/// (15 original primitives + 9 Phase 4 interactive controls).
public enum UiNodeKind: String, Codable, CaseIterable, Sendable, Equatable {
    // Original 15
    case vStack = "VStack"
    case hStack = "HStack"
    case card = "Card"
    case text = "Text"
    case markdown = "Markdown"
    case metric = "Metric"
    case lineChart = "LineChart"
    case list = "List"
    case table = "Table"
    case form = "Form"
    case textInput = "TextInput"
    case toggle = "Toggle"
    case button = "Button"
    case timer = "Timer"
    case voicePromptButton = "VoicePromptButton"
    // Phase 4 Interactive 9
    case tabGroup = "TabGroup"
    case slider = "Slider"
    case progressBar = "ProgressBar"
    case barChart = "BarChart"
    case checklist = "Checklist"
    case numberInput = "NumberInput"
    case segmentedControl = "SegmentedControl"
    case datePicker = "DatePicker"
    case searchBar = "SearchBar"
}

/// Tab entry inside a `TabGroup` node.
public struct TabItem: Codable, Identifiable, Equatable, Sendable {
    public let id: String
    public let title: String
    public let icon: String?
    public let content: UiNode

    public init(id: String, title: String, icon: String? = nil, content: UiNode) {
        self.id = id
        self.title = title
        self.icon = icon
        self.content = content
    }
}

public struct UiChartPoint: Codable, Equatable, Sendable, Identifiable {
    public let id: String
    public let label: String
    public let value: Double

    public init(id: String? = nil, label: String, value: Double) {
        self.id = id ?? "\(label)-\(value)"
        self.label = label
        self.value = value
    }

    enum CodingKeys: String, CodingKey {
        case id, label, x, value, y
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let decodedLabel =
            (try? c.decode(String.self, forKey: .label))
            ?? (try? c.decode(String.self, forKey: .x))
            ?? ""
        let decodedValue =
            (try? c.decode(Double.self, forKey: .value))
            ?? (try? c.decode(Double.self, forKey: .y))
            ?? 0.0
        self.label = decodedLabel
        self.value = decodedValue
        self.id = (try? c.decode(String.self, forKey: .id)) ?? "\(decodedLabel)-\(decodedValue)"
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(id, forKey: .id)
        try c.encode(label, forKey: .label)
        try c.encode(value, forKey: .value)
    }
}

public struct UiListItem: Codable, Equatable, Sendable, Identifiable {
    public let id: String
    public let title: String
    public let subtitle: String?
    public let badge: String?

    public init(id: String = UUID().uuidString, title: String, subtitle: String? = nil, badge: String? = nil) {
        self.id = id
        self.title = title
        self.subtitle = subtitle
        self.badge = badge
    }

    enum CodingKeys: String, CodingKey {
        case id, title, subtitle, badge
    }

    public init(from decoder: Decoder) throws {
        if let single = try? decoder.singleValueContainer(), let plainText = try? single.decode(String.self) {
            self.id = plainText
            self.title = plainText
            self.subtitle = nil
            self.badge = nil
            return
        }
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let title = try c.decode(String.self, forKey: .title)
        self.title = title
        self.id = (try? c.decode(String.self, forKey: .id)) ?? title
        self.subtitle = try? c.decodeIfPresent(String.self, forKey: .subtitle)
        self.badge = try? c.decodeIfPresent(String.self, forKey: .badge)
    }
}

private struct RustTableColumn: Decodable {
    let key: String
    let label: String
}

private extension KeyedDecodingContainer {
    func decodeFirst<T: Decodable>(_ type: T.Type, forKeys keys: [Key]) -> T? {
        for key in keys {
            if let value = try? decodeIfPresent(type, forKey: key) {
                return value
            }
        }
        return nil
    }
}

/// Recursive declarative UI node supporting all 24 `UiNodeKind` widgets across both
/// `crates/selfware-mobile` wire schemas and inline-data snapshots.
public struct UiNode: Codable, Identifiable, Equatable, Sendable {
    public let id: String
    public let kind: UiNodeKind
    public let title: String?
    public let text: String?
    public let value: String?
    public let valueKey: String?
    public let unit: String?
    public let delta: String?
    public let placeholder: String?
    public let stateKey: String?
    public let collection: String?
    public let action: String?
    public let prompt: String?
    public let durationSeconds: Int?
    public let spacing: Double?
    public let columns: [String]
    public let columnKeys: [String]
    public let rows: [[String]]
    public let items: [UiListItem]
    public let points: [UiChartPoint]
    public let children: [UiNode]
    // Phase 4 interactive widget properties
    public let tabs: [TabItem]
    public let activeTabId: String?
    public let minValue: Double?
    public let maxValue: Double?
    public let stepValue: Double?
    public let goal: Double?
    public let accentHex: String?
    public let xField: String?
    public let yField: String?
    public let maxBars: Int?
    public let labelField: String?
    public let checkedField: String?
    public let toggleActionId: String?
    public let addActionId: String?
    public let options: [String]
    public let selected: String?
    public let includeTime: Bool?
    public let filterFields: [String]

    public init(
        id: String,
        kind: UiNodeKind,
        title: String? = nil,
        text: String? = nil,
        value: String? = nil,
        valueKey: String? = nil,
        unit: String? = nil,
        delta: String? = nil,
        placeholder: String? = nil,
        stateKey: String? = nil,
        collection: String? = nil,
        action: String? = nil,
        prompt: String? = nil,
        durationSeconds: Int? = nil,
        spacing: Double? = nil,
        columns: [String] = [],
        columnKeys: [String] = [],
        rows: [[String]] = [],
        items: [UiListItem] = [],
        points: [UiChartPoint] = [],
        children: [UiNode] = [],
        tabs: [TabItem] = [],
        activeTabId: String? = nil,
        minValue: Double? = nil,
        maxValue: Double? = nil,
        stepValue: Double? = nil,
        goal: Double? = nil,
        accentHex: String? = nil,
        xField: String? = nil,
        yField: String? = nil,
        maxBars: Int? = nil,
        labelField: String? = nil,
        checkedField: String? = nil,
        toggleActionId: String? = nil,
        addActionId: String? = nil,
        options: [String] = [],
        selected: String? = nil,
        includeTime: Bool? = nil,
        filterFields: [String] = []
    ) {
        self.id = id
        self.kind = kind
        self.title = title
        self.text = text
        self.value = value
        self.valueKey = valueKey
        self.unit = unit
        self.delta = delta
        self.placeholder = placeholder
        self.stateKey = stateKey
        self.collection = collection
        self.action = action
        self.prompt = prompt
        self.durationSeconds = durationSeconds
        self.spacing = spacing
        self.columns = columns
        self.columnKeys = columnKeys.isEmpty ? columns : columnKeys
        self.rows = rows
        self.items = items
        self.points = points
        self.children = children
        self.tabs = tabs
        self.activeTabId = activeTabId
        self.minValue = minValue
        self.maxValue = maxValue
        self.stepValue = stepValue
        self.goal = goal
        self.accentHex = accentHex
        self.xField = xField
        self.yField = yField
        self.maxBars = maxBars
        self.labelField = labelField
        self.checkedField = checkedField
        self.toggleActionId = toggleActionId
        self.addActionId = addActionId
        self.options = options
        self.selected = selected
        self.includeTime = includeTime
        self.filterFields = filterFields
    }

    enum CodingKeys: String, CodingKey {
        case id
        case kind, type
        case title, label, subtitle
        case text, content, markdown
        case value, value_key, valueKey, default_value
        case unit
        case delta, trend_key
        case placeholder
        case stateKey, state_key, field, field_key, collection, collection_key, target_collection, series_key
        case action, action_id, submit_action_id, on_complete_action_id
        case prompt, prompt_hint
        case durationSeconds, duration_seconds
        case spacing
        case columns, headers
        case rows
        case items
        case points, series
        case children, item_template
        case tabs
        case activeTabId, active_tab_id
        case min, min_value, minValue
        case max, max_value, maxValue
        case step, step_value, stepValue
        case goal
        case accentHex, accent_hex
        case xField, x_field
        case yField, y_field
        case maxBars, max_bars
        case labelField, label_field
        case checkedField, checked_field
        case toggleActionId, toggle_action_id
        case addActionId, add_action_id
        case options
        case selected
        case includeTime, include_time
        case filterFields, filter_fields
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let decodedKind: UiNodeKind
        if let k = try? c.decode(UiNodeKind.self, forKey: .kind) {
            decodedKind = k
        } else if let t = try? c.decode(UiNodeKind.self, forKey: .type) {
            decodedKind = t
        } else {
            throw DecodingError.keyNotFound(
                CodingKeys.type,
                DecodingError.Context(
                    codingPath: decoder.codingPath,
                    debugDescription: "Expected 'type' or 'kind' matching one of the 24 UiNodeKind variants."
                )
            )
        }
        self.kind = decodedKind
        let decodedTitle = c.decodeFirst(String.self, forKeys: [.title, .label])
        self.title = decodedTitle
        self.id = c.decodeFirst(String.self, forKeys: [.id])
            ?? "\(decodedKind.rawValue)-\(decodedTitle ?? UUID().uuidString)"
        self.text = c.decodeFirst(String.self, forKeys: [.text, .content, .markdown, .subtitle])

        let decodedValueKey = c.decodeFirst(String.self, forKeys: [.value_key, .valueKey])
        self.valueKey = decodedValueKey

        if let s = try? c.decodeIfPresent(String.self, forKey: .value) {
            self.value = s
        } else if let n = try? c.decodeIfPresent(Double.self, forKey: .value) {
            self.value = n.rounded() == n && abs(n) < 1e15 ? String(Int64(n)) : String(n)
        } else if let b = try? c.decodeIfPresent(Bool.self, forKey: .value) {
            self.value = b ? "true" : "false"
        } else if let b = try? c.decodeIfPresent(Bool.self, forKey: .default_value) {
            self.value = b ? "true" : "false"
        } else if let vk = decodedValueKey {
            self.value = vk
        } else {
            self.value = nil
        }
        self.unit = try? c.decodeIfPresent(String.self, forKey: .unit)
        self.delta = c.decodeFirst(String.self, forKeys: [.delta, .trend_key])
        self.placeholder = try? c.decodeIfPresent(String.self, forKey: .placeholder)
        self.stateKey = c.decodeFirst(
            String.self,
            forKeys: [.field, .field_key, .stateKey, .state_key, .collection, .collection_key, .target_collection, .series_key]
        )
        self.collection = c.decodeFirst(
            String.self,
            forKeys: [.collection, .collection_key, .target_collection, .series_key]
        )
        self.action = c.decodeFirst(
            String.self,
            forKeys: [.action, .action_id, .submit_action_id, .on_complete_action_id]
        )
        self.prompt = c.decodeFirst(String.self, forKeys: [.prompt, .prompt_hint])
        self.durationSeconds = c.decodeFirst(Int.self, forKeys: [.durationSeconds, .duration_seconds])
        self.spacing = try? c.decodeIfPresent(Double.self, forKey: .spacing)

        if let strCols = c.decodeFirst([String].self, forKeys: [.columns, .headers]) {
            self.columns = strCols
            self.columnKeys = strCols
        } else if let objCols = try? c.decodeIfPresent([RustTableColumn].self, forKey: .columns) {
            self.columns = objCols.map(\.label)
            self.columnKeys = objCols.map(\.key)
        } else {
            self.columns = []
            self.columnKeys = []
        }

        self.rows = (try? c.decodeIfPresent([[String]].self, forKey: .rows)) ?? []
        self.items = (try? c.decodeIfPresent([UiListItem].self, forKey: .items)) ?? []
        self.points = c.decodeFirst([UiChartPoint].self, forKeys: [.points, .series]) ?? []

        var decodedChildren = (try? c.decodeIfPresent([UiNode].self, forKey: .children)) ?? []
        if decodedChildren.isEmpty, let itemTemplate = try? c.decodeIfPresent(UiNode.self, forKey: .item_template) {
            decodedChildren = [itemTemplate]
        }
        self.children = decodedChildren

        self.tabs = (try? c.decodeIfPresent([TabItem].self, forKey: .tabs)) ?? []
        self.activeTabId = c.decodeFirst(String.self, forKeys: [.active_tab_id, .activeTabId])
        self.minValue = c.decodeFirst(Double.self, forKeys: [.min, .min_value, .minValue])
        self.maxValue = c.decodeFirst(Double.self, forKeys: [.max, .max_value, .maxValue])
        self.stepValue = c.decodeFirst(Double.self, forKeys: [.step, .step_value, .stepValue])
        self.goal = try? c.decodeIfPresent(Double.self, forKey: .goal)
        self.accentHex = c.decodeFirst(String.self, forKeys: [.accent_hex, .accentHex])
        self.xField = c.decodeFirst(String.self, forKeys: [.x_field, .xField])
        self.yField = c.decodeFirst(String.self, forKeys: [.y_field, .yField])
        self.maxBars = c.decodeFirst(Int.self, forKeys: [.max_bars, .maxBars])
        self.labelField = c.decodeFirst(String.self, forKeys: [.label_field, .labelField])
        self.checkedField = c.decodeFirst(String.self, forKeys: [.checked_field, .checkedField])
        self.toggleActionId = c.decodeFirst(String.self, forKeys: [.toggle_action_id, .toggleActionId])
        self.addActionId = c.decodeFirst(String.self, forKeys: [.add_action_id, .addActionId])
        self.options = (try? c.decodeIfPresent([String].self, forKey: .options)) ?? []
        self.selected = try? c.decodeIfPresent(String.self, forKey: .selected)
        self.includeTime = c.decodeFirst(Bool.self, forKeys: [.include_time, .includeTime])
        self.filterFields = c.decodeFirst([String].self, forKeys: [.filter_fields, .filterFields]) ?? []
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(id, forKey: .id)
        try c.encode(kind, forKey: .type)
        try c.encodeIfPresent(title, forKey: .title)
        try c.encodeIfPresent(text, forKey: .text)
        try c.encodeIfPresent(value, forKey: .value)
        try c.encodeIfPresent(valueKey, forKey: .value_key)
        try c.encodeIfPresent(unit, forKey: .unit)
        try c.encodeIfPresent(delta, forKey: .delta)
        try c.encodeIfPresent(placeholder, forKey: .placeholder)
        try c.encodeIfPresent(stateKey, forKey: .state_key)
        try c.encodeIfPresent(collection, forKey: .collection)
        try c.encodeIfPresent(action, forKey: .action_id)
        try c.encodeIfPresent(prompt, forKey: .prompt_hint)
        try c.encodeIfPresent(durationSeconds, forKey: .duration_seconds)
        try c.encodeIfPresent(spacing, forKey: .spacing)
        if !columns.isEmpty { try c.encode(columns, forKey: .columns) }
        if !rows.isEmpty { try c.encode(rows, forKey: .rows) }
        if !items.isEmpty { try c.encode(items, forKey: .items) }
        if !points.isEmpty { try c.encode(points, forKey: .points) }
        if !children.isEmpty { try c.encode(children, forKey: .children) }
        if !tabs.isEmpty { try c.encode(tabs, forKey: .tabs) }
        try c.encodeIfPresent(activeTabId, forKey: .active_tab_id)
        try c.encodeIfPresent(minValue, forKey: .min)
        try c.encodeIfPresent(maxValue, forKey: .max)
        try c.encodeIfPresent(stepValue, forKey: .step)
        try c.encodeIfPresent(goal, forKey: .goal)
        try c.encodeIfPresent(accentHex, forKey: .accent_hex)
        try c.encodeIfPresent(xField, forKey: .x_field)
        try c.encodeIfPresent(yField, forKey: .y_field)
        try c.encodeIfPresent(maxBars, forKey: .max_bars)
        try c.encodeIfPresent(labelField, forKey: .label_field)
        try c.encodeIfPresent(checkedField, forKey: .checked_field)
        try c.encodeIfPresent(toggleActionId, forKey: .toggle_action_id)
        try c.encodeIfPresent(addActionId, forKey: .add_action_id)
        if !options.isEmpty { try c.encode(options, forKey: .options) }
        try c.encodeIfPresent(selected, forKey: .selected)
        try c.encodeIfPresent(includeTime, forKey: .include_time)
        if !filterFields.isEmpty { try c.encode(filterFields, forKey: .filter_fields) }
    }

    /// Recursively counts all nodes in this subtree including nested `TabGroup` tabs.
    public func totalNodeCount(maxDepth: Int = 32) -> Int {
        guard maxDepth > 0 else { return 1 }
        let childTotal = children.reduce(0) { $0 + $1.totalNodeCount(maxDepth: maxDepth - 1) }
        let tabTotal = tabs.reduce(0) { $0 + $1.content.totalNodeCount(maxDepth: maxDepth - 1) }
        return 1 + childTotal + tabTotal
    }

    /// Collects the set of all widget kinds used in this subtree including nested `TabGroup` tabs.
    public func distinctKinds(maxDepth: Int = 32) -> Set<UiNodeKind> {
        var set: Set<UiNodeKind> = [kind]
        guard maxDepth > 0 else { return set }
        for child in children {
            set.formUnion(child.distinctKinds(maxDepth: maxDepth - 1))
        }
        for tab in tabs {
            set.formUnion(tab.content.distinctKinds(maxDepth: maxDepth - 1))
        }
        return set
    }
}

/// Live materialized state returned by `sw_mobile_dispatch_action`, `sw_mobile_voice_command`,
/// `sw_mobile_get_micro_app_json`, and `sw_mobile_build_or_edit_micro_app`.
public struct RenderedAppState: Codable, Equatable, Sendable {
    public let appId: String
    public let version: Int
    public let accentHex: String?
    public let activeTabId: String?
    public let metrics: [String: String]
    public let progress: [String: Double]
    public let collections: [String: [[String: JsonValue]]]
    public let stateValues: [String: JsonValue]
    public let recordCounts: [String: Int]

    public init(
        appId: String,
        version: Int = 1,
        accentHex: String? = nil,
        activeTabId: String? = nil,
        metrics: [String: String] = [:],
        progress: [String: Double] = [:],
        collections: [String: [[String: JsonValue]]] = [:],
        stateValues: [String: JsonValue] = [:],
        recordCounts: [String: Int] = [:]
    ) {
        self.appId = appId
        self.version = version
        self.accentHex = accentHex
        self.activeTabId = activeTabId
        self.metrics = metrics
        self.progress = progress
        self.collections = collections
        self.stateValues = stateValues
        self.recordCounts = recordCounts
    }

    /// Convenience flattened string view of `stateValues` for form/input bindings.
    public var stringStateValues: [String: String] {
        stateValues.mapValues(\.stringValue)
    }

    enum CodingKeys: String, CodingKey {
        case appId, app_id
        case version
        case accentHex, accent_hex
        case activeTabId, active_tab_id
        case metrics
        case progress
        case collections
        case stateValues, state_values
        case recordCounts, record_counts
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.appId = c.decodeFirst(String.self, forKeys: [.app_id, .appId]) ?? ""
        self.version = (try? c.decode(Int.self, forKey: .version)) ?? 1
        self.accentHex = c.decodeFirst(String.self, forKeys: [.accent_hex, .accentHex])
        self.activeTabId = c.decodeFirst(String.self, forKeys: [.active_tab_id, .activeTabId])
        if let rawMetrics = try? c.decodeIfPresent([String: JsonValue].self, forKey: .metrics) {
            self.metrics = rawMetrics.mapValues(\.stringValue)
        } else {
            self.metrics = [:]
        }
        self.progress = (try? c.decodeIfPresent([String: Double].self, forKey: .progress)) ?? [:]
        self.collections = (try? c.decodeIfPresent([String: [[String: JsonValue]]].self, forKey: .collections)) ?? [:]
        self.stateValues = c.decodeFirst([String: JsonValue].self, forKeys: [.state_values, .stateValues]) ?? [:]
        self.recordCounts = c.decodeFirst([String: Int].self, forKeys: [.record_counts, .recordCounts]) ?? [:]
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(appId, forKey: .app_id)
        try c.encode(version, forKey: .version)
        try c.encodeIfPresent(accentHex, forKey: .accent_hex)
        try c.encodeIfPresent(activeTabId, forKey: .active_tab_id)
        try c.encode(metrics, forKey: .metrics)
        try c.encode(progress, forKey: .progress)
        try c.encode(collections, forKey: .collections)
        try c.encode(stateValues, forKey: .state_values)
        try c.encode(recordCounts, forKey: .record_counts)
    }
}

/// A versioned, declarative, encrypted micro-app bundle stored in the on-device vault.
public struct MicroAppBundle: Codable, Identifiable, Equatable, Sendable {
    public var id: String { appId }
    public let appId: String
    public let name: String
    public let version: Int
    public let summary: String
    public let ui: UiNode
    public let state: [String: String]
    public let previousVersions: [Int]
    public let updatedAt: String?
    public let accentHex: String?
    public let renderedState: RenderedAppState?

    public init(
        appId: String,
        name: String,
        version: Int,
        summary: String,
        ui: UiNode,
        state: [String: String] = [:],
        previousVersions: [Int] = [],
        updatedAt: String? = nil,
        accentHex: String? = nil,
        renderedState: RenderedAppState? = nil
    ) {
        self.appId = appId
        self.name = name
        self.version = version
        self.summary = summary
        self.ui = ui
        self.state = state
        self.previousVersions = previousVersions
        self.updatedAt = updatedAt
        self.accentHex = accentHex
        self.renderedState = renderedState
    }

    public var canRollback: Bool {
        !previousVersions.isEmpty || version > 1
    }

    /// Resolved dynamic accent color (preferring live `renderedState.accentHex`, then `bundle.accentHex`, else Amber).
    public var effectiveAccentColor: HexColor {
        HexColor.parse(renderedState?.accentHex ?? accentHex)
    }

    public func withSnapshotVersions(_ versions: [Int], renderedState: RenderedAppState? = nil) -> MicroAppBundle {
        MicroAppBundle(
            appId: appId,
            name: name,
            version: version,
            summary: summary,
            ui: ui,
            state: state,
            previousVersions: versions.isEmpty ? previousVersions : versions,
            updatedAt: updatedAt,
            accentHex: accentHex ?? renderedState?.accentHex,
            renderedState: renderedState ?? self.renderedState
        )
    }

    enum CodingKeys: String, CodingKey {
        case appId, app_id, id
        case name, title
        case version
        case summary, description
        case ui, ui_tree, ui_root, root
        case state
        case previousVersions, previous_versions, snapshot_versions
        case updatedAt, updated_at
        case accentHex, accent_hex
        case renderedState, rendered_state
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        if let idVal = (try? c.decode(String.self, forKey: .appId))
            ?? (try? c.decode(String.self, forKey: .app_id))
        {
            self.appId = idVal
        } else {
            self.appId = try c.decode(String.self, forKey: .id)
        }
        self.name =
            (try? c.decode(String.self, forKey: .name))
            ?? (try? c.decode(String.self, forKey: .title))
            ?? appId
        self.version = (try? c.decode(Int.self, forKey: .version)) ?? 1
        self.summary =
            (try? c.decode(String.self, forKey: .summary))
            ?? (try? c.decode(String.self, forKey: .description))
            ?? ""
        if let tree = try? c.decode(UiNode.self, forKey: .ui_tree) {
            self.ui = tree
        } else if let tree = try? c.decode(UiNode.self, forKey: .ui) {
            self.ui = tree
        } else if let tree = try? c.decode(UiNode.self, forKey: .ui_root) {
            self.ui = tree
        } else {
            self.ui = try c.decode(UiNode.self, forKey: .root)
        }
        if let strMap = try? c.decode([String: String].self, forKey: .state) {
            self.state = strMap
        } else if let dynMap = try? c.decode([String: JsonValue].self, forKey: .state) {
            self.state = dynMap.mapValues(\.stringValue)
        } else {
            self.state = [:]
        }
        self.previousVersions =
            (try? c.decode([Int].self, forKey: .previousVersions))
            ?? (try? c.decode([Int].self, forKey: .previous_versions))
            ?? (try? c.decode([Int].self, forKey: .snapshot_versions))
            ?? []
        self.updatedAt =
            (try? c.decodeIfPresent(String.self, forKey: .updatedAt))
            ?? (try? c.decodeIfPresent(String.self, forKey: .updated_at))
        self.accentHex = c.decodeFirst(String.self, forKeys: [.accent_hex, .accentHex])
        self.renderedState = c.decodeFirst(RenderedAppState.self, forKeys: [.rendered_state, .renderedState])
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(appId, forKey: .id)
        try c.encode(name, forKey: .title)
        try c.encode(version, forKey: .version)
        try c.encode(summary, forKey: .description)
        try c.encode(ui, forKey: .ui_tree)
        try c.encode(state, forKey: .state)
        try c.encode(previousVersions, forKey: .previous_versions)
        try c.encodeIfPresent(updatedAt, forKey: .updated_at)
        try c.encodeIfPresent(accentHex, forKey: .accent_hex)
        try c.encodeIfPresent(renderedState, forKey: .rendered_state)
    }
}

public struct VerifiedModelEntry: Codable, Identifiable, Equatable, Sendable {
    public let id: String
    public let name: String
    public let filename: String
    public let role: String
    public let quantization: String
    public let sizeBytes: UInt64
    public let sha256: String
    public let sha256Verified: Bool
    public let loaded: Bool

    public init(
        id: String,
        name: String,
        filename: String,
        role: String,
        quantization: String,
        sizeBytes: UInt64,
        sha256: String,
        sha256Verified: Bool,
        loaded: Bool
    ) {
        self.id = id
        self.name = name
        self.filename = filename
        self.role = role
        self.quantization = quantization
        self.sizeBytes = sizeBytes
        self.sha256 = sha256
        self.sha256Verified = sha256Verified
        self.loaded = loaded
    }

    enum CodingKeys: String, CodingKey {
        case id, model_id, name, filename, role, quantization, quant_format
        case sizeBytes, size_bytes
        case sha256
        case sha256Verified, sha256_verified
        case loaded
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let modelId = (try? c.decode(String.self, forKey: .model_id))
            ?? (try? c.decode(String.self, forKey: .id))
            ?? "local-model"
        let filename = (try? c.decode(String.self, forKey: .filename)) ?? "\(modelId).gguf"
        self.id = modelId
        self.filename = filename
        self.name = (try? c.decode(String.self, forKey: .name)) ?? modelId
        self.role = (try? c.decode(String.self, forKey: .role)) ?? "verified-local-model"
        self.quantization =
            (try? c.decode(String.self, forKey: .quantization))
            ?? (try? c.decode(String.self, forKey: .quant_format))
            ?? "unknown"
        self.sizeBytes =
            (try? c.decode(UInt64.self, forKey: .sizeBytes))
            ?? (try? c.decode(UInt64.self, forKey: .size_bytes))
            ?? 0
        self.sha256 = (try? c.decode(String.self, forKey: .sha256)) ?? ""
        self.sha256Verified =
            (try? c.decode(Bool.self, forKey: .sha256Verified))
            ?? (try? c.decode(Bool.self, forKey: .sha256_verified))
            ?? false
        self.loaded = (try? c.decode(Bool.self, forKey: .loaded)) ?? self.sha256Verified
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(id, forKey: .model_id)
        try c.encode(name, forKey: .name)
        try c.encode(filename, forKey: .filename)
        try c.encode(role, forKey: .role)
        try c.encode(quantization, forKey: .quant_format)
        try c.encode(sizeBytes, forKey: .size_bytes)
        try c.encode(sha256, forKey: .sha256)
        try c.encode(sha256Verified, forKey: .sha256_verified)
        try c.encode(loaded, forKey: .loaded)
    }
}

public struct PrivacyLedger: Codable, Equatable, Sendable {
    public let privacyMode: PrivacyMode
    public let airGapLocked: Bool
    public let cloudBytesSent: UInt64
    public let lanBytesSent: UInt64
    public let onDeviceVoiceOnly: Bool
    public let egressBlocks: UInt64
    public let kvPrecision: KvPrecision
    public let kvCacheBytes: UInt64
    public let kvCompressionRatio: Double
    public let vaultEncrypted: Bool
    public let activeModels: [VerifiedModelEntry]
    public let lastAuditTimestamp: String?

    public init(
        privacyMode: PrivacyMode,
        airGapLocked: Bool,
        cloudBytesSent: UInt64,
        lanBytesSent: UInt64,
        onDeviceVoiceOnly: Bool = true,
        egressBlocks: UInt64 = 0,
        kvPrecision: KvPrecision,
        kvCacheBytes: UInt64,
        kvCompressionRatio: Double,
        vaultEncrypted: Bool,
        activeModels: [VerifiedModelEntry],
        lastAuditTimestamp: String? = nil
    ) {
        self.privacyMode = privacyMode
        self.airGapLocked = airGapLocked
        self.cloudBytesSent = cloudBytesSent
        self.lanBytesSent = lanBytesSent
        self.onDeviceVoiceOnly = onDeviceVoiceOnly
        self.egressBlocks = egressBlocks
        self.kvPrecision = kvPrecision
        self.kvCacheBytes = kvCacheBytes
        self.kvCompressionRatio = kvCompressionRatio
        self.vaultEncrypted = vaultEncrypted
        self.activeModels = activeModels
        self.lastAuditTimestamp = lastAuditTimestamp
    }

    enum CodingKeys: String, CodingKey {
        case privacyMode, privacy_mode
        case airGapLocked, air_gap_locked, airgapped
        case cloudBytesSent, cloud_bytes_sent
        case lanBytesSent, lan_bytes_sent
        case onDeviceVoiceOnly, on_device_voice_only
        case egressBlocks, egress_blocks
        case kvPrecision, kv_precision
        case kvCacheBytes, kv_cache_bytes
        case kvCompressionRatio, kv_compression_ratio
        case vaultEncrypted, vault_encrypted
        case activeModels, active_models, verified_models
        case lastAuditTimestamp, last_audit_timestamp
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        if let raw = (try? c.decode(UInt8.self, forKey: .privacyMode))
            ?? (try? c.decode(UInt8.self, forKey: .privacy_mode)),
            let mode = PrivacyMode(rawValue: raw)
        {
            self.privacyMode = mode
        } else if let str = (try? c.decode(String.self, forKey: .privacyMode))
            ?? (try? c.decode(String.self, forKey: .privacy_mode))
        {
            self.privacyMode = str.lowercased().contains("lan") ? .allowPrivateLanPairing : .sovereignDeviceOnly
        } else {
            self.privacyMode = .sovereignDeviceOnly
        }
        self.airGapLocked =
            (try? c.decode(Bool.self, forKey: .airGapLocked))
            ?? (try? c.decode(Bool.self, forKey: .air_gap_locked))
            ?? (try? c.decode(Bool.self, forKey: .airgapped))
            ?? (self.privacyMode == .sovereignDeviceOnly)
        self.cloudBytesSent =
            (try? c.decode(UInt64.self, forKey: .cloudBytesSent))
            ?? (try? c.decode(UInt64.self, forKey: .cloud_bytes_sent))
            ?? 0
        self.lanBytesSent =
            (try? c.decode(UInt64.self, forKey: .lanBytesSent))
            ?? (try? c.decode(UInt64.self, forKey: .lan_bytes_sent))
            ?? 0
        self.onDeviceVoiceOnly =
            (try? c.decode(Bool.self, forKey: .onDeviceVoiceOnly))
            ?? (try? c.decode(Bool.self, forKey: .on_device_voice_only))
            ?? true
        self.egressBlocks =
            (try? c.decode(UInt64.self, forKey: .egressBlocks))
            ?? (try? c.decode(UInt64.self, forKey: .egress_blocks))
            ?? 0
        self.kvPrecision =
            (try? c.decode(KvPrecision.self, forKey: .kvPrecision))
            ?? (try? c.decode(KvPrecision.self, forKey: .kv_precision))
            ?? .rotatedQ4_0
        self.kvCacheBytes =
            (try? c.decode(UInt64.self, forKey: .kvCacheBytes))
            ?? (try? c.decode(UInt64.self, forKey: .kv_cache_bytes))
            ?? 0
        self.kvCompressionRatio =
            (try? c.decode(Double.self, forKey: .kvCompressionRatio))
            ?? (try? c.decode(Double.self, forKey: .kv_compression_ratio))
            ?? 3.56
        self.vaultEncrypted =
            (try? c.decode(Bool.self, forKey: .vaultEncrypted))
            ?? (try? c.decode(Bool.self, forKey: .vault_encrypted))
            ?? true
        self.activeModels =
            (try? c.decode([VerifiedModelEntry].self, forKey: .verified_models))
            ?? (try? c.decode([VerifiedModelEntry].self, forKey: .activeModels))
            ?? (try? c.decode([VerifiedModelEntry].self, forKey: .active_models))
            ?? []
        self.lastAuditTimestamp =
            (try? c.decodeIfPresent(String.self, forKey: .lastAuditTimestamp))
            ?? (try? c.decodeIfPresent(String.self, forKey: .last_audit_timestamp))
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(privacyMode.rawValue, forKey: .privacy_mode)
        try c.encode(airGapLocked, forKey: .air_gap_locked)
        try c.encode(cloudBytesSent, forKey: .cloud_bytes_sent)
        try c.encode(lanBytesSent, forKey: .lan_bytes_sent)
        try c.encode(onDeviceVoiceOnly, forKey: .on_device_voice_only)
        try c.encode(egressBlocks, forKey: .egress_blocks)
        try c.encode(kvPrecision.rawValue, forKey: .kv_precision)
        try c.encode(kvCacheBytes, forKey: .kv_cache_bytes)
        try c.encode(kvCompressionRatio, forKey: .kv_compression_ratio)
        try c.encode(vaultEncrypted, forKey: .vault_encrypted)
        try c.encode(activeModels, forKey: .verified_models)
        try c.encodeIfPresent(lastAuditTimestamp, forKey: .last_audit_timestamp)
    }
}

public struct VoiceIntentResult: Codable, Equatable, Sendable {
    public let intent: String
    public let targetAppId: String?
    public let spokenReply: String
    public let confidence: Double
    public let routedByModel: String

    public init(
        intent: String,
        targetAppId: String?,
        spokenReply: String,
        confidence: Double,
        routedByModel: String
    ) {
        self.intent = intent
        self.targetAppId = targetAppId
        self.spokenReply = spokenReply
        self.confidence = confidence
        self.routedByModel = routedByModel
    }

    enum CodingKeys: String, CodingKey {
        case intent, tool
        case targetAppId, target_app_id
        case spokenReply, spoken_reply
        case confidence
        case routedByModel, routed_by_model, routed_by
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.intent =
            (try? c.decode(String.self, forKey: .tool))
            ?? (try? c.decode(String.self, forKey: .intent))
            ?? "create_micro_app"
        self.targetAppId =
            (try? c.decodeIfPresent(String.self, forKey: .targetAppId))
            ?? (try? c.decodeIfPresent(String.self, forKey: .target_app_id))
        self.spokenReply =
            (try? c.decode(String.self, forKey: .spokenReply))
            ?? (try? c.decode(String.self, forKey: .spoken_reply))
            ?? ""
        self.confidence = (try? c.decode(Double.self, forKey: .confidence)) ?? 0.0
        self.routedByModel =
            (try? c.decode(String.self, forKey: .routed_by))
            ?? (try? c.decode(String.self, forKey: .routedByModel))
            ?? (try? c.decode(String.self, forKey: .routed_by_model))
            ?? "functiongemma-270m-it"
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(intent, forKey: .tool)
        try c.encodeIfPresent(targetAppId, forKey: .target_app_id)
        try c.encode(spokenReply, forKey: .spoken_reply)
        try c.encode(confidence, forKey: .confidence)
        try c.encode(routedByModel, forKey: .routed_by)
    }
}

public struct DeviceProbeReport: Codable, Equatable, Sendable {
    public let totalRamBytes: UInt64
    public let availableRamBytes: UInt64
    public let jetsamTier: String
    public let recommendedKvPrecision: KvPrecision
    public let recommendedMaxContext: UInt32
    public let gpuBackend: String

    public init(
        totalRamBytes: UInt64,
        availableRamBytes: UInt64,
        jetsamTier: String,
        recommendedKvPrecision: KvPrecision,
        recommendedMaxContext: UInt32,
        gpuBackend: String
    ) {
        self.totalRamBytes = totalRamBytes
        self.availableRamBytes = availableRamBytes
        self.jetsamTier = jetsamTier
        self.recommendedKvPrecision = recommendedKvPrecision
        self.recommendedMaxContext = recommendedMaxContext
        self.gpuBackend = gpuBackend
    }

    enum CodingKeys: String, CodingKey {
        case totalRamBytes, total_ram_bytes
        case availableRamBytes, available_ram_bytes
        case jetsamTier, jetsam_tier
        case recommendedKvPrecision, recommended_kv_precision
        case recommendedMaxContext, recommended_max_context
        case gpuBackend, gpu_backend
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.totalRamBytes =
            (try? c.decode(UInt64.self, forKey: .totalRamBytes))
            ?? (try? c.decode(UInt64.self, forKey: .total_ram_bytes))
            ?? ProcessInfo.processInfo.physicalMemory
        self.availableRamBytes =
            (try? c.decode(UInt64.self, forKey: .availableRamBytes))
            ?? (try? c.decode(UInt64.self, forKey: .available_ram_bytes))
            ?? 0
        self.jetsamTier =
            (try? c.decode(String.self, forKey: .jetsamTier))
            ?? (try? c.decode(String.self, forKey: .jetsam_tier))
            ?? "mobile"
        self.recommendedKvPrecision =
            (try? c.decode(KvPrecision.self, forKey: .recommendedKvPrecision))
            ?? (try? c.decode(KvPrecision.self, forKey: .recommended_kv_precision))
            ?? .rotatedQ4_0
        self.recommendedMaxContext =
            (try? c.decode(UInt32.self, forKey: .recommendedMaxContext))
            ?? (try? c.decode(UInt32.self, forKey: .recommended_max_context))
            ?? 4096
        self.gpuBackend =
            (try? c.decode(String.self, forKey: .gpuBackend))
            ?? (try? c.decode(String.self, forKey: .gpu_backend))
            ?? "Metal"
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(totalRamBytes, forKey: .total_ram_bytes)
        try c.encode(availableRamBytes, forKey: .available_ram_bytes)
        try c.encode(jetsamTier, forKey: .jetsam_tier)
        try c.encode(recommendedKvPrecision.rawValue, forKey: .recommended_kv_precision)
        try c.encode(recommendedMaxContext, forKey: .recommended_max_context)
        try c.encode(gpuBackend, forKey: .gpu_backend)
    }
}

// MARK: - Phase 4a Voice Morph Canvas Result Models

private struct RustLoadedModelsInnerReport: Decodable {
    let models_dir: String?
    let residency_policy: String?
    let residency: String?
    let router_loaded: Bool?
    let router_ready: Bool?
    let router_backend: String?
    let builder_available: Bool?
    let builder_loaded: Bool?
    let builder_ready: Bool?
    let builder_backend: String?
    let backend: String?
    let kv_precision: KvPrecision?
    let verified_badges: [VerifiedModelEntry]?
}

private struct RustNeuralTelemetrySnippet: Decodable {
    let elapsed_ms: Double?
    let prefill_ms: Double?
    let decode_ms: Double?
    let reused_prefix_tokens: Int?
    let prompt_tokens: Int?
    let generated_tokens: Int?
    let prompt_tps: Double?
    let decode_tps: Double?

    var effectiveElapsedMs: Double? {
        if let elapsed_ms { return elapsed_ms }
        if prefill_ms != nil || decode_ms != nil {
            return (prefill_ms ?? 0.0) + (decode_ms ?? 0.0)
        }
        return nil
    }
}

private struct RustActionInnerResult: Decodable {
    let app_id: String?
    let action_id: String?
    let rendered_state: RenderedAppState?
    let spoken_reply: String?
    let export_path: String?
}

/// Response from `sw_mobile_load_models(handle, models_dir_utf8)`.
public struct LoadedModelsReport: Codable, Equatable, Sendable {
    public let ok: Bool
    public let modelsDir: String
    public let routerReady: Bool
    public let builderReady: Bool
    public let backend: String
    public let kvPrecision: KvPrecision
    public let verifiedModels: [VerifiedModelEntry]
    public let memoryMode: String
    public let error: String?

    public init(
        ok: Bool,
        modelsDir: String,
        routerReady: Bool,
        builderReady: Bool,
        backend: String,
        kvPrecision: KvPrecision,
        verifiedModels: [VerifiedModelEntry] = [],
        memoryMode: String = "co_resident",
        error: String? = nil
    ) {
        self.ok = ok
        self.modelsDir = modelsDir
        self.routerReady = routerReady
        self.builderReady = builderReady
        self.backend = backend
        self.kvPrecision = kvPrecision
        self.verifiedModels = verifiedModels
        self.memoryMode = memoryMode
        self.error = error
    }

    public var isNeuralLiveReady: Bool {
        if routerReady && builderReady { return true }
        return ok
            && builderReady
            && memoryMode.caseInsensitiveCompare("single_resident_swap") == .orderedSame
            && verifiedModels.contains(where: { $0.sha256Verified })
    }

    enum CodingKeys: String, CodingKey {
        case ok
        case report
        case modelsDir, models_dir
        case routerReady, router_ready, router_loaded
        case builderReady, builder_ready, builder_loaded, builder_available
        case backend, router_backend, builder_backend
        case kvPrecision, kv_precision
        case verifiedModels, verified_models, verified_badges
        case memoryMode, memory_mode, residency_policy, residency
        case error
    }

    private static func cleanedNonNull(_ raw: String?) -> String? {
        guard let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines),
              !trimmed.isEmpty,
              trimmed.lowercased() != "null"
        else {
            return nil
        }
        return trimmed
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let inner = try? c.decodeIfPresent(RustLoadedModelsInnerReport.self, forKey: .report)

        self.ok = (try? c.decode(Bool.self, forKey: .ok)) ?? false
        self.modelsDir = Self.cleanedNonNull(inner?.models_dir)
            ?? Self.cleanedNonNull(c.decodeFirst(String.self, forKeys: [.models_dir, .modelsDir]))
            ?? ""
        self.routerReady = inner?.router_loaded
            ?? inner?.router_ready
            ?? c.decodeFirst(Bool.self, forKeys: [.router_loaded, .router_ready, .routerReady])
            ?? false
        let innerBuilderReady: Bool? = inner.map {
            ($0.builder_loaded ?? false) || ($0.builder_available ?? false) || ($0.builder_ready ?? false)
        }
        let flatBuilderReady =
            ((try? c.decodeIfPresent(Bool.self, forKey: .builder_loaded)) ?? false)
            || ((try? c.decodeIfPresent(Bool.self, forKey: .builder_available)) ?? false)
            || ((try? c.decodeIfPresent(Bool.self, forKey: .builder_ready)) ?? false)
            || ((try? c.decodeIfPresent(Bool.self, forKey: .builderReady)) ?? false)
        self.builderReady = (innerBuilderReady ?? false) || flatBuilderReady
        self.backend = Self.cleanedNonNull(inner?.builder_backend)
            ?? Self.cleanedNonNull(inner?.router_backend)
            ?? Self.cleanedNonNull(inner?.backend)
            ?? Self.cleanedNonNull(try? c.decodeIfPresent(String.self, forKey: .builder_backend))
            ?? Self.cleanedNonNull(try? c.decodeIfPresent(String.self, forKey: .router_backend))
            ?? Self.cleanedNonNull(try? c.decodeIfPresent(String.self, forKey: .backend))
            ?? "cpu"
        self.kvPrecision = inner?.kv_precision
            ?? (try? c.decode(KvPrecision.self, forKey: .kv_precision))
            ?? (try? c.decode(KvPrecision.self, forKey: .kvPrecision))
            ?? .rotatedQ4_0
        if let entries = c.decodeFirst([VerifiedModelEntry].self, forKeys: [.verified_models, .verifiedModels, .verified_badges]) {
            self.verifiedModels = entries
        } else if let innerBadges = inner?.verified_badges {
            self.verifiedModels = innerBadges
        } else if let names = c.decodeFirst([String].self, forKeys: [.verified_models, .verifiedModels]) {
            self.verifiedModels = names.map { name in
                VerifiedModelEntry(
                    id: name,
                    name: name,
                    filename: name.hasSuffix(".gguf") ? name : "\(name).gguf",
                    role: "verified-local-model",
                    quantization: "gguf",
                    sizeBytes: 0,
                    sha256: "",
                    sha256Verified: true,
                    loaded: true
                )
            }
        } else {
            self.verifiedModels = []
        }
        self.memoryMode = Self.cleanedNonNull(inner?.residency_policy)
            ?? Self.cleanedNonNull(inner?.residency)
            ?? Self.cleanedNonNull(c.decodeFirst(String.self, forKeys: [.residency_policy, .residency, .memory_mode, .memoryMode]))
            ?? "offline"
        self.error = Self.cleanedNonNull(try? c.decodeIfPresent(String.self, forKey: .error))
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(ok, forKey: .ok)
        try c.encode(modelsDir, forKey: .models_dir)
        try c.encode(routerReady, forKey: .router_ready)
        try c.encode(builderReady, forKey: .builder_ready)
        try c.encode(backend, forKey: .backend)
        try c.encode(kvPrecision.rawValue, forKey: .kv_precision)
        try c.encode(verifiedModels, forKey: .verified_models)
        try c.encode(memoryMode, forKey: .memory_mode)
        try c.encodeIfPresent(error, forKey: .error)
    }
}

/// Response from `sw_mobile_voice_command(handle, transcript_utf8, active_app_id_utf8, on_token, user_data)`.
public struct VoiceCommandResult: Codable, Equatable, Sendable {
    public let ok: Bool
    public let inferenceMode: InferenceMode
    public let toolName: String
    public let spokenReply: String
    public let activeAppId: String?
    public let bundle: MicroAppBundle?
    public let renderedState: RenderedAppState?
    public let privacyLedger: PrivacyLedger?
    public let timingsMs: [String: Double]
    public let reusedPrefixTokens: Int
    public let generatedTokens: Int
    public let error: String?

    public init(
        ok: Bool,
        inferenceMode: InferenceMode,
        toolName: String,
        spokenReply: String,
        activeAppId: String? = nil,
        bundle: MicroAppBundle? = nil,
        renderedState: RenderedAppState? = nil,
        privacyLedger: PrivacyLedger? = nil,
        timingsMs: [String: Double] = [:],
        reusedPrefixTokens: Int = 0,
        generatedTokens: Int = 0,
        error: String? = nil
    ) {
        self.ok = ok
        self.inferenceMode = inferenceMode
        self.toolName = toolName
        self.spokenReply = spokenReply
        self.activeAppId = activeAppId
        self.bundle = bundle
        self.renderedState = renderedState
        self.privacyLedger = privacyLedger
        self.timingsMs = timingsMs
        self.reusedPrefixTokens = reusedPrefixTokens
        self.generatedTokens = generatedTokens
        self.error = error
    }

    enum CodingKeys: String, CodingKey {
        case ok
        case inferenceMode, inference_mode
        case toolName, tool_name, tool
        case spokenReply, spoken_reply
        case activeAppId, active_app_id
        case bundle
        case renderedState, rendered_state
        case privacyLedger, privacy_ledger, ledger
        case timingsMs, timings_ms
        case reusedPrefixTokens, reused_prefix_tokens
        case generatedTokens, generated_tokens
        case router_telemetry, builder_telemetry
        case snapshot_versions
        case error
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.ok = (try? c.decode(Bool.self, forKey: .ok)) ?? false
        self.inferenceMode =
            c.decodeFirst(InferenceMode.self, forKeys: [.inference_mode, .inferenceMode])
            ?? .offlineDeterministic
        self.toolName = c.decodeFirst(String.self, forKeys: [.tool_name, .toolName, .tool]) ?? ""
        self.spokenReply = c.decodeFirst(String.self, forKeys: [.spoken_reply, .spokenReply]) ?? ""
        let decodedState = c.decodeFirst(RenderedAppState.self, forKeys: [.rendered_state, .renderedState])
        self.renderedState = decodedState
        let snapVersions = (try? c.decodeIfPresent([Int].self, forKey: .snapshot_versions)) ?? []
        let resolvedBundle: MicroAppBundle?
        if let decodedBundle = try? c.decodeIfPresent(MicroAppBundle.self, forKey: .bundle) {
            resolvedBundle = decodedBundle.withSnapshotVersions(snapVersions, renderedState: decodedState)
        } else {
            resolvedBundle = nil
        }
        self.bundle = resolvedBundle
        self.activeAppId = c.decodeFirst(String.self, forKeys: [.active_app_id, .activeAppId])
            ?? resolvedBundle?.appId
            ?? decodedState?.appId
        self.privacyLedger = c.decodeFirst(PrivacyLedger.self, forKeys: [.privacy_ledger, .privacyLedger, .ledger])
        let routerTel = try? c.decodeIfPresent(RustNeuralTelemetrySnippet.self, forKey: .router_telemetry)
        let builderTel = try? c.decodeIfPresent(RustNeuralTelemetrySnippet.self, forKey: .builder_telemetry)

        if let rawTimings = c.decodeFirst([String: Double].self, forKeys: [.timings_ms, .timingsMs]) {
            self.timingsMs = rawTimings
        } else if let rawDyn = c.decodeFirst([String: JsonValue].self, forKeys: [.timings_ms, .timingsMs]) {
            var mapped: [String: Double] = [:]
            for (k, v) in rawDyn {
                if let d = v.doubleValue {
                    mapped[k] = d
                }
            }
            self.timingsMs = mapped
        } else {
            var measured: [String: Double] = [:]
            let routeMs = routerTel?.effectiveElapsedMs
            let buildMs = builderTel?.effectiveElapsedMs
            if let routeMs { measured["route_ms"] = routeMs }
            if let buildMs { measured["build_ms"] = buildMs }
            if let prefillMs = builderTel?.prefill_ms { measured["prefill_ms"] = prefillMs }
            if let decodeMs = builderTel?.decode_ms { measured["decode_ms"] = decodeMs }
            if let decodeTps = builderTel?.decode_tps, decodeTps > 0 { measured["decode_tps"] = decodeTps }
            if routeMs != nil || buildMs != nil {
                measured["total_ms"] = (routeMs ?? 0.0) + (buildMs ?? 0.0)
            }
            self.timingsMs = measured
        }

        let telemetryReused = (routerTel?.reused_prefix_tokens ?? 0) + (builderTel?.reused_prefix_tokens ?? 0)
        self.reusedPrefixTokens = max(
            0,
            c.decodeFirst(Int.self, forKeys: [.reused_prefix_tokens, .reusedPrefixTokens]) ?? telemetryReused
        )
        let telemetryGenerated = (routerTel?.generated_tokens ?? 0) + (builderTel?.generated_tokens ?? 0)
        self.generatedTokens = max(
            0,
            c.decodeFirst(Int.self, forKeys: [.generated_tokens, .generatedTokens]) ?? telemetryGenerated
        )
        self.error = try? c.decodeIfPresent(String.self, forKey: .error)
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(ok, forKey: .ok)
        try c.encode(inferenceMode, forKey: .inference_mode)
        try c.encode(toolName, forKey: .tool_name)
        try c.encode(spokenReply, forKey: .spoken_reply)
        try c.encodeIfPresent(activeAppId, forKey: .active_app_id)
        try c.encodeIfPresent(bundle, forKey: .bundle)
        try c.encodeIfPresent(renderedState, forKey: .rendered_state)
        try c.encodeIfPresent(privacyLedger, forKey: .privacy_ledger)
        if !timingsMs.isEmpty { try c.encode(timingsMs, forKey: .timings_ms) }
        if reusedPrefixTokens > 0 { try c.encode(reusedPrefixTokens, forKey: .reused_prefix_tokens) }
        if generatedTokens > 0 { try c.encode(generatedTokens, forKey: .generated_tokens) }
        try c.encodeIfPresent(error, forKey: .error)
    }
}

/// Response from `sw_mobile_dispatch_action(handle, app_id_utf8, action_payload_json_utf8)`.
public struct ActionDispatchResult: Codable, Equatable, Sendable {
    public let ok: Bool
    public let appId: String
    public let actionId: String
    public let renderedState: RenderedAppState
    public let spokenReply: String?
    public let exportPath: String?
    public let error: String?

    public init(
        ok: Bool,
        appId: String,
        actionId: String,
        renderedState: RenderedAppState,
        spokenReply: String? = nil,
        exportPath: String? = nil,
        error: String? = nil
    ) {
        self.ok = ok
        self.appId = appId
        self.actionId = actionId
        self.renderedState = renderedState
        self.spokenReply = spokenReply
        self.exportPath = exportPath
        self.error = error
    }

    enum CodingKeys: String, CodingKey {
        case ok
        case result
        case appId, app_id
        case actionId, action_id
        case renderedState, rendered_state
        case spokenReply, spoken_reply
        case exportPath, export_path
        case error
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let inner = try? c.decodeIfPresent(RustActionInnerResult.self, forKey: .result)
        self.ok = (try? c.decode(Bool.self, forKey: .ok)) ?? false
        let decodedState = c.decodeFirst(RenderedAppState.self, forKeys: [.rendered_state, .renderedState])
            ?? inner?.rendered_state
        let appId = c.decodeFirst(String.self, forKeys: [.app_id, .appId])
            ?? inner?.app_id
            ?? decodedState?.appId
            ?? ""
        self.appId = appId
        self.actionId = c.decodeFirst(String.self, forKeys: [.action_id, .actionId])
            ?? inner?.action_id
            ?? ""
        self.renderedState = decodedState ?? RenderedAppState(appId: appId)
        self.spokenReply = c.decodeFirst(String.self, forKeys: [.spoken_reply, .spokenReply])
            ?? inner?.spoken_reply
        self.exportPath = c.decodeFirst(String.self, forKeys: [.export_path, .exportPath])
            ?? inner?.export_path
        self.error = try? c.decodeIfPresent(String.self, forKey: .error)
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(ok, forKey: .ok)
        try c.encode(appId, forKey: .app_id)
        try c.encode(actionId, forKey: .action_id)
        try c.encode(renderedState, forKey: .rendered_state)
        try c.encodeIfPresent(spokenReply, forKey: .spoken_reply)
        try c.encodeIfPresent(exportPath, forKey: .export_path)
        try c.encodeIfPresent(error, forKey: .error)
    }
}

// MARK: - Rust FFI JSON Envelopes (`crates/selfware-mobile/src/ffi.rs`)

private struct FfiErrorEnvelope: Decodable {
    let ok: Bool?
    let error: String?
}

private struct FfiBundleEnvelope: Decodable {
    let ok: Bool?
    let bundle: MicroAppBundle
    let snapshot_versions: [Int]?
    let rendered_state: RenderedAppState?
}

private struct FfiLedgerEnvelope: Decodable {
    let ok: Bool?
    let ledger: PrivacyLedger
}

private struct FfiCommandEnvelope: Decodable {
    let ok: Bool?
    let command: VoiceIntentResult
}

private struct FfiAppSummary: Decodable {
    let id: String
    let title: String?
    let version: Int?
    let description: String?
}

private struct FfiAppsListEnvelope: Decodable {
    let ok: Bool?
    let apps: [FfiAppSummary]
}

// MARK: - C-ABI Streaming Callback Trampoline

private final class TokenCallbackBox {
    let handler: (String) -> Bool
    var cancelled: Bool = false

    init(handler: @escaping (String) -> Bool) {
        self.handler = handler
    }
}

/// Matches `typedef void (*SwMobileTokenCallback)(const char *token_utf8, void *user_data);`
private func selfwareOnTokenTrampoline(
    tokenUtf8: UnsafePointer<CChar>?,
    userData: UnsafeMutableRawPointer?
) {
    guard let userData else { return }
    let box = Unmanaged<TokenCallbackBox>.fromOpaque(userData).takeUnretainedValue()
    guard !box.cancelled, let tokenUtf8 else { return }
    let shouldContinue = box.handler(String(cString: tokenUtf8))
    if !shouldContinue {
        box.cancelled = true
    }
}

// MARK: - Substrate Client Protocol & Safe C-ABI Wrapper

public protocol SelfwareSubstrateManaging: AnyObject, Sendable {
    func probeDevice() throws -> DeviceProbeReport
    func loadModels(modelsDir: URL) throws -> LoadedModelsReport
    func voiceCommand(
        transcript: String,
        activeAppId: String?,
        onToken: ((String) -> Void)?
    ) throws -> VoiceCommandResult
    func dispatchAction(
        appId: String,
        actionId: String,
        inputs: [String: Any],
        searchQuery: String?,
        activeTab: String?
    ) throws -> ActionDispatchResult
    func routeVoiceIntent(transcript: String) throws -> VoiceIntentResult
    func buildOrEditMicroApp(
        appId: String,
        voiceInstruction: String,
        onToken: @escaping (String) -> Bool
    ) throws -> MicroAppBundle
    func listMicroApps() throws -> [MicroAppBundle]
    func getMicroApp(appId: String) throws -> MicroAppBundle
    func rollbackMicroApp(appId: String) throws -> MicroAppBundle
    func privacyLedger() throws -> PrivacyLedger
    func onLifecycleEvent(_ event: MobileLifecycleEvent, thermalLevel: MobileThermalLevel)
}

/// Safe Swift wrapper around the Rust `selfware-mobile` C-ABI (`SwMobileHandle*`).
/// Automatically frees every owned C string with `sw_mobile_free_string` and destroys
/// the Rust handle on `deinit`.
public final class SelfwareSubstrateClient: SelfwareSubstrateManaging, @unchecked Sendable {
    private let lock = NSLock()
    private var handle: OpaquePointer?
    private let decoder = JSONDecoder()

    public let modelsDirectory: URL
    public let vaultDirectory: URL
    public let privacyMode: PrivacyMode
    public let maxContext: UInt32
    public let kvPrecision: KvPrecision
    public let vaultKeyBackedByKeychain: Bool

    public init(
        modelsDirectory: URL,
        vaultDirectory: URL,
        keychain: SelfwareKeychainVaultKey = SelfwareKeychainVaultKey(),
        privacyMode: PrivacyMode = .sovereignDeviceOnly,
        maxContext: UInt32 = 4096,
        kvPrecision: KvPrecision = .rotatedQ4_0
    ) throws {
        try SelfwareKeychainVaultKey.ensureBackupExcludedDirectory(at: modelsDirectory)
        try SelfwareKeychainVaultKey.ensureBackupExcludedDirectory(at: vaultDirectory)

        #if os(macOS) || targetEnvironment(simulator)
        #if os(macOS)
        let fallbackKeyName = ".selfware-macos-preview.key"
        #else
        let fallbackKeyName = ".selfware-ios-simulator.key"
        #endif
        let fallbackKeyURL = vaultDirectory.appendingPathComponent(fallbackKeyName)
        let keyLoad = try keychain.loadOrCreateKey32WithDevelopmentFallback(fallbackFileURL: fallbackKeyURL)
        var vaultKey = keyLoad.key
        self.vaultKeyBackedByKeychain = keyLoad.fromKeychain
        #else
        var vaultKey = try keychain.loadOrCreateKey32()
        self.vaultKeyBackedByKeychain = true
        #endif
        guard vaultKey.count == SelfwareKeychainVaultKey.keyLength else {
            throw SelfwareCoreError.invalidVaultKeyLength(vaultKey.count)
        }
        defer {
            // Scrub key bytes from transient Swift heap memory immediately after passing to Rust.
            vaultKey.resetBytes(in: 0..<vaultKey.count)
        }

        self.modelsDirectory = modelsDirectory
        self.vaultDirectory = vaultDirectory
        self.privacyMode = privacyMode
        self.maxContext = maxContext
        self.kvPrecision = kvPrecision

        let createdHandle: OpaquePointer? = vaultDirectory.path.withCString { vaultPtr in
            vaultKey.withUnsafeBytes { keyBuffer -> OpaquePointer? in
                let keyPtr = keyBuffer.bindMemory(to: UInt8.self).baseAddress
                return sw_mobile_init(
                    vaultPtr,
                    keyPtr,
                    SelfwareKeychainVaultKey.keyLength,
                    privacyMode.rawValue
                )
            }
        }

        guard let createdHandle else {
            throw SelfwareCoreError.initializationFailed
        }
        self.handle = createdHandle
    }

    deinit {
        destroy()
    }

    public func destroy() {
        lock.lock()
        defer { lock.unlock() }
        if let active = handle {
            sw_mobile_destroy(active)
            handle = nil
        }
    }

    public func probeDevice() throws -> DeviceProbeReport {
        let json = try invokeStringOperation("sw_mobile_probe_device_json") { h in
            sw_mobile_probe_device_json(h)
        }
        try checkFfiError(json)
        return try decode(DeviceProbeReport.self, from: json, operation: "sw_mobile_probe_device_json")
    }

    /// Discovers, SHA-256 verifies, and loads on-device FunctionGemma 270M + LFM3-1.7B GSQ-RCO weights.
    public func loadModels(modelsDir: URL) throws -> LoadedModelsReport {
        let json = try invokeStringOperation("sw_mobile_load_models") { h in
            modelsDir.path.withCString { dirPtr in
                sw_mobile_load_models(h, dirPtr)
            }
        }
        let report = try decode(LoadedModelsReport.self, from: json, operation: "sw_mobile_load_models")
        if !report.ok, let err = report.error, !err.isEmpty {
            throw SelfwareCoreError.backendError(err)
        }
        return report
    }

    /// Executes the full on-device Voice Morph loop (`sw_mobile_voice_command`):
    /// FunctionGemma 270M routing -> LFM3-1.7B GSQ-RCO build/morph -> live `RenderedAppState`.
    public func voiceCommand(
        transcript: String,
        activeAppId: String? = nil,
        onToken: ((String) -> Void)? = nil
    ) throws -> VoiceCommandResult {
        let box = onToken.map { cb in
            TokenCallbackBox { token in
                cb(token)
                return true
            }
        }
        let json: String
        if let box {
            json = try withExtendedLifetime(box) {
                let userData = Unmanaged.passUnretained(box).toOpaque()
                return try invokeStringOperation("sw_mobile_voice_command") { h in
                    transcript.withCString { transcriptPtr in
                        if let activeAppId, !activeAppId.isEmpty {
                            return activeAppId.withCString { appIdPtr in
                                sw_mobile_voice_command(
                                    h,
                                    transcriptPtr,
                                    appIdPtr,
                                    selfwareOnTokenTrampoline,
                                    userData
                                )
                            }
                        } else {
                            return sw_mobile_voice_command(
                                h,
                                transcriptPtr,
                                nil,
                                selfwareOnTokenTrampoline,
                                userData
                            )
                        }
                    }
                }
            }
        } else {
            json = try invokeStringOperation("sw_mobile_voice_command") { h in
                transcript.withCString { transcriptPtr in
                    if let activeAppId, !activeAppId.isEmpty {
                        return activeAppId.withCString { appIdPtr in
                            sw_mobile_voice_command(h, transcriptPtr, appIdPtr, nil, nil)
                        }
                    } else {
                        return sw_mobile_voice_command(h, transcriptPtr, nil, nil, nil)
                    }
                }
            }
        }
        let result = try decode(VoiceCommandResult.self, from: json, operation: "sw_mobile_voice_command")
        if !result.ok, let err = result.error, !err.isEmpty {
            throw SelfwareCoreError.backendError(err)
        }
        return result
    }

    /// Dispatches a native interactive widget action (`sw_mobile_dispatch_action`) against the
    /// encrypted micro-app store and returns the refreshed `RenderedAppState`.
    public func dispatchAction(
        appId: String,
        actionId: String,
        inputs: [String: Any] = [:],
        searchQuery: String? = nil,
        activeTab: String? = nil
    ) throws -> ActionDispatchResult {
        var payloadObj: [String: Any] = [
            "action_id": actionId,
            "inputs": inputs.mapValues { JsonValue.fromAny($0).toFoundationObject() },
        ]
        if let searchQuery {
            payloadObj["search_query"] = searchQuery
        }
        if let activeTab {
            payloadObj["active_tab"] = activeTab
        }

        let payloadData: Data
        do {
            payloadData = try JSONSerialization.data(withJSONObject: payloadObj, options: [])
        } catch {
            throw SelfwareCoreError.decodingFailed(
                operation: "sw_mobile_dispatch_action",
                detail: "Failed to encode action payload: \(error.localizedDescription)"
            )
        }
        guard let payloadJson = String(data: payloadData, encoding: .utf8) else {
            throw SelfwareCoreError.decodingFailed(
                operation: "sw_mobile_dispatch_action",
                detail: "Action payload UTF-8 encoding failed"
            )
        }

        let json = try invokeStringOperation("sw_mobile_dispatch_action") { h in
            appId.withCString { appIdPtr in
                payloadJson.withCString { payloadPtr in
                    sw_mobile_dispatch_action(h, appIdPtr, payloadPtr)
                }
            }
        }
        let result = try decode(ActionDispatchResult.self, from: json, operation: "sw_mobile_dispatch_action")
        if !result.ok, let err = result.error, !err.isEmpty {
            throw SelfwareCoreError.backendError(err)
        }
        return result
    }

    public func routeVoiceIntent(transcript: String) throws -> VoiceIntentResult {
        let json = try invokeStringOperation("sw_mobile_route_voice_intent") { h in
            transcript.withCString { cStr in
                sw_mobile_route_voice_intent(h, cStr)
            }
        }
        try checkFfiError(json)
        if let envelope = try? decode(FfiCommandEnvelope.self, from: json, operation: "sw_mobile_route_voice_intent") {
            return envelope.command
        }
        return try decode(VoiceIntentResult.self, from: json, operation: "sw_mobile_route_voice_intent")
    }

    public func buildOrEditMicroApp(
        appId: String,
        voiceInstruction: String,
        onToken: @escaping (String) -> Bool
    ) throws -> MicroAppBundle {
        let box = TokenCallbackBox(handler: onToken)
        let json = try withExtendedLifetime(box) {
            let userData = Unmanaged.passUnretained(box).toOpaque()
            return try invokeStringOperation("sw_mobile_build_or_edit_micro_app") { h in
                voiceInstruction.withCString { promptPtr in
                    if appId.isEmpty {
                        return sw_mobile_build_or_edit_micro_app(
                            h,
                            promptPtr,
                            nil,
                            nil,
                            selfwareOnTokenTrampoline,
                            userData
                        )
                    } else {
                        return appId.withCString { appIdPtr in
                            sw_mobile_build_or_edit_micro_app(
                                h,
                                promptPtr,
                                appIdPtr,
                                nil,
                                selfwareOnTokenTrampoline,
                                userData
                            )
                        }
                    }
                }
            }
        }
        try checkFfiError(json)
        if let env = try? decode(FfiBundleEnvelope.self, from: json, operation: "sw_mobile_build_or_edit_micro_app") {
            return env.bundle.withSnapshotVersions(env.snapshot_versions ?? [], renderedState: env.rendered_state)
        }
        return try decode(MicroAppBundle.self, from: json, operation: "sw_mobile_build_or_edit_micro_app")
    }

    public func listMicroApps() throws -> [MicroAppBundle] {
        let json = try invokeStringOperation("sw_mobile_list_micro_apps_json") { h in
            sw_mobile_list_micro_apps_json(h)
        }
        try checkFfiError(json)
        if let direct = try? decode([MicroAppBundle].self, from: json, operation: "sw_mobile_list_micro_apps_json") {
            return direct
        }
        if let env = try? decode(FfiAppsListEnvelope.self, from: json, operation: "sw_mobile_list_micro_apps_json") {
            return env.apps.compactMap { summary in
                try? getMicroApp(appId: summary.id)
            }
        }
        return []
    }

    public func getMicroApp(appId: String) throws -> MicroAppBundle {
        let json = try invokeStringOperation("sw_mobile_get_micro_app_json") { h in
            appId.withCString { appIdPtr in
                sw_mobile_get_micro_app_json(h, appIdPtr)
            }
        }
        try checkFfiError(json)
        if let env = try? decode(FfiBundleEnvelope.self, from: json, operation: "sw_mobile_get_micro_app_json") {
            return env.bundle.withSnapshotVersions(env.snapshot_versions ?? [], renderedState: env.rendered_state)
        }
        return try decode(MicroAppBundle.self, from: json, operation: "sw_mobile_get_micro_app_json")
    }

    public func rollbackMicroApp(appId: String) throws -> MicroAppBundle {
        let json = try invokeStringOperation("sw_mobile_rollback_micro_app") { h in
            appId.withCString { appIdPtr in
                // target_version == 0 rolls back atomically to the latest previous snapshot.
                sw_mobile_rollback_micro_app(h, appIdPtr, 0)
            }
        }
        try checkFfiError(json)
        if let env = try? decode(FfiBundleEnvelope.self, from: json, operation: "sw_mobile_rollback_micro_app") {
            return env.bundle.withSnapshotVersions(env.snapshot_versions ?? [], renderedState: env.rendered_state)
        }
        return try decode(MicroAppBundle.self, from: json, operation: "sw_mobile_rollback_micro_app")
    }

    public func privacyLedger() throws -> PrivacyLedger {
        let json = try invokeStringOperation("sw_mobile_privacy_ledger_json") { h in
            sw_mobile_privacy_ledger_json(h)
        }
        try checkFfiError(json)
        if let env = try? decode(FfiLedgerEnvelope.self, from: json, operation: "sw_mobile_privacy_ledger_json") {
            return env.ledger
        }
        return try decode(PrivacyLedger.self, from: json, operation: "sw_mobile_privacy_ledger_json")
    }

    public func onLifecycleEvent(_ event: MobileLifecycleEvent, thermalLevel: MobileThermalLevel) {
        lock.lock()
        defer { lock.unlock() }
        guard let active = handle else { return }
        _ = sw_mobile_on_lifecycle_event(active, UInt32(event.rawValue))
    }

    // MARK: - Private FFI Helpers

    private func invokeStringOperation(
        _ operation: String,
        body: (OpaquePointer) -> UnsafeMutablePointer<CChar>?
    ) throws -> String {
        lock.lock()
        defer { lock.unlock() }
        guard let active = handle else {
            throw SelfwareCoreError.handleDestroyed
        }
        guard let ownedPtr = body(active) else {
            throw SelfwareCoreError.nullResponse(operation: operation)
        }
        defer {
            sw_mobile_free_string(ownedPtr)
        }
        return String(cString: ownedPtr)
    }

    private func checkFfiError(_ json: String) throws {
        guard let data = json.data(using: .utf8),
              let envelope = try? decoder.decode(FfiErrorEnvelope.self, from: data),
              envelope.ok == false
        else { return }
        throw SelfwareCoreError.backendError(envelope.error ?? "Unknown Rust mobile core error")
    }

    private func decode<T: Decodable>(_ type: T.Type, from json: String, operation: String) throws -> T {
        guard let data = json.data(using: .utf8) else {
            throw SelfwareCoreError.decodingFailed(operation: operation, detail: "Invalid UTF-8 payload")
        }
        do {
            return try decoder.decode(T.self, from: data)
        } catch {
            throw SelfwareCoreError.decodingFailed(operation: operation, detail: error.localizedDescription)
        }
    }
}
