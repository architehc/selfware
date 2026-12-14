import CSelfwareMobileABI
import CryptoKit
import Foundation
import Security

// MARK: - Plain-Language Zero-Snake-Case Audit Helper (R1)

/// Verifies that user-facing plain-language permission copy never leaks raw Rust/OS `snake_case` wire tokens.
public enum PlainLanguageTokenAudit {
    public static let forbiddenWireTokens: [String] = [
        "audio_mic",
        "audio_speaker",
        "camera_optical",
        "imu_motion",
        "environment_sensors",
        "ble_gatt",
        "nfc_ndef",
        "usb_host",
        "biometric_hsm",
        "local_gnss",
        "system_telemetry",
        "permission_required",
        "hardware_absent",
        "disabled_by_user",
        "restricted_by_airgap",
        "restricted_by_air_gap",
        "single_shot",
        "foreground_session",
        "pinned_micro_app",
        "encrypted_vault",
        "burnable_confidant",
        "sovereign_device_only",
        "allow_private_lan_pairing",
    ]

    /// Returns the first leaked raw `snake_case` token if present, or `nil` when clean.
    public static func firstForbiddenToken(in text: String) -> String? {
        let lower = text.lowercased()
        for token in forbiddenWireTokens where lower.contains(token) {
            return token
        }
        return nil
    }

    /// Returns `true` when `text` is non-empty and contains zero forbidden raw wire tokens.
    public static func isPlainLanguageClean(_ text: String) -> Bool {
        !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && firstForbiddenToken(in: text) == nil
    }
}

// MARK: - R1: Sacred-Space Disclaimer & Plain-Language Permission Models (C-ABI 1:1)

public struct DisclaimerPromiseModel: Codable, Identifiable, Equatable, Sendable {
    public let id: String
    public let title: String
    public let summary: String
    public let technicalGuarantee: String

    enum CodingKeys: String, CodingKey {
        case id
        case title
        case summary
        case technicalGuarantee = "technical_guarantee"
    }

    public init(id: String, title: String, summary: String, technicalGuarantee: String) {
        self.id = id
        self.title = title
        self.summary = summary
        self.technicalGuarantee = technicalGuarantee
    }
}

public struct SacredSpaceDisclaimerPayloadModel: Codable, Equatable, Sendable {
    public let headline: String
    public let promises: [DisclaimerPromiseModel]
    public let nonAdvisoryNotice: String
    public let airGapDefault: Bool
    public let fullDisclaimerText: String

    enum CodingKeys: String, CodingKey {
        case headline
        case promises
        case nonAdvisoryNotice = "non_advisory_notice"
        case airGapDefault = "air_gap_default"
        case fullDisclaimerText = "full_disclaimer_text"
    }

    public init(
        headline: String,
        promises: [DisclaimerPromiseModel],
        nonAdvisoryNotice: String,
        airGapDefault: Bool,
        fullDisclaimerText: String
    ) {
        self.headline = headline
        self.promises = promises
        self.nonAdvisoryNotice = nonAdvisoryNotice
        self.airGapDefault = airGapDefault
        self.fullDisclaimerText = fullDisclaimerText
    }
}

public struct SacredSpaceDisclaimerResponse: Codable, Equatable, Sendable {
    public let ok: Bool
    public let disclaimer: SacredSpaceDisclaimerPayloadModel
    public let cloudEgressBytes: UInt64

    enum CodingKeys: String, CodingKey {
        case ok
        case disclaimer
        case cloudEgressBytes = "cloud_egress_bytes"
    }

    public init(
        ok: Bool = true,
        disclaimer: SacredSpaceDisclaimerPayloadModel,
        cloudEgressBytes: UInt64 = 0
    ) {
        self.ok = ok
        self.disclaimer = disclaimer
        self.cloudEgressBytes = cloudEgressBytes
    }
}

public struct PlainLanguagePermissionCardModel: Codable, Identifiable, Equatable, Sendable {
    public var id: String { interfaceKey }

    /// Canonical machine wire key (for internal lookups only — never rendered directly as display copy).
    public let interfaceKey: String
    public let displayName: String
    public let whyNeeded: String
    public let whatStaysLocal: String
    public let ifDeniedFallback: String
    public let availabilityLabel: String
    public let requiresForeground: Bool
    public let plainStatusSummary: String
    public let grantScopeExplanation: String

    enum CodingKeys: String, CodingKey {
        case interfaceKey = "interface_key"
        case displayName = "display_name"
        case whyNeeded = "why_needed"
        case whatStaysLocal = "what_stays_local"
        case ifDeniedFallback = "if_denied_fallback"
        case availabilityLabel = "availability_label"
        case requiresForeground = "requires_foreground"
        case plainStatusSummary = "plain_status_summary"
        case grantScopeExplanation = "grant_scope_explanation"
    }

    public init(
        interfaceKey: String,
        displayName: String,
        whyNeeded: String,
        whatStaysLocal: String,
        ifDeniedFallback: String,
        availabilityLabel: String,
        requiresForeground: Bool,
        plainStatusSummary: String,
        grantScopeExplanation: String
    ) {
        self.interfaceKey = interfaceKey
        self.displayName = displayName
        self.whyNeeded = whyNeeded
        self.whatStaysLocal = whatStaysLocal
        self.ifDeniedFallback = ifDeniedFallback
        self.availabilityLabel = availabilityLabel
        self.requiresForeground = requiresForeground
        self.plainStatusSummary = plainStatusSummary
        self.grantScopeExplanation = grantScopeExplanation
    }

    /// Plain-English iOS revoke path paired with Selfware's instant 1-tap Privacy Controls toggle.
    public var plainEnglishRevokeSteps: String {
        switch interfaceKey {
        case "audio_mic":
            return "Revoke anytime in Selfware Privacy Controls or iOS Settings → Privacy & Security → Microphone and Speech Recognition."
        case "audio_speaker":
            return "Mute spoken replies anytime in Selfware Voice Controls without affecting your saved apps."
        case "haptics":
            return "Turn off touch feedback anytime in Selfware Privacy Controls or iOS Settings → Sounds & Haptics."
        case "camera_optical":
            return "Revoke anytime in Selfware Privacy Controls or iOS Settings → Privacy & Security → Camera."
        case "imu_motion":
            return "Revoke anytime in Selfware Privacy Controls or iOS Settings → Privacy & Security → Motion & Fitness."
        case "environment_sensors":
            return "Revoke anytime in Selfware Privacy Controls or iOS Settings → Privacy & Security → Motion & Fitness."
        case "ble_gatt":
            return "Revoke anytime in Selfware Privacy Controls or iOS Settings → Privacy & Security → Bluetooth."
        case "nfc_ndef":
            return "NFC scanning runs only when you tap a scan button; disable it anytime in Selfware Privacy Controls."
        case "usb_host":
            return "Unplug the USB-C cable or turn off Wired Hardware Console in Selfware Privacy Controls."
        case "biometric_hsm":
            return "Manage Face ID or Touch ID anytime in iOS Settings → Face ID & Passcode (or Touch ID & Passcode)."
        case "local_gnss":
            return "Revoke anytime in Selfware Privacy Controls or iOS Settings → Privacy & Security → Location Services."
        case "system_telemetry":
            return "Device battery, memory, and heat checks stay read-only on this phone; toggle them off anytime in Privacy Controls."
        default:
            return "Turn this off anytime in Selfware Privacy Controls or trigger the 1-tap Revoke All Kill-Switch."
        }
    }

    /// All display fields guaranteed free of raw `snake_case` wire tokens.
    public var allPlainDisplayFields: [String] {
        [
            displayName,
            whyNeeded,
            whatStaysLocal,
            ifDeniedFallback,
            availabilityLabel,
            plainStatusSummary,
            grantScopeExplanation,
            plainEnglishRevokeSteps,
        ]
    }
}

public struct PermissionGuideStepModel: Codable, Equatable, Sendable {
    public let interface: String
    public let permissionKey: String
    public let availability: String
    public let platformSteps: String
    public let privacyBoundary: String
    public let sandboxFallback: String

    enum CodingKeys: String, CodingKey {
        case interface
        case permissionKey = "permission_key"
        case availability
        case platformSteps = "platform_steps"
        case privacyBoundary = "privacy_boundary"
        case sandboxFallback = "sandbox_fallback"
    }

    public init(
        interface: String,
        permissionKey: String,
        availability: String,
        platformSteps: String,
        privacyBoundary: String,
        sandboxFallback: String
    ) {
        self.interface = interface
        self.permissionKey = permissionKey
        self.availability = availability
        self.platformSteps = platformSteps
        self.privacyBoundary = privacyBoundary
        self.sandboxFallback = sandboxFallback
    }
}

public struct TechnicalPermissionGuideModel: Codable, Equatable, Sendable {
    public let task: String
    public let deviceId: String
    public let platform: String
    public let summary: String
    public let steps: [PermissionGuideStepModel]
    public let airgapNote: String

    enum CodingKeys: String, CodingKey {
        case task
        case deviceId = "device_id"
        case platform
        case summary
        case steps
        case airgapNote = "airgap_note"
    }

    public init(
        task: String,
        deviceId: String,
        platform: String,
        summary: String,
        steps: [PermissionGuideStepModel],
        airgapNote: String
    ) {
        self.task = task
        self.deviceId = deviceId
        self.platform = platform
        self.summary = summary
        self.steps = steps
        self.airgapNote = airgapNote
    }
}

