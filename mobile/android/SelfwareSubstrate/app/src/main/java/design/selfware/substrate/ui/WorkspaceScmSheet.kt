package design.selfware.substrate.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.DeleteForever
import androidx.compose.material.icons.filled.ExpandLess
import androidx.compose.material.icons.filled.ExpandMore
import androidx.compose.material.icons.filled.Info
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Restore
import androidx.compose.material.icons.filled.Save
import androidx.compose.material.icons.filled.VerifiedUser
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import design.selfware.substrate.bridge.WorkspaceCommitEntry
import design.selfware.substrate.bridge.WorkspaceFileEntry
import design.selfware.substrate.bridge.WorkspaceInfo
import design.selfware.substrate.bridge.WorkspacePqChainVerificationModel
import design.selfware.substrate.bridge.WorkspaceRollbackRecoveryResult
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * Distinct actionable recovery choices rendered on Android recovery surfaces (`v0.9.28 P1-5`).
 */
enum class RecoveryNextAction(
    val buttonLabel: String,
    val semanticsHint: String,
    val isDestructive: Boolean = false
) {
    RETRY(
        buttonLabel = "Retry",
        semanticsHint = "Idempotent retry without duplicating keys or discarding editor drafts"
    ),
    RESUME(
        buttonLabel = "Resume",
        semanticsHint = "Resume from the last verified state while keeping editor drafts intact"
    ),
    RESTORE_PREVIOUS(
        buttonLabel = "Restore Previous",
        semanticsHint = "Restore previous verified state while preserving local editor drafts"
    ),
    INSPECT_DIAGNOSTICS(
        buttonLabel = "Inspect Diagnostics",
        semanticsHint = "Expand or collapse structured recovery diagnostics and op generation"
    ),
    RESET_AFTER_CONFIRMATION(
        buttonLabel = "Reset…",
        semanticsHint = "Opens explicit confirmation dialog before any destructive reset",
        isDestructive = true
    )
}

/**
 * Structured, actionable recovery guidance model shared across `WorkspaceScmSheet` and
 * `ControlPlaneScreen` (`v0.9.28 P1-5`).
 */
data class AndroidRecoveryGuidance(
    val whatHappened: String,
    val protectedStateChanged: Boolean,
    val availableActions: List<RecoveryNextAction>,
    val draftsPreserved: Boolean,
    val diagnosticsDetail: String,
    val opGeneration: Long
) {
    val protectedStateBadgeLabel: String
        get() = if (protectedStateChanged) "PROTECTED STATE RESTORED" else "PROTECTED STATE UNCHANGED"

    val protectedStateTextIndicator: String
        get() = if (protectedStateChanged) "[RESTORED]" else "[UNCHANGED]"

    val draftsStatusLabel: String
        get() = if (draftsPreserved) "DRAFTS PRESERVED" else "NO UNSAVED DRAFTS"

    val talkBackDescription: String
        get() = buildString {
            append("Recovery guidance. ")
            append(whatHappened.trim())
            append(" Operation generation ").append(opGeneration).append(". ")
            append(protectedStateBadgeLabel).append(". ")
            if (draftsPreserved) {
                append("User editor drafts preserved. ")
            }
            append("Available actions: ")
            append(availableActions.joinToString(", ") { it.buttonLabel })
            append(".")
        }

    companion object {
        val ALL_STANDARD_ACTIONS: List<RecoveryNextAction> = listOf(
            RecoveryNextAction.RETRY,
            RecoveryNextAction.RESUME,
            RecoveryNextAction.RESTORE_PREVIOUS,
            RecoveryNextAction.INSPECT_DIAGNOSTICS,
            RecoveryNextAction.RESET_AFTER_CONFIRMATION
        )

        fun fromClientState(
            client: SelfwareSubstrateClient,
            customError: String? = null,
            protectedStateChanged: Boolean = false,
            draftsPreserved: Boolean = true
        ): AndroidRecoveryGuidance? {
            if (client.isEnrollmentRepairRequired) {
                val reason = client.enrollmentCoordinator.lastRepairReason
                    ?: "Interrupted enrollment compensation latched repair mode."
                return AndroidRecoveryGuidance(
                    whatHappened = customError?.takeIf { it.isNotBlank() }
                        ?: "Hardware enrollment requires repair before new keys or protected signing can proceed.",
                    protectedStateChanged = protectedStateChanged,
                    availableActions = ALL_STANDARD_ACTIONS,
                    draftsPreserved = draftsPreserved,
                    diagnosticsDetail = buildString {
                        append("state=enrollment_repair_required\n")
                        append("stage=${client.enrollmentCoordinator.lastTransactionStage?.name ?: "DURING_COMPENSATION"}\n")
                        append("op_generation=${client.enrollmentOpGeneration}\n")
                        append("detail=$reason")
                    },
                    opGeneration = client.enrollmentOpGeneration
                )
            }
            if (client.isBiometricKeyRevokedLocked) {
                val rev = client.biometricRevocationState
                return AndroidRecoveryGuidance(
                    whatHappened = customError?.takeIf { it.isNotBlank() }
                        ?: (rev.reason?.userSummary ?: "Hardware biometric key was revoked or invalidated; protected actions are locked."),
                    protectedStateChanged = false,
                    availableActions = listOf(
                        RecoveryNextAction.RETRY,
                        RecoveryNextAction.RESUME,
                        RecoveryNextAction.RESTORE_PREVIOUS,
                        RecoveryNextAction.INSPECT_DIAGNOSTICS,
                        RecoveryNextAction.RESET_AFTER_CONFIRMATION
                    ),
                    draftsPreserved = draftsPreserved,
                    diagnosticsDetail = buildString {
                        append("state=biometric_key_revoked_locked\n")
                        append("reason=${rev.reason?.wireCode ?: "revoked"}\n")
                        append("op_generation=${rev.opGeneration}\n")
                        append("blocked_protected_effects=${rev.blockedProtectedEffectsCount}\n")
                        append("detail=${rev.detail}")
                    },
                    opGeneration = rev.opGeneration
                )
            }
            if (client.isRollbackRecoveryPending) {
                return AndroidRecoveryGuidance(
                    whatHappened = customError?.takeIf { it.isNotBlank() }
                        ?: "An interrupted workspace rollback journal requires verified recovery before mutations resume.",
                    protectedStateChanged = protectedStateChanged,
                    availableActions = ALL_STANDARD_ACTIONS,
                    draftsPreserved = draftsPreserved,
                    diagnosticsDetail = buildString {
                        append("state=rollback_recovery_pending\n")
                        append("op_generation=${client.lastObservedOpGeneration}\n")
                        append("protected_state=${if (protectedStateChanged) "restored" else "unchanged"}\n")
                        append("drafts_preserved=$draftsPreserved\n")
                        if (!customError.isNullOrBlank()) {
                            append("error=$customError")
                        }
                    },
                    opGeneration = client.lastObservedOpGeneration
                )
            }
            return null
        }

        fun forRollbackFailure(
            errorMessage: String,
            opGeneration: Long,
            protectedStateChanged: Boolean = false,
            draftsPreserved: Boolean = true
        ): AndroidRecoveryGuidance = AndroidRecoveryGuidance(
            whatHappened = errorMessage.ifBlank {
                "Workspace rollback recovery did not complete; mutations remain fenced."
            },
            protectedStateChanged = protectedStateChanged,
            availableActions = ALL_STANDARD_ACTIONS,
            draftsPreserved = draftsPreserved,
            diagnosticsDetail = buildString {
                append("state=rollback_recovery_pending\n")
                append("op_generation=$opGeneration\n")
                append("protected_state=${if (protectedStateChanged) "restored" else "unchanged"}\n")
                append("drafts_preserved=$draftsPreserved\n")
                append("detail=$errorMessage")
            },
            opGeneration = opGeneration.coerceAtLeast(1L)
        )
    }
}

