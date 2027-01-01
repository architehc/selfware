package design.selfware.substrate.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Undo
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.Info
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Shield
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import design.selfware.substrate.bridge.BoundedVoiceApprovalPrompt
import java.util.Locale

private val ForgivingPrimaryCobalt = Color(0xFF1D4ED8)
private val ForgivingCriticalRose = Color(0xFFBE123C)

/**
 * Concrete 1-tap corrective recovery action surfaced inside [ForgivingActionReceiptBar]
 * following Google Material 3 + Google PAIR (People + AI Research) Forgiving UX principles.
 */
enum class ForgivingRecoveryAction {
    NONE,
    UNDO_LAST_CHANGE,
    SWITCH_TO_ASK_FIRST_AND_RETRY,
    RETRY_LAST_PROMPT,
    EDIT_LAST_PROMPT,
    OPEN_RECOVERY,
    OPEN_MODELS
}

/**
 * Plain-language, zero-blame feedback banner model separating calm user guidance from
 * raw technical codes while always preserving the user's input and offering a clear next step.
 */
@Immutable
data class ForgivingFeedbackBannerModel(
    val title: String,
    val message: String,
    val level: HonestStatusLevel,
    val primaryAction: ForgivingRecoveryAction = ForgivingRecoveryAction.NONE,
    val primaryActionLabel: String? = null,
    val secondaryAction: ForgivingRecoveryAction = ForgivingRecoveryAction.NONE,
    val secondaryActionLabel: String? = null,
    val toolBadge: String? = null,
    val preservePrompt: Boolean = true
)

/**
 * Translates raw Rust/JNI errors, Safe-Mode blocks, cancellations, and completed tool receipts
 * into calm, zero-blame, forgiving Material 3 UX copy with 1-tap recovery actions.
 */
object ForgivingUxFeedbackTranslator {

    fun friendlyToolLabel(toolName: String?): String {
        return when (toolName?.trim()?.lowercase(Locale.US)) {
            "check_privacy_ledger" -> "Checked Privacy Ledger"
            "create_micro_app" -> "Built Offline Micro-App"
            "edit_micro_app", "edit_micro_app_direct" -> "Updated Micro-App"
            "run_micro_app_action" -> "Ran App Action"
            "rollback_micro_app" -> "Restored Previous Snapshot"
            "probe_device_and_models", "diagnose_hardware" -> "Checked Device Hardware"
            "query_vault_records" -> "Searched Encrypted Vault"
            "workspace_code_file" -> "Updated Workspace File"
            "workspace_scm_control" -> "Updated Workspace History"
            "device_interface_bridge", "request_foreground_consent" -> "Checked Hardware Bridge"
            "pair_lan_node" -> "Prepared Local LAN Pairing"
            "clean_model_cache" -> "Checked Model Storage"
            "download_model", "manage_model_download" -> "Prepared Model Download"
            "ask_clarification" -> "Needs Your Choice"
            "none_safety_abstained" -> "Paused for Safety"
            null, "" -> "Completed Locally"
            else -> toolName.replace('_', ' ').replaceFirstChar { it.titlecase(Locale.US) }
        }
    }