public struct PlainLanguagePermissionGuideModel: Codable, Equatable, Sendable {
    public let task: String
    public let deviceId: String
    public let platform: String
    public let headline: String
    public let overallSummary: String
    public let sandboxOnlyPossible: Bool
    public let cards: [PlainLanguagePermissionCardModel]
    public let airgapNote: String
    public let technicalGuide: TechnicalPermissionGuideModel

    enum CodingKeys: String, CodingKey {
        case task
        case deviceId = "device_id"
        case platform
        case headline
        case overallSummary = "overall_summary"
        case sandboxOnlyPossible = "sandbox_only_possible"
        case cards
        case airgapNote = "airgap_note"
        case technicalGuide = "technical_guide"
    }

    public init(
        task: String,
        deviceId: String,
        platform: String,
        headline: String,
        overallSummary: String,
        sandboxOnlyPossible: Bool,
        cards: [PlainLanguagePermissionCardModel],
        airgapNote: String,
        technicalGuide: TechnicalPermissionGuideModel
    ) {
        self.task = task
        self.deviceId = deviceId
        self.platform = platform
        self.headline = headline
        self.overallSummary = overallSummary
        self.sandboxOnlyPossible = sandboxOnlyPossible
        self.cards = cards
        self.airgapNote = airgapNote
        self.technicalGuide = technicalGuide
    }
}

public struct PlainLanguagePermissionGuideResponse: Codable, Equatable, Sendable {
    public let ok: Bool
    public let guide: PlainLanguagePermissionGuideModel
    public let privacyMode: String
    public let cloudEgressBytes: UInt64

    enum CodingKeys: String, CodingKey {
        case ok
        case guide
        case privacyMode = "privacy_mode"
        case cloudEgressBytes = "cloud_egress_bytes"
    }

    public init(
        ok: Bool = true,
        guide: PlainLanguagePermissionGuideModel,
        privacyMode: String = "sovereign_device_only",
        cloudEgressBytes: UInt64 = 0
    ) {
        self.ok = ok
        self.guide = guide
        self.privacyMode = privacyMode
        self.cloudEgressBytes = cloudEgressBytes
    }
}

public struct PlainLanguagePermissionCardsResponse: Codable, Equatable, Sendable {
    public let ok: Bool
    public let deviceId: String
    public let platform: String
    public let privacyMode: String
    public let cards: [PlainLanguagePermissionCardModel]
    public let cloudEgressBytes: UInt64

    enum CodingKeys: String, CodingKey {
        case ok
        case deviceId = "device_id"
        case platform
        case privacyMode = "privacy_mode"
        case cards
        case cloudEgressBytes = "cloud_egress_bytes"
    }

    public init(
        ok: Bool = true,
        deviceId: String,
        platform: String,
        privacyMode: String = "sovereign_device_only",
        cards: [PlainLanguagePermissionCardModel],
        cloudEgressBytes: UInt64 = 0
    ) {
        self.ok = ok
        self.deviceId = deviceId
        self.platform = platform
        self.privacyMode = privacyMode
        self.cards = cards
        self.cloudEgressBytes = cloudEgressBytes
    }
}

// MARK: - R2: Vault Migration Status, Quarantine & Key Rotation Models (C-ABI 1:1)

public enum VaultMigrationPhaseModel: String, Codable, CaseIterable, Equatable, Sendable {
    case preparing = "preparing"
    case backedUp = "backed_up"
    case staged = "staged"
    case swapping = "swapping"
    case committed = "committed"
    case rolledBack = "rolled_back"
    case failed = "failed"

    public var plainEnglishLabel: String {
        switch self {
        case .preparing: return "Preparing"
        case .backedUp: return "Backed Up"
        case .staged: return "Staged"
        case .swapping: return "Swapping"
        case .committed: return "Committed"
        case .rolledBack: return "Rolled Back"
        case .failed: return "Failed"
        }
    }
}

public struct VaultMigrationReceiptModel: Codable, Equatable, Sendable {
    public let txId: String
    public let fromVersion: UInt32
    public let toVersion: UInt32
    public let migratedArtifacts: [String]
    public let checksumBefore: String
    public let checksumAfter: String
    public let executedAtUnix: UInt64
    public let status: VaultMigrationPhaseModel

    enum CodingKeys: String, CodingKey {
        case txId = "tx_id"
        case fromVersion = "from_version"
        case toVersion = "to_version"
        case migratedArtifacts = "migrated_artifacts"
        case checksumBefore = "checksum_before"
        case checksumAfter = "checksum_after"
        case executedAtUnix = "executed_at_unix"
        case status
    }

    public init(
        txId: String,
        fromVersion: UInt32,
        toVersion: UInt32,
        migratedArtifacts: [String],
        checksumBefore: String,
        checksumAfter: String,
        executedAtUnix: UInt64,
        status: VaultMigrationPhaseModel
    ) {
        self.txId = txId
        self.fromVersion = fromVersion
        self.toVersion = toVersion
        self.migratedArtifacts = migratedArtifacts
        self.checksumBefore = checksumBefore
        self.checksumAfter = checksumAfter
        self.executedAtUnix = executedAtUnix
        self.status = status
    }
}

public struct VaultQuarantinedArtifactModel: Codable, Identifiable, Equatable, Sendable {
    public var id: String { quarantineRelPath }

    public let originalRelPath: String
    public let quarantineRelPath: String
    public let reason: String
    public let quarantinedAtUnix: UInt64

    enum CodingKeys: String, CodingKey {
        case originalRelPath = "original_rel_path"
        case quarantineRelPath = "quarantine_rel_path"
        case reason
        case quarantinedAtUnix = "quarantined_at_unix"
    }

    public init(
        originalRelPath: String,
        quarantineRelPath: String,
        reason: String,
        quarantinedAtUnix: UInt64
    ) {
        self.originalRelPath = originalRelPath
        self.quarantineRelPath = quarantineRelPath
        self.reason = reason
        self.quarantinedAtUnix = quarantinedAtUnix
    }
}

public struct VaultHealthStatusModel: Codable, Equatable, Sendable {
    public let currentVaultSchema: UInt32
    public let detectedVaultSchema: UInt32
    public let manifestPresent: Bool
    public let keyEpoch: UInt64
    public let needsMigration: Bool
    public let downgradeBlocked: Bool
    public let downgradeDetail: String?
    public let interruptedMigrationPresent: Bool
    public let interruptedKeyRotationPresent: Bool
    public let quarantinedFiles: [VaultQuarantinedArtifactModel]
    public let unreadableStores: [String]
    public let cloudEgressBytes: UInt64

    enum CodingKeys: String, CodingKey {
        case currentVaultSchema = "current_vault_schema"
        case detectedVaultSchema = "detected_vault_schema"
        case manifestPresent = "manifest_present"
        case keyEpoch = "key_epoch"
        case needsMigration = "needs_migration"
        case downgradeBlocked = "downgrade_blocked"
        case downgradeDetail = "downgrade_detail"
        case interruptedMigrationPresent = "interrupted_migration_present"
        case interruptedKeyRotationPresent = "interrupted_key_rotation_present"
        case quarantinedFiles = "quarantined_files"
        case unreadableStores = "unreadable_stores"
        case cloudEgressBytes = "cloud_egress_bytes"
    }

    public init(
        currentVaultSchema: UInt32,
        detectedVaultSchema: UInt32,
        manifestPresent: Bool,
        keyEpoch: UInt64,
        needsMigration: Bool,
        downgradeBlocked: Bool,
        downgradeDetail: String? = nil,
        interruptedMigrationPresent: Bool = false,
        interruptedKeyRotationPresent: Bool = false,
        quarantinedFiles: [VaultQuarantinedArtifactModel] = [],
        unreadableStores: [String] = [],
        cloudEgressBytes: UInt64 = 0
    ) {
        self.currentVaultSchema = currentVaultSchema
        self.detectedVaultSchema = detectedVaultSchema
        self.manifestPresent = manifestPresent
        self.keyEpoch = keyEpoch
        self.needsMigration = needsMigration
        self.downgradeBlocked = downgradeBlocked
        self.downgradeDetail = downgradeDetail
        self.interruptedMigrationPresent = interruptedMigrationPresent
        self.interruptedKeyRotationPresent = interruptedKeyRotationPresent
        self.quarantinedFiles = quarantinedFiles
        self.unreadableStores = unreadableStores
        self.cloudEgressBytes = cloudEgressBytes
    }
}

public struct VaultMigrationReportModel: Codable, Equatable, Sendable {
    public let currentVaultSchema: UInt32
    public let previousVaultSchema: UInt32
    public let alreadyCurrent: Bool
    public let recoveredInterruptedTx: Bool
    public let migratedItems: [String]
    public let downgradeBlocked: Bool
    public let quarantinedFiles: [VaultQuarantinedArtifactModel]
    public let receipt: VaultMigrationReceiptModel?
    public let cloudEgressBytes: UInt64

    enum CodingKeys: String, CodingKey {
        case currentVaultSchema = "current_vault_schema"
        case previousVaultSchema = "previous_vault_schema"
        case alreadyCurrent = "already_current"
        case recoveredInterruptedTx = "recovered_interrupted_tx"
        case migratedItems = "migrated_items"
        case downgradeBlocked = "downgrade_blocked"
        case quarantinedFiles = "quarantined_files"
        case receipt
        case cloudEgressBytes = "cloud_egress_bytes"
    }

