import Foundation
import SelfwareCoreBridge
import SwiftUI

// Re-export canonical DeviceMeshHub wire models from SelfwareCoreBridge.
public typealias MobilePendingApproval = SelfwareCoreBridge.MobilePendingApproval
public typealias MeshPairAckEnvelope = SelfwareCoreBridge.MeshPairAckEnvelope
public typealias MeshApprovalsPollEnvelope = SelfwareCoreBridge.MeshApprovalsPollEnvelope
public typealias MeshDecideAckEnvelope = SelfwareCoreBridge.MeshDecideAckEnvelope
public typealias MeshProtocolSchemas = SelfwareCoreBridge.MeshProtocolSchemas

// MARK: - Control Plane Domain Models

/// Selfware's 4 canonical execution modes with distinct semantic risk colors.
public enum ExecutionMode: String, CaseIterable, Identifiable, Sendable {
    case askFirst = "Ask-First"
    case autoEdit = "Auto-Edit"
    case safe = "Safe"
    case yolo = "YOLO"

    public var id: String { rawValue }

    public var riskSummary: String {
        switch self {
        case .askFirst: return "Confirms shell, file writes & path guards"
        case .autoEdit: return "Auto-applies file edits; confirms commands"
        case .safe: return "Read-only inspection & dry-run planning"
        case .yolo: return "Autonomous loop (remote YOLO still blocked 403)"
        }
    }

    public var badgeLevel: HonestStatusBadge.Level {
        switch self {
        case .askFirst: return .info
        case .autoEdit: return .verified
        case .safe: return .partial
        case .yolo: return .blocked
        }
    }

    public var color: Color {
        switch self {
        case .askFirst: return SelfwarePalette.stateRunning
        case .autoEdit: return SelfwarePalette.stateVerified
        case .safe: return SelfwarePalette.stateApproval
        case .yolo: return SelfwarePalette.stateGuardrail
        }
    }
}

/// Multi-agent swarm worker role filter tabs.
public enum SwarmWorkerRole: String, CaseIterable, Identifiable, Sendable {
    case all = "All"
    case architect = "Architect"
    case coder = "Coder"
    case tester = "Tester"
    case reviewer = "Reviewer"

    public var id: String { rawValue }
}

/// Semantic tool/step state aligned to Selfware's OLED palette.
public enum TraceStepState: String, Sendable, Equatable {
    case running = "RUNNING"
    case approval = "NEEDS APPROVAL"
    case verified = "VERIFIED"
    case partial = "PARTIAL"
    case guardrail = "GUARDRAIL"

    public var color: Color {
        switch self {
        case .running: return SelfwarePalette.stateRunning
        case .approval, .partial: return SelfwarePalette.stateApproval
        case .verified: return SelfwarePalette.stateVerified
        case .guardrail: return SelfwarePalette.stateGuardrail
        }
    }

    public var badgeLevel: HonestStatusBadge.Level {
        switch self {
        case .running: return .info
        case .approval, .partial: return .partial
        case .verified: return .verified
        case .guardrail: return .blocked
        }
    }
}

/// Collapsible Plan -> Do -> Verify -> Reflect agent trace card.
public struct PdvrTraceCardModel: Identifiable, Equatable, Sendable {
    public let id: String
    public let stepLabel: String
    public let title: String
    public let role: SwarmWorkerRole
    public let state: TraceStepState
    public let filePath: String
    public let durationMs: Int
    public let tokensUsed: Int
    public let plan: String
    public let action: String
    public let verify: String
    public let reflect: String

    public init(
        id: String,
        stepLabel: String,
        title: String,
        role: SwarmWorkerRole,
        state: TraceStepState,
        filePath: String,
        durationMs: Int,
        tokensUsed: Int,
        plan: String,
        action: String,
        verify: String,
        reflect: String
    ) {
        self.id = id
        self.stepLabel = stepLabel
        self.title = title
        self.role = role
        self.state = state
        self.filePath = filePath
        self.durationMs = durationMs
        self.tokensUsed = tokensUsed
        self.plan = plan
        self.action = action
        self.verify = verify
        self.reflect = reflect
    }
}

/// Checkpoint entry for Frost Recovery (`selfware resume` / local encrypted vault rollback).
public struct FrostCheckpointEntry: Identifiable, Equatable, Sendable {
    public let id: String
    public let label: String
    public let timestamp: String
    public let state: TraceStepState
    public let appId: String?

    public init(
        id: String,
        label: String,
        timestamp: String,
        state: TraceStepState,
        appId: String? = nil
    ) {
        self.id = id
        self.label = label
        self.timestamp = timestamp
        self.state = state
        self.appId = appId
    }
}

// MARK: - Production vs Preview-Sandbox Control Plane Store (P0 #2, P0 #3, P0 #4, P1 #8)

/// Transactional hardware-backed Control Plane controller.
///
/// - **Production Mode (`isPreviewMode == false`, default):**
///   Initializes strictly empty and unmeasured (`pendingApprovals = []`, `pdvrCards = []`,
///   `checkpoints = []`, `contextUsedTokens = nil`, `contextWindowTokens = nil`,
///   `budgetUsedPercent = nil`) — zero hardcoded token gauges, zero fake `"VERIFIED"` PDVR cards,
///   and zero unverified pairing or approval commits.
/// - **Preview Sandbox Mode (`isPreviewMode == true` or `-SELFWARE_CONTROL_PREVIEW` launch flag):**
///   Displays an unmistakable all-screen `PREVIEW SANDBOX — DEMO DATA ONLY` banner, renders demo
///   fixtures from isolated sandbox state, and **never** invokes production FFI (`pairLanNode`,
///   `decideRemoteApproval`, `cancelOperation`, `rollbackMicroApp`) or alters `PrivacyLedger`.
@MainActor
public final class ControlPlaneStore: ObservableObject {
    public static let previewLaunchArgument = "-SELFWARE_CONTROL_PREVIEW"

    @Published public var executionMode: ExecutionMode = .askFirst
    @Published public var selectedRole: SwarmWorkerRole = .all

    // Explicit Preview Sandbox mode flag (`false` by default in production)
    @Published public private(set) var isPreviewMode: Bool

    // Live Production State (strictly empty / unmeasured until real measured telemetry arrives)
    @Published public var isRunPaused: Bool = false
    @Published public var activeOperationId: UInt64? = nil
    @Published public var isOperationActive: Bool = false
    @Published public var contextUsedTokens: Int? = nil
    @Published public var contextWindowTokens: Int? = nil
    @Published public var budgetUsedPercent: Double? = nil
    @Published public var pairedEndpoint: String? = nil
    @Published public private(set) var pairedDesktopPublicKeyHex: String? = nil
    @Published public private(set) var pairedDesktopFingerprintHex: String? = nil
    @Published public var pairedDeviceId: String = "ios-selfware-mobile"
    @Published public var meshStatusNote: String? = nil
    @Published public var pendingApprovals: [MobilePendingApproval] = []
    @Published public var activeApprovalSheet: MobilePendingApproval? = nil
    @Published public var lastDecisionReceipt: String? = nil
    @Published public var lastDecisionError: String? = nil
    @Published public private(set) var isSubmittingDecision: Bool = false
    @Published public private(set) var isPairingInFlight: Bool = false
    @Published public var pdvrCards: [PdvrTraceCardModel] = []
    @Published public var checkpoints: [FrostCheckpointEntry] = []

    // Isolated Preview Sandbox State (never mixed with live production properties or FFI)
    @Published public private(set) var previewIsRunPaused: Bool = false
    @Published public private(set) var previewPendingApprovals: [MobilePendingApproval] = [ControlPlaneStore.previewApprovalCard]
    @Published public private(set) var previewPdvrCards: [PdvrTraceCardModel] = ControlPlaneStore.previewPdvrCards
    @Published public private(set) var previewCheckpoints: [FrostCheckpointEntry] = ControlPlaneStore.previewCheckpoints
    @Published public private(set) var previewContextUsedTokens: Int = 14_200
    @Published public private(set) var previewContextWindowTokens: Int = 32_768
    @Published public private(set) var previewBudgetUsedPercent: Double = 0.34
    @Published public private(set) var previewDecisionReceipt: String? = nil
    @Published public private(set) var previewStatusNote: String? =
        "Preview sandbox active — demo fixtures only (0 FFI calls, 0 network bytes)."

    public private(set) var networkController: AirGapNetworkController
    private var client: (any SelfwareSubstrateManaging)?
    private var biometricSigner: any BiometricAssertionSigning
    private let backgroundExecutor: SubstrateBackgroundExecutor
    public var onRollbackCheckpoint: ((FrostCheckpointEntry) async -> Result<String, Error>)?
    public var onCancelActiveOperation: (() -> Void)?
    public var onLedgerUpdated: ((PrivacyLedger) -> Void)?

