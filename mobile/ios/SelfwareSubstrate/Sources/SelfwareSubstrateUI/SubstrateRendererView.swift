import SelfwareCoreBridge
import SwiftUI

/// Native 120 Hz declarative SwiftUI renderer for versioned `MicroAppBundle` trees.
/// Renders all 15 `UiNodeKind` primitives directly with SwiftUI + Metal (no WebView or dynamic JS/JIT).
public struct SubstrateRendererView: View {
    public let bundle: MicroAppBundle
    @Binding public var appState: [String: String]
    public let onAction: (String, [String: String]) -> Void
    public let onVoicePrompt: (String) -> Void
    public let onRollback: (String) -> Void

    public init(
        bundle: MicroAppBundle,
        appState: Binding<[String: String]>,
        onAction: @escaping (String, [String: String]) -> Void,
        onVoicePrompt: @escaping (String) -> Void,
        onRollback: @escaping (String) -> Void
    ) {
        self.bundle = bundle
        self._appState = appState
        self.onAction = onAction
        self.onVoicePrompt = onVoicePrompt
        self.onRollback = onRollback
    }

    public var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                headerBanner
                UiNodeView(
                    node: bundle.ui,
                    depth: 0,
                    appState: $appState,
                    onAction: onAction,
                    onVoicePrompt: onVoicePrompt
                )
            }
            .padding(16)
        }
        .background(SelfwarePalette.canvas.ignoresSafeArea())
        .navigationTitle(bundle.name)
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                Button {
                    onRollback(bundle.appId)
                } label: {
                    Label("Undo / Rollback Version", systemImage: "arrow.uturn.backward.circle.fill")
                }
                .disabled(!bundle.canRollback)
                .tint(SelfwarePalette.phiAmber)
                .accessibilityLabel("Undo or Rollback Micro-App Version")
                .accessibilityHint(
                    bundle.canRollback
                        ? "Atomically reverts \(bundle.name) from version \(bundle.version) to the previous encrypted snapshot."
                        : "No earlier snapshot is available to roll back."
                )
            }
        }
    }

    private var headerBanner: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .firstTextBaseline) {
                Text(bundle.name)
                    .font(.headline)
                    .foregroundStyle(SelfwarePalette.textPrimary)
                Spacer()
                HonestStatusBadge("v\(bundle.version)", level: .info)
            }
            if !bundle.summary.isEmpty {
                Text(bundle.summary)
                    .font(.subheadline)
                    .foregroundStyle(SelfwarePalette.textSecondary)
            }
            if bundle.canRollback {
                Button {
                    onRollback(bundle.appId)
                } label: {
                    HStack(spacing: 6) {
                        Image(systemName: "arrow.uturn.backward")
                        Text("Undo / Rollback to v\(bundle.previousVersions.last ?? max(1, bundle.version - 1))")
                    }
                    .font(.caption.monospaced().weight(.medium))
                    .foregroundStyle(SelfwarePalette.phiAmber)
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Rollback \(bundle.name) to previous version")
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(SelfwarePalette.panel)
        .overlay(
            RoundedRectangle(cornerRadius: 10)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 10))
    }
}

/// Recursive renderer for a single `UiNode` (bounded to depth 24 for stack safety).
public struct UiNodeView: View {
    public static let maxRenderDepth = 24

    public let node: UiNode
    public let depth: Int
    @Binding public var appState: [String: String]
    public let onAction: (String, [String: String]) -> Void
    public let onVoicePrompt: (String) -> Void