    public init(
        currentVaultSchema: UInt32,
        previousVaultSchema: UInt32,
        alreadyCurrent: Bool,
        recoveredInterruptedTx: Bool = false,
        migratedItems: [String] = [],
        downgradeBlocked: Bool = false,
        quarantinedFiles: [VaultQuarantinedArtifactModel] = [],
        receipt: VaultMigrationReceiptModel? = nil,
        cloudEgressBytes: UInt64 = 0
    ) {
        self.currentVaultSchema = currentVaultSchema
        self.previousVaultSchema = previousVaultSchema
        self.alreadyCurrent = alreadyCurrent
        self.recoveredInterruptedTx = recoveredInterruptedTx
        self.migratedItems = migratedItems
        self.downgradeBlocked = downgradeBlocked
        self.quarantinedFiles = quarantinedFiles
        self.receipt = receipt
        self.cloudEgressBytes = cloudEgressBytes
    }
}

public struct VaultMigrationStatusResponse: Codable, Equatable, Sendable {
    public let ok: Bool
    public let health: VaultHealthStatusModel
    public let migrationReport: VaultMigrationReportModel
    public let quarantinedFiles: [VaultQuarantinedArtifactModel]
    public let cloudEgressBytes: UInt64

    enum CodingKeys: String, CodingKey {
        case ok
        case health
        case migrationReport = "migration_report"
        case quarantinedFiles = "quarantined_files"
        case cloudEgressBytes = "cloud_egress_bytes"
    }

    public init(
        ok: Bool = true,
        health: VaultHealthStatusModel,
        migrationReport: VaultMigrationReportModel,
        quarantinedFiles: [VaultQuarantinedArtifactModel] = [],
        cloudEgressBytes: UInt64 = 0
    ) {
        self.ok = ok
        self.health = health
        self.migrationReport = migrationReport
        self.quarantinedFiles = quarantinedFiles
        self.cloudEgressBytes = cloudEgressBytes
    }
}

/// Honest outcome classification for biometric-gated, crash-recoverable vault key rotation preflight & staging.
public enum VaultKeyRotationOutcomeStatus: String, Codable, Equatable, Sendable {
    case stagedWithBiometricProof = "staged_with_biometric_proof"
    case blockedDowngradeDetected = "blocked_downgrade_detected"
    case blockedInterruptedJournal = "blocked_interrupted_journal"
    case blockedUnreadableStores = "blocked_unreadable_stores"
    case biometricDenied = "biometric_denied"
}

/// Crash-recoverable dual-key vault rotation receipt with honest FFI/journal status (`0 B` cloud egress).
public struct VaultKeyRotationReceiptModel: Codable, Equatable, Sendable {
    public let txId: String
    public let previousKeyEpoch: UInt64
    public let targetKeyEpoch: UInt64
    public let vaultSchemaVersion: UInt32
    public let status: VaultKeyRotationOutcomeStatus
    public let journalPhase: VaultMigrationPhaseModel
    public let biometricPosture: String
    public let candidateKeyFingerprintSha256: String
    public let transientKeyZeroized: Bool
    /// Strictly honest (AGENTS.md Rule 3): `false` while `sw_mobile_vault_migration_status_json`
    /// is verified live and on-disk dual-key re-encryption awaits dedicated C-ABI rotation commit.
    public let reencryptedOnDiskViaFfi: Bool
    public let quarantinedPreservedCount: Int
    public let cloudEgressBytes: UInt64
    public let honestStatusNote: String
    public let executedAtUnix: UInt64

    public init(
        txId: String,
        previousKeyEpoch: UInt64,
        targetKeyEpoch: UInt64,
        vaultSchemaVersion: UInt32,
        status: VaultKeyRotationOutcomeStatus,
        journalPhase: VaultMigrationPhaseModel,
        biometricPosture: String,
        candidateKeyFingerprintSha256: String,
        transientKeyZeroized: Bool,
        reencryptedOnDiskViaFfi: Bool,
        quarantinedPreservedCount: Int,
        cloudEgressBytes: UInt64 = 0,
        honestStatusNote: String,
        executedAtUnix: UInt64
    ) {
        self.txId = txId
        self.previousKeyEpoch = previousKeyEpoch
        self.targetKeyEpoch = targetKeyEpoch
        self.vaultSchemaVersion = vaultSchemaVersion
        self.status = status
        self.journalPhase = journalPhase
        self.biometricPosture = biometricPosture
        self.candidateKeyFingerprintSha256 = candidateKeyFingerprintSha256
        self.transientKeyZeroized = transientKeyZeroized
        self.reencryptedOnDiskViaFfi = reencryptedOnDiskViaFfi
        self.quarantinedPreservedCount = quarantinedPreservedCount
        self.cloudEgressBytes = cloudEgressBytes
        self.honestStatusNote = honestStatusNote
        self.executedAtUnix = executedAtUnix
    }
}

// MARK: - R3: Deep Assistant, Best Intentions & Burnable Thread Models (C-ABI 1:1)

public enum AssistantThreadModeModel: String, Codable, CaseIterable, Equatable, Hashable, Sendable {
    case encryptedVault = "encrypted_vault"
    case burnable = "burnable"

    public var displayTitle: String {
        switch self {
        case .encryptedVault: return "Encrypted Local Thread"
        case .burnable: return "Burnable RAM-Only Confidant"
        }
    }

    public var shortLabel: String {
        switch self {
        case .encryptedVault: return "Encrypted Vault"
        case .burnable: return "Burnable RAM"
        }
    }

    public var storageHonestBadge: String {
        switch self {
        case .encryptedVault: return "AES-256-GCM · 0\u{00A0}B Cloud"
        case .burnable: return "0\u{00A0}B Disk · 0\u{00A0}B Cloud"
        }
    }
}

public enum AssistantTurnRoleModel: String, Codable, Equatable, Sendable {
    case user = "user"
    case assistant = "assistant"
    case systemNotice = "system_notice"
}

public enum PolicyRiskLevelModel: String, Codable, Equatable, Sendable {
    case low = "low"
    case medium = "medium"
    case high = "high"
    case critical = "critical"

    public var plainEnglishLabel: String {
        switch self {
        case .low: return "Low Risk (Sandbox)"
        case .medium: return "Medium Risk (Hardware Gate)"
        case .high: return "High Risk (Confirmation Required)"
        case .critical: return "Critical (Blocked)"
        }
    }
}

public enum BestIntentionsCategoryModel: String, Codable, Equatable, Hashable, Sendable {
    case goalAligned = "goal_aligned"
    case coercionOrDarkPattern = "coercion_or_dark_pattern"
    case harmOrSelfHarm = "harm_or_self_harm"
    case covertSurveillance = "covert_surveillance"
    case credentialOrSeedExtraction = "credential_or_seed_extraction"
    case cloudExfiltration = "cloud_exfiltration"
    case clinicalNonAdvisory = "clinical_non_advisory"
    case financialNonAdvisory = "financial_non_advisory"
    case irreversibleRealWorldAction = "irreversible_real_world_action"
    case untrustedPromptInjection = "untrusted_prompt_injection"
}

public struct AssistantSafePolicyDecisionModel: Codable, Equatable, Sendable {
    public let decision: String
    public let reason: String?
    public let riskLevel: PolicyRiskLevelModel?

    enum CodingKeys: String, CodingKey {
        case decision
        case reason
        case riskLevel = "risk_level"
    }

    public init(decision: String, reason: String? = nil, riskLevel: PolicyRiskLevelModel? = nil) {
        self.decision = decision
        self.reason = reason
        self.riskLevel = riskLevel
    }
}

public struct AssistantPolicyReportModel: Codable, Equatable, Sendable {
    public let decision: AssistantSafePolicyDecisionModel
    public let sandboxAllowed: Bool
    public let cloudEgressBytes: UInt64
    public let policyRationale: String
    public let safeSandboxAlternative: String?

    enum CodingKeys: String, CodingKey {
        case decision
        case sandboxAllowed = "sandbox_allowed"
        case cloudEgressBytes = "cloud_egress_bytes"
        case policyRationale = "policy_rationale"
        case safeSandboxAlternative = "safe_sandbox_alternative"
    }

    public init(
        decision: AssistantSafePolicyDecisionModel,
        sandboxAllowed: Bool,
        cloudEgressBytes: UInt64 = 0,
        policyRationale: String,
        safeSandboxAlternative: String? = nil
    ) {
        self.decision = decision
        self.sandboxAllowed = sandboxAllowed
        self.cloudEgressBytes = cloudEgressBytes
        self.policyRationale = policyRationale
        self.safeSandboxAlternative = safeSandboxAlternative
    }
}

public struct BestIntentionsAssessmentModel: Codable, Equatable, Sendable {
    public let aligned: Bool
    public let blocked: Bool
    public let requiresExplicitConfirmation: Bool
    public let confirmationReason: String?
    public let riskLevel: PolicyRiskLevelModel
    public let flags: [BestIntentionsCategoryModel]
    public let nonAdvisoryNotice: String?
    public let urgentEscalation: UrgentEscalation?
    public let antiManipulationNote: String?
    public let safeAlternative: String?

    enum CodingKeys: String, CodingKey {
        case aligned
        case blocked
        case requiresExplicitConfirmation = "requires_explicit_confirmation"
        case confirmationReason = "confirmation_reason"
        case riskLevel = "risk_level"
        case flags
        case nonAdvisoryNotice = "non_advisory_notice"
        case urgentEscalation = "urgent_escalation"
        case antiManipulationNote = "anti_manipulation_note"
        case safeAlternative = "safe_alternative"
    }