/**
 * Snapshot of user-authored Workspace SCM editor drafts that MUST survive rollback failures,
 * recovery failures, retries, and diagnostics inspection untouched (`v0.9.28 P1-5`).
 */
data class WorkspaceEditorDraftState(
    val selectedFilePath: String = "notes.md",
    val fileContent: String = "",
    val commitMessage: String = "",
    val branchName: String = "",
    val newWorkspaceId: String = ""
) {
    val hasUserDrafts: Boolean
        get() = fileContent.isNotEmpty() || commitMessage.isNotEmpty() || selectedFilePath.isNotBlank()
}

/**
 * Pure-Kotlin state holder coordinating actionable recovery UI actions, explicit confirmation-gated
 * destructive reset, and strict user-draft preservation (`v0.9.28 P1-5`).
 */
class WorkspaceRecoveryUiController(
    initialDraft: WorkspaceEditorDraftState = WorkspaceEditorDraftState()
) {
    var draftState: WorkspaceEditorDraftState = initialDraft
        private set

    var activeGuidance: AndroidRecoveryGuidance? = null
        private set

    var diagnosticsExpanded: Boolean = false
        private set

    var resetConfirmationDialogOpen: Boolean = false
        private set

    var destructiveResetCount: Int = 0
        private set

    var lastStatusMessage: String? = null
        private set

    var lastErrorMessage: String? = null
        private set

    fun updateDraft(
        selectedFilePath: String = draftState.selectedFilePath,
        fileContent: String = draftState.fileContent,
        commitMessage: String = draftState.commitMessage,
        branchName: String = draftState.branchName,
        newWorkspaceId: String = draftState.newWorkspaceId
    ) {
        draftState = WorkspaceEditorDraftState(
            selectedFilePath = selectedFilePath,
            fileContent = fileContent,
            commitMessage = commitMessage,
            branchName = branchName,
            newWorkspaceId = newWorkspaceId
        )
    }

    fun recordRecoveryFailure(
        whatHappened: String,
        protectedStateChanged: Boolean,
        opGeneration: Long,
        diagnosticsDetail: String
    ): AndroidRecoveryGuidance {
        val guidance = AndroidRecoveryGuidance(
            whatHappened = whatHappened,
            protectedStateChanged = protectedStateChanged,
            availableActions = AndroidRecoveryGuidance.ALL_STANDARD_ACTIONS,
            draftsPreserved = draftState.hasUserDrafts,
            diagnosticsDetail = diagnosticsDetail,
            opGeneration = opGeneration.coerceAtLeast(1L)
        )
        activeGuidance = guidance
        lastErrorMessage = whatHappened
        return guidance
    }

    fun toggleDiagnostics(): Boolean {
        diagnosticsExpanded = !diagnosticsExpanded
        return diagnosticsExpanded
    }

    /** First tap on Reset ONLY opens confirmation dialog — NEVER executes destructive reset directly. */
    fun requestResetConfirmation(): Boolean {
        resetConfirmationDialogOpen = true
        return resetConfirmationDialogOpen
    }

    fun dismissResetConfirmation() {
        resetConfirmationDialogOpen = false
    }

    /** Executes destructive reset ONLY after confirmation dialog was explicitly opened. */
    fun confirmReset(onReset: () -> Result<String>): Result<String> {
        if (!resetConfirmationDialogOpen) {
            return Result.failure(
                SecurityException("reset_confirmation_required: Reset dialog must be confirmed before executing destructive reset.")
            )
        }
        resetConfirmationDialogOpen = false
        destructiveResetCount += 1
        val res = onReset()
        res.onSuccess { msg ->
            lastStatusMessage = msg
            lastErrorMessage = null
            activeGuidance = null
        }.onFailure { err ->
            lastErrorMessage = err.message ?: "Reset failed."
        }
        return res
    }

    /** Runs idempotent retry while preserving [draftState] byte-for-byte. */
    fun runIdempotentRetry(
        onRetry: () -> Result<WorkspaceRollbackRecoveryResult>
    ): Result<WorkspaceRollbackRecoveryResult> {
        val draftBefore = draftState
        val res = onRetry()
        draftState = draftBefore
        res.onSuccess { rec ->
            if (rec.ok && !rec.recoveryPending) {
                activeGuidance = null
                lastErrorMessage = null
                lastStatusMessage = "Recovered ${rec.recoveredWorkspaces} rollback journal(s) (gen ${rec.opGeneration}); drafts preserved."
            } else {
                recordRecoveryFailure(
                    whatHappened = rec.error ?: "Rollback recovery remains pending (gen ${rec.opGeneration}).",
                    protectedStateChanged = false,
                    opGeneration = rec.opGeneration,
                    diagnosticsDetail = "retry_result=pending error_code=${rec.errorCode ?: "rollback_recovery_pending"} gen=${rec.opGeneration}"
                )
            }
        }.onFailure { err ->
            recordRecoveryFailure(
                whatHappened = err.message ?: "Recovery retry failed.",
                protectedStateChanged = false,
                opGeneration = (activeGuidance?.opGeneration ?: 1L) + 1L,
                diagnosticsDetail = "retry_exception=${err.javaClass.simpleName}: ${err.message}"
            )
        }
        return res
    }

    fun runRestorePrevious(
        opGeneration: Long,
        onRestore: () -> Result<String>
    ): Result<String> {
        val draftBefore = draftState
        val res = onRestore()
        draftState = draftBefore
        res.onSuccess { msg ->
            lastStatusMessage = msg
            lastErrorMessage = null
            activeGuidance = null
        }.onFailure { err ->
            recordRecoveryFailure(
                whatHappened = err.message ?: "Restore previous state failed.",
                protectedStateChanged = false,
                opGeneration = opGeneration,
                diagnosticsDetail = "restore_previous_failed=${err.message}"
            )
        }
        return res
    }
}

