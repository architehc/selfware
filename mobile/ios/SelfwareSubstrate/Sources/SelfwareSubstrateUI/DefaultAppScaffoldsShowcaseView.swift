import Foundation
import SelfwareCoreBridge
import SwiftUI

/// Honest readiness posture for `DefaultAppScaffoldsShowcaseView` (`AGENTS.md` Rule 3).
/// Never renders `.neuralLive` unless verified local GGUF builder weights are loaded and active.
public enum DefaultAppShowcaseReadinessPosture: String, CaseIterable, Equatable, Sendable {
    case sandboxPreview = "sandbox_preview"
    case offlineDeterministic = "offline_deterministic"
    case neuralLiveVerified = "neural_live_verified"

    public var badgeLabel: String {
        switch self {
        case .sandboxPreview:
            return "SANDBOX PREVIEW · DETERMINISTIC"
        case .offlineDeterministic:
            return "OFFLINE DETERMINISTIC"
        case .neuralLiveVerified:
            return "NEURAL LIVE (VERIFIED)"
        }
    }

    public var badgeLevel: HonestStatusBadge.Level {
        switch self {
        case .sandboxPreview, .offlineDeterministic:
            return .partial
        case .neuralLiveVerified:
            return .verified
        }
    }

    public var rendererInferenceMode: InferenceMode {
        switch self {
        case .neuralLiveVerified:
            return .neuralLive
        case .sandboxPreview, .offlineDeterministic:
            return .offlineDeterministic
        }
    }
}

/// Recorded outcome of a voice-prompt tap inside `DefaultAppScaffoldsShowcaseView` (`AGENTS.md` Rule 3).
public struct DefaultAppShowcaseVoicePromptDispatch: Equatable, Sendable {
    public let sequence: Int
    public let prompt: String
    public let statusSummary: String
    public let badgeLevel: HonestStatusBadge.Level
    public let inferenceMode: InferenceMode

    public init(
        sequence: Int,
        prompt: String,
        statusSummary: String,
        badgeLevel: HonestStatusBadge.Level,
        inferenceMode: InferenceMode
    ) {
        self.sequence = sequence
        self.prompt = prompt
        self.statusSummary = statusSummary
        self.badgeLevel = badgeLevel
        self.inferenceMode = inferenceMode
    }
}

/// Interactive real-device showcase view for all 10 built-in Default Phone App Scaffolds
/// and their 30 composable evolution pathways (`0 B` cloud egress, hardware Keychain AES-256-GCM vault).
public struct DefaultAppScaffoldsShowcaseView: View {
    @AppStorage(KaleidoGlobalThemePersistence.paletteDefaultsKey)
    private var globalThemePaletteRaw: String = SelfwareGlobalThemePalette.oledDark.rawValue

    private let requestedPosture: DefaultAppShowcaseReadinessPosture
    private let callerVerifiedWeightsLoaded: Bool
    private let callerComputeBackend: String?
    private let thermalThrottled: Bool
    private let onVoicePromptExternal: ((String) -> Void)?
    private let onClose: (() -> Void)?

    @State private var client: SelfwareCoreClient?
    @State private var scaffolds: [DefaultAppScaffoldSpec] = []
    @State private var currentIndex: Int = 0
    @State private var activeBundle: MicroAppBundle?
    @State private var activeRendered: RenderedAppState?
    @State private var activePathways: [String] = []
    @State private var appState: [String: String] = [:]
    @State private var statusBanner: String = "Initializing sovereign vault..."
    @State private var cloudEgressBytes: UInt64 = 0
    @State private var errorMessage: String?
    @State private var sandboxVerifiedWeightsLoaded: Bool = false
    @State private var sandboxComputeBackend: String?
    @State private var lastVoicePromptDispatch: DefaultAppShowcaseVoicePromptDispatch?