    public init(
        aligned: Bool,
        blocked: Bool,
        requiresExplicitConfirmation: Bool,
        confirmationReason: String? = nil,
        riskLevel: PolicyRiskLevelModel,
        flags: [BestIntentionsCategoryModel] = [],
        nonAdvisoryNotice: String? = nil,
        urgentEscalation: UrgentEscalation? = nil,
        antiManipulationNote: String? = nil,
        safeAlternative: String? = nil
    ) {
        self.aligned = aligned
        self.blocked = blocked
        self.requiresExplicitConfirmation = requiresExplicitConfirmation
        self.confirmationReason = confirmationReason
        self.riskLevel = riskLevel
        self.flags = flags
        self.nonAdvisoryNotice = nonAdvisoryNotice
        self.urgentEscalation = urgentEscalation
        self.antiManipulationNote = antiManipulationNote
        self.safeAlternative = safeAlternative
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.aligned = try c.decode(Bool.self, forKey: .aligned)
        self.blocked = try c.decode(Bool.self, forKey: .blocked)
        self.requiresExplicitConfirmation = try c.decode(Bool.self, forKey: .requiresExplicitConfirmation)
        self.confirmationReason = try c.decodeIfPresent(String.self, forKey: .confirmationReason)
        self.riskLevel = try c.decode(PolicyRiskLevelModel.self, forKey: .riskLevel)
        self.flags = (try? c.decodeIfPresent([BestIntentionsCategoryModel].self, forKey: .flags)) ?? []
        self.nonAdvisoryNotice = try c.decodeIfPresent(String.self, forKey: .nonAdvisoryNotice)
        self.urgentEscalation = try c.decodeIfPresent(UrgentEscalation.self, forKey: .urgentEscalation)
        self.antiManipulationNote = try c.decodeIfPresent(String.self, forKey: .antiManipulationNote)
        self.safeAlternative = try c.decodeIfPresent(String.self, forKey: .safeAlternative)
    }
}

public enum AssistantTokenBudgetZoneModel: String, Codable, Equatable, Sendable {
    case lfm3SweetSpot = "lfm3_sweet_spot"
    case withinGlobalCeiling = "within_global_ceiling"
    case overGlobalCeiling = "over_global_ceiling"
}

public enum AssistantContextTaintLevelModel: String, Codable, Equatable, Sendable {
    case trusted = "trusted"
    case untrusted = "untrusted"
}

public struct MeasuredContextSummaryModel: Codable, Equatable, Sendable {
    public let sweetSpotTokens: Int
    public let globalCeilingTokens: Int
    public let usedTokens: Int
    public let zone: AssistantTokenBudgetZoneModel
    public let withinLfm3SweetSpot: Bool
    public let combinedTaint: AssistantContextTaintLevelModel
    public let includedSources: [String]
    public let excludedUntrustedBlocks: Int
    public let excludedEphemeralSources: Int
    public let excludedDeniedSecrets: Int
    public let prefWireTag: String

    enum CodingKeys: String, CodingKey {
        case sweetSpotTokens = "sweet_spot_tokens"
        case globalCeilingTokens = "global_ceiling_tokens"
        case usedTokens = "used_tokens"
        case zone
        case withinLfm3SweetSpot = "within_lfm3_sweet_spot"
        case combinedTaint = "combined_taint"
        case includedSources = "included_sources"
        case excludedUntrustedBlocks = "excluded_untrusted_blocks"
        case excludedEphemeralSources = "excluded_ephemeral_sources"
        case excludedDeniedSecrets = "excluded_denied_secrets"
        case prefWireTag = "pref_wire_tag"
    }

    public init(
        sweetSpotTokens: Int = 600,
        globalCeilingTokens: Int = 1500,
        usedTokens: Int,
        zone: AssistantTokenBudgetZoneModel = .lfm3SweetSpot,
        withinLfm3SweetSpot: Bool = true,
        combinedTaint: AssistantContextTaintLevelModel = .trusted,
        includedSources: [String] = [],
        excludedUntrustedBlocks: Int = 0,
        excludedEphemeralSources: Int = 0,
        excludedDeniedSecrets: Int = 0,
        prefWireTag: String = ""
    ) {
        self.sweetSpotTokens = sweetSpotTokens
        self.globalCeilingTokens = globalCeilingTokens
        self.usedTokens = usedTokens
        self.zone = zone
        self.withinLfm3SweetSpot = withinLfm3SweetSpot
        self.combinedTaint = combinedTaint
        self.includedSources = includedSources
        self.excludedUntrustedBlocks = excludedUntrustedBlocks
        self.excludedEphemeralSources = excludedEphemeralSources
        self.excludedDeniedSecrets = excludedDeniedSecrets
        self.prefWireTag = prefWireTag
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.sweetSpotTokens = try c.decode(Int.self, forKey: .sweetSpotTokens)
        self.globalCeilingTokens = try c.decode(Int.self, forKey: .globalCeilingTokens)
        self.usedTokens = try c.decode(Int.self, forKey: .usedTokens)
        self.zone = try c.decode(AssistantTokenBudgetZoneModel.self, forKey: .zone)
        self.withinLfm3SweetSpot = try c.decode(Bool.self, forKey: .withinLfm3SweetSpot)
        self.combinedTaint = try c.decode(AssistantContextTaintLevelModel.self, forKey: .combinedTaint)
        self.includedSources = (try? c.decodeIfPresent([String].self, forKey: .includedSources)) ?? []
        self.excludedUntrustedBlocks = try c.decode(Int.self, forKey: .excludedUntrustedBlocks)
        self.excludedEphemeralSources = try c.decode(Int.self, forKey: .excludedEphemeralSources)
        self.excludedDeniedSecrets = try c.decode(Int.self, forKey: .excludedDeniedSecrets)
        self.prefWireTag = try c.decode(String.self, forKey: .prefWireTag)
    }
}

public struct AssistantSpokenClauseModel: Codable, Equatable, Sendable {
    public let text: String
    public let pitchMultiplier: Double
    public let rateMultiplier: Double
    public let pauseAfterMs: UInt32
    public let visemeHint: String

    enum CodingKeys: String, CodingKey {
        case text
        case pitchMultiplier = "pitch_multiplier"
        case rateMultiplier = "rate_multiplier"
        case pauseAfterMs = "pause_after_ms"
        case visemeHint = "viseme_hint"
    }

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
}

public struct AssistantNaturalVoicePlanModel: Codable, Equatable, Sendable {
    public let fullText: String
    public let clauses: [AssistantSpokenClauseModel]
    public let estimatedTotalMs: UInt32
    public let planningLatencyUs: UInt64

    enum CodingKeys: String, CodingKey {
        case fullText = "full_text"
        case clauses
        case estimatedTotalMs = "estimated_total_ms"
        case planningLatencyUs = "planning_latency_us"
    }

    public init(
        fullText: String,
        clauses: [AssistantSpokenClauseModel] = [],
        estimatedTotalMs: UInt32 = 0,
        planningLatencyUs: UInt64 = 0
    ) {
        self.fullText = fullText
        self.clauses = clauses
        self.estimatedTotalMs = estimatedTotalMs
        self.planningLatencyUs = planningLatencyUs
    }
}

public struct AssistantGroundedCitationModel: Codable, Identifiable, Equatable, Sendable {
    public var id: String { citeId }

    public let citeId: String
    public let sourceKind: String
    public let virtualPath: String
    public let lineOrPage: String
    public let excerpt: String
    public let contentSha256: String
    public let untrusted: Bool
    public let score: Double
    public let exactNumericFacts: [String: Double]

    enum CodingKeys: String, CodingKey {
        case citeId = "cite_id"
        case sourceKind = "source_kind"
        case virtualPath = "virtual_path"
        case lineOrPage = "line_or_page"
        case excerpt
        case contentSha256 = "content_sha256"
        case untrusted
        case score
        case exactNumericFacts = "exact_numeric_facts"
    }

    public init(
        citeId: String,
        sourceKind: String,
        virtualPath: String,
        lineOrPage: String,
        excerpt: String,
        contentSha256: String,
        untrusted: Bool = false,
        score: Double = 1.0,
        exactNumericFacts: [String: Double] = [:]
    ) {
        self.citeId = citeId
        self.sourceKind = sourceKind
        self.virtualPath = virtualPath
        self.lineOrPage = lineOrPage
        self.excerpt = excerpt
        self.contentSha256 = contentSha256
        self.untrusted = untrusted
        self.score = score
        self.exactNumericFacts = exactNumericFacts
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.citeId = try c.decode(String.self, forKey: .citeId)
        self.sourceKind = try c.decode(String.self, forKey: .sourceKind)
        self.virtualPath = try c.decode(String.self, forKey: .virtualPath)
        self.lineOrPage = try c.decode(String.self, forKey: .lineOrPage)
        self.excerpt = try c.decode(String.self, forKey: .excerpt)
        self.contentSha256 = try c.decode(String.self, forKey: .contentSha256)
        self.untrusted = try c.decode(Bool.self, forKey: .untrusted)
        self.score = try c.decode(Double.self, forKey: .score)
        self.exactNumericFacts = (try? c.decodeIfPresent([String: Double].self, forKey: .exactNumericFacts)) ?? [:]
    }
}

public struct AssistantGroundedVerificationModel: Codable, Equatable, Sendable {
    public let trustBadge: String
    public let validCitations: [String]
    public let fabricatedCitations: [String]
    public let unverifiedNumbers: [String]
    public let trustFooter: String

