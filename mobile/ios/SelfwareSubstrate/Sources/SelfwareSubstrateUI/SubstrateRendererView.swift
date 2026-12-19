import Foundation
import SelfwareCoreBridge
import SwiftUI

/// Cleanly formats numeric values with optional model-emitted units across sliders, metrics,
/// progress bars, number steppers, and charts, suppressing sentinel units (`"none"`, `"null"`,
/// `"n/a"`, `"unitless"`) and adding clean spacing for words/ranges (`"7 1-10"`, `"500 mg"`).
public enum SelfwareUnitFormatter {
    private static let suppressedUnits: Set<String> = ["none", "null", "n/a", "unitless"]
    private static let prefixCurrencies: Set<String> = ["$", "€", "£"]
    private static let compactPrefixes: Set<Character> = ["%", "°", "/", "×"]

    /// Returns a trimmed displayable unit string, or `nil` when empty or a sentinel placeholder.
    public static func cleanUnit(_ unit: String?) -> String? {
        guard let raw = unit else { return nil }
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, !suppressedUnits.contains(trimmed.lowercased()) else {
            return nil
        }
        return trimmed
    }

    /// Returns `true` when `unit` is a standalone leading currency symbol (`$`, `€`, `£`).
    public static func isPrefixCurrency(_ unit: String?) -> Bool {
        guard let cleaned = cleanUnit(unit) else { return false }
        return prefixCurrencies.contains(cleaned)
    }

    /// Formats a numeric value string together with an optional unit string.
    public static func format(value: String, unit: String?) -> String {
        let trimmedValue = value.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let cleaned = cleanUnit(unit) else {
            return trimmedValue
        }
        if prefixCurrencies.contains(cleaned) {
            if trimmedValue.hasPrefix(cleaned) {
                return trimmedValue
            }
            if trimmedValue.hasPrefix("-") {
                return "-\(cleaned)\(trimmedValue.dropFirst())"
            }
            return "\(cleaned)\(trimmedValue)"
        }
        if let first = cleaned.first {
            let isCompactX = (first == "x" || first == "X")
                && (cleaned.count == 1 || !cleaned[cleaned.index(after: cleaned.startIndex)].isLetter)
            if compactPrefixes.contains(first) || isCompactX {
                return "\(trimmedValue)\(cleaned)"
            }
        }
        return "\(trimmedValue) \(cleaned)"
    }
}

/// Typed action dispatch callback invoked by all interactive native controls inside `SubstrateRendererView`.
public typealias SubstrateActionDispatcher = (
    _ actionId: String,
    _ inputs: [String: Any],
    _ searchQuery: String?,
    _ activeTab: String?,
    _ widgetKind: String?
) -> Void

/// Quad-fenced async widget action completion token (`P0 #2` & `P1 #8`).
/// Separates client-monotonic `clientOperationId` (`1, 2, 3...` for optimistic UI snapshot ordering)
/// from authoritative `coreOpGeneration` (`client.currentRuntimeOpGeneration` bumped on cancel/rollback/edit).
public struct WidgetActionFenceToken: Equatable, Hashable, Sendable, Codable {
    public let opGeneration: UInt64
    public let clientOperationId: UInt64
    public let coreOpGeneration: UInt64
    public let appId: String
    public let expectedVersion: UInt64

    public init(opGeneration: UInt64, appId: String, expectedVersion: UInt64) {
        self.opGeneration = opGeneration
        self.clientOperationId = opGeneration
        self.coreOpGeneration = opGeneration
        self.appId = appId
        self.expectedVersion = expectedVersion
    }

    public init(
        clientOperationId: UInt64,
        coreOpGeneration: UInt64,
        appId: String,
        expectedVersion: UInt64
    ) {
        self.opGeneration = coreOpGeneration
        self.clientOperationId = clientOperationId
        self.coreOpGeneration = coreOpGeneration
        self.appId = appId
        self.expectedVersion = expectedVersion
    }
}

/// Captured pre-mutation widget state snapshot enabling deterministic rollback when an async
/// `sw_mobile_dispatch_action` call fails or trips an SWL guardrail (`P1 #8`).
public struct OptimisticWidgetStateSnapshot: Equatable, Sendable {
    public let fence: WidgetActionFenceToken
    public let actionId: String
    public let previousAppState: [String: String]
    public let previousSearchQueries: [String: String]
    public let previousActiveTabOverrides: [String: String]
    public let previousCheckedOverrides: [String: Bool]

    public init(
        fence: WidgetActionFenceToken,
        actionId: String,
        previousAppState: [String: String],
        previousSearchQueries: [String: String] = [:],
        previousActiveTabOverrides: [String: String] = [:],
        previousCheckedOverrides: [String: Bool] = [:]
    ) {
        self.fence = fence
        self.actionId = actionId
        self.previousAppState = previousAppState
        self.previousSearchQueries = previousSearchQueries
        self.previousActiveTabOverrides = previousActiveTabOverrides
        self.previousCheckedOverrides = previousCheckedOverrides
    }
}

/// Fenced async widget action coordinator separating `clientOperationId` (`1, 2, 3...` optimistic sequence)
/// from authoritative `coreOpGeneration` (`client.currentRuntimeOpGeneration`) (`P0 #2` & `P1 #8`).
@MainActor
public final class FencedWidgetActionCoordinator: ObservableObject {
    @Published public private(set) var clientOperationId: UInt64 = 0
    @Published public private(set) var coreOpGeneration: UInt64
    @Published public private(set) var activeAppId: String
    @Published public private(set) var activeVersion: UInt64
    @Published public private(set) var lastRollbackReason: String? = nil

    public var currentGeneration: UInt64 {
        clientOperationId
    }

    private var snapshotsByClientOperationId: [UInt64: OptimisticWidgetStateSnapshot] = [:]

    public init(appId: String = "", version: UInt64, coreOpGeneration: UInt64 = 1) {
        self.activeAppId = appId
        self.activeVersion = version
        self.coreOpGeneration = max(1, coreOpGeneration)
    }

    public var pendingSnapshotCount: Int {
        snapshotsByClientOperationId.count
    }

    public func syncCoreOpGeneration(_ generation: UInt64) {
        let resolved = max(1, generation)
        if coreOpGeneration != resolved {
            coreOpGeneration = resolved
            snapshotsByClientOperationId.removeAll()
        }
    }

    public func syncActiveBundle(appId: String, version: UInt64, coreOpGeneration: UInt64? = nil) {
        if let coreOpGeneration {
            syncCoreOpGeneration(coreOpGeneration)
        }
        if activeAppId != appId || activeVersion != version {
            clientOperationId &+= 1
            activeAppId = appId
            activeVersion = version
            snapshotsByClientOperationId.removeAll()
        }
    }

    public func beginOptimisticAction(
        actionId: String,
        appState: inout [String: String],
        optimisticPatch: [String: String] = [:],
        searchQueries: [String: String] = [:],
        activeTabOverrides: [String: String] = [:],
        checkedOverrides: [String: Bool] = [:]
    ) -> WidgetActionFenceToken {
        clientOperationId &+= 1
        let fence = WidgetActionFenceToken(
            clientOperationId: clientOperationId,
            coreOpGeneration: coreOpGeneration,
            appId: activeAppId,
            expectedVersion: activeVersion
        )
        snapshotsByClientOperationId[fence.clientOperationId] = OptimisticWidgetStateSnapshot(
            fence: fence,
            actionId: actionId,
            previousAppState: appState,
            previousSearchQueries: searchQueries,
            previousActiveTabOverrides: activeTabOverrides,
            previousCheckedOverrides: checkedOverrides
        )
        for (k, v) in optimisticPatch {
            appState[k] = v
        }
        return fence
    }

    public func isFenceCurrent(_ fence: WidgetActionFenceToken) -> Bool {
        fence.clientOperationId == clientOperationId
            && fence.coreOpGeneration == coreOpGeneration
            && fence.appId == activeAppId
            && fence.expectedVersion == activeVersion
    }

    @discardableResult
    public func commitAsyncCompletion(
        fence: WidgetActionFenceToken,
        committedState: [String: String]? = nil,
        nextVersion: UInt64? = nil,
        appState: inout [String: String]
    ) -> Bool {
        guard isFenceCurrent(fence) else {
            return false
        }
        snapshotsByClientOperationId.removeValue(forKey: fence.clientOperationId)
        if let committedState {
            appState = committedState
        }
        activeVersion = nextVersion ?? (activeVersion &+ 1)
        lastRollbackReason = nil
        return true
    }

    @discardableResult
    public func rollbackFailedAction(
        fence: WidgetActionFenceToken,
        reason: String,
        appState: inout [String: String],
        searchQueries: inout [String: String],
        activeTabOverrides: inout [String: String],
        checkedOverrides: inout [String: Bool]
    ) -> Bool {
        guard let snapshot = snapshotsByClientOperationId.removeValue(forKey: fence.clientOperationId) else {
            return false
        }
        guard fence.clientOperationId == clientOperationId
            && fence.appId == activeAppId
            && fence.expectedVersion == activeVersion
        else {
            return false
        }
        appState = snapshot.previousAppState
        searchQueries = snapshot.previousSearchQueries
        activeTabOverrides = snapshot.previousActiveTabOverrides
        checkedOverrides = snapshot.previousCheckedOverrides
        lastRollbackReason = reason
        SelfwareHaptics.milestoneGuardrail()
        return true
    }

    @discardableResult
    public func rollbackFailedAction(
        fence: WidgetActionFenceToken,
        reason: String,
        appState: inout [String: String]
    ) -> Bool {
        var sq: [String: String] = [:]
        var tabs: [String: String] = [:]
        var checks: [String: Bool] = [:]
        return rollbackFailedAction(
            fence: fence,
            reason: reason,
            appState: &appState,
            searchQueries: &sq,
            activeTabOverrides: &tabs,
            checkedOverrides: &checks
        )
    }

    @discardableResult
    public func executeFencedAsyncAction(
        actionId: String,
        optimisticPatch: [String: String] = [:],
        appState: Binding<[String: String]>,
        operation: @escaping (WidgetActionFenceToken) async throws -> (committedState: [String: String]?, nextVersion: UInt64?)
    ) async -> Bool {
        var current = appState.wrappedValue
        let fence = beginOptimisticAction(
            actionId: actionId,
            appState: &current,
            optimisticPatch: optimisticPatch
        )
        appState.wrappedValue = current

        do {
            let outcome = try await operation(fence)
            var postState = appState.wrappedValue
            let committed = commitAsyncCompletion(
                fence: fence,
                committedState: outcome.committedState,
                nextVersion: outcome.nextVersion,
                appState: &postState
            )
            if committed {
                appState.wrappedValue = postState
            }
            return committed
        } catch {
            var postState = appState.wrappedValue
            let rolledBack = rollbackFailedAction(
                fence: fence,
                reason: error.localizedDescription,
                appState: &postState
            )
            if rolledBack {
                appState.wrappedValue = postState
            }
            return false
        }
    }
}

/// Progressive "Liquid Substrate" spring-bloom entrance modifier (`opacity 0 -> 1`, `scale 0.95 -> 1.0`,
/// `offsetY 10pt -> 0`, staggered with delay strictly capped `<= 280 ms`).
private struct LiquidMaterializeModifier: ViewModifier {
    let materializationKey: String
    let siblingIndex: Int
    let thermalThrottled: Bool

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var appeared: Bool = false

    private var calmMode: Bool {
        reduceMotion || thermalThrottled
    }

    func body(content: Content) -> some View {
        let isVisible = calmMode || appeared
        let initialScale = LiquidSubstrateMotion.entranceInitialScale(
            reduceMotion: reduceMotion,
            thermalThrottled: thermalThrottled
        )
        let initialOffset = LiquidSubstrateMotion.entranceOffsetY(
            reduceMotion: reduceMotion,
            thermalThrottled: thermalThrottled
        )
        content
            .opacity(isVisible ? 1.0 : 0.0)
            .scaleEffect(isVisible ? 1.0 : initialScale, anchor: .center)
            .offset(y: isVisible ? 0.0 : initialOffset)
            .onAppear {
                triggerBloom()
            }
            .onChangeCompat(of: materializationKey) { _ in
                if calmMode {
                    appeared = true
                } else {
                    appeared = false
                    triggerBloom()
                }
            }
    }

    private func triggerBloom() {
        if calmMode {
            appeared = true
            return
        }
        let delaySec = LiquidSubstrateMotion.staggerDelaySeconds(
            index: siblingIndex,
            reduceMotion: reduceMotion,
            thermalThrottled: thermalThrottled
        )
        withAnimation(.spring(response: 0.36, dampingFraction: 0.84).delay(delaySec)) {
            appeared = true
        }
    }
}

private extension View {
    func liquidMaterialize(key: String, index: Int, thermalThrottled: Bool) -> some View {
        modifier(
            LiquidMaterializeModifier(
                materializationKey: key,
                siblingIndex: index,
                thermalThrottled: thermalThrottled
            )
        )
    }
}

/// Encrypted `RECORDS` pill with a crisp 550 ms emerald SWMV lock-shimmer border ripple
/// whenever an encrypted vault write increments `totalRecords`.
private struct VaultSealRecordsBadge: View {
    let totalRecords: Int
    let thermalThrottled: Bool

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.colorScheme) private var colorScheme
    @State private var lastSeenCount: Int = 0
    @State private var sealShimmerActive: Bool = false
    @State private var shimmerSweep: CGFloat = -1.0
    @State private var clearTask: Task<Void, Never>?

    private var calmMode: Bool {
        reduceMotion || thermalThrottled
    }

    var body: some View {
        let tintColor = sealShimmerActive ? SelfwarePalette.statusVerified : SelfwarePalette.statusInfo
        let inkColor = sealShimmerActive ? SelfwarePalette.statusVerifiedInk : SelfwarePalette.chromeAccentInk
        let backgroundOpacity = colorScheme == .dark
            ? (sealShimmerActive ? 0.22 : 0.14)
            : (sealShimmerActive ? 0.10 : 0.06)
        HStack(spacing: 5) {
            if sealShimmerActive {
                Image(systemName: "lock.fill")
                    .font(.caption2.weight(.bold))
                    .foregroundStyle(SelfwarePalette.statusVerifiedInk)
            }
            Text("\(totalRecords) RECORDS")
                .font(SelfwareTypography.monoBadge)
                .monospacedDigit()
                .foregroundStyle(inkColor)
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 5)
        .background(tintColor.opacity(backgroundOpacity))
        .overlay(
            RoundedRectangle(cornerRadius: 8)
                .strokeBorder(
                    sealShimmerActive && !calmMode
                        ? AnyShapeStyle(
                            LinearGradient(
                                colors: [
                                    SelfwarePalette.statusVerified.opacity(0.35),
                                    SelfwarePalette.statusVerified,
                                    Color.white.opacity(0.9),
                                    SelfwarePalette.statusVerified,
                                    SelfwarePalette.statusVerified.opacity(0.35),
                                ],
                                startPoint: UnitPoint(x: shimmerSweep, y: 0.0),
                                endPoint: UnitPoint(x: shimmerSweep + 1.0, y: 1.0)
                            )
                        )
                        : AnyShapeStyle(tintColor.opacity(sealShimmerActive ? 0.92 : 0.45)),
                    lineWidth: sealShimmerActive ? 1.6 : 1.0
                )
        )
        .clipShape(RoundedRectangle(cornerRadius: 8))
        .shadow(
            color: sealShimmerActive ? SelfwarePalette.statusVerified.opacity(0.45) : .clear,
            radius: sealShimmerActive ? 6 : 0
        )
        .accessibilityElement(children: .combine)
        .accessibilityLabel("Encrypted vault records: \(totalRecords)")
        .accessibilityIdentifier("sw.vaultSealRecordsBadge")
        .onAppear {
            lastSeenCount = totalRecords
        }
        .onChangeCompat(of: totalRecords) { newValue in
            let baseline = lastSeenCount
            lastSeenCount = newValue
            if newValue > baseline {
                triggerVaultSealShimmer()
            }
        }
        .onDisappear {
            clearTask?.cancel()
            clearTask = nil
        }
    }

    private func triggerVaultSealShimmer() {
        clearTask?.cancel()
        sealShimmerActive = true
        let durationMs = LiquidSubstrateMotion.vaultSealShimmerDurationMs
        if !calmMode {
            shimmerSweep = -1.0
            withAnimation(.easeInOut(duration: Double(durationMs) / 1000.0)) {
                shimmerSweep = 1.6
            }
        }
        clearTask = Task { @MainActor in
            try? await Task.sleep(for: .milliseconds(durationMs))
            guard !Task.isCancelled else { return }
            withAnimation(.easeOut(duration: 0.18)) {
                sealShimmerActive = false
            }
        }
    }
}

/// Compact, non-intrusive `<100 µs` encoder-only JEPA next-step suggestion chips bar.
/// Displays measured latency (`JEPA · <N>µs · 0 tok`) when `report.suggestions` is non-empty.
public struct JepaNextStepChipsBar: View {
    public let report: JepaPredictionReport
    public let accentColor: Color
    public let onSelectSuggestion: (JepaNextStepSuggestion) -> Void

    public init(
        report: JepaPredictionReport,
        accentColor: Color = SelfwarePalette.phiAmber,
        onSelectSuggestion: @escaping (JepaNextStepSuggestion) -> Void
    ) {
        self.report = report
        self.accentColor = accentColor
        self.onSelectSuggestion = onSelectSuggestion
    }

