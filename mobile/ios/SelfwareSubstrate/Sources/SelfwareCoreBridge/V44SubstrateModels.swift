import CryptoKit
import Foundation

// MARK: - v4.4 Voice Clarification & Biometric Confirmation Models

/// Structured payload emitted by Rust `ask_clarification` (`sw_mobile_voice_command_with_context`),
/// covering both lightweight 1-tap disambiguation (`<= 4` options) and fail-closed critical
/// biometric confirmation gates (`destructive_confirm`, `pq_wallet_confirm`, `pq_identity_confirm`).
public struct VoiceClarificationPayload: Codable, Identifiable, Equatable, Sendable {
    public var id: String { confirmationNonce }

    public let domain: String
    public let question: String
    public let options: [String]
    public let riskLevel: String
    public let requiresBiometric: Bool
    public let dismissible: Bool
    public let confirmationNonce: String
    public let pendingTool: String?
    public let pendingTarget: String?

    /// Fail-closed gate: critical/destructive/wallet/identity clarifications ALWAYS require
    /// native biometric hardware confirmation before any side effect can execute.
    public var isBiometricGated: Bool {
        let normalizedDomain = domain.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let normalizedRisk = riskLevel.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return requiresBiometric
            || normalizedDomain == "destructive_confirm"
            || normalizedDomain == "pq_wallet_confirm"
            || normalizedDomain == "pq_identity_confirm"
            || normalizedRisk == "critical"
    }

    public init(
        domain: String,
        question: String,
        options: [String],
        riskLevel: String = "low",
        requiresBiometric: Bool = false,
        dismissible: Bool = true,
        confirmationNonce: String,
        pendingTool: String? = nil,
        pendingTarget: String? = nil
    ) {
        self.domain = domain
        self.question = question
        self.options = Array(
            options
                .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
                .filter { !$0.isEmpty }
                .prefix(4)
        )
        self.riskLevel = riskLevel
        self.requiresBiometric = requiresBiometric
        let gated = requiresBiometric
            || domain == "destructive_confirm"
            || domain == "pq_wallet_confirm"
            || domain == "pq_identity_confirm"
            || riskLevel.lowercased() == "critical"
        self.dismissible = gated ? false : dismissible
        self.confirmationNonce = confirmationNonce
        self.pendingTool = pendingTool
        self.pendingTarget = pendingTarget
    }

    enum CodingKeys: String, CodingKey {
        case domain
        case question
        case options
        case optionsCsv = "options_csv"
        case riskLevel, risk_level
        case requiresBiometric, requires_biometric
        case dismissible
        case confirmationNonce, confirmation_nonce
        case pendingTool, pending_tool
        case pendingTarget, pending_target
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let decodedDomain = (try? c.decode(String.self, forKey: .domain)) ?? "missing_param"
        self.domain = decodedDomain
        self.question = (try? c.decode(String.self, forKey: .question)) ?? "Please choose how to proceed."

        let rawOptions: [String]
        if let arr = try? c.decode([String].self, forKey: .options) {
            rawOptions = arr
        } else if let csv = try? c.decode(String.self, forKey: .optionsCsv) {
            rawOptions = csv.split(separator: ",").map { String($0) }
        } else {
            rawOptions = []
        }
        self.options = Array(
            rawOptions
                .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
                .filter { !$0.isEmpty }
                .prefix(4)
        )

        let decodedRisk = c.decodeV44First(String.self, forKeys: [.risk_level, .riskLevel]) ?? "low"
        let gatedDomain = decodedDomain == "destructive_confirm"
            || decodedDomain == "pq_wallet_confirm"
            || decodedDomain == "pq_identity_confirm"
        self.riskLevel = gatedDomain ? "critical" : decodedRisk

        let rawReqBio = c.decodeV44First(Bool.self, forKeys: [.requires_biometric, .requiresBiometric]) ?? false
        self.requiresBiometric = gatedDomain || rawReqBio || decodedRisk.lowercased() == "critical"

        let rawDismissible = (try? c.decode(Bool.self, forKey: .dismissible)) ?? !self.requiresBiometric
        self.dismissible = self.requiresBiometric ? false : rawDismissible

        self.confirmationNonce = c.decodeV44First(String.self, forKeys: [.confirmation_nonce, .confirmationNonce])
            ?? "swconf_\(UUID().uuidString.replacingOccurrences(of: "-", with: "").prefix(16))"
        self.pendingTool = c.decodeV44First(String.self, forKeys: [.pending_tool, .pendingTool])
        self.pendingTarget = c.decodeV44First(String.self, forKeys: [.pending_target, .pendingTarget])
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(domain, forKey: .domain)
        try c.encode(question, forKey: .question)
        try c.encode(options, forKey: .options)
        try c.encode(riskLevel, forKey: .risk_level)
        try c.encode(requiresBiometric, forKey: .requires_biometric)
        try c.encode(dismissible, forKey: .dismissible)
        try c.encode(confirmationNonce, forKey: .confirmation_nonce)
        try c.encodeIfPresent(pendingTool, forKey: .pending_tool)
        try c.encodeIfPresent(pendingTarget, forKey: .pending_target)
    }
}

// MARK: - PQ Identity & Vault Security Payloads

/// Structured payload emitted by Rust `pq_identity_wallet` (`prepare_only: true`,
/// `autonomous_signing_allowed: false` hard safety invariant).
public struct PqIdentityWalletPayload: Codable, Equatable, Sendable {
    public let op: String
    public let prepareOnly: Bool
    public let autonomousSigningAllowed: Bool
    public let requiresBiometricHsm: Bool
    public let chain: String?
    public let asset: String?
    public let amount: String?
    public let recipient: String?
    public let signingMode: String
    public let subIdentityLabel: String?
    public let discloseClaims: String?
    public let confirmationNonce: String?
    public let deviceGroupId: String?
    public let pqIdentity: PqDeviceIdentityPublicModel?
    public let cloudEgressBytes: UInt64

    /// True when this wallet operation prepares a signing/transfer/presentation ceremony requiring
    /// explicit biometric hardware approval before any cryptographic signature is generated.
    public var isPrepareOperation: Bool {
        if requiresBiometricHsm { return true }
        switch op {
        case "prepare_transfer",
             "prepare_attestation",
             "prepare_credential_presentation",
             "cold_sign_qr",
             "pair_lan_did":
            return true
        default:
            return false
        }
    }