    public init(
        arguments: [String] = ProcessInfo.processInfo.arguments,
        networkController: AirGapNetworkController? = nil,
        client: (any SelfwareSubstrateManaging)? = nil,
        biometricSigner: (any BiometricAssertionSigning)? = nil,
        backgroundExecutor: SubstrateBackgroundExecutor = SubstrateBackgroundExecutor()
    ) {
        self.isPreviewMode = arguments.contains(Self.previewLaunchArgument)
        self.networkController = networkController ?? AirGapNetworkController(initiallyHardLocked: true)
        self.client = client
        self.biometricSigner = biometricSigner ?? SecureEnclaveBiometricKeyManager()
        self.backgroundExecutor = backgroundExecutor
    }

    public func configureDependencies(
        client: (any SelfwareSubstrateManaging)?,
        networkController: AirGapNetworkController? = nil,
        biometricSigner: (any BiometricAssertionSigning)? = nil,
        onRollbackCheckpoint: ((FrostCheckpointEntry) async -> Result<String, Error>)? = nil,
        onCancelActiveOperation: (() -> Void)? = nil,
        onLedgerUpdated: ((PrivacyLedger) -> Void)? = nil
    ) {
        self.client = client
        if let networkController {
            self.networkController = networkController
        }
        if let biometricSigner {
            self.biometricSigner = biometricSigner
        }
        if let onRollbackCheckpoint {
            self.onRollbackCheckpoint = onRollbackCheckpoint
        }
        if let onCancelActiveOperation {
            self.onCancelActiveOperation = onCancelActiveOperation
        }
        if let onLedgerUpdated {
            self.onLedgerUpdated = onLedgerUpdated
        }
    }

    /// Explicitly switches between Live Production Mode (`false`) and isolated Preview Sandbox Mode (`true`).
    public func setPreviewMode(_ enabled: Bool) {
        guard isPreviewMode != enabled else { return }
        activeApprovalSheet = nil
        isPreviewMode = enabled
        if enabled && previewPendingApprovals.isEmpty {
            previewPendingApprovals = [Self.previewApprovalCard]
            previewDecisionReceipt = nil
        }
    }

    // MARK: - Honest Production vs Preview Display Projections

    public var isPairedOverLan: Bool {
        guard !isPreviewMode,
              let endpoint = pairedEndpoint?.trimmingCharacters(in: .whitespacesAndNewlines)
        else {
            return false
        }
        return !endpoint.isEmpty
    }

    public var canAbortActiveOperation: Bool {
        if isPreviewMode { return true }
        return isOperationActive || activeOperationId != nil
    }

    public var displayedApprovals: [MobilePendingApproval] {
        isPreviewMode ? previewPendingApprovals : pendingApprovals
    }

    public var filteredCards: [PdvrTraceCardModel] {
        let source = isPreviewMode ? previewPdvrCards : pdvrCards
        if selectedRole == .all { return source }
        return source.filter { $0.role == selectedRole }
    }

    public var displayedCheckpoints: [FrostCheckpointEntry] {
        isPreviewMode ? previewCheckpoints : checkpoints
    }

    public var contextFraction: Double? {
        if isPreviewMode {
            guard previewContextWindowTokens > 0 else { return nil }
            return min(max(Double(previewContextUsedTokens) / Double(previewContextWindowTokens), 0), 1)
        }
        guard let used = contextUsedTokens,
              let window = contextWindowTokens,
              window > 0
        else {
            return nil
        }
        return min(max(Double(used) / Double(window), 0), 1)
    }

    public var displayedBudgetFraction: Double? {
        if isPreviewMode {
            return min(max(previewBudgetUsedPercent, 0), 1)
        }
        guard let pct = budgetUsedPercent, pct.isFinite else { return nil }
        return min(max(pct, 0), 1)
    }

    public var displayedContextSummary: String {
        if isPreviewMode {
            return "\(previewContextUsedTokens / 1000)k / \(previewContextWindowTokens / 1000)k tok (PREVIEW)"
        }
        guard let used = contextUsedTokens,
              let window = contextWindowTokens,
              window > 0
        else {
            return "UNMEASURED"
        }
        return "\(used) / \(window) tok"
    }

    public var displayedBudgetSummary: String {
        if isPreviewMode {
            return String(format: "%.0f%% used (PREVIEW)", previewBudgetUsedPercent * 100)
        }
        guard let pct = displayedBudgetFraction else {
            return "UNMEASURED"
        }
        return String(format: "%.0f%% used", pct * 100)
    }

    public var isPartialBudgetAlert: Bool {
        (contextFraction ?? 0) >= 0.80 || (displayedBudgetFraction ?? 0) >= 0.80
    }

    public var displayedStatusNote: String? {
        isPreviewMode ? previewStatusNote : meshStatusNote
    }

    public var displayedDecisionReceipt: String? {
        isPreviewMode ? previewDecisionReceipt : lastDecisionReceipt
    }

    public var displayedDecisionError: String? {
        isPreviewMode ? nil : lastDecisionError
    }

    /// Synchronizes real encrypted micro-app snapshots into the Frost Recovery list without fabricating telemetry.
    public func syncCheckpointsFromVaultApps(_ apps: [MicroAppBundle]) {
        var entries: [FrostCheckpointEntry] = []
        for app in apps where app.canRollback {
            let targetVer = app.previousVersions.last ?? max(1, app.version - 1)
            entries.append(
                FrostCheckpointEntry(
                    id: "\(app.appId)-v\(targetVer)",
                    label: "\(app.name) · Rollback to v\(targetVer)",
                    timestamp: app.updatedAt ?? "local-vault",
                    state: .verified,
                    appId: app.appId
                )
            )
        }
        self.checkpoints = entries
    }

    // MARK: - Production Operation Cancellation & Real Vault Checkpoint Recovery (P1 #8)

    public func beginActiveOperation(id: UInt64) {
        activeOperationId = id
        isOperationActive = true
        isRunPaused = false
    }

    public func endActiveOperation(id: UInt64? = nil) {
        if let id, let active = activeOperationId, active != id {
            return
        }
        activeOperationId = nil
        isOperationActive = false
    }

    public func togglePauseKillSwitch() {
        if isPreviewMode {
            previewIsRunPaused.toggle()
            if previewIsRunPaused {
                SelfwareHaptics.milestoneGuardrail()
                previewStatusNote = "Preview sandbox paused (demo only; no native FFI called)."
            } else {
                SelfwareHaptics.milestoneVerified()
                previewStatusNote = "Preview sandbox resumed in \(executionMode.rawValue) mode."
            }
            return
        }

        guard canAbortActiveOperation else {
            meshStatusNote = "No active operation to abort."
            return
        }

        let opId = activeOperationId ?? 0
        let rc = client?.cancelOperation(opId) ?? -1
        onCancelActiveOperation?()
        activeOperationId = nil
        isOperationActive = false
        isRunPaused = true
        SelfwareHaptics.milestoneGuardrail()
        if rc >= 0 {
            meshStatusNote = "Abort signal sent to native operation #\(opId)."
        } else {
            meshStatusNote = "Cancellation requested, but native handle was unavailable."
        }
    }

    public func resumeCheckpoint(_ checkpoint: FrostCheckpointEntry) {
        Task { @MainActor in
            _ = await self.resumeCheckpointAsync(checkpoint)
        }
    }

    @discardableResult
    public func resumeCheckpointAsync(_ checkpoint: FrostCheckpointEntry) async -> Result<String, Error> {
        if isPreviewMode {
            previewIsRunPaused = false
            SelfwareHaptics.milestoneVerified()
            let msg = "Preview sandbox resumed demo checkpoint \(checkpoint.id) (no vault FFI invoked)."
            previewStatusNote = msg
            return .success(msg)
        }

        if let onRollbackCheckpoint {
            let outcome = await onRollbackCheckpoint(checkpoint)
            switch outcome {
            case .success(let summary):
                isRunPaused = false
                lastDecisionError = nil
                meshStatusNote = summary
                SelfwareHaptics.milestoneVerified()
            case .failure(let error):
                lastDecisionError = error.localizedDescription
                meshStatusNote = "Checkpoint recovery failed: \(error.localizedDescription)"
                SelfwareHaptics.milestoneGuardrail()
            }
            return outcome
        }

        guard let client, let targetAppId = checkpoint.appId, !targetAppId.isEmpty else {
            let err = MeshProtocolError.invalidEndpoint(
                "No recoverable local vault snapshot bound to checkpoint '\(checkpoint.id)'."
            )
            lastDecisionError = err.localizedDescription
            meshStatusNote = err.localizedDescription
            SelfwareHaptics.milestoneGuardrail()
            return .failure(err)
        }

        let exec = backgroundExecutor
        do {
            let reverted = try await exec.run {
                try client.rollbackMicroApp(appId: targetAppId)
            }
            isRunPaused = false
            lastDecisionError = nil
            let summary = "Recovered \(reverted.name) to encrypted vault snapshot v\(reverted.version)."
            meshStatusNote = summary
            SelfwareHaptics.milestoneVerified()
            return .success(summary)
        } catch {
            lastDecisionError = error.localizedDescription
            meshStatusNote = "Checkpoint recovery failed: \(error.localizedDescription)"
            SelfwareHaptics.milestoneGuardrail()
            return .failure(error)
        }
    }

