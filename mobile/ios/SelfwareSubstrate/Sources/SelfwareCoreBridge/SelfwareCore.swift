import CSelfwareMobile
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

    /// Marks local model and vault directories as excluded from iCloud / Finder backups.
    public static func ensureBackupExcludedDirectory(at url: URL) throws {
        let fm = FileManager.default
        if !fm.fileExists(atPath: url.path) {
            try fm.createDirectory(at: url, withIntermediateDirectories: true)
        }
        var mutableURL = url
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try mutableURL.setResourceValues(values)
    }
}

// MARK: - Declarative UI & Substrate Codable Models

/// All 15 native declarative widget types rendered at 120 Hz by `SubstrateRendererView`.
public enum UiNodeKind: String, Codable, CaseIterable, Sendable, Equatable {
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

/// Recursive declarative UI node supporting both `crates/selfware-mobile` (`type`, `content`,
/// `label`, `value_key`, `collection_key`, `item_template`, `submit_action_id`, `field_key`,
/// `action_id`, `prompt_hint`) and direct inline-data snapshots (`kind`, `items`, `points`, `rows`).
public struct UiNode: Codable, Identifiable, Equatable, Sendable {
    public let id: String
    public let kind: UiNodeKind
    public let title: String?
    public let text: String?
    public let value: String?
    public let unit: String?
    public let delta: String?
    public let placeholder: String?
    public let stateKey: String?
    public let action: String?
    public let prompt: String?
    public let durationSeconds: Int?
    public let spacing: Double?
    public let columns: [String]
    public let rows: [[String]]
    public let items: [UiListItem]
    public let points: [UiChartPoint]
    public let children: [UiNode]

    public init(
        id: String,
        kind: UiNodeKind,
        title: String? = nil,
        text: String? = nil,
        value: String? = nil,
        unit: String? = nil,
        delta: String? = nil,
        placeholder: String? = nil,
        stateKey: String? = nil,
        action: String? = nil,
        prompt: String? = nil,
        durationSeconds: Int? = nil,
        spacing: Double? = nil,
        columns: [String] = [],
        rows: [[String]] = [],
        items: [UiListItem] = [],
        points: [UiChartPoint] = [],
        children: [UiNode] = []
    ) {
        self.id = id
        self.kind = kind
        self.title = title
        self.text = text
        self.value = value
        self.unit = unit
        self.delta = delta
        self.placeholder = placeholder
        self.stateKey = stateKey
        self.action = action
        self.prompt = prompt
        self.durationSeconds = durationSeconds
        self.spacing = spacing
        self.columns = columns
        self.rows = rows
        self.items = items
        self.points = points
        self.children = children
    }

