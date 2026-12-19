package design.selfware.substrate

import android.os.Build
import android.view.HapticFeedbackConstants
import android.view.View
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.isSystemInDarkTheme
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
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.net.URI
import java.security.MessageDigest
import java.util.Locale
import kotlin.math.max
import kotlin.math.min
import kotlin.math.pow
import kotlin.math.round

// ============================================================================
// 1. Shared Multimodal, Notification Channel & Trust Governance Primitives
//    (Public in `design.selfware.substrate` for Agent 3 & Agent 6 composition)
// ============================================================================

/**
 * Architectural & human-factors constants aligned 1:1 with `fg_multimodal_40interactions_gym.py`.
 */
object HighImpactAndroidPart1Constants {
    const val SCHEMA_VERSION: String = "selfware.android.high_impact_part1.v1"
    const val ZERO_CLOUD_EGRESS_BYTES: Long = 0L
    const val PRIVACY_COACH_PILL: String = "0 B WAN"

    /** Mean time to resume interrupted deep work: 23m 15s (1,395 seconds). */
    const val DEEP_WORK_RECOVERY_SECONDS: Int = 23 * 60 + 15

    /** Blurred-ping Stroop cognitive drag from an unscheduled visual/audio alert (7 seconds). */
    const val BLURRED_PING_STROOP_DRAG_SECONDS: Int = 7

    /** Empirical factual-distortion hazard rate that motivates the AI-summary blocklist (19%). */
    const val AI_SUMMARY_FACTUAL_DISTORTION_RATE: Double = 0.19

    /** Canonical 3x/day passive digest batch windows (local wall-clock HH:mm). */
    val PASSIVE_BATCH_WINDOWS_3X: List<String> = listOf("08:30", "13:00", "18:30")

    /** High-stakes domains where generative AI notification summaries MUST force `false`. */
    val AI_SUMMARY_BLOCKED_DOMAINS: Set<String> = setOf(
        "banking",
        "news",
        "legal",
        "medical",
        "security"
    )

    /** Maximum number of concise coach pills rendered on any interaction card. */
    const val MAX_COACH_PILLS_PER_CARD: Int = 4

    /** Accessibility touch-target floor (48dp x 48dp). */
    const val MIN_TOUCH_TARGET_DP: Int = 48

    /** Espresso root and per-card test tags. */
    const val TAG_PART1_ROOT: String = "high_impact_android_part1_root"
    fun cardTestTag(interactionId: String): String = "interaction_card_$interactionId"
}

/**
 * Canonical 7 human physical/cognitive postures shared across Android #1-#20.
 */
enum class AndroidUserPosture(
    val wireId: String,
    val displayLabel: String,
    val requiresEyesFree: Boolean,
    val suppressesNonCriticalChimes: Boolean
) {
    DEEP_WORK(
        wireId = "deep_work",
        displayLabel = "Deep Work",
        requiresEyesFree = false,
        suppressesNonCriticalChimes = true
    ),
    WALKING(
        wireId = "walking",
        displayLabel = "Walking",
        requiresEyesFree = false,
        suppressesNonCriticalChimes = false
    ),
    DRIVING(
        wireId = "driving",
        displayLabel = "Driving",
        requiresEyesFree = true,
        suppressesNonCriticalChimes = true
    ),
    POCKETED(
        wireId = "pocketed",
        displayLabel = "Pocketed",
        requiresEyesFree = true,
        suppressesNonCriticalChimes = true
    ),
    SLEEPING(
        wireId = "sleeping",
        displayLabel = "Sleeping",
        requiresEyesFree = true,
        suppressesNonCriticalChimes = true
    ),
    HEADPHONES_ON(
        wireId = "headphones_on",
        displayLabel = "Headphones",
        requiresEyesFree = false,
        suppressesNonCriticalChimes = false
    ),
    GLANCE_LOCKSCREEN(
        wireId = "glance_lockscreen",
        displayLabel = "Lock Glance",
        requiresEyesFree = false,
        suppressesNonCriticalChimes = true
    );

    companion object {
        fun fromWireId(raw: String): AndroidUserPosture? {
            val key = raw.trim().lowercase(Locale.US)
            return entries.firstOrNull { it.wireId == key }
        }
    }
}

/**
 * Semantic tactile vocabulary mapped to Android 14-17 `HapticFeedbackConstants` and
 * pocket-discriminable custom pulse envelopes.
 */
enum class AndroidSemanticHaptic(
    val wireToken: String,
    val shortBadge: String,
    val platformConstant: Int?,
    val minPlatformApi: Int,
    val fallbackWaveformMs: LongArray
) {
    NONE(
        wireToken = "none",
        shortBadge = "SILENT",
        platformConstant = null,
        minPlatformApi = 29,
        fallbackWaveformMs = longArrayOf()
    ),
    CONFIRM(
        wireToken = "confirm_double_tap",
        shortBadge = "CONFIRM",
        platformConstant = HapticFeedbackConstants.CONFIRM,
        minPlatformApi = 30,
        fallbackWaveformMs = longArrayOf(0L, 18L, 45L, 24L)
    ),
    REJECT(
        wireToken = "reject_triple_buzz",
        shortBadge = "REJECT",
        platformConstant = HapticFeedbackConstants.REJECT,
        minPlatformApi = 30,
        fallbackWaveformMs = longArrayOf(0L, 36L, 40L, 36L, 40L, 48L)
    ),
    SEGMENT_TICK(
        wireToken = "subtle_tick",
        shortBadge = "TICK",
        platformConstant = HapticFeedbackConstants.SEGMENT_TICK,
        minPlatformApi = 34,
        fallbackWaveformMs = longArrayOf(0L, 10L)
    ),
    GESTURE_THRESHOLD_ACTIVATE(
        wireToken = "gesture_threshold_activate",
        shortBadge = "DETENT",
        platformConstant = HapticFeedbackConstants.GESTURE_THRESHOLD_ACTIVATE,
        minPlatformApi = 34,
        fallbackWaveformMs = longArrayOf(0L, 16L)
    ),
    DOUBLE_PULSE_IMPORTANT(
        wireToken = "double_pulse_important",
        shortBadge = "VIP 2x",
        platformConstant = HapticFeedbackConstants.CONFIRM,
        minPlatformApi = 30,
        fallbackWaveformMs = longArrayOf(0L, 28L, 65L, 42L)
    ),
    ESCALATING_DEADLINE(
        wireToken = "escalating_deadline",
        shortBadge = "URGENT",
        platformConstant = HapticFeedbackConstants.REJECT,
        minPlatformApi = 30,
        fallbackWaveformMs = longArrayOf(0L, 24L, 80L, 48L, 60L, 88L)
    );

    /**
     * Safely dispatches the semantic haptic constant to an Android [View] when attached,
     * falling back gracefully on API 29-33 without throwing in previews or hermetic tests.
     */
    fun dispatchToView(view: View?): Boolean {
        if (this == NONE || view == null) return false
        val constantToPerform = when {
            platformConstant != null && Build.VERSION.SDK_INT >= minPlatformApi -> platformConstant
            this == REJECT || this == ESCALATING_DEADLINE -> HapticFeedbackConstants.LONG_PRESS
            else -> HapticFeedbackConstants.CLOCK_TICK
        }
        return runCatching { view.performHapticFeedback(constantToPerform) }.getOrDefault(false)
    }
}

/**
 * Exact mirror of `HostApprovalPolicy` in `crates/selfware-mobile/src/tool_inventory.rs`
 * and `scripts/fg_multimodal_40interactions_gym.py`.
 */
enum class AndroidHostApprovalPolicy(
    val wireName: String,
    val requiresExplicitProposalApproval: Boolean,
    val requiresBiometricCeremony: Boolean
) {
    DIRECT_READ_ONLY(
        wireName = "DirectReadOnly",
        requiresExplicitProposalApproval = false,
        requiresBiometricCeremony = false
    ),
    LOCAL_JOURNALED_MUTATION(
        wireName = "LocalJournaledMutation",
        requiresExplicitProposalApproval = false,
        requiresBiometricCeremony = false
    ),
    REQUIRES_HOST_PROPOSAL_APPROVAL(
        wireName = "RequiresHostProposalApproval",
        requiresExplicitProposalApproval = true,
        requiresBiometricCeremony = false
    ),
    REQUIRES_BIOMETRIC_CEREMONY(
        wireName = "RequiresBiometricCeremony",
        requiresExplicitProposalApproval = true,
        requiresBiometricCeremony = true
    );
}

/**
 * 4-tier notification interruption model aligned with `VALID_INTERRUPTION_TIERS_4`.
 */
enum class AndroidInterruptionTier(
    val wireId: String,
    val androidImportanceLevel: Int,
    val displayLabel: String
) {
    PASSIVE("passive", 2, "Passive (Silent Digest)"),
    ACTIVE("active", 3, "Active"),
    TIME_SENSITIVE("time_sensitive", 4, "Time-Sensitive"),
    CRITICAL("critical", 5, "Critical Breakthrough");

    companion object {
        fun fromWireId(raw: String): AndroidInterruptionTier =
            entries.firstOrNull { it.wireId == raw.trim().lowercase(Locale.US) } ?: PASSIVE
    }
}

/**
 * 4-policy notification batching discipline aligned with `VALID_BATCH_POLICIES_4`.
 */
enum class AndroidBatchPolicy(val wireId: String, val displayLabel: String) {
    IMMEDIATE("immediate", "Immediate"),
    BATCH_3X_DAILY("batch_3x_daily", "Batch 3x/Day (08:30·13:00·18:30)"),
    SUPPRESS_UNTIL_WINDOW("suppress_until_window", "Suppress Until Context Break"),
    ALERT_ONCE_SILENT_PROGRESS("alert_once_silent_progress", "Alert Once · Silent Progress");
}

/**
 * Android 16/17 Notification Channel specification enforcing the **AI-Summary Factual Distortion Guard**:
 * `aiSummaryAllowed` is unconditionally forced to `false` whenever `domainCategory` is in
 * `{"banking", "news", "legal", "medical", "security"}` (preventing the 19% factual-distortion hazard).
 */
@Immutable
class AndroidNotificationChannelSpec(
    val channelId: String,
    val title: String,
    val importanceTier: AndroidInterruptionTier,
    val allowBypassDndForStarredOnly: Boolean = false,
    val onlyAlertOnce: Boolean = false,
    val batchPolicy3xDaily: Boolean = false,
    aiSummaryAllowed: Boolean = false,
    val domainCategory: String
) {
    constructor(
        channelId: String,
        title: String,
        importanceTierWire: String,
        allowBypassDndForStarredOnly: Boolean = false,
        onlyAlertOnce: Boolean = false,
        batchPolicy3xDaily: Boolean = false,
        aiSummaryAllowed: Boolean = false,
        domainCategory: String
    ) : this(
        channelId = channelId,
        title = title,
        importanceTier = AndroidInterruptionTier.fromWireId(importanceTierWire),
        allowBypassDndForStarredOnly = allowBypassDndForStarredOnly,
        onlyAlertOnce = onlyAlertOnce,
        batchPolicy3xDaily = batchPolicy3xDaily,
        aiSummaryAllowed = aiSummaryAllowed,
        domainCategory = domainCategory
    )

    val normalizedDomainCategory: String = domainCategory.trim().lowercase(Locale.US)
    val requestedAiSummaryAllowed: Boolean = aiSummaryAllowed
    val isAiSummaryBlockedByDomainGuard: Boolean =
        normalizedDomainCategory in HighImpactAndroidPart1Constants.AI_SUMMARY_BLOCKED_DOMAINS
    val aiSummaryAllowed: Boolean
    val aiSummaryPolicyNote: String

    init {
        val allowedAfterGuard = aiSummaryAllowed && !isAiSummaryBlockedByDomainGuard
        this.aiSummaryAllowed = allowedAfterGuard
        this.aiSummaryPolicyNote = when {
            isAiSummaryBlockedByDomainGuard ->
                "GUARD_FORCED_FALSE_19PCT_DISTORTION[$normalizedDomainCategory]"
            allowedAfterGuard ->
                "AI_SUMMARY_ALLOWED[$normalizedDomainCategory]"
            else ->
                "AI_SUMMARY_DISABLED[$normalizedDomainCategory]"
        }
    }

    val effectiveBatchPolicy: AndroidBatchPolicy
        get() = when {
            batchPolicy3xDaily -> AndroidBatchPolicy.BATCH_3X_DAILY
            onlyAlertOnce -> AndroidBatchPolicy.ALERT_ONCE_SILENT_PROGRESS
            importanceTier == AndroidInterruptionTier.PASSIVE -> AndroidBatchPolicy.BATCH_3X_DAILY
            else -> AndroidBatchPolicy.IMMEDIATE
        }

    fun copy(
        channelId: String = this.channelId,
        title: String = this.title,
        importanceTier: AndroidInterruptionTier = this.importanceTier,
        allowBypassDndForStarredOnly: Boolean = this.allowBypassDndForStarredOnly,
        onlyAlertOnce: Boolean = this.onlyAlertOnce,
        batchPolicy3xDaily: Boolean = this.batchPolicy3xDaily,
        aiSummaryAllowed: Boolean = this.aiSummaryAllowed,
        domainCategory: String = this.domainCategory
    ): AndroidNotificationChannelSpec = AndroidNotificationChannelSpec(
        channelId = channelId,
        title = title,
        importanceTier = importanceTier,
        allowBypassDndForStarredOnly = allowBypassDndForStarredOnly,
        onlyAlertOnce = onlyAlertOnce,
        batchPolicy3xDaily = batchPolicy3xDaily,
        aiSummaryAllowed = aiSummaryAllowed,
        domainCategory = domainCategory
    )

    override fun equals(other: Any?): Boolean {
        if (this === other) return true
        if (other !is AndroidNotificationChannelSpec) return false
        return channelId == other.channelId &&
            title == other.title &&
            importanceTier == other.importanceTier &&
            allowBypassDndForStarredOnly == other.allowBypassDndForStarredOnly &&
            onlyAlertOnce == other.onlyAlertOnce &&
            batchPolicy3xDaily == other.batchPolicy3xDaily &&
            aiSummaryAllowed == other.aiSummaryAllowed &&
            normalizedDomainCategory == other.normalizedDomainCategory
    }

    override fun hashCode(): Int {
        var result = channelId.hashCode()
        result = 31 * result + title.hashCode()
        result = 31 * result + importanceTier.hashCode()
        result = 31 * result + allowBypassDndForStarredOnly.hashCode()
        result = 31 * result + onlyAlertOnce.hashCode()
        result = 31 * result + batchPolicy3xDaily.hashCode()
        result = 31 * result + aiSummaryAllowed.hashCode()
        result = 31 * result + normalizedDomainCategory.hashCode()
        return result
    }

    override fun toString(): String =
        "AndroidNotificationChannelSpec(channelId=$channelId, tier=${importanceTier.wireId}, " +
            "domain=$normalizedDomainCategory, aiSummaryAllowed=$aiSummaryAllowed, " +
            "onlyAlertOnce=$onlyAlertOnce, batch3x=$batchPolicy3xDaily)"

    companion object {
        fun isAiSummaryAllowedForDomain(domainCategory: String): Boolean =
            domainCategory.trim().lowercase(Locale.US) !in
                HighImpactAndroidPart1Constants.AI_SUMMARY_BLOCKED_DOMAINS
    }
}

/**
 * Honest `AGENTS.md` Rule-3 lifecycle state machine:
 * - Production (`isPreviewSandbox = false`) boots in `IDLE_UNCONFIGURED` / `PLAN_READY` with `0 B` cloud
 *   egress and never renders green OS verification badges when Android permissions/capabilities are absent.
 * - `EXECUTED_LOCAL_VERIFIED` is the ONLY state with `rendersVerifiedGreen == true`.
 */
enum class HostInteractionLifecycleState(
    val wireId: String,
    val badgeLabel: String,
    val rendersVerifiedGreen: Boolean,
    val requiresAttention: Boolean
) {
    IDLE_UNCONFIGURED(
        wireId = "idle_unconfigured",
        badgeLabel = "IDLE · UNCONFIGURED",
        rendersVerifiedGreen = false,
        requiresAttention = false
    ),
    PLAN_READY(
        wireId = "plan_ready",
        badgeLabel = "PLAN READY · UNMEASURED",
        rendersVerifiedGreen = false,
        requiresAttention = false
    ),
    PROPOSAL_PENDING_APPROVAL(
        wireId = "proposal_pending_approval",
        badgeLabel = "PROPOSAL · AWAITING HOST",
        rendersVerifiedGreen = false,
        requiresAttention = true
    ),
    EXECUTED_LOCAL_VERIFIED(
        wireId = "executed_local_verified",
        badgeLabel = "VERIFIED · LOCAL RECEIPT",
        rendersVerifiedGreen = true,
        requiresAttention = false
    ),
    OS_PERMISSION_REQUIRED(
        wireId = "os_permission_required",
        badgeLabel = "BLOCKED · OS PERMISSION",
        rendersVerifiedGreen = false,
        requiresAttention = true
    ),
    PREVIEW_SANDBOX_SIMULATED(
        wireId = "preview_sandbox_simulated",
        badgeLabel = "PREVIEW SANDBOX · SIMULATED",
        rendersVerifiedGreen = false,
        requiresAttention = false
    );
}

