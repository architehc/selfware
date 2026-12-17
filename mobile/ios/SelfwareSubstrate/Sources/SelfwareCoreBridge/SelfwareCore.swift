import CSelfwareMobileABI
import CryptoKit
import Darwin
import Foundation
import LocalAuthentication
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
    case q4_0 = 4
    case gsqQ4_0 = 5
    case rotatedQ4K2V = 6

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
        case .q4_0:
            return "4-BIT Q4_0"
        case .gsqQ4_0:
            return "4-BIT GSQ Q4_0"
        case .rotatedQ4K2V:
            return "RotatedQ4K2V (K4/V2 TurboQuant)"
        }
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        if let raw = try? container.decode(UInt8.self) {
            guard let mode = KvPrecision(rawValue: raw) else {
                throw DecodingError.dataCorruptedError(
                    in: container,
                    debugDescription: "Unrecognized KvPrecision rawValue: \(raw)"
                )
            }
            self = mode
            return
        }
        if let text = try? container.decode(String.self) {
            switch text.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
            case "auto": self = .auto
            case "rotatedq4_0", "rotated_q4_0": self = .rotatedQ4_0
            case "rotated_q4k2v", "rotatedq4k2v": self = .rotatedQ4K2V
            case "q4_0": self = .q4_0
            case "gsq_q4_0", "gsqq4_0": self = .gsqQ4_0
            case "q8_0", "q8": self = .q8_0
            case "f16", "fp16": self = .f16
            default:
                throw DecodingError.dataCorruptedError(
                    in: container,
                    debugDescription: "Unrecognized KvPrecision string: \(text)"
                )
            }
            return
        }
        throw DecodingError.dataCorruptedError(
            in: container,
            debugDescription: "Expected UInt8 or String for KvPrecision"
        )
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
    case keyProvisioningLockFailed(String)
    case untrustedKeyProvenance(String)
    case biometricSignatureFailed(String)
    case operationCancelled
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
        case .keyProvisioningLockFailed(let detail):
            return "Key provisioning lock failed: \(detail)"
        case .untrustedKeyProvenance(let detail):
            return "Refusing non-hardware key provenance for remote approval: \(detail)"
        case .biometricSignatureFailed(let detail):
            return "Hardware biometric signing failed: \(detail)"
        case .operationCancelled:
            return "Native operation cancelled."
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

// MARK: - Key Provenance & Advisory Flock + NSLock Provisioning Serialization (P1 #6)

/// Explicit cryptographic key provenance tag (`AGENTS.md` Rule 3).
/// `.legacyMigrated` and `.keychainSoftware` keys are strictly refused for production remote approval release.
public enum KeyOriginProvenance: String, Codable, CaseIterable, Sendable, Equatable {
    case secureEnclaveHardware = "secure_enclave_hardware"
    case keychainSoftware = "keychain_software"
    case legacyMigrated = "legacy_migrated"

    /// Only hardware-backed Secure Enclave keys may release production remote approvals (`"once"`).
    public var isAllowedForRemoteApprovalRelease: Bool {
        self == .secureEnclaveHardware
    }

    public var displayBadge: String {
        switch self {
        case .secureEnclaveHardware:
            return "SECURE ENCLAVE P-256"
        case .keychainSoftware:
            return "KEYCHAIN SOFTWARE (NO REMOTE RELEASE)"
        case .legacyMigrated:
            return "LEGACY MIGRATED (BLOCKED FOR APPROVALS)"
        }
    }
}

/// Serializes all Keychain vault key and Secure Enclave biometric key provisioning across
/// concurrent threads (`NSLock` per canonical directory) and processes (POSIX `flock(LOCK_EX)`
/// on `<vaultDir>/.ios_key_provision.lock` opened `O_NOFOLLOW | O_CLOEXEC`, mode `0600`).
public enum KeyProvisioningCoordinator {
    public static let lockFilename = ".ios_key_provision.lock"
    private static let registryLock = NSLock()
    private static var dirLocks: [String: NSLock] = [:]

    private static func processLock(for canonicalDirPath: String) -> NSLock {
        registryLock.lock()
        defer { registryLock.unlock() }
        if let existing = dirLocks[canonicalDirPath] {
            return existing
        }
        let created = NSLock()
        dirLocks[canonicalDirPath] = created
        return created
    }

    public static func withExclusiveLock<T>(
        in directory: URL?,
        body: () throws -> T
    ) throws -> T {
        guard let directory else {
            let globalLock = processLock(for: "__global_keychain_only__")
            globalLock.lock()
            defer { globalLock.unlock() }
            return try body()
        }

        try SelfwareKeychainVaultKey.ensureBackupExcludedDirectory(at: directory)
        var dirStat = Darwin.stat()
        guard Darwin.lstat(directory.path, &dirStat) == 0,
              (dirStat.st_mode & S_IFMT) == S_IFDIR
        else {
            throw SelfwareCoreError.keyProvisioningLockFailed(
                "Refusing symlinked or non-regular provisioning directory '\(directory.path)'."
            )
        }

        let canonicalPath = directory.standardizedFileURL.resolvingSymlinksInPath().path
        let procLock = processLock(for: canonicalPath)
        procLock.lock()
        defer { procLock.unlock() }

        let lockURL = directory.appendingPathComponent(lockFilename, isDirectory: false)
        var existingLockStat = Darwin.stat()
        if Darwin.lstat(lockURL.path, &existingLockStat) == 0 {
            guard (existingLockStat.st_mode & S_IFMT) == S_IFREG, existingLockStat.st_nlink == 1 else {
                throw SelfwareCoreError.keyProvisioningLockFailed(
                    "Refusing symlinked, hardlinked, or non-regular lock file '\(lockURL.lastPathComponent)'."
                )
            }
        }

        let fd = Darwin.open(
            lockURL.path,
            O_CREAT | O_RDWR | O_NOFOLLOW | O_CLOEXEC,
            mode_t(0o600)
        )
        guard fd >= 0 else {
            let code = errno
            throw SelfwareCoreError.keyProvisioningLockFailed(
                "open(O_NOFOLLOW) failed on '\(lockURL.lastPathComponent)' (errno \(code))."
            )
        }
        let cFlock: (Int32, Int32) -> Int32 = flock
        defer {
            _ = cFlock(fd, LOCK_UN)
            _ = Darwin.close(fd)
        }

        var openedStat = Darwin.stat()
        guard Darwin.fstat(fd, &openedStat) == 0,
              (openedStat.st_mode & S_IFMT) == S_IFREG,
              openedStat.st_nlink == 1
        else {
            throw SelfwareCoreError.keyProvisioningLockFailed(
                "Lock descriptor failed regular single-link verification."
            )
        }

        guard cFlock(fd, LOCK_EX) == 0 else {
            let code = errno
            throw SelfwareCoreError.keyProvisioningLockFailed(
                "flock(LOCK_EX) failed on '\(lockURL.lastPathComponent)' (errno \(code))."
            )
        }

        return try body()
    }
}

// MARK: - Secure Keychain 32-Byte AES-256 Vault Key Provisioning

/// Measured storage protection and backup-exclusion provenance for the 32-byte vault key (`AGENTS.md` Rule 3 & 4).
/// Attributes remain `nil` unless read directly from `SecItemCopyMatching` or `lstat` + `URLResourceValues`.
public struct VaultKeyLoadProvenance: Equatable, Sendable {
    public let fromKeychain: Bool
    public let keyOrigin: KeyOriginProvenance
    public let measuredKeychainAccessibleClass: String?
    public let measuredKeychainSynchronizable: Bool?
    public let measuredBackupExcluded: Bool?
    public let measuredFallbackFileModeOctal: Int?

