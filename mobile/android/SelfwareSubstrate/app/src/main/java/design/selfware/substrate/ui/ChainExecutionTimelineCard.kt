package design.selfware.substrate.ui

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Undo
import androidx.compose.material.icons.filled.Cancel
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material.icons.filled.PauseCircle
import androidx.compose.material.icons.filled.VerifiedUser
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import design.selfware.substrate.bridge.ChainRollbackState
import design.selfware.substrate.bridge.ChainStepOutcome
import design.selfware.substrate.bridge.ChainedVoiceDispatchResult
import design.selfware.substrate.bridge.WorkspacePqChainVerificationModel
import kotlin.math.roundToInt

/**
 * Compact 1..3 step timeline card anchored beneath safe-area top inset inside `MainActivity`
 * showing tool name, resolved `$LAST_APP_ID` / `$LAST_WS_ID` chips, per-step latency, honest
 * status icons, `0 B CLOUD` badge, and a 1-tap atomic `HEAD~1` / pre-chain snapshot rollback CTA.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun ChainExecutionTimelineCard(
    chain: ChainedVoiceDispatchResult,
    onAtomicRollback: (ChainedVoiceDispatchResult) -> Unit,
    onDismiss: () -> Unit,
    accentColor: Color = SelfwareColors.Accent,
    modifier: Modifier = Modifier
) {
    val palette = LocalSelfwarePalette.current
    var isExpanded by remember(chain.rollbackSnapshotId, chain.tools) { mutableStateOf(true) }

    val (badgeLabel, badgeLevel) = when (chain.rollbackState) {
        is ChainRollbackState.RollingBack -> "ROLLING BACK..." to HonestStatusLevel.PARTIAL
        is ChainRollbackState.RolledBack -> "ROLLED BACK (HEAD~1)" to HonestStatusLevel.INFO
        is ChainRollbackState.Failed -> "ROLLBACK FAILED" to HonestStatusLevel.BLOCKED
        is ChainRollbackState.Available -> {
            val total = maxOf(chain.steps.size, chain.tools.size)
            val okCount = chain.steps.count { it.ok }
            when {
                chain.pausedForClarification -> "PAUSED · CLARIFY" to HonestStatusLevel.PARTIAL
                chain.ok -> "CHAIN COMPLETE ($okCount/$total)" to HonestStatusLevel.VERIFIED
                else -> {
                    val failedStep = (chain.steps.indexOfFirst { !it.ok }.takeIf { it >= 0 } ?: 0) + 1
                    "HALTED ON STEP $failedStep" to HonestStatusLevel.BLOCKED
                }
            }
        }
    }

    val rollbackButtonLabel = remember(chain.rollbackTargets) {
        val wsTarget = chain.rollbackTargets.firstOrNull { !it.workspaceId.isNullOrBlank() }
        val ref = wsTarget?.targetRef?.takeIf { it.isNotBlank() } ?: "HEAD~1"
        "Rollback ($ref)"
    }

    Surface(
        color = palette.panel.copy(alpha = 0.98f),
        shape = RoundedCornerShape(14.dp),
        border = BorderStroke(1.2.dp, accentColor.copy(alpha = 0.45f)),
        shadowElevation = 6.dp,
        modifier = modifier
            .safeDrawingPadding()
            .fillMaxWidth()
            .widthIn(max = 720.dp)
            .testTag("chain_execution_timeline_card")
    ) {
        Column(
            modifier = Modifier
                .verticalScroll(rememberScrollState())
                .padding(12.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            // Header row
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                FlowRow(
                    modifier = Modifier.weight(1f),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp)
                ) {
                    HonestStatusBadge(
                        label = badgeLabel,
                        level = badgeLevel,
                        modifier = Modifier.testTag("chain_status_badge")
                    )
                    HonestStatusBadge(
                        label = "${chain.cloudEgressBytes} B CLOUD",
                        level = if (chain.cloudEgressBytes == 0L) {
                            HonestStatusLevel.VERIFIED
                        } else {
                            HonestStatusLevel.BLOCKED
                        },
                        modifier = Modifier.testTag("chain_egress_badge")
                    )
                }

                IconButton(
                    onClick = { isExpanded = !isExpanded },
                    modifier = Modifier
                        .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                        .testTag("chain_expand_toggle")
                        .semantics {
                            contentDescription = if (isExpanded) "Collapse chain timeline" else "Expand chain timeline"
                        }
                ) {
                    Icon(
                        imageVector = if (isExpanded) Icons.Default.KeyboardArrowUp else Icons.Default.KeyboardArrowDown,
                        contentDescription = null,
                        tint = palette.textSecondary
                    )
                }

                IconButton(
                    onClick = onDismiss,
                    modifier = Modifier
                        .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                        .testTag("chain_dismiss_button")
                        .semantics { contentDescription = "Dismiss chain execution timeline" }
                ) {
                    Icon(
                        imageVector = Icons.Default.Close,
                        contentDescription = null,
                        tint = palette.textSecondary
                    )
                }
            }

            AnimatedVisibility(visible = isExpanded) {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    val visibleSteps = chain.steps.take(3)
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .testTag("chain_steps_list"),
                        verticalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        visibleSteps.forEachIndexed { idx, step ->
                            ChainStepRow(
                                step = step,
                                chain = chain,
                                displayNumber = idx + 1,
                                isLast = idx == visibleSteps.lastIndex
                            )
                        }
                    }

                    if (chain.canRollback) {
                        ChainRollbackFooter(
                            chain = chain,
                            rollbackButtonLabel = rollbackButtonLabel,
                            onAtomicRollback = onAtomicRollback
                        )
                    }
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ChainStepRow(
    step: ChainStepOutcome,
    chain: ChainedVoiceDispatchResult,
    displayNumber: Int,
    isLast: Boolean
) {
    val palette = LocalSelfwarePalette.current
    val (statusIcon, statusTint) = when {
        step.status == "paused_clarification" ->
            Icons.Default.PauseCircle to HonestStatusLevel.PARTIAL.textColor()
        step.ok && step.status == "ok" ->
            Icons.Default.CheckCircle to HonestStatusLevel.VERIFIED.textColor()
        else ->
            Icons.Default.Cancel to HonestStatusLevel.BLOCKED.textColor()
    }

    val placeholderBadges = remember(step, chain.lastAppId, chain.lastWsId) {
        buildList {
            val resolvedApp = step.appId ?: chain.lastAppId
            val resolvedWs = step.workspaceId ?: chain.lastWsId
            for (placeholder in step.substitutedPlaceholders) {
                when {
                    placeholder == "\$LAST_APP_ID" && !resolvedApp.isNullOrBlank() ->
                        add("\$LAST_APP_ID → $resolvedApp")
                    placeholder == "\$LAST_WS_ID" && !resolvedWs.isNullOrBlank() ->
                        add("\$LAST_WS_ID → $resolvedWs")
                    else -> add(placeholder)
                }
            }
            if (isEmpty()) {
                step.appId?.takeIf { it.isNotBlank() }?.let { add("app: $it") }
                step.workspaceId?.takeIf { it.isNotBlank() }?.let { add("ws: $it") }
            }
        }
    }

    Row(
        modifier = Modifier
            .fillMaxWidth()
            .background(palette.panelAlt, RoundedCornerShape(10.dp))
            .padding(8.dp)
            .testTag("chain_step_row_${step.stepIndex}"),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.Top
    ) {
        // Step index badge + vertical connector (scales dynamically with fontScale to prevent clipping at 2.0x)
        val stepBadgeSize = scaledCircularBadgeSize(24.dp)
        Column(horizontalAlignment = Alignment.CenterHorizontally) {
            Box(
                modifier = Modifier
                    .testTag("chain_step_badge_${step.stepIndex}")
                    .defaultMinSize(minWidth = stepBadgeSize, minHeight = stepBadgeSize)
                    .clip(CircleShape)
                    .background(statusTint.copy(alpha = 0.16f))
                    .padding(horizontal = 4.dp, vertical = 2.dp),
                contentAlignment = Alignment.Center
            ) {
                Text(
                    text = ltrToken(displayNumber.toString()),
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    lineHeight = 15.sp,
                    fontWeight = FontWeight.Bold,
                    maxLines = 1,
                    softWrap = false,
                    color = statusTint
                )
            }
            if (!isLast) {
                Box(
                    modifier = Modifier
                        .padding(top = 2.dp)
                        .width(2.dp)
                        .height(16.dp)
                        .background(palette.hairline)
                )
            }
        }

        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(4.dp)
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text(
                    text = ltrToken(step.tool),
                    fontFamily = FontFamily.Monospace,
                    fontSize = 12.sp,
                    fontWeight = FontWeight.Bold,
                    color = palette.textPrimary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f)
                )

                if (step.fastPath) {
                    Text(
                        text = ltrToken("FAST"),
                        fontFamily = FontFamily.Monospace,
                        fontSize = 10.sp,
                        fontWeight = FontWeight.Bold,
                        color = HonestStatusLevel.VERIFIED.textColor(),
                        modifier = Modifier
                            .background(
                                palette.statusVerified.copy(alpha = if (palette.isDark) 0.16f else 0.08f),
                                RoundedCornerShape(4.dp)
                            )
                            .padding(horizontal = 5.dp, vertical = 2.dp)
                    )
                }

                step.elapsedMs?.let { ms ->
                    Text(
                        text = ltrToken(if (ms < 1.0) "<1 ms" else "${ms.roundToInt()} ms"),
                        fontFamily = FontFamily.Monospace,
                        fontSize = 10.sp,
                        color = palette.textMuted,
                        maxLines = 1,
                        softWrap = false,
                        modifier = Modifier.testTag("chain_step_latency_${step.stepIndex}")
                    )
                }

                Icon(
                    imageVector = statusIcon,
                    contentDescription = "Step $displayNumber status: ${step.status}",
                    tint = statusTint,
                    modifier = Modifier.size(18.dp)
                )
            }

            if (placeholderBadges.isNotEmpty()) {
                val chipBg = palette.accent.copy(alpha = if (palette.isDark) 0.16f else 0.08f)
                val chipInk = accessibleAccentInk(
                    palette.accent,
                    compositeColorOver(chipBg, palette.panelAlt),
                    palette.isDark
                )
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp)
                ) {
                    placeholderBadges.forEachIndexed { badgeIdx, label ->
                        Text(
                            text = ltrToken(label),
                            fontFamily = FontFamily.Monospace,
                            fontSize = 10.sp,
                            fontWeight = FontWeight.SemiBold,
                            color = chipInk,
                            maxLines = 2,
                            softWrap = true,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier
                                .background(chipBg, RoundedCornerShape(12.dp))
                                .border(
                                    BorderStroke(1.dp, palette.accent.copy(alpha = 0.45f)),
                                    RoundedCornerShape(12.dp)
                                )
                                .padding(horizontal = 8.dp, vertical = 3.dp)
                                .testTag("chain_step_placeholder_${step.stepIndex}_$badgeIdx")
                        )
                    }
                }
            }

            if (step.newVersion != null) {
                val suffix = if (step.appliedChanges.isEmpty()) "" else " · ${step.appliedChanges.joinToString(", ")}"
                Text(
                    text = ltrToken("Updated to v${step.newVersion}$suffix"),
                    fontFamily = FontFamily.Monospace,
                    fontSize = 10.sp,
                    color = palette.textSecondary
                )
            } else if (!step.errorCode.isNullOrBlank()) {
                Text(
                    text = ltrToken("Error: ${step.errorCode}"),
                    fontFamily = FontFamily.Monospace,
                    fontSize = 10.sp,
                    color = HonestStatusLevel.BLOCKED.textColor()
                )
            }
        }
    }
}

@Composable
private fun ChainRollbackFooter(
    chain: ChainedVoiceDispatchResult,
    rollbackButtonLabel: String,
    onAtomicRollback: (ChainedVoiceDispatchResult) -> Unit
) {
    val palette = LocalSelfwarePalette.current
    when (val state = chain.rollbackState) {
        is ChainRollbackState.Available -> {
            val partialInk = HonestStatusLevel.PARTIAL.textColor()
            OutlinedButton(
                onClick = { onAtomicRollback(chain) },
                border = BorderStroke(1.2.dp, palette.statusPartial.copy(alpha = 0.65f)),
                colors = ButtonDefaults.outlinedButtonColors(
                    containerColor = palette.statusPartial.copy(alpha = if (palette.isDark) 0.16f else 0.08f),
                    contentColor = partialInk
                ),
                shape = RoundedCornerShape(10.dp),
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 48.dp)
                    .testTag("chain_atomic_rollback_button")
                    .semantics {
                        contentDescription = "Atomically roll back chained changes to pre-chain snapshot"
                    }
            ) {
                if (LocalDensity.current.fontScale >= 1.5f) {
                    Column(
                        modifier = Modifier.fillMaxWidth(),
                        verticalArrangement = Arrangement.spacedBy(2.dp)
                    ) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp)
                        ) {
                            Icon(
                                imageVector = Icons.AutoMirrored.Filled.Undo,
                                contentDescription = null,
                                modifier = Modifier.size(18.dp)
                            )
                            Text(
                                text = ltrToken(rollbackButtonLabel),
                                fontWeight = FontWeight.Bold,
                                maxLines = 2,
                                softWrap = true,
                                overflow = TextOverflow.Ellipsis
                            )
                        }
                        Text(
                            text = "Pre-chain snapshot",
                            fontFamily = FontFamily.Monospace,
                            fontSize = 10.sp,
                            color = partialInk
                        )
                    }
                } else {
                    Icon(
                        imageVector = Icons.AutoMirrored.Filled.Undo,
                        contentDescription = null,
                        modifier = Modifier.size(18.dp)
                    )
                    Spacer(modifier = Modifier.size(8.dp))
                    Text(
                        text = ltrToken(rollbackButtonLabel),
                        fontWeight = FontWeight.Bold,
                        modifier = Modifier.weight(1f)
                    )
                    Text(
                        text = "Pre-chain snapshot",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 10.sp,
                        color = partialInk
                    )
                }
            }
        }

        is ChainRollbackState.RollingBack -> {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 48.dp)
                    .background(palette.statusPartial.copy(alpha = 0.10f), RoundedCornerShape(10.dp))
                    .padding(horizontal = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                CircularProgressIndicator(
                    strokeWidth = 2.dp,
                    color = HonestStatusLevel.PARTIAL.textColor(),
                    modifier = Modifier.size(18.dp)
                )
                Text(
                    text = "Restoring pre-chain snapshot...",
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = HonestStatusLevel.PARTIAL.textColor()
                )
            }
        }

        is ChainRollbackState.RolledBack -> {
            val infoInk = HonestStatusLevel.INFO.textColor()
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(palette.statusInfo.copy(alpha = 0.10f), RoundedCornerShape(10.dp))
                    .padding(10.dp)
                    .testTag("chain_rollback_summary"),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Icon(
                    imageVector = Icons.Default.VerifiedUser,
                    contentDescription = null,
                    tint = infoInk,
                    modifier = Modifier.size(18.dp)
                )
                Text(
                    text = ltrToken(state.summary),
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = infoInk
                )
            }
        }

        is ChainRollbackState.Failed -> {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(
                    text = ltrToken(state.message),
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    color = HonestStatusLevel.BLOCKED.textColor(),
                    modifier = Modifier.testTag("chain_rollback_error")
                )
                OutlinedButton(
                    onClick = { onAtomicRollback(chain) },
                    border = BorderStroke(1.dp, palette.statusBlocked.copy(alpha = 0.6f)),
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp)
                        .testTag("chain_atomic_rollback_button")
                ) {
                    Text(
                        text = ltrToken("Retry $rollbackButtonLabel"),
                        color = HonestStatusLevel.BLOCKED.textColor(),
                        fontWeight = FontWeight.Bold
                    )
                }
            }
        }
    }
}

// MARK: - Reusable Honest ML-DSA-65 Workspace Commit Badge (WorkspaceScmSheet Hook)

/**
 * Honest post-quantum attestation badge for `WorkspaceScmSheet` commit rows (AGENTS.md Rule 3:
 * never renders green [HonestStatusLevel.VERIFIED] until cryptographic chain verification passes).
 */
@Composable
fun WorkspaceCommitPqBadge(
    shortHash: String,
    pqSigned: Boolean,
    chainVerification: WorkspacePqChainVerificationModel? = null,
    verificationError: String? = null,
    modifier: Modifier = Modifier
) {
    val (label, level) = when {
        verificationError != null || chainVerification?.valid == false ->
            "CHAIN TAMPER DETECTED" to HonestStatusLevel.BLOCKED
        pqSigned && chainVerification?.valid == true ->
            "ML-DSA-65 VERIFIED" to HonestStatusLevel.VERIFIED
        pqSigned ->
            "ML-DSA-65 SIGNED · UNVERIFIED" to HonestStatusLevel.PARTIAL
        else ->
            "UNSIGNED (v1)" to HonestStatusLevel.NEUTRAL
    }
    HonestStatusBadge(
        label = label,
        level = level,
        modifier = modifier.testTag("commit_pq_badge_$shortHash")
    )
}
