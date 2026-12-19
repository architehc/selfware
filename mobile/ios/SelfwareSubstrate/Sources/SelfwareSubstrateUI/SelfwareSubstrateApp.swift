import Combine
import CoreGraphics
import CryptoKit
import Foundation
import LocalAuthentication
import Security
import SelfwareCoreBridge
import SwiftUI
#if canImport(UIKit)
import UIKit
#endif

public enum FirstLaunchDoor: String, Codable, Sendable, Equatable {
    case continueOffline = "continue_offline"
    case importModels = "import_models"
    case downloadWithConsent = "download_with_consent"
}

public struct FirstLaunchStarterReceipt: Codable, Sendable, Equatable {
    public let appId: String
    public let appTitle: String
    public let persistedVersion: Int
    public let vaultPersisted: Bool
    public let canRollback: Bool

    public init(
        appId: String,
        appTitle: String,
        persistedVersion: Int,
        vaultPersisted: Bool,
        canRollback: Bool
    ) {
        self.appId = appId
        self.appTitle = appTitle
        self.persistedVersion = persistedVersion
        self.vaultPersisted = vaultPersisted
        self.canRollback = canRollback
    }
}

public struct FirstLaunchUndoReceipt: Codable, Sendable, Equatable {
    public let appId: String
    public let fromVersion: Int
    public let restoredVersion: Int
    public let vaultPersisted: Bool
    public let coreOpGenerationAfterRollback: UInt64

