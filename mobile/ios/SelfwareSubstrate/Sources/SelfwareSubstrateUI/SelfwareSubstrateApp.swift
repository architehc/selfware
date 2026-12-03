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
    @Published public var ledger: PrivacyLedger
    @Published public var airGapHardLock: Bool = true
    @Published public var sovereignLanPairingEnabled: Bool = false
    @Published public var typedInstruction: String = ""
    @Published public var statusMessage: String?
    @Published public var thermalLevel: MobileThermalLevel = .fromProcessInfo()

    public let voiceEngine: VoiceGuideEngine
    public let modelInstaller: LocalModelInstaller
    public let modelsDirectory: URL
    public let vaultDirectory: URL

    private var client: (any SelfwareSubstrateManaging)?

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
            self.client = Self.tryInitializeNativeClient(
                modelsDirectory: resolvedModels,
                vaultDirectory: resolvedVault,
                privacyMode: .sovereignDeviceOnly
            )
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
        inferenceMode == .neuralLive || (modelsReport?.isNeuralLiveReady ?? false)
    }

    public var honestInferenceBadgeLabel: String {
        isNeuralLiveActive
            ? InferenceMode.neuralLive.displayBadge
            : InferenceMode.offlineDeterministic.displayBadge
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
        if let native = Self.tryInitializeNativeClient(
            modelsDirectory: modelsDirectory,
            vaultDirectory: vaultDirectory,
            privacyMode: mode
        ) {
            client = native
            refreshFromCore()
            loadLocalModels()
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
        isMorphing = true
        morphPrompt = trimmed
        morphStreamPreview = ""
        let currentAppId = activeApp?.appId

        Task.detached(priority: .userInitiated) { [weak self] in
            do {
                let tokenAccumulator = MorphTokenBuffer()
                let result = try client.voiceCommand(
                    transcript: trimmed,
                    activeAppId: currentAppId
                ) { token in
                    let snapshot = tokenAccumulator.append(token)
                    Task { @MainActor [weak self] in
                        self?.morphStreamPreview = snapshot
                        self?.voiceEngine.reportBuildingProgress(
                            instruction: trimmed,
                            streamedTokens: snapshot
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

                    let reply = result.spokenReply.isEmpty
                        ? "Ready."
                        : result.spokenReply
                    self.voiceEngine.speakLocalReply(reply)
                }
            } catch {
                await MainActor.run { [weak self] in
                    guard let self else { return }
                    self.isMorphing = false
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
            statusMessage = "Cannot dispatch action: no active micro-app."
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
                    if let exportPath = result.exportPath, !exportPath.isEmpty {
                        self.statusMessage = "Exported encrypted file locally: \(exportPath)"
                    }
                    if let reply = result.spokenReply, !reply.isEmpty {
                        self.voiceEngine.speakLocalReply(reply)
                    }
                }
            } catch {
                await MainActor.run { [weak self] in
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
            voiceEngine.speakLocalReply("Rolled back \(reverted.name) to version \(reverted.version).")
        } catch {
            statusMessage = error.localizedDescription
        }
    }

    private static func tryInitializeNativeClient(
        modelsDirectory: URL,
        vaultDirectory: URL,
        privacyMode: PrivacyMode
    ) -> SelfwareSubstrateClient? {
        let tier = DeviceJetsamTier.detect()
        let recommendedContext: UInt32
        switch tier {
        case .ram4GB: recommendedContext = 2048
        case .ram6GB: recommendedContext = 4096
        case .ram8GBPlus: recommendedContext = 8192
        }
        return try? SelfwareSubstrateClient(
            modelsDirectory: modelsDirectory,
            vaultDirectory: vaultDirectory,
            privacyMode: privacyMode,
            maxContext: recommendedContext,
            kvPrecision: .rotatedQ4_0
        )
    }
}

/// Thread-safe token buffer used inside `sw_mobile_voice_command` streaming callback.
private final class MorphTokenBuffer: @unchecked Sendable {
    private let lock = NSLock()
    private var buffer: String = ""

    func append(_ token: String) -> String {
        lock.lock()
        defer { lock.unlock() }
        buffer.append(token)
        return buffer
    }
}

/// Root navigation shell wiring the Voice Morph Canvas, Privacy Ledger, Model Manager, and OS lifecycle signals.
public struct SubstrateRootView: View {
    @ObservedObject public var coordinator: SubstrateAppCoordinator
    @Environment(\.scenePhase) private var scenePhase

    public init(coordinator: SubstrateAppCoordinator) {
        self.coordinator = coordinator
    }

    public var body: some View {
        TabView {
            NavigationStack {
                voiceMorphWorkspaceView
            }
            .tabItem {
                Label("Canvas", systemImage: "waveform.circle.fill")
            }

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
        }
        .tint(coordinator.dynamicAccentColor)
        .preferredColorScheme(.dark)
        .onChange(of: scenePhase) { _, newPhase in
            coordinator.handleScenePhase(newPhase)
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
        ZStack(alignment: .bottomTrailing) {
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

            floatingVoiceMorphOrb
                .padding(.trailing, 18)
                .padding(.bottom, 96)
        }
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

    // MARK: - Live Streaming Morph Banner

    private var streamingMorphBanner: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                ProgressView()
                    .tint(coordinator.dynamicAccentColor)
                Text("MORPHING ON-DEVICE · \(coordinator.isNeuralLiveActive ? "LFM3-1.7B GSQ-RCO" : "LOCAL SYNTHESIS")")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(coordinator.dynamicAccentColor)
                Spacer()
            }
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

    // MARK: - Hero "Speak to Become Any App" Canvas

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
                        coordinator.isNeuralLiveActive ? "NEURAL LIVE (METAL)" : "OFFLINE DETERMINISTIC",
                        level: coordinator.isNeuralLiveActive ? .verified : .partial
                    )
                }

                VStack(alignment: .leading, spacing: 8) {
                    Text("Speak to become any app.")
                        .font(.largeTitle.weight(.bold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                    Text(
                        "100% on-device FunctionGemma 270M + LFM3-1.7B GSQ-RCO morphs this screen into native 120 Hz SwiftUI widgets encrypted with your iOS Keychain vault."
                    )
                    .font(.subheadline)
                    .foregroundStyle(SelfwarePalette.textSecondary)
                }

                // Interactive centerpiece morph orb card
                Button {
                    toggleVoiceCapture()
                } label: {
                    HStack(spacing: 14) {
                        ZStack {
                            Circle()
                                .fill(
                                    RadialGradient(
                                        colors: [
                                            (isListening ? SelfwarePalette.statusBlocked : coordinator.dynamicAccentColor),
                                            (isListening ? SelfwarePalette.statusBlocked : coordinator.dynamicAccentColor).opacity(0.18),
                                        ],
                                        center: .center,
                                        startRadius: 4,
                                        endRadius: 30
                                    )
                                )
                                .frame(width: 56, height: 56)
                            Image(systemName: isListening ? "stop.fill" : "waveform")
                                .font(.title2.weight(.bold))
                                .foregroundStyle(Color.white)
                        }
                        VStack(alignment: .leading, spacing: 4) {
                            Text(isListening ? "Listening strictly on-device..." : "Tap Voice Morph Orb to Speak")
                                .font(.headline)
                                .foregroundStyle(SelfwarePalette.textPrimary)
                            Text(coordinator.honestInferenceBadgeLabel)
                                .font(.caption.monospaced())
                                .foregroundStyle(
                                    coordinator.isNeuralLiveActive
                                        ? SelfwarePalette.statusVerified
                                        : SelfwarePalette.statusPartial
                                )
                        }
                        Spacer()
                    }
                    .padding(14)
                    .frame(maxWidth: .infinity)
                    .background(SelfwarePalette.panel)
                    .overlay(
                        RoundedRectangle(cornerRadius: 16)
                            .strokeBorder(
                                (isListening ? SelfwarePalette.statusBlocked : coordinator.dynamicAccentColor).opacity(0.6),
                                lineWidth: 1.5
                            )
                    )
                    .clipShape(RoundedRectangle(cornerRadius: 16))
                }
                .buttonStyle(.plain)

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
            .padding(.bottom, 84)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    // MARK: - Prominent Floating Voice Morph Orb

    private var floatingVoiceMorphOrb: some View {
        let orbColor = isListening ? SelfwarePalette.statusBlocked : coordinator.dynamicAccentColor
        return Button {
            toggleVoiceCapture()
        } label: {
            ZStack {
                Circle()
                    .fill(orbColor.opacity(isListening || coordinator.isMorphing ? 0.32 : 0.18))
                    .frame(width: 68, height: 68)
                Circle()
                    .fill(
                        LinearGradient(
                            colors: [orbColor, SelfwarePalette.phiGold],
                            startPoint: .topLeading,
                            endPoint: .bottomTrailing
                        )
                    )
                    .frame(width: 54, height: 54)
                    .shadow(color: orbColor.opacity(0.55), radius: 12, x: 0, y: 4)
                Image(systemName: isListening ? "stop.fill" : (coordinator.isMorphing ? "sparkles" : "waveform"))
                    .font(.title3.weight(.bold))
                    .foregroundStyle(Color.white)
            }
        }
        .buttonStyle(.plain)
        .accessibilityLabel(isListening ? "Stop On-Device Voice Morph Capture" : "Start Voice Morph Orb")
        .accessibilityHint("Captures 100 percent on-device voice commands to build or morph micro-apps.")
    }

    // MARK: - Bottom Voice & Text Command Dock

    private var voiceCommandDock: some View {
        VStack(alignment: .leading, spacing: 8) {
            voiceStateBanner

            HStack(spacing: 8) {
                TextField("Speak or type to morph this app...", text: $coordinator.typedInstruction)
                    .textFieldStyle(.roundedBorder)
                    .submitLabel(.send)
                    .onSubmit {
                        let text = coordinator.typedInstruction
                        coordinator.typedInstruction = ""
                        coordinator.handleUserInstruction(text)
                    }

                Button {
                    let text = coordinator.typedInstruction
                    coordinator.typedInstruction = ""
                    coordinator.handleUserInstruction(text)
                } label: {
                    Image(systemName: "arrow.up.circle.fill")
                        .font(.title2)
                }
                .disabled(coordinator.typedInstruction.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                .tint(coordinator.dynamicAccentColor)
                .accessibilityLabel("Run Local Voice Morph Command")
            }
        }
        .padding(12)
        .background(SelfwarePalette.panel)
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
                Spacer()
                Button(coordinator.voiceEngine.captureMode.rawValue) {
                    let next: VoiceCaptureMode = coordinator.voiceEngine.captureMode == .pushToTalk ? .handsFree : .pushToTalk
                    coordinator.voiceEngine.setCaptureMode(next)
                }
                .font(.caption2.monospaced().weight(.semibold))
                .foregroundStyle(coordinator.dynamicAccentColor)
            }
        case .requestingPermission:
            Text("Requesting local microphone & on-device speech authorization...")
                .font(.caption.monospaced())
                .foregroundStyle(SelfwarePalette.phiGold)
        case .listening(_, let partial):
            Text(partial.isEmpty ? "Listening strictly on-device..." : partial)
                .font(.caption.monospaced())
                .foregroundStyle(coordinator.dynamicAccentColor)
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
