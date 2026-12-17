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
/// encrypted micro-app state, live `RenderedAppState`, and iOS lifecycle/memory/thermal notifications.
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

    public let airGapController: AirGapNetworkController
    public let voiceEngine: VoiceGuideEngine
    public let modelInstaller: LocalModelInstaller
    public let deviceConditions: DeviceConditionMonitor
    public let controlPlane: ControlPlaneStore
    public let modelsDirectory: URL
    public let vaultDirectory: URL

    private let backgroundExecutor = SubstrateBackgroundExecutor()
    private var client: (any SelfwareSubstrateManaging)?
    private var successRelaxTask: Task<Void, Never>?
    private var kvReuseRelaxTask: Task<Void, Never>?
    private var nextNativeOperationId: UInt64 = 1
    private var activeSynthesisCancelFlag: SynthesisCancelFlag?
    private var nextWidgetOpGeneration: UInt64 = 0
    private var committedWidgetOpGeneration: UInt64 = 0
    private var appSelectionEpoch: UInt64 = 0

    public init(
        client: (any SelfwareSubstrateManaging)? = nil,
        modelsDirectory: URL? = nil,
        vaultDirectory: URL? = nil,
        deviceConditions: DeviceConditionMonitor? = nil,
        airGapController: AirGapNetworkController? = nil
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
        self.voiceEngine = VoiceGuideEngine()
        self.modelInstaller = LocalModelInstaller(
            modelsDirectory: resolvedModels,
            networkController: sharedGatekeeper
        )
        self.controlPlane = ControlPlaneStore(
            networkController: sharedGatekeeper,
            backgroundExecutor: backgroundExecutor
        )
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

        // Automatically reload on-device weights into Rust core after any GGUF finishes SHA-256 verification.
        self.modelInstaller.onModelInstalled = { [weak self] _ in
            self?.loadLocalModels()
        }

        refreshFromCore()
        if monitor.overrides.uiTestSeed, let firstApp = apps.first {
            selectApp(firstApp)
        }
        refreshJepaSuggestions()
        loadLocalModels()
    }

    private func wireSharedNetworkAndControlPlane() {
        let currentClient = self.client
        let biometricManager = SecureEnclaveBiometricKeyManager(lockDirectory: vaultDirectory)
        airGapController.bindNativeClient(currentClient) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.refreshSocketTelemetry()
            }
        }
        controlPlane.configureDependencies(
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
                self.isNativeLedgerBacked = true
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
        airGapHardLock = true
        sovereignLanPairingEnabled = false
        cancelActiveSynthesisImmediately()
        await airGapController.engageHardLock()
        refreshSocketTelemetry()
    }

    public func cancelActiveSynthesisImmediately() {
        activeSynthesisCancelFlag?.cancel()
        _ = client?.cancelOperation(0)
        if isMorphing {
            isMorphing = false
        }
    }

    public var activeApp: MicroAppBundle? {
        guard let id = activeAppId else { return nil }
        return apps.first(where: { $0.appId == id })
    }

    public var dynamicAccentColor: Color {
        Color.fromHexOrAmber(activeRenderedState?.accentHex ?? activeApp?.accentHex)
    }

    public var isNeuralLiveActive: Bool {
        inferenceMode == .neuralLive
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
            lanBytesSent: ledger.lanBytesSent + socketTelemetry.lanTxBytes,
            uidTxBytes: deviceConditions.snapshot.uidTxBytes,
            hasLiveLedger: isNativeLedgerBacked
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

    /// Derives Phi the Fox's live mood from the active tab, morph state, voice state, and recent outcomes.
    public func derivedPhiMood(isPrivacyTab: Bool = false) -> PhiMood {
        Self.derivePhiMood(
            isPrivacyTab: isPrivacyTab,
            isMorphing: isMorphing,
            morphStreamPreview: morphStreamPreview,
            voiceState: voiceEngine.state,
            recentSuccessActive: recentSuccessActive,
            hasError: lastOperationError != nil
        )
    }

    /// Pure deterministic mood resolver for Phi the Fox across all substrate states.
    public static func derivePhiMood(
        isPrivacyTab: Bool,
        isMorphing: Bool,
        morphStreamPreview: String,
        voiceState: VoiceGuideState,
        recentSuccessActive: Bool,
        hasError: Bool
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
            if recentSuccessActive {
                return .success
            }
            return .idle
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
            return InferenceMode.neuralLive.displayBadge
        }
        if !backend.isEmpty {
            return "Neural Live (FunctionGemma + LFM3 · \(backend))"
        }
        return "Neural Live (FunctionGemma + LFM3)"
    }

    /// Calls `sw_mobile_load_models(handle, models_dir_utf8)` on `SubstrateBackgroundExecutor` off `@MainActor`.
    public func loadLocalModels() {
        guard let client else { return }
        let dir = modelsDirectory
        let exec = backgroundExecutor

        Task { [weak self] in
            do {
                let (report, updatedLedger) = try await exec.run {
                    let loaded = try client.loadModels(modelsDir: dir)
                    let led = try? client.privacyLedger()
                    return (loaded, led)
                }
                guard let self else { return }
                self.modelsReport = report
                self.inferenceMode = report.isNeuralLiveReady ? .neuralLive : .offlineDeterministic
                if let updatedLedger {
                    self.ledger = updatedLedger
                    self.isNativeLedgerBacked = true
                }
            } catch {
                guard let self else { return }
                self.inferenceMode = .offlineDeterministic
                self.statusMessage = error.localizedDescription
            }
        }
    }

    /// Real async transactional pairing (`POST /api/mesh/pair` + desktop Ed25519 signature verification).
    /// Constructing a local payload NEVER marks `pairedEndpoint` complete!
    public func pairDesktopLanNodeAsync(uri: String) async -> Result<String, Error> {
        guard !airGapHardLock, !airGapController.isHardLocked else {
            return .failure(MeshProtocolError.airGapHardLocked)
        }
        switch await controlPlane.pairDesktopNode(pairingUri: uri) {
        case .success(let ack):
            refreshSocketTelemetry()
            return .success(
                "Verified LAN pair with \(controlPlane.pairedEndpoint ?? "LAN") (desktop fp \(ack.desktopFingerprintHex.prefix(12))…)"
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

    public func signRemoteApprovalDecision(approval: MobilePendingApproval, decision: String) -> String? {
        // Production remote approvals require transactional async hardware biometric assertion + verified HTTP 200 MeshDecideAckEnvelope.
        nil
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
            self.controlPlane.syncCheckpointsFromVaultApps(loadedApps)
            if let currentId = activeAppId, let match = loadedApps.first(where: { $0.appId == currentId }) {
                selectApp(match)
            }
            self.ledger = try client.privacyLedger()
            self.isNativeLedgerBacked = !self.ledger.isFailClosedBlocked
            self.refreshSocketTelemetry()
            refreshJepaSuggestions()
        } catch {
            self.isNativeLedgerBacked = false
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

    public func handleScenePhase(_ phase: ScenePhase) {
        let currentThermal = deviceConditions.overrides.thermal ?? MobileThermalLevel.fromProcessInfo()
        thermalLevel = currentThermal
        let activeClient = client
        switch phase {
        case .active:
            Task.detached(priority: .userInitiated) {
                activeClient?.onLifecycleEvent(.foreground, thermalLevel: currentThermal)
            }
        case .inactive, .background:
            // Lock-free cancellation + backgrounded lifecycle dispatch so @MainActor never blocks before iOS suspension (`P1 #5`).
            voiceEngine.cancel()
            activeSynthesisCancelFlag?.cancel()
            _ = activeClient?.cancelOperation(0)
            Task.detached(priority: .high) {
                activeClient?.onLifecycleEvent(.background, thermalLevel: currentThermal)
            }
        @unknown default:
            activeSynthesisCancelFlag?.cancel()
            _ = activeClient?.cancelOperation(0)
            Task.detached(priority: .high) {
                activeClient?.onLifecycleEvent(.background, thermalLevel: currentThermal)
            }
        }
    }

    public func handleMemoryWarning() {
        let currentThermal = deviceConditions.overrides.thermal ?? MobileThermalLevel.fromProcessInfo()
        thermalLevel = currentThermal
        let activeClient = client
        activeSynthesisCancelFlag?.cancel()
        _ = activeClient?.cancelOperation(0)
        Task.detached(priority: .high) {
            activeClient?.onLifecycleEvent(.memoryWarning, thermalLevel: currentThermal)
        }
        statusMessage = "iOS memory warning received; cancelled active generation and notified Rust core to trim GPU KV cache."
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

    public func reinitializePrivacyMode(_ mode: PrivacyMode) {
        let airGap = (mode == .sovereignDeviceOnly)
        airGapHardLock = airGap
        sovereignLanPairingEnabled = !airGap
        if airGap {
            controlPlane.pairedEndpoint = nil
            airGapController.setHardLocked(true)
            Task { @MainActor [weak self] in
                await self?.airGapController.awaitQuiescence()
                self?.refreshSocketTelemetry()
            }
        }
        switch Self.tryInitializeNativeClient(
            modelsDirectory: modelsDirectory,
            vaultDirectory: vaultDirectory,
            privacyMode: mode
        ) {
        case .success(let native):
            client = native
            vaultKeyBackedByKeychain = native.vaultKeyBackedByKeychain
            measuredKeychainAccessibleClass = native.measuredKeychainAccessibleClass
            measuredBackupExcluded = native.measuredBackupExcluded
            measuredFallbackFileModeOctal = native.measuredFallbackFileModeOctal
            statusMessage = nil
            if !airGap {
                airGapController.setHardLocked(false)
            }
            wireSharedNetworkAndControlPlane()
            refreshFromCore()
            loadLocalModels()
        case .failure(let error):
            airGapController.setHardLocked(true)
            airGapHardLock = true
            sovereignLanPairingEnabled = false
            vaultKeyBackedByKeychain = client?.vaultKeyBackedByKeychain
            measuredKeychainAccessibleClass = client?.measuredKeychainAccessibleClass
            measuredBackupExcluded = client?.measuredBackupExcluded
            measuredFallbackFileModeOctal = client?.measuredFallbackFileModeOctal
            refreshSocketTelemetry()
            statusMessage = "Failed to switch privacy mode: \(error.localizedDescription)"
        }
    }

    /// Runs the full on-device Voice Morph loop via `sw_mobile_voice_command_v2` on `SubstrateBackgroundExecutor`,
    /// propagating `onToken` returning `false` (`SwMobileTokenCallbackV2` `0`) on cancellation.
    public func handleUserInstruction(_ instruction: String) {
        let trimmed = instruction.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        guard let client else {
            statusMessage = "Cannot route instruction: native Rust client unavailable."
            return
        }

        activeSynthesisCancelFlag?.cancel()
        let cancelFlag = SynthesisCancelFlag()
        activeSynthesisCancelFlag = cancelFlag
        let opId = nextNativeOperationId
        nextNativeOperationId &+= 1
        controlPlane.beginActiveOperation(id: opId)

        statusMessage = nil
        lastOperationError = nil
        isMorphing = true
        morphPrompt = trimmed
        morphStreamPreview = ""
        streamedTokenCount = 0
        voiceEngine.speakSpeculativeAcknowledgment(forInstruction: trimmed)
        let currentAppId = activeApp?.appId
        let exec = backgroundExecutor
        let weakCoordinator = WeakCoordinatorRef(self)

        Task { [weak self] in
            do {
                let tokenAccumulator = MorphTokenBuffer()
                let (result, updatedList, updatedLedger) = try await exec.run {
                    let res = try client.voiceCommandCancellable(
                        transcript: trimmed,
                        activeAppId: currentAppId
                    ) { token in
                        if cancelFlag.isCancelled {
                            return false
                        }
                        let update = tokenAccumulator.append(token)
                        Task { @MainActor in
                            guard let owner = weakCoordinator.value, !cancelFlag.isCancelled else { return }
                            owner.morphStreamPreview = update.snapshot
                            owner.streamedTokenCount = update.tokenCount
                            owner.voiceEngine.reportBuildingProgress(
                                instruction: trimmed,
                                streamedTokens: update.snapshot
                            )
                        }
                        return !cancelFlag.isCancelled
                    }
                    let list = (try? client.listMicroApps()) ?? []
                    let led = res.privacyLedger ?? (try? client.privacyLedger())
                    return (res, list, led)
                }

                guard let self else { return }
                self.controlPlane.endActiveOperation(id: opId)
                guard !cancelFlag.isCancelled else {
                    self.isMorphing = false
                    self.statusMessage = "Generation cancelled."
                    return
                }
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

                if let morphedBundle = result.bundle {
                    var mergedApps = updatedList
                    if !mergedApps.contains(where: { $0.appId == morphedBundle.appId }) {
                        mergedApps.insert(morphedBundle, at: 0)
                    } else {
                        mergedApps = mergedApps.map { $0.appId == morphedBundle.appId ? morphedBundle : $0 }
                    }
                    self.controlPlane.syncCheckpointsFromVaultApps(mergedApps)
                    withAnimation(.spring(response: 0.35, dampingFraction: 0.85)) {
                        self.apps = mergedApps
                        self.appSelectionEpoch &+= 1
                        self.activeAppId = morphedBundle.appId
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
                    self.controlPlane.syncCheckpointsFromVaultApps(updatedList)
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
                self.voiceEngine.speakLocalReply(reply)
            } catch SelfwareCoreError.operationCancelled {
                guard let self else { return }
                self.controlPlane.endActiveOperation(id: opId)
                self.isMorphing = false
                self.statusMessage = "Native operation cancelled."
                self.voiceEngine.cancel()
            } catch {
                guard let self else { return }
                self.controlPlane.endActiveOperation(id: opId)
                self.isMorphing = false
                self.lastOperationError = error.localizedDescription
                self.statusMessage = error.localizedDescription
                self.voiceEngine.cancel()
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

        let currentAppId = activeBundle.appId
        let expectedVersion = max(1, activeRenderedState?.version ?? activeBundle.version)
        nextWidgetOpGeneration &+= 1
        let fencedGen = nextWidgetOpGeneration
        let capturedEpoch = appSelectionEpoch
        let priorAppState = activeAppState
        let priorRenderedState = activeRenderedState
        let exec = backgroundExecutor

        do {
            let result = try await exec.run {
                try client.dispatchFencedWidgetAction(
                    appId: currentAppId,
                    expectedVersion: expectedVersion,
                    opGeneration: fencedGen,
                    actionId: actionId,
                    inputs: inputs,
                    searchQuery: searchQuery,
                    activeTab: activeTab
                )
            }

            // `(opGeneration, appId, expectedVersion)` completion fence: discard stale out-of-order completions!
            let currentVersionNow = max(1, activeRenderedState?.version ?? activeApp?.version ?? expectedVersion)
            guard activeAppId == currentAppId,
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

    public func rollbackApp(appId: String) {
        Task { @MainActor [weak self] in
            _ = await self?.rollbackAppAsync(appId: appId)
        }
    }

    @discardableResult
    public func rollbackAppAsync(appId: String) async -> Result<MicroAppBundle, Error> {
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
            apps = updatedApps
            controlPlane.syncCheckpointsFromVaultApps(updatedApps)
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

/// Public alias ensuring both `SubstrateRootView` and `SelfwareSubstrateRootView` share 100% of the UI.
public typealias SelfwareSubstrateRootView = SubstrateRootView

/// Thread-safe weak coordinator box avoiding Swift 6 `#SendableClosureCaptures` warnings on `weak self`.
private final class WeakCoordinatorRef: @unchecked Sendable {
    weak var value: SubstrateAppCoordinator?
    init(_ value: SubstrateAppCoordinator) {
        self.value = value
    }
}

/// Thread-safe cancellation flag propagating `false` (`0`) into `SwMobileTokenCallbackV2`.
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
                                    SelfwarePalette.phiGold,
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
        HStack(spacing: 5) {
            Text("KV REUSE ⚡")
                .font(SelfwareTypography.monoBadge)
            Text("\(reusedPrefixTokens) tok")
                .font(SelfwareTypography.monoCode)
                .monospacedDigit()
        }
        .foregroundStyle(emerald)
        .padding(.horizontal, 10)
        .padding(.vertical, 5)
        .background(emerald.opacity(pulseActive ? 0.22 : 0.14))
        .overlay(
            Capsule()
                .strokeBorder(emerald.opacity(pulseActive ? 0.90 : 0.48), lineWidth: pulseActive ? 1.4 : 1.0)
        )
        .clipShape(Capsule())
        .shadow(
            color: (pulseActive && !calmMode) ? emerald.opacity(0.40) : .clear,
            radius: (pulseActive && !calmMode) ? 5 : 0
        )
        .scaleEffect((pulseActive && !calmMode) ? 1.02 : 1.0)
        .animation(calmMode ? nil : .easeInOut(duration: SelfwareMetrics.standardTransitionSeconds), value: pulseActive)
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
                    .fill(clamped > 0.62 ? SelfwarePalette.phiGold : SelfwarePalette.statusVerified)
                    .frame(width: 3, height: barHeight)
            }
        }
        .frame(height: 18)
        .accessibilityHidden(true)
    }
}

/// Root navigation shell wiring the Voice Morph Canvas, Privacy Ledger, Model Manager, and OS lifecycle signals.
public struct SubstrateRootView: View {
    private enum SubstrateTab: Hashable {
        case canvas
        case control
        case privacy
        case models
    }

    @ObservedObject public var coordinator: SubstrateAppCoordinator
    @ObservedObject private var voiceEngine: VoiceGuideEngine
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @FocusState private var isCommandFieldFocused: Bool
    @State private var selectedTab: SubstrateTab = .canvas

    public init(coordinator: SubstrateAppCoordinator) {
        self.coordinator = coordinator
        self._voiceEngine = ObservedObject(wrappedValue: coordinator.voiceEngine)
    }

    private var calmMode: Bool {
        reduceMotion || coordinator.isThermalThrottled
    }

    private var phiMood: PhiMood {
        coordinator.derivedPhiMood(isPrivacyTab: selectedTab == .privacy)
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
                    ?? "Mic live (16 kHz PCM) · On-device OS STT unavailable — pick a voice chip or type below"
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
            return "Hi! I'm Phi. Tap me to speak — I'll morph this screen into any private on-device app."
        }
    }

    public var body: some View {
        TabView(selection: $selectedTab) {
            NavigationStack {
                voiceMorphWorkspaceView
            }
            .tabItem {
                Label("Canvas", systemImage: "waveform.circle.fill")
            }
            .tag(SubstrateTab.canvas)

            NavigationStack {
                ControlPlaneView(
                    store: coordinator.controlPlane,
                    airGapHardLock: coordinator.airGapHardLock,
                    onSignApprovalDecision: { approval, decision in
                        coordinator.signRemoteApprovalDecision(approval: approval, decision: decision)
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
                    deviceConditions: coordinator.deviceConditions,
                    isNativeLedgerBacked: coordinator.isNativeLedgerBacked,
                    vaultKeyBackedByKeychain: coordinator.vaultKeyBackedByKeychain,
                    measuredKeychainAccessibleClass: coordinator.measuredKeychainAccessibleClass,
                    measuredBackupExcluded: coordinator.measuredBackupExcluded,
                    measuredFallbackFileModeOctal: coordinator.measuredFallbackFileModeOctal,
                    socketTelemetry: coordinator.socketTelemetry,
                    onRefresh: { coordinator.refreshFromCore() },
                    onPrivacyModeChanged: { coordinator.reinitializePrivacyMode($0) }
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
        .preferredColorScheme(.dark)
        .environment(\.openURL, OpenURLAction { _ in .discarded })
        .onChange(of: selectedTab) { _, _ in
            SelfwareHaptics.selection()
        }
        .onChange(of: coordinator.lastOperationError) { _, newError in
            if newError != nil {
                SelfwareHaptics.milestoneGuardrail()
            }
        }
        .onChange(of: scenePhase) { _, newPhase in
            coordinator.handleScenePhase(newPhase)
        }
        .onChange(of: voiceEngine.shouldFocusComposer) { _, shouldFocus in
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

    private var voiceMorphWorkspaceView: some View {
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
                    optimisticRollbackToken: coordinator.widgetRollbackToken
                )
                .transition(.opacity.combined(with: .scale(scale: 0.98)))
            } else {
                heroVoiceMorphCanvas
            }

            Divider().background(SelfwarePalette.hairline)
            voiceCommandDock
        }
        .background(SelfwarePalette.canvas.ignoresSafeArea())
        .navigationTitle(coordinator.activeApp?.name ?? "Voice Morph Canvas")
    }

    // MARK: - Vaulted Micro-App Switcher Strip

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

    // MARK: - Living Prefill/Decode Telemetry Ribbon

    private var streamingMorphBanner: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                if calmMode {
                    ProgressView()
                        .tint(coordinator.dynamicAccentColor)
                } else {
                    Circle()
                        .fill(coordinator.dynamicAccentColor)
                        .frame(width: 8, height: 8)
                }
                Text(coordinator.isNeuralLiveActive ? "BUILDING · LOCAL NEURAL" : "BUILDING · ON-DEVICE")
                    .font(SelfwareTypography.sectionLabel)
                    .foregroundStyle(coordinator.dynamicAccentColor)
                    .lineLimit(1)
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
                        .font(SelfwareTypography.monoBadge)
                        .monospacedDigit()
                        .foregroundStyle(SelfwarePalette.phiGold)
                        .padding(.horizontal, 8)
                        .padding(.vertical, 3)
                        .background(SelfwarePalette.phiGold.opacity(0.14))
                        .clipShape(Capsule())
                }
            }
            LivingTelemetryShimmerRibbon(accentColor: coordinator.dynamicAccentColor, calmMode: calmMode)
            Text("\"\(coordinator.morphPrompt)\"")
                .font(SelfwareTypography.bodySecondary)
                .foregroundStyle(SelfwarePalette.textPrimary)
                .lineLimit(2)
            if !coordinator.morphStreamPreview.isEmpty {
                Text(String(coordinator.morphStreamPreview.suffix(96)))
                    .font(SelfwareTypography.monoCode)
                    .foregroundStyle(SelfwarePalette.phiGold)
                    .lineLimit(2)
            }
        }
        .padding(SelfwareMetrics.cardPadding)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(SelfwarePalette.panelAlt)
        .overlay(
            Rectangle()
                .frame(height: 1)
                .foregroundStyle(coordinator.dynamicAccentColor.opacity(0.55)),
            alignment: .bottom
        )
    }

    // MARK: - Hero "Speak to Become Any App" Canvas with Animated Phi (Φ)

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

    private var heroVoiceMorphCanvas: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: SelfwareMetrics.sectionSpacing) {
                // Single compact status bar: adapts to 2 clean lines on narrow phones so badges never truncate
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

                // Focused single-column hero card with generous whitespace and clear hierarchy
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

                    HStack(spacing: 6) {
                        Circle()
                            .fill(phiMood.spec.accentColor)
                            .frame(width: 8, height: 8)
                        Text(phiMood.spec.statusText)
                            .font(SelfwareTypography.monoBadge)
                            .foregroundStyle(phiMood.spec.accentColor)
                    }
                    .padding(.horizontal, 12)
                    .padding(.vertical, 6)
                    .background(phiMood.spec.accentColor.opacity(0.12))
                    .clipShape(Capsule())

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

                // Concise single-column starter prompts (>= 52pt touch targets, >= 16pt body)
                VStack(alignment: .leading, spacing: SelfwareMetrics.elementSpacing) {
                    Text("STARTERS")
                        .font(SelfwareTypography.sectionLabel)
                        .foregroundStyle(SelfwarePalette.textMuted)

                    ForEach(SubstrateAppCoordinator.voiceExampleChips, id: \.self) { example in
                        Button {
                            SelfwareHaptics.tap()
                            coordinator.handleUserInstruction(example)
                        } label: {
                            HStack(spacing: 12) {
                                Image(systemName: "mic.fill")
                                    .font(.callout)
                                    .foregroundStyle(coordinator.dynamicAccentColor)
                                Text(example)
                                    .font(SelfwareTypography.body.weight(.medium))
                                    .foregroundStyle(SelfwarePalette.textPrimary)
                                    .multilineTextAlignment(.leading)
                                Spacer(minLength: 8)
                                Image(systemName: "chevron.right")
                                    .font(.footnote.weight(.semibold))
                                    .foregroundStyle(SelfwarePalette.textMuted)
                            }
                            .padding(.horizontal, 16)
                            .padding(.vertical, 14)
                            .frame(maxWidth: .infinity, minHeight: 52, alignment: .leading)
                            .background(SelfwarePalette.panelAlt)
                            .overlay(
                                RoundedRectangle(cornerRadius: SelfwareMetrics.cardCornerRadius)
                                    .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
                            )
                            .clipShape(RoundedRectangle(cornerRadius: SelfwareMetrics.cardCornerRadius))
                        }
                        .buttonStyle(.plain)
                    }
                }

                if let msg = coordinator.statusMessage {
                    Text(msg)
                        .font(SelfwareTypography.monoCode)
                        .foregroundStyle(SelfwarePalette.statusPartial)
                        .selfwareCard(background: SelfwarePalette.panelAlt, padding: 12)
                }
            }
            .selfwareCenteredColumn(maxWidth: SelfwareMetrics.heroMaxColumnWidth)
            .padding(SelfwareMetrics.screenPadding)
            .padding(.bottom, 20)
        }
    }

    private var phiSpeechBubble: some View {
        Text(phiSpeechBubbleText)
            .font(SelfwareTypography.bodySecondary)
            .foregroundStyle(SelfwarePalette.textPrimary)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 14)
            .padding(.vertical, 12)
            .background(SelfwarePalette.panelAlt)
            .overlay(
                RoundedRectangle(cornerRadius: 12)
                    .strokeBorder(phiMood.spec.accentColor.opacity(0.40), lineWidth: 1)
            )
            .clipShape(RoundedRectangle(cornerRadius: 12))
    }

    private var quickVoiceMorphChipBar: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 8) {
                ForEach(VoiceGuideEngine.quickVoiceMorphChips) { chip in
                    Button {
                        SelfwareHaptics.tap()
                        voiceEngine.selectQuickVoiceChip(chip)
                    } label: {
                        HStack(spacing: 6) {
                            Image(systemName: "waveform")
                                .font(.footnote)
                            Text(chip.label)
                                .font(SelfwareTypography.monoBadge)
                        }
                        .padding(.horizontal, 14)
                        .frame(minHeight: SelfwareMetrics.minTouchTarget)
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
            .padding(.horizontal, 2)
        }
    }

    // MARK: - Bottom Voice & Text Command Dock with Compact Interactive Phi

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

    private var isListening: Bool {
        if case .listening = coordinator.voiceEngine.state { return true }
        return false
    }

    @ViewBuilder
    private var voiceStateBanner: some View {
        switch coordinator.voiceEngine.state {
        case .idle:
            HStack(spacing: 8) {
                Text("On-Device · \(coordinator.thermalLevel.label)")
                    .font(SelfwareTypography.monoCode)
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .lineLimit(1)
                if let totalMs = coordinator.lastTimingsMs["total_ms"] {
                    Text(String(format: "· %.0fms", totalMs))
                        .font(SelfwareTypography.monoCode)
                        .monospacedDigit()
                        .foregroundStyle(SelfwarePalette.textSecondary)
                }
                if coordinator.lastReusedPrefixTokens > 0 {
                    KvReusePulseBadge(
                        reusedPrefixTokens: coordinator.lastReusedPrefixTokens,
                        pulseActive: coordinator.kvReusePulseActive,
                        calmMode: calmMode
                    )
                }
                Spacer(minLength: 4)
                Button {
                    SelfwareHaptics.selection()
                    let next: VoiceCaptureMode = coordinator.voiceEngine.captureMode == .pushToTalk ? .handsFree : .pushToTalk
                    coordinator.voiceEngine.setCaptureMode(next)
                } label: {
                    Text(coordinator.voiceEngine.captureMode.rawValue)
                        .font(SelfwareTypography.monoBadge)
                        .foregroundStyle(coordinator.dynamicAccentColor)
                        .padding(.horizontal, 10)
                        .frame(minHeight: SelfwareMetrics.minTouchTarget)
                }
                .buttonStyle(.plain)
            }
        case .requestingPermission:
            Text("Requesting local microphone authorization…")
                .font(SelfwareTypography.monoCode)
                .foregroundStyle(SelfwarePalette.phiGold)
        case .listening(_, let partial):
            HStack(spacing: 8) {
                MiniSpectrumBarStrip(bands: voiceEngine.audioBands, calmMode: calmMode)
                Text(
                    voiceEngine.isLocalPcmOnly
                        ? (voiceEngine.localPcmStatusHint ?? "Mic live · Pick a chip or type below")
                        : (partial.isEmpty ? "Listening on-device…" : partial)
                )
                .font(SelfwareTypography.monoCode)
                .foregroundStyle(voiceEngine.isLocalPcmOnly ? SelfwarePalette.statusVerified : coordinator.dynamicAccentColor)
                .lineLimit(2)
            }
        case .routingIntent(let transcript):
            Text("Routing: \"\(transcript)\"")
                .font(SelfwareTypography.monoCode)
                .foregroundStyle(SelfwarePalette.statusInfo)
        case .buildingMicroApp(_, let streamed):
            Text("Building: \(streamed.suffix(64))")
                .font(SelfwareTypography.monoCode)
                .foregroundStyle(SelfwarePalette.phiGold)
        case .speaking(let reply):
            Text(reply)
                .font(SelfwareTypography.monoCode)
                .foregroundStyle(SelfwarePalette.statusVerified)
        case .unavailableOnDevice(let reason):
            Text(reason)
                .font(SelfwareTypography.bodySecondary)
                .foregroundStyle(SelfwarePalette.statusBlocked)
        case .error(let message):
            Text(message)
                .font(SelfwareTypography.bodySecondary)
                .foregroundStyle(SelfwarePalette.statusBlocked)
        }
    }

    private func toggleVoiceCapture() {
        if isListening {
            coordinator.voiceEngine.stopListeningAndCommit()
        } else {
            coordinator.voiceEngine.startListening()
        }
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