    public static func formatLatencyBadge(_ report: JepaPredictionReport) -> String {
        "JEPA · \(report.encoderLatencyUs)µs · \(report.generatedTokens) tok"
    }

    public var body: some View {
        if !report.suggestions.isEmpty {
            let badgeText = Self.formatLatencyBadge(report)
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 8) {
                    Text(badgeText)
                        .font(SelfwareTypography.monoBadge)
                        .monospacedDigit()
                        .foregroundStyle(SelfwarePalette.statusVerifiedInk)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 6)
                        .background(SelfwarePalette.statusVerified.opacity(0.14))
                        .overlay(
                            Capsule()
                                .strokeBorder(SelfwarePalette.statusVerified.opacity(0.45), lineWidth: 1)
                        )
                        .clipShape(Capsule())
                        .accessibilityLabel("JEPA next-step predictor latency: \(badgeText)")
                        .accessibilityIdentifier("sw.jepaLatencyBadge")

                    ForEach(report.suggestions) { suggestion in
                        Button {
                            SelfwareHaptics.tap()
                            onSelectSuggestion(suggestion)
                        } label: {
                            Text(suggestion.chipLabel)
                                .font(SelfwareTypography.monoBadge)
                                .foregroundStyle(SelfwarePalette.textPrimary)
                                .lineLimit(1)
                                .padding(.horizontal, 14)
                                .frame(minHeight: SelfwareMetrics.minTouchTarget)
                                .background(SelfwarePalette.panelAlt)
                                .overlay(
                                    Capsule()
                                        .strokeBorder(accentColor.opacity(0.45), lineWidth: 1)
                                )
                                .clipShape(Capsule())
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("JEPA suggestion: \(suggestion.chipLabel)")
                        .accessibilityIdentifier("sw.jepaChip.\(suggestion.id)")
                    }
                }
                .padding(.horizontal, 2)
            }
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("sw.jepaNextStepChipsBar")
        }
    }
}

/// Native 120 Hz declarative SwiftUI renderer for versioned `MicroAppBundle` trees.
/// Renders all 28 `UiNodeKind` primitives directly with SwiftUI + Metal (no WebView or dynamic JS/JIT)
/// and binds every interactive control to `sw_mobile_dispatch_action` + dynamic `accentHex` morphing.
public struct SubstrateRendererView: View {
    public let bundle: MicroAppBundle
    public let renderedState: RenderedAppState?
    public let inferenceMode: InferenceMode
    public let computeBackend: String?
    public let thermalThrottled: Bool
    public let viewportOverride: ViewportMetrics?
    @Binding public var appState: [String: String]
    public let onDispatchAction: SubstrateActionDispatcher
    public let onVoicePrompt: (String) -> Void
    public let onRollback: (String) -> Void
    public let onCustomize: (() -> Void)?
    public let fencedCoordinator: FencedWidgetActionCoordinator?
    public let jepaReport: JepaPredictionReport?
    public let onJepaSuggestionSelected: ((JepaNextStepSuggestion) -> Void)?
    public let optimisticRollbackToken: UInt64

    @Environment(\.colorScheme) private var colorScheme
    @State private var searchQueries: [String: String] = [:]
    @State private var activeTabOverrides: [String: String] = [:]
    @StateObject private var internalFenceCoordinator: FencedWidgetActionCoordinator

    public static func normalizeKanbanColumns(_ rawColumns: [String]) -> [String] {
        let normalized = Array(
            rawColumns
                .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
                .filter { !$0.isEmpty }
                .prefix(8)
        )
        return normalized.isEmpty ? ["To Do", "In Progress", "Done"] : normalized
    }

    public init(
        bundle: MicroAppBundle,
        renderedState: RenderedAppState? = nil,
        inferenceMode: InferenceMode = .offlineDeterministic,
        computeBackend: String? = nil,
        thermalThrottled: Bool = false,
        viewportOverride: ViewportMetrics? = nil,
        appState: Binding<[String: String]>,
        fencedCoordinator: FencedWidgetActionCoordinator? = nil,
        onDispatchAction: @escaping SubstrateActionDispatcher,
        onVoicePrompt: @escaping (String) -> Void,
        onRollback: @escaping (String) -> Void,
        onCustomize: (() -> Void)? = nil,
        jepaReport: JepaPredictionReport? = nil,
        onJepaSuggestionSelected: ((JepaNextStepSuggestion) -> Void)? = nil,
        optimisticRollbackToken: UInt64 = 0
    ) {
        let resolvedRendered = renderedState ?? bundle.renderedState
        self.bundle = bundle
        self.renderedState = resolvedRendered
        self.inferenceMode = inferenceMode
        self.computeBackend = computeBackend
        self.thermalThrottled = thermalThrottled
        self.viewportOverride = viewportOverride
        self._appState = appState
        self.fencedCoordinator = fencedCoordinator
        self.onDispatchAction = onDispatchAction
        self.onVoicePrompt = onVoicePrompt
        self.onRollback = onRollback
        self.onCustomize = onCustomize
        self.jepaReport = jepaReport
        self.onJepaSuggestionSelected = onJepaSuggestionSelected
        self.optimisticRollbackToken = optimisticRollbackToken
        let initialFenceVersion = UInt64(max(1, resolvedRendered?.version ?? bundle.version))
        self._internalFenceCoordinator = StateObject(
            wrappedValue: FencedWidgetActionCoordinator(
                appId: bundle.appId,
                version: initialFenceVersion
            )
        )
    }

    /// Backward-compatible initializer bridging `(String, [String: String]) -> Void` handlers.
    public init(
        bundle: MicroAppBundle,
        appState: Binding<[String: String]>,
        onAction: @escaping (String, [String: String]) -> Void,
        onVoicePrompt: @escaping (String) -> Void,
        onRollback: @escaping (String) -> Void
    ) {
        self.init(
            bundle: bundle,
            renderedState: bundle.renderedState,
            inferenceMode: .offlineDeterministic,
            thermalThrottled: false,
            viewportOverride: nil,
            appState: appState,
            onDispatchAction: { actionId, inputs, _, _, _ in
                let stringInputs = inputs.mapValues { JsonValue.fromAny($0).stringValue }
                onAction(actionId, stringInputs)
            },
            onVoicePrompt: onVoicePrompt,
            onRollback: onRollback
        )
    }

    private var effectiveRenderedState: RenderedAppState? {
        renderedState ?? bundle.renderedState
    }

    private var effectiveAccentHex: String? {
        effectiveRenderedState?.accentHex ?? bundle.accentHex
    }

    private var dynamicAccentColor: Color {
        Color.fromHexOrCobalt(effectiveAccentHex)
    }

    private var dynamicAccentInkColor: Color {
        SubstrateAppCoordinator.accessibleAccentInkHex(
            forAccentHex: effectiveAccentHex,
            colorScheme: colorScheme
        ).swiftUIColor
    }

    private var bundleVersionKey: String {
        "\(bundle.appId)-v\(bundle.version)"
    }

    private var bundleSearchFilterFields: [String: [String]] {
        var map: [String: [String]] = [:]
        func walk(_ node: UiNode, depth: Int) {
            guard depth < 24 else { return }
            if node.kind == .searchBar, !node.filterFields.isEmpty {
                let targetKey = node.collection ?? node.stateKey ?? "*"
                map[targetKey] = node.filterFields
            }
            for child in node.children {
                walk(child, depth: depth + 1)
            }
            for tab in node.tabs {
                walk(tab.content, depth: depth + 1)
            }
        }
        walk(bundle.ui, depth: 0)
        return map
    }

    private var inferenceBadgeLabel: String {
        guard inferenceMode == .neuralLive else {
            return "OFFLINE DETERMINISTIC"
        }
        let cleaned = computeBackend?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if cleaned.isEmpty || cleaned.lowercased() == "null" {
            return "NEURAL LIVE"
        }
        if cleaned.lowercased().contains("metal") {
            return "NEURAL LIVE (METAL)"
        }
        return "NEURAL LIVE (\(cleaned.uppercased()))"
    }

    public var body: some View {
        GeometryReader { geo in
            let activeViewport = viewportOverride ?? ResponsiveLayoutResolver.fullScreenViewportMetrics(
                safeAreaSize: geo.size,
                safeAreaInsets: geo.safeAreaInsets
            )
            let templateSpec = ResponsiveLayoutResolver.resolveTemplateSpec(
                template: effectiveRenderedState?.layoutTemplate ?? bundle.layoutTemplate,
                viewport: activeViewport
            )
            let contentWidth = max(120.0, activeViewport.safeContentWidth() - 32.0)

            ScrollView {
                TemplateReadableContainer(spec: templateSpec) {
                    VStack(alignment: .leading, spacing: CGFloat(templateSpec?.spacing ?? 14.0)) {
                        headerBanner
                        if let jepaReport, !jepaReport.suggestions.isEmpty, let onJepaSuggestionSelected {
                            JepaNextStepChipsBar(
                                report: jepaReport,
                                accentColor: dynamicAccentColor,
                                onSelectSuggestion: onJepaSuggestionSelected
                            )
                        }
                        if let split = ResponsiveLayoutResolver.splitMasterDetailChildren(
                            root: bundle.ui,
                            spec: templateSpec
                        ) {
                            let splitSpacing = CGFloat(templateSpec?.spacing ?? 16.0)
                            let usableWidth = max(240.0, CGFloat(contentWidth) - splitSpacing)
                            let masterWidth = max(160.0, usableWidth * CGFloat(split.ratio))
                            HStack(alignment: .top, spacing: splitSpacing) {
                                VStack(alignment: .leading, spacing: 12) {
                                    ForEach(Array(split.master.enumerated()), id: \.offset) { idx, child in
                                        UiNodeView(
                                            node: child,
                                            depth: 1,
                                            siblingIndex: idx,
                                            bundleVersionKey: bundleVersionKey,
                                            thermalThrottled: thermalThrottled,
                                            accentColor: dynamicAccentColor,
                                            renderedState: effectiveRenderedState,
                                            templateSpec: templateSpec,
                                            optimisticRollbackToken: optimisticRollbackToken,
                                            appState: $appState,
                                            searchQueries: $searchQueries,
                                            activeTabOverrides: $activeTabOverrides,
                                            onDispatchAction: onDispatchAction,
                                            onVoicePrompt: onVoicePrompt
                                        )
                                        .withBundleAccentHex(effectiveAccentHex)
                                        .withSearchFilterFields(bundleSearchFilterFields)
                                    }
                                }
                                .frame(width: masterWidth, alignment: .topLeading)

                                VStack(alignment: .leading, spacing: 12) {
                                    ForEach(Array(split.detail.enumerated()), id: \.offset) { idx, child in
                                        UiNodeView(
                                            node: child,
                                            depth: 1,
                                            siblingIndex: split.master.count + idx,
                                            bundleVersionKey: bundleVersionKey,
                                            thermalThrottled: thermalThrottled,
                                            accentColor: dynamicAccentColor,
                                            renderedState: effectiveRenderedState,
                                            templateSpec: templateSpec,
                                            optimisticRollbackToken: optimisticRollbackToken,
                                            appState: $appState,
                                            searchQueries: $searchQueries,
                                            activeTabOverrides: $activeTabOverrides,
                                            onDispatchAction: onDispatchAction,
                                            onVoicePrompt: onVoicePrompt
                                        )
                                        .withBundleAccentHex(effectiveAccentHex)
                                        .withSearchFilterFields(bundleSearchFilterFields)
                                    }
                                }
                                .frame(maxWidth: .infinity, alignment: .topLeading)
                            }
                        } else {
                            UiNodeView(
                                node: bundle.ui,
                                depth: 0,
                                siblingIndex: 0,
                                bundleVersionKey: bundleVersionKey,
                                thermalThrottled: thermalThrottled,
                                accentColor: dynamicAccentColor,
                                renderedState: effectiveRenderedState,
                                templateSpec: templateSpec,
                                optimisticRollbackToken: optimisticRollbackToken,
                                appState: $appState,
                                searchQueries: $searchQueries,
                                activeTabOverrides: $activeTabOverrides,
                                onDispatchAction: onDispatchAction,
                                onVoicePrompt: onVoicePrompt
                            )
                            .withBundleAccentHex(effectiveAccentHex)
                            .withSearchFilterFields(bundleSearchFilterFields)
                        }
                    }
                }
                .padding(.horizontal, 16)
                .padding(.top, 12)
                .padding(.bottom, 24)
            }
            .environment(\.substrateViewportMetrics, activeViewport)
        }
        .background(SelfwarePalette.canvas.ignoresSafeArea())
        .tint(dynamicAccentColor)
        .environment(\.openURL, OpenURLAction { _ in .discarded })
        .onAppear {
            let activeFence = fencedCoordinator ?? internalFenceCoordinator
            activeFence.syncActiveBundle(
                appId: bundle.appId,
                version: UInt64(max(1, effectiveRenderedState?.version ?? bundle.version))
            )
        }
        .onChangeCompat(of: bundleVersionKey) { _ in
            let activeFence = fencedCoordinator ?? internalFenceCoordinator
            activeFence.syncActiveBundle(
                appId: bundle.appId,
                version: UInt64(max(1, effectiveRenderedState?.version ?? bundle.version))
            )
        }
    }

    private var headerBanner: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Circle()
                    .fill(dynamicAccentColor)
                    .frame(width: 9, height: 9)
                Text(bundle.name)
                    .font(SelfwareTypography.cardTitle)
                    .foregroundStyle(SelfwarePalette.textPrimary)
                Spacer()
                HonestStatusBadge("v\(bundle.version)", level: .info)
            }
            if !bundle.summary.isEmpty {
                Text(bundle.summary)
                    .font(SelfwareTypography.bodySecondary)
                    .foregroundStyle(SelfwarePalette.textSecondary)
            }
            HStack(spacing: 8) {
                HonestStatusBadge(
                    inferenceBadgeLabel,
                    level: inferenceMode == .neuralLive ? .verified : .partial
                )
                if let totalRecords = effectiveRenderedState?.recordCounts.values.reduce(0, +), totalRecords > 0 {
                    VaultSealRecordsBadge(totalRecords: totalRecords, thermalThrottled: thermalThrottled)
                }
                Spacer(minLength: 4)
                if let onCustomize {
                    Button {
                        onCustomize()
                    } label: {
                        HStack(spacing: 4) {
                            Image(systemName: "slider.horizontal.3")
                            Text("Customize")
                        }
                        .font(.caption.monospaced().weight(.semibold))
                        .foregroundStyle(dynamicAccentInkColor)
                        .padding(.horizontal, 8)
                        .padding(.vertical, 4)
                        .frame(minHeight: SelfwareMetrics.minTouchTarget - 8)
                        .background(dynamicAccentColor.opacity(0.12))
                        .clipShape(Capsule())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Customize \(bundle.name)")
                    .accessibilityIdentifier("renderer_customize_button")
                }
                if bundle.canRollback {
                    Button {
                        SelfwareHaptics.tap()
                        onRollback(bundle.appId)
                    } label: {
                        HStack(spacing: 6) {
                            Image(systemName: "arrow.uturn.backward")
                            Text("Undo v\(bundle.previousVersions.last ?? max(1, bundle.version - 1))")
                        }
                        .font(SelfwareTypography.monoBadge)
                        .foregroundStyle(dynamicAccentInkColor)
                        .padding(.horizontal, 10)
                        .frame(minHeight: SelfwareMetrics.minTouchTarget)
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Rollback \(bundle.name) to previous version")
                    .accessibilityIdentifier("sw.header.rollback")
                }
            }
        }
        .selfwareCard(
            background: SelfwarePalette.panel,
            borderColor: SelfwarePalette.hairline
        )
    }
}

/// Recursive renderer for a single `UiNode` covering all 28 native widget kinds
/// (bounded to depth 24 for stack safety).
public struct UiNodeView: View {
    public static let maxRenderDepth = 24

    public let node: UiNode
    public let depth: Int
    public let siblingIndex: Int
    public let bundleVersionKey: String
    public let thermalThrottled: Bool
    public let accentColor: Color
    public let renderedState: RenderedAppState?
    public let templateSpec: LayoutTemplateSpec?
    public let optimisticRollbackToken: UInt64
    @Binding public var appState: [String: String]
    @Binding public var searchQueries: [String: String]
    @Binding public var activeTabOverrides: [String: String]
    public let onDispatchAction: SubstrateActionDispatcher
    public let onVoicePrompt: (String) -> Void

