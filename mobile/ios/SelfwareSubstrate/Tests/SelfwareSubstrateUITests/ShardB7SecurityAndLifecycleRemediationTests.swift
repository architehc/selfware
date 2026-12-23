import CryptoKit
import Foundation
import Security
@testable import SelfwareCoreBridge
@testable import SelfwareSubstrateUI
import SwiftUI
import XCTest

// MARK: - Controllable Async Permission Gate & Operation-Fencing Mock Client

private actor DeferredPermissionGate {
    private var continuations: [CheckedContinuation<Bool, Never>] = []
    private(set) var requestCount: Int = 0

    func waitForPermission() async -> Bool {
        requestCount += 1
        return await withCheckedContinuation { cont in
            continuations.append(cont)
        }
    }

    func resolveAll(granted: Bool) {
        let pending = continuations
        continuations.removeAll()
        for cont in pending {
            cont.resume(returning: granted)
        }
    }
}

private struct StubOfflineSpeechCapabilityProbe: OfflineSpeechCapabilityProbing {
    let available: Bool
    let onDevice: Bool

    func isRecognizerAvailable(for locale: Locale) -> Bool { available }
    func supportsOnDeviceRecognition(for locale: Locale) -> Bool { onDevice }
}

private final class LockedKeychainBox: @unchecked Sendable {
    private let lock = NSLock()
    private var data: Data?

    func store(_ next: Data?) {
        lock.lock()
        data = next
        lock.unlock()
    }

    func load() -> Data? {
        lock.lock()
        defer { lock.unlock() }
        return data
    }
}

private final class FencedOperationStubClient: SelfwareSubstrateManaging, @unchecked Sendable {
    enum OutcomeMode {
        case succeed(appId: String, summary: String)
        case throwCancelled
        case throwBackendError(String)
    }

    private let lock = NSLock()
    private var outcomesByTranscript: [String: (delayNs: UInt64, mode: OutcomeMode)] = [:]
    private(set) var cancelledOperationIds: [UInt64] = []
    private var storedApps: [MicroAppBundle] = []

    var vaultKeyBackedByKeychain: Bool { true }
    var vaultKeyProvenance: KeyOriginProvenance { .keychainSoftware }

    func configure(transcript: String, delayMs: UInt64, mode: OutcomeMode) {
        lock.lock()
        outcomesByTranscript[transcript] = (delayMs * 1_000_000, mode)
        lock.unlock()
    }

    func probeDevice() throws -> DeviceProbeReport {
        DeviceProbeReport(
            totalRamBytes: 8 * 1024 * 1024 * 1024,
            availableRamBytes: 4 * 1024 * 1024 * 1024,
            jetsamTier: "pro",
            recommendedKvPrecision: .q4_0,
            recommendedMaxContext: 8192,
            gpuBackend: "Metal"
        )
    }

    func loadModels(modelsDir: URL) throws -> LoadedModelsReport {
        LoadedModelsReport(ok: true, modelsDir: modelsDir.path, routerReady: false, builderReady: false, backend: "cpu")
    }

    func cancelActiveOperation() -> Int32 { 1 }

    func cancelOperation(_ operationId: UInt64) -> Int32 {
        lock.lock()
        cancelledOperationIds.append(operationId)
        lock.unlock()
        return 1
    }

    func notifyLifecycleUrgent(lifecycleCode: UInt8, thermalCode: UInt8) -> Bool { true }

    func routeVoiceIntent(transcript: String) throws -> VoiceIntentResult {
        VoiceIntentResult(intent: "noop", targetAppId: nil, spokenReply: "", confidence: 1.0, routedByModel: "test")
    }

    func voiceCommand(
        transcript: String,
        activeAppId: String?,
        onToken: ((String) -> Void)?
    ) throws -> VoiceCommandResult {
        try voiceCommandWithContext(
            transcript: transcript,
            activeAppId: activeAppId,
            activeWorkspaceId: nil,
            uxContextJson: nil,
            visionDigestJson: nil,
            onToken: onToken
        )
    }

    func voiceCommandWithContext(
        transcript: String,
        activeAppId: String?,
        activeWorkspaceId: String?,
        uxContextJson: String?,
        visionDigestJson: String?,
        onToken: ((String) -> Void)?
    ) throws -> VoiceCommandResult {
        lock.lock()
        let spec = outcomesByTranscript[transcript]
        lock.unlock()
        let delayNs = spec?.delayNs ?? 0
        if delayNs > 0 {
            Thread.sleep(forTimeInterval: Double(delayNs) / 1_000_000_000.0)
        }
        onToken?("tok_\(transcript)")

        switch spec?.mode ?? .succeed(appId: "app_default", summary: transcript) {
        case .throwCancelled:
            throw SelfwareCoreError.operationCancelled
        case .throwBackendError(let msg):
            throw SelfwareCoreError.backendError(msg)
        case .succeed(let appId, let summary):
            let bundle = MicroAppBundle(
                appId: appId,
                name: summary,
                version: 1,
                summary: summary,
                ui: UiNode(id: "root", kind: .text, text: summary),
                state: ["title": summary]
            )
            lock.lock()
            storedApps.removeAll { $0.appId == appId }
            storedApps.append(bundle)
            lock.unlock()
            return VoiceCommandResult(
                ok: true,
                inferenceMode: .offlineDeterministic,
                toolName: "build_micro_app",
                spokenReply: "\(summary) ready.",
                activeAppId: appId,
                bundle: bundle,
                privacyLedger: PrivacyLedger(
                    privacyMode: .sovereignDeviceOnly,
                    airGapLocked: true,
                    cloudBytesSent: 0,
                    lanBytesSent: 0,
                    cloudBytesMeasured: true,
                    lanBytesMeasured: true,
                    securityStatus: .measured,
                    activeModels: [],
                    txAccountingBasis: "measured"
                )
            )
        }
    }

    func dispatchAction(
        appId: String,
        actionId: String,
        inputs: [String: Any],
        searchQuery: String?,
        activeTab: String?
    ) throws -> ActionDispatchResult {
        ActionDispatchResult(
            ok: true,
            appId: appId,
            actionId: actionId,
            renderedState: RenderedAppState(
                appId: appId,
                version: 1,
                stateValues: inputs.mapValues { JsonValue.fromAny($0) }
            )
        )
    }

    func dispatchFencedWidgetAction(
        appId: String,
        expectedVersion: Int,
        opGeneration: UInt64,
        actionId: String,
        inputs: [String: JsonValue],
        searchQuery: String?,
        activeTab: String?
    ) throws -> ActionDispatchResult {
        ActionDispatchResult(
            ok: true,
            appId: appId,
            actionId: actionId,
            renderedState: RenderedAppState(
                appId: appId,
                version: expectedVersion + 1,
                stateValues: inputs
            )
        )
    }

    func buildOrEditMicroApp(
        appId: String,
        voiceInstruction: String,
        onToken: @escaping (String) -> Bool
    ) throws -> MicroAppBundle {
        MicroAppBundle(
            appId: appId,
            name: voiceInstruction,
            version: 1,
            summary: voiceInstruction,
            ui: UiNode(id: "root", kind: .text, text: voiceInstruction),
            state: [:]
        )
    }

    func listMicroApps() throws -> [MicroAppBundle] {
        lock.lock()
        defer { lock.unlock() }
        return storedApps
    }

    func getMicroApp(appId: String) throws -> MicroAppBundle {
        lock.lock()
        let found = storedApps.first { $0.appId == appId }
        lock.unlock()
        guard let found else { throw SelfwareCoreError.backendError("missing app") }
        return found
    }

    func rollbackMicroApp(appId: String) throws -> MicroAppBundle {
        try getMicroApp(appId: appId)
    }

    func privacyLedger() throws -> PrivacyLedger {
        PrivacyLedger(
            privacyMode: .sovereignDeviceOnly,
            airGapLocked: true,
            cloudBytesSent: 0,
            lanBytesSent: 0,
            cloudBytesMeasured: true,
            lanBytesMeasured: true,
            securityStatus: .measured,
            activeModels: [],
            txAccountingBasis: "measured"
        )
    }

    func jepaSuggestNextSteps(
        transcript: String,
        activeAppId: String?,
        topK: UInt32
    ) throws -> JepaPredictionReport {
        JepaPredictionReport()
    }

    func pairLanNode(
        pairingUri: String,
        deviceId: String,
        deviceName: String,
        platform: String,
        timestampMs: UInt64,
        hardwareEnrollment: BiometricHardwareEnrollment?
    ) throws -> MeshPairHandshakeBundle {
        throw SelfwareCoreError.backendError("unused in stub")
    }

    func signMeshPollHeaders(
        endpoint: String,
        deviceId: String,
        timestampMs: UInt64
    ) throws -> MeshSignedPollHeaders {
        throw SelfwareCoreError.backendError("unused in stub")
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
        throw SelfwareCoreError.backendError("unused in stub")
    }

    func recordNetworkOutcome(_ outcome: NetworkSocketOutcome) throws -> PrivacyLedger? {
        try privacyLedger()
    }

    func onLifecycleEvent(_ event: MobileLifecycleEvent, thermalLevel: MobileThermalLevel) {}

    func listPersonas() throws -> [PersonaProfile] { SelfwarePersonaFallback.profiles }
    func getActivePersona() throws -> PersonaProfile { SelfwarePersonaFallback.profile(for: .elaineFox) }
    func setPersona(_ persona: PersonaId) throws -> PersonaProfile { SelfwarePersonaFallback.profile(for: persona) }
    func renderPersonaCopy(_ context: PersonaCopyContext) throws -> PersonaCopyOutput {
        SelfwarePersonaFallback.renderCopy(context)
    }
}

// MARK: - Shard-B7 Comprehensive Security, Lifecycle & Honesty XCTests

final class ShardB7SecurityAndLifecycleRemediationTests: XCTestCase {