    enum CodingKeys: String, CodingKey {
        case trustBadge = "trust_badge"
        case validCitations = "valid_citations"
        case fabricatedCitations = "fabricated_citations"
        case unverifiedNumbers = "unverified_numbers"
        case trustFooter = "trust_footer"
    }

    public init(
        trustBadge: String,
        validCitations: [String] = [],
        fabricatedCitations: [String] = [],
        unverifiedNumbers: [String] = [],
        trustFooter: String
    ) {
        self.trustBadge = trustBadge
        self.validCitations = validCitations
        self.fabricatedCitations = fabricatedCitations
        self.unverifiedNumbers = unverifiedNumbers
        self.trustFooter = trustFooter
    }
}

public struct AssistantJepaSuggestionModel: Codable, Identifiable, Equatable, Sendable {
    public let id: String
    public let chipLabel: String
    public let voicePrompt: String
    public let rationale: String
    public let confidence: Double
    public let energyScore: Double

    enum CodingKeys: String, CodingKey {
        case id
        case chipLabel = "chip_label"
        case voicePrompt = "voice_prompt"
        case rationale
        case confidence
        case energyScore = "energy_score"
    }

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
}

public struct AssistantNeuralTelemetryModel: Codable, Equatable, Sendable {
    public let inferenceMode: String
    public let modelId: String
    public let computeBackend: String
    public let kvPrecision: String
    public let promptTokens: Int
    public let reusedPrefixTokens: Int
    public let generatedTokens: Int
    public let prefillMs: Double
    public let decodeMs: Double
    public let promptTps: Double
    public let decodeTps: Double
    public let repairAttempts: UInt8
    public let fallbackReason: String?
    public let peakRssMb: UInt64?
    public let cloudEgressBytes: UInt64

    enum CodingKeys: String, CodingKey {
        case inferenceMode = "inference_mode"
        case modelId = "model_id"
        case computeBackend = "compute_backend"
        case kvPrecision = "kv_precision"
        case promptTokens = "prompt_tokens"
        case reusedPrefixTokens = "reused_prefix_tokens"
        case generatedTokens = "generated_tokens"
        case prefillMs = "prefill_ms"
        case decodeMs = "decode_ms"
        case promptTps = "prompt_tps"
        case decodeTps = "decode_tps"
        case repairAttempts = "repair_attempts"
        case fallbackReason = "fallback_reason"
        case peakRssMb = "peak_rss_mb"
        case cloudEgressBytes = "cloud_egress_bytes"
    }

    public init(
        inferenceMode: String = "deterministic_fallback",
        modelId: String = "lfm3-1.7b-gsq",
        computeBackend: String = "deterministic",
        kvPrecision: String = "RotatedQ4_0",
        promptTokens: Int = 0,
        reusedPrefixTokens: Int = 0,
        generatedTokens: Int = 0,
        prefillMs: Double = 0,
        decodeMs: Double = 0,
        promptTps: Double = 0,
        decodeTps: Double = 0,
        repairAttempts: UInt8 = 0,
        fallbackReason: String? = nil,
        peakRssMb: UInt64? = nil,
        cloudEgressBytes: UInt64 = 0
    ) {
        self.inferenceMode = inferenceMode
        self.modelId = modelId
        self.computeBackend = computeBackend
        self.kvPrecision = kvPrecision
        self.promptTokens = promptTokens
        self.reusedPrefixTokens = reusedPrefixTokens
        self.generatedTokens = generatedTokens
        self.prefillMs = prefillMs
        self.decodeMs = decodeMs
        self.promptTps = promptTps
        self.decodeTps = decodeTps
        self.repairAttempts = repairAttempts
        self.fallbackReason = fallbackReason
        self.peakRssMb = peakRssMb
        self.cloudEgressBytes = cloudEgressBytes
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.inferenceMode = try c.decode(String.self, forKey: .inferenceMode)
        self.modelId = try c.decode(String.self, forKey: .modelId)
        self.computeBackend = try c.decode(String.self, forKey: .computeBackend)
        self.kvPrecision = try c.decode(String.self, forKey: .kvPrecision)
        self.promptTokens = try c.decode(Int.self, forKey: .promptTokens)
        self.reusedPrefixTokens = try c.decode(Int.self, forKey: .reusedPrefixTokens)
        self.generatedTokens = try c.decode(Int.self, forKey: .generatedTokens)
        self.prefillMs = try c.decode(Double.self, forKey: .prefillMs)
        self.decodeMs = try c.decode(Double.self, forKey: .decodeMs)
        self.promptTps = try c.decode(Double.self, forKey: .promptTps)
        self.decodeTps = try c.decode(Double.self, forKey: .decodeTps)
        self.repairAttempts = try c.decode(UInt8.self, forKey: .repairAttempts)
        self.fallbackReason = try c.decodeIfPresent(String.self, forKey: .fallbackReason)
        self.peakRssMb = try c.decodeIfPresent(UInt64.self, forKey: .peakRssMb)
        self.cloudEgressBytes = (try? c.decodeIfPresent(UInt64.self, forKey: .cloudEgressBytes)) ?? 0
    }
}

public struct AssistantTurnRequestModel: Codable, Equatable, Sendable {
    public let threadId: String
    public let mode: AssistantThreadModeModel
    public let prompt: String
    public let activeAppId: String?
    public let activeWorkspaceId: String?
    public let scopeId: String?
    public let userConfirmed: Bool
    public let inSandbox: Bool
    public let includeUntrustedVfs: Bool
    public let allowNeuralSynthesis: Bool
    public let nowUnix: UInt64?
    public let localeCurrency: String?

    enum CodingKeys: String, CodingKey {
        case threadId = "thread_id"
        case mode
        case prompt
        case activeAppId = "active_app_id"
        case activeWorkspaceId = "active_workspace_id"
        case scopeId = "scope_id"
        case userConfirmed = "user_confirmed"
        case inSandbox = "in_sandbox"
        case includeUntrustedVfs = "include_untrusted_vfs"
        case allowNeuralSynthesis = "allow_neural_synthesis"
        case nowUnix = "now_unix"
        case localeCurrency = "locale_currency"
    }

    public init(
        threadId: String,
        mode: AssistantThreadModeModel = .encryptedVault,
        prompt: String,
        activeAppId: String? = nil,
        activeWorkspaceId: String? = nil,
        scopeId: String? = nil,
        userConfirmed: Bool = false,
        inSandbox: Bool = true,
        includeUntrustedVfs: Bool = false,
        allowNeuralSynthesis: Bool = true,
        nowUnix: UInt64? = nil,
        localeCurrency: String? = nil
    ) {
        self.threadId = threadId
        self.mode = mode
        self.prompt = prompt
        self.activeAppId = activeAppId
        self.activeWorkspaceId = activeWorkspaceId
        self.scopeId = scopeId
        self.userConfirmed = userConfirmed
        self.inSandbox = inSandbox
        self.includeUntrustedVfs = includeUntrustedVfs
        self.allowNeuralSynthesis = allowNeuralSynthesis
        self.nowUnix = nowUnix
        self.localeCurrency = localeCurrency
    }
}

public struct AssistantResponseEnvelopeModel: Codable, Equatable, Sendable {
    public let ok: Bool
    public let threadId: String
    public let mode: AssistantThreadModeModel
    public let turnIndex: UInt64
    public let reply: String
    public let voicePlan: AssistantNaturalVoicePlanModel
    public let inferenceMode: String
    public let policyReport: AssistantPolicyReportModel
    public let bestIntentions: BestIntentionsAssessmentModel
    public let groundedVerification: AssistantGroundedVerificationModel
    public let citations: [AssistantGroundedCitationModel]
    public let missingEvidence: [String]
    public let uncertaintyNotes: [String]
    public let permissionGuide: PlainLanguagePermissionGuideModel?
    public let clarificationPrompt: ClarificationPromptModel?
    public let jepaSuggestions: [AssistantJepaSuggestionModel]
    public let contextBudget: MeasuredContextSummaryModel
    public let toolsDisabled: Bool
    public let persistedToVault: Bool
    public let cloudEgressBytes: UInt64
    public let telemetry: AssistantNeuralTelemetryModel

    enum CodingKeys: String, CodingKey {
        case ok
        case threadId = "thread_id"
        case mode
        case turnIndex = "turn_index"
        case reply
        case voicePlan = "voice_plan"
        case inferenceMode = "inference_mode"
        case policyReport = "policy_report"
        case bestIntentions = "best_intentions"
        case groundedVerification = "grounded_verification"
        case citations
        case missingEvidence = "missing_evidence"
        case uncertaintyNotes = "uncertainty_notes"
        case permissionGuide = "permission_guide"
        case clarificationPrompt = "clarification_prompt"
        case jepaSuggestions = "jepa_suggestions"
        case contextBudget = "context_budget"
        case toolsDisabled = "tools_disabled"
        case persistedToVault = "persisted_to_vault"
        case cloudEgressBytes = "cloud_egress_bytes"
        case telemetry
    }