    public init(
        op: String,
        prepareOnly: Bool = true,
        autonomousSigningAllowed: Bool = false,
        requiresBiometricHsm: Bool = false,
        chain: String? = nil,
        asset: String? = nil,
        amount: String? = nil,
        recipient: String? = nil,
        signingMode: String = "auto_best_hsm",
        subIdentityLabel: String? = nil,
        discloseClaims: String? = nil,
        confirmationNonce: String? = nil,
        deviceGroupId: String? = nil,
        pqIdentity: PqDeviceIdentityPublicModel? = nil,
        cloudEgressBytes: UInt64 = 0
    ) {
        self.op = op
        self.prepareOnly = prepareOnly
        self.autonomousSigningAllowed = autonomousSigningAllowed
        self.requiresBiometricHsm = requiresBiometricHsm
        self.chain = chain
        self.asset = asset
        self.amount = amount
        self.recipient = recipient
        self.signingMode = signingMode
        self.subIdentityLabel = subIdentityLabel
        self.discloseClaims = discloseClaims
        self.confirmationNonce = confirmationNonce
        self.deviceGroupId = deviceGroupId
        self.pqIdentity = pqIdentity
        self.cloudEgressBytes = cloudEgressBytes
    }

    enum CodingKeys: String, CodingKey {
        case op
        case prepareOnly, prepare_only
        case autonomousSigningAllowed, autonomous_signing_allowed
        case requiresBiometricHsm, requires_biometric_hsm
        case chain, asset, amount, recipient
        case signingMode, signing_mode
        case subIdentityLabel, sub_identity_label
        case discloseClaims, disclose_claims
        case confirmationNonce, confirmation_nonce
        case deviceGroupId, device_group_id
        case pqIdentity, pq_identity
        case cloudEgressBytes, cloud_egress_bytes, egress_cloud_bytes
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.op = (try? c.decode(String.self, forKey: .op)) ?? "identity_summary"
        self.prepareOnly = c.decodeV44First(Bool.self, forKeys: [.prepare_only, .prepareOnly]) ?? true
        self.autonomousSigningAllowed =
            c.decodeV44First(Bool.self, forKeys: [.autonomous_signing_allowed, .autonomousSigningAllowed]) ?? false
        self.requiresBiometricHsm =
            c.decodeV44First(Bool.self, forKeys: [.requires_biometric_hsm, .requiresBiometricHsm]) ?? false
        self.chain = try? c.decodeIfPresent(String.self, forKey: .chain)
        self.asset = try? c.decodeIfPresent(String.self, forKey: .asset)
        self.amount = try? c.decodeIfPresent(String.self, forKey: .amount)
        self.recipient = try? c.decodeIfPresent(String.self, forKey: .recipient)
        self.signingMode = c.decodeV44First(String.self, forKeys: [.signing_mode, .signingMode]) ?? "auto_best_hsm"
        self.subIdentityLabel = c.decodeV44First(String.self, forKeys: [.sub_identity_label, .subIdentityLabel])
        self.discloseClaims = c.decodeV44First(String.self, forKeys: [.disclose_claims, .discloseClaims])
        self.confirmationNonce = c.decodeV44First(String.self, forKeys: [.confirmation_nonce, .confirmationNonce])
        self.deviceGroupId = c.decodeV44First(String.self, forKeys: [.device_group_id, .deviceGroupId])
        self.pqIdentity = c.decodeV44First(PqDeviceIdentityPublicModel.self, forKeys: [.pq_identity, .pqIdentity])
        self.cloudEgressBytes =
            c.decodeV44First(UInt64.self, forKeys: [.cloud_egress_bytes, .egress_cloud_bytes, .cloudEgressBytes]) ?? 0
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(op, forKey: .op)
        try c.encode(prepareOnly, forKey: .prepare_only)
        try c.encode(autonomousSigningAllowed, forKey: .autonomous_signing_allowed)
        try c.encode(requiresBiometricHsm, forKey: .requires_biometric_hsm)
        try c.encodeIfPresent(chain, forKey: .chain)
        try c.encodeIfPresent(asset, forKey: .asset)
        try c.encodeIfPresent(amount, forKey: .amount)
        try c.encodeIfPresent(recipient, forKey: .recipient)
        try c.encode(signingMode, forKey: .signing_mode)
        try c.encodeIfPresent(subIdentityLabel, forKey: .sub_identity_label)
        try c.encodeIfPresent(discloseClaims, forKey: .disclose_claims)
        try c.encodeIfPresent(confirmationNonce, forKey: .confirmation_nonce)
        try c.encodeIfPresent(deviceGroupId, forKey: .device_group_id)
        try c.encodeIfPresent(pqIdentity, forKey: .pq_identity)
        try c.encode(cloudEgressBytes, forKey: .cloud_egress_bytes)
    }
}

/// Structured payload emitted by Rust `manage_vault_security` (burnable sessions, DLP airlock,
/// recovery kit ceremony, travel border mode, or vault shred confirmation).
public struct VaultSecurityPayload: Codable, Equatable, Sendable {
    public let op: String
    public let scope: String
    public let status: String
    public let requiresBiometricHsm: Bool
    public let flagSecureSheet: Bool
    public let kitFormat: String?
    public let confirmationNonce: String?
    public let burnableActive: Bool?
    public let pqIdentity: PqDeviceIdentityPublicModel?
    public let cloudEgressBytes: UInt64
    public let error: String?

    public init(
        op: String,
        scope: String = "confidant",
        status: String = "security_status_ok",
        requiresBiometricHsm: Bool = false,
        flagSecureSheet: Bool = false,
        kitFormat: String? = nil,
        confirmationNonce: String? = nil,
        burnableActive: Bool? = nil,
        pqIdentity: PqDeviceIdentityPublicModel? = nil,
        cloudEgressBytes: UInt64 = 0,
        error: String? = nil
    ) {
        self.op = op
        self.scope = scope
        self.status = status
        self.requiresBiometricHsm = requiresBiometricHsm
        self.flagSecureSheet = flagSecureSheet
        self.kitFormat = kitFormat
        self.confirmationNonce = confirmationNonce
        self.burnableActive = burnableActive
        self.pqIdentity = pqIdentity
        self.cloudEgressBytes = cloudEgressBytes
        self.error = error
    }

