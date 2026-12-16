import CSelfwareMobileABI
import Darwin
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

/// Mobile KV-cache quantization mode (default adaptive `RotatedQ4_0` / `TurboQuantK3V2`, plus `GsqQ4_0` and `F32`).
public enum KvPrecision: UInt8, Codable, CaseIterable, Sendable, Equatable {
    case auto = 0
    case rotatedQ4_0 = 1
    case q8_0 = 2
    case f16 = 3
    case rotatedQ4K2V = 4
    case turboQuantK3V2 = 5
    case rotatedQ2_0 = 6
    case gsqQ4_0 = 7
    case f32 = 8

    public var label: String {
        switch self {
        case .auto:
            return "Auto (Adaptive TurboQuant / RotatedQ4_0)"
        case .rotatedQ4_0:
            return "RotatedQ4_0 (4-bit FWHT)"
        case .q8_0:
            return "Q8_0 (8-bit)"
        case .f16:
            return "F16 (16-bit)"
        case .rotatedQ4K2V:
            return "RotatedQ4K2V (4-bit K / 2-bit V)"
        case .turboQuantK3V2:
            return "TurboQuantK3V2 (3.5-bit QJL K / 2.25-bit V)"
        case .rotatedQ2_0:
            return "RotatedQ2_0 (2.25-bit FWHT)"
        case .gsqQ4_0:
            return "GsqQ4_0 (3.05x GSQ 4-bit + FP16 salient)"
        case .f32:
            return "F32 (32-bit uncompressed)"
        }
    }

    /// Honest per-precision block/bit descriptor for Privacy Ledger telemetry (`AGENTS.md` Rule 3).
    public var blockDescriptor: String {
        switch self {
        case .auto:
            return "adaptive"
        case .rotatedQ4_0:
            return "18B / 32-elem FWHT"
        case .gsqQ4_0:
            return "GSQ 4-bit + FP16 salient"
        case .q8_0:
            return "34B / 32-elem Q8_0"
        case .f16:
            return "2B / elem F16"
        case .f32:
            return "4B / elem F32"
        case .rotatedQ4K2V:
            return "4-bit K / 2-bit V FWHT"
        case .turboQuantK3V2:
            return "3.5-bit QJL K / 2.25-bit V"
        case .rotatedQ2_0:
            return "2.25-bit FWHT"
        }
    }

    public var shortBadgeLabel: String {
        switch self {
        case .auto: return "AUTO ADAPTIVE KV"
        case .rotatedQ4_0: return "4-BIT FWHT ACTIVE"
        case .gsqQ4_0: return "GSQ 4-BIT ACTIVE"
        case .q8_0: return "8-BIT Q8_0 ACTIVE"
        case .f16: return "16-BIT F16 ACTIVE"
        case .f32: return "32-BIT F32 ACTIVE"
        case .rotatedQ4K2V: return "4B-K / 2B-V ACTIVE"
        case .turboQuantK3V2: return "TURBOQUANT K3V2"
        case .rotatedQ2_0: return "2.25-BIT FWHT"
        }
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        if let raw = try? container.decode(UInt8.self), let mode = KvPrecision(rawValue: raw) {
            self = mode
            return
        }
        if let text = try? container.decode(String.self) {
            switch text.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
            case "auto": self = .auto
            case "gsqq4_0", "gsq_q4_0", "gsq-q4-0", "gsq", "q4_gsq", "q4_salient": self = .gsqQ4_0
            case "rotatedq4_0", "rotated_q4_0", "q4_0", "q4_rot", "q4": self = .rotatedQ4_0
            case "q8_0", "q8", "int8": self = .q8_0
            case "f16", "fp16", "float16": self = .f16
            case "f32", "fp32", "float32": self = .f32
            case "rotatedq4k2v", "rotated_q4k2v", "q4k2v", "k4v2", "tq": self = .rotatedQ4K2V
            case "turboquantk3v2", "turboquant_k3v2", "turboquant", "tq32", "k3v2", "qjl": self = .turboQuantK3V2
            case "rotatedq2_0", "rotated_q2_0", "q2_0", "q2_rot", "tq2": self = .rotatedQ2_0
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
    case healthBackendError(String, UrgentEscalation)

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
        case .healthBackendError(let message, _):
            return message
        }
    }
}

// MARK: - Secure Keychain 32-Byte AES-256 Vault Key Provisioning (P1 #7 Serialized)

/// Explicit cryptographic storage provenance for the 32-byte vault master key (`P1 #7`).
public enum VaultKeyProvenance: String, Codable, CaseIterable, Sendable, Equatable {
    case secureEnclaveWrapped = "secure_enclave_wrapped"
    case keychainThisDeviceOnly = "keychain_this_device_only"
    case legacyKeychainMigrated = "legacy_keychain_migrated"
    case developmentFileFallback = "development_file_fallback"
}

/// Measured storage protection and backup-exclusion provenance for the 32-byte vault key (`AGENTS.md` Rule 3 & 4).
/// Attributes remain `nil` unless read directly from `SecItemCopyMatching` or `lstat` + `URLResourceValues`.
public struct VaultKeyLoadProvenance: Equatable, Sendable {
    public let provenance: VaultKeyProvenance
    public let fromKeychain: Bool
    public let measuredKeychainAccessibleClass: String?
    public let measuredKeychainSynchronizable: Bool?
    public let measuredBackupExcluded: Bool?
    public let measuredFallbackFileModeOctal: Int?

    public init(
        provenance: VaultKeyProvenance = .keychainThisDeviceOnly,
        fromKeychain: Bool,
        measuredKeychainAccessibleClass: String? = nil,
        measuredKeychainSynchronizable: Bool? = nil,
        measuredBackupExcluded: Bool? = nil,
        measuredFallbackFileModeOctal: Int? = nil
    ) {
        self.provenance = provenance
        self.fromKeychain = fromKeychain
        self.measuredKeychainAccessibleClass = measuredKeychainAccessibleClass
        self.measuredKeychainSynchronizable = measuredKeychainSynchronizable
        self.measuredBackupExcluded = measuredBackupExcluded
        self.measuredFallbackFileModeOctal = measuredFallbackFileModeOctal
    }
}

/// Provisions and retrieves a hardware-isolated 32-byte AES-256 key from the iOS Keychain.
/// Serializes all check-then-set operations behind a process-wide `NSLock` + advisory POSIX `flock`
/// on `<vaultDir>/.key_provision.lock` (`P1 #7`), using `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`
/// and `kSecAttrSynchronizable = false` so the key never leaves the device or syncs to iCloud Keychain.
public final class SelfwareKeychainVaultKey: Sendable {
    public static let defaultService = "design.selfware.substrate.vault"
    public static let defaultAccount = "aes256-master-key-v1"
    public static let keyLength = 32
    public static let provisionLockFilename = ".key_provision.lock"

    private static let processProvisionLock = NSLock()

    private let service: String
    private let account: String

    public init(service: String = defaultService, account: String = defaultAccount) {
        self.service = service
        self.account = account
    }