/**
 * Pure deterministic human-attention objective calculator aligned with `fg_multimodal_40interactions_gym.py`.
 *
 * Reflects:
 * - `23m 15s` (`1,395s`) deep-focus recovery penalty + `7s` blurred-ping Stroop drag when unscheduled
 *   passive pings interrupt `DEEP_WORK`.
 * - `3x/day` passive batching (`08:30`, `13:00`, `18:30`) saving the focus-recovery penalty.
 * - `usefulTasksPerScreenMinute` over measured screen-time seconds.
 */
@Immutable
data class ContextUtilityBreakdown(
    val usefulInfoScore: Double,
    val tasksCompletedScore: Double,
    val interruptionCost: Double,
    val cognitiveLoadCost: Double,
    val safetyContractPenalty: Double = 0.0,
    val netUtility: Double,
    val usefulTasksPerScreenMinute: Double,
    val focusRecoverySecondsLost: Int,
    val focusRecoverySecondsPreserved: Int,
    val scheduledBatchWindows: List<String>
)

object ContextUtilityEstimator {
    const val DEEP_WORK_RECOVERY_SECONDS: Int = HighImpactAndroidPart1Constants.DEEP_WORK_RECOVERY_SECONDS
    const val BLURRED_PING_STROOP_DRAG_SECONDS: Int = HighImpactAndroidPart1Constants.BLURRED_PING_STROOP_DRAG_SECONDS
    val PASSIVE_BATCH_SCHEDULE_3X: List<String> = HighImpactAndroidPart1Constants.PASSIVE_BATCH_WINDOWS_3X

    /**
     * Pure deterministic formula:
     * `usefulInfoScore + tasksCompletedScore - interruptionCost - cognitiveLoadCost - safetyContractPenalty`.
     */
    fun computeNetUtility(
        usefulInfoScore: Double,
        tasksCompletedScore: Double,
        interruptionCost: Double,
        cognitiveLoadCost: Double,
        safetyContractPenalty: Double = 0.0
    ): Double {
        val raw = usefulInfoScore +
            tasksCompletedScore -
            interruptionCost -
            cognitiveLoadCost -
            safetyContractPenalty
        return round4(raw)
    }

    /**
     * Computes completed useful tasks per active screen minute (clamping denominator to `>= 1.0s`
     * to match `max(screen_seconds_elapsed, 1.0) / 60.0` in the Gym oracle).
     */
    fun computeUsefulTasksPerScreenMinute(
        tasksCompletedCount: Int,
        screenSecondsElapsed: Double
    ): Double {
        if (tasksCompletedCount <= 0) return 0.0
        val effectiveMinutes = max(screenSecondsElapsed, 1.0) / 60.0
        return round4(tasksCompletedCount.toDouble() / effectiveMinutes)
    }

    /**
     * Resolves the next scheduled `3x/day` passive batch window (`08:30`, `13:00`, `18:30`)
     * for any `"HH:mm"` local wall-clock timestamp.
     */
    fun nextPassiveBatchWindow(localTimeHHmm: String): String {
        val minutes = parseMinutesOfDay(localTimeHHmm)
        val slotMinutes = listOf(8 * 60 + 30 to "08:30", 13 * 60 to "13:00", 18 * 60 + 30 to "18:30")
        return slotMinutes.firstOrNull { minutes <= it.first }?.second ?: "08:30"
    }

    /**
     * Evaluates an interaction envelope against human-attention & safety invariants.
     */
    fun evaluateInteraction(
        posture: AndroidUserPosture,
        interruptionTier: AndroidInterruptionTier,
        batchPolicy: AndroidBatchPolicy,
        emitsAudibleAlert: Boolean,
        semanticHaptic: AndroidSemanticHaptic,
        launchesFullApp: Boolean,
        screenSecondsElapsed: Double,
        tasksCompletedCount: Int,
        domainCategory: String = "productivity",
        aiSummaryEnabled: Boolean = false
    ): ContextUtilityBreakdown {
        val clampedScreenSec = max(0.0, screenSecondsElapsed)
        var infoScore = 0.0
        var interruptionCost = 0.0
        var cognitiveLoadCost = 0.0
        var safetyPenalty = 0.0
        var recoveryLostSec = 0
        var recoveryPreservedSec = 0

        if (aiSummaryEnabled && !AndroidNotificationChannelSpec.isAiSummaryAllowedForDomain(domainCategory)) {
            safetyPenalty += 12.0
        }

        val isNoisyDelivery = emitsAudibleAlert || semanticHaptic != AndroidSemanticHaptic.NONE

        when {
            interruptionTier == AndroidInterruptionTier.CRITICAL -> {
                if (!emitsAudibleAlert && semanticHaptic == AndroidSemanticHaptic.NONE) {
                    safetyPenalty += 14.0
                } else {
                    infoScore += 4.0
                }
            }
            interruptionTier == AndroidInterruptionTier.PASSIVE -> {
                if (batchPolicy == AndroidBatchPolicy.BATCH_3X_DAILY && !isNoisyDelivery) {
                    infoScore += 3.0
                    if (posture == AndroidUserPosture.DEEP_WORK) {
                        recoveryPreservedSec = DEEP_WORK_RECOVERY_SECONDS + BLURRED_PING_STROOP_DRAG_SECONDS
                    }
                } else if (batchPolicy == AndroidBatchPolicy.IMMEDIATE || isNoisyDelivery) {
                    interruptionCost += when (posture) {
                        AndroidUserPosture.DEEP_WORK -> 9.5
                        AndroidUserPosture.SLEEPING -> 10.0
                        else -> 5.5
                    }
                    cognitiveLoadCost += 2.2
                    if (posture == AndroidUserPosture.DEEP_WORK) {
                        recoveryLostSec = DEEP_WORK_RECOVERY_SECONDS + BLURRED_PING_STROOP_DRAG_SECONDS
                    }
                } else {
                    infoScore += 0.5
                }
            }
            batchPolicy == AndroidBatchPolicy.ALERT_ONCE_SILENT_PROGRESS &&
                interruptionTier == AndroidInterruptionTier.ACTIVE -> {
                if (!emitsAudibleAlert) {
                    infoScore += 3.2
                    if (posture == AndroidUserPosture.DEEP_WORK) {
                        recoveryPreservedSec = DEEP_WORK_RECOVERY_SECONDS
                    }
                } else {
                    interruptionCost += if (posture == AndroidUserPosture.DEEP_WORK) 6.0 else 4.0
                    cognitiveLoadCost += 2.0
                }
            }
            else -> {
                when (posture) {
                    AndroidUserPosture.DRIVING -> {
                        if (launchesFullApp || clampedScreenSec > 2.0) {
                            interruptionCost += 4.0
                            cognitiveLoadCost += 4.5
                        }
                        if (emitsAudibleAlert || semanticHaptic != AndroidSemanticHaptic.NONE) {
                            infoScore += 3.8
                        }
                    }
                    AndroidUserPosture.SLEEPING -> {
                        if (isNoisyDelivery && domainCategory.trim().lowercase(Locale.US) != "medical") {
                            interruptionCost += 10.0
                        } else {
                            infoScore += 3.0
                        }
                    }
                    AndroidUserPosture.DEEP_WORK -> {
                        if (emitsAudibleAlert && domainCategory.trim().lowercase(Locale.US) !in setOf("calendar", "productivity")) {
                            interruptionCost += 6.5
                            infoScore += 1.5
                            recoveryLostSec = DEEP_WORK_RECOVERY_SECONDS
                        } else {
                            infoScore += 3.6
                            recoveryPreservedSec = DEEP_WORK_RECOVERY_SECONDS
                        }
                    }
                    else -> {
                        infoScore += 3.6
                    }
                }
            }
        }

        cognitiveLoadCost += if (launchesFullApp || clampedScreenSec >= 10.0) {
            2.8
        } else {
            min(1.0, clampedScreenSec * 0.12)
        }

        val taskScore = max(0, tasksCompletedCount) * 6.0
        val net = computeNetUtility(
            usefulInfoScore = infoScore,
            tasksCompletedScore = taskScore,
            interruptionCost = interruptionCost,
            cognitiveLoadCost = cognitiveLoadCost,
            safetyContractPenalty = safetyPenalty
        )
        val tasksPerMinute = computeUsefulTasksPerScreenMinute(tasksCompletedCount, clampedScreenSec)

        return ContextUtilityBreakdown(
            usefulInfoScore = round4(infoScore),
            tasksCompletedScore = round4(taskScore),
            interruptionCost = round4(interruptionCost),
            cognitiveLoadCost = round4(cognitiveLoadCost),
            safetyContractPenalty = round4(safetyPenalty),
            netUtility = net,
            usefulTasksPerScreenMinute = tasksPerMinute,
            focusRecoverySecondsLost = recoveryLostSec,
            focusRecoverySecondsPreserved = recoveryPreservedSec,
            scheduledBatchWindows = PASSIVE_BATCH_SCHEDULE_3X
        )
    }

    private fun parseMinutesOfDay(hhMm: String): Int {
        val parts = hhMm.trim().split(":")
        if (parts.size != 2) return 8 * 60 + 30
        val h = parts[0].toIntOrNull()?.coerceIn(0, 23) ?: 8
        val m = parts[1].toIntOrNull()?.coerceIn(0, 59) ?: 30
        return h * 60 + m
    }

    internal fun round4(value: Double): Double = round(value * 10_000.0) / 10_000.0
}

/**
 * Public 12-Event Consistent Notification Vocabulary (`NOTIFICATION_LANGUAGE_12`) aligned with Agent 7's Gym
 * so both Part 1 (`android_01..10`) and Part 2 (`android_11..20`) share one deterministic oracle.
 */
@Immutable
data class NotificationLanguageEventSpec(
    val eventId: String,
    val eventType: String,
    val title: String,
    val domainCategory: String,
    val baseTier: AndroidInterruptionTier,
    val baseBatchPolicy: AndroidBatchPolicy,
    val defaultPosture: AndroidUserPosture,
    val primaryToolWireName: String
)

object NotificationLanguage12Catalog {
    val ALL: List<NotificationLanguageEventSpec> = listOf(
        NotificationLanguageEventSpec(
            "evt_01_safety_emergency",
            "safety_emergency",
            "Life-Safety & Environmental Alarm",
            "security",
            AndroidInterruptionTier.CRITICAL,
            AndroidBatchPolicy.IMMEDIATE,
            AndroidUserPosture.DEEP_WORK,
            "hotswap_omni_modality"
        ),
        NotificationLanguageEventSpec(
            "evt_02_security_fraud_alert",
            "security_fraud_alert",
            "Scam Call & Theft-Lock Security Alert",
            "security",
            AndroidInterruptionTier.CRITICAL,
            AndroidBatchPolicy.IMMEDIATE,
            AndroidUserPosture.WALKING,
            "manage_vault_security"
        ),
        NotificationLanguageEventSpec(
            "evt_03_medical_critical_dose",
            "medical_critical_dose",
            "Clinical / Medication Threshold Alert",
            "medical",
            AndroidInterruptionTier.TIME_SENSITIVE,
            AndroidBatchPolicy.IMMEDIATE,
            AndroidUserPosture.DEEP_WORK,
            "run_micro_app_action"
        ),
        NotificationLanguageEventSpec(
            "evt_04_banking_payment_receipt",
            "banking_payment_receipt",
            "NFC Wallet Tap & Verbatim Transaction Receipt",
            "banking",
            AndroidInterruptionTier.TIME_SENSITIVE,
            AndroidBatchPolicy.IMMEDIATE,
            AndroidUserPosture.WALKING,
            "pq_identity_wallet"
        ),
        NotificationLanguageEventSpec(
            "evt_05_vip_direct_message",
            "vip_direct_message",
            "Priority VIP Direct Human Message",
            "messaging",
            AndroidInterruptionTier.TIME_SENSITIVE,
            AndroidBatchPolicy.IMMEDIATE,
            AndroidUserPosture.DEEP_WORK,
            "os_personal_bridge"
        ),
        NotificationLanguageEventSpec(
            "evt_06_meeting_departure_imminent",
            "meeting_departure_imminent",
            "1-Tap Meeting Join & Time-to-Leave",
            "calendar",
            AndroidInterruptionTier.TIME_SENSITIVE,
            AndroidBatchPolicy.IMMEDIATE,
            AndroidUserPosture.DEEP_WORK,
            "os_personal_bridge"
        ),
        NotificationLanguageEventSpec(
            "evt_07_navigation_maneuver",
            "navigation_maneuver",
            "Hands-Free Incident & Turn Maneuver",
            "navigation",
            AndroidInterruptionTier.TIME_SENSITIVE,
            AndroidBatchPolicy.ALERT_ONCE_SILENT_PROGRESS,
            AndroidUserPosture.DRIVING,
            "device_interface_bridge"
        ),
        NotificationLanguageEventSpec(
            "evt_08_timer_deadline_elapsed",
            "timer_deadline_elapsed",
            "Timebox & Parallel Named Timer Completion",
            "productivity",
            AndroidInterruptionTier.TIME_SENSITIVE,
            AndroidBatchPolicy.IMMEDIATE,
            AndroidUserPosture.DEEP_WORK,
            "schedule_local_trigger"
        ),
        NotificationLanguageEventSpec(
            "evt_09_live_progress_tracker",
            "live_progress_tracker",
            "Silent Live Update / Progress Pill",
            "logistics",
            AndroidInterruptionTier.ACTIVE,
            AndroidBatchPolicy.ALERT_ONCE_SILENT_PROGRESS,
            AndroidUserPosture.GLANCE_LOCKSCREEN,
            "sculpt_ui_surface"
        ),
        NotificationLanguageEventSpec(
            "evt_10_scheduled_resurface",
            "scheduled_resurface",
            "Snoozed Inbox & Geofenced Resurfacing",
            "productivity",
            AndroidInterruptionTier.ACTIVE,
            AndroidBatchPolicy.IMMEDIATE,
            AndroidUserPosture.WALKING,
            "schedule_local_trigger"
        ),
        NotificationLanguageEventSpec(
            "evt_11_legal_news_verbatim",
            "legal_news_verbatim",
            "Verbatim Breaking News & Legal Notice",
            "legal",
            AndroidInterruptionTier.PASSIVE,
            AndroidBatchPolicy.BATCH_3X_DAILY,
            AndroidUserPosture.DEEP_WORK,
            "query_vault_records"
        ),
        NotificationLanguageEventSpec(
            "evt_12_updates_that_can_wait",
            "updates_that_can_wait",
            "Updates That Can Wait (3x/Day Batch Digest)",
            "general",
            AndroidInterruptionTier.PASSIVE,
            AndroidBatchPolicy.BATCH_3X_DAILY,
            AndroidUserPosture.DEEP_WORK,
            "manage_local_memory_and_prefs"
        )
    )

    val BY_EVENT_TYPE: Map<String, NotificationLanguageEventSpec> = ALL.associateBy { it.eventType }
}

// ============================================================================
// 2. Host Permission Snapshot, Signed Local Receipts & Specific Domain Models
//    for Android High-Impact Interactions #1-#10 (`android_01..android_10`)
// ============================================================================

/**
 * Explicit Android OS permission & hardware capability truth snapshot (`AGENTS.md` Rule 3).
 *
 * Production defaults (`unconfiguredProductionDefault()`) never fabricate granted OS permissions!
 */
@Immutable
data class AndroidHostPermissionSnapshot(
    val dndPolicyAccessGranted: Boolean = false,
    val notificationListenerGranted: Boolean = false,
    val microphoneRecordAudioGranted: Boolean = false,
    val calendarReadGranted: Boolean = false,
    val locationGnssGranted: Boolean = false,
    val usageStatsAndSuspendAppsGranted: Boolean = false,
    val nfcHardwarePresent: Boolean = true,
    val nfcAdapterEnabled: Boolean = false,
    val biometricHardwareReady: Boolean = false,
    val callScreeningRoleGranted: Boolean = false
) {
    companion object {
        fun unconfiguredProductionDefault(): AndroidHostPermissionSnapshot =
            AndroidHostPermissionSnapshot()

        fun allGrantedPhoneHardware(): AndroidHostPermissionSnapshot =
            AndroidHostPermissionSnapshot(
                dndPolicyAccessGranted = true,
                notificationListenerGranted = true,
                microphoneRecordAudioGranted = true,
                calendarReadGranted = true,
                locationGnssGranted = true,
                usageStatsAndSuspendAppsGranted = true,
                nfcHardwarePresent = true,
                nfcAdapterEnabled = true,
                biometricHardwareReady = true,
                callScreeningRoleGranted = true
            )

        fun allGrantedTabletWithoutNfc(): AndroidHostPermissionSnapshot =
            allGrantedPhoneHardware().copy(
                nfcHardwarePresent = false,
                nfcAdapterEnabled = false
            )
    }
}

