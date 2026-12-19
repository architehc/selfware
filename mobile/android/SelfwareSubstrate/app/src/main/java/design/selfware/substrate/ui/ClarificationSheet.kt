package design.selfware.substrate.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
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
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.HelpOutline
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Fingerprint
import androidx.compose.material.icons.filled.GppMaybe
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.ModalBottomSheetProperties
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.SheetValue
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import design.selfware.substrate.bridge.BiometricApprovalProofModel
import design.selfware.substrate.bridge.VoiceClarificationPayload
import kotlinx.coroutines.launch
import java.util.Locale

private val CriticalActionRoseFill = Color(0xFFBE123C) // WCAG AA >= 6.3:1 with Color.White
private val PrimaryActionCobaltFill = Color(0xFF1D4ED8) // WCAG AA >= 7.1:1 with Color.White

/** Honest fallback label when hardware biometric signing posture has not been probed (`AGENTS.md` Rule 3). */
const val UNPROBED_BIOMETRIC_POSTURE_LABEL: String = "UNPROBED / BIOMETRIC REQUIRED"

/**
 * Resolves an honest hardware biometric gate posture label (`AGENTS.md` Rule 3).
 *
 * Never hardcodes, defaults to, or leaks `"strongbox"` from a vault wrapping key when the actual
 * biometric signing key hardware probe is absent, unavailable, software-backed, or TEE-only.
 */
fun resolveHonestBiometricPostureLabel(
    rawPosture: String?,
    availability: AndroidBiometricAvailability = AndroidBiometricAvailability.READY
): String {
    if (availability != AndroidBiometricAvailability.READY) {
        return UNPROBED_BIOMETRIC_POSTURE_LABEL
    }
    val trimmed = rawPosture?.trim().orEmpty()
    if (trimmed.isEmpty()) {
        return UNPROBED_BIOMETRIC_POSTURE_LABEL
    }
    val normalized = trimmed.lowercase(Locale.US)
    return when {
        normalized == "unknown" ||
            normalized == "unprobed" ||
            normalized == "unmeasured" ||
            normalized == "none" ||
            normalized == "null" ||
            normalized.startsWith("unprobed_") ||
            normalized.startsWith("unprobed ") ||
            normalized.contains("vault_wrap=") -> UNPROBED_BIOMETRIC_POSTURE_LABEL
        normalized == "software" || normalized == "software_fallback" -> "software (not hardware-backed)"
        normalized == "trusted_environment" || normalized == "tee" -> "trusted_environment (TEE-only)"
        normalized == "strongbox_declared" -> "strongbox_declared (unverified API<31)"
        normalized == "strongbox" -> "strongbox"
        else -> trimmed
    }
}

/**
 * Material 3 modal bottom sheet consuming Rust `ask_clarification` payloads:
 * - Standard mode (`!payload.isBiometricGated`): 1-tap dynamic option pills (`<= 4`, `>= 48.dp`).
 * - Critical mode (`payload.isBiometricGated`): fail-closed non-dismissible sheet requiring
 *   hardware biometric confirmation (`BiometricGateAuthenticating`) before any destructive or
 *   wallet/identity operation can proceed.
 */
@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
fun ClarificationSheet(
    payload: VoiceClarificationPayload,
    biometricGate: BiometricGateAuthenticating,
    onSelectOption: (option: String, proof: BiometricApprovalProofModel?) -> Unit,
    onCancel: () -> Unit,
    accentColor: Color = SelfwareColors.Accent,
    modifier: Modifier = Modifier,
    hasMeasuredZeroEgressReceipt: Boolean = false
) {
    val isCritical = payload.isBiometricGated
    val sheetState = rememberModalBottomSheetState(
        skipPartiallyExpanded = true,
        confirmValueChange = { target ->
            !(isCritical && target == SheetValue.Hidden)
        }
    )

    ModalBottomSheet(
        onDismissRequest = {
            if (!isCritical && payload.dismissible) {
                onCancel()
            }
        },
        sheetState = sheetState,
        properties = ModalBottomSheetProperties(
            shouldDismissOnBackPress = !isCritical && payload.dismissible
        ),
        containerColor = SelfwareColors.Panel,
        contentColor = SelfwareColors.TextPrimary,
        dragHandle = if (isCritical) null else {
            { androidx.compose.material3.BottomSheetDefaults.DragHandle() }
        },
        modifier = modifier
    ) {
        ClarificationSheetContent(
            payload = payload,
            biometricGate = biometricGate,
            onSelectOption = onSelectOption,
            onCancel = onCancel,
            accentColor = accentColor,
            modifier = Modifier
                .fillMaxWidth()
                .safeDrawingPadding(),
            hasMeasuredZeroEgressReceipt = hasMeasuredZeroEgressReceipt
        )
    }
}

