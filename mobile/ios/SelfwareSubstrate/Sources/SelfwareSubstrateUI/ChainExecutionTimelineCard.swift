import Foundation
import SelfwareCoreBridge
import SwiftUI

// MARK: - Bounded Multi-Step Chain Execution Timeline Card (1..3 Steps + Atomic HEAD~1 Rollback)

/// Compact timeline card rendered beneath `streamingMorphBanner` in `SelfwareSubstrateRootView`
/// showing bounded `1..=3` chained tool steps, resolved `$LAST_APP_ID` / `$LAST_WS_ID` pills,
/// per-step latency, honest verification badges, and a 1-tap atomic `HEAD~1` / pre-chain
/// snapshot rollback CTA.
public struct ChainExecutionTimelineCard: View {
    public let chain: ChainedVoiceDispatchResult
    public let accentColor: Color
    public let onAtomicRollback: (ChainedVoiceDispatchResult) -> Void
    public let onDismiss: () -> Void

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @ScaledMetric(relativeTo: .caption2) private var stepBadgeDiameter: CGFloat = 24
    @ScaledMetric(relativeTo: .caption2) private var stepConnectorHeight: CGFloat = 18
    @State private var isExpanded: Bool = true

    public init(
        chain: ChainedVoiceDispatchResult,
        accentColor: Color = SelfwarePalette.chromeAccent,
        onAtomicRollback: @escaping (ChainedVoiceDispatchResult) -> Void,
        onDismiss: @escaping () -> Void
    ) {
        self.chain = chain
        self.accentColor = accentColor
        self.onAtomicRollback = onAtomicRollback
        self.onDismiss = onDismiss
    }

    private var headerBadge: (label: String, level: HonestStatusBadge.Level) {
        switch chain.rollbackState {
        case .rollingBack:
            return ("ROLLING BACK...", .partial)
        case .rolledBack:
            return ("ROLLED BACK (HEAD~1)", .info)
        case .failed:
            return ("ROLLBACK FAILED", .blocked)
        case .available:
            if chain.pausedForClarification {
                return ("PAUSED · CLARIFY", .partial)
            }
            let total = max(chain.steps.count, chain.tools.count)
            let okCount = chain.steps.filter(\.ok).count
            if chain.ok {
                return ("CHAIN COMPLETE (\(okCount)/\(total))", .verified)
            }
            let failedStep = (chain.steps.firstIndex(where: { !$0.ok }) ?? 0) + 1
            return ("HALTED ON STEP \(failedStep)", .blocked)
        }
    }

