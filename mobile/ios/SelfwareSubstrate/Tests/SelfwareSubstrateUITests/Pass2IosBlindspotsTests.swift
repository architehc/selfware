import CryptoKit
import Foundation
@testable import SelfwareCoreBridge
@testable import SelfwareSubstrateUI
import SwiftUI
import XCTest

// MARK: - Pass-2 Track B: iOS Shell Real Cancel, Core Op-Gen Fencing, Transactional Privacy, Calm 3-Door, Off-Main I/O & Review-B Honesty Suite

final class Pass2IosBlindspotsTests: XCTestCase {

    // MARK: - Reusable Pass-2 Deterministic Mock Substrate Client

    private final class Pass2MockSubstrateClient: @unchecked Sendable, SelfwareSubstrateManaging {
        var vaultKeyBackedByKeychain: Bool { true }
        var vaultKeyProvenance: KeyOriginProvenance { .keychainSoftware }
        var runtimeOpGen: UInt64 = 1
        var currentRuntimeOpGeneration: UInt64 { runtimeOpGen }

        var nextReservedOpId: UInt64 = 400
        var cancelledOperationIds: [UInt64] = []
        var shouldFailSetPrivacyMode: Bool = false
        var shouldFailListMicroApps: Bool = false
        var activePrivacyMode: PrivacyMode = .sovereignDeviceOnly
        var recordedNetworkOutcomes: [NetworkSocketOutcome] = []
        var airlockSanitizeCallCount: Int = 0
        var airlockShouldBlock: Bool = false
        var coachPendingProposal: CoachPendingProposal?
        var coachPills: [CoachNextActionPill] = []
        var approvedProposalIds: [String] = []
        var dismissedPillIds: [String] = []

        var storedAppsById: [String: MicroAppBundle] = [:]
        var appHistoryById: [String: [MicroAppBundle]] = [:]

        func reserveNativeOperation(kind: String) -> ReservedOperationReceipt {
            nextReservedOpId += 1
            return ReservedOperationReceipt(
                opId: nextReservedOpId,
                opGeneration: runtimeOpGen,
                kind: kind,
                isNativeReserved: true
            )
        }

        func fetchCoachStripState() -> CoachStripStateSnapshot? {
            CoachStripStateSnapshot(
                status: coachPendingProposal != nil ? "authorization_pending" : "ready",
                pills: coachPills,
                pendingProposal: coachPendingProposal
            )
        }

        func approveCoachProposal(proposalId: String) throws -> Bool {
            approvedProposalIds.append(proposalId)
            coachPendingProposal = nil
            return true
        }

        func dismissCoachNextAction(actionId: String) -> Bool {
            dismissedPillIds.append(actionId)
            coachPills.removeAll { $0.id == actionId }
            return true
        }

        func probeDevice() throws -> DeviceProbeReport {
            DeviceProbeReport(
                totalRamBytes: 8_589_934_592,
                availableRamBytes: 4_294_967_296,
                jetsamTier: "pro",
                recommendedKvPrecision: .rotatedQ4_0,
                recommendedMaxContext: 4096,
                gpuBackend: "Metal"
            )
        }

        func loadModels(modelsDir: URL) throws -> LoadedModelsReport {
            LoadedModelsReport(
                ok: true,
                modelsDir: modelsDir.path,
                routerReady: true,
                builderReady: true,
                backend: "Metal"
            )
        }

        func voiceCommand(
            transcript: String,
            activeAppId: String?,
            onToken: ((String) -> Void)?
        ) throws -> VoiceCommandResult {
            VoiceCommandResult(
                ok: true,
                inferenceMode: .offlineDeterministic,
                toolName: "build_app",
                spokenReply: "Updated micro-app locally."
            )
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
                renderedState: RenderedAppState(appId: appId, version: 1)
            )
        }

        func dispatchFencedWidgetAction(
            appId: String,
            expectedVersion: Int,
            opGeneration: UInt64,
            actionId: String,
            inputs: [String: JsonValue],
            searchQuery: String?,
            activeTab: String?,
            widgetKind: String?
        ) throws -> ActionDispatchResult {
            guard opGeneration == runtimeOpGen else {
                throw SelfwareCoreError.backendError("stale op_generation")
            }
            return ActionDispatchResult(
                ok: true,
                appId: appId,
                actionId: actionId,
                renderedState: RenderedAppState(appId: appId, version: expectedVersion + 1)
            )
        }

        func routeVoiceIntent(transcript: String) throws -> VoiceIntentResult {
            VoiceIntentResult(
                intent: "build_or_edit",
                targetAppId: nil,
                spokenReply: "Ready",
                confidence: 1.0,
                routedByModel: "deterministic"
            )
        }

        func buildOrEditMicroApp(
            appId: String,
            voiceInstruction: String,
            onToken: @escaping (String) -> Bool
        ) throws -> MicroAppBundle {
            _ = onToken("sculpting")
            let existing = storedAppsById[appId]
            if let existing {
                var stack = appHistoryById[appId] ?? []
                stack.append(existing)
                appHistoryById[appId] = stack
            }
            let nextVer = (existing?.version ?? 0) + 1
            let bundle = MicroAppBundle(
                appId: appId,
                name: nextVer == 1 ? "Calm Focus Starter" : "Calm Focus + Gratitude",
                version: nextVer,
                summary: voiceInstruction,
                ui: UiNode(id: "root_\(nextVer)", kind: .card, title: voiceInstruction),
                state: ["step": "\(nextVer)"],
                previousVersions: nextVer > 1 ? Array(1..<(nextVer)) : [],
                renderedState: RenderedAppState(appId: appId, version: nextVer)
            )
            storedAppsById[appId] = bundle
            return bundle
        }

        func cancelOperation(_ operationId: UInt64) -> Int32 {
            cancelledOperationIds.append(operationId)
            runtimeOpGen += 1
            return 0
        }

        func listMicroApps() throws -> [MicroAppBundle] {
            if shouldFailListMicroApps {
                throw SelfwareCoreError.decodingFailed(
                    operation: "sw_mobile_list_micro_apps_json",
                    detail: "Simulated corrupt micro-app list JSON"
                )
            }
            return storedAppsById.values.sorted { $0.appId < $1.appId }
        }