    @Environment(\.substrateViewportMetrics) private var viewportMetrics
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.self) private var environment
    private var bundleAccentHex: String? = nil
    private var searchFilterFields: [String: [String]] = [:]

    public init(
        node: UiNode,
        depth: Int = 0,
        siblingIndex: Int = 0,
        bundleVersionKey: String = "",
        thermalThrottled: Bool = false,
        accentColor: Color = SelfwarePalette.chromeAccent,
        renderedState: RenderedAppState? = nil,
        templateSpec: LayoutTemplateSpec? = nil,
        optimisticRollbackToken: UInt64 = 0,
        appState: Binding<[String: String]>,
        searchQueries: Binding<[String: String]> = .constant([:]),
        activeTabOverrides: Binding<[String: String]> = .constant([:]),
        onDispatchAction: @escaping SubstrateActionDispatcher,
        onVoicePrompt: @escaping (String) -> Void
    ) {
        self.node = node
        self.depth = depth
        self.siblingIndex = siblingIndex
        self.bundleVersionKey = bundleVersionKey
        self.thermalThrottled = thermalThrottled
        self.accentColor = accentColor
        self.renderedState = renderedState
        self.templateSpec = templateSpec
        self.optimisticRollbackToken = optimisticRollbackToken
        self._appState = appState
        self._searchQueries = searchQueries
        self._activeTabOverrides = activeTabOverrides
        self.onDispatchAction = onDispatchAction
        self.onVoicePrompt = onVoicePrompt
    }

    private var nodeMaterializationKey: String {
        "\(bundleVersionKey)::\(node.id)"
    }

    private var widgetAccessibilityId: String {
        "sw.\(node.kind.rawValue).\(node.id)"
    }

    public var body: some View {
        if depth > Self.maxRenderDepth {
            HonestStatusBadge("MAX TREE DEPTH EXCEEDED", level: .blocked)
        } else {
            renderKind
        }
    }

    @ViewBuilder
    private var renderKind: some View {
        switch node.kind {
        case .vStack:
            VStack(alignment: .leading, spacing: CGFloat(node.spacing ?? 12)) {
                ForEach(Array(node.children.enumerated()), id: \.offset) { idx, child in
                    childView(child, siblingIndex: idx)
                        .liquidMaterialize(
                            key: "\(bundleVersionKey)::\(child.id)",
                            index: idx,
                            thermalThrottled: thermalThrottled
                        )
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier(widgetAccessibilityId)

        case .hStack:
            if ResponsiveLayoutResolver.shouldWrapHStack(node, viewport: viewportMetrics) {
                VStack(alignment: .leading, spacing: CGFloat(node.spacing ?? 10)) {
                    ForEach(Array(node.children.enumerated()), id: \.offset) { idx, child in
                        childView(child, siblingIndex: idx)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityElement(children: .contain)
                .accessibilityIdentifier(widgetAccessibilityId)
            } else {
                HStack(alignment: .top, spacing: CGFloat(node.spacing ?? 10)) {
                    ForEach(Array(node.children.enumerated()), id: \.offset) { idx, child in
                        childView(child, siblingIndex: idx)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityElement(children: .contain)
                .accessibilityIdentifier(widgetAccessibilityId)
            }

        case .grid:
            ResponsiveGridContainer(
                node: node,
                viewport: viewportMetrics,
                templateSpec: templateSpec
            ) { idx, child in
                childView(child, siblingIndex: idx)
                    .liquidMaterialize(
                        key: "\(bundleVersionKey)::\(child.id)",
                        index: idx,
                        thermalThrottled: thermalThrottled
                    )
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier(widgetAccessibilityId)

        case .card:
            VStack(alignment: .leading, spacing: 10) {
                if let title = node.title, !title.isEmpty {
                    Text(title)
                        .font(.headline)
                        .foregroundStyle(SelfwarePalette.textPrimary)
                }
                if let bodyText = node.text, !bodyText.isEmpty {
                    Text(bodyText)
                        .font(.subheadline)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                }
                ForEach(Array(node.children.enumerated()), id: \.offset) { idx, child in
                    childView(child, siblingIndex: idx)
                }
            }
            .padding(14)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(SelfwarePalette.panel)
            .overlay(
                RoundedRectangle(cornerRadius: 12)
                    .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
            )
            .clipShape(RoundedRectangle(cornerRadius: 12))
            .liquidMaterialize(
                key: nodeMaterializationKey,
                index: siblingIndex,
                thermalThrottled: thermalThrottled
            )
            .accessibilityElement(children: .contain)
            .accessibilityLabel(node.title ?? "Card")
            .accessibilityIdentifier(widgetAccessibilityId)

        case .text:
            Text(node.text ?? node.title ?? "")
                .font(resolvedTextFont(node.style))
                .foregroundStyle(resolvedTextColor(node.style))
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityLabel(node.text ?? node.title ?? "")
                .accessibilityIdentifier(widgetAccessibilityId)

        case .markdown:
            markdownView(node.text ?? "")
                .accessibilityIdentifier(widgetAccessibilityId)

        case .metric:
            metricView
                .accessibilityIdentifier(widgetAccessibilityId)

        case .lineChart:
            SubstrateLineChartView(
                title: node.title,
                unit: node.unit,
                points: resolvedChartPoints(maxCount: node.maxPoints),
                accentColor: accentColor,
                accentInkColor: accentInkColor
            )
            .accessibilityIdentifier(widgetAccessibilityId)

        case .list:
            listView
                .accessibilityIdentifier(widgetAccessibilityId)

        case .table:
            tableView
                .accessibilityIdentifier(widgetAccessibilityId)

        case .form:
            formView
                .accessibilityIdentifier(widgetAccessibilityId)

        case .textInput:
            textInputView

        case .toggle:
            toggleView

        case .button:
            buttonView

        case .timer:
            SubstrateTimerView(
                nodeId: node.id,
                title: node.title ?? "Timer",
                initialSeconds: max(1, node.durationSeconds ?? 60),
                actionId: node.action,
                accentColor: prominentButtonTint,
                prominentForegroundColor: prominentButtonForeground,
                accentInkColor: borderedButtonInkColor,
                onSaveSession: { actionId, elapsedSeconds, completed in
                    dispatchWithContext(
                        actionId: actionId,
                        inputs: [
                            "duration_seconds": elapsedSeconds,
                            "elapsed_seconds": elapsedSeconds,
                            "completed": completed,
                        ]
                    )
                }
            )
            .accessibilityIdentifier(widgetAccessibilityId)

        case .voicePromptButton:
            voicePromptButtonView

        case .tabGroup:
            tabGroupView
                .accessibilityIdentifier(widgetAccessibilityId)

        case .slider:
            sliderView

        case .progressBar:
            progressBarView
                .accessibilityIdentifier(widgetAccessibilityId)

        case .barChart:
            SubstrateBarChartView(
                title: node.title,
                unit: node.unit,
                points: resolvedChartPoints(maxCount: node.maxBars ?? 14),
                accentColor: resolvedNodeAccent,
                accentInkColor: resolvedNodeAccentInk
            )
            .accessibilityIdentifier(widgetAccessibilityId)

        case .checklist:
            SubstrateChecklistView(
                nodeId: node.id,
                title: node.title,
                records: filteredCollectionRecords(for: node.collection ?? node.stateKey),
                fallbackItems: node.items,
                labelField: node.labelField ?? "label",
                checkedField: node.checkedField ?? "checked",
                canQuickAdd: !(node.addActionId ?? "").isEmpty,
                accentColor: accentColor,
                accentInkColor: accentInkColor,
                optimisticRollbackToken: optimisticRollbackToken,
                onToggle: { itemId, nextChecked in
                    let actionId = node.toggleActionId ?? node.action ?? "toggle_item"
                    let checkedKey = node.checkedField ?? "checked"
                    dispatchWithContext(
                        actionId: actionId,
                        inputs: [
                            "id": itemId,
                            "item_id": itemId,
                            "record_id": itemId,
                            "key_field": "id",
                            "field": checkedKey,
                            "checked": nextChecked,
                            checkedKey: nextChecked,
                        ],
                        widgetKindOverride: "Checklist"
                    )
                },
                onAdd: { text in
                    guard let actionId = node.addActionId, !actionId.isEmpty else { return }
                    let labelKey = node.labelField ?? "label"
                    let checkedKey = node.checkedField ?? "checked"
                    dispatchWithContext(
                        actionId: actionId,
                        inputs: [
                            "field": labelKey,
                            "checked": false,
                            labelKey: text,
                            checkedKey: false,
                        ],
                        widgetKindOverride: "Checklist"
                    )
                }
            )
            .accessibilityIdentifier(widgetAccessibilityId)

        case .numberInput:
            numberInputView

        case .segmentedControl:
            segmentedControlView

        case .datePicker:
            datePickerView

        case .searchBar:
            searchBarView

        case .suggestionChips:
            suggestionChipsView

        case .kanbanBoard:
            kanbanBoardView

        case .flashcardDeck:
            flashcardDeckView
        }
    }

    private func childView(_ child: UiNode, siblingIndex: Int = 0) -> UiNodeView {
        UiNodeView(
            node: child,
            depth: depth + 1,
            siblingIndex: siblingIndex,
            bundleVersionKey: bundleVersionKey,
            thermalThrottled: thermalThrottled,
            accentColor: accentColor,
            renderedState: renderedState,
            templateSpec: templateSpec,
            optimisticRollbackToken: optimisticRollbackToken,
            appState: $appState,
            searchQueries: $searchQueries,
            activeTabOverrides: $activeTabOverrides,
            onDispatchAction: onDispatchAction,
            onVoicePrompt: onVoicePrompt
        )
        .withBundleAccentHex(bundleAccentHex)
        .withSearchFilterFields(searchFilterFields)
    }

    internal func withBundleAccentHex(_ hex: String?) -> UiNodeView {
        var copy = self
        copy.bundleAccentHex = hex
        return copy
    }

    internal func withSearchFilterFields(_ map: [String: [String]]) -> UiNodeView {
        var copy = self
        copy.searchFilterFields = map
        return copy
    }

    private func resolvedTextFont(_ style: String?) -> Font {
        switch style?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "headline", "title":
            return .headline
        case "caption", "footnote":
            return .caption
        default:
            return .body
        }
    }

    private func resolvedTextColor(_ style: String?) -> Color {
        switch style?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "caption", "footnote":
            return SelfwarePalette.textSecondary
        default:
            return SelfwarePalette.textPrimary
        }
    }

    private var resolvedAccentHexString: String? {
        if let hex = node.accentHex, !hex.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return hex
        }
        return bundleAccentHex ?? renderedState?.accentHex
    }

    private func parsedAccentHex(_ hex: String?) -> HexColor? {
        guard let raw = hex, !raw.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            return nil
        }
        let sentinel = HexColor(red: -1, green: -1, blue: -1, hex: "")
        let candidate = HexColor.parse(raw, fallback: sentinel)
        return candidate.hex.isEmpty ? nil : candidate
    }

    private var accentInkColor: Color {
        let resolvedHex = bundleAccentHex ?? renderedState?.accentHex
        return SubstrateAppCoordinator.accessibleAccentInkHex(
            forAccentHex: resolvedHex,
            colorScheme: colorScheme
        ).swiftUIColor
    }

    private var prominentButtonTintHex: HexColor {
        if let parsed = parsedAccentHex(resolvedAccentHexString) {
            return parsed
        }
        return colorScheme == .dark
            ? SelfwarePalette.darkChromeAccentHex
            : SelfwarePalette.lightChromeAccentInkHex
    }

    private var prominentButtonTint: Color {
        if parsedAccentHex(resolvedAccentHexString) != nil {
            return resolvedNodeAccent
        }
        return SelfwarePalette.chromeAccentInk
    }

    private var prominentButtonForeground: Color {
        let bg = prominentButtonTintHex
        let white = HexColor(red: 1.0, green: 1.0, blue: 1.0, hex: "#FFFFFF")
        let darkInk = HexColor(red: 0.059, green: 0.090, blue: 0.165, hex: "#0F172A")
        let whiteRatio = SubstrateAppCoordinator.wcagContrastRatio(white, bg)
        let darkRatio = SubstrateAppCoordinator.wcagContrastRatio(darkInk, bg)
        if max(whiteRatio, darkRatio) >= 4.5 {
            return (whiteRatio >= darkRatio ? white : darkInk).swiftUIColor
        }
        return Color.black
    }

    private func blendHex(_ fg: HexColor, over bg: HexColor, alpha: Double) -> HexColor {
        HexColor(
            red: alpha * fg.red + (1.0 - alpha) * bg.red,
            green: alpha * fg.green + (1.0 - alpha) * bg.green,
            blue: alpha * fg.blue + (1.0 - alpha) * bg.blue,
            hex: "#BLEND"
        )
    }

    private var voicePromptIconInkColor: Color {
        let base = parsedAccentHex(bundleAccentHex ?? renderedState?.accentHex)
            ?? (colorScheme == .dark ? SelfwarePalette.darkChromeAccentHex : SelfwarePalette.lightChromeAccentInkHex)
        let worstSurface = colorScheme == .dark ? SelfwarePalette.darkPanelAltHex : SelfwarePalette.lightPanelAltHex
        let worstBg = blendHex(base, over: worstSurface, alpha: 0.10)
        let minRatio = 4.6

        if colorScheme == .dark {
            if base.hex == SelfwarePalette.darkChromeAccentHex.hex || base.hex == SelfwarePalette.lightChromeAccentHex.hex {
                let candidate = SelfwarePalette.darkChromeAccentHex
                if SubstrateAppCoordinator.wcagContrastRatio(candidate, worstBg) >= minRatio {
                    return candidate.swiftUIColor
                }
            }
            if SubstrateAppCoordinator.wcagContrastRatio(base, worstBg) >= minRatio {
                return base.swiftUIColor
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
                if SubstrateAppCoordinator.wcagContrastRatio(candidate, worstBg) >= minRatio {
                    hi = mid
                } else {
                    lo = mid
                }
            }
            return Color(
                red: base.red + (1.0 - base.red) * hi,
                green: base.green + (1.0 - base.green) * hi,
                blue: base.blue + (1.0 - base.blue) * hi
            )
        } else {
            if base.hex == SelfwarePalette.lightChromeAccentHex.hex || base.hex == SelfwarePalette.darkChromeAccentHex.hex {
                let candidate = SelfwarePalette.lightChromeAccentInkHex
                if SubstrateAppCoordinator.wcagContrastRatio(candidate, worstBg) >= minRatio {
                    return candidate.swiftUIColor
                }
            }
            if SubstrateAppCoordinator.wcagContrastRatio(base, worstBg) >= minRatio {
                return base.swiftUIColor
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
                if SubstrateAppCoordinator.wcagContrastRatio(candidate, worstBg) >= minRatio {
                    lo = mid
                } else {
                    hi = mid
                }
            }
            return Color(red: base.red * lo, green: base.green * lo, blue: base.blue * lo)
        }
    }

    private var borderedButtonInkColor: Color {
        let resolvedHex = bundleAccentHex ?? renderedState?.accentHex
        let base = SubstrateAppCoordinator.accessibleAccentInkHex(
            forAccentHex: resolvedHex,
            colorScheme: colorScheme
        )
        let panelBg = colorScheme == .dark ? SelfwarePalette.darkPanelHex : SelfwarePalette.lightPanelHex
        let minRatio = 4.6
        if SubstrateAppCoordinator.wcagContrastRatio(base, blendHex(base, over: panelBg, alpha: 0.15)) >= minRatio {
            return base.swiftUIColor
        }
        var lo = 0.0
        var hi = 1.0
        if colorScheme == .dark {
            for _ in 0..<24 {
                let mid = 0.5 * (lo + hi)
                let candidate = HexColor(
                    red: base.red + (1.0 - base.red) * mid,
                    green: base.green + (1.0 - base.green) * mid,
                    blue: base.blue + (1.0 - base.blue) * mid,
                    hex: base.hex
                )
                if SubstrateAppCoordinator.wcagContrastRatio(candidate, blendHex(candidate, over: panelBg, alpha: 0.15)) >= minRatio {
                    hi = mid
                } else {
                    lo = mid
                }
            }
            return Color(
                red: base.red + (1.0 - base.red) * hi,
                green: base.green + (1.0 - base.green) * hi,
                blue: base.blue + (1.0 - base.blue) * hi
            )
        } else {
            for _ in 0..<24 {
                let mid = 0.5 * (lo + hi)
                let candidate = HexColor(
                    red: base.red * mid,
                    green: base.green * mid,
                    blue: base.blue * mid,
                    hex: base.hex
                )
                if SubstrateAppCoordinator.wcagContrastRatio(candidate, blendHex(candidate, over: panelBg, alpha: 0.15)) >= minRatio {
                    lo = mid
                } else {
                    hi = mid
                }
            }
            return Color(red: base.red * lo, green: base.green * lo, blue: base.blue * lo)
        }
    }

    private var resolvedNodeAccent: Color {
        if let hex = node.accentHex, !hex.isEmpty {
            return Color.fromHexOrCobalt(hex)
        }
        return accentColor
    }

    private var resolvedNodeAccentInk: Color {
        if let hex = node.accentHex, !hex.isEmpty {
            return SubstrateAppCoordinator.accessibleAccentInkHex(
                forAccentHex: hex,
                colorScheme: colorScheme
            ).swiftUIColor
        }
        return accentInkColor
    }

    private func dispatchWithContext(
        actionId: String,
        inputs: [String: Any],
        searchQueryOverride: String? = nil,
        activeTabOverride: String? = nil,
        widgetKindOverride: String? = nil
    ) {
        let currentQuery = searchQueryOverride ?? searchQueries.values.first(where: { !$0.isEmpty })
        let currentTab = activeTabOverride ?? activeTabOverrides.values.first ?? renderedState?.activeTabId
        let resolvedWidgetKind = widgetKindOverride ?? node.kind.rawValue
        var enrichedInputs = inputs
        if enrichedInputs["widget_kind"] == nil {
            enrichedInputs["widget_kind"] = resolvedWidgetKind
        }
        onDispatchAction(actionId, enrichedInputs, currentQuery, currentTab, resolvedWidgetKind)
    }

    // MARK: - Live State & Collection Helpers

    private func typedInputsFromAppState() -> [String: Any] {
        var result: [String: Any] = [:]
        for (key, rawValue) in appState {
            let trimmed = rawValue.trimmingCharacters(in: .whitespacesAndNewlines)
            if trimmed.lowercased() == "true" {
                result[key] = true
            } else if trimmed.lowercased() == "false" {
                result[key] = false
            } else if let intVal = Int(trimmed) {
                result[key] = intVal
            } else if let dblVal = Double(trimmed) {
                result[key] = dblVal
            } else {
                result[key] = rawValue
            }
        }
        return result
    }

    private func filteredCollectionRecords(for collectionKey: String?) -> [[String: JsonValue]] {
        guard let key = collectionKey, !key.isEmpty,
              let records = renderedState?.collections[key]
        else {
            return []
        }
        let query = (searchQueries[key] ?? searchQueries["*"] ?? "")
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        guard !query.isEmpty else { return records }
        let fields = searchFilterFields[key] ?? searchFilterFields["*"] ?? node.filterFields
        return records.filter { record in
            if !fields.isEmpty {
                return fields.contains { field in
                    record[field]?.stringValue.lowercased().contains(query) == true
                }
            }
            return record.values.contains { $0.stringValue.lowercased().contains(query) }
        }
    }

    private func firstStringValue(in rec: [String: JsonValue], keys: [String]) -> String? {
        for key in keys {
            if let value = rec[key]?.stringValue {
                return value
            }
        }
        return nil
    }

    private func firstDoubleValue(in rec: [String: JsonValue], keys: [String]) -> Double? {
        for key in keys {
            if let value = rec[key]?.doubleValue {
                return value
            }
        }
        return nil
    }

    private func resolvedChartPoints(maxCount: Int?) -> [UiChartPoint] {
        if !node.points.isEmpty {
            if let limit = maxCount, limit > 0, node.points.count > limit {
                return Array(node.points.suffix(limit))
            }
            return node.points
        }
        let records = filteredCollectionRecords(for: node.collection ?? node.stateKey)
        guard !records.isEmpty else { return [] }
        let xKey = node.xField ?? "label"
        let yKey = node.yField ?? "value"
        let labelKeys = [xKey, "date", "day", "time", "title"]
        let valueKeys = [yKey, "value", "severity", "amount", "count", "ml"]
        var mapped: [UiChartPoint] = []
        mapped.reserveCapacity(records.count)
        for (idx, rec) in records.enumerated() {
            guard let yVal = firstDoubleValue(in: rec, keys: valueKeys) else {
                continue
            }
            let label = firstStringValue(in: rec, keys: labelKeys) ?? "#\(idx + 1)"
            let id = rec["id"]?.stringValue ?? "\(label)-\(idx)"
            mapped.append(UiChartPoint(id: id, label: label, value: yVal))
        }
        if let limit = maxCount, limit > 0, mapped.count > limit {
            return Array(mapped.suffix(limit))
        }
        return mapped
    }

    private func resolvedListItems() -> [UiListItem] {
        let records = filteredCollectionRecords(for: node.collection ?? node.stateKey)
        if !records.isEmpty {
            let titleKeys = ["title", "label", "name", "trigger", "category", "notes"]
            let excludedKeys: Set<String> = ["id", "title", "label", "name", "badge"]
            var items: [UiListItem] = []
            items.reserveCapacity(records.count)
            for (idx, rec) in records.enumerated() {
                let id = rec["id"]?.stringValue ?? "\(node.id)-rec-\(idx)"
                let title = firstStringValue(in: rec, keys: titleKeys) ?? "Entry \(idx + 1)"
                let badge: String?
                if let explicit = rec["badge"]?.stringValue {
                    badge = explicit
                } else if let severity = rec["severity"]?.stringValue {
                    badge = "\(severity)/10"
                } else if let amount = rec["amount"]?.stringValue {
                    badge = "$\(amount)"
                } else {
                    badge = rec["status"]?.stringValue
                }
                let sortedKeys = rec.keys.filter { !excludedKeys.contains($0) }.sorted()
                var subtitleParts: [String] = []
                for key in sortedKeys.prefix(3) {
                    if let val = rec[key]?.stringValue {
                        subtitleParts.append("\(key): \(val)")
                    }
                }
                let subtitle = subtitleParts.isEmpty ? nil : subtitleParts.joined(separator: " · ")
                items.append(UiListItem(id: id, title: title, subtitle: subtitle, badge: badge))
            }
            return items
        }
        let query = (searchQueries[node.collection ?? node.stateKey ?? ""] ?? "")
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased()
        guard !query.isEmpty else { return node.items }
        return node.items.filter { item in
            item.title.lowercased().contains(query)
                || (item.subtitle?.lowercased().contains(query) ?? false)
                || (item.badge?.lowercased().contains(query) ?? false)
        }
    }

    private func resolvedTableRows() -> [[String]] {
        let records = filteredCollectionRecords(for: node.collection ?? node.stateKey)
        if !records.isEmpty {
            let keys = !node.columnKeys.isEmpty
                ? node.columnKeys
                : (records.first?.keys.sorted() ?? [])
            return records.map { rec in
                keys.map { key in
                    rec[key]?.stringValue ?? rec[key.lowercased()]?.stringValue ?? "—"
                }
            }
        }
        return node.rows
    }

    // MARK: - Individual Native Widget Renderers

    public static func sanitizedMarkdownAttributedString(_ source: String) -> AttributedString {
        var attributed = (try? AttributedString(
            markdown: source,
            options: AttributedString.MarkdownParsingOptions(
                interpretedSyntax: .inlineOnlyPreservingWhitespace
            )
        )) ?? AttributedString(source)

        let linkRanges = attributed.runs.compactMap { run in
            run.link != nil ? run.range : nil
        }
        for range in linkRanges {
            attributed[range].link = nil
        }
        return attributed
    }

    private func markdownView(_ source: String) -> some View {
        let attributed = Self.sanitizedMarkdownAttributedString(source)

        return Text(attributed)
            .font(.body)
            .foregroundStyle(SelfwarePalette.textPrimary)
            .tint(accentInkColor)
            .environment(\.openURL, OpenURLAction { _ in .discarded })
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityLabel(source)
    }

    private var metricView: some View {
        let resolvedValue: String = {
            if let key = node.valueKey {
                if let live = renderedState?.metrics[key], !live.isEmpty { return live }
                if let stateVal = renderedState?.stateValues[key]?.stringValue, !stateVal.isEmpty { return stateVal }
                if let local = appState[key], !local.isEmpty { return local }
            }
            return node.value ?? "—"
        }()

        let resolvedTrend: String? = {
            if let tk = node.trendKey, !tk.isEmpty {
                if let live = renderedState?.metrics[tk], !live.isEmpty { return live }
                if let stateVal = renderedState?.stateValues[tk]?.stringValue, !stateVal.isEmpty { return stateVal }
                if let local = appState[tk], !local.isEmpty { return local }
            }
            if let inline = node.delta, !inline.isEmpty {
                return renderedState?.metrics[inline] ?? inline
            }
            return nil
        }()

        let cleanUnit = SelfwareUnitFormatter.cleanUnit(node.unit)
        let formattedAccessibilityValue: String = {
            let base = SelfwareUnitFormatter.format(value: resolvedValue, unit: cleanUnit)
            if let trend = resolvedTrend {
                return "\(base) \(trend)"
            }
            return base
        }()

        return VStack(alignment: .leading, spacing: 4) {
            if let title = node.title {
                Text(title.uppercased())
                    .font(.caption.monospaced())
                    .foregroundStyle(SelfwarePalette.textMuted)
            }
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                if let cleanUnit,
                   SelfwareUnitFormatter.isPrefixCurrency(cleanUnit),
                   resolvedValue != "—",
                   !resolvedValue.hasPrefix(cleanUnit)
                {
                    Text(SelfwareUnitFormatter.format(value: resolvedValue, unit: cleanUnit))
                        .font(.title2.monospaced().weight(.bold))
                        .monospacedDigit()
                        .foregroundStyle(SelfwarePalette.textPrimary)
                } else {
                    Text(resolvedValue)
                        .font(.title2.monospaced().weight(.bold))
                        .monospacedDigit()
                        .foregroundStyle(SelfwarePalette.textPrimary)
                    if let cleanUnit {
                        Text(cleanUnit)
                            .font(.caption.monospaced())
                            .foregroundStyle(accentInkColor)
                    }
                }
            }
            if let resolvedDelta = resolvedTrend {
                Text(resolvedDelta)
                    .font(.caption.monospaced())
                    .foregroundStyle(
                        resolvedDelta.hasPrefix("-") ? SelfwarePalette.statusBlockedInk : SelfwarePalette.statusVerifiedInk
                    )
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(SelfwarePalette.panelAlt)
        .overlay(
            RoundedRectangle(cornerRadius: 10)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 10))
        .accessibilityElement(children: .combine)
        .accessibilityLabel(node.title ?? "Metric")
        .accessibilityValue(formattedAccessibilityValue)
    }

    private var listView: some View {
        let items = resolvedListItems()
        return VStack(alignment: .leading, spacing: 8) {
            if let title = node.title, !title.isEmpty {
                HStack {
                    Text(title)
                        .font(.headline)
                        .foregroundStyle(SelfwarePalette.textPrimary)
                    Spacer()
                    Text("\(items.count)")
                        .font(.caption.monospaced())
                        .foregroundStyle(SelfwarePalette.textMuted)
                }
            }
            if items.isEmpty {
                Text("No items yet.")
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .padding(12)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(SelfwarePalette.panel)
                    .clipShape(RoundedRectangle(cornerRadius: 10))
            } else {
                VStack(spacing: 0) {
                    ForEach(Array(items.enumerated()), id: \.offset) { idx, item in
                        HStack(alignment: .center, spacing: 10) {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(item.title)
                                    .font(.body)
                                    .foregroundStyle(SelfwarePalette.textPrimary)
                                if let subtitle = item.subtitle, !subtitle.isEmpty {
                                    Text(subtitle)
                                        .font(.caption)
                                        .foregroundStyle(SelfwarePalette.textSecondary)
                                }
                            }
                            Spacer()
                            if let badge = item.badge, !badge.isEmpty {
                                HonestStatusBadge(badge, level: .info)
                            }
                        }
                        .padding(.vertical, 10)
                        .padding(.horizontal, 12)
                        .accessibilityElement(children: .combine)
                        if idx < items.count - 1 {
                            Divider().background(SelfwarePalette.hairline)
                        }
                    }
                }
                .background(SelfwarePalette.panel)
                .overlay(
                    RoundedRectangle(cornerRadius: 10)
                        .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
                )
                .clipShape(RoundedRectangle(cornerRadius: 10))
            }
        }
        .accessibilityElement(children: .contain)
    }

    private var tableView: some View {
        let rows = resolvedTableRows()
        return VStack(alignment: .leading, spacing: 8) {
            if let title = node.title, !title.isEmpty {
                Text(title)
                    .font(.headline)
                    .foregroundStyle(SelfwarePalette.textPrimary)
            }
            ScrollView(.horizontal, showsIndicators: true) {
                Grid(alignment: .leading, horizontalSpacing: 16, verticalSpacing: 8) {
                    if !node.columns.isEmpty {
                        GridRow {
                            ForEach(Array(node.columns.enumerated()), id: \.offset) { _, col in
                                Text(col.uppercased())
                                    .font(.caption.monospaced().weight(.semibold))
                                    .foregroundStyle(SelfwarePalette.textSecondary)
                            }
                        }
                        .padding(.bottom, 4)
                        Divider().background(SelfwarePalette.hairline)
                    }
                    ForEach(Array(rows.enumerated()), id: \.offset) { _, row in
                        GridRow {
                            ForEach(Array(row.enumerated()), id: \.offset) { _, cell in
                                Text(cell)
                                    .font(.callout.monospaced())
                                    .monospacedDigit()
                                    .foregroundStyle(SelfwarePalette.textPrimary)
                            }
                        }
                    }
                }
                .padding(12)
            }
            .background(SelfwarePalette.panel)
            .overlay(
                RoundedRectangle(cornerRadius: 10)
                    .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
            )
            .clipShape(RoundedRectangle(cornerRadius: 10))
        }
        .liquidMaterialize(
            key: nodeMaterializationKey,
            index: siblingIndex,
            thermalThrottled: thermalThrottled
        )
        .accessibilityElement(children: .contain)
        .accessibilityLabel(node.title ?? "Data Table")
    }

    private var formView: some View {
        VStack(alignment: .leading, spacing: 12) {
            if let title = node.title, !title.isEmpty {
                Text(title)
                    .font(.headline)
                    .foregroundStyle(SelfwarePalette.textPrimary)
            }
            ForEach(Array(node.children.enumerated()), id: \.offset) { idx, child in
                childView(child, siblingIndex: idx)
            }
            if let action = node.action, !action.isEmpty {
                Button {
                    SelfwareHaptics.tap()
                    dispatchWithContext(actionId: action, inputs: typedInputsFromAppState())
                } label: {
                    Text(node.text ?? "Submit")
                        .font(.callout.weight(.semibold))
                        .foregroundStyle(prominentButtonForeground)
                        .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget - 8)
                }
                .selfwareProminentButton(tint: prominentButtonTint)
                .accessibilityLabel(node.text ?? "Submit form")
                .accessibilityIdentifier("sw.form.submit.\(node.id)")
            }
        }
        .padding(14)
        .background(SelfwarePalette.panel)
        .overlay(
            RoundedRectangle(cornerRadius: 12)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 12))
        .liquidMaterialize(
            key: nodeMaterializationKey,
            index: siblingIndex,
            thermalThrottled: thermalThrottled
        )
        .accessibilityElement(children: .contain)
    }

    private var textInputView: some View {
        let key = node.stateKey ?? node.id
        let binding = Binding<String>(
            get: { appState[key] ?? renderedState?.stateValues[key]?.stringValue ?? node.value ?? "" },
            set: { appState[key] = $0 }
        )
        return VStack(alignment: .leading, spacing: 6) {
            if let title = node.title, !title.isEmpty {
                Text(title)
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textSecondary)
            }
            if node.multiline == true {
                TextField(node.placeholder ?? "Enter value", text: binding, axis: .vertical)
                    .lineLimit(3...6)
                    .textFieldStyle(.roundedBorder)
                    .font(.body)
                    .accessibilityLabel(node.title ?? node.placeholder ?? "Text Input")
                    .accessibilityIdentifier(widgetAccessibilityId)
            } else {
                TextField(node.placeholder ?? "Enter value", text: binding)
                    .textFieldStyle(.roundedBorder)
                    .font(.body)
                    .accessibilityLabel(node.title ?? node.placeholder ?? "Text Input")
                    .accessibilityIdentifier(widgetAccessibilityId)
            }
        }
    }

    private var toggleView: some View {
        let key = node.stateKey ?? node.id
        let binding = Binding<Bool>(
            get: {
                let raw = (appState[key] ?? renderedState?.stateValues[key]?.stringValue ?? node.value ?? "false").lowercased()
                return raw == "true" || raw == "1" || raw == "yes"
            },
            set: { newValue in
                appState[key] = newValue ? "true" : "false"
                if let action = node.action, !action.isEmpty {
                    var payload = typedInputsFromAppState()
                    payload["field"] = key
                    payload["checked"] = newValue
                    payload["value"] = newValue
                    payload[key] = newValue
                    dispatchWithContext(
                        actionId: action,
                        inputs: payload,
                        widgetKindOverride: "Toggle"
                    )
                }
            }
        )
        return Toggle(isOn: binding) {
            Text(node.title ?? node.text ?? "Toggle")
                .font(.body)
                .foregroundStyle(SelfwarePalette.textPrimary)
        }
        .tint(accentColor)
        .padding(10)
        .frame(minHeight: SelfwareMetrics.minTouchTarget)
        .background(SelfwarePalette.panelAlt)
        .clipShape(RoundedRectangle(cornerRadius: 8))
        .accessibilityLabel(node.title ?? "Toggle")
        .accessibilityIdentifier(widgetAccessibilityId)
    }

    @ViewBuilder
    private var buttonView: some View {
        let styleKind = node.style?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? "primary"
        let actionBtn = Button {
            SelfwareHaptics.tap()
            dispatchWithContext(actionId: node.action ?? node.id, inputs: typedInputsFromAppState())
        } label: {
            Text(node.title ?? node.text ?? "Run Action")
                .font(SelfwareTypography.body.weight(.semibold))
                .foregroundStyle(
                    styleKind == "secondary"
                        ? borderedButtonInkColor
                        : (styleKind == "destructive" ? Color.white : prominentButtonForeground)
                )
                .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
        }
        .accessibilityLabel(node.title ?? node.text ?? "Action Button")
        .accessibilityIdentifier(widgetAccessibilityId)

        switch styleKind {
        case "secondary":
            actionBtn
                .buttonStyle(.bordered)
                .tint(borderedButtonInkColor)
        case "destructive":
            actionBtn
                .selfwareProminentButton(tint: SelfwarePalette.statusBlocked)
        default:
            actionBtn
                .selfwareProminentButton(tint: prominentButtonTint)
        }
    }

    private var voicePromptButtonView: some View {
        let prompt = node.prompt ?? node.text ?? node.title ?? "Modify this micro-app"
        return Button {
            SelfwareHaptics.tap()
            if let actionId = node.action, !actionId.isEmpty {
                appState["voice_target_action_id"] = actionId
            }
            onVoicePrompt(prompt)
        } label: {
            HStack(spacing: 10) {
                Image(systemName: "waveform.circle.fill")
                    .font(.title3)
                    .foregroundStyle(voicePromptIconInkColor)
                VStack(alignment: .leading, spacing: 3) {
                    Text(node.title ?? "Speak to Modify")
                        .font(SelfwareTypography.body.weight(.semibold))
                    Text(prompt)
                        .font(SelfwareTypography.bodySecondary)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                        .lineLimit(2)
                }
                Spacer()
            }
            .padding(14)
            .frame(maxWidth: .infinity, minHeight: 52)
            .foregroundStyle(SelfwarePalette.textPrimary)
            .background(accentColor.opacity(0.10))
            .background(SelfwarePalette.panel)
            .overlay(
                RoundedRectangle(cornerRadius: 12)
                    .strokeBorder(accentColor.opacity(0.75), lineWidth: 1)
            )
            .clipShape(RoundedRectangle(cornerRadius: 12))
        }
        .buttonStyle(.plain)
        .accessibilityLabel("On-Device Voice Prompt: \(node.title ?? prompt)")
        .accessibilityHint("Starts 100 percent on-device voice guidance with this prompt.")
        .accessibilityIdentifier(widgetAccessibilityId)
    }

    // MARK: - Phase 4 Interactive Widget Renderers

    private var tabGroupView: some View {
        let tabs = node.tabs
        let activeId =
            activeTabOverrides[node.id]
            ?? renderedState?.activeTabId
            ?? node.activeTabId
            ?? tabs.first?.id
        let selectedTab = tabs.first(where: { $0.id == activeId }) ?? tabs.first

        return VStack(alignment: .leading, spacing: 12) {
            if !tabs.isEmpty {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 8) {
                        ForEach(Array(tabs.enumerated()), id: \.offset) { _, tab in
                            let isSelected = tab.id == selectedTab?.id
                            Button {
                                SelfwareHaptics.selection()
                                withAnimation(.easeOut(duration: SelfwareMetrics.fastTransitionSeconds)) {
                                    activeTabOverrides[node.id] = tab.id
                                }
                                if let actionId = node.action, !actionId.isEmpty {
                                    dispatchWithContext(
                                        actionId: actionId,
                                        inputs: ["tab_id": tab.id],
                                        activeTabOverride: tab.id
                                    )
                                }
                            } label: {
                                HStack(spacing: 6) {
                                    if let icon = tab.icon, !icon.isEmpty {
                                        Image(systemName: safeSFSymbolName(icon))
                                            .font(.footnote.weight(.semibold))
                                    }
                                    Text(tab.title)
                                        .font(SelfwareTypography.monoBadge)
                                }
                                .padding(.horizontal, 14)
                                .frame(minHeight: SelfwareMetrics.minTouchTarget)
                                .foregroundStyle(
                                    isSelected
                                        ? prominentButtonForeground
                                        : SelfwarePalette.textSecondary
                                )
                                .background(isSelected ? prominentButtonTint : SelfwarePalette.panelAlt)
                                .overlay(
                                    RoundedRectangle(cornerRadius: SelfwareMetrics.chipCornerRadius)
                                        .strokeBorder(isSelected ? prominentButtonTint : SelfwarePalette.hairline, lineWidth: 1)
                                )
                                .clipShape(RoundedRectangle(cornerRadius: SelfwareMetrics.chipCornerRadius))
                            }
                            .buttonStyle(.plain)
                            .accessibilityLabel(tab.title)
                            .accessibilityIdentifier("sw.tabGroup.tab.\(node.id).\(tab.id)")
                            .accessibilityAddTraits(isSelected ? .isSelected : [])
                        }
                    }
                }
            }

            if let selectedTab {
                childView(selectedTab.content)
                    .id(selectedTab.id)
            }
        }
        .accessibilityElement(children: .contain)
    }

    private var sliderView: some View {
        let key = node.stateKey ?? node.id
        let minVal = node.minValue ?? 0.0
        let maxVal = max(node.maxValue ?? 10.0, minVal + 1e-6)
        let stepVal = max(node.stepValue ?? 1.0, 1e-6)
        let initialVal = Double(node.value ?? "") ?? renderedState?.stateValues[key]?.doubleValue ?? minVal

        let currentBinding = Binding<Double>(
            get: {
                let raw = appState[key].flatMap(Double.init)
                    ?? renderedState?.stateValues[key]?.doubleValue
                    ?? initialVal
                return min(max(raw, minVal), maxVal)
            },
            set: { next in
                let formatted = stepVal.rounded() == stepVal ? String(Int(next.rounded())) : String(format: "%.2f", next)
                appState[key] = formatted
            }
        )

        let displayNum: String = {
            let v = currentBinding.wrappedValue
            return stepVal.rounded() == stepVal ? String(Int(v.rounded())) : String(format: "%.1f", v)
        }()
        let formattedDisplay = SelfwareUnitFormatter.format(value: displayNum, unit: node.unit)

        return VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text(node.title ?? "Value")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textSecondary)
                Spacer()
                Text(formattedDisplay)
                    .font(.callout.monospaced().weight(.bold))
                    .monospacedDigit()
                    .foregroundStyle(accentInkColor)
            }
            Slider(
                value: currentBinding,
                in: minVal...maxVal,
                step: stepVal,
                onEditingChanged: { editing in
                    if !editing {
                        let committed = currentBinding.wrappedValue
                        if let actionId = node.action, !actionId.isEmpty {
                            var payload = typedInputsFromAppState()
                            payload["field"] = key
                            payload["value"] = committed
                            payload["min"] = minVal
                            payload["max"] = maxVal
                            payload["step"] = stepVal
                            payload[key] = committed
                            dispatchWithContext(
                                actionId: actionId,
                                inputs: payload,
                                widgetKindOverride: "Slider"
                            )
                        }
                    }
                }
            )
            .tint(accentColor)
            .accessibilityLabel(node.title ?? "Slider")
            .accessibilityValue(formattedDisplay)
            .accessibilityIdentifier(widgetAccessibilityId)
            HStack {
                Text(formatCompactNumber(minVal))
                Spacer()
                Text(formatCompactNumber(maxVal))
            }
            .font(.caption2.monospaced())
            .foregroundStyle(SelfwarePalette.textMuted)
        }
        .padding(12)
        .background(SelfwarePalette.panelAlt)
        .overlay(
            RoundedRectangle(cornerRadius: 10)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 10))
        .accessibilityElement(children: .contain)
    }

    private var progressBarView: some View {
        let key = node.valueKey ?? node.stateKey ?? node.id
        let goal = max(node.goal ?? 100.0, 1e-6)
        let ratio: Double = {
            if let liveProgress = renderedState?.progress[node.id] ?? renderedState?.progress[key] {
                return liveProgress > 1.0 && goal > 1.0 ? min(max(liveProgress / goal, 0.0), 1.0) : min(max(liveProgress, 0.0), 1.0)
            }
            if let liveMetric = renderedState?.metrics[key].flatMap(Double.init) {
                return min(max(liveMetric / goal, 0.0), 1.0)
            }
            if let local = appState[key].flatMap(Double.init) {
                return min(max(local / goal, 0.0), 1.0)
            }
            if let literal = node.value.flatMap(Double.init) {
                return literal <= 1.0 ? min(max(literal, 0.0), 1.0) : min(max(literal / goal, 0.0), 1.0)
            }
            return 0.0
        }()
        let barTint = resolvedNodeAccent
        let percentText = "\(Int((ratio * 100.0).rounded()))%"
        let detailText: String = {
            if let cleanUnit = SelfwareUnitFormatter.cleanUnit(node.unit), cleanUnit != "%" {
                let achieved = formatCompactNumber(ratio * goal)
                let target = formatCompactNumber(goal)
                if SelfwareUnitFormatter.isPrefixCurrency(cleanUnit) {
                    return "\(SelfwareUnitFormatter.format(value: achieved, unit: cleanUnit)) / \(SelfwareUnitFormatter.format(value: target, unit: cleanUnit))"
                }
                return "\(achieved) / \(SelfwareUnitFormatter.format(value: target, unit: cleanUnit))"
            }
            return percentText
        }()

        return VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text(node.title ?? "Progress")
                    .font(.caption.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textSecondary)
                Spacer()
                Text(detailText)
                    .font(.caption.monospaced().weight(.bold))
                    .monospacedDigit()
                    .foregroundStyle(resolvedNodeAccentInk)
            }
            ProgressView(value: ratio, total: 1.0)
                .tint(barTint)
                .scaleEffect(x: 1, y: 1.6, anchor: .center)
        }
        .padding(12)
        .background(SelfwarePalette.panelAlt)
        .overlay(
            RoundedRectangle(cornerRadius: 10)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 10))
        .accessibilityElement(children: .combine)
        .accessibilityLabel(node.title ?? "Progress Bar")
        .accessibilityValue(detailText)
    }

    private var numberInputView: some View {
        let key = node.stateKey ?? node.id
        let optMin = node.minValue
        let optMax = node.maxValue
        let stepVal = max(node.stepValue ?? 1.0, 1e-6)

        let textBinding = Binding<String>(
            get: { appState[key] ?? renderedState?.stateValues[key]?.stringValue ?? node.value ?? "" },
            set: { appState[key] = $0 }
        )

        func commitNumberValue(_ rawNum: Double) {
            var next = rawNum
            if let lo = optMin { next = max(next, lo) }
            if let hi = optMax { next = min(next, hi) }
            textBinding.wrappedValue = formatCompactNumber(next)
            if let actionId = node.action, !actionId.isEmpty {
                var payload = typedInputsFromAppState()
                payload["field"] = key
                payload["value"] = next
                if let lo = optMin { payload["min"] = lo }
                if let hi = optMax { payload["max"] = hi }
                payload["step"] = stepVal
                payload[key] = next
                dispatchWithContext(
                    actionId: actionId,
                    inputs: payload,
                    widgetKindOverride: "NumberInput"
                )
            }
        }

        func nudge(_ delta: Double) {
            let current = Double(textBinding.wrappedValue) ?? (optMin ?? 0.0)
            commitNumberValue(current + delta)
        }

        return VStack(alignment: .leading, spacing: 6) {
            if let title = node.title, !title.isEmpty {
                Text(title)
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textSecondary)
            }
            HStack(spacing: 4) {
                Button {
                    nudge(-stepVal)
                } label: {
                    Image(systemName: "minus.circle.fill")
                        .font(.title3)
                        .foregroundStyle(accentInkColor)
                        .frame(minWidth: 44, minHeight: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Decrease \(node.title ?? "number")")
                .accessibilityIdentifier("sw.numberInput.dec.\(node.id)")

                TextField(node.placeholder ?? "0", text: textBinding)
                    .textFieldStyle(.roundedBorder)
                    .font(.body.monospaced())
                    .multilineTextAlignment(.center)
                    .frame(minWidth: 28, maxWidth: .infinity)
                    #if os(iOS)
                    .keyboardType(.decimalPad)
                    #endif
                    .accessibilityLabel(node.title ?? "Number Input")
                    .accessibilityIdentifier(widgetAccessibilityId)
                    .onSubmit {
                        if let parsed = Double(textBinding.wrappedValue.trimmingCharacters(in: .whitespacesAndNewlines)),
                           parsed.isFinite
                        {
                            commitNumberValue(parsed)
                        }
                    }

                if let unit = SelfwareUnitFormatter.cleanUnit(node.unit) {
                    Text(unit)
                        .font(.caption.monospaced().weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textSecondary)
                        .lineLimit(1)
                }

                Button {
                    nudge(stepVal)
                } label: {
                    Image(systemName: "plus.circle.fill")
                        .font(.title3)
                        .foregroundStyle(accentInkColor)
                        .frame(minWidth: 44, minHeight: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Increase \(node.title ?? "number")")
                .accessibilityIdentifier("sw.numberInput.inc.\(node.id)")
            }
        }
    }

    private var segmentedControlView: some View {
        let key = node.stateKey ?? node.id
        let choices = node.options.isEmpty ? ["Low", "Med", "High"] : node.options
        let fallback = node.selected ?? choices.first ?? ""
        let binding = Binding<String>(
            get: {
                let current = appState[key] ?? renderedState?.stateValues[key]?.stringValue ?? fallback
                return choices.contains(current) ? current : fallback
            },
            set: { next in
                appState[key] = next
                if let actionId = node.action, !actionId.isEmpty {
                    var payload = typedInputsFromAppState()
                    payload["field"] = key
                    payload["options"] = choices
                    payload["selected"] = next
                    payload["value"] = next
                    payload[key] = next
                    dispatchWithContext(
                        actionId: actionId,
                        inputs: payload,
                        widgetKindOverride: "SegmentedControl"
                    )
                }
            }
        )

        return VStack(alignment: .leading, spacing: 6) {
            if let title = node.title, !title.isEmpty {
                Text(title)
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textSecondary)
            }
            Picker(node.title ?? "Select", selection: binding) {
                ForEach(Array(choices.enumerated()), id: \.offset) { _, option in
                    Text(option).tag(option)
                }
            }
            .pickerStyle(.segmented)
            .tint(accentColor)
            .frame(maxWidth: .infinity)
            .accessibilityLabel(node.title ?? "Segmented Control")
            .accessibilityIdentifier(widgetAccessibilityId)
        }
    }

    private var datePickerView: some View {
        let key = node.stateKey ?? node.id
        let includeTime = node.includeTime ?? false
        let binding = Binding<Date>(
            get: {
                if let raw = appState[key] ?? renderedState?.stateValues[key]?.stringValue,
                   let parsed = parseIsoDate(raw)
                {
                    return parsed
                }
                return Date()
            },
            set: { newDate in
                let formatted = formatIsoDate(newDate, includeTime: includeTime)
                appState[key] = formatted
                if let actionId = node.action, !actionId.isEmpty {
                    var payload = typedInputsFromAppState()
                    payload[key] = formatted
                    dispatchWithContext(actionId: actionId, inputs: payload)
                }
            }
        )

        return ViewThatFits(in: .horizontal) {
            HStack {
                DatePicker(
                    node.title ?? "Date",
                    selection: binding,
                    displayedComponents: includeTime ? [.date, .hourAndMinute] : [.date]
                )
                .tint(accentColor)
                .foregroundStyle(SelfwarePalette.textPrimary)
                .accessibilityIdentifier(widgetAccessibilityId)
            }
            .frame(minHeight: 44)

            VStack(alignment: .leading, spacing: 6) {
                if let title = node.title, !title.isEmpty {
                    Text(title)
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textSecondary)
                }
                DatePicker(
                    node.title ?? "Date",
                    selection: binding,
                    displayedComponents: [.date]
                )
                .labelsHidden()
                .tint(accentColor)
                .foregroundStyle(SelfwarePalette.textPrimary)
                .frame(minHeight: 44, alignment: .leading)
                .accessibilityIdentifier(widgetAccessibilityId)
                if includeTime {
                    DatePicker(
                        node.title ?? "Time",
                        selection: binding,
                        displayedComponents: [.hourAndMinute]
                    )
                    .labelsHidden()
                    .tint(accentColor)
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .frame(minHeight: 44, alignment: .leading)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(SelfwarePalette.panelAlt)
        .overlay(
            RoundedRectangle(cornerRadius: 10)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 10))
    }

    private var searchBarView: some View {
        let targetKey = node.collection ?? node.stateKey ?? "*"
        let binding = Binding<String>(
            get: { searchQueries[targetKey] ?? "" },
            set: { next in
                searchQueries[targetKey] = next
            }
        )

        return HStack(spacing: 8) {
            Image(systemName: "magnifyingglass")
                .foregroundStyle(SelfwarePalette.textMuted)
            TextField(node.placeholder ?? "Search...", text: binding)
                .textFieldStyle(.plain)
                .font(.body)
                .foregroundStyle(SelfwarePalette.textPrimary)
                .frame(minWidth: 28, maxWidth: .infinity)
                .submitLabel(.search)
                .onSubmit {
                    let q = binding.wrappedValue
                    if let actionId = node.action, !actionId.isEmpty {
                        dispatchWithContext(
                            actionId: actionId,
                            inputs: ["query": q, "collection": targetKey],
                            searchQueryOverride: q
                        )
                    }
                }
                .accessibilityLabel(node.placeholder ?? "Search")
                .accessibilityIdentifier(widgetAccessibilityId)
            if !binding.wrappedValue.isEmpty {
                Button {
                    searchQueries[targetKey] = ""
                    if let actionId = node.action, !actionId.isEmpty {
                        dispatchWithContext(
                            actionId: actionId,
                            inputs: ["query": "", "collection": targetKey],
                            searchQueryOverride: ""
                        )
                    }
                } label: {
                    Image(systemName: "xmark.circle.fill")
                        .foregroundStyle(SelfwarePalette.textMuted)
                        .frame(minWidth: 44, minHeight: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Clear search")
                .accessibilityIdentifier("sw.searchBar.clear.\(node.id)")
            }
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

    // MARK: - M2.2 28-Widget Parity Renderers (SuggestionChips, KanbanBoard, FlashcardDeck)

    private var suggestionChipsView: some View {
        let sourceKey = node.sourceKey ?? node.valueKey ?? node.stateKey ?? "proactive_chips"
        let limit = min(max(node.maxChips ?? 2, 1), 6)
        return SubstrateSuggestionChipsView(
            nodeId: node.id,
            title: node.title,
            sourceKey: sourceKey,
            maxChips: limit,
            stateValue: renderedState?.stateValues[sourceKey],
            fallbackStateText: appState[sourceKey],
            fallbackItems: node.items,
            accentColor: accentColor,
            onSelectChip: { label, prompt in
                if let actionId = node.action, !actionId.isEmpty {
                    dispatchWithContext(
                        actionId: actionId,
                        inputs: [
                            "chip": label,
                            "source_key": sourceKey,
                            "prompt": prompt,
                        ]
                    )
                } else {
                    onVoicePrompt(prompt)
                }
            }
        )
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(widgetAccessibilityId)
    }

    private var kanbanBoardView: some View {
        let collection = node.collection ?? node.stateKey ?? "tasks"
        let columns = SubstrateRendererView.normalizeKanbanColumns(node.columns)
        let titleField = node.titleField ?? "title"
        let statusField = node.statusField ?? "status"
        return SubstrateKanbanBoardView(
            nodeId: node.id,
            title: node.title,
            columns: columns,
            records: filteredCollectionRecords(for: collection),
            titleField: titleField,
            statusField: statusField,
            canAdd: !(node.addActionId ?? "").isEmpty,
            accentColor: accentColor,
            optimisticRollbackToken: optimisticRollbackToken,
            onMoveCard: { cardId, nextStatus in
                let actionId = node.moveActionId ?? node.action ?? "move_card"
                dispatchWithContext(
                    actionId: actionId,
                    inputs: [
                        "id": cardId,
                        "record_id": cardId,
                        "key_field": "id",
                        "status_field": statusField,
                        "field": statusField,
                        "value": nextStatus,
                        statusField: nextStatus,
                    ],
                    widgetKindOverride: "KanbanBoard"
                )
            },
            onAddCard: { cardTitle, initialStatus in
                guard let actionId = node.addActionId, !actionId.isEmpty else { return }
                dispatchWithContext(
                    actionId: actionId,
                    inputs: [
                        "status_field": statusField,
                        "field": statusField,
                        "value": initialStatus,
                        titleField: cardTitle,
                        statusField: initialStatus,
                    ],
                    widgetKindOverride: "KanbanBoard"
                )
            }
        )
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(widgetAccessibilityId)
    }

    private var flashcardDeckView: some View {
        let collection = node.collection ?? node.stateKey ?? "cards"
        let frontField = node.frontField ?? "front"
        let backField = node.backField ?? "back"
        let stabilityField = node.stabilityField ?? "stability_days"
        let difficultyField = node.difficultyField ?? "difficulty"
        let dueField = node.dueField ?? "due_day"
        let repsField = node.repsField ?? "reps"
        let lapsesField = node.lapsesField ?? "lapses"
        let lastReviewField = node.lastReviewField ?? "last_review_day"
        let stateCurrentDay: Double? = {
            if let raw = appState["current_day"]?.trimmingCharacters(in: .whitespacesAndNewlines),
               let parsed = Double(raw),
               parsed.isFinite
            {
                return parsed
            }
            if let num = renderedState?.stateValues["current_day"]?.doubleValue, num.isFinite {
                return num
            }
            if let str = renderedState?.stringStateValues["current_day"]?.trimmingCharacters(in: .whitespacesAndNewlines),
               let parsed = Double(str),
               parsed.isFinite
            {
                return parsed
            }
            return nil
        }()
        return SubstrateFlashcardDeckView(
            nodeId: node.id,
            title: node.title,
            collection: collection,
            records: filteredCollectionRecords(for: collection),
            frontField: frontField,
            backField: backField,
            stabilityField: stabilityField,
            difficultyField: difficultyField,
            dueField: dueField,
            repsField: repsField,
            lapsesField: lapsesField,
            lastReviewField: lastReviewField,
            stateCurrentDay: stateCurrentDay,
            accentColor: accentColor,
            onReviewCard: { preReviewInputs in
                let actionId = node.reviewActionId ?? node.action ?? "review_card"
                dispatchWithContext(
                    actionId: actionId,
                    inputs: preReviewInputs,
                    widgetKindOverride: "FlashcardDeck"
                )
            }
        )
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(widgetAccessibilityId)
    }

    // MARK: - Formatting & Icon Utilities

    private func formatCompactNumber(_ value: Double) -> String {
        if value.rounded() == value && abs(value) < 1e12 {
            return String(Int64(value))
        }
        return String(format: "%.1f", value)
    }

    private func formatIsoDate(_ date: Date, includeTime: Bool) -> String {
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = includeTime
            ? [.withInternetDateTime]
            : [.withFullDate]
        return formatter.string(from: date)
    }

    private func parseIsoDate(_ raw: String) -> Date? {
        let full = ISO8601DateFormatter()
        full.formatOptions = [.withInternetDateTime]
        if let d = full.date(from: raw) { return d }
        let dateOnly = ISO8601DateFormatter()
        dateOnly.formatOptions = [.withFullDate]
        return dateOnly.date(from: raw)
    }

    private func safeSFSymbolName(_ raw: String) -> String {
        switch raw.lowercased() {
        case "overview", "home", "dashboard", "house": return "square.grid.2x2.fill"
        case "chart", "charts", "stats", "analytics", "bar", "trends": return "chart.bar.fill"
        case "log", "add", "plus", "new", "edit": return "plus.circle.fill"
        case "history", "list", "entries", "records": return "list.bullet.rectangle.portrait"
        case "timer", "clock", "focus", "pomodoro": return "timer"
        case "check", "checklist", "habits", "tasks": return "checklist"
        case "settings", "gear", "config": return "gearshape.fill"
        case "calendar", "date", "schedule": return "calendar"
        case "health", "heart", "migraine": return "heart.text.square.fill"
        case "wallet", "money", "expense", "expenses", "budget": return "creditcard.fill"
        default: return raw.contains(".") ? raw : "circle.grid.2x2"
        }
    }
}

// MARK: - Native SwiftUI Path LineChart (120 Hz Metal-Backed)

private struct SubstrateLineChartView: View {
    let title: String?
    let unit: String?
    let points: [UiChartPoint]
    let accentColor: Color
    let accentInkColor: Color

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                if let title, !title.isEmpty {
                    Text(title)
                        .font(.headline)
                        .foregroundStyle(SelfwarePalette.textPrimary)
                }
                Spacer()
                if let last = points.last {
                    Text(SelfwareUnitFormatter.format(value: String(format: "%.1f", last.value), unit: unit))
                        .font(.caption.monospaced().weight(.semibold))
                        .foregroundStyle(accentInkColor)
                }
            }

            if points.count < 2 {
                Text("Need at least 2 data points to render chart.")
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.textMuted)
            } else {
                let values = points.map(\.value)
                let minVal = values.min() ?? 0
                let maxVal = values.max() ?? 1
                let span = max(maxVal - minVal, 1e-6)

                GeometryReader { geo in
                    let width = geo.size.width
                    let height = geo.size.height
                    let inset: CGFloat = 10

                    ZStack {
                        Path { grid in
                            for step in 0...3 {
                                let y = inset + (height - inset * 2) * CGFloat(step) / 3.0
                                grid.move(to: CGPoint(x: 0, y: y))
                                grid.addLine(to: CGPoint(x: width, y: y))
                            }
                        }
                        .stroke(SelfwarePalette.hairline, style: StrokeStyle(lineWidth: 1, dash: [3, 3]))

                        Path { path in
                            for (index, point) in points.enumerated() {
                                let x = width * CGFloat(index) / CGFloat(max(points.count - 1, 1))
                                let normalized = (point.value - minVal) / span
                                let y = (height - inset) - CGFloat(normalized) * (height - inset * 2)
                                if index == 0 {
                                    path.move(to: CGPoint(x: x, y: y))
                                } else {
                                    path.addLine(to: CGPoint(x: x, y: y))
                                }
                            }
                        }
                        .stroke(accentColor, style: StrokeStyle(lineWidth: 2.5, lineCap: .round, lineJoin: .round))

                        ForEach(Array(points.enumerated()), id: \.offset) { index, point in
                            let x = width * CGFloat(index) / CGFloat(max(points.count - 1, 1))
                            let normalized = (point.value - minVal) / span
                            let y = (height - inset) - CGFloat(normalized) * (height - inset * 2)
                            Circle()
                                .fill(accentColor)
                                .frame(width: 6, height: 6)
                                .position(x: x, y: y)
                        }
                    }
                }
                .frame(height: 150)

                HStack {
                    Text(points.first?.label ?? "")
                    Spacer()
                    Text("Min \(String(format: "%.1f", minVal)) · Max \(String(format: "%.1f", maxVal))")
                    Spacer()
                    Text(points.last?.label ?? "")
                }
                .font(.caption2.monospaced())
                .foregroundStyle(SelfwarePalette.textMuted)
            }
        }
        .padding(14)
        .background(SelfwarePalette.panel)
        .overlay(
            RoundedRectangle(cornerRadius: 12)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 12))
        .accessibilityElement(children: .combine)
        .accessibilityLabel("\(title ?? "Line Chart") with \(points.count) points")
    }
}

// MARK: - Native SwiftUI Path/GeometryReader BarChart (120 Hz Metal-Backed)

private struct SubstrateBarChartView: View {
    let title: String?
    let unit: String?
    let points: [UiChartPoint]
    let accentColor: Color
    let accentInkColor: Color

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                if let title, !title.isEmpty {
                    Text(title)
                        .font(.headline)
                        .foregroundStyle(SelfwarePalette.textPrimary)
                }
                Spacer()
                if let maxPoint = points.max(by: { $0.value < $1.value }) {
                    Text("Peak \(SelfwareUnitFormatter.format(value: String(format: "%.1f", maxPoint.value), unit: unit))")
                        .font(.caption.monospaced().weight(.semibold))
                        .foregroundStyle(accentInkColor)
                }
            }

            if points.isEmpty {
                Text("Log entries to populate bar chart.")
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.textMuted)
            } else {
                let maxVal = max(points.map(\.value).max() ?? 1.0, 1e-6)

                GeometryReader { geo in
                    let plotHeight = max(geo.size.height - 22, 40)
                    let spacing: CGFloat = 6
                    let barCount = CGFloat(max(points.count, 1))
                    let barWidth = max((geo.size.width - spacing * (barCount - 1)) / barCount, 8)

                    ZStack(alignment: .bottomLeading) {
                        Path { grid in
                            for step in 0...2 {
                                let y = plotHeight * CGFloat(step) / 2.0
                                grid.move(to: CGPoint(x: 0, y: y))
                                grid.addLine(to: CGPoint(x: geo.size.width, y: y))
                            }
                        }
                        .stroke(SelfwarePalette.hairline, style: StrokeStyle(lineWidth: 1, dash: [3, 3]))

                        HStack(alignment: .bottom, spacing: spacing) {
                            ForEach(Array(points.enumerated()), id: \.offset) { _, point in
                                let fraction = min(max(point.value / maxVal, 0.04), 1.0)
                                let barHeight = plotHeight * CGFloat(fraction)
                                VStack(spacing: 4) {
                                    RoundedRectangle(cornerRadius: 4)
                                        .fill(
                                            LinearGradient(
                                                colors: [accentColor, accentColor.opacity(0.55)],
                                                startPoint: .top,
                                                endPoint: .bottom
                                            )
                                        )
                                        .frame(width: barWidth, height: barHeight)
                                    Text(String(point.label.prefix(4)))
                                        .font(.system(size: 9, design: .monospaced))
                                        .foregroundStyle(SelfwarePalette.textMuted)
                                        .lineLimit(1)
                                }
                            }
                        }
                    }
                }
                .frame(height: 165)
            }
        }
        .padding(14)
        .background(SelfwarePalette.panel)
        .overlay(
            RoundedRectangle(cornerRadius: 12)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 12))
        .accessibilityElement(children: .combine)
        .accessibilityLabel("\(title ?? "Bar Chart") with \(points.count) bars")
    }
}