    enum CodingKeys: String, CodingKey {
        case op, scope, status, error
        case requiresBiometricHsm, requires_biometric_hsm
        case flagSecureSheet, flag_secure_sheet
        case kitFormat, kit_format
        case confirmationNonce, confirmation_nonce
        case burnableActive, burnable_active
        case pqIdentity, pq_identity
        case cloudEgressBytes, cloud_egress_bytes, egress_cloud_bytes
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.op = (try? c.decode(String.self, forKey: .op)) ?? "security_status"
        self.scope = (try? c.decode(String.self, forKey: .scope)) ?? "confidant"
        self.status = (try? c.decode(String.self, forKey: .status)) ?? "security_status_ok"
        self.requiresBiometricHsm =
            c.decodeV44First(Bool.self, forKeys: [.requires_biometric_hsm, .requiresBiometricHsm]) ?? false
        self.flagSecureSheet =
            c.decodeV44First(Bool.self, forKeys: [.flag_secure_sheet, .flagSecureSheet]) ?? false
        self.kitFormat = c.decodeV44First(String.self, forKeys: [.kit_format, .kitFormat])
        self.confirmationNonce = c.decodeV44First(String.self, forKeys: [.confirmation_nonce, .confirmationNonce])
        self.burnableActive = c.decodeV44First(Bool.self, forKeys: [.burnable_active, .burnableActive])
        self.pqIdentity = c.decodeV44First(PqDeviceIdentityPublicModel.self, forKeys: [.pq_identity, .pqIdentity])
        self.cloudEgressBytes =
            c.decodeV44First(UInt64.self, forKeys: [.cloud_egress_bytes, .egress_cloud_bytes, .cloudEgressBytes]) ?? 0
        self.error = try? c.decodeIfPresent(String.self, forKey: .error)
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(op, forKey: .op)
        try c.encode(scope, forKey: .scope)
        try c.encode(status, forKey: .status)
        try c.encode(requiresBiometricHsm, forKey: .requires_biometric_hsm)
        try c.encode(flagSecureSheet, forKey: .flag_secure_sheet)
        try c.encodeIfPresent(kitFormat, forKey: .kit_format)
        try c.encodeIfPresent(confirmationNonce, forKey: .confirmation_nonce)
        try c.encodeIfPresent(burnableActive, forKey: .burnable_active)
        try c.encodeIfPresent(pqIdentity, forKey: .pq_identity)
        try c.encode(cloudEgressBytes, forKey: .cloud_egress_bytes)
        try c.encodeIfPresent(error, forKey: .error)
    }
}

// MARK: - Bounded Multi-Step Chain Execution & Atomic Rollback Models

/// Single step telemetry emitted inside `dispatch_chained_voice_calls` (`1..=3` bounded steps).
public struct ChainStepOutcome: Codable, Identifiable, Equatable, Sendable {
    public var id: Int { stepIndex }

    public let stepIndex: Int
    public let ok: Bool
    public let tool: String
    public let status: String
    public let fastPath: Bool
    public let appId: String?
    public let workspaceId: String?
    public let substitutedPlaceholders: [String]
    public let appliedChanges: [String]
    public let newVersion: Int?
    public let errorCode: String?
    public let elapsedMs: Double?
    public let clarification: VoiceClarificationPayload?

    public init(
        stepIndex: Int,
        ok: Bool,
        tool: String,
        status: String? = nil,
        fastPath: Bool = false,
        appId: String? = nil,
        workspaceId: String? = nil,
        substitutedPlaceholders: [String] = [],
        appliedChanges: [String] = [],
        newVersion: Int? = nil,
        errorCode: String? = nil,
        elapsedMs: Double? = nil,
        clarification: VoiceClarificationPayload? = nil
    ) {
        self.stepIndex = stepIndex
        self.ok = ok
        self.tool = tool
        if let status {
            self.status = status
        } else if clarification != nil {
            self.status = "paused_clarification"
        } else {
            self.status = ok ? "ok" : "failed"
        }
        self.fastPath = fastPath
        self.appId = appId
        self.workspaceId = workspaceId
        self.substitutedPlaceholders = substitutedPlaceholders
        self.appliedChanges = appliedChanges
        self.newVersion = newVersion
        self.errorCode = errorCode
        self.elapsedMs = elapsedMs
        self.clarification = clarification
    }

    enum CodingKeys: String, CodingKey {
        case stepIndex, step_index
        case ok, tool, status
        case fastPath, fast_path
        case appId, app_id, resolved_app_id
        case workspaceId, workspace_id, resolved_ws_id
        case substitutedPlaceholders, substituted_placeholders
        case appliedChanges, applied_changes
        case newVersion, new_version
        case errorCode, error_code
        case elapsedMs, elapsed_ms
        case clarification
        case substrate_result
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.stepIndex = c.decodeV44First(Int.self, forKeys: [.step_index, .stepIndex]) ?? 0
        self.ok = (try? c.decode(Bool.self, forKey: .ok)) ?? false
        self.tool = (try? c.decode(String.self, forKey: .tool)) ?? ""
        self.fastPath = c.decodeV44First(Bool.self, forKeys: [.fast_path, .fastPath]) ?? false
        self.appId = c.decodeV44First(String.self, forKeys: [.resolved_app_id, .app_id, .appId])
        self.workspaceId = c.decodeV44First(String.self, forKeys: [.resolved_ws_id, .workspace_id, .workspaceId])
        self.substitutedPlaceholders =
            c.decodeV44First([String].self, forKeys: [.substituted_placeholders, .substitutedPlaceholders]) ?? []
        self.appliedChanges =
            c.decodeV44First([String].self, forKeys: [.applied_changes, .appliedChanges]) ?? []
        self.newVersion = c.decodeV44First(Int.self, forKeys: [.new_version, .newVersion])
        self.errorCode = c.decodeV44First(String.self, forKeys: [.error_code, .errorCode])
        self.elapsedMs = c.decodeV44First(Double.self, forKeys: [.elapsed_ms, .elapsedMs])

        let decodedClarification =
            (try? c.decodeIfPresent(VoiceClarificationPayload.self, forKey: .clarification))
            ?? (self.tool == "ask_clarification"
                ? (try? c.decodeIfPresent(VoiceClarificationPayload.self, forKey: .substrate_result))
                : nil)
        self.clarification = decodedClarification

        if let explicitStatus = try? c.decodeIfPresent(String.self, forKey: .status), !explicitStatus.isEmpty {
            self.status = explicitStatus
        } else if decodedClarification != nil {
            self.status = "paused_clarification"
        } else {
            self.status = self.ok ? "ok" : "failed"
        }
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(stepIndex, forKey: .step_index)
        try c.encode(ok, forKey: .ok)
        try c.encode(tool, forKey: .tool)
        try c.encode(status, forKey: .status)
        try c.encode(fastPath, forKey: .fast_path)
        try c.encodeIfPresent(appId, forKey: .app_id)
        try c.encodeIfPresent(workspaceId, forKey: .workspace_id)
        try c.encode(substitutedPlaceholders, forKey: .substituted_placeholders)
        try c.encode(appliedChanges, forKey: .applied_changes)
        try c.encodeIfPresent(newVersion, forKey: .new_version)
        try c.encodeIfPresent(errorCode, forKey: .error_code)
        try c.encodeIfPresent(elapsedMs, forKey: .elapsed_ms)
        try c.encodeIfPresent(clarification, forKey: .clarification)
    }
}

/// Atomic pre-chain rollback target emitted alongside `rollback_snapshot_id`.
public struct ChainRollbackTarget: Codable, Equatable, Sendable {
    public let kind: String
    public let workspaceId: String?
    public let targetRef: String?
    public let appId: String?
    public let targetVersion: UInt64?
    public let createdInChain: Bool