        func getMicroApp(appId: String) throws -> MicroAppBundle {
            guard let found = storedAppsById[appId] else {
                throw SelfwareCoreError.backendError("App not found: \(appId)")
            }
            return found
        }

        func rollbackMicroApp(appId: String) throws -> MicroAppBundle {
            guard var stack = appHistoryById[appId], let previous = stack.popLast() else {
                throw SelfwareCoreError.backendError("No rollback snapshot for \(appId)")
            }
            appHistoryById[appId] = stack
            storedAppsById[appId] = previous
            runtimeOpGen += 1
            return previous
        }

        func setPrivacyMode(_ mode: PrivacyMode) throws -> PrivacyLedger {
            if shouldFailSetPrivacyMode {
                throw SelfwareCoreError.backendError("Simulated native privacy transition failure")
            }
            activePrivacyMode = mode
            return try privacyLedger()
        }

        func privacyLedger() throws -> PrivacyLedger {
            let wanTx = recordedNetworkOutcomes
                .filter { !$0.blocked && $0.url.hasPrefix("https://") && !$0.url.contains("127.0.0.1") && !$0.url.contains("192.168.") }
                .reduce(UInt64(0)) { $0 + $1.txBytes }
            return PrivacyLedger(
                privacyMode: activePrivacyMode,
                airGapLocked: activePrivacyMode == .sovereignDeviceOnly,
                cloudBytesSent: wanTx,
                lanBytesSent: 0,
                activeModels: []
            )
        }

        func airlockSanitizeOutboundShare(_ request: AirlockShareRequest) throws -> AirlockShareReport {
            airlockSanitizeCallCount += 1
            return AirlockShareReport(
                sanitizedText: request.text,
                blocked: airlockShouldBlock
            )
        }

        func jepaSuggestNextSteps(transcript: String, activeAppId: String?, topK: UInt32) throws -> JepaPredictionReport {
            JepaPredictionReport()
        }

        func pairLanNode(
            pairingUri: String,
            deviceId: String,
            deviceName: String,
            platform: String,
            timestampMs: UInt64,
            hardwareEnrollment: BiometricHardwareEnrollment
        ) throws -> MeshPairHandshakeBundle {
            throw SelfwareCoreError.backendError("unused")
        }

        func signMeshPollHeaders(endpoint: String, deviceId: String, timestampMs: UInt64) throws -> MeshSignedPollHeaders {
            throw SelfwareCoreError.backendError("unused")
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
            throw SelfwareCoreError.backendError("unused")
        }

        func recordNetworkOutcome(_ outcome: NetworkSocketOutcome) throws -> PrivacyLedger? {
            recordedNetworkOutcomes.append(outcome)
            return try privacyLedger()
        }

