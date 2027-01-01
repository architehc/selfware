import Foundation
import SelfwareCoreBridge
import SwiftUI

/// Concrete 1-tap corrective recovery action surfaced inside `ForgivingActionReceiptBar`
/// following Google Material / Google PAIR (People + AI Research) Forgiving UX principles.
public enum ForgivingRecoveryAction: String, Equatable, Sendable {
    case none
    case undoLastChange
    case retryLastPrompt
    case editLastPrompt
    case openRecovery
    case openModels
}

/// Plain-language, zero-blame feedback banner model separating calm guidance from raw technical errors.
public struct ForgivingFeedbackBannerModel: Equatable, Sendable {
    public let title: String
    public let message: String
    public let level: HonestStatusBadge.Level
    public let primaryAction: ForgivingRecoveryAction
    public let primaryActionLabel: String?
    public let secondaryAction: ForgivingRecoveryAction
    public let secondaryActionLabel: String?
    public let toolBadge: String?
    public let preservePrompt: Bool

    public init(
        title: String,
        message: String,
        level: HonestStatusBadge.Level,
        primaryAction: ForgivingRecoveryAction = .none,
        primaryActionLabel: String? = nil,
        secondaryAction: ForgivingRecoveryAction = .none,
        secondaryActionLabel: String? = nil,
        toolBadge: String? = nil,
        preservePrompt: Bool = true
    ) {
        self.title = title
        self.message = message
        self.level = level
        self.primaryAction = primaryAction
        self.primaryActionLabel = primaryActionLabel
        self.secondaryAction = secondaryAction
        self.secondaryActionLabel = secondaryActionLabel
        self.toolBadge = toolBadge
        self.preservePrompt = preservePrompt
    }
}