    public init(
        readinessPosture: DefaultAppShowcaseReadinessPosture = .sandboxPreview,
        hasVerifiedWeightsLoaded: Bool = false,
        computeBackend: String? = nil,
        thermalThrottled: Bool = false,
        onVoicePrompt: ((String) -> Void)? = nil,
        onClose: (() -> Void)? = nil
    ) {
        self.requestedPosture = readinessPosture
        self.callerVerifiedWeightsLoaded = hasVerifiedWeightsLoaded
        self.callerComputeBackend = computeBackend
        self.thermalThrottled = thermalThrottled
        self.onVoicePromptExternal = onVoicePrompt
        self.onClose = onClose
    }

    public init() {
        self.init(readinessPosture: .sandboxPreview)
    }

    /// Fail-closed posture resolver (`AGENTS.md` Rule 3): never claims `.neuralLiveVerified`
    /// unless verified local weights are present and thermal throttling is inactive.
    public static func resolveEffectivePosture(
        requested: DefaultAppShowcaseReadinessPosture,
        hasVerifiedWeights: Bool,
        thermalThrottled: Bool
    ) -> DefaultAppShowcaseReadinessPosture {
        if thermalThrottled {
            return requested == .offlineDeterministic ? .offlineDeterministic : .sandboxPreview
        }
        if hasVerifiedWeights && requested == .neuralLiveVerified {
            return .neuralLiveVerified
        }
        if requested == .neuralLiveVerified {
            return .sandboxPreview
        }
        return requested
    }

    private var hasVerifiedWeights: Bool {
        callerVerifiedWeightsLoaded || sandboxVerifiedWeightsLoaded
    }

    private var effectivePosture: DefaultAppShowcaseReadinessPosture {
        Self.resolveEffectivePosture(
            requested: requestedPosture,
            hasVerifiedWeights: hasVerifiedWeights,
            thermalThrottled: thermalThrottled
        )
    }

    private var effectiveComputeBackend: String? {
        guard effectivePosture == .neuralLiveVerified else { return nil }
        return callerComputeBackend ?? sandboxComputeBackend
    }

    private var resolvedGlobalTheme: SelfwareGlobalThemePalette {
        SelfwareGlobalThemePalette.parse(globalThemePaletteRaw)
    }

    private var currentSpec: DefaultAppScaffoldSpec? {
        guard currentIndex >= 0, currentIndex < scaffolds.count else { return nil }
        return scaffolds[currentIndex]
    }

