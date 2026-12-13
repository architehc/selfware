import Foundation
import SelfwareCoreBridge
import SwiftUI

// MARK: - iOS 16+ Native Wrapping Flow Layout for 1-Tap Clarification Pills

/// Native SwiftUI `Layout` (iOS 16+ / macOS 14+) that wraps dynamic 1-tap option pills across
/// lines cleanly on compact viewports (375pt iPhone SE) and large Dynamic Type sizes.
public struct V44PillFlowLayout: Layout {
    public let horizontalSpacing: CGFloat
    public let verticalSpacing: CGFloat

    public init(horizontalSpacing: CGFloat = 8, verticalSpacing: CGFloat = 8) {
        self.horizontalSpacing = horizontalSpacing
        self.verticalSpacing = verticalSpacing
    }

    public func sizeThatFits(
        proposal: ProposedViewSize,
        subviews: Subviews,
        cache: inout ()
    ) -> CGSize {
        let maxWidth = proposal.width ?? .infinity
        let rows = computeRows(maxWidth: maxWidth, subviews: subviews)
        let totalHeight = rows.enumerated().reduce(CGFloat(0)) { acc, item in
            let rowHeight = item.element.map(\.size.height).max() ?? 0
            return acc + rowHeight + (item.offset > 0 ? verticalSpacing : 0)
        }
        let usedWidth = rows
            .map { row -> CGFloat in
                row.enumerated().reduce(CGFloat(0)) { acc, entry in
                    acc + entry.element.size.width + (entry.offset > 0 ? horizontalSpacing : 0)
                }
            }
            .max() ?? 0
        return CGSize(
            width: proposal.width ?? usedWidth,
            height: totalHeight
        )
    }

    public func placeSubviews(
        in bounds: CGRect,
        proposal: ProposedViewSize,
        subviews: Subviews,
        cache: inout ()
    ) {
        let rows = computeRows(maxWidth: bounds.width, subviews: subviews)
        var cursorY = bounds.minY
        for row in rows {
            var cursorX = bounds.minX
            let rowHeight = row.map(\.size.height).max() ?? 0
            for item in row {
                let cappedWidth = min(item.size.width, bounds.width)
                item.subview.place(
                    at: CGPoint(x: cursorX, y: cursorY + (rowHeight - item.size.height) / 2),
                    proposal: ProposedViewSize(width: cappedWidth, height: item.size.height)
                )
                cursorX += cappedWidth + horizontalSpacing
            }
            cursorY += rowHeight + verticalSpacing
        }
    }

    private func computeRows(
        maxWidth: CGFloat,
        subviews: Subviews
    ) -> [[(subview: LayoutSubview, size: CGSize)]] {
        var rows: [[(subview: LayoutSubview, size: CGSize)]] = []
        var currentRow: [(subview: LayoutSubview, size: CGSize)] = []
        var currentRowWidth: CGFloat = 0

        for subview in subviews {
            let measured = subview.sizeThatFits(
                ProposedViewSize(width: maxWidth.isFinite ? maxWidth : nil, height: nil)
            )
            let itemWidth = maxWidth.isFinite ? min(measured.width, maxWidth) : measured.width
            let nextWidth = currentRow.isEmpty ? itemWidth : currentRowWidth + horizontalSpacing + itemWidth
            if !currentRow.isEmpty && maxWidth.isFinite && nextWidth > maxWidth {
                rows.append(currentRow)
                currentRow = [(subview, CGSize(width: itemWidth, height: measured.height))]
                currentRowWidth = itemWidth
            } else {
                currentRow.append((subview, CGSize(width: itemWidth, height: measured.height)))
                currentRowWidth = nextWidth
            }
        }
        if !currentRow.isEmpty {
            rows.append(currentRow)
        }
        return rows
    }
}

// MARK: - v4.4 Clarification & Biometric Confirmation Sheet

/// Native SwiftUI sheet consuming Rust `ask_clarification` payloads:
/// - Standard mode (`!payload.isBiometricGated`): compact 1-tap dynamic option pills (`<= 4`).
/// - Critical mode (`payload.isBiometricGated`): fail-closed non-dismissible sheet requiring
///   hardware Face ID / Touch ID (`BiometricAuthenticating`) before executing the pending action.
public struct ClarificationSheetView: View {
    public let payload: VoiceClarificationPayload
    public let accentColor: Color
    public let biometricService: any BiometricAuthenticating
    public let scrollable: Bool
    public let onSelectOption: (String, BiometricApprovalProofModel?) -> Void
    public let onCancel: () -> Void

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @State private var selectedCriticalOption: String?
    @State private var isAuthenticating: Bool = false
    @State private var biometricErrorMessage: String?