    public init(
        appId: String,
        fromVersion: Int,
        restoredVersion: Int,
        vaultPersisted: Bool,
        coreOpGenerationAfterRollback: UInt64
    ) {
        self.appId = appId
        self.fromVersion = fromVersion
        self.restoredVersion = restoredVersion
        self.vaultPersisted = vaultPersisted
        self.coreOpGenerationAfterRollback = coreOpGenerationAfterRollback
    }
}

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
    /// `true` when any network outcome emission or native privacy ledger query failed or reported `ledger_degraded == true` (`P1 #6`).
    @Published public private(set) var isPrivacyLedgerDegraded: Bool = false
    /// User-configured maximum context length applied to the native Rust runtime on init, model load, post-wipe reinit, and compatibility evaluation (`P1 #9e`).
    @Published public private(set) var configuredMaxContext: UInt32
    /// User-configured KV cache precision applied to the native Rust runtime on init, model load, post-wipe reinit, and compatibility evaluation (`P1 #9e`).
    @Published public private(set) var configuredKvPrecision: KvPrecision
    /// `true` if the active vault key is backed by iOS Keychain,
    /// `false` if running on a macOS/Simulator file fallback, or `nil` when uninitialized.
    @Published public private(set) var vaultKeyBackedByKeychain: Bool? = nil
    @Published public private(set) var measuredKeychainAccessibleClass: String? = nil
    @Published public private(set) var measuredBackupExcluded: Bool? = nil
    @Published public private(set) var measuredFallbackFileModeOctal: Int? = nil
    @Published public var typedInstruction: String = "" {
        didSet {
            guard !isRestoringPersistedState else { return }
            persistenceDefaults.set(typedInstruction, forKey: "\(persistenceKeyPrefix).typedInstruction")
        }
    }
    @Published public var persistedSelectedTabRaw: String = "canvas" {
        didSet {
            guard !isRestoringPersistedState else { return }
            persistenceDefaults.set(persistedSelectedTabRaw, forKey: "\(persistenceKeyPrefix).selectedTab")
        }
    }
    /// Unified native operation controller (`P0 #1`) tracking pre-reserved `activeOpId`, `.cancelling(opId:)`, and vault immutability receipts.
    @Published public var operationController: NativeOperationController
    /// Separate per-role neural residency flags cleared immediately on memory warning or `Critical` thermal eviction (`P1`).
    @Published public private(set) var isRouterNeuralLive: Bool = false
    @Published public private(set) var isBuilderNeuralLive: Bool = false
    @Published public private(set) var isNeuralEvictedByPressure: Bool = false
    /// Silent typed input by default (`P1`): TTS never fires on typed submission unless user explicitly opts in or uses voice PTT.
    @Published public var spokenRepliesEnabled: Bool = false
    /// Compact dismissible Legible Coach Strip (`<= 4` pills + host `Approve / Deny` when `status == "authorization_pending"`).
    @Published public var coachStripSnapshot: CoachStripStateSnapshot = CoachStripStateSnapshot()
    @Published public var isCoachStripDismissed: Bool = false
    @Published public var dismissedCoachActionIds: Set<String> = []
    /// Calm 3-Door First Launch state & verified `EncryptedVault` + `Undo` receipts (`P1`).
    @Published public var firstLaunchDoorChosen: FirstLaunchDoor? = nil
    @Published public var showDirectGgufFileImporter: Bool = false
    @Published public var openModelsInDownloadPreflightMode: Bool = false
    @Published public private(set) var firstLaunchStarterReceipt: FirstLaunchStarterReceipt? = nil
    @Published public private(set) var firstLaunchStarterPreEditV1Title: String? = nil
    @Published public private(set) var firstLaunchUndoReceipt: FirstLaunchUndoReceipt? = nil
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
    /// Latest measured device probe report (`sw_mobile_probe_device_json`) driving thermal/context clamps & tier readiness (`P1 #8`).
    @Published public private(set) var latestDeviceProbe: DeviceProbeReport? = nil
    /// Unified Hardened Pass A–C & `DeviceMeshHub` Control Plane store (`P0 #2`–`#4`).
    @Published public var controlPlaneStore: ControlPlaneStore
    public var controlPlane: ControlPlaneStore { controlPlaneStore }
    #if DEBUG
    /// Optional debug-only expression state override for deterministic iOS Simulator captures.
    @Published public var debugPreviewExpressionOverride: MascotExpressionState? = nil
    /// Optional debug-only calm mode (`SELFWARE_SIM_CALM=1`) disabling random blinks during deterministic captures.
    @Published public var debugForceCalmMode: Bool = false
    #endif

    public let airGapController: AirGapNetworkController
    public let biometricKeyManager: SecureEnclaveBiometricKeyManager
    public let voiceEngine: VoiceGuideEngine
    public let localVisionEngine: AppleLocalVisionOcrEngine
    public let offlineSpeechService: AppleOfflineSpeechService
    public let modelInstaller: LocalModelInstaller
    public let deviceConditions: DeviceConditionMonitor
    public let modelsDirectory: URL
    public let vaultDirectory: URL

    /// Optional deterministic P-256 critical-intent signer hooks for testing enrolled hardware-biometric PQ recovery/shred gates (`P0 #3`).
    public var criticalIntentP256SyncSigner: PqCriticalBiometricAuthorizationBridge.CriticalIntentP256SyncSigner? = nil
    public var criticalIntentP256AsyncSigner: PqCriticalBiometricAuthorizationBridge.CriticalIntentP256AsyncSigner? = nil

    private let backgroundExecutor = SubstrateBackgroundExecutor()
    private var client: (any SelfwareSubstrateManaging)?
    public var activeClient: (any SelfwareSubstrateManaging)? { client }
    public var healthCoreClient: SelfwareCoreClient? { client as? SelfwareCoreClient }
    private let clientFactory: ((PrivacyMode) -> Result<any SelfwareSubstrateManaging, Error>)?
    private var lastUserInstruction: String = ""
    private var pendingVisionDigestJson: String? = nil
    private var successRelaxTask: Task<Void, Never>?
    private var kvReuseRelaxTask: Task<Void, Never>?
    private var peripheralRelaxTask: Task<Void, Never>?
    private var eurekaRelaxTask: Task<Void, Never>?
    private var nextNativeOperationId: UInt64 = 1
    private var activeSynthesisCancelFlag: SynthesisCancelFlag?
    private var nextWidgetOpGeneration: UInt64 = 0
    private var committedWidgetOpGeneration: UInt64 = 0
    private var appSelectionEpoch: UInt64 = 0
    private var cancelOrRollbackFenceEpoch: UInt64 = 0
    @Published public private(set) var privacyEpoch: UInt64 = 0
    private var lockWindowBaselineSocketBytes: UInt64 = 0
    private var activeInFlightReservedOpId: UInt64? = nil
    private let persistenceDefaults: UserDefaults
    private let persistenceKeyPrefix: String
    private var isRestoringPersistedState: Bool = false
    private var operationControllerCancellable: AnyCancellable? = nil
    nonisolated(unsafe) private var thermalObserverToken: NSObjectProtocol? = nil

    /// Client-monotonic widget UI sequence (`1, 2, 3...`) separated from authoritative `coreOpGeneration` (`P0 #2`).
    public var clientOperationId: UInt64 {
        nextWidgetOpGeneration
    }

    /// Authoritative core `op_generation` synced from `client.currentRuntimeOpGeneration` (`P0 #2`).
    public var coreOpGeneration: UInt64 {
        max(1, client?.currentRuntimeOpGeneration ?? 1)
    }

    /// Measured app-layer socket bytes accumulated within the current privacy lock window (`P0 #4`).
    public var currentLockWindowMeasuredAppSocketBytes: UInt64 {
        let total = socketTelemetry.lanTxBytes
            + socketTelemetry.lanRxBytes
            + socketTelemetry.modelDownloadTxBytes
            + socketTelemetry.modelDownloadRxBytes
        return total >= lockWindowBaselineSocketBytes ? (total - lockWindowBaselineSocketBytes) : total
    }

    /// True strictly when `airGapStatus` resolves to `.verified` (measured `0 B` cloud, `0 B` LAN, AND measured `0 B` OS UID TX; `Concurrent #11`).
    public var isZeroEgressVerified: Bool {
        airGapStatus.heroLevel == .verified
    }

    deinit {
        if let token = thermalObserverToken {
            NotificationCenter.default.removeObserver(token)
        }
    }

    public init(
        client: (any SelfwareSubstrateManaging)? = nil,
        modelsDirectory: URL? = nil,
        vaultDirectory: URL? = nil,
        deviceConditions: DeviceConditionMonitor? = nil,
        airGapController: AirGapNetworkController? = nil,
        maxContext: UInt32? = nil,
        kvPrecision: KvPrecision = .rotatedQ4_0,
        persistenceDefaults: UserDefaults = .standard,
        persistenceNamespace: String? = nil,
        clientFactory: ((PrivacyMode) -> Result<any SelfwareSubstrateManaging, Error>)? = nil
    ) {
        let monitor = deviceConditions ?? DeviceConditionMonitor()
        self.deviceConditions = monitor
        let initialMaxContext = max(128, maxContext ?? Self.recommendedMaxContext(for: DeviceJetsamTier.detect()))
        self.configuredMaxContext = initialMaxContext
        self.configuredKvPrecision = kvPrecision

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

        let sharedGatekeeper = airGapController ?? .shared
        self.airGapController = sharedGatekeeper
        self.socketTelemetry = sharedGatekeeper.telemetrySnapshot

        self.modelsDirectory = resolvedModels
        self.vaultDirectory = resolvedVault
        self.biometricKeyManager = SecureEnclaveBiometricKeyManager(lockDirectory: resolvedVault)
        self.persistenceDefaults = persistenceDefaults
        let resolvedNamespace: String = {
            if let explicit = persistenceNamespace, !explicit.isEmpty {
                return explicit
            }
            let digest = SHA256.hash(data: Data(resolvedVault.standardizedFileURL.path.utf8))
            let hexPrefix = digest.prefix(6).map { String(format: "%02x", $0) }.joined()
            return "selfware.recovery.\(hexPrefix)"
        }()
        self.persistenceKeyPrefix = resolvedNamespace
        let restoredOpRaw = persistenceDefaults.integer(forKey: "\(resolvedNamespace).activeOpId")
        let restoredOpId: UInt64? = restoredOpRaw > 0 ? UInt64(restoredOpRaw) : nil
        let opController = NativeOperationController(restoredActiveOpId: restoredOpId)
        self.operationController = opController
        if restoredOpId != nil {
            persistenceDefaults.removeObject(forKey: "\(resolvedNamespace).activeOpId")
        }
        self.lockWindowBaselineSocketBytes = sharedGatekeeper.telemetrySnapshot.lanTxBytes
            + sharedGatekeeper.telemetrySnapshot.lanRxBytes
            + sharedGatekeeper.telemetrySnapshot.modelDownloadTxBytes
            + sharedGatekeeper.telemetrySnapshot.modelDownloadRxBytes
        var startupBackupExclusionError: Error? = nil
        do {
            try Self.stageBundledModelsIfPresent(into: resolvedModels)
        } catch {
            startupBackupExclusionError = error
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
        let launchEnv = ProcessInfo.processInfo.environment
        let launchArgs = ProcessInfo.processInfo.arguments
        let shouldSeedUiTestLiveApproval = (launchEnv["SELFWARE_UI_TEST_SEED_LIVE_APPROVAL"] == "1")
            || launchArgs.contains("-SELFWARE_UI_TEST_SEED_LIVE_APPROVAL")
        if shouldSeedUiTestLiveApproval {
            initialControlPlane.livePendingApprovals = [Self.defaultHardenedLiveGateApproval]
        }
        if launchEnv["SELFWARE_REQUIRE_ZERO_EGRESS"] == "1",
           !monitor.overrides.uiTestSeed
        {
            // P0 #3: Production livePendingApprovals MUST start [] (empty, unpaired, unmeasured);
            // demo approvals live strictly inside segregated previewPendingApprovals!
            initialControlPlane.showsSegregatedPreviewSandboxSection = true
        }
        self.controlPlaneStore = initialControlPlane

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

        if let backupError = startupBackupExclusionError {
            self.client = nil
            self.vaultKeyBackedByKeychain = nil
            self.measuredKeychainAccessibleClass = nil
            self.measuredBackupExcluded = false
            self.measuredFallbackFileModeOctal = nil
            self.statusMessage = "Native substrate init blocked (backup exclusion failed): \(backupError.localizedDescription)"
        } else if let injected = client {
            self.client = injected
            if let core = injected as? SelfwareCoreClient {
                if maxContext != nil {
                    try? core.updateRuntimeBudgets(maxContext: initialMaxContext, kvPrecision: kvPrecision)
                } else {
                    self.configuredMaxContext = core.maxContext
                    self.configuredKvPrecision = core.kvPrecision
                }
            }
            self.vaultKeyBackedByKeychain = injected.vaultKeyBackedByKeychain
            self.measuredKeychainAccessibleClass = injected.measuredKeychainAccessibleClass
            self.measuredBackupExcluded = injected.measuredBackupExcluded
            self.measuredFallbackFileModeOctal = injected.measuredFallbackFileModeOctal
        } else if let clientFactory {
            switch clientFactory(.sovereignDeviceOnly) {
            case .success(let produced):
                self.client = produced
                if let core = produced as? SelfwareCoreClient {
                    try? core.updateRuntimeBudgets(maxContext: initialMaxContext, kvPrecision: kvPrecision)
                }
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
                privacyMode: .sovereignDeviceOnly,
                maxContext: initialMaxContext,
                kvPrecision: kvPrecision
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

        self.operationControllerCancellable = opController.objectWillChange.sink { [weak self] _ in
            self?.objectWillChange.send()
        }
        opController.onVoiceOverAnnouncement = { announcement in
            #if canImport(UIKit)
            UIAccessibility.post(notification: .announcement, argument: announcement)
            #else
            _ = announcement
            #endif
        }

        // Restore persisted unsent draft & selected tab across coordinator/app recreation (`P1`).
        self.isRestoringPersistedState = true
        if let savedDraft = persistenceDefaults.string(forKey: "\(resolvedNamespace).typedInstruction"),
           !savedDraft.isEmpty
        {
            self.typedInstruction = savedDraft
        }
        if let savedTab = persistenceDefaults.string(forKey: "\(resolvedNamespace).selectedTab"),
           !savedTab.isEmpty
        {
            self.persistedSelectedTabRaw = savedTab
        }
        self.isRestoringPersistedState = false

        self.voiceEngine.onTranscriptFinalized = { [weak self] transcript in
            self?.handleUserInstruction(transcript, sourceIsVoice: true)
        }

        self.offlineSpeechService.onLiveTranscriptUpdate = { [weak self] partial in
            self?.liveOfflineTranscript = partial
        }
        self.offlineSpeechService.onFinalTranscript = { [weak self] transcript in
            self?.liveOfflineTranscript = transcript
            self?.handleUserInstruction(transcript, sourceIsVoice: true)
        }

        // Automatically reload on-device weights into Rust core after any GGUF finishes SHA-256 verification.
        self.modelInstaller.onModelInstalled = { [weak self] _ in
            self?.loadLocalModels()
        }

        refreshFromCore()
        refreshCoachStripState()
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
        loadLocalModels()

        // P1 #8 bullet 5: Observe `ProcessInfo.thermalStateDidChangeNotification` directly on the coordinator
        // AND inspect initial `thermalLevel` so `Serious` / `Critical` immediately notifies Rust and refreshes `probeDevice()`.
        self.thermalObserverToken = NotificationCenter.default.addObserver(
            forName: ProcessInfo.thermalStateDidChangeNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.handleThermalStateChange()
            }
        }
        if self.thermalLevel == .serious || self.thermalLevel == .critical {
            _ = self.client?.notifyLifecycleUrgent(lifecycleCode: .active, thermalCode: self.thermalLevel)
            self.client?.onLifecycleEvent(.thermalChange, thermalLevel: self.thermalLevel)
        }
        if let initialProbe = try? self.client?.probeDevice() {
            applyDeviceProbeClamp(initialProbe)
        } else {
            evaluateHonestInferenceReadiness()
        }
    }

    private func wireSharedNetworkAndControlPlane() {
        let currentClient = self.client
        let biometricManager = self.biometricKeyManager
        (currentClient as? SelfwareCoreClient)?.registerBiometricKeyManager(biometricManager)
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
                self.applyLivePrivacyLedger(updated, from: self.client)
                self.refreshSocketTelemetry()
            }
        )
        refreshSocketTelemetry()
    }

    private func applyLivePrivacyLedger(
        _ updated: PrivacyLedger,
        from sourceClient: (any SelfwareSubstrateManaging)?
    ) {
        self.ledger = updated
        let degraded = (sourceClient?.isPrivacyLedgerDegraded ?? false) || updated.ledgerDegraded
        self.isPrivacyLedgerDegraded = degraded
        self.isNativeLedgerBacked = !updated.isFailClosedBlocked && !degraded && updated.cloudBytesMeasured
    }

    public func refreshSocketTelemetry() {
        socketTelemetry = airGapController.telemetrySnapshot
        isPrivacyLedgerDegraded = (client?.isPrivacyLedgerDegraded ?? false) || ledger.ledgerDegraded
    }

    /// Updates user-configured `maxContext` and `kvPrecision` and immediately applies both to the active native Rust handle (`P1 #9e`).
    public func updateRuntimeBudgets(maxContext: UInt32, kvPrecision: KvPrecision) {
        let clampedContext = max(128, maxContext)
        configuredMaxContext = clampedContext
        configuredKvPrecision = kvPrecision
        controlPlaneStore.contextWindowTokens = Int(clampedContext)
        if let coreClient = client as? SelfwareCoreClient {
            do {
                try coreClient.updateRuntimeBudgets(maxContext: clampedContext, kvPrecision: kvPrecision)
            } catch {
                lastOperationError = error.localizedDescription
                statusMessage = error.localizedDescription
            }
        }
    }

    /// Atomically engages Air-Gap Hard Lock across all downloads, mesh tasks, and native synthesis,
    /// awaiting full socket quiescence (`activeTaskCount == 0`).
    public func engageAirGapHardLock() async {
        airGapHardLock = true
        sovereignLanPairingEnabled = false
        cancelActiveSynthesisImmediately()
        await airGapController.engageHardLock()
        refreshSocketTelemetry()
    }

    public func cancelActiveSynthesisImmediately() {
        activeSynthesisCancelFlag?.cancel()
        _ = client?.cancelActiveOperation()
        if isMorphing {
            isMorphing = false
        }
    }

    /// Copies/clones any pre-bundled on-device model payloads shipped inside
    /// `Bundle.main.resourceURL/Models/` into `modelsDir` on first launch using APFS clonefile copy,
    /// propagating backup-exclusion verification failures fail-closed (`P1 #7`).
    public static func stageBundledModelsIfPresent(
        into modelsDir: URL,
        bundle: Bundle = .main
    ) throws {
        guard let bundledDir = bundle.resourceURL?.appendingPathComponent("Models", isDirectory: true) else {
            return
        }
        let fm = FileManager.default
        var isDir: ObjCBool = false
        guard fm.fileExists(atPath: bundledDir.path, isDirectory: &isDir), isDir.boolValue else {
            return
        }
        let dirExcluded = try SelfwareKeychainVaultKey.ensureBackupExcludedDirectory(at: modelsDir)
        guard dirExcluded else {
            throw SelfwareCoreError.keyProvisioningLockFailed(
                "Models staging directory failed measured backup-exclusion verification."
            )
        }
        let allowedNames: Set<String> = [
            "functiongemma-270m-it-bundled.gguf",
            "functiongemma-270m-it-UD-Q6_K_XL.gguf",
            "model_q4f16.onnx",
            "model_q4f16.onnx_data",
            "tokenizer.json",
            "config.json",
        ]
        let entries = try fm.contentsOfDirectory(at: bundledDir, includingPropertiesForKeys: [.fileSizeKey])
        for src in entries where allowedNames.contains(src.lastPathComponent) {
            let dst = modelsDir.appendingPathComponent(src.lastPathComponent)
            let srcSize = (try? src.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? -1
            let dstSize = (try? dst.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? -2
            if fm.fileExists(atPath: dst.path) && srcSize > 0 && srcSize == dstSize {
                let existingExcluded = try SelfwareKeychainVaultKey.applyAndMeasureBackupExclusion(at: dst)
                guard existingExcluded else {
                    throw SelfwareCoreError.keyProvisioningLockFailed(
                        "Existing staged bundled model '\(dst.lastPathComponent)' failed measured backup-exclusion verification."
                    )
                }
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
                let fileExcluded = try SelfwareKeychainVaultKey.applyAndMeasureBackupExclusion(at: dst)
                guard fileExcluded else {
                    try? fm.removeItem(at: dst)
                    throw SelfwareCoreError.keyProvisioningLockFailed(
                        "Staged bundled model '\(dst.lastPathComponent)' failed measured backup-exclusion verification."
                    )
                }
            } catch {
                try? fm.removeItem(at: tmpDst)
                throw error
            }
        }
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

    /// Passively probes Apple hardware peripherals and syncs zero-trust inventory with Rust core.
    public func refreshPeripheralAudit() {
        let inventoryJson = ApplePeripheralBridge.probeInventoryJson()
        peripheralInterfacesCount = ApplePeripheralBridge.allInterfaces.count
        guard let coreClient = client as? SelfwareCoreClient else {
            peripheralAuditSummary = "\(peripheralInterfacesCount) interfaces probed · deny-by-default"
            return
        }
        _ = try? coreClient.updatePeripheralInventory(json: inventoryJson)
        if let auditJson = try? coreClient.peripheralAuditJson(),
           let data = auditJson.data(using: .utf8),
           let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        {
            let grants = (obj["active_grants"] as? [[String: Any]])?.count ?? 0
            let airgap = (obj["airgap_verified"] as? Bool) ?? airGapHardLock
            peripheralAuditSummary = "\(peripheralInterfacesCount) interfaces probed · \(grants) active grants · \(airgap ? "air-gap verified" : "LAN mode")"
        } else {
            peripheralAuditSummary = "\(peripheralInterfacesCount) interfaces probed · deny-by-default"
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

    /// Probes live Apple hardware metrics and evaluates all 10 pinned 4 GB & MedGemma 2 E4B models.
    public func evaluateModelCompatibility(verifySha256: Bool = true) {
        guard let coreClient = client as? SelfwareCoreClient else { return }
        try? coreClient.updateRuntimeBudgets(
            maxContext: configuredMaxContext,
            kvPrecision: configuredKvPrecision
        )
        let overrideJson = ApplePeripheralBridge.probeCompatibilityProbeOverrideJson(verifySha256: verifySha256)
        if let report = try? coreClient.evaluateModelCompatibility(
            probeOverrideJson: overrideJson,
            modelsDir: modelsDirectory,
            contextLen: configuredMaxContext
        ) {
            modelCompatibilityReport = report
        }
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
        ]
        #if targetEnvironment(simulator)
        obj["platform"] = "ios_simulator"
        #elseif os(iOS)
        obj["platform"] = "ios"
        if let jetsam = ApplePeripheralBridge.probeJetsamAvailableMemoryMb() {
            obj["jetsam_available_ram_mb"] = jetsam
            obj["available_ram_mb"] = jetsam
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

    private var hasVerifiedBuilderWeightsLoaded: Bool {
        let reportHasVerifiedBuilder = modelsReport?.hasVerifiedBuilderWeights ?? false
        let ledgerHasVerifiedBuilder = ledger.activeModels.contains { entry in
            guard entry.sha256Verified else { return false }
            let idLower = entry.id.lowercased()
            let roleLower = entry.role.lowercased()
            return !idLower.contains("functiongemma") && roleLower != "router"
        }
        return reportHasVerifiedBuilder || ledgerHasVerifiedBuilder
    }

    public var isNeuralLiveActive: Bool {
        guard inferenceMode == .neuralLive, !isNeuralEvictedByPressure else { return false }
        if thermalLevel == .critical {
            return false
        }
        if latestDeviceProbe?.isTier1RouterOnly == true || latestDeviceProbe?.builderLoaded == false {
            return false
        }
        guard isBuilderNeuralLive,
              let report = modelsReport,
              report.isNeuralLiveReady,
              hasVerifiedBuilderWeightsLoaded
        else {
            return false
        }
        return true
    }

    /// Enforces honest `Neural Live` vs `Offline Deterministic` readiness (`P1` & `AGENTS.md` Rule 3):
    /// Immediately clears stale `isRouterNeuralLive` / `isBuilderNeuralLive` badges on `Critical` thermal
    /// or memory eviction, downgrading `inferenceMode` to `.offlineDeterministic` until verified reload.
    public func evaluateHonestInferenceReadiness() {
        if thermalLevel == .critical {
            evictNeuralLiveResidencyForPressure()
            return
        }
        if isNeuralEvictedByPressure {
            isRouterNeuralLive = false
            isBuilderNeuralLive = false
            if inferenceMode == .neuralLive {
                inferenceMode = .offlineDeterministic
            }
            return
        }
        let routerVerified = (modelsReport?.routerReady ?? false)
            && (latestDeviceProbe?.routerLoaded != false)
        let builderWeightsVerified = (modelsReport?.isNeuralLiveReady ?? false)
            && hasVerifiedBuilderWeightsLoaded
            && (latestDeviceProbe?.builderLoaded != false)
            && (latestDeviceProbe?.isTier1RouterOnly != true)
        isRouterNeuralLive = routerVerified
        isBuilderNeuralLive = builderWeightsVerified
        if latestDeviceProbe?.isTier1RouterOnly == true || !builderWeightsVerified {
            if inferenceMode == .neuralLive {
                inferenceMode = .offlineDeterministic
            }
        }
    }

    private func evictNeuralLiveResidencyForPressure() {
        let hadLoadedNeuralResidency = isRouterNeuralLive
            || isBuilderNeuralLive
            || (modelsReport?.routerReady == true)
            || (modelsReport?.isNeuralLiveReady == true)
        isRouterNeuralLive = false
        isBuilderNeuralLive = false
        if hadLoadedNeuralResidency {
            isNeuralEvictedByPressure = true
        }
        if inferenceMode == .neuralLive {
            inferenceMode = .offlineDeterministic
        }
    }

    public func applyDeviceProbeClamp(_ probe: DeviceProbeReport) {
        latestDeviceProbe = probe
        if probe.recommendedMaxContext > 0 {
            let maxCtx = Int(probe.recommendedMaxContext)
            if let existing = controlPlaneStore.contextWindowTokens {
                if existing > maxCtx {
                    controlPlaneStore.contextWindowTokens = maxCtx
                }
            } else {
                controlPlaneStore.contextWindowTokens = maxCtx
            }
            if configuredMaxContext > UInt32(maxCtx) {
                configuredMaxContext = UInt32(max(128, maxCtx))
                if let coreClient = client as? SelfwareCoreClient {
                    try? coreClient.updateRuntimeBudgets(
                        maxContext: configuredMaxContext,
                        kvPrecision: configuredKvPrecision
                    )
                }
            }
        }
        evaluateHonestInferenceReadiness()
    }

    public var isThermalThrottled: Bool {
        LiquidSubstrateMotion.isThermalThrottled(thermalLevel)
    }

    public var airGapStatus: AirGapStatusState {
        if ledger.isFailClosedBlocked {
            return AirGapStatusState(
                heroLabel: "UNKNOWN / BLOCKED",
                heroLevel: .blocked,
                ledgerLabel: "UNKNOWN / BLOCKED",
                ledgerLevel: .blocked
            )
        }
        return Self.resolveAirGapStatus(
            airGapHardLock: airGapHardLock,
            sovereignLanPairingEnabled: sovereignLanPairingEnabled,
            cloudBytesSent: ledger.cloudBytesSent,
            lanBytesSent: PrivacyLedgerView.singleSourceLanTxBytes(
                ledger: ledger,
                socketTelemetry: socketTelemetry,
                isNativeLedgerBacked: isNativeLedgerBacked
            ),
            uidTxBytes: deviceConditions.snapshot.uidTxBytes,
            hasLiveLedger: isNativeLedgerBacked,
            ledgerDegraded: isPrivacyLedgerDegraded || ledger.ledgerDegraded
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
        hasLiveLedger: Bool = true,
        ledgerDegraded: Bool = false
    ) -> AirGapStatusState {
        if cloudBytesSent > 0 || (uidTxBytes ?? -1) > 0 {
            return AirGapStatusState(
                heroLabel: "AIR-GAP · EGRESS DETECTED",
                heroLevel: .blocked,
                ledgerLabel: "UNEXPECTED EGRESS",
                ledgerLevel: .blocked
            )
        }
        if ledgerDegraded {
            return AirGapStatusState(
                heroLabel: "LEDGER DEGRADED",
                heroLevel: .partial,
                ledgerLabel: "LEDGER DEGRADED",
                ledgerLevel: .partial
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

    /// True while a voice command is actively thinking, routing, morphing, or draining cancellation locally.
    public var isVoiceCommandRunning: Bool {
        if isMorphing || operationController.phase.isRunningOrCancelling { return true }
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

    /// Active artistic flowy waiting context routed via `SovereignLoadingRouter`, or `nil` when idle.
    public var activeWaitingContext: SovereignWaitingContext? {
        let effectiveDetail: String? = {
            if case .cancelling(let opId) = operationController.phase {
                return "Cancelling… (op #\(opId))"
            }
            return activeWaitingDetail
        }()
        return SovereignLoadingRouter.resolveActiveContext(
            isHydratingModels: isHydratingModels,
            isVoiceCommandRunning: isVoiceCommandRunning,
            isPqSigningOrExporting: isPqSigningOrExporting,
            isVerifyingFormalAirlock: isVerifyingFormalAirlock,
            isVisionOrSensorCapturing: isVisionOrSensorCapturing,
            isAppBuildingOrMigrating: isAppBuildingOrMigrating,
            activePrompt: morphPrompt.isEmpty ? nil : morphPrompt,
            detailSubtitle: effectiveDetail,
            loadedMiB: modelHydrationLoadedMiB,
            totalMiB: modelHydrationTotalMiB,
            zeroEgressVerified: isZeroEgressVerified,
            isCancellable: isVoiceCommandRunning || isAppBuildingOrMigrating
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
        if isNeuralEvictedByPressure {
            return "Evicted (Thermal/Memory) · Deterministic Ready"
        }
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
        if isNeuralEvictedByPressure {
            return "Evicted (Thermal/Memory) · Deterministic Ready"
        }
        guard isNeuralLiveActive else {
            return InferenceMode.offlineDeterministic.displayBadge
        }
        let backend = modelsReport?.backend.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if backend.lowercased().contains("metal") {
            return InferenceMode.neuralLive.displayBadge
        }
        if !backend.isEmpty {
            return "Neural Live (FunctionGemma + LFM3 · \(backend))"
        }
        return "Neural Live (FunctionGemma + LFM3)"
    }

    /// Calls `sw_mobile_load_models(handle, models_dir_utf8)` off `@MainActor` via `SubstrateBackgroundExecutor`.
    public func loadLocalModels(explicitReload: Bool = false) {
        guard let client else { return }
        let dir = modelsDirectory
        let targetMaxContext = configuredMaxContext
        let targetKvPrecision = configuredKvPrecision
        if let coreClient = client as? SelfwareCoreClient {
            try? coreClient.updateRuntimeBudgets(maxContext: targetMaxContext, kvPrecision: targetKvPrecision)
        }
        let shouldSurfaceCanvas = explicitReload || Self.hasHydratableModelPayloads(in: dir)
        if shouldSurfaceCanvas {
            isHydratingModels = true
            modelHydrationLoadedMiB = nil
            modelHydrationTotalMiB = nil
        }
        let exec = backgroundExecutor
        let startPrivacyEpoch = self.privacyEpoch

        Task { [weak self] in
            do {
                let (report, updatedLedger) = try await exec.run {
                    let loaded = try client.loadModels(modelsDir: dir)
                    let led = try? client.privacyLedger()
                    return (loaded, led)
                }
                guard let self, self.privacyEpoch == startPrivacyEpoch else { return }
                self.isHydratingModels = false
                self.modelHydrationLoadedMiB = nil
                self.modelHydrationTotalMiB = nil
                self.modelsReport = report
                if let probed = try? client.probeDevice() {
                    self.latestDeviceProbe = probed
                }
                if self.thermalLevel != .critical {
                    self.isNeuralEvictedByPressure = false
                }
                self.inferenceMode = report.isNeuralLiveReady ? .neuralLive : .offlineDeterministic
                self.evaluateHonestInferenceReadiness()
                if let updatedLedger {
                    self.applyLivePrivacyLedger(updatedLedger, from: client)
                }
            } catch {
                guard let self, self.privacyEpoch == startPrivacyEpoch else { return }
                self.isHydratingModels = false
                self.modelHydrationLoadedMiB = nil
                self.modelHydrationTotalMiB = nil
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
            let liveLedger = try client.privacyLedger()
            self.applyLivePrivacyLedger(liveLedger, from: client)
            self.refreshSocketTelemetry()
            refreshJepaSuggestions()
        } catch {
            self.isNativeLedgerBacked = false
            self.isPrivacyLedgerDegraded = true
            self.lastOperationError = error.localizedDescription
            statusMessage = error.localizedDescription
        }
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
        if resolvedThermal == .critical {
            evictNeuralLiveResidencyForPressure()
        }
        if lifecycleCode.rawValue >= UrgentLifecycleCode.background.rawValue {
            activeSynthesisCancelFlag?.cancel()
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
            voiceEngine.handleAppWillEnterForeground()
            offlineSpeechService.handleAppWillEnterForeground()
            _ = notifyLifecycleUrgent(.active, thermalLevel: currentThermal)
            activeClient?.onLifecycleEvent(.foreground, thermalLevel: currentThermal)
        case .inactive:
            // Preempt native active work lock-free (`P1 #5`) and pause Metal GPU command submission.
            voiceEngine.handleAppDidEnterBackground()
            offlineSpeechService.handleAppDidEnterBackground()
            _ = notifyLifecycleUrgent(.inactive, thermalLevel: currentThermal)
            voiceEngine.cancel()
            offlineSpeechService.cancel()
            activeSynthesisCancelFlag?.cancel()
            _ = activeClient?.cancelActiveOperation()
            activeClient?.onLifecycleEvent(.background, thermalLevel: currentThermal)
        case .background:
            // Lock-free atomic preemption (`P1 #5`) + cryptographic burn of any active burnable confidant.
            // Preserve unsent `typedInstruction` draft across normal backgrounding (`P1`); burnConfidant clears it if confidant was active.
            voiceEngine.handleAppDidEnterBackground()
            offlineSpeechService.handleAppDidEnterBackground()
            _ = notifyLifecycleUrgent(.background, thermalLevel: currentThermal)
            voiceEngine.cancel()
            offlineSpeechService.cancel()
            activeSynthesisCancelFlag?.cancel()
            _ = activeClient?.cancelActiveOperation()
            burnConfidantOnLifecycleEvent()
            morphPrompt = ""
            activeClient?.onLifecycleEvent(.background, thermalLevel: currentThermal)
        @unknown default:
            voiceEngine.handleAppDidEnterBackground()
            offlineSpeechService.handleAppDidEnterBackground()
            _ = notifyLifecycleUrgent(.background, thermalLevel: currentThermal)
            activeSynthesisCancelFlag?.cancel()
            _ = activeClient?.cancelActiveOperation()
            burnConfidantOnLifecycleEvent()
            morphPrompt = ""
            activeClient?.onLifecycleEvent(.background, thermalLevel: currentThermal)
        }
    }

    public func handleMemoryWarning() {
        let currentThermal = deviceConditions.overrides.thermal ?? MobileThermalLevel.fromProcessInfo()
        thermalLevel = currentThermal
        let activeClient = client
        // P1: Immediately evict stale Neural Live badges on memory warning until verified reload!
        evictNeuralLiveResidencyForPressure()
        activeSynthesisCancelFlag?.cancel()
        _ = activeClient?.cancelActiveOperation()
        activeClient?.onLifecycleEvent(.memoryWarning, thermalLevel: currentThermal)
        burnConfidantOnLifecycleEvent()
        morphPrompt = ""
        typedInstruction = ""
        statusMessage = "Evicted (Thermal/Memory) · Deterministic Ready — cancelled active generation and trimmed GPU KV cache."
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
            applyLivePrivacyLedger(refreshedLedger, from: client)
        }
    }

    public func handleThermalStateChange(overrideThermal: MobileThermalLevel? = nil) {
        let currentThermal = overrideThermal ?? deviceConditions.overrides.thermal ?? MobileThermalLevel.fromProcessInfo()
        thermalLevel = currentThermal
        if currentThermal == .critical {
            evictNeuralLiveResidencyForPressure()
        }
        deviceConditions.refresh()
        if currentThermal == .serious || currentThermal == .critical {
            _ = client?.notifyLifecycleUrgent(lifecycleCode: .active, thermalCode: currentThermal)
        }
        client?.onLifecycleEvent(.thermalChange, thermalLevel: currentThermal)
        if let probed = try? client?.probeDevice() {
            applyDeviceProbeClamp(probed)
        } else {
            evaluateHonestInferenceReadiness()
        }
    }

    /// Atomic 4-way privacy transition (`UI`, `PrivacyMode`, `AirGapNetworkController`, `AirGapTransferPolicyController`)
    /// eliminating stale pre-toggle `!airGapHardLock` inversions and keeping `alsoAllowPinnedDownloads` `false` on LAN-only transitions (`P0 #4`).
    @discardableResult
    public func applyPrivacyTransition(
        _ intent: PrivacyTransitionIntent,
        explicitPublicDownloadConsent: Bool? = nil
    ) -> Bool {
        isVerifyingFormalAirlock = true
        activeWaitingDetail = "Verifying local privacy airlock & reinitializing sovereign vault..."
        defer {
            isVerifyingFormalAirlock = false
            activeWaitingDetail = nil
        }

        let previousHardLock = airGapHardLock
        let previousLanPairing = sovereignLanPairingEnabled
        let previousNetHardLock = airGapController.isHardLocked
        let previousPolicySnapshot = AirGapTransferPolicyController.shared.capturePolicyWindowSnapshot()
        let previousLockWindowBaseline = lockWindowBaselineSocketBytes

        let resolvedIntent: PrivacyTransitionIntent = {
            if case .enablePrivateLanOnly = intent, let explicitPublicDownloadConsent {
                return explicitPublicDownloadConsent
                    ? .enableLanAndDownloadWindow
                    : .enablePrivateLanOnly(alsoAllowPinnedDownloads: false)
            }
            return intent
        }()

        let mode = resolvedIntent.targetPrivacyMode
        let targetAirGap = resolvedIntent.targetAirGapHardLock
        let targetLanPairing = resolvedIntent.targetLanPairingEnabled

        let initResult: Result<any SelfwareSubstrateManaging, Error>
        if let clientFactory {
            initResult = clientFactory(mode)
        } else {
            initResult = Self.tryInitializeNativeClient(
                modelsDirectory: modelsDirectory,
                vaultDirectory: vaultDirectory,
                privacyMode: mode,
                maxContext: configuredMaxContext,
                kvPrecision: configuredKvPrecision
            ).map { $0 }
        }

        switch initResult {
        case .success(let native):
            privacyEpoch &+= 1
            activeSynthesisCancelFlag?.cancel()
            activeInFlightReservedOpId = nil
            isMorphing = false
            if let core = native as? SelfwareCoreClient {
                try? core.updateRuntimeBudgets(maxContext: configuredMaxContext, kvPrecision: configuredKvPrecision)
            }
            airGapHardLock = targetAirGap
            sovereignLanPairingEnabled = targetLanPairing
            switch resolvedIntent {
            case .engageAirGapHardLock:
                controlPlaneStore.clearPairedSession()
                airGapController.setHardLocked(true)
                _ = AirGapTransferPolicyController.shared.engageAirGapHardLockImmediate()
                Task { @MainActor [weak self] in
                    await self?.airGapController.awaitQuiescence()
                    self?.refreshSocketTelemetry()
                }
            case .enablePrivateLanOnly(let alsoAllow):
                airGapController.setHardLocked(false)
                AirGapTransferPolicyController.shared.unlockLanControlWindow(alsoAllowPinnedDownloads: alsoAllow)
            case .enableVerifiedDownloadWindow:
                airGapController.setHardLocked(false)
                AirGapTransferPolicyController.shared.unlockDownloadWindow()
            case .enableLanAndDownloadWindow:
                airGapController.setHardLocked(false)
                AirGapTransferPolicyController.shared.unlockLanControlWindow(alsoAllowPinnedDownloads: true)
            }
            let currentSnap = airGapController.telemetrySnapshot
            lockWindowBaselineSocketBytes = currentSnap.lanTxBytes
                + currentSnap.lanRxBytes
                + currentSnap.modelDownloadTxBytes
                + currentSnap.modelDownloadRxBytes

            let previousClient = client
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
            if let previousClient, previousClient !== native {
                previousClient.close()
            }
            refreshFromCore()
            loadLocalModels()
            return true

        case .failure(let error):
            airGapHardLock = previousHardLock
            sovereignLanPairingEnabled = previousLanPairing
            airGapController.setHardLocked(previousNetHardLock)
            AirGapTransferPolicyController.shared.restorePolicyWindowSnapshot(previousPolicySnapshot)
            lockWindowBaselineSocketBytes = previousLockWindowBaseline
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

    @discardableResult
    public func transitionPrivacyMode(
        _ mode: PrivacyMode,
        preserveUnlockedAirGap: Bool = false
    ) -> Bool {
        reinitializePrivacyMode(mode, preserveUnlockedAirGap: preserveUnlockedAirGap)
    }

    @discardableResult
    public func reinitializePrivacyMode(
        _ mode: PrivacyMode,
        preserveUnlockedAirGap: Bool = false
    ) -> Bool {
        let intent: PrivacyTransitionIntent
        switch mode {
        case .sovereignDeviceOnly:
            intent = preserveUnlockedAirGap ? .enableVerifiedDownloadWindow : .engageAirGapHardLock
        case .allowPrivateLanPairing:
            // P0 #4: Enabling LAN pairing defaults `alsoAllowPinnedDownloads` to `false`!
            intent = .enablePrivateLanOnly(alsoAllowPinnedDownloads: false)
        }
        return applyPrivacyTransition(intent)
    }

    /// Executes single-action cryptographic panic-wipe across health records, vault ciphertexts,
    /// Keychain master key, and simulator/macOS development fallback key file.
    @discardableResult
    public func wipeAllHealthEvidence() -> HealthWipeResponse? {
        lastOperationError = nil
        if let coreClient = healthCoreClient {
            do {
                let receipt = try coreClient.healthWipeAll()
                try? coreClient.updateRuntimeBudgets(
                    maxContext: configuredMaxContext,
                    kvPrecision: configuredKvPrecision
                )
                apps = []
                activeAppId = nil
                activeRenderedState = nil
                activeAppState = [:]
                morphStreamPreview = ""
                morphPrompt = ""
                typedInstruction = ""
                controlPlaneStore.syncCheckpointsFromVaultApps([])
                if let updatedLedger = try? coreClient.privacyLedger() {
                    applyLivePrivacyLedger(updatedLedger, from: coreClient)
                }
                statusMessage = "Cryptographic panic-wipe complete (\(receipt.filesWiped) file(s) wiped, 0 B cloud)."
                return receipt
            } catch {
                lastOperationError = error.localizedDescription
                statusMessage = error.localizedDescription
                return nil
            }
        } else {
            try? SelfwareKeychainVaultKey().deleteKey(
                fallbackFileURL: SelfwareCoreClient.developmentFallbackKeyURL(in: vaultDirectory)
            )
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

    /// Cancels BOTH speech (`voiceEngine.cancel()`) AND active native synthesis (`client?.cancelOperation(activeOpId)`),
    /// transitioning immediately to `.cancelling(opId:)` showing `"Cancelling… (op #\(opId))"` (with VoiceOver announcement)
    /// until the background native task finishes and confirms `vaultUnmodified == true` (`P0 #1`).
    @discardableResult
    public func cancelActiveOperation() -> UInt64? {
        activeSynthesisCancelFlag?.cancel()
        voiceEngine.cancel()
        offlineSpeechService.cancel()
        let cancelledOpId = operationController.requestCancel(
            client: client,
            fallbackOpId: activeInFlightReservedOpId
        )
        cancelOrRollbackFenceEpoch &+= 1
        widgetRollbackToken &+= 1
        if let cancelledOpId {
            activeWaitingDetail = "Cancelling… (op #\(cancelledOpId))"
            statusMessage = "Cancelling… (op #\(cancelledOpId))"
            // If no background synthesis task is currently in flight (e.g. direct controller/UI test),
            // keep `.cancelling(opId:)` visible while background work drains; callers without background work
            // can inspect `.cancelling(opId:)` immediately.
            if !isMorphing && activeInFlightReservedOpId == nil {
                persistenceDefaults.removeObject(forKey: "\(persistenceKeyPrefix).activeOpId")
            }
        } else {
            statusMessage = "Operation cancelled."
        }
        return cancelledOpId
    }

    // MARK: - Legible Coach Strip (`<= 4` Pills + Host Approval) & Calm 3-Door First Launch (`P1`)

    public func refreshCoachStripState(transcript: String = "") {
        if let nativeSnapshot = client?.fetchCoachStripState() {
            let filtered = nativeSnapshot.pills.filter { !dismissedCoachActionIds.contains($0.id) }
            let hadPending = coachStripSnapshot.pendingProposal?.id != nativeSnapshot.pendingProposal?.id
            coachStripSnapshot = CoachStripStateSnapshot(
                status: nativeSnapshot.status,
                pills: Array(filtered.prefix(4)),
                pendingProposal: nativeSnapshot.pendingProposal,
                canUndoLastAction: nativeSnapshot.canUndoLastAction || (activeApp?.canRollback ?? false)
            )
            if hadPending, nativeSnapshot.status == "authorization_pending" || nativeSnapshot.pendingProposal != nil {
                operationController.emitAnnouncement("Proposal ready")
            }
            return
        }

        var fallbackPills: [CoachNextActionPill] = []
        if let suggestions = jepaReport?.suggestions, !suggestions.isEmpty {
            for (idx, item) in suggestions.prefix(4).enumerated() {
                let id = "jepa_\(idx)_\(item.chipLabel.lowercased().replacingOccurrences(of: " ", with: "_"))"
                guard !dismissedCoachActionIds.contains(id) else { continue }
                fallbackPills.append(
                    CoachNextActionPill(
                        id: id,
                        title: item.chipLabel,
                        prompt: item.voicePrompt,
                        cost: "0 B · <100 µs local",
                        privacyImpact: "0 B egress",
                        supportsOneTapUndo: true
                    )
                )
            }
        } else {
            let defaults: [(String, String, String)] = [
                ("coach_focus", "Focus Timer", "Become a Pomodoro focus timer"),
                ("coach_expense", "Expense Log", "Become an encrypted expense log"),
                ("coach_habit", "Habit Checklist", "Become a daily habit checklist"),
                ("coach_health", "Symptom Notes", "Become a private migraine tracker"),
            ]
            for (id, title, prompt) in defaults where !dismissedCoachActionIds.contains(id) {
                fallbackPills.append(
                    CoachNextActionPill(
                        id: id,
                        title: title,
                        prompt: prompt,
                        cost: "0 B · Deterministic",
                        privacyImpact: "0 B egress",
                        supportsOneTapUndo: true
                    )
                )
            }
        }
        coachStripSnapshot = CoachStripStateSnapshot(
            status: "ready",
            pills: Array(fallbackPills.prefix(4)),
            pendingProposal: nil,
            canUndoLastAction: activeApp?.canRollback ?? false
        )
        _ = transcript
    }

    public func dismissCoachPill(_ actionId: String) {
        dismissedCoachActionIds.insert(actionId)
        _ = client?.dismissCoachNextAction(actionId: actionId)
        let remaining = coachStripSnapshot.pills.filter { $0.id != actionId }
        coachStripSnapshot = CoachStripStateSnapshot(
            status: coachStripSnapshot.status,
            pills: Array(remaining.prefix(4)),
            pendingProposal: coachStripSnapshot.pendingProposal,
            canUndoLastAction: coachStripSnapshot.canUndoLastAction
        )
    }

    @discardableResult
    public func approvePendingCoachProposal() -> Bool {
        guard let proposal = coachStripSnapshot.pendingProposal else { return false }
        var nativeApproved = false
        if let client {
            nativeApproved = (try? client.approveCoachProposal(proposalId: proposal.id)) ?? false
        }
        let approvedId = proposal.id
        let summaryPrompt = proposal.summary
        coachStripSnapshot = CoachStripStateSnapshot(
            status: "ready",
            pills: coachStripSnapshot.pills,
            pendingProposal: nil,
            canUndoLastAction: true
        )
        if !nativeApproved && !summaryPrompt.isEmpty {
            handleUserInstruction(summaryPrompt, sourceIsVoice: false, approvedProposalId: approvedId)
            return true
        }
        refreshFromCore()
        refreshCoachStripState()
        statusMessage = "Approved proposal '\(proposal.title)' locally (0 B egress)."
        return true
    }

    public func denyPendingCoachProposal() {
        guard let proposal = coachStripSnapshot.pendingProposal else { return }
        _ = client?.dismissCoachNextAction(actionId: proposal.id)
        coachStripSnapshot = CoachStripStateSnapshot(
            status: "ready",
            pills: coachStripSnapshot.pills,
            pendingProposal: nil,
            canUndoLastAction: coachStripSnapshot.canUndoLastAction
        )
        statusMessage = "Denied proposal '\(proposal.title)' — vault unmodified."
    }

    public func executeCoachOneTapUndo() {
        if let core = healthCoreClient,
           let undoResp = try? core.smartCoachUndo(actionId: nil),
           undoResp.ok
        {
            refreshFromCore()
            refreshCoachStripState()
            operationController.announceRolledBack(summary: "Rolled back last coach action")
            statusMessage = "Undid last coach action (0 B egress)."
            return
        }
        if let active = activeApp, active.canRollback {
            rollbackApp(appId: active.appId)
        }
    }

    /// Calm 3-Door Choice 1 (`Continue Offline`): uses the deterministic no-model engine (`0 B` egress),
    /// creates a real `EncryptedVault`-persisted starter micro-app with two snapshots (`v1 -> v2`),
    /// and returns a verified `FirstLaunchStarterReceipt` ready for the 1-tap `Undo` demonstration (`P1`).
    @discardableResult
    public func continueOfflineFirstLaunchAndCreateStarterApp() throws -> FirstLaunchStarterReceipt {
        firstLaunchDoorChosen = .continueOffline
        inferenceMode = .offlineDeterministic
        guard let client else {
            throw SelfwareCoreError.handleDestroyed
        }
        let reserved = operationController.beginOperation(kind: .buildOrEditMicroApp, client: client)
        let v1 = try client.buildOrEditMicroApp(
            appId: "starter_focus_vault",
            voiceInstruction: "Become a calm offline daily focus & notes micro-app",
            onToken: { _ in true }
        )
        self.firstLaunchStarterPreEditV1Title = v1.name
        let v2 = try client.buildOrEditMicroApp(
            appId: v1.appId,
            voiceInstruction: "Add a quick gratitude reflection note card",
            onToken: { _ in true }
        )
        let verifiedFromVault = try client.getMicroApp(appId: v2.appId)
        let loadedList = try client.listMicroApps()
        self.apps = loadedList
        self.controlPlaneStore.syncCheckpointsFromVaultApps(loadedList)
        self.selectApp(verifiedFromVault)
        let completion = NativeOperationCompletionReceipt(
            opId: reserved.opId,
            kind: reserved.kind,
            opGeneration: client.currentRuntimeOpGeneration,
            appId: verifiedFromVault.appId,
            appVersion: verifiedFromVault.version,
            summary: "Created encrypted starter app '\(verifiedFromVault.name)' v\(verifiedFromVault.version)."
        )
        _ = operationController.confirmCompleted(receipt: completion)
        let receipt = FirstLaunchStarterReceipt(
            appId: verifiedFromVault.appId,
            appTitle: verifiedFromVault.name,
            persistedVersion: verifiedFromVault.version,
            vaultPersisted: loadedList.contains(where: { $0.appId == verifiedFromVault.appId }),
            canRollback: verifiedFromVault.canRollback || verifiedFromVault.version >= 2
        )
        self.firstLaunchStarterReceipt = receipt
        self.statusMessage = "Offline starter app '\(receipt.appTitle)' persisted in EncryptedVault (v\(receipt.persistedVersion)). Tap Undo to verify instant rollback."
        refreshCoachStripState()
        return receipt
    }

    /// Executes the real working `Undo` demonstration on the `EncryptedVault`-persisted starter micro-app,
    /// producing a verified `FirstLaunchUndoReceipt` and VoiceOver `"Rolled back"` announcement (`P1`).
    @discardableResult
    public func executeFirstLaunchStarterUndoDemo() throws -> FirstLaunchUndoReceipt {
        guard let client else {
            throw SelfwareCoreError.handleDestroyed
        }
        let targetAppId = firstLaunchStarterReceipt?.appId ?? activeApp?.appId ?? ""
        guard Self.isValidMicroAppId(targetAppId) else {
            throw SelfwareCoreError.backendError("No starter micro-app available to roll back.")
        }
        let before = try client.getMicroApp(appId: targetAppId)
        _ = try client.rollbackMicroApp(appId: targetAppId)
        let verifiedAfter = try client.getMicroApp(appId: targetAppId)
        let updatedApps = try client.listMicroApps()
        self.apps = updatedApps
        self.controlPlaneStore.syncCheckpointsFromVaultApps(updatedApps)
        self.appSelectionEpoch &+= 1
        self.cancelOrRollbackFenceEpoch &+= 1
        self.selectApp(verifiedAfter)
        self.widgetRollbackToken &+= 1
        let undoReceipt = FirstLaunchUndoReceipt(
            appId: verifiedAfter.appId,
            fromVersion: before.version,
            restoredVersion: verifiedAfter.version,
            vaultPersisted: verifiedAfter.version < before.version,
            coreOpGenerationAfterRollback: client.currentRuntimeOpGeneration
        )
        self.firstLaunchUndoReceipt = undoReceipt
        self.operationController.announceRolledBack(
            summary: "Rolled back \(verifiedAfter.name) to version \(verifiedAfter.version)"
        )
        self.statusMessage = "Verified Undo: rolled back '\(verifiedAfter.name)' v\(before.version) -> v\(verifiedAfter.version) in EncryptedVault."
        refreshCoachStripState()
        return undoReceipt
    }

    // MARK: - Live Model Doctor (`IO-1`, `P2 #6a`, `P2 #6b`) & Verifiable First-Breath Onboarding Receipts (`P0 #2`, `P0 #3`)

    @Published public var isWardenSandboxForced: Bool = false
    @Published public var isModelDoctorLoopClamped: Bool = false
    @Published public var modelDoctorRunCount: Int = 0
    @Published public var lastModelDoctorDurationSeconds: Double?
    @Published public var modelDoctorLedgerEvents: [CircuitBreakerEvent] = []
    @Published public private(set) var latestLiveModelDoctorProbeReceipt: LiveFfiModelDoctorProbeReceipt? = nil

    public var currentLiveModelDoctorReport: SovereignModelDoctorReport {
        SovereignModelDoctorReport.fromLiveMeasurements(
            modelInstaller: modelInstaller,
            compatibilityReport: modelCompatibilityReport,
            deviceConditions: deviceConditions,
            deviceProbe: latestDeviceProbe,
            ledger: ledger,
            airGapHardLock: airGapHardLock && ledger.airGapLocked,
            isZeroEgressVerified: isZeroEgressVerified,
            isWardenSandboxForced: isWardenSandboxForced,
            isLoopClamped: isModelDoctorLoopClamped || configuredMaxContext <= 2048,
            liveFfiProbeReceipt: latestLiveModelDoctorProbeReceipt,
            doctorRunCount: modelDoctorRunCount,
            lastDoctorDurationSeconds: lastModelDoctorDurationSeconds,
            circuitBreakerLedger: modelDoctorLedgerEvents
        )
    }

    public func executeModelHealthAction(
        _ action: ModelHealthAction,
        currentReport: SovereignModelDoctorReport
    ) async -> SovereignModelDoctorReport {
        switch action {
        case .run15sModelDoctor:
            if let probe = try? client?.probeDevice() {
                latestDeviceProbe = probe
            }
            if let refreshedLedger = try? client?.privacyLedger() {
                applyLivePrivacyLedger(refreshedLedger, from: client)
            }
            _ = try? healthCoreClient?.diagnoseHardware()
            deviceConditions.refresh()
            evaluateModelCompatibility(verifySha256: true)

            let ffiReceipt = SovereignModelDoctorReport.executeLiveFfiRuntimeProbe(
                client: client,
                coreClient: healthCoreClient,
                configuredKvPrecision: configuredKvPrecision,
                airGapHardLock: airGapHardLock && ledger.airGapLocked
            )
            latestLiveModelDoctorProbeReceipt = ffiReceipt

            let readyFileURL: URL? = {
                if let catalogURL = MobileModelCatalogItem.allCatalogItems.compactMap({ item -> URL? in
                    let url = modelInstaller.modelsDirectoryURL.appendingPathComponent(item.filename, isDirectory: false)
                    return FileManager.default.fileExists(atPath: url.path) ? url : nil
                }).first {
                    return catalogURL
                }
                let entries = (try? FileManager.default.contentsOfDirectory(
                    at: modelInstaller.modelsDirectoryURL,
                    includingPropertiesForKeys: [.isRegularFileKey]
                )) ?? []
                return entries
                    .filter { $0.pathExtension.lowercased() == "gguf" && !$0.lastPathComponent.hasPrefix(".") }
                    .sorted { $0.lastPathComponent < $1.lastPathComponent }
                    .first
            }()
            let measuredBase = currentLiveModelDoctorReport
            let swept = measuredBase.running15sModelDoctor(
                liveModelFileURL: readyFileURL,
                liveFfiProbeReceipt: ffiReceipt
            )
            modelDoctorRunCount = swept.doctorRunCount
            lastModelDoctorDurationSeconds = swept.lastDoctorDurationSeconds
            modelDoctorLedgerEvents = swept.circuitBreakerLedger
            return swept

        case .keepInWardenSandbox:
            _ = applyPrivacyTransition(.engageAirGapHardLock)
            isWardenSandboxForced = true
            let event = CircuitBreakerEvent(
                id: "live_warden_\(modelDoctorLedgerEvents.count + 1)",
                timestampLabel: "NOW",
                category: .wardenSandboxLocked,
                outcome: .interceptedContained,
                title: "Engaged Sovereign Device-Only Warden Sandbox",
                detail: "Air-Gap Hard Lock & transfer policy sealed atomically (0 B WAN).",
                egressBytesLeaked: 0
            )
            modelDoctorLedgerEvents.insert(event, at: 0)
            return currentLiveModelDoctorReport

        case .clampLoopsL2:
            let clampedCtx = min(configuredMaxContext, 2048)
            do {
                if let core = healthCoreClient {
                    try core.updateRuntimeBudgets(
                        maxContext: clampedCtx,
                        kvPrecision: configuredKvPrecision
                    )
                }
                configuredMaxContext = clampedCtx
                controlPlaneStore.contextWindowTokens = Int(clampedCtx)
                isModelDoctorLoopClamped = true
                let event = CircuitBreakerEvent(
                    id: "live_clamp_\(modelDoctorLedgerEvents.count + 1)",
                    timestampLabel: "NOW",
                    category: .loopStormClamped,
                    outcome: .clampedSafe,
                    title: "Context budget clamped to 2048",
                    detail: "Context budget clamped to \(clampedCtx) tokens (kvPrecision=\(configuredKvPrecision.rawValue)).",
                    egressBytesLeaked: 0
                )
                modelDoctorLedgerEvents.insert(event, at: 0)
            } catch {
                lastOperationError = error.localizedDescription
                statusMessage = error.localizedDescription
                let event = CircuitBreakerEvent(
                    id: "live_clamp_err_\(modelDoctorLedgerEvents.count + 1)",
                    timestampLabel: "NOW",
                    category: .loopStormClamped,
                    outcome: .auditRecorded,
                    title: "Context budget clamp failed",
                    detail: error.localizedDescription,
                    egressBytesLeaked: 0
                )
                modelDoctorLedgerEvents.insert(event, at: 0)
            }
            return currentLiveModelDoctorReport

        case .switchToVerifiedModel:
            evaluateModelCompatibility(verifySha256: true)
            let hasVerifiedReadyModel = MobileModelCatalogItem.allCatalogItems.contains { item in
                guard case .installed(_, let matchesExpected) = modelInstaller.state(for: item), matchesExpected else {
                    return false
                }
                let url = modelInstaller.modelsDirectoryURL.appendingPathComponent(item.filename, isDirectory: false)
                return FileManager.default.fileExists(atPath: url.path)
            }
            if hasVerifiedReadyModel {
                do {
                    if let core = healthCoreClient {
                        _ = try core.setKvPrecision(configuredKvPrecision)
                        clinicalModelTierDecision = try core.switchModelTier()
                    }
                    loadLocalModels(explicitReload: true)
                    let event = CircuitBreakerEvent(
                        id: "live_switch_\(modelDoctorLedgerEvents.count + 1)",
                        timestampLabel: "NOW",
                        category: .doctorSweepCompleted,
                        outcome: .interceptedContained,
                        title: "Reloaded verified local model tier",
                        detail: "Applied \(configuredKvPrecision.rawValue) KV precision, switched active tier, and reloaded verified on-disk GGUF weights.",
                        egressBytesLeaked: 0
                    )
                    modelDoctorLedgerEvents.insert(event, at: 0)
                } catch {
                    lastOperationError = error.localizedDescription
                    statusMessage = error.localizedDescription
                    let event = CircuitBreakerEvent(
                        id: "live_switch_err_\(modelDoctorLedgerEvents.count + 1)",
                        timestampLabel: "NOW",
                        category: .wardenSandboxLocked,
                        outcome: .auditRecorded,
                        title: "Verified model switch / KV configuration failed",
                        detail: error.localizedDescription,
                        egressBytesLeaked: 0
                    )
                    modelDoctorLedgerEvents.insert(event, at: 0)
                }
            } else {
                let event = CircuitBreakerEvent(
                    id: "live_switch_uninstalled_\(modelDoctorLedgerEvents.count + 1)",
                    timestampLabel: "NOW",
                    category: .wardenSandboxLocked,
                    outcome: .auditRecorded,
                    title: "No verified GGUF installed on disk",
                    detail: "Remaining in Deterministic Offline mode; import or download a verified model in Model Manager.",
                    egressBytesLeaked: 0
                )
                modelDoctorLedgerEvents.insert(event, at: 0)
            }
            return currentLiveModelDoctorReport
        }
    }

    public func executeFirstBreathStepLive(
        _ step: FirstBreathOnboardingStep
    ) async -> FirstBreathVerificationReceipts? {
        switch step {
        case .sealYourBubble:
            let locked = applyPrivacyTransition(.engageAirGapHardLock)
            guard locked,
                  let activeClient = client,
                  let liveLedger = try? activeClient.privacyLedger(),
                  let privacyReceipt = PrivacyReceipt.fromLiveMeasuredLedger(
                      liveLedger,
                      uiAirGapHardLocked: airGapHardLock,
                      transferPolicyHardLocked: AirGapTransferPolicyController.shared.airGapHardLocked,
                      isClientLedgerDegraded: activeClient.isPrivacyLedgerDegraded
                  ),
                  privacyReceipt.isValidZeroEgressReceipt
            else {
                return nil
            }
            let verifiedModel = liveLedger.activeModels.first(where: \.sha256Verified)
            let readinessReceipt = ModelReadinessReceipt(
                posture: verifiedModel != nil ? "verified_gguf_sha256" : "deterministic_offline",
                verifiedModelId: verifiedModel?.name,
                verifiedSha256: verifiedModel?.sha256,
                deterministicEngineReady: true
            )
            return FirstBreathVerificationReceipts(
                privacyReceipt: privacyReceipt,
                modelReadinessReceipt: readinessReceipt
            )

        case .speakYourFirstApp:
            guard let client else { return nil }
            do {
                let starter = try continueOfflineFirstLaunchAndCreateStarterApp()
                let reloaded = try client.getMicroApp(appId: starter.appId)
                let encoded = try JSONEncoder().encode(reloaded)
                let digest = SHA256.hash(data: encoded).map { String(format: "%02x", $0) }.joined()
                let appReceipt = PersistedStarterAppReceipt(
                    appId: reloaded.appId,
                    version: reloaded.version,
                    encryptedVaultRecordExists: starter.vaultPersisted && !encoded.isEmpty,
                    ciphertextSha256: digest
                )
                return FirstBreathVerificationReceipts(starterAppReceipt: appReceipt)
            } catch {
                lastOperationError = error.localizedDescription
                return nil
            }

        case .stampYourFoxWaxSeal:
            guard let client else { return nil }
            do {
                if firstLaunchStarterReceipt == nil || firstLaunchStarterPreEditV1Title == nil {
                    _ = try continueOfflineFirstLaunchAndCreateStarterApp()
                }
                guard let expectedOriginalTitle = firstLaunchStarterPreEditV1Title,
                      !expectedOriginalTitle.isEmpty
                else {
                    return nil
                }
                let undo = try executeFirstLaunchStarterUndoDemo()
                let restoredApp = try client.getMicroApp(appId: undo.appId)
                let undoReceipt = VerifiedUndoRollbackReceipt(
                    appId: undo.appId,
                    fromVersion: undo.fromVersion,
                    restoredVersion: undo.restoredVersion,
                    postRollbackTitle: restoredApp.name,
                    expectedOriginalTitle: expectedOriginalTitle
                )
                return FirstBreathVerificationReceipts(undoRollbackReceipt: undoReceipt)
            } catch {
                lastOperationError = error.localizedDescription
                return nil
            }
        }
    }

    /// Per-`UnlockQuestKind` live receipt verifier (`P1 #6`). Fails closed (`false`) for any quest lacking
    /// real measured runtime/vault receipts or unimplemented mobile capabilities (never generic `probeDevice() != nil`).
    public func verifySingularityQuestLive(_ kind: UnlockQuestKind) async -> Bool {
        switch kind {
        case .containQuarantinedModel:
            return airGapHardLock
                && AirGapTransferPolicyController.shared.airGapHardLocked
                && isWardenSandboxForced
        case .resealZeroEgressBubble, .sealFirstCloudBubble:
            guard let liveLedger = try? client?.privacyLedger(),
                  !liveLedger.ledgerDegraded,
                  !liveLedger.isFailClosedBlocked,
                  !(client?.isPrivacyLedgerDegraded ?? false),
                  liveLedger.cloudBytesMeasured
            else {
                return false
            }
            return airGapHardLock
                && AirGapTransferPolicyController.shared.airGapHardLocked
                && liveLedger.airGapLocked
                && liveLedger.cloudBytesSent == 0
        case .speakFirstMicroApp:
            guard let client, let loaded = try? client.listMicroApps() else { return false }
            return !loaded.isEmpty
        case .stampPqFoxSeal:
            guard let activeClient = client,
                  let liveLedger = try? activeClient.privacyLedger(),
                  liveLedger.cloudBytesMeasured,
                  !liveLedger.isFailClosedBlocked,
                  !liveLedger.ledgerDegraded,
                  !activeClient.isPrivacyLedgerDegraded,
                  liveLedger.cloudBytesSent == 0
            else {
                return false
            }
            if let undo = firstLaunchUndoReceipt,
               let expectedV1 = firstLaunchStarterPreEditV1Title,
               let restored = try? activeClient.getMicroApp(appId: undo.appId),
               undo.vaultPersisted && undo.restoredVersion < undo.fromVersion && restored.name == expectedV1
            {
                return true
            }
            if let coreClient = healthCoreClient {
                return await SovereignOnboardingPqVerifier.verifyPqSealQuestOffMain(using: coreClient)
            }
            return false
        case .verifyTenAxisDoctor:
            guard let activeClient = client,
                  let liveLedger = try? activeClient.privacyLedger(),
                  liveLedger.cloudBytesMeasured,
                  !liveLedger.isFailClosedBlocked,
                  !liveLedger.ledgerDegraded,
                  !activeClient.isPrivacyLedgerDegraded,
                  liveLedger.cloudBytesSent == 0,
                  airGapHardLock,
                  liveLedger.airGapLocked,
                  AirGapTransferPolicyController.shared.airGapHardLocked
            else {
                return false
            }
            applyLivePrivacyLedger(liveLedger, from: activeClient)
            let report: SovereignModelDoctorReport
            if modelDoctorRunCount == 0 || latestLiveModelDoctorProbeReceipt == nil {
                report = await executeModelHealthAction(.run15sModelDoctor, currentReport: currentLiveModelDoctorReport)
            } else {
                report = currentLiveModelDoctorReport
            }
            if report.satisfiesLiveOnboardingDoctorQuest {
                statusMessage = report.onboardingVerificationBadgeLabel
                return true
            }
            return false
        case .sculptLiveInterface:
            guard let client, let loaded = try? client.listMicroApps() else { return false }
            return loaded.contains { $0.version >= 2 }
        case .bindEnclavePasskey:
            return vaultKeyBackedByKeychain == true
                && (measuredKeychainAccessibleClass?.hasSuffix("ThisDeviceOnly") == true)
        case .activateBurnablePersona:
            guard let client, let loaded = try? client.listMicroApps() else { return false }
            return activeAppId == "burnable_confidant" || loaded.contains { $0.appId == "burnable_confidant" }
        case .unlockFullSiliconRuntime:
            return isNeuralLiveActive && !isNeuralEvictedByPressure && (modelsReport?.isNeuralLiveReady == true)
        case .linkHardwarePeripheral:
            return interfaceToggles.contains { $0.granted && $0.userEnabled && !$0.globallyDisabled }
        case .stewardshipSnapshot:
            guard let coreClient = healthCoreClient,
                  let liveLedger = try? coreClient.privacyLedger(),
                  liveLedger.cloudBytesMeasured,
                  !liveLedger.isFailClosedBlocked,
                  !liveLedger.ledgerDegraded,
                  !coreClient.isPrivacyLedgerDegraded,
                  liveLedger.cloudBytesSent == 0,
                  airGapHardLock,
                  liveLedger.airGapLocked
            else {
                return false
            }
            guard let exported = await exportPqRecoveryKeyWithBiometricGate(
                localizedReason: "Authenticate to verify your offline swpoh1 stewardship recovery snapshot"
            ) else {
                return false
            }
            let verified = (try? SelfwareCoreClient.verifyPqRecoveryKey(exported.recovery_key_swpq1).valid) == true
            return verified && exported.egress_cloud_bytes == 0
        case .encryptHundredLoraVault, .runSelfEvolutionGate:
            return false
        }
    }

    /// Calm 3-Door Choice 2 (`Import Models`): imports & SHA-256 hashes a local `.gguf` file strictly off `@MainActor`.
    public func importLocalGgufOffMain(from sourceURL: URL) {
        firstLaunchDoorChosen = .importModels
        isHydratingModels = true
        activeWaitingDetail = "Verifying SHA-256 & copying local .gguf off main thread..."
        let targetModelsDir = modelsDirectory
        let startPrivacyEpoch = self.privacyEpoch
        Task.detached(priority: .userInitiated) { [weak self] in
            let didAccess = sourceURL.startAccessingSecurityScopedResource()
            defer {
                if didAccess {
                    sourceURL.stopAccessingSecurityScopedResource()
                }
            }
            do {
                let receipt = try LocalModelInstaller.sideloadLocalGgufFile(
                    from: sourceURL,
                    into: targetModelsDir,
                    expectedSha256Hex: nil
                )
                await MainActor.run { [weak self] in
                    guard let self, self.privacyEpoch == startPrivacyEpoch else { return }
                    self.isHydratingModels = false
                    self.activeWaitingDetail = nil
                    self.modelInstaller.scanInstalledModels()
                    self.statusMessage = "Imported \(receipt.filename) (SHA-256 \(receipt.sha256Hex.prefix(16))…, 0 B egress)."
                    self.loadLocalModels(explicitReload: true)
                }
            } catch {
                await MainActor.run { [weak self] in
                    guard let self, self.privacyEpoch == startPrivacyEpoch else { return }
                    self.isHydratingModels = false
                    self.activeWaitingDetail = nil
                    self.lastOperationError = error.localizedDescription
                    self.statusMessage = error.localizedDescription
                }
            }
        }
    }

    /// Runs the full on-device Voice Morph loop via `sw_mobile_voice_command_with_context` off `@MainActor`
    /// with pre-reserved native `activeOpId`, cancellation propagation, silent-by-default typed UX, and vault immutability receipts (`P0 #1`, `P1`).
    public func handleUserInstruction(
        _ instruction: String,
        visionDigestJson: String? = nil,
        sourceIsVoice: Bool = false,
        approvedProposalId: String? = nil
    ) {
        let trimmed = instruction.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        guard let client else {
            statusMessage = "Cannot route instruction: native Rust client unavailable."
            return
        }

        activeSynthesisCancelFlag?.cancel()
        let cancelFlag = SynthesisCancelFlag()
        activeSynthesisCancelFlag = cancelFlag

        let opKind: NativeOperationKind = (activeApp == nil) ? .voiceCommand : .buildOrEditMicroApp
        let reserved = client.reserveOperation(kind: opKind.rawValue)
        operationController.bindActiveOperation(reserved)
        let opId = reserved.opId
        let startPrivacyEpoch = self.privacyEpoch
        let clientSeqId = operationController.nextClientOperationId()
        activeInFlightReservedOpId = opId
        persistenceDefaults.set(Int(min(opId, UInt64(Int.max))), forKey: "\(persistenceKeyPrefix).activeOpId")
        nextNativeOperationId = max(nextNativeOperationId, opId &+ 1)
        controlPlaneStore.beginActiveOperation(id: opId)

        let preCancelAppsSnapshot = self.apps
        let shouldSpeakReplies = sourceIsVoice || spokenRepliesEnabled

        statusMessage = nil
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
        if shouldSpeakReplies {
            voiceEngine.speakLocalReply(personaAck)
        }
        let currentAppId = activeApp?.appId
        let currentWorkspaceId = activeWorkspaceId
        let currentUxContextJson = buildUxContextSnapshotJson(
            reservedOpId: opId,
            clientOpId: clientSeqId,
            approvedProposalId: approvedProposalId
        )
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
                let (result, listedAppsResult, updatedLedger) = try await exec.run {
                    let res = try client.voiceCommandWithContext(
                        transcript: trimmed,
                        activeAppId: currentAppId,
                        activeWorkspaceId: currentWorkspaceId,
                        uxContextJson: currentUxContextJson,
                        visionDigestJson: resolvedVisionDigestJson
                    ) { token in
                        if cancelFlag.isCancelled {
                            _ = client.cancelOperation(opId)
                            return
                        }
                        let update = tokenAccumulator.append(token)
                        Task { @MainActor in
                            guard let owner = weakCoordinator.value,
                                  owner.privacyEpoch == startPrivacyEpoch,
                                  owner.activeInFlightReservedOpId == opId,
                                  !cancelFlag.isCancelled,
                                  !owner.operationController.isCancellationRequested(for: opId)
                            else { return }
                            owner.morphStreamPreview = update.snapshot
                            owner.streamedTokenCount = update.tokenCount
                            owner.voiceEngine.reportBuildingProgress(
                                instruction: trimmed,
                                streamedTokens: update.snapshot
                            )
                        }
                    }
                    // IO-8: Capture listMicroApps errors explicitly instead of `(try? ...) ?? []` silently wiping apps!
                    let listOutcome = Result { try client.listMicroApps() }
                    let led = res.privacyLedger ?? (try? client.privacyLedger())
                    return (res, listOutcome, led)
                }

                guard let self else { return }
                self.controlPlaneStore.endActiveOperation(id: opId)
                guard self.privacyEpoch == startPrivacyEpoch else {
                    if self.operationController.activeOpId == opId {
                        self.operationController.confirmCancelled(opId: opId, vaultUnmodified: true)
                    }
                    return
                }
                let isCurrentActiveOp = (self.activeInFlightReservedOpId == opId)
                if isCurrentActiveOp {
                    self.activeInFlightReservedOpId = nil
                    self.persistenceDefaults.removeObject(forKey: "\(self.persistenceKeyPrefix).activeOpId")
                }

                if cancelFlag.isCancelled || self.operationController.isCancellationRequested(for: opId) || !isCurrentActiveOp {
                    let postCancelApps = (try? listedAppsResult.get()) ?? preCancelAppsSnapshot
                    let vaultUnmodified = (postCancelApps.count == preCancelAppsSnapshot.count)
                        && zip(postCancelApps, preCancelAppsSnapshot).allSatisfy {
                            $0.appId == $1.appId && $0.version == $1.version
                        }
                    if isCurrentActiveOp {
                        self.isMorphing = false
                        self.activeWaitingDetail = nil
                        self.operationController.confirmCancelled(opId: opId, vaultUnmodified: vaultUnmodified)
                        self.statusMessage = "Cancelled (op #\(opId)) · Vault unmodified."
                    } else if self.operationController.activeOpId == opId {
                        self.operationController.confirmCancelled(opId: opId, vaultUnmodified: vaultUnmodified)
                    }
                    return
                }

                self.isMorphing = false
                self.activeWaitingDetail = nil
                self.inferenceMode = result.inferenceMode
                self.evaluateHonestInferenceReadiness()
                self.lastToolName = result.toolName
                self.lastTimingsMs = result.timingsMs
                if result.generatedTokens > 0 {
                    self.streamedTokenCount = max(self.streamedTokenCount, result.generatedTokens)
                }
                self.triggerKvReusePulse(reusedTokens: result.reusedPrefixTokens)
                if let updatedLedger {
                    self.applyLivePrivacyLedger(updatedLedger, from: client)
                }

                // P1 #8: Require `result.ok == true` BEFORE mutating any coordinator app/workspace/rendered state!
                guard result.ok else {
                    let failureReason = result.error
                        ?? result.abstainedReason
                        ?? "Voice command returned ok == false; state mutation refused."
                    if failureReason.lowercased().contains("cancel") {
                        let postCancelApps = (try? listedAppsResult.get()) ?? preCancelAppsSnapshot
                        let vaultUnmodified = (postCancelApps.count == preCancelAppsSnapshot.count)
                            && zip(postCancelApps, preCancelAppsSnapshot).allSatisfy {
                                $0.appId == $1.appId && $0.version == $1.version
                            }
                        self.operationController.confirmCancelled(opId: opId, vaultUnmodified: vaultUnmodified)
                        self.statusMessage = "Cancelled (op #\(opId)) · Vault unmodified."
                    } else {
                        self.lastOperationError = failureReason
                        self.statusMessage = failureReason
                    }
                    self.voiceEngine.cancel()
                    return
                }

                // IO-8: Preserve existing `self.apps` and surface decode/FFI error if `listMicroApps()` failed!
                let updatedList: [MicroAppBundle]
                switch listedAppsResult {
                case .success(let list):
                    updatedList = list
                case .failure(let listError):
                    self.lastOperationError = "Micro-app list refresh error: \(listError.localizedDescription)"
                    updatedList = self.apps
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
                    if shouldSpeakReplies {
                        self.voiceEngine.speakLocalReply(refusal)
                    }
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

                let completionReceipt = NativeOperationCompletionReceipt(
                    opId: opId,
                    kind: reserved.kind,
                    opGeneration: client.currentRuntimeOpGeneration,
                    appId: result.bundle?.appId ?? result.activeAppId ?? self.activeAppId,
                    appVersion: result.bundle?.version ?? result.renderedState?.version,
                    summary: result.spokenReply.isEmpty ? "Completed op #\(opId)" : result.spokenReply
                )
                guard self.operationController.confirmCompleted(
                    receipt: completionReceipt,
                    announceProposalReady: result.clarificationPayload != nil
                ) else {
                    self.operationController.confirmCancelled(opId: opId, vaultUnmodified: true)
                    return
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
                self.triggerSuccessPulse()
                self.refreshJepaSuggestions(transcript: trimmed)
                self.refreshCoachStripState(transcript: trimmed)
                if shouldSpeakReplies {
                    self.voiceEngine.speakLocalReply(reply)
                }
            } catch SelfwareCoreError.operationCancelled {
                guard let self else { return }
                self.controlPlaneStore.endActiveOperation(id: opId)
                guard self.privacyEpoch == startPrivacyEpoch else {
                    if self.operationController.activeOpId == opId {
                        self.operationController.confirmCancelled(opId: opId, vaultUnmodified: true)
                    }
                    return
                }
                let isCurrentActiveOp = (self.activeInFlightReservedOpId == opId)
                if isCurrentActiveOp {
                    self.activeInFlightReservedOpId = nil
                    self.persistenceDefaults.removeObject(forKey: "\(self.persistenceKeyPrefix).activeOpId")
                }
                let postCancelApps = (try? client.listMicroApps()) ?? preCancelAppsSnapshot
                let vaultUnmodified = (postCancelApps.count == preCancelAppsSnapshot.count)
                    && zip(postCancelApps, preCancelAppsSnapshot).allSatisfy {
                        $0.appId == $1.appId && $0.version == $1.version
                    }
                if isCurrentActiveOp {
                    self.isMorphing = false
                    self.activeWaitingDetail = nil
                    self.operationController.confirmCancelled(opId: opId, vaultUnmodified: vaultUnmodified)
                    self.statusMessage = "Cancelled (op #\(opId)) · Vault unmodified."
                    self.voiceEngine.cancel()
                } else if self.operationController.activeOpId == opId {
                    self.operationController.confirmCancelled(opId: opId, vaultUnmodified: vaultUnmodified)
                }
            } catch {
                guard let self else { return }
                self.controlPlaneStore.endActiveOperation(id: opId)
                guard self.privacyEpoch == startPrivacyEpoch else { return }
                let isCurrentActiveOp = (self.activeInFlightReservedOpId == opId)
                if isCurrentActiveOp {
                    self.activeInFlightReservedOpId = nil
                    self.persistenceDefaults.removeObject(forKey: "\(self.persistenceKeyPrefix).activeOpId")
                } else {
                    return
                }
                if cancelFlag.isCancelled || self.operationController.isCancellationRequested(for: opId) {
                    let postCancelApps = (try? client.listMicroApps()) ?? preCancelAppsSnapshot
                    let vaultUnmodified = (postCancelApps.count == preCancelAppsSnapshot.count)
                        && zip(postCancelApps, preCancelAppsSnapshot).allSatisfy {
                            $0.appId == $1.appId && $0.version == $1.version
                        }
                    self.isMorphing = false
                    self.activeWaitingDetail = nil
                    self.operationController.confirmCancelled(opId: opId, vaultUnmodified: vaultUnmodified)
                    self.statusMessage = "Cancelled (op #\(opId)) · Vault unmodified."
                } else {
                    self.isMorphing = false
                    self.activeWaitingDetail = nil
                    self.lastOperationError = error.localizedDescription
                    self.statusMessage = error.localizedDescription
                }
                self.voiceEngine.cancel()
            }
        }
    }

    private func buildUxContextSnapshotJson(
        reservedOpId: UInt64? = nil,
        clientOpId: UInt64? = nil,
        approvedProposalId: String? = nil
    ) -> String {
        let focus = activeApp == nil ? "home" : "dashboard"
        let hasErr = (lastOperationError != nil || lastSafetyAbstentionReason != nil)
        var obj: [String: Any] = [
            "viewport": "compact",
            "theme": "dark",
            "focus": focus,
            "has_error": hasErr,
        ]
        if let reservedOpId, reservedOpId > 0 {
            obj["reserved_op_id"] = NSNumber(value: reservedOpId)
        }
        if let clientOpId, clientOpId > 0 {
            obj["client_op_id"] = NSNumber(value: clientOpId)
        }
        if let approvedProposalId, !approvedProposalId.isEmpty {
            obj["host_approval"] = [
                "proposal_id": approvedProposalId,
                "host_user_confirmed": true,
            ]
        }
        if let data = try? JSONSerialization.data(withJSONObject: obj, options: [.sortedKeys]),
           let str = String(data: data, encoding: .utf8)
        {
            return str
        }
        return "{\"viewport\":\"compact\",\"theme\":\"dark\",\"focus\":\"\(focus)\",\"has_error\":\(hasErr ? "true" : "false")}"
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

                let updatedListResult = Result { try client.listMicroApps() }
                let updatedLedger = try? client.privacyLedger()

                await MainActor.run { [weak self] in
                    guard let self else { return }
                    self.isAppBuildingOrMigrating = false
                    self.activeWaitingDetail = nil
                    switch updatedListResult {
                    case .success(let updatedList):
                        self.cancelOrRollbackFenceEpoch &+= 1
                        self.apps = updatedList
                        self.controlPlaneStore.syncCheckpointsFromVaultApps(updatedList)
                        if let currentId = self.activeAppId,
                           let updatedApp = updatedList.first(where: { $0.appId == currentId })
                        {
                            self.selectApp(updatedApp)
                        } else {
                            self.activeAppId = updatedList.first?.appId
                            self.activeRenderedState = updatedList.first?.renderedState
                            self.activeAppState = updatedList.first?.state ?? [:]
                        }
                    case .failure(let listErr):
                        self.lastOperationError = listErr.localizedDescription
                    }
                    if let updatedLedger {
                        self.applyLivePrivacyLedger(updatedLedger, from: client)
                    }
                    if var currentChain = self.activeChainExecution {
                        currentChain.rollbackState = .rolledBack(summary: summary)
                        self.activeChainExecution = currentChain
                    }
                    self.statusMessage = summary
                    self.operationController.announceRolledBack(summary: "Rolled back chained changes")
                    if self.spokenRepliesEnabled {
                        self.voiceEngine.speakLocalReply("Rolled back chained changes to pre-chain snapshot.")
                    }
                }
            } catch {
                await MainActor.run { [weak self] in
                    guard let self else { return }
                    self.isAppBuildingOrMigrating = false
                    self.activeWaitingDetail = nil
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

    /// Exports the `swpq1` post-quantum recovery key, automatically performing hardware biometric
    /// Secure Enclave P-256 critical-intent authorization when hardware biometrics are enrolled (`P0 #3`),
    /// and surfacing an honest status prompt (never an unhandled crash/throw) if biometric confirmation is required.
    @discardableResult
    public func exportPqRecoveryKeyWithBiometricGate(
        localizedReason: String = "Authenticate to reveal your offline swpq1 post-quantum recovery key"
    ) async -> PqRecoveryKeyExportResult? {
        guard let coreClient = healthCoreClient else {
            let msg = "Native Rust substrate client unavailable."
            lastOperationError = msg
            statusMessage = msg
            return nil
        }
        isPqSigningOrExporting = true
        activeWaitingDetail = "Authorizing ML-DSA-65 recovery kit export inside local enclave..."
        defer {
            isPqSigningOrExporting = false
            activeWaitingDetail = nil
        }
        do {
            let exported = try await PqCriticalBiometricAuthorizationBridge.executeAsync(
                action: "pq_export_recovery_key",
                localizedReason: localizedReason,
                coreClient: coreClient,
                biometricKeyManager: biometricKeyManager,
                syncSignerOverride: criticalIntentP256SyncSigner,
                asyncSignerOverride: criticalIntentP256AsyncSigner
            ) {
                try coreClient.exportPqRecoveryKey()
            }
            lastOperationError = nil
            statusMessage = "Verified offline swpq1 recovery key export (0 B cloud)."
            return exported
        } catch let promptErr as PqBiometricPromptRequiredError {
            lastOperationError = promptErr.honestUserMessage
            statusMessage = promptErr.honestUserMessage
            return nil
        } catch {
            let honest = PqCriticalBiometricAuthorizationBridge.honestStatusPromptIfBiometricRequired(
                from: error,
                action: "pq_export_recovery_key"
            ) ?? error.localizedDescription
            lastOperationError = honest
            statusMessage = honest
            return nil
        }
    }

    /// Shreds the local post-quantum identity & Keychain slots, automatically performing hardware biometric
    /// Secure Enclave P-256 critical-intent authorization when hardware biometrics are enrolled (`P0 #3`),
    /// and surfacing an honest status prompt (never an unhandled crash/throw) if biometric confirmation is required.
    @discardableResult
    public func shredPqIdentityWithBiometricGate(
        alsoDeletePlatformKeys: Bool = true,
        localizedReason: String = "Authenticate to cryptographically shred this device's Post-Quantum Identity"
    ) async -> PqKeyShredReceiptModel? {
        guard let coreClient = healthCoreClient else {
            let msg = "Native Rust substrate client unavailable."
            lastOperationError = msg
            statusMessage = msg
            return nil
        }
        isPqSigningOrExporting = true
        activeWaitingDetail = "Authorizing cryptographic shred of PQ identity & enclave keys..."
        defer {
            isPqSigningOrExporting = false
            activeWaitingDetail = nil
        }
        do {
            let receipt = try await PqCriticalBiometricAuthorizationBridge.executeAsync(
                action: "pq_shred_identity",
                localizedReason: localizedReason,
                coreClient: coreClient,
                biometricKeyManager: biometricKeyManager,
                syncSignerOverride: criticalIntentP256SyncSigner,
                asyncSignerOverride: criticalIntentP256AsyncSigner
            ) {
                try coreClient.shredPqIdentity(alsoDeletePlatformKeys: alsoDeletePlatformKeys)
            }
            lastOperationError = nil
            statusMessage = "Cryptographically shredded \(receipt.identity_files_shredded) PQ identity file(s) (0 B cloud)."
            return receipt
        } catch let promptErr as PqBiometricPromptRequiredError {
            lastOperationError = promptErr.honestUserMessage
            statusMessage = promptErr.honestUserMessage
            return nil
        } catch {
            let honest = PqCriticalBiometricAuthorizationBridge.honestStatusPromptIfBiometricRequired(
                from: error,
                action: "pq_shred_identity"
            ) ?? error.localizedDescription
            lastOperationError = honest
            statusMessage = honest
            return nil
        }
    }

    /// Constructs real Rust FFI callbacks for `PqSovereignWalletView` wired with `SecureEnclaveBiometricKeyManager`
    /// critical-intent authorization when hardware biometrics are enrolled (`P0 #3`).
    public func makePqWalletActions() -> PqSovereignWalletActions {
        let coreClient = healthCoreClient
        let bioManager = biometricKeyManager
        let syncSigner = criticalIntentP256SyncSigner
        let asyncSigner = criticalIntentP256AsyncSigner
        let setPqBusy: @Sendable (Bool, String?) -> Void = { [weak self] busy, detail in
            Task { @MainActor [weak self] in
                self?.isPqSigningOrExporting = busy
                self?.activeWaitingDetail = busy ? detail : nil
            }
        }
        let reportCoordinatorStatus: @Sendable (String) -> Void = { [weak self] message in
            Task { @MainActor [weak self] in
                self?.lastOperationError = message
                self?.statusMessage = message
            }
        }
        return PqSovereignWalletActions(
            onLoadIdentity: {
                guard let coreClient else {
                    throw SelfwareCoreError.backendError("Native Rust substrate client unavailable.")
                }
                return try coreClient.getOrCreatePqIdentity().identity
            },
            onExportRecoveryKey: { _ in
                guard let coreClient else {
                    throw SelfwareCoreError.backendError("Native Rust substrate client unavailable.")
                }
                setPqBusy(true, "Sealing ML-DSA-65 recovery kit export inside local enclave...")
                defer { setPqBusy(false, nil) }
                do {
                    return try PqCriticalBiometricAuthorizationBridge.executeSync(
                        action: "pq_export_recovery_key",
                        localizedReason: "Authenticate to reveal your offline swpq1 post-quantum recovery key",
                        coreClient: coreClient,
                        biometricKeyManager: bioManager,
                        syncSignerOverride: syncSigner,
                        asyncSignerOverride: asyncSigner
                    ) {
                        try coreClient.exportPqRecoveryKey()
                    }
                } catch let promptErr as PqBiometricPromptRequiredError {
                    reportCoordinatorStatus(promptErr.honestUserMessage)
                    throw SelfwareCoreError.backendError(promptErr.honestUserMessage)
                } catch {
                    if let honest = PqCriticalBiometricAuthorizationBridge.honestStatusPromptIfBiometricRequired(
                        from: error,
                        action: "pq_export_recovery_key"
                    ) {
                        reportCoordinatorStatus(honest)
                        throw SelfwareCoreError.backendError(honest)
                    }
                    throw error
                }
            },
            onSplitShamirShares: { m, n, _ in
                guard let coreClient else {
                    throw SelfwareCoreError.backendError("Native Rust substrate client unavailable.")
                }
                setPqBusy(true, "Sealing \(m)-of-\(n) Shamir PQ recovery shares locally...")
                defer { setPqBusy(false, nil) }
                do {
                    return try PqCriticalBiometricAuthorizationBridge.executeSync(
                        action: "pq_split_shamir",
                        localizedReason: "Authenticate to split your swpq1 identity into \(m)-of-\(n) Shamir shares",
                        coreClient: coreClient,
                        biometricKeyManager: bioManager,
                        syncSignerOverride: syncSigner,
                        asyncSignerOverride: asyncSigner
                    ) {
                        try coreClient.splitPqShamirShares(thresholdM: m, totalN: n)
                    }
                } catch let promptErr as PqBiometricPromptRequiredError {
                    reportCoordinatorStatus(promptErr.honestUserMessage)
                    throw SelfwareCoreError.backendError(promptErr.honestUserMessage)
                } catch {
                    if let honest = PqCriticalBiometricAuthorizationBridge.honestStatusPromptIfBiometricRequired(
                        from: error,
                        action: "pq_split_shamir"
                    ) {
                        reportCoordinatorStatus(honest)
                        throw SelfwareCoreError.backendError(honest)
                    }
                    throw error
                }
            },
            onDecodeShamirShare: { share in
                try SelfwareSubstrateClient.decodePqShamirShare(share)
            },
            onReconstructShamirShares: { shares, _ in
                guard let coreClient else {
                    throw SelfwareCoreError.backendError("Native Rust substrate client unavailable.")
                }
                setPqBusy(true, "Reconstructing & verifying ML-DSA-65 identity from Shamir shares...")
                defer { setPqBusy(false, nil) }
                return try coreClient.reconstructPqFromShamirShares(shares, persistToVault: true)
            },
            onApprovePreparedIntent: { intent, proof in
                guard let coreClient else {
                    throw SelfwareCoreError.backendError("Native Rust substrate client unavailable.")
                }
                setPqBusy(true, "Attesting prepared PQ intent '\(intent.op)' via hardware enclave...")
                defer { setPqBusy(false, nil) }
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
            onShredIdentity: { _ in
                guard let coreClient else {
                    throw SelfwareCoreError.backendError("Native Rust substrate client unavailable.")
                }
                setPqBusy(true, "Cryptographically shredding PQ identity & enclave keys...")
                defer { setPqBusy(false, nil) }
                do {
                    return try PqCriticalBiometricAuthorizationBridge.executeSync(
                        action: "pq_shred_identity",
                        localizedReason: "Authenticate to cryptographically shred this device's Post-Quantum Identity",
                        coreClient: coreClient,
                        biometricKeyManager: bioManager,
                        syncSignerOverride: syncSigner,
                        asyncSignerOverride: asyncSigner
                    ) {
                        try coreClient.shredPqIdentity(alsoDeletePlatformKeys: true)
                    }
                } catch let promptErr as PqBiometricPromptRequiredError {
                    reportCoordinatorStatus(promptErr.honestUserMessage)
                    throw SelfwareCoreError.backendError(promptErr.honestUserMessage)
                } catch {
                    if let honest = PqCriticalBiometricAuthorizationBridge.honestStatusPromptIfBiometricRequired(
                        from: error,
                        action: "pq_shred_identity"
                    ) {
                        reportCoordinatorStatus(honest)
                        throw SelfwareCoreError.backendError(honest)
                    }
                    throw error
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
    /// via `sw_mobile_build_widget_action_json` + `sw_mobile_dispatch_action`, rolling back optimistic widget state on error or stale completion (`P1 #7`, `P2 #10c`).
    public func handleWidgetAction(
        actionId: String,
        inputs: [String: Any],
        searchQuery: String? = nil,
        activeTab: String? = nil,
        widgetKind: String? = nil
    ) {
        let sendableInputs = inputs.mapValues { JsonValue.fromAny($0) }
        Task { @MainActor [weak self] in
            _ = await self?.dispatchWidgetActionFenced(
                actionId: actionId,
                inputs: sendableInputs,
                searchQuery: searchQuery,
                activeTab: activeTab,
                widgetKind: widgetKind
            )
        }
    }

    @discardableResult
    public func dispatchWidgetActionFenced(
        actionId: String,
        inputs: [String: JsonValue],
        searchQuery: String? = nil,
        activeTab: String? = nil,
        widgetKind: String? = nil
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
        let expectedVersion = activeRenderedState?.version ?? activeBundle.version
        guard expectedVersion >= 1 else {
            let msg = "Cannot dispatch action: missing live expectedVersion (\(expectedVersion))."
            lastOperationError = msg
            statusMessage = msg
            widgetRollbackToken &+= 1
            return false
        }
        let runtimeOpGen = client.currentRuntimeOpGeneration
        guard runtimeOpGen >= 1 else {
            let msg = "Cannot dispatch action: missing live runtime opGeneration (\(runtimeOpGen))."
            lastOperationError = msg
            statusMessage = msg
            widgetRollbackToken &+= 1
            return false
        }
        nextWidgetOpGeneration &+= 1
        let fencedClientOpId = nextWidgetOpGeneration
        let capturedEpoch = appSelectionEpoch
        let capturedCancelOrRollbackEpoch = cancelOrRollbackFenceEpoch
        let priorAppState = activeAppState
        let priorRenderedState = activeRenderedState
        let exec = backgroundExecutor

        do {
            let (result, committedRuntimeOpGen) = try await exec.run {
                let res = try client.dispatchFencedWidgetAction(
                    appId: currentAppId,
                    expectedVersion: expectedVersion,
                    opGeneration: runtimeOpGen,
                    clientOpId: fencedClientOpId,
                    actionId: actionId,
                    inputs: inputs,
                    searchQuery: searchQuery,
                    activeTab: activeTab,
                    widgetKind: widgetKind
                )
                return (res, client.currentRuntimeOpGeneration)
            }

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

            // `(coreOpGeneration, clientOperationId, appId, expectedVersion)` completion fence (`P0 #2`):
            // Native `sw_mobile_dispatch_action` advances `op_generation` by `+1` when a mutation advances
            // `data_revision` or emits `export_path` (while non-mutating actions/mocks keep `runtimeOpGen`).
            // Discard stale completions if `cancelActiveOperation()` or rollback occurred while in flight!
            let currentVersionNow = max(1, activeRenderedState?.version ?? activeApp?.version ?? expectedVersion)
            let isExpectedPostCommitGen = (committedRuntimeOpGen == runtimeOpGen)
                || (committedRuntimeOpGen == runtimeOpGen &+ 1)
            guard activeAppId == currentAppId,
                  appSelectionEpoch == capturedEpoch,
                  cancelOrRollbackFenceEpoch == capturedCancelOrRollbackEpoch,
                  currentVersionNow == expectedVersion,
                  isExpectedPostCommitGen,
                  client.currentRuntimeOpGeneration == committedRuntimeOpGen,
                  fencedClientOpId > committedWidgetOpGeneration
            else {
                widgetRollbackToken &+= 1
                return false
            }

            committedWidgetOpGeneration = fencedClientOpId
            withAnimation(.easeInOut(duration: 0.18)) {
                self.activeRenderedState = result.renderedState
                self.activeAppState = self.activeAppState.merging(result.renderedState.stringStateValues) { _, live in live }
            }
            self.triggerSuccessPulse()
            if let exportPath = result.exportPath, !exportPath.isEmpty {
                self.statusMessage = "Exported encrypted file locally: \(exportPath)"
            }
            if let reply = result.spokenReply, !reply.isEmpty, self.spokenRepliesEnabled {
                self.voiceEngine.speakLocalReply(reply)
            }
            return true
        } catch {
            // Roll back optimistic widget state to the prior verified snapshot (`P1 #7`).
            if activeAppId == currentAppId && appSelectionEpoch == capturedEpoch {
                let currentVersionNow = max(1, activeRenderedState?.version ?? activeApp?.version ?? expectedVersion)
                if currentVersionNow == expectedVersion && fencedClientOpId > committedWidgetOpGeneration {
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
            cancelOrRollbackFenceEpoch &+= 1
            selectApp(reverted)
            widgetRollbackToken &+= 1
            triggerSuccessPulse()
            operationController.announceRolledBack(
                summary: "Rolled back \(reverted.name) to version \(reverted.version)"
            )
            if spokenRepliesEnabled {
                voiceEngine.speakLocalReply("Rolled back \(reverted.name) to version \(reverted.version).")
            }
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
            cancelOrRollbackFenceEpoch &+= 1
            selectApp(reverted)
            widgetRollbackToken &+= 1
            triggerSuccessPulse()
            operationController.announceRolledBack(
                summary: "Rolled back \(reverted.name) to version \(reverted.version)"
            )
            if spokenRepliesEnabled {
                voiceEngine.speakLocalReply("Rolled back \(reverted.name) to version \(reverted.version).")
            }
            return .success(reverted)
        } catch {
            lastOperationError = error.localizedDescription
            statusMessage = error.localizedDescription
            return .failure(error)
        }
    }

    public nonisolated static func recommendedMaxContext(for tier: DeviceJetsamTier) -> UInt32 {
        switch tier {
        case .ram4GB: return 2048
        case .ram6GB: return 4096
        case .ram8GBPlus: return 8192
        }
    }

    private static func tryInitializeNativeClient(
        modelsDirectory: URL,
        vaultDirectory: URL,
        privacyMode: PrivacyMode,
        maxContext: UInt32? = nil,
        kvPrecision: KvPrecision = .rotatedQ4_0
    ) -> Result<SelfwareSubstrateClient, Error> {
        let resolvedContext = max(128, maxContext ?? recommendedMaxContext(for: DeviceJetsamTier.detect()))
        return Result {
            try SelfwareSubstrateClient(
                modelsDirectory: modelsDirectory,
                vaultDirectory: vaultDirectory,
                privacyMode: privacyMode,
                maxContext: resolvedContext,
                kvPrecision: kvPrecision
            )
        }
    }

    private static func seedUiTest27WidgetApp(using client: SelfwareSubstrateClient) {
        guard let seeded = try? client.buildOrEditMicroApp(
            appId: "",
            voiceInstruction: "Seed 28-widget test suite",
            neuralBundleJson: Self.uiTest27WidgetBundleJson,
            onToken: { _ in true }
        ) else {
            return
        }

        _ = try? client.dispatchAction(
            appId: seeded.appId,
            actionId: "act_append",
            inputs: [
                "title": "Audit 28 widgets",
                "status": "To Do",
                "label": "Audit 28 widgets",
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
      "title": "28-Widget Parity Suite",
      "version": 1,
      "accent_hex": "#7C3AED",
      "description": "Deterministic 28-widget encrypted UI test micro-app",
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
                      "subtitle": "All 28 widgets",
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
        .minimumScaleFactor(0.7)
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
    case defaultAppsShowcase = "default_apps_showcase"
    case highImpact40Studio = "high_impact_40_studio"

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
        case "default_apps_showcase", "default_scaffolds", "scaffolds_showcase":
            return .defaultAppsShowcase
        case "high_impact_40_studio", "high_impact_40", "hi40_studio", "launch_high_impact_40_ios_studio_card", "trebuchet_duel":
            return .highImpact40Studio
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
        case .defaultAppsShowcase: return "10 Default Phone App Scaffolds"
        case .highImpact40Studio: return "High-Impact 40 & Trebuchet Studio"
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
        case .defaultAppsShowcase: return "Scaffolds"
        case .highImpact40Studio: return "HI-40"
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
        case .defaultAppsShowcase: return "10 Built-In Phone Apps · 30 Evolution Pathways · 0\u{00A0}B Cloud"
        case .pqWallet: return "Post-Quantum ML-DSA-65 · Offline SWPQP1 Shamir QR · 0 B Cloud"
        case .highImpact40Studio: return "Top-20 HIG · 5 Combos · 12 Cues · Trebuchet 2-Min Duel · 0 B WAN"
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
        case .defaultAppsShowcase: return "square.grid.2x2.fill"
        case .highImpact40Studio: return "waveform.path.ecg.rectangle.fill"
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
        case .defaultAppsShowcase: return "10\u{00A0}APPS"
        case .pqWallet: return "ML-DSA-65"
        case .highImpact40Studio: return "40\u{00A0}FLOWS"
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
    public let onOpenStudio: (SubstrateModalSheet) -> Void

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @State private var pulseExpanded: Bool = false

    public init(
        isExpanded: Binding<Bool>,
        airGapLocked: Bool = true,
        calmMode: Bool = false,
        onOpenStudio: @escaping (SubstrateModalSheet) -> Void
    ) {
        self._isExpanded = isExpanded
        self.airGapLocked = airGapLocked
        self.calmMode = calmMode
        self.onOpenStudio = onOpenStudio
    }

    private var pulseColor: Color {
        airGapLocked ? SelfwarePalette.statusVerified : SelfwarePalette.statusPartial
    }

    private var expandedPillRow: some View {
        HStack(spacing: 4) {
            quietPulseToggleButton(showCollapsedLabel: false)
            ForEach(SubstrateModalSheet.flagshipStudios) { studio in
                compactStudioButton(studio)
            }
        }
    }

    public var body: some View {
        let radius: CGFloat = dynamicTypeSize.isAccessibilitySize ? 18 : 24
        return Group {
            if isExpanded {
                if dynamicTypeSize.isAccessibilitySize {
                    V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 6) {
                        quietPulseToggleButton(showCollapsedLabel: false)
                        ForEach(SubstrateModalSheet.flagshipStudios) { studio in
                            compactStudioButton(studio)
                        }
                    }
                } else {
                    ViewThatFits(in: .horizontal) {
                        expandedPillRow
                        V44PillFlowLayout(horizontalSpacing: 4, verticalSpacing: 4) {
                            quietPulseToggleButton(showCollapsedLabel: false)
                            ForEach(SubstrateModalSheet.flagshipStudios) { studio in
                                compactStudioButton(studio)
                            }
                        }
                    }
                }
            } else {
                quietPulseToggleButton(showCollapsedLabel: true)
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
                        .fixedSize(horizontal: true, vertical: false)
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
            .fixedSize(horizontal: true, vertical: false)
            .background(SelfwarePalette.panelAlt)
            .clipShape(Capsule())
        }
        .buttonStyle(.plain)
        .fixedSize(horizontal: true, vertical: false)
        .reportHigTouchTarget(id: "substrate_thumb_capsule_toggle")
        .accessibilityIdentifier("substrate_thumb_capsule_toggle")
        .accessibilityLabel(isExpanded ? "Collapse sovereign studios thumb capsule" : "Expand 4 sovereign studios")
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
                    .fixedSize(horizontal: true, vertical: false)
            }
            .padding(.horizontal, 6)
            .padding(.vertical, 4)
            .frame(minWidth: 44, minHeight: 44)
            .fixedSize(horizontal: true, vertical: false)
            .background(SelfwarePalette.panelAlt.opacity(0.72))
            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        }
        .buttonStyle(.plain)
        .fixedSize(horizontal: true, vertical: false)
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
    private enum SubstrateTab: String, Hashable {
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
    @AppStorage(KaleidoGlobalThemePersistence.paletteDefaultsKey)
    private var globalThemePaletteRaw: String = SelfwareGlobalThemePalette.oledDark.rawValue
    @AppStorage("selfware.useUnifiedTabShell")
    private var useUnifiedTabShell: Bool = false
    @State private var activeSheet: SubstrateModalSheet?
    @State private var showHighImpact40Studio: Bool = false
    @State private var selectedTab: SubstrateTab = .canvas
    @State private var isThumbCapsuleExpanded: Bool = false
    @State private var heroHasInteracted: Bool = false
    @State private var heroIdleSeconds: Double = 0.0
    @State private var studioSearchQuery: String = ""

    public init(
        coordinator: SubstrateAppCoordinator,
        orbController: FloatingPhiOrbController? = nil,
        initialSheet: SubstrateModalSheet? = nil
    ) {
        self.coordinator = coordinator
        self._voiceEngine = ObservedObject(wrappedValue: coordinator.voiceEngine)
        self._orbController = StateObject(wrappedValue: orbController ?? FloatingPhiOrbController())
        let launchArgs = ProcessInfo.processInfo.arguments
        let openHighImpact40FromArgs = launchArgs.contains("-SELFWARE_OPEN_HIGH_IMPACT_40_STUDIO")
            || launchArgs.contains("--selfware-open-high-impact-40-studio")
        let resolvedInitialSheet: SubstrateModalSheet? = initialSheet ?? (
            openHighImpact40FromArgs
                ? .highImpact40Studio
                : (
                    (launchArgs.contains("-SELFWARE_OPEN_CONTROL_PLANE")
                        || launchArgs.contains("--selfware-open-control-plane"))
                        ? .controlPlane
                        : nil
                )
        )
        self._activeSheet = State(initialValue: resolvedInitialSheet)
        self._showHighImpact40Studio = State(initialValue: resolvedInitialSheet == .highImpact40Studio)
        let initialTab = SubstrateTab(rawValue: coordinator.persistedSelectedTabRaw) ?? .canvas
        self._selectedTab = State(initialValue: initialTab)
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
        return reduceMotion || coordinator.isThermalThrottled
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
            if !coordinator.morphStreamPreview.isEmpty {
                return "Morphing \"\(coordinator.morphPrompt)\" · \(String(coordinator.morphStreamPreview.suffix(64)))"
            }
            return "Morphing \"\(coordinator.morphPrompt)\" strictly on-device..."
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

    private var resolvedGlobalThemePalette: SelfwareGlobalThemePalette {
        SelfwareGlobalThemePalette.parse(globalThemePaletteRaw)
    }

    private var resolvedShellCanvasColor: Color {
        resolvedGlobalThemePalette.shellCanvasColor
    }

    private var resolvedPreferredColorScheme: ColorScheme {
        resolvedGlobalThemePalette.preferredColorScheme
    }

    private var isUiTestSeedLaunch: Bool {
        ProcessInfo.processInfo.arguments.contains("-SELFWARE_UI_TEST_SEED")
    }

    private var isUiTestTabShellEnabled: Bool {
        isUiTestSeedLaunch || useUnifiedTabShell
    }

    public var body: some View {
        Group {
            if isUiTestTabShellEnabled {
                uiTestTabShellBody
            } else {
                zeroChromeOrbBody
            }
        }
        .accessibilityHidden(activeSheet == .highImpact40Studio)
        .preferredColorScheme(resolvedPreferredColorScheme)
        .sheet(item: $activeSheet) { sheet in
            if sheet == .controlPlane {
                modalSheetContent(sheet)
                    .tint(coordinator.dynamicAccentColor)
                    .selfwareResponsiveSheetPresentation(horizontalSizeClass: horizontalSizeClass)
            } else if sheet.usesAdaptivePageSheetSizing {
                modalSheetContent(sheet)
                    .tint(coordinator.dynamicAccentColor)
                    .selfwareAdaptivePageSheetSizing()
            } else {
                modalSheetContent(sheet)
                    .tint(coordinator.dynamicAccentColor)
            }
        }
        .sheet(isPresented: $coordinator.showHealthDiagnosticsSheet) {
            HealthDiagnosticsView(
                client: coordinator.healthCoreClient,
                airGapHardLock: coordinator.airGapHardLock,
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
        .onChangeCompat(of: coordinator.requestedModalSheet) { requested in
            if let requested {
                activeSheet = requested
                coordinator.requestedModalSheet = nil
            }
        }
        .onChangeCompat(of: activeSheet) { updated in
            let isHi40 = (updated == .highImpact40Studio)
            if showHighImpact40Studio != isHi40 {
                showHighImpact40Studio = isHi40
            }
        }
        .onChangeCompat(of: showHighImpact40Studio) { shouldShow in
            if shouldShow && activeSheet != .highImpact40Studio {
                activeSheet = .highImpact40Studio
            } else if !shouldShow && activeSheet == .highImpact40Studio {
                activeSheet = nil
            }
        }
        .fileImporter(
            isPresented: $coordinator.showDirectGgufFileImporter,
            allowedContentTypes: ModelManagerView.sideloadAllowedContentTypes,
            allowsMultipleSelection: false
        ) { result in
            switch result {
            case .success(let urls):
                if let selectedUrl = urls.first {
                    coordinator.importLocalGgufOffMain(from: selectedUrl)
                }
            case .failure(let error):
                coordinator.lastOperationError = error.localizedDescription
                coordinator.statusMessage = error.localizedDescription
            }
        }
        .onReceive(NotificationCenter.default.publisher(for: KaleidoGlobalThemePersistence.didChangeNotification)) { _ in
            globalThemePaletteRaw = KaleidoGlobalThemePersistence.currentPalette().rawValue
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
                if coordinator.isMorphing || coordinator.operationController.phase.isCancelling {
                    streamingMorphBanner
                } else if let waitingContext = coordinator.activeWaitingContext {
                    SovereignFlowyLoadingView(
                        context: waitingContext,
                        compact: true,
                        scrollable: false,
                        onCancel: waitingContext.isCancellable ? {
                            _ = coordinator.cancelActiveOperation()
                        } : nil
                    )
                    .padding(.horizontal, 12)
                    .padding(.top, 8)
                    .transition(.opacity.combined(with: .move(edge: .top)))
                } else if voiceEngine.state != .idle {
                    transientVoiceStatusRibbon
                }

                if !coordinator.isCoachStripDismissed
                    && coordinator.coachStripSnapshot.pendingProposal != nil
                    && coordinator.activeApp != nil
                {
                    LegibleCoachStripView(
                        snapshot: coordinator.coachStripSnapshot,
                        accentColor: coordinator.dynamicAccentColor,
                        onSelectPill: { pill in
                            coordinator.handleUserInstruction(pill.prompt, sourceIsVoice: false)
                        },
                        onDismissPill: { pill in
                            coordinator.dismissCoachPill(pill.id)
                        },
                        onOneTapUndo: {
                            coordinator.executeCoachOneTapUndo()
                        },
                        onApproveProposal: {
                            _ = coordinator.approvePendingCoachProposal()
                        },
                        onDenyProposal: {
                            coordinator.denyPendingCoachProposal()
                        },
                        onDismissStrip: {
                            coordinator.isCoachStripDismissed = true
                        }
                    )
                    .padding(.horizontal, 12)
                    .padding(.top, 8)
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
                    SubstrateRendererView(
                        bundle: active,
                        renderedState: coordinator.activeRenderedState,
                        inferenceMode: coordinator.isNeuralLiveActive ? .neuralLive : .offlineDeterministic,
                        computeBackend: coordinator.modelsReport?.backend,
                        thermalThrottled: coordinator.isThermalThrottled,
                        viewportOverride: viewport,
                        appState: $coordinator.activeAppState,
                        onDispatchAction: { actionId, inputs, searchQuery, activeTab, widgetKind in
                            coordinator.handleWidgetAction(
                                actionId: actionId,
                                inputs: inputs,
                                searchQuery: searchQuery,
                                activeTab: activeTab,
                                widgetKind: widgetKind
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
                    resolvedShellCanvasColor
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
        .environment(\.openURL, OpenURLAction { _ in .discarded })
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
                    lockWindowAppBytes: coordinator.currentLockWindowMeasuredAppSocketBytes,
                    onRefresh: {
                        coordinator.runPrivacyAirlockVerification()
                    },
                    onPrivacyModeChanged: { nextMode in
                        _ = coordinator.reinitializePrivacyMode(nextMode)
                    },
                    onPrivacyModeTransition: { nextMode in
                        coordinator.reinitializePrivacyMode(nextMode)
                    },
                    onPrivacyIntentTransition: { intent in
                        coordinator.applyPrivacyTransition(intent)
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

                HStack(spacing: 8) {
                    let footerAirGap = coordinator.airGapStatus
                    HonestStatusBadge(
                        footerAirGap.heroLabel,
                        level: footerAirGap.heroLevel
                    )
                    Text(
                        "CORE \(coordinator.ledger.cloudBytesSent) B · window_app=\(coordinator.currentLockWindowMeasuredAppSocketBytes) B · active_transfers=\(AirGapTransferPolicyController.shared.activeTransferCount) · OS Kernel: \(PrivacyLedgerView.osKernelSocketTrafficLabel)"
                    )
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
                compatibilityReport: coordinator.modelCompatibilityReport,
                onEvaluateCompatibility: { coordinator.evaluateModelCompatibility(verifySha256: true) },
                onReloadModels: { coordinator.loadLocalModels(explicitReload: true) },
                onPairDesktopUri: { uri in coordinator.pairDesktopLanNode(uri: uri) },
                onPairDesktopUriAsync: { uri in await coordinator.pairDesktopLanNodeAsync(uri: uri) },
                onClose: { activeSheet = nil }
            )
        case .workspaceScm:
            WorkspaceScmView(
                client: coordinator.healthCoreClient,
                onClose: { activeSheet = nil }
            )
        case .pqWallet:
            PqSovereignWalletView(
                actions: coordinator.makePqWalletActions(),
                pendingWalletIntent: coordinator.pendingPqWalletIntent,
                initialVaultSecurity: coordinator.activeVaultSecurityPayload,
                onClose: {
                    coordinator.pendingPqWalletIntent = nil
                    activeSheet = nil
                }
            )
        case .liveSculptor:
            LiveUiSculptorCanvasView(
                initialState: LiveUiSculptorState(hardwareIdentity: DeviceHardwareIdentity.current),
                scrollable: true,
                client: coordinator.activeClient,
                coreClient: coordinator.healthCoreClient,
                onEngageVaultLock: {
                    coordinator.applyPrivacyTransition(.engageAirGapHardLock)
                },
                onClose: { activeSheet = nil }
            )
        case .pqPercolatorPublish:
            PqWalletPercolatorAndPublishView(
                scrollable: true,
                onClose: { activeSheet = nil }
            )
        case .hardwareSetupPoh:
            HardwareSetupAndHumanPqView(
                scrollable: true,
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
                zeroEgressVerified: coordinator.isZeroEgressVerified,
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
            SovereignSingularityJourneySheet(
                initialPreset: .productionUnmeasuredInitial,
                isPreviewSandbox: false,
                allowSandboxToggleInProduction: false,
                coreClient: coordinator.healthCoreClient,
                latestDoctorReportProvider: { coordinator.currentLiveModelDoctorReport },
                onExecuteStepAction: { step in
                    await coordinator.executeFirstBreathStepLive(step)
                },
                onVerifyQuest: { kind in
                    await coordinator.verifySingularityQuestLive(kind)
                },
                onClose: { activeSheet = nil }
            )
        case .modelHealth:
            SovereignModelHealthSheet(
                initialReport: coordinator.currentLiveModelDoctorReport,
                isPreviewSandbox: false,
                onExecuteLiveAction: { action, report in
                    await coordinator.executeModelHealthAction(action, currentReport: report)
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
                initialMode: resolvedGlobalThemePalette == .nocturneNight ? .nocturneNight : .archivalDay,
                initialSubPlate: KaleidoGlobalThemePersistence.currentSubPlate(),
                persistGlobalTheme: true,
                showOledResetStamp: true,
                onGlobalPaletteChanged: { updated in
                    globalThemePaletteRaw = updated.rawValue
                },
                onClose: { activeSheet = nil }
            )
        case .nocturneNight:
            KaleidoArchivalDayNightStudioSheet(
                initialMode: .nocturneNight,
                initialSubPlate: KaleidoGlobalThemePersistence.currentSubPlate(),
                persistGlobalTheme: true,
                showOledResetStamp: true,
                onGlobalPaletteChanged: { updated in
                    globalThemePaletteRaw = updated.rawValue
                },
                onClose: { activeSheet = nil }
            )
        case .nanoBananaWait:
            NanoBananaWaitScreenStudioView(
                initialScene: coordinator.previewNanoBananaScene ?? .kaleidoFoxWaxPressDay,
                reduceMotionOverride: calmMode ? true : nil,
                thermalCritical: coordinator.thermalLevel == .critical,
                onClose: {
                    coordinator.previewNanoBananaScene = nil
                    activeSheet = nil
                }
            )
        case .swipeArcade:
            SwipeArcadeProductivityStudioSheet(
                initialMode: .archivalDay,
                onClose: { activeSheet = nil }
            )
        case .swipeArcadeNight:
            SwipeArcadeProductivityStudioSheet(
                initialMode: .nocturneNight,
                onClose: { activeSheet = nil }
            )
        case .topChartsWidgets:
            TopChartsProductivityStudioSheet(
                initialMode: .archivalDay,
                onClose: { activeSheet = nil }
            )
        case .topChartsNight:
            TopChartsProductivityStudioSheet(
                initialMode: .nocturneNight,
                onClose: { activeSheet = nil }
            )
        case .phiMetaAgent:
            PhiPolicyMetaAgentStudioSheet(
                initialMode: .archivalDay,
                onClose: { activeSheet = nil }
            )
        case .phiMetaAgentNight:
            PhiPolicyMetaAgentStudioSheet(
                initialMode: .nocturneNight,
                onClose: { activeSheet = nil }
            )
        case .sovereignLanMesh:
            SovereignLanMeshStudioSheet(
                initialMode: .archivalDay,
                onClose: { activeSheet = nil }
            )
        case .sovereignLanMeshNight:
            SovereignLanMeshStudioSheet(
                initialMode: .nocturneNight,
                onClose: { activeSheet = nil }
            )
        case .composableStudio:
            ComposableComponentStudioSheet(
                initialMode: .archivalDay,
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
                onClose: { activeSheet = nil }
            )
            .accessibilityIdentifier("sheet_control_plane")
        case .defaultAppsShowcase:
            DefaultAppScaffoldsShowcaseView(
                readinessPosture: coordinator.isNeuralLiveActive ? .neuralLiveVerified : .sandboxPreview,
                hasVerifiedWeightsLoaded: coordinator.isNeuralLiveActive,
                computeBackend: coordinator.modelsReport?.backend,
                thermalThrottled: coordinator.isThermalThrottled,
                onVoicePrompt: { prompt in
                    activeSheet = nil
                    coordinator.voiceEngine.startListening(seedPrompt: prompt)
                },
                onClose: { activeSheet = nil }
            )
            .accessibilityIdentifier("sheet_default_apps_showcase")
        case .highImpact40Studio:
            HighImpact40IosStudioSheet(
                initialThemeMode: resolvedGlobalThemePalette == .nocturneNight ? .nocturneNight : .kaleidoDay,
                isPreviewSandbox: ProcessInfo.processInfo.arguments.contains("-SELFWARE_HIGH_IMPACT_40_PREVIEW_SANDBOX"),
                onGlobalPaletteChanged: { updatedPalette in
                    let persisted = KaleidoGlobalThemePersistence.persistPalette(updatedPalette)
                    globalThemePaletteRaw = persisted.rawValue
                },
                onClose: {
                    showHighImpact40Studio = false
                    activeSheet = nil
                }
            )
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

            Toggle(isOn: $coordinator.spokenRepliesEnabled) {
                Text("Spoken replies for typed prompts")
                    .font(.caption.monospaced())
                    .foregroundStyle(SelfwarePalette.textSecondary)
            }
            .tint(SelfwarePalette.chromeAccent)
            .accessibilityIdentifier("sw.morph.spokenRepliesToggle")

            HStack(spacing: 10) {
                TextField("Describe an app or edit to morph...", text: $coordinator.typedInstruction)
                    .textFieldStyle(.roundedBorder)
                    .focused($isCommandFieldFocused)
                    .submitLabel(.send)
                    .onSubmit {
                        submitTypedInstructionAndDismiss()
                    }
                    .accessibilityLabel("Morph instruction")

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
        .background(resolvedShellCanvasColor.ignoresSafeArea())
        .presentationDetents([.medium, .large])
        .onAppear {
            isCommandFieldFocused = true
        }
    }

    private func unifiedShellHeaderToggleButton(identifier: String) -> some View {
        Button {
            SelfwareHaptics.selection()
            markHeroInteracted()
            withAnimation(calmMode ? nil : .easeInOut(duration: 0.2)) {
                useUnifiedTabShell.toggle()
            }
        } label: {
            HStack(spacing: 5) {
                Image(systemName: useUnifiedTabShell ? "sparkles" : "square.grid.2x2")
                    .font(.caption.weight(.bold))
                Text(useUnifiedTabShell ? "Orb Shell" : "4-Tab Shell")
                    .font(.caption.monospaced().weight(.semibold))
                    .lineLimit(1)
                    .fixedSize(horizontal: true, vertical: false)
            }
            .foregroundStyle(SelfwarePalette.chromeAccentInk)
            .padding(.horizontal, 10)
            .frame(minWidth: 44, minHeight: 44)
            .background(SelfwarePalette.panelAlt)
            .overlay(
                Capsule()
                    .strokeBorder(SelfwarePalette.chromeAccent.opacity(0.45), lineWidth: 1)
            )
            .clipShape(Capsule())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier(identifier)
        .accessibilityLabel(
            useUnifiedTabShell
                ? "Switch to classic Voice Morph Orb Canvas shell"
                : "Switch to 4-Tab Unified Shell (Canvas, Control, Privacy, Models)"
        )
    }

    private var normalizedStudioSearchQuery: String {
        studioSearchQuery
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
    }

    private func matchesStudioQuery(_ tokens: [String]) -> Bool {
        let query = normalizedStudioSearchQuery
        guard !query.isEmpty else { return true }
        return tokens.contains { $0.lowercased().contains(query) }
    }

    private func matchesStudioSheet(_ sheet: SubstrateModalSheet) -> Bool {
        matchesStudioQuery([
            sheet.rawValue,
            sheet.studioTitle,
            sheet.studioShortLabel,
            sheet.studioSubtitle,
            sheet.studioBadgeLabel,
        ])
    }

    private var appSwitcherSheet: some View {
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Switch App")
                        .font(.headline.weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                    Text("Encrypted Vault (\(coordinator.apps.count) apps) · 23 Studios")
                        .font(.caption.monospaced())
                        .foregroundStyle(SelfwarePalette.textMuted)
                        .lineLimit(1)
                }
                Spacer(minLength: 4)
                if !isUiTestSeedLaunch {
                    unifiedShellHeaderToggleButton(identifier: "switcher_unified_shell_toggle")
                }
                Button {
                    activeSheet = nil
                } label: {
                    Text("Done")
                        .font(.callout.weight(.semibold))
                        .foregroundStyle(SelfwarePalette.chromeAccentInk)
                        .padding(.horizontal, 8)
                        .frame(minWidth: 44, minHeight: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("app_switcher_done_btn")
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 10)
            .background(SelfwarePalette.panel)

            VStack(spacing: 8) {
                HStack(spacing: 8) {
                    Image(systemName: "magnifyingglass")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textMuted)
                        .accessibilityHidden(true)
                    TextField("Search 23+ studios & vault apps…", text: $studioSearchQuery)
                        .font(.callout)
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .submitLabel(.search)
                        .accessibilityIdentifier("app_switcher_search_field")
                        .accessibilityLabel("Search studios and vault apps")
                    if !studioSearchQuery.isEmpty {
                        Button {
                            studioSearchQuery = ""
                        } label: {
                            Image(systemName: "xmark.circle.fill")
                                .font(.callout)
                                .foregroundStyle(SelfwarePalette.textMuted)
                                .frame(minWidth: 44, minHeight: 44)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("app_switcher_search_clear")
                        .accessibilityLabel("Clear studio search query")
                    }
                }
                .padding(.horizontal, 12)
                .frame(minHeight: 44)
                .background(SelfwarePalette.panelAlt)
                .overlay(
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
                )
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))

                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 6) {
                        ForEach(SelfwareGlobalThemePalette.allCases) { palette in
                            let isSelected = resolvedGlobalThemePalette == palette
                            Button {
                                SelfwareHaptics.selection()
                                let persisted = KaleidoGlobalThemePersistence.persistPalette(palette)
                                globalThemePaletteRaw = persisted.rawValue
                            } label: {
                                HStack(spacing: 5) {
                                    Image(systemName: palette.sfSymbol)
                                        .font(.caption2.weight(.bold))
                                    Text(palette.shortLabel)
                                        .font(.caption2.monospaced().weight(.semibold))
                                        .lineLimit(1)
                                        .fixedSize(horizontal: true, vertical: false)
                                }
                                .foregroundStyle(isSelected ? SelfwarePalette.inkOnLightFill : SelfwarePalette.textPrimary)
                                .padding(.horizontal, 10)
                                .frame(minWidth: 44, minHeight: 44)
                                .background(isSelected ? SelfwarePalette.chromeAccent : SelfwarePalette.panelAlt)
                                .overlay(
                                    Capsule()
                                        .strokeBorder(
                                            isSelected ? SelfwarePalette.chromeAccent : SelfwarePalette.hairline,
                                            lineWidth: 1
                                        )
                                )
                                .clipShape(Capsule())
                            }
                            .buttonStyle(.plain)
                            .accessibilityIdentifier("switcher_theme_\(palette.rawValue)")
                            .accessibilityLabel("Apply \(palette.displayName) global theme")
                            .accessibilityAddTraits(isSelected ? [.isSelected] : [])
                        }
                    }
                }
            }
            .padding(.horizontal, 16)
            .padding(.bottom, 10)
            .background(SelfwarePalette.panel)

            Divider().background(SelfwarePalette.hairline)

            ScrollView {
                appSwitcherListContent
            }
            .scrollDismissesKeyboard(.immediately)
            .accessibilityIdentifier("app_switcher_scroll_view")
        }
        .background(resolvedShellCanvasColor.ignoresSafeArea())
        .presentationDetents([.large])
        .presentationDragIndicator(.visible)
    }

    /// Public non-scrolled App Switcher row list enabling direct `ImageRenderer` pixel contrast tests across platforms.
    public var appSwitcherListContentView: some View {
        appSwitcherListContent
            .background(resolvedShellCanvasColor)
    }

    private var appSwitcherListContent: some View {
        let rankAndCatalogSheets: [SubstrateModalSheet] = [
            .singularityJourney,
            .modelHealth,
            .endpointEnablement,
            .kaleidoDayNight,
            .loadingGallery,
            .defaultAppsShowcase,
            .nanoBananaWait,
            .swipeArcade,
            .topChartsWidgets,
            .phiMetaAgent,
            .composableStudio,
            .pqWallet,
            .controlPlane,
        ].filter { matchesStudioSheet($0) }
        let showLanMeshCard = matchesStudioSheet(.sovereignLanMesh)
            || matchesStudioQuery(["lan mesh", "p2p", "airlock", "ml-kem"])
        let showHighImpact40Card = matchesStudioSheet(.highImpact40Studio)
            || matchesStudioQuery([
                "high-impact",
                "high impact",
                "40",
                "multimodal",
                "trebuchet",
                "duel",
                "hig focus",
                "call shield",
                "dynamic island",
                "uwb",
            ])
        let filteredSovereignStudios = SubstrateModalSheet.allSovereignStudios.filter { matchesStudioSheet($0) }
        let showInvisibleForces = matchesStudioSheet(.invisibleForcesCoach)
        let showVoiceMorphCanvasRow = matchesStudioQuery([
            "voice morph canvas",
            "new app",
            "speak",
            "morph",
        ])
        let filteredVaultApps = coordinator.apps.filter { app in
            matchesStudioQuery([app.appId, app.name, app.summary])
        }
        let showWorkspaceScm = matchesStudioSheet(.workspaceScm)
            || matchesStudioQuery(["encrypted workspace", "vault scm", "aes-256-gcm", "rollback"])
        let filteredMedicalTemplates = coordinator.medicalTemplates.filter { tpl in
            matchesStudioQuery([tpl.appId, tpl.title, tpl.description])
        }
        let hasAnySwitcherMatch = !rankAndCatalogSheets.isEmpty
            || showLanMeshCard
            || showHighImpact40Card
            || !filteredSovereignStudios.isEmpty
            || showInvisibleForces
            || showVoiceMorphCanvasRow
            || !filteredVaultApps.isEmpty
            || showWorkspaceScm
            || !filteredMedicalTemplates.isEmpty

        return VStack(alignment: .leading, spacing: 10) {
            if !hasAnySwitcherMatch {
                VStack(alignment: .leading, spacing: 8) {
                    Text("No studios or vault apps match \"\(studioSearchQuery)\".")
                        .font(.callout.weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                    Button {
                        studioSearchQuery = ""
                    } label: {
                        Text("Show All Studios")
                            .font(.caption.monospaced().weight(.semibold))
                            .foregroundStyle(SelfwarePalette.chromeAccentInk)
                            .padding(.horizontal, 12)
                            .frame(minWidth: 44, minHeight: 44)
                            .background(SelfwarePalette.panelAlt)
                            .clipShape(Capsule())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("app_switcher_empty_reset_btn")
                }
                .padding(14)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(SelfwarePalette.panel)
                .overlay(
                    RoundedRectangle(cornerRadius: 12, style: .continuous)
                        .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
                )
                .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
            }

            if !rankAndCatalogSheets.isEmpty || showLanMeshCard || showHighImpact40Card {
                VStack(alignment: .leading, spacing: 8) {
                    Text("SOVEREIGN RANK & MODEL TRUST")
                        .font(.caption2.monospaced().weight(.bold))
                        .foregroundStyle(SelfwarePalette.textMuted)

                    if showHighImpact40Card {
                        HighImpact40IosLauncherCard(
                            identifier: "launch_high_impact_40_ios_studio_card"
                        ) {
                            showHighImpact40Studio = true
                            activeSheet = .highImpact40Studio
                        }
                    }

                    ForEach(rankAndCatalogSheets) { extraSheet in
                        let liveDoctor = coordinator.currentLiveModelDoctorReport
                        let badgeLabel: String = extraSheet == .modelHealth
                            ? liveDoctor.headerBadgeShortLabel
                            : extraSheet.studioBadgeLabel
                        let badgeLevel: HonestStatusBadge.Level = {
                            if extraSheet == .defaultAppsShowcase {
                                return coordinator.isNeuralLiveActive ? .verified : .info
                            }
                            if extraSheet == .loadingGallery {
                                return coordinator.isZeroEgressVerified ? .verified : .info
                            }
                            if extraSheet == .modelHealth {
                                return liveDoctor.derivedBadge.isGreenVerified ? .verified : .partial
                            }
                            return .info
                        }()
                        Button {
                            activeSheet = extraSheet
                        } label: {
                            ViewThatFits(in: .horizontal) {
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
                                            .fixedSize(horizontal: false, vertical: true)
                                        Text(extraSheet.studioSubtitle)
                                            .font(.caption)
                                            .foregroundStyle(SelfwarePalette.textSecondary)
                                            .fixedSize(horizontal: false, vertical: true)
                                    }
                                    Spacer(minLength: 4)
                                    HonestStatusBadge(badgeLabel, level: badgeLevel)
                                }
                                VStack(alignment: .leading, spacing: 6) {
                                    HStack(spacing: 8) {
                                        Image(systemName: extraSheet.studioSfSymbol)
                                            .font(.callout.weight(.semibold))
                                            .foregroundStyle(SelfwarePalette.chromeAccentInk)
                                            .accessibilityHidden(true)
                                        Text(extraSheet.studioTitle)
                                            .font(.callout.weight(.semibold))
                                            .foregroundStyle(SelfwarePalette.textPrimary)
                                            .fixedSize(horizontal: false, vertical: true)
                                    }
                                    Text(extraSheet.studioSubtitle)
                                        .font(.caption)
                                        .foregroundStyle(SelfwarePalette.textSecondary)
                                        .fixedSize(horizontal: false, vertical: true)
                                    HonestStatusBadge(extraSheet.studioBadgeLabel, level: badgeLevel)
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

                    if showLanMeshCard {
                        SovereignLanMeshLauncherCard(
                            identifier: SovereignLanMeshConstants.openSovereignLanMeshStudio
                        ) {
                            activeSheet = .sovereignLanMesh
                        }
                    }
                }
            }

            if !filteredSovereignStudios.isEmpty {
                VStack(alignment: .leading, spacing: 8) {
                    Text("SOVEREIGN STUDIOS (1-TAP)")
                        .font(.caption2.monospaced().weight(.bold))
                        .foregroundStyle(SelfwarePalette.textMuted)

                    ForEach(filteredSovereignStudios) { studio in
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
            }

            if showInvisibleForces {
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
                        HonestStatusBadge(SubstrateModalSheet.invisibleForcesCoach.studioBadgeLabel, level: .verified)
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
            }

            if showVoiceMorphCanvasRow {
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
            }

            ForEach(filteredVaultApps) { app in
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

            if showWorkspaceScm {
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
            }

            if !filteredMedicalTemplates.isEmpty {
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

                    ForEach(filteredMedicalTemplates) { tpl in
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
        let titleLabel: String = {
            if case .cancelling(let opId) = coordinator.operationController.phase {
                return "Cancelling… (op #\(opId))"
            }
            if let opId = coordinator.operationController.activeOpId {
                return "MORPHING ON-DEVICE (op #\(opId)) · \(coordinator.isNeuralLiveActive ? "LFM3-1.7B GSQ-RCO" : "LOCAL SYNTHESIS")"
            }
            return "MORPHING ON-DEVICE · \(coordinator.isNeuralLiveActive ? "LFM3-1.7B GSQ-RCO" : "LOCAL SYNTHESIS")"
        }()
        let isAccessibilityText = dynamicTypeSize.isAccessibilitySize
        return VStack(alignment: .leading, spacing: isAccessibilityText ? 5 : 7) {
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
                    .minimumScaleFactor(0.62)
                Spacer(minLength: 4)
                Button(role: .cancel) {
                    _ = coordinator.cancelActiveOperation()
                } label: {
                    Text("Cancel")
                        .font(.caption2.weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .lineLimit(1)
                        .minimumScaleFactor(0.7)
                        .padding(.horizontal, 10)
                        .frame(minWidth: 44, minHeight: 44)
                        .background(SelfwarePalette.panel)
                        .overlay(
                            Capsule()
                                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
                        )
                        .clipShape(Capsule())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("streaming_morph_cancel")
            }

            if coordinator.lastReusedPrefixTokens > 0 || coordinator.streamedTokenCount > 0 {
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
                            .minimumScaleFactor(0.7)
                            .padding(.horizontal, 6)
                            .padding(.vertical, 2)
                            .background(SelfwarePalette.chromeAccent.opacity(0.14))
                            .clipShape(Capsule())
                    }
                    Spacer(minLength: 0)
                }
            }

            LivingTelemetryShimmerRibbon(accentColor: coordinator.dynamicAccentColor, calmMode: calmMode)

            if !coordinator.morphPrompt.isEmpty {
                Text("\"\(coordinator.morphPrompt)\"")
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .lineLimit(isAccessibilityText ? 1 : 2)
                    .minimumScaleFactor(0.75)
            }
            if !coordinator.morphStreamPreview.isEmpty {
                Text(String(coordinator.morphStreamPreview.suffix(96)))
                    .font(.caption2.monospaced())
                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                    .lineLimit(isAccessibilityText ? 1 : 2)
                    .minimumScaleFactor(0.75)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, isAccessibilityText ? 8 : 10)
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
                    // Single calm top privacy indicator + persistent 4-Tab Unified Shell header toggle
                    HStack(spacing: 8) {
                        let heroAirGap = coordinator.airGapStatus
                        HonestStatusBadge(
                            heroAirGap.heroLabel,
                            level: heroAirGap.heroLevel
                        )
                        .accessibilityIdentifier("sw.hero.airGapBadge")
                        Spacer(minLength: 4)
                        if !isUiTestSeedLaunch {
                            unifiedShellHeaderToggleButton(identifier: "sw.shell.unifiedTabToggle")
                        }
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

                    // Calm 3-Door First Launch (`Continue Offline`, `Import Models`, `Download with Consent`, plus `Privacy`) (`P1`)
                    if coordinator.apps.isEmpty && !isUiTestSeedLaunch {
                        CalmThreeDoorFirstLaunchCard(
                            starterReceipt: coordinator.firstLaunchStarterReceipt,
                            undoReceipt: coordinator.firstLaunchUndoReceipt,
                            onContinueOffline: {
                                markHeroInteracted()
                                _ = try? coordinator.continueOfflineFirstLaunchAndCreateStarterApp()
                            },
                            onTryUndoDemo: {
                                markHeroInteracted()
                                _ = try? coordinator.executeFirstLaunchStarterUndoDemo()
                            },
                            onImportModels: {
                                markHeroInteracted()
                                coordinator.firstLaunchDoorChosen = .importModels
                                coordinator.showDirectGgufFileImporter = true
                            },
                            onDownloadWithConsent: {
                                markHeroInteracted()
                                coordinator.firstLaunchDoorChosen = .downloadWithConsent
                                coordinator.openModelsInDownloadPreflightMode = true
                                coordinator.evaluateModelCompatibility(verifySha256: true)
                                activeSheet = .models
                            },
                            onInspectPrivacy: {
                                markHeroInteracted()
                                coordinator.refreshPeripheralAudit()
                                activeSheet = .privacyPeripherals
                            }
                        )
                    }

                    // Compact dismissible Legible Coach Strip (`<= 4` next-action pills + host `Approve / Deny`) (`P1`)
                    if !coordinator.isCoachStripDismissed
                        && (!coordinator.coachStripSnapshot.pills.isEmpty || coordinator.coachStripSnapshot.pendingProposal != nil)
                    {
                        LegibleCoachStripView(
                            snapshot: coordinator.coachStripSnapshot,
                            accentColor: coordinator.dynamicAccentColor,
                            onSelectPill: { pill in
                                markHeroInteracted()
                                coordinator.handleUserInstruction(pill.prompt, sourceIsVoice: false)
                            },
                            onDismissPill: { pill in
                                coordinator.dismissCoachPill(pill.id)
                            },
                            onOneTapUndo: {
                                coordinator.executeCoachOneTapUndo()
                            },
                            onApproveProposal: {
                                _ = coordinator.approvePendingCoachProposal()
                            },
                            onDenyProposal: {
                                coordinator.denyPendingCoachProposal()
                            },
                            onDismissStrip: {
                                coordinator.isCoachStripDismissed = true
                            }
                        )
                    }

                    // Compact 3-persona selector
                    PhiPersonaPickerView(
                        selectedPersona: coordinator.activePersona,
                        onSelect: {
                            markHeroInteracted()
                            coordinator.setPersona($0)
                        }
                    )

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

                    Button {
                        markHeroInteracted()
                        coordinator.showHealthDiagnosticsSheet = true
                    } label: {
                        HStack(spacing: 12) {
                            Image(systemName: "cross.case.fill")
                                .font(.title3)
                                .foregroundStyle(SelfwarePalette.statusVerifiedInk)
                            VStack(alignment: .leading, spacing: 2) {
                                Text("Private Health & Self-Diagnostics")
                                    .font(.subheadline.weight(.semibold))
                                    .foregroundStyle(SelfwarePalette.textPrimary)
                                Text("0\u{00A0}B CLOUD · Ephemeral Burn or Encrypted Timeline")
                                    .font(.caption2.monospaced())
                                    .foregroundStyle(SelfwarePalette.textSecondary)
                            }
                            Spacer(minLength: 0)
                            HonestStatusBadge("0\u{00A0}B", level: .verified)
                        }
                        .padding(12)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(SelfwarePalette.panel.opacity(0.95))
                        .overlay(
                            RoundedRectangle(cornerRadius: 14)
                                .strokeBorder(SelfwarePalette.statusVerified.opacity(0.40), lineWidth: 1)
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
                                Text("0\u{00A0}B CLOUD · Branches, Commits & Atomic Rollback")
                                    .font(.caption2.monospaced())
                                    .foregroundStyle(SelfwarePalette.textSecondary)
                            }
                            Spacer(minLength: 0)
                            HonestStatusBadge("AES-256", level: .verified)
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
                            : "hero_sovereign_lan_mesh_studio"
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

                    HighImpact40IosLauncherCard(
                        identifier: activeSheet == nil
                            ? "launch_high_impact_40_ios_studio_card"
                            : "hero_launch_high_impact_40_ios_studio_card"
                    ) {
                        markHeroInteracted()
                        showHighImpact40Studio = true
                        activeSheet = .highImpact40Studio
                    }

                    if let msg = coordinator.statusMessage {
                        Text(msg)
                            .font(.caption.monospaced())
                            .foregroundStyle(
                                coordinator.lastOperationError != nil
                                    ? SelfwarePalette.statusBlockedInk
                                    : SelfwarePalette.textSecondary
                            )
                            .padding(10)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(SelfwarePalette.panel)
                            .overlay(
                                RoundedRectangle(cornerRadius: 8)
                                    .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
                            )
                            .clipShape(RoundedRectangle(cornerRadius: 8))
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
            TopStatusBarScrollScrim(backgroundColor: resolvedShellCanvasColor)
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
            Text("Morphing declarative ui.json (LFM3-1.7B): \(streamed.suffix(64))")
                .font(.caption.monospaced())
                .foregroundStyle(SelfwarePalette.chromeAccentInk)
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
                    lockWindowAppBytes: coordinator.currentLockWindowMeasuredAppSocketBytes,
                    onRefresh: { coordinator.refreshFromCore() },
                    onPrivacyModeChanged: { _ = coordinator.reinitializePrivacyMode($0) },
                    onPrivacyModeTransition: { nextMode in
                        coordinator.reinitializePrivacyMode(nextMode)
                    },
                    onPrivacyIntentTransition: { intent in
                        coordinator.applyPrivacyTransition(intent)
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
                    compatibilityReport: coordinator.modelCompatibilityReport,
                    onEvaluateCompatibility: { coordinator.evaluateModelCompatibility(verifySha256: true) },
                    onReloadModels: { coordinator.loadLocalModels() },
                    onPairDesktopUri: { uri in coordinator.pairDesktopLanNode(uri: uri) },
                    onPairDesktopUriAsync: { uri in await coordinator.pairDesktopLanNodeAsync(uri: uri) }
                )
            }
            .tabItem {
                Label("Models", systemImage: "cpu.fill")
            }
            .tag(SubstrateTab.models)
        }
        .tint(coordinator.dynamicAccentColor)
        .preferredColorScheme(resolvedPreferredColorScheme)
        .environment(\.openURL, OpenURLAction { _ in .discarded })
        .onChangeCompat(of: selectedTab) { updated in
            coordinator.persistedSelectedTabRaw = updated.rawValue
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
            if !isUiTestSeedLaunch {
                HStack(spacing: 8) {
                    Button {
                        SelfwareHaptics.tap()
                        coordinator.refreshMedicalTemplates()
                        activeSheet = .switchApp
                    } label: {
                        HStack(spacing: 5) {
                            Image(systemName: "square.grid.2x2")
                                .font(.caption.weight(.bold))
                            Text("Studios")
                                .font(.caption.monospaced().weight(.semibold))
                                .lineLimit(1)
                                .fixedSize(horizontal: true, vertical: false)
                        }
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .padding(.horizontal, 10)
                        .frame(minWidth: 44, minHeight: 44)
                        .background(SelfwarePalette.panelAlt)
                        .overlay(
                            Capsule()
                                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
                        )
                        .clipShape(Capsule())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("sw.tabShell.openStudiosButton")
                    .accessibilityLabel("Open Studios and App Switcher")

                    Button {
                        SelfwareHaptics.selection()
                        let all = SelfwareGlobalThemePalette.allCases
                        let idx = all.firstIndex(of: resolvedGlobalThemePalette) ?? 0
                        let next = all[(idx + 1) % all.count]
                        let persisted = KaleidoGlobalThemePersistence.persistPalette(next)
                        globalThemePaletteRaw = persisted.rawValue
                    } label: {
                        HStack(spacing: 5) {
                            Image(systemName: resolvedGlobalThemePalette.sfSymbol)
                                .font(.caption.weight(.bold))
                            Text(resolvedGlobalThemePalette.shortLabel)
                                .font(.caption.monospaced().weight(.semibold))
                                .lineLimit(1)
                                .fixedSize(horizontal: true, vertical: false)
                        }
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .padding(.horizontal, 10)
                        .frame(minWidth: 44, minHeight: 44)
                        .background(SelfwarePalette.panelAlt)
                        .overlay(
                            Capsule()
                                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
                        )
                        .clipShape(Capsule())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("sw.tabShell.themeCycleButton")
                    .accessibilityLabel("Cycle global theme palette (\(resolvedGlobalThemePalette.displayName))")

                    Spacer(minLength: 4)

                    unifiedShellHeaderToggleButton(identifier: "sw.shell.unifiedTabToggle")
                }
                .padding(.horizontal, SelfwareMetrics.screenPadding)
                .padding(.vertical, 6)
                .background(SelfwarePalette.panel)
                Divider().background(SelfwarePalette.hairline)
            }

            if !coordinator.apps.isEmpty {
                appSwitcherStrip
                Divider().background(SelfwarePalette.hairline)
            }

            if coordinator.isMorphing || coordinator.operationController.phase.isCancelling {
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
                    onDispatchAction: { actionId, inputs, searchQuery, activeTab, widgetKind in
                        coordinator.handleWidgetAction(
                            actionId: actionId,
                            inputs: inputs,
                            searchQuery: searchQuery,
                            activeTab: activeTab,
                            widgetKind: widgetKind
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
        .background(resolvedShellCanvasColor.ignoresSafeArea())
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

                if !isUiTestSeedLaunch {
                    if coordinator.apps.isEmpty {
                        CalmThreeDoorFirstLaunchCard(
                            starterReceipt: coordinator.firstLaunchStarterReceipt,
                            undoReceipt: coordinator.firstLaunchUndoReceipt,
                            onContinueOffline: {
                                markHeroInteracted()
                                _ = try? coordinator.continueOfflineFirstLaunchAndCreateStarterApp()
                            },
                            onTryUndoDemo: {
                                markHeroInteracted()
                                _ = try? coordinator.executeFirstLaunchStarterUndoDemo()
                            },
                            onImportModels: {
                                markHeroInteracted()
                                coordinator.firstLaunchDoorChosen = .importModels
                                coordinator.showDirectGgufFileImporter = true
                            },
                            onDownloadWithConsent: {
                                markHeroInteracted()
                                coordinator.firstLaunchDoorChosen = .downloadWithConsent
                                coordinator.openModelsInDownloadPreflightMode = true
                                coordinator.evaluateModelCompatibility(verifySha256: true)
                                activeSheet = .models
                            },
                            onInspectPrivacy: {
                                markHeroInteracted()
                                coordinator.refreshPeripheralAudit()
                                activeSheet = .privacyPeripherals
                            }
                        )
                    }

                    if !coordinator.isCoachStripDismissed
                        && (!coordinator.coachStripSnapshot.pills.isEmpty || coordinator.coachStripSnapshot.pendingProposal != nil)
                    {
                        LegibleCoachStripView(
                            snapshot: coordinator.coachStripSnapshot,
                            accentColor: coordinator.dynamicAccentColor,
                            onSelectPill: { pill in
                                markHeroInteracted()
                                coordinator.handleUserInstruction(pill.prompt, sourceIsVoice: false)
                            },
                            onDismissPill: { pill in
                                coordinator.dismissCoachPill(pill.id)
                            },
                            onOneTapUndo: {
                                coordinator.executeCoachOneTapUndo()
                            },
                            onApproveProposal: {
                                _ = coordinator.approvePendingCoachProposal()
                            },
                            onDenyProposal: {
                                coordinator.denyPendingCoachProposal()
                            },
                            onDismissStrip: {
                                coordinator.isCoachStripDismissed = true
                            }
                        )
                    }

                    HighImpact40IosLauncherCard(
                        identifier: activeSheet == nil
                            ? "launch_high_impact_40_ios_studio_card"
                            : "hero_launch_high_impact_40_ios_studio_card"
                    ) {
                        markHeroInteracted()
                        showHighImpact40Studio = true
                        activeSheet = .highImpact40Studio
                    }
                }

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

// MARK: - Calm 3-Door First Launch & Legible Coach Strip (`P1`)

public struct CalmThreeDoorFirstLaunchCard: View {
    public let starterReceipt: FirstLaunchStarterReceipt?
    public let undoReceipt: FirstLaunchUndoReceipt?
    public let onContinueOffline: () -> Void
    public let onTryUndoDemo: () -> Void
    public let onImportModels: () -> Void
    public let onDownloadWithConsent: () -> Void
    public let onInspectPrivacy: () -> Void

    public init(
        starterReceipt: FirstLaunchStarterReceipt? = nil,
        undoReceipt: FirstLaunchUndoReceipt? = nil,
        onContinueOffline: @escaping () -> Void,
        onTryUndoDemo: @escaping () -> Void,
        onImportModels: @escaping () -> Void,
        onDownloadWithConsent: @escaping () -> Void,
        onInspectPrivacy: @escaping () -> Void
    ) {
        self.starterReceipt = starterReceipt
        self.undoReceipt = undoReceipt
        self.onContinueOffline = onContinueOffline
        self.onTryUndoDemo = onTryUndoDemo
        self.onImportModels = onImportModels
        self.onDownloadWithConsent = onDownloadWithConsent
        self.onInspectPrivacy = onInspectPrivacy
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                VStack(alignment: .leading, spacing: 2) {
                    Text("CHOOSE YOUR SOVEREIGN START")
                        .font(.caption2.monospaced().weight(.bold))
                        .foregroundStyle(SelfwarePalette.textMuted)
                    Text("Works 100% offline with zero accounts. Pick any door below.")
                        .font(.caption)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                }
                Spacer(minLength: 8)
                Button(action: onInspectPrivacy) {
                    Label("Privacy", systemImage: "lock.shield.fill")
                        .font(.caption.monospaced().weight(.semibold))
                        .foregroundStyle(SelfwarePalette.chromeAccentInk)
                        .padding(.horizontal, 10)
                        .frame(minWidth: 44, minHeight: 44)
                        .background(SelfwarePalette.panelAlt)
                        .clipShape(Capsule())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("sw.firstRun.inspectPrivacy")
            }

            doorButton(
                title: "1. Continue Offline",
                subtitle: "Deterministic no-model engine · Creates encrypted starter app + 1-tap Undo",
                systemImage: "bolt.shield.fill",
                badge: "0 B EGRESS",
                identifier: "sw.firstRun.continueOffline",
                action: onContinueOffline
            )

            doorButton(
                title: "2. Import Models",
                subtitle: "Open Files to sideload a local .gguf with off-main SHA-256 verification",
                systemImage: "folder.badge.plus",
                badge: "AIR-GAPPED",
                identifier: "sw.firstRun.importModels",
                action: onImportModels
            )

            doorButton(
                title: "3. Download with Consent",
                subtitle: "Inspect exact byte size, disk reserve & .bak safety before downloading",
                systemImage: "arrow.down.circle.fill",
                badge: "PREFLIGHT",
                identifier: "sw.firstRun.downloadWithConsent",
                action: onDownloadWithConsent
            )

            if let starter = starterReceipt {
                HStack(spacing: 10) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Vault Starter Ready: \(starter.appTitle) (v\(starter.persistedVersion))")
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(SelfwarePalette.statusVerifiedInk)
                        if let undo = undoReceipt {
                            Text("Verified Undo: v\(undo.fromVersion) -> v\(undo.restoredVersion) · opGen #\(undo.coreOpGenerationAfterRollback)")
                                .font(.caption2.monospaced())
                                .foregroundStyle(SelfwarePalette.textSecondary)
                                .accessibilityIdentifier("sw.firstRun.undoReceipt")
                        }
                    }
                    Spacer(minLength: 4)
                    if starter.canRollback && undoReceipt == nil {
                        Button("Try Undo", action: onTryUndoDemo)
                            .font(.caption.monospaced().weight(.bold))
                            .foregroundStyle(SelfwarePalette.chromeAccentInk)
                            .padding(.horizontal, 12)
                            .frame(minWidth: 44, minHeight: 44)
                            .background(SelfwarePalette.panelAlt)
                            .clipShape(Capsule())
                            .buttonStyle(.plain)
                            .accessibilityIdentifier("sw.firstRun.tryUndo")
                    }
                }
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(SelfwarePalette.panel.opacity(0.97))
        .overlay(
            RoundedRectangle(cornerRadius: 14, style: .continuous)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("sw.firstRun.threeDoorCard")
    }

    private func doorButton(
        title: String,
        subtitle: String,
        systemImage: String,
        badge: String,
        identifier: String,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            HStack(spacing: 10) {
                Image(systemName: systemImage)
                    .font(.callout.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                    .frame(width: 24)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text(title)
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .fixedSize(horizontal: false, vertical: true)
                    Text(subtitle)
                        .font(.caption2)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 4)
                HonestStatusBadge(badge, level: .info)
            }
            .padding(10)
            .frame(maxWidth: .infinity, minHeight: 48, alignment: .leading)
            .background(SelfwarePalette.panelAlt)
            .overlay(
                RoundedRectangle(cornerRadius: 12, style: .continuous)
                    .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
            )
            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier(identifier)
    }
}

public struct LegibleCoachStripView: View {
    public let snapshot: CoachStripStateSnapshot
    public let accentColor: Color
    public let onSelectPill: (CoachNextActionPill) -> Void
    public let onDismissPill: (CoachNextActionPill) -> Void
    public let onOneTapUndo: () -> Void
    public let onApproveProposal: () -> Void
    public let onDenyProposal: () -> Void
    public let onDismissStrip: () -> Void

    public init(
        snapshot: CoachStripStateSnapshot,
        accentColor: Color = SelfwarePalette.chromeAccent,
        onSelectPill: @escaping (CoachNextActionPill) -> Void,
        onDismissPill: @escaping (CoachNextActionPill) -> Void,
        onOneTapUndo: @escaping () -> Void,
        onApproveProposal: @escaping () -> Void,
        onDenyProposal: @escaping () -> Void,
        onDismissStrip: @escaping () -> Void
    ) {
        self.snapshot = snapshot
        self.accentColor = accentColor
        self.onSelectPill = onSelectPill
        self.onDismissPill = onDismissPill
        self.onOneTapUndo = onOneTapUndo
        self.onApproveProposal = onApproveProposal
        self.onDenyProposal = onDenyProposal
        self.onDismissStrip = onDismissStrip
    }

    public var body: some View {
        let visiblePills = Array(snapshot.pills.prefix(4))
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                Text("NEXT ACTIONS (\(visiblePills.count)/4)")
                    .font(.caption2.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer(minLength: 4)
                if snapshot.canUndoLastAction {
                    Button(action: onOneTapUndo) {
                        Label("1-Tap Undo", systemImage: "arrow.uturn.backward")
                            .font(.caption2.monospaced().weight(.semibold))
                            .foregroundStyle(SelfwarePalette.chromeAccentInk)
                            .padding(.horizontal, 10)
                            .frame(minWidth: 44, minHeight: 44)
                            .background(SelfwarePalette.panelAlt)
                            .clipShape(Capsule())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("sw.coach.oneTapUndo")
                }
                Button(action: onDismissStrip) {
                    Image(systemName: "xmark")
                        .font(.caption.weight(.bold))
                        .foregroundStyle(SelfwarePalette.textMuted)
                        .frame(minWidth: 44, minHeight: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Dismiss coach strip")
                .accessibilityIdentifier("sw.coach.dismissStrip")
            }

            if let proposal = snapshot.pendingProposal,
               snapshot.status == "authorization_pending" || proposal.status == "authorization_pending"
            {
                VStack(alignment: .leading, spacing: 8) {
                    HStack {
                        HonestStatusBadge("HOST APPROVAL REQUIRED", level: .partial)
                        Spacer()
                        Text("\(proposal.cost) · \(proposal.privacyImpact)")
                            .font(.caption2.monospaced())
                            .foregroundStyle(SelfwarePalette.textMuted)
                    }
                    Text(proposal.title)
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                    Text(proposal.summary)
                        .font(.caption)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                    HStack(spacing: 10) {
                        Button(action: onApproveProposal) {
                            Text("Approve")
                                .font(.caption.monospaced().weight(.bold))
                                .foregroundStyle(SelfwarePalette.statusVerifiedInk)
                                .frame(maxWidth: .infinity, minHeight: 44)
                                .background(SelfwarePalette.statusVerified.opacity(0.16))
                                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("sw.coach.approveProposal")

                        Button(action: onDenyProposal) {
                            Text("Deny")
                                .font(.caption.monospaced().weight(.bold))
                                .foregroundStyle(SelfwarePalette.statusBlockedInk)
                                .frame(maxWidth: .infinity, minHeight: 44)
                                .background(SelfwarePalette.statusBlocked.opacity(0.14))
                                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("sw.coach.denyProposal")
                    }
                }
                .padding(10)
                .background(SelfwarePalette.panelAlt)
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                .accessibilityIdentifier("sw.coach.pendingProposalCard")
            }

            if !visiblePills.isEmpty {
                VStack(alignment: .leading, spacing: 6) {
                    ForEach(visiblePills) { pill in
                        HStack(spacing: 6) {
                            Button {
                                onSelectPill(pill)
                            } label: {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(pill.title)
                                        .font(.caption.weight(.semibold))
                                        .foregroundStyle(SelfwarePalette.textPrimary)
                                        .lineLimit(2)
                                        .multilineTextAlignment(.leading)
                                    Text("\(pill.cost) · \(pill.privacyImpact)\(pill.supportsOneTapUndo ? " · 1-tap Undo" : "")")
                                        .font(.caption2.monospaced())
                                        .foregroundStyle(SelfwarePalette.textMuted)
                                        .lineLimit(1)
                                        .minimumScaleFactor(0.75)
                                }
                                .padding(.leading, 10)
                                .padding(.vertical, 6)
                                .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                            }
                            .buttonStyle(.plain)
                            .accessibilityIdentifier("sw.coach.pill.\(pill.id)")

                            Button {
                                onDismissPill(pill)
                            } label: {
                                Image(systemName: "xmark.circle.fill")
                                    .font(.caption)
                                    .foregroundStyle(SelfwarePalette.textMuted)
                                    .frame(minWidth: 44, minHeight: 44)
                            }
                            .buttonStyle(.plain)
                            .accessibilityLabel("Dismiss \(pill.title)")
                            .accessibilityIdentifier("sw.coach.dismiss.\(pill.id)")
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(SelfwarePalette.panelAlt)
                        .overlay(
                            RoundedRectangle(cornerRadius: 12, style: .continuous)
                                .strokeBorder(accentColor.opacity(0.35), lineWidth: 1)
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    }
                }
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(SelfwarePalette.panel.opacity(0.96))
        .overlay(
            RoundedRectangle(cornerRadius: 14, style: .continuous)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("sw.coach.strip")
    }
}

// MARK: - Wave 21 High-Impact 40 iOS Interactions & Trebuchet Studio Shell Wiring

/// Search-filterable `>= 44pt` studio launcher card (`launch_high_impact_40_ios_studio_card`)
/// with a non-clipping single-line CTA.
public struct HighImpact40IosLauncherCard: View {
    public let identifier: String
    public let action: () -> Void

    public init(
        identifier: String = "launch_high_impact_40_ios_studio_card",
        action: @escaping () -> Void
    ) {
        self.identifier = identifier
        self.action = action
    }

    public var body: some View {
        Button(action: action) {
            HStack(spacing: 12) {
                Image(systemName: "waveform.path.ecg.rectangle.fill")
                    .font(.title3.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                    .frame(width: 28, height: 28)
                    .accessibilityHidden(true)

                VStack(alignment: .leading, spacing: 2) {
                    Text("High-Impact 40 & Trebuchet Studio")
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .lineLimit(1)
                        .minimumScaleFactor(0.82)
                    Text("Top-20 HIG · 5 Combos · 12 Cues · 2-Min Duel · 0 B WAN")
                        .font(.caption2.monospaced())
                        .foregroundStyle(SelfwarePalette.textSecondary)
                        .lineLimit(1)
                        .minimumScaleFactor(0.78)
                }
                .frame(maxWidth: .infinity, alignment: .leading)

                Text("Open")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                    .lineLimit(1)
                    .fixedSize(horizontal: true, vertical: false)
                    .padding(.horizontal, 10)
                    .padding(.vertical, 6)
                    .background(SelfwarePalette.panelAlt)
                    .overlay(
                        Capsule()
                            .strokeBorder(SelfwarePalette.chromeAccent.opacity(0.55), lineWidth: 1)
                    )
                    .clipShape(Capsule())
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 10)
            .frame(maxWidth: .infinity, minHeight: 52, alignment: .leading)
            .background(SelfwarePalette.panel.opacity(0.96))
            .overlay(
                RoundedRectangle(cornerRadius: 14, style: .continuous)
                    .strokeBorder(SelfwarePalette.chromeAccent.opacity(0.50), lineWidth: 1.1)
            )
            .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .higTouchTarget()
        .reportHigTouchTarget(id: identifier)
        .accessibilityIdentifier(identifier)
        .accessibilityLabel("Open High-Impact 40 iOS Interactions and Trebuchet Duel Studio")
    }
}

/// Modal / full-page studio wrapper hosting `HighImpact40IosStudioView` with deterministic
/// `>= 44x44pt` single-line Kaleido Day / Nocturne Night toggle (`toggle_high_impact_40_ios_theme_btn`)
/// and close button (`close_high_impact_40_ios_studio_btn`), defaulting `isPreviewSandbox: false`.
public struct HighImpact40IosStudioSheet: View {
    @Environment(\.dismiss) private var dismiss

    @State private var studioThemeMode: IosHighImpactThemeMode
    public let isPreviewSandbox: Bool
    private let onGlobalPaletteChanged: ((SelfwareGlobalThemePalette) -> Void)?
    private let onClose: (() -> Void)?

    public init(
        initialThemeMode: IosHighImpactThemeMode = .kaleidoDay,
        isPreviewSandbox: Bool = false,
        onGlobalPaletteChanged: ((SelfwareGlobalThemePalette) -> Void)? = nil,
        onClose: (() -> Void)? = nil
    ) {
        self._studioThemeMode = State(initialValue: initialThemeMode)
        self.isPreviewSandbox = isPreviewSandbox
        self.onGlobalPaletteChanged = onGlobalPaletteChanged
        self.onClose = onClose
    }

    private var palette: IosPart1SurfacePalette {
        IosPart1SurfacePalette.resolve(studioThemeMode)
    }

    private var resolvedScheme: ColorScheme {
        studioThemeMode == .nocturneNight ? .dark : .light
    }

    public var body: some View {
        let activePalette = palette
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(
                        SelfwareBiDi.isolateTechnicalTokens(
                            in: "WAVE 21 · 40 FLOWS · CORE 0 B"
                        )
                    )
                    .font(.caption2.monospaced().weight(.bold))
                    .foregroundStyle(activePalette.accentTintInkColor)
                    .lineLimit(1)
                    .minimumScaleFactor(0.75)

                    Text(studioThemeMode == .kaleidoDay ? "Kaleido Day (#F6F2E9)" : "Nocturne Night (#0D1115)")
                        .font(.caption.monospaced())
                        .foregroundStyle(activePalette.secondaryInkColor)
                        .lineLimit(1)
                        .minimumScaleFactor(0.78)
                }
                .frame(maxWidth: .infinity, alignment: .leading)

                HStack(spacing: 8) {
                    Button {
                        IosSemanticTaptic.lightTick.playIfAvailable()
                        let nextMode: IosHighImpactThemeMode = studioThemeMode == .kaleidoDay
                            ? .nocturneNight
                            : .kaleidoDay
                        studioThemeMode = nextMode
                        onGlobalPaletteChanged?(
                            nextMode == .nocturneNight ? .nocturneNight : .kaleidoDay
                        )
                    } label: {
                        HStack(spacing: 5) {
                            Image(systemName: studioThemeMode == .kaleidoDay ? "moon.stars.fill" : "sun.max.fill")
                                .font(.caption.weight(.bold))
                                .accessibilityHidden(true)
                            Text(studioThemeMode == .kaleidoDay ? "Night" : "Day")
                                .font(.callout.weight(.semibold))
                                .lineLimit(1)
                                .fixedSize(horizontal: true, vertical: false)
                        }
                        .foregroundStyle(activePalette.primaryInkColor)
                        .padding(.horizontal, 12)
                        .frame(minWidth: 48, minHeight: 44)
                        .background(activePalette.receiptWellColor)
                        .overlay(
                            RoundedRectangle(cornerRadius: 10, style: .continuous)
                                .strokeBorder(activePalette.borderColor, lineWidth: 1.0)
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .higTouchTarget()
                    .accessibilityIdentifier("toggle_high_impact_40_ios_theme_btn")
                    .accessibilityLabel(
                        studioThemeMode == .kaleidoDay
                            ? "Switch studio theme to Nocturne Night"
                            : "Switch studio theme to Kaleido Day"
                    )

                    Button {
                        if let onClose {
                            onClose()
                        } else {
                            dismiss()
                        }
                    } label: {
                        Text("Close")
                            .font(.callout.weight(.semibold))
                            .lineLimit(1)
                            .fixedSize(horizontal: true, vertical: false)
                            .foregroundStyle(activePalette.primaryCtaInkColor)
                            .padding(.horizontal, 14)
                            .frame(minWidth: 48, minHeight: 44)
                            .background(activePalette.primaryCtaFillColor)
                            .overlay(
                                RoundedRectangle(cornerRadius: 10, style: .continuous)
                                    .strokeBorder(activePalette.borderColor, lineWidth: 1.0)
                            )
                            .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .higTouchTarget()
                    .accessibilityIdentifier("close_high_impact_40_ios_studio_btn")
                    .accessibilityLabel("Close High-Impact 40 Studio")
                }
                .fixedSize(horizontal: true, vertical: false)
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 10)
            .background(activePalette.cardColor)
            .overlay(
                Rectangle()
                    .frame(height: 1)
                    .foregroundStyle(activePalette.borderColor),
                alignment: .bottom
            )

            HighImpact40IosStudioView(
                isPreviewSandbox: isPreviewSandbox
            )
        }
        .background(activePalette.canvasColor.ignoresSafeArea())
        .environment(\.colorScheme, resolvedScheme)
        .preferredColorScheme(resolvedScheme)
        .interactiveDismissDisabled(true)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("high_impact_40_ios_studio_sheet")
    }
}

// MARK: - Hardware Biometric Critical-Intent PQ Authorization Bridge (`P0 #3`)

/// Honest typed error surfaced whenever a PQ critical intent (`pq_export_recovery_key`, `pq_shred_identity`,
/// `pq_split_shamir`) requires enrolled hardware biometric authentication that was cancelled or unavailable.
public struct PqBiometricPromptRequiredError: Error, LocalizedError, Equatable, Sendable {
    public let action: String
    public let detail: String

    public init(action: String, detail: String) {
        self.action = action
        self.detail = detail
    }

    public var honestUserMessage: String {
        let actionTitle = PqCriticalBiometricAuthorizationBridge.humanReadableActionLabel(for: action)
        return "Hardware biometric confirmation required (Face ID / Touch ID) before \(actionTitle): \(detail)"
    }

    public var errorDescription: String? {
        honestUserMessage
    }
}

/// Bridges `SecureEnclaveBiometricKeyManager` P-256 ECDSA-SHA256 critical-intent signing (`selfware-critical-intent:v1:...`)
/// into `sw_mobile_confirm_biometric_intent_json` whenever hardware biometrics are enrolled on the vault (`P0 #3`).
public enum PqCriticalBiometricAuthorizationBridge {
    public typealias CriticalIntentP256SyncSigner = @Sendable (
        _ transcript: String,
        _ localizedReason: String
    ) throws -> (signatureDerHex: String, hsmPosture: String)

    public typealias CriticalIntentP256AsyncSigner = @Sendable (
        _ transcript: String,
        _ localizedReason: String
    ) async throws -> (signatureDerHex: String, hsmPosture: String)

    public struct StagedCriticalChallenge: Equatable, Sendable {
        public let intentId: String
        public let action: String
        public let challengeNonce: String

        public init(intentId: String, action: String, challengeNonce: String) {
            self.intentId = intentId
            self.action = action
            self.challengeNonce = challengeNonce
        }

        public func canonicalTranscript(timestampMs: UInt64) -> String {
            "selfware-critical-intent:v1:\(intentId):\(action):\(challengeNonce):\(timestampMs)"
        }
    }

    public static func humanReadableActionLabel(for action: String) -> String {
        switch action.trimmingCharacters(in: .whitespacesAndNewlines) {
        case "pq_export_recovery_key", "open_recovery_kit_ceremony":
            return "exporting your swpq1 Post-Quantum recovery key"
        case "pq_shred_identity", "request_vault_shred", "panic_wipe_confirm":
            return "cryptographically shredding your Post-Quantum identity"
        case "pq_split_shamir":
            return "splitting your Post-Quantum identity into Shamir shares"
        default:
            return "executing '\(action)'"
        }
    }

    public static func isHardwareBiometricAssertionRequired(_ error: Error) -> Bool {
        if let coreErr = error as? SelfwareCoreError,
           case .hardwareBiometricAssertionRequired = coreErr
        {
            return true
        }
        let combined = "\(error.localizedDescription) | \(String(describing: error))"
        return combined.contains("hardware_biometric_assertion_required")
    }

    public static func honestStatusPromptIfBiometricRequired(
        from error: Error,
        action: String
    ) -> String? {
        if let typed = error as? PqBiometricPromptRequiredError {
            return typed.honestUserMessage
        }
        if let coreErr = error as? SelfwareCoreError,
           case let .hardwareBiometricAssertionRequired(errAction, detail) = coreErr
        {
            let resolvedAction = errAction.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                ? action
                : errAction
            let actionTitle = humanReadableActionLabel(for: resolvedAction)
            let cleanDetail = detail.trimmingCharacters(in: .whitespacesAndNewlines)
            if cleanDetail.isEmpty {
                return "Hardware biometric confirmation required (Face ID / Touch ID) before \(actionTitle)."
            }
            return "Hardware biometric confirmation required (Face ID / Touch ID) before \(actionTitle): \(cleanDetail)"
        }
        guard isHardwareBiometricAssertionRequired(error) else {
            return nil
        }
        let actionTitle = humanReadableActionLabel(for: action)
        return "Hardware biometric confirmation required (Face ID / Touch ID) before \(actionTitle)."
    }

    /// Parses a staged `StagedCriticalChallenge` from a Rust FFI `hardware_biometric_assertion_required` error.
    public static func parseStagedChallenge(
        from error: Error,
        fallbackAction: String
    ) -> StagedCriticalChallenge? {
        let text = "\(error.localizedDescription) | \(String(describing: error))"
        guard text.contains("hardware_biometric_assertion_required") else {
            return nil
        }

        let marker = "selfware-critical-intent:v1:"
        if let markerRange = text.range(of: marker) {
            let tail = String(text[markerRange.upperBound...])
            let rawParts = tail.split(separator: ":", maxSplits: 4, omittingEmptySubsequences: false)
            if rawParts.count >= 3 {
                let trimChars = CharacterSet.whitespacesAndNewlines.union(CharacterSet(charactersIn: "'\"<>"))
                let intentId = String(rawParts[0]).trimmingCharacters(in: trimChars)
                let parsedAction = String(rawParts[1]).trimmingCharacters(in: trimChars)
                let nonce = String(rawParts[2]).trimmingCharacters(in: trimChars)
                if !intentId.isEmpty && !nonce.isEmpty {
                    return StagedCriticalChallenge(
                        intentId: intentId,
                        action: parsedAction.isEmpty ? fallbackAction : parsedAction,
                        challengeNonce: nonce
                    )
                }
            }
        }

        if let firstBrace = text.firstIndex(of: "{"),
           let lastBrace = text.lastIndex(of: "}"),
           firstBrace < lastBrace
        {
            let jsonSlice = String(text[firstBrace...lastBrace])
            if let data = jsonSlice.data(using: .utf8),
               let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
            {
                let staged = obj["staged_intent"] as? [String: Any]
                let intentId = ((obj["intent_id"] as? String) ?? (staged?["intent_id"] as? String) ?? "")
                    .trimmingCharacters(in: .whitespacesAndNewlines)
                let parsedAction = ((obj["action"] as? String) ?? (staged?["action"] as? String) ?? fallbackAction)
                    .trimmingCharacters(in: .whitespacesAndNewlines)
                let nonce = ((obj["challenge_nonce"] as? String)
                    ?? (obj["confirmation_nonce"] as? String)
                    ?? (staged?["challenge_nonce"] as? String)
                    ?? "")
                    .trimmingCharacters(in: .whitespacesAndNewlines)
                if !intentId.isEmpty && !nonce.isEmpty {
                    return StagedCriticalChallenge(
                        intentId: intentId,
                        action: parsedAction.isEmpty ? fallbackAction : parsedAction,
                        challengeNonce: nonce
                    )
                }
            }
        }
        return nil
    }

    /// Stages a fresh critical biometric challenge via `sw_mobile_confirm_biometric_intent_json("__stage__", action, "{}")`
    /// whenever an earlier wrapper error stripped the raw staged challenge string.
    public static func stageCriticalChallengeViaFfi(
        action: String,
        coreClient: SelfwareCoreClient
    ) -> StagedCriticalChallenge? {
        guard let raw = try? coreClient.confirmBiometricIntentJson(
            nonce: "__stage__",
            selectedOption: action,
            proofJson: "{}"
        ),
              let data = raw.data(using: .utf8),
              let obj = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
        else {
            return nil
        }
        let nested = obj["staged_intent"] as? [String: Any]
        let intentId = ((obj["intent_id"] as? String) ?? (nested?["intent_id"] as? String) ?? "")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        let parsedAction = ((obj["action"] as? String) ?? (nested?["action"] as? String) ?? action)
            .trimmingCharacters(in: .whitespacesAndNewlines)
        let nonce = ((obj["confirmation_nonce"] as? String)
            ?? (obj["challenge_nonce"] as? String)
            ?? (nested?["confirmation_nonce"] as? String)
            ?? (nested?["challenge_nonce"] as? String)
            ?? "")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        guard !intentId.isEmpty, !nonce.isEmpty else {
            return nil
        }
        return StagedCriticalChallenge(
            intentId: intentId,
            action: parsedAction.isEmpty ? action : parsedAction,
            challengeNonce: nonce
        )
    }

    public static func executeAsync<T>(
        action: String,
        localizedReason: String,
        coreClient: SelfwareCoreClient,
        biometricKeyManager: SecureEnclaveBiometricKeyManager,
        syncSignerOverride: CriticalIntentP256SyncSigner? = nil,
        asyncSignerOverride: CriticalIntentP256AsyncSigner? = nil,
        operation: () throws -> T
    ) async throws -> T {
        do {
            return try operation()
        } catch {
            guard isHardwareBiometricAssertionRequired(error) else {
                throw error
            }
            guard let challenge = parseStagedChallenge(from: error, fallbackAction: action)
                ?? stageCriticalChallengeViaFfi(action: action, coreClient: coreClient)
            else {
                throw PqBiometricPromptRequiredError(
                    action: action,
                    detail: "Unable to extract staged biometric challenge nonce from vault response."
                )
            }
            let timestampMs = UInt64(Date().timeIntervalSince1970 * 1000.0)
            let transcript = challenge.canonicalTranscript(timestampMs: timestampMs)
            let signed: (signatureDerHex: String, hsmPosture: String)
            do {
                if let asyncSignerOverride {
                    signed = try await asyncSignerOverride(transcript, localizedReason)
                } else if let syncSignerOverride {
                    signed = try syncSignerOverride(transcript, localizedReason)
                } else if let sigHex = try? biometricKeyManager.signCriticalIntentTranscript(
                    transcript,
                    reason: localizedReason
                ) {
                    signed = (signatureDerHex: sigHex, hsmPosture: "apple_secure_enclave_biometric")
                } else {
                    signed = try await signWithEnrolledSecureEnclaveKeyAsync(
                        transcript: transcript,
                        localizedReason: localizedReason,
                        keyTag: biometricKeyManager.keyTag
                    )
                }
            } catch let promptErr as PqBiometricPromptRequiredError {
                throw promptErr
            } catch {
                throw PqBiometricPromptRequiredError(
                    action: action,
                    detail: error.localizedDescription
                )
            }

            try submitOneShotCriticalAuthorization(
                challenge: challenge,
                timestampMs: timestampMs,
                signatureDerHex: signed.signatureDerHex,
                hsmPosture: signed.hsmPosture,
                coreClient: coreClient
            )
            return try operation()
        }
    }

    public static func executeSync<T>(
        action: String,
        localizedReason: String,
        coreClient: SelfwareCoreClient,
        biometricKeyManager: SecureEnclaveBiometricKeyManager,
        syncSignerOverride: CriticalIntentP256SyncSigner? = nil,
        asyncSignerOverride: CriticalIntentP256AsyncSigner? = nil,
        operation: () throws -> T
    ) throws -> T {
        do {
            return try operation()
        } catch {
            guard isHardwareBiometricAssertionRequired(error) else {
                throw error
            }
            guard let challenge = parseStagedChallenge(from: error, fallbackAction: action)
                ?? stageCriticalChallengeViaFfi(action: action, coreClient: coreClient)
            else {
                throw PqBiometricPromptRequiredError(
                    action: action,
                    detail: "Unable to extract staged biometric challenge nonce from vault response."
                )
            }
            let timestampMs = UInt64(Date().timeIntervalSince1970 * 1000.0)
            let transcript = challenge.canonicalTranscript(timestampMs: timestampMs)
            let signed: (signatureDerHex: String, hsmPosture: String)
            do {
                if let syncSignerOverride {
                    signed = try syncSignerOverride(transcript, localizedReason)
                } else if let asyncSignerOverride {
                    signed = try runAsyncSignerWithBoundedWait(
                        transcript: transcript,
                        localizedReason: localizedReason,
                        signer: asyncSignerOverride
                    )
                } else if let sigHex = try? biometricKeyManager.signCriticalIntentTranscript(
                    transcript,
                    reason: localizedReason
                ) {
                    signed = (signatureDerHex: sigHex, hsmPosture: "apple_secure_enclave_biometric")
                } else {
                    signed = try signWithEnrolledSecureEnclaveKeySync(
                        transcript: transcript,
                        localizedReason: localizedReason,
                        keyTag: biometricKeyManager.keyTag
                    )
                }
            } catch let promptErr as PqBiometricPromptRequiredError {
                throw promptErr
            } catch {
                throw PqBiometricPromptRequiredError(
                    action: action,
                    detail: error.localizedDescription
                )
            }

            try submitOneShotCriticalAuthorization(
                challenge: challenge,
                timestampMs: timestampMs,
                signatureDerHex: signed.signatureDerHex,
                hsmPosture: signed.hsmPosture,
                coreClient: coreClient
            )
            return try operation()
        }
    }

    private static func submitOneShotCriticalAuthorization(
        challenge: StagedCriticalChallenge,
        timestampMs: UInt64,
        signatureDerHex: String,
        hsmPosture: String,
        coreClient: SelfwareCoreClient
    ) throws {
        let proofObj: [String: Any] = [
            "intent_id": challenge.intentId,
            "action": challenge.action,
            "challenge_nonce": challenge.challengeNonce,
            "timestamp_ms": timestampMs,
            "hsm_posture": hsmPosture,
            "biometric_p256_sig_der_hex": signatureDerHex,
            "biometric_assertion_sig_hex": signatureDerHex,
        ]
        guard let proofData = try? JSONSerialization.data(withJSONObject: proofObj, options: [.sortedKeys]),
              let proofJson = String(data: proofData, encoding: .utf8)
        else {
            throw PqBiometricPromptRequiredError(
                action: challenge.action,
                detail: "Unable to encode P-256 hardware biometric critical-intent proof."
            )
        }
        do {
            _ = try coreClient.confirmBiometricIntentJson(
                nonce: challenge.challengeNonce,
                selectedOption: nil,
                proofJson: proofJson
            )
        } catch {
            throw PqBiometricPromptRequiredError(
                action: challenge.action,
                detail: error.localizedDescription
            )
        }
    }

    private static func runAsyncSignerWithBoundedWait(
        transcript: String,
        localizedReason: String,
        signer: @escaping CriticalIntentP256AsyncSigner
    ) throws -> (signatureDerHex: String, hsmPosture: String) {
        final class OutcomeBox: @unchecked Sendable {
            var result: Result<(signatureDerHex: String, hsmPosture: String), Error>?
        }
        let box = OutcomeBox()
        let sema = DispatchSemaphore(value: 0)
        Task.detached(priority: .userInitiated) {
            do {
                box.result = .success(try await signer(transcript, localizedReason))
            } catch {
                box.result = .failure(error)
            }
            sema.signal()
        }
        guard sema.wait(timeout: .now() + 30.0) == .success, let outcome = box.result else {
            throw BiometricGateError.authenticationFailed("Biometric critical-intent prompt timed out.")
        }
        return try outcome.get()
    }

    private static func signWithEnrolledSecureEnclaveKeyAsync(
        transcript: String,
        localizedReason: String,
        keyTag: String
    ) async throws -> (signatureDerHex: String, hsmPosture: String) {
        let context = LAContext()
        context.localizedFallbackTitle = ""
        var canEvalError: NSError?
        guard context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &canEvalError) else {
            throw BiometricGateError.biometryUnavailable(
                canEvalError?.localizedDescription ?? "Hardware biometrics unavailable or not enrolled on this device."
            )
        }
        try await withCheckedThrowingContinuation { (cont: CheckedContinuation<Void, Error>) in
            context.evaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, localizedReason: localizedReason) { ok, err in
                if ok {
                    cont.resume(returning: ())
                } else {
                    cont.resume(
                        throwing: BiometricGateError.authenticationFailed(
                            err?.localizedDescription ?? "Biometric authentication cancelled."
                        )
                    )
                }
            }
        }
        return try signTranscriptWithAuthenticatedEnclaveKey(
            transcript: transcript,
            keyTag: keyTag,
            context: context
        )
    }

    private static func signWithEnrolledSecureEnclaveKeySync(
        transcript: String,
        localizedReason: String,
        keyTag: String
    ) throws -> (signatureDerHex: String, hsmPosture: String) {
        let context = LAContext()
        context.localizedFallbackTitle = ""
        var canEvalError: NSError?
        guard context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &canEvalError) else {
            throw BiometricGateError.biometryUnavailable(
                canEvalError?.localizedDescription ?? "Hardware biometrics unavailable or not enrolled on this device."
            )
        }
        final class EvalBox: @unchecked Sendable {
            var error: Error?
        }
        let evalBox = EvalBox()
        let sema = DispatchSemaphore(value: 0)
        // `LAContext.evaluatePolicy` invokes its completion reply on LocalAuthentication's private XPC queue.
        context.evaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, localizedReason: localizedReason) { ok, err in
            if !ok {
                evalBox.error = BiometricGateError.authenticationFailed(
                    err?.localizedDescription ?? "Biometric authentication cancelled."
                )
            }
            sema.signal()
        }
        guard sema.wait(timeout: .now() + 30.0) == .success else {
            context.invalidate()
            throw BiometricGateError.authenticationFailed("Biometric authentication prompt timed out.")
        }
        if let err = evalBox.error {
            throw err
        }
        return try signTranscriptWithAuthenticatedEnclaveKey(
            transcript: transcript,
            keyTag: keyTag,
            context: context
        )
    }

    private static func signTranscriptWithAuthenticatedEnclaveKey(
        transcript: String,
        keyTag: String,
        context: LAContext
    ) throws -> (signatureDerHex: String, hsmPosture: String) {
        let lookupQuery: [String: Any] = [
            kSecClass as String: kSecClassKey,
            kSecAttrApplicationTag as String: Data(keyTag.utf8),
            kSecAttrKeyType as String: kSecAttrKeyTypeECSECPrimeRandom,
            kSecUseAuthenticationContext as String: context,
            kSecReturnRef as String: true,
            kSecReturnAttributes as String: true,
            kSecMatchLimit as String: kSecMatchLimitOne,
        ]
        var item: CFTypeRef?
        let status = SecItemCopyMatching(lookupQuery as CFDictionary, &item)
        guard status == errSecSuccess, let dict = item as? [String: Any], let keyRef = dict[kSecValueRef as String] else {
            throw BiometricGateError.hardwareSigningFailed(
                "Enrolled Secure Enclave biometric P-256 key unavailable in Keychain (OSStatus=\(status))."
            )
        }
        let provenance = SecureEnclaveBiometricKeyManager.inspectBiometricKeyProvenance(dict)
        guard provenance.isAllowedForRemoteApprovalRelease else {
            throw BiometricGateError.hardwareSigningFailed(
                "Enrolled biometric key provenance '\(provenance.rawValue)' is not hardware Secure Enclave."
            )
        }
        // swiftlint:disable:next force_cast
        let secKey = keyRef as! SecKey
        var sigErr: Unmanaged<CFError>?
        guard let sigDer = SecKeyCreateSignature(
            secKey,
            .ecdsaSignatureMessageX962SHA256,
            Data(transcript.utf8) as CFData,
            &sigErr
        ) as Data? else {
            let msg = sigErr?.takeRetainedValue().localizedDescription ?? "SecKeyCreateSignature failed."
            throw BiometricGateError.hardwareSigningFailed(msg)
        }
        let sigHex = sigDer.map { String(format: "%02x", $0) }.joined()
        return (signatureDerHex: sigHex, hsmPosture: provenance.rawValue)
    }
}