        func onLifecycleEvent(_ event: MobileLifecycleEvent, thermalLevel: MobileThermalLevel) {}
    }

    // MARK: - 1. P0 #1: NativeOperationController Pre-Start OpId, Cancelling Phase, Zero Post-Cancel Mutation & AX5 Cancel Button

    @MainActor
    func testP0_1_NativeOperationControllerReservesPreStartOpIdCancelsSpeechAndNativeAndScalesToAccessibility5() throws {
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-p2-p01-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let client = Pass2MockSubstrateClient()
        let coordinator = SubstrateAppCoordinator(
            client: client,
            modelsDirectory: tempDir.appendingPathComponent("models", isDirectory: true),
            vaultDirectory: tempDir.appendingPathComponent("vault", isDirectory: true),
            airGapController: AirGapNetworkController(initiallyHardLocked: true)
        )

        var announcements: [String] = []
        coordinator.operationController.onVoiceOverAnnouncement = { msg in
            announcements.append(msg)
        }

        // 1. Reserve operation BEFORE native generation starts -> activeOpId exposed immediately!
        let reserved = coordinator.operationController.beginOperation(
            kind: .voiceCommand,
            client: client
        )
        XCTAssertEqual(reserved.opId, 401)
        XCTAssertEqual(coordinator.operationController.activeOpId, 401)
        XCTAssertEqual(coordinator.operationController.phase, .running(opId: 401, kind: "voice_command"))

        // 2. Tap real Cancel -> cancels speech AND native client.cancelOperation(401), transitioning immediately to .cancelling(opId: 401)
        _ = coordinator.cancelActiveOperation()
        XCTAssertEqual(client.cancelledOperationIds, [401])
        XCTAssertEqual(coordinator.operationController.phase, .cancelling(opId: 401))
        XCTAssertEqual(coordinator.operationController.phase.statusBannerText, "Cancelling… (op #401)")
        XCTAssertTrue(announcements.contains(where: { $0.contains("Cancelling") && $0.contains("401") }))

        // 3. Background completion receipt for cancelled opId is fenced (`confirmCompleted` returns false!) and confirms terminal cancelled receipt (`vaultUnmodified == true`)
        let staleCompletionAccepted = coordinator.operationController.confirmCompleted(
            receipt: NativeOperationCompletionReceipt(
                opId: 401,
                kind: "voice_command",
                opGeneration: 1,
                appId: "should_not_commit",
                appVersion: 2,
                summary: "Stale post-cancel result"
            )
        )
        XCTAssertFalse(staleCompletionAccepted, "Cancelled op #401 MUST NOT be allowed to commit completion!")

        coordinator.operationController.confirmCancelled(opId: 401, vaultUnmodified: true)
        XCTAssertEqual(coordinator.operationController.phase, .cancelled(opId: 401, vaultUnmodified: true))
        XCTAssertNil(coordinator.operationController.activeOpId)
        XCTAssertTrue(coordinator.apps.isEmpty, "Zero post-cancel vault/UI state mutation allowed")

        // 4. Verify SovereignFlowyLoadingView and its real Cancel button render without clamping at DynamicTypeSize.accessibility5!
        var cancelInvoked = false
        for dynSize in [DynamicTypeSize.xxxLarge, .accessibility3, .accessibility5] {
            let waitingView = SovereignFlowyLoadingView(
                context: SovereignWaitingContext(
                    style: .auroraSilkRibbon,
                    phaseTitle: "Cancelling… (op #401)",
                    subtitle: "Waiting for background native task to confirm vault unmodified.",
                    zeroEgressVerified: coordinator.isZeroEgressVerified,
                    isCancellable: true
                ),
                onCancel: { cancelInvoked = true }
            )
            .environment(\.dynamicTypeSize, dynSize)
            .frame(width: 375, height: 640)

            let renderer = ImageRenderer(content: waitingView)
            renderer.scale = 2.0
            XCTAssertNotNil(renderer.cgImage, "SovereignFlowyLoadingView must render at \(dynSize)")
        }
        XCTAssertFalse(cancelInvoked)
    }

    // MARK: - 2. P0 #3: Empty Production Approvals, Dual Disk Persistence in Studio, Receipt-Gated First-Breath & Unmeasured Thermals

    @MainActor
    func testP0_3_EmptyProductionPendingApprovalsReceiptGatedOnboardingStudioDualPersistenceAndUnmeasuredThermals() throws {
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-p2-p03-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let client = Pass2MockSubstrateClient()
        let coordinator = SubstrateAppCoordinator(
            client: client,
            modelsDirectory: tempDir.appendingPathComponent("models", isDirectory: true),
            vaultDirectory: tempDir.appendingPathComponent("vault", isDirectory: true),
            airGapController: AirGapNetworkController(initiallyHardLocked: true)
        )

        // 1. Production livePendingApprovals MUST start [] (empty, unpaired, unmeasured)
        XCTAssertTrue(coordinator.controlPlane.livePendingApprovals.isEmpty)
        XCTAssertNil(coordinator.controlPlane.pairedEndpoint)

        // 2. Unmeasured thermal defaults (never "nominal" before sampling!)
        let defaultCompatMetrics = DeviceCompatibilityMetrics(
            platform: "ios",
            totalRamMb: 8192,
            availableRamMb: 4096,
            freeStorageMb: 32768,
            medgemmaResidencyTier: "8gb_single"
        )
        XCTAssertEqual(defaultCompatMetrics.thermalState, "Unmeasured")
        XCTAssertFalse(DeviceConditionSnapshot.initial.batteryThermal.isThermalMeasured)
        XCTAssertTrue(DeviceConditionSnapshot.initial.batteryThermal.formattedSummary.contains("Thermal: Unmeasured"))

        // 3. EndpointEnablementStudio `registerTomlProfile` persists BOTH selfware.toml AND rollback receipt JSON to disk
        let tomlURL = tempDir.appendingPathComponent("endpoints/selfware.toml", isDirectory: false)
        let receiptURL = tempDir.appendingPathComponent("endpoints/receipts/swcfg_undo_0001.rollback.json", isDirectory: false)
        var studioState = EndpointEnablementStudioState(airGapLocked: true, jetsamBudgetMb: 2_400, isPreviewSandbox: false)
        studioState = EndpointEnablementEvaluator.registerTomlProfile(
            studioState,
            destinationTomlURL: tomlURL,
            destinationRollbackReceiptURL: receiptURL
        )
        XCTAssertTrue(FileManager.default.fileExists(atPath: tomlURL.path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: receiptURL.path))
        XCTAssertEqual(studioState.routing.persistedTomlFilePath, tomlURL.path)
        XCTAssertEqual(studioState.routing.persistedRollbackReceiptPath, receiptURL.path)
        XCTAssertEqual(studioState.routing.lastUndoToken, "swcfg_undo_0001")

        // 4. First-Breath Onboarding refuses to advance without real receipts in production, and advances ONLY when backed by valid receipts!
        var onboarding = FirstBreathOnboardingState.initial
        XCTAssertFalse(onboarding.isPreviewSandbox)

        // Attempt Step 1 without receipts -> blocked!
        onboarding = onboarding.completingCurrentStep()
        XCTAssertEqual(onboarding.completedCount, 0)
        XCTAssertEqual(onboarding.activeStep, .sealYourBubble)

        // Supply valid PrivacyReceipt + ModelReadinessReceipt -> Step 1 advances!
        let step1Receipts = FirstBreathVerificationReceipts(
            privacyReceipt: PrivacyReceipt(
                mode: PrivacyMode.sovereignDeviceOnly.displayName,
                airGapHardLocked: true,
                transferPolicyHardLocked: true,
                measuredAppCloudBytes: 0
            ),
            modelReadinessReceipt: ModelReadinessReceipt(
                posture: "deterministic_offline",
                deterministicEngineReady: true
            )
        )
        onboarding = onboarding.completingCurrentStep(with: step1Receipts)
        XCTAssertEqual(onboarding.outcome(for: .sealYourBubble), .completed)
        XCTAssertEqual(onboarding.activeStep, .speakYourFirstApp)

        // Attempt Step 2 without EncryptedVault receipt -> blocked!
        onboarding = onboarding.completingCurrentStep()
        XCTAssertEqual(onboarding.outcome(for: .speakYourFirstApp), .pending)

        // Supply real EncryptedVault starter app receipt + VerifiedUndoRollbackReceipt via coordinator!
        let starter = try coordinator.continueOfflineFirstLaunchAndCreateStarterApp()
        let encodedApp = try JSONEncoder().encode(try client.getMicroApp(appId: starter.appId))
        let appDigest = SHA256.hash(data: encodedApp).map { String(format: "%02x", $0) }.joined()
        onboarding = onboarding.completingCurrentStep(
            with: FirstBreathVerificationReceipts(
                starterAppReceipt: PersistedStarterAppReceipt(
                    appId: starter.appId,
                    version: starter.persistedVersion,
                    encryptedVaultRecordExists: starter.vaultPersisted,
                    ciphertextSha256: appDigest
                )
            )
        )
        XCTAssertEqual(onboarding.outcome(for: .speakYourFirstApp), .completed)
        XCTAssertEqual(onboarding.activeStep, .stampYourFoxWaxSeal)

        let undo = try coordinator.executeFirstLaunchStarterUndoDemo()
        let restored = try client.getMicroApp(appId: undo.appId)
        onboarding = onboarding.completingCurrentStep(
            with: FirstBreathVerificationReceipts(
                undoRollbackReceipt: VerifiedUndoRollbackReceipt(
                    appId: undo.appId,
                    fromVersion: undo.fromVersion,
                    restoredVersion: undo.restoredVersion,
                    postRollbackTitle: restored.name,
                    expectedOriginalTitle: "Calm Focus Starter"
                )
            )
        )
        XCTAssertTrue(onboarding.isFlowFinished)
        XCTAssertEqual(onboarding.completedCount, 3)
    }

    // MARK: - 3. P0 #4: Transactional Privacy Intent (LAN Never Unlocks Public Downloads + 4-Way Atomic Rollback) & Delayed Mic Permission Race

    @MainActor
    func testP0_4_TransactionalPrivacyIntentNeverGrantsPublicDownloadsOnLanUnlockAndRollsBackAtomically() {
        let policy = AirGapTransferPolicyController()
        let netController = AirGapNetworkController(initiallyHardLocked: true)
        var uiHardLock = true
        var uiLanPairing = false

        // 1. Enabling Private LAN ONLY must NEVER silently unlock public HuggingFace model downloads!
        let lanOk = PrivacyLedgerView.applyTransactionalPrivacyIntent(
            .enablePrivateLanOnly(alsoAllowPinnedDownloads: false),
            airGapHardLock: &uiHardLock,
            sovereignLanPairingEnabled: &uiLanPairing,
            transferPolicy: policy,
            networkController: netController
        ) { intent in
            XCTAssertEqual(intent.targetPrivacyMode, .allowPrivateLanPairing)
            return true
        }
        XCTAssertTrue(lanOk)
        XCTAssertFalse(uiHardLock)
        XCTAssertTrue(uiLanPairing)
        XCTAssertFalse(policy.airGapHardLocked)
        XCTAssertTrue(policy.lanControlExplicitlyUnlocked)
        XCTAssertFalse(
            policy.downloadWindowExplicitlyUnlocked,
            "Enabling Private LAN Pairing MUST NOT grant public model-download permission!"
        )
        XCTAssertFalse(
            policy.canAuthorize(
                purpose: .verifiedModelDownload,
                url: URL(string: "https://huggingface.co/unsloth/gemma/resolve/main/model.gguf")!
            ),
            "Pinned public download must remain denied when only Private LAN Pairing was enabled!"
        )

        // 2. Engaging Air-Gap Hard Lock seals all 4 layers atomically
        let lockOk = PrivacyLedgerView.applyTransactionalPrivacyIntent(
            .engageAirGapHardLock,
            airGapHardLock: &uiHardLock,
            sovereignLanPairingEnabled: &uiLanPairing,
            transferPolicy: policy,
            networkController: netController
        ) { _ in true }
        XCTAssertTrue(lockOk)
        XCTAssertTrue(uiHardLock)
        XCTAssertFalse(uiLanPairing)
        XCTAssertTrue(policy.airGapHardLocked)
        XCTAssertTrue(netController.isHardLocked)

        // 3. Simulated native failure during unlock MUST roll back all 4 layers back to Hard-Locked!
        let failedUnlock = PrivacyLedgerView.applyTransactionalPrivacyIntent(
            .enableLanAndDownloadWindow,
            airGapHardLock: &uiHardLock,
            sovereignLanPairingEnabled: &uiLanPairing,
            transferPolicy: policy,
            networkController: netController
        ) { _ in false }
        XCTAssertFalse(failedUnlock)
        XCTAssertTrue(uiHardLock, "UI airGapHardLock must roll back to true on native failure")
        XCTAssertFalse(uiLanPairing, "UI sovereignLanPairingEnabled must roll back to false on native failure")
        XCTAssertTrue(policy.airGapHardLocked, "AirGapTransferPolicyController must roll back to hard-locked")
        XCTAssertFalse(policy.downloadWindowExplicitlyUnlocked)
        XCTAssertTrue(netController.isHardLocked, "AirGapNetworkController must roll back to hard-locked")

        // 4. OS-wide kernel socket traffic on iOS is honestly labeled "UNMEASURED (No iOS UID API)"
        XCTAssertEqual(PrivacyLedgerView.osKernelSocketTrafficLabel, "UNMEASURED (No iOS UID API)")
    }

    @MainActor
    func testP0_4_DelayedMicrophonePermissionCallbackNeverStartsCaptureAfterCancelOrBackground() async {
        // A. Test VoiceGuideEngine delayed permission grant after cancel()
        let engineCancel = VoiceGuideEngine()
        engineCancel.skipHardwareAudioEngineStartForTesting = true
        var resumeCancelGrant: CheckedContinuation<Bool, Never>?
        engineCancel.permissionProvider = {
            await withCheckedContinuation { cont in
                resumeCancelGrant = cont
            }
        }

        engineCancel.startListening(mode: .pushToTalk)
        // Yield once so permissionTask enters permissionProvider
        await Task.yield()
        try? await Task.sleep(nanoseconds: 20_000_000)
        XCTAssertEqual(engineCancel.state, .requestingPermission)

        // User cancels while the OS permission dialog is still open!
        engineCancel.cancel()
        XCTAssertEqual(engineCancel.state, .idle)

        // OS permission callback resolves `true` AFTER cancel()
        resumeCancelGrant?.resume(returning: true)
        try? await Task.sleep(nanoseconds: 30_000_000)
        XCTAssertEqual(
            engineCancel.didStartAudioCaptureCountForTesting,
            0,
            "Delayed mic permission grant after cancel() MUST NEVER start audio capture!"
        )
        XCTAssertEqual(engineCancel.state, .idle)

        // B. Test VoiceGuideEngine delayed permission grant after app backgrounding
        let engineBg = VoiceGuideEngine()
        engineBg.skipHardwareAudioEngineStartForTesting = true
        var resumeBgGrant: CheckedContinuation<Bool, Never>?
        engineBg.permissionProvider = {
            await withCheckedContinuation { cont in
                resumeBgGrant = cont
            }
        }

        engineBg.startListening(mode: .pushToTalk)
        await Task.yield()
        try? await Task.sleep(nanoseconds: 20_000_000)
        XCTAssertEqual(engineBg.state, .requestingPermission)

        // App enters background while OS permission dialog is open!
        engineBg.handleAppDidEnterBackground()
        XCTAssertFalse(engineBg.isAppInForeground)
        resumeBgGrant?.resume(returning: true)
        try? await Task.sleep(nanoseconds: 30_000_000)
        XCTAssertEqual(
            engineBg.didStartAudioCaptureCountForTesting,
            0,
            "Delayed mic permission grant after backgrounding MUST NEVER start audio capture!"
        )

        // C. Rule-5 sibling sweep: AppleOfflineSpeechService delayed permission grant after cancel()
        let offlineSpeech = AppleOfflineSpeechService()
        offlineSpeech.skipHardwareAudioEngineStartForTesting = true
        var resumeOfflineGrant: CheckedContinuation<Result<Void, OfflineSpeechError>, Never>?
        offlineSpeech.permissionProvider = {
            await withCheckedContinuation { cont in
                resumeOfflineGrant = cont
            }
        }
        _ = offlineSpeech.startOfflineListening()
        await Task.yield()
        try? await Task.sleep(nanoseconds: 20_000_000)
        offlineSpeech.cancel()
        resumeOfflineGrant?.resume(returning: .success(()))
        try? await Task.sleep(nanoseconds: 30_000_000)
        XCTAssertEqual(
            offlineSpeech.didBeginCaptureCountForTesting,
            0,
            "AppleOfflineSpeechService delayed permission grant after cancel() MUST NEVER start capture!"
        )
    }

    // MARK: - 4. P1: Preflighted Off-Main Model Hashing, Recovery Persistence, Thermal/Memory Neural Eviction, <=4 Coach Pills & Silent Typed Input

    @MainActor
    func testP1_DownloadPreflightOffMainInstallPartPersistenceNeuralEvictionCoachPillsAndSilentTypedInput() async throws {
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-p2-p1-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let modelsDir = tempDir.appendingPathComponent("models", isDirectory: true)
        let vaultDir = tempDir.appendingPathComponent("vault", isDirectory: true)
        try FileManager.default.createDirectory(at: modelsDir, withIntermediateDirectories: true)

        // 1. Verify DownloadApprovalPreflight & `.part` + `.part.meta.json` persistence across LocalModelInstaller recreation
        let policy = AirGapTransferPolicyController()
        let net = AirGapNetworkController(initiallyHardLocked: true)
        let installer1 = LocalModelInstaller(modelsDirectory: modelsDir, networkController: net, transferPolicy: policy)
        let sampleItem = MobileModelCatalogItem.defaultCohort[0]

        let partURL = installer1.deterministicPartFileURL(forModelId: sampleItem.id)
        try Data(repeating: 0x42, count: 4096).write(to: partURL)
        try AirGapNetworkController.persistPartMetadata(
            AirGapNetworkController.ResumablePartMetadata(
                url: sampleItem.downloadURL.absoluteString,
                etag: "\"etag-v1\"",
                expectedTotalBytes: sampleItem.approximateBytes
            ),
            for: partURL
        )

        // Recreate LocalModelInstaller -> rehydrates resumable `.part` bytes & metadata!
        let installer2 = LocalModelInstaller(modelsDirectory: modelsDir, networkController: net, transferPolicy: policy)
        XCTAssertEqual(installer2.resumablePartBytesByModelId[sampleItem.id], 4096)
        XCTAssertEqual(installer2.persistedPartMetadata(forModelId: sampleItem.id)?.etag, "\"etag-v1\"")

        let preflight = installer2.buildDownloadApprovalPreflight(
            items: [sampleItem],
            airGapLocked: true
        )
        XCTAssertGreaterThan(preflight.exactModelBytes, 0)
        XCTAssertEqual(preflight.resumableSavedBytes, 4096)
        XCTAssertTrue(preflight.preservesLastVerifiedBackupOnFailureOrCancel)
        XCTAssertTrue(preflight.airGapLocked)

        // 2. Verify off-main `verifyAndInstallDownloadedFileSerialized` installs valid GGUF and preserves last verified file on bad SHA-256
        var validGguf = Data("GGUF".utf8)
        validGguf.append(contentsOf: [3, 0, 0, 0]) // GGUF v3 header
        validGguf.append(Data(repeating: 0x11, count: 128))
        let validSha = SHA256.hash(data: validGguf).map { String(format: "%02x", $0) }.joined()
        let customSpec = MobileModelCatalogItem(
            id: "test-mini-router",
            displayName: "Test Mini Router",
            filename: "test-mini-router.gguf",
            role: "Test Router",
            quantization: "Q4_0",
            approximateBytes: UInt64(validGguf.count),
            minRamGiB: 4,
            expectedSha256: validSha,
            downloadURL: URL(string: "https://huggingface.co/selfware/test/resolve/main/test-mini-router.gguf")!
        )
        let incomingValid = tempDir.appendingPathComponent("incoming-valid.part")
        try validGguf.write(to: incomingValid)
        _ = await installer2.verifyAndInstallDownloadedFileSerialized(for: customSpec, tempLocation: incomingValid)
        let installedDest = modelsDir.appendingPathComponent(customSpec.filename)
        XCTAssertTrue(FileManager.default.fileExists(atPath: installedDest.path))

        // Corrupt follow-up download MUST NOT overwrite the existing verified `.gguf`!
        let incomingCorrupt = tempDir.appendingPathComponent("incoming-corrupt.part")
        var badGguf = Data("GGUF".utf8)
        badGguf.append(Data(repeating: 0xFF, count: 64))
        try badGguf.write(to: incomingCorrupt)
        _ = await installer2.verifyAndInstallDownloadedFileSerialized(for: customSpec, tempLocation: incomingCorrupt)
        let preservedBytes = try Data(contentsOf: installedDest)
        XCTAssertEqual(preservedBytes, validGguf, "Existing verified GGUF must remain intact when new download fails SHA-256!")

        // 3. Stale `Neural Live` badge eviction on memory warning or Critical thermal + silent typed input + recovery persistence + <=4 coach pills
        let client = Pass2MockSubstrateClient()
        client.coachPills = (1...6).map { idx in
            CoachNextActionPill(
                id: "pill_\(idx)",
                title: "Action \(idx)",
                prompt: "Run action \(idx)",
                cost: "0 tok",
                privacyImpact: "0 B WAN",
                supportsOneTapUndo: true
            )
        }
        client.coachPendingProposal = CoachPendingProposal(
            id: "prop_host_1",
            title: "Compact local journal index",
            summary: "Rebuilds FTS index locally",
            cost: "12 ms CPU",
            privacyImpact: "0 B WAN"
        )

        let coord1 = SubstrateAppCoordinator(
            client: client,
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            airGapController: net
        )
        // Silent typed input by default
        XCTAssertFalse(coord1.spokenRepliesEnabled, "Typed input must be silent by default!")

        // Refresh Coach Strip -> strictly <= 4 pills + pending host approval
        coord1.refreshCoachStripState()
        XCTAssertLessThanOrEqual(coord1.coachStripSnapshot.pills.count, 4)
        XCTAssertEqual(coord1.coachStripSnapshot.pills.count, 4)
        XCTAssertEqual(coord1.coachStripSnapshot.pendingProposal?.id, "prop_host_1")
        _ = coord1.approvePendingCoachProposal()
        XCTAssertEqual(client.approvedProposalIds, ["prop_host_1"])
        XCTAssertNil(coord1.coachStripSnapshot.pendingProposal)

        // Load models -> Neural Live reported by mock, then trigger memory warning -> immediately clears Neural Live badges!
        coord1.loadLocalModels(explicitReload: true)
        try? await Task.sleep(nanoseconds: 40_000_000)
        coord1.handleMemoryWarning()
        XCTAssertTrue(coord1.isNeuralEvictedByPressure)
        XCTAssertFalse(coord1.isRouterNeuralLive, "Memory warning must immediately clear stale Router Neural Live badge")
        XCTAssertFalse(coord1.isBuilderNeuralLive, "Memory warning must immediately clear stale Builder Neural Live badge")
        XCTAssertFalse(coord1.isNeuralLiveActive)
        XCTAssertTrue(coord1.activeComputeBackendLabel.contains("Evicted"))
        coord1.handleThermalStateChange(overrideThermal: .critical)
        XCTAssertFalse(coord1.isNeuralLiveActive)

        // Persist draft typedInstruction + selected tab across coordinator recreation
        coord1.typedInstruction = "Add a calm hydration counter"
        coord1.persistedSelectedTabRaw = "models"
        let coord2 = SubstrateAppCoordinator(
            client: client,
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            airGapController: net
        )
        XCTAssertEqual(coord2.typedInstruction, "Add a calm hydration counter")
        XCTAssertEqual(coord2.persistedSelectedTabRaw, "models")
    }

    // MARK: - 5. Addendum & Refinements: IO-1, IO-2, IO-3, Concurrent #11/#12, IO-6..IO-12 & FFI-4 Typed Init Errors

    @MainActor
    func testAddendum_ModelDoctorHonestyLiveSculptorFfiBackgroundExecutorKeychainProvenanceAndTypedInitErrors() throws {
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-p2-addendum-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let client = Pass2MockSubstrateClient()
        let coord = SubstrateAppCoordinator(
            client: client,
            modelsDirectory: tempDir.appendingPathComponent("models", isDirectory: true),
            vaultDirectory: tempDir.appendingPathComponent("vault", isDirectory: true),
            airGapController: AirGapNetworkController(initiallyHardLocked: true)
        )

        // 1. IO-1: Production Model Doctor starts Not Installed / Unmeasured (NEVER Verified · Full Auto, 24/24 E2E, 736/800 MiB, or 42.2°C!)
        let prodDoctor = coord.currentLiveModelDoctorReport
        XCTAssertFalse(prodDoctor.isModelInstalled)
        XCTAssertEqual(prodDoctor.modelName, "Not Installed")
        XCTAssertEqual(prodDoctor.headerBadgeShortLabel, "NOT INSTALLED")
        XCTAssertEqual(prodDoctor.heroDisplayTitle, "Not Installed · Unmeasured")
        XCTAssertFalse(prodDoctor.derivedBadge.isGreenVerified)
        XCTAssertEqual(SovereignModelDoctorReport.notInstalledUnmeasured.thermalStateLabel, "Unmeasured")
        XCTAssertNotEqual(prodDoctor.thermalStateLabel, "42.2°C")
        XCTAssertTrue(
            ["Nominal", "Fair", "Serious", "Critical", "Unmeasured"].contains(prodDoctor.thermalStateLabel),
            "Unexpected live thermal label: \(prodDoctor.thermalStateLabel)"
        )
        XCTAssertFalse(prodDoctor.honestSummaryLine.contains("736"))
        XCTAssertFalse(prodDoctor.normalizedAxes.contains(where: { $0.metricTag.contains("24/24") }))

        // 2. IO-2: LiveUiSculptorView chip #4 renders "Preview Only (Unverified)" without client, and verified ONLY when real FFI succeeds!
        var previewSculptor = LiveUiSculptorState(archetypeId: "tiimo_visual_timeline", deviceTier: .iphonePro)
        _ = previewSculptor.applyJepaChip(number: 4)
        XCTAssertEqual(previewSculptor.current.exportReceiptLabel, "Preview Only (Unverified)")
        XCTAssertFalse(previewSculptor.current.isExportReceiptVerified)

        // AGENTS.md Rule-2 & Rule-3 Note (§4.2.5):
        // Text-DLP-only `airlockSanitizeOutboundShare` fallback on a non-`SelfwareCoreClient` mock does NOT
        // export a `.swzip` bundle, so it MUST NOT claim `"SIGNED .SWZIP READY"` or `isExportReceiptVerified == true`!
        var connectedSculptor = LiveUiSculptorState(archetypeId: "tiimo_visual_timeline", deviceTier: .iphonePro)
        _ = connectedSculptor.applyJepaChip(number: 4, client: client)
        XCTAssertEqual(client.airlockSanitizeCallCount, 1)
        XCTAssertEqual(connectedSculptor.current.exportReceiptLabel, "DLP Text Sanitized (No .swzip Exported)")
        XCTAssertFalse(connectedSculptor.current.isExportReceiptVerified)

        // When FFI DLP blocks or fails, isExportReceiptVerified MUST stay false!
        client.airlockShouldBlock = true
        _ = connectedSculptor.applyJepaChip(number: 4, client: client, onEngageVaultLock: { false })
        // Second share chip is "share_pq_vault_lock"; test blocked DLP on third share chip ("share_verify_dlp_clean"):
        var dlpBlockedSculptor = LiveUiSculptorState(archetypeId: "tiimo_visual_timeline", deviceTier: .iphonePro)
        _ = dlpBlockedSculptor.applyJepaChip(number: 4, client: client) // export fails because airlockShouldBlock == true
        XCTAssertFalse(dlpBlockedSculptor.current.isExportReceiptVerified)
        client.airlockShouldBlock = false

        // 3. IO-3 & Concurrent #12: Background wake WITHOUT localExecutor NEVER claims .executed, and unresolved C cancel/notify symbols return -1 / false!
        let bgDriver = InMemoryBackgroundTaskDriver()
        let bgScheduler = SovereignBackgroundScheduler(driver: bgDriver)
        let morningJob = SovereignBackgroundPolicyEngine.blueprintMorningSovereignBriefing()
        let noExecutorEntry = try bgScheduler.executeBackgroundWake(
            job: morningJob,
            snapshot: .nominalFlagship(),
            nowUnixMs: 1_765_670_999_000,
            localExecutor: nil
        )
        XCTAssertNotEqual(noExecutorEntry.decision, .executed, "Wake with nil localExecutor MUST NEVER claim .executed!")
        XCTAssertFalse(noExecutorEntry.reason.contains("Executed locally"))
        XCTAssertTrue(SovereignBackgroundScheduler.registerPermittedAppLaunchTasksIfNeeded(driverOverride: bgDriver))
        XCTAssertEqual(bgDriver.registeredIdentifiers.count, 2)

        let liveTestVault = tempDir.appendingPathComponent("live-ffi-vault", isDirectory: true)
        if let realCore = try? SelfwareCoreClient(
            modelsDirectory: tempDir.appendingPathComponent("live-ffi-models", isDirectory: true),
            vaultDirectory: liveTestVault
        ) {
            defer { realCore.close() }
            SelfwareDynamicFfiSymbols.withSimulatedUnresolvedCancelAndNotifySymbolsForTesting {
                XCTAssertFalse(
                    realCore.notifyLifecycleUrgent(
                        lifecycleCode: UrgentLifecycleCode.background,
                        thermalCode: MobileThermalLevel.serious
                    )
                )
                XCTAssertEqual(realCore.cancelOperation(999), -1)
            }
        }

        // 4. IO-6, IO-8, IO-9, IO-10:
        // IO-6: Early invalid port / bad URL exits in probeLoopback & probeHttpsHead record outcomes into client ledger!
        let beforeCount = client.recordedNetworkOutcomes.count
        _ = DeviceLibraryAndEndpointProbeView.probeLoopback("http://127.0.0.1:99999", client: client)
        _ = DeviceLibraryAndEndpointProbeView.probeHttpsHead("https://example.com:99999", client: client)
        XCTAssertEqual(client.recordedNetworkOutcomes.count, beforeCount + 2)

        // IO-8: listMicroApps() failure preserves existing coordinator.apps and surfaces error!
        _ = try coord.continueOfflineFirstLaunchAndCreateStarterApp()
        XCTAssertEqual(coord.apps.count, 1)
        client.shouldFailListMicroApps = true
        coord.refreshFromCore()
        XCTAssertEqual(coord.apps.count, 1, "listMicroApps() error MUST NOT silently wipe existing apps to []!")
        XCTAssertNotNil(coord.lastOperationError)
        client.shouldFailListMicroApps = false

        // IO-9: Post-add Keychain read-back failure keeps measured* fields nil instead of fabricating literals!
        let unmeasuredProv = SelfwareKeychainVaultKey.provenanceAfterPostAddReadBack(nil, migratedLegacy: false)
        XCTAssertNil(unmeasuredProv.measuredKeychainAccessibleClass)
        XCTAssertNil(unmeasuredProv.measuredKeychainSynchronizable)
        let unmeasuredBadge = PrivacyLedgerView.resolveKeychainProtectionBadge(
            true,
            provenance: .keychainThisDeviceOnly,
            measuredKeychainAccessibleClass: unmeasuredProv.measuredKeychainAccessibleClass,
            measuredFallbackFileModeOctal: nil
        )
        XCTAssertEqual(unmeasuredBadge.label, "UNMEASURED")
        XCTAssertEqual(unmeasuredBadge.level, HonestStatusBadge.Level.partial)

        // IO-10: SelfwareCoreClient.stripImageMetadata handles empty Data safely without leaking
        XCTAssertThrowsError(try SelfwareCoreClient.stripImageMetadata(Data()))

        // 5. #17 / IO-12: Export Compliance preflight diagnostic surfaces `requires_legal_signoff`
        XCTAssertEqual(SovereignExportComplianceDiagnostics.releasePreflightStatus, "requires_legal_signoff")
        let exportDiag = SovereignExportComplianceDiagnostics.diagnosticPayload()
        XCTAssertEqual(exportDiag["export_compliance_status"] as? String, "requires_legal_signoff")
        XCTAssertEqual(exportDiag["legal_clearance_verified"] as? Bool, false)

        // 6. FFI-4: Typed `sw_mobile_init` error codes (`weak_or_example_key`, `key_auth_failed`, `downgrade_blocked`, `migration_failed`, `corrupt_vault`) + graceful fallback
        for rawCode in ["weak_or_example_key", "key_auth_failed", "downgrade_blocked", "migration_failed", "corrupt_vault"] {
            let json = #"{"ok":false,"error_code":"\#(rawCode)","message":"Vault init blocked by \#(rawCode)"}"#
            let decodedErr = SelfwareSubstrateClient.decodeNativeInitFailure(fromJson: json)
            guard case let .typedInitializationFailed(code, surfacedRaw, detail) = decodedErr else {
                XCTFail("Expected typedInitializationFailed for \(rawCode), got \(decodedErr)")
                continue
            }
            XCTAssertEqual(code.rawValue, rawCode)
            XCTAssertEqual(surfacedRaw, rawCode)
            XCTAssertTrue(detail.contains(rawCode))
            XCTAssertTrue(decodedErr.localizedDescription.contains(rawCode))
        }
        // Graceful fallback when JSON lacks `error_code`
        XCTAssertEqual(
            SelfwareSubstrateClient.decodeNativeInitFailure(fromJson: #"{"ok":true,"guide":"legacy"}"#),
            .initializationFailed
        )
        XCTAssertEqual(
            SelfwareSubstrateClient.decodeNativeInitFailure(fromJson: nil),
            .initializationFailed
        )
    }

    @MainActor
    func testBigReviewRemediationInvariantsAcrossUiAndBridge() async throws {
        // 1. P1 #4: BiometricGateService non-SEP fallback never spoofs `apple_keychain_this_device_only`
        let bioGate = AppleBiometricGateService()
        XCTAssertNotEqual(bioGate.hardwarePostureIdentifier, "apple_keychain_this_device_only")
        XCTAssertTrue(
            ["secure_enclave", "secure_enclave_unavailable", "ios_simulator_virtual_keychain"].contains(
                bioGate.hardwarePostureIdentifier
            )
        )

        // 2. P1 #5 & P3 #5: PrivacyLedgerView defaults `isNativeLedgerBacked` to `false`
        var hardLock = true
        var lanPairing = false
        let dummyLedger = PrivacyLedger(
            privacyMode: .sovereignDeviceOnly,
            airGapLocked: true,
            cloudBytesSent: 0,
            lanBytesSent: 0,
            activeModels: []
        )
        let defaultLedgerView = PrivacyLedgerView(
            ledger: dummyLedger,
            airGapHardLock: Binding(get: { hardLock }, set: { hardLock = $0 }),
            sovereignLanPairingEnabled: Binding(get: { lanPairing }, set: { lanPairing = $0 }),
            onRefresh: {},
            onPrivacyModeChanged: { _ in }
        )
        XCTAssertFalse(defaultLedgerView.isNativeLedgerBacked)

        let unbackedHealthVm = HealthDiagnosticsViewModel(client: nil)
        XCTAssertFalse(unbackedHealthVm.hasMeasuredNativeEgress)

        // 3. §4.2.3: `.sovereignLanControl` separated from `unlockDownloadWindow`
        let policy = AirGapTransferPolicyController(initialHardLocked: true)
        policy.unlockDownloadWindow()
        XCTAssertFalse(
            policy.canAuthorize(
                purpose: .sovereignLanControl,
                url: URL(string: "http://192.168.1.42:7777/api/mesh/approvals")!
            ),
            "Download window alone MUST NOT authorize .sovereignLanControl"
        )
        policy.unlockLanControlWindow(alsoAllowPinnedDownloads: false)
        XCTAssertTrue(
            policy.canAuthorize(
                purpose: .sovereignLanControl,
                url: URL(string: "http://192.168.1.42:7777/api/mesh/approvals")!
            )
        )
        XCTAssertFalse(
            policy.canAuthorize(
                purpose: .verifiedModelDownload,
                url: URL(string: "https://huggingface.co/model.gguf")!,
                expectedSha256Pinned: true
            )
        )
        policy.unlockDownloadWindow(preserveExistingLanWindow: false)
        XCTAssertFalse(
            policy.canAuthorize(
                purpose: .sovereignLanControl,
                url: URL(string: "http://192.168.1.42:7777/api/mesh/approvals")!
            )
        )

        // 4. P1 #6 & B-P2-11: Preset receipts rejected & production sheet hides sandbox toggle by default
        let syntheticPrivacy = PrivacyReceipt(
            mode: "preset_airgap_ledger_0B",
            airGapHardLocked: true,
            transferPolicyHardLocked: true,
            measuredAppCloudBytes: 0
        )
        XCTAssertFalse(syntheticPrivacy.isValidZeroEgressReceipt)
        let prodSingularitySheet = SovereignSingularityJourneySheet(
            initialPreset: .selfSingularityMaster,
            isPreviewSandbox: false
        )
        XCTAssertFalse(prodSingularitySheet.allowSandboxToggleInProduction)

        // 5. P1 #8: EndpointEnablementStudio unprobed spawner never hardcodes `kvFourBitLocked = true`
        let prodStudio = EndpointEnablementStudioState(airGapLocked: true, jetsamBudgetMb: 2_400, isPreviewSandbox: false)
        XCTAssertFalse(prodStudio.spawner.kvFourBitLocked)
        XCTAssertFalse(prodStudio.spawner.kvFourBitConfirmed)
        XCTAssertTrue(EndpointEnablementEvaluator.isMeasuredFourBitKv(
            ledger: PrivacyLedger(
                privacyMode: .sovereignDeviceOnly,
                airGapLocked: true,
                cloudBytesSent: 0,
                lanBytesSent: 0,
                kvPrecision: .rotatedQ4_0,
                activeModels: []
            )
        ))
        XCTAssertFalse(EndpointEnablementEvaluator.isMeasuredFourBitKv(ledger: dummyLedger))

        // 6. P1 #9: SingleShotTaskCompletionGate fires at most once & wake resubmits policy-eligible request
        let counterBox = NSLock()
        var completionCount = 0
        let singleShot = SingleShotTaskCompletionGate { _ in
            counterBox.lock()
            completionCount += 1
            counterBox.unlock()
        }
        XCTAssertTrue(singleShot.completeOnce(true))
        XCTAssertFalse(singleShot.completeOnce(false))
        XCTAssertEqual(completionCount, 1)

        let bgDriver = InMemoryBackgroundTaskDriver()
        let scheduler = SovereignBackgroundScheduler(driver: bgDriver)
        XCTAssertTrue(
            scheduler.resubmitNextPolicyEligibleRequest(
                forIdentifier: SovereignBackgroundSchedulerTokens.iosHeartbeatRefreshIdentifier,
                snapshot: .nominalFlagship()
            )
        )
        XCTAssertEqual(bgDriver.submittedRequests.count, 1)

        // 7. §4.2.2b: Sideloading a file matching a pinned catalog filename with wrong SHA-256 fails closed BEFORE overwrite
        let tempModelsDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-sideload-guard-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tempModelsDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tempModelsDir) }
        let pinnedItem = try XCTUnwrap(MobileModelCatalogItem.allCatalogItems.first)
        let fakeSource = tempModelsDir.appendingPathComponent("incoming", isDirectory: true)
            .appendingPathComponent(pinnedItem.filename)
        try FileManager.default.createDirectory(at: fakeSource.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data([0x47, 0x47, 0x55, 0x46, 0x03, 0x00, 0x00, 0x00]).write(to: fakeSource)
        XCTAssertThrowsError(
            try LocalModelInstaller.sideloadLocalGgufFile(from: fakeSource, into: tempModelsDir)
        )
        XCTAssertFalse(
            FileManager.default.fileExists(atPath: tempModelsDir.appendingPathComponent(pinnedItem.filename).path),
            "Catalog SHA-256 mismatch must fail closed without writing destination file"
        )
    }
}