    public init(
        kind: String,
        workspaceId: String? = nil,
        targetRef: String? = nil,
        appId: String? = nil,
        targetVersion: UInt64? = nil,
        createdInChain: Bool = false
    ) {
        self.kind = kind
        self.workspaceId = workspaceId
        self.targetRef = targetRef
        self.appId = appId
        self.targetVersion = targetVersion
        self.createdInChain = createdInChain
    }

    enum CodingKeys: String, CodingKey {
        case kind
        case workspaceId, workspace_id
        case targetRef, target_ref
        case appId, app_id
        case targetVersion, target_version
        case createdInChain, created_in_chain
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.kind = (try? c.decode(String.self, forKey: .kind)) ?? "micro_app_version"
        self.workspaceId = c.decodeV44First(String.self, forKeys: [.workspace_id, .workspaceId])
        self.targetRef = c.decodeV44First(String.self, forKeys: [.target_ref, .targetRef])
        self.appId = c.decodeV44First(String.self, forKeys: [.app_id, .appId])
        self.targetVersion = c.decodeV44First(UInt64.self, forKeys: [.target_version, .targetVersion])
        self.createdInChain = c.decodeV44First(Bool.self, forKeys: [.created_in_chain, .createdInChain]) ?? false
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(kind, forKey: .kind)
        try c.encodeIfPresent(workspaceId, forKey: .workspace_id)
        try c.encodeIfPresent(targetRef, forKey: .target_ref)
        try c.encodeIfPresent(appId, forKey: .app_id)
        try c.encodeIfPresent(targetVersion, forKey: .target_version)
        try c.encode(createdInChain, forKey: .created_in_chain)
    }
}

/// UI lifecycle state for a chain's 1-tap atomic rollback button.
public enum ChainRollbackState: Equatable, Sendable {
    case available
    case rollingBack
    case rolledBack(summary: String)
    case failed(String)
}

/// Bounded multi-step (`1..=3`) chain dispatch outcome returned by `sw_mobile_voice_command_with_context`.
public struct ChainedVoiceDispatchResult: Codable, Identifiable, Equatable, Sendable {
    public var id: String {
        rollbackSnapshotId ?? "chain_\(tools.joined(separator: "_"))_\(steps.count)"
    }

    public let ok: Bool
    public let tools: [String]
    public let steps: [ChainStepOutcome]
    public let pausedForClarification: Bool
    public let lastAppId: String?
    public let lastWsId: String?
    public let rollbackSnapshotId: String?
    public let canRollback: Bool
    public let rollbackTargets: [ChainRollbackTarget]
    public let spokenReply: String
    public let inferenceMode: InferenceMode
    public let cloudEgressBytes: UInt64
    public var rollbackState: ChainRollbackState

    public init(
        ok: Bool,
        tools: [String],
        steps: [ChainStepOutcome],
        pausedForClarification: Bool = false,
        lastAppId: String? = nil,
        lastWsId: String? = nil,
        rollbackSnapshotId: String? = nil,
        canRollback: Bool? = nil,
        rollbackTargets: [ChainRollbackTarget] = [],
        spokenReply: String = "",
        inferenceMode: InferenceMode = .offlineDeterministic,
        cloudEgressBytes: UInt64 = 0,
        rollbackState: ChainRollbackState = .available
    ) {
        self.ok = ok
        self.tools = tools
        self.steps = steps
        self.pausedForClarification = pausedForClarification
        self.lastAppId = lastAppId
        self.lastWsId = lastWsId
        self.rollbackSnapshotId = rollbackSnapshotId
        self.canRollback = canRollback ?? (rollbackSnapshotId != nil || !rollbackTargets.isEmpty)
        self.rollbackTargets = rollbackTargets
        self.spokenReply = spokenReply
        self.inferenceMode = inferenceMode
        self.cloudEgressBytes = cloudEgressBytes
        self.rollbackState = rollbackState
    }

    enum CodingKeys: String, CodingKey {
        case ok, tools
        case steps, chain_steps
        case pausedForClarification, paused_for_clarification
        case lastAppId, last_app_id
        case lastWsId, last_ws_id
        case rollbackSnapshotId, rollback_snapshot_id
        case canRollback, can_rollback
        case rollbackTargets, rollback_targets
        case spokenReply, spoken_reply
        case inferenceMode, inference_mode
        case cloudEgressBytes, cloud_egress_bytes, egress_cloud_bytes
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.ok = (try? c.decode(Bool.self, forKey: .ok)) ?? false
        self.tools = (try? c.decode([String].self, forKey: .tools)) ?? []

        let decodedSteps = c.decodeV44First([ChainStepOutcome].self, forKeys: [.chain_steps, .steps]) ?? []
        // Normalize sequential step indices when Rust omits explicit step_index.
        let needsIndexBackfill = decodedSteps.count > 1 && decodedSteps.allSatisfy { $0.stepIndex == 0 }
        if needsIndexBackfill {
            self.steps = decodedSteps.enumerated().map { idx, step in
                ChainStepOutcome(
                    stepIndex: idx,
                    ok: step.ok,
                    tool: step.tool,
                    status: step.status,
                    fastPath: step.fastPath,
                    appId: step.appId,
                    workspaceId: step.workspaceId,
                    substitutedPlaceholders: step.substitutedPlaceholders,
                    appliedChanges: step.appliedChanges,
                    newVersion: step.newVersion,
                    errorCode: step.errorCode,
                    elapsedMs: step.elapsedMs,
                    clarification: step.clarification
                )
            }
        } else {
            self.steps = decodedSteps
        }

        self.pausedForClarification =
            c.decodeV44First(Bool.self, forKeys: [.paused_for_clarification, .pausedForClarification]) ?? false
        self.lastAppId = c.decodeV44First(String.self, forKeys: [.last_app_id, .lastAppId])
        self.lastWsId = c.decodeV44First(String.self, forKeys: [.last_ws_id, .lastWsId])
        let snapId = c.decodeV44First(String.self, forKeys: [.rollback_snapshot_id, .rollbackSnapshotId])
        self.rollbackSnapshotId = snapId
        let targets = c.decodeV44First([ChainRollbackTarget].self, forKeys: [.rollback_targets, .rollbackTargets]) ?? []
        self.rollbackTargets = targets
        self.canRollback = c.decodeV44First(Bool.self, forKeys: [.can_rollback, .canRollback])
            ?? (snapId != nil || !targets.isEmpty)
        self.spokenReply = c.decodeV44First(String.self, forKeys: [.spoken_reply, .spokenReply]) ?? ""
        self.inferenceMode = c.decodeV44First(InferenceMode.self, forKeys: [.inference_mode, .inferenceMode])
            ?? .offlineDeterministic
        self.cloudEgressBytes =
            c.decodeV44First(UInt64.self, forKeys: [.cloud_egress_bytes, .egress_cloud_bytes, .cloudEgressBytes]) ?? 0
        self.rollbackState = .available
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(ok, forKey: .ok)
        try c.encode(tools, forKey: .tools)
        try c.encode(steps, forKey: .chain_steps)
        try c.encode(pausedForClarification, forKey: .paused_for_clarification)
        try c.encodeIfPresent(lastAppId, forKey: .last_app_id)
        try c.encodeIfPresent(lastWsId, forKey: .last_ws_id)
        try c.encodeIfPresent(rollbackSnapshotId, forKey: .rollback_snapshot_id)
        try c.encode(canRollback, forKey: .can_rollback)
        try c.encode(rollbackTargets, forKey: .rollback_targets)
        try c.encode(spokenReply, forKey: .spoken_reply)
        try c.encode(inferenceMode, forKey: .inference_mode)
        try c.encode(cloudEgressBytes, forKey: .cloud_egress_bytes)
    }
}