    // MARK: - Real Desktop DeviceMeshHub Pairing (`POST /api/mesh/pair`) (P0 #3 & P0 #4)

    /// Executes a real hardware-attested pairing handshake over `AirGapNetworkController`:
    /// 1. Refuses Preview Mode and Air-Gap Hard Lock
    /// 2. Enrolls a hardware-backed Secure Enclave P-256 key + proof (refusing software/legacy keys)
    /// 3. Builds signed handshake payload via `client.pairLanNode(...)`
    /// 4. `POST`s `request_body` to `{endpoint}/api/mesh/pair` (`0` redirects, `<= 1 MiB` cap, resolved-IP pinned)
    /// 5. Verifies HTTP `200..299` + `MeshPairAckEnvelope` Ed25519 `desktop_signature_hex`
    /// 6. **ONLY marks `pairedEndpoint` after verified HTTP 200 + valid `desktop_signature_hex`!**
    public func pairDesktopNode(
        pairingUri: String,
        deviceName: String = "Selfware iOS"
    ) async -> Result<MeshPairAckEnvelope, Error> {
        guard !isPreviewMode else {
            let err = MeshProtocolError.invalidEndpoint(
                "Preview Sandbox Mode is active. Disable Preview Mode before pairing a real desktop node."
            )
            previewStatusNote = err.localizedDescription
            return .failure(err)
        }

        guard !networkController.isHardLocked else {
            let err = MeshProtocolError.airGapHardLocked
            lastDecisionError = err.localizedDescription
            meshStatusNote = err.localizedDescription
            SelfwareHaptics.milestoneGuardrail()
            return .failure(err)
        }

        guard let client else {
            let err = SelfwareCoreError.handleDestroyed
            lastDecisionError = err.localizedDescription
            meshStatusNote = err.localizedDescription
            SelfwareHaptics.milestoneGuardrail()
            return .failure(err)
        }

        isPairingInFlight = true
        lastDecisionError = nil
        defer { isPairingInFlight = false }

        let nowMs = UInt64(Date().timeIntervalSince1970 * 1000)
        let deviceId = pairedDeviceId
        let signer = biometricSigner
        let net = networkController
        let exec = backgroundExecutor

        do {
            let enrollment = try await signer.enrollHardwareBiometricKey(
                deviceId: deviceId,
                timestampMs: nowMs
            )
            guard enrollment.provenance.isAllowedForRemoteApprovalRelease else {
                throw MeshProtocolError.untrustedBiometricKeyProvenance(enrollment.provenance)
            }

            let handshake = try await exec.run {
                try client.pairLanNode(
                    pairingUri: pairingUri,
                    deviceId: deviceId,
                    deviceName: deviceName,
                    platform: "ios",
                    timestampMs: nowMs,
                    hardwareEnrollment: enrollment
                )
            }

            let trimmedEndpoint = handshake.endpoint.trimmingCharacters(in: CharacterSet(charactersIn: "/ "))
            let rawPairUrl = handshake.pairUrl.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                ? "\(trimmedEndpoint)/api/mesh/pair"
                : handshake.pairUrl.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmedEndpoint.isEmpty, let pairUrl = URL(string: rawPairUrl) else {
                throw MeshProtocolError.invalidEndpoint(rawPairUrl)
            }

            var wireBody = handshake.requestBody
            if wireBody["biometric_p256_pubkey_hex"] == nil {
                wireBody["biometric_key_algorithm"] = .string(enrollment.algorithm)
                wireBody["biometric_p256_pubkey_hex"] = .string(enrollment.p256PublicKeyX963Hex)
                wireBody["biometric_p256_spki_hex"] = .string(enrollment.p256PublicKeyDerHex)
                wireBody["hardware_attestation_format"] = .string(enrollment.attestationFormat)
                wireBody["hardware_attestation_proof_hex"] = .string(enrollment.attestationProofDerHex)
                wireBody["hardware_attestation_challenge"] = .string(enrollment.attestationChallengeTranscript)
                wireBody["biometric_modality"] = .string(enrollment.biometricModality)
                wireBody["key_provenance"] = .string(enrollment.provenance.rawValue)
                wireBody["hardware_backed"] = .bool(true)
            }
            let bodyData = try JSONEncoder().encode(wireBody)

            let response = try await net.performMeshRequest(
                url: pairUrl,
                method: "POST",
                body: bodyData,
                purpose: "lan_pairing"
            )

            guard (200..<300).contains(response.statusCode) else {
                let detail = Self.extractWireErrorDetail(from: response.body)
                throw MeshProtocolError.httpStatusRejected(response.statusCode, detail: detail)
            }

            let ack = try JSONDecoder().decode(MeshPairAckEnvelope.self, from: response.body)
            try ack.verifyDesktopAck(expectedHandshake: handshake)

            let verifiedOutcome = NetworkSocketOutcome(
                purpose: "lan_pairing_verified",
                url: pairUrl.absoluteString,
                resolvedIp: response.resolvedIp,
                method: "POST",
                statusCode: response.statusCode,
                txBytes: 0,
                rxBytes: 0,
                blocked: false,
                hardLocked: false,
                deviceId: handshake.deviceId,
                devicePublicKeyHex: handshake.devicePublicKeyHex,
                timestampMs: handshake.timestampMs,
                desktopPublicKeyHex: ack.desktopPublicKeyHex,
                desktopFingerprintHex: ack.desktopFingerprintHex,
                desktopSignatureHex: ack.desktopSignatureHex
            )
            if let updatedLedger = try await exec.run({ try client.recordNetworkOutcome(verifiedOutcome) }) {
                onLedgerUpdated?(updatedLedger)
            } else if let refreshedLedger = try? await exec.run({ try client.privacyLedger() }) {
                onLedgerUpdated?(refreshedLedger)
            }

            self.pairedEndpoint = trimmedEndpoint
            self.pairedDesktopPublicKeyHex = ack.desktopPublicKeyHex
            self.pairedDesktopFingerprintHex = ack.desktopFingerprintHex
            self.lastDecisionError = nil
            self.meshStatusNote =
                "Verified LAN pair with \(trimmedEndpoint) (desktop fp \(ack.desktopFingerprintHex.prefix(12))…)"
            SelfwareHaptics.milestoneVerified()
            return .success(ack)
        } catch {
            // Constructing a local payload NEVER marks pairing complete on failure!
            self.lastDecisionError = error.localizedDescription
            self.meshStatusNote = "Pairing failed: \(error.localizedDescription)"
            SelfwareHaptics.milestoneGuardrail()
            return .failure(error)
        }
    }

    // MARK: - Real Signed Polling (`GET /api/mesh/approvals`) (P0 #3 & P0 #4)

    public func refreshFromDesktopMesh(airGapHardLock: Bool) {
        if isPreviewMode {
            previewStatusNote = "Preview sandbox active — demo fixtures shown (0 LAN bytes)."
            return
        }
        if airGapHardLock || networkController.isHardLocked {
            meshStatusNote = "Air-Gap Hard Lock active — LAN polling disabled."
            return
        }
        guard let endpoint = pairedEndpoint?.trimmingCharacters(in: .whitespacesAndNewlines),
              !endpoint.isEmpty
        else {
            meshStatusNote = "No verified desktop LAN node paired. Pair in Models -> Desktop LAN."
            return
        }
        Task { @MainActor in
            _ = await self.pollDesktopApprovals(airGapHardLock: airGapHardLock)
        }
    }