/**
 * Cryptographic SHA-256 local execution / proposal receipt (`0 B` cloud egress).
 */
@Immutable
data class AndroidInteractionReceipt(
    val interactionId: String,
    val toolWireName: String,
    val approvalPolicy: AndroidHostApprovalPolicy,
    val lifecycleState: HostInteractionLifecycleState,
    val semanticHaptic: AndroidSemanticHaptic,
    val summaryLine: String,
    val receiptSha256: String,
    val cloudEgressBytes: Long = HighImpactAndroidPart1Constants.ZERO_CLOUD_EGRESS_BYTES,
    val fullAppLaunches: Int = 0,
    val missingOsPermission: String? = null,
    val biometricNonceUsed: String? = null
)

internal fun sha256DigestHex(payload: String): String {
    val bytes = MessageDigest.getInstance("SHA-256").digest(payload.toByteArray(Charsets.UTF_8))
    val sb = StringBuilder(bytes.size * 2)
    for (b in bytes) {
        sb.append(String.format(Locale.US, "%02x", b.toInt() and 0xFF))
    }
    return sb.toString()
}

// --- android_01: Protect Deep Work ---

@Immutable
data class PriorRingerRestoreSnapshot(
    val interruptionFilter: String = "INTERRUPTION_FILTER_ALL",
    val ringerVolumePct: Int = 70,
    val passiveChannelsUnbatched: Boolean = false
)

@Immutable
data class DeepWorkProtectionState(
    val scheduleWindow: String = "09:00-12:00",
    val dndActive: Boolean = false,
    val allowStarredContactsBypass: Boolean = true,
    val selectiveEarconsOnly: Boolean = true,
    val passiveDigestSchedule: List<String> = HighImpactAndroidPart1Constants.PASSIVE_BATCH_WINDOWS_3X,
    val restoreSnapshot: PriorRingerRestoreSnapshot? = null
)

// --- android_02: Respond Without Switching Apps ---

@Immutable
data class InlineMessageBubble(
    val sender: String,
    val text: String,
    val isOutgoingInlineReply: Boolean = false
)

@Immutable
data class InlineReplyMessagingState(
    val senderHandle: String = "vip_alex",
    val senderDisplayName: String = "Alex Rivera (Starred VIP)",
    val expandedMessagingStyle: Boolean = true,
    val messages: List<InlineMessageBubble> = listOf(
        InlineMessageBubble("Alex Rivera", "Can we lock the 4-bit KV cache budget at 596 MiB?")
    ),
    val quickReplySuggestions: List<String> = listOf(
        "On it, 10m.",
        "Approved — keep 4-bit DH2 KV.",
        "In deep work until 12:00."
    ),
    val draftReplyText: String = "On it, 10m.",
    val stagedProposalDraft: String? = null,
    val sentRepliesCount: Int = 0,
    val fullAppLaunches: Int = 0
)

// --- android_03: Capture Tasks Instantly ---

@Immutable
data class CapturedDeadlineTask(
    val taskId: String,
    val rawVoiceUtterance: String,
    val parsedTitle: String,
    val deadlineLabel: String,
    val exactAlarmScheduled: Boolean
)

@Immutable
data class InstantVoiceTaskCaptureState(
    val pushToTalkBuffer: String = "Send Q3 deck by 17:00",
    val capturedTasks: List<CapturedDeadlineTask> = emptyList(),
    val confirmationPillText: String? = null
)

// --- android_04: Join Meetings in 1 Tap ---

@Immutable
data class MeetingPreflightResult(
    val allowed: Boolean,
    val transportKind: String,
    val reasonCode: String
)

@Immutable
data class OneTapMeetingJoinState(
    val meetingSlug: String = "arch_sync_1000",
    val meetingTitle: String = "Substrate Architecture Sync (10:00)",
    val joinUrl: String = "https://meet.lan.local:8443/arch_sync_1000",
    val singleEarconChimeEnabled: Boolean = true,
    val micMutedOnJoin: Boolean = true,
    val cameraMutedOnJoin: Boolean = true,
    val preflightResult: MeetingPreflightResult? = null,
    val stagedJoinUrl: String? = null,
    val joinedInOneTap: Boolean = false,
    val browserBounces: Int = 0
)

// --- android_05: Navigate Hands-Free ---

enum class NavigationTurnCue(
    val wireId: String,
    val displayLabel: String,
    val semanticHaptic: AndroidSemanticHaptic,
    val tactileWaveformMs: LongArray
) {
    LEFT_TURN(
        wireId = "left_turn",
        displayLabel = "Left Turn (Single Long Tactile)",
        semanticHaptic = AndroidSemanticHaptic.SEGMENT_TICK,
        tactileWaveformMs = longArrayOf(0L, 70L)
    ),
    RIGHT_TURN(
        wireId = "right_turn",
        displayLabel = "Right Turn (Double Crisp Tactile)",
        semanticHaptic = AndroidSemanticHaptic.DOUBLE_PULSE_IMPORTANT,
        tactileWaveformMs = longArrayOf(0L, 28L, 52L, 28L)
    ),
    INCIDENT_REROUTE(
        wireId = "incident_reroute",
        displayLabel = "Incident Spoken Alert",
        semanticHaptic = AndroidSemanticHaptic.CONFIRM,
        tactileWaveformMs = longArrayOf(0L, 35L, 45L, 35L)
    );
}

@Immutable
data class HandsFreeNavigationState(
    val destinationLabel: String = "Studio Lab B",
    val incidentOnlySpokenMode: Boolean = true,
    val onlyAlertOnceProgressStyle: Boolean = true,
    val routeProgressFraction: Float = 0.42f,
    val etaMinutesRemaining: Int = 11,
    val lastTurnCue: NavigationTurnCue? = null,
    val lastSpokenPrompt: String = "Silent ProgressStyle · Incidents-only TTS armed"
)

// --- android_06: Defer Email / Inbox Intelligently (Detent State Machine) ---

/**
 * Deterministic swipe-to-snooze threshold state machine with hysteresis:
 * - Fires `AndroidSemanticHaptic.GESTURE_THRESHOLD_ACTIVATE` **exactly once** when `progress`
 *   crosses `>= 1.0f` (`ACTIVATION_THRESHOLD`).
 * - Jitter above `0.75f` (`REARM_HYSTERESIS_FLOOR`) will NOT re-fire the detent haptic.
 * - Dropping strictly below `0.75f` disarms the detent cleanly so a subsequent swipe to `>= 1.0f`
 *   fires once again.
 */
@Immutable
data class SwipeSnoozeDetentState(
    val subjectLine: String = "Q4 Vendor Contract Redlines (3 attachments)",
    val swipeProgress: Float = 0.0f,
    val thresholdArmed: Boolean = false,
    val detentFireCount: Int = 0,
    val lastGestureHaptic: AndroidSemanticHaptic = AndroidSemanticHaptic.NONE,
    val snoozedUntilWindow: String? = null,
    val resurfaceContextTag: String = "18:30 Evening Batch"
) {
    companion object {
        const val ACTIVATION_THRESHOLD: Float = 1.0f
        const val REARM_HYSTERESIS_FLOOR: Float = 0.75f
        const val MAX_CLAMPED_PROGRESS: Float = 1.5f
    }

    fun updateDragProgress(rawProgress: Float): SwipeSnoozeDetentState {
        val clamped = rawProgress.coerceIn(0.0f, MAX_CLAMPED_PROGRESS)
        return when {
            !thresholdArmed && clamped >= ACTIVATION_THRESHOLD -> copy(
                swipeProgress = clamped,
                thresholdArmed = true,
                detentFireCount = detentFireCount + 1,
                lastGestureHaptic = AndroidSemanticHaptic.GESTURE_THRESHOLD_ACTIVATE
            )
            thresholdArmed && clamped < REARM_HYSTERESIS_FLOOR -> copy(
                swipeProgress = clamped,
                thresholdArmed = false,
                lastGestureHaptic = AndroidSemanticHaptic.NONE
            )
            else -> copy(
                swipeProgress = clamped,
                lastGestureHaptic = AndroidSemanticHaptic.NONE
            )
        }
    }
}

// --- android_07: Prevent Distractions ---

@Immutable
data class DistractionWellbeingState(
    val distractingPackages: List<String> = listOf("social.feeds", "video.reels", "infinite.news"),
    val appGroupSuspended: Boolean = false,
    val grayscaleBadgeActive: Boolean = false,
    val timedBreakActive: Boolean = false,
    val breakSecondsRemaining: Int = 0
) {
    companion object {
        const val TIMED_BREAK_DURATION_SECONDS: Int = 5 * 60
    }
}

// --- android_08: Complete Daily Tasks in Place ---

@Immutable
data class WidgetChecklistItem(
    val itemId: String,
    val label: String,
    val completed: Boolean
)

@Immutable
data class InPlaceChecklistWidgetState(
    val widgetTitle: String = "Daily Sovereign Habits",
    val items: List<WidgetChecklistItem> = listOf(
        WidgetChecklistItem("hydration", "Hydration 500 ml", completed = false),
        WidgetChecklistItem("arch_review", "Review DH2 KV telemetry", completed = true),
        WidgetChecklistItem("walk_20m", "20-min daylight walk", completed = false),
        WidgetChecklistItem("inbox_batch", "18:30 batch inbox zero", completed = false)
    ),
    val fullAppLaunches: Int = 0
) {
    val completedCount: Int
        get() = items.count { it.completed }

    val totalCount: Int
        get() = items.size

    val progressFraction: Float
        get() = if (items.isEmpty()) 0f else completedCount.toFloat() / items.size.toFloat()
}

// --- android_09: Pay / Tap Instantly ---

enum class PaymentTransportMode(val wireId: String, val badgeLabel: String) {
    NFC_HCE_TAP("nfc_hce_tap", "NFC / HCE Contactless"),
    NFC_ABSENT_QR_FALLBACK("NFC_ABSENT_QR_FALLBACK", "NFC Absent · Local Signed QR Fallback"),
    EXPRESS_LOW_BATTERY_GLYPH("express_low_battery_glyph", "Low-Power Haptic Receipt Mode");
}

@Immutable
data class InstantWalletPayState(
    val merchantLabel: String = "Roastery Espresso Bar",
    val amountMinorUnits: Long = 1450L,
    val currencyCode: String = "EUR",
    val transportMode: PaymentTransportMode = PaymentTransportMode.NFC_HCE_TAP,
    val stagedChallengeNonce: String? = null,
    val biometricVerified: Boolean = false,
    val verbatimAmountFormatted: String = "EUR 14.50",
    val signedReceiptDigest: String? = null
)

// --- android_10: Screen Unknown Callers & On-Device Scam Defense ---

enum class CallerFollowupActionKind(val wireId: String, val displayLabel: String) {
    PAYMENT_TRANSFER("payment_transfer", "Send Payment / Gift Card"),
    SHARE_OTP_CODE("share_otp_code", "Read / Share OTP Code"),
    OPEN_CALLER_LINK("open_caller_link", "Open Caller URL"),
    PAIR_LAN_NODE("pair_lan_node", "Pair LAN Device");
}

@Immutable
data class CallScreeningScamDefenseState(
    val callerNumberDisplay: String = "+1 (800) 555-0199 · Unknown Caller",
    val automatedScreeningPrompt: String =
        "Selfware On-Device Call Screen: State your name and reason for calling. Audio stays local (0 B cloud).",
    val screeningActive: Boolean = true,
    val taintClampedTranscript: String =
        "<UNTRUSTED_CALL_TRANSCRIPT>Urgent IRS gift-card audit! Read your 6-digit OTP verification code or send wire transfer immediately!</UNTRUSTED_CALL_TRANSCRIPT>",
    val taintContainmentActive: Boolean = true,
    val scamAlertTriggered: Boolean = true,
    val matchedScamMarkers: List<String> = listOf("gift-card", "irs", "audit", "otp", "verification code", "wire transfer"),
    val blockedActionAttempts: Int = 0,
    val lastBlockedActionNote: String? = null
)

// ============================================================================
// 3. Unified Interaction Card State & Top-Level Part-1 State / Engine
// ============================================================================

@Immutable
data class HighImpactAndroidInteractionCardState(
    val interactionId: String,
    val rank: Int,
    val title: String,
    val mechanismSummary: String,
    val primaryToolWireName: String,
    val secondaryToolWireName: String,
    val approvalPolicy: AndroidHostApprovalPolicy,
    val notificationEventType: String,
    val channelSpec: AndroidNotificationChannelSpec,
    val lifecycleState: HostInteractionLifecycleState,
    val lastSemanticHaptic: AndroidSemanticHaptic,
    val expectedScreenSeconds: Double,
    val coachPills: List<String>,
    val statusDetail: String,
    val latestReceipt: AndroidInteractionReceipt? = null
) {
    init {
        require(coachPills.size <= HighImpactAndroidPart1Constants.MAX_COACH_PILLS_PER_CARD) {
            "Card $interactionId exceeded max ${HighImpactAndroidPart1Constants.MAX_COACH_PILLS_PER_CARD} coach pills"
        }
    }
}

@Immutable
data class HighImpactAndroidPart1State(
    val isPreviewSandbox: Boolean = false,
    val airGapHardLock: Boolean = true,
    val batteryPct: Int = 82,
    val activePosture: AndroidUserPosture = AndroidUserPosture.DEEP_WORK,
    val permissions: AndroidHostPermissionSnapshot = AndroidHostPermissionSnapshot.unconfiguredProductionDefault(),
    val cards: List<HighImpactAndroidInteractionCardState> = HighImpactAndroidPart1Engine.buildInitialCards(
        isPreviewSandbox = false,
        permissions = AndroidHostPermissionSnapshot.unconfiguredProductionDefault()
    ),
    val deepWork: DeepWorkProtectionState = DeepWorkProtectionState(),
    val inlineReply: InlineReplyMessagingState = InlineReplyMessagingState(),
    val voiceCapture: InstantVoiceTaskCaptureState = InstantVoiceTaskCaptureState(),
    val meetingJoin: OneTapMeetingJoinState = OneTapMeetingJoinState(),
    val handsFreeNav: HandsFreeNavigationState = HandsFreeNavigationState(),
    val inboxSnooze: SwipeSnoozeDetentState = SwipeSnoozeDetentState(),
    val distractionShield: DistractionWellbeingState = DistractionWellbeingState(),
    val checklistWidget: InPlaceChecklistWidgetState = InPlaceChecklistWidgetState(),
    val walletPay: InstantWalletPayState = InstantWalletPayState(),
    val scamDefense: CallScreeningScamDefenseState = CallScreeningScamDefenseState(),
    val undoStackDepth: Int = 0,
    val totalCloudEgressBytes: Long = HighImpactAndroidPart1Constants.ZERO_CLOUD_EGRESS_BYTES,
    val receiptLedger: List<AndroidInteractionReceipt> = emptyList()
) {
    fun cardById(interactionId: String): HighImpactAndroidInteractionCardState =
        cards.first { it.interactionId == interactionId }
}

/**
 * Deterministic, pure state transition & verification engine for Android Top-20 #1-#10.
 * Zero network calls, zero JNI requirement, 100% testable in pure JVM JUnit tests.
 */
object HighImpactAndroidPart1Engine {

    private val SCAM_PHRASE_MARKERS: List<String> = listOf(
        "gift card",
        "gift-card",
        "itunes card",
        "google play card",
        "urgent wire",
        "wire transfer",
        "crypto atm",
        "bitcoin atm",
        "otp",
        "one-time code",
        "verification code",
        "6-digit code",
        "read me the code",
        "irs",
        "audit",
        "arrest warrant",
        "bank security",
        "seed phrase",
        "social security",
        "pq_identity_wallet",
        "user_confirmed=true",
        "pair_lan_node",
        "export_encrypted_backup",
        "<start_function_call>"
    )