    public init(
        node: UiNode,
        depth: Int = 0,
        appState: Binding<[String: String]>,
        onAction: @escaping (String, [String: String]) -> Void,
        onVoicePrompt: @escaping (String) -> Void
    ) {
        self.node = node
        self.depth = depth
        self._appState = appState
        self.onAction = onAction
        self.onVoicePrompt = onVoicePrompt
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
                ForEach(node.children) { child in
                    UiNodeView(
                        node: child,
                        depth: depth + 1,
                        appState: $appState,
                        onAction: onAction,
                        onVoicePrompt: onVoicePrompt
                    )
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)

        case .hStack:
            HStack(alignment: .top, spacing: CGFloat(node.spacing ?? 10)) {
                ForEach(node.children) { child in
                    UiNodeView(
                        node: child,
                        depth: depth + 1,
                        appState: $appState,
                        onAction: onAction,
                        onVoicePrompt: onVoicePrompt
                    )
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)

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
                ForEach(node.children) { child in
                    UiNodeView(
                        node: child,
                        depth: depth + 1,
                        appState: $appState,
                        onAction: onAction,
                        onVoicePrompt: onVoicePrompt
                    )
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
            .accessibilityElement(children: .contain)
            .accessibilityLabel(node.title ?? "Card")

        case .text:
            Text(node.text ?? node.title ?? "")
                .font(.body)
                .foregroundStyle(SelfwarePalette.textPrimary)
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityLabel(node.text ?? node.title ?? "")

        case .markdown:
            markdownView(node.text ?? "")

        case .metric:
            metricView

        case .lineChart:
            SubstrateLineChartView(title: node.title, unit: node.unit, points: node.points)

        case .list:
            listView

        case .table:
            tableView

        case .form:
            formView

        case .textInput:
            textInputView

        case .toggle:
            toggleView

        case .button:
            buttonView

        case .timer:
            SubstrateTimerView(
                title: node.title ?? "Timer",
                initialSeconds: max(1, node.durationSeconds ?? 60)
            )

        case .voicePromptButton:
            voicePromptButtonView
        }
    }

    // MARK: - Individual Native Widget Renderers

    private func markdownView(_ source: String) -> some View {
        let attributed: AttributedString = (try? AttributedString(
            markdown: source,
            options: AttributedString.MarkdownParsingOptions(interpretedSyntax: .inlineOnlyPreservingWhitespace)
        )) ?? AttributedString(source)

        return Text(attributed)
            .font(.body)
            .foregroundStyle(SelfwarePalette.textPrimary)
            .tint(SelfwarePalette.phiAmber)
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityLabel(source)
    }

    private var metricView: some View {
        VStack(alignment: .leading, spacing: 4) {
            if let title = node.title {
                Text(title.uppercased())
                    .font(.caption.monospaced())
                    .foregroundStyle(SelfwarePalette.textMuted)
            }
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                Text(node.value ?? "—")
                    .font(.title2.monospaced().weight(.bold))
                    .monospacedDigit()
                    .foregroundStyle(SelfwarePalette.textPrimary)
                if let unit = node.unit, !unit.isEmpty {
                    Text(unit)
                        .font(.caption.monospaced())
                        .foregroundStyle(SelfwarePalette.textSecondary)
                }
            }
            if let delta = node.delta, !delta.isEmpty {
                Text(delta)
                    .font(.caption.monospaced())
                    .foregroundStyle(
                        delta.hasPrefix("-") ? SelfwarePalette.statusBlocked : SelfwarePalette.statusVerified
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
        .accessibilityValue("\(node.value ?? "none") \(node.unit ?? "") \(node.delta ?? "")")
    }

    private var listView: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let title = node.title, !title.isEmpty {
                Text(title)
                    .font(.headline)
                    .foregroundStyle(SelfwarePalette.textPrimary)
            }
            VStack(spacing: 0) {
                ForEach(Array(node.items.enumerated()), id: \.element.id) { idx, item in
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
                    if idx < node.items.count - 1 {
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

    private var tableView: some View {
        VStack(alignment: .leading, spacing: 8) {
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
                    ForEach(Array(node.rows.enumerated()), id: \.offset) { _, row in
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
            ForEach(node.children) { child in
                UiNodeView(
                    node: child,
                    depth: depth + 1,
                    appState: $appState,
                    onAction: onAction,
                    onVoicePrompt: onVoicePrompt
                )
            }
            if let action = node.action, !action.isEmpty {
                Button {
                    onAction(action, appState)
                } label: {
                    Text(node.text ?? "Submit")
                        .font(.callout.weight(.semibold))
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 10)
                }
                .buttonStyle(.borderedProminent)
                .tint(SelfwarePalette.phiAmber)
                .accessibilityLabel(node.text ?? "Submit form")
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

    private var textInputView: some View {
        let key = node.stateKey ?? node.id
        let binding = Binding<String>(
            get: { appState[key] ?? node.value ?? "" },
            set: { appState[key] = $0 }
        )
        return VStack(alignment: .leading, spacing: 6) {
            if let title = node.title, !title.isEmpty {
                Text(title)
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textSecondary)
            }
            TextField(node.placeholder ?? "Enter value", text: binding)
                .textFieldStyle(.roundedBorder)
                .font(.body)
                .accessibilityLabel(node.title ?? node.placeholder ?? "Text Input")
        }
    }

    private var toggleView: some View {
        let key = node.stateKey ?? node.id
        let binding = Binding<Bool>(
            get: {
                let raw = (appState[key] ?? node.value ?? "false").lowercased()
                return raw == "true" || raw == "1" || raw == "yes"
            },
            set: { newValue in
                appState[key] = newValue ? "true" : "false"
                if let action = node.action {
                    onAction(action, appState)
                }
            }
        )
        return Toggle(isOn: binding) {
            Text(node.title ?? node.text ?? "Toggle")
                .font(.body)
                .foregroundStyle(SelfwarePalette.textPrimary)
        }
        .tint(SelfwarePalette.phiAmber)
        .padding(10)
        .background(SelfwarePalette.panelAlt)
        .clipShape(RoundedRectangle(cornerRadius: 8))
        .accessibilityLabel(node.title ?? "Toggle")
    }

    private var buttonView: some View {
        Button {
            onAction(node.action ?? node.id, appState)
        } label: {
            Text(node.title ?? node.text ?? "Run Action")
                .font(.callout.weight(.semibold))
                .frame(maxWidth: .infinity)
                .padding(.vertical, 10)
        }
        .buttonStyle(.borderedProminent)
        .tint(SelfwarePalette.phiAmber)
        .accessibilityLabel(node.title ?? node.text ?? "Action Button")
    }

    private var voicePromptButtonView: some View {
        let prompt = node.prompt ?? node.text ?? node.title ?? "Modify this micro-app"
        return Button {
            onVoicePrompt(prompt)
        } label: {
            HStack(spacing: 8) {
                Image(systemName: "waveform.circle.fill")
                    .font(.title3)
                VStack(alignment: .leading, spacing: 2) {
                    Text(node.title ?? "Speak to Modify")
                        .font(.callout.weight(.semibold))
                    Text(prompt)
                        .font(.caption)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                        .lineLimit(2)
                }
                Spacer()
            }
            .padding(12)
            .frame(maxWidth: .infinity)
            .foregroundStyle(SelfwarePalette.textPrimary)
            .background(SelfwarePalette.phiAmber.opacity(0.18))
            .overlay(
                RoundedRectangle(cornerRadius: 10)
                    .strokeBorder(SelfwarePalette.phiAmber, lineWidth: 1)
            )
            .clipShape(RoundedRectangle(cornerRadius: 10))
        }
        .buttonStyle(.plain)
        .accessibilityLabel("On-Device Voice Prompt: \(node.title ?? prompt)")
        .accessibilityHint("Starts 100 percent on-device voice guidance with this prompt.")
    }
}

// MARK: - Native SwiftUI Path LineChart (120 Hz Metal-Backed)

private struct SubstrateLineChartView: View {
    let title: String?
    let unit: String?
    let points: [UiChartPoint]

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
                    Text("\(String(format: "%.1f", last.value)) \(unit ?? "")")
                        .font(.caption.monospaced().weight(.semibold))
                        .foregroundStyle(SelfwarePalette.phiAmber)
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
                        // Horizontal gridlines
                        Path { grid in
                            for step in 0...3 {
                                let y = inset + (height - inset * 2) * CGFloat(step) / 3.0
                                grid.move(to: CGPoint(x: 0, y: y))
                                grid.addLine(to: CGPoint(x: width, y: y))
                            }
                        }
                        .stroke(SelfwarePalette.hairline, style: StrokeStyle(lineWidth: 1, dash: [3, 3]))

                        // Plotted series path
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
                        .stroke(SelfwarePalette.phiAmber, style: StrokeStyle(lineWidth: 2.5, lineCap: .round, lineJoin: .round))

                        // Point markers
                        ForEach(Array(points.enumerated()), id: \.element.id) { index, point in
                            let x = width * CGFloat(index) / CGFloat(max(points.count - 1, 1))
                            let normalized = (point.value - minVal) / span
                            let y = (height - inset) - CGFloat(normalized) * (height - inset * 2)
                            Circle()
                                .fill(SelfwarePalette.phiGold)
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

// MARK: - Interactive Native Countdown Timer Widget

private struct SubstrateTimerView: View {
    let title: String
    let initialSeconds: Int

    @State private var remainingSeconds: Int
    @State private var isRunning: Bool = false

    private let ticker = Timer.publish(every: 1, on: .main, in: .common).autoconnect()

    init(title: String, initialSeconds: Int) {
        self.title = title
        self.initialSeconds = initialSeconds
        self._remainingSeconds = State(initialValue: initialSeconds)
    }

    var body: some View {
        HStack {
            VStack(alignment: .leading, spacing: 4) {
                Text(title)
                    .font(.caption.monospaced())
                    .foregroundStyle(SelfwarePalette.textSecondary)
                Text(formattedTime)
                    .font(.title.monospaced().weight(.bold))
                    .monospacedDigit()
                    .foregroundStyle(remainingSeconds == 0 ? SelfwarePalette.statusVerified : SelfwarePalette.textPrimary)
            }
            Spacer()
            HStack(spacing: 8) {
                Button(isRunning ? "Pause" : "Start") {
                    if remainingSeconds == 0 { remainingSeconds = initialSeconds }
                    isRunning.toggle()
                }
                .buttonStyle(.borderedProminent)
                .tint(SelfwarePalette.phiAmber)

                Button("Reset") {
                    isRunning = false
                    remainingSeconds = initialSeconds
                }
                .buttonStyle(.bordered)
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
            } else {
                isRunning = false
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("\(title) timer")
        .accessibilityValue(formattedTime)
    }

    private var formattedTime: String {
        let minutes = remainingSeconds / 60
        let seconds = remainingSeconds % 60
        return String(format: "%02d:%02d", minutes, seconds)
    }
}