// MARK: - Interactive Native Checklist Widget (Tap-to-Toggle + Inline Quick-Add)

private struct SubstrateChecklistView: View {
    let nodeId: String
    let title: String?
    let records: [[String: JsonValue]]
    let fallbackItems: [UiListItem]
    let labelField: String
    let checkedField: String
    let canQuickAdd: Bool
    let accentColor: Color
    let accentInkColor: Color
    let optimisticRollbackToken: UInt64
    let onToggle: (_ itemId: String, _ nextChecked: Bool) -> Void
    let onAdd: (_ text: String) -> Void

    @State private var quickAddText: String = ""
    @State private var localCheckedOverrides: [String: Bool] = [:]

    private struct ChecklistRowModel: Identifiable {
        let id: String
        let label: String
        let checked: Bool
    }

    private var rows: [ChecklistRowModel] {
        if !records.isEmpty {
            return records.enumerated().map { idx, rec in
                let id = rec["id"]?.stringValue ?? "chk-\(idx)"
                let label = rec[labelField]?.stringValue
                    ?? rec["label"]?.stringValue
                    ?? rec["title"]?.stringValue
                    ?? "Item \(idx + 1)"
                let remoteChecked = rec[checkedField]?.boolValue ?? rec["checked"]?.boolValue ?? false
                return ChecklistRowModel(
                    id: id,
                    label: label,
                    checked: localCheckedOverrides[id] ?? remoteChecked
                )
            }
        }
        return fallbackItems.map { item in
            let initial = item.badge?.lowercased() == "done" || item.badge?.lowercased() == "true"
            return ChecklistRowModel(
                id: item.id,
                label: item.title,
                checked: localCheckedOverrides[item.id] ?? initial
            )
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if let title, !title.isEmpty {
                HStack {
                    Text(title)
                        .font(.headline)
                        .foregroundStyle(SelfwarePalette.textPrimary)
                    Spacer()
                    let doneCount = rows.filter(\.checked).count
                    Text("\(doneCount)/\(rows.count)")
                        .font(.caption.monospaced().weight(.semibold))
                        .foregroundStyle(accentInkColor)
                }
            }

            if rows.isEmpty {
                Text("No checklist items yet. Add one below.")
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.textMuted)
            } else {
                VStack(spacing: 0) {
                    ForEach(Array(rows.enumerated()), id: \.offset) { idx, row in
                        Button {
                            SelfwareHaptics.tap()
                            let next = !row.checked
                            localCheckedOverrides[row.id] = next
                            onToggle(row.id, next)
                        } label: {
                            HStack(spacing: 10) {
                                Image(systemName: row.checked ? "checkmark.circle.fill" : "circle")
                                    .font(.title3)
                                    .foregroundStyle(row.checked ? accentInkColor : SelfwarePalette.textMuted)
                                Text(row.label)
                                    .font(.body)
                                    .strikethrough(row.checked)
                                    .foregroundStyle(row.checked ? SelfwarePalette.textMuted : SelfwarePalette.textPrimary)
                                Spacer()
                            }
                            .padding(.vertical, 10)
                            .padding(.horizontal, 12)
                            .frame(minHeight: SelfwareMetrics.minTouchTarget)
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel(row.label)
                        .accessibilityValue(row.checked ? "Checked" : "Unchecked")
                        .accessibilityIdentifier("sw.checklist.row.\(nodeId).\(row.id)")

                        if idx < rows.count - 1 {
                            Divider().background(SelfwarePalette.hairline)
                        }
                    }
                }
                .background(SelfwarePalette.panelAlt)
                .clipShape(RoundedRectangle(cornerRadius: 10))
            }

            if canQuickAdd {
                HStack(spacing: 8) {
                    TextField("Quick add item...", text: $quickAddText)
                        .textFieldStyle(.roundedBorder)
                        .submitLabel(.done)
                        .onSubmit(commitQuickAdd)
                        .accessibilityIdentifier("sw.checklist.addField.\(nodeId)")
                    Button(action: commitQuickAdd) {
                        Image(systemName: "plus.circle.fill")
                            .font(.title2)
                            .foregroundStyle(accentInkColor)
                            .frame(minWidth: 44, minHeight: 44)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .disabled(quickAddText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                    .accessibilityLabel("Add checklist item")
                    .accessibilityIdentifier("sw.checklist.addButton.\(nodeId)")
                }
            }
        }
        .padding(14)
        .background(SelfwarePalette.panel)
        .overlay(
            RoundedRectangle(cornerRadius: 12)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 12))
        .onChange(of: optimisticRollbackToken) { _, _ in
            localCheckedOverrides.removeAll()
        }
        .onChange(of: records) { _, _ in
            localCheckedOverrides.removeAll()
        }
        .accessibilityElement(children: .contain)
    }

    private func commitQuickAdd() {
        let trimmed = quickAddText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        quickAddText = ""
        onAdd(trimmed)
    }
}

// MARK: - Interactive Native Countdown Timer Widget

private struct SubstrateTimerView: View {
    let nodeId: String
    let title: String
    let initialSeconds: Int
    let actionId: String?
    let accentColor: Color
    let prominentForegroundColor: Color
    let accentInkColor: Color
    let onSaveSession: (_ actionId: String, _ elapsedSeconds: Int, _ completed: Bool) -> Void