/// Translates raw Rust/Swift errors, cancellations, and completed tool receipts into calm,
/// blame-free guidance with 1-tap recovery actions (1:1 parity with Android `ForgivingUxKit.kt`).
public enum ForgivingUxFeedbackTranslator {
    public static func friendlyToolLabel(_ toolName: String?) -> String {
        switch toolName?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "check_privacy_ledger": return "Checked Privacy Ledger"
        case "create_micro_app": return "Built Offline Micro-App"
        case "edit_micro_app", "edit_micro_app_direct": return "Updated Micro-App"
        case "run_micro_app_action": return "Ran App Action"
        case "rollback_micro_app": return "Restored Previous Snapshot"
        case "probe_device_and_models", "diagnose_hardware": return "Checked Device Hardware"
        case "query_vault_records": return "Searched Encrypted Vault"
        case "workspace_code_file": return "Updated Workspace File"
        case "workspace_scm_control": return "Updated Workspace History"
        case "device_interface_bridge", "request_foreground_consent": return "Checked Hardware Bridge"
        case "pair_lan_node": return "Prepared Local LAN Pairing"
        case "clean_model_cache": return "Checked Model Storage"
        case "download_model", "manage_model_download": return "Prepared Model Download"
        case "ask_clarification": return "Needs Your Choice"
        case "none_safety_abstained": return "Paused for Safety"
        case .none, "": return "Completed Locally"
        case let other?:
            return other
                .replacingOccurrences(of: "_", with: " ")
                .capitalized
        }
    }

    public static func translate(
        rawMessage: String?,
        isError: Bool,
        isCancelled: Bool = false,
        lastToolName: String? = nil,
        canUndo: Bool = false,
        hasLastPrompt: Bool = false,
        cloudEgressBytes: UInt64 = 0
    ) -> ForgivingFeedbackBannerModel? {
        let cleaned = rawMessage?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if cleaned.isEmpty && !isCancelled && (!canUndo || (lastToolName ?? "").isEmpty) {
            return nil
        }
        let lower = cleaned.lowercased()

        if isCancelled || lower.contains("cancel") {
            return ForgivingFeedbackBannerModel(
                title: "Stopped — nothing was changed",
                message: "Your previous state is intact and your instruction is saved so you can tweak or retry anytime.",
                level: .info,
                primaryAction: hasLastPrompt ? .editLastPrompt : .none,
                primaryActionLabel: hasLastPrompt ? "Edit Prompt" : nil,
                secondaryAction: hasLastPrompt ? .retryLastPrompt : .none,
                secondaryActionLabel: hasLastPrompt ? "Try Again" : nil,
                preservePrompt: true
            )
        }

        if !isError {
            let badge: String?
            if let tool = lastToolName, !tool.isEmpty {
                badge = "\(friendlyToolLabel(tool)) · \(cloudEgressBytes)\u{00A0}B Cloud"
            } else {
                badge = nil
            }
            return ForgivingFeedbackBannerModel(
                title: canUndo ? "Done — reversible anytime" : "Done locally",
                message: cleaned.isEmpty ? "Your change is saved locally on this device." : cleaned,
                level: .verified,
                primaryAction: canUndo ? .undoLastChange : .none,
                primaryActionLabel: canUndo ? "Undo" : nil,
                toolBadge: badge,
                preservePrompt: false
            )
        }

        if lower.contains("rollback_recovery_pending") || lower.contains("recovery_pending") {
            return ForgivingFeedbackBannerModel(
                title: "Finish restoring a paused backup first",
                message: "An earlier update was interrupted safely. Complete recovery before making new edits so no data is lost.",
                level: .partial,
                primaryAction: .openRecovery,
                primaryActionLabel: "Open Recovery",
                preservePrompt: true
            )
        }

        if lower.contains("oom_preflight_refused") || lower.contains("insufficient ram") || lower.contains("jetsam") {
            return ForgivingFeedbackBannerModel(
                title: "Not enough free memory for that model",
                message: "Nothing crashed — this device kept your workspace safe by stopping before loading a heavy model. Try a lighter local model.",
                level: .partial,
                primaryAction: .openModels,
                primaryActionLabel: "Choose Lighter Model",
                preservePrompt: true
            )
        }

        if lower.contains("ssrf") || lower.contains("air-gap") || lower.contains("network") || lower.contains("egress") {
            return ForgivingFeedbackBannerModel(
                title: "Kept offline for your privacy",
                message: "Nothing was sent over the network (0 B cloud). Only local device actions and private LAN pairing are allowed here.",
                level: .info,
                primaryAction: hasLastPrompt ? .editLastPrompt : .none,
                primaryActionLabel: hasLastPrompt ? "Edit Prompt" : nil,
                preservePrompt: true
            )
        }

        if lower.contains("approval_binding_mismatch") || lower.contains("approval_expired") || lower.contains("op_generation") {
            return ForgivingFeedbackBannerModel(
                title: "That confirmation expired safely",
                message: "Something changed on this device while waiting, so nothing ran. Tap Try Again to review a fresh confirmation card.",
                level: .partial,
                primaryAction: hasLastPrompt ? .retryLastPrompt : .none,
                primaryActionLabel: hasLastPrompt ? "Try Again" : nil,
                preservePrompt: true
            )
        }

        if lower.contains("schema_validation_failed")
            || lower.contains("malformed_syntax")
            || lower.contains("malformed functiongemma")
            || lower.contains("syntaxerror")
            || lower.contains("central policy gate blocked")
            || lower.contains("unknown_intent")
            || lower.contains("selfwarecoreerror")
        {
            return ForgivingFeedbackBannerModel(
                title: "Couldn't run that phrasing yet",
                message: "Nothing was changed. Try a shorter request like \"Show my privacy ledger\" or edit your prompt below.",
                level: .partial,
                primaryAction: hasLastPrompt ? .editLastPrompt : .none,
                primaryActionLabel: hasLastPrompt ? "Edit Prompt" : nil,
                secondaryAction: hasLastPrompt ? .retryLastPrompt : .none,
                secondaryActionLabel: hasLastPrompt ? "Try Again" : nil,
                preservePrompt: true
            )
        }

        return ForgivingFeedbackBannerModel(
            title: "Paused safely — nothing was changed",
            message: String(cleaned.prefix(220)),
            level: .partial,
            primaryAction: hasLastPrompt ? .editLastPrompt : .none,
            primaryActionLabel: hasLastPrompt ? "Edit Prompt" : nil,
            secondaryAction: hasLastPrompt ? .retryLastPrompt : .none,
            secondaryActionLabel: hasLastPrompt ? "Try Again" : nil,
            preservePrompt: true
        )
    }
}

/// Calm, forgiving SwiftUI receipt & error-recovery bar replacing raw monospace status text.
public struct ForgivingActionReceiptBar: View {
    public let model: ForgivingFeedbackBannerModel
    public let onAction: (ForgivingRecoveryAction) -> Void
    public let onDismiss: () -> Void

    public init(
        model: ForgivingFeedbackBannerModel,
        onAction: @escaping (ForgivingRecoveryAction) -> Void,
        onDismiss: @escaping () -> Void
    ) {
        self.model = model
        self.onAction = onAction
        self.onDismiss = onDismiss
    }