    fun translate(
        rawMessage: String?,
        isError: Boolean,
        isCancelled: Boolean = false,
        lastToolName: String? = null,
        canUndo: Boolean = false,
        hasLastPrompt: Boolean = false,
        cloudEgressBytes: Long = 0L
    ): ForgivingFeedbackBannerModel? {
        val cleaned = rawMessage?.trim().orEmpty()
        if (cleaned.isEmpty() && !isCancelled && (!canUndo || lastToolName.isNullOrBlank())) {
            return null
        }
        val lower = cleaned.lowercase(Locale.US)

        if (isCancelled || lower.contains("cancel")) {
            return ForgivingFeedbackBannerModel(
                title = "Stopped — nothing was changed",
                message = "Your previous state is intact and your instruction is saved so you can tweak or retry anytime.",
                level = HonestStatusLevel.INFO,
                primaryAction = if (hasLastPrompt) ForgivingRecoveryAction.EDIT_LAST_PROMPT else ForgivingRecoveryAction.NONE,
                primaryActionLabel = if (hasLastPrompt) "Edit Prompt" else null,
                secondaryAction = if (hasLastPrompt) ForgivingRecoveryAction.RETRY_LAST_PROMPT else ForgivingRecoveryAction.NONE,
                secondaryActionLabel = if (hasLastPrompt) "Try Again" else null,
                preservePrompt = true
            )
        }

        if (!isError) {
            val badge = if (!lastToolName.isNullOrBlank()) {
                "${friendlyToolLabel(lastToolName)} · ${formatNonBreakingBytes(cloudEgressBytes)} Cloud"
            } else {
                null
            }
            val msg = cleaned.ifBlank { "Your change is saved locally on this device." }
            return ForgivingFeedbackBannerModel(
                title = if (canUndo) "Done — reversible anytime" else "Done locally",
                message = msg,
                level = HonestStatusLevel.VERIFIED,
                primaryAction = if (canUndo) ForgivingRecoveryAction.UNDO_LAST_CHANGE else ForgivingRecoveryAction.NONE,
                primaryActionLabel = if (canUndo) "Undo" else null,
                toolBadge = badge,
                preservePrompt = false
            )
        }

        // Error / Guardrail paths: ALWAYS zero-blame, state reassurance, and 1-tap next step.
        return when {
            lower.contains("executionmode.safe") || lower.contains("read-only mode") -> ForgivingFeedbackBannerModel(
                title = "Read-Only Safe Mode is on",
                message = "Nothing was changed. Switch to Ask-First to review edits before they run, or keep Safe Mode on.",
                level = HonestStatusLevel.PARTIAL,
                primaryAction = ForgivingRecoveryAction.SWITCH_TO_ASK_FIRST_AND_RETRY,
                primaryActionLabel = "Switch to Ask-First & Retry",
                secondaryAction = if (hasLastPrompt) ForgivingRecoveryAction.EDIT_LAST_PROMPT else ForgivingRecoveryAction.NONE,
                secondaryActionLabel = if (hasLastPrompt) "Edit Prompt" else null,
                preservePrompt = true
            )

            lower.contains("rollback_recovery_pending") || lower.contains("recovery_pending") -> ForgivingFeedbackBannerModel(
                title = "Finish restoring a paused backup first",
                message = "An earlier update was interrupted safely. Complete recovery before making new edits so no data is lost.",
                level = HonestStatusLevel.PARTIAL,
                primaryAction = ForgivingRecoveryAction.OPEN_RECOVERY,
                primaryActionLabel = "Open Recovery",
                preservePrompt = true
            )

            lower.contains("oom_preflight_refused") || lower.contains("insufficient ram") || lower.contains("jetsam") -> ForgivingFeedbackBannerModel(
                title = "Not enough free memory for that model",
                message = "Nothing crashed — this device kept your workspace safe by stopping before loading a heavy model. Try a lighter local model.",
                level = HonestStatusLevel.PARTIAL,
                primaryAction = ForgivingRecoveryAction.OPEN_MODELS,
                primaryActionLabel = "Choose Lighter Model",
                preservePrompt = true
            )

            lower.contains("ssrf") || lower.contains("air-gap") || lower.contains("network") || lower.contains("egress") -> ForgivingFeedbackBannerModel(
                title = "Kept offline for your privacy",
                message = "Nothing was sent over the network (0 B cloud). Only local device actions and private LAN pairing are allowed here.",
                level = HonestStatusLevel.INFO,
                primaryAction = if (hasLastPrompt) ForgivingRecoveryAction.EDIT_LAST_PROMPT else ForgivingRecoveryAction.NONE,
                primaryActionLabel = if (hasLastPrompt) "Edit Prompt" else null,
                preservePrompt = true
            )

            lower.contains("approval_binding_mismatch") || lower.contains("approval_expired") || lower.contains("op_generation") -> ForgivingFeedbackBannerModel(
                title = "That confirmation expired safely",
                message = "Something changed on this device while waiting, so nothing ran. Tap Try Again to review a fresh confirmation card.",
                level = HonestStatusLevel.PARTIAL,
                primaryAction = if (hasLastPrompt) ForgivingRecoveryAction.RETRY_LAST_PROMPT else ForgivingRecoveryAction.NONE,
                primaryActionLabel = if (hasLastPrompt) "Try Again" else null,
                preservePrompt = true
            )

            lower.contains("schema_validation_failed") ||
                lower.contains("malformed_syntax") ||
                lower.contains("malformed functiongemma") ||
                lower.contains("syntaxerror") ||
                lower.contains("central policy gate blocked") ||
                lower.contains("unknown_intent") ||
                lower.contains("illegalstateexception") -> ForgivingFeedbackBannerModel(
                title = "Couldn't run that phrasing yet",
                message = "Nothing was changed. Try a shorter request like \"Show my privacy ledger\" or edit your prompt below.",
                level = HonestStatusLevel.PARTIAL,
                primaryAction = if (hasLastPrompt) ForgivingRecoveryAction.EDIT_LAST_PROMPT else ForgivingRecoveryAction.NONE,
                primaryActionLabel = if (hasLastPrompt) "Edit Prompt" else null,
                secondaryAction = if (hasLastPrompt) ForgivingRecoveryAction.RETRY_LAST_PROMPT else ForgivingRecoveryAction.NONE,
                secondaryActionLabel = if (hasLastPrompt) "Try Again" else null,
                preservePrompt = true
            )

            else -> ForgivingFeedbackBannerModel(
                title = "Paused safely — nothing was changed",
                message = sanitizeTechnicalLeak(cleaned),
                level = HonestStatusLevel.PARTIAL,
                primaryAction = if (hasLastPrompt) ForgivingRecoveryAction.EDIT_LAST_PROMPT else ForgivingRecoveryAction.NONE,
                primaryActionLabel = if (hasLastPrompt) "Edit Prompt" else null,
                secondaryAction = if (hasLastPrompt) ForgivingRecoveryAction.RETRY_LAST_PROMPT else ForgivingRecoveryAction.NONE,
                secondaryActionLabel = if (hasLastPrompt) "Try Again" else null,
                preservePrompt = true
            )
        }
    }

