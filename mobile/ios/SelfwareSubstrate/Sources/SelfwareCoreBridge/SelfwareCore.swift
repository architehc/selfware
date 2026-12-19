import CSelfwareMobileABI
#if canImport(Combine)
import Combine
#endif
import CryptoKit
import Darwin
#if canImport(DeviceCheck)
import DeviceCheck
#endif
import Foundation
import LocalAuthentication
import Network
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

    public var nativePrecisionIdentifier: String {
        switch self {
        case .auto: return "auto"
        case .rotatedQ4_0: return "rotated_q4_0"
        case .q8_0: return "q8_0"
        case .f16: return "f16"
        case .rotatedQ4K2V: return "rotated_q4k2v"
        case .turboQuantK3V2: return "turboquant_k3v2"
        case .rotatedQ2_0: return "rotated_q2_0"
        case .gsqQ4_0: return "gsq_q4_0"
        case .f32: return "f32"
        case .q4_0: return "q4_0"
        }
    }

    public var cliValue: String {
        nativePrecisionIdentifier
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
            case "gsqq4_0", "gsq_q4_0", "gsq-q4-0", "gsq", "q4_gsq", "q4_salient": self = .gsqQ4_0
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

/// Typed initialization failure codes surfaced via `sw_mobile_permission_guide_json(nil, "__last_init_error__")` (`FFI-4`).
public enum NativeInitErrorCode: String, Codable, CaseIterable, Sendable, Equatable {
    case weakOrExampleKey = "weak_or_example_key"
    case keyAuthFailed = "key_auth_failed"
    case downgradeBlocked = "downgrade_blocked"
    case migrationFailed = "migration_failed"
    case corruptVault = "corrupt_vault"
    case unknown = "unknown"

    public static func fromWire(_ raw: String?) -> NativeInitErrorCode {
        guard let cleaned = raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !cleaned.isEmpty
        else {
            return .unknown
        }
        return NativeInitErrorCode(rawValue: cleaned) ?? .unknown
    }
}

/// Honest release preflight diagnostic for cryptographic export compliance (`#17` / `IO-12`).
/// Surfaces `requires_legal_signoff` covering AES-GCM, ChaCha20-Poly1305, ML-KEM, and ML-DSA
/// rather than silently asserting App Store legal clearance.
public enum SovereignExportComplianceDiagnostics {
    public static let statusRequiresLegalSignoff = "requires_legal_signoff"
    public static let coveredAlgorithms: [String] = [
        "AES-256-GCM",
        "ChaCha20-Poly1305",
        "ML-KEM-768",
        "ML-DSA-65",
    ]

    public static var releasePreflightStatus: String {
        statusRequiresLegalSignoff
    }

    public static var plistDeclaresUsesNonExemptEncryption: Bool? {
        Bundle.main.object(forInfoDictionaryKey: "ITSAppUsesNonExemptEncryption") as? Bool
    }

    public static var preflightSummary: String {
        "\(statusRequiresLegalSignoff) (AES-GCM, ML-KEM, and ML-DSA require release/legal export compliance sign-off before App Store distribution)"
    }

    public static func diagnosticPayload() -> [String: Any] {
        var payload: [String: Any] = [
            "export_compliance_status": statusRequiresLegalSignoff,
            "legal_clearance_verified": false,
            "covered_algorithms": coveredAlgorithms,
            "summary": preflightSummary,
        ]
        if let declared = plistDeclaresUsesNonExemptEncryption {
            payload["plist_its_app_uses_non_exempt_encryption"] = declared
        }
        return payload
    }
}

public enum SelfwareCoreError: Error, LocalizedError, Equatable {
    case keychainFailure(OSStatus)
    case invalidVaultKeyLength(Int)
    case keyProvisioningLockFailed(String)
    case untrustedKeyProvenance(String)
    case biometricSignatureFailed(String)
    case operationCancelled
    case cancellationUnavailable(String)
    case initializationFailed
    case typedInitializationFailed(code: NativeInitErrorCode, rawCode: String, detail: String)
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
        case .operationCancelled:
            return "Native operation cancelled."
        case .cancellationUnavailable(let detail):
            return "Native operation cancellation unavailable: \(detail)"
        case .initializationFailed:
            return "sw_mobile_init returned NULL handle."
        case let .typedInitializationFailed(_, rawCode, detail):
            return detail.isEmpty
                ? "sw_mobile_init failed [\(rawCode)]."
                : "sw_mobile_init failed [\(rawCode)]: \(detail)"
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
/// `.legacyMigrated`, `.keychainSoftware`, `.developmentFileFallback`, and `.simulatorFallback`
/// keys are strictly refused for production remote approval release.
public enum KeyOriginProvenance: String, Codable, CaseIterable, Sendable, Equatable {
    case secureEnclaveHardware = "secure_enclave_hardware"
    case keychainSoftware = "keychain_software"
    case legacyMigrated = "legacy_migrated"
    case developmentFileFallback = "development_file_fallback"
    case simulatorFallback = "simulator_fallback"

    /// Only hardware-backed Secure Enclave keys may release production remote approvals.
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
        case .developmentFileFallback:
            return "DEV FILE FALLBACK (BLOCKED FOR APPROVALS)"
        case .simulatorFallback:
            return "SIMULATOR KEY (BLOCKED FOR APPROVALS)"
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

        var preStat = Darwin.stat()
        if Darwin.lstat(directory.path, &preStat) == 0 {
            guard (preStat.st_mode & S_IFMT) == S_IFDIR else {
                throw SelfwareCoreError.keyProvisioningLockFailed(
                    "Refusing symlinked or non-regular provisioning directory '\(directory.path)'."
                )
            }
        }

        // Derive canonical lock key from parent's resolved path + directory basename so
        // concurrent first-time callers serialize BEFORE directory creation and backup-exclusion xattrs.
        let standardized = directory.standardizedFileURL
        let parentCanonical = standardized.deletingLastPathComponent().resolvingSymlinksInPath().path
        let canonicalPath = (parentCanonical as NSString).appendingPathComponent(standardized.lastPathComponent)
        let procLock = processLock(for: canonicalPath)
        procLock.lock()
        defer { procLock.unlock() }

        try SelfwareKeychainVaultKey.ensureBackupExcludedDirectory(at: directory)
        var dirStat = Darwin.stat()
        guard Darwin.lstat(directory.path, &dirStat) == 0,
              (dirStat.st_mode & S_IFMT) == S_IFDIR
        else {
            throw SelfwareCoreError.keyProvisioningLockFailed(
                "Refusing symlinked or non-regular provisioning directory '\(directory.path)'."
            )
        }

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
            case .keychainThisDeviceOnly:
                resolvedOrigin = .keychainSoftware
            case .developmentFileFallback:
                #if targetEnvironment(simulator)
                resolvedOrigin = .simulatorFallback
                #else
                resolvedOrigin = .developmentFileFallback
                #endif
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
            #if targetEnvironment(simulator)
            resolvedOrigin = .simulatorFallback
            #else
            resolvedOrigin = .developmentFileFallback
            #endif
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
            case .developmentFileFallback, .simulatorFallback:
                self.provenance = .developmentFileFallback
            }
        }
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
    public static let provenanceCommentV2 = "selfware-key-provenance:v2:keychain_software"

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
            case .developmentFileFallback, .simulatorFallback:
                return .developmentFileFallback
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
        #if targetEnvironment(simulator)
        let fallbackOrigin: KeyOriginProvenance = .simulatorFallback
        #else
        let fallbackOrigin: KeyOriginProvenance = .developmentFileFallback
        #endif
        return VaultKeyLoadProvenance(
            provenance: .developmentFileFallback,
            fromKeychain: false,
            keyOrigin: fallbackOrigin,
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

    private var stagingAccount: String {
        "\(account).staging.v2"
    }

    private func loadExistingKeyWithProvenanceForAccountUnlocked(
        targetAccount: String,
        migratedLegacy: Bool = false
    ) throws -> (key: Data, provenance: VaultKeyLoadProvenance)? {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: targetAccount,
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

    private func upsertThisDeviceOnlyKeychainItemUnlocked(
        targetAccount: String,
        keyData: Data,
        comment: String
    ) throws {
        let matchQuery: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: targetAccount,
            kSecAttrSynchronizable as String: kSecAttrSynchronizableAny,
        ]
        let updateAttrs: [String: Any] = [
            kSecAttrComment as String: comment,
            kSecValueData as String: keyData,
            kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
            kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
        ]
        let updateStatus = SecItemUpdate(matchQuery as CFDictionary, updateAttrs as CFDictionary)
        if updateStatus == errSecSuccess {
            if let readBack = try loadExistingKeyWithProvenanceForAccountUnlocked(
                targetAccount: targetAccount,
                migratedLegacy: comment.contains("legacy_migrated")
            ),
               readBack.key == keyData,
               readBack.provenance.measuredKeychainSynchronizable != true,
               (readBack.provenance.measuredKeychainAccessibleClass.map { $0.hasSuffix("ThisDeviceOnly") } ?? false)
            {
                return
            }
        } else if updateStatus != errSecItemNotFound && targetAccount == stagingAccount {
            _ = SecItemDelete(matchQuery as CFDictionary)
        }

        if updateStatus != errSecItemNotFound {
            // Only reached when SecItemUpdate could not flip synchronizable/accessible in place;
            // callers migrating primary ALWAYS verify staging durability before invoking this path.
            _ = SecItemDelete(matchQuery as CFDictionary)
        }
        let addQuery: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: targetAccount,
            kSecAttrComment as String: comment,
            kSecValueData as String: keyData,
            kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
            kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
        ]
        let addStatus = SecItemAdd(addQuery as CFDictionary, nil)
        guard addStatus == errSecSuccess else {
            throw SelfwareCoreError.keychainFailure(addStatus)
        }
    }

    private static var requiresDataProtectionAccessibleAttribute: Bool {
        #if os(macOS)
        return false
        #else
        return true
        #endif
    }

    private func loadExistingKeyDataOnlyForAccountUnlocked(
        targetAccount: String
    ) throws -> Data? {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: targetAccount,
            kSecAttrSynchronizable as String: kSecAttrSynchronizableAny,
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

    private func verifyThisDeviceOnlyReadBackUnlocked(
        targetAccount: String,
        expectedKey: Data,
        migratedLegacy: Bool,
        requireAccessibleAttribute: Bool = true
    ) throws -> (key: Data, provenance: VaultKeyLoadProvenance) {
        let mustVerifyAttr = requireAccessibleAttribute || Self.requiresDataProtectionAccessibleAttribute
        guard let verified = try loadExistingKeyWithProvenanceForAccountUnlocked(
            targetAccount: targetAccount,
            migratedLegacy: migratedLegacy
        ),
              verified.key.count == Self.keyLength,
              verified.key == expectedKey,
              verified.provenance.measuredKeychainSynchronizable != true,
              (verified.provenance.measuredKeychainAccessibleClass.map { $0.hasSuffix("ThisDeviceOnly") } ?? !mustVerifyAttr)
        else {
            throw SelfwareCoreError.keyProvisioningLockFailed(
                "Keychain read-back verification failed for account '\(targetAccount)' (ThisDeviceOnly / non-synchronizable invariant)."
            )
        }
        return verified
    }

    private func deleteKeychainAccountBestEffortUnlocked(_ targetAccount: String) {
        let delQuery: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: targetAccount,
            kSecAttrSynchronizable as String: kSecAttrSynchronizableAny,
        ]
        _ = SecItemDelete(delQuery as CFDictionary)
    }

    private static func zeroizeAndUnlinkRegularFile(at fileURL: URL) throws {
        let fm = FileManager.default
        var st = Darwin.stat()
        guard Darwin.lstat(fileURL.path, &st) == 0 else {
            return
        }
        guard (st.st_mode & S_IFMT) == S_IFREG else {
            throw SelfwareCoreError.keyProvisioningLockFailed(
                "Refusing to zeroize/unlink symlinked or non-regular key file '\(fileURL.lastPathComponent)'."
            )
        }
        let existingSize = max(Self.keyLength, Int(st.st_size))
        let zeroData = Data(repeating: 0, count: existingSize)
        let fd = Darwin.open(fileURL.path, O_WRONLY | O_NOFOLLOW)
        guard fd >= 0 else {
            throw SelfwareCoreError.keyProvisioningLockFailed(
                "Failed opening fallback key file '\(fileURL.lastPathComponent)' for zeroization (errno=\(Darwin.errno))."
            )
        }
        var writeFailure: SelfwareCoreError?
        zeroData.withUnsafeBytes { rawBuf in
            guard let base = rawBuf.baseAddress else { return }
            var offset = 0
            while offset < zeroData.count {
                let written = Darwin.write(fd, base.advanced(by: offset), zeroData.count - offset)
                if written < 0 {
                    if Darwin.errno == EINTR { continue }
                    writeFailure = .keyProvisioningLockFailed(
                        "Failed zeroizing fallback key file '\(fileURL.lastPathComponent)' (errno=\(Darwin.errno))."
                    )
                    break
                }
                offset += written
            }
        }
        if writeFailure == nil && Darwin.fsync(fd) != 0 {
            writeFailure = .keyProvisioningLockFailed(
                "fsync failed while zeroizing fallback key file '\(fileURL.lastPathComponent)' (errno=\(Darwin.errno))."
            )
        }
        _ = Darwin.close(fd)
        if let writeFailure {
            throw writeFailure
        }
        try fm.removeItem(at: fileURL)
    }

    private func migrateLegacyKeychainItemViaStagingUnlocked(
        legacyKey: Data
    ) throws -> (key: Data, provenance: VaultKeyLoadProvenance) {
        let migrationComment = "selfware-key-provenance:v2:legacy_migrated"
        // 1. Add/update staging account with ThisDeviceOnly + Synchronizable=false BEFORE touching primary.
        try upsertThisDeviceOnlyKeychainItemUnlocked(
            targetAccount: stagingAccount,
            keyData: legacyKey,
            comment: migrationComment
        )
        // 2. Read-back verify staging durability and ThisDeviceOnly / Synchronizable=false attributes.
        _ = try verifyThisDeviceOnlyReadBackUnlocked(
            targetAccount: stagingAccount,
            expectedKey: legacyKey,
            migratedLegacy: true
        )
        // 3. Update/replace primary account only AFTER staging is verified.
        try upsertThisDeviceOnlyKeychainItemUnlocked(
            targetAccount: account,
            keyData: legacyKey,
            comment: migrationComment
        )
        // 4. Read-back verify primary account BEFORE deleting staging.
        let verifiedPrimary = try verifyThisDeviceOnlyReadBackUnlocked(
            targetAccount: account,
            expectedKey: legacyKey,
            migratedLegacy: true
        )
        // 5. Delete staging account only after primary is verified durable.
        deleteKeychainAccountBestEffortUnlocked(stagingAccount)
        return verifiedPrimary
    }

    private func loadOrCreateKey32UnlockedWithProvenance(
        keyMaterialToImportIfMissing: Data? = nil
    ) throws -> (key: Data, provenance: VaultKeyLoadProvenance) {
        if let existing = try loadExistingKeyWithProvenanceUnlocked() {
            guard existing.key.count == Self.keyLength else {
                throw SelfwareCoreError.invalidVaultKeyLength(existing.key.count)
            }
            let needsLegacyMigration =
                existing.provenance.measuredKeychainSynchronizable == true
                || (existing.provenance.measuredKeychainAccessibleClass.map { !$0.hasSuffix("ThisDeviceOnly") } ?? false)
            if needsLegacyMigration {
                return try migrateLegacyKeychainItemViaStagingUnlocked(legacyKey: existing.key)
            }
            // Clean up any leftover staging item once primary is already verified ThisDeviceOnly.
            deleteKeychainAccountBestEffortUnlocked(stagingAccount)
            return existing
        }

        // Crash-recovery: if primary was missing mid-migration while verified staging survived, promote staging -> primary.
        if let staged = try loadExistingKeyWithProvenanceForAccountUnlocked(
            targetAccount: stagingAccount,
            migratedLegacy: true
        ),
           staged.key.count == Self.keyLength
        {
            let migrationComment = "selfware-key-provenance:v2:legacy_migrated"
            try upsertThisDeviceOnlyKeychainItemUnlocked(
                targetAccount: account,
                keyData: staged.key,
                comment: migrationComment
            )
            let verifiedPrimary = try verifyThisDeviceOnlyReadBackUnlocked(
                targetAccount: account,
                expectedKey: staged.key,
                migratedLegacy: true
            )
            deleteKeychainAccountBestEffortUnlocked(stagingAccount)
            return verifiedPrimary
        }

        let rawKey: Data
        if let imported = keyMaterialToImportIfMissing {
            guard imported.count == Self.keyLength else {
                throw SelfwareCoreError.invalidVaultKeyLength(imported.count)
            }
            rawKey = imported
        } else {
            var generated = Data(count: Self.keyLength)
            let randomStatus: Int32 = generated.withUnsafeMutableBytes { bytes in
                guard let baseAddress = bytes.baseAddress else { return errSecParam }
                return SecRandomCopyBytes(kSecRandomDefault, Self.keyLength, baseAddress)
            }
            guard randomStatus == errSecSuccess else {
                throw SelfwareCoreError.keychainFailure(randomStatus)
            }
            rawKey = generated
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

        let addStatus = SecItemAdd(addQuery as CFDictionary, nil)
        if addStatus == errSecDuplicateItem {
            if let existing = try loadExistingKeyWithProvenanceUnlocked(), existing.key.count == Self.keyLength {
                return existing
            }
        }
        guard addStatus == errSecSuccess else {
            throw SelfwareCoreError.keychainFailure(addStatus)
        }
        do {
            return try verifyThisDeviceOnlyReadBackUnlocked(
                targetAccount: account,
                expectedKey: rawKey,
                migratedLegacy: false,
                requireAccessibleAttribute: true
            )
        } catch {
            // §4.2.6 & IO-9: Never return an unpersisted ephemeral key! Confirm exact 32-byte key durability
            // via Keychain read-back, enforcing strict `ThisDeviceOnly` attribute verification (`?? false`)
            // whenever Data Protection Keychain attributes are required; rethrow if key persistence cannot be confirmed.
            if let readBack = try? loadExistingKeyWithProvenanceForAccountUnlocked(
                targetAccount: account,
                migratedLegacy: false
            ) {
                let accessibleVerified = readBack.provenance.measuredKeychainAccessibleClass.map {
                    $0.hasSuffix("ThisDeviceOnly")
                } ?? false
                guard readBack.key.count == Self.keyLength,
                      readBack.key == rawKey,
                      readBack.provenance.measuredKeychainSynchronizable != true,
                      (accessibleVerified || (!Self.requiresDataProtectionAccessibleAttribute && readBack.provenance.measuredKeychainAccessibleClass == nil))
                else {
                    throw error
                }
                if accessibleVerified {
                    return readBack
                }
                return (rawKey, Self.provenanceAfterPostAddReadBack(nil, migratedLegacy: false))
            }
            if !Self.requiresDataProtectionAccessibleAttribute,
               let persistedData = try? loadExistingKeyDataOnlyForAccountUnlocked(targetAccount: account),
               persistedData.count == Self.keyLength,
               persistedData == rawKey
            {
                return (rawKey, Self.provenanceAfterPostAddReadBack(nil, migratedLegacy: false))
            }
            throw error
        }
    }

    /// Resolves Keychain provenance after `SecItemAdd`, keeping all `measured*` attributes `nil` whenever
    /// post-add attribute read-back failed or omitted attribute metadata (`IO-9`, `AGENTS.md` Rule 3 & 4).
    public static func provenanceAfterPostAddReadBack(
        _ readBack: VaultKeyLoadProvenance?,
        migratedLegacy: Bool = false
    ) -> VaultKeyLoadProvenance {
        if let readBack {
            return readBack
        }
        return VaultKeyLoadProvenance(
            provenance: migratedLegacy ? .legacyKeychainMigrated : .keychainThisDeviceOnly,
            fromKeychain: true,
            measuredKeychainAccessibleClass: nil,
            measuredKeychainSynchronizable: nil,
            measuredBackupExcluded: nil,
            measuredFallbackFileModeOctal: nil
        )
    }

    private func loadExistingKeyWithProvenanceUnlocked(
        migratedLegacy: Bool = false
    ) throws -> (key: Data, provenance: VaultKeyLoadProvenance)? {
        try loadExistingKeyWithProvenanceForAccountUnlocked(
            targetAccount: account,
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
        let fm = FileManager.default
        var preExistingFallbackKey: Data?
        var fallbackExists = false
        var st = Darwin.stat()
        if Darwin.lstat(fallbackFileURL.path, &st) == 0 {
            guard (st.st_mode & S_IFMT) == S_IFREG else {
                throw SelfwareCoreError.keyProvisioningLockFailed(
                    "Refusing symlinked or non-regular fallback key file '\(fallbackFileURL.lastPathComponent)'."
                )
            }
            let existing = try Data(contentsOf: fallbackFileURL)
            guard existing.count == Self.keyLength else {
                throw SelfwareCoreError.invalidVaultKeyLength(existing.count)
            }
            preExistingFallbackKey = existing
            fallbackExists = true
        }

        do {
            let loaded = try loadOrCreateKey32UnlockedWithProvenance(
                keyMaterialToImportIfMissing: preExistingFallbackKey
            )
            // Keychain succeeded and was read-back verified: zeroize and unlink any plaintext fallback `.key` file!
            if fallbackExists {
                _ = try verifyThisDeviceOnlyReadBackUnlocked(
                    targetAccount: account,
                    expectedKey: loaded.key,
                    migratedLegacy: loaded.provenance.provenance == .legacyKeychainMigrated,
                    requireAccessibleAttribute: false
                )
                try Self.zeroizeAndUnlinkRegularFile(at: fallbackFileURL)
            }
            return loaded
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
            if let existing = preExistingFallbackKey, fallbackExists {
                _ = try Self.applyAndMeasureBackupExclusion(at: fallbackFileURL)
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
            _ = try Self.applyAndMeasureBackupExclusion(at: fallbackFileURL)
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

            let stagingQuery: [String: Any] = [
                kSecClass as String: kSecClassGenericPassword,
                kSecAttrService as String: service,
                kSecAttrAccount as String: stagingAccount,
                kSecAttrSynchronizable as String: kSecAttrSynchronizableAny,
            ]
            _ = SecItemDelete(stagingQuery as CFDictionary)

            if let fallbackFileURL {
                try Self.zeroizeAndUnlinkRegularFile(at: fallbackFileURL)
            }
        }
    }

    /// Sets `isExcludedFromBackup = true` on `url` and re-reads `url.resourceValues(forKeys: [.isExcludedFromBackupKey])`
    /// after clearing cached resource values so backup exclusion is genuinely measured (`AGENTS.md` Rule 3 & 4).
    @discardableResult
    public static func applyAndMeasureBackupExclusion(at url: URL) throws -> Bool {
        var mutableURL = url
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try mutableURL.setResourceValues(values)
        mutableURL.removeAllCachedResourceValues()
        let measured = (try mutableURL.resourceValues(forKeys: [.isExcludedFromBackupKey])).isExcludedFromBackup ?? false
        guard measured else {
            throw SelfwareCoreError.keyProvisioningLockFailed(
                "Measured isExcludedFromBackup returned false after setting backup exclusion on '\(url.lastPathComponent)'."
            )
        }
        return measured
    }

    /// Marks local model and vault directories as excluded from iCloud / Finder backups,
    /// re-reading and returning the measured `isExcludedFromBackup` value.
    @discardableResult
    public static func ensureBackupExcludedDirectory(at url: URL) throws -> Bool {
        let fm = FileManager.default
        var preStat = Darwin.stat()
        if Darwin.lstat(url.path, &preStat) == 0 {
            if (preStat.st_mode & S_IFMT) != S_IFDIR {
                throw SelfwareCoreError.keyProvisioningLockFailed(
                    "Refusing symlinked or non-regular directory '\(url.path)'."
                )
            }
        } else {
            try fm.createDirectory(at: url, withIntermediateDirectories: true)
        }
        return try applyAndMeasureBackupExclusion(at: url)
    }
}

// MARK: - Authoritative Air-Gap Transfer Policy & Active Transfer Quiescence (P0 #2)

/// Classification of an outbound transfer request evaluated by `AirGapTransferPolicyController`.
public enum AirGapTransferPurpose: String, Codable, CaseIterable, Sendable, Equatable {
    case verifiedModelDownload = "verified_model_download"
    case sovereignLanControl = "sovereign_lan_control"
    case authorizedSocialAirlockPull = "authorized_social_airlock_pull"
    case authorizedEndpointProbe = "authorized_endpoint_probe"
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
        case "authorized_social_airlock_pull", "social_airlock_pull":
            return .authorizedSocialAirlockPull
        case "authorized_endpoint_probe", "endpoint_probe":
            return .authorizedEndpointProbe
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

public typealias AirGapPolicyController = AirGapTransferPolicyController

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
    private var nativeCancelHooks: [UUID: @Sendable () -> Bool] = [:]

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
        if self === Self.shared {
            AirGapNetworkController.shared.setHardLockedFromPolicySync(false)
        }
    }

    /// Explicitly unlocks the pinned SHA-256 GGUF model download window while keeping cloud telemetry forbidden.
    /// Resets `_lanControlExplicitlyUnlocked = false` unless `preserveExistingLanWindow == true` (`§4.2.3`).
    @discardableResult
    public func unlockDownloadWindow(preserveExistingLanWindow: Bool = false) -> UInt64 {
        lock.lock()
        _airGapHardLocked = false
        _downloadWindowExplicitlyUnlocked = true
        if !preserveExistingLanWindow {
            _lanControlExplicitlyUnlocked = false
        }
        _policyEpoch &+= 1
        let epoch = _policyEpoch
        lock.unlock()
        if self === Self.shared {
            AirGapNetworkController.shared.setHardLockedFromPolicySync(false)
        }
        return epoch
    }

    /// Explicitly unlocks the private RFC-1918 / Tailscale LAN control window while keeping cloud egress forbidden.
    @discardableResult
    public func unlockLanControlWindow(alsoAllowPinnedDownloads: Bool = false) -> UInt64 {
        lock.lock()
        _airGapHardLocked = false
        _lanControlExplicitlyUnlocked = true
        _downloadWindowExplicitlyUnlocked = alsoAllowPinnedDownloads
        _policyEpoch &+= 1
        let epoch = _policyEpoch
        lock.unlock()
        if self === Self.shared {
            AirGapNetworkController.shared.setHardLockedFromPolicySync(false)
        }
        return epoch
    }

    /// Clears `_airGapHardLocked` without implicitly opening LAN or WAN download windows (`§4.2.3`).
    internal func syncUnlockFromSharedNetworkController() {
        lock.lock()
        if !_airGapHardLocked {
            lock.unlock()
            return
        }
        _airGapHardLocked = false
        _policyEpoch &+= 1
        lock.unlock()
    }

    public static func isStrictLoopbackProbeUrl(_ url: URL) -> Bool {
        let raw = url.absoluteString.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !raw.contains("@"),
              let components = URLComponents(url: url, resolvingAgainstBaseURL: false),
              let scheme = components.scheme?.lowercased(),
              scheme == "http" || scheme == "https",
              components.user == nil,
              components.password == nil,
              let rawHost = components.host
        else {
            return false
        }
        if let port = components.port, port <= 0 || port > 65535 {
            return false
        }
        var cleanHost = rawHost.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if cleanHost.hasPrefix("[") && cleanHost.hasSuffix("]") && cleanHost.count >= 2 {
            cleanHost = String(cleanHost.dropFirst().dropLast())
        }
        return cleanHost == "127.0.0.1" || cleanHost == "::1" || cleanHost == "localhost"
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

    /// Registers a handle-box cancellation closure by UUID so `SelfwareSubstrateClient.deinit`
    /// unregisters cleanly without forming `[weak self]` or touching `self` during teardown (`P1 #7`).
    public func registerNativeCancelHook(id: UUID, hook: @escaping @Sendable () -> Bool) {
        lock.lock()
        nativeCancelHooks[id] = hook
        lock.unlock()
    }

    public func unregisterNativeCancelHook(id: UUID) {
        lock.lock()
        nativeCancelHooks.removeValue(forKey: id)
        lock.unlock()
    }

    private func canAuthorizeUnlocked(
        purpose: AirGapTransferPurpose,
        url: URL,
        expectedSha256Pinned: Bool
    ) -> Bool {
        guard !_airGapHardLocked else {
            return false
        }
        let scheme = url.scheme?.lowercased() ?? ""
        switch purpose {
        case .verifiedModelDownload:
            return _downloadWindowExplicitlyUnlocked
                && expectedSha256Pinned
                && (scheme == "https" || scheme == "http" || scheme == "file")
        case .sovereignLanControl:
            return _lanControlExplicitlyUnlocked
                && (scheme == "http" || scheme == "https")
        case .authorizedSocialAirlockPull:
            // Explicit download/WAN window required — NEVER `_lanControlExplicitlyUnlocked` alone!
            return _downloadWindowExplicitlyUnlocked && scheme == "https"
        case .authorizedEndpointProbe:
            if Self.isStrictLoopbackProbeUrl(url) {
                return (_downloadWindowExplicitlyUnlocked || _lanControlExplicitlyUnlocked)
                    && (scheme == "http" || scheme == "https")
            }
            // WAN HTTPS endpoint probe requires explicit download/WAN window — NEVER `_lanControlExplicitlyUnlocked` alone!
            return _downloadWindowExplicitlyUnlocked && scheme == "https"
        case .cloudTelemetryUpload,
             .externalWebhookPost,
             .thirdPartyCrashReport,
             .remoteCloudInference,
             .unpinnedHttpFetch:
            return false
        }
    }

    /// Pre-flight policy gate evaluated BEFORE any `getaddrinfo` DNS resolution, `Darwin.socket`, or `task.resume()`.
    /// Requires explicit download/WAN window (`_downloadWindowExplicitlyUnlocked`) — never `_lanControlExplicitlyUnlocked`
    /// alone — for `.authorizedSocialAirlockPull` and WAN HTTPS `.authorizedEndpointProbe`, and an unlocked window
    /// for strict loopback probes (`P1 #7`).
    public func canAuthorize(
        purpose: AirGapTransferPurpose,
        url: URL,
        expectedSha256Pinned: Bool = true
    ) -> Bool {
        lock.lock()
        let allowed = canAuthorizeUnlocked(
            purpose: purpose,
            url: url,
            expectedSha256Pinned: expectedSha256Pinned
        )
        lock.unlock()
        return allowed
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
        let allowed = canAuthorizeUnlocked(
            purpose: purpose,
            url: url,
            expectedSha256Pinned: expectedSha256Pinned
        )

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

    /// Gatekeeper alias authorizing an outbound `URLSessionTask` under the current Air-Gap epoch
    /// and registering it for atomic Hard-Lock cancellation.
    @discardableResult
    public func authorizeAndRegisterTask(
        task: URLSessionTask,
        purpose: AirGapTransferPurpose,
        url: URL,
        session: URLSession? = nil,
        ownerKey: String? = nil,
        expectedSha256Pinned: Bool = true
    ) -> UUID? {
        registerTransfer(
            task: task,
            purpose: purpose,
            url: url,
            session: session,
            ownerKey: ownerKey,
            expectedSha256Pinned: expectedSha256Pinned
        )
    }

    /// Marks a registered transfer completed/terminated so active transfer accounting drains to zero.
    public func completeTransfer(_ id: UUID?) {
        guard let id else { return }
        lock.lock()
        activeTransfers.removeValue(forKey: id)
        lock.unlock()
    }

    public func completeTask(_ id: UUID?) {
        completeTransfer(id)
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
        let cancelHooks = Array(nativeCancelHooks.values)
        lock.unlock()

        for task in tasksToCancel {
            task.cancel()
        }
        for session in sessionsToInvalidate {
            session.invalidateAndCancel()
        }
        var nativeSignalled = false
        for hook in cancelHooks {
            if hook() {
                nativeSignalled = true
            }
        }
        for client in clients {
            if client.cancelActiveOperation() {
                nativeSignalled = true
            }
        }
        for observer in observers {
            observer()
        }
        if self === Self.shared {
            AirGapNetworkController.shared.setHardLockedFromPolicySync(true)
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
    // M2.2 28-Widget Parity 3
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
    public let repsField: String?
    public let lapsesField: String?
    public let lastReviewField: String?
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
        repsField: String? = nil,
        lapsesField: String? = nil,
        lastReviewField: String? = nil,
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
        self.repsField = repsField
        self.lapsesField = lapsesField
        self.lastReviewField = lastReviewField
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
        case repsField, reps_field
        case lapsesField, lapses_field
        case lastReviewField, last_review_field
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
        self.repsField = c.decodeFirst(String.self, forKeys: [.reps_field, .repsField])
        self.lapsesField = c.decodeFirst(String.self, forKeys: [.lapses_field, .lapsesField])
        self.lastReviewField = c.decodeFirst(String.self, forKeys: [.last_review_field, .lastReviewField])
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
        try c.encodeIfPresent(repsField, forKey: .reps_field)
        try c.encodeIfPresent(lapsesField, forKey: .lapses_field)
        try c.encodeIfPresent(lastReviewField, forKey: .last_review_field)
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
    public let verifiedDownloadBytesSent: UInt64
    public let pinnedDownloadBytesReceived: UInt64
    public let txAccountingBasis: String?
    /// `true` iff all 3 critical egress fields (`privacy_mode`, `cloud_bytes_sent`, `air_gap_locked`)
    /// were explicitly present and type-valid (`P1 #8`). Never fabricates `0 B` when `false`.
    public let hasCompleteCoreTelemetrySchema: Bool
    public let missingRequiredTelemetryFields: [String]
    public let ledgerDegraded: Bool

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
        lastAuditTimestamp: String? = nil,
        verifiedDownloadBytesSent: UInt64 = 0,
        pinnedDownloadBytesReceived: UInt64 = 0,
        txAccountingBasis: String? = nil,
        hasCompleteCoreTelemetrySchema: Bool = true,
        missingRequiredTelemetryFields: [String] = [],
        ledgerDegraded: Bool = false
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
        self.verifiedDownloadBytesSent = verifiedDownloadBytesSent
        self.pinnedDownloadBytesReceived = pinnedDownloadBytesReceived
        self.txAccountingBasis = txAccountingBasis
        self.hasCompleteCoreTelemetrySchema = hasCompleteCoreTelemetrySchema
        self.missingRequiredTelemetryFields = missingRequiredTelemetryFields
        self.ledgerDegraded = ledgerDegraded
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
            verifiedDownloadBytesSent: verifiedDownloadBytesSent,
            pinnedDownloadBytesReceived: pinnedDownloadBytesReceived,
            txAccountingBasis: txAccountingBasis,
            hasCompleteCoreTelemetrySchema: hasCompleteCoreTelemetrySchema,
            missingRequiredTelemetryFields: missingRequiredTelemetryFields,
            ledgerDegraded: ledgerDegraded
        )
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
        case verifiedDownloadBytesSent, verified_download_bytes_sent
        case pinnedDownloadBytesReceived, pinned_download_bytes_received
        case txAccountingBasis, tx_accounting_basis
        case ledgerDegraded, ledger_degraded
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

        let explicitLock =
            (try? c.decode(Bool.self, forKey: .airGapLocked))
            ?? (try? c.decode(Bool.self, forKey: .air_gap_locked))
            ?? (try? c.decode(Bool.self, forKey: .airgapped))
        if explicitLock == nil {
            missingFields.append("air_gap_locked")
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
            self.airGapLocked = explicitLock ?? (self.privacyMode == .sovereignDeviceOnly)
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
        self.verifiedDownloadBytesSent =
            (try? c.decodeIfPresent(UInt64.self, forKey: .verified_download_bytes_sent))
            ?? (try? c.decodeIfPresent(UInt64.self, forKey: .verifiedDownloadBytesSent))
            ?? 0
        self.pinnedDownloadBytesReceived =
            (try? c.decodeIfPresent(UInt64.self, forKey: .pinned_download_bytes_received))
            ?? (try? c.decodeIfPresent(UInt64.self, forKey: .pinnedDownloadBytesReceived))
            ?? 0
        self.txAccountingBasis =
            (try? c.decodeIfPresent(String.self, forKey: .tx_accounting_basis))
            ?? (try? c.decodeIfPresent(String.self, forKey: .txAccountingBasis))
        self.ledgerDegraded =
            (try? c.decodeIfPresent(Bool.self, forKey: .ledger_degraded))
            ?? (try? c.decodeIfPresent(Bool.self, forKey: .ledgerDegraded))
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
        try c.encode(verifiedDownloadBytesSent, forKey: .verified_download_bytes_sent)
        try c.encode(pinnedDownloadBytesReceived, forKey: .pinned_download_bytes_received)
        try c.encodeIfPresent(txAccountingBasis, forKey: .tx_accounting_basis)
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

private struct RustNestedNeuralStatus: Decodable {
    let router_loaded: Bool?
    let builder_loaded: Bool?
}

public struct DeviceProbeReport: Codable, Equatable, Sendable {
    public let totalRamBytes: UInt64
    public let availableRamBytes: UInt64
    public let jetsamTier: String
    public let recommendedKvPrecision: KvPrecision?
    public let recommendedMaxContext: UInt32
    public let gpuBackend: String
    public let hardware: MeasuredHardwareCapability?
    public let activeTier: String?
    public let routerLoaded: Bool?
    public let builderLoaded: Bool?
    public let urgentThermalCode: UInt8?

    public var isTier1RouterOnly: Bool {
        guard let norm = activeTier?
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
            .replacingOccurrences(of: "_", with: "")
            .replacingOccurrences(of: "-", with: "")
        else {
            return false
        }
        return norm == "tier1routeronly" || norm == "routeronly"
    }

    public init(
        totalRamBytes: UInt64,
        availableRamBytes: UInt64,
        jetsamTier: String,
        recommendedKvPrecision: KvPrecision? = nil,
        recommendedMaxContext: UInt32,
        gpuBackend: String,
        hardware: MeasuredHardwareCapability? = nil,
        activeTier: String? = nil,
        routerLoaded: Bool? = nil,
        builderLoaded: Bool? = nil,
        urgentThermalCode: UInt8? = nil
    ) {
        self.totalRamBytes = totalRamBytes
        self.availableRamBytes = availableRamBytes
        self.jetsamTier = jetsamTier
        self.recommendedKvPrecision = recommendedKvPrecision
        self.recommendedMaxContext = recommendedMaxContext
        self.gpuBackend = gpuBackend
        self.hardware = hardware
        self.activeTier = activeTier
        self.routerLoaded = routerLoaded
        self.builderLoaded = builderLoaded
        self.urgentThermalCode = urgentThermalCode
    }

    enum CodingKeys: String, CodingKey {
        case totalRamBytes, total_ram_bytes
        case availableRamBytes, available_ram_bytes
        case jetsamTier, jetsam_tier
        case recommendedKvPrecision, recommended_kv_precision
        case recommendedMaxContext, recommended_max_context
        case gpuBackend, gpu_backend
        case profile, plan, hardware, neural
        case activeTier, active_tier
        case urgentThermalCode, urgent_thermal_code
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let nestedProfile = try? c.decodeIfPresent(RustNestedProfile.self, forKey: .profile)
        let nestedPlan = try? c.decodeIfPresent(RustNestedPlan.self, forKey: .plan)
        let nestedHardware = try? c.decodeIfPresent(MeasuredHardwareCapability.self, forKey: .hardware)
        let nestedNeural = try? c.decodeIfPresent(RustNestedNeuralStatus.self, forKey: .neural)

        self.hardware = nestedHardware
        self.activeTier =
            (try? c.decodeIfPresent(String.self, forKey: .active_tier))
            ?? (try? c.decodeIfPresent(String.self, forKey: .activeTier))
        self.routerLoaded = nestedNeural?.router_loaded
        self.builderLoaded = nestedNeural?.builder_loaded
        self.urgentThermalCode =
            (try? c.decodeIfPresent(UInt8.self, forKey: .urgent_thermal_code))
            ?? (try? c.decodeIfPresent(UInt8.self, forKey: .urgentThermalCode))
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

    public var hasVerifiedBuilderWeights: Bool {
        verifiedModels.contains { entry in
            guard entry.sha256Verified else { return false }
            let idLower = entry.id.lowercased()
            let roleLower = entry.role.lowercased()
            if idLower.contains("functiongemma") || roleLower == "router" {
                return false
            }
            return true
        }
    }

    public var isNeuralLiveReady: Bool {
        if ok && routerReady && builderReady { return true }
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
        thermalState: String = "Unmeasured",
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

    public init(
        sanitizedText: String,
        blocked: Bool,
        modified: Bool = false,
        secretsRedacted: Int = 0,
        piiRedacted: Int = 0,
        urlTrackersStripped: Int = 0,
        exifTagsStripped: Int = 0,
        gpsTagsRemaining: Int = 0,
        findings: [AirlockFinding] = [],
        sanitizedAttachmentBase64: String? = nil,
        hapticTrigger: HapticTriggerSpec? = nil
    ) {
        self.sanitizedText = sanitizedText
        self.blocked = blocked
        self.modified = modified
        self.secretsRedacted = secretsRedacted
        self.piiRedacted = piiRedacted
        self.urlTrackersStripped = urlTrackersStripped
        self.exifTagsStripped = exifTagsStripped
        self.gpsTagsRemaining = gpsTagsRemaining
        self.findings = findings
        self.sanitizedAttachmentBase64 = sanitizedAttachmentBase64
        self.hapticTrigger = hapticTrigger
    }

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
    case modeTransitionFenced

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
        case .modeTransitionFenced:
            return "Discarded superseded mesh response across Preview Mode transition."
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

    public init(
        approvalId: String,
        toolName: String,
        riskLabel: String,
        summary: String,
        diffOrPreview: String,
        payloadSha256: String,
        serverNonce: String,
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
        self.isLocalPreview = false
    }

    public var hasValidLiveWireFields: Bool {
        MeshHexCodec.isValidMeshSlug(approvalId, minLen: 4, maxLen: 64)
            && !toolName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && MeshHexCodec.isValidLowerOrUpperHex(payloadSha256, byteCount: 32)
            && MeshHexCodec.isValidMeshSlug(biometricChallengeNonce, minLen: 8, maxLen: 128)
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

    public static let appleAppAttestProductionAaguid = Data("appattest\0\0\0\0\0\0\0".utf8)
    public static let appleAppAttestDevelopmentAaguid = Data("appattestdevelop".utf8)

    /// Validates Apple App Attest App ID `<TeamID>.<BundleID>` format (`4..=16` uppercase ASCII alphanumeric `TeamID` + `>= 2` bundle segments).
    public static func isValidAppleAppAttestAppId(_ raw: String) -> Bool {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty,
              trimmed == raw,
              trimmed.count <= 256,
              !trimmed.contains(".."),
              !trimmed.hasPrefix("."),
              !trimmed.hasSuffix("."),
              !trimmed.unicodeScalars.contains(where: { CharacterSet.whitespacesAndNewlines.contains($0) || CharacterSet.controlCharacters.contains($0) })
        else {
            return false
        }
        let parts = trimmed.split(separator: ".", maxSplits: 1, omittingEmptySubsequences: false)
        guard parts.count == 2 else { return false }
        let teamId = parts[0]
        let bundleId = parts[1]
        guard (4...16).contains(teamId.count),
              teamId.utf8.allSatisfy({ ($0 >= 0x30 && $0 <= 0x39) || ($0 >= 0x41 && $0 <= 0x5A) })
        else {
            return false
        }
        let bundleSegments = bundleId.split(separator: ".", omittingEmptySubsequences: false)
        guard bundleSegments.count >= 2 else { return false }
        return bundleSegments.allSatisfy { seg in
            guard let first = seg.utf8.first else { return false }
            let firstAlnum = (first >= 0x30 && first <= 0x39)
                || (first >= 0x41 && first <= 0x5A)
                || (first >= 0x61 && first <= 0x7A)
            guard firstAlnum else { return false }
            return seg.utf8.allSatisfy { b in
                (b >= 0x30 && b <= 0x39)
                    || (b >= 0x41 && b <= 0x5A)
                    || (b >= 0x61 && b <= 0x7A)
                    || b == 0x2D
                    || b == 0x5F
            }
        }
    }

    /// Resolves `<TeamID>.<BundleID>` from explicit override, environment, or Info.plist, failing closed when unconfigured or malformed (`P0 #2`).
    public static func resolveAppleAppAttestAppId(
        explicitAppId: String? = nil,
        bundle: Bundle = .main,
        environment: [String: String] = ProcessInfo.processInfo.environment
    ) throws -> String {
        if let exp = explicitAppId?.trimmingCharacters(in: .whitespacesAndNewlines), !exp.isEmpty {
            guard isValidAppleAppAttestAppId(exp) else {
                throw MeshProtocolError.appAttestFailed(
                    "Invalid explicit Apple App Attest App ID '\(exp)' (expected '<TeamID>.<BundleID>' with 4..=16 uppercase ASCII alphanumeric TeamID)."
                )
            }
            return exp
        }
        if let envAppId = environment["SELFWARE_APPLE_APP_ATTEST_APP_ID"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
           !envAppId.isEmpty
        {
            guard isValidAppleAppAttestAppId(envAppId) else {
                throw MeshProtocolError.appAttestFailed(
                    "Invalid SELFWARE_APPLE_APP_ATTEST_APP_ID '\(envAppId)' (expected '<TeamID>.<BundleID>' with 4..=16 uppercase ASCII alphanumeric TeamID)."
                )
            }
            return envAppId
        }
        if let infoAppId = (bundle.object(forInfoDictionaryKey: "SelfwareAppAttestAppId") as? String)?
            .trimmingCharacters(in: .whitespacesAndNewlines),
           !infoAppId.isEmpty,
           !infoAppId.contains("$(")
        {
            guard isValidAppleAppAttestAppId(infoAppId) else {
                throw MeshProtocolError.appAttestFailed(
                    "Invalid Info.plist SelfwareAppAttestAppId '\(infoAppId)' (expected '<TeamID>.<BundleID>')."
                )
            }
            return infoAppId
        }
        let rawPrefix = ((bundle.object(forInfoDictionaryKey: "AppIdentifierPrefix") as? String)
            ?? (bundle.object(forInfoDictionaryKey: "TeamIdentifierPrefix") as? String))?
            .trimmingCharacters(in: CharacterSet(charactersIn: ". \t\n\r"))
        if let prefix = rawPrefix,
           !prefix.isEmpty,
           !prefix.contains("$("),
           let bundleId = bundle.bundleIdentifier?.trimmingCharacters(in: .whitespacesAndNewlines),
           !bundleId.isEmpty,
           !bundleId.contains("$(")
        {
            let candidate = "\(prefix).\(bundleId)"
            guard isValidAppleAppAttestAppId(candidate) else {
                throw MeshProtocolError.appAttestFailed(
                    "Invalid Info.plist AppIdentifierPrefix/BundleID combination '\(candidate)' (expected '<TeamID>.<BundleID>')."
                )
            }
            return candidate
        }
        throw MeshProtocolError.appAttestFailed(
            "Missing Apple App Attest App ID '<TeamID>.<BundleID>' (no placeholder fallback permitted; configure AppIdentifierPrefix / SelfwareAppAttestAppId in Info.plist, SELFWARE_APPLE_APP_ATTEST_APP_ID, or pass explicit appAttestAppId)."
        )
    }

    /// Canonical sorted-key JSON client data bound into `DCAppAttestService.shared.attestKey(keyId, clientDataHash: SHA256(canonicalClientDataJson))` (`P0 #1` & `P0 #2`).
    /// Binds `"app_id"` (`<TeamID>.<BundleID>`) AND `"biometric_enrollment_signature_hex"` directly inside `clientDataJson` BEFORE computing `SHA256(clientDataJson)`.
    public static func buildAppAttestClientDataJson(
        deviceId: String,
        platform: String = "ios",
        biometricPubkeyHex: String,
        challengeNonceHex: String,
        appId: String? = nil,
        biometricEnrollmentSignatureHex: String
    ) throws -> String {
        let resolvedAppId = try resolveAppleAppAttestAppId(explicitAppId: appId)
        let dev = deviceId.trimmingCharacters(in: .whitespacesAndNewlines)
        let plat = platform.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let bio = biometricPubkeyHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let nonce = challengeNonceHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let sig = biometricEnrollmentSignatureHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let dict: [String: String] = [
            "app_id": resolvedAppId,
            "biometric_enrollment_signature_hex": sig,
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
        return "{\"app_id\":\"\(resolvedAppId)\",\"biometric_enrollment_signature_hex\":\"\(sig)\",\"biometric_pubkey_hex\":\"\(bio)\",\"challenge_nonce_hex\":\"\(nonce)\",\"device_id\":\"\(dev)\",\"platform\":\"\(plat)\"}"
    }

    public static func buildBiometricEnrollmentChallengeTranscript(
        deviceId: String,
        platform: String = "ios",
        biometricPubkeyHex: String,
        challengeNonceHex: String,
        timestampMs: UInt64 = 0
    ) -> String {
        _ = timestampMs
        let dev = deviceId.trimmingCharacters(in: .whitespacesAndNewlines)
        let plat = platform.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let bio = biometricPubkeyHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let nonce = challengeNonceHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return "selfware-mesh-biometric-attestation:v1:\(dev):\(plat):\(bio):\(nonce)"
    }

    public static func buildBiometricKeyBindTranscript(
        deviceId: String,
        devicePublicKeyHex: String,
        biometricPubkeyHex: String,
        timestampMs: UInt64
    ) -> String {
        let dev = deviceId.trimmingCharacters(in: .whitespacesAndNewlines)
        let dpk = devicePublicKeyHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let bpk = biometricPubkeyHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return "selfware-mesh-biometric-bind:v1:\(dev):\(dpk):\(bpk):\(timestampMs)"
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

    public static func computeApprovalsDigestSha256(
        approvals: [MobilePendingApproval]
    ) -> String {
        let lines = approvals.map { card in
            "\(card.approvalId):\(card.payloadSha256.lowercased()):\(card.biometricChallengeNonce.lowercased()):\(card.expiresAtUnixMs)"
        }.joined(separator: "\n")
        return SHA256.hash(data: Data(lines.utf8)).map { String(format: "%02x", $0) }.joined()
    }

    public static func buildPollAckTranscript(
        deviceId: String,
        requestTimestampMs: UInt64,
        polledAtUnixMs: UInt64,
        count: Int,
        approvalsDigestSha256: String
    ) -> String {
        let dev = deviceId.trimmingCharacters(in: .whitespacesAndNewlines)
        let digest = approvalsDigestSha256.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return "selfware-mesh-poll-ack:v1:\(dev):\(requestTimestampMs):\(polledAtUnixMs):\(count):\(digest)"
    }

    public static func buildDecideAckTranscript(
        approvalId: String,
        deviceId: String,
        decision: String,
        permissionAnswer: String,
        payloadSha256: String,
        toctouMode: String = "workspace_files",
        toctouVerified: Bool,
        workspaceToctouVerified: Bool? = nil,
        closureToctouVerified: Bool? = nil,
        idempotentReplay: Bool = false,
        hardwareAttestationVerified: Bool,
        decidedAtUnixMs: UInt64,
        cloudBytesSent: UInt64 = 0
    ) -> String {
        let appr = approvalId.trimmingCharacters(in: .whitespacesAndNewlines)
        let dev = deviceId.trimmingCharacters(in: .whitespacesAndNewlines)
        let dec = decision.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let perm = permissionAnswer.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let sha = payloadSha256.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let toctouModeLower = toctouMode.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let wsVerified = workspaceToctouVerified ?? (toctouModeLower == "workspace_files" && toctouVerified)
        let clVerified = closureToctouVerified ?? ((toctouModeLower == "closure" || toctouModeLower == "workspace_files") && toctouVerified)
        return "selfware-mesh-decide-ack:v2:\(appr):\(dev):\(dec):\(perm):\(sha):\(toctouModeLower):\(toctouVerified):\(wsVerified):\(clVerified):\(idempotentReplay):\(hardwareAttestationVerified):\(decidedAtUnixMs):\(cloudBytesSent)"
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
        guard let desktopPkData = MeshHexCodec.decodeHex(desktopPublicKeyHex, expectedBytes: 32) else {
            throw MeshProtocolError.desktopSignatureInvalid("Malformed 32-byte desktop_public_key_hex.")
        }
        let computedFp = SHA256.hash(data: desktopPkData).map { String(format: "%02x", $0) }.joined()
        let suppliedAckFp = desktopFingerprintHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let expectedHsFp = expectedHandshake.desktopFingerprintHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard suppliedAckFp.count >= 16, computedFp.hasPrefix(suppliedAckFp) else {
            throw MeshProtocolError.desktopSignatureInvalid("Desktop public key SHA-256 fingerprint failed check.")
        }
        if !expectedHsFp.isEmpty {
            guard expectedHsFp.count >= 16, computedFp.hasPrefix(expectedHsFp) else {
                throw MeshProtocolError.desktopSignatureInvalid("Desktop fingerprint mismatch against pairing URI.")
            }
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

/// Response from `GET /api/mesh/approvals` on desktop `DeviceMeshHub`:
/// `{ approvals, count, polled_at_unix_ms, approvals_digest_sha256, desktop_public_key_hex, desktop_fingerprint_hex, desktop_signature_hex, cloud_bytes_sent }`.
public struct MeshApprovalsPollEnvelope: Codable, Equatable, Sendable {
    public let approvals: [MobilePendingApproval]
    public let count: Int
    public let polledAtUnixMs: UInt64?
    public let approvalsDigestSha256: String?
    public let desktopPublicKeyHex: String?
    public let desktopFingerprintHex: String?
    public let desktopSignatureHex: String?
    public let cloudBytesSent: UInt64?

    enum CodingKeys: String, CodingKey {
        case approvals
        case count
        case polledAtUnixMs = "polled_at_unix_ms"
        case polledAtMs = "polled_at_ms"
        case approvalsDigestSha256 = "approvals_digest_sha256"
        case desktopPublicKeyHex = "desktop_public_key_hex"
        case desktopFingerprintHex = "desktop_fingerprint_hex"
        case desktopSignatureHex = "desktop_signature_hex"
        case cloudBytesSent = "cloud_bytes_sent"
    }

    public init(
        approvals: [MobilePendingApproval],
        count: Int,
        polledAtUnixMs: UInt64? = nil,
        approvalsDigestSha256: String? = nil,
        desktopPublicKeyHex: String? = nil,
        desktopFingerprintHex: String? = nil,
        desktopSignatureHex: String? = nil,
        cloudBytesSent: UInt64? = 0
    ) throws {
        guard count == approvals.count else {
            throw MeshProtocolError.countMismatch(declared: count, actual: approvals.count)
        }
        guard let cloudBytesSent else {
            throw MeshProtocolError.unexpectedCloudBytes(1)
        }
        if cloudBytesSent != 0 {
            throw MeshProtocolError.unexpectedCloudBytes(cloudBytesSent)
        }
        for card in approvals where !card.hasValidLiveWireFields {
            throw MeshProtocolError.invalidApprovalCard(card.approvalId)
        }
        self.approvals = approvals
        self.count = count
        self.polledAtUnixMs = polledAtUnixMs
        self.approvalsDigestSha256 = approvalsDigestSha256
        self.desktopPublicKeyHex = desktopPublicKeyHex
        self.desktopFingerprintHex = desktopFingerprintHex
        self.desktopSignatureHex = desktopSignatureHex
        self.cloudBytesSent = cloudBytesSent
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let decodedApprovals = try c.decode([MobilePendingApproval].self, forKey: .approvals)
        let decodedCount = try c.decode(Int.self, forKey: .count)
        let decodedPolledAt = (try? c.decodeIfPresent(UInt64.self, forKey: .polledAtUnixMs))
            ?? (try? c.decodeIfPresent(UInt64.self, forKey: .polledAtMs))
        let decodedDigest = try c.decodeIfPresent(String.self, forKey: .approvalsDigestSha256)
        let decodedDesktopPk = try c.decodeIfPresent(String.self, forKey: .desktopPublicKeyHex)
        let decodedDesktopFp = try c.decodeIfPresent(String.self, forKey: .desktopFingerprintHex)
        let decodedDesktopSig = try c.decodeIfPresent(String.self, forKey: .desktopSignatureHex)
        let decodedCloud = try c.decode(UInt64.self, forKey: .cloudBytesSent)
        guard decodedCount == decodedApprovals.count else {
            throw DecodingError.dataCorruptedError(
                forKey: .count,
                in: c,
                debugDescription: "Envelope count (\(decodedCount)) != approvals.count (\(decodedApprovals.count))"
            )
        }
        if decodedCloud != 0 {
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
        self.polledAtUnixMs = decodedPolledAt
        self.approvalsDigestSha256 = decodedDigest
        self.desktopPublicKeyHex = decodedDesktopPk
        self.desktopFingerprintHex = decodedDesktopFp
        self.desktopSignatureHex = decodedDesktopSig
        self.cloudBytesSent = decodedCloud
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(approvals, forKey: .approvals)
        try c.encode(count, forKey: .count)
        try c.encodeIfPresent(polledAtUnixMs, forKey: .polledAtUnixMs)
        try c.encodeIfPresent(approvalsDigestSha256, forKey: .approvalsDigestSha256)
        try c.encodeIfPresent(desktopPublicKeyHex, forKey: .desktopPublicKeyHex)
        try c.encodeIfPresent(desktopFingerprintHex, forKey: .desktopFingerprintHex)
        try c.encodeIfPresent(desktopSignatureHex, forKey: .desktopSignatureHex)
        try c.encode(cloudBytesSent ?? 0, forKey: .cloudBytesSent)
    }

    /// Cryptographically verifies the desktop Ed25519 signature over the poll response transcript (`P1 #8`):
    /// `"selfware-mesh-poll-ack:v1:\(deviceId):\(requestTimestampMs):\(polledAtUnixMs):\(count):\(approvalsDigestSha256Lower)"`.
    public func verifyDesktopSignature(
        expectedDesktopPubkeyHex: String,
        deviceId: String,
        requestTimestampMs: UInt64,
        maxClockSkewMs: UInt64 = MeshDecideAckEnvelope.maxDecisionClockSkewMs
    ) throws {
        let pinnedPk = expectedDesktopPubkeyHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard let pkData = MeshHexCodec.decodeHex(pinnedPk, expectedBytes: 32),
              let verifyingKey = try? Curve25519.Signing.PublicKey(rawRepresentation: pkData)
        else {
            throw MeshProtocolError.desktopSignatureInvalid("Malformed QR-pinned desktop Ed25519 public key.")
        }
        if let suppliedPk = desktopPublicKeyHex?.trimmingCharacters(in: .whitespacesAndNewlines),
           !suppliedPk.isEmpty,
           suppliedPk.caseInsensitiveCompare(pinnedPk) != .orderedSame
        {
            throw MeshProtocolError.desktopPublicKeyMismatch(expected: pinnedPk, actual: suppliedPk)
        }
        let expectedFp = SHA256.hash(data: pkData).map { String(format: "%02x", $0) }.joined()
        if let suppliedFp = desktopFingerprintHex?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
           !suppliedFp.isEmpty
        {
            guard expectedFp.hasPrefix(suppliedFp) || suppliedFp.hasPrefix(String(expectedFp.prefix(16))) else {
                throw MeshProtocolError.desktopSignatureInvalid("Poll response desktop_fingerprint_hex mismatches QR-pinned desktop public key.")
            }
        }
        guard let polledAt = polledAtUnixMs, polledAt > 0 else {
            throw MeshProtocolError.desktopSignatureInvalid("Poll response missing valid polled_at_unix_ms.")
        }
        if requestTimestampMs > 0 && maxClockSkewMs > 0 {
            let skew = polledAt >= requestTimestampMs ? (polledAt - requestTimestampMs) : (requestTimestampMs - polledAt)
            guard skew <= maxClockSkewMs else {
                throw MeshProtocolError.desktopSignatureInvalid(
                    "Poll response polled_at_unix_ms (\(polledAt)) outside bounded skew of request timestamp (\(requestTimestampMs))."
                )
            }
        }
        let computedDigest = MeshProtocolSchemas.computeApprovalsDigestSha256(approvals: approvals)
        guard let rawDigest = approvalsDigestSha256?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !rawDigest.isEmpty,
              rawDigest == computedDigest
        else {
            throw MeshProtocolError.desktopSignatureInvalid("Poll response approvals_digest_sha256 missing or mismatched against cards.")
        }
        guard let rawSig = desktopSignatureHex?.trimmingCharacters(in: .whitespacesAndNewlines),
              let sigData = MeshHexCodec.decodeHex(rawSig, expectedBytes: 64)
        else {
            throw MeshProtocolError.desktopSignatureInvalid("Poll response missing or malformed 64-byte desktop_signature_hex.")
        }
        let transcript = MeshProtocolSchemas.buildPollAckTranscript(
            deviceId: deviceId,
            requestTimestampMs: requestTimestampMs,
            polledAtUnixMs: polledAt,
            count: count,
            approvalsDigestSha256: computedDigest
        )
        guard verifyingKey.isValidSignature(sigData, for: Data(transcript.utf8)) else {
            throw MeshProtocolError.desktopSignatureInvalid("Ed25519 signature verification failed on approvals poll response.")
        }
    }
}

/// Response from `POST /api/mesh/approvals/:id/decide` on desktop `DeviceMeshHub`.
public struct MeshDecideAckEnvelope: Codable, Equatable, Sendable {
    public static let maxDecisionClockSkewMs: UInt64 = 120_000
    public static let allowedToctouModes: Set<String> = ["workspace_files", "closure", "none"]

    public let status: String
    public let idempotentReplay: Bool
    public let approvalId: String
    public let decision: String
    public let permissionAnswer: String
    public let payloadSha256: String
    public let decidedByDeviceId: String
    public let toctouMode: String
    public let toctouVerified: Bool
    public let workspaceToctouVerified: Bool?
    public let closureToctouVerified: Bool?
    public let biometricKeySignatureValid: Bool
    public let hardwareAttestationVerified: Bool
    public let biometricVerified: Bool
    public let decidedAtUnixMs: UInt64
    public var serverCommitTimestampMs: UInt64 { decidedAtUnixMs }
    public let desktopPublicKeyHex: String?
    public let desktopFingerprintHex: String?
    public let desktopSignatureHex: String?
    public let cloudBytesSent: UInt64

    enum CodingKeys: String, CodingKey {
        case status
        case idempotentReplay = "idempotent_replay"
        case approvalId = "approval_id"
        case decision
        case permissionAnswer = "permission_answer"
        case payloadSha256 = "payload_sha256"
        case decidedByDeviceId = "decided_by_device_id"
        case toctouMode = "toctou_mode"
        case toctouVerified = "toctou_verified"
        case workspaceToctouVerified = "workspace_toctou_verified"
        case closureToctouVerified = "closure_toctou_verified"
        case biometricKeySignatureValid = "biometric_key_signature_valid"
        case hardwareAttestationVerified = "hardware_attestation_verified"
        case biometricVerified = "biometric_verified"
        case serverCommitTimestampMs = "server_commit_timestamp_ms"
        case decidedAtUnixMs = "decided_at_unix_ms"
        case desktopPublicKeyHex = "desktop_public_key_hex"
        case desktopFingerprintHex = "desktop_fingerprint_hex"
        case desktopSignatureHex = "desktop_signature_hex"
        case cloudBytesSent = "cloud_bytes_sent"
    }

    public init(
        status: String,
        idempotentReplay: Bool = false,
        approvalId: String,
        decision: String,
        permissionAnswer: String,
        payloadSha256: String,
        decidedByDeviceId: String = "ios-selfware-mobile",
        toctouMode: String? = nil,
        toctouVerified: Bool,
        workspaceToctouVerified: Bool? = nil,
        closureToctouVerified: Bool? = nil,
        biometricKeySignatureValid: Bool,
        hardwareAttestationVerified: Bool,
        biometricVerified: Bool,
        serverCommitTimestampMs: UInt64? = nil,
        decidedAtUnixMs: UInt64 = UInt64(Date().timeIntervalSince1970 * 1000),
        desktopPublicKeyHex: String? = nil,
        desktopFingerprintHex: String? = nil,
        desktopSignatureHex: String? = nil,
        cloudBytesSent: UInt64 = 0
    ) {
        self.status = status
        self.idempotentReplay = idempotentReplay
        self.approvalId = approvalId
        self.decision = decision
        self.permissionAnswer = permissionAnswer
        self.payloadSha256 = payloadSha256
        self.decidedByDeviceId = decidedByDeviceId
        let resolvedMode: String
        if let explicitMode = toctouMode?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
           !explicitMode.isEmpty
        {
            resolvedMode = explicitMode
        } else if closureToctouVerified == true && workspaceToctouVerified == false {
            resolvedMode = "closure"
        } else if !toctouVerified && workspaceToctouVerified != true && closureToctouVerified != true {
            resolvedMode = "none"
        } else {
            resolvedMode = "workspace_files"
        }
        self.toctouMode = resolvedMode
        self.toctouVerified = toctouVerified
        self.workspaceToctouVerified = workspaceToctouVerified ?? (resolvedMode == "workspace_files" && toctouVerified)
        self.closureToctouVerified = closureToctouVerified ?? ((resolvedMode == "closure" || resolvedMode == "workspace_files") && toctouVerified)
        self.biometricKeySignatureValid = biometricKeySignatureValid
        self.hardwareAttestationVerified = hardwareAttestationVerified
        self.biometricVerified = biometricVerified
        self.decidedAtUnixMs = serverCommitTimestampMs ?? decidedAtUnixMs
        self.desktopPublicKeyHex = desktopPublicKeyHex
        self.desktopFingerprintHex = desktopFingerprintHex
        self.desktopSignatureHex = desktopSignatureHex
        self.cloudBytesSent = cloudBytesSent
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.status = try c.decode(String.self, forKey: .status)
        self.idempotentReplay = try c.decodeIfPresent(Bool.self, forKey: .idempotentReplay) ?? false
        self.approvalId = try c.decode(String.self, forKey: .approvalId)
        self.decision = try c.decode(String.self, forKey: .decision)
        let decodedPermissionAnswer = try c.decode(String.self, forKey: .permissionAnswer)
        guard !decodedPermissionAnswer.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            throw DecodingError.dataCorruptedError(
                forKey: .permissionAnswer,
                in: c,
                debugDescription: "permission_answer must be explicitly present and non-empty."
            )
        }
        self.permissionAnswer = decodedPermissionAnswer
        self.payloadSha256 = try c.decode(String.self, forKey: .payloadSha256)
        let decodedByDevice = try c.decode(String.self, forKey: .decidedByDeviceId)
            .trimmingCharacters(in: .whitespacesAndNewlines)
        guard !decodedByDevice.isEmpty else {
            throw DecodingError.dataCorruptedError(
                forKey: .decidedByDeviceId,
                in: c,
                debugDescription: "decided_by_device_id must be explicitly present and non-empty."
            )
        }
        self.decidedByDeviceId = decodedByDevice
        let rawMode = try c.decode(String.self, forKey: .toctouMode)
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        guard Self.allowedToctouModes.contains(rawMode) else {
            throw DecodingError.dataCorruptedError(
                forKey: .toctouMode,
                in: c,
                debugDescription: "Unsupported toctou_mode '\(rawMode)' (expected 'workspace_files', 'closure', or 'none')."
            )
        }
        self.toctouMode = rawMode
        self.toctouVerified = try c.decode(Bool.self, forKey: .toctouVerified)
        self.workspaceToctouVerified = try c.decode(Bool.self, forKey: .workspaceToctouVerified)
        self.closureToctouVerified = try c.decode(Bool.self, forKey: .closureToctouVerified)
        self.biometricKeySignatureValid = try c.decode(Bool.self, forKey: .biometricKeySignatureValid)
        self.hardwareAttestationVerified = try c.decode(Bool.self, forKey: .hardwareAttestationVerified)
        self.biometricVerified = try c.decode(Bool.self, forKey: .biometricVerified)

        let explicitServerCommitTs = try c.decodeIfPresent(UInt64.self, forKey: .serverCommitTimestampMs)
        let explicitDecidedAtTs = try c.decodeIfPresent(UInt64.self, forKey: .decidedAtUnixMs)
        if let sTs = explicitServerCommitTs, let dTs = explicitDecidedAtTs, sTs != dTs {
            throw DecodingError.dataCorruptedError(
                forKey: .serverCommitTimestampMs,
                in: c,
                debugDescription: "server_commit_timestamp_ms (\(sTs)) does not match decided_at_unix_ms (\(dTs))."
            )
        }
        guard let resolvedCommitTs = explicitServerCommitTs ?? explicitDecidedAtTs else {
            throw DecodingError.keyNotFound(
                CodingKeys.serverCommitTimestampMs,
                DecodingError.Context(
                    codingPath: decoder.codingPath,
                    debugDescription: "Missing required server_commit_timestamp_ms / decided_at_unix_ms."
                )
            )
        }
        guard resolvedCommitTs > 0 else {
            throw DecodingError.dataCorruptedError(
                forKey: explicitServerCommitTs != nil ? .serverCommitTimestampMs : .decidedAtUnixMs,
                in: c,
                debugDescription: "Decision commit timestamp must be > 0."
            )
        }
        self.decidedAtUnixMs = resolvedCommitTs

        self.desktopPublicKeyHex = try c.decodeIfPresent(String.self, forKey: .desktopPublicKeyHex)
        self.desktopFingerprintHex = try c.decodeIfPresent(String.self, forKey: .desktopFingerprintHex)
        self.desktopSignatureHex = try c.decodeIfPresent(String.self, forKey: .desktopSignatureHex)

        let decodedCloud = try c.decode(UInt64.self, forKey: .cloudBytesSent)
        guard decodedCloud == 0 else {
            throw DecodingError.dataCorruptedError(
                forKey: .cloudBytesSent,
                in: c,
                debugDescription: "Non-zero cloud_bytes_sent (\(decodedCloud)) in mesh decide ack envelope."
            )
        }
        self.cloudBytesSent = decodedCloud
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        let normMode = toctouMode.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let wsVal = workspaceToctouVerified ?? (normMode == "workspace_files" && toctouVerified)
        let clVal = closureToctouVerified ?? ((normMode == "closure" || normMode == "workspace_files") && toctouVerified)
        try c.encode(status, forKey: .status)
        try c.encode(idempotentReplay, forKey: .idempotentReplay)
        try c.encode(approvalId, forKey: .approvalId)
        try c.encode(decision, forKey: .decision)
        try c.encode(permissionAnswer, forKey: .permissionAnswer)
        try c.encode(payloadSha256, forKey: .payloadSha256)
        try c.encode(decidedByDeviceId, forKey: .decidedByDeviceId)
        try c.encode(normMode, forKey: .toctouMode)
        try c.encode(toctouVerified, forKey: .toctouVerified)
        try c.encode(wsVal, forKey: .workspaceToctouVerified)
        try c.encode(clVal, forKey: .closureToctouVerified)
        try c.encode(biometricKeySignatureValid, forKey: .biometricKeySignatureValid)
        try c.encode(hardwareAttestationVerified, forKey: .hardwareAttestationVerified)
        try c.encode(biometricVerified, forKey: .biometricVerified)
        try c.encode(decidedAtUnixMs, forKey: .serverCommitTimestampMs)
        try c.encode(decidedAtUnixMs, forKey: .decidedAtUnixMs)
        try c.encodeIfPresent(desktopPublicKeyHex, forKey: .desktopPublicKeyHex)
        try c.encodeIfPresent(desktopFingerprintHex, forKey: .desktopFingerprintHex)
        try c.encodeIfPresent(desktopSignatureHex, forKey: .desktopSignatureHex)
        try c.encode(cloudBytesSent, forKey: .cloudBytesSent)
    }

    /// Cryptographically verifies the desktop Ed25519 signature over the locked v2 decision response transcript (`P0 #3`):
    /// `"selfware-mesh-decide-ack:v2:\(appr):\(dev):\(dec):\(perm):\(sha):\(toctouModeLower):\(toctouVerified):\(workspaceToctouVerified):\(closureToctouVerified):\(idempotentReplay):\(hardwareAttestationVerified):\(decidedAtUnixMs):\(cloudBytesSent)"`.
    public func verifyDesktopSignature(
        expectedDesktopPubkeyHex: String,
        deviceId: String
    ) throws {
        let trimmedDevice = deviceId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedDevice.isEmpty else {
            throw MeshProtocolError.desktopSignatureInvalid("Missing non-empty deviceId for decide ack signature verification.")
        }
        let pinnedPk = expectedDesktopPubkeyHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard let pkData = MeshHexCodec.decodeHex(pinnedPk, expectedBytes: 32),
              let verifyingKey = try? Curve25519.Signing.PublicKey(rawRepresentation: pkData)
        else {
            throw MeshProtocolError.desktopSignatureInvalid("Malformed QR-pinned desktop Ed25519 public key.")
        }
        if let suppliedPk = desktopPublicKeyHex?.trimmingCharacters(in: .whitespacesAndNewlines),
           !suppliedPk.isEmpty,
           suppliedPk.caseInsensitiveCompare(pinnedPk) != .orderedSame
        {
            throw MeshProtocolError.desktopPublicKeyMismatch(expected: pinnedPk, actual: suppliedPk)
        }
        let expectedFp = SHA256.hash(data: pkData).map { String(format: "%02x", $0) }.joined()
        if let suppliedFp = desktopFingerprintHex?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
           !suppliedFp.isEmpty
        {
            guard expectedFp.hasPrefix(suppliedFp) || suppliedFp.hasPrefix(String(expectedFp.prefix(16))) else {
                throw MeshProtocolError.desktopSignatureInvalid("Decide ack desktop_fingerprint_hex mismatches QR-pinned desktop public key.")
            }
        }
        guard let rawSig = desktopSignatureHex?.trimmingCharacters(in: .whitespacesAndNewlines),
              let sigData = MeshHexCodec.decodeHex(rawSig, expectedBytes: 64)
        else {
            throw MeshProtocolError.desktopSignatureInvalid("Decide ack missing or malformed 64-byte desktop_signature_hex.")
        }
        let normMode = toctouMode.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard let wsFlag = workspaceToctouVerified, let clFlag = closureToctouVerified else {
            throw MeshProtocolError.decideAckInvalid("Decide ack missing explicit workspace_toctou_verified / closure_toctou_verified flags.")
        }
        let transcript = MeshProtocolSchemas.buildDecideAckTranscript(
            approvalId: approvalId,
            deviceId: trimmedDevice,
            decision: decision,
            permissionAnswer: permissionAnswer,
            payloadSha256: payloadSha256,
            toctouMode: normMode,
            toctouVerified: toctouVerified,
            workspaceToctouVerified: wsFlag,
            closureToctouVerified: clFlag,
            idempotentReplay: idempotentReplay,
            hardwareAttestationVerified: hardwareAttestationVerified,
            decidedAtUnixMs: decidedAtUnixMs,
            cloudBytesSent: cloudBytesSent
        )
        guard verifyingKey.isValidSignature(sigData, for: Data(transcript.utf8)) else {
            throw MeshProtocolError.desktopSignatureInvalid("Ed25519 signature verification failed on decide ack v2 response.")
        }
    }

    /// Returns `true` iff `toctouMode` is `"workspace_files"` or `"closure"`, `toctouVerified == true`,
    /// and dual TOCTOU sub-flags satisfy the mode without dishonest claims (`P0 #3`).
    public var hasVerifiedDualToctouProof: Bool {
        let normMode = toctouMode.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard toctouVerified, let wsFlag = workspaceToctouVerified, let clFlag = closureToctouVerified else {
            return false
        }
        switch normMode {
        case "workspace_files":
            return wsFlag
        case "closure":
            return !wsFlag && clFlag
        default:
            return false
        }
    }

    /// Verifies that the desktop hub transactionally committed the decision (`P0 #3`):
    /// - Requires non-nil, non-empty `expectedDesktopPubkeyHex` and `deviceId` (never skips `verifyDesktopSignature`).
    /// - Enforces `toctouMode` (`"workspace_files"` | `"closure"` | `"none"`), rejecting `"none"` on `"once"`,
    ///   and rejecting dishonest `"closure"` + `workspaceToctouVerified == true`.
    /// - Enforces `cloudBytesSent == 0` and `serverCommitTimestampMs < expectedApproval.expiresAtUnixMs`.
    public func verifyForCommit(
        expectedApproval: MobilePendingApproval,
        requestedDecision: String,
        nowUnixMs: UInt64 = UInt64(Date().timeIntervalSince1970 * 1000),
        maxClockSkewMs: UInt64 = MeshDecideAckEnvelope.maxDecisionClockSkewMs,
        expectedDesktopPubkeyHex: String?,
        deviceId: String?
    ) throws {
        let rawRequestDecision = requestedDecision.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let canonical: String
        switch rawRequestDecision {
        case "once", "approve", "allow", "approve_once":
            canonical = "once"
        case "deny", "reject":
            canonical = "deny"
        default:
            throw MeshProtocolError.decideAckInvalid("Unsupported remote decision '\(requestedDecision)'.")
        }
        let isApproveDecision = (canonical == "once")
        guard status == "decided" else {
            throw MeshProtocolError.decideAckInvalid("Expected status 'decided', got '\(status)'.")
        }
        guard approvalId == expectedApproval.approvalId else {
            throw MeshProtocolError.decideAckInvalid("Ack approval_id '\(approvalId)' != '\(expectedApproval.approvalId)'.")
        }
        let trimmedPerm = permissionAnswer.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let trimmedDec = decision.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let normalizedAckDec = (trimmedDec == "approve" || trimmedDec == "allow") ? "once" : trimmedDec
        let normalizedAckPerm = (trimmedPerm == "approve" || trimmedPerm == "allow") ? "once" : trimmedPerm
        guard !trimmedPerm.isEmpty, normalizedAckDec == canonical, normalizedAckPerm == canonical else {
            throw MeshProtocolError.decideAckInvalid("Ack decision '\(decision)/\(permissionAnswer)' != '\(canonical)'.")
        }
        guard let rawExpectedPk = expectedDesktopPubkeyHex?.trimmingCharacters(in: .whitespacesAndNewlines),
              !rawExpectedPk.isEmpty
        else {
            throw MeshProtocolError.desktopSignatureInvalid("Missing required QR-pinned expectedDesktopPubkeyHex for decide ack verification.")
        }
        guard let rawDeviceId = deviceId?.trimmingCharacters(in: .whitespacesAndNewlines),
              !rawDeviceId.isEmpty
        else {
            throw MeshProtocolError.decideAckInvalid("Missing required non-empty deviceId for decide ack verification.")
        }
        let trimmedByDevice = decidedByDeviceId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedByDevice.isEmpty else {
            throw MeshProtocolError.decideAckInvalid("Ack missing required decided_by_device_id.")
        }
        guard trimmedByDevice == rawDeviceId else {
            throw MeshProtocolError.decideAckInvalid(
                "Ack decided_by_device_id '\(trimmedByDevice)' != '\(rawDeviceId)'."
            )
        }
        guard payloadSha256.caseInsensitiveCompare(expectedApproval.payloadSha256) == .orderedSame else {
            throw MeshProtocolError.decideAckInvalid("Ack payload_sha256 diverged from staged approval digest.")
        }
        if cloudBytesSent != 0 {
            throw MeshProtocolError.unexpectedCloudBytes(cloudBytesSent)
        }
        let normMode = toctouMode.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard Self.allowedToctouModes.contains(normMode) else {
            throw MeshProtocolError.decideAckInvalid("Unsupported toctou_mode '\(toctouMode)'.")
        }
        guard let wsFlag = workspaceToctouVerified, let clFlag = closureToctouVerified else {
            throw MeshProtocolError.decideAckInvalid("Ack missing explicit workspace_toctou_verified / closure_toctou_verified flags.")
        }
        if normMode == "closure" && wsFlag {
            throw MeshProtocolError.decideAckInvalid(
                "Dishonest /decide response: toctou_mode 'closure' must not claim workspace_toctou_verified == true."
            )
        }
        if isApproveDecision {
            guard normMode != "none" else {
                throw MeshProtocolError.toctouUnverified
            }
            guard toctouVerified else {
                throw MeshProtocolError.toctouUnverified
            }
            if normMode == "workspace_files" && !wsFlag {
                throw MeshProtocolError.toctouUnverified
            }
            if normMode == "closure" && !clFlag {
                throw MeshProtocolError.toctouUnverified
            }
        } else {
            switch normMode {
            case "none":
                if toctouVerified || wsFlag || clFlag {
                    throw MeshProtocolError.decideAckInvalid(
                        "Dishonest /decide 'deny' response: toctou_mode 'none' cannot claim verified TOCTOU flags."
                    )
                }
            case "closure":
                if toctouVerified != clFlag {
                    throw MeshProtocolError.decideAckInvalid(
                        "Inconsistent /decide 'deny' response: toctou_mode 'closure' has toctou_verified != closure_toctou_verified."
                    )
                }
            case "workspace_files":
                if toctouVerified && !wsFlag {
                    throw MeshProtocolError.decideAckInvalid(
                        "Inconsistent /decide 'deny' response: toctou_mode 'workspace_files' with toctou_verified == true requires workspace_toctou_verified == true."
                    )
                }
                if !toctouVerified && (wsFlag || clFlag) {
                    throw MeshProtocolError.decideAckInvalid(
                        "Dishonest /decide 'deny' response: toctou_verified == false cannot claim workspace/closure TOCTOU verified."
                    )
                }
            default:
                throw MeshProtocolError.decideAckInvalid("Unsupported toctou_mode '\(normMode)'.")
            }
        }

        try verifyDesktopSignature(
            expectedDesktopPubkeyHex: rawExpectedPk,
            deviceId: rawDeviceId
        )

        let (maxAllowedFutureTs, futureOverflow) = nowUnixMs.addingReportingOverflow(maxClockSkewMs)
        let futureBound = futureOverflow ? UInt64.max : maxAllowedFutureTs
        let (decidedPlusSkew, createdOverflow) = decidedAtUnixMs.addingReportingOverflow(maxClockSkewMs)
        let createdCheckTs = createdOverflow ? UInt64.max : decidedPlusSkew
        guard serverCommitTimestampMs > 0,
              serverCommitTimestampMs <= futureBound,
              (expectedApproval.createdAtUnixMs == 0 || createdCheckTs >= expectedApproval.createdAtUnixMs)
        else {
            throw MeshProtocolError.decisionTimestampOutOfWindow(
                decidedAtMs: serverCommitTimestampMs,
                nowMs: nowUnixMs,
                expiresAtMs: expectedApproval.expiresAtUnixMs
            )
        }
        guard expectedApproval.expiresAtUnixMs > 0,
              (expectedApproval.createdAtUnixMs == 0 || expectedApproval.expiresAtUnixMs > expectedApproval.createdAtUnixMs),
              serverCommitTimestampMs < expectedApproval.expiresAtUnixMs
        else {
            throw MeshProtocolError.approvalExpired(
                expiresAtMs: expectedApproval.expiresAtUnixMs,
                nowMs: serverCommitTimestampMs
            )
        }
        guard biometricKeySignatureValid, hardwareAttestationVerified, biometricVerified else {
            throw MeshProtocolError.hardwareAttestationUnverified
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
    public static let estimatedHeadersMeasuredBodyBasis = "estimated_headers_measured_body"
    public static let blockedPreConnectBasis = "blocked_pre_connect"

    public let purpose: String
    public let url: String
    public let resolvedIp: String?
    public let method: String
    public let statusCode: Int?
    public let txBytes: UInt64
    public let estimatedHeaderTxBytes: UInt64
    public let measuredBodyTxBytes: UInt64
    public let rxBytes: UInt64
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
    public let unlockVerifiedDownloadWindow: Bool?
    public let tlsPeerCertificateSummary: String?
    public let decideResponseJson: String?
    public let expectedApprovalId: String?
    public let expectedDecision: String?
    public let expectedPayloadSha256: String?
    public let expectedApprovalExpiresAtMs: UInt64?
    public let clientNowUnixMs: UInt64?
    public let pollResponseJson: String?
    public let expectedPollRequestTimestampMs: UInt64?

    enum CodingKeys: String, CodingKey {
        case purpose
        case url
        case resolvedIp = "resolved_ip"
        case method
        case statusCode = "status_code"
        case txBytes = "tx_bytes"
        case estimatedHeaderTxBytes = "estimated_header_tx_bytes"
        case measuredBodyTxBytes = "measured_body_tx_bytes"
        case rxBytes = "rx_bytes"
        case txAccountingBasis = "tx_accounting_basis"
        case blocked
        case blockReason = "block_reason"
        case hardLocked = "hard_locked"
        case deviceId = "device_id"
        case devicePublicKeyHex = "device_public_key_hex"
        case timestampMs = "timestamp_ms"
        case desktopPublicKeyHex = "desktop_public_key_hex"
        case desktopFingerprintHex = "desktop_fingerprint_hex"
        case desktopSignatureHex = "desktop_signature_hex"
        case unlockVerifiedDownloadWindow = "unlock_verified_download_window"
        case tlsPeerCertificateSummary = "tls_peer_certificate_summary"
        case decideResponseJson = "decide_response_json"
        case expectedApprovalId = "expected_approval_id"
        case expectedDecision = "expected_decision"
        case expectedPayloadSha256 = "expected_payload_sha256"
        case expectedApprovalExpiresAtMs = "expected_approval_expires_at_ms"
        case clientNowUnixMs = "client_now_unix_ms"
        case pollResponseJson = "poll_response_json"
        case expectedPollRequestTimestampMs = "expected_poll_request_timestamp_ms"
    }

    public init(
        purpose: String,
        url: String,
        resolvedIp: String? = nil,
        method: String = "GET",
        statusCode: Int? = nil,
        txBytes: UInt64 = 0,
        estimatedHeaderTxBytes: UInt64? = nil,
        measuredBodyTxBytes: UInt64? = nil,
        rxBytes: UInt64 = 0,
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
        unlockVerifiedDownloadWindow: Bool? = nil,
        tlsPeerCertificateSummary: String? = nil,
        decideResponseJson: String? = nil,
        expectedApprovalId: String? = nil,
        expectedDecision: String? = nil,
        expectedPayloadSha256: String? = nil,
        expectedApprovalExpiresAtMs: UInt64? = nil,
        clientNowUnixMs: UInt64? = nil,
        pollResponseJson: String? = nil,
        expectedPollRequestTimestampMs: UInt64? = nil
    ) {
        self.purpose = purpose
        self.url = url
        self.resolvedIp = resolvedIp
        self.method = method
        self.statusCode = statusCode
        let resolvedHeaderTx: UInt64
        let resolvedBodyTx: UInt64
        if let h = estimatedHeaderTxBytes, let b = measuredBodyTxBytes {
            resolvedHeaderTx = blocked && txBytes == 0 && h == 0 && b == 0 ? 0 : h
            resolvedBodyTx = blocked && txBytes == 0 && h == 0 && b == 0 ? 0 : b
        } else if let h = estimatedHeaderTxBytes {
            resolvedHeaderTx = h
            resolvedBodyTx = txBytes >= h ? (txBytes - h) : 0
        } else if let b = measuredBodyTxBytes {
            resolvedBodyTx = b
            resolvedHeaderTx = txBytes >= b ? (txBytes - b) : 0
        } else {
            resolvedHeaderTx = txBytes
            resolvedBodyTx = 0
        }
        self.estimatedHeaderTxBytes = resolvedHeaderTx
        self.measuredBodyTxBytes = resolvedBodyTx
        let (sumTx, sumOverflow) = resolvedHeaderTx.addingReportingOverflow(resolvedBodyTx)
        let computedSum = sumOverflow ? UInt64.max : sumTx
        self.txBytes = (txBytes == 0 && computedSum > 0) ? computedSum : txBytes
        self.rxBytes = rxBytes
        self.txAccountingBasis = txAccountingBasis
            ?? ((blocked && self.txBytes == 0) ? Self.blockedPreConnectBasis : Self.estimatedHeadersMeasuredBodyBasis)
        self.blocked = blocked
        self.blockReason = blockReason
        self.hardLocked = hardLocked
        self.deviceId = deviceId
        self.devicePublicKeyHex = devicePublicKeyHex
        self.timestampMs = timestampMs
        self.desktopPublicKeyHex = desktopPublicKeyHex
        self.desktopFingerprintHex = desktopFingerprintHex
        self.desktopSignatureHex = desktopSignatureHex
        self.unlockVerifiedDownloadWindow = unlockVerifiedDownloadWindow
        self.tlsPeerCertificateSummary = tlsPeerCertificateSummary
        self.decideResponseJson = decideResponseJson
        self.expectedApprovalId = expectedApprovalId
        self.expectedDecision = expectedDecision
        self.expectedPayloadSha256 = expectedPayloadSha256
        self.expectedApprovalExpiresAtMs = expectedApprovalExpiresAtMs
        self.clientNowUnixMs = clientNowUnixMs
        self.pollResponseJson = pollResponseJson
        self.expectedPollRequestTimestampMs = expectedPollRequestTimestampMs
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

/// Protocol hook for Apple `DCAppAttestService` hardware platform attestation (`P0 #1` & `P0 #2`),
/// failing closed honestly when `isSupported == false` while enabling deterministic unit-test injection.
public protocol AppAttestProviding: Sendable {
    var isSupported: Bool { get }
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
    func generateAssertion(
        keyId: String,
        clientDataHash: Data
    ) async throws -> Data {
        _ = keyId
        _ = clientDataHash
        throw MeshProtocolError.appAttestUnsupported(
            "DCAppAttestService.generateAssertion not supported by this provider."
        )
    }
}

public typealias AppleAppAttestProviding = AppAttestProviding
public typealias AppleAppAttestServiceAdapter = AppleDCAppAttestProvider

/// Production `DCAppAttestService.shared` platform attestation provider (`P0 #1` & `P0 #2`).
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
        #if canImport(DeviceCheck) && !targetEnvironment(simulator)
        if #available(iOS 14.0, macOS 11.0, *) {
            let service = DCAppAttestService.shared
            let keyId: String = try await withCheckedThrowingContinuation { cont in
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

            let attestationObject: Data = try await withCheckedThrowingContinuation { cont in
                service.attestKey(keyId, clientDataHash: clientDataHash) { objectData, error in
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
                keyId: keyId,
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

    public func generateAssertion(
        keyId: String,
        clientDataHash: Data
    ) async throws -> Data {
        guard isSupported else {
            throw MeshProtocolError.appAttestUnsupported(
                "DCAppAttestService.shared.isSupported is false on this runtime; generateAssertion refused."
            )
        }
        let cleanKeyId = keyId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleanKeyId.isEmpty else {
            throw MeshProtocolError.appAttestFailed("DCAppAttestService.generateAssertion requires non-empty keyId.")
        }
        guard clientDataHash.count == 32 else {
            throw MeshProtocolError.appAttestFailed("DCAppAttestService.generateAssertion requires 32-byte SHA-256 clientDataHash.")
        }
        #if canImport(DeviceCheck) && !targetEnvironment(simulator)
        if #available(iOS 14.0, macOS 11.0, *) {
            let service = DCAppAttestService.shared
            return try await withCheckedThrowingContinuation { cont in
                service.generateAssertion(cleanKeyId, clientDataHash: clientDataHash) { assertionData, error in
                    if let error {
                        cont.resume(
                            throwing: MeshProtocolError.appAttestFailed(
                                "DCAppAttestService.generateAssertion failed: \(error.localizedDescription)"
                            )
                        )
                    } else if let assertionData, !assertionData.isEmpty {
                        cont.resume(returning: assertionData)
                    } else {
                        cont.resume(
                            throwing: MeshProtocolError.appAttestFailed(
                                "DCAppAttestService.generateAssertion returned empty assertion object."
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
}

public struct BiometricHardwareEnrollment: Codable, Equatable, Sendable {
    public let keyTag: String
    public let provenance: KeyOriginProvenance
    public let algorithm: String
    public let p256PublicKeyX963Hex: String
    public let p256PublicKeyDerHex: String
    public let attestationFormat: String
    public let biometricEnrollmentSignatureHex: String
    public let attestationChallengeTranscript: String
    public let biometricModality: String
    public let appAttestAppId: String?
    public let appAttestObjectB64: String?
    public let appAttestKeyId: String?
    public let appAttestClientDataJson: String?
    public let challengeNonceHex: String?

    public var attestationProofDerHex: String {
        biometricEnrollmentSignatureHex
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
        attestationChallengeTranscript: String,
        biometricModality: String = "face_id",
        appAttestAppId: String? = nil,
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
        self.attestationChallengeTranscript = attestationChallengeTranscript
        self.biometricModality = biometricModality
        if let explicitAppId = appAttestAppId?.trimmingCharacters(in: .whitespacesAndNewlines), !explicitAppId.isEmpty {
            self.appAttestAppId = explicitAppId
        } else if let clientJson = appAttestClientDataJson,
                  let data = clientJson.data(using: .utf8),
                  let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                  let jsonAppId = (obj["app_id"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !jsonAppId.isEmpty
        {
            self.appAttestAppId = jsonAppId
        } else if attestationFormat == MeshProtocolSchemas.appleAppAttestFormat {
            self.appAttestAppId = try? MeshProtocolSchemas.resolveAppleAppAttestAppId()
        } else {
            self.appAttestAppId = nil
        }
        self.appAttestObjectB64 = appAttestObjectB64
        self.appAttestKeyId = appAttestKeyId
        self.appAttestClientDataJson = appAttestClientDataJson
        self.challengeNonceHex = challengeNonceHex
    }

    /// Validates that enrollment carries genuine `apple_app_attest_cbor_v1` platform attestation artifacts
    /// bound to `(app_id, device_id, platform, biometric_pubkey_hex, challenge_nonce_hex, biometric_enrollment_signature_hex)`
    /// alongside a valid Secure Enclave P-256 signature over the canonical enrollment transcript
    /// `"selfware-mesh-biometric-attestation:v1:\(deviceId):ios:\(p256PublicKeyX963Hex.lowercased()):\(challengeNonceHex.lowercased())"`
    /// (refusing legacy self-signed formats or unbound App Attest clientData fail-closed).
    public func verifyPlatformAppAttestBinding(
        expectedDeviceId: String,
        expectedPlatform: String = "ios",
        expectedAppId: String? = nil
    ) throws {
        guard provenance.isAllowedForRemoteApprovalRelease else {
            throw MeshProtocolError.untrustedBiometricKeyProvenance(provenance)
        }
        guard attestationFormat == MeshProtocolSchemas.appleAppAttestFormat else {
            throw MeshProtocolError.appAttestFailed(
                "Expected attestation_format '\(MeshProtocolSchemas.appleAppAttestFormat)', got '\(attestationFormat)' (self-signed enrollment proofs are forbidden)."
            )
        }
        guard let resolvedAppId = appAttestAppId?.trimmingCharacters(in: .whitespacesAndNewlines),
              MeshProtocolSchemas.isValidAppleAppAttestAppId(resolvedAppId)
        else {
            throw MeshProtocolError.appAttestFailed(
                "Invalid or missing app_attest_app_id (expected Apple '<TeamID>.<BundleID>' format)."
            )
        }
        if let expectedAppId = expectedAppId?.trimmingCharacters(in: .whitespacesAndNewlines),
           !expectedAppId.isEmpty,
           resolvedAppId != expectedAppId
        {
            throw MeshProtocolError.appAttestFailed(
                "app_attest_app_id '\(resolvedAppId)' mismatches expected '\(expectedAppId)'."
            )
        }
        guard let keyId = appAttestKeyId?.trimmingCharacters(in: .whitespacesAndNewlines),
              !keyId.isEmpty
        else {
            throw MeshProtocolError.appAttestFailed("Missing app_attest_key_id.")
        }
        guard let objB64 = appAttestObjectB64?.trimmingCharacters(in: .whitespacesAndNewlines),
              !objB64.isEmpty,
              let decodedObj = Data(base64Encoded: objB64),
              !decodedObj.isEmpty
        else {
            throw MeshProtocolError.appAttestFailed("Missing or invalid Base64 app_attest_object_b64.")
        }
        if decodedObj.range(of: MeshProtocolSchemas.appleAppAttestDevelopmentAaguid) != nil {
            throw MeshProtocolError.appAttestFailed(
                "Development App Attest AAGUID 'appattestdevelop' is rejected in production."
            )
        }
        guard let clientJson = appAttestClientDataJson,
              let clientData = clientJson.data(using: .utf8),
              let parsed = try? JSONSerialization.jsonObject(with: clientData) as? [String: Any]
        else {
            throw MeshProtocolError.appAttestFailed("Missing or malformed app_attest_client_data_json.")
        }

        let boundAppId = (parsed["app_id"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let boundDevice = (parsed["device_id"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let boundPlatform = (parsed["platform"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        let boundPubkey = (parsed["biometric_pubkey_hex"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        let boundNonce = (parsed["challenge_nonce_hex"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        let boundEnrollSig = (parsed["biometric_enrollment_signature_hex"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""

        guard MeshProtocolSchemas.isValidAppleAppAttestAppId(boundAppId), boundAppId == resolvedAppId else {
            throw MeshProtocolError.appAttestFailed(
                "app_attest_client_data_json missing valid '<TeamID>.<BundleID>' app_id matching app_attest_app_id."
            )
        }
        guard boundDevice == expectedDeviceId.trimmingCharacters(in: .whitespacesAndNewlines) else {
            throw MeshProtocolError.appAttestFailed("app_attest_client_data_json device_id mismatch.")
        }
        guard boundPlatform == expectedPlatform.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() else {
            throw MeshProtocolError.appAttestFailed("app_attest_client_data_json platform mismatch.")
        }
        guard boundPubkey == p256PublicKeyX963Hex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() else {
            throw MeshProtocolError.appAttestFailed("app_attest_client_data_json biometric_pubkey_hex mismatch.")
        }
        guard boundNonce.count >= 16, MeshHexCodec.isValidLowerOrUpperHex(boundNonce) else {
            throw MeshProtocolError.appAttestFailed("app_attest_client_data_json challenge_nonce_hex must be >= 8-byte valid hex.")
        }
        if let explicitNonce = challengeNonceHex?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
           !explicitNonce.isEmpty
        {
            guard explicitNonce == boundNonce else {
                throw MeshProtocolError.appAttestFailed("challenge_nonce_hex disagrees with app_attest_client_data_json.")
            }
        }

        let canonicalSigHex = biometricEnrollmentSignatureHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !boundEnrollSig.isEmpty, boundEnrollSig == canonicalSigHex else {
            throw MeshProtocolError.appAttestFailed(
                "app_attest_client_data_json missing or mismatching biometric_enrollment_signature_hex binding App Attest to Secure Enclave key."
            )
        }

        let expectedCanonicalTranscript = MeshProtocolSchemas.buildBiometricEnrollmentChallengeTranscript(
            deviceId: boundDevice,
            platform: boundPlatform,
            biometricPubkeyHex: boundPubkey,
            challengeNonceHex: boundNonce
        )
        guard attestationChallengeTranscript == expectedCanonicalTranscript else {
            throw MeshProtocolError.appAttestFailed(
                "attestationChallengeTranscript mismatches canonical selfware-mesh-biometric-attestation:v1 transcript."
            )
        }

        guard let pubData = MeshHexCodec.decodeHex(p256PublicKeyX963Hex),
              let sigBytes = MeshHexCodec.decodeHex(canonicalSigHex),
              let ckPub = try? P256.Signing.PublicKey(x963Representation: pubData),
              let ckSig = (try? P256.Signing.ECDSASignature(derRepresentation: sigBytes))
                  ?? (sigBytes.count == 64 ? (try? P256.Signing.ECDSASignature(rawRepresentation: sigBytes)) : nil),
              ckPub.isValidSignature(ckSig, for: Data(expectedCanonicalTranscript.utf8))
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
    public let appAttestAssertionB64: String?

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
        appAttestAssertionB64: String? = nil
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
        self.appAttestAssertionB64 = appAttestAssertionB64
    }
}

/// Injectable hardware-backed biometric enrollment & assertion provider.
public protocol BiometricAssertionSigning: Sendable {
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

    public let keyTag: String
    public let lockDirectory: URL?
    public let appAttestProvider: any AppAttestProviding
    private let configuredAppAttestAppId: String?
    private let enclaveKeyProvider: (any BiometricEnclaveKeyProviding)?
    private let keyIdLock = NSLock()
    private var enrolledAppAttestKeyIdsByDevice: [String: String] = [:]
    private static let appAttestKeychainService = "design.selfware.substrate.mesh.app-attest-key-id.v1"

    public var appAttestAppId: String? {
        try? MeshProtocolSchemas.resolveAppleAppAttestAppId(explicitAppId: configuredAppAttestAppId)
    }

    public func resolvedAppAttestAppId() throws -> String {
        try MeshProtocolSchemas.resolveAppleAppAttestAppId(explicitAppId: configuredAppAttestAppId)
    }

    public init(
        keyTag: String = defaultKeyTag,
        lockDirectory: URL? = nil,
        appAttestProvider: (any AppAttestProviding)? = nil,
        enclaveKeyProvider: (any BiometricEnclaveKeyProviding)? = nil,
        appAttestAppId: String? = nil
    ) {
        self.keyTag = keyTag
        self.lockDirectory = lockDirectory
        self.appAttestProvider = appAttestProvider ?? AppleDCAppAttestProvider()
        self.enclaveKeyProvider = enclaveKeyProvider
        self.configuredAppAttestAppId = appAttestAppId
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
            ) else {
                let msg = acErr?.takeRetainedValue().localizedDescription
                    ?? "SecAccessControlCreateWithFlags(.biometryCurrentSet) failed"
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

    private func appAttestStorageAccount(forDeviceId deviceId: String) throws -> String {
        let resolvedAppId = try resolvedAppAttestAppId()
        let normDevice = deviceId.trimmingCharacters(in: .whitespacesAndNewlines)
        return "\(keyTag)|\(resolvedAppId)|\(normDevice)"
    }

    #if os(macOS) || targetEnvironment(simulator)
    private func appAttestFallbackFileURL(forAccount account: String) -> URL? {
        guard let lockDirectory else { return nil }
        let digestHex = SHA256.hash(data: Data(account.utf8)).map { String(format: "%02x", $0) }.joined()
        return lockDirectory.appendingPathComponent(".selfware-app-attest-keyid-\(digestHex.prefix(24)).dat")
    }
    #endif

    private func persistEnrolledAppAttestKeyId(_ keyId: String, forDeviceId deviceId: String) throws {
        let trimmedKeyId = keyId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedKeyId.isEmpty else {
            throw MeshProtocolError.appAttestFailed("Cannot persist empty App Attest keyId.")
        }
        let account = try appAttestStorageAccount(forDeviceId: deviceId)
        let encoded = Data(trimmedKeyId.utf8)

        try KeyProvisioningCoordinator.withExclusiveLock(in: lockDirectory) {
            let matchQuery: [String: Any] = [
                kSecClass as String: kSecClassGenericPassword,
                kSecAttrService as String: Self.appAttestKeychainService,
                kSecAttrAccount as String: account,
                kSecAttrSynchronizable as String: false,
            ]
            let updateAttrs: [String: Any] = [
                kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
                kSecAttrSynchronizable as String: false,
                kSecValueData as String: encoded,
            ]
            var status = SecItemUpdate(matchQuery as CFDictionary, updateAttrs as CFDictionary)
            if status == errSecItemNotFound {
                let addQuery: [String: Any] = [
                    kSecClass as String: kSecClassGenericPassword,
                    kSecAttrService as String: Self.appAttestKeychainService,
                    kSecAttrAccount as String: account,
                    kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
                    kSecAttrSynchronizable as String: false,
                    kSecValueData as String: encoded,
                ]
                status = SecItemAdd(addQuery as CFDictionary, nil)
            }
            if status != errSecSuccess {
                #if os(macOS) || targetEnvironment(simulator)
                var fallbackEligible: Set<OSStatus> = [
                    errSecMissingEntitlement,
                    errSecInteractionNotAllowed,
                    errSecAuthFailed,
                    errSecUserCanceled,
                    errSecNotAvailable,
                    OSStatus(-25244),
                ]
                #if os(macOS)
                fallbackEligible.insert(errSecNoSuchKeychain)
                #endif
                guard fallbackEligible.contains(status),
                      let fallbackURL = appAttestFallbackFileURL(forAccount: account)
                else {
                    throw SelfwareCoreError.keychainFailure(status)
                }
                let fm = FileManager.default
                _ = try SelfwareKeychainVaultKey.ensureBackupExcludedDirectory(at: fallbackURL.deletingLastPathComponent())
                try encoded.write(to: fallbackURL, options: [.atomic])
                try fm.setAttributes([.posixPermissions: 0o600], ofItemAtPath: fallbackURL.path)
                _ = try SelfwareKeychainVaultKey.applyAndMeasureBackupExclusion(at: fallbackURL)
                #else
                throw SelfwareCoreError.keychainFailure(status)
                #endif
            } else {
                #if os(macOS) || targetEnvironment(simulator)
                if let fallbackURL = appAttestFallbackFileURL(forAccount: account),
                   FileManager.default.fileExists(atPath: fallbackURL.path)
                {
                    try FileManager.default.removeItem(at: fallbackURL)
                }
                #endif
            }
        }

        keyIdLock.lock()
        enrolledAppAttestKeyIdsByDevice[account] = trimmedKeyId
        keyIdLock.unlock()
    }

    public func persistedAppAttestKeyId(forDeviceId deviceId: String) -> String? {
        try? loadPersistedAppAttestKeyId(forDeviceId: deviceId)
    }

    public func deletePersistedAppAttestKeyId(forDeviceId deviceId: String) throws {
        let account = try appAttestStorageAccount(forDeviceId: deviceId)
        keyIdLock.lock()
        enrolledAppAttestKeyIdsByDevice.removeValue(forKey: account)
        keyIdLock.unlock()

        try KeyProvisioningCoordinator.withExclusiveLock(in: lockDirectory) {
            let deleteQuery: [String: Any] = [
                kSecClass as String: kSecClassGenericPassword,
                kSecAttrService as String: Self.appAttestKeychainService,
                kSecAttrAccount as String: account,
                kSecAttrSynchronizable as String: kSecAttrSynchronizableAny,
            ]
            let status = SecItemDelete(deleteQuery as CFDictionary)
            #if os(macOS) || targetEnvironment(simulator)
            if let fallbackURL = appAttestFallbackFileURL(forAccount: account),
               FileManager.default.fileExists(atPath: fallbackURL.path)
            {
                try FileManager.default.removeItem(at: fallbackURL)
            }
            #else
            if status != errSecSuccess && status != errSecItemNotFound {
                throw SelfwareCoreError.keychainFailure(status)
            }
            #endif
        }
    }

    private func loadPersistedAppAttestKeyId(forDeviceId deviceId: String) throws -> String? {
        let account = try appAttestStorageAccount(forDeviceId: deviceId)
        keyIdLock.lock()
        if let cached = enrolledAppAttestKeyIdsByDevice[account], !cached.isEmpty {
            keyIdLock.unlock()
            return cached
        }
        keyIdLock.unlock()

        let loaded: String? = try KeyProvisioningCoordinator.withExclusiveLock(in: lockDirectory) {
            let lookupQuery: [String: Any] = [
                kSecClass as String: kSecClassGenericPassword,
                kSecAttrService as String: Self.appAttestKeychainService,
                kSecAttrAccount as String: account,
                kSecAttrSynchronizable as String: false,
                kSecReturnData as String: true,
                kSecMatchLimit as String: kSecMatchLimitOne,
            ]
            var item: CFTypeRef?
            let status = SecItemCopyMatching(lookupQuery as CFDictionary, &item)
            if status == errSecSuccess,
               let data = item as? Data,
               let text = String(data: data, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines),
               !text.isEmpty
            {
                return text
            }
            if status != errSecItemNotFound && status != errSecSuccess {
                #if os(macOS) || targetEnvironment(simulator)
                // Fall through to check lockDirectory fallback file on unsigned macOS / Simulator test hosts
                #else
                throw SelfwareCoreError.keychainFailure(status)
                #endif
            }
            #if os(macOS) || targetEnvironment(simulator)
            if let fallbackURL = appAttestFallbackFileURL(forAccount: account),
               FileManager.default.fileExists(atPath: fallbackURL.path)
            {
                var st = Darwin.stat()
                guard Darwin.lstat(fallbackURL.path, &st) == 0,
                      (st.st_mode & S_IFMT) == S_IFREG
                else {
                    throw SelfwareCoreError.keyProvisioningLockFailed(
                        "Refusing symlinked or non-regular App Attest keyId fallback file."
                    )
                }
                let raw = try Data(contentsOf: fallbackURL)
                if let text = String(data: raw, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines),
                   !text.isEmpty
                {
                    return text
                }
            }
            #endif
            return nil
        }

        if let loaded, !loaded.isEmpty {
            keyIdLock.lock()
            enrolledAppAttestKeyIdsByDevice[account] = loaded
            keyIdLock.unlock()
        }
        return loaded
    }

    private func generateMandatoryAppAttestAssertionBase64(
        deviceId: String,
        transcript: String
    ) async throws -> String {
        guard appAttestProvider.isSupported else {
            throw MeshProtocolError.appAttestUnsupported(
                "DCAppAttestService is unsupported; remote approval assertion signing refused fail-closed."
            )
        }
        guard let currentKeyId = try loadPersistedAppAttestKeyId(forDeviceId: deviceId),
              !currentKeyId.isEmpty
        else {
            throw MeshProtocolError.appAttestFailed(
                "Missing durably enrolled App Attest keyId for device '\(deviceId)'; re-enroll hardware attestation before signing decisions."
            )
        }
        let assertionHash = Data(SHA256.hash(data: Data(transcript.utf8)))
        let cborAssertion: Data
        do {
            cborAssertion = try await appAttestProvider.generateAssertion(
                keyId: currentKeyId,
                clientDataHash: assertionHash
            )
        } catch let meshErr as MeshProtocolError {
            throw meshErr
        } catch {
            throw MeshProtocolError.appAttestFailed(
                "DCAppAttestService.generateAssertion failed: \(error.localizedDescription)"
            )
        }
        guard !cborAssertion.isEmpty else {
            throw MeshProtocolError.appAttestFailed(
                "DCAppAttestService.generateAssertion returned empty CBOR assertion."
            )
        }
        return cborAssertion.base64EncodedString()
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
        let sigDer: Data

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
            provenance = signed.provenance
            modality = signed.modality
            x963Hex = signed.p256PublicKeyX963Hex
            derHex = signed.p256PublicKeyDerHex
            sigDer = signed.signatureDer
        } else {
            #if targetEnvironment(simulator)
            throw SelfwareCoreError.biometricSignatureFailed(
                "iOS Simulator lacks physical Secure Enclave P-256 hardware; production LAN approval pairing refused."
            )
            #else
            let (context, detectedModality) = try await evaluateBiometricContext(
                reason: "Enroll Secure Enclave hardware key for Selfware Desktop LAN pairing"
            )
            let (privateKey, detectedProvenance) = try loadOrCreateSecureEnclaveKey(context: context)
            guard detectedProvenance.isAllowedForRemoteApprovalRelease else {
                throw MeshProtocolError.untrustedBiometricKeyProvenance(detectedProvenance)
            }
            let exported = try Self.exportPublicKeyHexes(from: privateKey)
            let challenge = MeshProtocolSchemas.buildBiometricEnrollmentChallengeTranscript(
                deviceId: deviceId,
                platform: "ios",
                biometricPubkeyHex: exported.x963Hex,
                challengeNonceHex: resolvedNonceHex,
                timestampMs: timestampMs
            )
            var sigErr: Unmanaged<CFError>?
            guard let createdSigDer = SecKeyCreateSignature(
                privateKey,
                .ecdsaSignatureMessageX962SHA256,
                Data(challenge.utf8) as CFData,
                &sigErr
            ) as Data? else {
                let msg = sigErr?.takeRetainedValue().localizedDescription ?? "Secure Enclave enrollment proof signature failed."
                throw MeshProtocolError.missingBiometricSignature(msg)
            }
            provenance = detectedProvenance
            modality = detectedModality
            x963Hex = exported.x963Hex
            derHex = exported.derHex
            sigDer = createdSigDer
            #endif
        }

        guard provenance.isAllowedForRemoteApprovalRelease else {
            throw MeshProtocolError.untrustedBiometricKeyProvenance(provenance)
        }

        let challengeTranscript = MeshProtocolSchemas.buildBiometricEnrollmentChallengeTranscript(
            deviceId: deviceId,
            platform: "ios",
            biometricPubkeyHex: x963Hex,
            challengeNonceHex: resolvedNonceHex,
            timestampMs: timestampMs
        )
        guard let pubData = MeshHexCodec.decodeHex(x963Hex),
              let ckPub = try? P256.Signing.PublicKey(x963Representation: pubData),
              let parsedSig = try? P256.Signing.ECDSASignature(derRepresentation: sigDer),
              ckPub.isValidSignature(parsedSig, for: Data(challengeTranscript.utf8))
        else {
            throw MeshProtocolError.missingBiometricSignature("Secure Enclave P-256 enrollment self-verification failed.")
        }

        let enrollmentSigHex = MeshHexCodec.encodeHex(sigDer)
        let resolvedAppId = try resolvedAppAttestAppId()
        let canonicalClientDataJson = try MeshProtocolSchemas.buildAppAttestClientDataJson(
            deviceId: deviceId,
            platform: "ios",
            biometricPubkeyHex: x963Hex,
            challengeNonceHex: resolvedNonceHex,
            appId: resolvedAppId,
            biometricEnrollmentSignatureHex: enrollmentSigHex
        )
        let clientDataHash = Data(SHA256.hash(data: Data(canonicalClientDataJson.utf8)))
        let appAttestArtifact = try await appAttestProvider.generateAndAttestKey(
            clientDataHash: clientDataHash,
            clientDataJson: canonicalClientDataJson
        )
        try persistEnrolledAppAttestKeyId(appAttestArtifact.keyId, forDeviceId: deviceId)

        let enrollment = BiometricHardwareEnrollment(
            keyTag: keyTag,
            provenance: provenance,
            algorithm: "p256_ecdsa_sha256",
            p256PublicKeyX963Hex: x963Hex,
            p256PublicKeyDerHex: derHex,
            attestationFormat: MeshProtocolSchemas.appleAppAttestFormat,
            biometricEnrollmentSignatureHex: enrollmentSigHex,
            attestationChallengeTranscript: challengeTranscript,
            biometricModality: modality,
            appAttestAppId: resolvedAppId,
            appAttestObjectB64: appAttestArtifact.attestationObjectBase64,
            appAttestKeyId: appAttestArtifact.keyId,
            appAttestClientDataJson: canonicalClientDataJson,
            challengeNonceHex: resolvedNonceHex
        )
        try enrollment.verifyPlatformAppAttestBinding(
            expectedDeviceId: deviceId,
            expectedPlatform: "ios",
            expectedAppId: resolvedAppId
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

        if let enclaveKeyProvider {
            let signed = try await enclaveKeyProvider.enrollAndSignBiometricChallenge(
                reason: "Authorize '\(canonicalDecision.uppercased())' for \(approval.toolName) (\(approval.approvalId.prefix(12)))"
            ) { _, _, modality in
                let tx = MeshProtocolSchemas.buildBiometricAssertionTranscript(
                    deviceId: deviceId,
                    approvalId: approval.approvalId,
                    biometricChallengeNonce: nonce,
                    payloadSha256: approval.payloadSha256,
                    decision: canonicalDecision,
                    timestampMs: timestampMs,
                    biometricModality: modality
                )
                return Data(tx.utf8)
            }
            guard signed.provenance.isAllowedForRemoteApprovalRelease else {
                throw MeshProtocolError.untrustedBiometricKeyProvenance(signed.provenance)
            }
            let transcript = MeshProtocolSchemas.buildBiometricAssertionTranscript(
                deviceId: deviceId,
                approvalId: approval.approvalId,
                biometricChallengeNonce: nonce,
                payloadSha256: approval.payloadSha256,
                decision: canonicalDecision,
                timestampMs: timestampMs,
                biometricModality: signed.modality
            )
            guard let pubData = MeshHexCodec.decodeHex(signed.p256PublicKeyX963Hex),
                  let ckPub = try? P256.Signing.PublicKey(x963Representation: pubData),
                  let ckSig = try? P256.Signing.ECDSASignature(derRepresentation: signed.signatureDer),
                  ckPub.isValidSignature(ckSig, for: Data(transcript.utf8))
            else {
                throw MeshProtocolError.missingBiometricSignature("P-256 ECDSA-SHA256 self-verification failed.")
            }
            let assertionB64 = try await generateMandatoryAppAttestAssertionBase64(
                deviceId: deviceId,
                transcript: transcript
            )
            return BiometricHardwareAssertion(
                provenance: signed.provenance,
                biometricModality: signed.modality,
                p256PublicKeyX963Hex: signed.p256PublicKeyX963Hex,
                p256PublicKeyDerHex: signed.p256PublicKeyDerHex,
                signatureDerHex: MeshHexCodec.encodeHex(signed.signatureDer),
                signatureRawHex: MeshHexCodec.encodeHex(ckSig.rawRepresentation),
                transcript: transcript,
                timestampMs: timestampMs,
                appAttestAssertionB64: assertionB64
            )
        }

        #if targetEnvironment(simulator)
        throw MeshProtocolError.missingBiometricSignature(
            "iOS Simulator lacks physical Secure Enclave hardware; remote approval signing refused."
        )
        #else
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
        let assertionB64 = try await generateMandatoryAppAttestAssertionBase64(
            deviceId: deviceId,
            transcript: transcript
        )
        return BiometricHardwareAssertion(
            provenance: provenance,
            biometricModality: modality,
            p256PublicKeyX963Hex: exported.x963Hex,
            p256PublicKeyDerHex: exported.derHex,
            signatureDerHex: MeshHexCodec.encodeHex(sigDer),
            signatureRawHex: MeshHexCodec.encodeHex(ckSig.rawRepresentation),
            transcript: transcript,
            timestampMs: timestampMs,
            appAttestAssertionB64: assertionB64
        )
        #endif
    }
}

// MARK: - Unified AirGapNetworkController Across Downloads & Mesh Requests (P0 #3, P0 #4, P1 #5)

public enum AirGapNetworkError: Error, LocalizedError, Equatable, Sendable {
    case hardLockEngaged
    case invalidUrl(String)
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
        case .invalidUrl(let raw):
            return "Malformed or disallowed URL: \(raw)"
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
    public let estimatedHeaderTxBytes: UInt64
    public let measuredBodyTxBytes: UInt64
    public let rxBytes: UInt64
    public let tlsPeerCertificateSummary: String?

    public init(
        statusCode: Int,
        headers: [String: String],
        body: Data,
        resolvedIp: String,
        txBytes: UInt64,
        estimatedHeaderTxBytes: UInt64? = nil,
        measuredBodyTxBytes: UInt64? = nil,
        rxBytes: UInt64,
        tlsPeerCertificateSummary: String? = nil
    ) {
        self.statusCode = statusCode
        self.headers = headers
        self.body = body
        self.resolvedIp = resolvedIp
        self.txBytes = txBytes
        if let h = estimatedHeaderTxBytes, let b = measuredBodyTxBytes {
            self.estimatedHeaderTxBytes = h
            self.measuredBodyTxBytes = b
        } else if let h = estimatedHeaderTxBytes {
            self.estimatedHeaderTxBytes = h
            self.measuredBodyTxBytes = txBytes >= h ? (txBytes - h) : 0
        } else if let b = measuredBodyTxBytes {
            self.measuredBodyTxBytes = b
            self.estimatedHeaderTxBytes = txBytes >= b ? (txBytes - b) : 0
        } else {
            self.estimatedHeaderTxBytes = txBytes
            self.measuredBodyTxBytes = 0
        }
        self.rxBytes = rxBytes
        self.tlsPeerCertificateSummary = tlsPeerCertificateSummary
    }
}

// MARK: - Sovereign IP-Pinned HTTPS URLProtocol (`NWConnection` Direct IP + SNI + X.509 Hostname Verification, `P1 #9b`)

/// Reusable IP-pinned HTTPS transport (`P1 #9b`) eliminating TOCTOU DNS rebinding between prevalidation and socket connect:
/// - Connects the actual TCP/TLS socket directly to the pre-validated numeric IP literal via
///   `NWEndpoint.hostPort(host: NWEndpoint.Host(validatedIpString), port: NWEndpoint.Port(rawValue: port)!)`
/// - Preserves TLS SNI via `sec_protocol_options_set_tls_server_name(tlsOptions.securityProtocolOptions, originalHostname)`
/// - Preserves strict X.509 certificate chain + hostname verification against `originalHostname` via
///   `sec_protocol_options_set_verify_block` with `SecPolicyCreateSSL(true, originalHostname as CFString)`
/// - Negotiates HTTP/1.1 (`"http/1.1"` ALPN) and streams response chunks incrementally without buffering large artifacts in memory.
public final class SovereignIpPinnedHttpsURLProtocol: URLProtocol, @unchecked Sendable {
    public static let pinnedIpResponseHeader = "x-selfware-pinned-ip"
    public static let tlsPeerSummaryResponseHeader = "x-selfware-tls-peer-summary"

    private static let pinPropertyKey = "design.selfware.substrate.ip-pinned-https.config"
    private static let handledPropertyKey = "design.selfware.substrate.ip-pinned-https.handled"
    private static let maxResponseHeaderBytes = 65_536

    public final class PinConfiguration: NSObject, @unchecked Sendable {
        public let validatedIp: String
        public let authorizedCanonicalIps: Set<String>
        public let originalHostname: String
        public let port: UInt16
        public let useTls: Bool
        public let requireMeshBoundary: Bool
        public let allowRedirects: Bool
        public let enforceGlobalHardLock: Bool
        public let isHardLockedCheck: (@Sendable () -> Bool)?
        public let trustedAnchorCertificates: [SecCertificate]?

        public init(
            validatedIp: String,
            authorizedCanonicalIps: Set<String>? = nil,
            originalHostname: String,
            port: UInt16 = 443,
            useTls: Bool = true,
            requireMeshBoundary: Bool = false,
            allowRedirects: Bool = false,
            enforceGlobalHardLock: Bool = true,
            isHardLockedCheck: (@Sendable () -> Bool)? = nil,
            trustedAnchorCertificates: [SecCertificate]? = nil
        ) {
            let trimmedIp = validatedIp.trimmingCharacters(in: .whitespacesAndNewlines)
            self.validatedIp = trimmedIp
            var allowedSet = Set((authorizedCanonicalIps ?? []).compactMap { AirGapNetworkController.canonicalizeIpAddress($0) })
            if let primaryCanonical = AirGapNetworkController.canonicalizeIpAddress(trimmedIp) {
                allowedSet.insert(primaryCanonical)
            }
            self.authorizedCanonicalIps = allowedSet
            self.originalHostname = originalHostname.trimmingCharacters(in: .whitespacesAndNewlines)
            self.port = port
            self.useTls = useTls
            self.requireMeshBoundary = requireMeshBoundary
            self.allowRedirects = allowRedirects
            self.enforceGlobalHardLock = enforceGlobalHardLock
            self.isHardLockedCheck = isHardLockedCheck
            self.trustedAnchorCertificates = trustedAnchorCertificates
            super.init()
        }

        public func isHardLockedNow() -> Bool {
            if let isHardLockedCheck {
                return isHardLockedCheck()
            }
            if enforceGlobalHardLock {
                return AirGapPolicyController.shared.airGapHardLocked
            }
            return false
        }
    }

    public static func makePinnedSessionConfiguration(
        timeoutIntervalForRequest: TimeInterval = 8,
        timeoutIntervalForResource: TimeInterval = 300
    ) -> URLSessionConfiguration {
        let cfg = URLSessionConfiguration.ephemeral
        cfg.waitsForConnectivity = false
        cfg.timeoutIntervalForRequest = timeoutIntervalForRequest
        cfg.timeoutIntervalForResource = timeoutIntervalForResource
        cfg.httpShouldSetCookies = false
        cfg.httpCookieAcceptPolicy = .never
        cfg.urlCache = nil
        cfg.requestCachePolicy = .reloadIgnoringLocalCacheData
        cfg.connectionProxyDictionary = [:]
        cfg.protocolClasses = [SovereignIpPinnedHttpsURLProtocol.self]
        return cfg
    }

    public static func isNumericIpLiteral(_ raw: String) -> Bool {
        var cleaned = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if cleaned.hasPrefix("[") && cleaned.hasSuffix("]") && cleaned.count >= 2 {
            cleaned = String(cleaned.dropFirst().dropLast())
        }
        if cleaned.contains("%") || cleaned.isEmpty {
            return false
        }
        var v4 = Darwin.in_addr()
        if cleaned.withCString({ Darwin.inet_pton(AF_INET, $0, &v4) }) == 1 {
            return true
        }
        var v6 = Darwin.in6_addr()
        if cleaned.withCString({ Darwin.inet_pton(AF_INET6, $0, &v6) }) == 1 {
            return true
        }
        return false
    }

    public static func pin(
        _ request: inout URLRequest,
        validatedIp: String,
        authorizedCanonicalIps: Set<String>? = nil,
        originalHostname: String,
        port: UInt16? = nil,
        useTls: Bool? = nil,
        requireMeshBoundary: Bool? = nil,
        allowRedirects: Bool = false,
        enforceGlobalHardLock: Bool = true,
        isHardLockedCheck: (@Sendable () -> Bool)? = nil,
        trustedAnchorCertificates: [SecCertificate]? = nil
    ) {
        let schemeLower = request.url?.scheme?.lowercased() ?? "https"
        let resolvedUseTls = useTls ?? (schemeLower == "https")
        let resolvedRequireMeshBoundary = requireMeshBoundary
            ?? AirGapNetworkController.isAllowedMeshIp(validatedIp)
        let resolvedPort: UInt16 = port ?? {
            if let p = request.url?.port, p > 0, p <= 65535 {
                return UInt16(p)
            }
            return resolvedUseTls ? 443 : 80
        }()
        let box = PinConfiguration(
            validatedIp: validatedIp,
            authorizedCanonicalIps: authorizedCanonicalIps,
            originalHostname: originalHostname,
            port: resolvedPort,
            useTls: resolvedUseTls,
            requireMeshBoundary: resolvedRequireMeshBoundary,
            allowRedirects: allowRedirects,
            enforceGlobalHardLock: enforceGlobalHardLock,
            isHardLockedCheck: isHardLockedCheck,
            trustedAnchorCertificates: trustedAnchorCertificates
        )
        guard let mutable = (request as NSURLRequest).mutableCopy() as? NSMutableURLRequest else {
            return
        }
        URLProtocol.setProperty(box, forKey: pinPropertyKey, in: mutable)
        request = mutable as URLRequest
    }

    public static func pinConfiguration(for request: URLRequest) -> PinConfiguration? {
        URLProtocol.property(forKey: pinPropertyKey, in: request) as? PinConfiguration
    }

    override public class func canInit(with request: URLRequest) -> Bool {
        let scheme = request.url?.scheme?.lowercased() ?? ""
        guard scheme == "https" || scheme == "http" else {
            return false
        }
        if URLProtocol.property(forKey: handledPropertyKey, in: request) as? Bool == true {
            return false
        }
        guard let pin = pinConfiguration(for: request) else {
            return false
        }
        if scheme == "http" {
            return !pin.useTls && pin.requireMeshBoundary
        }
        return pin.useTls
    }

    override public class func canonicalRequest(for request: URLRequest) -> URLRequest {
        request
    }

    private enum BodyFramingMode {
        case none
        case contentLength(UInt64)
        case chunked
        case untilEof
    }

    private enum ChunkParseState {
        case readingSizeLine
        case readingChunkBytes(remaining: Int)
        case readingChunkTrailingCrlf
        case readingFinalTrailers
        case finished
    }

    private let ioQueue = DispatchQueue(label: "design.selfware.substrate.ip-pinned-https.io")
    private let stateLock = NSLock()
    private var connection: NWConnection?
    private var isStopped = false
    private var didComplete = false
    private var evaluatedTlsSummary: String?
    private var tlsVerificationFailureReason: String?
    private var measuredConnectedPeerIp: String?
    private var peerVerificationFailure: AirGapNetworkError?

    private var headerParsed = false
    private var rawBuffer = Data()
    private var framingMode: BodyFramingMode = .untilEof
    private var deliveredBodyBytes: UInt64 = 0
    private var chunkState: ChunkParseState = .readingSizeLine

    private static func extractRemoteEndpointHostString(_ endpoint: NWEndpoint?) -> String? {
        guard case .hostPort(let host, _) = endpoint else {
            return nil
        }
        switch host {
        case .ipv4(let v4):
            return "\(v4)"
        case .ipv6(let v6):
            return "\(v6)"
        case .name(let name, _):
            return name
        @unknown default:
            return "\(host)"
        }
    }

    private static func verifyConnectedPeerEndpoint(
        conn: NWConnection?,
        pin: PinConfiguration,
        hostLabel: String
    ) -> Result<String, AirGapNetworkError> {
        let remoteStr = extractRemoteEndpointHostString(conn?.currentPath?.remoteEndpoint)
        switch AirGapNetworkController.validateConnectedPeerIp(
            remoteAddress: remoteStr,
            isRealSocketTransaction: true,
            authorizedCanonicalIps: pin.authorizedCanonicalIps,
            requireMeshBoundary: pin.requireMeshBoundary,
            host: hostLabel
        ) {
        case .success(let canonicalOpt):
            guard let canonical = canonicalOpt, !canonical.isEmpty else {
                return .failure(.disallowedResolvedIp(host: hostLabel, ip: "missing_remote_address"))
            }
            return .success(canonical)
        case .failure(let err):
            return .failure(err)
        }
    }

    override public func startLoading() {
        guard let pin = Self.pinConfiguration(for: request),
              let reqUrl = request.url
        else {
            failWithError(AirGapNetworkError.invalidUrl(request.url?.absoluteString ?? "missing_pin_config"))
            return
        }

        if pin.isHardLockedNow() {
            failWithError(AirGapNetworkError.hardLockEngaged)
            return
        }

        var strippedIp = pin.validatedIp
        if strippedIp.hasPrefix("[") && strippedIp.hasSuffix("]") && strippedIp.count >= 2 {
            strippedIp = String(strippedIp.dropFirst().dropLast())
        }
        guard Self.isNumericIpLiteral(strippedIp),
              let canonicalIp = AirGapNetworkController.canonicalizeIpAddress(strippedIp),
              Self.isNumericIpLiteral(canonicalIp)
        else {
            failWithError(AirGapNetworkError.disallowedResolvedIp(host: pin.originalHostname, ip: pin.validatedIp))
            return
        }
        switch AirGapNetworkController.validateConnectedPeerIp(
            remoteAddress: canonicalIp,
            isRealSocketTransaction: true,
            authorizedCanonicalIps: pin.authorizedCanonicalIps,
            requireMeshBoundary: pin.requireMeshBoundary,
            host: pin.originalHostname
        ) {
        case .success:
            break
        case .failure(let boundaryErr):
            failWithError(boundaryErr)
            return
        }

        let originalHostname = pin.originalHostname.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !originalHostname.isEmpty,
              pin.port > 0,
              let nwPort = NWEndpoint.Port(rawValue: pin.port)
        else {
            failWithError(AirGapNetworkError.invalidUrl(reqUrl.absoluteString))
            return
        }

        let tcpOptions = NWProtocolTCP.Options()
        tcpOptions.noDelay = true
        let params: NWParameters

        if pin.useTls {
            let tlsOptions = NWProtocolTLS.Options()
            let secOptions = tlsOptions.securityProtocolOptions
            sec_protocol_options_set_min_tls_protocol_version(secOptions, .TLSv12)
            "http/1.1".withCString { alpnPtr in
                sec_protocol_options_add_tls_application_protocol(secOptions, alpnPtr)
            }
            if !Self.isNumericIpLiteral(originalHostname) {
                originalHostname.withCString { sniPtr in
                    sec_protocol_options_set_tls_server_name(secOptions, sniPtr)
                }
            }

            let verifyHostname = originalHostname
            let customAnchors = pin.trustedAnchorCertificates
            sec_protocol_options_set_verify_block(
                secOptions,
                { [weak self] _, trustRef, complete in
                    if pin.isHardLockedNow() {
                        self?.recordTlsFailure("Blocked by Air-Gap Hard Lock during TLS handshake.")
                        complete(false)
                        return
                    }
                    if let activeConn = self?.currentConnection() {
                        switch Self.verifyConnectedPeerEndpoint(
                            conn: activeConn,
                            pin: pin,
                            hostLabel: verifyHostname
                        ) {
                        case .success(let measuredIp):
                            self?.recordMeasuredConnectedPeerIp(measuredIp)
                        case .failure(let peerErr):
                            self?.recordPeerVerificationFailure(peerErr)
                            self?.recordTlsFailure(peerErr.localizedDescription)
                            complete(false)
                            return
                        }
                    } else {
                        let missingErr = AirGapNetworkError.disallowedResolvedIp(
                            host: verifyHostname,
                            ip: "missing_connection_on_tls_verify"
                        )
                        self?.recordPeerVerificationFailure(missingErr)
                        self?.recordTlsFailure(missingErr.localizedDescription)
                        complete(false)
                        return
                    }

                    let secTrust = sec_trust_copy_ref(trustRef).takeRetainedValue()
                    let sslPolicy = SecPolicyCreateSSL(true, verifyHostname as CFString)
                    SecTrustSetPolicies(secTrust, sslPolicy)
                    if let customAnchors, !customAnchors.isEmpty {
                        SecTrustSetAnchorCertificates(secTrust, customAnchors as CFArray)
                        SecTrustSetAnchorCertificatesOnly(secTrust, true)
                    }
                    var cfErr: CFError?
                    let trusted = SecTrustEvaluateWithError(secTrust, &cfErr)
                    if trusted {
                        let summary = AirGapNetworkController.summarizeTlsPeerTrust(secTrust)
                        self?.recordEvaluatedTlsSummary(summary)
                    } else {
                        let reason = (cfErr as Error?)?.localizedDescription ?? "X.509 ServerTrust evaluation rejected certificate."
                        self?.recordTlsFailure(reason)
                    }
                    complete(trusted)
                },
                ioQueue
            )
            params = NWParameters(tls: tlsOptions, tcp: tcpOptions)
        } else {
            guard pin.requireMeshBoundary else {
                failWithError(AirGapNetworkError.invalidUrl("Cleartext HTTP is forbidden outside sovereign mesh boundary: \(reqUrl.absoluteString)"))
                return
            }
            params = NWParameters(tls: nil, tcp: tcpOptions)
        }
        params.preferNoProxies = true

        // Direct socket connection to the pre-validated IP literal — DNS rebinding is impossible.
        let directIpEndpoint = NWEndpoint.hostPort(host: NWEndpoint.Host(canonicalIp), port: nwPort)
        let conn = NWConnection(to: directIpEndpoint, using: params)

        stateLock.lock()
        if isStopped {
            stateLock.unlock()
            conn.cancel()
            return
        }
        self.connection = conn
        stateLock.unlock()

        let serializedRequest: Data
        do {
            serializedRequest = try Self.serializeHttp11Request(
                request: request,
                originalHostname: originalHostname,
                port: pin.port,
                useTls: pin.useTls
            )
        } catch {
            conn.cancel()
            failWithError(error)
            return
        }

        let methodUpper = (request.httpMethod ?? "GET").uppercased()
        conn.stateUpdateHandler = { [weak self] newState in
            guard let self else { return }
            switch newState {
            case .ready:
                if pin.isHardLockedNow() {
                    conn.cancel()
                    self.failWithError(AirGapNetworkError.cancelledByHardLock)
                    return
                }
                if let priorPeerErr = self.currentPeerVerificationFailure() {
                    conn.cancel()
                    self.failWithError(priorPeerErr)
                    return
                }
                // Inspect `conn.currentPath?.remoteEndpoint` BEFORE sending 1 byte over the socket (`P1 #7`).
                switch Self.verifyConnectedPeerEndpoint(
                    conn: conn,
                    pin: pin,
                    hostLabel: originalHostname
                ) {
                case .success(let measuredPeerIp):
                    self.recordMeasuredConnectedPeerIp(measuredPeerIp)
                    self.sendHttpRequestAndStreamResponse(
                        conn: conn,
                        requestBytes: serializedRequest,
                        requestUrl: reqUrl,
                        methodUpper: methodUpper,
                        measuredPeerIp: measuredPeerIp,
                        pin: pin
                    )
                case .failure(let peerErr):
                    self.recordPeerVerificationFailure(peerErr)
                    conn.cancel()
                    self.failWithError(peerErr)
                }
            case .failed(let nwErr):
                if let peerErr = self.currentPeerVerificationFailure() {
                    self.failWithError(peerErr)
                    return
                }
                let tlsDetail = self.currentTlsFailure()
                if let tlsDetail {
                    self.failWithError(
                        NSError(
                            domain: NSURLErrorDomain,
                            code: NSURLErrorServerCertificateUntrusted,
                            userInfo: [NSLocalizedDescriptionKey: tlsDetail]
                        )
                    )
                } else {
                    self.failWithError(nwErr)
                }
            case .cancelled:
                self.failIfIncompleteOnCancel()
            default:
                break
            }
        }
        conn.start(queue: ioQueue)
    }

    override public func stopLoading() {
        var connToCancel: NWConnection?
        stateLock.lock()
        isStopped = true
        connToCancel = connection
        connection = nil
        stateLock.unlock()
        connToCancel?.cancel()
    }

    private func currentConnection() -> NWConnection? {
        stateLock.lock()
        defer { stateLock.unlock() }
        return connection
    }

    private func recordMeasuredConnectedPeerIp(_ ip: String) {
        stateLock.lock()
        measuredConnectedPeerIp = ip
        stateLock.unlock()
    }

    private func currentMeasuredConnectedPeerIp() -> String? {
        stateLock.lock()
        defer { stateLock.unlock() }
        return measuredConnectedPeerIp
    }

    private func recordPeerVerificationFailure(_ err: AirGapNetworkError) {
        stateLock.lock()
        if peerVerificationFailure == nil {
            peerVerificationFailure = err
        }
        stateLock.unlock()
    }

    private func currentPeerVerificationFailure() -> AirGapNetworkError? {
        stateLock.lock()
        defer { stateLock.unlock() }
        return peerVerificationFailure
    }

    private func recordEvaluatedTlsSummary(_ summary: String?) {
        stateLock.lock()
        evaluatedTlsSummary = summary
        stateLock.unlock()
    }

    private func currentEvaluatedTlsSummary() -> String? {
        stateLock.lock()
        defer { stateLock.unlock() }
        return evaluatedTlsSummary
    }

    private func recordTlsFailure(_ detail: String) {
        stateLock.lock()
        tlsVerificationFailureReason = detail
        stateLock.unlock()
    }

    private func currentTlsFailure() -> String? {
        stateLock.lock()
        defer { stateLock.unlock() }
        return tlsVerificationFailureReason
    }

    private static func readBodyBytes(from request: URLRequest) throws -> Data {
        if let body = request.httpBody {
            return body
        }
        guard let stream = request.httpBodyStream else {
            return Data()
        }
        stream.open()
        defer { stream.close() }
        var out = Data()
        var buf = [UInt8](repeating: 0, count: 16_384)
        while stream.hasBytesAvailable {
            let n = stream.read(&buf, maxLength: buf.count)
            if n < 0 {
                throw stream.streamError ?? URLError(.requestBodyStreamExhausted)
            }
            if n == 0 {
                break
            }
            out.append(buf, count: n)
        }
        return out
    }

    private static func sanitizeHeaderToken(_ raw: String) -> String {
        raw.replacingOccurrences(of: "\r", with: "")
            .replacingOccurrences(of: "\n", with: "")
    }

    private static func serializeHttp11Request(
        request: URLRequest,
        originalHostname: String,
        port: UInt16,
        useTls: Bool = true
    ) throws -> Data {
        guard let url = request.url,
              let comps = URLComponents(url: url, resolvingAgainstBaseURL: false)
        else {
            throw AirGapNetworkError.invalidUrl(request.url?.absoluteString ?? "")
        }
        let method = sanitizeHeaderToken(request.httpMethod ?? "GET")
        let encodedPath = comps.percentEncodedPath.isEmpty ? "/" : comps.percentEncodedPath
        let target: String
        if let q = comps.percentEncodedQuery, !q.isEmpty {
            target = "\(encodedPath)?\(q)"
        } else {
            target = encodedPath
        }
        let cleanHost = originalHostname.hasPrefix("[")
            ? originalHostname
            : (originalHostname.contains(":") ? "[\(originalHostname)]" : originalHostname)
        let defaultPort: UInt16 = useTls ? 443 : 80
        let hostHeaderValue = (port == defaultPort) ? cleanHost : "\(cleanHost):\(port)"

        let body = try readBodyBytes(from: request)
        var lines: [String] = [
            "\(method) \(target) HTTP/1.1",
            "Host: \(sanitizeHeaderToken(hostHeaderValue))",
            "Connection: close",
        ]
        var sawContentLength = false
        if let fields = request.allHTTPHeaderFields {
            for (k, v) in fields.sorted(by: { $0.key.lowercased() < $1.key.lowercased() }) {
                let lower = k.lowercased()
                if lower == "host" || lower == "connection" {
                    continue
                }
                if lower == "content-length" {
                    sawContentLength = true
                }
                lines.append("\(sanitizeHeaderToken(k)): \(sanitizeHeaderToken(v))")
            }
        }
        if !body.isEmpty && !sawContentLength {
            lines.append("Content-Length: \(body.count)")
        }
        let headerString = lines.joined(separator: "\r\n") + "\r\n\r\n"
        var out = Data(headerString.utf8)
        if !body.isEmpty {
            out.append(body)
        }
        return out
    }

    private func sendHttpRequestAndStreamResponse(
        conn: NWConnection,
        requestBytes: Data,
        requestUrl: URL,
        methodUpper: String,
        measuredPeerIp: String,
        pin: PinConfiguration
    ) {
        conn.send(content: requestBytes, completion: .contentProcessed { [weak self] sendErr in
            guard let self else { return }
            if let sendErr {
                self.failWithError(sendErr)
                return
            }
            self.receiveNextChunk(
                conn: conn,
                requestUrl: requestUrl,
                methodUpper: methodUpper,
                measuredPeerIp: measuredPeerIp,
                pin: pin
            )
        })
    }

    private func receiveNextChunk(
        conn: NWConnection,
        requestUrl: URL,
        methodUpper: String,
        measuredPeerIp: String,
        pin: PinConfiguration
    ) {
        stateLock.lock()
        let stopped = isStopped || didComplete
        stateLock.unlock()
        if stopped {
            return
        }
        if pin.isHardLockedNow() {
            conn.cancel()
            failWithError(AirGapNetworkError.cancelledByHardLock)
            return
        }

        conn.receive(minimumIncompleteLength: 1, maximumLength: 65_536) { [weak self] content, _, isComplete, recvErr in
            guard let self else { return }
            if let content, !content.isEmpty {
                do {
                    let done = try self.processIncomingBytes(
                        content,
                        conn: conn,
                        requestUrl: requestUrl,
                        methodUpper: methodUpper,
                        measuredPeerIp: measuredPeerIp,
                        pin: pin
                    )
                    if done {
                        return
                    }
                } catch {
                    conn.cancel()
                    self.failWithError(error)
                    return
                }
            }

            if let recvErr {
                if let peerErr = self.currentPeerVerificationFailure() {
                    self.failWithError(peerErr)
                    return
                }
                let tlsDetail = self.currentTlsFailure()
                if let tlsDetail {
                    self.failWithError(
                        NSError(
                            domain: NSURLErrorDomain,
                            code: NSURLErrorServerCertificateUntrusted,
                            userInfo: [NSLocalizedDescriptionKey: tlsDetail]
                        )
                    )
                } else {
                    self.failWithError(recvErr)
                }
                return
            }

            if isComplete {
                self.handleEof(conn: conn)
                return
            }

            self.receiveNextChunk(
                conn: conn,
                requestUrl: requestUrl,
                methodUpper: methodUpper,
                measuredPeerIp: measuredPeerIp,
                pin: pin
            )
        }
    }

    private func processIncomingBytes(
        _ chunk: Data,
        conn: NWConnection,
        requestUrl: URL,
        methodUpper: String,
        measuredPeerIp: String,
        pin: PinConfiguration
    ) throws -> Bool {
        if !headerParsed {
            rawBuffer.append(chunk)
            let crlfcrlf = Data([0x0D, 0x0A, 0x0D, 0x0A])
            while !headerParsed {
                guard let boundary = rawBuffer.range(of: crlfcrlf) else {
                    if rawBuffer.count > Self.maxResponseHeaderBytes {
                        throw URLError(.badServerResponse)
                    }
                    return false
                }
                let headerData = rawBuffer.subdata(in: rawBuffer.startIndex..<boundary.lowerBound)
                rawBuffer.removeSubrange(rawBuffer.startIndex..<boundary.upperBound)
                guard let headerText = String(data: headerData, encoding: .utf8)
                    ?? String(data: headerData, encoding: .isoLatin1)
                else {
                    throw URLError(.badServerResponse)
                }
                let rawLines = headerText.components(separatedBy: "\r\n")
                guard let statusLine = rawLines.first else {
                    throw URLError(.badServerResponse)
                }
                let statusParts = statusLine.split(separator: " ", maxSplits: 2, omittingEmptySubsequences: true)
                guard statusParts.count >= 2,
                      statusParts[0].uppercased().hasPrefix("HTTP/1."),
                      let statusCode = Int(statusParts[1]),
                      (100...599).contains(statusCode)
                else {
                    throw URLError(.badServerResponse)
                }
                // Ignore interim 1xx (e.g. 100 Continue) header blocks
                if (100..<200).contains(statusCode) && statusCode != 101 {
                    continue
                }

                var headers: [String: String] = [:]
                for line in rawLines.dropFirst() where !line.isEmpty {
                    guard let colon = line.firstIndex(of: ":") else { continue }
                    let name = String(line[..<colon]).trimmingCharacters(in: .whitespaces)
                    let value = String(line[line.index(after: colon)...]).trimmingCharacters(in: .whitespaces)
                    if let existing = headers[name] {
                        headers[name] = "\(existing), \(value)"
                    } else {
                        headers[name] = value
                    }
                }
                headers[Self.pinnedIpResponseHeader] = currentMeasuredConnectedPeerIp() ?? measuredPeerIp
                if let tlsSummary = currentEvaluatedTlsSummary() {
                    headers[Self.tlsPeerSummaryResponseHeader] = tlsSummary
                }

                guard let httpResponse = HTTPURLResponse(
                    url: requestUrl,
                    statusCode: statusCode,
                    httpVersion: "HTTP/1.1",
                    headerFields: headers
                ) else {
                    throw URLError(.badServerResponse)
                }

                headerParsed = true

                if (300..<400).contains(statusCode),
                   pin.allowRedirects,
                   let locKey = headers.keys.first(where: { $0.caseInsensitiveCompare("Location") == .orderedSame }),
                   let locVal = headers[locKey]?.trimmingCharacters(in: .whitespacesAndNewlines),
                   !locVal.isEmpty,
                   let nextUrl = URL(string: locVal, relativeTo: requestUrl)?.absoluteURL
                {
                    var nextReq = URLRequest(url: nextUrl)
                    nextReq.httpMethod = ([307, 308].contains(statusCode)) ? methodUpper : "GET"
                    if let existingFields = request.allHTTPHeaderFields {
                        for (k, v) in existingFields {
                            let lower = k.lowercased()
                            if lower != "host" && lower != "connection" && lower != "content-length" {
                                nextReq.setValue(v, forHTTPHeaderField: k)
                            }
                        }
                    }
                    stateLock.lock()
                    let shouldRedirect = !isStopped && !didComplete
                    if shouldRedirect {
                        didComplete = true
                    }
                    stateLock.unlock()
                    conn.cancel()
                    if shouldRedirect {
                        client?.urlProtocol(self, wasRedirectedTo: nextReq, redirectResponse: httpResponse)
                    }
                    return true
                }

                client?.urlProtocol(self, didReceive: httpResponse, cacheStoragePolicy: .notAllowed)

                let lowerTransferEncoding = headers.first(where: { $0.key.caseInsensitiveCompare("Transfer-Encoding") == .orderedSame })?.value.lowercased() ?? ""
                let contentLengthVal = headers.first(where: { $0.key.caseInsensitiveCompare("Content-Length") == .orderedSame })?.value.trimmingCharacters(in: .whitespaces)

                if methodUpper == "HEAD" || statusCode == 204 || statusCode == 304 {
                    framingMode = .none
                    finishLoadingCleanly(conn: conn)
                    return true
                } else if lowerTransferEncoding.contains("chunked") {
                    framingMode = .chunked
                } else if let clStr = contentLengthVal, let cl = UInt64(clStr) {
                    if cl == 0 {
                        framingMode = .none
                        finishLoadingCleanly(conn: conn)
                        return true
                    }
                    framingMode = .contentLength(cl)
                } else {
                    framingMode = .untilEof
                }
            }

            if !rawBuffer.isEmpty {
                let leftover = rawBuffer
                rawBuffer.removeAll(keepingCapacity: true)
                return try consumeBodyBytes(leftover, conn: conn)
            }
            return false
        }

        return try consumeBodyBytes(chunk, conn: conn)
    }

    private func consumeBodyBytes(_ data: Data, conn: NWConnection) throws -> Bool {
        switch framingMode {
        case .none:
            finishLoadingCleanly(conn: conn)
            return true
        case .untilEof:
            if !data.isEmpty {
                deliveredBodyBytes += UInt64(data.count)
                client?.urlProtocol(self, didLoad: data)
            }
            return false
        case .contentLength(let expectedTotal):
            guard deliveredBodyBytes < expectedTotal else {
                finishLoadingCleanly(conn: conn)
                return true
            }
            let remaining = expectedTotal - deliveredBodyBytes
            let toDeliverCount = Int(min(UInt64(data.count), remaining))
            if toDeliverCount > 0 {
                let slice = data.prefix(toDeliverCount)
                deliveredBodyBytes += UInt64(slice.count)
                client?.urlProtocol(self, didLoad: Data(slice))
            }
            if deliveredBodyBytes >= expectedTotal {
                finishLoadingCleanly(conn: conn)
                return true
            }
            return false
        case .chunked:
            rawBuffer.append(data)
            let crlf = Data([0x0D, 0x0A])
            while true {
                switch chunkState {
                case .readingSizeLine:
                    guard let lineEnd = rawBuffer.range(of: crlf) else {
                        if rawBuffer.count > 4096 {
                            throw URLError(.badServerResponse)
                        }
                        return false
                    }
                    let lineData = rawBuffer.subdata(in: rawBuffer.startIndex..<lineEnd.lowerBound)
                    rawBuffer.removeSubrange(rawBuffer.startIndex..<lineEnd.upperBound)
                    guard let lineStr = String(data: lineData, encoding: .ascii) else {
                        throw URLError(.badServerResponse)
                    }
                    let hexToken = lineStr.split(separator: ";", maxSplits: 1, omittingEmptySubsequences: false)
                        .first.map { String($0).trimmingCharacters(in: .whitespaces) } ?? ""
                    guard !hexToken.isEmpty, let chunkSize = Int(hexToken, radix: 16), chunkSize >= 0 else {
                        throw URLError(.badServerResponse)
                    }
                    if chunkSize == 0 {
                        chunkState = .readingFinalTrailers
                    } else {
                        chunkState = .readingChunkBytes(remaining: chunkSize)
                    }
                case .readingChunkBytes(let remaining):
                    guard !rawBuffer.isEmpty else {
                        return false
                    }
                    let take = min(remaining, rawBuffer.count)
                    let payload = rawBuffer.subdata(in: rawBuffer.startIndex..<(rawBuffer.startIndex + take))
                    rawBuffer.removeSubrange(rawBuffer.startIndex..<(rawBuffer.startIndex + take))
                    deliveredBodyBytes += UInt64(payload.count)
                    client?.urlProtocol(self, didLoad: payload)
                    let left = remaining - take
                    if left == 0 {
                        chunkState = .readingChunkTrailingCrlf
                    } else {
                        chunkState = .readingChunkBytes(remaining: left)
                        return false
                    }
                case .readingChunkTrailingCrlf:
                    guard rawBuffer.count >= 2 else {
                        return false
                    }
                    let prefix2 = rawBuffer.subdata(in: rawBuffer.startIndex..<(rawBuffer.startIndex + 2))
                    guard prefix2 == crlf else {
                        throw URLError(.badServerResponse)
                    }
                    rawBuffer.removeSubrange(rawBuffer.startIndex..<(rawBuffer.startIndex + 2))
                    chunkState = .readingSizeLine
                case .readingFinalTrailers:
                    if rawBuffer.starts(with: crlf) {
                        rawBuffer.removeSubrange(rawBuffer.startIndex..<(rawBuffer.startIndex + 2))
                        chunkState = .finished
                        finishLoadingCleanly(conn: conn)
                        return true
                    }
                    let doubleCrlf = Data([0x0D, 0x0A, 0x0D, 0x0A])
                    if let endTrailers = rawBuffer.range(of: doubleCrlf) {
                        rawBuffer.removeSubrange(rawBuffer.startIndex..<endTrailers.upperBound)
                        chunkState = .finished
                        finishLoadingCleanly(conn: conn)
                        return true
                    }
                    if rawBuffer.count > Self.maxResponseHeaderBytes {
                        throw URLError(.badServerResponse)
                    }
                    return false
                case .finished:
                    return true
                }
            }
        }
    }

    private func handleEof(conn: NWConnection) {
        if !headerParsed {
            failWithError(URLError(.badServerResponse))
            return
        }
        switch framingMode {
        case .none, .untilEof:
            finishLoadingCleanly(conn: conn)
        case .contentLength(let expected):
            if deliveredBodyBytes >= expected {
                finishLoadingCleanly(conn: conn)
            } else {
                failWithError(URLError(.networkConnectionLost))
            }
        case .chunked:
            if case .finished = chunkState {
                finishLoadingCleanly(conn: conn)
            } else {
                failWithError(URLError(.networkConnectionLost))
            }
        }
    }

    private func finishLoadingCleanly(conn: NWConnection) {
        var shouldFinish = false
        stateLock.lock()
        if !isStopped && !didComplete {
            didComplete = true
            shouldFinish = true
        }
        connection = nil
        stateLock.unlock()
        conn.cancel()
        if shouldFinish {
            client?.urlProtocolDidFinishLoading(self)
        }
    }

    private func failIfIncompleteOnCancel() {
        var shouldFail = false
        stateLock.lock()
        if !isStopped && !didComplete {
            didComplete = true
            shouldFail = true
        }
        connection = nil
        stateLock.unlock()
        if shouldFail {
            client?.urlProtocol(self, didFailWithError: URLError(.cancelled))
        }
    }

    private func failWithError(_ error: Error) {
        var shouldFail = false
        stateLock.lock()
        if !isStopped && !didComplete {
            didComplete = true
            shouldFail = true
        }
        connection = nil
        stateLock.unlock()
        if shouldFail {
            client?.urlProtocol(self, didFailWithError: error)
        }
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
    public static let shared = AirGapNetworkController(initiallyHardLocked: true)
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
        let resolvedIp: String
        let authorizedCanonicalIps: Set<String>
        let method: String
        let txBytes: UInt64
        let estimatedHeaderTxBytes: UInt64
        let measuredBodyTxBytes: UInt64
        let maxBytes: Int
        let recordOutcomeOnCompletion: Bool
        var measuredRemoteIp: String?
        var tlsPeerCertificateSummary: String?
        var peerIpViolation: AirGapNetworkError?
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
            resolvedIp: String,
            authorizedCanonicalIps: Set<String>,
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
            self.resolvedIp = resolvedIp
            self.authorizedCanonicalIps = authorizedCanonicalIps
            self.method = method
            self.txBytes = txBytes
            self.estimatedHeaderTxBytes = estimatedHeaderTxBytes
            self.measuredBodyTxBytes = measuredBodyTxBytes
            self.maxBytes = maxBytes
            self.recordOutcomeOnCompletion = recordOutcomeOnCompletion
            self.continuation = continuation
        }
    }

    /// Durable validator sidecar `<model>.part.meta.json` persisted alongside `.part` files (`0o600` + backup-excluded, `P1 #7`).
    public struct ResumablePartMetadata: Codable, Equatable, Sendable {
        public let url: String
        public let etag: String?
        public let lastModified: String?
        public let expectedTotalBytes: UInt64?

        enum CodingKeys: String, CodingKey {
            case url
            case etag
            case lastModified = "last_modified"
            case expectedTotalBytes = "expected_total_bytes"
        }

        public init(
            url: String,
            etag: String? = nil,
            lastModified: String? = nil,
            expectedTotalBytes: UInt64? = nil
        ) {
            self.url = url
            self.etag = etag?.trimmingCharacters(in: .whitespacesAndNewlines)
            self.lastModified = lastModified?.trimmingCharacters(in: .whitespacesAndNewlines)
            self.expectedTotalBytes = expectedTotalBytes
        }
    }

    public static func partMetadataFileURL(for partFileURL: URL) -> URL {
        URL(fileURLWithPath: partFileURL.path + ".meta.json", isDirectory: false)
    }

    public static func isStrongHttpETag(_ raw: String?) -> Bool {
        guard let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines),
              trimmed.count >= 2,
              !trimmed.hasPrefix("W/"),
              !trimmed.hasPrefix("w/"),
              trimmed.hasPrefix("\""),
              trimmed.hasSuffix("\"")
        else {
            return false
        }
        return true
    }

    public static func computeIfRangeValidator(from metadata: ResumablePartMetadata?) -> String? {
        guard let metadata else { return nil }
        if let etag = metadata.etag?.trimmingCharacters(in: .whitespacesAndNewlines),
           isStrongHttpETag(etag)
        {
            return etag
        }
        if let lastMod = metadata.lastModified?.trimmingCharacters(in: .whitespacesAndNewlines),
           !lastMod.isEmpty
        {
            return lastMod
        }
        return nil
    }

    private static func isSystemTemporaryRootDirectory(_ dirURL: URL) -> Bool {
        let stdPath = dirURL.standardizedFileURL.resolvingSymlinksInPath().path
        let tmpRoot = FileManager.default.temporaryDirectory.standardizedFileURL.resolvingSymlinksInPath().path
        return stdPath == tmpRoot || stdPath == "/tmp" || stdPath == "/private/tmp"
    }

    public static func persistPartMetadata(_ metadata: ResumablePartMetadata, for partFileURL: URL) throws {
        let metaURL = partMetadataFileURL(for: partFileURL)
        let parentDir = metaURL.deletingLastPathComponent()
        if !isSystemTemporaryRootDirectory(parentDir) {
            _ = try SelfwareKeychainVaultKey.ensureBackupExcludedDirectory(at: parentDir)
        }
        var st = Darwin.stat()
        if metaURL.path.withCString({ Darwin.lstat($0, &st) }) == 0 {
            guard (st.st_mode & S_IFMT) == S_IFREG, st.st_nlink == 1 else {
                throw AirGapNetworkError.transportFailed(
                    "Refusing symlink, hardlink, or non-regular .part.meta.json path (\(metaURL.lastPathComponent))."
                )
            }
        }
        let encoded = try JSONEncoder().encode(metadata)
        try encoded.write(to: metaURL, options: [.atomic])
        try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: metaURL.path)
        _ = try SelfwareKeychainVaultKey.applyAndMeasureBackupExclusion(at: metaURL)
    }

    public static func loadPartMetadata(for partFileURL: URL) -> ResumablePartMetadata? {
        let metaURL = partMetadataFileURL(for: partFileURL)
        var st = Darwin.stat()
        guard metaURL.path.withCString({ Darwin.lstat($0, &st) }) == 0,
              (st.st_mode & S_IFMT) == S_IFREG,
              st.st_nlink == 1,
              let raw = try? Data(contentsOf: metaURL)
        else {
            return nil
        }
        return try? JSONDecoder().decode(ResumablePartMetadata.self, from: raw)
    }

    public static func unlinkPartMetadata(for partFileURL: URL) {
        let metaURL = partMetadataFileURL(for: partFileURL)
        DownloadTaskContext.unlinkRegularOrPartNoFollow(at: metaURL)
    }

    private final class DownloadTaskContext: @unchecked Sendable {
        let trackingId: UInt64
        let modelId: String
        let url: String
        let expectedSizeBytes: UInt64?
        let expectedSha256: String?
        let partFileURL: URL
        let initialExistingBytes: UInt64
        var initialPartMetadata: ResumablePartMetadata?
        var ifRangeValidator: String?
        let callbacks: DownloadCallbacks
        var transferPolicyToken: UUID?
        let transferPolicyCompletion: (@Sendable (UUID?) -> Void)?
        private let ioLock = NSLock()
        private var fileDescriptor: Int32 = -1
        var currentHost: String
        var resolvedIp: String?
        var allowedCanonicalIpsByHost: [String: Set<String>]
        var measuredRemoteIp: String?
        var tlsPeerCertificateSummary: String?
        var redirectCount: Int = 0
        var txBytes: UInt64
        var recordedTxBytes: UInt64
        var baseDiskBytes: UInt64
        var rxBytesThisAttempt: UInt64 = 0
        var expectedResponseBytes: Int64 = -1
        var httpResponse: HTTPURLResponse?
        var failureOverride: AirGapNetworkError?
        var preservePartOnFailure: Bool = false
        var promotedFrom416AlreadyComplete: Bool = false
        var redirectBlockedCode: Int?
        var cancelledByHardLock = false
        var deliveredFile = false

        var totalDiskBytes: UInt64 {
            let (sum, overflow) = baseDiskBytes.addingReportingOverflow(rxBytesThisAttempt)
            return overflow ? UInt64.max : sum
        }

        init(
            trackingId: UInt64,
            modelId: String,
            url: String,
            currentHost: String,
            resolvedIp: String?,
            allowedCanonicalIpsByHost: [String: Set<String>],
            expectedSizeBytes: UInt64?,
            expectedSha256: String?,
            partFileURL: URL,
            fileDescriptor: Int32,
            initialExistingBytes: UInt64,
            initialPartMetadata: ResumablePartMetadata?,
            ifRangeValidator: String?,
            initialTxBytes: UInt64,
            recordedTxBytes: UInt64,
            callbacks: DownloadCallbacks,
            transferPolicyToken: UUID? = nil,
            transferPolicyCompletion: (@Sendable (UUID?) -> Void)? = nil
        ) {
            self.trackingId = trackingId
            self.modelId = modelId
            self.url = url
            self.currentHost = currentHost
            self.resolvedIp = resolvedIp
            self.allowedCanonicalIpsByHost = allowedCanonicalIpsByHost
            self.expectedSizeBytes = expectedSizeBytes
            self.expectedSha256 = expectedSha256
            self.partFileURL = partFileURL
            self.fileDescriptor = fileDescriptor
            self.initialExistingBytes = initialExistingBytes
            self.initialPartMetadata = initialPartMetadata
            self.ifRangeValidator = ifRangeValidator
            self.baseDiskBytes = initialExistingBytes
            self.txBytes = initialTxBytes
            self.recordedTxBytes = recordedTxBytes
            self.callbacks = callbacks
            self.transferPolicyToken = transferPolicyToken
            self.transferPolicyCompletion = transferPolicyCompletion
        }

        func truncateAndResetToZero() throws {
            ioLock.lock()
            defer { ioLock.unlock() }
            guard fileDescriptor >= 0 else {
                throw AirGapNetworkError.transportFailed("Model download .part stream already closed.")
            }
            guard Darwin.ftruncate(fileDescriptor, 0) == 0,
                  Darwin.lseek(fileDescriptor, 0, SEEK_SET) == 0
            else {
                let errMsg = String(cString: Darwin.strerror(Darwin.errno))
                throw AirGapNetworkError.transportFailed("Failed resetting .part file to 0 bytes: \(errMsg)")
            }
            baseDiskBytes = 0
            rxBytesThisAttempt = 0
        }

        func seekToResumeOffset(_ offset: UInt64) throws {
            ioLock.lock()
            defer { ioLock.unlock() }
            guard fileDescriptor >= 0 else {
                throw AirGapNetworkError.transportFailed("Model download .part stream already closed.")
            }
            guard Darwin.lseek(fileDescriptor, off_t(offset), SEEK_SET) == off_t(offset) else {
                let errMsg = String(cString: Darwin.strerror(Darwin.errno))
                throw AirGapNetworkError.transportFailed("Failed seeking .part file to resume offset \(offset): \(errMsg)")
            }
            baseDiskBytes = offset
            rxBytesThisAttempt = 0
        }

        func verifyExistingPartMatchesExpectedArtifact() -> Bool {
            ioLock.lock()
            defer { ioLock.unlock() }
            guard fileDescriptor >= 0 else { return false }
            _ = Darwin.fsync(fileDescriptor)
            var st = Darwin.stat()
            guard Darwin.fstat(fileDescriptor, &st) == 0,
                  (st.st_mode & S_IFMT) == S_IFREG,
                  st.st_size > 0
            else {
                return false
            }
            let diskSize = UInt64(st.st_size)
            let hasSizePin = (expectedSizeBytes ?? 0) > 0
            let trimmedExpectedSha = expectedSha256?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
            let hasShaPin = !trimmedExpectedSha.isEmpty
            guard hasSizePin || hasShaPin else {
                return false
            }
            if let expSize = expectedSizeBytes, expSize > 0, diskSize != expSize {
                return false
            }
            if hasShaPin {
                guard Darwin.lseek(fileDescriptor, 0, SEEK_SET) == 0 else {
                    return false
                }
                var hasher = SHA256()
                var buf = [UInt8](repeating: 0, count: 65_536)
                while true {
                    let n = Darwin.read(fileDescriptor, &buf, buf.count)
                    if n < 0 {
                        if Darwin.errno == EINTR { continue }
                        return false
                    }
                    if n == 0 { break }
                    hasher.update(data: Data(buf[0..<n]))
                }
                let actualSha = hasher.finalize().map { String(format: "%02x", $0) }.joined()
                guard actualSha == trimmedExpectedSha else {
                    return false
                }
            }
            baseDiskBytes = diskSize
            rxBytesThisAttempt = 0
            return true
        }

        func appendChunk(_ chunk: Data) throws -> UInt64 {
            ioLock.lock()
            defer { ioLock.unlock() }
            guard fileDescriptor >= 0 else {
                throw AirGapNetworkError.transportFailed("Model download .part stream already closed.")
            }
            let chunkCount = UInt64(chunk.count)
            let (nextAttemptRx, rxOverflow) = rxBytesThisAttempt.addingReportingOverflow(chunkCount)
            let (nextDiskTotal, totalOverflow) = baseDiskBytes.addingReportingOverflow(nextAttemptRx)
            if rxOverflow || totalOverflow {
                closeAndUnlinkLocked()
                let err = AirGapNetworkError.downloadSizeMismatch(
                    expectedBytes: expectedSizeBytes ?? 0,
                    actualBytes: UInt64.max
                )
                failureOverride = err
                preservePartOnFailure = false
                throw err
            }
            if let expected = expectedSizeBytes, expected > 0, nextDiskTotal > expected {
                closeAndUnlinkLocked()
                let err = AirGapNetworkError.downloadSizeMismatch(
                    expectedBytes: expected,
                    actualBytes: nextDiskTotal
                )
                failureOverride = err
                preservePartOnFailure = false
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
                        closePreservingLocked()
                        let ioErr = AirGapNetworkError.transportFailed("Streaming .part write failed: \(errMsg)")
                        failureOverride = ioErr
                        preservePartOnFailure = true
                        throw ioErr
                    }
                    if rc == 0 {
                        closePreservingLocked()
                        let ioErr = AirGapNetworkError.transportFailed("Streaming .part write returned 0 bytes.")
                        failureOverride = ioErr
                        preservePartOnFailure = true
                        throw ioErr
                    }
                    writtenTotal += rc
                }
            }
            rxBytesThisAttempt = nextAttemptRx
            return nextDiskTotal
        }

        func finalizePartFile() throws {
            ioLock.lock()
            defer { ioLock.unlock() }
            guard fileDescriptor >= 0 else {
                if promotedFrom416AlreadyComplete {
                    return
                }
                throw failureOverride ?? AirGapNetworkError.transportFailed("Model download .part file unavailable.")
            }
            _ = Darwin.fsync(fileDescriptor)
            let rc = Darwin.close(fileDescriptor)
            fileDescriptor = -1
            if rc != 0 {
                throw AirGapNetworkError.transportFailed("Closing model download .part descriptor failed.")
            }
        }

        func closePreservingPartFile(error: AirGapNetworkError? = nil) {
            ioLock.lock()
            if let error, failureOverride == nil {
                failureOverride = error
                preservePartOnFailure = true
            }
            closePreservingLocked()
            ioLock.unlock()
        }

        func abortAndUnlinkPartFile(error: AirGapNetworkError? = nil) {
            ioLock.lock()
            if let error, failureOverride == nil {
                failureOverride = error
            }
            preservePartOnFailure = false
            closeAndUnlinkLocked()
            ioLock.unlock()
        }

        private func closePreservingLocked() {
            if fileDescriptor >= 0 {
                _ = Darwin.fsync(fileDescriptor)
                _ = Darwin.close(fileDescriptor)
                fileDescriptor = -1
            }
        }

        private func closeAndUnlinkLocked() {
            if fileDescriptor >= 0 {
                _ = Darwin.close(fileDescriptor)
                fileDescriptor = -1
            }
            Self.unlinkRegularOrPartNoFollow(at: partFileURL)
            AirGapNetworkController.unlinkPartMetadata(for: partFileURL)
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

    private let dnsResolver: DnsResolver
    public private(set) var hfRedirectValidator: HuggingFaceRedirectValidator!
    private var nativeClientBox: (any SelfwareSubstrateManaging)?
    private var outcomeSink: OutcomeSink?
    private var session: URLSession!
    private let usesIpPinnedHttpsProtocol: Bool

    public init(
        initiallyHardLocked: Bool = true,
        configuration: URLSessionConfiguration? = nil,
        dnsResolver: DnsResolver? = nil,
        nativeClient: (any SelfwareSubstrateManaging)? = nil,
        outcomeSink: OutcomeSink? = nil
    ) {
        let resolvedDns: DnsResolver = dnsResolver ?? { host in try Self.resolveHostWithGetAddrInfo(host) }
        self.hardLocked = initiallyHardLocked
        self.dnsResolver = resolvedDns
        self.nativeClientBox = nativeClient
        self.outcomeSink = outcomeSink

        let resolvedCfg: URLSessionConfiguration
        let ipPinnedEnabled: Bool
        if let customCfg = configuration {
            let copy = (customCfg.copy() as? URLSessionConfiguration) ?? customCfg
            copy.connectionProxyDictionary = [:]
            if let existingProtocols = customCfg.protocolClasses, !existingProtocols.isEmpty {
                resolvedCfg = copy
                ipPinnedEnabled = existingProtocols.contains { $0 == SovereignIpPinnedHttpsURLProtocol.self }
            } else {
                copy.protocolClasses = [SovereignIpPinnedHttpsURLProtocol.self]
                resolvedCfg = copy
                ipPinnedEnabled = true
            }
        } else {
            resolvedCfg = SovereignIpPinnedHttpsURLProtocol.makePinnedSessionConfiguration(
                timeoutIntervalForRequest: 8,
                timeoutIntervalForResource: 300
            )
            ipPinnedEnabled = true
        }
        self.usesIpPinnedHttpsProtocol = ipPinnedEnabled
        super.init()

        self.hfRedirectValidator = HuggingFaceRedirectValidator(
            isHardLocked: { [weak self] in self?.isHardLocked ?? true },
            dnsResolver: resolvedDns
        )

        self.session = URLSession(configuration: resolvedCfg, delegate: self, delegateQueue: nil)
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
            modelDownloadTxBytes: modelDownloadTxBytes,
            modelDownloadRxBytes: modelDownloadRxBytes,
            txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
            blockedRequests: blockedRequests,
            cancelledTasks: cancelledTasks,
            activeTaskCount: activeTasks.count,
            hardLocked: hardLocked
        )
    }

    /// Computes estimated HTTP request line + header bytes separately from measured body bytes (`P1 #6`).
    public static func estimateHttpRequestTxBreakdown(
        for request: URLRequest
    ) -> (headerBytes: UInt64, bodyBytes: UInt64, totalBytes: UInt64) {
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
        let bodyBytes: Int = request.httpBody?.count ?? 0
        let methodBytes: Int = method.utf8.count
        let pathBytes: Int = pathAndQuery.utf8.count
        // "<METHOD> <PATH> HTTP/1.1\r\n" (+11) + headers + "\r\n" (+2)
        let requestLineBytes: Int = methodBytes + pathBytes + 13
        let headerAndLineBytes: Int = max(0, requestLineBytes + headerBytes)
        let safeBodyBytes: Int = max(0, bodyBytes)
        let h = UInt64(headerAndLineBytes)
        let b = UInt64(safeBodyBytes)
        let (total, overflow) = h.addingReportingOverflow(b)
        return (headerBytes: h, bodyBytes: b, totalBytes: overflow ? UInt64.max : total)
    }

    /// Computes estimated HTTP request line + header + body TX bytes (`txAccountingBasis = "estimated_headers_measured_body"`).
    public static func estimateHttpRequestTxBytes(for request: URLRequest) -> UInt64 {
        estimateHttpRequestTxBreakdown(for: request).totalBytes
    }

    internal func setHardLockedFromPolicySync(_ locked: Bool) {
        applyHardLockTransition(locked, syncSharedPolicy: false)
    }

    /// Synchronously flips `hardLocked`. When `locked == true`, atomically cancels all active tasks,
    /// closes in-flight `.part` model download streams (preserving `.part` bytes for later Range resume),
    /// and invokes `cancelActiveOperation()` on the bound native handle.
    public func setHardLocked(_ locked: Bool) {
        applyHardLockTransition(locked, syncSharedPolicy: self === Self.shared)
    }

    private func applyHardLockTransition(_ locked: Bool, syncSharedPolicy: Bool) {
        var tasksToCancel: [URLSessionTask] = []
        var downloadsToPause: [DownloadTaskContext] = []
        var clientToCancel: (any SelfwareSubstrateManaging)?
        var changed = false

        stateLock.lock()
        if hardLocked != locked {
            changed = true
        }
        hardLocked = locked
        if locked {
            clientToCancel = nativeClientBox
            tasksToCancel = Array(activeTasks.values)
            for (_, ctx) in meshContextsByTaskId {
                ctx.cancelledByHardLock = true
            }
            for (_, ctx) in downloadContextsByTaskId {
                ctx.cancelledByHardLock = true
                downloadsToPause.append(ctx)
            }
            cancelledTasks += UInt64(tasksToCancel.count)
        }
        stateLock.unlock()

        if locked {
            _ = clientToCancel?.cancelActiveOperation()
            for dl in downloadsToPause {
                dl.closePreservingPartFile(error: .cancelledByHardLock)
            }
            for task in tasksToCancel {
                task.cancel()
            }
            if changed || !tasksToCancel.isEmpty {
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

        if syncSharedPolicy {
            if locked {
                if !AirGapTransferPolicyController.shared.airGapHardLocked {
                    _ = AirGapTransferPolicyController.shared.engageAirGapHardLockImmediate()
                }
            } else {
                AirGapTransferPolicyController.shared.syncUnlockFromSharedNetworkController()
            }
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

    /// Canonicalizes an IPv4 or IPv6 numeric literal (normalizing IPv4-mapped IPv6 `::ffff:a.b.c.d` to `a.b.c.d`).
    public static func canonicalizeIpAddress(_ raw: String) -> String? {
        let unbracketed = stripIpv6Brackets(raw.trimmingCharacters(in: .whitespacesAndNewlines))
        let withoutZone = unbracketed.split(separator: "%", maxSplits: 1, omittingEmptySubsequences: false).first.map(String.init) ?? unbracketed
        guard !withoutZone.isEmpty else { return nil }

        var v4 = Darwin.in_addr()
        if withoutZone.withCString({ Darwin.inet_pton(AF_INET, $0, &v4) }) == 1 {
            var buf = [CChar](repeating: 0, count: Int(INET_ADDRSTRLEN))
            guard Darwin.inet_ntop(AF_INET, &v4, &buf, socklen_t(INET_ADDRSTRLEN)) != nil else {
                return nil
            }
            return String(cString: buf).lowercased()
        }

        var v6 = Darwin.in6_addr()
        if withoutZone.withCString({ Darwin.inet_pton(AF_INET6, $0, &v6) }) == 1 {
            let bytes: [UInt8] = withUnsafeBytes(of: &v6) { Array($0) }
            if bytes.count == 16 && bytes[0..<10].allSatisfy({ $0 == 0 }) && bytes[10] == 0xFF && bytes[11] == 0xFF {
                return "\(bytes[12]).\(bytes[13]).\(bytes[14]).\(bytes[15])"
            }
            var buf = [CChar](repeating: 0, count: Int(INET6_ADDRSTRLEN))
            guard Darwin.inet_ntop(AF_INET6, &v6, &buf, socklen_t(INET6_ADDRSTRLEN)) != nil else {
                return nil
            }
            return String(cString: buf).lowercased()
        }
        return nil
    }

    /// Extracts a deterministic leaf peer certificate subject + SPKI/cert SHA-256 summary from an evaluated `SecTrust`.
    public static func summarizeTlsPeerTrust(_ serverTrust: SecTrust) -> String? {
        guard let chain = SecTrustCopyCertificateChain(serverTrust) as? [SecCertificate],
              let leaf = chain.first
        else {
            return nil
        }
        let subject = (SecCertificateCopySubjectSummary(leaf) as String?) ?? "unknown"
        if let pubKey = SecCertificateCopyKey(leaf),
           let keyData = SecKeyCopyExternalRepresentation(pubKey, nil) as Data?
        {
            let spkiSha = SHA256.hash(data: keyData).map { String(format: "%02x", $0) }.joined()
            return "subject=\(subject);pubkey_sha256=\(spkiSha)"
        }
        let certData = SecCertificateCopyData(leaf) as Data
        let certSha = SHA256.hash(data: certData).map { String(format: "%02x", $0) }.joined()
        return "subject=\(subject);cert_sha256=\(certSha)"
    }

    /// Validates an OS-reported connected peer `remoteAddress` from `URLSessionTaskTransactionMetrics` (`P1 #5` & `P1 #8`).
    /// - Custom `URLProtocol` test mocks report `isRealSocketTransaction == false` and `remoteAddress == nil`, returning `.success(nil)`.
    /// - Real TCP/TLS socket transactions require a non-empty `remoteAddress` inside the boundary AND matching `authorizedCanonicalIps`.
    public static func validateConnectedPeerIp(
        remoteAddress: String?,
        isRealSocketTransaction: Bool,
        authorizedCanonicalIps: Set<String>,
        requireMeshBoundary: Bool,
        host: String
    ) -> Result<String?, AirGapNetworkError> {
        let trimmed = remoteAddress?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if trimmed.isEmpty {
            if isRealSocketTransaction {
                return .failure(.disallowedResolvedIp(host: host, ip: "missing_remote_address"))
            }
            return .success(nil)
        }
        guard let canonical = canonicalizeIpAddress(trimmed) else {
            return .failure(.disallowedResolvedIp(host: host, ip: trimmed))
        }
        if requireMeshBoundary {
            guard isAllowedMeshIp(canonical) else {
                return .failure(.disallowedResolvedIp(host: host, ip: canonical))
            }
        } else {
            guard HuggingFaceRedirectValidator.isGloballyRoutablePublicIp(canonical) else {
                return .failure(.disallowedResolvedIp(host: host, ip: canonical))
            }
        }
        if !authorizedCanonicalIps.isEmpty && !authorizedCanonicalIps.contains(canonical) {
            return .failure(.disallowedResolvedIp(host: host, ip: canonical))
        }
        return .success(canonical)
    }

    /// Validates URL authority, resolves via `dnsResolver`, and verifies EVERY resolved IP passes `isAllowedMeshIp`.
    /// - For cleartext `http://`, rewrites `pinnedUrl` to the verified literal IP with `Host` header preserved.
    /// - For TLS `https://`, NEVER rewrites `https://<hostname>/...` `URL.host` to a raw IP literal (`P1 #5`),
    ///   preserving canonical hostname in `pinnedUrl` for proper TLS SNI and X.509 `ServerTrust` hostname verification!
    public func resolveAndPinMeshUrl(_ url: URL) throws -> (pinnedUrl: URL, hostHeader: String, resolvedIp: String) {
        let full = try resolveAndPinMeshUrlWithAuthorizedIps(url)
        return (pinnedUrl: full.pinnedUrl, hostHeader: full.hostHeader, resolvedIp: full.resolvedIp)
    }

    private func resolveAndPinMeshUrlWithAuthorizedIps(
        _ url: URL
    ) throws -> (pinnedUrl: URL, hostHeader: String, resolvedIp: String, authorizedCanonicalIps: Set<String>) {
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

        let isDirectIpHost = Self.isAllowedMeshIp(cleanHost)
        let resolvedIps: [String]
        if isDirectIpHost {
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
        var canonicalSet: Set<String> = []
        for ip in resolvedIps {
            guard Self.isAllowedMeshIp(ip), let canonical = Self.canonicalizeIpAddress(ip) else {
                throw AirGapNetworkError.disallowedResolvedIp(host: cleanHost, ip: ip)
            }
            canonicalSet.insert(canonical)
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
            return (
                pinnedUrl: httpsUrl,
                hostHeader: hostHeader,
                resolvedIp: cleanIpNoZone,
                authorizedCanonicalIps: canonicalSet
            )
        }

        var pinned = components
        pinned.percentEncodedHost = cleanIpNoZone.contains(":") ? "[\(cleanIpNoZone)]" : cleanIpNoZone
        guard let pinnedUrl = pinned.url else {
            throw AirGapNetworkError.invalidUrl(url.absoluteString)
        }
        return (
            pinnedUrl: pinnedUrl,
            hostHeader: hostHeader,
            resolvedIp: cleanIpNoZone,
            authorizedCanonicalIps: canonicalSet
        )
    }

    // MARK: - Mesh Request Execution (<= 1 MiB Cap, 0 Redirects, Single-Source Accounting)

    public func performMeshRequest(
        url: URL,
        method: String,
        headers: [String: String] = [:],
        body: Data? = nil,
        purpose: String,
        maxResponseBytes: Int = AirGapNetworkController.maxMeshResponseBytes,
        recordOutcomeOnCompletion: Bool = true
    ) async throws -> AirGapHttpResponse {
        let locked = withStateLock { hardLocked }
        if locked {
            recordBlocked(purpose: purpose, url: url.absoluteString, method: method, reason: "air_gap_hard_locked", hardLocked: true)
            throw AirGapNetworkError.hardLockEngaged
        }
        if self === Self.shared,
           !AirGapTransferPolicyController.shared.canAuthorize(purpose: .sovereignLanControl, url: url)
        {
            let policyLocked = AirGapTransferPolicyController.shared.airGapHardLocked
            let reason = policyLocked ? "air_gap_hard_locked" : "lan_control_window_locked"
            recordBlocked(purpose: purpose, url: url.absoluteString, method: method, reason: reason, hardLocked: policyLocked)
            throw AirGapNetworkError.hardLockEngaged
        }

        let pinned: (pinnedUrl: URL, hostHeader: String, resolvedIp: String, authorizedCanonicalIps: Set<String>)
        do {
            pinned = try resolveAndPinMeshUrlWithAuthorizedIps(url)
        } catch {
            recordBlocked(purpose: purpose, url: url.absoluteString, method: method, reason: error.localizedDescription, hardLocked: false)
            throw error
        }

        var request = URLRequest(url: pinned.pinnedUrl)
        request.httpMethod = method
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

        let txBreakdown = Self.estimateHttpRequestTxBreakdown(for: request)
        let isHttpsScheme = (url.scheme?.lowercased() == "https")
        let originalHost = url.host.map { Self.stripIpv6Brackets($0).lowercased() } ?? pinned.resolvedIp
        let expectedTlsHost: String? = isHttpsScheme ? originalHost : nil

        if usesIpPinnedHttpsProtocol {
            let port: UInt16 = {
                if let p = url.port, p > 0, p <= 65535 {
                    return UInt16(p)
                }
                return isHttpsScheme ? 443 : 80
            }()
            SovereignIpPinnedHttpsURLProtocol.pin(
                &request,
                validatedIp: pinned.resolvedIp,
                authorizedCanonicalIps: pinned.authorizedCanonicalIps,
                originalHostname: originalHost,
                port: port,
                useTls: isHttpsScheme,
                requireMeshBoundary: true,
                allowRedirects: false,
                enforceGlobalHardLock: self === Self.shared,
                isHardLockedCheck: { [weak self] in self?.isHardLocked ?? true }
            )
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
            let trackingId = nextTrackingId
            nextTrackingId += 1
            activeTasks[trackingId] = task
            let ctx = MeshDataTaskContext(
                trackingId: trackingId,
                purpose: purpose,
                originalUrl: url.absoluteString,
                expectedTlsHost: expectedTlsHost,
                resolvedIp: pinned.resolvedIp,
                authorizedCanonicalIps: pinned.authorizedCanonicalIps,
                method: method,
                txBytes: txBreakdown.totalBytes,
                estimatedHeaderTxBytes: txBreakdown.headerBytes,
                measuredBodyTxBytes: txBreakdown.bodyBytes,
                maxBytes: max(1, min(maxResponseBytes, Self.maxMeshResponseBytes)),
                recordOutcomeOnCompletion: recordOutcomeOnCompletion,
                continuation: cont
            )
            meshContextsByTaskId[task.taskIdentifier] = ctx
            stateLock.unlock()

            task.resume()
        }
    }

    // MARK: - Pinned GGUF Model Downloads (<= 3 Validated HF HTTPS Redirects, Byte-Range Resumable Streaming)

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

    public static func sanitizeModelIdForPartFilename(_ modelId: String) -> String {
        let trimmed = modelId.trimmingCharacters(in: .whitespacesAndNewlines)
        let safe = trimmed.map { ch -> Character in
            if ch.isLetter || ch.isNumber || ch == "-" || ch == "_" || ch == "." {
                return ch
            }
            return "_"
        }
        let joined = String(safe).replacingOccurrences(of: "..", with: "_")
        return joined.isEmpty ? "model" : joined
    }

    public static func deterministicPartFileURL(
        for modelId: String,
        in directory: URL = FileManager.default.temporaryDirectory
    ) -> URL {
        let safeId = sanitizeModelIdForPartFilename(modelId)
        return directory.appendingPathComponent("sw-stream-\(safeId).gguf.part", isDirectory: false)
    }

    /// Parses `"bytes <start>-<end>/<total|*>"` from an HTTP `206` `Content-Range` response header (`P1 #9e`).
    public static func parseHttpContentRange(
        _ rawHeaderValue: String
    ) -> (start: UInt64, end: UInt64, total: UInt64?)? {
        let trimmed = rawHeaderValue.trimmingCharacters(in: .whitespacesAndNewlines)
        let parts = trimmed.split(separator: " ", maxSplits: 1, omittingEmptySubsequences: true)
        guard parts.count == 2, parts[0].lowercased() == "bytes" else {
            return nil
        }
        let spec = parts[1].trimmingCharacters(in: .whitespacesAndNewlines)
        let slashParts = spec.split(separator: "/", maxSplits: 1, omittingEmptySubsequences: false)
        guard slashParts.count == 2 else { return nil }
        let rangePart = slashParts[0]
        let totalPart = slashParts[1]
        let dashParts = rangePart.split(separator: "-", maxSplits: 1, omittingEmptySubsequences: false)
        guard dashParts.count == 2,
              let start = UInt64(dashParts[0]),
              let end = UInt64(dashParts[1]),
              start <= end
        else {
            return nil
        }
        let parsedTotal: UInt64?
        if totalPart == "*" {
            parsedTotal = nil
        } else if let total = UInt64(totalPart), total > end {
            parsedTotal = total
        } else {
            return nil
        }
        return (start: start, end: end, total: parsedTotal)
    }

    private static func openResumablePartFileDescriptor(
        at partURL: URL,
        expectedSizeBytes: UInt64?
    ) throws -> (fd: Int32, existingBytes: UInt64, metadata: ResumablePartMetadata?) {
        let parentDir = partURL.deletingLastPathComponent()
        if !isSystemTemporaryRootDirectory(parentDir) {
            _ = try SelfwareKeychainVaultKey.ensureBackupExcludedDirectory(at: parentDir)
        } else if !FileManager.default.fileExists(atPath: parentDir.path) {
            try FileManager.default.createDirectory(at: parentDir, withIntermediateDirectories: true)
        }

        var parentSt = Darwin.stat()
        guard parentDir.path.withCString({ Darwin.lstat($0, &parentSt) }) == 0,
              (parentSt.st_mode & S_IFMT) == S_IFDIR
        else {
            throw AirGapNetworkError.transportFailed("Refusing model download into symlinked or missing directory.")
        }

        var existingSt = Darwin.stat()
        if partURL.path.withCString({ Darwin.lstat($0, &existingSt) }) == 0 {
            guard (existingSt.st_mode & S_IFMT) == S_IFREG, existingSt.st_nlink == 1 else {
                throw AirGapNetworkError.transportFailed("Refusing symlink, hardlink, or non-regular .part path (\(partURL.lastPathComponent)).")
            }
        }

        let fd = partURL.path.withCString { cPath in
            Darwin.open(cPath, O_CREAT | O_RDWR | O_NOFOLLOW | O_CLOEXEC, mode_t(0o600))
        }
        guard fd >= 0 else {
            let reason = String(cString: Darwin.strerror(Darwin.errno))
            throw AirGapNetworkError.transportFailed("Unable to open streaming .part file: \(reason)")
        }

        do {
            try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: partURL.path)
            _ = try SelfwareKeychainVaultKey.applyAndMeasureBackupExclusion(at: partURL)
        } catch {
            _ = Darwin.close(fd)
            throw error
        }

        var openedSt = Darwin.stat()
        guard Darwin.fstat(fd, &openedSt) == 0,
              (openedSt.st_mode & S_IFMT) == S_IFREG,
              openedSt.st_nlink == 1
        else {
            _ = Darwin.close(fd)
            throw AirGapNetworkError.transportFailed("Opened .part file failed regular single-link verification.")
        }

        var existingBytes: UInt64 = openedSt.st_size > 0 ? UInt64(openedSt.st_size) : 0
        var loadedMeta = existingBytes > 0 ? loadPartMetadata(for: partURL) : nil
        if existingBytes == 0 {
            unlinkPartMetadata(for: partURL)
        } else if let expected = expectedSizeBytes, expected > 0 {
            let metaSizeMismatch: Bool = {
                guard let metaTotal = loadedMeta?.expectedTotalBytes, metaTotal > 0 else {
                    return false
                }
                return metaTotal != expected
            }()
            if existingBytes > expected || metaSizeMismatch {
                // Oversized or size-rotated stale .part cannot be valid; truncate to 0 and clear sidecar metadata.
                _ = Darwin.ftruncate(fd, 0)
                _ = Darwin.lseek(fd, 0, SEEK_SET)
                unlinkPartMetadata(for: partURL)
                existingBytes = 0
                loadedMeta = nil
            }
        }
        if existingBytes > 0 {
            guard Darwin.lseek(fd, off_t(existingBytes), SEEK_SET) == off_t(existingBytes) else {
                let reason = String(cString: Darwin.strerror(Darwin.errno))
                _ = Darwin.close(fd)
                throw AirGapNetworkError.transportFailed("Unable to seek existing .part file: \(reason)")
            }
        }
        return (fd: fd, existingBytes: existingBytes, metadata: loadedMeta)
    }

    @discardableResult
    public func startModelDownload(
        modelId: String,
        url: URL,
        expectedSizeBytes: UInt64? = nil,
        expectedSha256: String? = nil,
        partFileURL: URL? = nil,
        resumeData: Data? = nil,
        beforeResume: ((URLSessionTask) -> Bool)? = nil,
        callbacks: DownloadCallbacks
    ) throws -> URLSessionTask {
        _ = resumeData
        stateLock.lock()
        let locked = hardLocked
        stateLock.unlock()
        if locked {
            recordBlocked(purpose: "verified_model_download", url: url.absoluteString, method: "GET", reason: "air_gap_hard_locked", hardLocked: true)
            throw AirGapNetworkError.hardLockEngaged
        }
        if self === Self.shared {
            let hasPin = !(expectedSha256?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ?? true)
                || ((expectedSizeBytes ?? 0) > 0)
            if !AirGapTransferPolicyController.shared.canAuthorize(
                purpose: .verifiedModelDownload,
                url: url,
                expectedSha256Pinned: hasPin
            ) {
                let globalHardLocked = AirGapTransferPolicyController.shared.airGapHardLocked
                let reason = globalHardLocked ? "air_gap_hard_locked" : "transfer_window_locked"
                recordBlocked(
                    purpose: "verified_model_download",
                    url: url.absoluteString,
                    method: "GET",
                    reason: reason,
                    hardLocked: globalHardLocked
                )
                throw globalHardLocked
                    ? AirGapNetworkError.hardLockEngaged
                    : AirGapNetworkError.transportFailed("Blocked by Air-Gap Transfer Policy (\(reason)).")
            }
        }
        guard Self.isAllowedModelDownloadUrl(url), let initialHost = url.host?.lowercased() else {
            recordBlocked(purpose: "verified_model_download", url: url.absoluteString, method: "GET", reason: "unpinned_model_download_url", hardLocked: false)
            throw AirGapNetworkError.unpinnedDownloadUrl(url.absoluteString)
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

        let cleanExpectedSize = (expectedSizeBytes ?? 0) > 0 ? expectedSizeBytes : nil
        let targetPartURL = partFileURL ?? Self.deterministicPartFileURL(for: modelId)
        let openedPart: (fd: Int32, existingBytes: UInt64, metadata: ResumablePartMetadata?)
        do {
            openedPart = try Self.openResumablePartFileDescriptor(
                at: targetPartURL,
                expectedSizeBytes: cleanExpectedSize
            )
        } catch {
            recordBlocked(purpose: "verified_model_download", url: url.absoluteString, method: "GET", reason: error.localizedDescription, hardLocked: false)
            throw error
        }

        // Preserve canonical HTTPS URL.host for TLS SNI + X.509 ServerTrust verification,
        // attach Range + If-Range validator when resuming existing .part bytes (`P1 #7`), and pin Hop 0 IP.
        var request = URLRequest(url: url)
        request.httpMethod = "GET"
        request.httpShouldHandleCookies = false
        let ifRangeValidator = openedPart.existingBytes > 0 ? Self.computeIfRangeValidator(from: openedPart.metadata) : nil
        if openedPart.existingBytes > 0 {
            request.setValue("bytes=\(openedPart.existingBytes)-", forHTTPHeaderField: "Range")
            if let ifRangeValidator {
                request.setValue(ifRangeValidator, forHTTPHeaderField: "If-Range")
            }
        }
        let initialTxBreakdown = Self.estimateHttpRequestTxBreakdown(for: request)
        let hop0CanonicalIps = Set(hop0Ips.compactMap { Self.canonicalizeIpAddress($0) })
        if usesIpPinnedHttpsProtocol, let hop0Ip = hop0Ips.first {
            SovereignIpPinnedHttpsURLProtocol.pin(
                &request,
                validatedIp: hop0Ip,
                authorizedCanonicalIps: hop0CanonicalIps,
                originalHostname: initialHost,
                port: 443,
                useTls: true,
                requireMeshBoundary: false,
                allowRedirects: true,
                enforceGlobalHardLock: self === Self.shared,
                isHardLockedCheck: { [weak self] in self?.isHardLocked ?? true }
            )
        }

        let task = session.dataTask(with: request)
        task.taskDescription = modelId

        if let beforeResume, !beforeResume(task) {
            _ = Darwin.close(openedPart.fd)
            task.cancel()
            let globalHardLocked = (self === Self.shared)
                ? AirGapTransferPolicyController.shared.airGapHardLocked
                : isHardLocked
            let reason = globalHardLocked ? "air_gap_hard_locked" : "transfer_window_locked"
            recordBlocked(
                purpose: "verified_model_download",
                url: url.absoluteString,
                method: "GET",
                reason: reason,
                hardLocked: globalHardLocked
            )
            throw globalHardLocked
                ? AirGapNetworkError.hardLockEngaged
                : AirGapNetworkError.transportFailed("Model download task registration rejected (\(reason)).")
        }

        stateLock.lock()
        if hardLocked {
            blockedRequests += 1
            stateLock.unlock()
            _ = Darwin.close(openedPart.fd)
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
            allowedCanonicalIpsByHost: [initialHost: hop0CanonicalIps],
            expectedSizeBytes: cleanExpectedSize,
            expectedSha256: expectedSha256,
            partFileURL: targetPartURL,
            fileDescriptor: openedPart.fd,
            initialExistingBytes: openedPart.existingBytes,
            initialPartMetadata: openedPart.metadata,
            ifRangeValidator: ifRangeValidator,
            initialTxBytes: initialTxBreakdown.totalBytes,
            recordedTxBytes: initialTxBreakdown.totalBytes,
            callbacks: callbacks
        )
        stateLock.unlock()

        // P1 #6: Persist model-download HTTP GET + Range header TX immediately into PrivacyLedger
        emitOutcome(
            NetworkSocketOutcome(
                purpose: "verified_model_download",
                url: url.absoluteString,
                resolvedIp: hop0Ips.first,
                method: "GET",
                txBytes: initialTxBreakdown.totalBytes,
                estimatedHeaderTxBytes: initialTxBreakdown.headerBytes,
                measuredBodyTxBytes: initialTxBreakdown.bodyBytes,
                rxBytes: 0,
                txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                blocked: false,
                hardLocked: false,
                unlockVerifiedDownloadWindow: true
            )
        )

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
                txAccountingBasis: NetworkSocketOutcome.blockedPreConnectBasis,
                blocked: true,
                blockReason: reason,
                hardLocked: hardLocked
            )
        )
    }

    @discardableResult
    public func emitOutcomeChecked(_ outcome: NetworkSocketOutcome) throws -> PrivacyLedger? {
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

        do {
            let ledger = try client?.recordNetworkOutcome(outcome)
            if let ledger, ledger.ledgerDegraded || ledger.isFailClosedBlocked {
                client?.markPrivacyLedgerDegraded(true)
            }
            sink?(outcome)
            return ledger
        } catch {
            client?.markPrivacyLedgerDegraded(true)
            sink?(outcome)
            throw error
        }
    }

    public func emitOutcome(_ outcome: NetworkSocketOutcome) {
        do {
            _ = try emitOutcomeChecked(outcome)
        } catch {
            stateLock.lock()
            let client = nativeClientBox
            stateLock.unlock()
            client?.markPrivacyLedgerDegraded(true)
        }
    }
}

extension AirGapNetworkController: URLSessionDataDelegate {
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
        let meshExpectedHost = meshContextsByTaskId[task.taskIdentifier]?.expectedTlsHost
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

        if dlExpectedHost != nil && !HuggingFaceRedirectValidator.isAllowedHuggingFaceHost(canonicalHost) {
            completionHandler(.cancelAuthenticationChallenge, nil)
            return
        }

        let sslPolicy = SecPolicyCreateSSL(true, canonicalHost as CFString)
        SecTrustSetPolicies(serverTrust, sslPolicy)
        var trustErr: CFError?
        if SecTrustEvaluateWithError(serverTrust, &trustErr) {
            let certSummary = Self.summarizeTlsPeerTrust(serverTrust)
            stateLock.lock()
            meshContextsByTaskId[task.taskIdentifier]?.tlsPeerCertificateSummary = certSummary
            downloadContextsByTaskId[task.taskIdentifier]?.tlsPeerCertificateSummary = certSummary
            stateLock.unlock()
            completionHandler(.useCredential, URLCredential(trust: serverTrust))
        } else {
            completionHandler(.cancelAuthenticationChallenge, nil)
        }
    }

    public func urlSession(
        _ session: URLSession,
        task: URLSessionTask,
        didFinishCollecting metrics: URLSessionTaskMetrics
    ) {
        stateLock.lock()
        let meshCtx = meshContextsByTaskId[task.taskIdentifier]
        let dlCtx = downloadContextsByTaskId[task.taskIdentifier]
        stateLock.unlock()

        for tx in metrics.transactionMetrics where tx.resourceFetchType == .networkLoad {
            let isRealSocket = (tx.remoteAddress != nil)
                || (tx.connectEndDate != nil)
                || (tx.localAddress != nil)
                || (tx.remotePort != nil)
            if let meshCtx {
                let host = tx.request.url?.host?.lowercased() ?? meshCtx.expectedTlsHost ?? meshCtx.originalUrl
                switch Self.validateConnectedPeerIp(
                    remoteAddress: tx.remoteAddress,
                    isRealSocketTransaction: isRealSocket,
                    authorizedCanonicalIps: meshCtx.authorizedCanonicalIps,
                    requireMeshBoundary: true,
                    host: host
                ) {
                case .success(let measured):
                    if let measured {
                        stateLock.lock()
                        meshCtx.measuredRemoteIp = measured
                        stateLock.unlock()
                    }
                case .failure(let err):
                    stateLock.lock()
                    if meshCtx.peerIpViolation == nil {
                        meshCtx.peerIpViolation = err
                        blockedRequests += 1
                    }
                    stateLock.unlock()
                }
            } else if let dlCtx {
                stateLock.lock()
                let txHost = (tx.request.url?.host ?? dlCtx.currentHost).trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                let allowedForHost = dlCtx.allowedCanonicalIpsByHost[txHost] ?? Set()
                stateLock.unlock()
                switch Self.validateConnectedPeerIp(
                    remoteAddress: tx.remoteAddress,
                    isRealSocketTransaction: isRealSocket,
                    authorizedCanonicalIps: allowedForHost,
                    requireMeshBoundary: false,
                    host: txHost
                ) {
                case .success(let measured):
                    if let measured {
                        stateLock.lock()
                        dlCtx.measuredRemoteIp = measured
                        stateLock.unlock()
                    }
                case .failure(let err):
                    stateLock.lock()
                    blockedRequests += 1
                    stateLock.unlock()
                    dlCtx.abortAndUnlinkPartFile(error: err)
                }
            }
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
                var nextHopRequest = validated.sanitizedRequest
                if dlCtx.initialExistingBytes > 0 {
                    if nextHopRequest.value(forHTTPHeaderField: "Range") == nil {
                        nextHopRequest.setValue("bytes=\(dlCtx.initialExistingBytes)-", forHTTPHeaderField: "Range")
                    }
                    if let ifRange = dlCtx.ifRangeValidator,
                       nextHopRequest.value(forHTTPHeaderField: "If-Range") == nil
                    {
                        nextHopRequest.setValue(ifRange, forHTTPHeaderField: "If-Range")
                    }
                }
                let hopTxBreakdown = Self.estimateHttpRequestTxBreakdown(for: nextHopRequest)
                stateLock.lock()
                if hardLocked || dlCtx.cancelledByHardLock {
                    dlCtx.cancelledByHardLock = true
                    stateLock.unlock()
                    dlCtx.closePreservingPartFile(error: .cancelledByHardLock)
                    completionHandler(nil)
                    return
                }
                dlCtx.redirectCount = validated.nextHopCount
                let nextHost = nextHopRequest.url?.host?.lowercased() ?? dlCtx.currentHost
                dlCtx.currentHost = nextHost
                dlCtx.resolvedIp = validated.resolvedIps.first ?? dlCtx.resolvedIp
                let hopCanonicalIps = Set(validated.resolvedIps.compactMap { Self.canonicalizeIpAddress($0) })
                dlCtx.allowedCanonicalIpsByHost[nextHost, default: []].formUnion(hopCanonicalIps)
                dlCtx.txBytes += hopTxBreakdown.totalBytes
                dlCtx.recordedTxBytes += hopTxBreakdown.totalBytes
                let catalogUrl = dlCtx.url
                let hopIp = validated.resolvedIps.first
                stateLock.unlock()

                if usesIpPinnedHttpsProtocol, let hopIp {
                    SovereignIpPinnedHttpsURLProtocol.pin(
                        &nextHopRequest,
                        validatedIp: hopIp,
                        authorizedCanonicalIps: hopCanonicalIps,
                        originalHostname: nextHost,
                        port: 443,
                        useTls: true,
                        requireMeshBoundary: false,
                        allowRedirects: true,
                        enforceGlobalHardLock: self === Self.shared,
                        isHardLockedCheck: { [weak self] in self?.isHardLocked ?? true }
                    )
                }

                emitOutcome(
                    NetworkSocketOutcome(
                        purpose: "verified_model_download",
                        url: catalogUrl,
                        resolvedIp: hopIp,
                        method: "GET",
                        txBytes: hopTxBreakdown.totalBytes,
                        estimatedHeaderTxBytes: hopTxBreakdown.headerBytes,
                        measuredBodyTxBytes: hopTxBreakdown.bodyBytes,
                        rxBytes: 0,
                        txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                        blocked: false,
                        hardLocked: false,
                        unlockVerifiedDownloadWindow: true
                    )
                )
                completionHandler(nextHopRequest)
            } catch let netErr as AirGapNetworkError {
                stateLock.lock()
                blockedRequests += 1
                if case .cancelledByHardLock = netErr {
                    dlCtx.cancelledByHardLock = true
                } else if case .redirectBlocked(let code) = netErr {
                    dlCtx.redirectBlockedCode = code
                }
                stateLock.unlock()
                if case .cancelledByHardLock = netErr {
                    dlCtx.closePreservingPartFile(error: netErr)
                } else {
                    dlCtx.abortAndUnlinkPartFile(error: netErr)
                }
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
                if let pinnedIp = http.value(forHTTPHeaderField: SovereignIpPinnedHttpsURLProtocol.pinnedIpResponseHeader),
                   let canonical = Self.canonicalizeIpAddress(pinnedIp)
                {
                    ctx.measuredRemoteIp = canonical
                }
                if let tlsSummary = http.value(forHTTPHeaderField: SovereignIpPinnedHttpsURLProtocol.tlsPeerSummaryResponseHeader),
                   !tlsSummary.isEmpty
                {
                    ctx.tlsPeerCertificateSummary = tlsSummary
                }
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
                dl.closePreservingPartFile(error: .cancelledByHardLock)
                completionHandler(.cancel)
                return
            }
            let contentLength = response.expectedContentLength
            dl.expectedResponseBytes = contentLength

            if let http = response as? HTTPURLResponse {
                dl.httpResponse = http
                if let pinnedIp = http.value(forHTTPHeaderField: SovereignIpPinnedHttpsURLProtocol.pinnedIpResponseHeader),
                   let canonical = Self.canonicalizeIpAddress(pinnedIp)
                {
                    dl.measuredRemoteIp = canonical
                }
                if let tlsSummary = http.value(forHTTPHeaderField: SovereignIpPinnedHttpsURLProtocol.tlsPeerSummaryResponseHeader),
                   !tlsSummary.isEmpty
                {
                    dl.tlsPeerCertificateSummary = tlsSummary
                }

                if (300..<400).contains(http.statusCode) {
                    let err = dl.failureOverride ?? .redirectBlocked(statusCode: http.statusCode)
                    dl.redirectBlockedCode = http.statusCode
                    dl.abortAndUnlinkPartFile(error: err)
                    completionHandler(.cancel)
                    return
                }

                // HTTP 416 Range Not Satisfiable (`P1 #7` & `P1 #9e`):
                // If existing `.part` size & SHA-256 already match expected artifact, unlink `.part.meta.json` and promote cleanly;
                // otherwise truncate `.part` to 0 bytes, unlink `.part.meta.json`, and fail cleanly so the next attempt restarts from 0.
                if http.statusCode == 416 {
                    Self.unlinkPartMetadata(for: dl.partFileURL)
                    if dl.initialExistingBytes > 0 && dl.verifyExistingPartMatchesExpectedArtifact() {
                        dl.promotedFrom416AlreadyComplete = true
                        dl.closePreservingPartFile()
                        completionHandler(.cancel)
                        return
                    }
                    try? dl.truncateAndResetToZero()
                    dl.closePreservingPartFile(
                        error: .transportFailed("HTTP 416 Range Not Satisfiable; reset .part to 0 bytes for clean restart.")
                    )
                    completionHandler(.cancel)
                    return
                }

                let responseEtag = http.value(forHTTPHeaderField: "ETag")?.trimmingCharacters(in: .whitespacesAndNewlines)
                let cleanResponseEtag = (responseEtag?.isEmpty == false) ? responseEtag : nil
                let responseLastMod = http.value(forHTTPHeaderField: "Last-Modified")?.trimmingCharacters(in: .whitespacesAndNewlines)
                let cleanResponseLastMod = (responseLastMod?.isEmpty == false) ? responseLastMod : nil

                // HTTP 206 Partial Content (`P1 #7` & `P1 #9e`):
                // Validate strong ETag / Last-Modified rotation against `<model>.part.meta.json`, require matching
                // `Content-Range: bytes <existingBytes>-<end>/<total>`, persist updated `.part.meta.json`, and append from `existingBytes`.
                if http.statusCode == 206 {
                    if let prevMeta = dl.initialPartMetadata {
                        if let prevEtag = prevMeta.etag, Self.isStrongHttpETag(prevEtag) {
                            if let curEtag = cleanResponseEtag {
                                if !Self.isStrongHttpETag(curEtag) || curEtag != prevEtag {
                                    try? dl.truncateAndResetToZero()
                                    Self.unlinkPartMetadata(for: dl.partFileURL)
                                    dl.closePreservingPartFile(
                                        error: .transportFailed(
                                            "HTTP 206 strong ETag rotated from \(prevEtag) to \(curEtag); reset .part to 0 bytes for clean restart."
                                        )
                                    )
                                    completionHandler(.cancel)
                                    return
                                }
                            }
                        } else if let prevLm = prevMeta.lastModified, !prevLm.isEmpty,
                                  let curLm = cleanResponseLastMod, curLm != prevLm
                        {
                            try? dl.truncateAndResetToZero()
                            Self.unlinkPartMetadata(for: dl.partFileURL)
                            dl.closePreservingPartFile(
                                error: .transportFailed(
                                    "HTTP 206 Last-Modified rotated from '\(prevLm)' to '\(curLm)'; reset .part to 0 bytes for clean restart."
                                )
                            )
                            completionHandler(.cancel)
                            return
                        }
                    }

                    guard dl.initialExistingBytes > 0,
                          let rawRange = http.value(forHTTPHeaderField: "Content-Range"),
                          let parsedRange = Self.parseHttpContentRange(rawRange),
                          parsedRange.start == dl.initialExistingBytes
                    else {
                        stateLock.lock()
                        blockedRequests += 1
                        stateLock.unlock()
                        dl.closePreservingPartFile(
                            error: .transportFailed("HTTP 206 Partial Content missing or mismatched Content-Range for offset \(dl.initialExistingBytes).")
                        )
                        completionHandler(.cancel)
                        return
                    }
                    let rangeSpan = (parsedRange.end - parsedRange.start) + 1
                    if let pinnedExpected = dl.expectedSizeBytes, pinnedExpected > 0 {
                        if let advertisedTotal = parsedRange.total, advertisedTotal != pinnedExpected {
                            stateLock.lock()
                            blockedRequests += 1
                            stateLock.unlock()
                            dl.abortAndUnlinkPartFile(
                                error: .downloadSizeMismatch(expectedBytes: pinnedExpected, actualBytes: advertisedTotal)
                            )
                            completionHandler(.cancel)
                            return
                        }
                        let expectedRemaining = pinnedExpected >= dl.initialExistingBytes
                            ? (pinnedExpected - dl.initialExistingBytes)
                            : 0
                        if rangeSpan != expectedRemaining
                            || (contentLength >= 0 && UInt64(contentLength) != expectedRemaining)
                        {
                            stateLock.lock()
                            blockedRequests += 1
                            stateLock.unlock()
                            dl.abortAndUnlinkPartFile(
                                error: .downloadSizeMismatch(
                                    expectedBytes: pinnedExpected,
                                    actualBytes: dl.initialExistingBytes + (contentLength >= 0 ? UInt64(contentLength) : rangeSpan)
                                )
                            )
                            completionHandler(.cancel)
                            return
                        }
                    }
                    do {
                        try dl.seekToResumeOffset(dl.initialExistingBytes)
                        let updatedMeta = ResumablePartMetadata(
                            url: dl.url,
                            etag: cleanResponseEtag ?? dl.initialPartMetadata?.etag,
                            lastModified: cleanResponseLastMod ?? dl.initialPartMetadata?.lastModified,
                            expectedTotalBytes: dl.expectedSizeBytes ?? parsedRange.total ?? dl.initialPartMetadata?.expectedTotalBytes
                        )
                        try Self.persistPartMetadata(updatedMeta, for: dl.partFileURL)
                        dl.initialPartMetadata = updatedMeta
                    } catch {
                        dl.closePreservingPartFile(error: .transportFailed(error.localizedDescription))
                        completionHandler(.cancel)
                        return
                    }
                    let expectedTotalForProgress: Int64 = {
                        if let pinned = dl.expectedSizeBytes, pinned > 0, pinned <= UInt64(Int64.max) {
                            return Int64(pinned)
                        }
                        if let total = parsedRange.total, total <= UInt64(Int64.max) {
                            return Int64(total)
                        }
                        return -1
                    }()
                    dl.expectedResponseBytes = expectedTotalForProgress
                    dl.callbacks.onProgress(
                        Int64(min(dl.initialExistingBytes, UInt64(Int64.max))),
                        expectedTotalForProgress
                    )
                    completionHandler(.allow)
                    return
                }

                // HTTP 200 OK (`P1 #7` & `P1 #9e`):
                // Server returned full representation from byte 0 (e.g. `If-Range` rotation or fresh download) ->
                // `ftruncate(fd, 0)`, `lseek(fd, 0, SEEK_SET)`, reset counters to 0, and persist fresh `.part.meta.json`.
                if http.statusCode == 200 {
                    do {
                        try dl.truncateAndResetToZero()
                        Self.unlinkPartMetadata(for: dl.partFileURL)
                    } catch {
                        dl.closePreservingPartFile(error: .transportFailed(error.localizedDescription))
                        completionHandler(.cancel)
                        return
                    }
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
                    let resolvedTotalBytes = dl.expectedSizeBytes
                        ?? (contentLength > 0 ? UInt64(contentLength) : nil)
                    do {
                        let freshMeta = ResumablePartMetadata(
                            url: dl.url,
                            etag: cleanResponseEtag,
                            lastModified: cleanResponseLastMod,
                            expectedTotalBytes: resolvedTotalBytes
                        )
                        try Self.persistPartMetadata(freshMeta, for: dl.partFileURL)
                        dl.initialPartMetadata = freshMeta
                    } catch {
                        dl.closePreservingPartFile(error: .transportFailed(error.localizedDescription))
                        completionHandler(.cancel)
                        return
                    }
                    completionHandler(.allow)
                    return
                }

                if !(200..<300).contains(http.statusCode) {
                    // Preserve `.part` on transient HTTP 5xx / 429 / server errors so byte-range resume can continue later.
                    dl.closePreservingPartFile(
                        error: .transportFailed("Model download failed with HTTP \(http.statusCode).")
                    )
                    completionHandler(.cancel)
                    return
                }
            }

            // Non-HTTPURLResponse fallback (e.g. URLResponse in pure mock tests): reset to 0 and validate length.
            try? dl.truncateAndResetToZero()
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
                dl.closePreservingPartFile(error: .cancelledByHardLock)
                dataTask.cancel()
                return
            }
            do {
                let totalOnDisk = try dl.appendChunk(data)
                let expectedForProgress: Int64 = {
                    if let pinned = dl.expectedSizeBytes, pinned > 0, pinned <= UInt64(Int64.max) {
                        return Int64(pinned)
                    }
                    return dl.expectedResponseBytes
                }()
                dl.callbacks.onProgress(Int64(min(totalOnDisk, UInt64(Int64.max))), expectedForProgress)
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
            let effectiveIp = m.measuredRemoteIp ?? m.resolvedIp

            if m.cancelledByHardLock || lockedNow {
                emitOutcome(
                    NetworkSocketOutcome(
                        purpose: m.purpose,
                        url: m.originalUrl,
                        resolvedIp: effectiveIp,
                        method: m.method,
                        statusCode: statusCode,
                        txBytes: m.txBytes,
                        estimatedHeaderTxBytes: m.estimatedHeaderTxBytes,
                        measuredBodyTxBytes: m.measuredBodyTxBytes,
                        rxBytes: rxBytes,
                        blocked: true,
                        blockReason: "cancelled_by_hard_lock",
                        hardLocked: true,
                        tlsPeerCertificateSummary: m.tlsPeerCertificateSummary
                    )
                )
                cont?.resume(throwing: AirGapNetworkError.cancelledByHardLock)
                return
            }

            if let violation = m.peerIpViolation {
                let reason: String
                if case .disallowedResolvedIp(let host, let ip) = violation {
                    reason = "dns_rebind_blocked_connected_peer_\(host)_\(ip)"
                } else {
                    reason = violation.localizedDescription
                }
                emitOutcome(
                    NetworkSocketOutcome(
                        purpose: m.purpose,
                        url: m.originalUrl,
                        resolvedIp: effectiveIp,
                        method: m.method,
                        statusCode: statusCode,
                        txBytes: m.txBytes,
                        estimatedHeaderTxBytes: m.estimatedHeaderTxBytes,
                        measuredBodyTxBytes: m.measuredBodyTxBytes,
                        rxBytes: rxBytes,
                        blocked: true,
                        blockReason: reason,
                        hardLocked: false,
                        tlsPeerCertificateSummary: m.tlsPeerCertificateSummary
                    )
                )
                cont?.resume(throwing: violation)
                return
            }

            if m.redirectAttempted || (statusCode.map { (300..<400).contains($0) } ?? false) {
                let code = statusCode ?? 302
                emitOutcome(
                    NetworkSocketOutcome(
                        purpose: m.purpose,
                        url: m.originalUrl,
                        resolvedIp: effectiveIp,
                        method: m.method,
                        statusCode: code,
                        txBytes: m.txBytes,
                        estimatedHeaderTxBytes: m.estimatedHeaderTxBytes,
                        measuredBodyTxBytes: m.measuredBodyTxBytes,
                        rxBytes: rxBytes,
                        blocked: true,
                        blockReason: "redirect_blocked_\(code)",
                        hardLocked: false,
                        tlsPeerCertificateSummary: m.tlsPeerCertificateSummary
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
                        resolvedIp: effectiveIp,
                        method: m.method,
                        statusCode: statusCode,
                        txBytes: m.txBytes,
                        estimatedHeaderTxBytes: m.estimatedHeaderTxBytes,
                        measuredBodyTxBytes: m.measuredBodyTxBytes,
                        rxBytes: rxBytes,
                        blocked: true,
                        blockReason: "response_exceeded_1mib_cap",
                        hardLocked: false,
                        tlsPeerCertificateSummary: m.tlsPeerCertificateSummary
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
                        resolvedIp: effectiveIp,
                        method: m.method,
                        statusCode: statusCode,
                        txBytes: m.txBytes,
                        estimatedHeaderTxBytes: m.estimatedHeaderTxBytes,
                        measuredBodyTxBytes: m.measuredBodyTxBytes,
                        rxBytes: rxBytes,
                        blocked: false,
                        blockReason: error.localizedDescription,
                        hardLocked: false,
                        tlsPeerCertificateSummary: m.tlsPeerCertificateSummary
                    )
                )
                cont?.resume(throwing: AirGapNetworkError.transportFailed(error.localizedDescription))
                return
            }

            var responseHeaders: [String: String] = [:]
            if let allHeaders = (m.httpResponse ?? (task.response as? HTTPURLResponse))?.allHeaderFields {
                for (k, v) in allHeaders {
                    let keyLower = String(describing: k).lowercased()
                    if keyLower == SovereignIpPinnedHttpsURLProtocol.pinnedIpResponseHeader
                        || keyLower == SovereignIpPinnedHttpsURLProtocol.tlsPeerSummaryResponseHeader
                    {
                        continue
                    }
                    responseHeaders[keyLower] = String(describing: v)
                }
            }
            let code = statusCode ?? 200
            if m.recordOutcomeOnCompletion {
                emitOutcome(
                    NetworkSocketOutcome(
                        purpose: m.purpose,
                        url: m.originalUrl,
                        resolvedIp: effectiveIp,
                        method: m.method,
                        statusCode: code,
                        txBytes: m.txBytes,
                        estimatedHeaderTxBytes: m.estimatedHeaderTxBytes,
                        measuredBodyTxBytes: m.measuredBodyTxBytes,
                        rxBytes: rxBytes,
                        blocked: false,
                        hardLocked: false,
                        tlsPeerCertificateSummary: m.tlsPeerCertificateSummary
                    )
                )
            }
            cont?.resume(
                returning: AirGapHttpResponse(
                    statusCode: code,
                    headers: responseHeaders,
                    body: m.buffer,
                    resolvedIp: effectiveIp,
                    txBytes: m.txBytes,
                    estimatedHeaderTxBytes: m.estimatedHeaderTxBytes,
                    measuredBodyTxBytes: m.measuredBodyTxBytes,
                    rxBytes: rxBytes,
                    tlsPeerCertificateSummary: m.tlsPeerCertificateSummary
                )
            )
        }

        if let d = dlCtx {
            let statusCode = d.httpResponse?.statusCode ?? (task.response as? HTTPURLResponse)?.statusCode
            let effectiveIp = d.measuredRemoteIp ?? d.resolvedIp
            let remainingTx = d.txBytes >= d.recordedTxBytes ? (d.txBytes - d.recordedTxBytes) : 0
            let socketRxThisAttempt = d.rxBytesThisAttempt

            if d.promotedFrom416AlreadyComplete {
                emitOutcome(
                    NetworkSocketOutcome(
                        purpose: "verified_model_download",
                        url: d.url,
                        resolvedIp: effectiveIp,
                        method: "GET",
                        statusCode: 416,
                        txBytes: remainingTx,
                        estimatedHeaderTxBytes: remainingTx,
                        measuredBodyTxBytes: 0,
                        rxBytes: 0,
                        txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                        blocked: false,
                        hardLocked: false,
                        unlockVerifiedDownloadWindow: true,
                        tlsPeerCertificateSummary: d.tlsPeerCertificateSummary
                    )
                )
                d.deliveredFile = true
                d.callbacks.onFinishedFile(d.partFileURL, d.totalDiskBytes)
                return
            }

            if d.cancelledByHardLock || lockedNow {
                d.closePreservingPartFile(error: .cancelledByHardLock)
                emitOutcome(
                    NetworkSocketOutcome(
                        purpose: "verified_model_download",
                        url: d.url,
                        resolvedIp: effectiveIp,
                        method: "GET",
                        statusCode: statusCode,
                        txBytes: remainingTx,
                        estimatedHeaderTxBytes: remainingTx,
                        measuredBodyTxBytes: 0,
                        rxBytes: socketRxThisAttempt,
                        txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                        blocked: true,
                        blockReason: "cancelled_by_hard_lock",
                        hardLocked: true,
                        unlockVerifiedDownloadWindow: true,
                        tlsPeerCertificateSummary: d.tlsPeerCertificateSummary
                    )
                )
                d.callbacks.onCompleteError(AirGapNetworkError.cancelledByHardLock, nil, true)
                return
            }

            if let overrideErr = d.failureOverride {
                let isSecurityOrIntegrityBlock: Bool
                if d.preservePartOnFailure {
                    d.closePreservingPartFile(error: overrideErr)
                    isSecurityOrIntegrityBlock = false
                } else {
                    d.abortAndUnlinkPartFile(error: overrideErr)
                    isSecurityOrIntegrityBlock = true
                }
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
                        resolvedIp: effectiveIp,
                        method: "GET",
                        statusCode: d.redirectBlockedCode ?? statusCode,
                        txBytes: remainingTx,
                        estimatedHeaderTxBytes: remainingTx,
                        measuredBodyTxBytes: 0,
                        rxBytes: socketRxThisAttempt,
                        txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                        blocked: isSecurityOrIntegrityBlock,
                        blockReason: reasonCode,
                        hardLocked: false,
                        unlockVerifiedDownloadWindow: true,
                        tlsPeerCertificateSummary: d.tlsPeerCertificateSummary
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
                        resolvedIp: effectiveIp,
                        method: "GET",
                        statusCode: statusCode,
                        txBytes: remainingTx,
                        estimatedHeaderTxBytes: remainingTx,
                        measuredBodyTxBytes: 0,
                        rxBytes: socketRxThisAttempt,
                        txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                        blocked: true,
                        blockReason: "redirect_blocked_\(statusCode)",
                        hardLocked: false,
                        unlockVerifiedDownloadWindow: true,
                        tlsPeerCertificateSummary: d.tlsPeerCertificateSummary
                    )
                )
                d.callbacks.onCompleteError(err, nil, false)
                return
            }

            if let error {
                // Preserve `.part` across pause, cancel, and transient network interruptions so Range resume works (`P1 #9e`).
                d.closePreservingPartFile()
                let nsErr = error as NSError
                let resume = nsErr.userInfo[NSURLSessionDownloadTaskResumeData] as? Data
                emitOutcome(
                    NetworkSocketOutcome(
                        purpose: "verified_model_download",
                        url: d.url,
                        resolvedIp: effectiveIp,
                        method: "GET",
                        statusCode: statusCode,
                        txBytes: remainingTx,
                        estimatedHeaderTxBytes: remainingTx,
                        measuredBodyTxBytes: 0,
                        rxBytes: socketRxThisAttempt,
                        txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                        blocked: false,
                        blockReason: error.localizedDescription,
                        hardLocked: false,
                        unlockVerifiedDownloadWindow: true,
                        tlsPeerCertificateSummary: d.tlsPeerCertificateSummary
                    )
                )
                d.callbacks.onCompleteError(error, resume, false)
                return
            }

            if let statusCode, !(200..<300).contains(statusCode) {
                let err = AirGapNetworkError.transportFailed("Model download failed with HTTP \(statusCode).")
                d.closePreservingPartFile(error: err)
                emitOutcome(
                    NetworkSocketOutcome(
                        purpose: "verified_model_download",
                        url: d.url,
                        resolvedIp: effectiveIp,
                        method: "GET",
                        statusCode: statusCode,
                        txBytes: remainingTx,
                        estimatedHeaderTxBytes: remainingTx,
                        measuredBodyTxBytes: 0,
                        rxBytes: socketRxThisAttempt,
                        txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                        blocked: false,
                        blockReason: "http_status_\(statusCode)",
                        hardLocked: false,
                        unlockVerifiedDownloadWindow: true,
                        tlsPeerCertificateSummary: d.tlsPeerCertificateSummary
                    )
                )
                d.callbacks.onCompleteError(err, nil, false)
                return
            }

            let finalTotalDiskBytes = d.totalDiskBytes
            if let pinnedExpected = d.expectedSizeBytes, pinnedExpected > 0, finalTotalDiskBytes != pinnedExpected {
                let mismatch = AirGapNetworkError.downloadSizeMismatch(
                    expectedBytes: pinnedExpected,
                    actualBytes: finalTotalDiskBytes
                )
                d.abortAndUnlinkPartFile(error: mismatch)
                emitOutcome(
                    NetworkSocketOutcome(
                        purpose: "verified_model_download",
                        url: d.url,
                        resolvedIp: effectiveIp,
                        method: "GET",
                        statusCode: statusCode ?? 200,
                        txBytes: remainingTx,
                        estimatedHeaderTxBytes: remainingTx,
                        measuredBodyTxBytes: 0,
                        rxBytes: socketRxThisAttempt,
                        txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                        blocked: true,
                        blockReason: "size_mismatch_expected_\(pinnedExpected)_actual_\(finalTotalDiskBytes)",
                        hardLocked: false,
                        unlockVerifiedDownloadWindow: true,
                        tlsPeerCertificateSummary: d.tlsPeerCertificateSummary
                    )
                )
                d.callbacks.onCompleteError(mismatch, nil, false)
                return
            }

            do {
                try d.finalizePartFile()
            } catch {
                d.closePreservingPartFile()
                emitOutcome(
                    NetworkSocketOutcome(
                        purpose: "verified_model_download",
                        url: d.url,
                        resolvedIp: effectiveIp,
                        method: "GET",
                        statusCode: statusCode ?? 200,
                        txBytes: remainingTx,
                        estimatedHeaderTxBytes: remainingTx,
                        measuredBodyTxBytes: 0,
                        rxBytes: socketRxThisAttempt,
                        txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                        blocked: false,
                        blockReason: error.localizedDescription,
                        hardLocked: false,
                        unlockVerifiedDownloadWindow: true,
                        tlsPeerCertificateSummary: d.tlsPeerCertificateSummary
                    )
                )
                d.callbacks.onCompleteError(error, nil, false)
                return
            }

            Self.unlinkPartMetadata(for: d.partFileURL)
            emitOutcome(
                NetworkSocketOutcome(
                    purpose: "verified_model_download",
                    url: d.url,
                    resolvedIp: effectiveIp,
                    method: "GET",
                    statusCode: statusCode ?? 200,
                    txBytes: remainingTx,
                    estimatedHeaderTxBytes: remainingTx,
                    measuredBodyTxBytes: 0,
                    rxBytes: socketRxThisAttempt,
                    txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
                    blocked: false,
                    hardLocked: false,
                    unlockVerifiedDownloadWindow: true,
                    tlsPeerCertificateSummary: d.tlsPeerCertificateSummary
                )
            )
            d.deliveredFile = true
            d.callbacks.onFinishedFile(d.partFileURL, finalTotalDiskBytes)
        }
    }
}

// MARK: - Controlled Background Native Executor (P1 #5)

/// Controlled background actor running native synthesis, action dispatch, model loading,
/// and urgent lifecycle / memory-pressure hooks off `@MainActor`.
public actor SubstrateBackgroundExecutor {
    public init() {}

    public func run<T: Sendable>(_ work: @Sendable () throws -> T) throws -> T {
        try SelfwareSubstrateClient.executeOn8MiBWorkerStack(work)
    }
}

// MARK: - Dynamic C99 Symbol Resolution (`SelfwareDynamicFfiSymbols` Unified Retention Table)

private enum DynamicMobileCAbi {
    static var voiceCommandV2: SelfwareDynamicFfiSymbols.VoiceCommandV2Fn? {
        SelfwareDynamicFfiSymbols.voiceCommandV2
    }
    static var voiceCommandWithContextV2: SelfwareDynamicFfiSymbols.VoiceCommandWithContextV2Fn? {
        SelfwareDynamicFfiSymbols.voiceCommandWithContextV2
    }
    static var buildOrEditMicroAppV2: SelfwareDynamicFfiSymbols.BuildOrEditMicroAppV2Fn? {
        SelfwareDynamicFfiSymbols.buildOrEditMicroAppV2
    }
    static var cancelOperation: SelfwareDynamicFfiSymbols.CancelOperationFn? {
        SelfwareDynamicFfiSymbols.effectiveCancelOperation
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
}


// MARK: - Rust FFI JSON Envelopes (`crates/selfware-mobile/src/ffi.rs`)

private struct FfiErrorEnvelope: Decodable {
    let ok: Bool?
    let error: String?
    let detail: String?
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

    public init(
        endpoint: String,
        desktopPubkeyHex: String,
        desktopFingerprintHex: String? = nil,
        deviceId: String,
        pinnedAtUnixMs: UInt64 = UInt64(Date().timeIntervalSince1970 * 1000),
        desktopAckVerified: Bool = false
    ) {
        self.endpoint = endpoint.trimmingCharacters(in: .whitespacesAndNewlines)
        self.desktopPubkeyHex = desktopPubkeyHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        self.desktopFingerprintHex = desktopFingerprintHex?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        self.deviceId = deviceId.trimmingCharacters(in: .whitespacesAndNewlines)
        self.pinnedAtUnixMs = pinnedAtUnixMs
        self.desktopAckVerified = desktopAckVerified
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
    /// Matches `typedef int32_t (*SwMobileTokenCallbackV2)(const char *token_utf8, void *user_data);`
    /// (`1` = continue, `0` = cancel, `< 0` = error).
    public typealias TokenCallbackV2Fn = @convention(c) (UnsafePointer<CChar>?, UnsafeMutableRawPointer?) -> Int32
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

    internal static func lookupSymbol(_ name: String) -> UnsafeMutableRawPointer? {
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

    private static let testSymbolOverrideLock = NSLock()
    private static var simulateUnresolvedCancelAndNotifySymbols: Bool = false

    /// Test-only scoped simulation of unresolved C cancel/notify symbols (`Concurrent #12`).
    public static func withSimulatedUnresolvedCancelAndNotifySymbolsForTesting<R>(
        _ body: () throws -> R
    ) rethrows -> R {
        testSymbolOverrideLock.lock()
        let prev = simulateUnresolvedCancelAndNotifySymbols
        simulateUnresolvedCancelAndNotifySymbols = true
        testSymbolOverrideLock.unlock()
        defer {
            testSymbolOverrideLock.lock()
            simulateUnresolvedCancelAndNotifySymbols = prev
            testSymbolOverrideLock.unlock()
        }
        return try body()
    }

    internal static var areCancelAndNotifySymbolsSimulatedUnresolved: Bool {
        testSymbolOverrideLock.lock()
        defer { testSymbolOverrideLock.unlock() }
        return simulateUnresolvedCancelAndNotifySymbols
    }

    internal static var effectiveCancelActive: CancelActiveFn? {
        areCancelAndNotifySymbolsSimulatedUnresolved ? nil : cancelActive
    }

    internal static var effectiveNotifyLifecycleUrgent: NotifyLifecycleUrgentFn? {
        areCancelAndNotifySymbolsSimulatedUnresolved ? nil : notifyLifecycleUrgent
    }

    internal static var effectiveCancelOperation: CancelOperationFn? {
        areCancelAndNotifySymbolsSimulatedUnresolved ? nil : cancelOperation
    }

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
    private let handlerV2: (String) -> Int32
    private let isExternallyCancelled: () -> Bool
    private let onEnterCallback: () -> Void
    private let onLeaveCallback: () -> Void
    private var _cancelled: Bool = false
    private var _terminalReturnCode: Int32 = 0

    init(
        handlerV2: @escaping (String) -> Int32,
        isExternallyCancelled: @escaping () -> Bool = { false },
        onEnterCallback: @escaping () -> Void = {},
        onLeaveCallback: @escaping () -> Void = {}
    ) {
        self.handlerV2 = handlerV2
        self.isExternallyCancelled = isExternallyCancelled
        self.onEnterCallback = onEnterCallback
        self.onLeaveCallback = onLeaveCallback
    }

    convenience init(
        handler: @escaping (String) -> Bool,
        isExternallyCancelled: @escaping () -> Bool = { false },
        onEnterCallback: @escaping () -> Void = {},
        onLeaveCallback: @escaping () -> Void = {}
    ) {
        self.init(
            handlerV2: { token in handler(token) ? 1 : 0 },
            isExternallyCancelled: isExternallyCancelled,
            onEnterCallback: onEnterCallback,
            onLeaveCallback: onLeaveCallback
        )
    }

    var isCancelled: Bool {
        stateLock.lock()
        defer { stateLock.unlock() }
        return _cancelled
    }

    var terminalReturnCode: Int32 {
        stateLock.lock()
        defer { stateLock.unlock() }
        return _terminalReturnCode
    }

    func markCancelled(code: Int32 = 0) {
        stateLock.lock()
        _cancelled = true
        if code <= 0 && _terminalReturnCode == 0 {
            _terminalReturnCode = code
        }
        stateLock.unlock()
    }

    /// Invokes `handler(token)` and returns `true` = continue, `false` = cancel.
    func invoke(_ token: String) -> Bool {
        invokeV2(token) > 0
    }

    /// Invokes `handlerV2(token)` and returns `> 0` (`1`) = continue, `0` = cancel, `< 0` = immediate error abort (`P1 #7`).
    func invokeV2(_ token: String) -> Int32 {
        if isCancelled || isExternallyCancelled() {
            let code = terminalReturnCode
            markCancelled(code: code)
            return code <= 0 ? code : 0
        }
        onEnterCallback()
        defer { onLeaveCallback() }
        let code = handlerV2(token)
        if code < 0 {
            markCancelled(code: code)
            return code
        }
        if code == 0 || isExternallyCancelled() {
            markCancelled(code: 0)
            return 0
        }
        return isCancelled ? (terminalReturnCode < 0 ? terminalReturnCode : 0) : 1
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
/// (`1` = continue, `0` = cancel, `< 0` = error).
private func selfwareOnTokenTrampolineV2(
    tokenUtf8: UnsafePointer<CChar>?,
    userData: UnsafeMutableRawPointer?
) -> Int32 {
    guard let userData else { return -1 }
    let box = Unmanaged<TokenCallbackBox>.fromOpaque(userData).takeUnretainedValue()
    if box.isCancelled {
        let code = box.terminalReturnCode
        return code < 0 ? code : 0
    }
    guard let tokenUtf8 else { return 1 }
    return box.invokeV2(String(cString: tokenUtf8))
}

// MARK: - Substrate Client Protocol & Safe C-ABI Wrapper

public protocol SelfwareSubstrateManaging: AnyObject, Sendable {
    var vaultKeyBackedByKeychain: Bool { get }
    var vaultKeyProvenance: KeyOriginProvenance { get }
    var measuredKeychainAccessibleClass: String? { get }
    var measuredBackupExcluded: Bool? { get }
    var measuredFallbackFileModeOctal: Int? { get }
    var currentRuntimeOpGeneration: UInt64 { get }
    var isPrivacyLedgerDegraded: Bool { get }
    var currentQrPinnedSession: QrPinnedMeshSession? { get }
    func markPrivacyLedgerDegraded(_ degraded: Bool)
    func clearQrPinnedSession()
    @discardableResult
    func reloadNativePairedMeshSession() -> QrPinnedMeshSession?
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
        activeTab: String?,
        widgetKind: String?
    ) throws -> ActionDispatchResult
    func dispatchFencedWidgetAction(
        appId: String,
        expectedVersion: Int,
        opGeneration: UInt64,
        clientOpId: UInt64?,
        actionId: String,
        inputs: [String: JsonValue],
        searchQuery: String?,
        activeTab: String?,
        widgetKind: String?
    ) throws -> ActionDispatchResult
    func reserveNativeOperation(kind: String) -> ReservedOperationReceipt
    func inspectNativeOperations() -> InspectOperationsReport
    func fetchCoachStripState() -> CoachStripStateSnapshot?
    func approveCoachProposal(proposalId: String) throws -> Bool
    func dismissCoachNextAction(actionId: String) -> Bool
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
        hardwareEnrollment: BiometricHardwareEnrollment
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
        hardwareAssertion: BiometricHardwareAssertion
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
    func close()
}

public extension SelfwareSubstrateManaging {
    var vaultKeyBackedByKeychain: Bool { true }
    var vaultKeyProvenance: KeyOriginProvenance { .keychainSoftware }
    var measuredKeychainAccessibleClass: String? { nil }
    var measuredBackupExcluded: Bool? { nil }
    var measuredFallbackFileModeOctal: Int? { nil }
    var currentRuntimeOpGeneration: UInt64 { 1 }
    var isPrivacyLedgerDegraded: Bool { false }
    var currentQrPinnedSession: QrPinnedMeshSession? { nil }
    func markPrivacyLedgerDegraded(_ degraded: Bool) {
        _ = degraded
    }
    func clearQrPinnedSession() {}
    func close() {}
    @discardableResult
    func reloadNativePairedMeshSession() -> QrPinnedMeshSession? {
        currentQrPinnedSession
    }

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
                _ = self.cancelActiveOperation()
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
        try dispatchFencedWidgetAction(
            appId: appId,
            expectedVersion: expectedVersion,
            opGeneration: opGeneration,
            actionId: actionId,
            inputs: inputs,
            searchQuery: searchQuery,
            activeTab: activeTab,
            widgetKind: nil
        )
    }

    func dispatchFencedWidgetAction(
        appId: String,
        expectedVersion: Int,
        opGeneration: UInt64,
        actionId: String,
        inputs: [String: JsonValue],
        searchQuery: String? = nil,
        activeTab: String? = nil,
        widgetKind: String? = nil
    ) throws -> ActionDispatchResult {
        let liveCoreGen = currentRuntimeOpGeneration
        guard opGeneration == liveCoreGen else {
            throw SelfwareCoreError.backendError(
                "Stale op_generation fence: expected \(liveCoreGen), got \(opGeneration)"
            )
        }
        _ = try SelfwareSubstrateClient.buildWidgetActionJson(
            appId: appId,
            expectedVersion: expectedVersion,
            opGeneration: opGeneration,
            clientOpId: nil,
            actionId: actionId,
            inputs: inputs,
            searchQuery: searchQuery,
            activeTab: activeTab,
            widgetKind: widgetKind
        )
        return try dispatchAction(
            appId: appId,
            actionId: actionId,
            inputs: inputs.mapValues { $0.toFoundationObject() },
            searchQuery: searchQuery,
            activeTab: activeTab
        )
    }

    func dispatchFencedWidgetAction(
        appId: String,
        expectedVersion: Int,
        opGeneration: UInt64,
        clientOpId: UInt64?,
        actionId: String,
        inputs: [String: JsonValue],
        searchQuery: String? = nil,
        activeTab: String? = nil,
        widgetKind: String? = nil
    ) throws -> ActionDispatchResult {
        let liveCoreGen = currentRuntimeOpGeneration
        guard opGeneration == liveCoreGen else {
            throw SelfwareCoreError.backendError(
                "Stale op_generation fence: expected \(liveCoreGen), got \(opGeneration)"
            )
        }
        _ = try SelfwareSubstrateClient.buildWidgetActionJson(
            appId: appId,
            expectedVersion: expectedVersion,
            opGeneration: opGeneration,
            clientOpId: clientOpId,
            actionId: actionId,
            inputs: inputs,
            searchQuery: searchQuery,
            activeTab: activeTab,
            widgetKind: widgetKind
        )
        return try dispatchFencedWidgetAction(
            appId: appId,
            expectedVersion: expectedVersion,
            opGeneration: opGeneration,
            actionId: actionId,
            inputs: inputs,
            searchQuery: searchQuery,
            activeTab: activeTab,
            widgetKind: widgetKind
        )
    }

    func reserveOperation(kind: String) -> ReservedOperationReceipt {
        reserveNativeOperation(kind: kind)
    }

    func reserveNativeOperation(kind: String) -> ReservedOperationReceipt {
        let nextId = NativeOperationFallbackSeq.next()
        return ReservedOperationReceipt(
            opId: nextId,
            opGeneration: currentRuntimeOpGeneration,
            kind: kind,
            isNativeReserved: false
        )
    }

    func inspectNativeOperations() -> InspectOperationsReport {
        InspectOperationsReport(
            opGeneration: currentRuntimeOpGeneration,
            activeOps: []
        )
    }

    func fetchCoachStripState() -> CoachStripStateSnapshot? {
        nil
    }

    func approveCoachProposal(proposalId: String) throws -> Bool {
        _ = proposalId
        return false
    }

    func dismissCoachNextAction(actionId: String) -> Bool {
        _ = actionId
        return true
    }

    func cancelOperation(_ operationId: UInt64) -> Int32 {
        _ = operationId
        return -1
    }

    @discardableResult
    func cancelOperationChecked(_ operationId: UInt64) throws -> Int32 {
        guard operationId > 0 else {
            throw SelfwareCoreError.cancellationUnavailable(
                "Refusing single-operation cancel for invalid operationId 0."
            )
        }
        let rc = cancelOperation(operationId)
        guard rc > 0 else {
            throw SelfwareCoreError.cancellationUnavailable(
                "Native sw_mobile_cancel_operation is unavailable, operationId \(operationId) is unknown, or client handle is closed."
            )
        }
        return rc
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
        try SelfwareSubstrateClient.parseMeshPairingUri(uri, unixMs: unixMs)
    }

    func pairLanNode(
        pairingUri: String,
        deviceId: String,
        deviceName: String,
        platform: String,
        timestampMs: UInt64,
        hardwareEnrollment: BiometricHardwareEnrollment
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

    func decideRemoteApproval(
        approvalId: String,
        payloadSha256: String,
        decision: String,
        biometricModality: String,
        deviceId: String,
        endpoint: String?,
        timestampMs: UInt64,
        biometricChallengeNonce: String?,
        hardwareAssertion: BiometricHardwareAssertion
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

/// Standalone reference-counted `SwMobileHandle*` lifetime box (`P1 #7`):
/// - Brief `NSLock` tracks unified `activeCalls: Int` (FFI calls + callbacks + urgent calls) and `closing: Bool`.
/// - Eliminates `[weak self]` formation in `SelfwareSubstrateClient.deinit`, `Thread.sleep` spin-waits, and 1s timeout UAFs.
/// - Invokes `sw_mobile_destroy` strictly OUTSIDE `boxLock`, either immediately when `beginClose()` observes `activeCalls == 0`
///   or on the last draining `leaveCall()` when `closing && activeCalls == 0`.
public final class NativeHandleBox: @unchecked Sendable {
    internal enum CallKind {
        case ffi
        case callback
        case urgent
    }

    private let boxLock = NSLock()
    private var rawHandle: OpaquePointer?
    private var activeCallsCount: Int = 0
    private var ffiCallsCount: Int = 0
    private var callbackDepthCount: Int = 0
    private var urgentCallsCount: Int = 0
    private var closingFlag: Bool = false
    private var destroyedFlag: Bool = false

    public init(handle: OpaquePointer) {
        self.rawHandle = handle
    }

    deinit {
        var handleToDestroy: OpaquePointer?
        boxLock.lock()
        closingFlag = true
        if activeCallsCount == 0, let ptr = rawHandle {
            rawHandle = nil
            destroyedFlag = true
            handleToDestroy = ptr
        }
        boxLock.unlock()
        if let handleToDestroy {
            sw_mobile_destroy(handleToDestroy)
        }
    }

    public var activeCalls: Int {
        boxLock.lock()
        defer { boxLock.unlock() }
        return activeCallsCount
    }

    public var closing: Bool {
        boxLock.lock()
        defer { boxLock.unlock() }
        return closingFlag
    }

    public var isDestroyed: Bool {
        boxLock.lock()
        defer { boxLock.unlock() }
        return destroyedFlag
    }

    public var activeCallbackDepth: Int {
        boxLock.lock()
        defer { boxLock.unlock() }
        return callbackDepthCount
    }

    public var inFlightFfiCalls: Int {
        boxLock.lock()
        defer { boxLock.unlock() }
        return ffiCallsCount
    }

    public var inFlightUrgentCalls: Int {
        boxLock.lock()
        defer { boxLock.unlock() }
        return urgentCallsCount
    }

    internal func tryEnterCall(kind: CallKind) -> OpaquePointer? {
        boxLock.lock()
        defer { boxLock.unlock() }
        guard let ptr = rawHandle, !destroyedFlag else {
            return nil
        }
        if closingFlag && kind != .callback {
            return nil
        }
        activeCallsCount += 1
        switch kind {
        case .ffi:
            ffiCallsCount += 1
        case .callback:
            callbackDepthCount += 1
        case .urgent:
            urgentCallsCount += 1
        }
        return ptr
    }

    internal func leaveCall(kind: CallKind) {
        var handleToDestroy: OpaquePointer?
        boxLock.lock()
        activeCallsCount = max(0, activeCallsCount - 1)
        switch kind {
        case .ffi:
            ffiCallsCount = max(0, ffiCallsCount - 1)
        case .callback:
            callbackDepthCount = max(0, callbackDepthCount - 1)
        case .urgent:
            urgentCallsCount = max(0, urgentCallsCount - 1)
        }
        if closingFlag && activeCallsCount == 0, let ptr = rawHandle {
            rawHandle = nil
            destroyedFlag = true
            handleToDestroy = ptr
        }
        boxLock.unlock()

        if let handleToDestroy {
            sw_mobile_destroy(handleToDestroy)
        }
    }

    /// Signals urgent lock-free cancellation on `rawHandle` if still live (`!destroyedFlag`), even as teardown begins.
    @discardableResult
    internal func signalUrgentCancelBeforeClose() -> Bool {
        boxLock.lock()
        guard let ptr = rawHandle, !destroyedFlag else {
            boxLock.unlock()
            return false
        }
        activeCallsCount += 1
        urgentCallsCount += 1
        boxLock.unlock()

        defer { leaveCall(kind: .urgent) }

        if let cancelOp = DynamicMobileCAbi.cancelOperation {
            let rc = cancelOp(ptr, 0)
            if let fn = SelfwareDynamicFfiSymbols.effectiveCancelActive {
                return fn(ptr) || rc >= 0
            }
            return rc >= 0
        }
        if let fn = SelfwareDynamicFfiSymbols.effectiveCancelActive {
            return fn(ptr)
        }
        return false
    }

    /// Marks `closing = true`. Destroys immediately outside `boxLock` when `activeCalls == 0`;
    /// otherwise defers `sw_mobile_destroy` to the last draining `leaveCall()`.
    @discardableResult
    public func beginClose() -> Bool {
        var handleToDestroyNow: OpaquePointer?
        var deferred = false
        boxLock.lock()
        closingFlag = true
        if activeCallsCount == 0 {
            if let ptr = rawHandle {
                rawHandle = nil
                destroyedFlag = true
                handleToDestroyNow = ptr
            }
        } else {
            deferred = true
        }
        boxLock.unlock()

        if let handleToDestroyNow {
            sw_mobile_destroy(handleToDestroyNow)
        }
        return deferred
    }
}

/// Standalone callback + urgent-epoch registry owned by `SelfwareSubstrateClient` so streaming callbacks
/// never capture `[weak self]` on `SelfwareSubstrateClient` (`P1 #7`).
private final class ClientCallbackRegistry: @unchecked Sendable {
    private let stateLock = NSLock()
    private var activeCallbacks: [UInt64: TokenCallbackBox] = [:]
    private var nextCallbackToken: UInt64 = 1
    private var pendingReservedNativeOpId: UInt64? = nil
    private var urgentCancelEpochValue: UInt64 = 0
    private var lastLifecycle: UrgentLifecycleCode = .active
    private var lastThermal: MobileThermalLevel = .nominal
    private var clientClosedFlag: Bool = false

    var urgentCancelEpoch: UInt64 {
        stateLock.lock()
        defer { stateLock.unlock() }
        return urgentCancelEpochValue
    }

    var isClientClosed: Bool {
        stateLock.lock()
        defer { stateLock.unlock() }
        return clientClosedFlag
    }

    var lastObservedLifecycleCode: UrgentLifecycleCode {
        stateLock.lock()
        defer { stateLock.unlock() }
        return lastLifecycle
    }

    func markClientClosedAndBumpEpoch() {
        var boxes: [TokenCallbackBox] = []
        stateLock.lock()
        clientClosedFlag = true
        urgentCancelEpochValue &+= 1
        boxes = Array(activeCallbacks.values)
        stateLock.unlock()
        for box in boxes {
            box.markCancelled()
        }
    }

    func bumpCancelEpochAndSnapshotCallbacks() -> [TokenCallbackBox] {
        stateLock.lock()
        urgentCancelEpochValue &+= 1
        let boxes = Array(activeCallbacks.values)
        stateLock.unlock()
        return boxes
    }

    func recordLifecycle(
        _ lifecycle: UrgentLifecycleCode,
        thermal: MobileThermalLevel,
        bumpCancelEpoch: Bool
    ) {
        stateLock.lock()
        lastLifecycle = lifecycle
        lastThermal = thermal
        if bumpCancelEpoch {
            urgentCancelEpochValue &+= 1
        }
        stateLock.unlock()
    }

    var activeStreamingCallbackIds: [UInt64] {
        stateLock.lock()
        defer { stateLock.unlock() }
        return Array(activeCallbacks.keys).sorted()
    }

    func noteReservedNativeOpId(_ opId: UInt64) {
        guard opId > 0 else { return }
        stateLock.lock()
        pendingReservedNativeOpId = opId
        if nextCallbackToken <= opId {
            nextCallbackToken = opId &+ 1
        }
        stateLock.unlock()
    }

    func register(_ box: TokenCallbackBox, preferredOperationId: UInt64? = nil) -> UInt64 {
        stateLock.lock()
        defer { stateLock.unlock() }
        let consumedReserved = pendingReservedNativeOpId
        pendingReservedNativeOpId = nil
        let candidate = (preferredOperationId ?? 0) > 0 ? preferredOperationId : consumedReserved
        let id: UInt64
        if let candidate, candidate > 0, activeCallbacks[candidate] == nil {
            id = candidate
            if nextCallbackToken <= candidate {
                nextCallbackToken = candidate &+ 1
            }
        } else {
            var alloc = max(1, nextCallbackToken)
            while activeCallbacks[alloc] != nil {
                alloc &+= 1
            }
            id = alloc
            nextCallbackToken = alloc &+ 1
        }
        activeCallbacks[id] = box
        return id
    }

    func unregister(_ id: UInt64) {
        stateLock.lock()
        activeCallbacks.removeValue(forKey: id)
        stateLock.unlock()
    }

    func cancelAll() {
        stateLock.lock()
        let boxes = Array(activeCallbacks.values)
        stateLock.unlock()
        for box in boxes {
            box.markCancelled()
        }
    }

    @discardableResult
    func cancelSingle(operationId: UInt64) -> Bool {
        guard operationId > 0 else { return false }
        stateLock.lock()
        let specific = activeCallbacks[operationId]
        stateLock.unlock()
        specific?.markCancelled()
        return specific != nil
    }
}

/// Alias preserving `SelfwareCoreClient` naming for peripheral & core callers.
public typealias SelfwareCoreClient = SelfwareSubstrateClient

/// Safe Swift wrapper around the Rust `selfware-mobile` C-ABI (`SwMobileHandle*`).
/// Delegates native pointer ownership and deferred teardown draining to `NativeHandleBox` (`P1 #7`).
public final class SelfwareSubstrateClient: SelfwareSubstrateManaging, @unchecked Sendable {
    private static let synthesisWorkerQueue = DispatchQueue(
        label: "design.selfware.substrate.native-synthesis",
        qos: .userInitiated,
        attributes: .concurrent
    )

    private let lock = NSLock()
    private let clientRegistrationId = UUID()
    private let callbackRegistry = ClientCallbackRegistry()
    private var handleBox: NativeHandleBox?
    private var retiredHandleBoxes: [NativeHandleBox] = []
    private let decoder = JSONDecoder()
    private let keychain: SelfwareKeychainVaultKey
    private var isVaultWiped: Bool = false
    private var loadedModelsDirectory: URL?
    private var activePersonaId: PersonaId?
    private var qrPinnedSession: QrPinnedMeshSession?
    private let ledgerHealthLock = NSLock()
    private var _isPrivacyLedgerDegraded: Bool = false
    private let opGenLock = NSLock()
    private var observedRuntimeOpGeneration: UInt64 = 1
    private var needsOpGenerationRefresh: Bool = false
    private var fallbackReservedOpCounter: UInt64 = 0

    public var currentRuntimeOpGeneration: UInt64 {
        opGenLock.lock()
        let needsRefresh = needsOpGenerationRefresh
        let cached = max(1, observedRuntimeOpGeneration)
        opGenLock.unlock()
        if needsRefresh {
            _ = try? probeDevice()
            opGenLock.lock()
            let refreshed = max(1, observedRuntimeOpGeneration)
            opGenLock.unlock()
            return refreshed
        }
        return cached
    }

    private func recordRuntimeOpGenerationIfPresent(in json: String) {
        guard json.contains("\"op_generation\""),
              let data = json.data(using: .utf8),
              let obj = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
        else {
            return
        }
        let parsed: UInt64?
        if let u = obj["op_generation"] as? UInt64 {
            parsed = u
        } else if let i = obj["op_generation"] as? Int, i > 0 {
            parsed = UInt64(i)
        } else if let n = obj["op_generation"] as? NSNumber, n.uint64Value > 0 {
            parsed = n.uint64Value
        } else {
            parsed = nil
        }
        if let gen = parsed, gen >= 1 {
            opGenLock.lock()
            observedRuntimeOpGeneration = gen
            needsOpGenerationRefresh = false
            opGenLock.unlock()
        }
    }

    private func markRuntimeOpGenerationNeedsRefresh() {
        opGenLock.lock()
        needsOpGenerationRefresh = true
        opGenLock.unlock()
    }

    private func resetRuntimeOpGenerationForFreshHandle() {
        opGenLock.lock()
        observedRuntimeOpGeneration = 1
        needsOpGenerationRefresh = false
        opGenLock.unlock()
    }

    public var currentQrPinnedSession: QrPinnedMeshSession? {
        lock.lock()
        defer { lock.unlock() }
        return qrPinnedSession
    }

    public func clearQrPinnedSession() {
        lock.lock()
        qrPinnedSession = nil
        let vaultDir = vaultDirectory
        let currentMode = privacyMode
        let currentMaxCtx = maxContext
        let currentKv = kvPrecision
        let currentHasExplicitBudgets = hasExplicitRuntimeBudgetOverride
        let currentModelsDir = loadedModelsDirectory
        let currentPersona = activePersonaId
        let existingBox = handleBox
        let wiped = isVaultWiped
        lock.unlock()

        if callbackRegistry.isClientClosed {
            return
        }

        // Securely zeroize and unlink `<vaultDir>/mesh_paired_session.enc` if present on disk (`P1 #7`).
        let sessionFileURL = vaultDir.appendingPathComponent("mesh_paired_session.enc", isDirectory: false)
        var st = Darwin.stat()
        let hadSessionFileOnDisk = (Darwin.lstat(sessionFileURL.path, &st) == 0)
        if hadSessionFileOnDisk && (st.st_mode & S_IFMT) == S_IFREG {
            let zeroCount = max(64, Int(st.st_size))
            let zeroData = Data(repeating: 0, count: zeroCount)
            let fd = Darwin.open(sessionFileURL.path, O_WRONLY | O_NOFOLLOW)
            if fd >= 0 {
                zeroData.withUnsafeBytes { rawBuf in
                    if let base = rawBuf.baseAddress {
                        _ = Darwin.write(fd, base, zeroData.count)
                    }
                }
                _ = Darwin.fsync(fd)
                _ = Darwin.close(fd)
            }
            try? FileManager.default.removeItem(at: sessionFileURL)
        }

        // Refresh the live handle outside all locks if in-memory `paired_mesh_session` was active (`!wiped`),
        // preserving `privacy_ledger.enc`, `user_prefs`, budgets, models, and persona while clearing native `paired_mesh_session`.
        if !wiped, existingBox != nil {
            let nativeStillHasSession: Bool = {
                guard let json = try? invokeStringOperation("sw_mobile_privacy_ledger_json", body: { h in
                    sw_mobile_privacy_ledger_json(h)
                }) else {
                    return hadSessionFileOnDisk
                }
                let parsed = Self.parseNativePairedSessionAndLedgerHealth(from: json)
                return parsed.session != nil
            }()

            if nativeStillHasSession || hadSessionFileOnDisk {
                if let provisioned = try? Self.provisionKeyAndCreateHandle(
                    vaultDirectory: vaultDir,
                    keychain: keychain,
                    privacyMode: currentMode
                ) {
                    if currentHasExplicitBudgets {
                        Self.applyRuntimeBudgetsDirectly(
                            to: provisioned.handle,
                            maxContext: currentMaxCtx,
                            kvPrecision: currentKv
                        )
                    }
                    if let modelsDir = currentModelsDir {
                        if let ptr = modelsDir.path.withCString({ sw_mobile_load_models(provisioned.handle, $0) }) {
                            sw_mobile_free_string(ptr)
                        }
                        if currentHasExplicitBudgets {
                            Self.applyRuntimeBudgetsDirectly(
                                to: provisioned.handle,
                                maxContext: currentMaxCtx,
                                kvPrecision: currentKv
                            )
                        }
                    }
                    if let persona = currentPersona {
                        if let ptr = persona.rawValue.withCString({ sw_mobile_set_persona(provisioned.handle, $0) }) {
                            sw_mobile_free_string(ptr)
                        }
                    }
                    let freshBox = NativeHandleBox(handle: provisioned.handle)
                    var boxToClose: NativeHandleBox?
                    var installed = false
                    lock.lock()
                    if !callbackRegistry.isClientClosed && !isVaultWiped {
                        boxToClose = handleBox
                        handleBox = freshBox
                        qrPinnedSession = nil
                        if let old = boxToClose {
                            retiredHandleBoxes.removeAll(where: { $0.isDestroyed })
                            retiredHandleBoxes.append(old)
                        }
                        installed = true
                    }
                    lock.unlock()

                    if installed {
                        let reg = callbackRegistry
                        AirGapTransferPolicyController.shared.registerNativeCancelHook(id: clientRegistrationId) {
                            for cb in reg.bumpCancelEpochAndSnapshotCallbacks() {
                                cb.markCancelled()
                            }
                            return freshBox.signalUrgentCancelBeforeClose()
                        }
                        _ = boxToClose?.beginClose()
                        resetRuntimeOpGenerationForFreshHandle()
                    } else {
                        _ = freshBox.beginClose()
                    }
                }
            }
        }
    }

    public var isPrivacyLedgerDegraded: Bool {
        ledgerHealthLock.lock()
        defer { ledgerHealthLock.unlock() }
        return _isPrivacyLedgerDegraded
    }

    public func markPrivacyLedgerDegraded(_ degraded: Bool) {
        ledgerHealthLock.lock()
        _isPrivacyLedgerDegraded = degraded
        ledgerHealthLock.unlock()
    }

    /// Parses `"paired_mesh_session"` and `"ledger_degraded"` from `sw_mobile_privacy_ledger_json` /
    /// `sw_mobile_record_network_outcome` (`P1 #6` & `P1 #9d`).
    /// Strictly requires `desktop_ack_verified == true` in native session state before marking `desktopAckVerified = true`.
    internal static func parseNativePairedSessionAndLedgerHealth(
        from json: String
    ) -> (foundSessionField: Bool, session: QrPinnedMeshSession?, ledgerDegraded: Bool) {
        guard let data = json.data(using: .utf8),
              let obj = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
        else {
            return (false, nil, false)
        }
        let ledgerDict = obj["ledger"] as? [String: Any]
        let degraded = ((obj["ledger_degraded"] as? Bool) == true)
            || ((ledgerDict?["ledger_degraded"] as? Bool) == true)

        let rawSessionVal: Any?
        let hasExplicitKey: Bool
        if let val = obj["paired_mesh_session"] {
            rawSessionVal = val
            hasExplicitKey = true
        } else if let ledgerDict, let val = ledgerDict["paired_mesh_session"] {
            rawSessionVal = val
            hasExplicitKey = true
        } else {
            rawSessionVal = nil
            hasExplicitKey = false
        }

        guard hasExplicitKey else {
            return (false, nil, degraded)
        }
        if rawSessionVal is NSNull {
            return (true, nil, degraded)
        }
        guard let dict = rawSessionVal as? [String: Any] else {
            return (true, nil, degraded)
        }
        let endpoint = (
            (dict["desktop_endpoint"] as? String)
                ?? (dict["endpoint"] as? String)
                ?? (dict["desktopEndpoint"] as? String)
                ?? ""
        ).trimmingCharacters(in: .whitespacesAndNewlines)
        let desktopPk = (
            (dict["desktop_public_key_hex"] as? String)
                ?? (dict["desktop_pubkey_hex"] as? String)
                ?? (dict["desktopPublicKeyHex"] as? String)
                ?? ""
        ).trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let desktopFp = (
            (dict["desktop_fingerprint_hex"] as? String)
                ?? (dict["desktopFingerprintHex"] as? String)
        )?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let deviceId = (
            (dict["device_id"] as? String)
                ?? (dict["deviceId"] as? String)
                ?? ""
        ).trimmingCharacters(in: .whitespacesAndNewlines)
        let pinnedTs: UInt64 = {
            for key in ["paired_timestamp_ms", "pinned_at_unix_ms", "paired_at_unix_ms", "timestamp_ms", "pinnedAtUnixMs"] {
                if let u = dict[key] as? UInt64, u > 0 { return u }
                if let i = dict[key] as? Int, i > 0 { return UInt64(i) }
                if let n = dict[key] as? NSNumber, n.uint64Value > 0 { return n.uint64Value }
            }
            return UInt64(Date().timeIntervalSince1970 * 1000)
        }()
        // P1 #9d: Strictly require explicit `desktop_ack_verified == true` in native `VaultPairedMeshSession`!
        let ackVerified = (dict["desktop_ack_verified"] as? Bool) == true

        let candidate = QrPinnedMeshSession(
            endpoint: endpoint,
            desktopPubkeyHex: desktopPk,
            desktopFingerprintHex: desktopFp,
            deviceId: deviceId,
            pinnedAtUnixMs: pinnedTs,
            desktopAckVerified: ackVerified
        )
        guard candidate.isValidPinnedIdentity else {
            return (true, nil, degraded)
        }
        return (true, candidate, degraded)
    }

    private func syncNativeSessionAndLedgerHealth(
        from json: String,
        overwriteWhenFieldPresent: Bool = true
    ) -> (foundSessionField: Bool, session: QrPinnedMeshSession?, ledgerDegraded: Bool) {
        let parsed = Self.parseNativePairedSessionAndLedgerHealth(from: json)
        if parsed.ledgerDegraded {
            markPrivacyLedgerDegraded(true)
        }
        if overwriteWhenFieldPresent && parsed.foundSessionField {
            lock.lock()
            if let nativeSession = parsed.session {
                qrPinnedSession = nativeSession
            } else if qrPinnedSession?.desktopAckVerified == true {
                qrPinnedSession = nil
            } else {
                qrPinnedSession?.desktopAckVerified = false
            }
            lock.unlock()
        }
        return parsed
    }

    /// Rehydrates `qrPinnedSession` directly from native `sw_mobile_privacy_ledger_json` (`P1 #9d`),
    /// strictly requiring native `desktop_ack_verified == true` before exposing a verified session.
    @discardableResult
    public func reloadNativePairedMeshSession() -> QrPinnedMeshSession? {
        guard let json = try? invokeStringOperation("sw_mobile_privacy_ledger_json", body: { h in
            sw_mobile_privacy_ledger_json(h)
        }) else {
            return currentQrPinnedSession
        }
        let synced = syncNativeSessionAndLedgerHealth(from: json, overwriteWhenFieldPresent: true)
        if synced.foundSessionField {
            return synced.session
        }
        return currentQrPinnedSession
    }

    public let modelsDirectory: URL
    public let vaultDirectory: URL
    public let privacyMode: PrivacyMode
    public private(set) var maxContext: UInt32
    public private(set) var kvPrecision: KvPrecision
    private var hasExplicitRuntimeBudgetOverride: Bool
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
        details: VaultKeyLoadProvenance,
        vaultDirBackupExcluded: Bool
    ) {
        let vaultDirBackupExcluded = try SelfwareKeychainVaultKey.ensureBackupExcludedDirectory(at: vaultDirectory)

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
            throw Self.queryTypedNativeInitError()
        }
        return (createdHandle, backedByKeychain, serialized.provenance, serialized.details, vaultDirBackupExcluded)
    }

    /// Parses a structured `__last_init_error__` JSON envelope into a typed `SelfwareCoreError` (`FFI-4`),
    /// degrading gracefully to `.initializationFailed` if `error_code` is absent.
    public static func decodeNativeInitFailure(fromJson rawJson: String?) -> SelfwareCoreError {
        guard let rawJson,
              let data = rawJson.data(using: .utf8),
              let dict = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        else {
            return .initializationFailed
        }
        let nestedErrorDict = dict["last_init_error"] as? [String: Any]
        let rawCodeCandidate = (dict["error_code"] as? String)
            ?? (nestedErrorDict?["error_code"] as? String)
            ?? (nestedErrorDict?["code"] as? String)
        guard let rawCode = rawCodeCandidate?.trimmingCharacters(in: .whitespacesAndNewlines),
              !rawCode.isEmpty
        else {
            return .initializationFailed
        }
        let detail = ((dict["message"] as? String)
            ?? (dict["detail"] as? String)
            ?? (dict["error"] as? String)
            ?? (nestedErrorDict?["message"] as? String)
            ?? (nestedErrorDict?["detail"] as? String)
            ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        return .typedInitializationFailed(
            code: NativeInitErrorCode.fromWire(rawCode),
            rawCode: rawCode,
            detail: detail
        )
    }

    /// Queries `sw_mobile_permission_guide_json(nil, "__last_init_error__")` immediately after `sw_mobile_init`
    /// returns `NULL` so typed initialization failures (`weak_or_example_key`, `key_auth_failed`,
    /// `downgrade_blocked`, `migration_failed`, `corrupt_vault`) surface cleanly (`FFI-4`).
    public static func queryTypedNativeInitError() -> SelfwareCoreError {
        let rawPtr: UnsafeMutablePointer<CChar>? = "__last_init_error__".withCString { sentinelPtr in
            sw_mobile_permission_guide_json(nil, sentinelPtr)
        }
        guard let rawPtr else {
            return .initializationFailed
        }
        defer {
            sw_mobile_free_string(rawPtr)
        }
        let jsonString = String(cString: rawPtr)
        return decodeNativeInitFailure(fromJson: jsonString)
    }

    public init(
        modelsDirectory: URL,
        vaultDirectory: URL,
        keychain: SelfwareKeychainVaultKey = SelfwareKeychainVaultKey(),
        privacyMode: PrivacyMode = .sovereignDeviceOnly,
        maxContext: UInt32 = 4096,
        kvPrecision: KvPrecision = .rotatedQ4_0
    ) throws {
        let modelsDirExcluded = try SelfwareKeychainVaultKey.ensureBackupExcludedDirectory(at: modelsDirectory)
        let provisioned = try Self.provisionKeyAndCreateHandle(
            vaultDirectory: vaultDirectory,
            keychain: keychain,
            privacyMode: privacyMode
        )

        self.keychain = keychain
        self.modelsDirectory = modelsDirectory
        self.vaultDirectory = vaultDirectory
        self.privacyMode = privacyMode
        let explicitBudgetOverride = (maxContext != 4096 || kvPrecision != .rotatedQ4_0)
        self.maxContext = maxContext
        self.kvPrecision = kvPrecision
        self.hasExplicitRuntimeBudgetOverride = explicitBudgetOverride
        self.vaultKeyBackedByKeychain = provisioned.backedByKeychain
        self.vaultKeyProvenance = provisioned.details.keyOrigin
        self.vaultKeyStorageProvenance = provisioned.provenance
        self.measuredKeychainAccessibleClass = provisioned.details.measuredKeychainAccessibleClass
        let keyStorageBackupVerified: Bool
        if provisioned.backedByKeychain {
            keyStorageBackupVerified = true
        } else {
            guard provisioned.details.measuredBackupExcluded == true else {
                sw_mobile_destroy(provisioned.handle)
                throw SelfwareCoreError.keyProvisioningLockFailed(
                    "Development fallback key file failed measured backup-exclusion verification."
                )
            }
            keyStorageBackupVerified = true
        }
        guard modelsDirExcluded && provisioned.vaultDirBackupExcluded && keyStorageBackupVerified else {
            sw_mobile_destroy(provisioned.handle)
            throw SelfwareCoreError.keyProvisioningLockFailed(
                "Models or vault directory failed measured backup-exclusion verification."
            )
        }
        self.measuredBackupExcluded = true
        self.measuredFallbackFileModeOctal = provisioned.details.measuredFallbackFileModeOctal
        let initialBox = NativeHandleBox(handle: provisioned.handle)
        self.handleBox = initialBox
        if explicitBudgetOverride {
            Self.applyRuntimeBudgetsDirectly(
                to: provisioned.handle,
                maxContext: maxContext,
                kvPrecision: kvPrecision
            )
        }
        let reg = self.callbackRegistry
        AirGapTransferPolicyController.shared.registerNativeCancelHook(id: clientRegistrationId) {
            for cb in reg.bumpCancelEpochAndSnapshotCallbacks() {
                cb.markCancelled()
            }
            return initialBox.signalUrgentCancelBeforeClose()
        }
        _ = reloadNativePairedMeshSession()
    }

    private static func applyRuntimeBudgetsDirectly(
        to targetHandle: OpaquePointer,
        maxContext: UInt32,
        kvPrecision: KvPrecision
    ) {
        let clampedContext = max(512, maxContext)
        let kvCli = kvPrecision.cliValue
        let budgetJson = "{\"kv_precision\":\"\(kvCli)\",\"max_context\":\(clampedContext)}"
        if let kvPtr = budgetJson.withCString({ sw_mobile_set_kv_precision_json(targetHandle, $0) }) {
            let respStr = String(cString: kvPtr)
            sw_mobile_free_string(kvPtr)
            if respStr.contains("\"ok\":false") && respStr.contains("unsupported kv precision") {
                if let fallbackPtr = kvCli.withCString({ sw_mobile_set_kv_precision_json(targetHandle, $0) }) {
                    sw_mobile_free_string(fallbackPtr)
                }
            }
        }
        typealias SetMaxContextFn = @convention(c) (OpaquePointer?, UInt32) -> UnsafeMutablePointer<CChar>?
        if let sym = SelfwareDynamicFfiSymbols.lookupSymbol("sw_mobile_set_max_context_json") {
            let fn = unsafeBitCast(sym, to: SetMaxContextFn.self)
            if let ctxPtr = fn(targetHandle, clampedContext) {
                sw_mobile_free_string(ctxPtr)
            }
        }
        let maxCtxPrefJson = "{\"action\":\"set\",\"key\":\"max_context\",\"value\":\"\(clampedContext)\"}"
        if let prefPtr = maxCtxPrefJson.withCString({ sw_mobile_user_prefs_json(targetHandle, $0) }) {
            sw_mobile_free_string(prefPtr)
        }
        let kvPrefJson = "{\"action\":\"set\",\"key\":\"kv_precision\",\"value\":\"\(kvCli)\"}"
        if let kvPrefPtr = kvPrefJson.withCString({ sw_mobile_user_prefs_json(targetHandle, $0) }) {
            sw_mobile_free_string(kvPrefPtr)
        }
    }

    /// Updates user-configured `maxContext` and `kvPrecision` and immediately applies both to the native Rust handle (`P1 #7`).
    public func updateRuntimeBudgets(maxContext: UInt32, kvPrecision: KvPrecision) throws {
        let clamped = max(512, maxContext)
        let scope = try enterFfiScope(ensureActiveVaultForWrite: false)
        defer { scope.box.leaveCall(kind: .ffi) }
        lock.lock()
        self.maxContext = clamped
        self.kvPrecision = kvPrecision
        self.hasExplicitRuntimeBudgetOverride = true
        lock.unlock()
        Self.applyRuntimeBudgetsDirectly(
            to: scope.handle,
            maxContext: clamped,
            kvPrecision: kvPrecision
        )
    }

    deinit {
        AirGapTransferPolicyController.shared.unregisterNativeCancelHook(id: clientRegistrationId)
        closeWithoutTouchingSelf()
    }

    public var currentHandleBox: NativeHandleBox? {
        lock.lock()
        defer { lock.unlock() }
        return handleBox
    }

    public var isClosingDeferred: Bool {
        lock.lock()
        let box = handleBox
        let retired = retiredHandleBoxes.filter { !$0.isDestroyed }
        lock.unlock()
        if let box, box.closing && !box.isDestroyed {
            return true
        }
        return retired.contains { $0.closing && !$0.isDestroyed }
    }

    public var isHandleClosed: Bool {
        if !callbackRegistry.isClientClosed {
            return false
        }
        lock.lock()
        let box = handleBox
        let retired = retiredHandleBoxes.filter { !$0.isDestroyed }
        lock.unlock()
        let primaryDestroyed = (box == nil) || (box?.isDestroyed == true)
        return primaryDestroyed && retired.isEmpty
    }

    public var currentActiveCallbackDepth: Int {
        lock.lock()
        let box = handleBox
        lock.unlock()
        return box?.activeCallbackDepth ?? 0
    }

    public var currentInFlightFfiCallCount: Int {
        lock.lock()
        let box = handleBox
        lock.unlock()
        return box?.inFlightFfiCalls ?? 0
    }

    public var pendingRetiredHandleCount: Int {
        lock.lock()
        retiredHandleBoxes.removeAll(where: { $0.isDestroyed })
        let count = retiredHandleBoxes.count
        lock.unlock()
        return count
    }

    private func currentUrgentCancelEpoch() -> UInt64 {
        callbackRegistry.urgentCancelEpoch
    }

    private func currentActiveHandleBox() -> NativeHandleBox? {
        if callbackRegistry.isClientClosed {
            return nil
        }
        lock.lock()
        defer { lock.unlock() }
        return handleBox
    }

    /// Acquires a reference-counted FFI call slot on `NativeHandleBox`, performing any post-wipe
    /// `provisionKeyAndCreateHandle` + `sw_mobile_load_models` strictly OUTSIDE `self.lock` (`P1 #7`).
    private func enterFfiScope(
        ensureActiveVaultForWrite: Bool
    ) throws -> (box: NativeHandleBox, handle: OpaquePointer, wasWiped: Bool) {
        if callbackRegistry.isClientClosed {
            throw SelfwareCoreError.handleDestroyed
        }

        lock.lock()
        let initialBox = handleBox
        let wasWiped = isVaultWiped
        let snapshotVaultDir = vaultDirectory
        let snapshotMode = privacyMode
        let snapshotMaxCtx = maxContext
        let snapshotKv = kvPrecision
        let snapshotHasExplicitBudgets = hasExplicitRuntimeBudgetOverride
        let snapshotModelsDir = loadedModelsDirectory
        let snapshotPersona = activePersonaId
        lock.unlock()

        if !ensureActiveVaultForWrite || !wasWiped {
            guard let box = initialBox, let ptr = box.tryEnterCall(kind: .ffi) else {
                throw SelfwareCoreError.handleDestroyed
            }
            return (box: box, handle: ptr, wasWiped: wasWiped)
        }

        // Perform key provisioning, budget setup, and model reload strictly OUTSIDE `self.lock` (`P1 #7`).
        let provisioned = try Self.provisionKeyAndCreateHandle(
            vaultDirectory: snapshotVaultDir,
            keychain: keychain,
            privacyMode: snapshotMode
        )
        let keyBackupOk = provisioned.backedByKeychain || (provisioned.details.measuredBackupExcluded == true)
        guard provisioned.vaultDirBackupExcluded && keyBackupOk else {
            sw_mobile_destroy(provisioned.handle)
            throw SelfwareCoreError.keyProvisioningLockFailed(
                "Vault directory or fallback key file failed measured backup-exclusion verification on reprovision."
            )
        }
        if snapshotHasExplicitBudgets {
            Self.applyRuntimeBudgetsDirectly(
                to: provisioned.handle,
                maxContext: snapshotMaxCtx,
                kvPrecision: snapshotKv
            )
        }
        if let modelsDir = snapshotModelsDir {
            if let ptr = modelsDir.path.withCString({ sw_mobile_load_models(provisioned.handle, $0) }) {
                sw_mobile_free_string(ptr)
            }
            if snapshotHasExplicitBudgets {
                Self.applyRuntimeBudgetsDirectly(
                    to: provisioned.handle,
                    maxContext: snapshotMaxCtx,
                    kvPrecision: snapshotKv
                )
            }
        }
        if let persona = snapshotPersona {
            if let ptr = persona.rawValue.withCString({ sw_mobile_set_persona(provisioned.handle, $0) }) {
                sw_mobile_free_string(ptr)
            }
        }

        let candidateBox = NativeHandleBox(handle: provisioned.handle)
        var oldBoxToRetire: NativeHandleBox?
        var activeBoxToUse: NativeHandleBox?
        var installedCandidate = false

        lock.lock()
        if callbackRegistry.isClientClosed {
            lock.unlock()
            _ = candidateBox.beginClose()
            throw SelfwareCoreError.handleDestroyed
        }
        if isVaultWiped {
            oldBoxToRetire = handleBox
            handleBox = candidateBox
            if let old = oldBoxToRetire {
                retiredHandleBoxes.removeAll(where: { $0.isDestroyed })
                retiredHandleBoxes.append(old)
            }
            vaultKeyBackedByKeychain = provisioned.backedByKeychain
            vaultKeyProvenance = provisioned.details.keyOrigin
            vaultKeyStorageProvenance = provisioned.provenance
            measuredKeychainAccessibleClass = provisioned.details.measuredKeychainAccessibleClass
            measuredBackupExcluded = true
            measuredFallbackFileModeOctal = provisioned.details.measuredFallbackFileModeOctal
            isVaultWiped = false
            qrPinnedSession = nil
            activeBoxToUse = candidateBox
            installedCandidate = true
        } else {
            activeBoxToUse = handleBox
        }
        lock.unlock()

        if installedCandidate {
            resetRuntimeOpGenerationForFreshHandle()
            let reg = callbackRegistry
            AirGapTransferPolicyController.shared.registerNativeCancelHook(id: clientRegistrationId) {
                for cb in reg.bumpCancelEpochAndSnapshotCallbacks() {
                    cb.markCancelled()
                }
                return candidateBox.signalUrgentCancelBeforeClose()
            }
            // Retire previous box outside `self.lock`; last draining call invokes `sw_mobile_destroy`.
            _ = oldBoxToRetire?.beginClose()
        } else {
            _ = candidateBox.beginClose()
        }

        guard let chosenBox = activeBoxToUse, let ptr = chosenBox.tryEnterCall(kind: .ffi) else {
            throw SelfwareCoreError.handleDestroyed
        }
        return (box: chosenBox, handle: ptr, wasWiped: true)
    }

    private func closeWithoutTouchingSelf() {
        callbackRegistry.markClientClosedAndBumpEpoch()

        var primaryToClose: NativeHandleBox?
        var retiredToClose: [NativeHandleBox] = []
        lock.lock()
        primaryToClose = handleBox
        qrPinnedSession = nil
        retiredHandleBoxes.removeAll(where: { $0.isDestroyed })
        retiredToClose = retiredHandleBoxes
        lock.unlock()

        if let primaryToClose {
            _ = primaryToClose.signalUrgentCancelBeforeClose()
            _ = primaryToClose.beginClose()
        }
        for retired in retiredToClose {
            _ = retired.beginClose()
        }

        lock.lock()
        if handleBox?.isDestroyed == true {
            handleBox = nil
        }
        retiredHandleBoxes.removeAll(where: { $0.isDestroyed })
        lock.unlock()
    }

    /// Reentrant-safe teardown via `NativeHandleBox` (`P1 #7`):
    /// Never blocks `@MainActor`, never spin-sleeps, never forms `[weak self]`, and defers `sw_mobile_destroy`
    /// to the last draining FFI/callback/urgent call when `activeCalls > 0`.
    public func close() {
        AirGapTransferPolicyController.shared.unregisterNativeCancelHook(id: clientRegistrationId)
        AirGapTransferPolicyController.shared.unregisterNativeClient(self)
        closeWithoutTouchingSelf()
    }

    public func destroy() {
        close()
    }

    public var activeStreamingCallbackIds: [UInt64] {
        callbackRegistry.activeStreamingCallbackIds
    }

    private func registerTokenCallbackBox(
        _ box: TokenCallbackBox,
        preferredOperationId: UInt64? = nil
    ) -> UInt64 {
        callbackRegistry.register(box, preferredOperationId: preferredOperationId)
    }

    private static func extractReservedOpId(fromUxContextJson uxContextJson: String?) -> UInt64? {
        guard let raw = uxContextJson,
              !raw.isEmpty,
              let data = raw.data(using: .utf8),
              let obj = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
              let val = obj["reserved_op_id"],
              let opId = coerceExactUint64(JsonValue.fromAny(val)),
              opId > 0
        else {
            return nil
        }
        return opId
    }

    private func unregisterTokenCallbackBox(_ id: UInt64) {
        callbackRegistry.unregister(id)
    }

    private func cancelAllActiveTokenCallbacks() {
        callbackRegistry.cancelAll()
    }

    @discardableResult
    private func cancelSingleActiveTokenCallback(operationId: UInt64) -> Bool {
        callbackRegistry.cancelSingle(operationId: operationId)
    }

    /// Lock-free cancellation of a single specific operation ID (`P1 #7` & `P1 #9d`).
    /// Never falls back to cancel-all (`sw_mobile_cancel_operation(handle, 0)`), returning `-1` honestly
    /// when `operationId == 0`, unknown, or handle is closed.
    @discardableResult
    public func cancelOperation(_ operationId: UInt64) -> Int32 {
        guard operationId > 0 else {
            return -1
        }
        let cancelledLocalBox = cancelSingleActiveTokenCallback(operationId: operationId)
        guard let box = currentActiveHandleBox(),
              let rawHandle = box.tryEnterCall(kind: .urgent)
        else {
            return -1
        }
        defer { box.leaveCall(kind: .urgent) }

        guard let cancelFn = DynamicMobileCAbi.cancelOperation else {
            return -1
        }
        let rc = cancelFn(rawHandle, operationId)
        if rc > 0 || cancelledLocalBox {
            markRuntimeOpGenerationNeedsRefresh()
            return max(rc, 1)
        }
        return -1
    }

    /// Lock-free atomic cancellation of ALL active streaming synthesis or voice commands for global Hard Lock / lifecycle teardown (`P1 #5` & `P1 #7`).
    @discardableResult
    public func cancelActiveOperation() -> Bool {
        for cb in callbackRegistry.bumpCancelEpochAndSnapshotCallbacks() {
            cb.markCancelled()
        }
        markRuntimeOpGenerationNeedsRefresh()
        guard let box = currentActiveHandleBox(),
              let rawHandle = box.tryEnterCall(kind: .urgent)
        else {
            return false
        }
        defer { box.leaveCall(kind: .urgent) }

        if let cancelOp = DynamicMobileCAbi.cancelOperation {
            let rc = cancelOp(rawHandle, 0)
            if let fn = SelfwareDynamicFfiSymbols.effectiveCancelActive {
                return fn(rawHandle) || rc >= 0
            }
            return rc >= 0
        }
        if let fn = SelfwareDynamicFfiSymbols.effectiveCancelActive {
            return fn(rawHandle)
        }
        return false
    }

    /// Lock-free urgent OS lifecycle and thermal notification (`< 1 ms`, `P1 #5` & `P1 #7`).
    @discardableResult
    public func notifyLifecycleUrgent(
        lifecycleCode: UrgentLifecycleCode,
        thermalCode: MobileThermalLevel
    ) -> Bool {
        let shouldCancel = lifecycleCode.rawValue >= UrgentLifecycleCode.background.rawValue
        if shouldCancel {
            cancelAllActiveTokenCallbacks()
            markRuntimeOpGenerationNeedsRefresh()
        } else if thermalCode == .critical {
            markRuntimeOpGenerationNeedsRefresh()
        }
        callbackRegistry.recordLifecycle(lifecycleCode, thermal: thermalCode, bumpCancelEpoch: shouldCancel)

        guard let box = currentActiveHandleBox(),
              let rawHandle = box.tryEnterCall(kind: .urgent)
        else {
            return false
        }
        defer { box.leaveCall(kind: .urgent) }

        if shouldCancel, let cancelOp = DynamicMobileCAbi.cancelOperation {
            _ = cancelOp(rawHandle, 0)
        }
        if let fn = SelfwareDynamicFfiSymbols.effectiveNotifyLifecycleUrgent {
            return fn(rawHandle, lifecycleCode.rawValue, thermalCode.rawValue)
        }
        return false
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

    /// Discovers, SHA-256 verifies, and loads on-device FunctionGemma 270M + LFM3-1.7B GSQ-RCO weights,
    /// applying user-configured `maxContext` and `kvPrecision` to the native handle (`P1 #9e`).
    public func loadModels(modelsDir: URL) throws -> LoadedModelsReport {
        lock.lock()
        let configuredMaxCtx = maxContext
        let configuredKv = kvPrecision
        lock.unlock()
        let json = try invokeStringOperation("sw_mobile_load_models", ensureActiveVaultForWrite: true) { h in
            Self.applyRuntimeBudgetsDirectly(
                to: h,
                maxContext: configuredMaxCtx,
                kvPrecision: configuredKv
            )
            let res = modelsDir.path.withCString { dirPtr in
                sw_mobile_load_models(h, dirPtr)
            }
            Self.applyRuntimeBudgetsDirectly(
                to: h,
                maxContext: configuredMaxCtx,
                kvPrecision: configuredKv
            )
            return res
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
        if let v2Fn = DynamicMobileCAbi.voiceCommandV2 {
            let scope = try enterFfiScope(ensureActiveVaultForWrite: true)
            defer { scope.box.leaveCall(kind: .ffi) }
            let capturedBox = scope.box
            let capturedRegistry = callbackRegistry
            let startEpoch = capturedRegistry.urgentCancelEpoch
            let box = TokenCallbackBox(
                handler: { token in
                    onToken?(token)
                    return true
                },
                isExternallyCancelled: {
                    capturedRegistry.urgentCancelEpoch != startEpoch
                        || capturedRegistry.isClientClosed
                        || capturedBox.closing
                        || capturedBox.isDestroyed
                },
                onEnterCallback: { _ = capturedBox.tryEnterCall(kind: .callback) },
                onLeaveCallback: { capturedBox.leaveCall(kind: .callback) }
            )
            let cbId = registerTokenCallbackBox(box)
            defer { unregisterTokenCallbackBox(cbId) }
            let json = try withExtendedLifetime(box) {
                let userData = Unmanaged.passUnretained(box).toOpaque()
                return try invokeStringOperationWithBorrowedHandle(
                    "sw_mobile_voice_command_v2",
                    handle: scope.handle
                ) { h in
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

    /// Executes a cancellable on-device Voice Morph loop (`SwMobileTokenCallbackV2`: `1` continue, `0` cancel, `< 0` error; `P1 #7`).
    public func voiceCommandCancellableV2(
        transcript: String,
        activeAppId: String? = nil,
        onTokenV2: @escaping (String) -> Int32
    ) throws -> VoiceCommandResult {
        let scope = try enterFfiScope(ensureActiveVaultForWrite: true)
        defer { scope.box.leaveCall(kind: .ffi) }
        let capturedBox = scope.box
        let capturedRegistry = callbackRegistry
        let startEpoch = capturedRegistry.urgentCancelEpoch
        let box = TokenCallbackBox(
            handlerV2: onTokenV2,
            isExternallyCancelled: {
                capturedRegistry.urgentCancelEpoch != startEpoch
                    || capturedRegistry.isClientClosed
                    || capturedBox.closing
                    || capturedBox.isDestroyed
            },
            onEnterCallback: { _ = capturedBox.tryEnterCall(kind: .callback) },
            onLeaveCallback: { capturedBox.leaveCall(kind: .callback) }
        )
        let cbId = registerTokenCallbackBox(box)
        defer { unregisterTokenCallbackBox(cbId) }

        let opName = DynamicMobileCAbi.voiceCommandV2 != nil ? "sw_mobile_voice_command_v2" : "sw_mobile_voice_command"
        let json = try withExtendedLifetime(box) {
            let userData = Unmanaged.passUnretained(box).toOpaque()
            return try invokeStringOperationWithBorrowedHandle(opName, handle: scope.handle) { h in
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
            if err.lowercased().contains("cancel") || err.lowercased().contains("callback") {
                throw SelfwareCoreError.operationCancelled
            }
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
        try voiceCommandCancellableV2(
            transcript: transcript,
            activeAppId: activeAppId,
            onTokenV2: { token in onToken(token) ? 1 : 0 }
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

    private final class StackWorkTrampolineBox {
        let invoke: () -> Void
        init(_ invoke: @escaping () -> Void) {
            self.invoke = invoke
        }
    }

    internal static func executeOn8MiBWorkerStack<R>(_ work: () throws -> R) throws -> R {
        var capturedResult: Result<R, Error>?
        withoutActuallyEscaping(work) { escapableWork in
            let box = StackWorkTrampolineBox {
                capturedResult = Result(catching: escapableWork)
            }
            var attr = pthread_attr_t()
            guard pthread_attr_init(&attr) == 0 else {
                capturedResult = Result(catching: escapableWork)
                return
            }
            defer { _ = pthread_attr_destroy(&attr) }
            _ = pthread_attr_setstacksize(&attr, 8 * 1024 * 1024)
            var thread: pthread_t?
            let unmanaged = Unmanaged.passRetained(box)
            let createRc = pthread_create(
                &thread,
                &attr,
                { rawPtr in
                    let innerBox = Unmanaged<StackWorkTrampolineBox>.fromOpaque(rawPtr).takeRetainedValue()
                    innerBox.invoke()
                    return nil
                },
                unmanaged.toOpaque()
            )
            guard createRc == 0, let spawned = thread else {
                unmanaged.release()
                capturedResult = Result(catching: escapableWork)
                return
            }
            _ = pthread_join(spawned, nil)
        }
        guard let completed = capturedResult else {
            throw SelfwareCoreError.backendError("Worker thread exited without producing result.")
        }
        return try completed.get()
    }

    private static func runOnSynthesisWorker<R>(_ work: () throws -> R) throws -> R {
        var outcome: Result<R, Error>!
        synthesisWorkerQueue.sync {
            outcome = Result {
                try Self.executeOn8MiBWorkerStack(work)
            }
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
        let scope = try enterFfiScope(ensureActiveVaultForWrite: true)
        defer { scope.box.leaveCall(kind: .ffi) }
        let capturedBox = scope.box
        let capturedRegistry = callbackRegistry
        let startEpoch = capturedRegistry.urgentCancelEpoch
        let box = TokenCallbackBox(
            handler: { token in
                onToken?(token)
                return true
            },
            isExternallyCancelled: {
                capturedRegistry.urgentCancelEpoch != startEpoch
                    || capturedRegistry.isClientClosed
                    || capturedBox.closing
                    || capturedBox.isDestroyed
            },
            onEnterCallback: { _ = capturedBox.tryEnterCall(kind: .callback) },
            onLeaveCallback: { capturedBox.leaveCall(kind: .callback) }
        )
        let reservedOpId = Self.extractReservedOpId(fromUxContextJson: uxContextJson)
        let cbId = registerTokenCallbackBox(box, preferredOperationId: reservedOpId)
        defer { unregisterTokenCallbackBox(cbId) }
        let json: String
        if let v2Fn = DynamicMobileCAbi.voiceCommandWithContextV2 {
            json = try withExtendedLifetime(box) {
                let userData = Unmanaged.passUnretained(box).toOpaque()
                return try invokeStringOperationWithBorrowedHandle(
                    "sw_mobile_voice_command_with_context_v2",
                    handle: scope.handle
                ) { h in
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
                return try invokeStringOperationWithBorrowedHandle(
                    "sw_mobile_voice_command_with_context",
                    handle: scope.handle
                ) { h in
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
            json = try invokeStringOperationWithBorrowedHandle(
                "sw_mobile_voice_command_with_context",
                handle: scope.handle
            ) { h in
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

    private static let integerWidgetFieldKeys: Set<String> = [
        "current_day",
        "last_review_day",
        "due_day",
        "fsrs_grade",
        "grade",
        "rating",
        "prev_reps",
        "reps",
        "prev_lapses",
        "lapses",
        "expected_data_revision",
    ]

    private static let forwardedTopLevelWidgetStringKeys: Set<String> = [
        "stability_field",
        "difficulty_field",
        "due_field",
        "reps_field",
        "lapses_field",
        "last_review_field",
        "field",
        "selected",
        "status_field",
        "record_id",
        "key_field",
    ]

    private static let forwardedTopLevelWidgetFloatKeys: Set<String> = [
        "min",
        "max",
        "step",
        "prev_stability_days",
        "prev_difficulty",
        "elapsed_days",
    ]

    private static func coerceExactUint64(_ val: JsonValue?) -> UInt64? {
        guard let val else { return nil }
        switch val {
        case .number(let d):
            guard d.isFinite, d >= 0, d <= Double(UInt64.max) else { return nil }
            return UInt64(floor(d))
        case .string(let s):
            let trimmed = s.trimmingCharacters(in: .whitespacesAndNewlines)
            if let u = UInt64(trimmed) { return u }
            if let d = Double(trimmed), d.isFinite, d >= 0, d <= Double(UInt64.max) {
                return UInt64(floor(d))
            }
            return nil
        default:
            return nil
        }
    }

    /// Deterministically builds and validates canonical `ActionDispatchRequest` JSON via `sw_mobile_build_widget_action_json`
    /// (requiring explicit live `expectedVersion` & `opGeneration`, serializing `current_day` as integer `UInt64`,
    /// and forwarding all top-level widget metadata fields across all 28 widgets; `P1/P2 #8`).
    public static func buildWidgetActionJson(
        appId: String,
        expectedVersion: Int,
        opGeneration: UInt64,
        clientOpId: UInt64? = nil,
        actionId: String,
        inputs: [String: JsonValue],
        searchQuery: String? = nil,
        activeTab: String? = nil,
        widgetKind: String? = nil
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
        guard opGeneration >= 1 else {
            throw SelfwareCoreError.decodingFailed(
                operation: "sw_mobile_build_widget_action_json",
                detail: "op_generation must be >= 1"
            )
        }
        try screenJsonInputsForSsrf(inputs)

        let resolvedWidgetKind: String? = {
            if let explicit = widgetKind?.trimmingCharacters(in: .whitespacesAndNewlines), !explicit.isEmpty {
                return explicit
            }
            if case .string(let fromInputs) = inputs["widget_kind"] {
                let trimmed = fromInputs.trimmingCharacters(in: .whitespacesAndNewlines)
                if !trimmed.isEmpty {
                    return trimmed
                }
            }
            return nil
        }()

        let customRepsField = inputs["reps_field"]?.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        let customLapsesField = inputs["lapses_field"]?.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        let customLastReviewField = inputs["last_review_field"]?.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        let customDueField = inputs["due_field"]?.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)

        var dynamicIntKeys = integerWidgetFieldKeys
        for custom in [customRepsField, customLapsesField, customLastReviewField, customDueField] {
            if let custom, !custom.isEmpty {
                dynamicIntKeys.insert(custom)
            }
        }

        var serializedInputs: [String: Any] = [:]
        for (key, value) in inputs {
            if case .null = value, (key == "prev_stability_days" || key == "prev_difficulty") {
                // Omit nil/null optional pre-review FSRS-5 fields so Rust's finite-number field validator
                // accepts unreviewed cards while deserializing `Option<f64>` as `None`.
                continue
            }
            if dynamicIntKeys.contains(key), let exactUint = coerceExactUint64(value) {
                serializedInputs[key] = NSNumber(value: exactUint)
            } else {
                serializedInputs[key] = value.toFoundationObject()
            }
        }
        if let resolvedWidgetKind, serializedInputs["widget_kind"] == nil {
            serializedInputs["widget_kind"] = resolvedWidgetKind
        }

        // Persist `last_review_day` (and custom `last_review_field`) as exact integer `current_day` on FlashcardDeck reviews (`P1/P2 #8`).
        if resolvedWidgetKind == "FlashcardDeck",
           let currentDayUint = coerceExactUint64(inputs["current_day"])
        {
            let dayNumber = NSNumber(value: currentDayUint)
            serializedInputs["current_day"] = dayNumber
            serializedInputs["last_review_day"] = dayNumber
            if let customLastReviewField, !customLastReviewField.isEmpty {
                serializedInputs[customLastReviewField] = dayNumber
            }
        }

        var reqMap: [String: Any] = [
            "app_id": trimmedApp,
            "expected_version": expectedVersion,
            "op_generation": opGeneration,
            "action_id": trimmedAction,
            "inputs": serializedInputs,
        ]
        if let clientOpId, clientOpId >= 1 {
            reqMap["client_op_id"] = NSNumber(value: clientOpId)
        }
        if let resolvedWidgetKind {
            reqMap["widget_kind"] = resolvedWidgetKind
        }
        if let searchQuery {
            reqMap["search_query"] = searchQuery
        }
        if let activeTab {
            reqMap["active_tab"] = activeTab
        }

        // Forward all top-level widget metadata fields (`P1/P2 #8`):
        for strKey in forwardedTopLevelWidgetStringKeys {
            if case .string(let rawStr) = inputs[strKey] {
                let trimmed = rawStr.trimmingCharacters(in: .whitespacesAndNewlines)
                if !trimmed.isEmpty {
                    reqMap[strKey] = trimmed
                }
            }
        }
        for floatKey in forwardedTopLevelWidgetFloatKeys {
            if let d = inputs[floatKey]?.doubleValue, d.isFinite {
                reqMap[floatKey] = d
            }
        }
        if let val = inputs["value"] {
            if case .null = val {
                // omit explicit null top-level scalar value
            } else {
                reqMap["value"] = val.toFoundationObject()
            }
        }
        if case .array(let optArr) = inputs["options"] {
            let strings = optArr.map(\.stringValue).filter { !$0.isEmpty }
            if !strings.isEmpty {
                reqMap["options"] = strings
            }
        } else if case .array(let colArr) = inputs["columns"] {
            let strings = colArr.map(\.stringValue).filter { !$0.isEmpty }
            if !strings.isEmpty {
                reqMap["options"] = strings
            }
        }
        if reqMap["selected"] == nil, case .string(let targetCol) = inputs["target_column"], !targetCol.isEmpty {
            reqMap["selected"] = targetCol
        }
        if let checkedVal = inputs["checked"]?.boolValue {
            reqMap["checked"] = checkedVal
        }
        if let gradeUint = coerceExactUint64(inputs["fsrs_grade"] ?? inputs["grade"] ?? inputs["rating"]),
           (1...4).contains(gradeUint)
        {
            reqMap["fsrs_grade"] = NSNumber(value: UInt8(gradeUint))
        }
        if let repsUint = coerceExactUint64(inputs["prev_reps"]) {
            reqMap["prev_reps"] = NSNumber(value: UInt32(min(repsUint, UInt64(UInt32.max))))
        }
        if let lapsesUint = coerceExactUint64(inputs["prev_lapses"]) {
            reqMap["prev_lapses"] = NSNumber(value: UInt32(min(lapsesUint, UInt64(UInt32.max))))
        }
        if let currentDayUint = coerceExactUint64(inputs["current_day"]) {
            reqMap["current_day"] = NSNumber(value: currentDayUint)
        }
        if let expectedRevUint = coerceExactUint64(inputs["expected_data_revision"]) {
            reqMap["expected_data_revision"] = NSNumber(value: expectedRevUint)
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
                    return Self.enrichBuiltWidgetActionPayload(
                        in: payloadJson,
                        widgetKind: resolvedWidgetKind,
                        clientOpId: clientOpId,
                        extraInputs: serializedInputs
                    )
                }
                if var nestedObj = (obj["payload"] as? [String: Any]) ?? (obj["request"] as? [String: Any]) {
                    if let resolvedWidgetKind, nestedObj["widget_kind"] == nil {
                        nestedObj["widget_kind"] = resolvedWidgetKind
                    }
                    let nestedData = try JSONSerialization.data(withJSONObject: nestedObj, options: [.sortedKeys])
                    if let str = String(data: nestedData, encoding: .utf8) {
                        return Self.enrichBuiltWidgetActionPayload(
                            in: str,
                            widgetKind: resolvedWidgetKind,
                            clientOpId: clientOpId,
                            extraInputs: serializedInputs
                        )
                    }
                }
                if obj["action_id"] != nil {
                    return Self.enrichBuiltWidgetActionPayload(
                        in: raw,
                        widgetKind: resolvedWidgetKind,
                        clientOpId: clientOpId,
                        extraInputs: serializedInputs
                    )
                }
            }
            return Self.enrichBuiltWidgetActionPayload(
                in: raw,
                widgetKind: resolvedWidgetKind,
                clientOpId: clientOpId,
                extraInputs: serializedInputs
            )
        }

        return reqJson
    }

    private static func enrichBuiltWidgetActionPayload(
        in jsonString: String,
        widgetKind: String?,
        clientOpId: UInt64? = nil,
        extraInputs: [String: Any]
    ) -> String {
        guard let data = jsonString.data(using: .utf8),
              var obj = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
        else {
            return jsonString
        }
        var mutated = false
        if let clientOpId, clientOpId >= 1, obj["client_op_id"] == nil {
            obj["client_op_id"] = NSNumber(value: clientOpId)
            mutated = true
        }
        if let widgetKind, !widgetKind.isEmpty {
            if obj["widget_kind"] == nil {
                obj["widget_kind"] = widgetKind
                mutated = true
            }
            if var innerInputs = obj["inputs"] as? [String: Any], innerInputs["widget_kind"] == nil {
                innerInputs["widget_kind"] = widgetKind
                obj["inputs"] = innerInputs
                mutated = true
            }
        }
        if var innerInputs = obj["inputs"] as? [String: Any] {
            // Preserve custom FSRS `reps_field` / `lapses_field` / `last_review_field` / `last_review_day` updates when Rust built standard keys.
            if widgetKind == "FlashcardDeck" {
                if let lastRevDay = extraInputs["last_review_day"], innerInputs["last_review_day"] == nil {
                    innerInputs["last_review_day"] = lastRevDay
                    mutated = true
                }
                if let customLastRev = extraInputs["last_review_field"] as? String,
                   !customLastRev.isEmpty,
                   let dayVal = extraInputs["last_review_day"] ?? extraInputs["current_day"],
                   innerInputs[customLastRev] == nil
                {
                    innerInputs[customLastRev] = dayVal
                    mutated = true
                }
                if let customReps = extraInputs["reps_field"] as? String,
                   !customReps.isEmpty,
                   let builtReps = innerInputs["reps"],
                   innerInputs[customReps] == nil
                {
                    innerInputs[customReps] = builtReps
                    mutated = true
                }
                if let customLapses = extraInputs["lapses_field"] as? String,
                   !customLapses.isEmpty,
                   let builtLapses = innerInputs["lapses"],
                   innerInputs[customLapses] == nil
                {
                    innerInputs[customLapses] = builtLapses
                    mutated = true
                }
            }
            for preserveKey in [
                "stability_field",
                "difficulty_field",
                "due_field",
                "reps_field",
                "lapses_field",
                "last_review_field",
                "current_day",
            ] {
                if let val = extraInputs[preserveKey], innerInputs[preserveKey] == nil {
                    innerInputs[preserveKey] = val
                    mutated = true
                }
            }
            if mutated {
                obj["inputs"] = innerInputs
            }
        }
        guard mutated,
              let reencoded = try? JSONSerialization.data(withJSONObject: obj, options: [.sortedKeys]),
              let reencodedStr = String(data: reencoded, encoding: .utf8)
        else {
            return jsonString
        }
        return reencodedStr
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

    /// Dispatches a fenced interactive widget action (`(opGeneration, clientOpId, appId, expectedVersion, widgetKind)`) via
    /// `sw_mobile_build_widget_action_json` + `sw_mobile_dispatch_action` (`P0 #2` & `P2 #10c`).
    public func dispatchFencedWidgetAction(
        appId: String,
        expectedVersion: Int,
        opGeneration: UInt64,
        clientOpId: UInt64? = nil,
        actionId: String,
        inputs: [String: JsonValue],
        searchQuery: String? = nil,
        activeTab: String? = nil,
        widgetKind: String? = nil
    ) throws -> ActionDispatchResult {
        let liveCoreGen = currentRuntimeOpGeneration
        guard opGeneration == liveCoreGen else {
            throw SelfwareCoreError.backendError(
                "Stale op_generation fence: expected \(liveCoreGen), got \(opGeneration)"
            )
        }
        let payloadJson = try Self.buildWidgetActionJson(
            appId: appId,
            expectedVersion: expectedVersion,
            opGeneration: opGeneration,
            clientOpId: clientOpId,
            actionId: actionId,
            inputs: inputs,
            searchQuery: searchQuery,
            activeTab: activeTab,
            widgetKind: widgetKind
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

    // MARK: - Lock-Free Pre-Start Operation Reservation & Smart Coach Control Plane (`P0 #1` & `P1`)

    private func invokeCoachControlActionJson(_ payload: [String: Any]) -> [String: Any]? {
        guard let reqData = try? JSONSerialization.data(withJSONObject: payload, options: [.sortedKeys]),
              let reqJson = String(data: reqData, encoding: .utf8),
              let box = currentActiveHandleBox(),
              let rawHandle = box.tryEnterCall(kind: .urgent)
        else {
            return nil
        }
        defer { box.leaveCall(kind: .urgent) }
        guard let ownedPtr = reqJson.withCString({ cReq in
            sw_mobile_smart_coach_turn_json(rawHandle, cReq)
        }) else {
            return nil
        }
        let raw: String
        do {
            defer { sw_mobile_free_string(ownedPtr) }
            raw = String(cString: ownedPtr)
        }
        recordRuntimeOpGenerationIfPresent(in: raw)
        guard let data = raw.data(using: .utf8),
              let obj = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
        else {
            return nil
        }
        return obj
    }

    private func invokeDirectReserveOperationJsonIfPresent(kind: String) -> [String: Any]? {
        typealias ReserveOpFn = @convention(c) (OpaquePointer?, UnsafePointer<CChar>?) -> UnsafeMutablePointer<CChar>?
        guard let sym = SelfwareDynamicFfiSymbols.lookupSymbol("sw_mobile_reserve_operation_json"),
              let reqData = try? JSONSerialization.data(withJSONObject: ["kind": kind], options: [.sortedKeys]),
              let reqJson = String(data: reqData, encoding: .utf8),
              let box = currentActiveHandleBox(),
              let rawHandle = box.tryEnterCall(kind: .urgent)
        else {
            return nil
        }
        defer { box.leaveCall(kind: .urgent) }
        let fn = unsafeBitCast(sym, to: ReserveOpFn.self)
        guard let ownedPtr = reqJson.withCString({ fn(rawHandle, $0) }) else {
            return nil
        }
        let raw: String
        do {
            defer { sw_mobile_free_string(ownedPtr) }
            raw = String(cString: ownedPtr)
        }
        recordRuntimeOpGenerationIfPresent(in: raw)
        guard let data = raw.data(using: .utf8),
              let obj = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
        else {
            return nil
        }
        return obj
    }

    public func reserveOperation(kind: String = NativeOperationKind.voiceCommand.rawValue) -> ReservedOperationReceipt {
        reserveNativeOperation(kind: kind)
    }

    public func reserveNativeOperation(kind: String) -> ReservedOperationReceipt {
        let normalizedKind = kind.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            ? NativeOperationKind.voiceCommand.rawValue
            : kind.trimmingCharacters(in: .whitespacesAndNewlines)
        let directOrCoachObj = invokeDirectReserveOperationJsonIfPresent(kind: normalizedKind)
            ?? invokeCoachControlActionJson([
                "action": "reserve_operation",
                "kind": normalizedKind,
            ])
        if let obj = directOrCoachObj,
           (obj["ok"] as? Bool) == true,
           let rawOpIdVal = obj["op_id"],
           let opId = Self.coerceExactUint64(JsonValue.fromAny(rawOpIdVal)),
           opId > 0
        {
            let gen = obj["op_generation"].flatMap { Self.coerceExactUint64(JsonValue.fromAny($0)) }
                ?? currentRuntimeOpGeneration
            callbackRegistry.noteReservedNativeOpId(opId)
            return ReservedOperationReceipt(
                opId: opId,
                opGeneration: max(1, gen),
                kind: normalizedKind,
                isNativeReserved: true
            )
        }
        opGenLock.lock()
        fallbackReservedOpCounter &+= 1
        let fallbackId = max(1, fallbackReservedOpCounter)
        let cachedGen = max(1, observedRuntimeOpGeneration)
        opGenLock.unlock()
        callbackRegistry.noteReservedNativeOpId(fallbackId)
        return ReservedOperationReceipt(
            opId: fallbackId,
            opGeneration: cachedGen,
            kind: normalizedKind,
            isNativeReserved: false
        )
    }

    public func inspectNativeOperations() -> InspectOperationsReport {
        if let obj = invokeCoachControlActionJson(["action": "inspect_operations"]),
           (obj["ok"] as? Bool) == true
        {
            let gen = obj["op_generation"].flatMap { Self.coerceExactUint64(JsonValue.fromAny($0)) }
                ?? currentRuntimeOpGeneration
            var summaries: [ActiveOperationSummary] = []
            if let rawOps = obj["active_ops"] as? [[String: Any]] {
                for item in rawOps {
                    if let rawIdVal = item["op_id"] ?? item["id"],
                       let opId = Self.coerceExactUint64(JsonValue.fromAny(rawIdVal)),
                       opId > 0
                    {
                        let kind = (item["kind"] as? String) ?? "operation"
                        let cancelled = (item["cancelled"] as? Bool) ?? false
                        summaries.append(ActiveOperationSummary(opId: opId, kind: kind, cancelled: cancelled))
                    }
                }
            }
            return InspectOperationsReport(opGeneration: max(1, gen), activeOps: summaries)
        }
        let localIds = activeStreamingCallbackIds
        return InspectOperationsReport(
            opGeneration: currentRuntimeOpGeneration,
            activeOps: localIds.map { ActiveOperationSummary(opId: $0, kind: "streaming_callback", cancelled: false) }
        )
    }

    public func fetchCoachStripState() -> CoachStripStateSnapshot? {
        guard let obj = invokeCoachControlActionJson(["action": "get_coach_state"]),
              (obj["ok"] as? Bool) != false
        else {
            return nil
        }
        let nestedCoach = (obj["coach_state"] as? [String: Any]) ?? (obj["coach"] as? [String: Any])
        let status = (obj["status"] as? String)
            ?? (nestedCoach?["readiness"] as? String)
            ?? "ready"
        let canUndo = ((obj["can_undo"] as? Bool)
            ?? (obj["undo_available"] as? Bool)
            ?? (nestedCoach?["last_rollback"] != nil))

        var parsedPills: [CoachNextActionPill] = []
        let rawActions = (obj["next_actions"] as? [[String: Any]])
            ?? (nestedCoach?["next_actions"] as? [[String: Any]])
            ?? (obj["pills"] as? [[String: Any]])
            ?? (nestedCoach?["pills"] as? [[String: Any]])
            ?? []
        for (idx, item) in rawActions.prefix(4).enumerated() {
            let id = ((item["action_id"] as? String) ?? (item["id"] as? String) ?? "coach_action_\(idx)")
                .trimmingCharacters(in: .whitespacesAndNewlines)
            let title = ((item["title"] as? String) ?? (item["label"] as? String) ?? "")
                .trimmingCharacters(in: .whitespacesAndNewlines)
            guard !title.isEmpty else { continue }
            let prompt = ((item["prompt"] as? String)
                ?? (item["prompt_or_action"] as? String)
                ?? (item["instruction"] as? String)
                ?? title)
                .trimmingCharacters(in: .whitespacesAndNewlines)
            let cost = ((item["cost"] as? String)
                ?? (item["cost_estimate"] as? String)
                ?? (item["estimated_cost"] as? String)
                ?? "0 B · On-device")
                .trimmingCharacters(in: .whitespacesAndNewlines)
            let privacy = ((item["privacy_impact"] as? String) ?? (item["privacyImpact"] as? String) ?? "0 B egress")
                .trimmingCharacters(in: .whitespacesAndNewlines)
            let undoable = (item["reversible"] as? Bool) ?? (item["supports_undo"] as? Bool) ?? true
            parsedPills.append(
                CoachNextActionPill(
                    id: id.isEmpty ? "coach_action_\(idx)" : id,
                    title: title,
                    prompt: prompt,
                    cost: cost,
                    privacyImpact: privacy,
                    supportsOneTapUndo: undoable
                )
            )
        }

        var pendingProposal: CoachPendingProposal?
        if let propObj = (obj["pending_proposal"] as? [String: Any])
            ?? (obj["proposal"] as? [String: Any])
            ?? (nestedCoach?["current_proposal"] as? [String: Any])
            ?? (nestedCoach?["pending_approval"] as? [String: Any])
        {
            let propId = ((propObj["proposal_id"] as? String) ?? (propObj["id"] as? String) ?? "")
                .trimmingCharacters(in: .whitespacesAndNewlines)
            let propTitle = ((propObj["title"] as? String)
                ?? (propObj["tool_name"] as? String)
                ?? "Pending Action Approval")
                .trimmingCharacters(in: .whitespacesAndNewlines)
            let propSummary = ((propObj["summary"] as? String) ?? (propObj["description"] as? String) ?? propTitle)
                .trimmingCharacters(in: .whitespacesAndNewlines)
            let propStatus = ((propObj["status"] as? String) ?? status)
                .trimmingCharacters(in: .whitespacesAndNewlines)
            let propCost = ((propObj["cost"] as? String)
                ?? (propObj["cost_estimate"] as? String)
                ?? "Local vault write")
                .trimmingCharacters(in: .whitespacesAndNewlines)
            let propPrivacy = ((propObj["privacy_impact"] as? String) ?? "0 B egress")
                .trimmingCharacters(in: .whitespacesAndNewlines)
            if !propId.isEmpty {
                pendingProposal = CoachPendingProposal(
                    id: propId,
                    title: propTitle,
                    summary: propSummary,
                    cost: propCost,
                    privacyImpact: propPrivacy,
                    status: propStatus
                )
            }
        } else if status == "authorization_pending",
                  let propId = (obj["proposal_id"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !propId.isEmpty
        {
            pendingProposal = CoachPendingProposal(
                id: propId,
                title: (obj["proposal_title"] as? String) ?? "Pending Action Approval",
                summary: (obj["proposal_summary"] as? String) ?? "Confirm before applying this change.",
                cost: (obj["cost"] as? String) ?? "Local vault write",
                privacyImpact: (obj["privacy_impact"] as? String) ?? "0 B egress",
                status: status
            )
        }

        return CoachStripStateSnapshot(
            status: status,
            pills: Array(parsedPills.prefix(4)),
            pendingProposal: pendingProposal,
            canUndoLastAction: canUndo
        )
    }

    public func approveCoachProposal(proposalId: String) throws -> Bool {
        let trimmed = proposalId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return false }
        guard let obj = invokeCoachControlActionJson([
            "action": "approve_proposal",
            "proposal_id": trimmed,
        ]) else {
            return false
        }
        if (obj["ok"] as? Bool) == false {
            if let err = obj["error"] as? String, !err.isEmpty {
                throw SelfwareCoreError.backendError(err)
            }
            return false
        }
        return true
    }

    public func dismissCoachNextAction(actionId: String) -> Bool {
        let trimmed = actionId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return false }
        if let obj = invokeCoachControlActionJson([
            "action": "dismiss_next_action",
            "action_id": trimmed,
        ]) {
            return (obj["ok"] as? Bool) != false
        }
        return true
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

        var serializedInputs: [String: Any] = [:]
        for (key, value) in sendableInputs {
            if case .null = value, (key == "prev_stability_days" || key == "prev_difficulty") {
                continue
            }
            serializedInputs[key] = value.toFoundationObject()
        }

        var payloadObj: [String: Any] = [
            "action_id": actionId,
            "inputs": serializedInputs,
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
        try buildOrEditMicroAppV2(
            appId: appId,
            voiceInstruction: voiceInstruction,
            neuralBundleJson: neuralBundleJson,
            onTokenV2: { token in onToken(token) ? 1 : 0 }
        )
    }

    /// Streams declarative `MicroAppBundle` synthesis tokens with direct `SwMobileTokenCallbackV2` `Int32` status (`1` continue, `0` cancel, `< 0` error; `P1 #7`).
    public func buildOrEditMicroAppV2(
        appId: String,
        voiceInstruction: String,
        neuralBundleJson: String? = nil,
        onTokenV2: @escaping (String) -> Int32
    ) throws -> MicroAppBundle {
        let scope = try enterFfiScope(ensureActiveVaultForWrite: true)
        defer { scope.box.leaveCall(kind: .ffi) }
        let capturedBox = scope.box
        let capturedRegistry = callbackRegistry
        let startEpoch = capturedRegistry.urgentCancelEpoch
        let box = TokenCallbackBox(
            handlerV2: onTokenV2,
            isExternallyCancelled: {
                capturedRegistry.urgentCancelEpoch != startEpoch
                    || capturedRegistry.isClientClosed
                    || capturedBox.closing
                    || capturedBox.isDestroyed
            },
            onEnterCallback: { _ = capturedBox.tryEnterCall(kind: .callback) },
            onLeaveCallback: { capturedBox.leaveCall(kind: .callback) }
        )
        let cbId = registerTokenCallbackBox(box)
        defer { unregisterTokenCallbackBox(cbId) }

        let opName = DynamicMobileCAbi.buildOrEditMicroAppV2 != nil
            ? "sw_mobile_build_or_edit_micro_app_v2"
            : "sw_mobile_build_or_edit_micro_app"
        let json = try withExtendedLifetime(box) {
            let userData = Unmanaged.passUnretained(box).toOpaque()
            return try invokeStringOperationWithBorrowedHandle(opName, handle: scope.handle) { h in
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
        if let env = try? decode(FfiAppsListEnvelope.self, from: json, operation: "sw_mobile_list_micro_apps_json") {
            // IO-8: Propagate per-app FFI/decode failures instead of silently dropping apps via `try?`.
            return try env.apps.map { summary in
                try getMicroApp(appId: summary.id)
            }
        }
        return try decode([MicroAppBundle].self, from: json, operation: "sw_mobile_list_micro_apps_json")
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
        if !json.contains("\"op_generation\"") {
            markRuntimeOpGenerationNeedsRefresh()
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
        _ = syncNativeSessionAndLedgerHealth(from: json, overwriteWhenFieldPresent: true)
        try checkFfiError(json)
        if let env = try? decode(FfiLedgerEnvelope.self, from: json, operation: "sw_mobile_privacy_ledger_json") {
            let ledger = env.ledger.withLiveVaultAttestation()
            if ledger.ledgerDegraded || ledger.isFailClosedBlocked {
                markPrivacyLedgerDegraded(true)
            }
            return ledger
        }
        let ledger = try decode(PrivacyLedger.self, from: json, operation: "sw_mobile_privacy_ledger_json").withLiveVaultAttestation()
        if ledger.ledgerDegraded || ledger.isFailClosedBlocked {
            markPrivacyLedgerDegraded(true)
        }
        return ledger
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
        hardwareEnrollment: BiometricHardwareEnrollment
    ) throws -> MeshPairHandshakeBundle {
        // Require a valid QR-pinned pairing URI (`ep` + 64-hex `pk` + verified `fp`) before staging any pairing handshake.
        let parsedQr = try meshParsePairingUri(pairingUri, unixMs: timestampMs)
        let cleanEndpoint = parsedQr.endpoint.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanDesktopPk = parsedQr.desktopPublicKeyHex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !cleanEndpoint.isEmpty,
              MeshHexCodec.isValidLowerOrUpperHex(cleanDesktopPk, byteCount: 32)
        else {
            throw MeshProtocolError.missingQrPinnedSession(
                "Pairing URI lacks valid QR-pinned desktop Ed25519 public key or endpoint."
            )
        }

        let hw = hardwareEnrollment
        if !hw.provenance.isAllowedForRemoteApprovalRelease {
            throw SelfwareCoreError.untrustedKeyProvenance(hw.provenance.rawValue)
        }
        try hw.verifyPlatformAppAttestBinding(
            expectedDeviceId: deviceId,
            expectedPlatform: platform
        )

        var payloadObj: [String: Any] = [
            "pairing_uri": pairingUri,
            "device_id": deviceId,
            "device_name": deviceName,
            "platform": platform,
        ]
        if timestampMs > 0 {
            payloadObj["timestamp_ms"] = timestampMs
        }
        var hwObj: [String: Any] = [
            "algorithm": hw.algorithm,
            "biometric_pubkey_hex": hw.p256PublicKeyX963Hex,
            "key_provenance": hw.provenance.rawValue,
            "hardware_backed": hw.provenance.isAllowedForRemoteApprovalRelease,
            "attestation_format": hw.attestationFormat,
            "biometric_enrollment_signature_hex": hw.biometricEnrollmentSignatureHex,
        ]
        if let appId = hw.appAttestAppId { hwObj["app_attest_app_id"] = appId }
        if let objB64 = hw.appAttestObjectB64 { hwObj["app_attest_object_b64"] = objB64 }
        if let keyId = hw.appAttestKeyId { hwObj["app_attest_key_id"] = keyId }
        if let clientJson = hw.appAttestClientDataJson { hwObj["app_attest_client_data_json"] = clientJson }
        if let nonceHex = hw.challengeNonceHex { hwObj["challenge_nonce_hex"] = nonceHex }
        payloadObj["hardware_attestation"] = hwObj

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
        let bundle = try decode(MeshPairHandshakeBundle.self, from: json, operation: "sw_mobile_pair_lan_node")
        guard case .string(let bindSig) = bundle.requestBody["biometric_key_bind_sig_hex"],
              !bindSig.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              case .object = bundle.requestBody["biometric_hardware_attestation"]
        else {
            throw SelfwareCoreError.backendError(
                "sw_mobile_pair_lan_node did not return signed biometric_key_bind_sig_hex and nested biometric_hardware_attestation."
            )
        }

        lock.lock()
        qrPinnedSession = QrPinnedMeshSession(
            endpoint: bundle.endpoint,
            desktopPubkeyHex: bundle.desktopPublicKeyHex,
            desktopFingerprintHex: bundle.desktopFingerprintHex,
            deviceId: bundle.deviceId,
            pinnedAtUnixMs: bundle.timestampMs,
            desktopAckVerified: false
        )
        lock.unlock()

        return bundle
    }

    public func signMeshPollHeaders(
        endpoint: String,
        deviceId: String,
        timestampMs: UInt64 = 0
    ) throws -> MeshSignedPollHeaders {
        let normalizedEp = endpoint.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !normalizedEp.isEmpty else {
            throw MeshProtocolError.missingQrPinnedSession(
                "Refusing mesh approval polling without a valid QR-pinned endpoint."
            )
        }
        if let pinned = currentQrPinnedSession {
            guard pinned.isValidPinnedIdentity, pinned.desktopAckVerified else {
                throw MeshProtocolError.missingQrPinnedSession(
                    "Refusing mesh approval polling without an active verified QR-pinned session."
                )
            }
            guard normalizedEp.caseInsensitiveCompare(pinned.endpoint) == .orderedSame else {
                throw MeshProtocolError.missingQrPinnedSession(
                    "Poll endpoint '\(endpoint)' does not match QR-pinned session endpoint '\(pinned.endpoint)'."
                )
            }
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
        if let data = json.data(using: .utf8),
           let env = try? JSONDecoder().decode(FfiErrorEnvelope.self, from: data),
           env.ok == false,
           let errCode = env.error,
           errCode == "desktop_paired_ack_unverified" || errCode == "mesh_device_mismatch"
        {
            throw MeshProtocolError.missingQrPinnedSession(env.detail ?? errCode)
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
        hardwareAssertion: BiometricHardwareAssertion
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
        let isRecognizedDecision = (
            canonicalDecision == "once"
                || canonicalDecision == "approve"
                || canonicalDecision == "allow"
                || canonicalDecision == "approve_once"
                || canonicalDecision == "deny"
                || canonicalDecision == "reject"
        )
        guard isRecognizedDecision else {
            throw MeshProtocolError.decideAckInvalid("Unsupported remote decision '\(decision)'.")
        }
        // P0 #2: Require Secure Enclave hardware assertion AND non-empty Apple App Attest assertion
        // on BOTH `"once"` AND `"deny"` decisions!
        let hw = hardwareAssertion
        if !hw.provenance.isAllowedForRemoteApprovalRelease {
            throw SelfwareCoreError.untrustedKeyProvenance(hw.provenance.rawValue)
        }
        guard let rawAssertionB64 = hw.appAttestAssertionB64?.trimmingCharacters(in: .whitespacesAndNewlines),
              !rawAssertionB64.isEmpty,
              let decodedAssertion = Data(base64Encoded: rawAssertionB64),
              !decodedAssertion.isEmpty
        else {
            throw MeshProtocolError.appAttestFailed(
                "Missing or invalid Base64 app_attest_assertion_b64 for remote approval decision '\(canonicalDecision)' (mandatory on both 'once' and 'deny')."
            )
        }

        var payloadObj: [String: Any] = [
            "approval_id": approvalId,
            "payload_sha256": payloadSha256,
            "decision": decision,
            "biometric_modality": hw.biometricModality.isEmpty ? biometricModality : hw.biometricModality,
            "device_id": deviceId,
            "endpoint": resolvedEndpoint,
            "biometric_key_algorithm": hw.algorithm,
            "biometric_p256_pubkey_hex": hw.p256PublicKeyX963Hex,
            "biometric_p256_spki_hex": hw.p256PublicKeyDerHex,
            "biometric_p256_sig_der_hex": hw.signatureDerHex,
            "biometric_p256_sig_raw_hex": hw.signatureRawHex,
            "biometric_assertion_p256_sig_hex": hw.signatureDerHex,
            "key_provenance": hw.provenance.rawValue,
            "hardware_backed": hw.provenance.isAllowedForRemoteApprovalRelease,
            "app_attest_assertion_b64": rawAssertionB64,
        ]
        if timestampMs > 0 {
            payloadObj["timestamp_ms"] = timestampMs
        }
        if let nonce = biometricChallengeNonce, !nonce.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            payloadObj["biometric_challenge_nonce"] = nonce.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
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
        let decodedBundle = try decode(MeshApprovalDecisionBundle.self, from: json, operation: "sw_mobile_decide_remote_approval")
        if decodedBundle.requestBody["app_attest_assertion_b64"] == nil {
            var body = decodedBundle.requestBody
            body["app_attest_assertion_b64"] = .string(rawAssertionB64)
            return MeshApprovalDecisionBundle(
                approvalId: decodedBundle.approvalId,
                decision: decodedBundle.decision,
                biometricModality: decodedBundle.biometricModality,
                deviceId: decodedBundle.deviceId,
                devicePublicKeyHex: decodedBundle.devicePublicKeyHex,
                timestampMs: decodedBundle.timestampMs,
                requestBody: body,
                cloudBytesSent: decodedBundle.cloudBytesSent
            )
        }
        return decodedBundle
    }

    @discardableResult
    public func recordNetworkOutcome(_ outcome: NetworkSocketOutcome) throws -> PrivacyLedger? {
        let hasDecideAck = !(outcome.decideResponseJson?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ?? true)
        let hasPollAck = !(outcome.pollResponseJson?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ?? true)
        let hasDesktopSig = !(outcome.desktopSignatureHex?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ?? true)
        let urlLower = outcome.url.lowercased()
        let hasPairingAck = hasDesktopSig
            && !hasDecideAck
            && !hasPollAck
            && !urlLower.contains("/api/mesh/approvals")
            && !urlLower.contains("/api/mesh/offload")

        if hasPairingAck || hasDecideAck || hasPollAck {
            guard let pinned = currentQrPinnedSession, pinned.isValidPinnedIdentity else {
                throw MeshProtocolError.missingQrPinnedSession(
                    "Refusing desktop signed mesh ack without an active QR-pinned session."
                )
            }
            if (hasDecideAck || hasPollAck) && !pinned.desktopAckVerified {
                throw MeshProtocolError.missingQrPinnedSession(
                    "Refusing /approvals or /decide ack verification before desktop pairing ack is verified."
                )
            }
            if let suppliedDesktopPk = outcome.desktopPublicKeyHex?.trimmingCharacters(in: .whitespacesAndNewlines),
               !suppliedDesktopPk.isEmpty,
               suppliedDesktopPk.caseInsensitiveCompare(pinned.desktopPubkeyHex) != .orderedSame
            {
                throw MeshProtocolError.desktopPublicKeyMismatch(
                    expected: pinned.desktopPubkeyHex,
                    actual: suppliedDesktopPk
                )
            }
        }

        guard let recordFn = DynamicMobileCAbi.recordNetworkOutcome else {
            markPrivacyLedgerDegraded(true)
            if hasPairingAck || hasDecideAck || hasPollAck {
                if hasPairingAck {
                    lock.lock()
                    qrPinnedSession?.desktopAckVerified = false
                    lock.unlock()
                }
                throw MeshProtocolError.desktopSignatureInvalid(
                    "Native sw_mobile_record_network_outcome symbol unavailable; refusing unverified desktop mesh ack."
                )
            }
            return nil
        }
        let lowerPurpose = outcome.purpose.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let isMeshPurpose = lowerPurpose.hasPrefix("mesh_")
            || lowerPurpose.hasPrefix("lan_")
            || lowerPurpose == "sovereign_lan_control"
            || lowerPurpose == "desktop_lan_pair"
            || lowerPurpose == "mesh"
            || lowerPurpose == "lan"
        var payloadObj: [String: Any] = [
            "purpose": outcome.purpose,
            "endpoint": outcome.url,
            "url": outcome.url,
            "method": outcome.method,
            "tx_bytes": outcome.txBytes,
            "estimated_header_tx_bytes": outcome.estimatedHeaderTxBytes,
            "measured_body_tx_bytes": outcome.measuredBodyTxBytes,
            "rx_bytes": outcome.rxBytes,
            "tx_accounting_basis": outcome.txAccountingBasis,
            "os_socket_measured": false,
            "blocked": outcome.blocked,
            "egress_blocked": outcome.blocked,
            "hard_locked": outcome.hardLocked,
        ]
        // P1 #6: Omit `lan_bytes_*` on all non-LAN purposes!
        if isMeshPurpose {
            payloadObj["lan_bytes_sent"] = outcome.txBytes
            payloadObj["lan_bytes_received"] = outcome.rxBytes
        }
        if let unlockDl = outcome.unlockVerifiedDownloadWindow {
            payloadObj["unlock_verified_download_window"] = unlockDl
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
        if let tlsSummary = outcome.tlsPeerCertificateSummary {
            payloadObj["tls_peer_certificate_summary"] = tlsSummary
        }
        if let decideResp = outcome.decideResponseJson {
            if let data = decideResp.data(using: .utf8),
               let jsonObj = try? JSONSerialization.jsonObject(with: data)
            {
                payloadObj["decide_response_json"] = jsonObj
            } else {
                payloadObj["decide_response_json"] = decideResp
            }
        }
        if let expectedApprovalId = outcome.expectedApprovalId {
            payloadObj["expected_approval_id"] = expectedApprovalId
        }
        if let expectedDecision = outcome.expectedDecision {
            payloadObj["expected_decision"] = expectedDecision
        }
        if let expectedPayloadSha256 = outcome.expectedPayloadSha256 {
            payloadObj["expected_payload_sha256"] = expectedPayloadSha256
        }
        if let expectedApprovalExpiresAtMs = outcome.expectedApprovalExpiresAtMs {
            payloadObj["expected_approval_expires_at_ms"] = NSNumber(value: expectedApprovalExpiresAtMs)
        }
        if let clientNowUnixMs = outcome.clientNowUnixMs {
            payloadObj["client_now_unix_ms"] = NSNumber(value: clientNowUnixMs)
        }
        if let pollResp = outcome.pollResponseJson {
            if let data = pollResp.data(using: .utf8),
               let jsonObj = try? JSONSerialization.jsonObject(with: data)
            {
                payloadObj["poll_response_json"] = jsonObj
            } else {
                payloadObj["poll_response_json"] = pollResp
            }
        }
        if let expectedPollRequestTimestampMs = outcome.expectedPollRequestTimestampMs {
            payloadObj["expected_poll_request_timestamp_ms"] = NSNumber(value: expectedPollRequestTimestampMs)
        }

        let payloadData = try JSONSerialization.data(withJSONObject: payloadObj, options: [])
        guard let payloadJson = String(data: payloadData, encoding: .utf8) else {
            markPrivacyLedgerDegraded(true)
            throw SelfwareCoreError.decodingFailed(
                operation: "sw_mobile_record_network_outcome",
                detail: "UTF-8 request encoding failed"
            )
        }
        let json: String
        do {
            json = try invokeStringOperation("sw_mobile_record_network_outcome") { h in
                payloadJson.withCString { ptr in
                    recordFn(h, ptr)
                }
            }
        } catch {
            markPrivacyLedgerDegraded(true)
            throw error
        }
        let parsedObj = json.data(using: .utf8).flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] }
        let nativeOk = (parsedObj?["ok"] as? Bool) ?? false
        let pairedAckVerified = (parsedObj?["paired_ack_verified"] as? Bool) ?? false
        let decideAckVerified = (parsedObj?["decide_ack_verified"] as? Bool) ?? false
        let pollAckVerified = (parsedObj?["poll_ack_verified"] as? Bool) ?? false
        let syncedNative = syncNativeSessionAndLedgerHealth(from: json, overwriteWhenFieldPresent: false)

        if hasPairingAck {
            let nativeSessionConfirmsAck: Bool
            if syncedNative.foundSessionField {
                nativeSessionConfirmsAck = (syncedNative.session?.desktopAckVerified == true)
            } else {
                nativeSessionConfirmsAck = pairedAckVerified
            }
            guard nativeOk && pairedAckVerified && nativeSessionConfirmsAck else {
                lock.lock()
                if let nativeSession = syncedNative.session {
                    qrPinnedSession = nativeSession
                } else if qrPinnedSession?.desktopAckVerified == true {
                    qrPinnedSession = nil
                } else {
                    qrPinnedSession?.desktopAckVerified = false
                }
                lock.unlock()
                let errDetail = (parsedObj?["detail"] as? String)
                    ?? (parsedObj?["error"] as? String)
                    ?? "Native sw_mobile_record_network_outcome did not confirm paired_ack_verified == true."
                throw MeshProtocolError.desktopSignatureInvalid(errDetail)
            }
            lock.lock()
            if let nativeSession = syncedNative.session {
                qrPinnedSession = nativeSession
            } else {
                qrPinnedSession?.desktopAckVerified = true
            }
            lock.unlock()
        } else if hasDecideAck {
            if syncedNative.foundSessionField, let nativeSession = syncedNative.session {
                lock.lock()
                qrPinnedSession = nativeSession
                lock.unlock()
            }
            guard nativeOk && decideAckVerified else {
                let errDetail = (parsedObj?["detail"] as? String)
                    ?? (parsedObj?["error"] as? String)
                    ?? "Native sw_mobile_record_network_outcome did not confirm decide_ack_verified == true."
                throw MeshProtocolError.decideAckInvalid(errDetail)
            }
        } else if hasPollAck {
            if syncedNative.foundSessionField, let nativeSession = syncedNative.session {
                lock.lock()
                qrPinnedSession = nativeSession
                lock.unlock()
            }
            guard nativeOk && pollAckVerified else {
                let errDetail = (parsedObj?["detail"] as? String)
                    ?? (parsedObj?["error"] as? String)
                    ?? "Native sw_mobile_record_network_outcome did not confirm poll_ack_verified == true."
                throw MeshProtocolError.desktopSignatureInvalid(errDetail)
            }
        } else {
            if syncedNative.foundSessionField {
                lock.lock()
                if let nativeSession = syncedNative.session {
                    qrPinnedSession = nativeSession
                } else if qrPinnedSession?.desktopAckVerified == true {
                    qrPinnedSession = nil
                } else {
                    qrPinnedSession?.desktopAckVerified = false
                }
                lock.unlock()
            }
            do {
                try checkFfiError(json)
            } catch {
                markPrivacyLedgerDegraded(true)
                throw error
            }
        }
        if let env = try? decode(FfiLedgerEnvelope.self, from: json, operation: "sw_mobile_record_network_outcome") {
            let ledger = env.ledger.withLiveVaultAttestation()
            if ledger.ledgerDegraded || ledger.isFailClosedBlocked {
                markPrivacyLedgerDegraded(true)
            }
            return ledger
        }
        let ledger = (try? decode(PrivacyLedger.self, from: json, operation: "sw_mobile_record_network_outcome"))?.withLiveVaultAttestation()
        if let ledger, ledger.ledgerDegraded || ledger.isFailClosedBlocked {
            markPrivacyLedgerDegraded(true)
        }
        return ledger
    }

    public func onLifecycleEvent(_ event: MobileLifecycleEvent, thermalLevel: MobileThermalLevel) {
        // Dispatch lock-free urgent notification immediately so main-thread scenePhase transitions
        // never stall behind long-running background synthesis calls (`P1 #5`).
        if event == .background || event == .memoryWarning {
            cancelAllActiveTokenCallbacks()
            _ = cancelActiveOperation()
        }
        let urgentCode: UrgentLifecycleCode
        switch event {
        case .foreground:
            urgentCode = .active
        case .background:
            urgentCode = .background
        case .memoryWarning, .thermalChange:
            urgentCode = callbackRegistry.lastObservedLifecycleCode
        }
        _ = notifyLifecycleUrgent(lifecycleCode: urgentCode, thermalCode: thermalLevel)

        // Forward synchronous lifecycle call when `NativeHandleBox` is live without blocking on `self.lock`.
        if let box = currentActiveHandleBox(), let active = box.tryEnterCall(kind: .ffi) {
            defer { box.leaveCall(kind: .ffi) }
            _ = sw_mobile_on_lifecycle_event(active, UInt32(event.rawValue))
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
        let scope = try enterFfiScope(ensureActiveVaultForWrite: false)
        defer { scope.box.leaveCall(kind: .ffi) }
        guard let ownedPtr = sw_mobile_health_wipe_all_json(scope.handle) else {
            throw SelfwareCoreError.nullResponse(operation: "sw_mobile_health_wipe_all_json")
        }
        defer {
            sw_mobile_free_string(ownedPtr)
        }
        let json = String(cString: ownedPtr)
        try checkFfiError(json)
        let response = try decode(HealthWipeResponse.self, from: json, operation: "sw_mobile_health_wipe_all_json")
        lock.lock()
        isVaultWiped = true
        loadedModelsDirectory = nil
        vaultKeyBackedByKeychain = false
        qrPinnedSession = nil
        lock.unlock()
        try keychain.deleteKey(fallbackFileURL: Self.developmentFallbackKeyURL(in: vaultDirectory))
        _ = SocialAirlockKeychainTokenStore().deleteAllTokens()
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
    /// artifacts (`sw_mobile_evaluate_model_compatibility_json`), applying user-configured `maxContext`
    /// and `kvPrecision` (`P1 #9e`).
    public func evaluateModelCompatibility(
        probeOverrideJson: String? = nil,
        modelsDir: URL? = nil,
        contextLen: UInt32? = nil
    ) throws -> ModelCompatibilityReport {
        let resolvedDirPath = modelsDir?.path ?? modelsDirectory.path
        lock.lock()
        let configuredMaxCtx = maxContext
        let configuredKv = kvPrecision
        lock.unlock()
        let effectiveContextLen = max(512, contextLen ?? configuredMaxCtx)
        let json = try invokeStringOperation("sw_mobile_evaluate_model_compatibility_json") { h in
            Self.applyRuntimeBudgetsDirectly(
                to: h,
                maxContext: effectiveContextLen,
                kvPrecision: configuredKv
            )
            let withOverride: (UnsafePointer<CChar>?) -> UnsafeMutablePointer<CChar>? = { overridePtr in
                if !resolvedDirPath.isEmpty {
                    return resolvedDirPath.withCString { dirPtr in
                        sw_mobile_evaluate_model_compatibility_json(h, overridePtr, dirPtr, effectiveContextLen)
                    }
                } else {
                    return sw_mobile_evaluate_model_compatibility_json(h, overridePtr, nil, effectiveContextLen)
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

    /// Runs live hardware & memory diagnostics via `sw_mobile_probe_device_json` (`IO-1`).
    public func diagnoseHardware() throws -> DeviceProbeReport {
        try probeDevice()
    }

    /// Selects/switches the active local model tier via `sw_mobile_select_clinical_model_tier_json` (`IO-1`).
    public func switchModelTier(probeJson: String? = nil) throws -> ClinicalModelTierDecision {
        try selectClinicalModelTier(probeJson: probeJson)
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

    private func rollbackFreshHandleToWipedState(_ active: OpaquePointer) {
        if let ptr = sw_mobile_health_wipe_all_json(active) {
            sw_mobile_free_string(ptr)
        }
        try? keychain.deleteKey(fallbackFileURL: Self.developmentFallbackKeyURL(in: vaultDirectory))
        lock.lock()
        isVaultWiped = true
        vaultKeyBackedByKeychain = false
        loadedModelsDirectory = nil
        qrPinnedSession = nil
        lock.unlock()
    }

    private func invokeVaultWriteDecodedOperation<T: Decodable>(
        _ operation: String,
        responseType: T.Type,
        body: (OpaquePointer) -> UnsafeMutablePointer<CChar>?
    ) throws -> T {
        let scope = try enterFfiScope(ensureActiveVaultForWrite: true)
        defer { scope.box.leaveCall(kind: .ffi) }
        guard let ownedPtr = body(scope.handle) else {
            if scope.wasWiped {
                rollbackFreshHandleToWipedState(scope.handle)
            }
            throw SelfwareCoreError.nullResponse(operation: operation)
        }
        let json: String
        do {
            defer { sw_mobile_free_string(ownedPtr) }
            json = String(cString: ownedPtr)
        }
        recordRuntimeOpGenerationIfPresent(in: json)
        do {
            try checkFfiError(json)
            return try decode(T.self, from: json, operation: operation)
        } catch {
            if scope.wasWiped {
                rollbackFreshHandleToWipedState(scope.handle)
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

    private func invokeStringOperationWithBorrowedHandle(
        _ operation: String,
        handle: OpaquePointer,
        body: (OpaquePointer) -> UnsafeMutablePointer<CChar>?
    ) throws -> String {
        guard let ownedPtr = body(handle) else {
            throw SelfwareCoreError.nullResponse(operation: operation)
        }
        defer {
            sw_mobile_free_string(ownedPtr)
        }
        let json = String(cString: ownedPtr)
        recordRuntimeOpGenerationIfPresent(in: json)
        return json
    }

    internal func invokeStringOperation(
        _ operation: String,
        ensureActiveVaultForWrite: Bool = false,
        body: (OpaquePointer) -> UnsafeMutablePointer<CChar>?
    ) throws -> String {
        let scope = try enterFfiScope(ensureActiveVaultForWrite: ensureActiveVaultForWrite)
        defer { scope.box.leaveCall(kind: .ffi) }
        return try invokeStringOperationWithBorrowedHandle(operation, handle: scope.handle, body: body)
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
        case .q4_0: cliName = "q4_0"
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
        if let urgent = envelope.urgent_escalation, urgent.triggered {
            throw SelfwareCoreError.healthBackendError(msg, urgent)
        }
        throw SelfwareCoreError.backendError(msg)
    }

    internal func decode<T: Decodable>(_ type: T.Type, from json: String, operation: String) throws -> T {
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

    internal static func checkStatelessFfiError(_ json: String) throws {
        let statelessDecoder = JSONDecoder()
        guard let data = json.data(using: .utf8),
              let envelope = try? statelessDecoder.decode(FfiErrorEnvelope.self, from: data),
              envelope.ok == false
        else { return }
        let msg: String
        if let err = envelope.error, let detail = envelope.detail, !detail.isEmpty, err != detail {
            msg = "\(err): \(detail)"
        } else {
            msg = envelope.error ?? envelope.detail ?? "Unknown Rust mobile core error"
        }
        if let urgent = envelope.urgent_escalation, urgent.triggered {
            throw SelfwareCoreError.healthBackendError(msg, urgent)
        }
        throw SelfwareCoreError.backendError(msg)
    }

    internal static func decodeStateless<T: Decodable>(_ type: T.Type, from json: String, operation: String) throws -> T {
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

// MARK: - Unified Native Operation Controller & Coach Strip Models (`P0 #1`, `P0 #2`, `P1`)

private enum NativeOperationFallbackSeq {
    private static let lock = NSLock()
    private static var counter: UInt64 = 0

    static func next() -> UInt64 {
        lock.lock()
        defer { lock.unlock() }
        counter &+= 1
        return max(1, counter)
    }
}

public enum NativeOperationKind: String, Codable, Sendable, Equatable {
    case voiceCommand = "voice_command"
    case buildOrEditMicroApp = "build_or_edit_micro_app"
    case assistantTurn = "assistant_turn"
}

public struct ReservedOperationReceipt: Codable, Sendable, Equatable {
    public let opId: UInt64
    public let opGeneration: UInt64
    public let kind: String
    public let isNativeReserved: Bool

    public init(
        opId: UInt64,
        opGeneration: UInt64,
        kind: String,
        isNativeReserved: Bool
    ) {
        self.opId = opId
        self.opGeneration = opGeneration
        self.kind = kind
        self.isNativeReserved = isNativeReserved
    }
}

public struct ActiveOperationSummary: Codable, Sendable, Equatable {
    public let opId: UInt64
    public let kind: String
    public let cancelled: Bool

    public init(opId: UInt64, kind: String, cancelled: Bool) {
        self.opId = opId
        self.kind = kind
        self.cancelled = cancelled
    }
}

public struct InspectOperationsReport: Codable, Sendable, Equatable {
    public let opGeneration: UInt64
    public let activeOps: [ActiveOperationSummary]

    public init(opGeneration: UInt64, activeOps: [ActiveOperationSummary]) {
        self.opGeneration = opGeneration
        self.activeOps = activeOps
    }
}

public struct NativeOperationCompletionReceipt: Codable, Sendable, Equatable {
    public let opId: UInt64
    public let kind: String
    public let opGeneration: UInt64
    public let appId: String?
    public let appVersion: Int?
    public let summary: String

    public init(
        opId: UInt64,
        kind: String,
        opGeneration: UInt64,
        appId: String? = nil,
        appVersion: Int? = nil,
        summary: String
    ) {
        self.opId = opId
        self.kind = kind
        self.opGeneration = opGeneration
        self.appId = appId
        self.appVersion = appVersion
        self.summary = summary
    }
}

public enum NativeOperationPhase: Equatable, Sendable {
    case idle
    case running(opId: UInt64, kind: String)
    case cancelling(opId: UInt64)
    case completed(receipt: NativeOperationCompletionReceipt)
    case cancelled(opId: UInt64, vaultUnmodified: Bool)

    public var activeOpId: UInt64? {
        switch self {
        case .running(let opId, _), .cancelling(let opId):
            return opId
        case .idle, .completed, .cancelled:
            return nil
        }
    }

    public var isCancelling: Bool {
        if case .cancelling = self { return true }
        return false
    }

    public var isRunningOrCancelling: Bool {
        switch self {
        case .running, .cancelling:
            return true
        case .idle, .completed, .cancelled:
            return false
        }
    }

    public var statusBannerText: String? {
        switch self {
        case .idle:
            return nil
        case .running(let opId, _):
            return "Working… (op #\(opId))"
        case .cancelling(let opId):
            return "Cancelling… (op #\(opId))"
        case .completed(let receipt):
            return receipt.summary
        case .cancelled(let opId, let vaultUnmodified):
            return vaultUnmodified
                ? "Cancelled (op #\(opId)) · Vault unmodified"
                : "Cancelled (op #\(opId))"
        }
    }
}

public struct CoachNextActionPill: Codable, Identifiable, Equatable, Sendable {
    public let id: String
    public let title: String
    public let prompt: String
    public let cost: String
    public let privacyImpact: String
    public let supportsOneTapUndo: Bool

    public init(
        id: String,
        title: String,
        prompt: String,
        cost: String = "0 B · On-device",
        privacyImpact: String = "0 B egress",
        supportsOneTapUndo: Bool = true
    ) {
        self.id = id
        self.title = title
        self.prompt = prompt
        self.cost = cost
        self.privacyImpact = privacyImpact
        self.supportsOneTapUndo = supportsOneTapUndo
    }
}

public struct CoachPendingProposal: Codable, Identifiable, Equatable, Sendable {
    public let id: String
    public let title: String
    public let summary: String
    public let cost: String
    public let privacyImpact: String
    public let status: String

    public init(
        id: String,
        title: String,
        summary: String,
        cost: String = "Local vault write",
        privacyImpact: String = "0 B egress",
        status: String = "authorization_pending"
    ) {
        self.id = id
        self.title = title
        self.summary = summary
        self.cost = cost
        self.privacyImpact = privacyImpact
        self.status = status
    }
}

public struct CoachStripStateSnapshot: Codable, Equatable, Sendable {
    public let status: String
    public let pills: [CoachNextActionPill]
    public let pendingProposal: CoachPendingProposal?
    public let canUndoLastAction: Bool

    public init(
        status: String = "ready",
        pills: [CoachNextActionPill] = [],
        pendingProposal: CoachPendingProposal? = nil,
        canUndoLastAction: Bool = false
    ) {
        self.status = status
        self.pills = Array(pills.prefix(4))
        self.pendingProposal = pendingProposal
        self.canUndoLastAction = canUndoLastAction
    }
}

/// Unified `@MainActor` controller tracking pre-reserved native operation IDs, honest `.cancelling(opId:)` transitions,
/// post-cancel vault immutability receipts, and VoiceOver announcements (`P0 #1`).
@MainActor
public final class NativeOperationController: ObservableObject {
    @Published public private(set) var phase: NativeOperationPhase = .idle
    @Published public private(set) var activeOpId: UInt64?
    @Published public private(set) var lastReservedReceipt: ReservedOperationReceipt?
    @Published public private(set) var lastVoiceOverAnnouncement: String?
    @Published public private(set) var clientOperationSequence: UInt64 = 0

    private var cancelledOpIds: Set<UInt64> = []
    public var onVoiceOverAnnouncement: ((String) -> Void)?

    public init(restoredActiveOpId: UInt64? = nil) {
        if let restoredActiveOpId, restoredActiveOpId > 0 {
            self.phase = .cancelled(opId: restoredActiveOpId, vaultUnmodified: true)
        }
    }

    public func nextClientOperationId() -> UInt64 {
        clientOperationSequence &+= 1
        return max(1, clientOperationSequence)
    }

    /// Reserves a native `op_id` BEFORE native synthesis starts so UI and cancel buttons know `activeOpId` immediately.
    @discardableResult
    public func beginOperation(
        kind: NativeOperationKind,
        client: (any SelfwareSubstrateManaging)?
    ) -> ReservedOperationReceipt {
        let receipt: ReservedOperationReceipt
        if let client {
            receipt = client.reserveNativeOperation(kind: kind.rawValue)
        } else {
            receipt = ReservedOperationReceipt(
                opId: NativeOperationFallbackSeq.next(),
                opGeneration: 1,
                kind: kind.rawValue,
                isNativeReserved: false
            )
        }
        bindActiveOperation(receipt)
        return receipt
    }

    /// Binds `operationController`'s active token directly to a core-issued `ReservedOperationReceipt` (`P3 #7`)
    /// so `client.cancelOperation(nativeOpId)` targets the exact native Rust operation without falling back to cancel-all.
    public func bindActiveOperation(_ receipt: ReservedOperationReceipt) {
        activeOpId = receipt.opId
        lastReservedReceipt = receipt
        phase = .running(opId: receipt.opId, kind: receipt.kind)
    }

    /// Transitions immediately to `.cancelling(opId:)`, cancels the specific native operation (and advances core `opGeneration`),
    /// and emits `"Cancelling… (op #N)"` to VoiceOver while awaiting background drain confirmation.
    @discardableResult
    public func requestCancel(
        client: (any SelfwareSubstrateManaging)?,
        fallbackOpId: UInt64? = nil
    ) -> UInt64? {
        guard let targetOpId = activeOpId ?? phase.activeOpId ?? fallbackOpId, targetOpId > 0 else {
            if let client {
                _ = client.cancelActiveOperation()
            }
            return nil
        }
        cancelledOpIds.insert(targetOpId)
        activeOpId = targetOpId
        phase = .cancelling(opId: targetOpId)
        emitAnnouncement("Cancelling… (op #\(targetOpId))")

        if let client {
            let preGen = client.currentRuntimeOpGeneration
            let rc = client.cancelOperation(targetOpId)
            let isBoundNativeOp = (lastReservedReceipt?.opId == targetOpId && lastReservedReceipt?.isNativeReserved == true)
            if rc < 0 && !isBoundNativeOp && client.currentRuntimeOpGeneration <= preGen {
                _ = client.cancelActiveOperation()
            }
        }
        return targetOpId
    }

    public func isCancellationRequested(for opId: UInt64) -> Bool {
        if cancelledOpIds.contains(opId) {
            return true
        }
        if case .cancelling(let current) = phase, current == opId {
            return true
        }
        return false
    }

    public func confirmCancelled(opId: UInt64, vaultUnmodified: Bool) {
        cancelledOpIds.insert(opId)
        if activeOpId == opId || phase.activeOpId == opId {
            activeOpId = nil
        }
        phase = .cancelled(opId: opId, vaultUnmodified: vaultUnmodified)
    }

    /// Completes an operation ONLY if cancellation was not requested for `receipt.opId`.
    /// Returns `false` if fenced out by a prior cancel request so callers never mutate UI/vault state post-cancel.
    @discardableResult
    public func confirmCompleted(
        receipt: NativeOperationCompletionReceipt,
        announceProposalReady: Bool = false
    ) -> Bool {
        guard !isCancellationRequested(for: receipt.opId) else {
            return false
        }
        if activeOpId == receipt.opId {
            activeOpId = nil
        }
        phase = .completed(receipt: receipt)
        if announceProposalReady {
            emitAnnouncement("Proposal ready")
        }
        return true
    }

    public func announceRolledBack(summary: String = "Rolled back") {
        emitAnnouncement(summary)
    }

    public func emitAnnouncement(_ message: String) {
        lastVoiceOverAnnouncement = message
        onVoiceOverAnnouncement?(message)
    }

    public func resetToIdle() {
        activeOpId = nil
        phase = .idle
    }
}