    @State private var remainingSeconds: Int
    @State private var isRunning: Bool = false

    private let ticker = Timer.publish(every: 1, on: .main, in: .common).autoconnect()

    init(
        nodeId: String,
        title: String,
        initialSeconds: Int,
        actionId: String?,
        accentColor: Color,
        prominentForegroundColor: Color,
        accentInkColor: Color,
        onSaveSession: @escaping (_ actionId: String, _ elapsedSeconds: Int, _ completed: Bool) -> Void
    ) {
        self.nodeId = nodeId
        self.title = title
        self.initialSeconds = initialSeconds
        self.actionId = actionId
        self.accentColor = accentColor
        self.prominentForegroundColor = prominentForegroundColor
        self.accentInkColor = accentInkColor
        self.onSaveSession = onSaveSession
        self._remainingSeconds = State(initialValue: initialSeconds)
    }

    private var elapsedSeconds: Int {
        max(0, initialSeconds - remainingSeconds)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                VStack(alignment: .leading, spacing: 4) {
                    Text(title)
                        .font(.caption.monospaced())
                        .foregroundStyle(SelfwarePalette.textSecondary)
                    Text(formattedTime)
                        .font(.title.monospaced().weight(.bold))
                        .monospacedDigit()
                        .lineLimit(1)
                        .minimumScaleFactor(0.75)
                        .foregroundStyle(remainingSeconds == 0 ? SelfwarePalette.statusVerifiedInk : SelfwarePalette.textPrimary)
                }
                Spacer()
                HStack(spacing: 8) {
                    Button {
                        if remainingSeconds == 0 { remainingSeconds = initialSeconds }
                        isRunning.toggle()
                    } label: {
                        Text(isRunning ? "Pause" : "Start")
                            .foregroundStyle(prominentForegroundColor)
                            .frame(minHeight: SelfwareMetrics.minTouchTarget - 8)
                    }
                    .selfwareProminentButton(tint: accentColor)
                    .accessibilityIdentifier("sw.timer.toggle.\(nodeId)")

                    Button {
                        isRunning = false
                        remainingSeconds = initialSeconds
                    } label: {
                        Text("Reset")
                            .frame(minHeight: SelfwareMetrics.minTouchTarget - 8)
                    }
                    .buttonStyle(.bordered)
                    .tint(accentInkColor)
                    .accessibilityIdentifier("sw.timer.reset.\(nodeId)")
                }
            }