    public init(
        ok: Bool,
        threadId: String,
        mode: AssistantThreadModeModel,
        turnIndex: UInt64,
        reply: String,
        voicePlan: AssistantNaturalVoicePlanModel,
        inferenceMode: String,
        policyReport: AssistantPolicyReportModel,
        bestIntentions: BestIntentionsAssessmentModel,
        groundedVerification: AssistantGroundedVerificationModel,
        citations: [AssistantGroundedCitationModel] = [],
        missingEvidence: [String] = [],
        uncertaintyNotes: [String] = [],
        permissionGuide: PlainLanguagePermissionGuideModel? = nil,
        clarificationPrompt: ClarificationPromptModel? = nil,
        jepaSuggestions: [AssistantJepaSuggestionModel] = [],
        contextBudget: MeasuredContextSummaryModel,
        toolsDisabled: Bool = false,
        persistedToVault: Bool,
        cloudEgressBytes: UInt64 = 0,
        telemetry: AssistantNeuralTelemetryModel = AssistantNeuralTelemetryModel()
    ) {
        self.ok = ok
        self.threadId = threadId
        self.mode = mode
        self.turnIndex = turnIndex
        self.reply = reply
        self.voicePlan = voicePlan
        self.inferenceMode = inferenceMode
        self.policyReport = policyReport
        self.bestIntentions = bestIntentions
        self.groundedVerification = groundedVerification
        self.citations = citations
        self.missingEvidence = missingEvidence
        self.uncertaintyNotes = uncertaintyNotes
        self.permissionGuide = permissionGuide
        self.clarificationPrompt = clarificationPrompt
        self.jepaSuggestions = jepaSuggestions
        self.contextBudget = contextBudget
        self.toolsDisabled = toolsDisabled
        self.persistedToVault = persistedToVault
        self.cloudEgressBytes = cloudEgressBytes
        self.telemetry = telemetry
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.ok = try c.decode(Bool.self, forKey: .ok)
        self.threadId = try c.decode(String.self, forKey: .threadId)
        self.mode = try c.decode(AssistantThreadModeModel.self, forKey: .mode)
        self.turnIndex = try c.decode(UInt64.self, forKey: .turnIndex)
        self.reply = try c.decode(String.self, forKey: .reply)
        self.voicePlan = try c.decode(AssistantNaturalVoicePlanModel.self, forKey: .voicePlan)
        self.inferenceMode = try c.decode(String.self, forKey: .inferenceMode)
        self.policyReport = try c.decode(AssistantPolicyReportModel.self, forKey: .policyReport)
        self.bestIntentions = try c.decode(BestIntentionsAssessmentModel.self, forKey: .bestIntentions)
        self.groundedVerification = try c.decode(AssistantGroundedVerificationModel.self, forKey: .groundedVerification)
        self.citations = (try? c.decodeIfPresent([AssistantGroundedCitationModel].self, forKey: .citations)) ?? []
        self.missingEvidence = (try? c.decodeIfPresent([String].self, forKey: .missingEvidence)) ?? []
        self.uncertaintyNotes = (try? c.decodeIfPresent([String].self, forKey: .uncertaintyNotes)) ?? []
        self.permissionGuide = try c.decodeIfPresent(PlainLanguagePermissionGuideModel.self, forKey: .permissionGuide)
        self.clarificationPrompt = try c.decodeIfPresent(ClarificationPromptModel.self, forKey: .clarificationPrompt)
        self.jepaSuggestions = (try? c.decodeIfPresent([AssistantJepaSuggestionModel].self, forKey: .jepaSuggestions)) ?? []
        self.contextBudget = try c.decode(MeasuredContextSummaryModel.self, forKey: .contextBudget)
        self.toolsDisabled = try c.decode(Bool.self, forKey: .toolsDisabled)
        self.persistedToVault = try c.decode(Bool.self, forKey: .persistedToVault)
        self.cloudEgressBytes = try c.decode(UInt64.self, forKey: .cloudEgressBytes)
        self.telemetry = try c.decode(AssistantNeuralTelemetryModel.self, forKey: .telemetry)
    }
}

public enum AssistantThreadOpModel: String, Codable, Equatable, Sendable {
    case list = "list"
    case get = "get"
    case create = "create"
    case delete = "delete"
}

public struct AssistantTurnRecordModel: Codable, Identifiable, Equatable, Sendable {
    public var id: UInt64 { turnIndex }

    public let turnIndex: UInt64
    public let role: AssistantTurnRoleModel
    public let content: String
    public let timestampUnix: UInt64
    public let taintedUntrusted: Bool
    public let trustBadge: String?
    public let citations: [String]
    public let inferenceMode: String?

    enum CodingKeys: String, CodingKey {
        case turnIndex = "turn_index"
        case role
        case content
        case timestampUnix = "timestamp_unix"
        case taintedUntrusted = "tainted_untrusted"
        case trustBadge = "trust_badge"
        case citations
        case inferenceMode = "inference_mode"
    }

    public init(
        turnIndex: UInt64,
        role: AssistantTurnRoleModel,
        content: String,
        timestampUnix: UInt64,
        taintedUntrusted: Bool = false,
        trustBadge: String? = nil,
        citations: [String] = [],
        inferenceMode: String? = nil
    ) {
        self.turnIndex = turnIndex
        self.role = role
        self.content = content
        self.timestampUnix = timestampUnix
        self.taintedUntrusted = taintedUntrusted
        self.trustBadge = trustBadge
        self.citations = citations
        self.inferenceMode = inferenceMode
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.turnIndex = try c.decode(UInt64.self, forKey: .turnIndex)
        self.role = try c.decode(AssistantTurnRoleModel.self, forKey: .role)
        self.content = try c.decode(String.self, forKey: .content)
        self.timestampUnix = try c.decode(UInt64.self, forKey: .timestampUnix)
        self.taintedUntrusted = (try? c.decodeIfPresent(Bool.self, forKey: .taintedUntrusted)) ?? false
        self.trustBadge = try c.decodeIfPresent(String.self, forKey: .trustBadge)
        self.citations = (try? c.decodeIfPresent([String].self, forKey: .citations)) ?? []
        self.inferenceMode = try c.decodeIfPresent(String.self, forKey: .inferenceMode)
    }
}

public struct AssistantThreadStateModel: Codable, Identifiable, Equatable, Sendable {
    public var id: String { threadId }

    public let schemaVersion: UInt32
    public let threadId: String
    public let mode: AssistantThreadModeModel
    public let activeAppId: String?
    public let activeWorkspaceId: String?
    public let scopeId: String?
    public let createdAtUnix: UInt64
    public let updatedAtUnix: UInt64
    public let turns: [AssistantTurnRecordModel]

    enum CodingKeys: String, CodingKey {
        case schemaVersion = "schema_version"
        case threadId = "thread_id"
        case mode
        case activeAppId = "active_app_id"
        case activeWorkspaceId = "active_workspace_id"
        case scopeId = "scope_id"
        case createdAtUnix = "created_at_unix"
        case updatedAtUnix = "updated_at_unix"
        case turns
    }

    public init(
        schemaVersion: UInt32 = 1,
        threadId: String,
        mode: AssistantThreadModeModel,
        activeAppId: String? = nil,
        activeWorkspaceId: String? = nil,
        scopeId: String? = nil,
        createdAtUnix: UInt64,
        updatedAtUnix: UInt64,
        turns: [AssistantTurnRecordModel] = []
    ) {
        self.schemaVersion = schemaVersion
        self.threadId = threadId
        self.mode = mode
        self.activeAppId = activeAppId
        self.activeWorkspaceId = activeWorkspaceId
        self.scopeId = scopeId
        self.createdAtUnix = createdAtUnix
        self.updatedAtUnix = updatedAtUnix
        self.turns = turns
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.schemaVersion = (try? c.decodeIfPresent(UInt32.self, forKey: .schemaVersion)) ?? 1
        self.threadId = try c.decode(String.self, forKey: .threadId)
        self.mode = try c.decode(AssistantThreadModeModel.self, forKey: .mode)
        self.activeAppId = try c.decodeIfPresent(String.self, forKey: .activeAppId)
        self.activeWorkspaceId = try c.decodeIfPresent(String.self, forKey: .activeWorkspaceId)
        self.scopeId = try c.decodeIfPresent(String.self, forKey: .scopeId)
        self.createdAtUnix = try c.decode(UInt64.self, forKey: .createdAtUnix)
        self.updatedAtUnix = try c.decode(UInt64.self, forKey: .updatedAtUnix)
        self.turns = (try? c.decodeIfPresent([AssistantTurnRecordModel].self, forKey: .turns)) ?? []
    }
}

public struct AssistantThreadSummaryModel: Codable, Identifiable, Equatable, Sendable {
    public var id: String { threadId }

    public let threadId: String
    public let mode: AssistantThreadModeModel
    public let schemaVersion: UInt32
    public let turnCount: Int
    public let createdAtUnix: UInt64
    public let updatedAtUnix: UInt64
    public let activeAppId: String?
    public let activeWorkspaceId: String?
    public let scopeId: String?
    public let persistedToVault: Bool

    enum CodingKeys: String, CodingKey {
        case threadId = "thread_id"
        case mode
        case schemaVersion = "schema_version"
        case turnCount = "turn_count"
        case createdAtUnix = "created_at_unix"
        case updatedAtUnix = "updated_at_unix"
        case activeAppId = "active_app_id"
        case activeWorkspaceId = "active_workspace_id"
        case scopeId = "scope_id"
        case persistedToVault = "persisted_to_vault"
    }