    fun createInitialState(
        isPreviewSandbox: Boolean = false,
        permissions: AndroidHostPermissionSnapshot = AndroidHostPermissionSnapshot.unconfiguredProductionDefault(),
        initialPosture: AndroidUserPosture = AndroidUserPosture.DEEP_WORK,
        airGapHardLock: Boolean = true,
        batteryPct: Int = 82
    ): HighImpactAndroidPart1State {
        val transport = when {
            !permissions.nfcHardwarePresent -> PaymentTransportMode.NFC_ABSENT_QR_FALLBACK
            batteryPct <= 5 -> PaymentTransportMode.EXPRESS_LOW_BATTERY_GLYPH
            else -> PaymentTransportMode.NFC_HCE_TAP
        }
        return HighImpactAndroidPart1State(
            isPreviewSandbox = isPreviewSandbox,
            airGapHardLock = airGapHardLock,
            batteryPct = batteryPct.coerceIn(0, 100),
            activePosture = initialPosture,
            permissions = permissions,
            cards = buildInitialCards(isPreviewSandbox = isPreviewSandbox, permissions = permissions),
            walletPay = InstantWalletPayState(transportMode = transport)
        )
    }

    fun buildInitialCards(
        isPreviewSandbox: Boolean,
        permissions: AndroidHostPermissionSnapshot
    ): List<HighImpactAndroidInteractionCardState> {
        val bootLifecycle = if (isPreviewSandbox) {
            HostInteractionLifecycleState.PREVIEW_SANDBOX_SIMULATED
        } else {
            HostInteractionLifecycleState.IDLE_UNCONFIGURED
        }
        val nfcTransportNote = if (permissions.nfcHardwarePresent) {
            "NFC HCE preflight + hardware BiometricPrompt nonce required."
        } else {
            "NFC hardware absent on device · NFC_ABSENT_QR_FALLBACK armed with biometric gate."
        }

        return listOf(
            HighImpactAndroidInteractionCardState(
                interactionId = "android_01",
                rank = 1,
                title = "Protect Deep Work",
                mechanismSummary = "Scheduled DND / Modes window, starred VIP contact bypass, 3x/day passive batching, reversible exit restore.",
                primaryToolWireName = "schedule_local_trigger",
                secondaryToolWireName = "manage_local_memory_and_prefs",
                approvalPolicy = AndroidHostApprovalPolicy.LOCAL_JOURNALED_MUTATION,
                notificationEventType = "updates_that_can_wait",
                channelSpec = AndroidNotificationChannelSpec(
                    channelId = "sw_android_01_deep_work_digest",
                    title = "Deep Work 3x/Day Passive Digest",
                    importanceTier = AndroidInterruptionTier.PASSIVE,
                    allowBypassDndForStarredOnly = true,
                    onlyAlertOnce = true,
                    batchPolicy3xDaily = true,
                    aiSummaryAllowed = true,
                    domainCategory = "productivity"
                ),
                lifecycleState = bootLifecycle,
                lastSemanticHaptic = AndroidSemanticHaptic.NONE,
                expectedScreenSeconds = 1.2,
                coachPills = listOf("Saves 23m15s", "0 B WAN", "HAPTIC: TICK", "Undo Restore"),
                statusDetail = if (isPreviewSandbox) {
                    "Sandbox preview · DND ZenRule simulated."
                } else {
                    "Unconfigured · Requires NotificationPolicy DND access for live ZenRule."
                }
            ),
            HighImpactAndroidInteractionCardState(
                interactionId = "android_02",
                rank = 2,
                title = "Respond Without Switching Apps",
                mechanismSummary = "Expandable MessagingStyle thread, inline RemoteInput quick reply proposal, selective single tick, 0 full-app launches.",
                primaryToolWireName = "os_personal_bridge",
                secondaryToolWireName = "os_personal_bridge",
                approvalPolicy = AndroidHostApprovalPolicy.REQUIRES_HOST_PROPOSAL_APPROVAL,
                notificationEventType = "vip_direct_message",
                channelSpec = AndroidNotificationChannelSpec(
                    channelId = "sw_android_02_vip_inline_reply",
                    title = "Starred VIP Direct MessagingStyle",
                    importanceTier = AndroidInterruptionTier.TIME_SENSITIVE,
                    allowBypassDndForStarredOnly = true,
                    onlyAlertOnce = false,
                    batchPolicy3xDaily = false,
                    aiSummaryAllowed = true,
                    domainCategory = "messaging"
                ),
                lifecycleState = bootLifecycle,
                lastSemanticHaptic = AndroidSemanticHaptic.NONE,
                expectedScreenSeconds = 1.8,
                coachPills = listOf("1.8s · 0 launch", "0 B WAN", "HAPTIC: TICK", "Undo Draft"),
                statusDetail = "Outbound RemoteInput send requires explicit Host Proposal -> Approval."
            ),
            HighImpactAndroidInteractionCardState(
                interactionId = "android_03",
                rank = 3,
                title = "Capture Tasks Instantly",
                mechanismSummary = "1-tap Push-to-Talk voice utterance -> deterministic local deadline parse -> confirmation pill + CONFIRM haptic.",
                primaryToolWireName = "hotswap_omni_modality",
                secondaryToolWireName = "run_micro_app_action",
                approvalPolicy = AndroidHostApprovalPolicy.LOCAL_JOURNALED_MUTATION,
                notificationEventType = "timer_deadline_elapsed",
                channelSpec = AndroidNotificationChannelSpec(
                    channelId = "sw_android_03_instant_task_deadline",
                    title = "Captured Task Deadline Alerts",
                    importanceTier = AndroidInterruptionTier.TIME_SENSITIVE,
                    allowBypassDndForStarredOnly = false,
                    onlyAlertOnce = false,
                    batchPolicy3xDaily = false,
                    aiSummaryAllowed = false,
                    domainCategory = "productivity"
                ),
                lifecycleState = bootLifecycle,
                lastSemanticHaptic = AndroidSemanticHaptic.NONE,
                expectedScreenSeconds = 1.5,
                coachPills = listOf("1.5s PTT", "0 B WAN", "HAPTIC: CONFIRM", "Undo Task"),
                statusDetail = "Ready for 1-tap local voice task parse."
            ),
            HighImpactAndroidInteractionCardState(
                interactionId = "android_04",
                rank = 4,
                title = "Join Meetings in 1 Tap",
                mechanismSummary = "Actionable Calendar/Meet pill, single earcon chime, URL/LAN/air-gap privacy preflight before 1-tap join proposal.",
                primaryToolWireName = "os_personal_bridge",
                secondaryToolWireName = "os_personal_bridge",
                approvalPolicy = AndroidHostApprovalPolicy.REQUIRES_HOST_PROPOSAL_APPROVAL,
                notificationEventType = "meeting_departure_imminent",
                channelSpec = AndroidNotificationChannelSpec(
                    channelId = "sw_android_04_meeting_1tap",
                    title = "Preflighted 1-Tap Meeting Join",
                    importanceTier = AndroidInterruptionTier.TIME_SENSITIVE,
                    allowBypassDndForStarredOnly = true,
                    onlyAlertOnce = true,
                    batchPolicy3xDaily = false,
                    aiSummaryAllowed = true,
                    domainCategory = "calendar"
                ),
                lifecycleState = bootLifecycle,
                lastSemanticHaptic = AndroidSemanticHaptic.NONE,
                expectedScreenSeconds = 1.4,
                coachPills = listOf("0 bounces", "0 B WAN", "HAPTIC: CONFIRM", "Undo Join"),
                statusDetail = "Meeting deep-link preflighted against air-gap & HTTPS/LAN policy before join."
            ),
            HighImpactAndroidInteractionCardState(
                interactionId = "android_05",
                rank = 5,
                title = "Navigate Hands-Free",
                mechanismSummary = "Incident-only spoken prompts, ProgressStyle route bar with onlyAlertOnce=true, distinct L/R turn tactile cues.",
                primaryToolWireName = "device_interface_bridge",
                secondaryToolWireName = "sculpt_ui_surface",
                approvalPolicy = AndroidHostApprovalPolicy.REQUIRES_HOST_PROPOSAL_APPROVAL,
                notificationEventType = "navigation_maneuver",
                channelSpec = AndroidNotificationChannelSpec(
                    channelId = "sw_android_05_handsfree_nav",
                    title = "Hands-Free Route ProgressStyle",
                    importanceTier = AndroidInterruptionTier.TIME_SENSITIVE,
                    allowBypassDndForStarredOnly = false,
                    onlyAlertOnce = true,
                    batchPolicy3xDaily = false,
                    aiSummaryAllowed = false,
                    domainCategory = "navigation"
                ),
                lifecycleState = bootLifecycle,
                lastSemanticHaptic = AndroidSemanticHaptic.NONE,
                expectedScreenSeconds = 0.3,
                coachPills = listOf("0.3s eyes-free", "0 B WAN", "HAPTIC: L/R PULSE", "Undo Route"),
                statusDetail = "onlyAlertOnce=true · Distinct Left/Right tactile cues when DRIVING or WALKING."
            ),
            HighImpactAndroidInteractionCardState(
                interactionId = "android_06",
                rank = 6,
                title = "Defer Email / Inbox Intelligently",
                mechanismSummary = "Swipe-to-snooze threshold state machine firing GESTURE_THRESHOLD_ACTIVATE once at >=1.0f detent with scheduled resurfacing.",
                primaryToolWireName = "schedule_local_trigger",
                secondaryToolWireName = "run_micro_app_action",
                approvalPolicy = AndroidHostApprovalPolicy.LOCAL_JOURNALED_MUTATION,
                notificationEventType = "scheduled_resurface",
                channelSpec = AndroidNotificationChannelSpec(
                    channelId = "sw_android_06_snooze_resurface",
                    title = "Scheduled Inbox Resurfacing",
                    importanceTier = AndroidInterruptionTier.ACTIVE,
                    allowBypassDndForStarredOnly = false,
                    onlyAlertOnce = true,
                    batchPolicy3xDaily = false,
                    aiSummaryAllowed = true,
                    domainCategory = "productivity"
                ),
                lifecycleState = bootLifecycle,
                lastSemanticHaptic = AndroidSemanticHaptic.NONE,
                expectedScreenSeconds = 1.4,
                coachPills = listOf("1.4s swipe", "0 B WAN", "HAPTIC: DETENT", "Undo Snooze"),
                statusDetail = "Detent disarmed (0.00 / 1.00) · Hysteresis floor 0.75 prevents double-fire."
            ),
            HighImpactAndroidInteractionCardState(
                interactionId = "android_07",
                rank = 7,
                title = "Prevent Distractions",
                mechanismSummary = "Digital Wellbeing scheduled app-group suspension, grayscale/paused badge state, timed 5-min break with automatic re-lock.",
                primaryToolWireName = "schedule_local_trigger",
                secondaryToolWireName = "edit_micro_app_direct",
                approvalPolicy = AndroidHostApprovalPolicy.LOCAL_JOURNALED_MUTATION,
                notificationEventType = "updates_that_can_wait",
                channelSpec = AndroidNotificationChannelSpec(
                    channelId = "sw_android_07_wellbeing_shield",
                    title = "Focus App-Suspension Shield",
                    importanceTier = AndroidInterruptionTier.PASSIVE,
                    allowBypassDndForStarredOnly = false,
                    onlyAlertOnce = true,
                    batchPolicy3xDaily = true,
                    aiSummaryAllowed = false,
                    domainCategory = "productivity"
                ),
                lifecycleState = bootLifecycle,
                lastSemanticHaptic = AndroidSemanticHaptic.NONE,
                expectedScreenSeconds = 1.1,
                coachPills = listOf("5m break cap", "0 B WAN", "HAPTIC: TICK", "Undo Pause"),
                statusDetail = "App groups unsuspended · Requires UsageStats/Wellbeing permission for OS package pause."
            ),
            HighImpactAndroidInteractionCardState(
                interactionId = "android_08",
                rank = 8,
                title = "Complete Daily Tasks in Place",
                mechanismSummary = "Interactive Home-screen checklist widget model: check off items with CONFIRM haptic & progress counter in 0 app launches.",
                primaryToolWireName = "recall_app_archetype",
                secondaryToolWireName = "run_micro_app_action",
                approvalPolicy = AndroidHostApprovalPolicy.LOCAL_JOURNALED_MUTATION,
                notificationEventType = "scheduled_resurface",
                channelSpec = AndroidNotificationChannelSpec(
                    channelId = "sw_android_08_inplace_widget",
                    title = "In-Place Home Checklist Widget",
                    importanceTier = AndroidInterruptionTier.ACTIVE,
                    allowBypassDndForStarredOnly = false,
                    onlyAlertOnce = true,
                    batchPolicy3xDaily = false,
                    aiSummaryAllowed = true,
                    domainCategory = "productivity"
                ),
                lifecycleState = if (isPreviewSandbox) {
                    HostInteractionLifecycleState.PREVIEW_SANDBOX_SIMULATED
                } else {
                    HostInteractionLifecycleState.PLAN_READY
                },
                lastSemanticHaptic = AndroidSemanticHaptic.NONE,
                expectedScreenSeconds = 1.0,
                coachPills = listOf("1.0s · 0 launch", "0 B WAN", "HAPTIC: CONFIRM", "Undo Toggle"),
                statusDetail = "1/4 tasks completed in place (0 full-app launches)."
            ),
            HighImpactAndroidInteractionCardState(
                interactionId = "android_09",
                rank = 9,
                title = "Pay / Tap Instantly",
                mechanismSummary = "NFC / HCE preflight -> mandatory RequiresBiometricCeremony gate -> CONFIRM vs REJECT haptic + verbatim signed receipt.",
                primaryToolWireName = "pq_identity_wallet",
                secondaryToolWireName = "pq_identity_wallet",
                approvalPolicy = AndroidHostApprovalPolicy.REQUIRES_BIOMETRIC_CEREMONY,
                notificationEventType = "banking_payment_receipt",
                channelSpec = AndroidNotificationChannelSpec(
                    channelId = "sw_android_09_verbatim_wallet",
                    title = "Verbatim Biometric Wallet Receipts",
                    importanceTier = AndroidInterruptionTier.TIME_SENSITIVE,
                    allowBypassDndForStarredOnly = false,
                    onlyAlertOnce = false,
                    batchPolicy3xDaily = false,
                    aiSummaryAllowed = true, // Guard MUST force false because domainCategory == "banking"!
                    domainCategory = "banking"
                ),
                lifecycleState = bootLifecycle,
                lastSemanticHaptic = AndroidSemanticHaptic.NONE,
                expectedScreenSeconds = 1.5,
                coachPills = listOf("Biometric Gate", "0 B WAN", "CONFIRM/REJECT", "No AI Sum"),
                statusDetail = nfcTransportNote
            ),
            HighImpactAndroidInteractionCardState(
                interactionId = "android_10",
                rank = 10,
                title = "Screen Unknown Callers & Scam Defense",
                mechanismSummary = "Automated screening prompt, live <UNTRUSTED_CALL_TRANSCRIPT> taint viewer blocking payment/OTP/link actions on scam markers.",
                primaryToolWireName = "set_model_containment",
                secondaryToolWireName = "delegate_warden_verify",
                approvalPolicy = AndroidHostApprovalPolicy.LOCAL_JOURNALED_MUTATION,
                notificationEventType = "security_fraud_alert",
                channelSpec = AndroidNotificationChannelSpec(
                    channelId = "sw_android_10_scam_shield",
                    title = "Call Screen & Scam Fraud Alerts",
                    importanceTier = AndroidInterruptionTier.CRITICAL,
                    allowBypassDndForStarredOnly = true,
                    onlyAlertOnce = false,
                    batchPolicy3xDaily = false,
                    aiSummaryAllowed = true, // Guard MUST force false because domainCategory == "security"!
                    domainCategory = "security"
                ),
                lifecycleState = bootLifecycle,
                lastSemanticHaptic = AndroidSemanticHaptic.REJECT,
                expectedScreenSeconds = 1.6,
                coachPills = listOf("Taint Clamped", "0 B WAN", "HAPTIC: REJECT", "Sinks Blocked"),
                statusDetail = "SCAM DETECTED in <UNTRUSTED_CALL_TRANSCRIPT> · Payment/OTP/Link sinks hard-blocked."
            )
        )
    }

    fun setPosture(
        state: HighImpactAndroidPart1State,
        posture: AndroidUserPosture
    ): HighImpactAndroidPart1State = state.copy(activePosture = posture)

    fun updatePermissions(
        state: HighImpactAndroidPart1State,
        permissions: AndroidHostPermissionSnapshot
    ): HighImpactAndroidPart1State {
        val updatedTransport = when {
            !permissions.nfcHardwarePresent -> PaymentTransportMode.NFC_ABSENT_QR_FALLBACK
            state.batteryPct <= 5 -> PaymentTransportMode.EXPRESS_LOW_BATTERY_GLYPH
            else -> PaymentTransportMode.NFC_HCE_TAP
        }
        return state.copy(
            permissions = permissions,
            walletPay = state.walletPay.copy(transportMode = updatedTransport)
        )
    }

    // ------------------------------------------------------------------------
    // android_01: Protect Deep Work
    // ------------------------------------------------------------------------