    public init(
        fromKeychain: Bool,
        keyOrigin: KeyOriginProvenance? = nil,
        measuredKeychainAccessibleClass: String? = nil,
        measuredKeychainSynchronizable: Bool? = nil,
        measuredBackupExcluded: Bool? = nil,
        measuredFallbackFileModeOctal: Int? = nil
    ) {
        self.fromKeychain = fromKeychain
        if let keyOrigin {
            self.keyOrigin = keyOrigin
        } else if fromKeychain {
            if let cls = measuredKeychainAccessibleClass, !cls.hasSuffix("ThisDeviceOnly") {
                self.keyOrigin = .legacyMigrated
            } else if measuredKeychainSynchronizable == true {
                self.keyOrigin = .legacyMigrated
            } else {
                self.keyOrigin = .keychainSoftware
            }
        } else {
            self.keyOrigin = .keychainSoftware
        }
        self.measuredKeychainAccessibleClass = measuredKeychainAccessibleClass
        self.measuredKeychainSynchronizable = measuredKeychainSynchronizable
        self.measuredBackupExcluded = measuredBackupExcluded
        self.measuredFallbackFileModeOctal = measuredFallbackFileModeOctal
    }
}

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

    /// Maps Apple Security.framework `kSecAttrAccessible*` constants to canonical human-readable class names.
    public static func describeAccessibleAttribute(_ raw: Any?) -> String? {
        guard let value = raw as? String else { return nil }
        let trimmed = value.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        if trimmed == (kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly as String)
            || trimmed == "AfterFirstUnlockThisDeviceOnly"
        {
            return "AfterFirstUnlockThisDeviceOnly"
        }
        if trimmed == (kSecAttrAccessibleWhenUnlockedThisDeviceOnly as String)
            || trimmed == "WhenUnlockedThisDeviceOnly"
        {
            return "WhenUnlockedThisDeviceOnly"
        }
        if trimmed == (kSecAttrAccessibleWhenPasscodeSetThisDeviceOnly as String)
            || trimmed == "WhenPasscodeSetThisDeviceOnly"
        {
            return "WhenPasscodeSetThisDeviceOnly"
        }
        if trimmed == (kSecAttrAccessibleAfterFirstUnlock as String)
            || trimmed == "AfterFirstUnlock"
        {
            return "AfterFirstUnlock"
        }
        if trimmed == (kSecAttrAccessibleWhenUnlocked as String)
            || trimmed == "WhenUnlocked"
        {
            return "WhenUnlocked"
        }
        if trimmed == "dku" || trimmed == "AlwaysThisDeviceOnly" {
            return "AlwaysThisDeviceOnly"
        }
        if trimmed == "dk" || trimmed == "Always" {
            return "Always"
        }
        return trimmed
    }

    public static let provenanceCommentV2 = "selfware-key-provenance:v2:keychain_software"

    /// Inspects raw `SecItemCopyMatching` attributes without fabricating unread fields.
    public static func inspectKeychainAttributes(_ dict: [String: Any]) -> VaultKeyLoadProvenance {
        let accessibleClass = describeAccessibleAttribute(dict[kSecAttrAccessible as String])
        let syncVal: Bool? = {
            if let b = dict[kSecAttrSynchronizable as String] as? Bool {
                return b
            }
            if let num = dict[kSecAttrSynchronizable as String] as? NSNumber {
                return num.boolValue
            }
            return nil
        }()
        let backupExcluded: Bool? = {
            if syncVal == true {
                return false
            }
            guard let cls = accessibleClass, let syncVal else {
                return nil
            }
            return !syncVal && cls.hasSuffix("ThisDeviceOnly")
        }()
        let tokenId = dict[kSecAttrTokenID as String] as? String
        let comment = dict[kSecAttrComment as String] as? String
        let origin: KeyOriginProvenance = {
            if tokenId == (kSecAttrTokenIDSecureEnclave as String) {
                return .secureEnclaveHardware
            }
            if syncVal == true {
                return .legacyMigrated
            }
            if let cls = accessibleClass, !cls.hasSuffix("ThisDeviceOnly") {
                return .legacyMigrated
            }
            if let comment, comment.contains("legacy_migrated") {
                return .legacyMigrated
            }
            return .keychainSoftware
        }()
        return VaultKeyLoadProvenance(
            fromKeychain: true,
            keyOrigin: origin,
            measuredKeychainAccessibleClass: accessibleClass,
            measuredKeychainSynchronizable: syncVal,
            measuredBackupExcluded: backupExcluded,
            measuredFallbackFileModeOctal: nil
        )
    }

    /// Inspects on-disk POSIX permissions (`lstat` regular-file `mode & 0o777`) and `isExcludedFromBackup` resource flag.
    public static func inspectFallbackFileProvenance(at url: URL) -> VaultKeyLoadProvenance {
        var st = Darwin.stat()
        let modeOctal: Int?
        if Darwin.lstat(url.path, &st) == 0 && (st.st_mode & S_IFMT) == S_IFREG {
            modeOctal = Int(st.st_mode & 0o777)
        } else {
            modeOctal = nil
        }
        var probeURL = url
        probeURL.removeAllCachedResourceValues()
        let excluded = (try? probeURL.resourceValues(forKeys: [.isExcludedFromBackupKey]))?.isExcludedFromBackup
        return VaultKeyLoadProvenance(
            fromKeychain: false,
            measuredKeychainAccessibleClass: nil,
            measuredKeychainSynchronizable: nil,
            measuredBackupExcluded: excluded,
            measuredFallbackFileModeOctal: modeOctal
        )
    }

    /// Loads an existing 32-byte key from Keychain, or generates and stores a new one atomically
    /// under `KeyProvisioningCoordinator` (`NSLock` + advisory `flock(LOCK_EX)` when `lockDirectory` is provided),
    /// returning measured Keychain attributes read back via `SecItemCopyMatching`.
    public func loadOrCreateKey32WithProvenance(
        lockDirectory: URL? = nil
    ) throws -> (key: Data, provenance: VaultKeyLoadProvenance) {
        try KeyProvisioningCoordinator.withExclusiveLock(in: lockDirectory) {
            try loadOrCreateKey32Unlocked()
        }
    }

    private func loadOrCreateKey32Unlocked() throws -> (key: Data, provenance: VaultKeyLoadProvenance) {
        if let existing = try loadExistingKeyWithProvenance() {
            guard existing.key.count == Self.keyLength else {
                throw SelfwareCoreError.invalidVaultKeyLength(existing.key.count)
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
            kSecAttrComment as String: Self.provenanceCommentV2,
            kSecValueData as String: rawKey,
            // Strictly bound to this physical device; never synced to iCloud Keychain or backups.
            kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
            kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
        ]

        let addStatus = SecItemAdd(addQuery as CFDictionary, nil)
        if addStatus == errSecDuplicateItem {
            if let existing = try loadExistingKeyWithProvenance(), existing.key.count == Self.keyLength {
                return existing
            }
        }
        guard addStatus == errSecSuccess else {
            throw SelfwareCoreError.keychainFailure(addStatus)
        }
        if let verified = try? loadExistingKeyWithProvenance(), verified.key.count == Self.keyLength {
            return verified
        }
        return (rawKey, VaultKeyLoadProvenance(fromKeychain: true, keyOrigin: .keychainSoftware))
    }

    /// Loads an existing 32-byte key from Keychain, or generates and stores a new one atomically.
    public func loadOrCreateKey32() throws -> Data {
        try loadOrCreateKey32WithProvenance().key
    }

    private func loadExistingKeyWithProvenance() throws -> (key: Data, provenance: VaultKeyLoadProvenance)? {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: account,
            kSecAttrSynchronizable as String: kSecAttrSynchronizableAny,
            kSecReturnData as String: kCFBooleanTrue as Any,
            kSecReturnAttributes as String: kCFBooleanTrue as Any,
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
        if let dict = item as? [String: Any], let data = dict[kSecValueData as String] as? Data {
            return (data, Self.inspectKeychainAttributes(dict))
        }
        if let data = item as? Data {
            return (data, VaultKeyLoadProvenance(fromKeychain: true))
        }
        return nil
    }

    #if os(macOS) || targetEnvironment(simulator)
    /// Development preview / unsigned simulator helper returning measured Keychain or fallback-file provenance,
    /// serialized under `KeyProvisioningCoordinator` (`NSLock` + advisory `flock(LOCK_EX)`).
    public func loadOrCreateKey32WithDevelopmentFallbackWithProvenance(
        fallbackFileURL: URL
    ) throws -> (key: Data, provenance: VaultKeyLoadProvenance) {
        let lockDir = fallbackFileURL.deletingLastPathComponent()
        return try KeyProvisioningCoordinator.withExclusiveLock(in: lockDir) {
            do {
                return try loadOrCreateKey32Unlocked()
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
                    var st = Darwin.stat()
                    guard Darwin.lstat(fallbackFileURL.path, &st) == 0,
                          (st.st_mode & S_IFMT) == S_IFREG
                    else {
                        throw SelfwareCoreError.keyProvisioningLockFailed(
                            "Refusing symlinked or non-regular fallback key file '\(fallbackFileURL.lastPathComponent)'."
                        )
                    }
                    let existing = try Data(contentsOf: fallbackFileURL)
                    guard existing.count == Self.keyLength else {
                        throw SelfwareCoreError.invalidVaultKeyLength(existing.count)
                    }
                    let provenance = Self.inspectFallbackFileProvenance(at: fallbackFileURL)
                    return (existing, provenance)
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
                let provenance = Self.inspectFallbackFileProvenance(at: fallbackFileURL)
                return (rawKey, provenance)
            }
        }
    }

    /// Development preview / unsigned simulator helper: attempts platform Keychain first, and ONLY if
    /// an unsigned macOS SwiftPM executable or unsigned iOS Simulator build lacks Keychain entitlements
    /// (`errSecMissingEntitlement`, `-34018`), falls back to an owner-only (`0600`), backup-excluded
    /// 32-byte key file inside the local vault directory. Physical iOS devices NEVER use this fallback.
    public func loadOrCreateKey32WithDevelopmentFallback(fallbackFileURL: URL) throws -> (key: Data, fromKeychain: Bool) {
        let loaded = try loadOrCreateKey32WithDevelopmentFallbackWithProvenance(fallbackFileURL: fallbackFileURL)
        return (loaded.key, loaded.provenance.fromKeychain)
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

/// All 27 native declarative widget types rendered at 120 Hz by `SubstrateRendererView`
/// (15 original primitives + 9 Phase 4 interactive controls + 3 M2.2 parity widgets).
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
    // M2.2 27-Widget Parity 3
    case suggestionChips = "SuggestionChips"
    case kanbanBoard = "KanbanBoard"
    case flashcardDeck = "FlashcardDeck"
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

/// Recursive declarative UI node supporting all 27 `UiNodeKind` widgets across both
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
    // M2.2 parity widget properties (SuggestionChips, KanbanBoard, FlashcardDeck)
    public let sourceKey: String?
    public let maxChips: Int?
    public let titleField: String?
    public let statusField: String?
    public let moveActionId: String?
    public let frontField: String?
    public let backField: String?
    public let stabilityField: String?
    public let difficultyField: String?
    public let dueField: String?
    public let reviewActionId: String?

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
        filterFields: [String] = [],
        sourceKey: String? = nil,
        maxChips: Int? = nil,
        titleField: String? = nil,
        statusField: String? = nil,
        moveActionId: String? = nil,
        frontField: String? = nil,
        backField: String? = nil,
        stabilityField: String? = nil,
        difficultyField: String? = nil,
        dueField: String? = nil,
        reviewActionId: String? = nil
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
        self.sourceKey = sourceKey
        self.maxChips = maxChips
        self.titleField = titleField
        self.statusField = statusField
        self.moveActionId = moveActionId
        self.frontField = frontField
        self.backField = backField
        self.stabilityField = stabilityField
        self.difficultyField = difficultyField
        self.dueField = dueField
        self.reviewActionId = reviewActionId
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
        case sourceKey, source_key, key
        case maxChips, max_chips
        case titleField, title_field
        case statusField, status_field
        case moveActionId, move_action_id
        case frontField, front_field
        case backField, back_field
        case stabilityField, stability_field
        case difficultyField, difficulty_field
        case dueField, due_field
        case reviewActionId, review_action_id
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
                    debugDescription: "Expected 'type' or 'kind' matching one of the 27 UiNodeKind variants."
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
        self.sourceKey = c.decodeFirst(String.self, forKeys: [.source_key, .sourceKey, .key, .value_key, .valueKey])
        self.maxChips = c.decodeFirst(Int.self, forKeys: [.max_chips, .maxChips])
        self.titleField = c.decodeFirst(String.self, forKeys: [.title_field, .titleField])
        self.statusField = c.decodeFirst(String.self, forKeys: [.status_field, .statusField])
        self.moveActionId = c.decodeFirst(String.self, forKeys: [.move_action_id, .moveActionId])
        self.frontField = c.decodeFirst(String.self, forKeys: [.front_field, .frontField])
        self.backField = c.decodeFirst(String.self, forKeys: [.back_field, .backField])
        self.stabilityField = c.decodeFirst(String.self, forKeys: [.stability_field, .stabilityField])
        self.difficultyField = c.decodeFirst(String.self, forKeys: [.difficulty_field, .difficultyField])
        self.dueField = c.decodeFirst(String.self, forKeys: [.due_field, .dueField])
        self.reviewActionId = c.decodeFirst(String.self, forKeys: [.review_action_id, .reviewActionId])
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
        try c.encodeIfPresent(sourceKey, forKey: .source_key)
        try c.encodeIfPresent(maxChips, forKey: .max_chips)
        try c.encodeIfPresent(titleField, forKey: .title_field)
        try c.encodeIfPresent(statusField, forKey: .status_field)
        try c.encodeIfPresent(moveActionId, forKey: .move_action_id)
        try c.encodeIfPresent(frontField, forKey: .front_field)
        try c.encodeIfPresent(backField, forKey: .back_field)
        try c.encodeIfPresent(stabilityField, forKey: .stability_field)
        try c.encodeIfPresent(difficultyField, forKey: .difficulty_field)
        try c.encodeIfPresent(dueField, forKey: .due_field)
        try c.encodeIfPresent(reviewActionId, forKey: .review_action_id)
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
        let rawSha256 = (try? c.decode(String.self, forKey: .sha256)) ?? ""
        let trimmedSha256 = rawSha256.trimmingCharacters(in: .whitespacesAndNewlines)
        self.sha256 = trimmedSha256
        let decodedVerified =
            (try? c.decode(Bool.self, forKey: .sha256Verified))
            ?? (try? c.decode(Bool.self, forKey: .sha256_verified))
            ?? false
        let hasBlankExplicitSha256 = c.contains(.sha256) && trimmedSha256.isEmpty
        self.sha256Verified = hasBlankExplicitSha256 ? false : decodedVerified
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

public enum LedgerSecurityStatus: String, Codable, Sendable, Equatable {
    case measured = "measured"
    case unknownBlocked = "unknown_blocked"
}

public struct PrivacyLedger: Codable, Equatable, Sendable {
    public let privacyMode: PrivacyMode
    public let airGapLocked: Bool
    public let cloudBytesSent: UInt64
    public let lanBytesSent: UInt64
    public let cloudBytesMeasured: Bool
    public let lanBytesMeasured: Bool
    public let securityStatus: LedgerSecurityStatus
    public let onDeviceVoiceOnly: Bool
    public let egressBlocks: UInt64
    public let kvPrecision: KvPrecision?
    public let kvCacheBytes: UInt64?
    public let kvCompressionRatio: Double?
    public let vaultEncrypted: Bool?
    public let activeModels: [VerifiedModelEntry]
    public let lastAuditTimestamp: String?

    public init(
        privacyMode: PrivacyMode,
        airGapLocked: Bool,
        cloudBytesSent: UInt64,
        lanBytesSent: UInt64,
        cloudBytesMeasured: Bool = true,
        lanBytesMeasured: Bool = true,
        securityStatus: LedgerSecurityStatus = .measured,
        onDeviceVoiceOnly: Bool = true,
        egressBlocks: UInt64 = 0,
        kvPrecision: KvPrecision? = nil,
        kvCacheBytes: UInt64? = nil,
        kvCompressionRatio: Double? = nil,
        vaultEncrypted: Bool? = nil,
        activeModels: [VerifiedModelEntry],
        lastAuditTimestamp: String? = nil
    ) {
        self.privacyMode = privacyMode
        self.airGapLocked = airGapLocked
        self.cloudBytesSent = cloudBytesSent
        self.lanBytesSent = lanBytesSent
        self.cloudBytesMeasured = cloudBytesMeasured
        self.lanBytesMeasured = lanBytesMeasured
        self.securityStatus = securityStatus
        self.onDeviceVoiceOnly = onDeviceVoiceOnly
        self.egressBlocks = egressBlocks
        self.kvPrecision = kvPrecision
        self.kvCacheBytes = kvCacheBytes
        self.kvCompressionRatio = kvCompressionRatio
        self.vaultEncrypted = vaultEncrypted
        self.activeModels = activeModels
        self.lastAuditTimestamp = lastAuditTimestamp
    }

    public static func unknownBlocked() -> PrivacyLedger {
        PrivacyLedger(
            privacyMode: .sovereignDeviceOnly,
            airGapLocked: false,
            cloudBytesSent: 0,
            lanBytesSent: 0,
            cloudBytesMeasured: false,
            lanBytesMeasured: false,
            securityStatus: .unknownBlocked,
            onDeviceVoiceOnly: false,
            egressBlocks: 0,
            activeModels: []
        )
    }

    public var isFailClosedBlocked: Bool {
        securityStatus == .unknownBlocked || !cloudBytesMeasured || !lanBytesMeasured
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

    private static func parsePrivacyModeString(_ raw: String) -> PrivacyMode? {
        switch raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "sovereign_device_only", "sovereigndeviceonly":
            return .sovereignDeviceOnly
        case "allow_private_lan_pairing", "allowprivatelanpairing":
            return .allowPrivateLanPairing
        default:
            return nil
        }
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        var parsedMode: PrivacyMode?
        if let raw = (try? c.decode(UInt8.self, forKey: .privacyMode))
            ?? (try? c.decode(UInt8.self, forKey: .privacy_mode))
        {
            parsedMode = PrivacyMode(rawValue: raw)
        } else if let str = (try? c.decode(String.self, forKey: .privacyMode))
            ?? (try? c.decode(String.self, forKey: .privacy_mode))
        {
            parsedMode = Self.parsePrivacyModeString(str)
        }

        let decodedCloud =
            (try? c.decode(UInt64.self, forKey: .cloudBytesSent))
            ?? (try? c.decode(UInt64.self, forKey: .cloud_bytes_sent))
        let decodedLan =
            (try? c.decode(UInt64.self, forKey: .lanBytesSent))
            ?? (try? c.decode(UInt64.self, forKey: .lan_bytes_sent))

        let hasValidMode = parsedMode != nil
        let hasValidCloud = decodedCloud != nil
        let hasValidLan = decodedLan != nil
        let integrityOk = hasValidMode && hasValidCloud && hasValidLan

        self.privacyMode = parsedMode ?? .sovereignDeviceOnly
        self.cloudBytesMeasured = hasValidCloud
        self.lanBytesMeasured = hasValidLan
        self.securityStatus = integrityOk ? .measured : .unknownBlocked
        self.cloudBytesSent = decodedCloud ?? 0
        self.lanBytesSent = decodedLan ?? 0
        if integrityOk {
            self.airGapLocked =
                (try? c.decode(Bool.self, forKey: .airGapLocked))
                ?? (try? c.decode(Bool.self, forKey: .air_gap_locked))
                ?? (try? c.decode(Bool.self, forKey: .airgapped))
                ?? (self.privacyMode == .sovereignDeviceOnly)
            self.onDeviceVoiceOnly =
                (try? c.decode(Bool.self, forKey: .onDeviceVoiceOnly))
                ?? (try? c.decode(Bool.self, forKey: .on_device_voice_only))
                ?? true
        } else {
            // Fail closed: missing/corrupt security counters NEVER synthesize locked/safe status!
            self.airGapLocked = false
            self.onDeviceVoiceOnly = false
        }
        self.egressBlocks =
            (try? c.decode(UInt64.self, forKey: .egressBlocks))
            ?? (try? c.decode(UInt64.self, forKey: .egress_blocks))
            ?? 0
        self.kvPrecision =
            (try? c.decode(KvPrecision.self, forKey: .kvPrecision))
            ?? (try? c.decode(KvPrecision.self, forKey: .kv_precision))
        self.kvCacheBytes =
            (try? c.decode(UInt64.self, forKey: .kvCacheBytes))
            ?? (try? c.decode(UInt64.self, forKey: .kv_cache_bytes))
        self.kvCompressionRatio =
            (try? c.decode(Double.self, forKey: .kvCompressionRatio))
            ?? (try? c.decode(Double.self, forKey: .kv_compression_ratio))
        self.vaultEncrypted =
            (try? c.decode(Bool.self, forKey: .vaultEncrypted))
            ?? (try? c.decode(Bool.self, forKey: .vault_encrypted))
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
        if securityStatus == .measured {
            try c.encode(privacyMode.rawValue, forKey: .privacy_mode)
            try c.encode(airGapLocked, forKey: .air_gap_locked)
            if cloudBytesMeasured {
                try c.encode(cloudBytesSent, forKey: .cloud_bytes_sent)
            }
            if lanBytesMeasured {
                try c.encode(lanBytesSent, forKey: .lan_bytes_sent)
            }
            try c.encode(onDeviceVoiceOnly, forKey: .on_device_voice_only)
        }
        try c.encode(egressBlocks, forKey: .egress_blocks)
        try c.encodeIfPresent(kvPrecision?.rawValue, forKey: .kv_precision)
        try c.encodeIfPresent(kvCacheBytes, forKey: .kv_cache_bytes)
        try c.encodeIfPresent(kvCompressionRatio, forKey: .kv_compression_ratio)
        try c.encodeIfPresent(vaultEncrypted, forKey: .vault_encrypted)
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
    public let recommendedKvPrecision: KvPrecision?
    public let recommendedMaxContext: UInt32
    public let gpuBackend: String

    public init(
        totalRamBytes: UInt64,
        availableRamBytes: UInt64,
        jetsamTier: String,
        recommendedKvPrecision: KvPrecision? = nil,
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
        try c.encodeIfPresent(recommendedKvPrecision?.rawValue, forKey: .recommended_kv_precision)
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

    enum CodingKeys: String, CodingKey {
        case models_dir
        case residency_policy
        case residency
        case router_loaded
        case router_ready
        case router_backend
        case builder_available
        case builder_loaded
        case builder_ready
        case builder_backend
        case backend
        case kv_precision
        case verified_badges
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.models_dir = try? c.decodeIfPresent(String.self, forKey: .models_dir)
        self.residency_policy = try? c.decodeIfPresent(String.self, forKey: .residency_policy)
        self.residency = try? c.decodeIfPresent(String.self, forKey: .residency)
        self.router_loaded = try? c.decodeIfPresent(Bool.self, forKey: .router_loaded)
        self.router_ready = try? c.decodeIfPresent(Bool.self, forKey: .router_ready)
        self.router_backend = try? c.decodeIfPresent(String.self, forKey: .router_backend)
        self.builder_available = try? c.decodeIfPresent(Bool.self, forKey: .builder_available)
        self.builder_loaded = try? c.decodeIfPresent(Bool.self, forKey: .builder_loaded)
        self.builder_ready = try? c.decodeIfPresent(Bool.self, forKey: .builder_ready)
        self.builder_backend = try? c.decodeIfPresent(String.self, forKey: .builder_backend)
        self.backend = try? c.decodeIfPresent(String.self, forKey: .backend)
        self.kv_precision = try? c.decode(KvPrecision.self, forKey: .kv_precision)
        self.verified_badges = try? c.decodeIfPresent([VerifiedModelEntry].self, forKey: .verified_badges)
    }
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
    public let kvPrecision: KvPrecision?
    public let verifiedModels: [VerifiedModelEntry]
    public let memoryMode: String
    public let error: String?

    public init(
        ok: Bool,
        modelsDir: String,
        routerReady: Bool,
        builderReady: Bool,
        backend: String,
        kvPrecision: KvPrecision? = nil,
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
                    role: "unverified-local-model",
                    quantization: "gguf",
                    sizeBytes: 0,
                    sha256: "",
                    sha256Verified: false,
                    loaded: false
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
        try c.encodeIfPresent(kvPrecision?.rawValue, forKey: .kv_precision)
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

// MARK: - JEPA Encoder-Only Next-Step Prediction Models (`crates/selfware-mobile/src/jepa_predictor.rs`)

public struct JepaSpokenClause: Codable, Equatable, Sendable {
    public let text: String
    public let pitchMultiplier: Double
    public let rateMultiplier: Double
    public let pauseAfterMs: UInt32
    public let visemeHint: String

    public init(
        text: String,
        pitchMultiplier: Double = 1.0,
        rateMultiplier: Double = 1.0,
        pauseAfterMs: UInt32 = 0,
        visemeHint: String = "rest"
    ) {
        self.text = text
        self.pitchMultiplier = pitchMultiplier
        self.rateMultiplier = rateMultiplier
        self.pauseAfterMs = pauseAfterMs
        self.visemeHint = visemeHint
    }

    enum CodingKeys: String, CodingKey {
        case text
        case pitchMultiplier, pitch_multiplier
        case rateMultiplier, rate_multiplier
        case pauseAfterMs, pause_after_ms
        case visemeHint, viseme_hint
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.text = (try? c.decode(String.self, forKey: .text)) ?? ""
        self.pitchMultiplier = c.decodeFirst(Double.self, forKeys: [.pitch_multiplier, .pitchMultiplier]) ?? 1.0
        self.rateMultiplier = c.decodeFirst(Double.self, forKeys: [.rate_multiplier, .rateMultiplier]) ?? 1.0
        self.pauseAfterMs = c.decodeFirst(UInt32.self, forKeys: [.pause_after_ms, .pauseAfterMs]) ?? 0
        self.visemeHint = c.decodeFirst(String.self, forKeys: [.viseme_hint, .visemeHint]) ?? "rest"
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(text, forKey: .text)
        try c.encode(pitchMultiplier, forKey: .pitch_multiplier)
        try c.encode(rateMultiplier, forKey: .rate_multiplier)
        try c.encode(pauseAfterMs, forKey: .pause_after_ms)
        try c.encode(visemeHint, forKey: .viseme_hint)
    }
}

public struct JepaNaturalVoicePlan: Codable, Equatable, Sendable {
    public let fullText: String
    public let clauses: [JepaSpokenClause]
    public let estimatedTotalMs: UInt32
    public let planningLatencyUs: UInt64

    public init(
        fullText: String,
        clauses: [JepaSpokenClause] = [],
        estimatedTotalMs: UInt32 = 0,
        planningLatencyUs: UInt64 = 0
    ) {
        self.fullText = fullText
        self.clauses = clauses
        self.estimatedTotalMs = estimatedTotalMs
        self.planningLatencyUs = planningLatencyUs
    }

    enum CodingKeys: String, CodingKey {
        case fullText, full_text
        case clauses
        case estimatedTotalMs, estimated_total_ms
        case planningLatencyUs, planning_latency_us
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.fullText = c.decodeFirst(String.self, forKeys: [.full_text, .fullText]) ?? ""
        self.clauses = (try? c.decodeIfPresent([JepaSpokenClause].self, forKey: .clauses)) ?? []
        self.estimatedTotalMs = c.decodeFirst(UInt32.self, forKeys: [.estimated_total_ms, .estimatedTotalMs]) ?? 0
        self.planningLatencyUs = c.decodeFirst(UInt64.self, forKeys: [.planning_latency_us, .planningLatencyUs]) ?? 0
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(fullText, forKey: .full_text)
        try c.encode(clauses, forKey: .clauses)
        try c.encode(estimatedTotalMs, forKey: .estimated_total_ms)
        try c.encode(planningLatencyUs, forKey: .planning_latency_us)
    }
}

public struct JepaNextStepSuggestion: Codable, Identifiable, Equatable, Sendable {
    public let id: String
    public let chipLabel: String
    public let voicePrompt: String
    public let rationale: String
    public let confidence: Double
    public let energyScore: Double

    public init(
        id: String,
        chipLabel: String,
        voicePrompt: String,
        rationale: String,
        confidence: Double,
        energyScore: Double
    ) {
        self.id = id
        self.chipLabel = chipLabel
        self.voicePrompt = voicePrompt
        self.rationale = rationale
        self.confidence = confidence
        self.energyScore = energyScore
    }

    enum CodingKeys: String, CodingKey {
        case id
        case chipLabel, chip_label
        case voicePrompt, voice_prompt
        case rationale
        case confidence
        case energyScore, energy_score
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.id = (try? c.decode(String.self, forKey: .id)) ?? UUID().uuidString
        self.chipLabel = c.decodeFirst(String.self, forKeys: [.chip_label, .chipLabel]) ?? ""
        self.voicePrompt = c.decodeFirst(String.self, forKeys: [.voice_prompt, .voicePrompt]) ?? ""
        self.rationale = (try? c.decode(String.self, forKey: .rationale)) ?? ""
        self.confidence = (try? c.decode(Double.self, forKey: .confidence)) ?? 0.0
        self.energyScore = c.decodeFirst(Double.self, forKeys: [.energy_score, .energyScore]) ?? 0.0
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(id, forKey: .id)
        try c.encode(chipLabel, forKey: .chip_label)
        try c.encode(voicePrompt, forKey: .voice_prompt)
        try c.encode(rationale, forKey: .rationale)
        try c.encode(confidence, forKey: .confidence)
        try c.encode(energyScore, forKey: .energy_score)
    }
}

public struct JepaPredictionReport: Codable, Equatable, Sendable {
    public let suggestions: [JepaNextStepSuggestion]
    public let speculativeVoiceAck: JepaNaturalVoicePlan
    public let encoderLatencyUs: UInt64
    public let generatedTokens: Int
    public let modelFootprintBytes: Int
    public let neuralFusionUsed: Bool
    public let latentDim: Int

    public init(
        suggestions: [JepaNextStepSuggestion] = [],
        speculativeVoiceAck: JepaNaturalVoicePlan = JepaNaturalVoicePlan(fullText: ""),
        encoderLatencyUs: UInt64 = 0,
        generatedTokens: Int = 0,
        modelFootprintBytes: Int = 0,
        neuralFusionUsed: Bool = false,
        latentDim: Int = 128
    ) {
        self.suggestions = suggestions
        self.speculativeVoiceAck = speculativeVoiceAck
        self.encoderLatencyUs = encoderLatencyUs
        self.generatedTokens = generatedTokens
        self.modelFootprintBytes = modelFootprintBytes
        self.neuralFusionUsed = neuralFusionUsed
        self.latentDim = latentDim
    }

    enum CodingKeys: String, CodingKey {
        case suggestions
        case speculativeVoiceAck, speculative_voice_ack
        case encoderLatencyUs, encoder_latency_us
        case generatedTokens, generated_tokens
        case modelFootprintBytes, model_footprint_bytes
        case neuralFusionUsed, neural_fusion_used
        case latentDim, latent_dim
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.suggestions = (try? c.decodeIfPresent([JepaNextStepSuggestion].self, forKey: .suggestions)) ?? []
        self.speculativeVoiceAck = c.decodeFirst(
            JepaNaturalVoicePlan.self,
            forKeys: [.speculative_voice_ack, .speculativeVoiceAck]
        ) ?? JepaNaturalVoicePlan(fullText: "")
        self.encoderLatencyUs = c.decodeFirst(UInt64.self, forKeys: [.encoder_latency_us, .encoderLatencyUs]) ?? 0
        self.generatedTokens = c.decodeFirst(Int.self, forKeys: [.generated_tokens, .generatedTokens]) ?? 0
        self.modelFootprintBytes = c.decodeFirst(Int.self, forKeys: [.model_footprint_bytes, .modelFootprintBytes]) ?? 0
        self.neuralFusionUsed = c.decodeFirst(Bool.self, forKeys: [.neural_fusion_used, .neuralFusionUsed]) ?? false
        self.latentDim = c.decodeFirst(Int.self, forKeys: [.latent_dim, .latentDim]) ?? 128
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(suggestions, forKey: .suggestions)
        try c.encode(speculativeVoiceAck, forKey: .speculative_voice_ack)
        try c.encode(encoderLatencyUs, forKey: .encoder_latency_us)
        try c.encode(generatedTokens, forKey: .generated_tokens)
        try c.encode(modelFootprintBytes, forKey: .model_footprint_bytes)
        try c.encode(neuralFusionUsed, forKey: .neural_fusion_used)
        try c.encode(latentDim, forKey: .latent_dim)
    }
}

// MARK: - Share Airlock, Seeker MWA 2.0 Preflight & Sovereign Device Mesh Models

public struct HapticTriggerSpec: Codable, Equatable, Sendable {
    public let pattern: String
    public let intensity: Double
    public let durationMs: UInt32

    public init(pattern: String = "warning_double", intensity: Double = 0.9, durationMs: UInt32 = 120) {
        self.pattern = pattern
        self.intensity = intensity
        self.durationMs = durationMs
    }

    enum CodingKeys: String, CodingKey {
        case pattern
        case intensity
        case durationMs, duration_ms
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.pattern = (try? c.decode(String.self, forKey: .pattern)) ?? "warning_double"
        self.intensity = (try? c.decode(Double.self, forKey: .intensity)) ?? 0.9
        self.durationMs = c.decodeFirst(UInt32.self, forKeys: [.duration_ms, .durationMs]) ?? 120
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(pattern, forKey: .pattern)
        try c.encode(intensity, forKey: .intensity)
        try c.encode(durationMs, forKey: .duration_ms)
    }
}

public struct AirlockFinding: Codable, Equatable, Sendable {
    public let code: String
    public let count: Int
    public let summary: String

    public init(code: String, count: Int, summary: String) {
        self.code = code
        self.count = count
        self.summary = summary
    }
}

public struct AirlockShareRequest: Codable, Equatable, Sendable {
    public let text: String
    public let stripExif: Bool
    public let stripUrlTrackers: Bool
    public let scrubPii: Bool
    public let blockOnSecrets: Bool
    public let attachmentBase64: String?

    public init(
        text: String,
        stripExif: Bool = true,
        stripUrlTrackers: Bool = true,
        scrubPii: Bool = true,
        blockOnSecrets: Bool = true,
        attachmentBase64: String? = nil
    ) {
        self.text = text
        self.stripExif = stripExif
        self.stripUrlTrackers = stripUrlTrackers
        self.scrubPii = scrubPii
        self.blockOnSecrets = blockOnSecrets
        self.attachmentBase64 = attachmentBase64
    }

    enum CodingKeys: String, CodingKey {
        case text
        case strip_exif
        case strip_url_trackers
        case scrub_pii
        case block_on_secrets
        case attachment_base64
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.text = (try? c.decode(String.self, forKey: .text)) ?? ""
        self.stripExif = (try? c.decode(Bool.self, forKey: .strip_exif)) ?? true
        self.stripUrlTrackers = (try? c.decode(Bool.self, forKey: .strip_url_trackers)) ?? true
        self.scrubPii = (try? c.decode(Bool.self, forKey: .scrub_pii)) ?? true
        self.blockOnSecrets = (try? c.decode(Bool.self, forKey: .block_on_secrets)) ?? true
        self.attachmentBase64 = try? c.decodeIfPresent(String.self, forKey: .attachment_base64)
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(text, forKey: .text)
        try c.encode(stripExif, forKey: .strip_exif)
        try c.encode(stripUrlTrackers, forKey: .strip_url_trackers)
        try c.encode(scrubPii, forKey: .scrub_pii)
        try c.encode(blockOnSecrets, forKey: .block_on_secrets)
        try c.encodeIfPresent(attachmentBase64, forKey: .attachment_base64)
    }
}

public struct AirlockShareReport: Codable, Equatable, Sendable {
    public let sanitizedText: String
    public let blocked: Bool
    public let modified: Bool
    public let secretsRedacted: Int
    public let piiRedacted: Int
    public let urlTrackersStripped: Int
    public let exifTagsStripped: Int
    public let gpsTagsRemaining: Int
    public let findings: [AirlockFinding]
    public let sanitizedAttachmentBase64: String?
    public let hapticTrigger: HapticTriggerSpec?

    enum CodingKeys: String, CodingKey {
        case sanitizedText, sanitized_text
        case blocked
        case modified
        case secretsRedacted, secrets_redacted
        case piiRedacted, pii_redacted
        case urlTrackersStripped, url_trackers_stripped
        case exifTagsStripped, exif_tags_stripped
        case gpsTagsRemaining, gps_tags_remaining
        case findings
        case sanitizedAttachmentBase64, sanitized_attachment_base64
        case hapticTrigger, haptic_trigger
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let explicitBlocked = try? c.decode(Bool.self, forKey: .blocked)
        let rawSanitized = c.decodeFirst(String.self, forKeys: [.sanitized_text, .sanitizedText])
        // Fail closed (`AGENTS.md` Rule 3 & 5): missing `blocked` or missing `sanitized_text` on unblocked report -> blocked = true!
        if let explicitBlocked {
            if !explicitBlocked && rawSanitized == nil {
                self.blocked = true
                self.sanitizedText = ""
            } else {
                self.blocked = explicitBlocked
                self.sanitizedText = rawSanitized ?? ""
            }
        } else {
            self.blocked = true
            self.sanitizedText = ""
        }
        self.modified = (try? c.decode(Bool.self, forKey: .modified)) ?? false
        self.secretsRedacted = c.decodeFirst(Int.self, forKeys: [.secrets_redacted, .secretsRedacted]) ?? 0
        self.piiRedacted = c.decodeFirst(Int.self, forKeys: [.pii_redacted, .piiRedacted]) ?? 0
        self.urlTrackersStripped = c.decodeFirst(Int.self, forKeys: [.url_trackers_stripped, .urlTrackersStripped]) ?? 0
        self.exifTagsStripped = c.decodeFirst(Int.self, forKeys: [.exif_tags_stripped, .exifTagsStripped]) ?? 0
        self.gpsTagsRemaining = c.decodeFirst(Int.self, forKeys: [.gps_tags_remaining, .gpsTagsRemaining]) ?? 0
        self.findings = (try? c.decodeIfPresent([AirlockFinding].self, forKey: .findings)) ?? []
        self.sanitizedAttachmentBase64 = c.decodeFirst(
            String.self,
            forKeys: [.sanitized_attachment_base64, .sanitizedAttachmentBase64]
        )
        self.hapticTrigger = c.decodeFirst(
            HapticTriggerSpec.self,
            forKeys: [.haptic_trigger, .hapticTrigger]
        )
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(sanitizedText, forKey: .sanitized_text)
        try c.encode(blocked, forKey: .blocked)
        try c.encode(modified, forKey: .modified)
        try c.encode(secretsRedacted, forKey: .secrets_redacted)
        try c.encode(piiRedacted, forKey: .pii_redacted)
        try c.encode(urlTrackersStripped, forKey: .url_trackers_stripped)
        try c.encode(exifTagsStripped, forKey: .exif_tags_stripped)
        try c.encode(gpsTagsRemaining, forKey: .gps_tags_remaining)
        try c.encode(findings, forKey: .findings)
        try c.encodeIfPresent(sanitizedAttachmentBase64, forKey: .sanitized_attachment_base64)
        try c.encodeIfPresent(hapticTrigger, forKey: .haptic_trigger)
    }
}

public struct SeekerPreflightFinding: Codable, Equatable, Sendable {
    public let code: String
    public let severity: String
    public let summary: String
    public let instructionIndex: Int?
    public let programId: String?
    public let detail: String?

    enum CodingKeys: String, CodingKey {
        case code, severity, summary, detail
        case instructionIndex, instruction_index
        case programId, program_id
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.code = (try? c.decode(String.self, forKey: .code)) ?? "unknown"
        self.severity = (try? c.decode(String.self, forKey: .severity)) ?? "warn"
        self.summary = (try? c.decode(String.self, forKey: .summary)) ?? ""
        self.instructionIndex = c.decodeFirst(Int.self, forKeys: [.instruction_index, .instructionIndex])
        self.programId = c.decodeFirst(String.self, forKeys: [.program_id, .programId])
        self.detail = try? c.decodeIfPresent(String.self, forKey: .detail)
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(code, forKey: .code)
        try c.encode(severity, forKey: .severity)
        try c.encode(summary, forKey: .summary)
        try c.encodeIfPresent(instructionIndex, forKey: .instruction_index)
        try c.encodeIfPresent(programId, forKey: .program_id)
        try c.encodeIfPresent(detail, forKey: .detail)
    }
}

public enum PreflightSecurityVerdict: String, Codable, Sendable, Equatable {
    case safe = "safe"
    case warn = "warn"
    case block = "block"
    case unknownBlocked = "unknown_blocked"

    public var displayBadge: String {
        switch self {
        case .safe: return "SAFE"
        case .warn: return "WARNING"
        case .block: return "BLOCKED"
        case .unknownBlocked: return "UNKNOWN / BLOCKED"
        }
    }
}

public struct SeekerTxPreflightReport: Codable, Equatable, Sendable {
    public let riskLevel: String
    public let verdict: String
    public let securityVerdict: PreflightSecurityVerdict
    public let requiresExplicitBlock: Bool
    public let findings: [SeekerPreflightFinding]
    public let explanation: String
    public let hapticTrigger: HapticTriggerSpec?
    public let decodedInstructionCount: Int

    enum CodingKeys: String, CodingKey {
        case riskLevel, risk_level
        case verdict
        case requiresExplicitBlock, requires_explicit_block
        case findings
        case explanation
        case hapticTrigger, haptic_trigger
        case decodedInstructionCount, decoded_instruction_count
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let rawVerdict = (try? c.decode(String.self, forKey: .verdict))?
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        let rawRisk = c.decodeFirst(String.self, forKeys: [.risk_level, .riskLevel])?
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        let rawExplicitBlock = c.decodeFirst(
            Bool.self,
            forKeys: [.requires_explicit_block, .requiresExplicitBlock]
        )

        let parsedVerdict: PreflightSecurityVerdict? = {
            switch rawVerdict {
            case "safe": return .safe
            case "warn", "warning": return .warn
            case "block", "blocked": return .block
            default: return nil
            }
        }()

        // Fail closed (`P1 #7`): missing/unrecognized verdict, risk_level, or requires_explicit_block -> .unknownBlocked!
        if let parsedVerdict, let rawRisk, !rawRisk.isEmpty, let rawExplicitBlock {
            self.securityVerdict = parsedVerdict
            self.verdict = rawVerdict ?? parsedVerdict.rawValue
            self.riskLevel = rawRisk
            self.requiresExplicitBlock = rawExplicitBlock || parsedVerdict == .block
            self.explanation = (try? c.decode(String.self, forKey: .explanation)) ?? ""
        } else {
            self.securityVerdict = .unknownBlocked
            self.verdict = PreflightSecurityVerdict.unknownBlocked.rawValue
            self.riskLevel = PreflightSecurityVerdict.unknownBlocked.rawValue
            self.requiresExplicitBlock = true
            let rawExp = (try? c.decode(String.self, forKey: .explanation)) ?? ""
            self.explanation = rawExp.isEmpty
                ? "UNKNOWN / BLOCKED: preflight response omitted required security verdict fields."
                : rawExp
        }

        self.findings = (try? c.decodeIfPresent([SeekerPreflightFinding].self, forKey: .findings)) ?? []
        self.hapticTrigger = c.decodeFirst(HapticTriggerSpec.self, forKeys: [.haptic_trigger, .hapticTrigger])
        self.decodedInstructionCount = c.decodeFirst(
            Int.self,
            forKeys: [.decoded_instruction_count, .decodedInstructionCount]
        ) ?? 0
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(riskLevel, forKey: .risk_level)
        try c.encode(verdict, forKey: .verdict)
        try c.encode(requiresExplicitBlock, forKey: .requires_explicit_block)
        try c.encode(findings, forKey: .findings)
        try c.encode(explanation, forKey: .explanation)
        try c.encodeIfPresent(hapticTrigger, forKey: .haptic_trigger)
        try c.encode(decodedInstructionCount, forKey: .decoded_instruction_count)
    }
}

public struct MeshParsedPairingUri: Codable, Equatable, Sendable {
    public let version: Int
    public let endpoint: String
    public let desktopPublicKeyHex: String
    public let fingerprint: String
    public let fingerprintVerified: Bool
    public let privacyTier: String
    public let totpCode: String
    public let timestampMs: UInt64

    enum CodingKeys: String, CodingKey {
        case version, endpoint, fingerprint
        case desktopPublicKeyHex, desktop_public_key_hex
        case fingerprintVerified, fingerprint_verified
        case privacyTier, privacy_tier
        case totpCode, totp_code
        case timestampMs, timestamp_ms
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.version = (try? c.decode(Int.self, forKey: .version)) ?? 1
        self.endpoint = (try? c.decode(String.self, forKey: .endpoint)) ?? ""
        self.desktopPublicKeyHex = c.decodeFirst(String.self, forKeys: [.desktop_public_key_hex, .desktopPublicKeyHex]) ?? ""
        self.fingerprint = (try? c.decode(String.self, forKey: .fingerprint)) ?? ""
        self.fingerprintVerified = c.decodeFirst(Bool.self, forKeys: [.fingerprint_verified, .fingerprintVerified]) ?? false
        self.privacyTier = c.decodeFirst(String.self, forKeys: [.privacy_tier, .privacyTier]) ?? ""
        self.totpCode = c.decodeFirst(String.self, forKeys: [.totp_code, .totpCode]) ?? ""
        self.timestampMs = c.decodeFirst(UInt64.self, forKeys: [.timestamp_ms, .timestampMs]) ?? 0
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(version, forKey: .version)
        try c.encode(endpoint, forKey: .endpoint)
        try c.encode(desktopPublicKeyHex, forKey: .desktop_public_key_hex)
        try c.encode(fingerprint, forKey: .fingerprint)
        try c.encode(fingerprintVerified, forKey: .fingerprint_verified)
        try c.encode(privacyTier, forKey: .privacy_tier)
        try c.encode(totpCode, forKey: .totp_code)
        try c.encode(timestampMs, forKey: .timestamp_ms)
    }
}

public struct MeshPairHandshakeBundle: Codable, Equatable, Sendable {
    public let endpoint: String
    public let pairUrl: String
    public let desktopPublicKeyHex: String
    public let desktopFingerprintHex: String
    public let deviceId: String
    public let devicePublicKeyHex: String
    public let deviceFingerprintHex: String
    public let totpCode: String
    public let timestampMs: UInt64
    public let requestBody: [String: JsonValue]
    public let cloudBytesSent: UInt64

    enum CodingKeys: String, CodingKey {
        case endpoint
        case pairUrl, pair_url
        case desktopPublicKeyHex, desktop_public_key_hex
        case desktopFingerprintHex, desktop_fingerprint_hex
        case deviceId, device_id
        case devicePublicKeyHex, device_public_key_hex
        case deviceFingerprintHex, device_fingerprint_hex
        case totpCode, totp_code
        case timestampMs, timestamp_ms
        case requestBody, request_body
        case cloudBytesSent, cloud_bytes_sent
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.endpoint = (try? c.decode(String.self, forKey: .endpoint)) ?? ""
        self.pairUrl = c.decodeFirst(String.self, forKeys: [.pair_url, .pairUrl]) ?? ""
        self.desktopPublicKeyHex = c.decodeFirst(String.self, forKeys: [.desktop_public_key_hex, .desktopPublicKeyHex]) ?? ""
        self.desktopFingerprintHex = c.decodeFirst(String.self, forKeys: [.desktop_fingerprint_hex, .desktopFingerprintHex]) ?? ""
        self.deviceId = c.decodeFirst(String.self, forKeys: [.device_id, .deviceId]) ?? ""
        self.devicePublicKeyHex = c.decodeFirst(String.self, forKeys: [.device_public_key_hex, .devicePublicKeyHex]) ?? ""
        self.deviceFingerprintHex = c.decodeFirst(String.self, forKeys: [.device_fingerprint_hex, .deviceFingerprintHex]) ?? ""
        self.totpCode = c.decodeFirst(String.self, forKeys: [.totp_code, .totpCode]) ?? ""
        self.timestampMs = c.decodeFirst(UInt64.self, forKeys: [.timestamp_ms, .timestampMs]) ?? 0
        self.requestBody = c.decodeFirst([String: JsonValue].self, forKeys: [.request_body, .requestBody]) ?? [:]
        self.cloudBytesSent = c.decodeFirst(UInt64.self, forKeys: [.cloud_bytes_sent, .cloudBytesSent]) ?? 0
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(endpoint, forKey: .endpoint)
        try c.encode(pairUrl, forKey: .pair_url)
        try c.encode(desktopPublicKeyHex, forKey: .desktop_public_key_hex)
        try c.encode(desktopFingerprintHex, forKey: .desktop_fingerprint_hex)
        try c.encode(deviceId, forKey: .device_id)
        try c.encode(devicePublicKeyHex, forKey: .device_public_key_hex)
        try c.encode(deviceFingerprintHex, forKey: .device_fingerprint_hex)
        try c.encode(totpCode, forKey: .totp_code)
        try c.encode(timestampMs, forKey: .timestamp_ms)
        try c.encode(requestBody, forKey: .request_body)
        try c.encode(cloudBytesSent, forKey: .cloud_bytes_sent)
    }
}

public struct MeshApprovalDecisionBundle: Codable, Equatable, Sendable {
    public let approvalId: String
    public let decision: String
    public let biometricModality: String
    public let deviceId: String
    public let devicePublicKeyHex: String
    public let timestampMs: UInt64
    public let requestBody: [String: JsonValue]
    public let cloudBytesSent: UInt64

    enum CodingKeys: String, CodingKey {
        case approvalId, approval_id
        case decision
        case biometricModality, biometric_modality
        case deviceId, device_id
        case devicePublicKeyHex, device_public_key_hex
        case timestampMs, timestamp_ms
        case requestBody, request_body
        case cloudBytesSent, cloud_bytes_sent
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.approvalId = c.decodeFirst(String.self, forKeys: [.approval_id, .approvalId]) ?? ""
        self.decision = (try? c.decode(String.self, forKey: .decision)) ?? ""
        self.biometricModality = c.decodeFirst(String.self, forKeys: [.biometric_modality, .biometricModality]) ?? ""
        self.deviceId = c.decodeFirst(String.self, forKeys: [.device_id, .deviceId]) ?? ""
        self.devicePublicKeyHex = c.decodeFirst(String.self, forKeys: [.device_public_key_hex, .devicePublicKeyHex]) ?? ""
        self.timestampMs = c.decodeFirst(UInt64.self, forKeys: [.timestamp_ms, .timestampMs]) ?? 0
        self.requestBody = c.decodeFirst([String: JsonValue].self, forKeys: [.request_body, .requestBody]) ?? [:]
        self.cloudBytesSent = c.decodeFirst(UInt64.self, forKeys: [.cloud_bytes_sent, .cloudBytesSent]) ?? 0
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(approvalId, forKey: .approval_id)
        try c.encode(decision, forKey: .decision)
        try c.encode(biometricModality, forKey: .biometric_modality)
        try c.encode(deviceId, forKey: .device_id)
        try c.encode(devicePublicKeyHex, forKey: .device_public_key_hex)
        try c.encode(timestampMs, forKey: .timestamp_ms)
        try c.encode(requestBody, forKey: .request_body)
        try c.encode(cloudBytesSent, forKey: .cloud_bytes_sent)
    }
}

// MARK: - Desktop DeviceMeshHub Versioned Wire Schemas (P0 #2 & P0 #3)

public enum MeshProtocolError: Error, LocalizedError, Equatable, Sendable {
    case airGapHardLocked
    case endpointUnpaired
    case invalidEndpoint(String)
    case invalidApprovalCard(String)
    case countMismatch(declared: Int, actual: Int)
    case unexpectedCloudBytes(UInt64)
    case desktopSignatureInvalid(String)
    case untrustedBiometricKeyProvenance(KeyOriginProvenance)
    case missingBiometricChallengeNonce
    case missingBiometricSignature(String)
    case httpStatusRejected(Int, detail: String)
    case decideAckInvalid(String)
    case hardwareAttestationUnverified

    public var errorDescription: String? {
        switch self {
        case .airGapHardLocked:
            return "Blocked by Air-Gap Hard Lock."
        case .endpointUnpaired:
            return "No verified desktop LAN node is paired."
        case .invalidEndpoint(let detail):
            return "Invalid mesh endpoint: \(detail)"
        case .invalidApprovalCard(let detail):
            return "Rejected malformed desktop approval card: \(detail)"
        case .countMismatch(let declared, let actual):
            return "Desktop approvals envelope count mismatch (declared \(declared), got \(actual))."
        case .unexpectedCloudBytes(let bytes):
            return "Desktop mesh envelope reported non-zero cloud egress (\(bytes) B)."
        case .desktopSignatureInvalid(let detail):
            return "Desktop pairing Ed25519 signature verification failed: \(detail)"
        case .untrustedBiometricKeyProvenance(let prov):
            return "Remote approval refused key provenance '\(prov.rawValue)'; Secure Enclave hardware key required."
        case .missingBiometricChallengeNonce:
            return "Remote approval missing server-issued biometric_challenge_nonce."
        case .missingBiometricSignature(let detail):
            return "Hardware biometric assertion missing or failed: \(detail)"
        case .httpStatusRejected(let status, let detail):
            return detail.isEmpty
                ? "Desktop mesh rejected request (HTTP \(status))."
                : "Desktop mesh rejected request (HTTP \(status)): \(detail)"
        case .decideAckInvalid(let detail):
            return "Desktop decision acknowledgment invalid: \(detail)"
        case .hardwareAttestationUnverified:
            return "Desktop hub did not verify hardware biometric attestation (hardware_attestation_verified == false); approval kept pending."
        }
    }
}

public enum MeshHexCodec {
    public static func isValidLowerOrUpperHex(_ raw: String, byteCount: Int? = nil) -> Bool {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, trimmed.count % 2 == 0 else { return false }
        if let byteCount, trimmed.count != byteCount * 2 {
            return false
        }
        return trimmed.utf8.allSatisfy { b in
            (b >= 0x30 && b <= 0x39) || (b >= 0x41 && b <= 0x46) || (b >= 0x61 && b <= 0x66)
        }
    }

    public static func decodeHex(_ raw: String, expectedBytes: Int? = nil) -> Data? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard isValidLowerOrUpperHex(trimmed, byteCount: expectedBytes) else { return nil }
        var out = Data(capacity: trimmed.count / 2)
        let bytes = Array(trimmed.utf8)
        var idx = 0
        while idx < bytes.count {
            guard let hi = hexNibble(bytes[idx]), let lo = hexNibble(bytes[idx + 1]) else {
                return nil
            }
            out.append((hi << 4) | lo)
            idx += 2
        }
        return out
    }

    public static func encodeHex(_ data: Data) -> String {
        data.map { String(format: "%02x", $0) }.joined()
    }

    private static func hexNibble(_ b: UInt8) -> UInt8? {
        switch b {
        case 0x30...0x39: return b - 0x30
        case 0x41...0x46: return b - 0x41 + 10
        case 0x61...0x66: return b - 0x61 + 10
        default: return nil
        }
    }

    public static func isValidMeshSlug(_ raw: String, minLen: Int = 2, maxLen: Int = 64) -> Bool {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        let bytes = Array(trimmed.utf8)
        guard bytes.count >= minLen, bytes.count <= maxLen else { return false }
        guard !trimmed.contains(".."), !trimmed.contains(":") else { return false }
        let first = bytes[0]
        let firstAlnum = (first >= 0x30 && first <= 0x39)
            || (first >= 0x41 && first <= 0x5A)
            || (first >= 0x61 && first <= 0x7A)
        guard firstAlnum else { return false }
        return bytes.allSatisfy { b in
            (b >= 0x30 && b <= 0x39)
                || (b >= 0x41 && b <= 0x5A)
                || (b >= 0x61 && b <= 0x7A)
                || b == 0x2D || b == 0x5F || b == 0x2E
        }
    }
}

/// Pending permission gate matching desktop `src/evolve/server/device_mesh.rs::PendingApprovalCard`.
public struct MobilePendingApproval: Identifiable, Equatable, Sendable, Codable {
    public let approvalId: String
    public let toolName: String
    public let riskLabel: String
    public let summary: String
    public let diffOrPreview: String
    public let payloadSha256: String
    public let biometricChallengeNonce: String
    public let createdAtMs: UInt64
    public let expiresAtMs: UInt64
    public let isLocalPreview: Bool

    public var id: String { approvalId }

    enum CodingKeys: String, CodingKey {
        case approvalId = "approval_id"
        case toolName = "tool_name"
        case riskLabel = "risk_label"
        case summary
        case diffOrPreview = "diff_or_preview"
        case payloadSha256 = "payload_sha256"
        case biometricChallengeNonce = "biometric_challenge_nonce"
        case createdAtMs = "created_at_ms"
        case expiresAtMs = "expires_at_ms"
    }

    public init(
        approvalId: String,
        toolName: String,
        riskLabel: String,
        summary: String,
        diffOrPreview: String,
        payloadSha256: String,
        biometricChallengeNonce: String = "",
        createdAtMs: UInt64 = 0,
        expiresAtMs: UInt64 = 0,
        isLocalPreview: Bool = false
    ) {
        self.approvalId = approvalId
        self.toolName = toolName
        self.riskLabel = riskLabel
        self.summary = summary
        self.diffOrPreview = diffOrPreview
        self.payloadSha256 = payloadSha256
        self.biometricChallengeNonce = biometricChallengeNonce
        self.createdAtMs = createdAtMs
        self.expiresAtMs = expiresAtMs
        self.isLocalPreview = isLocalPreview
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let rawId = try c.decode(String.self, forKey: .approvalId).trimmingCharacters(in: .whitespacesAndNewlines)
        guard MeshHexCodec.isValidMeshSlug(rawId, minLen: 4, maxLen: 64) else {
            throw DecodingError.dataCorruptedError(
                forKey: .approvalId,
                in: c,
                debugDescription: "Invalid approval_id slug '\(rawId)'"
            )
        }
        let rawSha = try c.decode(String.self, forKey: .payloadSha256).trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard MeshHexCodec.isValidLowerOrUpperHex(rawSha, byteCount: 32) else {
            throw DecodingError.dataCorruptedError(
                forKey: .payloadSha256,
                in: c,
                debugDescription: "payload_sha256 must be 64 hexadecimal characters"
            )
        }
        let rawNonce = try c.decode(String.self, forKey: .biometricChallengeNonce)
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        guard MeshHexCodec.isValidMeshSlug(rawNonce, minLen: 8, maxLen: 128) else {
            throw DecodingError.dataCorruptedError(
                forKey: .biometricChallengeNonce,
                in: c,
                debugDescription: "Missing or invalid server-issued biometric_challenge_nonce"
            )
        }

        self.approvalId = rawId
        self.toolName = (try? c.decode(String.self, forKey: .toolName))?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        guard !self.toolName.isEmpty else {
            throw DecodingError.dataCorruptedError(
                forKey: .toolName,
                in: c,
                debugDescription: "tool_name must not be empty"
            )
        }
        self.riskLabel = (try? c.decode(String.self, forKey: .riskLabel)) ?? "[review]"
        self.summary = (try? c.decode(String.self, forKey: .summary)) ?? ""
        self.diffOrPreview = (try? c.decode(String.self, forKey: .diffOrPreview)) ?? ""
        self.payloadSha256 = rawSha
        self.biometricChallengeNonce = rawNonce
        self.createdAtMs = (try? c.decode(UInt64.self, forKey: .createdAtMs)) ?? 0
        self.expiresAtMs = (try? c.decode(UInt64.self, forKey: .expiresAtMs)) ?? 0
        self.isLocalPreview = false
    }

    public var hasValidLiveWireFields: Bool {
        MeshHexCodec.isValidMeshSlug(approvalId, minLen: 4, maxLen: 64)
            && !toolName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && MeshHexCodec.isValidLowerOrUpperHex(payloadSha256, byteCount: 32)
            && MeshHexCodec.isValidMeshSlug(biometricChallengeNonce, minLen: 8, maxLen: 128)
    }
}

/// Versioned desktop wire schemas matching `src/evolve/server/device_mesh.rs` 1:1.
public enum MeshProtocolSchemas {
    public static let schemaVersion = 1

    public static func buildPairedAckTranscript(
        deviceId: String,
        devicePublicKeyHex: String,
        timestampMs: UInt64
    ) -> String {
        "selfware-mesh-paired-ack:v1:\(deviceId):\(devicePublicKeyHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()):\(timestampMs)"
    }

    public static func buildPollApprovalsTranscript(
        deviceId: String,
        timestampMs: UInt64
    ) -> String {
        "selfware-mesh-poll-approvals:v1:\(deviceId):\(timestampMs)"
    }

    public static func buildBiometricAssertionTranscript(
        deviceId: String,
        approvalId: String,
        biometricChallengeNonce: String,
        payloadSha256: String,
        decision: String,
        timestampMs: UInt64,
        biometricModality: String
    ) -> String {
        let dev = deviceId.trimmingCharacters(in: .whitespacesAndNewlines)
        let appr = approvalId.trimmingCharacters(in: .whitespacesAndNewlines)
        let nonce = biometricChallengeNonce.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let digest = payloadSha256.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let dec = decision.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let mod = biometricModality.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return "selfware-mesh-biometric-assertion:v1:\(dev):\(appr):\(nonce):\(digest):\(dec):\(timestampMs):\(mod)"
    }
}

/// Response from `POST /api/mesh/pair` on desktop `DeviceMeshHub`.
public struct MeshPairAckEnvelope: Codable, Equatable, Sendable {
    public let status: String
    public let hubId: String?
    public let deviceId: String
    public let deviceFingerprintHex: String
    public let desktopPublicKeyHex: String
    public let desktopFingerprintHex: String
    public let desktopSignatureHex: String
    public let upstreamPrivacyTier: String
    public let stateVersion: UInt64
    public let cloudBytesSent: UInt64
    public let biometricHardwareAttested: Bool?

    enum CodingKeys: String, CodingKey {
        case status
        case hubId = "hub_id"
        case deviceId = "device_id"
        case deviceFingerprintHex = "device_fingerprint_hex"
        case desktopPublicKeyHex = "desktop_public_key_hex"
        case desktopFingerprintHex = "desktop_fingerprint_hex"
        case desktopSignatureHex = "desktop_signature_hex"
        case upstreamPrivacyTier = "upstream_privacy_tier"
        case stateVersion = "state_version"
        case cloudBytesSent = "cloud_bytes_sent"
        case biometricHardwareAttested = "biometric_hardware_attested"
    }

    public init(
        status: String,
        hubId: String? = nil,
        deviceId: String,
        deviceFingerprintHex: String,
        desktopPublicKeyHex: String,
        desktopFingerprintHex: String,
        desktopSignatureHex: String,
        upstreamPrivacyTier: String,
        stateVersion: UInt64,
        cloudBytesSent: UInt64 = 0,
        biometricHardwareAttested: Bool? = nil
    ) {
        self.status = status
        self.hubId = hubId
        self.deviceId = deviceId
        self.deviceFingerprintHex = deviceFingerprintHex
        self.desktopPublicKeyHex = desktopPublicKeyHex
        self.desktopFingerprintHex = desktopFingerprintHex
        self.desktopSignatureHex = desktopSignatureHex
        self.upstreamPrivacyTier = upstreamPrivacyTier
        self.stateVersion = stateVersion
        self.cloudBytesSent = cloudBytesSent
        self.biometricHardwareAttested = biometricHardwareAttested
    }

    /// Cryptographically verifies the desktop Ed25519 acknowledgment signature and pinned identity.
    public func verifyDesktopAck(expectedHandshake: MeshPairHandshakeBundle) throws {
        guard status == "paired" else {
            throw MeshProtocolError.desktopSignatureInvalid("Expected status 'paired', got '\(status)'.")
        }
        guard deviceId == expectedHandshake.deviceId else {
            throw MeshProtocolError.desktopSignatureInvalid("Ack device_id '\(deviceId)' != '\(expectedHandshake.deviceId)'.")
        }
        guard cloudBytesSent == 0 else {
            throw MeshProtocolError.unexpectedCloudBytes(cloudBytesSent)
        }
        guard desktopPublicKeyHex.caseInsensitiveCompare(expectedHandshake.desktopPublicKeyHex) == .orderedSame else {
            throw MeshProtocolError.desktopSignatureInvalid("Desktop public key mismatch against pairing URI.")
        }
        guard desktopFingerprintHex.caseInsensitiveCompare(expectedHandshake.desktopFingerprintHex) == .orderedSame else {
            throw MeshProtocolError.desktopSignatureInvalid("Desktop fingerprint mismatch against pairing URI.")
        }
        guard let desktopPkData = MeshHexCodec.decodeHex(desktopPublicKeyHex, expectedBytes: 32) else {
            throw MeshProtocolError.desktopSignatureInvalid("Malformed 32-byte desktop_public_key_hex.")
        }
        let computedFp = SHA256.hash(data: desktopPkData).map { String(format: "%02x", $0) }.joined()
        guard computedFp.caseInsensitiveCompare(desktopFingerprintHex) == .orderedSame else {
            throw MeshProtocolError.desktopSignatureInvalid("Desktop public key SHA-256 fingerprint failed check.")
        }
        guard let sigData = MeshHexCodec.decodeHex(desktopSignatureHex, expectedBytes: 64) else {
            throw MeshProtocolError.desktopSignatureInvalid("Malformed 64-byte desktop_signature_hex.")
        }
        let verifyingKey: Curve25519.Signing.PublicKey
        do {
            verifyingKey = try Curve25519.Signing.PublicKey(rawRepresentation: desktopPkData)
        } catch {
            throw MeshProtocolError.desktopSignatureInvalid("Invalid desktop Ed25519 curve point.")
        }
        let transcript = MeshProtocolSchemas.buildPairedAckTranscript(
            deviceId: expectedHandshake.deviceId,
            devicePublicKeyHex: expectedHandshake.devicePublicKeyHex,
            timestampMs: expectedHandshake.timestampMs
        )
        guard verifyingKey.isValidSignature(sigData, for: Data(transcript.utf8)) else {
            throw MeshProtocolError.desktopSignatureInvalid("Ed25519 signature over paired-ack transcript is invalid.")
        }
    }
}

/// Response from `GET /api/mesh/approvals` on desktop `DeviceMeshHub`: `{ approvals, count, cloud_bytes_sent }`.
public struct MeshApprovalsPollEnvelope: Codable, Equatable, Sendable {
    public let approvals: [MobilePendingApproval]
    public let count: Int
    public let cloudBytesSent: UInt64?

    enum CodingKeys: String, CodingKey {
        case approvals
        case count
        case cloudBytesSent = "cloud_bytes_sent"
    }

    public init(approvals: [MobilePendingApproval], count: Int, cloudBytesSent: UInt64? = 0) throws {
        guard count == approvals.count else {
            throw MeshProtocolError.countMismatch(declared: count, actual: approvals.count)
        }
        if let cloudBytesSent, cloudBytesSent != 0 {
            throw MeshProtocolError.unexpectedCloudBytes(cloudBytesSent)
        }
        for card in approvals where !card.hasValidLiveWireFields {
            throw MeshProtocolError.invalidApprovalCard(card.approvalId)
        }
        self.approvals = approvals
        self.count = count
        self.cloudBytesSent = cloudBytesSent
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let decodedApprovals = try c.decode([MobilePendingApproval].self, forKey: .approvals)
        let decodedCount = try c.decode(Int.self, forKey: .count)
        let decodedCloud = try c.decodeIfPresent(UInt64.self, forKey: .cloudBytesSent)
        guard decodedCount == decodedApprovals.count else {
            throw DecodingError.dataCorruptedError(
                forKey: .count,
                in: c,
                debugDescription: "Envelope count (\(decodedCount)) != approvals.count (\(decodedApprovals.count))"
            )
        }
        if let decodedCloud, decodedCloud != 0 {
            throw DecodingError.dataCorruptedError(
                forKey: .cloudBytesSent,
                in: c,
                debugDescription: "Non-zero cloud_bytes_sent (\(decodedCloud)) in mesh approvals envelope"
            )
        }
        for card in decodedApprovals where !card.hasValidLiveWireFields {
            throw DecodingError.dataCorruptedError(
                forKey: .approvals,
                in: c,
                debugDescription: "Approval card '\(card.approvalId)' failed nonce/sha256 wire validation"
            )
        }
        self.approvals = decodedApprovals
        self.count = decodedCount
        self.cloudBytesSent = decodedCloud
    }
}

/// Response from `POST /api/mesh/approvals/:id/decide` on desktop `DeviceMeshHub`.
public struct MeshDecideAckEnvelope: Codable, Equatable, Sendable {
    public let status: String
    public let approvalId: String
    public let decision: String
    public let permissionAnswer: String
    public let payloadSha256: String
    public let toctouVerified: Bool
    public let biometricKeySignatureValid: Bool
    public let hardwareAttestationVerified: Bool
    public let biometricVerified: Bool
    public let cloudBytesSent: UInt64?

    enum CodingKeys: String, CodingKey {
        case status
        case approvalId = "approval_id"
        case decision
        case permissionAnswer = "permission_answer"
        case payloadSha256 = "payload_sha256"
        case toctouVerified = "toctou_verified"
        case biometricKeySignatureValid = "biometric_key_signature_valid"
        case hardwareAttestationVerified = "hardware_attestation_verified"
        case biometricVerified = "biometric_verified"
        case cloudBytesSent = "cloud_bytes_sent"
    }

    public init(
        status: String,
        approvalId: String,
        decision: String,
        permissionAnswer: String,
        payloadSha256: String,
        toctouVerified: Bool,
        biometricKeySignatureValid: Bool,
        hardwareAttestationVerified: Bool,
        biometricVerified: Bool,
        cloudBytesSent: UInt64? = 0
    ) {
        self.status = status
        self.approvalId = approvalId
        self.decision = decision
        self.permissionAnswer = permissionAnswer
        self.payloadSha256 = payloadSha256
        self.toctouVerified = toctouVerified
        self.biometricKeySignatureValid = biometricKeySignatureValid
        self.hardwareAttestationVerified = hardwareAttestationVerified
        self.biometricVerified = biometricVerified
        self.cloudBytesSent = cloudBytesSent
    }

    /// Verifies that the desktop hub transactionally committed the decision and attested hardware biometrics on `"once"`.
    public func verifyForCommit(
        expectedApproval: MobilePendingApproval,
        requestedDecision: String
    ) throws {
        let canonical = requestedDecision.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard status == "decided" else {
            throw MeshProtocolError.decideAckInvalid("Expected status 'decided', got '\(status)'.")
        }
        guard approvalId == expectedApproval.approvalId else {
            throw MeshProtocolError.decideAckInvalid("Ack approval_id '\(approvalId)' != '\(expectedApproval.approvalId)'.")
        }
        guard decision.lowercased() == canonical, permissionAnswer.lowercased() == canonical else {
            throw MeshProtocolError.decideAckInvalid("Ack decision '\(decision)/\(permissionAnswer)' != '\(canonical)'.")
        }
        guard payloadSha256.caseInsensitiveCompare(expectedApproval.payloadSha256) == .orderedSame else {
            throw MeshProtocolError.decideAckInvalid("Ack payload_sha256 diverged from staged approval digest.")
        }
        if let cloudBytesSent, cloudBytesSent != 0 {
            throw MeshProtocolError.unexpectedCloudBytes(cloudBytesSent)
        }
        if canonical == "once" {
            guard biometricKeySignatureValid, hardwareAttestationVerified, biometricVerified else {
                throw MeshProtocolError.hardwareAttestationUnverified
            }
        }
    }
}

/// Signed request headers for `GET /api/mesh/approvals`.
public struct MeshSignedPollHeaders: Codable, Equatable, Sendable {
    public static let headerDevice = "x-selfware-mesh-device"
    public static let headerTimestamp = "x-selfware-mesh-ts"
    public static let headerSignature = "x-selfware-mesh-sig"

    public let deviceId: String
    public let timestampMs: UInt64
    public let signatureHex: String

    public init(deviceId: String, timestampMs: UInt64, signatureHex: String) {
        self.deviceId = deviceId
        self.timestampMs = timestampMs
        self.signatureHex = signatureHex
    }

    public static func signWithEd25519(
        privateKey: Curve25519.Signing.PrivateKey,
        deviceId: String,
        timestampMs: UInt64
    ) throws -> MeshSignedPollHeaders {
        let trimmedDevice = deviceId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard MeshHexCodec.isValidMeshSlug(trimmedDevice, minLen: 2, maxLen: 64), timestampMs > 0 else {
            throw MeshProtocolError.invalidEndpoint("Invalid device_id or timestamp_ms for poll signature.")
        }
        let transcript = MeshProtocolSchemas.buildPollApprovalsTranscript(
            deviceId: trimmedDevice,
            timestampMs: timestampMs
        )
        let sig = try privateKey.signature(for: Data(transcript.utf8))
        return MeshSignedPollHeaders(
            deviceId: trimmedDevice,
            timestampMs: timestampMs,
            signatureHex: MeshHexCodec.encodeHex(sig)
        )
    }

    public var httpHeaders: [String: String] {
        [
            Self.headerDevice: deviceId,
            Self.headerTimestamp: String(timestampMs),
            Self.headerSignature: signatureHex,
        ]
    }

    enum CodingKeys: String, CodingKey {
        case headers
        case deviceId = "device_id"
        case headerDevice = "x-selfware-mesh-device"
        case timestampMs = "timestamp_ms"
        case headerTs = "x-selfware-mesh-ts"
        case signatureHex = "signature_hex"
        case headerSig = "x-selfware-mesh-sig"
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let nested = try? c.decodeIfPresent([String: String].self, forKey: .headers)
        let dev = nested?[Self.headerDevice]
            ?? c.decodeFirst(String.self, forKeys: [.headerDevice, .deviceId])
            ?? ""
        let tsVal: UInt64 = {
            if let u = try? c.decodeIfPresent(UInt64.self, forKey: .timestampMs) {
                return u
            }
            if let s = nested?[Self.headerTimestamp] ?? (try? c.decodeIfPresent(String.self, forKey: .headerTs)),
               let parsed = UInt64(s.trimmingCharacters(in: .whitespacesAndNewlines))
            {
                return parsed
            }
            return 0
        }()
        let sig = nested?[Self.headerSignature]
            ?? c.decodeFirst(String.self, forKeys: [.headerSig, .signatureHex])
            ?? ""

        guard MeshHexCodec.isValidMeshSlug(dev, minLen: 2, maxLen: 64),
              tsVal > 0,
              MeshHexCodec.isValidLowerOrUpperHex(sig, byteCount: 64)
        else {
            throw DecodingError.dataCorrupted(
                DecodingError.Context(
                    codingPath: decoder.codingPath,
                    debugDescription: "Invalid MeshSignedPollHeaders payload"
                )
            )
        }
        self.deviceId = dev
        self.timestampMs = tsVal
        self.signatureHex = sig.lowercased()
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(deviceId, forKey: .headerDevice)
        try c.encode(String(timestampMs), forKey: .headerTs)
        try c.encode(signatureHex, forKey: .headerSig)
    }
}

/// Measured socket outcome recorded into `PrivacyLedger` via `sw_mobile_record_network_outcome`.
public struct NetworkSocketOutcome: Codable, Equatable, Sendable {
    public let purpose: String
    public let url: String
    public let resolvedIp: String?
    public let method: String
    public let statusCode: Int?
    public let txBytes: UInt64
    public let rxBytes: UInt64
    public let blocked: Bool
    public let blockReason: String?
    public let hardLocked: Bool
    public let deviceId: String?
    public let devicePublicKeyHex: String?
    public let timestampMs: UInt64?
    public let desktopPublicKeyHex: String?
    public let desktopFingerprintHex: String?
    public let desktopSignatureHex: String?

    public init(
        purpose: String,
        url: String,
        resolvedIp: String? = nil,
        method: String = "GET",
        statusCode: Int? = nil,
        txBytes: UInt64 = 0,
        rxBytes: UInt64 = 0,
        blocked: Bool = false,
        blockReason: String? = nil,
        hardLocked: Bool = false,
        deviceId: String? = nil,
        devicePublicKeyHex: String? = nil,
        timestampMs: UInt64? = nil,
        desktopPublicKeyHex: String? = nil,
        desktopFingerprintHex: String? = nil,
        desktopSignatureHex: String? = nil
    ) {
        self.purpose = purpose
        self.url = url
        self.resolvedIp = resolvedIp
        self.method = method
        self.statusCode = statusCode
        self.txBytes = txBytes
        self.rxBytes = rxBytes
        self.blocked = blocked
        self.blockReason = blockReason
        self.hardLocked = hardLocked
        self.deviceId = deviceId
        self.devicePublicKeyHex = devicePublicKeyHex
        self.timestampMs = timestampMs
        self.desktopPublicKeyHex = desktopPublicKeyHex
        self.desktopFingerprintHex = desktopFingerprintHex
        self.desktopSignatureHex = desktopSignatureHex
    }
}

// MARK: - Secure Enclave Hardware P-256 Biometric Enroller & Signer (P0 #2, P0 #3, P1 #6)

public struct BiometricHardwareEnrollment: Codable, Equatable, Sendable {
    public let keyTag: String
    public let provenance: KeyOriginProvenance
    public let algorithm: String
    public let p256PublicKeyX963Hex: String
    public let p256PublicKeyDerHex: String
    public let attestationFormat: String
    public let attestationProofDerHex: String
    public let attestationChallengeTranscript: String
    public let biometricModality: String

    public init(
        keyTag: String,
        provenance: KeyOriginProvenance,
        algorithm: String = "ecdsa_p256_sha256",
        p256PublicKeyX963Hex: String,
        p256PublicKeyDerHex: String,
        attestationFormat: String = "ios_secure_enclave_p256_v1",
        attestationProofDerHex: String,
        attestationChallengeTranscript: String,
        biometricModality: String = "face_id"
    ) {
        self.keyTag = keyTag
        self.provenance = provenance
        self.algorithm = algorithm
        self.p256PublicKeyX963Hex = p256PublicKeyX963Hex
        self.p256PublicKeyDerHex = p256PublicKeyDerHex
        self.attestationFormat = attestationFormat
        self.attestationProofDerHex = attestationProofDerHex
        self.attestationChallengeTranscript = attestationChallengeTranscript
        self.biometricModality = biometricModality
    }
}

public struct BiometricHardwareAssertion: Codable, Equatable, Sendable {
    public let provenance: KeyOriginProvenance
    public let algorithm: String
    public let biometricModality: String
    public let p256PublicKeyX963Hex: String
    public let p256PublicKeyDerHex: String
    public let signatureDerHex: String
    public let signatureRawHex: String
    public let transcript: String
    public let timestampMs: UInt64
    public let ed25519BiometricPubkeyHex: String?
    public let ed25519AssertionSigHex: String?

    public init(
        provenance: KeyOriginProvenance,
        algorithm: String = "ecdsa_p256_sha256",
        biometricModality: String,
        p256PublicKeyX963Hex: String,
        p256PublicKeyDerHex: String,
        signatureDerHex: String,
        signatureRawHex: String,
        transcript: String,
        timestampMs: UInt64,
        ed25519BiometricPubkeyHex: String? = nil,
        ed25519AssertionSigHex: String? = nil
    ) {
        self.provenance = provenance
        self.algorithm = algorithm
        self.biometricModality = biometricModality
        self.p256PublicKeyX963Hex = p256PublicKeyX963Hex
        self.p256PublicKeyDerHex = p256PublicKeyDerHex
        self.signatureDerHex = signatureDerHex
        self.signatureRawHex = signatureRawHex
        self.transcript = transcript
        self.timestampMs = timestampMs
        self.ed25519BiometricPubkeyHex = ed25519BiometricPubkeyHex
        self.ed25519AssertionSigHex = ed25519AssertionSigHex
    }
}

/// Injectable hardware-backed biometric enrollment & assertion provider.
public protocol BiometricAssertionSigning: Sendable {
    func enrollHardwareBiometricKey(
        deviceId: String,
        timestampMs: UInt64
    ) async throws -> BiometricHardwareEnrollment

    func signApprovalAssertion(
        deviceId: String,
        approval: MobilePendingApproval,
        decision: String,
        timestampMs: UInt64
    ) async throws -> BiometricHardwareAssertion
}

/// Hardware-backed Apple Secure Enclave P-256 (`kSecAttrKeyTypeECSECPrimeRandom` + `kSecAttrTokenIDSecureEnclave`)
/// biometric key manager. Strictly refuses `.keychainSoftware` and `.legacyMigrated` keys for production remote approvals.
public final class SecureEnclaveBiometricKeyManager: BiometricAssertionSigning, @unchecked Sendable {
    public static let defaultKeyTag = "design.selfware.substrate.mesh.se-p256.v2"

    public let keyTag: String
    public let lockDirectory: URL?

    public init(keyTag: String = defaultKeyTag, lockDirectory: URL? = nil) {
        self.keyTag = keyTag
        self.lockDirectory = lockDirectory
    }

    public static func detectHardwareBiometricModality() -> String {
        let context = LAContext()
        var err: NSError?
        _ = context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &err)
        switch context.biometryType {
        case .faceID:
            return "face_id"
        case .touchID:
            return "touch_id"
        case .opticID:
            return "optic_id"
        case .none:
            return "face_id"
        @unknown default:
            return "face_id"
        }
    }

    /// Inspects raw `SecItemCopyMatching` key attributes to classify Secure Enclave hardware vs software/legacy keys.
    public static func inspectBiometricKeyProvenance(_ attributes: [String: Any]) -> KeyOriginProvenance {
        let tokenId = attributes[kSecAttrTokenID as String] as? String
        let label = attributes[kSecAttrLabel as String] as? String ?? ""
        if label.contains("legacy_migrated") {
            return .legacyMigrated
        }
        if tokenId == (kSecAttrTokenIDSecureEnclave as String) {
            return .secureEnclaveHardware
        }
        if attributes[kSecAttrSynchronizable as String] as? Bool == true {
            return .legacyMigrated
        }
        return .keychainSoftware
    }

    private func evaluateBiometricContext(reason: String) async throws -> (LAContext, String) {
        let context = LAContext()
        context.localizedFallbackTitle = ""
        var canEvalError: NSError?
        guard context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &canEvalError) else {
            throw MeshProtocolError.missingBiometricSignature(
                canEvalError?.localizedDescription ?? "Hardware biometrics unavailable or not enrolled on this device."
            )
        }
        let modality: String = {
            switch context.biometryType {
            case .faceID: return "face_id"
            case .touchID: return "touch_id"
            case .opticID: return "optic_id"
            default: return "face_id"
            }
        }()

        try await withCheckedThrowingContinuation { (cont: CheckedContinuation<Void, Error>) in
            context.evaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, localizedReason: reason) { success, err in
                if success {
                    cont.resume(returning: ())
                } else {
                    cont.resume(
                        throwing: MeshProtocolError.missingBiometricSignature(
                            err?.localizedDescription ?? "Biometric evaluation cancelled or rejected."
                        )
                    )
                }
            }
        }
        return (context, modality)
    }

    private func loadOrCreateSecureEnclaveKey(context: LAContext) throws -> (SecKey, KeyOriginProvenance) {
        let tagData = Data(keyTag.utf8)
        return try KeyProvisioningCoordinator.withExclusiveLock(in: lockDirectory) {
            let lookupQuery: [String: Any] = [
                kSecClass as String: kSecClassKey,
                kSecAttrApplicationTag as String: tagData,
                kSecAttrKeyType as String: kSecAttrKeyTypeECSECPrimeRandom,
                kSecUseAuthenticationContext as String: context,
                kSecReturnRef as String: true,
                kSecReturnAttributes as String: true,
                kSecMatchLimit as String: kSecMatchLimitOne,
            ]

            var existingItem: CFTypeRef?
            let status = SecItemCopyMatching(lookupQuery as CFDictionary, &existingItem)
            if status == errSecSuccess, let dict = existingItem as? [String: Any] {
                let provenance = Self.inspectBiometricKeyProvenance(dict)
                guard provenance.isAllowedForRemoteApprovalRelease else {
                    throw MeshProtocolError.untrustedBiometricKeyProvenance(provenance)
                }
                if let ref = dict[kSecValueRef as String] {
                    // swiftlint:disable:next force_cast
                    let secKey = ref as! SecKey
                    return (secKey, provenance)
                }
            } else if status != errSecItemNotFound {
                throw SelfwareCoreError.keychainFailure(status)
            }

            var acErr: Unmanaged<CFError>?
            guard let accessControl = SecAccessControlCreateWithFlags(
                nil,
                kSecAttrAccessibleWhenPasscodeSetThisDeviceOnly,
                [.privateKeyUsage, .biometryCurrentSet],
                &acErr
            ) ?? SecAccessControlCreateWithFlags(
                nil,
                kSecAttrAccessibleWhenPasscodeSetThisDeviceOnly,
                [.privateKeyUsage, .biometryAny],
                &acErr
            ) else {
                let msg = acErr?.takeRetainedValue().localizedDescription ?? "SecAccessControlCreateWithFlags failed"
                throw SelfwareCoreError.biometricSignatureFailed(msg)
            }

            let keyAttributes: [String: Any] = [
                kSecAttrKeyType as String: kSecAttrKeyTypeECSECPrimeRandom,
                kSecAttrKeySizeInBits as String: 256,
                kSecAttrTokenID as String: kSecAttrTokenIDSecureEnclave,
                kSecUseAuthenticationContext as String: context,
                kSecPrivateKeyAttrs as String: [
                    kSecAttrIsPermanent as String: true,
                    kSecAttrApplicationTag as String: tagData,
                    kSecAttrLabel as String: "selfware-se-p256-v2:secure_enclave_hardware",
                    kSecAttrAccessControl as String: accessControl,
                ],
            ]

            var genErr: Unmanaged<CFError>?
            guard let createdKey = SecKeyCreateRandomKey(keyAttributes as CFDictionary, &genErr) else {
                let msg = genErr?.takeRetainedValue().localizedDescription
                    ?? "Secure Enclave P-256 hardware key unavailable on this device (software fallback refused)."
                throw SelfwareCoreError.biometricSignatureFailed(msg)
            }
            return (createdKey, .secureEnclaveHardware)
        }
    }

    private static func exportPublicKeyHexes(from privateKey: SecKey) throws -> (x963Hex: String, derHex: String, cryptoKitKey: P256.Signing.PublicKey) {
        guard let pubKey = SecKeyCopyPublicKey(privateKey) else {
            throw SelfwareCoreError.biometricSignatureFailed("SecKeyCopyPublicKey returned nil.")
        }
        var extErr: Unmanaged<CFError>?
        guard let x963Data = SecKeyCopyExternalRepresentation(pubKey, &extErr) as Data? else {
            let msg = extErr?.takeRetainedValue().localizedDescription ?? "Failed exporting P-256 X9.63 public key."
            throw SelfwareCoreError.biometricSignatureFailed(msg)
        }
        let ckPub = try P256.Signing.PublicKey(x963Representation: x963Data)
        return (
            x963Hex: MeshHexCodec.encodeHex(x963Data),
            derHex: MeshHexCodec.encodeHex(ckPub.derRepresentation),
            cryptoKitKey: ckPub
        )
    }

    public func enrollHardwareBiometricKey(
        deviceId: String,
        timestampMs: UInt64
    ) async throws -> BiometricHardwareEnrollment {
        #if targetEnvironment(simulator)
        throw SelfwareCoreError.biometricSignatureFailed(
            "iOS Simulator lacks physical Secure Enclave P-256 hardware; production LAN approval pairing refused."
        )
        #else
        let (context, modality) = try await evaluateBiometricContext(
            reason: "Enroll Secure Enclave hardware key for Selfware Desktop LAN pairing"
        )
        let (privateKey, provenance) = try loadOrCreateSecureEnclaveKey(context: context)
        guard provenance.isAllowedForRemoteApprovalRelease else {
            throw MeshProtocolError.untrustedBiometricKeyProvenance(provenance)
        }
        let exported = try Self.exportPublicKeyHexes(from: privateKey)
        let challenge = "selfware-mesh-se-p256-enroll:v1:\(deviceId):\(exported.x963Hex):\(timestampMs)"
        var sigErr: Unmanaged<CFError>?
        guard let sigDer = SecKeyCreateSignature(
            privateKey,
            .ecdsaSignatureMessageX962SHA256,
            Data(challenge.utf8) as CFData,
            &sigErr
        ) as Data? else {
            let msg = sigErr?.takeRetainedValue().localizedDescription ?? "Secure Enclave enrollment proof signature failed."
            throw MeshProtocolError.missingBiometricSignature(msg)
        }
        let parsedSig = try P256.Signing.ECDSASignature(derRepresentation: sigDer)
        guard exported.cryptoKitKey.isValidSignature(parsedSig, for: Data(challenge.utf8)) else {
            throw MeshProtocolError.missingBiometricSignature("Secure Enclave enrollment self-verification failed.")
        }
        return BiometricHardwareEnrollment(
            keyTag: keyTag,
            provenance: provenance,
            p256PublicKeyX963Hex: exported.x963Hex,
            p256PublicKeyDerHex: exported.derHex,
            attestationProofDerHex: MeshHexCodec.encodeHex(sigDer),
            attestationChallengeTranscript: challenge,
            biometricModality: modality
        )
        #endif
    }

    public func signApprovalAssertion(
        deviceId: String,
        approval: MobilePendingApproval,
        decision: String,
        timestampMs: UInt64
    ) async throws -> BiometricHardwareAssertion {
        let nonce = approval.biometricChallengeNonce.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard MeshHexCodec.isValidMeshSlug(nonce, minLen: 8, maxLen: 128) else {
            throw MeshProtocolError.missingBiometricChallengeNonce
        }
        guard MeshHexCodec.isValidLowerOrUpperHex(approval.payloadSha256, byteCount: 32) else {
            throw MeshProtocolError.invalidApprovalCard("payload_sha256 must be 64 hex chars.")
        }
        #if targetEnvironment(simulator)
        throw MeshProtocolError.missingBiometricSignature(
            "iOS Simulator lacks physical Secure Enclave hardware; remote approval signing refused."
        )
        #else
        let canonicalDecision = decision.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let (context, modality) = try await evaluateBiometricContext(
            reason: "Authorize '\(canonicalDecision.uppercased())' for \(approval.toolName) (\(approval.approvalId.prefix(12)))"
        )
        let (privateKey, provenance) = try loadOrCreateSecureEnclaveKey(context: context)
        guard provenance.isAllowedForRemoteApprovalRelease else {
            throw MeshProtocolError.untrustedBiometricKeyProvenance(provenance)
        }
        let exported = try Self.exportPublicKeyHexes(from: privateKey)
        let transcript = MeshProtocolSchemas.buildBiometricAssertionTranscript(
            deviceId: deviceId,
            approvalId: approval.approvalId,
            biometricChallengeNonce: nonce,
            payloadSha256: approval.payloadSha256,
            decision: canonicalDecision,
            timestampMs: timestampMs,
            biometricModality: modality
        )
        var sigErr: Unmanaged<CFError>?
        guard let sigDer = SecKeyCreateSignature(
            privateKey,
            .ecdsaSignatureMessageX962SHA256,
            Data(transcript.utf8) as CFData,
            &sigErr
        ) as Data? else {
            let msg = sigErr?.takeRetainedValue().localizedDescription ?? "SecKeyCreateSignature returned nil."
            throw MeshProtocolError.missingBiometricSignature(msg)
        }
        let ckSig = try P256.Signing.ECDSASignature(derRepresentation: sigDer)
        guard exported.cryptoKitKey.isValidSignature(ckSig, for: Data(transcript.utf8)) else {
            throw MeshProtocolError.missingBiometricSignature("P-256 ECDSA-SHA256 self-verification failed.")
        }
        return BiometricHardwareAssertion(
            provenance: provenance,
            biometricModality: modality,
            p256PublicKeyX963Hex: exported.x963Hex,
            p256PublicKeyDerHex: exported.derHex,
            signatureDerHex: MeshHexCodec.encodeHex(sigDer),
            signatureRawHex: MeshHexCodec.encodeHex(ckSig.rawRepresentation),
            transcript: transcript,
            timestampMs: timestampMs
        )
        #endif
    }
}

// MARK: - Unified AirGapNetworkController Across Downloads & Mesh Requests (P0 #4)

public enum AirGapNetworkError: Error, LocalizedError, Equatable, Sendable {
    case hardLockEngaged
    case invalidUrl(String)
    case unpinnedDownloadUrl(String)
    case dnsResolutionFailed(host: String, detail: String)
    case disallowedResolvedIp(host: String, ip: String)
    case redirectBlocked(statusCode: Int)
    case responseTooLarge(maxBytes: Int)
    case cancelledByHardLock
    case transportFailed(String)

    public var errorDescription: String? {
        switch self {
        case .hardLockEngaged:
            return "Blocked by Air-Gap Hard Lock (0 B egress enforced)."
        case .invalidUrl(let raw):
            return "Malformed or disallowed URL: \(raw)"
        case .unpinnedDownloadUrl(let raw):
            return "Model download blocked: URL is not an exact pinned HTTPS HuggingFace artifact (\(raw))."
        case .dnsResolutionFailed(let host, let detail):
            return "DNS resolution failed for '\(host)': \(detail)"
        case .disallowedResolvedIp(let host, let ip):
            return "Blocked DNS rebinding / non-LAN IP '\(ip)' resolved for '\(host)'."
        case .redirectBlocked(let statusCode):
            return "Blocked HTTP redirect (status \(statusCode)); 0 redirects permitted."
        case .responseTooLarge(let maxBytes):
            return "Mesh response exceeded \(maxBytes) byte cap (1 MiB)."
        case .cancelledByHardLock:
            return "Network operation cancelled by Air-Gap Hard Lock."
        case .transportFailed(let detail):
            return detail
        }
    }
}

public struct SocketTelemetrySnapshot: Equatable, Sendable {
    public let lanTxBytes: UInt64
    public let lanRxBytes: UInt64
    public let modelDownloadRxBytes: UInt64
    public let blockedRequests: UInt64
    public let cancelledTasks: UInt64
    public let activeTaskCount: Int
    public let hardLocked: Bool

    public init(
        lanTxBytes: UInt64 = 0,
        lanRxBytes: UInt64 = 0,
        modelDownloadRxBytes: UInt64 = 0,
        blockedRequests: UInt64 = 0,
        cancelledTasks: UInt64 = 0,
        activeTaskCount: Int = 0,
        hardLocked: Bool = true
    ) {
        self.lanTxBytes = lanTxBytes
        self.lanRxBytes = lanRxBytes
        self.modelDownloadRxBytes = modelDownloadRxBytes
        self.blockedRequests = blockedRequests
        self.cancelledTasks = cancelledTasks
        self.activeTaskCount = activeTaskCount
        self.hardLocked = hardLocked
    }
}

public struct AirGapHttpResponse: Equatable, Sendable {
    public let statusCode: Int
    public let headers: [String: String]
    public let body: Data
    public let resolvedIp: String
    public let txBytes: UInt64
    public let rxBytes: UInt64

    public init(
        statusCode: Int,
        headers: [String: String],
        body: Data,
        resolvedIp: String,
        txBytes: UInt64,
        rxBytes: UInt64
    ) {
        self.statusCode = statusCode
        self.headers = headers
        self.body = body
        self.resolvedIp = resolvedIp
        self.txBytes = txBytes
        self.rxBytes = rxBytes
    }
}

/// Unified network gatekeeper managing ALL `LocalModelInstaller` GGUF downloads and ALL `ControlPlaneStore`
/// mesh `pair` / `poll` / `decide` tasks:
/// - Tracks every active `URLSessionTask` and supports atomic Hard Lock cancellation + quiescence awaiting (`activeTaskCount == 0`)
/// - Resolves hostnames via POSIX `getaddrinfo`, verifying EVERY resolved IPv4/IPv6 belongs to the sovereign mesh boundary,
///   and rewrites socket URLs to the verified IP literal with the original `Host` header preserved
/// - Blocks ALL HTTP redirects (`willPerformHTTPRedirection -> completionHandler(nil)` + `3xx` error)
/// - Enforces a strict `1_048_576` byte (`1 MiB`) cap on mesh HTTP responses
/// - Records every socket TX/RX/blocked/error outcome into `PrivacyLedger` via `recordNetworkOutcome`
public final class AirGapNetworkController: NSObject, @unchecked Sendable {
    public static let maxMeshResponseBytes: Int = 1_048_576
    public static let pinnedHuggingFaceHost = "huggingface.co"

    public typealias DnsResolver = @Sendable (_ host: String) throws -> [String]
    public typealias OutcomeSink = @Sendable (_ outcome: NetworkSocketOutcome) -> Void

    public struct DownloadCallbacks: Sendable {
        public let onProgress: @Sendable (_ written: Int64, _ expected: Int64) -> Void
        public let onFinishedFile: @Sendable (_ tempFileURL: URL, _ rxBytes: UInt64) -> Void
        public let onCompleteError: @Sendable (_ error: Error?, _ resumeData: Data?, _ cancelledByHardLock: Bool) -> Void

        public init(
            onProgress: @escaping @Sendable (_ written: Int64, _ expected: Int64) -> Void,
            onFinishedFile: @escaping @Sendable (_ tempFileURL: URL, _ rxBytes: UInt64) -> Void,
            onCompleteError: @escaping @Sendable (_ error: Error?, _ resumeData: Data?, _ cancelledByHardLock: Bool) -> Void
        ) {
            self.onProgress = onProgress
            self.onFinishedFile = onFinishedFile
            self.onCompleteError = onCompleteError
        }
    }

    private final class MeshDataTaskContext: @unchecked Sendable {
        let trackingId: UInt64
        let purpose: String
        let originalUrl: String
        let resolvedIp: String
        let method: String
        let txBytes: UInt64
        let maxBytes: Int
        var buffer = Data()
        var httpResponse: HTTPURLResponse?
        var exceededCap = false
        var redirectAttempted = false
        var cancelledByHardLock = false
        var continuation: CheckedContinuation<AirGapHttpResponse, Error>?

        init(
            trackingId: UInt64,
            purpose: String,
            originalUrl: String,
            resolvedIp: String,
            method: String,
            txBytes: UInt64,
            maxBytes: Int,
            continuation: CheckedContinuation<AirGapHttpResponse, Error>
        ) {
            self.trackingId = trackingId
            self.purpose = purpose
            self.originalUrl = originalUrl
            self.resolvedIp = resolvedIp
            self.method = method
            self.txBytes = txBytes
            self.maxBytes = maxBytes
            self.continuation = continuation
        }
    }

    private final class DownloadTaskContext: @unchecked Sendable {
        let trackingId: UInt64
        let modelId: String
        let url: String
        let callbacks: DownloadCallbacks
        var rxBytes: UInt64 = 0
        var redirectAttempted = false
        var cancelledByHardLock = false
        var deliveredFile = false

        init(trackingId: UInt64, modelId: String, url: String, callbacks: DownloadCallbacks) {
            self.trackingId = trackingId
            self.modelId = modelId
            self.url = url
            self.callbacks = callbacks
        }
    }

    private let stateLock = NSLock()
    private var hardLocked: Bool
    private var nextTrackingId: UInt64 = 1
    private var activeTasks: [UInt64: URLSessionTask] = [:]
    private var meshContextsByTaskId: [Int: MeshDataTaskContext] = [:]
    private var downloadContextsByTaskId: [Int: DownloadTaskContext] = [:]
    private var quiescenceWaiters: [CheckedContinuation<Void, Never>] = []

    private var lanTxBytes: UInt64 = 0
    private var lanRxBytes: UInt64 = 0
    private var modelDownloadRxBytes: UInt64 = 0
    private var blockedRequests: UInt64 = 0
    private var cancelledTasks: UInt64 = 0

    private let dnsResolver: DnsResolver
    private var nativeClientBox: (any SelfwareSubstrateManaging)?
    private var outcomeSink: OutcomeSink?
    private var session: URLSession!

    public init(
        initiallyHardLocked: Bool = true,
        configuration: URLSessionConfiguration? = nil,
        dnsResolver: DnsResolver? = nil,
        nativeClient: (any SelfwareSubstrateManaging)? = nil,
        outcomeSink: OutcomeSink? = nil
    ) {
        self.hardLocked = initiallyHardLocked
        self.dnsResolver = dnsResolver ?? { host in try Self.resolveHostWithGetAddrInfo(host) }
        self.nativeClientBox = nativeClient
        self.outcomeSink = outcomeSink
        super.init()

        let cfg = configuration ?? {
            let ephemeral = URLSessionConfiguration.ephemeral
            ephemeral.waitsForConnectivity = false
            ephemeral.timeoutIntervalForRequest = 8
            ephemeral.timeoutIntervalForResource = 300
            ephemeral.httpShouldSetCookies = false
            ephemeral.urlCache = nil
            return ephemeral
        }()
        self.session = URLSession(configuration: cfg, delegate: self, delegateQueue: nil)
    }

    deinit {
        session.invalidateAndCancel()
    }

    public func bindNativeClient(
        _ client: (any SelfwareSubstrateManaging)?,
        outcomeSink: OutcomeSink? = nil
    ) {
        stateLock.lock()
        self.nativeClientBox = client
        if let outcomeSink {
            self.outcomeSink = outcomeSink
        }
        stateLock.unlock()
    }

    public var isHardLocked: Bool {
        stateLock.lock()
        defer { stateLock.unlock() }
        return hardLocked
    }

    public var activeTaskCount: Int {
        stateLock.lock()
        defer { stateLock.unlock() }
        return activeTasks.count
    }

    public var telemetrySnapshot: SocketTelemetrySnapshot {
        stateLock.lock()
        defer { stateLock.unlock() }
        return SocketTelemetrySnapshot(
            lanTxBytes: lanTxBytes,
            lanRxBytes: lanRxBytes,
            modelDownloadRxBytes: modelDownloadRxBytes,
            blockedRequests: blockedRequests,
            cancelledTasks: cancelledTasks,
            activeTaskCount: activeTasks.count,
            hardLocked: hardLocked
        )
    }

    /// Synchronously flips `hardLocked`. When `locked == true`, atomically cancels all active tasks
    /// and invokes `cancelOperation(0)` on the bound native client without blocking.
    public func setHardLocked(_ locked: Bool) {
        var tasksToCancel: [URLSessionTask] = []
        var clientToCancel: (any SelfwareSubstrateManaging)?

        stateLock.lock()
        hardLocked = locked
        if locked {
            clientToCancel = nativeClientBox
            tasksToCancel = Array(activeTasks.values)
            for (_, ctx) in meshContextsByTaskId {
                ctx.cancelledByHardLock = true
            }
            for (_, ctx) in downloadContextsByTaskId {
                ctx.cancelledByHardLock = true
            }
            cancelledTasks += UInt64(tasksToCancel.count)
        }
        stateLock.unlock()

        if locked {
            _ = clientToCancel?.cancelOperation(0)
            for task in tasksToCancel {
                task.cancel()
            }
            emitOutcome(
                NetworkSocketOutcome(
                    purpose: "air_gap_hard_lock",
                    url: "selfware://airgap/lock",
                    method: "LOCK",
                    blocked: false,
                    hardLocked: true
                )
            )
        }
    }

    /// Atomically engages Air-Gap Hard Lock, cancels all active download & mesh tasks,
    /// invokes `cancelOperation(0)` on the native handle, and awaits `activeTaskCount == 0`.
    public func engageHardLock() async {
        setHardLocked(true)
        await awaitQuiescence()
    }

    private func withStateLock<T>(_ body: () -> T) -> T {
        stateLock.lock()
        defer { stateLock.unlock() }
        return body()
    }

    /// Suspends until `activeTaskCount == 0`.
    public func awaitQuiescence() async {
        await withCheckedContinuation { (cont: CheckedContinuation<Void, Never>) in
            let isAlreadyEmpty: Bool = withStateLock {
                if activeTasks.isEmpty {
                    return true
                }
                quiescenceWaiters.append(cont)
                return false
            }
            if isAlreadyEmpty {
                cont.resume(returning: ())
            }
        }
    }

    /// Registers an externally constructed `URLSessionTask` (e.g. for deterministic Hard Lock cancellation tests)
    /// and returns its tracking token (`nil` if `hardLocked` is already engaged, in which case the task is immediately cancelled).
    @discardableResult
    public func registerManagedTask(_ task: URLSessionTask) -> UInt64? {
        stateLock.lock()
        if hardLocked {
            blockedRequests += 1
            stateLock.unlock()
            task.cancel()
            return nil
        }
        let id = nextTrackingId
        nextTrackingId += 1
        activeTasks[id] = task
        stateLock.unlock()
        return id
    }

    public func unregisterManagedTask(_ trackingId: UInt64) {
        var waiters: [CheckedContinuation<Void, Never>] = []
        stateLock.lock()
        activeTasks.removeValue(forKey: trackingId)
        if activeTasks.isEmpty && !quiescenceWaiters.isEmpty {
            waiters = quiescenceWaiters
            quiescenceWaiters.removeAll()
        }
        stateLock.unlock()
        for w in waiters {
            w.resume(returning: ())
        }
    }

    // MARK: - POSIX getaddrinfo Resolution & Sovereign Mesh IP Verification

    public static func resolveHostWithGetAddrInfo(_ host: String) throws -> [String] {
        let cleaned = stripIpv6Brackets(host).trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleaned.isEmpty else {
            throw AirGapNetworkError.dnsResolutionFailed(host: host, detail: "Empty host")
        }
        var hints = Darwin.addrinfo()
        hints.ai_family = AF_UNSPEC
        hints.ai_socktype = SOCK_STREAM

        var res: UnsafeMutablePointer<Darwin.addrinfo>?
        let rc = Darwin.getaddrinfo(cleaned, nil, &hints, &res)
        guard rc == 0, let first = res else {
            let msg = rc == 0 ? "No addresses returned" : String(cString: gai_strerror(rc))
            throw AirGapNetworkError.dnsResolutionFailed(host: host, detail: msg)
        }
        defer { Darwin.freeaddrinfo(first) }

        var ips: [String] = []
        var seen: Set<String> = []
        var cursor: UnsafeMutablePointer<Darwin.addrinfo>? = first
        while let info = cursor {
            if let addr = info.pointee.ai_addr {
                if info.pointee.ai_family == AF_INET {
                    var sin = addr.withMemoryRebound(to: Darwin.sockaddr_in.self, capacity: 1) { $0.pointee }
                    var buf = [CChar](repeating: 0, count: Int(INET_ADDRSTRLEN))
                    if Darwin.inet_ntop(AF_INET, &sin.sin_addr, &buf, socklen_t(INET_ADDRSTRLEN)) != nil {
                        let ip = String(cString: buf)
                        if seen.insert(ip).inserted {
                            ips.append(ip)
                        }
                    }
                } else if info.pointee.ai_family == AF_INET6 {
                    var sin6 = addr.withMemoryRebound(to: Darwin.sockaddr_in6.self, capacity: 1) { $0.pointee }
                    var buf = [CChar](repeating: 0, count: Int(INET6_ADDRSTRLEN))
                    if Darwin.inet_ntop(AF_INET6, &sin6.sin6_addr, &buf, socklen_t(INET6_ADDRSTRLEN)) != nil {
                        let ip = String(cString: buf)
                        if seen.insert(ip).inserted {
                            ips.append(ip)
                        }
                    }
                }
            }
            cursor = info.pointee.ai_next
        }
        guard !ips.isEmpty else {
            throw AirGapNetworkError.dnsResolutionFailed(host: host, detail: "Zero IPv4/IPv6 records")
        }
        return ips
    }

    private static func stripIpv6Brackets(_ raw: String) -> String {
        if raw.hasPrefix("[") && raw.hasSuffix("]") && raw.count >= 2 {
            return String(raw.dropFirst().dropLast())
        }
        return raw
    }

    /// Returns `true` iff `ipLiteral` is a canonical IPv4 or IPv6 address inside the sovereign mesh boundary:
    /// - IPv4 loopback `127.0.0.0/8`, RFC-1918 (`10/8`, `172.16/12`, `192.168/16`), or Tailscale `100.64/10` excluding `100.100.100.200`
    ///   (rejecting `169.254/16` cloud IMDS, `0.0.0.0/8`, multicast, broadcast, and all public IPs)
    /// - IPv6 loopback `::1`, ULA `fc00::/7` excluding `fd00:ec2::254`, link-local `fe80::/10`, or IPv4-mapped allowed IPv4.
    public static func isAllowedMeshIp(_ ipLiteral: String) -> Bool {
        let unbracketed = stripIpv6Brackets(ipLiteral.trimmingCharacters(in: .whitespacesAndNewlines))
        let withoutZone = unbracketed.split(separator: "%", maxSplits: 1, omittingEmptySubsequences: false).first.map(String.init) ?? unbracketed
        guard !withoutZone.isEmpty else { return false }

        var v4 = Darwin.in_addr()
        if withoutZone.withCString({ Darwin.inet_pton(AF_INET, $0, &v4) }) == 1 {
            // Require canonical dotted-quad (no octal/shortened forms)
            let segments = withoutZone.split(separator: ".", omittingEmptySubsequences: false)
            guard segments.count == 4,
                  segments.allSatisfy({ seg in
                      !seg.isEmpty
                          && seg.allSatisfy(\.isNumber)
                          && !(seg.count > 1 && seg.first == "0")
                          && (Int(seg) ?? -1) <= 255
                  })
            else {
                return false
            }
            let hostOrder = UInt32(bigEndian: v4.s_addr)
            let a = UInt8((hostOrder >> 24) & 0xFF)
            let b = UInt8((hostOrder >> 16) & 0xFF)
            let c = UInt8((hostOrder >> 8) & 0xFF)
            let d = UInt8(hostOrder & 0xFF)
            return isAllowedIpv4Octets(a, b, c, d)
        }

        var v6 = Darwin.in6_addr()
        if withoutZone.withCString({ Darwin.inet_pton(AF_INET6, $0, &v6) }) == 1 {
            let bytes: [UInt8] = withUnsafeBytes(of: &v6) { Array($0) }
            guard bytes.count == 16 else { return false }
            // Unspecified `::` or multicast `ff00::/8`
            if bytes.allSatisfy({ $0 == 0 }) || bytes[0] == 0xFF {
                return false
            }
            // Loopback `::1`
            if bytes[0..<15].allSatisfy({ $0 == 0 }) && bytes[15] == 1 {
                return true
            }
            // AWS IPv6 IMDS `fd00:ec2::254`
            let awsImdsV6: [UInt8] = [0xFD, 0x00, 0x0E, 0xC2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x02, 0x54]
            if bytes == awsImdsV6 {
                return false
            }
            // IPv4-mapped `::ffff:a.b.c.d`
            if bytes[0..<10].allSatisfy({ $0 == 0 }) && bytes[10] == 0xFF && bytes[11] == 0xFF {
                return isAllowedIpv4Octets(bytes[12], bytes[13], bytes[14], bytes[15])
            }
            // Reject legacy IPv4-compatible `::a.b.c.d`
            if bytes[0..<12].allSatisfy({ $0 == 0 }) {
                return false
            }
            let seg0 = (UInt16(bytes[0]) << 8) | UInt16(bytes[1])
            // ULA `fc00::/7` or IPv6 link-local `fe80::/10`
            if (seg0 & 0xFE00) == 0xFC00 || (seg0 & 0xFFC0) == 0xFE80 {
                return true
            }
            return false
        }

        return false
    }

    private static func isAllowedIpv4Octets(_ a: UInt8, _ b: UInt8, _ c: UInt8, _ d: UInt8) -> Bool {
        if a == 0 || a >= 224 { return false } // unspecified, multicast, broadcast
        if a == 169 && b == 254 { return false } // link-local / cloud IMDS 169.254.169.254
        if a == 100 && b == 100 && c == 100 && d == 200 { return false } // Alibaba IMDS
        if a == 127 { return true } // loopback
        if a == 10 { return true } // RFC-1918
        if a == 172 && (16...31).contains(b) { return true } // RFC-1918
        if a == 192 && b == 168 { return true } // RFC-1918
        if a == 100 && (64...127).contains(b) { return true } // Tailscale CGNAT
        return false
    }

    /// Validates URL authority, resolves via `dnsResolver`, verifies EVERY resolved IP passes `isAllowedMeshIp`,
    /// and rewrites the socket target URL to the verified IP literal with `Host` header preserved.
    public func resolveAndPinMeshUrl(_ url: URL) throws -> (pinnedUrl: URL, hostHeader: String, resolvedIp: String) {
        guard let components = URLComponents(url: url, resolvingAgainstBaseURL: false),
              let scheme = components.scheme?.lowercased(),
              scheme == "http" || scheme == "https",
              components.user == nil,
              components.password == nil,
              let rawHost = components.host,
              !rawHost.isEmpty
        else {
            throw AirGapNetworkError.invalidUrl(url.absoluteString)
        }
        if let port = components.port, port <= 0 || port > 65535 {
            throw AirGapNetworkError.invalidUrl(url.absoluteString)
        }

        let cleanHost = Self.stripIpv6Brackets(rawHost)
        let hostHeader: String = {
            let formattedHost = cleanHost.contains(":") ? "[\(cleanHost)]" : cleanHost
            if let port = components.port {
                return "\(formattedHost):\(port)"
            }
            return formattedHost
        }()

        let resolvedIps: [String]
        if Self.isAllowedMeshIp(cleanHost) {
            resolvedIps = [cleanHost]
        } else {
            // Reject numeric/spoofed hostnames before DNS lookup if they look like public IP literals
            var probeV4 = Darwin.in_addr()
            var probeV6 = Darwin.in6_addr()
            if cleanHost.withCString({ Darwin.inet_pton(AF_INET, $0, &probeV4) }) == 1
                || cleanHost.withCString({ Darwin.inet_pton(AF_INET6, $0, &probeV6) }) == 1
            {
                throw AirGapNetworkError.disallowedResolvedIp(host: cleanHost, ip: cleanHost)
            }
            let lower = cleanHost.lowercased()
            let allowedHostname = lower == "localhost"
                || ((lower.hasSuffix(".local") || lower.hasSuffix(".lan") || lower.hasSuffix(".ts.net"))
                    && !lower.hasPrefix(".")
                    && !lower.contains(".."))
            guard allowedHostname else {
                throw AirGapNetworkError.invalidUrl(url.absoluteString)
            }
            resolvedIps = try dnsResolver(cleanHost)
        }

        guard !resolvedIps.isEmpty else {
            throw AirGapNetworkError.dnsResolutionFailed(host: cleanHost, detail: "No addresses resolved")
        }
        for ip in resolvedIps {
            guard Self.isAllowedMeshIp(ip) else {
                throw AirGapNetworkError.disallowedResolvedIp(host: cleanHost, ip: ip)
            }
        }

        let primaryIp = Self.stripIpv6Brackets(resolvedIps[0])
        let cleanIpNoZone = primaryIp.split(separator: "%", maxSplits: 1).first.map(String.init) ?? primaryIp
        var pinned = components
        pinned.percentEncodedHost = cleanIpNoZone.contains(":") ? "[\(cleanIpNoZone)]" : cleanIpNoZone
        guard let pinnedUrl = pinned.url else {
            throw AirGapNetworkError.invalidUrl(url.absoluteString)
        }
        return (pinnedUrl: pinnedUrl, hostHeader: hostHeader, resolvedIp: cleanIpNoZone)
    }

    // MARK: - Mesh Request Execution (<= 1 MiB Cap, 0 Redirects, Resolved-IP Pinned)

    public func performMeshRequest(
        url: URL,
        method: String,
        headers: [String: String] = [:],
        body: Data? = nil,
        purpose: String,
        maxResponseBytes: Int = AirGapNetworkController.maxMeshResponseBytes
    ) async throws -> AirGapHttpResponse {
        let locked = withStateLock { hardLocked }
        if locked {
            recordBlocked(purpose: purpose, url: url.absoluteString, method: method, reason: "air_gap_hard_locked", hardLocked: true)
            throw AirGapNetworkError.hardLockEngaged
        }

        let pinned: (pinnedUrl: URL, hostHeader: String, resolvedIp: String)
        do {
            pinned = try resolveAndPinMeshUrl(url)
        } catch {
            recordBlocked(purpose: purpose, url: url.absoluteString, method: method, reason: error.localizedDescription, hardLocked: false)
            throw error
        }

        var request = URLRequest(url: pinned.pinnedUrl)
        request.httpMethod = method
        request.setValue(pinned.hostHeader, forHTTPHeaderField: "Host")
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        if body != nil {
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        for (k, v) in headers {
            request.setValue(v, forHTTPHeaderField: k)
        }
        request.httpBody = body

        let headerBytesEstimate = request.allHTTPHeaderFields?.reduce(0) { $0 + $1.key.utf8.count + $1.value.utf8.count + 4 } ?? 0
        let txBytes = UInt64((body?.count ?? 0) + headerBytesEstimate + method.utf8.count + pinned.pinnedUrl.path.utf8.count + 16)

        return try await withCheckedThrowingContinuation { (cont: CheckedContinuation<AirGapHttpResponse, Error>) in
            let task = session.dataTask(with: request)
            stateLock.lock()
            if hardLocked {
                blockedRequests += 1
                stateLock.unlock()
                task.cancel()
                recordBlocked(purpose: purpose, url: url.absoluteString, method: method, reason: "air_gap_hard_locked", hardLocked: true)
                cont.resume(throwing: AirGapNetworkError.hardLockEngaged)
                return
            }
            let trackingId = nextTrackingId
            nextTrackingId += 1
            activeTasks[trackingId] = task
            let ctx = MeshDataTaskContext(
                trackingId: trackingId,
                purpose: purpose,
                originalUrl: url.absoluteString,
                resolvedIp: pinned.resolvedIp,
                method: method,
                txBytes: txBytes,
                maxBytes: max(1, min(maxResponseBytes, Self.maxMeshResponseBytes)),
                continuation: cont
            )
            meshContextsByTaskId[task.taskIdentifier] = ctx
            stateLock.unlock()

            task.resume()
        }
    }

    // MARK: - Pinned GGUF Model Downloads (0 Redirects Allowed When Blocked, Tracked for Hard-Lock Quiescence)

    public static func isAllowedModelDownloadUrl(_ url: URL) -> Bool {
        guard let components = URLComponents(url: url, resolvingAgainstBaseURL: false),
              components.scheme?.lowercased() == "https",
              components.user == nil,
              components.password == nil,
              let host = components.host?.lowercased(),
              host == pinnedHuggingFaceHost,
              components.path.hasSuffix(".gguf"),
              !components.path.contains("..")
        else {
            return false
        }
        return true
    }

    @discardableResult
    public func startModelDownload(
        modelId: String,
        url: URL,
        resumeData: Data? = nil,
        callbacks: DownloadCallbacks
    ) throws -> URLSessionDownloadTask {
        stateLock.lock()
        let locked = hardLocked
        stateLock.unlock()
        if locked {
            recordBlocked(purpose: "verified_model_download", url: url.absoluteString, method: "GET", reason: "air_gap_hard_locked", hardLocked: true)
            throw AirGapNetworkError.hardLockEngaged
        }
        guard Self.isAllowedModelDownloadUrl(url) else {
            recordBlocked(purpose: "verified_model_download", url: url.absoluteString, method: "GET", reason: "unpinned_model_download_url", hardLocked: false)
            throw AirGapNetworkError.unpinnedDownloadUrl(url.absoluteString)
        }

        let task: URLSessionDownloadTask
        if let resumeData {
            task = session.downloadTask(withResumeData: resumeData)
        } else {
            task = session.downloadTask(with: url)
        }
        task.taskDescription = modelId

        stateLock.lock()
        if hardLocked {
            blockedRequests += 1
            stateLock.unlock()
            task.cancel()
            recordBlocked(purpose: "verified_model_download", url: url.absoluteString, method: "GET", reason: "air_gap_hard_locked", hardLocked: true)
            throw AirGapNetworkError.hardLockEngaged
        }
        let trackingId = nextTrackingId
        nextTrackingId += 1
        activeTasks[trackingId] = task
        downloadContextsByTaskId[task.taskIdentifier] = DownloadTaskContext(
            trackingId: trackingId,
            modelId: modelId,
            url: url.absoluteString,
            callbacks: callbacks
        )
        stateLock.unlock()

        task.resume()
        return task
    }

    private func recordBlocked(
        purpose: String,
        url: String,
        method: String,
        reason: String,
        hardLocked: Bool
    ) {
        stateLock.lock()
        blockedRequests += 1
        stateLock.unlock()
        emitOutcome(
            NetworkSocketOutcome(
                purpose: purpose,
                url: url,
                method: method,
                txBytes: 0,
                rxBytes: 0,
                blocked: true,
                blockReason: reason,
                hardLocked: hardLocked
            )
        )
    }

    public func emitOutcome(_ outcome: NetworkSocketOutcome) {
        stateLock.lock()
        let client = nativeClientBox
        let sink = outcomeSink
        let isMesh = outcome.purpose.contains("mesh") || outcome.purpose.contains("lan") || outcome.purpose.contains("pair")
        if !outcome.blocked {
            if isMesh {
                lanTxBytes += outcome.txBytes
                lanRxBytes += outcome.rxBytes
            } else if outcome.purpose == "verified_model_download" {
                modelDownloadRxBytes += outcome.rxBytes
            }
        }
        stateLock.unlock()

        _ = try? client?.recordNetworkOutcome(outcome)
        sink?(outcome)
    }
}

extension AirGapNetworkController: URLSessionDataDelegate, URLSessionDownloadDelegate {
    public func urlSession(
        _ session: URLSession,
        task: URLSessionTask,
        willPerformHTTPRedirection response: HTTPURLResponse,
        newRequest request: URLRequest,
        completionHandler: @escaping (URLRequest?) -> Void
    ) {
        stateLock.lock()
        if let meshCtx = meshContextsByTaskId[task.taskIdentifier] {
            meshCtx.redirectAttempted = true
        }
        if let dlCtx = downloadContextsByTaskId[task.taskIdentifier] {
            dlCtx.redirectAttempted = true
        }
        blockedRequests += 1
        stateLock.unlock()

        // Zero redirects permitted (`P0 #4`): refuse redirection target unconditionally!
        completionHandler(nil)
    }

    public func urlSession(
        _ session: URLSession,
        dataTask: URLSessionDataTask,
        didReceive response: URLResponse,
        completionHandler: @escaping (URLSession.ResponseDisposition) -> Void
    ) {
        stateLock.lock()
        let ctx = meshContextsByTaskId[dataTask.taskIdentifier]
        stateLock.unlock()

        guard let ctx else {
            completionHandler(.cancel)
            return
        }
        if let http = response as? HTTPURLResponse {
            ctx.httpResponse = http
            if (300..<400).contains(http.statusCode) || ctx.redirectAttempted {
                ctx.redirectAttempted = true
                completionHandler(.cancel)
                return
            }
        }
        if response.expectedContentLength > Int64(ctx.maxBytes) {
            ctx.exceededCap = true
            completionHandler(.cancel)
            return
        }
        completionHandler(.allow)
    }

    public func urlSession(
        _ session: URLSession,
        dataTask: URLSessionDataTask,
        didReceive data: Data
    ) {
        stateLock.lock()
        let ctx = meshContextsByTaskId[dataTask.taskIdentifier]
        stateLock.unlock()
        guard let ctx else { return }

        if ctx.buffer.count + data.count > ctx.maxBytes {
            ctx.exceededCap = true
            dataTask.cancel()
            return
        }
        ctx.buffer.append(data)
    }

    public func urlSession(
        _ session: URLSession,
        downloadTask: URLSessionDownloadTask,
        didWriteData bytesWritten: Int64,
        totalBytesWritten: Int64,
        totalBytesExpectedToWrite: Int64
    ) {
        stateLock.lock()
        let ctx = downloadContextsByTaskId[downloadTask.taskIdentifier]
        stateLock.unlock()
        guard let ctx else { return }
        if totalBytesWritten > 0 {
            ctx.rxBytes = UInt64(totalBytesWritten)
        }
        ctx.callbacks.onProgress(totalBytesWritten, totalBytesExpectedToWrite)
    }

    public func urlSession(
        _ session: URLSession,
        downloadTask: URLSessionDownloadTask,
        didFinishDownloadingTo location: URL
    ) {
        stateLock.lock()
        let ctx = downloadContextsByTaskId[downloadTask.taskIdentifier]
        let locked = hardLocked
        stateLock.unlock()
        guard let ctx else { return }

        if locked || ctx.cancelledByHardLock {
            return
        }
        if let http = downloadTask.response as? HTTPURLResponse,
           (300..<400).contains(http.statusCode) || ctx.redirectAttempted
        {
            ctx.redirectAttempted = true
            return
        }
        ctx.deliveredFile = true
        ctx.callbacks.onFinishedFile(location, ctx.rxBytes)
    }

    public func urlSession(
        _ session: URLSession,
        task: URLSessionTask,
        didCompleteWithError error: Error?
    ) {
        var meshCtx: MeshDataTaskContext?
        var dlCtx: DownloadTaskContext?
        var waiters: [CheckedContinuation<Void, Never>] = []
        var lockedNow = false

        stateLock.lock()
        lockedNow = hardLocked
        if let m = meshContextsByTaskId.removeValue(forKey: task.taskIdentifier) {
            meshCtx = m
            activeTasks.removeValue(forKey: m.trackingId)
        }
        if let d = downloadContextsByTaskId.removeValue(forKey: task.taskIdentifier) {
            dlCtx = d
            activeTasks.removeValue(forKey: d.trackingId)
        }
        if activeTasks.isEmpty && !quiescenceWaiters.isEmpty {
            waiters = quiescenceWaiters
            quiescenceWaiters.removeAll()
        }
        stateLock.unlock()

        defer {
            for waiter in waiters {
                waiter.resume(returning: ())
            }
        }

        if let m = meshCtx {
            let cont = m.continuation
            m.continuation = nil
            let rxBytes = UInt64(m.buffer.count)
            let statusCode = m.httpResponse?.statusCode ?? (task.response as? HTTPURLResponse)?.statusCode

            if m.cancelledByHardLock || lockedNow {
                emitOutcome(
                    NetworkSocketOutcome(
                        purpose: m.purpose,
                        url: m.originalUrl,
                        resolvedIp: m.resolvedIp,
                        method: m.method,
                        statusCode: statusCode,
                        txBytes: m.txBytes,
                        rxBytes: rxBytes,
                        blocked: true,
                        blockReason: "cancelled_by_hard_lock",
                        hardLocked: true
                    )
                )
                cont?.resume(throwing: AirGapNetworkError.cancelledByHardLock)
                return
            }

            if m.redirectAttempted || (statusCode.map { (300..<400).contains($0) } ?? false) {
                let code = statusCode ?? 302
                emitOutcome(
                    NetworkSocketOutcome(
                        purpose: m.purpose,
                        url: m.originalUrl,
                        resolvedIp: m.resolvedIp,
                        method: m.method,
                        statusCode: code,
                        txBytes: m.txBytes,
                        rxBytes: rxBytes,
                        blocked: true,
                        blockReason: "redirect_blocked_\(code)",
                        hardLocked: false
                    )
                )
                cont?.resume(throwing: AirGapNetworkError.redirectBlocked(statusCode: code))
                return
            }

            if m.exceededCap {
                emitOutcome(
                    NetworkSocketOutcome(
                        purpose: m.purpose,
                        url: m.originalUrl,
                        resolvedIp: m.resolvedIp,
                        method: m.method,
                        statusCode: statusCode,
                        txBytes: m.txBytes,
                        rxBytes: rxBytes,
                        blocked: true,
                        blockReason: "response_exceeded_1mib_cap",
                        hardLocked: false
                    )
                )
                cont?.resume(throwing: AirGapNetworkError.responseTooLarge(maxBytes: m.maxBytes))
                return
            }

            if let error {
                emitOutcome(
                    NetworkSocketOutcome(
                        purpose: m.purpose,
                        url: m.originalUrl,
                        resolvedIp: m.resolvedIp,
                        method: m.method,
                        statusCode: statusCode,
                        txBytes: m.txBytes,
                        rxBytes: rxBytes,
                        blocked: false,
                        blockReason: error.localizedDescription,
                        hardLocked: false
                    )
                )
                cont?.resume(throwing: AirGapNetworkError.transportFailed(error.localizedDescription))
                return
            }

            var responseHeaders: [String: String] = [:]
            if let allHeaders = (m.httpResponse ?? (task.response as? HTTPURLResponse))?.allHeaderFields {
                for (k, v) in allHeaders {
                    responseHeaders[String(describing: k).lowercased()] = String(describing: v)
                }
            }
            let code = statusCode ?? 200
            emitOutcome(
                NetworkSocketOutcome(
                    purpose: m.purpose,
                    url: m.originalUrl,
                    resolvedIp: m.resolvedIp,
                    method: m.method,
                    statusCode: code,
                    txBytes: m.txBytes,
                    rxBytes: rxBytes,
                    blocked: false,
                    hardLocked: false
                )
            )
            cont?.resume(
                returning: AirGapHttpResponse(
                    statusCode: code,
                    headers: responseHeaders,
                    body: m.buffer,
                    resolvedIp: m.resolvedIp,
                    txBytes: m.txBytes,
                    rxBytes: rxBytes
                )
            )
        }

        if let d = dlCtx {
            let statusCode = (task.response as? HTTPURLResponse)?.statusCode
            if d.cancelledByHardLock || lockedNow {
                emitOutcome(
                    NetworkSocketOutcome(
                        purpose: "verified_model_download",
                        url: d.url,
                        method: "GET",
                        statusCode: statusCode,
                        txBytes: 0,
                        rxBytes: d.rxBytes,
                        blocked: true,
                        blockReason: "cancelled_by_hard_lock",
                        hardLocked: true
                    )
                )
                d.callbacks.onCompleteError(AirGapNetworkError.cancelledByHardLock, nil, true)
                return
            }
            if d.redirectAttempted || (statusCode.map { (300..<400).contains($0) } ?? false) {
                let code = statusCode ?? 302
                emitOutcome(
                    NetworkSocketOutcome(
                        purpose: "verified_model_download",
                        url: d.url,
                        method: "GET",
                        statusCode: code,
                        txBytes: 0,
                        rxBytes: d.rxBytes,
                        blocked: true,
                        blockReason: "redirect_blocked_\(code)",
                        hardLocked: false
                    )
                )
                d.callbacks.onCompleteError(AirGapNetworkError.redirectBlocked(statusCode: code), nil, false)
                return
            }
            if let error {
                let nsErr = error as NSError
                let resume = nsErr.userInfo[NSURLSessionDownloadTaskResumeData] as? Data
                emitOutcome(
                    NetworkSocketOutcome(
                        purpose: "verified_model_download",
                        url: d.url,
                        method: "GET",
                        statusCode: statusCode,
                        txBytes: 0,
                        rxBytes: d.rxBytes,
                        blocked: false,
                        blockReason: error.localizedDescription,
                        hardLocked: false
                    )
                )
                d.callbacks.onCompleteError(error, resume, false)
                return
            }
            if let statusCode, !(200..<300).contains(statusCode) {
                emitOutcome(
                    NetworkSocketOutcome(
                        purpose: "verified_model_download",
                        url: d.url,
                        method: "GET",
                        statusCode: statusCode,
                        txBytes: 0,
                        rxBytes: d.rxBytes,
                        blocked: true,
                        blockReason: "http_status_\(statusCode)",
                        hardLocked: false
                    )
                )
                d.callbacks.onCompleteError(
                    AirGapNetworkError.transportFailed("Model download failed with HTTP \(statusCode)."),
                    nil,
                    false
                )
                return
            }
            emitOutcome(
                NetworkSocketOutcome(
                    purpose: "verified_model_download",
                    url: d.url,
                    method: "GET",
                    statusCode: statusCode ?? 200,
                    txBytes: 0,
                    rxBytes: d.rxBytes,
                    blocked: false,
                    hardLocked: false
                )
            )
            if !d.deliveredFile {
                d.callbacks.onCompleteError(nil, nil, false)
            }
        }
    }
}

// MARK: - Controlled Background Native Executor (P1 #5)

/// Controlled background actor running native synthesis, action dispatch, model loading,
/// and urgent lifecycle / memory-pressure hooks off `@MainActor`.
public actor SubstrateBackgroundExecutor {
    public init() {}

    public func run<T: Sendable>(_ work: @Sendable () throws -> T) throws -> T {
        try work()
    }
}

// MARK: - Dynamic C99 Symbol Resolution (`dlsym(RTLD_DEFAULT, ...)`)

private enum DynamicMobileCAbi {
    typealias TokenCallbackV2Fn = @convention(c) (UnsafePointer<CChar>?, UnsafeMutableRawPointer?) -> Int32

    typealias VoiceCommandV2Fn = @convention(c) (
        OpaquePointer?,
        UnsafePointer<CChar>?,
        UnsafePointer<CChar>?,
        TokenCallbackV2Fn?,
        UnsafeMutableRawPointer?
    ) -> UnsafeMutablePointer<CChar>?

    typealias BuildOrEditMicroAppV2Fn = @convention(c) (
        OpaquePointer?,
        UnsafePointer<CChar>?,
        UnsafePointer<CChar>?,
        UnsafePointer<CChar>?,
        TokenCallbackV2Fn?,
        UnsafeMutableRawPointer?
    ) -> UnsafeMutablePointer<CChar>?

    typealias CancelOperationFn = @convention(c) (OpaquePointer?, UInt64) -> Int32

    typealias SignMeshPollHeadersFn = @convention(c) (
        OpaquePointer?,
        UnsafePointer<CChar>?
    ) -> UnsafeMutablePointer<CChar>?

    typealias RecordNetworkOutcomeFn = @convention(c) (
        OpaquePointer?,
        UnsafePointer<CChar>?
    ) -> UnsafeMutablePointer<CChar>?

    typealias BuildWidgetActionJsonFn = @convention(c) (
        UnsafePointer<CChar>?
    ) -> UnsafeMutablePointer<CChar>?

    private static let rtldDefault = UnsafeMutableRawPointer(bitPattern: -2)

    private static func resolve<T>(_ name: String, as _: T.Type) -> T? {
        guard let sym = Darwin.dlsym(rtldDefault, name) else { return nil }
        return unsafeBitCast(sym, to: T.self)
    }

    static let voiceCommandV2: VoiceCommandV2Fn? = resolve("sw_mobile_voice_command_v2", as: VoiceCommandV2Fn.self)
    static let buildOrEditMicroAppV2: BuildOrEditMicroAppV2Fn? = resolve("sw_mobile_build_or_edit_micro_app_v2", as: BuildOrEditMicroAppV2Fn.self)
    static let cancelOperation: CancelOperationFn? = resolve("sw_mobile_cancel_operation", as: CancelOperationFn.self)
    static let signMeshPollHeaders: SignMeshPollHeadersFn? = resolve("sw_mobile_sign_mesh_poll_headers", as: SignMeshPollHeadersFn.self)
    static let recordNetworkOutcome: RecordNetworkOutcomeFn? = resolve("sw_mobile_record_network_outcome", as: RecordNetworkOutcomeFn.self)
    static let buildWidgetActionJson: BuildWidgetActionJsonFn? = resolve("sw_mobile_build_widget_action_json", as: BuildWidgetActionJsonFn.self)
}

// MARK: - Rust FFI JSON Envelopes (`crates/selfware-mobile/src/ffi.rs`)

private struct FfiErrorEnvelope: Decodable {
    let ok: Bool?
    let error: String?
    let detail: String?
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

private struct FfiJepaEnvelope: Decodable {
    let ok: Bool?
    let report: JepaPredictionReport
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

// MARK: - C-ABI Streaming Callback Trampolines (v1 & v2 Cancellable)

private final class TokenCallbackBox: @unchecked Sendable {
    private let stateLock = NSLock()
    private let handler: (String) -> Bool
    private var _cancelled: Bool = false

    init(handler: @escaping (String) -> Bool) {
        self.handler = handler
    }

    var isCancelled: Bool {
        stateLock.lock()
        defer { stateLock.unlock() }
        return _cancelled
    }

    func markCancelled() {
        stateLock.lock()
        _cancelled = true
        stateLock.unlock()
    }

    /// Invokes `handler(token)` and returns `1` = continue, `0` = cancel, `< 0` = error.
    func invoke(_ token: String) -> Int32 {
        if isCancelled { return 0 }
        let shouldContinue = handler(token)
        if !shouldContinue {
            markCancelled()
            return 0
        }
        return isCancelled ? 0 : 1
    }
}

/// Matches `typedef void (*SwMobileTokenCallback)(const char *token_utf8, void *user_data);`
private func selfwareOnTokenTrampoline(
    tokenUtf8: UnsafePointer<CChar>?,
    userData: UnsafeMutableRawPointer?
) {
    guard let userData, let tokenUtf8 else { return }
    let box = Unmanaged<TokenCallbackBox>.fromOpaque(userData).takeUnretainedValue()
    _ = box.invoke(String(cString: tokenUtf8))
}

/// Matches `typedef int32_t (*SwMobileTokenCallbackV2)(const char *token_utf8, void *user_data);`
/// Returns `1` = continue, `0` = cancel, `< 0` = error.
private func selfwareOnTokenTrampolineV2(
    tokenUtf8: UnsafePointer<CChar>?,
    userData: UnsafeMutableRawPointer?
) -> Int32 {
    guard let userData else { return -1 }
    guard let tokenUtf8 else { return 1 }
    let box = Unmanaged<TokenCallbackBox>.fromOpaque(userData).takeUnretainedValue()
    return box.invoke(String(cString: tokenUtf8))
}

// MARK: - Substrate Client Protocol & Safe C-ABI Wrapper

public protocol SelfwareSubstrateManaging: AnyObject, Sendable {
    var vaultKeyBackedByKeychain: Bool { get }
    var vaultKeyProvenance: KeyOriginProvenance { get }
    var measuredKeychainAccessibleClass: String? { get }
    var measuredBackupExcluded: Bool? { get }
    var measuredFallbackFileModeOctal: Int? { get }
    func probeDevice() throws -> DeviceProbeReport
    func loadModels(modelsDir: URL) throws -> LoadedModelsReport
    func voiceCommand(
        transcript: String,
        activeAppId: String?,
        onToken: ((String) -> Void)?
    ) throws -> VoiceCommandResult
    func voiceCommandCancellable(
        transcript: String,
        activeAppId: String?,
        onToken: @escaping (String) -> Bool
    ) throws -> VoiceCommandResult
    func dispatchAction(
        appId: String,
        actionId: String,
        inputs: [String: Any],
        searchQuery: String?,
        activeTab: String?
    ) throws -> ActionDispatchResult
    func dispatchFencedWidgetAction(
        appId: String,
        expectedVersion: Int,
        opGeneration: UInt64,
        actionId: String,
        inputs: [String: JsonValue],
        searchQuery: String?,
        activeTab: String?
    ) throws -> ActionDispatchResult
    func routeVoiceIntent(transcript: String) throws -> VoiceIntentResult
    func buildOrEditMicroApp(
        appId: String,
        voiceInstruction: String,
        onToken: @escaping (String) -> Bool
    ) throws -> MicroAppBundle
    func cancelOperation(_ operationId: UInt64) -> Int32
    func listMicroApps() throws -> [MicroAppBundle]
    func getMicroApp(appId: String) throws -> MicroAppBundle
    func rollbackMicroApp(appId: String) throws -> MicroAppBundle
    func privacyLedger() throws -> PrivacyLedger
    func jepaSuggestNextSteps(
        transcript: String,
        activeAppId: String?,
        topK: UInt32
    ) throws -> JepaPredictionReport
    func airlockSanitizeOutboundShare(_ request: AirlockShareRequest) throws -> AirlockShareReport
    func seekerTxPreflight(requestJson: String) throws -> SeekerTxPreflightReport
    func meshParsePairingUri(_ uri: String, unixMs: UInt64) throws -> MeshParsedPairingUri
    func pairLanNode(
        pairingUri: String,
        deviceId: String,
        deviceName: String,
        platform: String,
        timestampMs: UInt64,
        hardwareEnrollment: BiometricHardwareEnrollment?
    ) throws -> MeshPairHandshakeBundle
    func signMeshPollHeaders(
        endpoint: String,
        deviceId: String,
        timestampMs: UInt64
    ) throws -> MeshSignedPollHeaders
    func decideRemoteApproval(
        approvalId: String,
        payloadSha256: String,
        decision: String,
        biometricModality: String,
        deviceId: String,
        endpoint: String?,
        timestampMs: UInt64,
        biometricChallengeNonce: String?,
        hardwareAssertion: BiometricHardwareAssertion?
    ) throws -> MeshApprovalDecisionBundle
    @discardableResult
    func recordNetworkOutcome(_ outcome: NetworkSocketOutcome) throws -> PrivacyLedger?
    func onLifecycleEvent(_ event: MobileLifecycleEvent, thermalLevel: MobileThermalLevel)
}

public extension SelfwareSubstrateManaging {
    var vaultKeyProvenance: KeyOriginProvenance {
        vaultKeyBackedByKeychain ? .keychainSoftware : .keychainSoftware
    }
    var measuredKeychainAccessibleClass: String? { nil }
    var measuredBackupExcluded: Bool? { nil }
    var measuredFallbackFileModeOctal: Int? { nil }

    func voiceCommandCancellable(
        transcript: String,
        activeAppId: String?,
        onToken: @escaping (String) -> Bool
    ) throws -> VoiceCommandResult {
        var cancelled = false
        let res = try voiceCommand(transcript: transcript, activeAppId: activeAppId) { tok in
            if !cancelled && !onToken(tok) {
                cancelled = true
                _ = self.cancelOperation(0)
            }
        }
        if cancelled {
            throw SelfwareCoreError.operationCancelled
        }
        return res
    }

    func dispatchFencedWidgetAction(
        appId: String,
        expectedVersion: Int,
        opGeneration: UInt64,
        actionId: String,
        inputs: [String: JsonValue],
        searchQuery: String? = nil,
        activeTab: String? = nil
    ) throws -> ActionDispatchResult {
        _ = try SelfwareSubstrateClient.buildWidgetActionJson(
            appId: appId,
            expectedVersion: expectedVersion,
            opGeneration: opGeneration,
            actionId: actionId,
            inputs: inputs,
            searchQuery: searchQuery,
            activeTab: activeTab
        )
        return try dispatchAction(
            appId: appId,
            actionId: actionId,
            inputs: inputs.mapValues { $0.toFoundationObject() },
            searchQuery: searchQuery,
            activeTab: activeTab
        )
    }

    func cancelOperation(_ operationId: UInt64 = 0) -> Int32 {
        0
    }

    func airlockSanitizeOutboundShare(_ request: AirlockShareRequest) throws -> AirlockShareReport {
        try SelfwareSubstrateClient.sanitizeOutboundShare(request)
    }

    func seekerTxPreflight(requestJson: String) throws -> SeekerTxPreflightReport {
        try SelfwareSubstrateClient.seekerPreflight(requestJson: requestJson)
    }

    func meshParsePairingUri(_ uri: String, unixMs: UInt64 = 0) throws -> MeshParsedPairingUri {
        try SelfwareSubstrateClient.parseMeshPairingUri(uri, unixMs: unixMs)
    }

    func pairLanNode(
        pairingUri: String,
        deviceId: String,
        deviceName: String = "Selfware iOS",
        platform: String = "ios",
        timestampMs: UInt64 = 0
    ) throws -> MeshPairHandshakeBundle {
        try pairLanNode(
            pairingUri: pairingUri,
            deviceId: deviceId,
            deviceName: deviceName,
            platform: platform,
            timestampMs: timestampMs,
            hardwareEnrollment: nil
        )
    }

    func pairLanNode(
        pairingUri: String,
        deviceId: String,
        deviceName: String,
        platform: String,
        timestampMs: UInt64,
        hardwareEnrollment: BiometricHardwareEnrollment?
    ) throws -> MeshPairHandshakeBundle {
        throw SelfwareCoreError.handleDestroyed
    }

    func signMeshPollHeaders(
        endpoint: String,
        deviceId: String,
        timestampMs: UInt64 = 0
    ) throws -> MeshSignedPollHeaders {
        throw SelfwareCoreError.handleDestroyed
    }

    func decideRemoteApproval(
        approvalId: String,
        payloadSha256: String,
        decision: String,
        biometricModality: String,
        deviceId: String,
        endpoint: String? = nil,
        timestampMs: UInt64 = 0
    ) throws -> MeshApprovalDecisionBundle {
        try decideRemoteApproval(
            approvalId: approvalId,
            payloadSha256: payloadSha256,
            decision: decision,
            biometricModality: biometricModality,
            deviceId: deviceId,
            endpoint: endpoint,
            timestampMs: timestampMs,
            biometricChallengeNonce: nil,
            hardwareAssertion: nil
        )
    }

    func decideRemoteApproval(
        approvalId: String,
        payloadSha256: String,
        decision: String,
        biometricModality: String,
        deviceId: String,
        endpoint: String?,
        timestampMs: UInt64,
        biometricChallengeNonce: String?,
        hardwareAssertion: BiometricHardwareAssertion?
    ) throws -> MeshApprovalDecisionBundle {
        throw SelfwareCoreError.handleDestroyed
    }

    @discardableResult
    func recordNetworkOutcome(_ outcome: NetworkSocketOutcome) throws -> PrivacyLedger? {
        nil
    }
}

/// Safe Swift wrapper around the Rust `selfware-mobile` C-ABI (`SwMobileHandle*`).
/// Uses non-blocking reader refcounting (`NSCondition`) so lock-free `cancelOperation` and
/// urgent `.background` / `memoryWarning` notifications never stall behind active synthesis.
public final class SelfwareSubstrateClient: SelfwareSubstrateManaging, @unchecked Sendable {
    private let handleCondition = NSCondition()
    private var handle: OpaquePointer?
    private var activeCalls: Int = 0
    private var isDestroying: Bool = false

    private let activeCallbacksLock = NSLock()
    private var activeCallbacks: [UInt64: TokenCallbackBox] = [:]
    private var nextCallbackToken: UInt64 = 1

    public let modelsDirectory: URL
    public let vaultDirectory: URL
    public let privacyMode: PrivacyMode
    public let maxContext: UInt32
    public let kvPrecision: KvPrecision
    public let vaultKeyBackedByKeychain: Bool
    public let vaultKeyProvenance: KeyOriginProvenance
    public let measuredKeychainAccessibleClass: String?
    public let measuredBackupExcluded: Bool?
    public let measuredFallbackFileModeOctal: Int?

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
        let keyLoad = try keychain.loadOrCreateKey32WithDevelopmentFallbackWithProvenance(fallbackFileURL: fallbackKeyURL)
        var vaultKey = keyLoad.key
        self.vaultKeyBackedByKeychain = keyLoad.provenance.fromKeychain
        self.vaultKeyProvenance = keyLoad.provenance.keyOrigin
        self.measuredKeychainAccessibleClass = keyLoad.provenance.measuredKeychainAccessibleClass
        self.measuredBackupExcluded = keyLoad.provenance.measuredBackupExcluded
        self.measuredFallbackFileModeOctal = keyLoad.provenance.measuredFallbackFileModeOctal
        #else
        let keyLoad = try keychain.loadOrCreateKey32WithProvenance(lockDirectory: vaultDirectory)
        var vaultKey = keyLoad.key
        self.vaultKeyBackedByKeychain = keyLoad.provenance.fromKeychain
        self.vaultKeyProvenance = keyLoad.provenance.keyOrigin
        self.measuredKeychainAccessibleClass = keyLoad.provenance.measuredKeychainAccessibleClass
        self.measuredBackupExcluded = keyLoad.provenance.measuredBackupExcluded
        self.measuredFallbackFileModeOctal = keyLoad.provenance.measuredFallbackFileModeOctal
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
        cancelAllActiveTokenCallbacks()
        handleCondition.lock()
        if isDestroying || handle == nil {
            handleCondition.unlock()
            return
        }
        isDestroying = true
        let active = handle
        if let active, let cancelFn = DynamicMobileCAbi.cancelOperation {
            _ = cancelFn(active, 0)
        }
        while activeCalls > 0 {
            handleCondition.wait()
        }
        handle = nil
        handleCondition.unlock()
        if let active {
            sw_mobile_destroy(active)
        }
    }

    private func registerTokenCallbackBox(_ box: TokenCallbackBox) -> UInt64 {
        activeCallbacksLock.lock()
        defer { activeCallbacksLock.unlock() }
        let id = nextCallbackToken
        nextCallbackToken += 1
        activeCallbacks[id] = box
        return id
    }

    private func unregisterTokenCallbackBox(_ id: UInt64) {
        activeCallbacksLock.lock()
        activeCallbacks.removeValue(forKey: id)
        activeCallbacksLock.unlock()
    }

    private func cancelAllActiveTokenCallbacks(matching operationId: UInt64 = 0) {
        activeCallbacksLock.lock()
        let boxes: [TokenCallbackBox]
        if operationId == 0 {
            boxes = Array(activeCallbacks.values)
        } else if let specific = activeCallbacks[operationId] {
            boxes = [specific]
        } else {
            boxes = Array(activeCallbacks.values)
        }
        activeCallbacksLock.unlock()
        for box in boxes {
            box.markCancelled()
        }
    }

    /// Lock-free cancellation of in-flight native generation (`operationId == 0` cancels all operations).
    @discardableResult
    public func cancelOperation(_ operationId: UInt64 = 0) -> Int32 {
        cancelAllActiveTokenCallbacks(matching: operationId)
        guard let active = acquireHandle() else {
            return -1
        }
        defer { releaseHandle() }
        if let cancelFn = DynamicMobileCAbi.cancelOperation {
            return cancelFn(active, operationId)
        }
        return 0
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

    /// Executes the full on-device Voice Morph loop (`sw_mobile_voice_command_v2` preferred via `dlsym`).
    public func voiceCommand(
        transcript: String,
        activeAppId: String? = nil,
        onToken: ((String) -> Void)? = nil
    ) throws -> VoiceCommandResult {
        if let onToken {
            return try voiceCommandCancellable(
                transcript: transcript,
                activeAppId: activeAppId
            ) { token in
                onToken(token)
                return true
            }
        }
        let opName = DynamicMobileCAbi.voiceCommandV2 != nil ? "sw_mobile_voice_command_v2" : "sw_mobile_voice_command"
        let json = try invokeStringOperation(opName) { h in
            transcript.withCString { transcriptPtr in
                let callWithAppPtr: (UnsafePointer<CChar>?) -> UnsafeMutablePointer<CChar>? = { appIdPtr in
                    if let v2 = DynamicMobileCAbi.voiceCommandV2 {
                        return v2(h, transcriptPtr, appIdPtr, nil, nil)
                    }
                    return sw_mobile_voice_command(h, transcriptPtr, appIdPtr, nil, nil)
                }
                if let activeAppId, !activeAppId.isEmpty {
                    return activeAppId.withCString(callWithAppPtr)
                } else {
                    return callWithAppPtr(nil)
                }
            }
        }
        let result = try decode(VoiceCommandResult.self, from: json, operation: opName)
        if !result.ok, let err = result.error, !err.isEmpty {
            throw SelfwareCoreError.backendError(err)
        }
        return result
    }

    /// Executes a cancellable on-device Voice Morph loop (`SwMobileTokenCallbackV2`: `1` continue, `0` cancel).
    public func voiceCommandCancellable(
        transcript: String,
        activeAppId: String? = nil,
        onToken: @escaping (String) -> Bool
    ) throws -> VoiceCommandResult {
        let box = TokenCallbackBox(handler: onToken)
        let cbId = registerTokenCallbackBox(box)
        defer { unregisterTokenCallbackBox(cbId) }

        let opName = DynamicMobileCAbi.voiceCommandV2 != nil ? "sw_mobile_voice_command_v2" : "sw_mobile_voice_command"
        let json = try withExtendedLifetime(box) {
            let userData = Unmanaged.passUnretained(box).toOpaque()
            return try invokeStringOperation(opName) { h in
                transcript.withCString { transcriptPtr in
                    let callWithAppPtr: (UnsafePointer<CChar>?) -> UnsafeMutablePointer<CChar>? = { appIdPtr in
                        if let v2 = DynamicMobileCAbi.voiceCommandV2 {
                            return v2(h, transcriptPtr, appIdPtr, selfwareOnTokenTrampolineV2, userData)
                        }
                        return sw_mobile_voice_command(
                            h,
                            transcriptPtr,
                            appIdPtr,
                            selfwareOnTokenTrampoline,
                            userData
                        )
                    }
                    if let activeAppId, !activeAppId.isEmpty {
                        return activeAppId.withCString(callWithAppPtr)
                    } else {
                        return callWithAppPtr(nil)
                    }
                }
            }
        }

        if box.isCancelled {
            throw SelfwareCoreError.operationCancelled
        }
        let result = try decode(VoiceCommandResult.self, from: json, operation: opName)
        if !result.ok, let err = result.error, !err.isEmpty {
            if err.lowercased().contains("cancel") {
                throw SelfwareCoreError.operationCancelled
            }
            throw SelfwareCoreError.backendError(err)
        }
        return result
    }

    /// Deterministically builds and validates canonical `ActionDispatchRequest` JSON via `sw_mobile_build_widget_action_json`
    /// (with an exact 1:1 deterministic Swift fallback when unlinked in pure-Swift tests).
    public static func buildWidgetActionJson(
        appId: String,
        expectedVersion: Int = 1,
        opGeneration: UInt64 = 1,
        actionId: String,
        inputs: [String: JsonValue],
        searchQuery: String? = nil,
        activeTab: String? = nil
    ) throws -> String {
        let trimmedApp = appId.trimmingCharacters(in: .whitespacesAndNewlines)
        let trimmedAction = actionId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedApp.isEmpty, trimmedApp.count <= 64, !trimmedApp.contains(".."), !trimmedApp.contains("/") else {
            throw SelfwareCoreError.decodingFailed(
                operation: "sw_mobile_build_widget_action_json",
                detail: "Invalid app_id '\(appId)'"
            )
        }
        guard !trimmedAction.isEmpty, trimmedAction.count <= 128 else {
            throw SelfwareCoreError.decodingFailed(
                operation: "sw_mobile_build_widget_action_json",
                detail: "Invalid empty action_id"
            )
        }
        guard expectedVersion >= 1 else {
            throw SelfwareCoreError.decodingFailed(
                operation: "sw_mobile_build_widget_action_json",
                detail: "expected_version must be >= 1"
            )
        }
        try screenJsonInputsForSsrf(inputs)

        var reqMap: [String: Any] = [
            "app_id": trimmedApp,
            "expected_version": expectedVersion,
            "op_generation": opGeneration,
            "action_id": trimmedAction,
            "inputs": inputs.mapValues { $0.toFoundationObject() },
        ]
        if let searchQuery {
            reqMap["search_query"] = searchQuery
        }
        if let activeTab {
            reqMap["active_tab"] = activeTab
        }

        let reqData = try JSONSerialization.data(withJSONObject: reqMap, options: [.sortedKeys])
        guard let reqJson = String(data: reqData, encoding: .utf8) else {
            throw SelfwareCoreError.decodingFailed(
                operation: "sw_mobile_build_widget_action_json",
                detail: "UTF-8 action request encoding failed"
            )
        }

        if let nativeFn = DynamicMobileCAbi.buildWidgetActionJson {
            let raw = try invokeStatelessStringOperation("sw_mobile_build_widget_action_json") {
                reqJson.withCString { ptr in nativeFn(ptr) }
            }
            if let data = raw.data(using: .utf8),
               let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
            {
                if obj["ok"] as? Bool == false {
                    let errMsg = (obj["error"] as? String) ?? "sw_mobile_build_widget_action_json rejected input"
                    throw SelfwareCoreError.backendError(errMsg)
                }
                if let payloadJson = (obj["action_payload_json"] as? String) ?? (obj["payload_json"] as? String) {
                    return payloadJson
                }
                if let nestedObj = (obj["payload"] as? [String: Any]) ?? (obj["request"] as? [String: Any]) {
                    let nestedData = try JSONSerialization.data(withJSONObject: nestedObj, options: [.sortedKeys])
                    if let str = String(data: nestedData, encoding: .utf8) {
                        return str
                    }
                }
                if obj["action_id"] != nil {
                    return raw
                }
            }
            return raw
        }

        return reqJson
    }

    private static func screenJsonInputsForSsrf(_ inputs: [String: JsonValue]) throws {
        func checkString(_ text: String) throws {
            let lower = text.lowercased()
            if lower.contains("169.254.169.254")
                || lower.contains("100.100.100.200")
                || lower.contains("fd00:ec2::254")
                || lower.contains("-----begin private key-----")
                || lower.contains("-----begin rsa private key-----")
            {
                throw SelfwareCoreError.backendError("Blocked SSRF metadata or raw private key in widget action inputs.")
            }
        }
        func walk(_ val: JsonValue) throws {
            switch val {
            case .string(let s):
                try checkString(s)
            case .array(let arr):
                for item in arr { try walk(item) }
            case .object(let map):
                for (k, v) in map {
                    try checkString(k)
                    try walk(v)
                }
            default:
                break
            }
        }
        for (k, v) in inputs {
            try checkString(k)
            try walk(v)
        }
    }

    /// Dispatches a fenced interactive widget action (`(opGeneration, appId, expectedVersion)`) via
    /// `sw_mobile_build_widget_action_json` + `sw_mobile_dispatch_action`.
    public func dispatchFencedWidgetAction(
        appId: String,
        expectedVersion: Int,
        opGeneration: UInt64,
        actionId: String,
        inputs: [String: JsonValue],
        searchQuery: String? = nil,
        activeTab: String? = nil
    ) throws -> ActionDispatchResult {
        let payloadJson = try Self.buildWidgetActionJson(
            appId: appId,
            expectedVersion: expectedVersion,
            opGeneration: opGeneration,
            actionId: actionId,
            inputs: inputs,
            searchQuery: searchQuery,
            activeTab: activeTab
        )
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

    /// Dispatches a native interactive widget action (`sw_mobile_dispatch_action`) against the
    /// encrypted micro-app store and returns the refreshed `RenderedAppState`.
    public func dispatchAction(
        appId: String,
        actionId: String,
        inputs: [String: Any] = [:],
        searchQuery: String? = nil,
        activeTab: String? = nil
    ) throws -> ActionDispatchResult {
        let sendableInputs = inputs.mapValues { JsonValue.fromAny($0) }
        return try dispatchFencedWidgetAction(
            appId: appId,
            expectedVersion: 1,
            opGeneration: 1,
            actionId: actionId,
            inputs: sendableInputs,
            searchQuery: searchQuery,
            activeTab: activeTab
        )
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
        try buildOrEditMicroApp(
            appId: appId,
            voiceInstruction: voiceInstruction,
            neuralBundleJson: nil,
            onToken: onToken
        )
    }

    public func buildOrEditMicroApp(
        appId: String,
        voiceInstruction: String,
        neuralBundleJson: String?,
        onToken: @escaping (String) -> Bool
    ) throws -> MicroAppBundle {
        let box = TokenCallbackBox(handler: onToken)
        let cbId = registerTokenCallbackBox(box)
        defer { unregisterTokenCallbackBox(cbId) }

        let opName = DynamicMobileCAbi.buildOrEditMicroAppV2 != nil
            ? "sw_mobile_build_or_edit_micro_app_v2"
            : "sw_mobile_build_or_edit_micro_app"
        let json = try withExtendedLifetime(box) {
            let userData = Unmanaged.passUnretained(box).toOpaque()
            return try invokeStringOperation(opName) { h in
                voiceInstruction.withCString { promptPtr in
                    let callWithBundle: (UnsafePointer<CChar>?) -> UnsafeMutablePointer<CChar>? = { appIdPtr in
                        if let neuralBundleJson, !neuralBundleJson.isEmpty {
                            return neuralBundleJson.withCString { bundlePtr in
                                if let v2 = DynamicMobileCAbi.buildOrEditMicroAppV2 {
                                    return v2(h, promptPtr, appIdPtr, bundlePtr, selfwareOnTokenTrampolineV2, userData)
                                }
                                return sw_mobile_build_or_edit_micro_app(
                                    h,
                                    promptPtr,
                                    appIdPtr,
                                    bundlePtr,
                                    selfwareOnTokenTrampoline,
                                    userData
                                )
                            }
                        } else {
                            if let v2 = DynamicMobileCAbi.buildOrEditMicroAppV2 {
                                return v2(h, promptPtr, appIdPtr, nil, selfwareOnTokenTrampolineV2, userData)
                            }
                            return sw_mobile_build_or_edit_micro_app(
                                h,
                                promptPtr,
                                appIdPtr,
                                nil,
                                selfwareOnTokenTrampoline,
                                userData
                            )
                        }
                    }
                    if appId.isEmpty {
                        return callWithBundle(nil)
                    } else {
                        return appId.withCString { appIdPtr in
                            callWithBundle(appIdPtr)
                        }
                    }
                }
            }
        }
        if box.isCancelled {
            throw SelfwareCoreError.operationCancelled
        }
        try checkFfiError(json)
        if let env = try? decode(FfiBundleEnvelope.self, from: json, operation: opName) {
            return env.bundle.withSnapshotVersions(env.snapshot_versions ?? [], renderedState: env.rendered_state)
        }
        return try decode(MicroAppBundle.self, from: json, operation: opName)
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

    public func jepaSuggestNextSteps(
        transcript: String,
        activeAppId: String? = nil,
        topK: UInt32 = 4
    ) throws -> JepaPredictionReport {
        let json = try invokeStringOperation("sw_mobile_jepa_suggest_next_steps") { h in
            transcript.withCString { transcriptPtr in
                if let activeAppId, !activeAppId.isEmpty {
                    return activeAppId.withCString { appIdPtr in
                        sw_mobile_jepa_suggest_next_steps(h, transcriptPtr, appIdPtr, topK)
                    }
                } else {
                    return sw_mobile_jepa_suggest_next_steps(h, transcriptPtr, nil, topK)
                }
            }
        }
        try checkFfiError(json)
        if let env = try? decode(FfiJepaEnvelope.self, from: json, operation: "sw_mobile_jepa_suggest_next_steps") {
            return env.report
        }
        return try decode(JepaPredictionReport.self, from: json, operation: "sw_mobile_jepa_suggest_next_steps")
    }

    public static func sanitizeOutboundShare(_ request: AirlockShareRequest) throws -> AirlockShareReport {
        let reqData = try JSONEncoder().encode(request)
        guard let reqJson = String(data: reqData, encoding: .utf8) else {
            throw SelfwareCoreError.decodingFailed(
                operation: "sw_mobile_airlock_sanitize_outbound_share",
                detail: "UTF-8 request encoding failed"
            )
        }
        let json = try invokeStatelessStringOperation("sw_mobile_airlock_sanitize_outbound_share") {
            reqJson.withCString { ptr in
                sw_mobile_airlock_sanitize_outbound_share(ptr)
            }
        }
        return try decodeStateless(AirlockShareReport.self, from: json, operation: "sw_mobile_airlock_sanitize_outbound_share")
    }

    public static func seekerPreflight(requestJson: String) throws -> SeekerTxPreflightReport {
        let json = try invokeStatelessStringOperation("sw_mobile_seeker_tx_preflight") {
            requestJson.withCString { ptr in
                sw_mobile_seeker_tx_preflight(ptr)
            }
        }
        return try decodeStateless(SeekerTxPreflightReport.self, from: json, operation: "sw_mobile_seeker_tx_preflight")
    }

    public static func parseMeshPairingUri(_ uri: String, unixMs: UInt64 = 0) throws -> MeshParsedPairingUri {
        let json = try invokeStatelessStringOperation("sw_mobile_mesh_parse_pairing_uri") {
            uri.withCString { ptr in
                sw_mobile_mesh_parse_pairing_uri(ptr, unixMs)
            }
        }
        return try decodeStateless(MeshParsedPairingUri.self, from: json, operation: "sw_mobile_mesh_parse_pairing_uri")
    }

    public func airlockSanitizeOutboundShare(_ request: AirlockShareRequest) throws -> AirlockShareReport {
        try Self.sanitizeOutboundShare(request)
    }

    public func seekerTxPreflight(requestJson: String) throws -> SeekerTxPreflightReport {
        try Self.seekerPreflight(requestJson: requestJson)
    }

    public func meshParsePairingUri(_ uri: String, unixMs: UInt64 = 0) throws -> MeshParsedPairingUri {
        try Self.parseMeshPairingUri(uri, unixMs: unixMs)
    }

    public func pairLanNode(
        pairingUri: String,
        deviceId: String,
        deviceName: String = "Selfware iOS",
        platform: String = "ios",
        timestampMs: UInt64 = 0,
        hardwareEnrollment: BiometricHardwareEnrollment? = nil
    ) throws -> MeshPairHandshakeBundle {
        if let hardwareEnrollment, !hardwareEnrollment.provenance.isAllowedForRemoteApprovalRelease {
            throw SelfwareCoreError.untrustedKeyProvenance(hardwareEnrollment.provenance.rawValue)
        }
        var payloadObj: [String: Any] = [
            "pairing_uri": pairingUri,
            "device_id": deviceId,
            "device_name": deviceName,
            "platform": platform,
        ]
        if timestampMs > 0 {
            payloadObj["timestamp_ms"] = timestampMs
        }
        if let hw = hardwareEnrollment {
            payloadObj["biometric_key_algorithm"] = hw.algorithm
            payloadObj["biometric_p256_pubkey_hex"] = hw.p256PublicKeyX963Hex
            payloadObj["p256_public_key_hex"] = hw.p256PublicKeyX963Hex
            payloadObj["biometric_p256_spki_hex"] = hw.p256PublicKeyDerHex
            payloadObj["hardware_attestation_format"] = hw.attestationFormat
            payloadObj["hardware_attestation_proof_hex"] = hw.attestationProofDerHex
            payloadObj["biometric_attestation_proof_hex"] = hw.attestationProofDerHex
            payloadObj["hardware_attestation_challenge"] = hw.attestationChallengeTranscript
            payloadObj["biometric_modality"] = hw.biometricModality
            payloadObj["key_provenance"] = hw.provenance.rawValue
            payloadObj["hardware_backed"] = hw.provenance.isAllowedForRemoteApprovalRelease
        }
        let payloadData = try JSONSerialization.data(withJSONObject: payloadObj, options: [])
        guard let payloadJson = String(data: payloadData, encoding: .utf8) else {
            throw SelfwareCoreError.decodingFailed(
                operation: "sw_mobile_pair_lan_node",
                detail: "UTF-8 request encoding failed"
            )
        }
        let json = try invokeStringOperation("sw_mobile_pair_lan_node") { h in
            payloadJson.withCString { ptr in
                sw_mobile_pair_lan_node(h, ptr)
            }
        }
        try checkFfiError(json)
        return try decode(MeshPairHandshakeBundle.self, from: json, operation: "sw_mobile_pair_lan_node")
    }

    public func signMeshPollHeaders(
        endpoint: String,
        deviceId: String,
        timestampMs: UInt64 = 0
    ) throws -> MeshSignedPollHeaders {
        guard let signFn = DynamicMobileCAbi.signMeshPollHeaders else {
            throw SelfwareCoreError.nullResponse(operation: "sw_mobile_sign_mesh_poll_headers")
        }
        let ts = timestampMs > 0 ? timestampMs : UInt64(Date().timeIntervalSince1970 * 1000)
        let reqObj: [String: Any] = [
            "endpoint": endpoint,
            "device_id": deviceId,
            "timestamp_ms": ts,
        ]
        let reqData = try JSONSerialization.data(withJSONObject: reqObj, options: [])
        guard let reqJson = String(data: reqData, encoding: .utf8) else {
            throw SelfwareCoreError.decodingFailed(
                operation: "sw_mobile_sign_mesh_poll_headers",
                detail: "UTF-8 request encoding failed"
            )
        }
        let json = try invokeStringOperation("sw_mobile_sign_mesh_poll_headers") { h in
            reqJson.withCString { ptr in
                signFn(h, ptr)
            }
        }
        try checkFfiError(json)
        return try decode(MeshSignedPollHeaders.self, from: json, operation: "sw_mobile_sign_mesh_poll_headers")
    }

    public func decideRemoteApproval(
        approvalId: String,
        payloadSha256: String,
        decision: String,
        biometricModality: String,
        deviceId: String,
        endpoint: String? = nil,
        timestampMs: UInt64 = 0,
        biometricChallengeNonce: String? = nil,
        hardwareAssertion: BiometricHardwareAssertion? = nil
    ) throws -> MeshApprovalDecisionBundle {
        let canonicalDecision = decision.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if canonicalDecision == "once",
           let hw = hardwareAssertion,
           !hw.provenance.isAllowedForRemoteApprovalRelease
        {
            throw SelfwareCoreError.untrustedKeyProvenance(hw.provenance.rawValue)
        }

        var payloadObj: [String: Any] = [
            "approval_id": approvalId,
            "payload_sha256": payloadSha256,
            "decision": decision,
            "biometric_modality": hardwareAssertion?.biometricModality ?? biometricModality,
            "device_id": deviceId,
        ]
        if let endpoint, !endpoint.isEmpty {
            payloadObj["endpoint"] = endpoint
        }
        if timestampMs > 0 {
            payloadObj["timestamp_ms"] = timestampMs
        }
        if let nonce = biometricChallengeNonce, !nonce.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            payloadObj["biometric_challenge_nonce"] = nonce.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        }
        if let hw = hardwareAssertion {
            payloadObj["biometric_key_algorithm"] = hw.algorithm
            payloadObj["biometric_p256_pubkey_hex"] = hw.p256PublicKeyX963Hex
            payloadObj["p256_public_key_hex"] = hw.p256PublicKeyX963Hex
            payloadObj["biometric_p256_spki_hex"] = hw.p256PublicKeyDerHex
            payloadObj["biometric_p256_sig_der_hex"] = hw.signatureDerHex
            payloadObj["biometric_p256_sig_raw_hex"] = hw.signatureRawHex
            payloadObj["biometric_assertion_p256_sig_hex"] = hw.signatureDerHex
            payloadObj["key_provenance"] = hw.provenance.rawValue
            payloadObj["hardware_backed"] = hw.provenance.isAllowedForRemoteApprovalRelease
            if let edPk = hw.ed25519BiometricPubkeyHex {
                payloadObj["biometric_pubkey_hex"] = edPk
            }
            if let edSig = hw.ed25519AssertionSigHex {
                payloadObj["biometric_assertion_sig_hex"] = edSig
            }
        }
        let payloadData = try JSONSerialization.data(withJSONObject: payloadObj, options: [])
        guard let payloadJson = String(data: payloadData, encoding: .utf8) else {
            throw SelfwareCoreError.decodingFailed(
                operation: "sw_mobile_decide_remote_approval",
                detail: "UTF-8 request encoding failed"
            )
        }
        let json = try invokeStringOperation("sw_mobile_decide_remote_approval") { h in
            payloadJson.withCString { ptr in
                sw_mobile_decide_remote_approval(h, ptr)
            }
        }
        try checkFfiError(json)
        return try decode(MeshApprovalDecisionBundle.self, from: json, operation: "sw_mobile_decide_remote_approval")
    }

    @discardableResult
    public func recordNetworkOutcome(_ outcome: NetworkSocketOutcome) throws -> PrivacyLedger? {
        guard let recordFn = DynamicMobileCAbi.recordNetworkOutcome else {
            return nil
        }
        var payloadObj: [String: Any] = [
            "purpose": outcome.purpose,
            "endpoint": outcome.url,
            "url": outcome.url,
            "method": outcome.method,
            "tx_bytes": outcome.txBytes,
            "rx_bytes": outcome.rxBytes,
            "lan_bytes_sent": outcome.txBytes,
            "lan_bytes_received": outcome.rxBytes,
            "blocked": outcome.blocked,
            "egress_blocked": outcome.blocked,
            "hard_locked": outcome.hardLocked,
        ]
        if let resolvedIp = outcome.resolvedIp {
            payloadObj["resolved_ip"] = resolvedIp
        }
        if let statusCode = outcome.statusCode {
            payloadObj["status_code"] = statusCode
        }
        if let blockReason = outcome.blockReason {
            payloadObj["block_reason"] = blockReason
        }
        if let deviceId = outcome.deviceId {
            payloadObj["device_id"] = deviceId
        }
        if let devicePublicKeyHex = outcome.devicePublicKeyHex {
            payloadObj["device_public_key_hex"] = devicePublicKeyHex
        }
        if let timestampMs = outcome.timestampMs {
            payloadObj["timestamp_ms"] = timestampMs
        }
        if let desktopPublicKeyHex = outcome.desktopPublicKeyHex {
            payloadObj["desktop_public_key_hex"] = desktopPublicKeyHex
        }
        if let desktopFingerprintHex = outcome.desktopFingerprintHex {
            payloadObj["desktop_fingerprint_hex"] = desktopFingerprintHex
        }
        if let desktopSignatureHex = outcome.desktopSignatureHex {
            payloadObj["desktop_signature_hex"] = desktopSignatureHex
        }

        let payloadData = try JSONSerialization.data(withJSONObject: payloadObj, options: [])
        guard let payloadJson = String(data: payloadData, encoding: .utf8) else {
            throw SelfwareCoreError.decodingFailed(
                operation: "sw_mobile_record_network_outcome",
                detail: "UTF-8 request encoding failed"
            )
        }
        let json = try invokeStringOperation("sw_mobile_record_network_outcome") { h in
            payloadJson.withCString { ptr in
                recordFn(h, ptr)
            }
        }
        try checkFfiError(json)
        if let env = try? decode(FfiLedgerEnvelope.self, from: json, operation: "sw_mobile_record_network_outcome") {
            return env.ledger
        }
        return try? decode(PrivacyLedger.self, from: json, operation: "sw_mobile_record_network_outcome")
    }

    public func onLifecycleEvent(_ event: MobileLifecycleEvent, thermalLevel: MobileThermalLevel) {
        if event == .background || event == .memoryWarning {
            cancelAllActiveTokenCallbacks()
        }
        guard let active = acquireHandle() else { return }
        defer { releaseHandle() }
        if (event == .background || event == .memoryWarning),
           let cancelFn = DynamicMobileCAbi.cancelOperation
        {
            _ = cancelFn(active, 0)
        }
        _ = sw_mobile_on_lifecycle_event(active, UInt32(event.rawValue))
    }

    // MARK: - Private Non-Blocking Handle Refcounting & FFI Helpers

    private func acquireHandle() -> OpaquePointer? {
        handleCondition.lock()
        defer { handleCondition.unlock() }
        guard !isDestroying, let h = handle else { return nil }
        activeCalls += 1
        return h
    }

    private func releaseHandle() {
        handleCondition.lock()
        activeCalls -= 1
        if activeCalls == 0 {
            handleCondition.broadcast()
        }
        handleCondition.unlock()
    }

    private func invokeStringOperation(
        _ operation: String,
        body: (OpaquePointer) -> UnsafeMutablePointer<CChar>?
    ) throws -> String {
        guard let active = acquireHandle() else {
            throw SelfwareCoreError.handleDestroyed
        }
        defer { releaseHandle() }
        guard let ownedPtr = body(active) else {
            throw SelfwareCoreError.nullResponse(operation: operation)
        }
        defer {
            sw_mobile_free_string(ownedPtr)
        }
        return String(cString: ownedPtr)
    }

    private func checkFfiError(_ json: String) throws {
        let localDecoder = JSONDecoder()
        guard let data = json.data(using: .utf8),
              let envelope = try? localDecoder.decode(FfiErrorEnvelope.self, from: data),
              envelope.ok == false
        else { return }
        let msg: String
        if let err = envelope.error, let detail = envelope.detail, !detail.isEmpty, err != detail {
            msg = "\(err): \(detail)"
        } else {
            msg = envelope.error ?? envelope.detail ?? "Unknown Rust mobile core error"
        }
        throw SelfwareCoreError.backendError(msg)
    }

    private func decode<T: Decodable>(_ type: T.Type, from json: String, operation: String) throws -> T {
        let localDecoder = JSONDecoder()
        guard let data = json.data(using: .utf8) else {
            throw SelfwareCoreError.decodingFailed(operation: operation, detail: "Invalid UTF-8 payload")
        }
        do {
            return try localDecoder.decode(T.self, from: data)
        } catch {
            throw SelfwareCoreError.decodingFailed(operation: operation, detail: error.localizedDescription)
        }
    }

    private static func invokeStatelessStringOperation(
        _ operation: String,
        body: () -> UnsafeMutablePointer<CChar>?
    ) throws -> String {
        guard let ownedPtr = body() else {
            throw SelfwareCoreError.nullResponse(operation: operation)
        }
        defer {
            sw_mobile_free_string(ownedPtr)
        }
        return String(cString: ownedPtr)
    }

    private static func decodeStateless<T: Decodable>(_ type: T.Type, from json: String, operation: String) throws -> T {
        let statelessDecoder = JSONDecoder()
        guard let data = json.data(using: .utf8) else {
            throw SelfwareCoreError.decodingFailed(operation: operation, detail: "Invalid UTF-8 payload")
        }
        if let envelope = try? statelessDecoder.decode(FfiErrorEnvelope.self, from: data),
           envelope.ok == false
        {
            let msg: String
            if let err = envelope.error, let detail = envelope.detail, !detail.isEmpty, err != detail {
                msg = "\(err): \(detail)"
            } else {
                msg = envelope.error ?? envelope.detail ?? "Unknown Rust mobile core error"
            }
            throw SelfwareCoreError.backendError(msg)
        }
        do {
            return try statelessDecoder.decode(T.self, from: data)
        } catch {
            throw SelfwareCoreError.decodingFailed(operation: operation, detail: error.localizedDescription)
        }
    }
}