    private static let criticalButtonFill = Color(red: 0.745, green: 0.071, blue: 0.235) // #BE123C (6.36:1 w/ white)

    public init(
        payload: VoiceClarificationPayload,
        accentColor: Color = SelfwarePalette.chromeAccent,
        biometricService: any BiometricAuthenticating = AppleBiometricGateService(),
        scrollable: Bool = true,
        onSelectOption: @escaping (String, BiometricApprovalProofModel?) -> Void,
        onCancel: @escaping () -> Void
    ) {
        self.payload = payload
        self.accentColor = accentColor
        self.biometricService = biometricService
        self.scrollable = scrollable
        self.onSelectOption = onSelectOption
        self.onCancel = onCancel
        self._selectedCriticalOption = State(initialValue: payload.options.first)
    }

    private var riskBadgeLevel: HonestStatusBadge.Level {
        switch payload.riskLevel.lowercased() {
        case "critical": return .blocked
        case "high", "medium": return .partial
        default: return .info
        }
    }

    private var riskBadgeLabel: String {
        if payload.isBiometricGated {
            return "CRITICAL · BIOMETRIC REQUIRED"
        }
        return "CLARIFY · \(payload.domain.uppercased())"
    }

    public var body: some View {
        Group {
            if scrollable {
                ScrollView {
                    sheetContentStack
                }
            } else {
                sheetContentStack
            }
        }
        .background(SelfwarePalette.panel.ignoresSafeArea())
        .interactiveDismissDisabled(payload.isBiometricGated || !payload.dismissible)
        .accessibilityIdentifier(
            payload.isBiometricGated ? "v44_biometric_clarification_sheet" : "v44_clarification_sheet"
        )
    }

    private var sheetContentStack: some View {
        VStack(alignment: .leading, spacing: 14) {
            headerRow

            Text(payload.question)
                .font(.headline.weight(.semibold))
                .foregroundStyle(SelfwarePalette.textPrimary)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier("v44_clarify_question")

            if payload.pendingTool != nil || payload.pendingTarget != nil || payload.isBiometricGated {
                contextSummaryCard
            }

            if payload.isBiometricGated {
                criticalBiometricSection
            } else {
                standardOptionPillsSection
            }
        }
        .padding(18)
    }

    // MARK: - Header