    @discardableResult
    public func pollDesktopApprovals(
        airGapHardLock: Bool = false
    ) async -> Result<[MobilePendingApproval], Error> {
        if isPreviewMode {
            previewStatusNote = "Preview sandbox active — demo fixtures shown (0 LAN bytes)."
            return .success(previewPendingApprovals)
        }
        guard !airGapHardLock, !networkController.isHardLocked else {
            let err = MeshProtocolError.airGapHardLocked
            meshStatusNote = "Air-Gap Hard Lock active — LAN polling disabled."
            return .failure(err)
        }
        guard let rawEndpoint = pairedEndpoint?.trimmingCharacters(in: .whitespacesAndNewlines),
              !rawEndpoint.isEmpty
        else {
            let err = MeshProtocolError.endpointUnpaired
            meshStatusNote = "No verified desktop LAN node paired. Pair in Models -> Desktop LAN."
            return .failure(err)
        }
        let cleanBase = rawEndpoint.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        guard let url = URL(string: "\(cleanBase)/api/mesh/approvals") else {
            let err = MeshProtocolError.invalidEndpoint(rawEndpoint)
            lastDecisionError = err.localizedDescription
            meshStatusNote = err.localizedDescription
            return .failure(err)
        }
        guard let client else {
            let err = SelfwareCoreError.handleDestroyed
            lastDecisionError = err.localizedDescription
            meshStatusNote = err.localizedDescription
            return .failure(err)
        }

        let nowMs = UInt64(Date().timeIntervalSince1970 * 1000)
        let deviceId = pairedDeviceId
        let net = networkController
        let exec = backgroundExecutor

        do {
            let signedHeaders = try await exec.run {
                try client.signMeshPollHeaders(
                    endpoint: cleanBase,
                    deviceId: deviceId,
                    timestampMs: nowMs
                )
            }
            let response = try await net.performMeshRequest(
                url: url,
                method: "GET",
                headers: signedHeaders.httpHeaders,
                body: nil,
                purpose: "mesh_poll"
            )
            guard (200..<300).contains(response.statusCode) else {
                let detail = Self.extractWireErrorDetail(from: response.body)
                throw MeshProtocolError.httpStatusRejected(response.statusCode, detail: detail)
            }

            let envelope = try JSONDecoder().decode(MeshApprovalsPollEnvelope.self, from: response.body)
            self.pendingApprovals = envelope.approvals
            self.lastDecisionError = nil
            self.meshStatusNote = "Synced \(envelope.count) live approval(s) from \(url.host ?? "LAN")."
            if let refreshedLedger = try? await exec.run({ try client.privacyLedger() }) {
                onLedgerUpdated?(refreshedLedger)
            }
            if !envelope.approvals.isEmpty {
                SelfwareHaptics.milestoneApproval()
            }
            return .success(envelope.approvals)
        } catch {
            self.lastDecisionError = error.localizedDescription
            self.meshStatusNote = "Approval sync failed: \(error.localizedDescription)"
            SelfwareHaptics.milestoneGuardrail()
            return .failure(error)
        }
    }

    // MARK: - Transactional Hardware-Backed Remote Decisions (`POST /api/mesh/approvals/:id/decide`) (P0 #2 & P0 #3)

    /// Transactionally signs and transmits a remote approval decision.
    ///
    /// **CRITICAL (`P0 #2`):** On ANY error (`nil`/failed signature, non-hardware provenance,
    /// missing `biometric_challenge_nonce`, network failure, non-2xx HTTP, or
    /// `hardware_attestation_verified == false` on `"once"`), the approval stays in
    /// `pendingApprovals`, is **never** marked `"Approved once"`, and an honest `StateGuardrail`
    /// error reason is surfaced in `lastDecisionError`.
    @discardableResult
    public func submitApprovalDecision(
        for approval: MobilePendingApproval,
        decision: String,
        modifyNote: String? = nil
    ) async -> Result<MeshDecideAckEnvelope, Error> {
        if isPreviewMode {
            recordPreviewSandboxDecision(for: approval, decision: decision, modifyNote: modifyNote)
            let previewAck = MeshDecideAckEnvelope(
                status: "decided",
                approvalId: approval.approvalId,
                decision: decision,
                permissionAnswer: decision,
                payloadSha256: approval.payloadSha256,
                toctouVerified: false,
                biometricKeySignatureValid: false,
                hardwareAttestationVerified: false,
                biometricVerified: false
            )
            return .success(previewAck)
        }

        isSubmittingDecision = true
        lastDecisionError = nil
        defer { isSubmittingDecision = false }

        let canonicalDecision: String
        switch decision.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "once", "approve_once":
            canonicalDecision = "once"
        case "deny", "reject":
            canonicalDecision = "deny"
        default:
            let err = MeshProtocolError.decideAckInvalid(
                "Desktop mesh only commits transactional 'once' (hardware biometric) or 'deny'; approval kept pending."
            )
            failDecisionKeepingPending(error: err)
            return .failure(err)
        }

        guard !networkController.isHardLocked else {
            let err = MeshProtocolError.airGapHardLocked
            failDecisionKeepingPending(error: err)
            return .failure(err)
        }

        guard let rawEndpoint = pairedEndpoint?.trimmingCharacters(in: .whitespacesAndNewlines),
              !rawEndpoint.isEmpty
        else {
            let err = MeshProtocolError.endpointUnpaired
            failDecisionKeepingPending(error: err)
            return .failure(err)
        }

        let trimmedNonce = approval.biometricChallengeNonce
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        guard MeshHexCodec.isValidMeshSlug(trimmedNonce, minLen: 8, maxLen: 128) else {
            let err = MeshProtocolError.missingBiometricChallengeNonce
            failDecisionKeepingPending(error: err)
            return .failure(err)
        }

        guard MeshHexCodec.isValidLowerOrUpperHex(approval.payloadSha256, byteCount: 32) else {
            let err = MeshProtocolError.invalidApprovalCard("payload_sha256 must be 64 hex chars.")
            failDecisionKeepingPending(error: err)
            return .failure(err)
        }

        guard let client else {
            let err = SelfwareCoreError.handleDestroyed
            failDecisionKeepingPending(error: err)
            return .failure(err)
        }

        let cleanBase = rawEndpoint.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        guard let decideUrl = URL(string: "\(cleanBase)/api/mesh/approvals/\(approval.approvalId)/decide") else {
            let err = MeshProtocolError.invalidEndpoint(rawEndpoint)
            failDecisionKeepingPending(error: err)
            return .failure(err)
        }

        let nowMs = UInt64(Date().timeIntervalSince1970 * 1000)
        let deviceId = pairedDeviceId
        let signer = biometricSigner
        let net = networkController
        let exec = backgroundExecutor