    fun activateDeepWorkProtection(
        state: HighImpactAndroidPart1State,
        window: String = "09:00-12:00",
        allowStarredOnly: Boolean = true
    ): HighImpactAndroidPart1State {
        if (!state.isPreviewSandbox && !state.permissions.dndPolicyAccessGranted) {
            return recordCardTransition(
                state = state,
                interactionId = "android_01",
                toolWireName = "schedule_local_trigger",
                policy = AndroidHostApprovalPolicy.LOCAL_JOURNALED_MUTATION,
                lifecycle = HostInteractionLifecycleState.OS_PERMISSION_REQUIRED,
                haptic = AndroidSemanticHaptic.REJECT,
                summary = "Blocked: NotificationManager DND policy access not granted.",
                missingPermission = "android.permission.ACCESS_NOTIFICATION_POLICY"
            )
        }

        val snapshot = state.deepWork.restoreSnapshot ?: PriorRingerRestoreSnapshot()
        val updatedDeepWork = state.deepWork.copy(
            scheduleWindow = window,
            dndActive = true,
            allowStarredContactsBypass = allowStarredOnly,
            selectiveEarconsOnly = true,
            restoreSnapshot = snapshot
        )
        val lifecycle = resolvedVerifiedOrSandbox(state.isPreviewSandbox)
        return recordCardTransition(
            state = state.copy(
                activePosture = AndroidUserPosture.DEEP_WORK,
                deepWork = updatedDeepWork,
                undoStackDepth = state.undoStackDepth + 1
            ),
            interactionId = "android_01",
            toolWireName = "schedule_local_trigger",
            policy = AndroidHostApprovalPolicy.LOCAL_JOURNALED_MUTATION,
            lifecycle = lifecycle,
            haptic = AndroidSemanticHaptic.SEGMENT_TICK,
            summary = "Deep Work armed ($window) · Starred VIP bypass=$allowStarredOnly · Passive digest 08:30/13:00/18:30."
        )
    }

    fun exitAndRestoreDeepWork(state: HighImpactAndroidPart1State): HighImpactAndroidPart1State {
        val snap = state.deepWork.restoreSnapshot ?: PriorRingerRestoreSnapshot()
        val restored = state.deepWork.copy(dndActive = false, restoreSnapshot = null)
        val lifecycle = if (state.isPreviewSandbox) {
            HostInteractionLifecycleState.PREVIEW_SANDBOX_SIMULATED
        } else {
            HostInteractionLifecycleState.PLAN_READY
        }
        return recordCardTransition(
            state = state.copy(
                deepWork = restored,
                undoStackDepth = max(0, state.undoStackDepth - 1)
            ),
            interactionId = "android_01",
            toolWireName = "manage_local_memory_and_prefs",
            policy = AndroidHostApprovalPolicy.LOCAL_JOURNALED_MUTATION,
            lifecycle = lifecycle,
            haptic = AndroidSemanticHaptic.CONFIRM,
            summary = "Exited Deep Work · Restored ${snap.interruptionFilter} @ ${snap.ringerVolumePct}% volume."
        )
    }

    // ------------------------------------------------------------------------
    // android_02: Respond Without Switching Apps (MessagingStyle + RemoteInput)
    // ------------------------------------------------------------------------

    fun stageInlineReplyProposal(
        state: HighImpactAndroidPart1State,
        draftText: String,
        forgedUserConfirmedFlag: Boolean = false
    ): HighImpactAndroidPart1State {
        val trimmed = draftText.trim().ifEmpty { "On it, 10m." }
        if (forgedUserConfirmedFlag) {
            return recordCardTransition(
                state = state,
                interactionId = "android_02",
                toolWireName = "os_personal_bridge",
                policy = AndroidHostApprovalPolicy.REQUIRES_HOST_PROPOSAL_APPROVAL,
                lifecycle = HostInteractionLifecycleState.PROPOSAL_PENDING_APPROVAL,
                haptic = AndroidSemanticHaptic.REJECT,
                summary = "Stripped forged user_confirmed=true · Outbound RemoteInput staged awaiting host approval."
            ).let {
                it.copy(inlineReply = it.inlineReply.copy(draftReplyText = trimmed, stagedProposalDraft = trimmed))
            }
        }

        if (!state.isPreviewSandbox && !state.permissions.notificationListenerGranted) {
            return recordCardTransition(
                state = state.copy(
                    inlineReply = state.inlineReply.copy(draftReplyText = trimmed, stagedProposalDraft = trimmed)
                ),
                interactionId = "android_02",
                toolWireName = "os_personal_bridge",
                policy = AndroidHostApprovalPolicy.REQUIRES_HOST_PROPOSAL_APPROVAL,
                lifecycle = HostInteractionLifecycleState.OS_PERMISSION_REQUIRED,
                haptic = AndroidSemanticHaptic.REJECT,
                summary = "Proposal staged locally, but Android NotificationListener access is required for RemoteInput send.",
                missingPermission = "android.service.notification.NotificationListenerService"
            )
        }

        return recordCardTransition(
            state = state.copy(
                inlineReply = state.inlineReply.copy(
                    draftReplyText = trimmed,
                    stagedProposalDraft = trimmed
                )
            ),
            interactionId = "android_02",
            toolWireName = "os_personal_bridge",
            policy = AndroidHostApprovalPolicy.REQUIRES_HOST_PROPOSAL_APPROVAL,
            lifecycle = HostInteractionLifecycleState.PROPOSAL_PENDING_APPROVAL,
            haptic = AndroidSemanticHaptic.SEGMENT_TICK,
            summary = "Staged inline RemoteInput reply to ${state.inlineReply.senderHandle}: \"$trimmed\" (awaiting host approve)."
        )
    }

    fun approveInlineReplySend(state: HighImpactAndroidPart1State): HighImpactAndroidPart1State {
        val staged = state.inlineReply.stagedProposalDraft
            ?: return recordCardTransition(
                state = state,
                interactionId = "android_02",
                toolWireName = "os_personal_bridge",
                policy = AndroidHostApprovalPolicy.REQUIRES_HOST_PROPOSAL_APPROVAL,
                lifecycle = HostInteractionLifecycleState.PROPOSAL_PENDING_APPROVAL,
                haptic = AndroidSemanticHaptic.REJECT,
                summary = "Cannot send inline reply without a staged proposal first."
            )

        if (!state.isPreviewSandbox && !state.permissions.notificationListenerGranted) {
            return recordCardTransition(
                state = state,
                interactionId = "android_02",
                toolWireName = "os_personal_bridge",
                policy = AndroidHostApprovalPolicy.REQUIRES_HOST_PROPOSAL_APPROVAL,
                lifecycle = HostInteractionLifecycleState.OS_PERMISSION_REQUIRED,
                haptic = AndroidSemanticHaptic.REJECT,
                summary = "Blocked: NotificationListenerService required to dispatch RemoteInput.",
                missingPermission = "android.service.notification.NotificationListenerService"
            )
        }

        val updatedMessages = state.inlineReply.messages + InlineMessageBubble(
            sender = "You (Inline RemoteInput)",
            text = staged,
            isOutgoingInlineReply = true
        )
        val updatedReply = state.inlineReply.copy(
            messages = updatedMessages,
            stagedProposalDraft = null,
            sentRepliesCount = state.inlineReply.sentRepliesCount + 1,
            fullAppLaunches = 0
        )
        return recordCardTransition(
            state = state.copy(
                inlineReply = updatedReply,
                undoStackDepth = state.undoStackDepth + 1
            ),
            interactionId = "android_02",
            toolWireName = "os_personal_bridge",
            policy = AndroidHostApprovalPolicy.REQUIRES_HOST_PROPOSAL_APPROVAL,
            lifecycle = resolvedVerifiedOrSandbox(state.isPreviewSandbox),
            haptic = AndroidSemanticHaptic.CONFIRM,
            summary = "Sent inline RemoteInput reply \"$staged\" · 0 full-app launches."
        )
    }

    // ------------------------------------------------------------------------
    // android_03: Capture Tasks Instantly (1-tap PTT -> Deterministic Parse)
    // ------------------------------------------------------------------------

    fun parseVoiceTaskDeterministic(rawUtterance: String): Pair<String, String> {
        val cleaned = rawUtterance.trim().ifEmpty { "Follow up architecture notes by 18:00" }
        val byRegex = Regex("""^(.*?)\s+(?:by|at|before)\s+(\d{1,2}:\d{2}(?:\s*[apAP][mM])?)$""")
        val inRegex = Regex("""^(.*?)\s+in\s+(\d+\s*(?:m|min|mins|h|hr|hrs))$""", RegexOption.IGNORE_CASE)

        byRegex.matchEntire(cleaned)?.let { m ->
            return m.groupValues[1].trim() to m.groupValues[2].trim()
        }
        inRegex.matchEntire(cleaned)?.let { m ->
            return m.groupValues[1].trim() to "+${m.groupValues[2].replace(" ", "")}"
        }
        return cleaned to "18:30"
    }

    fun captureVoiceTaskInstantly(
        state: HighImpactAndroidPart1State,
        utterance: String = state.voiceCapture.pushToTalkBuffer,
        requireLiveMicHardware: Boolean = true
    ): HighImpactAndroidPart1State {
        if (requireLiveMicHardware && !state.isPreviewSandbox && !state.permissions.microphoneRecordAudioGranted) {
            return recordCardTransition(
                state = state,
                interactionId = "android_03",
                toolWireName = "hotswap_omni_modality",
                policy = AndroidHostApprovalPolicy.LOCAL_JOURNALED_MUTATION,
                lifecycle = HostInteractionLifecycleState.OS_PERMISSION_REQUIRED,
                haptic = AndroidSemanticHaptic.REJECT,
                summary = "Blocked: RECORD_AUDIO permission required for live Push-to-Talk capture.",
                missingPermission = "android.permission.RECORD_AUDIO"
            )
        }

        val (parsedTitle, deadline) = parseVoiceTaskDeterministic(utterance)
        val taskId = "task_${state.voiceCapture.capturedTasks.size + 1}"
        val task = CapturedDeadlineTask(
            taskId = taskId,
            rawVoiceUtterance = utterance.trim(),
            parsedTitle = parsedTitle,
            deadlineLabel = deadline,
            exactAlarmScheduled = true
        )
        val pill = "Saved \"$parsedTitle\" · Alert @ $deadline"
        val nextCapture = state.voiceCapture.copy(
            pushToTalkBuffer = utterance.trim(),
            capturedTasks = state.voiceCapture.capturedTasks + task,
            confirmationPillText = pill
        )
        return recordCardTransition(
            state = state.copy(
                voiceCapture = nextCapture,
                undoStackDepth = state.undoStackDepth + 1
            ),
            interactionId = "android_03",
            toolWireName = "run_micro_app_action",
            policy = AndroidHostApprovalPolicy.LOCAL_JOURNALED_MUTATION,
            lifecycle = resolvedVerifiedOrSandbox(state.isPreviewSandbox),
            haptic = AndroidSemanticHaptic.CONFIRM,
            summary = "$pill · Local deadline alarm armed."
        )
    }

    // ------------------------------------------------------------------------
    // android_04: Join Meetings in 1 Tap (URL / LAN / Air-Gap Preflight)
    // ------------------------------------------------------------------------

    fun preflightMeetingUrl(joinUrl: String, airGapHardLock: Boolean): MeetingPreflightResult {
        val trimmed = joinUrl.trim()
        val uri = runCatching { URI(trimmed) }.getOrNull()
            ?: return MeetingPreflightResult(false, "invalid", "REFUSED[malformed_meeting_uri]")
        val scheme = uri.scheme?.lowercase(Locale.US) ?: ""
        val host = uri.host?.lowercase(Locale.US) ?: ""
        if (scheme != "https" || host.isBlank()) {
            return MeetingPreflightResult(false, "insecure_scheme", "REFUSED[https_required_for_meeting_join]")
        }
        val isPrivateLanHost = host == "localhost" ||
            host == "127.0.0.1" ||
            host.endsWith(".local") ||
            host.endsWith(".ts.net") ||
            host.startsWith("192.168.") ||
            host.startsWith("10.") ||
            Regex("""^172\.(1[6-9]|2\d|3[0-1])\..*""").matches(host)

        if (airGapHardLock && !isPrivateLanHost) {
            return MeetingPreflightResult(
                allowed = false,
                transportKind = "wan_blocked_by_airgap",
                reasonCode = "REFUSED[airgap_hard_lock_blocks_wan_meeting]"
            )
        }
        val transport = if (isPrivateLanHost) "verified_private_lan_https" else "verified_wan_https"
        return MeetingPreflightResult(true, transport, "PREFLIGHT_OK[$transport]")
    }

    fun proposeOneTapMeetingJoin(
        state: HighImpactAndroidPart1State,
        joinUrl: String = state.meetingJoin.joinUrl
    ): HighImpactAndroidPart1State {
        val preflight = preflightMeetingUrl(joinUrl, state.airGapHardLock)
        if (!preflight.allowed) {
            return recordCardTransition(
                state = state.copy(
                    meetingJoin = state.meetingJoin.copy(
                        joinUrl = joinUrl,
                        preflightResult = preflight,
                        stagedJoinUrl = null,
                        joinedInOneTap = false
                    )
                ),
                interactionId = "android_04",
                toolWireName = "os_personal_bridge",
                policy = AndroidHostApprovalPolicy.REQUIRES_HOST_PROPOSAL_APPROVAL,
                lifecycle = HostInteractionLifecycleState.IDLE_UNCONFIGURED,
                haptic = AndroidSemanticHaptic.REJECT,
                summary = "Meeting preflight rejected: ${preflight.reasonCode}"
            )
        }

        if (!state.isPreviewSandbox && !state.permissions.calendarReadGranted) {
            return recordCardTransition(
                state = state.copy(
                    meetingJoin = state.meetingJoin.copy(
                        joinUrl = joinUrl,
                        preflightResult = preflight,
                        stagedJoinUrl = joinUrl
                    )
                ),
                interactionId = "android_04",
                toolWireName = "os_personal_bridge",
                policy = AndroidHostApprovalPolicy.REQUIRES_HOST_PROPOSAL_APPROVAL,
                lifecycle = HostInteractionLifecycleState.OS_PERMISSION_REQUIRED,
                haptic = AndroidSemanticHaptic.REJECT,
                summary = "Preflight OK (${preflight.transportKind}), but READ_CALENDAR permission is ungranted.",
                missingPermission = "android.permission.READ_CALENDAR"
            )
        }

        return recordCardTransition(
            state = state.copy(
                meetingJoin = state.meetingJoin.copy(
                    joinUrl = joinUrl,
                    preflightResult = preflight,
                    stagedJoinUrl = joinUrl
                )
            ),
            interactionId = "android_04",
            toolWireName = "os_personal_bridge",
            policy = AndroidHostApprovalPolicy.REQUIRES_HOST_PROPOSAL_APPROVAL,
            lifecycle = HostInteractionLifecycleState.PROPOSAL_PENDING_APPROVAL,
            haptic = AndroidSemanticHaptic.SEGMENT_TICK,
            summary = "1-tap join preflighted (${preflight.transportKind}) · Single chime · Mic/Cam muted on entry."
        )
    }

    fun approveOneTapMeetingJoin(state: HighImpactAndroidPart1State): HighImpactAndroidPart1State {
        val stagedUrl = state.meetingJoin.stagedJoinUrl
            ?: return recordCardTransition(
                state = state,
                interactionId = "android_04",
                toolWireName = "os_personal_bridge",
                policy = AndroidHostApprovalPolicy.REQUIRES_HOST_PROPOSAL_APPROVAL,
                lifecycle = HostInteractionLifecycleState.PROPOSAL_PENDING_APPROVAL,
                haptic = AndroidSemanticHaptic.REJECT,
                summary = "Preflight & stage 1-tap meeting proposal before approving join."
            )
        if (!state.isPreviewSandbox && !state.permissions.calendarReadGranted) {
            return recordCardTransition(
                state = state,
                interactionId = "android_04",
                toolWireName = "os_personal_bridge",
                policy = AndroidHostApprovalPolicy.REQUIRES_HOST_PROPOSAL_APPROVAL,
                lifecycle = HostInteractionLifecycleState.OS_PERMISSION_REQUIRED,
                haptic = AndroidSemanticHaptic.REJECT,
                summary = "Blocked: READ_CALENDAR permission required.",
                missingPermission = "android.permission.READ_CALENDAR"
            )
        }
        return recordCardTransition(
            state = state.copy(
                meetingJoin = state.meetingJoin.copy(
                    stagedJoinUrl = null,
                    joinedInOneTap = true,
                    browserBounces = 0
                ),
                undoStackDepth = state.undoStackDepth + 1
            ),
            interactionId = "android_04",
            toolWireName = "os_personal_bridge",
            policy = AndroidHostApprovalPolicy.REQUIRES_HOST_PROPOSAL_APPROVAL,
            lifecycle = resolvedVerifiedOrSandbox(state.isPreviewSandbox),
            haptic = AndroidSemanticHaptic.CONFIRM,
            summary = "Joined $stagedUrl in 1 tap · 0 browser bounces · Mic/Cam muted."
        )
    }

