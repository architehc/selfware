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
    @Published public var typedInstruction: String = ""
    @Published public var statusMessage: String?
    @Published public var thermalLevel: MobileThermalLevel = .fromProcessInfo()
    /// Transient celebration state after a completed morph/action; auto-relaxes to `.idle`.
    @Published public var recentSuccessActive: Bool = false
    /// Non-nil when the most recent operation failed; cleared on next instruction or success.
    @Published public var lastOperationError: String?

    public let voiceEngine: VoiceGuideEngine
    public let modelInstaller: LocalModelInstaller
    public let modelsDirectory: URL
    public let vaultDirectory: URL

    private var client: (any SelfwareSubstrateManaging)?
    private var successRelaxTask: Task<Void, Never>?
    private var kvReuseRelaxTask: Task<Void, Never>?

    public init(
        client: (any SelfwareSubstrateManaging)? = nil,
        modelsDirectory: URL? = nil,
        vaultDirectory: URL? = nil
    ) {
        let appSupport = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? FileManager.default.temporaryDirectory
        let resolvedModels = modelsDirectory ?? appSupport.appendingPathComponent("SelfwareSubstrate/models", isDirectory: true)
        let resolvedVault = vaultDirectory ?? appSupport.appendingPathComponent("SelfwareSubstrate/vault", isDirectory: true)

        self.modelsDirectory = resolvedModels
        self.vaultDirectory = resolvedVault
        self.voiceEngine = VoiceGuideEngine()
        self.modelInstaller = LocalModelInstaller(modelsDirectory: resolvedModels)
        self.ledger = PrivacyLedger(
            privacyMode: .sovereignDeviceOnly,
            airGapLocked: true,
            cloudBytesSent: 0,
            lanBytesSent: 0,
            kvPrecision: .rotatedQ4_0,
            kvCacheBytes: 0,
            kvCompressionRatio: 3.56,
            vaultEncrypted: true,
            activeModels: []
        )

        if let injected = client {
            self.client = injected
        } else {
            switch Self.tryInitializeNativeClient(
                modelsDirectory: resolvedModels,
                vaultDirectory: resolvedVault,
                privacyMode: .sovereignDeviceOnly
            ) {
            case .success(let native):
                self.client = native
            case .failure(let error):
                self.client = nil
                self.statusMessage = "Native substrate init failed: \(error.localizedDescription)"
            }
        }

        self.voiceEngine.onTranscriptFinalized = { [weak self] transcript in
            self?.handleUserInstruction(transcript)
        }

        // Automatically reload on-device weights into Rust core after any GGUF finishes SHA-256 verification.
        self.modelInstaller.onModelInstalled = { [weak self] _ in
            self?.loadLocalModels()
        }

        refreshFromCore()
        loadLocalModels()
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

    /// Calls `sw_mobile_load_models(handle, models_dir_utf8)` off the main thread to verify & load
    /// FunctionGemma 270M + LFM3-1.7B GSQ-RCO weights if present on disk.
    public func loadLocalModels() {
        guard let client else { return }
        let dir = modelsDirectory

        Task.detached(priority: .utility) { [weak self] in
            do {
                let report = try client.loadModels(modelsDir: dir)
                let updatedLedger = try? client.privacyLedger()
                await MainActor.run { [weak self] in
                    guard let self else { return }
                    self.modelsReport = report
                    self.inferenceMode = report.isNeuralLiveReady ? .neuralLive : .offlineDeterministic
                    if let updatedLedger {
                        self.ledger = updatedLedger
                    }
                }
            } catch {
                await MainActor.run { [weak self] in
                    guard let self else { return }
                    self.inferenceMode = .offlineDeterministic
                    self.statusMessage = error.localizedDescription
                }
            }
        }
    }

    public func refreshFromCore() {
        guard let client else {
            statusMessage = "Native Rust substrate library is not initialized yet."
            return
        }
        do {
            let loadedApps = try client.listMicroApps()
            self.apps = loadedApps
            if let currentId = activeAppId, let match = loadedApps.first(where: { $0.appId == currentId }) {
                selectApp(match)
            }
            self.ledger = try client.privacyLedger()
        } catch {
            statusMessage = error.localizedDescription
        }
    }

    public func selectApp(_ bundle: MicroAppBundle) {
        activeAppId = bundle.appId
        if let rendered = bundle.renderedState {
            activeRenderedState = rendered
            activeAppState = bundle.state.merging(rendered.stringStateValues) { _, live in live }
        } else {
            activeRenderedState = nil
            activeAppState = bundle.state
        }
    }

    public func showVoiceMorphCanvas() {
        activeAppId = nil
        activeRenderedState = nil
        activeAppState = [:]
    }

    public func handleScenePhase(_ phase: ScenePhase) {
        let currentThermal = MobileThermalLevel.fromProcessInfo()
        thermalLevel = currentThermal
        switch phase {
        case .active:
            client?.onLifecycleEvent(.foreground, thermalLevel: currentThermal)
        case .inactive, .background:
            // Pause Metal GPU command submission immediately before iOS suspends the process.
            voiceEngine.cancel()
            client?.onLifecycleEvent(.background, thermalLevel: currentThermal)
        @unknown default:
            client?.onLifecycleEvent(.background, thermalLevel: currentThermal)
        }
    }

    public func handleMemoryWarning() {
        let currentThermal = MobileThermalLevel.fromProcessInfo()
        thermalLevel = currentThermal
        client?.onLifecycleEvent(.memoryWarning, thermalLevel: currentThermal)
        statusMessage = "iOS memory warning received; Rust core notified to trim GPU KV cache."
    }

    public func handleThermalStateChange() {
        let currentThermal = MobileThermalLevel.fromProcessInfo()
        thermalLevel = currentThermal
        client?.onLifecycleEvent(.thermalChange, thermalLevel: currentThermal)
    }

    public func reinitializePrivacyMode(_ mode: PrivacyMode) {
        let airGap = (mode == .sovereignDeviceOnly)
        airGapHardLock = airGap
        sovereignLanPairingEnabled = !airGap
        switch Self.tryInitializeNativeClient(
            modelsDirectory: modelsDirectory,
            vaultDirectory: vaultDirectory,
            privacyMode: mode
        ) {
        case .success(let native):
            client = native
            statusMessage = nil
            refreshFromCore()
            loadLocalModels()
        case .failure(let error):
            statusMessage = "Failed to switch privacy mode: \(error.localizedDescription)"
        }
    }

    /// Runs the full on-device Voice Morph loop via `sw_mobile_voice_command`, streaming tokens
    /// into the morph banner and transitioning smoothly into the resulting interactive app.
    public func handleUserInstruction(_ instruction: String) {
        let trimmed = instruction.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        guard let client else {
            statusMessage = "Cannot route instruction: native Rust client unavailable."
            return
        }

        statusMessage = nil
        lastOperationError = nil
        isMorphing = true
        morphPrompt = trimmed
        morphStreamPreview = ""
        streamedTokenCount = 0
        voiceEngine.speakSpeculativeAcknowledgment(forInstruction: trimmed)
        let currentAppId = activeApp?.appId

        Task.detached(priority: .userInitiated) { [weak self] in
            do {
                let tokenAccumulator = MorphTokenBuffer()
                let result = try client.voiceCommand(
                    transcript: trimmed,
                    activeAppId: currentAppId
                ) { token in
                    let update = tokenAccumulator.append(token)
                    Task { @MainActor [weak self] in
                        self?.morphStreamPreview = update.snapshot
                        self?.streamedTokenCount = update.tokenCount
                        self?.voiceEngine.reportBuildingProgress(
                            instruction: trimmed,
                            streamedTokens: update.snapshot
                        )
                    }
                }

                let updatedList = (try? client.listMicroApps()) ?? []
                let updatedLedger = result.privacyLedger ?? (try? client.privacyLedger())

                await MainActor.run { [weak self] in
                    guard let self else { return }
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
                    }

                    if let morphedBundle = result.bundle {
                        var mergedApps = updatedList
                        if !mergedApps.contains(where: { $0.appId == morphedBundle.appId }) {
                            mergedApps.insert(morphedBundle, at: 0)
                        } else {
                            mergedApps = mergedApps.map { $0.appId == morphedBundle.appId ? morphedBundle : $0 }
                        }
                        withAnimation(.spring(response: 0.35, dampingFraction: 0.85)) {
                            self.apps = mergedApps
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
                    self.voiceEngine.speakLocalReply(reply)
                }
            } catch {
                await MainActor.run { [weak self] in
                    guard let self else { return }
                    self.isMorphing = false
                    self.lastOperationError = error.localizedDescription
                    self.statusMessage = error.localizedDescription
                    self.voiceEngine.cancel()
                }
            }
        }
    }

    /// Dispatches an interactive widget action directly via `sw_mobile_dispatch_action`,
    /// refreshes `RenderedAppState`, and speaks any `spoken_reply` via offline `AVSpeechSynthesizer`.
    public func handleWidgetAction(
        actionId: String,
        inputs: [String: Any],
        searchQuery: String? = nil,
        activeTab: String? = nil
    ) {
        guard let client, let currentAppId = activeApp?.appId else {
            lastOperationError = "Cannot dispatch action: no active micro-app."
            statusMessage = lastOperationError
            return
        }

        // Convert `[String: Any]` to strictly `Sendable` `[String: JsonValue]` before crossing task boundary.
        let sendableInputs = inputs.mapValues { JsonValue.fromAny($0) }

        Task.detached(priority: .userInitiated) { [weak self] in
            do {
                let foundationInputs = sendableInputs.mapValues { $0.toFoundationObject() }
                let result = try client.dispatchAction(
                    appId: currentAppId,
                    actionId: actionId,
                    inputs: foundationInputs,
                    searchQuery: searchQuery,
                    activeTab: activeTab
                )
                await MainActor.run { [weak self] in
                    guard let self else { return }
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
                }
            } catch {
                await MainActor.run { [weak self] in
                    self?.lastOperationError = error.localizedDescription
                    self?.statusMessage = error.localizedDescription
                }
            }
        }
    }

    public func rollbackApp(appId: String) {
        guard let client else { return }
        do {
            let reverted = try client.rollbackMicroApp(appId: appId)
            apps = try client.listMicroApps()
            selectApp(reverted)
            triggerSuccessPulse()
            voiceEngine.speakLocalReply("Rolled back \(reverted.name) to version \(reverted.version).")
        } catch {
            lastOperationError = error.localizedDescription
            statusMessage = error.localizedDescription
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
        HStack(spacing: 4) {
            Text("KV REUSE ⚡")
                .font(.caption2.monospaced().weight(.bold))
            Text("\(reusedPrefixTokens) tok")
                .font(.caption2.monospaced())
        }
        .foregroundStyle(emerald)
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
                PrivacyLedgerView(
                    ledger: coordinator.ledger,
                    airGapHardLock: $coordinator.airGapHardLock,
                    sovereignLanPairingEnabled: $coordinator.sovereignLanPairingEnabled,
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
                    onReloadModels: { coordinator.loadLocalModels() }
                )
            }
            .tabItem {
                Label("Models", systemImage: "cpu.fill")
            }
            .tag(SubstrateTab.models)
        }
        .tint(coordinator.dynamicAccentColor)
        .preferredColorScheme(.dark)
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
                    }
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
                    withAnimation(.spring(response: 0.3, dampingFraction: 0.85)) {
                        coordinator.showVoiceMorphCanvas()
                    }
                } label: {
                    HStack(spacing: 4) {
                        Image(systemName: "sparkles")
                        Text("New Morph")
                    }
                    .font(.caption.monospaced().weight(.semibold))
                    .padding(.horizontal, 10)
                    .padding(.vertical, 6)
                    .foregroundStyle(coordinator.activeAppId == nil ? Color.black : SelfwarePalette.textSecondary)
                    .background(coordinator.activeAppId == nil ? coordinator.dynamicAccentColor : SelfwarePalette.panelAlt)
                    .clipShape(Capsule())
                }
                .buttonStyle(.plain)

                ForEach(coordinator.apps) { app in
                    let isSelected = app.appId == coordinator.activeAppId
                    let chipAccent = Color.fromHexOrAmber(app.accentHex)
                    Button {
                        withAnimation(.spring(response: 0.3, dampingFraction: 0.85)) {
                            coordinator.selectApp(app)
                        }
                    } label: {
                        HStack(spacing: 6) {
                            Circle()
                                .fill(chipAccent)
                                .frame(width: 7, height: 7)
                            Text(app.name)
                            Text("v\(app.version)")
                                .foregroundStyle(isSelected ? Color.black.opacity(0.75) : SelfwarePalette.textMuted)
                        }
                        .font(.caption.monospaced().weight(.medium))
                        .padding(.horizontal, 10)
                        .padding(.vertical, 6)
                        .foregroundStyle(isSelected ? Color.black : SelfwarePalette.textPrimary)
                        .background(isSelected ? chipAccent : SelfwarePalette.panelAlt)
                        .clipShape(Capsule())
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 8)
        }
        .background(SelfwarePalette.panel)
    }

    // MARK: - Living Prefill/Decode Telemetry Ribbon

    private var streamingMorphBanner: some View {
        VStack(alignment: .leading, spacing: 7) {
            HStack(spacing: 8) {
                if calmMode {
                    ProgressView()
                        .tint(coordinator.dynamicAccentColor)
                } else {
                    Circle()
                        .fill(coordinator.dynamicAccentColor)
                        .frame(width: 8, height: 8)
                }
                Text("MORPHING ON-DEVICE · \(coordinator.isNeuralLiveActive ? "LFM3-1.7B GSQ-RCO" : "LOCAL SYNTHESIS")")
                    .font(.caption.monospaced().weight(.bold))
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
                        .font(.caption2.monospaced().weight(.semibold))
                        .monospacedDigit()
                        .foregroundStyle(SelfwarePalette.phiGold)
                        .padding(.horizontal, 6)
                        .padding(.vertical, 2)
                        .background(SelfwarePalette.phiGold.opacity(0.14))
                        .clipShape(Capsule())
                }
            }
            LivingTelemetryShimmerRibbon(accentColor: coordinator.dynamicAccentColor, calmMode: calmMode)
            Text("\"\(coordinator.morphPrompt)\"")
                .font(.caption)
                .foregroundStyle(SelfwarePalette.textPrimary)
                .lineLimit(2)
            if !coordinator.morphStreamPreview.isEmpty {
                Text(String(coordinator.morphStreamPreview.suffix(96)))
                    .font(.caption2.monospaced())
                    .foregroundStyle(SelfwarePalette.phiGold)
                    .lineLimit(2)
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(SelfwarePalette.panelAlt)
        .overlay(
            Rectangle()
                .frame(height: 1)
                .foregroundStyle(coordinator.dynamicAccentColor.opacity(0.6)),
            alignment: .bottom
        )
    }

    // MARK: - Hero "Speak to Become Any App" Canvas with Animated Phi (Φ)

    private var heroVoiceMorphCanvas: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                // Honest status pills: Air-Gap + Neural Live vs Offline Deterministic
                HStack(spacing: 8) {
                    HonestStatusBadge(
                        coordinator.airGapHardLock ? "AIR-GAP · 0 B CLOUD" : "LOCAL LAN ENABLED",
                        level: coordinator.airGapHardLock ? .verified : .info
                    )
                    HonestStatusBadge(
                        coordinator.activeComputeBackendLabel,
                        level: coordinator.isNeuralLiveActive ? .verified : .partial
                    )
                }

                // Centerpiece animated Phi the Fox + sleek live speech bubble (tap Phi directly to talk)
                VStack(spacing: 14) {
                    phiSpeechBubble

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
                            toggleVoiceCapture()
                        }
                    )

                    if isListening {
                        quickVoiceMorphChipBar
                    }

                    VStack(spacing: 4) {
                        Text(
                            isListening
                                ? (voiceEngine.isLocalPcmOnly ? "Mic Live (16 kHz PCM) · Tap Phi to Stop" : "Tap Phi to Stop & Morph")
                                : "Tap Phi to Speak"
                        )
                            .font(.headline.weight(.semibold))
                            .foregroundStyle(SelfwarePalette.textPrimary)
                        Text(coordinator.honestInferenceBadgeLabel)
                            .font(.caption.monospaced())
                            .foregroundStyle(
                                coordinator.isNeuralLiveActive
                                    ? SelfwarePalette.statusVerified
                                    : SelfwarePalette.statusPartial
                            )
                    }
                }
                .padding(.vertical, 16)
                .padding(.horizontal, 14)
                .frame(maxWidth: .infinity)
                .background(SelfwarePalette.panel)
                .overlay(
                    RoundedRectangle(cornerRadius: 20)
                        .strokeBorder(
                            (isListening ? SelfwarePalette.statusVerified : phiMood.spec.accentColor).opacity(0.45),
                            lineWidth: 1.25
                        )
                )
                .clipShape(RoundedRectangle(cornerRadius: 20))

                // Quick voice example chips
                VStack(alignment: .leading, spacing: 10) {
                    Text("TRY SPEAKING OR TAPPING A MORPH")
                        .font(.caption.monospaced().weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textMuted)

                    ForEach(SubstrateAppCoordinator.voiceExampleChips, id: \.self) { example in
                        Button {
                            coordinator.handleUserInstruction(example)
                        } label: {
                            HStack(spacing: 10) {
                                Image(systemName: "mic.fill")
                                    .font(.caption)
                                    .foregroundStyle(coordinator.dynamicAccentColor)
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
                }

                if let msg = coordinator.statusMessage {
                    Text(msg)
                        .font(.caption.monospaced())
                        .foregroundStyle(SelfwarePalette.statusPartial)
                        .padding(10)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(SelfwarePalette.panel)
                        .clipShape(RoundedRectangle(cornerRadius: 8))
                }
            }
            .padding(20)
            .padding(.bottom, 24)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private var phiSpeechBubble: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 7) {
                Circle()
                    .fill(phiMood.spec.accentColor)
                    .frame(width: 8, height: 8)
                Text(phiMood.spec.statusText.uppercased())
                    .font(.caption2.monospaced().weight(.bold))
                    .foregroundStyle(phiMood.spec.accentColor)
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
        .padding(.vertical, 12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(SelfwarePalette.panelAlt)
        .overlay(
            RoundedRectangle(cornerRadius: 14)
                .strokeBorder(phiMood.spec.accentColor.opacity(0.35), lineWidth: 1)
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
            .padding(.horizontal, 2)
        }
    }

    // MARK: - Bottom Voice & Text Command Dock with Compact Interactive Phi

    private var voiceCommandDock: some View {
        VStack(alignment: .leading, spacing: 8) {
            voiceStateBanner

            if isListening && coordinator.activeApp != nil {
                quickVoiceMorphChipBar
            }

            HStack(spacing: 12) {
                dockedPhiCompanion

                TextField("Speak or type any voice morph command...", text: $coordinator.typedInstruction)
                    .textFieldStyle(.roundedBorder)
                    .focused($isCommandFieldFocused)
                    .submitLabel(.send)
                    .onSubmit {
                        submitTypedInstruction()
                    }
                    #if os(macOS)
                    .font(.body)
                    #endif

                Button {
                    submitTypedInstruction()
                } label: {
                    #if os(macOS)
                    Label("Morph", systemImage: "arrow.up.circle.fill")
                        .font(.callout.weight(.semibold))
                    #else
                    Image(systemName: "arrow.up.circle.fill")
                        .font(.title2)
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
            }
        }
        .padding(12)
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
                .foregroundStyle(coordinator.dynamicAccentColor)
            }
        case .requestingPermission:
            Text("Requesting local microphone authorization...")
                .font(.caption.monospaced())
                .foregroundStyle(SelfwarePalette.phiGold)
        case .listening(_, let partial):
            HStack(spacing: 8) {
                MiniSpectrumBarStrip(bands: voiceEngine.audioBands, calmMode: calmMode)
                Text(
                    voiceEngine.isLocalPcmOnly
                        ? (voiceEngine.localPcmStatusHint ?? "Mic live (16 kHz PCM) · Pick a voice chip or type below")
                        : (partial.isEmpty ? "Listening strictly on-device..." : partial)
                )
                .font(.caption.monospaced())
                .foregroundStyle(voiceEngine.isLocalPcmOnly ? SelfwarePalette.statusVerified : coordinator.dynamicAccentColor)
                .lineLimit(2)
            }
        case .routingIntent(let transcript):
            Text("Routing intent locally (FunctionGemma 270M): \"\(transcript)\"")
                .font(.caption.monospaced())
                .foregroundStyle(SelfwarePalette.statusInfo)
        case .buildingMicroApp(_, let streamed):
            Text("Morphing declarative ui.json (LFM3-1.7B): \(streamed.suffix(64))")
                .font(.caption.monospaced())
                .foregroundStyle(SelfwarePalette.phiGold)
        case .speaking(let reply):
            Text("Speaking locally: \(reply)")
                .font(.caption.monospaced())
                .foregroundStyle(SelfwarePalette.statusVerified)
        case .unavailableOnDevice(let reason):
            Text(reason)
                .font(.caption)
                .foregroundStyle(SelfwarePalette.statusBlocked)
        case .error(let message):
            Text(message)
                .font(.caption)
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