        do {
            let assertion = try await signer.signApprovalAssertion(
                deviceId: deviceId,
                approval: approval,
                decision: canonicalDecision,
                timestampMs: nowMs
            )
            guard assertion.provenance.isAllowedForRemoteApprovalRelease else {
                throw MeshProtocolError.untrustedBiometricKeyProvenance(assertion.provenance)
            }
            guard !assertion.signatureDerHex.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
                  !assertion.p256PublicKeyX963Hex.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            else {
                throw MeshProtocolError.missingBiometricSignature("Hardware biometric signature was empty.")
            }

            let signedBundle = try await exec.run {
                try client.decideRemoteApproval(
                    approvalId: approval.approvalId,
                    payloadSha256: approval.payloadSha256,
                    decision: canonicalDecision,
                    biometricModality: assertion.biometricModality,
                    deviceId: deviceId,
                    endpoint: cleanBase,
                    timestampMs: nowMs,
                    biometricChallengeNonce: trimmedNonce,
                    hardwareAssertion: assertion
                )
            }

            var wireBody = signedBundle.requestBody
            if wireBody["biometric_challenge_nonce"] == nil {
                wireBody["biometric_challenge_nonce"] = .string(trimmedNonce)
            }
            if wireBody["biometric_p256_sig_der_hex"] == nil {
                wireBody["biometric_key_algorithm"] = .string(assertion.algorithm)
                wireBody["biometric_p256_pubkey_hex"] = .string(assertion.p256PublicKeyX963Hex)
                wireBody["biometric_p256_spki_hex"] = .string(assertion.p256PublicKeyDerHex)
                wireBody["biometric_p256_sig_der_hex"] = .string(assertion.signatureDerHex)
                wireBody["biometric_p256_sig_raw_hex"] = .string(assertion.signatureRawHex)
                wireBody["key_provenance"] = .string(assertion.provenance.rawValue)
                wireBody["hardware_backed"] = .bool(true)
            }
            let bodyData = try JSONEncoder().encode(wireBody)

            let response = try await net.performMeshRequest(
                url: decideUrl,
                method: "POST",
                body: bodyData,
                purpose: "mesh_decide"
            )
            guard (200..<300).contains(response.statusCode) else {
                let detail = Self.extractWireErrorDetail(from: response.body)
                throw MeshProtocolError.httpStatusRejected(response.statusCode, detail: detail)
            }

            let ack = try JSONDecoder().decode(MeshDecideAckEnvelope.self, from: response.body)
            try ack.verifyForCommit(expectedApproval: approval, requestedDecision: canonicalDecision)

            // Transaction committed & verified on desktop hub: safe to remove from pendingApprovals!
            pendingApprovals.removeAll { $0.approvalId == approval.approvalId }
            if activeApprovalSheet?.approvalId == approval.approvalId {
                activeApprovalSheet = nil
            }
            lastDecisionError = nil

            if canonicalDecision == "once" {
                SelfwareHaptics.milestoneVerified()
                lastDecisionReceipt =
                    "Hardware-attested ONCE committed: \(approval.toolName) (\(approval.approvalId.prefix(8)))"
            } else {
                SelfwareHaptics.milestoneGuardrail()
                lastDecisionReceipt =
                    "Rejected on desktop hub: \(approval.toolName) (\(approval.approvalId.prefix(8)))"
            }

            if let refreshedLedger = try? await exec.run({ try client.privacyLedger() }) {
                onLedgerUpdated?(refreshedLedger)
            }
            return .success(ack)
        } catch {
            failDecisionKeepingPending(error: error)
            return .failure(error)
        }
    }

    /// Legacy synchronous callback entry point: fails closed in production if `signDecision` returns `nil`
    /// or when unpaired — never removing a live approval or claiming `"Approved once"` without a verified commit!
    public func recordDecision(
        for approval: MobilePendingApproval,
        decision: String,
        modifyNote: String?,
        signDecision: ((MobilePendingApproval, String) -> String?)?
    ) {
        if isPreviewMode {
            recordPreviewSandboxDecision(for: approval, decision: decision, modifyNote: modifyNote)
            return
        }

        if let signDecision {
            guard let receipt = signDecision(approval, decision),
                  !receipt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            else {
                failDecisionKeepingPending(
                    error: MeshProtocolError.missingBiometricSignature(
                        "Signing callback returned nil; live approval kept pending."
                    )
                )
                return
            }
        }

        Task { @MainActor in
            _ = await self.submitApprovalDecision(
                for: approval,
                decision: decision,
                modifyNote: modifyNote
            )
        }
    }

    private func recordPreviewSandboxDecision(
        for approval: MobilePendingApproval,
        decision: String,
        modifyNote: String?
    ) {
        previewPendingApprovals.removeAll { $0.approvalId == approval.approvalId }
        activeApprovalSheet = nil

        switch decision {
        case "once":
            SelfwareHaptics.milestoneVerified()
            previewDecisionReceipt = "[PREVIEW DEMO] Simulated Once: \(approval.toolName) (not sent to desktop)"
        case "modify":
            SelfwareHaptics.milestoneApproval()
            let note = modifyNote?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            previewDecisionReceipt = note.isEmpty
                ? "[PREVIEW DEMO] Simulated Modify for \(approval.toolName)"
                : "[PREVIEW DEMO] Simulated Modify \(approval.toolName): \(note)"
        default:
            SelfwareHaptics.milestoneGuardrail()
            previewDecisionReceipt = "[PREVIEW DEMO] Simulated Reject: \(approval.toolName)"
        }
    }

    private func failDecisionKeepingPending(error: Error) {
        lastDecisionReceipt = nil
        lastDecisionError = error.localizedDescription
        meshStatusNote = "Decision blocked: \(error.localizedDescription)"
        SelfwareHaptics.milestoneGuardrail()
    }

    private nonisolated static func extractWireErrorDetail(from data: Data) -> String {
        guard !data.isEmpty,
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        else {
            return ""
        }
        let code = (obj["error"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let detail = (obj["detail"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if !code.isEmpty && !detail.isEmpty {
            return "\(code) — \(detail)"
        }
        return !detail.isEmpty ? detail : code
    }

    public nonisolated static func isSovereignLanUrl(_ url: URL) -> Bool {
        guard let scheme = url.scheme?.lowercased(), scheme == "http" || scheme == "https",
              url.user == nil, url.password == nil,
              let host = url.host?.lowercased(), !host.isEmpty
        else {
            return false
        }
        if host == "localhost" || host == "127.0.0.1" || host == "::1" {
            return true
        }
        if AirGapNetworkController.isAllowedMeshIp(host) {
            return true
        }
        if (host.hasSuffix(".local") || host.hasSuffix(".lan") || host.hasSuffix(".ts.net"))
            && !host.hasPrefix(".") && !host.contains("..")
        {
            return true
        }
        return false
    }

    // MARK: - Preview Sandbox Demo Fixtures (Rendered ONLY When `isPreviewMode == true`)

    public static let previewApprovalCard = MobilePendingApproval(
        approvalId: "appr_preview_01",
        toolName: "file_edit",
        riskLabel: "[writes workspace]",
        summary: "Tighten WCAG contrast tokens & 44pt touch targets in SelfwareTheme.swift",
        diffOrPreview: """
        @@ -11,3 +11,3 @@
        -    public static let canvas = Color(red: 0.039, green: 0.047, blue: 0.055) // #0a0c0e
        -    public static let textMuted = Color(red: 0.431, green: 0.498, blue: 0.569) // 3.85:1
        +    public static let canvas = Color(red: 0.051, green: 0.067, blue: 0.090) // #0D1117
        +    public static let textMuted = Color(red: 0.545, green: 0.596, blue: 0.659) // 4.8:1 AA
        """,
        payloadSha256: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        biometricChallengeNonce: "preview_demo_nonce_01",
        isLocalPreview: true
    )

    public static let previewPdvrCards: [PdvrTraceCardModel] = [
        PdvrTraceCardModel(
            id: "pdvr-1",
            stepLabel: "Demo 1",
            title: "[PREVIEW] Audit mobile contrast & touch ergonomics",
            role: .architect,
            state: .partial,
            filePath: "mobile/ios/SelfwareSubstrate/Sources/SelfwareSubstrateUI/SelfwareTheme.swift",
            durationMs: 420,
            tokensUsed: 1840,
            plan: "Demo fixture: verify text/surface pairs hit WCAG AA >= 4.5:1 and enforce 44pt minimums.",
            action: "Demo fixture: elevated #0D1117/#161B22/#1C232D and #8B98A8.",
            verify: "Demo sandbox fixture (not a live run).",
            reflect: "Preview Mode isolates demo data from live telemetry."
        ),
        PdvrTraceCardModel(
            id: "pdvr-2",
            stepLabel: "Demo 2",
            title: "[PREVIEW] Stage single-column approval sheet",
            role: .coder,
            state: .approval,
            filePath: "mobile/ios/SelfwareSubstrate/Sources/SelfwareSubstrateUI/ControlPlaneView.swift",
            durationMs: 680,
            tokensUsed: 3120,
            plan: "Demo fixture: stage bottom sheet with stacked red/green diff and thumb-zone actions.",
            action: "Awaiting human preview interaction.",
            verify: "Pending human preview decision (sandbox).",
            reflect: "Horizontal scroll locked strictly to diff code block."
        ),
    ]

    public static let previewCheckpoints: [FrostCheckpointEntry] = [
        FrostCheckpointEntry(id: "ckpt-preview-b", label: "[PREVIEW] Pre-diff clean tree", timestamp: "demo", state: .partial),
        FrostCheckpointEntry(id: "ckpt-preview-a", label: "[PREVIEW] Theme & WCAG pass", timestamp: "demo", state: .partial),
    ]
}

// MARK: - Control Plane Screen

public struct ControlPlaneView: View {
    @ObservedObject public var store: ControlPlaneStore
    public let airGapHardLock: Bool
    public let onSignApprovalDecision: ((MobilePendingApproval, String) -> String?)?

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var expandedCardIds: Set<String> = ["pdvr-2"]
    @State private var showFrostTimeline: Bool = false

    public init(
        store: ControlPlaneStore,
        airGapHardLock: Bool,
        onSignApprovalDecision: ((MobilePendingApproval, String) -> String?)? = nil
    ) {
        self.store = store
        self.airGapHardLock = airGapHardLock
        self.onSignApprovalDecision = onSignApprovalDecision
    }

    public var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: SelfwareMetrics.sectionSpacing) {
                previewModeControlBanner
                executionHeaderCard
                contextBudgetGaugeCard
                pendingApprovalsSection
                swarmRoleTabsBar
                pdvrFeedSection
                frostRecoverySection
            }
            .selfwareCenteredColumn(maxWidth: SelfwareMetrics.wideContentMaxWidth)
            .padding(SelfwareMetrics.screenPadding)
            .padding(.bottom, 24)
        }
        .background(SelfwarePalette.canvas.ignoresSafeArea())
        .navigationTitle("Control Plane")
        .sheet(item: $store.activeApprovalSheet) { approval in
            ApprovalDiffBottomSheet(
                approval: approval,
                isPreviewMode: store.isPreviewMode,
                isSubmitting: store.isSubmittingDecision,
                errorMessage: store.displayedDecisionError,
                onDecide: { decision, note in
                    Task { @MainActor in
                        _ = await store.submitApprovalDecision(
                            for: approval,
                            decision: decision,
                            modifyNote: note
                        )
                    }
                }
            )
            .selfwareAdaptiveSheetPresentation()
        }
    }

    // MARK: - Explicit All-Screen Preview Mode Toggle & Unmistakable Sandbox Banner (P1 #8)

    private var previewModeControlBanner: some View {
        VStack(alignment: .leading, spacing: 10) {
            Toggle(
                isOn: Binding(
                    get: { store.isPreviewMode },
                    set: { enabled in
                        SelfwareHaptics.selection()
                        store.setPreviewMode(enabled)
                    }
                )
            ) {
                VStack(alignment: .leading, spacing: 3) {
                    Text("Preview Sandbox Mode")
                        .font(SelfwareTypography.cardTitle)
                        .foregroundStyle(SelfwarePalette.textPrimary)
                    Text("Inspect UI fixtures without calling FFI or altering live Privacy Ledger counters.")
                        .font(SelfwareTypography.bodySecondary)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                }
            }
            .frame(minHeight: SelfwareMetrics.minTouchTarget)
            .tint(SelfwarePalette.stateApproval)
            .accessibilityIdentifier("sw.control.previewModeToggle")

            if store.isPreviewMode {
                HStack(alignment: .top, spacing: 10) {
                    Image(systemName: "exclamationmark.triangle.fill")
                        .foregroundStyle(SelfwarePalette.stateApproval)
                    VStack(alignment: .leading, spacing: 4) {
                        Text("PREVIEW SANDBOX — DEMO DATA ONLY")
                            .font(SelfwareTypography.monoBadge)
                            .foregroundStyle(SelfwarePalette.stateApproval)
                        Text("All gauges, approval cards, and PDVR steps below are isolated demo fixtures. Decisions stay local and never release remote desktop gates.")
                            .font(SelfwareTypography.bodySecondary)
                            .foregroundStyle(SelfwarePalette.textPrimary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                .padding(12)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(SelfwarePalette.stateApproval.opacity(0.14))
                .overlay(
                    RoundedRectangle(cornerRadius: 10)
                        .strokeBorder(SelfwarePalette.stateApproval.opacity(0.75), lineWidth: 1.2)
                )
                .clipShape(RoundedRectangle(cornerRadius: 10))
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier("sw.control.previewBanner")
            }
        }
        .selfwareCard(
            background: store.isPreviewMode ? SelfwarePalette.panelAlt : SelfwarePalette.panel,
            borderColor: store.isPreviewMode ? SelfwarePalette.stateApproval : SelfwarePalette.hairline,
            lineWidth: store.isPreviewMode ? 1.4 : 1.0
        )
    }

    // MARK: - Execution Mode Switcher & Honest Production Kill Switch

    private var executionHeaderCard: some View {
        let isPausedDisplay = store.isPreviewMode ? store.previewIsRunPaused : store.isRunPaused
        return VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 8) {
                Menu {
                    ForEach(ExecutionMode.allCases) { mode in
                        Button {
                            SelfwareHaptics.selection()
                            store.executionMode = mode
                        } label: {
                            Label(
                                "\(mode.rawValue) — \(mode.riskSummary)",
                                systemImage: mode == store.executionMode ? "checkmark.circle.fill" : "circle"
                            )
                        }
                    }
                } label: {
                    HStack(spacing: 8) {
                        Circle()
                            .fill(store.executionMode.color)
                            .frame(width: 9, height: 9)
                        Text(store.executionMode.rawValue)
                            .font(SelfwareTypography.monoBadge)
                            .foregroundStyle(store.executionMode.color)
                        Image(systemName: "chevron.down")
                            .font(.caption.weight(.bold))
                            .foregroundStyle(store.executionMode.color)
                    }
                    .padding(.horizontal, 14)
                    .frame(minHeight: SelfwareMetrics.minTouchTarget)
                    .background(store.executionMode.color.opacity(0.14))
                    .overlay(
                        Capsule()
                            .strokeBorder(store.executionMode.color.opacity(0.55), lineWidth: 1.2)
                    )
                    .clipShape(Capsule())
                }
                .accessibilityIdentifier("sw.control.executionModePill")

                Spacer(minLength: 4)

                if store.isPreviewMode {
                    HonestStatusBadge("PREVIEW SANDBOX", level: .partial)
                } else {
                    HonestStatusBadge(
                        store.isPairedOverLan ? "LAN PAIRED" : (airGapHardLock ? "AIR-GAP LOCKED" : "UNPAIRED"),
                        level: store.isPairedOverLan ? .verified : .partial
                    )
                }
            }

            Text(store.executionMode.riskSummary)
                .font(SelfwareTypography.bodySecondary)
                .foregroundStyle(SelfwarePalette.textSecondary)

            HStack(spacing: 10) {
                Button {
                    store.togglePauseKillSwitch()
                } label: {
                    let buttonTitle: String = {
                        if store.isPreviewMode {
                            return isPausedDisplay ? "Resume Demo" : "Pause Demo"
                        }
                        return store.canAbortActiveOperation ? "Pause / Abort" : "No Active Operation"
                    }()
                    let buttonIcon: String = {
                        if store.isPreviewMode && isPausedDisplay {
                            return "play.fill"
                        }
                        return "stop.circle.fill"
                    }()
                    Label(buttonTitle, systemImage: buttonIcon)
                        .font(SelfwareTypography.body.weight(.semibold))
                        .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
                }
                .buttonStyle(.borderedProminent)
                .tint(
                    store.isPreviewMode
                        ? (isPausedDisplay ? SelfwarePalette.stateVerified : SelfwarePalette.stateApproval)
                        : (store.canAbortActiveOperation ? SelfwarePalette.stateGuardrail : SelfwarePalette.panelAlt)
                )
                .disabled(!store.isPreviewMode && !store.canAbortActiveOperation)
                .accessibilityIdentifier("sw.control.killSwitchButton")

                Button {
                    SelfwareHaptics.tap()
                    store.refreshFromDesktopMesh(airGapHardLock: airGapHardLock)
                } label: {
                    Image(systemName: "arrow.clockwise")
                        .font(.body.weight(.semibold))
                        .higTouchTarget()
                }
                .buttonStyle(.bordered)
                .tint(SelfwarePalette.textPrimary)
                .accessibilityLabel("Sync desktop approvals")
                .accessibilityIdentifier("sw.control.syncButton")
            }

            if let err = store.displayedDecisionError {
                Text(err)
                    .font(SelfwareTypography.monoCode.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.stateGuardrail)
                    .accessibilityIdentifier("sw.control.guardrailError")
            }
            if let note = store.displayedStatusNote {
                Text(note)
                    .font(SelfwareTypography.monoCode)
                    .foregroundStyle(SelfwarePalette.textMuted)
            }
            if let receipt = store.displayedDecisionReceipt {
                Text(receipt)
                    .font(SelfwareTypography.monoCode)
                    .foregroundStyle(store.isPreviewMode ? SelfwarePalette.stateApproval : SelfwarePalette.stateVerified)
                    .accessibilityIdentifier("sw.control.decisionReceipt")
            }
        }
        .selfwareCard()
    }

    // MARK: - Honest Measured Context & Budget Gauge (`UNMEASURED` When Nil)

    private var contextBudgetGaugeCard: some View {
        let ctxFrac = store.contextFraction
        let bgtFrac = store.displayedBudgetFraction
        let badgeLabel: String = {
            if store.isPreviewMode { return "PREVIEW FIXTURE" }
            if ctxFrac == nil && bgtFrac == nil { return "UNMEASURED" }
            return store.isPartialBudgetAlert ? "PARTIAL · NEAR CAP" : "MEASURED"
        }()
        let badgeLevel: HonestStatusBadge.Level = {
            if store.isPreviewMode || (ctxFrac == nil && bgtFrac == nil) || store.isPartialBudgetAlert {
                return .partial
            }
            return .info
        }()

        return VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("CONTEXT & BUDGET")
                    .font(SelfwareTypography.sectionLabel)
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer()
                HonestStatusBadge(badgeLabel, level: badgeLevel)
                    .accessibilityIdentifier("sw.control.budgetStatusBadge")
            }

            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    Text("Context Window")
                        .font(SelfwareTypography.bodySecondary)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                    Spacer()
                    Text(store.displayedContextSummary)
                        .font(SelfwareTypography.monoCode.weight(.semibold))
                        .monospacedDigit()
                        .foregroundStyle(ctxFrac == nil ? SelfwarePalette.stateApproval : SelfwarePalette.textPrimary)
                        .accessibilityIdentifier("sw.control.contextReadout")
                }
                if let ctxFrac {
                    ProgressView(value: ctxFrac)
                        .tint(store.isPartialBudgetAlert ? SelfwarePalette.stateApproval : SelfwarePalette.stateRunning)
                }
            }

            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    Text("Compute Budget")
                        .font(SelfwareTypography.bodySecondary)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                    Spacer()
                    Text(store.displayedBudgetSummary)
                        .font(SelfwareTypography.monoCode.weight(.semibold))
                        .monospacedDigit()
                        .foregroundStyle(bgtFrac == nil ? SelfwarePalette.stateApproval : SelfwarePalette.textPrimary)
                        .accessibilityIdentifier("sw.control.budgetReadout")
                }
                if let bgtFrac {
                    ProgressView(value: bgtFrac)
                        .tint(SelfwarePalette.phiAmber)
                }
            }
        }
        .selfwareCard()
    }

    // MARK: - Pending Approval Gates

    private var pendingApprovalsSection: some View {
        let approvals = store.displayedApprovals
        return VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("PERMISSION GATES")
                    .font(SelfwareTypography.sectionLabel)
                    .foregroundStyle(approvals.isEmpty ? SelfwarePalette.textMuted : SelfwarePalette.stateApproval)
                Spacer()
                HonestStatusBadge(
                    approvals.isEmpty ? "0 PENDING" : "\(approvals.count) PENDING",
                    level: approvals.isEmpty ? .info : .partial
                )
            }

            if approvals.isEmpty {
                Text(
                    store.isPairedOverLan
                        ? "No pending desktop permission gates. Tap sync to poll signed /api/mesh/approvals."
                        : "No pending live permission gates."
                )
                .font(SelfwareTypography.bodySecondary)
                .foregroundStyle(SelfwarePalette.textSecondary)
                .selfwareCard(background: SelfwarePalette.panel, padding: 14)
            } else {
                ForEach(approvals) { approval in
                    Button {
                        SelfwareHaptics.milestoneApproval()
                        store.activeApprovalSheet = approval
                    } label: {
                        VStack(alignment: .leading, spacing: 8) {
                            HStack {
                                Text(approval.toolName)
                                    .font(SelfwareTypography.monoBadge)
                                    .foregroundStyle(SelfwarePalette.stateApproval)
                                Text(approval.riskLabel)
                                    .font(SelfwareTypography.monoCode)
                                    .foregroundStyle(SelfwarePalette.textMuted)
                                Spacer()
                                if store.isPreviewMode || approval.isLocalPreview {
                                    HonestStatusBadge("PREVIEW", level: .partial)
                                }
                            }
                            Text(approval.summary)
                                .font(SelfwareTypography.body.weight(.medium))
                                .foregroundStyle(SelfwarePalette.textPrimary)
                                .multilineTextAlignment(.leading)
                            HStack {
                                Text("Review diff & decide")
                                    .font(SelfwareTypography.monoBadge)
                                    .foregroundStyle(SelfwarePalette.phiAmber)
                                Spacer()
                                Image(systemName: "chevron.up.circle.fill")
                                    .foregroundStyle(SelfwarePalette.phiAmber)
                            }
                        }
                        .selfwareCard(
                            background: SelfwarePalette.panelAlt,
                            borderColor: SelfwarePalette.stateApproval.opacity(0.6)
                        )
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("sw.control.approvalCard.\(approval.approvalId)")
                }
            }
        }
    }

    // MARK: - Swarm Role Segmented Tabs

    private var swarmRoleTabsBar: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("SWARM WORKERS")
                .font(SelfwareTypography.sectionLabel)
                .foregroundStyle(SelfwarePalette.textMuted)

            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 8) {
                    ForEach(SwarmWorkerRole.allCases) { role in
                        let isSelected = store.selectedRole == role
                        Button {
                            SelfwareHaptics.selection()
                            withAnimation(
                                reduceMotion
                                    ? .easeInOut(duration: SelfwareMetrics.fastTransitionSeconds)
                                    : .easeOut(duration: SelfwareMetrics.standardTransitionSeconds)
                            ) {
                                store.selectedRole = role
                            }
                        } label: {
                            Text(role.rawValue)
                                .font(SelfwareTypography.monoBadge)
                                .padding(.horizontal, 14)
                                .frame(minHeight: SelfwareMetrics.minTouchTarget)
                                .foregroundStyle(isSelected ? SelfwarePalette.canvas : SelfwarePalette.textPrimary)
                                .background(isSelected ? SelfwarePalette.phiAmber : SelfwarePalette.panelAlt)
                                .overlay(
                                    Capsule()
                                        .strokeBorder(isSelected ? Color.clear : SelfwarePalette.hairline, lineWidth: 1)
                                )
                                .clipShape(Capsule())
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("sw.control.roleTab.\(role.rawValue.lowercased())")
                    }
                }
            }
        }
    }

    // MARK: - Collapsible PDVR Trace Feed

    private var pdvrFeedSection: some View {
        let cards = store.filteredCards
        return VStack(alignment: .leading, spacing: 10) {
            Text("PDVR TRACE")
                .font(SelfwareTypography.sectionLabel)
                .foregroundStyle(SelfwarePalette.textMuted)

            if cards.isEmpty {
                Text("No live PDVR trace steps recorded for this session.")
                    .font(SelfwareTypography.bodySecondary)
                    .foregroundStyle(SelfwarePalette.textSecondary)
                    .selfwareCard(background: SelfwarePalette.panel, padding: 14)
            } else {
                ForEach(cards) { card in
                    let isExpanded = expandedCardIds.contains(card.id)
                    VStack(alignment: .leading, spacing: 10) {
                        Button {
                            SelfwareHaptics.tap()
                            withAnimation(.easeOut(duration: SelfwareMetrics.fastTransitionSeconds)) {
                                if isExpanded {
                                    expandedCardIds.remove(card.id)
                                } else {
                                    expandedCardIds.insert(card.id)
                                }
                            }
                        } label: {
                            HStack(alignment: .top, spacing: 10) {
                                Circle()
                                    .fill(card.state.color)
                                    .frame(width: 10, height: 10)
                                    .padding(.top, 6)
                                VStack(alignment: .leading, spacing: 4) {
                                    HStack(spacing: 6) {
                                        Text("\(card.stepLabel) · \(card.role.rawValue)")
                                            .font(SelfwareTypography.monoCode)
                                            .foregroundStyle(SelfwarePalette.textMuted)
                                        Spacer()
                                        HonestStatusBadge(card.state.rawValue, level: card.state.badgeLevel)
                                    }
                                    Text(card.title)
                                        .font(SelfwareTypography.body.weight(.semibold))
                                        .foregroundStyle(SelfwarePalette.textPrimary)
                                        .multilineTextAlignment(.leading)
                                    Text("\(card.durationMs)ms · \(card.tokensUsed) tok")
                                        .font(SelfwareTypography.monoCode)
                                        .monospacedDigit()
                                        .foregroundStyle(SelfwarePalette.textSecondary)
                                }
                                Image(systemName: isExpanded ? "chevron.up" : "chevron.down")
                                    .font(.footnote.weight(.semibold))
                                    .foregroundStyle(SelfwarePalette.textMuted)
                                    .padding(.top, 4)
                            }
                            .frame(minHeight: SelfwareMetrics.minTouchTarget, alignment: .leading)
                        }
                        .buttonStyle(.plain)

                        if isExpanded {
                            Divider().background(SelfwarePalette.hairline)
                            Text(card.filePath)
                                .font(SelfwareTypography.monoCode)
                                .foregroundStyle(SelfwarePalette.stateRunning)
                                .lineLimit(2)
                            pdvrRow("PLAN", card.plan)
                            pdvrRow("DO", card.action)
                            pdvrRow("VERIFY", card.verify)
                            pdvrRow("REFLECT", card.reflect)
                        }
                    }
                    .selfwareCard()
                    .accessibilityIdentifier("sw.control.pdvr.\(card.id)")
                }
            }
        }
    }

    private func pdvrRow(_ phase: String, _ text: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(phase)
                .font(SelfwareTypography.sectionLabel)
                .foregroundStyle(SelfwarePalette.textMuted)
            Text(text)
                .font(SelfwareTypography.bodySecondary)
                .foregroundStyle(SelfwarePalette.textSecondary)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    // MARK: - Frost Recovery Checkpoints (Real Vault Rollback in Production)

    private var frostRecoverySection: some View {
        let checkpoints = store.displayedCheckpoints
        return VStack(alignment: .leading, spacing: 10) {
            Button {
                SelfwareHaptics.tap()
                withAnimation(.easeOut(duration: SelfwareMetrics.fastTransitionSeconds)) {
                    showFrostTimeline.toggle()
                }
            } label: {
                HStack {
                    Text("FROST RECOVERY (VAULT SNAPSHOTS)")
                        .font(SelfwareTypography.sectionLabel)
                        .foregroundStyle(SelfwarePalette.textMuted)
                    Spacer()
                    Text("\(checkpoints.count)")
                        .font(SelfwareTypography.monoCode)
                        .foregroundStyle(SelfwarePalette.textMuted)
                    Image(systemName: showFrostTimeline ? "chevron.up" : "chevron.down")
                        .foregroundStyle(SelfwarePalette.textMuted)
                }
                .frame(minHeight: SelfwareMetrics.minTouchTarget)
            }
            .buttonStyle(.plain)

            if showFrostTimeline {
                if checkpoints.isEmpty {
                    Text("No earlier encrypted micro-app vault snapshots available yet.")
                        .font(SelfwareTypography.bodySecondary)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                } else {
                    ForEach(checkpoints) { ckpt in
                        HStack(spacing: 10) {
                            VStack(alignment: .leading, spacing: 3) {
                                Text(ckpt.label)
                                    .font(SelfwareTypography.body.weight(.medium))
                                    .foregroundStyle(SelfwarePalette.textPrimary)
                                Text("\(ckpt.id) · \(ckpt.timestamp)")
                                    .font(SelfwareTypography.monoCode)
                                    .foregroundStyle(SelfwarePalette.textMuted)
                            }
                            Spacer()
                            Button {
                                store.resumeCheckpoint(ckpt)
                            } label: {
                                Text("Resume")
                                    .font(SelfwareTypography.monoBadge)
                                    .padding(.horizontal, 12)
                                    .frame(minHeight: SelfwareMetrics.minTouchTarget)
                            }
                            .buttonStyle(.bordered)
                            .tint(SelfwarePalette.phiAmber)
                        }
                        .selfwareCard(background: SelfwarePalette.panelAlt, padding: 12)
                    }
                }
            }
        }
        .selfwareCard()
    }
}