// MARK: - Hardware Biometric Approval Proof & Shamir GF(256) Models

/// Hardware-bound biometric approval proof matching Rust `pq_identity::BiometricApprovalProof`
/// (`pq_identity.rs:865-876`) with enrolled P-256 public key and verifiable ECDSA signature (`Mobile P1 #4`).
public struct BiometricApprovalProofModel: Codable, Equatable, Sendable {
    public static let maxProofAgeSeconds: UInt64 = 300
    public static let maxFutureSkewSeconds: UInt64 = 30

    public let challengeNonce: String
    public let intentSha256: String
    public let hsmPosture: String
    public let attestationPayload: String
    public let publicKeyHex: String?
    public let verifiedAtUnix: UInt64

    public init(
        challengeNonce: String,
        intentSha256: String,
        hsmPosture: String,
        attestationPayload: String,
        verifiedAtUnix: UInt64,
        publicKeyHex: String? = nil
    ) {
        self.challengeNonce = challengeNonce
        self.intentSha256 = intentSha256
        self.hsmPosture = hsmPosture
        self.attestationPayload = attestationPayload
        self.publicKeyHex = publicKeyHex?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        self.verifiedAtUnix = verifiedAtUnix
    }

    enum CodingKeys: String, CodingKey {
        case challengeNonce, challenge_nonce
        case intentSha256, intent_sha256
        case hsmPosture, hsm_posture
        case attestationPayload, attestation_payload
        case publicKeyHex, public_key_hex, biometric_pubkey_hex
        case verifiedAtUnix, verified_at_unix
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.challengeNonce = c.decodeV44First(String.self, forKeys: [.challenge_nonce, .challengeNonce]) ?? ""
        self.intentSha256 = c.decodeV44First(String.self, forKeys: [.intent_sha256, .intentSha256]) ?? ""
        self.hsmPosture = c.decodeV44First(String.self, forKeys: [.hsm_posture, .hsmPosture]) ?? "unknown"
        self.attestationPayload = c.decodeV44First(String.self, forKeys: [.attestation_payload, .attestationPayload]) ?? ""
        self.publicKeyHex = c.decodeV44First(
            String.self,
            forKeys: [.public_key_hex, .publicKeyHex, .biometric_pubkey_hex]
        )?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        self.verifiedAtUnix = c.decodeV44First(UInt64.self, forKeys: [.verified_at_unix, .verifiedAtUnix]) ?? 0
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(challengeNonce, forKey: .challenge_nonce)
        try c.encode(intentSha256, forKey: .intent_sha256)
        try c.encode(hsmPosture, forKey: .hsm_posture)
        try c.encode(attestationPayload, forKey: .attestation_payload)
        try c.encodeIfPresent(publicKeyHex, forKey: .public_key_hex)
        try c.encode(verifiedAtUnix, forKey: .verified_at_unix)
    }

    /// Canonical SHA-256 hex digest over `"<nonce>|<intentSummary>"`.
    public static func computeIntentSha256(challengeNonce: String, intentSummary: String) -> String {
        let trimmedNonce = challengeNonce.trimmingCharacters(in: .whitespacesAndNewlines)
        let digestInput = Data("\(trimmedNonce)|\(intentSummary)".utf8)
        return SHA256.hash(data: digestInput).map { String(format: "%02x", $0) }.joined()
    }

    /// Deterministically signs a canonical `BiometricApprovalProofModel` using a `P256.Signing.PrivateKey`.
    public static func signWithP256(
        privateKey: P256.Signing.PrivateKey,
        challengeNonce: String,
        intentSummary: String,
        hsmPosture: String,
        verifiedAtUnix: UInt64 = UInt64(Date().timeIntervalSince1970)
    ) throws -> BiometricApprovalProofModel {
        let trimmedNonce = challengeNonce.trimmingCharacters(in: .whitespacesAndNewlines)
        let intentSha = computeIntentSha256(challengeNonce: trimmedNonce, intentSummary: intentSummary)
        let sig = try privateKey.signature(for: Data(intentSha.utf8))
        let sigHex = sig.derRepresentation.map { String(format: "%02x", $0) }.joined()
        let pubHex = privateKey.publicKey.x963Representation.map { String(format: "%02x", $0) }.joined()
        return BiometricApprovalProofModel(
            challengeNonce: trimmedNonce,
            intentSha256: intentSha,
            hsmPosture: hsmPosture,
            attestationPayload: sigHex,
            verifiedAtUnix: verifiedAtUnix,
            publicKeyHex: pubHex
        )
    }

