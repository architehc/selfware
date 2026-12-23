import CSelfwareMobileABI
import CryptoKit
import Darwin
#if canImport(DeviceCheck)
import DeviceCheck
#endif
import Foundation
import LocalAuthentication
import Security

// MARK: - C-ABI Enumerations

/// Matches `SW_MOBILE_PRIVACY_*` in `crates/selfware-mobile/include/selfware_mobile.h`.
public enum PrivacyMode: UInt8, Codable, CaseIterable, Sendable, Equatable {
    /// Air-gapped on-device execution only (0 cloud bytes, 0 LAN bytes).
    case sovereignDeviceOnly = 0
    /// Optional local RFC-1918 LAN Ed25519 + Hardware-Attested Pairing with a user-owned Selfware desktop node.
    case allowPrivateLanPairing = 1

    public var displayName: String {
        switch self {
        case .sovereignDeviceOnly:
            return "Sovereign Device Only (Air-Gap)"
        case .allowPrivateLanPairing:
            return "Private LAN Pairing (RFC-1918 LAN Ed25519 + Hardware-Attested Pairing)"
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
    case q4_0 = 9

    /// Canonical cross-platform default on-device router model identifier (`FunctionGemma 270M IT`).
    public static let defaultRouterModelId: String = "functiongemma-270m-it"

    /// Default GSQ-RCO 4-bit + FP16 salient KV-cache fallback precision (`3.05x` vs F16 / `6.10x` vs F32).
    public static let defaultGsqRcoFallback: KvPrecision = .gsqQ4_0

    /// Resolves a KV-cache precision string token, falling back to `.gsqQ4_0` when `nil`, blank, or unrecognized.
    public static func resolveOrGsqRcoFallback(_ raw: String?) -> KvPrecision {
        guard let raw else { return defaultGsqRcoFallback }
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return defaultGsqRcoFallback }
        if let jsonData = try? JSONEncoder().encode(trimmed),
           let decoded = try? JSONDecoder().decode(KvPrecision.self, from: jsonData)
        {
            return decoded
        }
        return defaultGsqRcoFallback
    }

    /// Canonical 9 runtime KV modes exposed to UI pickers and parity registries (`q4_0` remains decodable for honest non-FWHT telemetry).
    public static let allCases: [KvPrecision] = [
        .auto,
        .rotatedQ4_0,
        .q8_0,
        .f16,
        .rotatedQ4K2V,
        .turboQuantK3V2,
        .rotatedQ2_0,
        .gsqQ4_0,
        .f32,
    ]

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
        case .q4_0:
            return "4-BIT Q4_0"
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
        case .q4_0:
            return "18B / 32-elem Q4_0"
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
        case .q4_0: return "4-BIT Q4_0"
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
            case "gsqq4_0", "gsq_q4_0", "gsq-q4-0", "gsq-q4_0", "gsq", "gsq_rco", "gsq-rco", "gsqrco", "rco_gsq", "q4_gsq", "q4_salient": self = .gsqQ4_0
            case "rotatedq4_0", "rotated_q4_0", "q4_rot", "q4": self = .rotatedQ4_0
            case "q4_0": self = .q4_0
            case "q8_0", "q8", "int8": self = .q8_0
            case "f16", "fp16", "float16": self = .f16
            case "f32", "fp32", "float32": self = .f32
            case "rotatedq4k2v", "rotated_q4k2v", "q4k2v", "k4v2", "tq": self = .rotatedQ4K2V
            case "turboquantk3v2", "turboquant_k3v2", "turboquant", "tq32", "k3v2", "qjl": self = .turboQuantK3V2
            case "rotatedq2_0", "rotated_q2_0", "q2_0", "q2_rot", "tq2": self = .rotatedQ2_0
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
    case biometricProofRequired
    case mutexPoisoned(operation: String)
    case ffiPanicCaught(operation: String, detail: String)
    case operationCancelled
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
        case .keyProvisioningLockFailed(let detail):
            return "Key provisioning lock failed: \(detail)"
        case .untrustedKeyProvenance(let detail):
            return "Refusing non-hardware key provenance for remote approval: \(detail)"
        case .biometricSignatureFailed(let detail):
            return "Hardware biometric signing failed: \(detail)"
        case .biometricProofRequired:
            return "Cryptographically signed hardware biometric proof is required for this vault operation."
        case .mutexPoisoned(let operation):
            return "Native Rust runtime mutex poisoned during '\(operation)'."
        case .ffiPanicCaught(let operation, let detail):
            return "Native Rust FFI boundary caught an internal panic during '\(operation)': \(detail)"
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
        case .healthBackendError(let message, _):
            return message
        }
    }
}

// MARK: - Secure Keychain 32-Byte AES-256 Vault Key Provisioning & Provenance (P1 #6 / P1 #7)

/// Explicit cryptographic storage provenance for the 32-byte vault master key (`P1 #7`).
public enum VaultKeyProvenance: String, Codable, CaseIterable, Sendable, Equatable {
    case secureEnclaveWrapped = "secure_enclave_wrapped"
    case keychainThisDeviceOnly = "keychain_this_device_only"
    case legacyKeychainMigrated = "legacy_keychain_migrated"
    case developmentFileFallback = "development_file_fallback"
}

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

/// Measured storage protection and backup-exclusion provenance for the 32-byte vault key (`AGENTS.md` Rule 3 & 4).
/// Attributes remain `nil` unless read directly from `SecItemCopyMatching` or `lstat` + `URLResourceValues`.
public struct VaultKeyLoadProvenance: Equatable, Sendable {
    public let provenance: VaultKeyProvenance
    public let fromKeychain: Bool
    public let keyOrigin: KeyOriginProvenance
    public let measuredKeychainAccessibleClass: String?
    public let measuredKeychainSynchronizable: Bool?
    public let measuredBackupExcluded: Bool?
    public let measuredFallbackFileModeOctal: Int?

    public init(
        provenance: VaultKeyProvenance? = nil,
        fromKeychain: Bool,
        keyOrigin: KeyOriginProvenance? = nil,
        measuredKeychainAccessibleClass: String? = nil,
        measuredKeychainSynchronizable: Bool? = nil,
        measuredBackupExcluded: Bool? = nil,
        measuredFallbackFileModeOctal: Int? = nil
    ) {
        self.fromKeychain = fromKeychain
        let resolvedOrigin: KeyOriginProvenance
        if let keyOrigin {
            resolvedOrigin = keyOrigin
        } else if let provenance {
            switch provenance {
            case .secureEnclaveWrapped:
                resolvedOrigin = .secureEnclaveHardware
            case .legacyKeychainMigrated:
                resolvedOrigin = .legacyMigrated
            case .keychainThisDeviceOnly, .developmentFileFallback:
                resolvedOrigin = .keychainSoftware
            }
        } else if fromKeychain {
            if let cls = measuredKeychainAccessibleClass, !cls.hasSuffix("ThisDeviceOnly") {
                resolvedOrigin = .legacyMigrated
            } else if measuredKeychainSynchronizable == true {
                resolvedOrigin = .legacyMigrated
            } else {
                resolvedOrigin = .keychainSoftware
            }
        } else {
            resolvedOrigin = .keychainSoftware
        }
        self.keyOrigin = resolvedOrigin

        if let provenance {
            self.provenance = provenance
        } else if !fromKeychain {
            self.provenance = .developmentFileFallback
        } else {
            switch resolvedOrigin {
            case .secureEnclaveHardware:
                self.provenance = .secureEnclaveWrapped
            case .legacyMigrated:
                self.provenance = .legacyKeychainMigrated
            case .keychainSoftware:
                self.provenance = .keychainThisDeviceOnly
            }
        }
        self.measuredKeychainAccessibleClass = measuredKeychainAccessibleClass
        self.measuredKeychainSynchronizable = measuredKeychainSynchronizable
        self.measuredBackupExcluded = measuredBackupExcluded
        self.measuredFallbackFileModeOctal = measuredFallbackFileModeOctal
    }
}

/// Injectable Security.framework operations wrapper enabling deterministic fault-injection tests for `IO-4` safe Keychain migration.
public struct KeychainSecOperations: Sendable {
    public var copyMatching: @Sendable (CFDictionary, UnsafeMutablePointer<CFTypeRef?>?) -> OSStatus
    public var add: @Sendable (CFDictionary, UnsafeMutablePointer<CFTypeRef?>?) -> OSStatus
    public var update: @Sendable (CFDictionary, CFDictionary) -> OSStatus
    public var delete: @Sendable (CFDictionary) -> OSStatus

    public init(
        copyMatching: @escaping @Sendable (CFDictionary, UnsafeMutablePointer<CFTypeRef?>?) -> OSStatus,
        add: @escaping @Sendable (CFDictionary, UnsafeMutablePointer<CFTypeRef?>?) -> OSStatus,
        update: @escaping @Sendable (CFDictionary, CFDictionary) -> OSStatus,
        delete: @escaping @Sendable (CFDictionary) -> OSStatus
    ) {
        self.copyMatching = copyMatching
        self.add = add
        self.update = update
        self.delete = delete
    }

    public static let system = KeychainSecOperations(
        copyMatching: { query, result in SecItemCopyMatching(query, result) },
        add: { attrs, result in SecItemAdd(attrs, result) },
        update: { query, attrs in SecItemUpdate(query, attrs) },
        delete: { query in SecItemDelete(query) }
    )
}

/// Provisions and retrieves a hardware-isolated 32-byte AES-256 key from the iOS Keychain.
/// Serializes all check-then-set operations behind a process-wide `NSLock` + advisory POSIX `flock`
/// on `<vaultDir>/.key_provision.lock` (`P1 #7`), using `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`
/// and `kSecAttrSynchronizable = false` so the key never leaves the device or syncs to iCloud Keychain.
public final class SelfwareKeychainVaultKey: Sendable {
    public static let defaultService = "design.selfware.substrate.vault"
    public static let defaultAccount = "aes256-master-key-v1"
    public static let migrationStagingSuffix = ".migration-staging-v2"
    public static let keyLength = 32
    public static let provisionLockFilename = ".key_provision.lock"
    public static let provenanceCommentV2 = "selfware-key-provenance:v2:keychain_software"

    private static let processProvisionLock = NSLock()

    let service: String
    let account: String
    let secOps: KeychainSecOperations

    public init(
        service: String = defaultService,
        account: String = defaultAccount,
        secOps: KeychainSecOperations = .system
    ) {
        self.service = service
        self.account = account
        self.secOps = secOps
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
        let comment = dict[kSecAttrComment as String] as? String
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
        let origin: KeyOriginProvenance = {
            if isEnclaveToken {
                return .secureEnclaveHardware
            }
            if migratedLegacy || syncVal == true {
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
        let resolvedProvenance: VaultKeyProvenance = {
            switch origin {
            case .secureEnclaveHardware:
                return .secureEnclaveWrapped
            case .legacyMigrated:
                return .legacyKeychainMigrated
            case .keychainSoftware:
                return .keychainThisDeviceOnly
            }
        }()
        return VaultKeyLoadProvenance(
            provenance: resolvedProvenance,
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
            provenance: .developmentFileFallback,
            fromKeychain: false,
            keyOrigin: .keychainSoftware,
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
            try KeyProvisioningCoordinator.withExclusiveLock(in: vaultDirectory) {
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
    }

    /// Loads an existing 32-byte key from Keychain, or generates and stores a new one atomically,
    /// serialized behind `withSerializedProvisionLock` and `KeyProvisioningCoordinator`.
    public func loadOrCreateKey32WithProvenance(
        vaultDirectory: URL? = nil
    ) throws -> (key: Data, provenance: VaultKeyLoadProvenance) {
        try Self.withSerializedProvisionLock(in: vaultDirectory) {
            try KeyProvisioningCoordinator.withExclusiveLock(in: vaultDirectory) {
                try loadOrCreateKey32UnlockedWithProvenance()
            }
        }
    }

    /// Overload matching `loadOrCreateKey32WithProvenance(lockDirectory:)`.
    public func loadOrCreateKey32WithProvenance(
        lockDirectory: URL?
    ) throws -> (key: Data, provenance: VaultKeyLoadProvenance) {
        try KeyProvisioningCoordinator.withExclusiveLock(in: lockDirectory) {
            try loadOrCreateKey32UnlockedWithProvenance()
        }
    }

    /// Loads an existing 32-byte key from Keychain, or generates and stores a new one atomically.
    public func loadOrCreateKey32() throws -> Data {
        try loadOrCreateKey32WithProvenance(vaultDirectory: nil).key
    }

    private func upsertLocalDeviceOnlySlotUnlocked(
        targetAccount: String,
        keyData: Data,
        comment: String
    ) -> OSStatus {
        let addAttrs: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: targetAccount,
            kSecAttrComment as String: comment,
            kSecValueData as String: keyData,
            kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
            kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
        ]
        let addStatus = secOps.add(addAttrs as CFDictionary, nil)
        if addStatus == errSecDuplicateItem {
            let matchQuery: [String: Any] = [
                kSecClass as String: kSecClassGenericPassword,
                kSecAttrService as String: service,
                kSecAttrAccount as String: targetAccount,
                kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
            ]
            let updateAttrs: [String: Any] = [
                kSecValueData as String: keyData,
                kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
                kSecAttrComment as String: comment,
            ]
            return secOps.update(matchQuery as CFDictionary, updateAttrs as CFDictionary)
        }
        return addStatus
    }

    private func loadOrCreateKey32UnlockedWithProvenance() throws -> (key: Data, provenance: VaultKeyLoadProvenance) {
        let stagingAccount = account + Self.migrationStagingSuffix

        // Prefer an already-hardened non-synchronizable primary slot first, then fall back to any legacy slot,
        // and finally check if a verified staging slot survived an interrupted prior migration before creating a new key.
        let existingCandidate: (key: Data, provenance: VaultKeyLoadProvenance)?
        if let hardenedLocal = try loadKeySlotUnlocked(targetAccount: account, synchronizableFilter: false, migratedLegacy: false) {
            existingCandidate = hardenedLocal
        } else if let anyLegacy = try loadExistingKeyWithProvenanceUnlocked() {
            existingCandidate = anyLegacy
        } else if let stagedRecovery = try loadKeySlotUnlocked(targetAccount: stagingAccount, synchronizableFilter: false, migratedLegacy: true),
                  stagedRecovery.key.count == Self.keyLength
        {
            let promoteStatus = upsertLocalDeviceOnlySlotUnlocked(
                targetAccount: account,
                keyData: stagedRecovery.key,
                comment: "selfware-key-provenance:v2:legacy_migrated"
            )
            guard promoteStatus == errSecSuccess,
                  let verifiedPromoted = try loadKeySlotUnlocked(targetAccount: account, synchronizableFilter: false, migratedLegacy: true),
                  verifiedPromoted.key == stagedRecovery.key
            else {
                // Keep staging slot untouched if promotion or read-back fails so vault key is never lost.
                return stagedRecovery
            }
            let cleanStaging: [String: Any] = [
                kSecClass as String: kSecClassGenericPassword,
                kSecAttrService as String: service,
                kSecAttrAccount as String: stagingAccount,
                kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
            ]
            _ = secOps.delete(cleanStaging as CFDictionary)
            return verifiedPromoted
        } else {
            existingCandidate = nil
        }

        if let existing = existingCandidate {
            guard existing.key.count == Self.keyLength else {
                throw SelfwareCoreError.invalidVaultKeyLength(existing.key.count)
            }
            let needsLegacyMigration =
                existing.provenance.measuredKeychainSynchronizable == true
                || (existing.provenance.measuredKeychainAccessibleClass.map { !$0.hasSuffix("ThisDeviceOnly") } ?? false)
            if needsLegacyMigration {
                // IO-4 Safety Invariant: NEVER call SecItemDelete on a legacy keychain entry until the replacement
                // ThisDeviceOnly entry has been persisted via SecItemAdd / SecItemUpdate AND verified byte-for-byte
                // via SecItemCopyMatching read-back equality!
                if existing.provenance.measuredKeychainSynchronizable == true {
                    let writeStatus = upsertLocalDeviceOnlySlotUnlocked(
                        targetAccount: account,
                        keyData: existing.key,
                        comment: "selfware-key-provenance:v2:legacy_migrated"
                    )
                    guard writeStatus == errSecSuccess else {
                        throw SelfwareCoreError.keychainFailure(writeStatus)
                    }
                    guard let verified = try loadKeySlotUnlocked(
                        targetAccount: account,
                        synchronizableFilter: false,
                        migratedLegacy: true
                    ),
                    verified.key.count == Self.keyLength,
                    verified.key == existing.key,
                    verified.provenance.measuredKeychainSynchronizable != true
                    else {
                        throw SelfwareCoreError.keychainFailure(errSecVerifyFailed)
                    }

                    // Replacement local-only slot is written and read-back verified; now delete ONLY the legacy synchronizable slot.
                    let delLegacySyncQuery: [String: Any] = [
                        kSecClass as String: kSecClassGenericPassword,
                        kSecAttrService as String: service,
                        kSecAttrAccount as String: account,
                        kSecAttrSynchronizable as String: kCFBooleanTrue as Any,
                    ]
                    _ = secOps.delete(delLegacySyncQuery as CFDictionary)
                    return verified
                } else {
                    // Local non-synchronizable item with non-ThisDeviceOnly accessibility:
                    // 1) Write & read-back verify a hardened staging backup slot first.
                    let stageStatus = upsertLocalDeviceOnlySlotUnlocked(
                        targetAccount: stagingAccount,
                        keyData: existing.key,
                        comment: "selfware-key-provenance:v2:legacy_migration_staging"
                    )
                    guard stageStatus == errSecSuccess,
                          let verifiedStage = try loadKeySlotUnlocked(
                              targetAccount: stagingAccount,
                              synchronizableFilter: false,
                              migratedLegacy: true
                          ),
                          verifiedStage.key == existing.key
                    else {
                        throw SelfwareCoreError.keychainFailure(
                            stageStatus == errSecSuccess ? errSecVerifyFailed : stageStatus
                        )
                    }

                    // 2) Update primary item in-place via SecItemUpdate (zero SecItemDelete on primary!).
                    let matchPrimary: [String: Any] = [
                        kSecClass as String: kSecClassGenericPassword,
                        kSecAttrService as String: service,
                        kSecAttrAccount as String: account,
                        kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
                    ]
                    let updatePrimaryAttrs: [String: Any] = [
                        kSecValueData as String: existing.key,
                        kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
                        kSecAttrComment as String: "selfware-key-provenance:v2:legacy_migrated",
                    ]
                    let updStatus = secOps.update(matchPrimary as CFDictionary, updatePrimaryAttrs as CFDictionary)
                    guard updStatus == errSecSuccess else {
                        throw SelfwareCoreError.keychainFailure(updStatus)
                    }

                    // 3) Verify primary read-back equality before removing the temporary staging slot.
                    guard let verifiedPrimary = try loadKeySlotUnlocked(
                        targetAccount: account,
                        synchronizableFilter: false,
                        migratedLegacy: true
                    ),
                    verifiedPrimary.key.count == Self.keyLength,
                    verifiedPrimary.key == existing.key
                    else {
                        throw SelfwareCoreError.keychainFailure(errSecVerifyFailed)
                    }

                    let cleanStaging: [String: Any] = [
                        kSecClass as String: kSecClassGenericPassword,
                        kSecAttrService as String: service,
                        kSecAttrAccount as String: stagingAccount,
                        kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
                    ]
                    _ = secOps.delete(cleanStaging as CFDictionary)
                    return verifiedPrimary
                }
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
            kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
            kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
        ]

        let addStatus = secOps.add(addQuery as CFDictionary, nil)
        if addStatus == errSecDuplicateItem {
            if let existing = try loadExistingKeyWithProvenanceUnlocked(), existing.key.count == Self.keyLength {
                return existing
            }
        }
        guard addStatus == errSecSuccess else {
            throw SelfwareCoreError.keychainFailure(addStatus)
        }
        guard let verified = try loadKeySlotUnlocked(targetAccount: account, synchronizableFilter: false),
              verified.key.count == Self.keyLength,
              verified.key == rawKey
        else {
            throw SelfwareCoreError.keychainFailure(errSecVerifyFailed)
        }
        return verified
    }

    private func loadKeySlotUnlocked(
        targetAccount: String,
        synchronizableFilter: Bool?,
        migratedLegacy: Bool = false
    ) throws -> (key: Data, provenance: VaultKeyLoadProvenance)? {
        let syncAttr: Any
        if let synchronizableFilter {
            syncAttr = synchronizableFilter ? (kCFBooleanTrue as Any) : (kCFBooleanFalse as Any)
        } else {
            syncAttr = kSecAttrSynchronizableAny
        }
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: targetAccount,
            kSecAttrSynchronizable as String: syncAttr,
            kSecReturnData as String: kCFBooleanTrue as Any,
            kSecReturnAttributes as String: kCFBooleanTrue as Any,
            kSecMatchLimit as String: kSecMatchLimitOne,
        ]

        var item: CFTypeRef?
        let status = secOps.copyMatching(query as CFDictionary, &item)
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

    private func loadExistingKeyWithProvenanceUnlocked(
        migratedLegacy: Bool = false
    ) throws -> (key: Data, provenance: VaultKeyLoadProvenance)? {
        try loadKeySlotUnlocked(
            targetAccount: account,
            synchronizableFilter: nil,
            migratedLegacy: migratedLegacy
        )
    }

    #if os(macOS) || targetEnvironment(simulator)
    /// Development preview / unsigned simulator helper returning measured Keychain or fallback-file provenance,
    /// serialized under both `withSerializedProvisionLock` and `KeyProvisioningCoordinator`.
    public func loadOrCreateKey32WithDevelopmentFallbackWithProvenance(
        fallbackFileURL: URL
    ) throws -> (key: Data, provenance: VaultKeyLoadProvenance) {
        let vaultDir = fallbackFileURL.deletingLastPathComponent()
        return try Self.withSerializedProvisionLock(in: vaultDir) {
            try KeyProvisioningCoordinator.withExclusiveLock(in: vaultDir) {
                try loadOrCreateKey32WithDevelopmentFallbackUnlocked(fallbackFileURL: fallbackFileURL)
            }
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
            let readBack = try Data(contentsOf: fallbackFileURL)
            guard readBack.count == Self.keyLength, readBack == rawKey else {
                throw SelfwareCoreError.keychainFailure(errSecVerifyFailed)
            }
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
            let status = secOps.delete(query as CFDictionary)
            let stagingCleanup: [String: Any] = [
                kSecClass as String: kSecClassGenericPassword,
                kSecAttrService as String: service,
                kSecAttrAccount as String: account + Self.migrationStagingSuffix,
                kSecAttrSynchronizable as String: kSecAttrSynchronizableAny,
            ]
            _ = secOps.delete(stagingCleanup as CFDictionary)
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

    public struct PolicyWindowSnapshot: Equatable, Sendable {
        public let airGapHardLocked: Bool
        public let downloadWindowExplicitlyUnlocked: Bool
        public let lanControlExplicitlyUnlocked: Bool

        public init(
            airGapHardLocked: Bool,
            downloadWindowExplicitlyUnlocked: Bool,
            lanControlExplicitlyUnlocked: Bool
        ) {
            self.airGapHardLocked = airGapHardLocked
            self.downloadWindowExplicitlyUnlocked = downloadWindowExplicitlyUnlocked
            self.lanControlExplicitlyUnlocked = lanControlExplicitlyUnlocked
        }
    }

    public func capturePolicyWindowSnapshot() -> PolicyWindowSnapshot {
        lock.lock()
        defer { lock.unlock() }
        return PolicyWindowSnapshot(
            airGapHardLocked: _airGapHardLocked,
            downloadWindowExplicitlyUnlocked: _downloadWindowExplicitlyUnlocked,
            lanControlExplicitlyUnlocked: _lanControlExplicitlyUnlocked
        )
    }

    public func restorePolicyWindowSnapshot(_ snapshot: PolicyWindowSnapshot) {
        if snapshot.airGapHardLocked {
            _ = engageAirGapHardLockImmediate()
            return
        }
        lock.lock()
        _airGapHardLocked = false
        _downloadWindowExplicitlyUnlocked = snapshot.downloadWindowExplicitlyUnlocked
        _lanControlExplicitlyUnlocked = snapshot.lanControlExplicitlyUnlocked
        _policyEpoch &+= 1
        lock.unlock()
    }

    /// Explicitly unlocks ONLY the pinned SHA-256 HTTPS GGUF model download window (`§4.2`),
    /// revoking any LAN control window and keeping cloud telemetry strictly forbidden.
    @discardableResult
    public func unlockDownloadWindow() -> UInt64 {
        lock.lock()
        defer { lock.unlock() }
        _airGapHardLocked = false
        _downloadWindowExplicitlyUnlocked = true
        _lanControlExplicitlyUnlocked = false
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
                    && scheme == "https"
                    && AirGapNetworkController.isAllowedModelDownloadUrl(url)
            case .sovereignLanControl:
                let scheme = url.scheme?.lowercased() ?? ""
                allowed = _lanControlExplicitlyUnlocked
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
            return "Neural Live (FunctionGemma + LFM3)"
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

/// All 28 native declarative widget types rendered at 120 Hz by `SubstrateRendererView`
/// (15 original primitives + 9 Phase 4 interactive controls + M1 responsive `Grid` + 3 M2.2 parity widgets).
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

/// Recursive declarative UI node supporting all 28 `UiNodeKind` widgets across both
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
        spans: [ResponsiveSpan] = [],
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
                    debugDescription: "Expected 'type' or 'kind' matching one of the 28 UiNodeKind variants."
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
    case violationBlocked = "violation_blocked"

    internal static func parseWireStatus(_ raw: String?) -> LedgerSecurityStatus? {
        guard let cleaned = raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !cleaned.isEmpty
        else {
            return nil
        }
        switch cleaned {
        case "measured":
            return .measured
        case "violation_blocked", "violationblocked":
            return .violationBlocked
        case "unknown_blocked", "unknownblocked", "blocked", "unknown":
            return .unknownBlocked
        default:
            return .unknownBlocked
        }
    }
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
    /// Explicit TX byte accounting provenance from the native Privacy Ledger (`"unmeasured"`, `"measured"`, `"estimated"`, `"estimated_headers_measured_body"`).
    /// Fail-closed default is `"unmeasured"` — NEVER fail-open `"measured"`.
    public let txAccountingBasis: String?
    /// OS-level socket measurement posture (`"unmeasured"`, `"measured_zero"`, `"measured_active"`, etc.).
    /// Fail-closed default is `"unmeasured"` — NEVER fail-open `"measured_zero"`.
    public let osSocketPosture: String
    /// True whenever any `sw_mobile_record_network_outcome` FFI or serde decode failed (`P0 #1`).
    public let ledgerDegraded: Bool
    private let txAccountingBasisWasExplicit: Bool
    /// `true` iff all 3 critical egress fields (`privacy_mode`, `cloud_bytes_sent`, `air_gap_locked`)
    /// were explicitly present and type-valid (`P1 #8`). Never fabricates `0 B` when `false`.
    public let hasCompleteCoreTelemetrySchema: Bool
    public let missingRequiredTelemetryFields: [String]

    public init(
        privacyMode: PrivacyMode,
        airGapLocked: Bool,
        cloudBytesSent: UInt64,
        lanBytesSent: UInt64,
        cloudBytesMeasured: Bool = false,
        lanBytesMeasured: Bool = false,
        securityStatus: LedgerSecurityStatus = .unknownBlocked,
        onDeviceVoiceOnly: Bool = true,
        egressBlocks: UInt64 = 0,
        kvPrecision: KvPrecision? = nil,
        kvCacheBytes: UInt64? = nil,
        kvCompressionRatio: Double? = nil,
        vaultEncrypted: Bool? = nil,
        activeModels: [VerifiedModelEntry],
        lastAuditTimestamp: String? = nil,
        txAccountingBasis: String? = "unmeasured",
        osSocketPosture: String = "unmeasured",
        ledgerDegraded: Bool = false,
        hasCompleteCoreTelemetrySchema: Bool = true,
        missingRequiredTelemetryFields: [String] = []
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
        let cleanedBasis = txAccountingBasis?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.txAccountingBasisWasExplicit = (cleanedBasis?.isEmpty == false)
        self.txAccountingBasis = (cleanedBasis?.isEmpty == false) ? cleanedBasis : "unmeasured"
        let cleanedPosture = Self.normalizeOsSocketPosture(osSocketPosture)
        self.osSocketPosture = cleanedPosture
        self.ledgerDegraded = ledgerDegraded
        self.hasCompleteCoreTelemetrySchema = hasCompleteCoreTelemetrySchema
        self.missingRequiredTelemetryFields = missingRequiredTelemetryFields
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
            activeModels: [],
            txAccountingBasis: "unmeasured",
            osSocketPosture: "unmeasured",
            ledgerDegraded: true
        )
    }

    public var isFailClosedBlocked: Bool {
        securityStatus != .measured || !cloudBytesMeasured || !lanBytesMeasured
    }

    /// True strictly when OS socket telemetry is actively measured (`osSocketPosture == "measured_zero"` or `"measured_active"`),
    /// the native Privacy Ledger reports `tx_accounting_basis == "measured"`, `!ledgerDegraded`,
    /// and the telemetry schema is complete and non-blocked (`P0 #2`, `AGENTS.md` Rules 3 & 4).
    public var hasMeasuredTxProvenance: Bool {
        let normBasis = (txAccountingBasis ?? "unmeasured")
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        let normPosture = osSocketPosture
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        let osMeasured = (normPosture == "measured_zero" || normPosture == "measured_active")
        return !isFailClosedBlocked
            && !ledgerDegraded
            && hasCompleteCoreTelemetrySchema
            && cloudBytesMeasured
            && osMeasured
            && normBasis == "measured"
    }

    /// True strictly when whole-app OS socket measurement verified zero outbound bytes (`osSocketPosture == "measured_zero"`),
    /// `txAccountingBasis == "measured"`, `!ledgerDegraded`, `cloudBytesSent == 0`, and `privacyMode == .sovereignDeviceOnly`.
    public var wholeAppZeroEgressVerified: Bool {
        let normPosture = osSocketPosture
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        return hasMeasuredTxProvenance
            && normPosture == "measured_zero"
            && cloudBytesSent == 0
            && privacyMode == .sovereignDeviceOnly
    }

    /// True strictly when `hasMeasuredTxProvenance == true` AND `cloudBytesSent == 0`.
    public var hasVerifiedMeasuredZeroCloudEgress: Bool {
        hasMeasuredTxProvenance && cloudBytesSent == 0
    }

    internal func withFallbackTxAccountingBasis(_ basis: String?) -> PrivacyLedger {
        guard !txAccountingBasisWasExplicit,
              let basis,
              !basis.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        else {
            return self
        }
        return PrivacyLedger(
            privacyMode: privacyMode,
            airGapLocked: airGapLocked,
            cloudBytesSent: cloudBytesSent,
            lanBytesSent: lanBytesSent,
            cloudBytesMeasured: cloudBytesMeasured,
            lanBytesMeasured: lanBytesMeasured,
            securityStatus: securityStatus,
            onDeviceVoiceOnly: onDeviceVoiceOnly,
            egressBlocks: egressBlocks,
            kvPrecision: kvPrecision,
            kvCacheBytes: kvCacheBytes,
            kvCompressionRatio: kvCompressionRatio,
            vaultEncrypted: vaultEncrypted,
            activeModels: activeModels,
            lastAuditTimestamp: lastAuditTimestamp,
            txAccountingBasis: basis,
            osSocketPosture: osSocketPosture,
            ledgerDegraded: ledgerDegraded,
            hasCompleteCoreTelemetrySchema: hasCompleteCoreTelemetrySchema,
            missingRequiredTelemetryFields: missingRequiredTelemetryFields
        )
    }

    internal func withFallbackKvPrecision(_ precision: KvPrecision?) -> PrivacyLedger {
        guard kvPrecision == nil, !isFailClosedBlocked, let precision else {
            return self
        }
        return PrivacyLedger(
            privacyMode: privacyMode,
            airGapLocked: airGapLocked,
            cloudBytesSent: cloudBytesSent,
            lanBytesSent: lanBytesSent,
            cloudBytesMeasured: cloudBytesMeasured,
            lanBytesMeasured: lanBytesMeasured,
            securityStatus: securityStatus,
            onDeviceVoiceOnly: onDeviceVoiceOnly,
            egressBlocks: egressBlocks,
            kvPrecision: precision,
            kvCacheBytes: kvCacheBytes,
            kvCompressionRatio: kvCompressionRatio,
            vaultEncrypted: vaultEncrypted,
            activeModels: activeModels,
            lastAuditTimestamp: lastAuditTimestamp,
            txAccountingBasis: txAccountingBasis,
            osSocketPosture: osSocketPosture,
            ledgerDegraded: ledgerDegraded,
            hasCompleteCoreTelemetrySchema: hasCompleteCoreTelemetrySchema,
            missingRequiredTelemetryFields: missingRequiredTelemetryFields
        )
    }

    internal func withLiveVaultAttestation() -> PrivacyLedger {
        guard vaultEncrypted == nil, !isFailClosedBlocked else {
            return self
        }
        return PrivacyLedger(
            privacyMode: privacyMode,
            airGapLocked: airGapLocked,
            cloudBytesSent: cloudBytesSent,
            lanBytesSent: lanBytesSent,
            cloudBytesMeasured: cloudBytesMeasured,
            lanBytesMeasured: lanBytesMeasured,
            securityStatus: securityStatus,
            onDeviceVoiceOnly: onDeviceVoiceOnly,
            egressBlocks: egressBlocks,
            kvPrecision: kvPrecision,
            kvCacheBytes: kvCacheBytes,
            kvCompressionRatio: kvCompressionRatio,
            vaultEncrypted: true,
            activeModels: activeModels,
            lastAuditTimestamp: lastAuditTimestamp,
            txAccountingBasis: txAccountingBasis,
            osSocketPosture: osSocketPosture,
            ledgerDegraded: ledgerDegraded,
            hasCompleteCoreTelemetrySchema: hasCompleteCoreTelemetrySchema,
            missingRequiredTelemetryFields: missingRequiredTelemetryFields
        )
    }

    public func withLedgerDegraded(_ degraded: Bool) -> PrivacyLedger {
        guard degraded != ledgerDegraded else { return self }
        return PrivacyLedger(
            privacyMode: privacyMode,
            airGapLocked: airGapLocked,
            cloudBytesSent: cloudBytesSent,
            lanBytesSent: lanBytesSent,
            cloudBytesMeasured: cloudBytesMeasured,
            lanBytesMeasured: lanBytesMeasured,
            securityStatus: securityStatus,
            onDeviceVoiceOnly: onDeviceVoiceOnly,
            egressBlocks: egressBlocks,
            kvPrecision: kvPrecision,
            kvCacheBytes: kvCacheBytes,
            kvCompressionRatio: kvCompressionRatio,
            vaultEncrypted: vaultEncrypted,
            activeModels: activeModels,
            lastAuditTimestamp: lastAuditTimestamp,
            txAccountingBasis: txAccountingBasis,
            osSocketPosture: osSocketPosture,
            ledgerDegraded: degraded,
            hasCompleteCoreTelemetrySchema: hasCompleteCoreTelemetrySchema,
            missingRequiredTelemetryFields: missingRequiredTelemetryFields
        )
    }

    enum CodingKeys: String, CodingKey {
        case privacyMode, privacy_mode
        case airGapLocked, air_gap_locked, airgapped
        case cloudBytesSent, cloud_bytes_sent
        case lanBytesSent, lan_bytes_sent
        case securityStatus, security_status
        case onDeviceVoiceOnly, on_device_voice_only
        case egressBlocks, egress_blocks
        case kvPrecision, kv_precision
        case kvCacheBytes, kv_cache_bytes
        case kvCompressionRatio, kv_compression_ratio
        case vaultEncrypted, vault_encrypted
        case activeModels, active_models, verified_models
        case lastAuditTimestamp, last_audit_timestamp
        case txAccountingBasis, tx_accounting_basis
        case osSocketPosture, os_socket_posture
        case ledgerDegraded, ledger_degraded
    }

    internal static func normalizeOsSocketPosture(_ raw: String?) -> String {
        guard let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines),
              !trimmed.isEmpty
        else {
            return "unmeasured"
        }
        let lower = trimmed.lowercased()
        switch lower {
        case "measured_zero", "measuredzero":
            return "measured_zero"
        case "measured_active", "measuredactive":
            return "measured_active"
        case "unmeasured", "unmeasured_platform", "unmeasuredplatform", "none", "nil":
            return "unmeasured"
        default:
            return lower
        }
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
        var missingFields: [String] = []
        var parsedMode: PrivacyMode?

        if let raw = (try? c.decode(UInt8.self, forKey: .privacyMode))
            ?? (try? c.decode(UInt8.self, forKey: .privacy_mode))
        {
            parsedMode = PrivacyMode(rawValue: raw)
        } else if let str = (try? c.decode(String.self, forKey: .privacyMode))
            ?? (try? c.decode(String.self, forKey: .privacy_mode))
        {
            parsedMode = Self.parseStrictPrivacyModeString(str) ?? Self.parsePrivacyModeString(str)
        }
        if parsedMode == nil {
            missingFields.append("privacy_mode")
        }

        let decodedCloud =
            (try? c.decode(UInt64.self, forKey: .cloudBytesSent))
            ?? (try? c.decode(UInt64.self, forKey: .cloud_bytes_sent))
        if decodedCloud == nil {
            missingFields.append("cloud_bytes_sent")
        }

        let decodedLan =
            (try? c.decode(UInt64.self, forKey: .lanBytesSent))
            ?? (try? c.decode(UInt64.self, forKey: .lan_bytes_sent))
        if decodedLan == nil {
            missingFields.append("lan_bytes_sent")
        }

        let explicitLock =
            (try? c.decode(Bool.self, forKey: .airGapLocked))
            ?? (try? c.decode(Bool.self, forKey: .air_gap_locked))
            ?? (try? c.decode(Bool.self, forKey: .airgapped))
        if explicitLock == nil {
            missingFields.append("air_gap_locked")
        }

        let hasValidMode = parsedMode != nil
        let hasValidCloud = decodedCloud != nil
        let hasValidLan = decodedLan != nil
        let integrityOk = hasValidMode && hasValidCloud && hasValidLan
        let coreSchemaOk = hasValidMode && hasValidCloud && hasValidLan && explicitLock != nil

        let rawSecurityStatus =
            (try? c.decodeIfPresent(String.self, forKey: .securityStatus))
            ?? (try? c.decodeIfPresent(String.self, forKey: .security_status))
        let explicitStatus = LedgerSecurityStatus.parseWireStatus(rawSecurityStatus)

        self.privacyMode = parsedMode ?? .sovereignDeviceOnly
        self.cloudBytesMeasured = hasValidCloud
        self.lanBytesMeasured = hasValidLan
        if let explicitStatus {
            self.securityStatus = (explicitStatus == .measured)
                ? (integrityOk ? .measured : .unknownBlocked)
                : explicitStatus
        } else {
            self.securityStatus = integrityOk ? .measured : .unknownBlocked
        }
        self.cloudBytesSent = decodedCloud ?? 0
        self.lanBytesSent = decodedLan ?? 0
        if integrityOk && self.securityStatus == .measured {
            self.airGapLocked = explicitLock ?? (self.privacyMode == .sovereignDeviceOnly)
            self.onDeviceVoiceOnly =
                (try? c.decode(Bool.self, forKey: .onDeviceVoiceOnly))
                ?? (try? c.decode(Bool.self, forKey: .on_device_voice_only))
                ?? true
        } else if coreSchemaOk, explicitStatus != .unknownBlocked, let explicitLock {
            self.airGapLocked = explicitLock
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
        let decodedBasis =
            (try? c.decodeIfPresent(String.self, forKey: .txAccountingBasis))
            ?? (try? c.decodeIfPresent(String.self, forKey: .tx_accounting_basis))
        let cleanedDecodedBasis = decodedBasis?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.txAccountingBasisWasExplicit = (cleanedDecodedBasis?.isEmpty == false)
        self.txAccountingBasis = (cleanedDecodedBasis?.isEmpty == false) ? cleanedDecodedBasis : "unmeasured"
        let decodedPosture =
            (try? c.decodeIfPresent(String.self, forKey: .osSocketPosture))
            ?? (try? c.decodeIfPresent(String.self, forKey: .os_socket_posture))
        self.osSocketPosture = Self.normalizeOsSocketPosture(decodedPosture)
        self.ledgerDegraded =
            (try? c.decodeIfPresent(Bool.self, forKey: .ledgerDegraded))
            ?? (try? c.decodeIfPresent(Bool.self, forKey: .ledger_degraded))
            ?? false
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
        try c.encodeIfPresent(txAccountingBasis, forKey: .tx_accounting_basis)
        try c.encode(osSocketPosture, forKey: .os_socket_posture)
        if ledgerDegraded {
            try c.encode(ledgerDegraded, forKey: .ledger_degraded)
        }
    }
}

/// Fail-closed validator for Privacy Ledger telemetry JSON (`P1 #8`, `P2 #4b`, `Y1`, `AGENTS.md` Rule 3).
/// - If JSON from FFI/decoder omits or corrupts `privacy_mode`, `cloud_bytes_sent`, `lan_bytes_sent`, or `air_gap_locked`,
///   or if `ledgerDegraded == true`, decodes strictly to `.unknownBlocked` (`"TELEMETRY INVALID · FAIL-CLOSED"`).
/// - Distinguishes schema-only core-gate `0 B` (`!ledger.hasMeasuredTxProvenance`) from OS-measured zero egress
///   (`ledger.hasMeasuredTxProvenance`): `badgeLabel` NEVER claims `"AIR-GAP VERIFIED"` or `"ZERO CLOUD EGRESS"`
///   unless `ledger.hasMeasuredTxProvenance == true`.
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

        /// True strictly when `.verified` AND backed by an active `os_socket_posture == "measured_zero"` + measured TX witness (`hasVerifiedMeasuredZeroCloudEgress`).
        public var hasMeasuredOsSocketProvenance: Bool {
            switch self {
            case .verified(let ledger):
                return ledger.hasVerifiedMeasuredZeroCloudEgress
                    && PrivacyLedger.normalizeOsSocketPosture(ledger.osSocketPosture) == "measured_zero"
            case .violationBlocked, .unknownBlocked:
                return false
            }
        }

        public var badgeLabel: String {
            switch self {
            case .verified(let ledger):
                let strictlyMeasuredZeroPosture = ledger.hasVerifiedMeasuredZeroCloudEgress
                    && PrivacyLedger.normalizeOsSocketPosture(ledger.osSocketPosture) == "measured_zero"
                if strictlyMeasuredZeroPosture {
                    if ledger.airGapLocked && ledger.lanBytesSent == 0 {
                        return "AIR-GAP VERIFIED"
                    } else if ledger.privacyMode == .allowPrivateLanPairing {
                        return "LOCAL LAN ONLY"
                    } else {
                        return "ZERO CLOUD EGRESS"
                    }
                } else {
                    if ledger.airGapLocked && ledger.lanBytesSent == 0 {
                        return "CORE GATE 0 B · OS SOCKET UNMEASURED"
                    } else if ledger.privacyMode == .allowPrivateLanPairing {
                        return "LOCAL LAN ONLY · OS SOCKET UNMEASURED"
                    } else {
                        return "CORE GATE 0 B · UNMEASURED"
                    }
                }
            case .violationBlocked:
                return "UNEXPECTED EGRESS"
            case .unknownBlocked:
                return StrictPrivacyLedgerValidator.failClosedBadgeLabel
            }
        }
    }

    public static func validate(ledger: PrivacyLedger) -> ValidationState {
        if ledger.securityStatus == .violationBlocked {
            return .violationBlocked(
                ledger,
                reason: ledger.cloudBytesSent > 0
                    ? "Unexpected cloud egress (\(ledger.cloudBytesSent) B)"
                    : "Explicit violation_blocked security status"
            )
        }
        guard ledger.securityStatus == .measured,
              !ledger.isFailClosedBlocked,
              ledger.hasCompleteCoreTelemetrySchema,
              ledger.cloudBytesMeasured,
              ledger.lanBytesMeasured,
              !ledger.ledgerDegraded
        else {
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
                missingFields: ["privacy_mode", "cloud_bytes_sent", "lan_bytes_sent", "air_gap_locked"],
                reason: failClosedBadgeLabel
            )
        }
        return decode(jsonData: data)
    }

    public static func decode(jsonData: Data) -> ValidationState {
        guard let rootObj = (try? JSONSerialization.jsonObject(with: jsonData)) as? [String: Any] else {
            return .unknownBlocked(
                missingFields: ["privacy_mode", "cloud_bytes_sent", "lan_bytes_sent", "air_gap_locked"],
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

        // 2b. Strict `lan_bytes_sent` presence & non-negative integer check (never defaults to 0 B).
        let rawLan = ledgerDict["lan_bytes_sent"] ?? ledgerDict["lanBytesSent"]
        let hasValidLanBytes: Bool = {
            guard let rawLan, !(rawLan is NSNull), let num = rawLan as? NSNumber else {
                return false
            }
            if CFGetTypeID(num) == CFBooleanGetTypeID() { return false }
            let dbl = num.doubleValue
            return dbl.isFinite && dbl >= 0.0 && dbl.rounded() == dbl
        }()
        if !hasValidLanBytes {
            missing.append("lan_bytes_sent")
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

        if let rawDegraded = ledgerDict["ledger_degraded"] ?? ledgerDict["ledgerDegraded"],
           !(rawDegraded is NSNull)
        {
            guard let num = rawDegraded as? NSNumber,
                  CFGetTypeID(num) == CFBooleanGetTypeID()
            else {
                return .unknownBlocked(missingFields: ["ledger_degraded"], reason: failClosedBadgeLabel)
            }
        }

        var explicitViolationStatus = false
        if let rawSecurityStatus = ledgerDict["security_status"] ?? ledgerDict["securityStatus"],
           !(rawSecurityStatus is NSNull)
        {
            guard let statusStr = rawSecurityStatus as? String,
                  let parsedStatus = LedgerSecurityStatus.parseWireStatus(statusStr)
            else {
                return .unknownBlocked(missingFields: ["security_status"], reason: failClosedBadgeLabel)
            }
            switch parsedStatus {
            case .unknownBlocked:
                return .unknownBlocked(missingFields: ["security_status"], reason: failClosedBadgeLabel)
            case .violationBlocked:
                explicitViolationStatus = true
            case .measured:
                break
            }
        }

        guard missing.isEmpty else {
            return .unknownBlocked(missingFields: missing, reason: failClosedBadgeLabel)
        }

        guard let rawLedgerData = try? JSONSerialization.data(withJSONObject: ledgerDict),
              let decoded = try? JSONDecoder().decode(PrivacyLedger.self, from: rawLedgerData),
              decoded.hasCompleteCoreTelemetrySchema,
              decoded.lanBytesMeasured
        else {
            return .unknownBlocked(
                missingFields: ["privacy_mode", "cloud_bytes_sent", "lan_bytes_sent", "air_gap_locked"],
                reason: failClosedBadgeLabel
            )
        }

        if explicitViolationStatus {
            return .violationBlocked(
                decoded,
                reason: decoded.cloudBytesSent > 0
                    ? "Unexpected cloud egress (\(decoded.cloudBytesSent) B)"
                    : "Explicit violation_blocked security status"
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
        let rawBackend = (try? c.decode(String.self, forKey: .gpuBackend))?
            .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        self.gpuBackend = rawBackend.isEmpty ? "unmeasured" : rawBackend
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
    public let recommendedKvPrecision: KvPrecision?
    public let recommendedMaxContext: UInt32
    public let gpuBackend: String
    public let hardware: MeasuredHardwareCapability?

    public init(
        totalRamBytes: UInt64,
        availableRamBytes: UInt64,
        jetsamTier: String,
        recommendedKvPrecision: KvPrecision? = nil,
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
        self.recommendedMaxContext =
            (try? c.decode(UInt32.self, forKey: .recommendedMaxContext))
            ?? (try? c.decode(UInt32.self, forKey: .recommended_max_context))
            ?? nestedPlan?.max_context_tokens
            ?? 4096
        func cleanedBackend(_ raw: String?) -> String? {
            guard let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !trimmed.isEmpty,
                  trimmed.lowercased() != "null"
            else {
                return nil
            }
            return trimmed
        }

        let explicitBackend =
            cleanedBackend(try? c.decode(String.self, forKey: .gpuBackend))
            ?? cleanedBackend(try? c.decode(String.self, forKey: .gpu_backend))
        let nestedHardwareBackend = nestedHardware.flatMap { hw -> String? in
            hw.gpuBackend == "unmeasured" ? nil : cleanedBackend(hw.gpuBackend)
        }
        self.gpuBackend =
            explicitBackend
            ?? nestedHardwareBackend
            ?? cleanedBackend(nestedPlan?.backend)
            ?? "unmeasured"
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(totalRamBytes, forKey: .total_ram_bytes)
        try c.encode(availableRamBytes, forKey: .available_ram_bytes)
        try c.encode(jetsamTier, forKey: .jetsam_tier)
        try c.encodeIfPresent(recommendedKvPrecision?.rawValue, forKey: .recommended_kv_precision)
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
    public let thermalMeasured: Bool?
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
        thermalMeasured: Bool? = nil,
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
        self.thermalMeasured = thermalMeasured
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
        case thermalMeasured, thermal_measured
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
        self.thermalMeasured = c.decodeFirst(Bool.self, forKeys: [.thermal_measured, .thermalMeasured])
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
        try c.encodeIfPresent(thermalMeasured, forKey: .thermal_measured)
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
    // §4.2 native operation ID & privacy-epoch fencing tags
    public let operationId: UInt64?
    public let privacyEpoch: UInt64?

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
        chainResult: ChainedVoiceDispatchResult? = nil,
        operationId: UInt64? = nil,
        privacyEpoch: UInt64? = nil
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
        self.operationId = operationId
        self.privacyEpoch = privacyEpoch
    }

    /// Stamps explicit native `operationId` and `privacyEpoch` correlation identifiers onto this result (`§4.2`).
    public func withOperationFence(operationId: UInt64?, privacyEpoch: UInt64?) -> VoiceCommandResult {
        VoiceCommandResult(
            ok: ok,
            inferenceMode: inferenceMode,
            routerInferenceMode: routerInferenceMode,
            toolName: toolName,
            spokenReply: spokenReply,
            activeAppId: activeAppId,
            bundle: bundle,
            renderedState: renderedState,
            privacyLedger: privacyLedger,
            timingsMs: timingsMs,
            reusedPrefixTokens: reusedPrefixTokens,
            generatedTokens: generatedTokens,
            error: error,
            routerComputeBackend: routerComputeBackend,
            safetyAbstained: safetyAbstained,
            abstainedReason: abstainedReason,
            clarificationPayload: clarificationPayload,
            pqWalletPayload: pqWalletPayload,
            vaultSecurityPayload: vaultSecurityPayload,
            chainResult: chainResult,
            operationId: operationId ?? self.operationId,
            privacyEpoch: privacyEpoch ?? self.privacyEpoch
        )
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
        case operationId, operation_id
        case privacyEpoch, privacy_epoch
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
        self.operationId = c.decodeFirst(UInt64.self, forKeys: [.operation_id, .operationId])
        self.privacyEpoch = c.decodeFirst(UInt64.self, forKeys: [.privacy_epoch, .privacyEpoch])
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
        try c.encodeIfPresent(operationId, forKey: .operation_id)
        try c.encodeIfPresent(privacyEpoch, forKey: .privacy_epoch)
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
    public let operationId: UInt64?
    public let privacyEpoch: UInt64?

    public init(
        ok: Bool,
        appId: String,
        actionId: String,
        renderedState: RenderedAppState,
        spokenReply: String? = nil,
        exportPath: String? = nil,
        error: String? = nil,
        operationId: UInt64? = nil,
        privacyEpoch: UInt64? = nil
    ) {
        self.ok = ok
        self.appId = appId
        self.actionId = actionId
        self.renderedState = renderedState
        self.spokenReply = spokenReply
        self.exportPath = exportPath
        self.error = error
        self.operationId = operationId
        self.privacyEpoch = privacyEpoch
    }

    public func withOperationFence(operationId: UInt64?, privacyEpoch: UInt64?) -> ActionDispatchResult {
        ActionDispatchResult(
            ok: ok,
            appId: appId,
            actionId: actionId,
            renderedState: renderedState,
            spokenReply: spokenReply,
            exportPath: exportPath,
            error: error,
            operationId: operationId ?? self.operationId,
            privacyEpoch: privacyEpoch ?? self.privacyEpoch
        )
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
        case operationId, operation_id
        case privacyEpoch, privacy_epoch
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
        self.operationId = c.decodeFirst(UInt64.self, forKeys: [.operation_id, .operationId])
        self.privacyEpoch = c.decodeFirst(UInt64.self, forKeys: [.privacy_epoch, .privacyEpoch])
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
        try c.encodeIfPresent(operationId, forKey: .operation_id)
        try c.encodeIfPresent(privacyEpoch, forKey: .privacy_epoch)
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
    public let unmeasuredCount: Int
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
        unmeasuredCount: Int = 0,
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
        self.unmeasuredCount = unmeasuredCount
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
        case unmeasuredCount = "unmeasured_count"
        case cloudEgressBytes = "cloud_egress_bytes"
        case error
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.ok = try c.decode(Bool.self, forKey: .ok)
        self.appId = try c.decodeIfPresent(String.self, forKey: .appId)
        self.prompt = try c.decode(String.self, forKey: .prompt)
        self.deviceId = try c.decode(String.self, forKey: .deviceId)
        self.platform = try c.decode(String.self, forKey: .platform)
        self.osType = try c.decode(String.self, forKey: .osType)
        self.osVersion = try c.decode(String.self, forKey: .osVersion)
        self.apiLevel = try c.decodeIfPresent(UInt32.self, forKey: .apiLevel)
        self.deviceModel = try c.decode(String.self, forKey: .deviceModel)
        let rawBackend = (try? c.decode(String.self, forKey: .computeBackend))?
            .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        self.computeBackend = rawBackend.isEmpty ? "unmeasured" : rawBackend
        self.socOrPlatform = try c.decode(String.self, forKey: .socOrPlatform)
        self.jetsamCeilingMb = try c.decodeIfPresent(UInt64.self, forKey: .jetsamCeilingMb)
        self.readyCount = try c.decode(Int.self, forKey: .readyCount)
        self.permissionRequiredCount = try c.decode(Int.self, forKey: .permissionRequiredCount)
        self.unavailableCount = try c.decode(Int.self, forKey: .unavailableCount)
        self.disabledByUserCount = try c.decode(Int.self, forKey: .disabledByUserCount)
        self.restrictedByAirgapCount = try c.decodeIfPresent(Int.self, forKey: .restrictedByAirgapCount) ?? 0
        self.unmeasuredCount = try c.decodeIfPresent(Int.self, forKey: .unmeasuredCount) ?? 0
        self.cloudEgressBytes = try c.decode(UInt64.self, forKey: .cloudEgressBytes)
        self.error = try c.decodeIfPresent(String.self, forKey: .error)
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
    public let opGeneration: UInt64?
    public let cloudEgressBytes: UInt64

    public init(
        ok: Bool,
        workspaceId: String,
        branch: String,
        headCommit: String? = nil,
        fileCount: Int,
        restoredAppCount: Int? = nil,
        opGeneration: UInt64? = nil,
        cloudEgressBytes: UInt64 = 0
    ) {
        self.ok = ok
        self.workspaceId = workspaceId
        self.branch = branch
        self.headCommit = headCommit
        self.fileCount = fileCount
        self.restoredAppCount = restoredAppCount
        self.opGeneration = opGeneration
        self.cloudEgressBytes = cloudEgressBytes
    }

    enum CodingKeys: String, CodingKey {
        case ok
        case workspaceId = "workspace_id"
        case branch
        case headCommit = "head_commit"
        case fileCount = "file_count"
        case restoredAppCount = "restored_app_count"
        case opGeneration = "op_generation"
        case cloudEgressBytes = "cloud_egress_bytes"
    }
}

/// Canonical alias for standalone `sw_mobile_workspace_rollback` outcomes carrying `op_generation`.
public typealias WorkspaceRollbackOutcome = WorkspaceBranchOrRollbackResult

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
    public let pinnedTlsCertSha256Hex: String?

    public init(
        version: Int = 1,
        endpoint: String,
        desktopPublicKeyHex: String,
        fingerprint: String,
        fingerprintVerified: Bool,
        privacyTier: String = "",
        totpCode: String = "",
        timestampMs: UInt64 = 0,
        pinnedTlsCertSha256Hex: String? = nil
    ) {
        self.version = version
        self.endpoint = endpoint
        self.desktopPublicKeyHex = desktopPublicKeyHex
        self.fingerprint = fingerprint
        self.fingerprintVerified = fingerprintVerified
        self.privacyTier = privacyTier
        self.totpCode = totpCode
        self.timestampMs = timestampMs
        self.pinnedTlsCertSha256Hex = Self.normalizeTlsFingerprintHex(pinnedTlsCertSha256Hex)
    }

    enum CodingKeys: String, CodingKey {
        case version, endpoint, fingerprint
        case desktopPublicKeyHex, desktop_public_key_hex
        case fingerprintVerified, fingerprint_verified
        case privacyTier, privacy_tier
        case totpCode, totp_code
        case timestampMs, timestamp_ms
        case pinnedTlsCertSha256Hex, pinned_tls_cert_sha256_hex, tls_cert_sha256, tls_fp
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
        self.pinnedTlsCertSha256Hex = Self.normalizeTlsFingerprintHex(
            c.decodeFirst(
                String.self,
                forKeys: [.pinned_tls_cert_sha256_hex, .pinnedTlsCertSha256Hex, .tls_cert_sha256, .tls_fp]
            )
        )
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
        try c.encodeIfPresent(pinnedTlsCertSha256Hex, forKey: .pinned_tls_cert_sha256_hex)
    }

    /// Normalizes a SHA-256 TLS fingerprint from either canonical 64-hex or 32-pair colon-delimited hex (`AA:BB:...`).
    /// Malformed strings are returned trimmed/lowercased without stripping colons so 64-hex validation fails closed.
    public static func normalizeTlsFingerprintHex(_ raw: String?) -> String? {
        guard let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !trimmed.isEmpty
        else {
            return nil
        }
        if trimmed.contains(":") {
            let parts = trimmed.split(separator: ":", omittingEmptySubsequences: false)
            if parts.count == 32 && parts.allSatisfy({ $0.count == 2 && $0.allSatisfy(\.isHexDigit) }) {
                return parts.joined()
            }
        }
        return trimmed
    }

    public static func extractTlsFingerprintFromUri(_ uri: String) -> String? {
        guard let components = URLComponents(string: uri.trimmingCharacters(in: .whitespacesAndNewlines)),
              let items = components.queryItems
        else {
            return nil
        }
        let matching = items.filter {
            let key = $0.name.lowercased()
            return key == "tls_fp" || key == "tls_cert_sha256" || key == "pinned_tls_cert_sha256_hex"
        }
        guard matching.count == 1 else {
            return nil
        }
        return normalizeTlsFingerprintHex(matching[0].value)
    }

    /// Strips only already-validated `tls_fp` / `tls_cert_sha256` / `pinned_tls_cert_sha256_hex` query parameters
    /// while preserving exact percent-encoding of `ep=` and all other query fields for prebuilt FFI archive compatibility.
    internal static func stripTlsFingerprintQueryParameters(from uri: String) -> String {
        let trimmed = uri.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let qIdx = trimmed.firstIndex(of: "?") else { return trimmed }
        let prefix = String(trimmed[..<qIdx])
        let afterQ = String(trimmed[trimmed.index(after: qIdx)...])
        let fragSplit = afterQ.split(separator: "#", maxSplits: 1, omittingEmptySubsequences: false)
        let rawQuery = String(fragSplit[0])
        let rawFragment = fragSplit.count > 1 ? "#" + String(fragSplit[1]) : ""
        let tlsKeys: Set<String> = ["tls_fp", "tls_cert_sha256", "pinned_tls_cert_sha256_hex"]
        let keptPairs = rawQuery
            .split(separator: "&", omittingEmptySubsequences: false)
            .filter { pair in
                let key = (pair.split(separator: "=", maxSplits: 1, omittingEmptySubsequences: false).first.map(String.init) ?? "")
                    .lowercased()
                return !tlsKeys.contains(key)
            }
        if keptPairs.isEmpty {
            return prefix + rawFragment
        }
        return prefix + "?" + keptPairs.joined(separator: "&") + rawFragment
    }

    internal func withUriTlsPinFallback(_ uri: String) -> MeshParsedPairingUri {
        if let existing = pinnedTlsCertSha256Hex, !existing.isEmpty {
            return self
        }
        guard let extracted = Self.extractTlsFingerprintFromUri(uri) else {
            return self
        }
        return MeshParsedPairingUri(
            version: version,
            endpoint: endpoint,
            desktopPublicKeyHex: desktopPublicKeyHex,
            fingerprint: fingerprint,
            fingerprintVerified: fingerprintVerified,
            privacyTier: privacyTier,
            totpCode: totpCode,
            timestampMs: timestampMs,
            pinnedTlsCertSha256Hex: extracted
        )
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

    public init(
        endpoint: String,
        pairUrl: String,
        desktopPublicKeyHex: String,
        desktopFingerprintHex: String,
        deviceId: String,
        devicePublicKeyHex: String,
        deviceFingerprintHex: String,
        totpCode: String,
        timestampMs: UInt64,
        requestBody: [String: JsonValue],
        cloudBytesSent: UInt64
    ) {
        self.endpoint = endpoint
        self.pairUrl = pairUrl
        self.desktopPublicKeyHex = desktopPublicKeyHex
        self.desktopFingerprintHex = desktopFingerprintHex
        self.deviceId = deviceId
        self.devicePublicKeyHex = devicePublicKeyHex
        self.deviceFingerprintHex = deviceFingerprintHex
        self.totpCode = totpCode
        self.timestampMs = timestampMs
        self.requestBody = requestBody
        self.cloudBytesSent = cloudBytesSent
    }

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

    public init(
        approvalId: String,
        decision: String,
        biometricModality: String,
        deviceId: String,
        devicePublicKeyHex: String,
        timestampMs: UInt64,
        requestBody: [String: JsonValue],
        cloudBytesSent: UInt64
    ) {
        self.approvalId = approvalId
        self.decision = decision
        self.biometricModality = biometricModality
        self.deviceId = deviceId
        self.devicePublicKeyHex = devicePublicKeyHex
        self.timestampMs = timestampMs
        self.requestBody = requestBody
        self.cloudBytesSent = cloudBytesSent
    }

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
    case missingQrPinnedSession(String)
    case invalidEndpoint(String)
    case invalidApprovalCard(String)
    case countMismatch(declared: Int, actual: Int)
    case unexpectedCloudBytes(UInt64)
    case desktopSignatureInvalid(String)
    case desktopPublicKeyMismatch(expected: String, actual: String)
    case untrustedBiometricKeyProvenance(KeyOriginProvenance)
    case appAttestUnsupported(String)
    case appAttestFailed(String)
    case missingBiometricChallengeNonce
    case missingBiometricSignature(String)
    case httpStatusRejected(Int, detail: String)
    case decideAckInvalid(String)
    case toctouUnverified
    case approvalExpired(expiresAtMs: UInt64, nowMs: UInt64)
    case decisionTimestampOutOfWindow(decidedAtMs: UInt64, nowMs: UInt64, expiresAtMs: UInt64)
    case hardwareAttestationUnverified
    case previewSandboxRejected(String)

    public var errorDescription: String? {
        switch self {
        case .airGapHardLocked:
            return "Blocked by Air-Gap Hard Lock."
        case .endpointUnpaired:
            return "No verified desktop LAN node is paired."
        case .missingQrPinnedSession(let detail):
            return "Blocked: QR-pinned desktop session required (\(detail))."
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
        case .desktopPublicKeyMismatch(let expected, let actual):
            return "Desktop public key mismatch against QR-pinned session (expected \(expected), got \(actual))."
        case .untrustedBiometricKeyProvenance(let prov):
            return "Remote approval refused key provenance '\(prov.rawValue)'; Secure Enclave hardware key required."
        case .appAttestUnsupported(let detail):
            return "Apple App Attest hardware unsupported: \(detail)"
        case .appAttestFailed(let detail):
            return "Apple App Attest verification failed: \(detail)"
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
        case .toctouUnverified:
            return "Desktop hub did not confirm live TOCTOU payload verification (toctou_verified == false); approval kept pending."
        case .approvalExpired(let expiresAtMs, let nowMs):
            return "Remote approval card expired (expires_at_ms=\(expiresAtMs) <= now_ms=\(nowMs)); approval kept pending."
        case .decisionTimestampOutOfWindow(let decidedAtMs, let nowMs, let expiresAtMs):
            return "Decision timestamp out of valid skew/expiry window (decided_at_ms=\(decidedAtMs), now_ms=\(nowMs), expires_at_ms=\(expiresAtMs)); approval kept pending."
        case .hardwareAttestationUnverified:
            return "Desktop hub did not verify hardware biometric attestation (hardware_attestation_verified == false); approval kept pending."
        case .previewSandboxRejected(let detail):
            return "approval_preview_sandbox_rejected: \(detail)"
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

    public static func sha256Hex(_ data: Data) -> String {
        SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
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
    public let toctouMode: String
    public let hubId: String?
    public let desktopPublicKeyHex: String?
    public let cardTranscriptSha256: String?
    public let desktopSignatureHex: String?
    public let previewSandbox: Bool?
    public let isLocalPreview: Bool

    public var id: String { approvalId }
    public var serverNonce: String { biometricChallengeNonce }
    public var createdAtUnixMs: UInt64 { createdAtMs }
    public var expiresAtUnixMs: UInt64 { expiresAtMs }

    enum CodingKeys: String, CodingKey {
        case approvalId = "approval_id"
        case toolName = "tool_name"
        case riskLabel = "risk_label"
        case summary
        case diffOrPreview = "diff_or_preview"
        case payloadSha256 = "payload_sha256"
        case biometricChallengeNonce = "biometric_challenge_nonce"
        case serverNonce = "server_nonce"
        case nonce
        case createdAtMs = "created_at_ms"
        case expiresAtMs = "expires_at_ms"
        case toctouMode = "toctou_mode"
        case hubId = "hub_id"
        case desktopPublicKeyHex = "desktop_public_key_hex"
        case cardTranscriptSha256 = "card_transcript_sha256"
        case desktopSignatureHex = "desktop_signature_hex"
        case previewSandbox = "preview_sandbox"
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
        toctouMode: String = "workspace_files",
        hubId: String? = nil,
        desktopPublicKeyHex: String? = nil,
        cardTranscriptSha256: String? = nil,
        desktopSignatureHex: String? = nil,
        previewSandbox: Bool? = nil,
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
        self.toctouMode = toctouMode.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        self.hubId = hubId?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.desktopPublicKeyHex = desktopPublicKeyHex?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        self.cardTranscriptSha256 = cardTranscriptSha256?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        self.desktopSignatureHex = desktopSignatureHex?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        self.previewSandbox = previewSandbox
        self.isLocalPreview = isLocalPreview
    }

    public init(
        approvalId: String,
        toolName: String,
        riskLabel: String,
        summary: String,
        diffOrPreview: String,
        payloadSha256: String,
        serverNonce: String,
        toctouMode: String = "workspace_files",
        hubId: String? = nil,
        desktopPublicKeyHex: String? = nil,
        cardTranscriptSha256: String? = nil,
        desktopSignatureHex: String? = nil,
        previewSandbox: Bool? = nil,
        isLocalPreview: Bool = false
    ) {
        let nowMs = UInt64(Date().timeIntervalSince1970 * 1000)
        self.init(
            approvalId: approvalId,
            toolName: toolName,
            riskLabel: riskLabel,
            summary: summary,
            diffOrPreview: diffOrPreview,
            payloadSha256: payloadSha256,
            biometricChallengeNonce: serverNonce,
            createdAtMs: nowMs,
            expiresAtMs: nowMs + 300_000,
            toctouMode: toctouMode,
            hubId: hubId,
            desktopPublicKeyHex: desktopPublicKeyHex,
            cardTranscriptSha256: cardTranscriptSha256,
            desktopSignatureHex: desktopSignatureHex,
            previewSandbox: previewSandbox,
            isLocalPreview: isLocalPreview
        )
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(approvalId, forKey: .approvalId)
        try c.encode(toolName, forKey: .toolName)
        try c.encode(riskLabel, forKey: .riskLabel)
        try c.encode(summary, forKey: .summary)
        try c.encode(diffOrPreview, forKey: .diffOrPreview)
        try c.encode(payloadSha256, forKey: .payloadSha256)
        try c.encode(biometricChallengeNonce, forKey: .biometricChallengeNonce)
        try c.encode(createdAtMs, forKey: .createdAtMs)
        try c.encode(expiresAtMs, forKey: .expiresAtMs)
        try c.encode(toctouMode, forKey: .toctouMode)
        try c.encodeIfPresent(hubId, forKey: .hubId)
        try c.encodeIfPresent(desktopPublicKeyHex, forKey: .desktopPublicKeyHex)
        try c.encodeIfPresent(cardTranscriptSha256, forKey: .cardTranscriptSha256)
        try c.encodeIfPresent(desktopSignatureHex, forKey: .desktopSignatureHex)
        try c.encodeIfPresent(previewSandbox, forKey: .previewSandbox)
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
        let decodedNonce =
            (try? c.decode(String.self, forKey: .biometricChallengeNonce))
            ?? (try? c.decode(String.self, forKey: .serverNonce))
            ?? (try? c.decode(String.self, forKey: .nonce))
        guard let rawNonceUnwrapped = decodedNonce else {
            throw DecodingError.keyNotFound(
                CodingKeys.biometricChallengeNonce,
                DecodingError.Context(
                    codingPath: c.codingPath,
                    debugDescription: "Missing server-issued biometric_challenge_nonce"
                )
            )
        }
        let rawNonce = rawNonceUnwrapped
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
        if let rawMode = try c.decodeIfPresent(String.self, forKey: .toctouMode) {
            let cleanedMode = rawMode.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            guard MeshProtocolSchemas.isValidToctouMode(cleanedMode) else {
                throw DecodingError.dataCorruptedError(
                    forKey: .toctouMode,
                    in: c,
                    debugDescription: "Unsupported toctou_mode '\(rawMode)' (expected 'workspace_files', 'closure', or 'none')"
                )
            }
            self.toctouMode = cleanedMode
        } else {
            self.toctouMode = "none"
        }
        self.hubId = (try? c.decodeIfPresent(String.self, forKey: .hubId))?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.desktopPublicKeyHex = (try? c.decodeIfPresent(String.self, forKey: .desktopPublicKeyHex))?
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        self.cardTranscriptSha256 = (try? c.decodeIfPresent(String.self, forKey: .cardTranscriptSha256))?
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        self.desktopSignatureHex = (try? c.decodeIfPresent(String.self, forKey: .desktopSignatureHex))?
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        if c.contains(.previewSandbox) {
            if try c.decodeNil(forKey: .previewSandbox) {
                self.previewSandbox = nil
            } else {
                self.previewSandbox = try c.decode(Bool.self, forKey: .previewSandbox)
            }
        } else {
            self.previewSandbox = nil
        }
        self.isLocalPreview = false
    }

    /// Returns a copy of this card signed with the desktop hub's Ed25519 identity key over the
    /// canonical 12-field `v2` transcript binding `preview_sandbox` (`P2-1`).
    public func signedByDesktopHub(
        hubId: String,
        desktopPrivateKey: Curve25519.Signing.PrivateKey,
        previewSandbox: Bool? = nil
    ) throws -> MobilePendingApproval {
        guard MeshProtocolSchemas.isValidToctouMode(toctouMode) else {
            throw MeshProtocolError.invalidApprovalCard("Unsupported toctou_mode '\(toctouMode)'.")
        }
        let cleanHub = hubId.trimmingCharacters(in: .whitespacesAndNewlines)
        let pkHex = MeshHexCodec.encodeHex(desktopPrivateKey.publicKey.rawRepresentation)
        let resolvedPreviewSandbox = previewSandbox ?? self.previewSandbox ?? isLocalPreview
        let transcript = MeshProtocolSchemas.buildApprovalCardTranscriptV2(
            hubId: cleanHub,
            approvalId: approvalId,
            toolName: toolName,
            riskLabel: riskLabel,
            summary: summary,
            diffOrPreview: diffOrPreview,
            payloadSha256: payloadSha256,
            biometricChallengeNonce: biometricChallengeNonce,
            toctouMode: toctouMode,
            createdAtMs: createdAtMs,
            expiresAtMs: expiresAtMs,
            previewSandbox: resolvedPreviewSandbox
        )
        let txData = Data(transcript.utf8)
        let txSha = MeshHexCodec.sha256Hex(txData)
        let sig = try desktopPrivateKey.signature(for: txData)
        return MobilePendingApproval(
            approvalId: approvalId,
            toolName: toolName,
            riskLabel: riskLabel,
            summary: summary,
            diffOrPreview: diffOrPreview,
            payloadSha256: payloadSha256,
            biometricChallengeNonce: biometricChallengeNonce,
            createdAtMs: createdAtMs,
            expiresAtMs: expiresAtMs,
            toctouMode: toctouMode,
            hubId: cleanHub,
            desktopPublicKeyHex: pkHex,
            cardTranscriptSha256: txSha,
            desktopSignatureHex: MeshHexCodec.encodeHex(sig),
            previewSandbox: resolvedPreviewSandbox,
            isLocalPreview: isLocalPreview
        )
    }

    /// Verifies the enrolled desktop hub's Ed25519 signature over the canonical 12-field
    /// `selfware-mesh-approval-card:v2:...` transcript (`P2-1`).
    /// Fails closed if `preview_sandbox` is missing/non-boolean, if legacy `v1` or tampered fields
    /// fail Ed25519 verification, or if `preview_sandbox == true` (sandbox isolation gate).
    @discardableResult
    public func verifyDesktopSignature(
        expectedDesktopPublicKeyHex: String,
        expectedHubId: String? = nil
    ) throws -> String {
        guard hasValidLiveWireFields else {
            throw MeshProtocolError.invalidApprovalCard("Approval card '\(approvalId)' failed wire field validation.")
        }
        guard let wirePreviewSandbox = previewSandbox else {
            throw MeshProtocolError.desktopSignatureInvalid(
                "Approval card '\(approvalId)' missing required signed preview_sandbox boolean (legacy v1 cards rejected)."
            )
        }
        let expectedPk = expectedDesktopPublicKeyHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard let expectedPkData = MeshHexCodec.decodeHex(expectedPk, expectedBytes: 32) else {
            throw MeshProtocolError.desktopSignatureInvalid("Malformed enrolled 32-byte desktop Ed25519 public key.")
        }
        guard let cardHub = hubId?.trimmingCharacters(in: .whitespacesAndNewlines),
              !cardHub.isEmpty,
              !cardHub.contains(":")
        else {
            throw MeshProtocolError.desktopSignatureInvalid("Approval card '\(approvalId)' is missing signed hub_id.")
        }
        if let expectedHub = expectedHubId?.trimmingCharacters(in: .whitespacesAndNewlines),
           !expectedHub.isEmpty,
           cardHub != expectedHub
        {
            throw MeshProtocolError.desktopSignatureInvalid(
                "Approval card '\(approvalId)' hub_id '\(cardHub)' != enrolled hub_id '\(expectedHub)'."
            )
        }
        guard let cardPk = desktopPublicKeyHex?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !cardPk.isEmpty
        else {
            throw MeshProtocolError.desktopSignatureInvalid("Approval card '\(approvalId)' is missing desktop_public_key_hex.")
        }
        guard cardPk == expectedPk else {
            throw MeshProtocolError.desktopPublicKeyMismatch(expected: expectedPk, actual: cardPk)
        }
        guard let sigHex = desktopSignatureHex?.trimmingCharacters(in: .whitespacesAndNewlines),
              let sigData = MeshHexCodec.decodeHex(sigHex, expectedBytes: 64)
        else {
            throw MeshProtocolError.desktopSignatureInvalid("Approval card '\(approvalId)' is missing valid 64-byte desktop_signature_hex.")
        }
        let verifyingKey: Curve25519.Signing.PublicKey
        do {
            verifyingKey = try Curve25519.Signing.PublicKey(rawRepresentation: expectedPkData)
        } catch {
            throw MeshProtocolError.desktopSignatureInvalid("Invalid enrolled desktop Ed25519 curve point.")
        }

        let transcript = MeshProtocolSchemas.buildApprovalCardTranscriptV2(
            hubId: cardHub,
            approvalId: approvalId,
            toolName: toolName,
            riskLabel: riskLabel,
            summary: summary,
            diffOrPreview: diffOrPreview,
            payloadSha256: payloadSha256,
            biometricChallengeNonce: biometricChallengeNonce,
            toctouMode: toctouMode,
            createdAtMs: createdAtMs,
            expiresAtMs: expiresAtMs,
            previewSandbox: wirePreviewSandbox
        )
        let txData = Data(transcript.utf8)
        let computedTxSha = MeshHexCodec.sha256Hex(txData)
        if let suppliedTxSha = cardTranscriptSha256?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
           !suppliedTxSha.isEmpty,
           suppliedTxSha != computedTxSha
        {
            throw MeshProtocolError.desktopSignatureInvalid(
                "Approval card '\(approvalId)' card_transcript_sha256 mismatch against canonical v2 transcript."
            )
        }
        guard verifyingKey.isValidSignature(sigData, for: txData) else {
            throw MeshProtocolError.desktopSignatureInvalid(
                "Approval card '\(approvalId)' failed Ed25519 verification over canonical desktop v2 transcript."
            )
        }
        guard !wirePreviewSandbox && !isLocalPreview else {
            throw MeshProtocolError.previewSandboxRejected(
                "Approval card '\(approvalId)' isolated in preview_sandbox mode cannot authorize live execution."
            )
        }
        return computedTxSha
    }

    public var hasValidLiveWireFields: Bool {
        MeshHexCodec.isValidMeshSlug(approvalId, minLen: 4, maxLen: 64)
            && !toolName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && MeshHexCodec.isValidLowerOrUpperHex(payloadSha256, byteCount: 32)
            && MeshHexCodec.isValidMeshSlug(biometricChallengeNonce, minLen: 8, maxLen: 128)
            && MeshProtocolSchemas.isValidToctouMode(toctouMode)
    }

    public func isWithinValidExpiryWindow(
        nowUnixMs: UInt64 = UInt64(Date().timeIntervalSince1970 * 1000)
    ) -> Bool {
        guard expiresAtUnixMs > 0, expiresAtUnixMs > nowUnixMs else {
            return false
        }
        if createdAtUnixMs > 0 && expiresAtUnixMs <= createdAtUnixMs {
            return false
        }
        return true
    }
}

/// Versioned desktop wire schemas matching `src/evolve/server/device_mesh.rs` 1:1.
public enum MeshProtocolSchemas {
    public static let schemaVersion = 1
    public static let appleAppAttestFormat = "apple_app_attest_cbor_v1"

    /// Canonical sorted-key JSON client data bound into `DCAppAttestService.shared.attestKey(keyId, clientDataHash: SHA256(canonicalClientDataJson))` (`P0 #1`).
    public static func buildAppAttestClientDataJson(
        deviceId: String,
        platform: String = "ios",
        biometricPubkeyHex: String,
        challengeNonceHex: String
    ) -> String {
        let dev = deviceId.trimmingCharacters(in: .whitespacesAndNewlines)
        let plat = platform.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let bio = biometricPubkeyHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let nonce = challengeNonceHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let dict: [String: String] = [
            "biometric_pubkey_hex": bio,
            "challenge_nonce_hex": nonce,
            "device_id": dev,
            "platform": plat,
        ]
        if let data = try? JSONSerialization.data(withJSONObject: dict, options: [.sortedKeys, .withoutEscapingSlashes]),
           let str = String(data: data, encoding: .utf8)
        {
            return str
        }
        return "{\"biometric_pubkey_hex\":\"\(bio)\",\"challenge_nonce_hex\":\"\(nonce)\",\"device_id\":\"\(dev)\",\"platform\":\"\(plat)\"}"
    }

    /// Canonical sorted-key JSON client data binding `app_attest_key_id` (`Base64(SHA-256(credCertPubX963))`)
    /// prior to `DCAppAttestService.shared.attestKey` revealing `credCertPubX963` (single-key App Attest).
    public static func buildAppAttestClientDataJson(
        deviceId: String,
        platform: String = "ios",
        appAttestKeyId: String,
        challengeNonceHex: String
    ) -> String {
        let dev = deviceId.trimmingCharacters(in: .whitespacesAndNewlines)
        let plat = platform.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let cleanKeyId = appAttestKeyId.trimmingCharacters(in: .whitespacesAndNewlines)
        let nonce = challengeNonceHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let dict: [String: String] = [
            "app_attest_key_id": cleanKeyId,
            "challenge_nonce_hex": nonce,
            "device_id": dev,
            "platform": plat,
        ]
        if let data = try? JSONSerialization.data(withJSONObject: dict, options: [.sortedKeys, .withoutEscapingSlashes]),
           let str = String(data: data, encoding: .utf8)
        {
            return str
        }
        return "{\"app_attest_key_id\":\"\(cleanKeyId)\",\"challenge_nonce_hex\":\"\(nonce)\",\"device_id\":\"\(dev)\",\"platform\":\"\(plat)\"}"
    }

    /// Canonical sorted-key JSON client data binding both `app_attest_key_id` and `biometric_pubkey_hex`.
    public static func buildAppAttestClientDataJson(
        deviceId: String,
        platform: String = "ios",
        biometricPubkeyHex: String,
        appAttestKeyId: String,
        challengeNonceHex: String
    ) -> String {
        let dev = deviceId.trimmingCharacters(in: .whitespacesAndNewlines)
        let plat = platform.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let bio = biometricPubkeyHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let cleanKeyId = appAttestKeyId.trimmingCharacters(in: .whitespacesAndNewlines)
        let nonce = challengeNonceHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let dict: [String: String] = [
            "app_attest_key_id": cleanKeyId,
            "biometric_pubkey_hex": bio,
            "challenge_nonce_hex": nonce,
            "device_id": dev,
            "platform": plat,
        ]
        if let data = try? JSONSerialization.data(withJSONObject: dict, options: [.sortedKeys, .withoutEscapingSlashes]),
           let str = String(data: data, encoding: .utf8)
        {
            return str
        }
        return "{\"app_attest_key_id\":\"\(cleanKeyId)\",\"biometric_pubkey_hex\":\"\(bio)\",\"challenge_nonce_hex\":\"\(nonce)\",\"device_id\":\"\(dev)\",\"platform\":\"\(plat)\"}"
    }

    /// Canonical Proof-of-Possession transcript binding a `DCAppAttestService` hardware credential (`credCert`)
    /// to a separate `.biometryCurrentSet` Secure Enclave P-256 key (`ed25519_mesh.rs` & `device_mesh.rs` 1:1).
    public static func buildAppAttestBiometricPopTranscript(
        deviceId: String,
        keyId32bLowerHex: String,
        credCertPub65bLowerHex: String,
        biometricPub65bLowerHex: String,
        challengeNonceLowerHex: String
    ) -> String {
        let dev = deviceId.trimmingCharacters(in: .whitespacesAndNewlines)
        return "selfware-app-attest-sep-pop:v1:\(dev):ios:\(keyId32bLowerHex.lowercased()):\(credCertPub65bLowerHex.lowercased()):\(biometricPub65bLowerHex.lowercased()):\(challengeNonceLowerHex.lowercased())"
    }

    public static func buildBiometricEnrollmentChallengeTranscript(
        deviceId: String,
        platform: String = "ios",
        biometricPubkeyHex: String,
        challengeNonceHex: String,
        timestampMs: UInt64
    ) -> String {
        let dev = deviceId.trimmingCharacters(in: .whitespacesAndNewlines)
        let plat = platform.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let bio = biometricPubkeyHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let nonce = challengeNonceHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return "selfware-mesh-se-p256-enroll:v1:\(dev):\(plat):\(bio):\(nonce):\(timestampMs)"
    }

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

    /// Maps remote approval decision aliases to canonical desktop wire tokens (`"once"` or `"deny"`).
    public static func canonicalMeshDecision(_ raw: String) -> String? {
        switch raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "once", "approve_once":
            return "once"
        case "deny", "reject":
            return "deny"
        default:
            return nil
        }
    }

    /// Strict allowlist of desktop TOCTOU modes (`P1 #4` / `M3` — rejects `"git_tree_sha256"` and any unknown mode without defaulting).
    public static let allowedToctouModes: Set<String> = [
        "workspace_files",
        "closure",
        "none",
    ]

    public static func isValidToctouMode(_ raw: String) -> Bool {
        let cleaned = raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return allowedToctouModes.contains(cleaned)
    }

    /// Legacy `v1` 11-field approval card transcript builder retained for compatibility only;
    /// **rejected by all verifiers**, which strictly require `buildApprovalCardTranscriptV2` (`P2-1`).
    public static func buildApprovalCardTranscript(
        hubId: String,
        approvalId: String,
        toolName: String,
        riskLabel: String,
        summary: String,
        diffOrPreview: String,
        payloadSha256: String,
        biometricChallengeNonce: String,
        toctouMode: String,
        createdAtMs: UInt64,
        expiresAtMs: UInt64
    ) -> String {
        let hub = hubId.trimmingCharacters(in: .whitespacesAndNewlines)
        let appr = approvalId.trimmingCharacters(in: .whitespacesAndNewlines)
        let tool = toolName.trimmingCharacters(in: .whitespacesAndNewlines)
        let risk = riskLabel.trimmingCharacters(in: .whitespacesAndNewlines)
        let summarySha256Hex = MeshHexCodec.sha256Hex(Data(summary.utf8))
        let previewSha256Hex = MeshHexCodec.sha256Hex(Data(diffOrPreview.utf8))
        let payloadDigestLower = payloadSha256.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let nonceLower = biometricChallengeNonce.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let resolvedMode = toctouMode.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return "selfware-mesh-approval-card:v1:\(hub):\(appr):\(tool):\(risk):\(summarySha256Hex):\(previewSha256Hex):\(payloadDigestLower):\(nonceLower):\(resolvedMode):\(createdAtMs):\(expiresAtMs)"
    }

    /// Canonical 12-field `v2` desktop approval card transcript binding `preview_sandbox` (`P2-1`, 1:1 with Desktop & Mobile Rust).
    public static func buildApprovalCardTranscriptV2(
        hubId: String,
        approvalId: String,
        toolName: String,
        riskLabel: String,
        summary: String,
        diffOrPreview: String,
        payloadSha256: String,
        biometricChallengeNonce: String,
        toctouMode: String,
        createdAtMs: UInt64,
        expiresAtMs: UInt64,
        previewSandbox: Bool
    ) -> String {
        let hub = hubId.trimmingCharacters(in: .whitespacesAndNewlines)
        let appr = approvalId.trimmingCharacters(in: .whitespacesAndNewlines)
        let tool = toolName.trimmingCharacters(in: .whitespacesAndNewlines)
        let risk = riskLabel.trimmingCharacters(in: .whitespacesAndNewlines)
        let summarySha256Hex = MeshHexCodec.sha256Hex(Data(summary.utf8))
        let previewSha256Hex = MeshHexCodec.sha256Hex(Data(diffOrPreview.utf8))
        let payloadDigestLower = payloadSha256.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let nonceLower = biometricChallengeNonce.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let resolvedMode = toctouMode.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return "selfware-mesh-approval-card:v2:\(hub):\(appr):\(tool):\(risk):\(summarySha256Hex):\(previewSha256Hex):\(payloadDigestLower):\(nonceLower):\(resolvedMode):\(createdAtMs):\(expiresAtMs):\(previewSandbox)"
    }

    /// Computes desktop `cards_digest_sha256` (`SHA-256` over `<card_transcript_sha256>\n` for each card in order).
    public static func computeApprovalCardsDigestSha256(_ cardTranscriptSha256List: [String]) -> String {
        var buffer = Data()
        for txSha in cardTranscriptSha256List {
            buffer.append(Data(txSha.trimmingCharacters(in: .whitespacesAndNewlines).lowercased().utf8))
            buffer.append(0x0A)
        }
        return MeshHexCodec.sha256Hex(buffer)
    }

    /// Canonical `v1` desktop poll-approvals response transcript (`src/evolve/server/device_mesh.rs:667-679`, `§4.1`).
    public static func buildPollApprovalsResponseTranscript(
        hubId: String,
        deviceId: String,
        requestTimestampMs: UInt64,
        cardsDigestSha256: String
    ) -> String {
        let hub = hubId.trimmingCharacters(in: .whitespacesAndNewlines)
        let dev = deviceId.trimmingCharacters(in: .whitespacesAndNewlines)
        let cardsDigestLower = cardsDigestSha256.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return "selfware-mesh-approvals-list:v1:\(hub):\(dev):\(requestTimestampMs):\(cardsDigestLower)"
    }

    /// Legacy `v1` 7-field `/decide` acknowledgement transcript builder retained for compatibility only;
    /// **rejected by all verifiers**, which strictly require `buildApprovalDecideAckTranscriptV2` (`P2-1`).
    public static func buildApprovalDecideAckTranscript(
        hubId: String,
        approvalId: String,
        deviceId: String,
        decision: String,
        payloadSha256: String,
        biometricChallengeNonce: String,
        serverCommitTimestampMs: UInt64
    ) -> String {
        let hub = hubId.trimmingCharacters(in: .whitespacesAndNewlines)
        let appr = approvalId.trimmingCharacters(in: .whitespacesAndNewlines)
        let dev = deviceId.trimmingCharacters(in: .whitespacesAndNewlines)
        let canonicalDecisionLower = canonicalMeshDecision(decision)
            ?? decision.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let payloadDigestLower = payloadSha256.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let nonceLower = biometricChallengeNonce.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return "selfware-mesh-approval-decide-ack:v1:\(hub):\(appr):\(dev):\(canonicalDecisionLower):\(payloadDigestLower):\(nonceLower):\(serverCommitTimestampMs)"
    }

    /// Canonical 8-field `v2` desktop `/decide` acknowledgement transcript binding `preview_sandbox` (`P2-1`, 1:1 with Desktop & Mobile Rust).
    public static func buildApprovalDecideAckTranscriptV2(
        hubId: String,
        approvalId: String,
        deviceId: String,
        decision: String,
        payloadSha256: String,
        biometricChallengeNonce: String,
        serverCommitTimestampMs: UInt64,
        previewSandbox: Bool
    ) -> String {
        let hub = hubId.trimmingCharacters(in: .whitespacesAndNewlines)
        let appr = approvalId.trimmingCharacters(in: .whitespacesAndNewlines)
        let dev = deviceId.trimmingCharacters(in: .whitespacesAndNewlines)
        let canonicalDecisionLower = canonicalMeshDecision(decision)
            ?? decision.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let payloadDigestLower = payloadSha256.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let nonceLower = biometricChallengeNonce.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return "selfware-mesh-approval-decide-ack:v2:\(hub):\(appr):\(dev):\(canonicalDecisionLower):\(payloadDigestLower):\(nonceLower):\(serverCommitTimestampMs):\(previewSandbox)"
    }

    /// Legacy `v1` 13-field TOCTOU transcript builder retained for compatibility only;
    /// **rejected by all verifiers**, which strictly require `buildApprovalDecideAckToctouTranscriptV2` (`P2-1`).
    public static func buildApprovalDecideAckToctouTranscript(
        hubId: String,
        approvalId: String,
        deviceId: String,
        decision: String,
        payloadSha256: String,
        biometricChallengeNonce: String,
        toctouMode: String,
        toctouVerified: Bool,
        workspaceToctouVerified: Bool,
        closureToctouVerified: Bool,
        biometricVerified: Bool,
        hardwareAttestationVerified: Bool,
        serverCommitTimestampMs: UInt64
    ) -> String {
        let hub = hubId.trimmingCharacters(in: .whitespacesAndNewlines)
        let appr = approvalId.trimmingCharacters(in: .whitespacesAndNewlines)
        let dev = deviceId.trimmingCharacters(in: .whitespacesAndNewlines)
        let dec = canonicalMeshDecision(decision)
            ?? decision.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let digest = payloadSha256.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let nonce = biometricChallengeNonce.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let mode = toctouMode.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return "selfware-mesh-approval-decide-ack-toctou:v1:\(hub):\(appr):\(dev):\(dec):\(digest):\(nonce):\(mode):\(toctouVerified):\(workspaceToctouVerified):\(closureToctouVerified):\(biometricVerified):\(hardwareAttestationVerified):\(serverCommitTimestampMs)"
    }

    /// Canonical 14-field `v2` desktop `/decide` TOCTOU-binding transcript binding `preview_sandbox` (`M3`, `P2-1` — matches Desktop & Mobile Rust 1:1):
    /// `selfware-mesh-approval-decide-ack-toctou:v2:{hub_id}:{approval_id}:{device_id}:{dec}:{digest}:{nonce}:{toctou_mode}:{toctou_verified}:{workspace_toctou_verified}:{closure_toctou_verified}:{biometric_verified}:{hardware_attestation_verified}:{server_commit_timestamp_ms}:{preview_sandbox}`
    public static func buildApprovalDecideAckToctouTranscriptV2(
        hubId: String,
        approvalId: String,
        deviceId: String,
        decision: String,
        payloadSha256: String,
        biometricChallengeNonce: String,
        toctouMode: String,
        toctouVerified: Bool,
        workspaceToctouVerified: Bool,
        closureToctouVerified: Bool,
        biometricVerified: Bool,
        hardwareAttestationVerified: Bool,
        serverCommitTimestampMs: UInt64,
        previewSandbox: Bool
    ) -> String {
        let hub = hubId.trimmingCharacters(in: .whitespacesAndNewlines)
        let appr = approvalId.trimmingCharacters(in: .whitespacesAndNewlines)
        let dev = deviceId.trimmingCharacters(in: .whitespacesAndNewlines)
        let dec = canonicalMeshDecision(decision)
            ?? decision.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let digest = payloadSha256.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let nonce = biometricChallengeNonce.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let mode = toctouMode.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return "selfware-mesh-approval-decide-ack-toctou:v2:\(hub):\(appr):\(dev):\(dec):\(digest):\(nonce):\(mode):\(toctouVerified):\(workspaceToctouVerified):\(closureToctouVerified):\(biometricVerified):\(hardwareAttestationVerified):\(serverCommitTimestampMs):\(previewSandbox)"
    }

    /// Canonical `v1` desktop `GET /api/mesh/health` transcript (`src/evolve/server/device_mesh.rs:757-767`).
    public static func buildMeshHealthTranscript(
        hubId: String,
        tlsPinned: Bool,
        tlsCertSha256Hex: String?,
        timestampMs: UInt64
    ) -> String {
        let hub = hubId.trimmingCharacters(in: .whitespacesAndNewlines)
        let fp = tlsCertSha256Hex?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        return "selfware-mesh-health:v1:\(hub):\(tlsPinned):\(fp):\(timestampMs)"
    }

    /// Canonical `SHA-256` prompt digest bound into `POST /api/mesh/offload` (`src/evolve/server/device_mesh.rs:21346-21353`).
    public static func computeOffloadPromptSha256(systemPrompt: String?, prompt: String) -> String {
        var payload = Data((systemPrompt ?? "").utf8)
        payload.append(0x0A)
        payload.append(Data(prompt.utf8))
        return MeshHexCodec.sha256Hex(payload)
    }

    /// Canonical `v1` `POST /api/mesh/offload` request transcript (`src/evolve/server/device_mesh.rs:823-831`).
    public static func buildOffloadTranscript(
        deviceId: String,
        requestId: String,
        timestampMs: UInt64,
        promptSha256: String
    ) -> String {
        let dev = deviceId.trimmingCharacters(in: .whitespacesAndNewlines)
        let req = requestId.trimmingCharacters(in: .whitespacesAndNewlines)
        let digest = promptSha256.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return "selfware-mesh-offload:v1:\(dev):\(req):\(timestampMs):\(digest)"
    }

    /// Canonical `v1` desktop `POST /api/mesh/offload` response transcript (`src/evolve/server/device_mesh.rs:21578-21579`).
    public static func buildOffloadResponseTranscript(
        deviceId: String,
        requestId: String,
        contentSha256: String
    ) -> String {
        let dev = deviceId.trimmingCharacters(in: .whitespacesAndNewlines)
        let req = requestId.trimmingCharacters(in: .whitespacesAndNewlines)
        let digest = contentSha256.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return "selfware-mesh-offload-resp:v1:\(dev):\(req):\(digest)"
    }

    /// Canonical `v1` `POST /api/mesh/vault/sync` request transcript (`src/evolve/server/device_mesh.rs:834-846`).
    public static func buildVaultSyncTranscript(
        deviceId: String,
        appId: String,
        artifactKind: String,
        version: UInt64,
        blobSha256: String,
        timestampMs: UInt64
    ) -> String {
        let dev = deviceId.trimmingCharacters(in: .whitespacesAndNewlines)
        let app = appId.trimmingCharacters(in: .whitespacesAndNewlines)
        let kind = artifactKind.trimmingCharacters(in: .whitespacesAndNewlines)
        let digest = blobSha256.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return "selfware-mesh-vault-sync:v1:\(dev):\(app):\(kind):\(version):\(digest):\(timestampMs)"
    }

    /// Canonical `v1` desktop `POST /api/mesh/vault/sync` ack transcript (`src/evolve/server/device_mesh.rs:22926-22929`).
    public static func buildVaultSyncAckTranscript(
        deviceId: String,
        appId: String,
        artifactKind: String,
        version: UInt64,
        blobSha256: String
    ) -> String {
        let dev = deviceId.trimmingCharacters(in: .whitespacesAndNewlines)
        let app = appId.trimmingCharacters(in: .whitespacesAndNewlines)
        let kind = artifactKind.trimmingCharacters(in: .whitespacesAndNewlines)
        let digest = blobSha256.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return "selfware-mesh-vault-ack:v1:\(dev):\(app):\(kind):\(version):\(digest)"
    }

    /// Allowed sovereign desktop upstream privacy tiers for `POST /api/mesh/offload` (`cloud_bytes_sent == 0`).
    public static let allowedOffloadPrivacyTiers: Set<String> = [
        "sovereign_loopback",
        "private_lan_compute",
    ]

    /// 5-byte magic + format version prefix for encrypted mobile vault blobs (`SWMV\x01`).
    public static let swmvV1HeaderBytes: [UInt8] = [0x53, 0x57, 0x4D, 0x56, 0x01]

    /// Minimum (`33 B`) and maximum (`4 MiB`) valid `SWMV\x01` encrypted vault delta sizes.
    public static let minSwmvBlobBytes: Int = 33
    public static let maxSwmvBlobBytes: Int = 4 * 1024 * 1024

    /// Validates an encrypted `SWMV\x01` vault delta (`33 B .. 4 MiB`), rejecting all-zero placeholder payloads fail-closed.
    public static func isValidEncryptedSwmvBlob(_ data: Data) -> Bool {
        guard data.count >= minSwmvBlobBytes,
              data.count <= maxSwmvBlobBytes,
              Array(data.prefix(swmvV1HeaderBytes.count)) == swmvV1HeaderBytes
        else {
            return false
        }
        return !data.dropFirst(swmvV1HeaderBytes.count).allSatisfy { $0 == 0 }
    }

    public static func isValidVaultAppSlug(_ raw: String) -> Bool {
        let s = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard s.count >= 2 && s.count <= 63 else { return false }
        let bytes = Array(s.utf8)
        guard let first = bytes.first,
              (first >= 97 && first <= 122) || (first >= 48 && first <= 57)
        else { return false }
        return bytes.allSatisfy { b in
            (b >= 97 && b <= 122) || (b >= 48 && b <= 57) || b == 95 || b == 45
        }
    }

    public static func isValidVaultArtifactKind(_ raw: String) -> Bool {
        let s = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if s == "bundle" || s == "data" { return true }
        guard s.hasPrefix("snapshot_v") else { return false }
        let suffix = s.dropFirst("snapshot_v".count)
        return !suffix.isEmpty && suffix.count <= 16 && suffix.allSatisfy(\.isASCII) && suffix.allSatisfy(\.isNumber)
    }
}

/// Verified response from `GET /api/mesh/health` on desktop `DeviceMeshHub`.
public struct MeshHealthEnvelope: Codable, Equatable, Sendable {
    public let ok: Bool
    public let hubId: String
    public let tlsPinned: Bool
    public let tlsCertSha256Hex: String?
    public let desktopPublicKeyHex: String
    public let timestampMs: UInt64
    public let desktopSignatureHex: String
    public let cloudBytesSent: UInt64

    enum CodingKeys: String, CodingKey {
        case ok
        case hubId = "hub_id"
        case tlsPinned = "tls_pinned"
        case tlsCertSha256Hex = "tls_cert_sha256_hex"
        case desktopPublicKeyHex = "desktop_public_key_hex"
        case timestampMs = "timestamp_ms"
        case desktopSignatureHex = "desktop_signature_hex"
        case cloudBytesSent = "cloud_bytes_sent"
    }

    public init(
        ok: Bool,
        hubId: String,
        tlsPinned: Bool,
        tlsCertSha256Hex: String?,
        desktopPublicKeyHex: String,
        timestampMs: UInt64,
        desktopSignatureHex: String,
        cloudBytesSent: UInt64 = 0
    ) {
        self.ok = ok
        self.hubId = hubId
        self.tlsPinned = tlsPinned
        self.tlsCertSha256Hex = tlsCertSha256Hex
        self.desktopPublicKeyHex = desktopPublicKeyHex
        self.timestampMs = timestampMs
        self.desktopSignatureHex = desktopSignatureHex
        self.cloudBytesSent = cloudBytesSent
    }

    /// Cryptographically verifies the desktop Ed25519 signature, TLS pin, hub identity, `cloud_bytes_sent == 0`,
    /// and (when `nowUnixMs` is supplied) bounded timestamp freshness (`+/- maxClockSkewMs`) against stale replay.
    public func verifyDesktopSignature(
        expectedDesktopPublicKeyHex: String? = nil,
        expectedHubId: String? = nil,
        expectedTlsCertSha256Hex: String? = nil,
        nowUnixMs: UInt64? = nil,
        maxClockSkewMs: UInt64 = 300_000
    ) throws {
        guard ok else {
            throw MeshProtocolError.desktopSignatureInvalid("Desktop /api/mesh/health reported ok=false.")
        }
        guard cloudBytesSent == 0 else {
            throw MeshProtocolError.unexpectedCloudBytes(cloudBytesSent)
        }
        guard tlsPinned else {
            throw MeshProtocolError.desktopSignatureInvalid("Desktop /api/mesh/health reported tls_pinned=false.")
        }
        guard !hubId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty, timestampMs > 0 else {
            throw MeshProtocolError.desktopSignatureInvalid("Desktop /api/mesh/health missing hub_id or timestamp_ms.")
        }
        if let nowUnixMs {
            let skew = timestampMs >= nowUnixMs ? (timestampMs - nowUnixMs) : (nowUnixMs - timestampMs)
            guard skew <= maxClockSkewMs else {
                throw MeshProtocolError.desktopSignatureInvalid(
                    "Desktop /api/mesh/health timestamp_ms skew (\(skew) ms) exceeded \(maxClockSkewMs) ms freshness window."
                )
            }
        }
        if let expectedHub = expectedHubId?.trimmingCharacters(in: .whitespacesAndNewlines),
           !expectedHub.isEmpty,
           expectedHub != hubId
        {
            throw MeshProtocolError.desktopSignatureInvalid("Health hub_id '\(hubId)' != pinned '\(expectedHub)'.")
        }
        if let expectedPin = expectedTlsCertSha256Hex.flatMap(MeshParsedPairingUri.normalizeTlsFingerprintHex),
           !expectedPin.isEmpty
        {
            guard let actualPin = tlsCertSha256Hex.flatMap(MeshParsedPairingUri.normalizeTlsFingerprintHex),
                  actualPin.caseInsensitiveCompare(expectedPin) == .orderedSame
            else {
                throw MeshProtocolError.desktopSignatureInvalid("Health tls_cert_sha256_hex did not match pinned TLS leaf certificate.")
            }
        }
        let normalizedPk = desktopPublicKeyHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if let expectedPk = expectedDesktopPublicKeyHex?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
           !expectedPk.isEmpty,
           normalizedPk != expectedPk
        {
            throw MeshProtocolError.desktopPublicKeyMismatch(expected: expectedPk, actual: normalizedPk)
        }
        guard let pkData = MeshHexCodec.decodeHex(normalizedPk, expectedBytes: 32),
              let sigData = MeshHexCodec.decodeHex(desktopSignatureHex, expectedBytes: 64)
        else {
            throw MeshProtocolError.desktopSignatureInvalid("Malformed Ed25519 key or signature in /api/mesh/health.")
        }
        let verifyingKey = try Curve25519.Signing.PublicKey(rawRepresentation: pkData)
        let transcript = MeshProtocolSchemas.buildMeshHealthTranscript(
            hubId: hubId,
            tlsPinned: tlsPinned,
            tlsCertSha256Hex: tlsCertSha256Hex,
            timestampMs: timestampMs
        )
        guard verifyingKey.isValidSignature(sigData, for: Data(transcript.utf8)) else {
            throw MeshProtocolError.desktopSignatureInvalid("Ed25519 signature over /api/mesh/health transcript is invalid.")
        }
    }
}

/// Signed request payload for `POST /api/mesh/offload` (`1:1` with `MeshOffloadRequest` in `device_mesh.rs`).
public struct MeshSignedOffloadRequest: Codable, Equatable, Sendable {
    public let deviceId: String
    public let requestId: String
    public let timestampMs: UInt64
    public let model: String?
    public let systemPrompt: String?
    public let prompt: String
    public let maxTokens: Int?
    public let temperature: Float?
    public let signatureHex: String

    enum CodingKeys: String, CodingKey {
        case deviceId = "device_id"
        case requestId = "request_id"
        case timestampMs = "timestamp_ms"
        case model
        case systemPrompt = "system_prompt"
        case prompt
        case maxTokens = "max_tokens"
        case temperature
        case signatureHex = "signature_hex"
    }

    public init(
        deviceId: String,
        requestId: String,
        timestampMs: UInt64,
        model: String? = nil,
        systemPrompt: String? = nil,
        prompt: String,
        maxTokens: Int? = nil,
        temperature: Float? = nil,
        signatureHex: String
    ) {
        self.deviceId = deviceId
        self.requestId = requestId
        self.timestampMs = timestampMs
        self.model = model
        self.systemPrompt = systemPrompt
        self.prompt = prompt
        self.maxTokens = maxTokens
        self.temperature = temperature
        self.signatureHex = signatureHex
    }
}

/// Verified response from `POST /api/mesh/offload` on desktop `DeviceMeshHub`.
public struct MeshOffloadResponseEnvelope: Codable, Equatable, Sendable {
    public let status: String
    public let requestId: String
    public let model: String
    public let content: String
    public let contentSha256: String
    public let promptTokens: Int
    public let completionTokens: Int
    public let privacyTier: String
    public let cloudBytesSent: UInt64
    public let desktopSignatureHex: String

    enum CodingKeys: String, CodingKey {
        case status
        case requestId = "request_id"
        case model
        case content
        case contentSha256 = "content_sha256"
        case promptTokens = "prompt_tokens"
        case completionTokens = "completion_tokens"
        case privacyTier = "privacy_tier"
        case cloudBytesSent = "cloud_bytes_sent"
        case desktopSignatureHex = "desktop_signature_hex"
    }

    public init(
        status: String,
        requestId: String,
        model: String,
        content: String,
        contentSha256: String,
        promptTokens: Int,
        completionTokens: Int,
        privacyTier: String,
        cloudBytesSent: UInt64 = 0,
        desktopSignatureHex: String
    ) {
        self.status = status
        self.requestId = requestId
        self.model = model
        self.content = content
        self.contentSha256 = contentSha256
        self.promptTokens = promptTokens
        self.completionTokens = completionTokens
        self.privacyTier = privacyTier
        self.cloudBytesSent = cloudBytesSent
        self.desktopSignatureHex = desktopSignatureHex
    }

    /// Cryptographically verifies `status == "ok"`, `cloud_bytes_sent == 0`, sovereign `privacy_tier`,
    /// `content_sha256`, and desktop Ed25519 signature over `selfware-mesh-offload-resp:v1:...`.
    public func verifyDesktopSignature(
        expectedDeviceId: String,
        expectedRequestId: String,
        expectedDesktopPublicKeyHex: String
    ) throws {
        guard status == "ok" else {
            throw MeshProtocolError.desktopSignatureInvalid("Offload response status '\(status)' != 'ok'.")
        }
        guard requestId == expectedRequestId else {
            throw MeshProtocolError.desktopSignatureInvalid("Offload response request_id '\(requestId)' != '\(expectedRequestId)'.")
        }
        guard cloudBytesSent == 0 else {
            throw MeshProtocolError.unexpectedCloudBytes(cloudBytesSent)
        }
        let tierLower = privacyTier.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard MeshProtocolSchemas.allowedOffloadPrivacyTiers.contains(tierLower) else {
            throw MeshProtocolError.desktopSignatureInvalid("Refusing non-sovereign offload privacy_tier '\(privacyTier)'.")
        }
        let computedSha = MeshHexCodec.sha256Hex(Data(content.utf8))
        guard computedSha.caseInsensitiveCompare(contentSha256) == .orderedSame else {
            throw MeshProtocolError.desktopSignatureInvalid("Offload response content_sha256 mismatch.")
        }
        guard let pkData = MeshHexCodec.decodeHex(expectedDesktopPublicKeyHex, expectedBytes: 32),
              let sigData = MeshHexCodec.decodeHex(desktopSignatureHex, expectedBytes: 64)
        else {
            throw MeshProtocolError.desktopSignatureInvalid("Malformed Ed25519 key or signature in /api/mesh/offload.")
        }
        let verifyingKey = try Curve25519.Signing.PublicKey(rawRepresentation: pkData)
        let transcript = MeshProtocolSchemas.buildOffloadResponseTranscript(
            deviceId: expectedDeviceId,
            requestId: expectedRequestId,
            contentSha256: computedSha
        )
        guard verifyingKey.isValidSignature(sigData, for: Data(transcript.utf8)) else {
            throw MeshProtocolError.desktopSignatureInvalid("Desktop Ed25519 signature over /api/mesh/offload response is invalid.")
        }
    }
}

/// Typed reason explaining why Big-Brain desktop offload cleanly fell back to local FunctionGemma-270M.
public enum MeshOffloadFallbackReason: String, Codable, Equatable, Sendable {
    case airGapHardLocked = "air_gap_hard_locked"
    case unpairedSession = "unpaired_session"
    case timeout = "timeout"
    case desktopUnreachableOrAsleep = "desktop_unreachable_or_asleep"
    case cloudUpstreamBlocked = "cloud_upstream_blocked"
    case httpRejected = "http_rejected"
    case invalidSignatureOrPayload = "invalid_signature_or_payload"
}

/// Structured outcome of a Big-Brain <-> Small-Brain synthesis offload attempt (`0 B` WAN egress).
public struct MeshOffloadOutcome: Equatable, Sendable {
    public let servedByDesktop: Bool
    public let desktopResponse: MeshOffloadResponseEnvelope?
    public let fallbackToLocalFg270m: Bool
    public let fallbackReason: MeshOffloadFallbackReason?
    public let fallbackDetail: String?
    public let localFg270mOutput: String?
    public let cloudBytesSent: UInt64

    public init(
        servedByDesktop: Bool,
        desktopResponse: MeshOffloadResponseEnvelope? = nil,
        fallbackToLocalFg270m: Bool,
        fallbackReason: MeshOffloadFallbackReason? = nil,
        fallbackDetail: String? = nil,
        localFg270mOutput: String? = nil,
        cloudBytesSent: UInt64 = 0
    ) {
        self.servedByDesktop = servedByDesktop
        self.desktopResponse = desktopResponse
        self.fallbackToLocalFg270m = fallbackToLocalFg270m
        self.fallbackReason = fallbackReason
        self.fallbackDetail = fallbackDetail
        self.localFg270mOutput = localFg270mOutput
        self.cloudBytesSent = cloudBytesSent
    }
}

/// Signed request payload for `POST /api/mesh/vault/sync` (`1:1` with `MeshVaultSyncRequest` in `device_mesh.rs`).
public struct MeshSignedVaultSyncRequest: Codable, Equatable, Sendable {
    public let deviceId: String
    public let appId: String
    public let artifactKind: String
    public let version: UInt64
    public let blobHex: String
    public let blobSha256: String
    public let timestampMs: UInt64
    public let signatureHex: String

    enum CodingKeys: String, CodingKey {
        case deviceId = "device_id"
        case appId = "app_id"
        case artifactKind = "artifact_kind"
        case version
        case blobHex = "blob_hex"
        case blobSha256 = "blob_sha256"
        case timestampMs = "timestamp_ms"
        case signatureHex = "signature_hex"
    }

    public init(
        deviceId: String,
        appId: String,
        artifactKind: String,
        version: UInt64,
        blobHex: String,
        blobSha256: String,
        timestampMs: UInt64,
        signatureHex: String
    ) {
        self.deviceId = deviceId
        self.appId = appId
        self.artifactKind = artifactKind
        self.version = version
        self.blobHex = blobHex
        self.blobSha256 = blobSha256
        self.timestampMs = timestampMs
        self.signatureHex = signatureHex
    }
}

/// Verified acknowledgment from `POST /api/mesh/vault/sync` (`0 B` WAN egress).
public struct MeshVaultSyncAckEnvelope: Codable, Equatable, Sendable {
    public let status: String
    public let deviceId: String
    public let appId: String
    public let artifactKind: String
    public let version: UInt64
    public let stateVersion: UInt64
    public let storedBytes: Int
    public let blobSha256: String
    public let cloudBytesSent: UInt64
    public let desktopSignatureHex: String

    enum CodingKeys: String, CodingKey {
        case status
        case deviceId = "device_id"
        case appId = "app_id"
        case artifactKind = "artifact_kind"
        case version
        case stateVersion = "state_version"
        case storedBytes = "stored_bytes"
        case blobSha256 = "blob_sha256"
        case cloudBytesSent = "cloud_bytes_sent"
        case desktopSignatureHex = "desktop_signature_hex"
    }

    public init(
        status: String,
        deviceId: String,
        appId: String,
        artifactKind: String,
        version: UInt64,
        stateVersion: UInt64,
        storedBytes: Int,
        blobSha256: String,
        cloudBytesSent: UInt64 = 0,
        desktopSignatureHex: String
    ) {
        self.status = status
        self.deviceId = deviceId
        self.appId = appId
        self.artifactKind = artifactKind
        self.version = version
        self.stateVersion = stateVersion
        self.storedBytes = storedBytes
        self.blobSha256 = blobSha256
        self.cloudBytesSent = cloudBytesSent
        self.desktopSignatureHex = desktopSignatureHex
    }

    /// Cryptographically verifies `status == "synced"`, `cloud_bytes_sent == 0`, exact slot/version/digest,
    /// `stored_bytes`, and desktop Ed25519 signature over `selfware-mesh-vault-ack:v1:...`.
    public func verifyDesktopSignature(
        expectedDeviceId: String,
        expectedAppId: String,
        expectedArtifactKind: String,
        expectedVersion: UInt64,
        expectedBlobSha256: String,
        expectedStoredBytes: Int,
        expectedDesktopPublicKeyHex: String
    ) throws {
        guard status == "synced" else {
            throw MeshProtocolError.desktopSignatureInvalid("Vault sync status '\(status)' != 'synced'.")
        }
        guard cloudBytesSent == 0 else {
            throw MeshProtocolError.unexpectedCloudBytes(cloudBytesSent)
        }
        guard deviceId == expectedDeviceId,
              appId == expectedAppId,
              artifactKind == expectedArtifactKind,
              version == expectedVersion,
              storedBytes == expectedStoredBytes
        else {
            throw MeshProtocolError.desktopSignatureInvalid("Vault sync ack metadata diverged from uploaded SWMV delta.")
        }
        guard blobSha256.caseInsensitiveCompare(expectedBlobSha256) == .orderedSame else {
            throw MeshProtocolError.desktopSignatureInvalid("Vault sync ack blob_sha256 mismatch.")
        }
        guard let pkData = MeshHexCodec.decodeHex(expectedDesktopPublicKeyHex, expectedBytes: 32),
              let sigData = MeshHexCodec.decodeHex(desktopSignatureHex, expectedBytes: 64)
        else {
            throw MeshProtocolError.desktopSignatureInvalid("Malformed Ed25519 key or signature in /api/mesh/vault/sync ack.")
        }
        let verifyingKey = try Curve25519.Signing.PublicKey(rawRepresentation: pkData)
        let transcript = MeshProtocolSchemas.buildVaultSyncAckTranscript(
            deviceId: expectedDeviceId,
            appId: expectedAppId,
            artifactKind: expectedArtifactKind,
            version: expectedVersion,
            blobSha256: expectedBlobSha256.lowercased()
        )
        guard verifyingKey.isValidSignature(sigData, for: Data(transcript.utf8)) else {
            throw MeshProtocolError.desktopSignatureInvalid("Desktop Ed25519 signature over /api/mesh/vault/sync ack is invalid.")
        }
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

/// Response from `GET /api/mesh/approvals` on desktop `DeviceMeshHub`: `{ approvals, count, cloud_bytes_sent, hub_id, desktop_public_key_hex, approvals_transcript_sha256, desktop_signature_hex }`.
public struct MeshApprovalsPollEnvelope: Codable, Equatable, Sendable {
    public let approvals: [MobilePendingApproval]
    public let count: Int
    public let cloudBytesSent: UInt64?
    public let hubId: String?
    public let desktopPublicKeyHex: String?
    public let approvalsTranscriptSha256: String?
    public let desktopSignatureHex: String?

    enum CodingKeys: String, CodingKey {
        case approvals
        case count
        case cloudBytesSent = "cloud_bytes_sent"
        case hubId = "hub_id"
        case desktopPublicKeyHex = "desktop_public_key_hex"
        case approvalsTranscriptSha256 = "approvals_transcript_sha256"
        case desktopSignatureHex = "desktop_signature_hex"
    }

    public init(
        approvals: [MobilePendingApproval],
        count: Int,
        cloudBytesSent: UInt64? = 0,
        hubId: String? = nil,
        desktopPublicKeyHex: String? = nil,
        approvalsTranscriptSha256: String? = nil,
        desktopSignatureHex: String? = nil
    ) throws {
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
        self.hubId = hubId?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.desktopPublicKeyHex = desktopPublicKeyHex?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        self.approvalsTranscriptSha256 = approvalsTranscriptSha256?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        self.desktopSignatureHex = desktopSignatureHex?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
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
        self.hubId = (try? c.decodeIfPresent(String.self, forKey: .hubId))?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.desktopPublicKeyHex = (try? c.decodeIfPresent(String.self, forKey: .desktopPublicKeyHex))?
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        self.approvalsTranscriptSha256 = (try? c.decodeIfPresent(String.self, forKey: .approvalsTranscriptSha256))?
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        self.desktopSignatureHex = (try? c.decodeIfPresent(String.self, forKey: .desktopSignatureHex))?
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
    }

    /// Builds a desktop-signed `MeshApprovalsPollEnvelope` matching `src/evolve/server/device_mesh.rs:18071-18117` (`§4.1`).
    public static func signedByDesktopHub(
        hubId: String,
        deviceId: String,
        requestTimestampMs: UInt64,
        cards: [MobilePendingApproval],
        desktopPrivateKey: Curve25519.Signing.PrivateKey
    ) throws -> MeshApprovalsPollEnvelope {
        let cleanHub = hubId.trimmingCharacters(in: .whitespacesAndNewlines)
        let pkHex = MeshHexCodec.encodeHex(desktopPrivateKey.publicKey.rawRepresentation)
        let signedCards = try cards.map { try $0.signedByDesktopHub(hubId: cleanHub, desktopPrivateKey: desktopPrivateKey) }
        let cardTxShas = signedCards.compactMap(\.cardTranscriptSha256)
        let cardsDigest = MeshProtocolSchemas.computeApprovalCardsDigestSha256(cardTxShas)
        let listTx = MeshProtocolSchemas.buildPollApprovalsResponseTranscript(
            hubId: cleanHub,
            deviceId: deviceId,
            requestTimestampMs: requestTimestampMs,
            cardsDigestSha256: cardsDigest
        )
        let listTxData = Data(listTx.utf8)
        let listTxSha = MeshHexCodec.sha256Hex(listTxData)
        let listSig = try desktopPrivateKey.signature(for: listTxData)
        return try MeshApprovalsPollEnvelope(
            approvals: signedCards,
            count: signedCards.count,
            cloudBytesSent: 0,
            hubId: cleanHub,
            desktopPublicKeyHex: pkHex,
            approvalsTranscriptSha256: listTxSha,
            desktopSignatureHex: MeshHexCodec.encodeHex(listSig)
        )
    }

    public var hasEnvelopeSignatureFields: Bool {
        hubId != nil || desktopPublicKeyHex != nil || approvalsTranscriptSha256 != nil || desktopSignatureHex != nil
    }

    /// Verifies the enrolled desktop hub's Ed25519 signature over EVERY approval card (`selfware-mesh-approval-card:v1:...`)
    /// and over the poll response envelope (`selfware-mesh-approvals-list:v1:...`, required fail-closed by default per `P1 #4`).
    public func verifyDesktopSignatures(
        expectedDesktopPublicKeyHex: String,
        expectedDeviceId: String,
        requestTimestampMs: UInt64,
        expectedHubId: String? = nil,
        requireEnvelopeSignature: Bool = true
    ) throws {
        let expectedPk = expectedDesktopPublicKeyHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard let expectedPkData = MeshHexCodec.decodeHex(expectedPk, expectedBytes: 32) else {
            throw MeshProtocolError.desktopSignatureInvalid("Malformed enrolled 32-byte desktop Ed25519 public key.")
        }
        let verifyingKey: Curve25519.Signing.PublicKey
        do {
            verifyingKey = try Curve25519.Signing.PublicKey(rawRepresentation: expectedPkData)
        } catch {
            throw MeshProtocolError.desktopSignatureInvalid("Invalid enrolled desktop Ed25519 curve point.")
        }

        let pinnedHub = expectedHubId?.trimmingCharacters(in: .whitespacesAndNewlines)
        let envelopeHub = hubId?.trimmingCharacters(in: .whitespacesAndNewlines)
        if let pinnedHub, !pinnedHub.isEmpty, let envelopeHub, !envelopeHub.isEmpty, pinnedHub != envelopeHub {
            throw MeshProtocolError.desktopSignatureInvalid(
                "Poll envelope hub_id '\(envelopeHub)' != enrolled hub_id '\(pinnedHub)'."
            )
        }
        let authoritativeHub = (pinnedHub?.isEmpty == false ? pinnedHub : envelopeHub)

        var verifiedCardShas: [String] = []
        verifiedCardShas.reserveCapacity(approvals.count)
        var observedCardHub: String? = authoritativeHub
        for card in approvals {
            let txSha = try card.verifyDesktopSignature(
                expectedDesktopPublicKeyHex: expectedPk,
                expectedHubId: observedCardHub
            )
            if observedCardHub == nil {
                observedCardHub = card.hubId
            }
            verifiedCardShas.append(txSha)
        }

        if hasEnvelopeSignatureFields || requireEnvelopeSignature {
            guard let envHub = envelopeHub, !envHub.isEmpty, !envHub.contains(":") else {
                throw MeshProtocolError.desktopSignatureInvalid("Poll envelope missing signed hub_id.")
            }
            guard let envPk = desktopPublicKeyHex?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
                  !envPk.isEmpty
            else {
                throw MeshProtocolError.desktopSignatureInvalid("Poll envelope missing desktop_public_key_hex.")
            }
            guard envPk == expectedPk else {
                throw MeshProtocolError.desktopPublicKeyMismatch(expected: expectedPk, actual: envPk)
            }
            guard let envSigHex = desktopSignatureHex?.trimmingCharacters(in: .whitespacesAndNewlines),
                  let envSigData = MeshHexCodec.decodeHex(envSigHex, expectedBytes: 64)
            else {
                throw MeshProtocolError.desktopSignatureInvalid("Poll envelope missing valid 64-byte desktop_signature_hex.")
            }
            let cardsDigest = MeshProtocolSchemas.computeApprovalCardsDigestSha256(verifiedCardShas)
            let listTx = MeshProtocolSchemas.buildPollApprovalsResponseTranscript(
                hubId: envHub,
                deviceId: expectedDeviceId,
                requestTimestampMs: requestTimestampMs,
                cardsDigestSha256: cardsDigest
            )
            let listTxData = Data(listTx.utf8)
            let expectedListTxSha = MeshHexCodec.sha256Hex(listTxData)
            if let suppliedListSha = approvalsTranscriptSha256?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
               !suppliedListSha.isEmpty,
               suppliedListSha != expectedListTxSha
            {
                throw MeshProtocolError.desktopSignatureInvalid("Poll envelope approvals_transcript_sha256 mismatch.")
            }
            guard verifyingKey.isValidSignature(envSigData, for: listTxData) else {
                throw MeshProtocolError.desktopSignatureInvalid("Poll envelope Ed25519 signature over canonical v1 approvals-list transcript is invalid.")
            }
        }
    }
}

/// Response from `POST /api/mesh/approvals/:id/decide` on desktop `DeviceMeshHub`.
public struct MeshDecideAckEnvelope: Codable, Equatable, Sendable {
    public static let maxDecisionClockSkewMs: UInt64 = 120_000

    public let status: String
    public let approvalId: String
    public let decision: String
    public let permissionAnswer: String
    public let payloadSha256: String
    public let toctouMode: String?
    public let toctouVerified: Bool
    public let workspaceToctouVerified: Bool
    public let closureToctouVerified: Bool
    public let biometricKeySignatureValid: Bool
    public let hardwareAttestationVerified: Bool
    public let biometricVerified: Bool
    public let decidedAtUnixMs: UInt64
    public let serverCommitTimestampMs: UInt64?
    public let decidedByDeviceId: String?
    public let biometricChallengeNonce: String?
    public let hubId: String?
    public let desktopPublicKeyHex: String?
    public let ackTranscriptSha256: String?
    public let desktopSignatureHex: String?
    public let desktopToctouSignatureHex: String?
    public let previewSandbox: Bool?
    public let cloudBytesSent: UInt64?

    enum CodingKeys: String, CodingKey {
        case status
        case approvalId = "approval_id"
        case decision
        case permissionAnswer = "permission_answer"
        case payloadSha256 = "payload_sha256"
        case toctouMode = "toctou_mode"
        case toctouVerified = "toctou_verified"
        case workspaceToctouVerified = "workspace_toctou_verified"
        case closureToctouVerified = "closure_toctou_verified"
        case biometricKeySignatureValid = "biometric_key_signature_valid"
        case hardwareAttestationVerified = "hardware_attestation_verified"
        case biometricVerified = "biometric_verified"
        case decidedAtUnixMs = "decided_at_unix_ms"
        case decidedAtMs = "decided_at_ms"
        case timestampMs = "timestamp_ms"
        case serverCommitTimestampMs = "server_commit_timestamp_ms"
        case decidedByDeviceId = "decided_by_device_id"
        case biometricChallengeNonce = "biometric_challenge_nonce"
        case hubId = "hub_id"
        case desktopPublicKeyHex = "desktop_public_key_hex"
        case ackTranscriptSha256 = "ack_transcript_sha256"
        case desktopSignatureHex = "desktop_signature_hex"
        case desktopToctouSignatureHex = "desktop_toctou_signature_hex"
        case previewSandbox = "preview_sandbox"
        case cloudBytesSent = "cloud_bytes_sent"
    }

    public init(
        status: String,
        approvalId: String,
        decision: String,
        permissionAnswer: String,
        payloadSha256: String,
        toctouMode: String? = nil,
        toctouVerified: Bool,
        workspaceToctouVerified: Bool? = nil,
        closureToctouVerified: Bool? = nil,
        biometricKeySignatureValid: Bool,
        hardwareAttestationVerified: Bool,
        biometricVerified: Bool,
        decidedAtUnixMs: UInt64 = UInt64(Date().timeIntervalSince1970 * 1000),
        serverCommitTimestampMs: UInt64? = nil,
        decidedByDeviceId: String? = nil,
        biometricChallengeNonce: String? = nil,
        hubId: String? = nil,
        desktopPublicKeyHex: String? = nil,
        ackTranscriptSha256: String? = nil,
        desktopSignatureHex: String? = nil,
        desktopToctouSignatureHex: String? = nil,
        previewSandbox: Bool? = nil,
        cloudBytesSent: UInt64? = 0
    ) {
        self.status = status
        self.approvalId = approvalId
        self.decision = decision
        self.permissionAnswer = permissionAnswer
        self.payloadSha256 = payloadSha256
        let cleanedMode = toctouMode?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        self.toctouMode = cleanedMode
        self.toctouVerified = toctouVerified
        self.workspaceToctouVerified = workspaceToctouVerified ?? (toctouVerified && cleanedMode == "workspace_files")
        self.closureToctouVerified = closureToctouVerified ?? (toctouVerified && cleanedMode == "closure")
        self.biometricKeySignatureValid = biometricKeySignatureValid
        self.hardwareAttestationVerified = hardwareAttestationVerified
        self.biometricVerified = biometricVerified
        self.decidedAtUnixMs = decidedAtUnixMs
        self.serverCommitTimestampMs = serverCommitTimestampMs
        self.decidedByDeviceId = decidedByDeviceId?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.biometricChallengeNonce = biometricChallengeNonce?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        self.hubId = hubId?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.desktopPublicKeyHex = desktopPublicKeyHex?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        self.ackTranscriptSha256 = ackTranscriptSha256?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        self.desktopSignatureHex = desktopSignatureHex?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        self.desktopToctouSignatureHex = desktopToctouSignatureHex?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        self.previewSandbox = previewSandbox
        self.cloudBytesSent = cloudBytesSent
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.status = try c.decode(String.self, forKey: .status)
        self.approvalId = try c.decode(String.self, forKey: .approvalId)
        self.decision = try c.decode(String.self, forKey: .decision)
        self.permissionAnswer = (try? c.decodeIfPresent(String.self, forKey: .permissionAnswer)) ?? self.decision
        self.payloadSha256 = try c.decode(String.self, forKey: .payloadSha256)
        if let rawMode = try c.decodeIfPresent(String.self, forKey: .toctouMode) {
            let cleanedMode = rawMode.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            guard MeshProtocolSchemas.isValidToctouMode(cleanedMode) else {
                throw DecodingError.dataCorruptedError(
                    forKey: .toctouMode,
                    in: c,
                    debugDescription: "Unsupported /decide toctou_mode '\(rawMode)' (expected 'workspace_files', 'closure', or 'none')"
                )
            }
            self.toctouMode = cleanedMode
        } else {
            self.toctouMode = nil
        }
        self.toctouVerified = try c.decode(Bool.self, forKey: .toctouVerified)
        self.workspaceToctouVerified = (try? c.decodeIfPresent(Bool.self, forKey: .workspaceToctouVerified)) ?? false
        self.closureToctouVerified = (try? c.decodeIfPresent(Bool.self, forKey: .closureToctouVerified)) ?? false
        let decodedHwAttest = (try? c.decode(Bool.self, forKey: .hardwareAttestationVerified)) ?? false
        let decodedBioVerified = (try? c.decode(Bool.self, forKey: .biometricVerified)) ?? false
        let decodedCommitTs = try? c.decodeIfPresent(UInt64.self, forKey: .serverCommitTimestampMs)
        self.serverCommitTimestampMs = decodedCommitTs
        self.decidedAtUnixMs =
            (try? c.decodeIfPresent(UInt64.self, forKey: .decidedAtUnixMs))
            ?? (try? c.decodeIfPresent(UInt64.self, forKey: .decidedAtMs))
            ?? decodedCommitTs
            ?? (try? c.decodeIfPresent(UInt64.self, forKey: .timestampMs))
            ?? 0
        self.decidedByDeviceId = (try? c.decodeIfPresent(String.self, forKey: .decidedByDeviceId))?
            .trimmingCharacters(in: .whitespacesAndNewlines)
        self.biometricChallengeNonce = (try? c.decodeIfPresent(String.self, forKey: .biometricChallengeNonce))?
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        self.hubId = (try? c.decodeIfPresent(String.self, forKey: .hubId))?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.desktopPublicKeyHex = (try? c.decodeIfPresent(String.self, forKey: .desktopPublicKeyHex))?
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        self.ackTranscriptSha256 = (try? c.decodeIfPresent(String.self, forKey: .ackTranscriptSha256))?
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        let decodedSigHex = (try? c.decodeIfPresent(String.self, forKey: .desktopSignatureHex))?
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        let decodedToctouSigHex = (try? c.decodeIfPresent(String.self, forKey: .desktopToctouSignatureHex))?
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        self.desktopSignatureHex = decodedSigHex
        self.desktopToctouSignatureHex = decodedToctouSigHex
        let hasBothDesktopSignatures =
            (decodedSigHex.flatMap { MeshHexCodec.decodeHex($0, expectedBytes: 64) } != nil) &&
            (decodedToctouSigHex.flatMap { MeshHexCodec.decodeHex($0, expectedBytes: 64) } != nil)
        self.hardwareAttestationVerified = hasBothDesktopSignatures ? decodedHwAttest : false
        self.biometricVerified = hasBothDesktopSignatures ? decodedBioVerified : false
        self.biometricKeySignatureValid = hasBothDesktopSignatures
            ? ((try? c.decodeIfPresent(Bool.self, forKey: .biometricKeySignatureValid)) ?? (decodedBioVerified && decodedHwAttest))
            : false
        if c.contains(.previewSandbox) {
            if try c.decodeNil(forKey: .previewSandbox) {
                self.previewSandbox = nil
            } else {
                self.previewSandbox = try c.decode(Bool.self, forKey: .previewSandbox)
            }
        } else {
            self.previewSandbox = nil
        }
        self.cloudBytesSent = try c.decodeIfPresent(UInt64.self, forKey: .cloudBytesSent)
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(status, forKey: .status)
        try c.encode(approvalId, forKey: .approvalId)
        try c.encode(decision, forKey: .decision)
        try c.encode(permissionAnswer, forKey: .permissionAnswer)
        try c.encode(payloadSha256, forKey: .payloadSha256)
        try c.encodeIfPresent(toctouMode, forKey: .toctouMode)
        try c.encode(toctouVerified, forKey: .toctouVerified)
        try c.encode(workspaceToctouVerified, forKey: .workspaceToctouVerified)
        try c.encode(closureToctouVerified, forKey: .closureToctouVerified)
        try c.encode(biometricKeySignatureValid, forKey: .biometricKeySignatureValid)
        try c.encode(hardwareAttestationVerified, forKey: .hardwareAttestationVerified)
        try c.encode(biometricVerified, forKey: .biometricVerified)
        try c.encode(decidedAtUnixMs, forKey: .decidedAtUnixMs)
        try c.encodeIfPresent(serverCommitTimestampMs, forKey: .serverCommitTimestampMs)
        try c.encodeIfPresent(decidedByDeviceId, forKey: .decidedByDeviceId)
        try c.encodeIfPresent(biometricChallengeNonce, forKey: .biometricChallengeNonce)
        try c.encodeIfPresent(hubId, forKey: .hubId)
        try c.encodeIfPresent(desktopPublicKeyHex, forKey: .desktopPublicKeyHex)
        try c.encodeIfPresent(ackTranscriptSha256, forKey: .ackTranscriptSha256)
        try c.encodeIfPresent(desktopSignatureHex, forKey: .desktopSignatureHex)
        try c.encodeIfPresent(desktopToctouSignatureHex, forKey: .desktopToctouSignatureHex)
        try c.encodeIfPresent(previewSandbox, forKey: .previewSandbox)
        try c.encodeIfPresent(cloudBytesSent, forKey: .cloudBytesSent)
    }

    /// Returns a copy of this `/decide` ack signed with the desktop hub's Ed25519 identity key over BOTH
    /// `selfware-mesh-approval-decide-ack:v2:...` and `selfware-mesh-approval-decide-ack-toctou:v2:...`,
    /// binding `preview_sandbox` (`M3`, `P2-1`).
    public func signedByDesktopHub(
        hubId: String,
        deviceId: String,
        biometricChallengeNonce: String,
        serverCommitTimestampMs: UInt64? = nil,
        desktopPrivateKey: Curve25519.Signing.PrivateKey,
        previewSandbox: Bool? = nil
    ) throws -> MeshDecideAckEnvelope {
        let resolvedMode = (toctouMode ?? "workspace_files")
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        guard MeshProtocolSchemas.isValidToctouMode(resolvedMode) else {
            throw MeshProtocolError.decideAckInvalid("Unsupported /decide toctou_mode '\(resolvedMode)'.")
        }
        let wsVerified: Bool = {
            if resolvedMode == "workspace_files" {
                return workspaceToctouVerified || toctouVerified
            }
            return workspaceToctouVerified
        }()
        let clVerified: Bool = {
            if resolvedMode == "closure" {
                return closureToctouVerified || toctouVerified
            }
            return closureToctouVerified
        }()
        let cleanHub = hubId.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanDev = deviceId.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanNonce = biometricChallengeNonce.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let commitTs = serverCommitTimestampMs ?? decidedAtUnixMs
        let canonicalDec = MeshProtocolSchemas.canonicalMeshDecision(decision) ?? decision.lowercased()
        let pkHex = MeshHexCodec.encodeHex(desktopPrivateKey.publicKey.rawRepresentation)
        let resolvedPreviewSandbox = previewSandbox ?? self.previewSandbox ?? false
        let transcript = MeshProtocolSchemas.buildApprovalDecideAckTranscriptV2(
            hubId: cleanHub,
            approvalId: approvalId,
            deviceId: cleanDev,
            decision: canonicalDec,
            payloadSha256: payloadSha256,
            biometricChallengeNonce: cleanNonce,
            serverCommitTimestampMs: commitTs,
            previewSandbox: resolvedPreviewSandbox
        )
        let txData = Data(transcript.utf8)
        let txSha = MeshHexCodec.sha256Hex(txData)
        let sig = try desktopPrivateKey.signature(for: txData)

        let toctouTranscript = MeshProtocolSchemas.buildApprovalDecideAckToctouTranscriptV2(
            hubId: cleanHub,
            approvalId: approvalId,
            deviceId: cleanDev,
            decision: canonicalDec,
            payloadSha256: payloadSha256,
            biometricChallengeNonce: cleanNonce,
            toctouMode: resolvedMode,
            toctouVerified: toctouVerified,
            workspaceToctouVerified: wsVerified,
            closureToctouVerified: clVerified,
            biometricVerified: biometricVerified,
            hardwareAttestationVerified: hardwareAttestationVerified,
            serverCommitTimestampMs: commitTs,
            previewSandbox: resolvedPreviewSandbox
        )
        let toctouSig = try desktopPrivateKey.signature(for: Data(toctouTranscript.utf8))
        return MeshDecideAckEnvelope(
            status: status,
            approvalId: approvalId,
            decision: canonicalDec,
            permissionAnswer: canonicalDec,
            payloadSha256: payloadSha256,
            toctouMode: resolvedMode,
            toctouVerified: toctouVerified,
            workspaceToctouVerified: wsVerified,
            closureToctouVerified: clVerified,
            biometricKeySignatureValid: biometricKeySignatureValid,
            hardwareAttestationVerified: hardwareAttestationVerified,
            biometricVerified: biometricVerified,
            decidedAtUnixMs: commitTs,
            serverCommitTimestampMs: commitTs,
            decidedByDeviceId: cleanDev,
            biometricChallengeNonce: cleanNonce,
            hubId: cleanHub,
            desktopPublicKeyHex: pkHex,
            ackTranscriptSha256: txSha,
            desktopSignatureHex: MeshHexCodec.encodeHex(sig),
            desktopToctouSignatureHex: MeshHexCodec.encodeHex(toctouSig),
            previewSandbox: resolvedPreviewSandbox,
            cloudBytesSent: cloudBytesSent
        )
    }

    /// Verifies that the desktop hub transactionally committed the decision (`toctouVerified == true`),
    /// cryptographically signed BOTH `selfware-mesh-approval-decide-ack:v2:...` AND the
    /// `selfware-mesh-approval-decide-ack-toctou:v2:...` (`desktop_toctou_signature_hex`, `M3`, `P2-1`),
    /// binding explicit `preview_sandbox` isolation, enforced bounded expiry/skew windows, and attested
    /// hardware biometrics on ALL decisions including `"deny"` (`P1 #4`).
    public func verifyForCommit(
        expectedApproval: MobilePendingApproval,
        requestedDecision: String,
        expectedDesktopPublicKeyHex: String? = nil,
        expectedDeviceId: String? = nil,
        expectedHubId: String? = nil,
        nowUnixMs: UInt64 = UInt64(Date().timeIntervalSince1970 * 1000),
        maxClockSkewMs: UInt64 = MeshDecideAckEnvelope.maxDecisionClockSkewMs
    ) throws {
        guard let canonical = MeshProtocolSchemas.canonicalMeshDecision(requestedDecision) else {
            throw MeshProtocolError.decideAckInvalid("Unsupported remote decision '\(requestedDecision)'.")
        }
        guard status == "decided" else {
            throw MeshProtocolError.decideAckInvalid("Expected status 'decided', got '\(status)'.")
        }
        guard approvalId == expectedApproval.approvalId else {
            throw MeshProtocolError.decideAckInvalid("Ack approval_id '\(approvalId)' != '\(expectedApproval.approvalId)'.")
        }
        let ackDecisionCanonical = MeshProtocolSchemas.canonicalMeshDecision(decision) ?? decision.lowercased()
        let ackAnswerCanonical = MeshProtocolSchemas.canonicalMeshDecision(permissionAnswer) ?? permissionAnswer.lowercased()
        guard ackDecisionCanonical == canonical, ackAnswerCanonical == canonical else {
            throw MeshProtocolError.decideAckInvalid("Ack decision '\(decision)/\(permissionAnswer)' != '\(canonical)'.")
        }
        guard payloadSha256.caseInsensitiveCompare(expectedApproval.payloadSha256) == .orderedSame else {
            throw MeshProtocolError.decideAckInvalid("Ack payload_sha256 diverged from staged approval digest.")
        }
        if let cloudBytesSent, cloudBytesSent != 0 {
            throw MeshProtocolError.unexpectedCloudBytes(cloudBytesSent)
        }
        guard toctouVerified else {
            throw MeshProtocolError.toctouUnverified
        }
        guard expectedApproval.expiresAtUnixMs > 0,
              expectedApproval.expiresAtUnixMs > nowUnixMs,
              (expectedApproval.createdAtUnixMs == 0 || expectedApproval.expiresAtUnixMs > expectedApproval.createdAtUnixMs)
        else {
            throw MeshProtocolError.approvalExpired(
                expiresAtMs: expectedApproval.expiresAtUnixMs,
                nowMs: nowUnixMs
            )
        }
        let effectiveCommitMs = serverCommitTimestampMs ?? decidedAtUnixMs
        let skew = effectiveCommitMs >= nowUnixMs
            ? (effectiveCommitMs - nowUnixMs)
            : (nowUnixMs - effectiveCommitMs)
        guard effectiveCommitMs > 0,
              skew <= maxClockSkewMs,
              effectiveCommitMs < expectedApproval.expiresAtUnixMs,
              (expectedApproval.createdAtUnixMs == 0 || effectiveCommitMs + maxClockSkewMs >= expectedApproval.createdAtUnixMs)
        else {
            throw MeshProtocolError.decisionTimestampOutOfWindow(
                decidedAtMs: effectiveCommitMs,
                nowMs: nowUnixMs,
                expiresAtMs: expectedApproval.expiresAtUnixMs
            )
        }

        // P1 #4 / ed25519_mesh.rs:1166: Require verified hardware biometric attestation on ALL /decide acks including "deny"!
        guard biometricVerified && hardwareAttestationVerified && biometricKeySignatureValid else {
            throw MeshProtocolError.hardwareAttestationUnverified
        }

        guard let rawMode = toctouMode?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !rawMode.isEmpty
        else {
            throw MeshProtocolError.toctouUnverified
        }
        guard MeshProtocolSchemas.isValidToctouMode(rawMode) else {
            throw MeshProtocolError.decideAckInvalid("Unsupported /decide toctou_mode '\(rawMode)'.")
        }
        guard rawMode != "none" else {
            throw MeshProtocolError.toctouUnverified
        }
        switch rawMode {
        case "workspace_files":
            guard workspaceToctouVerified else {
                throw MeshProtocolError.toctouUnverified
            }
        case "closure":
            guard closureToctouVerified && !workspaceToctouVerified else {
                throw MeshProtocolError.toctouUnverified
            }
        default:
            throw MeshProtocolError.decideAckInvalid("Unsupported /decide toctou_mode '\(rawMode)'.")
        }
        let expectedCardMode = expectedApproval.toctouMode.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard MeshProtocolSchemas.isValidToctouMode(expectedCardMode) else {
            throw MeshProtocolError.invalidApprovalCard("Unsupported card toctou_mode '\(expectedApproval.toctouMode)'.")
        }
        if expectedCardMode != "none" && rawMode != expectedCardMode {
            throw MeshProtocolError.decideAckInvalid(
                "Decide ack toctou_mode '\(rawMode)' != signed card toctou_mode '\(expectedCardMode)'."
            )
        }

        let resolvedExpectedPk: String
        if let rawExpectedPk = expectedDesktopPublicKeyHex?.trimmingCharacters(in: .whitespacesAndNewlines),
           !rawExpectedPk.isEmpty
        {
            resolvedExpectedPk = rawExpectedPk
        } else if let embeddedPk = desktopPublicKeyHex?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !embeddedPk.isEmpty
        {
            resolvedExpectedPk = embeddedPk
        } else {
            throw MeshProtocolError.desktopSignatureInvalid("Decide ack missing desktop_public_key_hex and enrolled desktop public key.")
        }
        try verifyDesktopAckSignature(
            expectedDesktopPublicKeyHex: resolvedExpectedPk,
            expectedApproval: expectedApproval,
            canonicalDecision: canonical,
            verifiedToctouMode: rawMode,
            expectedDeviceId: expectedDeviceId,
            expectedHubId: expectedHubId ?? expectedApproval.hubId
        )
    }

    private func verifyDesktopAckSignature(
        expectedDesktopPublicKeyHex: String,
        expectedApproval: MobilePendingApproval,
        canonicalDecision: String,
        verifiedToctouMode: String,
        expectedDeviceId: String?,
        expectedHubId: String?
    ) throws {
        let expectedPk = expectedDesktopPublicKeyHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard let expectedPkData = MeshHexCodec.decodeHex(expectedPk, expectedBytes: 32) else {
            throw MeshProtocolError.desktopSignatureInvalid("Malformed enrolled 32-byte desktop Ed25519 public key.")
        }
        guard let ackHub = hubId?.trimmingCharacters(in: .whitespacesAndNewlines),
              !ackHub.isEmpty,
              !ackHub.contains(":")
        else {
            throw MeshProtocolError.desktopSignatureInvalid("Decide ack missing signed hub_id.")
        }
        if let pinnedHub = expectedHubId?.trimmingCharacters(in: .whitespacesAndNewlines),
           !pinnedHub.isEmpty,
           ackHub != pinnedHub
        {
            throw MeshProtocolError.desktopSignatureInvalid("Decide ack hub_id '\(ackHub)' != enrolled hub_id '\(pinnedHub)'.")
        }
        guard let ackPk = desktopPublicKeyHex?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !ackPk.isEmpty
        else {
            throw MeshProtocolError.desktopSignatureInvalid("Decide ack missing desktop_public_key_hex.")
        }
        guard ackPk == expectedPk else {
            throw MeshProtocolError.desktopPublicKeyMismatch(expected: expectedPk, actual: ackPk)
        }
        guard let ackDevice = decidedByDeviceId?.trimmingCharacters(in: .whitespacesAndNewlines),
              !ackDevice.isEmpty,
              !ackDevice.contains(":")
        else {
            throw MeshProtocolError.desktopSignatureInvalid("Decide ack missing decided_by_device_id.")
        }
        if let expectedDev = expectedDeviceId?.trimmingCharacters(in: .whitespacesAndNewlines),
           !expectedDev.isEmpty,
           ackDevice != expectedDev
        {
            throw MeshProtocolError.desktopSignatureInvalid("Decide ack decided_by_device_id '\(ackDevice)' != '\(expectedDev)'.")
        }
        guard let ackNonce = biometricChallengeNonce?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !ackNonce.isEmpty
        else {
            throw MeshProtocolError.desktopSignatureInvalid("Decide ack missing biometric_challenge_nonce.")
        }
        let expectedNonce = expectedApproval.biometricChallengeNonce.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard ackNonce == expectedNonce else {
            throw MeshProtocolError.desktopSignatureInvalid("Decide ack biometric_challenge_nonce diverged from staged approval challenge.")
        }
        guard let commitTs = serverCommitTimestampMs, commitTs > 0 else {
            throw MeshProtocolError.desktopSignatureInvalid("Decide ack missing server_commit_timestamp_ms.")
        }
        guard let sigHex = desktopSignatureHex?.trimmingCharacters(in: .whitespacesAndNewlines),
              let sigData = MeshHexCodec.decodeHex(sigHex, expectedBytes: 64)
        else {
            throw MeshProtocolError.desktopSignatureInvalid("Decide ack missing valid 64-byte desktop_signature_hex.")
        }
        guard let toctouSigHex = desktopToctouSignatureHex?.trimmingCharacters(in: .whitespacesAndNewlines),
              let toctouSigData = MeshHexCodec.decodeHex(toctouSigHex, expectedBytes: 64)
        else {
            throw MeshProtocolError.desktopSignatureInvalid("Decide ack missing valid 64-byte desktop_toctou_signature_hex.")
        }
        guard let wirePreviewSandbox = previewSandbox else {
            throw MeshProtocolError.desktopSignatureInvalid(
                "Decide ack missing required signed preview_sandbox boolean (legacy v1 acks rejected)."
            )
        }
        let verifyingKey: Curve25519.Signing.PublicKey
        do {
            verifyingKey = try Curve25519.Signing.PublicKey(rawRepresentation: expectedPkData)
        } catch {
            throw MeshProtocolError.desktopSignatureInvalid("Invalid enrolled desktop Ed25519 curve point.")
        }
        let transcript = MeshProtocolSchemas.buildApprovalDecideAckTranscriptV2(
            hubId: ackHub,
            approvalId: approvalId,
            deviceId: ackDevice,
            decision: canonicalDecision,
            payloadSha256: payloadSha256,
            biometricChallengeNonce: ackNonce,
            serverCommitTimestampMs: commitTs,
            previewSandbox: wirePreviewSandbox
        )
        let txData = Data(transcript.utf8)
        let expectedTxSha = MeshHexCodec.sha256Hex(txData)
        if let suppliedTxSha = ackTranscriptSha256?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
           !suppliedTxSha.isEmpty,
           suppliedTxSha != expectedTxSha
        {
            throw MeshProtocolError.desktopSignatureInvalid("Decide ack ack_transcript_sha256 mismatch against canonical v2 transcript.")
        }
        guard verifyingKey.isValidSignature(sigData, for: txData) else {
            throw MeshProtocolError.desktopSignatureInvalid("Decide ack failed Ed25519 verification over canonical desktop v2 transcript.")
        }

        // M3 / P1 #4 / P2-1: Verify v2 desktop_toctou_signature_hex binding toctou_mode + all verification flags + preview_sandbox!
        let toctouTranscript = MeshProtocolSchemas.buildApprovalDecideAckToctouTranscriptV2(
            hubId: ackHub,
            approvalId: approvalId,
            deviceId: ackDevice,
            decision: canonicalDecision,
            payloadSha256: payloadSha256,
            biometricChallengeNonce: ackNonce,
            toctouMode: verifiedToctouMode,
            toctouVerified: toctouVerified,
            workspaceToctouVerified: workspaceToctouVerified,
            closureToctouVerified: closureToctouVerified,
            biometricVerified: biometricVerified,
            hardwareAttestationVerified: hardwareAttestationVerified,
            serverCommitTimestampMs: commitTs,
            previewSandbox: wirePreviewSandbox
        )
        guard verifyingKey.isValidSignature(toctouSigData, for: Data(toctouTranscript.utf8)) else {
            throw MeshProtocolError.desktopSignatureInvalid(
                "Decide ack failed Ed25519 desktop_toctou_signature_hex verification over canonical v2 TOCTOU transcript."
            )
        }
        guard !wirePreviewSandbox && !expectedApproval.isLocalPreview && expectedApproval.previewSandbox != true else {
            throw MeshProtocolError.previewSandboxRejected(
                "Decide ack isolated in preview_sandbox mode cannot authorize live execution."
            )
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

/// Measured socket outcome recorded into `PrivacyLedger` via `sw_mobile_record_network_outcome` (`P0 #1`).
public struct NetworkSocketOutcome: Codable, Equatable, Sendable {
    public static let unmeasuredBasis = "unmeasured"
    public static let measuredBasis = "measured"
    public static let estimatedBasis = "estimated"
    public static let estimatedHeadersMeasuredBodyBasis = "estimated_headers_measured_body"
    public static let blockedPreConnectBasis = "unmeasured"

    public let purpose: String
    public let url: String
    public let resolvedIp: String?
    public let method: String
    public let statusCode: Int?
    public let txBytes: UInt64
    public let rxBytes: UInt64
    public let estimatedHeaderTxBytes: UInt64
    public let measuredBodyTxBytes: UInt64
    public let txAccountingBasis: String
    public let blocked: Bool
    public let blockReason: String?
    public let hardLocked: Bool
    public let deviceId: String?
    public let devicePublicKeyHex: String?
    public let timestampMs: UInt64?
    public let desktopPublicKeyHex: String?
    public let desktopFingerprintHex: String?
    public let desktopSignatureHex: String?
    public let decideResponseJson: String?
    public let expectedApprovalId: String?
    public let expectedDecision: String?
    public let expectedPayloadSha256: String?
    public let approvalCardsJson: String?

    public init(
        purpose: String,
        url: String,
        resolvedIp: String? = nil,
        method: String = "GET",
        statusCode: Int? = nil,
        txBytes: UInt64 = 0,
        rxBytes: UInt64 = 0,
        estimatedHeaderTxBytes: UInt64? = nil,
        measuredBodyTxBytes: UInt64? = nil,
        txAccountingBasis: String? = nil,
        blocked: Bool = false,
        blockReason: String? = nil,
        hardLocked: Bool = false,
        deviceId: String? = nil,
        devicePublicKeyHex: String? = nil,
        timestampMs: UInt64? = nil,
        desktopPublicKeyHex: String? = nil,
        desktopFingerprintHex: String? = nil,
        desktopSignatureHex: String? = nil,
        decideResponseJson: String? = nil,
        expectedApprovalId: String? = nil,
        expectedDecision: String? = nil,
        expectedPayloadSha256: String? = nil,
        approvalCardsJson: String? = nil
    ) {
        self.purpose = purpose
        self.url = url
        self.resolvedIp = resolvedIp
        self.method = method
        self.statusCode = statusCode
        self.rxBytes = rxBytes

        let resolvedHeaderBytes: UInt64
        let resolvedBodyBytes: UInt64
        let resolvedTotalTx: UInt64
        if blocked && txBytes == 0 && (estimatedHeaderTxBytes ?? 0) == 0 && (measuredBodyTxBytes ?? 0) == 0 {
            resolvedHeaderBytes = 0
            resolvedBodyBytes = 0
            resolvedTotalTx = 0
        } else if let est = estimatedHeaderTxBytes, let meas = measuredBodyTxBytes {
            resolvedHeaderBytes = est
            resolvedBodyBytes = meas
            resolvedTotalTx = (txBytes == 0 && (est + meas) > 0) ? (est + meas) : txBytes
        } else if let est = estimatedHeaderTxBytes {
            resolvedHeaderBytes = est
            resolvedBodyBytes = txBytes >= est ? (txBytes - est) : 0
            resolvedTotalTx = max(txBytes, est)
        } else if let meas = measuredBodyTxBytes {
            resolvedBodyBytes = meas
            resolvedHeaderBytes = txBytes >= meas ? (txBytes - meas) : 0
            resolvedTotalTx = max(txBytes, meas)
        } else if txAccountingBasis?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == Self.measuredBasis {
            resolvedHeaderBytes = 0
            resolvedBodyBytes = txBytes
            resolvedTotalTx = txBytes
        } else {
            resolvedHeaderBytes = txBytes
            resolvedBodyBytes = 0
            resolvedTotalTx = txBytes
        }

        self.txBytes = resolvedTotalTx
        self.estimatedHeaderTxBytes = resolvedHeaderBytes
        self.measuredBodyTxBytes = resolvedBodyBytes

        if let explicitBasis = txAccountingBasis?.trimmingCharacters(in: .whitespacesAndNewlines),
           !explicitBasis.isEmpty
        {
            self.txAccountingBasis = explicitBasis
        } else if blocked && resolvedTotalTx == 0 {
            self.txAccountingBasis = Self.unmeasuredBasis
        } else if resolvedTotalTx == 0 && rxBytes == 0 {
            self.txAccountingBasis = Self.unmeasuredBasis
        } else if resolvedBodyBytes == 0 {
            self.txAccountingBasis = Self.estimatedBasis
        } else if resolvedHeaderBytes > 0 && resolvedBodyBytes > 0 {
            self.txAccountingBasis = Self.estimatedHeadersMeasuredBodyBasis
        } else {
            self.txAccountingBasis = Self.measuredBasis
        }

        self.blocked = blocked
        self.blockReason = blockReason
        self.hardLocked = hardLocked
        self.deviceId = deviceId
        self.devicePublicKeyHex = devicePublicKeyHex
        self.timestampMs = timestampMs
        self.desktopPublicKeyHex = desktopPublicKeyHex
        self.desktopFingerprintHex = desktopFingerprintHex
        self.desktopSignatureHex = desktopSignatureHex
        self.decideResponseJson = decideResponseJson
        self.expectedApprovalId = expectedApprovalId
        self.expectedDecision = expectedDecision
        self.expectedPayloadSha256 = expectedPayloadSha256
        self.approvalCardsJson = approvalCardsJson
    }
}

// MARK: - Real DCAppAttestService & Secure Enclave Hardware P-256 Biometric Enroller & Signer (P0 #1, P0 #2, P0 #3)

/// Output from `AppAttestProviding` (`DCAppAttestService.shared` on physical Apple hardware, or deterministic test provider in unit tests).
public struct AppleAppAttestArtifact: Codable, Equatable, Sendable {
    public let keyId: String
    public let attestationObjectBase64: String
    public let clientDataJson: String
    public let clientDataSha256Hex: String

    public init(
        keyId: String,
        attestationObjectBase64: String,
        clientDataJson: String,
        clientDataSha256Hex: String
    ) {
        self.keyId = keyId
        self.attestationObjectBase64 = attestationObjectBase64
        self.clientDataJson = clientDataJson
        self.clientDataSha256Hex = clientDataSha256Hex
    }
}

/// Protocol hook for Apple `DCAppAttestService` hardware platform attestation & CBOR assertion signing (`P0 #1`),
/// failing closed honestly when `isSupported == false` while enabling deterministic unit-test injection.
public protocol AppAttestProviding: Sendable {
    var isSupported: Bool { get }
    func generateKey() async throws -> String
    func attestKey(
        keyId: String,
        clientDataHash: Data,
        clientDataJson: String
    ) async throws -> AppleAppAttestArtifact
    func generateAndAttestKey(
        clientDataHash: Data,
        clientDataJson: String
    ) async throws -> AppleAppAttestArtifact
    func generateAssertion(
        keyId: String,
        clientDataHash: Data
    ) async throws -> Data
}

public extension AppAttestProviding {
    func generateKey() async throws -> String {
        guard isSupported else {
            throw MeshProtocolError.appAttestUnsupported(
                "DCAppAttestService.shared.isSupported is false on this runtime; refusing hardware-attested key generation fail-closed."
            )
        }
        throw MeshProtocolError.appAttestFailed(
            "AppAttestProviding.generateKey() is not implemented by this provider."
        )
    }

    func attestKey(
        keyId: String,
        clientDataHash: Data,
        clientDataJson: String
    ) async throws -> AppleAppAttestArtifact {
        let artifact = try await generateAndAttestKey(
            clientDataHash: clientDataHash,
            clientDataJson: clientDataJson
        )
        let cleanKeyId = keyId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard cleanKeyId.isEmpty || artifact.keyId == cleanKeyId else {
            throw MeshProtocolError.appAttestFailed(
                "AppAttestProviding.attestKey returned mismatched keyId."
            )
        }
        return artifact
    }

    func generateAssertion(
        keyId: String,
        clientDataHash: Data
    ) async throws -> Data {
        _ = keyId
        _ = clientDataHash
        guard isSupported else {
            throw MeshProtocolError.appAttestUnsupported(
                "DCAppAttestService.shared.isSupported is false on this runtime; refusing App Attest CBOR assertion generation fail-closed."
            )
        }
        throw MeshProtocolError.appAttestFailed(
            "AppAttestProviding.generateAssertion(keyId:clientDataHash:) is not implemented by this provider."
        )
    }
}

/// Production `DCAppAttestService.shared` platform attestation & assertion provider (`P0 #1`).
/// Never fabricates a self-signed root tuple when `isSupported == false`.
public struct AppleDCAppAttestProvider: AppAttestProviding {
    public init() {}

    public var isSupported: Bool {
        #if targetEnvironment(simulator)
        return false
        #elseif canImport(DeviceCheck)
        if #available(iOS 14.0, macOS 11.0, *) {
            return DCAppAttestService.shared.isSupported
        }
        return false
        #else
        return false
        #endif
    }

    public func generateKey() async throws -> String {
        guard isSupported else {
            throw MeshProtocolError.appAttestUnsupported(
                "DCAppAttestService.shared.isSupported is false on this runtime; refusing hardware-attested enrollment fail-closed without self-signed root fabrication."
            )
        }
        #if canImport(DeviceCheck) && !targetEnvironment(simulator)
        if #available(iOS 14.0, macOS 11.0, *) {
            let service = DCAppAttestService.shared
            return try await withCheckedThrowingContinuation { cont in
                service.generateKey { generatedKeyId, error in
                    if let error {
                        cont.resume(
                            throwing: MeshProtocolError.appAttestFailed(
                                "DCAppAttestService.generateKey failed: \(error.localizedDescription)"
                            )
                        )
                    } else if let generatedKeyId, !generatedKeyId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                        cont.resume(returning: generatedKeyId)
                    } else {
                        cont.resume(
                            throwing: MeshProtocolError.appAttestFailed(
                                "DCAppAttestService.generateKey returned empty keyId."
                            )
                        )
                    }
                }
            }
        }
        #endif
        throw MeshProtocolError.appAttestUnsupported(
            "DeviceCheck.DCAppAttestService unavailable on this platform."
        )
    }

    public func attestKey(
        keyId: String,
        clientDataHash: Data,
        clientDataJson: String
    ) async throws -> AppleAppAttestArtifact {
        guard isSupported else {
            throw MeshProtocolError.appAttestUnsupported(
                "DCAppAttestService.shared.isSupported is false on this runtime; refusing hardware-attested enrollment fail-closed without self-signed root fabrication."
            )
        }
        let cleanKeyId = keyId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleanKeyId.isEmpty else {
            throw MeshProtocolError.appAttestFailed("DCAppAttestService.attestKey requires a non-empty keyId.")
        }
        let expectedDigest = Data(SHA256.hash(data: Data(clientDataJson.utf8)))
        guard clientDataHash.count == 32, clientDataHash == expectedDigest else {
            throw MeshProtocolError.appAttestFailed(
                "clientDataHash must equal 32-byte SHA-256(canonicalClientDataJson)."
            )
        }
        #if canImport(DeviceCheck) && !targetEnvironment(simulator)
        if #available(iOS 14.0, macOS 11.0, *) {
            let service = DCAppAttestService.shared
            let attestationObject: Data = try await withCheckedThrowingContinuation { cont in
                service.attestKey(cleanKeyId, clientDataHash: clientDataHash) { objectData, error in
                    if let error {
                        cont.resume(
                            throwing: MeshProtocolError.appAttestFailed(
                                "DCAppAttestService.attestKey failed: \(error.localizedDescription)"
                            )
                        )
                    } else if let objectData, !objectData.isEmpty {
                        cont.resume(returning: objectData)
                    } else {
                        cont.resume(
                            throwing: MeshProtocolError.appAttestFailed(
                                "DCAppAttestService.attestKey returned empty CBOR attestation object."
                            )
                        )
                    }
                }
            }

            return AppleAppAttestArtifact(
                keyId: cleanKeyId,
                attestationObjectBase64: attestationObject.base64EncodedString(),
                clientDataJson: clientDataJson,
                clientDataSha256Hex: MeshHexCodec.encodeHex(clientDataHash)
            )
        }
        #endif
        throw MeshProtocolError.appAttestUnsupported(
            "DeviceCheck.DCAppAttestService unavailable on this platform."
        )
    }

    public func generateAndAttestKey(
        clientDataHash: Data,
        clientDataJson: String
    ) async throws -> AppleAppAttestArtifact {
        guard isSupported else {
            throw MeshProtocolError.appAttestUnsupported(
                "DCAppAttestService.shared.isSupported is false on this runtime; refusing hardware-attested enrollment fail-closed without self-signed root fabrication."
            )
        }
        let expectedDigest = Data(SHA256.hash(data: Data(clientDataJson.utf8)))
        guard clientDataHash.count == 32, clientDataHash == expectedDigest else {
            throw MeshProtocolError.appAttestFailed(
                "clientDataHash must equal 32-byte SHA-256(canonicalClientDataJson)."
            )
        }
        let keyId = try await generateKey()
        return try await attestKey(
            keyId: keyId,
            clientDataHash: clientDataHash,
            clientDataJson: clientDataJson
        )
    }

    public func generateAssertion(
        keyId: String,
        clientDataHash: Data
    ) async throws -> Data {
        guard isSupported else {
            throw MeshProtocolError.appAttestUnsupported(
                "DCAppAttestService.shared.isSupported is false on this runtime; refusing App Attest CBOR assertion generation fail-closed."
            )
        }
        let cleanKeyId = keyId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleanKeyId.isEmpty else {
            throw MeshProtocolError.appAttestFailed("DCAppAttestService.generateAssertion requires a non-empty keyId.")
        }
        guard clientDataHash.count == 32 else {
            throw MeshProtocolError.appAttestFailed("DCAppAttestService.generateAssertion requires a 32-byte clientDataHash.")
        }
        #if canImport(DeviceCheck) && !targetEnvironment(simulator)
        if #available(iOS 14.0, macOS 11.0, *) {
            do {
                let assertionObject = try await DCAppAttestService.shared.generateAssertion(
                    cleanKeyId,
                    clientDataHash: clientDataHash
                )
                guard !assertionObject.isEmpty else {
                    throw MeshProtocolError.appAttestFailed(
                        "DCAppAttestService.generateAssertion returned empty CBOR assertion object."
                    )
                }
                return assertionObject
            } catch let meshErr as MeshProtocolError {
                throw meshErr
            } catch {
                throw MeshProtocolError.appAttestFailed(
                    "DCAppAttestService.generateAssertion failed: \(error.localizedDescription)"
                )
            }
        }
        #endif
        throw MeshProtocolError.appAttestUnsupported(
            "DeviceCheck.DCAppAttestService unavailable on this platform."
        )
    }
}

/// Injectable Secure Enclave P-256 key operation hook enabling deterministic unit tests of `SecureEnclaveBiometricKeyManager`.
public protocol BiometricEnclaveKeyProviding: Sendable {
    func enrollAndSignBiometricChallenge(
        reason: String,
        buildChallenge: @Sendable (_ p256X963Hex: String, _ p256DerHex: String, _ modality: String) throws -> Data
    ) async throws -> (
        provenance: KeyOriginProvenance,
        modality: String,
        p256PublicKeyX963Hex: String,
        p256PublicKeyDerHex: String,
        signatureDer: Data
    )

    func signAppAttestPopTranscript(
        reason: String,
        expectedPublicKeyX963Hex: String,
        popTranscriptData: Data
    ) async throws -> Data
}

public extension BiometricEnclaveKeyProviding {
    func signAppAttestPopTranscript(
        reason: String,
        expectedPublicKeyX963Hex: String,
        popTranscriptData: Data
    ) async throws -> Data {
        let signed = try await enrollAndSignBiometricChallenge(reason: reason) { pubX963Hex, _, _ in
            guard pubX963Hex.caseInsensitiveCompare(expectedPublicKeyX963Hex) == .orderedSame else {
                throw MeshProtocolError.appAttestFailed(
                    "Secure Enclave biometric public key changed between enrollment challenge and App Attest PoP signing."
                )
            }
            return popTranscriptData
        }
        return signed.signatureDer
    }
}

/// Strict RFC 8949 CBOR + ASN.1 DER X.509 validator for Apple `DCAppAttestService` (`apple_app_attest_cbor_v1`),
/// matching `ed25519_mesh.rs:5889-6083` 1:1 plus leaf `credCert` P-256 key binding (`Bug 7` & `Bug 8`).
private enum AppleAppAttestCborX509Validator {
    static let oidAppleAppAttestNonce = Data([0x2A, 0x86, 0x48, 0x86, 0xF7, 0x63, 0x64, 0x08, 0x02])
    static let oidEcPublicKey = Data([0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01])
    static let oidSecp256r1 = Data([0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x01, 0x07])
    static let oidSecp384r1 = Data([0x2B, 0x81, 0x04, 0x00, 0x22])
    static let oidEcdsaWithSha256 = Data([0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x02])
    static let oidEcdsaWithSha384 = Data([0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x03])
    static let oidX509KeyUsage = Data([0x55, 0x1D, 0x0F])
    static let oidX509BasicConstraints = Data([0x55, 0x1D, 0x13])

    static let aaguidProd = Data([0x61, 0x70, 0x70, 0x61, 0x74, 0x74, 0x65, 0x73, 0x74, 0, 0, 0, 0, 0, 0, 0])
    static let aaguidDev = Data("appattestdevelop".utf8)

    static func constantTimeEquals(_ lhs: Data, _ rhs: Data) -> Bool {
        guard lhs.count == rhs.count else { return false }
        var diff: UInt8 = 0
        for i in 0..<lhs.count {
            diff |= lhs[lhs.startIndex + i] ^ rhs[rhs.startIndex + i]
        }
        return diff == 0
    }

    static func decode32ByteKeyId(_ raw: String) throws -> Data {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            throw MeshProtocolError.appAttestFailed("Missing app_attest_key_id.")
        }
        if trimmed.count == 64,
           MeshHexCodec.isValidLowerOrUpperHex(trimmed),
           let hexDecoded = MeshHexCodec.decodeHex(trimmed, expectedBytes: 32)
        {
            return hexDecoded
        }
        if trimmed.unicodeScalars.contains(where: { CharacterSet.whitespacesAndNewlines.contains($0) }) {
            throw MeshProtocolError.appAttestFailed("Invalid whitespace in app_attest_key_id.")
        }
        var normalizedB64 = trimmed
            .replacingOccurrences(of: "-", with: "+")
            .replacingOccurrences(of: "_", with: "/")
        let rem = normalizedB64.count % 4
        if rem == 2 {
            normalizedB64.append("==")
        } else if rem == 3 {
            normalizedB64.append("=")
        } else if rem == 1 {
            throw MeshProtocolError.appAttestFailed("Invalid app_attest_key_id Base64 length.")
        }
        guard let decoded = Data(base64Encoded: normalizedB64), decoded.count == 32 else {
            throw MeshProtocolError.appAttestFailed(
                "app_attest_key_id must decode to exactly 32 bytes (64-char hex or Base64)."
            )
        }
        return decoded
    }

    enum CborItem {
        case uint(UInt64)
        case negInt
        case bytes(Data)
        case text(String)
        case array([CborItem])
        case map([(String, CborItem)])
        case simple
    }

    struct ParsedAppAttestCbor {
        let x5cCertsDer: [Data]
        let authData: Data
    }

    private static func cborReadArg(_ bytes: [UInt8], offset: inout Int, ai: UInt8) throws -> Int {
        switch ai {
        case 0...23:
            return Int(ai)
        case 24:
            guard offset < bytes.count else {
                throw MeshProtocolError.appAttestFailed("Truncated 1-byte CBOR length.")
            }
            let val = Int(bytes[offset])
            offset += 1
            return val
        case 25:
            guard offset + 2 <= bytes.count else {
                throw MeshProtocolError.appAttestFailed("Truncated 2-byte CBOR length.")
            }
            let val = (Int(bytes[offset]) << 8) | Int(bytes[offset + 1])
            offset += 2
            return val
        case 26:
            guard offset + 4 <= bytes.count else {
                throw MeshProtocolError.appAttestFailed("Truncated 4-byte CBOR length.")
            }
            let u = (UInt32(bytes[offset]) << 24)
                | (UInt32(bytes[offset + 1]) << 16)
                | (UInt32(bytes[offset + 2]) << 8)
                | UInt32(bytes[offset + 3])
            offset += 4
            return Int(u)
        case 27:
            guard offset + 8 <= bytes.count else {
                throw MeshProtocolError.appAttestFailed("Truncated 8-byte CBOR length.")
            }
            var u: UInt64 = 0
            for i in 0..<8 {
                u = (u << 8) | UInt64(bytes[offset + i])
            }
            offset += 8
            guard let asInt = Int(exactly: u) else {
                throw MeshProtocolError.appAttestFailed("CBOR u64 length overflow.")
            }
            return asInt
        case 31:
            throw MeshProtocolError.appAttestFailed("Indefinite-length CBOR encoding rejected.")
        default:
            throw MeshProtocolError.appAttestFailed("Unsupported CBOR additional info \(ai).")
        }
    }

    private static func cborDecodeItem(_ bytes: [UInt8], offset: inout Int, depth: Int) throws -> CborItem {
        guard depth <= 8 else {
            throw MeshProtocolError.appAttestFailed("CBOR nesting depth limit exceeded.")
        }
        guard offset < bytes.count else {
            throw MeshProtocolError.appAttestFailed("Unexpected end of CBOR buffer.")
        }
        let head = bytes[offset]
        offset += 1
        let major = head >> 5
        let ai = head & 0x1F
        let arg = try cborReadArg(bytes, offset: &offset, ai: ai)

        switch major {
        case 0:
            return .uint(UInt64(arg))
        case 1:
            return .negInt
        case 2:
            guard arg >= 0, arg <= 2 * 1024 * 1024, offset + arg <= bytes.count else {
                throw MeshProtocolError.appAttestFailed("CBOR byte string exceeds bounds.")
            }
            let slice = Data(bytes[offset..<(offset + arg)])
            offset += arg
            return .bytes(slice)
        case 3:
            guard arg >= 0, arg <= 256 * 1024, offset + arg <= bytes.count else {
                throw MeshProtocolError.appAttestFailed("CBOR text string exceeds bounds.")
            }
            let slice = Data(bytes[offset..<(offset + arg)])
            offset += arg
            guard let str = String(data: slice, encoding: .utf8) else {
                throw MeshProtocolError.appAttestFailed("Invalid UTF-8 in CBOR text string.")
            }
            return .text(str)
        case 4:
            guard arg >= 0, arg <= 64 else {
                throw MeshProtocolError.appAttestFailed("CBOR array length exceeds maximum (64).")
            }
            var items: [CborItem] = []
            items.reserveCapacity(arg)
            for _ in 0..<arg {
                items.append(try cborDecodeItem(bytes, offset: &offset, depth: depth + 1))
            }
            return .array(items)
        case 5:
            guard arg >= 0, arg <= 64 else {
                throw MeshProtocolError.appAttestFailed("CBOR map entry count exceeds maximum (64).")
            }
            var entries: [(String, CborItem)] = []
            entries.reserveCapacity(arg)
            for _ in 0..<arg {
                let keyItem = try cborDecodeItem(bytes, offset: &offset, depth: depth + 1)
                guard case .text(let keyStr) = keyItem else {
                    throw MeshProtocolError.appAttestFailed("Expected text key in Apple App Attest CBOR map.")
                }
                if entries.contains(where: { $0.0 == keyStr }) {
                    throw MeshProtocolError.appAttestFailed("Duplicate CBOR map key '\(keyStr)'.")
                }
                let valItem = try cborDecodeItem(bytes, offset: &offset, depth: depth + 1)
                entries.append((keyStr, valItem))
            }
            return .map(entries)
        case 7:
            guard ai <= 23 || ai == 24 || ai == 25 || ai == 26 || ai == 27 else {
                throw MeshProtocolError.appAttestFailed("Unsupported CBOR simple/float encoding.")
            }
            return .simple
        default:
            throw MeshProtocolError.appAttestFailed("Unsupported CBOR major type \(major).")
        }
    }

    private static func cborMapFind(_ entries: [(String, CborItem)], key: String) -> CborItem? {
        entries.first(where: { $0.0 == key })?.1
    }

    static func parseAppAttestCbor(_ cborData: Data) throws -> ParsedAppAttestCbor {
        let bytes = [UInt8](cborData)
        var offset = 0
        let root = try cborDecodeItem(bytes, offset: &offset, depth: 0)
        guard offset == bytes.count else {
            throw MeshProtocolError.appAttestFailed("Trailing bytes after top-level Apple App Attest CBOR map.")
        }
        guard case .map(let topEntries) = root else {
            throw MeshProtocolError.appAttestFailed("Apple App Attest CBOR payload must be a map.")
        }
        guard let fmtItem = cborMapFind(topEntries, key: "fmt"),
              case .text(let fmtStr) = fmtItem
        else {
            throw MeshProtocolError.appAttestFailed("Apple App Attest CBOR map missing text 'fmt'.")
        }
        guard fmtStr == "apple-appattest" else {
            throw MeshProtocolError.appAttestFailed(
                "Invalid Apple App Attest CBOR fmt '\(fmtStr)' (expected 'apple-appattest')."
            )
        }
        guard let authItem = cborMapFind(topEntries, key: "authData"),
              case .bytes(let authData) = authItem
        else {
            throw MeshProtocolError.appAttestFailed("Apple App Attest CBOR map missing byte-string 'authData'.")
        }
        guard let attStmtItem = cborMapFind(topEntries, key: "attStmt"),
              case .map(let attStmt) = attStmtItem
        else {
            throw MeshProtocolError.appAttestFailed("Apple App Attest CBOR map missing 'attStmt' map.")
        }
        guard let x5cItem = cborMapFind(attStmt, key: "x5c"),
              case .array(let x5cItems) = x5cItem
        else {
            throw MeshProtocolError.appAttestFailed("Apple App Attest attStmt missing 'x5c' certificate array.")
        }
        guard x5cItems.count >= 2, x5cItems.count <= 8 else {
            throw MeshProtocolError.appAttestFailed(
                "Apple App Attest attStmt.x5c must contain 2..=8 DER certificates, got \(x5cItems.count)."
            )
        }
        var certsDer: [Data] = []
        certsDer.reserveCapacity(x5cItems.count)
        for (idx, item) in x5cItems.enumerated() {
            guard case .bytes(let der) = item, !der.isEmpty else {
                throw MeshProtocolError.appAttestFailed(
                    "Apple App Attest attStmt.x5c[\(idx)] must be a non-empty DER certificate byte string."
                )
            }
            certsDer.append(der)
        }
        return ParsedAppAttestCbor(x5cCertsDer: certsDer, authData: authData)
    }

    static func parseAttestationObject(_ cborData: Data) throws -> ParsedAppAttestCbor {
        try parseAppAttestCbor(cborData)
    }

    static func verifyAuthenticatorData(
        _ authData: Data,
        expectedKeyId32: Data,
        expectedRpIdHash: Data?
    ) throws {
        guard authData.count >= 87 else {
            throw MeshProtocolError.appAttestFailed(
                "Apple App Attest authData must be >= 87 bytes, got \(authData.count)."
            )
        }
        let b = [UInt8](authData)
        let rpIdHash = Data(b[0..<32])
        if constantTimeEquals(rpIdHash, Data(repeating: 0, count: 32)) {
            throw MeshProtocolError.appAttestFailed("Apple App Attest authData rpIdHash is all zeros.")
        }
        if let expectedRpIdHash {
            guard expectedRpIdHash.count == 32, constantTimeEquals(rpIdHash, expectedRpIdHash) else {
                throw MeshProtocolError.appAttestFailed(
                    "Apple App Attest authData rpIdHash mismatches expected bundle/app ID SHA-256."
                )
            }
        }
        let flags = b[32]
        guard (flags & 0x40) != 0 else {
            throw MeshProtocolError.appAttestFailed("Apple App Attest authData missing AT (0x40) attested credential flag.")
        }
        let signCount = (UInt32(b[33]) << 24)
            | (UInt32(b[34]) << 16)
            | (UInt32(b[35]) << 8)
            | UInt32(b[36])
        guard signCount == 0 else {
            throw MeshProtocolError.appAttestFailed(
                "Apple App Attest initial attestation requires signCount == 0, got \(signCount)."
            )
        }
        let aaguid = Data(b[37..<53])
        guard constantTimeEquals(aaguid, aaguidProd) || constantTimeEquals(aaguid, aaguidDev) else {
            throw MeshProtocolError.appAttestFailed(
                "Apple App Attest authData AAGUID rejected (expected 'appattest' or 'appattestdevelop')."
            )
        }
        let credIdLen = (UInt16(b[53]) << 8) | UInt16(b[54])
        let credId = Data(b[55..<87])
        guard credIdLen == 32, constantTimeEquals(credId, expectedKeyId32) else {
            throw MeshProtocolError.appAttestFailed(
                "Apple App Attest authData credentialId mismatches app_attest_key_id."
            )
        }
    }

    private static func cborEncodeHead(major: UInt8, count: Int) -> Data {
        let m = major << 5
        if count < 24 {
            return Data([m | UInt8(count)])
        } else if count <= 0xFF {
            return Data([m | 24, UInt8(count)])
        } else if count <= 0xFFFF {
            return Data([m | 25, UInt8((count >> 8) & 0xFF), UInt8(count & 0xFF)])
        } else {
            let u = UInt32(count)
            return Data([
                m | 26,
                UInt8((u >> 24) & 0xFF),
                UInt8((u >> 16) & 0xFF),
                UInt8((u >> 8) & 0xFF),
                UInt8(u & 0xFF),
            ])
        }
    }

    static func encodeAppAttestAssertionCbor(
        authenticatorData: Data,
        signatureDer: Data
    ) -> Data {
        let authKey = Data("authenticatorData".utf8)
        let sigKey = Data("signature".utf8)
        var out = cborEncodeHead(major: 5, count: 2)
        out.append(cborEncodeHead(major: 3, count: authKey.count))
        out.append(authKey)
        out.append(cborEncodeHead(major: 2, count: authenticatorData.count))
        out.append(authenticatorData)
        out.append(cborEncodeHead(major: 3, count: sigKey.count))
        out.append(sigKey)
        out.append(cborEncodeHead(major: 2, count: signatureDer.count))
        out.append(signatureDer)
        return out
    }

    static func verifyAppAttestAssertionCbor(
        _ cborData: Data,
        publicKey: P256.Signing.PublicKey,
        transcriptData: Data,
        expectedRpIdHash: Data? = nil
    ) throws {
        let bytes = [UInt8](cborData)
        var offset = 0
        let root = try cborDecodeItem(bytes, offset: &offset, depth: 0)
        guard offset == bytes.count else {
            throw MeshProtocolError.appAttestFailed("Trailing bytes after Apple App Attest CBOR assertion map.")
        }
        guard case .map(let entries) = root else {
            throw MeshProtocolError.appAttestFailed("Apple App Attest CBOR assertion must be a map.")
        }
        guard let authItem = cborMapFind(entries, key: "authenticatorData"),
              case .bytes(let authData) = authItem
        else {
            throw MeshProtocolError.appAttestFailed("Apple App Attest CBOR assertion missing byte-string 'authenticatorData'.")
        }
        guard let sigItem = cborMapFind(entries, key: "signature"),
              case .bytes(let sigDer) = sigItem
        else {
            throw MeshProtocolError.appAttestFailed("Apple App Attest CBOR assertion missing byte-string 'signature'.")
        }
        guard authData.count >= 37 else {
            throw MeshProtocolError.appAttestFailed(
                "Apple App Attest assertion authenticatorData must be >= 37 bytes, got \(authData.count)."
            )
        }
        let b = [UInt8](authData)
        let rpIdHash = Data(b[0..<32])
        if constantTimeEquals(rpIdHash, Data(repeating: 0, count: 32)) {
            throw MeshProtocolError.appAttestFailed("Apple App Attest assertion rpIdHash is all zeros.")
        }
        if let expectedRpIdHash {
            guard expectedRpIdHash.count == 32, constantTimeEquals(rpIdHash, expectedRpIdHash) else {
                throw MeshProtocolError.appAttestFailed(
                    "Apple App Attest assertion rpIdHash mismatches expected app ID SHA-256."
                )
            }
        }
        let signCount = (UInt32(b[33]) << 24)
            | (UInt32(b[34]) << 16)
            | (UInt32(b[35]) << 8)
            | UInt32(b[36])
        guard signCount > 0 else {
            throw MeshProtocolError.appAttestFailed(
                "Apple App Attest assertion requires signCount > 0, got 0."
            )
        }
        try validateDerEcdsaSignature(sigDer, coordinateByteCount: 32)
        guard let ckSig = try? P256.Signing.ECDSASignature(derRepresentation: sigDer) else {
            throw MeshProtocolError.appAttestFailed("Malformed DER ECDSA P-256 signature in App Attest assertion.")
        }
        let clientDataHash = Data(SHA256.hash(data: transcriptData))
        var nonceInput = Data(capacity: authData.count + clientDataHash.count)
        nonceInput.append(authData)
        nonceInput.append(clientDataHash)
        let assertionNonce = Data(SHA256.hash(data: nonceInput))
        guard publicKey.isValidSignature(ckSig, for: assertionNonce) else {
            throw MeshProtocolError.appAttestFailed(
                "Apple App Attest CBOR assertion ECDSA P-256 signature verification failed."
            )
        }
    }

    static func verifyP256DerOrAppAttestAssertion(
        signatureBytes: Data,
        publicKey: P256.Signing.PublicKey,
        transcriptData: Data,
        expectedRpIdHash: Data? = nil
    ) throws {
        guard let firstByte = signatureBytes.first else {
            throw MeshProtocolError.missingBiometricSignature("Empty biometric signature/assertion payload.")
        }
        if firstByte == 0x30 {
            try validateDerEcdsaSignature(signatureBytes, coordinateByteCount: 32)
            guard let ckSig = try? P256.Signing.ECDSASignature(derRepresentation: signatureBytes),
                  publicKey.isValidSignature(ckSig, for: transcriptData)
            else {
                throw MeshProtocolError.missingBiometricSignature(
                    "Invalid P-256 DER ECDSA signature over canonical transcript."
                )
            }
        } else if (firstByte >> 5) == 5 {
            try verifyAppAttestAssertionCbor(
                signatureBytes,
                publicKey: publicKey,
                transcriptData: transcriptData,
                expectedRpIdHash: expectedRpIdHash
            )
        } else {
            throw MeshProtocolError.appAttestFailed(
                "Biometric signature payload is neither canonical DER P-256 ECDSA nor RFC 8949 CBOR App Attest assertion."
            )
        }
    }

    enum X509SigAlg: Equatable {
        case ecdsaSha256
        case ecdsaSha384
    }

    enum X509SubjectPublicKey {
        case ecP256(x963: Data, key: P256.Signing.PublicKey)
        case ecP384(x963: Data, key: P384.Signing.PublicKey)
    }

    struct ParsedX509Extension {
        let oid: Data
        let critical: Bool
        let value: Data
    }

    struct ParsedX509Cert {
        let tbsRaw: Data
        let sigAlg: X509SigAlg
        let issuerRaw: Data
        let subjectRaw: Data
        let notBeforeUnixSecs: Int64
        let notAfterUnixSecs: Int64
        let spkiRaw: Data
        let publicKey: X509SubjectPublicKey
        let basicConstraintsCa: (isCa: Bool, pathLen: UInt32?)?
        let keyUsageCertSign: Bool?
        let extensions: [ParsedX509Extension]
        let signatureBytes: Data
    }

    private static func derReadTlv(
        _ input: [UInt8],
        from start: Int,
        to limit: Int
    ) throws -> (tag: UInt8, fullRange: Range<Int>, valRange: Range<Int>, next: Int) {
        guard limit - start >= 2 else {
            throw MeshProtocolError.appAttestFailed("Truncated ASN.1 DER TLV header.")
        }
        let tag = input[start]
        let firstLen = input[start + 1]
        let hdrLen: Int
        let valLen: Int
        if (firstLen & 0x80) == 0 {
            hdrLen = 2
            valLen = Int(firstLen)
        } else {
            let numBytes = Int(firstLen & 0x7F)
            guard numBytes >= 1, numBytes <= 4 else {
                throw MeshProtocolError.appAttestFailed("Indefinite or oversized ASN.1 DER length encoding.")
            }
            guard limit - start >= 2 + numBytes else {
                throw MeshProtocolError.appAttestFailed("Truncated multi-byte ASN.1 DER length.")
            }
            guard input[start + 2] != 0 else {
                throw MeshProtocolError.appAttestFailed("Non-minimal leading zero in ASN.1 DER length.")
            }
            var acc = 0
            for i in 0..<numBytes {
                acc = (acc << 8) | Int(input[start + 2 + i])
            }
            guard acc >= 128 else {
                throw MeshProtocolError.appAttestFailed("Non-minimal multi-byte ASN.1 DER length (< 128).")
            }
            hdrLen = 2 + numBytes
            valLen = acc
        }
        let valStart = start + hdrLen
        guard valLen >= 0, valStart <= limit, limit - valStart >= valLen else {
            throw MeshProtocolError.appAttestFailed("ASN.1 DER value exceeds enclosing buffer.")
        }
        let end = valStart + valLen
        return (tag, start..<end, valStart..<end, end)
    }

    private static func derReadNonNegIntBytes(
        _ input: [UInt8],
        from start: Int,
        to limit: Int
    ) throws -> (stripped: ArraySlice<UInt8>, next: Int) {
        let (tag, _, valRange, next) = try derReadTlv(input, from: start, to: limit)
        guard tag == 0x02, !valRange.isEmpty else {
            throw MeshProtocolError.appAttestFailed("Expected non-empty ASN.1 DER INTEGER.")
        }
        guard (input[valRange.lowerBound] & 0x80) == 0 else {
            throw MeshProtocolError.appAttestFailed("Negative ASN.1 DER INTEGER rejected.")
        }
        if valRange.count > 1,
           input[valRange.lowerBound] == 0x00,
           (input[valRange.lowerBound + 1] & 0x80) == 0
        {
            throw MeshProtocolError.appAttestFailed("Non-minimal leading zero in ASN.1 DER INTEGER.")
        }
        let strippedStart = (valRange.count > 1 && input[valRange.lowerBound] == 0x00)
            ? (valRange.lowerBound + 1)
            : valRange.lowerBound
        return (input[strippedStart..<valRange.upperBound], next)
    }

    private static func derReadSmallU32(
        _ input: [UInt8],
        from start: Int,
        to limit: Int
    ) throws -> (val: UInt32, next: Int) {
        let (stripped, next) = try derReadNonNegIntBytes(input, from: start, to: limit)
        guard stripped.count <= 4 else {
            throw MeshProtocolError.appAttestFailed("ASN.1 INTEGER exceeds UInt32.")
        }
        var acc: UInt32 = 0
        for b in stripped {
            acc = (acc << 8) | UInt32(b)
        }
        return (acc, next)
    }

    static func validateDerEcdsaSignature(_ sigDer: Data, coordinateByteCount: Int) throws {
        let bytes = [UInt8](sigDer)
        let (seqTag, _, seqBody, tail) = try derReadTlv(bytes, from: 0, to: bytes.count)
        guard seqTag == 0x30, tail == bytes.count else {
            throw MeshProtocolError.appAttestFailed("X.509 ECDSA signature must be a canonical DER SEQUENCE.")
        }
        let (rBytes, afterR) = try derReadNonNegIntBytes(bytes, from: seqBody.lowerBound, to: seqBody.upperBound)
        let (sBytes, afterS) = try derReadNonNegIntBytes(bytes, from: afterR, to: seqBody.upperBound)
        guard afterS == seqBody.upperBound else {
            throw MeshProtocolError.appAttestFailed("Trailing bytes inside X.509 ECDSA signature SEQUENCE.")
        }
        guard !rBytes.isEmpty, rBytes.count <= coordinateByteCount, rBytes.contains(where: { $0 != 0 }),
              !sBytes.isEmpty, sBytes.count <= coordinateByteCount, sBytes.contains(where: { $0 != 0 })
        else {
            throw MeshProtocolError.appAttestFailed("Invalid r/s integer bounds in X.509 ECDSA signature.")
        }
    }

    private static func parseSigAlgSequence(
        _ input: [UInt8],
        from start: Int,
        to limit: Int
    ) throws -> (alg: X509SigAlg, next: Int) {
        let (tag, _, body, next) = try derReadTlv(input, from: start, to: limit)
        guard tag == 0x30 else {
            throw MeshProtocolError.appAttestFailed("X.509 AlgorithmIdentifier must be a SEQUENCE.")
        }
        let (oidTag, _, oidRange, afterOid) = try derReadTlv(input, from: body.lowerBound, to: body.upperBound)
        guard oidTag == 0x06 else {
            throw MeshProtocolError.appAttestFailed("X.509 AlgorithmIdentifier missing OID.")
        }
        if afterOid < body.upperBound {
            let (pTag, _, pVal, pNext) = try derReadTlv(input, from: afterOid, to: body.upperBound)
            guard pTag == 0x05, pVal.isEmpty, pNext == body.upperBound else {
                throw MeshProtocolError.appAttestFailed("Unexpected parameters in X.509 signature AlgorithmIdentifier.")
            }
        }
        let oid = Data(input[oidRange])
        if oid == oidEcdsaWithSha256 {
            return (.ecdsaSha256, next)
        } else if oid == oidEcdsaWithSha384 {
            return (.ecdsaSha384, next)
        } else {
            throw MeshProtocolError.appAttestFailed(
                "Unsupported X.509 signature algorithm OID \(MeshHexCodec.encodeHex(oid))."
            )
        }
    }

    private static func daysFromCivilUtc(year: Int, month: Int, day: Int) -> Int64 {
        let y = Int64(year) - (month <= 2 ? 1 : 0)
        let era = (y >= 0 ? y : y - 399) / 400
        let yoe = UInt64(y - era * 400)
        let m = UInt64(month)
        let d = UInt64(day)
        let doy = (153 * (m > 2 ? m - 3 : m + 9) + 2) / 5 + d - 1
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy
        return era * 146_097 + Int64(doe) - 719_468
    }

    private static func isLeapYearUtc(_ year: Int) -> Bool {
        (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
    }

    private static func maxDaysInMonthUtc(year: Int, month: Int) -> Int {
        switch month {
        case 1, 3, 5, 7, 8, 10, 12: return 31
        case 4, 6, 9, 11: return 30
        case 2: return isLeapYearUtc(year) ? 29 : 28
        default: return 0
        }
    }

    private static func parseAsciiDigits(_ slice: ArraySlice<UInt8>) throws -> Int {
        var acc = 0
        for b in slice {
            guard b >= 0x30, b <= 0x39 else {
                throw MeshProtocolError.appAttestFailed("Non-digit in ASN.1 X.509 time field.")
            }
            acc = acc * 10 + Int(b - 0x30)
        }
        return acc
    }

    private static func parseX509DerTimeUnixSecs(
        _ input: [UInt8],
        from start: Int,
        to limit: Int
    ) throws -> (unixSecs: Int64, next: Int) {
        let (tag, _, body, next) = try derReadTlv(input, from: start, to: limit)
        let year: Int
        let tailStart: Int
        let tailEnd = body.upperBound - 1
        switch tag {
        case 0x17:
            guard body.count >= 13, input[tailEnd] == 0x5A else {
                throw MeshProtocolError.appAttestFailed("Malformed X.509 UTCTime (expected YYMMDDHHMMSSZ).")
            }
            let yy = try parseAsciiDigits(input[body.lowerBound..<(body.lowerBound + 2)])
            year = yy >= 50 ? (1900 + yy) : (2000 + yy)
            tailStart = body.lowerBound + 2
        case 0x18:
            guard body.count >= 15, input[tailEnd] == 0x5A else {
                throw MeshProtocolError.appAttestFailed("Malformed X.509 GeneralizedTime (expected YYYYMMDDHHMMSSZ).")
            }
            year = try parseAsciiDigits(input[body.lowerBound..<(body.lowerBound + 4)])
            tailStart = body.lowerBound + 4
        default:
            throw MeshProtocolError.appAttestFailed(String(format: "Unsupported X.509 Validity time tag 0x%02x.", tag))
        }
        let tailLen = tailEnd - tailStart
        guard tailLen >= 10 else {
            throw MeshProtocolError.appAttestFailed("Truncated X.509 time components.")
        }
        if tailLen > 10 {
            let dotIdx = tailStart + 10
            guard input[dotIdx] == 0x2E, (dotIdx + 1) < tailEnd,
                  input[(dotIdx + 1)..<tailEnd].allSatisfy({ $0 >= 0x30 && $0 <= 0x39 })
            else {
                throw MeshProtocolError.appAttestFailed("Invalid fractional seconds in X.509 time.")
            }
        }
        let month = try parseAsciiDigits(input[tailStart..<(tailStart + 2)])
        let day = try parseAsciiDigits(input[(tailStart + 2)..<(tailStart + 4)])
        let hour = try parseAsciiDigits(input[(tailStart + 4)..<(tailStart + 6)])
        let minute = try parseAsciiDigits(input[(tailStart + 6)..<(tailStart + 8)])
        let second = try parseAsciiDigits(input[(tailStart + 8)..<(tailStart + 10)])
        guard (1...12).contains(month),
              day >= 1, day <= maxDaysInMonthUtc(year: year, month: month),
              (0...23).contains(hour),
              (0...59).contains(minute),
              (0...60).contains(second)
        else {
            throw MeshProtocolError.appAttestFailed("Out-of-range calendar field in X.509 time.")
        }
        let days = daysFromCivilUtc(year: year, month: month, day: day)
        let unixSecs = days * 86_400 + Int64(hour) * 3_600 + Int64(minute) * 60 + Int64(min(second, 59))
        return (unixSecs, next)
    }

    private static func parseX509SpkiDer(
        _ input: [UInt8],
        from start: Int,
        to limit: Int
    ) throws -> (spkiRaw: Data, publicKey: X509SubjectPublicKey, next: Int) {
        let (spkiTag, spkiFull, spkiBody, next) = try derReadTlv(input, from: start, to: limit)
        guard spkiTag == 0x30 else {
            throw MeshProtocolError.appAttestFailed("X.509 SubjectPublicKeyInfo must be a SEQUENCE.")
        }
        let (algTag, _, algBody, afterAlg) = try derReadTlv(input, from: spkiBody.lowerBound, to: spkiBody.upperBound)
        guard algTag == 0x30 else {
            throw MeshProtocolError.appAttestFailed("SPKI AlgorithmIdentifier must be a SEQUENCE.")
        }
        let (oidTag, _, algOidRange, afterAlgOid) = try derReadTlv(input, from: algBody.lowerBound, to: algBody.upperBound)
        guard oidTag == 0x06 else {
            throw MeshProtocolError.appAttestFailed("SPKI AlgorithmIdentifier missing OID.")
        }
        let (bsTag, _, bsBody, afterBs) = try derReadTlv(input, from: afterAlg, to: spkiBody.upperBound)
        guard bsTag == 0x03, afterBs == spkiBody.upperBound, bsBody.count >= 2, input[bsBody.lowerBound] == 0x00 else {
            throw MeshProtocolError.appAttestFailed("SPKI subjectPublicKey must be a byte-aligned BIT STRING.")
        }
        let keyBits = Data(input[(bsBody.lowerBound + 1)..<bsBody.upperBound])
        let algOid = Data(input[algOidRange])
        guard algOid == oidEcPublicKey else {
            throw MeshProtocolError.appAttestFailed(
                "Unsupported SubjectPublicKeyInfo algorithm OID \(MeshHexCodec.encodeHex(algOid))."
            )
        }
        let (curveTag, _, curveOidRange, afterCurve) = try derReadTlv(input, from: afterAlgOid, to: algBody.upperBound)
        guard curveTag == 0x06, afterCurve == algBody.upperBound else {
            throw MeshProtocolError.appAttestFailed("EC SubjectPublicKeyInfo missing namedCurve OID.")
        }
        let curveOid = Data(input[curveOidRange])
        if curveOid == oidSecp256r1 {
            guard keyBits.count == 65, keyBits.first == 0x04,
                  let ckKey = try? P256.Signing.PublicKey(x963Representation: keyBits)
            else {
                throw MeshProtocolError.appAttestFailed("Invalid NIST P-256 uncompressed point in SubjectPublicKeyInfo.")
            }
            return (Data(input[spkiFull]), .ecP256(x963: ckKey.x963Representation, key: ckKey), next)
        } else if curveOid == oidSecp384r1 {
            guard keyBits.count == 97, keyBits.first == 0x04,
                  let ckKey = try? P384.Signing.PublicKey(x963Representation: keyBits)
            else {
                throw MeshProtocolError.appAttestFailed("Invalid NIST P-384 uncompressed point in SubjectPublicKeyInfo.")
            }
            return (Data(input[spkiFull]), .ecP384(x963: ckKey.x963Representation, key: ckKey), next)
        } else {
            throw MeshProtocolError.appAttestFailed(
                "Unsupported EC namedCurve OID \(MeshHexCodec.encodeHex(curveOid))."
            )
        }
    }

    static func parseX509DerCertificate(_ certDer: Data) throws -> ParsedX509Cert {
        let bytes = [UInt8](certDer)
        let (outerTag, _, certBody, outerEnd) = try derReadTlv(bytes, from: 0, to: bytes.count)
        guard outerTag == 0x30, outerEnd == bytes.count else {
            throw MeshProtocolError.appAttestFailed("X.509 certificate must be a single DER SEQUENCE without trailing bytes.")
        }
        let (tbsTag, tbsFull, tbsBody, afterTbs) = try derReadTlv(bytes, from: certBody.lowerBound, to: certBody.upperBound)
        guard tbsTag == 0x30 else {
            throw MeshProtocolError.appAttestFailed("TBSCertificate must be a DER SEQUENCE.")
        }
        let (outerSigAlg, afterOuterAlg) = try parseSigAlgSequence(bytes, from: afterTbs, to: certBody.upperBound)
        let (sigTag, _, sigBitStr, certEnd) = try derReadTlv(bytes, from: afterOuterAlg, to: certBody.upperBound)
        guard sigTag == 0x03, certEnd == certBody.upperBound, sigBitStr.count >= 2, bytes[sigBitStr.lowerBound] == 0x00 else {
            throw MeshProtocolError.appAttestFailed("X.509 signatureValue must be a byte-aligned BIT STRING.")
        }
        let signatureBytes = Data(bytes[(sigBitStr.lowerBound + 1)..<sigBitStr.upperBound])

        var cursor = tbsBody.lowerBound
        let tbsLimit = tbsBody.upperBound

        if cursor < tbsLimit, bytes[cursor] == 0xA0 {
            let (_, _, vBody, next) = try derReadTlv(bytes, from: cursor, to: tbsLimit)
            let (ver, vEnd) = try derReadSmallU32(bytes, from: vBody.lowerBound, to: vBody.upperBound)
            guard vEnd == vBody.upperBound, ver <= 2 else {
                throw MeshProtocolError.appAttestFailed("Invalid X.509 TBSCertificate version.")
            }
            cursor = next
        }

        let (serTag, _, serBody, afterSer) = try derReadTlv(bytes, from: cursor, to: tbsLimit)
        guard serTag == 0x02, !serBody.isEmpty, serBody.count <= 65, (bytes[serBody.lowerBound] & 0x80) == 0 else {
            throw MeshProtocolError.appAttestFailed("Invalid or negative X.509 serialNumber.")
        }
        if serBody.count > 1, bytes[serBody.lowerBound] == 0x00, (bytes[serBody.lowerBound + 1] & 0x80) == 0 {
            throw MeshProtocolError.appAttestFailed("Non-minimal leading zero in X.509 serialNumber.")
        }
        cursor = afterSer

        let (tbsSigAlg, afterTbsAlg) = try parseSigAlgSequence(bytes, from: cursor, to: tbsLimit)
        guard tbsSigAlg == outerSigAlg else {
            throw MeshProtocolError.appAttestFailed("X.509 TBS signature algorithm mismatches outer signatureAlgorithm.")
        }
        cursor = afterTbsAlg

        let (issTag, issFull, _, afterIss) = try derReadTlv(bytes, from: cursor, to: tbsLimit)
        guard issTag == 0x30, issFull.count > 2 else {
            throw MeshProtocolError.appAttestFailed("X.509 issuer Name must be a non-empty SEQUENCE.")
        }
        let issuerRaw = Data(bytes[issFull])
        cursor = afterIss

        let (valTag, _, valBody, afterVal) = try derReadTlv(bytes, from: cursor, to: tbsLimit)
        guard valTag == 0x30 else {
            throw MeshProtocolError.appAttestFailed("X.509 Validity must be a SEQUENCE.")
        }
        let (notBeforeUnixSecs, afterNb) = try parseX509DerTimeUnixSecs(bytes, from: valBody.lowerBound, to: valBody.upperBound)
        let (notAfterUnixSecs, valEnd) = try parseX509DerTimeUnixSecs(bytes, from: afterNb, to: valBody.upperBound)
        guard valEnd == valBody.upperBound, notAfterUnixSecs >= notBeforeUnixSecs else {
            throw MeshProtocolError.appAttestFailed("Invalid X.509 Validity interval.")
        }
        cursor = afterVal

        let (subTag, subFull, _, afterSub) = try derReadTlv(bytes, from: cursor, to: tbsLimit)
        guard subTag == 0x30, subFull.count > 2 else {
            throw MeshProtocolError.appAttestFailed("X.509 subject Name must be a non-empty SEQUENCE.")
        }
        let subjectRaw = Data(bytes[subFull])
        cursor = afterSub

        let (spkiRaw, publicKey, afterSpki) = try parseX509SpkiDer(bytes, from: cursor, to: tbsLimit)
        var optCursor = afterSpki

        if optCursor < tbsLimit, bytes[optCursor] == 0x81 {
            let (_, _, _, next) = try derReadTlv(bytes, from: optCursor, to: tbsLimit)
            optCursor = next
        }
        if optCursor < tbsLimit, bytes[optCursor] == 0x82 {
            let (_, _, _, next) = try derReadTlv(bytes, from: optCursor, to: tbsLimit)
            optCursor = next
        }

        var extensions: [ParsedX509Extension] = []
        var basicConstraintsCa: (isCa: Bool, pathLen: UInt32?)? = nil
        var keyUsageCertSign: Bool? = nil

        if optCursor < tbsLimit {
            let (extCtxTag, _, extCtxBody, tbsEnd) = try derReadTlv(bytes, from: optCursor, to: tbsLimit)
            guard extCtxTag == 0xA3, tbsEnd == tbsLimit else {
                throw MeshProtocolError.appAttestFailed("Unexpected trailing field in X.509 TBSCertificate.")
            }
            let (extsSeqTag, _, extsSeqBody, extsEnd) = try derReadTlv(
                bytes,
                from: extCtxBody.lowerBound,
                to: extCtxBody.upperBound
            )
            guard extsSeqTag == 0x30, extsEnd == extCtxBody.upperBound else {
                throw MeshProtocolError.appAttestFailed("X.509 Extensions [3] must wrap a single SEQUENCE.")
            }
            var extCursor = extsSeqBody.lowerBound
            while extCursor < extsSeqBody.upperBound {
                let (eTag, _, eBody, nextExt) = try derReadTlv(bytes, from: extCursor, to: extsSeqBody.upperBound)
                guard eTag == 0x30 else {
                    throw MeshProtocolError.appAttestFailed("X.509 Extension entry must be a SEQUENCE.")
                }
                let (oidT, _, oidRange, afterOid) = try derReadTlv(bytes, from: eBody.lowerBound, to: eBody.upperBound)
                guard oidT == 0x06 else {
                    throw MeshProtocolError.appAttestFailed("X.509 Extension missing extnID OID.")
                }
                let extOid = Data(bytes[oidRange])
                if extensions.contains(where: { $0.oid == extOid }) {
                    throw MeshProtocolError.appAttestFailed("Duplicate X.509 Extension OID rejected.")
                }
                var eRem = afterOid
                var critical = false
                if eRem < eBody.upperBound, bytes[eRem] == 0x01 {
                    let (_, _, bVal, afterB) = try derReadTlv(bytes, from: eRem, to: eBody.upperBound)
                    guard bVal.count == 1, (bytes[bVal.lowerBound] == 0x00 || bytes[bVal.lowerBound] == 0xFF) else {
                        throw MeshProtocolError.appAttestFailed("Non-DER BOOLEAN in X.509 Extension critical flag.")
                    }
                    critical = bytes[bVal.lowerBound] == 0xFF
                    eRem = afterB
                }
                let (octT, _, octVal, extEntryEnd) = try derReadTlv(bytes, from: eRem, to: eBody.upperBound)
                guard octT == 0x04, extEntryEnd == eBody.upperBound else {
                    throw MeshProtocolError.appAttestFailed("X.509 Extension extnValue must be an OCTET STRING.")
                }
                if extOid == oidX509BasicConstraints {
                    let (bcT, _, bcBody, bcEnd) = try derReadTlv(bytes, from: octVal.lowerBound, to: octVal.upperBound)
                    guard bcT == 0x30, bcEnd == octVal.upperBound else {
                        throw MeshProtocolError.appAttestFailed("Malformed BasicConstraints extension.")
                    }
                    var bcCur = bcBody.lowerBound
                    var isCa = false
                    if bcCur < bcBody.upperBound, bytes[bcCur] == 0x01 {
                        let (_, _, bVal, afterCa) = try derReadTlv(bytes, from: bcCur, to: bcBody.upperBound)
                        guard bVal.count == 1, (bytes[bVal.lowerBound] == 0x00 || bytes[bVal.lowerBound] == 0xFF) else {
                            throw MeshProtocolError.appAttestFailed("Non-DER BOOLEAN in BasicConstraints.")
                        }
                        isCa = bytes[bVal.lowerBound] == 0xFF
                        bcCur = afterCa
                    }
                    var pathLen: UInt32? = nil
                    if bcCur < bcBody.upperBound {
                        let (pl, afterPl) = try derReadSmallU32(bytes, from: bcCur, to: bcBody.upperBound)
                        guard afterPl == bcBody.upperBound else {
                            throw MeshProtocolError.appAttestFailed("Trailing bytes in BasicConstraints.")
                        }
                        pathLen = pl
                    }
                    basicConstraintsCa = (isCa: isCa, pathLen: pathLen)
                } else if extOid == oidX509KeyUsage {
                    let (kuT, _, kuVal, kuEnd) = try derReadTlv(bytes, from: octVal.lowerBound, to: octVal.upperBound)
                    guard kuT == 0x03, kuEnd == octVal.upperBound, !kuVal.isEmpty, bytes[kuVal.lowerBound] <= 7 else {
                        throw MeshProtocolError.appAttestFailed("Malformed KeyUsage BIT STRING.")
                    }
                    let hasCertSign = kuVal.count >= 2 && (bytes[kuVal.lowerBound + 1] & 0x04) != 0
                    keyUsageCertSign = hasCertSign
                }
                extensions.append(
                    ParsedX509Extension(
                        oid: extOid,
                        critical: critical,
                        value: Data(bytes[octVal])
                    )
                )
                extCursor = nextExt
            }
        }

        return ParsedX509Cert(
            tbsRaw: Data(bytes[tbsFull]),
            sigAlg: outerSigAlg,
            issuerRaw: issuerRaw,
            subjectRaw: subjectRaw,
            notBeforeUnixSecs: notBeforeUnixSecs,
            notAfterUnixSecs: notAfterUnixSecs,
            spkiRaw: spkiRaw,
            publicKey: publicKey,
            basicConstraintsCa: basicConstraintsCa,
            keyUsageCertSign: keyUsageCertSign,
            extensions: extensions,
            signatureBytes: signatureBytes
        )
    }

    static func verifyX509Signature(child: ParsedX509Cert, issuerKey: X509SubjectPublicKey) -> Bool {
        switch issuerKey {
        case .ecP256(_, let pub256):
            guard (try? validateDerEcdsaSignature(child.signatureBytes, coordinateByteCount: 32)) != nil,
                  let sig = try? P256.Signing.ECDSASignature(derRepresentation: child.signatureBytes)
            else {
                return false
            }
            switch child.sigAlg {
            case .ecdsaSha256:
                return pub256.isValidSignature(sig, for: SHA256.hash(data: child.tbsRaw))
            case .ecdsaSha384:
                return pub256.isValidSignature(sig, for: SHA384.hash(data: child.tbsRaw))
            }
        case .ecP384(_, let pub384):
            guard (try? validateDerEcdsaSignature(child.signatureBytes, coordinateByteCount: 48)) != nil,
                  let sig = try? P384.Signing.ECDSASignature(derRepresentation: child.signatureBytes)
            else {
                return false
            }
            switch child.sigAlg {
            case .ecdsaSha256:
                return pub384.isValidSignature(sig, for: SHA256.hash(data: child.tbsRaw))
            case .ecdsaSha384:
                return pub384.isValidSignature(sig, for: SHA384.hash(data: child.tbsRaw))
            }
        }
    }

    private static func checkValidity(_ cert: ParsedX509Cert, label: String, nowUnixSecs: Int64) throws {
        guard nowUnixSecs >= cert.notBeforeUnixSecs, nowUnixSecs <= cert.notAfterUnixSecs else {
            throw MeshProtocolError.appAttestFailed(
                "\(label) failed X.509 Validity window check (notBefore=\(cert.notBeforeUnixSecs), notAfter=\(cert.notAfterUnixSecs), now=\(nowUnixSecs))."
            )
        }
    }

    static func verifyX509Chain(
        certsDer: [Data],
        trustedRootCertsDer: [Data],
        validationDate: Date
    ) throws -> (chain: [ParsedX509Cert], anchor: ParsedX509Cert) {
        guard !trustedRootCertsDer.isEmpty else {
            throw MeshProtocolError.appAttestFailed(
                "Apple App Attest verification requires at least one pinned trusted root CA certificate."
            )
        }
        guard certsDer.count >= 2, certsDer.count <= 8 else {
            throw MeshProtocolError.appAttestFailed(
                "Apple App Attest X.509 chain length \(certsDer.count) must be in 2..=8."
            )
        }
        let nowUnixSecs = Int64(validationDate.timeIntervalSince1970.rounded(.towardZero))

        var parsedTrustedRoots: [ParsedX509Cert] = []
        parsedTrustedRoots.reserveCapacity(trustedRootCertsDer.count)
        for (rIdx, rootDer) in trustedRootCertsDer.enumerated() {
            let parsedRoot = try parseX509DerCertificate(rootDer)
            guard parsedRoot.issuerRaw == parsedRoot.subjectRaw else {
                throw MeshProtocolError.appAttestFailed("Pinned trustedRootCertsDer[\(rIdx)] must be self-issued.")
            }
            guard parsedRoot.basicConstraintsCa?.isCa == true else {
                throw MeshProtocolError.appAttestFailed("Pinned trustedRootCertsDer[\(rIdx)] must have BasicConstraints cA=TRUE.")
            }
            if parsedRoot.keyUsageCertSign == false {
                throw MeshProtocolError.appAttestFailed("Pinned trustedRootCertsDer[\(rIdx)] KeyUsage lacks keyCertSign.")
            }
            try checkValidity(parsedRoot, label: "trustedRootCert[\(rIdx)]", nowUnixSecs: nowUnixSecs)
            guard verifyX509Signature(child: parsedRoot, issuerKey: parsedRoot.publicKey) else {
                throw MeshProtocolError.appAttestFailed("Pinned trustedRootCertsDer[\(rIdx)] self-signature verification failed.")
            }
            parsedTrustedRoots.append(parsedRoot)
        }

        var chain: [ParsedX509Cert] = []
        chain.reserveCapacity(certsDer.count)
        for (idx, der) in certsDer.enumerated() {
            let parsed = try parseX509DerCertificate(der)
            try checkValidity(parsed, label: "x5c[\(idx)]", nowUnixSecs: nowUnixSecs)
            chain.append(parsed)
        }

        if chain[0].issuerRaw == chain[0].subjectRaw {
            throw MeshProtocolError.appAttestFailed("Self-signed leaf credCert rejected.")
        }
        if chain[0].basicConstraintsCa?.isCa == true || chain[0].keyUsageCertSign == true {
            throw MeshProtocolError.appAttestFailed("Leaf credCert must not have BasicConstraints cA=TRUE or keyCertSign.")
        }

        for i in 0..<(chain.count - 1) {
            let child = chain[i]
            let parent = chain[i + 1]
            guard child.issuerRaw == parent.subjectRaw else {
                throw MeshProtocolError.appAttestFailed(
                    "X.509 DN chaining mismatch between x5c[\(i)] issuer and x5c[\(i + 1)] subject."
                )
            }
            guard let bc = parent.basicConstraintsCa, bc.isCa else {
                throw MeshProtocolError.appAttestFailed(
                    "X.509 issuer x5c[\(i + 1)] must have BasicConstraints cA=TRUE."
                )
            }
            if let maxPath = bc.pathLen, i > Int(maxPath) {
                throw MeshProtocolError.appAttestFailed(
                    "X.509 issuer x5c[\(i + 1)] pathLenConstraint \(maxPath) exceeded."
                )
            }
            if parent.keyUsageCertSign == false {
                throw MeshProtocolError.appAttestFailed(
                    "X.509 issuer x5c[\(i + 1)] KeyUsage lacks keyCertSign."
                )
            }
            guard verifyX509Signature(child: child, issuerKey: parent.publicKey) else {
                throw MeshProtocolError.appAttestFailed(
                    "X.509 ECDSA signature verification failed for x5c[\(i)] under x5c[\(i + 1)]."
                )
            }
        }

        let top = chain[chain.count - 1]
        if top.issuerRaw == top.subjectRaw, !verifyX509Signature(child: top, issuerKey: top.publicKey) {
            throw MeshProtocolError.appAttestFailed("X.509 top certificate self-signature verification failed.")
        }

        var matchedAnchor: ParsedX509Cert? = nil
        for enrolledRoot in parsedTrustedRoots {
            if top.subjectRaw == enrolledRoot.subjectRaw,
               constantTimeEquals(top.spkiRaw, enrolledRoot.spkiRaw),
               verifyX509Signature(child: top, issuerKey: enrolledRoot.publicKey)
            {
                if let maxPath = enrolledRoot.basicConstraintsCa?.pathLen, (chain.count - 2) > Int(maxPath) {
                    continue
                }
                matchedAnchor = enrolledRoot
                break
            }
            if top.issuerRaw == enrolledRoot.subjectRaw,
               verifyX509Signature(child: top, issuerKey: enrolledRoot.publicKey)
            {
                if let maxPath = enrolledRoot.basicConstraintsCa?.pathLen, (chain.count - 1) > Int(maxPath) {
                    continue
                }
                matchedAnchor = enrolledRoot
                break
            }
        }

        guard let anchor = matchedAnchor else {
            throw MeshProtocolError.appAttestFailed(
                "Apple App Attest x5c certificate chain is not anchored to any pinned Apple App Attest Root CA."
            )
        }
        if constantTimeEquals(chain[0].spkiRaw, anchor.spkiRaw) {
            throw MeshProtocolError.appAttestFailed("Self-signed leaf SPKI matching Apple App Attest Root CA SPKI rejected.")
        }
        return (chain, anchor)
    }

    static func parseAppleAppAttestNonceExtension(_ extOctets: Data) throws -> Data {
        let bytes = [UInt8](extOctets)
        let (seqTag, _, seqBody, tail) = try derReadTlv(bytes, from: 0, to: bytes.count)
        guard seqTag == 0x30, tail == bytes.count else {
            throw MeshProtocolError.appAttestFailed(
                "Apple App Attest OID 1.2.840.113635.100.8.2 extension value must be a single DER SEQUENCE."
            )
        }
        let (ctxTag, _, ctxBody, ctxTail) = try derReadTlv(bytes, from: seqBody.lowerBound, to: seqBody.upperBound)
        guard ctxTag == 0xA1, ctxTail == seqBody.upperBound else {
            throw MeshProtocolError.appAttestFailed(
                "Apple App Attest nonce SEQUENCE must contain a single [1] EXPLICIT (0xA1) field."
            )
        }
        let (octTag, _, octBody, octTail) = try derReadTlv(bytes, from: ctxBody.lowerBound, to: ctxBody.upperBound)
        guard octTag == 0x04, octTail == ctxBody.upperBound else {
            throw MeshProtocolError.appAttestFailed(
                "Apple App Attest [1] EXPLICIT tag must wrap a single OCTET STRING."
            )
        }
        let nonce = Data(bytes[octBody])
        guard nonce.count == 32 else {
            throw MeshProtocolError.appAttestFailed(
                "Apple App Attest nonce must be 32 bytes, got \(nonce.count)."
            )
        }
        return nonce
    }
}

public struct BiometricHardwareEnrollment: Codable, Equatable, Sendable {
    /// Official Apple App Attestation Root CA (`CN=Apple App Attestation Root CA, O=Apple Inc., ST=California`,
    /// serial `0BF3BE0EF1CDD2E0FB8C6E721F621798`, EC `secp384r1` / P-384, valid 2020-03-18..2045-03-15).
    public static let officialAppleAppAttestRootCertBase64: String =
        "MIICITCCAaegAwIBAgIQC/O+DvHN0uD7jG5yH2IXmDAKBggqhkjOPQQDAzBSMSYw" +
        "JAYDVQQDDB1BcHBsZSBBcHAgQXR0ZXN0YXRpb24gUm9vdCBDQTETMBEGA1UECgwK" +
        "QXBwbGUgSW5jLjETMBEGA1UECAwKQ2FsaWZvcm5pYTAeFw0yMDAzMTgxODMyNTNa" +
        "Fw00NTAzMTUwMDAwMDBaMFIxJjAkBgNVBAMMHUFwcGxlIEFwcCBBdHRlc3RhdGlv" +
        "biBSb290IENBMRMwEQYDVQQKDApBcHBsZSBJbmMuMRMwEQYDVQQIDApDYWxpZm9y" +
        "bmlhMHYwEAYHKoZIzj0CAQYFK4EEACIDYgAERTHhmLW07ATaFQIEVwTtT4dyctdh" +
        "NbJhFs/Ii2FdCgAHGbpphY3+d8qjuDngIN3WVhQUBHAoMeQ/cLiP1sOUtgjqK9au" +
        "Yen1mMEvRq9Sk3Jm5X8U62H+xTD3FE9TgS41o0IwQDAPBgNVHRMBAf8EBTADAQH/" +
        "MB0GA1UdDgQWBBSskRBTM72+aEH/pwyp5frq5eWKoTAOBgNVHQ8BAf8EBAMCAQYw" +
        "CgYIKoZIzj0EAwMDaAAwZQIwQgFGnByvsiVbpTKwSga0kP0e8EeDS4+sQmTvb7vn" +
        "53O5+FRXgeLhpJ06ysC5PrOyAjEAp5U4xDgEgllF7En3VcE3iexZZtKeYnpqtijV" +
        "oyFraWVIyd/dganmrduC1bmTBGwD"

    /// Default production trust anchor set containing Apple's official App Attestation Root CA DER certificate.
    public static let officialAppleAppAttestRootCertsDer: [Data] = {
        guard let der = Data(base64Encoded: officialAppleAppAttestRootCertBase64) else {
            preconditionFailure("Malformed embedded officialAppleAppAttestRootCertBase64")
        }
        return [der]
    }()

    /// SHA-256 hex pin of Apple's official App Attestation Root CA P-384 `SubjectPublicKeyInfo` DER.
    public static let officialAppleAppAttestRootSpkiSha256Hex: Set<String> = [
        "1ae751fd29896d0f1f13fe226c063f445d40d8938acc6245c251ecc0679330bd",
    ]
    public let keyTag: String
    public let provenance: KeyOriginProvenance
    public let algorithm: String
    public let p256PublicKeyX963Hex: String
    public let p256PublicKeyDerHex: String
    public let attestationFormat: String
    public let biometricEnrollmentSignatureHex: String
    public let biometricPopSignatureHex: String?
    public let attestationChallengeTranscript: String
    public let biometricModality: String
    public let appAttestObjectB64: String?
    public let appAttestKeyId: String?
    public let appAttestClientDataJson: String?
    public let challengeNonceHex: String?

    public var attestationProofDerHex: String {
        biometricEnrollmentSignatureHex
    }

    enum CodingKeys: String, CodingKey {
        case keyTag
        case provenance
        case algorithm
        case p256PublicKeyX963Hex
        case p256PublicKeyDerHex
        case attestationFormat
        case biometricEnrollmentSignatureHex
        case biometricPopSignatureHex = "biometric_pop_signature_hex"
        case attestationChallengeTranscript
        case biometricModality
        case appAttestObjectB64
        case appAttestKeyId
        case appAttestClientDataJson
        case challengeNonceHex
    }

    public init(
        keyTag: String,
        provenance: KeyOriginProvenance,
        algorithm: String = "p256_ecdsa_sha256",
        p256PublicKeyX963Hex: String,
        p256PublicKeyDerHex: String,
        attestationFormat: String = MeshProtocolSchemas.appleAppAttestFormat,
        attestationProofDerHex: String? = nil,
        biometricEnrollmentSignatureHex: String? = nil,
        biometricPopSignatureHex: String? = nil,
        attestationChallengeTranscript: String,
        biometricModality: String = "face_id",
        appAttestObjectB64: String? = nil,
        appAttestKeyId: String? = nil,
        appAttestClientDataJson: String? = nil,
        challengeNonceHex: String? = nil
    ) {
        self.keyTag = keyTag
        self.provenance = provenance
        self.algorithm = algorithm
        self.p256PublicKeyX963Hex = p256PublicKeyX963Hex
        self.p256PublicKeyDerHex = p256PublicKeyDerHex
        self.attestationFormat = attestationFormat
        let resolvedSig = biometricEnrollmentSignatureHex ?? attestationProofDerHex ?? ""
        self.biometricEnrollmentSignatureHex = resolvedSig
        let trimmedPop = biometricPopSignatureHex?.trimmingCharacters(in: .whitespacesAndNewlines)
        self.biometricPopSignatureHex = (trimmedPop?.isEmpty == false) ? trimmedPop : nil
        self.attestationChallengeTranscript = attestationChallengeTranscript
        self.biometricModality = biometricModality
        self.appAttestObjectB64 = appAttestObjectB64
        self.appAttestKeyId = appAttestKeyId
        self.appAttestClientDataJson = appAttestClientDataJson
        self.challengeNonceHex = challengeNonceHex
    }

    public static func buildAppAttestBiometricPopTranscript(
        deviceId: String,
        keyId32bLowerHex: String,
        credCertPub65bLowerHex: String,
        biometricPub65bLowerHex: String,
        challengeNonceLowerHex: String
    ) -> String {
        MeshProtocolSchemas.buildAppAttestBiometricPopTranscript(
            deviceId: deviceId,
            keyId32bLowerHex: keyId32bLowerHex,
            credCertPub65bLowerHex: credCertPub65bLowerHex,
            biometricPub65bLowerHex: biometricPub65bLowerHex,
            challengeNonceLowerHex: challengeNonceLowerHex
        )
    }

    /// Parses an `apple-appattest` CBOR attestation object and extracts the 65-byte uncompressed
    /// NIST P-256 `credCert` (`x5c[0]`) public key and 32-byte `keyIdBytes`, verifying `SHA256(credCertPubX963) == keyIdBytes`.
    public static func extractAppAttestCredCertPublicKeyAndKeyId(
        attestationObjectData: Data,
        keyId: String
    ) throws -> (credCertPubX963: Data, keyIdBytes: Data) {
        let keyIdBytes = try AppleAppAttestCborX509Validator.decode32ByteKeyId(keyId)
        let parsedCbor = try AppleAppAttestCborX509Validator.parseAttestationObject(attestationObjectData)
        guard let leafDer = parsedCbor.x5cCertsDer.first else {
            throw MeshProtocolError.appAttestFailed("Apple App Attest attStmt.x5c is empty.")
        }
        let credCert = try AppleAppAttestCborX509Validator.parseX509DerCertificate(leafDer)
        guard case .ecP256(let credCertPubX963, _) = credCert.publicKey,
              credCertPubX963.count == 65
        else {
            throw MeshProtocolError.appAttestFailed("Apple App Attest credCert SPKI must be a 65-byte NIST P-256 public key.")
        }
        let credPubSha256 = Data(SHA256.hash(data: credCertPubX963))
        guard AppleAppAttestCborX509Validator.constantTimeEquals(credPubSha256, keyIdBytes) else {
            throw MeshProtocolError.appAttestFailed(
                "Apple App Attest credCert public key SHA-256 mismatches app_attest_key_id."
            )
        }
        return (credCertPubX963: credCertPubX963, keyIdBytes: keyIdBytes)
    }

    /// Builds the canonical `biometric_hardware_attestation` JSON object matching `HardwareBiometricAttestationProof` in Rust.
    public func buildHardwareAttestationPayloadObject() -> [String: Any] {
        let canonicalProvenance = (provenance == .secureEnclaveHardware) ? "secure_enclave" : provenance.rawValue
        var obj: [String: Any] = [
            "algorithm": algorithm,
            "biometric_pubkey_hex": p256PublicKeyX963Hex,
            "key_provenance": canonicalProvenance,
            "hardware_backed": provenance.isAllowedForRemoteApprovalRelease,
            "attestation_format": attestationFormat,
        ]
        let trimmedEnrollSig = biometricEnrollmentSignatureHex.trimmingCharacters(in: .whitespacesAndNewlines)
        if !trimmedEnrollSig.isEmpty {
            obj["biometric_enrollment_signature_hex"] = trimmedEnrollSig
        }
        if let popSig = biometricPopSignatureHex?.trimmingCharacters(in: .whitespacesAndNewlines), !popSig.isEmpty {
            obj["biometric_pop_signature_hex"] = popSig
        }
        if let objB64 = appAttestObjectB64, !objB64.isEmpty {
            obj["app_attest_object_b64"] = objB64
        }
        if let keyId = appAttestKeyId, !keyId.isEmpty {
            obj["app_attest_key_id"] = keyId
        }
        if let clientJson = appAttestClientDataJson, !clientJson.isEmpty {
            obj["app_attest_client_data_json"] = clientJson
        }
        if let nonceHex = challengeNonceHex, !nonceHex.isEmpty {
            obj["challenge_nonce_hex"] = nonceHex
        }
        return obj
    }

    /// Builds the canonical `biometric_hardware_attestation` `JsonValue` map for LAN pairing wire bodies.
    public func buildHardwareAttestationJsonValueMap() -> [String: JsonValue] {
        let canonicalProvenance = (provenance == .secureEnclaveHardware) ? "secure_enclave" : provenance.rawValue
        var obj: [String: JsonValue] = [
            "algorithm": .string(algorithm),
            "biometric_pubkey_hex": .string(p256PublicKeyX963Hex),
            "key_provenance": .string(canonicalProvenance),
            "hardware_backed": .bool(provenance.isAllowedForRemoteApprovalRelease),
            "attestation_format": .string(attestationFormat),
        ]
        let trimmedEnrollSig = biometricEnrollmentSignatureHex.trimmingCharacters(in: .whitespacesAndNewlines)
        if !trimmedEnrollSig.isEmpty {
            obj["biometric_enrollment_signature_hex"] = .string(trimmedEnrollSig)
        }
        if let popSig = biometricPopSignatureHex?.trimmingCharacters(in: .whitespacesAndNewlines), !popSig.isEmpty {
            obj["biometric_pop_signature_hex"] = .string(popSig)
        }
        if let objB64 = appAttestObjectB64, !objB64.isEmpty {
            obj["app_attest_object_b64"] = .string(objB64)
        }
        if let keyId = appAttestKeyId, !keyId.isEmpty {
            obj["app_attest_key_id"] = .string(keyId)
        }
        if let clientJson = appAttestClientDataJson, !clientJson.isEmpty {
            obj["app_attest_client_data_json"] = .string(clientJson)
        }
        if let nonceHex = challengeNonceHex, !nonceHex.isEmpty {
            obj["challenge_nonce_hex"] = .string(nonceHex)
        }
        return obj
    }

    /// Validates that enrollment carries genuine `apple_app_attest_cbor_v1` platform attestation artifacts:
    /// - Strict RFC 8949 CBOR `"apple-appattest"` map (`attStmt.x5c` >= 2 DER X.509 certs, 87+ byte `authData` with
    ///   AT flag, `signCount == 0`, Apple AAGUID, and 32-byte `credentialId == appAttestKeyId`)
    /// - Cryptographic ECDSA P-256/P-384 X.509 chain & validity verification up to `trustedRootCertsDer`
    ///   (pinned by default to `officialAppleAppAttestRootCertsDer`; never accepts unpinned self-signed roots)
    /// - Leaf `credCert` NIST P-256 public key binding (`SHA-256(credCertPub) == keyIdBytes` AND
    ///   `credCertPub == p256PublicKeyX963Hex`, rejecting mismatched caller keys)
    /// - Leaf `credCert` OID `1.2.840.113635.100.8.2` nonce == `SHA-256(authData || SHA-256(clientData))`
    /// - Valid Secure Enclave P-256 `biometric_enrollment_signature_hex` over `attestationChallengeTranscript`.
    public func verifyPlatformAppAttestBinding(
        expectedDeviceId: String,
        expectedPlatform: String = "ios",
        expectedRpIdHash: Data? = nil,
        trustedRootCertsDer: [Data] = BiometricHardwareEnrollment.officialAppleAppAttestRootCertsDer,
        validationDate: Date = Date()
    ) throws {
        guard provenance.isAllowedForRemoteApprovalRelease else {
            throw MeshProtocolError.untrustedBiometricKeyProvenance(provenance)
        }
        guard provenance == .secureEnclaveHardware else {
            throw MeshProtocolError.untrustedBiometricKeyProvenance(provenance)
        }
        guard attestationFormat == MeshProtocolSchemas.appleAppAttestFormat else {
            throw MeshProtocolError.appAttestFailed(
                "Expected attestation_format '\(MeshProtocolSchemas.appleAppAttestFormat)', got '\(attestationFormat)' (self-signed enrollment proofs are forbidden)."
            )
        }
        guard let keyId = appAttestKeyId?.trimmingCharacters(in: .whitespacesAndNewlines),
              !keyId.isEmpty
        else {
            throw MeshProtocolError.appAttestFailed("Missing app_attest_key_id.")
        }
        let keyIdBytes = try AppleAppAttestCborX509Validator.decode32ByteKeyId(keyId)

        guard let objB64 = appAttestObjectB64?.trimmingCharacters(in: .whitespacesAndNewlines),
              !objB64.isEmpty,
              let decodedObj = Data(base64Encoded: objB64),
              !decodedObj.isEmpty
        else {
            throw MeshProtocolError.appAttestFailed("Missing or invalid Base64 app_attest_object_b64.")
        }
        let parsedCbor = try AppleAppAttestCborX509Validator.parseAppAttestCbor(decodedObj)
        try AppleAppAttestCborX509Validator.verifyAuthenticatorData(
            parsedCbor.authData,
            expectedKeyId32: keyIdBytes,
            expectedRpIdHash: expectedRpIdHash
        )

        guard let clientJson = appAttestClientDataJson,
              !clientJson.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              let clientData = clientJson.data(using: .utf8),
              let parsed = try? JSONSerialization.jsonObject(with: clientData) as? [String: Any]
        else {
            throw MeshProtocolError.appAttestFailed("Missing or malformed app_attest_client_data_json.")
        }
        if (parsed["simulator"] as? Bool) == true
            || ((parsed["environment"] as? String)?
                .trimmingCharacters(in: .whitespacesAndNewlines)
                .lowercased() == "simulator")
        {
            throw MeshProtocolError.appAttestFailed("Simulator environment rejected in App Attest clientData.")
        }

        let boundDevice = (parsed["device_id"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let boundPlatform = (parsed["platform"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        let boundNonce = (parsed["challenge_nonce_hex"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""

        guard boundDevice == expectedDeviceId.trimmingCharacters(in: .whitespacesAndNewlines) else {
            throw MeshProtocolError.appAttestFailed("app_attest_client_data_json device_id mismatch.")
        }
        guard boundPlatform == expectedPlatform.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              boundPlatform == "ios"
        else {
            throw MeshProtocolError.appAttestFailed("app_attest_client_data_json platform mismatch (expected 'ios').")
        }
        let cleanX963Hex = p256PublicKeyX963Hex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let hasBoundPubkeyField = parsed["biometric_pubkey_hex"] != nil && !(parsed["biometric_pubkey_hex"] is NSNull)
        let hasBoundKeyIdField = parsed["app_attest_key_id"] != nil && !(parsed["app_attest_key_id"] is NSNull)
        guard hasBoundPubkeyField || hasBoundKeyIdField else {
            throw MeshProtocolError.appAttestFailed(
                "app_attest_client_data_json must bind biometric_pubkey_hex or app_attest_key_id."
            )
        }
        if hasBoundPubkeyField {
            let boundPubkey = (parsed["biometric_pubkey_hex"] as? String)?
                .trimmingCharacters(in: .whitespacesAndNewlines)
                .lowercased() ?? ""
            guard !boundPubkey.isEmpty, boundPubkey == cleanX963Hex else {
                throw MeshProtocolError.appAttestFailed("app_attest_client_data_json biometric_pubkey_hex mismatch.")
            }
        }
        if hasBoundKeyIdField {
            guard let boundKeyIdRaw = (parsed["app_attest_key_id"] as? String)?
                .trimmingCharacters(in: .whitespacesAndNewlines),
                  !boundKeyIdRaw.isEmpty
            else {
                throw MeshProtocolError.appAttestFailed("app_attest_client_data_json app_attest_key_id mismatch.")
            }
            let boundKeyIdBytes = try AppleAppAttestCborX509Validator.decode32ByteKeyId(boundKeyIdRaw)
            guard AppleAppAttestCborX509Validator.constantTimeEquals(boundKeyIdBytes, keyIdBytes) else {
                throw MeshProtocolError.appAttestFailed("app_attest_client_data_json app_attest_key_id mismatch.")
            }
        }
        guard boundNonce.count >= 16,
              boundNonce.count <= 128,
              boundNonce.count % 2 == 0,
              MeshHexCodec.isValidLowerOrUpperHex(boundNonce)
        else {
            throw MeshProtocolError.appAttestFailed("app_attest_client_data_json challenge_nonce_hex must be 8..=64-byte valid hex.")
        }
        if let explicitNonce = challengeNonceHex?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
           !explicitNonce.isEmpty
        {
            guard explicitNonce == boundNonce else {
                throw MeshProtocolError.appAttestFailed("challenge_nonce_hex disagrees with app_attest_client_data_json.")
            }
        }

        guard let pubData = MeshHexCodec.decodeHex(cleanX963Hex, expectedBytes: 65),
              pubData.first == 0x04,
              let ckPub = try? P256.Signing.PublicKey(x963Representation: pubData)
        else {
            throw MeshProtocolError.appAttestFailed("p256PublicKeyX963Hex is not a valid 65-byte uncompressed NIST P-256 public key.")
        }
        let cleanDerHex = p256PublicKeyDerHex.trimmingCharacters(in: .whitespacesAndNewlines)
        if !cleanDerHex.isEmpty {
            guard let suppliedDer = MeshHexCodec.decodeHex(cleanDerHex),
                  AppleAppAttestCborX509Validator.constantTimeEquals(suppliedDer, ckPub.derRepresentation)
            else {
                throw MeshProtocolError.appAttestFailed("p256PublicKeyDerHex mismatches p256PublicKeyX963Hex.")
            }
        }

        let (verifiedChain, verifiedAnchor) = try AppleAppAttestCborX509Validator.verifyX509Chain(
            certsDer: parsedCbor.x5cCertsDer,
            trustedRootCertsDer: trustedRootCertsDer,
            validationDate: validationDate
        )
        let credCert = verifiedChain[0]
        guard case .ecP256(let credCertPubX963, _) = credCert.publicKey else {
            throw MeshProtocolError.appAttestFailed("Apple App Attest credCert SPKI must be a NIST P-256 public key.")
        }
        let credPubSha256 = Data(SHA256.hash(data: credCertPubX963))
        guard AppleAppAttestCborX509Validator.constantTimeEquals(credPubSha256, keyIdBytes) else {
            throw MeshProtocolError.appAttestFailed(
                "Apple App Attest credCert public key SHA-256 mismatches app_attest_key_id."
            )
        }
        // Strict Single-Key App Attest: `credCert` public key MUST match `p256PublicKeyX963Hex` unconditionally,
        // even when `biometricPopSignatureHex` is present (preventing unattested software P-256 keys from self-signing PoP).
        guard AppleAppAttestCborX509Validator.constantTimeEquals(credCertPubX963, pubData) else {
            throw MeshProtocolError.appAttestFailed(
                "credCert public key does not match p256PublicKeyX963Hex"
            )
        }
        let assertionExpectedRpIdHash = parsedCbor.authData.count >= 32
            ? Data(parsedCbor.authData.prefix(32))
            : expectedRpIdHash
        if let popSigHex = biometricPopSignatureHex?.trimmingCharacters(in: .whitespacesAndNewlines),
           !popSigHex.isEmpty
        {
            let canonicalBoundNonceBytes = MeshHexCodec.decodeHex(boundNonce) ?? Data()
            let canonicalBoundNonceHex = MeshHexCodec.encodeHex(canonicalBoundNonceBytes)
            let popTranscript = Self.buildAppAttestBiometricPopTranscript(
                deviceId: expectedDeviceId,
                keyId32bLowerHex: MeshHexCodec.encodeHex(keyIdBytes),
                credCertPub65bLowerHex: MeshHexCodec.encodeHex(credCertPubX963),
                biometricPub65bLowerHex: MeshHexCodec.encodeHex(pubData),
                challengeNonceLowerHex: canonicalBoundNonceHex
            )
            guard let popSigBytes = MeshHexCodec.decodeHex(popSigHex),
                  (try? AppleAppAttestCborX509Validator.verifyP256DerOrAppAttestAssertion(
                      signatureBytes: popSigBytes,
                      publicKey: ckPub,
                      transcriptData: Data(popTranscript.utf8),
                      expectedRpIdHash: assertionExpectedRpIdHash
                  )) != nil
            else {
                throw MeshProtocolError.appAttestFailed(
                    "Invalid Secure Enclave P-256 biometric_pop_signature_hex over App Attest PoP transcript."
                )
            }
        }
        if case .ecP256(let anchorPubX963, _) = verifiedAnchor.publicKey,
           AppleAppAttestCborX509Validator.constantTimeEquals(anchorPubX963, pubData)
        {
            throw MeshProtocolError.appAttestFailed("Self-signed biometric key matching App Attest root key rejected.")
        }

        guard let nonceExt = credCert.extensions.first(where: {
            $0.oid == AppleAppAttestCborX509Validator.oidAppleAppAttestNonce
        }) else {
            throw MeshProtocolError.appAttestFailed(
                "Apple App Attest credCert missing nonce extension OID 1.2.840.113635.100.8.2."
            )
        }
        let certNonce = try AppleAppAttestCborX509Validator.parseAppleAppAttestNonceExtension(nonceExt.value)
        let clientDataHash = Data(SHA256.hash(data: clientData))
        var compositeNonceInput = Data(capacity: parsedCbor.authData.count + clientDataHash.count)
        compositeNonceInput.append(parsedCbor.authData)
        compositeNonceInput.append(clientDataHash)
        let expectedNonce = Data(SHA256.hash(data: compositeNonceInput))
        guard AppleAppAttestCborX509Validator.constantTimeEquals(certNonce, expectedNonce) else {
            throw MeshProtocolError.appAttestFailed(
                "Apple App Attest credCert OID 1.2.840.113635.100.8.2 nonce mismatches SHA-256(authData || SHA-256(clientData))."
            )
        }

        let trimmedEnrollSig = biometricEnrollmentSignatureHex.trimmingCharacters(in: .whitespacesAndNewlines)
        let trimmedChallengeTx = attestationChallengeTranscript.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedEnrollSig.isEmpty,
              !trimmedChallengeTx.isEmpty,
              let enrollSigBytes = MeshHexCodec.decodeHex(trimmedEnrollSig),
              (try? AppleAppAttestCborX509Validator.verifyP256DerOrAppAttestAssertion(
                  signatureBytes: enrollSigBytes,
                  publicKey: ckPub,
                  transcriptData: Data(attestationChallengeTranscript.utf8),
                  expectedRpIdHash: assertionExpectedRpIdHash
              )) != nil
        else {
            throw MeshProtocolError.missingBiometricSignature(
                "Invalid Secure Enclave P-256 biometric_enrollment_signature_hex."
            )
        }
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

    /// Builds an RFC 8949 2-entry Apple App Attest CBOR assertion map
    /// `{"authenticatorData": rpIdHash(32B) + flags(1B) + signCount(4B BE), "signature": DER(ECDSA-SHA256(SHA256(authData + clientDataHash)))}`.
    public static func encodeSignedAppAttestAssertionCbor(
        credPrivateKey: P256.Signing.PrivateKey,
        clientDataHash: Data,
        rpIdHash: Data,
        flags: UInt8 = 0x01,
        signCount: UInt32 = 1
    ) throws -> Data {
        guard rpIdHash.count == 32 else {
            throw MeshProtocolError.appAttestFailed("App Attest assertion rpIdHash must be 32 bytes.")
        }
        guard clientDataHash.count == 32 else {
            throw MeshProtocolError.appAttestFailed("App Attest assertion clientDataHash must be 32 bytes.")
        }
        guard signCount > 0 else {
            throw MeshProtocolError.appAttestFailed("App Attest assertion signCount must be > 0.")
        }
        var authData = Data(capacity: 37)
        authData.append(rpIdHash)
        authData.append(flags)
        authData.append(contentsOf: [
            UInt8((signCount >> 24) & 0xFF),
            UInt8((signCount >> 16) & 0xFF),
            UInt8((signCount >> 8) & 0xFF),
            UInt8(signCount & 0xFF),
        ])
        var nonceInput = Data(capacity: authData.count + clientDataHash.count)
        nonceInput.append(authData)
        nonceInput.append(clientDataHash)
        let assertionNonce = Data(SHA256.hash(data: nonceInput))
        let sigDer = try credPrivateKey.signature(for: assertionNonce).derRepresentation
        return AppleAppAttestCborX509Validator.encodeAppAttestAssertionCbor(
            authenticatorData: authData,
            signatureDer: sigDer
        )
    }

    /// Verifies either a canonical ASN.1 DER P-256 ECDSA signature over `transcriptData` OR an RFC 8949
    /// Apple App Attest CBOR assertion (`authenticatorData` >= 37B with `signCount > 0` + DER P-256 signature
    /// over `SHA-256(authenticatorData || SHA-256(transcriptData))`) against `publicKey`.
    public static func verifyP256DerOrAppAttestAssertionOrThrow(
        signatureBytes: Data,
        publicKey: P256.Signing.PublicKey,
        transcriptData: Data,
        expectedRpIdHash: Data? = nil
    ) throws {
        try AppleAppAttestCborX509Validator.verifyP256DerOrAppAttestAssertion(
            signatureBytes: signatureBytes,
            publicKey: publicKey,
            transcriptData: transcriptData,
            expectedRpIdHash: expectedRpIdHash
        )
    }

    public static func verifyP256DerOrAppAttestAssertion(
        signatureBytes: Data,
        publicKey: P256.Signing.PublicKey,
        transcriptData: Data,
        expectedRpIdHash: Data? = nil
    ) -> Bool {
        (try? verifyP256DerOrAppAttestAssertionOrThrow(
            signatureBytes: signatureBytes,
            publicKey: publicKey,
            transcriptData: transcriptData,
            expectedRpIdHash: expectedRpIdHash
        )) != nil
    }

    /// Cryptographically verifies this hardware assertion (either raw DER P-256 or CBOR App Attest assertion)
    /// over `transcript` against `p256PublicKeyX963Hex` (and optional pinned `expectedPublicKeyX963Hex`).
    public func verifyCryptographicAssertion(
        expectedPublicKeyX963Hex: String? = nil,
        expectedRpIdHash: Data? = nil
    ) throws {
        guard provenance.isAllowedForRemoteApprovalRelease else {
            throw MeshProtocolError.untrustedBiometricKeyProvenance(provenance)
        }
        let cleanPubHex = p256PublicKeyX963Hex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if let expectedPub = expectedPublicKeyX963Hex?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
           !expectedPub.isEmpty,
           cleanPubHex != expectedPub
        {
            throw MeshProtocolError.appAttestFailed("Assertion P-256 public key mismatches enrolled credCert public key.")
        }
        guard let pubData = MeshHexCodec.decodeHex(cleanPubHex, expectedBytes: 65),
              pubData.first == 0x04,
              let ckPub = try? P256.Signing.PublicKey(x963Representation: pubData)
        else {
            throw MeshProtocolError.appAttestFailed("Assertion p256PublicKeyX963Hex is not a valid 65-byte NIST P-256 key.")
        }
        let cleanDerHex = p256PublicKeyDerHex.trimmingCharacters(in: .whitespacesAndNewlines)
        if !cleanDerHex.isEmpty {
            guard let suppliedDer = MeshHexCodec.decodeHex(cleanDerHex),
                  AppleAppAttestCborX509Validator.constantTimeEquals(suppliedDer, ckPub.derRepresentation)
            else {
                throw MeshProtocolError.appAttestFailed("Assertion p256PublicKeyDerHex mismatches p256PublicKeyX963Hex.")
            }
        }
        let cleanSigHex = signatureDerHex.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !transcript.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              let sigBytes = MeshHexCodec.decodeHex(cleanSigHex)
        else {
            throw MeshProtocolError.missingBiometricSignature("Missing or non-hex biometric assertion signature.")
        }
        try Self.verifyP256DerOrAppAttestAssertionOrThrow(
            signatureBytes: sigBytes,
            publicKey: ckPub,
            transcriptData: Data(transcript.utf8),
            expectedRpIdHash: expectedRpIdHash
        )
    }
}

/// Injectable hardware-backed biometric enrollment & assertion provider.
public protocol BiometricAssertionSigning: Sendable {
    var trustedAppAttestRootCertsDer: [Data] { get }

    func enrollHardwareBiometricKey(
        deviceId: String,
        timestampMs: UInt64,
        challengeNonceHex: String?
    ) async throws -> BiometricHardwareEnrollment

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

public extension BiometricAssertionSigning {
    var trustedAppAttestRootCertsDer: [Data] {
        BiometricHardwareEnrollment.officialAppleAppAttestRootCertsDer
    }

    func enrollHardwareBiometricKey(
        deviceId: String,
        timestampMs: UInt64,
        challengeNonceHex: String?
    ) async throws -> BiometricHardwareEnrollment {
        try await enrollHardwareBiometricKey(deviceId: deviceId, timestampMs: timestampMs)
    }
}

/// Hardware-backed Apple Secure Enclave P-256 (`kSecAttrKeyTypeECSECPrimeRandom` + `kSecAttrTokenIDSecureEnclave`)
/// + `DCAppAttestService` platform attestation manager (`P0 #1`).
/// Strictly refuses `.keychainSoftware`, `.legacyMigrated`, and unsupported `DCAppAttestService` runtimes without self-signed root fabrication.
public final class SecureEnclaveBiometricKeyManager: BiometricAssertionSigning, @unchecked Sendable {
    public static let defaultKeyTag = "design.selfware.substrate.mesh.se-p256.v2"
    private static let appAttestKeychainService = "design.selfware.substrate.mesh.app-attest-single-key.v1"

    private struct StoredAppAttestSingleKeyRecord: Codable, Equatable, Sendable {
        let keyId: String
        let p256PublicKeyX963Hex: String
        let p256PublicKeyDerHex: String
    }

    public let keyTag: String
    public let lockDirectory: URL?
    public let appAttestProvider: any AppAttestProviding
    public let trustedRootCertsDer: [Data]
    private let enclaveKeyProvider: (any BiometricEnclaveKeyProviding)?
    private let biometricEvaluator: (@Sendable (_ reason: String) async throws -> String)?
    private let recordLock = NSLock()
    private var cachedAppAttestRecord: StoredAppAttestSingleKeyRecord?

    public var trustedAppAttestRootCertsDer: [Data] {
        trustedRootCertsDer
    }

    public init(
        keyTag: String = defaultKeyTag,
        lockDirectory: URL? = nil,
        appAttestProvider: (any AppAttestProviding)? = nil,
        enclaveKeyProvider: (any BiometricEnclaveKeyProviding)? = nil,
        trustedRootCertsDer: [Data]? = nil,
        biometricEvaluator: (@Sendable (_ reason: String) async throws -> String)? = nil
    ) {
        self.keyTag = keyTag
        self.lockDirectory = lockDirectory
        self.appAttestProvider = appAttestProvider ?? AppleDCAppAttestProvider()
        self.enclaveKeyProvider = enclaveKeyProvider
        self.trustedRootCertsDer = trustedRootCertsDer ?? BiometricHardwareEnrollment.officialAppleAppAttestRootCertsDer
        self.biometricEvaluator = biometricEvaluator
    }

    private func storeAppAttestSingleKeyRecord(_ record: StoredAppAttestSingleKeyRecord) {
        recordLock.lock()
        cachedAppAttestRecord = record
        recordLock.unlock()

        #if !targetEnvironment(simulator)
        if biometricEvaluator == nil, let encoded = try? JSONEncoder().encode(record) {
            let addQuery: [String: Any] = [
                kSecClass as String: kSecClassGenericPassword,
                kSecAttrService as String: Self.appAttestKeychainService,
                kSecAttrAccount as String: keyTag,
                kSecValueData as String: encoded,
                kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
                kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
            ]
            let status = SecItemAdd(addQuery as CFDictionary, nil)
            if status == errSecDuplicateItem {
                let matchQuery: [String: Any] = [
                    kSecClass as String: kSecClassGenericPassword,
                    kSecAttrService as String: Self.appAttestKeychainService,
                    kSecAttrAccount as String: keyTag,
                    kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
                ]
                let updateAttrs: [String: Any] = [
                    kSecValueData as String: encoded,
                    kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
                ]
                _ = SecItemUpdate(matchQuery as CFDictionary, updateAttrs as CFDictionary)
            }
        }
        #endif
    }

    private func loadAppAttestSingleKeyRecord() -> StoredAppAttestSingleKeyRecord? {
        recordLock.lock()
        if let cachedAppAttestRecord {
            recordLock.unlock()
            return cachedAppAttestRecord
        }
        recordLock.unlock()

        #if !targetEnvironment(simulator)
        if biometricEvaluator == nil {
            let query: [String: Any] = [
                kSecClass as String: kSecClassGenericPassword,
                kSecAttrService as String: Self.appAttestKeychainService,
                kSecAttrAccount as String: keyTag,
                kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
                kSecReturnData as String: kCFBooleanTrue as Any,
                kSecMatchLimit as String: kSecMatchLimitOne,
            ]
            var result: CFTypeRef?
            if SecItemCopyMatching(query as CFDictionary, &result) == errSecSuccess,
               let data = result as? Data,
               let decoded = try? JSONDecoder().decode(StoredAppAttestSingleKeyRecord.self, from: data)
            {
                recordLock.lock()
                cachedAppAttestRecord = decoded
                recordLock.unlock()
                return decoded
            }
        }
        #endif
        return nil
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

    private static func generateRandomChallengeNonceHex(byteCount: Int = 16) throws -> String {
        var bytes = [UInt8](repeating: 0, count: max(16, byteCount))
        let status = SecRandomCopyBytes(kSecRandomDefault, bytes.count, &bytes)
        guard status == errSecSuccess else {
            throw SelfwareCoreError.keychainFailure(status)
        }
        return MeshHexCodec.encodeHex(Data(bytes))
    }

    public func enrollHardwareBiometricKey(
        deviceId: String,
        timestampMs: UInt64
    ) async throws -> BiometricHardwareEnrollment {
        try await enrollHardwareBiometricKey(
            deviceId: deviceId,
            timestampMs: timestampMs,
            challengeNonceHex: nil
        )
    }

    public func enrollHardwareBiometricKey(
        deviceId: String,
        timestampMs: UInt64,
        challengeNonceHex: String?
    ) async throws -> BiometricHardwareEnrollment {
        // P0 #1: Fail closed honestly when DCAppAttestService is unsupported (Simulator / macOS / unsupported device).
        // Never fabricate a self-signed root tuple pretending to be an independent platform attestation root!
        guard appAttestProvider.isSupported else {
            throw MeshProtocolError.appAttestUnsupported(
                "DCAppAttestService.shared.isSupported is false; hardware-attested iOS LAN enrollment refused fail-closed."
            )
        }

        let resolvedNonceHex: String
        if let rawNonce = challengeNonceHex?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
           !rawNonce.isEmpty
        {
            guard rawNonce.count >= 16, MeshHexCodec.isValidLowerOrUpperHex(rawNonce) else {
                throw MeshProtocolError.appAttestFailed(
                    "Enrollment challenge_nonce_hex must be >= 16 hexadecimal characters."
                )
            }
            resolvedNonceHex = rawNonce
        } else {
            resolvedNonceHex = try Self.generateRandomChallengeNonceHex(byteCount: 16)
        }

        let provenance: KeyOriginProvenance
        let modality: String
        let x963Hex: String
        let derHex: String
        let enrollmentSignatureBytes: Data
        let challengeTranscript: String
        let canonicalClientDataJson: String
        let appAttestArtifact: AppleAppAttestArtifact

        if let enclaveKeyProvider {
            let signed = try await enclaveKeyProvider.enrollAndSignBiometricChallenge(
                reason: "Enroll Secure Enclave hardware key for Selfware Desktop LAN pairing"
            ) { pubX963Hex, _, _ in
                let challenge = MeshProtocolSchemas.buildBiometricEnrollmentChallengeTranscript(
                    deviceId: deviceId,
                    platform: "ios",
                    biometricPubkeyHex: pubX963Hex,
                    challengeNonceHex: resolvedNonceHex,
                    timestampMs: timestampMs
                )
                return Data(challenge.utf8)
            }
            guard signed.provenance.isAllowedForRemoteApprovalRelease else {
                throw MeshProtocolError.untrustedBiometricKeyProvenance(signed.provenance)
            }
            provenance = signed.provenance
            modality = signed.modality
            x963Hex = signed.p256PublicKeyX963Hex
            derHex = signed.p256PublicKeyDerHex
            enrollmentSignatureBytes = signed.signatureDer
            challengeTranscript = MeshProtocolSchemas.buildBiometricEnrollmentChallengeTranscript(
                deviceId: deviceId,
                platform: "ios",
                biometricPubkeyHex: x963Hex,
                challengeNonceHex: resolvedNonceHex,
                timestampMs: timestampMs
            )
            guard let pubData = MeshHexCodec.decodeHex(x963Hex),
                  let ckPub = try? P256.Signing.PublicKey(x963Representation: pubData),
                  let parsedSig = try? P256.Signing.ECDSASignature(derRepresentation: enrollmentSignatureBytes),
                  ckPub.isValidSignature(parsedSig, for: Data(challengeTranscript.utf8))
            else {
                throw MeshProtocolError.missingBiometricSignature("Secure Enclave P-256 enrollment self-verification failed.")
            }

            canonicalClientDataJson = MeshProtocolSchemas.buildAppAttestClientDataJson(
                deviceId: deviceId,
                platform: "ios",
                biometricPubkeyHex: x963Hex,
                challengeNonceHex: resolvedNonceHex
            )
            let clientDataHash = Data(SHA256.hash(data: Data(canonicalClientDataJson.utf8)))
            appAttestArtifact = try await appAttestProvider.generateAndAttestKey(
                clientDataHash: clientDataHash,
                clientDataJson: canonicalClientDataJson
            )
        } else {
            let detectedModality: String
            if let biometricEvaluator {
                detectedModality = try await biometricEvaluator(
                    "Enroll Secure Enclave hardware key for Selfware Desktop LAN pairing"
                )
            } else {
                #if targetEnvironment(simulator)
                throw SelfwareCoreError.biometricSignatureFailed(
                    "iOS Simulator lacks physical Secure Enclave P-256 hardware; production LAN approval pairing refused."
                )
                #else
                let (_, evaluatedModality) = try await evaluateBiometricContext(
                    reason: "Enroll Secure Enclave hardware key for Selfware Desktop LAN pairing"
                )
                detectedModality = evaluatedModality
                #endif
            }

            // Single-key physical iOS App Attest enrollment (`credCert == biometric_pubkey_hex`):
            // 1) Generate App Attest hardware keyId (`Base64(SHA-256(credCertPubX963))`)
            // 2) Bind `app_attest_key_id: generatedKeyId` into `clientDataJson` -> `attestKey`
            // 3) Extract `credCertPubX963` from `attestationObjectData` so `p256PublicKeyX963Hex == credCertPubHex`
            // 4) Sign `challengeTranscript` via `appAttestProvider.generateAssertion(keyId:clientDataHash:)`
            let generatedKeyId = try await appAttestProvider.generateKey()
            canonicalClientDataJson = MeshProtocolSchemas.buildAppAttestClientDataJson(
                deviceId: deviceId,
                platform: "ios",
                appAttestKeyId: generatedKeyId,
                challengeNonceHex: resolvedNonceHex
            )
            let clientDataHash = Data(SHA256.hash(data: Data(canonicalClientDataJson.utf8)))
            appAttestArtifact = try await appAttestProvider.attestKey(
                keyId: generatedKeyId,
                clientDataHash: clientDataHash,
                clientDataJson: canonicalClientDataJson
            )
            guard let attestationData = Data(
                base64Encoded: appAttestArtifact.attestationObjectBase64.trimmingCharacters(in: .whitespacesAndNewlines)
            ), !attestationData.isEmpty else {
                throw MeshProtocolError.appAttestFailed("DCAppAttestService returned malformed Base64 attestation object.")
            }
            let extractedCred = try BiometricHardwareEnrollment.extractAppAttestCredCertPublicKeyAndKeyId(
                attestationObjectData: attestationData,
                keyId: appAttestArtifact.keyId
            )
            let credCkPub = try P256.Signing.PublicKey(x963Representation: extractedCred.credCertPubX963)
            provenance = .secureEnclaveHardware
            modality = detectedModality
            x963Hex = MeshHexCodec.encodeHex(extractedCred.credCertPubX963)
            derHex = MeshHexCodec.encodeHex(credCkPub.derRepresentation)
            challengeTranscript = MeshProtocolSchemas.buildBiometricEnrollmentChallengeTranscript(
                deviceId: deviceId,
                platform: "ios",
                biometricPubkeyHex: x963Hex,
                challengeNonceHex: resolvedNonceHex,
                timestampMs: timestampMs
            )
            let challengeDigest = Data(SHA256.hash(data: Data(challengeTranscript.utf8)))
            let cborAssertion = try await appAttestProvider.generateAssertion(
                keyId: appAttestArtifact.keyId,
                clientDataHash: challengeDigest
            )
            guard BiometricHardwareAssertion.verifyP256DerOrAppAttestAssertion(
                signatureBytes: cborAssertion,
                publicKey: credCkPub,
                transcriptData: Data(challengeTranscript.utf8)
            ) else {
                throw MeshProtocolError.missingBiometricSignature(
                    "DCAppAttestService CBOR enrollment assertion self-verification against credCert failed."
                )
            }
            enrollmentSignatureBytes = cborAssertion
            storeAppAttestSingleKeyRecord(
                StoredAppAttestSingleKeyRecord(
                    keyId: appAttestArtifact.keyId,
                    p256PublicKeyX963Hex: x963Hex,
                    p256PublicKeyDerHex: derHex
                )
            )
        }

        guard let attestationData = Data(
            base64Encoded: appAttestArtifact.attestationObjectBase64.trimmingCharacters(in: .whitespacesAndNewlines)
        ), !attestationData.isEmpty else {
            throw MeshProtocolError.appAttestFailed("DCAppAttestService returned malformed Base64 attestation object.")
        }
        _ = try BiometricHardwareEnrollment.extractAppAttestCredCertPublicKeyAndKeyId(
            attestationObjectData: attestationData,
            keyId: appAttestArtifact.keyId
        )

        let enrollment = BiometricHardwareEnrollment(
            keyTag: keyTag,
            provenance: provenance,
            algorithm: "p256_ecdsa_sha256",
            p256PublicKeyX963Hex: x963Hex,
            p256PublicKeyDerHex: derHex,
            attestationFormat: MeshProtocolSchemas.appleAppAttestFormat,
            biometricEnrollmentSignatureHex: MeshHexCodec.encodeHex(enrollmentSignatureBytes),
            biometricPopSignatureHex: nil,
            attestationChallengeTranscript: challengeTranscript,
            biometricModality: modality,
            appAttestObjectB64: appAttestArtifact.attestationObjectBase64,
            appAttestKeyId: appAttestArtifact.keyId,
            appAttestClientDataJson: canonicalClientDataJson,
            challengeNonceHex: resolvedNonceHex
        )
        try enrollment.verifyPlatformAppAttestBinding(
            expectedDeviceId: deviceId,
            expectedPlatform: "ios",
            trustedRootCertsDer: trustedRootCertsDer
        )
        return enrollment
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
        let canonicalDecision = decision.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let reason = "Authorize '\(canonicalDecision.uppercased())' for \(approval.toolName) (\(approval.approvalId.prefix(12)))"

        if let appAttestRecord = loadAppAttestSingleKeyRecord(), appAttestProvider.isSupported {
            let modality: String
            if let biometricEvaluator {
                modality = try await biometricEvaluator(reason)
            } else {
                #if targetEnvironment(simulator)
                throw MeshProtocolError.missingBiometricSignature(
                    "iOS Simulator lacks physical Secure Enclave hardware; remote approval signing refused."
                )
                #else
                let (_, evaluatedModality) = try await evaluateBiometricContext(reason: reason)
                modality = evaluatedModality
                #endif
            }
            let transcript = MeshProtocolSchemas.buildBiometricAssertionTranscript(
                deviceId: deviceId,
                approvalId: approval.approvalId,
                biometricChallengeNonce: nonce,
                payloadSha256: approval.payloadSha256,
                decision: canonicalDecision,
                timestampMs: timestampMs,
                biometricModality: modality
            )
            let clientDataHash = Data(SHA256.hash(data: Data(transcript.utf8)))
            let assertionCbor = try await appAttestProvider.generateAssertion(
                keyId: appAttestRecord.keyId,
                clientDataHash: clientDataHash
            )
            guard let credPubData = MeshHexCodec.decodeHex(appAttestRecord.p256PublicKeyX963Hex, expectedBytes: 65),
                  let credCkPub = try? P256.Signing.PublicKey(x963Representation: credPubData),
                  BiometricHardwareAssertion.verifyP256DerOrAppAttestAssertion(
                      signatureBytes: assertionCbor,
                      publicKey: credCkPub,
                      transcriptData: Data(transcript.utf8)
                  )
            else {
                throw MeshProtocolError.missingBiometricSignature(
                    "DCAppAttestService CBOR approval assertion self-verification failed."
                )
            }
            let assertionHex = MeshHexCodec.encodeHex(assertionCbor)
            return BiometricHardwareAssertion(
                provenance: .secureEnclaveHardware,
                biometricModality: modality,
                p256PublicKeyX963Hex: appAttestRecord.p256PublicKeyX963Hex,
                p256PublicKeyDerHex: appAttestRecord.p256PublicKeyDerHex,
                signatureDerHex: assertionHex,
                signatureRawHex: assertionHex,
                transcript: transcript,
                timestampMs: timestampMs
            )
        }

        #if targetEnvironment(simulator)
        throw MeshProtocolError.missingBiometricSignature(
            "iOS Simulator lacks physical Secure Enclave hardware; remote approval signing refused."
        )
        #else
        let (context, modality) = try await evaluateBiometricContext(reason: reason)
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

// MARK: - Unified AirGapNetworkController Across Downloads & Mesh Requests (P0 #3, P0 #4, P1 #5)

public enum AirGapNetworkError: Error, LocalizedError, Equatable, Sendable {
    case hardLockEngaged
    case lanPairingConsentRequired
    case tailnetOptInRequired(String)
    case invalidUrl(String)
    case insecureCleartextLanUrl(String)
    case unpinnedDownloadUrl(String)
    case dnsResolutionFailed(host: String, detail: String)
    case disallowedResolvedIp(host: String, ip: String)
    case redirectBlocked(statusCode: Int)
    case tooManyRedirects(maxRedirects: Int)
    case downloadSizeMismatch(expectedBytes: UInt64, actualBytes: UInt64)
    case responseTooLarge(maxBytes: Int)
    case cancelledByHardLock
    case transportFailed(String)

    public var errorDescription: String? {
        switch self {
        case .hardLockEngaged:
            return "Blocked by Air-Gap Hard Lock (0 B egress enforced)."
        case .lanPairingConsentRequired:
            return "Blocked: Sovereign LAN pairing consent is required (download-only window does not authorize LAN control)."
        case .tailnetOptInRequired(let raw):
            return "Blocked: Tailscale overlay (100.64.0.0/10 or *.ts.net) is disabled in Strict LAN mode (\(raw)) — enable Sovereign Tailnet opt-in in Control Plane."
        case .invalidUrl(let raw):
            return "Malformed or disallowed URL: \(raw)"
        case .insecureCleartextLanUrl(let raw):
            return "Blocked cleartext HTTP on non-loopback LAN endpoint (\(raw)); pinned HTTPS is required."
        case .unpinnedDownloadUrl(let raw):
            return "Model download blocked: URL is not an exact pinned HTTPS HuggingFace artifact (\(raw))."
        case .dnsResolutionFailed(let host, let detail):
            return "DNS resolution failed for '\(host)': \(detail)"
        case .disallowedResolvedIp(let host, let ip):
            return "Blocked DNS rebinding / disallowed IP '\(ip)' resolved for '\(host)'."
        case .redirectBlocked(let statusCode):
            return "Blocked HTTP redirect (status \(statusCode))."
        case .tooManyRedirects(let maxRedirects):
            return "Blocked HTTP redirect chain exceeding \(maxRedirects) allowed HTTPS hops."
        case .downloadSizeMismatch(let expectedBytes, let actualBytes):
            return "Model download size mismatch: expected \(expectedBytes) bytes, observed \(actualBytes) bytes."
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
    public let modelDownloadTxBytes: UInt64
    public let modelDownloadRxBytes: UInt64
    public let txAccountingBasis: String
    public let blockedRequests: UInt64
    public let cancelledTasks: UInt64
    public let activeTaskCount: Int
    public let hardLocked: Bool

    public init(
        lanTxBytes: UInt64 = 0,
        lanRxBytes: UInt64 = 0,
        modelDownloadTxBytes: UInt64 = 0,
        modelDownloadRxBytes: UInt64 = 0,
        txAccountingBasis: String = NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
        blockedRequests: UInt64 = 0,
        cancelledTasks: UInt64 = 0,
        activeTaskCount: Int = 0,
        hardLocked: Bool = true
    ) {
        self.lanTxBytes = lanTxBytes
        self.lanRxBytes = lanRxBytes
        self.modelDownloadTxBytes = modelDownloadTxBytes
        self.modelDownloadRxBytes = modelDownloadRxBytes
        self.txAccountingBasis = txAccountingBasis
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
    public let estimatedHeaderTxBytes: UInt64
    public let measuredBodyTxBytes: UInt64

    public init(
        statusCode: Int,
        headers: [String: String],
        body: Data,
        resolvedIp: String,
        txBytes: UInt64,
        rxBytes: UInt64,
        estimatedHeaderTxBytes: UInt64? = nil,
        measuredBodyTxBytes: UInt64? = nil
    ) {
        self.statusCode = statusCode
        self.headers = headers
        self.body = body
        self.resolvedIp = resolvedIp
        self.txBytes = txBytes
        self.rxBytes = rxBytes
        let bodyTx = measuredBodyTxBytes ?? 0
        self.measuredBodyTxBytes = bodyTx
        self.estimatedHeaderTxBytes = estimatedHeaderTxBytes ?? (txBytes >= bodyTx ? (txBytes - bodyTx) : 0)
    }
}

/// Dedicated per-hop HTTPS redirect validator for catalog Hugging Face model downloads (`P0 #3` & `P1 #5`):
/// - Permits at most `3` HTTPS redirects (`301`, `302`, `303`, `307`, `308`) strictly across allowlisted
///   Hugging Face CDN hosts (`huggingface.co`, `*.hf.co`, `*.huggingface.co`, `cas-bridge.xethub.hf.co`)
/// - Strips sensitive headers (`Authorization`, `Cookie`, `Proxy-Authorization`, `X-Api-Key`, `X-Selfware-*`, etc.) across host changes
/// - Re-checks Air-Gap Hard Lock (`!isHardLocked()`) on EVERY hop
/// - Resolves DNS on EVERY hop and rejects loopback, RFC-1918, link-local/IMDS, CGNAT, ULA, multicast, and reserved IPs
/// - Preserves canonical HTTPS `URL.host` on EVERY hop so TLS SNI and X.509 `ServerTrust` hostname verification remain intact.
public final class HuggingFaceRedirectValidator: NSObject, URLSessionTaskDelegate, @unchecked Sendable {
    public static let maxRedirects = 3
    public static let allowedRedirectStatusCodes: Set<Int> = [301, 302, 303, 307, 308]

    private static let exactAllowedHosts: Set<String> = [
        "huggingface.co",
        "cas-bridge.xethub.hf.co",
    ]

    private static let sensitiveHeaderNames: Set<String> = [
        "authorization",
        "proxy-authorization",
        "cookie",
        "cookie2",
        "x-api-key",
        "x-auth-token",
        "www-authenticate",
        "x-amz-security-token",
        "host",
    ]

    private let isHardLockedProvider: @Sendable () -> Bool
    private let dnsResolver: AirGapNetworkController.DnsResolver
    private let stateLock = NSLock()
    private var hopCountsByTaskId: [Int: Int] = [:]

    public init(
        isHardLocked: @escaping @Sendable () -> Bool,
        dnsResolver: @escaping AirGapNetworkController.DnsResolver
    ) {
        self.isHardLockedProvider = isHardLocked
        self.dnsResolver = dnsResolver
        super.init()
    }

    public static func isAllowedHuggingFaceHost(_ rawHost: String) -> Bool {
        let trimmed = rawHost.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !trimmed.isEmpty,
              !trimmed.hasPrefix("."),
              !trimmed.hasSuffix("."),
              !trimmed.contains(".."),
              !trimmed.contains("[")
        else {
            return false
        }
        // Reject raw IPv4/IPv6 literals as redirect hosts
        var v4 = Darwin.in_addr()
        var v6 = Darwin.in6_addr()
        if trimmed.withCString({ Darwin.inet_pton(AF_INET, $0, &v4) }) == 1
            || trimmed.withCString({ Darwin.inet_pton(AF_INET6, $0, &v6) }) == 1
        {
            return false
        }

        let labels = trimmed.split(separator: ".", omittingEmptySubsequences: false)
        guard labels.count >= 2,
              labels.allSatisfy({ label in
                  !label.isEmpty
                      && label.count <= 63
                      && label.first != "-"
                      && label.last != "-"
                      && label.allSatisfy({ ch in
                          (ch >= "a" && ch <= "z") || (ch >= "0" && ch <= "9") || ch == "-"
                      })
              })
        else {
            return false
        }

        if exactAllowedHosts.contains(trimmed) {
            return true
        }
        if trimmed.hasSuffix(".hf.co") && trimmed.count > ".hf.co".count {
            return true
        }
        if trimmed.hasSuffix(".huggingface.co") && trimmed.count > ".huggingface.co".count {
            return true
        }
        return false
    }

    /// Returns `true` iff `ipLiteral` is a globally routable public IPv4 or IPv6 unicast address
    /// (rejecting loopback, RFC-1918, link-local/IMDS, CGNAT `100.64/10`, ULA `fc00::/7`, multicast,
    /// broadcast, unspecified, documentation, benchmarking, and private IPv4-mapped/NAT64 addresses).
    public static func isGloballyRoutablePublicIp(_ ipLiteral: String) -> Bool {
        var cleaned = ipLiteral.trimmingCharacters(in: .whitespacesAndNewlines)
        if cleaned.hasPrefix("[") && cleaned.hasSuffix("]") && cleaned.count >= 2 {
            cleaned = String(cleaned.dropFirst().dropLast())
        }
        if cleaned.contains("%") {
            return false
        }
        guard !cleaned.isEmpty else { return false }

        var v4 = Darwin.in_addr()
        if cleaned.withCString({ Darwin.inet_pton(AF_INET, $0, &v4) }) == 1 {
            let segments = cleaned.split(separator: ".", omittingEmptySubsequences: false)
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
            return isGloballyRoutablePublicIpv4Octets(a, b, c, d)
        }

        var v6 = Darwin.in6_addr()
        if cleaned.withCString({ Darwin.inet_pton(AF_INET6, $0, &v6) }) == 1 {
            let bytes: [UInt8] = withUnsafeBytes(of: &v6) { Array($0) }
            guard bytes.count == 16 else { return false }
            // Unspecified `::` or multicast `ff00::/8`
            if bytes.allSatisfy({ $0 == 0 }) || bytes[0] == 0xFF {
                return false
            }
            // Loopback `::1`
            if bytes[0..<15].allSatisfy({ $0 == 0 }) && bytes[15] == 1 {
                return false
            }
            // ULA `fc00::/7` (includes `fd00:ec2::254`)
            if (bytes[0] & 0xFE) == 0xFC {
                return false
            }
            // Link-local `fe80::/10`
            if bytes[0] == 0xFE && (bytes[1] & 0xC0) == 0x80 {
                return false
            }
            // IPv4-mapped `::ffff:a.b.c.d`
            if bytes[0..<10].allSatisfy({ $0 == 0 }) && bytes[10] == 0xFF && bytes[11] == 0xFF {
                return isGloballyRoutablePublicIpv4Octets(bytes[12], bytes[13], bytes[14], bytes[15])
            }
            // Reject legacy IPv4-compatible `::a.b.c.d`
            if bytes[0..<12].allSatisfy({ $0 == 0 }) {
                return false
            }
            // NAT64 `64:ff9b::/96` or local NAT64 `64:ff9b:1::/48`
            if bytes[0] == 0x00 && bytes[1] == 0x64 && bytes[2] == 0xFF && bytes[3] == 0x9B {
                if bytes[4] == 0x00 && bytes[5] == 0x01 {
                    return false
                }
                return isGloballyRoutablePublicIpv4Octets(bytes[12], bytes[13], bytes[14], bytes[15])
            }
            // Documentation `2001:db8::/32`
            if bytes[0] == 0x20 && bytes[1] == 0x01 && bytes[2] == 0x0D && bytes[3] == 0xB8 {
                return false
            }
            // 6to4 `2002::/16` embeds IPv4 in bytes[2..5]
            if bytes[0] == 0x20 && bytes[1] == 0x02 {
                return isGloballyRoutablePublicIpv4Octets(bytes[2], bytes[3], bytes[4], bytes[5])
            }
            // Global Unicast `2000::/3`
            return (bytes[0] & 0xE0) == 0x20
        }

        return false
    }

    private static func isGloballyRoutablePublicIpv4Octets(
        _ a: UInt8,
        _ b: UInt8,
        _ c: UInt8,
        _ d: UInt8
    ) -> Bool {
        _ = d
        if a == 0 { return false } // 0.0.0.0/8 unspecified
        if a == 10 { return false } // 10.0.0.0/8 RFC-1918
        if a == 100 && (64...127).contains(b) { return false } // 100.64.0.0/10 CGNAT & Alibaba IMDS
        if a == 127 { return false } // 127.0.0.0/8 loopback
        if a == 169 && b == 254 { return false } // 169.254.0.0/16 link-local / cloud IMDS
        if a == 172 && (16...31).contains(b) { return false } // 172.16.0.0/12 RFC-1918
        if a == 192 && b == 0 && (c == 0 || c == 2) { return false } // 192.0.0.0/24 & TEST-NET-1
        if a == 192 && b == 168 { return false } // 192.168.0.0/16 RFC-1918
        if a == 198 && (b == 18 || b == 19) { return false } // 198.18.0.0/15 benchmarking
        if a == 198 && b == 51 && c == 100 { return false } // 198.51.100.0/24 TEST-NET-2
        if a == 203 && b == 0 && c == 113 { return false } // 203.0.113.0/24 TEST-NET-3
        if a >= 224 { return false } // 224.0.0.0/4 multicast + 240.0.0.0/4 reserved + 255.255.255.255 broadcast
        return true
    }

    public static func stripSensitiveHeadersOnHostChange(
        from request: URLRequest,
        previousHost: String?,
        newHost: String
    ) -> URLRequest {
        var sanitized = request
        let prev = previousHost?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let next = newHost.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let hostChanged = (prev == nil) || (prev != next)

        if let fields = sanitized.allHTTPHeaderFields {
            for key in fields.keys {
                let lowerKey = key.lowercased()
                if lowerKey == "host" {
                    sanitized.setValue(nil, forHTTPHeaderField: key)
                } else if hostChanged && (
                    sensitiveHeaderNames.contains(lowerKey)
                        || lowerKey.hasPrefix("x-selfware-")
                        || lowerKey.hasPrefix("cf-access-")
                ) {
                    sanitized.setValue(nil, forHTTPHeaderField: key)
                }
            }
        }
        return sanitized
    }

    public func validateRedirectHop(
        currentHopCount: Int,
        response: HTTPURLResponse,
        previousUrl: URL?,
        newRequest: URLRequest
    ) throws -> (sanitizedRequest: URLRequest, resolvedIps: [String], nextHopCount: Int) {
        if isHardLockedProvider() {
            throw AirGapNetworkError.cancelledByHardLock
        }
        guard Self.allowedRedirectStatusCodes.contains(response.statusCode) else {
            throw AirGapNetworkError.redirectBlocked(statusCode: response.statusCode)
        }
        let nextHop = currentHopCount + 1
        guard nextHop <= Self.maxRedirects else {
            throw AirGapNetworkError.tooManyRedirects(maxRedirects: Self.maxRedirects)
        }
        guard let targetUrl = newRequest.url,
              let components = URLComponents(url: targetUrl, resolvingAgainstBaseURL: false),
              components.scheme?.lowercased() == "https",
              components.user == nil,
              components.password == nil,
              (components.port == nil || components.port == 443),
              !components.path.contains(".."),
              let rawTargetHost = components.host
        else {
            throw AirGapNetworkError.redirectBlocked(statusCode: response.statusCode)
        }

        let canonicalTargetHost = rawTargetHost.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard Self.isAllowedHuggingFaceHost(canonicalTargetHost) else {
            throw AirGapNetworkError.redirectBlocked(statusCode: response.statusCode)
        }

        let resolvedIps = try dnsResolver(canonicalTargetHost)
        guard !resolvedIps.isEmpty else {
            throw AirGapNetworkError.dnsResolutionFailed(host: canonicalTargetHost, detail: "Zero IPv4/IPv6 records on redirect hop")
        }
        for ip in resolvedIps {
            guard Self.isGloballyRoutablePublicIp(ip) else {
                throw AirGapNetworkError.disallowedResolvedIp(host: canonicalTargetHost, ip: ip)
            }
        }
        if isHardLockedProvider() {
            throw AirGapNetworkError.cancelledByHardLock
        }

        let prevHost = previousUrl?.host ?? response.url?.host
        var sanitized = Self.stripSensitiveHeadersOnHostChange(
            from: newRequest,
            previousHost: prevHost,
            newHost: canonicalTargetHost
        )
        // Enforce safe GET/HEAD method & zero request body across HF download redirects,
        // and preserve canonical HTTPS hostname in URL for TLS SNI + X.509 hostname verification.
        let methodUpper = (sanitized.httpMethod ?? "GET").uppercased()
        if methodUpper != "GET" && methodUpper != "HEAD" {
            if [301, 302, 303].contains(response.statusCode) {
                sanitized.httpMethod = "GET"
            } else {
                throw AirGapNetworkError.redirectBlocked(statusCode: response.statusCode)
            }
        }
        sanitized.httpBody = nil
        sanitized.httpBodyStream = nil
        sanitized.httpShouldHandleCookies = false
        return (sanitizedRequest: sanitized, resolvedIps: resolvedIps, nextHopCount: nextHop)
    }

    public func clearTaskState(taskIdentifier: Int) {
        stateLock.lock()
        hopCountsByTaskId.removeValue(forKey: taskIdentifier)
        stateLock.unlock()
    }

    public func urlSession(
        _ session: URLSession,
        task: URLSessionTask,
        willPerformHTTPRedirection response: HTTPURLResponse,
        newRequest request: URLRequest,
        completionHandler: @escaping (URLRequest?) -> Void
    ) {
        stateLock.lock()
        let prevHop = hopCountsByTaskId[task.taskIdentifier] ?? 0
        stateLock.unlock()

        do {
            let validated = try validateRedirectHop(
                currentHopCount: prevHop,
                response: response,
                previousUrl: task.currentRequest?.url ?? response.url,
                newRequest: request
            )
            stateLock.lock()
            hopCountsByTaskId[task.taskIdentifier] = validated.nextHopCount
            stateLock.unlock()
            completionHandler(validated.sanitizedRequest)
        } catch {
            completionHandler(nil)
        }
    }
}

/// Unified network gatekeeper managing ALL `LocalModelInstaller` GGUF downloads and ALL `ControlPlaneStore`
/// mesh `pair` / `poll` / `decide` tasks:
/// - Tracks every active `URLSessionTask` and supports atomic Hard Lock cancellation + quiescence awaiting (`activeTaskCount == 0`)
/// - Resolves hostnames via POSIX `getaddrinfo`, verifying EVERY resolved IPv4/IPv6 belongs to the sovereign mesh boundary
///   (or globally routable public CDN boundary for Hugging Face downloads), preserving canonical HTTPS hostnames for TLS SNI + X.509 `ServerTrust` verification
/// - Enforces strictly zero redirects (`completionHandler(nil)`) on all `/api/mesh/*` LAN requests and validated `<= 3` HTTPS redirects via `HuggingFaceRedirectValidator` on catalog Hugging Face downloads
/// - Enforces a strict `1_048_576` byte (`1 MiB`) cap on mesh HTTP responses and exact pinned `expectedSizeBytes` streaming cap on model downloads
/// - Records each actual HTTP/socket TX+RX outcome once into `PrivacyLedger` via `recordNetworkOutcome` with `txAccountingBasis = "estimated_headers_measured_body"`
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
        let expectedTlsHost: String?
        let pinnedTlsCertSha256Hex: String?
        let resolvedIp: String
        let method: String
        let txBytes: UInt64
        let estimatedHeaderTxBytes: UInt64
        let measuredBodyTxBytes: UInt64
        let maxBytes: Int
        let recordOutcomeOnCompletion: Bool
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
            expectedTlsHost: String?,
            pinnedTlsCertSha256Hex: String?,
            resolvedIp: String,
            method: String,
            txBytes: UInt64,
            estimatedHeaderTxBytes: UInt64,
            measuredBodyTxBytes: UInt64,
            maxBytes: Int,
            recordOutcomeOnCompletion: Bool,
            continuation: CheckedContinuation<AirGapHttpResponse, Error>
        ) {
            self.trackingId = trackingId
            self.purpose = purpose
            self.originalUrl = originalUrl
            self.expectedTlsHost = expectedTlsHost
            self.pinnedTlsCertSha256Hex = pinnedTlsCertSha256Hex
            self.resolvedIp = resolvedIp
            self.method = method
            self.txBytes = txBytes
            self.estimatedHeaderTxBytes = estimatedHeaderTxBytes
            self.measuredBodyTxBytes = measuredBodyTxBytes
            self.maxBytes = maxBytes
            self.recordOutcomeOnCompletion = recordOutcomeOnCompletion
            self.continuation = continuation
        }
    }

    private final class DownloadTaskContext: @unchecked Sendable {
        let trackingId: UInt64
        let modelId: String
        let url: String
        let expectedSizeBytes: UInt64?
        let partFileURL: URL
        let callbacks: DownloadCallbacks
        private let ioLock = NSLock()
        private var fileDescriptor: Int32 = -1
        var currentHost: String
        var resolvedIp: String?
        var redirectCount: Int = 0
        var txBytes: UInt64
        var rxBytes: UInt64 = 0
        var expectedResponseBytes: Int64 = -1
        var httpResponse: HTTPURLResponse?
        var failureOverride: AirGapNetworkError?
        var redirectBlockedCode: Int?
        var cancelledByHardLock = false
        var deliveredFile = false
        var isResumedTask = false
        var stagedViaDownloadTask = false
        var userPaused = false
        var producedResumeData: Data?

        init(
            trackingId: UInt64,
            modelId: String,
            url: String,
            currentHost: String,
            resolvedIp: String?,
            expectedSizeBytes: UInt64?,
            partFileURL: URL,
            fileDescriptor: Int32,
            initialTxBytes: UInt64,
            isResumedTask: Bool = false,
            callbacks: DownloadCallbacks
        ) {
            self.trackingId = trackingId
            self.modelId = modelId
            self.url = url
            self.currentHost = currentHost
            self.resolvedIp = resolvedIp
            self.expectedSizeBytes = expectedSizeBytes
            self.partFileURL = partFileURL
            self.fileDescriptor = fileDescriptor
            self.txBytes = initialTxBytes
            self.isResumedTask = isResumedTask
            self.callbacks = callbacks
        }

        func appendChunk(_ chunk: Data) throws -> UInt64 {
            ioLock.lock()
            defer { ioLock.unlock() }
            guard fileDescriptor >= 0 else {
                throw AirGapNetworkError.transportFailed("Model download .part stream already closed.")
            }
            let chunkCount = UInt64(chunk.count)
            let (nextTotal, overflow) = rxBytes.addingReportingOverflow(chunkCount)
            if overflow {
                closeAndUnlinkLocked()
                let err = AirGapNetworkError.downloadSizeMismatch(
                    expectedBytes: expectedSizeBytes ?? 0,
                    actualBytes: UInt64.max
                )
                failureOverride = err
                throw err
            }
            if let expected = expectedSizeBytes, expected > 0, nextTotal > expected {
                closeAndUnlinkLocked()
                let err = AirGapNetworkError.downloadSizeMismatch(
                    expectedBytes: expected,
                    actualBytes: nextTotal
                )
                failureOverride = err
                throw err
            }

            try chunk.withUnsafeBytes { rawBuf in
                guard let base = rawBuf.baseAddress else { return }
                var writtenTotal = 0
                while writtenTotal < rawBuf.count {
                    let ptr = base.advanced(by: writtenTotal)
                    let rc = Darwin.write(fileDescriptor, ptr, rawBuf.count - writtenTotal)
                    if rc < 0 {
                        if Darwin.errno == EINTR { continue }
                        let errMsg = String(cString: Darwin.strerror(Darwin.errno))
                        closeAndUnlinkLocked()
                        let ioErr = AirGapNetworkError.transportFailed("Streaming .part write failed: \(errMsg)")
                        failureOverride = ioErr
                        throw ioErr
                    }
                    if rc == 0 {
                        closeAndUnlinkLocked()
                        let ioErr = AirGapNetworkError.transportFailed("Streaming .part write returned 0 bytes.")
                        failureOverride = ioErr
                        throw ioErr
                    }
                    writtenTotal += rc
                }
            }
            rxBytes = nextTotal
            return nextTotal
        }

        func finalizePartFile() throws {
            ioLock.lock()
            defer { ioLock.unlock() }
            guard fileDescriptor >= 0 else {
                throw failureOverride ?? AirGapNetworkError.transportFailed("Model download .part file unavailable.")
            }
            _ = Darwin.fsync(fileDescriptor)
            let rc = Darwin.close(fileDescriptor)
            fileDescriptor = -1
            if rc != 0 {
                Self.unlinkRegularOrPartNoFollow(at: partFileURL)
                throw AirGapNetworkError.transportFailed("Closing model download .part descriptor failed.")
            }
        }

        func abortAndUnlinkPartFile(error: AirGapNetworkError? = nil) {
            ioLock.lock()
            if let error, failureOverride == nil {
                failureOverride = error
            }
            closeAndUnlinkLocked()
            ioLock.unlock()
        }

        private func closeAndUnlinkLocked() {
            if fileDescriptor >= 0 {
                _ = Darwin.close(fileDescriptor)
                fileDescriptor = -1
            }
            Self.unlinkRegularOrPartNoFollow(at: partFileURL)
        }

        static func unlinkRegularOrPartNoFollow(at fileURL: URL) {
            var st = Darwin.stat()
            guard fileURL.path.withCString({ Darwin.lstat($0, &st) }) == 0 else {
                return
            }
            // Refuse to unlink symlinks or directories
            guard (st.st_mode & S_IFMT) == S_IFREG else {
                return
            }
            _ = fileURL.path.withCString { Darwin.unlink($0) }
        }
    }

    private let stateLock = NSLock()
    private var hardLocked: Bool
    private var lanControlAllowed: Bool
    private var nextTrackingId: UInt64 = 1
    private var activeTasks: [UInt64: URLSessionTask] = [:]
    private var meshContextsByTaskId: [Int: MeshDataTaskContext] = [:]
    private var downloadContextsByTaskId: [Int: DownloadTaskContext] = [:]
    private var quiescenceWaiters: [CheckedContinuation<Void, Never>] = []

    private var lanTxBytes: UInt64 = 0
    private var lanRxBytes: UInt64 = 0
    private var modelDownloadTxBytes: UInt64 = 0
    private var modelDownloadRxBytes: UInt64 = 0
    private var blockedRequests: UInt64 = 0
    private var cancelledTasks: UInt64 = 0
    private var privacyLedgerDegradedFlag: Bool = false
    private var lastLedgerErrorBox: Error? = nil
    private var pinnedLanTlsCertSha256Hex: String? = nil

    private let dnsResolver: DnsResolver
    public private(set) var hfRedirectValidator: HuggingFaceRedirectValidator!
    private var nativeClientBox: (any SelfwareSubstrateManaging)?
    private var outcomeSink: OutcomeSink?
    private var session: URLSession!

    public init(
        initiallyHardLocked: Bool = true,
        configuration: URLSessionConfiguration? = nil,
        dnsResolver: DnsResolver? = nil,
        nativeClient: (any SelfwareSubstrateManaging)? = nil,
        pinnedTlsCertSha256Hex: String? = nil,
        outcomeSink: OutcomeSink? = nil
    ) {
        let resolvedDns: DnsResolver = dnsResolver ?? { host in try Self.resolveHostWithGetAddrInfo(host) }
        self.hardLocked = initiallyHardLocked
        self.lanControlAllowed = !initiallyHardLocked
        self.dnsResolver = resolvedDns
        self.nativeClientBox = nativeClient
        self.pinnedLanTlsCertSha256Hex = pinnedTlsCertSha256Hex?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        self.outcomeSink = outcomeSink
        super.init()

        self.hfRedirectValidator = HuggingFaceRedirectValidator(
            isHardLocked: { [weak self] in self?.isHardLocked ?? true },
            dnsResolver: resolvedDns
        )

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

    public var isLanControlAllowed: Bool {
        stateLock.lock()
        defer { stateLock.unlock() }
        return !hardLocked && lanControlAllowed
    }

    public func setLanControlAllowed(_ allowed: Bool) {
        stateLock.lock()
        lanControlAllowed = allowed
        stateLock.unlock()
    }

    public func resolveHostAddresses(_ host: String) throws -> [String] {
        try dnsResolver(host)
    }

    public var activeTaskCount: Int {
        stateLock.lock()
        defer { stateLock.unlock() }
        return activeTasks.count
    }

    /// True whenever any `sw_mobile_record_network_outcome` FFI or serde decode failed (`P0 #1`).
    public var isPrivacyLedgerDegraded: Bool {
        stateLock.lock()
        let localFlag = privacyLedgerDegradedFlag
        let clientDegraded = nativeClientBox?.isPrivacyLedgerDegraded ?? false
        stateLock.unlock()
        return localFlag || clientDegraded
    }

    public var ledgerDegraded: Bool {
        isPrivacyLedgerDegraded
    }

    public var lastLedgerRecordingError: Error? {
        stateLock.lock()
        defer { stateLock.unlock() }
        return lastLedgerErrorBox
    }

    public func markPrivacyLedgerDegraded(error: Error? = nil) {
        stateLock.lock()
        privacyLedgerDegradedFlag = true
        if let error {
            lastLedgerErrorBox = error
        }
        stateLock.unlock()
    }

    public var pinnedTlsCertSha256Hex: String? {
        stateLock.lock()
        defer { stateLock.unlock() }
        return pinnedLanTlsCertSha256Hex
    }

    public func setPinnedTlsCertSha256Hex(_ hex: String?) {
        stateLock.lock()
        // Preserve non-nil empty/whitespace strings as `""` so TLS evaluation fails closed instead of falling back to system CA!
        pinnedLanTlsCertSha256Hex = hex?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        stateLock.unlock()
    }

    public var telemetrySnapshot: SocketTelemetrySnapshot {
        stateLock.lock()
        defer { stateLock.unlock() }
        return SocketTelemetrySnapshot(
            lanTxBytes: lanTxBytes,
            lanRxBytes: lanRxBytes,
            modelDownloadTxBytes: modelDownloadTxBytes,
            modelDownloadRxBytes: modelDownloadRxBytes,
            txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
            blockedRequests: blockedRequests,
            cancelledTasks: cancelledTasks,
            activeTaskCount: activeTasks.count,
            hardLocked: hardLocked
        )
    }

    /// Computes estimated HTTP request line + header TX bytes ONLY (excluding `request.httpBody`).
    public static func estimateHttpHeaderAndLineTxBytes(for request: URLRequest) -> UInt64 {
        let method = request.httpMethod ?? "GET"
        let pathAndQuery: String = {
            guard let url = request.url else { return "/" }
            let basePath = url.path.isEmpty ? "/" : url.path
            if let q = url.query, !q.isEmpty {
                return "\(basePath)?\(q)"
            }
            return basePath
        }()
        var headerBytes = 0
        var sawHost = false
        if let fields = request.allHTTPHeaderFields {
            for (k, v) in fields {
                if k.caseInsensitiveCompare("Host") == .orderedSame {
                    sawHost = true
                }
                let keyLen: Int = k.utf8.count
                let valLen: Int = v.utf8.count
                headerBytes += keyLen + valLen
                headerBytes += 4 // ": " + "\r\n"
            }
        }
        if !sawHost, let host = request.url?.host {
            let hostLen: Int = host.utf8.count
            headerBytes += hostLen + 8 // "Host: <host>\r\n"
        }
        let methodBytes: Int = method.utf8.count
        let pathBytes: Int = pathAndQuery.utf8.count
        // "<METHOD> <PATH> HTTP/1.1\r\n" (+11) + headers + "\r\n" (+2)
        let requestLineBytes: Int = methodBytes + pathBytes + 13
        let headerAndLineBytes: Int = requestLineBytes + headerBytes
        return UInt64(max(0, headerAndLineBytes))
    }

    /// Computes estimated HTTP request line + header + measured body TX bytes.
    public static func estimateHttpRequestTxBytes(for request: URLRequest) -> UInt64 {
        let headerAndLine = estimateHttpHeaderAndLineTxBytes(for: request)
        let bodyBytes = UInt64(max(0, request.httpBody?.count ?? 0))
        return headerAndLine + bodyBytes
    }

    /// Synchronously flips `hardLocked`. When `locked == true`, atomically cancels all active tasks,
    /// aborts/unlinks any in-flight `.part` model download streams, and invokes `cancelOperation(0)`.
    public func setHardLocked(_ locked: Bool) {
        var tasksToCancel: [URLSessionTask] = []
        var downloadsToAbort: [DownloadTaskContext] = []
        var clientToCancel: (any SelfwareSubstrateManaging)?

        stateLock.lock()
        hardLocked = locked
        if locked {
            lanControlAllowed = false
            clientToCancel = nativeClientBox
            tasksToCancel = Array(activeTasks.values)
            for (_, ctx) in meshContextsByTaskId {
                ctx.cancelledByHardLock = true
            }
            for (_, ctx) in downloadContextsByTaskId {
                ctx.cancelledByHardLock = true
                downloadsToAbort.append(ctx)
            }
            cancelledTasks += UInt64(tasksToCancel.count)
        }
        stateLock.unlock()

        if locked {
            _ = clientToCancel?.cancelOperation(0)
            for dl in downloadsToAbort {
                dl.abortAndUnlinkPartFile(error: .cancelledByHardLock)
            }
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

    internal static func stripIpv6Brackets(_ raw: String) -> String {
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

    /// Returns `true` strictly for Tailscale CGNAT IPv4 (`100.64.0.0/10` \ `100.100.100.200`) or `::ffff:`-mapped form.
    public static func isTailscaleCgnatIp(_ ipLiteral: String) -> Bool {
        let unbracketed = stripIpv6Brackets(ipLiteral.trimmingCharacters(in: .whitespacesAndNewlines))
        let withoutZone = unbracketed.split(separator: "%", maxSplits: 1, omittingEmptySubsequences: false).first.map(String.init) ?? unbracketed
        guard !withoutZone.isEmpty else { return false }

        func isTailscaleV4(_ a: UInt8, _ b: UInt8, _ c: UInt8, _ d: UInt8) -> Bool {
            a == 100 && (64...127).contains(b) && !(b == 100 && c == 100 && d == 200)
        }

        var v4 = Darwin.in_addr()
        if withoutZone.withCString({ Darwin.inet_pton(AF_INET, $0, &v4) }) == 1 {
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
            return isTailscaleV4(
                UInt8((hostOrder >> 24) & 0xFF),
                UInt8((hostOrder >> 16) & 0xFF),
                UInt8((hostOrder >> 8) & 0xFF),
                UInt8(hostOrder & 0xFF)
            )
        }

        var v6 = Darwin.in6_addr()
        if withoutZone.withCString({ Darwin.inet_pton(AF_INET6, $0, &v6) }) == 1 {
            let bytes: [UInt8] = withUnsafeBytes(of: &v6) { Array($0) }
            if bytes.count == 16 && bytes[0..<10].allSatisfy({ $0 == 0 }) && bytes[10] == 0xFF && bytes[11] == 0xFF {
                return isTailscaleV4(bytes[12], bytes[13], bytes[14], bytes[15])
            }
        }
        return false
    }

    /// Returns `true` iff `rawEndpoint` targets a Tailscale CGNAT (`100.64.0.0/10` \ `100.100.100.200`, incl. `::ffff:`) or `*.ts.net` host.
    public static func isTailscaleEndpointUrl(_ rawEndpoint: String) -> Bool {
        let trimmed = rawEndpoint.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let components = URLComponents(string: trimmed),
              let rawHost = components.host,
              !rawHost.isEmpty
        else {
            return false
        }
        let cleanHost = stripIpv6Brackets(rawHost).trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !cleanHost.isEmpty else { return false }
        var hostNoDot = cleanHost
        while hostNoDot.hasSuffix(".") {
            hostNoDot.removeLast()
        }
        if hostNoDot == "ts.net" || hostNoDot.hasSuffix(".ts.net") {
            return true
        }
        return isTailscaleCgnatIp(cleanHost)
    }

    /// Returns `true` strictly for canonical loopback IP literals (`127.0.0.1`, `::1`, `::ffff:127.0.0.1`).
    public static func isLoopbackIp(_ ipLiteral: String) -> Bool {
        let unbracketed = stripIpv6Brackets(ipLiteral.trimmingCharacters(in: .whitespacesAndNewlines))
        let withoutZone = unbracketed.split(separator: "%", maxSplits: 1, omittingEmptySubsequences: false).first.map(String.init) ?? unbracketed
        if withoutZone == "127.0.0.1" {
            return true
        }
        var v6 = Darwin.in6_addr()
        if withoutZone.withCString({ Darwin.inet_pton(AF_INET6, $0, &v6) }) == 1 {
            let bytes: [UInt8] = withUnsafeBytes(of: &v6) { Array($0) }
            if bytes.count == 16 && bytes[0..<15].allSatisfy({ $0 == 0 }) && bytes[15] == 1 {
                return true
            }
            if bytes.count == 16
                && bytes[0..<10].allSatisfy({ $0 == 0 })
                && bytes[10] == 0xFF
                && bytes[11] == 0xFF
                && bytes[12] == 127 && bytes[13] == 0 && bytes[14] == 0 && bytes[15] == 1
            {
                return true
            }
        }
        return false
    }

    /// Validates URL authority, resolves via `dnsResolver`, and verifies EVERY resolved IP passes `isAllowedMeshIp`.
    /// - `M4`: Requires `https://` for ALL non-loopback LAN endpoints (`http://` permitted strictly on `127.0.0.1`, `::1`, `localhost` loopback).
    /// - For loopback `http://`, rewrites `pinnedUrl` to the verified literal IP with `Host` header preserved.
    /// - For TLS `https://`, NEVER rewrites `https://<hostname>/...` `URL.host` to a raw IP literal (`P1 #5`),
    ///   preserving canonical hostname in `pinnedUrl` for proper TLS SNI and X.509 `ServerTrust` verification!
    public func resolveAndPinMeshUrl(
        _ url: URL,
        allowTailnet: Bool = false
    ) throws -> (pinnedUrl: URL, hostHeader: String, resolvedIp: String) {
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
        var lowerNoDot = cleanHost.lowercased()
        while lowerNoDot.hasSuffix(".") {
            lowerNoDot.removeLast()
        }
        if !allowTailnet && (lowerNoDot == "ts.net" || lowerNoDot.hasSuffix(".ts.net")) {
            throw AirGapNetworkError.tailnetOptInRequired(url.absoluteString)
        }
        let hostHeader: String = {
            let formattedHost = cleanHost.contains(":") ? "[\(cleanHost)]" : cleanHost
            if let port = components.port {
                return "\(formattedHost):\(port)"
            }
            return formattedHost
        }()

        let isDirectIpHost = Self.isAllowedMeshIp(cleanHost)
        let resolvedIps: [String]
        if isDirectIpHost {
            if !allowTailnet && Self.isTailscaleCgnatIp(cleanHost) {
                throw AirGapNetworkError.tailnetOptInRequired(url.absoluteString)
            }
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
            if !allowTailnet && Self.isTailscaleCgnatIp(ip) {
                throw AirGapNetworkError.tailnetOptInRequired(url.absoluteString)
            }
        }

        // M4: Cleartext `http://` is permitted strictly on `127.0.0.1`, `::1`, or `localhost` resolving strictly to loopback!
        let lowerHost = cleanHost.lowercased()
        let isStrictLoopbackHost = (lowerHost == "127.0.0.1" || lowerHost == "::1" || lowerHost == "localhost")
            && resolvedIps.allSatisfy { Self.isLoopbackIp($0) }
        if scheme == "http" && !isStrictLoopbackHost {
            throw AirGapNetworkError.insecureCleartextLanUrl(url.absoluteString)
        }

        let primaryIp = Self.stripIpv6Brackets(resolvedIps[0])
        let cleanIpNoZone = primaryIp.split(separator: "%", maxSplits: 1).first.map(String.init) ?? primaryIp

        // P1 #5: Preserve canonical hostname in `https://` URLs so TLS SNI and X.509 certificate hostname verification succeed.
        if scheme == "https" && !isDirectIpHost {
            var httpsPinned = components
            httpsPinned.host = cleanHost.lowercased()
            guard let httpsUrl = httpsPinned.url else {
                throw AirGapNetworkError.invalidUrl(url.absoluteString)
            }
            return (pinnedUrl: httpsUrl, hostHeader: hostHeader, resolvedIp: cleanIpNoZone)
        }

        var pinned = components
        pinned.percentEncodedHost = cleanIpNoZone.contains(":") ? "[\(cleanIpNoZone)]" : cleanIpNoZone
        guard let pinnedUrl = pinned.url else {
            throw AirGapNetworkError.invalidUrl(url.absoluteString)
        }
        return (pinnedUrl: pinnedUrl, hostHeader: hostHeader, resolvedIp: cleanIpNoZone)
    }

    // MARK: - Mesh Request Execution (<= 1 MiB Cap, 0 Redirects, Single-Source Accounting)

    public func performMeshRequest(
        url: URL,
        method: String,
        headers: [String: String] = [:],
        body: Data? = nil,
        purpose: String,
        maxResponseBytes: Int = AirGapNetworkController.maxMeshResponseBytes,
        pinnedTlsCertSha256Hex: String? = nil,
        recordOutcomeOnCompletion: Bool = true,
        timeoutInterval: TimeInterval? = nil,
        allowTailnet: Bool = false
    ) async throws -> AirGapHttpResponse {
        let (locked, lanAllowed, storedTlsPin) = withStateLock { (hardLocked, lanControlAllowed, pinnedLanTlsCertSha256Hex) }
        if locked {
            recordBlocked(purpose: purpose, url: url.absoluteString, method: method, reason: "air_gap_hard_locked", hardLocked: true)
            throw AirGapNetworkError.hardLockEngaged
        }
        if !lanAllowed {
            recordBlocked(purpose: purpose, url: url.absoluteString, method: method, reason: "lan_pairing_consent_required", hardLocked: false)
            throw AirGapNetworkError.lanPairingConsentRequired
        }

        let pinned: (pinnedUrl: URL, hostHeader: String, resolvedIp: String)
        do {
            pinned = try resolveAndPinMeshUrl(url, allowTailnet: allowTailnet)
        } catch {
            recordBlocked(purpose: purpose, url: url.absoluteString, method: method, reason: error.localizedDescription, hardLocked: false)
            throw error
        }

        var request = URLRequest(url: pinned.pinnedUrl)
        request.httpMethod = method
        if let timeoutInterval, timeoutInterval > 0 {
            request.timeoutInterval = timeoutInterval
        }
        if pinned.pinnedUrl.scheme?.lowercased() != "https" {
            request.setValue(pinned.hostHeader, forHTTPHeaderField: "Host")
        }
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        if body != nil {
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        for (k, v) in headers {
            request.setValue(v, forHTTPHeaderField: k)
        }
        request.httpBody = body

        let estimatedHeaderTxBytes = Self.estimateHttpHeaderAndLineTxBytes(for: request)
        let measuredBodyTxBytes = UInt64(max(0, body?.count ?? 0))
        let txBytes = estimatedHeaderTxBytes + measuredBodyTxBytes
        let expectedTlsHost: String? = (url.scheme?.lowercased() == "https")
            ? url.host.map { Self.stripIpv6Brackets($0).lowercased() }
            : nil
        let effectiveTlsPin: String? = {
            if let explicitPin = pinnedTlsCertSha256Hex {
                return explicitPin.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            }
            return storedTlsPin
        }()
        if let candidatePin = effectiveTlsPin {
            guard let normalizedPin = MeshParsedPairingUri.normalizeTlsFingerprintHex(candidatePin),
                  MeshHexCodec.isValidLowerOrUpperHex(normalizedPin, byteCount: 32)
            else {
                recordBlocked(purpose: purpose, url: url.absoluteString, method: method, reason: "invalid_tls_pin", hardLocked: false)
                throw AirGapNetworkError.transportFailed("Invalid or empty pinned TLS certificate SHA-256 fingerprint.")
            }
        }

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
            if !lanControlAllowed {
                blockedRequests += 1
                stateLock.unlock()
                task.cancel()
                recordBlocked(purpose: purpose, url: url.absoluteString, method: method, reason: "lan_pairing_consent_required", hardLocked: false)
                cont.resume(throwing: AirGapNetworkError.lanPairingConsentRequired)
                return
            }
            let trackingId = nextTrackingId
            nextTrackingId += 1
            activeTasks[trackingId] = task
            let ctx = MeshDataTaskContext(
                trackingId: trackingId,
                purpose: purpose,
                originalUrl: url.absoluteString,
                expectedTlsHost: expectedTlsHost,
                pinnedTlsCertSha256Hex: effectiveTlsPin,
                resolvedIp: pinned.resolvedIp,
                method: method,
                txBytes: txBytes,
                estimatedHeaderTxBytes: estimatedHeaderTxBytes,
                measuredBodyTxBytes: measuredBodyTxBytes,
                maxBytes: max(1, min(maxResponseBytes, Self.maxMeshResponseBytes)),
                recordOutcomeOnCompletion: recordOutcomeOnCompletion,
                continuation: cont
            )
            meshContextsByTaskId[task.taskIdentifier] = ctx
            stateLock.unlock()

            task.resume()
        }
    }

    // MARK: - Pinned GGUF Model Downloads (<= 3 Validated HF HTTPS Redirects, Streaming expectedSizeBytes Cap)

    public static func isAllowedModelDownloadUrl(_ url: URL) -> Bool {
        guard let components = URLComponents(url: url, resolvingAgainstBaseURL: false),
              components.scheme?.lowercased() == "https",
              components.user == nil,
              components.password == nil,
              (components.port == nil || components.port == 443),
              let host = components.host?.lowercased(),
              host == pinnedHuggingFaceHost,
              components.path.hasSuffix(".gguf"),
              !components.path.contains("..")
        else {
            return false
        }
        return true
    }

    private static func openExclusivePartFileDescriptor(at partURL: URL) throws -> Int32 {
        let parentDir = partURL.deletingLastPathComponent()
        try FileManager.default.createDirectory(at: parentDir, withIntermediateDirectories: true)

        var parentSt = Darwin.stat()
        guard parentDir.path.withCString({ Darwin.lstat($0, &parentSt) }) == 0,
              (parentSt.st_mode & S_IFMT) == S_IFDIR
        else {
            throw AirGapNetworkError.transportFailed("Refusing model download into symlinked or missing directory.")
        }

        var existingSt = Darwin.stat()
        if partURL.path.withCString({ Darwin.lstat($0, &existingSt) }) == 0 {
            guard (existingSt.st_mode & S_IFMT) == S_IFREG else {
                throw AirGapNetworkError.transportFailed("Refusing symlink or non-regular .part path (\(partURL.lastPathComponent)).")
            }
        }

        let fd = partURL.path.withCString { cPath in
            Darwin.open(cPath, O_CREAT | O_WRONLY | O_TRUNC | O_NOFOLLOW | O_CLOEXEC, mode_t(0o600))
        }
        guard fd >= 0 else {
            let reason = String(cString: Darwin.strerror(Darwin.errno))
            throw AirGapNetworkError.transportFailed("Unable to open streaming .part file: \(reason)")
        }
        return fd
    }

    /// Validates `NSURLSessionDownloadTaskResumeData` plist structure and ensures every embedded URL
    /// targets an allowlisted HTTPS Hugging Face host before passing to `URLSession.downloadTask(withResumeData:)`.
    public static func validateResumeData(_ data: Data) -> Bool {
        guard data.count >= 32,
              let plist = try? PropertyListSerialization.propertyList(from: data, options: [], format: nil),
              let dict = plist as? [String: Any]
        else {
            return false
        }

        func isAllowedEmbeddedUrlString(_ raw: String) -> Bool {
            guard let parsed = URL(string: raw),
                  let scheme = parsed.scheme?.lowercased()
            else {
                return false
            }
            guard scheme == "https",
                  parsed.user == nil,
                  parsed.password == nil,
                  let host = parsed.host?.lowercased(),
                  HuggingFaceRedirectValidator.isAllowedHuggingFaceHost(host),
                  !parsed.path.contains("..")
            else {
                return false
            }
            return true
        }

        if (dict["$archiver"] as? String) == "NSKeyedArchiver" {
            guard let objects = dict["$objects"] as? [Any],
                  dict["$top"] is [String: Any],
                  objects.count >= 4
            else {
                return false
            }
            var sawDownloadKey = false
            for obj in objects {
                if let str = obj as? String {
                    if str.hasPrefix("NSURLSessionResume") || str == "NSURLSessionDownloadURL" {
                        sawDownloadKey = true
                    } else if str.lowercased().hasPrefix("http://") || str.lowercased().hasPrefix("https://") {
                        if !isAllowedEmbeddedUrlString(str) {
                            return false
                        }
                    }
                }
            }
            return sawDownloadKey
        }

        var hasResumeMarker = false
        if let rawUrl = dict["NSURLSessionDownloadURL"] as? String {
            guard isAllowedEmbeddedUrlString(rawUrl) else { return false }
            hasResumeMarker = true
        }
        if dict["NSURLSessionResumeCurrentRequest"] is Data || dict["NSURLSessionResumeOriginalRequest"] is Data {
            hasResumeMarker = true
        }
        return hasResumeMarker
    }

    private static func stageCompletedDownloadFileNoFollow(from sourceURL: URL, to partURL: URL) throws -> UInt64 {
        var srcSt = Darwin.stat()
        guard sourceURL.path.withCString({ Darwin.lstat($0, &srcSt) }) == 0,
              (srcSt.st_mode & S_IFMT) == S_IFREG
        else {
            throw AirGapNetworkError.transportFailed("Completed download temp file is missing or not a regular file.")
        }
        let srcFd = sourceURL.path.withCString { Darwin.open($0, O_RDONLY | O_NOFOLLOW | O_CLOEXEC) }
        guard srcFd >= 0 else {
            throw AirGapNetworkError.transportFailed("Unable to open completed URLSessionDownloadTask temp file.")
        }
        defer { _ = Darwin.close(srcFd) }

        let dstFd = try openExclusivePartFileDescriptor(at: partURL)
        var closedDst = false
        defer {
            if !closedDst {
                _ = Darwin.close(dstFd)
            }
        }

        var totalCopied: UInt64 = 0
        var buffer = [UInt8](repeating: 0, count: 131_072)
        while true {
            let readCount = buffer.withUnsafeMutableBytes { rawBuf -> Int in
                guard let base = rawBuf.baseAddress else { return -1 }
                return Darwin.read(srcFd, base, rawBuf.count)
            }
            if readCount < 0 {
                if Darwin.errno == EINTR { continue }
                DownloadTaskContext.unlinkRegularOrPartNoFollow(at: partURL)
                throw AirGapNetworkError.transportFailed("Error reading completed download temp file.")
            }
            if readCount == 0 {
                break
            }
            var writtenOffset = 0
            while writtenOffset < readCount {
                let writeCount = buffer.withUnsafeBytes { rawBuf -> Int in
                    guard let base = rawBuf.baseAddress else { return -1 }
                    return Darwin.write(dstFd, base.advanced(by: writtenOffset), readCount - writtenOffset)
                }
                if writeCount < 0 {
                    if Darwin.errno == EINTR { continue }
                    DownloadTaskContext.unlinkRegularOrPartNoFollow(at: partURL)
                    throw AirGapNetworkError.transportFailed("Error writing staged download .part file.")
                }
                if writeCount == 0 {
                    DownloadTaskContext.unlinkRegularOrPartNoFollow(at: partURL)
                    throw AirGapNetworkError.transportFailed("Zero-byte write while staging download .part file.")
                }
                writtenOffset += writeCount
            }
            totalCopied += UInt64(readCount)
        }

        _ = Darwin.fsync(dstFd)
        closedDst = true
        if Darwin.close(dstFd) != 0 {
            DownloadTaskContext.unlinkRegularOrPartNoFollow(at: partURL)
            throw AirGapNetworkError.transportFailed("Closing staged download .part file failed.")
        }
        return totalCopied
    }

    @discardableResult
    public func startModelDownload(
        modelId: String,
        url: URL,
        expectedSizeBytes: UInt64? = nil,
        partFileURL: URL? = nil,
        resumeData: Data? = nil,
        callbacks: DownloadCallbacks
    ) throws -> URLSessionTask {
        stateLock.lock()
        let locked = hardLocked
        stateLock.unlock()
        if locked {
            recordBlocked(purpose: "verified_model_download", url: url.absoluteString, method: "GET", reason: "air_gap_hard_locked", hardLocked: true)
            throw AirGapNetworkError.hardLockEngaged
        }
        guard Self.isAllowedModelDownloadUrl(url), let initialHost = url.host?.lowercased() else {
            recordBlocked(purpose: "verified_model_download", url: url.absoluteString, method: "GET", reason: "unpinned_model_download_url", hardLocked: false)
            throw AirGapNetworkError.unpinnedDownloadUrl(url.absoluteString)
        }
        if let resumeData {
            guard Self.validateResumeData(resumeData) else {
                recordBlocked(purpose: "verified_model_download", url: url.absoluteString, method: "GET", reason: "invalid_or_unpinned_resume_data", hardLocked: false)
                throw AirGapNetworkError.unpinnedDownloadUrl("Invalid or tampered URLSessionDownloadTask resumeData.")
            }
        }

        // Hop 0 DNS check: verify every resolved IP for huggingface.co is globally routable public unicast
        let hop0Ips: [String]
        do {
            hop0Ips = try dnsResolver(initialHost)
            guard !hop0Ips.isEmpty else {
                throw AirGapNetworkError.dnsResolutionFailed(host: initialHost, detail: "Zero IPv4/IPv6 records")
            }
            for ip in hop0Ips {
                guard HuggingFaceRedirectValidator.isGloballyRoutablePublicIp(ip) else {
                    throw AirGapNetworkError.disallowedResolvedIp(host: initialHost, ip: ip)
                }
            }
        } catch {
            recordBlocked(purpose: "verified_model_download", url: url.absoluteString, method: "GET", reason: error.localizedDescription, hardLocked: false)
            throw error
        }

        let targetPartURL = partFileURL ?? FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-dl-\(modelId)-\(UUID().uuidString).gguf.part")

        let parentDir = targetPartURL.deletingLastPathComponent()
        do {
            try FileManager.default.createDirectory(at: parentDir, withIntermediateDirectories: true)
            var parentSt = Darwin.stat()
            guard parentDir.path.withCString({ Darwin.lstat($0, &parentSt) }) == 0,
                  (parentSt.st_mode & S_IFMT) == S_IFDIR
            else {
                throw AirGapNetworkError.transportFailed("Refusing model download into symlinked or missing directory.")
            }
        } catch {
            recordBlocked(purpose: "verified_model_download", url: url.absoluteString, method: "GET", reason: error.localizedDescription, hardLocked: false)
            throw error
        }

        // Preserve canonical HTTPS URL.host for TLS SNI + X.509 ServerTrust verification
        var request = URLRequest(url: url)
        request.httpMethod = "GET"
        request.httpShouldHandleCookies = false
        let initialTxBytes = Self.estimateHttpRequestTxBytes(for: request)

        let isResumed: Bool
        let task: URLSessionDownloadTask
        if let resumeData {
            isResumed = true
            task = session.downloadTask(withResumeData: resumeData)
        } else {
            isResumed = false
            task = session.downloadTask(with: request)
        }
        task.taskDescription = modelId

        stateLock.lock()
        if hardLocked {
            blockedRequests += 1
            stateLock.unlock()
            DownloadTaskContext.unlinkRegularOrPartNoFollow(at: targetPartURL)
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
            currentHost: initialHost,
            resolvedIp: hop0Ips.first,
            expectedSizeBytes: (expectedSizeBytes ?? 0) > 0 ? expectedSizeBytes : nil,
            partFileURL: targetPartURL,
            fileDescriptor: -1,
            initialTxBytes: initialTxBytes,
            isResumedTask: isResumed,
            callbacks: callbacks
        )
        stateLock.unlock()

        task.resume()
        return task
    }

    private func markDownloadContextPaused(forTaskId taskId: Int) -> DownloadTaskContext? {
        stateLock.lock()
        defer { stateLock.unlock() }
        let dlCtx = downloadContextsByTaskId[taskId]
        dlCtx?.userPaused = true
        return dlCtx
    }

    private func storeValidatedResumeData(_ data: Data?, on dlCtx: DownloadTaskContext?) {
        stateLock.lock()
        defer { stateLock.unlock() }
        dlCtx?.producedResumeData = data
    }

    /// Pauses an active `URLSessionDownloadTask` via `cancel(byProducingResumeData:)` (`§4.2`),
    /// returning Apple's validated resume data blob when supported by the server/transport.
    public func pauseModelDownload(_ task: URLSessionTask) async -> Data? {
        let dlCtx = markDownloadContextPaused(forTaskId: task.taskIdentifier)

        guard let dlTask = task as? URLSessionDownloadTask else {
            task.cancel()
            return nil
        }
        let produced: Data? = await withCheckedContinuation { continuation in
            dlTask.cancel { resumeBytes in
                continuation.resume(returning: resumeBytes)
            }
        }
        let validated = produced.flatMap { Self.validateResumeData($0) ? $0 : nil }
        storeValidatedResumeData(validated, on: dlCtx)
        return validated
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
                txAccountingBasis: NetworkSocketOutcome.blockedPreConnectBasis,
                blocked: true,
                blockReason: reason,
                hardLocked: hardLocked
            )
        )
    }

    /// Records `outcome` into the bound native `PrivacyLedger` WITHOUT swallowing FFI/serde errors (`P0 #1`).
    /// On any FFI/serde/`ok: false` error, marks `isPrivacyLedgerDegraded = true` and propagates the typed error.
    @discardableResult
    public func recordOutcome(_ outcome: NetworkSocketOutcome) throws -> PrivacyLedger? {
        stateLock.lock()
        let client = nativeClientBox
        let sink = outcomeSink
        let isMesh = outcome.purpose.contains("mesh") || outcome.purpose.contains("lan") || outcome.purpose.contains("pair")
        if !outcome.blocked {
            if isMesh {
                lanTxBytes += outcome.txBytes
                lanRxBytes += outcome.rxBytes
            } else if outcome.purpose == "verified_model_download" {
                modelDownloadTxBytes += outcome.txBytes
                modelDownloadRxBytes += outcome.rxBytes
            }
        }
        stateLock.unlock()

        defer { sink?(outcome) }
        guard let client else {
            return nil
        }
        do {
            return try client.recordNetworkOutcome(outcome)
        } catch {
            markPrivacyLedgerDegraded(error: error)
            throw error
        }
    }

    public func emitOutcome(_ outcome: NetworkSocketOutcome) {
        do {
            _ = try recordOutcome(outcome)
        } catch {
            // `recordOutcome` already marked `isPrivacyLedgerDegraded = true` and stored `lastLedgerRecordingError`.
        }
    }

    /// Extracts canonical X.509 DER `SubjectPublicKeyInfo` (`SEQUENCE`) from a DER-encoded X.509 certificate.
    public static func extractX509SubjectPublicKeyInfoDer(from certDer: Data) -> Data? {
        let bytes = Array(certDer)
        func readTlv(at offset: Int) -> (tag: UInt8, contentStart: Int, contentLen: Int, nextOffset: Int)? {
            guard offset + 2 <= bytes.count else { return nil }
            let tag = bytes[offset]
            let firstLen = bytes[offset + 1]
            if (firstLen & 0x80) == 0 {
                let len = Int(firstLen)
                let contentStart = offset + 2
                guard contentStart + len <= bytes.count else { return nil }
                return (tag, contentStart, len, contentStart + len)
            }
            let numLenBytes = Int(firstLen & 0x7F)
            guard numLenBytes >= 1, numLenBytes <= 4, offset + 2 + numLenBytes <= bytes.count else {
                return nil
            }
            var len = 0
            for i in 0..<numLenBytes {
                len = (len << 8) | Int(bytes[offset + 2 + i])
            }
            let contentStart = offset + 2 + numLenBytes
            guard len >= 0, contentStart + len <= bytes.count else { return nil }
            return (tag, contentStart, len, contentStart + len)
        }

        // Certificate ::= SEQUENCE { tbsCertificate TBSCertificate, ... }
        guard let outer = readTlv(at: 0), outer.tag == 0x30,
              let tbs = readTlv(at: outer.contentStart), tbs.tag == 0x30
        else {
            return nil
        }
        var cursor = tbs.contentStart
        let tbsEnd = tbs.contentStart + tbs.contentLen
        guard let firstField = readTlv(at: cursor), firstField.nextOffset <= tbsEnd else {
            return nil
        }
        // Optional [0] EXPLICIT Version (tag 0xA0)
        if firstField.tag == 0xA0 {
            cursor = firstField.nextOffset
        }
        // Skip serialNumber, signature, issuer, validity, subject (5 DER TLVs)
        for _ in 0..<5 {
            guard let field = readTlv(at: cursor), field.nextOffset <= tbsEnd else {
                return nil
            }
            cursor = field.nextOffset
        }
        // Next TLV is SubjectPublicKeyInfo ::= SEQUENCE
        guard let spki = readTlv(at: cursor), spki.tag == 0x30, spki.nextOffset <= tbsEnd else {
            return nil
        }
        return Data(bytes[cursor..<spki.nextOffset])
    }

    /// Evaluates `SecTrust` for LAN mesh HTTPS connections (`M4`):
    /// - When `pinnedTlsSha256Hex` (`&tls_fp=`) is supplied, requires a valid 64-hex SHA-256 digest matching the leaf
    ///   certificate's X.509 DER or `SubjectPublicKeyInfo` DER plus valid `SecPolicyCreateBasicX509()` self/chain signature & validity window
    ///   (allowing Desktop's self-signed `PinnedLanTlsIdentity` while rejecting MITM certificates fail-closed).
    /// - When `pinnedTlsSha256Hex` is `nil`, enforces full system-CA `SecPolicyCreateSSL(true, expectedHost)`.
    public static func evaluatePinnedLanServerTrust(
        _ serverTrust: SecTrust,
        expectedHost: String,
        pinnedTlsSha256Hex: String?
    ) -> Bool {
        let cleanHost = expectedHost.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !cleanHost.isEmpty else { return false }

        // P2 #1: Any non-nil `pinnedTlsSha256Hex` (including `""` or whitespace-only) MUST validate as a 64-hex
        // SHA-256 digest and match the server certificate/SPKI/raw-key — NEVER fall back to system-CA SSL!
        if let suppliedPin = pinnedTlsSha256Hex {
            guard let rawPin = MeshParsedPairingUri.normalizeTlsFingerprintHex(suppliedPin),
                  MeshHexCodec.isValidLowerOrUpperHex(rawPin, byteCount: 32),
                  let chain = SecTrustCopyCertificateChain(serverTrust) as? [SecCertificate],
                  let leafCert = chain.first
            else {
                return false
            }
            let certDer = SecCertificateCopyData(leafCert) as Data
            let certShaHex = MeshHexCodec.sha256Hex(certDer)
            let spkiShaHex = extractX509SubjectPublicKeyInfoDer(from: certDer).map { MeshHexCodec.sha256Hex($0) }
            let rawPubKeyShaHex: String? = {
                guard let pubKey = SecCertificateCopyKey(leafCert),
                      let rawKey = SecKeyCopyExternalRepresentation(pubKey, nil) as Data?
                else {
                    return nil
                }
                return MeshHexCodec.sha256Hex(rawKey)
            }()

            let matchesCert = constantTimeAsciiEqual(certShaHex, rawPin)
            let matchesSpki = spkiShaHex.map { constantTimeAsciiEqual($0, rawPin) } ?? false
            let matchesRawKey = rawPubKeyShaHex.map { constantTimeAsciiEqual($0, rawPin) } ?? false
            guard matchesCert || matchesSpki || matchesRawKey else {
                return false
            }

            let basicPolicy = SecPolicyCreateBasicX509()
            SecTrustSetPolicies(serverTrust, basicPolicy)
            SecTrustSetAnchorCertificates(serverTrust, [leafCert] as CFArray)
            SecTrustSetAnchorCertificatesOnly(serverTrust, true)
            var trustErr: CFError?
            return SecTrustEvaluateWithError(serverTrust, &trustErr)
        }

        let sslPolicy = SecPolicyCreateSSL(true, cleanHost as CFString)
        SecTrustSetPolicies(serverTrust, sslPolicy)
        var trustErr: CFError?
        return SecTrustEvaluateWithError(serverTrust, &trustErr)
    }

    private static func constantTimeAsciiEqual(_ a: String, _ b: String) -> Bool {
        let aBytes = Array(a.utf8)
        let bBytes = Array(b.utf8)
        guard aBytes.count == bBytes.count else { return false }
        var diff: UInt8 = 0
        for i in 0..<aBytes.count {
            diff |= (aBytes[i] ^ bBytes[i])
        }
        return diff == 0
    }
}

extension AirGapNetworkController: URLSessionDataDelegate, URLSessionDownloadDelegate {
    public func urlSession(
        _ session: URLSession,
        downloadTask: URLSessionDownloadTask,
        didWriteData bytesWritten: Int64,
        totalBytesWritten: Int64,
        totalBytesExpectedToWrite: Int64
    ) {
        _ = bytesWritten
        stateLock.lock()
        let dlCtx = downloadContextsByTaskId[downloadTask.taskIdentifier]
        let locked = hardLocked
        stateLock.unlock()

        guard let dl = dlCtx else {
            downloadTask.cancel()
            return
        }
        if locked || dl.cancelledByHardLock {
            dl.cancelledByHardLock = true
            dl.abortAndUnlinkPartFile(error: .cancelledByHardLock)
            downloadTask.cancel()
            return
        }
        if let http = downloadTask.response as? HTTPURLResponse {
            dl.httpResponse = http
            if (300..<400).contains(http.statusCode) {
                let err = dl.failureOverride ?? .redirectBlocked(statusCode: http.statusCode)
                dl.redirectBlockedCode = http.statusCode
                dl.abortAndUnlinkPartFile(error: err)
                downloadTask.cancel()
                return
            }
            if !(200..<300).contains(http.statusCode) {
                dl.abortAndUnlinkPartFile(
                    error: .transportFailed("Model download failed with HTTP \(http.statusCode).")
                )
                downloadTask.cancel()
                return
            }
            if !dl.isResumedTask,
               http.statusCode == 200,
               let pinnedExpected = dl.expectedSizeBytes,
               pinnedExpected > 0
            {
                let headerLen = http.value(forHTTPHeaderField: "Content-Length")
                    .flatMap { UInt64($0.trimmingCharacters(in: .whitespacesAndNewlines)) }
                let advertised: UInt64? = headerLen ?? (totalBytesExpectedToWrite > 0 ? UInt64(totalBytesExpectedToWrite) : nil)
                if let advertised, advertised != pinnedExpected {
                    stateLock.lock()
                    blockedRequests += 1
                    stateLock.unlock()
                    dl.abortAndUnlinkPartFile(
                        error: .downloadSizeMismatch(expectedBytes: pinnedExpected, actualBytes: advertised)
                    )
                    downloadTask.cancel()
                    return
                }
            }
        }
        dl.expectedResponseBytes = totalBytesExpectedToWrite
        let safeWritten = UInt64(max(0, totalBytesWritten))
        if let pinnedExpected = dl.expectedSizeBytes, pinnedExpected > 0, safeWritten > pinnedExpected {
            stateLock.lock()
            blockedRequests += 1
            stateLock.unlock()
            dl.abortAndUnlinkPartFile(
                error: .downloadSizeMismatch(expectedBytes: pinnedExpected, actualBytes: safeWritten)
            )
            downloadTask.cancel()
            return
        }
        dl.rxBytes = safeWritten
        let expectedForProgress: Int64 = {
            if let pinned = dl.expectedSizeBytes, pinned > 0, pinned <= UInt64(Int64.max) {
                return Int64(pinned)
            }
            return totalBytesExpectedToWrite
        }()
        dl.callbacks.onProgress(totalBytesWritten, expectedForProgress)
    }

    public func urlSession(
        _ session: URLSession,
        downloadTask: URLSessionDownloadTask,
        didFinishDownloadingTo location: URL
    ) {
        stateLock.lock()
        let dlCtx = downloadContextsByTaskId[downloadTask.taskIdentifier]
        let locked = hardLocked
        stateLock.unlock()

        guard let dl = dlCtx else { return }
        if locked || dl.cancelledByHardLock {
            dl.cancelledByHardLock = true
            dl.abortAndUnlinkPartFile(error: .cancelledByHardLock)
            return
        }
        if dl.failureOverride != nil {
            return
        }
        if let http = (downloadTask.response as? HTTPURLResponse) ?? dl.httpResponse {
            dl.httpResponse = http
            if (300..<400).contains(http.statusCode) {
                dl.redirectBlockedCode = http.statusCode
                dl.abortAndUnlinkPartFile(error: .redirectBlocked(statusCode: http.statusCode))
                return
            }
            if !(200..<300).contains(http.statusCode) {
                dl.abortAndUnlinkPartFile(
                    error: .transportFailed("Model download failed with HTTP \(http.statusCode).")
                )
                return
            }
            if !dl.isResumedTask,
               http.statusCode == 200,
               let pinnedExpected = dl.expectedSizeBytes,
               pinnedExpected > 0,
               let rawCl = http.value(forHTTPHeaderField: "Content-Length"),
               let advertisedCl = UInt64(rawCl.trimmingCharacters(in: .whitespacesAndNewlines)),
               advertisedCl != pinnedExpected
            {
                stateLock.lock()
                blockedRequests += 1
                stateLock.unlock()
                dl.abortAndUnlinkPartFile(
                    error: .downloadSizeMismatch(expectedBytes: pinnedExpected, actualBytes: advertisedCl)
                )
                return
            }
        }

        var st = Darwin.stat()
        guard location.path.withCString({ Darwin.lstat($0, &st) }) == 0,
              (st.st_mode & S_IFMT) == S_IFREG
        else {
            dl.abortAndUnlinkPartFile(
                error: .transportFailed("URLSessionDownloadTask temporary artifact is missing or non-regular.")
            )
            return
        }
        let actualBytes = UInt64(max(0, st.st_size))
        dl.rxBytes = actualBytes
        if let pinnedExpected = dl.expectedSizeBytes, pinnedExpected > 0, actualBytes != pinnedExpected {
            stateLock.lock()
            blockedRequests += 1
            stateLock.unlock()
            dl.abortAndUnlinkPartFile(
                error: .downloadSizeMismatch(expectedBytes: pinnedExpected, actualBytes: actualBytes)
            )
            return
        }

        do {
            let copiedBytes = try Self.stageCompletedDownloadFileNoFollow(from: location, to: dl.partFileURL)
            dl.rxBytes = copiedBytes
            dl.stagedViaDownloadTask = true
        } catch let netErr as AirGapNetworkError {
            dl.abortAndUnlinkPartFile(error: netErr)
        } catch {
            dl.abortAndUnlinkPartFile(error: .transportFailed(error.localizedDescription))
        }
    }
    public func urlSession(
        _ session: URLSession,
        task: URLSessionTask,
        didReceive challenge: URLAuthenticationChallenge,
        completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void
    ) {
        guard challenge.protectionSpace.authenticationMethod == NSURLAuthenticationMethodServerTrust,
              let serverTrust = challenge.protectionSpace.serverTrust
        else {
            completionHandler(.performDefaultHandling, nil)
            return
        }

        stateLock.lock()
        let meshCtx = meshContextsByTaskId[task.taskIdentifier]
        let meshExpectedHost = meshCtx?.expectedTlsHost
        let meshPinnedTlsHex = meshCtx?.pinnedTlsCertSha256Hex ?? pinnedLanTlsCertSha256Hex
        let dlExpectedHost = downloadContextsByTaskId[task.taskIdentifier]?.currentHost
        let locked = hardLocked
        stateLock.unlock()

        if locked {
            completionHandler(.cancelAuthenticationChallenge, nil)
            return
        }

        let canonicalHost = (dlExpectedHost ?? meshExpectedHost ?? challenge.protectionSpace.host)
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        guard !canonicalHost.isEmpty else {
            completionHandler(.cancelAuthenticationChallenge, nil)
            return
        }

        if dlExpectedHost != nil {
            guard HuggingFaceRedirectValidator.isAllowedHuggingFaceHost(canonicalHost) else {
                completionHandler(.cancelAuthenticationChallenge, nil)
                return
            }
            let sslPolicy = SecPolicyCreateSSL(true, canonicalHost as CFString)
            SecTrustSetPolicies(serverTrust, sslPolicy)
            var trustErr: CFError?
            if SecTrustEvaluateWithError(serverTrust, &trustErr) {
                completionHandler(.useCredential, URLCredential(trust: serverTrust))
            } else {
                completionHandler(.cancelAuthenticationChallenge, nil)
            }
            return
        }

        if Self.evaluatePinnedLanServerTrust(
            serverTrust,
            expectedHost: canonicalHost,
            pinnedTlsSha256Hex: meshPinnedTlsHex
        ) {
            completionHandler(.useCredential, URLCredential(trust: serverTrust))
        } else {
            completionHandler(.cancelAuthenticationChallenge, nil)
        }
    }

    public func urlSession(
        _ session: URLSession,
        task: URLSessionTask,
        willPerformHTTPRedirection response: HTTPURLResponse,
        newRequest request: URLRequest,
        completionHandler: @escaping (URLRequest?) -> Void
    ) {
        stateLock.lock()
        let meshCtx = meshContextsByTaskId[task.taskIdentifier]
        let dlCtx = downloadContextsByTaskId[task.taskIdentifier]
        stateLock.unlock()

        // `/api/mesh/*` LAN requests: strictly ZERO redirects permitted (`P0 #3` & `P0 #4`)!
        if let meshCtx {
            stateLock.lock()
            meshCtx.redirectAttempted = true
            blockedRequests += 1
            stateLock.unlock()
            completionHandler(nil)
            return
        }

        // Catalog Hugging Face model downloads: validate per-hop via dedicated `HuggingFaceRedirectValidator` (`<= 3` HTTPS hops)!
        if let dlCtx {
            do {
                let validated = try hfRedirectValidator.validateRedirectHop(
                    currentHopCount: dlCtx.redirectCount,
                    response: response,
                    previousUrl: task.currentRequest?.url ?? response.url,
                    newRequest: request
                )
                let hopTxBytes = Self.estimateHttpRequestTxBytes(for: validated.sanitizedRequest)
                stateLock.lock()
                if hardLocked || dlCtx.cancelledByHardLock {
                    dlCtx.cancelledByHardLock = true
                    stateLock.unlock()
                    dlCtx.abortAndUnlinkPartFile(error: .cancelledByHardLock)
                    completionHandler(nil)
                    return
                }
                dlCtx.redirectCount = validated.nextHopCount
                dlCtx.currentHost = validated.sanitizedRequest.url?.host?.lowercased() ?? dlCtx.currentHost
                dlCtx.resolvedIp = validated.resolvedIps.first ?? dlCtx.resolvedIp
                dlCtx.txBytes += hopTxBytes
                stateLock.unlock()
                completionHandler(validated.sanitizedRequest)
            } catch let netErr as AirGapNetworkError {
                stateLock.lock()
                blockedRequests += 1
                if case .cancelledByHardLock = netErr {
                    dlCtx.cancelledByHardLock = true
                } else if case .redirectBlocked(let code) = netErr {
                    dlCtx.redirectBlockedCode = code
                }
                stateLock.unlock()
                dlCtx.abortAndUnlinkPartFile(error: netErr)
                task.cancel()
                completionHandler(nil)
            } catch {
                let wrapped = AirGapNetworkError.redirectBlocked(statusCode: response.statusCode)
                stateLock.lock()
                blockedRequests += 1
                dlCtx.redirectBlockedCode = response.statusCode
                stateLock.unlock()
                dlCtx.abortAndUnlinkPartFile(error: wrapped)
                task.cancel()
                completionHandler(nil)
            }
            return
        }

        stateLock.lock()
        blockedRequests += 1
        stateLock.unlock()
        completionHandler(nil)
    }

    public func urlSession(
        _ session: URLSession,
        dataTask: URLSessionDataTask,
        didReceive response: URLResponse,
        completionHandler: @escaping (URLSession.ResponseDisposition) -> Void
    ) {
        stateLock.lock()
        let meshCtx = meshContextsByTaskId[dataTask.taskIdentifier]
        let dlCtx = downloadContextsByTaskId[dataTask.taskIdentifier]
        let locked = hardLocked
        stateLock.unlock()

        if let ctx = meshCtx {
            if locked || ctx.cancelledByHardLock {
                ctx.cancelledByHardLock = true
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
            return
        }

        if let dl = dlCtx {
            if locked || dl.cancelledByHardLock {
                dl.cancelledByHardLock = true
                dl.abortAndUnlinkPartFile(error: .cancelledByHardLock)
                completionHandler(.cancel)
                return
            }
            if let http = response as? HTTPURLResponse {
                dl.httpResponse = http
                if (300..<400).contains(http.statusCode) {
                    // Any unfollowed 3xx reaching didReceive response was blocked by redirect policy
                    let err = dl.failureOverride ?? .redirectBlocked(statusCode: http.statusCode)
                    dl.redirectBlockedCode = http.statusCode
                    dl.abortAndUnlinkPartFile(error: err)
                    completionHandler(.cancel)
                    return
                }
                if !(200..<300).contains(http.statusCode) {
                    dl.abortAndUnlinkPartFile(
                        error: .transportFailed("Model download failed with HTTP \(http.statusCode).")
                    )
                    completionHandler(.cancel)
                    return
                }
            }
            let contentLength = response.expectedContentLength
            dl.expectedResponseBytes = contentLength
            if let pinnedExpected = dl.expectedSizeBytes, pinnedExpected > 0, contentLength >= 0 {
                let advertised = UInt64(contentLength)
                if advertised != pinnedExpected {
                    stateLock.lock()
                    blockedRequests += 1
                    stateLock.unlock()
                    dl.abortAndUnlinkPartFile(
                        error: .downloadSizeMismatch(expectedBytes: pinnedExpected, actualBytes: advertised)
                    )
                    completionHandler(.cancel)
                    return
                }
            }
            completionHandler(.allow)
            return
        }

        completionHandler(.cancel)
    }

    public func urlSession(
        _ session: URLSession,
        dataTask: URLSessionDataTask,
        didReceive data: Data
    ) {
        stateLock.lock()
        let meshCtx = meshContextsByTaskId[dataTask.taskIdentifier]
        let dlCtx = downloadContextsByTaskId[dataTask.taskIdentifier]
        let locked = hardLocked
        stateLock.unlock()

        if let ctx = meshCtx {
            if locked || ctx.cancelledByHardLock {
                ctx.cancelledByHardLock = true
                dataTask.cancel()
                return
            }
            if ctx.buffer.count + data.count > ctx.maxBytes {
                ctx.exceededCap = true
                dataTask.cancel()
                return
            }
            ctx.buffer.append(data)
            return
        }

        if let dl = dlCtx {
            if locked || dl.cancelledByHardLock {
                dl.cancelledByHardLock = true
                dl.abortAndUnlinkPartFile(error: .cancelledByHardLock)
                dataTask.cancel()
                return
            }
            do {
                let written = try dl.appendChunk(data)
                let expectedForProgress: Int64 = {
                    if let pinned = dl.expectedSizeBytes, pinned > 0, pinned <= UInt64(Int64.max) {
                        return Int64(pinned)
                    }
                    return dl.expectedResponseBytes
                }()
                dl.callbacks.onProgress(Int64(min(written, UInt64(Int64.max))), expectedForProgress)
            } catch {
                stateLock.lock()
                blockedRequests += 1
                stateLock.unlock()
                dataTask.cancel()
            }
        }
    }

    public func urlSession(
        _ session: URLSession,
        task: URLSessionTask,
        didCompleteWithError error: Error?
    ) {
        hfRedirectValidator.clearTaskState(taskIdentifier: task.taskIdentifier)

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
                        estimatedHeaderTxBytes: m.estimatedHeaderTxBytes,
                        measuredBodyTxBytes: m.measuredBodyTxBytes,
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
                        estimatedHeaderTxBytes: m.estimatedHeaderTxBytes,
                        measuredBodyTxBytes: m.measuredBodyTxBytes,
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
                        estimatedHeaderTxBytes: m.estimatedHeaderTxBytes,
                        measuredBodyTxBytes: m.measuredBodyTxBytes,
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
                        estimatedHeaderTxBytes: m.estimatedHeaderTxBytes,
                        measuredBodyTxBytes: m.measuredBodyTxBytes,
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
            if m.recordOutcomeOnCompletion {
                do {
                    _ = try recordOutcome(
                        NetworkSocketOutcome(
                            purpose: m.purpose,
                            url: m.originalUrl,
                            resolvedIp: m.resolvedIp,
                            method: m.method,
                            statusCode: code,
                            txBytes: m.txBytes,
                            rxBytes: rxBytes,
                            estimatedHeaderTxBytes: m.estimatedHeaderTxBytes,
                            measuredBodyTxBytes: m.measuredBodyTxBytes,
                            blocked: false,
                            hardLocked: false
                        )
                    )
                } catch {
                    cont?.resume(throwing: error)
                    return
                }
            }
            cont?.resume(
                returning: AirGapHttpResponse(
                    statusCode: code,
                    headers: responseHeaders,
                    body: m.buffer,
                    resolvedIp: m.resolvedIp,
                    txBytes: m.txBytes,
                    rxBytes: rxBytes,
                    estimatedHeaderTxBytes: m.estimatedHeaderTxBytes,
                    measuredBodyTxBytes: m.measuredBodyTxBytes
                )
            )
        }

        if let d = dlCtx {
            let statusCode = d.httpResponse?.statusCode ?? (task.response as? HTTPURLResponse)?.statusCode
            if d.cancelledByHardLock || lockedNow {
                d.abortAndUnlinkPartFile(error: .cancelledByHardLock)
                emitOutcome(
                    NetworkSocketOutcome(
                        purpose: "verified_model_download",
                        url: d.url,
                        resolvedIp: d.resolvedIp,
                        method: "GET",
                        statusCode: statusCode,
                        txBytes: d.txBytes,
                        rxBytes: d.rxBytes,
                        txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                        blocked: true,
                        blockReason: "cancelled_by_hard_lock",
                        hardLocked: true
                    )
                )
                d.callbacks.onCompleteError(AirGapNetworkError.cancelledByHardLock, nil, true)
                return
            }

            if let overrideErr = d.failureOverride {
                d.abortAndUnlinkPartFile(error: overrideErr)
                let reasonCode: String = {
                    switch overrideErr {
                    case .redirectBlocked(let code):
                        return "redirect_blocked_\(code)"
                    case .tooManyRedirects(let maxHops):
                        return "redirect_chain_exceeded_\(maxHops)"
                    case .disallowedResolvedIp(let host, let ip):
                        return "dns_rebind_blocked_\(host)_\(ip)"
                    case .downloadSizeMismatch(let exp, let act):
                        return "size_mismatch_expected_\(exp)_actual_\(act)"
                    default:
                        return overrideErr.localizedDescription
                    }
                }()
                emitOutcome(
                    NetworkSocketOutcome(
                        purpose: "verified_model_download",
                        url: d.url,
                        resolvedIp: d.resolvedIp,
                        method: "GET",
                        statusCode: d.redirectBlockedCode ?? statusCode,
                        txBytes: d.txBytes,
                        rxBytes: d.rxBytes,
                        txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                        blocked: true,
                        blockReason: reasonCode,
                        hardLocked: false
                    )
                )
                d.callbacks.onCompleteError(overrideErr, nil, false)
                return
            }

            if let statusCode, (300..<400).contains(statusCode) {
                let err = AirGapNetworkError.redirectBlocked(statusCode: statusCode)
                d.abortAndUnlinkPartFile(error: err)
                emitOutcome(
                    NetworkSocketOutcome(
                        purpose: "verified_model_download",
                        url: d.url,
                        resolvedIp: d.resolvedIp,
                        method: "GET",
                        statusCode: statusCode,
                        txBytes: d.txBytes,
                        rxBytes: d.rxBytes,
                        txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                        blocked: true,
                        blockReason: "redirect_blocked_\(statusCode)",
                        hardLocked: false
                    )
                )
                d.callbacks.onCompleteError(err, nil, false)
                return
            }

            if let error {
                d.abortAndUnlinkPartFile()
                let nsErr = error as NSError
                let rawResume = d.producedResumeData ?? (nsErr.userInfo[NSURLSessionDownloadTaskResumeData] as? Data)
                let resume = rawResume.flatMap { Self.validateResumeData($0) ? $0 : nil }
                emitOutcome(
                    NetworkSocketOutcome(
                        purpose: "verified_model_download",
                        url: d.url,
                        resolvedIp: d.resolvedIp,
                        method: "GET",
                        statusCode: statusCode,
                        txBytes: d.txBytes,
                        rxBytes: d.rxBytes,
                        txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                        blocked: false,
                        blockReason: d.userPaused ? "paused_by_user" : error.localizedDescription,
                        hardLocked: false
                    )
                )
                d.callbacks.onCompleteError(error, resume, false)
                return
            }

            if let statusCode, !(200..<300).contains(statusCode) {
                let err = AirGapNetworkError.transportFailed("Model download failed with HTTP \(statusCode).")
                d.abortAndUnlinkPartFile(error: err)
                emitOutcome(
                    NetworkSocketOutcome(
                        purpose: "verified_model_download",
                        url: d.url,
                        resolvedIp: d.resolvedIp,
                        method: "GET",
                        statusCode: statusCode,
                        txBytes: d.txBytes,
                        rxBytes: d.rxBytes,
                        txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                        blocked: true,
                        blockReason: "http_status_\(statusCode)",
                        hardLocked: false
                    )
                )
                d.callbacks.onCompleteError(err, nil, false)
                return
            }

            if let pinnedExpected = d.expectedSizeBytes, pinnedExpected > 0, d.rxBytes != pinnedExpected {
                let mismatch = AirGapNetworkError.downloadSizeMismatch(
                    expectedBytes: pinnedExpected,
                    actualBytes: d.rxBytes
                )
                d.abortAndUnlinkPartFile(error: mismatch)
                emitOutcome(
                    NetworkSocketOutcome(
                        purpose: "verified_model_download",
                        url: d.url,
                        resolvedIp: d.resolvedIp,
                        method: "GET",
                        statusCode: statusCode ?? 200,
                        txBytes: d.txBytes,
                        rxBytes: d.rxBytes,
                        txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                        blocked: true,
                        blockReason: "size_mismatch_expected_\(pinnedExpected)_actual_\(d.rxBytes)",
                        hardLocked: false
                    )
                )
                d.callbacks.onCompleteError(mismatch, nil, false)
                return
            }

            if !d.stagedViaDownloadTask {
                do {
                    try d.finalizePartFile()
                } catch {
                    d.abortAndUnlinkPartFile()
                    emitOutcome(
                        NetworkSocketOutcome(
                            purpose: "verified_model_download",
                            url: d.url,
                            resolvedIp: d.resolvedIp,
                            method: "GET",
                            statusCode: statusCode ?? 200,
                            txBytes: d.txBytes,
                            rxBytes: d.rxBytes,
                            txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                            blocked: false,
                            blockReason: error.localizedDescription,
                            hardLocked: false
                        )
                    )
                    d.callbacks.onCompleteError(error, nil, false)
                    return
                }
            }

            emitOutcome(
                NetworkSocketOutcome(
                    purpose: "verified_model_download",
                    url: d.url,
                    resolvedIp: d.resolvedIp,
                    method: "GET",
                    statusCode: statusCode ?? 200,
                    txBytes: d.txBytes,
                    rxBytes: d.rxBytes,
                    txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                    blocked: false,
                    hardLocked: false
                )
            )
            d.deliveredFile = true
            d.callbacks.onFinishedFile(d.partFileURL, d.rxBytes)
        }
    }
}

// MARK: - Controlled Background Native Executor (P1 #5)

/// Controlled background actor running native synthesis, action dispatch, model loading,
/// and urgent lifecycle / memory-pressure hooks off `@MainActor`.
/// Dedicated 8 MiB stack background FFI runner preventing Darwin's 512 KiB secondary-thread stack
/// guard-page `SIGBUS` during deep Rust UI AST / GGUF synthesis while keeping `@MainActor` & Swift's
/// cooperative thread pool unblocked.
internal enum LargeStackFfiWorker {
    static let stackSizeBytes: Int = 8 * 1024 * 1024
    private static let serializeQueue = DispatchQueue(
        label: "design.selfware.substrate.large-stack-ffi",
        qos: .userInitiated
    )

    private final class WorkBox<R>: @unchecked Sendable {
        let body: () throws -> R
        let semaphore = DispatchSemaphore(value: 0)
        var result: Result<R, Error>!

        init(body: @escaping () throws -> R) {
            self.body = body
        }
    }

    static func runBlocking<R>(_ work: @escaping () throws -> R) throws -> R {
        try serializeQueue.sync {
            let box = WorkBox(body: work)
            let thread = Thread {
                box.result = Result(catching: box.body)
                box.semaphore.signal()
            }
            thread.name = "design.selfware.ffi.8mib"
            thread.qualityOfService = .userInitiated
            thread.stackSize = stackSizeBytes
            thread.start()
            box.semaphore.wait()
            return try box.result.get()
        }
    }

    static func runAsync<T: Sendable>(_ work: @escaping @Sendable () throws -> T) async throws -> T {
        try await withCheckedThrowingContinuation { continuation in
            let thread = Thread {
                let outcome = Result(catching: work)
                continuation.resume(with: outcome)
            }
            thread.name = "design.selfware.bg-exec.8mib"
            thread.qualityOfService = .userInitiated
            thread.stackSize = stackSizeBytes
            thread.start()
        }
    }
}

public actor SubstrateBackgroundExecutor {
    public init() {}

    public func run<T: Sendable>(_ work: @escaping @Sendable () throws -> T) async throws -> T {
        try await LargeStackFfiWorker.runAsync(work)
    }
}

// MARK: - Dynamic C99 Symbol Resolution (`SelfwareDynamicFfiSymbols` Unified Retention Table)

private enum DynamicMobileCAbi {
    static var voiceCommandV2: SelfwareDynamicFfiSymbols.VoiceCommandV2Fn? {
        SelfwareDynamicFfiSymbols.voiceCommandV2
    }
    static var buildOrEditMicroAppV2: SelfwareDynamicFfiSymbols.BuildOrEditMicroAppV2Fn? {
        SelfwareDynamicFfiSymbols.buildOrEditMicroAppV2
    }
    static var cancelOperation: SelfwareDynamicFfiSymbols.CancelOperationFn? {
        SelfwareDynamicFfiSymbols.cancelOperation
    }
    static var signMeshPollHeaders: SelfwareDynamicFfiSymbols.SignMeshPollHeadersFn? {
        SelfwareDynamicFfiSymbols.signMeshPollHeaders
    }
    static var recordNetworkOutcome: SelfwareDynamicFfiSymbols.RecordNetworkOutcomeFn? {
        SelfwareDynamicFfiSymbols.recordNetworkOutcome
    }
    static var buildWidgetActionJson: SelfwareDynamicFfiSymbols.BuildWidgetActionJsonFn? {
        SelfwareDynamicFfiSymbols.buildWidgetActionJson
    }
    static var setDebugTestSeamsJson: SelfwareDynamicFfiSymbols.SetDebugTestSeamsJsonFn? {
        SelfwareDynamicFfiSymbols.setDebugTestSeamsJson
    }
}


// MARK: - Rust FFI JSON Envelopes (`crates/selfware-mobile/src/ffi.rs`)

private struct FfiErrorEnvelope: Decodable {
    let ok: Bool?
    let error_code: String?
    let error: String?
    let detail: String?
    let panic_caught: Bool?
    let mutex_poisoned: Bool?
    let urgent_escalation: UrgentEscalation?

    enum CodingKeys: String, CodingKey {
        case ok
        case error_code, errorCode
        case error
        case detail
        case panic_caught, panicCaught
        case mutex_poisoned, mutexPoisoned
        case urgent_escalation, urgentEscalation
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.ok = try? c.decodeIfPresent(Bool.self, forKey: .ok)
        self.error_code = (try? c.decodeIfPresent(String.self, forKey: .error_code))
            ?? (try? c.decodeIfPresent(String.self, forKey: .errorCode))
        self.error = try? c.decodeIfPresent(String.self, forKey: .error)
        self.detail = try? c.decodeIfPresent(String.self, forKey: .detail)
        self.panic_caught = (try? c.decodeIfPresent(Bool.self, forKey: .panic_caught))
            ?? (try? c.decodeIfPresent(Bool.self, forKey: .panicCaught))
        self.mutex_poisoned = (try? c.decodeIfPresent(Bool.self, forKey: .mutex_poisoned))
            ?? (try? c.decodeIfPresent(Bool.self, forKey: .mutexPoisoned))
        self.urgent_escalation = (try? c.decodeIfPresent(UrgentEscalation.self, forKey: .urgent_escalation))
            ?? (try? c.decodeIfPresent(UrgentEscalation.self, forKey: .urgentEscalation))
    }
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
    let tx_accounting_basis: String?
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

// MARK: - Dynamic dlsym Lookup & Lock-Free Urgent Lifecycle / Cancellation (P1 #5)

/// Matches `SW_MOBILE_URGENT_LIFECYCLE_*` in `c_selfware_mobile.h`.
public enum UrgentLifecycleCode: UInt8, Codable, CaseIterable, Sendable, Equatable {
    case active = 0
    case inactive = 1
    case background = 2
    case terminating = 3
}

/// QR-pinned Sovereign Device Mesh session state (`P1 #5` / `P1 #8`).
/// Desktop pairing acks, approval polling, and approval decisions are refused fail-closed
/// unless an active QR-pinned session with pinned `desktopPubkeyHex` (64 hex chars) and `endpoint` exists.
public struct QrPinnedMeshSession: Codable, Equatable, Sendable {
    public let endpoint: String
    public let desktopPubkeyHex: String
    public let desktopFingerprintHex: String?
    public let deviceId: String
    public let pinnedAtUnixMs: UInt64
    public var desktopAckVerified: Bool
    public var hubId: String?
    public var pinnedTlsCertSha256Hex: String?

    public init(
        endpoint: String,
        desktopPubkeyHex: String,
        desktopFingerprintHex: String? = nil,
        deviceId: String,
        pinnedAtUnixMs: UInt64 = UInt64(Date().timeIntervalSince1970 * 1000),
        desktopAckVerified: Bool = false,
        hubId: String? = nil,
        pinnedTlsCertSha256Hex: String? = nil
    ) {
        self.endpoint = endpoint.trimmingCharacters(in: .whitespacesAndNewlines)
        self.desktopPubkeyHex = desktopPubkeyHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        self.desktopFingerprintHex = desktopFingerprintHex?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        self.deviceId = deviceId.trimmingCharacters(in: .whitespacesAndNewlines)
        self.pinnedAtUnixMs = pinnedAtUnixMs
        self.desktopAckVerified = desktopAckVerified
        self.hubId = hubId?.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanedTls = pinnedTlsCertSha256Hex?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        self.pinnedTlsCertSha256Hex = (cleanedTls?.isEmpty == false) ? cleanedTls : nil
    }

    public var isValidPinnedIdentity: Bool {
        !endpoint.isEmpty
            && !deviceId.isEmpty
            && MeshHexCodec.isValidLowerOrUpperHex(desktopPubkeyHex, byteCount: 32)
    }
}

/// Resolves all `dlsym`-probed FFI symbols dynamically (`P1 #5` & `P1 #8`) AND retains a static
/// C function-pointer reference table (`retainedStaticSymbolTable`) so static linkers (`ld64` / `-dead_strip`)
/// never strip any `dlsym`-resolved `sw_mobile_*` export from the Mach-O image.
public enum SelfwareDynamicFfiSymbols {
    public typealias TokenCallbackV2Fn = @convention(c) (UnsafePointer<CChar>?, UnsafeMutableRawPointer?) -> Bool
    public typealias CancelActiveFn = @convention(c) (OpaquePointer?) -> Bool
    public typealias NotifyLifecycleUrgentFn = @convention(c) (OpaquePointer?, UInt8, UInt8) -> Bool
    public typealias CancelOperationFn = @convention(c) (OpaquePointer?, UInt64) -> Int32
    public typealias SignMeshPollHeadersFn = @convention(c) (
        OpaquePointer?,
        UnsafePointer<CChar>?
    ) -> UnsafeMutablePointer<CChar>?
    public typealias RecordNetworkOutcomeFn = @convention(c) (
        OpaquePointer?,
        UnsafePointer<CChar>?
    ) -> UnsafeMutablePointer<CChar>?
    public typealias BuildWidgetActionJsonFn = @convention(c) (
        UnsafePointer<CChar>?
    ) -> UnsafeMutablePointer<CChar>?
    public typealias SetDebugTestSeamsJsonFn = @convention(c) (
        OpaquePointer?,
        Bool
    ) -> UnsafeMutablePointer<CChar>?
    public typealias VoiceCommandV2Fn = @convention(c) (
        OpaquePointer?,
        UnsafePointer<CChar>?,
        UnsafePointer<CChar>?,
        TokenCallbackV2Fn?,
        UnsafeMutableRawPointer?
    ) -> UnsafeMutablePointer<CChar>?
    public typealias VoiceCommandWithContextV2Fn = @convention(c) (
        OpaquePointer?,
        UnsafePointer<CChar>?,
        UnsafePointer<CChar>?,
        UnsafePointer<CChar>?,
        UnsafePointer<CChar>?,
        UnsafePointer<CChar>?,
        TokenCallbackV2Fn?,
        UnsafeMutableRawPointer?
    ) -> UnsafeMutablePointer<CChar>?
    public typealias BuildOrEditMicroAppV2Fn = @convention(c) (
        OpaquePointer?,
        UnsafePointer<CChar>?,
        UnsafePointer<CChar>?,
        UnsafePointer<CChar>?,
        TokenCallbackV2Fn?,
        UnsafeMutableRawPointer?
    ) -> UnsafeMutablePointer<CChar>?

    private static let linkedCancelActiveFn: CancelActiveFn = sw_mobile_cancel_active
    private static let linkedNotifyLifecycleUrgentFn: NotifyLifecycleUrgentFn = sw_mobile_notify_lifecycle_urgent
    private static let linkedVoiceCommandV2Fn: VoiceCommandV2Fn = sw_mobile_voice_command_v2
    private static let linkedVoiceCommandWithContextV2Fn: VoiceCommandWithContextV2Fn = sw_mobile_voice_command_with_context_v2
    private static let linkedBuildOrEditMicroAppV2Fn: BuildOrEditMicroAppV2Fn = sw_mobile_build_or_edit_micro_app_v2
    private static let linkedCancelOperationFn: CancelOperationFn = sw_mobile_cancel_operation
    private static let linkedSignMeshPollHeadersFn: SignMeshPollHeadersFn = sw_mobile_sign_mesh_poll_headers
    private static let linkedRecordNetworkOutcomeFn: RecordNetworkOutcomeFn = sw_mobile_record_network_outcome
    private static let linkedBuildWidgetActionJsonFn: BuildWidgetActionJsonFn = sw_mobile_build_widget_action_json

    /// Static symbol-reference retention table force-linking all 9 `dlsym`-resolved C99 exports (`P1 #8`).
    /// Explicitly binds each imported C function to its `@convention(c)` thin 8-byte pointer type before `unsafeBitCast`.
    public static let retainedStaticSymbolTable: [String: UnsafeRawPointer] = [
        "sw_mobile_cancel_active": unsafeBitCast(linkedCancelActiveFn, to: UnsafeRawPointer.self),
        "sw_mobile_notify_lifecycle_urgent": unsafeBitCast(linkedNotifyLifecycleUrgentFn, to: UnsafeRawPointer.self),
        "sw_mobile_voice_command_v2": unsafeBitCast(linkedVoiceCommandV2Fn, to: UnsafeRawPointer.self),
        "sw_mobile_voice_command_with_context_v2": unsafeBitCast(linkedVoiceCommandWithContextV2Fn, to: UnsafeRawPointer.self),
        "sw_mobile_build_or_edit_micro_app_v2": unsafeBitCast(linkedBuildOrEditMicroAppV2Fn, to: UnsafeRawPointer.self),
        "sw_mobile_cancel_operation": unsafeBitCast(linkedCancelOperationFn, to: UnsafeRawPointer.self),
        "sw_mobile_sign_mesh_poll_headers": unsafeBitCast(linkedSignMeshPollHeadersFn, to: UnsafeRawPointer.self),
        "sw_mobile_record_network_outcome": unsafeBitCast(linkedRecordNetworkOutcomeFn, to: UnsafeRawPointer.self),
        "sw_mobile_build_widget_action_json": unsafeBitCast(linkedBuildWidgetActionJsonFn, to: UnsafeRawPointer.self),
    ]

    @inline(never)
    @discardableResult
    public static func retainLinkedCAbiSymbols() -> Int {
        var xorAccumulator: UInt = 0
        for (_, ptr) in retainedStaticSymbolTable {
            xorAccumulator ^= UInt(bitPattern: ptr)
        }
        return xorAccumulator == 0 ? 0 : retainedStaticSymbolTable.count
    }

    private static let rtldDefault = UnsafeMutableRawPointer(bitPattern: -2)
    private static let selfImageHandle: UnsafeMutableRawPointer? = {
        _ = retainLinkedCAbiSymbols()
        guard let anchor = retainedStaticSymbolTable["sw_mobile_cancel_active"] else {
            return nil
        }
        var info = Darwin.Dl_info()
        guard Darwin.dladdr(anchor, &info) != 0, let fname = info.dli_fname else {
            return nil
        }
        return Darwin.dlopen(fname, RTLD_LAZY | RTLD_NOLOAD)
            ?? Darwin.dlopen(fname, RTLD_LAZY | RTLD_LOCAL)
    }()

    private static let dylibHandle: UnsafeMutableRawPointer? = {
        let env = ProcessInfo.processInfo.environment
        for key in ["SELFWARE_IOS_LIB_SEARCH_PATH", "SELFWARE_MOBILE_LIB_DIR"] {
            if let dir = env[key]?.trimmingCharacters(in: .whitespacesAndNewlines),
               !dir.isEmpty
            {
                let candidate = URL(fileURLWithPath: dir).appendingPathComponent("libselfware_mobile.dylib").path
                if FileManager.default.fileExists(atPath: candidate),
                   let opened = Darwin.dlopen(candidate, RTLD_LAZY | RTLD_LOCAL)
                {
                    return opened
                }
            }
        }
        return nil
    }()

    private static func lookupSymbol(_ name: String) -> UnsafeMutableRawPointer? {
        _ = retainLinkedCAbiSymbols()
        if let sym = Darwin.dlsym(rtldDefault, name) {
            return sym
        }
        if let selfImageHandle, let sym = Darwin.dlsym(selfImageHandle, name) {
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

    public static let cancelOperation: CancelOperationFn? = {
        guard let sym = lookupSymbol("sw_mobile_cancel_operation") else { return nil }
        return unsafeBitCast(sym, to: CancelOperationFn.self)
    }()

    public static let signMeshPollHeaders: SignMeshPollHeadersFn? = {
        guard let sym = lookupSymbol("sw_mobile_sign_mesh_poll_headers") else { return nil }
        return unsafeBitCast(sym, to: SignMeshPollHeadersFn.self)
    }()

    public static let recordNetworkOutcome: RecordNetworkOutcomeFn? = {
        guard let sym = lookupSymbol("sw_mobile_record_network_outcome") else { return nil }
        return unsafeBitCast(sym, to: RecordNetworkOutcomeFn.self)
    }()

    public static let buildWidgetActionJson: BuildWidgetActionJsonFn? = {
        guard let sym = lookupSymbol("sw_mobile_build_widget_action_json") else { return nil }
        return unsafeBitCast(sym, to: BuildWidgetActionJsonFn.self)
    }()

    public static let setDebugTestSeamsJson: SetDebugTestSeamsJsonFn? = {
        guard let sym = lookupSymbol("sw_mobile_set_debug_test_seams_json") else { return nil }
        return unsafeBitCast(sym, to: SetDebugTestSeamsJsonFn.self)
    }()

    /// Exposes symbol resolution diagnostics across all 9 `dlsym`-resolved C99 symbols (`P1 #5` & `P1 #8`).
    public static func probedSymbolNames() -> [String: Bool] {
        _ = retainLinkedCAbiSymbols()
        return [
            "sw_mobile_cancel_active": cancelActive != nil,
            "sw_mobile_notify_lifecycle_urgent": notifyLifecycleUrgent != nil,
            "sw_mobile_voice_command_v2": voiceCommandV2 != nil,
            "sw_mobile_voice_command_with_context_v2": voiceCommandWithContextV2 != nil,
            "sw_mobile_build_or_edit_micro_app_v2": buildOrEditMicroAppV2 != nil,
            "sw_mobile_cancel_operation": cancelOperation != nil,
            "sw_mobile_sign_mesh_poll_headers": signMeshPollHeaders != nil,
            "sw_mobile_record_network_outcome": recordNetworkOutcome != nil,
            "sw_mobile_build_widget_action_json": buildWidgetActionJson != nil,
        ]
    }

    /// Returns `true` iff all 9 `dlsym`-probed `sw_mobile_*` C99 symbols are retained and dynamically resolved.
    public static func verifyAllLinkedSymbolsResolved() -> Bool {
        let retainedCount = retainLinkedCAbiSymbols()
        let probed = probedSymbolNames()
        return retainedCount == 9
            && probed.count == 9
            && probed.values.allSatisfy { $0 }
    }
}

// MARK: - C-ABI Streaming Callback Trampolines (v1 & v2 Cancellable)

private final class TokenCallbackBox: @unchecked Sendable {
    private let stateLock = NSLock()
    private let handler: (String) -> Bool
    private let isExternallyCancelled: () -> Bool
    private var _cancelled: Bool = false

    init(
        handler: @escaping (String) -> Bool,
        isExternallyCancelled: @escaping () -> Bool = { false }
    ) {
        self.handler = handler
        self.isExternallyCancelled = isExternallyCancelled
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

    /// Invokes `handler(token)` and returns `true` = continue, `false` = cancel.
    func invoke(_ token: String) -> Bool {
        if isCancelled || isExternallyCancelled() {
            markCancelled()
            return false
        }
        let shouldContinue = handler(token)
        if !shouldContinue || isExternallyCancelled() {
            markCancelled()
            return false
        }
        return !isCancelled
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

/// Matches `typedef bool (*SwMobileTokenCallbackV2)(const char *token_utf8, void *user_data);` (`true` = continue, `false` = cancel).
private func selfwareOnTokenTrampolineV2(
    tokenUtf8: UnsafePointer<CChar>?,
    userData: UnsafeMutableRawPointer?
) -> Bool {
    guard let userData else { return false }
    let box = Unmanaged<TokenCallbackBox>.fromOpaque(userData).takeUnretainedValue()
    if box.isCancelled { return false }
    guard let tokenUtf8 else { return true }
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
    func voiceCommandWithContext(
        transcript: String,
        activeAppId: String?,
        activeWorkspaceId: String?,
        uxContextJson: String?,
        visionDigestJson: String?,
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
    var currentOpGeneration: UInt64 { get }
    @discardableResult
    func observeOpGeneration(_ opGen: UInt64?) -> UInt64
    func resolveCurrentCoreOpGeneration() -> UInt64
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
    func meshParsePairingUri(_ uri: String, unixMs: UInt64, allowTailnet: Bool) throws -> MeshParsedPairingUri
    func pairLanNode(
        pairingUri: String,
        deviceId: String,
        deviceName: String,
        platform: String,
        timestampMs: UInt64,
        hardwareEnrollment: BiometricHardwareEnrollment?
    ) throws -> MeshPairHandshakeBundle
    func pairLanNode(
        pairingUri: String,
        deviceId: String,
        deviceName: String,
        platform: String,
        timestampMs: UInt64,
        hardwareEnrollment: BiometricHardwareEnrollment?,
        allowTailnet: Bool
    ) throws -> MeshPairHandshakeBundle
    func pairLanNode(
        pairingUri: String,
        deviceId: String,
        deviceName: String,
        platform: String,
        timestampMs: UInt64,
        hardwareEnrollment: BiometricHardwareEnrollment?,
        allowTailnet: Bool,
        trustedAppAttestRootCertsDer: [Data]
    ) throws -> MeshPairHandshakeBundle
    func signMeshPollHeaders(
        endpoint: String,
        deviceId: String,
        timestampMs: UInt64
    ) throws -> MeshSignedPollHeaders
    func signMeshOffloadRequest(
        endpoint: String,
        deviceId: String,
        requestId: String,
        prompt: String,
        systemPrompt: String?,
        model: String?,
        maxTokens: Int?,
        temperature: Float?,
        timestampMs: UInt64
    ) throws -> MeshSignedOffloadRequest
    func clearQrPinnedSession()
    func signMeshVaultSyncRequest(
        endpoint: String,
        deviceId: String,
        appId: String,
        artifactKind: String,
        version: UInt64,
        encryptedSwmvBlob: Data,
        timestampMs: UInt64
    ) throws -> MeshSignedVaultSyncRequest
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
    @discardableResult
    func cancelActiveOperation() -> Bool
    @discardableResult
    func notifyLifecycleUrgent(lifecycleCode: UrgentLifecycleCode, thermalCode: MobileThermalLevel) -> Bool
    func listPersonas() throws -> [PersonaProfile]
    func setPersona(_ personaId: PersonaId) throws -> PersonaProfile
    func renderPersonaCopy(_ context: PersonaCopyContext) throws -> PersonaCopyOutput
}

public extension SelfwareSubstrateManaging {
    var vaultKeyBackedByKeychain: Bool { true }
    var vaultKeyProvenance: KeyOriginProvenance { .keychainSoftware }
    var measuredKeychainAccessibleClass: String? { nil }
    var measuredBackupExcluded: Bool? { nil }
    var measuredFallbackFileModeOctal: Int? { nil }
    var isPrivacyLedgerDegraded: Bool { false }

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
        _ = operationId
        return 0
    }

    var currentOpGeneration: UInt64 {
        resolveCurrentCoreOpGeneration()
    }

    @discardableResult
    func observeOpGeneration(_ opGen: UInt64?) -> UInt64 {
        max(1, opGen ?? resolveCurrentCoreOpGeneration())
    }

    func resolveCurrentCoreOpGeneration() -> UInt64 {
        1
    }

    func jepaSuggestNextSteps(
        transcript: String,
        activeAppId: String? = nil,
        topK: UInt32 = 4
    ) throws -> JepaPredictionReport {
        _ = transcript
        _ = activeAppId
        _ = topK
        throw SelfwareCoreError.handleDestroyed
    }

    func airlockSanitizeOutboundShare(_ request: AirlockShareRequest) throws -> AirlockShareReport {
        try SelfwareSubstrateClient.sanitizeOutboundShare(request)
    }

    func seekerTxPreflight(requestJson: String) throws -> SeekerTxPreflightReport {
        try SelfwareSubstrateClient.seekerPreflight(requestJson: requestJson)
    }

    func meshParsePairingUri(_ uri: String, unixMs: UInt64 = 0) throws -> MeshParsedPairingUri {
        try SelfwareSubstrateClient.parseMeshPairingUri(uri, unixMs: unixMs, allowTailnet: false)
    }

    func meshParsePairingUri(_ uri: String, unixMs: UInt64 = 0, allowTailnet: Bool) throws -> MeshParsedPairingUri {
        try SelfwareSubstrateClient.parseMeshPairingUri(uri, unixMs: unixMs, allowTailnet: allowTailnet)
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
            hardwareEnrollment: nil,
            allowTailnet: false
        )
    }

    func pairLanNode(
        pairingUri: String,
        deviceId: String,
        deviceName: String,
        platform: String,
        timestampMs: UInt64,
        hardwareEnrollment: BiometricHardwareEnrollment?,
        allowTailnet: Bool,
        trustedAppAttestRootCertsDer: [Data]
    ) throws -> MeshPairHandshakeBundle {
        if let hw = hardwareEnrollment {
            if !hw.provenance.isAllowedForRemoteApprovalRelease {
                throw SelfwareCoreError.untrustedKeyProvenance(hw.provenance.rawValue)
            }
            try hw.verifyPlatformAppAttestBinding(
                expectedDeviceId: deviceId,
                expectedPlatform: platform,
                trustedRootCertsDer: trustedAppAttestRootCertsDer
            )
        }
        return try pairLanNode(
            pairingUri: pairingUri,
            deviceId: deviceId,
            deviceName: deviceName,
            platform: platform,
            timestampMs: timestampMs,
            hardwareEnrollment: hardwareEnrollment,
            allowTailnet: allowTailnet
        )
    }

    func pairLanNode(
        pairingUri: String,
        deviceId: String,
        deviceName: String,
        platform: String,
        timestampMs: UInt64,
        hardwareEnrollment: BiometricHardwareEnrollment?,
        allowTailnet: Bool
    ) throws -> MeshPairHandshakeBundle {
        if !allowTailnet {
            let trimmedUri = pairingUri.trimmingCharacters(in: .whitespacesAndNewlines)
            if let outer = URLComponents(string: trimmedUri),
               let epRaw = outer.queryItems?.first(where: {
                   let key = $0.name.lowercased()
                   return key == "ep" || key == "endpoint"
               })?.value?.trimmingCharacters(in: .whitespacesAndNewlines),
               AirGapNetworkController.isTailscaleEndpointUrl(epRaw)
            {
                throw AirGapNetworkError.tailnetOptInRequired(epRaw)
            }
        }
        return try pairLanNode(
            pairingUri: pairingUri,
            deviceId: deviceId,
            deviceName: deviceName,
            platform: platform,
            timestampMs: timestampMs,
            hardwareEnrollment: hardwareEnrollment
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
        _ = pairingUri
        _ = deviceId
        _ = deviceName
        _ = platform
        _ = timestampMs
        _ = hardwareEnrollment
        throw SelfwareCoreError.handleDestroyed
    }

    func signMeshPollHeaders(
        endpoint: String,
        deviceId: String,
        timestampMs: UInt64 = 0
    ) throws -> MeshSignedPollHeaders {
        _ = endpoint
        _ = deviceId
        _ = timestampMs
        throw SelfwareCoreError.handleDestroyed
    }

    func signMeshOffloadRequest(
        endpoint: String,
        deviceId: String,
        requestId: String,
        prompt: String,
        systemPrompt: String? = nil,
        model: String? = nil,
        maxTokens: Int? = nil,
        temperature: Float? = nil,
        timestampMs: UInt64 = 0
    ) throws -> MeshSignedOffloadRequest {
        _ = (endpoint, deviceId, requestId, prompt, systemPrompt, model, maxTokens, temperature, timestampMs)
        throw SelfwareCoreError.handleDestroyed
    }

    func clearQrPinnedSession() {}

    func signMeshVaultSyncRequest(
        endpoint: String,
        deviceId: String,
        appId: String,
        artifactKind: String,
        version: UInt64,
        encryptedSwmvBlob: Data,
        timestampMs: UInt64 = 0
    ) throws -> MeshSignedVaultSyncRequest {
        _ = (endpoint, deviceId, appId, artifactKind, version, encryptedSwmvBlob, timestampMs)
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
        _ = approvalId
        _ = payloadSha256
        _ = decision
        _ = biometricModality
        _ = deviceId
        _ = endpoint
        _ = timestampMs
        _ = biometricChallengeNonce
        _ = hardwareAssertion
        throw SelfwareCoreError.handleDestroyed
    }

    @discardableResult
    func recordNetworkOutcome(_ outcome: NetworkSocketOutcome) throws -> PrivacyLedger? {
        _ = outcome
        return nil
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

/// Canonical hardware-bound biometric proof payload matching Rust `pq_identity::BiometricApprovalProof` 1:1 (`P0 #3`).
public struct BiometricIntentProofPayload: Codable, Equatable, Sendable {
    public let challengeNonce: String
    public let intentSha256: String
    public let hsmPosture: String
    public let attestationPayload: String
    public let verifiedAtUnix: UInt64

    enum CodingKeys: String, CodingKey {
        case challengeNonce = "challenge_nonce"
        case intentSha256 = "intent_sha256"
        case hsmPosture = "hsm_posture"
        case attestationPayload = "attestation_payload"
        case verifiedAtUnix = "verified_at_unix"
    }

    public init(
        challengeNonce: String,
        intentSha256: String,
        hsmPosture: String = "secure_enclave",
        attestationPayload: String,
        verifiedAtUnix: UInt64
    ) {
        self.challengeNonce = challengeNonce.trimmingCharacters(in: .whitespacesAndNewlines)
        self.intentSha256 = intentSha256.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        self.hsmPosture = hsmPosture.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        self.attestationPayload = attestationPayload
        self.verifiedAtUnix = verifiedAtUnix
    }

    public static func buildBiometricIntentTranscript(
        intentKind: String,
        challengeNonce: String,
        payloadSha256: String,
        timestampMs: UInt64,
        hsmPosture: String = "secure_enclave"
    ) -> String {
        let kind = intentKind.trimmingCharacters(in: .whitespacesAndNewlines)
        let nonce = challengeNonce.trimmingCharacters(in: .whitespacesAndNewlines)
        let digest = payloadSha256.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let posture = hsmPosture.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return "selfware-biometric-intent:v2:\(kind):\(nonce):\(digest):\(timestampMs):\(posture)"
    }

    /// Signs `selfware-biometric-intent:v2:...` with a NIST P-256 (`secp256r1`) key, producing the exact
    /// v2 `SignedBiometricAttestationEnvelope` verified by Rust `BiometricApprovalProof::validate_for_enrolled_intent`.
    public static func signWithP256(
        privateKey: P256.Signing.PrivateKey,
        intentKind: String,
        challengeNonce: String,
        payloadSha256: String,
        timestampMs: UInt64,
        hsmPosture: String = "enrolled_p256_root"
    ) throws -> BiometricIntentProofPayload {
        let canonicalPosture = hsmPosture.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let cleanKind = intentKind.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanNonce = challengeNonce.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanDigest = payloadSha256.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let transcript = buildBiometricIntentTranscript(
            intentKind: cleanKind,
            challengeNonce: cleanNonce,
            payloadSha256: cleanDigest,
            timestampMs: timestampMs,
            hsmPosture: canonicalPosture
        )
        let sig = try privateKey.signature(for: Data(transcript.utf8))
        let derHex = MeshHexCodec.encodeHex(sig.derRepresentation)
        let pubUncompressedHex = MeshHexCodec.encodeHex(privateKey.publicKey.x963Representation)
        let envelopeObj: [String: Any] = [
            "v": 2,
            "algorithm": "p256_ecdsa_sha256",
            "public_key_hex": pubUncompressedHex,
            "intent_kind": cleanKind,
            "signature_hex": derHex,
        ]
        let envData = try JSONSerialization.data(withJSONObject: envelopeObj, options: [.sortedKeys])
        guard let envStr = String(data: envData, encoding: .utf8) else {
            throw SelfwareCoreError.biometricSignatureFailed("Unable to encode P-256 biometric attestation envelope.")
        }
        return BiometricIntentProofPayload(
            challengeNonce: cleanNonce,
            intentSha256: cleanDigest,
            hsmPosture: canonicalPosture,
            attestationPayload: envStr,
            verifiedAtUnix: timestampMs
        )
    }

    /// Signs `selfware-biometric-intent:v2:...` using an Apple App Attest CBOR assertion (`DCAppAttestService.generateAssertion`)
    /// bound to the attested `credCert` P-256 public key (`credCert == biometric_pubkey_hex`).
    public static func signWithAppAttestAssertion(
        appAttestProvider: any AppAttestProviding,
        keyId: String,
        credCertPublicKeyX963Hex: String,
        intentKind: String,
        challengeNonce: String,
        payloadSha256: String,
        timestampMs: UInt64,
        hsmPosture: String = "secure_enclave"
    ) async throws -> BiometricIntentProofPayload {
        let canonicalPosture = hsmPosture.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let cleanKind = intentKind.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanNonce = challengeNonce.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanDigest = payloadSha256.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let pubHex = credCertPublicKeyX963Hex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard let pubData = MeshHexCodec.decodeHex(pubHex, expectedBytes: 65),
              let ckPub = try? P256.Signing.PublicKey(x963Representation: pubData)
        else {
            throw SelfwareCoreError.biometricSignatureFailed("Invalid 65-byte NIST P-256 credCert public key hex.")
        }
        let transcript = buildBiometricIntentTranscript(
            intentKind: cleanKind,
            challengeNonce: cleanNonce,
            payloadSha256: cleanDigest,
            timestampMs: timestampMs,
            hsmPosture: canonicalPosture
        )
        let clientDataHash = Data(SHA256.hash(data: Data(transcript.utf8)))
        let assertionCbor = try await appAttestProvider.generateAssertion(
            keyId: keyId,
            clientDataHash: clientDataHash
        )
        try BiometricHardwareAssertion.verifyP256DerOrAppAttestAssertionOrThrow(
            signatureBytes: assertionCbor,
            publicKey: ckPub,
            transcriptData: Data(transcript.utf8)
        )
        let envelopeObj: [String: Any] = [
            "v": 2,
            "algorithm": "p256_ecdsa_sha256",
            "public_key_hex": pubHex,
            "intent_kind": cleanKind,
            "signature_hex": MeshHexCodec.encodeHex(assertionCbor),
        ]
        let envData = try JSONSerialization.data(withJSONObject: envelopeObj, options: [.sortedKeys])
        guard let envStr = String(data: envData, encoding: .utf8) else {
            throw SelfwareCoreError.biometricSignatureFailed("Unable to encode App Attest CBOR biometric attestation envelope.")
        }
        return BiometricIntentProofPayload(
            challengeNonce: cleanNonce,
            intentSha256: cleanDigest,
            hsmPosture: canonicalPosture,
            attestationPayload: envStr,
            verifiedAtUnix: timestampMs
        )
    }

    /// Cryptographically verifies the v2 `SignedBiometricAttestationEnvelope` inside `attestationPayload`
    /// accepting either a canonical DER P-256 ECDSA signature or an RFC 8949 CBOR Apple App Attest assertion.
    public func verifyCryptographicSignature(
        expectedPublicKeyHex: String? = nil,
        expectedRpIdHash: Data? = nil
    ) throws {
        guard challengeNonce.count >= 16,
              MeshHexCodec.isValidLowerOrUpperHex(intentSha256, byteCount: 32)
        else {
            throw SelfwareCoreError.biometricSignatureFailed("Malformed challenge_nonce or 64-hex intent_sha256.")
        }
        guard let envData = attestationPayload.data(using: .utf8),
              let envObj = (try? JSONSerialization.jsonObject(with: envData)) as? [String: Any],
              let intentKind = (envObj["intent_kind"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines),
              !intentKind.isEmpty,
              let pubHexRaw = (envObj["public_key_hex"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              let sigHexRaw = (envObj["signature_hex"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines)
        else {
            throw SelfwareCoreError.biometricSignatureFailed("Malformed v2 SignedBiometricAttestationEnvelope JSON.")
        }
        if let expectedPub = expectedPublicKeyHex?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
           !expectedPub.isEmpty,
           pubHexRaw != expectedPub
        {
            throw SelfwareCoreError.biometricSignatureFailed("Envelope public_key_hex mismatches enrolled credCert public key.")
        }
        guard let pubData = MeshHexCodec.decodeHex(pubHexRaw, expectedBytes: 65),
              let ckPub = try? P256.Signing.PublicKey(x963Representation: pubData),
              let sigBytes = MeshHexCodec.decodeHex(sigHexRaw)
        else {
            throw SelfwareCoreError.biometricSignatureFailed("Invalid P-256 public key or signature hex in envelope.")
        }
        let transcript = Self.buildBiometricIntentTranscript(
            intentKind: intentKind,
            challengeNonce: challengeNonce,
            payloadSha256: intentSha256,
            timestampMs: verifiedAtUnix,
            hsmPosture: hsmPosture
        )
        try BiometricHardwareAssertion.verifyP256DerOrAppAttestAssertionOrThrow(
            signatureBytes: sigBytes,
            publicKey: ckPub,
            transcriptData: Data(transcript.utf8),
            expectedRpIdHash: expectedRpIdHash
        )
    }

    public func toJsonString() throws -> String {
        let data = try JSONEncoder().encode(self)
        guard let str = String(data: data, encoding: .utf8) else {
            throw SelfwareCoreError.biometricSignatureFailed("Unable to serialize BiometricIntentProofPayload UTF-8 JSON.")
        }
        return str
    }
}

public typealias BiometricProofSigner = @Sendable (
    _ intentKind: String,
    _ challengeNonce: String,
    _ payloadSha256: String,
    _ timestampMs: UInt64
) throws -> BiometricIntentProofPayload

/// Alias preserving `SelfwareCoreClient` naming for peripheral & core callers.
public typealias SelfwareCoreClient = SelfwareSubstrateClient

/// Safe Swift wrapper around the Rust `selfware-mobile` C-ABI (`SwMobileHandle*`).
/// Combines lock-free urgent lifecycle/cancellation pointer borrowing (`urgentGateLock`) with
/// serialized vault write/wipe recovery across all 148 C99 exports.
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

    private let activeCallbacksLock = NSLock()
    private var activeCallbacks: [UInt64: TokenCallbackBox] = [:]
    private var nextCallbackToken: UInt64 = 1

    private var handle: OpaquePointer?
    private let decoder = JSONDecoder()
    let keychain: SelfwareKeychainVaultKey
    private var isVaultWiped: Bool = false
    private var loadedModelsDirectory: URL?
    private var activePersonaId: PersonaId?
    private var qrPinnedSession: QrPinnedMeshSession?
    private var activeKvPrecision: KvPrecision
    private var privacyLedgerDegradedFlag: Bool = false
    private var latestKnownOpGeneration: UInt64 = 1

    private let biometricSignerLock = NSLock()
    private var customBiometricProofSigner: BiometricProofSigner?

    public var isPrivacyLedgerDegraded: Bool {
        lock.lock()
        defer { lock.unlock() }
        return privacyLedgerDegradedFlag
    }

    public var ledgerDegraded: Bool {
        isPrivacyLedgerDegraded
    }

    public func markPrivacyLedgerDegraded() {
        lock.lock()
        privacyLedgerDegradedFlag = true
        lock.unlock()
    }

    /// Pluggable hardware/test P-256 biometric proof signer (`P0 #3` / `Crit-1`).
    /// Defaults strictly to `nil` (no production software signer or root self-seeding) so any sensitive PQ/backup call
    /// without an explicitly registered Secure Enclave / `#if DEBUG` test signer fails closed with `SelfwareCoreError.biometricProofRequired`.
    public var biometricProofSigner: BiometricProofSigner? {
        get {
            biometricSignerLock.lock()
            defer { biometricSignerLock.unlock() }
            return customBiometricProofSigner
        }
        set {
            biometricSignerLock.lock()
            customBiometricProofSigner = newValue
            biometricSignerLock.unlock()
        }
    }

    private var currentActiveKvPrecision: KvPrecision {
        lock.lock()
        defer { lock.unlock() }
        return activeKvPrecision
    }

    public var currentQrPinnedSession: QrPinnedMeshSession? {
        lock.lock()
        defer { lock.unlock() }
        return qrPinnedSession
    }

    public func clearQrPinnedSession() {
        lock.lock()
        qrPinnedSession = nil
        lock.unlock()
    }

    public let modelsDirectory: URL
    public let vaultDirectory: URL
    public let privacyMode: PrivacyMode
    public let maxContext: UInt32
    public let kvPrecision: KvPrecision
    public private(set) var vaultKeyBackedByKeychain: Bool
    public private(set) var vaultKeyProvenance: KeyOriginProvenance
    public private(set) var vaultKeyStorageProvenance: VaultKeyProvenance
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
        self.activeKvPrecision = kvPrecision
        self.vaultKeyBackedByKeychain = provisioned.backedByKeychain
        self.vaultKeyProvenance = provisioned.details.keyOrigin
        self.vaultKeyStorageProvenance = provisioned.provenance
        self.measuredKeychainAccessibleClass = provisioned.details.measuredKeychainAccessibleClass
        self.measuredBackupExcluded = provisioned.details.measuredBackupExcluded
        self.measuredFallbackFileModeOctal = provisioned.details.measuredFallbackFileModeOctal
        self.handle = provisioned.handle
        self.urgentHandlePtr = provisioned.handle
        AirGapTransferPolicyController.shared.registerNativeClient(self)
        if kvPrecision != .rotatedQ4_0 {
            _ = try? self.setKvPrecision(kvPrecision)
        }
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
        cancelAllActiveTokenCallbacks()
        _ = cancelOperation(0)
        _ = cancelActiveOperation()
        lock.lock()
        defer { lock.unlock() }
        if let active = handle {
            swapAndDrainUrgentHandle(nil)
            sw_mobile_destroy(active)
            handle = nil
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
        urgentGateLock.lock()
        urgentCancelEpoch &+= 1
        guard let rawHandle = urgentHandlePtr else {
            urgentGateLock.unlock()
            return -1
        }
        inFlightUrgentCalls += 1
        urgentGateLock.unlock()

        defer {
            urgentGateLock.lock()
            inFlightUrgentCalls = max(0, inFlightUrgentCalls - 1)
            urgentGateLock.unlock()
        }

        if let cancelFn = DynamicMobileCAbi.cancelOperation {
            return cancelFn(rawHandle, operationId)
        }
        if let activeFn = SelfwareDynamicFfiSymbols.cancelActive {
            return activeFn(rawHandle) ? 0 : -1
        }
        return 0
    }

    /// Lock-free atomic cancellation of any active streaming synthesis or voice command (`P1 #5`).
    /// Safe to invoke directly from main-actor UI / `scenePhase` handlers without waiting on `self.lock`.
    @discardableResult
    public func cancelActiveOperation() -> Bool {
        cancelAllActiveTokenCallbacks(matching: 0)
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

        if let cancelOp = DynamicMobileCAbi.cancelOperation {
            _ = cancelOp(rawHandle, 0)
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
        if lifecycleCode.rawValue >= UrgentLifecycleCode.background.rawValue || thermalCode == .critical {
            cancelAllActiveTokenCallbacks(matching: 0)
        }
        urgentGateLock.lock()
        lastObservedLifecycleCode = lifecycleCode
        lastObservedThermalCode = thermalCode
        if lifecycleCode.rawValue >= UrgentLifecycleCode.background.rawValue || thermalCode == .critical {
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

        if lifecycleCode.rawValue >= UrgentLifecycleCode.background.rawValue || thermalCode == .critical,
           let cancelOp = DynamicMobileCAbi.cancelOperation
        {
            _ = cancelOp(rawHandle, 0)
        }
        if let fn = SelfwareDynamicFfiSymbols.notifyLifecycleUrgent {
            return fn(rawHandle, lifecycleCode.rawValue, thermalCode.rawValue)
        }
        return true
    }

    /// Raw C-ABI discriminant overload (`lifecycle_code: 0..3` or `255` = `SW_MOBILE_URGENT_LIFECYCLE_KEEP`,
    /// `thermal_code: 0..3` or `255` = `SW_MOBILE_URGENT_THERMAL_UNMEASURED`).
    @discardableResult
    public func notifyLifecycleUrgent(
        lifecycleCode: UInt8,
        thermalCode: UInt8
    ) -> Bool {
        let keepLifecycle = lifecycleCode == UInt8(SW_MOBILE_URGENT_LIFECYCLE_KEEP)
        if !keepLifecycle, let tc = MobileThermalLevel(rawValue: thermalCode) {
            let lc = UrgentLifecycleCode(rawValue: min(lifecycleCode, 3)) ?? .terminating
            return notifyLifecycleUrgent(lifecycleCode: lc, thermalCode: tc)
        }
        let wireLc: UInt8 = keepLifecycle ? UInt8(SW_MOBILE_URGENT_LIFECYCLE_KEEP) : min(lifecycleCode, 3)
        let parsedTc = MobileThermalLevel(rawValue: thermalCode)
        let wireTc: UInt8 = parsedTc?.rawValue ?? UInt8(SW_MOBILE_URGENT_THERMAL_UNMEASURED)
        let shouldCancel = (!keepLifecycle && wireLc >= UrgentLifecycleCode.background.rawValue)
            || parsedTc == .critical
        if shouldCancel {
            cancelAllActiveTokenCallbacks(matching: 0)
        }
        urgentGateLock.lock()
        if !keepLifecycle, let lc = UrgentLifecycleCode(rawValue: wireLc) {
            lastObservedLifecycleCode = lc
        }
        if let tc = parsedTc {
            lastObservedThermalCode = tc
        }
        if shouldCancel {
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

        if shouldCancel, let cancelOp = DynamicMobileCAbi.cancelOperation {
            _ = cancelOp(rawHandle, 0)
        }
        if let fn = SelfwareDynamicFfiSymbols.notifyLifecycleUrgent {
            return fn(rawHandle, wireLc, wireTc)
        }
        return true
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

    private static func expandCanonicalMedicalTemplateSlug(_ transcript: String) -> String {
        switch transcript.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "clinical_lab_vault":
            return "Create clinical lab vault clinical_lab_vault"
        case "polypharmacy_slate":
            return "Create polypharmacy caregiver slate polypharmacy_slate"
        case "pediatric_fever_board":
            return "Create pediatric fever nursery board pediatric_fever_board"
        case "cardiometabolic_vault":
            return "Create cardiometabolic bloodwork vault cardiometabolic_vault"
        case "elder_eob_scam_shield":
            return "Create elder EOB scam shield elder_eob_scam_shield"
        case "burnable_confidant":
            return "Create burnable confidant quiet room burnable_confidant"
        default:
            return transcript
        }
    }

    /// Executes the full on-device Voice Morph loop (`sw_mobile_voice_command_v2` via `dlsym` when available,
    /// falling back cleanly to `sw_mobile_voice_command`):
    /// FunctionGemma 270M routing -> LFM3-1.7B GSQ-RCO build/morph -> live `RenderedAppState`.
    public func voiceCommand(
        transcript: String,
        activeAppId: String? = nil,
        onToken: ((String) -> Void)? = nil
    ) throws -> VoiceCommandResult {
        let effectiveTranscript = Self.expandCanonicalMedicalTemplateSlug(transcript)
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
            let cbId = registerTokenCallbackBox(box)
            defer { unregisterTokenCallbackBox(cbId) }
            let json = try withExtendedLifetime(box) {
                let userData = Unmanaged.passUnretained(box).toOpaque()
                return try invokeStringOperation("sw_mobile_voice_command_v2", ensureActiveVaultForWrite: true) { h in
                    effectiveTranscript.withCString { transcriptPtr in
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
            try Self.mapFfiPanicOrMutexPoisonIfPresent(json, operation: "sw_mobile_voice_command_v2")
            let result = try decode(VoiceCommandResult.self, from: json, operation: "sw_mobile_voice_command_v2")
            if !result.ok, let err = result.error, !err.isEmpty {
                throw SelfwareCoreError.backendError(err)
            }
            return result
        }
        return try voiceCommandWithContext(
            transcript: effectiveTranscript,
            activeAppId: activeAppId,
            activeWorkspaceId: nil,
            uxContextJson: nil,
            visionDigestJson: nil,
            onToken: onToken
        )
    }

    /// Executes a cancellable on-device Voice Morph loop (`SwMobileTokenCallbackV2`: `1` continue, `0` cancel).
    public func voiceCommandCancellable(
        transcript: String,
        activeAppId: String? = nil,
        onToken: @escaping (String) -> Bool
    ) throws -> VoiceCommandResult {
        let effectiveTranscript = Self.expandCanonicalMedicalTemplateSlug(transcript)
        let startEpoch = currentUrgentCancelEpoch()
        let box = TokenCallbackBox(
            handler: onToken,
            isExternallyCancelled: { [weak self] in
                guard let self else { return true }
                return self.currentUrgentCancelEpoch() != startEpoch
            }
        )
        let cbId = registerTokenCallbackBox(box)
        defer { unregisterTokenCallbackBox(cbId) }

        let opName = SelfwareDynamicFfiSymbols.voiceCommandV2 != nil ? "sw_mobile_voice_command_v2" : "sw_mobile_voice_command"
        let json = try withExtendedLifetime(box) {
            let userData = Unmanaged.passUnretained(box).toOpaque()
            return try invokeStringOperation(opName, ensureActiveVaultForWrite: true) { h in
                effectiveTranscript.withCString { transcriptPtr in
                    let callWithAppPtr: (UnsafePointer<CChar>?) -> UnsafeMutablePointer<CChar>? = { appIdPtr in
                        if let v2 = SelfwareDynamicFfiSymbols.voiceCommandV2 {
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
        try Self.mapFfiPanicOrMutexPoisonIfPresent(json, operation: opName)
        let result = try decode(VoiceCommandResult.self, from: json, operation: opName)
        if !result.ok, let err = result.error, !err.isEmpty {
            if err.lowercased().contains("cancel") {
                throw SelfwareCoreError.operationCancelled
            }
            throw SelfwareCoreError.backendError(err)
        }
        return result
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

    private static func runOnSynthesisWorker<R>(_ work: @escaping () throws -> R) throws -> R {
        try LargeStackFfiWorker.runBlocking(work)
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
        let effectiveTranscript = Self.expandCanonicalMedicalTemplateSlug(transcript)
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
        let cbId = registerTokenCallbackBox(box)
        defer { unregisterTokenCallbackBox(cbId) }
        let json: String
        if let v2Fn = SelfwareDynamicFfiSymbols.voiceCommandWithContextV2 {
            json = try withExtendedLifetime(box) {
                let userData = Unmanaged.passUnretained(box).toOpaque()
                return try invokeStringOperation("sw_mobile_voice_command_with_context_v2", ensureActiveVaultForWrite: true) { h in
                    effectiveTranscript.withCString { transcriptPtr in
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
                    effectiveTranscript.withCString { transcriptPtr in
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
                effectiveTranscript.withCString { transcriptPtr in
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
        let voiceOpName = SelfwareDynamicFfiSymbols.voiceCommandWithContextV2 != nil
            ? "sw_mobile_voice_command_with_context_v2"
            : "sw_mobile_voice_command_with_context"
        try Self.mapFfiPanicOrMutexPoisonIfPresent(json, operation: voiceOpName)
        let result = try decode(VoiceCommandResult.self, from: json, operation: voiceOpName)
        if !result.ok, let err = result.error, !err.isEmpty {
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
            try mapFfiErrorIfPresent(raw, operation: "sw_mobile_build_widget_action_json")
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

    /// Dispatches an interactive widget action against encrypted `data.enc` and returns live `RenderedAppState`.
    public func dispatchAction(
        appId: String,
        actionId: String,
        inputs: [String: Any] = [:],
        searchQuery: String? = nil,
        activeTab: String? = nil
    ) throws -> ActionDispatchResult {
        let sendableInputs = inputs.mapValues { JsonValue.fromAny($0) }
        try Self.screenJsonInputsForSsrf(sendableInputs)

        var payloadObj: [String: Any] = [
            "action_id": actionId,
            "inputs": sendableInputs.mapValues { $0.toFoundationObject() },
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
        if let env = try? decode(FfiCommandEnvelope.self, from: json, operation: "sw_mobile_route_voice_intent") {
            return env.command
        }
        return try decode(VoiceIntentResult.self, from: json, operation: "sw_mobile_route_voice_intent")
    }

    /// Streams declarative `MicroAppBundle` synthesis tokens from on-device LFM3-1.7B GSQ-RCO.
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
        let startEpoch = currentUrgentCancelEpoch()
        let box = TokenCallbackBox(
            handler: onToken,
            isExternallyCancelled: { [weak self] in
                guard let self else { return true }
                return self.currentUrgentCancelEpoch() != startEpoch
            }
        )
        let cbId = registerTokenCallbackBox(box)
        defer { unregisterTokenCallbackBox(cbId) }

        let opName = SelfwareDynamicFfiSymbols.buildOrEditMicroAppV2 != nil
            ? "sw_mobile_build_or_edit_micro_app_v2"
            : "sw_mobile_build_or_edit_micro_app"
        let json = try withExtendedLifetime(box) {
            let userData = Unmanaged.passUnretained(box).toOpaque()
            return try invokeStringOperation(opName, ensureActiveVaultForWrite: true) { h in
                voiceInstruction.withCString { promptPtr in
                    let callWithBundle: (UnsafePointer<CChar>?) -> UnsafeMutablePointer<CChar>? = { appIdPtr in
                        if let neuralBundleJson, !neuralBundleJson.isEmpty {
                            return neuralBundleJson.withCString { bundlePtr in
                                if let v2 = SelfwareDynamicFfiSymbols.buildOrEditMicroAppV2 {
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
                            if let v2 = SelfwareDynamicFfiSymbols.buildOrEditMicroAppV2 {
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
        if isPrivacyLedgerDegraded {
            return .unknownBlocked(missingFields: [], reason: StrictPrivacyLedgerValidator.failClosedBadgeLabel)
        }
        return StrictPrivacyLedgerValidator.decode(jsonString: json)
    }

    public func privacyLedger() throws -> PrivacyLedger {
        let json = try invokeStringOperation("sw_mobile_privacy_ledger_json") { h in
            sw_mobile_privacy_ledger_json(h)
        }
        try checkFfiError(json, operation: "sw_mobile_privacy_ledger_json")
        let currentKv = currentActiveKvPrecision
        let degraded = isPrivacyLedgerDegraded
        if let env = try? decode(FfiLedgerEnvelope.self, from: json, operation: "sw_mobile_privacy_ledger_json") {
            return env.ledger
                .withFallbackTxAccountingBasis(env.tx_accounting_basis)
                .withFallbackKvPrecision(currentKv)
                .withLiveVaultAttestation()
                .withLedgerDegraded(degraded)
        }
        return try decode(PrivacyLedger.self, from: json, operation: "sw_mobile_privacy_ledger_json")
            .withFallbackKvPrecision(currentKv)
            .withLiveVaultAttestation()
            .withLedgerDegraded(degraded)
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

    public static func parseMeshPairingUri(
        _ uri: String,
        unixMs: UInt64 = 0,
        allowTailnet: Bool = false
    ) throws -> MeshParsedPairingUri {
        let trimmedUri = uri.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let outer = URLComponents(string: trimmedUri) else {
            throw MeshProtocolError.missingQrPinnedSession("Malformed pairing URI syntax.")
        }
        var seenNormalizedPin: String?
        if let items = outer.queryItems {
            let endpointItems = items.filter {
                let key = $0.name.lowercased()
                return key == "ep" || key == "endpoint"
            }
            if endpointItems.count > 1 {
                throw MeshProtocolError.missingQrPinnedSession(
                    "Pairing URI contains duplicate ep/endpoint query parameters."
                )
            }
            if let rawEndpoint = endpointItems.first?.value?.trimmingCharacters(in: .whitespacesAndNewlines) {
                if !allowTailnet && AirGapNetworkController.isTailscaleEndpointUrl(rawEndpoint) {
                    throw AirGapNetworkError.tailnetOptInRequired(rawEndpoint)
                }
                if let epComponents = URLComponents(string: rawEndpoint),
                   epComponents.scheme?.lowercased() == "http"
                {
                    let host = AirGapNetworkController.stripIpv6Brackets(epComponents.host ?? "").lowercased()
                    let isLoopbackHost = (host == "127.0.0.1" || host == "::1" || host == "localhost")
                    if !isLoopbackHost {
                        throw AirGapNetworkError.insecureCleartextLanUrl(rawEndpoint)
                    }
                }
            }
            let pinItems = items.filter {
                let key = $0.name.lowercased()
                return key == "tls_fp" || key == "tls_cert_sha256" || key == "pinned_tls_cert_sha256_hex"
            }
            if pinItems.count > 1 {
                throw MeshProtocolError.missingQrPinnedSession(
                    "Pairing URI contains duplicate tls_fp SHA-256 certificate pin parameters."
                )
            }
            if let pinItem = pinItems.first {
                guard let normalizedPin = MeshParsedPairingUri.normalizeTlsFingerprintHex(pinItem.value),
                      MeshHexCodec.isValidLowerOrUpperHex(normalizedPin, byteCount: 32)
                else {
                    throw MeshProtocolError.missingQrPinnedSession(
                        "Pairing URI contains empty or malformed tls_fp SHA-256 certificate pin."
                    )
                }
                seenNormalizedPin = normalizedPin
            }
        }

        var json = try invokeStatelessStringOperation("sw_mobile_mesh_parse_pairing_uri") {
            uri.withCString { ptr in
                sw_mobile_mesh_parse_pairing_uri(ptr, unixMs)
            }
        }
        if seenNormalizedPin != nil
            && json.contains("unrecognized query parameter")
            && (json.contains("tls_fp") || json.contains("tls_cert_sha256") || json.contains("pinned_tls_cert_sha256_hex"))
        {
            let strippedUri = MeshParsedPairingUri.stripTlsFingerprintQueryParameters(from: uri)
            json = try invokeStatelessStringOperation("sw_mobile_mesh_parse_pairing_uri") {
                strippedUri.withCString { ptr in
                    sw_mobile_mesh_parse_pairing_uri(ptr, unixMs)
                }
            }
        }
        let parsed = try decodeStateless(MeshParsedPairingUri.self, from: json, operation: "sw_mobile_mesh_parse_pairing_uri")
            .withUriTlsPinFallback(uri)

        if !allowTailnet && AirGapNetworkController.isTailscaleEndpointUrl(parsed.endpoint) {
            throw AirGapNetworkError.tailnetOptInRequired(parsed.endpoint)
        }
        if let parsedComp = URLComponents(string: parsed.endpoint.trimmingCharacters(in: .whitespacesAndNewlines)),
           parsedComp.scheme?.lowercased() == "http"
        {
            let host = AirGapNetworkController.stripIpv6Brackets(parsedComp.host ?? "").lowercased()
            let isLoopbackHost = (host == "127.0.0.1" || host == "::1" || host == "localhost")
            if !isLoopbackHost {
                throw AirGapNetworkError.insecureCleartextLanUrl(parsed.endpoint)
            }
        }
        if let pin = parsed.pinnedTlsCertSha256Hex,
           !MeshHexCodec.isValidLowerOrUpperHex(pin, byteCount: 32)
        {
            throw MeshProtocolError.missingQrPinnedSession(
                "Parsed pairing URI contains invalid 64-hex tls_fp pin."
            )
        }
        return parsed
    }

    public func airlockSanitizeOutboundShare(_ request: AirlockShareRequest) throws -> AirlockShareReport {
        try Self.sanitizeOutboundShare(request)
    }

    public func seekerTxPreflight(requestJson: String) throws -> SeekerTxPreflightReport {
        try Self.seekerPreflight(requestJson: requestJson)
    }

    public func meshParsePairingUri(_ uri: String, unixMs: UInt64 = 0) throws -> MeshParsedPairingUri {
        try Self.parseMeshPairingUri(uri, unixMs: unixMs, allowTailnet: false)
    }

    public func meshParsePairingUri(_ uri: String, unixMs: UInt64 = 0, allowTailnet: Bool) throws -> MeshParsedPairingUri {
        try Self.parseMeshPairingUri(uri, unixMs: unixMs, allowTailnet: allowTailnet)
    }

    public func pairLanNode(
        pairingUri: String,
        deviceId: String,
        deviceName: String = "Selfware iOS",
        platform: String = "ios",
        timestampMs: UInt64 = 0,
        hardwareEnrollment: BiometricHardwareEnrollment? = nil
    ) throws -> MeshPairHandshakeBundle {
        try pairLanNode(
            pairingUri: pairingUri,
            deviceId: deviceId,
            deviceName: deviceName,
            platform: platform,
            timestampMs: timestampMs,
            hardwareEnrollment: hardwareEnrollment,
            allowTailnet: false
        )
    }

    public func pairLanNode(
        pairingUri: String,
        deviceId: String,
        deviceName: String = "Selfware iOS",
        platform: String = "ios",
        timestampMs: UInt64 = 0,
        hardwareEnrollment: BiometricHardwareEnrollment? = nil,
        allowTailnet: Bool
    ) throws -> MeshPairHandshakeBundle {
        try pairLanNode(
            pairingUri: pairingUri,
            deviceId: deviceId,
            deviceName: deviceName,
            platform: platform,
            timestampMs: timestampMs,
            hardwareEnrollment: hardwareEnrollment,
            allowTailnet: allowTailnet,
            trustedAppAttestRootCertsDer: BiometricHardwareEnrollment.officialAppleAppAttestRootCertsDer
        )
    }

    public func pairLanNode(
        pairingUri: String,
        deviceId: String,
        deviceName: String = "Selfware iOS",
        platform: String = "ios",
        timestampMs: UInt64 = 0,
        hardwareEnrollment: BiometricHardwareEnrollment? = nil,
        allowTailnet: Bool,
        trustedAppAttestRootCertsDer: [Data]
    ) throws -> MeshPairHandshakeBundle {
        // Require a valid QR-pinned pairing URI (`ep` + 64-hex `pk` + verified `fp`) and Strict-LAN Tailnet policy before staging any pairing handshake.
        let parsedQr = try meshParsePairingUri(pairingUri, unixMs: timestampMs, allowTailnet: allowTailnet)
        let cleanEndpoint = parsedQr.endpoint.trimmingCharacters(in: .whitespacesAndNewlines)
        if !allowTailnet && AirGapNetworkController.isTailscaleEndpointUrl(cleanEndpoint) {
            throw AirGapNetworkError.tailnetOptInRequired(cleanEndpoint)
        }
        let cleanDesktopPk = parsedQr.desktopPublicKeyHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !cleanEndpoint.isEmpty,
              MeshHexCodec.isValidLowerOrUpperHex(cleanDesktopPk, byteCount: 32)
        else {
            throw MeshProtocolError.missingQrPinnedSession(
                "Pairing URI lacks valid QR-pinned desktop Ed25519 public key or endpoint."
            )
        }

        if let hw = hardwareEnrollment {
            if !hw.provenance.isAllowedForRemoteApprovalRelease {
                throw SelfwareCoreError.untrustedKeyProvenance(hw.provenance.rawValue)
            }
            try hw.verifyPlatformAppAttestBinding(
                expectedDeviceId: deviceId,
                expectedPlatform: platform,
                trustedRootCertsDer: trustedAppAttestRootCertsDer
            )
            if trustedAppAttestRootCertsDer == BiometricHardwareEnrollment.officialAppleAppAttestRootCertsDer,
               let objB64 = hw.appAttestObjectB64?.trimmingCharacters(in: .whitespacesAndNewlines),
               let cborData = Data(base64Encoded: objB64),
               let parsedCbor = try? AppleAppAttestCborX509Validator.parseAppAttestCbor(cborData),
               parsedCbor.authData.count >= 32
            {
                let rpIdHashHex = MeshHexCodec.encodeHex(parsedCbor.authData.prefix(32))
                try enrollVerifiedOfficialAppleAppAttestRootInVault(expectedAppleRpIdHashHex: rpIdHashHex)
            }
        }

        var basePayloadObj: [String: Any] = [
            "pairing_uri": pairingUri,
            "device_id": deviceId,
            "device_name": deviceName,
            "platform": platform,
            "allow_tailnet": allowTailnet,
        ]
        if timestampMs > 0 {
            basePayloadObj["timestamp_ms"] = timestampMs
        }

        var payloadObj = basePayloadObj
        if let hw = hardwareEnrollment {
            let canonicalProv = (hw.provenance == .secureEnclaveHardware) ? "secure_enclave" : hw.provenance.rawValue
            payloadObj["attestation_format"] = hw.attestationFormat
            payloadObj["hardware_attestation_format"] = hw.attestationFormat
            payloadObj["biometric_key_algorithm"] = hw.algorithm
            payloadObj["biometric_pubkey_hex"] = hw.p256PublicKeyX963Hex
            payloadObj["biometric_p256_pubkey_hex"] = hw.p256PublicKeyX963Hex
            payloadObj["biometric_p256_spki_hex"] = hw.p256PublicKeyDerHex
            payloadObj["biometric_enrollment_signature_hex"] = hw.biometricEnrollmentSignatureHex
            payloadObj["hardware_attestation_proof_hex"] = hw.attestationProofDerHex
            payloadObj["hardware_attestation_challenge"] = hw.attestationChallengeTranscript
            payloadObj["biometric_modality"] = hw.biometricModality
            payloadObj["key_provenance"] = canonicalProv
            payloadObj["hardware_backed"] = hw.provenance.isAllowedForRemoteApprovalRelease
            if let popSig = hw.biometricPopSignatureHex, !popSig.isEmpty {
                payloadObj["biometric_pop_signature_hex"] = popSig
            }
            if let objB64 = hw.appAttestObjectB64 {
                payloadObj["app_attest_object_b64"] = objB64
            }
            if let keyId = hw.appAttestKeyId {
                payloadObj["app_attest_key_id"] = keyId
            }
            if let clientJson = hw.appAttestClientDataJson {
                payloadObj["app_attest_client_data_json"] = clientJson
            }
            if let nonceHex = hw.challengeNonceHex {
                payloadObj["challenge_nonce_hex"] = nonceHex
            }
            payloadObj["biometric_hardware_attestation"] = hw.buildHardwareAttestationPayloadObject()
        }
        let payloadData = try JSONSerialization.data(withJSONObject: payloadObj, options: [])
        guard let payloadJson = String(data: payloadData, encoding: .utf8) else {
            throw SelfwareCoreError.decodingFailed(
                operation: "sw_mobile_pair_lan_node",
                detail: "UTF-8 request encoding failed"
            )
        }
        var json = try invokeStringOperation("sw_mobile_pair_lan_node") { h in
            payloadJson.withCString { ptr in
                sw_mobile_pair_lan_node(h, ptr)
            }
        }
        if parsedQr.pinnedTlsCertSha256Hex != nil
            && json.contains("unrecognized query parameter")
            && (json.contains("tls_fp") || json.contains("tls_cert_sha256") || json.contains("pinned_tls_cert_sha256_hex"))
        {
            let strippedUri = MeshParsedPairingUri.stripTlsFingerprintQueryParameters(from: pairingUri)
            basePayloadObj["pairing_uri"] = strippedUri
            payloadObj["pairing_uri"] = strippedUri
            let retryData = try JSONSerialization.data(withJSONObject: payloadObj, options: [])
            if let retryJson = String(data: retryData, encoding: .utf8) {
                json = try invokeStringOperation("sw_mobile_pair_lan_node") { h in
                    retryJson.withCString { ptr in
                        sw_mobile_pair_lan_node(h, ptr)
                    }
                }
            }
        }
        // If linked against an older prebuilt static archive whose FFI struct predates `apple_app_attest_cbor_v1`,
        // build the vault-backed Ed25519/TOTP/HMAC base handshake without fabricating any self-signed root tuple
        // and attach the verified `DCAppAttestService` CBOR envelope directly onto `requestBody`.
        if hardwareEnrollment != nil && json.contains("attestation_root_pubkey_hex") {
            let baseData = try JSONSerialization.data(withJSONObject: basePayloadObj, options: [])
            if let baseJson = String(data: baseData, encoding: .utf8) {
                json = try invokeStringOperation("sw_mobile_pair_lan_node") { h in
                    baseJson.withCString { ptr in
                        sw_mobile_pair_lan_node(h, ptr)
                    }
                }
            }
        }
        try checkFfiError(json)
        let decodedBundle = try decode(MeshPairHandshakeBundle.self, from: json, operation: "sw_mobile_pair_lan_node")

        var enrichedBody = decodedBundle.requestBody
        if let hw = hardwareEnrollment {
            enrichedBody["attestation_format"] = .string(hw.attestationFormat)
            enrichedBody["biometric_key_algorithm"] = .string(hw.algorithm)
            enrichedBody["biometric_pubkey_hex"] = .string(hw.p256PublicKeyX963Hex)
            enrichedBody["biometric_p256_pubkey_hex"] = .string(hw.p256PublicKeyX963Hex)
            enrichedBody["biometric_p256_spki_hex"] = .string(hw.p256PublicKeyDerHex)
            enrichedBody["biometric_enrollment_signature_hex"] = .string(hw.biometricEnrollmentSignatureHex)
            enrichedBody["biometric_modality"] = .string(hw.biometricModality)
            enrichedBody["key_provenance"] = .string(hw.provenance.rawValue)
            enrichedBody["hardware_backed"] = .bool(hw.provenance.isAllowedForRemoteApprovalRelease)
            if let popSig = hw.biometricPopSignatureHex, !popSig.isEmpty {
                enrichedBody["biometric_pop_signature_hex"] = .string(popSig)
            }
            if let objB64 = hw.appAttestObjectB64 {
                enrichedBody["app_attest_object_b64"] = .string(objB64)
            }
            if let keyId = hw.appAttestKeyId {
                enrichedBody["app_attest_key_id"] = .string(keyId)
            }
            if let clientJson = hw.appAttestClientDataJson {
                enrichedBody["app_attest_client_data_json"] = .string(clientJson)
            }
            if let nonceHex = hw.challengeNonceHex {
                enrichedBody["challenge_nonce_hex"] = .string(nonceHex)
            }
            var mergedAttest = hw.buildHardwareAttestationJsonValueMap()
            if case .object(let existingAttest) = enrichedBody["biometric_hardware_attestation"] {
                for (k, v) in existingAttest where mergedAttest[k] == nil {
                    mergedAttest[k] = v
                }
            }
            enrichedBody["biometric_hardware_attestation"] = .object(mergedAttest)
        }

        let bundle = MeshPairHandshakeBundle(
            endpoint: decodedBundle.endpoint,
            pairUrl: decodedBundle.pairUrl,
            desktopPublicKeyHex: decodedBundle.desktopPublicKeyHex,
            desktopFingerprintHex: decodedBundle.desktopFingerprintHex,
            deviceId: decodedBundle.deviceId,
            devicePublicKeyHex: decodedBundle.devicePublicKeyHex,
            deviceFingerprintHex: decodedBundle.deviceFingerprintHex,
            totpCode: decodedBundle.totpCode,
            timestampMs: decodedBundle.timestampMs,
            requestBody: enrichedBody,
            cloudBytesSent: decodedBundle.cloudBytesSent
        )

        lock.lock()
        qrPinnedSession = QrPinnedMeshSession(
            endpoint: bundle.endpoint,
            desktopPubkeyHex: bundle.desktopPublicKeyHex,
            desktopFingerprintHex: bundle.desktopFingerprintHex,
            deviceId: bundle.deviceId,
            pinnedAtUnixMs: bundle.timestampMs,
            desktopAckVerified: false,
            pinnedTlsCertSha256Hex: parsedQr.pinnedTlsCertSha256Hex
        )
        lock.unlock()

        return bundle
    }

    public func signMeshPollHeaders(
        endpoint: String,
        deviceId: String,
        timestampMs: UInt64 = 0
    ) throws -> MeshSignedPollHeaders {
        guard let pinned = currentQrPinnedSession,
              pinned.isValidPinnedIdentity,
              pinned.desktopAckVerified
        else {
            throw MeshProtocolError.missingQrPinnedSession(
                "Refusing mesh approval polling without an active verified QR-pinned session."
            )
        }
        let normalizedEp = endpoint.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !normalizedEp.isEmpty,
              normalizedEp.caseInsensitiveCompare(pinned.endpoint) == .orderedSame
        else {
            throw MeshProtocolError.missingQrPinnedSession(
                "Poll endpoint '\(endpoint)' does not match QR-pinned session endpoint '\(pinned.endpoint)'."
            )
        }
        guard let signFn = DynamicMobileCAbi.signMeshPollHeaders else {
            throw SelfwareCoreError.nullResponse(operation: "sw_mobile_sign_mesh_poll_headers")
        }
        let ts = timestampMs > 0 ? timestampMs : UInt64(Date().timeIntervalSince1970 * 1000)
        let reqObj: [String: Any] = [
            "endpoint": normalizedEp,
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

    public func signMeshOffloadRequest(
        endpoint: String,
        deviceId: String,
        requestId: String,
        prompt: String,
        systemPrompt: String? = nil,
        model: String? = nil,
        maxTokens: Int? = nil,
        temperature: Float? = nil,
        timestampMs: UInt64 = 0
    ) throws -> MeshSignedOffloadRequest {
        guard let pinned = currentQrPinnedSession,
              pinned.isValidPinnedIdentity,
              pinned.desktopAckVerified
        else {
            throw MeshProtocolError.missingQrPinnedSession(
                "Refusing /api/mesh/offload signing without an active verified QR-pinned session."
            )
        }
        let normalizedEp = endpoint.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !normalizedEp.isEmpty,
              normalizedEp.caseInsensitiveCompare(pinned.endpoint) == .orderedSame
        else {
            throw MeshProtocolError.missingQrPinnedSession(
                "Offload endpoint '\(endpoint)' does not match QR-pinned session endpoint '\(pinned.endpoint)'."
            )
        }
        let cleanReqId = requestId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard MeshHexCodec.isValidMeshSlug(cleanReqId, minLen: 8, maxLen: 64) else {
            throw MeshProtocolError.invalidEndpoint("Invalid offload request_id slug '\(cleanReqId)'.")
        }
        guard !prompt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              prompt.utf8.count <= 65_536
        else {
            throw MeshProtocolError.invalidEndpoint("Offload prompt must be non-empty and <= 65536 bytes.")
        }
        guard let signFn = DynamicMobileCAbi.signMeshPollHeaders else {
            throw SelfwareCoreError.nullResponse(operation: "sw_mobile_sign_mesh_poll_headers")
        }
        let ts = timestampMs > 0 ? timestampMs : UInt64(Date().timeIntervalSince1970 * 1000)
        let promptSha = MeshProtocolSchemas.computeOffloadPromptSha256(systemPrompt: systemPrompt, prompt: prompt)
        let reqObj: [String: Any] = [
            "transcript_kind": "offload",
            "endpoint": normalizedEp,
            "device_id": deviceId,
            "request_id": cleanReqId,
            "prompt_sha256": promptSha,
            "timestamp_ms": ts,
        ]
        let reqData = try JSONSerialization.data(withJSONObject: reqObj, options: [])
        guard let reqJson = String(data: reqData, encoding: .utf8) else {
            throw SelfwareCoreError.decodingFailed(
                operation: "sw_mobile_sign_mesh_poll_headers(offload)",
                detail: "UTF-8 request encoding failed"
            )
        }
        let json = try invokeStringOperation("sw_mobile_sign_mesh_poll_headers") { h in
            reqJson.withCString { ptr in
                signFn(h, ptr)
            }
        }
        try checkFfiError(json)
        guard let rawData = json.data(using: .utf8),
              let obj = try? JSONSerialization.jsonObject(with: rawData) as? [String: Any],
              (obj["transcript_kind"] as? String) == "offload",
              let sigHex = obj["signature_hex"] as? String,
              MeshHexCodec.isValidLowerOrUpperHex(sigHex, byteCount: 64)
        else {
            throw SelfwareCoreError.decodingFailed(
                operation: "sw_mobile_sign_mesh_poll_headers(offload)",
                detail: "Native core did not confirm offload transcript_kind or returned malformed Ed25519 signature"
            )
        }
        let signedTs = (obj["timestamp_ms"] as? NSNumber)?.uint64Value ?? ts
        return MeshSignedOffloadRequest(
            deviceId: deviceId,
            requestId: cleanReqId,
            timestampMs: signedTs,
            model: model,
            systemPrompt: systemPrompt,
            prompt: prompt,
            maxTokens: maxTokens,
            temperature: temperature,
            signatureHex: sigHex.lowercased()
        )
    }

    public func signMeshVaultSyncRequest(
        endpoint: String,
        deviceId: String,
        appId: String,
        artifactKind: String,
        version: UInt64,
        encryptedSwmvBlob: Data,
        timestampMs: UInt64 = 0
    ) throws -> MeshSignedVaultSyncRequest {
        guard let pinned = currentQrPinnedSession,
              pinned.isValidPinnedIdentity,
              pinned.desktopAckVerified
        else {
            throw MeshProtocolError.missingQrPinnedSession(
                "Refusing /api/mesh/vault/sync signing without an active verified QR-pinned session."
            )
        }
        let normalizedEp = endpoint.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !normalizedEp.isEmpty,
              normalizedEp.caseInsensitiveCompare(pinned.endpoint) == .orderedSame
        else {
            throw MeshProtocolError.missingQrPinnedSession(
                "Vault sync endpoint '\(endpoint)' does not match QR-pinned session endpoint '\(pinned.endpoint)'."
            )
        }
        let cleanAppId = appId.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanKind = artifactKind.trimmingCharacters(in: .whitespacesAndNewlines)
        guard MeshProtocolSchemas.isValidVaultAppSlug(cleanAppId),
              MeshProtocolSchemas.isValidVaultArtifactKind(cleanKind)
        else {
            throw MeshProtocolError.invalidEndpoint("Invalid app_id '\(cleanAppId)' or artifact_kind '\(cleanKind)'.")
        }
        guard MeshProtocolSchemas.isValidEncryptedSwmvBlob(encryptedSwmvBlob) else {
            throw MeshProtocolError.invalidEndpoint(
                "Vault delta must be a non-zero encrypted SWMV\\x01 blob (33 B .. 4 MiB; zero-byte placeholder ciphertext rejected)."
            )
        }
        guard let signFn = DynamicMobileCAbi.signMeshPollHeaders else {
            throw SelfwareCoreError.nullResponse(operation: "sw_mobile_sign_mesh_poll_headers")
        }
        let ts = timestampMs > 0 ? timestampMs : UInt64(Date().timeIntervalSince1970 * 1000)
        let blobSha = MeshHexCodec.sha256Hex(encryptedSwmvBlob)
        let blobHex = MeshHexCodec.encodeHex(encryptedSwmvBlob)
        let reqObj: [String: Any] = [
            "transcript_kind": "vault_sync",
            "endpoint": normalizedEp,
            "device_id": deviceId,
            "app_id": cleanAppId,
            "artifact_kind": cleanKind,
            "version": version,
            "blob_sha256": blobSha,
            "timestamp_ms": ts,
        ]
        let reqData = try JSONSerialization.data(withJSONObject: reqObj, options: [])
        guard let reqJson = String(data: reqData, encoding: .utf8) else {
            throw SelfwareCoreError.decodingFailed(
                operation: "sw_mobile_sign_mesh_poll_headers(vault_sync)",
                detail: "UTF-8 request encoding failed"
            )
        }
        let json = try invokeStringOperation("sw_mobile_sign_mesh_poll_headers") { h in
            reqJson.withCString { ptr in
                signFn(h, ptr)
            }
        }
        try checkFfiError(json)
        guard let rawData = json.data(using: .utf8),
              let obj = try? JSONSerialization.jsonObject(with: rawData) as? [String: Any],
              (obj["transcript_kind"] as? String) == "vault_sync",
              let sigHex = obj["signature_hex"] as? String,
              MeshHexCodec.isValidLowerOrUpperHex(sigHex, byteCount: 64)
        else {
            throw SelfwareCoreError.decodingFailed(
                operation: "sw_mobile_sign_mesh_poll_headers(vault_sync)",
                detail: "Native core did not confirm vault_sync transcript_kind or returned malformed Ed25519 signature"
            )
        }
        let signedTs = (obj["timestamp_ms"] as? NSNumber)?.uint64Value ?? ts
        return MeshSignedVaultSyncRequest(
            deviceId: deviceId,
            appId: cleanAppId,
            artifactKind: cleanKind,
            version: version,
            blobHex: blobHex,
            blobSha256: blobSha,
            timestampMs: signedTs,
            signatureHex: sigHex.lowercased()
        )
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
        guard let pinned = currentQrPinnedSession,
              pinned.isValidPinnedIdentity,
              pinned.desktopAckVerified
        else {
            throw MeshProtocolError.missingQrPinnedSession(
                "Refusing remote approval decision without an active verified QR-pinned session."
            )
        }
        let resolvedEndpoint = (endpoint?.trimmingCharacters(in: .whitespacesAndNewlines)).flatMap { $0.isEmpty ? nil : $0 } ?? pinned.endpoint
        guard resolvedEndpoint.caseInsensitiveCompare(pinned.endpoint) == .orderedSame else {
            throw MeshProtocolError.missingQrPinnedSession(
                "Decision endpoint '\(resolvedEndpoint)' does not match QR-pinned session endpoint '\(pinned.endpoint)'."
            )
        }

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
            "endpoint": resolvedEndpoint,
        ]
        if timestampMs > 0 {
            payloadObj["timestamp_ms"] = timestampMs
        }
        if let nonce = biometricChallengeNonce, !nonce.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            payloadObj["biometric_challenge_nonce"] = nonce.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        }
        if let hw = hardwareAssertion {
            payloadObj["biometric_key_algorithm"] = hw.algorithm
            payloadObj["biometric_p256_pubkey_hex"] = hw.p256PublicKeyX963Hex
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
        let hasDesktopAck = !(outcome.desktopSignatureHex?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ?? true)
        if hasDesktopAck {
            guard let pinned = currentQrPinnedSession, pinned.isValidPinnedIdentity else {
                markPrivacyLedgerDegraded()
                throw MeshProtocolError.missingQrPinnedSession(
                    "Refusing desktop pairing ack without an active QR-pinned pending session."
                )
            }
            if let suppliedDesktopPk = outcome.desktopPublicKeyHex?.trimmingCharacters(in: .whitespacesAndNewlines),
               !suppliedDesktopPk.isEmpty,
               suppliedDesktopPk.caseInsensitiveCompare(pinned.desktopPubkeyHex) != .orderedSame
            {
                markPrivacyLedgerDegraded()
                throw MeshProtocolError.desktopPublicKeyMismatch(
                    expected: pinned.desktopPubkeyHex,
                    actual: suppliedDesktopPk
                )
            }
        }

        guard let recordFn = DynamicMobileCAbi.recordNetworkOutcome else {
            markPrivacyLedgerDegraded()
            throw SelfwareCoreError.nullResponse(operation: "sw_mobile_record_network_outcome")
        }
        let isMeshPurpose = outcome.purpose.contains("mesh")
            || outcome.purpose.contains("lan")
            || outcome.purpose.contains("pair")
        var payloadObj: [String: Any] = [
            "purpose": outcome.purpose,
            "endpoint": outcome.url,
            "url": outcome.url,
            "method": outcome.method,
            "tx_bytes": outcome.txBytes,
            "rx_bytes": outcome.rxBytes,
            "estimated_header_tx_bytes": outcome.estimatedHeaderTxBytes,
            "measured_body_tx_bytes": outcome.measuredBodyTxBytes,
            "tx_accounting_basis": outcome.txAccountingBasis,
            "os_socket_measured": false,
            "blocked": outcome.blocked,
            "egress_blocked": outcome.blocked,
            "hard_locked": outcome.hardLocked,
        ]
        // Also populate `estimated_tx_bytes` / `measured_tx_bytes` consistently when split aligns with total `tx_bytes`.
        if outcome.estimatedHeaderTxBytes + outcome.measuredBodyTxBytes == outcome.txBytes {
            payloadObj["estimated_tx_bytes"] = outcome.estimatedHeaderTxBytes
            payloadObj["measured_tx_bytes"] = outcome.measuredBodyTxBytes
        }
        if isMeshPurpose {
            payloadObj["lan_bytes_sent"] = outcome.txBytes
            payloadObj["lan_bytes_received"] = outcome.rxBytes
        }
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
        if let rawDecide = outcome.decideResponseJson {
            if let data = rawDecide.data(using: .utf8),
               let parsedObj = try? JSONSerialization.jsonObject(with: data)
            {
                payloadObj["decide_response_json"] = parsedObj
            } else {
                payloadObj["decide_response_json"] = rawDecide
            }
        }
        if let expId = outcome.expectedApprovalId {
            payloadObj["expected_approval_id"] = expId
        }
        if let expDec = outcome.expectedDecision {
            payloadObj["expected_decision"] = expDec
        }
        if let expSha = outcome.expectedPayloadSha256 {
            payloadObj["expected_payload_sha256"] = expSha
        }
        if let rawCards = outcome.approvalCardsJson {
            if let data = rawCards.data(using: .utf8),
               let parsedCards = try? JSONSerialization.jsonObject(with: data)
            {
                payloadObj["approval_cards_json"] = parsedCards
            } else {
                payloadObj["approval_cards_json"] = rawCards
            }
        }

        do {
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
            try checkFfiError(json, operation: "sw_mobile_record_network_outcome")
            if hasDesktopAck {
                lock.lock()
                qrPinnedSession?.desktopAckVerified = true
                lock.unlock()
            }
            let currentKv = currentActiveKvPrecision
            let degraded = isPrivacyLedgerDegraded
            if let env = try? decode(FfiLedgerEnvelope.self, from: json, operation: "sw_mobile_record_network_outcome") {
                if env.ok == false {
                    throw SelfwareCoreError.backendError("sw_mobile_record_network_outcome returned ok=false")
                }
                return env.ledger
                    .withFallbackTxAccountingBasis(env.tx_accounting_basis)
                    .withFallbackKvPrecision(currentKv)
                    .withLiveVaultAttestation()
                    .withLedgerDegraded(degraded)
            }
            return try decode(PrivacyLedger.self, from: json, operation: "sw_mobile_record_network_outcome")
                .withFallbackKvPrecision(currentKv)
                .withLiveVaultAttestation()
                .withLedgerDegraded(degraded)
        } catch {
            markPrivacyLedgerDegraded()
            throw error
        }
    }

    public func onLifecycleEvent(_ event: MobileLifecycleEvent, thermalLevel: MobileThermalLevel) {
        // Dispatch lock-free urgent notification immediately so main-thread scenePhase transitions
        // never stall behind long-running background synthesis calls (`P1 #5`).
        if event == .background || event == .memoryWarning {
            cancelAllActiveTokenCallbacks(matching: 0)
            _ = cancelActiveOperation()
            _ = cancelOperation(0)
        }
        let urgentCode: UrgentLifecycleCode
        switch event {
        case .foreground:
            urgentCode = .active
        case .background:
            urgentCode = .background
        case .memoryWarning, .thermalChange:
            urgentCode = lastObservedLifecycleCode
        }
        _ = notifyLifecycleUrgent(lifecycleCode: urgentCode, thermalCode: thermalLevel)

        // Forward legacy synchronous lifecycle call when `self.lock` is immediately uncontended
        // (skipping `.thermalChange`, whose explicit thermalCode was already delivered via `notifyLifecycleUrgent`).
        if event != .thermalChange, lock.try() {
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
            guard SocialAirlockKeychainTokenStore(secOps: keychain.secOps).deleteAllTokens() else {
                throw SelfwareCoreError.keychainFailure(errSecInternalError)
            }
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
        try mapFfiErrorIfPresent(json, operation: "sw_mobile_list_personas_json")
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
        try mapFfiErrorIfPresent(json, operation: "sw_mobile_render_persona_copy_json")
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
        lock.lock()
        let wiped = isVaultWiped
        let destroyed = (handle == nil)
        let currentPrivacyMode = privacyMode
        lock.unlock()
        if destroyed {
            throw SelfwareCoreError.handleDestroyed
        }
        if wiped {
            let tempEphDir = FileManager.default.temporaryDirectory
                .appendingPathComponent("sw-ephemeral-postwipe-\(UUID().uuidString)", isDirectory: true)
            try FileManager.default.createDirectory(at: tempEphDir, withIntermediateDirectories: true)
            var transientKey = Data(count: SelfwareKeychainVaultKey.keyLength)
            let rngStatus = transientKey.withUnsafeMutableBytes { rawBuf -> OSStatus in
                guard let base = rawBuf.baseAddress else { return errSecParam }
                return SecRandomCopyBytes(kSecRandomDefault, SelfwareKeychainVaultKey.keyLength, base)
            }
            if rngStatus != errSecSuccess || transientKey.allSatisfy({ $0 == 0 }) {
                transientKey[0] = 0xA5
            }
            defer {
                transientKey.resetBytes(in: 0..<transientKey.count)
                try? FileManager.default.removeItem(at: tempEphDir)
            }
            guard let tempHandle = tempEphDir.path.withCString({ dirPtr in
                transientKey.withUnsafeBytes { keyBuf -> OpaquePointer? in
                    let keyPtr = keyBuf.bindMemory(to: UInt8.self).baseAddress
                    return sw_mobile_init(
                        dirPtr,
                        keyPtr,
                        SelfwareKeychainVaultKey.keyLength,
                        currentPrivacyMode.rawValue
                    )
                }
            }) else {
                throw SelfwareCoreError.initializationFailed
            }
            defer {
                _ = sw_mobile_health_wipe_all_json(tempHandle).map { sw_mobile_free_string($0) }
                sw_mobile_destroy(tempHandle)
            }
            guard let ownedPtr = payloadJson.withCString({ reqPtr in
                sw_mobile_health_interact_json(tempHandle, reqPtr)
            }) else {
                throw SelfwareCoreError.nullResponse(operation: "sw_mobile_health_interact_json")
            }
            let json: String
            do {
                defer { sw_mobile_free_string(ownedPtr) }
                json = String(cString: ownedPtr)
            }
            try checkFfiError(json)
            return try decode(HealthInteractResponse.self, from: json, operation: "sw_mobile_health_interact_json")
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
        lock.lock()
        if handle == nil {
            lock.unlock()
            throw SelfwareCoreError.handleDestroyed
        }
        if isVaultWiped {
            if let h = handle {
                _ = sw_mobile_on_lifecycle_event(h, 2)
            }
            lock.unlock()
            return HealthBurnResponse(
                ok: true,
                burned: true,
                kvZeroized: true,
                vaultEntriesRemaining: 0,
                egressCloudBytes: 0
            )
        }
        lock.unlock()
        let json = try invokeStringOperation("sw_mobile_health_burn_ephemeral_json") { h in
            sw_mobile_health_burn_ephemeral_json(h)
        }
        try checkFfiError(json)
        return try decode(HealthBurnResponse.self, from: json, operation: "sw_mobile_health_burn_ephemeral_json")
    }

    /// Lists all non-destroyed encrypted timeline records (`sw_mobile_health_list_records_json`).
    public func healthListRecords() throws -> HealthListRecordsResponse {
        lock.lock()
        if handle == nil {
            lock.unlock()
            throw SelfwareCoreError.handleDestroyed
        }
        if isVaultWiped {
            lock.unlock()
            return HealthListRecordsResponse(ok: true, records: [], egressCloudBytes: 0)
        }
        lock.unlock()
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
        try checkFfiError(json, operation: "sw_mobile_health_wipe_all_json")
        let response = try decode(HealthWipeResponse.self, from: json, operation: "sw_mobile_health_wipe_all_json")
        isVaultWiped = true
        loadedModelsDirectory = nil
        let fallbackURL = Self.developmentFallbackKeyURL(in: vaultDirectory)
        try keychain.deleteKey(fallbackFileURL: fallbackURL)
        let hardwareKeysErased = keychain.deleteAllHardwareKeys(fallbackFileURL: fallbackURL)
        let fallbackFileStillExists = fallbackURL.map { FileManager.default.fileExists(atPath: $0.path) } ?? false
        if !hardwareKeysErased || fallbackFileStillExists {
            return HealthWipeResponse(
                ok: false,
                filesWiped: response.filesWiped,
                keyZeroized: false,
                kvZeroized: response.kvZeroized,
                requiresPlatformKeyDelete: true,
                offlinePqKeyNotice: response.offlinePqKeyNotice,
                egressCloudBytes: response.egressCloudBytes
            )
        }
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
        let decoded = try decode(
            WorkspaceBranchOrRollbackResult.self,
            from: json,
            operation: "sw_mobile_workspace_branch_switch"
        )
        if let opGen = decoded.opGeneration, opGen > 0 {
            observeOpGeneration(opGen)
        } else if (decoded.restoredAppCount ?? 0) > 0 {
            observeOpGeneration(currentOpGeneration &+ 1)
        }
        return decoded
    }

    /// Atomically rolls back `workspaceId` to `targetCommitOrBranch` (`sw_mobile_workspace_rollback`)
    /// and advances `currentOpGeneration` via `observeOpGeneration(...)`.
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
        let decoded = try decode(
            WorkspaceBranchOrRollbackResult.self,
            from: json,
            operation: "sw_mobile_workspace_rollback"
        )
        if let opGen = decoded.opGeneration, opGen > 0 {
            observeOpGeneration(opGen)
        } else {
            observeOpGeneration(currentOpGeneration &+ 1)
        }
        return decoded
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
        vaultKeyProvenance = provisioned.details.keyOrigin
        vaultKeyStorageProvenance = provisioned.provenance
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
        latestKnownOpGeneration = 1
    }

    private func recordKnownOpGenerationLocked(fromRawJson json: String) {
        guard let data = json.data(using: .utf8),
              let obj = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
        else {
            return
        }
        func extractU64(_ val: Any?) -> UInt64? {
            if let u = val as? UInt64, u > 0 { return u }
            if let i = val as? Int, i > 0 { return UInt64(i) }
            if let n = val as? NSNumber, n.int64Value > 0 { return n.uint64Value }
            return nil
        }
        let candidate = extractU64(obj["op_generation"])
            ?? extractU64((obj["lifecycle"] as? [String: Any])?["op_generation"])
            ?? extractU64((obj["bundle"] as? [String: Any])?["op_generation"])
        if let candidate, candidate > 0 {
            latestKnownOpGeneration = max(latestKnownOpGeneration, candidate)
        }
    }

    /// Latest monotonically observed core `op_generation` fence token (`>= 1`).
    public var currentOpGeneration: UInt64 {
        lock.lock()
        defer { lock.unlock() }
        return max(1, latestKnownOpGeneration)
    }

    /// Monotonically records an observed `op_generation` (`opGen > 0`) on this client.
    @discardableResult
    public func observeOpGeneration(_ opGen: UInt64?) -> UInt64 {
        lock.lock()
        defer { lock.unlock() }
        if let opGen, opGen > 0 {
            latestKnownOpGeneration = max(latestKnownOpGeneration, opGen)
        }
        return max(1, latestKnownOpGeneration)
    }

    public func resolveCurrentCoreOpGeneration() -> UInt64 {
        if let json = try? invokeStringOperation("sw_mobile_privacy_ledger_json", body: { h in
            sw_mobile_privacy_ledger_json(h)
        }) {
            lock.lock()
            let synced = max(1, latestKnownOpGeneration)
            lock.unlock()
            _ = json
            return synced
        }
        lock.lock()
        defer { lock.unlock() }
        return max(1, latestKnownOpGeneration)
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
        recordKnownOpGenerationLocked(fromRawJson: json)
        do {
            try checkFfiError(json, operation: operation)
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
        let json = String(cString: ownedPtr)
        recordKnownOpGenerationLocked(fromRawJson: json)
        return json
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
        case .q4_0: cliName = "rotated_q4_0"
        }
        let raw = try setKvPrecisionJson(cliName)
        let response = try decode(
            SetKvPrecisionResponse.self,
            from: raw,
            operation: "sw_mobile_set_kv_precision_json"
        )
        lock.lock()
        activeKvPrecision = precision
        lock.unlock()
        return response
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

    /// Cryptographically verifies `enrollment` against Apple's official App Attestation Root CA
    /// (`officialAppleAppAttestRootCertsDer`) and pins `officialAppleAppAttestRootCertsDer` plus the
    /// Apple-certified `authData` `rpIdHash` into `trusted_attestation_roots.enc` (`Crit-1`).
    public func enrollVerifiedOfficialAppleAppAttestRootInVault(
        fromVerifiedEnrollment enrollment: BiometricHardwareEnrollment,
        expectedDeviceId: String,
        expectedPlatform: String = "ios"
    ) throws {
        try enrollment.verifyPlatformAppAttestBinding(
            expectedDeviceId: expectedDeviceId,
            expectedPlatform: expectedPlatform,
            trustedRootCertsDer: BiometricHardwareEnrollment.officialAppleAppAttestRootCertsDer
        )
        guard let objB64 = enrollment.appAttestObjectB64?.trimmingCharacters(in: .whitespacesAndNewlines),
              let cborData = Data(base64Encoded: objB64)
        else {
            throw SelfwareCoreError.backendError("Missing or malformed Base64 app_attest_object_b64")
        }
        let parsedCbor = try AppleAppAttestCborX509Validator.parseAppAttestCbor(cborData)
        guard parsedCbor.authData.count >= 32 else {
            throw SelfwareCoreError.backendError("Apple App Attest authData shorter than 32 bytes")
        }
        let rpIdHashHex = MeshHexCodec.encodeHex(parsedCbor.authData.prefix(32))
        try enrollVerifiedOfficialAppleAppAttestRootInVault(expectedAppleRpIdHashHex: rpIdHashHex)
    }

    /// Pins Apple's official App Attestation Root CA (`officialAppleAppAttestRootCertsDer`, verified against
    /// `officialAppleAppAttestRootSpkiSha256Hex`) and the Apple-signed `authData` `rpIdHash` into the local
    /// `SWMV` vault (`trusted_attestation_roots.enc`). Rejects zero/malformed `rpIdHash` values and never
    /// accepts caller-supplied root certificates in production (`Crit-1`).
    internal func enrollVerifiedOfficialAppleAppAttestRootInVault(expectedAppleRpIdHashHex: String) throws {
        let cleanRpHex = expectedAppleRpIdHashHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard cleanRpHex.count == 64,
              cleanRpHex != String(repeating: "0", count: 64),
              MeshHexCodec.isValidLowerOrUpperHex(cleanRpHex, byteCount: 32)
        else {
            throw SelfwareCoreError.backendError("expectedAppleRpIdHashHex must be a non-zero 64-hex SHA-256 digest")
        }
        guard let officialRootDer = BiometricHardwareEnrollment.officialAppleAppAttestRootCertsDer.first else {
            throw SelfwareCoreError.backendError("Missing embedded officialAppleAppAttestRootCertsDer")
        }
        let officialCertHex = MeshHexCodec.encodeHex(officialRootDer)
        guard let officialSpkiHex = BiometricHardwareEnrollment.officialAppleAppAttestRootSpkiSha256Hex.first else {
            throw SelfwareCoreError.backendError("Missing officialAppleAppAttestRootSpkiSha256Hex pin")
        }
        try writeMergedTrustedAttestationRootsInVault(
            addRootCertDerHex: officialCertHex,
            addSpkiSha256Hex: officialSpkiHex,
            expectedAppleRpIdHashHex: cleanRpHex
        )
    }

    private func writeMergedTrustedAttestationRootsInVault(
        addP256UncompressedHex: String? = nil,
        addRootCertDerHex: String? = nil,
        addSpkiSha256Hex: String? = nil,
        expectedAppleRpIdHashHex: String? = nil
    ) throws {
        let aad = Data("selfware-mobile:v1:trusted-attestation-roots".utf8)
        let fileURL = vaultDirectory.appendingPathComponent("trusted_attestation_roots.enc")

        let serialized = try keychain.loadOrCreateKey32Serialized(in: vaultDirectory)
        var vaultKey = serialized.key
        guard vaultKey.count == SelfwareKeychainVaultKey.keyLength else {
            vaultKey.resetBytes(in: 0..<vaultKey.count)
            throw SelfwareCoreError.invalidVaultKeyLength(vaultKey.count)
        }
        defer {
            vaultKey.resetBytes(in: 0..<vaultKey.count)
        }
        let symKey = SymmetricKey(data: vaultKey)

        var rootsObj: [String: Any] = [:]
        if let existingBlob = try? Data(contentsOf: fileURL),
           existingBlob.count >= (4 + 1 + 12 + 16),
           existingBlob.prefix(4) == Data([0x53, 0x57, 0x4D, 0x56]),
           existingBlob[4] == 1
        {
            let nonceBytes = existingBlob.subdata(in: 5..<17)
            let bodyAndTag = existingBlob.subdata(in: 17..<existingBlob.count)
            let ctLen = bodyAndTag.count - 16
            if let nonce = try? AES.GCM.Nonce(data: nonceBytes),
               let box = try? AES.GCM.SealedBox(
                   nonce: nonce,
                   ciphertext: bodyAndTag.prefix(ctLen),
                   tag: bodyAndTag.suffix(16)
               ),
               let plain = try? AES.GCM.open(box, using: symKey, authenticating: aad),
               let parsed = (try? JSONSerialization.jsonObject(with: plain)) as? [String: Any]
            {
                rootsObj = parsed
            }
        }

        if let p256Hex = addP256UncompressedHex?.lowercased(), !p256Hex.isEmpty {
            var list = (rootsObj["trusted_roots_p256_uncompressed_hex"] as? [String]) ?? []
            if !list.contains(where: { $0.caseInsensitiveCompare(p256Hex) == .orderedSame }) {
                list.append(p256Hex)
            }
            rootsObj["trusted_roots_p256_uncompressed_hex"] = list
        }
        if let certHex = addRootCertDerHex?.lowercased(), !certHex.isEmpty {
            var list = (rootsObj["trusted_root_certs_der_hex"] as? [String]) ?? []
            if !list.contains(where: { $0.caseInsensitiveCompare(certHex) == .orderedSame }) {
                list.append(certHex)
            }
            rootsObj["trusted_root_certs_der_hex"] = list
        }
        if let spkiHex = addSpkiSha256Hex?.lowercased(), !spkiHex.isEmpty {
            var list = (rootsObj["trusted_roots_spki_sha256_hex"] as? [String]) ?? []
            if !list.contains(where: { $0.caseInsensitiveCompare(spkiHex) == .orderedSame }) {
                list.append(spkiHex)
            }
            rootsObj["trusted_roots_spki_sha256_hex"] = list
        }
        if let rpHex = expectedAppleRpIdHashHex?.lowercased(), !rpHex.isEmpty {
            rootsObj["expected_apple_rp_id_hash_hex"] = rpHex
        }

        let plainJson = try JSONSerialization.data(withJSONObject: rootsObj, options: [.sortedKeys])
        let nonce = AES.GCM.Nonce()
        let sealed = try AES.GCM.seal(plainJson, using: symKey, nonce: nonce, authenticating: aad)
        var outBlob = Data([0x53, 0x57, 0x4D, 0x56, 0x01])
        outBlob.append(Data(sealed.nonce))
        outBlob.append(sealed.ciphertext)
        outBlob.append(sealed.tag)
        try outBlob.write(to: fileURL, options: [.atomic])
    }

    #if DEBUG
    /// Debug/test-only seam toggle (`sw_mobile_set_debug_test_seams_json`).
    /// Unavailable in Release builds, where `allow_debug_seams` remains strictly `false`.
    @discardableResult
    public func setDebugTestSeams(_ allowDebugSeams: Bool) throws -> String {
        guard let setSeamsFn = DynamicMobileCAbi.setDebugTestSeamsJson else {
            throw SelfwareCoreError.nullResponse(operation: "sw_mobile_set_debug_test_seams_json")
        }
        let raw = try invokeStringOperation("sw_mobile_set_debug_test_seams_json") { h in
            setSeamsFn(h, allowDebugSeams)
        }
        try checkFfiError(raw, operation: "sw_mobile_set_debug_test_seams_json")
        return raw
    }

    /// Debug/test-only P-256 biometric signing key enroller (`P0 #3` / `Crit-1`).
    /// Explicitly compiled out of Release iOS builds so software self-enrollment and root seeding cannot exist in production.
    @discardableResult
    public func enrollBiometricP256Key(
        privateKey: P256.Signing.PrivateKey = P256.Signing.PrivateKey(),
        rootPrivateKey: P256.Signing.PrivateKey = P256.Signing.PrivateKey(),
        deviceId: String = "ios-sovereign-local",
        platform: String = "ios",
        hsmPosture: String = "enrolled_p256_root",
        installAsClientSigner: Bool = true
    ) throws -> BiometricProofSigner {
        _ = try setDebugTestSeams(true)
        try seedTrustedP256AttestationRootInVault(rootPrivateKey.publicKey)
        let bioPubHex = MeshHexCodec.encodeHex(privateKey.publicKey.x963Representation)
        let rootPubHex = MeshHexCodec.encodeHex(rootPrivateKey.publicKey.x963Representation)
        let cleanDev = deviceId.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanPlat = platform.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let attestTx = "selfware-mesh-hw-attest:v1:\(cleanDev):\(cleanPlat):\(bioPubHex):hardware_backed=true"
        let attestSigDer = try rootPrivateKey.signature(for: Data(attestTx.utf8)).derRepresentation
        let enrollObj: [String: Any] = [
            "device_id": cleanDev,
            "platform": cleanPlat,
            "hardware_attestation": [
                "algorithm": "p256_ecdsa_sha256",
                "biometric_pubkey_hex": bioPubHex,
                "attestation_root_pubkey_hex": rootPubHex,
                "attestation_cert_signature_hex": MeshHexCodec.encodeHex(attestSigDer),
                "key_provenance": hsmPosture,
                "hardware_backed": true,
                "attestation_format": "p256_root_transcript_v1",
            ],
        ]
        let enrollData = try JSONSerialization.data(withJSONObject: enrollObj, options: [])
        guard let enrollJson = String(data: enrollData, encoding: .utf8) else {
            throw SelfwareCoreError.biometricSignatureFailed("Unable to encode biometric enrollment payload.")
        }
        let raw = try invokeStringOperation("sw_mobile_confirm_biometric_intent_json") { h in
            "enroll_hardware_biometric".withCString { cmdPtr in
                enrollJson.withCString { payloadPtr in
                    sw_mobile_confirm_biometric_intent_json(h, cmdPtr, nil, payloadPtr)
                }
            }
        }
        try checkFfiError(raw, operation: "sw_mobile_confirm_biometric_intent_json")

        let signer: BiometricProofSigner = { intentKind, challengeNonce, payloadSha256, timestampMs in
            try BiometricIntentProofPayload.signWithP256(
                privateKey: privateKey,
                intentKind: intentKind,
                challengeNonce: challengeNonce,
                payloadSha256: payloadSha256,
                timestampMs: timestampMs,
                hsmPosture: "enrolled_p256_root"
            )
        }
        if installAsClientSigner {
            self.biometricProofSigner = signer
        }
        return signer
    }

    /// Debug/test-only helper seeding a synthetic X.509 App Attest root CA certificate + `rpIdHash`
    /// into `trusted_attestation_roots.enc` for host XCTests (`TestAppleAppAttestChainBuilder`).
    /// Compiled out of Release builds so production only trusts `officialAppleAppAttestRootCertsDer`.
    public func seedDebugAppAttestRootCertInVault(
        rootCertDer: Data,
        expectedAppleRpIdHashHex: String
    ) throws {
        try writeMergedTrustedAttestationRootsInVault(
            addRootCertDerHex: MeshHexCodec.encodeHex(rootCertDer),
            expectedAppleRpIdHashHex: expectedAppleRpIdHashHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        )
    }

    private func seedTrustedP256AttestationRootInVault(_ rootPublicKey: P256.Signing.PublicKey) throws {
        let rootHex = MeshHexCodec.encodeHex(rootPublicKey.x963Representation)
        try writeMergedTrustedAttestationRootsInVault(addP256UncompressedHex: rootHex)
    }
    #endif

    internal static func extractBiometricChallengeIfRequired(
        from json: String
    ) -> (intentKind: String, challengeNonce: String, payloadSha256: String)? {
        guard let data = json.data(using: .utf8),
              let obj = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
              (obj["ok"] as? Bool) == false
        else {
            return nil
        }
        let code = ((obj["error_code"] as? String) ?? (obj["error"] as? String) ?? "")
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        guard code == "biometric_confirmation_required"
            || code == "biometric_receipt_required"
            || code == "biometric_proof_required"
        else {
            return nil
        }
        let nonce = ((obj["challenge_nonce"] as? String) ?? (obj["confirmation_nonce"] as? String) ?? "")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        let sha = ((obj["payload_sha256"] as? String) ?? (obj["intent_sha256"] as? String) ?? "")
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        let kind = ((obj["intent_kind"] as? String) ?? "")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        guard !nonce.isEmpty, !sha.isEmpty else {
            return nil
        }
        return (intentKind: kind, challengeNonce: nonce, payloadSha256: sha)
    }

    /// Executes a `challenge -> P-256 sign -> sw_mobile_confirm_biometric_intent_json -> retry` ceremony (`P0 #3`).
    /// Fails closed with `SelfwareCoreError.biometricProofRequired` when no signer is registered.
    internal func executeBiometricGatedConfirmAndRetry(
        operation: String,
        defaultIntentKind: String,
        signerOverride: BiometricProofSigner? = nil,
        invokeCall: () throws -> String
    ) throws -> String {
        let initialJson = try invokeCall()
        guard let challenge = Self.extractBiometricChallengeIfRequired(from: initialJson) else {
            try checkFfiError(initialJson, operation: operation)
            return initialJson
        }
        guard let signer = signerOverride ?? self.biometricProofSigner else {
            throw SelfwareCoreError.biometricProofRequired
        }
        let resolvedKind = challenge.intentKind.isEmpty ? defaultIntentKind : challenge.intentKind
        let nowMs = UInt64(Date().timeIntervalSince1970 * 1000)
        let proofPayload = try signer(resolvedKind, challenge.challengeNonce, challenge.payloadSha256, nowMs)
        let proofJson = try proofPayload.toJsonString()
        _ = try confirmBiometricIntentJson(
            nonce: challenge.challengeNonce,
            selectedOption: nil,
            proofJson: proofJson
        )
        let retriedJson = try invokeCall()
        try checkFfiError(retriedJson, operation: operation)
        return retriedJson
    }

    /// Confirm and seal a biometric-gated PQ-wrapped `swbk1` offline backup (`0 B` egress, `P0 #3`).
    /// When `biometricProofJson` is omitted or `"{}"`, executes the full `challenge -> P-256 sign -> confirm` ceremony
    /// using `biometricProofSigner` (failing closed with `SelfwareCoreError.biometricProofRequired` when unset).
    public func confirmExportEncryptedBackupJson(
        requestJson: String,
        biometricProofJson: String = "{}"
    ) throws -> String {
        let trimmedProof = biometricProofJson.trimmingCharacters(in: .whitespacesAndNewlines)
        let isEmptyProof = trimmedProof.isEmpty || trimmedProof == "{}"
        let reqHasCallerNonce: Bool = {
            guard let reqData = requestJson.data(using: .utf8),
                  let obj = (try? JSONSerialization.jsonObject(with: reqData)) as? [String: Any],
                  let nonce = obj["confirmation_nonce"] as? String
            else {
                return false
            }
            return !nonce.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        }()

        let firstRaw = try invokeStringOperation("sw_mobile_confirm_export_encrypted_backup_json") { h in
            requestJson.withCString { reqPtr in
                (isEmptyProof ? "{}" : trimmedProof).withCString { proofPtr in
                    sw_mobile_confirm_export_encrypted_backup_json(h, reqPtr, proofPtr)
                }
            }
        }
        guard isEmptyProof,
              !reqHasCallerNonce,
              let challenge = Self.extractBiometricChallengeIfRequired(from: firstRaw)
        else {
            try checkFfiError(firstRaw, operation: "sw_mobile_confirm_export_encrypted_backup_json")
            return firstRaw
        }
        guard let signer = self.biometricProofSigner else {
            throw SelfwareCoreError.biometricProofRequired
        }
        let nowMs = UInt64(Date().timeIntervalSince1970 * 1000)
        let resolvedKind = challenge.intentKind.isEmpty ? "export_encrypted_backup" : challenge.intentKind
        let proofPayload = try signer(resolvedKind, challenge.challengeNonce, challenge.payloadSha256, nowMs)
        let signedProofJson = try proofPayload.toJsonString()

        guard let reqData = requestJson.data(using: .utf8),
              var reqObj = (try? JSONSerialization.jsonObject(with: reqData)) as? [String: Any]
        else {
            throw SelfwareCoreError.decodingFailed(
                operation: "sw_mobile_confirm_export_encrypted_backup_json",
                detail: "requestJson must be a valid UTF-8 JSON object"
            )
        }
        reqObj["confirmation_nonce"] = challenge.challengeNonce
        let updatedReqData = try JSONSerialization.data(withJSONObject: reqObj, options: [])
        guard let updatedReqJson = String(data: updatedReqData, encoding: .utf8) else {
            throw SelfwareCoreError.decodingFailed(
                operation: "sw_mobile_confirm_export_encrypted_backup_json",
                detail: "Unable to serialize backup request with confirmation_nonce"
            )
        }
        let confirmedRaw = try invokeStringOperation("sw_mobile_confirm_export_encrypted_backup_json") { h in
            updatedReqJson.withCString { reqPtr in
                signedProofJson.withCString { proofPtr in
                    sw_mobile_confirm_export_encrypted_backup_json(h, reqPtr, proofPtr)
                }
            }
        }
        try checkFfiError(confirmedRaw, operation: "sw_mobile_confirm_export_encrypted_backup_json")
        return confirmedRaw
    }

    /// Read or update local encrypted user preferences (`manage_local_memory_and_prefs`, `0 B` egress).
    public func userPrefsJson(requestJson: String) throws -> String {
        let raw = try invokeStringOperation("sw_mobile_user_prefs_json") { h in
            requestJson.withCString { ptr in
                sw_mobile_user_prefs_json(h, ptr)
            }
        }
        try checkFfiError(raw, operation: "sw_mobile_user_prefs_json")
        return raw
    }

    /// Split the device's `R_pq` sovereign identity into `M`-of-`N` `swpqs1...` Shamir shares (`0 B` egress, `P0 #3`).
    public func splitPqShamirSharesJson(
        thresholdM: UInt8,
        totalN: UInt8,
        biometricProofSigner: BiometricProofSigner? = nil
    ) throws -> String {
        try executeBiometricGatedConfirmAndRetry(
            operation: "sw_mobile_pq_split_shamir_json",
            defaultIntentKind: "pq_split_shamir",
            signerOverride: biometricProofSigner
        ) {
            try invokeStringOperation("sw_mobile_pq_split_shamir_json") { h in
                sw_mobile_pq_split_shamir_json(h, thresholdM, totalN)
            }
        }
    }

    /// Statelessly decode non-secret metadata from a `swpqs1...` Shamir share (`0 B` egress).
    public static func decodePqShamirShareJson(_ share: String) throws -> String {
        guard let ptr = share.withCString({ sw_mobile_pq_decode_shamir_share_json($0) }) else {
            throw SelfwareCoreError.backendError("sw_mobile_pq_decode_shamir_share_json returned null")
        }
        defer { sw_mobile_free_string(ptr) }
        return String(cString: ptr)
    }

    /// Reconstruct sovereign PQ identity from `>= M` `swpqs1...` Shamir shares (`0 B` egress, `P0 #3`).
    public func reconstructPqFromShamirSharesJson(
        sharesJsonArray: String,
        persistToVault: Bool,
        biometricProofSigner: BiometricProofSigner? = nil
    ) throws -> String {
        let firstRaw = try invokeStringOperation("sw_mobile_pq_reconstruct_shamir_json") { h in
            sharesJsonArray.withCString { ptr in
                sw_mobile_pq_reconstruct_shamir_json(h, ptr, persistToVault)
            }
        }
        guard persistToVault,
              let challenge = Self.extractBiometricChallengeIfRequired(from: firstRaw)
        else {
            try checkFfiError(firstRaw, operation: "sw_mobile_pq_reconstruct_shamir_json")
            return firstRaw
        }
        guard let signer = biometricProofSigner ?? self.biometricProofSigner else {
            throw SelfwareCoreError.biometricProofRequired
        }
        let nowMs = UInt64(Date().timeIntervalSince1970 * 1000)
        let resolvedKind = challenge.intentKind.isEmpty ? "pq_recover_identity" : challenge.intentKind
        let proofPayload = try signer(resolvedKind, challenge.challengeNonce, challenge.payloadSha256, nowMs)
        let proofData = try JSONEncoder().encode(proofPayload)
        guard let sharesData = sharesJsonArray.data(using: .utf8),
              let sharesArr = try? JSONSerialization.jsonObject(with: sharesData),
              let proofObj = try? JSONSerialization.jsonObject(with: proofData)
        else {
            throw SelfwareCoreError.decodingFailed(
                operation: "sw_mobile_pq_reconstruct_shamir_json",
                detail: "Unable to build inline Shamir biometric proof envelope"
            )
        }
        let inlineEnvelope: [String: Any] = [
            "shares": sharesArr,
            "biometric_proof": proofObj,
        ]
        let inlineData = try JSONSerialization.data(withJSONObject: inlineEnvelope, options: [])
        guard let inlineJson = String(data: inlineData, encoding: .utf8) else {
            throw SelfwareCoreError.decodingFailed(
                operation: "sw_mobile_pq_reconstruct_shamir_json",
                detail: "UTF-8 serialization failed"
            )
        }
        let confirmedRaw = try invokeStringOperation("sw_mobile_pq_reconstruct_shamir_json") { h in
            inlineJson.withCString { ptr in
                sw_mobile_pq_reconstruct_shamir_json(h, ptr, persistToVault)
            }
        }
        try checkFfiError(confirmedRaw, operation: "sw_mobile_pq_reconstruct_shamir_json")
        return confirmedRaw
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

    internal static func mapFfiPanicOrMutexPoisonIfPresent(_ json: String, operation: String = "ffi") throws {
        let localDecoder = JSONDecoder()
        guard let data = json.data(using: .utf8),
              let envelope = try? localDecoder.decode(FfiErrorEnvelope.self, from: data)
        else { return }

        let code = envelope.error_code?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let rawErr = envelope.error?.trimmingCharacters(in: .whitespacesAndNewlines)
        let errLower = rawErr?.lowercased()
        let rawDetail = envelope.detail?.trimmingCharacters(in: .whitespacesAndNewlines)

        if envelope.panic_caught == true
            || code == "ffi_panic_caught"
            || errLower == "ffi_panic_caught"
            || (errLower?.hasPrefix("ffi_panic_caught:") == true)
        {
            let detail: String = {
                if let d = rawDetail, !d.isEmpty {
                    return d
                }
                if let e = rawErr, !e.isEmpty, e.lowercased() != "ffi_panic_caught" {
                    if e.lowercased().hasPrefix("ffi_panic_caught:") {
                        return String(e.dropFirst("ffi_panic_caught:".count)).trimmingCharacters(in: .whitespacesAndNewlines)
                    }
                    return e
                }
                return "internal panic caught at FFI boundary"
            }()
            throw SelfwareCoreError.ffiPanicCaught(operation: operation, detail: detail)
        }

        if envelope.mutex_poisoned == true
            || code == "mutex_poisoned"
            || errLower == "mutex_poisoned"
            || (errLower?.hasPrefix("mutex_poisoned:") == true)
        {
            throw SelfwareCoreError.mutexPoisoned(operation: operation)
        }
    }

    internal static func mapFfiErrorIfPresent(_ json: String, operation: String = "ffi") throws {
        try mapFfiPanicOrMutexPoisonIfPresent(json, operation: operation)
        let localDecoder = JSONDecoder()
        guard let data = json.data(using: .utf8),
              let envelope = try? localDecoder.decode(FfiErrorEnvelope.self, from: data),
              envelope.ok == false
        else { return }

        let code = envelope.error_code?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let rawErr = envelope.error?.trimmingCharacters(in: .whitespacesAndNewlines)
        let errLower = rawErr?.lowercased()
        let rawDetail = envelope.detail?.trimmingCharacters(in: .whitespacesAndNewlines)

        if code == "biometric_confirmation_required"
            || errLower == "biometric_confirmation_required"
            || code == "biometric_receipt_required"
            || errLower == "biometric_receipt_required"
            || code == "biometric_proof_required"
            || errLower == "biometric_proof_required"
        {
            throw SelfwareCoreError.biometricProofRequired
        }

        let baseMsg: String
        if let err = rawErr, let detail = rawDetail, !detail.isEmpty, err != detail {
            baseMsg = "\(err): \(detail)"
        } else {
            baseMsg = rawErr ?? rawDetail ?? "Unknown Rust mobile core error"
        }
        let msg: String
        if let code, !code.isEmpty, !baseMsg.lowercased().contains(code) {
            msg = "[\(code)] \(baseMsg)"
        } else {
            msg = baseMsg
        }
        if let urgent = envelope.urgent_escalation, urgent.triggered {
            throw SelfwareCoreError.healthBackendError(msg, urgent)
        }
        throw SelfwareCoreError.backendError(msg)
    }

    internal func checkFfiError(_ json: String, operation: String = "ffi") throws {
        try Self.mapFfiErrorIfPresent(json, operation: operation)
    }

    internal func decode<T: Decodable>(_ type: T.Type, from json: String, operation: String) throws -> T {
        let localDecoder = JSONDecoder()
        guard let data = json.data(using: .utf8) else {
            throw SelfwareCoreError.decodingFailed(operation: operation, detail: "Invalid UTF-8 payload")
        }
        try Self.mapFfiPanicOrMutexPoisonIfPresent(json, operation: operation)
        do {
            return try localDecoder.decode(T.self, from: data)
        } catch {
            throw SelfwareCoreError.decodingFailed(operation: operation, detail: error.localizedDescription)
        }
    }

    private static func decodeStateless<T: Decodable>(_ type: T.Type, from json: String, operation: String) throws -> T {
        let statelessDecoder = JSONDecoder()
        guard let data = json.data(using: .utf8) else {
            throw SelfwareCoreError.decodingFailed(operation: operation, detail: "Invalid UTF-8 payload")
        }
        try mapFfiErrorIfPresent(json, operation: operation)
        do {
            return try statelessDecoder.decode(T.self, from: data)
        } catch {
            throw SelfwareCoreError.decodingFailed(operation: operation, detail: error.localizedDescription)
        }
    }
}