    enum CodingKeys: String, CodingKey {
        case id
        case kind, type
        case title, label, subtitle
        case text, content, markdown
        case value, value_key, default_value
        case unit
        case delta, trend_key
        case placeholder
        case stateKey, state_key, field_key, collection_key, series_key
        case action, action_id, submit_action_id, on_complete_action_id
        case prompt, prompt_hint
        case durationSeconds, duration_seconds
        case spacing
        case columns, headers
        case rows
        case items
        case points, series
        case children, item_template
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
                    debugDescription: "Expected 'type' or 'kind' matching one of the 15 UiNodeKind variants."
                )
            )
        }
        self.kind = decodedKind
        let decodedTitle = c.decodeFirst(String.self, forKeys: [.title, .label])
        self.title = decodedTitle
        self.id = c.decodeFirst(String.self, forKeys: [.id])
            ?? "\(decodedKind.rawValue)-\(decodedTitle ?? UUID().uuidString)"
        self.text = c.decodeFirst(String.self, forKeys: [.text, .content, .markdown, .subtitle])
        if let s = try? c.decodeIfPresent(String.self, forKey: .value) {
            self.value = s
        } else if let n = try? c.decodeIfPresent(Double.self, forKey: .value) {
            self.value = String(n)
        } else if let b = try? c.decodeIfPresent(Bool.self, forKey: .value) {
            self.value = b ? "true" : "false"
        } else if let b = try? c.decodeIfPresent(Bool.self, forKey: .default_value) {
            self.value = b ? "true" : "false"
        } else if let vk = try? c.decodeIfPresent(String.self, forKey: .value_key) {
            self.value = vk
        } else {
            self.value = nil
        }
        self.unit = try? c.decodeIfPresent(String.self, forKey: .unit)
        self.delta = c.decodeFirst(String.self, forKeys: [.delta, .trend_key])
        self.placeholder = try? c.decodeIfPresent(String.self, forKey: .placeholder)
        self.stateKey = c.decodeFirst(
            String.self,
            forKeys: [.stateKey, .state_key, .field_key, .collection_key, .series_key]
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
        } else if let objCols = try? c.decodeIfPresent([RustTableColumn].self, forKey: .columns) {
            self.columns = objCols.map(\.label)
        } else {
            self.columns = []
        }

        self.rows = (try? c.decodeIfPresent([[String]].self, forKey: .rows)) ?? []
        self.items = (try? c.decodeIfPresent([UiListItem].self, forKey: .items)) ?? []
        self.points = c.decodeFirst([UiChartPoint].self, forKeys: [.points, .series]) ?? []

        var decodedChildren = (try? c.decodeIfPresent([UiNode].self, forKey: .children)) ?? []
        if decodedChildren.isEmpty, let itemTemplate = try? c.decodeIfPresent(UiNode.self, forKey: .item_template) {
            decodedChildren = [itemTemplate]
        }
        self.children = decodedChildren
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(id, forKey: .id)
        try c.encode(kind, forKey: .type)
        try c.encodeIfPresent(title, forKey: .title)
        try c.encodeIfPresent(text, forKey: .text)
        try c.encodeIfPresent(value, forKey: .value)
        try c.encodeIfPresent(unit, forKey: .unit)
        try c.encodeIfPresent(delta, forKey: .delta)
        try c.encodeIfPresent(placeholder, forKey: .placeholder)
        try c.encodeIfPresent(stateKey, forKey: .state_key)
        try c.encodeIfPresent(action, forKey: .action_id)
        try c.encodeIfPresent(prompt, forKey: .prompt_hint)
        try c.encodeIfPresent(durationSeconds, forKey: .duration_seconds)
        try c.encodeIfPresent(spacing, forKey: .spacing)
        if !columns.isEmpty { try c.encode(columns, forKey: .columns) }
        if !rows.isEmpty { try c.encode(rows, forKey: .rows) }
        if !items.isEmpty { try c.encode(items, forKey: .items) }
        if !points.isEmpty { try c.encode(points, forKey: .points) }
        if !children.isEmpty { try c.encode(children, forKey: .children) }
    }

    /// Recursively counts all nodes in this subtree (bounded against pathological trees).
    public func totalNodeCount(maxDepth: Int = 32) -> Int {
        guard maxDepth > 0 else { return 1 }
        return 1 + children.reduce(0) { $0 + $1.totalNodeCount(maxDepth: maxDepth - 1) }
    }

    /// Collects the set of all widget kinds used in this subtree.
    public func distinctKinds(maxDepth: Int = 32) -> Set<UiNodeKind> {
        var set: Set<UiNodeKind> = [kind]
        guard maxDepth > 0 else { return set }
        for child in children {
            set.formUnion(child.distinctKinds(maxDepth: maxDepth - 1))
        }
        return set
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

    public init(
        appId: String,
        name: String,
        version: Int,
        summary: String,
        ui: UiNode,
        state: [String: String] = [:],
        previousVersions: [Int] = [],
        updatedAt: String? = nil
    ) {
        self.appId = appId
        self.name = name
        self.version = version
        self.summary = summary
        self.ui = ui
        self.state = state
        self.previousVersions = previousVersions
        self.updatedAt = updatedAt
    }

    public var canRollback: Bool {
        !previousVersions.isEmpty || version > 1
    }

    public func withSnapshotVersions(_ versions: [Int]) -> MicroAppBundle {
        MicroAppBundle(
            appId: appId,
            name: name,
            version: version,
            summary: summary,
            ui: ui,
            state: state,
            previousVersions: versions.isEmpty ? previousVersions : versions,
            updatedAt: updatedAt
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
        self.state = (try? c.decode([String: String].self, forKey: .state)) ?? [:]
        self.previousVersions =
            (try? c.decode([Int].self, forKey: .previousVersions))
            ?? (try? c.decode([Int].self, forKey: .previous_versions))
            ?? (try? c.decode([Int].self, forKey: .snapshot_versions))
            ?? []
        self.updatedAt =
            (try? c.decodeIfPresent(String.self, forKey: .updatedAt))
            ?? (try? c.decodeIfPresent(String.self, forKey: .updated_at))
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

// MARK: - Rust FFI JSON Envelopes (`crates/selfware-mobile/src/ffi.rs`)

private struct FfiErrorEnvelope: Decodable {
    let ok: Bool?
    let error: String?
}

private struct FfiBundleEnvelope: Decodable {
    let ok: Bool?
    let bundle: MicroAppBundle
    let snapshot_versions: [Int]?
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

        var vaultKey = try keychain.loadOrCreateKey32()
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
            return env.bundle.withSnapshotVersions(env.snapshot_versions ?? [])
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
            return env.bundle.withSnapshotVersions(env.snapshot_versions ?? [])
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
            return env.bundle.withSnapshotVersions(env.snapshot_versions ?? [])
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