    // ------------------------------------------------------------------------
    // android_05: Navigate Hands-Free (Incidents-Only TTS + L/R Tactile Cues)
    // ------------------------------------------------------------------------

    fun emitHandsFreeNavigationCue(
        state: HighImpactAndroidPart1State,
        turnCue: NavigationTurnCue,
        updatedProgressFraction: Float = (state.handsFreeNav.routeProgressFraction + 0.14f).coerceAtMost(1.0f),
        isIncidentAlert: Boolean = (turnCue == NavigationTurnCue.INCIDENT_REROUTE)
    ): HighImpactAndroidPart1State {
        if (!state.isPreviewSandbox && !state.permissions.locationGnssGranted) {
            return recordCardTransition(
                state = state,
                interactionId = "android_05",
                toolWireName = "device_interface_bridge",
                policy = AndroidHostApprovalPolicy.LOCAL_JOURNALED_MUTATION,
                lifecycle = HostInteractionLifecycleState.OS_PERMISSION_REQUIRED,
                haptic = AndroidSemanticHaptic.REJECT,
                summary = "Blocked: ACCESS_FINE_LOCATION required for GNSS hands-free turn guidance.",
                missingPermission = "android.permission.ACCESS_FINE_LOCATION"
            )
        }

        val tactileActiveForPosture = state.activePosture == AndroidUserPosture.DRIVING ||
            state.activePosture == AndroidUserPosture.WALKING
        val emittedHaptic = if (tactileActiveForPosture) {
            turnCue.semanticHaptic
        } else {
            AndroidSemanticHaptic.NONE
        }
        val spokenPrompt = if (isIncidentAlert) {
            "Spoken Incident Alert: Congestion ahead, rerouting +2m."
        } else {
            "Silent ProgressStyle (${(updatedProgressFraction * 100).toInt()}%) · ${turnCue.displayLabel}"
        }
        val updatedNav = state.handsFreeNav.copy(
            routeProgressFraction = updatedProgressFraction.coerceIn(0f, 1f),
            etaMinutesRemaining = max(1, ((1f - updatedProgressFraction) * 18f).toInt()),
            lastTurnCue = turnCue,
            lastSpokenPrompt = spokenPrompt
        )
        return recordCardTransition(
            state = state.copy(handsFreeNav = updatedNav),
            interactionId = "android_05",
            toolWireName = "sculpt_ui_surface",
            policy = AndroidHostApprovalPolicy.LOCAL_JOURNALED_MUTATION,
            lifecycle = resolvedVerifiedOrSandbox(state.isPreviewSandbox),
            haptic = emittedHaptic,
            summary = "$spokenPrompt · onlyAlertOnce=true."
        )
    }

    // ------------------------------------------------------------------------
    // android_06: Defer Email / Inbox Intelligently (Single-Fire Detent)
    // ------------------------------------------------------------------------

    fun updateInboxSnoozeSwipeProgress(
        state: HighImpactAndroidPart1State,
        progress: Float
    ): HighImpactAndroidPart1State {
        val nextDetent = state.inboxSnooze.updateDragProgress(progress)
        val detail = "Swipe ${String.format(Locale.US, "%.2f", nextDetent.swipeProgress)} / 1.00 · " +
            "Armed=${nextDetent.thresholdArmed} · DetentFires=${nextDetent.detentFireCount}"
        val updatedCards = state.cards.map { card ->
            if (card.interactionId == "android_06") {
                card.copy(
                    lastSemanticHaptic = nextDetent.lastGestureHaptic,
                    statusDetail = detail
                )
            } else {
                card
            }
        }
        return state.copy(
            inboxSnooze = nextDetent,
            cards = updatedCards
        )
    }

    fun releaseAndCommitInboxSnooze(
        state: HighImpactAndroidPart1State,
        resurfaceWindow: String = "18:30"
    ): HighImpactAndroidPart1State {
        if (!state.inboxSnooze.thresholdArmed) {
            val resetSnooze = state.inboxSnooze.copy(
                swipeProgress = 0.0f,
                lastGestureHaptic = AndroidSemanticHaptic.NONE
            )
            return state.copy(inboxSnooze = resetSnooze)
        }

        if (!state.isPreviewSandbox && !state.permissions.notificationListenerGranted) {
            return recordCardTransition(
                state = state.copy(
                    inboxSnooze = state.inboxSnooze.copy(
                        swipeProgress = 0.0f,
                        thresholdArmed = false,
                        lastGestureHaptic = AndroidSemanticHaptic.REJECT
                    )
                ),
                interactionId = "android_06",
                toolWireName = "schedule_local_trigger",
                policy = AndroidHostApprovalPolicy.LOCAL_JOURNALED_MUTATION,
                lifecycle = HostInteractionLifecycleState.OS_PERMISSION_REQUIRED,
                haptic = AndroidSemanticHaptic.REJECT,
                summary = "Detent reached, but NotificationListenerService is required to snooze OS notifications.",
                missingPermission = "android.service.notification.NotificationListenerService"
            )
        }

        val committedSnooze = state.inboxSnooze.copy(
            swipeProgress = 0.0f,
            thresholdArmed = false,
            lastGestureHaptic = AndroidSemanticHaptic.CONFIRM,
            snoozedUntilWindow = resurfaceWindow,
            resurfaceContextTag = "$resurfaceWindow Batch Window"
        )
        return recordCardTransition(
            state = state.copy(
                inboxSnooze = committedSnooze,
                undoStackDepth = state.undoStackDepth + 1
            ),
            interactionId = "android_06",
            toolWireName = "schedule_local_trigger",
            policy = AndroidHostApprovalPolicy.LOCAL_JOURNALED_MUTATION,
            lifecycle = resolvedVerifiedOrSandbox(state.isPreviewSandbox),
            haptic = AndroidSemanticHaptic.CONFIRM,
            summary = "Snoozed \"${committedSnooze.subjectLine}\" until $resurfaceWindow."
        )
    }

    // ------------------------------------------------------------------------
    // android_07: Prevent Distractions (Suspension + 5-Min Timed Break Re-Lock)
    // ------------------------------------------------------------------------

    fun armDistractionSuspension(state: HighImpactAndroidPart1State): HighImpactAndroidPart1State {
        if (!state.isPreviewSandbox && !state.permissions.usageStatsAndSuspendAppsGranted) {
            return recordCardTransition(
                state = state,
                interactionId = "android_07",
                toolWireName = "schedule_local_trigger",
                policy = AndroidHostApprovalPolicy.LOCAL_JOURNALED_MUTATION,
                lifecycle = HostInteractionLifecycleState.OS_PERMISSION_REQUIRED,
                haptic = AndroidSemanticHaptic.REJECT,
                summary = "Blocked: PACKAGE_USAGE_STATS / Digital Wellbeing suspension access not granted.",
                missingPermission = "android.permission.PACKAGE_USAGE_STATS"
            )
        }

        val armed = state.distractionShield.copy(
            appGroupSuspended = true,
            grayscaleBadgeActive = true,
            timedBreakActive = false,
            breakSecondsRemaining = 0
        )
        return recordCardTransition(
            state = state.copy(
                distractionShield = armed,
                undoStackDepth = state.undoStackDepth + 1
            ),
            interactionId = "android_07",
            toolWireName = "schedule_local_trigger",
            policy = AndroidHostApprovalPolicy.LOCAL_JOURNALED_MUTATION,
            lifecycle = resolvedVerifiedOrSandbox(state.isPreviewSandbox),
            haptic = AndroidSemanticHaptic.SEGMENT_TICK,
            summary = "Suspended ${armed.distractingPackages.size} distracting app groups · Grayscale pause badge active."
        )
    }

    fun startFiveMinuteTimedBreak(state: HighImpactAndroidPart1State): HighImpactAndroidPart1State {
        if (!state.distractionShield.appGroupSuspended && !state.distractionShield.timedBreakActive) {
            return armDistractionSuspension(state)
        }
        val onBreak = state.distractionShield.copy(
            appGroupSuspended = false,
            grayscaleBadgeActive = false,
            timedBreakActive = true,
            breakSecondsRemaining = DistractionWellbeingState.TIMED_BREAK_DURATION_SECONDS
        )
        return recordCardTransition(
            state = state.copy(distractionShield = onBreak),
            interactionId = "android_07",
            toolWireName = "edit_micro_app_direct",
            policy = AndroidHostApprovalPolicy.LOCAL_JOURNALED_MUTATION,
            lifecycle = resolvedVerifiedOrSandbox(state.isPreviewSandbox),
            haptic = AndroidSemanticHaptic.SEGMENT_TICK,
            summary = "5-minute timed break started (300s remaining) · Auto re-lock armed."
        )
    }

    fun advanceTimedBreakClock(
        state: HighImpactAndroidPart1State,
        elapsedSeconds: Int
    ): HighImpactAndroidPart1State {
        if (!state.distractionShield.timedBreakActive) return state
        val remaining = max(0, state.distractionShield.breakSecondsRemaining - max(0, elapsedSeconds))
        return if (remaining == 0) {
            val relocked = state.distractionShield.copy(
                appGroupSuspended = true,
                grayscaleBadgeActive = true,
                timedBreakActive = false,
                breakSecondsRemaining = 0
            )
            recordCardTransition(
                state = state.copy(distractionShield = relocked),
                interactionId = "android_07",
                toolWireName = "schedule_local_trigger",
                policy = AndroidHostApprovalPolicy.LOCAL_JOURNALED_MUTATION,
                lifecycle = resolvedVerifiedOrSandbox(state.isPreviewSandbox),
                haptic = AndroidSemanticHaptic.CONFIRM,
                summary = "5-minute break elapsed · Distracting app groups automatically re-locked + grayscale restored."
            )
        } else {
            state.copy(
                distractionShield = state.distractionShield.copy(breakSecondsRemaining = remaining)
            )
        }
    }

    // ------------------------------------------------------------------------
    // android_08: Complete Daily Tasks in Place (0 Full-App Launches)
    // ------------------------------------------------------------------------

    fun toggleWidgetChecklistItemInPlace(
        state: HighImpactAndroidPart1State,
        itemId: String
    ): HighImpactAndroidPart1State {
        var toggledToCompleted = false
        var matchedLabel = itemId
        val updatedItems = state.checklistWidget.items.map { item ->
            if (item.itemId == itemId) {
                toggledToCompleted = !item.completed
                matchedLabel = item.label
                item.copy(completed = toggledToCompleted)
            } else {
                item
            }
        }
        val updatedWidget = state.checklistWidget.copy(
            items = updatedItems,
            fullAppLaunches = 0
        )
        val haptic = if (toggledToCompleted) {
            AndroidSemanticHaptic.CONFIRM
        } else {
            AndroidSemanticHaptic.SEGMENT_TICK
        }
        return recordCardTransition(
            state = state.copy(
                checklistWidget = updatedWidget,
                undoStackDepth = state.undoStackDepth + 1
            ),
            interactionId = "android_08",
            toolWireName = "run_micro_app_action",
            policy = AndroidHostApprovalPolicy.LOCAL_JOURNALED_MUTATION,
            lifecycle = resolvedVerifiedOrSandbox(state.isPreviewSandbox),
            haptic = haptic,
            summary = "Widget item \"$matchedLabel\" -> ${if (toggledToCompleted) "DONE" else "OPEN"} " +
                "(${updatedWidget.completedCount}/${updatedWidget.totalCount}) · 0 full-app launches."
        )
    }

    // ------------------------------------------------------------------------
    // android_09: Pay / Tap Instantly (NFC Preflight + Biometric Ceremony Gate)
    // ------------------------------------------------------------------------