    private var rollbackButtonLabel: String {
        if let wsTarget = chain.rollbackTargets.first(where: { $0.workspaceId != nil }) {
            let ref = wsTarget.targetRef ?? "HEAD~1"
            return "Rollback (\(SelfwareBiDi.isolateLtr(ref)))"
        }
        return "Rollback (\(SelfwareBiDi.isolateLtr("HEAD~1")))"
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            headerRow

            if isExpanded {
                VStack(alignment: .leading, spacing: 8) {
                    ForEach(Array(chain.steps.prefix(3).enumerated()), id: \.element.id) { idx, step in
                        stepRow(
                            step: step,
                            displayNumber: idx + 1,
                            isLast: idx == min(chain.steps.count, 3) - 1
                        )
                    }
                }
                .accessibilityElement(children: .contain)
                .accessibilityIdentifier("chain_steps_list")

                if chain.canRollback {
                    rollbackFooter
                }
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(SelfwarePalette.panel.opacity(0.98))
        .overlay(
            RoundedRectangle(cornerRadius: 14, style: .continuous)
                .strokeBorder(accentColor.opacity(0.45), lineWidth: 1.2)
        )
        .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
        .shadow(color: Color.black.opacity(0.10), radius: 8, y: 3)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("chain_execution_timeline_card")
    }

    // MARK: - Header Row

    private var headerRow: some View {
        HStack(alignment: .center, spacing: 6) {
            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 4) {
                HonestStatusBadge(headerBadge.label, level: headerBadge.level)
                    .accessibilityIdentifier("chain_status_badge")

                HonestStatusBadge(
                    "\(chain.cloudEgressBytes) B CLOUD",
                    level: chain.cloudEgressBytes == 0 ? .verified : .blocked
                )
                .accessibilityIdentifier("chain_egress_badge")
            }
            .frame(maxWidth: .infinity, alignment: .leading)

            Button {
                withAnimation(.easeInOut(duration: 0.2)) {
                    isExpanded.toggle()
                }
            } label: {
                Image(systemName: isExpanded ? "chevron.up" : "chevron.down")
                    .font(.caption.weight(.bold))
                    .foregroundStyle(SelfwarePalette.textSecondary)
                    .frame(minWidth: 44, minHeight: 44)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .reportHigTouchTarget(id: "chain_expand_toggle")
            .accessibilityIdentifier("chain_expand_toggle")
            .accessibilityLabel(isExpanded ? "Collapse chain timeline" : "Expand chain timeline")

            Button(action: onDismiss) {
                Image(systemName: "xmark")
                    .font(.caption.weight(.bold))
                    .foregroundStyle(SelfwarePalette.textSecondary)
                    .frame(minWidth: 44, minHeight: 44)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .reportHigTouchTarget(id: "chain_dismiss_btn")
            .accessibilityIdentifier("chain_dismiss_btn")
            .accessibilityLabel("Dismiss chain execution summary")
        }
    }

    // MARK: - Per-Step Timeline Row

    private func stepRow(step: ChainStepOutcome, displayNumber: Int, isLast: Bool) -> some View {
        let iconName: String
        let iconColor: Color
        if step.status == "paused_clarification" {
            iconName = "pause.circle.fill"
            iconColor = SelfwarePalette.statusPartialInk
        } else if step.ok && step.status == "ok" {
            iconName = "checkmark.circle.fill"
            iconColor = SelfwarePalette.statusVerifiedInk
        } else {
            iconName = "xmark.circle.fill"
            iconColor = SelfwarePalette.statusBlockedInk
        }

        return HStack(alignment: .top, spacing: 10) {
            VStack(spacing: 2) {
                ZStack {
                    Circle()
                        .fill(iconColor.opacity(0.16))
                    Text(SelfwareBiDi.isolateLtr("\(displayNumber)"))
                        .font(.caption2.monospaced().weight(.bold))
                        .foregroundStyle(iconColor)
                        .lineLimit(1)
                        .minimumScaleFactor(0.75)
                }
                .frame(width: max(24, stepBadgeDiameter), height: max(24, stepBadgeDiameter))
                if !isLast {
                    Rectangle()
                        .fill(SelfwarePalette.hairline)
                        .frame(width: 2, height: max(18, stepConnectorHeight))
                }
            }

            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 6) {
                    Text(SelfwareBiDi.isolateLtr(step.tool))
                        .font(.caption.monospaced().weight(.bold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .lineLimit(1)

                    if step.fastPath {
                        Text("FAST")
                            .font(.caption2.monospaced().weight(.bold))
                            .foregroundStyle(SelfwarePalette.statusVerifiedInk)
                            .padding(.horizontal, 5)
                            .padding(.vertical, 2)
                            .background(SelfwarePalette.statusVerified.opacity(0.14))
                            .clipShape(RoundedRectangle(cornerRadius: 4, style: .continuous))
                    }

                    Spacer(minLength: 4)

                    if let ms = step.elapsedMs {
                        let rawLatency = ms < 1.0 ? "<1 ms" : "\(Int(ms.rounded())) ms"
                        Text(SelfwareBiDi.isolateLtr(rawLatency))
                            .font(.caption2.monospaced())
                            .foregroundStyle(SelfwarePalette.textMuted)
                            .accessibilityIdentifier("chain_step_latency_\(step.stepIndex)")
                            .accessibilityLabel(rawLatency)
                    }

                    Image(systemName: iconName)
                        .font(.callout)
                        .foregroundStyle(iconColor)
                        .accessibilityLabel("Step \(displayNumber) status: \(step.status)")
                }

                placeholderAndTargetPills(for: step)

                if let newVersion = step.newVersion {
                    Text("Updated to \(SelfwareBiDi.isolateLtr("v\(newVersion)"))\(step.appliedChanges.isEmpty ? "" : " · \(SelfwareBiDi.isolateTechnicalTokens(in: step.appliedChanges.joined(separator: ", ")))")")
                        .font(.caption2.monospaced())
                        .foregroundStyle(SelfwarePalette.textSecondary)
                        .fixedSize(horizontal: false, vertical: true)
                } else if let errCode = step.errorCode, !errCode.isEmpty {
                    Text("Error: \(SelfwareBiDi.isolateLtr(errCode))")
                        .font(.caption2.monospaced())
                        .foregroundStyle(SelfwarePalette.statusBlockedInk)
                }
            }
        }
        .padding(8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(SelfwarePalette.panelAlt)
        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("chain_step_row_\(step.stepIndex)")
    }

    @ViewBuilder
    private func placeholderAndTargetPills(for step: ChainStepOutcome) -> some View {
        let pills = resolvedPlaceholderBadges(for: step)
        if !pills.isEmpty {
            V44PillFlowLayout(horizontalSpacing: 6, verticalSpacing: 4) {
                ForEach(Array(pills.enumerated()), id: \.offset) { idx, pill in
                    Text(SelfwareBiDi.isolateLtr(pill))
                        .font(.caption2.monospaced().weight(.semibold))
                        .foregroundStyle(SelfwarePalette.chromeAccentInk)
                        .padding(.horizontal, 7)
                        .padding(.vertical, 3)
                        .background(SelfwarePalette.chromeAccent.opacity(0.12))
                        .overlay(
                            Capsule()
                                .strokeBorder(SelfwarePalette.chromeAccent.opacity(0.45), lineWidth: 1)
                        )
                        .clipShape(Capsule())
                        .accessibilityIdentifier("chain_step_placeholder_\(step.stepIndex)_\(idx)")
                        .accessibilityLabel(pill)
                }
            }
        }
    }

    private func resolvedPlaceholderBadges(for step: ChainStepOutcome) -> [String] {
        var badges: [String] = []
        let appTarget = step.appId ?? chain.lastAppId
        let wsTarget = step.workspaceId ?? chain.lastWsId

        for placeholder in step.substitutedPlaceholders {
            if placeholder == "$LAST_APP_ID", let appTarget {
                badges.append("$LAST_APP_ID → \(appTarget)")
            } else if placeholder == "$LAST_WS_ID", let wsTarget {
                badges.append("$LAST_WS_ID → \(wsTarget)")
            } else {
                badges.append(placeholder)
            }
        }
        if badges.isEmpty {
            if let appId = step.appId, !appId.isEmpty {
                badges.append("app: \(appId)")
            }
            if let wsId = step.workspaceId, !wsId.isEmpty {
                badges.append("ws: \(wsId)")
            }
        }
        return badges
    }

    // MARK: - 1-Tap Atomic Rollback Footer

    @ViewBuilder
    private var rollbackFooter: some View {
        switch chain.rollbackState {
        case .available:
            Button {
                onAtomicRollback(chain)
            } label: {
                Group {
                    if dynamicTypeSize.isAccessibilitySize {
                        VStack(alignment: .leading, spacing: 4) {
                            HStack(spacing: 8) {
                                Image(systemName: "arrow.uturn.backward.circle.fill")
                                    .font(.callout.weight(.semibold))
                                Text(rollbackButtonLabel)
                                    .font(.subheadline.weight(.bold))
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                            Text("Pre-chain snapshot")
                                .font(.caption2.monospaced())
                                .foregroundStyle(SelfwarePalette.statusPartialInk.opacity(0.9))
                        }
                    } else {
                        HStack(spacing: 8) {
                            Image(systemName: "arrow.uturn.backward.circle.fill")
                                .font(.callout.weight(.semibold))
                            Text(rollbackButtonLabel)
                                .font(.subheadline.weight(.bold))
                                .lineLimit(1)
                                .minimumScaleFactor(0.85)
                            Spacer(minLength: 4)
                            Text("Pre-chain snapshot")
                                .font(.caption2.monospaced())
                                .foregroundStyle(SelfwarePalette.statusPartialInk.opacity(0.9))
                                .lineLimit(1)
                                .minimumScaleFactor(0.85)
                        }
                    }
                }
                .foregroundStyle(SelfwarePalette.statusPartialInk)
                .padding(.horizontal, 12)
                .padding(.vertical, 8)
                .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                .background(SelfwarePalette.statusPartial.opacity(0.14))
                .overlay(
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .strokeBorder(SelfwarePalette.statusPartial.opacity(0.65), lineWidth: 1.2)
                )
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .reportHigTouchTarget(id: "chain_atomic_rollback_btn")
            .accessibilityIdentifier("chain_atomic_rollback_btn")
            .accessibilityLabel("Atomically roll back chained changes to pre-chain snapshot")
            .accessibilityHint("Restores every workspace and micro-app modified by this chain")

        case .rollingBack:
            HStack(spacing: 8) {
                ProgressView()
                Text("Restoring pre-chain snapshot...")
                    .font(.caption.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.statusPartialInk)
            }
            .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
            .padding(.horizontal, 12)
            .background(SelfwarePalette.statusPartial.opacity(0.10))
            .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            .accessibilityIdentifier("chain_rollback_progress")

        case .rolledBack(let summary):
            HStack(spacing: 8) {
                Image(systemName: "checkmark.shield.fill")
                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                Text(summary)
                    .font(.caption.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .padding(10)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(SelfwarePalette.chromeAccent.opacity(0.10))
            .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            .accessibilityIdentifier("chain_rollback_summary")

        case .failed(let message):
            VStack(alignment: .leading, spacing: 8) {
                Text(message)
                    .font(.caption.monospaced())
                    .foregroundStyle(SelfwarePalette.statusBlockedInk)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("chain_rollback_error")
                Button("Retry \(rollbackButtonLabel)") {
                    onAtomicRollback(chain)
                }
                .font(.caption.weight(.bold))
                .foregroundStyle(SelfwarePalette.statusBlockedInk)
                .frame(maxWidth: .infinity, minHeight: 44)
                .background(SelfwarePalette.statusBlocked.opacity(0.12))
                .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                .buttonStyle(.plain)
                .accessibilityIdentifier("chain_atomic_rollback_btn")
            }
        }
    }
}

// MARK: - Reusable Honest ML-DSA-65 Workspace Commit Badge (WorkspaceScmView Hook)

/// Honest post-quantum signature badge for `WorkspaceScmView` commit rows (AGENTS.md Rule 3:
/// never renders green `.verified` until cryptographic chain verification succeeds).
public struct WorkspaceCommitPqBadgeView: View {
    public let commitIdPrefix: String
    public let pqSigned: Bool
    public let verification: WorkspacePqChainVerificationModel?
    public let verificationError: String?

    public init(
        commitIdPrefix: String,
        pqSigned: Bool,
        verification: WorkspacePqChainVerificationModel? = nil,
        verificationError: String? = nil
    ) {
        self.commitIdPrefix = commitIdPrefix
        self.pqSigned = pqSigned
        self.verification = verification
        self.verificationError = verificationError
    }

    public var body: some View {
        Group {
            if verificationError != nil || verification?.valid == false {
                HonestStatusBadge("CHAIN TAMPER DETECTED", level: .blocked)
            } else if pqSigned && verification?.valid == true {
                HonestStatusBadge("ML-DSA-65 VERIFIED", level: .verified)
            } else if pqSigned {
                HonestStatusBadge("ML-DSA-65 SIGNED · UNVERIFIED", level: .partial)
            } else {
                HonestStatusBadge("UNSIGNED (v1)", level: .info)
            }
        }
        .accessibilityIdentifier("commit_pq_badge_\(commitIdPrefix)")
    }
}
