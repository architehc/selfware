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
/// encrypted micro-app state, and iOS lifecycle/memory/thermal notifications.
@MainActor
public final class SubstrateAppCoordinator: ObservableObject {
    @Published public var apps: [MicroAppBundle] = []
    @Published public var activeAppId: String?
    @Published public var activeAppState: [String: String] = [:]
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

        refreshFromCore()
    }

    public var activeApp: MicroAppBundle? {
        if let id = activeAppId, let match = apps.first(where: { $0.appId == id }) {
            return match
        }
        return apps.first
    }

    public func refreshFromCore() {
        guard let client else {
            statusMessage = "Native Rust substrate library is not initialized yet."
            return
        }
        do {
            let loadedApps = try client.listMicroApps()
            self.apps = loadedApps
            if activeAppId == nil, let first = loadedApps.first {
                selectApp(first)
            }
            self.ledger = try client.privacyLedger()
        } catch {
            statusMessage = error.localizedDescription
        }
    }

    public func selectApp(_ bundle: MicroAppBundle) {
        activeAppId = bundle.appId
        activeAppState = bundle.state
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
        }
    }

    public func handleUserInstruction(_ instruction: String) {
        let trimmed = instruction.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        guard let client else {
            statusMessage = "Cannot route instruction: native Rust client unavailable."
            return
        }

        statusMessage = nil
        let fallbackAppId = activeApp?.appId ?? "microapp-\(Int(Date().timeIntervalSince1970))"

        Task.detached(priority: .userInitiated) { [weak self] in
            do {
                let route = try client.routeVoiceIntent(transcript: trimmed)
                let targetAppId = route.targetAppId ?? fallbackAppId

                var streamed = ""
                let updatedBundle = try client.buildOrEditMicroApp(
                    appId: targetAppId,
                    voiceInstruction: trimmed
                ) { token in
                    streamed.append(token)
                    let snapshot = streamed
                    Task { @MainActor [weak self] in
                        self?.voiceEngine.reportBuildingProgress(
                            instruction: trimmed,
                            streamedTokens: snapshot
                        )
                    }
                    return true
                }

                let updatedLedger = try client.privacyLedger()
                let updatedList = try client.listMicroApps()

                await MainActor.run { [weak self] in
                    guard let self else { return }
                    self.apps = updatedList.isEmpty ? [updatedBundle] : updatedList
                    self.selectApp(updatedBundle)
                    self.ledger = updatedLedger
                    let reply = route.spokenReply.isEmpty
                        ? "Updated \(updatedBundle.name) to version \(updatedBundle.version)."
                        : route.spokenReply
                    self.voiceEngine.speakLocalReply(reply)
                }
            } catch {
                await MainActor.run { [weak self] in
                    self?.statusMessage = error.localizedDescription
                    self?.voiceEngine.cancel()
                }
            }
        }
    }

    public func rollbackApp(appId: String) {
        guard let client else { return }
        do {
            let reverted = try client.rollbackMicroApp(appId: appId)
            selectApp(reverted)
            apps = try client.listMicroApps()
            voiceEngine.speakLocalReply("Rolled back \(reverted.name) to version \(reverted.version).")
        } catch {
            statusMessage = error.localizedDescription
        }
    }

    public func handleWidgetAction(action: String, state: [String: String]) {
        activeAppState = state
        handleUserInstruction("Handle action '\(action)' with state \(state)")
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

/// Root navigation shell wiring Workspace, Privacy Ledger, Model Manager, and OS lifecycle signals.
public struct SubstrateRootView: View {
    @ObservedObject public var coordinator: SubstrateAppCoordinator
    @Environment(\.scenePhase) private var scenePhase

    public init(coordinator: SubstrateAppCoordinator) {
        self.coordinator = coordinator
    }

    public var body: some View {
        TabView {
            NavigationStack {
                workspaceView
            }
            .tabItem {
                Label("Substrate", systemImage: "waveform.and.magnifyingglass")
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
                    airGapHardLock: coordinator.airGapHardLock
                )
            }
            .tabItem {
                Label("Models", systemImage: "cpu.fill")
            }
        }
        .tint(SelfwarePalette.phiAmber)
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

    private var workspaceView: some View {
        VStack(spacing: 0) {
            if let active = coordinator.activeApp {
                SubstrateRendererView(
                    bundle: active,
                    appState: $coordinator.activeAppState,
                    onAction: { action, state in
                        coordinator.handleWidgetAction(action: action, state: state)
                    },
                    onVoicePrompt: { prompt in
                        coordinator.voiceEngine.startListening(seedPrompt: prompt)
                    },
                    onRollback: { appId in
                        coordinator.rollbackApp(appId: appId)
                    }
                )
            } else {
                emptyWorkspaceView
            }

            Divider().background(SelfwarePalette.hairline)
            voiceCommandDock
        }
        .background(SelfwarePalette.canvas.ignoresSafeArea())
        .navigationTitle("Selfware Substrate")
    }

    private var emptyWorkspaceView: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                HonestStatusBadge(
                    coordinator.airGapHardLock ? "AIR-GAP · 0 B CLOUD" : "LOCAL LAN ENABLED",
                    level: coordinator.airGapHardLock ? .verified : .info
                )
                Text("Speak or type to build your first local micro-app.")
                    .font(.title3.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                Text("Every micro-app compiles to declarative ui.json widgets rendered natively at 120 Hz and saved in your AES-256 Keychain vault.")
                    .font(.subheadline)
                    .foregroundStyle(SelfwarePalette.textSecondary)
                if let msg = coordinator.statusMessage {
                    Text(msg)
                        .font(.caption.monospaced())
                        .foregroundStyle(SelfwarePalette.statusPartial)
                }
            }
            .padding(20)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private var voiceCommandDock: some View {
        VStack(alignment: .leading, spacing: 8) {
            voiceStateBanner

            HStack(spacing: 8) {
                TextField("Describe an app or edit locally...", text: $coordinator.typedInstruction)
                    .textFieldStyle(.roundedBorder)
                    .submitLabel(.send)
                    .onSubmit {
                        let text = coordinator.typedInstruction
                        coordinator.typedInstruction = ""
                        coordinator.handleUserInstruction(text)
                    }

                Button {
                    toggleVoiceCapture()
                } label: {
                    Image(systemName: isListening ? "stop.circle.fill" : "mic.circle.fill")
                        .font(.title2)
                }
                .tint(isListening ? SelfwarePalette.statusBlocked : SelfwarePalette.phiAmber)
                .accessibilityLabel(isListening ? "Stop On-Device Voice Capture" : "Start On-Device Voice Capture")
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
            HStack {
                Text("On-Device Speech · Thermal: \(coordinator.thermalLevel.label)")
                    .font(.caption2.monospaced())
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer()
                Button(coordinator.voiceEngine.captureMode.rawValue) {
                    let next: VoiceCaptureMode = coordinator.voiceEngine.captureMode == .pushToTalk ? .handsFree : .pushToTalk
                    coordinator.voiceEngine.setCaptureMode(next)
                }
                .font(.caption2.monospaced().weight(.semibold))
                .foregroundStyle(SelfwarePalette.phiAmber)
            }
        case .requestingPermission:
            Text("Requesting local microphone & on-device speech authorization...")
                .font(.caption.monospaced())
                .foregroundStyle(SelfwarePalette.phiGold)
        case .listening(_, let partial):
            Text(partial.isEmpty ? "Listening strictly on-device..." : partial)
                .font(.caption.monospaced())
                .foregroundStyle(SelfwarePalette.phiAmber)
        case .routingIntent(let transcript):
            Text("Routing intent locally (FunctionGemma 270M): \"\(transcript)\"")
                .font(.caption.monospaced())
                .foregroundStyle(SelfwarePalette.statusInfo)
        case .buildingMicroApp(_, let streamed):
            Text("Building declarative ui.json (LFM3-1.7B): \(streamed.suffix(64))")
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
