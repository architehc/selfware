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
            privacyMode: .sovereignDeviceOnly,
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
            toctouMode: "git_tree_sha256",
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

        let signedDenyAck = try MeshDecideAckEnvelope(
            status: "decided",
            approvalId: signedCard.approvalId,
            decision: "reject",
            permissionAnswer: "deny",
            payloadSha256: payloadSha,
            toctouVerified: true,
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
        let lanUrl = URL(string: "http://192.168.1.42:7777/api/mesh/approvals")!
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

        // B. Mobile P1 #5: HealthDiagnosticsViewModel.hasMeasuredEgressReceipt checks real `txAccountingBasis == "measured"`
        let unmeasuredHealthVm = HealthDiagnosticsViewModel(
            client: client,
            privacyLedgerProvider: {
                PrivacyLedger(
                    privacyMode: .sovereignDeviceOnly,
                    airGapLocked: true,
                    cloudBytesSent: 0,
                    lanBytesSent: 0,
                    activeModels: [],
                    txAccountingBasis: "estimated"
                )
            }
        )
        unmeasuredHealthVm.refreshCapabilityAndRecords()
        XCTAssertNotNil(unmeasuredHealthVm.capability, "capability is loaded")
        XCTAssertFalse(
            unmeasuredHealthVm.hasMeasuredEgressReceipt,
            "capability != nil with estimated txAccountingBasis MUST remain UNMEASURED (false)"
        )

        let measuredHealthVm = HealthDiagnosticsViewModel(client: client)
        measuredHealthVm.refreshCapabilityAndRecords()
        XCTAssertTrue(measuredHealthVm.hasMeasuredEgressReceipt)
        measuredHealthVm.cryptographicPanicWipe()
        XCTAssertTrue(
            SelfwareVoiceOverAnnouncer.recentAnnouncementsSnapshot().contains {
                $0.lowercased().contains("panic wipe")
            }
        )

        // C. Mobile P1 #6: Every one of the 14 `UnlockQuestKind` cases fails closed when unperformed (`probeDevice() != nil` never unlocks!)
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
        // Even with `isNativeLedgerBacked: true` & `airGapHardLock: true` on an empty vault, all 12 non-bubble quests fail closed:
        for kind in UnlockQuestKind.allCases where kind != .sealFirstCloudBubble && kind != .resealZeroEgressBubble {
            XCTAssertFalse(
                FirstBreathEvidenceEvaluator.verifyLiveQuestEvidence(
                    for: kind,
                    client: client,
                    airGapHardLock: true,
                    isNativeLedgerBacked: true
                ),
                "Quest '\(kind.rawValue)' MUST fail closed until its specific domain receipt exists"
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

        // 3) Switching ledger KV precision to `.q4_0` via FFI + live HTTP 200 -> verified READY!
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
}