    /// Cryptographically verifies the P-256 ECDSA DER signature in `attestationPayload` against `publicKeyHex`
    /// over `Data(intentSha256.utf8)`, enforcing challenge-nonce equality, honest posture allowlist, and bounded timestamp age (`Mobile P1 #4`).
    public func verifyCryptographicSignature(
        expectedChallengeNonce: String,
        expectedIntentSummary: String? = nil,
        expectedPublicKeyHex: String? = nil,
        nowUnix: UInt64 = UInt64(Date().timeIntervalSince1970),
        requireHardwareEnclavePosture: Bool = false
    ) throws {
        let trimmedExpectedNonce = expectedChallengeNonce.trimmingCharacters(in: .whitespacesAndNewlines)
        guard trimmedExpectedNonce.count >= 16,
              challengeNonce.trimmingCharacters(in: .whitespacesAndNewlines) == trimmedExpectedNonce
        else {
            throw SelfwareCoreError.backendError("Biometric approval proof rejected: challenge_nonce mismatch.")
        }

        let cleanedIntentSha = intentSha256.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard MeshHexCodec.isValidLowerOrUpperHex(cleanedIntentSha, byteCount: 32) else {
            throw SelfwareCoreError.backendError("Biometric approval proof rejected: malformed 64-hex intent_sha256.")
        }
        if let expectedIntentSummary {
            let expectedSha = Self.computeIntentSha256(
                challengeNonce: trimmedExpectedNonce,
                intentSummary: expectedIntentSummary
            )
            guard cleanedIntentSha == expectedSha else {
                throw SelfwareCoreError.backendError("Biometric approval proof rejected: intent_sha256 mismatch for intent.")
            }
        }

        #if DEBUG
        let hardwarePostures: Set<String> = ["secure_enclave", "enrolled_p256_root"]
        #else
        let hardwarePostures: Set<String> = ["secure_enclave"]
        #endif
        let allowedPostures: Set<String> = requireHardwareEnclavePosture
            ? hardwarePostures
            : hardwarePostures.union(["ios_simulator_virtual_keychain", "software_ephemeral_p256_fallback"])
        let cleanPosture = hsmPosture.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard allowedPostures.contains(cleanPosture) else {
            throw SelfwareCoreError.backendError("Biometric approval proof rejected: untrusted hsm_posture '\(hsmPosture)'.")
        }

        guard verifiedAtUnix > 0,
              verifiedAtUnix <= nowUnix &+ Self.maxFutureSkewSeconds,
              nowUnix <= verifiedAtUnix &+ Self.maxProofAgeSeconds
        else {
            throw SelfwareCoreError.backendError("Biometric approval proof rejected: timestamp out of freshness window.")
        }

        guard let rawPubHex = publicKeyHex?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !rawPubHex.isEmpty
        else {
            throw SelfwareCoreError.backendError("Biometric approval proof rejected: missing enrolled P-256 public_key_hex.")
        }
        if let pinnedPub = expectedPublicKeyHex?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
           !pinnedPub.isEmpty,
           rawPubHex != pinnedPub
        {
            throw SelfwareCoreError.backendError("Biometric approval proof rejected: P-256 public_key_hex mismatch against enrolled key.")
        }

        let verifyingKey: P256.Signing.PublicKey
        if let x963Data = MeshHexCodec.decodeHex(rawPubHex, expectedBytes: 65) {
            do {
                verifyingKey = try P256.Signing.PublicKey(x963Representation: x963Data)
            } catch {
                throw SelfwareCoreError.backendError("Biometric approval proof rejected: invalid X9.63 P-256 public key.")
            }
        } else if let derData = MeshHexCodec.decodeHex(rawPubHex), !derData.isEmpty {
            do {
                verifyingKey = try P256.Signing.PublicKey(derRepresentation: derData)
            } catch {
                throw SelfwareCoreError.backendError("Biometric approval proof rejected: invalid DER P-256 public key.")
            }
        } else {
            throw SelfwareCoreError.backendError("Biometric approval proof rejected: malformed P-256 public_key_hex.")
        }

        let cleanSigHex = attestationPayload.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let sigBytes = MeshHexCodec.decodeHex(cleanSigHex), !sigBytes.isEmpty else {
            throw SelfwareCoreError.backendError("Biometric approval proof rejected: malformed P-256 signature or CBOR assertion hex.")
        }
        do {
            try BiometricHardwareAssertion.verifyP256DerOrAppAttestAssertionOrThrow(
                signatureBytes: sigBytes,
                publicKey: verifyingKey,
                transcriptData: Data(cleanedIntentSha.utf8)
            )
        } catch {
            throw SelfwareCoreError.backendError(
                "Biometric approval proof rejected: P-256 ECDSA / App Attest CBOR assertion verification failed."
            )
        }
    }
}

/// Output of splitting a 256-bit `R_pq` root into M-of-N `swpqs1...` Bech32m shares
/// (`pq_identity::ShamirRecoveryKit`, `sw_mobile_pq_split_shamir_json`).
public struct ShamirRecoveryKitModel: Codable, Equatable, Sendable {
    public let thresholdM: UInt8
    public let totalN: UInt8
    public let recoveryFingerprintHex: String
    public let sharesBech32m: [String]
    public let cloudEgressBytes: UInt64

    public init(
        thresholdM: UInt8,
        totalN: UInt8,
        recoveryFingerprintHex: String,
        sharesBech32m: [String],
        cloudEgressBytes: UInt64 = 0
    ) {
        self.thresholdM = thresholdM
        self.totalN = totalN
        self.recoveryFingerprintHex = recoveryFingerprintHex
        self.sharesBech32m = sharesBech32m
        self.cloudEgressBytes = cloudEgressBytes
    }

    enum CodingKeys: String, CodingKey {
        case thresholdM, threshold_m
        case totalN, total_n
        case recoveryFingerprintHex, recovery_fingerprint_hex
        case sharesBech32m, shares_bech32m
        case cloudEgressBytes, cloud_egress_bytes, egress_cloud_bytes
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.thresholdM = c.decodeV44First(UInt8.self, forKeys: [.threshold_m, .thresholdM]) ?? 2
        self.totalN = c.decodeV44First(UInt8.self, forKeys: [.total_n, .totalN]) ?? 3
        self.recoveryFingerprintHex =
            c.decodeV44First(String.self, forKeys: [.recovery_fingerprint_hex, .recoveryFingerprintHex]) ?? ""
        self.sharesBech32m =
            c.decodeV44First([String].self, forKeys: [.shares_bech32m, .sharesBech32m]) ?? []
        self.cloudEgressBytes =
            c.decodeV44First(UInt64.self, forKeys: [.cloud_egress_bytes, .egress_cloud_bytes, .cloudEgressBytes]) ?? 0
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(thresholdM, forKey: .threshold_m)
        try c.encode(totalN, forKey: .total_n)
        try c.encode(recoveryFingerprintHex, forKey: .recovery_fingerprint_hex)
        try c.encode(sharesBech32m, forKey: .shares_bech32m)
        try c.encode(cloudEgressBytes, forKey: .cloud_egress_bytes)
    }
}

/// Non-secret metadata returned by stateless `sw_mobile_pq_decode_shamir_share_json`.
/// Never contains raw `share_y` secret polynomial bytes.
public struct ShamirShareMetadataModel: Codable, Identifiable, Equatable, Sendable {
    public var id: String { "\(rootFpPrefixHex)_\(shareIndex)_of_\(totalN)" }

    public let version: UInt8
    public let thresholdM: UInt8
    public let totalN: UInt8
    public let shareIndex: UInt8
    public let rootFpPrefixHex: String

    public init(
        version: UInt8 = 1,
        thresholdM: UInt8,
        totalN: UInt8,
        shareIndex: UInt8,
        rootFpPrefixHex: String
    ) {
        self.version = version
        self.thresholdM = thresholdM
        self.totalN = totalN
        self.shareIndex = shareIndex
        self.rootFpPrefixHex = rootFpPrefixHex
    }