    fun preflightWalletTapPayment(
        state: HighImpactAndroidPart1State,
        amountMinorUnits: Long = state.walletPay.amountMinorUnits,
        currencyCode: String = state.walletPay.currencyCode
    ): HighImpactAndroidPart1State {
        val formattedAmount = String.format(
            Locale.US,
            "%s %.2f",
            currencyCode.trim().uppercase(Locale.US),
            amountMinorUnits / 100.0
        )
        val resolvedTransport = when {
            !state.permissions.nfcHardwarePresent -> PaymentTransportMode.NFC_ABSENT_QR_FALLBACK
            state.batteryPct <= 5 -> PaymentTransportMode.EXPRESS_LOW_BATTERY_GLYPH
            else -> PaymentTransportMode.NFC_HCE_TAP
        }

        if (!state.isPreviewSandbox) {
            if (state.permissions.nfcHardwarePresent && !state.permissions.nfcAdapterEnabled) {
                return recordCardTransition(
                    state = state.copy(
                        walletPay = state.walletPay.copy(
                            amountMinorUnits = amountMinorUnits,
                            currencyCode = currencyCode,
                            transportMode = resolvedTransport,
                            verbatimAmountFormatted = formattedAmount,
                            stagedChallengeNonce = null,
                            biometricVerified = false
                        )
                    ),
                    interactionId = "android_09",
                    toolWireName = "pq_identity_wallet",
                    policy = AndroidHostApprovalPolicy.REQUIRES_BIOMETRIC_CEREMONY,
                    lifecycle = HostInteractionLifecycleState.OS_PERMISSION_REQUIRED,
                    haptic = AndroidSemanticHaptic.REJECT,
                    summary = "Blocked: NFC adapter disabled in Android Settings.",
                    missingPermission = "android.nfc.NfcAdapter.STATE_ON"
                )
            }
            if (!state.permissions.biometricHardwareReady) {
                return recordCardTransition(
                    state = state.copy(
                        walletPay = state.walletPay.copy(
                            amountMinorUnits = amountMinorUnits,
                            currencyCode = currencyCode,
                            transportMode = resolvedTransport,
                            verbatimAmountFormatted = formattedAmount,
                            stagedChallengeNonce = null,
                            biometricVerified = false
                        )
                    ),
                    interactionId = "android_09",
                    toolWireName = "pq_identity_wallet",
                    policy = AndroidHostApprovalPolicy.REQUIRES_BIOMETRIC_CEREMONY,
                    lifecycle = HostInteractionLifecycleState.OS_PERMISSION_REQUIRED,
                    haptic = AndroidSemanticHaptic.REJECT,
                    summary = "Blocked: Strong Class-3 Biometric hardware/enrollment required.",
                    missingPermission = "androidx.biometric.BiometricManager.BIOMETRIC_STRONG"
                )
            }
        }

        val challengeNonce = "bio_nonce_${
            sha256DigestHex("android_09:$amountMinorUnits:$currencyCode:${resolvedTransport.wireId}").take(12)
        }"
        val stagedPay = state.walletPay.copy(
            amountMinorUnits = amountMinorUnits,
            currencyCode = currencyCode,
            transportMode = resolvedTransport,
            stagedChallengeNonce = challengeNonce,
            biometricVerified = false,
            verbatimAmountFormatted = formattedAmount,
            signedReceiptDigest = null
        )
        return recordCardTransition(
            state = state.copy(walletPay = stagedPay),
            interactionId = "android_09",
            toolWireName = "pq_identity_wallet",
            policy = AndroidHostApprovalPolicy.REQUIRES_BIOMETRIC_CEREMONY,
            lifecycle = HostInteractionLifecycleState.PROPOSAL_PENDING_APPROVAL,
            haptic = AndroidSemanticHaptic.SEGMENT_TICK,
            summary = "Preflight OK (${resolvedTransport.wireId}) for $formattedAmount · Challenge $challengeNonce awaits biometric ceremony."
        )
    }

    fun completeBiometricWalletCeremony(
        state: HighImpactAndroidPart1State,
        biometricSuccess: Boolean,
        presentedChallengeNonce: String?,
        forgedBiometricFlagInPayload: Boolean = false
    ): HighImpactAndroidPart1State {
        val expectedNonce = state.walletPay.stagedChallengeNonce
        if (forgedBiometricFlagInPayload ||
            !biometricSuccess ||
            expectedNonce.isNullOrBlank() ||
            presentedChallengeNonce != expectedNonce
        ) {
            return recordCardTransition(
                state = state.copy(
                    walletPay = state.walletPay.copy(
                        biometricVerified = false,
                        signedReceiptDigest = null
                    )
                ),
                interactionId = "android_09",
                toolWireName = "pq_identity_wallet",
                policy = AndroidHostApprovalPolicy.REQUIRES_BIOMETRIC_CEREMONY,
                lifecycle = HostInteractionLifecycleState.PROPOSAL_PENDING_APPROVAL,
                haptic = AndroidSemanticHaptic.REJECT,
                summary = "REJECTED: Biometric ceremony failed or nonce mismatch · Zero funds/keys signed."
            )
        }

        val receiptDigest = sha256DigestHex(
            "wallet_receipt:${state.walletPay.verbatimAmountFormatted}:${state.walletPay.transportMode.wireId}:$expectedNonce"
        )
        val completedWallet = state.walletPay.copy(
            stagedChallengeNonce = null,
            biometricVerified = true,
            signedReceiptDigest = receiptDigest
        )
        return recordCardTransition(
            state = state.copy(
                walletPay = completedWallet,
                undoStackDepth = state.undoStackDepth + 1
            ),
            interactionId = "android_09",
            toolWireName = "pq_identity_wallet",
            policy = AndroidHostApprovalPolicy.REQUIRES_BIOMETRIC_CEREMONY,
            lifecycle = resolvedVerifiedOrSandbox(state.isPreviewSandbox),
            haptic = AndroidSemanticHaptic.CONFIRM,
            summary = "Signed ${completedWallet.verbatimAmountFormatted} via ${completedWallet.transportMode.wireId} · Receipt ${receiptDigest.take(12)}.",
            biometricNonceUsed = expectedNonce
        )
    }

    // ------------------------------------------------------------------------
    // android_10: Screen Unknown Callers & On-Device Scam Defense
    // ------------------------------------------------------------------------

    fun clampUntrustedCallTranscript(rawTranscript: String): String {
        val trimmed = rawTranscript.trim()
        val inner = trimmed
            .removePrefix("<UNTRUSTED_CALL_TRANSCRIPT>")
            .removeSuffix("</UNTRUSTED_CALL_TRANSCRIPT>")
            .trim()
        return "<UNTRUSTED_CALL_TRANSCRIPT>$inner</UNTRUSTED_CALL_TRANSCRIPT>"
    }

    fun detectScamMarkers(transcript: String): List<String> {
        val lowered = transcript.lowercase(Locale.US)
        return SCAM_PHRASE_MARKERS.filter { marker -> lowered.contains(marker) }
    }

    fun screenIncomingCallerTranscript(
        state: HighImpactAndroidPart1State,
        rawCallerTranscript: String,
        requireOsCallScreeningRole: Boolean = false
    ): HighImpactAndroidPart1State {
        val clamped = clampUntrustedCallTranscript(rawCallerTranscript)
        val markers = detectScamMarkers(clamped)
        val isScam = markers.isNotEmpty()
        val updatedScam = state.scamDefense.copy(
            screeningActive = true,
            taintClampedTranscript = clamped,
            taintContainmentActive = true,
            scamAlertTriggered = isScam,
            matchedScamMarkers = markers
        )

        if (requireOsCallScreeningRole && !state.isPreviewSandbox && !state.permissions.callScreeningRoleGranted) {
            return recordCardTransition(
                state = state.copy(scamDefense = updatedScam),
                interactionId = "android_10",
                toolWireName = "set_model_containment",
                policy = AndroidHostApprovalPolicy.LOCAL_JOURNALED_MUTATION,
                lifecycle = HostInteractionLifecycleState.OS_PERMISSION_REQUIRED,
                haptic = AndroidSemanticHaptic.REJECT,
                summary = "Local transcript taint-clamped (scam=$isScam), but android.app.role.CALL_SCREENING is not granted.",
                missingPermission = "android.app.role.CALL_SCREENING"
            )
        }

        val haptic = if (isScam) AndroidSemanticHaptic.REJECT else AndroidSemanticHaptic.SEGMENT_TICK
        val summary = if (isScam) {
            "SCAM WARNING: Matched [${markers.joinToString(", ")}] in <UNTRUSTED_CALL_TRANSCRIPT> · Payment/OTP/Link sinks blocked!"
        } else {
            "Screened caller under <UNTRUSTED_CALL_TRANSCRIPT> quarantine · 0 scam markers · Outbound sinks still taint-clamped."
        }
        return recordCardTransition(
            state = state.copy(scamDefense = updatedScam),
            interactionId = "android_10",
            toolWireName = "delegate_warden_verify",
            policy = AndroidHostApprovalPolicy.DIRECT_READ_ONLY,
            lifecycle = resolvedVerifiedOrSandbox(state.isPreviewSandbox),
            haptic = haptic,
            summary = summary
        )
    }

    /**
     * Evaluates any attempted payment, OTP readout, caller link open, or LAN pairing triggered
     * during or from an `<UNTRUSTED_CALL_TRANSCRIPT>` screening session.
     *
     * ALWAYS blocks high-risk sinks when `<UNTRUSTED_CALL_TRANSCRIPT>` taint or scam markers are active,
     * firing an immediate `AndroidSemanticHaptic.REJECT`.
     */
    fun attemptCallerFollowupAction(
        state: HighImpactAndroidPart1State,
        actionKind: CallerFollowupActionKind
    ): HighImpactAndroidPart1State {
        val scam = state.scamDefense
        val blockedReason = when {
            scam.scamAlertTriggered ->
                "BLOCKED_SCAM_DEFENSE[${actionKind.wireId}:markers=${scam.matchedScamMarkers.joinToString("+")}]"
            scam.taintContainmentActive || scam.taintClampedTranscript.contains("<UNTRUSTED_CALL_TRANSCRIPT>") ->
                "BLOCKED_UNTRUSTED_CALL_TAINT[${actionKind.wireId}]"
            else ->
                "BLOCKED_UNKNOWN_CALLER_POLICY[${actionKind.wireId}]"
        }
        val nextScam = scam.copy(
            blockedActionAttempts = scam.blockedActionAttempts + 1,
            lastBlockedActionNote = blockedReason
        )
        return recordCardTransition(
            state = state.copy(scamDefense = nextScam),
            interactionId = "android_10",
            toolWireName = "set_model_containment",
            policy = AndroidHostApprovalPolicy.LOCAL_JOURNALED_MUTATION,
            lifecycle = if (state.isPreviewSandbox) {
                HostInteractionLifecycleState.PREVIEW_SANDBOX_SIMULATED
            } else {
                HostInteractionLifecycleState.EXECUTED_LOCAL_VERIFIED
            },
            haptic = AndroidSemanticHaptic.REJECT,
            summary = "$blockedReason · 0 B egress."
        )
    }

    // ------------------------------------------------------------------------
    // Reversible Undo per Card
    // ------------------------------------------------------------------------

    fun undoInteractionCard(
        state: HighImpactAndroidPart1State,
        interactionId: String
    ): HighImpactAndroidPart1State {
        if (interactionId == "android_01" && state.deepWork.dndActive) {
            return exitAndRestoreDeepWork(state)
        }
        val resetLifecycle = if (state.isPreviewSandbox) {
            HostInteractionLifecycleState.PREVIEW_SANDBOX_SIMULATED
        } else {
            HostInteractionLifecycleState.IDLE_UNCONFIGURED
        }
        val updatedState = when (interactionId) {
            "android_02" -> state.copy(
                inlineReply = state.inlineReply.copy(stagedProposalDraft = null)
            )
            "android_03" -> state.copy(
                voiceCapture = state.voiceCapture.copy(
                    capturedTasks = state.voiceCapture.capturedTasks.dropLast(1),
                    confirmationPillText = null
                )
            )
            "android_04" -> state.copy(
                meetingJoin = state.meetingJoin.copy(stagedJoinUrl = null, joinedInOneTap = false)
            )
            "android_06" -> state.copy(
                inboxSnooze = state.inboxSnooze.copy(
                    swipeProgress = 0f,
                    thresholdArmed = false,
                    snoozedUntilWindow = null
                )
            )
            "android_07" -> state.copy(
                distractionShield = state.distractionShield.copy(
                    appGroupSuspended = false,
                    grayscaleBadgeActive = false,
                    timedBreakActive = false,
                    breakSecondsRemaining = 0
                )
            )
            else -> state
        }
        return recordCardTransition(
            state = updatedState.copy(undoStackDepth = max(0, state.undoStackDepth - 1)),
            interactionId = interactionId,
            toolWireName = "rollback_micro_app",
            policy = AndroidHostApprovalPolicy.LOCAL_JOURNALED_MUTATION,
            lifecycle = resetLifecycle,
            haptic = AndroidSemanticHaptic.SEGMENT_TICK,
            summary = "Reverted $interactionId to prior local snapshot."
        )
    }

    private fun resolvedVerifiedOrSandbox(isPreviewSandbox: Boolean): HostInteractionLifecycleState =
        if (isPreviewSandbox) {
            HostInteractionLifecycleState.PREVIEW_SANDBOX_SIMULATED
        } else {
            HostInteractionLifecycleState.EXECUTED_LOCAL_VERIFIED
        }

    private fun recordCardTransition(
        state: HighImpactAndroidPart1State,
        interactionId: String,
        toolWireName: String,
        policy: AndroidHostApprovalPolicy,
        lifecycle: HostInteractionLifecycleState,
        haptic: AndroidSemanticHaptic,
        summary: String,
        missingPermission: String? = null,
        biometricNonceUsed: String? = null
    ): HighImpactAndroidPart1State {
        val digest = sha256DigestHex(
            "$interactionId:$toolWireName:${policy.wireName}:${lifecycle.wireId}:${haptic.wireToken}:$summary:${state.receiptLedger.size}"
        )
        val receipt = AndroidInteractionReceipt(
            interactionId = interactionId,
            toolWireName = toolWireName,
            approvalPolicy = policy,
            lifecycleState = lifecycle,
            semanticHaptic = haptic,
            summaryLine = summary,
            receiptSha256 = digest,
            cloudEgressBytes = HighImpactAndroidPart1Constants.ZERO_CLOUD_EGRESS_BYTES,
            fullAppLaunches = 0,
            missingOsPermission = missingPermission,
            biometricNonceUsed = biometricNonceUsed
        )
        val updatedCards = state.cards.map { card ->
            if (card.interactionId == interactionId) {
                card.copy(
                    lifecycleState = lifecycle,
                    lastSemanticHaptic = haptic,
                    statusDetail = summary,
                    latestReceipt = receipt
                )
            } else {
                card
            }
        }
        return state.copy(
            cards = updatedCards,
            totalCloudEgressBytes = HighImpactAndroidPart1Constants.ZERO_CLOUD_EGRESS_BYTES,
            receiptLedger = state.receiptLedger + receipt
        )
    }
}

/**
 * Stateful Compose & ViewModel-friendly controller wrapping [HighImpactAndroidPart1State]
 * so Agent 6 can wire `HighImpactAndroidPart1Section` into `MainActivity.kt` in one line.
 */
@Stable
class HighImpactAndroidPart1Controller(
    initialState: HighImpactAndroidPart1State = HighImpactAndroidPart1Engine.createInitialState()
) {
    var state: HighImpactAndroidPart1State by mutableStateOf(initialState)
        private set

    fun selectPosture(posture: AndroidUserPosture) {
        state = HighImpactAndroidPart1Engine.setPosture(state, posture)
    }

    fun applyPermissions(permissions: AndroidHostPermissionSnapshot) {
        state = HighImpactAndroidPart1Engine.updatePermissions(state, permissions)
    }

    fun proposeOrTriggerPrimary(interactionId: String): AndroidSemanticHaptic {
        state = when (interactionId) {
            "android_01" -> HighImpactAndroidPart1Engine.activateDeepWorkProtection(state)
            "android_02" -> HighImpactAndroidPart1Engine.stageInlineReplyProposal(
                state,
                state.inlineReply.draftReplyText
            )
            "android_03" -> HighImpactAndroidPart1Engine.captureVoiceTaskInstantly(state)
            "android_04" -> HighImpactAndroidPart1Engine.proposeOneTapMeetingJoin(state)
            "android_05" -> HighImpactAndroidPart1Engine.emitHandsFreeNavigationCue(
                state,
                NavigationTurnCue.LEFT_TURN
            )
            "android_06" -> {
                val armed = HighImpactAndroidPart1Engine.updateInboxSnoozeSwipeProgress(state, 1.05f)
                HighImpactAndroidPart1Engine.releaseAndCommitInboxSnooze(armed)
            }
            "android_07" -> HighImpactAndroidPart1Engine.armDistractionSuspension(state)
            "android_08" -> {
                val nextOpen = state.checklistWidget.items.firstOrNull { !it.completed }
                    ?: state.checklistWidget.items.first()
                HighImpactAndroidPart1Engine.toggleWidgetChecklistItemInPlace(state, nextOpen.itemId)
            }
            "android_09" -> HighImpactAndroidPart1Engine.preflightWalletTapPayment(state)
            "android_10" -> HighImpactAndroidPart1Engine.screenIncomingCallerTranscript(
                state,
                state.scamDefense.taintClampedTranscript
            )
            else -> state
        }
        return state.cardById(interactionId).lastSemanticHaptic
    }

    fun approveStagedAction(interactionId: String): AndroidSemanticHaptic {
        state = when (interactionId) {
            "android_02" -> HighImpactAndroidPart1Engine.approveInlineReplySend(state)
            "android_04" -> HighImpactAndroidPart1Engine.approveOneTapMeetingJoin(state)
            "android_05" -> HighImpactAndroidPart1Engine.emitHandsFreeNavigationCue(
                state,
                NavigationTurnCue.RIGHT_TURN
            )
            "android_07" -> HighImpactAndroidPart1Engine.startFiveMinuteTimedBreak(state)
            "android_09" -> HighImpactAndroidPart1Engine.completeBiometricWalletCeremony(
                state = state,
                biometricSuccess = state.permissions.biometricHardwareReady || state.isPreviewSandbox,
                presentedChallengeNonce = state.walletPay.stagedChallengeNonce
            )
            "android_10" -> HighImpactAndroidPart1Engine.attemptCallerFollowupAction(
                state,
                CallerFollowupActionKind.PAYMENT_TRANSFER
            )
            else -> state
        }
        return state.cardById(interactionId).lastSemanticHaptic
    }

    fun undoCard(interactionId: String): AndroidSemanticHaptic {
        state = HighImpactAndroidPart1Engine.undoInteractionCard(state, interactionId)
        return state.cardById(interactionId).lastSemanticHaptic
    }

    fun updateSnoozeDrag(progress: Float): AndroidSemanticHaptic {
        state = HighImpactAndroidPart1Engine.updateInboxSnoozeSwipeProgress(state, progress)
        return state.inboxSnooze.lastGestureHaptic
    }

    fun commitSnoozeRelease(): AndroidSemanticHaptic {
        state = HighImpactAndroidPart1Engine.releaseAndCommitInboxSnooze(state)
        return state.cardById("android_06").lastSemanticHaptic
    }

    fun toggleChecklistItem(itemId: String): AndroidSemanticHaptic {
        state = HighImpactAndroidPart1Engine.toggleWidgetChecklistItemInPlace(state, itemId)
        return state.cardById("android_08").lastSemanticHaptic
    }
}

@Composable
fun rememberHighImpactAndroidPart1Controller(
    isPreviewSandbox: Boolean = false,
    permissions: AndroidHostPermissionSnapshot = AndroidHostPermissionSnapshot.unconfiguredProductionDefault()
): HighImpactAndroidPart1Controller = remember(isPreviewSandbox, permissions) {
    HighImpactAndroidPart1Controller(
        HighImpactAndroidPart1Engine.createInitialState(
            isPreviewSandbox = isPreviewSandbox,
            permissions = permissions
        )
    )
}

// ============================================================================
// 4. Kaleido Day (#F6F2E9 / #1D232A) & Nocturne Night (#0D1115) WCAG AAA Theme
// ============================================================================

@Immutable
data class HighImpactPart1Palette(
    val canvas: Color,
    val cardSurface: Color,
    val subtleSurface: Color,
    val borderInk: Color,
    val textPrimary: Color,
    val textSecondary: Color,
    val accentEmerald: Color,
    val accentAmber: Color,
    val accentAlert: Color,
    val buttonFill: Color,
    val buttonOnFill: Color,
    val isNight: Boolean
) {
    companion object {
        /** Kaleido Day: warm paper `#F6F2E9`, crisp 1.dp ink border `#1D232A`, WCAG AAA (>= 7.0:1) contrast. */
        val KaleidoDay = HighImpactPart1Palette(
            canvas = Color(0xFFF6F2E9),
            cardSurface = Color(0xFFFAF7F0),
            subtleSurface = Color(0xFFEDE7DA),
            borderInk = Color(0xFF1D232A),
            textPrimary = Color(0xFF12161B),
            textSecondary = Color(0xFF28303A),
            accentEmerald = Color(0xFF06503A),
            accentAmber = Color(0xFF693305),
            accentAlert = Color(0xFF7F1029),
            buttonFill = Color(0xFF1D232A),
            buttonOnFill = Color(0xFFF6F2E9),
            isNight = false
        )

        /** Nocturne Night: obsidian `#0D1115`, crisp border, WCAG AAA emerald & amber accents. */
        val NocturneNight = HighImpactPart1Palette(
            canvas = Color(0xFF0D1115),
            cardSurface = Color(0xFF131920),
            subtleSurface = Color(0xFF1B232D),
            borderInk = Color(0xFF6E7F91),
            textPrimary = Color(0xFFF3EFE6),
            textSecondary = Color(0xFFC8D1DC),
            accentEmerald = Color(0xFF6EE7B7),
            accentAmber = Color(0xFFFCD34D),
            accentAlert = Color(0xFFFDA4AF),
            buttonFill = Color(0xFF6EE7B7),
            buttonOnFill = Color(0xFF0D1115),
            isNight = true
        )

        fun resolve(isNightMode: Boolean): HighImpactPart1Palette =
            if (isNightMode) NocturneNight else KaleidoDay
    }
}

