import Combine
import CoreGraphics
import Foundation
import SelfwareCoreBridge
import SwiftUI
#if canImport(UIKit)
import UIKit
#endif

/// Maps Apple's `ProcessInfo.ThermalState` directly to the Rust C-ABI `thermal_level` byte.
public extension MobileThermalLevel {
    static func fromProcessInfo(_ state: ProcessInfo.ThermalState = ProcessInfo.processInfo.thermalState) -> MobileThermalLevel {
        switch state {
        case .nominal: return .nominal
        case .fair: return .fair
        case .serious: return .serious
        case .critical: return .critical
        @unknown default: return .serious
        }
    }
}

/// Honest Air-Gap badge state shared between the Hero Voice Morph Canvas and Privacy Ledger (`AGENTS.md` Rule 3).
public struct AirGapStatusState: Sendable, Equatable {
    public let heroLabel: String
    public let heroLevel: HonestStatusBadge.Level
    public let ledgerLabel: String
    public let ledgerLevel: HonestStatusBadge.Level

    public init(
        heroLabel: String,
        heroLevel: HonestStatusBadge.Level,
        ledgerLabel: String,
        ledgerLevel: HonestStatusBadge.Level
    ) {
        self.heroLabel = heroLabel
        self.heroLevel = heroLevel
        self.ledgerLabel = ledgerLabel
        self.ledgerLevel = ledgerLevel
    }
}

/// Coordinates the Rust `SelfwareSubstrateClient`, on-device `VoiceGuideEngine`, local GGUF installer,
/// encrypted micro-app state, live `RenderedAppState`, `DeviceMeshHub` control plane, and iOS lifecycle/memory/thermal notifications.
@MainActor
public final class SubstrateAppCoordinator: ObservableObject {
    public static let voiceExampleChips: [String] = [
        "Become a Pomodoro focus timer",
        "Become a private migraine tracker",
        "Become an encrypted expense log",
        "Become a daily habit checklist",
    ]

    @Published public var apps: [MicroAppBundle] = []
    @Published public var activeAppId: String?
    @Published public var activeAppState: [String: String] = [:]
    @Published public var activeRenderedState: RenderedAppState?
    @Published public var inferenceMode: InferenceMode = .offlineDeterministic
    @Published public var modelsReport: LoadedModelsReport?
    @Published public var lastToolName: String?
    @Published public var lastTimingsMs: [String: Double] = [:]
    @Published public var isMorphing: Bool = false
    @Published public var morphPrompt: String = ""
    @Published public var morphStreamPreview: String = ""
    @Published public var streamedTokenCount: Int = 0
    @Published public var lastReusedPrefixTokens: Int = 0
    @Published public var kvReusePulseActive: Bool = false
    @Published public var ledger: PrivacyLedger
    @Published public var airGapHardLock: Bool = true
    @Published public var sovereignLanPairingEnabled: Bool = false
    /// `true` only when a native `SelfwareSubstrateManaging` client is active and its core privacy ledger loaded.
    @Published public private(set) var isNativeLedgerBacked: Bool = false
    /// `true` if the active vault key is backed by iOS Keychain,
    /// `false` if running on a macOS/Simulator file fallback, or `nil` when uninitialized.
    @Published public private(set) var vaultKeyBackedByKeychain: Bool? = nil
    @Published public private(set) var measuredKeychainAccessibleClass: String? = nil
    @Published public private(set) var measuredBackupExcluded: Bool? = nil
    @Published public private(set) var measuredFallbackFileModeOctal: Int? = nil
    @Published public var typedInstruction: String = ""
    @Published public var statusMessage: String?
    @Published public var thermalLevel: MobileThermalLevel = .fromProcessInfo()
    /// Transient celebration state after a completed morph/action; auto-relaxes to `.idle`.
    @Published public var recentSuccessActive: Bool = false
    /// Non-nil when the most recent operation failed; cleared on next instruction or success.
    @Published public var lastOperationError: String?
    /// Latest measured `<100 µs` encoder-only JEPA next-step prediction report (`0` decode tokens).
    @Published public var jepaReport: JepaPredictionReport?
    /// Live socket telemetry from the unified `AirGapNetworkController` (`P0 #4`).
    @Published public private(set) var socketTelemetry: SocketTelemetrySnapshot
    /// Monotonic token incremented whenever a fenced widget action fails or is stale so optimistic UI reverts (`P1 #7`).
    @Published public private(set) var widgetRollbackToken: UInt64 = 0
    /// Live count of passively probed Apple peripheral interfaces (`ApplePeripheralBridge`).
    @Published public var peripheralInterfacesCount: Int = ApplePeripheralBridge.allInterfaces.count
    /// Human-readable summary from Rust zero-trust peripheral audit (`sw_mobile_peripherals_audit_json`).
    @Published public var peripheralAuditSummary: String? = nil
    /// Active on-device mascot persona (`elaine_fox`, `neon`, `sable`).
    @Published public var activePersona: PersonaId = .elaineFox
    @Published public var activePersonaProfile: PersonaProfile = SelfwarePersonaFallback.profile(for: .elaineFox)
    /// Name of currently active/pulsing hardware peripheral (drives `.activePeripheral` / `.curious`).
    @Published public var activePeripheralName: String? = nil
    /// Transient eureka pulse after a breakthrough morph (drives `.spark`).
    @Published public var recentEurekaActive: Bool = false
    /// Most recent persona-styled speculative voice acknowledgment.
    @Published public var lastPersonaVoiceAck: String? = nil
    /// Presents the MedGemma 2 4B (E4B) Private Health & Self-Diagnostics sheet.
    @Published public var showHealthDiagnosticsSheet: Bool = false
    /// Presents the 1-Tap "Customize App" direct patch sheet (`<2ms`, zero rebuild).
    @Published public var showCustomizeAppSheet: Bool = false
    /// Selected peripheral permission scope (`"*"` for Global or a specific `app_id`).
    @Published public var selectedPeripheralScopeAppId: String = "*"
    /// Live 12-interface user toggles & grants from `sw_mobile_get_interface_toggles_json`.
    @Published public var interfaceToggles: [PeripheralToggleEntry] = []
    /// Live device-specific assistant endpoint prompt & counts from `sw_mobile_build_device_prompt_json`.
    @Published public var devicePromptResult: DevicePromptBuildResult? = nil
    /// Receipt summary from the latest instant Revoke All / Kill-Switch invocation.
    @Published public var lastKillSwitchReceipt: String? = nil
    /// Live 10-model compatibility report from `sw_mobile_evaluate_model_compatibility_json`.
    @Published public var modelCompatibilityReport: ModelCompatibilityReport? = nil
    /// All 6 sovereign medical mini-app templates from `sw_mobile_list_medical_templates_json`.
    @Published public var medicalTemplates: [MedicalTemplateSummary] = []
    /// Routed clinical model tier (`MedGemma2E4b` vs `4gb_fallback`) from `sw_mobile_select_clinical_model_tier_json`.
    @Published public var clinicalModelTierDecision: ClinicalModelTierDecision? = nil
    /// Mandatory HAI-DEF non-diagnostic notice returned alongside medical templates.
    @Published public var medicalTemplatesDisclaimer: String = ""
    /// Optional transient single-question ambiguity prompt surfaced after creating a micro-app.
    @Published public var activeClarification: ClarificationPromptModel? = nil
    /// v4.4 structured voice clarification / fail-closed biometric confirmation sheet payload.
    @Published public var activeVoiceClarification: VoiceClarificationPayload? = nil
    /// v0.9.32 Rust-staged one-time bounded sensitive-tool approval prompt (`requires_user_approval`).
    @Published public var pendingBoundedApproval: BoundedVoiceApprovalPrompt? = nil
    /// Last submitted user instruction preserved across errors/cancellations for 1-tap Edit & Retry.
    @Published public private(set) var lastSubmittedInstruction: String = ""
    /// v4.4 bounded multi-step (`1..=3`) voice chain execution trace + atomic rollback snapshot.
    @Published public var activeChainExecution: ChainedVoiceDispatchResult? = nil
    /// v4.4 prepare-only PQ identity / wallet intent routed from `pq_identity_wallet`.
    @Published public var pendingPqWalletIntent: PqIdentityWalletPayload? = nil
    /// v4.4 latest vault security payload routed from `manage_vault_security`.
    @Published public var activeVaultSecurityPayload: VaultSecurityPayload? = nil
    /// Active encrypted virtual workspace identifier (`ws=...`) threaded into `voiceCommandWithContext`.
    @Published public var activeWorkspaceId: String? = nil
    /// One-shot modal sheet request emitted by coordinator voice routing (e.g., `.pqWallet`).
    @Published public var requestedModalSheet: SubstrateModalSheet? = nil
    /// Non-nil when the most recent turn safely abstained (`safety_abstained == true`, `0 B` cloud).
    @Published public var lastSafetyAbstentionReason: String? = nil
    /// Most recent strictly local Apple Vision OCR digest (`fast_ocr_layout`, `0 B` cloud).
    @Published public private(set) var lastVisionDigest: VisionContextDigest? = nil
    /// Serialized JSON of the most recent local Vision OCR digest forwarded into `voiceCommandWithContext`.
    @Published public private(set) var lastVisionDigestJson: String? = nil
    /// Live partial/final transcript emitted by fail-closed offline `AppleOfflineSpeechService`.
    @Published public private(set) var liveOfflineTranscript: String = ""
    /// Live runtime waiting state flags routed through `SovereignLoadingRouter` to all 6 artistic canvases.
    @Published public var isHydratingModels: Bool = false
    @Published public var modelHydrationLoadedMiB: Double? = nil
    @Published public var modelHydrationTotalMiB: Double? = nil
    @Published public var isPqSigningOrExporting: Bool = false
    @Published public var isVerifyingFormalAirlock: Bool = false
    @Published public var isVisionOrSensorCapturing: Bool = false
    @Published public var isAppBuildingOrMigrating: Bool = false
    @Published public var activeWaitingDetail: String? = nil
    /// Optional focused style pre-selected when opening `.loadingGallery` via `SELFWARE_SIM_LOADING_STYLE`.
    @Published public var previewLoadingCanvasStyle: SovereignLoadingCanvasStyle? = nil
    /// Optional focused Nano Banana kinetic waitscreen scene pre-selected via `SELFWARE_SIM_NANO_SCENE`.
    @Published public var previewNanoBananaScene: NanoBananaWaitScene? = nil
    /// Unified Hardened Pass A–C & `DeviceMeshHub` Control Plane store (`P0 #2`–`#4`).
    @Published public var controlPlaneStore: ControlPlaneStore
    public var controlPlane: ControlPlaneStore { controlPlaneStore }
    /// Live FFI-backed Model Doctor report (`IO-1`); `nil` (`UNMEASURED · NOT RUN`) until an actual runtime probe executes.
    @Published public var latestModelDoctorReport: SovereignModelDoctorReport? = nil
    /// Runtime Warden Sandbox containment lock enforced by Model Doctor (`IO-1`).
    @Published public var isWardenSandboxEnforced: Bool = false
    /// Enforced recurrent transformer loop depth cap (`1...4`, `L<=2` when clamped via Model Doctor `IO-1`).
    @Published public var enforcedMaxLoopDepth: Int = 4
    /// True immediately after an explicit native synthesis/operation cancellation reaches terminal cancelled state.
    @Published public private(set) var lastOperationCancelled: Bool = false
    /// Monotonic privacy epoch incremented across every Air-Gap / privacy-mode / cryptographic-wipe transition
    /// so in-flight async bridge completions started in epoch `E` are discarded if they finish in epoch `E+1`.
    @Published public private(set) var privacyEpoch: UInt64 = 1
    /// Persisted app-wide Day / Night / System appearance polarity (`Auto`, `Night`, `Day`).
    @Published public var appearanceMode: SubstrateAppearanceMode = SubstrateAppearanceMode.resolveInitial()
    /// Most recent fenced `VoiceCommandResult` accepted on `@MainActor` (`operationId` + `privacyEpoch` stamped).
    @Published public private(set) var lastCompletedVoiceCommandResult: VoiceCommandResult? = nil
    #if DEBUG
    /// Optional debug-only expression state override for deterministic iOS Simulator captures.
    @Published public var debugPreviewExpressionOverride: MascotExpressionState? = nil
    /// Optional debug-only calm mode (`SELFWARE_SIM_CALM=1`) disabling random blinks during deterministic captures.
    @Published public var debugForceCalmMode: Bool = false
    #endif

    public let airGapController: AirGapNetworkController
    public let voiceEngine: VoiceGuideEngine
    public let localVisionEngine: AppleLocalVisionOcrEngine
    public let offlineSpeechService: AppleOfflineSpeechService
    public let modelInstaller: LocalModelInstaller
    public let deviceConditions: DeviceConditionMonitor
    public let modelsDirectory: URL
    public let vaultDirectory: URL

    private let backgroundExecutor = SubstrateBackgroundExecutor()
    private var client: (any SelfwareSubstrateManaging)?
    public var healthCoreClient: SelfwareCoreClient? { client as? SelfwareCoreClient }
    private let clientFactory: ((PrivacyMode) -> Result<any SelfwareSubstrateManaging, Error>)?
    private var lastUserInstruction: String = ""
    private var pendingVisionDigestJson: String? = nil
    private var successRelaxTask: Task<Void, Never>?
    private var kvReuseRelaxTask: Task<Void, Never>?
    private var peripheralRelaxTask: Task<Void, Never>?
    private var eurekaRelaxTask: Task<Void, Never>?
    private var nextNativeOperationId: UInt64 = 1
    private var activeNativeOperationId: UInt64? = nil
    private var activeSynthesisCancelFlag: SynthesisCancelFlag?
    private var nextWidgetOpGeneration: UInt64 = 0
    private var committedWidgetOpGeneration: UInt64 = 0
    private var appSelectionEpoch: UInt64 = 0
    private var controlPlaneChangeCancellable: AnyCancellable?

    public init(
        client: (any SelfwareSubstrateManaging)? = nil,
        modelsDirectory: URL? = nil,
        vaultDirectory: URL? = nil,
        deviceConditions: DeviceConditionMonitor? = nil,
        airGapController: AirGapNetworkController? = nil,
        clientFactory: ((PrivacyMode) -> Result<any SelfwareSubstrateManaging, Error>)? = nil
    ) {
        let monitor = deviceConditions ?? DeviceConditionMonitor()
        self.deviceConditions = monitor

        let appSupport = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? FileManager.default.temporaryDirectory
        let uiTestRoot: URL? = monitor.overrides.uiTestSeed
            ? FileManager.default.temporaryDirectory.appendingPathComponent("selfware-uitest-\(UUID().uuidString)", isDirectory: true)
            : nil

        let resolvedModels = modelsDirectory
            ?? uiTestRoot?.appendingPathComponent("models", isDirectory: true)
            ?? appSupport.appendingPathComponent("SelfwareSubstrate/models", isDirectory: true)
        let resolvedVault = vaultDirectory
            ?? uiTestRoot?.appendingPathComponent("vault", isDirectory: true)
            ?? appSupport.appendingPathComponent("SelfwareSubstrate/vault", isDirectory: true)

        let sharedGatekeeper = airGapController ?? AirGapNetworkController(initiallyHardLocked: true)
        self.airGapController = sharedGatekeeper
        self.socketTelemetry = sharedGatekeeper.telemetrySnapshot

        self.modelsDirectory = resolvedModels
        self.vaultDirectory = resolvedVault
        SovereignBackgroundScheduler.registerStartupTasksIfNeeded()
        if client != nil || clientFactory != nil {
            Self.stageBundledModelsIfPresent(into: resolvedModels)
        }
        self.clientFactory = clientFactory
        self.voiceEngine = VoiceGuideEngine()
        self.localVisionEngine = AppleLocalVisionOcrEngine()
        self.offlineSpeechService = AppleOfflineSpeechService()
        self.modelInstaller = LocalModelInstaller(
            modelsDirectory: resolvedModels,
            networkController: sharedGatekeeper
        )

        let initialControlPlane = ControlPlaneStore(
            networkController: sharedGatekeeper,
            backgroundExecutor: backgroundExecutor
        )
        if ProcessInfo.processInfo.environment["SELFWARE_REQUIRE_ZERO_EGRESS"] == "1",
           !monitor.overrides.uiTestSeed
        {
            initialControlPlane.livePendingApprovals = [Self.defaultHardenedLiveGateApproval]
            initialControlPlane.showsSegregatedPreviewSandboxSection = true
        }
        self.controlPlaneStore = initialControlPlane

        self.appearanceMode = SubstrateAppearanceMode.resolveInitial()
        self.thermalLevel = monitor.overrides.thermal ?? MobileThermalLevel.fromProcessInfo()
        self.ledger = PrivacyLedger(
            privacyMode: .sovereignDeviceOnly,
            airGapLocked: true,
            cloudBytesSent: 0,
            lanBytesSent: 0,
            kvPrecision: nil,
            kvCacheBytes: nil,
            kvCompressionRatio: nil,
            vaultEncrypted: nil,
            activeModels: []
        )

        if let injected = client {
            self.client = injected
            self.vaultKeyBackedByKeychain = injected.vaultKeyBackedByKeychain
            self.measuredKeychainAccessibleClass = injected.measuredKeychainAccessibleClass
            self.measuredBackupExcluded = injected.measuredBackupExcluded
            self.measuredFallbackFileModeOctal = injected.measuredFallbackFileModeOctal
        } else if let clientFactory {
            switch clientFactory(.sovereignDeviceOnly) {
            case .success(let produced):
                self.client = produced
                self.vaultKeyBackedByKeychain = produced.vaultKeyBackedByKeychain
                self.measuredKeychainAccessibleClass = produced.measuredKeychainAccessibleClass
                self.measuredBackupExcluded = produced.measuredBackupExcluded
                self.measuredFallbackFileModeOctal = produced.measuredFallbackFileModeOctal
            case .failure(let error):
                self.client = nil
                self.statusMessage = "Native substrate init failed: \(error.localizedDescription)"
            }
        } else {
            switch Self.tryInitializeNativeClient(
                modelsDirectory: resolvedModels,
                vaultDirectory: resolvedVault,
                privacyMode: .sovereignDeviceOnly
            ) {
            case .success(let native):
                self.client = native
                self.vaultKeyBackedByKeychain = native.vaultKeyBackedByKeychain
                self.measuredKeychainAccessibleClass = native.measuredKeychainAccessibleClass
                self.measuredBackupExcluded = native.measuredBackupExcluded
                self.measuredFallbackFileModeOctal = native.measuredFallbackFileModeOctal
                if monitor.overrides.uiTestSeed {
                    Self.seedUiTest27WidgetApp(using: native)
                }
            case .failure(let error):
                self.client = nil
                self.vaultKeyBackedByKeychain = nil
                self.measuredKeychainAccessibleClass = nil
                self.measuredBackupExcluded = nil
                self.measuredFallbackFileModeOctal = nil
                self.statusMessage = "Native substrate init failed: \(error.localizedDescription)"
            }
        }

        wireSharedNetworkAndControlPlane()

        self.voiceEngine.onTranscriptFinalized = { [weak self] transcript in
            self?.handleUserInstruction(transcript)
        }

        self.offlineSpeechService.onLiveTranscriptUpdate = { [weak self] partial in
            self?.liveOfflineTranscript = partial
        }
        self.offlineSpeechService.onFinalTranscript = { [weak self] transcript in
            self?.liveOfflineTranscript = transcript
            self?.handleUserInstruction(transcript)
        }

        // Automatically reload on-device weights into Rust core after any GGUF finishes SHA-256 verification.
        self.modelInstaller.onModelInstalled = { [weak self] _ in
            self?.loadLocalModels()
        }

        refreshFromCore()
        if monitor.overrides.uiTestSeed, let firstApp = apps.first {
            selectApp(firstApp)
        }
        refreshMedicalTemplates()
        if let profiles = try? self.client?.listPersonas(),
           let initial = profiles.first(where: { $0.id == activePersona })
        {
            self.activePersonaProfile = initial
        }
        refreshJepaSuggestions()
        if client == nil && clientFactory == nil {
            let startupModelsDir = resolvedModels
            Task.detached(priority: .utility) { [weak self] in
                Self.stageBundledModelsIfPresent(into: startupModelsDir)
                await MainActor.run { [weak self] in
                    self?.loadLocalModels()
                }
            }
        } else {
            loadLocalModels()
        }
    }