    private fun sanitizeTechnicalLeak(raw: String): String {
        val stripped = raw
            .replace(Regex("java\\.lang\\.[A-Za-z]+Exception:?\\s*"), "")
            .replace(Regex("kotlin\\.[A-Za-z]+Exception:?\\s*"), "")
            .trim()
        return if (stripped.isEmpty()) {
            "Your data is safe. You can edit your request or try again."
        } else {
            stripped.take(220)
        }
    }
}

/**
 * Calm, forgiving Material 3 receipt & error-recovery bar replacing raw monospace error strings.
 * Every button enforces `>= 48.dp` height, clear Day/Night contrast, and TalkBack semantics.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun ForgivingActionReceiptBar(
    model: ForgivingFeedbackBannerModel,
    onAction: (ForgivingRecoveryAction) -> Unit,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier
) {
    val borderColor = when (model.level) {
        HonestStatusLevel.VERIFIED -> HonestStatusLevel.VERIFIED.textColor().copy(alpha = 0.45f)
        HonestStatusLevel.PARTIAL -> HonestStatusLevel.PARTIAL.textColor().copy(alpha = 0.45f)
        HonestStatusLevel.BLOCKED -> HonestStatusLevel.BLOCKED.textColor().copy(alpha = 0.55f)
        HonestStatusLevel.INFO -> SelfwareColors.Accent.copy(alpha = 0.45f)
        HonestStatusLevel.NEUTRAL -> SelfwareColors.Hairline
    }
    val icon = when (model.level) {
        HonestStatusLevel.VERIFIED -> Icons.Filled.CheckCircle
        HonestStatusLevel.PARTIAL -> Icons.Filled.Warning
        HonestStatusLevel.BLOCKED -> Icons.Filled.Shield
        HonestStatusLevel.INFO, HonestStatusLevel.NEUTRAL -> Icons.Filled.Info
    }

    Card(
        colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
        border = BorderStroke(1.25.dp, borderColor),
        shape = RoundedCornerShape(14.dp),
        modifier = modifier
            .fillMaxWidth()
            .testTag("forgiving_action_receipt_bar")
            .semantics { contentDescription = "${model.title}. ${model.message}" }
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Icon(
                    imageVector = icon,
                    contentDescription = null,
                    tint = model.level.textColor(),
                    modifier = Modifier.size(20.dp)
                )
                Text(
                    text = model.title,
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.SemiBold,
                    color = SelfwareColors.TextPrimary,
                    modifier = Modifier.weight(1f)
                )
                IconButton(
                    onClick = onDismiss,
                    modifier = Modifier
                        .size(48.dp)
                        .testTag("forgiving_receipt_dismiss")
                ) {
                    Icon(
                        imageVector = Icons.Filled.Close,
                        contentDescription = "Dismiss message",
                        tint = SelfwareColors.TextSecondary
                    )
                }
            }

            if (!model.toolBadge.isNullOrBlank()) {
                HonestStatusBadge(
                    label = model.toolBadge,
                    level = model.level
                )
            }

            Text(
                text = model.message,
                style = MaterialTheme.typography.bodyMedium,
                color = SelfwareColors.TextSecondary
            )

            if (model.primaryAction != ForgivingRecoveryAction.NONE ||
                model.secondaryAction != ForgivingRecoveryAction.NONE
            ) {
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    if (model.primaryAction != ForgivingRecoveryAction.NONE &&
                        !model.primaryActionLabel.isNullOrBlank()
                    ) {
                        Button(
                            onClick = { onAction(model.primaryAction) },
                            colors = ButtonDefaults.buttonColors(
                                containerColor = ForgivingPrimaryCobalt,
                                contentColor = Color.White
                            ),
                            modifier = Modifier
                                .heightIn(min = 48.dp)
                                .testTag("forgiving_primary_action_${model.primaryAction.name.lowercase(Locale.US)}")
                        ) {
                            val actIcon = when (model.primaryAction) {
                                ForgivingRecoveryAction.UNDO_LAST_CHANGE -> Icons.AutoMirrored.Filled.Undo
                                ForgivingRecoveryAction.EDIT_LAST_PROMPT -> Icons.Filled.Edit
                                ForgivingRecoveryAction.RETRY_LAST_PROMPT,
                                ForgivingRecoveryAction.SWITCH_TO_ASK_FIRST_AND_RETRY -> Icons.Filled.Refresh
                                else -> Icons.Filled.CheckCircle
                            }
                            Icon(actIcon, contentDescription = null, modifier = Modifier.size(18.dp))
                            Spacer(Modifier.size(6.dp))
                            Text(model.primaryActionLabel, fontWeight = FontWeight.SemiBold)
                        }
                    }

                    if (model.secondaryAction != ForgivingRecoveryAction.NONE &&
                        !model.secondaryActionLabel.isNullOrBlank()
                    ) {
                        OutlinedButton(
                            onClick = { onAction(model.secondaryAction) },
                            modifier = Modifier
                                .heightIn(min = 48.dp)
                                .testTag("forgiving_secondary_action_${model.secondaryAction.name.lowercase(Locale.US)}")
                        ) {
                            Text(model.secondaryActionLabel, color = SelfwareColors.TextPrimary)
                        }
                    }
                }
            }
        }
    }
}

/**
 * Calm, forgiving Material 3 confirmation sheet for Rust-staged `requires_user_approval` tool calls.
 * Always displays Rust-authored (non-model-authored) scope & risk metadata, reassures the user that
 * nothing has changed yet, and provides a safe neutral "Cancel (Nothing Changes)" exit alongside
 * explicit "Approve & Run".
 */