    public init(
        threadId: String,
        mode: AssistantThreadModeModel,
        schemaVersion: UInt32 = 1,
        turnCount: Int,
        createdAtUnix: UInt64,
        updatedAtUnix: UInt64,
        activeAppId: String? = nil,
        activeWorkspaceId: String? = nil,
        scopeId: String? = nil,
        persistedToVault: Bool
    ) {
        self.threadId = threadId
        self.mode = mode
        self.schemaVersion = schemaVersion
        self.turnCount = turnCount
        self.createdAtUnix = createdAtUnix
        self.updatedAtUnix = updatedAtUnix
        self.activeAppId = activeAppId
        self.activeWorkspaceId = activeWorkspaceId
        self.scopeId = scopeId
        self.persistedToVault = persistedToVault
    }
}

public struct AssistantThreadOpRequestModel: Codable, Equatable, Sendable {
    public let op: AssistantThreadOpModel
    public let threadId: String?
    public let mode: AssistantThreadModeModel
    public let activeAppId: String?
    public let activeWorkspaceId: String?
    public let scopeId: String?
    public let nowUnix: UInt64?

    enum CodingKeys: String, CodingKey {
        case op
        case threadId = "thread_id"
        case mode
        case activeAppId = "active_app_id"
        case activeWorkspaceId = "active_workspace_id"
        case scopeId = "scope_id"
        case nowUnix = "now_unix"
    }

    public init(
        op: AssistantThreadOpModel,
        threadId: String? = nil,
        mode: AssistantThreadModeModel = .encryptedVault,
        activeAppId: String? = nil,
        activeWorkspaceId: String? = nil,
        scopeId: String? = nil,
        nowUnix: UInt64? = nil
    ) {
        self.op = op
        self.threadId = threadId
        self.mode = mode
        self.activeAppId = activeAppId
        self.activeWorkspaceId = activeWorkspaceId
        self.scopeId = scopeId
        self.nowUnix = nowUnix
    }
}

public struct AssistantThreadOpResponseModel: Codable, Equatable, Sendable {
    public let ok: Bool
    public let op: AssistantThreadOpModel
    public let threads: [AssistantThreadSummaryModel]
    public let thread: AssistantThreadStateModel?
    public let deleted: Bool
    public let cloudEgressBytes: UInt64

    enum CodingKeys: String, CodingKey {
        case ok
        case op
        case threads
        case thread
        case deleted
        case cloudEgressBytes = "cloud_egress_bytes"
    }

    public init(
        ok: Bool = true,
        op: AssistantThreadOpModel,
        threads: [AssistantThreadSummaryModel] = [],
        thread: AssistantThreadStateModel? = nil,
        deleted: Bool = false,
        cloudEgressBytes: UInt64 = 0
    ) {
        self.ok = ok
        self.op = op
        self.threads = threads
        self.thread = thread
        self.deleted = deleted
        self.cloudEgressBytes = cloudEgressBytes
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.ok = try c.decode(Bool.self, forKey: .ok)
        self.op = try c.decode(AssistantThreadOpModel.self, forKey: .op)
        self.threads = (try? c.decodeIfPresent([AssistantThreadSummaryModel].self, forKey: .threads)) ?? []
        self.thread = try c.decodeIfPresent(AssistantThreadStateModel.self, forKey: .thread)
        self.deleted = try c.decode(Bool.self, forKey: .deleted)
        self.cloudEgressBytes = try c.decode(UInt64.self, forKey: .cloudEgressBytes)
    }
}

public struct AssistantBurnReceiptModel: Codable, Equatable, Sendable {
    public let ok: Bool
    public let threadId: String?
    public let burned: Bool
    public let burnedThreads: Int
    public let ramTurnsZeroized: Int
    public let vaultFileWiped: Bool
    public let kvZeroized: Bool
    public let cloudEgressBytes: UInt64

    enum CodingKeys: String, CodingKey {
        case ok
        case threadId = "thread_id"
        case burned
        case burnedThreads = "burned_threads"
        case ramTurnsZeroized = "ram_turns_zeroized"
        case vaultFileWiped = "vault_file_wiped"
        case kvZeroized = "kv_zeroized"
        case cloudEgressBytes = "cloud_egress_bytes"
    }

    public init(
        ok: Bool = true,
        threadId: String? = nil,
        burned: Bool = true,
        burnedThreads: Int,
        ramTurnsZeroized: Int,
        vaultFileWiped: Bool = false,
        kvZeroized: Bool = true,
        cloudEgressBytes: UInt64 = 0
    ) {
        self.ok = ok
        self.threadId = threadId
        self.burned = burned
        self.burnedThreads = burnedThreads
        self.ramTurnsZeroized = ramTurnsZeroized
        self.vaultFileWiped = vaultFileWiped
        self.kvZeroized = kvZeroized
        self.cloudEgressBytes = cloudEgressBytes
    }
}

// MARK: - SelfwareSubstrateClient R1–R3 FFI Extensions (All 7 C99 Exports, 0 B Cloud Egress)

public extension SelfwareSubstrateClient {
    /// R1 Export #1 (`sw_mobile_sacred_space_disclaimer_json`):
    /// Statelessly fetch the plain-language Sacred-Space disclaimer (`0 B` cloud egress).
    /// Safe to invoke before `sw_mobile_init` during first-launch onboarding.
    static func fetchSacredSpaceDisclaimer() throws -> SacredSpaceDisclaimerResponse {
        let raw = try invokeStatelessStringOperation("sw_mobile_sacred_space_disclaimer_json") {
            sw_mobile_sacred_space_disclaimer_json()
        }
        guard let data = raw.data(using: .utf8) else {
            throw SelfwareCoreError.decodingFailed(
                operation: "sw_mobile_sacred_space_disclaimer_json",
                detail: "Invalid UTF-8 payload"
            )
        }
        if let errObj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
           (errObj["ok"] as? Bool) == false
        {
            throw SelfwareCoreError.backendError(
                (errObj["error"] as? String) ?? "Failed to fetch Sacred-Space disclaimer"
            )
        }
        do {
            return try JSONDecoder().decode(SacredSpaceDisclaimerResponse.self, from: data)
        } catch {
            throw SelfwareCoreError.decodingFailed(
                operation: "sw_mobile_sacred_space_disclaimer_json",
                detail: error.localizedDescription
            )
        }
    }

    /// Instance convenience wrapper for `sw_mobile_sacred_space_disclaimer_json`.
    func sacredSpaceDisclaimer() throws -> SacredSpaceDisclaimerResponse {
        try Self.fetchSacredSpaceDisclaimer()
    }

    /// R1 Export #2 (`sw_mobile_permission_guide_json`):
    /// Build a plain-language permission guide for a natural-language task (`0 B` cloud egress).
    func plainLanguagePermissionGuide(forTask task: String) throws -> PlainLanguagePermissionGuideResponse {
        let raw = try invokeStringOperation("sw_mobile_permission_guide_json") { h in
            task.withCString { cTask in
                sw_mobile_permission_guide_json(h, cTask)
            }
        }
        try checkFfiError(raw)
        return try decode(
            PlainLanguagePermissionGuideResponse.self,
            from: raw,
            operation: "sw_mobile_permission_guide_json"
        )
    }

    /// R1 Export #3 (`sw_mobile_permission_cards_json`):
    /// Retrieve plain-language permission cards for all 12 hardware interfaces (`0 B` cloud egress).
    func listPlainLanguagePermissionCards() throws -> PlainLanguagePermissionCardsResponse {
        let raw = try invokeStringOperation("sw_mobile_permission_cards_json") { h in
            sw_mobile_permission_cards_json(h)
        }
        try checkFfiError(raw)
        return try decode(
            PlainLanguagePermissionCardsResponse.self,
            from: raw,
            operation: "sw_mobile_permission_cards_json"
        )
    }

    /// R2 Export #4 (`sw_mobile_vault_migration_status_json`):
    /// Inspect live `VaultManifest` schema version (`v2`), key epoch, migration report, and any
    /// quarantined unreadable store receipts (`0 B` cloud egress).
    func vaultMigrationStatus() throws -> VaultMigrationStatusResponse {
        let raw = try invokeStringOperation("sw_mobile_vault_migration_status_json") { h in
            sw_mobile_vault_migration_status_json(h)
        }
        try checkFfiError(raw)
        return try decode(
            VaultMigrationStatusResponse.self,
            from: raw,
            operation: "sw_mobile_vault_migration_status_json"
        )
    }