    enum CodingKeys: String, CodingKey {
        case version
        case thresholdM, threshold_m
        case totalN, total_n
        case shareIndex, share_index
        case rootFpPrefixHex, root_fp_prefix_hex
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.version = (try? c.decode(UInt8.self, forKey: .version)) ?? 1
        self.thresholdM = c.decodeV44First(UInt8.self, forKeys: [.threshold_m, .thresholdM]) ?? 2
        self.totalN = c.decodeV44First(UInt8.self, forKeys: [.total_n, .totalN]) ?? 3
        self.shareIndex = c.decodeV44First(UInt8.self, forKeys: [.share_index, .shareIndex]) ?? 1
        self.rootFpPrefixHex =
            c.decodeV44First(String.self, forKeys: [.root_fp_prefix_hex, .rootFpPrefixHex]) ?? ""
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(version, forKey: .version)
        try c.encode(thresholdM, forKey: .threshold_m)
        try c.encode(totalN, forKey: .total_n)
        try c.encode(shareIndex, forKey: .share_index)
        try c.encode(rootFpPrefixHex, forKey: .root_fp_prefix_hex)
    }
}

/// Cryptographic verification report for a workspace's `ML-DSA-65` commit chain
/// (`workspace_scm::CommitChainVerification`, `sw_mobile_workspace_verify_pq_chain_json`).
public struct WorkspacePqChainVerificationModel: Codable, Equatable, Sendable {
    public let workspaceId: String
    public let branch: String
    public let commitsChecked: Int
    public let pqSignedCommits: Int
    public let valid: Bool
    public let error: String?
    public let cloudEgressBytes: UInt64

    public init(
        workspaceId: String,
        branch: String,
        commitsChecked: Int,
        pqSignedCommits: Int,
        valid: Bool,
        error: String? = nil,
        cloudEgressBytes: UInt64 = 0
    ) {
        self.workspaceId = workspaceId
        self.branch = branch
        self.commitsChecked = commitsChecked
        self.pqSignedCommits = pqSignedCommits
        self.valid = valid
        self.error = error
        self.cloudEgressBytes = cloudEgressBytes
    }

    enum CodingKeys: String, CodingKey {
        case workspaceId, workspace_id
        case branch
        case commitsChecked, commits_checked
        case pqSignedCommits, pq_signed_commits
        case valid
        case error
        case cloudEgressBytes, cloud_egress_bytes, egress_cloud_bytes
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.workspaceId = c.decodeV44First(String.self, forKeys: [.workspace_id, .workspaceId]) ?? ""
        self.branch = (try? c.decode(String.self, forKey: .branch)) ?? "main"
        self.commitsChecked = c.decodeV44First(Int.self, forKeys: [.commits_checked, .commitsChecked]) ?? 0
        self.pqSignedCommits = c.decodeV44First(Int.self, forKeys: [.pq_signed_commits, .pqSignedCommits]) ?? 0
        self.valid = (try? c.decode(Bool.self, forKey: .valid)) ?? false
        self.error = try? c.decodeIfPresent(String.self, forKey: .error)
        self.cloudEgressBytes =
            c.decodeV44First(UInt64.self, forKeys: [.cloud_egress_bytes, .egress_cloud_bytes, .cloudEgressBytes]) ?? 0
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(workspaceId, forKey: .workspace_id)
        try c.encode(branch, forKey: .branch)
        try c.encode(commitsChecked, forKey: .commits_checked)
        try c.encode(pqSignedCommits, forKey: .pq_signed_commits)
        try c.encode(valid, forKey: .valid)
        try c.encodeIfPresent(error, forKey: .error)
        try c.encode(cloudEgressBytes, forKey: .cloud_egress_bytes)
    }
}

/// Single-use receipt emitted by `sw_mobile_confirm_biometric_intent_json` after verifying
/// a hardware-bound `BiometricApprovalProofModel`.
public struct BiometricIntentReceiptModel: Codable, Equatable, Sendable {
    public let nonce: String
    public let intentSha256: String
    public let tool: String
    public let op: String
    public let target: String?
    public let selectedOption: String?
    public let hsmPosture: String
    public let verifiedAtUnix: UInt64

    public init(
        nonce: String,
        intentSha256: String,
        tool: String,
        op: String,
        target: String? = nil,
        selectedOption: String? = nil,
        hsmPosture: String,
        verifiedAtUnix: UInt64
    ) {
        self.nonce = nonce
        self.intentSha256 = intentSha256
        self.tool = tool
        self.op = op
        self.target = target
        self.selectedOption = selectedOption
        self.hsmPosture = hsmPosture
        self.verifiedAtUnix = verifiedAtUnix
    }

    enum CodingKeys: String, CodingKey {
        case nonce
        case intentSha256, intent_sha256
        case tool, op, target
        case selectedOption, selected_option
        case hsmPosture, hsm_posture
        case verifiedAtUnix, verified_at_unix
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.nonce = (try? c.decode(String.self, forKey: .nonce)) ?? ""
        self.intentSha256 = c.decodeV44First(String.self, forKeys: [.intent_sha256, .intentSha256]) ?? ""
        self.tool = (try? c.decode(String.self, forKey: .tool)) ?? ""
        self.op = (try? c.decode(String.self, forKey: .op)) ?? ""
        self.target = try? c.decodeIfPresent(String.self, forKey: .target)
        self.selectedOption = c.decodeV44First(String.self, forKeys: [.selected_option, .selectedOption])
        self.hsmPosture = c.decodeV44First(String.self, forKeys: [.hsm_posture, .hsmPosture]) ?? "unknown"
        self.verifiedAtUnix = c.decodeV44First(UInt64.self, forKeys: [.verified_at_unix, .verifiedAtUnix]) ?? 0
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(nonce, forKey: .nonce)
        try c.encode(intentSha256, forKey: .intent_sha256)
        try c.encode(tool, forKey: .tool)
        try c.encode(op, forKey: .op)
        try c.encodeIfPresent(target, forKey: .target)
        try c.encodeIfPresent(selectedOption, forKey: .selected_option)
        try c.encode(hsmPosture, forKey: .hsm_posture)
        try c.encode(verifiedAtUnix, forKey: .verified_at_unix)
    }
}

/// Typed response returned by `sw_mobile_confirm_biometric_intent_json`.
public struct BiometricIntentConfirmationResult: Codable, Equatable, Sendable {
    public let ok: Bool
    public let approved: Bool
    public let intentReceipt: BiometricIntentReceiptModel?
    public let cloudEgressBytes: UInt64

    public init(
        ok: Bool,
        approved: Bool,
        intentReceipt: BiometricIntentReceiptModel? = nil,
        cloudEgressBytes: UInt64 = 0
    ) {
        self.ok = ok
        self.approved = approved
        self.intentReceipt = intentReceipt
        self.cloudEgressBytes = cloudEgressBytes
    }