            if let actionId, !actionId.isEmpty, (elapsedSeconds > 0 || remainingSeconds == 0) {
                Button {
                    isRunning = false
                    onSaveSession(actionId, max(1, elapsedSeconds), remainingSeconds == 0)
                } label: {
                    Label("Save Session (\(max(1, elapsedSeconds))s)", systemImage: "checkmark.seal.fill")
                        .font(.caption.monospaced().weight(.semibold))
                        .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget - 8)
                }
                .buttonStyle(.bordered)
                .tint(accentInkColor)
                .accessibilityIdentifier("sw.timer.save.\(nodeId)")
            }
        }
        .padding(12)
        .background(SelfwarePalette.panel)
        .overlay(
            RoundedRectangle(cornerRadius: 10)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 10))
        .onReceive(ticker) { _ in
            guard isRunning else { return }
            if remainingSeconds > 0 {
                remainingSeconds -= 1
                if remainingSeconds == 0 {
                    isRunning = false
                    if let actionId, !actionId.isEmpty {
                        onSaveSession(actionId, initialSeconds, true)
                    }
                }
            } else {
                isRunning = false
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("\(title) timer")
        .accessibilityValue(formattedTime)
    }

    private var formattedTime: String {
        if remainingSeconds >= 3600 {
            let hours = remainingSeconds / 3600
            let minutes = (remainingSeconds % 3600) / 60
            let seconds = remainingSeconds % 60
            return String(format: "%d:%02d:%02d", hours, minutes, seconds)
        }
        let minutes = remainingSeconds / 60
        let seconds = remainingSeconds % 60
        return String(format: "%02d:%02d", minutes, seconds)
    }
}