    private var iconName: String {
        switch model.level {
        case .verified: return "checkmark.circle.fill"
        case .partial: return "exclamationmark.triangle.fill"
        case .blocked: return "shield.lefthalf.filled"
        case .info: return "info.circle.fill"
        }
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(alignment: .center, spacing: 8) {
                Image(systemName: iconName)
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(model.level == .blocked ? SelfwarePalette.statusBlockedInk : SelfwarePalette.chromeAccentInk)
                Text(model.title)
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                Spacer(minLength: 4)
                Button(action: onDismiss) {
                    Image(systemName: "xmark")
                        .font(.caption.weight(.bold))
                        .foregroundStyle(SelfwarePalette.textMuted)
                        .frame(minWidth: 44, minHeight: 44)
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Dismiss message")
                .accessibilityIdentifier("forgiving_receipt_dismiss")
            }

            if let toolBadge = model.toolBadge, !toolBadge.isEmpty {
                HonestStatusBadge(toolBadge, level: model.level)
            }

            Text(model.message)
                .font(.footnote)
                .foregroundStyle(SelfwarePalette.textSecondary)
                .fixedSize(horizontal: false, vertical: true)

            if model.primaryAction != .none || model.secondaryAction != .none {
                HStack(spacing: 10) {
                    if model.primaryAction != .none, let label = model.primaryActionLabel {
                        Button {
                            onAction(model.primaryAction)
                        } label: {
                            Label(label, systemImage: model.primaryAction == .undoLastChange ? "arrow.uturn.backward" : "arrow.clockwise")
                                .font(.footnote.weight(.semibold))
                                .padding(.horizontal, 14)
                                .frame(minHeight: 44)
                                .background(SelfwarePalette.chromeAccentInk)
                                .foregroundStyle(Color.white)
                                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("forgiving_primary_action_\(model.primaryAction.rawValue)")
                    }
                    if model.secondaryAction != .none, let label = model.secondaryActionLabel {
                        Button {
                            onAction(model.secondaryAction)
                        } label: {
                            Text(label)
                                .font(.footnote.weight(.semibold))
                                .padding(.horizontal, 14)
                                .frame(minHeight: 44)
                                .background(SelfwarePalette.panelAlt)
                                .foregroundStyle(SelfwarePalette.textPrimary)
                                .overlay(
                                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                                        .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
                                )
                                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("forgiving_secondary_action_\(model.secondaryAction.rawValue)")
                    }
                }
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(SelfwarePalette.panel)
        .overlay(
            RoundedRectangle(cornerRadius: 14, style: .continuous)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1.25)
        )
        .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
        .accessibilityIdentifier("forgiving_action_receipt_bar")
    }
}

/// Calm, forgiving SwiftUI confirmation sheet for Rust-staged `requires_user_approval` tool calls.
public struct ForgivingBoundedApprovalSheet: View {
    public let prompt: BoundedVoiceApprovalPrompt
    public let onApprove: () -> Void
    public let onCancel: () -> Void

    public init(
        prompt: BoundedVoiceApprovalPrompt,
        onApprove: @escaping () -> Void,
        onCancel: @escaping () -> Void
    ) {
        self.prompt = prompt
        self.onApprove = onApprove
        self.onCancel = onCancel
    }

    private var riskLevel: HonestStatusBadge.Level {
        switch prompt.descriptor.riskClass.lowercased() {
        case "critical": return .blocked
        case "high", "medium": return .partial
        default: return .info
        }
    }

    public var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                HStack(spacing: 8) {
                    HonestStatusBadge(
                        "CONFIRM · \(prompt.descriptor.riskClass.uppercased()) RISK",
                        level: riskLevel
                    )
                    HonestStatusBadge("LOCAL ACTION · EGRESS UNMEASURED", level: .info)
                }

                Text(prompt.descriptor.title)
                    .font(.title3.weight(.bold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .accessibilityAddTraits(.isHeader)

                Text("Nothing has changed yet. Review the exact local action below before approving.")
                    .font(.subheadline)
                    .foregroundStyle(SelfwarePalette.textSecondary)

                VStack(alignment: .leading, spacing: 6) {
                    Text("Action: \(ForgivingUxFeedbackTranslator.friendlyToolLabel(prompt.canonicalAction)) (\(prompt.canonicalAction))")
                        .font(.footnote.weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                    Text("Scope: \(prompt.targetScope)")
                        .font(.caption)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                    Text(prompt.descriptor.approvalText)
                        .font(.caption)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                }
                .padding(14)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(SelfwarePalette.canvas)
                .overlay(
                    RoundedRectangle(cornerRadius: 12, style: .continuous)
                        .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
                )
                .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))

                // Safe-default hierarchy: Cancel is the filled prominent control; Approve & Run is secondary bordered.
                HStack(spacing: 12) {
                    Button(action: onCancel) {
                        Text("Cancel (Nothing Changes)")
                            .font(.subheadline.weight(.semibold))
                            .frame(maxWidth: .infinity, minHeight: 48)
                            .background(SelfwarePalette.stateGuardrail)
                            .foregroundStyle(Color.white)
                            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("forgiving_approval_cancel")

                    Button(action: onApprove) {
                        Text("Approve & Run")
                            .font(.subheadline.weight(.semibold))
                            .frame(maxWidth: .infinity, minHeight: 48)
                            .background(SelfwarePalette.panelAlt)
                            .foregroundStyle(
                                prompt.descriptor.riskClass.lowercased() == "critical"
                                    ? SelfwarePalette.statusBlockedInk
                                    : SelfwarePalette.textPrimary
                            )
                            .overlay(
                                RoundedRectangle(cornerRadius: 12, style: .continuous)
                                    .strokeBorder(
                                        prompt.descriptor.riskClass.lowercased() == "critical"
                                            ? SelfwarePalette.statusBlockedInk
                                            : SelfwarePalette.chromeAccentInk,
                                        lineWidth: 1
                                    )
                            )
                            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("forgiving_approval_confirm")
                }
            }
            .padding(20)
        }
        .background(SelfwarePalette.panel.ignoresSafeArea())
        .accessibilityIdentifier("forgiving_bounded_approval_sheet")
    }
}