    private var headerRow: some View {
        HStack(alignment: .center, spacing: 10) {
            if payload.isBiometricGated {
                Image(systemName: "exclamationmark.shield.fill")
                    .font(.title3.weight(.bold))
                    .foregroundStyle(SelfwarePalette.statusBlockedInk)
                    .accessibilityHidden(true)
            } else {
                Image(systemName: "questionmark.circle.fill")
                    .font(.title3.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                    .accessibilityHidden(true)
            }

            HonestStatusBadge(riskBadgeLabel, level: riskBadgeLevel)
                .accessibilityIdentifier("v44_clarify_risk_badge")

            Spacer(minLength: 4)

            if payload.dismissible && !payload.isBiometricGated {
                Button(action: onCancel) {
                    Image(systemName: "xmark")
                        .font(.callout.weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textSecondary)
                        .frame(minWidth: 44, minHeight: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .reportHigTouchTarget(id: "v44_clarify_dismiss")
                .accessibilityIdentifier("v44_clarify_dismiss")
                .accessibilityLabel("Dismiss clarification")
                .accessibilityHint("Closes the clarification prompt without changes")
            }
        }
    }

    // MARK: - Context / Nonce Metadata Card

    private var contextSummaryCard: some View {
        VStack(alignment: .leading, spacing: 6) {
            if let tool = payload.pendingTool, !tool.isEmpty {
                metadataLine(label: "Pending Action", value: tool)
            }
            if let target = payload.pendingTarget, !target.isEmpty {
                metadataLine(label: "Target", value: target)
            }
            if payload.isBiometricGated {
                metadataLine(label: "Risk Tier", value: payload.riskLevel.uppercased())
                metadataLine(label: "Challenge Nonce", value: String(payload.confirmationNonce.prefix(20)))
                metadataLine(label: "Hardware Gate", value: biometricService.hardwarePostureIdentifier)
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(
            payload.isBiometricGated
                ? SelfwarePalette.statusBlocked.opacity(0.08)
                : SelfwarePalette.panelAlt
        )
        .overlay(
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .strokeBorder(
                    payload.isBiometricGated
                        ? SelfwarePalette.statusBlocked.opacity(0.45)
                        : SelfwarePalette.hairline,
                    lineWidth: 1
                )
        )
        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("v44_clarify_context_card")
    }

    private func metadataLine(label: String, value: String) -> some View {
        let isolatedValue = SelfwareBiDi.isolateLtr(value)
        return Group {
            if dynamicTypeSize.isAccessibilitySize {
                VStack(alignment: .leading, spacing: 2) {
                    Text(label)
                        .font(.caption)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                    Text(isolatedValue)
                        .font(.caption.monospaced().weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityLabel(value)
                }
            } else {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Text(label)
                        .font(.caption)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                    Spacer(minLength: 4)
                    Text(isolatedValue)
                        .font(.caption.monospaced().weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .lineLimit(2)
                        .multilineTextAlignment(.trailing)
                        .accessibilityLabel(value)
                }
            }
        }
    }

    // MARK: - Standard 1-Tap Dynamic Option Pills (<= 4)

    private var standardOptionPillsSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            if payload.options.isEmpty {
                Button {
                    onSelectOption("confirm", nil)
                } label: {
                    Text("Continue")
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(Color.white)
                        .frame(maxWidth: .infinity, minHeight: 48)
                        .background(SelfwarePalette.lightChromeAccentInkHex.swiftUIColor)
                        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("v44_clarify_pill_0")
                .accessibilityLabel("Continue")
            } else {
                V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                    ForEach(Array(payload.options.prefix(4).enumerated()), id: \.offset) { idx, option in
                        Button {
                            onSelectOption(option, nil)
                        } label: {
                            Text(SelfwareBiDi.isolateTechnicalTokens(in: option))
                                .font(.subheadline.monospaced().weight(idx == 0 ? .bold : .semibold))
                                .foregroundStyle(
                                    idx == 0
                                        ? SelfwarePalette.chromeAccentInk
                                        : SelfwarePalette.textPrimary
                                )
                                .padding(.horizontal, 14)
                                .padding(.vertical, 10)
                                .frame(minWidth: 44, minHeight: 44)
                                .background(
                                    idx == 0
                                        ? accentColor.opacity(0.14)
                                        : SelfwarePalette.panelAlt
                                )
                                .overlay(
                                    Capsule()
                                        .strokeBorder(
                                            idx == 0
                                                ? accentColor.opacity(0.75)
                                                : SelfwarePalette.hairline,
                                            lineWidth: idx == 0 ? 1.5 : 1
                                        )
                                )
                                .clipShape(Capsule())
                                .contentShape(Capsule())
                        }
                        .buttonStyle(.plain)
                        .reportHigTouchTarget(id: "v44_clarify_pill_\(idx)")
                        .accessibilityIdentifier("v44_clarify_pill_\(idx)")
                        .accessibilityLabel("Option \(idx + 1): \(option)")
                        .accessibilityHint("Double-tap to apply \(option)")
                    }
                }
            }

            HStack(spacing: 6) {
                Image(systemName: "lock.shield")
                    .font(.caption2)
                    .foregroundStyle(SelfwarePalette.statusVerifiedInk)
                    .accessibilityHidden(true)
                Text("Strictly on-device · \(SelfwareBiDi.isolateLtr("0 B cloud")) egress")
                    .font(.caption2.monospaced())
                    .foregroundStyle(SelfwarePalette.textMuted)
            }
        }
    }

    // MARK: - Critical / Biometric Gate Section (Fail-Closed)

    private var criticalBiometricSection: some View {
        VStack(alignment: .leading, spacing: 12) {
            if payload.options.count > 1 {
                Text("SELECT ACTION TO APPROVE")
                    .font(.caption.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)

                V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                    ForEach(Array(payload.options.prefix(4).enumerated()), id: \.offset) { idx, option in
                        let isSelected = (selectedCriticalOption == option)
                        Button {
                            selectedCriticalOption = option
                            biometricErrorMessage = nil
                        } label: {
                            HStack(spacing: 6) {
                                Image(systemName: isSelected ? "checkmark.circle.fill" : "circle")
                                    .font(.caption.weight(.bold))
                                Text(SelfwareBiDi.isolateTechnicalTokens(in: option))
                                    .font(.subheadline.monospaced().weight(isSelected ? .bold : .medium))
                            }
                            .foregroundStyle(
                                isSelected ? SelfwarePalette.statusBlockedInk : SelfwarePalette.textPrimary
                            )
                            .padding(.horizontal, 14)
                            .padding(.vertical, 10)
                            .frame(minWidth: 44, minHeight: 44)
                            .background(
                                isSelected
                                    ? SelfwarePalette.statusBlocked.opacity(0.14)
                                    : SelfwarePalette.panelAlt
                            )
                            .overlay(
                                Capsule()
                                    .strokeBorder(
                                        isSelected
                                            ? SelfwarePalette.statusBlocked
                                            : SelfwarePalette.hairline,
                                        lineWidth: isSelected ? 1.5 : 1
                                    )
                            )
                            .clipShape(Capsule())
                            .contentShape(Capsule())
                        }
                        .buttonStyle(.plain)
                        .reportHigTouchTarget(id: "v44_clarify_pill_\(idx)")
                        .accessibilityIdentifier("v44_clarify_pill_\(idx)")
                        .accessibilityLabel(option)
                        .accessibilityAddTraits(isSelected ? [.isSelected] : [])
                    }
                }
            }

            if let errorMessage = biometricErrorMessage {
                HStack(alignment: .top, spacing: 8) {
                    Image(systemName: "xmark.octagon.fill")
                        .font(.callout)
                        .foregroundStyle(SelfwarePalette.statusBlockedInk)
                    Text(errorMessage)
                        .font(.caption.monospaced())
                        .foregroundStyle(SelfwarePalette.statusBlockedInk)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(SelfwarePalette.statusBlocked.opacity(0.12))
                .overlay(
                    RoundedRectangle(cornerRadius: 8, style: .continuous)
                        .strokeBorder(SelfwarePalette.statusBlocked.opacity(0.5), lineWidth: 1)
                )
                .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                .accessibilityIdentifier("v44_biometric_error_banner")
            }

            Text(
                "Autonomous execution is blocked. Confirm with \(biometricService.availableModality.displayName) to sign a single-use hardware proof."
            )
            .font(.caption)
            .foregroundStyle(SelfwarePalette.textSecondary)
            .fixedSize(horizontal: false, vertical: true)

            Group {
                if dynamicTypeSize.isAccessibilitySize {
                    VStack(spacing: 10) {
                        biometricCancelButton
                        biometricConfirmButton
                    }
                } else {
                    HStack(spacing: 10) {
                        biometricCancelButton
                        biometricConfirmButton
                    }
                }
            }
        }
    }

    private var biometricCancelButton: some View {
        Button(action: onCancel) {
            Text("Cancel")
                .font(.subheadline.weight(.semibold))
                .foregroundStyle(SelfwarePalette.textPrimary)
                .frame(maxWidth: .infinity, minHeight: 48)
                .background(SelfwarePalette.panelAlt)
                .overlay(
                    RoundedRectangle(cornerRadius: 12, style: .continuous)
                        .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
                )
                .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(isAuthenticating)
        .reportHigTouchTarget(id: "v44_biometric_cancel")
        .accessibilityIdentifier("v44_biometric_cancel")
        .accessibilityLabel("Cancel critical action")
    }

    private var biometricConfirmButton: some View {
        Button {
            triggerBiometricConfirmation()
        } label: {
            HStack(spacing: 8) {
                if isAuthenticating {
                    ProgressView()
                        .tint(Color.white)
                } else {
                    Image(systemName: biometricService.availableModality.systemImageName)
                        .font(.callout.weight(.bold))
                }
                Text("Confirm with \(biometricService.availableModality.displayName)")
                    .font(.subheadline.weight(.bold))
                    .fixedSize(horizontal: false, vertical: true)
                    .multilineTextAlignment(.center)
            }
            .foregroundStyle(Color.white)
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            .frame(maxWidth: .infinity, minHeight: 48)
            .background(Self.criticalButtonFill)
            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(isAuthenticating)
        .reportHigTouchTarget(id: "v44_biometric_confirm")
        .accessibilityIdentifier("v44_biometric_confirm")
        .accessibilityLabel("Confirm critical action with \(biometricService.availableModality.displayName)")
        .accessibilityHint("Requires hardware biometric verification to proceed")
    }

    private func triggerBiometricConfirmation() {
        let chosenOption = selectedCriticalOption ?? payload.options.first ?? "confirm"
        let intentSummary = [
            payload.domain,
            payload.pendingTool ?? "clarification",
            payload.pendingTarget ?? "none",
            chosenOption,
        ].joined(separator: "|")

        isAuthenticating = true
        biometricErrorMessage = nil

        Task {
            do {
                let proof = try await biometricService.authenticate(
                    nonce: payload.confirmationNonce,
                    intentSummary: intentSummary,
                    localizedReason: payload.question,
                    allowPasscodeFallback: false
                )
                await MainActor.run {
                    isAuthenticating = false
                    onSelectOption(chosenOption, proof)
                }
            } catch {
                await MainActor.run {
                    isAuthenticating = false
                    // Fail closed: report honest error and never execute pending destructive action.
                    biometricErrorMessage = error.localizedDescription
                }
            }
        }
    }
}