// MARK: - M2.2 28-Widget Parity Views (SuggestionChips, KanbanBoard, FlashcardDeck)

private struct SubstrateSuggestionChipsView: View {
    let nodeId: String
    let title: String?
    let sourceKey: String
    let maxChips: Int
    let stateValue: JsonValue?
    let fallbackStateText: String?
    let fallbackItems: [UiListItem]
    let accentColor: Color
    let onSelectChip: (_ label: String, _ voicePrompt: String) -> Void

    private struct ChipEntry: Identifiable {
        let id: String
        let label: String
        let voicePrompt: String
    }

    private var chips: [ChipEntry] {
        var resolved: [ChipEntry] = []

        if let stateValue {
            switch stateValue {
            case .array(let elements):
                for (idx, item) in elements.enumerated() {
                    switch item {
                    case .string(let s):
                        let trimmed = s.trimmingCharacters(in: .whitespacesAndNewlines)
                        if !trimmed.isEmpty {
                            resolved.append(ChipEntry(id: "\(nodeId)-chip-\(idx)", label: trimmed, voicePrompt: trimmed))
                        }
                    case .object(let obj):
                        let label = obj["chip_label"]?.stringValue
                            ?? obj["label"]?.stringValue
                            ?? obj["title"]?.stringValue
                            ?? obj["id"]?.stringValue
                            ?? ""
                        let trimmed = label.trimmingCharacters(in: .whitespacesAndNewlines)
                        if !trimmed.isEmpty {
                            let prompt = obj["voice_prompt"]?.stringValue
                                ?? obj["prompt"]?.stringValue
                                ?? obj["value"]?.stringValue
                                ?? trimmed
                            resolved.append(ChipEntry(
                                id: obj["id"]?.stringValue ?? "\(nodeId)-chip-\(idx)",
                                label: trimmed,
                                voicePrompt: prompt
                            ))
                        }
                    default:
                        let text = item.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
                        if !text.isEmpty {
                            resolved.append(ChipEntry(id: "\(nodeId)-chip-\(idx)", label: text, voicePrompt: text))
                        }
                    }
                }
            case .string(let raw):
                resolved.append(contentsOf: parseChipsFromString(raw))
            default:
                break
            }
        }

        if resolved.isEmpty, let fallbackStateText, !fallbackStateText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            resolved.append(contentsOf: parseChipsFromString(fallbackStateText))
        }

        if resolved.isEmpty {
            for (idx, item) in fallbackItems.enumerated() {
                resolved.append(ChipEntry(
                    id: item.id,
                    label: item.title,
                    voicePrompt: item.subtitle ?? item.title
                ))
                if idx + 1 >= maxChips { break }
            }
        }

        return Array(resolved.prefix(maxChips))
    }

    private func parseChipsFromString(_ raw: String) -> [ChipEntry] {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return [] }
        if trimmed.hasPrefix("["),
           let data = trimmed.data(using: .utf8),
           let arr = try? JSONDecoder().decode([JsonValue].self, from: data)
        {
            return arr.enumerated().compactMap { idx, val in
                if case .object(let obj) = val {
                    let lbl = obj["chip_label"]?.stringValue ?? obj["label"]?.stringValue ?? obj["title"]?.stringValue ?? ""
                    let pmt = obj["voice_prompt"]?.stringValue ?? obj["prompt"]?.stringValue ?? lbl
                    guard !lbl.isEmpty else { return nil }
                    return ChipEntry(id: obj["id"]?.stringValue ?? "\(nodeId)-s-\(idx)", label: lbl, voicePrompt: pmt)
                }
                let text = val.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
                guard !text.isEmpty else { return nil }
                return ChipEntry(id: "\(nodeId)-s-\(idx)", label: text, voicePrompt: text)
            }
        }
        return trimmed
            .split(separator: ",")
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
            .enumerated()
            .map { idx, part in
                ChipEntry(id: "\(nodeId)-csv-\(idx)", label: part, voicePrompt: part)
            }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let title, !title.isEmpty {
                HStack {
                    Image(systemName: "sparkles")
                        .font(.caption)
                        .foregroundStyle(accentColor)
                    Text(title)
                        .font(.caption.monospaced().weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textSecondary)
                }
            }

            if chips.isEmpty {
                Text("No suggestions for '\(sourceKey)' yet.")
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.textMuted)
            } else {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 8) {
                        ForEach(Array(chips.enumerated()), id: \.element.id) { idx, chip in
                            Button {
                                SelfwareHaptics.tap()
                                onSelectChip(chip.label, chip.voicePrompt)
                            } label: {
                                HStack(spacing: 6) {
                                    Image(systemName: "sparkle")
                                        .font(.footnote)
                                        .foregroundStyle(accentColor)
                                    Text(chip.label)
                                        .font(SelfwareTypography.monoBadge)
                                        .foregroundStyle(SelfwarePalette.textPrimary)
                                }
                                .padding(.horizontal, 14)
                                .frame(minHeight: SelfwareMetrics.minTouchTarget)
                                .background(accentColor.opacity(0.14))
                                .overlay(
                                    Capsule()
                                        .strokeBorder(accentColor.opacity(0.55), lineWidth: 1)
                                )
                                .clipShape(Capsule())
                            }
                            .buttonStyle(.plain)
                            .accessibilityLabel(chip.label)
                            .accessibilityIdentifier("sw.suggestionChip.\(nodeId).\(idx)")
                        }
                    }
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
}

private struct SubstrateKanbanBoardView: View {
    let nodeId: String
    let title: String?
    let columns: [String]
    let records: [[String: JsonValue]]
    let titleField: String
    let statusField: String
    let canAdd: Bool
    let accentColor: Color
    let optimisticRollbackToken: UInt64
    let onMoveCard: (_ cardId: String, _ nextStatus: String) -> Void
    let onAddCard: (_ cardTitle: String, _ initialStatus: String) -> Void

    @State private var quickAddTitle: String = ""
    @State private var localStatusOverrides: [String: String] = [:]

    private struct KanbanCardModel: Identifiable {
        let id: String
        let title: String
        let status: String
    }

    private var cards: [KanbanCardModel] {
        let fallbackLane = columns.first ?? "To Do"
        return records.enumerated().map { idx, rec in
            let id = rec["id"]?.stringValue ?? "card-\(idx)"
            let cardTitle = rec[titleField]?.stringValue
                ?? rec["title"]?.stringValue
                ?? rec["label"]?.stringValue
                ?? "Card \(idx + 1)"
            let rawStatus = localStatusOverrides[id]
                ?? rec[statusField]?.stringValue
                ?? rec["status"]?.stringValue
                ?? fallbackLane
            let matchedLane = columns.first {
                $0.caseInsensitiveCompare(rawStatus.trimmingCharacters(in: .whitespacesAndNewlines)) == .orderedSame
            } ?? fallbackLane
            return KanbanCardModel(id: id, title: cardTitle, status: matchedLane)
        }
    }

    private func nextColumn(after current: String) -> String {
        guard !columns.isEmpty else { return current }
        if let idx = columns.firstIndex(where: { $0.caseInsensitiveCompare(current) == .orderedSame }) {
            return columns[(idx + 1) % columns.count]
        }
        return columns[0]
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if let title, !title.isEmpty {
                HStack {
                    Text(title)
                        .font(.headline)
                        .foregroundStyle(SelfwarePalette.textPrimary)
                    Spacer()
                    Text("\(cards.count) cards")
                        .font(.caption.monospaced())
                        .foregroundStyle(SelfwarePalette.textMuted)
                }
            }

            if canAdd {
                HStack(spacing: 8) {
                    TextField("Add card to \(columns.first ?? "To Do")...", text: $quickAddTitle)
                        .textFieldStyle(.roundedBorder)
                        .submitLabel(.done)
                        .onSubmit(commitAdd)
                        .accessibilityIdentifier("sw.kanbanAddField.\(nodeId)")
                    Button(action: commitAdd) {
                        Image(systemName: "plus.circle.fill")
                            .font(.title2)
                            .foregroundStyle(accentColor)
                            .frame(minWidth: 44, minHeight: 44)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .disabled(quickAddTitle.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                    .accessibilityLabel("Add Kanban card")
                    .accessibilityIdentifier("sw.kanbanAdd.\(nodeId)")
                }
            }

            ScrollView(.horizontal, showsIndicators: true) {
                HStack(alignment: .top, spacing: 10) {
                    ForEach(columns, id: \.self) { column in
                        let laneCards = cards.filter { $0.status == column }
                        let targetNext = nextColumn(after: column)
                        VStack(alignment: .leading, spacing: 8) {
                            HStack {
                                Text(column.uppercased())
                                    .font(.caption.monospaced().weight(.bold))
                                    .foregroundStyle(accentColor)
                                Spacer()
                                Text("\(laneCards.count)")
                                    .font(.caption2.monospaced().weight(.semibold))
                                    .padding(.horizontal, 6)
                                    .padding(.vertical, 2)
                                    .background(accentColor.opacity(0.16))
                                    .clipShape(Capsule())
                                    .foregroundStyle(accentColor)
                            }
                            .accessibilityElement(children: .combine)
                            .accessibilityIdentifier("sw.kanbanLane.\(nodeId).\(column)")

                            if laneCards.isEmpty {
                                Text("Empty lane")
                                    .font(.caption2)
                                    .foregroundStyle(SelfwarePalette.textMuted)
                                    .padding(.vertical, 6)
                            } else {
                                ForEach(laneCards) { card in
                                    VStack(alignment: .leading, spacing: 6) {
                                        Text(card.title)
                                            .font(.callout.weight(.medium))
                                            .foregroundStyle(SelfwarePalette.textPrimary)
                                            .fixedSize(horizontal: false, vertical: true)

                                        if columns.count > 1 {
                                            Button {
                                                SelfwareHaptics.tap()
                                                localStatusOverrides[card.id] = targetNext
                                                onMoveCard(card.id, targetNext)
                                            } label: {
                                                HStack(spacing: 4) {
                                                    Text("Move -> \(targetNext)")
                                                        .font(.caption2.monospaced().weight(.semibold))
                                                    Image(systemName: "arrow.right.circle.fill")
                                                        .font(.caption2)
                                                }
                                                .foregroundStyle(accentColor)
                                                .padding(.horizontal, 10)
                                                .frame(minHeight: SelfwareMetrics.minTouchTarget - 8)
                                                .background(accentColor.opacity(0.12))
                                                .clipShape(Capsule())
                                            }
                                            .buttonStyle(.plain)
                                            .accessibilityLabel("Move \(card.title) to \(targetNext)")
                                            .accessibilityIdentifier("sw.kanbanMove.\(nodeId).\(card.id)")
                                        }
                                    }
                                    .padding(10)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                    .background(SelfwarePalette.panel)
                                    .overlay(
                                        RoundedRectangle(cornerRadius: 8)
                                            .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
                                    )
                                    .clipShape(RoundedRectangle(cornerRadius: 8))
                                    .accessibilityElement(children: .contain)
                                    .accessibilityIdentifier("sw.kanbanCard.\(nodeId).\(card.id)")
                                }
                            }
                        }
                        .padding(10)
                        .frame(width: 210, alignment: .topLeading)
                        .background(SelfwarePalette.panelAlt)
                        .overlay(
                            RoundedRectangle(cornerRadius: 10)
                                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 10))
                    }
                }
            }
        }
        .padding(14)
        .background(SelfwarePalette.panel)
        .overlay(
            RoundedRectangle(cornerRadius: 12)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 12))
        .onChange(of: optimisticRollbackToken) { _, _ in
            localStatusOverrides.removeAll()
        }
        .onChange(of: records) { _, _ in
            localStatusOverrides.removeAll()
        }
    }

    private func commitAdd() {
        let trimmed = quickAddTitle.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        quickAddTitle = ""
        onAddCard(trimmed, columns.first ?? "To Do")
    }
}

/// FSRS-5 spaced-repetition scheduler matching `crates/selfware-mobile/src/micro_app.rs` (`fsrs5_review`, `P2 #9`).
public enum SelfwareFsrs5 {
    public static let decay: Double = -0.5
    public static let factor: Double = 19.0 / 81.0
    public static let weights: [Double] = [
        0.40255, 1.18385, 3.173, 15.69105,
        7.1949, 0.5345, 1.4604, 0.0046,
        1.54575, 0.1192, 1.01925,
        1.9395, 0.11, 0.29605, 2.2698,
        0.2315, 2.9898, 0.51655, 0.6621,
    ]

    public struct Outcome: Equatable, Sendable {
        public let stabilityDays: Double
        public let difficulty: Double
        public let retrievability: Double
        public let intervalDays: Double
        public let scheduledDays: Int
        public let reps: Int
        public let lapses: Int

        public init(
            stabilityDays: Double,
            difficulty: Double,
            retrievability: Double = 1.0,
            intervalDays: Double = 1.0,
            scheduledDays: Int,
            reps: Int,
            lapses: Int
        ) {
            self.stabilityDays = stabilityDays
            self.difficulty = difficulty
            self.retrievability = retrievability
            self.intervalDays = intervalDays
            self.scheduledDays = scheduledDays
            self.reps = reps
            self.lapses = lapses
        }
    }

    /// Computes the real UTC epoch day (`UInt64(max(0, floor(now.timeIntervalSince1970 / 86_400.0)))`) — NEVER derived from `dueDay` (`P1/P2 #8`).
    public static func currentUtcEpochDay(now: Date = Date()) -> UInt64 {
        let rawDays = floor(now.timeIntervalSince1970 / 86_400.0)
        guard rawDays.isFinite, rawDays > 0.0 else {
            return 0
        }
        return UInt64(rawDays)
    }