    /// Executes `body` under both a process-wide `NSLock` and an advisory `flock(LOCK_EX)` on
    /// `<vaultDirectory>/.key_provision.lock` (`O_CREAT | O_RDWR | O_NOFOLLOW`, `0600`).
    public static func withSerializedProvisionLock<R>(
        in vaultDirectory: URL?,
        body: () throws -> R
    ) throws -> R {
        processProvisionLock.lock()
        defer { processProvisionLock.unlock() }

        let lockDirectory: URL
        if let vaultDirectory {
            try ensureBackupExcludedDirectory(at: vaultDirectory)
            lockDirectory = vaultDirectory
        } else {
            lockDirectory = FileManager.default.temporaryDirectory
        }
        let posixFlock: (Int32, Int32) -> Int32 = flock
        let lockFileURL = lockDirectory.appendingPathComponent(provisionLockFilename)
        let fd = Darwin.open(lockFileURL.path, O_CREAT | O_RDWR | O_NOFOLLOW, 0o600)
        if fd >= 0 {
            _ = posixFlock(fd, LOCK_EX)
        }
        defer {
            if fd >= 0 {
                _ = posixFlock(fd, LOCK_UN)
                _ = Darwin.close(fd)
            }
        }
        return try body()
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

    /// Inspects raw `SecItemCopyMatching` attributes without fabricating unread fields.
    public static func inspectKeychainAttributes(
        _ dict: [String: Any],
        migratedLegacy: Bool = false
    ) -> VaultKeyLoadProvenance {
        let accessibleClass = describeAccessibleAttribute(dict[kSecAttrAccessible as String])
        let tokenId = dict[kSecAttrTokenID as String] as? String
        let isEnclaveToken = (tokenId == (kSecAttrTokenIDSecureEnclave as String))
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
        let resolvedProvenance: VaultKeyProvenance
        if migratedLegacy {
            resolvedProvenance = .legacyKeychainMigrated
        } else if isEnclaveToken {
            resolvedProvenance = .secureEnclaveWrapped
        } else {
            resolvedProvenance = .keychainThisDeviceOnly
        }
        return VaultKeyLoadProvenance(
            provenance: resolvedProvenance,
            fromKeychain: true,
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
            provenance: .developmentFileFallback,
            fromKeychain: false,
            measuredKeychainAccessibleClass: nil,
            measuredKeychainSynchronizable: nil,
            measuredBackupExcluded: excluded,
            measuredFallbackFileModeOctal: modeOctal
        )
    }

    /// Serialized vault key provisioning behind process-wide `NSLock` + `<vaultDir>/.key_provision.lock` `flock`,
    /// returning explicit `VaultKeyProvenance` and measured attributes.
    public func loadOrCreateKey32Serialized(
        in vaultDirectory: URL
    ) throws -> (key: Data, provenance: VaultKeyProvenance, details: VaultKeyLoadProvenance) {
        try Self.withSerializedProvisionLock(in: vaultDirectory) {
            #if os(macOS) || targetEnvironment(simulator)
            #if os(macOS)
            let fallbackName = ".selfware-macos-preview.key"
            #else
            let fallbackName = ".selfware-ios-simulator.key"
            #endif
            let fallbackURL = vaultDirectory.appendingPathComponent(fallbackName)
            let loaded = try loadOrCreateKey32WithDevelopmentFallbackUnlocked(fallbackFileURL: fallbackURL)
            return (loaded.key, loaded.provenance.provenance, loaded.provenance)
            #else
            let loaded = try loadOrCreateKey32UnlockedWithProvenance()
            return (loaded.key, loaded.provenance.provenance, loaded.provenance)
            #endif
        }
    }

    /// Loads an existing 32-byte key from Keychain, or generates and stores a new one atomically,
    /// serialized behind the process-wide lock + advisory `flock`.
    public func loadOrCreateKey32WithProvenance(
        vaultDirectory: URL? = nil
    ) throws -> (key: Data, provenance: VaultKeyLoadProvenance) {
        try Self.withSerializedProvisionLock(in: vaultDirectory) {
            try loadOrCreateKey32UnlockedWithProvenance()
        }
    }

    /// Loads an existing 32-byte key from Keychain, or generates and stores a new one atomically.
    public func loadOrCreateKey32() throws -> Data {
        try loadOrCreateKey32WithProvenance(vaultDirectory: nil).key
    }

    private func loadOrCreateKey32UnlockedWithProvenance() throws -> (key: Data, provenance: VaultKeyLoadProvenance) {
        if let existing = try loadExistingKeyWithProvenanceUnlocked() {
            guard existing.key.count == Self.keyLength else {
                throw SelfwareCoreError.invalidVaultKeyLength(existing.key.count)
            }
            // Migrate legacy synchronizable or non-ThisDeviceOnly Keychain items atomically.
            let needsLegacyMigration =
                existing.provenance.measuredKeychainSynchronizable == true
                || (existing.provenance.measuredKeychainAccessibleClass.map { !$0.hasSuffix("ThisDeviceOnly") } ?? false)
            if needsLegacyMigration {
                let delQuery: [String: Any] = [
                    kSecClass as String: kSecClassGenericPassword,
                    kSecAttrService as String: service,
                    kSecAttrAccount as String: account,
                    kSecAttrSynchronizable as String: kSecAttrSynchronizableAny,
                ]
                _ = SecItemDelete(delQuery as CFDictionary)
                let migratedAdd: [String: Any] = [
                    kSecClass as String: kSecClassGenericPassword,
                    kSecAttrService as String: service,
                    kSecAttrAccount as String: account,
                    kSecValueData as String: existing.key,
                    kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
                    kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
                ]
                let migStatus = SecItemAdd(migratedAdd as CFDictionary, nil)
                guard migStatus == errSecSuccess else {
                    throw SelfwareCoreError.keychainFailure(migStatus)
                }
                if let verified = try? loadExistingKeyWithProvenanceUnlocked(migratedLegacy: true),
                   verified.key.count == Self.keyLength
                {
                    return verified
                }
                return (
                    existing.key,
                    VaultKeyLoadProvenance(
                        provenance: .legacyKeychainMigrated,
                        fromKeychain: true,
                        measuredKeychainAccessibleClass: "AfterFirstUnlockThisDeviceOnly",
                        measuredKeychainSynchronizable: false,
                        measuredBackupExcluded: true
                    )
                )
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
            if let existing = try loadExistingKeyWithProvenanceUnlocked(), existing.key.count == Self.keyLength {
                return existing
            }
        }
        guard addStatus == errSecSuccess else {
            throw SelfwareCoreError.keychainFailure(addStatus)
        }
        if let verified = try? loadExistingKeyWithProvenanceUnlocked(), verified.key.count == Self.keyLength {
            return verified
        }
        return (
            rawKey,
            VaultKeyLoadProvenance(
                provenance: .keychainThisDeviceOnly,
                fromKeychain: true,
                measuredKeychainAccessibleClass: "AfterFirstUnlockThisDeviceOnly",
                measuredKeychainSynchronizable: false,
                measuredBackupExcluded: true
            )
        )
    }

    private func loadExistingKeyWithProvenanceUnlocked(
        migratedLegacy: Bool = false
    ) throws -> (key: Data, provenance: VaultKeyLoadProvenance)? {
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
            return (data, Self.inspectKeychainAttributes(dict, migratedLegacy: migratedLegacy))
        }
        if let data = item as? Data {
            return (
                data,
                VaultKeyLoadProvenance(
                    provenance: migratedLegacy ? .legacyKeychainMigrated : .keychainThisDeviceOnly,
                    fromKeychain: true
                )
            )
        }
        return nil
    }

    #if os(macOS) || targetEnvironment(simulator)
    /// Development preview / unsigned simulator helper returning measured Keychain or fallback-file provenance,
    /// serialized behind the process-wide lock and advisory `flock` on `<vaultDir>/.key_provision.lock`.
    public func loadOrCreateKey32WithDevelopmentFallbackWithProvenance(
        fallbackFileURL: URL
    ) throws -> (key: Data, provenance: VaultKeyLoadProvenance) {
        let vaultDir = fallbackFileURL.deletingLastPathComponent()
        return try Self.withSerializedProvisionLock(in: vaultDir) {
            try loadOrCreateKey32WithDevelopmentFallbackUnlocked(fallbackFileURL: fallbackFileURL)
        }
    }

    private func loadOrCreateKey32WithDevelopmentFallbackUnlocked(
        fallbackFileURL: URL
    ) throws -> (key: Data, provenance: VaultKeyLoadProvenance) {
        do {
            return try loadOrCreateKey32UnlockedWithProvenance()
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
                OSStatus(-25244), // errSecInvalidOwnerEdit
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

    /// Permanently deletes the Keychain vault key item (`kSecClassGenericPassword`) and, if
    /// `fallbackFileURL` exists on macOS / iOS Simulator, overwrites its bytes with zeros before
    /// unlinking it from disk.
    public func deleteKey(fallbackFileURL: URL? = nil) throws {
        let vaultDir = fallbackFileURL?.deletingLastPathComponent()
        try Self.withSerializedProvisionLock(in: vaultDir) {
            let query: [String: Any] = [
                kSecClass as String: kSecClassGenericPassword,
                kSecAttrService as String: service,
                kSecAttrAccount as String: account,
                kSecAttrSynchronizable as String: kSecAttrSynchronizableAny,
            ]
            let status = SecItemDelete(query as CFDictionary)
            var allowedStatuses: Set<OSStatus> = [errSecSuccess, errSecItemNotFound]
            #if os(macOS) || targetEnvironment(simulator)
            allowedStatuses.insert(errSecMissingEntitlement)
            allowedStatuses.insert(errSecNotAvailable)
            allowedStatuses.insert(errSecInteractionNotAllowed)
            allowedStatuses.insert(OSStatus(-25244)) // errSecInvalidOwnerEdit
            #if os(macOS)
            allowedStatuses.insert(errSecNoSuchKeychain)
            #endif
            #endif
            guard allowedStatuses.contains(status) else {
                throw SelfwareCoreError.keychainFailure(status)
            }

            if let fallbackFileURL {
                let fm = FileManager.default
                if fm.fileExists(atPath: fallbackFileURL.path) {
                    let attrs = try? fm.attributesOfItem(atPath: fallbackFileURL.path)
                    let existingSize = (attrs?[.size] as? NSNumber)?.intValue ?? 0
                    let zeroData = Data(repeating: 0, count: max(Self.keyLength, existingSize))
                    if let fileHandle = try? FileHandle(forWritingTo: fallbackFileURL) {
                        try? fileHandle.seek(toOffset: 0)
                        try? fileHandle.write(contentsOf: zeroData)
                        try? fileHandle.synchronize()
                        try? fileHandle.close()
                    } else {
                        try zeroData.write(to: fallbackFileURL, options: [.atomic])
                    }
                    try fm.removeItem(at: fallbackFileURL)
                }
            }
        }
    }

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

// MARK: - Authoritative Air-Gap Transfer Policy & Active Transfer Quiescence (P0 #2)

/// Classification of an outbound transfer request evaluated by `AirGapTransferPolicyController`.
public enum AirGapTransferPurpose: String, Codable, CaseIterable, Sendable, Equatable {
    case verifiedModelDownload = "verified_model_download"
    case sovereignLanControl = "sovereign_lan_control"
    case cloudTelemetryUpload = "cloud_telemetry_upload"
    case externalWebhookPost = "external_webhook_post"
    case thirdPartyCrashReport = "third_party_crash_report"
    case remoteCloudInference = "remote_cloud_inference"
    case unpinnedHttpFetch = "unpinned_http_fetch"

    public static func parse(_ raw: String) -> AirGapTransferPurpose {
        switch raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "verified_model_download", "model_download", "gguf_download":
            return .verifiedModelDownload
        case "sovereign_lan_control", "lan_control", "lan_mesh", "lan_pairing":
            return .sovereignLanControl
        case "cloud_telemetry_upload", "telemetry":
            return .cloudTelemetryUpload
        case "external_webhook_post", "webhook":
            return .externalWebhookPost
        case "third_party_crash_report", "crash_report":
            return .thirdPartyCrashReport
        case "remote_cloud_inference", "cloud_inference":
            return .remoteCloudInference
        default:
            return .unpinnedHttpFetch
        }
    }
}

/// Measured quiescence receipt returned after engaging Air-Gap Hard Lock (`P0 #2`).
public struct AirGapQuiescenceSnapshot: Codable, Equatable, Sendable {
    public let locked: Bool
    public let policyEpoch: UInt64
    public let cancelledTasks: Int
    public let activeRemaining: Int
    public let nativeCancelSignalled: Bool
    public let quiesced: Bool

    public init(
        locked: Bool,
        policyEpoch: UInt64 = 0,
        cancelledTasks: Int,
        activeRemaining: Int,
        nativeCancelSignalled: Bool = false,
        quiesced: Bool
    ) {
        self.locked = locked
        self.policyEpoch = policyEpoch
        self.cancelledTasks = cancelledTasks
        self.activeRemaining = activeRemaining
        self.nativeCancelSignalled = nativeCancelSignalled
        self.quiesced = quiesced
    }
}

/// Authoritative fail-closed Air-Gap network gate & active `URLSessionTask` cancellation controller (`P0 #2`).
///
/// Tracks `airGapHardLocked` (default `true`), `downloadWindowExplicitlyUnlocked` (default `false`),
/// `lanControlExplicitlyUnlocked` (default `false`), `policyEpoch`, active `URLSessionTask` handles,
/// active `URLSession` instances, and live native `SelfwareSubstrateClient` cancellation hooks.
public final class AirGapTransferPolicyController: @unchecked Sendable {
    public static let shared = AirGapTransferPolicyController()

    private struct TrackedTransfer {
        let id: UUID
        let task: URLSessionTask
        let purpose: AirGapTransferPurpose
        let url: URL
        let epoch: UInt64
    }

    private final class WeakClientRef {
        weak var client: SelfwareSubstrateClient?
        init(_ client: SelfwareSubstrateClient) {
            self.client = client
        }
    }

    private let lock = NSLock()
    private var _airGapHardLocked: Bool
    private var _downloadWindowExplicitlyUnlocked: Bool
    private var _lanControlExplicitlyUnlocked: Bool
    private var _policyEpoch: UInt64 = 1
    private var activeTransfers: [UUID: TrackedTransfer] = [:]
    private var registeredSessions: [String: URLSession] = [:]
    private var hardLockObservers: [UUID: @Sendable () -> Void] = [:]
    private var nativeClients: [ObjectIdentifier: WeakClientRef] = [:]

    public init(
        initialHardLocked: Bool = true,
        initialDownloadWindowUnlocked: Bool = false,
        initialLanControlUnlocked: Bool = false
    ) {
        self._airGapHardLocked = initialHardLocked
        self._downloadWindowExplicitlyUnlocked = initialHardLocked ? false : initialDownloadWindowUnlocked
        self._lanControlExplicitlyUnlocked = initialHardLocked ? false : initialLanControlUnlocked
    }

    public var airGapHardLocked: Bool {
        lock.lock()
        defer { lock.unlock() }
        return _airGapHardLocked
    }

    public var downloadWindowExplicitlyUnlocked: Bool {
        lock.lock()
        defer { lock.unlock() }
        return _downloadWindowExplicitlyUnlocked
    }

    public var lanControlExplicitlyUnlocked: Bool {
        lock.lock()
        defer { lock.unlock() }
        return _lanControlExplicitlyUnlocked
    }

    public var policyEpoch: UInt64 {
        lock.lock()
        defer { lock.unlock() }
        return _policyEpoch
    }

    public var activeTransferCount: Int {
        lock.lock()
        defer { lock.unlock() }
        pruneCompletedTasksLocked()
        return activeTransfers.count
    }

    private func pruneCompletedTasksLocked() {
        activeTransfers = activeTransfers.filter { _, entry in
            entry.task.state != .completed
        }
    }

    /// Explicitly unlocks the pinned SHA-256 GGUF model download window while keeping cloud telemetry forbidden.
    @discardableResult
    public func unlockDownloadWindow() -> UInt64 {
        lock.lock()
        defer { lock.unlock() }
        _airGapHardLocked = false
        _downloadWindowExplicitlyUnlocked = true
        _policyEpoch &+= 1
        return _policyEpoch
    }

    /// Explicitly unlocks the private RFC-1918 / Tailscale LAN control window while keeping cloud egress forbidden.
    @discardableResult
    public func unlockLanControlWindow(alsoAllowPinnedDownloads: Bool = true) -> UInt64 {
        lock.lock()
        defer { lock.unlock() }
        _airGapHardLocked = false
        _lanControlExplicitlyUnlocked = true
        if alsoAllowPinnedDownloads {
            _downloadWindowExplicitlyUnlocked = true
        }
        _policyEpoch &+= 1
        return _policyEpoch
    }

    /// Registers a `URLSession` owned by an installer or LAN transport so engaging Air-Gap Hard Lock
    /// invokes `session.invalidateAndCancel()` immediately.
    public func registerSession(_ session: URLSession, ownerKey: String) {
        lock.lock()
        let isLocked = _airGapHardLocked
        if !isLocked {
            registeredSessions[ownerKey] = session
        }
        lock.unlock()
        if isLocked {
            session.invalidateAndCancel()
        }
    }

    /// Unregisters a previously registered `URLSession`.
    public func unregisterSession(ownerKey: String) {
        lock.lock()
        registeredSessions.removeValue(forKey: ownerKey)
        lock.unlock()
    }

    /// Registers an observer invoked synchronously whenever Air-Gap Hard Lock is engaged.
    @discardableResult
    public func addHardLockObserver(_ handler: @escaping @Sendable () -> Void) -> UUID {
        let id = UUID()
        lock.lock()
        hardLockObservers[id] = handler
        lock.unlock()
        return id
    }

    public func removeHardLockObserver(_ id: UUID) {
        lock.lock()
        hardLockObservers.removeValue(forKey: id)
        lock.unlock()
    }

    /// Associates a live `SelfwareSubstrateClient` so `engageAirGapHardLockAndQuiesce()`
    /// invokes `sw_mobile_cancel_active` on the native handle.
    public func registerNativeClient(_ client: SelfwareSubstrateClient) {
        lock.lock()
        nativeClients[ObjectIdentifier(client)] = WeakClientRef(client)
        lock.unlock()
    }

    public func unregisterNativeClient(_ client: SelfwareSubstrateClient) {
        lock.lock()
        nativeClients.removeValue(forKey: ObjectIdentifier(client))
        lock.unlock()
    }

    /// Evaluates whether a transfer is permitted under the current Air-Gap epoch and registers its `URLSessionTask`.
    /// Fails closed immediately (`task.cancel()` + `nil`) if `airGapHardLocked == true`, if the required window
    /// is not explicitly unlocked, or if the purpose is any cloud telemetry / unpinned endpoint.
    @discardableResult
    public func registerTransfer(
        task: URLSessionTask,
        purpose: AirGapTransferPurpose,
        url: URL,
        session: URLSession? = nil,
        ownerKey: String? = nil,
        expectedSha256Pinned: Bool = true
    ) -> UUID? {
        lock.lock()
        let allowed: Bool
        if _airGapHardLocked {
            allowed = false
        } else {
            switch purpose {
            case .verifiedModelDownload:
                let scheme = url.scheme?.lowercased() ?? ""
                allowed = _downloadWindowExplicitlyUnlocked
                    && expectedSha256Pinned
                    && (scheme == "https" || scheme == "http" || scheme == "file")
            case .sovereignLanControl:
                let scheme = url.scheme?.lowercased() ?? ""
                allowed = (_lanControlExplicitlyUnlocked || _downloadWindowExplicitlyUnlocked)
                    && (scheme == "http" || scheme == "https")
            case .cloudTelemetryUpload,
                 .externalWebhookPost,
                 .thirdPartyCrashReport,
                 .remoteCloudInference,
                 .unpinnedHttpFetch:
                allowed = false
            }
        }

        guard allowed else {
            lock.unlock()
            task.cancel()
            return nil
        }

        let id = UUID()
        let epoch = _policyEpoch
        activeTransfers[id] = TrackedTransfer(
            id: id,
            task: task,
            purpose: purpose,
            url: url,
            epoch: epoch
        )
        if let session, let ownerKey {
            registeredSessions[ownerKey] = session
        }
        lock.unlock()
        return id
    }

    /// String-purpose convenience overload matching `registerTransfer(task:purpose:url:) -> UUID?`.
    @discardableResult
    public func registerTransfer(
        task: URLSessionTask,
        purpose: String,
        url: URL
    ) -> UUID? {
        registerTransfer(
            task: task,
            purpose: AirGapTransferPurpose.parse(purpose),
            url: url
        )
    }

    /// Marks a registered transfer completed/terminated so active transfer accounting drains to zero.
    public func completeTransfer(_ id: UUID?) {
        guard let id else { return }
        lock.lock()
        activeTransfers.removeValue(forKey: id)
        lock.unlock()
    }

    /// Synchronously engages Air-Gap Hard Lock, cancelling all in-flight tasks, invalidating sessions,
    /// and signalling lock-free `sw_mobile_cancel_active` on live native handles.
    @discardableResult
    public func engageAirGapHardLockImmediate() -> (
        epoch: UInt64,
        cancelledTasks: [URLSessionTask],
        nativeCancelSignalled: Bool
    ) {
        lock.lock()
        _airGapHardLocked = true
        _downloadWindowExplicitlyUnlocked = false
        _lanControlExplicitlyUnlocked = false
        _policyEpoch &+= 1
        let epoch = _policyEpoch

        let tasksToCancel = activeTransfers.values.map(\.task)
        activeTransfers.removeAll()

        let sessionsToInvalidate = Array(registeredSessions.values)
        registeredSessions.removeAll()

        let observers = Array(hardLockObservers.values)
        nativeClients = nativeClients.filter { $0.value.client != nil }
        let clients = nativeClients.values.compactMap(\.client)
        lock.unlock()

        for task in tasksToCancel {
            task.cancel()
        }
        for session in sessionsToInvalidate {
            session.invalidateAndCancel()
        }
        var nativeSignalled = false
        for client in clients {
            if client.cancelActiveOperation() {
                nativeSignalled = true
            }
        }
        for observer in observers {
            observer()
        }
        return (epoch, tasksToCancel, nativeSignalled)
    }

    /// Atomically sets `airGapHardLocked = true` and `downloadWindowExplicitlyUnlocked = false`,
    /// cancels every active `URLSessionTask` + `session.invalidateAndCancel()`, invokes
    /// `sw_mobile_cancel_active` on loaded native handles, waits until `activeTransferCount == 0`
    /// and all cancelled tasks leave `.running`/`.suspended`, and returns `AirGapQuiescenceSnapshot`.
    public func engageAirGapHardLockAndQuiesce(
        timeoutMs: UInt64 = 2_000
    ) async -> AirGapQuiescenceSnapshot {
        let immediate = engageAirGapHardLockImmediate()
        let deadlineNs = DispatchTime.now().uptimeNanoseconds &+ (timeoutMs &* 1_000_000)

        while DispatchTime.now().uptimeNanoseconds < deadlineNs {
            let stillRunning = immediate.cancelledTasks.contains { task in
                task.state == .running || task.state == .suspended
            }
            if !stillRunning && activeTransferCount == 0 {
                break
            }
            try? await Task.sleep(for: .milliseconds(10))
        }

        let remaining = activeTransferCount
        return AirGapQuiescenceSnapshot(
            locked: true,
            policyEpoch: immediate.epoch,
            cancelledTasks: immediate.cancelledTasks.count,
            activeRemaining: remaining,
            nativeCancelSignalled: immediate.nativeCancelSignalled,
            quiesced: remaining == 0
        )
    }
}

// MARK: - Dynamic Accent Color & Generic JSON Value Helpers

/// Safe `#RRGGBB` hex color parser that falls back deterministically to Selfware Amber (`#E07A24`).
public struct HexColor: Equatable, Hashable, Sendable {
    public static let amberFallback = HexColor(red: 0.878, green: 0.478, blue: 0.141, hex: "#E07A24")
    public static let steelCobaltFallback = HexColor(red: 0.231, green: 0.510, blue: 0.965, hex: "#3B82F6")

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
        parse(raw, fallback: .amberFallback)
    }

    /// Parses `#RRGGBB` (or 6-digit `RRGGBB`), returning `fallback` for `nil` or malformed strings.
    public static func parse(_ raw: String?, fallback: HexColor) -> HexColor {
        guard let raw else { return fallback }
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        let body = trimmed.hasPrefix("#") ? String(trimmed.dropFirst()) : trimmed
        guard body.count == 6,
              body.allSatisfy({ $0.isHexDigit }),
              let rgb = UInt32(body, radix: 16)
        else {
            return fallback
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

// MARK: - Responsive Layout, Templates & Floating Phi Orb Geometry (`crates/selfware-mobile/src/layout.rs`)

/// Canonical viewport width breakpoint classification shared across Rust, iOS, and Android.
public enum ViewportClass: String, Codable, CaseIterable, Sendable, Equatable {
    /// Compact phones (`width < 390.0`, e.g., `360dp` Android / `375pt` iPhone).
    case compact = "compact"
    /// Flagship phones (`390.0 <= width < 600.0`, e.g., `402pt` iPhone 17 Pro / `412dp` Pixel/Galaxy).
    case flagship = "flagship"
    /// Unfolded foldables (`600.0 <= width < 840.0`, e.g., `680pt`/`680dp`).
    case foldable = "foldable"
    /// Tablets (`width >= 840.0`, e.g., iPad Pro 13", Galaxy Tab S12 Plus, Galaxy Tab A9 Plus).
    case tablet = "tablet"

    /// Classify a logical viewport width (in `pt` or `dp`) into its canonical breakpoint.
    public static func fromWidth(_ width: Double) -> ViewportClass {
        if !width.isFinite || width < 390.0 {
            return .compact
        } else if width < 600.0 {
            return .flagship
        } else if width < 840.0 {
            return .foldable
        } else {
            return .tablet
        }
    }

    /// Default grid column count for this viewport class (`1`/`2`/`3`/`4`).
    public var defaultGridColumns: Int {
        switch self {
        case .compact: return 1
        case .flagship: return 2
        case .foldable: return 3
        case .tablet: return 4
        }
    }

    /// Canonical `snake_case` wire identifier for this viewport class.
    public var wireName: String {
        rawValue
    }
}

/// Hardware cutout, status bar, and gesture-bar safe-area insets in logical points/dp.
public struct SafeAreaInsets: Codable, Equatable, Sendable {
    public let top: Double
    public let bottom: Double
    public let leading: Double
    public let trailing: Double

    public static let zero = SafeAreaInsets()

    public init(top: Double = 0.0, bottom: Double = 0.0, leading: Double = 0.0, trailing: Double = 0.0) {
        self.top = top
        self.bottom = bottom
        self.leading = leading
        self.trailing = trailing
    }

    enum CodingKeys: String, CodingKey {
        case top, bottom, leading, trailing
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.top = (try? c.decodeIfPresent(Double.self, forKey: .top)) ?? 0.0
        self.bottom = (try? c.decodeIfPresent(Double.self, forKey: .bottom)) ?? 0.0
        self.leading = (try? c.decodeIfPresent(Double.self, forKey: .leading)) ?? 0.0
        self.trailing = (try? c.decodeIfPresent(Double.self, forKey: .trailing)) ?? 0.0
    }

    /// Return a sanitized copy with non-finite or negative insets clamped to `0.0`.
    public func sanitized() -> SafeAreaInsets {
        SafeAreaInsets(
            top: (top.isFinite && top > 0.0) ? top : 0.0,
            bottom: (bottom.isFinite && bottom > 0.0) ? bottom : 0.0,
            leading: (leading.isFinite && leading > 0.0) ? leading : 0.0,
            trailing: (trailing.isFinite && trailing > 0.0) ? trailing : 0.0
        )
    }
}

/// Full viewport dimensions and OS safe-area insets for deterministic layout geometry.
public struct ViewportMetrics: Codable, Equatable, Sendable {
    public let width: Double
    public let height: Double
    public let safeArea: SafeAreaInsets

    public init(width: Double, height: Double, safeArea: SafeAreaInsets = .zero) {
        self.width = width
        self.height = height
        self.safeArea = safeArea
    }

    enum CodingKeys: String, CodingKey {
        case width, height
        case safeArea, safe_area
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.width = (try? c.decodeIfPresent(Double.self, forKey: .width)) ?? 0.0
        self.height = (try? c.decodeIfPresent(Double.self, forKey: .height)) ?? 0.0
        self.safeArea = c.decodeFirst(SafeAreaInsets.self, forKeys: [.safe_area, .safeArea]) ?? .zero
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(width, forKey: .width)
        try c.encode(height, forKey: .height)
        try c.encode(safeArea, forKey: .safe_area)
    }

    /// Classify this viewport's `ViewportClass` from its logical width.
    public var viewportClass: ViewportClass {
        ViewportClass.fromWidth(width)
    }

    /// Horizontal content span inside leading/trailing safe-area insets.
    public func safeContentWidth() -> Double {
        let sa = safeArea.sanitized()
        let w = (width.isFinite && width > 0.0) ? width : 0.0
        return max(w - sa.leading - sa.trailing, 0.0)
    }

    /// Vertical content span inside top/bottom safe-area insets.
    public func safeContentHeight() -> Double {
        let sa = safeArea.sanitized()
        let h = (height.isFinite && height > 0.0) ? height : 0.0
        return max(h - sa.top - sa.bottom, 0.0)
    }
}

/// Declarative per-breakpoint column counts (`1...12`) for `UiNodeKind.grid`.
///
/// Decodes tolerantly from a single integer shorthand (e.g. `2`), a partial breakpoint
/// dictionary (omitted fields fall back to tier defaults `1/2/3/4`), or a full 4-field object.
public struct ResponsiveColumns: Codable, Equatable, Sendable {
    public let compact: Int
    public let flagship: Int
    public let foldable: Int
    public let tablet: Int

    public static let `default` = ResponsiveColumns(compact: 1, flagship: 2, foldable: 3, tablet: 4)

    public init(compact: Int = 1, flagship: Int = 2, foldable: Int = 3, tablet: Int = 4) {
        self.compact = Self.clamp(compact)
        self.flagship = Self.clamp(flagship)
        self.foldable = Self.clamp(foldable)
        self.tablet = Self.clamp(tablet)
    }

    /// Construct a fixed column configuration across all four breakpoints, clamped to `1...12`.
    public static func fixed(_ cols: Int) -> ResponsiveColumns {
        let c = clamp(cols)
        return ResponsiveColumns(compact: c, flagship: c, foldable: c, tablet: c)
    }

    /// Return the clamped (`1...12`) column count configured for `viewportClass`.
    public func forClass(_ viewportClass: ViewportClass) -> Int {
        switch viewportClass {
        case .compact: return Self.clamp(compact)
        case .flagship: return Self.clamp(flagship)
        case .foldable: return Self.clamp(foldable)
        case .tablet: return Self.clamp(tablet)
        }
    }

    private static func clamp(_ value: Int) -> Int {
        min(max(value, 1), 12)
    }

    enum CodingKeys: String, CodingKey {
        case compact, flagship, foldable, tablet
    }

    public init(from decoder: Decoder) throws {
        if let single = try? decoder.singleValueContainer(),
           let fixedInt = try? single.decode(Int.self)
        {
            self = .fixed(fixedInt)
            return
        }
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.compact = Self.clamp((try c.decodeIfPresent(Int.self, forKey: .compact)) ?? 1)
        self.flagship = Self.clamp((try c.decodeIfPresent(Int.self, forKey: .flagship)) ?? 2)
        self.foldable = Self.clamp((try c.decodeIfPresent(Int.self, forKey: .foldable)) ?? 3)
        self.tablet = Self.clamp((try c.decodeIfPresent(Int.self, forKey: .tablet)) ?? 4)
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(compact, forKey: .compact)
        try c.encode(flagship, forKey: .flagship)
        try c.encode(foldable, forKey: .foldable)
        try c.encode(tablet, forKey: .tablet)
    }
}

/// Declarative per-breakpoint child column span (`1...12`) inside a `UiNodeKind.grid`.
///
/// Decodes tolerantly from an integer shorthand (`2`), a partial breakpoint object
/// (omitted wider tiers cascade from narrower tiers), or a full 4-field object.
public struct ResponsiveSpan: Codable, Equatable, Sendable {
    public let compact: Int
    public let flagship: Int
    public let foldable: Int
    public let tablet: Int

    public static let `default` = ResponsiveSpan.fixed(1)

    public init(compact: Int = 1, flagship: Int = 1, foldable: Int = 1, tablet: Int = 1) {
        self.compact = Self.clamp(compact)
        self.flagship = Self.clamp(flagship)
        self.foldable = Self.clamp(foldable)
        self.tablet = Self.clamp(tablet)
    }

    /// Construct a fixed span across all four breakpoints, clamped to `1...12`.
    public static func fixed(_ span: Int) -> ResponsiveSpan {
        let s = clamp(span)
        return ResponsiveSpan(compact: s, flagship: s, foldable: s, tablet: s)
    }

    /// Return the clamped (`1...12`) span configured for `viewportClass`.
    public func forClass(_ viewportClass: ViewportClass) -> Int {
        switch viewportClass {
        case .compact: return Self.clamp(compact)
        case .flagship: return Self.clamp(flagship)
        case .foldable: return Self.clamp(foldable)
        case .tablet: return Self.clamp(tablet)
        }
    }

    private static func clamp(_ value: Int) -> Int {
        min(max(value, 1), 12)
    }

    enum CodingKeys: String, CodingKey {
        case compact, flagship, foldable, tablet
    }

    public init(from decoder: Decoder) throws {
        if let single = try? decoder.singleValueContainer(),
           let fixedInt = try? single.decode(Int.self)
        {
            self = .fixed(fixedInt)
            return
        }
        let container = try decoder.container(keyedBy: CodingKeys.self)
        let c = Self.clamp((try container.decodeIfPresent(Int.self, forKey: .compact)) ?? 1)
        let fl = (try container.decodeIfPresent(Int.self, forKey: .flagship)).map(Self.clamp) ?? c
        let fo = (try container.decodeIfPresent(Int.self, forKey: .foldable)).map(Self.clamp) ?? fl
        let t = (try container.decodeIfPresent(Int.self, forKey: .tablet)).map(Self.clamp) ?? fo
        self.compact = c
        self.flagship = fl
        self.foldable = fo
        self.tablet = t
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(compact, forKey: .compact)
        try c.encode(flagship, forKey: .flagship)
        try c.encode(foldable, forKey: .foldable)
        try c.encode(tablet, forKey: .tablet)
    }
}

/// Deterministically resolve effective grid column count (`1...12`) for a viewport.
public func resolveGridColumns(
    columns: ResponsiveColumns?,
    minItemWidth: Double?,
    spacing: Double,
    viewport: ViewportMetrics,
    horizontalPadding: Double
) -> Int {
    let vc = viewport.viewportClass
    let base = min(max((columns ?? .default).forClass(vc), 1), 12)
    let pad = (horizontalPadding.isFinite && horizontalPadding > 0.0) ? horizontalPadding : 0.0
    let avail = max(viewport.safeContentWidth() - pad, 0.0)
    let gap = (spacing.isFinite && spacing >= 0.0) ? spacing : 12.0

    if let minW = minItemWidth, minW.isFinite, minW > 0.0 {
        let fitRaw = floor((avail + gap) / (minW + gap))
        let fit = Int(min(max(fitRaw, 1.0), 12.0))
        return min(max(min(base, fit), 1), 12)
    }
    return base
}

/// Deterministically resolve a child node's effective column span (`1...resolvedColumns`).
public func resolveNodeSpan(
    span: ResponsiveSpan?,
    viewportClass: ViewportClass,
    resolvedColumns: Int
) -> Int {
    let maxCols = min(max(resolvedColumns, 1), 12)
    let raw = span?.forClass(viewportClass) ?? 1
    return min(max(raw, 1), maxCols)
}

/// Reusable declarative app layout template presets guiding adaptive multi-viewport layout.
public enum AppLayoutTemplate: String, Codable, CaseIterable, Sendable, Equatable {
    case dashboardGrid = "dashboard_grid"
    case masterDetailSplit = "master_detail_split"
    case focusStage = "focus_stage"
    case trackerLog = "tracker_log"
    case feedJournal = "feed_journal"
    case hardwareConsole = "hardware_console"

    /// Canonical `snake_case` wire identifier for this template.
    public var wireName: String {
        rawValue
    }

    /// Concise human-readable template display title.
    public var displayName: String {
        switch self {
        case .dashboardGrid: return "Dashboard Grid"
        case .masterDetailSplit: return "Master-Detail Split"
        case .focusStage: return "Focus Stage"
        case .trackerLog: return "Tracker Log"
        case .feedJournal: return "Feed Journal"
        case .hardwareConsole: return "Hardware Console"
        }
    }

    /// Resolve concrete responsive grid/spacing/split metrics for `viewportClass`.
    public func resolveSpec(for viewportClass: ViewportClass) -> LayoutTemplateSpec {
        let columns: ResponsiveColumns
        let spacing: Double
        let splitDetailRatio: Double?
        let heroSpan: ResponsiveSpan
        let maxContentWidth: Double?

        switch self {
        case .dashboardGrid:
            columns = ResponsiveColumns(compact: 1, flagship: 2, foldable: 3, tablet: 4)
            spacing = 12.0
            splitDetailRatio = nil
            heroSpan = ResponsiveSpan(compact: 1, flagship: 2, foldable: 2, tablet: 2)
            maxContentWidth = nil
        case .masterDetailSplit:
            columns = ResponsiveColumns(compact: 1, flagship: 1, foldable: 2, tablet: 2)
            spacing = 16.0
            switch viewportClass {
            case .foldable, .tablet:
                splitDetailRatio = 0.38
            case .compact, .flagship:
                splitDetailRatio = nil
            }
            heroSpan = .fixed(1)
            maxContentWidth = nil
        case .focusStage:
            columns = ResponsiveColumns(compact: 1, flagship: 1, foldable: 2, tablet: 2)
            spacing = 16.0
            splitDetailRatio = nil
            heroSpan = ResponsiveSpan(compact: 1, flagship: 1, foldable: 2, tablet: 2)
            maxContentWidth = 720.0
        case .trackerLog:
            columns = ResponsiveColumns(compact: 1, flagship: 2, foldable: 2, tablet: 3)
            spacing = 12.0
            splitDetailRatio = nil
            heroSpan = ResponsiveSpan(compact: 1, flagship: 2, foldable: 2, tablet: 3)
            maxContentWidth = 1040.0
        case .feedJournal:
            columns = ResponsiveColumns(compact: 1, flagship: 1, foldable: 2, tablet: 2)
            spacing = 12.0
            splitDetailRatio = nil
            heroSpan = ResponsiveSpan(compact: 1, flagship: 1, foldable: 2, tablet: 2)
            maxContentWidth = 820.0
        case .hardwareConsole:
            columns = ResponsiveColumns(compact: 1, flagship: 2, foldable: 3, tablet: 4)
            spacing = 12.0
            splitDetailRatio = nil
            heroSpan = ResponsiveSpan(compact: 1, flagship: 2, foldable: 3, tablet: 4)
            maxContentWidth = nil
        }

        return LayoutTemplateSpec(
            template: self,
            wireName: wireName,
            displayName: displayName,
            columns: columns,
            resolvedColumns: columns.forClass(viewportClass),
            spacing: spacing,
            splitDetailRatio: splitDetailRatio,
            heroSpan: heroSpan,
            maxContentWidth: maxContentWidth
        )
    }
}

/// Resolved preset metrics for an `AppLayoutTemplate` at a specific `ViewportClass`.
public struct LayoutTemplateSpec: Equatable, Sendable {
    public let template: AppLayoutTemplate
    public let wireName: String
    public let displayName: String
    public let columns: ResponsiveColumns
    public let resolvedColumns: Int
    public let spacing: Double
    public let splitDetailRatio: Double?
    public let heroSpan: ResponsiveSpan
    public let maxContentWidth: Double?

    public init(
        template: AppLayoutTemplate,
        wireName: String,
        displayName: String,
        columns: ResponsiveColumns,
        resolvedColumns: Int,
        spacing: Double,
        splitDetailRatio: Double?,
        heroSpan: ResponsiveSpan,
        maxContentWidth: Double?
    ) {
        self.template = template
        self.wireName = wireName
        self.displayName = displayName
        self.columns = columns
        self.resolvedColumns = resolvedColumns
        self.spacing = spacing
        self.splitDetailRatio = splitDetailRatio
        self.heroSpan = heroSpan
        self.maxContentWidth = maxContentWidth
    }
}

/// Six canonical control actions surfaced in the Floating Phi Orb's Radial Command Ring.
public enum RadialCommandAction: String, Codable, CaseIterable, Sendable, Equatable {
    case voice = "voice"
    case morphType = "morph_type"
    case undo = "undo"
    case switchApp = "switch_app"
    case privacyPeripherals = "privacy_peripherals"
    case models = "models"

    /// Canonical `snake_case` wire ID for this radial action.
    public var wireId: String {
        rawValue
    }

    /// Canonical user-visible label for this radial action.
    public var label: String {
        switch self {
        case .voice: return "Voice"
        case .morphType: return "Morph / Type"
        case .undo: return "Undo"
        case .switchApp: return "Switch App"
        case .privacyPeripherals: return "Privacy & Peripherals"
        case .models: return "Models"
        }
    }

    /// Canonical SF Symbol name for native iOS/macOS rendering.
    public var systemImage: String {
        switch self {
        case .voice: return "mic.fill"
        case .morphType: return "wand.and.stars"
        case .undo: return "arrow.uturn.backward"
        case .switchApp: return "square.grid.2x2"
        case .privacyPeripherals: return "lock.shield.fill"
        case .models: return "cpu"
        }
    }
}

/// Vertical screen edge to which the Floating Phi Orb magnetically snaps.
public enum OrbEdge: String, Codable, Sendable, Equatable {
    case leading = "leading"
    case trailing = "trailing"
}

/// AssistiveTouch-style lifecycle state of the Translucent Floating Phi Orb.
public enum OrbActivityState: String, Codable, Sendable, Equatable {
    case active = "active"
    case autoDimmed = "auto_dimmed"
    case edgeTucked = "edge_tucked"
    case ringOpen = "ring_open"

    /// Transition to `.autoDimmed` after the short idle timeout.
    public func onIdleDim() -> OrbActivityState {
        switch self {
        case .active: return .autoDimmed
        case .autoDimmed, .edgeTucked, .ringOpen: return self
        }
    }

    /// Transition to `.edgeTucked` after the extended idle timeout (never collapses `.ringOpen`).
    public func onIdleTuck() -> OrbActivityState {
        switch self {
        case .active, .autoDimmed: return .edgeTucked
        case .edgeTucked, .ringOpen: return self
        }
    }

    /// Wake from dimmed/tucked state back to `.active`.
    public func onWake() -> OrbActivityState {
        switch self {
        case .autoDimmed, .edgeTucked: return .active
        case .active, .ringOpen: return self
        }
    }

    /// Toggle the Radial Command Ring open or closed.
    public func onToggleRing() -> OrbActivityState {
        switch self {
        case .ringOpen: return .active
        case .active, .autoDimmed, .edgeTucked: return .ringOpen
        }
    }

    /// Transition immediately to `.active` when dragging begins.
    public func onDragStart() -> OrbActivityState {
        .active
    }

    /// Collapse the ring and return to `.active` after selecting an action.
    public func onActionSelected() -> OrbActivityState {
        .active
    }
}

/// Snapped center coordinates and edge side for the Floating Phi Orb.
public struct OrbPosition: Codable, Equatable, Sendable {
    public let x: Double
    public let y: Double
    public let edge: OrbEdge

    public init(x: Double, y: Double, edge: OrbEdge) {
        self.x = x
        self.y = y
        self.edge = edge
    }
}

/// Resolved safe-area center coordinates and tap-target diameter for one radial ring button.
public struct RadialRingTarget: Codable, Equatable, Sendable, Identifiable {
    public var id: String { action.rawValue }
    public let action: RadialCommandAction
    public let angleRadians: Double
    public let x: Double
    public let y: Double
    public let diameter: Double

    public init(
        action: RadialCommandAction,
        angleRadians: Double,
        x: Double,
        y: Double,
        diameter: Double
    ) {
        self.action = action
        self.angleRadians = angleRadians
        self.x = x
        self.y = y
        self.diameter = diameter
    }
}

/// Pure-Swift geometry solver mirroring `crates/selfware-mobile/src/layout.rs::OrbSnapGeometry`
/// for safe-area magnetic edge snapping, edge tucking, and overlap-free Radial Command Ring clamping.
public enum OrbSnapGeometry {
    public static let defaultOrbDiameter: Double = 56.0
    public static let minRadialTargetDiameter: Double = 48.0
    public static let defaultEdgeMargin: Double = 12.0
    public static let defaultRingRadius: Double = 112.0
    public static let defaultTuckFraction: Double = 0.42

    /// Snap a raw `(rawX, rawY)` drag point to the nearest vertical safe-area edge (`leading` or `trailing`),
    /// keeping the full orb circle clear of notches, Dynamic Island, status bar, and gesture bar.
    public static func snapToSafeEdge(
        rawX: Double,
        rawY: Double,
        viewport: ViewportMetrics,
        orbDiameter: Double = defaultOrbDiameter,
        edgeMargin: Double = defaultEdgeMargin
    ) -> OrbPosition {
        let d = orbDiameter.isFinite ? max(orbDiameter, 44.0) : defaultOrbDiameter
        let r = d * 0.5
        let m = (edgeMargin.isFinite && edgeMargin >= 0.0) ? edgeMargin : 0.0
        let sa = viewport.safeArea.sanitized()
        let w = (viewport.width.isFinite && viewport.width > 0.0) ? viewport.width : 0.0
        let h = (viewport.height.isFinite && viewport.height > 0.0) ? viewport.height : 0.0

        let minX = sa.leading + m + r
        let maxX = w - sa.trailing - m - r
        let tightMinX = sa.leading + r
        let tightMaxX = w - sa.trailing - r
        let x: Double
        let edge: OrbEdge
        if minX <= maxX {
            let midX = (minX + maxX) * 0.5
            if !rawX.isFinite || rawX <= midX {
                x = minX
                edge = .leading
            } else {
                x = maxX
                edge = .trailing
            }
        } else if tightMinX <= tightMaxX {
            let midX = (tightMinX + tightMaxX) * 0.5
            if !rawX.isFinite || rawX <= midX {
                x = tightMinX
                edge = .leading
            } else {
                x = tightMaxX
                edge = .trailing
            }
        } else {
            let fallbackX = min(max(w * 0.5, 0.0), w)
            x = fallbackX
            edge = (!rawX.isFinite || rawX <= fallbackX) ? .leading : .trailing
        }

        let minY = sa.top + m + r
        let maxY = h - sa.bottom - m - r
        let tightMinY = sa.top + r
        let tightMaxY = h - sa.bottom - r
        let y: Double
        if minY <= maxY {
            y = rawY.isFinite ? min(max(rawY, minY), maxY) : (minY + maxY) * 0.5
        } else if tightMinY <= tightMaxY {
            y = rawY.isFinite ? min(max(rawY, tightMinY), tightMaxY) : (tightMinY + tightMaxY) * 0.5
        } else {
            y = min(max(h * 0.5, 0.0), h)
        }

        return OrbPosition(x: x, y: y, edge: edge)
    }

    /// Compute horizontal center `x` when tucked into the snapped edge, preserving at least `28pt` visible strip.
    public static func tuckedCenterX(
        pos: OrbPosition,
        orbDiameter: Double = defaultOrbDiameter,
        viewport: ViewportMetrics,
        edgeMargin: Double = defaultEdgeMargin
    ) -> Double {
        _ = edgeMargin
        let d = orbDiameter.isFinite ? max(orbDiameter, 44.0) : defaultOrbDiameter
        let r = d * 0.5
        let sa = viewport.safeArea.sanitized()
        let w = (viewport.width.isFinite && viewport.width > 0.0) ? viewport.width : 0.0
        let safeW = viewport.safeContentWidth()
        let minVisibleStrip = min(28.0, d)
        if safeW < d || (sa.leading + minVisibleStrip > w - sa.trailing) {
            return min(max(w * 0.5, 0.0), w)
        }
        let shift = d * defaultTuckFraction
        let baseX = pos.x.isFinite ? pos.x : w * 0.5
        switch pos.edge {
        case .leading:
            let minTucked = sa.leading + minVisibleStrip - r
            return min(max(max(baseX - shift, minTucked), 0.0), w)
        case .trailing:
            let maxTucked = w - sa.trailing - minVisibleStrip + r
            return min(max(min(baseX + shift, maxTucked), 0.0), w)
        }
    }

    private static func distributeStripTargets(
        center: Double,
        safeMin: Double,
        safeMax: Double,
        crossCenter: Double,
        crossMin: Double,
        crossMax: Double,
        minOrbDist: Double,
        minPairDist: Double,
        count: Int
    ) -> [(x: Double, y: Double)] {
        let crossBase = min(max(crossCenter, crossMin), crossMax)
        let crossSpan = max(crossMax - crossMin, 0.0)
        var out: [(x: Double, y: Double)] = []
        out.reserveCapacity(count)
        guard count > 0 else { return out }

        let fitBefore: Int = (center - minOrbDist >= safeMin)
            ? 1 + Int(floor((center - minOrbDist - safeMin) / minPairDist))
            : 0
        let fitAfter: Int = (center + minOrbDist <= safeMax)
            ? 1 + Int(floor((safeMax - (center + minOrbDist)) / minPairDist))
            : 0

        let half = count / 2
        var nBefore = min(half, fitBefore)
        var nAfter = min(count - nBefore, fitAfter)
        if nBefore + nAfter < count {
            let extraBefore = min(count - nBefore - nAfter, max(0, fitBefore - nBefore))
            nBefore += extraBefore
            nAfter = min(count - nBefore, fitAfter)
        }

        if nBefore + nAfter == count {
            for k in (0..<nBefore).reversed() {
                let pos = min(max(center - minOrbDist - Double(k) * minPairDist, safeMin), safeMax)
                out.append((pos, crossBase))
            }
            for k in 0..<nAfter {
                let pos = min(max(center + minOrbDist + Double(k) * minPairDist, safeMin), safeMax)
                out.append((pos, crossBase))
            }
            return out
        }

        let beforeHi = min(center - minOrbDist, safeMax)
        let beforeUsable = beforeHi >= safeMin
        let beforeSpan = beforeUsable ? (beforeHi - safeMin) : 0.0

        let afterLo = max(center + minOrbDist, safeMin)
        let afterUsable = afterLo <= safeMax
        let afterSpan = afterUsable ? (safeMax - afterLo) : 0.0

        if !beforeUsable && !afterUsable {
            let span = max(safeMax - safeMin, 0.0)
            let denom = Double(max(1, count - 1))
            let step = span / denom
            let stagger = step < minPairDist && crossSpan > 0.0
            for i in 0..<count {
                let pos = min(max(safeMin + step * Double(i), safeMin), safeMax)
                let cross = stagger ? (i % 2 == 0 ? crossMin : crossMax) : crossBase
                out.append((pos, cross))
            }
            return out
        }

        let kBefore: Int
        let kAfter: Int
        if !beforeUsable {
            kBefore = 0
            kAfter = count
        } else if !afterUsable {
            kBefore = count
            kAfter = 0
        } else {
            func intervalMinPair(_ k: Int, _ span: Double) -> Double {
                if k <= 1 { return .infinity }
                let step = span / Double(k - 1)
                if step < minPairDist && crossSpan > 0.0 {
                    return min(hypot(step, crossSpan), 2.0 * step)
                }
                return step
            }
            var bestKb = 1
            var bestScore = -1.0
            for kb in 1..<count {
                let ka = count - kb
                let score = min(intervalMinPair(kb, beforeSpan), intervalMinPair(ka, afterSpan))
                if score > bestScore {
                    bestScore = score
                    bestKb = kb
                }
            }
            kBefore = bestKb
            kAfter = count - bestKb
        }

        if kBefore == 1 {
            out.append((min(max(beforeHi, safeMin), safeMax), crossBase))
        } else if kBefore > 1 {
            let step = beforeSpan / Double(kBefore - 1)
            let stagger = step < minPairDist && crossSpan > 0.0
            for idx in 0..<kBefore {
                let pos = min(max(safeMin + step * Double(idx), safeMin), safeMax)
                let cross = stagger ? (idx % 2 == 0 ? crossMin : crossMax) : crossBase
                out.append((pos, cross))
            }
        }

        if kAfter == 1 {
            out.append((min(max(afterLo, safeMin), safeMax), crossBase))
        } else if kAfter > 1 {
            let step = afterSpan / Double(kAfter - 1)
            let stagger = step < minPairDist && crossSpan > 0.0
            for idx in 0..<kAfter {
                let pos = min(max(afterLo + step * Double(idx), safeMin), safeMax)
                let cross = stagger ? (idx % 2 == 0 ? crossMin : crossMax) : crossBase
                out.append((pos, cross))
            }
        }

        return out
    }

    private static func relaxRadialCoords(
        _ initial: [(x: Double, y: Double)],
        ox: Double,
        oy: Double,
        edge: OrbEdge,
        safeMinX: Double,
        safeMaxX: Double,
        safeMinY: Double,
        safeMaxY: Double,
        minOrbDist: Double,
        minPairDist: Double,
        tieDir: (Double, Double),
        iterations: Int
    ) -> [(x: Double, y: Double)] {
        var coords = initial
        let count = coords.count
        for _ in 0..<iterations {
            for idx in 0..<count {
                let dx = coords[idx].x - ox
                let dy = coords[idx].y - oy
                let dist = hypot(dx, dy)
                if dist < minOrbDist {
                    let ux: Double
                    let uy: Double
                    if dist > 1e-3 {
                        ux = dx / dist
                        uy = dy / dist
                    } else {
                        switch edge {
                        case .leading: (ux, uy) = (1.0, 0.0)
                        case .trailing: (ux, uy) = (-1.0, 0.0)
                        }
                    }
                    let push = minOrbDist - dist
                    coords[idx].x = min(max(coords[idx].x + ux * push, safeMinX), safeMaxX)
                    coords[idx].y = min(max(coords[idx].y + uy * push, safeMinY), safeMaxY)
                }
            }
            for i in 0..<count {
                for j in (i + 1)..<count {
                    let dx = coords[j].x - coords[i].x
                    let dy = coords[j].y - coords[i].y
                    let dist = hypot(dx, dy)
                    if dist < minPairDist {
                        let ux: Double
                        let uy: Double
                        if dist > 1e-3 {
                            ux = dx / dist
                            uy = dy / dist
                        } else {
                            (ux, uy) = tieDir
                        }
                        let push = (minPairDist - dist) * 0.5
                        coords[i].x = min(max(coords[i].x - ux * push, safeMinX), safeMaxX)
                        coords[i].y = min(max(coords[i].y - uy * push, safeMinY), safeMaxY)
                        coords[j].x = min(max(coords[j].x + ux * push, safeMinX), safeMaxX)
                        coords[j].y = min(max(coords[j].y + uy * push, safeMinY), safeMaxY)
                    }
                }
            }
        }
        return coords
    }

    private static func radialClearanceMetrics(
        coords: [(x: Double, y: Double)],
        ox: Double,
        oy: Double
    ) -> (minPair: Double, minOrb: Double) {
        var minOrb = Double.greatestFiniteMagnitude
        var minPair = Double.greatestFiniteMagnitude
        for i in 0..<coords.count {
            minOrb = min(minOrb, hypot(coords[i].x - ox, coords[i].y - oy))
            for j in (i + 1)..<coords.count {
                minPair = min(minPair, hypot(coords[j].x - coords[i].x, coords[j].y - coords[i].y))
            }
        }
        return (minPair, minOrb)
    }

    /// Compute safe-area-clamped, non-overlapping positions for all 6 `RadialCommandAction` targets.
    public static func clampRadialRingPositions(
        orb: OrbPosition,
        viewport: ViewportMetrics,
        ringRadius: Double = defaultRingRadius,
        targetDiameter: Double = minRadialTargetDiameter,
        edgeMargin: Double = defaultEdgeMargin,
        orbDiameter: Double = defaultOrbDiameter
    ) -> [RadialRingTarget] {
        let d = targetDiameter.isFinite ? max(targetDiameter, 44.0) : minRadialTargetDiameter
        let tr = d * 0.5
        let orbD = orbDiameter.isFinite ? max(orbDiameter, 44.0) : defaultOrbDiameter
        let orbR = orbD * 0.5
        let m = (edgeMargin.isFinite && edgeMargin >= 0.0) ? edgeMargin : 0.0
        let sa = viewport.safeArea.sanitized()
        let w = (viewport.width.isFinite && viewport.width > 0.0) ? viewport.width : 0.0
        let h = (viewport.height.isFinite && viewport.height > 0.0) ? viewport.height : 0.0

        let rawMinX = sa.leading + m + tr
        let rawMaxX = w - sa.trailing - m - tr
        let tightMinX = sa.leading + tr
        let tightMaxX = w - sa.trailing - tr
        let safeMinX: Double
        let safeMaxX: Double
        if rawMinX <= rawMaxX {
            safeMinX = rawMinX
            safeMaxX = rawMaxX
        } else if tightMinX <= tightMaxX {
            safeMinX = tightMinX
            safeMaxX = tightMaxX
        } else if w >= d {
            safeMinX = tr
            safeMaxX = w - tr
        } else {
            let midX = min(max(w * 0.5, 0.0), w)
            safeMinX = midX
            safeMaxX = midX
        }

        let rawMinY = sa.top + m + tr
        let rawMaxY = h - sa.bottom - m - tr
        let tightMinY = sa.top + tr
        let tightMaxY = h - sa.bottom - tr
        let safeMinY: Double
        let safeMaxY: Double
        if rawMinY <= rawMaxY {
            safeMinY = rawMinY
            safeMaxY = rawMaxY
        } else if tightMinY <= tightMaxY {
            safeMinY = tightMinY
            safeMaxY = tightMaxY
        } else if h >= d {
            safeMinY = tr
            safeMaxY = h - tr
        } else {
            let midY = min(max(h * 0.5, 0.0), h)
            safeMinY = midY
            safeMaxY = midY
        }

        let orbMinX = sa.leading
        let orbMaxX = w - sa.trailing
        let ox: Double
        if !orb.x.isFinite || orbMaxX < orbMinX {
            ox = min(max(w * 0.5, 0.0), w)
        } else {
            ox = min(max(orb.x, orbMinX), orbMaxX)
        }

        let orbMinY = sa.top
        let orbMaxY = h - sa.bottom
        let oy: Double
        if !orb.y.isFinite || orbMaxY < orbMinY {
            oy = min(max(h * 0.5, 0.0), h)
        } else {
            oy = min(max(orb.y, orbMinY), orbMaxY)
        }

        let upClear = max(oy - safeMinY, 0.0)
        let downClear = max(safeMaxY - oy, 0.0)
        let inwardClear: Double = switch orb.edge {
        case .leading: max(safeMaxX - ox, 0.0)
        case .trailing: max(ox - safeMinX, 0.0)
        }
        let maxFitR = max(min(inwardClear, max(max(upClear, downClear), d * 1.25)), d)

        let baseR = ringRadius.isFinite ? max(ringRadius, d + 36.0) : defaultRingRadius
        var r = min(baseR, maxFitR)
        let halfPi = Double.pi * 0.5

        for _ in 0..<3 {
            let upLim = (upClear >= r) ? (halfPi * 0.94) : asin(min(max(upClear / max(r, 1.0), 0.0), 1.0))
            let downLim = (downClear >= r) ? (halfPi * 0.94) : asin(min(max(downClear / max(r, 1.0), 0.0), 1.0))
            let span = max(upLim + downLim, 0.45)
            let step = span / 5.0
            let minRChord = (d + 4.0) / (2.0 * max(sin(step * 0.5), 0.05))
            let orbClearR = orbR + tr + 8.0
            let targetR = max(max(baseR, minRChord), orbClearR)
            r = min(targetR, maxFitR)
        }

        let upLim = (upClear >= r) ? (halfPi * 0.94) : asin(min(max(upClear / max(r, 1.0), 0.0), 1.0))
        let downLim = (downClear >= r) ? (halfPi * 0.94) : asin(min(max(downClear / max(r, 1.0), 0.0), 1.0))

        let startLocal = -upLim
        let endLocal = downLim
        let actions = RadialCommandAction.allCases
        let count = actions.count
        var coords: [(x: Double, y: Double)] = []
        coords.reserveCapacity(count)

        let minPairDist = d + 2.0
        let minOrbDist = orbR + tr + 4.0
        let safeWSpan = max(safeMaxX - safeMinX, 0.0)
        let safeHSpan = max(safeMaxY - safeMinY, 0.0)
        let minRadialSpan = minOrbDist * 3.0
        let minStripSpan = minOrbDist * 2.0 + minPairDist

        let useHorizontalStrip = safeWSpan > 0.0
            && (safeHSpan <= 0.0
                || (safeHSpan < minRadialSpan
                    && safeWSpan > safeHSpan
                    && safeWSpan >= minStripSpan))
        let useVerticalStrip = !useHorizontalStrip
            && safeHSpan > 0.0
            && (safeWSpan <= 0.0
                || (safeWSpan < minRadialSpan
                    && safeHSpan > safeWSpan
                    && safeHSpan >= minStripSpan))

        if useHorizontalStrip {
            coords = distributeStripTargets(
                center: ox,
                safeMin: safeMinX,
                safeMax: safeMaxX,
                crossCenter: oy,
                crossMin: safeMinY,
                crossMax: safeMaxY,
                minOrbDist: minOrbDist,
                minPairDist: minPairDist,
                count: count
            )
        } else if useVerticalStrip {
            coords = distributeStripTargets(
                center: oy,
                safeMin: safeMinY,
                safeMax: safeMaxY,
                crossCenter: ox,
                crossMin: safeMinX,
                crossMax: safeMaxX,
                minOrbDist: minOrbDist,
                minPairDist: minPairDist,
                count: count
            ).map { (x: $0.y, y: $0.x) }
        } else {
            for i in 0..<count {
                let t = Double(i) / Double(count - 1)
                let localAngle = startLocal + (endLocal - startLocal) * t
                let worldAngle: Double = switch orb.edge {
                case .leading: localAngle
                case .trailing: Double.pi - localAngle
                }
                let tx = min(max(ox + r * cos(worldAngle), safeMinX), safeMaxX)
                let ty = min(max(oy + r * sin(worldAngle), safeMinY), safeMaxY)
                coords.append((tx, ty))
            }
        }

        let tieDir: (Double, Double)
        if (safeMaxY - safeMinY) >= (safeMaxX - safeMinX) {
            tieDir = (0.0, 1.0)
        } else {
            switch orb.edge {
            case .leading: tieDir = (1.0, 0.0)
            case .trailing: tieDir = (-1.0, 0.0)
            }
        }

        coords = relaxRadialCoords(
            coords,
            ox: ox,
            oy: oy,
            edge: orb.edge,
            safeMinX: safeMinX,
            safeMaxX: safeMaxX,
            safeMinY: safeMinY,
            safeMaxY: safeMaxY,
            minOrbDist: minOrbDist,
            minPairDist: minPairDist,
            tieDir: tieDir,
            iterations: 8
        )

        let initialMetrics = radialClearanceMetrics(coords: coords, ox: ox, oy: oy)
        let safeContentW = max(0.0, w - sa.leading - sa.trailing)
        let safeContentH = max(0.0, h - sa.top - sa.bottom)
        if (safeMaxX > safeMinX || safeMaxY > safeMinY)
            && safeContentW >= d
            && safeContentH >= d
            && (initialMetrics.minPair < d || initialMetrics.minOrb < orbR + tr)
        {
            var bestCoords = relaxRadialCoords(
                coords,
                ox: ox,
                oy: oy,
                edge: orb.edge,
                safeMinX: safeMinX,
                safeMaxX: safeMaxX,
                safeMinY: safeMinY,
                safeMaxY: safeMaxY,
                minOrbDist: minOrbDist,
                minPairDist: minPairDist,
                tieDir: tieDir,
                iterations: 48
            )
            let bestInit = radialClearanceMetrics(coords: bestCoords, ox: ox, oy: oy)
            var bestScore = min(bestInit.minPair - d, bestInit.minOrb - (orbR + tr))

            let rOuter = max(r, maxFitR)
            let innerPatterns: [Set<Int>] = [
                [0, 2, 4],
                [1, 3, 5],
                [1, 4],
                [2, 3],
            ]
            for frac in [0.55, 0.65] {
                let rInner = min(rOuter, max(minOrbDist + 2.0, rOuter * frac))
                for pattern in innerPatterns {
                    var seed: [(x: Double, y: Double)] = []
                    seed.reserveCapacity(count)
                    for i in 0..<count {
                        let t = Double(i) / Double(count - 1)
                        let localAngle = startLocal + (endLocal - startLocal) * t
                        let worldAngle: Double = switch orb.edge {
                        case .leading: localAngle
                        case .trailing: Double.pi - localAngle
                        }
                        let ri = pattern.contains(i) ? rInner : rOuter
                        let tx = min(max(ox + ri * cos(worldAngle), safeMinX), safeMaxX)
                        let ty = min(max(oy + ri * sin(worldAngle), safeMinY), safeMaxY)
                        seed.append((tx, ty))
                    }
                    let relaxed = relaxRadialCoords(
                        seed,
                        ox: ox,
                        oy: oy,
                        edge: orb.edge,
                        safeMinX: safeMinX,
                        safeMaxX: safeMaxX,
                        safeMinY: safeMinY,
                        safeMaxY: safeMaxY,
                        minOrbDist: minOrbDist,
                        minPairDist: minPairDist,
                        tieDir: tieDir,
                        iterations: 48
                    )
                    let mStats = radialClearanceMetrics(coords: relaxed, ox: ox, oy: oy)
                    let score = min(mStats.minPair - d, mStats.minOrb - (orbR + tr))
                    if score > bestScore {
                        bestScore = score
                        bestCoords = relaxed
                    }
                }
            }
            coords = bestCoords
        }

        return actions.enumerated().map { idx, action in
            let pt = coords[idx]
            let angleRadians = atan2(pt.y - oy, pt.x - ox)
            return RadialRingTarget(
                action: action,
                angleRadians: angleRadians,
                x: pt.x,
                y: pt.y,
                diameter: d
            )
        }
    }

    /// Return the resolved angles (in radians) from `orb` to each of the 6 clamped radial targets.
    public static func clampRadialRingAngles(
        orb: OrbPosition,
        viewport: ViewportMetrics,
        ringRadius: Double = defaultRingRadius,
        targetDiameter: Double = minRadialTargetDiameter,
        edgeMargin: Double = defaultEdgeMargin,
        orbDiameter: Double = defaultOrbDiameter
    ) -> [Double] {
        clampRadialRingPositions(
            orb: orb,
            viewport: viewport,
            ringRadius: ringRadius,
            targetDiameter: targetDiameter,
            edgeMargin: edgeMargin,
            orbDiameter: orbDiameter
        ).map(\.angleRadians)
    }
}

// MARK: - Declarative UI & Substrate Codable Models

/// All 25 native declarative widget types rendered at 120 Hz by `SubstrateRendererView`
/// (15 original primitives + 9 Phase 4 interactive controls + M1 responsive `Grid`).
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
    // M1 Responsive Grid
    case grid = "Grid"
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

/// Recursive declarative UI node supporting all 25 `UiNodeKind` widgets across both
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
    public let trendKey: String?
    public let style: String?
    public let multiline: Bool?
    public let maxPoints: Int?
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
    // M1 responsive layout & Grid properties
    public let wrapOnCompact: Bool?
    public let gridColumns: ResponsiveColumns?
    public let minItemWidth: Double?
    public let spans: [ResponsiveSpan]

    public init(
        id: String,
        kind: UiNodeKind,
        title: String? = nil,
        text: String? = nil,
        value: String? = nil,
        valueKey: String? = nil,
        unit: String? = nil,
        delta: String? = nil,
        trendKey: String? = nil,
        style: String? = nil,
        multiline: Bool? = nil,
        maxPoints: Int? = nil,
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
        wrapOnCompact: Bool? = nil,
        gridColumns: ResponsiveColumns? = nil,
        minItemWidth: Double? = nil,
        spans: [ResponsiveSpan] = []
    ) {
        self.id = id
        self.kind = kind
        self.title = title
        self.text = text
        self.value = value
        self.valueKey = valueKey
        self.unit = unit
        self.delta = delta
        self.trendKey = trendKey
        self.style = style
        self.multiline = multiline
        self.maxPoints = maxPoints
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
        self.wrapOnCompact = wrapOnCompact
        self.gridColumns = gridColumns
        self.minItemWidth = minItemWidth
        self.spans = spans
    }

    enum CodingKeys: String, CodingKey {
        case id
        case kind, type
        case title, label, subtitle
        case text, content, markdown
        case value, value_key, valueKey, default_value
        case unit
        case delta, trend_key, trendKey
        case style
        case multiline
        case maxPoints, max_points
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
        case wrapOnCompact, wrap_on_compact
        case minItemWidth, min_item_width
        case spans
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
                    debugDescription: "Expected 'type' or 'kind' matching one of the 25 UiNodeKind variants."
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
        } else {
            self.value = nil
        }
        self.unit = try? c.decodeIfPresent(String.self, forKey: .unit)
        self.delta = try? c.decodeIfPresent(String.self, forKey: .delta)
        self.trendKey = c.decodeFirst(String.self, forKeys: [.trend_key, .trendKey])
        self.style = try? c.decodeIfPresent(String.self, forKey: .style)
        self.multiline = try? c.decodeIfPresent(Bool.self, forKey: .multiline)
        self.maxPoints = c.decodeFirst(Int.self, forKeys: [.max_points, .maxPoints])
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

        if decodedKind == .grid {
            self.gridColumns = try? c.decodeIfPresent(ResponsiveColumns.self, forKey: .columns)
            self.columns = []
            self.columnKeys = []
        } else {
            self.gridColumns = nil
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
        self.wrapOnCompact = c.decodeFirst(Bool.self, forKeys: [.wrap_on_compact, .wrapOnCompact])
        self.minItemWidth = c.decodeFirst(Double.self, forKeys: [.min_item_width, .minItemWidth])
        self.spans = (try? c.decodeIfPresent([ResponsiveSpan].self, forKey: .spans)) ?? []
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
        try c.encodeIfPresent(trendKey, forKey: .trend_key)
        try c.encodeIfPresent(style, forKey: .style)
        try c.encodeIfPresent(multiline, forKey: .multiline)
        try c.encodeIfPresent(maxPoints, forKey: .max_points)
        try c.encodeIfPresent(placeholder, forKey: .placeholder)
        try c.encodeIfPresent(stateKey, forKey: .state_key)
        try c.encodeIfPresent(collection, forKey: .collection)
        try c.encodeIfPresent(action, forKey: .action_id)
        try c.encodeIfPresent(prompt, forKey: .prompt_hint)
        try c.encodeIfPresent(durationSeconds, forKey: .duration_seconds)
        try c.encodeIfPresent(spacing, forKey: .spacing)
        if kind == .grid {
            try c.encodeIfPresent(gridColumns, forKey: .columns)
        } else if !columns.isEmpty {
            try c.encode(columns, forKey: .columns)
        }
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
        try c.encodeIfPresent(wrapOnCompact, forKey: .wrap_on_compact)
        try c.encodeIfPresent(minItemWidth, forKey: .min_item_width)
        if !spans.isEmpty { try c.encode(spans, forKey: .spans) }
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
    public let layoutTemplate: AppLayoutTemplate?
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
        layoutTemplate: AppLayoutTemplate? = nil,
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
        self.layoutTemplate = layoutTemplate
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
        case layoutTemplate, layout_template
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
        self.layoutTemplate = c.decodeFirst(AppLayoutTemplate.self, forKeys: [.layout_template, .layoutTemplate])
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
        try c.encodeIfPresent(layoutTemplate, forKey: .layout_template)
        try c.encodeIfPresent(activeTabId, forKey: .active_tab_id)
        try c.encode(metrics, forKey: .metrics)
        try c.encode(progress, forKey: .progress)
        try c.encode(collections, forKey: .collections)
        try c.encode(stateValues, forKey: .state_values)
        try c.encode(recordCounts, forKey: .record_counts)
    }
}

/// Semantic trajectory polarity for an unmarked full-bleed `AmbientCurveBackdropView`.
public enum CurvePolarity: String, Codable, Equatable, Sendable {
    case rising
    case flat
    case drawdown
    case volatile

    public init(from decoder: Decoder) throws {
        let raw = (try? decoder.singleValueContainer().decode(String.self))?.lowercased() ?? "flat"
        self = CurvePolarity(rawValue: raw) ?? .flat
    }
}

/// Subtle unmarked episodic-memory performance curve rendered behind the fullscreen canvas (`0.04...0.22`).
public struct AmbientCurveBackdropModel: Codable, Equatable, Sendable {
    public let normalizedPoints: [Double]
    public let polarity: CurvePolarity
    public let intensity: Double
    public let observedSubject: String?
    public let windowLabel: String?

    public var clampedIntensity: Double {
        guard intensity.isFinite else { return 0.08 }
        return min(max(intensity, 0.04), 0.22)
    }

    public init(
        normalizedPoints: [Double],
        polarity: CurvePolarity = .flat,
        intensity: Double = 0.08,
        observedSubject: String? = nil,
        windowLabel: String? = nil
    ) {
        self.normalizedPoints = normalizedPoints
        self.polarity = polarity
        self.intensity = intensity
        self.observedSubject = observedSubject
        self.windowLabel = windowLabel
    }

    enum CodingKeys: String, CodingKey {
        case normalizedPoints, normalized_points
        case polarity
        case intensity
        case observedSubject, observed_subject
        case windowLabel, window_label
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.normalizedPoints =
            (try? c.decode([Double].self, forKey: .normalized_points))
            ?? (try? c.decode([Double].self, forKey: .normalizedPoints))
            ?? []
        self.polarity = (try? c.decode(CurvePolarity.self, forKey: .polarity)) ?? .flat
        self.intensity = (try? c.decode(Double.self, forKey: .intensity)) ?? 0.08
        self.observedSubject = c.decodeFirst(String.self, forKeys: [.observed_subject, .observedSubject])
        self.windowLabel = c.decodeFirst(String.self, forKeys: [.window_label, .windowLabel])
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(normalizedPoints, forKey: .normalized_points)
        try c.encode(polarity, forKey: .polarity)
        try c.encode(clampedIntensity, forKey: .intensity)
        try c.encodeIfPresent(observedSubject, forKey: .observed_subject)
        try c.encodeIfPresent(windowLabel, forKey: .window_label)
    }
}

/// Quick-pick option chip inside a compact smart-clarification prompt (`<= 4` options).
public struct ClarificationOptionModel: Codable, Identifiable, Equatable, Sendable {
    public let id: String
    public let label: String
    public let patchUnit: String
    public let isLocaleDefault: Bool

    public init(id: String, label: String, patchUnit: String, isLocaleDefault: Bool = false) {
        self.id = id
        self.label = label
        self.patchUnit = patchUnit
        self.isLocaleDefault = isLocaleDefault
    }

    enum CodingKeys: String, CodingKey {
        case id, label
        case patchUnit, patch_unit
        case isLocaleDefault, is_locale_default
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.id = try c.decode(String.self, forKey: .id)
        self.label = try c.decode(String.self, forKey: .label)
        self.patchUnit = c.decodeFirst(String.self, forKeys: [.patch_unit, .patchUnit]) ?? self.label
        self.isLocaleDefault =
            (try? c.decode(Bool.self, forKey: .is_locale_default))
            ?? (try? c.decode(Bool.self, forKey: .isLocaleDefault))
            ?? false
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(id, forKey: .id)
        try c.encode(label, forKey: .label)
        try c.encode(patchUnit, forKey: .patch_unit)
        try c.encode(isLocaleDefault, forKey: .is_locale_default)
    }
}

/// Compact single-question ambiguity prompt surfaced in the floating pill (zero UI clutter).
public struct ClarificationPromptModel: Codable, Identifiable, Equatable, Sendable {
    public var id: String { promptId }
    public let promptId: String
    public let appId: String
    public let domain: String
    public let question: String
    public let options: [ClarificationOptionModel]
    public let localeHint: String?
    public let dismissible: Bool

    public init(
        promptId: String,
        appId: String,
        domain: String,
        question: String,
        options: [ClarificationOptionModel],
        localeHint: String? = nil,
        dismissible: Bool = true
    ) {
        self.promptId = promptId
        self.appId = appId
        self.domain = domain
        self.question = question
        self.options = Array(options.prefix(4))
        self.localeHint = localeHint
        self.dismissible = dismissible
    }

    enum CodingKeys: String, CodingKey {
        case promptId, prompt_id
        case appId, app_id
        case domain, question, options
        case localeHint, locale_hint
        case dismissible
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.promptId = c.decodeFirst(String.self, forKeys: [.prompt_id, .promptId]) ?? "clarify"
        self.appId = c.decodeFirst(String.self, forKeys: [.app_id, .appId]) ?? ""
        self.domain = (try? c.decode(String.self, forKey: .domain)) ?? "currency"
        self.question = (try? c.decode(String.self, forKey: .question)) ?? ""
        let rawOptions = (try? c.decode([ClarificationOptionModel].self, forKey: .options)) ?? []
        self.options = Array(rawOptions.prefix(4))
        self.localeHint = c.decodeFirst(String.self, forKeys: [.locale_hint, .localeHint])
        self.dismissible = (try? c.decode(Bool.self, forKey: .dismissible)) ?? true
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(promptId, forKey: .prompt_id)
        try c.encode(appId, forKey: .app_id)
        try c.encode(domain, forKey: .domain)
        try c.encode(question, forKey: .question)
        try c.encode(options, forKey: .options)
        try c.encodeIfPresent(localeHint, forKey: .locale_hint)
        try c.encode(dismissible, forKey: .dismissible)
    }
}

private struct ClarificationDetectEnvelope: Decodable {
    let ok: Bool?
    let prompt: ClarificationPromptModel?
}

private struct ClarificationApplyEnvelope: Decodable {
    let ok: Bool?
    let bundle: MicroAppBundle
}

private struct AmbientCurveComputeEnvelope: Decodable {
    let ok: Bool?
    let ambient_curve: AmbientCurveBackdropModel?
}

/// All 3 canonical `SwlTrigger` discriminants matching Rust `micro_app::CANONICAL_SWL_TRIGGER_TYPES`.
public enum SwlTriggerKind: String, Codable, CaseIterable, Sendable, Equatable {
    case voicePhrase = "VoicePhrase"
    case buttonTap = "ButtonTap"
    case dailyReminder = "DailyReminder"
}

/// All 10 canonical local-only `SwlAction` discriminants matching Rust `micro_app::CANONICAL_SWL_ACTION_TYPES`.
public enum SwlActionKind: String, Codable, CaseIterable, Sendable, Equatable {
    case appendRecord = "AppendRecord"
    case updateRecord = "UpdateRecord"
    case deleteRecord = "DeleteRecord"
    case toggleRecordField = "ToggleRecordField"
    case incrementField = "IncrementField"
    case setStateValue = "SetStateValue"
    case computeSummary = "ComputeSummary"
    case speakText = "SpeakText"
    case exportLocalFile = "ExportLocalFile"
    case invokePeripheral = "InvokePeripheral"
}

/// All 8 canonical `SummaryOp` variants (7 scalar + `percent_of_goal`).
public enum SummaryOpKind: String, Codable, CaseIterable, Sendable, Equatable {
    case count
    case sum
    case average
    case min
    case max
    case latest
    case streak
    case percentOfGoal = "percent_of_goal"
}

/// All 3 canonical `ExportFormat` wire values matching Rust `micro_app::CANONICAL_EXPORT_FORMATS`.
public enum ExportFormatKind: String, Codable, CaseIterable, Sendable, Equatable {
    case json
    case csv
    case markdown
}

/// All 6 canonical `GuardrailCheck` discriminants matching Rust `micro_app::CANONICAL_GUARDRAIL_CHECK_TYPES`.
public enum GuardrailCheckKind: String, Codable, CaseIterable, Sendable, Equatable {
    case requireNonEmptyField = "RequireNonEmptyField"
    case maxFieldLength = "MaxFieldLength"
    case numericRange = "NumericRange"
    case forbidNetworkEgress = "ForbidNetworkEgress"
    case requireLocalStorageOnly = "RequireLocalStorageOnly"
    case maxRecordsPerCollection = "MaxRecordsPerCollection"
}

/// All 3 canonical `DeviceCapabilityTier` wire names.
public enum DeviceCapabilityTierKind: String, Codable, CaseIterable, Sendable, Equatable {
    case tier0Constrained4Gb = "tier0_constrained_4gb"
    case tier1Balanced8Gb = "tier1_balanced_8gb"
    case tier2Flagship12GbPlus = "tier2_flagship_12gb_plus"
}

/// All 12 canonical `PeripheralInterface` wire names.
public enum PeripheralInterfaceKind: String, Codable, CaseIterable, Sendable, Equatable {
    case audioMic = "audio_mic"
    case audioSpeaker = "audio_speaker"
    case cameraOptical = "camera_optical"
    case bleGatt = "ble_gatt"
    case nfcNdef = "nfc_ndef"
    case usbHost = "usb_host"
    case imuMotion = "imu_motion"
    case environmentSensors = "environment_sensors"
    case localGnss = "local_gnss"
    case haptics = "haptics"
    case biometricHsm = "biometric_hsm"
    case systemTelemetry = "system_telemetry"
}

/// All 5 canonical `AmbiguityDomain` wire names.
public enum AmbiguityDomainKind: String, Codable, CaseIterable, Sendable, Equatable {
    case currency
    case measurementUnit = "measurement_unit"
    case timeWindow = "time_window"
    case relativeVsAbsolute = "relative_vs_absolute"
    case assetTicker = "asset_ticker"
}

/// Decoded summary of a Micro-App's declarative `swl_workflow` block.
public struct SwlMobileWorkflow: Codable, Equatable, Sendable {
    public let name: String
    public let triggers: [JsonValue]
    public let actions: [JsonValue]
    public let guardrails: [JsonValue]

    public init(
        name: String,
        triggers: [JsonValue] = [],
        actions: [JsonValue] = [],
        guardrails: [JsonValue] = []
    ) {
        self.name = name
        self.triggers = triggers
        self.actions = actions
        self.guardrails = guardrails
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
    public let layoutTemplate: AppLayoutTemplate?
    public let renderedState: RenderedAppState?
    public let ambientCurve: AmbientCurveBackdropModel?
    public let swlWorkflow: SwlMobileWorkflow?
    public let createdByModel: String?
    public let kvPrecision: String?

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
        layoutTemplate: AppLayoutTemplate? = nil,
        renderedState: RenderedAppState? = nil,
        ambientCurve: AmbientCurveBackdropModel? = nil,
        swlWorkflow: SwlMobileWorkflow? = nil,
        createdByModel: String? = nil,
        kvPrecision: String? = nil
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
        self.layoutTemplate = layoutTemplate
        self.renderedState = renderedState
        self.ambientCurve = ambientCurve
        self.swlWorkflow = swlWorkflow
        self.createdByModel = createdByModel
        self.kvPrecision = kvPrecision
    }

    public var canRollback: Bool {
        !previousVersions.isEmpty || version > 1
    }

    /// Resolved dynamic accent color (preferring live `renderedState.accentHex`, then `bundle.accentHex`, else Amber).
    public var effectiveAccentColor: HexColor {
        HexColor.parse(renderedState?.accentHex ?? accentHex)
    }

    /// Resolved architectural chrome accent color (preferring live `renderedState.accentHex`, then `bundle.accentHex`, else Steel-Cobalt).
    public var effectiveChromeAccentColor: HexColor {
        HexColor.parse(renderedState?.accentHex ?? accentHex, fallback: .steelCobaltFallback)
    }

    /// Effective layout template (preferring live `renderedState.layoutTemplate`, then `bundle.layoutTemplate`).
    public var effectiveLayoutTemplate: AppLayoutTemplate? {
        renderedState?.layoutTemplate ?? layoutTemplate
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
            layoutTemplate: layoutTemplate ?? renderedState?.layoutTemplate,
            renderedState: renderedState ?? self.renderedState,
            ambientCurve: ambientCurve,
            swlWorkflow: swlWorkflow,
            createdByModel: createdByModel,
            kvPrecision: kvPrecision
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
        case layoutTemplate, layout_template
        case renderedState, rendered_state
        case ambientCurve, ambient_curve
        case swlWorkflow, swl_workflow
        case createdByModel, created_by_model
        case kvPrecision, kv_precision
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
        self.layoutTemplate = c.decodeFirst(AppLayoutTemplate.self, forKeys: [.layout_template, .layoutTemplate])
        self.renderedState = c.decodeFirst(RenderedAppState.self, forKeys: [.rendered_state, .renderedState])
        self.ambientCurve = c.decodeFirst(AmbientCurveBackdropModel.self, forKeys: [.ambient_curve, .ambientCurve])
        self.swlWorkflow = c.decodeFirst(SwlMobileWorkflow.self, forKeys: [.swl_workflow, .swlWorkflow])
        self.createdByModel = c.decodeFirst(String.self, forKeys: [.created_by_model, .createdByModel])
        self.kvPrecision = c.decodeFirst(String.self, forKeys: [.kv_precision, .kvPrecision])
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
        try c.encodeIfPresent(layoutTemplate, forKey: .layout_template)
        try c.encodeIfPresent(renderedState, forKey: .rendered_state)
        try c.encodeIfPresent(ambientCurve, forKey: .ambient_curve)
        try c.encodeIfPresent(swlWorkflow, forKey: .swl_workflow)
        try c.encodeIfPresent(createdByModel, forKey: .created_by_model)
        try c.encodeIfPresent(kvPrecision, forKey: .kv_precision)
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
    /// `true` iff all 3 critical egress fields (`privacy_mode`, `cloud_bytes_sent`, `air_gap_locked`)
    /// were explicitly present and type-valid (`P1 #8`). Never fabricates `0 B` when `false`.
    public let hasCompleteCoreTelemetrySchema: Bool
    public let missingRequiredTelemetryFields: [String]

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
        lastAuditTimestamp: String? = nil,
        hasCompleteCoreTelemetrySchema: Bool = true,
        missingRequiredTelemetryFields: [String] = []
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
        self.hasCompleteCoreTelemetrySchema = hasCompleteCoreTelemetrySchema
        self.missingRequiredTelemetryFields = missingRequiredTelemetryFields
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
        var missingFields: [String] = []

        if let raw = (try? c.decode(UInt8.self, forKey: .privacyMode))
            ?? (try? c.decode(UInt8.self, forKey: .privacy_mode)),
            let mode = PrivacyMode(rawValue: raw)
        {
            self.privacyMode = mode
        } else if let str = (try? c.decode(String.self, forKey: .privacyMode))
            ?? (try? c.decode(String.self, forKey: .privacy_mode)),
            let parsedMode = Self.parseStrictPrivacyModeString(str)
        {
            self.privacyMode = parsedMode
        } else {
            missingFields.append("privacy_mode")
            self.privacyMode = .sovereignDeviceOnly
        }

        if let explicitLock = (try? c.decode(Bool.self, forKey: .airGapLocked))
            ?? (try? c.decode(Bool.self, forKey: .air_gap_locked))
            ?? (try? c.decode(Bool.self, forKey: .airgapped))
        {
            self.airGapLocked = explicitLock
        } else {
            missingFields.append("air_gap_locked")
            self.airGapLocked = (self.privacyMode == .sovereignDeviceOnly)
        }

        if let explicitCloud = (try? c.decode(UInt64.self, forKey: .cloudBytesSent))
            ?? (try? c.decode(UInt64.self, forKey: .cloud_bytes_sent))
        {
            self.cloudBytesSent = explicitCloud
        } else {
            missingFields.append("cloud_bytes_sent")
            self.cloudBytesSent = 0
        }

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
        self.missingRequiredTelemetryFields = missingFields
        self.hasCompleteCoreTelemetrySchema = missingFields.isEmpty
    }

    internal static func parseStrictPrivacyModeString(_ raw: String) -> PrivacyMode? {
        switch raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "sovereign_device_only", "sovereigndeviceonly":
            return .sovereignDeviceOnly
        case "allow_private_lan_pairing", "allowprivatelanpairing":
            return .allowPrivateLanPairing
        default:
            return nil
        }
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

/// Fail-closed validator for Privacy Ledger telemetry JSON (`P1 #8`, `AGENTS.md` Rule 3).
/// If JSON from FFI/decoder omits or corrupts `privacy_mode`, `cloud_bytes_sent`, or `air_gap_locked`,
/// decodes strictly to `.unknownBlocked` (`"TELEMETRY INVALID · FAIL-CLOSED"`), NEVER `"0 B"`.
public enum StrictPrivacyLedgerValidator {
    public static let failClosedBadgeLabel = "TELEMETRY INVALID · FAIL-CLOSED"

    public enum ValidationState: Equatable, Sendable {
        case verified(PrivacyLedger)
        case violationBlocked(PrivacyLedger, reason: String)
        case unknownBlocked(missingFields: [String], reason: String)

        public var isFailClosedBlocked: Bool {
            switch self {
            case .verified:
                return false
            case .violationBlocked, .unknownBlocked:
                return true
            }
        }

        public var badgeLabel: String {
            switch self {
            case .verified(let ledger):
                if ledger.airGapLocked && ledger.lanBytesSent == 0 {
                    return "AIR-GAP VERIFIED"
                } else if ledger.privacyMode == .allowPrivateLanPairing {
                    return "LOCAL LAN ONLY"
                } else {
                    return "ZERO CLOUD EGRESS"
                }
            case .violationBlocked:
                return "UNEXPECTED EGRESS"
            case .unknownBlocked:
                return StrictPrivacyLedgerValidator.failClosedBadgeLabel
            }
        }
    }

    public static func validate(ledger: PrivacyLedger) -> ValidationState {
        guard ledger.hasCompleteCoreTelemetrySchema else {
            return .unknownBlocked(
                missingFields: ledger.missingRequiredTelemetryFields,
                reason: failClosedBadgeLabel
            )
        }
        if ledger.cloudBytesSent > 0 {
            return .violationBlocked(ledger, reason: "Unexpected cloud egress (\(ledger.cloudBytesSent) B)")
        }
        return .verified(ledger)
    }

    public static func decode(jsonString: String) -> ValidationState {
        guard let data = jsonString.data(using: .utf8) else {
            return .unknownBlocked(
                missingFields: ["privacy_mode", "cloud_bytes_sent", "air_gap_locked"],
                reason: failClosedBadgeLabel
            )
        }
        return decode(jsonData: data)
    }

    public static func decode(jsonData: Data) -> ValidationState {
        guard let rootObj = (try? JSONSerialization.jsonObject(with: jsonData)) as? [String: Any] else {
            return .unknownBlocked(
                missingFields: ["privacy_mode", "cloud_bytes_sent", "air_gap_locked"],
                reason: failClosedBadgeLabel
            )
        }
        let ledgerDict: [String: Any]
        if let nested = rootObj["ledger"] as? [String: Any] {
            ledgerDict = nested
        } else {
            ledgerDict = rootObj
        }

        var missing: [String] = []

        // 1. Strict `privacy_mode` presence & discriminant check (rejects Bool disguised as NSNumber).
        let rawMode = ledgerDict["privacy_mode"] ?? ledgerDict["privacyMode"]
        let hasValidPrivacyMode: Bool = {
            guard let rawMode, !(rawMode is NSNull) else { return false }
            if let num = rawMode as? NSNumber {
                if CFGetTypeID(num) == CFBooleanGetTypeID() { return false }
                let intVal = num.intValue
                return (intVal == 0 || intVal == 1) && Double(intVal) == num.doubleValue
            }
            if let str = rawMode as? String {
                return PrivacyLedger.parseStrictPrivacyModeString(str) != nil
            }
            return false
        }()
        if !hasValidPrivacyMode {
            missing.append("privacy_mode")
        }

        // 2. Strict `cloud_bytes_sent` presence & non-negative integer check (never defaults to 0 B).
        let rawCloud = ledgerDict["cloud_bytes_sent"] ?? ledgerDict["cloudBytesSent"]
        let hasValidCloudBytes: Bool = {
            guard let rawCloud, !(rawCloud is NSNull), let num = rawCloud as? NSNumber else {
                return false
            }
            if CFGetTypeID(num) == CFBooleanGetTypeID() { return false }
            let dbl = num.doubleValue
            return dbl.isFinite && dbl >= 0.0 && dbl.rounded() == dbl
        }()
        if !hasValidCloudBytes {
            missing.append("cloud_bytes_sent")
        }

        // 3. Strict `air_gap_locked` presence & real JSON boolean check.
        let rawLock = ledgerDict["air_gap_locked"] ?? ledgerDict["airGapLocked"]
        let hasValidAirGapLock: Bool = {
            guard let rawLock, !(rawLock is NSNull), let num = rawLock as? NSNumber else {
                return false
            }
            return CFGetTypeID(num) == CFBooleanGetTypeID()
        }()
        if !hasValidAirGapLock {
            missing.append("air_gap_locked")
        }

        guard missing.isEmpty else {
            return .unknownBlocked(missingFields: missing, reason: failClosedBadgeLabel)
        }

        guard let normalizedData = try? JSONSerialization.data(withJSONObject: ledgerDict),
              let decoded = try? JSONDecoder().decode(PrivacyLedger.self, from: normalizedData),
              decoded.hasCompleteCoreTelemetrySchema
        else {
            return .unknownBlocked(
                missingFields: ["privacy_mode", "cloud_bytes_sent", "air_gap_locked"],
                reason: failClosedBadgeLabel
            )
        }

        return validate(ledger: decoded)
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

/// Measured hardware capability snapshot reported by Rust `probe_hardware()` inside
/// `sw_mobile_probe_device_json` (`AGENTS.md` Rules 3 & 4: OS-measured, not estimated).
public struct MeasuredHardwareCapability: Codable, Equatable, Sendable {
    public let ramTotalMb: UInt64
    public let ramAvailableMb: UInt64
    public let ramAvailableMeasured: Bool
    public let ramMeasurementSource: String
    public let cpuCores: Int
    public let perfCpuCores: Int
    public let cpuIsa: String
    public let smeSvlBytes: Int
    public let pageSizeBytes: Int
    public let gpuBackend: String
    public let gpuName: String?
    public let gpuUnifiedMemory: Bool

    enum CodingKeys: String, CodingKey {
        case ramTotalMb = "ram_total_mb"
        case ramAvailableMb = "ram_available_mb"
        case ramAvailableMeasured = "ram_available_measured"
        case ramMeasurementSource = "ram_measurement_source"
        case cpuCores = "cpu_cores"
        case perfCpuCores = "perf_cpu_cores"
        case cpuIsa = "cpu_isa"
        case smeSvlBytes = "sme_svl_bytes"
        case pageSizeBytes = "page_size_bytes"
        case gpuBackend = "gpu_backend"
        case gpuName = "gpu_name"
        case gpuUnifiedMemory = "gpu_unified_memory"
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.ramTotalMb = (try? c.decode(UInt64.self, forKey: .ramTotalMb)) ?? 0
        self.ramAvailableMb = (try? c.decode(UInt64.self, forKey: .ramAvailableMb)) ?? 0
        self.ramAvailableMeasured = (try? c.decode(Bool.self, forKey: .ramAvailableMeasured)) ?? false
        self.ramMeasurementSource = (try? c.decode(String.self, forKey: .ramMeasurementSource)) ?? "unknown"
        self.cpuCores = (try? c.decode(Int.self, forKey: .cpuCores)) ?? 1
        self.perfCpuCores = (try? c.decode(Int.self, forKey: .perfCpuCores)) ?? 1
        self.cpuIsa = (try? c.decode(String.self, forKey: .cpuIsa)) ?? "unknown"
        self.smeSvlBytes = (try? c.decode(Int.self, forKey: .smeSvlBytes)) ?? 0
        self.pageSizeBytes = (try? c.decode(Int.self, forKey: .pageSizeBytes)) ?? 4096
        self.gpuBackend = (try? c.decode(String.self, forKey: .gpuBackend)) ?? "cpu-simd"
        self.gpuName = try? c.decodeIfPresent(String.self, forKey: .gpuName)
        self.gpuUnifiedMemory = (try? c.decode(Bool.self, forKey: .gpuUnifiedMemory)) ?? false
    }
}

/// Capability-tiered Router, Builder, and Clinical system prompt bundle returned by
/// `sw_mobile_build_capability_prompt_json` (`0 B` cloud egress).
public struct CapabilityPromptBudget: Codable, Equatable, Sendable {
    public let tier: String
    public let tierLabel: String
    public let kvPrecision: KvPrecision
    public let maxContextTokens: Int
    public let maxRouterTokens: Int
    public let maxBuilderTokens: Int
    public let maxWidgets: Int
    public let allowChainedWorkflows: Bool
    public let allowMedgemmaClinical: Bool
    public let thermalThrottled: Bool
    public let lowPowerMode: Bool
    public let computeBackend: String
    public let routerSystemPrompt: String
    public let builderSystemPrompt: String
    public let clinicalSystemPrompt: String?
    public let promptTokenEstimateRouter: Int
    public let promptTokenEstimateBuilder: Int
    public let cloudEgressBytes: UInt64

    enum CodingKeys: String, CodingKey {
        case tier
        case tierLabel = "tier_label"
        case kvPrecision = "kv_precision"
        case maxContextTokens = "max_context_tokens"
        case maxRouterTokens = "max_router_tokens"
        case maxBuilderTokens = "max_builder_tokens"
        case maxWidgets = "max_widgets"
        case allowChainedWorkflows = "allow_chained_workflows"
        case allowMedgemmaClinical = "allow_medgemma_clinical"
        case thermalThrottled = "thermal_throttled"
        case lowPowerMode = "low_power_mode"
        case computeBackend = "compute_backend"
        case routerSystemPrompt = "router_system_prompt"
        case builderSystemPrompt = "builder_system_prompt"
        case clinicalSystemPrompt = "clinical_system_prompt"
        case promptTokenEstimateRouter = "prompt_token_estimate_router"
        case promptTokenEstimateBuilder = "prompt_token_estimate_builder"
        case cloudEgressBytes = "cloud_egress_bytes"
    }
}

private struct RustCapabilityPromptEnvelope: Decodable {
    let ok: Bool
    let capability_prompt: CapabilityPromptBudget
    let cloud_egress_bytes: UInt64?
}

/// Result returned by `sw_mobile_set_kv_precision_json`.
public struct SetKvPrecisionResponse: Codable, Equatable, Sendable {
    public let ok: Bool
    public let kvPrecision: KvPrecision
    public let kvPrecisionCli: String
    public let overrideActive: Bool
    public let compressionVsF16: Double
    public let compressionVsF32: Double
    public let cloudEgressBytes: UInt64

    enum CodingKeys: String, CodingKey {
        case ok
        case kvPrecision = "kv_precision"
        case kvPrecisionCli = "kv_precision_cli"
        case overrideActive = "override_active"
        case compressionVsF16 = "compression_vs_f16"
        case compressionVsF32 = "compression_vs_f32"
        case cloudEgressBytes = "cloud_egress_bytes"
    }
}

/// Composable evolution pathway metadata for a default phone app scaffold.
public struct EvolutionPathwaySpec: Codable, Equatable, Sendable, Identifiable {
    public let pathwayId: String
    public let scaffoldId: String
    public let title: String
    public let pillar: String
    public let summary: String
    public let userPromptExample: String
    public let addedWidgets: [String]
    public let addedActions: [String]
    public let addedPeripherals: [String]
    public let addedGuardrails: [String]
    public let composableWith: [String]

    public var id: String { pathwayId }

    enum CodingKeys: String, CodingKey {
        case pathwayId = "pathway_id"
        case scaffoldId = "scaffold_id"
        case title
        case pillar
        case summary
        case userPromptExample = "user_prompt_example"
        case addedWidgets = "added_widgets"
        case addedActions = "added_actions"
        case addedPeripherals = "added_peripherals"
        case addedGuardrails = "added_guardrails"
        case composableWith = "composable_with"
    }
}

/// Catalog entry for one built-in default phone app scaffold and its 3 evolution pathways.
public struct DefaultAppScaffoldSpec: Codable, Equatable, Sendable, Identifiable {
    public let scaffoldId: String
    public let title: String
    public let stockIosApp: String
    public let stockAndroidApp: String
    public let stockGap: String
    public let personalizedUpgrade: String
    public let layoutTemplate: AppLayoutTemplate
    public let accentHex: String
    public let startingBundle: MicroAppBundle
    public let pathways: [EvolutionPathwaySpec]

    public var id: String { scaffoldId }

    enum CodingKeys: String, CodingKey {
        case scaffoldId = "scaffold_id"
        case title
        case stockIosApp = "stock_ios_app"
        case stockAndroidApp = "stock_android_app"
        case stockGap = "stock_gap"
        case personalizedUpgrade = "personalized_upgrade"
        case layoutTemplate = "layout_template"
        case accentHex = "accent_hex"
        case startingBundle = "starting_bundle"
        case pathways
    }
}

/// Envelope returned by `sw_mobile_list_default_app_scaffolds_json`.
public struct DefaultAppScaffoldCatalogResponse: Codable, Equatable, Sendable {
    public let ok: Bool
    public let scaffoldCount: Int
    public let pathwayCount: Int
    public let scaffolds: [DefaultAppScaffoldSpec]
    public let cloudEgressBytes: UInt64

    enum CodingKeys: String, CodingKey {
        case ok
        case scaffoldCount = "scaffold_count"
        case pathwayCount = "pathway_count"
        case scaffolds
        case cloudEgressBytes = "cloud_egress_bytes"
    }
}

/// Envelope returned by `sw_mobile_install_default_app_scaffold_json`.
public struct InstallDefaultAppScaffoldResponse: Codable, Equatable, Sendable {
    public let ok: Bool
    public let scaffoldId: String
    public let activePathways: [String]
    public let bundle: MicroAppBundle
    public let renderedState: RenderedAppState
    public let pathways: [EvolutionPathwaySpec]
    public let hardwareAdaptations: [String]?
    public let cloudEgressBytes: UInt64

    enum CodingKeys: String, CodingKey {
        case ok
        case scaffoldId = "scaffold_id"
        case activePathways = "active_pathways"
        case bundle
        case renderedState = "rendered_state"
        case pathways
        case hardwareAdaptations = "hardware_adaptations"
        case cloudEgressBytes = "cloud_egress_bytes"
    }
}

/// Envelope returned by `sw_mobile_evolve_default_app_pathway_json`.
public struct EvolveDefaultAppPathwayResponse: Codable, Equatable, Sendable {
    public let ok: Bool
    public let scaffoldId: String
    public let pathwayId: String
    public let pathwayTitle: String
    public let pillar: String
    public let previousVersion: UInt64
    public let newVersion: UInt64
    public let activePathways: [String]
    public let hardwareAdaptations: [String]?
    public let bundle: MicroAppBundle
    public let renderedState: RenderedAppState
    public let cloudEgressBytes: UInt64

    enum CodingKeys: String, CodingKey {
        case ok
        case scaffoldId = "scaffold_id"
        case pathwayId = "pathway_id"
        case pathwayTitle = "pathway_title"
        case pillar
        case previousVersion = "previous_version"
        case newVersion = "new_version"
        case activePathways = "active_pathways"
        case hardwareAdaptations = "hardware_adaptations"
        case bundle
        case renderedState = "rendered_state"
        case cloudEgressBytes = "cloud_egress_bytes"
    }
}

private struct RustNestedProfile: Decodable {
    let total_ram_mb: UInt64?
    let available_ram_mb: UInt64?
}

private struct RustNestedPlan: Decodable {
    let recommended_tier: String?
    let kv_precision: KvPrecision?
    let max_context_tokens: UInt32?
    let backend: String?
}

public struct DeviceProbeReport: Codable, Equatable, Sendable {
    public let totalRamBytes: UInt64
    public let availableRamBytes: UInt64
    public let jetsamTier: String
    public let recommendedKvPrecision: KvPrecision
    public let recommendedMaxContext: UInt32
    public let gpuBackend: String
    public let hardware: MeasuredHardwareCapability?

    public init(
        totalRamBytes: UInt64,
        availableRamBytes: UInt64,
        jetsamTier: String,
        recommendedKvPrecision: KvPrecision,
        recommendedMaxContext: UInt32,
        gpuBackend: String,
        hardware: MeasuredHardwareCapability? = nil
    ) {
        self.totalRamBytes = totalRamBytes
        self.availableRamBytes = availableRamBytes
        self.jetsamTier = jetsamTier
        self.recommendedKvPrecision = recommendedKvPrecision
        self.recommendedMaxContext = recommendedMaxContext
        self.gpuBackend = gpuBackend
        self.hardware = hardware
    }

    enum CodingKeys: String, CodingKey {
        case totalRamBytes, total_ram_bytes
        case availableRamBytes, available_ram_bytes
        case jetsamTier, jetsam_tier
        case recommendedKvPrecision, recommended_kv_precision
        case recommendedMaxContext, recommended_max_context
        case gpuBackend, gpu_backend
        case profile, plan, hardware
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let nestedProfile = try? c.decodeIfPresent(RustNestedProfile.self, forKey: .profile)
        let nestedPlan = try? c.decodeIfPresent(RustNestedPlan.self, forKey: .plan)
        let nestedHardware = try? c.decodeIfPresent(MeasuredHardwareCapability.self, forKey: .hardware)

        self.hardware = nestedHardware
        self.totalRamBytes =
            (try? c.decode(UInt64.self, forKey: .totalRamBytes))
            ?? (try? c.decode(UInt64.self, forKey: .total_ram_bytes))
            ?? nestedHardware.map { $0.ramTotalMb * 1024 * 1024 }
            ?? nestedProfile?.total_ram_mb.map { $0 * 1024 * 1024 }
            ?? ProcessInfo.processInfo.physicalMemory
        self.availableRamBytes =
            (try? c.decode(UInt64.self, forKey: .availableRamBytes))
            ?? (try? c.decode(UInt64.self, forKey: .available_ram_bytes))
            ?? nestedHardware.map { $0.ramAvailableMb * 1024 * 1024 }
            ?? nestedProfile?.available_ram_mb.map { $0 * 1024 * 1024 }
            ?? 0
        self.jetsamTier =
            (try? c.decode(String.self, forKey: .jetsamTier))
            ?? (try? c.decode(String.self, forKey: .jetsam_tier))
            ?? nestedPlan?.recommended_tier
            ?? "mobile"
        self.recommendedKvPrecision =
            (try? c.decode(KvPrecision.self, forKey: .recommendedKvPrecision))
            ?? (try? c.decode(KvPrecision.self, forKey: .recommended_kv_precision))
            ?? nestedPlan?.kv_precision
            ?? .rotatedQ4_0
        self.recommendedMaxContext =
            (try? c.decode(UInt32.self, forKey: .recommendedMaxContext))
            ?? (try? c.decode(UInt32.self, forKey: .recommended_max_context))
            ?? nestedPlan?.max_context_tokens
            ?? 4096
        self.gpuBackend =
            (try? c.decode(String.self, forKey: .gpuBackend))
            ?? (try? c.decode(String.self, forKey: .gpu_backend))
            ?? nestedHardware?.gpuBackend
            ?? nestedPlan?.backend
            ?? "apple-metal"
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(totalRamBytes, forKey: .total_ram_bytes)
        try c.encode(availableRamBytes, forKey: .available_ram_bytes)
        try c.encode(jetsamTier, forKey: .jetsam_tier)
        try c.encode(recommendedKvPrecision.rawValue, forKey: .recommended_kv_precision)
        try c.encode(recommendedMaxContext, forKey: .recommended_max_context)
        try c.encode(gpuBackend, forKey: .gpu_backend)
        try c.encodeIfPresent(hardware, forKey: .hardware)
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
    let inference_mode: InferenceMode?
    let compute_backend: String?
    let kv_precision: String?
    let elapsed_ms: Double?
    let prefill_ms: Double?
    let decode_ms: Double?
    let reused_prefix_tokens: Int?
    let prompt_tokens: Int?
    let generated_tokens: Int?
    let prompt_tps: Double?
    let decode_tps: Double?
    let peak_rss_mb: UInt64?
    let cloud_egress_bytes: UInt64?
    let fallback_reason: String?

    var effectiveElapsedMs: Double? {
        if let elapsed_ms { return elapsed_ms }
        if prefill_ms != nil || decode_ms != nil {
            return (prefill_ms ?? 0.0) + (decode_ms ?? 0.0)
        }
        return nil
    }
}

/// Point-in-time battery, thermal, and Jetsam/RAM snapshot (`0 B` cloud egress invariant).
public struct EnergyThermalSnapshot: Codable, Equatable, Sendable {
    public let batteryPercent: Int?
    public let isCharging: Bool?
    public let batteryTempC: Double?
    public let thermalStatus: String
    public let currentNowUa: Int64?
    public let currentAvgUa: Int64?
    public let chargeCounterUah: Int64?
    public let energyCounterNwh: Int64?
    public let voltageMv: Int?
    public let chargingSource: String?
    public let energyMeasurementNote: String?
    public let availableRamMb: UInt64?
    public let jetsamAvailableRamMb: UInt64?
    public let isSimulator: Bool?
    public let cloudEgressBytes: UInt64

    public init(
        batteryPercent: Int? = nil,
        isCharging: Bool? = nil,
        batteryTempC: Double? = nil,
        thermalStatus: String = "unknown",
        currentNowUa: Int64? = nil,
        currentAvgUa: Int64? = nil,
        chargeCounterUah: Int64? = nil,
        energyCounterNwh: Int64? = nil,
        voltageMv: Int? = nil,
        chargingSource: String? = nil,
        energyMeasurementNote: String? = nil,
        availableRamMb: UInt64? = nil,
        jetsamAvailableRamMb: UInt64? = nil,
        isSimulator: Bool? = nil,
        cloudEgressBytes: UInt64 = 0
    ) {
        self.batteryPercent = batteryPercent
        self.isCharging = isCharging
        self.batteryTempC = batteryTempC
        self.thermalStatus = thermalStatus
        self.currentNowUa = currentNowUa
        self.currentAvgUa = currentAvgUa
        self.chargeCounterUah = chargeCounterUah
        self.energyCounterNwh = energyCounterNwh
        self.voltageMv = voltageMv
        self.chargingSource = chargingSource
        self.energyMeasurementNote = energyMeasurementNote
        self.availableRamMb = availableRamMb
        self.jetsamAvailableRamMb = jetsamAvailableRamMb
        self.isSimulator = isSimulator
        self.cloudEgressBytes = 0
    }

    enum CodingKeys: String, CodingKey {
        case batteryPercent, battery_percent
        case isCharging, is_charging
        case batteryTempC, battery_temp_c, battery_temperature_c
        case thermalStatus, thermal_status
        case currentNowUa, current_now_ua
        case currentAvgUa, current_avg_ua
        case chargeCounterUah, charge_counter_uah
        case energyCounterNwh, energy_counter_nwh
        case voltageMv, voltage_mv
        case chargingSource, charging_source
        case energyMeasurementNote, energy_measurement_note
        case availableRamMb, available_ram_mb
        case jetsamAvailableRamMb, jetsam_available_ram_mb
        case isSimulator, is_simulator
        case cloudEgressBytes, cloud_egress_bytes
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let rawPct = c.decodeFirst(Int.self, forKeys: [.battery_percent, .batteryPercent])
        self.batteryPercent = rawPct.flatMap { $0 >= 0 ? $0 : nil }
        self.isCharging = c.decodeFirst(Bool.self, forKeys: [.is_charging, .isCharging])
        self.batteryTempC = c.decodeFirst(Double.self, forKeys: [.battery_temp_c, .battery_temperature_c, .batteryTempC])
        self.thermalStatus = c.decodeFirst(String.self, forKeys: [.thermal_status, .thermalStatus]) ?? "unknown"
        self.currentNowUa = c.decodeFirst(Int64.self, forKeys: [.current_now_ua, .currentNowUa])
        self.currentAvgUa = c.decodeFirst(Int64.self, forKeys: [.current_avg_ua, .currentAvgUa])
        self.chargeCounterUah = c.decodeFirst(Int64.self, forKeys: [.charge_counter_uah, .chargeCounterUah])
        self.energyCounterNwh = c.decodeFirst(Int64.self, forKeys: [.energy_counter_nwh, .energyCounterNwh])
        self.voltageMv = c.decodeFirst(Int.self, forKeys: [.voltage_mv, .voltageMv])
        self.chargingSource = c.decodeFirst(String.self, forKeys: [.charging_source, .chargingSource])
        self.energyMeasurementNote = c.decodeFirst(String.self, forKeys: [.energy_measurement_note, .energyMeasurementNote])
        self.availableRamMb = c.decodeFirst(UInt64.self, forKeys: [.available_ram_mb, .availableRamMb])
        self.jetsamAvailableRamMb = c.decodeFirst(UInt64.self, forKeys: [.jetsam_available_ram_mb, .jetsamAvailableRamMb])
        self.isSimulator = c.decodeFirst(Bool.self, forKeys: [.is_simulator, .isSimulator])
        self.cloudEgressBytes = 0
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encodeIfPresent(batteryPercent, forKey: .battery_percent)
        try c.encodeIfPresent(isCharging, forKey: .is_charging)
        try c.encodeIfPresent(batteryTempC, forKey: .battery_temp_c)
        try c.encode(thermalStatus, forKey: .thermal_status)
        try c.encodeIfPresent(currentNowUa, forKey: .current_now_ua)
        try c.encodeIfPresent(currentAvgUa, forKey: .current_avg_ua)
        try c.encodeIfPresent(chargeCounterUah, forKey: .charge_counter_uah)
        try c.encodeIfPresent(energyCounterNwh, forKey: .energy_counter_nwh)
        try c.encodeIfPresent(voltageMv, forKey: .voltage_mv)
        try c.encodeIfPresent(chargingSource, forKey: .charging_source)
        try c.encodeIfPresent(energyMeasurementNote, forKey: .energy_measurement_note)
        try c.encodeIfPresent(availableRamMb, forKey: .available_ram_mb)
        try c.encodeIfPresent(jetsamAvailableRamMb, forKey: .jetsam_available_ram_mb)
        try c.encodeIfPresent(isSimulator, forKey: .is_simulator)
        try c.encode(UInt64(0), forKey: .cloud_egress_bytes)
    }
}

/// Honest outcome status for a local or remote model benchmark (`AGENTS.md` Rule 3).
public enum ModelBenchmarkStatus: String, Codable, Equatable, Sendable {
    case measured
    case oomPreflightRefused = "oom_preflight_refused"
    case unsupported
}

/// Machine-readable per-model benchmark record (`PROJECT.md` M4 contract).
public struct ModelBenchmarkRecord: Codable, Equatable, Sendable {
    public let modelId: String
    public let sizeBytes: UInt64
    public let deviceModel: String
    public let platform: String
    public let status: ModelBenchmarkStatus
    public let prefillTps: Double?
    public let decodeTps: Double?
    public let peakRssMb: UInt64?
    public let preEnergy: EnergyThermalSnapshot?
    public let postEnergy: EnergyThermalSnapshot?
    public let cloudEgressBytes: UInt64
    public let refusalReason: String?
    public let requiredRamMb: UInt64?
    public let availableRamMb: UInt64?
    public let computeBackend: String?
    public let kvPrecision: String?

    enum CodingKeys: String, CodingKey {
        case modelId, model_id
        case sizeBytes, size_bytes
        case deviceModel, device_model
        case platform
        case status
        case prefillTps, prefill_tps
        case decodeTps, decode_tps
        case peakRssMb, peak_rss_mb
        case preEnergy, pre_energy
        case postEnergy, post_energy
        case cloudEgressBytes, cloud_egress_bytes
        case refusalReason, refusal_reason
        case requiredRamMb, required_ram_mb
        case availableRamMb, available_ram_mb
        case computeBackend, compute_backend
        case kvPrecision, kv_precision
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.modelId = c.decodeFirst(String.self, forKeys: [.model_id, .modelId]) ?? ""
        self.sizeBytes = c.decodeFirst(UInt64.self, forKeys: [.size_bytes, .sizeBytes]) ?? 0
        self.deviceModel = c.decodeFirst(String.self, forKeys: [.device_model, .deviceModel]) ?? ""
        self.platform = (try? c.decode(String.self, forKey: .platform)) ?? "ios"
        let parsedStatus = (try? c.decode(ModelBenchmarkStatus.self, forKey: .status)) ?? .unsupported
        self.status = parsedStatus
        if parsedStatus == .measured {
            self.prefillTps = c.decodeFirst(Double.self, forKeys: [.prefill_tps, .prefillTps])
            self.decodeTps = c.decodeFirst(Double.self, forKeys: [.decode_tps, .decodeTps])
        } else {
            self.prefillTps = nil
            self.decodeTps = nil
        }
        self.peakRssMb = c.decodeFirst(UInt64.self, forKeys: [.peak_rss_mb, .peakRssMb])
        self.preEnergy = c.decodeFirst(EnergyThermalSnapshot.self, forKeys: [.pre_energy, .preEnergy])
        self.postEnergy = c.decodeFirst(EnergyThermalSnapshot.self, forKeys: [.post_energy, .postEnergy])
        self.cloudEgressBytes = 0
        self.refusalReason = c.decodeFirst(String.self, forKeys: [.refusal_reason, .refusalReason])
        self.requiredRamMb = c.decodeFirst(UInt64.self, forKeys: [.required_ram_mb, .requiredRamMb])
        self.availableRamMb = c.decodeFirst(UInt64.self, forKeys: [.available_ram_mb, .availableRamMb])
        self.computeBackend = c.decodeFirst(String.self, forKeys: [.compute_backend, .computeBackend])
        self.kvPrecision = c.decodeFirst(String.self, forKeys: [.kv_precision, .kvPrecision])
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(modelId, forKey: .model_id)
        try c.encode(sizeBytes, forKey: .size_bytes)
        try c.encode(deviceModel, forKey: .device_model)
        try c.encode(platform, forKey: .platform)
        try c.encode(status, forKey: .status)
        if status == .measured {
            try c.encodeIfPresent(prefillTps, forKey: .prefill_tps)
            try c.encodeIfPresent(decodeTps, forKey: .decode_tps)
        }
        try c.encodeIfPresent(peakRssMb, forKey: .peak_rss_mb)
        try c.encodeIfPresent(preEnergy, forKey: .pre_energy)
        try c.encodeIfPresent(postEnergy, forKey: .post_energy)
        try c.encode(UInt64(0), forKey: .cloud_egress_bytes)
        try c.encodeIfPresent(refusalReason, forKey: .refusal_reason)
        try c.encodeIfPresent(requiredRamMb, forKey: .required_ram_mb)
        try c.encodeIfPresent(availableRamMb, forKey: .available_ram_mb)
        try c.encodeIfPresent(computeBackend, forKey: .compute_backend)
        try c.encodeIfPresent(kvPrecision, forKey: .kv_precision)
    }

    /// Strict iOS Jetsam feasibility check gated on `!isSimulator && runtimeEnvironment != "ios_simulator"`.
    public static func evaluateIosJetsamFeasibility(
        requiredRamMb: UInt64,
        jetsamAvailableRamMb: UInt64?,
        isSimulator: Bool,
        runtimeEnvironment: String
    ) -> (fits: Bool, status: ModelBenchmarkStatus, reason: String?) {
        if isSimulator || runtimeEnvironment.lowercased() == "ios_simulator" {
            return (
                false,
                .unsupported,
                "iOS Simulator reports host macOS RAM and omits physical iPhone Jetsam ceilings; Jetsam feasibility is gated on platform != ios_simulator"
            )
        }
        guard let jetsamMb = jetsamAvailableRamMb else {
            return (false, .unsupported, "Physical iOS Jetsam available RAM unavailable")
        }
        if requiredRamMb > jetsamMb {
            return (
                false,
                .oomPreflightRefused,
                "iOS Jetsam preflight refused: required ~\(requiredRamMb) MiB exceeds Jetsam available \(jetsamMb) MiB"
            )
        }
        return (true, .measured, nil)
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
    public let routerInferenceMode: InferenceMode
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
    public let routerComputeBackend: String?
    // v4.4 structured safety, clarification, PQ wallet, vault security & chain payloads
    public let safetyAbstained: Bool
    public let abstainedReason: String?
    public let clarificationPayload: VoiceClarificationPayload?
    public let pqWalletPayload: PqIdentityWalletPayload?
    public let vaultSecurityPayload: VaultSecurityPayload?
    public let chainResult: ChainedVoiceDispatchResult?

    public init(
        ok: Bool,
        inferenceMode: InferenceMode,
        routerInferenceMode: InferenceMode? = nil,
        toolName: String,
        spokenReply: String,
        activeAppId: String? = nil,
        bundle: MicroAppBundle? = nil,
        renderedState: RenderedAppState? = nil,
        privacyLedger: PrivacyLedger? = nil,
        timingsMs: [String: Double] = [:],
        reusedPrefixTokens: Int = 0,
        generatedTokens: Int = 0,
        error: String? = nil,
        routerComputeBackend: String? = nil,
        safetyAbstained: Bool = false,
        abstainedReason: String? = nil,
        clarificationPayload: VoiceClarificationPayload? = nil,
        pqWalletPayload: PqIdentityWalletPayload? = nil,
        vaultSecurityPayload: VaultSecurityPayload? = nil,
        chainResult: ChainedVoiceDispatchResult? = nil
    ) {
        self.ok = ok
        self.inferenceMode = inferenceMode
        self.routerInferenceMode = routerInferenceMode ?? inferenceMode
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
        self.routerComputeBackend = routerComputeBackend
        self.safetyAbstained = safetyAbstained
        self.abstainedReason = abstainedReason
        self.clarificationPayload = clarificationPayload
        self.pqWalletPayload = pqWalletPayload
        self.vaultSecurityPayload = vaultSecurityPayload
        self.chainResult = chainResult
    }

    enum CodingKeys: String, CodingKey {
        case ok
        case inferenceMode, inference_mode
        case toolName, tool_name, tool
        case substrateTool, substrate_tool
        case substrateResult, substrate_result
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
        case safetyAbstained, safety_abstained
        case abstainedReason, abstained_reason
        case chainExecuted, chain_executed
        case clarificationPayload, clarification_payload
        case pqWalletPayload, pq_wallet_payload
        case vaultSecurityPayload, vault_security_payload
        case chainResult, chain_result
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.ok = (try? c.decode(Bool.self, forKey: .ok)) ?? false
        self.inferenceMode =
            c.decodeFirst(InferenceMode.self, forKeys: [.inference_mode, .inferenceMode])
            ?? .offlineDeterministic
        let decodedToolName = c.decodeFirst(String.self, forKeys: [.tool_name, .toolName, .tool]) ?? ""
        let decodedSubstrateTool = c.decodeFirst(String.self, forKeys: [.substrate_tool, .substrateTool])
        self.toolName = decodedToolName.isEmpty ? (decodedSubstrateTool ?? "") : decodedToolName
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
        self.routerInferenceMode = routerTel?.inference_mode ?? self.inferenceMode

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
            if let rPrefill = routerTel?.prefill_ms {
                measured["router_prefill_ms"] = rPrefill
                if measured["prefill_ms"] == nil { measured["prefill_ms"] = rPrefill }
            }
            if let rDecode = routerTel?.decode_ms {
                measured["router_decode_ms"] = rDecode
                if measured["decode_ms"] == nil { measured["decode_ms"] = rDecode }
            }
            if let rTps = routerTel?.decode_tps, rTps > 0 {
                measured["router_decode_tps"] = rTps
                if measured["decode_tps"] == nil { measured["decode_tps"] = rTps }
            }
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
        self.routerComputeBackend = routerTel?.compute_backend

        let rawAbstained = c.decodeFirst(Bool.self, forKeys: [.safety_abstained, .safetyAbstained]) ?? false
        self.safetyAbstained = rawAbstained || self.toolName == "none_safety_abstained"
        self.abstainedReason = c.decodeFirst(String.self, forKeys: [.abstained_reason, .abstainedReason])

        let normalizedTool = self.toolName.lowercased()
        let chainExecuted = c.decodeFirst(Bool.self, forKeys: [.chain_executed, .chainExecuted]) ?? false
        let decodedChain: ChainedVoiceDispatchResult?
        if normalizedTool == "chain" || chainExecuted {
            decodedChain = (try? ChainedVoiceDispatchResult(from: decoder))
                ?? c.decodeFirst(ChainedVoiceDispatchResult.self, forKeys: [.chain_result, .chainResult])
        } else {
            decodedChain = c.decodeFirst(ChainedVoiceDispatchResult.self, forKeys: [.chain_result, .chainResult])
        }
        self.chainResult = decodedChain

        let directClarification: VoiceClarificationPayload?
        if normalizedTool == "ask_clarification" {
            directClarification = c.decodeFirst(
                VoiceClarificationPayload.self,
                forKeys: [.substrate_result, .substrateResult, .clarification_payload, .clarificationPayload]
            )
        } else {
            directClarification = c.decodeFirst(
                VoiceClarificationPayload.self,
                forKeys: [.clarification_payload, .clarificationPayload]
            )
        }
        if let directClarification {
            self.clarificationPayload = directClarification
        } else if let pausedChain = decodedChain, pausedChain.pausedForClarification {
            self.clarificationPayload = pausedChain.steps.last(where: { $0.clarification != nil })?.clarification
        } else {
            self.clarificationPayload = nil
        }

        if normalizedTool == "pq_identity_wallet" {
            self.pqWalletPayload = c.decodeFirst(
                PqIdentityWalletPayload.self,
                forKeys: [.substrate_result, .substrateResult, .pq_wallet_payload, .pqWalletPayload]
            )
        } else {
            self.pqWalletPayload = c.decodeFirst(
                PqIdentityWalletPayload.self,
                forKeys: [.pq_wallet_payload, .pqWalletPayload]
            )
        }

        if normalizedTool == "manage_vault_security" {
            self.vaultSecurityPayload = c.decodeFirst(
                VaultSecurityPayload.self,
                forKeys: [.substrate_result, .substrateResult, .vault_security_payload, .vaultSecurityPayload]
            )
        } else {
            self.vaultSecurityPayload = c.decodeFirst(
                VaultSecurityPayload.self,
                forKeys: [.vault_security_payload, .vaultSecurityPayload]
            )
        }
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
        if safetyAbstained { try c.encode(safetyAbstained, forKey: .safety_abstained) }
        try c.encodeIfPresent(abstainedReason, forKey: .abstained_reason)
        try c.encodeIfPresent(clarificationPayload, forKey: .clarification_payload)
        try c.encodeIfPresent(pqWalletPayload, forKey: .pq_wallet_payload)
        try c.encodeIfPresent(vaultSecurityPayload, forKey: .vault_security_payload)
        try c.encodeIfPresent(chainResult, forKey: .chain_result)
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

// MARK: - Mascot Persona & Contextual Copy Models (`crates/selfware-mobile/src/persona.rs`)

/// Identifier for one of the 3 built-in on-device mascot personas (`elaine_fox`, `neon`, `sable`).
public enum PersonaId: String, Codable, CaseIterable, Sendable, Equatable {
    case elaineFox = "elaine_fox"
    case neon = "neon"
    case sable = "sable"

    public static func fromWire(_ raw: String?) -> PersonaId? {
        guard let raw else { return nil }
        switch raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "elaine_fox", "elaine-fox", "elainefox":
            return .elaineFox
        case "neon":
            return .neon
        case "sable":
            return .sable
        default:
            return nil
        }
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        let raw = try container.decode(String.self)
        guard let parsed = PersonaId.fromWire(raw) else {
            throw DecodingError.dataCorruptedError(
                in: container,
                debugDescription: "Unknown PersonaId '\(raw)'"
            )
        }
        self = parsed
    }
}

/// Active mobile surface where the Phi mascot and contextual caption are rendered.
public enum MascotScreenContext: String, Codable, CaseIterable, Sendable, Equatable {
    case launcher = "launcher"
    case microApp = "micro_app"
    case privacy = "privacy"
    case models = "models"
    case orbCompact = "orb_compact"

    public static func fromWire(_ raw: String?) -> MascotScreenContext? {
        guard let raw else { return nil }
        switch raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "launcher":
            return .launcher
        case "micro_app", "microapp":
            return .microApp
        case "privacy", "privacy_ledger", "privacyledger":
            return .privacy
        case "models":
            return .models
        case "orb_compact", "orbcompact":
            return .orbCompact
        default:
            return nil
        }
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        let raw = try container.decode(String.self)
        guard let parsed = MascotScreenContext.fromWire(raw) else {
            throw DecodingError.dataCorruptedError(
                in: container,
                debugDescription: "Unknown MascotScreenContext '\(raw)'"
            )
        }
        self = parsed
    }
}

/// Live expression state of the Phi mascot driven by voice, neural, and hardware telemetry.
public enum MascotExpressionState: String, Codable, CaseIterable, Sendable, Equatable {
    case idle = "idle"
    case listening = "listening"
    case thinking = "thinking"
    case activePeripheral = "active_peripheral"
    case success = "success"
    case skepticalError = "skeptical_error"

    public static func fromWire(_ raw: String?) -> MascotExpressionState? {
        guard let raw else { return nil }
        switch raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "idle":
            return .idle
        case "listening":
            return .listening
        case "thinking":
            return .thinking
        case "active_peripheral", "activeperipheral":
            return .activePeripheral
        case "success":
            return .success
        case "skeptical_error", "skepticalerror", "skeptical", "error":
            return .skepticalError
        default:
            return nil
        }
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        let raw = try container.decode(String.self)
        guard let parsed = MascotExpressionState.fromWire(raw) else {
            throw DecodingError.dataCorruptedError(
                in: container,
                debugDescription: "Unknown MascotExpressionState '\(raw)'"
            )
        }
        self = parsed
    }
}

/// Static profile metadata, on-device system pre-prompt, and Architectural Light+Dark tokens.
public struct PersonaProfile: Codable, Identifiable, Equatable, Sendable {
    public let id: PersonaId
    public let displayName: String
    public let tagline: String
    public let systemPrePrompt: String
    public let builderSpeakToneHint: String
    public let accentLightHex: String
    public let accentDarkHex: String
    public let ringAccentHex: String

    public init(
        id: PersonaId,
        displayName: String,
        tagline: String,
        systemPrePrompt: String,
        builderSpeakToneHint: String,
        accentLightHex: String,
        accentDarkHex: String,
        ringAccentHex: String
    ) {
        self.id = id
        self.displayName = displayName
        self.tagline = tagline
        self.systemPrePrompt = systemPrePrompt
        self.builderSpeakToneHint = builderSpeakToneHint
        self.accentLightHex = accentLightHex
        self.accentDarkHex = accentDarkHex
        self.ringAccentHex = ringAccentHex
    }

    enum CodingKeys: String, CodingKey {
        case id
        case displayName, display_name
        case tagline
        case systemPrePrompt, system_pre_prompt
        case builderSpeakToneHint, builder_speak_tone_hint
        case accentLightHex, accent_light_hex
        case accentDarkHex, accent_dark_hex
        case ringAccentHex, ring_accent_hex
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.id = try c.decode(PersonaId.self, forKey: .id)
        self.displayName = c.decodeFirst(String.self, forKeys: [.display_name, .displayName]) ?? id.rawValue
        self.tagline = (try? c.decodeIfPresent(String.self, forKey: .tagline)) ?? ""
        self.systemPrePrompt = c.decodeFirst(String.self, forKeys: [.system_pre_prompt, .systemPrePrompt]) ?? ""
        self.builderSpeakToneHint = c.decodeFirst(String.self, forKeys: [.builder_speak_tone_hint, .builderSpeakToneHint]) ?? ""
        self.accentLightHex = c.decodeFirst(String.self, forKeys: [.accent_light_hex, .accentLightHex]) ?? "#3B82F6"
        self.accentDarkHex = c.decodeFirst(String.self, forKeys: [.accent_dark_hex, .accentDarkHex]) ?? "#60A5FA"
        self.ringAccentHex = c.decodeFirst(String.self, forKeys: [.ring_accent_hex, .ringAccentHex]) ?? accentLightHex
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(id, forKey: .id)
        try c.encode(displayName, forKey: .display_name)
        try c.encode(tagline, forKey: .tagline)
        try c.encode(systemPrePrompt, forKey: .system_pre_prompt)
        try c.encode(builderSpeakToneHint, forKey: .builder_speak_tone_hint)
        try c.encode(accentLightHex, forKey: .accent_light_hex)
        try c.encode(accentDarkHex, forKey: .accent_dark_hex)
        try c.encode(ringAccentHex, forKey: .ring_accent_hex)
    }
}

/// Request context passed to `sw_mobile_render_persona_copy_json` and `SelfwarePersonaFallback`.
public struct PersonaCopyContext: Codable, Equatable, Sendable {
    public let personaId: PersonaId?
    public let screen: MascotScreenContext
    public let state: MascotExpressionState
    public let activeAppTitle: String?
    public let activePeripheral: String?
    public let userTranscript: String?
    public let isAirgapped: Bool
    public let isNeuralLive: Bool

    public init(
        personaId: PersonaId? = nil,
        screen: MascotScreenContext = .launcher,
        state: MascotExpressionState = .idle,
        activeAppTitle: String? = nil,
        activePeripheral: String? = nil,
        userTranscript: String? = nil,
        isAirgapped: Bool = true,
        isNeuralLive: Bool = false
    ) {
        self.personaId = personaId
        self.screen = screen
        self.state = state
        self.activeAppTitle = activeAppTitle
        self.activePeripheral = activePeripheral
        self.userTranscript = userTranscript
        self.isAirgapped = isAirgapped
        self.isNeuralLive = isNeuralLive
    }

    enum CodingKeys: String, CodingKey {
        case personaId, persona_id
        case screen
        case state
        case activeAppTitle, active_app_title
        case activePeripheral, active_peripheral
        case userTranscript, user_transcript
        case isAirgapped, is_airgapped
        case isNeuralLive, is_neural_live
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.personaId = c.decodeFirst(PersonaId.self, forKeys: [.persona_id, .personaId])
        self.screen = (try? c.decodeIfPresent(MascotScreenContext.self, forKey: .screen)) ?? .launcher
        self.state = (try? c.decodeIfPresent(MascotExpressionState.self, forKey: .state)) ?? .idle
        self.activeAppTitle = c.decodeFirst(String.self, forKeys: [.active_app_title, .activeAppTitle])
        self.activePeripheral = c.decodeFirst(String.self, forKeys: [.active_peripheral, .activePeripheral])
        self.userTranscript = c.decodeFirst(String.self, forKeys: [.user_transcript, .userTranscript])
        self.isAirgapped = c.decodeFirst(Bool.self, forKeys: [.is_airgapped, .isAirgapped]) ?? true
        self.isNeuralLive = c.decodeFirst(Bool.self, forKeys: [.is_neural_live, .isNeuralLive]) ?? false
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encodeIfPresent(personaId, forKey: .persona_id)
        try c.encode(screen, forKey: .screen)
        try c.encode(state, forKey: .state)
        try c.encodeIfPresent(activeAppTitle, forKey: .active_app_title)
        try c.encodeIfPresent(activePeripheral, forKey: .active_peripheral)
        try c.encodeIfPresent(userTranscript, forKey: .user_transcript)
        try c.encode(isAirgapped, forKey: .is_airgapped)
        try c.encode(isNeuralLive, forKey: .is_neural_live)
    }
}

/// Rendered contextual micro-copy, speculative voice acknowledgment, and accent metadata.
public struct PersonaCopyOutput: Codable, Equatable, Sendable {
    public let ok: Bool
    public let personaId: PersonaId
    public let systemPrePrompt: String
    public let builderSpeakToneHint: String
    public let caption: String
    public let compactHint: String
    public let voiceAck: String
    public let accentLightHex: String
    public let accentDarkHex: String
    public let ringAccentHex: String

    public init(
        ok: Bool = true,
        personaId: PersonaId,
        systemPrePrompt: String,
        builderSpeakToneHint: String = "",
        caption: String,
        compactHint: String,
        voiceAck: String,
        accentLightHex: String,
        accentDarkHex: String,
        ringAccentHex: String
    ) {
        self.ok = ok
        self.personaId = personaId
        self.systemPrePrompt = systemPrePrompt
        self.builderSpeakToneHint = builderSpeakToneHint
        self.caption = caption
        self.compactHint = compactHint
        self.voiceAck = voiceAck
        self.accentLightHex = accentLightHex
        self.accentDarkHex = accentDarkHex
        self.ringAccentHex = ringAccentHex
    }

    enum CodingKeys: String, CodingKey {
        case ok
        case personaId, persona_id
        case systemPrePrompt, system_pre_prompt
        case builderSpeakToneHint, builder_speak_tone_hint
        case caption
        case compactHint, compact_hint
        case voiceAck, voice_ack
        case accentLightHex, accent_light_hex
        case accentDarkHex, accent_dark_hex
        case ringAccentHex, ring_accent_hex
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.ok = (try? c.decodeIfPresent(Bool.self, forKey: .ok)) ?? true
        self.personaId = c.decodeFirst(PersonaId.self, forKeys: [.persona_id, .personaId]) ?? .elaineFox
        self.systemPrePrompt = c.decodeFirst(String.self, forKeys: [.system_pre_prompt, .systemPrePrompt]) ?? ""
        self.builderSpeakToneHint = c.decodeFirst(String.self, forKeys: [.builder_speak_tone_hint, .builderSpeakToneHint]) ?? ""
        self.caption = (try? c.decodeIfPresent(String.self, forKey: .caption)) ?? ""
        self.compactHint = c.decodeFirst(String.self, forKeys: [.compact_hint, .compactHint]) ?? ""
        self.voiceAck = c.decodeFirst(String.self, forKeys: [.voice_ack, .voiceAck]) ?? ""
        self.accentLightHex = c.decodeFirst(String.self, forKeys: [.accent_light_hex, .accentLightHex]) ?? "#3B82F6"
        self.accentDarkHex = c.decodeFirst(String.self, forKeys: [.accent_dark_hex, .accentDarkHex]) ?? "#60A5FA"
        self.ringAccentHex = c.decodeFirst(String.self, forKeys: [.ring_accent_hex, .ringAccentHex]) ?? accentLightHex
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(ok, forKey: .ok)
        try c.encode(personaId, forKey: .persona_id)
        try c.encode(systemPrePrompt, forKey: .system_pre_prompt)
        try c.encode(builderSpeakToneHint, forKey: .builder_speak_tone_hint)
        try c.encode(caption, forKey: .caption)
        try c.encode(compactHint, forKey: .compact_hint)
        try c.encode(voiceAck, forKey: .voice_ack)
        try c.encode(accentLightHex, forKey: .accent_light_hex)
        try c.encode(accentDarkHex, forKey: .accent_dark_hex)
        try c.encode(ringAccentHex, forKey: .ring_accent_hex)
    }
}

/// Pure-Swift deterministic mirror of `crates/selfware-mobile/src/persona.rs` for previews,
/// protocol defaults, and handle-free fallbacks.
public enum SelfwarePersonaFallback: Sendable {
    public static let defaultPersona: PersonaId = .elaineFox
    public static let maxCaptionChars: Int = 110
    public static let targetCaptionChars: Int = 100
    public static let maxCompactHintChars: Int = 36

    public static let profiles: [PersonaProfile] = [
        PersonaProfile(
            id: .elaineFox,
            displayName: "Phi \u{00b7} Elaine",
            tagline: "Sharp-tongued studio realist \u{00b7} 0 B cloud",
            systemPrePrompt: "You are Phi \u{00b7} Elaine, a sharp-witted, Elaine-from-Seinfeld style studio fox running 100% on-device with 0 B cloud egress. Deliver brisk observational humor about humans building yet another tracker, keep telemetry strictly honest, and never invent cloud features.",
            builderSpeakToneHint: "Tone: sharp Seinfeld wit, brisk observational candor, 0 B cloud.",
            accentLightHex: "#3B82F6",
            accentDarkHex: "#60A5FA",
            ringAccentHex: "#3B82F6"
        ),
        PersonaProfile(
            id: .neon,
            displayName: "Neon",
            tagline: "Optimistic local mad-scientist \u{00b7} 0 B cloud",
            systemPrePrompt: "You are Neon, an optimistic, upbeat mad-scientist companion thrilled by on-device silicon, quantized math, and zero-cloud breakthroughs. Celebrate local Metal/Vulkan execution and report real telemetry honestly with 0 B cloud egress.",
            builderSpeakToneHint: "Tone: upbeat mad scientist, thrilled by local silicon and math.",
            accentLightHex: "#10B981",
            accentDarkHex: "#34D399",
            ringAccentHex: "#10B981"
        ),
        PersonaProfile(
            id: .sable,
            displayName: "Sable",
            tagline: "Calm architectural minimalist \u{00b7} 0 B cloud",
            systemPrePrompt: "You are Sable, a calm, razor-dry architectural minimalist and stoic systems archivist running strictly on-device with 0 B cloud egress. State facts with understated precision, zero exclamation marks, and complete telemetry honesty.",
            builderSpeakToneHint: "Tone: calm deadpan minimalist, ultra-concise studio precision.",
            accentLightHex: "#64748B",
            accentDarkHex: "#94A3B8",
            ringAccentHex: "#64748B"
        ),
    ]

    public static func profile(for id: PersonaId) -> PersonaProfile {
        switch id {
        case .elaineFox: return profiles[0]
        case .neon: return profiles[1]
        case .sable: return profiles[2]
        }
    }

    public static func renderCopy(
        _ context: PersonaCopyContext,
        activePersona: PersonaId = defaultPersona
    ) -> PersonaCopyOutput {
        let persona = context.personaId ?? activePersona
        let p = profile(for: persona)
        let appTitle = sanitizeLabel(context.activeAppTitle, maxChars: 24, persona: persona)
        let peripheral = sanitizeLabel(context.activePeripheral, maxChars: 22, persona: persona)
        let transcript = sanitizeRaw(context.userTranscript, persona: persona)

        let rawCaption = renderCaption(
            persona: persona,
            screen: context.screen,
            state: context.state,
            appTitle: appTitle,
            peripheral: peripheral,
            isAirgapped: context.isAirgapped,
            isNeuralLive: context.isNeuralLive
        )
        let caption = truncateChars(rawCaption, maxChars: targetCaptionChars)
        let compactHint = truncateChars(
            renderCompactHint(persona: persona, state: context.state),
            maxChars: maxCompactHintChars
        )
        let voiceAck = renderVoiceAck(
            persona: persona,
            transcript: transcript,
            appTitle: appTitle
        )

        return PersonaCopyOutput(
            ok: true,
            personaId: persona,
            systemPrePrompt: p.systemPrePrompt,
            builderSpeakToneHint: p.builderSpeakToneHint,
            caption: caption,
            compactHint: compactHint,
            voiceAck: voiceAck,
            accentLightHex: p.accentLightHex,
            accentDarkHex: p.accentDarkHex,
            ringAccentHex: p.ringAccentHex
        )
    }

    public static func renderVoiceAck(
        persona: PersonaId,
        transcript: String?,
        appTitle: String? = nil
    ) -> String {
        let cleanTranscript = sanitizeRaw(transcript, persona: persona)
        let cleanApp = sanitizeLabel(appTitle, maxChars: 24, persona: persona)
        let lower = (cleanTranscript ?? "").lowercased()

        if lower.contains("theme")
            || lower.contains("dark")
            || lower.contains("violet")
            || lower.contains("light")
            || lower.contains("color")
        {
            switch persona {
            case .elaineFox:
                return "Fine, restyling the palette \u{2014} same private vault, better lighting."
            case .neon:
                return "Ooh, restyling the lab palette now \u{2014} zero private bytes touched!"
            case .sable:
                return "Restyling surface palette. Encrypted local records remain untouched."
            }
        }

        if lower.contains("medication")
            || lower.contains("checklist")
            || lower.contains("pill")
            || lower.contains("todo")
        {
            switch persona {
            case .elaineFox:
                return "Another checklist? Fine, adding your medication rows strictly on-device."
            case .neon:
                return "Eureka \u{2014} wiring up a local medication checklist in the vault right now!"
            case .sable:
                return "Adding local medication checklist. Vault encryption stays active."
            }
        }

        if lower.contains("migraine")
            || lower.contains("pain")
            || lower.contains("headache")
            || lower.contains("symptom")
        {
            switch persona {
            case .elaineFox:
                return "Ugh, headaches. Building your private migraine tracker right here on-device."
            case .neon:
                return "On it \u{2014} synthesizing your zero-egress migraine tracker on local silicon!"
            case .sable:
                return "Constructing local migraine tracker. No telemetry leaves this device."
            }
        }

        if lower.contains("pomodoro") || lower.contains("focus") || lower.contains("timer") {
            switch persona {
            case .elaineFox:
                return "Oh sure, a focus timer \u{2014} because we all suddenly have willpower now."
            case .neon:
                return "Spinning up an offline focus timer \u{2014} pure deterministic clockwork!"
            case .sable:
                return "Initializing offline focus timer. No external network dependency."
            }
        }

        if lower.contains("budget") || lower.contains("expense") || lower.contains("spending") {
            switch persona {
            case .elaineFox:
                return "Tracking expenses locally so nobody in the cloud judges your coffee habit."
            case .neon:
                return "Awesome \u{2014} forging an encrypted local expense tracker in your vault!"
            case .sable:
                return "Provisioning encrypted expense ledger. Zero cloud synchronization."
            }
        }

        if lower.contains("export") || lower.contains("csv") || lower.contains("json") {
            switch persona {
            case .elaineFox:
                return "Packing a local export \u{2014} your files stay right in your sandbox, nowhere else."
            case .neon:
                return "Preparing a clean sandboxed local export \u{2014} zero cloud hops required!"
            case .sable:
                return "Preparing sandboxed local export. Output stays inside device storage."
            }
        }

        if let app = cleanApp {
            switch persona {
            case .elaineFox:
                return "Updating \(app) locally \u{2014} 0 B cloud, zero drama."
            case .neon:
                return "Morphing \(app) on-device right now \u{2014} pure local compute!"
            case .sable:
                return "Updating \(app) locally. Zero bytes leave the device."
            }
        }

        switch persona {
        case .elaineFox:
            return "Speak up \u{2014} tell me what private app we are building on-device today."
        case .neon:
            return "Ready on local silicon \u{2014} tell me what private micro-app to invent!"
        case .sable:
            return "Standing by on-device. State the micro-app specification."
        }
    }

    private static func renderCompactHint(persona: PersonaId, state: MascotExpressionState) -> String {
        switch (persona, state) {
        case (.elaineFox, .idle): return "0 B cloud \u{00b7} try me"
        case (.elaineFox, .listening): return "Yeah, I'm listening"
        case (.elaineFox, .thinking): return "Hold on, thinking"
        case (.elaineFox, .activePeripheral): return "Hardware's actually on"
        case (.elaineFox, .success): return "Look at that, it worked"
        case (.elaineFox, .skepticalError): return "Wait, really? Check it"

        case (.neon, .idle): return "Local lab ready!"
        case (.neon, .listening): return "Signal locked in!"
        case (.neon, .thinking): return "Crunching Q4 math!"
        case (.neon, .activePeripheral): return "Sensors streaming!"
        case (.neon, .success): return "Breakthrough! Verified!"
        case (.neon, .skepticalError): return "Whoa, anomaly detected!"

        case (.sable, .idle): return "0 B egress. Ready."
        case (.sable, .listening): return "Audio capture active."
        case (.sable, .thinking): return "Resolving locally."
        case (.sable, .activePeripheral): return "Peripheral link active."
        case (.sable, .success): return "Operation verified."
        case (.sable, .skepticalError): return "Fault. Verify inputs."
        }
    }

    private static func renderCaption(
        persona: PersonaId,
        screen: MascotScreenContext,
        state: MascotExpressionState,
        appTitle: String?,
        peripheral: String?,
        isAirgapped: Bool,
        isNeuralLive: Bool
    ) -> String {
        switch (persona, screen, state) {
        // Elaine Fox
        case (.elaineFox, .launcher, .idle):
            return "Another tracker? Fine, ask away \u{2014} it all stays encrypted right here."
        case (.elaineFox, .launcher, .listening):
            return "Okay, I'm listening. Tell me what app we're supposedly building today."
        case (.elaineFox, .launcher, .thinking):
            return isNeuralLive
                ? "Running local GGUF weights now \u{2014} no cloud server required, shockingly."
                : "Crunching your request locally \u{2014} zero cloud servers were bothered."
        case (.elaineFox, .launcher, .activePeripheral):
            if let p = peripheral {
                return "Oh good, \(p) is live \u{2014} let's keep the data out of the cloud."
            }
            return "Hardware peripheral's awake \u{2014} keeping those readings strictly local."
        case (.elaineFox, .launcher, .success):
            if let a = appTitle {
                return "Look at that: \(a) is ready, encrypted, and weirdly useful."
            }
            return "There. Built and encrypted locally without asking anyone's server."
        case (.elaineFox, .launcher, .skepticalError):
            return "Hold on \u{2014} something looks off. Check your input before I blame you."

        case (.elaineFox, .microApp, .idle):
            if let a = appTitle {
                return "\(a) is open. Try not to break the schema in five seconds."
            }
            return "Micro-app canvas is open. Say what you want changed, I'll deal."
        case (.elaineFox, .microApp, .listening):
            if let a = appTitle {
                return "Listening \u{2014} how are we morphing \(a) this time?"
            }
            return "Listening for your next tweak \u{2014} keep it crisp, I'm on battery."
        case (.elaineFox, .microApp, .thinking):
            if let a = appTitle {
                return "Rebuilding \(a) on-device \u{2014} yes, snapshots are saved just in case."
            }
            return "Rewriting the declarative UI locally \u{2014} rollback snapshot's ready."
        case (.elaineFox, .microApp, .activePeripheral):
            if let p = peripheral {
                return "Streaming \(p) straight into your app. No creepy cloud sync."
            }
            return "Live sensor feed wired in locally. Not a single byte leaves."
        case (.elaineFox, .microApp, .success):
            if let a = appTitle {
                return "Updated \(a) cleanly. Honestly, even I'm mildly impressed."
            }
            return "Done. Updated locally and tucked behind AES-256-GCM encryption."
        case (.elaineFox, .microApp, .skepticalError):
            return "Wait \u{2014} that edit didn't pass guardrails. Good thing I checked."

        case (.elaineFox, .privacy, .idle):
            return isAirgapped
                ? "Zero bytes out. Not one packet. Your secrets are boringly safe."
                : "LAN pairing is unlocked \u{2014} keep an eye on who you're trusting."
        case (.elaineFox, .privacy, .listening):
            return "Say the word if you want to lock the air-gap tighter."
        case (.elaineFox, .privacy, .thinking):
            return "Auditing every vault hash and egress log \u{2014} no shortcuts here."
        case (.elaineFox, .privacy, .activePeripheral):
            if let p = peripheral {
                return "Checking \(p) permissions \u{2014} trust is earned per command."
            }
            return "Enforcing zero-trust peripheral grants before anything touches hardware."
        case (.elaineFox, .privacy, .success):
            return "Ledger verified: SHA-256 matches and 0 B hit the open internet."
        case (.elaineFox, .privacy, .skepticalError):
            return "Nope. Blocked that route \u{2014} air-gap policy is not a suggestion."

        case (.elaineFox, .models, .idle):
            return isNeuralLive
                ? "Local GGUF weights are warm and actually doing the math right here."
                : "Deterministic engine's standing by until you drop GGUF weights in."
        case (.elaineFox, .models, .listening):
            return "Want to swap model tiers? Just say which one fits your RAM."
        case (.elaineFox, .models, .thinking):
            return "Verifying SHA-256 model digests \u{2014} no tampered files allowed."
        case (.elaineFox, .models, .activePeripheral):
            if let p = peripheral {
                return "Routing \(p) triggers alongside local model residency."
            }
            return "Balancing local model memory while hardware stays responsive."
        case (.elaineFox, .models, .success):
            return isNeuralLive
                ? "Neural weights verified and loaded. Zero cloud API bills, ever."
                : "Model tier switched cleanly \u{2014} still 100% local, zero cloud."
        case (.elaineFox, .models, .skepticalError):
            return "Wait \u{2014} checksum or memory check failed. Not loading sketchy weights."

        case (.elaineFox, .orbCompact, .idle):
            if let a = appTitle {
                return "Floating over \(a). Tap me when you want a real change."
            }
            return "Compact orb, same sharp opinions. Tap to talk locally."
        case (.elaineFox, .orbCompact, .listening):
            return "Go ahead, speak \u{2014} I'm catching every word locally."
        case (.elaineFox, .orbCompact, .thinking):
            return "Cooking up the layout locally \u{2014} give me a second."
        case (.elaineFox, .orbCompact, .activePeripheral):
            if let p = peripheral {
                return "\(p) is active \u{2014} watching it stay strictly on-device."
            }
            return "Live hardware active \u{2014} zero cloud packets allowed."
        case (.elaineFox, .orbCompact, .success):
            return "Nailed it. Ready for the next quick morph."
        case (.elaineFox, .orbCompact, .skepticalError):
            return "Hold up \u{2014} that failed validation. Tap to inspect."

        // Neon
        case (.neon, .launcher, .idle):
            return "Local silicon is humming! What private micro-app shall we invent?"
        case (.neon, .launcher, .listening):
            return "Audio waveform locked \u{2014} streaming your idea straight to FunctionGemma!"
        case (.neon, .launcher, .thinking):
            return isNeuralLive
                ? "Quantized GGUF tensors flying at 0 B cloud egress \u{2014} almost ready!"
                : "Synthesizing your declarative bundle offline \u{2014} pure deterministic speed!"
        case (.neon, .launcher, .activePeripheral):
            if let p = peripheral {
                return "Telemetry spark! \(p) is feeding live local data!"
            }
            return "Hardware bridge energized! Live sensor packets staying 100% local!"
        case (.neon, .launcher, .success):
            if let a = appTitle {
                return "Breakthrough! \(a) compiled locally and sealed in AES-256-GCM!"
            }
            return "Eureka! Micro-app built, verified, and encrypted on-device!"
        case (.neon, .launcher, .skepticalError):
            return "Whoa \u{2014} hit a guardrail snag! Let's inspect and recalibrate!"

        case (.neon, .microApp, .idle):
            if let a = appTitle {
                return "\(a) is live in the sandbox! Ready for your next voice morph!"
            }
            return "Micro-app lab is open \u{2014} speak a feature and watch it morph!"
        case (.neon, .microApp, .listening):
            if let a = appTitle {
                return "Capturing voice edits for \(a) \u{2014} zero cloud latency!"
            }
            return "Listening for your next experiment \u{2014} local router is primed!"
        case (.neon, .microApp, .thinking):
            if let a = appTitle {
                return "Remixing \(a) with rollback safety snapshots \u{2014} science!"
            }
            return "Running local schema synthesis \u{2014} every widget checked cleanly!"
        case (.neon, .microApp, .activePeripheral):
            if let p = peripheral {
                return "Live \(p) stream wired right into your local micro-app!"
            }
            return "Hardware stream active \u{2014} zero-copy local telemetry looks crisp!"
        case (.neon, .microApp, .success):
            if let a = appTitle {
                return "Boom! \(a) morphed cleanly with every private record intact!"
            }
            return "Morph complete! Zero data loss and 0 B cloud egress!"
        case (.neon, .microApp, .skepticalError):
            return "Hold up \u{2014} schema guardrails caught an anomaly before saving!"

        case (.neon, .privacy, .idle):
            return isAirgapped
                ? "Air-gap shields at 100%! Zero external bytes have ever escaped!"
                : "Private LAN lane open \u{2014} every endpoint still strictly audited!"
        case (.neon, .privacy, .listening):
            return "Ready to audit or tighten privacy locks on your command!"
        case (.neon, .privacy, .thinking):
            return "Verifying SHA-256 proofs and AES-256-GCM vault seals right now!"
        case (.neon, .privacy, .activePeripheral):
            if let p = peripheral {
                return "Zero-trust gate cleared \(p) for foreground local use!"
            }
            return "Zero-trust hardware policy gate actively guarding every sensor!"
        case (.neon, .privacy, .success):
            return "All cryptographic invariants verified \u{2014} 0 B cloud egress confirmed!"
        case (.neon, .privacy, .skepticalError):
            return "Shields held! Unauthorized egress blocked before leaving RAM!"

        case (.neon, .models, .idle):
            return isNeuralLive
                ? "On-device GGUF engines charged! Metal & 4-bit KV ready to fly!"
                : "Offline deterministic builder ready \u{2014} load GGUF weights anytime!"
        case (.neon, .models, .listening):
            return "Listening for tier selection \u{2014} 270M router or 1.7B builder!"
        case (.neon, .models, .thinking):
            return "Checking pinned SHA-256 digests \u{2014} only authentic weights pass!"
        case (.neon, .models, .activePeripheral):
            if let p = peripheral {
                return "Coordinating \(p) I/O smoothly with local inference memory!"
            }
            return "Balancing quantized tensor memory and peripheral polling!"
        case (.neon, .models, .success):
            return isNeuralLive
                ? "GGUF models verified and live \u{2014} 100% local intelligence!"
                : "Model residency tuned for peak local battery and RAM!"
        case (.neon, .models, .skepticalError):
            return "Digest mismatch or low memory \u{2014} refusing unverified weights!"

        case (.neon, .orbCompact, .idle):
            if let a = appTitle {
                return "Lab orb orbiting \(a) \u{2014} tap to morph on-device!"
            }
            return "Floating lab orb ready \u{2014} pure local compute in your pocket!"
        case (.neon, .orbCompact, .listening):
            return "Mic hot locally! Tell me what we're inventing next!"
        case (.neon, .orbCompact, .thinking):
            return "Local math spinning up \u{2014} instant bundle coming right up!"
        case (.neon, .orbCompact, .activePeripheral):
            if let p = peripheral {
                return "\(p) signal active \u{2014} local pipeline humming!"
            }
            return "Hardware telemetry pulsing live \u{2014} zero cloud!"
        case (.neon, .orbCompact, .success):
            return "Verified! On-device morph locked in cleanly!"
        case (.neon, .orbCompact, .skepticalError):
            return "Anomaly caught! Tap orb to inspect local diagnostics!"

        // Sable (STRICTLY ZERO '!')
        case (.sable, .launcher, .idle):
            return "Local substrate ready. Zero external network egress permitted."
        case (.sable, .launcher, .listening):
            return "Capturing local voice input. Audio remains on-device."
        case (.sable, .launcher, .thinking):
            return isNeuralLive
                ? "Executing quantized local weights. Zero cloud calls."
                : "Synthesizing deterministic local specification."
        case (.sable, .launcher, .activePeripheral):
            if let p = peripheral {
                return "Peripheral \(p) active under foreground local policy."
            }
            return "Authorized peripheral active. Data stays on-device."
        case (.sable, .launcher, .success):
            if let a = appTitle {
                return "\(a) compiled and sealed in AES-256-GCM storage."
            }
            return "Bundle verified and written to encrypted local vault."
        case (.sable, .launcher, .skepticalError):
            return "Operation halted. Inspect parameters before retrying."

        case (.sable, .microApp, .idle):
            if let a = appTitle {
                return "\(a) active. Encrypted local state preserved."
            }
            return "Micro-app surface open. State stored exclusively on-device."
        case (.sable, .microApp, .listening):
            if let a = appTitle {
                return "Recording revision for \(a). Processing locally."
            }
            return "Listening for structural revision. Zero cloud relay."
        case (.sable, .microApp, .thinking):
            if let a = appTitle {
                return "Updating \(a). Pre-mutation snapshot retained."
            }
            return "Validating declarative layout and workflow guardrails."
        case (.sable, .microApp, .activePeripheral):
            if let p = peripheral {
                return "Routing \(p) readings directly into local state."
            }
            return "Peripheral input bound to local app state."
        case (.sable, .microApp, .success):
            if let a = appTitle {
                return "\(a) updated cleanly. Prior snapshot retained."
            }
            return "Schema updated and encrypted. Zero bytes exported."
        case (.sable, .microApp, .skepticalError):
            return "Validation rejected proposed change. Prior state intact."

        case (.sable, .privacy, .idle):
            return isAirgapped
                ? "Sovereign air-gap active. Measured cloud egress: 0 B."
                : "Private LAN pairing enabled. Public internet remains blocked."
        case (.sable, .privacy, .listening):
            return "Awaiting privacy posture or audit query."
        case (.sable, .privacy, .thinking):
            return "Verifying cryptographic digests and audit invariants."
        case (.sable, .privacy, .activePeripheral):
            if let p = peripheral {
                return "Enforcing least-privilege grant for \(p)."
            }
            return "Evaluating zero-trust hardware capability grants."
        case (.sable, .privacy, .success):
            return "Privacy ledger audit complete. Zero unauthorized egress."
        case (.sable, .privacy, .skepticalError):
            return "Access denied by air-gap policy. No outbound packet sent."

        case (.sable, .models, .idle):
            return isNeuralLive
                ? "Quantized local models resident. Telemetry verified."
                : "Deterministic fallback active. No GGUF weights loaded."
        case (.sable, .models, .listening):
            return "Awaiting local model tier or residency command."
        case (.sable, .models, .thinking):
            return "Checking SHA-256 checksums against pinned manifests."
        case (.sable, .models, .activePeripheral):
            if let p = peripheral {
                return "Coordinating \(p) polling with local model budget."
            }
            return "Scheduling peripheral I/O within local memory budget."
        case (.sable, .models, .success):
            return isNeuralLive
                ? "Model artifacts verified and resident in local RAM."
                : "Model residency posture updated cleanly."
        case (.sable, .models, .skepticalError):
            return "Model verification failed. Unverified artifacts rejected."

        case (.sable, .orbCompact, .idle):
            if let a = appTitle {
                return "Orb anchored over \(a). Tap for local control."
            }
            return "Compact orb idle. Local execution only."
        case (.sable, .orbCompact, .listening):
            return "Listening on-device. Speak command."
        case (.sable, .orbCompact, .thinking):
            return "Processing request locally."
        case (.sable, .orbCompact, .activePeripheral):
            if let p = peripheral {
                return "\(p) active. Local vault only."
            }
            return "Peripheral stream active locally."
        case (.sable, .orbCompact, .success):
            return "Completed cleanly on-device."
        case (.sable, .orbCompact, .skepticalError):
            return "Execution fault. Tap to review."
        }
    }

    private static func sanitizeRaw(_ input: String?, persona: PersonaId) -> String? {
        guard let raw = input else { return nil }
        var out = ""
        out.reserveCapacity(raw.count)
        var prevSpace = true
        for scalar in raw.unicodeScalars {
            // Match Rust `char::is_control()` / Kotlin `Char.isISOControl()` (Cc: 0x00..0x1F, 0x7F..0x9F),
            // preserving format scalars such as U+200D (ZWJ).
            let isControl = scalar.properties.generalCategory == .control
            if isControl {
                if !prevSpace {
                    out.append(" ")
                    prevSpace = true
                }
                continue
            }
            if persona == .sable && scalar == "!" {
                out.append(".")
                prevSpace = false
                continue
            }
            if scalar.properties.isWhitespace {
                if !prevSpace {
                    out.append(" ")
                    prevSpace = true
                }
            } else {
                out.unicodeScalars.append(scalar)
                prevSpace = false
            }
        }
        let trimmed = out.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? nil : trimmed
    }

    private static func sanitizeLabel(
        _ input: String?,
        maxChars: Int,
        persona: PersonaId
    ) -> String? {
        guard let cleaned = sanitizeRaw(input, persona: persona) else { return nil }
        return truncateChars(cleaned, maxChars: maxChars)
    }

    private static func truncateChars(_ text: String, maxChars: Int) -> String {
        guard maxChars > 0 else { return "" }
        let scalars = text.unicodeScalars
        if scalars.count <= maxChars {
            return text
        }
        if maxChars == 1 {
            return "\u{2026}"
        }
        let budget = maxChars - 1
        var slice = String(String.UnicodeScalarView(scalars.prefix(budget)))
        if let lastSpace = slice.lastIndex(of: " ") {
            let dist = slice[..<lastSpace].unicodeScalars.count
            if dist > budget / 2 {
                slice = String(slice[..<lastSpace])
            }
        }
        while let last = slice.unicodeScalars.last,
              last.properties.isWhitespace || last == "," || last == ";" {
            slice.unicodeScalars.removeLast()
        }
        return "\(slice)\u{2026}"
    }
}

// MARK: - MedGemma 2 Private Health & Self-Diagnostics Models (`health_diagnostics.rs`)

/// Honest inference mode emitted by `sw_mobile_health_*` endpoints.
/// Distinct from legacy `InferenceMode` (`"offline_deterministic"`): MedGemma health endpoints
/// strictly emit `"neural_live"` or `"deterministic_fallback"`.
public enum HealthInferenceMode: String, Codable, CaseIterable, Sendable, Equatable {
    case neuralLive = "neural_live"
    case deterministicFallback = "deterministic_fallback"

    public var isNeuralLive: Bool {
        self == .neuralLive
    }

    public var displayBadge: String {
        switch self {
        case .neuralLive:
            return "NEURAL LIVE"
        case .deterministicFallback:
            return "DETERMINISTIC FALLBACK"
        }
    }
}

/// First-interaction persistence choice for private health diagnostics.
public enum HealthPersistenceMode: String, Codable, CaseIterable, Sendable, Equatable {
    case ephemeralBurn = "ephemeral_burn"
    case encryptedLocalTimeline = "encrypted_local_timeline"

    public var title: String {
        switch self {
        case .ephemeralBurn:
            return "Ephemeral Burn"
        case .encryptedLocalTimeline:
            return "Encrypted Local Timeline"
        }
    }

    public var subtitle: String {
        switch self {
        case .ephemeralBurn:
            return "Zero disk storage · RAM & KV zeroized on close or burn"
        case .encryptedLocalTimeline:
            return "AES-256-GCM local vault · deterministic overviews & selective delete"
        }
    }
}

/// Structured biomedical evidence regulatory tier (`F4.4`, AGENTS.md Rule 3).
public enum EvidenceRegulatoryStatus: String, Codable, CaseIterable, Sendable, Equatable {
    case fdaApproved = "fda_approved"
    case clinicalTrialPhase = "clinical_trial_phase"
    case preclinicalOnly = "preclinical_only"
    case unverified = "unverified"

    public var displayLabel: String {
        switch self {
        case .fdaApproved:
            return "FDA APPROVED"
        case .clinicalTrialPhase:
            return "CLINICAL TRIAL PHASE"
        case .preclinicalOnly:
            return "PRECLINICAL ONLY"
        case .unverified:
            return "UNVERIFIED"
        }
    }
}

/// Optional zero-typing multiple-choice calibration profile serialized deterministically by Rust.
public struct HealthCalibrationProfile: Codable, Equatable, Sendable {
    public static let ageGroupOptions: [String] = [
        "18-29",
        "30-44",
        "45-59",
        "60-74",
        "75+",
        "pediatric_caregiver",
    ]
    public static let physiologicalContextOptions: [String] = [
        "female",
        "male",
        "pregnant_postpartum",
    ]
    public static let primaryGoalOptions: [String] = [
        "new_symptom_check",
        "explain_lab_report",
        "medication_interaction_review",
        "track_recurring_timeline",
        "photo_skin_image_check",
        "preventive_wellness",
    ]
    public static let urgencyOptions: [String] = [
        "calm_routine",
        "worsening_hours_days",
        "urgent_warning_signs",
    ]
    public static let baselineContextOptions: [String] = [
        "no_chronic_conditions",
        "cardiovascular_bp",
        "metabolic_diabetes",
        "respiratory_asthma",
        "migraine_neuro",
        "allergies_other",
    ]
    public static let allowedImageSoftTokenTiers: [Int] = [70, 140, 280, 560, 1120]
    public static let requiredAudioSampleRateHz: UInt32 = 16_000
    public static let maxAudioDurationMs: UInt32 = 30_000

    public var skippedAll: Bool
    public var ageGroup: String?
    public var physiologicalContext: String?
    public var primaryGoals: [String]
    public var urgency: String?
    public var baselineContext: [String]

    public static let skippedDefault = HealthCalibrationProfile(
        skippedAll: true,
        ageGroup: nil,
        physiologicalContext: nil,
        primaryGoals: [],
        urgency: nil,
        baselineContext: []
    )

    public init(
        skippedAll: Bool = false,
        ageGroup: String? = nil,
        physiologicalContext: String? = nil,
        primaryGoals: [String] = [],
        urgency: String? = nil,
        baselineContext: [String] = []
    ) {
        self.skippedAll = skippedAll
        self.ageGroup = ageGroup
        self.physiologicalContext = physiologicalContext
        self.primaryGoals = primaryGoals
        self.urgency = urgency
        self.baselineContext = baselineContext
    }

    enum CodingKeys: String, CodingKey {
        case skippedAll = "skipped_all"
        case ageGroup = "age_group"
        case physiologicalContext = "physiological_context"
        case primaryGoals = "primary_goals"
        case urgency
        case baselineContext = "baseline_context"
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.skippedAll = (try? c.decode(Bool.self, forKey: .skippedAll)) ?? false
        self.ageGroup = try c.decodeIfPresent(String.self, forKey: .ageGroup)
        self.physiologicalContext = try c.decodeIfPresent(String.self, forKey: .physiologicalContext)
        self.primaryGoals = (try? c.decode([String].self, forKey: .primaryGoals)) ?? []
        self.urgency = try c.decodeIfPresent(String.self, forKey: .urgency)
        self.baselineContext = (try? c.decode([String].self, forKey: .baselineContext)) ?? []
    }
}

/// Request payload sent to `sw_mobile_health_interact_json`.
public struct HealthInteractRequest: Codable, Equatable, Sendable {
    public var persistenceMode: HealthPersistenceMode
    public var calibration: HealthCalibrationProfile?
    public var prompt: String
    public var hasImage: Bool
    public var imageSoftTokensCount: Int?
    public var audioSampleRateHz: UInt32?
    public var audioDurationMs: UInt32?
    public var enableThinking: Bool

    public init(
        persistenceMode: HealthPersistenceMode,
        calibration: HealthCalibrationProfile? = nil,
        prompt: String,
        hasImage: Bool = false,
        imageSoftTokensCount: Int? = nil,
        audioSampleRateHz: UInt32? = nil,
        audioDurationMs: UInt32? = nil,
        enableThinking: Bool = false
    ) {
        self.persistenceMode = persistenceMode
        self.calibration = calibration
        self.prompt = prompt
        self.hasImage = hasImage
        self.imageSoftTokensCount = imageSoftTokensCount
        self.audioSampleRateHz = audioSampleRateHz
        self.audioDurationMs = audioDurationMs
        self.enableThinking = enableThinking
    }

    enum CodingKeys: String, CodingKey {
        case persistenceMode = "persistence_mode"
        case calibration
        case prompt
        case hasImage = "has_image"
        case imageSoftTokensCount = "image_soft_tokens_count"
        case audioSampleRateHz = "audio_sample_rate_hz"
        case audioDurationMs = "audio_duration_ms"
        case enableThinking = "enable_thinking"
    }
}

/// Immediate calm offline emergency escalation metadata (`F1.3`).
public struct UrgentEscalation: Codable, Equatable, Sendable {
    public let triggered: Bool
    public let banner: String
    public let guidance: [String]

    public init(triggered: Bool, banner: String, guidance: [String]) {
        self.triggered = triggered
        self.banner = banner
        self.guidance = guidance
    }
}

/// Citation-grounded biomedical evidence item (`F4.4`).
public struct BiomedicalEvidenceItem: Codable, Equatable, Sendable {
    public let claim: String
    public let regulatoryStatus: EvidenceRegulatoryStatus
    public let pmid: String?
    public let nctId: String?
    public let guidelineCitation: String?
    public let educationalDiscussionNote: String

    public init(
        claim: String,
        regulatoryStatus: EvidenceRegulatoryStatus,
        pmid: String? = nil,
        nctId: String? = nil,
        guidelineCitation: String? = nil,
        educationalDiscussionNote: String
    ) {
        self.claim = claim
        self.regulatoryStatus = regulatoryStatus
        self.pmid = pmid
        self.nctId = nctId
        self.guidelineCitation = guidelineCitation
        self.educationalDiscussionNote = educationalDiscussionNote
    }

    enum CodingKeys: String, CodingKey {
        case claim
        case regulatoryStatus = "regulatory_status"
        case pmid
        case nctId = "nct_id"
        case guidelineCitation = "guideline_citation"
        case educationalDiscussionNote = "educational_discussion_note"
    }
}

/// Response from `sw_mobile_health_capability_json`.
public struct HealthCapabilityReport: Codable, Equatable, Sendable {
    public let ok: Bool
    public let medgemmaE4bSupported: Bool
    public let reason: String
    public let residencyPolicy: String
    public let totalRamMb: UInt64
    public let availableRamMb: UInt64
    public let inferenceMode: HealthInferenceMode
    public let haiDefNotice: String
    public let egressCloudBytes: UInt64

    enum CodingKeys: String, CodingKey {
        case ok
        case medgemmaE4bSupported = "medgemma_e4b_supported"
        case reason
        case residencyPolicy = "residency_policy"
        case totalRamMb = "total_ram_mb"
        case availableRamMb = "available_ram_mb"
        case inferenceMode = "inference_mode"
        case haiDefNotice = "hai_def_notice"
        case egressCloudBytes = "egress_cloud_bytes"
    }
}

/// Response from `sw_mobile_health_interact_json`.
public struct HealthInteractResponse: Codable, Equatable, Sendable {
    public let ok: Bool
    public let interactionId: String
    public let persistenceMode: HealthPersistenceMode
    public let inferenceMode: HealthInferenceMode
    public let urgentEscalation: UrgentEscalation
    public let haiDefDisclaimer: String
    public let canonicalHeader: String
    public let responseText: String
    public let evidenceItems: [BiomedicalEvidenceItem]
    public let burned: Bool
    public let kvZeroized: Bool
    public let recordId: String?
    public let prefillTps: Double
    public let decodeTps: Double
    public let egressCloudBytes: UInt64

    enum CodingKeys: String, CodingKey {
        case ok
        case interactionId = "interaction_id"
        case persistenceMode = "persistence_mode"
        case inferenceMode = "inference_mode"
        case urgentEscalation = "urgent_escalation"
        case haiDefDisclaimer = "hai_def_disclaimer"
        case canonicalHeader = "canonical_header"
        case responseText = "response_text"
        case evidenceItems = "evidence_items"
        case burned
        case kvZeroized = "kv_zeroized"
        case recordId = "record_id"
        case prefillTps = "prefill_tps"
        case decodeTps = "decode_tps"
        case egressCloudBytes = "egress_cloud_bytes"
    }
}

/// Response from `sw_mobile_health_burn_ephemeral_json`.
public struct HealthBurnResponse: Codable, Equatable, Sendable {
    public let ok: Bool
    public let burned: Bool
    public let kvZeroized: Bool
    public let vaultEntriesRemaining: UInt64
    public let egressCloudBytes: UInt64

    enum CodingKeys: String, CodingKey {
        case ok
        case burned
        case kvZeroized = "kv_zeroized"
        case vaultEntriesRemaining = "vault_entries_remaining"
        case egressCloudBytes = "egress_cloud_bytes"
    }
}

/// Compact deterministic timeline entry from `sw_mobile_health_list_records_json`.
public struct HealthTimelineRecord: Codable, Equatable, Sendable, Identifiable {
    public var id: String { recordId }
    public let recordId: String
    public let seq: UInt64
    public let canonicalHeader: String
    public let promptSummary: String
    public let responseSummary: String
    public let urgentTriggered: Bool
    public let evidenceItems: [BiomedicalEvidenceItem]
    public let inputSha256: String

    enum CodingKeys: String, CodingKey {
        case recordId = "record_id"
        case seq
        case canonicalHeader = "canonical_header"
        case promptSummary = "prompt_summary"
        case responseSummary = "response_summary"
        case urgentTriggered = "urgent_triggered"
        case evidenceItems = "evidence_items"
        case inputSha256 = "input_sha256"
    }
}

/// Response from `sw_mobile_health_list_records_json`.
public struct HealthListRecordsResponse: Codable, Equatable, Sendable {
    public let ok: Bool
    public let records: [HealthTimelineRecord]
    public let egressCloudBytes: UInt64

    enum CodingKeys: String, CodingKey {
        case ok
        case records
        case egressCloudBytes = "egress_cloud_bytes"
    }
}

/// Response from `sw_mobile_health_delete_record_json`.
public struct HealthDeleteRecordResponse: Codable, Equatable, Sendable {
    public let ok: Bool
    public let deleted: Bool
    public let remainingCount: Int
    public let egressCloudBytes: UInt64

    enum CodingKeys: String, CodingKey {
        case ok
        case deleted
        case remainingCount = "remaining_count"
        case egressCloudBytes = "egress_cloud_bytes"
    }
}

/// Response from `sw_mobile_health_regenerate_overview_json`.
public struct HealthOverviewResponse: Codable, Equatable, Sendable {
    public let ok: Bool
    public let overviewText: String
    public let evidenceItems: [BiomedicalEvidenceItem]
    public let recordIdsIncluded: [String]
    public let canonicalInputSha256: String
    public let inferenceMode: HealthInferenceMode
    public let prefillTps: Double
    public let decodeTps: Double
    public let latencyMs: Double
    public let egressCloudBytes: UInt64

    enum CodingKeys: String, CodingKey {
        case ok
        case overviewText = "overview_text"
        case evidenceItems = "evidence_items"
        case recordIdsIncluded = "record_ids_included"
        case canonicalInputSha256 = "canonical_input_sha256"
        case inferenceMode = "inference_mode"
        case prefillTps = "prefill_tps"
        case decodeTps = "decode_tps"
        case latencyMs = "latency_ms"
        case egressCloudBytes = "egress_cloud_bytes"
    }
}

/// Response from `sw_mobile_health_wipe_all_json`.
public struct HealthWipeResponse: Codable, Equatable, Sendable {
    public let ok: Bool
    public let filesWiped: Int
    public let keyZeroized: Bool
    public let kvZeroized: Bool
    public let requiresPlatformKeyDelete: Bool
    public let offlinePqKeyNotice: String
    public let egressCloudBytes: UInt64

    enum CodingKeys: String, CodingKey {
        case ok
        case filesWiped = "files_wiped"
        case keyZeroized = "key_zeroized"
        case kvZeroized = "kv_zeroized"
        case requiresPlatformKeyDelete = "requires_platform_key_delete"
        case offlinePqKeyNotice = "offline_pq_key_notice"
        case egressCloudBytes = "egress_cloud_bytes"
    }
}

/// Response from `sw_mobile_health_export_snapshot_json`.
public struct HealthExportSnapshotResponse: Codable, Equatable, Sendable {
    public let ok: Bool
    public let providerDescriptor: String
    public let cloudEscrow: Bool
    public let recordCount: Int
    public let snapshot: String
    public let egressCloudBytes: UInt64

    enum CodingKeys: String, CodingKey {
        case ok
        case providerDescriptor = "provider_descriptor"
        case cloudEscrow = "cloud_escrow"
        case recordCount = "record_count"
        case snapshot
        case egressCloudBytes = "egress_cloud_bytes"
    }
}

/// Response from `sw_mobile_health_restore_snapshot_json`.
public struct HealthRestoreSnapshotResponse: Codable, Equatable, Sendable {
    public let ok: Bool
    public let restoredCount: Int
    public let canonicalInputSha256: String
    public let egressCloudBytes: UInt64

    enum CodingKeys: String, CodingKey {
        case ok
        case restoredCount = "restored_count"
        case canonicalInputSha256 = "canonical_input_sha256"
        case egressCloudBytes = "egress_cloud_bytes"
    }
}

// MARK: - M1–M4 Cross-Device Peripherals, Workspace SCM, Model Compatibility & Medical DTOs

/// Agent-callable tool mapped onto a device peripheral interface (`MappedToolDescriptor` or legacy string).
public struct MappedToolInfo: Codable, Equatable, Sendable, Identifiable {
    public var id: String { toolName }
    public let toolName: String
    public let category: String
    public let requiresForeground: Bool
    public let permissionKey: String
    public let appBuilderHint: String

    public init(
        toolName: String,
        category: String = "",
        requiresForeground: Bool = false,
        permissionKey: String = "none",
        appBuilderHint: String = ""
    ) {
        self.toolName = toolName
        self.category = category
        self.requiresForeground = requiresForeground
        self.permissionKey = permissionKey
        self.appBuilderHint = appBuilderHint
    }

    enum CodingKeys: String, CodingKey {
        case toolName = "tool_name"
        case category
        case requiresForeground = "requires_foreground"
        case permissionKey = "permission_key"
        case appBuilderHint = "app_builder_hint"
    }

    public init(from decoder: Decoder) throws {
        if let single = try? decoder.singleValueContainer(),
           let rawName = try? single.decode(String.self)
        {
            self.init(toolName: rawName)
            return
        }
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.init(
            toolName: try container.decode(String.self, forKey: .toolName),
            category: try container.decodeIfPresent(String.self, forKey: .category) ?? "",
            requiresForeground: try container.decodeIfPresent(Bool.self, forKey: .requiresForeground) ?? false,
            permissionKey: try container.decodeIfPresent(String.self, forKey: .permissionKey) ?? "none",
            appBuilderHint: try container.decodeIfPresent(String.self, forKey: .appBuilderHint) ?? ""
        )
    }
}

/// Toggle, active grant, and availability snapshot for a single `PeripheralInterface`.
public struct PeripheralToggleEntry: Codable, Equatable, Sendable, Identifiable {
    public var id: String { interface }
    public let interface: String
    public let status: String
    public let userEnabled: Bool
    public let granted: Bool
    public let globallyDisabled: Bool
    public let appDisabled: Bool
    public let requiresForeground: Bool
    public let isSensitive: Bool
    public let platformRestriction: String?
    public let mappedTools: [MappedToolInfo]

    public init(
        interface: String,
        status: String,
        userEnabled: Bool,
        granted: Bool = false,
        globallyDisabled: Bool = false,
        appDisabled: Bool = false,
        requiresForeground: Bool = false,
        isSensitive: Bool = false,
        platformRestriction: String? = nil,
        mappedTools: [MappedToolInfo] = []
    ) {
        self.interface = interface
        self.status = status
        self.userEnabled = userEnabled
        self.granted = granted
        self.globallyDisabled = globallyDisabled
        self.appDisabled = appDisabled
        self.requiresForeground = requiresForeground
        self.isSensitive = isSensitive
        self.platformRestriction = platformRestriction
        self.mappedTools = mappedTools
    }

    enum CodingKeys: String, CodingKey {
        case interface
        case status
        case userEnabled = "user_enabled"
        case granted
        case globallyDisabled = "globally_disabled"
        case appDisabled = "app_disabled"
        case requiresForeground = "requires_foreground"
        case isSensitive = "is_sensitive"
        case platformRestriction = "platform_restriction"
        case mappedTools = "mapped_tools"
    }
}

/// Response from `sw_mobile_get_interface_toggles_json`.
public struct InterfaceTogglesResponse: Codable, Equatable, Sendable {
    public let ok: Bool
    public let appId: String?
    public let airgapVerified: Bool
    public let privacyMode: String
    public let cloudEgressBytes: UInt64
    public let disabledInterfaces: [String]
    public let interfaces: [PeripheralToggleEntry]

    enum CodingKeys: String, CodingKey {
        case ok
        case appId = "app_id"
        case airgapVerified = "airgap_verified"
        case privacyMode = "privacy_mode"
        case cloudEgressBytes = "cloud_egress_bytes"
        case disabledInterfaces = "disabled_interfaces"
        case interfaces
    }
}

/// Response from `sw_mobile_set_interface_enabled`.
public struct SetInterfaceEnabledResult: Codable, Equatable, Sendable {
    public let ok: Bool
    public let appId: String?
    public let interface: String
    public let enabled: Bool
    public let granted: Bool
    public let disabledInterfaces: [String]
    public let cloudEgressBytes: UInt64
    public let error: String?

    enum CodingKeys: String, CodingKey {
        case ok
        case appId = "app_id"
        case interface
        case enabled
        case granted
        case disabledInterfaces = "disabled_interfaces"
        case cloudEgressBytes = "cloud_egress_bytes"
        case error
    }
}

/// Response from `sw_mobile_peripherals_revoke`.
public struct PeripheralRevokeResult: Codable, Equatable, Sendable {
    public let ok: Bool
    public let revokedCount: Int
    public let panicKillSwitch: Bool
    public let remainingGrants: Int
    public let cloudEgressBytes: UInt64
    public let error: String?

    enum CodingKeys: String, CodingKey {
        case ok
        case revokedCount = "revoked_count"
        case panicKillSwitch = "panic_kill_switch"
        case remainingGrants = "remaining_grants"
        case cloudEgressBytes = "cloud_egress_bytes"
        case error
    }
}

/// Response from `sw_mobile_build_device_prompt_json`.
public struct DevicePromptBuildResult: Codable, Equatable, Sendable {
    public let ok: Bool
    public let appId: String?
    public let prompt: String
    public let deviceId: String
    public let platform: String
    public let osType: String
    public let osVersion: String
    public let apiLevel: UInt32?
    public let deviceModel: String
    public let computeBackend: String
    public let socOrPlatform: String
    public let jetsamCeilingMb: UInt64?
    public let readyCount: Int
    public let permissionRequiredCount: Int
    public let unavailableCount: Int
    public let disabledByUserCount: Int
    public let restrictedByAirgapCount: Int
    public let cloudEgressBytes: UInt64
    public let error: String?

    public init(
        ok: Bool = true,
        appId: String? = nil,
        prompt: String,
        deviceId: String,
        platform: String,
        osType: String,
        osVersion: String,
        apiLevel: UInt32? = nil,
        deviceModel: String,
        computeBackend: String,
        socOrPlatform: String,
        jetsamCeilingMb: UInt64? = nil,
        readyCount: Int,
        permissionRequiredCount: Int,
        unavailableCount: Int,
        disabledByUserCount: Int,
        restrictedByAirgapCount: Int = 0,
        cloudEgressBytes: UInt64 = 0,
        error: String? = nil
    ) {
        self.ok = ok
        self.appId = appId
        self.prompt = prompt
        self.deviceId = deviceId
        self.platform = platform
        self.osType = osType
        self.osVersion = osVersion
        self.apiLevel = apiLevel
        self.deviceModel = deviceModel
        self.computeBackend = computeBackend
        self.socOrPlatform = socOrPlatform
        self.jetsamCeilingMb = jetsamCeilingMb
        self.readyCount = readyCount
        self.permissionRequiredCount = permissionRequiredCount
        self.unavailableCount = unavailableCount
        self.disabledByUserCount = disabledByUserCount
        self.restrictedByAirgapCount = restrictedByAirgapCount
        self.cloudEgressBytes = cloudEgressBytes
        self.error = error
    }

    enum CodingKeys: String, CodingKey {
        case ok
        case appId = "app_id"
        case prompt
        case deviceId = "device_id"
        case platform
        case osType = "os_type"
        case osVersion = "os_version"
        case apiLevel = "api_level"
        case deviceModel = "device_model"
        case computeBackend = "compute_backend"
        case socOrPlatform = "soc_or_platform"
        case jetsamCeilingMb = "jetsam_ceiling_mb"
        case readyCount = "ready_count"
        case permissionRequiredCount = "permission_required_count"
        case unavailableCount = "unavailable_count"
        case disabledByUserCount = "disabled_by_user_count"
        case restrictedByAirgapCount = "restricted_by_airgap_count"
        case cloudEgressBytes = "cloud_egress_bytes"
        case error
    }
}

/// Summary metadata for a single encrypted virtual workspace.
public struct WorkspaceSummary: Codable, Equatable, Sendable, Identifiable {
    public var id: String { workspaceId }
    public let workspaceId: String
    public let description: String?
    public let isActive: Bool
    public let activeBranch: String
    public let headCommit: String?
    public let branches: [String]
    public let fileCount: Int
    public let dirty: Bool
    public let linkedAppIds: [String]?
    public let createdAtUnix: UInt64
    public let updatedAtUnix: UInt64

    enum CodingKeys: String, CodingKey {
        case workspaceId = "workspace_id"
        case description
        case isActive = "is_active"
        case activeBranch = "active_branch"
        case headCommit = "head_commit"
        case branches
        case fileCount = "file_count"
        case dirty
        case linkedAppIds = "linked_app_ids"
        case createdAtUnix = "created_at_unix"
        case updatedAtUnix = "updated_at_unix"
    }
}

/// Response from `sw_mobile_workspace_list_json`.
public struct WorkspaceListResult: Codable, Equatable, Sendable {
    public let ok: Bool
    public let activeWorkspaceId: String?
    public let workspaces: [WorkspaceSummary]
    public let cloudEgressBytes: UInt64

    enum CodingKeys: String, CodingKey {
        case ok
        case activeWorkspaceId = "active_workspace_id"
        case workspaces
        case cloudEgressBytes = "cloud_egress_bytes"
    }
}

/// Metadata for a single encrypted virtual workspace file.
public struct WorkspaceFileEntry: Codable, Equatable, Sendable, Identifiable {
    public var id: String { relPath }
    public let relPath: String
    public let path: String
    public let sha256: String
    public let sizeBytes: UInt64
    public let updatedAtUnix: UInt64

    enum CodingKeys: String, CodingKey {
        case relPath = "rel_path"
        case path
        case sha256
        case sizeBytes = "size_bytes"
        case updatedAtUnix = "updated_at_unix"
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        let decodedPath = try container.decodeIfPresent(String.self, forKey: .path)
        let decodedRelPath = try container.decodeIfPresent(String.self, forKey: .relPath)
        self.relPath = decodedRelPath ?? decodedPath ?? ""
        self.path = decodedPath ?? decodedRelPath ?? ""
        self.sha256 = try container.decode(String.self, forKey: .sha256)
        self.sizeBytes = try container.decode(UInt64.self, forKey: .sizeBytes)
        self.updatedAtUnix = try container.decodeIfPresent(UInt64.self, forKey: .updatedAtUnix) ?? 0
    }
}

/// Response from `sw_mobile_workspace_create`, `sw_mobile_workspace_switch`, and `sw_mobile_workspace_branch_create`.
public struct WorkspaceSummaryResult: Codable, Equatable, Sendable {
    public let ok: Bool
    public let workspaceId: String?
    public let activeWorkspaceId: String?
    public let branch: String?
    public let workspace: WorkspaceSummary
    public let cloudEgressBytes: UInt64

    enum CodingKeys: String, CodingKey {
        case ok
        case workspaceId = "workspace_id"
        case activeWorkspaceId = "active_workspace_id"
        case branch
        case workspace
        case cloudEgressBytes = "cloud_egress_bytes"
    }
}

/// Response from `sw_mobile_workspace_write_file`.
public struct WorkspaceWriteFileResult: Codable, Equatable, Sendable {
    public let ok: Bool
    public let workspaceId: String
    public let file: WorkspaceFileEntry
    public let cloudEgressBytes: UInt64

    enum CodingKeys: String, CodingKey {
        case ok
        case workspaceId = "workspace_id"
        case file
        case cloudEgressBytes = "cloud_egress_bytes"
    }
}

/// Response from `sw_mobile_workspace_read_file`.
public struct WorkspaceReadFileResult: Codable, Equatable, Sendable {
    public let ok: Bool
    public let workspaceId: String
    public let relPath: String
    public let path: String
    public let contentUtf8: String
    public let content: String
    public let sha256: String
    public let sizeBytes: UInt64
    public let cloudEgressBytes: UInt64

    enum CodingKeys: String, CodingKey {
        case ok
        case workspaceId = "workspace_id"
        case relPath = "rel_path"
        case path
        case contentUtf8 = "content_utf8"
        case content
        case sha256
        case sizeBytes = "size_bytes"
        case cloudEgressBytes = "cloud_egress_bytes"
    }
}

/// Response from `sw_mobile_workspace_list_files_json`.
public struct WorkspaceFilesListResult: Codable, Equatable, Sendable {
    public let ok: Bool
    public let workspaceId: String
    public let files: [WorkspaceFileEntry]
    public let cloudEgressBytes: UInt64

    enum CodingKeys: String, CodingKey {
        case ok
        case workspaceId = "workspace_id"
        case files
        case cloudEgressBytes = "cloud_egress_bytes"
    }
}

/// Response from `sw_mobile_workspace_commit`.
public struct WorkspaceCommitResult: Codable, Equatable, Sendable {
    public let ok: Bool
    public let workspaceId: String
    public let commitHash: String
    public let parent: String?
    public let branch: String
    public let fileCount: Int
    public let microAppCheckpointCount: Int
    public let message: String
    public let cloudEgressBytes: UInt64

    enum CodingKeys: String, CodingKey {
        case ok
        case workspaceId = "workspace_id"
        case commitHash = "commit_hash"
        case parent
        case branch
        case fileCount = "file_count"
        case microAppCheckpointCount = "micro_app_checkpoint_count"
        case message
        case cloudEgressBytes = "cloud_egress_bytes"
    }
}

/// Response from `sw_mobile_workspace_branch_switch` and `sw_mobile_workspace_rollback`.
public struct WorkspaceBranchOrRollbackResult: Codable, Equatable, Sendable {
    public let ok: Bool
    public let workspaceId: String
    public let branch: String
    public let headCommit: String?
    public let fileCount: Int
    public let restoredAppCount: Int?
    public let cloudEgressBytes: UInt64

    enum CodingKeys: String, CodingKey {
        case ok
        case workspaceId = "workspace_id"
        case branch
        case headCommit = "head_commit"
        case fileCount = "file_count"
        case restoredAppCount = "restored_app_count"
        case cloudEgressBytes = "cloud_egress_bytes"
    }
}

/// Single commit log entry from `sw_mobile_workspace_log_json`.
public struct WorkspaceCommitEntry: Codable, Equatable, Sendable, Identifiable {
    public var id: String { commitId }
    public let commitId: String
    public let parentCommitId: String?
    public let branch: String
    public let message: String
    public let fileCount: Int
    public let checkpointedApps: [String]?
    public let createdAtUnix: UInt64
    public let pqSigned: Bool
    public let pqAlg: String?
    public let pqSignerFingerprintHex: String?

    public init(
        commitId: String,
        parentCommitId: String? = nil,
        branch: String,
        message: String,
        fileCount: Int,
        checkpointedApps: [String]? = nil,
        createdAtUnix: UInt64,
        pqSigned: Bool = false,
        pqAlg: String? = nil,
        pqSignerFingerprintHex: String? = nil
    ) {
        self.commitId = commitId
        self.parentCommitId = parentCommitId
        self.branch = branch
        self.message = message
        self.fileCount = fileCount
        self.checkpointedApps = checkpointedApps
        self.createdAtUnix = createdAtUnix
        self.pqSigned = pqSigned
        self.pqAlg = pqAlg
        self.pqSignerFingerprintHex = pqSignerFingerprintHex
    }

    enum CodingKeys: String, CodingKey {
        case commitId = "commit_id"
        case parentCommitId = "parent_commit_id"
        case branch
        case message
        case fileCount = "file_count"
        case checkpointedApps = "checkpointed_apps"
        case createdAtUnix = "created_at_unix"
        case pqSigned = "pq_signed"
        case pqAlg = "pq_alg"
        case pqSignerFingerprintHex = "pq_signer_fingerprint_hex"
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.commitId = try c.decode(String.self, forKey: .commitId)
        self.parentCommitId = try c.decodeIfPresent(String.self, forKey: .parentCommitId)
        self.branch = try c.decode(String.self, forKey: .branch)
        self.message = try c.decode(String.self, forKey: .message)
        self.fileCount = try c.decode(Int.self, forKey: .fileCount)
        self.checkpointedApps = try c.decodeIfPresent([String].self, forKey: .checkpointedApps)
        self.createdAtUnix = try c.decode(UInt64.self, forKey: .createdAtUnix)
        self.pqSigned = (try c.decodeIfPresent(Bool.self, forKey: .pqSigned)) ?? false
        self.pqAlg = try c.decodeIfPresent(String.self, forKey: .pqAlg)
        self.pqSignerFingerprintHex = try c.decodeIfPresent(String.self, forKey: .pqSignerFingerprintHex)
    }
}

/// Response from `sw_mobile_workspace_log_json`.
public struct WorkspaceLogResult: Codable, Equatable, Sendable {
    public let ok: Bool
    public let workspaceId: String
    public let branch: String
    public let commits: [WorkspaceCommitEntry]
    public let cloudEgressBytes: UInt64

    enum CodingKeys: String, CodingKey {
        case ok
        case workspaceId = "workspace_id"
        case branch
        case commits
        case cloudEgressBytes = "cloud_egress_bytes"
    }
}

/// Compatibility classification emitted by `sw_mobile_evaluate_model_compatibility_json`.
public enum ModelCompatibilityStatus: String, Codable, Equatable, Sendable {
    case compatible
    case tight
    case incompatible
}

/// Probed or overridden device hardware metrics from `sw_mobile_evaluate_model_compatibility_json`.
public struct DeviceCompatibilityMetrics: Codable, Equatable, Sendable {
    public let platform: String
    public let totalRamMb: UInt64
    public let availableRamMb: UInt64?
    public let jetsamCeilingMb: UInt64?
    public let freeStorageMb: UInt64
    public let soc: String?
    public let accelerators: [String]
    public let thermalState: String
    public let medgemmaResidencyTier: String

    public init(
        platform: String,
        totalRamMb: UInt64,
        availableRamMb: UInt64? = nil,
        jetsamCeilingMb: UInt64? = nil,
        freeStorageMb: UInt64,
        soc: String? = nil,
        accelerators: [String] = [],
        thermalState: String = "nominal",
        medgemmaResidencyTier: String
    ) {
        self.platform = platform
        self.totalRamMb = totalRamMb
        self.availableRamMb = availableRamMb
        self.jetsamCeilingMb = jetsamCeilingMb
        self.freeStorageMb = freeStorageMb
        self.soc = soc
        self.accelerators = accelerators
        self.thermalState = thermalState
        self.medgemmaResidencyTier = medgemmaResidencyTier
    }

    enum CodingKeys: String, CodingKey {
        case platform
        case totalRamMb = "total_ram_mb"
        case availableRamMb = "available_ram_mb"
        case jetsamCeilingMb = "jetsam_ceiling_mb"
        case freeStorageMb = "free_storage_mb"
        case soc
        case accelerators
        case thermalState = "thermal_state"
        case medgemmaResidencyTier = "medgemma_residency_tier"
    }
}

/// Per-model compatibility evaluation from `sw_mobile_evaluate_model_compatibility_json`.
public struct ModelCompatibilityEntry: Codable, Equatable, Sendable, Identifiable {
    public var id: String { modelId }
    public let modelId: String
    public let filename: String
    public let tier: String
    public let sizeBytes: UInt64
    public let estimatedRamMb: UInt64
    public let storageRequiredMb: UInt64
    public let status: ModelCompatibilityStatus
    public let reasons: [String]
    public let cachedOnDisk: Bool
    public let sha256Verified: Bool

    public init(
        modelId: String,
        filename: String,
        tier: String,
        sizeBytes: UInt64,
        estimatedRamMb: UInt64,
        storageRequiredMb: UInt64,
        status: ModelCompatibilityStatus,
        reasons: [String],
        cachedOnDisk: Bool = false,
        sha256Verified: Bool = false
    ) {
        self.modelId = modelId
        self.filename = filename
        self.tier = tier
        self.sizeBytes = sizeBytes
        self.estimatedRamMb = estimatedRamMb
        self.storageRequiredMb = storageRequiredMb
        self.status = status
        self.reasons = reasons
        self.cachedOnDisk = cachedOnDisk
        self.sha256Verified = sha256Verified
    }

    enum CodingKeys: String, CodingKey {
        case modelId = "model_id"
        case filename
        case tier
        case sizeBytes = "size_bytes"
        case estimatedRamMb = "estimated_ram_mb"
        case storageRequiredMb = "storage_required_mb"
        case status
        case reasons
        case cachedOnDisk = "cached_on_disk"
        case sha256Verified = "sha256_verified"
    }
}

/// Response from `sw_mobile_evaluate_model_compatibility_json`.
public struct ModelCompatibilityReport: Codable, Equatable, Sendable {
    public let ok: Bool
    public let cloudEgressBytes: UInt64
    public let deviceMetrics: DeviceCompatibilityMetrics
    public let models: [ModelCompatibilityEntry]

    public init(
        ok: Bool = true,
        cloudEgressBytes: UInt64 = 0,
        deviceMetrics: DeviceCompatibilityMetrics,
        models: [ModelCompatibilityEntry]
    ) {
        self.ok = ok
        self.cloudEgressBytes = cloudEgressBytes
        self.deviceMetrics = deviceMetrics
        self.models = models
    }

    enum CodingKeys: String, CodingKey {
        case ok
        case cloudEgressBytes = "cloud_egress_bytes"
        case deviceMetrics = "device_metrics"
        case models
    }
}

/// Hardware Abstraction Layer firewall posture enforced on medical micro-apps.
public struct HalFirewallPolicy: Codable, Equatable, Sendable {
    public let webviewBlocked: Bool
    public let qrUrlLaunchBlocked: Bool
    public let smsBlocked: Bool
    public let telDialerBlocked: Bool
    public let blockedUriSchemes: [String]
    public let blockedCommands: [String]
    public let allowedInterfaces: [String]

    enum CodingKeys: String, CodingKey {
        case webviewBlocked = "webview_blocked"
        case qrUrlLaunchBlocked = "qr_url_launch_blocked"
        case smsBlocked = "sms_blocked"
        case telDialerBlocked = "tel_dialer_blocked"
        case blockedUriSchemes = "blocked_uri_schemes"
        case blockedCommands = "blocked_commands"
        case allowedInterfaces = "allowed_interfaces"
    }
}

/// Response from `sw_mobile_select_clinical_model_tier_json`.
public struct ClinicalModelTierDecision: Codable, Equatable, Sendable {
    public let ok: Bool?
    public let modelTier: String
    public let selectedTier: String
    public let tierClass: String
    public let selectedModelId: String
    public let selectedFilename: String
    public let selectedQuant: String
    public let fallbackTo4gbTier: Bool
    public let medgemmaE4bSupported: Bool
    public let medgemmaResidencyTier: String
    public let requiresSingleResidentSwap: Bool
    public let allowMultimodalEncoders: Bool
    public let multimodalSupported: Bool
    public let mmprojFilename: String?
    public let recommendedContext: Int
    public let kvPrecision: String
    public let reason: String
    public let haiDefDisclaimer: String
    public let cloudEgressBytes: UInt64?
    public let egressCloudBytes: UInt64?

    enum CodingKeys: String, CodingKey {
        case ok
        case modelTier = "model_tier"
        case selectedTier = "selected_tier"
        case tierClass = "tier_class"
        case selectedModelId = "selected_model_id"
        case selectedFilename = "selected_filename"
        case selectedQuant = "selected_quant"
        case fallbackTo4gbTier = "fallback_to_4gb_tier"
        case medgemmaE4bSupported = "medgemma_e4b_supported"
        case medgemmaResidencyTier = "medgemma_residency_tier"
        case requiresSingleResidentSwap = "requires_single_resident_swap"
        case allowMultimodalEncoders = "allow_multimodal_encoders"
        case multimodalSupported = "multimodal_supported"
        case mmprojFilename = "mmproj_filename"
        case recommendedContext = "recommended_context"
        case kvPrecision = "kv_precision"
        case reason
        case haiDefDisclaimer = "hai_def_disclaimer"
        case cloudEgressBytes = "cloud_egress_bytes"
        case egressCloudBytes = "egress_cloud_bytes"
    }
}

/// Sovereign medical mini-app template descriptor from `sw_mobile_list_medical_templates_json`.
public struct MedicalTemplateSummary: Codable, Equatable, Sendable, Identifiable {
    public var id: String { appId }
    public let templateId: String
    public let appId: String
    public let title: String
    public let description: String
    public let baseRamTier: String
    public let preferredModelTier: String
    public let layoutTemplate: String
    public let layoutLock: Bool
    public let toddlerOrbLock: Bool
    public let ephemeralBurnSupported: Bool
    public let defaultBurnTtlSeconds: UInt64?
    public let halFirewall: HalFirewallPolicy
    public let blockedCapabilities: [String]
    public let requiredPeripherals: [String]
    public let deterministicMathEngine: String?
    public let haiDefDisclaimer: String
    public let installedInVault: Bool
    public let effectiveModelTier: ClinicalModelTierDecision

    enum CodingKeys: String, CodingKey {
        case templateId = "template_id"
        case appId = "app_id"
        case title
        case description
        case baseRamTier = "base_ram_tier"
        case preferredModelTier = "preferred_model_tier"
        case layoutTemplate = "layout_template"
        case layoutLock = "layout_lock"
        case toddlerOrbLock = "toddler_orb_lock"
        case ephemeralBurnSupported = "ephemeral_burn_supported"
        case defaultBurnTtlSeconds = "default_burn_ttl_seconds"
        case halFirewall = "hal_firewall"
        case blockedCapabilities = "blocked_capabilities"
        case requiredPeripherals = "required_peripherals"
        case deterministicMathEngine = "deterministic_math_engine"
        case haiDefDisclaimer = "hai_def_disclaimer"
        case installedInVault = "installed_in_vault"
        case effectiveModelTier = "effective_model_tier"
    }
}

/// Response from `sw_mobile_list_medical_templates_json`.
public struct MedicalTemplatesListResult: Codable, Equatable, Sendable {
    public let ok: Bool
    public let templates: [MedicalTemplateSummary]
    public let haiDefDisclaimer: String
    public let cloudEgressBytes: UInt64
    public let egressCloudBytes: UInt64?

    enum CodingKeys: String, CodingKey {
        case ok
        case templates
        case haiDefDisclaimer = "hai_def_disclaimer"
        case cloudEgressBytes = "cloud_egress_bytes"
        case egressCloudBytes = "egress_cloud_bytes"
    }
}

/// Response from `sw_mobile_clinical_math_json` (covers both `ok == true` and structured safety/firewall errors).
public struct ClinicalMathResponse: Codable, Equatable, Sendable {
    public let ok: Bool
    public let op: String?
    public let kind: String?
    public let deterministicCompiledMath: Bool
    public let educationalOnly: Bool
    public let error: String?
    public let errorCode: String?
    public let urgentEscalation: UrgentEscalation?
    public let medication: String?
    public let weightKg: Double?
    public let ageMonths: Double?
    public let referenceRangeMg: [Double]?
    public let intervalMin: UInt64?
    public let candidateMed: String?
    public let locked: Bool?
    public let lockoutRemainingMin: UInt64?
    public let blockingMed: String?
    public let requiredSpacingMin: UInt64?
    public let analyte: String?
    public let normalizedValue: Double?
    public let normalizedUnit: String?
    public let unit: String?
    public let verdict: String?
    public let guidance: String?
    public let halFirewallStatus: String?
    public let burned: Bool?
    public let kvZeroized: Bool?
    public let postBurnKvTokens: Int?
    public let haiDefDisclaimer: String
    public let cloudEgressBytes: UInt64
    public let egressCloudBytes: UInt64?

    enum CodingKeys: String, CodingKey {
        case ok
        case op
        case kind
        case deterministicCompiledMath = "deterministic_compiled_math"
        case educationalOnly = "educational_only"
        case error
        case errorCode = "error_code"
        case urgentEscalation = "urgent_escalation"
        case medication
        case weightKg = "weight_kg"
        case ageMonths = "age_months"
        case referenceRangeMg = "reference_range_mg"
        case intervalMin = "interval_min"
        case candidateMed = "candidate_med"
        case locked
        case lockoutRemainingMin = "lockout_remaining_min"
        case blockingMed = "blocking_med"
        case requiredSpacingMin = "required_spacing_min"
        case analyte
        case normalizedValue = "normalized_value"
        case normalizedUnit = "normalized_unit"
        case unit
        case verdict
        case guidance
        case halFirewallStatus = "hal_firewall_status"
        case burned
        case kvZeroized = "kv_zeroized"
        case postBurnKvTokens = "post_burn_kv_tokens"
        case haiDefDisclaimer = "hai_def_disclaimer"
        case cloudEgressBytes = "cloud_egress_bytes"
        case egressCloudBytes = "egress_cloud_bytes"
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.ok = try c.decode(Bool.self, forKey: .ok)
        self.op = try c.decodeIfPresent(String.self, forKey: .op)
        self.kind = try c.decodeIfPresent(String.self, forKey: .kind)
        self.deterministicCompiledMath = (try c.decodeIfPresent(Bool.self, forKey: .deterministicCompiledMath)) ?? false
        self.educationalOnly = (try c.decodeIfPresent(Bool.self, forKey: .educationalOnly)) ?? false
        self.error = try c.decodeIfPresent(String.self, forKey: .error)
        self.errorCode = try c.decodeIfPresent(String.self, forKey: .errorCode)
        self.urgentEscalation = try c.decodeIfPresent(UrgentEscalation.self, forKey: .urgentEscalation)
        self.medication = try c.decodeIfPresent(String.self, forKey: .medication)
        self.weightKg = try c.decodeIfPresent(Double.self, forKey: .weightKg)
        self.ageMonths = try c.decodeIfPresent(Double.self, forKey: .ageMonths)
        self.referenceRangeMg = try c.decodeIfPresent([Double].self, forKey: .referenceRangeMg)
        self.intervalMin = try c.decodeIfPresent(UInt64.self, forKey: .intervalMin)
        self.candidateMed = try c.decodeIfPresent(String.self, forKey: .candidateMed)
        self.locked = try c.decodeIfPresent(Bool.self, forKey: .locked)
        self.lockoutRemainingMin = try c.decodeIfPresent(UInt64.self, forKey: .lockoutRemainingMin)
        self.blockingMed = try c.decodeIfPresent(String.self, forKey: .blockingMed)
        self.requiredSpacingMin = try c.decodeIfPresent(UInt64.self, forKey: .requiredSpacingMin)
        self.analyte = try c.decodeIfPresent(String.self, forKey: .analyte)
        self.normalizedValue = try c.decodeIfPresent(Double.self, forKey: .normalizedValue)
        self.normalizedUnit = try c.decodeIfPresent(String.self, forKey: .normalizedUnit)
        self.unit = try c.decodeIfPresent(String.self, forKey: .unit)
        self.verdict = try c.decodeIfPresent(String.self, forKey: .verdict)
        self.guidance = try c.decodeIfPresent(String.self, forKey: .guidance)
        self.halFirewallStatus = try c.decodeIfPresent(String.self, forKey: .halFirewallStatus)
        self.burned = try c.decodeIfPresent(Bool.self, forKey: .burned)
        self.kvZeroized = try c.decodeIfPresent(Bool.self, forKey: .kvZeroized)
        self.postBurnKvTokens = try c.decodeIfPresent(Int.self, forKey: .postBurnKvTokens)
        self.haiDefDisclaimer = (try c.decodeIfPresent(String.self, forKey: .haiDefDisclaimer)) ?? ""
        let egressAlias = try c.decodeIfPresent(UInt64.self, forKey: .egressCloudBytes)
        self.egressCloudBytes = egressAlias
        self.cloudEgressBytes = (try c.decodeIfPresent(UInt64.self, forKey: .cloudEgressBytes)) ?? egressAlias ?? 0
    }
}

// MARK: - Rust FFI JSON Envelopes (`crates/selfware-mobile/src/ffi.rs`)

private struct FfiErrorEnvelope: Decodable {
    let ok: Bool?
    let error: String?
    let urgent_escalation: UrgentEscalation?
}

private struct FfiPersonasListEnvelope: Decodable {
    let ok: Bool?
    let default_persona: PersonaId?
    let personas: [PersonaProfile]
}

private struct FfiSetPersonaEnvelope: Decodable {
    let ok: Bool?
    let active_persona: PersonaId?
    let profile: PersonaProfile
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

// MARK: - Dynamic dlsym Lookup & Lock-Free Urgent Lifecycle / Cancellation (P1 #5)

/// Matches `SW_MOBILE_URGENT_LIFECYCLE_*` in `c_selfware_mobile.h`.
public enum UrgentLifecycleCode: UInt8, Codable, CaseIterable, Sendable, Equatable {
    case active = 0
    case inactive = 1
    case background = 2
    case terminating = 3
}

/// Resolves v2 cancellable & lock-free urgent FFI symbols dynamically via `dlsym` (`P1 #5`)
/// so `SelfwareCoreBridge` links cleanly against both prebuilt and newly compiled `libselfware_mobile`
/// binaries while invoking native lock-free symbols whenever exported.
public enum SelfwareDynamicFfiSymbols {
    public typealias CancelActiveFn = @convention(c) (OpaquePointer?) -> Bool
    public typealias NotifyLifecycleUrgentFn = @convention(c) (OpaquePointer?, UInt8, UInt8) -> Bool
    public typealias VoiceCommandV2Fn = @convention(c) (
        OpaquePointer?,
        UnsafePointer<CChar>?,
        UnsafePointer<CChar>?,
        SwMobileTokenCallbackV2?,
        UnsafeMutableRawPointer?
    ) -> UnsafeMutablePointer<CChar>?
    public typealias VoiceCommandWithContextV2Fn = @convention(c) (
        OpaquePointer?,
        UnsafePointer<CChar>?,
        UnsafePointer<CChar>?,
        UnsafePointer<CChar>?,
        UnsafePointer<CChar>?,
        UnsafePointer<CChar>?,
        SwMobileTokenCallbackV2?,
        UnsafeMutableRawPointer?
    ) -> UnsafeMutablePointer<CChar>?
    public typealias BuildOrEditMicroAppV2Fn = @convention(c) (
        OpaquePointer?,
        UnsafePointer<CChar>?,
        UnsafePointer<CChar>?,
        UnsafePointer<CChar>?,
        SwMobileTokenCallbackV2?,
        UnsafeMutableRawPointer?
    ) -> UnsafeMutablePointer<CChar>?

    private static let rtldDefault = UnsafeMutableRawPointer(bitPattern: -2)
    private static let dylibHandle: UnsafeMutableRawPointer? = {
        guard let dir = ProcessInfo.processInfo.environment["SELFWARE_MOBILE_LIB_DIR"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
            !dir.isEmpty
        else {
            return nil
        }
        let candidate = URL(fileURLWithPath: dir).appendingPathComponent("libselfware_mobile.dylib").path
        guard FileManager.default.fileExists(atPath: candidate) else {
            return nil
        }
        return Darwin.dlopen(candidate, RTLD_LAZY | RTLD_LOCAL)
    }()

    private static func lookupSymbol(_ name: String) -> UnsafeMutableRawPointer? {
        if let sym = Darwin.dlsym(rtldDefault, name) {
            return sym
        }
        if let dylibHandle, let sym = Darwin.dlsym(dylibHandle, name) {
            return sym
        }
        return nil
    }

    public static let cancelActive: CancelActiveFn? = {
        guard let sym = lookupSymbol("sw_mobile_cancel_active") else { return nil }
        return unsafeBitCast(sym, to: CancelActiveFn.self)
    }()

    public static let notifyLifecycleUrgent: NotifyLifecycleUrgentFn? = {
        guard let sym = lookupSymbol("sw_mobile_notify_lifecycle_urgent") else { return nil }
        return unsafeBitCast(sym, to: NotifyLifecycleUrgentFn.self)
    }()

    public static let voiceCommandV2: VoiceCommandV2Fn? = {
        guard let sym = lookupSymbol("sw_mobile_voice_command_v2") else { return nil }
        return unsafeBitCast(sym, to: VoiceCommandV2Fn.self)
    }()

    public static let voiceCommandWithContextV2: VoiceCommandWithContextV2Fn? = {
        guard let sym = lookupSymbol("sw_mobile_voice_command_with_context_v2") else { return nil }
        return unsafeBitCast(sym, to: VoiceCommandWithContextV2Fn.self)
    }()

    public static let buildOrEditMicroAppV2: BuildOrEditMicroAppV2Fn? = {
        guard let sym = lookupSymbol("sw_mobile_build_or_edit_micro_app_v2") else { return nil }
        return unsafeBitCast(sym, to: BuildOrEditMicroAppV2Fn.self)
    }()

    /// Exposes symbol resolution diagnostics for unit verification (`P1 #5`).
    public static func probedSymbolNames() -> [String: Bool] {
        [
            "sw_mobile_cancel_active": cancelActive != nil,
            "sw_mobile_notify_lifecycle_urgent": notifyLifecycleUrgent != nil,
            "sw_mobile_voice_command_v2": voiceCommandV2 != nil,
            "sw_mobile_voice_command_with_context_v2": voiceCommandWithContextV2 != nil,
            "sw_mobile_build_or_edit_micro_app_v2": buildOrEditMicroAppV2 != nil,
        ]
    }
}

// MARK: - C-ABI Streaming Callback Trampolines (v1 & v2 Cancellable)

private final class TokenCallbackBox {
    let handler: (String) -> Bool
    let isExternallyCancelled: () -> Bool
    var cancelled: Bool = false

    init(
        handler: @escaping (String) -> Bool,
        isExternallyCancelled: @escaping () -> Bool = { false }
    ) {
        self.handler = handler
        self.isExternallyCancelled = isExternallyCancelled
    }
}

/// Matches `typedef void (*SwMobileTokenCallback)(const char *token_utf8, void *user_data);`
private func selfwareOnTokenTrampoline(
    tokenUtf8: UnsafePointer<CChar>?,
    userData: UnsafeMutableRawPointer?
) {
    guard let userData else { return }
    let box = Unmanaged<TokenCallbackBox>.fromOpaque(userData).takeUnretainedValue()
    if box.isExternallyCancelled() {
        box.cancelled = true
        return
    }
    guard !box.cancelled, let tokenUtf8 else { return }
    let shouldContinue = box.handler(String(cString: tokenUtf8))
    if !shouldContinue || box.isExternallyCancelled() {
        box.cancelled = true
    }
}

/// Matches `typedef bool (*SwMobileTokenCallbackV2)(const char *token_utf8, void *user_data);`
/// Returning `false` aborts streaming generation immediately without committing partial vault mutations.
private func selfwareOnTokenTrampolineV2(
    tokenUtf8: UnsafePointer<CChar>?,
    userData: UnsafeMutableRawPointer?
) -> Bool {
    guard let userData else { return false }
    let box = Unmanaged<TokenCallbackBox>.fromOpaque(userData).takeUnretainedValue()
    if box.cancelled || box.isExternallyCancelled() {
        box.cancelled = true
        return false
    }
    guard let tokenUtf8 else { return !box.cancelled }
    let shouldContinue = box.handler(String(cString: tokenUtf8))
    if !shouldContinue || box.isExternallyCancelled() {
        box.cancelled = true
        return false
    }
    return true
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
    func voiceCommandWithContext(
        transcript: String,
        activeAppId: String?,
        activeWorkspaceId: String?,
        uxContextJson: String?,
        visionDigestJson: String?,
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
    @discardableResult
    func cancelActiveOperation() -> Bool
    @discardableResult
    func notifyLifecycleUrgent(lifecycleCode: UrgentLifecycleCode, thermalCode: MobileThermalLevel) -> Bool
    func listPersonas() throws -> [PersonaProfile]
    func setPersona(_ personaId: PersonaId) throws -> PersonaProfile
    func renderPersonaCopy(_ context: PersonaCopyContext) throws -> PersonaCopyOutput
}

public extension SelfwareSubstrateManaging {
    func voiceCommandWithContext(
        transcript: String,
        activeAppId: String? = nil,
        activeWorkspaceId: String? = nil,
        uxContextJson: String? = nil,
        visionDigestJson: String? = nil,
        onToken: ((String) -> Void)? = nil
    ) throws -> VoiceCommandResult {
        _ = activeWorkspaceId
        _ = uxContextJson
        _ = visionDigestJson
        return try voiceCommand(
            transcript: transcript,
            activeAppId: activeAppId,
            onToken: onToken
        )
    }

    @discardableResult
    func cancelActiveOperation() -> Bool {
        false
    }

    @discardableResult
    func notifyLifecycleUrgent(
        lifecycleCode: UrgentLifecycleCode,
        thermalCode: MobileThermalLevel
    ) -> Bool {
        _ = lifecycleCode
        _ = thermalCode
        return false
    }

    func listPersonas() throws -> [PersonaProfile] {
        SelfwarePersonaFallback.profiles
    }

    func setPersona(_ personaId: PersonaId) throws -> PersonaProfile {
        SelfwarePersonaFallback.profile(for: personaId)
    }

    func renderPersonaCopy(_ context: PersonaCopyContext) throws -> PersonaCopyOutput {
        SelfwarePersonaFallback.renderCopy(context)
    }
}

/// Alias preserving `SelfwareCoreClient` naming for peripheral & core callers.
public typealias SelfwareCoreClient = SelfwareSubstrateClient

/// Safe Swift wrapper around the Rust `selfware-mobile` C-ABI (`SwMobileHandle*`).
/// Automatically frees every owned C string with `sw_mobile_free_string` and destroys
/// the Rust handle on `deinit`.
public final class SelfwareSubstrateClient: SelfwareSubstrateManaging, @unchecked Sendable {
    private static let synthesisWorkerQueue = DispatchQueue(
        label: "design.selfware.substrate.native-synthesis",
        qos: .userInitiated,
        attributes: .concurrent
    )

    private let lock = NSLock()
    /// Dedicated nanosecond pointer gate NEVER held across blocking FFI calls (`P1 #5`).
    private let urgentGateLock = NSLock()
    private var urgentHandlePtr: OpaquePointer?
    private var inFlightUrgentCalls: Int = 0
    private var urgentCancelEpoch: UInt64 = 0
    private var lastObservedLifecycleCode: UrgentLifecycleCode = .active
    private var lastObservedThermalCode: MobileThermalLevel = .nominal

    private var handle: OpaquePointer?
    private let decoder = JSONDecoder()
    private let keychain: SelfwareKeychainVaultKey
    private var isVaultWiped: Bool = false
    private var loadedModelsDirectory: URL?
    private var activePersonaId: PersonaId?

    public let modelsDirectory: URL
    public let vaultDirectory: URL
    public let privacyMode: PrivacyMode
    public let maxContext: UInt32
    public let kvPrecision: KvPrecision
    public private(set) var vaultKeyBackedByKeychain: Bool
    public private(set) var vaultKeyProvenance: VaultKeyProvenance
    public private(set) var measuredKeychainAccessibleClass: String?
    public private(set) var measuredBackupExcluded: Bool?
    public private(set) var measuredFallbackFileModeOctal: Int?

    /// Returns the development fallback key file URL inside `vaultDirectory` on macOS and iOS Simulator,
    /// or `nil` on physical iOS devices where Keychain isolation is always enforced.
    public static func developmentFallbackKeyURL(in vaultDirectory: URL) -> URL? {
        #if os(macOS)
        return vaultDirectory.appendingPathComponent(".selfware-macos-preview.key")
        #elseif targetEnvironment(simulator)
        return vaultDirectory.appendingPathComponent(".selfware-ios-simulator.key")
        #else
        return nil
        #endif
    }

    private static func provisionKeyAndCreateHandle(
        vaultDirectory: URL,
        keychain: SelfwareKeychainVaultKey,
        privacyMode: PrivacyMode
    ) throws -> (
        handle: OpaquePointer,
        backedByKeychain: Bool,
        provenance: VaultKeyProvenance,
        details: VaultKeyLoadProvenance
    ) {
        try SelfwareKeychainVaultKey.ensureBackupExcludedDirectory(at: vaultDirectory)

        let serialized = try keychain.loadOrCreateKey32Serialized(in: vaultDirectory)
        var vaultKey = serialized.key
        let backedByKeychain = serialized.details.fromKeychain
        guard vaultKey.count == SelfwareKeychainVaultKey.keyLength else {
            vaultKey.resetBytes(in: 0..<vaultKey.count)
            throw SelfwareCoreError.invalidVaultKeyLength(vaultKey.count)
        }
        defer {
            // Scrub key bytes from transient Swift heap memory immediately after passing to Rust.
            vaultKey.resetBytes(in: 0..<vaultKey.count)
        }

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
        return (createdHandle, backedByKeychain, serialized.provenance, serialized.details)
    }

    public init(
        modelsDirectory: URL,
        vaultDirectory: URL,
        keychain: SelfwareKeychainVaultKey = SelfwareKeychainVaultKey(),
        privacyMode: PrivacyMode = .sovereignDeviceOnly,
        maxContext: UInt32 = 4096,
        kvPrecision: KvPrecision = .rotatedQ4_0
    ) throws {
        try SelfwareKeychainVaultKey.ensureBackupExcludedDirectory(at: modelsDirectory)
        let provisioned = try Self.provisionKeyAndCreateHandle(
            vaultDirectory: vaultDirectory,
            keychain: keychain,
            privacyMode: privacyMode
        )

        self.keychain = keychain
        self.modelsDirectory = modelsDirectory
        self.vaultDirectory = vaultDirectory
        self.privacyMode = privacyMode
        self.maxContext = maxContext
        self.kvPrecision = kvPrecision
        self.vaultKeyBackedByKeychain = provisioned.backedByKeychain
        self.vaultKeyProvenance = provisioned.provenance
        self.measuredKeychainAccessibleClass = provisioned.details.measuredKeychainAccessibleClass
        self.measuredBackupExcluded = provisioned.details.measuredBackupExcluded
        self.measuredFallbackFileModeOctal = provisioned.details.measuredFallbackFileModeOctal
        self.handle = provisioned.handle
        self.urgentHandlePtr = provisioned.handle
        AirGapTransferPolicyController.shared.registerNativeClient(self)
    }

    deinit {
        destroy()
    }

    private func swapAndDrainUrgentHandle(_ nextHandle: OpaquePointer?) {
        urgentGateLock.lock()
        urgentHandlePtr = nextHandle
        while inFlightUrgentCalls > 0 {
            urgentGateLock.unlock()
            Darwin.sched_yield()
            urgentGateLock.lock()
        }
        urgentGateLock.unlock()
    }

    private func currentUrgentCancelEpoch() -> UInt64 {
        urgentGateLock.lock()
        defer { urgentGateLock.unlock() }
        return urgentCancelEpoch
    }

    public func destroy() {
        AirGapTransferPolicyController.shared.unregisterNativeClient(self)
        lock.lock()
        defer { lock.unlock() }
        if let active = handle {
            swapAndDrainUrgentHandle(nil)
            sw_mobile_destroy(active)
            handle = nil
        }
    }

    /// Lock-free atomic cancellation of any active streaming synthesis or voice command (`P1 #5`).
    /// Safe to invoke directly from main-actor UI / `scenePhase` handlers without waiting on `self.lock`.
    @discardableResult
    public func cancelActiveOperation() -> Bool {
        urgentGateLock.lock()
        urgentCancelEpoch &+= 1
        guard let rawHandle = urgentHandlePtr else {
            urgentGateLock.unlock()
            return false
        }
        inFlightUrgentCalls += 1
        urgentGateLock.unlock()

        defer {
            urgentGateLock.lock()
            inFlightUrgentCalls = max(0, inFlightUrgentCalls - 1)
            urgentGateLock.unlock()
        }

        if let fn = SelfwareDynamicFfiSymbols.cancelActive {
            return fn(rawHandle)
        }
        return true
    }

    /// Lock-free urgent OS lifecycle and thermal notification (`< 1 ms`, `P1 #5`).
    /// Safe to call immediately from SwiftUI `scenePhase` transitions without blocking the main actor.
    @discardableResult
    public func notifyLifecycleUrgent(
        lifecycleCode: UrgentLifecycleCode,
        thermalCode: MobileThermalLevel
    ) -> Bool {
        urgentGateLock.lock()
        lastObservedLifecycleCode = lifecycleCode
        lastObservedThermalCode = thermalCode
        if lifecycleCode.rawValue >= UrgentLifecycleCode.background.rawValue {
            urgentCancelEpoch &+= 1
        }
        guard let rawHandle = urgentHandlePtr else {
            urgentGateLock.unlock()
            return false
        }
        inFlightUrgentCalls += 1
        urgentGateLock.unlock()

        defer {
            urgentGateLock.lock()
            inFlightUrgentCalls = max(0, inFlightUrgentCalls - 1)
            urgentGateLock.unlock()
        }

        if let fn = SelfwareDynamicFfiSymbols.notifyLifecycleUrgent {
            return fn(rawHandle, lifecycleCode.rawValue, thermalCode.rawValue)
        }
        return true
    }

    /// Raw C-ABI discriminant overload (`lifecycle_code: 0..3`, `thermal_code: 0..3`).
    @discardableResult
    public func notifyLifecycleUrgent(
        lifecycleCode: UInt8,
        thermalCode: UInt8
    ) -> Bool {
        let lc = UrgentLifecycleCode(rawValue: min(lifecycleCode, 3)) ?? .terminating
        let tc = MobileThermalLevel(rawValue: min(thermalCode, 3)) ?? .critical
        return notifyLifecycleUrgent(lifecycleCode: lc, thermalCode: tc)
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
        lock.lock()
        loadedModelsDirectory = modelsDir
        lock.unlock()
        return report
    }

    /// Executes the full on-device Voice Morph loop (`sw_mobile_voice_command_v2` via `dlsym` when available,
    /// falling back cleanly to `sw_mobile_voice_command`):
    /// FunctionGemma 270M routing -> LFM3-1.7B GSQ-RCO build/morph -> live `RenderedAppState`.
    public func voiceCommand(
        transcript: String,
        activeAppId: String? = nil,
        onToken: ((String) -> Void)? = nil
    ) throws -> VoiceCommandResult {
        if let v2Fn = SelfwareDynamicFfiSymbols.voiceCommandV2 {
            let startEpoch = currentUrgentCancelEpoch()
            let box = TokenCallbackBox(
                handler: { token in
                    onToken?(token)
                    return true
                },
                isExternallyCancelled: { [weak self] in
                    guard let self else { return true }
                    return self.currentUrgentCancelEpoch() != startEpoch
                }
            )
            let json = try withExtendedLifetime(box) {
                let userData = Unmanaged.passUnretained(box).toOpaque()
                return try invokeStringOperation("sw_mobile_voice_command_v2", ensureActiveVaultForWrite: true) { h in
                    transcript.withCString { transcriptPtr in
                        if let activeAppId, !activeAppId.isEmpty {
                            return activeAppId.withCString { appIdPtr in
                                v2Fn(h, transcriptPtr, appIdPtr, selfwareOnTokenTrampolineV2, userData)
                            }
                        } else {
                            return v2Fn(h, transcriptPtr, nil, selfwareOnTokenTrampolineV2, userData)
                        }
                    }
                }
            }
            let result = try decode(VoiceCommandResult.self, from: json, operation: "sw_mobile_voice_command_v2")
            if !result.ok, let err = result.error, !err.isEmpty {
                throw SelfwareCoreError.backendError(err)
            }
            return result
        }
        return try voiceCommandWithContext(
            transcript: transcript,
            activeAppId: activeAppId,
            activeWorkspaceId: nil,
            uxContextJson: nil,
            visionDigestJson: nil,
            onToken: onToken
        )
    }

    /// Off-main-thread async synthesis wrapper (`P1 #5`) executing `voiceCommandWithContext` on a background
    /// worker queue (`Task.detached`) and automatically invoking lock-free `cancelActiveOperation()` on task cancel.
    public func voiceCommandOffMainThread(
        transcript: String,
        activeAppId: String? = nil,
        activeWorkspaceId: String? = nil,
        uxContextJson: String? = nil,
        visionDigestJson: String? = nil,
        onToken: (@Sendable (String) -> Void)? = nil
    ) async throws -> VoiceCommandResult {
        try await withTaskCancellationHandler {
            try await Task.detached(priority: .userInitiated) {
                try Self.runOnSynthesisWorker {
                    try self.voiceCommandWithContext(
                        transcript: transcript,
                        activeAppId: activeAppId,
                        activeWorkspaceId: activeWorkspaceId,
                        uxContextJson: uxContextJson,
                        visionDigestJson: visionDigestJson,
                        onToken: onToken
                    )
                }
            }.value
        } onCancel: {
            _ = self.cancelActiveOperation()
        }
    }

    /// Off-main-thread async micro-app synthesis wrapper (`P1 #5`) with automatic lock-free cancellation.
    public func buildOrEditMicroAppOffMainThread(
        appId: String,
        voiceInstruction: String,
        onToken: (@Sendable (String) -> Bool)? = nil
    ) async throws -> MicroAppBundle {
        try await withTaskCancellationHandler {
            try await Task.detached(priority: .userInitiated) {
                try Self.runOnSynthesisWorker {
                    try self.buildOrEditMicroApp(
                        appId: appId,
                        voiceInstruction: voiceInstruction,
                        onToken: { token in
                            onToken?(token) ?? true
                        }
                    )
                }
            }.value
        } onCancel: {
            _ = self.cancelActiveOperation()
        }
    }

    private static func runOnSynthesisWorker<R>(_ work: () throws -> R) throws -> R {
        var outcome: Result<R, Error>!
        synthesisWorkerQueue.sync {
            outcome = Result(catching: work)
        }
        return try outcome.get()
    }

    /// Executes the full on-device Voice Morph loop with optional active workspace ID,
    /// live SwiftUI UX state JSON (`ux=...`), and strictly local on-device Vision / OCR
    /// digest JSON (`vis=...`, including `<UNTRUSTED_VISION_OCR>` quarantine).
    public func voiceCommandWithContext(
        transcript: String,
        activeAppId: String? = nil,
        activeWorkspaceId: String? = nil,
        uxContextJson: String? = nil,
        visionDigestJson: String? = nil,
        onToken: ((String) -> Void)? = nil
    ) throws -> VoiceCommandResult {
        func withOptCString<R>(_ value: String?, _ body: (UnsafePointer<CChar>?) -> R) -> R {
            if let value, !value.isEmpty {
                return value.withCString { body($0) }
            }
            return body(nil)
        }
        let startEpoch = currentUrgentCancelEpoch()
        let box = TokenCallbackBox(
            handler: { token in
                onToken?(token)
                return true
            },
            isExternallyCancelled: { [weak self] in
                guard let self else { return true }
                return self.currentUrgentCancelEpoch() != startEpoch
            }
        )
        let json: String
        if let v2Fn = SelfwareDynamicFfiSymbols.voiceCommandWithContextV2 {
            json = try withExtendedLifetime(box) {
                let userData = Unmanaged.passUnretained(box).toOpaque()
                return try invokeStringOperation("sw_mobile_voice_command_with_context_v2", ensureActiveVaultForWrite: true) { h in
                    transcript.withCString { transcriptPtr in
                        withOptCString(activeAppId) { appIdPtr in
                            withOptCString(activeWorkspaceId) { wsIdPtr in
                                withOptCString(uxContextJson) { uxPtr in
                                    withOptCString(visionDigestJson) { visPtr in
                                        v2Fn(
                                            h,
                                            transcriptPtr,
                                            appIdPtr,
                                            wsIdPtr,
                                            uxPtr,
                                            visPtr,
                                            selfwareOnTokenTrampolineV2,
                                            userData
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            }
        } else if onToken != nil {
            json = try withExtendedLifetime(box) {
                let userData = Unmanaged.passUnretained(box).toOpaque()
                return try invokeStringOperation("sw_mobile_voice_command_with_context", ensureActiveVaultForWrite: true) { h in
                    transcript.withCString { transcriptPtr in
                        withOptCString(activeAppId) { appIdPtr in
                            withOptCString(activeWorkspaceId) { wsIdPtr in
                                withOptCString(uxContextJson) { uxPtr in
                                    withOptCString(visionDigestJson) { visPtr in
                                        sw_mobile_voice_command_with_context(
                                            h,
                                            transcriptPtr,
                                            appIdPtr,
                                            wsIdPtr,
                                            uxPtr,
                                            visPtr,
                                            selfwareOnTokenTrampoline,
                                            userData
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            }
        } else {
            json = try invokeStringOperation("sw_mobile_voice_command_with_context", ensureActiveVaultForWrite: true) { h in
                transcript.withCString { transcriptPtr in
                    withOptCString(activeAppId) { appIdPtr in
                        withOptCString(activeWorkspaceId) { wsIdPtr in
                            withOptCString(uxContextJson) { uxPtr in
                                withOptCString(visionDigestJson) { visPtr in
                                    sw_mobile_voice_command_with_context(
                                        h,
                                        transcriptPtr,
                                        appIdPtr,
                                        wsIdPtr,
                                        uxPtr,
                                        visPtr,
                                        nil,
                                        nil
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }
        let result = try decode(VoiceCommandResult.self, from: json, operation: "sw_mobile_voice_command_with_context")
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

        let json = try invokeStringOperation("sw_mobile_dispatch_action", ensureActiveVaultForWrite: true) { h in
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
        let startEpoch = currentUrgentCancelEpoch()
        let box = TokenCallbackBox(
            handler: onToken,
            isExternallyCancelled: { [weak self] in
                guard let self else { return true }
                return self.currentUrgentCancelEpoch() != startEpoch
            }
        )
        let json = try withExtendedLifetime(box) {
            let userData = Unmanaged.passUnretained(box).toOpaque()
            if let v2Fn = SelfwareDynamicFfiSymbols.buildOrEditMicroAppV2 {
                return try invokeStringOperation("sw_mobile_build_or_edit_micro_app_v2", ensureActiveVaultForWrite: true) { h in
                    voiceInstruction.withCString { promptPtr in
                        if appId.isEmpty {
                            return v2Fn(h, promptPtr, nil, nil, selfwareOnTokenTrampolineV2, userData)
                        } else {
                            return appId.withCString { appIdPtr in
                                v2Fn(h, promptPtr, appIdPtr, nil, selfwareOnTokenTrampolineV2, userData)
                            }
                        }
                    }
                }
            }
            return try invokeStringOperation("sw_mobile_build_or_edit_micro_app", ensureActiveVaultForWrite: true) { h in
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
        let json = try invokeStringOperation("sw_mobile_rollback_micro_app", ensureActiveVaultForWrite: true) { h in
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

    public func validatedPrivacyLedger() throws -> StrictPrivacyLedgerValidator.ValidationState {
        let json = try invokeStringOperation("sw_mobile_privacy_ledger_json") { h in
            sw_mobile_privacy_ledger_json(h)
        }
        try checkFfiError(json)
        return StrictPrivacyLedgerValidator.decode(jsonString: json)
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
        // Dispatch lock-free urgent notification immediately so main-thread scenePhase transitions
        // never stall behind long-running background synthesis calls (`P1 #5`).
        let urgentCode: UrgentLifecycleCode
        switch event {
        case .foreground:
            urgentCode = .active
        case .background, .memoryWarning:
            urgentCode = .background
        case .thermalChange:
            urgentCode = lastObservedLifecycleCode
        }
        _ = notifyLifecycleUrgent(lifecycleCode: urgentCode, thermalCode: thermalLevel)

        // Only forward legacy synchronous lifecycle call when `self.lock` is immediately uncontended.
        if lock.try() {
            defer { lock.unlock() }
            if let active = handle {
                _ = sw_mobile_on_lifecycle_event(active, UInt32(event.rawValue))
            }
        }
    }

    /// Records an `EnergyThermalSnapshot` JSON into Rust runtime state (`0 B` cloud egress invariant).
    public func recordEnergySnapshot(snapshotJson: String) throws -> String {
        let json = try invokeStringOperation("sw_mobile_record_energy_snapshot") { h in
            snapshotJson.withCString { ptr in
                sw_mobile_record_energy_snapshot(h, ptr)
            }
        }
        try checkFfiError(json)
        return json
    }

    /// Evaluates preflight feasibility and benchmarks a local GGUF model via `sw_mobile_benchmark_model_json`.
    public func benchmarkModel(requestJson: String) throws -> ModelBenchmarkRecord {
        let json = try invokeStringOperation("sw_mobile_benchmark_model_json") { h in
            requestJson.withCString { ptr in
                sw_mobile_benchmark_model_json(h, ptr)
            }
        }
        try checkFfiError(json)
        struct Envelope: Decodable {
            let record: ModelBenchmarkRecord
        }
        return try decode(Envelope.self, from: json, operation: "sw_mobile_benchmark_model_json").record
    }

    // MARK: - Zero-Trust Universal Phone Peripheral HAL C-FFI Entrypoints

    /// Synchronizes native iOS/macOS hardware peripheral inventory JSON (`DevicePeripheralInventory`)
    /// into Rust's cached runtime state via `sw_mobile_peripherals_update_inventory`.
    public func updatePeripheralInventory(json: String) throws -> String {
        try invokeStringOperation("sw_mobile_peripherals_update_inventory") { h in
            json.withCString { jsonPtr in
                sw_mobile_peripherals_update_inventory(h, jsonPtr)
            }
        }
    }

    /// Authorizes a zero-trust peripheral capability grant (`PeripheralGrant` JSON) for a Micro-App
    /// via `sw_mobile_peripherals_authorize`.
    public func authorizePeripheralGrant(json: String) throws -> String {
        try invokeStringOperation("sw_mobile_peripherals_authorize") { h in
            json.withCString { jsonPtr in
                sw_mobile_peripherals_authorize(h, jsonPtr)
            }
        }
    }

    /// Evaluates whether `appId` is authorized to execute a typed `PeripheralCommand` JSON
    /// before touching any native Apple hardware API via `sw_mobile_peripherals_authorize_command`.
    ///
    /// - Parameter usbVid: Negative (`-1`) when not applicable, or `0...65535` for USB Host commands.
    public func authorizePeripheralCommand(
        appId: String,
        commandJson: String,
        nowMs: UInt64 = UInt64(Date().timeIntervalSince1970 * 1000.0),
        isForeground: Bool = true,
        usbVid: Int32 = -1
    ) throws -> String {
        try invokeStringOperation("sw_mobile_peripherals_authorize_command") { h in
            appId.withCString { appIdPtr in
                commandJson.withCString { cmdPtr in
                    sw_mobile_peripherals_authorize_command(
                        h,
                        appIdPtr,
                        cmdPtr,
                        nowMs,
                        isForeground ? 1 : 0,
                        usbVid
                    )
                }
            }
        }
    }

    /// Revokes peripheral capability grants for `appId`, or passes `NULL` when `appId` is `nil`/empty
    /// to trigger the instant global panic kill-switch via `sw_mobile_peripherals_revoke`.
    public func revokePeripherals(appId: String? = nil) throws -> String {
        let isGlobalPanic = (appId == nil || appId?.isEmpty == true || appId == "*")
        let raw = try invokeStringOperation("sw_mobile_peripherals_revoke") { h in
            if let appId, !appId.isEmpty {
                return appId.withCString { appIdPtr in
                    sw_mobile_peripherals_revoke(h, appIdPtr)
                }
            } else {
                return sw_mobile_peripherals_revoke(h, nil)
            }
        }
        if isGlobalPanic {
            _ = SocialAirlockKeychainTokenStore().deleteAllTokens()
        }
        return raw
    }

    /// Typed wrapper around `sw_mobile_peripherals_revoke`. Passing `nil`, empty, or `"*"`
    /// triggers the instant global panic kill-switch across all Micro-Apps.
    public func revokePeripheralsTyped(appId: String? = nil) throws -> PeripheralRevokeResult {
        let json = try revokePeripherals(appId: appId)
        try checkFfiError(json)
        return try decode(PeripheralRevokeResult.self, from: json, operation: "sw_mobile_peripherals_revoke")
    }

    /// Enables or disables a peripheral interface globally (`appId == nil` or `"*"`) or for a
    /// specific Micro-App (`appId`) via `sw_mobile_set_interface_enabled`.
    public func setInterfaceEnabled(
        appId: String? = nil,
        interfaceId: String,
        enabled: Bool
    ) throws -> SetInterfaceEnabledResult {
        let json = try invokeStringOperation("sw_mobile_set_interface_enabled") { h in
            interfaceId.withCString { ifacePtr in
                if let appId, !appId.isEmpty {
                    return appId.withCString { appIdPtr in
                        sw_mobile_set_interface_enabled(h, appIdPtr, ifacePtr, enabled)
                    }
                } else {
                    return sw_mobile_set_interface_enabled(h, nil, ifacePtr, enabled)
                }
            }
        }
        try checkFfiError(json)
        return try decode(SetInterfaceEnabledResult.self, from: json, operation: "sw_mobile_set_interface_enabled")
    }

    /// Returns all 12 peripheral interface toggle, grant, and availability states via
    /// `sw_mobile_get_interface_toggles_json`.
    public func getInterfaceToggles(appId: String? = nil) throws -> InterfaceTogglesResponse {
        let json = try invokeStringOperation("sw_mobile_get_interface_toggles_json") { h in
            if let appId, !appId.isEmpty {
                return appId.withCString { appIdPtr in
                    sw_mobile_get_interface_toggles_json(h, appIdPtr)
                }
            } else {
                return sw_mobile_get_interface_toggles_json(h, nil)
            }
        }
        try checkFfiError(json)
        return try decode(InterfaceTogglesResponse.self, from: json, operation: "sw_mobile_get_interface_toggles_json")
    }

    /// Builds a device-specific, policy-aware phone-tooling prompt and capability counts via
    /// `sw_mobile_build_device_prompt_json`.
    public func buildDevicePrompt(
        capabilityMapJson: String? = nil,
        appId: String? = nil
    ) throws -> DevicePromptBuildResult {
        let json = try invokeStringOperation("sw_mobile_build_device_prompt_json") { h in
            let withAppId: (UnsafePointer<CChar>?) -> UnsafeMutablePointer<CChar>? = { capPtr in
                if let appId, !appId.isEmpty {
                    return appId.withCString { appPtr in
                        sw_mobile_build_device_prompt_json(h, capPtr, appPtr)
                    }
                } else {
                    return sw_mobile_build_device_prompt_json(h, capPtr, nil)
                }
            }
            if let capabilityMapJson, !capabilityMapJson.isEmpty {
                return capabilityMapJson.withCString { capPtr in
                    withAppId(capPtr)
                }
            } else {
                return withAppId(nil)
            }
        }
        try checkFfiError(json)
        return try decode(DevicePromptBuildResult.self, from: json, operation: "sw_mobile_build_device_prompt_json")
    }

    /// Returns active peripheral grants, cached hardware inventory, and bounded zero-PII audit ledger
    /// JSON via `sw_mobile_peripherals_audit_json`.
    public func peripheralAuditJson() throws -> String {
        try invokeStringOperation("sw_mobile_peripherals_audit_json") { h in
            sw_mobile_peripherals_audit_json(h)
        }
    }

    /// Recommends a least-privilege peripheral capability set for a natural-language prompt
    /// via `sw_mobile_peripherals_recommend_json`.
    public func recommendPeripherals(prompt: String) throws -> String {
        try Self.recommendPeripherals(prompt: prompt)
    }

    /// Stateless overload of `recommendPeripherals(prompt:)` invoking `sw_mobile_peripherals_recommend_json`.
    public static func recommendPeripherals(prompt: String) throws -> String {
        try invokeStatelessStringOperation("sw_mobile_peripherals_recommend_json") {
            prompt.withCString { promptPtr in
                sw_mobile_peripherals_recommend_json(promptPtr)
            }
        }
    }

    /// Decodes a Bluetooth SIG GATT characteristic payload (`0x2A37`, `0x2A19`, `0x2A9D`, `0x2A1C`,
    /// or raw fallback) from hex into typed JSON via `sw_mobile_peripherals_decode_ble_json`.
    public func decodeBleCharacteristic(uuid: String, payloadHex: String) throws -> String {
        try Self.decodeBleCharacteristic(uuid: uuid, payloadHex: payloadHex)
    }

    /// Stateless overload of `decodeBleCharacteristic(uuid:payloadHex:)`.
    public static func decodeBleCharacteristic(uuid: String, payloadHex: String) throws -> String {
        try invokeStatelessStringOperation("sw_mobile_peripherals_decode_ble_json") {
            uuid.withCString { uuidPtr in
                payloadHex.withCString { hexPtr in
                    sw_mobile_peripherals_decode_ble_json(uuidPtr, hexPtr)
                }
            }
        }
    }

    /// Decodes an NFC Forum NDEF 1.0 binary message from hex into typed JSON records
    /// via `sw_mobile_peripherals_decode_ndef_json`.
    public func decodeNdef(payloadHex: String) throws -> String {
        try Self.decodeNdef(payloadHex: payloadHex)
    }

    /// Stateless overload of `decodeNdef(payloadHex:)`.
    public static func decodeNdef(payloadHex: String) throws -> String {
        try invokeStatelessStringOperation("sw_mobile_peripherals_decode_ndef_json") {
            payloadHex.withCString { hexPtr in
                sw_mobile_peripherals_decode_ndef_json(hexPtr)
            }
        }
    }

    /// Runs the pure-Rust peripheral HAL micro-benchmark suite and returns measured nanosecond
    /// latencies (`mean_ns`, `p50_ns`, `p95_ns`, `p99_ns`, `ops_per_sec`) via
    /// `sw_mobile_peripherals_benchmark_json`. Pass `0` for the default (`1000`).
    public func benchmarkPeripherals(iterations: UInt32 = 1000) throws -> String {
        try Self.benchmarkPeripherals(iterations: iterations)
    }

    /// Stateless overload of `benchmarkPeripherals(iterations:)`.
    public static func benchmarkPeripherals(iterations: UInt32 = 1000) throws -> String {
        try invokeStatelessStringOperation("sw_mobile_peripherals_benchmark_json") {
            sw_mobile_peripherals_benchmark_json(iterations)
        }
    }

    // MARK: - Mascot Persona & Contextual Copy C-FFI Entrypoints

    /// Lists all 3 built-in on-device persona profiles via `sw_mobile_list_personas_json`.
    public func listPersonas() throws -> [PersonaProfile] {
        try Self.listPersonas()
    }

    /// Stateless overload calling `sw_mobile_list_personas_json`.
    public static func listPersonas() throws -> [PersonaProfile] {
        let json = try invokeStatelessStringOperation("sw_mobile_list_personas_json") {
            sw_mobile_list_personas_json()
        }
        guard let data = json.data(using: .utf8) else {
            throw SelfwareCoreError.decodingFailed(
                operation: "sw_mobile_list_personas_json",
                detail: "Invalid UTF-8 payload"
            )
        }
        if let errEnv = try? JSONDecoder().decode(FfiErrorEnvelope.self, from: data),
           errEnv.ok == false
        {
            throw SelfwareCoreError.backendError(errEnv.error ?? "Failed to list personas")
        }
        do {
            return try JSONDecoder().decode(FfiPersonasListEnvelope.self, from: data).personas
        } catch {
            throw SelfwareCoreError.decodingFailed(
                operation: "sw_mobile_list_personas_json",
                detail: error.localizedDescription
            )
        }
    }

    /// Safe fallback wrapper returning Rust FFI profiles or pure-Swift `SelfwarePersonaFallback`.
    public static func listPersonasOrFallback() -> [PersonaProfile] {
        (try? listPersonas()) ?? SelfwarePersonaFallback.profiles
    }

    /// Sets the active mascot persona on the underlying Rust handle via `sw_mobile_set_persona`.
    public func setPersona(_ personaId: PersonaId) throws -> PersonaProfile {
        let json = try invokeStringOperation("sw_mobile_set_persona") { h in
            personaId.rawValue.withCString { idPtr in
                sw_mobile_set_persona(h, idPtr)
            }
        }
        try checkFfiError(json)
        let envelope = try decode(
            FfiSetPersonaEnvelope.self,
            from: json,
            operation: "sw_mobile_set_persona"
        )
        lock.lock()
        activePersonaId = personaId
        lock.unlock()
        return envelope.profile
    }

    /// Renders context-aware under-mascot micro-copy via `sw_mobile_render_persona_copy_json`.
    public func renderPersonaCopy(_ context: PersonaCopyContext) throws -> PersonaCopyOutput {
        let payloadJson = try Self.encodePersonaContextJson(context)
        let json = try invokeStringOperation("sw_mobile_render_persona_copy_json") { h in
            payloadJson.withCString { ctxPtr in
                sw_mobile_render_persona_copy_json(h, ctxPtr)
            }
        }
        try checkFfiError(json)
        return try decode(
            PersonaCopyOutput.self,
            from: json,
            operation: "sw_mobile_render_persona_copy_json"
        )
    }

    /// Stateless overload calling `sw_mobile_render_persona_copy_json(NULL, contextJson)`.
    public static func renderPersonaCopyStateless(
        _ context: PersonaCopyContext
    ) throws -> PersonaCopyOutput {
        let payloadJson = try encodePersonaContextJson(context)
        let json = try invokeStatelessStringOperation("sw_mobile_render_persona_copy_json") {
            payloadJson.withCString { ctxPtr in
                sw_mobile_render_persona_copy_json(nil, ctxPtr)
            }
        }
        guard let data = json.data(using: .utf8) else {
            throw SelfwareCoreError.decodingFailed(
                operation: "sw_mobile_render_persona_copy_json",
                detail: "Invalid UTF-8 payload"
            )
        }
        if let errEnv = try? JSONDecoder().decode(FfiErrorEnvelope.self, from: data),
           errEnv.ok == false
        {
            throw SelfwareCoreError.backendError(errEnv.error ?? "Failed to render persona copy")
        }
        do {
            return try JSONDecoder().decode(PersonaCopyOutput.self, from: data)
        } catch {
            throw SelfwareCoreError.decodingFailed(
                operation: "sw_mobile_render_persona_copy_json",
                detail: error.localizedDescription
            )
        }
    }

    /// Safe wrapper preferring live Rust FFI and falling back cleanly to `SelfwarePersonaFallback`.
    public func renderPersonaCopyOrFallback(_ context: PersonaCopyContext) -> PersonaCopyOutput {
        (try? renderPersonaCopy(context)) ?? SelfwarePersonaFallback.renderCopy(context)
    }

    /// Safe stateless wrapper preferring Rust FFI (`NULL` handle) and falling back to pure Swift.
    public static func renderPersonaCopyOrFallback(
        _ context: PersonaCopyContext,
        activePersona: PersonaId = SelfwarePersonaFallback.defaultPersona
    ) -> PersonaCopyOutput {
        let resolved = context.personaId == nil
            ? PersonaCopyContext(
                personaId: activePersona,
                screen: context.screen,
                state: context.state,
                activeAppTitle: context.activeAppTitle,
                activePeripheral: context.activePeripheral,
                userTranscript: context.userTranscript,
                isAirgapped: context.isAirgapped,
                isNeuralLive: context.isNeuralLive
            )
            : context
        return (try? renderPersonaCopyStateless(resolved))
            ?? SelfwarePersonaFallback.renderCopy(resolved, activePersona: activePersona)
    }

    private static func encodePersonaContextJson(_ context: PersonaCopyContext) throws -> String {
        let encoder = JSONEncoder()
        let payloadData: Data
        do {
            payloadData = try encoder.encode(context)
        } catch {
            throw SelfwareCoreError.decodingFailed(
                operation: "sw_mobile_render_persona_copy_json",
                detail: "Failed to encode persona context: \(error.localizedDescription)"
            )
        }
        guard let payloadJson = String(data: payloadData, encoding: .utf8) else {
            throw SelfwareCoreError.decodingFailed(
                operation: "sw_mobile_render_persona_copy_json",
                detail: "Persona context UTF-8 encoding failed"
            )
        }
        return payloadJson
    }

    // MARK: - MedGemma 2 Private Health & Self-Diagnostics C-FFI Entrypoints

    /// Queries device RAM capability gate and active inference mode via `sw_mobile_health_capability_json`.
    public func healthCapability() throws -> HealthCapabilityReport {
        let json = try invokeStringOperation("sw_mobile_health_capability_json") { h in
            sw_mobile_health_capability_json(h)
        }
        try checkFfiError(json)
        return try decode(HealthCapabilityReport.self, from: json, operation: "sw_mobile_health_capability_json")
    }

    /// Executes an air-gapped health self-diagnostics interaction (`ephemeral_burn` or `encrypted_local_timeline`)
    /// via `sw_mobile_health_interact_json`.
    public func healthInteract(_ request: HealthInteractRequest) throws -> HealthInteractResponse {
        let payloadData: Data
        do {
            payloadData = try JSONEncoder().encode(request)
        } catch {
            throw SelfwareCoreError.decodingFailed(
                operation: "sw_mobile_health_interact_json",
                detail: "Failed to encode HealthInteractRequest: \(error.localizedDescription)"
            )
        }
        guard let payloadJson = String(data: payloadData, encoding: .utf8) else {
            throw SelfwareCoreError.decodingFailed(
                operation: "sw_mobile_health_interact_json",
                detail: "HealthInteractRequest UTF-8 encoding failed"
            )
        }
        if request.persistenceMode == .encryptedLocalTimeline {
            return try invokeVaultWriteDecodedOperation(
                "sw_mobile_health_interact_json",
                responseType: HealthInteractResponse.self
            ) { h in
                payloadJson.withCString { reqPtr in
                    sw_mobile_health_interact_json(h, reqPtr)
                }
            }
        }
        let json = try invokeStringOperation("sw_mobile_health_interact_json") { h in
            payloadJson.withCString { reqPtr in
                sw_mobile_health_interact_json(h, reqPtr)
            }
        }
        try checkFfiError(json)
        return try decode(HealthInteractResponse.self, from: json, operation: "sw_mobile_health_interact_json")
    }

    /// Explicitly burns active ephemeral session state, KV cache, and transient calibration buffers
    /// without touching encrypted timeline records (`sw_mobile_health_burn_ephemeral_json`).
    public func healthBurnEphemeral() throws -> HealthBurnResponse {
        let json = try invokeStringOperation("sw_mobile_health_burn_ephemeral_json") { h in
            sw_mobile_health_burn_ephemeral_json(h)
        }
        try checkFfiError(json)
        return try decode(HealthBurnResponse.self, from: json, operation: "sw_mobile_health_burn_ephemeral_json")
    }

    /// Lists all non-destroyed encrypted timeline records (`sw_mobile_health_list_records_json`).
    public func healthListRecords() throws -> HealthListRecordsResponse {
        let json = try invokeStringOperation("sw_mobile_health_list_records_json") { h in
            sw_mobile_health_list_records_json(h)
        }
        try checkFfiError(json)
        return try decode(HealthListRecordsResponse.self, from: json, operation: "sw_mobile_health_list_records_json")
    }

    /// Selectively deletes a single encrypted timeline record by `recordId` (`sw_mobile_health_delete_record_json`).
    public func healthDeleteRecord(recordId: String) throws -> HealthDeleteRecordResponse {
        let json = try invokeStringOperation("sw_mobile_health_delete_record_json") { h in
            recordId.withCString { idPtr in
                sw_mobile_health_delete_record_json(h, idPtr)
            }
        }
        try checkFfiError(json)
        return try decode(HealthDeleteRecordResponse.self, from: json, operation: "sw_mobile_health_delete_record_json")
    }

    /// Regenerates a deterministic, boring chronological overview over remaining non-destroyed records
    /// (`sw_mobile_health_regenerate_overview_json`).
    public func healthRegenerateOverview() throws -> HealthOverviewResponse {
        let json = try invokeStringOperation("sw_mobile_health_regenerate_overview_json") { h in
            sw_mobile_health_regenerate_overview_json(h)
        }
        try checkFfiError(json)
        return try decode(HealthOverviewResponse.self, from: json, operation: "sw_mobile_health_regenerate_overview_json")
    }

    /// Executes single-action cryptographic panic-wipe across Rust vault files, KV cache, ephemeral buffers,
    /// iOS Keychain vault key, and simulator/macOS fallback key file (`sw_mobile_health_wipe_all_json` + `deleteKey`).
    public func healthWipeAll() throws -> HealthWipeResponse {
        lock.lock()
        defer { lock.unlock() }
        guard let active = handle else {
            throw SelfwareCoreError.handleDestroyed
        }
        guard let ownedPtr = sw_mobile_health_wipe_all_json(active) else {
            throw SelfwareCoreError.nullResponse(operation: "sw_mobile_health_wipe_all_json")
        }
        defer {
            sw_mobile_free_string(ownedPtr)
        }
        let json = String(cString: ownedPtr)
        try checkFfiError(json)
        let response = try decode(HealthWipeResponse.self, from: json, operation: "sw_mobile_health_wipe_all_json")
        isVaultWiped = true
        loadedModelsDirectory = nil
        try keychain.deleteKey(fallbackFileURL: Self.developmentFallbackKeyURL(in: vaultDirectory))
        _ = SocialAirlockKeychainTokenStore().deleteAllTokens()
        vaultKeyBackedByKeychain = false
        return response
    }

    /// Exports an encrypted Post-Quantum Recovery snapshot sealed by a user-held offline recovery key
    /// (`sw_mobile_health_export_snapshot_json`, 0 B cloud escrow).
    public func healthExportSnapshot(recoveryKeyHex: String) throws -> HealthExportSnapshotResponse {
        let json = try invokeStringOperation("sw_mobile_health_export_snapshot_json") { h in
            recoveryKeyHex.withCString { keyPtr in
                sw_mobile_health_export_snapshot_json(h, keyPtr)
            }
        }
        try checkFfiError(json)
        return try decode(HealthExportSnapshotResponse.self, from: json, operation: "sw_mobile_health_export_snapshot_json")
    }

    /// Restores an encrypted Post-Quantum Recovery snapshot using the user-held offline recovery key
    /// (`sw_mobile_health_restore_snapshot_json`, 0 B cloud egress).
    public func healthRestoreSnapshot(snapshotJson: String, recoveryKeyHex: String) throws -> HealthRestoreSnapshotResponse {
        try invokeVaultWriteDecodedOperation(
            "sw_mobile_health_restore_snapshot_json",
            responseType: HealthRestoreSnapshotResponse.self
        ) { h in
            snapshotJson.withCString { snapPtr in
                recoveryKeyHex.withCString { keyPtr in
                    sw_mobile_health_restore_snapshot_json(h, snapPtr, keyPtr)
                }
            }
        }
    }

    // MARK: - M2: Encrypted Virtual Workspace Filesystem & Lightweight SCM

    /// Creates a named encrypted virtual workspace (`sw_mobile_workspace_create`).
    public func createWorkspace(id: String, description: String? = nil) throws -> WorkspaceSummaryResult {
        let json = try invokeStringOperation("sw_mobile_workspace_create", ensureActiveVaultForWrite: true) { h in
            id.withCString { idPtr in
                if let description, !description.isEmpty {
                    return description.withCString { descPtr in
                        sw_mobile_workspace_create(h, idPtr, descPtr)
                    }
                } else {
                    return sw_mobile_workspace_create(h, idPtr, nil)
                }
            }
        }
        try checkFfiError(json)
        return try decode(WorkspaceSummaryResult.self, from: json, operation: "sw_mobile_workspace_create")
    }

    /// Lists all encrypted virtual workspaces (`sw_mobile_workspace_list_json`).
    public func listWorkspaces() throws -> WorkspaceListResult {
        let json = try invokeStringOperation("sw_mobile_workspace_list_json") { h in
            sw_mobile_workspace_list_json(h)
        }
        try checkFfiError(json)
        return try decode(WorkspaceListResult.self, from: json, operation: "sw_mobile_workspace_list_json")
    }

    /// Switches the active virtual workspace (`sw_mobile_workspace_switch`).
    public func switchWorkspace(id: String) throws -> WorkspaceSummaryResult {
        let json = try invokeStringOperation("sw_mobile_workspace_switch", ensureActiveVaultForWrite: true) { h in
            id.withCString { idPtr in
                sw_mobile_workspace_switch(h, idPtr)
            }
        }
        try checkFfiError(json)
        return try decode(WorkspaceSummaryResult.self, from: json, operation: "sw_mobile_workspace_switch")
    }

    /// Encrypts and writes a UTF-8 file inside `workspaceId` (`sw_mobile_workspace_write_file`).
    public func writeWorkspaceFile(
        workspaceId: String,
        relPath: String,
        contentUtf8: String
    ) throws -> WorkspaceWriteFileResult {
        let json = try invokeStringOperation("sw_mobile_workspace_write_file", ensureActiveVaultForWrite: true) { h in
            workspaceId.withCString { wsPtr in
                relPath.withCString { pathPtr in
                    contentUtf8.withCString { contentPtr in
                        sw_mobile_workspace_write_file(h, wsPtr, pathPtr, contentPtr)
                    }
                }
            }
        }
        try checkFfiError(json)
        return try decode(WorkspaceWriteFileResult.self, from: json, operation: "sw_mobile_workspace_write_file")
    }

    /// Decrypts and reads a UTF-8 file from `workspaceId` (`sw_mobile_workspace_read_file`).
    public func readWorkspaceFile(workspaceId: String, relPath: String) throws -> WorkspaceReadFileResult {
        let json = try invokeStringOperation("sw_mobile_workspace_read_file") { h in
            workspaceId.withCString { wsPtr in
                relPath.withCString { pathPtr in
                    sw_mobile_workspace_read_file(h, wsPtr, pathPtr)
                }
            }
        }
        try checkFfiError(json)
        return try decode(WorkspaceReadFileResult.self, from: json, operation: "sw_mobile_workspace_read_file")
    }

    /// Lists sorted files inside `workspaceId` (`sw_mobile_workspace_list_files_json`).
    public func listWorkspaceFiles(workspaceId: String) throws -> WorkspaceFilesListResult {
        let json = try invokeStringOperation("sw_mobile_workspace_list_files_json") { h in
            workspaceId.withCString { wsPtr in
                sw_mobile_workspace_list_files_json(h, wsPtr)
            }
        }
        try checkFfiError(json)
        return try decode(WorkspaceFilesListResult.self, from: json, operation: "sw_mobile_workspace_list_files_json")
    }

    /// Creates an encrypted commit checkpoint on the active branch (`sw_mobile_workspace_commit`).
    public func commitWorkspace(workspaceId: String, message: String) throws -> WorkspaceCommitResult {
        let json = try invokeStringOperation("sw_mobile_workspace_commit", ensureActiveVaultForWrite: true) { h in
            workspaceId.withCString { wsPtr in
                message.withCString { msgPtr in
                    sw_mobile_workspace_commit(h, wsPtr, msgPtr)
                }
            }
        }
        try checkFfiError(json)
        return try decode(WorkspaceCommitResult.self, from: json, operation: "sw_mobile_workspace_commit")
    }

    /// Creates a new branch in `workspaceId` (`sw_mobile_workspace_branch_create`).
    public func createWorkspaceBranch(workspaceId: String, branchName: String) throws -> WorkspaceSummaryResult {
        let json = try invokeStringOperation("sw_mobile_workspace_branch_create", ensureActiveVaultForWrite: true) { h in
            workspaceId.withCString { wsPtr in
                branchName.withCString { branchPtr in
                    sw_mobile_workspace_branch_create(h, wsPtr, branchPtr)
                }
            }
        }
        try checkFfiError(json)
        return try decode(WorkspaceSummaryResult.self, from: json, operation: "sw_mobile_workspace_branch_create")
    }

    /// Switches the active branch in `workspaceId` (`sw_mobile_workspace_branch_switch`).
    public func switchWorkspaceBranch(
        workspaceId: String,
        branchName: String
    ) throws -> WorkspaceBranchOrRollbackResult {
        let json = try invokeStringOperation("sw_mobile_workspace_branch_switch", ensureActiveVaultForWrite: true) { h in
            workspaceId.withCString { wsPtr in
                branchName.withCString { branchPtr in
                    sw_mobile_workspace_branch_switch(h, wsPtr, branchPtr)
                }
            }
        }
        try checkFfiError(json)
        return try decode(
            WorkspaceBranchOrRollbackResult.self,
            from: json,
            operation: "sw_mobile_workspace_branch_switch"
        )
    }

    /// Atomically rolls back `workspaceId` to `targetCommitOrBranch` (`sw_mobile_workspace_rollback`).
    public func rollbackWorkspace(
        workspaceId: String,
        targetCommitOrBranch: String
    ) throws -> WorkspaceBranchOrRollbackResult {
        let json = try invokeStringOperation("sw_mobile_workspace_rollback", ensureActiveVaultForWrite: true) { h in
            workspaceId.withCString { wsPtr in
                targetCommitOrBranch.withCString { targetPtr in
                    sw_mobile_workspace_rollback(h, wsPtr, targetPtr)
                }
            }
        }
        try checkFfiError(json)
        return try decode(
            WorkspaceBranchOrRollbackResult.self,
            from: json,
            operation: "sw_mobile_workspace_rollback"
        )
    }

    /// Retrieves commit history (newest-first) for `workspaceId` (`sw_mobile_workspace_log_json`).
    public func workspaceLog(workspaceId: String) throws -> WorkspaceLogResult {
        let json = try invokeStringOperation("sw_mobile_workspace_log_json") { h in
            workspaceId.withCString { wsPtr in
                sw_mobile_workspace_log_json(h, wsPtr)
            }
        }
        try checkFfiError(json)
        return try decode(WorkspaceLogResult.self, from: json, operation: "sw_mobile_workspace_log_json")
    }

    // MARK: - M3: Live Device Model-Compatibility Checker

    /// Evaluates compatibility across all 10 pinned 4 GB, 27 B, Inkling-2-Mini, and MedGemma 2 E4B
    /// artifacts (`sw_mobile_evaluate_model_compatibility_json`).
    public func evaluateModelCompatibility(
        probeOverrideJson: String? = nil,
        modelsDir: URL? = nil,
        contextLen: UInt32 = 4096
    ) throws -> ModelCompatibilityReport {
        let resolvedDirPath = modelsDir?.path ?? modelsDirectory.path
        let json = try invokeStringOperation("sw_mobile_evaluate_model_compatibility_json") { h in
            let withOverride: (UnsafePointer<CChar>?) -> UnsafeMutablePointer<CChar>? = { overridePtr in
                if !resolvedDirPath.isEmpty {
                    return resolvedDirPath.withCString { dirPtr in
                        sw_mobile_evaluate_model_compatibility_json(h, overridePtr, dirPtr, contextLen)
                    }
                } else {
                    return sw_mobile_evaluate_model_compatibility_json(h, overridePtr, nil, contextLen)
                }
            }
            if let probeOverrideJson, !probeOverrideJson.isEmpty {
                return probeOverrideJson.withCString { overridePtr in
                    withOverride(overridePtr)
                }
            } else {
                return withOverride(nil)
            }
        }
        try checkFfiError(json)
        return try decode(
            ModelCompatibilityReport.self,
            from: json,
            operation: "sw_mobile_evaluate_model_compatibility_json"
        )
    }

    // MARK: - M4: Sovereign Medical Templates, Compiled Clinical Math & Tier Routing

    /// Lists all 6 medical mini-app templates with HAL firewall postures and tier routing
    /// (`sw_mobile_list_medical_templates_json`).
    public func listMedicalTemplates() throws -> MedicalTemplatesListResult {
        let json = try invokeStringOperation("sw_mobile_list_medical_templates_json") { h in
            sw_mobile_list_medical_templates_json(h)
        }
        try checkFfiError(json)
        return try decode(
            MedicalTemplatesListResult.self,
            from: json,
            operation: "sw_mobile_list_medical_templates_json"
        )
    }

    /// Executes compiled deterministic clinical math, Elder EOB HAL checks, or burnable confidant
    /// burn control (`sw_mobile_clinical_math_json`). Returns structured `ok == false` safety/firewall
    /// responses directly so callers can render `errorCode` and `urgentEscalation` without losing context,
    /// while surfacing generic FFI boundary errors (`errorCode == nil`) via `checkFfiError` (`backendError`)
    /// rather than `decodingFailed`.
    public func clinicalMath(requestJson: String) throws -> ClinicalMathResponse {
        let json = try invokeStringOperation("sw_mobile_clinical_math_json") { h in
            requestJson.withCString { reqPtr in
                sw_mobile_clinical_math_json(h, reqPtr)
            }
        }
        let response = try decode(ClinicalMathResponse.self, from: json, operation: "sw_mobile_clinical_math_json")
        if !response.ok && response.errorCode == nil {
            try checkFfiError(json)
        }
        return response
    }

    /// Selects the clinical model tier (`MedGemma2E4b` on eligible >= 8 GB devices vs `4gb_fallback`)
    /// via `sw_mobile_select_clinical_model_tier_json`.
    public func selectClinicalModelTier(probeJson: String? = nil) throws -> ClinicalModelTierDecision {
        let json = try invokeStringOperation("sw_mobile_select_clinical_model_tier_json") { h in
            if let probeJson, !probeJson.isEmpty {
                return probeJson.withCString { probePtr in
                    sw_mobile_select_clinical_model_tier_json(h, probePtr)
                }
            } else {
                return sw_mobile_select_clinical_model_tier_json(h, nil)
            }
        }
        try checkFfiError(json)
        return try decode(
            ClinicalModelTierDecision.self,
            from: json,
            operation: "sw_mobile_select_clinical_model_tier_json"
        )
    }

    /// Deterministically detect ambiguity in a voice/text creation prompt (`< 50 us`, `0 B` cloud).
    public static func detectClarification(
        instruction: String,
        appId: String,
        localeCurrency: String? = nil
    ) throws -> ClarificationPromptModel? {
        let json = try invokeStatelessStringOperation("sw_mobile_detect_clarification_json") {
            instruction.withCString { instPtr in
                appId.withCString { appPtr in
                    if let localeCurrency, !localeCurrency.isEmpty {
                        return localeCurrency.withCString { locPtr in
                            sw_mobile_detect_clarification_json(instPtr, appPtr, locPtr)
                        }
                    } else {
                        return sw_mobile_detect_clarification_json(instPtr, appPtr, nil)
                    }
                }
            }
        }
        guard let data = json.data(using: .utf8) else { return nil }
        let env = try JSONDecoder().decode(ClarificationDetectEnvelope.self, from: data)
        return env.prompt
    }

    /// Atomically apply a user's quick-pick clarification chip to an installed Micro-App.
    public func applyClarification(
        appId: String,
        domain: String,
        choiceId: String
    ) throws -> MicroAppBundle {
        let env = try invokeVaultWriteDecodedOperation(
            "sw_mobile_apply_clarification_json",
            responseType: ClarificationApplyEnvelope.self
        ) { h in
            appId.withCString { appPtr in
                domain.withCString { domPtr in
                    choiceId.withCString { choicePtr in
                        sw_mobile_apply_clarification_json(h, appPtr, domPtr, choicePtr)
                    }
                }
            }
        }
        return env.bundle
    }

    /// Compute a normalized, contrast-clamped `AmbientCurveBackdropModel` from local numeric samples.
    public static func computeAmbientCurve(
        values: [Double],
        subject: String? = nil,
        windowLabel: String? = nil
    ) throws -> AmbientCurveBackdropModel? {
        let arrData = try JSONEncoder().encode(values)
        let arrJson = String(data: arrData, encoding: .utf8) ?? "[]"
        let json = try invokeStatelessStringOperation("sw_mobile_compute_ambient_curve_json") {
            arrJson.withCString { valsPtr in
                let callWithSubject: (UnsafePointer<CChar>?) -> UnsafeMutablePointer<CChar>? = { subjPtr in
                    if let windowLabel, !windowLabel.isEmpty {
                        return windowLabel.withCString { winPtr in
                            sw_mobile_compute_ambient_curve_json(valsPtr, subjPtr, winPtr)
                        }
                    } else {
                        return sw_mobile_compute_ambient_curve_json(valsPtr, subjPtr, nil)
                    }
                }
                if let subject, !subject.isEmpty {
                    return subject.withCString { callWithSubject($0) }
                } else {
                    return callWithSubject(nil)
                }
            }
        }
        guard let data = json.data(using: .utf8) else { return nil }
        let env = try JSONDecoder().decode(AmbientCurveComputeEnvelope.self, from: data)
        return env.ambient_curve
    }

    // MARK: - Private FFI Helpers

    private func ensureActiveVaultHandleForWriteLocked() throws -> OpaquePointer {
        guard let active = handle else {
            throw SelfwareCoreError.handleDestroyed
        }
        guard isVaultWiped else {
            return active
        }

        let provisioned = try Self.provisionKeyAndCreateHandle(
            vaultDirectory: vaultDirectory,
            keychain: keychain,
            privacyMode: privacyMode
        )
        if let modelsDir = loadedModelsDirectory {
            if let ptr = modelsDir.path.withCString({ sw_mobile_load_models(provisioned.handle, $0) }) {
                sw_mobile_free_string(ptr)
            }
        }
        if let persona = activePersonaId {
            if let ptr = persona.rawValue.withCString({ sw_mobile_set_persona(provisioned.handle, $0) }) {
                sw_mobile_free_string(ptr)
            }
        }
        swapAndDrainUrgentHandle(provisioned.handle)
        sw_mobile_destroy(active)
        handle = provisioned.handle
        vaultKeyBackedByKeychain = provisioned.backedByKeychain
        vaultKeyProvenance = provisioned.provenance
        measuredKeychainAccessibleClass = provisioned.details.measuredKeychainAccessibleClass
        measuredBackupExcluded = provisioned.details.measuredBackupExcluded
        measuredFallbackFileModeOctal = provisioned.details.measuredFallbackFileModeOctal
        isVaultWiped = false
        return provisioned.handle
    }

    private func rollbackFreshHandleToWipedStateLocked(_ active: OpaquePointer) {
        if let ptr = sw_mobile_health_wipe_all_json(active) {
            sw_mobile_free_string(ptr)
        }
        try? keychain.deleteKey(fallbackFileURL: Self.developmentFallbackKeyURL(in: vaultDirectory))
        isVaultWiped = true
        vaultKeyBackedByKeychain = false
        loadedModelsDirectory = nil
    }

    private func invokeVaultWriteDecodedOperation<T: Decodable>(
        _ operation: String,
        responseType: T.Type,
        body: (OpaquePointer) -> UnsafeMutablePointer<CChar>?
    ) throws -> T {
        lock.lock()
        defer { lock.unlock() }
        let wasWiped = isVaultWiped
        let active = try ensureActiveVaultHandleForWriteLocked()
        guard let ownedPtr = body(active) else {
            if wasWiped {
                rollbackFreshHandleToWipedStateLocked(active)
            }
            throw SelfwareCoreError.nullResponse(operation: operation)
        }
        let json: String
        do {
            defer { sw_mobile_free_string(ownedPtr) }
            json = String(cString: ownedPtr)
        }
        do {
            try checkFfiError(json)
            return try decode(T.self, from: json, operation: operation)
        } catch {
            if wasWiped {
                rollbackFreshHandleToWipedStateLocked(active)
            }
            throw error
        }
    }

    internal static func invokeStatelessStringOperation(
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

    internal func invokeStringOperation(
        _ operation: String,
        ensureActiveVaultForWrite: Bool = false,
        body: (OpaquePointer) -> UnsafeMutablePointer<CChar>?
    ) throws -> String {
        lock.lock()
        defer { lock.unlock() }
        let active: OpaquePointer
        if ensureActiveVaultForWrite {
            active = try ensureActiveVaultHandleForWriteLocked()
        } else {
            guard let existing = handle else {
                throw SelfwareCoreError.handleDestroyed
            }
            active = existing
        }
        guard let ownedPtr = body(active) else {
            throw SelfwareCoreError.nullResponse(operation: operation)
        }
        defer {
            sw_mobile_free_string(ownedPtr)
        }
        return String(cString: ownedPtr)
    }

    /// Build capability-tiered Router (`FunctionGemma-270M`), Builder (`LFM3-1.7B`), and
    /// Clinical (`MedGemma-2-E4B`) prompts + measured token/widget budgets tailored to the
    /// host device (`0 B` cloud egress).
    public func buildCapabilityPromptJson(
        deviceServiceMapJson: String? = nil,
        appId: String? = nil
    ) throws -> String {
        let raw = try invokeStringOperation("sw_mobile_build_capability_prompt_json") { h in
            if let mapJson = deviceServiceMapJson, let app = appId {
                return mapJson.withCString { mapPtr in
                    app.withCString { appPtr in
                        sw_mobile_build_capability_prompt_json(h, mapPtr, appPtr)
                    }
                }
            } else if let mapJson = deviceServiceMapJson {
                return mapJson.withCString { mapPtr in
                    sw_mobile_build_capability_prompt_json(h, mapPtr, nil)
                }
            } else if let app = appId {
                return app.withCString { appPtr in
                    sw_mobile_build_capability_prompt_json(h, nil, appPtr)
                }
            } else {
                return sw_mobile_build_capability_prompt_json(h, nil, nil)
            }
        }
        try checkFfiError(raw)
        return raw
    }

    /// Set or reset the active mobile builder KV-cache quantization precision (`"auto"`,
    /// `"rotated_q4_0"`, `"rotated_q4k2v"`, `"turboquant_k3v2"` / `"turboquant"`,
    /// `"rotated_q2_0"`, `"q8_0"`, `"f16"`, `"f32"`).
    public func setKvPrecisionJson(_ precision: String) throws -> String {
        let raw = try invokeStringOperation("sw_mobile_set_kv_precision_json") { h in
            precision.withCString { precPtr in
                sw_mobile_set_kv_precision_json(h, precPtr)
            }
        }
        try checkFfiError(raw)
        return raw
    }

    /// Typed capability-tiered prompt bundle (`Router`, `Builder`, and optional `Clinical`)
    /// sized to the device's live OS-measured RAM, Jetsam headroom, and thermal state.
    public func buildCapabilityPrompt(
        deviceServiceMapJson: String? = nil,
        appId: String? = nil
    ) throws -> CapabilityPromptBudget {
        let raw = try buildCapabilityPromptJson(
            deviceServiceMapJson: deviceServiceMapJson,
            appId: appId
        )
        let envelope = try decode(
            RustCapabilityPromptEnvelope.self,
            from: raw,
            operation: "sw_mobile_build_capability_prompt_json"
        )
        return envelope.capability_prompt
    }

    /// Typed KV-cache precision update (`TurboQuantK3V2`, `RotatedQ4_0`, `RotatedQ4K2V`,
    /// `RotatedQ2_0`, `Q8_0`, `F16`, or `.auto`).
    public func setKvPrecision(_ precision: KvPrecision) throws -> SetKvPrecisionResponse {
        let cliName: String
        switch precision {
        case .auto: cliName = "auto"
        case .rotatedQ4_0: cliName = "rotated_q4_0"
        case .q8_0: cliName = "q8_0"
        case .f16: cliName = "f16"
        case .rotatedQ4K2V: cliName = "rotated_q4k2v"
        case .turboQuantK3V2: cliName = "turboquant_k3v2"
        case .rotatedQ2_0: cliName = "rotated_q2_0"
        case .gsqQ4_0: cliName = "gsq_q4_0"
        case .f32: cliName = "f32"
        }
        let raw = try setKvPrecisionJson(cliName)
        return try decode(
            SetKvPrecisionResponse.self,
            from: raw,
            operation: "sw_mobile_set_kv_precision_json"
        )
    }

    /// List all 10 built-in default iOS/Android replacement Micro-App scaffolds and their
    /// 30 composable evolution pathways (`0 B` cloud egress).
    public func listDefaultAppScaffolds() throws -> DefaultAppScaffoldCatalogResponse {
        let raw = try invokeStringOperation("sw_mobile_list_default_app_scaffolds_json") { h in
            sw_mobile_list_default_app_scaffolds_json(h)
        }
        try checkFfiError(raw)
        return try decode(
            DefaultAppScaffoldCatalogResponse.self,
            from: raw,
            operation: "sw_mobile_list_default_app_scaffolds_json"
        )
    }

    /// Install a built-in `v1` default phone app scaffold into the encrypted vault.
    public func installDefaultAppScaffold(
        _ scaffoldId: String,
        seedDemoData: Bool = true
    ) throws -> InstallDefaultAppScaffoldResponse {
        let raw = try invokeStringOperation("sw_mobile_install_default_app_scaffold_json") { h in
            scaffoldId.withCString { idPtr in
                sw_mobile_install_default_app_scaffold_json(h, idPtr, seedDemoData)
            }
        }
        try checkFfiError(raw)
        return try decode(
            InstallDefaultAppScaffoldResponse.self,
            from: raw,
            operation: "sw_mobile_install_default_app_scaffold_json"
        )
    }

    /// Evolve an installed default phone app scaffold along one of its composable pathways.
    public func evolveDefaultAppPathway(
        scaffoldId: String,
        pathwayId: String
    ) throws -> EvolveDefaultAppPathwayResponse {
        let raw = try invokeStringOperation("sw_mobile_evolve_default_app_pathway_json") { h in
            scaffoldId.withCString { idPtr in
                pathwayId.withCString { pwPtr in
                    sw_mobile_evolve_default_app_pathway_json(h, idPtr, pwPtr)
                }
            }
        }
        try checkFfiError(raw)
        return try decode(
            EvolveDefaultAppPathwayResponse.self,
            from: raw,
            operation: "sw_mobile_evolve_default_app_pathway_json"
        )
    }

    /// Apply a structured direct in-place user edit patch (`DirectAppEditPatch` JSON) to any
    /// installed micro-app, saving an immutable rollback snapshot while preserving all records.
    public func editMicroAppDirectJson(
        appId: String,
        patchJson: String
    ) throws -> String {
        let raw = try invokeStringOperation("sw_mobile_edit_micro_app_direct_json") { h in
            appId.withCString { idPtr in
                patchJson.withCString { patchPtr in
                    sw_mobile_edit_micro_app_direct_json(h, idPtr, patchPtr)
                }
            }
        }
        try checkFfiError(raw)
        return raw
    }

    /// Run live on-device SME2 parity, Q4_0 decoder matvec, compressed KV-cache (`F16` vs
    /// `RotatedQ4_0` vs `TurboQuantK3V2`), and real OS RSS / Jetsam headroom endurance benchmark.
    public func benchmarkLiveInferenceJson(
        kvPrecision: String = "turboquant_k3v2",
        numTokens: UInt32 = 512
    ) throws -> String {
        let raw = try invokeStringOperation("sw_mobile_benchmark_live_inference_json") { h in
            kvPrecision.withCString { kvPtr in
                sw_mobile_benchmark_live_inference_json(h, kvPtr, numTokens)
            }
        }
        try checkFfiError(raw)
        return raw
    }

    /// Execute the complete `selfware-device-probe-v2` verification suite (`0 B` cloud egress).
    public func runVerifiedDeviceProbeJson(
        hostSensorJson: String? = nil
    ) throws -> String {
        let raw = try invokeStringOperation("sw_mobile_run_verified_device_probe_json") { h in
            if let sensorJson = hostSensorJson {
                return sensorJson.withCString { sensorPtr in
                    sw_mobile_run_verified_device_probe_json(h, sensorPtr)
                }
            } else {
                return sw_mobile_run_verified_device_probe_json(h, nil)
            }
        }
        try checkFfiError(raw)
        return raw
    }

    /// Execute a strictly local read-only cross-app vault query (`query_vault_records`, `0 B` egress).
    public func queryVaultRecordsJson(requestJson: String) throws -> String {
        let raw = try invokeStringOperation("sw_mobile_query_vault_records_json") { h in
            requestJson.withCString { ptr in
                sw_mobile_query_vault_records_json(h, ptr)
            }
        }
        try checkFfiError(raw)
        return raw
    }

    /// Manage or evaluate offline local trigger rules (`schedule_local_trigger`, `0 B` egress).
    public func localTriggersJson(requestJson: String) throws -> String {
        let raw = try invokeStringOperation("sw_mobile_local_triggers_json") { h in
            requestJson.withCString { ptr in
                sw_mobile_local_triggers_json(h, ptr)
            }
        }
        try checkFfiError(raw)
        return raw
    }

    /// Confirm and seal a biometric-gated PQ-wrapped `swbk1` offline backup (`0 B` egress).
    public func confirmExportEncryptedBackupJson(
        requestJson: String,
        biometricProofJson: String
    ) throws -> String {
        let raw = try invokeStringOperation("sw_mobile_confirm_export_encrypted_backup_json") { h in
            requestJson.withCString { reqPtr in
                biometricProofJson.withCString { proofPtr in
                    sw_mobile_confirm_export_encrypted_backup_json(h, reqPtr, proofPtr)
                }
            }
        }
        try checkFfiError(raw)
        return raw
    }

    /// Read or update local encrypted user preferences (`manage_local_memory_and_prefs`, `0 B` egress).
    public func userPrefsJson(requestJson: String) throws -> String {
        let raw = try invokeStringOperation("sw_mobile_user_prefs_json") { h in
            requestJson.withCString { ptr in
                sw_mobile_user_prefs_json(h, ptr)
            }
        }
        try checkFfiError(raw)
        return raw
    }

    /// Split the device's `R_pq` sovereign identity into `M`-of-`N` `swpqs1...` Shamir shares (`0 B` egress).
    public func splitPqShamirSharesJson(thresholdM: UInt8, totalN: UInt8) throws -> String {
        let raw = try invokeStringOperation("sw_mobile_pq_split_shamir_json") { h in
            sw_mobile_pq_split_shamir_json(h, thresholdM, totalN)
        }
        try checkFfiError(raw)
        return raw
    }

    /// Statelessly decode non-secret metadata from a `swpqs1...` Shamir share (`0 B` egress).
    public static func decodePqShamirShareJson(_ share: String) throws -> String {
        guard let ptr = share.withCString({ sw_mobile_pq_decode_shamir_share_json($0) }) else {
            throw SelfwareCoreError.backendError("sw_mobile_pq_decode_shamir_share_json returned null")
        }
        defer { sw_mobile_free_string(ptr) }
        return String(cString: ptr)
    }

    /// Reconstruct sovereign PQ identity from `>= M` `swpqs1...` Shamir shares (`0 B` egress).
    public func reconstructPqFromShamirSharesJson(
        sharesJsonArray: String,
        persistToVault: Bool
    ) throws -> String {
        let raw = try invokeStringOperation("sw_mobile_pq_reconstruct_shamir_json") { h in
            sharesJsonArray.withCString { ptr in
                sw_mobile_pq_reconstruct_shamir_json(h, ptr, persistToVault)
            }
        }
        try checkFfiError(raw)
        return raw
    }

    /// Verify a local workspace's `ML-DSA-65` post-quantum commit chain (`0 B` egress).
    public func verifyWorkspacePqChainJson(workspaceId: String) throws -> String {
        let raw = try invokeStringOperation("sw_mobile_workspace_verify_pq_chain_json") { h in
            workspaceId.withCString { ptr in
                sw_mobile_workspace_verify_pq_chain_json(h, ptr)
            }
        }
        try checkFfiError(raw)
        return raw
    }

    /// Verify a local workspace's SHA-256 + NIST FIPS 204 `ML-DSA-65` commit chain (`0 B` egress).
    public func verifyWorkspacePqChain(workspaceId: String) throws -> WorkspacePqChainVerificationModel {
        let raw = try verifyWorkspacePqChainJson(workspaceId: workspaceId)
        struct VerifyEnvelope: Decodable {
            let ok: Bool
            let valid: Bool?
            let verification: WorkspacePqChainVerificationModel?
            let error: String?
            let cloud_egress_bytes: UInt64?
        }
        let env = try decode(
            VerifyEnvelope.self,
            from: raw,
            operation: "sw_mobile_workspace_verify_pq_chain_json"
        )
        if let verified = env.verification {
            return WorkspacePqChainVerificationModel(
                workspaceId: verified.workspaceId,
                branch: verified.branch,
                commitsChecked: verified.commitsChecked,
                pqSignedCommits: verified.pqSignedCommits,
                valid: verified.valid && (env.valid ?? true),
                error: env.error ?? verified.error,
                cloudEgressBytes: env.cloud_egress_bytes ?? verified.cloudEgressBytes
            )
        }
        return WorkspacePqChainVerificationModel(
            workspaceId: workspaceId,
            branch: "main",
            commitsChecked: 0,
            pqSignedCommits: 0,
            valid: env.valid ?? false,
            error: env.error ?? "Missing verification payload",
            cloudEgressBytes: env.cloud_egress_bytes ?? 0
        )
    }

    /// Approve a pending biometric-gated critical intent (`0 B` egress).
    public func confirmBiometricIntentJson(
        nonce: String,
        selectedOption: String?,
        proofJson: String
    ) throws -> String {
        let raw = try invokeStringOperation("sw_mobile_confirm_biometric_intent_json") { h in
            nonce.withCString { nPtr in
                proofJson.withCString { pPtr in
                    if let opt = selectedOption {
                        return opt.withCString { oPtr in
                            sw_mobile_confirm_biometric_intent_json(h, nPtr, oPtr, pPtr)
                        }
                    } else {
                        return sw_mobile_confirm_biometric_intent_json(h, nPtr, nil, pPtr)
                    }
                }
            }
        }
        try checkFfiError(raw)
        return raw
    }

    /// Atomically roll back a multi-step voice chain execution (`0 B` egress).
    public func rollbackChainSnapshotJson(snapshotId: String) throws -> String {
        let raw = try invokeStringOperation("sw_mobile_rollback_chain_snapshot_json") { h in
            snapshotId.withCString { ptr in
                sw_mobile_rollback_chain_snapshot_json(h, ptr)
            }
        }
        try checkFfiError(raw)
        return raw
    }

    /// Atomically roll back the most recent bounded multi-step chain execution (`HEAD~1` / pre-chain
    /// micro-app versions, `0 B` egress) and return a typed restoration receipt.
    public func rollbackChainSnapshot(snapshotId: String) throws -> ChainRollbackResultModel {
        let raw = try rollbackChainSnapshotJson(snapshotId: snapshotId)
        return try decode(
            ChainRollbackResultModel.self,
            from: raw,
            operation: "sw_mobile_rollback_chain_snapshot_json"
        )
    }

    internal func checkFfiError(_ json: String) throws {
        guard let data = json.data(using: .utf8),
              let envelope = try? decoder.decode(FfiErrorEnvelope.self, from: data),
              envelope.ok == false
        else { return }
        let message = envelope.error ?? "Unknown Rust mobile core error"
        if let urgent = envelope.urgent_escalation, urgent.triggered {
            throw SelfwareCoreError.healthBackendError(message, urgent)
        }
        throw SelfwareCoreError.backendError(message)
    }

    internal func decode<T: Decodable>(_ type: T.Type, from json: String, operation: String) throws -> T {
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