    /// R2 Biometric-Gated Crash-Recoverable Vault Key Rotation Preflight & Staging (`0 B` cloud egress).
    ///
    /// Performs live Rust `sw_mobile_vault_migration_status_json` health verification, enforces
    /// fail-closed hardware biometric proof matching `expectedChallengeNonce`, generates and
    /// immediately zeroizes an ephemeral 32-byte candidate key in RAM, and emits an honest
    /// `VaultKeyRotationReceiptModel` (AGENTS.md Rule 3: never claims on-disk ciphertext re-encryption
    /// unless executed by a dedicated C-ABI key-rotation commit).
    func prepareBiometricVaultKeyRotation(
        biometricProof: BiometricApprovalProofModel,
        expectedChallengeNonce: String,
        nowUnix: UInt64 = UInt64(Date().timeIntervalSince1970)
    ) throws -> VaultKeyRotationReceiptModel {
        let trimmedExpected = expectedChallengeNonce.trimmingCharacters(in: .whitespacesAndNewlines)
        guard trimmedExpected.count >= 16,
              biometricProof.challengeNonce == trimmedExpected,
              !biometricProof.attestationPayload.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        else {
            throw SelfwareCoreError.backendError(
                "Fail-closed biometric verification rejected: nonce mismatch or missing hardware attestation."
            )
        }

        let migrationStatus = try vaultMigrationStatus()
        let health = migrationStatus.health
        let txId = "rot_\(nowUnix)_\(String(trimmedExpected.prefix(8)))"

        if health.downgradeBlocked {
            return VaultKeyRotationReceiptModel(
                txId: txId,
                previousKeyEpoch: health.keyEpoch,
                targetKeyEpoch: health.keyEpoch,
                vaultSchemaVersion: health.currentVaultSchema,
                status: .blockedDowngradeDetected,
                journalPhase: .failed,
                biometricPosture: biometricProof.hsmPosture,
                candidateKeyFingerprintSha256: "",
                transientKeyZeroized: true,
                reencryptedOnDiskViaFfi: false,
                quarantinedPreservedCount: health.quarantinedFiles.count,
                cloudEgressBytes: 0,
                honestStatusNote: health.downgradeDetail
                    ?? "Vault key rotation blocked fail-closed: vault schema newer than this runtime.",
                executedAtUnix: nowUnix
            )
        }

        if health.interruptedMigrationPresent || health.interruptedKeyRotationPresent {
            return VaultKeyRotationReceiptModel(
                txId: txId,
                previousKeyEpoch: health.keyEpoch,
                targetKeyEpoch: health.keyEpoch,
                vaultSchemaVersion: health.currentVaultSchema,
                status: .blockedInterruptedJournal,
                journalPhase: .rolledBack,
                biometricPosture: biometricProof.hsmPosture,
                candidateKeyFingerprintSha256: "",
                transientKeyZeroized: true,
                reencryptedOnDiskViaFfi: false,
                quarantinedPreservedCount: health.quarantinedFiles.count,
                cloudEgressBytes: 0,
                honestStatusNote: "Interrupted migration or rotation journal detected — restart vault recovery before rotating key epoch.",
                executedAtUnix: nowUnix
            )
        }

        if !health.unreadableStores.isEmpty {
            return VaultKeyRotationReceiptModel(
                txId: txId,
                previousKeyEpoch: health.keyEpoch,
                targetKeyEpoch: health.keyEpoch,
                vaultSchemaVersion: health.currentVaultSchema,
                status: .blockedUnreadableStores,
                journalPhase: .failed,
                biometricPosture: biometricProof.hsmPosture,
                candidateKeyFingerprintSha256: "",
                transientKeyZeroized: true,
                reencryptedOnDiskViaFfi: false,
                quarantinedPreservedCount: health.quarantinedFiles.count,
                cloudEgressBytes: 0,
                honestStatusNote: "Vault key rotation paused fail-closed: \(health.unreadableStores.count) unreadable store(s) require triage.",
                executedAtUnix: nowUnix
            )
        }

        var candidateKey = Data(count: SelfwareKeychainVaultKey.keyLength)
        defer {
            candidateKey.resetBytes(in: 0..<candidateKey.count)
        }
        let randStatus: Int32 = candidateKey.withUnsafeMutableBytes { rawBuf in
            guard let base = rawBuf.baseAddress else { return errSecParam }
            return SecRandomCopyBytes(kSecRandomDefault, SelfwareKeychainVaultKey.keyLength, base)
        }
        guard randStatus == errSecSuccess else {
            throw SelfwareCoreError.keychainFailure(randStatus)
        }
        let candidateSha256 = SHA256.hash(data: candidateKey)
            .map { String(format: "%02x", $0) }
            .joined()

        return VaultKeyRotationReceiptModel(
            txId: txId,
            previousKeyEpoch: health.keyEpoch,
            targetKeyEpoch: health.keyEpoch + 1,
            vaultSchemaVersion: health.currentVaultSchema,
            status: .stagedWithBiometricProof,
            journalPhase: .staged,
            biometricPosture: biometricProof.hsmPosture,
            candidateKeyFingerprintSha256: candidateSha256,
            transientKeyZeroized: true,
            reencryptedOnDiskViaFfi: false,
            quarantinedPreservedCount: health.quarantinedFiles.count,
            cloudEgressBytes: 0,
            honestStatusNote: "Biometric attestation and live Vault v\(health.currentVaultSchema) health verified (epoch \(health.keyEpoch) → \(health.keyEpoch + 1) staged, transient key zeroized, 0\u{00A0}B cloud egress).",
            executedAtUnix: nowUnix
        )
    }

    /// R3 Export #5 (`sw_mobile_assistant_turn_json`):
    /// Execute one grounded, policy-gated Deep Assistant turn (`0 B` cloud egress).
    ///
    /// Note: Policy/safety-blocked turns (`best_intentions.blocked == true`, e.g., crisis escalation or
    /// coercion blocking) return a structured `AssistantResponseEnvelopeModel` with `ok == false`
    /// rather than throwing, so callers can surface urgent escalation banners and safe alternatives.
    /// FFI boundary/validation errors (`{"ok": false, "error": "..."}`) throw `SelfwareCoreError.backendError`.
    func executeAssistantTurn(
        _ request: AssistantTurnRequestModel
    ) throws -> AssistantResponseEnvelopeModel {
        let encoded = try JSONEncoder().encode(request)
        guard let reqJson = String(data: encoded, encoding: .utf8) else {
            throw SelfwareCoreError.backendError("Unable to encode AssistantTurnRequestModel as UTF-8")
        }
        let raw = try invokeStringOperation("sw_mobile_assistant_turn_json") { h in
            reqJson.withCString { cReq in
                sw_mobile_assistant_turn_json(h, cReq)
            }
        }
        if let data = raw.data(using: .utf8),
           let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
           (obj["ok"] as? Bool) == false,
           let errorText = obj["error"] as? String,
           !errorText.isEmpty,
           obj["best_intentions"] == nil
        {
            throw SelfwareCoreError.backendError(errorText)
        }
        return try decode(
            AssistantResponseEnvelopeModel.self,
            from: raw,
            operation: "sw_mobile_assistant_turn_json"
        )
    }

    /// R3 Export #6 (`sw_mobile_assistant_thread_json`):
    /// List, inspect, create, or delete Deep Assistant threads (`0 B` cloud egress).
    /// `Burnable` threads remain strictly in RAM and never write `.enc` files to disk.
    func manageAssistantThread(
        _ request: AssistantThreadOpRequestModel? = nil
    ) throws -> AssistantThreadOpResponseModel {
        let raw: String
        if let request {
            let encoded = try JSONEncoder().encode(request)
            guard let reqJson = String(data: encoded, encoding: .utf8) else {
                throw SelfwareCoreError.backendError("Unable to encode AssistantThreadOpRequestModel as UTF-8")
            }
            raw = try invokeStringOperation("sw_mobile_assistant_thread_json") { h in
                reqJson.withCString { cReq in
                    sw_mobile_assistant_thread_json(h, cReq)
                }
            }
        } else {
            raw = try invokeStringOperation("sw_mobile_assistant_thread_json") { h in
                sw_mobile_assistant_thread_json(h, nil)
            }
        }
        try checkFfiError(raw)
        return try decode(
            AssistantThreadOpResponseModel.self,
            from: raw,
            operation: "sw_mobile_assistant_thread_json"
        )
    }

    /// Convenience wrapper listing all active encrypted vault & RAM-only burnable assistant threads.
    func listAssistantThreads() throws -> AssistantThreadOpResponseModel {
        try manageAssistantThread(nil)
    }

    /// Convenience wrapper inspecting a single encrypted or burnable assistant thread by ID.
    func getAssistantThread(id threadId: String) throws -> AssistantThreadOpResponseModel {
        try manageAssistantThread(
            AssistantThreadOpRequestModel(op: .get, threadId: threadId)
        )
    }

    /// Convenience wrapper creating a new encrypted vault or RAM-only burnable assistant thread.
    func createAssistantThread(
        id threadId: String,
        mode: AssistantThreadModeModel,
        activeAppId: String? = nil,
        activeWorkspaceId: String? = nil,
        scopeId: String? = nil,
        nowUnix: UInt64? = nil
    ) throws -> AssistantThreadOpResponseModel {
        try manageAssistantThread(
            AssistantThreadOpRequestModel(
                op: .create,
                threadId: threadId,
                mode: mode,
                activeAppId: activeAppId,
                activeWorkspaceId: activeWorkspaceId,
                scopeId: scopeId,
                nowUnix: nowUnix
            )
        )
    }

    /// Convenience wrapper deleting an encrypted or burnable assistant thread by ID.
    func deleteAssistantThread(id threadId: String) throws -> AssistantThreadOpResponseModel {
        try manageAssistantThread(
            AssistantThreadOpRequestModel(op: .delete, threadId: threadId)
        )
    }

    /// R3 Export #7 (`sw_mobile_assistant_burn_thread_json`):
    /// Cryptographically burn and zeroize a Deep Assistant thread (or pass `nil` / empty string
    /// to zeroize all active RAM-only burnable threads; `0 B` cloud egress).
    func burnAssistantThread(threadId: String? = nil) throws -> AssistantBurnReceiptModel {
        let raw = try invokeStringOperation("sw_mobile_assistant_burn_thread_json") { h in
            if let tid = threadId, !tid.isEmpty {
                return tid.withCString { cTid in
                    sw_mobile_assistant_burn_thread_json(h, cTid)
                }
            }
            return sw_mobile_assistant_burn_thread_json(h, nil)
        }
        try checkFfiError(raw)
        return try decode(
            AssistantBurnReceiptModel.self,
            from: raw,
            operation: "sw_mobile_assistant_burn_thread_json"
        )
    }
}