    enum CodingKeys: String, CodingKey {
        case ok, approved
        case intentReceipt, intent_receipt
        case cloudEgressBytes, cloud_egress_bytes, egress_cloud_bytes
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.ok = (try? c.decode(Bool.self, forKey: .ok)) ?? false
        self.approved = (try? c.decode(Bool.self, forKey: .approved)) ?? false
        self.intentReceipt = c.decodeV44First(
            BiometricIntentReceiptModel.self,
            forKeys: [.intent_receipt, .intentReceipt]
        )
        self.cloudEgressBytes =
            c.decodeV44First(UInt64.self, forKeys: [.cloud_egress_bytes, .egress_cloud_bytes, .cloudEgressBytes]) ?? 0
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(ok, forKey: .ok)
        try c.encode(approved, forKey: .approved)
        try c.encodeIfPresent(intentReceipt, forKey: .intent_receipt)
        try c.encode(cloudEgressBytes, forKey: .cloud_egress_bytes)
    }
}

/// Restored workspace entry inside `ChainRollbackResultModel`.
public struct ChainRestoredWorkspaceModel: Codable, Equatable, Sendable {
    public let workspaceId: String
    public let restoredRef: String

    public init(workspaceId: String, restoredRef: String) {
        self.workspaceId = workspaceId
        self.restoredRef = restoredRef
    }

    enum CodingKeys: String, CodingKey {
        case workspaceId, workspace_id
        case restoredRef, restored_ref
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.workspaceId = c.decodeV44First(String.self, forKeys: [.workspace_id, .workspaceId]) ?? ""
        self.restoredRef = c.decodeV44First(String.self, forKeys: [.restored_ref, .restoredRef]) ?? "HEAD~1"
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(workspaceId, forKey: .workspace_id)
        try c.encode(restoredRef, forKey: .restored_ref)
    }
}

/// Restored or removed micro-app entry inside `ChainRollbackResultModel`.
public struct ChainRestoredAppModel: Codable, Equatable, Sendable {
    public let appId: String
    public let restoredVersion: UInt64?
    public let removedCreatedApp: Bool

    public init(appId: String, restoredVersion: UInt64? = nil, removedCreatedApp: Bool = false) {
        self.appId = appId
        self.restoredVersion = restoredVersion
        self.removedCreatedApp = removedCreatedApp
    }

    enum CodingKeys: String, CodingKey {
        case appId, app_id
        case restoredVersion, restored_version
        case removedCreatedApp, removed_created_app
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.appId = c.decodeV44First(String.self, forKeys: [.app_id, .appId]) ?? ""
        self.restoredVersion = c.decodeV44First(UInt64.self, forKeys: [.restored_version, .restoredVersion])
        self.removedCreatedApp =
            c.decodeV44First(Bool.self, forKeys: [.removed_created_app, .removedCreatedApp]) ?? false
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(appId, forKey: .app_id)
        try c.encodeIfPresent(restoredVersion, forKey: .restored_version)
        try c.encode(removedCreatedApp, forKey: .removed_created_app)
    }
}

/// Typed outcome returned by `sw_mobile_rollback_chain_snapshot_json`.
public struct ChainRollbackResultModel: Codable, Equatable, Sendable {
    public let ok: Bool
    public let rollbackSnapshotId: String
    public let rollbackTargets: [ChainRollbackTarget]
    public let restoredWorkspaces: [ChainRestoredWorkspaceModel]
    public let restoredApps: [ChainRestoredAppModel]
    public let opGeneration: UInt64?
    public let recoveryPending: Bool
    public let cloudEgressBytes: UInt64

    public init(
        ok: Bool,
        rollbackSnapshotId: String,
        rollbackTargets: [ChainRollbackTarget] = [],
        restoredWorkspaces: [ChainRestoredWorkspaceModel] = [],
        restoredApps: [ChainRestoredAppModel] = [],
        opGeneration: UInt64? = nil,
        recoveryPending: Bool = false,
        cloudEgressBytes: UInt64 = 0
    ) {
        self.ok = ok
        self.rollbackSnapshotId = rollbackSnapshotId
        self.rollbackTargets = rollbackTargets
        self.restoredWorkspaces = restoredWorkspaces
        self.restoredApps = restoredApps
        self.opGeneration = opGeneration
        self.recoveryPending = recoveryPending
        self.cloudEgressBytes = cloudEgressBytes
    }

    enum CodingKeys: String, CodingKey {
        case ok
        case rollbackSnapshotId, rollback_snapshot_id
        case rollbackTargets, rollback_targets
        case restoredWorkspaces, restored_workspaces
        case restoredApps, restored_apps
        case opGeneration, op_generation
        case recoveryPending, recovery_pending
        case cloudEgressBytes, cloud_egress_bytes, egress_cloud_bytes
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.ok = (try? c.decode(Bool.self, forKey: .ok)) ?? false
        self.rollbackSnapshotId =
            c.decodeV44First(String.self, forKeys: [.rollback_snapshot_id, .rollbackSnapshotId]) ?? ""
        self.rollbackTargets =
            c.decodeV44First([ChainRollbackTarget].self, forKeys: [.rollback_targets, .rollbackTargets]) ?? []
        self.restoredWorkspaces =
            c.decodeV44First([ChainRestoredWorkspaceModel].self, forKeys: [.restored_workspaces, .restoredWorkspaces]) ?? []
        self.restoredApps =
            c.decodeV44First([ChainRestoredAppModel].self, forKeys: [.restored_apps, .restoredApps]) ?? []
        self.opGeneration =
            c.decodeV44First(UInt64.self, forKeys: [.op_generation, .opGeneration])
        self.recoveryPending =
            c.decodeV44First(Bool.self, forKeys: [.recovery_pending, .recoveryPending]) ?? false
        self.cloudEgressBytes =
            c.decodeV44First(UInt64.self, forKeys: [.cloud_egress_bytes, .egress_cloud_bytes, .cloudEgressBytes]) ?? 0
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(ok, forKey: .ok)
        try c.encode(rollbackSnapshotId, forKey: .rollback_snapshot_id)
        try c.encode(rollbackTargets, forKey: .rollback_targets)
        try c.encode(restoredWorkspaces, forKey: .restored_workspaces)
        try c.encode(restoredApps, forKey: .restored_apps)
        try c.encodeIfPresent(opGeneration, forKey: .op_generation)
        try c.encode(recoveryPending, forKey: .recovery_pending)
        try c.encode(cloudEgressBytes, forKey: .cloud_egress_bytes)
    }
}

// MARK: - Private Decoding Helper

private extension KeyedDecodingContainer {
    func decodeV44First<T: Decodable>(_ type: T.Type, forKeys keys: [Key]) -> T? {
        for key in keys {
            if let value = try? decodeIfPresent(type, forKey: key) {
                return value
            }
        }
        return nil
    }
}