/**
 * Stateless sheet body extracted so Compose UI tests can render & assert geometry/contrast
 * directly in addition to modal sheet presentation.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun ClarificationSheetContent(
    payload: VoiceClarificationPayload,
    biometricGate: BiometricGateAuthenticating,
    onSelectOption: (option: String, proof: BiometricApprovalProofModel?) -> Unit,
    onCancel: () -> Unit,
    accentColor: Color = SelfwareColors.Accent,
    modifier: Modifier = Modifier,
    hasMeasuredZeroEgressReceipt: Boolean = false
) {
    val palette = LocalSelfwarePalette.current
    val scope = rememberCoroutineScope()
    val isCritical = payload.isBiometricGated
    val options = remember(payload) { payload.clampedOptions }

    var selectedCriticalOption by remember(payload.confirmationNonce) {
        mutableStateOf(options.firstOrNull())
    }
    var isAuthenticating by remember(payload.confirmationNonce) { mutableStateOf(false) }
    var biometricError by remember(payload.confirmationNonce) { mutableStateOf<String?>(null) }
    var authenticatedPosture by remember(payload.confirmationNonce) { mutableStateOf<String?>(null) }

    val biometricAvailability = runCatching { biometricGate.probeAvailability() }
        .getOrDefault(AndroidBiometricAvailability.UNSUPPORTED)
    val rawHardwarePosture = authenticatedPosture
        ?: runCatching { biometricGate.hardwarePostureLabel() }.getOrNull()
    val honestHardwarePosture = resolveHonestBiometricPostureLabel(
        rawPosture = rawHardwarePosture,
        availability = biometricAvailability
    )

    val riskLevelBadge = when (payload.riskLevel.lowercase(Locale.US)) {
        "critical" -> HonestStatusLevel.BLOCKED
        "high", "medium" -> HonestStatusLevel.PARTIAL
        else -> HonestStatusLevel.INFO
    }
    val riskLabel = if (isCritical) {
        "CRITICAL · BIOMETRIC REQUIRED"
    } else {
        "CLARIFY · ${payload.domain.uppercase(Locale.US)}"
    }

    Column(
        modifier = modifier
            .safeDrawingPadding()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 18.dp, vertical = 14.dp)
            .testTag(if (isCritical) "v44_biometric_clarification_sheet" else "v44_clarification_sheet"),
        verticalArrangement = Arrangement.spacedBy(14.dp)
    ) {
        // Header row: weight the leading icon+badge group so the 48.dp dismiss button is NEVER
        // compressed below Material 3 touch-target bounds at fontScale = 2.0f.
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            Row(
                modifier = Modifier.weight(1f),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Icon(
                    imageVector = if (isCritical) Icons.Default.GppMaybe else Icons.AutoMirrored.Filled.HelpOutline,
                    contentDescription = null,
                    tint = if (isCritical) {
                        HonestStatusLevel.BLOCKED.textColor()
                    } else {
                        HonestStatusLevel.INFO.textColor()
                    },
                    modifier = Modifier.size(22.dp)
                )
                HonestStatusBadge(
                    label = riskLabel,
                    level = riskLevelBadge,
                    modifier = Modifier
                        .weight(1f, fill = false)
                        .testTag("v44_clarify_risk_badge")
                )
            }
            if (payload.dismissible && !isCritical) {
                IconButton(
                    onClick = onCancel,
                    modifier = Modifier
                        .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                        .testTag("v44_clarify_dismiss")
                        .semantics { contentDescription = "Dismiss clarification" }
                ) {
                    Icon(
                        imageVector = Icons.Default.Close,
                        contentDescription = null,
                        tint = SelfwareColors.TextSecondary
                    )
                }
            }
        }

        // Question text
        Text(
            text = payload.question,
            style = MaterialTheme.typography.titleMedium,
            fontWeight = FontWeight.SemiBold,
            color = SelfwareColors.TextPrimary,
            modifier = Modifier
                .fillMaxWidth()
                .testTag("v44_clarify_question")
                .semantics { heading() }
        )

        // Context / Nonce metadata card
        if (payload.pendingTool != null || payload.pendingTarget != null || isCritical) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(
                        color = if (isCritical) {
                            SelfwareColors.StatusBlocked.copy(alpha = if (palette.isDark) 0.14f else 0.08f)
                        } else {
                            SelfwareColors.PanelAlt
                        },
                        shape = RoundedCornerShape(10.dp)
                    )
                    .border(
                        BorderStroke(
                            1.dp,
                            if (isCritical) SelfwareColors.StatusBlocked.copy(alpha = 0.45f) else SelfwareColors.Hairline
                        ),
                        RoundedCornerShape(10.dp)
                    )
                    .padding(12.dp)
                    .testTag("v44_clarify_context_card"),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                payload.pendingTool?.takeIf { it.isNotBlank() }?.let {
                    ClarificationMetaRow("Pending Action", it)
                }
                payload.pendingTarget?.takeIf { it.isNotBlank() }?.let {
                    ClarificationMetaRow("Target", it)
                }
                if (isCritical) {
                    ClarificationMetaRow("Risk Tier", payload.riskLevel.uppercase(Locale.US))
                    ClarificationMetaRow("Challenge Nonce", payload.confirmationNonce.take(20))
                    ClarificationMetaRow("Hardware Gate", honestHardwarePosture)
                }
            }
        }

        if (!isCritical) {
            // Standard 1-tap option pills (<= 4)
            if (options.isEmpty()) {
                Button(
                    onClick = { onSelectOption("confirm", null) },
                    colors = ButtonDefaults.buttonColors(
                        containerColor = PrimaryActionCobaltFill,
                        contentColor = Color.White
                    ),
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp)
                        .testTag("v44_clarify_pill_0")
                ) {
                    Text(
                        text = "Continue",
                        fontWeight = FontWeight.SemiBold,
                        maxLines = 2,
                        softWrap = true,
                        overflow = TextOverflow.Ellipsis
                    )
                }
            } else {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    options.forEachIndexed { idx, option ->
                        val isPrimary = idx == 0
                        val chipBg = if (isPrimary) {
                            accentColor.copy(alpha = if (palette.isDark) 0.18f else 0.10f)
                        } else {
                            palette.panelAlt
                        }
                        val compositeBg = compositeColorOver(chipBg, palette.panel)
                        val inkColor = if (isPrimary) {
                            accessibleAccentInk(accentColor, compositeBg, palette.isDark)
                        } else {
                            palette.textPrimary
                        }
                        Surface(
                            color = chipBg,
                            shape = RoundedCornerShape(12.dp),
                            border = BorderStroke(
                                width = if (isPrimary) 1.5.dp else 1.dp,
                                color = if (isPrimary) accentColor.copy(alpha = 0.75f) else palette.hairline
                            ),
                            modifier = Modifier
                                .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                                .clip(RoundedCornerShape(12.dp))
                                .clickable { onSelectOption(option, null) }
                                .testTag("v44_clarify_pill_$idx")
                                .semantics(mergeDescendants = true) {
                                    role = Role.Button
                                    contentDescription = "Option ${idx + 1}: $option"
                                }
                        ) {
                            Row(
                                modifier = Modifier.padding(horizontal = 14.dp, vertical = 12.dp),
                                verticalAlignment = Alignment.CenterVertically
                            ) {
                                Text(
                                    text = ltrToken(option),
                                    fontFamily = FontFamily.Monospace,
                                    fontSize = 13.sp,
                                    fontWeight = if (isPrimary) FontWeight.Bold else FontWeight.SemiBold,
                                    color = inkColor,
                                    maxLines = 2,
                                    softWrap = true,
                                    overflow = TextOverflow.Ellipsis
                                )
                            }
                        }
                    }
                }
            }

            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Icon(
                    imageVector = Icons.Default.Lock,
                    contentDescription = null,
                    tint = if (hasMeasuredZeroEgressReceipt) {
                        HonestStatusLevel.VERIFIED.textColor()
                    } else {
                        SelfwareColors.TextMuted
                    },
                    modifier = Modifier.size(14.dp)
                )
                Text(
                    text = ltrToken("Strictly on-device · 0 B cloud egress"),
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    color = SelfwareColors.TextMuted
                )
            }
        } else {
            // Critical / Biometric Gate Section (Fail-Closed)
            if (options.size > 1) {
                Text(
                    text = "SELECT ACTION TO APPROVE",
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = SelfwareColors.TextMuted,
                    modifier = Modifier.semantics { heading() }
                )
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    options.forEachIndexed { idx, option ->
                        val isSelected = selectedCriticalOption == option
                        val bg = if (isSelected) {
                            palette.statusBlocked.copy(alpha = if (palette.isDark) 0.20f else 0.10f)
                        } else {
                            palette.panelAlt
                        }
                        Surface(
                            color = bg,
                            shape = RoundedCornerShape(12.dp),
                            border = BorderStroke(
                                width = if (isSelected) 1.5.dp else 1.dp,
                                color = if (isSelected) palette.statusBlocked else palette.hairline
                            ),
                            modifier = Modifier
                                .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                                .clip(RoundedCornerShape(12.dp))
                                .clickable {
                                    selectedCriticalOption = option
                                    biometricError = null
                                }
                                .testTag("v44_clarify_pill_$idx")
                                .semantics(mergeDescendants = true) {
                                    role = Role.RadioButton
                                    selected = isSelected
                                    contentDescription = "Critical action option: $option"
                                }
                        ) {
                            Row(
                                modifier = Modifier.padding(horizontal = 14.dp, vertical = 12.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(6.dp)
                            ) {
                                if (isSelected) {
                                    Icon(
                                        imageVector = Icons.Default.CheckCircle,
                                        contentDescription = null,
                                        tint = HonestStatusLevel.BLOCKED.textColor(),
                                        modifier = Modifier.size(16.dp)
                                    )
                                }
                                Text(
                                    text = ltrToken(option),
                                    fontFamily = FontFamily.Monospace,
                                    fontSize = 13.sp,
                                    fontWeight = if (isSelected) FontWeight.Bold else FontWeight.Medium,
                                    color = if (isSelected) {
                                        HonestStatusLevel.BLOCKED.textColor()
                                    } else {
                                        palette.textPrimary
                                    },
                                    maxLines = 2,
                                    softWrap = true,
                                    overflow = TextOverflow.Ellipsis
                                )
                            }
                        }
                    }
                }
            }

            biometricError?.let { errMsg ->
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(
                            SelfwareColors.StatusBlocked.copy(alpha = if (palette.isDark) 0.18f else 0.10f),
                            RoundedCornerShape(8.dp)
                        )
                        .border(
                            BorderStroke(1.dp, SelfwareColors.StatusBlocked.copy(alpha = 0.5f)),
                            RoundedCornerShape(8.dp)
                        )
                        .padding(10.dp)
                        .testTag("v44_biometric_error_banner"),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.Top
                ) {
                    Icon(
                        imageVector = Icons.Default.Warning,
                        contentDescription = null,
                        tint = HonestStatusLevel.BLOCKED.textColor(),
                        modifier = Modifier.size(18.dp)
                    )
                    Text(
                        text = errMsg,
                        fontFamily = FontFamily.Monospace,
                        fontSize = 12.sp,
                        color = HonestStatusLevel.BLOCKED.textColor()
                    )
                }
            }

            Text(
                text = "Autonomous execution is blocked. Confirm with hardware biometrics to sign a single-use approval proof.",
                style = MaterialTheme.typography.bodySmall,
                color = SelfwareColors.TextSecondary
            )

            val useStackedCriticalCtas = LocalDensity.current.fontScale >= 1.5f
            val onTriggerBiometric: () -> Unit = {
                val chosenOption = selectedCriticalOption ?: options.firstOrNull() ?: "confirm"
                val intentSummary = listOf(
                    payload.domain,
                    payload.pendingTool ?: "clarification",
                    payload.pendingTarget ?: "none",
                    chosenOption
                ).joinToString("|")

                isAuthenticating = true
                biometricError = null
                scope.launch {
                    val result = biometricGate.authenticate(
                        nonce = payload.confirmationNonce,
                        intentSummary = intentSummary,
                        title = "Confirm Critical Action",
                        subtitle = payload.question
                    )
                    isAuthenticating = false
                    when (result) {
                        is BiometricGateResult.Approved -> {
                            authenticatedPosture = result.proof.hsmPosture
                            onSelectOption(chosenOption, result.proof)
                        }
                        is BiometricGateResult.Cancelled -> {
                            biometricError = result.reason
                        }
                        is BiometricGateResult.Failed -> {
                            biometricError = result.message
                        }
                    }
                }
            }

            if (useStackedCriticalCtas) {
                Column(
                    modifier = Modifier.fillMaxWidth(),
                    verticalArrangement = Arrangement.spacedBy(10.dp)
                ) {
                    Button(
                        onClick = onTriggerBiometric,
                        enabled = !isAuthenticating,
                        colors = ButtonDefaults.buttonColors(
                            containerColor = CriticalActionRoseFill,
                            contentColor = Color.White
                        ),
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = 48.dp)
                            .testTag("v44_biometric_confirm")
                            .semantics { contentDescription = "Confirm critical action with hardware biometrics" }
                    ) {
                        if (isAuthenticating) {
                            CircularProgressIndicator(
                                color = Color.White,
                                strokeWidth = 2.dp,
                                modifier = Modifier.size(18.dp)
                            )
                        } else {
                            Icon(
                                imageVector = Icons.Default.Fingerprint,
                                contentDescription = null,
                                modifier = Modifier.size(18.dp)
                            )
                            Spacer(modifier = Modifier.size(6.dp))
                            Text(
                                text = "Confirm with Biometrics",
                                fontWeight = FontWeight.Bold,
                                maxLines = 2,
                                softWrap = true,
                                overflow = TextOverflow.Ellipsis
                            )
                        }
                    }
                    OutlinedButton(
                        onClick = onCancel,
                        enabled = !isAuthenticating,
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = 48.dp)
                            .testTag("v44_biometric_cancel")
                            .semantics { contentDescription = "Cancel critical action" }
                    ) {
                        Text(
                            text = "Cancel",
                            color = SelfwareColors.TextPrimary,
                            fontWeight = FontWeight.SemiBold,
                            maxLines = 2,
                            softWrap = true,
                            overflow = TextOverflow.Ellipsis
                        )
                    }
                }
            } else {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(10.dp)
                ) {
                    OutlinedButton(
                        onClick = onCancel,
                        enabled = !isAuthenticating,
                        modifier = Modifier
                            .weight(1f)
                            .heightIn(min = 48.dp)
                            .testTag("v44_biometric_cancel")
                            .semantics { contentDescription = "Cancel critical action" }
                    ) {
                        Text(
                            text = "Cancel",
                            color = SelfwareColors.TextPrimary,
                            fontWeight = FontWeight.SemiBold,
                            maxLines = 2,
                            softWrap = true,
                            overflow = TextOverflow.Ellipsis
                        )
                    }

                    Button(
                        onClick = onTriggerBiometric,
                        enabled = !isAuthenticating,
                        colors = ButtonDefaults.buttonColors(
                            containerColor = CriticalActionRoseFill,
                            contentColor = Color.White
                        ),
                        modifier = Modifier
                            .weight(1.4f)
                            .heightIn(min = 48.dp)
                            .testTag("v44_biometric_confirm")
                            .semantics { contentDescription = "Confirm critical action with hardware biometrics" }
                    ) {
                        if (isAuthenticating) {
                            CircularProgressIndicator(
                                color = Color.White,
                                strokeWidth = 2.dp,
                                modifier = Modifier.size(18.dp)
                            )
                        } else {
                            Icon(
                                imageVector = Icons.Default.Fingerprint,
                                contentDescription = null,
                                modifier = Modifier.size(18.dp)
                            )
                            Spacer(modifier = Modifier.size(6.dp))
                            Text(
                                text = "Confirm with Biometrics",
                                fontWeight = FontWeight.Bold,
                                maxLines = 2,
                                softWrap = true,
                                overflow = TextOverflow.Ellipsis
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun ClarificationMetaRow(label: String, value: String) {
    if (LocalDensity.current.fontScale >= 1.5f) {
        Column(
            modifier = Modifier.fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(2.dp)
        ) {
            Text(
                text = label,
                style = MaterialTheme.typography.bodySmall,
                color = SelfwareColors.TextSecondary
            )
            Text(
                text = ltrToken(value),
                fontFamily = FontFamily.Monospace,
                fontSize = 11.sp,
                fontWeight = FontWeight.SemiBold,
                color = SelfwareColors.TextPrimary,
                maxLines = 2,
                softWrap = true,
                overflow = TextOverflow.Ellipsis
            )
        }
    } else {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically
        ) {
            Text(
                text = label,
                style = MaterialTheme.typography.bodySmall,
                color = SelfwareColors.TextSecondary,
                modifier = Modifier.weight(1f)
            )
            Text(
                text = ltrToken(value),
                fontFamily = FontFamily.Monospace,
                fontSize = 11.sp,
                fontWeight = FontWeight.SemiBold,
                color = SelfwareColors.TextPrimary,
                maxLines = 2,
                softWrap = true,
                overflow = TextOverflow.Ellipsis
            )
        }
    }
}