@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
fun ForgivingBoundedApprovalSheet(
    prompt: BoundedVoiceApprovalPrompt,
    onApprove: () -> Unit,
    onCancel: () -> Unit,
    modifier: Modifier = Modifier
) {
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    ModalBottomSheet(
        onDismissRequest = onCancel,
        sheetState = sheetState,
        containerColor = SelfwareColors.Panel,
        contentColor = SelfwareColors.TextPrimary,
        modifier = modifier
    ) {
        ForgivingBoundedApprovalSheetContent(
            prompt = prompt,
            onApprove = onApprove,
            onCancel = onCancel
        )
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun ForgivingBoundedApprovalSheetContent(
    prompt: BoundedVoiceApprovalPrompt,
    onApprove: () -> Unit,
    onCancel: () -> Unit,
    modifier: Modifier = Modifier
) {
    val isCritical = prompt.descriptor.riskClass.equals("critical", ignoreCase = true)
    val riskLevel = when (prompt.descriptor.riskClass.lowercase(Locale.US)) {
        "critical" -> HonestStatusLevel.BLOCKED
        "high", "medium" -> HonestStatusLevel.PARTIAL
        else -> HonestStatusLevel.INFO
    }

    Column(
        modifier = modifier
            .fillMaxWidth()
            .safeDrawingPadding()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 20.dp, vertical = 12.dp)
            .testTag("forgiving_bounded_approval_sheet"),
        verticalArrangement = Arrangement.spacedBy(12.dp)
    ) {
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp)
        ) {
            HonestStatusBadge(
                label = "CONFIRM · ${prompt.descriptor.riskClass.uppercase(Locale.US)} RISK",
                level = riskLevel
            )
            HonestStatusBadge(
                label = "LOCAL ACTION · EGRESS UNMEASURED",
                level = HonestStatusLevel.INFO
            )
        }

        Text(
            text = prompt.descriptor.title,
            style = MaterialTheme.typography.titleLarge,
            fontWeight = FontWeight.Bold,
            color = SelfwareColors.TextPrimary,
            modifier = Modifier.semantics { heading() }
        )

        Text(
            text = "Nothing has changed yet. Review the exact local action below before approving.",
            style = MaterialTheme.typography.bodyMedium,
            color = SelfwareColors.TextSecondary
        )

        Surface(
            color = SelfwareColors.Canvas,
            shape = RoundedCornerShape(12.dp),
            border = BorderStroke(1.dp, SelfwareColors.Hairline),
            modifier = Modifier.fillMaxWidth()
        ) {
            Column(
                modifier = Modifier.padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text(
                    text = "Action: ${ForgivingUxFeedbackTranslator.friendlyToolLabel(prompt.canonicalAction)} (${prompt.canonicalAction})",
                    style = MaterialTheme.typography.labelLarge,
                    color = SelfwareColors.TextPrimary
                )
                Text(
                    text = "Scope: ${prompt.targetScope}",
                    style = MaterialTheme.typography.bodySmall,
                    color = SelfwareColors.TextSecondary
                )
                Text(
                    text = prompt.descriptor.approvalText,
                    style = MaterialTheme.typography.bodySmall,
                    color = SelfwareColors.TextSecondary
                )
            }
        }

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(12.dp)
        ) {
            // Safe-default hierarchy: Cancel is the filled primary action; Approve & Run is secondary outlined.
            Button(
                onClick = onCancel,
                colors = ButtonDefaults.buttonColors(
                    containerColor = SelfwareColors.StateGuardrail,
                    contentColor = SelfwareColors.OledCanvas
                ),
                modifier = Modifier
                    .weight(1f)
                    .heightIn(min = 48.dp)
                    .testTag("forgiving_approval_cancel")
            ) {
                Text("Cancel (Nothing Changes)", fontWeight = FontWeight.SemiBold)
            }
            OutlinedButton(
                onClick = onApprove,
                border = BorderStroke(1.dp, if (isCritical) ForgivingCriticalRose else ForgivingPrimaryCobalt),
                modifier = Modifier
                    .weight(1f)
                    .heightIn(min = 48.dp)
                    .testTag("forgiving_approval_confirm")
            ) {
                Text(
                    "Approve & Run",
                    color = if (isCritical) ForgivingCriticalRose else SelfwareColors.TextPrimary,
                    fontWeight = FontWeight.SemiBold
                )
            }
        }
    }
}