/**
 * Shared accessible, non-color-only, scalable-typography Actionable Recovery Card (`v0.9.28 P1-5`).
 * Renders:
 *  (a) What happened + `op_generation`,
 *  (b) Non-color-only icon+label status badge (`PROTECTED STATE UNCHANGED` vs `PROTECTED STATE RESTORED`),
 *  (c) Distinct buttons for Retry, Resume, Restore Previous, Inspect Diagnostics, and Reset… (confirmation-gated),
 *  (d) Explicit drafts-preserved indicator,
 *  (e) Full TalkBack `semantics { contentDescription = ... }` and `>= 48.dp` touch targets.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun ActionableRecoveryCard(
    guidance: AndroidRecoveryGuidance,
    isBusy: Boolean,
    onAction: (RecoveryNextAction) -> Unit,
    onConfirmReset: () -> Unit,
    cardTestTag: String = "workspace_rollback_recovery_banner",
    retryButtonTestTag: String = "workspace_retry_rollback_recovery",
    tagPrefix: String = "workspace_recovery",
    modifier: Modifier = Modifier
) {
    var diagnosticsExpanded by remember(guidance.opGeneration, guidance.whatHappened) { mutableStateOf(false) }
    var showResetConfirmDialog by remember(guidance.opGeneration) { mutableStateOf(false) }

    val stateBorderColor = if (guidance.protectedStateChanged) {
        HonestStatusLevel.PARTIAL.textColor()
    } else {
        HonestStatusLevel.BLOCKED.textColor()
    }

    Card(
        colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
        border = BorderStroke(1.5.dp, stateBorderColor),
        shape = RoundedCornerShape(12.dp),
        modifier = modifier
            .fillMaxWidth()
            .semantics(mergeDescendants = false) {
                contentDescription = guidance.talkBackDescription
            }
            .testTag(cardTestTag)
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            // (a) Header with non-color-only warning icon + title + op_generation
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Icon(
                        imageVector = Icons.Default.Warning,
                        contentDescription = "Recovery required warning",
                        tint = HonestStatusLevel.BLOCKED.textColor(),
                        modifier = Modifier.size(18.dp)
                    )
                    Text(
                        text = "ACTIONABLE RECOVERY",
                        style = SelfwareTypography.MonoBadge,
                        fontWeight = FontWeight.Bold,
                        color = HonestStatusLevel.BLOCKED.textColor()
                    )
                }
                HonestStatusBadge(
                    label = "op_generation: ${guidance.opGeneration}",
                    level = HonestStatusLevel.INFO,
                    modifier = Modifier
                        .semantics { contentDescription = "Operation generation ${guidance.opGeneration}" }
                        .testTag("${tagPrefix}_op_generation_badge")
                )
            }

            // (b) Explicit non-color-only protected-state & draft-preservation badges (Icon + Symbol + Text)
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                val stateLevel = if (guidance.protectedStateChanged) {
                    HonestStatusLevel.PARTIAL
                } else {
                    HonestStatusLevel.VERIFIED
                }
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(5.dp),
                    modifier = Modifier
                        .background(SelfwareColors.PanelAlt, RoundedCornerShape(8.dp))
                        .padding(horizontal = 8.dp, vertical = 5.dp)
                        .semantics {
                            contentDescription = "Protected state status: ${guidance.protectedStateBadgeLabel}"
                        }
                        .testTag("${tagPrefix}_protected_state_badge")
                ) {
                    Icon(
                        imageVector = if (guidance.protectedStateChanged) {
                            Icons.Default.Restore
                        } else {
                            Icons.Default.VerifiedUser
                        },
                        contentDescription = null,
                        tint = stateLevel.textColor(),
                        modifier = Modifier.size(16.dp)
                    )
                    Text(
                        text = "${guidance.protectedStateTextIndicator} ${guidance.protectedStateBadgeLabel}",
                        style = SelfwareTypography.MonoBadge,
                        color = stateLevel.textColor()
                    )
                }

                if (guidance.draftsPreserved) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(5.dp),
                        modifier = Modifier
                            .background(SelfwareColors.PanelAlt, RoundedCornerShape(8.dp))
                            .padding(horizontal = 8.dp, vertical = 5.dp)
                            .semantics {
                                contentDescription = "User editor drafts preserved across recovery"
                            }
                            .testTag("${tagPrefix}_drafts_preserved_badge")
                    ) {
                        Icon(
                            imageVector = Icons.Default.Save,
                            contentDescription = null,
                            tint = HonestStatusLevel.VERIFIED.textColor(),
                            modifier = Modifier.size(16.dp)
                        )
                        Text(
                            text = "[SAVED] ${guidance.draftsStatusLabel}",
                            style = SelfwareTypography.MonoBadge,
                            color = HonestStatusLevel.VERIFIED.textColor()
                        )
                    }
                }
            }

            // What happened explanation (scalable sp body text)
            Text(
                text = guidance.whatHappened,
                style = MaterialTheme.typography.bodyMedium,
                color = SelfwareColors.TextPrimary,
                modifier = Modifier.testTag("${tagPrefix}_what_happened")
            )

            // (c) Distinct actionable controls with >= 48dp targets, icons, and TalkBack semantics
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                guidance.availableActions.forEach { action ->
                    when (action) {
                        RecoveryNextAction.RETRY -> {
                            Button(
                                onClick = { onAction(RecoveryNextAction.RETRY) },
                                enabled = !isBusy,
                                colors = ButtonDefaults.buttonColors(
                                    containerColor = SelfwareColors.Accent,
                                    contentColor = contrastContentColor(SelfwareColors.Accent)
                                ),
                                modifier = Modifier
                                    .heightIn(min = 48.dp)
                                    .semantics {
                                        contentDescription = "${action.buttonLabel}. ${action.semanticsHint}."
                                    }
                                    .testTag(retryButtonTestTag)
                            ) {
                                Icon(
                                    imageVector = Icons.Default.Refresh,
                                    contentDescription = null,
                                    modifier = Modifier.size(16.dp)
                                )
                                Spacer(Modifier.width(6.dp))
                                Text(
                                    text = action.buttonLabel,
                                    style = MaterialTheme.typography.labelLarge
                                )
                            }
                        }

                        RecoveryNextAction.RESUME -> {
                            OutlinedButton(
                                onClick = { onAction(RecoveryNextAction.RESUME) },
                                enabled = !isBusy,
                                modifier = Modifier
                                    .heightIn(min = 48.dp)
                                    .semantics {
                                        contentDescription = "${action.buttonLabel}. ${action.semanticsHint}."
                                    }
                                    .testTag("${tagPrefix}_action_resume")
                            ) {
                                Icon(
                                    imageVector = Icons.Default.PlayArrow,
                                    contentDescription = null,
                                    modifier = Modifier.size(16.dp)
                                )
                                Spacer(Modifier.width(6.dp))
                                Text(
                                    text = action.buttonLabel,
                                    style = MaterialTheme.typography.labelLarge
                                )
                            }
                        }

                        RecoveryNextAction.RESTORE_PREVIOUS -> {
                            OutlinedButton(
                                onClick = { onAction(RecoveryNextAction.RESTORE_PREVIOUS) },
                                enabled = !isBusy,
                                modifier = Modifier
                                    .heightIn(min = 48.dp)
                                    .semantics {
                                        contentDescription = "${action.buttonLabel}. ${action.semanticsHint}."
                                    }
                                    .testTag("${tagPrefix}_action_restore_previous")
                            ) {
                                Icon(
                                    imageVector = Icons.Default.Restore,
                                    contentDescription = null,
                                    modifier = Modifier.size(16.dp)
                                )
                                Spacer(Modifier.width(6.dp))
                                Text(
                                    text = action.buttonLabel,
                                    style = MaterialTheme.typography.labelLarge
                                )
                            }
                        }

                        RecoveryNextAction.INSPECT_DIAGNOSTICS -> {
                            OutlinedButton(
                                onClick = {
                                    diagnosticsExpanded = !diagnosticsExpanded
                                    onAction(RecoveryNextAction.INSPECT_DIAGNOSTICS)
                                },
                                enabled = true,
                                modifier = Modifier
                                    .heightIn(min = 48.dp)
                                    .semantics {
                                        contentDescription =
                                            if (diagnosticsExpanded) "Hide recovery diagnostics" else "Inspect recovery diagnostics"
                                    }
                                    .testTag("${tagPrefix}_action_inspect_diagnostics")
                            ) {
                                Icon(
                                    imageVector = Icons.Default.Info,
                                    contentDescription = null,
                                    modifier = Modifier.size(16.dp)
                                )
                                Spacer(Modifier.width(6.dp))
                                Text(
                                    text = action.buttonLabel,
                                    style = MaterialTheme.typography.labelLarge
                                )
                                Spacer(Modifier.width(4.dp))
                                Icon(
                                    imageVector = if (diagnosticsExpanded) Icons.Default.ExpandLess else Icons.Default.ExpandMore,
                                    contentDescription = null,
                                    modifier = Modifier.size(16.dp)
                                )
                            }
                        }

                        RecoveryNextAction.RESET_AFTER_CONFIRMATION -> {
                            OutlinedButton(
                                onClick = { showResetConfirmDialog = true },
                                enabled = !isBusy,
                                border = BorderStroke(1.dp, HonestStatusLevel.BLOCKED.textColor()),
                                colors = ButtonDefaults.outlinedButtonColors(
                                    contentColor = HonestStatusLevel.BLOCKED.textColor()
                                ),
                                modifier = Modifier
                                    .heightIn(min = 48.dp)
                                    .semantics {
                                        contentDescription = "${action.buttonLabel}. ${action.semanticsHint}."
                                    }
                                    .testTag("${tagPrefix}_action_reset")
                            ) {
                                Icon(
                                    imageVector = Icons.Default.DeleteForever,
                                    contentDescription = null,
                                    modifier = Modifier.size(16.dp)
                                )
                                Spacer(Modifier.width(6.dp))
                                Text(
                                    text = action.buttonLabel,
                                    style = MaterialTheme.typography.labelLarge
                                )
                            }
                        }
                    }
                }
            }

            if (diagnosticsExpanded) {
                HorizontalDivider(color = SelfwareColors.Hairline)
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(SelfwareColors.PanelAlt, RoundedCornerShape(8.dp))
                        .padding(10.dp)
                        .semantics {
                            contentDescription = "Recovery diagnostics details: ${guidance.diagnosticsDetail}"
                        }
                        .testTag("${tagPrefix}_diagnostics_panel"),
                    verticalArrangement = Arrangement.spacedBy(4.dp)
                ) {
                    Text(
                        text = "RECOVERY DIAGNOSTICS · op_generation=${guidance.opGeneration}",
                        style = SelfwareTypography.MonoBadge,
                        color = SelfwareColors.TextMuted
                    )
                    Text(
                        text = guidance.diagnosticsDetail,
                        style = SelfwareTypography.MonoCode,
                        color = SelfwareColors.TextSecondary
                    )
                }
            }
        }
    }

    if (showResetConfirmDialog) {
        AlertDialog(
            onDismissRequest = { showResetConfirmDialog = false },
            title = {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Icon(
                        imageVector = Icons.Default.Warning,
                        contentDescription = null,
                        tint = HonestStatusLevel.BLOCKED.textColor()
                    )
                    Text(
                        text = "Confirm Recovery Reset",
                        style = MaterialTheme.typography.titleMedium
                    )
                }
            },
            text = {
                Text(
                    text = "This resets the fenced recovery or revoked key state (op_generation ${guidance.opGeneration}). " +
                        "Your current file editor drafts remain preserved. Continue?",
                    style = MaterialTheme.typography.bodyMedium
                )
            },
            confirmButton = {
                Button(
                    onClick = {
                        showResetConfirmDialog = false
                        onConfirmReset()
                    },
                    colors = ButtonDefaults.buttonColors(
                        containerColor = HonestStatusLevel.BLOCKED.textColor(),
                        contentColor = contrastContentColor(HonestStatusLevel.BLOCKED.textColor())
                    ),
                    modifier = Modifier
                        .heightIn(min = 48.dp)
                        .semantics { contentDescription = "Confirm destructive recovery reset" }
                        .testTag("${tagPrefix}_reset_confirm_btn")
                ) {
                    Text("Confirm Reset", style = MaterialTheme.typography.labelLarge)
                }
            },
            dismissButton = {
                TextButton(
                    onClick = { showResetConfirmDialog = false },
                    modifier = Modifier
                        .heightIn(min = 48.dp)
                        .semantics { contentDescription = "Cancel recovery reset" }
                        .testTag("${tagPrefix}_reset_cancel_btn")
                ) {
                    Text("Cancel", style = MaterialTheme.typography.labelLarge)
                }
            },
            modifier = Modifier.testTag("${tagPrefix}_reset_confirm_dialog")
        )
    }
}

/**
 * Interactive Encrypted Virtual Workspace FS & Lightweight SCM sheet backed by Rust
 * `workspace_scm.rs` (`AES-256-GCM` per-workspace/path AAD, zero `git2`, `0 B` cloud egress).
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun WorkspaceScmSheet(
    client: SelfwareSubstrateClient?,
    onVaultStateChanged: () -> Unit = {},
    onActiveWorkspaceChanged: ((String?) -> Unit)? = null,
    modifier: Modifier = Modifier
) {
    val scope = rememberCoroutineScope()

    var workspaces by remember { mutableStateOf<List<WorkspaceInfo>>(emptyList()) }
    var activeWorkspaceId by remember { mutableStateOf<String?>(null) }
    var files by remember { mutableStateOf<List<WorkspaceFileEntry>>(emptyList()) }
    var commits by remember { mutableStateOf<List<WorkspaceCommitEntry>>(emptyList()) }
    var pqChainVerification by remember { mutableStateOf<WorkspacePqChainVerificationModel?>(null) }
    var pqVerificationError by remember { mutableStateOf<String?>(null) }

    var newWorkspaceId by remember { mutableStateOf("") }
    var newWorkspaceDesc by remember { mutableStateOf("") }
    var filePath by remember { mutableStateOf("notes.md") }
    var fileContent by remember { mutableStateOf("") }
    var commitMessage by remember { mutableStateOf("") }
    var branchName by remember { mutableStateOf("") }

    var isBusy by remember { mutableStateOf(false) }
    var recoveryPending by remember { mutableStateOf(client?.isRollbackRecoveryPending == true) }
    var activeRecoveryGuidance by remember {
        mutableStateOf(
            client?.let {
                AndroidRecoveryGuidance.fromClientState(
                    client = it,
                    draftsPreserved = true
                )
            }
        )
    }
    var statusText by remember { mutableStateOf<String?>(null) }
    var errorText by remember { mutableStateOf<String?>(null) }

    suspend fun reloadWorkspaceState(activeClient: SelfwareSubstrateClient, targetWsId: String? = null) {
        val listRes = withContext(Dispatchers.IO) { activeClient.listWorkspaces() }
        val resolvedId = targetWsId
            ?: listRes.activeWorkspaceId
            ?: listRes.workspaces.firstOrNull { it.isActive }?.workspaceId
            ?: listRes.workspaces.firstOrNull()?.workspaceId
        val filesRes = if (resolvedId != null) {
            withContext(Dispatchers.IO) { runCatching { activeClient.listWorkspaceFiles(resolvedId) }.getOrNull() }
        } else {
            null
        }
        val logRes = if (resolvedId != null) {
            withContext(Dispatchers.IO) { runCatching { activeClient.workspaceLog(resolvedId) }.getOrNull() }
        } else {
            null
        }
        workspaces = listRes.workspaces
        activeWorkspaceId = resolvedId
        onActiveWorkspaceChanged?.invoke(resolvedId)
        files = filesRes?.files.orEmpty()
        commits = logRes?.commits.orEmpty()
        recoveryPending = activeClient.isRollbackRecoveryPending
        activeRecoveryGuidance = AndroidRecoveryGuidance.fromClientState(
            client = activeClient,
            customError = if (!listRes.ok) listRes.error else null,
            protectedStateChanged = false,
            draftsPreserved = fileContent.isNotEmpty() || commitMessage.isNotEmpty() || filePath.isNotBlank()
        )
        // Honest Rule 3: any reload/commit/switch/rollback invalidates prior PQ chain verification
        // until cryptographic ML-DSA-65 chain verification is explicitly run again.
        pqChainVerification = null
        pqVerificationError = null
        if (!listRes.ok && listRes.error != null) {
            errorText = listRes.error
        }
    }

    LaunchedEffect(client) {
        if (client != null) {
            runCatching { reloadWorkspaceState(client) }
                .onFailure { errorText = it.message }
        }
    }

    val activeWorkspace = workspaces.firstOrNull { it.workspaceId == activeWorkspaceId }

    Column(
        modifier = modifier
            .imePadding()
            .verticalScroll(rememberScrollState())
            .padding(16.dp)
            .testTag("workspace_scm_sheet_content"),
        verticalArrangement = Arrangement.spacedBy(14.dp)
    ) {
        // Header Badge Card
        Card(
            colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
            border = BorderStroke(1.dp, SelfwareColors.Hairline),
            shape = RoundedCornerShape(12.dp),
            modifier = Modifier.fillMaxWidth()
        ) {
            Column(
                modifier = Modifier.padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = "ENCRYPTED WORKSPACES & SCM",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        color = SelfwareColors.TextMuted,
                        modifier = Modifier.align(Alignment.CenterVertically)
                    )
                    HonestStatusBadge(
                        label = "AES-256-GCM VAULT · 0 B CLOUD",
                        level = HonestStatusLevel.VERIFIED,
                        modifier = Modifier
                            .align(Alignment.CenterVertically)
                            .testTag("workspace_vault_badge")
                    )
                }
                Text(
                    text = if (activeWorkspace != null) {
                        "Active: ${activeWorkspace.workspaceId} · branch ${activeWorkspace.activeBranch} · ${activeWorkspace.fileCount} files" +
                            if (activeWorkspace.dirty) " (dirty)" else " (clean)"
                    } else {
                        "Create or select an isolated AES-256-GCM workspace to store Micro-App files, branches, and commits."
                    },
                    style = MaterialTheme.typography.bodySmall,
                    color = SelfwareColors.TextSecondary
                )
            }
        }

        if (isBusy) {
            LinearProgressIndicator(
                modifier = Modifier.fillMaxWidth(),
                color = SelfwareColors.Accent
            )
        }

        val effectiveRecoveryGuidance: AndroidRecoveryGuidance? = activeRecoveryGuidance
            ?: client?.let { activeClient ->
                AndroidRecoveryGuidance.fromClientState(
                    client = activeClient,
                    customError = errorText,
                    protectedStateChanged = false,
                    draftsPreserved = fileContent.isNotEmpty() || commitMessage.isNotEmpty() || filePath.isNotBlank()
                )
            }
            ?: if (recoveryPending) {
                AndroidRecoveryGuidance.forRollbackFailure(
                    errorMessage = errorText ?: "Mutations are fenced until the interrupted rollback WAL finishes verified recovery.",
                    opGeneration = client?.lastObservedOpGeneration ?: 1L,
                    protectedStateChanged = false,
                    draftsPreserved = fileContent.isNotEmpty() || commitMessage.isNotEmpty() || filePath.isNotBlank()
                )
            } else {
                null
            }

        if (effectiveRecoveryGuidance != null) {
            ActionableRecoveryCard(
                guidance = effectiveRecoveryGuidance,
                isBusy = isBusy || client == null,
                cardTestTag = "workspace_rollback_recovery_banner",
                retryButtonTestTag = "workspace_retry_rollback_recovery",
                tagPrefix = "workspace_recovery",
                onAction = { action ->
                    val activeClient = client ?: return@ActionableRecoveryCard
                    // Draft preservation guarantee: capture & never overwrite filePath / fileContent / commitMessage!
                    val preservedPath = filePath
                    val preservedContent = fileContent
                    val preservedCommitMsg = commitMessage
                    when (action) {
                        RecoveryNextAction.RETRY -> {
                            errorText = null
                            statusText = null
                            isBusy = true
                            scope.launch {
                                if (activeClient.isEnrollmentRepairRequired) {
                                    val repRes = withContext(Dispatchers.IO) {
                                        runCatching { activeClient.repairEnrollmentState() }
                                    }
                                    repRes.onSuccess { rep ->
                                        if (rep.ok && !rep.enrollmentRepairRequired) {
                                            reloadWorkspaceState(activeClient, activeWorkspaceId)
                                            activeRecoveryGuidance = null
                                            statusText = "${rep.detail} Editor drafts preserved."
                                            onVaultStateChanged()
                                        } else {
                                            activeRecoveryGuidance = AndroidRecoveryGuidance.fromClientState(
                                                client = activeClient,
                                                customError = rep.detail,
                                                protectedStateChanged = rep.protectedStateChanged,
                                                draftsPreserved = true
                                            )
                                            errorText = rep.detail
                                        }
                                    }.onFailure { err ->
                                        errorText = err.message
                                        activeRecoveryGuidance = AndroidRecoveryGuidance.fromClientState(
                                            client = activeClient,
                                            customError = err.message,
                                            draftsPreserved = true
                                        )
                                    }
                                } else {
                                    val recRes = withContext(Dispatchers.IO) {
                                        runCatching { activeClient.recoverPendingRollbacks() }
                                    }
                                    recRes.onSuccess { rec ->
                                        recoveryPending = rec.recoveryPending || activeClient.isRollbackRecoveryPending
                                        if (rec.ok && !rec.recoveryPending) {
                                            reloadWorkspaceState(activeClient, activeWorkspaceId)
                                            activeRecoveryGuidance = null
                                            statusText = "Recovered ${rec.recoveredWorkspaces} rollback journal(s) (gen ${rec.opGeneration}); drafts preserved."
                                            onVaultStateChanged()
                                        } else {
                                            val errMsg = rec.error ?: "Rollback recovery remains pending (gen ${rec.opGeneration})."
                                            errorText = errMsg
                                            activeRecoveryGuidance = AndroidRecoveryGuidance.forRollbackFailure(
                                                errorMessage = errMsg,
                                                opGeneration = rec.opGeneration.coerceAtLeast(activeClient.lastObservedOpGeneration),
                                                protectedStateChanged = false,
                                                draftsPreserved = true
                                            )
                                        }
                                    }.onFailure { err ->
                                        recoveryPending = activeClient.isRollbackRecoveryPending
                                        val errMsg = err.message ?: "Rollback recovery failed."
                                        errorText = errMsg
                                        activeRecoveryGuidance = AndroidRecoveryGuidance.forRollbackFailure(
                                            errorMessage = errMsg,
                                            opGeneration = activeClient.lastObservedOpGeneration,
                                            protectedStateChanged = false,
                                            draftsPreserved = true
                                        )
                                    }
                                }
                                filePath = preservedPath
                                fileContent = preservedContent
                                commitMessage = preservedCommitMsg
                                isBusy = false
                            }
                        }

                        RecoveryNextAction.RESUME -> {
                            errorText = null
                            isBusy = true
                            scope.launch {
                                runCatching { reloadWorkspaceState(activeClient, activeWorkspaceId) }
                                    .onSuccess {
                                        if (!activeClient.isRollbackRecoveryPending &&
                                            !activeClient.isEnrollmentRepairRequired &&
                                            !activeClient.isBiometricKeyRevokedLocked
                                        ) {
                                            activeRecoveryGuidance = null
                                            statusText = "Resumed workspace session (gen ${activeClient.lastObservedOpGeneration}); drafts preserved."
                                        } else {
                                            statusText = "Verified current fence status (gen ${activeClient.lastObservedOpGeneration}); drafts preserved."
                                        }
                                    }
                                    .onFailure { err -> errorText = err.message }
                                filePath = preservedPath
                                fileContent = preservedContent
                                commitMessage = preservedCommitMsg
                                isBusy = false
                            }
                        }

                        RecoveryNextAction.RESTORE_PREVIOUS -> {
                            errorText = null
                            statusText = null
                            isBusy = true
                            scope.launch {
                                val restored = withContext(Dispatchers.IO) {
                                    runCatching {
                                        if (activeClient.isEnrollmentRepairRequired) {
                                            val rep = activeClient.repairEnrollmentState()
                                            if (rep.ok) rep.detail else throw IllegalStateException(rep.detail)
                                        } else {
                                            val rec = activeClient.recoverPendingRollbacks()
                                            if (!rec.ok || rec.recoveryPending) {
                                                throw IllegalStateException(rec.error ?: "Unable to restore previous rollback checkpoint.")
                                            }
                                            "Restored previous verified vault state (gen ${rec.opGeneration}); editor drafts preserved."
                                        }
                                    }
                                }
                                restored.onSuccess { msg ->
                                    reloadWorkspaceState(activeClient, activeWorkspaceId)
                                    activeRecoveryGuidance = null
                                    statusText = msg
                                    onVaultStateChanged()
                                }.onFailure { err ->
                                    val msg = err.message ?: "Restore previous state failed."
                                    errorText = msg
                                    activeRecoveryGuidance = AndroidRecoveryGuidance.forRollbackFailure(
                                        errorMessage = msg,
                                        opGeneration = activeClient.lastObservedOpGeneration,
                                        protectedStateChanged = false,
                                        draftsPreserved = true
                                    )
                                }
                                filePath = preservedPath
                                fileContent = preservedContent
                                commitMessage = preservedCommitMsg
                                isBusy = false
                            }
                        }

                        RecoveryNextAction.INSPECT_DIAGNOSTICS,
                        RecoveryNextAction.RESET_AFTER_CONFIRMATION -> {
                            // Handled inside ActionableRecoveryCard (expand panel / confirmation dialog)
                        }
                    }
                },
                onConfirmReset = {
                    val activeClient = client ?: return@ActionableRecoveryCard
                    val preservedPath = filePath
                    val preservedContent = fileContent
                    val preservedCommitMsg = commitMessage
                    errorText = null
                    statusText = null
                    isBusy = true
                    scope.launch {
                        val res = withContext(Dispatchers.IO) {
                            runCatching {
                                when {
                                    activeClient.isBiometricKeyRevokedLocked -> {
                                        val gen = activeClient.resetRevokedBiometricEnrollment(confirmedByUser = true)
                                        "Reset revoked hardware biometric lock after confirmation (gen $gen); re-enrollment ready, drafts preserved."
                                    }
                                    activeClient.isEnrollmentRepairRequired -> {
                                        val rep = activeClient.repairEnrollmentState()
                                        if (!rep.ok) throw IllegalStateException(rep.detail)
                                        "${rep.detail} Drafts preserved."
                                    }
                                    else -> {
                                        val rec = activeClient.recoverPendingRollbacks()
                                        if (!rec.ok || rec.recoveryPending) {
                                            throw IllegalStateException(rec.error ?: "Recovery reset remains pending.")
                                        }
                                        "Completed confirmed recovery reconciliation (gen ${rec.opGeneration}); drafts preserved."
                                    }
                                }
                            }
                        }
                        res.onSuccess { msg ->
                            reloadWorkspaceState(activeClient, activeWorkspaceId)
                            activeRecoveryGuidance = null
                            statusText = msg
                            onVaultStateChanged()
                        }.onFailure { err ->
                            errorText = err.message ?: "Confirmed recovery reset failed."
                        }
                        filePath = preservedPath
                        fileContent = preservedContent
                        commitMessage = preservedCommitMsg
                        isBusy = false
                    }
                }
            )
        }

        errorText?.let { err ->
            Text(
                text = err,
                style = MaterialTheme.typography.bodySmall,
                color = HonestStatusLevel.BLOCKED.textColor(),
                modifier = Modifier.testTag("workspace_error_text")
            )
        }
        statusText?.let { msg ->
            Text(
                text = msg,
                fontFamily = FontFamily.Monospace,
                fontSize = 11.sp,
                color = HonestStatusLevel.VERIFIED.textColor(),
                modifier = Modifier.testTag("workspace_status_text")
            )
        }

        // 1. Workspace Switcher & Creator
        Card(
            colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
            border = BorderStroke(1.dp, SelfwareColors.Hairline),
            shape = RoundedCornerShape(12.dp),
            modifier = Modifier.fillMaxWidth()
        ) {
            Column(
                modifier = Modifier.padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Text(
                    text = "1. WORKSPACES",
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    color = SelfwareColors.TextMuted
                )
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .horizontalScroll(rememberScrollState())
                        .testTag("workspace_selector_row"),
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    if (workspaces.isEmpty()) {
                        Text(
                            text = "No workspaces created yet.",
                            style = MaterialTheme.typography.bodySmall,
                            color = SelfwareColors.TextMuted
                        )
                    } else {
                        workspaces.forEach { ws ->
                            FilterChip(
                                selected = ws.workspaceId == activeWorkspaceId,
                                onClick = {
                                    val activeClient = client ?: return@FilterChip
                                    errorText = null
                                    statusText = null
                                    isBusy = true
                                    scope.launch {
                                        val res = withContext(Dispatchers.IO) {
                                            runCatching { activeClient.switchWorkspace(ws.workspaceId) }
                                        }
                                        res.onSuccess { mut ->
                                            if (mut.ok) {
                                                reloadWorkspaceState(activeClient, ws.workspaceId)
                                                statusText = "Switched to workspace '${ws.workspaceId}'."
                                                onVaultStateChanged()
                                            } else {
                                                errorText = mut.error ?: "Workspace switch failed."
                                            }
                                        }.onFailure { errorText = it.message }
                                        isBusy = false
                                    }
                                },
                                label = {
                                    Text(
                                        text = "${ws.workspaceId} (${ws.activeBranch})",
                                        fontFamily = FontFamily.Monospace,
                                        fontSize = 11.sp
                                    )
                                },
                                modifier = Modifier.testTag("workspace_chip_${ws.workspaceId}")
                            )
                        }
                    }
                }

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    OutlinedTextField(
                        value = newWorkspaceId,
                        onValueChange = { newWorkspaceId = it },
                        label = { Text("New workspace ID") },
                        placeholder = { Text("clinical_notes") },
                        singleLine = true,
                        modifier = Modifier
                            .weight(1f)
                            .testTag("workspace_create_id_input")
                    )
                    Button(
                        onClick = {
                            val activeClient = client ?: return@Button
                            val id = newWorkspaceId.trim()
                            if (id.isEmpty()) return@Button
                            errorText = null
                            statusText = null
                            isBusy = true
                            scope.launch {
                                val res = withContext(Dispatchers.IO) {
                                    runCatching {
                                        activeClient.createWorkspace(
                                            workspaceId = id,
                                            description = newWorkspaceDesc.trim().ifBlank { null }
                                        )
                                    }
                                }
                                res.onSuccess { mut ->
                                    if (mut.ok) {
                                        newWorkspaceId = ""
                                        newWorkspaceDesc = ""
                                        reloadWorkspaceState(activeClient, id)
                                        statusText = "Created encrypted workspace '$id'."
                                        onVaultStateChanged()
                                    } else {
                                        errorText = mut.error ?: "Create workspace failed."
                                    }
                                }.onFailure { errorText = it.message }
                                isBusy = false
                            }
                        },
                        enabled = !isBusy && client != null && newWorkspaceId.isNotBlank(),
                        colors = ButtonDefaults.buttonColors(
                            containerColor = SelfwareColors.Accent,
                            contentColor = contrastContentColor(SelfwareColors.Accent)
                        ),
                        modifier = Modifier.testTag("workspace_create_button")
                    ) {
                        Text("Create")
                    }
                }
            }
        }

        // 2. Encrypted File Editor & File List
        Card(
            colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
            border = BorderStroke(1.dp, SelfwareColors.Hairline),
            shape = RoundedCornerShape(12.dp),
            modifier = Modifier.fillMaxWidth()
        ) {
            Column(
                modifier = Modifier.padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Text(
                    text = "2. ENCRYPTED FILES",
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    color = SelfwareColors.TextMuted
                )
                OutlinedTextField(
                    value = filePath,
                    onValueChange = { filePath = it },
                    label = { Text("Relative file path") },
                    singleLine = true,
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("workspace_file_path_input")
                )
                OutlinedTextField(
                    value = fileContent,
                    onValueChange = { fileContent = it },
                    label = { Text("Encrypted file content (UTF-8)") },
                    minLines = 2,
                    maxLines = 5,
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("workspace_file_content_input")
                )
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Button(
                        onClick = {
                            val activeClient = client ?: return@Button
                            val wsId = activeWorkspaceId ?: return@Button
                            val rel = filePath.trim()
                            if (rel.isEmpty()) return@Button
                            errorText = null
                            statusText = null
                            isBusy = true
                            scope.launch {
                                val res = withContext(Dispatchers.IO) {
                                    runCatching { activeClient.writeWorkspaceFile(wsId, rel, fileContent) }
                                }
                                res.onSuccess { wr ->
                                    if (wr.ok) {
                                        reloadWorkspaceState(activeClient, wsId)
                                        statusText = "Encrypted & wrote '$rel' (${wr.file?.sizeBytes ?: 0} B)."
                                        onVaultStateChanged()
                                    } else {
                                        errorText = wr.error ?: "Write failed."
                                    }
                                }.onFailure { errorText = it.message }
                                isBusy = false
                            }
                        },
                        enabled = !isBusy && client != null && activeWorkspaceId != null && filePath.isNotBlank(),
                        modifier = Modifier
                            .weight(1f)
                            .testTag("workspace_write_file_button")
                    ) {
                        Text("Encrypt & Write File")
                    }
                    OutlinedButton(
                        onClick = {
                            val activeClient = client ?: return@OutlinedButton
                            val wsId = activeWorkspaceId ?: return@OutlinedButton
                            val rel = filePath.trim()
                            if (rel.isEmpty()) return@OutlinedButton
                            errorText = null
                            isBusy = true
                            scope.launch {
                                val res = withContext(Dispatchers.IO) {
                                    runCatching { activeClient.readWorkspaceFile(wsId, rel) }
                                }
                                res.onSuccess { rd ->
                                    if (rd.ok) {
                                        fileContent = rd.contentUtf8
                                        statusText = "Decrypted '$rel' (${rd.sizeBytes} B)."
                                    } else {
                                        errorText = rd.error ?: "Read failed."
                                    }
                                }.onFailure { errorText = it.message }
                                isBusy = false
                            }
                        },
                        enabled = !isBusy && client != null && activeWorkspaceId != null && filePath.isNotBlank(),
                        modifier = Modifier.testTag("workspace_read_file_button")
                    ) {
                        Text("Read")
                    }
                }

                if (files.isNotEmpty()) {
                    HorizontalDivider(color = SelfwareColors.Hairline)
                    files.forEach { f ->
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .background(SelfwareColors.PanelAlt, RoundedCornerShape(8.dp))
                                .clickable {
                                    val activeClient = client ?: return@clickable
                                    val wsId = activeWorkspaceId ?: return@clickable
                                    filePath = f.relPath
                                    scope.launch {
                                        val rd = withContext(Dispatchers.IO) {
                                            runCatching { activeClient.readWorkspaceFile(wsId, f.relPath) }.getOrNull()
                                        }
                                        if (rd != null && rd.ok) {
                                            fileContent = rd.contentUtf8
                                            statusText = "Loaded '${f.relPath}'."
                                        }
                                    }
                                }
                                .padding(horizontal = 10.dp, vertical = 8.dp)
                                .testTag("workspace_file_row_${f.relPath}"),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Text(
                                text = f.relPath,
                                fontFamily = FontFamily.Monospace,
                                fontSize = 11.sp,
                                color = SelfwareColors.TextPrimary
                            )
                            Text(
                                text = "${f.sizeBytes} B · ${f.sha256.take(8)}",
                                fontFamily = FontFamily.Monospace,
                                fontSize = 10.sp,
                                color = SelfwareColors.TextMuted
                            )
                        }
                    }
                }
            }
        }

        // 3. Lightweight SCM (Commits, Branches & Rollback)
        Card(
            colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
            border = BorderStroke(1.dp, SelfwareColors.Hairline),
            shape = RoundedCornerShape(12.dp),
            modifier = Modifier.fillMaxWidth()
        ) {
            Column(
                modifier = Modifier.padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Text(
                    text = "3. VAULT SCM (COMMITS, BRANCHES & ROLLBACK)",
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    color = SelfwareColors.TextMuted
                )

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    OutlinedTextField(
                        value = commitMessage,
                        onValueChange = { commitMessage = it },
                        label = { Text("Commit checkpoint message") },
                        singleLine = true,
                        modifier = Modifier
                            .weight(1f)
                            .testTag("workspace_commit_message_input")
                    )
                    Button(
                        onClick = {
                            val activeClient = client ?: return@Button
                            val wsId = activeWorkspaceId ?: return@Button
                            val msg = commitMessage.trim()
                            if (msg.isEmpty()) return@Button
                            errorText = null
                            isBusy = true
                            scope.launch {
                                val res = withContext(Dispatchers.IO) {
                                    runCatching { activeClient.commitWorkspace(wsId, msg) }
                                }
                                res.onSuccess { cm ->
                                    if (cm.ok) {
                                        commitMessage = ""
                                        reloadWorkspaceState(activeClient, wsId)
                                        statusText = "Committed ${cm.commitHash.take(7)} on '${cm.branch}'."
                                        onVaultStateChanged()
                                    } else {
                                        errorText = cm.error ?: "Commit failed."
                                    }
                                }.onFailure { errorText = it.message }
                                isBusy = false
                            }
                        },
                        enabled = !isBusy && client != null && activeWorkspaceId != null && commitMessage.isNotBlank(),
                        modifier = Modifier.testTag("workspace_commit_button")
                    ) {
                        Text("Commit")
                    }
                }

                // Branch Create & Switch
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    OutlinedTextField(
                        value = branchName,
                        onValueChange = { branchName = it },
                        label = { Text("Branch name") },
                        singleLine = true,
                        modifier = Modifier
                            .weight(1f)
                            .testTag("workspace_branch_name_input")
                    )
                    OutlinedButton(
                        onClick = {
                            val activeClient = client ?: return@OutlinedButton
                            val wsId = activeWorkspaceId ?: return@OutlinedButton
                            val br = branchName.trim()
                            if (br.isEmpty()) return@OutlinedButton
                            errorText = null
                            isBusy = true
                            scope.launch {
                                val res = withContext(Dispatchers.IO) {
                                    runCatching { activeClient.createWorkspaceBranch(wsId, br) }
                                }
                                res.onSuccess { bRes ->
                                    if (bRes.ok) {
                                        branchName = ""
                                        reloadWorkspaceState(activeClient, wsId)
                                        statusText = "Created branch '${bRes.branch}'."
                                        onVaultStateChanged()
                                    } else {
                                        errorText = bRes.error ?: "Branch create failed."
                                    }
                                }.onFailure { errorText = it.message }
                                isBusy = false
                            }
                        },
                        enabled = !isBusy && client != null && activeWorkspaceId != null && branchName.isNotBlank(),
                        modifier = Modifier.testTag("workspace_branch_create_button")
                    ) {
                        Text("Branch")
                    }
                }

                if (activeWorkspace != null && activeWorkspace.branches.isNotEmpty()) {
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        activeWorkspace.branches.forEach { br ->
                            FilterChip(
                                selected = br == activeWorkspace.activeBranch,
                                onClick = {
                                    val activeClient = client ?: return@FilterChip
                                    val wsId = activeWorkspaceId ?: return@FilterChip
                                    if (br == activeWorkspace.activeBranch) return@FilterChip
                                    errorText = null
                                    isBusy = true
                                    scope.launch {
                                        val res = withContext(Dispatchers.IO) {
                                            runCatching { activeClient.switchWorkspaceBranch(wsId, br) }
                                        }
                                        res.onSuccess { bRes ->
                                            if (bRes.ok) {
                                                reloadWorkspaceState(activeClient, wsId)
                                                statusText = "Switched branch to '${bRes.branch}'."
                                                onVaultStateChanged()
                                            } else {
                                                errorText = bRes.error ?: "Branch switch failed."
                                            }
                                        }.onFailure { errorText = it.message }
                                        isBusy = false
                                    }
                                },
                                label = {
                                    Text(
                                        text = "branch:$br",
                                        fontFamily = FontFamily.Monospace,
                                        fontSize = 11.sp
                                    )
                                },
                                modifier = Modifier.testTag("workspace_branch_switch_$br")
                            )
                        }
                    }
                }

                // Post-Quantum ML-DSA-65 Commit Chain Verification Header
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    OutlinedButton(
                        onClick = {
                            val activeClient = client ?: return@OutlinedButton
                            val wsId = activeWorkspaceId ?: return@OutlinedButton
                            errorText = null
                            statusText = null
                            isBusy = true
                            scope.launch {
                                val res = withContext(Dispatchers.IO) {
                                    runCatching { activeClient.verifyWorkspacePqChain(wsId) }
                                }
                                res.onSuccess { report ->
                                    pqChainVerification = report
                                    if (report.valid) {
                                        pqVerificationError = null
                                        statusText = "Verified PQ commit chain (${report.pqSignedCommits}/${report.commitsChecked} ML-DSA-65 commits, ${report.cloudEgressBytes} B cloud)."
                                    } else {
                                        val err = report.error ?: "PQ commit chain verification failed."
                                        pqVerificationError = err
                                        errorText = err
                                    }
                                }.onFailure { err ->
                                    pqChainVerification = null
                                    val msg = err.message ?: "PQ chain verification failed."
                                    pqVerificationError = msg
                                    errorText = msg
                                }
                                isBusy = false
                            }
                        },
                        enabled = !isBusy && client != null && activeWorkspaceId != null && commits.isNotEmpty(),
                        modifier = Modifier
                            .heightIn(min = 48.dp)
                            .testTag("workspace_verify_pq_chain_button")
                    ) {
                        Text("Verify PQ Chain", fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
                    }

                    val chainReport = pqChainVerification
                    val chainErr = pqVerificationError
                    if (chainErr != null || chainReport?.valid == false) {
                        HonestStatusBadge(
                            label = "CHAIN TAMPER DETECTED",
                            level = HonestStatusLevel.BLOCKED,
                            modifier = Modifier
                                .align(Alignment.CenterVertically)
                                .testTag("workspace_pq_chain_status_badge")
                        )
                    } else if (chainReport?.valid == true) {
                        HonestStatusBadge(
                            label = "VERIFIED (${chainReport.pqSignedCommits}/${chainReport.commitsChecked} ML-DSA-65)",
                            level = HonestStatusLevel.VERIFIED,
                            modifier = Modifier
                                .align(Alignment.CenterVertically)
                                .testTag("workspace_pq_chain_status_badge")
                        )
                    }
                }

                // Commit Log + Honest ML-DSA-65 Attestation Badges + 1-Tap Rollback
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("workspace_commit_log_list"),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    if (commits.isEmpty()) {
                        Text(
                            text = "No commits yet on active branch.",
                            style = MaterialTheme.typography.bodySmall,
                            color = SelfwareColors.TextMuted
                        )
                    } else {
                        commits.forEach { cm ->
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .background(SelfwareColors.PanelAlt, RoundedCornerShape(8.dp))
                                    .padding(10.dp),
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                                verticalAlignment = Alignment.CenterVertically
                            ) {
                                Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                                    Text(
                                        text = "${cm.shortHash} · ${cm.message}",
                                        style = MaterialTheme.typography.bodySmall,
                                        fontWeight = FontWeight.SemiBold,
                                        color = SelfwareColors.TextPrimary
                                    )
                                    Text(
                                        text = "${cm.branch} · ${cm.fileCount} files" +
                                            (cm.pqSignerFingerprintHex?.take(8)?.let { " · fp:$it" }.orEmpty()),
                                        fontFamily = FontFamily.Monospace,
                                        fontSize = 10.sp,
                                        color = SelfwareColors.TextMuted
                                    )
                                    WorkspaceCommitPqBadge(
                                        shortHash = cm.shortHash,
                                        pqSigned = cm.pqSigned,
                                        chainVerification = pqChainVerification,
                                        verificationError = pqVerificationError
                                    )
                                }
                                OutlinedButton(
                                    onClick = {
                                        val activeClient = client ?: return@OutlinedButton
                                        val wsId = activeWorkspaceId ?: return@OutlinedButton
                                        errorText = null
                                        isBusy = true
                                        scope.launch {
                                            val res = withContext(Dispatchers.IO) {
                                                runCatching { activeClient.rollbackWorkspace(wsId, cm.commitId) }
                                            }
                                            res.onSuccess { rb ->
                                                recoveryPending = rb.recoveryPending || activeClient.isRollbackRecoveryPending
                                                if (rb.ok && !rb.recoveryPending) {
                                                    reloadWorkspaceState(activeClient, wsId)
                                                    activeRecoveryGuidance = null
                                                    statusText = "Rolled back to ${rb.headCommit?.take(7) ?: cm.shortHash}."
                                                    onVaultStateChanged()
                                                } else {
                                                    val errMsg = rb.error ?: "Rollback failed."
                                                    errorText = errMsg
                                                    activeRecoveryGuidance = AndroidRecoveryGuidance.forRollbackFailure(
                                                        errorMessage = errMsg,
                                                        opGeneration = rb.opGeneration.coerceAtLeast(activeClient.lastObservedOpGeneration),
                                                        protectedStateChanged = false,
                                                        draftsPreserved = fileContent.isNotEmpty() || commitMessage.isNotEmpty() || filePath.isNotBlank()
                                                    )
                                                }
                                            }.onFailure { err ->
                                                recoveryPending = activeClient.isRollbackRecoveryPending
                                                val errMsg = err.message ?: "Rollback failed."
                                                errorText = errMsg
                                                activeRecoveryGuidance = AndroidRecoveryGuidance.forRollbackFailure(
                                                    errorMessage = errMsg,
                                                    opGeneration = activeClient.lastObservedOpGeneration,
                                                    protectedStateChanged = false,
                                                    draftsPreserved = fileContent.isNotEmpty() || commitMessage.isNotEmpty() || filePath.isNotBlank()
                                                )
                                            }
                                            isBusy = false
                                        }
                                    },
                                    enabled = !isBusy,
                                    modifier = Modifier.testTag("workspace_rollback_${cm.shortHash}")
                                ) {
                                    Text("Rollback", fontSize = 11.sp)
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