    private func makeSandboxCoreClient(
        privacyMode: PrivacyMode = .sovereignDeviceOnly,
        kvPrecision: KvPrecision = .rotatedQ4_0
    ) throws -> (client: SelfwareCoreClient, root: URL) {
        let fm = FileManager.default
        let root = fm.temporaryDirectory.appendingPathComponent("shard-b7-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = root.appendingPathComponent("models", isDirectory: true)
        let vaultDir = root.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.shardb7.\(UUID().uuidString)",
            account: "vault-aes256"
        )
        let client = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: privacyMode,
            maxContext: 4096,
            kvPrecision: kvPrecision
        )
        return (client, root)
    }

    // MARK: - 1. §2.5 (P0): Delayed Microphone & Speech Permission Grants Never Restart Capture

    @MainActor
    func testDelayedMicrophonePermissionGrantAfterCancelStopOrBackgroundNeverStartsAudioEngine() async throws {
        // Case A: VoiceGuideEngine — delayed grant resolves `true` AFTER `cancel()`
        let cancelGate = DeferredPermissionGate()
        let providerA = VoicePermissionProvider(
            requestSpeechAndMic: { await cancelGate.waitForPermission() },
            requestMicOnly: { await cancelGate.waitForPermission() },
            supportsOnDeviceOverride: true
        )
        let engineA = VoiceGuideEngine(locale: Locale(identifier: "en_US"), permissionProvider: providerA)
        engineA.startListening()
        XCTAssertEqual(engineA.state, .requestingPermission)
        XCTAssertEqual(engineA.currentIntent, .listeningRequested)
        let genAtStartA = engineA.captureGeneration

        // User cancels BEFORE OS permission prompt resolves
        engineA.cancel()
        XCTAssertGreaterThan(engineA.captureGeneration, genAtStartA)
        XCTAssertEqual(engineA.currentIntent, .idle)
        XCTAssertFalse(engineA.hasPendingPermissionTask)
        XCTAssertFalse(engineA.isAudioSessionActive)
        XCTAssertGreaterThan(engineA.audioSessionDeactivationCount, 0)

        // Late permission grant resolves `granted = true`
        await cancelGate.resolveAll(granted: true)
        try await Task.sleep(nanoseconds: 40_000_000)

        XCTAssertEqual(engineA.audioEngineStartCount, 0, "Delayed grant after cancel() MUST NEVER start AVAudioEngine")
        XCTAssertFalse(engineA.isAudioEngineRunning)
        XCTAssertFalse(engineA.isAudioSessionActive)
        XCTAssertEqual(engineA.state, .idle)

        // Case B: VoiceGuideEngine — delayed grant resolves `true` AFTER scene transitions to `.background`
        let bgGate = DeferredPermissionGate()
        let providerB = VoicePermissionProvider(
            requestSpeechAndMic: { await bgGate.waitForPermission() },
            requestMicOnly: { await bgGate.waitForPermission() },
            supportsOnDeviceOverride: false
        )
        let engineB = VoiceGuideEngine(locale: Locale(identifier: "en_US"), permissionProvider: providerB)
        engineB.startListening()
        XCTAssertEqual(engineB.state, .requestingPermission)
        let genAtStartB = engineB.captureGeneration

        // App transitions to background while permission dialog was up
        engineB.handleScenePhaseTransition(isActiveForeground: false)
        XCTAssertFalse(engineB.isSceneActiveForeground)
        XCTAssertGreaterThan(engineB.captureGeneration, genAtStartB)
        XCTAssertEqual(engineB.currentIntent, .idle)
        XCTAssertFalse(engineB.hasPendingPermissionTask)

        await bgGate.resolveAll(granted: true)
        try await Task.sleep(nanoseconds: 40_000_000)

        XCTAssertEqual(engineB.audioEngineStartCount, 0, "Delayed grant in background MUST NEVER start AVAudioEngine")
        XCTAssertFalse(engineB.isAudioEngineRunning)
        XCTAssertFalse(engineB.isAudioSessionActive)
        XCTAssertGreaterThan(engineB.audioSessionDeactivationCount, 0)

        // Case C: Sibling AppleOfflineSpeechService (AGENTS.md Rule 5 sweep) — delayed grant after background transition
        let offlineGate = DeferredPermissionGate()
        let offlineSvc = AppleOfflineSpeechService(
            locale: Locale(identifier: "en_US"),
            capabilityProbe: StubOfflineSpeechCapabilityProbe(available: true, onDevice: true),
            permissionProvider: {
                let ok = await offlineGate.waitForPermission()
                return ok ? .success(()) : .failure(.microphonePermissionDenied)
            }
        )
        _ = offlineSvc.startOfflineListening()
        XCTAssertEqual(offlineSvc.currentIntent, .listeningRequested)
        offlineSvc.handleScenePhaseTransition(isActiveForeground: false)
        XCTAssertFalse(offlineSvc.isSceneActiveForeground)
        XCTAssertEqual(offlineSvc.currentIntent, .idle)

        await offlineGate.resolveAll(granted: true)
        try await Task.sleep(nanoseconds: 40_000_000)

        XCTAssertEqual(offlineSvc.audioEngineStartCount, 0)
        XCTAssertFalse(offlineSvc.isAudioEngineRunning)
        XCTAssertFalse(offlineSvc.isAudioSessionActive)
        XCTAssertGreaterThan(offlineSvc.audioSessionDeactivationCount, 0)
    }

    // MARK: - 2. §4.1 (P1): Canonical Desktop Ed25519 Signature Verification on Approval Cards, Poll Envelopes & Decide Acks

    func testCanonicalDesktopV1Ed25519SignatureVerificationRejectsUnsignedWrongKeyAndTamperedFields() throws {
        let desktopKey = Curve25519.Signing.PrivateKey()
        let wrongDesktopKey = Curve25519.Signing.PrivateKey()
        let desktopPubHex = MeshHexCodec.encodeHex(desktopKey.publicKey.rawRepresentation)
        let wrongPubHex = MeshHexCodec.encodeHex(wrongDesktopKey.publicKey.rawRepresentation)
        let hubId = "hub-prod-workstation-01"
        let deviceId = "ios-device-01"
        let nowMs: UInt64 = 1_770_500_000_000
        let nonce = "a1b2c3d4e5f60718293a4b5c6d7e8f90"
        let preview = "--- a/Cargo.toml\n+++ b/Cargo.toml"
        let payloadSha = MobilePendingApproval.computeCanonicalPayloadSha256(
            toolName: "file_edit",
            diffOrPreview: preview
        )

        // Invalid `toctou_mode` ("git_tree_sha256" or unknown mode) MUST be rejected fail-closed without defaulting (`P1 #4` / `M3`)
        let invalidModeCard = MobilePendingApproval(
            approvalId: "appr_bad_mode_01",
            toolName: "file_edit",
            riskLabel: "[writes workspace]",
            summary: "Invalid legacy toctou_mode",
            diffOrPreview: preview,
            payloadSha256: payloadSha,
            biometricChallengeNonce: nonce,
            createdAtMs: nowMs - 2_000,
            expiresAtMs: nowMs + 180_000,
            toctouMode: "git_tree_sha256",
            isLocalPreview: false
        )
        XCTAssertFalse(invalidModeCard.hasValidLiveWireFields)
        XCTAssertThrowsError(try invalidModeCard.signedByDesktopHub(hubId: hubId, desktopPrivateKey: desktopKey))

        let unsignedCard = MobilePendingApproval(
            approvalId: "appr_v1_99",
            toolName: "file_edit",
            riskLabel: "[writes workspace]",
            summary: "Update Cargo.toml version",
            diffOrPreview: preview,
            payloadSha256: payloadSha,
            biometricChallengeNonce: nonce,
            createdAtMs: nowMs - 2_000,
            expiresAtMs: nowMs + 180_000,
            toctouMode: "workspace_files",
            isLocalPreview: false
        )

        // 1. Unsigned card MUST fail closed
        XCTAssertThrowsError(
            try unsignedCard.verifyDesktopSignature(expectedDesktopPublicKeyHex: desktopPubHex, expectedHubId: hubId)
        )

        // 2. Valid desktop-signed v1 card & poll envelope succeed
        let signedCard = try unsignedCard.signedByDesktopHub(hubId: hubId, desktopPrivateKey: desktopKey)
        let cardTxSha = try signedCard.verifyDesktopSignature(
            expectedDesktopPublicKeyHex: desktopPubHex,
            expectedHubId: hubId
        )
        XCTAssertEqual(cardTxSha.count, 64)

        let signedPoll = try MeshApprovalsPollEnvelope.signedByDesktopHub(
            hubId: hubId,
            deviceId: deviceId,
            requestTimestampMs: nowMs,
            cards: [signedCard],
            desktopPrivateKey: desktopKey
        )
        XCTAssertNoThrow(
            try signedPoll.verifyDesktopSignatures(
                expectedDesktopPublicKeyHex: desktopPubHex,
                expectedDeviceId: deviceId,
                requestTimestampMs: nowMs,
                expectedHubId: hubId
            )
        )

        // Stripping envelope signature fields from `/api/mesh/approvals` MUST fail closed by default (`requireEnvelopeSignature == true`, `P1 #4`)
        let strippedEnvelopePoll = try MeshApprovalsPollEnvelope(
            approvals: [signedCard],
            count: 1,
            cloudBytesSent: 0
        )
        XCTAssertThrowsError(
            try strippedEnvelopePoll.verifyDesktopSignatures(
                expectedDesktopPublicKeyHex: desktopPubHex,
                expectedDeviceId: deviceId,
                requestTimestampMs: nowMs,
                expectedHubId: hubId
            )
        )

        // Wrong enrolled desktop key MUST reject valid card/envelope signed by another key
        XCTAssertThrowsError(
            try signedCard.verifyDesktopSignature(expectedDesktopPublicKeyHex: wrongPubHex, expectedHubId: hubId)
        )

        // 3. Tampering ANY covered field (`summary`, `diff_or_preview`, `risk_label`, `hub_id`, `biometric_challenge_nonce`, `expires_at_ms`) MUST fail closed
        let cardData = try JSONEncoder().encode(signedCard)
        let baseJson = try XCTUnwrap(JSONSerialization.jsonObject(with: cardData) as? [String: Any])
        let tamperCases: [(String, Any)] = [
            ("summary", "Benign innocent summary hiding rm -rf"),
            ("diff_or_preview", "+ rm -rf /"),
            ("risk_label", "[read only]"),
            ("hub_id", "hub-evil-impostor"),
            ("biometric_challenge_nonce", "ffffffffffffffffffffffffffffffff"),
            ("expires_at_ms", nowMs + 999_999),
        ]
        for (field, evilValue) in tamperCases {
            var mutated = baseJson
            mutated[field] = evilValue
            let mutatedData = try JSONSerialization.data(withJSONObject: mutated)
            let tamperedCard = try JSONDecoder().decode(MobilePendingApproval.self, from: mutatedData)
            XCTAssertThrowsError(
                try tamperedCard.verifyDesktopSignature(
                    expectedDesktopPublicKeyHex: desktopPubHex,
                    expectedHubId: hubId
                ),
                "Tampered field '\(field)' MUST fail desktop Ed25519 signature check"
            )
        }

        // 4. Decide Ack v1 canonical transcript: "approve_once" -> "once", "reject" -> "deny", plus unsigned/tampered rejection
        let commitMs = nowMs + 500
        let signedApproveAck = try MeshDecideAckEnvelope(
            status: "decided",
            approvalId: signedCard.approvalId,
            decision: "approve_once",
            permissionAnswer: "once",
            payloadSha256: payloadSha,
            toctouVerified: true,
            biometricKeySignatureValid: true,
            hardwareAttestationVerified: true,
            biometricVerified: true,
            decidedAtUnixMs: commitMs,
            cloudBytesSent: 0
        ).signedByDesktopHub(
            hubId: hubId,
            deviceId: deviceId,
            biometricChallengeNonce: nonce,
            serverCommitTimestampMs: commitMs,
            desktopPrivateKey: desktopKey
        )
        XCTAssertNoThrow(
            try signedApproveAck.verifyForCommit(
                expectedApproval: signedCard,
                requestedDecision: "once",
                expectedDesktopPublicKeyHex: desktopPubHex,
                expectedDeviceId: deviceId,
                expectedHubId: hubId,
                nowUnixMs: commitMs
            )
        )

        // P1 #4 / ed25519_mesh.rs:1166: "deny" WITHOUT verified hardware biometric attestation MUST fail closed!
        let unattestedDenyAck = try MeshDecideAckEnvelope(
            status: "decided",
            approvalId: signedCard.approvalId,
            decision: "reject",
            permissionAnswer: "deny",
            payloadSha256: payloadSha,
            toctouMode: "workspace_files",
            toctouVerified: true,
            workspaceToctouVerified: true,
            closureToctouVerified: false,
            biometricKeySignatureValid: false,
            hardwareAttestationVerified: false,
            biometricVerified: false,
            decidedAtUnixMs: commitMs,
            cloudBytesSent: 0
        ).signedByDesktopHub(
            hubId: hubId,
            deviceId: deviceId,
            biometricChallengeNonce: nonce,
            serverCommitTimestampMs: commitMs,
            desktopPrivateKey: desktopKey
        )
        XCTAssertThrowsError(
            try unattestedDenyAck.verifyForCommit(
                expectedApproval: signedCard,
                requestedDecision: "deny",
                expectedDesktopPublicKeyHex: desktopPubHex,
                expectedDeviceId: deviceId,
                expectedHubId: hubId,
                nowUnixMs: commitMs
            )
        ) { err in
            XCTAssertEqual(err as? MeshProtocolError, .hardwareAttestationUnverified)
        }

        // Hardware-attested "deny" with 6-boolean desktop_toctou_signature_hex succeeds
        let signedDenyAck = try MeshDecideAckEnvelope(
            status: "decided",
            approvalId: signedCard.approvalId,
            decision: "reject",
            permissionAnswer: "deny",
            payloadSha256: payloadSha,
            toctouMode: "workspace_files",
            toctouVerified: true,
            workspaceToctouVerified: true,
            closureToctouVerified: false,
            biometricKeySignatureValid: true,
            hardwareAttestationVerified: true,
            biometricVerified: true,
            decidedAtUnixMs: commitMs,
            cloudBytesSent: 0
        ).signedByDesktopHub(
            hubId: hubId,
            deviceId: deviceId,
            biometricChallengeNonce: nonce,
            serverCommitTimestampMs: commitMs,
            desktopPrivateKey: desktopKey
        )
        XCTAssertNoThrow(
            try signedDenyAck.verifyForCommit(
                expectedApproval: signedCard,
                requestedDecision: "deny",
                expectedDesktopPublicKeyHex: desktopPubHex,
                expectedDeviceId: deviceId,
                expectedHubId: hubId,
                nowUnixMs: commitMs
            )
        )

        // Unsigned /decide ack MUST fail closed when desktop public key is enrolled
        let unsignedAck = MeshDecideAckEnvelope(
            status: "decided",
            approvalId: signedCard.approvalId,
            decision: "once",
            permissionAnswer: "once",
            payloadSha256: payloadSha,
            toctouVerified: true,
            biometricKeySignatureValid: true,
            hardwareAttestationVerified: true,
            biometricVerified: true,
            decidedAtUnixMs: commitMs,
            cloudBytesSent: 0
        )
        XCTAssertThrowsError(
            try unsignedAck.verifyForCommit(
                expectedApproval: signedCard,
                requestedDecision: "once",
                expectedDesktopPublicKeyHex: desktopPubHex,
                expectedDeviceId: deviceId,
                expectedHubId: hubId,
                nowUnixMs: commitMs
            )
        )
    }

    // MARK: - 3. §4.2 (P1): Download-Only Consent Window Never Authorizes `.sovereignLanControl`

    @MainActor
    func testUnlockDownloadWindowAuthorizesVerifiedHttpsDownloadsOnlyAndDeniesSovereignLanControl() async {
        let policy = AirGapTransferPolicyController(initialHardLocked: true, initialLanControlUnlocked: false)
        policy.unlockDownloadWindow()

        XCTAssertFalse(policy.airGapHardLocked)
        XCTAssertTrue(policy.downloadWindowExplicitlyUnlocked)
        XCTAssertFalse(policy.lanControlExplicitlyUnlocked, "unlockDownloadWindow() MUST NEVER enable LAN control")
        XCTAssertTrue(policy.airGapHardLockBlockedForLan)

        let hfUrl = URL(string: "https://huggingface.co/unsloth/gemma-3-270m-it-GGUF/resolve/main/gemma-3-270m-it-Q4_K_M.gguf")!
        let lanUrl = URL(string: "https://192.168.1.42:7777/api/mesh/approvals")!
        let dummySession = URLSession(configuration: .ephemeral)
        defer { dummySession.invalidateAndCancel() }
        let hfTask = dummySession.dataTask(with: hfUrl)
        let lanTask = dummySession.dataTask(with: lanUrl)

        let dlToken = policy.registerTransfer(
            task: hfTask,
            purpose: .verifiedModelDownload,
            url: hfUrl,
            expectedSha256Pinned: true
        )
        XCTAssertNotNil(dlToken, "Verified HTTPS HuggingFace .gguf download must be allowed in downloadWindow")
        policy.completeTransfer(dlToken)

        let lanToken = policy.registerTransfer(
            task: lanTask,
            purpose: .sovereignLanControl,
            url: lanUrl,
            expectedSha256Pinned: false
        )
        XCTAssertNil(lanToken, ".sovereignLanControl MUST remain denied when only downloadWindow is unlocked")

        // Transactional privacy toggle disabling Air-Gap for downloads (`newHardLock: false, newLanPairingEnabled: false`)
        // must also keep AirGapNetworkController.isLanControlAllowed == false and reject performMeshRequest!
        let net = AirGapNetworkController(
            initiallyHardLocked: true,
            dnsResolver: { _ in ["192.168.1.42"] }
        )
        var uiHardLock = true
        var uiLanPairing = false
        let ok = PrivacyLedgerView.applyTransactionalPrivacyToggle(
            newHardLock: false,
            newLanPairingEnabled: false,
            airGapHardLock: &uiHardLock,
            sovereignLanPairingEnabled: &uiLanPairing,
            transferPolicy: policy,
            networkController: net,
            commitCoreTransition: { mode in
                XCTAssertEqual(mode, .sovereignDeviceOnly)
                return true
            }
        )
        XCTAssertTrue(ok)
        XCTAssertFalse(net.isHardLocked)
        XCTAssertFalse(net.isLanControlAllowed)

        do {
            _ = try await net.performMeshRequest(url: lanUrl, method: "GET", purpose: "mesh_poll")
            XCTFail("Expected performMeshRequest to fail closed with lanPairingConsentRequired")
        } catch {
            XCTAssertEqual(error as? AirGapNetworkError, .lanPairingConsentRequired)
        }

        // Also verify PrivacyLedgerView fail-closed default `isNativeLedgerBacked == false` (Mobile P3)
        let defaultLedgerView = PrivacyLedgerView(
            ledger: .unknownBlocked(),
            airGapHardLock: .constant(true),
            sovereignLanPairingEnabled: .constant(false),
            onRefresh: {},
            onPrivacyModeChanged: { _ in }
        )
        XCTAssertFalse(defaultLedgerView.isNativeLedgerBacked)
    }

    // MARK: - 4. §4.2 (P1): Operation ID & Privacy-Epoch Callback Fencing

    @MainActor
    func testOperationIdAndPrivacyEpochFencingPreventsSupersededCallbackOverwriteAndEpochLeak() async throws {
        let stub = FencedOperationStubClient()
        stub.configure(transcript: "slow_op_1", delayMs: 140, mode: .throwBackendError("STALE_OP1_FAILURE"))
        stub.configure(transcript: "fast_op_2", delayMs: 20, mode: .succeed(appId: "fresh_app_2", summary: "Fresh App 2"))

        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("shard-b7-opfence-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let coordinator = SubstrateAppCoordinator(
            client: stub,
            modelsDirectory: tempDir.appendingPathComponent("models", isDirectory: true),
            vaultDirectory: tempDir.appendingPathComponent("vault", isDirectory: true)
        )

        // Start Operation 1 (slow, ends in error), then supersede with Operation 2 (fast, succeeds)
        coordinator.handleUserInstruction("slow_op_1")
        try await Task.sleep(nanoseconds: 15_000_000)
        coordinator.handleUserInstruction("fast_op_2")

        // Wait for BOTH Operation 2 and late Operation 1 to finish
        try await Task.sleep(nanoseconds: 240_000_000)

        XCTAssertEqual(coordinator.activeAppId, "fresh_app_2", "Late failure from Op 1 MUST NOT overwrite Op 2")
        XCTAssertNil(coordinator.lastOperationError, "Late error from Op 1 MUST be discarded")
        XCTAssertEqual(coordinator.lastCompletedVoiceCommandResult?.operationId, 2)
        XCTAssertEqual(coordinator.lastCompletedVoiceCommandResult?.privacyEpoch, coordinator.privacyEpoch)
        XCTAssertTrue(stub.cancelledOperationIds.contains(1), "Superseding Op 1 must cancel specific operation ID 1")
        XCTAssertFalse(stub.cancelledOperationIds.contains(0), "Token/supersede cancellation must not broadcast cancelOperation(0)")

        // Start Operation 3, then transition privacyEpoch mid-flight -> Op 3 completion MUST be discarded!
        stub.configure(transcript: "cross_epoch_op_3", delayMs: 120, mode: .succeed(appId: "stale_epoch_app", summary: "Stale Epoch"))
        let epochBefore = coordinator.privacyEpoch
        coordinator.handleUserInstruction("cross_epoch_op_3")
        try await Task.sleep(nanoseconds: 15_000_000)
        coordinator.advancePrivacyEpochForTesting()
        XCTAssertEqual(coordinator.privacyEpoch, epochBefore + 1)

        try await Task.sleep(nanoseconds: 200_000_000)
        XCTAssertNotEqual(coordinator.activeAppId, "stale_epoch_app", "Completion across privacyEpoch transition MUST be discarded")
        XCTAssertFalse(coordinator.apps.contains(where: { $0.appId == "stale_epoch_app" }))
    }

    // MARK: - 5. §4.2 (P1): Fresh Keychain Key Creation Read-Back Equality Verification

    func testFreshKeychainKeyCreationFailsClosedWhenImmediateReadBackMismatchesOrIsMissing() {
        let box = LockedKeychainBox()
        let corruptingOps = KeychainSecOperations(
            copyMatching: { _, resultPtr in
                guard let data = box.load() else { return errSecItemNotFound }
                // Corrupt 1 byte on read-back!
                var tampered = data
                tampered[0] ^= 0xFF
                let dict: [String: Any] = [
                    kSecValueData as String: tampered,
                    kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlockedThisDeviceOnly as String,
                ]
                resultPtr?.pointee = dict as CFDictionary
                return errSecSuccess
            },
            add: { queryRef, _ in
                let query = (queryRef as? [String: Any]) ?? [:]
                box.store(query[kSecValueData as String] as? Data)
                return errSecSuccess
            },
            update: { _, _ in errSecSuccess },
            delete: { _ in
                box.store(nil)
                return errSecSuccess
            }
        )

        let kc = SelfwareKeychainVaultKey(
            service: "design.selfware.shardb7.readback.\(UUID().uuidString)",
            account: "fresh-key",
            secOps: corruptingOps
        )
        XCTAssertThrowsError(try kc.loadOrCreateKey32WithProvenance()) { error in
            guard case let SelfwareCoreError.keychainFailure(status) = error else {
                XCTFail("Expected keychainFailure(errSecVerifyFailed), got \(error)")
                return
            }
            XCTAssertEqual(status, errSecVerifyFailed)
        }
    }

    // MARK: - 6. Mobile P1 #4, #5, #6, #7, #8, #9, P2 #2 & Download Resume / GGUF Import / VoiceOver

    @MainActor
    func testBiometricProofHealthMeasuredProvenanceQuestReceiptsModelDoctorEndpointStudioSchedulerAndGgufImport() async throws {
        SelfwareVoiceOverAnnouncer.clearForTesting()
        let (client, root) = try makeSandboxCoreClient(kvPrecision: .f16)
        defer {
            client.destroy()
            try? FileManager.default.removeItem(at: root)
        }

        // A. Mobile P1 #4: BiometricApprovalProofModel verifies real P-256 ECDSA DER signatures and rejects tampered intent/key/posture
        let p256 = P256.Signing.PrivateKey()
        let otherP256 = P256.Signing.PrivateKey()
        let challenge = "swbio_challenge_0123456789abcdef"
        let validBioProof = try BiometricApprovalProofModel.signWithP256(
            privateKey: p256,
            challengeNonce: challenge,
            intentSummary: "rotate_master_key",
            hsmPosture: "software_ephemeral_p256_fallback",
            verifiedAtUnix: 1_770_000_100
        )
        XCTAssertNoThrow(
            try validBioProof.verifyCryptographicSignature(
                expectedChallengeNonce: challenge,
                expectedIntentSummary: "rotate_master_key",
                nowUnix: 1_770_000_110
            )
        )
        XCTAssertThrowsError(
            try validBioProof.verifyCryptographicSignature(
                expectedChallengeNonce: challenge,
                expectedIntentSummary: "tampered_intent",
                nowUnix: 1_770_000_110
            )
        )
        let wrongPubHex = otherP256.publicKey.x963Representation.map { String(format: "%02x", $0) }.joined()
        XCTAssertThrowsError(
            try validBioProof.verifyCryptographicSignature(
                expectedChallengeNonce: challenge,
                expectedPublicKeyHex: wrongPubHex,
                nowUnix: 1_770_000_110
            )
        )

        // B. P0 #2 + Task 5: Fresh client & default PrivacyLedger.init are fail-closed (`cloudBytesMeasured == false`, `lanBytesMeasured == false`, `securityStatus == .unknownBlocked`, `os_socket_posture == "unmeasured"`) — NEVER fail-open measured!
        let defaultFallbackLedger = PrivacyLedger(
            privacyMode: .sovereignDeviceOnly,
            airGapLocked: true,
            cloudBytesSent: 0,
            lanBytesSent: 0,
            activeModels: []
        )
        XCTAssertFalse(defaultFallbackLedger.cloudBytesMeasured)
        XCTAssertFalse(defaultFallbackLedger.lanBytesMeasured)
        XCTAssertEqual(defaultFallbackLedger.securityStatus, .unknownBlocked)
        XCTAssertTrue(defaultFallbackLedger.isFailClosedBlocked)
        XCTAssertEqual(defaultFallbackLedger.txAccountingBasis, "unmeasured")
        XCTAssertEqual(defaultFallbackLedger.osSocketPosture, "unmeasured")
        XCTAssertFalse(defaultFallbackLedger.hasMeasuredTxProvenance)
        XCTAssertFalse(defaultFallbackLedger.wholeAppZeroEgressVerified)
        XCTAssertFalse(defaultFallbackLedger.hasVerifiedMeasuredZeroCloudEgress)

        for nonMeasuredBasis in ["unmeasured", "estimated", "estimated_headers_measured_body"] {
            let nonMeasuredLedger = PrivacyLedger(
                privacyMode: .sovereignDeviceOnly,
                airGapLocked: true,
                cloudBytesSent: 0,
                lanBytesSent: 0,
                cloudBytesMeasured: true,
                lanBytesMeasured: true,
                securityStatus: .measured,
                activeModels: [],
                txAccountingBasis: nonMeasuredBasis,
                osSocketPosture: "measured_zero"
            )
            XCTAssertFalse(
                nonMeasuredLedger.hasMeasuredTxProvenance,
                "Basis '\(nonMeasuredBasis)' MUST NEVER report hasMeasuredTxProvenance == true"
            )
            XCTAssertFalse(nonMeasuredLedger.wholeAppZeroEgressVerified)
            let nonMeasuredVm = HealthDiagnosticsViewModel(
                client: client,
                privacyLedgerProvider: { nonMeasuredLedger }
            )
            nonMeasuredVm.refreshCapabilityAndRecords()
            XCTAssertFalse(
                nonMeasuredVm.hasMeasuredEgressReceipt,
                "Basis '\(nonMeasuredBasis)' MUST NEVER claim MEASURED 0 B receipt"
            )
        }

        let freshFfiLedger = try client.privacyLedger()
        XCTAssertEqual(freshFfiLedger.osSocketPosture, "unmeasured")
        XCTAssertFalse(
            freshFfiLedger.hasMeasuredTxProvenance,
            "Fresh iOS client where os_socket_posture is 'unmeasured' MUST report hasMeasuredTxProvenance == false"
        )
        XCTAssertFalse(freshFfiLedger.wholeAppZeroEgressVerified)

        struct B7TestBiometricGate: BiometricAuthenticating {
            var availableModality: BiometricModality { .faceID }
            var hardwarePostureIdentifier: String { AppleBiometricGateService.secureEnclavePosture }
            func authenticate(
                nonce: String,
                intentSummary: String,
                localizedReason: String,
                allowPasscodeFallback: Bool
            ) async throws -> BiometricApprovalProofModel {
                _ = (localizedReason, allowPasscodeFallback)
                return try BiometricApprovalProofModel.signWithP256(
                    privateKey: P256.Signing.PrivateKey(),
                    challengeNonce: nonce,
                    intentSummary: intentSummary,
                    hsmPosture: hardwarePostureIdentifier
                )
            }
        }
        let freshHealthVm = HealthDiagnosticsViewModel(client: client, biometricGate: B7TestBiometricGate())
        freshHealthVm.refreshCapabilityAndRecords()
        XCTAssertNotNil(freshHealthVm.capability, "capability is loaded")
        XCTAssertFalse(
            freshHealthVm.hasMeasuredEgressReceipt,
            "Fresh iOS client without OS socket measurement MUST report hasMeasuredEgressReceipt == false"
        )

        // Positive control: ONLY when `osSocketPosture == "measured_zero"` (or `"measured_active"`), `txAccountingBasis == "measured"`, AND `!ledgerDegraded`
        let osMeasuredZeroLedger = PrivacyLedger(
            privacyMode: .sovereignDeviceOnly,
            airGapLocked: true,
            cloudBytesSent: 0,
            lanBytesSent: 0,
            cloudBytesMeasured: true,
            lanBytesMeasured: true,
            securityStatus: .measured,
            activeModels: [],
            txAccountingBasis: "measured",
            osSocketPosture: "measured_zero",
            ledgerDegraded: false
        )
        XCTAssertTrue(osMeasuredZeroLedger.hasMeasuredTxProvenance)
        XCTAssertTrue(osMeasuredZeroLedger.wholeAppZeroEgressVerified)
        XCTAssertFalse(osMeasuredZeroLedger.withLedgerDegraded(true).hasMeasuredTxProvenance)
        XCTAssertFalse(osMeasuredZeroLedger.withLedgerDegraded(true).wholeAppZeroEgressVerified)

        await freshHealthVm.cryptographicPanicWipe(userConfirmed: true)
        XCTAssertTrue(
            SelfwareVoiceOverAnnouncer.recentAnnouncementsSnapshot().contains {
                $0.lowercased().contains("panic wipe")
            }
        )

        // C. Mobile P1 #6 + P0 #2: Every one of the 14 `UnlockQuestKind` cases (zero exemptions!) fails closed on a fresh empty vault
        XCTAssertNotNil(try? client.probeDevice())
        for kind in UnlockQuestKind.allCases {
            XCTAssertFalse(
                FirstBreathEvidenceEvaluator.verifyLiveQuestEvidence(
                    for: kind,
                    client: client,
                    airGapHardLock: false,
                    isNativeLedgerBacked: false
                ),
                "Unperformed quest '\(kind.rawValue)' MUST fail closed despite probeDevice() != nil"
            )
        }
        for kind in UnlockQuestKind.allCases {
            XCTAssertFalse(
                FirstBreathEvidenceEvaluator.verifyLiveQuestEvidence(
                    for: kind,
                    client: client,
                    airGapHardLock: true,
                    isNativeLedgerBacked: true
                ),
                "Quest '\(kind.rawValue)' MUST fail closed on fresh unmeasured vault until earned"
            )
        }

        // D. Mobile P1 #7 & P2 #2: `switchToVerifiedModel` passes `coordinator.airGapHardLock` (not hardcoded `true`),
        // and `probeFromLiveFfiRuntime` reports honest OS thermal buckets (`thermalCelsiusMeasured == false`).
        let coord = SubstrateAppCoordinator(
            client: client,
            modelsDirectory: root.appendingPathComponent("models", isDirectory: true),
            vaultDirectory: root.appendingPathComponent("vault", isDirectory: true)
        )
        coord.airGapHardLock = false
        let switchedReport = await coord.executeModelDoctorAction(
            .switchToVerifiedModel,
            current: .unmeasuredLiveDefault()
        )
        let airlockAxis = try XCTUnwrap(switchedReport.normalizedAxes.first { $0.axis == .zeroCloudEgressAirlock })
        XCTAssertEqual(
            airlockAxis.status,
            .unchecked,
            "switchToVerifiedModel with coordinator.airGapHardLock == false must pass false (never hardcode true)"
        )
        XCTAssertFalse(switchedReport.loopTelemetry.thermalCelsiusMeasured)
        XCTAssertEqual(switchedReport.loopTelemetry.thermalCelsius, 0.0, accuracy: 0.0001)
        XCTAssertFalse(switchedReport.loopTelemetry.thermalDisplayText.contains("°C"))

        // E. Mobile P1 #8: EndpointEnablementEvaluator never synthesizes `/health 200 OK` or `kvFourBitConfirmed: true`
        // Here `client` was initialized with `kvPrecision: .f16` (16-bit, NOT 4-bit!).
        // 1) Connection refused on loopback -> verified == false
        let refusedProbe = try XCTUnwrap(
            EndpointEnablementEvaluator.probeLiveLocalStackHealth(
                runtime: .inProcessRust,
                client: client,
                loopbackHttpProber: { _ in (0, 1.2, "Connection refused") }
            )
        )
        XCTAssertFalse(refusedProbe.verified)
        XCTAssertFalse(refusedProbe.isValidNonErrorReceipt)

        // 2) Even if loopback HTTP `/health` returns 200, `.f16` KV precision in ledger MUST reject `kvFourBitConfirmed`!
        let f16KvProbe = try XCTUnwrap(
            EndpointEnablementEvaluator.probeLiveLocalStackHealth(
                runtime: .inProcessRust,
                client: client,
                loopbackHttpProber: { _ in (200, 1.5, nil) }
            )
        )
        XCTAssertFalse(f16KvProbe.kvFourBitConfirmed)
        XCTAssertFalse(f16KvProbe.verified)
        let f16Spawn = EndpointEnablementEvaluator.spawnLocalStack(
            EndpointEnablementStudioState(airGapLocked: true),
            healthReceipt: f16KvProbe
        )
        XCTAssertEqual(f16Spawn.spawner.healthState, .unverifiedNoReceipt)
        XCTAssertFalse(f16Spawn.spawner.kvFourBitLocked)

        // 3) Switching ledger KV precision to `.q4_0` via FFI (after measured Nominal thermal per `[A-2]`) + live HTTP 200 -> verified READY!
        client.onLifecycleEvent(.thermalChange, thermalLevel: .nominal)
        _ = try client.setKvPrecision(.q4_0)
        let q4Probe = try XCTUnwrap(
            EndpointEnablementEvaluator.probeLiveLocalStackHealth(
                runtime: .inProcessRust,
                client: client,
                loopbackHttpProber: { _ in (200, 1.4, nil) }
            )
        )
        XCTAssertTrue(q4Probe.kvFourBitConfirmed)
        XCTAssertTrue(q4Probe.verified)
        XCTAssertTrue(q4Probe.isValidNonErrorReceipt)

        // F. Mobile P1 #9: Single-shot idempotent background completion + automatic wake resubmission
        let bgDriver = InMemoryBackgroundTaskDriver()
        let bgScheduler = SovereignBackgroundScheduler(driver: bgDriver)
        _ = bgScheduler.registerPermittedTasks { ctx in
            ctx.markCompleted(true)
            ctx.markCompleted(false) // Duplicate call MUST be ignored by SingleShotTaskCompletionGate
        }
        _ = try bgScheduler.reconcileAndSubmit(
            blueprints: SovereignBackgroundPolicyEngine.canonicalStarterBlueprints(),
            snapshot: .nominalFlagship()
        )
        let hbId = SovereignBackgroundSchedulerTokens.iosHeartbeatRefreshIdentifier
        XCTAssertTrue(bgDriver.submittedRequests.map(\.iosTaskIdentifier).contains(hbId))
        let expiredRaceResult = bgDriver.simulateOsWake(identifier: hbId, simulateExpirationFirst: true)
        XCTAssertFalse(expiredRaceResult, "Expiration firing first must lock single-shot completion to false")
        XCTAssertEqual(bgDriver.lastWakeUnderlyingCompletionCalls, 1, "setTaskCompleted must fire AT MOST ONCE")
        XCTAssertTrue(
            bgDriver.submittedRequests.map(\.iosTaskIdentifier).contains(hbId),
            "Wake completion must automatically resubmit next scheduled offline request"
        )

        // G. Resume-data security validation & local `.gguf` document import validation (`0 B` cloud)
        let badResumePlist = try PropertyListSerialization.data(
            fromPropertyList: ["NSURLSessionDownloadURL": "https://evil.example.com/malicious.gguf"],
            format: .xml,
            options: 0
        )
        let net = AirGapNetworkController(initiallyHardLocked: false)
        let targetItem = MobileModelCatalogItem.defaultCohort[0]
        XCTAssertThrowsError(
            try net.startModelDownload(
                modelId: targetItem.id,
                url: targetItem.downloadURL,
                partFileURL: root.appendingPathComponent("bad-resume.part"),
                resumeData: badResumePlist,
                callbacks: .init(onProgress: { _, _ in }, onFinishedFile: { _, _ in }, onCompleteError: { _, _, _ in })
            )
        )

        // Valid GGUF v3 header + exact SHA-256 local file import succeeds; non-GGUF header fails closed
        let installer = LocalModelInstaller(modelsDirectory: root.appendingPathComponent("models", isDirectory: true))
        let bogusFile = root.appendingPathComponent("bogus.gguf")
        try Data("NOT_A_GGUF_HEADER_PAYLOAD_12345678".utf8).write(to: bogusFile)
        let bogusCatalog = MobileModelCatalogItem(
            id: "custom-gguf-test",
            displayName: "Custom Test GGUF",
            filename: "custom-gguf-test.gguf",
            role: "Test",
            quantization: "Q4_K_M",
            approximateBytes: 32,
            expectedSizeBytes: 32,
            minRamGiB: 4,
            expectedSha256: String(repeating: "0", count: 64),
            downloadURL: targetItem.downloadURL
        )
        let bogusImport = await installer.importLocalGgufDocument(from: bogusFile, for: bogusCatalog)
        if case .failed(let reason) = bogusImport {
            XCTAssertTrue(reason.contains("GGUF"))
        } else {
            XCTFail("Expected non-GGUF file import to fail closed, got \(bogusImport)")
        }

        var validGgufBytes = Data([0x47, 0x47, 0x55, 0x46, 0x03, 0x00, 0x00, 0x00]) // "GGUF" + v3 LE
        validGgufBytes.append(Data(repeating: 0xAB, count: 24))
        let validSha = SHA256.hash(data: validGgufBytes).map { String(format: "%02x", $0) }.joined()
        let validGgufFile = root.appendingPathComponent("valid-v3.gguf")
        try validGgufBytes.write(to: validGgufFile)
        let validCatalog = MobileModelCatalogItem(
            id: "valid-gguf-v3",
            displayName: "Valid Local GGUF v3",
            filename: "valid-gguf-v3.gguf",
            role: "Tier-0",
            quantization: "Q4_K_M",
            approximateBytes: UInt64(validGgufBytes.count),
            expectedSizeBytes: UInt64(validGgufBytes.count),
            minRamGiB: 4,
            expectedSha256: validSha,
            downloadURL: targetItem.downloadURL
        )
        let validImport = await installer.importLocalGgufDocument(from: validGgufFile, for: validCatalog)
        XCTAssertEqual(validImport, .installed(sha256Hex: validSha, matchesExpected: true))
    }

    // MARK: - 7. v0.9.23 P0 #1: Unified `tx_accounting_basis`, Split Header/Body Bytes & Non-Swallowing `recordNetworkOutcome` Degradation

    @MainActor
    func testV0923_P0_1_UnifiedTxAccountingBasisSplitBytesAndNonSwallowingRecordNetworkOutcomeDegradation() async throws {
        // 1. Blocked pre-connect -> "unmeasured" with 0 header / 0 body bytes
        let blockedPreConnect = NetworkSocketOutcome(
            purpose: "mesh_poll",
            url: "https://192.168.1.42:8443/api/mesh/approvals",
            method: "GET",
            txBytes: 0,
            rxBytes: 0,
            blocked: true,
            blockReason: "air_gap_hard_locked",
            hardLocked: true
        )
        XCTAssertEqual(blockedPreConnect.txAccountingBasis, "unmeasured")
        XCTAssertEqual(blockedPreConnect.estimatedHeaderTxBytes, 0)
        XCTAssertEqual(blockedPreConnect.measuredBodyTxBytes, 0)

        // 2. Header-only GET (`measuredBodyTxBytes == 0`) -> "estimated"
        var getReq = URLRequest(url: URL(string: "https://192.168.1.42:8443/api/mesh/approvals")!)
        getReq.httpMethod = "GET"
        getReq.setValue("application/json", forHTTPHeaderField: "Accept")
        let estGetHdr = AirGapNetworkController.estimateHttpHeaderAndLineTxBytes(for: getReq)
        XCTAssertGreaterThan(estGetHdr, 0)
        let headerOnlyGetOutcome = NetworkSocketOutcome(
            purpose: "mesh_poll",
            url: "https://192.168.1.42:8443/api/mesh/approvals",
            method: "GET",
            statusCode: 200,
            txBytes: estGetHdr,
            rxBytes: 128,
            estimatedHeaderTxBytes: estGetHdr,
            measuredBodyTxBytes: 0
        )
        XCTAssertEqual(headerOnlyGetOutcome.txAccountingBasis, "estimated")
        XCTAssertEqual(headerOnlyGetOutcome.estimatedHeaderTxBytes, estGetHdr)
        XCTAssertEqual(headerOnlyGetOutcome.measuredBodyTxBytes, 0)

        // 3. LAN HTTPS POST with body -> "estimated_headers_measured_body" with exact split
        let bodyBytes = Data(#"{"decision":"once"}"#.utf8)
        var postReq = URLRequest(url: URL(string: "https://192.168.1.42:8443/api/mesh/approvals/appr_01/decide")!)
        postReq.httpMethod = "POST"
        postReq.httpBody = bodyBytes
        let estPostHdr = AirGapNetworkController.estimateHttpHeaderAndLineTxBytes(for: postReq)
        let totalPostTx = AirGapNetworkController.estimateHttpRequestTxBytes(for: postReq)
        XCTAssertEqual(totalPostTx, estPostHdr + UInt64(bodyBytes.count))
        let postBodyOutcome = NetworkSocketOutcome(
            purpose: "mesh_decide",
            url: postReq.url!.absoluteString,
            method: "POST",
            statusCode: 200,
            txBytes: totalPostTx,
            rxBytes: 256,
            estimatedHeaderTxBytes: estPostHdr,
            measuredBodyTxBytes: UInt64(bodyBytes.count)
        )
        XCTAssertEqual(postBodyOutcome.txAccountingBasis, "estimated_headers_measured_body")
        XCTAssertEqual(postBodyOutcome.estimatedHeaderTxBytes, estPostHdr)
        XCTAssertEqual(postBodyOutcome.measuredBodyTxBytes, UInt64(bodyBytes.count))

        // 4a. In SovereignDeviceOnly mode, unauthorized LAN egress outcome MUST NOT be swallowed with `try?` — it propagates error & flips `isPrivacyLedgerDegraded = true`
        let (airgappedClient, airgappedRoot) = try makeSandboxCoreClient(privacyMode: .sovereignDeviceOnly)
        defer {
            airgappedClient.destroy()
            try? FileManager.default.removeItem(at: airgappedRoot)
        }
        XCTAssertFalse(airgappedClient.isPrivacyLedgerDegraded)
        XCTAssertThrowsError(try airgappedClient.recordNetworkOutcome(headerOnlyGetOutcome))
        XCTAssertTrue(airgappedClient.isPrivacyLedgerDegraded)

        // 4b. In AllowPrivateLanPairing mode (with policy controller unlocked for LAN), valid `"estimated"` outcome succeeds cleanly, while serde/FFI failure flips degraded flags!
        let (client, root) = try makeSandboxCoreClient(privacyMode: .allowPrivateLanPairing)
        defer {
            client.destroy()
            try? FileManager.default.removeItem(at: root)
        }
        XCTAssertFalse(client.isPrivacyLedgerDegraded)

        let updated = try client.recordNetworkOutcome(headerOnlyGetOutcome)
        XCTAssertNotNil(updated)
        XCTAssertFalse(client.isPrivacyLedgerDegraded)
        XCTAssertFalse(updated?.hasMeasuredTxProvenance ?? true)

        let net = AirGapNetworkController(initiallyHardLocked: false, nativeClient: client)
        let store = ControlPlaneStore(arguments: [], networkController: net, client: client)
        XCTAssertFalse(net.isPrivacyLedgerDegraded)
        XCTAssertFalse(store.ledgerDegraded)

        // Bogus `tx_accounting_basis` fails serde in `sw_mobile_record_network_outcome` -> propagates typed error & flips degraded flags!
        let invalidOutcome = NetworkSocketOutcome(
            purpose: "mesh_poll",
            url: "https://192.168.1.42:8443/api/mesh/approvals",
            method: "GET",
            statusCode: 200,
            txBytes: 64,
            rxBytes: 32,
            txAccountingBasis: "bogus_invalid_basis_xyz"
        )
        XCTAssertThrowsError(try net.recordOutcome(invalidOutcome))
        XCTAssertTrue(client.isPrivacyLedgerDegraded)
        XCTAssertTrue(net.isPrivacyLedgerDegraded)
        XCTAssertTrue(store.ledgerDegraded)
        let degradedLedger = try client.privacyLedger()
        XCTAssertTrue(degradedLedger.ledgerDegraded)
        XCTAssertFalse(degradedLedger.hasMeasuredTxProvenance)
    }

    // MARK: - 8. v0.9.23 P0 #3: Challenge -> P-256 Biometric Proof -> Confirm / Inline Proof & Fail-Closed `.biometricProofRequired`

    func testV0923_P0_3_PqBiometricChallengeP256SignConfirmAndFailClosedWhenUnsigned() throws {
        let (client, root) = try makeSandboxCoreClient()
        defer {
            client.destroy()
            try? FileManager.default.removeItem(at: root)
        }

        let initialId = try client.getOrCreatePqIdentity()
        XCTAssertTrue(initialId.ok)

        // 1. Fresh `client.biometricProofSigner` defaults strictly to `nil` (`Crit-1`) and fails closed with typed `SelfwareCoreError.biometricProofRequired` on ALL sensitive PQ & backup ops (`Crit-2`)!
        XCTAssertNil(client.biometricProofSigner)
        XCTAssertThrowsError(try client.signPqChallenge(message: "b7-unauth-challenge")) { err in
            XCTAssertEqual(err as? SelfwareCoreError, .biometricProofRequired)
        }
        XCTAssertThrowsError(try client.sealPqPortableBackup(plaintext: "b7-unauth-backup")) { err in
            XCTAssertEqual(err as? SelfwareCoreError, .biometricProofRequired)
        }
        XCTAssertThrowsError(try client.exportPqRecoveryKey()) { err in
            XCTAssertEqual(err as? SelfwareCoreError, .biometricProofRequired)
        }
        XCTAssertThrowsError(try client.splitPqShamirShares(thresholdM: 2, totalN: 3)) { err in
            XCTAssertEqual(err as? SelfwareCoreError, .biometricProofRequired)
        }
        XCTAssertThrowsError(try client.shredPqIdentity(alsoDeletePlatformKeys: false)) { err in
            XCTAssertEqual(err as? SelfwareCoreError, .biometricProofRequired)
        }
        let backupReq = #"{"scope":"all","include_preferences":true,"destination":"local_vault_exports","archive_id":"swbk_v0923_b7"}"#
        XCTAssertThrowsError(try client.confirmExportEncryptedBackupJson(requestJson: backupReq)) { err in
            XCTAssertEqual(err as? SelfwareCoreError, .biometricProofRequired)
        }
        XCTAssertFalse(
            FileManager.default.fileExists(
                atPath: client.vaultDirectory.appendingPathComponent("trusted_attestation_roots.enc").path
            )
        )
        XCTAssertFalse(
            FileManager.default.fileExists(
                atPath: client.vaultDirectory.appendingPathComponent("mesh_biometric.enc").path
            )
        )
        XCTAssertFalse(
            FileManager.default.fileExists(
                atPath: client.vaultDirectory.appendingPathComponent("exports/swbk_v0923_b7.swbk1.json").path
            ),
            "No backup archive may be written when biometric proof is missing"
        )

        // 2. Enroll attested P-256 biometric key; verify wrong P-256 key signer fails closed
        let enrolledKey = P256.Signing.PrivateKey()
        let wrongKey = P256.Signing.PrivateKey()
        let validSigner = try client.enrollBiometricP256Key(privateKey: enrolledKey)
        client.biometricProofSigner = { intentKind, challengeNonce, payloadSha256, timestampMs in
            try BiometricIntentProofPayload.signWithP256(
                privateKey: wrongKey,
                intentKind: intentKind,
                challengeNonce: challengeNonce,
                payloadSha256: payloadSha256,
                timestampMs: timestampMs
            )
        }
        XCTAssertThrowsError(try client.exportPqRecoveryKey())

        // 3. Install enrolled P-256 signer -> full `challenge -> P-256 sign -> confirm / inline proof` succeeds across export, Shamir, backup, shred, recover, and reconstruct!
        client.biometricProofSigner = validSigner
        let signedChallenge = try client.signPqChallenge(message: "b7-authed-challenge")
        XCTAssertEqual(signedChallenge.signature_bytes, 3309)
        let sealedPortable = try client.sealPqPortableBackup(plaintext: "{\"b7\":true}")
        client.biometricProofSigner = nil
        XCTAssertThrowsError(try client.openPqPortableBackup(sealedPortable)) { err in
            XCTAssertEqual(err as? SelfwareCoreError, .biometricProofRequired)
        }
        client.biometricProofSigner = validSigner
        XCTAssertEqual(try client.openPqPortableBackup(sealedPortable), "{\"b7\":true}")

        let exported = try client.exportPqRecoveryKey()
        XCTAssertTrue(exported.recovery_key_swpq1.hasPrefix("swpq1"))
        XCTAssertEqual(exported.recovery_fingerprint_hex, initialId.identity.recovery_fingerprint_hex)

        let shamirKit = try client.splitPqShamirShares(thresholdM: 2, totalN: 3)
        XCTAssertEqual(shamirKit.sharesBech32m.count, 3)

        let backupOut = try client.confirmExportEncryptedBackupJson(requestJson: backupReq)
        XCTAssertTrue(backupOut.contains("\"ok\":true") || backupOut.contains("\"ok\": true"))
        XCTAssertTrue(
            FileManager.default.fileExists(
                atPath: client.vaultDirectory.appendingPathComponent("exports/swbk_v0923_b7.swbk1.json").path
            )
        )

        let shredReceipt = try client.shredPqIdentity(alsoDeletePlatformKeys: false)
        XCTAssertTrue(shredReceipt.ok)

        // Recover without signer after shred -> fails closed with `.biometricProofRequired`
        client.biometricProofSigner = nil
        XCTAssertThrowsError(try client.recoverPqIdentity(swpq1Key: exported.recovery_key_swpq1)) { err in
            XCTAssertEqual(err as? SelfwareCoreError, .biometricProofRequired)
        }
        XCTAssertThrowsError(
            try client.reconstructPqFromShamirShares(Array(shamirKit.sharesBech32m.prefix(2)), persistToVault: true)
        ) { err in
            XCTAssertEqual(err as? SelfwareCoreError, .biometricProofRequired)
        }

        // Restore valid signer -> inline biometric_proof recovers and reconstructs identity identically!
        client.biometricProofSigner = validSigner
        let recovered = try client.recoverPqIdentity(swpq1Key: exported.recovery_key_swpq1)
        XCTAssertEqual(recovered.recovery_fingerprint_hex, initialId.identity.recovery_fingerprint_hex)

        _ = try client.shredPqIdentity(alsoDeletePlatformKeys: false)
        let reconstructed = try client.reconstructPqFromShamirShares(
            Array(shamirKit.sharesBech32m.prefix(2)),
            persistToVault: true
        )
        XCTAssertEqual(reconstructed.recovery_fingerprint_hex, initialId.identity.recovery_fingerprint_hex)
    }

    // MARK: - 9. v0.9.23 P1 #4 + M3: 6-Boolean `desktop_toctou_signature_hex`, Pre-UI FFI `/decide` Gate & Desktop Golden Vectors

    @MainActor
    func testV0923_P1_4_And_M3_SixBooleanToctouTranscriptFfiDecideGateAndDesktopGoldenVectors() async throws {
        let desktopKey = Curve25519.Signing.PrivateKey()
        let desktopPubHex = MeshHexCodec.encodeHex(desktopKey.publicKey.rawRepresentation)
        let hubId = "hub-golden-0923"
        let approvalId = "appr_m3_01"
        let deviceId = "ios-selfware-mobile"
        let nonce = "0123456789abcdef0123456789abcdef"
        let preview = "--- a/src/lib.rs\n+++ b/src/lib.rs"
        let digest = MobilePendingApproval.computeCanonicalPayloadSha256(toolName: "file_edit", diffOrPreview: preview)
        let commitTs: UInt64 = 1_770_800_000_000

        // 1. Exact locked v2 canonical TOCTOU transcript binding `preview_sandbox` (`M3` + `P2-1`)
        let tx = MeshProtocolSchemas.buildApprovalDecideAckToctouTranscriptV2(
            hubId: hubId,
            approvalId: approvalId,
            deviceId: deviceId,
            decision: "approve_once",
            payloadSha256: digest.uppercased(),
            biometricChallengeNonce: nonce.uppercased(),
            toctouMode: "workspace_files",
            toctouVerified: true,
            workspaceToctouVerified: true,
            closureToctouVerified: false,
            biometricVerified: true,
            hardwareAttestationVerified: true,
            serverCommitTimestampMs: commitTs,
            previewSandbox: false
        )
        XCTAssertEqual(
            tx,
            "selfware-mesh-approval-decide-ack-toctou:v2:\(hubId):\(approvalId):\(deviceId):once:\(digest):\(nonce):workspace_files:true:true:false:true:true:\(commitTs):false"
        )

        let card = try MobilePendingApproval(
            approvalId: approvalId,
            toolName: "file_edit",
            riskLabel: "[writes workspace]",
            summary: "Patch src/lib.rs",
            diffOrPreview: preview,
            payloadSha256: digest,
            biometricChallengeNonce: nonce,
            createdAtMs: commitTs - 5_000,
            expiresAtMs: commitTs + 120_000,
            toctouMode: "workspace_files",
            isLocalPreview: false
        ).signedByDesktopHub(hubId: hubId, desktopPrivateKey: desktopKey)

        let validAck = try MeshDecideAckEnvelope(
            status: "decided",
            approvalId: approvalId,
            decision: "once",
            permissionAnswer: "once",
            payloadSha256: digest,
            toctouMode: "workspace_files",
            toctouVerified: true,
            workspaceToctouVerified: true,
            closureToctouVerified: false,
            biometricKeySignatureValid: true,
            hardwareAttestationVerified: true,
            biometricVerified: true,
            decidedAtUnixMs: commitTs,
            cloudBytesSent: 0
        ).signedByDesktopHub(
            hubId: hubId,
            deviceId: deviceId,
            biometricChallengeNonce: nonce,
            serverCommitTimestampMs: commitTs,
            desktopPrivateKey: desktopKey
        )
        XCTAssertNotNil(validAck.desktopToctouSignatureHex)
        XCTAssertNoThrow(
            try validAck.verifyForCommit(
                expectedApproval: card,
                requestedDecision: "once",
                expectedDesktopPublicKeyHex: desktopPubHex,
                expectedDeviceId: deviceId,
                expectedHubId: hubId,
                nowUnixMs: commitTs
            )
        )

        // Stripping `desktop_toctou_signature_hex` MUST fail closed!
        let ackData = try JSONEncoder().encode(validAck)
        var ackJson = try XCTUnwrap(JSONSerialization.jsonObject(with: ackData) as? [String: Any])
        ackJson.removeValue(forKey: "desktop_toctou_signature_hex")
        let strippedToctouAck = try JSONDecoder().decode(
            MeshDecideAckEnvelope.self,
            from: JSONSerialization.data(withJSONObject: ackJson)
        )
        XCTAssertThrowsError(
            try strippedToctouAck.verifyForCommit(
                expectedApproval: card,
                requestedDecision: "once",
                expectedDesktopPublicKeyHex: desktopPubHex,
                expectedDeviceId: deviceId,
                expectedHubId: hubId,
                nowUnixMs: commitTs
            )
        )

        // Reject `"git_tree_sha256"` in `/decide` JSON decode fail-closed
        var badModeJson = try XCTUnwrap(JSONSerialization.jsonObject(with: ackData) as? [String: Any])
        badModeJson["toctou_mode"] = "git_tree_sha256"
        XCTAssertThrowsError(
            try JSONDecoder().decode(
                MeshDecideAckEnvelope.self,
                from: JSONSerialization.data(withJSONObject: badModeJson)
            )
        )

        // 2. Real FFI `sw_mobile_record_network_outcome` rejects `/decide` without an active paired session BEFORE UI state mutates
        let (client, root) = try makeSandboxCoreClient()
        defer {
            client.destroy()
            try? FileManager.default.removeItem(at: root)
        }
        let rawAckStr = try XCTUnwrap(String(data: ackData, encoding: .utf8))
        let unpairedDecideOutcome = NetworkSocketOutcome(
            purpose: "mesh_decide",
            url: "https://192.168.1.42:8443/api/mesh/approvals/\(approvalId)/decide",
            method: "POST",
            statusCode: 200,
            txBytes: 320,
            rxBytes: UInt64(ackData.count),
            estimatedHeaderTxBytes: 180,
            measuredBodyTxBytes: 140,
            txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
            deviceId: deviceId,
            decideResponseJson: rawAckStr,
            expectedApprovalId: approvalId,
            expectedDecision: "once",
            expectedPayloadSha256: digest
        )
        XCTAssertThrowsError(try client.recordNetworkOutcome(unpairedDecideOutcome))
        XCTAssertTrue(client.isPrivacyLedgerDegraded)

        // 3. Consume `/Users/ivo/selfware/tests/fixtures/desktop_mesh_conformance_vectors_v0923.json` dynamically from `#filePath` (MUST exist — NEVER silently skip!)
        let repoRoot = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent() // SelfwareSubstrateUITests
            .deletingLastPathComponent() // Tests
            .deletingLastPathComponent() // SelfwareSubstrate
            .deletingLastPathComponent() // ios
            .deletingLastPathComponent() // mobile
            .deletingLastPathComponent() // repo root
        let fixtureURL = repoRoot.appendingPathComponent("tests/fixtures/desktop_mesh_conformance_vectors_v0923.json")
        XCTAssertTrue(
            FileManager.default.fileExists(atPath: fixtureURL.path),
            "Shared desktop conformance vector fixture MUST exist at \(fixtureURL.path)"
        )

        let fixtureData = try Data(contentsOf: fixtureURL)
        let rootObj = try XCTUnwrap(JSONSerialization.jsonObject(with: fixtureData) as? [String: Any])
        let fixtureDesktopPk = try XCTUnwrap(rootObj["desktop_public_key_hex"] as? String)
        let fixtureHubId = try XCTUnwrap(rootObj["hub_id"] as? String)
        let fixtureDeviceId = try XCTUnwrap(rootObj["device_id"] as? String)
        let referenceNowMs = try XCTUnwrap(
            (rootObj["reference_now_ms"] as? UInt64)
                ?? (rootObj["reference_now_ms"] as? NSNumber)?.uint64Value
        )

        var verifiedPositiveCount = 0
        var verifiedNegativeCount = 0

        // Positive 1: `approval_card_v1`
        let cardObj = try XCTUnwrap(rootObj["approval_card_v1"] as? [String: Any])
        let cardBytes = try JSONSerialization.data(withJSONObject: cardObj)
        let cardV1 = try JSONDecoder().decode(MobilePendingApproval.self, from: cardBytes)
        _ = try cardV1.verifyDesktopSignature(
            expectedDesktopPublicKeyHex: fixtureDesktopPk,
            expectedHubId: fixtureHubId
        )
        verifiedPositiveCount += 1

        // Positive 2: `approvals_list_v1`
        let pollObj = try XCTUnwrap(rootObj["approvals_list_v1"] as? [String: Any])
        let pollReqTs = try XCTUnwrap(
            (pollObj["request_timestamp_ms"] as? UInt64)
                ?? (pollObj["request_timestamp_ms"] as? NSNumber)?.uint64Value
        )
        let pollBytes = try JSONSerialization.data(withJSONObject: pollObj)
        let decodedPoll = try JSONDecoder().decode(MeshApprovalsPollEnvelope.self, from: pollBytes)
        try decodedPoll.verifyDesktopSignatures(
            expectedDesktopPublicKeyHex: fixtureDesktopPk,
            expectedDeviceId: fixtureDeviceId,
            requestTimestampMs: pollReqTs,
            expectedHubId: fixtureHubId,
            requireEnvelopeSignature: true
        )
        verifiedPositiveCount += 1

        // Positive 3: `decide_ack_once_workspace` (matches `approval_card_v1`)
        let ackOnceWsObj = try XCTUnwrap(rootObj["decide_ack_once_workspace"] as? [String: Any])
        let ackOnceWs = try JSONDecoder().decode(
            MeshDecideAckEnvelope.self,
            from: try JSONSerialization.data(withJSONObject: ackOnceWsObj)
        )
        try ackOnceWs.verifyForCommit(
            expectedApproval: cardV1,
            requestedDecision: "once",
            expectedDesktopPublicKeyHex: fixtureDesktopPk,
            expectedDeviceId: fixtureDeviceId,
            expectedHubId: fixtureHubId,
            nowUnixMs: referenceNowMs
        )
        verifiedPositiveCount += 1

        // Positive 4: `decide_ack_once_closure`
        let ackOnceClosureObj = try XCTUnwrap(rootObj["decide_ack_once_closure"] as? [String: Any])
        let ackOnceClosure = try JSONDecoder().decode(
            MeshDecideAckEnvelope.self,
            from: try JSONSerialization.data(withJSONObject: ackOnceClosureObj)
        )
        let expectedClosureCard = MobilePendingApproval(
            approvalId: ackOnceClosure.approvalId,
            toolName: "shell_exec",
            riskLabel: "[executes command]",
            summary: "Golden closure conformance vector",
            diffOrPreview: "cargo test --lib",
            payloadSha256: ackOnceClosure.payloadSha256,
            biometricChallengeNonce: try XCTUnwrap(ackOnceClosure.biometricChallengeNonce),
            createdAtMs: cardV1.createdAtUnixMs,
            expiresAtMs: cardV1.expiresAtUnixMs,
            toctouMode: try XCTUnwrap(ackOnceClosure.toctouMode),
            hubId: fixtureHubId,
            desktopPublicKeyHex: fixtureDesktopPk
        )
        try ackOnceClosure.verifyForCommit(
            expectedApproval: expectedClosureCard,
            requestedDecision: "once",
            expectedDesktopPublicKeyHex: fixtureDesktopPk,
            expectedDeviceId: fixtureDeviceId,
            expectedHubId: fixtureHubId,
            nowUnixMs: referenceNowMs
        )
        verifiedPositiveCount += 1

        // Positive 5: `decide_ack_deny`
        let ackDenyObj = try XCTUnwrap(rootObj["decide_ack_deny"] as? [String: Any])
        let ackDeny = try JSONDecoder().decode(
            MeshDecideAckEnvelope.self,
            from: try JSONSerialization.data(withJSONObject: ackDenyObj)
        )
        let expectedDenyCard = MobilePendingApproval(
            approvalId: ackDeny.approvalId,
            toolName: "file_edit",
            riskLabel: "[writes workspace]",
            summary: "Golden deny conformance vector",
            diffOrPreview: "Edit src/lib.rs",
            payloadSha256: ackDeny.payloadSha256,
            biometricChallengeNonce: try XCTUnwrap(ackDeny.biometricChallengeNonce),
            createdAtMs: cardV1.createdAtUnixMs,
            expiresAtMs: cardV1.expiresAtUnixMs,
            toctouMode: try XCTUnwrap(ackDeny.toctouMode),
            hubId: fixtureHubId,
            desktopPublicKeyHex: fixtureDesktopPk
        )
        try ackDeny.verifyForCommit(
            expectedApproval: expectedDenyCard,
            requestedDecision: "deny",
            expectedDesktopPublicKeyHex: fixtureDesktopPk,
            expectedDeviceId: fixtureDeviceId,
            expectedHubId: fixtureHubId,
            nowUnixMs: referenceNowMs
        )
        verifiedPositiveCount += 1

        // Negative cases (`negative_cases`): ALL 4 MUST fail closed!
        let negativeCases = try XCTUnwrap(rootObj["negative_cases"] as? [String: Any])

        // Negative 1: `invalid_toctou_mode_git_tree_sha256`
        let negInvalidModeBytes = try JSONSerialization.data(
            withJSONObject: try XCTUnwrap(negativeCases["invalid_toctou_mode_git_tree_sha256"] as? [String: Any])
        )
        XCTAssertThrowsError(try {
            let decoded = try JSONDecoder().decode(MeshDecideAckEnvelope.self, from: negInvalidModeBytes)
            try decoded.verifyForCommit(
                expectedApproval: cardV1,
                requestedDecision: "once",
                expectedDesktopPublicKeyHex: fixtureDesktopPk,
                expectedDeviceId: fixtureDeviceId,
                expectedHubId: fixtureHubId,
                nowUnixMs: referenceNowMs
            )
        }())
        verifiedNegativeCount += 1

        // Negative 2: `stripped_poll_envelope_signature`
        let negStrippedPollObj = try XCTUnwrap(negativeCases["stripped_poll_envelope_signature"] as? [String: Any])
        let negStrippedPollTs = try XCTUnwrap(
            (negStrippedPollObj["request_timestamp_ms"] as? UInt64)
                ?? (negStrippedPollObj["request_timestamp_ms"] as? NSNumber)?.uint64Value
        )
        let negStrippedPollBytes = try JSONSerialization.data(withJSONObject: negStrippedPollObj)
        XCTAssertThrowsError(try {
            let decoded = try JSONDecoder().decode(MeshApprovalsPollEnvelope.self, from: negStrippedPollBytes)
            try decoded.verifyDesktopSignatures(
                expectedDesktopPublicKeyHex: fixtureDesktopPk,
                expectedDeviceId: fixtureDeviceId,
                requestTimestampMs: negStrippedPollTs,
                expectedHubId: fixtureHubId,
                requireEnvelopeSignature: true
            )
        }())
        verifiedNegativeCount += 1

        // Negative 3: `stripped_toctou_signature`
        let negStrippedToctouBytes = try JSONSerialization.data(
            withJSONObject: try XCTUnwrap(negativeCases["stripped_toctou_signature"] as? [String: Any])
        )
        XCTAssertThrowsError(try {
            let decoded = try JSONDecoder().decode(MeshDecideAckEnvelope.self, from: negStrippedToctouBytes)
            try decoded.verifyForCommit(
                expectedApproval: cardV1,
                requestedDecision: "once",
                expectedDesktopPublicKeyHex: fixtureDesktopPk,
                expectedDeviceId: fixtureDeviceId,
                expectedHubId: fixtureHubId,
                nowUnixMs: referenceNowMs
            )
        }())
        verifiedNegativeCount += 1

        // Negative 4: `tampered_hardware_attestation_verified`
        let negTamperedHwBytes = try JSONSerialization.data(
            withJSONObject: try XCTUnwrap(negativeCases["tampered_hardware_attestation_verified"] as? [String: Any])
        )
        XCTAssertThrowsError(try {
            let decoded = try JSONDecoder().decode(MeshDecideAckEnvelope.self, from: negTamperedHwBytes)
            try decoded.verifyForCommit(
                expectedApproval: cardV1,
                requestedDecision: "once",
                expectedDesktopPublicKeyHex: fixtureDesktopPk,
                expectedDeviceId: fixtureDeviceId,
                expectedHubId: fixtureHubId,
                nowUnixMs: referenceNowMs
            )
        }())
        verifiedNegativeCount += 1

        // Negative 5..7 (P2-1): Card stripped/flipped `preview_sandbox` & legacy v1 card MUST fail closed!
        for negCardKey in [
            "stripped_preview_sandbox_card",
            "flipped_preview_sandbox_card",
            "legacy_v1_card_rejected",
        ] {
            let badCardBytes = try JSONSerialization.data(
                withJSONObject: try XCTUnwrap(negativeCases[negCardKey] as? [String: Any])
            )
            XCTAssertThrowsError(try {
                let decoded = try JSONDecoder().decode(MobilePendingApproval.self, from: badCardBytes)
                _ = try decoded.verifyDesktopSignature(
                    expectedDesktopPublicKeyHex: fixtureDesktopPk,
                    expectedHubId: fixtureHubId
                )
            }(), "Negative card vector '\(negCardKey)' must fail closed")
            verifiedNegativeCount += 1
        }

        // Negative 8..10 (P2-1): `/decide` ack stripped/flipped `preview_sandbox` & legacy v1 ack MUST fail closed!
        for negAckKey in [
            "stripped_preview_sandbox_decide_ack",
            "flipped_preview_sandbox_decide_ack",
            "legacy_v1_decide_ack_rejected",
        ] {
            let badAckBytes = try JSONSerialization.data(
                withJSONObject: try XCTUnwrap(negativeCases[negAckKey] as? [String: Any])
            )
            XCTAssertThrowsError(try {
                let decoded = try JSONDecoder().decode(MeshDecideAckEnvelope.self, from: badAckBytes)
                try decoded.verifyForCommit(
                    expectedApproval: cardV1,
                    requestedDecision: "once",
                    expectedDesktopPublicKeyHex: fixtureDesktopPk,
                    expectedDeviceId: fixtureDeviceId,
                    expectedHubId: fixtureHubId,
                    nowUnixMs: referenceNowMs
                )
            }(), "Negative decide-ack vector '\(negAckKey)' must fail closed")
            verifiedNegativeCount += 1
        }

        XCTAssertEqual(verifiedPositiveCount, 5, "All 5 positive golden conformance vectors MUST be verified")
        XCTAssertEqual(verifiedNegativeCount, 10, "All 10 negative golden conformance vectors MUST fail closed")

        // P2-1 direct Swift security tests: signed sandbox card/ack -> .previewSandboxRejected;
        // stripping/flipping/non-bool/legacy v1 -> .desktopSignatureInvalid (or DecodingError)!
        let sandboxCard = try MobilePendingApproval(
            approvalId: "appr_p2_1_sb",
            toolName: "file_edit",
            riskLabel: "[writes workspace]",
            summary: "Sandbox card",
            diffOrPreview: preview,
            payloadSha256: digest,
            biometricChallengeNonce: nonce,
            createdAtMs: commitTs - 5_000,
            expiresAtMs: commitTs + 120_000,
            toctouMode: "workspace_files",
            previewSandbox: true,
            isLocalPreview: false
        ).signedByDesktopHub(hubId: hubId, desktopPrivateKey: desktopKey, previewSandbox: true)
        XCTAssertThrowsError(
            try sandboxCard.verifyDesktopSignature(expectedDesktopPublicKeyHex: desktopPubHex, expectedHubId: hubId)
        ) { err in
            if case .previewSandboxRejected = (err as? MeshProtocolError) {} else {
                XCTFail("Expected .previewSandboxRejected for signed v2 sandbox card, got \(err)")
            }
        }

        let sbCardData = try JSONEncoder().encode(sandboxCard)
        var strippedSbCardObj = try XCTUnwrap(JSONSerialization.jsonObject(with: sbCardData) as? [String: Any])
        strippedSbCardObj.removeValue(forKey: "preview_sandbox")
        let strippedSbCard = try JSONDecoder().decode(
            MobilePendingApproval.self,
            from: JSONSerialization.data(withJSONObject: strippedSbCardObj)
        )
        XCTAssertThrowsError(
            try strippedSbCard.verifyDesktopSignature(expectedDesktopPublicKeyHex: desktopPubHex, expectedHubId: hubId)
        ) { err in
            if case .desktopSignatureInvalid = (err as? MeshProtocolError) {} else {
                XCTFail("Expected .desktopSignatureInvalid for stripped preview_sandbox card, got \(err)")
            }
        }

        var flippedSbCardObj = try XCTUnwrap(JSONSerialization.jsonObject(with: sbCardData) as? [String: Any])
        flippedSbCardObj["preview_sandbox"] = false
        flippedSbCardObj.removeValue(forKey: "card_transcript_sha256")
        let flippedSbCard = try JSONDecoder().decode(
            MobilePendingApproval.self,
            from: JSONSerialization.data(withJSONObject: flippedSbCardObj)
        )
        XCTAssertThrowsError(
            try flippedSbCard.verifyDesktopSignature(expectedDesktopPublicKeyHex: desktopPubHex, expectedHubId: hubId)
        ) { err in
            if case .desktopSignatureInvalid = (err as? MeshProtocolError) {} else {
                XCTFail("Expected .desktopSignatureInvalid for flipped preview_sandbox card, got \(err)")
            }
        }

        var nonBoolSbCardObj = try XCTUnwrap(JSONSerialization.jsonObject(with: sbCardData) as? [String: Any])
        nonBoolSbCardObj["preview_sandbox"] = "false"
        XCTAssertThrowsError(
            try JSONDecoder().decode(
                MobilePendingApproval.self,
                from: JSONSerialization.data(withJSONObject: nonBoolSbCardObj)
            )
        )

        let sandboxAck = try MeshDecideAckEnvelope(
            status: "decided",
            approvalId: approvalId,
            decision: "once",
            permissionAnswer: "once",
            payloadSha256: digest,
            toctouMode: "workspace_files",
            toctouVerified: true,
            workspaceToctouVerified: true,
            closureToctouVerified: false,
            biometricKeySignatureValid: true,
            hardwareAttestationVerified: true,
            biometricVerified: true,
            decidedAtUnixMs: commitTs,
            previewSandbox: true,
            cloudBytesSent: 0
        ).signedByDesktopHub(
            hubId: hubId,
            deviceId: deviceId,
            biometricChallengeNonce: nonce,
            serverCommitTimestampMs: commitTs,
            desktopPrivateKey: desktopKey,
            previewSandbox: true
        )
        XCTAssertThrowsError(
            try sandboxAck.verifyForCommit(
                expectedApproval: card,
                requestedDecision: "once",
                expectedDesktopPublicKeyHex: desktopPubHex,
                expectedDeviceId: deviceId,
                expectedHubId: hubId,
                nowUnixMs: commitTs
            )
        ) { err in
            if case .previewSandboxRejected = (err as? MeshProtocolError) {} else {
                XCTFail("Expected .previewSandboxRejected for signed v2 sandbox ack, got \(err)")
            }
        }

        let sbAckData = try JSONEncoder().encode(sandboxAck)
        var strippedSbAckObj = try XCTUnwrap(JSONSerialization.jsonObject(with: sbAckData) as? [String: Any])
        strippedSbAckObj.removeValue(forKey: "preview_sandbox")
        let strippedSbAck = try JSONDecoder().decode(
            MeshDecideAckEnvelope.self,
            from: JSONSerialization.data(withJSONObject: strippedSbAckObj)
        )
        XCTAssertThrowsError(
            try strippedSbAck.verifyForCommit(
                expectedApproval: card,
                requestedDecision: "once",
                expectedDesktopPublicKeyHex: desktopPubHex,
                expectedDeviceId: deviceId,
                expectedHubId: hubId,
                nowUnixMs: commitTs
            )
        ) { err in
            if case .desktopSignatureInvalid = (err as? MeshProtocolError) {} else {
                XCTFail("Expected .desktopSignatureInvalid for stripped preview_sandbox ack, got \(err)")
            }
        }

        var flippedSbAckObj = try XCTUnwrap(JSONSerialization.jsonObject(with: sbAckData) as? [String: Any])
        flippedSbAckObj["preview_sandbox"] = false
        flippedSbAckObj.removeValue(forKey: "ack_transcript_sha256")
        let flippedSbAck = try JSONDecoder().decode(
            MeshDecideAckEnvelope.self,
            from: JSONSerialization.data(withJSONObject: flippedSbAckObj)
        )
        XCTAssertThrowsError(
            try flippedSbAck.verifyForCommit(
                expectedApproval: card,
                requestedDecision: "once",
                expectedDesktopPublicKeyHex: desktopPubHex,
                expectedDeviceId: deviceId,
                expectedHubId: hubId,
                nowUnixMs: commitTs
            )
        ) { err in
            if case .desktopSignatureInvalid = (err as? MeshProtocolError) {} else {
                XCTFail("Expected .desktopSignatureInvalid for flipped preview_sandbox ack, got \(err)")
            }
        }
    }

    // MARK: - 10. v0.9.23 M4 + P1/P2 #5: LAN `https://` Pinned Self-Signed TLS, Loopback `http://`, `Info.plist` ATS & `deploy_iphone_x.sh` iOS 17.0

    func testV0923_M4_LanHttpsPinnedTlsLoopbackAllowanceInfoPlistAtsAndDeployScriptIos17() throws {
        let net = AirGapNetworkController(
            initiallyHardLocked: false,
            dnsResolver: { host in
                switch host {
                case "localhost":
                    return ["127.0.0.1"]
                case "spoofed-localhost.local":
                    return ["192.168.1.42"]
                default:
                    return ["192.168.1.42"]
                }
            }
        )

        // 1. Plain `http://` on non-loopback LAN IPs and `.local` / `.ts.net` MUST be rejected fail-closed!
        for rejectedHttp in [
            "http://192.168.1.42:7777/api/mesh/approvals",
            "http://10.0.0.12:8080/api/mesh/pair",
            "http://172.16.4.9:8080/api/mesh/approvals",
            "http://workstation.local:7777/api/mesh/approvals",
            "http://[fd12:3456:789a::1]:7777/api/mesh/approvals",
        ] {
            XCTAssertThrowsError(try net.resolveAndPinMeshUrl(URL(string: rejectedHttp)!)) { err in
                if case .insecureCleartextLanUrl = (err as? AirGapNetworkError) {} else {
                    XCTFail("Expected .insecureCleartextLanUrl for \(rejectedHttp), got \(err)")
                }
            }
        }

        // 2. `https://` on LAN and `http://` strictly on `127.0.0.1`, `::1`, `localhost` loopback succeed!
        let httpsIp = try net.resolveAndPinMeshUrl(URL(string: "https://192.168.1.42:8443/api/mesh/approvals")!)
        XCTAssertEqual(httpsIp.pinnedUrl.scheme, "https")
        XCTAssertEqual(httpsIp.resolvedIp, "192.168.1.42")

        let httpsMdns = try net.resolveAndPinMeshUrl(URL(string: "https://workstation.local:8443/api/mesh/approvals")!)
        XCTAssertEqual(httpsMdns.pinnedUrl.host, "workstation.local")
        XCTAssertEqual(httpsMdns.resolvedIp, "192.168.1.42")

        let loopV4 = try net.resolveAndPinMeshUrl(URL(string: "http://127.0.0.1:7777/api/mesh/approvals")!)
        XCTAssertEqual(loopV4.resolvedIp, "127.0.0.1")
        let loopV6 = try net.resolveAndPinMeshUrl(URL(string: "http://[::1]:7777/api/mesh/approvals")!)
        XCTAssertEqual(loopV6.resolvedIp, "::1")
        let loopLocalhost = try net.resolveAndPinMeshUrl(URL(string: "http://localhost:7777/api/mesh/approvals")!)
        XCTAssertEqual(loopLocalhost.resolvedIp, "127.0.0.1")

        // 3. Pinned self-signed X.509 certificate / SPKI SHA-256 (`PinnedLanTlsIdentity` / `&tls_fp=`) succeeds when pinned and rejects MITM!
        let desktopTlsCertDer = try Self.makeSelfSignedP256CertificateDer(commonName: "selfware-desktop-lan")
        let mitmTlsCertDer = try Self.makeSelfSignedP256CertificateDer(commonName: "evil-lan-mitm")
        let desktopSecCert = try XCTUnwrap(SecCertificateCreateWithData(nil, desktopTlsCertDer as CFData))
        let mitmSecCert = try XCTUnwrap(SecCertificateCreateWithData(nil, mitmTlsCertDer as CFData))

        let certPinHex = MeshHexCodec.sha256Hex(desktopTlsCertDer)
        let spkiDer = try XCTUnwrap(AirGapNetworkController.extractX509SubjectPublicKeyInfoDer(from: desktopTlsCertDer))
        let spkiPinHex = MeshHexCodec.sha256Hex(spkiDer)

        var desktopTrustOpt: SecTrust?
        XCTAssertEqual(
            SecTrustCreateWithCertificates([desktopSecCert] as CFArray, SecPolicyCreateBasicX509(), &desktopTrustOpt),
            errSecSuccess
        )
        let desktopTrust = try XCTUnwrap(desktopTrustOpt)

        // Unpinned self-signed LAN certificate MUST fail closed
        XCTAssertFalse(
            AirGapNetworkController.evaluatePinnedLanServerTrust(
                desktopTrust,
                expectedHost: "192.168.1.42",
                pinnedTlsSha256Hex: nil
            )
        )
        // Exact cert DER SHA-256 pin (`&tls_fp=`) succeeds
        XCTAssertTrue(
            AirGapNetworkController.evaluatePinnedLanServerTrust(
                desktopTrust,
                expectedHost: "192.168.1.42",
                pinnedTlsSha256Hex: certPinHex
            )
        )
        // Exact SPKI DER SHA-256 pin (`&tls_fp=`) succeeds
        XCTAssertTrue(
            AirGapNetworkController.evaluatePinnedLanServerTrust(
                desktopTrust,
                expectedHost: "192.168.1.42",
                pinnedTlsSha256Hex: spkiPinHex
            )
        )

        // MITM self-signed certificate against Desktop's `tls_fp` MUST fail closed!
        var mitmTrustOpt: SecTrust?
        XCTAssertEqual(
            SecTrustCreateWithCertificates([mitmSecCert] as CFArray, SecPolicyCreateBasicX509(), &mitmTrustOpt),
            errSecSuccess
        )
        let mitmTrust = try XCTUnwrap(mitmTrustOpt)
        XCTAssertFalse(
            AirGapNetworkController.evaluatePinnedLanServerTrust(
                mitmTrust,
                expectedHost: "192.168.1.42",
                pinnedTlsSha256Hex: certPinHex
            )
        )
        XCTAssertFalse(
            AirGapNetworkController.evaluatePinnedLanServerTrust(
                mitmTrust,
                expectedHost: "192.168.1.42",
                pinnedTlsSha256Hex: spkiPinHex
            )
        )

        // `&tls_fp=` extraction from pairing URI
        let sampleUri = "selfware://mesh/pair?v=1&ep=https%3A%2F%2F192.168.1.42%3A8443&pk=\(String(repeating: "ab", count: 32))&tls_fp=\(certPinHex)"
        XCTAssertEqual(MeshParsedPairingUri.extractTlsFingerprintFromUri(sampleUri), certPinHex)

        // 4. Verify `Info.plist` ATS `NSAllowsLocalNetworking == true` & `deploy_iphone_x.sh` iOS 17.0 deployment target
        let iosRoot = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
        let infoPlistURL = iosRoot.appendingPathComponent("SelfwareSubstrateApp/Info.plist")
        let plistData = try Data(contentsOf: infoPlistURL)
        let plistDict = try XCTUnwrap(
            PropertyListSerialization.propertyList(from: plistData, options: [], format: nil) as? [String: Any]
        )
        let atsDict = try XCTUnwrap(plistDict["NSAppTransportSecurity"] as? [String: Any])
        XCTAssertEqual(atsDict["NSAllowsLocalNetworking"] as? Bool, true)

        let deployScriptURL = iosRoot.appendingPathComponent("deploy_iphone_x.sh")
        let deployText = try String(contentsOf: deployScriptURL, encoding: .utf8)
        let targetLines = deployText
            .split(separator: "\n")
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { $0.contains("IPHONEOS_DEPLOYMENT_TARGET=") }
        XCTAssertFalse(targetLines.isEmpty)
        for line in targetLines {
            XCTAssertTrue(line.contains("IPHONEOS_DEPLOYMENT_TARGET=17.0"), "Unexpected deployment target line: \(line)")
        }
    }

    // MARK: - 11. v0.9.23 M6: `ffi_panic_caught` Distinct From `mutex_poisoned`

    func testV0923_M6_FfiPanicCaughtDistinctFromMutexPoisoned() {
        let panicByCode = #"{"ok":false,"error_code":"ffi_panic_caught","error":"internal panic caught at FFI boundary"}"#
        XCTAssertThrowsError(
            try SelfwareSubstrateClient.mapFfiErrorIfPresent(panicByCode, operation: "sw_mobile_probe_device_json")
        ) { err in
            XCTAssertEqual(
                err as? SelfwareCoreError,
                .ffiPanicCaught(operation: "sw_mobile_probe_device_json", detail: "internal panic caught at FFI boundary")
            )
            XCTAssertNotEqual(err as? SelfwareCoreError, .mutexPoisoned(operation: "sw_mobile_probe_device_json"))
        }

        let panicByErrorField = #"{"ok":false,"error":"ffi_panic_caught","detail":"slice index starts at 5 but ends at 2"}"#
        XCTAssertThrowsError(
            try SelfwareSubstrateClient.mapFfiErrorIfPresent(panicByErrorField, operation: "sw_mobile_record_network_outcome")
        ) { err in
            XCTAssertEqual(
                err as? SelfwareCoreError,
                .ffiPanicCaught(operation: "sw_mobile_record_network_outcome", detail: "slice index starts at 5 but ends at 2")
            )
        }

        let poisonedJson = #"{"ok":false,"error_code":"mutex_poisoned","error":"mutex_poisoned: runtime state lock poisoned"}"#
        XCTAssertThrowsError(
            try SelfwareSubstrateClient.mapFfiErrorIfPresent(poisonedJson, operation: "sw_mobile_privacy_ledger_json")
        ) { err in
            XCTAssertEqual(
                err as? SelfwareCoreError,
                .mutexPoisoned(operation: "sw_mobile_privacy_ledger_json")
            )
        }
    }

    // MARK: - Minimal ASN.1 DER Self-Signed P-256 X.509 v3 Certificate Builder for `PinnedLanTlsIdentity` Tests

    private static func derEncodeLength(_ length: Int) -> [UInt8] {
        if length < 0x80 {
            return [UInt8(length)]
        }
        var bytes: [UInt8] = []
        var rem = length
        while rem > 0 {
            bytes.insert(UInt8(rem & 0xFF), at: 0)
            rem >>= 8
        }
        return [0x80 | UInt8(bytes.count)] + bytes
    }

    private static func derTlv(tag: UInt8, content: [UInt8]) -> [UInt8] {
        [tag] + derEncodeLength(content.count) + content
    }

    private static func makeSelfSignedP256CertificateDer(commonName: String) throws -> Data {
        let key = P256.Signing.PrivateKey()
        let versionExplicit = derTlv(tag: 0xA0, content: [0x02, 0x01, 0x02]) // v3 (2)
        var serialRaw = [UInt8](repeating: 0, count: 16)
        for i in 0..<16 {
            serialRaw[i] = UInt8.random(in: 1...127)
        }
        let serialTlv = derTlv(tag: 0x02, content: serialRaw)
        // ecdsa-with-SHA256 OID 1.2.840.10045.4.3.2
        let sigAlgTlv: [UInt8] = [0x30, 0x0A, 0x06, 0x08, 0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x02]
        let cnBytes = Array(commonName.utf8)
        let cnAttrTypeAndVal = derTlv(
            tag: 0x30,
            content: [0x06, 0x03, 0x55, 0x04, 0x03] + derTlv(tag: 0x0C, content: cnBytes)
        )
        let nameTlv = derTlv(tag: 0x30, content: derTlv(tag: 0x31, content: cnAttrTypeAndVal))
        let notBefore = derTlv(tag: 0x17, content: Array("250101000000Z".utf8))
        let notAfter = derTlv(tag: 0x17, content: Array("350101000000Z".utf8))
        let validityTlv = derTlv(tag: 0x30, content: notBefore + notAfter)
        let spkiBytes = Array(key.publicKey.derRepresentation)

        let tbsBytes = derTlv(
            tag: 0x30,
            content: versionExplicit + serialTlv + sigAlgTlv + nameTlv + validityTlv + nameTlv + spkiBytes
        )
        let sigDer = Array(try key.signature(for: Data(tbsBytes)).derRepresentation)
        let sigBitString = derTlv(tag: 0x03, content: [0x00] + sigDer)
        let certBytes = derTlv(tag: 0x30, content: tbsBytes + sigAlgTlv + sigBitString)
        return Data(certBytes)
    }

    // MARK: - 11. v0.9.23 Task 1 (P0): iOS Platform-Unsupported OS-Socket Posture & Non-Deadlocking First-Breath Progression

    @MainActor
    func testIosOsSocketRequiredOnboardingQuestsArePlatformUnsupportedAndFailIfReachableWithoutRealMeasurement() throws {
        let fm = FileManager.default
        let root = fm.temporaryDirectory.appendingPathComponent("sw-task1-os-socket-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = root.appendingPathComponent("models", isDirectory: true)
        let vaultDir = root.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.test.task1.\(UUID().uuidString)",
            account: "vault-key"
        )
        defer {
            _ = keychain.deleteAllHardwareKeys()
            try? fm.removeItem(at: root)
        }

        let client = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .sovereignDeviceOnly,
            maxContext: 4096,
            kvPrecision: .q4_0
        )
        defer { client.destroy() }

        let ledger = try client.privacyLedger()
        XCTAssertEqual(ledger.osSocketPosture, "unmeasured", "iOS lacks per-UID kernel socket counters; posture MUST stay unmeasured")
        XCTAssertFalse(
            SovereignOsSocketEgressEvaluator.isStrictlyMeasuredZeroEgress(
                ledger: ledger,
                isNativeLedgerBacked: true
            ),
            "Real iOS client without OS-socket counter witness MUST NEVER report strictly measured zero egress"
        )
        XCTAssertTrue(
            SovereignOsSocketEgressEvaluator.isIosOsSocketMeasurementUnsupported(
                ledger: ledger,
                isNativeLedgerBacked: true
            )
        )

        // 1. `.sealYourBubble` MUST return `verified == false` and `platformUnsupported == true` (fail immediately if reachable without real measurement!)
        let sealBubbleStep = FirstBreathEvidenceEvaluator.verifyLiveStepEvidence(
            for: .sealYourBubble,
            client: client,
            airGapHardLock: true,
            isNativeLedgerBacked: true
        )
        XCTAssertFalse(
            sealBubbleStep.verified,
            "FATAL HONESTY VIOLATION: .sealYourBubble became verified without a real OS-socket measured_zero witness!"
        )
        XCTAssertFalse(sealBubbleStep.isCompleted)
        XCTAssertFalse(sealBubbleStep.isValid(for: .sealYourBubble))
        XCTAssertTrue(sealBubbleStep.platformUnsupported)
        XCTAssertEqual(sealBubbleStep.statusLabel, "UNSUPPORTED_PLATFORM")
        XCTAssertEqual(sealBubbleStep.evidenceKind, "unsupported_platform_os_socket")

        // 2. `.sealFirstCloudBubble` and `.resealZeroEgressBubble` MUST return `verified == false` and `platformUnsupported == true`
        for osSocketQuest in [UnlockQuestKind.sealFirstCloudBubble, UnlockQuestKind.resealZeroEgressBubble] {
            let receipt = FirstBreathEvidenceEvaluator.evaluateLiveQuestEvidence(
                for: osSocketQuest,
                client: client,
                airGapHardLock: true,
                isNativeLedgerBacked: true
            )
            XCTAssertFalse(
                receipt.verified,
                "FATAL HONESTY VIOLATION: \(osSocketQuest.wireId) became verified without a real OS-socket measured_zero witness!"
            )
            XCTAssertFalse(receipt.isCompleted)
            XCTAssertTrue(receipt.platformUnsupported)
            XCTAssertEqual(receipt.statusLabel, "UNSUPPORTED_PLATFORM")
            XCTAssertEqual(receipt.evidenceKind, "unsupported_platform_os_socket")
            XCTAssertFalse(
                FirstBreathEvidenceEvaluator.verifyLiveQuestEvidence(
                    for: osSocketQuest,
                    client: client,
                    airGapHardLock: true,
                    isNativeLedgerBacked: true
                )
            )
        }

        // 3. Footer badge surfaces `UNSUPPORTED-PLATFORM` with non-green `badgeLevel != .verified`
        let footerLocked = SubstrateAppCoordinator.resolvePrivacyFooterTelemetry(
            airGapHardLock: true,
            isNativeLedgerBacked: true,
            ledger: ledger,
            activeTransferCount: 0
        )
        XCTAssertTrue(footerLocked.badgeLabel.contains("UNSUPPORTED-PLATFORM"))
        XCTAssertNotEqual(footerLocked.badgeLevel, .verified)
        XCTAssertEqual(footerLocked.badgeLevel, .partial)
        XCTAssertTrue(
            footerLocked.detailText.contains("CORE GATE: 0 B · OS SOCKET: UNSUPPORTED_PLATFORM (iOS lacks per-UID kernel socket counters)")
        )

        let footerLan = SubstrateAppCoordinator.resolvePrivacyFooterTelemetry(
            airGapHardLock: false,
            isNativeLedgerBacked: true,
            ledger: ledger,
            activeTransferCount: 0
        )
        XCTAssertEqual(footerLan.badgeLabel, "LAN · UNSUPPORTED-PLATFORM (OS SOCKET)")
        XCTAssertNotEqual(footerLan.badgeLevel, .verified)

        // 4. First-Breath progression advances past `.sealYourBubble` (`unsupportedPlatform`) without deadlocking `.speakYourFirstApp` and `.stampYourFoxWaxSeal`, while keeping `zeroCloudBubbleSealed == false`!
        _ = try client.buildOrEditMicroApp(appId: "", voiceInstruction: "Build a calm reading timer") { _ in true }
        let speakStep = FirstBreathEvidenceEvaluator.verifyLiveStepEvidence(
            for: .speakYourFirstApp,
            client: client,
            airGapHardLock: true,
            isNativeLedgerBacked: true
        )
        XCTAssertTrue(speakStep.verified)
        XCTAssertFalse(speakStep.platformUnsupported)

        let sealPqStep = FirstBreathEvidenceEvaluator.verifyLiveStepEvidence(
            for: .stampYourFoxWaxSeal,
            client: client,
            airGapHardLock: true,
            isNativeLedgerBacked: true
        )
        XCTAssertTrue(sealPqStep.verified)
        XCTAssertFalse(sealPqStep.platformUnsupported)

        var flow = FirstBreathOnboardingState.initial
        flow = flow.completingCurrentStep(with: sealBubbleStep)
        XCTAssertEqual(flow.outcome(for: .sealYourBubble), .unsupportedPlatform)
        XCTAssertFalse(flow.isStepVerifiedCompleted(.sealYourBubble))
        XCTAssertTrue(flow.isStepPlatformUnsupported(.sealYourBubble))
        XCTAssertEqual(flow.activeStep, .speakYourFirstApp, "Unsupported-platform step 1 MUST NOT deadlock step 2!")

        flow = flow.completingCurrentStep(with: speakStep)
        XCTAssertTrue(flow.isStepVerifiedCompleted(.speakYourFirstApp))
        XCTAssertEqual(flow.activeStep, .stampYourFoxWaxSeal)

        flow = flow.completingCurrentStep(with: sealPqStep)
        XCTAssertTrue(flow.isStepVerifiedCompleted(.stampYourFoxWaxSeal))
        XCTAssertTrue(flow.isFlowFinished)
        XCTAssertEqual(flow.completedCount, 2)
        XCTAssertEqual(flow.unsupportedCount, 1)

        let projected = flow.applying(to: SovereigntyMilestones())
        XCTAssertFalse(projected.zeroCloudBubbleSealed, "Platform-unsupported OS-socket step MUST NEVER fabricate zeroCloudBubbleSealed!")
        XCTAssertTrue(projected.firstMicroAppSpoken)
        XCTAssertTrue(projected.pqIdentitySealed)
    }

    // MARK: - 12. v0.9.23 Task 5 (P1/P2): Explicit `airGapHardLock: false` Cannot Obtain Verified AIR-GAP Evidence

    @MainActor
    func testEvaluatorsAndViewsWithAirGapHardLockFalseCannotObtainVerifiedAirGapEvidence() throws {
        let fm = FileManager.default
        let root = fm.temporaryDirectory.appendingPathComponent("sw-task5-hardlock-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = root.appendingPathComponent("models", isDirectory: true)
        let vaultDir = root.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.test.task5.\(UUID().uuidString)",
            account: "vault-key"
        )
        defer {
            _ = keychain.deleteAllHardwareKeys()
            try? fm.removeItem(at: root)
        }

        let client = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .sovereignDeviceOnly,
            maxContext: 4096,
            kvPrecision: .q4_0
        )
        defer { client.destroy() }

        // 1. Onboarding evaluator & sheet with `airGapHardLock: false` MUST NOT obtain verified AIR-GAP / 0 B bubble evidence, even if OS socket override is `measured_zero`!
        let stepUnlocked = FirstBreathEvidenceEvaluator.verifyLiveStepEvidence(
            for: .sealYourBubble,
            client: client,
            airGapHardLock: false,
            isNativeLedgerBacked: true,
            osSocketPostureOverride: "measured_zero",
            txAccountingBasisOverride: "measured",
            ledgerDegradedOverride: false
        )
        XCTAssertFalse(stepUnlocked.verified)
        XCTAssertFalse(stepUnlocked.isValid(for: .sealYourBubble))
        XCTAssertFalse(
            FirstBreathEvidenceEvaluator.verifyLiveQuestEvidence(
                for: .sealFirstCloudBubble,
                client: client,
                airGapHardLock: false,
                isNativeLedgerBacked: true,
                osSocketPostureOverride: "measured_zero",
                txAccountingBasisOverride: "measured",
                ledgerDegradedOverride: false
            )
        )
        let onboardingSheetUnlocked = SovereignSingularityJourneySheet(
            initialPreset: .freshAwakenedGuest,
            client: client,
            airGapHardLock: false,
            isNativeLedgerBacked: true
        )
        XCTAssertFalse(onboardingSheetUnlocked.airGapHardLock)
        XCTAssertFalse(onboardingSheetUnlocked.verifyQuestReceipt(.sealFirstCloudBubble))

        // 2. HealthDiagnosticsView & ViewModel with `airGapHardLock: false` MUST NOT obtain `"AIR-GAP"` or `.verified` badge
        let measuredLedger = PrivacyLedger(
            privacyMode: .sovereignDeviceOnly,
            airGapLocked: true,
            cloudBytesSent: 0,
            lanBytesSent: 0,
            cloudBytesMeasured: true,
            lanBytesMeasured: true,
            securityStatus: .measured,
            activeModels: [],
            txAccountingBasis: "measured",
            osSocketPosture: "measured_zero",
            ledgerDegraded: false
        )
        let healthVm = HealthDiagnosticsViewModel(client: client)
        healthVm.setPrivacyLedgerForTesting(
            measuredLedger,
            osSocketPosture: "measured_zero",
            txAccountingBasis: "measured",
            ledgerDegraded: false
        )
        let unlockedHealthBadge = healthVm.resolveHeaderEgressBadge(airGapHardLock: false)
        XCTAssertNotEqual(unlockedHealthBadge.level, .verified)
        XCTAssertFalse(unlockedHealthBadge.label.contains("AIR-GAP"))
        let unlockedHealthView = HealthDiagnosticsView(client: client, airGapHardLock: false)
        XCTAssertFalse(unlockedHealthView.airGapHardLock)

        // 3. EndpointEnablementStudioViewModel / Sheet / State & InvisibleForcesAndCoachView with `airGapHardLock: false`
        let endpointVmUnlocked = EndpointEnablementStudioViewModel(airGapHardLock: false)
        XCTAssertFalse(endpointVmUnlocked.state.airGapLocked)
        XCTAssertFalse(endpointVmUnlocked.state.postureBadgeLabel.contains("AIR-GAP"))
        let endpointSheetUnlocked = EndpointEnablementStudioSheet(airGapHardLock: false)
        let endpointRenderer = ImageRenderer(content: endpointSheetUnlocked.frame(width: 375, height: 640))
        XCTAssertNotNil(endpointRenderer.cgImage)

        let coachUnlocked = InvisibleForcesAndCoachView(client: nil, airGapHardLock: false)
        XCTAssertFalse(coachUnlocked.airGapHardLock)
        let unlockedPay = InvisibleForcesDeviceConditionsBridge.evaluateAirGappedPaymentIntent(
            amountCents: 1200,
            currency: "USD",
            merchantLabel: "Local Cafe",
            airGapLocked: false
        )
        XCTAssertFalse(unlockedPay.remoteSettlementBlocked)
        XCTAssertNotEqual(unlockedPay.refusalCode, "AIRGAP_PAYMENT_INTENT_LOCAL_ONLY")
    }
}