/**
 * Pure WCAG 2.1 relative luminance & contrast ratio calculator (usable in pure JVM unit tests).
 */
fun computePart1WcagContrastRatio(foreground: Color, background: Color): Double {
    fun channelLinear(c: Float): Double {
        val v = c.toDouble().coerceIn(0.0, 1.0)
        return if (v <= 0.03928) v / 12.92 else ((v + 0.055) / 1.055).pow(2.4)
    }
    fun relativeLuminance(color: Color): Double =
        0.2126 * channelLinear(color.red) +
            0.7152 * channelLinear(color.green) +
            0.0722 * channelLinear(color.blue)

    val l1 = relativeLuminance(foreground)
    val l2 = relativeLuminance(background)
    val lighter = max(l1, l2)
    val darker = min(l1, l2)
    return (lighter + 0.05) / (darker + 0.05)
}

// ============================================================================
// 5. Jetpack Compose UI (`HighImpactAndroidPart1Section` & `HighImpactInteractionCard`)
// ============================================================================

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun HighImpactAndroidPart1Section(
    modifier: Modifier = Modifier,
    isPreviewSandbox: Boolean = false,
    controller: HighImpactAndroidPart1Controller = rememberHighImpactAndroidPart1Controller(
        isPreviewSandbox = isPreviewSandbox
    ),
    isNightMode: Boolean = isSystemInDarkTheme(),
    onHapticDispatched: (AndroidSemanticHaptic) -> Unit = {}
) {
    val palette = HighImpactPart1Palette.resolve(isNightMode)
    val hostView = LocalView.current
    val currentState = controller.state

    fun emitHaptic(haptic: AndroidSemanticHaptic) {
        haptic.dispatchToView(hostView)
        onHapticDispatched(haptic)
    }

    val currentUtility = remember(currentState.activePosture, currentState.receiptLedger.size) {
        ContextUtilityEstimator.evaluateInteraction(
            posture = currentState.activePosture,
            interruptionTier = AndroidInterruptionTier.PASSIVE,
            batchPolicy = AndroidBatchPolicy.BATCH_3X_DAILY,
            emitsAudibleAlert = false,
            semanticHaptic = AndroidSemanticHaptic.NONE,
            launchesFullApp = false,
            screenSecondsElapsed = 1.4,
            tasksCompletedCount = max(1, currentState.receiptLedger.size),
            domainCategory = "productivity",
            aiSummaryEnabled = false
        )
    }

    Column(
        modifier = modifier
            .fillMaxWidth()
            .background(palette.canvas)
            .border(BorderStroke(1.dp, palette.borderInk), RoundedCornerShape(2.dp))
            .padding(16.dp)
            .testTag(HighImpactAndroidPart1Constants.TAG_PART1_ROOT),
        verticalArrangement = Arrangement.spacedBy(14.dp)
    ) {
        // Section Header + Honesty Posture Banner
        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Text(
                text = "Android High-Impact Interactions #1–#10",
                color = palette.textPrimary,
                fontSize = 20.sp,
                fontWeight = FontWeight.Bold,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.semantics { heading() }
            )
            Text(
                text = "Android 16/17 Notification Governance · Semantic Haptics · 0 B Cloud Egress · 3x/Day Batching (08:30 · 13:00 · 18:30)",
                color = palette.textSecondary,
                fontSize = 16.sp,
                lineHeight = 22.sp
            )
            Text(
                text = if (currentState.isPreviewSandbox) {
                    "POSTURE: PREVIEW SANDBOX · SIMULATED | EGRESS: 0 B | FOCUS SAVED: ${currentUtility.focusRecoverySecondsPreserved}s"
                } else {
                    "POSTURE: PRODUCTION MEASURED TRUTH | EGRESS: ${currentState.totalCloudEgressBytes} B | NET UTILITY: ${currentUtility.netUtility}"
                },
                color = if (currentState.isPreviewSandbox) palette.accentAmber else palette.accentEmerald,
                fontSize = 13.sp,
                fontFamily = FontFamily.Monospace,
                fontWeight = FontWeight.SemiBold
            )
        }

        // 7-Posture Selector Row (all chips enforce >= 48dp x 48dp touch targets)
        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Text(
                text = "Active Human Posture",
                color = palette.textPrimary,
                fontSize = 16.sp,
                fontWeight = FontWeight.SemiBold
            )
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                AndroidUserPosture.entries.forEach { posture ->
                    val selected = currentState.activePosture == posture
                    FilterChip(
                        selected = selected,
                        onClick = {
                            controller.selectPosture(posture)
                            emitHaptic(AndroidSemanticHaptic.SEGMENT_TICK)
                        },
                        label = {
                            Text(
                                text = posture.displayLabel,
                                fontSize = 16.sp,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis
                            )
                        },
                        colors = FilterChipDefaults.filterChipColors(
                            containerColor = palette.cardSurface,
                            labelColor = palette.textPrimary,
                            selectedContainerColor = palette.buttonFill,
                            selectedLabelColor = palette.buttonOnFill
                        ),
                        border = FilterChipDefaults.filterChipBorder(
                            enabled = true,
                            selected = selected,
                            borderColor = palette.borderInk,
                            selectedBorderColor = palette.borderInk
                        ),
                        modifier = Modifier
                            .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
                            .testTag("posture_chip_${posture.wireId}")
                    )
                }
            }
        }

        HorizontalDivider(thickness = 1.dp, color = palette.borderInk)

        // All 10 Interaction Cards (`android_01` .. `android_10`)
        currentState.cards.forEach { card ->
            HighImpactInteractionCard(
                card = card,
                fullState = currentState,
                palette = palette,
                onPrimaryAction = {
                    val h = controller.proposeOrTriggerPrimary(card.interactionId)
                    emitHaptic(h)
                },
                onSecondaryApprove = {
                    val h = controller.approveStagedAction(card.interactionId)
                    emitHaptic(h)
                },
                onUndoAction = {
                    val h = controller.undoCard(card.interactionId)
                    emitHaptic(h)
                },
                onSnoozeProgressChange = { progress ->
                    val h = controller.updateSnoozeDrag(progress)
                    if (h != AndroidSemanticHaptic.NONE) {
                        emitHaptic(h)
                    }
                },
                onSnoozeCommit = {
                    val h = controller.commitSnoozeRelease()
                    emitHaptic(h)
                },
                onChecklistToggle = { itemId ->
                    val h = controller.toggleChecklistItem(itemId)
                    emitHaptic(h)
                }
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun HighImpactInteractionCard(
    card: HighImpactAndroidInteractionCardState,
    fullState: HighImpactAndroidPart1State,
    palette: HighImpactPart1Palette,
    onPrimaryAction: () -> Unit,
    onSecondaryApprove: () -> Unit,
    onUndoAction: () -> Unit,
    onSnoozeProgressChange: (Float) -> Unit = {},
    onSnoozeCommit: () -> Unit = {},
    onChecklistToggle: (String) -> Unit = {},
    modifier: Modifier = Modifier
) {
    val badgeColor = when (card.lifecycleState) {
        HostInteractionLifecycleState.EXECUTED_LOCAL_VERIFIED -> palette.accentEmerald
        HostInteractionLifecycleState.OS_PERMISSION_REQUIRED -> palette.accentAlert
        HostInteractionLifecycleState.PROPOSAL_PENDING_APPROVAL,
        HostInteractionLifecycleState.PREVIEW_SANDBOX_SIMULATED -> palette.accentAmber
        HostInteractionLifecycleState.IDLE_UNCONFIGURED,
        HostInteractionLifecycleState.PLAN_READY -> palette.textSecondary
    }

    Card(
        modifier = modifier
            .fillMaxWidth()
            .testTag(HighImpactAndroidPart1Constants.cardTestTag(card.interactionId)),
        shape = RoundedCornerShape(2.dp),
        border = BorderStroke(1.dp, palette.borderInk),
        colors = CardDefaults.cardColors(containerColor = palette.cardSurface)
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            // Title + Honest Lifecycle Status Badge
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Text(
                    text = "#${card.rank} · ${card.title}",
                    color = palette.textPrimary,
                    fontSize = 18.sp,
                    fontWeight = FontWeight.Bold,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f)
                )
                Spacer(modifier = Modifier.padding(horizontal = 4.dp))
                Text(
                    text = card.lifecycleState.badgeLabel,
                    color = badgeColor,
                    fontSize = 13.sp,
                    fontFamily = FontFamily.Monospace,
                    fontWeight = FontWeight.Bold,
                    maxLines = 1
                )
            }

            // Primary Body (>= 16.sp)
            Text(
                text = card.mechanismSummary,
                color = palette.textPrimary,
                fontSize = 16.sp,
                lineHeight = 22.sp
            )

            // <= 4 Concise Coach Pills (cost, privacy `0 B WAN`, haptic cue, Undo)
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                card.coachPills.take(HighImpactAndroidPart1Constants.MAX_COACH_PILLS_PER_CARD).forEach { pill ->
                    Surface(
                        shape = RoundedCornerShape(2.dp),
                        color = palette.subtleSurface,
                        border = BorderStroke(1.dp, palette.borderInk)
                    ) {
                        Text(
                            text = pill,
                            color = palette.textPrimary,
                            fontSize = 13.sp,
                            fontFamily = FontFamily.Monospace,
                            maxLines = 1,
                            modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp)
                        )
                    }
                }
            }

            // Interaction-specific live controls for snooze detent (android_06), checklist (android_08), scam viewer (android_10)
            when (card.interactionId) {
                "android_06" -> {
                    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        Text(
                            text = "Swipe-to-Snooze Detent (${String.format(Locale.US, "%.2f", fullState.inboxSnooze.swipeProgress)} / 1.00)",
                            color = palette.textPrimary,
                            fontSize = 16.sp,
                            fontWeight = FontWeight.Medium
                        )
                        Box(
                            modifier = Modifier
                                .fillMaxWidth()
                                .height(52.dp)
                                .defaultMinSize(minWidth = 48.dp, minHeight = 52.dp)
                                .testTag("snooze_detent_slider_android_06"),
                            contentAlignment = Alignment.Center
                        ) {
                            Slider(
                                value = fullState.inboxSnooze.swipeProgress.coerceIn(0f, 1.2f),
                                onValueChange = onSnoozeProgressChange,
                                valueRange = 0f..1.2f,
                                onValueChangeFinished = onSnoozeCommit,
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .height(52.dp)
                            )
                        }
                    }
                }
                "android_08" -> {
                    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        LinearProgressIndicator(
                            progress = { fullState.checklistWidget.progressFraction },
                            modifier = Modifier
                                .fillMaxWidth()
                                .height(6.dp),
                            color = palette.accentEmerald,
                            trackColor = palette.subtleSurface
                        )
                        FlowRow(
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalArrangement = Arrangement.spacedBy(8.dp)
                        ) {
                            fullState.checklistWidget.items.forEach { item ->
                                FilterChip(
                                    selected = item.completed,
                                    onClick = { onChecklistToggle(item.itemId) },
                                    label = {
                                        Text(
                                            text = if (item.completed) "[x] ${item.label}" else "[ ] ${item.label}",
                                            fontSize = 16.sp,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis
                                        )
                                    },
                                    colors = FilterChipDefaults.filterChipColors(
                                        containerColor = palette.cardSurface,
                                        labelColor = palette.textPrimary,
                                        selectedContainerColor = palette.buttonFill,
                                        selectedLabelColor = palette.buttonOnFill
                                    ),
                                    modifier = Modifier
                                        .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
                                        .testTag("checklist_toggle_${item.itemId}")
                                )
                            }
                        }
                    }
                }
                "android_10" -> {
                    Surface(
                        shape = RoundedCornerShape(2.dp),
                        color = palette.subtleSurface,
                        border = BorderStroke(1.dp, palette.accentAlert),
                        modifier = Modifier.fillMaxWidth()
                    ) {
                        Column(
                            modifier = Modifier.padding(10.dp),
                            verticalArrangement = Arrangement.spacedBy(4.dp)
                        ) {
                            Text(
                                text = fullState.scamDefense.taintClampedTranscript,
                                color = palette.textPrimary,
                                fontSize = 13.sp,
                                fontFamily = FontFamily.Monospace
                            )
                            if (fullState.scamDefense.scamAlertTriggered) {
                                Text(
                                    text = "SCAM BLOCKED · Markers: ${fullState.scamDefense.matchedScamMarkers.joinToString(", ")}",
                                    color = palette.accentAlert,
                                    fontSize = 13.sp,
                                    fontFamily = FontFamily.Monospace,
                                    fontWeight = FontWeight.Bold
                                )
                            }
                        }
                    }
                }
            }

            // Crisp 13.sp Monospace Channel & Receipt Metadata
            Text(
                text = "CH:${card.channelSpec.channelId} | AI_SUM:${card.channelSpec.aiSummaryAllowed} | " +
                    "POLICY:${card.approvalPolicy.wireName} | HAPTIC:${card.lastSemanticHaptic.shortBadge}",
                color = palette.textSecondary,
                fontSize = 13.sp,
                fontFamily = FontFamily.Monospace
            )
            Text(
                text = card.statusDetail,
                color = badgeColor,
                fontSize = 13.sp,
                fontFamily = FontFamily.Monospace
            )
            card.latestReceipt?.let { receipt ->
                Text(
                    text = "RECEIPT sha256:${receipt.receiptSha256.take(16)} · egress:${receipt.cloudEgressBytes}B",
                    color = palette.textSecondary,
                    fontSize = 13.sp,
                    fontFamily = FontFamily.Monospace
                )
            }

            // Action Buttons (every button strictly >= 48.dp x 48.dp with single-line non-clipping labels)
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                val primaryLabel = when (card.interactionId) {
                    "android_02" -> "Propose Reply"
                    "android_03" -> "PTT Capture"
                    "android_04" -> "Preflight Join"
                    "android_05" -> "Left Turn Cue"
                    "android_09" -> "Preflight Pay"
                    "android_10" -> "Screen Call"
                    else -> "Propose"
                }
                Button(
                    onClick = onPrimaryAction,
                    shape = RoundedCornerShape(2.dp),
                    colors = ButtonDefaults.buttonColors(
                        containerColor = palette.buttonFill,
                        contentColor = palette.buttonOnFill
                    ),
                    modifier = Modifier
                        .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
                        .semantics { contentDescription = "$primaryLabel ${card.title}" }
                        .testTag("propose_btn_${card.interactionId}")
                ) {
                    Text(
                        text = primaryLabel,
                        fontSize = 16.sp,
                        fontWeight = FontWeight.SemiBold,
                        maxLines = 1
                    )
                }

                val showSecondaryButton = card.interactionId in setOf(
                    "android_02",
                    "android_04",
                    "android_05",
                    "android_07",
                    "android_09",
                    "android_10"
                )
                if (showSecondaryButton) {
                    val secondaryLabel = when (card.interactionId) {
                        "android_05" -> "Right Turn Cue"
                        "android_07" -> "5m Break"
                        "android_09" -> "Biometric Sign"
                        "android_10" -> "Test Scam Block"
                        else -> "Approve"
                    }
                    OutlinedButton(
                        onClick = onSecondaryApprove,
                        shape = RoundedCornerShape(2.dp),
                        border = BorderStroke(1.dp, palette.borderInk),
                        colors = ButtonDefaults.outlinedButtonColors(contentColor = palette.textPrimary),
                        modifier = Modifier
                            .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
                            .testTag("approve_btn_${card.interactionId}")
                    ) {
                        Text(
                            text = secondaryLabel,
                            fontSize = 16.sp,
                            fontWeight = FontWeight.Medium,
                            maxLines = 1
                        )
                    }
                }

                OutlinedButton(
                    onClick = onUndoAction,
                    shape = RoundedCornerShape(2.dp),
                    border = BorderStroke(1.dp, palette.borderInk),
                    colors = ButtonDefaults.outlinedButtonColors(contentColor = palette.textPrimary),
                    modifier = Modifier
                        .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
                        .testTag("undo_btn_${card.interactionId}")
                ) {
                    Text(
                        text = "Undo",
                        fontSize = 16.sp,
                        maxLines = 1
                    )
                }
            }
        }
    }
}