    /// Computes actual elapsed days `max(0.0, currentDay - lastReviewDay)` (including overdue days when `currentDay > dueDay`).
    public static func computeElapsedDays(
        currentDay: Double,
        lastReviewDay: Double?,
        dueDay: Double = 0.0,
        stabilityDays: Double = 0.0
    ) -> Double {
        let safeCurrent = currentDay.isFinite ? currentDay : 0.0
        if let last = lastReviewDay, last.isFinite {
            return max(0.0, safeCurrent - last)
        }
        if dueDay.isFinite && (dueDay > 0.0 || stabilityDays > 0.0) {
            let priorScheduled = stabilityDays.isFinite && stabilityDays > 0.0 ? max(1.0, stabilityDays.rounded()) : 1.0
            let inferredLastReview = dueDay - priorScheduled
            return max(0.0, safeCurrent - inferredLastReview)
        }
        return 0.0
    }

    public static func retrievability(elapsedDays: Double, stabilityDays: Double) -> Double {
        let cleanElapsed = elapsedDays.isFinite ? max(elapsedDays, 0.0) : 0.0
        guard cleanElapsed > 0.0 else { return 1.0 }
        let s = max(stabilityDays, 0.1)
        return min(max(pow(1.0 + factor * (cleanElapsed / s), decay), 0.0), 1.0)
    }

    public static func review(
        stabilityDays: Double?,
        difficulty: Double?,
        reps: Int,
        lapses: Int,
        elapsedDays: Double,
        grade: Int,
        desiredRetention: Double = 0.9
    ) -> Outcome {
        let clampedGrade = min(max(grade, 1), 4)
        let g = Double(clampedGrade)
        let isInitial = reps == 0 || (stabilityDays ?? 0.0) <= 0.0 || !(stabilityDays ?? 0.0).isFinite

        let nextS: Double
        let nextD: Double
        let r: Double
        let nextReps: Int
        let nextLapses: Int

        if isInitial {
            nextS = max(weights[clampedGrade - 1], 0.1)
            let d0 = weights[4] - exp(weights[5] * (g - 1.0)) + 1.0
            nextD = min(max(d0, 1.0), 10.0)
            r = 1.0
            nextReps = 1
            nextLapses = clampedGrade == 1 ? 1 : 0
        } else {
            let s = max(stabilityDays ?? 0.1, 0.1)
            let rawD = difficulty ?? 5.0
            let d = rawD.isFinite ? min(max(rawD, 1.0), 10.0) : 5.0
            let cleanElapsed = elapsedDays.isFinite ? max(elapsedDays, 0.0) : 0.0
            r = retrievability(elapsedDays: cleanElapsed, stabilityDays: s)

            let d0Easy = weights[4] - exp(weights[5] * 3.0) + 1.0
            let deltaD = -weights[6] * (g - 3.0)
            let dLinear = d + deltaD * ((10.0 - d) / 9.0)
            nextD = min(max(weights[7] * d0Easy + (1.0 - weights[7]) * dLinear, 1.0), 10.0)

            if clampedGrade == 1 {
                let sLapse = weights[11]
                    * pow(d, -weights[12])
                    * (pow(s + 1.0, weights[13]) - 1.0)
                    * exp(weights[14] * (1.0 - r))
                nextS = min(max(sLapse, 0.1), s)
                nextLapses = lapses + 1
            } else {
                let hardPenalty = clampedGrade == 2 ? weights[15] : 1.0
                let easyBonus = clampedGrade == 4 ? weights[16] : 1.0
                let sInc = exp(weights[8])
                    * (11.0 - d)
                    * pow(s, -weights[9])
                    * (exp(weights[10] * (1.0 - r)) - 1.0)
                    * hardPenalty
                    * easyBonus
                    + 1.0
                nextS = max(s * max(sInc, 1.0), 0.1)
                nextLapses = lapses
            }
            nextReps = reps + 1
        }

        let rTarget = min(max(desiredRetention, 0.5), 0.99)
        let rawInterval = max((nextS / factor) * (pow(rTarget, 1.0 / decay) - 1.0), 0.1)
        let intervalDays = clampedGrade == 1 ? min(rawInterval, 1.0) : rawInterval
        let scheduledDays = min(max(Int(intervalDays.rounded()), 1), 36_500)
        return Outcome(
            stabilityDays: nextS,
            difficulty: nextD,
            retrievability: r,
            intervalDays: intervalDays,
            scheduledDays: scheduledDays,
            reps: nextReps,
            lapses: nextLapses
        )
    }

    /// Computes actual `elapsedDays = max(0.0, currentDay - lastReviewDay)` (including overdue days when `currentDay > dueDay`),
    /// runs FSRS-5 `review(...)`, and schedules `nextDueDay = Int(currentDay.rounded()) + scheduledDays`.
    public static func reviewCard(
        stabilityDays: Double?,
        difficulty: Double?,
        reps: Int,
        lapses: Int,
        currentDay: Double,
        lastReviewDay: Double?,
        dueDay: Double = 0.0,
        grade: Int,
        desiredRetention: Double = 0.9
    ) -> (outcome: Outcome, elapsedDays: Double, nextDueDay: Int) {
        let elapsed = computeElapsedDays(
            currentDay: currentDay,
            lastReviewDay: lastReviewDay,
            dueDay: dueDay,
            stabilityDays: stabilityDays ?? 0.0
        )
        let outcome = review(
            stabilityDays: stabilityDays,
            difficulty: difficulty,
            reps: reps,
            lapses: lapses,
            elapsedDays: elapsed,
            grade: grade,
            desiredRetention: desiredRetention
        )
        let baseDay = currentDay.isFinite ? Int(max(0.0, currentDay).rounded()) : Int(Self.currentUtcEpochDay())
        return (outcome: outcome, elapsedDays: elapsed, nextDueDay: baseDay + outcome.scheduledDays)
    }
    /// Builds the canonical pre-review `FlashcardDeck` action inputs (`P1/P2 #8` & `P2 #10c`) without pre-computing
    /// post-review stability or difficulty in Swift — delegating the single authoritative FSRS-5 update to Rust!
    public static func buildCanonicalFlashcardReviewInputs(
        record: [String: JsonValue],
        fallbackCardId: String = "fc-0",
        rating: Int,
        stateCurrentDay: Double?,
        collection: String = "cards",
        stabilityField: String = "stability_days",
        difficultyField: String = "difficulty",
        dueField: String = "due_day",
        repsField: String = "reps",
        lapsesField: String = "lapses",
        lastReviewField: String = "last_review_day",
        now: Date = Date()
    ) -> [String: Any] {
        let clampedRating = min(max(rating, 1), 4)
        let cardId = record["id"]?.stringValue ?? fallbackCardId
        let rawStability = record[stabilityField]?.doubleValue
        let rawDifficulty = record[difficultyField]?.doubleValue
        let dueDay = Int((record[dueField]?.doubleValue ?? 0.0).rounded(.towardZero))
        let lastReviewDay = record[lastReviewField]?.doubleValue
            ?? record["last_review_day"]?.doubleValue
            ?? record["reviewed_day"]?.doubleValue
        let recordCurrentDay = record["current_day"]?.doubleValue
        let hasExplicitReps = (record[repsField]?.doubleValue != nil)
        let prevReps = max(0, Int((record[repsField]?.doubleValue ?? 0.0).rounded(.towardZero)))
        let prevLapses = max(0, Int((record[lapsesField]?.doubleValue ?? 0.0).rounded(.towardZero)))

        let hasValidStability = (rawStability != nil) && rawStability!.isFinite && rawStability! > 0.0
        let isUnreviewed: Bool = {
            if hasExplicitReps {
                return prevReps <= 0 || !hasValidStability
            }
            return !hasValidStability
        }()

        // P1/P2 #8: Compute real UTC epoch day as integer `UInt64` — NEVER derive `current_day` from `dueDay`!
        let currentDayUInt64: UInt64 = {
            if let stateCur = stateCurrentDay, stateCur.isFinite, stateCur >= 0.0 {
                return UInt64(floor(stateCur))
            }
            if let recCur = recordCurrentDay, recCur.isFinite, recCur >= 0.0 {
                return UInt64(floor(recCur))
            }
            return Self.currentUtcEpochDay(now: now)
        }()
        let effectiveCurrentDay = Double(currentDayUInt64)

        let elapsedDays: Double = isUnreviewed
            ? 0.0
            : SelfwareFsrs5.computeElapsedDays(
                currentDay: effectiveCurrentDay,
                lastReviewDay: lastReviewDay,
                dueDay: Double(dueDay),
                stabilityDays: rawStability ?? 0.0
            )

        var payload: [String: Any] = [
            "widget_kind": "FlashcardDeck",
            "id": cardId,
            "card_id": cardId,
            "record_id": cardId,
            "key_field": "id",
            "collection": collection,
            "rating": clampedRating,
            "prev_reps": isUnreviewed ? 0 : max(1, prevReps),
            "prev_lapses": prevLapses,
            "elapsed_days": elapsedDays,
            "current_day": currentDayUInt64,
            "last_review_day": currentDayUInt64,
            "stability_field": stabilityField,
            "difficulty_field": difficultyField,
            "due_field": dueField,
            "reps_field": repsField,
            "lapses_field": lapsesField,
            "last_review_field": lastReviewField,
        ]
        if !lastReviewField.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            payload[lastReviewField] = currentDayUInt64
        }
        if !isUnreviewed, let s = rawStability {
            payload["prev_stability_days"] = s
            let clampedD: Double = {
                if let d = rawDifficulty, d.isFinite {
                    return min(max(d, 1.0), 10.0)
                }
                return 5.0
            }()
            payload["prev_difficulty"] = clampedD
        }
        return payload
    }
}

private struct SubstrateFlashcardDeckView: View {
    let nodeId: String
    let title: String?
    let collection: String
    let records: [[String: JsonValue]]
    let frontField: String
    let backField: String
    let stabilityField: String
    let difficultyField: String
    let dueField: String
    let repsField: String
    let lapsesField: String
    let lastReviewField: String
    let stateCurrentDay: Double?
    let accentColor: Color
    let onReviewCard: (_ preReviewInputs: [String: Any]) -> Void

    @State private var currentIndex: Int = 0
    @State private var isFlipped: Bool = false

    private struct FlashcardModel: Identifiable {
        let id: String
        let rawRecord: [String: JsonValue]
        let front: String
        let back: String
        let stabilityDays: Double
        let difficulty: Double
        let dueDay: Int
        let isUnreviewed: Bool
    }

    private var cards: [FlashcardModel] {
        records.enumerated().map { idx, rec in
            let id = rec["id"]?.stringValue ?? "fc-\(idx)"
            let front = rec[frontField]?.stringValue
                ?? rec["front"]?.stringValue
                ?? rec["label"]?.stringValue
                ?? "Card \(idx + 1)"
            let back = rec[backField]?.stringValue
                ?? rec["back"]?.stringValue
                ?? rec["answer"]?.stringValue
                ?? "—"
            let rawStability = rec[stabilityField]?.doubleValue
            let hasExplicitReps = (rec[repsField]?.doubleValue != nil)
            let reps = max(0, Int((rec[repsField]?.doubleValue ?? 0.0).rounded(.towardZero)))
            let hasValidStability = (rawStability != nil) && rawStability!.isFinite && rawStability! > 0.0
            let unreviewed = hasExplicitReps ? (reps <= 0 || !hasValidStability) : !hasValidStability
            let stability = hasValidStability ? rawStability! : 0.0
            let difficulty = rec[difficultyField]?.doubleValue ?? 5.0
            let due = Int((rec[dueField]?.doubleValue ?? 0.0).rounded(.towardZero))
            return FlashcardModel(
                id: id,
                rawRecord: rec,
                front: front,
                back: back,
                stabilityDays: stability,
                difficulty: difficulty,
                dueDay: due,
                isUnreviewed: unreviewed
            )
        }
    }

    private let grades: [(grade: Int, label: String, color: Color)] = [
        (1, "Again", SelfwarePalette.statusBlocked),
        (2, "Hard", SelfwarePalette.statusPartial),
        (3, "Good", SelfwarePalette.statusVerified),
        (4, "Easy", SelfwarePalette.statusInfo),
    ]

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text(title ?? "Flashcard Deck")
                    .font(.headline)
                    .foregroundStyle(SelfwarePalette.textPrimary)
                Spacer()
                if !cards.isEmpty {
                    let safeIdx = min(max(currentIndex, 0), cards.count - 1)
                    Text("\(safeIdx + 1) / \(cards.count)")
                        .font(.caption.monospaced().weight(.semibold))
                        .foregroundStyle(accentColor)
                        .accessibilityIdentifier("sw.flashcard.progress.\(nodeId)")
                }
            }

            if cards.isEmpty {
                Text("No flashcards in deck yet.")
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.textMuted)
            } else {
                let safeIdx = min(max(currentIndex, 0), cards.count - 1)
                let card = cards[safeIdx]

                HStack(spacing: 8) {
                    Text(
                        card.isUnreviewed
                            ? "FSRS-5 · New · Due: Day \(card.dueDay)"
                            : String(
                                format: "FSRS-5 · S: %.1fd · D: %.1f · Due: Day %d",
                                card.stabilityDays,
                                card.difficulty,
                                card.dueDay
                            )
                    )
                    .font(.caption2.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textSecondary)
                    .accessibilityIdentifier("sw.flashcard.fsrs.\(nodeId)")
                    Spacer()
                    Button {
                        isFlipped = false
                        currentIndex = (safeIdx - 1 + cards.count) % cards.count
                    } label: {
                        Image(systemName: "chevron.left.circle.fill")
                            .font(.title3)
                            .foregroundStyle(accentColor)
                            .frame(minWidth: 44, minHeight: 44)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .disabled(cards.count <= 1)
                    .accessibilityLabel("Previous flashcard")
                    .accessibilityIdentifier("sw.flashcard.prev.\(nodeId)")

                    Button {
                        isFlipped = false
                        currentIndex = (safeIdx + 1) % cards.count
                    } label: {
                        Image(systemName: "chevron.right.circle.fill")
                            .font(.title3)
                            .foregroundStyle(accentColor)
                            .frame(minWidth: 44, minHeight: 44)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .disabled(cards.count <= 1)
                    .accessibilityLabel("Next flashcard")
                    .accessibilityIdentifier("sw.flashcard.next.\(nodeId)")
                }

                Button {
                    SelfwareHaptics.tap()
                    withAnimation(.spring(response: 0.25, dampingFraction: 0.85)) {
                        isFlipped.toggle()
                    }
                } label: {
                    VStack(alignment: .leading, spacing: 8) {
                        HStack {
                            HonestStatusBadge(isFlipped ? "BACK" : "FRONT", level: isFlipped ? .verified : .info)
                            Spacer()
                            Text("Tap to flip")
                                .font(.caption2.monospaced())
                                .foregroundStyle(SelfwarePalette.textMuted)
                        }
                        Text(isFlipped ? card.back : card.front)
                            .font(.title3.weight(.semibold))
                            .foregroundStyle(SelfwarePalette.textPrimary)
                            .frame(maxWidth: .infinity, minHeight: 72, alignment: .leading)
                    }
                    .padding(14)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(SelfwarePalette.panelAlt)
                    .overlay(
                        RoundedRectangle(cornerRadius: 10)
                            .strokeBorder(isFlipped ? SelfwarePalette.statusVerified.opacity(0.6) : accentColor.opacity(0.45), lineWidth: 1)
                    )
                    .clipShape(RoundedRectangle(cornerRadius: 10))
                }
                .buttonStyle(.plain)
                .accessibilityLabel(isFlipped ? "Back: \(card.back)" : "Front: \(card.front)")
                .accessibilityIdentifier("sw.flashcard.flip.\(nodeId)")

                HStack(spacing: 8) {
                    ForEach(grades, id: \.grade) { entry in
                        Button {
                            SelfwareHaptics.tap()
                            let preReviewInputs = SelfwareFsrs5.buildCanonicalFlashcardReviewInputs(
                                record: card.rawRecord,
                                fallbackCardId: card.id,
                                rating: entry.grade,
                                stateCurrentDay: stateCurrentDay,
                                collection: collection,
                                stabilityField: stabilityField,
                                difficultyField: difficultyField,
                                dueField: dueField,
                                repsField: repsField,
                                lapsesField: lapsesField,
                                lastReviewField: lastReviewField
                            )
                            onReviewCard(preReviewInputs)
                            isFlipped = false
                            if cards.count > 1 {
                                currentIndex = (safeIdx + 1) % cards.count
                            }
                        } label: {
                            VStack(spacing: 2) {
                                Text("\(entry.grade)")
                                    .font(.caption2.monospaced().weight(.bold))
                                Text(entry.label)
                                    .font(.caption.weight(.semibold))
                            }
                            .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
                            .foregroundStyle(entry.color)
                            .background(entry.color.opacity(0.14))
                            .overlay(
                                RoundedRectangle(cornerRadius: 8)
                                    .strokeBorder(entry.color.opacity(0.5), lineWidth: 1)
                            )
                            .clipShape(RoundedRectangle(cornerRadius: 8))
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("Grade \(entry.label)")
                        .accessibilityIdentifier("sw.flashcard.grade.\(nodeId).\(entry.grade)")
                    }
                }
            }
        }
        .padding(14)
        .background(SelfwarePalette.panel)
        .overlay(
            RoundedRectangle(cornerRadius: 12)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 12))
    }
}