    public var body: some View {
        VStack(spacing: 0) {
            // Compact real-device control strip with explicit accessibility identifiers for XCUITest
            VStack(spacing: 6) {
                HStack(spacing: 8) {
                    SelfwareBrandMarkView(size: 26)
                        .accessibilityIdentifier("showcase_brand_logo")
                    Text(currentSpec.map { "\($0.title)" } ?? "Default Apps Showcase")
                        .font(.subheadline.weight(.bold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .lineLimit(1)
                        .accessibilityIdentifier("showcase_app_title")
                    Spacer()
                    Text("\(scaffolds.isEmpty ? 0 : currentIndex + 1)/\(scaffolds.count) · v\(activeBundle?.version ?? 0)")
                        .font(.caption.monospaced().weight(.semibold))
                        .foregroundStyle(SelfwarePalette.chromeAccentInk)
                        .padding(.horizontal, 8)
                        .padding(.vertical, 3)
                        .background(SelfwarePalette.chromeAccent.opacity(0.14))
                        .clipShape(Capsule())
                        .accessibilityIdentifier("showcase_version_badge")

                    if let onClose {
                        Button {
                            onClose()
                        } label: {
                            Text("Done")
                                .font(.callout.weight(.semibold))
                                .foregroundStyle(SelfwarePalette.chromeAccentInk)
                                .padding(.horizontal, 10)
                                .frame(minWidth: 44, minHeight: 44)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("showcase_close_btn")
                        .accessibilityLabel("Close Default App Scaffolds Showcase")
                    }
                }

                HStack(spacing: 8) {
                    HonestStatusBadge(
                        effectivePosture.badgeLabel,
                        level: effectivePosture.badgeLevel
                    )
                    .accessibilityIdentifier("showcase_readiness_badge")

                    Spacer(minLength: 4)

                    Text("Cloud: \(cloudEgressBytes) B")
                        .font(.caption2.monospaced().weight(.semibold))
                        .foregroundStyle(SelfwarePalette.statusVerifiedInk)
                        .accessibilityIdentifier("showcase_egress_label")
                }

                HStack(spacing: 8) {
                    Text(statusBanner)
                        .font(.caption2.monospaced())
                        .foregroundStyle(SelfwarePalette.textSecondary)
                        .lineLimit(2)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("showcase_status_label")
                    Spacer(minLength: 0)
                }

                if let promptDispatch = lastVoicePromptDispatch {
                    HStack(spacing: 6) {
                        HonestStatusBadge(
                            "PROMPT #\(promptDispatch.sequence)",
                            level: promptDispatch.badgeLevel
                        )
                        Text(promptDispatch.statusSummary)
                            .font(.caption2.monospaced())
                            .foregroundStyle(SelfwarePalette.textPrimary)
                            .lineLimit(2)
                            .fixedSize(horizontal: false, vertical: true)
                        Spacer(minLength: 0)
                    }
                    .padding(.horizontal, 8)
                    .padding(.vertical, 5)
                    .background(SelfwarePalette.panelAlt)
                    .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                    .accessibilityElement(children: .combine)
                    .accessibilityIdentifier("showcase_voice_prompt_status")
                }

                HStack(spacing: 8) {
                    Button("Evolve All 3") {
                        evolveAllPathwaysForCurrent()
                    }
                    .buttonStyle(.borderedProminent)
                    .controlSize(.small)
                    .disabled(activePathways.count >= 3 || activeBundle == nil)
                    .accessibilityIdentifier("showcase_evolve_all_btn")

                    Button("Undo") {
                        rollbackCurrent()
                    }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                    .disabled((activeBundle?.version ?? 1) <= 1)
                    .accessibilityIdentifier("showcase_rollback_btn")

                    Spacer()

                    Button("Next App") {
                        advanceScaffold()
                    }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                    .disabled(scaffolds.isEmpty)
                    .accessibilityIdentifier("showcase_next_app_btn")
                }
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 10)
            .background(SelfwarePalette.panel)

            Divider().background(SelfwarePalette.hairline)

            if let err = errorMessage {
                Text("Error: \(err)")
                    .font(.caption.monospaced())
                    .foregroundStyle(SelfwarePalette.statusBlockedInk)
                    .padding()
                    .accessibilityIdentifier("showcase_error_label")
                Spacer()
            } else if let bundle = activeBundle {
                SubstrateRendererView(
                    bundle: bundle,
                    renderedState: activeRendered,
                    inferenceMode: effectivePosture.rendererInferenceMode,
                    computeBackend: effectiveComputeBackend,
                    thermalThrottled: thermalThrottled,
                    viewportOverride: nil,
                    appState: $appState,
                    onDispatchAction: { actionId, inputs, searchQuery, activeTab, widgetKind in
                        dispatchLiveAction(
                            appId: bundle.appId,
                            actionId: actionId,
                            inputs: inputs,
                            searchQuery: searchQuery,
                            activeTab: activeTab,
                            widgetKind: widgetKind
                        )
                    },
                    onVoicePrompt: { prompt in
                        dispatchHonestVoicePrompt(prompt)
                    },
                    onRollback: { _ in rollbackCurrent() }
                )
            } else {
                Spacer()
                ProgressView("Loading Sovereign Scaffolds...")
                Spacer()
            }
        }
        .background(resolvedGlobalTheme.shellCanvasColor.ignoresSafeArea())
        .preferredColorScheme(resolvedGlobalTheme.preferredColorScheme)
        .onReceive(NotificationCenter.default.publisher(for: KaleidoGlobalThemePersistence.didChangeNotification)) { _ in
            globalThemePaletteRaw = KaleidoGlobalThemePersistence.currentPalette().rawValue
        }
        .onAppear {
            bootstrapIfNeeded()
        }
    }

    private func bootstrapIfNeeded() {
        guard client == nil else { return }
        do {
            let fm = FileManager.default
            let docs = try fm.url(for: .documentDirectory, in: .userDomainMask, appropriateFor: nil, create: true)
            let runDir = docs.appendingPathComponent("default_apps_showcase_\(UUID().uuidString.prefix(8))", isDirectory: true)
            let modelsDir = runDir.appendingPathComponent("models", isDirectory: true)
            let vaultDir = runDir.appendingPathComponent("vault", isDirectory: true)
            try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
            try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)

            let keychain = SelfwareKeychainVaultKey(
                service: "design.selfware.substrate.showcase",
                account: "default-apps-showcase-key"
            )
            let rt = try SelfwareCoreClient(
                modelsDirectory: modelsDir,
                vaultDirectory: vaultDir,
                keychain: keychain,
                privacyMode: .sovereignDeviceOnly,
                maxContext: 4096,
                kvPrecision: .q8_0
            )
            if let modelReport = try? rt.loadModels(modelsDir: modelsDir) {
                self.sandboxVerifiedWeightsLoaded = modelReport.isNeuralLiveReady && modelReport.hasVerifiedBuilderWeights
                self.sandboxComputeBackend = modelReport.backend
            } else {
                self.sandboxVerifiedWeightsLoaded = false
                self.sandboxComputeBackend = nil
            }
            let catalog = try rt.listDefaultAppScaffolds()
            self.client = rt
            self.scaffolds = catalog.scaffolds
            self.cloudEgressBytes = catalog.cloudEgressBytes
            self.currentIndex = 0
            installCurrentScaffold(rt: rt)
        } catch {
            self.errorMessage = error.localizedDescription
        }
    }

    private func installCurrentScaffold(rt: SelfwareCoreClient? = nil) {
        guard let activeClient = rt ?? client, let spec = currentSpec else { return }
        do {
            let res = try activeClient.installDefaultAppScaffold(spec.scaffoldId, seedDemoData: true)
            self.activeBundle = res.bundle
            self.activeRendered = res.renderedState
            self.activePathways = res.activePathways
            self.appState = [:]
            self.cloudEgressBytes = res.cloudEgressBytes
            self.statusBanner = "v\(res.bundle.version) scaffold · \(spec.scaffoldId) · \(effectivePosture.rawValue)"
            self.errorMessage = nil
        } catch {
            self.errorMessage = error.localizedDescription
        }
    }

    private func evolveAllPathwaysForCurrent() {
        guard let activeClient = client, let spec = currentSpec else { return }
        do {
            for pw in spec.pathways where !activePathways.contains(pw.pathwayId) {
                let evolved = try activeClient.evolveDefaultAppPathway(
                    scaffoldId: spec.scaffoldId,
                    pathwayId: pw.pathwayId
                )
                self.activeBundle = evolved.bundle
                self.activeRendered = evolved.renderedState
                self.activePathways = evolved.activePathways
                self.cloudEgressBytes = evolved.cloudEgressBytes
            }
            self.statusBanner = "v\(activeBundle?.version ?? 4) evolved (\(activePathways.count) pathways) · \(spec.scaffoldId)"
            self.errorMessage = nil
        } catch {
            self.errorMessage = error.localizedDescription
        }
    }

    private func rollbackCurrent() {
        guard let activeClient = client, let spec = currentSpec else { return }
        do {
            let rolled = try activeClient.rollbackMicroApp(appId: spec.scaffoldId)
            self.activeBundle = rolled
            self.statusBanner = "Rolled back to v\(rolled.version) · \(spec.scaffoldId)"
            self.errorMessage = nil
        } catch {
            self.errorMessage = error.localizedDescription
        }
    }

    private func advanceScaffold() {
        guard !scaffolds.isEmpty else { return }
        currentIndex = (currentIndex + 1) % scaffolds.count
        installCurrentScaffold()
    }

    private func dispatchLiveAction(
        appId: String,
        actionId: String,
        inputs: [String: Any],
        searchQuery: String?,
        activeTab: String?,
        widgetKind: String?
    ) {
        guard let activeClient = client else { return }
        let liveVersion = activeRendered?.version ?? activeBundle?.version ?? 0
        guard liveVersion >= 1 else {
            self.statusBanner = "Guardrail: missing live micro-app version"
            return
        }
        do {
            let typedInputs = inputs.mapValues { JsonValue.fromAny($0) }
            let res = try activeClient.dispatchFencedWidgetAction(
                appId: appId,
                expectedVersion: liveVersion,
                opGeneration: activeClient.currentRuntimeOpGeneration,
                actionId: actionId,
                inputs: typedInputs,
                searchQuery: searchQuery,
                activeTab: activeTab,
                widgetKind: widgetKind
            )
            self.activeRendered = res.renderedState
            self.statusBanner = "Action '\(actionId)' ok · v\(res.renderedState.version)"
        } catch {
            self.statusBanner = "Guardrail: \(error.localizedDescription)"
        }
    }

    private func dispatchHonestVoicePrompt(_ rawPrompt: String) {
        let trimmed = rawPrompt.trimmingCharacters(in: .whitespacesAndNewlines)
        let nextSeq = (lastVoicePromptDispatch?.sequence ?? 0) + 1
        let activeMode = effectivePosture.rendererInferenceMode

        guard !trimmed.isEmpty else {
            let summary = "Ignored empty voice prompt (no dispatch executed)."
            lastVoicePromptDispatch = DefaultAppShowcaseVoicePromptDispatch(
                sequence: nextSeq,
                prompt: "",
                statusSummary: summary,
                badgeLevel: .partial,
                inferenceMode: activeMode
            )
            statusBanner = summary
            return
        }

        if let onVoicePromptExternal {
            onVoicePromptExternal(trimmed)
            let summary: String
            let level: HonestStatusBadge.Level
            if effectivePosture == .neuralLiveVerified {
                summary = "Forwarded prompt \"\(trimmed)\" to verified local voice engine (0 B cloud)."
                level = .verified
            } else {
                summary = "Forwarded prompt \"\(trimmed)\" to local deterministic router (no verified GGUF weights loaded)."
                level = .partial
            }
            lastVoicePromptDispatch = DefaultAppShowcaseVoicePromptDispatch(
                sequence: nextSeq,
                prompt: trimmed,
                statusSummary: summary,
                badgeLevel: level,
                inferenceMode: activeMode
            )
            statusBanner = summary
            return
        }

        if let activeClient = client {
            do {
                let result = try activeClient.voiceCommand(
                    transcript: trimmed,
                    activeAppId: activeBundle?.appId
                )
                if let updatedBundle = result.bundle {
                    self.activeBundle = updatedBundle
                    self.activeRendered = updatedBundle.renderedState
                }
                let reportedLive = (result.inferenceMode == .neuralLive) && hasVerifiedWeights && !thermalThrottled
                let effectiveMode: InferenceMode = reportedLive ? .neuralLive : .offlineDeterministic
                let modeTag = reportedLive ? "Neural Live" : "Deterministic Sandbox (no verified GGUF weights)"
                let summary = "Dispatched \"\(trimmed)\" via \(modeTag) · 0 B cloud."
                lastVoicePromptDispatch = DefaultAppShowcaseVoicePromptDispatch(
                    sequence: nextSeq,
                    prompt: trimmed,
                    statusSummary: summary,
                    badgeLevel: reportedLive ? .verified : .partial,
                    inferenceMode: effectiveMode
                )
                statusBanner = summary
                return
            } catch {
                let summary = "Sandbox preview recorded \"\(trimmed)\" (local voice unavailable: \(error.localizedDescription))."
                lastVoicePromptDispatch = DefaultAppShowcaseVoicePromptDispatch(
                    sequence: nextSeq,
                    prompt: trimmed,
                    statusSummary: summary,
                    badgeLevel: .partial,
                    inferenceMode: .offlineDeterministic
                )
                statusBanner = summary
                return
            }
        }

        let summary = "Sandbox preview recorded \"\(trimmed)\" (vault initializing · no verified local weights)."
        lastVoicePromptDispatch = DefaultAppShowcaseVoicePromptDispatch(
            sequence: nextSeq,
            prompt: trimmed,
            statusSummary: summary,
            badgeLevel: .partial,
            inferenceMode: .offlineDeterministic
        )
        statusBanner = summary
    }
}