// MARK: - Adaptive Detent Approval & Single-Column Unified Diff Sheet

public struct ApprovalDiffBottomSheet: View {
    public let approval: MobilePendingApproval
    public let isPreviewMode: Bool
    public let isSubmitting: Bool
    public let errorMessage: String?
    public let onDecide: (_ decision: String, _ modifyNote: String?) -> Void

    @State private var showModifyField: Bool = false
    @State private var modifyNote: String = ""

    public init(
        approval: MobilePendingApproval,
        isPreviewMode: Bool = false,
        isSubmitting: Bool = false,
        errorMessage: String? = nil,
        onDecide: @escaping (_ decision: String, _ modifyNote: String?) -> Void
    ) {
        self.approval = approval
        self.isPreviewMode = isPreviewMode
        self.isSubmitting = isSubmitting
        self.errorMessage = errorMessage
        self.onDecide = onDecide
    }

    public var body: some View {
        VStack(spacing: 0) {
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    if isPreviewMode || approval.isLocalPreview {
                        Text("PREVIEW SANDBOX — DEMO DATA ONLY")
                            .font(SelfwareTypography.monoBadge)
                            .foregroundStyle(SelfwarePalette.stateApproval)
                            .padding(.horizontal, 10)
                            .padding(.vertical, 6)
                            .background(SelfwarePalette.stateApproval.opacity(0.14))
                            .clipShape(RoundedRectangle(cornerRadius: 8))
                    }

                    HStack(spacing: 8) {
                        HonestStatusBadge(approval.toolName.uppercased(), level: .partial)
                        Text(approval.riskLabel)
                            .font(SelfwareTypography.monoCode)
                            .foregroundStyle(SelfwarePalette.textSecondary)
                        Spacer()
                        if isPreviewMode || approval.isLocalPreview {
                            HonestStatusBadge("PREVIEW", level: .partial)
                        } else {
                            HonestStatusBadge("SE P-256 REQUIRED", level: .info)
                        }
                    }

                    Text(approval.summary)
                        .font(SelfwareTypography.cardTitle)
                        .foregroundStyle(SelfwarePalette.textPrimary)

                    Text("sha256: \(approval.payloadSha256.prefix(24))…")
                        .font(SelfwareTypography.monoCode)
                        .foregroundStyle(SelfwarePalette.textMuted)

                    if !approval.biometricChallengeNonce.isEmpty {
                        Text("challenge: \(approval.biometricChallengeNonce.prefix(24))")
                            .font(SelfwareTypography.monoCode)
                            .foregroundStyle(SelfwarePalette.textMuted)
                    }

                    if let errorMessage, !errorMessage.isEmpty {
                        Text(errorMessage)
                            .font(SelfwareTypography.monoCode.weight(.semibold))
                            .foregroundStyle(SelfwarePalette.stateGuardrail)
                            .padding(12)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(SelfwarePalette.stateGuardrail.opacity(0.14))
                            .overlay(
                                RoundedRectangle(cornerRadius: 10)
                                    .strokeBorder(SelfwarePalette.stateGuardrail.opacity(0.65), lineWidth: 1)
                            )
                            .clipShape(RoundedRectangle(cornerRadius: 10))
                            .accessibilityIdentifier("sw.approvalSheet.errorBanner")
                    }

                    // Single-column unified diff: horizontal scroll locked strictly to code block
                    VStack(alignment: .leading, spacing: 6) {
                        Text("UNIFIED DIFF")
                            .font(SelfwareTypography.sectionLabel)
                            .foregroundStyle(SelfwarePalette.textMuted)

                        ScrollView(.horizontal, showsIndicators: true) {
                            VStack(alignment: .leading, spacing: 2) {
                                ForEach(Array(approval.diffOrPreview.components(separatedBy: "\n").enumerated()), id: \.offset) { _, line in
                                    diffLineView(line)
                                }
                            }
                            .padding(12)
                        }
                        .background(SelfwarePalette.canvas)
                        .overlay(
                            RoundedRectangle(cornerRadius: 10)
                                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 10))
                    }

                    if showModifyField && isPreviewMode {
                        TextField("Preview constraint or edit note…", text: $modifyNote)
                            .font(SelfwareTypography.body)
                            .foregroundStyle(SelfwarePalette.textPrimary)
                            .padding(.horizontal, 14)
                            .frame(minHeight: SelfwareMetrics.minTouchTarget)
                            .background(SelfwarePalette.panelAlt)
                            .overlay(
                                RoundedRectangle(cornerRadius: 10)
                                    .strokeBorder(SelfwarePalette.stateApproval, lineWidth: 1)
                            )
                            .clipShape(RoundedRectangle(cornerRadius: 10))
                    }
                }
                .padding(SelfwareMetrics.screenPadding)
            }

            Divider().background(SelfwarePalette.hairline)

            // Sticky thumb-zone permission gate bar (44pt+ targets)
            HStack(spacing: 10) {
                Button {
                    onDecide("deny", nil)
                } label: {
                    Text("Reject")
                        .font(SelfwareTypography.body.weight(.semibold))
                        .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
                }
                .buttonStyle(.bordered)
                .tint(SelfwarePalette.stateGuardrail)
                .disabled(isSubmitting)
                .accessibilityIdentifier("sw.approvalSheet.reject")

                if isPreviewMode {
                    Button {
                        if showModifyField {
                            onDecide("modify", modifyNote)
                        } else {
                            SelfwareHaptics.selection()
                            showModifyField = true
                        }
                    } label: {
                        Text(showModifyField ? "Send Note" : "Modify")
                            .font(SelfwareTypography.body.weight(.semibold))
                            .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
                    }
                    .buttonStyle(.bordered)
                    .tint(SelfwarePalette.stateApproval)
                    .disabled(isSubmitting)
                    .accessibilityIdentifier("sw.approvalSheet.modify")
                }

                Button {
                    onDecide("once", nil)
                } label: {
                    if isSubmitting {
                        ProgressView()
                            .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
                    } else {
                        Text("Approve")
                            .font(SelfwareTypography.body.weight(.semibold))
                            .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
                    }
                }
                .buttonStyle(.borderedProminent)
                .tint(SelfwarePalette.stateVerified)
                .disabled(isSubmitting)
                .accessibilityIdentifier("sw.approvalSheet.approve")
            }
            .padding(SelfwareMetrics.screenPadding)
            .background(SelfwarePalette.panel)
        }
        .background(SelfwarePalette.panel.ignoresSafeArea())
        .preferredColorScheme(.dark)
    }

    private func diffLineView(_ line: String) -> some View {
        let fg: Color
        let bg: Color
        if line.hasPrefix("+") && !line.hasPrefix("+++") {
            fg = SelfwarePalette.stateVerified
            bg = SelfwarePalette.stateVerified.opacity(0.14)
        } else if line.hasPrefix("-") && !line.hasPrefix("---") {
            fg = SelfwarePalette.stateGuardrail
            bg = SelfwarePalette.stateGuardrail.opacity(0.14)
        } else if line.hasPrefix("@@") {
            fg = SelfwarePalette.stateRunning
            bg = SelfwarePalette.stateRunning.opacity(0.10)
        } else {
            fg = SelfwarePalette.textSecondary
            bg = .clear
        }
        return Text(line.isEmpty ? " " : line)
            .font(SelfwareTypography.monoCode)
            .foregroundStyle(fg)
            .padding(.horizontal, 6)
            .padding(.vertical, 2)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(bg)
    }
}