    private func wireSharedNetworkAndControlPlane() {
        self.controlPlaneChangeCancellable = self.controlPlaneStore.objectWillChange.sink { [weak self] _ in
            self?.objectWillChange.send()
        }
        let currentClient = self.client
        let biometricManager = SecureEnclaveBiometricKeyManager(
            lockDirectory: vaultDirectory,
            vaultClient: currentClient
        )
        airGapController.bindNativeClient(currentClient) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.refreshSocketTelemetry()
            }
        }
        controlPlaneStore.configureDependencies(
            client: currentClient,
            networkController: airGapController,
            biometricSigner: biometricManager,
            onRollbackCheckpoint: { [weak self] ckpt in
                guard let self else {
                    return .failure(SelfwareCoreError.handleDestroyed)
                }
                guard let targetId = ckpt.appId ?? self.activeAppId else {
                    return .failure(
                        MeshProtocolError.invalidEndpoint("No active micro-app snapshot available to recover.")
                    )
                }
                switch await self.rollbackAppAsync(appId: targetId) {
                case .success(let reverted):
                    return .success("Recovered \(reverted.name) to encrypted vault snapshot v\(reverted.version).")
                case .failure(let error):
                    return .failure(error)
                }
            },
            onCancelActiveOperation: { [weak self] in
                self?.cancelActiveSynthesisImmediately()
            },
            onLedgerUpdated: { [weak self] updated in
                guard let self else { return }
                self.ledger = updated
                self.isNativeLedgerBacked = !updated.isFailClosedBlocked
                self.refreshSocketTelemetry()
            }
        )
        refreshSocketTelemetry()
    }

    public func refreshSocketTelemetry() {
        socketTelemetry = airGapController.telemetrySnapshot
    }

    /// Atomically engages Air-Gap Hard Lock across all downloads, mesh tasks, and native synthesis,
    /// awaiting full socket quiescence (`activeTaskCount == 0`).
    public func engageAirGapHardLock() async {
        privacyEpoch &+= 1
        airGapHardLock = true
        sovereignLanPairingEnabled = false
        airGapController.setLanControlAllowed(false)
        cancelActiveSynthesisImmediately()
        await airGapController.engageHardLock()
        refreshSocketTelemetry()
        SelfwareVoiceOverAnnouncer.announce("Air-Gap Hard Lock engaged. All outbound network transfers cancelled.")
    }

    public func advancePrivacyEpochForTesting() {
        privacyEpoch &+= 1
    }

    /// Cancels active TTS voice output AND native Rust FFI synthesis/operation immediately,
    /// transitioning coordinator state to terminal cancelled status.
    public func cancelActiveSynthesisImmediately() {
        activeSynthesisCancelFlag?.cancel()
        voiceEngine.cancel()
        if let activeOpId = activeNativeOperationId {
            _ = client?.cancelOperation(activeOpId)
            controlPlaneStore.endActiveOperation(id: activeOpId)
            activeNativeOperationId = nil
        }
        _ = client?.cancelOperation(0)
        _ = client?.cancelActiveOperation()
        isMorphing = false
        activeWaitingDetail = nil
        morphStreamPreview = ""
        lastOperationCancelled = true
        statusMessage = "Operation cancelled."
    }

    /// Executes real runtime containment and FFI probe actions for Model Doctor (`IO-1`, `AGENTS.md` Rules 3 & 4).
    public func executeModelDoctorAction(
        _ action: ModelHealthAction,
        current: SovereignModelDoctorReport
    ) async -> SovereignModelDoctorReport {
        switch action {
        case .keepInWardenSandbox:
            isWardenSandboxEnforced = true
            await engageAirGapHardLock()
            let updated = current.applying(.keepInWardenSandbox)
            latestModelDoctorReport = updated
            statusMessage = "Warden Sandbox containment & Air-Gap Hard Lock enforced."
            return updated

        case .clampLoopsL2:
            enforcedMaxLoopDepth = 2
            if let core = healthCoreClient {
                _ = try? core.setKvPrecision(.q4_0)
            }
            let updated = current.applying(.clampLoopsL2)
            latestModelDoctorReport = updated
            statusMessage = "Loop depth clamped to L<=2 with 4-bit Q4_0 KV cache via FFI."
            return updated

        case .switchToVerifiedModel:
            let core = healthCoreClient
            let dir = modelsDirectory
            let hardLock = airGapHardLock
            let warden = isWardenSandboxEnforced
            let maxLoops = enforcedMaxLoopDepth
            let prior = latestModelDoctorReport
            let nativeBacked = isNativeLedgerBacked
            let probed = (try? await backgroundExecutor.run {
                SovereignModelDoctorReport.probeFromLiveFfiRuntime(
                    coreClient: core,
                    modelsDirectory: dir,
                    airGapHardLock: hardLock,
                    isWardenSandboxEnforced: warden,
                    enforcedMaxLoopDepth: maxLoops,
                    priorReport: prior,
                    isNativeLedgerBacked: nativeBacked
                )
            }) ?? .unmeasuredLiveDefault()
            loadLocalModels(explicitReload: true)
            latestModelDoctorReport = probed
            statusMessage = probed.derivedBadge.isGreenVerified
                ? "Verified local Tier-0 model active."
                : "Switched to local Tier-0 target (\(probed.probeStatusBadgeText) · \(probed.derivedBadge.displayName))."
            return probed

        case .run15sModelDoctor:
            let core = healthCoreClient
            let dir = modelsDirectory
            let hardLock = airGapHardLock
            let warden = isWardenSandboxEnforced
            let maxLoops = enforcedMaxLoopDepth
            let prior = latestModelDoctorReport
            let nativeBacked = isNativeLedgerBacked
            let probed = (try? await backgroundExecutor.run {
                SovereignModelDoctorReport.probeFromLiveFfiRuntime(
                    coreClient: core,
                    modelsDirectory: dir,
                    airGapHardLock: hardLock,
                    isWardenSandboxEnforced: warden,
                    enforcedMaxLoopDepth: maxLoops,
                    priorReport: prior,
                    isNativeLedgerBacked: nativeBacked
                )
            }) ?? .unmeasuredLiveDefault()
            refreshFromCore()
            latestModelDoctorReport = probed
            statusMessage = "Model Doctor FFI probe: \(probed.honestSummaryLine)"
            return probed
        }
    }

    /// Copies/clones any pre-bundled on-device model payloads shipped inside
    /// `Bundle.main.resourceURL/Models/` into `modelsDir` on first launch using APFS clonefile copy.
    public nonisolated static func stageBundledModelsIfPresent(
        into modelsDir: URL,
        bundle: Bundle = .main
    ) {
        guard let bundledDir = bundle.resourceURL?.appendingPathComponent("Models", isDirectory: true) else {
            return
        }
        let fm = FileManager.default
        var isDir: ObjCBool = false
        guard fm.fileExists(atPath: bundledDir.path, isDirectory: &isDir), isDir.boolValue else {
            return
        }
        try? SelfwareKeychainVaultKey.ensureBackupExcludedDirectory(at: modelsDir)
        let allowedNames: Set<String> = [
            "functiongemma-270m-it-bundled.gguf",
            "functiongemma-270m-it-UD-Q6_K_XL.gguf",
            "model_q4f16.onnx",
            "model_q4f16.onnx_data",
            "tokenizer.json",
            "config.json",
        ]
        guard let entries = try? fm.contentsOfDirectory(at: bundledDir, includingPropertiesForKeys: [.fileSizeKey]) else {
            return
        }
        for src in entries where allowedNames.contains(src.lastPathComponent) {
            let dst = modelsDir.appendingPathComponent(src.lastPathComponent)
            let srcSize = (try? src.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? -1
            let dstSize = (try? dst.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? -2
            if fm.fileExists(atPath: dst.path) && srcSize > 0 && srcSize == dstSize {
                try? LocalModelInstaller.ensureBackupExcludedModelFile(at: dst)
                continue
            }
            let tmpDst = modelsDir.appendingPathComponent(".\(src.lastPathComponent).stage.tmp")
            try? fm.removeItem(at: tmpDst)
            do {
                try fm.copyItem(at: src, to: tmpDst)
                if fm.fileExists(atPath: dst.path) {
                    try fm.removeItem(at: dst)
                }
                try fm.moveItem(at: tmpDst, to: dst)
                try? LocalModelInstaller.ensureBackupExcludedModelFile(at: dst)
            } catch {
                try? fm.removeItem(at: tmpDst)
            }
        }
    }

    /// Honest progress cue displayed while `isMorphing == true` before the first live streamed
    /// decode chunk arrives (local prompt prefill stage).
    public static let localPrefillProgressCue = "Reading your request locally (prefill)..."

    /// True while on-device synthesis is in progress (`isMorphing == true`) and awaiting the first
    /// live streamed token chunk from the local model.
    public var isAwaitingFirstMorphChunk: Bool {
        isMorphing
            && morphStreamPreview.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && streamedTokenCount <= 0
    }

    /// Resolves the honest status line shown in the streaming morph banner and voice dock while
    /// `isMorphing == true`, transitioning cleanly from `localPrefillProgressCue` to live streamed text.
    public static func resolveMorphProgressMessage(
        isMorphing: Bool,
        morphStreamPreview: String,
        streamedTokenCount: Int
    ) -> String? {
        guard isMorphing else { return nil }
        let trimmed = morphStreamPreview.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.isEmpty && streamedTokenCount <= 0 {
            return localPrefillProgressCue
        }
        if !trimmed.isEmpty {
            return String(morphStreamPreview.suffix(96))
        }
        return "Generating locally (\(streamedTokenCount) tok)..."
    }

    public var currentMorphProgressMessage: String? {
        Self.resolveMorphProgressMessage(
            isMorphing: isMorphing,
            morphStreamPreview: morphStreamPreview,
            streamedTokenCount: streamedTokenCount
        )
    }

    public var activeApp: MicroAppBundle? {
        guard let id = activeAppId else { return nil }
        return apps.first(where: { $0.appId == id })
    }

    public var dynamicAccentColor: Color {
        Color.fromHexOrCobalt(activeRenderedState?.accentHex ?? activeApp?.accentHex)
    }

    public var dynamicAccentHex: String? {
        activeRenderedState?.accentHex ?? activeApp?.accentHex
    }

    /// WCAG 2.1 contrast ratio between two `HexColor` values (`1.0...21.0`).
    public static func wcagContrastRatio(_ fg: HexColor, _ bg: HexColor) -> Double {
        let l1 = fg.relativeLuminance
        let l2 = bg.relativeLuminance
        return (max(l1, l2) + 0.05) / (min(l1, l2) + 0.05)
    }

    /// Derives a WCAG 2.1 AA (`>= 4.5:1`) foreground ink hex for default Cobalt or any custom micro-app accent
    /// against `panelAlt` (`#F1F5F9`/`#161B22`), `canvas`, and `panel`.
    public static func accessibleAccentInkHex(
        forAccentHex hex: String?,
        colorScheme: ColorScheme
    ) -> HexColor {
        let parsed: HexColor? = {
            guard let raw = hex, !raw.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
                return nil
            }
            let sentinel = HexColor(red: -1, green: -1, blue: -1, hex: "")
            let candidate = HexColor.parse(raw, fallback: sentinel)
            return candidate.hex.isEmpty ? nil : candidate
        }()

        let minRatio = 4.6
        if colorScheme == .dark {
            let base = parsed ?? SelfwarePalette.darkChromeAccentHex
            if base.hex == SelfwarePalette.darkChromeAccentHex.hex
                || base.hex == SelfwarePalette.lightChromeAccentHex.hex
            {
                return SelfwarePalette.darkChromeAccentHex
            }
            let worstDarkBg = SelfwarePalette.darkPanelAltHex
            if wcagContrastRatio(base, worstDarkBg) >= minRatio {
                return base
            }
            var lo = 0.0
            var hi = 1.0
            for _ in 0..<24 {
                let mid = 0.5 * (lo + hi)
                let candidate = HexColor(
                    red: base.red + (1.0 - base.red) * mid,
                    green: base.green + (1.0 - base.green) * mid,
                    blue: base.blue + (1.0 - base.blue) * mid,
                    hex: base.hex
                )
                if wcagContrastRatio(candidate, worstDarkBg) >= minRatio {
                    hi = mid
                } else {
                    lo = mid
                }
            }
            let r = base.red + (1.0 - base.red) * hi
            let g = base.green + (1.0 - base.green) * hi
            let b = base.blue + (1.0 - base.blue) * hi
            return HexColor(red: r, green: g, blue: b, hex: formatHex(r: r, g: g, b: b))
        } else {
            let base = parsed ?? SelfwarePalette.lightChromeAccentInkHex
            if base.hex == SelfwarePalette.lightChromeAccentHex.hex
                || base.hex == SelfwarePalette.darkChromeAccentHex.hex
            {
                return SelfwarePalette.lightChromeAccentInkHex
            }
            let worstLightBg = SelfwarePalette.lightPanelAltHex
            if wcagContrastRatio(base, worstLightBg) >= minRatio {
                return base
            }
            var lo = 0.0
            var hi = 1.0
            for _ in 0..<24 {
                let mid = 0.5 * (lo + hi)
                let candidate = HexColor(
                    red: base.red * mid,
                    green: base.green * mid,
                    blue: base.blue * mid,
                    hex: base.hex
                )
                if wcagContrastRatio(candidate, worstLightBg) >= minRatio {
                    lo = mid
                } else {
                    hi = mid
                }
            }
            let r = base.red * lo
            let g = base.green * lo
            let b = base.blue * lo
            return HexColor(red: r, green: g, blue: b, hex: formatHex(r: r, g: g, b: b))
        }
    }

    private static func formatHex(r: Double, g: Double, b: Double) -> String {
        let ri = max(0, min(255, Int((r * 255.0).rounded())))
        let gi = max(0, min(255, Int((g * 255.0).rounded())))
        let bi = max(0, min(255, Int((b * 255.0).rounded())))
        return String(format: "#%02X%02X%02X", ri, gi, bi)
    }

    /// Adaptive WCAG 2.1 AA foreground ink for `streamingMorphBanner` and `voiceStateBanner`.
    public func dynamicAccentInkColor(for colorScheme: ColorScheme) -> Color {
        if dynamicAccentHex == nil {
            return SelfwarePalette.chromeAccentInk
        }
        return Self.accessibleAccentInkHex(forAccentHex: dynamicAccentHex, colorScheme: colorScheme).swiftUIColor
    }

    /// Parses a custom `#RRGGBB` accent string if valid and non-empty; returns `nil` for default Steel-Cobalt.
    public static func parsedAccentHex(_ hex: String?) -> HexColor? {
        guard let raw = hex, !raw.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            return nil
        }
        let sentinel = HexColor(red: -1, green: -1, blue: -1, hex: "")
        let candidate = HexColor.parse(raw, fallback: sentinel)
        return candidate.hex.isEmpty ? nil : candidate
    }

    /// Prominent CTA / selected-row fill hex: preserves valid custom `accentHex`, and maps default Steel-Cobalt
    /// to `lightChromeAccentInkHex` (`#1D4ED8`) in Light mode and `darkChromeAccentHex` (`#60A5FA`) in Dark mode.
    public static func prominentFillHex(
        forAccentHex hex: String?,
        colorScheme: ColorScheme
    ) -> HexColor {
        if let parsed = parsedAccentHex(hex) {
            return parsed
        }
        return colorScheme == .dark
            ? SelfwarePalette.darkChromeAccentHex
            : SelfwarePalette.lightChromeAccentInkHex
    }

    /// Prominent CTA / selected-row SwiftUI fill/tint color (`SelfwarePalette.chromeAccentInk` when default).
    public static func prominentFillColor(forAccentHex hex: String?) -> Color {
        if let parsed = parsedAccentHex(hex) {
            return parsed.swiftUIColor
        }
        return SelfwarePalette.chromeAccentInk
    }

    /// WCAG 2.1 AA (`>= 4.5:1`) foreground ink (`#FFFFFF` vs `#0F172A` vs `#000000`) over `prominentFillHex(...)`.
    public static func accessibleProminentForegroundHex(
        forAccentHex hex: String?,
        colorScheme: ColorScheme
    ) -> HexColor {
        let bg = prominentFillHex(forAccentHex: hex, colorScheme: colorScheme)
        let white = HexColor(red: 1.0, green: 1.0, blue: 1.0, hex: "#FFFFFF")
        let darkInk = HexColor(red: 0.059, green: 0.090, blue: 0.165, hex: "#0F172A")
        let black = HexColor(red: 0.0, green: 0.0, blue: 0.0, hex: "#000000")
        let whiteRatio = wcagContrastRatio(white, bg)
        let darkRatio = wcagContrastRatio(darkInk, bg)
        if max(whiteRatio, darkRatio) >= 4.5 {
            return whiteRatio >= darkRatio ? white : darkInk
        }
        return black
    }

    /// SwiftUI foreground color maximizing true WCAG 2.1 AA contrast (`>= 4.5:1`) over `prominentFillColor(...)`.
    public static func accessibleProminentForeground(
        forAccentHex hex: String?,
        colorScheme: ColorScheme
    ) -> Color {
        accessibleProminentForegroundHex(forAccentHex: hex, colorScheme: colorScheme).swiftUIColor
    }

    /// Formats the peripheral audit summary strictly from the 5-condition measured OS socket
    /// witness gate (`StrictPrivacyLedgerValidator` + `SovereignOsSocketEgressEvaluator`), never
    /// printing `"air-gap verified"` from a hardcoded bool or unmeasured iOS sandbox state.
    public static func formatPeripheralAuditSummary(
        interfacesCount: Int,
        activeGrantsCount: Int,
        ledger: PrivacyLedger,
        airGapHardLock: Bool,
        sovereignLanPairingEnabled: Bool,
        isNativeLedgerBacked: Bool,
        socketTelemetry: SocketTelemetrySnapshot? = nil,
        uidTxBytes: Int64? = nil
    ) -> String {
        let postureSuffix: String = {
            let validation = StrictPrivacyLedgerValidator.validate(ledger: ledger)
            switch validation {
            case .violationBlocked:
                return "egress violation blocked"
            case .unknownBlocked:
                return isNativeLedgerBacked
                    ? "telemetry invalid (fail-closed)"
                    : "air-gap unmeasured (iOS sandbox)"
            case .verified(let validLedger):
                let hasNegativeUidSentinel = (uidTxBytes != nil && uidTxBytes! < 0)
                if (uidTxBytes ?? 0) > 0 {
                    return "egress violation blocked"
                }
                let lanTx = PrivacyLedgerView.singleSourceLanTxBytes(
                    ledger: validLedger,
                    socketTelemetry: socketTelemetry,
                    isNativeLedgerBacked: isNativeLedgerBacked
                )
                if !airGapHardLock || !validLedger.airGapLocked {
                    if sovereignLanPairingEnabled || validLedger.privacyMode == .allowPrivateLanPairing {
                        return (validation.hasMeasuredOsSocketProvenance && isNativeLedgerBacked && !hasNegativeUidSentinel)
                            ? "LAN mode (0 B cloud measured)"
                            : "LAN mode · OS socket unmeasured"
                    }
                    return (validation.hasMeasuredOsSocketProvenance && isNativeLedgerBacked && !hasNegativeUidSentinel)
                        ? "zero cloud egress (unlocked)"
                        : "core gate 0 B · OS socket unmeasured"
                }
                let strictlyMeasuredZero = !hasNegativeUidSentinel
                    && SovereignOsSocketEgressEvaluator.isStrictlyMeasuredZeroEgress(
                        ledger: validLedger,
                        isNativeLedgerBacked: isNativeLedgerBacked
                    )
                    && validation.hasMeasuredOsSocketProvenance
                    && lanTx == 0
                if strictlyMeasuredZero {
                    return "air-gap verified"
                }
                if isNativeLedgerBacked {
                    return lanTx > 0
                        ? "core gate 0 B cloud (LAN TX) · OS socket unmeasured"
                        : "core gate 0 B · OS socket unmeasured"
                }
                return "air-gap unmeasured (iOS sandbox)"
            }
        }()
        return "\(interfacesCount) interfaces probed · \(activeGrantsCount) active grants · \(postureSuffix)"
    }

    /// Passively probes Apple hardware peripherals and syncs zero-trust inventory with Rust core.
    public func refreshPeripheralAudit() {
        let inventoryJson = ApplePeripheralBridge.probeInventoryJson()
        peripheralInterfacesCount = ApplePeripheralBridge.allInterfaces.count
        guard let coreClient = client as? SelfwareCoreClient else {
            peripheralAuditSummary = "\(peripheralInterfacesCount) interfaces probed · deny-by-default · air-gap unmeasured (iOS sandbox)"
            return
        }
        _ = try? coreClient.updatePeripheralInventory(json: inventoryJson)
        if let freshLedger = try? coreClient.privacyLedger() {
            self.ledger = freshLedger
            self.isNativeLedgerBacked = !freshLedger.isFailClosedBlocked
        }
        if let auditJson = try? coreClient.peripheralAuditJson(),
           let data = auditJson.data(using: .utf8),
           let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        {
            let grants = (obj["active_grants"] as? [[String: Any]])?.count ?? 0
            peripheralAuditSummary = Self.formatPeripheralAuditSummary(
                interfacesCount: peripheralInterfacesCount,
                activeGrantsCount: grants,
                ledger: ledger,
                airGapHardLock: airGapHardLock,
                sovereignLanPairingEnabled: sovereignLanPairingEnabled,
                isNativeLedgerBacked: isNativeLedgerBacked,
                socketTelemetry: socketTelemetry,
                uidTxBytes: deviceConditions.snapshot.uidTxBytes
            )
        } else {
            peripheralAuditSummary = "\(peripheralInterfacesCount) interfaces probed · deny-by-default · air-gap unmeasured (iOS sandbox)"
        }
        refreshPeripheralControls(appId: selectedPeripheralScopeAppId, syncInventory: false)
    }

    /// Refreshes per-interface toggle states and builds the live device-specific endpoint prompt.
    public func refreshPeripheralControls(appId: String? = nil, syncInventory: Bool = true) {
        let scope = appId ?? selectedPeripheralScopeAppId
        selectedPeripheralScopeAppId = scope
        guard let coreClient = client as? SelfwareCoreClient else { return }
        if syncInventory {
            _ = try? coreClient.updatePeripheralInventory(json: ApplePeripheralBridge.probeInventoryJson())
        }
        let scopedArg: String? = (scope == "*" || scope.isEmpty) ? nil : scope
        if let togglesRes = try? coreClient.getInterfaceToggles(appId: scopedArg) {
            interfaceToggles = togglesRes.interfaces
        }
        let mapJson = ApplePeripheralBridge.probeDeviceServiceMapJson()
        if let promptRes = try? coreClient.buildDevicePrompt(capabilityMapJson: mapJson, appId: scopedArg) {
            devicePromptResult = promptRes
        }
    }

    public func selectPeripheralScope(appId: String) {
        selectedPeripheralScopeAppId = appId
        refreshPeripheralControls(appId: appId, syncInventory: false)
    }

    public func setInterfaceEnabled(appId: String, interfaceId: String, enabled: Bool) {
        guard let coreClient = client as? SelfwareCoreClient else { return }
        let scopedArg: String? = (appId == "*" || appId.isEmpty) ? nil : appId
        do {
            _ = try coreClient.setInterfaceEnabled(appId: scopedArg, interfaceId: interfaceId, enabled: enabled)
            if !enabled {
                if let aid = scopedArg {
                    _ = try? coreClient.revokePeripherals(appId: "\(aid):\(interfaceId)")
                } else {
                    _ = try? coreClient.revokePeripherals(appId: "*:\(interfaceId)")
                }
            }
            refreshPeripheralAudit()
        } catch {
            lastOperationError = error.localizedDescription
            statusMessage = error.localizedDescription
        }
    }

    public func grantPeripheralInterface(appId: String, interfaceId: String) {
        guard let coreClient = client as? SelfwareCoreClient else { return }
        let targetApp = (appId == "*" || appId.isEmpty) ? "default_micro_app" : appId
        do {
            _ = try coreClient.setInterfaceEnabled(appId: targetApp, interfaceId: interfaceId, enabled: true)
            let grantObj: [String: Any] = [
                "app_id": targetApp,
                "interface": interfaceId,
                "scope": ["kind": "foreground_session"],
                "granted_at_ms": ApplePeripheralBridge.currentEpochMs(),
                "user_confirmed": true,
            ]
            if let data = try? JSONSerialization.data(withJSONObject: grantObj),
               let grantJson = String(data: data, encoding: .utf8)
            {
                _ = try coreClient.authorizePeripheralGrant(json: grantJson)
            }
            triggerPeripheralPulse("\(targetApp):\(interfaceId)")
            refreshPeripheralAudit()
        } catch {
            lastOperationError = error.localizedDescription
            statusMessage = error.localizedDescription
        }
    }

    public func revokePeripheralInterface(appId: String, interfaceId: String) {
        guard let coreClient = client as? SelfwareCoreClient else { return }
        let scopedArg: String? = (appId == "*" || appId.isEmpty) ? nil : appId
        do {
            if let aid = scopedArg {
                _ = try coreClient.revokePeripherals(appId: "\(aid):\(interfaceId)")
            } else {
                _ = try coreClient.revokePeripherals(appId: "*:\(interfaceId)")
            }
            _ = try coreClient.setInterfaceEnabled(appId: scopedArg, interfaceId: interfaceId, enabled: false)
            activePeripheralName = nil
            refreshPeripheralAudit()
        } catch {
            lastOperationError = error.localizedDescription
            statusMessage = error.localizedDescription
        }
    }

    public func triggerGlobalRevokeAllKillSwitch() {
        guard let coreClient = client as? SelfwareCoreClient else { return }
        isVerifyingFormalAirlock = true
        activeWaitingDetail = "Revoking all hardware peripheral grants & auditing air-gap posture..."
        defer {
            isVerifyingFormalAirlock = false
            activeWaitingDetail = nil
        }
        do {
            let receipt = try coreClient.revokePeripheralsTyped(appId: nil)
            _ = try coreClient.setInterfaceEnabled(appId: nil, interfaceId: "*", enabled: false)
            activePeripheralName = nil
            lastKillSwitchReceipt = "Kill-Switch executed: revoked \(receipt.revokedCount) grant(s), remaining=\(receipt.remainingGrants), egress=\(receipt.cloudEgressBytes) B."
            statusMessage = lastKillSwitchReceipt
            refreshPeripheralAudit()
        } catch {
            lastOperationError = error.localizedDescription
            statusMessage = error.localizedDescription
        }
    }

    /// Runs an explicit local privacy airlock & peripheral formal audit while surfacing `.celestialOrrery`.
    public func runPrivacyAirlockVerification() {
        isVerifyingFormalAirlock = true
        activeWaitingDetail = "Verifying 0 B cloud egress ledger & peripheral zero-trust airlock..."
        Task { @MainActor [weak self] in
            guard let self else { return }
            defer {
                self.isVerifyingFormalAirlock = false
                self.activeWaitingDetail = nil
            }
            self.refreshFromCore()
            self.refreshPeripheralAudit()
        }
    }

    /// Probes live Apple hardware metrics and evaluates all 10 pinned 4 GB & MedGemma 2 E4B models off `@MainActor`.
    public func evaluateModelCompatibility(verifySha256: Bool = true) {
        Task { [weak self] in
            await self?.evaluateModelCompatibilityAsync(verifySha256: verifySha256)
        }
    }

    @discardableResult
    public func evaluateModelCompatibilityAsync(verifySha256: Bool = true) async -> ModelCompatibilityReport? {
        guard let coreClient = client as? SelfwareCoreClient else { return nil }
        let capturedEpoch = privacyEpoch
        let targetModelsDir = modelsDirectory
        let maxCtx = coreClient.maxContext
        let exec = backgroundExecutor
        let report = try? await exec.run {
            let overrideJson = ApplePeripheralBridge.probeCompatibilityProbeOverrideJson(verifySha256: verifySha256)
            return try coreClient.evaluateModelCompatibility(
                probeOverrideJson: overrideJson,
                modelsDir: targetModelsDir,
                contextLen: maxCtx
            )
        }
        guard privacyEpoch == capturedEpoch else { return nil }
        if let report {
            modelCompatibilityReport = report
        }
        return report
    }

    /// Refreshes the 6 sovereign medical templates and routes the active clinical model tier.
    public func refreshMedicalTemplates() {
        guard let coreClient = client as? SelfwareCoreClient else { return }
        if let list = try? coreClient.listMedicalTemplates() {
            medicalTemplates = list.templates
            medicalTemplatesDisclaimer = list.haiDefDisclaimer
        }
        if let tier = try? coreClient.selectClinicalModelTier(probeJson: Self.clinicalTierProbeJson()) {
            clinicalModelTierDecision = tier
        }
    }

    public func launchMedicalTemplate(_ template: MedicalTemplateSummary) {
        handleUserInstruction(template.appId)
    }

    private static func clinicalTierProbeJson() -> String {
        let totalRamMb = ProcessInfo.processInfo.physicalMemory / (1024 * 1024)
        let thermal = ApplePeripheralBridge.currentThermalStateLabel()
        var obj: [String: Any] = [
            "total_ram_mb": totalRamMb,
            "thermal_state": thermal,
            "thermal_measured": thermal != "unmeasured",
        ]
        #if targetEnvironment(simulator)
        obj["platform"] = "ios_simulator"
        #elseif os(iOS)
        obj["platform"] = "ios"
        if let jetsam = ApplePeripheralBridge.probeJetsamAvailableMemoryMb() {
            obj["jetsam_available_ram_mb"] = jetsam
            obj["available_ram_mb"] = jetsam
            obj["ram_available_measured"] = true
        } else {
            obj["ram_available_measured"] = false
        }
        #else
        obj["platform"] = "macos"
        #endif
        if let data = try? JSONSerialization.data(withJSONObject: obj, options: [.sortedKeys]),
           let text = String(data: data, encoding: .utf8)
        {
            return text
        }
        return "{\"platform\":\"macos\"}"
    }

    public var isNeuralLiveActive: Bool {
        inferenceMode == .neuralLive
    }

    public var isThermalThrottled: Bool {
        LiquidSubstrateMotion.isThermalThrottled(thermalLevel)
    }

    public var airGapStatus: AirGapStatusState {
        if ledger.isFailClosedBlocked || ledger.ledgerDegraded {
            return AirGapStatusState(
                heroLabel: "UNKNOWN / BLOCKED",
                heroLevel: .blocked,
                ledgerLabel: "UNKNOWN / BLOCKED",
                ledgerLevel: .blocked
            )
        }
        let rawUidTxBytes = deviceConditions.snapshot.uidTxBytes
        let hasNegativeUidSentinel = (rawUidTxBytes != nil && rawUidTxBytes! < 0)
        let strictMeasuredZero = !hasNegativeUidSentinel
            && ledger.airGapLocked
            && SovereignOsSocketEgressEvaluator.isStrictlyMeasuredZeroEgress(
                ledger: ledger,
                isNativeLedgerBacked: isNativeLedgerBacked
            )
        let resolvedUidTxBytes: Int64? = {
            if let rawUidTxBytes {
                return rawUidTxBytes >= 0 ? rawUidTxBytes : nil
            }
            return strictMeasuredZero ? 0 : nil
        }()
        return Self.resolveAirGapStatus(
            airGapHardLock: airGapHardLock,
            sovereignLanPairingEnabled: sovereignLanPairingEnabled,
            cloudBytesSent: ledger.cloudBytesSent,
            lanBytesSent: PrivacyLedgerView.singleSourceLanTxBytes(
                ledger: ledger,
                socketTelemetry: socketTelemetry,
                isNativeLedgerBacked: isNativeLedgerBacked
            ),
            uidTxBytes: resolvedUidTxBytes,
            hasLiveLedger: isNativeLedgerBacked && strictMeasuredZero && ledger.airGapLocked
        )
    }

    /// Pure fail-closed Air-Gap status resolver (`AGENTS.md` Rule 3).
    /// Only returns `.verified` when hard-locked, backed by a live native ledger, AND both
    /// in-process ledger bytes and OS-level `uidTxBytes` are measured at exactly `0`.
    nonisolated public static func resolveAirGapStatus(
        airGapHardLock: Bool,
        sovereignLanPairingEnabled: Bool,
        cloudBytesSent: UInt64,
        lanBytesSent: UInt64,
        uidTxBytes: Int64?,
        hasLiveLedger: Bool = true
    ) -> AirGapStatusState {
        if cloudBytesSent > 0 || (uidTxBytes ?? -1) > 0 {
            return AirGapStatusState(
                heroLabel: "AIR-GAP · EGRESS DETECTED",
                heroLevel: .blocked,
                ledgerLabel: "UNEXPECTED EGRESS",
                ledgerLevel: .blocked
            )
        }

        if !airGapHardLock {
            if sovereignLanPairingEnabled {
                return AirGapStatusState(
                    heroLabel: "LOCAL LAN ENABLED",
                    heroLevel: .info,
                    ledgerLabel: "LOCAL LAN ONLY",
                    ledgerLevel: .info
                )
            }
            return AirGapStatusState(
                heroLabel: "AIR-GAP UNLOCKED",
                heroLevel: .partial,
                ledgerLabel: "ZERO CLOUD EGRESS",
                ledgerLevel: .partial
            )
        }

        if hasLiveLedger, cloudBytesSent == 0, lanBytesSent == 0, uidTxBytes == 0 {
            return AirGapStatusState(
                heroLabel: "AIR-GAP · 0 B CLOUD",
                heroLevel: .verified,
                ledgerLabel: "AIR-GAP VERIFIED",
                ledgerLevel: .verified
            )
        }

        if lanBytesSent > 0 {
            return AirGapStatusState(
                heroLabel: "AIR-GAP LOCKED · LAN TX",
                heroLevel: .partial,
                ledgerLabel: "ZERO CLOUD EGRESS",
                ledgerLevel: .partial
            )
        }

        return AirGapStatusState(
            heroLabel: "HARD-LOCKED · OS TX UNMEASURED",
            heroLevel: .partial,
            ledgerLabel: "HARD-LOCKED (UNMEASURED)",
            ledgerLevel: .partial
        )
    }

    /// True while a voice command is actively thinking, routing, or morphing a micro-app locally.
    public var isVoiceCommandRunning: Bool {
        if isMorphing { return true }
        switch voiceEngine.state {
        case .routingIntent, .buildingMicroApp:
            return true
        default:
            return false
        }
    }

    /// True while any of the 6 sovereign local runtime waiting/processing phases is active.
    public var isProcessing: Bool {
        isVoiceCommandRunning
            || isHydratingModels
            || isPqSigningOrExporting
            || isVerifyingFormalAirlock
            || isVisionOrSensorCapturing
            || isAppBuildingOrMigrating
    }

    /// True strictly when a live native ledger receipt is active, fail-closed clean, and measured at `0 B`
    /// with `osSocketPosture == "measured_zero"`, `txAccountingBasis == "measured"`, and `!ledgerDegraded` (`P0 #2`).
    public var isMeasuredZeroEgressActive: Bool {
        Self.isMeasuredZeroCloudEgress(
            airGapHardLock: airGapHardLock,
            isNativeLedgerBacked: isNativeLedgerBacked,
            ledger: ledger
        )
    }

    nonisolated public static func isMeasuredZeroCloudEgress(
        airGapHardLock: Bool,
        isNativeLedgerBacked: Bool,
        ledger: PrivacyLedger,
        osSocketPostureOverride: String? = nil,
        txAccountingBasisOverride: String? = nil,
        ledgerDegradedOverride: Bool? = nil
    ) -> Bool {
        airGapHardLock
            && ledger.airGapLocked
            && SovereignOsSocketEgressEvaluator.isStrictlyMeasuredZeroEgress(
                ledger: ledger,
                isNativeLedgerBacked: isNativeLedgerBacked,
                osSocketPostureOverride: osSocketPostureOverride,
                txAccountingBasisOverride: txAccountingBasisOverride,
                ledgerDegradedOverride: ledgerDegradedOverride
            )
    }

    nonisolated public static func resolvePrivacyFooterTelemetry(
        airGapHardLock: Bool,
        isNativeLedgerBacked: Bool,
        ledger: PrivacyLedger,
        activeTransferCount: Int,
        osSocketPostureOverride: String? = nil,
        txAccountingBasisOverride: String? = nil,
        ledgerDegradedOverride: Bool? = nil
    ) -> (badgeLabel: String, badgeLevel: HonestStatusBadge.Level, detailText: String) {
        if ledger.isFailClosedBlocked {
            return (
                badgeLabel: "UNKNOWN / BLOCKED",
                badgeLevel: .blocked,
                detailText: "CORE: UNKNOWN / BLOCKED · active_transfers=\(activeTransferCount) · OS SOCKET: \(SovereignOsSocketEgressEvaluator.unmeasuredIosSandboxBadge)"
            )
        }
        if isNativeLedgerBacked && ledger.cloudBytesMeasured && ledger.cloudBytesSent > 0 {
            let formatted = PrivacyLedgerView.formatByteCount(ledger.cloudBytesSent)
            return (
                badgeLabel: "EGRESS · \(formatted)",
                badgeLevel: .blocked,
                detailText: "CORE: \(formatted) · active_transfers=\(activeTransferCount) · OS SOCKET: \(SovereignOsSocketEgressEvaluator.unmeasuredIosSandboxBadge)"
            )
        }
        let strictMeasuredZero = SovereignOsSocketEgressEvaluator.isStrictlyMeasuredZeroEgress(
            ledger: ledger,
            isNativeLedgerBacked: isNativeLedgerBacked,
            osSocketPostureOverride: osSocketPostureOverride,
            txAccountingBasisOverride: txAccountingBasisOverride,
            ledgerDegradedOverride: ledgerDegradedOverride
        )
        let osPosture = SovereignOsSocketEgressEvaluator.extractOsSocketPosture(
            from: ledger,
            explicitOverride: osSocketPostureOverride
        )
        let isDegraded = SovereignOsSocketEgressEvaluator.extractLedgerDegraded(
            from: ledger,
            explicitOverride: ledgerDegradedOverride
        )
        if strictMeasuredZero {
            return (
                badgeLabel: airGapHardLock ? "AIR-GAP · MEASURED 0\u{00A0}B" : "LAN WINDOW · MEASURED 0\u{00A0}B",
                badgeLevel: airGapHardLock ? .verified : .info,
                detailText: "CORE: Measured 0 B · active_transfers=\(activeTransferCount) · OS SOCKET: MEASURED 0 B"
            )
        }
        if isDegraded {
            return (
                badgeLabel: "LEDGER DEGRADED · UNMEASURED",
                badgeLevel: .partial,
                detailText: "CORE: Degraded · active_transfers=\(activeTransferCount) · OS SOCKET: \(SovereignOsSocketEgressEvaluator.unmeasuredIosSandboxBadge)"
            )
        }
        if SovereignOsSocketEgressEvaluator.isIosOsSocketMeasurementUnsupported(
            ledger: ledger,
            isNativeLedgerBacked: isNativeLedgerBacked,
            osSocketPostureOverride: osSocketPostureOverride,
            ledgerDegradedOverride: ledgerDegradedOverride
        ) && osPosture == "unmeasured" {
            return (
                badgeLabel: airGapHardLock
                    ? SovereignOsSocketEgressEvaluator.unsupportedPlatformFooterBadge
                    : SovereignOsSocketEgressEvaluator.unsupportedPlatformLanFooterBadge,
                badgeLevel: airGapHardLock ? .partial : .info,
                detailText: "CORE GATE: 0 B · OS SOCKET: UNSUPPORTED_PLATFORM (iOS lacks per-UID kernel socket counters) · active_transfers=\(activeTransferCount)"
            )
        }
        return (
            badgeLabel: SovereignOsSocketEgressEvaluator.unmeasuredIosSandboxBadge,
            badgeLevel: .partial,
            detailText: "CORE: Unmeasured · active_transfers=\(activeTransferCount) · OS SOCKET: \(SovereignOsSocketEgressEvaluator.unmeasuredIosSandboxBadge)"
        )
    }

    /// Active artistic flowy waiting context routed via `SovereignLoadingRouter`, or `nil` when idle.
    public var activeWaitingContext: SovereignWaitingContext? {
        SovereignLoadingRouter.resolveActiveContext(
            isHydratingModels: isHydratingModels,
            isVoiceCommandRunning: isVoiceCommandRunning,
            isPqSigningOrExporting: isPqSigningOrExporting,
            isVerifyingFormalAirlock: isVerifyingFormalAirlock,
            isVisionOrSensorCapturing: isVisionOrSensorCapturing,
            isAppBuildingOrMigrating: isAppBuildingOrMigrating,
            activePrompt: morphPrompt.isEmpty ? nil : morphPrompt,
            detailSubtitle: activeWaitingDetail,
            loadedMiB: modelHydrationLoadedMiB,
            totalMiB: modelHydrationTotalMiB,
            zeroEgressVerified: isMeasuredZeroEgressActive,
            osSocketPosture: ledger.osSocketPosture,
            txAccountingBasis: ledger.txAccountingBasis,
            ledgerDegraded: ledger.ledgerDegraded,
            isNativeLedgerBacked: isNativeLedgerBacked,
            isCancellable: isVoiceCommandRunning
        )
    }

    /// Updates measured model hydration bytes honestly; passes `nil` when indeterminate.
    public func updateModelHydrationProgress(loadedMiB: Double?, totalMiB: Double?) {
        if let loaded = loadedMiB, let total = totalMiB,
           loaded.isFinite, total.isFinite, loaded >= 0.0, total > 0.0
        {
            modelHydrationLoadedMiB = loaded
            modelHydrationTotalMiB = total
        } else {
            modelHydrationLoadedMiB = nil
            modelHydrationTotalMiB = nil
        }
    }

    /// Returns true strictly when at least one local model payload file exists on disk to hydrate.
    public static func hasHydratableModelPayloads(in directory: URL) -> Bool {
        guard let entries = try? FileManager.default.contentsOfDirectory(
            at: directory,
            includingPropertiesForKeys: [.isRegularFileKey]
        ) else {
            return false
        }
        let modelExts: Set<String> = ["gguf", "onnx", "onnx_data", "safetensors", "bin"]
        return entries.contains { url in
            modelExts.contains(url.pathExtension.lowercased())
        }
    }

    /// Pulses the emerald `KV REUSE ⚡` indicator after a warm KV prefix hit, then settles gracefully.
    public func triggerKvReusePulse(reusedTokens: Int, durationSeconds: Double = 2.6) {
        lastReusedPrefixTokens = max(0, reusedTokens)
        kvReuseRelaxTask?.cancel()
        guard lastReusedPrefixTokens > 0 else {
            kvReusePulseActive = false
            return
        }
        kvReusePulseActive = true
        let sleepMs = max(300, Int((durationSeconds * 1000.0).rounded()))
        kvReuseRelaxTask = Task { @MainActor [weak self] in
            try? await Task.sleep(for: .milliseconds(sleepMs))
            guard !Task.isCancelled, let self else { return }
            self.kvReusePulseActive = false
        }
    }

    // MARK: - 3-Persona & 6-State Expression Hooks

    /// Switches the active on-device persona (`elaine_fox`, `neon`, `sable`) and syncs Rust FFI state.
    public func setAppearanceMode(_ mode: SubstrateAppearanceMode, defaults: UserDefaults = .standard) {
        appearanceMode = mode
        mode.persist(defaults: defaults)
        if let prefTheme = mode.rustUserPrefThemeValue, let activeClient = client as? SelfwareCoreClient {
            let req = #"{"op":"set","key":"theme","value":"\#(prefTheme)"}"#
            Task.detached(priority: .utility) {
                _ = try? activeClient.userPrefsJson(requestJson: req)
            }
        }
    }

    public func cycleAppearanceMode(defaults: UserDefaults = .standard) {
        setAppearanceMode(appearanceMode.nextMode, defaults: defaults)
    }

    /// Immediate 2-state Day ↔ Night toggle for the quick appearance pill so every tap visibly flips polarity.
    public func toggleDayNight(systemColorScheme: ColorScheme, defaults: UserDefaults = .standard) {
        setAppearanceMode(appearanceMode.quickToggled(systemColorScheme: systemColorScheme), defaults: defaults)
    }

    public func setPersona(_ personaId: PersonaId) {
        activePersona = personaId
        if let updated = try? client?.setPersona(personaId) {
            activePersonaProfile = updated
        } else {
            activePersonaProfile = SelfwarePersonaFallback.profile(for: personaId)
        }
    }

    public var activePersonaSystemPrePrompt: String {
        PhiPersonaVoiceHook.systemPrePrompt(for: activePersona, client: client)
    }

    public var activePersonaToneHint: String {
        PhiPersonaVoiceHook.toneHint(for: activePersona, client: client)
    }

    /// Maps current live substrate state onto the canonical 6-state `MascotExpressionState`.
    public func derivedMascotExpressionState(isPrivacyTab: Bool = false) -> MascotExpressionState {
        #if DEBUG
        if let preview = debugPreviewExpressionOverride {
            return preview
        }
        #endif
        if isPrivacyTab {
            if lastOperationError != nil || ledger.cloudBytesSent > 0 {
                return .skepticalError
            }
            return .idle
        }
        return derivedPhiMood(isPrivacyTab: isPrivacyTab).expressionState
    }

    /// Renders bounded contextual under-mascot copy (`caption`, `compactHint`, `voiceAck`) via Rust FFI or fallback.
    public func currentPersonaCopy(
        screen: MascotScreenContext,
        state: MascotExpressionState? = nil,
        userTranscript: String? = nil
    ) -> PersonaCopyOutput {
        let resolvedState = state ?? derivedMascotExpressionState(isPrivacyTab: screen == .privacy)
        let context = PersonaCopyContext(
            personaId: activePersona,
            screen: screen,
            state: resolvedState,
            activeAppTitle: activeApp?.name,
            activePeripheral: activePeripheralName,
            userTranscript: userTranscript,
            isAirgapped: airGapHardLock,
            isNeuralLive: isNeuralLiveActive
        )
        if let client, let output = try? client.renderPersonaCopy(context) {
            return output
        }
        return SelfwareCoreClient.renderPersonaCopyOrFallback(context, activePersona: activePersona)
    }

    /// Derives Phi the Fox's live mood from the active tab, morph state, voice state, peripherals, and outcomes.
    public func derivedPhiMood(isPrivacyTab: Bool = false) -> PhiMood {
        #if DEBUG
        if let preview = debugPreviewExpressionOverride {
            return PhiMood.from(expressionState: preview)
        }
        #endif
        return Self.derivePhiMood(
            isPrivacyTab: isPrivacyTab,
            isMorphing: isMorphing,
            morphStreamPreview: morphStreamPreview,
            voiceState: voiceEngine.state,
            recentSuccessActive: recentSuccessActive,
            hasError: lastOperationError != nil,
            isPeripheralActive: activePeripheralName != nil,
            isEurekaActive: recentEurekaActive
        )
    }

    /// Pure deterministic mood resolver for Phi the Fox across all substrate states.
    public static func derivePhiMood(
        isPrivacyTab: Bool,
        isMorphing: Bool,
        morphStreamPreview: String,
        voiceState: VoiceGuideState,
        recentSuccessActive: Bool,
        hasError: Bool,
        isPeripheralActive: Bool = false,
        isEurekaActive: Bool = false
    ) -> PhiMood {
        if isPrivacyTab {
            return .guard
        }
        if isMorphing {
            return morphStreamPreview.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? .evolve : .flow
        }
        switch voiceState {
        case .listening(_, let partial):
            return partial.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? .greeting : .curious
        case .requestingPermission:
            return .greeting
        case .routingIntent:
            return .thinking
        case .buildingMicroApp(_, let streamed):
            return streamed.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? .evolve : .flow
        case .error, .unavailableOnDevice:
            return .error
        case .speaking:
            return recentSuccessActive ? .success : .greeting
        case .idle:
            if hasError {
                return .error
            }
            if isEurekaActive {
                return .spark
            }
            if recentSuccessActive {
                return .success
            }
            if isPeripheralActive {
                return .curious
            }
            return .idle
        }
    }

    /// Briefly highlights an active hardware peripheral grant (`activePeripheral` -> `.curious`), then relaxes.
    public func triggerPeripheralPulse(_ name: String, durationSeconds: Double = 3.0) {
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            activePeripheralName = nil
            return
        }
        activePeripheralName = trimmed
        peripheralRelaxTask?.cancel()
        let sleepMs = max(250, Int((durationSeconds * 1000.0).rounded()))
        peripheralRelaxTask = Task { @MainActor [weak self] in
            try? await Task.sleep(for: .milliseconds(sleepMs))
            guard !Task.isCancelled, let self else { return }
            self.activePeripheralName = nil
        }
    }

    /// Briefly celebrates a breakthrough morph with `.spark` (Eureka), then relaxes cleanly.
    public func triggerEurekaPulse(durationSeconds: Double = 3.5) {
        lastOperationError = nil
        recentEurekaActive = true
        eurekaRelaxTask?.cancel()
        let sleepMs = max(250, Int((durationSeconds * 1000.0).rounded()))
        eurekaRelaxTask = Task { @MainActor [weak self] in
            try? await Task.sleep(for: .milliseconds(sleepMs))
            guard !Task.isCancelled, let self else { return }
            self.recentEurekaActive = false
        }
    }

    /// Briefly celebrates a completed morph or widget action with `.success`, then auto-relaxes to `.idle`.
    public func triggerSuccessPulse(durationSeconds: Double = 3.5) {
        lastOperationError = nil
        recentSuccessActive = true
        SelfwareHaptics.milestoneVerified()
        successRelaxTask?.cancel()
        let sleepMs = max(250, Int((durationSeconds * 1000.0).rounded()))
        successRelaxTask = Task { @MainActor [weak self] in
            try? await Task.sleep(for: .milliseconds(sleepMs))
            guard !Task.isCancelled, let self else { return }
            self.recentSuccessActive = false
        }
    }

    /// Honest compute badge strictly reflecting what the Rust mobile runtime verified and executed.
    public var activeComputeBackendLabel: String {
        guard isNeuralLiveActive else {
            return "OFFLINE DETERMINISTIC"
        }
        let backend = modelsReport?.backend.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if backend.lowercased().contains("metal") {
            return "NEURAL LIVE (METAL)"
        }
        if !backend.isEmpty {
            return "NEURAL LIVE (\(backend.uppercased()))"
        }
        return "NEURAL LIVE"
    }

    public var honestInferenceBadgeLabel: String {
        guard isNeuralLiveActive else {
            return InferenceMode.offlineDeterministic.displayBadge
        }
        let backend = modelsReport?.backend.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if backend.lowercased().contains("metal") {
            return "Neural Live (FunctionGemma + LFM3 Metal)"
        }
        if !backend.isEmpty {
            return "Neural Live (FunctionGemma + LFM3 · \(backend))"
        }
        return InferenceMode.neuralLive.displayBadge
    }

    /// Calls `sw_mobile_load_models(handle, models_dir_utf8)` off `@MainActor` via `SubstrateBackgroundExecutor`.
    public func loadLocalModels(explicitReload: Bool = false) {
        guard let client else { return }
        let dir = modelsDirectory
        let shouldSurfaceCanvas = explicitReload || Self.hasHydratableModelPayloads(in: dir)
        if shouldSurfaceCanvas {
            isHydratingModels = true
            modelHydrationLoadedMiB = nil
            modelHydrationTotalMiB = nil
        }
        let exec = backgroundExecutor
        let capturedPrivacyEpoch = privacyEpoch

        Task { [weak self] in
            do {
                let (report, updatedLedger) = try await exec.run {
                    let loaded = try client.loadModels(modelsDir: dir)
                    let led = try? client.privacyLedger()
                    return (loaded, led)
                }
                guard let self else { return }
                self.isHydratingModels = false
                self.modelHydrationLoadedMiB = nil
                self.modelHydrationTotalMiB = nil
                guard self.privacyEpoch == capturedPrivacyEpoch else { return }
                self.modelsReport = report
                self.inferenceMode = report.isNeuralLiveReady ? .neuralLive : .offlineDeterministic
                if let updatedLedger {
                    self.ledger = updatedLedger
                    self.isNativeLedgerBacked = !updatedLedger.isFailClosedBlocked
                }
            } catch {
                guard let self else { return }
                self.isHydratingModels = false
                self.modelHydrationLoadedMiB = nil
                self.modelHydrationTotalMiB = nil
                guard self.privacyEpoch == capturedPrivacyEpoch else { return }
                self.inferenceMode = .offlineDeterministic
                self.statusMessage = error.localizedDescription
            }
        }
    }

    /// Real async transactional pairing (`POST /api/mesh/pair` + desktop Ed25519 signature verification).
    /// Constructing a local payload NEVER marks `pairedEndpoint` complete (`P0 #3`)!
    public func pairDesktopLanNodeAsync(uri: String) async -> Result<String, Error> {
        guard !airGapHardLock, !airGapController.isHardLocked else {
            return .failure(MeshProtocolError.airGapHardLocked)
        }
        switch await controlPlaneStore.pairDesktopNode(pairingUri: uri) {
        case .success(let ack):
            refreshSocketTelemetry()
            return .success(
                "Verified LAN pair with \(controlPlaneStore.pairedEndpoint ?? "LAN") (desktop fp \(ack.desktopFingerprintHex.prefix(12))…)"
            )
        case .failure(let error):
            refreshSocketTelemetry()
            return .failure(error)
        }
    }

    /// Explicitly clears all paired mesh session, pending approval, and cached health/offload/vault-sync state (`P1 #8`).
    public func unpairDesktopLanNode() {
        controlPlaneStore.clearPairedSession()
        refreshSocketTelemetry()
    }

    /// Uploads a real sealed `SWMV\x01` encrypted vault snapshot from `vaultDirectory/apps/<appId>/`
    /// to desktop `POST /api/mesh/vault/sync`, or fails closed honestly without synthesizing zero-byte placeholders (`P1 #5`).
    public func syncActiveEncryptedVaultDeltaToDesktop() async -> Result<MeshVaultSyncAckEnvelope, Error> {
        let missingMessage =
            "Vault sync refused: no sealed SWMV encrypted vault snapshot available (placeholder ciphertext disabled)."
        let candidateApps = ([activeApp].compactMap { $0 } + apps).filter { app in
            app.appId != "burnable_confidant" && MeshProtocolSchemas.isValidVaultAppSlug(app.appId)
        }
        guard let targetApp = candidateApps.first else {
            controlPlaneStore.recordVaultSyncUnavailable(missingMessage)
            return .failure(MeshProtocolError.invalidEndpoint(missingMessage))
        }
        let appId = targetApp.appId.trimmingCharacters(in: .whitespacesAndNewlines)
        let version = UInt64(max(1, targetApp.version))
        let fm = FileManager.default
        let appsRoot = vaultDirectory.appendingPathComponent("apps", isDirectory: true).resolvingSymlinksInPath()
        let appVaultDir = appsRoot.appendingPathComponent(appId, isDirectory: true)
        let resolvedAppDir = appVaultDir.resolvingSymlinksInPath()
        guard resolvedAppDir.path.hasPrefix(appsRoot.path + "/") else {
            controlPlaneStore.recordVaultSyncUnavailable(missingMessage)
            return .failure(MeshProtocolError.invalidEndpoint(missingMessage))
        }
        let candidates: [(kind: String, url: URL)] = [
            ("data", resolvedAppDir.appendingPathComponent("data.enc", isDirectory: false)),
            ("bundle", resolvedAppDir.appendingPathComponent("bundle.enc", isDirectory: false)),
        ]
        var selectedBlob: (kind: String, data: Data)? = nil
        for candidate in candidates {
            guard fm.fileExists(atPath: candidate.url.path),
                  let values = try? candidate.url.resourceValues(forKeys: [.isRegularFileKey, .isSymbolicLinkKey, .fileSizeKey]),
                  values.isSymbolicLink != true,
                  values.isRegularFile == true,
                  let size = values.fileSize,
                  size >= MeshProtocolSchemas.minSwmvBlobBytes,
                  size <= MeshProtocolSchemas.maxSwmvBlobBytes,
                  let rawData = try? Data(contentsOf: candidate.url),
                  MeshProtocolSchemas.isValidEncryptedSwmvBlob(rawData)
            else {
                continue
            }
            selectedBlob = (candidate.kind, rawData)
            break
        }
        guard let sealed = selectedBlob else {
            controlPlaneStore.recordVaultSyncUnavailable(missingMessage)
            return .failure(MeshProtocolError.invalidEndpoint(missingMessage))
        }
        let result = await controlPlaneStore.syncEncryptedVaultDeltaToDesktop(
            appId: appId,
            artifactKind: sealed.kind,
            version: version,
            encryptedSwmvBlob: sealed.data,
            airGapHardLock: airGapHardLock
        )
        refreshSocketTelemetry()
        return result
    }

    /// Synchronous pairing entry point fails closed because real pairing requires async HTTP 200 + desktop Ed25519 signature verification (`P0 #3`).
    public func pairDesktopLanNode(uri: String) -> Result<String, Error> {
        .failure(
            MeshProtocolError.desktopSignatureInvalid(
                "Synchronous local handshake construction cannot mark a node paired; use async HTTP /api/mesh/pair verification."
            )
        )
    }

    /// Validates canonical `appId` format (`1...64` ASCII `[A-Za-z0-9_-]`, starting with alphanumeric, zero traversal/separator chars).
    nonisolated public static func isValidMicroAppId(_ rawAppId: String) -> Bool {
        let trimmed = rawAppId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty,
              trimmed == rawAppId,
              trimmed.count <= 64,
              !trimmed.contains(".."),
              let first = trimmed.unicodeScalars.first,
              ((first.value >= 0x30 && first.value <= 0x39)
                  || (first.value >= 0x41 && first.value <= 0x5A)
                  || (first.value >= 0x61 && first.value <= 0x7A))
        else {
            return false
        }
        return trimmed.unicodeScalars.allSatisfy { scalar in
            (scalar.value >= 0x30 && scalar.value <= 0x39)
                || (scalar.value >= 0x41 && scalar.value <= 0x5A)
                || (scalar.value >= 0x61 && scalar.value <= 0x7A)
                || scalar.value == 0x5F
                || scalar.value == 0x2D
        }
    }

    /// Executes the real async transactional `POST /api/mesh/approvals/:id/decide` flow with hardware biometric
    /// assertion and cryptographically verified `MeshDecideAckEnvelope` (`P0 #2` & `P0 #3` — replacing the legacy `nil` blocker).
    @discardableResult
    public func submitRemoteApprovalDecision(
        approval: MobilePendingApproval,
        decision: String,
        modifyNote: String? = nil
    ) async -> Result<MeshDecideAckEnvelope, Error> {
        let outcome = await controlPlaneStore.submitApprovalDecision(
            for: approval,
            decision: decision,
            modifyNote: modifyNote
        )
        refreshSocketTelemetry()
        return outcome
    }

    public func refreshFromCore() {
        guard let client else {
            isNativeLedgerBacked = false
            statusMessage = "Native Rust substrate library is not initialized yet."
            return
        }
        do {
            let loadedApps = try client.listMicroApps()
            self.apps = loadedApps
            self.controlPlaneStore.syncCheckpointsFromVaultApps(loadedApps)
            if let currentId = activeAppId {
                if let match = loadedApps.first(where: { $0.appId == currentId }) {
                    selectApp(match)
                } else {
                    activeAppId = nil
                    activeRenderedState = nil
                    activeAppState = [:]
                }
            }
            self.ledger = try client.privacyLedger()
            self.isNativeLedgerBacked = !self.ledger.isFailClosedBlocked
            self.refreshSocketTelemetry()
            self.refreshJepaSuggestions()
        } catch {
            self.isNativeLedgerBacked = false
            statusMessage = error.localizedDescription
        }
    }

    /// Synchronizes micro-app caches, checkpoint store, widget action fence generation, and selection
    /// tokens immediately after a standalone workspace SCM rollback or branch restoration.
    public func refreshMicroAppCachesAfterWorkspaceRollback() {
        let observedOpGen = max(
            client?.currentOpGeneration ?? 1,
            healthCoreClient?.currentOpGeneration ?? 1
        )
        if let activeClient = client {
            activeClient.observeOpGeneration(observedOpGen)
        }
        nextWidgetOpGeneration = max(nextWidgetOpGeneration, observedOpGen)
        appSelectionEpoch &+= 1
        widgetRollbackToken &+= 1
        refreshFromCore()
    }

    public func selectApp(_ bundle: MicroAppBundle) {
        if activeAppId != bundle.appId {
            appSelectionEpoch &+= 1
        }
        activeAppId = bundle.appId
        if let rendered = bundle.renderedState {
            activeRenderedState = rendered
            activeAppState = bundle.state.merging(rendered.stringStateValues) { _, live in live }
        } else {
            activeRenderedState = nil
            activeAppState = bundle.state
        }
        refreshJepaSuggestions()
    }

    public func showVoiceMorphCanvas() {
        appSelectionEpoch &+= 1
        activeAppId = nil
        activeRenderedState = nil
        activeAppState = [:]
        refreshJepaSuggestions()
    }

    /// Queries the native `<100 µs` encoder-only JEPA predictor (`0` decode tokens) for non-redundant next-step chips.
    public func refreshJepaSuggestions(transcript: String = "") {
        guard let client else {
            jepaReport = nil
            return
        }
        jepaReport = try? client.jepaSuggestNextSteps(
            transcript: transcript,
            activeAppId: activeAppId,
            topK: 4
        )
    }

    /// Scrubs inbound or outbound shared text through `sw_mobile_airlock_sanitize_outbound_share`, blocking secrets/keys.
    public func sanitizeInboundShareText(_ rawText: String) -> AirlockShareReport? {
        let trimmed = rawText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        guard let report = try? (client?.airlockSanitizeOutboundShare(AirlockShareRequest(text: trimmed))
            ?? SelfwareSubstrateClient.sanitizeOutboundShare(AirlockShareRequest(text: trimmed)))
        else {
            return nil
        }
        if report.blocked {
            lastOperationError = "Share Airlock blocked payload containing secrets or private keys."
            statusMessage = lastOperationError
        } else {
            typedInstruction = report.sanitizedText
            lastOperationError = nil
        }
        return report
    }

    public static let defaultHardenedLiveGateApproval: MobilePendingApproval = {
        let toolName = "file_edit"
        let diff = [
            "--- a/src/evolve/server/device_mesh.rs",
            "+++ b/src/evolve/server/device_mesh.rs",
            "@@ -142,4 +142,6 @@",
            "-    let allow_unpinned_host = true;",
            "+    let allow_unpinned_host = false;",
            "+    verify_hardware_approval_signature(&req.assertion, &req.nonce)?;",
        ].joined(separator: "\n")
        return MobilePendingApproval(
            approvalId: "appr_live_gate_01",
            toolName: toolName,
            riskLabel: "[remote gate · non-sandbox]",
            summary: "Enforce resolved-IP LAN pinning & hardware-signed approval receipt",
            diffOrPreview: diff,
            payloadSha256: MobilePendingApproval.computeCanonicalPayloadSha256(
                toolName: toolName,
                diffOrPreview: diff
            ),
            serverNonce: "a9f8e7d6c5b4a3928171615141312110",
            isLocalPreview: false
        )
    }()

    /// Dispatches lock-free urgent OS lifecycle/thermal preemption (`< 1 ms`, `P1 #5`) without waiting on `client.lock`.
    @discardableResult
    public func notifyLifecycleUrgent(
        _ lifecycleCode: UrgentLifecycleCode,
        thermalLevel overrideThermal: MobileThermalLevel? = nil
    ) -> Bool {
        let resolvedThermal = overrideThermal ?? deviceConditions.overrides.thermal ?? MobileThermalLevel.fromProcessInfo()
        thermalLevel = resolvedThermal
        if lifecycleCode.rawValue >= UrgentLifecycleCode.background.rawValue {
            activeSynthesisCancelFlag?.cancel()
            _ = client?.cancelOperation(0)
            _ = client?.cancelActiveOperation()
        }
        return client?.notifyLifecycleUrgent(lifecycleCode: lifecycleCode, thermalCode: resolvedThermal) ?? false
    }

    public func handleScenePhase(_ phase: ScenePhase) {
        let currentThermal = deviceConditions.overrides.thermal ?? MobileThermalLevel.fromProcessInfo()
        thermalLevel = currentThermal
        let activeClient = client
        switch phase {
        case .active:
            voiceEngine.handleScenePhaseTransition(isActiveForeground: true)
            offlineSpeechService.handleScenePhaseTransition(isActiveForeground: true)
            _ = notifyLifecycleUrgent(.active, thermalLevel: currentThermal)
            Task.detached(priority: .userInitiated) {
                activeClient?.onLifecycleEvent(.foreground, thermalLevel: currentThermal)
            }
        case .inactive:
            // Preempt native active work lock-free (`P1 #5`), fence delayed mic grants (`§2.5`), and pause Metal GPU submission.
            _ = notifyLifecycleUrgent(.inactive, thermalLevel: currentThermal)
            voiceEngine.handleScenePhaseTransition(isActiveForeground: false)
            offlineSpeechService.handleScenePhaseTransition(isActiveForeground: false)
            activeSynthesisCancelFlag?.cancel()
            if let activeOpId = activeNativeOperationId {
                _ = activeClient?.cancelOperation(activeOpId)
            }
            _ = activeClient?.cancelOperation(0)
            Task.detached(priority: .high) {
                activeClient?.onLifecycleEvent(.background, thermalLevel: currentThermal)
            }
        case .background:
            // Lock-free atomic preemption (`P1 #5`), delayed mic grant fence (`§2.5`), + burn of any active burnable confidant.
            _ = notifyLifecycleUrgent(.background, thermalLevel: currentThermal)
            voiceEngine.handleScenePhaseTransition(isActiveForeground: false)
            offlineSpeechService.handleScenePhaseTransition(isActiveForeground: false)
            activeSynthesisCancelFlag?.cancel()
            if let activeOpId = activeNativeOperationId {
                _ = activeClient?.cancelOperation(activeOpId)
            }
            _ = activeClient?.cancelOperation(0)
            burnConfidantOnLifecycleEvent()
            morphPrompt = ""
            typedInstruction = ""
            Task.detached(priority: .high) {
                activeClient?.onLifecycleEvent(.background, thermalLevel: currentThermal)
            }
        @unknown default:
            _ = notifyLifecycleUrgent(.background, thermalLevel: currentThermal)
            voiceEngine.handleScenePhaseTransition(isActiveForeground: false)
            offlineSpeechService.handleScenePhaseTransition(isActiveForeground: false)
            activeSynthesisCancelFlag?.cancel()
            if let activeOpId = activeNativeOperationId {
                _ = activeClient?.cancelOperation(activeOpId)
            }
            _ = activeClient?.cancelOperation(0)
            burnConfidantOnLifecycleEvent()
            morphPrompt = ""
            typedInstruction = ""
            activeClient?.onLifecycleEvent(.background, thermalLevel: currentThermal)
        }
    }

    public func handleMemoryWarning() {
        let currentThermal = deviceConditions.overrides.thermal ?? MobileThermalLevel.fromProcessInfo()
        thermalLevel = currentThermal
        let activeClient = client
        activeSynthesisCancelFlag?.cancel()
        _ = activeClient?.cancelActiveOperation()
        _ = activeClient?.cancelOperation(0)
        burnConfidantOnLifecycleEvent()
        morphPrompt = ""
        typedInstruction = ""
        activeClient?.onLifecycleEvent(.memoryWarning, thermalLevel: currentThermal)
        statusMessage = "iOS memory warning received; cancelled active generation and notified Rust core to trim GPU KV cache."
    }

    /// Burns any active `burnable_confidant` session in Rust and clears Swift in-memory mirrors.
    public func burnConfidantOnLifecycleEvent() {
        _ = try? healthCoreClient?.clinicalMath(requestJson: #"{"op":"burn_confidant_session","burn_now":true}"#)
        if activeAppId == "burnable_confidant" {
            activeAppId = nil
            activeRenderedState = nil
            activeAppState = [:]
            morphStreamPreview = ""
            morphPrompt = ""
            typedInstruction = ""
        }
        if let refreshedApps = try? client?.listMicroApps() {
            apps = refreshedApps
            controlPlaneStore.syncCheckpointsFromVaultApps(refreshedApps)
        }
        if let refreshedLedger = try? client?.privacyLedger() {
            ledger = refreshedLedger
        }
    }

    public func handleThermalStateChange() {
        let currentThermal = deviceConditions.overrides.thermal ?? MobileThermalLevel.fromProcessInfo()
        thermalLevel = currentThermal
        deviceConditions.refresh()
        let activeClient = client
        Task.detached(priority: .utility) {
            activeClient?.onLifecycleEvent(.thermalChange, thermalLevel: currentThermal)
        }
    }

    @discardableResult
    public func reinitializePrivacyMode(
        _ mode: PrivacyMode,
        preserveUnlockedAirGap: Bool = false
    ) -> Bool {
        isVerifyingFormalAirlock = true
        activeWaitingDetail = "Verifying local privacy airlock & reinitializing sovereign vault..."
        defer {
            isVerifyingFormalAirlock = false
            activeWaitingDetail = nil
        }

        // Snapshot current verified UI, network gatekeeper, and policy-window state for atomic rollback on failure (`P1 #8`).
        let previousHardLock = airGapHardLock
        let previousLanPairing = sovereignLanPairingEnabled
        let previousNetHardLock = airGapController.isHardLocked
        let previousPolicySnapshot = AirGapTransferPolicyController.shared.capturePolicyWindowSnapshot()

        let targetAirGap = (mode == .sovereignDeviceOnly) && !preserveUnlockedAirGap
        let targetLanPairing = (mode == .allowPrivateLanPairing)

        let initResult: Result<any SelfwareSubstrateManaging, Error>
        if let clientFactory {
            initResult = clientFactory(mode)
        } else {
            initResult = Self.tryInitializeNativeClient(
                modelsDirectory: modelsDirectory,
                vaultDirectory: vaultDirectory,
                privacyMode: mode
            ).map { $0 }
        }

        switch initResult {
        case .success(let native):
            privacyEpoch &+= 1
            airGapHardLock = targetAirGap
            sovereignLanPairingEnabled = targetLanPairing
            if targetAirGap {
                controlPlaneStore.clearPairedSession()
                airGapController.setLanControlAllowed(false)
                airGapController.setHardLocked(true)
                _ = AirGapTransferPolicyController.shared.engageAirGapHardLockImmediate()
                Task { @MainActor [weak self] in
                    await self?.airGapController.awaitQuiescence()
                    self?.refreshSocketTelemetry()
                }
            } else {
                airGapController.setHardLocked(false)
                airGapController.setLanControlAllowed(targetLanPairing)
                if targetLanPairing {
                    AirGapTransferPolicyController.shared.unlockLanControlWindow(alsoAllowPinnedDownloads: true)
                } else {
                    AirGapTransferPolicyController.shared.unlockDownloadWindow()
                }
            }
            client = native
            vaultKeyBackedByKeychain = native.vaultKeyBackedByKeychain
            measuredKeychainAccessibleClass = native.measuredKeychainAccessibleClass
            measuredBackupExcluded = native.measuredBackupExcluded
            measuredFallbackFileModeOctal = native.measuredFallbackFileModeOctal
            if let updated = try? native.setPersona(activePersona) {
                activePersonaProfile = updated
            }
            lastOperationError = nil
            statusMessage = nil
            wireSharedNetworkAndControlPlane()
            refreshFromCore()
            loadLocalModels()
            return true

        case .failure(let error):
            // Roll back UI toggle state, network gatekeeper, and policy windows to pre-transition state.
            airGapHardLock = previousHardLock
            sovereignLanPairingEnabled = previousLanPairing
            airGapController.setHardLocked(previousNetHardLock)
            airGapController.setLanControlAllowed(previousLanPairing && !previousHardLock)
            AirGapTransferPolicyController.shared.restorePolicyWindowSnapshot(previousPolicySnapshot)
            vaultKeyBackedByKeychain = client?.vaultKeyBackedByKeychain
            measuredKeychainAccessibleClass = client?.measuredKeychainAccessibleClass
            measuredBackupExcluded = client?.measuredBackupExcluded
            measuredFallbackFileModeOctal = client?.measuredFallbackFileModeOctal
            refreshSocketTelemetry()
            let errMsg = "Failed to switch privacy mode: \(error.localizedDescription)"
            lastOperationError = errMsg
            statusMessage = errMsg
            return false
        }
    }

    /// Executes single-action cryptographic panic-wipe across health records, vault ciphertexts,
    /// Keychain / Secure Enclave hardware keys, and simulator/macOS development fallback key file (`M8` / `P1 #10`).
    /// Fails closed without wiping whenever `!userConfirmed`, `biometricGate == nil`, or biometric authentication cancels/fails.
    @discardableResult
    public func wipeAllHealthEvidence(
        userConfirmed: Bool = false,
        requireBiometricVerification: Bool = true,
        biometricGate: (any BiometricAuthenticating)? = AppleBiometricGateService()
    ) async -> HealthWipeResponse? {
        guard userConfirmed else {
            let err = "Explicit destructive panic-wipe confirmation is required before wiping health evidence."
            lastOperationError = err
            statusMessage = err
            SelfwareVoiceOverAnnouncer.announce("Cryptographic panic wipe failed.")
            return nil
        }
        if requireBiometricVerification {
            guard let biometricGate else {
                let err = "Biometric verification required before cryptographic panic-wipe (biometric gate unavailable)."
                lastOperationError = err
                statusMessage = err
                SelfwareVoiceOverAnnouncer.announce("Cryptographic panic wipe failed.")
                return nil
            }
            let challengeNonce = "coord_panic_wipe_\(UUID().uuidString.replacingOccurrences(of: "-", with: "").lowercased())"
            let intentSummary = "Cryptographic Panic-Wipe of all encrypted health records and hardware keys"
            do {
                let proof = try await biometricGate.authenticate(
                    nonce: challengeNonce,
                    intentSummary: intentSummary,
                    localizedReason: "Authenticate to permanently shred all encrypted health records and delete hardware vault keys",
                    allowPasscodeFallback: false
                )
                try proof.verifyCryptographicSignature(
                    expectedChallengeNonce: challengeNonce,
                    expectedIntentSummary: intentSummary
                )
            } catch {
                let err = "Biometric verification failed — panic-wipe refused fail-closed: \(error.localizedDescription)"
                lastOperationError = err
                statusMessage = err
                SelfwareVoiceOverAnnouncer.announce("Cryptographic panic wipe failed.")
                return nil
            }
        }
        privacyEpoch &+= 1
        lastOperationError = nil
        if let coreClient = healthCoreClient {
            do {
                let receipt = try coreClient.healthWipeAll()
                let isVerified = HealthDiagnosticsViewModel.isWipeStrictlyVerified(receipt)
                if isVerified {
                    apps = []
                    activeAppId = nil
                    activeRenderedState = nil
                    activeAppState = [:]
                    morphStreamPreview = ""
                    morphPrompt = ""
                    typedInstruction = ""
                    controlPlaneStore.syncCheckpointsFromVaultApps([])
                    if let updatedLedger = try? coreClient.privacyLedger() {
                        ledger = updatedLedger
                    }
                    statusMessage = "Cryptographic panic-wipe verified (\(receipt.filesWiped) file(s) wiped)."
                    SelfwareVoiceOverAnnouncer.announce("Cryptographic panic wipe complete. \(receipt.filesWiped) files wiped.")
                } else {
                    let msg = HealthDiagnosticsViewModel.resolveWipeVerificationDisplay(receipt).detailText
                    lastOperationError = msg
                    statusMessage = msg
                    SelfwareVoiceOverAnnouncer.announce("Cryptographic panic wipe incomplete.")
                }
                return receipt
            } catch {
                lastOperationError = error.localizedDescription
                statusMessage = error.localizedDescription
                SelfwareVoiceOverAnnouncer.announce("Cryptographic panic wipe failed.")
                return nil
            }
        } else {
            let fallbackURL = SelfwareCoreClient.developmentFallbackKeyURL(in: vaultDirectory)
            let erased = SelfwareKeychainVaultKey().deleteAllHardwareKeys(fallbackFileURL: fallbackURL)
            let fallbackStillExists = fallbackURL.map { FileManager.default.fileExists(atPath: $0.path) } ?? false
            if !erased || fallbackStillExists {
                let msg = "Hardware Keychain or fallback vault key deletion failed during panic-wipe."
                lastOperationError = msg
                statusMessage = msg
                SelfwareVoiceOverAnnouncer.announce("Cryptographic panic wipe failed.")
                return nil
            }
            apps = []
            activeAppId = nil
            activeRenderedState = nil
            activeAppState = [:]
            morphStreamPreview = ""
            morphPrompt = ""
            typedInstruction = ""
            controlPlaneStore.syncCheckpointsFromVaultApps([])
            return nil
        }
    }

    /// Executes strictly local Apple Vision OCR (`fast_ocr_layout`, `< 50 ms`, `0 B` egress),
    /// records the untrusted `VisionContextDigest`, and routes `visionDigestJson` into
    /// `client.voiceCommandWithContext(...)` via `handleUserInstruction`.
    @discardableResult
    public func runLocalVisionFastOcr(
        image: CGImage,
        captureKind: String = "receipt",
        instruction: String? = nil,
        accuracy: LocalVisionRecognitionAccuracy? = nil,
        autoDispatch: Bool = true
    ) throws -> VisionContextDigest {
        isVisionOrSensorCapturing = true
        activeWaitingDetail = "Running strictly local Apple Vision OCR (\(captureKind), 0 B cloud)..."
        defer {
            isVisionOrSensorCapturing = false
            activeWaitingDetail = nil
        }
        let outcome = try localVisionEngine.recognizeFastOcrLayout(
            cgImage: image,
            captureKind: captureKind,
            accuracy: accuracy
        )
        return finalizeLocalVisionOcrOutcome(
            outcome,
            captureKind: captureKind,
            instruction: instruction,
            autoDispatch: autoDispatch
        )
    }

    /// Decodes raw image bytes strictly in-process and executes `runLocalVisionFastOcr` (`0 B` egress).
    @discardableResult
    public func runLocalVisionFastOcr(
        imageData: Data,
        captureKind: String = "receipt",
        instruction: String? = nil,
        accuracy: LocalVisionRecognitionAccuracy? = nil,
        autoDispatch: Bool = true
    ) throws -> VisionContextDigest {
        isVisionOrSensorCapturing = true
        activeWaitingDetail = "Running strictly local Apple Vision OCR (\(captureKind), 0 B cloud)..."
        defer {
            isVisionOrSensorCapturing = false
            activeWaitingDetail = nil
        }
        let outcome = try localVisionEngine.recognizeFastOcrLayout(
            imageData: imageData,
            captureKind: captureKind,
            accuracy: accuracy
        )
        return finalizeLocalVisionOcrOutcome(
            outcome,
            captureKind: captureKind,
            instruction: instruction,
            autoDispatch: autoDispatch
        )
    }

    private func finalizeLocalVisionOcrOutcome(
        _ outcome: LocalVisionOcrOutcome,
        captureKind: String,
        instruction: String?,
        autoDispatch: Bool
    ) -> VisionContextDigest {
        lastVisionDigest = outcome.digest
        lastVisionDigestJson = outcome.digestJson
        if autoDispatch {
            let trimmedPrompt = instruction?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            let effectivePrompt = trimmedPrompt.isEmpty
                ? "Analyze local \(captureKind) capture"
                : trimmedPrompt
            handleUserInstruction(effectivePrompt, visionDigestJson: outcome.digestJson)
        } else {
            pendingVisionDigestJson = outcome.digestJson
        }
        return outcome.digest
    }

    /// Starts fail-closed offline on-device STT (`SFSpeechRecognizer`, `requiresOnDeviceRecognition = true`)
    /// so the voice orb drives `handleUserInstruction` completely offline (`0 B` egress).
    @discardableResult
    public func startOfflineSpeechOrbCapture() -> Result<Void, OfflineSpeechError> {
        let result = offlineSpeechService.startOfflineListening()
        if case .failure(let err) = result {
            lastOperationError = err.localizedDescription
            statusMessage = err.localizedDescription
        }
        return result
    }

    /// Stops offline on-device STT and commits any transcribed text into `handleUserInstruction`.
    public func stopOfflineSpeechOrbCapture() {
        offlineSpeechService.stopAndCommit()
    }

    /// Runs the full on-device Voice Morph loop via `sw_mobile_voice_command_with_context` off `@MainActor`
    /// with active operation fencing, cancellation propagation, JEPA refresh, and v4.4 safety/chain/PQ routing.
    public func handleUserInstruction(
        _ instruction: String,
        visionDigestJson: String? = nil,
        hostApproval: [String: Any]? = nil
    ) {
        let trimmed = instruction.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        lastSubmittedInstruction = trimmed
        guard let client else {
            lastOperationError = "Cannot route instruction: native Rust client unavailable."
            statusMessage = "Cannot route instruction: native Rust client unavailable."
            return
        }

        activeSynthesisCancelFlag?.cancel()
        if let supersededOpId = activeNativeOperationId {
            _ = client.cancelOperation(supersededOpId)
            controlPlaneStore.endActiveOperation(id: supersededOpId)
        }
        let cancelFlag = SynthesisCancelFlag()
        activeSynthesisCancelFlag = cancelFlag
        let opId = nextNativeOperationId
        nextNativeOperationId &+= 1
        activeNativeOperationId = opId
        let capturedPrivacyEpoch = privacyEpoch
        controlPlaneStore.beginActiveOperation(id: opId)

        statusMessage = nil
        lastOperationCancelled = false
        lastOperationError = nil
        lastSafetyAbstentionReason = nil
        lastUserInstruction = trimmed
        isMorphing = true
        morphPrompt = trimmed
        morphStreamPreview = ""
        streamedTokenCount = 0
        let personaAck = PhiPersonaVoiceHook.speculativeAcknowledgment(
            persona: activePersona,
            instruction: trimmed,
            appTitle: activeApp?.name,
            isAirgapped: airGapHardLock,
            isNeuralLive: isNeuralLiveActive,
            client: client
        )
        lastPersonaVoiceAck = personaAck
        voiceEngine.speakLocalReply(personaAck)
        let currentAppId = activeApp?.appId
        let currentWorkspaceId = activeWorkspaceId
        let currentUxContextJson = buildUxContextSnapshotJson(hostApproval: hostApproval)
        let resolvedVisionDigestJson = visionDigestJson ?? pendingVisionDigestJson
        pendingVisionDigestJson = nil
        if let resolvedVisionDigestJson {
            lastVisionDigestJson = resolvedVisionDigestJson
        }
        let exec = backgroundExecutor
        let weakCoordinator = WeakCoordinatorRef(self)

        Task { [weak self] in
            do {
                let tokenAccumulator = MorphTokenBuffer()
                let (rawResult, updatedList, updatedLedger) = try await exec.run {
                    let res = try client.voiceCommandWithContext(
                        transcript: trimmed,
                        activeAppId: currentAppId,
                        activeWorkspaceId: currentWorkspaceId,
                        uxContextJson: currentUxContextJson,
                        visionDigestJson: resolvedVisionDigestJson
                    ) { token in
                        if cancelFlag.isCancelled {
                            if cancelFlag.markNativeCancelDispatchedOnce() {
                                _ = client.cancelOperation(opId)
                            }
                            return
                        }
                        let update = tokenAccumulator.append(token)
                        Task { @MainActor in
                            guard let owner = weakCoordinator.value,
                                  !cancelFlag.isCancelled,
                                  owner.activeNativeOperationId == opId,
                                  owner.privacyEpoch == capturedPrivacyEpoch
                            else {
                                return
                            }
                            owner.morphStreamPreview = update.snapshot
                            owner.streamedTokenCount = update.tokenCount
                            owner.voiceEngine.reportBuildingProgress(
                                instruction: trimmed,
                                streamedTokens: update.snapshot
                            )
                        }
                    }
                    let list = (try? client.listMicroApps()) ?? []
                    let led = res.privacyLedger ?? (try? client.privacyLedger())
                    return (res, list, led)
                }

                guard let self else { return }
                let result = rawResult.withOperationFence(
                    operationId: opId,
                    privacyEpoch: capturedPrivacyEpoch
                )
                self.controlPlaneStore.endActiveOperation(id: opId)
                let isCurrentOperation = (self.activeNativeOperationId == opId)
                if isCurrentOperation {
                    self.activeNativeOperationId = nil
                }
                // Operation-ID & privacy-epoch fence (`§4.2`): discard stale completions from superseded operation `N`
                // or from before a privacy-epoch transition so they NEVER overwrite/cancel operation `N+1`!
                guard isCurrentOperation, self.privacyEpoch == capturedPrivacyEpoch else {
                    return
                }
                guard !cancelFlag.isCancelled else {
                    self.isMorphing = false
                    self.lastOperationCancelled = true
                    self.statusMessage = "Operation cancelled."
                    return
                }
                self.lastCompletedVoiceCommandResult = result
                self.isMorphing = false
                self.inferenceMode = result.inferenceMode
                self.lastToolName = result.toolName
                self.lastTimingsMs = result.timingsMs
                if result.generatedTokens > 0 {
                    self.streamedTokenCount = max(self.streamedTokenCount, result.generatedTokens)
                }
                self.triggerKvReusePulse(reusedTokens: result.reusedPrefixTokens)
                if let updatedLedger {
                    self.ledger = updatedLedger
                    self.isNativeLedgerBacked = !updatedLedger.isFailClosedBlocked
                }

                // P1 #8: Require `result.ok == true` BEFORE mutating any coordinator app/workspace/rendered state!
                guard result.ok else {
                    let failureReason = result.error
                        ?? result.abstainedReason
                        ?? "Voice command returned ok == false; state mutation refused."
                    self.lastOperationError = failureReason
                    self.statusMessage = failureReason
                    self.voiceEngine.cancel()
                    return
                }

                // 1. Fail-closed safety abstention: skeptical mascot + rose refusal banner, zero mutation.
                if result.safetyAbstained {
                    let refusal = result.abstainedReason
                        ?? (result.spokenReply.isEmpty
                            ? "Request refused locally by sovereign safety policy (0 B cloud)."
                            : result.spokenReply)
                    self.lastSafetyAbstentionReason = refusal
                    self.lastOperationError = refusal
                    self.statusMessage = refusal
                    self.voiceEngine.speakLocalReply(refusal)
                    return
                }

                // 1b. Bounded sensitive-tool approval gate (`requires_user_approval`): stage calm
                //     Rust-authored confirmation sheet with zero state mutation until approved.
                if result.requiresUserApproval, let approval = result.boundedApproval {
                    self.pendingBoundedApproval = approval.withContext(
                        originalTranscript: trimmed,
                        activeAppId: currentAppId,
                        activeWorkspaceId: currentWorkspaceId
                    )
                    self.statusMessage = "Review and approve \(ForgivingUxFeedbackTranslator.friendlyToolLabel(approval.canonicalAction)) — nothing has changed yet."
                    return
                }

                // Validate `appId` format and cross-field match before mutating `apps`, `activeAppId`, or `activeAppState`.
                if let morphedBundle = result.bundle {
                    guard Self.isValidMicroAppId(morphedBundle.appId),
                          (result.activeAppId == nil || result.activeAppId!.isEmpty || result.activeAppId == morphedBundle.appId),
                          (result.renderedState == nil || result.renderedState!.appId.isEmpty || result.renderedState!.appId == morphedBundle.appId)
                    else {
                        let invalidMsg = "Rejected voice command result: invalid or mismatched bundle appId '\(morphedBundle.appId)'."
                        self.lastOperationError = invalidMsg
                        self.statusMessage = invalidMsg
                        self.voiceEngine.cancel()
                        return
                    }
                } else if let targetId = result.activeAppId, !targetId.isEmpty {
                    guard Self.isValidMicroAppId(targetId),
                          (result.renderedState == nil || result.renderedState!.appId.isEmpty || result.renderedState!.appId == targetId)
                    else {
                        let invalidMsg = "Rejected voice command result: invalid or mismatched activeAppId '\(targetId)'."
                        self.lastOperationError = invalidMsg
                        self.statusMessage = invalidMsg
                        self.voiceEngine.cancel()
                        return
                    }
                } else if let rendered = result.renderedState {
                    guard Self.isValidMicroAppId(rendered.appId),
                          (self.activeAppId == nil || self.activeAppId == rendered.appId)
                    else {
                        let invalidMsg = "Rejected voice command result: invalid or mismatched renderedState appId '\(rendered.appId)'."
                        self.lastOperationError = invalidMsg
                        self.statusMessage = invalidMsg
                        self.voiceEngine.cancel()
                        return
                    }
                }

                // 2. Bounded multi-step chain execution (`1..=3` steps + pre-chain snapshot).
                if let chain = result.chainResult {
                    self.activeChainExecution = chain
                    if let wsId = chain.lastWsId, !wsId.isEmpty, Self.isValidMicroAppId(wsId) {
                        self.activeWorkspaceId = wsId
                    }
                }

                if let morphedBundle = result.bundle {
                    var mergedApps = updatedList
                    if !mergedApps.contains(where: { $0.appId == morphedBundle.appId }) {
                        mergedApps.insert(morphedBundle, at: 0)
                    } else {
                        mergedApps = mergedApps.map { $0.appId == morphedBundle.appId ? morphedBundle : $0 }
                    }
                    self.controlPlaneStore.syncCheckpointsFromVaultApps(mergedApps)
                    withAnimation(.spring(response: 0.35, dampingFraction: 0.85)) {
                        self.apps = mergedApps
                        self.appSelectionEpoch &+= 1
                        self.activeAppId = morphedBundle.appId
                        let localeId = Locale.current.identifier
                        self.activeClarification = try? SelfwareCoreClient.detectClarification(
                            instruction: trimmed,
                            appId: morphedBundle.appId,
                            localeCurrency: localeId
                        )
                        let resolvedState = result.renderedState ?? morphedBundle.renderedState
                        self.activeRenderedState = resolvedState
                        if let resolvedState {
                            self.activeAppState = morphedBundle.state.merging(resolvedState.stringStateValues) { _, live in live }
                        } else {
                            self.activeAppState = morphedBundle.state
                        }
                    }
                } else if let targetId = result.activeAppId,
                          let match = updatedList.first(where: { $0.appId == targetId })
                {
                    self.controlPlaneStore.syncCheckpointsFromVaultApps(updatedList)
                    withAnimation(.spring(response: 0.35, dampingFraction: 0.85)) {
                        self.apps = updatedList
                        self.selectApp(match)
                        if let rendered = result.renderedState {
                            self.activeRenderedState = rendered
                            self.activeAppState = self.activeAppState.merging(rendered.stringStateValues) { _, live in live }
                        }
                    }
                } else if let rendered = result.renderedState {
                    self.activeRenderedState = rendered
                    self.activeAppState = self.activeAppState.merging(rendered.stringStateValues) { _, live in live }
                }

                // 3. Structured v4.4 clarification sheet (`ask_clarification` or paused chain terminal step).
                if let clarification = result.clarificationPayload {
                    self.activeVoiceClarification = clarification
                }

                // 4. Post-quantum sovereign identity / wallet prepare-only sheet routing.
                if let walletPayload = result.pqWalletPayload {
                    self.pendingPqWalletIntent = walletPayload
                    self.requestedModalSheet = .pqWallet
                }

                // 5. Vault security ceremony routing (`manage_vault_security`).
                if let vaultSec = result.vaultSecurityPayload {
                    self.activeVaultSecurityPayload = vaultSec
                    if vaultSec.op == "open_recovery_kit_ceremony"
                        || vaultSec.op == "request_vault_shred"
                        || vaultSec.op == "panic_wipe_confirm"
                        || vaultSec.flagSecureSheet
                    {
                        self.requestedModalSheet = .pqWallet
                    }
                }

                let reply: String
                if !result.spokenReply.isEmpty {
                    reply = result.spokenReply
                } else if let morphedBundle = result.bundle {
                    reply = "\(morphedBundle.name) version \(morphedBundle.version) is ready."
                } else {
                    reply = "Ready."
                }
                if self.statusMessage == nil && (result.bundle != nil || !result.toolName.isEmpty) {
                    self.statusMessage = reply
                }
                self.triggerSuccessPulse()
                self.refreshJepaSuggestions(transcript: trimmed)
                self.voiceEngine.speakLocalReply(reply)
            } catch SelfwareCoreError.operationCancelled {
                guard let self else { return }
                self.controlPlaneStore.endActiveOperation(id: opId)
                let isCurrentOperation = (self.activeNativeOperationId == opId)
                if isCurrentOperation {
                    self.activeNativeOperationId = nil
                }
                guard isCurrentOperation, self.privacyEpoch == capturedPrivacyEpoch else {
                    return
                }
                self.isMorphing = false
                self.lastOperationCancelled = true
                self.statusMessage = "Native operation cancelled."
                self.voiceEngine.cancel()
            } catch {
                guard let self else { return }
                self.controlPlaneStore.endActiveOperation(id: opId)
                let isCurrentOperation = (self.activeNativeOperationId == opId)
                if isCurrentOperation {
                    self.activeNativeOperationId = nil
                }
                guard isCurrentOperation, self.privacyEpoch == capturedPrivacyEpoch else {
                    return
                }
                self.isMorphing = false
                self.lastOperationError = error.localizedDescription
                self.statusMessage = error.localizedDescription
                self.voiceEngine.cancel()
            }
        }
    }

    private func buildUxContextSnapshotJson(hostApproval: [String: Any]? = nil) -> String {
        let focus = activeApp == nil ? "home" : "dashboard"
        let hasErr = (lastOperationError != nil || lastSafetyAbstentionReason != nil)
        var obj: [String: Any] = [
            "viewport": "compact",
            "theme": "dark",
            "focus": focus,
            "has_error": hasErr,
        ]
        if let hostApproval {
            obj["host_approval"] = hostApproval
        }
        if let data = try? JSONSerialization.data(withJSONObject: obj),
           let jsonStr = String(data: data, encoding: .utf8)
        {
            return jsonStr
        }
        return "{\"viewport\":\"compact\",\"theme\":\"dark\",\"focus\":\"\(focus)\",\"has_error\":\(hasErr ? "true" : "false")}"
    }

    /// Approve the currently staged one-time bounded sensitive-tool prompt and execute it atomically.
    public func approvePendingBoundedToolCall() {
        guard let prompt = pendingBoundedApproval else { return }
        pendingBoundedApproval = nil
        handleUserInstruction(
            prompt.originalTranscript,
            hostApproval: prompt.hostApprovalDictionary(approved: true)
        )
    }

    /// Cancel the currently staged bounded sensitive-tool prompt with zero side effects.
    public func cancelPendingBoundedToolCall() {
        pendingBoundedApproval = nil
        lastOperationCancelled = true
        lastOperationError = nil
        statusMessage = "Cancelled — nothing was changed."
    }

    /// Resolves a v4.4 `ask_clarification` choice.
    public func resolveVoiceClarification(
        _ payload: VoiceClarificationPayload,
        selectedOption: String,
        biometricProof: BiometricApprovalProofModel?
    ) {
        activeVoiceClarification = nil

        if payload.isBiometricGated {
            guard let proof = biometricProof else {
                let msg = "Biometric hardware confirmation required before executing '\(selectedOption)'."
                lastOperationError = msg
                statusMessage = msg
                return
            }

            if payload.confirmationNonce.hasPrefix("swbio_"), let coreClient = healthCoreClient {
                let capturedPrivacyEpoch = privacyEpoch
                isPqSigningOrExporting = true
                activeWaitingDetail = "Sealing hardware biometric PQ proof for '\(selectedOption)'..."
                Task.detached(priority: .userInitiated) { [weak self] in
                    do {
                        let receipt = try coreClient.confirmBiometricIntent(
                            nonce: payload.confirmationNonce,
                            selectedOption: selectedOption,
                            proof: proof
                        )
                        await MainActor.run { [weak self] in
                            guard let self else { return }
                            self.isPqSigningOrExporting = false
                            self.activeWaitingDetail = nil
                            guard self.privacyEpoch == capturedPrivacyEpoch else { return }
                            guard receipt.approved else {
                                self.lastOperationError = "Hardware biometric intent was not approved."
                                self.statusMessage = self.lastOperationError
                                return
                            }
                            let msg = "Hardware-confirmed '\(selectedOption)' (\(proof.hsmPosture), 0 B cloud)."
                            self.statusMessage = msg
                            self.triggerSuccessPulse()
                            self.voiceEngine.speakLocalReply(msg)
                        }
                    } catch {
                        await MainActor.run { [weak self] in
                            guard let self else { return }
                            self.isPqSigningOrExporting = false
                            self.activeWaitingDetail = nil
                            guard self.privacyEpoch == capturedPrivacyEpoch else { return }
                            self.lastOperationError = error.localizedDescription
                            self.statusMessage = error.localizedDescription
                        }
                    }
                }
                return
            }

            if payload.domain == "pq_wallet_confirm" || payload.domain == "pq_identity_confirm" {
                requestedModalSheet = .pqWallet
            }
            let msg = "Biometric hardware proof verified locally (\(proof.hsmPosture)) for '\(selectedOption)' (0 B cloud)."
            statusMessage = msg
            triggerSuccessPulse()
            voiceEngine.speakLocalReply(msg)
            return
        }

        let resolvedInstruction = lastUserInstruction.isEmpty
            ? selectedOption
            : "\(lastUserInstruction) (\(selectedOption))"
        handleUserInstruction(resolvedInstruction)
    }

    /// Executes 1-tap atomic `HEAD~1` / pre-chain snapshot rollback for the active multi-step chain.
    public func rollbackActiveChain() {
        guard var chain = activeChainExecution else { return }
        guard let client else {
            chain.rollbackState = .failed("Native Rust substrate client unavailable.")
            activeChainExecution = chain
            return
        }

        chain.rollbackState = .rollingBack
        activeChainExecution = chain
        isAppBuildingOrMigrating = true
        activeWaitingDetail = "Restoring pre-chain sovereign workspace & micro-app snapshot..."
        let coreClient = healthCoreClient
        let snapshotId = chain.rollbackSnapshotId
        let targets = chain.rollbackTargets
        let capturedPrivacyEpoch = privacyEpoch

        Task.detached(priority: .userInitiated) { [weak self] in
            do {
                let summary: String
                if let coreClient, let snapshotId, !snapshotId.isEmpty {
                    let res = try coreClient.rollbackChainSnapshot(snapshotId: snapshotId)
                    let wsCount = res.restoredWorkspaces.count
                    let appCount = res.restoredApps.count
                    summary = "Rolled back snapshot (\(wsCount) workspace(s), \(appCount) app(s) restored, \(res.cloudEgressBytes) B cloud)."
                } else {
                    var restoredWs = 0
                    var restoredApps = 0
                    for target in targets {
                        if let wsId = target.workspaceId, let coreClient {
                            _ = try coreClient.rollbackWorkspace(
                                workspaceId: wsId,
                                targetCommitOrBranch: target.targetRef ?? "HEAD~1"
                            )
                            restoredWs += 1
                        } else if let appId = target.appId {
                            _ = try client.rollbackMicroApp(appId: appId)
                            restoredApps += 1
                        }
                    }
                    summary = "Rolled back chain (\(restoredWs) workspace(s), \(restoredApps) app(s) restored, 0 B cloud)."
                }

                let updatedList = (try? client.listMicroApps()) ?? []
                let updatedLedger = try? client.privacyLedger()

                await MainActor.run { [weak self] in
                    guard let self else { return }
                    self.isAppBuildingOrMigrating = false
                    self.activeWaitingDetail = nil
                    guard self.privacyEpoch == capturedPrivacyEpoch else { return }
                    self.apps = updatedList
                    self.controlPlaneStore.syncCheckpointsFromVaultApps(updatedList)
                    self.nextWidgetOpGeneration = max(self.nextWidgetOpGeneration, client.currentOpGeneration)
                    self.appSelectionEpoch &+= 1
                    self.widgetRollbackToken &+= 1
                    if let currentId = self.activeAppId,
                       let updatedApp = updatedList.first(where: { $0.appId == currentId })
                    {
                        self.selectApp(updatedApp)
                    } else {
                        self.activeAppId = updatedList.first?.appId
                        self.activeRenderedState = updatedList.first?.renderedState
                        self.activeAppState = updatedList.first?.state ?? [:]
                    }
                    if let updatedLedger {
                        self.ledger = updatedLedger
                    }
                    if var currentChain = self.activeChainExecution {
                        currentChain.rollbackState = .rolledBack(summary: summary)
                        self.activeChainExecution = currentChain
                    }
                    self.statusMessage = summary
                    self.voiceEngine.speakLocalReply("Rolled back chained changes to pre-chain snapshot.")
                }
            } catch {
                await MainActor.run { [weak self] in
                    guard let self else { return }
                    self.isAppBuildingOrMigrating = false
                    self.activeWaitingDetail = nil
                    guard self.privacyEpoch == capturedPrivacyEpoch else { return }
                    if var currentChain = self.activeChainExecution {
                        currentChain.rollbackState = .failed(error.localizedDescription)
                        self.activeChainExecution = currentChain
                    }
                    self.lastOperationError = error.localizedDescription
                    self.statusMessage = error.localizedDescription
                }
            }
        }
    }

    /// Returns a production hardware `LAContext` Face ID / Touch ID `BiometricProofSigner` bound to the
    /// active `SelfwareCoreClient` (`Crit-1`). Signs with the enrolled single-key Apple App Attest key
    /// (`DCAppAttestService` `apple_app_attest_cbor_v1`, `credCert == biometric_pubkey_hex`) via CBOR
    /// `generateAssertion`, with an intentional legacy local `.biometryCurrentSet` `SecureEnclave.P256`
    /// fallback only when no canonical single-key App Attest record is enrolled. Fails closed on Simulator
    /// or non-SEP hosts.
    public func makeHardwareBiometricProofSigner(
        localizedReason: String = "Authorize Sovereign Post-Quantum Vault Operation",
        allowPasscodeFallback: Bool = false
    ) throws -> BiometricProofSigner {
        guard let coreClient = healthCoreClient else {
            throw SelfwareCoreError.backendError("Native Rust substrate client unavailable.")
        }
        return try AppleBiometricGateService.makeHardwareSecureEnclaveProofSigner(
            coreClient: coreClient,
            localizedReason: localizedReason,
            allowPasscodeFallback: allowPasscodeFallback
        )
    }

    /// Enrolls (or reuses) the device's single hardware-attested Apple `DCAppAttestService` key
    /// (`apple_app_attest_cbor_v1`, `credCert == biometric_pubkey_hex`, CBOR `generateAssertion`) under
    /// `SharedAppAttestEnrollmentCoordinator.canonicalDefaultDeviceId` so LAN pairing and PQ vault
    /// ceremonies share one canonical key without an unnecessary one-time device-ID rotation, then
    /// installs a live `LAContext` `BiometricProofSigner` on the active `SelfwareCoreClient` (`Crit-1` & `Crit-3`).
    /// Note: any local `.biometryCurrentSet` `SecureEnclave.P256` signing path in `AppleBiometricGateService`
    /// is an intentional legacy fallback separate from single-key App Attest enrollment (never dual-key PoP).
    @discardableResult
    public func enrollAndInstallHardwareBiometricProofSigner(
        deviceId: String = SharedAppAttestEnrollmentCoordinator.canonicalDefaultDeviceId,
        localizedReason: String = "Authorize Sovereign Post-Quantum Vault Operation",
        allowPasscodeFallback: Bool = false
    ) async throws -> BiometricProofSigner {
        guard let coreClient = healthCoreClient else {
            throw SelfwareCoreError.backendError("Native Rust substrate client unavailable.")
        }
        let gate = AppleBiometricGateService()
        _ = try await gate.enrollHardwareSepKeyWithAppAttestInCoreVault(
            coreClient,
            deviceId: deviceId,
            localizedReason: localizedReason,
            allowPasscodeFallback: allowPasscodeFallback
        )
        let signer = try AppleBiometricGateService.makeHardwareSecureEnclaveProofSigner(
            coreClient: coreClient,
            localizedReason: localizedReason,
            allowPasscodeFallback: allowPasscodeFallback
        )
        coreClient.biometricProofSigner = signer
        return signer
    }

    /// Executes a 2-step hardware-biometric-gated ML-DSA-65 challenge signature for live UI callers (`Crit-2`).
    public func signPqChallengeWithHardwareBiometrics(
        message: String,
        context: String = "selfware-pq-challenge-v2",
        uiProof: BiometricApprovalProofModel,
        challengeSigner: (@Sendable (PqBiometricIntentChallenge) throws -> BiometricApprovalProofModel)? = nil
    ) throws -> PqSignatureProofModel {
        guard let coreClient = healthCoreClient else {
            throw SelfwareCoreError.backendError("Native Rust substrate client unavailable.")
        }
        return try AppleBiometricGateService.executeTwoStepPqFfiOperation(
            coreClient: coreClient,
            intentKind: "pq_sign_challenge",
            uiProof: uiProof,
            challengeSigner: challengeSigner
        ) { coreSigner in
            try coreClient.signPqChallenge(
                message: message,
                context: context,
                biometricProofSigner: coreSigner
            )
        }
    }

    /// Executes a 2-step hardware-biometric-gated portable `SWMV` v2 ML-KEM-768 backup seal for live UI callers (`Crit-2`).
    public func sealPqPortableBackupWithHardwareBiometrics(
        plaintext: String,
        aadLabel: String = "vault-snapshot",
        uiProof: BiometricApprovalProofModel,
        challengeSigner: (@Sendable (PqBiometricIntentChallenge) throws -> BiometricApprovalProofModel)? = nil
    ) throws -> PqPortableBackupEnvelopeModel {
        guard let coreClient = healthCoreClient else {
            throw SelfwareCoreError.backendError("Native Rust substrate client unavailable.")
        }
        return try AppleBiometricGateService.executeTwoStepPqFfiOperation(
            coreClient: coreClient,
            intentKind: "pq_seal_backup",
            uiProof: uiProof,
            challengeSigner: challengeSigner
        ) { coreSigner in
            try coreClient.sealPqPortableBackup(
                plaintext: plaintext,
                aadLabel: aadLabel,
                biometricProofSigner: coreSigner
            )
        }
    }

    /// Executes a 2-step hardware-biometric-gated portable `SWMV` v2 ML-KEM-768 backup open for live UI callers (`Crit-2`).
    public func openPqPortableBackupWithHardwareBiometrics(
        _ envelope: PqPortableBackupEnvelopeModel,
        uiProof: BiometricApprovalProofModel,
        challengeSigner: (@Sendable (PqBiometricIntentChallenge) throws -> BiometricApprovalProofModel)? = nil
    ) throws -> String {
        guard let coreClient = healthCoreClient else {
            throw SelfwareCoreError.backendError("Native Rust substrate client unavailable.")
        }
        return try AppleBiometricGateService.executeTwoStepPqFfiOperation(
            coreClient: coreClient,
            intentKind: "pq_open_backup",
            uiProof: uiProof,
            challengeSigner: challengeSigner
        ) { coreSigner in
            try coreClient.openPqPortableBackup(
                envelope,
                biometricProofSigner: coreSigner
            )
        }
    }

    /// Constructs real Rust FFI callbacks for `PqSovereignWalletView` enforcing verified hardware
    /// Secure Enclave biometric proof + 2-step `challenge -> BiometricGateService P-256 sign -> confirmBiometricIntent -> export/split/reconstruct/shred` (`P0 #3`).
    public func makePqWalletActions(
        challengeSigner: (@Sendable (PqBiometricIntentChallenge) throws -> BiometricApprovalProofModel)? = nil
    ) -> PqSovereignWalletActions {
        let coreClient = healthCoreClient
        let setPqBusy: @Sendable (Bool, String?) -> Void = { [weak self] busy, detail in
            Task { @MainActor [weak self] in
                self?.isPqSigningOrExporting = busy
                self?.activeWaitingDetail = busy ? detail : nil
            }
        }
        return PqSovereignWalletActions(
            onLoadIdentity: {
                guard let coreClient else {
                    throw SelfwareCoreError.backendError("Native Rust substrate client unavailable.")
                }
                return try coreClient.getOrCreatePqIdentity().identity
            },
            onExportRecoveryKey: { uiProof in
                guard let coreClient else {
                    throw SelfwareCoreError.backendError("Native Rust substrate client unavailable.")
                }
                setPqBusy(true, "Sealing ML-DSA-65 recovery kit export inside local enclave...")
                defer { setPqBusy(false, nil) }
                return try AppleBiometricGateService.executeTwoStepPqFfiOperation(
                    coreClient: coreClient,
                    intentKind: "pq_export_recovery_key",
                    uiProof: uiProof,
                    challengeSigner: challengeSigner
                ) { coreSigner in
                    try coreClient.exportPqRecoveryKey(biometricProofSigner: coreSigner)
                }
            },
            onSplitShamirShares: { m, n, uiProof in
                guard let coreClient else {
                    throw SelfwareCoreError.backendError("Native Rust substrate client unavailable.")
                }
                setPqBusy(true, "Sealing \(m)-of-\(n) Shamir PQ recovery shares locally...")
                defer { setPqBusy(false, nil) }
                return try AppleBiometricGateService.executeTwoStepPqFfiOperation(
                    coreClient: coreClient,
                    intentKind: "pq_split_shamir",
                    uiProof: uiProof,
                    challengeSigner: challengeSigner
                ) { coreSigner in
                    try coreClient.splitPqShamirShares(
                        thresholdM: m,
                        totalN: n,
                        biometricProofSigner: coreSigner
                    )
                }
            },
            onDecodeShamirShare: { share in
                try SelfwareSubstrateClient.decodePqShamirShare(share)
            },
            onReconstructShamirShares: { shares, uiProof in
                guard let coreClient else {
                    throw SelfwareCoreError.backendError("Native Rust substrate client unavailable.")
                }
                setPqBusy(true, "Reconstructing & verifying ML-DSA-65 identity from Shamir shares...")
                defer { setPqBusy(false, nil) }
                return try AppleBiometricGateService.executeTwoStepPqShamirReconstruct(
                    coreClient: coreClient,
                    shares: shares,
                    uiProof: uiProof,
                    challengeSigner: challengeSigner
                )
            },
            onApprovePreparedIntent: { intent, proof in
                guard let coreClient else {
                    throw SelfwareCoreError.backendError("Native Rust substrate client unavailable.")
                }
                setPqBusy(true, "Attesting prepared PQ intent '\(intent.op)' via hardware enclave...")
                defer { setPqBusy(false, nil) }
                try AppleBiometricGateService.verifyHardwareBiometricProofOrThrow(proof)
                if let nonce = intent.confirmationNonce, nonce.hasPrefix("swbio_") {
                    let res = try coreClient.confirmBiometricIntent(
                        nonce: nonce,
                        selectedOption: intent.op,
                        proof: proof
                    )
                    guard res.approved else {
                        throw SelfwareCoreError.backendError("Hardware biometric intent approval rejected.")
                    }
                    return "Approved prepared intent '\(intent.op)' via hardware proof (\(proof.hsmPosture), 0 B cloud)."
                }
                return "Locally attested prepared intent '\(intent.op)' (\(proof.hsmPosture), prepare-only, 0 B cloud)."
            },
            onToggleBurnableSession: { enabled in
                guard let coreClient else {
                    throw SelfwareCoreError.backendError("Native Rust substrate client unavailable.")
                }
                let cmd = enabled
                    ? "Start a burnable ephemeral confidant session with 15 minute TTL"
                    : "Show vault security status"
                let res = try coreClient.voiceCommandWithContext(transcript: cmd)
                if let payload = res.vaultSecurityPayload {
                    return payload
                }
                return VaultSecurityPayload(
                    op: enabled ? "start_burnable_session" : "security_status",
                    status: enabled ? "burnable_session_active" : "security_status_ok",
                    burnableActive: enabled,
                    cloudEgressBytes: 0
                )
            },
            onBurnSessionNow: {
                guard let coreClient else {
                    throw SelfwareCoreError.backendError("Native Rust substrate client unavailable.")
                }
                let res = try coreClient.voiceCommandWithContext(
                    transcript: "Burn and wipe the ephemeral confidant session right now"
                )
                if let payload = res.vaultSecurityPayload {
                    return payload
                }
                return VaultSecurityPayload(
                    op: "wipe_ephemeral_session",
                    status: "ephemeral_burned",
                    burnableActive: false,
                    cloudEgressBytes: 0
                )
            },
            onShredIdentity: { uiProof in
                guard let coreClient else {
                    throw SelfwareCoreError.backendError("Native Rust substrate client unavailable.")
                }
                setPqBusy(true, "Cryptographically shredding PQ identity & enclave keys...")
                defer { setPqBusy(false, nil) }
                return try AppleBiometricGateService.executeTwoStepPqFfiOperation(
                    coreClient: coreClient,
                    intentKind: "pq_shred_identity",
                    uiProof: uiProof,
                    challengeSigner: challengeSigner
                ) { coreSigner in
                    try coreClient.shredPqIdentity(
                        alsoDeletePlatformKeys: true,
                        biometricProofSigner: coreSigner
                    )
                }
            }
        )
    }

    /// Atomically applies a quick-pick smart-clarification chip to the active Micro-App (`0 B` cloud).
    public func applyClarificationOption(_ option: ClarificationOptionModel) {
        guard let prompt = activeClarification, let coreClient = healthCoreClient else {
            activeClarification = nil
            return
        }
        guard Self.isValidMicroAppId(prompt.appId) else {
            activeClarification = nil
            let msg = "Rejected clarification apply: invalid appId '\(prompt.appId)'."
            lastOperationError = msg
            statusMessage = msg
            return
        }
        let expectedAppId = prompt.appId
        activeClarification = nil
        isAppBuildingOrMigrating = true
        activeWaitingDetail = "Unfolding micro-app adjustment: \(option.label)..."
        Task.detached(priority: .userInitiated) { [weak self] in
            do {
                let updated = try coreClient.applyClarification(
                    appId: expectedAppId,
                    domain: prompt.domain,
                    choiceId: option.id
                )
                await MainActor.run { [weak self] in
                    guard let self else { return }
                    self.isAppBuildingOrMigrating = false
                    self.activeWaitingDetail = nil
                    guard Self.isValidMicroAppId(updated.appId), updated.appId == expectedAppId else {
                        let msg = "Rejected clarification result: mismatched appId '\(updated.appId)' != '\(expectedAppId)'."
                        self.lastOperationError = msg
                        self.statusMessage = msg
                        return
                    }
                    self.apps = self.apps.map { $0.appId == updated.appId ? updated : $0 }
                    self.statusMessage = "Updated to \(option.label) · 0 B cloud."
                }
            } catch {
                await MainActor.run { [weak self] in
                    guard let self else { return }
                    self.isAppBuildingOrMigrating = false
                    self.activeWaitingDetail = nil
                    self.lastOperationError = error.localizedDescription
                    self.statusMessage = error.localizedDescription
                }
            }
        }
    }

    /// Dispatches an interactive widget action with `(opGeneration, appId, expectedVersion)` completion fencing
    /// via `sw_mobile_build_widget_action_json` + `sw_mobile_dispatch_action`, rolling back optimistic widget state on error or stale completion (`P1 #7`).
    public func handleWidgetAction(
        actionId: String,
        inputs: [String: Any],
        searchQuery: String? = nil,
        activeTab: String? = nil
    ) {
        let sendableInputs = inputs.mapValues { JsonValue.fromAny($0) }
        Task { @MainActor [weak self] in
            _ = await self?.dispatchWidgetActionFenced(
                actionId: actionId,
                inputs: sendableInputs,
                searchQuery: searchQuery,
                activeTab: activeTab
            )
        }
    }

    @discardableResult
    public func dispatchWidgetActionFenced(
        actionId: String,
        inputs: [String: JsonValue],
        searchQuery: String? = nil,
        activeTab: String? = nil
    ) async -> Bool {
        guard let client, let activeBundle = activeApp else {
            lastOperationError = "Cannot dispatch action: no active micro-app."
            statusMessage = lastOperationError
            widgetRollbackToken &+= 1
            return false
        }

        let classifiedPhase = SovereignLoadingRouter.classifyPhase(forIntent: actionId)
        if classifiedPhase == .pqSigningAttestation {
            isPqSigningOrExporting = true
            activeWaitingDetail = "Sealing encrypted vault action '\(actionId)' locally..."
        } else if classifiedPhase == .visionOcrSensorCapture {
            isVisionOrSensorCapturing = true
            activeWaitingDetail = "Capturing local vision/sensor action '\(actionId)'..."
        }
        defer {
            if classifiedPhase == .pqSigningAttestation {
                isPqSigningOrExporting = false
                activeWaitingDetail = nil
            } else if classifiedPhase == .visionOcrSensorCapture {
                isVisionOrSensorCapturing = false
                activeWaitingDetail = nil
            }
        }

        let currentAppId = activeBundle.appId
        guard Self.isValidMicroAppId(currentAppId) else {
            let msg = "Cannot dispatch action: invalid active appId '\(currentAppId)'."
            lastOperationError = msg
            statusMessage = msg
            widgetRollbackToken &+= 1
            return false
        }
        let expectedVersion = max(1, activeRenderedState?.version ?? activeBundle.version)
        nextWidgetOpGeneration &+= 1
        let fencedGen = nextWidgetOpGeneration
        let capturedEpoch = appSelectionEpoch
        let capturedPrivacyEpoch = privacyEpoch
        let priorAppState = activeAppState
        let priorRenderedState = activeRenderedState
        let exec = backgroundExecutor

        do {
            let rawResult = try await exec.run {
                let coreOpGen = max(1, client.resolveCurrentCoreOpGeneration())
                return try client.dispatchFencedWidgetAction(
                    appId: currentAppId,
                    expectedVersion: expectedVersion,
                    opGeneration: coreOpGen,
                    actionId: actionId,
                    inputs: inputs,
                    searchQuery: searchQuery,
                    activeTab: activeTab
                )
            }
            let result = rawResult.withOperationFence(
                operationId: fencedGen,
                privacyEpoch: capturedPrivacyEpoch
            )

            // P1 #8: Require `result.ok == true` and valid matching `appId` BEFORE mutating coordinator state!
            let renderedIdMatches = result.renderedState.appId.isEmpty
                || (Self.isValidMicroAppId(result.renderedState.appId) && result.renderedState.appId == currentAppId)
            guard result.ok,
                  Self.isValidMicroAppId(result.appId),
                  result.appId == currentAppId,
                  renderedIdMatches
            else {
                let reason = result.error ?? "Action dispatch returned ok == false or mismatched appId ('\(result.appId)' vs '\(currentAppId)')."
                throw SelfwareCoreError.backendError(reason)
            }

            // `(opGeneration, privacyEpoch, appId, expectedVersion)` completion fence: discard stale out-of-order completions!
            let currentVersionNow = max(1, activeRenderedState?.version ?? activeApp?.version ?? expectedVersion)
            guard privacyEpoch == capturedPrivacyEpoch,
                  activeAppId == currentAppId,
                  appSelectionEpoch == capturedEpoch,
                  currentVersionNow == expectedVersion,
                  fencedGen > committedWidgetOpGeneration
            else {
                widgetRollbackToken &+= 1
                return false
            }

            committedWidgetOpGeneration = fencedGen
            withAnimation(.easeInOut(duration: 0.18)) {
                self.activeRenderedState = result.renderedState
                self.activeAppState = self.activeAppState.merging(result.renderedState.stringStateValues) { _, live in live }
            }
            self.triggerSuccessPulse()
            if let exportPath = result.exportPath, !exportPath.isEmpty {
                self.statusMessage = "Exported encrypted file locally: \(exportPath)"
            }
            if let reply = result.spokenReply, !reply.isEmpty {
                self.voiceEngine.speakLocalReply(reply)
            }
            return true
        } catch {
            guard privacyEpoch == capturedPrivacyEpoch else {
                return false
            }
            // Roll back optimistic widget state to the prior verified snapshot (`P1 #7`).
            if activeAppId == currentAppId && appSelectionEpoch == capturedEpoch {
                let currentVersionNow = max(1, activeRenderedState?.version ?? activeApp?.version ?? expectedVersion)
                if currentVersionNow == expectedVersion && fencedGen > committedWidgetOpGeneration {
                    activeAppState = priorAppState
                    activeRenderedState = priorRenderedState
                }
            }
            widgetRollbackToken &+= 1
            lastOperationError = error.localizedDescription
            statusMessage = error.localizedDescription
            return false
        }
    }

    /// Apply a direct in-place `DirectAppEditPatch` JSON in `<2 ms` without invoking the 1.7B builder.
    @discardableResult
    public func applyDirectCustomization(appId: String, patchJson: String) -> String? {
        guard Self.isValidMicroAppId(appId) else {
            let msg = "Rejected direct patch: invalid appId '\(appId)'."
            lastOperationError = msg
            statusMessage = msg
            return msg
        }
        guard let coreClient = client as? SelfwareCoreClient else {
            return "Native Selfware core handle unavailable."
        }
        isAppBuildingOrMigrating = true
        activeWaitingDetail = "Applying direct micro-app patch locally..."
        defer {
            isAppBuildingOrMigrating = false
            activeWaitingDetail = nil
        }
        do {
            let rawEdit = try coreClient.editMicroAppDirectJson(appId: appId, patchJson: patchJson)
            if let editData = rawEdit.data(using: .utf8),
               let obj = try? JSONSerialization.jsonObject(with: editData) as? [String: Any]
            {
                if (obj["ok"] as? Bool) == false {
                    let errMsg = (obj["error"] as? String) ?? "Direct patch returned ok == false."
                    throw SelfwareCoreError.backendError(errMsg)
                }
                if let returnedId = obj["app_id"] as? String, returnedId != appId {
                    throw SelfwareCoreError.backendError("Direct patch app_id mismatch ('\(returnedId)' != '\(appId)').")
                }
            }
            let updated = try coreClient.getMicroApp(appId: appId)
            guard Self.isValidMicroAppId(updated.appId), updated.appId == appId else {
                throw SelfwareCoreError.backendError("Loaded micro-app appId mismatch ('\(updated.appId)' != '\(appId)').")
            }
            let updatedApps = try coreClient.listMicroApps()
            apps = updatedApps
            controlPlaneStore.syncCheckpointsFromVaultApps(updatedApps)
            selectApp(updated)
            triggerSuccessPulse()
            statusMessage = "Customized \(updated.name) -> v\(updated.version) (<2ms, 0 B egress)"
            return nil
        } catch {
            lastOperationError = error.localizedDescription
            statusMessage = error.localizedDescription
            return error.localizedDescription
        }
    }

    /// Synchronously rolls back `appId` to its previous encrypted vault snapshot (`SelfwareSubstrateE2ETests` contract).
    public func rollbackApp(appId: String) {
        guard Self.isValidMicroAppId(appId) else {
            let msg = "Rejected rollback: invalid appId '\(appId)'."
            lastOperationError = msg
            statusMessage = msg
            return
        }
        guard let client else { return }
        isAppBuildingOrMigrating = true
        activeWaitingDetail = "Unfolding previous verified micro-app snapshot..."
        defer {
            isAppBuildingOrMigrating = false
            activeWaitingDetail = nil
        }
        do {
            let reverted = try client.rollbackMicroApp(appId: appId)
            guard Self.isValidMicroAppId(reverted.appId), reverted.appId == appId else {
                throw SelfwareCoreError.backendError("Rollback bundle appId mismatch ('\(reverted.appId)' != '\(appId)').")
            }
            let updatedApps = try client.listMicroApps()
            apps = updatedApps
            controlPlaneStore.syncCheckpointsFromVaultApps(updatedApps)
            appSelectionEpoch &+= 1
            selectApp(reverted)
            widgetRollbackToken &+= 1
            triggerSuccessPulse()
            voiceEngine.speakLocalReply("Rolled back \(reverted.name) to version \(reverted.version).")
        } catch {
            lastOperationError = error.localizedDescription
            statusMessage = error.localizedDescription
        }
    }

    /// Async off-`@MainActor` rollback entry point used by `ControlPlaneStore` checkpoint recovery.
    @discardableResult
    public func rollbackAppAsync(appId: String) async -> Result<MicroAppBundle, Error> {
        guard Self.isValidMicroAppId(appId) else {
            let err = SelfwareCoreError.backendError("Rejected rollback: invalid appId '\(appId)'.")
            lastOperationError = err.localizedDescription
            statusMessage = err.localizedDescription
            return .failure(err)
        }
        guard let client else {
            return .failure(SelfwareCoreError.handleDestroyed)
        }
        let exec = backgroundExecutor
        do {
            let (reverted, updatedApps) = try await exec.run {
                let rev = try client.rollbackMicroApp(appId: appId)
                let all = try client.listMicroApps()
                return (rev, all)
            }
            guard Self.isValidMicroAppId(reverted.appId), reverted.appId == appId else {
                throw SelfwareCoreError.backendError("Rollback bundle appId mismatch ('\(reverted.appId)' != '\(appId)').")
            }
            apps = updatedApps
            controlPlaneStore.syncCheckpointsFromVaultApps(updatedApps)
            appSelectionEpoch &+= 1
            selectApp(reverted)
            widgetRollbackToken &+= 1
            triggerSuccessPulse()
            voiceEngine.speakLocalReply("Rolled back \(reverted.name) to version \(reverted.version).")
            return .success(reverted)
        } catch {
            lastOperationError = error.localizedDescription
            statusMessage = error.localizedDescription
            return .failure(error)
        }
    }

    private static func tryInitializeNativeClient(
        modelsDirectory: URL,
        vaultDirectory: URL,
        privacyMode: PrivacyMode
    ) -> Result<SelfwareSubstrateClient, Error> {
        let tier = DeviceJetsamTier.detect()
        let recommendedContext: UInt32
        switch tier {
        case .ram4GB: recommendedContext = 2048
        case .ram6GB: recommendedContext = 4096
        case .ram8GBPlus: recommendedContext = 8192
        }
        return Result {
            try SelfwareSubstrateClient(
                modelsDirectory: modelsDirectory,
                vaultDirectory: vaultDirectory,
                privacyMode: privacyMode,
                maxContext: recommendedContext,
                kvPrecision: .rotatedQ4_0
            )
        }
    }

    private static func seedUiTest27WidgetApp(using client: SelfwareSubstrateClient) {
        guard let seeded = try? client.buildOrEditMicroApp(
            appId: "",
            voiceInstruction: "Seed 27-widget test suite",
            neuralBundleJson: Self.uiTest27WidgetBundleJson,
            onToken: { _ in true }
        ) else {
            return
        }

        _ = try? client.dispatchAction(
            appId: seeded.appId,
            actionId: "act_append",
            inputs: [
                "title": "Audit 27 widgets",
                "status": "To Do",
                "label": "Audit 27 widgets",
                "score": 8,
                "category": "Alpha",
                "checked": false,
                "date": "2026-12-14",
            ]
        )
        _ = try? client.dispatchAction(
            appId: seeded.appId,
            actionId: "act_append",
            inputs: [
                "title": "Verify RotatedQ4_0",
                "status": "In Progress",
                "label": "Verify RotatedQ4_0",
                "score": 9,
                "category": "Beta",
                "checked": true,
                "date": "2026-12-14",
            ]
        )
        _ = try? client.dispatchAction(
            appId: seeded.appId,
            actionId: "act_append_card",
            inputs: [
                "front": "What is FSRS-5?",
                "back": "Free Spaced Repetition Scheduler v5",
                "stability_days": 1.2,
                "difficulty": 5.0,
                "due_day": 1,
                "reps": 0,
                "lapses": 0,
            ]
        )
        _ = try? client.dispatchAction(
            appId: seeded.appId,
            actionId: "act_append_card",
            inputs: [
                "front": "What is RotatedQ4_0?",
                "back": "4-bit normalized Sylvester FWHT KV cache",
                "stability_days": 3.1,
                "difficulty": 4.2,
                "due_day": 3,
                "reps": 1,
                "lapses": 0,
            ]
        )
        _ = try? client.dispatchAction(
            appId: seeded.appId,
            actionId: "act_set_chips",
            inputs: [
                "chips": ["Add Trend Chart", "Review Flashcards", "Export Vault CSV"],
            ]
        )
    }

    private static let uiTest27WidgetBundleJson: String = #"""
    {
      "id": "uitest_27_widgets",
      "title": "27-Widget Parity Suite",
      "version": 1,
      "accent_hex": "#7C3AED",
      "description": "Deterministic 27-widget encrypted UI test micro-app",
      "created_by_model": "lfm3-1.7b-gsq-1gb",
      "kv_precision": "RotatedQ4_0",
      "swl_workflow": {
        "name": "uitest_27_widgets_workflow",
        "triggers": [],
        "actions": [
          {
            "type": "AppendRecord",
            "id": "act_append",
            "collection": "items",
            "fields": ["title", "status", "label", "score", "category", "checked", "date"]
          },
          {
            "type": "UpdateRecord",
            "id": "act_move",
            "collection": "items",
            "key_field": "id",
            "fields": ["status"]
          },
          {
            "type": "AppendRecord",
            "id": "act_append_card",
            "collection": "cards",
            "fields": ["front", "back", "stability_days", "difficulty", "due_day", "reps", "lapses"]
          },
          {
            "type": "UpdateRecord",
            "id": "act_review",
            "collection": "cards",
            "key_field": "id",
            "fields": ["stability_days", "difficulty", "due_day", "reps", "lapses"]
          },
          {
            "type": "ToggleRecordField",
            "id": "act_toggle",
            "collection": "items",
            "key_field": "id",
            "field": "checked"
          },
          {
            "type": "SetStateValue",
            "id": "act_set_state",
            "key": "selected_cat",
            "value_field": "category"
          },
          {
            "type": "SetStateValue",
            "id": "act_set_chips",
            "key": "proactive_chips",
            "value_field": "chips"
          },
          {
            "type": "ComputeSummary",
            "id": "act_streak",
            "source_collection": "items",
            "target_metric": "streak_days",
            "operation": "count"
          },
          {
            "type": "ComputeSummary",
            "id": "act_goal_pct",
            "source_collection": "items",
            "target_metric": "goal_pct",
            "operation": { "percent_of_goal": { "goal": 100.0 } }
          },
          {
            "type": "SpeakText",
            "id": "act_speak",
            "template": "Action verified on {{streak_days}} records."
          }
        ],
        "guardrails": [
          {
            "id": "gr_airgap",
            "description": "Zero cloud egress",
            "check": { "type": "ForbidNetworkEgress" }
          },
          {
            "id": "gr_local",
            "description": "Local vault only",
            "check": { "type": "RequireLocalStorageOnly" }
          }
        ]
      },
      "ui_tree": {
        "type": "VStack",
        "id": "root_vstack",
        "spacing": 12,
        "children": [
          {
            "type": "SuggestionChips",
            "id": "chips_next",
            "title": "Next Steps",
            "source_key": "proactive_chips",
            "max_chips": 3,
            "action_id": "act_speak"
          },
          {
            "type": "KanbanBoard",
            "id": "kanban_tasks",
            "title": "Task Board",
            "collection": "items",
            "title_field": "title",
            "status_field": "status",
            "columns": ["To Do", "In Progress", "Done"],
            "move_action_id": "act_move",
            "add_action_id": "act_append"
          },
          {
            "type": "FlashcardDeck",
            "id": "deck_cards",
            "title": "Spaced Repetition",
            "collection": "cards",
            "front_field": "front",
            "back_field": "back",
            "stability_field": "stability_days",
            "difficulty_field": "difficulty",
            "due_field": "due_day",
            "review_action_id": "act_review"
          },
          {
            "type": "TabGroup",
            "id": "tabs_main",
            "active_tab_id": "tab_overview",
            "tabs": [
              {
                "id": "tab_overview",
                "title": "Overview",
                "icon": "house",
                "content": {
                  "type": "VStack",
                  "id": "v_overview",
                  "spacing": 10,
                  "children": [
                    {
                      "type": "Card",
                      "id": "card_kpi",
                      "title": "Overview",
                      "subtitle": "All 27 widgets",
                      "children": [
                        {
                          "type": "HStack",
                          "id": "h_kpi",
                          "spacing": 8,
                          "children": [
                            { "type": "Text", "id": "txt_hdr", "content": "Ready", "style": "headline" },
                            { "type": "Markdown", "id": "md_info", "content": "**100% local**" },
                            { "type": "Metric", "id": "met_streak", "label": "Records", "value_key": "streak_days", "unit": "items" }
                          ]
                        },
                        { "type": "ProgressBar", "id": "pb_goal", "label": "Goal", "value_key": "goal_pct", "goal": 100.0, "unit": "%", "accent_hex": "#10B981" }
                      ]
                    },
                    { "type": "SearchBar", "id": "sb_items", "placeholder": "Filter...", "target_collection": "items", "filter_fields": ["title", "category"] },
                    { "type": "Checklist", "id": "cl_items", "title": "Checklist", "collection": "items", "label_field": "label", "checked_field": "checked", "toggle_action_id": "act_toggle", "add_action_id": "act_append" },
                    { "type": "LineChart", "id": "lc_trend", "title": "Trend", "series_key": "items", "x_field": "date", "y_field": "score", "max_points": 14 },
                    { "type": "BarChart", "id": "bc_bars", "title": "Bars", "collection": "items", "x_field": "category", "y_field": "score", "max_bars": 10 },
                    {
                      "type": "List",
                      "id": "ls_items",
                      "title": "Feed",
                      "collection_key": "items",
                      "item_template": { "type": "Text", "id": "ls_tpl", "content": "{{label}}" }
                    },
                    {
                      "type": "Table",
                      "id": "tb_items",
                      "title": "Table",
                      "collection_key": "items",
                      "columns": [
                        { "key": "title", "label": "Title" },
                        { "key": "status", "label": "Status" }
                      ]
                    }
                  ]
                }
              },
              {
                "id": "tab_controls",
                "title": "Controls",
                "icon": "log",
                "content": {
                  "type": "VStack",
                  "id": "v_controls",
                  "spacing": 10,
                  "children": [
                    {
                      "type": "Form",
                      "id": "form_main",
                      "title": "Log",
                      "submit_action_id": "act_append",
                      "children": [
                        { "type": "TextInput", "id": "ti_label", "field_key": "label", "label": "Label", "placeholder": "Item", "multiline": false },
                        { "type": "NumberInput", "id": "ni_score", "label": "Score", "field": "score", "placeholder": "5", "min": 0.0, "max": 100.0, "step": 1.0, "unit": "pts" },
                        { "type": "Slider", "id": "sl_score", "label": "Intensity", "field": "score", "min": 1.0, "max": 10.0, "step": 1.0, "value": 5.0, "unit": "/10", "action_id": "act_set_state" },
                        { "type": "SegmentedControl", "id": "seg_cat", "label": "Category", "field": "category", "options": ["Alpha", "Beta"], "selected": "Alpha", "action_id": "act_set_state" },
                        { "type": "DatePicker", "id": "dp_date", "label": "When", "field": "date", "include_time": true },
                        { "type": "Toggle", "id": "tg_done", "field_key": "checked", "label": "Checked", "default_value": true },
                        { "type": "Button", "id": "btn_submit", "label": "Save", "action_id": "act_append", "style": "primary" },
                        { "type": "VoicePromptButton", "id": "vpb_voice", "label": "Speak", "prompt_hint": "Say item", "action_id": "act_speak" }
                      ]
                    },
                    { "type": "Timer", "id": "tm_focus", "label": "Timer", "duration_seconds": 300, "on_complete_action_id": "act_speak" }
                  ]
                }
              }
            ]
          }
        ]
      }
    }
    """#
}

/// Thread-safe weak coordinator box avoiding Swift 6 `#SendableClosureCaptures` warnings on `weak self`.
private final class WeakCoordinatorRef: @unchecked Sendable {
    weak var value: SubstrateAppCoordinator?
    init(_ value: SubstrateAppCoordinator) {
        self.value = value
    }
}

/// Thread-safe cancellation flag propagating `false` (`0`) into native token callbacks.
private final class SynthesisCancelFlag: @unchecked Sendable {
    private let lock = NSLock()
    private var cancelled = false
    private var nativeCancelDispatched = false

    var isCancelled: Bool {
        lock.lock()
        defer { lock.unlock() }
        return cancelled
    }

    func cancel() {
        lock.lock()
        cancelled = true
        lock.unlock()
    }

    func markNativeCancelDispatchedOnce() -> Bool {
        lock.lock()
        defer { lock.unlock() }
        if nativeCancelDispatched {
            return false
        }
        nativeCancelDispatched = true
        return true
    }
}

/// Public alias ensuring both `SubstrateRootView` and `SelfwareSubstrateRootView` share 100% of the UI.
public typealias SelfwareSubstrateRootView = SubstrateRootView

/// Thread-safe token buffer used inside `sw_mobile_voice_command` streaming callback.
private final class MorphTokenBuffer: @unchecked Sendable {
    private let lock = NSLock()
    private var buffer: String = ""
    private var tokenCount: Int = 0

    func append(_ token: String) -> (snapshot: String, tokenCount: Int) {
        lock.lock()
        defer { lock.unlock() }
        buffer.append(token)
        tokenCount += 1
        return (buffer, tokenCount)
    }
}

/// Animated horizontal reading shimmer ribbon during active on-device prefill/decode.
/// Automatically falls back to a calm static progress indicator under Reduce Motion or thermal throttling.
private struct LivingTelemetryShimmerRibbon: View {
    let accentColor: Color
    let calmMode: Bool

    @State private var shimmerPhase: CGFloat = -0.6

    var body: some View {
        GeometryReader { geo in
            ZStack(alignment: .leading) {
                Capsule()
                    .fill(SelfwarePalette.hairline.opacity(0.85))
                if calmMode {
                    Capsule()
                        .fill(accentColor.opacity(0.85))
                        .frame(width: max(24, geo.size.width * 0.42))
                } else {
                    Capsule()
                        .fill(
                            LinearGradient(
                                colors: [
                                    accentColor.opacity(0.0),
                                    accentColor.opacity(0.85),
                                    SelfwarePalette.chromeAccent,
                                    accentColor.opacity(0.85),
                                    accentColor.opacity(0.0),
                                ],
                                startPoint: .leading,
                                endPoint: .trailing
                            )
                        )
                        .frame(width: max(56, geo.size.width * 0.45))
                        .offset(x: shimmerPhase * geo.size.width)
                }
            }
            .clipShape(Capsule())
        }
        .frame(height: 4)
        .onAppear {
            guard !calmMode else { return }
            shimmerPhase = -0.55
            withAnimation(.easeInOut(duration: 1.15).repeatForever(autoreverses: false)) {
                shimmerPhase = 1.15
            }
        }
    }
}

/// Emerald `KV REUSE ⚡` pulse pill rendered whenever `reusedPrefixTokens > 0`.
private struct KvReusePulseBadge: View {
    let reusedPrefixTokens: Int
    let pulseActive: Bool
    let calmMode: Bool

    var body: some View {
        let emerald = SelfwarePalette.statusVerified
        let emeraldInk = SelfwarePalette.statusVerifiedInk
        HStack(spacing: 4) {
            Text("KV REUSE ⚡")
                .font(.caption2.monospaced().weight(.bold))
            Text("\(reusedPrefixTokens) tok")
                .font(.caption2.monospaced())
        }
        .lineLimit(1)
        .fixedSize(horizontal: true, vertical: false)
        .foregroundStyle(emeraldInk)
        .padding(.horizontal, 7)
        .padding(.vertical, 3)
        .background(emerald.opacity(pulseActive ? 0.24 : 0.14))
        .overlay(
            Capsule()
                .strokeBorder(emerald.opacity(pulseActive ? 0.92 : 0.48), lineWidth: pulseActive ? 1.4 : 1.0)
        )
        .clipShape(Capsule())
        .shadow(
            color: (pulseActive && !calmMode) ? emerald.opacity(0.45) : .clear,
            radius: (pulseActive && !calmMode) ? 6 : 0
        )
        .scaleEffect((pulseActive && !calmMode) ? 1.03 : 1.0)
        .animation(calmMode ? nil : .easeInOut(duration: 0.25), value: pulseActive)
        .accessibilityLabel("KV prefix reuse: \(reusedPrefixTokens) tokens")
    }
}

/// Compact 16-band live equalizer strip displayed inside the listening dock alongside quick voice chips.
private struct MiniSpectrumBarStrip: View {
    let bands: [Double]
    let calmMode: Bool

    var body: some View {
        let count = PcmSpectrumAnalyzer.bandCount
        HStack(alignment: .center, spacing: 2.5) {
            ForEach(0..<count, id: \.self) { idx in
                let raw = idx < bands.count ? bands[idx] : 0.0
                let clamped = raw.isFinite ? max(0.0, min(1.0, raw)) : 0.0
                let barHeight: CGFloat = calmMode ? 4.0 : max(3.0, CGFloat(clamped) * 16.0)
                Capsule()
                    .fill(clamped > 0.62 ? SelfwarePalette.chromeAccent : SelfwarePalette.statusVerified)
                    .frame(width: 3, height: barHeight)
            }
        }
        .frame(height: 18)
        .accessibilityHidden(true)
    }
}

/// Transient modal sheets triggered from the Floating Phi Orb's 6-action Radial Command Ring,
/// the collapsible bottom Thumb Capsule, or 1-tap studio cards inside `appSwitcherSheet`.
public enum SubstrateModalSheet: String, CaseIterable, Identifiable, Equatable, Sendable {
    case morphType = "morph_type"
    case switchApp = "switch_app"
    case privacyPeripherals = "privacy_peripherals"
    case models = "models"
    case workspaceScm = "workspace_scm"
    case pqWallet = "pq_wallet"
    case liveSculptor = "live_sculptor"
    case pqPercolatorPublish = "pq_percolator_publish"
    case hardwareSetupPoh = "hardware_setup_poh"
    case markdownContext = "markdown_context"
    case heartbeatPipelineSynergy = "heartbeat_pipeline_synergy"
    case deepAssistantAndMigrations = "deep_assistant_and_migrations"
    case automationDataflow = "automation_dataflow"
    case visionSelfMaintenance = "vision_self_maintenance"
    case hardwareExperimentLab = "hardware_experiment_lab"
    case sovereignSaasCowork = "sovereign_saas_cowork"
    case loadingGallery = "loading_gallery"
    case invisibleForcesCoach = "invisible_forces_coach"
    case singularityJourney = "singularity_journey"
    case modelHealth = "model_health"
    case endpointEnablement = "endpoint_enablement"
    case kaleidoDayNight = "kaleido_day_night"
    case nocturneNight = "nocturne_night"
    case nanoBananaWait = "nano_banana_wait"
    case swipeArcade = "swipe_arcade"
    case swipeArcadeNight = "swipe_arcade_night"
    case topChartsWidgets = "top_charts_widgets"
    case topChartsNight = "top_charts_night"
    case phiMetaAgent = "phi_meta_agent"
    case phiMetaAgentNight = "phi_meta_agent_night"
    case sovereignLanMesh = "sovereign_lan_mesh"
    case sovereignLanMeshNight = "sovereign_lan_mesh_night"
    case composableStudio = "composable_studio"
    case composableStudioNight = "composable_studio_night"
    case controlPlane = "control_plane"

    public var id: String { rawValue }

    /// Resolves a launch environment dictionary (`SELFWARE_SIM_SHEET`) to a modal sheet route.
    public static func fromLaunchEnvironment(_ env: [String: String]) -> SubstrateModalSheet? {
        guard let raw = env["SELFWARE_SIM_SHEET"]?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !raw.isEmpty
        else {
            return nil
        }
        switch raw {
        case "privacy": return .privacyPeripherals
        case "models": return .models
        case "workspace": return .workspaceScm
        case "pq_wallet": return .pqWallet
        case "live_sculptor": return .liveSculptor
        case "pq_percolator_publish": return .pqPercolatorPublish
        case "hardware_setup_poh": return .hardwareSetupPoh
        case "markdown_context": return .markdownContext
        case "switch": return .switchApp
        case "loading_gallery": return .loadingGallery
        case "invisible_forces_coach", "invisible_forces": return .invisibleForcesCoach
        case "singularity_journey", "singularity": return .singularityJourney
        case "model_health", "model_doctor": return .modelHealth
        case "endpoint_enablement", "enablement": return .endpointEnablement
        case "kaleido_day_night", "kaleido_day", "kaleido": return .kaleidoDayNight
        case "nocturne_night", "kaleido_night", "nocturne": return .nocturneNight
        case "nano_banana_wait", "nano_banana", "wait_screen": return .nanoBananaWait
        case "swipe_arcade", "fox_dodge", "arcade": return .swipeArcade
        case "swipe_arcade_night", "fox_dodge_night": return .swipeArcadeNight
        case "top_charts_widgets", "top_charts", "widgy": return .topChartsWidgets
        case "top_charts_night", "widgy_night": return .topChartsNight
        case "phi_meta_agent", "phi_meta", "simplex": return .phiMetaAgent
        case "phi_meta_agent_night", "phi_meta_night": return .phiMetaAgentNight
        case "sovereign_lan_mesh", "sovereign_lan_mesh_studio", "open_sovereign_lan_mesh_studio", "lan_mesh", "p2p_mesh":
            return .sovereignLanMesh
        case "sovereign_lan_mesh_night", "lan_mesh_night", "p2p_mesh_night":
            return .sovereignLanMeshNight
        case "composable_studio", "composable_component_studio", "open_composable_component_studio":
            return .composableStudio
        case "composable_studio_night", "composable_component_studio_night":
            return .composableStudioNight
        case "control_plane", "hardened_control_plane", "open_hardened_control_plane_btn":
            return .controlPlane
        default: return Self(rawValue: raw)
        }
    }

    /// The 4 canonical sovereign flagship studios reachable in 1 tap from the compact Thumb Capsule.
    public static let flagshipStudios: [SubstrateModalSheet] = [
        .liveSculptor,
        .pqPercolatorPublish,
        .hardwareSetupPoh,
        .markdownContext,
    ]

    /// All 10 sovereign studios (#1–#10) reachable in 1 tap from the unified studio switcher.
    public static let allSovereignStudios: [SubstrateModalSheet] = [
        .liveSculptor,
        .pqPercolatorPublish,
        .hardwareSetupPoh,
        .markdownContext,
        .heartbeatPipelineSynergy,
        .deepAssistantAndMigrations,
        .automationDataflow,
        .visionSelfMaintenance,
        .hardwareExperimentLab,
        .sovereignSaasCowork,
    ]

    public var studioTitle: String {
        switch self {
        case .liveSculptor: return "100-App Live UI Sculptor"
        case .pqPercolatorPublish: return "PQ Wallet · Percolator · Publish"
        case .hardwareSetupPoh: return "Hardware + swpoh1 Setup"
        case .markdownContext: return "4-File Markdown Context"
        case .heartbeatPipelineSynergy: return "Heartbeat · 6-Stage ETL · 12 Synergies"
        case .deepAssistantAndMigrations: return "Deep Assistant · Permissions · Vault"
        case .automationDataflow: return "Automation Data-Flow & Requirements"
        case .visionSelfMaintenance: return "Live Vision · 16 Self-Help Programs"
        case .hardwareExperimentLab: return "Hardware & AI Experiment Lab"
        case .sovereignSaasCowork: return "Sovereign SaaS & Cowork (16 Apps)"
        case .morphType: return "Morph / Type"
        case .switchApp: return "Switch App"
        case .privacyPeripherals: return "Privacy & Peripherals"
        case .models: return "On-Device Models"
        case .workspaceScm: return "Encrypted Workspace SCM"
        case .pqWallet: return "PQ Sovereign Wallet"
        case .loadingGallery: return "Sovereign Flowy Canvases"
        case .invisibleForcesCoach: return "Invisible Forces & Smart Coach"
        case .singularityJourney: return "Self-Singularity & Privacy Journey"
        case .modelHealth: return "10-Axis Model Doctor & Safety Passports"
        case .endpointEnablement: return "Endpoint & Local-Stack Enablement"
        case .kaleidoDayNight: return "Kaleido Day & Nocturne Night Folios"
        case .nocturneNight: return "Nocturne Intaglio Night Folio"
        case .nanoBananaWait: return "Nano Banana Kinetic Wait-Screens"
        case .swipeArcade, .swipeArcadeNight: return "Swipe-Arcade & 1-Gesture Productivity"
        case .topChartsWidgets, .topChartsNight: return "Top-Charts Widgets & Micro-Productivity"
        case .phiMetaAgent, .phiMetaAgentNight: return "Phi Policy Meta-Agent & Simplex Shield"
        case .sovereignLanMesh, .sovereignLanMeshNight: return "Sovereign LAN P2P Mesh & Cross-Device Studio"
        case .composableStudio, .composableStudioNight: return "Composable Component Studio (16 Modules)"
        case .controlPlane: return "Hardened Control Plane"
        }
    }

    public var studioShortLabel: String {
        switch self {
        case .liveSculptor: return "Sculptor"
        case .pqPercolatorPublish: return "PQ"
        case .hardwareSetupPoh: return "Setup"
        case .markdownContext: return "Docs"
        case .heartbeatPipelineSynergy: return "Pulse"
        case .deepAssistantAndMigrations: return "Assist"
        case .automationDataflow: return "Flows"
        case .visionSelfMaintenance: return "Vision"
        case .hardwareExperimentLab: return "Lab"
        case .sovereignSaasCowork: return "SaaS"
        case .morphType: return "Morph"
        case .switchApp: return "Apps"
        case .privacyPeripherals: return "Privacy"
        case .models: return "Models"
        case .workspaceScm: return "Vault"
        case .pqWallet: return "Wallet"
        case .loadingGallery: return "Canvases"
        case .invisibleForcesCoach: return "Forces"
        case .singularityJourney: return "Singularity"
        case .modelHealth: return "Doctor"
        case .endpointEnablement: return "Endpoints"
        case .kaleidoDayNight: return "Kaleido"
        case .nocturneNight: return "Nocturne"
        case .nanoBananaWait: return "Kinetic"
        case .swipeArcade, .swipeArcadeNight: return "Arcade"
        case .topChartsWidgets, .topChartsNight: return "Widgets"
        case .phiMetaAgent, .phiMetaAgentNight: return "Phi-Meta"
        case .sovereignLanMesh, .sovereignLanMeshNight: return "LAN Mesh"
        case .composableStudio, .composableStudioNight: return "Components"
        case .controlPlane: return "Control"
        }
    }

    public var studioSubtitle: String {
        switch self {
        case .liveSculptor: return "100 archetypes · Tap-to-Sculpt · 120 Hz live tuner"
        case .pqPercolatorPublish: return "24-word FIPS 203/204 · 7 invariants · 6-gate store"
        case .hardwareSetupPoh: return "\(DeviceHardwareIdentity.current.marketingName) · Human Key · 6-step setup"
        case .markdownContext: return "INTENT · CANONICAL · CONTEXT · EVOLUTION_LOG"
        case .heartbeatPipelineSynergy: return "HEARTBEAT.md · ETL1 Integer Cents · 12 Synergies"
        case .deepAssistantAndMigrations: return "Best Intentions · Burnable RAM · 16 Guides · Vault v2"
        case .automationDataflow: return "SADG v1 Cron & Triggers · Dry-Run Tracer · Kill-Switch"
        case .visionSelfMaintenance: return "Mirage-UI 22 MB · 3-Tier VLM · 16 Camera & Sensor Tools"
        case .hardwareExperimentLab: return "RTL-SDR RX · IMU · Audio DSP · Video ROI · Replay AI Sandbox"
        case .sovereignSaasCowork: return "16 Zero-Subscription SaaS Apps · Offline STT · $1,371/mo Saved"
        case .loadingGallery: return "6 Live Native Generative Waiting Canvases · 0 B Cloud"
        case .invisibleForcesCoach: return "RX-Only RF · Nyquist FFT · Quarantine · Forgiving Coach · Apple Pay"
        case .singularityJourney: return "Dual-Ring Privacy & Agency · Mechanistic Compute · 5 PQ Proofs"
        case .modelHealth: return "swpass-v1 Trust Shield · Looped L=1..4 Clamp · Quarantine Airlock"
        case .endpointEnablement: return "6-Tier Radar · 1-Tap Local Spawner · OpenRouter ZDR · selfware.toml"
        case .kaleidoDayNight, .nocturneNight: return "Sharp 0-2px Color E-Ink · 17.1:1 Day / 14.1:1 Night WCAG AAA"
        case .nanoBananaWait: return "Fox Wax-Press · Nocturne Astrolabe · Tensor Prism Chronograph"
        case .swipeArcade, .swipeArcadeNight: return "Fox Lane Dodge · Vellum 2048 · Inbox Zero 4-Way Triage · FSRS"
        case .topChartsWidgets, .topChartsNight: return "Widgy Bento · Drafts 0ms · Mononote · Things 3 + · One Sec · PQ PDF"
        case .phiMetaAgent, .phiMetaAgentNight: return "0-Token VoC · 18-LoRA Subspace · Portfolio Hibernate · <16KiB Bandit"
        case .sovereignLanMesh, .sovereignLanMeshNight: return "ML-KEM-768 SAS · Airlock Drop · Duo CRDT · <150ms Silicon Booster"
        case .composableStudio, .composableStudioNight: return "Workflows · Reminders · Productivity · General Charts · 0 B Cloud"
        case .controlPlane: return "Execution Modes · PDVR Swarm · HW-Signed Diffs · Pinned LAN"
        default: return studioTitle
        }
    }

    public var studioSfSymbol: String {
        switch self {
        case .liveSculptor: return "wand.and.stars"
        case .pqPercolatorPublish: return "lock.shield.fill"
        case .hardwareSetupPoh: return "cpu"
        case .markdownContext: return "doc.text"
        case .heartbeatPipelineSynergy: return "waveform.path.ecg"
        case .deepAssistantAndMigrations: return "bubble.left.and.bubble.right.fill"
        case .automationDataflow: return "point.3.connected.trianglepath.dotted"
        case .visionSelfMaintenance: return "viewfinder"
        case .hardwareExperimentLab: return "antenna.radiowaves.left.and.right"
        case .sovereignSaasCowork: return "briefcase.fill"
        case .morphType: return "keyboard"
        case .switchApp: return "square.grid.2x2"
        case .privacyPeripherals: return "hand.raised.fill"
        case .models: return "square.stack.3d.up"
        case .workspaceScm: return "externaldrive.badge.checkmark"
        case .pqWallet: return "key.fill"
        case .loadingGallery: return "sparkles"
        case .invisibleForcesCoach: return "waveform.badge.magnifyingglass"
        case .singularityJourney: return "crown.fill"
        case .modelHealth: return "stethoscope"
        case .endpointEnablement: return "server.rack"
        case .kaleidoDayNight: return "book.pages.fill"
        case .nocturneNight: return "moon.stars.fill"
        case .nanoBananaWait: return "seal.fill"
        case .swipeArcade, .swipeArcadeNight: return "gamecontroller.fill"
        case .topChartsWidgets, .topChartsNight: return "rectangle.3.group.fill"
        case .phiMetaAgent, .phiMetaAgentNight: return "cpu.fill"
        case .sovereignLanMesh, .sovereignLanMeshNight: return "point.3.connected.trianglepath.dotted"
        case .composableStudio, .composableStudioNight: return "square.grid.2x2.fill"
        case .controlPlane: return "slider.horizontal.3"
        }
    }

    public var studioBadgeLabel: String {
        switch self {
        case .liveSculptor: return "100 APPS"
        case .pqPercolatorPublish: return "ML-DSA-65"
        case .hardwareSetupPoh: return "SWPOH1"
        case .markdownContext: return "0\u{00A0}B CLOUD"
        case .heartbeatPipelineSynergy: return "0\u{00A0}B PULSE"
        case .deepAssistantAndMigrations: return "0\u{00A0}B VAULT"
        case .automationDataflow: return "0\u{00A0}B FLOW"
        case .visionSelfMaintenance: return "0\u{00A0}B VISION"
        case .hardwareExperimentLab: return "0\u{00A0}B LAB"
        case .sovereignSaasCowork: return "0\u{00A0}B SAAS"
        case .loadingGallery: return "6 CANVASES"
        case .invisibleForcesCoach: return "0\u{00A0}B SENSORS"
        case .singularityJourney: return "0\u{00A0}B RANK"
        case .modelHealth: return "SWPASS-V1"
        case .endpointEnablement: return "ZDR AIRLOCK"
        case .kaleidoDayNight, .nocturneNight: return "AAA E-INK"
        case .nanoBananaWait: return "120\u{00A0}HZ"
        case .swipeArcade, .swipeArcadeNight: return "8\u{00A0}APPS"
        case .topChartsWidgets, .topChartsNight: return "16\u{00A0}APPS"
        case .phiMetaAgent, .phiMetaAgentNight: return "LEAN\u{00A0}#35"
        case .sovereignLanMesh, .sovereignLanMeshNight: return "0\u{00A0}B WAN"
        case .composableStudio, .composableStudioNight: return "16\u{00A0}COMPS"
        case .controlPlane: return "HW-SIGNED"
        default: return "LOCAL"
        }
    }

    /// P1 iPadOS Rule 5 sweep: multi-pane studios & full-canvas sheets adopt `.presentationSizing(.page)` on iOS 18+
    /// so `13" iPad Air` renders a wide full-page sheet (`>= 680pt`) instead of a boxed `540x620pt` FormSheet.
    public var usesAdaptivePageSheetSizing: Bool {
        switch self {
        case .morphType, .switchApp:
            return false
        default:
            return true
        }
    }
}

/// Sleek collapsible bottom Thumb Capsule + Quiet Pulse Dot surfacing 1-tap access to all 4 sovereign studios
/// while remaining clear of the trailing Floating Phi Orb and honoring Apple HIG (`>= 44pt`, AX4, RTL).
public struct SubstrateThumbStudioCapsule: View {
    @Binding public var isExpanded: Bool
    public let airGapLocked: Bool
    public let calmMode: Bool
    public let appearanceMode: SubstrateAppearanceMode
    public let onCycleAppearanceMode: (() -> Void)?
    public let onResetAppearanceToSystem: (() -> Void)?
    public let onOpenStudio: (SubstrateModalSheet) -> Void

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @State private var pulseExpanded: Bool = false

    public init(
        isExpanded: Binding<Bool>,
        airGapLocked: Bool,
        calmMode: Bool = false,
        appearanceMode: SubstrateAppearanceMode = .system,
        onCycleAppearanceMode: (() -> Void)? = nil,
        onResetAppearanceToSystem: (() -> Void)? = nil,
        onOpenStudio: @escaping (SubstrateModalSheet) -> Void
    ) {
        self._isExpanded = isExpanded
        self.airGapLocked = airGapLocked
        self.calmMode = calmMode
        self.appearanceMode = appearanceMode
        self.onCycleAppearanceMode = onCycleAppearanceMode
        self.onResetAppearanceToSystem = onResetAppearanceToSystem
        self.onOpenStudio = onOpenStudio
    }

    private var pulseColor: Color {
        airGapLocked ? SelfwarePalette.statusVerified : SelfwarePalette.statusPartial
    }

    public var body: some View {
        let radius: CGFloat = dynamicTypeSize.isAccessibilitySize ? 18 : 24
        return Group {
            if isExpanded {
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 4) {
                        quietPulseToggleButton(showCollapsedLabel: false)
                        if onCycleAppearanceMode != nil {
                            appearanceModeToggleButton(compact: true)
                        }
                        ForEach(SubstrateModalSheet.flagshipStudios) { studio in
                            compactStudioButton(studio)
                        }
                    }
                    V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                        quietPulseToggleButton(showCollapsedLabel: false)
                        if onCycleAppearanceMode != nil {
                            appearanceModeToggleButton(compact: true)
                        }
                        ForEach(SubstrateModalSheet.flagshipStudios) { studio in
                            compactStudioButton(studio)
                        }
                    }
                }
            } else {
                HStack(spacing: 4) {
                    quietPulseToggleButton(showCollapsedLabel: true)
                    if onCycleAppearanceMode != nil {
                        appearanceModeToggleButton(compact: false)
                    }
                }
            }
        }
        .padding(.horizontal, 6)
        .padding(.vertical, 3)
        .background(SelfwarePalette.panel.opacity(0.96))
        .overlay(
            RoundedRectangle(cornerRadius: radius, style: .continuous)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1.2)
        )
        .clipShape(RoundedRectangle(cornerRadius: radius, style: .continuous))
        .shadow(color: Color.black.opacity(0.14), radius: 8, y: 2)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("substrate_thumb_studio_capsule")
        .onAppear {
            guard !calmMode else { return }
            withAnimation(.easeInOut(duration: 2.2).repeatForever(autoreverses: true)) {
                pulseExpanded = true
            }
        }
    }

    private func quietPulseToggleButton(showCollapsedLabel: Bool) -> some View {
        Button {
            withAnimation(calmMode ? nil : .spring(response: 0.24, dampingFraction: 0.84)) {
                isExpanded.toggle()
            }
        } label: {
            HStack(spacing: 6) {
                ZStack {
                    Circle()
                        .fill(pulseColor.opacity((pulseExpanded && !calmMode) ? 0.30 : 0.14))
                        .frame(width: 16, height: 16)
                    Circle()
                        .fill(pulseColor)
                        .frame(width: 8, height: 8)
                }
                .accessibilityHidden(true)

                if showCollapsedLabel {
                    Text("Studios")
                        .font(.caption.weight(.bold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .lineLimit(1)
                    Image(systemName: "chevron.right")
                        .font(.caption2.weight(.bold))
                        .foregroundStyle(SelfwarePalette.textSecondary)
                        .accessibilityHidden(true)
                } else {
                    Image(systemName: "chevron.left")
                        .font(.caption2.weight(.bold))
                        .foregroundStyle(SelfwarePalette.textSecondary)
                        .accessibilityHidden(true)
                }
            }
            .padding(.horizontal, showCollapsedLabel ? 10 : 8)
            .frame(minWidth: 44, minHeight: 44)
            .background(SelfwarePalette.panelAlt)
            .clipShape(Capsule())
        }
        .buttonStyle(.plain)
        .reportHigTouchTarget(id: "substrate_thumb_capsule_toggle")
        .accessibilityIdentifier("substrate_thumb_capsule_toggle")
        .accessibilityLabel(isExpanded ? "Collapse sovereign studios thumb capsule" : "Expand 4 sovereign studios")
    }

    private func appearanceModeToggleButton(compact: Bool) -> some View {
        let effectiveDark = appearanceMode.effectiveIsDark(systemColorScheme: colorScheme)
        let nextTarget = appearanceMode.quickToggled(systemColorScheme: colorScheme)
        let autoSuffix = appearanceMode == .system ? " (Auto)" : ""
        let effectiveName = appearanceMode.effectiveDisplayName(systemColorScheme: colorScheme)
        return Button {
            SelfwareHaptics.selection()
            onCycleAppearanceMode?()
        } label: {
            HStack(spacing: 4) {
                Image(systemName: appearanceMode.effectiveSfSymbol(systemColorScheme: colorScheme))
                    .font(.caption.weight(.bold))
                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                    .accessibilityHidden(true)
                if !compact {
                    Text(appearanceMode.effectiveShortLabel(systemColorScheme: colorScheme))
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .lineLimit(1)
                }
            }
            .padding(.horizontal, compact ? 8 : 10)
            .frame(minWidth: 44, minHeight: 44)
            .background(SelfwarePalette.panelAlt)
            .clipShape(Capsule())
        }
        .buttonStyle(.plain)
        .contextMenu {
            if let onResetAppearanceToSystem {
                Button {
                    onResetAppearanceToSystem()
                } label: {
                    Label("Follow System (Auto)", systemImage: "circle.lefthalf.filled")
                }
            }
        }
        .reportHigTouchTarget(id: "substrate_appearance_toggle_btn")
        .accessibilityIdentifier("substrate_appearance_toggle_btn")
        .accessibilityLabel("Appearance mode: \(effectiveName)\(autoSuffix). Tap to switch to \(nextTarget.displayName).")
        .accessibilityValue(effectiveDark ? "night" : "day")
    }

    private func compactStudioButton(_ studio: SubstrateModalSheet) -> some View {
        Button {
            onOpenStudio(studio)
        } label: {
            VStack(spacing: 2) {
                Image(systemName: studio.studioSfSymbol)
                    .font(.caption.weight(.bold))
                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                    .accessibilityHidden(true)
                Text(studio.studioShortLabel)
                    .font(.caption2.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .lineLimit(1)
                    .minimumScaleFactor(0.8)
            }
            .padding(.horizontal, 6)
            .padding(.vertical, 4)
            .frame(minWidth: 48, minHeight: 44)
            .background(SelfwarePalette.panelAlt.opacity(0.72))
            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        }
        .buttonStyle(.plain)
        .reportHigTouchTarget(id: "thumb_studio_\(studio.rawValue)")
        .accessibilityIdentifier("thumb_studio_\(studio.rawValue)")
        .accessibilityLabel("Open \(studio.studioTitle)")
    }
}

/// Resolved full-screen placement for `PhiCompactOrbHintPill` inside safe bounds and clear of the Radial Command Ring.
public struct CompactOrbHintPlacement: Equatable, Sendable {
    public let centerX: CGFloat
    public let centerY: CGFloat
    public let maxWidth: CGFloat

    public init(centerX: CGFloat, centerY: CGFloat, maxWidth: CGFloat) {
        self.centerX = centerX
        self.centerY = centerY
        self.maxWidth = maxWidth
    }
}

/// Pure-Swift placement solver for `PhiCompactOrbHintPill` anchored adjacent to the orb on its inward side.
public enum PhiCompactOrbHintLayout {
    public static func shouldShowCompactHint(
        activityState: OrbActivityState,
        hasActiveSheet: Bool,
        isDragging: Bool
    ) -> Bool {
        activityState == .active && !hasActiveSheet && !isDragging
    }

    public static func resolvePlacement(
        viewport: ViewportMetrics,
        orbCenter: CGPoint,
        orbDiameter: Double,
        radialTargets: [RadialRingTarget]
    ) -> CompactOrbHintPlacement {
        let sa = viewport.safeArea.sanitized()
        let safeMinX = CGFloat(sa.leading)
        let safeMaxX = CGFloat(max(viewport.width - sa.trailing, sa.leading))
        let safeW = max(safeMaxX - safeMinX, 0.0)
        let safeMidX = safeMinX + safeW * 0.5
        let maxWidth = min(192.0, max(120.0, safeW - 32.0))

        let safeMinY = CGFloat(sa.top)
        let safeMaxY = CGFloat(max(viewport.height - sa.bottom, sa.top))
        let midSafeY = (safeMinY + safeMaxY) * 0.5
        let safeTop = min(safeMinY + 28.0, midSafeY)
        let safeBottom = max(safeMaxY - 28.0, midSafeY)

        let ox = orbCenter.x.isFinite ? orbCenter.x : safeMidX
        let oy = orbCenter.y.isFinite ? orbCenter.y : midSafeY
        let orbD = orbDiameter.isFinite ? max(orbDiameter, 44.0) : OrbSnapGeometry.defaultOrbDiameter
        let orbR = CGFloat(orbD) * 0.5

        var obstacles: [(x: CGFloat, y: CGFloat, r: CGFloat)] = [
            (ox, oy, orbR)
        ]
        obstacles.reserveCapacity(1 + radialTargets.count)
        for target in radialTargets where target.x.isFinite && target.y.isFinite && target.diameter.isFinite {
            obstacles.append((CGFloat(target.x), CGFloat(target.y), CGFloat(max(target.diameter, 44.0)) * 0.5))
        }

        let estHalfW = min(255.0, maxWidth) * 0.5
        let gap: CGFloat = 10.0
        let orbOnTrailing = ox >= safeMidX
        let minCenterX = safeMinX + 16.0 + estHalfW
        let maxCenterX = safeMaxX - 16.0 - estHalfW
        let clampX: (CGFloat) -> CGFloat = { candidate in
            if minCenterX <= maxCenterX {
                return min(max(candidate, minCenterX), maxCenterX)
            }
            return safeMidX
        }
        let inwardX = clampX(orbOnTrailing ? (ox - orbR - gap - estHalfW) : (ox + orbR + gap + estHalfW))
        let farInwardX = clampX(orbOnTrailing ? minCenterX : maxCenterX)
        let candidateXs: [CGFloat] = {
            var xs = [inwardX]
            if abs(farInwardX - inwardX) > 1.0 {
                xs.append(farInwardX)
            }
            if !radialTargets.isEmpty && abs(safeMidX - inwardX) > 1.0 && abs(safeMidX - farInwardX) > 1.0 {
                xs.append(safeMidX)
            }
            return xs
        }()

        let ringMinY = obstacles.map { $0.y - $0.r }.min() ?? midSafeY
        let ringMaxY = obstacles.map { $0.y + $0.r }.max() ?? midSafeY
        let clampY: (CGFloat) -> CGFloat = { min(max($0, safeTop), safeBottom) }
        let clampedOrbY = clampY(oy)
        let belowRing = clampY(ringMaxY + 22.0)
        let aboveRing = clampY(ringMinY - 22.0)

        var candidateYs: [CGFloat]
        if radialTargets.isEmpty {
            candidateYs = [clampedOrbY]
            if oy <= CGFloat(viewport.height) * 0.55 {
                candidateYs.append(contentsOf: [belowRing, safeBottom, aboveRing, safeTop])
            } else {
                candidateYs.append(contentsOf: [aboveRing, safeTop, belowRing, safeBottom])
            }
        } else {
            candidateYs = (oy <= CGFloat(viewport.height) * 0.55)
                ? [belowRing, safeBottom, aboveRing, safeTop, clampedOrbY]
                : [aboveRing, safeTop, belowRing, safeBottom, clampedOrbY]
        }
        for frac in [0.15, 0.30, 0.50, 0.70, 0.85] as [CGFloat] {
            candidateYs.append(safeTop + (safeBottom - safeTop) * frac)
        }

        let bandHalfH: CGFloat = 18.0
        func clearance2D(x: CGFloat, y: CGFloat, halfH: CGFloat) -> CGFloat {
            var best = CGFloat.greatestFiniteMagnitude
            for obs in obstacles {
                let dx = max(abs(obs.x - x) - estHalfW, 0.0)
                let dy = max(abs(obs.y - y) - halfH, 0.0)
                let dist = hypot(dx, dy)
                if dist > 0.0 {
                    best = min(best, dist - obs.r)
                } else {
                    let pen = min(estHalfW - abs(obs.x - x), halfH - abs(obs.y - y))
                    best = min(best, -(obs.r + pen))
                }
            }
            return best
        }

        var pairs: [(x: CGFloat, y: CGFloat)] = []
        pairs.reserveCapacity(candidateXs.count * candidateYs.count)
        for x in candidateXs {
            for y in candidateYs {
                pairs.append((x, y))
            }
        }

        let chosen = pairs.first(where: { clearance2D(x: $0.x, y: $0.y, halfH: bandHalfH) >= 6.0 })
            ?? pairs.first(where: { clearance2D(x: $0.x, y: $0.y, halfH: 14.0) >= 2.0 })
            ?? pairs.max(by: { clearance2D(x: $0.x, y: $0.y, halfH: 13.0) < clearance2D(x: $1.x, y: $1.y, halfH: 13.0) })
            ?? (inwardX, clampedOrbY)

        return CompactOrbHintPlacement(centerX: chosen.x, centerY: chosen.y, maxWidth: maxWidth)
    }
}


/// Fullscreen zero-chrome substrate shell hosting the adaptive Voice Morph Canvas / active Micro-App,
/// Translucent Floating Phi Orb + 6-Action Radial Command Ring, transient sheets, and OS lifecycle hooks
/// (plus deterministic 4-tab `Canvas/Control/Privacy/Models` harness when `-SELFWARE_UI_TEST_SEED` is active).
public struct SubstrateRootView: View {
    private enum SubstrateTab: Hashable {
        case canvas
        case control
        case privacy
        case models
    }

    @ObservedObject public var coordinator: SubstrateAppCoordinator
    @ObservedObject private var voiceEngine: VoiceGuideEngine
    @StateObject private var orbController: FloatingPhiOrbController
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.self) private var environment
    @FocusState private var isCommandFieldFocused: Bool
    @FocusState private var isHeroCommandFieldFocused: Bool
    @State private var activeSheet: SubstrateModalSheet?
    @State private var selectedTab: SubstrateTab = .canvas
    @State private var isThumbCapsuleExpanded: Bool = true
    @State private var heroHasInteracted: Bool = false
    @State private var heroIdleSeconds: Double = 0.0

    public init(
        coordinator: SubstrateAppCoordinator,
        orbController: FloatingPhiOrbController? = nil,
        initialSheet: SubstrateModalSheet? = nil
    ) {
        self.coordinator = coordinator
        self._voiceEngine = ObservedObject(wrappedValue: coordinator.voiceEngine)
        self._orbController = StateObject(wrappedValue: orbController ?? FloatingPhiOrbController())
        let launchArgs = ProcessInfo.processInfo.arguments
        let resolvedInitialSheet: SubstrateModalSheet? = initialSheet ?? (
            (launchArgs.contains("-SELFWARE_OPEN_CONTROL_PLANE")
                || launchArgs.contains("--selfware-open-control-plane"))
                ? .controlPlane
                : nil
        )
        self._activeSheet = State(initialValue: resolvedInitialSheet)
    }

    private var heroStallStage: HeroStallGuideStage {
        HeroStallGuideLogic.resolveStage(
            idleSeconds: heroIdleSeconds,
            hasInteracted: heroHasInteracted,
            isListening: isListening,
            isMorphing: coordinator.isMorphing
        )
    }

    private func markHeroInteracted() {
        heroHasInteracted = true
        heroIdleSeconds = 0.0
    }

    private var calmMode: Bool {
        #if DEBUG
        if coordinator.debugForceCalmMode { return true }
        #endif
        let totalRamMb = ProcessInfo.processInfo.physicalMemory / (1024 * 1024)
        let lowPower = ProcessInfo.processInfo.isLowPowerModeEnabled
        return SubstrateMotionBudget.shouldEnableLowOverheadMotion(
            systemReduceMotion: reduceMotion,
            isLowPowerMode: lowPower,
            totalRamMb: totalRamMb
        ) || coordinator.isThermalThrottled
    }

    private var phiMood: PhiMood {
        coordinator.derivedPhiMood(
            isPrivacyTab: activeSheet == .privacyPeripherals || (isUiTestTabShellEnabled && selectedTab == .privacy)
        )
    }

    private var isSpeaking: Bool {
        if case .speaking = voiceEngine.state { return true }
        return !voiceEngine.speakingTranscript.isEmpty
    }

    private var phiSpeechBubbleText: String {
        if coordinator.isMorphing {
            if !coordinator.morphStreamPreview.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                return "Morphing \"\(coordinator.morphPrompt)\" · \(String(coordinator.morphStreamPreview.suffix(64)))"
            }
            return SubstrateAppCoordinator.localPrefillProgressCue
        }
        switch voiceEngine.state {
        case .listening(_, let partial):
            if voiceEngine.isLocalPcmOnly {
                return voiceEngine.localPcmStatusHint
                    ?? "Mic live (16 kHz PCM) · On-device OS STT unavailable — pick a voice chip or use Morph / Type"
            }
            if partial.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                return "Listening strictly on-device — tell me what private app to become."
            }
            return "\"\(partial)\""
        case .requestingPermission:
            return "Requesting on-device microphone and speech recognition permission..."
        case .routingIntent(let transcript):
            return "Routing \"\(transcript)\" locally with FunctionGemma 270M..."
        case .buildingMicroApp(let instruction, let streamed):
            if streamed.isEmpty {
                return "Synthesizing \"\(instruction)\"..."
            }
            return "Synthesizing \"\(instruction)\" · \(String(streamed.suffix(56)))"
        case .speaking(let reply):
            return reply
        case .unavailableOnDevice(let reason):
            return reason
        case .error(let message):
            return message
        case .idle:
            if let errorMsg = coordinator.lastOperationError {
                return errorMsg
            }
            if coordinator.recentSuccessActive, !voiceEngine.latestSpokenReply.isEmpty {
                return voiceEngine.latestSpokenReply
            }
            if let activePeripheral = coordinator.activePeripheralName {
                return "Zero-trust hardware link active: \(activePeripheral)."
            }
            if coordinator.recentEurekaActive {
                return "Breakthrough verified locally — 0 B cloud egress."
            }
            return "Tap Phi to speak strictly on-device, or tap the floating orb for Morph, Apps, Privacy & Models."
        }
    }

    private var isUiTestTabShellEnabled: Bool {
        ProcessInfo.processInfo.arguments.contains("-SELFWARE_UI_TEST_SEED")
    }

    public var body: some View {
        if isUiTestTabShellEnabled {
            uiTestTabShellBody
        } else {
            zeroChromeOrbBody
        }
    }

    private var zeroChromeOrbBody: some View {
        GeometryReader { safeProxy in
            let safeInsets = safeProxy.safeAreaInsets
            let viewport = ResponsiveLayoutResolver.fullScreenViewportMetrics(
                safeAreaSize: safeProxy.size,
                safeAreaInsets: safeInsets
            )
            let resolvedSafeArea = viewport.safeArea

            VStack(spacing: 0) {
                if coordinator.isMorphing {
                    streamingMorphBanner
                } else if let waitingContext = coordinator.activeWaitingContext {
                    SovereignFlowyLoadingView(
                        context: waitingContext,
                        compact: true,
                        scrollable: false,
                        onCancel: waitingContext.isCancellable ? {
                            coordinator.cancelActiveSynthesisImmediately()
                        } : nil
                    )
                    .padding(.horizontal, 12)
                    .padding(.top, 8)
                    .transition(.opacity.combined(with: .move(edge: .top)))
                } else if voiceEngine.state != .idle {
                    transientVoiceStatusRibbon
                }

                if let abstention = coordinator.lastSafetyAbstentionReason {
                    HStack(alignment: .top, spacing: 8) {
                        Image(systemName: "hand.raised.fill")
                            .font(.callout.weight(.bold))
                            .foregroundStyle(SelfwarePalette.statusBlockedInk)
                        VStack(alignment: .leading, spacing: 4) {
                            HonestStatusBadge("SAFETY ABSTAINED · 0\u{00A0}B CLOUD", level: .blocked)
                            Text(abstention)
                                .font(.caption.monospaced())
                                .foregroundStyle(SelfwarePalette.statusBlockedInk)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        Spacer(minLength: 4)
                        Button {
                            coordinator.lastSafetyAbstentionReason = nil
                            coordinator.lastOperationError = nil
                        } label: {
                            Image(systemName: "xmark")
                                .font(.caption.weight(.bold))
                                .foregroundStyle(SelfwarePalette.statusBlockedInk)
                                .frame(minWidth: 44, minHeight: 44)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("v44_safety_abstention_dismiss")
                        .accessibilityLabel("Dismiss safety refusal notice")
                    }
                    .padding(10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(SelfwarePalette.statusBlocked.opacity(0.12))
                    .overlay(
                        RoundedRectangle(cornerRadius: 12, style: .continuous)
                            .strokeBorder(SelfwarePalette.statusBlocked.opacity(0.55), lineWidth: 1.2)
                    )
                    .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    .padding(.horizontal, 12)
                    .padding(.top, 8)
                    .accessibilityIdentifier("v44_safety_abstention_banner")
                }

                if let chain = coordinator.activeChainExecution {
                    ChainExecutionTimelineCard(
                        chain: chain,
                        accentColor: coordinator.dynamicAccentColor,
                        onAtomicRollback: { _ in
                            coordinator.rollbackActiveChain()
                        },
                        onDismiss: {
                            coordinator.activeChainExecution = nil
                        }
                    )
                    .padding(.horizontal, 12)
                    .padding(.top, 8)
                    .transition(.opacity.combined(with: .move(edge: .top)))
                }

                if let active = coordinator.activeApp {
                    forgivingStatusReceiptSection()
                        .padding(.horizontal, 16)
                        .padding(.top, 8)
                    SubstrateRendererView(
                        bundle: active,
                        renderedState: coordinator.activeRenderedState,
                        inferenceMode: coordinator.isNeuralLiveActive ? .neuralLive : .offlineDeterministic,
                        computeBackend: coordinator.modelsReport?.backend,
                        thermalThrottled: coordinator.isThermalThrottled,
                        viewportOverride: viewport,
                        appState: $coordinator.activeAppState,
                        onDispatchAction: { actionId, inputs, searchQuery, activeTab in
                            coordinator.handleWidgetAction(
                                actionId: actionId,
                                inputs: inputs,
                                searchQuery: searchQuery,
                                activeTab: activeTab
                            )
                        },
                        onVoicePrompt: { prompt in
                            coordinator.voiceEngine.startListening(seedPrompt: prompt)
                        },
                        onRollback: { appId in
                            coordinator.rollbackApp(appId: appId)
                        },
                        onCustomize: {
                            coordinator.showCustomizeAppSheet = true
                        },
                        optimisticRollbackToken: coordinator.widgetRollbackToken
                    )
                    .transition(.opacity.combined(with: .scale(scale: 0.98)))
                } else {
                    heroVoiceMorphCanvas(viewport: viewport)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .opacity(orbController.activityState == .ringOpen ? 0.35 : 1.0)
            .background {
                ZStack {
                    SelfwarePalette.canvas
                    AmbientCurveBackdropView(
                        curve: coordinator.activeApp?.ambientCurve ?? HeroStallGuideLogic.defaultHeroCurve
                    )
                }
                .ignoresSafeArea(.container, edges: .all)
            }
            .overlay(alignment: .bottomLeading) {
                if let active = coordinator.activeApp,
                   let prompt = coordinator.activeClarification,
                   prompt.appId == active.appId
                {
                    SmartClarificationOrbPillView(
                        prompt: prompt,
                        accentColor: coordinator.dynamicAccentColor,
                        onSelectOption: { coordinator.applyClarificationOption($0) },
                        onDismiss: { coordinator.activeClarification = nil }
                    )
                    .frame(maxWidth: 520)
                    .padding(.leading, 14)
                    .padding(.trailing, 78)
                    .padding(.bottom, 16)
                    .transition(.opacity.combined(with: .move(edge: .bottom)))
                } else if orbController.activityState != .ringOpen {
                    SubstrateThumbStudioCapsule(
                        isExpanded: $isThumbCapsuleExpanded,
                        airGapLocked: coordinator.airGapHardLock,
                        calmMode: calmMode,
                        appearanceMode: coordinator.appearanceMode,
                        onCycleAppearanceMode: {
                            markHeroInteracted()
                            coordinator.toggleDayNight(systemColorScheme: colorScheme)
                        },
                        onResetAppearanceToSystem: {
                            markHeroInteracted()
                            coordinator.setAppearanceMode(.system)
                        },
                        onOpenStudio: { studio in
                            markHeroInteracted()
                            activeSheet = studio
                        }
                    )
                    .padding(.leading, 14)
                    .padding(.trailing, 82)
                    .padding(.bottom, 14)
                    .transition(.opacity.combined(with: .move(edge: .bottom)))
                }
            }
            .overlay(alignment: .topLeading) {
                ZStack(alignment: .topLeading) {
                    FloatingPhiOrbView(
                        controller: orbController,
                        phiMood: phiMood,
                        viseme: voiceEngine.currentViseme,
                        isListening: isListening,
                        isSpeaking: isSpeaking,
                        audioLevel: voiceEngine.audioLevel,
                        audioBands: voiceEngine.audioBands,
                        streamingTokenCount: coordinator.isMorphing ? coordinator.streamedTokenCount : 0,
                        thermalThrottled: coordinator.isThermalThrottled,
                        canUndo: coordinator.activeApp?.canRollback ?? false,
                        reduceMotion: calmMode ? true : nil,
                        viewportOverride: viewport,
                        onSelectAction: { action in
                            markHeroInteracted()
                            handleRadialCommand(action)
                        }
                    )

                    if PhiCompactOrbHintLayout.shouldShowCompactHint(
                        activityState: orbController.activityState,
                        hasActiveSheet: activeSheet != nil,
                        isDragging: orbController.isDragging
                    ) {
                        let orbCopy = coordinator.currentPersonaCopy(screen: .orbCompact)
                        let placement = PhiCompactOrbHintLayout.resolvePlacement(
                            viewport: viewport,
                            orbCenter: orbController.displayedCenter(in: viewport),
                            orbDiameter: orbController.orbDiameter,
                            radialTargets: []
                        )
                        PhiCompactOrbHintPill(output: orbCopy)
                            .dynamicTypeSize(...DynamicTypeSize.xxxLarge)
                            .minimumScaleFactor(0.8)
                            .frame(maxWidth: placement.maxWidth)
                            .position(x: placement.centerX, y: placement.centerY)
                            .allowsHitTesting(false)
                            .transition(.opacity)
                    }
                }
                .frame(
                    width: max(1, CGFloat(viewport.width)),
                    height: max(1, CGFloat(viewport.height)),
                    alignment: .topLeading
                )
                .offset(x: -CGFloat(resolvedSafeArea.leading), y: -CGFloat(resolvedSafeArea.top))
            }
            .environment(\.substrateViewportMetrics, viewport)
            .onAppear {
                orbController.updateViewport(viewport)
            }
            .onChangeCompat(of: viewport) { updated in
                orbController.updateViewport(updated)
            }
            .task(id: "\(coordinator.activeAppId ?? "")|\(heroHasInteracted)|\(isListening)|\(coordinator.isMorphing)") {
                if coordinator.activeApp != nil || heroHasInteracted || isListening || coordinator.isMorphing {
                    heroIdleSeconds = 0.0
                    return
                }
                heroIdleSeconds = 0.0
                try? await Task.sleep(for: .milliseconds(4_500))
                guard !Task.isCancelled else { return }
                withAnimation(.easeInOut(duration: 0.35)) {
                    heroIdleSeconds = HeroStallGuideLogic.primaryCtaStallSeconds
                }
                try? await Task.sleep(for: .milliseconds(4_500))
                guard !Task.isCancelled else { return }
                withAnimation(.easeInOut(duration: 0.35)) {
                    heroIdleSeconds = HeroStallGuideLogic.floatingOrbStallSeconds
                }
            }
        }
        .tint(coordinator.dynamicAccentColor)
        .preferredColorScheme(coordinator.appearanceMode.preferredColorScheme)
        .environment(\.openURL, OpenURLAction { _ in .discarded })
        .onChangeCompat(of: coordinator.lastOperationError) { newError in
            if newError != nil {
                SelfwareHaptics.milestoneGuardrail()
            }
        }
        .sheet(item: $activeSheet) { sheet in
            if sheet == .controlPlane {
                modalSheetContent(sheet)
                    .tint(coordinator.dynamicAccentColor)
                    .preferredColorScheme(coordinator.appearanceMode.preferredColorScheme)
                    .selfwareResponsiveSheetPresentation(horizontalSizeClass: horizontalSizeClass)
            } else if sheet.usesAdaptivePageSheetSizing {
                modalSheetContent(sheet)
                    .tint(coordinator.dynamicAccentColor)
                    .preferredColorScheme(coordinator.appearanceMode.preferredColorScheme)
                    .selfwareAdaptivePageSheetSizing()
            } else {
                modalSheetContent(sheet)
                    .tint(coordinator.dynamicAccentColor)
                    .preferredColorScheme(coordinator.appearanceMode.preferredColorScheme)
            }
        }
        .sheet(isPresented: $coordinator.showHealthDiagnosticsSheet) {
            HealthDiagnosticsView(
                client: coordinator.healthCoreClient,
                airGapHardLock: coordinator.airGapHardLock,
                isNativeLedgerBacked: coordinator.isNativeLedgerBacked,
                onTimelineMutated: { coordinator.refreshFromCore() },
                onClose: { coordinator.showHealthDiagnosticsSheet = false }
            )
            .tint(coordinator.dynamicAccentColor)
        }
        .sheet(isPresented: $coordinator.showCustomizeAppSheet) {
            if let active = coordinator.activeApp {
                CustomizeAppSheet(
                    bundle: active,
                    onApplyPatchJson: { appId, patchJson in
                        coordinator.applyDirectCustomization(appId: appId, patchJson: patchJson)
                    },
                    onRollback: { appId in
                        coordinator.rollbackApp(appId: appId)
                    },
                    onClose: { coordinator.showCustomizeAppSheet = false }
                )
                .tint(coordinator.dynamicAccentColor)
            }
        }
        .sheet(item: $coordinator.activeVoiceClarification) { clarification in
            Group {
                #if os(iOS)
                ClarificationSheetView(
                    payload: clarification,
                    accentColor: coordinator.dynamicAccentColor,
                    onSelectOption: { option, proof in
                        coordinator.resolveVoiceClarification(
                            clarification,
                            selectedOption: option,
                            biometricProof: proof
                        )
                    },
                    onCancel: {
                        coordinator.activeVoiceClarification = nil
                    }
                )
                .presentationDetents(clarification.isBiometricGated ? [.medium, .large] : [.height(300), .medium])
                #else
                ClarificationSheetView(
                    payload: clarification,
                    accentColor: coordinator.dynamicAccentColor,
                    onSelectOption: { option, proof in
                        coordinator.resolveVoiceClarification(
                            clarification,
                            selectedOption: option,
                            biometricProof: proof
                        )
                    },
                    onCancel: {
                        coordinator.activeVoiceClarification = nil
                    }
                )
                #endif
            }
            .tint(coordinator.dynamicAccentColor)
        }
        .sheet(item: $coordinator.pendingBoundedApproval) { approvalPrompt in
            ForgivingBoundedApprovalSheet(
                prompt: approvalPrompt,
                onApprove: {
                    coordinator.approvePendingBoundedToolCall()
                },
                onCancel: {
                    coordinator.cancelPendingBoundedToolCall()
                }
            )
            .tint(coordinator.dynamicAccentColor)
        }
        .onChangeCompat(of: coordinator.requestedModalSheet) { requested in
            if let requested {
                activeSheet = requested
                coordinator.requestedModalSheet = nil
            }
        }
        .onChangeCompat(of: scenePhase) { newPhase in
            coordinator.handleScenePhase(newPhase)
        }
        .onChangeCompat(of: voiceEngine.shouldFocusComposer) { shouldFocus in
            if shouldFocus {
                activeSheet = .morphType
                isCommandFieldFocused = true
                voiceEngine.shouldFocusComposer = false
            }
        }
        .onReceive(NotificationCenter.default.publisher(for: ProcessInfo.thermalStateDidChangeNotification)) { _ in
            coordinator.handleThermalStateChange()
        }
        #if canImport(UIKit)
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.didEnterBackgroundNotification)) { _ in
            coordinator.handleScenePhase(.background)
        }
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.didReceiveMemoryWarningNotification)) { _ in
            coordinator.handleMemoryWarning()
        }
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.willTerminateNotification)) { _ in
            _ = coordinator.notifyLifecycleUrgent(.terminating)
        }
        #endif
    }

    // MARK: - Radial Command Ring Routing & Transient Modal Sheets

    private func handleRadialCommand(_ action: RadialCommandAction) {
        switch action {
        case .voice:
            toggleVoiceCapture()
        case .morphType:
            coordinator.refreshMedicalTemplates()
            activeSheet = .morphType
            isCommandFieldFocused = true
        case .undo:
            if let active = coordinator.activeApp, active.canRollback {
                coordinator.rollbackApp(appId: active.appId)
            }
        case .switchApp:
            coordinator.refreshMedicalTemplates()
            activeSheet = .switchApp
        case .privacyPeripherals:
            coordinator.refreshPeripheralAudit()
            activeSheet = .privacyPeripherals
        case .models:
            coordinator.evaluateModelCompatibility(verifySha256: true)
            activeSheet = .models
        }
    }

    /// Public sheet view builder enabling direct rendering tests of Morph and App Switcher sheets.
    @ViewBuilder
    public func modalSheetView(for sheet: SubstrateModalSheet) -> some View {
        modalSheetContent(sheet)
    }

    @ViewBuilder
    private func modalSheetContent(_ sheet: SubstrateModalSheet) -> some View {
        switch sheet {
        case .morphType:
            morphComposerSheet
        case .switchApp:
            appSwitcherSheet
        case .privacyPeripherals:
            VStack(spacing: 0) {
                PrivacyLedgerView(
                    ledger: coordinator.ledger,
                    airGapHardLock: $coordinator.airGapHardLock,
                    sovereignLanPairingEnabled: $coordinator.sovereignLanPairingEnabled,
                    peripheralInterfacesCount: coordinator.peripheralInterfacesCount,
                    peripheralAuditSummary: coordinator.peripheralAuditSummary,
                    personaCopy: coordinator.currentPersonaCopy(
                        screen: .privacy,
                        state: coordinator.derivedMascotExpressionState(isPrivacyTab: true)
                    ),
                    calmMode: calmMode,
                    selectedScopeAppId: coordinator.selectedPeripheralScopeAppId,
                    availableScopeAppIds: coordinator.apps.map(\.appId),
                    interfaceToggles: coordinator.interfaceToggles,
                    devicePromptResult: coordinator.devicePromptResult,
                    lastKillSwitchReceipt: coordinator.lastKillSwitchReceipt,
                    networkController: coordinator.airGapController,
                    deviceConditions: coordinator.deviceConditions,
                    isNativeLedgerBacked: coordinator.isNativeLedgerBacked,
                    vaultKeyBackedByKeychain: coordinator.vaultKeyBackedByKeychain,
                    measuredKeychainAccessibleClass: coordinator.measuredKeychainAccessibleClass,
                    measuredBackupExcluded: coordinator.measuredBackupExcluded,
                    measuredFallbackFileModeOctal: coordinator.measuredFallbackFileModeOctal,
                    socketTelemetry: coordinator.socketTelemetry,
                    onRefresh: {
                        coordinator.runPrivacyAirlockVerification()
                    },
                    onPrivacyModeChanged: { nextMode in
                        _ = coordinator.reinitializePrivacyMode(
                            nextMode,
                            preserveUnlockedAirGap: !coordinator.airGapHardLock
                        )
                    },
                    onPrivacyModeTransition: { nextMode in
                        coordinator.reinitializePrivacyMode(
                            nextMode,
                            preserveUnlockedAirGap: !coordinator.airGapHardLock
                        )
                    },
                    onSelectScopeApp: { coordinator.selectPeripheralScope(appId: $0) },
                    onToggleInterface: { appId, ifaceId, enabled in
                        coordinator.setInterfaceEnabled(appId: appId, interfaceId: ifaceId, enabled: enabled)
                    },
                    onGrantInterface: { appId, ifaceId in
                        coordinator.grantPeripheralInterface(appId: appId, interfaceId: ifaceId)
                    },
                    onRevokeInterface: { appId, ifaceId in
                        coordinator.revokePeripheralInterface(appId: appId, interfaceId: ifaceId)
                    },
                    onRevokeAllKillSwitch: {
                        coordinator.triggerGlobalRevokeAllKillSwitch()
                    },
                    onOpenPqWallet: {
                        activeSheet = .pqWallet
                    },
                    onClose: { activeSheet = nil }
                )

                Divider().background(SelfwarePalette.hairline)

                let footerTelemetry = SubstrateAppCoordinator.resolvePrivacyFooterTelemetry(
                    airGapHardLock: coordinator.airGapHardLock,
                    isNativeLedgerBacked: coordinator.isNativeLedgerBacked,
                    ledger: coordinator.ledger,
                    activeTransferCount: AirGapTransferPolicyController.shared.activeTransferCount
                )
                HStack(spacing: 8) {
                    HonestStatusBadge(
                        footerTelemetry.badgeLabel,
                        level: footerTelemetry.badgeLevel
                    )
                    Text(footerTelemetry.detailText)
                    .font(.caption2.monospaced())
                    .foregroundStyle(SelfwarePalette.textSecondary)
                    .lineLimit(2)
                    .minimumScaleFactor(0.8)
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 8)
                .background(SelfwarePalette.panel)
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier("sw.privacy.honestUidNotice")
            }
        case .models:
            ModelManagerView(
                installer: coordinator.modelInstaller,
                airGapHardLock: coordinator.airGapHardLock,
                activeBackendLabel: coordinator.activeComputeBackendLabel,
                pairedEndpoint: coordinator.controlPlane.pairedEndpoint,
                allowTailnet: coordinator.controlPlane.sovereignTailnetOptIn,
                compatibilityReport: coordinator.modelCompatibilityReport,
                onEvaluateCompatibility: { coordinator.evaluateModelCompatibility(verifySha256: true) },
                onReloadModels: { coordinator.loadLocalModels(explicitReload: true) },
                onPairDesktopUri: { uri in coordinator.pairDesktopLanNode(uri: uri) },
                onPairDesktopUriAsync: { uri in await coordinator.pairDesktopLanNodeAsync(uri: uri) },
                onUnpairDesktopMesh: { coordinator.unpairDesktopLanNode() },
                onClose: { activeSheet = nil }
            )
        case .workspaceScm:
            WorkspaceScmView(
                client: coordinator.healthCoreClient,
                onMicroAppsRefreshed: { _ in
                    coordinator.refreshMicroAppCachesAfterWorkspaceRollback()
                },
                onClose: {
                    coordinator.refreshMicroAppCachesAfterWorkspaceRollback()
                    activeSheet = nil
                }
            )
        case .pqWallet:
            PqSovereignWalletView(
                actions: coordinator.makePqWalletActions(),
                pendingWalletIntent: coordinator.pendingPqWalletIntent,
                initialVaultSecurity: coordinator.activeVaultSecurityPayload,
                ledger: coordinator.ledger,
                isNativeLedgerBacked: coordinator.isNativeLedgerBacked,
                airGapHardLock: coordinator.airGapHardLock,
                onClose: {
                    coordinator.pendingPqWalletIntent = nil
                    activeSheet = nil
                }
            )
        case .liveSculptor:
            LiveUiSculptorCanvasView(
                initialState: LiveUiSculptorState(hardwareIdentity: DeviceHardwareIdentity.current),
                scrollable: true,
                ledger: coordinator.ledger,
                isNativeLedgerBacked: coordinator.isNativeLedgerBacked,
                airGapHardLock: coordinator.airGapHardLock,
                onClose: { activeSheet = nil }
            )
        case .pqPercolatorPublish:
            PqWalletPercolatorAndPublishView(
                scrollable: true,
                ledger: coordinator.ledger,
                isNativeLedgerBacked: coordinator.isNativeLedgerBacked,
                airGapHardLock: coordinator.airGapHardLock,
                onClose: { activeSheet = nil }
            )
        case .hardwareSetupPoh:
            HardwareSetupAndHumanPqView(
                scrollable: true,
                ledger: coordinator.ledger,
                isNativeLedgerBacked: coordinator.isNativeLedgerBacked,
                airGapHardLock: coordinator.airGapHardLock,
                onClose: { activeSheet = nil },
                onNextStepAction: { action in
                    switch action {
                    case .buildFirstAppByVoice:
                        activeSheet = .liveSculptor
                    case .openPqWallet:
                        activeSheet = .pqPercolatorPublish
                    case .exportOfflineProofQr:
                        break
                    }
                }
            )
        case .markdownContext:
            MarkdownContextWorkspaceView(
                scrollable: true,
                hardwareIdentity: DeviceHardwareIdentity.current,
                onClose: { activeSheet = nil }
            )
        case .heartbeatPipelineSynergy:
            HeartbeatPipelineAndSynergyView(
                scrollable: true,
                onClose: { activeSheet = nil }
            )
        case .deepAssistantAndMigrations:
            DeepAssistantAndMigrationsView(
                client: coordinator.healthCoreClient,
                scrollable: true,
                hardwareIdentity: DeviceHardwareIdentity.current,
                onClose: { activeSheet = nil }
            )
        case .automationDataflow:
            AutomationDataflowStudioView(
                scrollable: true,
                onClose: { activeSheet = nil }
            )
        case .visionSelfMaintenance:
            VisionSelfMaintenanceStudioView(
                scrollable: true,
                onClose: { activeSheet = nil }
            )
        case .hardwareExperimentLab:
            HardwareExperimentLabStudioView(
                scrollable: true,
                onClose: { activeSheet = nil }
            )
        case .sovereignSaasCowork:
            SovereignSaasCoworkStudioView(
                scrollable: true,
                onClose: { activeSheet = nil }
            )
        case .loadingGallery:
            SovereignFlowyLoadingGalleryView(
                initialSelectedStyle: coordinator.previewLoadingCanvasStyle,
                zeroEgressVerified: coordinator.isMeasuredZeroEgressActive,
                osSocketPosture: coordinator.ledger.osSocketPosture,
                txAccountingBasis: coordinator.ledger.txAccountingBasis,
                ledgerDegraded: coordinator.ledger.ledgerDegraded,
                isNativeLedgerBacked: coordinator.isNativeLedgerBacked,
                measuredLoadedMiB: coordinator.modelHydrationLoadedMiB,
                measuredTotalMiB: coordinator.modelHydrationTotalMiB,
                onClose: {
                    coordinator.previewLoadingCanvasStyle = nil
                    activeSheet = nil
                }
            )
        case .invisibleForcesCoach:
            InvisibleForcesAndCoachView(
                client: coordinator.healthCoreClient,
                airGapHardLock: coordinator.airGapHardLock,
                onClose: { activeSheet = nil }
            )
        case .singularityJourney:
            let liveClient = coordinator.healthCoreClient
            let liveHardLock = coordinator.airGapHardLock
            let liveNativeBacked = coordinator.isNativeLedgerBacked
            let liveDoctorReport = coordinator.latestModelDoctorReport
            SovereignSingularityJourneySheet(
                initialPreset: .freshAwakenedGuest,
                availablePresets: [.freshAwakenedGuest],
                client: liveClient,
                airGapHardLock: liveHardLock,
                isNativeLedgerBacked: liveNativeBacked,
                latestModelDoctorReport: liveDoctorReport,
                questReceiptVerifier: { kind in
                    FirstBreathEvidenceEvaluator.evaluateLiveQuestEvidence(
                        for: kind,
                        client: liveClient,
                        airGapHardLock: liveHardLock,
                        isNativeLedgerBacked: liveNativeBacked,
                        latestModelDoctorReport: liveDoctorReport
                    )
                },
                onClose: { activeSheet = nil }
            )
        case .modelHealth:
            let liveReport = coordinator.latestModelDoctorReport ?? .unmeasuredLiveDefault()
            SovereignModelHealthSheet(
                initialReport: liveReport,
                availableProfiles: [liveReport],
                liveActionExecutor: { action, current in
                    await coordinator.executeModelDoctorAction(action, current: current)
                },
                onClose: { activeSheet = nil }
            )
        case .endpointEnablement:
            EndpointEnablementStudioSheet(
                client: coordinator.healthCoreClient,
                airGapHardLock: coordinator.airGapHardLock,
                onClose: { activeSheet = nil }
            )
        case .kaleidoDayNight:
            KaleidoArchivalDayNightStudioSheet(
                initialMode: coordinator.appearanceMode.defaultKaleidoMode(systemColorScheme: colorScheme),
                onClose: { activeSheet = nil }
            )
        case .nocturneNight:
            KaleidoArchivalDayNightStudioSheet(
                initialMode: .nocturneNight,
                onClose: { activeSheet = nil }
            )
        case .nanoBananaWait:
            NanoBananaWaitScreenStudioView(
                initialScene: coordinator.previewNanoBananaScene
                    ?? coordinator.appearanceMode.defaultNanoBananaScene(systemColorScheme: colorScheme),
                reduceMotionOverride: calmMode ? true : nil,
                thermalCritical: coordinator.thermalLevel == .critical,
                onClose: {
                    coordinator.previewNanoBananaScene = nil
                    activeSheet = nil
                }
            )
        case .swipeArcade:
            SwipeArcadeProductivityStudioSheet(
                initialMode: coordinator.appearanceMode.defaultKaleidoMode(systemColorScheme: colorScheme),
                onClose: { activeSheet = nil }
            )
        case .swipeArcadeNight:
            SwipeArcadeProductivityStudioSheet(
                initialMode: .nocturneNight,
                onClose: { activeSheet = nil }
            )
        case .topChartsWidgets:
            TopChartsProductivityStudioSheet(
                initialMode: coordinator.appearanceMode.defaultKaleidoMode(systemColorScheme: colorScheme),
                onClose: { activeSheet = nil }
            )
        case .topChartsNight:
            TopChartsProductivityStudioSheet(
                initialMode: .nocturneNight,
                onClose: { activeSheet = nil }
            )
        case .phiMetaAgent:
            PhiPolicyMetaAgentStudioSheet(
                initialMode: coordinator.appearanceMode.defaultKaleidoMode(systemColorScheme: colorScheme),
                onClose: { activeSheet = nil }
            )
        case .phiMetaAgentNight:
            PhiPolicyMetaAgentStudioSheet(
                initialMode: .nocturneNight,
                onClose: { activeSheet = nil }
            )
        case .sovereignLanMesh:
            SovereignLanMeshStudioSheet(
                initialMode: coordinator.appearanceMode.defaultKaleidoMode(systemColorScheme: colorScheme),
                onClose: { activeSheet = nil }
            )
        case .sovereignLanMeshNight:
            SovereignLanMeshStudioSheet(
                initialMode: .nocturneNight,
                onClose: { activeSheet = nil }
            )
        case .composableStudio:
            ComposableComponentStudioSheet(
                initialMode: coordinator.appearanceMode.defaultKaleidoMode(systemColorScheme: colorScheme),
                onClose: { activeSheet = nil }
            )
        case .composableStudioNight:
            ComposableComponentStudioSheet(
                initialMode: .nocturneNight,
                onClose: { activeSheet = nil }
            )
        case .controlPlane:
            ControlPlaneModalSheetView(
                store: coordinator.controlPlaneStore,
                airGapHardLock: coordinator.airGapHardLock,
                onSyncEncryptedVaultDelta: {
                    await coordinator.syncActiveEncryptedVaultDeltaToDesktop()
                },
                onUnpairDesktopMesh: {
                    coordinator.unpairDesktopLanNode()
                },
                onClose: { activeSheet = nil }
            )
            .accessibilityIdentifier("sheet_control_plane")
        }
    }

    private var morphComposerSheet: some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Morph / Type")
                        .font(.headline.weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                    Text("100% On-Device App Synthesis")
                        .font(.caption.monospaced())
                        .foregroundStyle(SelfwarePalette.textMuted)
                }
                Spacer()
                Button("Done") {
                    activeSheet = nil
                }
                .font(.callout.weight(.semibold))
                .foregroundStyle(SelfwarePalette.chromeAccentInk)
            }

            Divider().background(SelfwarePalette.hairline)

            voiceStateBanner

            HStack(spacing: 10) {
                TextField("Describe an app or edit to morph...", text: $coordinator.typedInstruction)
                    .textFieldStyle(.roundedBorder)
                    .focused($isCommandFieldFocused)
                    .submitLabel(.send)
                    .onSubmit {
                        submitTypedInstructionAndDismiss()
                    }
                    .accessibilityLabel("Morph instruction")
                    .accessibilityIdentifier("sw.commandField")

                Button {
                    submitTypedInstructionAndDismiss()
                } label: {
                    Label("Morph", systemImage: "arrow.up.circle.fill")
                        .font(.callout.weight(.semibold))
                        .foregroundStyle(
                            SubstrateAppCoordinator.accessibleProminentForeground(
                                forAccentHex: coordinator.dynamicAccentHex,
                                colorScheme: colorScheme
                            )
                        )
                }
                .selfwareProminentButton(
                    tint: SubstrateAppCoordinator.prominentFillColor(forAccentHex: coordinator.dynamicAccentHex)
                )
                .disabled(
                    coordinator.isMorphing
                        || coordinator.typedInstruction.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                )
                .accessibilityLabel("Run Local Voice Morph Command")
                .accessibilityIdentifier("sw.morphSubmitButton")
            }

            VStack(alignment: .leading, spacing: 8) {
                Text("QUICK MORPH PROMPTS")
                    .font(.caption2.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textMuted)

                ForEach(SubstrateAppCoordinator.voiceExampleChips, id: \.self) { example in
                    Button {
                        activeSheet = nil
                        coordinator.handleUserInstruction(example)
                    } label: {
                        HStack(spacing: 8) {
                            Image(systemName: "wand.and.stars")
                                .font(.caption)
                                .foregroundStyle(SelfwarePalette.chromeAccentInk)
                            Text(example)
                                .font(.callout)
                                .foregroundStyle(SelfwarePalette.textPrimary)
                            Spacer()
                            Image(systemName: "arrow.up.right")
                                .font(.caption2)
                                .foregroundStyle(SelfwarePalette.textMuted)
                        }
                        .padding(.horizontal, 12)
                        .padding(.vertical, 10)
                        .background(SelfwarePalette.panelAlt)
                        .overlay(
                            RoundedRectangle(cornerRadius: 10)
                                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 10))
                    }
                    .buttonStyle(.plain)
                }
            }

            if !coordinator.medicalTemplates.isEmpty {
                VStack(alignment: .leading, spacing: 6) {
                    HStack {
                        Text("MEDICAL TEMPLATES (HAI-DEF · 0 B CLOUD)")
                            .font(.caption2.monospaced().weight(.semibold))
                            .foregroundStyle(SelfwarePalette.textMuted)
                        Spacer()
                        if let tier = coordinator.clinicalModelTierDecision {
                            HonestStatusBadge(
                                tier.selectedTier,
                                level: tier.fallbackTo4gbTier ? .partial : .verified
                            )
                        }
                    }
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: 8) {
                            ForEach(coordinator.medicalTemplates) { tpl in
                                Button {
                                    activeSheet = nil
                                    coordinator.launchMedicalTemplate(tpl)
                                } label: {
                                    Text(tpl.title)
                                        .font(.caption.weight(.semibold))
                                        .foregroundStyle(SelfwarePalette.chromeAccentInk)
                                        .padding(.horizontal, 10)
                                        .padding(.vertical, 6)
                                        .background(SelfwarePalette.panelAlt)
                                        .overlay(
                                            RoundedRectangle(cornerRadius: 8)
                                                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
                                        )
                                        .clipShape(RoundedRectangle(cornerRadius: 8))
                                }
                                .buttonStyle(.plain)
                            }
                        }
                    }
                }
            }

            Spacer(minLength: 0)
        }
        .padding(18)
        .background(SelfwarePalette.canvas.ignoresSafeArea())
        .presentationDetents([.medium, .large])
        .onAppear {
            isCommandFieldFocused = true
        }
    }

    private var appSwitcherSheet: some View {
        VStack(spacing: 0) {
            HStack {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Switch App")
                        .font(.headline.weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                    Text("Encrypted On-Device Vault (\(coordinator.apps.count) apps)")
                        .font(.caption.monospaced())
                        .foregroundStyle(SelfwarePalette.textMuted)
                }
                Spacer()
                Button("Done") {
                    activeSheet = nil
                }
                .font(.callout.weight(.semibold))
                .foregroundStyle(SelfwarePalette.chromeAccentInk)
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 12)
            .background(SelfwarePalette.panel)

            Divider().background(SelfwarePalette.hairline)

            ScrollView {
                appSwitcherListContent
            }
            .accessibilityIdentifier("app_switcher_scroll_view")
        }
        .background(SelfwarePalette.canvas.ignoresSafeArea())
        .presentationDetents([.large])
        .presentationDragIndicator(.visible)
    }

    /// Public non-scrolled App Switcher row list enabling direct `ImageRenderer` pixel contrast tests across platforms.
    public var appSwitcherListContentView: some View {
        appSwitcherListContent
            .background(SelfwarePalette.canvas)
    }

    private var appSwitcherListContent: some View {
        VStack(alignment: .leading, spacing: 10) {
            VStack(alignment: .leading, spacing: 8) {
                Text("SOVEREIGN RANK & MODEL TRUST")
                    .font(.caption2.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)

                ForEach([
                    SubstrateModalSheet.singularityJourney,
                    SubstrateModalSheet.modelHealth,
                    SubstrateModalSheet.endpointEnablement,
                    SubstrateModalSheet.kaleidoDayNight,
                    SubstrateModalSheet.nanoBananaWait,
                    SubstrateModalSheet.swipeArcade,
                    SubstrateModalSheet.topChartsWidgets,
                    SubstrateModalSheet.phiMetaAgent,
                    SubstrateModalSheet.controlPlane,
                ]) { extraSheet in
                    Button {
                        activeSheet = extraSheet
                    } label: {
                        HStack(spacing: 10) {
                            Image(systemName: extraSheet.studioSfSymbol)
                                .font(.callout.weight(.semibold))
                                .foregroundStyle(SelfwarePalette.chromeAccentInk)
                                .frame(width: 24)
                                .accessibilityHidden(true)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(extraSheet.studioTitle)
                                    .font(.callout.weight(.semibold))
                                    .foregroundStyle(SelfwarePalette.textPrimary)
                                Text(extraSheet.studioSubtitle)
                                    .font(.caption)
                                    .foregroundStyle(SelfwarePalette.textSecondary)
                            }
                            Spacer(minLength: 4)
                            if extraSheet == .modelHealth {
                                let hasVerifiedReceipt = coordinator.latestModelDoctorReport?.hasLiveProbeReceipt == true
                                    && coordinator.latestModelDoctorReport?.derivedBadge == .verifiedFullAuto
                                HonestStatusBadge(
                                    hasVerifiedReceipt ? extraSheet.studioBadgeLabel : "NOT RUN",
                                    level: hasVerifiedReceipt ? .verified : .info
                                )
                            } else {
                                let studioEgress = SovereignOsSocketEgressEvaluator.resolveHonestEgressBadge(
                                    ledger: coordinator.ledger,
                                    isNativeLedgerBacked: coordinator.isNativeLedgerBacked,
                                    airGapHardLock: coordinator.airGapHardLock,
                                    measuredZeroLabel: extraSheet.studioBadgeLabel,
                                    coreGateUnmeasuredShortLabel: "CORE 0 B · UNMEASURED",
                                    unmeasuredFallbackLabel: "UNMEASURED"
                                )
                                HonestStatusBadge(
                                    extraSheet.studioBadgeLabel.contains("0\u{00A0}B") ? studioEgress.label : extraSheet.studioBadgeLabel,
                                    level: extraSheet.studioBadgeLabel.contains("0\u{00A0}B")
                                        ? studioEgress.level
                                        : (studioEgress.level == .blocked ? .blocked : .info)
                                )
                            }
                        }
                        .padding(12)
                        .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                        .background(SelfwarePalette.panel)
                        .overlay(
                            RoundedRectangle(cornerRadius: 12, style: .continuous)
                                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "switcher_\(extraSheet.rawValue)")
                    .accessibilityIdentifier("switcher_\(extraSheet.rawValue)")
                    .accessibilityLabel("Launch \(extraSheet.studioTitle)")
                }

                SovereignLanMeshLauncherCard(
                    identifier: SovereignLanMeshConstants.openSovereignLanMeshStudio
                ) {
                    activeSheet = .sovereignLanMesh
                }
            }

            VStack(alignment: .leading, spacing: 8) {
                Text("SOVEREIGN STUDIOS (1-TAP)")
                    .font(.caption2.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)

                ForEach(SubstrateModalSheet.allSovereignStudios) { studio in
                    Button {
                        activeSheet = studio
                    } label: {
                        ViewThatFits(in: .horizontal) {
                            HStack(spacing: 10) {
                                Image(systemName: studio.studioSfSymbol)
                                    .font(.callout.weight(.semibold))
                                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                                    .frame(width: 24)
                                    .accessibilityHidden(true)
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(studio.studioTitle)
                                        .font(.callout.weight(.semibold))
                                        .foregroundStyle(SelfwarePalette.textPrimary)
                                        .fixedSize(horizontal: false, vertical: true)
                                    Text(studio.studioSubtitle)
                                        .font(.caption)
                                        .foregroundStyle(SelfwarePalette.textSecondary)
                                        .fixedSize(horizontal: false, vertical: true)
                                }
                                Spacer(minLength: 4)
                                HonestStatusBadge(studio.studioBadgeLabel, level: .info)
                            }
                            VStack(alignment: .leading, spacing: 6) {
                                HStack(spacing: 8) {
                                    Image(systemName: studio.studioSfSymbol)
                                        .font(.callout.weight(.semibold))
                                        .foregroundStyle(SelfwarePalette.chromeAccentInk)
                                        .accessibilityHidden(true)
                                    Text(studio.studioTitle)
                                        .font(.callout.weight(.semibold))
                                        .foregroundStyle(SelfwarePalette.textPrimary)
                                        .fixedSize(horizontal: false, vertical: true)
                                }
                                Text(studio.studioSubtitle)
                                    .font(.caption)
                                    .foregroundStyle(SelfwarePalette.textSecondary)
                                    .fixedSize(horizontal: false, vertical: true)
                                HonestStatusBadge(studio.studioBadgeLabel, level: .info)
                            }
                        }
                        .padding(12)
                        .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                        .background(SelfwarePalette.panel)
                        .overlay(
                            RoundedRectangle(cornerRadius: 12, style: .continuous)
                                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "switcher_studio_\(studio.rawValue)")
                    .accessibilityIdentifier("switcher_studio_\(studio.rawValue)")
                    .accessibilityLabel("Launch \(studio.studioTitle)")
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("app_switcher_flagship_studios")

            Button {
                activeSheet = .invisibleForcesCoach
            } label: {
                HStack(spacing: 10) {
                    Image(systemName: SubstrateModalSheet.invisibleForcesCoach.studioSfSymbol)
                        .font(.callout.weight(.semibold))
                        .foregroundStyle(SelfwarePalette.chromeAccentInk)
                        .frame(width: 24)
                        .accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(SubstrateModalSheet.invisibleForcesCoach.studioTitle)
                            .font(.callout.weight(.semibold))
                            .foregroundStyle(SelfwarePalette.textPrimary)
                        Text(SubstrateModalSheet.invisibleForcesCoach.studioSubtitle)
                            .font(.caption)
                            .foregroundStyle(SelfwarePalette.textSecondary)
                    }
                    Spacer(minLength: 4)
                    let coachEgress = SovereignOsSocketEgressEvaluator.resolveHonestEgressBadge(
                        ledger: coordinator.ledger,
                        isNativeLedgerBacked: coordinator.isNativeLedgerBacked,
                        airGapHardLock: coordinator.airGapHardLock,
                        measuredZeroLabel: SubstrateModalSheet.invisibleForcesCoach.studioBadgeLabel,
                        coreGateUnmeasuredShortLabel: "CORE 0 B · UNMEASURED",
                        unmeasuredFallbackLabel: "UNMEASURED"
                    )
                    HonestStatusBadge(coachEgress.label, level: coachEgress.level)
                }
                .padding(12)
                .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                .background(SelfwarePalette.panel)
                .overlay(
                    RoundedRectangle(cornerRadius: 12, style: .continuous)
                        .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
                )
                .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
            }
            .buttonStyle(.plain)
            .reportHigTouchTarget(id: "switcher_invisible_forces_coach")
            .accessibilityIdentifier("switcher_invisible_forces_coach")
            .accessibilityLabel("Launch Invisible Forces and Smart Coach")

            let isCanvasSelected = coordinator.activeAppId == nil
            let canvasFill = isCanvasSelected ? SelfwarePalette.chromeAccentInk : SelfwarePalette.panelAlt
            let canvasFg = isCanvasSelected
                ? SubstrateAppCoordinator.accessibleProminentForeground(forAccentHex: nil, colorScheme: colorScheme)
                : SelfwarePalette.textPrimary
            Button {
                withAnimation(.spring(response: 0.3, dampingFraction: 0.85)) {
                    coordinator.showVoiceMorphCanvas()
                }
                activeSheet = nil
            } label: {
                HStack(spacing: 10) {
                    Image(systemName: "sparkles")
                    Text("Voice Morph Canvas (New App)")
                        .font(.callout.weight(.semibold))
                    Spacer()
                    if isCanvasSelected {
                        Image(systemName: "checkmark.circle.fill")
                    }
                }
                .padding(14)
                .foregroundStyle(canvasFg)
                .background(canvasFill)
                .overlay(
                    RoundedRectangle(cornerRadius: 12)
                        .strokeBorder(isCanvasSelected ? SelfwarePalette.chromeAccentInk : SelfwarePalette.hairline, lineWidth: 1)
                )
                .clipShape(RoundedRectangle(cornerRadius: 12))
            }
            .buttonStyle(.plain)

            ForEach(coordinator.apps) { app in
                let isSelected = app.appId == coordinator.activeAppId
                let chipAccent = SubstrateAppCoordinator.prominentFillColor(forAccentHex: app.accentHex)
                let selectedFg = SubstrateAppCoordinator.accessibleProminentForeground(
                    forAccentHex: app.accentHex,
                    colorScheme: colorScheme
                )
                Button {
                    withAnimation(.spring(response: 0.3, dampingFraction: 0.85)) {
                        coordinator.selectApp(app)
                    }
                    activeSheet = nil
                } label: {
                    HStack(spacing: 10) {
                        Circle()
                            .fill(isSelected ? selectedFg : chipAccent)
                            .frame(width: 8, height: 8)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(app.name)
                                .font(.callout.weight(.semibold))
                            if !app.summary.isEmpty {
                                Text(app.summary)
                                    .font(.caption)
                                    .lineLimit(1)
                                    .foregroundStyle(isSelected ? selectedFg : SelfwarePalette.textSecondary)
                            }
                        }
                        Spacer()
                        Text("v\(app.version)")
                            .font(.caption.monospaced().weight(.semibold))
                            .foregroundStyle(isSelected ? selectedFg : SelfwarePalette.textSecondary)
                    }
                    .padding(14)
                    .foregroundStyle(isSelected ? selectedFg : SelfwarePalette.textPrimary)
                    .background(isSelected ? chipAccent : SelfwarePalette.panel)
                    .overlay(
                        RoundedRectangle(cornerRadius: 12)
                            .strokeBorder(
                                isSelected
                                    ? (SubstrateAppCoordinator.parsedAccentHex(app.accentHex) == nil ? SelfwarePalette.chromeAccentInk : SelfwarePalette.hairline)
                                    : SelfwarePalette.hairline,
                                lineWidth: 1
                            )
                    )
                    .clipShape(RoundedRectangle(cornerRadius: 12))
                }
                .buttonStyle(.plain)
            }

            Button {
                activeSheet = .workspaceScm
            } label: {
                HStack(spacing: 10) {
                    Image(systemName: "externaldrive.badge.checkmark")
                        .foregroundStyle(SelfwarePalette.chromeAccentInk)
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Encrypted Workspace & Vault SCM")
                            .font(.callout.weight(.semibold))
                            .foregroundStyle(SelfwarePalette.textPrimary)
                        Text("Isolated workspaces, encrypted files, commits & rollback")
                            .font(.caption)
                            .foregroundStyle(SelfwarePalette.textSecondary)
                    }
                    Spacer()
                    HonestStatusBadge("AES-256-GCM", level: .verified)
                }
                .padding(14)
                .background(SelfwarePalette.panel)
                .overlay(
                    RoundedRectangle(cornerRadius: 12)
                        .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
                )
                .clipShape(RoundedRectangle(cornerRadius: 12))
            }
            .buttonStyle(.plain)

            if !coordinator.medicalTemplates.isEmpty {
                VStack(alignment: .leading, spacing: 8) {
                    HStack {
                        Text("MEDICAL & CLINICAL TEMPLATES (HAI-DEF · 0 B CLOUD)")
                            .font(.caption.monospaced().weight(.semibold))
                            .foregroundStyle(SelfwarePalette.textMuted)
                        Spacer()
                        if let tier = coordinator.clinicalModelTierDecision {
                            HonestStatusBadge(
                                tier.selectedTier,
                                level: tier.fallbackTo4gbTier ? .partial : .verified
                            )
                        }
                    }

                    if !coordinator.medicalTemplatesDisclaimer.isEmpty {
                        Text(coordinator.medicalTemplatesDisclaimer)
                            .font(.caption2)
                            .foregroundStyle(SelfwarePalette.textSecondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }

                    ForEach(coordinator.medicalTemplates) { tpl in
                        Button {
                            activeSheet = nil
                            coordinator.launchMedicalTemplate(tpl)
                        } label: {
                            VStack(alignment: .leading, spacing: 4) {
                                HStack {
                                    Text(tpl.title)
                                        .font(.callout.weight(.semibold))
                                        .foregroundStyle(SelfwarePalette.textPrimary)
                                    Spacer()
                                    HonestStatusBadge(
                                        tpl.effectiveModelTier.selectedTier,
                                        level: tpl.effectiveModelTier.fallbackTo4gbTier ? .partial : .verified
                                    )
                                }
                                Text(tpl.description)
                                    .font(.caption)
                                    .foregroundStyle(SelfwarePalette.textSecondary)
                                    .multilineTextAlignment(.leading)
                                HStack(spacing: 6) {
                                    if tpl.halFirewall.smsBlocked && tpl.halFirewall.telDialerBlocked {
                                        HonestStatusBadge("WebView/QR/SMS/tel: Blocked", level: .blocked)
                                    }
                                    if tpl.ephemeralBurnSupported {
                                        HonestStatusBadge("1-Tap / Lifecycle Burn", level: .info)
                                    }
                                    if tpl.layoutLock {
                                        HonestStatusBadge("Layout-Lock", level: .partial)
                                    }
                                }
                            }
                            .padding(12)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(SelfwarePalette.panel)
                            .overlay(
                                RoundedRectangle(cornerRadius: 12)
                                    .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
                            )
                            .clipShape(RoundedRectangle(cornerRadius: 12))
                        }
                        .buttonStyle(.plain)
                    }
                }
                .padding(.top, 6)
            }
        }
        .padding(16)
    }

    private var transientVoiceStatusRibbon: some View {
        VStack(alignment: .leading, spacing: 8) {
            voiceStateBanner
            if isListening && coordinator.activeApp != nil {
                quickVoiceMorphChipBar
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(SelfwarePalette.panelAlt)
        .overlay(
            Rectangle()
                .frame(height: 1)
                .foregroundStyle(SelfwarePalette.hairline),
            alignment: .bottom
        )
    }

    // MARK: - Living Prefill/Decode Telemetry Ribbon

    private var streamingMorphBanner: some View {
        let titleLabel = "MORPHING ON-DEVICE · \(coordinator.isNeuralLiveActive ? "LFM3-1.7B GSQ-RCO" : "LOCAL SYNTHESIS")"
        return VStack(alignment: .leading, spacing: 7) {
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) {
                    if calmMode {
                        ProgressView()
                            .tint(coordinator.dynamicAccentColor)
                    } else {
                        Circle()
                            .fill(coordinator.dynamicAccentColor)
                            .frame(width: 8, height: 8)
                    }
                    Text(titleLabel)
                        .font(.caption.monospaced().weight(.bold))
                        .foregroundStyle(coordinator.dynamicAccentInkColor(for: colorScheme))
                        .lineLimit(1)
                        .fixedSize(horizontal: true, vertical: false)
                    Spacer()
                    if coordinator.lastReusedPrefixTokens > 0 {
                        KvReusePulseBadge(
                            reusedPrefixTokens: coordinator.lastReusedPrefixTokens,
                            pulseActive: coordinator.kvReusePulseActive,
                            calmMode: calmMode
                        )
                    }
                    if coordinator.streamedTokenCount > 0 {
                        Text("\(coordinator.streamedTokenCount) tok")
                            .font(.caption2.monospaced().weight(.semibold))
                            .monospacedDigit()
                            .foregroundStyle(SelfwarePalette.chromeAccentInk)
                            .lineLimit(1)
                            .fixedSize(horizontal: true, vertical: false)
                            .padding(.horizontal, 6)
                            .padding(.vertical, 2)
                            .background(SelfwarePalette.chromeAccent.opacity(0.14))
                            .clipShape(Capsule())
                    } else if coordinator.isAwaitingFirstMorphChunk {
                        Text("PREFILL")
                            .font(.caption2.monospaced().weight(.semibold))
                            .foregroundStyle(SelfwarePalette.chromeAccentInk)
                            .lineLimit(1)
                            .fixedSize(horizontal: true, vertical: false)
                            .padding(.horizontal, 6)
                            .padding(.vertical, 2)
                            .background(SelfwarePalette.chromeAccent.opacity(0.14))
                            .clipShape(Capsule())
                    }
                }

                VStack(alignment: .leading, spacing: 5) {
                    HStack(spacing: 8) {
                        if calmMode {
                            ProgressView()
                                .tint(coordinator.dynamicAccentColor)
                        } else {
                            Circle()
                                .fill(coordinator.dynamicAccentColor)
                                .frame(width: 8, height: 8)
                        }
                        Text(titleLabel)
                            .font(.caption.monospaced().weight(.bold))
                            .foregroundStyle(coordinator.dynamicAccentInkColor(for: colorScheme))
                            .lineLimit(1)
                            .minimumScaleFactor(0.75)
                        Spacer(minLength: 0)
                    }
                    if coordinator.lastReusedPrefixTokens > 0 || coordinator.streamedTokenCount > 0 || coordinator.isAwaitingFirstMorphChunk {
                        HStack(spacing: 6) {
                            if coordinator.lastReusedPrefixTokens > 0 {
                                KvReusePulseBadge(
                                    reusedPrefixTokens: coordinator.lastReusedPrefixTokens,
                                    pulseActive: coordinator.kvReusePulseActive,
                                    calmMode: calmMode
                                )
                            }
                            if coordinator.streamedTokenCount > 0 {
                                Text("\(coordinator.streamedTokenCount) tok")
                                    .font(.caption2.monospaced().weight(.semibold))
                                    .monospacedDigit()
                                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                                    .lineLimit(1)
                                    .fixedSize(horizontal: true, vertical: false)
                                    .padding(.horizontal, 6)
                                    .padding(.vertical, 2)
                                    .background(SelfwarePalette.chromeAccent.opacity(0.14))
                                    .clipShape(Capsule())
                            } else if coordinator.isAwaitingFirstMorphChunk {
                                Text("PREFILL")
                                    .font(.caption2.monospaced().weight(.semibold))
                                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                                    .lineLimit(1)
                                    .fixedSize(horizontal: true, vertical: false)
                                    .padding(.horizontal, 6)
                                    .padding(.vertical, 2)
                                    .background(SelfwarePalette.chromeAccent.opacity(0.14))
                                    .clipShape(Capsule())
                            }
                            Spacer(minLength: 0)
                        }
                    }
                }
            }
            LivingTelemetryShimmerRibbon(accentColor: coordinator.dynamicAccentColor, calmMode: calmMode)
            if !dynamicTypeSize.isAccessibilitySize {
                SovereignFlowyLoadingView(
                    context: coordinator.activeWaitingContext ?? SovereignLoadingRouter.context(
                        for: .voiceThinkingMorph,
                        subtitle: coordinator.isAwaitingFirstMorphChunk
                            ? SubstrateAppCoordinator.localPrefillProgressCue
                            : (coordinator.morphPrompt.isEmpty ? nil : "Morphing \"\(coordinator.morphPrompt)\" strictly on-device (FunctionGemma + LFM3)."),
                        zeroEgressVerified: coordinator.isMeasuredZeroEgressActive,
                        osSocketPosture: coordinator.ledger.osSocketPosture,
                        txAccountingBasis: coordinator.ledger.txAccountingBasis,
                        ledgerDegraded: coordinator.ledger.ledgerDegraded,
                        isNativeLedgerBacked: coordinator.isNativeLedgerBacked,
                        isCancellable: true
                    ),
                    compact: true,
                    scrollable: false,
                    onCancel: {
                        coordinator.cancelActiveSynthesisImmediately()
                    }
                )
            }
            Text("\"\(coordinator.morphPrompt)\"")
                .font(.caption)
                .foregroundStyle(SelfwarePalette.textPrimary)
                .lineLimit(2)
            if let liveProgress = coordinator.currentMorphProgressMessage {
                HStack(spacing: 6) {
                    if coordinator.isAwaitingFirstMorphChunk {
                        ProgressView()
                            .controlSize(.mini)
                            .tint(coordinator.dynamicAccentColor)
                    }
                    Text(liveProgress)
                        .font(.caption2.monospaced())
                        .foregroundStyle(
                            coordinator.isAwaitingFirstMorphChunk
                                ? SelfwarePalette.textSecondary
                                : SelfwarePalette.chromeAccentInk
                        )
                        .lineLimit(2)
                        .accessibilityIdentifier("streaming_morph_progress_cue")
                }
            }
        }
        .dynamicTypeSize(...DynamicTypeSize.xxxLarge)
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(SelfwarePalette.panelAlt)
        .overlay(
            Rectangle()
                .frame(height: 1)
                .foregroundStyle(coordinator.dynamicAccentColor.opacity(0.6)),
            alignment: .bottom
        )
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("streaming_morph_banner")
    }

    // MARK: - Hero "Speak to Become Any App" Canvas with Animated Phi (Φ)

    private func heroVoiceMorphCanvas(viewport: ViewportMetrics) -> some View {
        let readableMaxWidth: CGFloat? = (viewport.viewportClass == .tablet) ? 760 : nil
        let heroWhisper: String = {
            if isListening || coordinator.isMorphing || coordinator.lastOperationError != nil {
                return phiSpeechBubbleText
            }
            return coordinator.currentPersonaCopy(screen: .launcher).caption
        }()

        return ScrollView {
            VStack(alignment: .center, spacing: 0) {
                VStack(alignment: .leading, spacing: 16) {
                    // Single calm top privacy indicator (centered on wide iPad canvas for Finding A symmetry)
                    HStack {
                        if viewport.viewportClass == .tablet {
                            Spacer(minLength: 0)
                        }
                        let heroAirGap = coordinator.airGapStatus
                        HonestStatusBadge(
                            heroAirGap.heroLabel,
                            level: heroAirGap.heroLevel
                        )
                        .accessibilityIdentifier("sw.hero.airGapBadge")
                        Spacer(minLength: 0)
                    }

                    // Real-iPad Fix Finding A: centered Phi centerpiece + headline + subtitle across wide iPad canvases
                    VStack(alignment: .center, spacing: 10) {
                        PhiMascotView(
                            mood: phiMood,
                            viseme: voiceEngine.currentViseme,
                            isListening: isListening,
                            isSpeaking: isSpeaking,
                            audioLevel: voiceEngine.audioLevel,
                            audioBands: voiceEngine.audioBands,
                            streamingTokenCount: coordinator.isMorphing ? coordinator.streamedTokenCount : 0,
                            reduceMotion: calmMode ? true : nil,
                            thermalThrottled: coordinator.isThermalThrottled,
                            style: .hero,
                            onTap: {
                                markHeroInteracted()
                                toggleVoiceCapture()
                            }
                        )

                        Text("Speak to become any app.")
                            .font(.title2.weight(.bold))
                            .foregroundStyle(SelfwarePalette.textPrimary)
                            .multilineTextAlignment(.center)
                            .frame(maxWidth: .infinity, alignment: .center)
                            .accessibilityIdentifier("sw.hero.headline")

                        Text(heroWhisper)
                            .font(.subheadline)
                            .foregroundStyle(SelfwarePalette.textSecondary)
                            .multilineTextAlignment(.center)
                            .lineLimit(2)
                            .fixedSize(horizontal: false, vertical: true)
                            .padding(.horizontal, 8)
                            .frame(maxWidth: .infinity, alignment: .center)
                            .accessibilityIdentifier("sw.hero.subtitle")

                        if isListening {
                            quickVoiceMorphChipBar
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .center)
                    .multilineTextAlignment(.center)
                    .padding(.top, 2)
                    .accessibilityElement(children: .contain)
                    .accessibilityIdentifier("sw.hero.centeredBanner")

                    // Prominent primary Speak CTA with sweeping specular shine + idle stall-guidance cue
                    ShiningPrimarySpeakButton(
                        isListening: isListening,
                        isLocalPcmOnly: voiceEngine.isLocalPcmOnly,
                        stallStage: heroStallStage,
                        calmMode: calmMode,
                        accentColor: coordinator.dynamicAccentColor,
                        onTap: {
                            markHeroInteracted()
                            toggleVoiceCapture()
                        }
                    )

                    // Direct 1-tap inline Hero typing composer so silent / commuter users never hunt for a text field
                    HStack(spacing: 10) {
                        TextField("Describe an app or edit…", text: $coordinator.typedInstruction)
                            .font(SelfwareTypography.body)
                            .foregroundStyle(SelfwarePalette.textPrimary)
                            .padding(.horizontal, 14)
                            .padding(.vertical, 10)
                            .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget, alignment: .leading)
                            .contentShape(Rectangle())
                            .background(SelfwarePalette.panelAlt)
                            .overlay(
                                RoundedRectangle(cornerRadius: 12, style: .continuous)
                                    .strokeBorder(
                                        isHeroCommandFieldFocused ? coordinator.dynamicAccentColor : SelfwarePalette.hairline,
                                        lineWidth: isHeroCommandFieldFocused ? 1.5 : 1
                                    )
                                    .allowsHitTesting(false)
                            )
                            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                            .focused($isHeroCommandFieldFocused)
                            .onTapGesture {
                                isHeroCommandFieldFocused = true
                            }
                            .submitLabel(.send)
                            .onSubmit {
                                markHeroInteracted()
                                submitTypedInstruction()
                            }
                            .accessibilityLabel("Describe an app or edit")
                            .accessibilityIdentifier(activeSheet == nil ? "sw.commandField" : "hero.commandField")

                        Button {
                            SelfwareHaptics.tap()
                            markHeroInteracted()
                            submitTypedInstruction()
                        } label: {
                            Image(systemName: "arrow.up.circle.fill")
                                .font(.title2)
                                .higTouchTarget()
                        }
                        .buttonStyle(.plain)
                        .disabled(
                            coordinator.isMorphing
                                || coordinator.typedInstruction.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                        )
                        .foregroundStyle(
                            (coordinator.isMorphing
                                || coordinator.typedInstruction.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                                ? SelfwarePalette.textMuted
                                : SelfwarePalette.chromeAccentInk
                        )
                        .reportHigTouchTarget(id: "sw.morphSubmitButton")
                        .accessibilityLabel("Run Local Voice Morph Command")
                        .accessibilityIdentifier(activeSheet == nil ? "sw.morphSubmitButton" : "hero.morphSubmitButton")
                    }
                    .accessibilityElement(children: .contain)
                    .accessibilityIdentifier("sw.hero.inlineComposer")

                    // Compact 3-persona selector
                    PhiPersonaPickerView(
                        selectedPersona: coordinator.activePersona,
                        onSelect: {
                            markHeroInteracted()
                            coordinator.setPersona($0)
                        }
                    )

                    // Above-the-fold Forgiving UX Receipt & 1-Tap Undo / Recovery Bar (Google Material 3 + PAIR)
                    forgivingStatusReceiptSection()

                    // Hardened Control Plane >= 44pt HIG launcher card & Models / Air-Gap quick actions (Wave 18)
                    VStack(alignment: .leading, spacing: 10) {
                        Button {
                            markHeroInteracted()
                            activeSheet = .controlPlane
                        } label: {
                            ViewThatFits(in: .horizontal) {
                                HStack(spacing: 12) {
                                    Image(systemName: "slider.horizontal.3")
                                        .font(.title3.weight(.semibold))
                                        .foregroundStyle(SelfwarePalette.chromeAccentInk)
                                    VStack(alignment: .leading, spacing: 2) {
                                        Text("Hardened Control Plane")
                                            .font(.subheadline.weight(.semibold))
                                            .foregroundStyle(SelfwarePalette.textPrimary)
                                        Text("Execution Modes · PDVR Swarm · HW-Signed Diffs · Pinned LAN")
                                            .font(.caption2.monospaced())
                                            .foregroundStyle(SelfwarePalette.textSecondary)
                                            .fixedSize(horizontal: false, vertical: true)
                                    }
                                    Spacer(minLength: 4)
                                    HonestStatusBadge("HW-SIGNED", level: .verified)
                                }
                                VStack(alignment: .leading, spacing: 6) {
                                    HStack(spacing: 8) {
                                        Image(systemName: "slider.horizontal.3")
                                            .font(.callout.weight(.semibold))
                                            .foregroundStyle(SelfwarePalette.chromeAccentInk)
                                        Text("Hardened Control Plane")
                                            .font(.subheadline.weight(.semibold))
                                            .foregroundStyle(SelfwarePalette.textPrimary)
                                            .fixedSize(horizontal: false, vertical: true)
                                    }
                                    Text("Modes · PDVR Swarm · HW-Signed Diffs · Pinned LAN")
                                        .font(.caption2.monospaced())
                                        .foregroundStyle(SelfwarePalette.textSecondary)
                                        .fixedSize(horizontal: false, vertical: true)
                                    HonestStatusBadge("HW-SIGNED", level: .verified)
                                }
                            }
                            .padding(12)
                            .frame(maxWidth: .infinity, minHeight: 52, alignment: .leading)
                            .background(SelfwarePalette.panel.opacity(0.96))
                            .overlay(
                                RoundedRectangle(cornerRadius: 14, style: .continuous)
                                    .strokeBorder(SelfwarePalette.chromeAccent.opacity(0.55), lineWidth: 1.2)
                            )
                            .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
                        }
                        .buttonStyle(.plain)
                        .higTouchTarget()
                        .accessibilityIdentifier(
                            activeSheet == nil
                                ? "open_hardened_control_plane_btn"
                                : "hero_open_hardened_control_plane_btn"
                        )
                        .accessibilityLabel("Open Hardened Control Plane")

                        ViewThatFits(in: .horizontal) {
                            HStack(spacing: 10) {
                                hardenedQuickActionButton(
                                    title: "Models & Zero-Key",
                                    systemImage: "square.stack.3d.up.fill",
                                    identifier: activeSheet == nil
                                        ? "open_hardened_models_quick_btn"
                                        : "hero_open_hardened_models_quick_btn"
                                ) {
                                    markHeroInteracted()
                                    coordinator.evaluateModelCompatibility(verifySha256: true)
                                    activeSheet = .models
                                }

                                hardenedQuickActionButton(
                                    title: "Air-Gap & Ledger",
                                    systemImage: "lock.shield.fill",
                                    identifier: activeSheet == nil
                                        ? "open_hardened_privacy_quick_btn"
                                        : "hero_open_hardened_privacy_quick_btn"
                                ) {
                                    markHeroInteracted()
                                    coordinator.refreshPeripheralAudit()
                                    activeSheet = .privacyPeripherals
                                }
                            }
                            VStack(spacing: 8) {
                                hardenedQuickActionButton(
                                    title: "Models & Zero-Key",
                                    systemImage: "square.stack.3d.up.fill",
                                    identifier: activeSheet == nil
                                        ? "open_hardened_models_quick_btn"
                                        : "hero_open_hardened_models_quick_btn"
                                ) {
                                    markHeroInteracted()
                                    coordinator.evaluateModelCompatibility(verifySha256: true)
                                    activeSheet = .models
                                }

                                hardenedQuickActionButton(
                                    title: "Air-Gap & Ledger",
                                    systemImage: "lock.shield.fill",
                                    identifier: activeSheet == nil
                                        ? "open_hardened_privacy_quick_btn"
                                        : "hero_open_hardened_privacy_quick_btn"
                                ) {
                                    markHeroInteracted()
                                    coordinator.refreshPeripheralAudit()
                                    activeSheet = .privacyPeripherals
                                }
                            }
                        }
                    }

                    // Quick starter morphs
                    VStack(alignment: .leading, spacing: 10) {
                        Text("STARTER APPS")
                            .font(.caption.monospaced().weight(.semibold))
                            .foregroundStyle(SelfwarePalette.textMuted)

                        if viewport.viewportClass == .foldable || viewport.viewportClass == .tablet {
                            LazyVGrid(
                                columns: [GridItem(.flexible(), spacing: 10), GridItem(.flexible(), spacing: 10)],
                                spacing: 10
                            ) {
                                ForEach(SubstrateAppCoordinator.voiceExampleChips, id: \.self) { example in
                                    exampleChipButton(example)
                                }
                            }
                        } else {
                            ForEach(SubstrateAppCoordinator.voiceExampleChips, id: \.self) { example in
                                exampleChipButton(example)
                            }
                        }
                    }

                    let entryEgress = SovereignOsSocketEgressEvaluator.resolveHonestEgressBadge(
                        ledger: coordinator.ledger,
                        isNativeLedgerBacked: coordinator.isNativeLedgerBacked,
                        airGapHardLock: coordinator.airGapHardLock,
                        measuredZeroLabel: "MEASURED 0\u{00A0}B",
                        coreGateUnmeasuredShortLabel: "CORE 0\u{00A0}B · UNMEASURED",
                        unmeasuredFallbackLabel: "OS TX UNMEASURED"
                    )
                    let entryAccentColor: Color = entryEgress.level == .verified
                        ? SelfwarePalette.statusVerifiedInk
                        : (entryEgress.level == .blocked ? SelfwarePalette.statusBlockedInk : SelfwarePalette.statusPartialInk)
                    let entryBorderColor: Color = entryEgress.level == .verified
                        ? SelfwarePalette.statusVerified.opacity(0.40)
                        : (entryEgress.level == .blocked ? SelfwarePalette.statusBlocked.opacity(0.45) : SelfwarePalette.statusPartial.opacity(0.40))

                    Button {
                        markHeroInteracted()
                        coordinator.showHealthDiagnosticsSheet = true
                    } label: {
                        HStack(spacing: 12) {
                            Image(systemName: "cross.case.fill")
                                .font(.title3)
                                .foregroundStyle(entryAccentColor)
                            VStack(alignment: .leading, spacing: 2) {
                                Text("Private Health & Self-Diagnostics")
                                    .font(.subheadline.weight(.semibold))
                                    .foregroundStyle(SelfwarePalette.textPrimary)
                                Text("\(entryEgress.label) · Ephemeral Burn or Encrypted Timeline")
                                    .font(.caption2.monospaced())
                                    .foregroundStyle(SelfwarePalette.textSecondary)
                            }
                            Spacer(minLength: 0)
                            HonestStatusBadge(entryEgress.label, level: entryEgress.level)
                        }
                        .padding(12)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(SelfwarePalette.panel.opacity(0.95))
                        .overlay(
                            RoundedRectangle(cornerRadius: 14)
                                .strokeBorder(entryBorderColor, lineWidth: 1)
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 14))
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("health_diagnostics_entry_card")

                    Button {
                        markHeroInteracted()
                        activeSheet = .workspaceScm
                    } label: {
                        HStack(spacing: 12) {
                            Image(systemName: "externaldrive.badge.checkmark")
                                .font(.title3)
                                .foregroundStyle(SelfwarePalette.chromeAccentInk)
                            VStack(alignment: .leading, spacing: 2) {
                                Text("Encrypted Workspace & Vault SCM")
                                    .font(.subheadline.weight(.semibold))
                                    .foregroundStyle(SelfwarePalette.textPrimary)
                                Text("\(entryEgress.label) · Branches, Commits & WAL Checkpoint Rollback")
                                    .font(.caption2.monospaced())
                                    .foregroundStyle(SelfwarePalette.textSecondary)
                            }
                            Spacer(minLength: 0)
                            HonestStatusBadge(
                                entryEgress.level == .blocked
                                    ? "VAULT BLOCKED"
                                    : (entryEgress.level == .verified ? "AES-256 · 0\u{00A0}B" : "AES-256 · UNMEASURED"),
                                level: entryEgress.level
                            )
                        }
                        .padding(12)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(SelfwarePalette.panel.opacity(0.95))
                        .overlay(
                            RoundedRectangle(cornerRadius: 14)
                                .strokeBorder(SelfwarePalette.chromeAccent.opacity(0.40), lineWidth: 1)
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 14))
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("workspace_scm_entry_card")

                    SovereignLanMeshLauncherCard(
                        identifier: activeSheet == nil
                            ? SovereignLanMeshConstants.openSovereignLanMeshStudio
                            : "hero_sovereign_lan_mesh_studio",
                        ledger: coordinator.ledger,
                        isNativeLedgerBacked: coordinator.isNativeLedgerBacked,
                        airGapHardLock: coordinator.airGapHardLock
                    ) {
                        markHeroInteracted()
                        activeSheet = .sovereignLanMesh
                    }

                    ComposableComponentLauncherCard(
                        identifier: activeSheet == nil
                            ? ComposableStudioConstants.openComposableStudio
                            : "hero_composable_component_studio"
                    ) {
                        markHeroInteracted()
                        activeSheet = .composableStudio
                    }
                }
                .frame(maxWidth: readableMaxWidth ?? .infinity, alignment: .leading)
            }
            .padding(.horizontal, 20)
            .padding(.top, 18)
            .padding(.bottom, 96)
            .frame(maxWidth: .infinity, alignment: .center)
        }
        .overlay(alignment: .top) {
            TopStatusBarScrollScrim(backgroundColor: SelfwarePalette.canvas)
        }
    }

    @ViewBuilder
    private func forgivingStatusReceiptSection() -> some View {
        if let banner = ForgivingUxFeedbackTranslator.translate(
            rawMessage: coordinator.statusMessage,
            isError: coordinator.lastOperationError != nil,
            isCancelled: coordinator.lastOperationCancelled,
            lastToolName: coordinator.lastToolName,
            canUndo: coordinator.lastOperationError == nil && (coordinator.activeApp?.canRollback ?? false),
            hasLastPrompt: !coordinator.lastSubmittedInstruction.isEmpty,
            cloudEgressBytes: coordinator.ledger.cloudBytesSent
        ) {
            ForgivingActionReceiptBar(
                model: banner,
                onAction: { action in
                    switch action {
                    case .undoLastChange:
                        if let active = coordinator.activeApp, active.canRollback {
                            coordinator.rollbackApp(appId: active.appId)
                        }
                    case .editLastPrompt:
                        if !coordinator.lastSubmittedInstruction.isEmpty {
                            coordinator.typedInstruction = coordinator.lastSubmittedInstruction
                        }
                        activeSheet = .morphType
                        isCommandFieldFocused = true
                    case .retryLastPrompt:
                        if !coordinator.lastSubmittedInstruction.isEmpty {
                            coordinator.handleUserInstruction(coordinator.lastSubmittedInstruction)
                        }
                    case .openRecovery:
                        activeSheet = .controlPlane
                    case .openModels:
                        activeSheet = .models
                    case .none:
                        break
                    }
                },
                onDismiss: {
                    coordinator.statusMessage = nil
                    coordinator.lastOperationError = nil
                }
            )
        }
    }

    private func hardenedQuickActionButton(
        title: String,
        systemImage: String,
        identifier: String,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            HStack(spacing: 8) {
                Image(systemName: systemImage)
                    .font(.caption.weight(.bold))
                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                Text(title)
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .lineLimit(1)
                    .minimumScaleFactor(0.85)
                Spacer(minLength: 2)
                Image(systemName: "chevron.right")
                    .font(.caption2.weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 10)
            .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
            .background(SelfwarePalette.panelAlt)
            .overlay(
                RoundedRectangle(cornerRadius: 12, style: .continuous)
                    .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
            )
            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        }
        .buttonStyle(.plain)
        .higTouchTarget()
        .accessibilityIdentifier(identifier)
        .accessibilityLabel(title)
    }

    private func exampleChipButton(_ example: String) -> some View {
        Button {
            markHeroInteracted()
            coordinator.handleUserInstruction(example)
        } label: {
            HStack(spacing: 10) {
                Image(systemName: "mic.fill")
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                Text("\"\(example)\"")
                    .font(.callout.weight(.medium))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .multilineTextAlignment(.leading)
                Spacer()
                Image(systemName: "arrow.up.right")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textMuted)
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 12)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(SelfwarePalette.panelAlt)
            .overlay(
                RoundedRectangle(cornerRadius: 12)
                    .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
            )
            .clipShape(RoundedRectangle(cornerRadius: 12))
        }
        .buttonStyle(.plain)
    }

    private var phiSpeechBubble: some View {
        let bubbleDotColor: Color = {
            if isListening { return SelfwarePalette.emeraldAccent }
            if phiMood == .error { return SelfwarePalette.statusBlocked }
            if phiMood == .idle || phiMood == .sleep {
                return PhiPersonaAccent.color(for: coordinator.activePersonaProfile)
            }
            return SelfwarePalette.chromeAccent
        }()
        let bubbleTextColor: Color = {
            if isListening { return SelfwarePalette.emeraldInk }
            if phiMood == .error { return SelfwarePalette.statusBlockedInk }
            if phiMood == .idle || phiMood == .sleep {
                return PhiPersonaAccent.textColor(for: coordinator.activePersonaProfile)
            }
            return SelfwarePalette.chromeAccentInk
        }()
        return VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 7) {
                Circle()
                    .fill(bubbleDotColor)
                    .frame(width: 8, height: 8)
                Text("\(coordinator.activePersonaProfile.displayName.uppercased()) · \(phiMood.spec.label.uppercased())")
                    .font(.caption2.monospaced().weight(.bold))
                    .foregroundStyle(bubbleTextColor)
                Spacer()
                Text("100% ON-DEVICE")
                    .font(.caption2.monospaced())
                    .foregroundStyle(SelfwarePalette.textMuted)
            }
            Text(phiSpeechBubbleText)
                .font(.callout)
                .foregroundStyle(SelfwarePalette.textPrimary)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(SelfwarePalette.panelAlt)
        .overlay(
            RoundedRectangle(cornerRadius: 14)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 14))
    }

    private var quickVoiceMorphChipBar: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 8) {
                ForEach(VoiceGuideEngine.quickVoiceMorphChips) { chip in
                    Button {
                        voiceEngine.selectQuickVoiceChip(chip)
                    } label: {
                        HStack(spacing: 5) {
                            Image(systemName: "waveform")
                                .font(.caption2)
                            Text(chip.label)
                                .font(.caption.monospaced().weight(.semibold))
                        }
                        .padding(.horizontal, 10)
                        .padding(.vertical, 6)
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .background(SelfwarePalette.panelAlt)
                        .overlay(
                            Capsule()
                                .strokeBorder(SelfwarePalette.statusVerified.opacity(0.55), lineWidth: 1)
                        )
                        .clipShape(Capsule())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Quick voice morph: \(chip.label)")
                }
            }
            .padding(.leading, 2)
            .padding(.trailing, 18)
        }
        .mask(
            HStack(spacing: 0) {
                Color.black
                LinearGradient(
                    colors: [Color.black, Color.black.opacity(0.0)],
                    startPoint: .leading,
                    endPoint: .trailing
                )
                .frame(width: 22)
            }
        )
    }

    private func submitTypedInstructionAndDismiss() {
        let text = coordinator.typedInstruction.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, !coordinator.isMorphing else { return }
        coordinator.typedInstruction = ""
        activeSheet = nil
        coordinator.handleUserInstruction(text)
    }

    private var isListening: Bool {
        if case .listening = coordinator.voiceEngine.state { return true }
        #if DEBUG
        if coordinator.debugPreviewExpressionOverride == .listening { return true }
        #endif
        return false
    }

    @ViewBuilder
    private var voiceStateBanner: some View {
        if coordinator.isAwaitingFirstMorphChunk {
            HStack(spacing: 6) {
                ProgressView()
                    .controlSize(.mini)
                    .tint(coordinator.dynamicAccentColor)
                Text(SubstrateAppCoordinator.localPrefillProgressCue)
                    .font(.caption.monospaced())
                    .foregroundStyle(SelfwarePalette.textSecondary)
                    .lineLimit(2)
                    .accessibilityIdentifier("voice_state_prefill_cue")
            }
        } else {
            switch coordinator.voiceEngine.state {
            case .idle:
                HStack(spacing: 6) {
                    Text("On-Device · \(coordinator.thermalLevel.label)")
                        .font(.caption2.monospaced())
                        .foregroundStyle(SelfwarePalette.textMuted)
                    if let totalMs = coordinator.lastTimingsMs["total_ms"] {
                        Text(String(format: "· %.0fms", totalMs))
                            .font(.caption2.monospaced())
                            .foregroundStyle(SelfwarePalette.textSecondary)
                    }
                    if coordinator.lastReusedPrefixTokens > 0 {
                        KvReusePulseBadge(
                            reusedPrefixTokens: coordinator.lastReusedPrefixTokens,
                            pulseActive: coordinator.kvReusePulseActive,
                            calmMode: calmMode
                        )
                    }
                    Spacer()
                    Button(coordinator.voiceEngine.captureMode.rawValue) {
                        let next: VoiceCaptureMode = coordinator.voiceEngine.captureMode == .pushToTalk ? .handsFree : .pushToTalk
                        coordinator.voiceEngine.setCaptureMode(next)
                    }
                    .font(.caption2.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                }
            case .requestingPermission:
                Text("Requesting local microphone authorization...")
                    .font(.caption.monospaced())
                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
            case .listening(_, let partial):
                HStack(spacing: 8) {
                    MiniSpectrumBarStrip(bands: voiceEngine.audioBands, calmMode: calmMode)
                    Text(
                        voiceEngine.isLocalPcmOnly
                            ? (voiceEngine.localPcmStatusHint ?? "Mic live (16 kHz PCM) · Pick a voice chip or type below")
                            : (partial.isEmpty ? "Listening strictly on-device..." : partial)
                    )
                    .font(.caption.monospaced())
                    .foregroundStyle(voiceEngine.isLocalPcmOnly ? SelfwarePalette.statusVerifiedInk : coordinator.dynamicAccentInkColor(for: colorScheme))
                    .lineLimit(2)
                }
            case .routingIntent(let transcript):
                Text("Routing intent locally (FunctionGemma 270M): \"\(transcript)\"")
                    .font(.caption.monospaced())
                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
            case .buildingMicroApp(_, let streamed):
                if streamed.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    Text(SubstrateAppCoordinator.localPrefillProgressCue)
                        .font(.caption.monospaced())
                        .foregroundStyle(SelfwarePalette.textSecondary)
                } else {
                    Text("Morphing declarative ui.json (LFM3-1.7B): \(streamed.suffix(64))")
                        .font(.caption.monospaced())
                        .foregroundStyle(SelfwarePalette.chromeAccentInk)
                }
            case .speaking(let reply):
                Text("Speaking locally: \(reply)")
                    .font(.caption.monospaced())
                    .foregroundStyle(SelfwarePalette.statusVerifiedInk)
            case .unavailableOnDevice(let reason):
                Text(reason)
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.statusBlockedInk)
            case .error(let message):
                Text(message)
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.statusBlockedInk)
            }
        }
    }

    private func toggleVoiceCapture() {
        if isListening {
            coordinator.voiceEngine.stopListeningAndCommit()
        } else {
            coordinator.voiceEngine.startListening()
        }
    }

    // MARK: - Deterministic 4-Tab XCUITest Shell (`-SELFWARE_UI_TEST_SEED`)

    private var hasActiveLiveMessage: Bool {
        if coordinator.isMorphing || coordinator.lastOperationError != nil {
            return true
        }
        if coordinator.recentSuccessActive && !voiceEngine.latestSpokenReply.isEmpty {
            return true
        }
        switch voiceEngine.state {
        case .idle:
            return false
        default:
            return true
        }
    }

    private var uiTestTabShellBody: some View {
        TabView(selection: $selectedTab) {
            NavigationStack {
                uiTestVoiceMorphWorkspaceView
            }
            .tabItem {
                Label("Canvas", systemImage: "waveform.circle.fill")
            }
            .tag(SubstrateTab.canvas)

            NavigationStack {
                ControlPlaneView(
                    store: coordinator.controlPlane,
                    airGapHardLock: coordinator.airGapHardLock,
                    onSubmitApprovalDecision: { approval, decision, note in
                        await coordinator.submitRemoteApprovalDecision(
                            approval: approval,
                            decision: decision,
                            modifyNote: note
                        )
                    },
                    onSyncEncryptedVaultDelta: {
                        await coordinator.syncActiveEncryptedVaultDeltaToDesktop()
                    },
                    onUnpairDesktopMesh: {
                        coordinator.unpairDesktopLanNode()
                    }
                )
            }
            .tabItem {
                Label("Control", systemImage: "slider.horizontal.3")
            }
            .tag(SubstrateTab.control)

            NavigationStack {
                PrivacyLedgerView(
                    ledger: coordinator.ledger,
                    airGapHardLock: $coordinator.airGapHardLock,
                    sovereignLanPairingEnabled: $coordinator.sovereignLanPairingEnabled,
                    networkController: coordinator.airGapController,
                    deviceConditions: coordinator.deviceConditions,
                    isNativeLedgerBacked: coordinator.isNativeLedgerBacked,
                    vaultKeyBackedByKeychain: coordinator.vaultKeyBackedByKeychain,
                    measuredKeychainAccessibleClass: coordinator.measuredKeychainAccessibleClass,
                    measuredBackupExcluded: coordinator.measuredBackupExcluded,
                    measuredFallbackFileModeOctal: coordinator.measuredFallbackFileModeOctal,
                    socketTelemetry: coordinator.socketTelemetry,
                    onRefresh: { coordinator.refreshFromCore() },
                    onPrivacyModeChanged: { _ = coordinator.reinitializePrivacyMode($0) },
                    onPrivacyModeTransition: { nextMode in
                        coordinator.reinitializePrivacyMode(
                            nextMode,
                            preserveUnlockedAirGap: !coordinator.airGapHardLock
                        )
                    }
                )
            }
            .tabItem {
                Label("Privacy", systemImage: "lock.shield.fill")
            }
            .tag(SubstrateTab.privacy)

            NavigationStack {
                ModelManagerView(
                    installer: coordinator.modelInstaller,
                    airGapHardLock: coordinator.airGapHardLock,
                    activeBackendLabel: coordinator.activeComputeBackendLabel,
                    pairedEndpoint: coordinator.controlPlane.pairedEndpoint,
                    allowTailnet: coordinator.controlPlane.sovereignTailnetOptIn,
                    compatibilityReport: coordinator.modelCompatibilityReport,
                    onEvaluateCompatibility: { coordinator.evaluateModelCompatibility(verifySha256: true) },
                    onReloadModels: { coordinator.loadLocalModels() },
                    onPairDesktopUri: { uri in coordinator.pairDesktopLanNode(uri: uri) },
                    onPairDesktopUriAsync: { uri in await coordinator.pairDesktopLanNodeAsync(uri: uri) },
                    onUnpairDesktopMesh: { coordinator.unpairDesktopLanNode() }
                )
            }
            .tabItem {
                Label("Models", systemImage: "cpu.fill")
            }
            .tag(SubstrateTab.models)
        }
        .tint(coordinator.dynamicAccentColor)
        .preferredColorScheme(coordinator.appearanceMode.preferredColorScheme)
        .environment(\.openURL, OpenURLAction { _ in .discarded })
        .onChangeCompat(of: selectedTab) { _ in
            SelfwareHaptics.selection()
        }
        .onChangeCompat(of: coordinator.lastOperationError) { newError in
            if newError != nil {
                SelfwareHaptics.milestoneGuardrail()
            }
        }
        .onChangeCompat(of: scenePhase) { newPhase in
            coordinator.handleScenePhase(newPhase)
        }
        .onChangeCompat(of: voiceEngine.shouldFocusComposer) { shouldFocus in
            if shouldFocus {
                isCommandFieldFocused = true
                voiceEngine.shouldFocusComposer = false
            }
        }
        .onReceive(NotificationCenter.default.publisher(for: ProcessInfo.thermalStateDidChangeNotification)) { _ in
            coordinator.handleThermalStateChange()
        }
        #if canImport(UIKit)
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.didReceiveMemoryWarningNotification)) { _ in
            coordinator.handleMemoryWarning()
        }
        #endif
    }

    private var uiTestVoiceMorphWorkspaceView: some View {
        VStack(spacing: 0) {
            if !coordinator.apps.isEmpty {
                appSwitcherStrip
                Divider().background(SelfwarePalette.hairline)
            }

            if coordinator.isMorphing {
                streamingMorphBanner
            }

            if let active = coordinator.activeApp {
                SubstrateRendererView(
                    bundle: active,
                    renderedState: coordinator.activeRenderedState,
                    inferenceMode: coordinator.isNeuralLiveActive ? .neuralLive : .offlineDeterministic,
                    computeBackend: coordinator.modelsReport?.backend,
                    thermalThrottled: coordinator.isThermalThrottled,
                    appState: $coordinator.activeAppState,
                    onDispatchAction: { actionId, inputs, searchQuery, activeTab in
                        coordinator.handleWidgetAction(
                            actionId: actionId,
                            inputs: inputs,
                            searchQuery: searchQuery,
                            activeTab: activeTab
                        )
                    },
                    onVoicePrompt: { prompt in
                        coordinator.voiceEngine.startListening(seedPrompt: prompt)
                    },
                    onRollback: { appId in
                        coordinator.rollbackApp(appId: appId)
                    },
                    onCustomize: {
                        coordinator.showCustomizeAppSheet = true
                    },
                    optimisticRollbackToken: coordinator.widgetRollbackToken
                )
                .transition(.opacity.combined(with: .scale(scale: 0.98)))
            } else {
                uiTestHeroCanvas
            }

            Divider().background(SelfwarePalette.hairline)
            voiceCommandDock
        }
        .background(SelfwarePalette.canvas.ignoresSafeArea())
        .navigationTitle(coordinator.activeApp?.name ?? "Voice Morph Canvas")
    }

    private var appSwitcherStrip: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 8) {
                Button {
                    SelfwareHaptics.selection()
                    withAnimation(
                        calmMode
                            ? .easeInOut(duration: SelfwareMetrics.fastTransitionSeconds)
                            : .easeOut(duration: SelfwareMetrics.standardTransitionSeconds)
                    ) {
                        coordinator.showVoiceMorphCanvas()
                    }
                } label: {
                    HStack(spacing: 6) {
                        Image(systemName: "sparkles")
                        Text("New Morph")
                    }
                    .font(SelfwareTypography.monoBadge)
                    .padding(.horizontal, 14)
                    .frame(minHeight: SelfwareMetrics.minTouchTarget)
                    .foregroundStyle(coordinator.activeAppId == nil ? SelfwarePalette.canvas : SelfwarePalette.textSecondary)
                    .background(coordinator.activeAppId == nil ? coordinator.dynamicAccentColor : SelfwarePalette.panelAlt)
                    .overlay(
                        Capsule()
                            .strokeBorder(
                                coordinator.activeAppId == nil ? Color.clear : SelfwarePalette.hairline,
                                lineWidth: 1
                            )
                    )
                    .clipShape(Capsule())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("sw.newMorphButton")

                ForEach(coordinator.apps) { app in
                    let isSelected = app.appId == coordinator.activeAppId
                    let chipAccent = Color.fromHexOrAmber(app.accentHex)
                    Button {
                        SelfwareHaptics.selection()
                        withAnimation(
                            calmMode
                                ? .easeInOut(duration: SelfwareMetrics.fastTransitionSeconds)
                                : .easeOut(duration: SelfwareMetrics.standardTransitionSeconds)
                        ) {
                            coordinator.selectApp(app)
                        }
                    } label: {
                        HStack(spacing: 6) {
                            Circle()
                                .fill(isSelected ? SelfwarePalette.canvas : chipAccent)
                                .frame(width: 7, height: 7)
                            Text(app.name)
                                .lineLimit(1)
                            Text("v\(app.version)")
                                .foregroundStyle(isSelected ? SelfwarePalette.canvas.opacity(0.78) : SelfwarePalette.textMuted)
                        }
                        .font(SelfwareTypography.monoBadge)
                        .padding(.horizontal, 14)
                        .frame(minHeight: SelfwareMetrics.minTouchTarget)
                        .foregroundStyle(isSelected ? SelfwarePalette.canvas : SelfwarePalette.textPrimary)
                        .background(isSelected ? chipAccent : SelfwarePalette.panelAlt)
                        .overlay(
                            Capsule()
                                .strokeBorder(isSelected ? Color.clear : SelfwarePalette.hairline, lineWidth: 1)
                        )
                        .clipShape(Capsule())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("sw.appChip.\(app.appId)")
                }
            }
            .padding(.horizontal, SelfwareMetrics.screenPadding)
            .padding(.vertical, 8)
        }
        .background(SelfwarePalette.panel)
    }

    private var uiTestHeroCanvas: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: SelfwareMetrics.sectionSpacing) {
                let airGapStatus = coordinator.airGapStatus
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 8) {
                        HonestStatusBadge(
                            airGapStatus.heroLabel,
                            level: airGapStatus.heroLevel
                        )
                        .fixedSize(horizontal: true, vertical: false)
                        .accessibilityIdentifier("sw.hero.airGapBadge")
                        Spacer(minLength: 4)
                        HonestStatusBadge(
                            coordinator.activeComputeBackendLabel,
                            level: coordinator.isNeuralLiveActive ? .verified : .partial
                        )
                        .fixedSize(horizontal: true, vertical: false)
                    }
                    VStack(alignment: .leading, spacing: 6) {
                        HonestStatusBadge(
                            airGapStatus.heroLabel,
                            level: airGapStatus.heroLevel
                        )
                        .fixedSize(horizontal: true, vertical: false)
                        .accessibilityIdentifier("sw.hero.airGapBadge")
                        HonestStatusBadge(
                            coordinator.activeComputeBackendLabel,
                            level: coordinator.isNeuralLiveActive ? .verified : .partial
                        )
                        .fixedSize(horizontal: true, vertical: false)
                    }
                }

                VStack(spacing: 14) {
                    PhiMascotView(
                        mood: phiMood,
                        viseme: voiceEngine.currentViseme,
                        isListening: isListening,
                        isSpeaking: isSpeaking,
                        audioLevel: voiceEngine.audioLevel,
                        audioBands: voiceEngine.audioBands,
                        streamingTokenCount: coordinator.isMorphing ? coordinator.streamedTokenCount : 0,
                        thermalThrottled: coordinator.isThermalThrottled,
                        style: .hero,
                        onTap: {
                            SelfwareHaptics.tap()
                            toggleVoiceCapture()
                        }
                    )

                    VStack(spacing: 6) {
                        Text("Speak to become any app.")
                            .font(SelfwareTypography.screenTitle)
                            .foregroundStyle(SelfwarePalette.textPrimary)
                            .multilineTextAlignment(.center)
                        Text(
                            isListening
                                ? (voiceEngine.isLocalPcmOnly ? "Mic live · Tap Phi to stop" : "Listening on-device · Tap Phi to stop")
                                : "Encrypted, offline native apps — built by voice or text."
                        )
                        .font(SelfwareTypography.body)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                        .multilineTextAlignment(.center)
                    }

                    if isListening {
                        quickVoiceMorphChipBar
                    }

                    if hasActiveLiveMessage {
                        phiSpeechBubble
                    }
                }
                .selfwareCard(
                    background: SelfwarePalette.panel,
                    borderColor: (isListening ? SelfwarePalette.statusVerified : SelfwarePalette.hairline),
                    lineWidth: isListening ? 1.5 : 1,
                    padding: 20
                )

                VStack(alignment: .leading, spacing: SelfwareMetrics.elementSpacing) {
                    Text("STARTERS")
                        .font(SelfwareTypography.sectionLabel)
                        .foregroundStyle(SelfwarePalette.textMuted)

                    ForEach(SubstrateAppCoordinator.voiceExampleChips, id: \.self) { example in
                        exampleChipButton(example)
                    }
                }
            }
            .selfwareCenteredColumn(maxWidth: SelfwareMetrics.heroMaxColumnWidth)
            .padding(SelfwareMetrics.screenPadding)
            .padding(.bottom, 20)
        }
    }

    private var voiceCommandDock: some View {
        VStack(alignment: .leading, spacing: 8) {
            if coordinator.activeApp != nil || isListening || coordinator.isMorphing || hasActiveLiveMessage {
                voiceStateBanner
            }

            if isListening && coordinator.activeApp != nil {
                quickVoiceMorphChipBar
            } else if coordinator.activeApp != nil,
                      !isListening && !coordinator.isMorphing,
                      let liveJepa = coordinator.jepaReport,
                      !liveJepa.suggestions.isEmpty
            {
                JepaNextStepChipsBar(
                    report: liveJepa,
                    accentColor: coordinator.dynamicAccentColor
                ) { suggestion in
                    SelfwareHaptics.tap()
                    coordinator.handleUserInstruction(suggestion.voicePrompt)
                }
            }

            HStack(spacing: 10) {
                if coordinator.activeApp != nil {
                    dockedPhiCompanion
                } else {
                    Button {
                        SelfwareHaptics.tap()
                        toggleVoiceCapture()
                    } label: {
                        Image(systemName: isListening ? "stop.circle.fill" : "mic.circle.fill")
                            .font(.title2)
                            .foregroundStyle(isListening ? SelfwarePalette.statusVerified : coordinator.dynamicAccentColor)
                            .higTouchTarget()
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(isListening ? "Stop On-Device Voice Capture" : "Speak a Voice Morph Command")
                }

                TextField("Describe an app or edit…", text: $coordinator.typedInstruction)
                    .font(SelfwareTypography.body)
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .padding(.horizontal, 14)
                    .frame(minHeight: SelfwareMetrics.minTouchTarget)
                    .background(SelfwarePalette.panelAlt)
                    .overlay(
                        RoundedRectangle(cornerRadius: 12)
                            .strokeBorder(
                                isCommandFieldFocused ? coordinator.dynamicAccentColor : SelfwarePalette.hairline,
                                lineWidth: isCommandFieldFocused ? 1.5 : 1
                            )
                    )
                    .clipShape(RoundedRectangle(cornerRadius: 12))
                    .focused($isCommandFieldFocused)
                    .submitLabel(.send)
                    .onSubmit {
                        submitTypedInstruction()
                    }
                    .accessibilityIdentifier("sw.commandField")

                Button {
                    SelfwareHaptics.tap()
                    submitTypedInstruction()
                } label: {
                    #if os(macOS)
                    Label("Morph", systemImage: "arrow.up.circle.fill")
                        .font(.callout.weight(.semibold))
                    #else
                    Image(systemName: "arrow.up.circle.fill")
                        .font(.title2)
                        .higTouchTarget()
                    #endif
                }
                #if os(macOS)
                .buttonStyle(.borderedProminent)
                .keyboardShortcut(.return, modifiers: [.command])
                #endif
                .disabled(
                    coordinator.isMorphing
                        || coordinator.typedInstruction.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                )
                .tint(coordinator.dynamicAccentColor)
                .accessibilityLabel("Run Local Voice Morph Command")
                .accessibilityIdentifier("sw.morphSubmitButton")
            }
        }
        .padding(.horizontal, SelfwareMetrics.screenPadding)
        .padding(.vertical, 10)
        .background(SelfwarePalette.panel)
    }

    private var dockedPhiCompanion: some View {
        PhiMascotView(
            mood: phiMood,
            viseme: voiceEngine.currentViseme,
            isListening: isListening,
            isSpeaking: isSpeaking,
            audioLevel: voiceEngine.audioLevel,
            audioBands: voiceEngine.audioBands,
            streamingTokenCount: coordinator.isMorphing ? coordinator.streamedTokenCount : 0,
            thermalThrottled: coordinator.isThermalThrottled,
            style: .compact,
            size: 46,
            onTap: {
                SelfwareHaptics.tap()
                toggleVoiceCapture()
            }
        )
        #if os(macOS)
        .help(isListening ? "Stop On-Device Voice Capture" : "Tap Phi to speak a Voice Morph command strictly on-device")
        #endif
    }

    private func submitTypedInstruction() {
        let text = coordinator.typedInstruction.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, !coordinator.isMorphing else { return }
        coordinator.typedInstruction = ""
        coordinator.handleUserInstruction(text)
    }
}

/// Main SwiftUI Application entry point for the iOS Selfware Substrate app target.
/// Define `SELFWARE_IOS_APP_ENTRY` in the Xcode App target build settings to activate `@main`.
#if SELFWARE_IOS_APP_ENTRY
@main
#endif
public struct SelfwareSubstrateApp: App {
    @StateObject private var coordinator = SubstrateAppCoordinator()

    public init() {}

    public var body: some Scene {
        WindowGroup {
            SubstrateRootView(coordinator: coordinator)
        }
    }
}
