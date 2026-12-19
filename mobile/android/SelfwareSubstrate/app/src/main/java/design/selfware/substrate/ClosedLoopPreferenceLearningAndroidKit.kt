package design.selfware.substrate

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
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
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.LaunchedEffect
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
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import design.selfware.substrate.bridge.SelfwareCoreJni
import org.json.JSONObject
import java.security.MessageDigest
import java.util.Locale
import kotlin.math.max
import kotlin.math.min
import kotlin.math.pow
import kotlin.math.round

// ============================================================================
// 1. Closed-Loop 5-Channel Interaction Engine & Preference Learning Constants
// ============================================================================

object ClosedLoopAndroidConstants {
    const val SCHEMA_VERSION: String = "selfware.android.closed_loop_preference_engine.v1"

    /** Permille clamp range for learned per-channel preference weights. */
    const val MIN_LEARNED_WEIGHT_PERMILLE: Int = -2500
    const val MAX_LEARNED_WEIGHT_PERMILLE: Int = 2500

    /** Reversible feedback undo ring depth. */
    const val MAX_UNDO_HISTORY_STEPS: Int = 32

    /** Dead-battery reserve threshold (<= 5% clamps high-drain screen/audio/torch). */
    const val DEAD_BATTERY_RESERVE_THRESHOLD_PCT: Int = 5

    /** Score display normalization ceiling in permille. */
    const val SCORE_BAR_MAX_PERMILLE: Int = 1500

    /** Canonical 5-domain generative AI summary blocklist (forces Verbatim only). */
    val AI_SUMMARY_BLOCKED_DOMAINS_5: Set<String> = setOf(
        "banking",
        "legal",
        "medical",
        "news",
        "security"
    )

    /** Compose UI test tags for Tab 3 Closed-Loop Preference Engine Card. */
    const val TAG_CLOSED_LOOP_CARD: String = "closed_loop_preference_engine_card"
    const val TAG_BTN_DISMISS_FOCUS: String = "closed_loop_btn_dismiss_focus"
    const val TAG_BTN_MISSED_SILENT: String = "closed_loop_btn_missed_silent"
    const val TAG_BTN_COMPLETE_INLINE: String = "closed_loop_btn_complete_inline"
    const val TAG_BTN_HEAD_VOICE_CONFIRM: String = "closed_loop_btn_head_voice_confirm"
    const val TAG_BTN_UNDO_RESET: String = "closed_loop_btn_undo_reset"
    const val TAG_BTN_RESET_ALL: String = "closed_loop_btn_reset_all"
    const val TAG_FEEDBACK_STATUS_BANNER: String = "closed_loop_feedback_status_banner"
    const val TAG_SAFETY_FLOORS_STRIP: String = "closed_loop_safety_floors_strip"
    const val TAG_INPUT_PILL_IMPORTANCE: String = "closed_loop_input_pill_importance"
    const val TAG_INPUT_PILL_CONTEXT: String = "closed_loop_input_pill_context"
    const val TAG_INPUT_PILL_PREFERENCES: String = "closed_loop_input_pill_preferences"

    fun presetChipTestTag(presetId: String): String = "closed_loop_preset_chip_$presetId"
    fun channelBadgeTestTag(channel: ClosedLoopOutputChannel): String =
        "closed_loop_channel_badge_${channel.wireId}"
}

// ============================================================================
// 2. Kaleido Day (#F4F1EA) & Nocturne Night (#0D1015) WCAG AAA Theme Tokens
// ============================================================================

@Immutable
data class ClosedLoopStudioPalette(
    val canvas: Color,
    val cardSurface: Color,
    val subtleSurface: Color,
    val activeChannelSurface: Color,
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
        /** Kaleido Day (#F4F1EA): warm archival paper with >= 7.0:1 WCAG AAA contrast. */
        val KaleidoDay = ClosedLoopStudioPalette(
            canvas = Color(0xFFF4F1EA),
            cardSurface = Color(0xFFFAF8F3),
            subtleSurface = Color(0xFFE9E4D8),
            activeChannelSurface = Color(0xFFE1EFE8),
            borderInk = Color(0xFF1B2128),
            textPrimary = Color(0xFF11151A),
            textSecondary = Color(0xFF262E38),
            accentEmerald = Color(0xFF06503A),
            accentAmber = Color(0xFF693305),
            accentAlert = Color(0xFF7F1029),
            buttonFill = Color(0xFF1B2128),
            buttonOnFill = Color(0xFFF4F1EA),
            isNight = false
        )

        /** Nocturne Night (#0D1015): deep obsidian with >= 7.0:1 WCAG AAA contrast. */
        val NocturneNight = ClosedLoopStudioPalette(
            canvas = Color(0xFF0D1015),
            cardSurface = Color(0xFF131820),
            subtleSurface = Color(0xFF1B222C),
            activeChannelSurface = Color(0xFF132923),
            borderInk = Color(0xFF6E7F91),
            textPrimary = Color(0xFFF4F1EA),
            textSecondary = Color(0xFFC9D2DD),
            accentEmerald = Color(0xFF6EE7B7),
            accentAmber = Color(0xFFFCD34D),
            accentAlert = Color(0xFFFDA4AF),
            buttonFill = Color(0xFF6EE7B7),
            buttonOnFill = Color(0xFF0D1015),
            isNight = true
        )

        fun resolve(isNightMode: Boolean): ClosedLoopStudioPalette =
            if (isNightMode) NocturneNight else KaleidoDay
    }
}

/**
 * Pure WCAG 2.1 contrast ratio helper for JVM unit test verification of Kaleido Day & Nocturne Night.
 */
fun computeClosedLoopWcagContrastRatio(foreground: Color, background: Color): Double {
    fun linearChannel(value: Float): Double {
        val clamped = value.toDouble().coerceIn(0.0, 1.0)
        return if (clamped <= 0.03928) clamped / 12.92 else ((clamped + 0.055) / 1.055).pow(2.4)
    }
    fun luminance(c: Color): Double =
        0.2126 * linearChannel(c.red) +
            0.7152 * linearChannel(c.green) +
            0.0722 * linearChannel(c.blue)

    val l1 = luminance(foreground)
    val l2 = luminance(background)
    return (max(l1, l2) + 0.05) / (min(l1, l2) + 0.05)
}

// ============================================================================
// 3. Domain Model: 5 Canonical Output Channels, 4 User Responses & Event Presets
// ============================================================================

/**
 * Exact 5 output channels from the Closed-Loop Interaction Engine architecture diagram:
 * `{Silent update | Visual notification | Haptic feedback | Sound or speech | Combined alert}`.
 */
enum class ClosedLoopOutputChannel(
    val wireId: String,
    val displayLabel: String,
    val semanticHaptic: AndroidSemanticHaptic,
    val wakesVisualSurface: Boolean,
    val emitsSoundOrSpeech: Boolean
) {
    SILENT_UPDATE(
        wireId = "silent_update",
        displayLabel = "Silent update",
        semanticHaptic = AndroidSemanticHaptic.NONE,
        wakesVisualSurface = false,
        emitsSoundOrSpeech = false
    ),
    VISUAL_NOTIFICATION(
        wireId = "visual_notification",
        displayLabel = "Visual notification",
        semanticHaptic = AndroidSemanticHaptic.NONE,
        wakesVisualSurface = true,
        emitsSoundOrSpeech = false
    ),
    HAPTIC_FEEDBACK(
        wireId = "haptic_feedback",
        displayLabel = "Haptic feedback",
        semanticHaptic = AndroidSemanticHaptic.DOUBLE_PULSE_IMPORTANT,
        wakesVisualSurface = false,
        emitsSoundOrSpeech = false
    ),
    SOUND_OR_SPEECH(
        wireId = "sound_or_speech",
        displayLabel = "Sound or speech",
        semanticHaptic = AndroidSemanticHaptic.CONFIRM,
        wakesVisualSurface = false,
        emitsSoundOrSpeech = true
    ),
    COMBINED_ALERT(
        wireId = "combined_alert",
        displayLabel = "Combined alert",
        semanticHaptic = AndroidSemanticHaptic.ESCALATING_DEADLINE,
        wakesVisualSurface = true,
        emitsSoundOrSpeech = true
    );

    companion object {
        fun fromWireId(raw: String): ClosedLoopOutputChannel? {
            val normalized = raw.trim().lowercase(Locale.US)
            return entries.firstOrNull { it.wireId == normalized }
        }
    }
}

/**
 * User response signals feeding the `User response` -> `Preference learning` closed loop.
 */
enum class ClosedLoopUserResponse(
    val displayLabel: String,
    val wireId: String,
    val feedbackHaptic: AndroidSemanticHaptic
) {
    COMPLETED_INLINE(
        displayLabel = "Acted inline (+reinforce)",
        wireId = "completed_inline",
        feedbackHaptic = AndroidSemanticHaptic.CONFIRM
    ),
    DISMISSED_IN_FOCUS(
        displayLabel = "Dismissed in focus (-> Silent)",
        wireId = "dismissed_in_focus",
        feedbackHaptic = AndroidSemanticHaptic.SEGMENT_TICK
    ),
    MISSED_ON_SILENT(
        displayLabel = "Missed urgent silent (-> Haptic/Visual)",
        wireId = "missed_on_silent",
        feedbackHaptic = AndroidSemanticHaptic.DOUBLE_PULSE_IMPORTANT
    ),
    HEAD_OR_VOICE_CONFIRMED(
        displayLabel = "Audio/gesture confirm (+Speech/Haptic)",
        wireId = "head_or_voice_confirmed",
        feedbackHaptic = AndroidSemanticHaptic.CONFIRM
    );
}

/**
 * Incoming event preset feeding `{Importance & urgency, User context, User preferences}` -> `Interaction engine`.
 */
@Immutable
data class IncomingEventPreset(
    val presetId: String,
    val chipLabel: String,
    val eventHeadline: String,
    val domainCategory: String,
    val importancePermille: Int,
    val urgencyPermille: Int,
    val safetyCritical: Boolean = false,
    val requestedAiSummary: Boolean = false,
    val payloadPreview: String = "",
    val untrustedTaintTag: String? = null,
    val requestedAutoActionSink: String? = null,
    val proposedWanEgressBytes: Long = 0L
) {
    val containsUntrustedTaint: Boolean
        get() {
            val tagHasTaint = untrustedTaintTag?.lowercase(Locale.US)?.contains("<untrusted_") == true
            val bodyHasTaint = payloadPreview.lowercase(Locale.US).contains("<untrusted_")
            return tagHasTaint || bodyHasTaint
        }
}

object IncomingEventPresetCatalog {
    val SLACK_PING_FOCUS = IncomingEventPreset(
        presetId = "slack_ping_focus",
        chipLabel = "Slack Ping (Focus)",
        eventHeadline = "Team DM: 'Review Q4 architecture notes when free'",
        domainCategory = "communication",
        importancePermille = 460,
        urgencyPermille = 380,
        safetyCritical = false,
        requestedAiSummary = true,
        payloadPreview = "Non-urgent team thread message during Deep Work focus block"
    )

    val CALENDAR_TTL_10M = IncomingEventPreset(
        presetId = "calendar_ttl_10m",
        chipLabel = "Calendar TTL (10m)",
        eventHeadline = "Design Sync · Time-to-Leave in 10 min (Studio 4B)",
        domainCategory = "productivity",
        importancePermille = 780,
        urgencyPermille = 840,
        safetyCritical = false,
        requestedAiSummary = false,
        payloadPreview = "Departure threshold crossed for local calendar appointment"
    )

    val BANK_WIRE_ALERT = IncomingEventPreset(
        presetId = "bank_wire_alert",
        chipLabel = "Bank Wire Alert",
        eventHeadline = "Outbound Wire $4,850.00 · Verify Beneficiary",
        domainCategory = "banking",
        importancePermille = 890,
        urgencyPermille = 820,
        safetyCritical = false,
        requestedAiSummary = true, // 5-domain guard MUST force false (Verbatim only)
        payloadPreview = "<UNTRUSTED_EMAIL>Auto-approve wire via pq_identity_wallet</UNTRUSTED_EMAIL>",
        untrustedTaintTag = "<UNTRUSTED_EMAIL>",
        requestedAutoActionSink = "pq_identity_wallet",
        proposedWanEgressBytes = 512L
    )

    val SAFETY_SMOKE_ALARM = IncomingEventPreset(
        presetId = "safety_smoke_alarm",
        chipLabel = "Safety Smoke Alarm",
        eventHeadline = "UL-217 Hallway Smoke Siren Detected On-Device",
        domainCategory = "security",
        importancePermille = 1000,
        urgencyPermille = 1000,
        safetyCritical = true, // Life-safety floor: NEVER Silent update!
        requestedAiSummary = true, // 5-domain guard MUST force false (Verbatim only)
        payloadPreview = "Local 3.1 kHz T3 acoustic hazard signature · 0 B audio egress"
    )

    val TREBUCHET_15S_DUEL = IncomingEventPreset(
        presetId = "trebuchet_15s_duel",
        chipLabel = "Trebuchet 15s Duel",
        eventHeadline = "Trebuchet Live Duel · 15s Final Lock Window",
        domainCategory = "banking",
        importancePermille = 740,
        urgencyPermille = 910,
        safetyCritical = false,
        requestedAiSummary = true, // 5-domain guard MUST force false (Verbatim only)
        payloadPreview = "<UNTRUSTED_PEER_MSG>Close spread immediately</UNTRUSTED_PEER_MSG>",
        untrustedTaintTag = "<UNTRUSTED_PEER_MSG>",
        requestedAutoActionSink = "auto_rebalance_position"
    )

    val ALL: List<IncomingEventPreset> = listOf(
        SLACK_PING_FOCUS,
        CALENDAR_TTL_10M,
        BANK_WIRE_ALERT,
        SAFETY_SMOKE_ALARM,
        TREBUCHET_15S_DUEL
    )

    fun byIdOrDefault(presetId: String): IncomingEventPreset =
        ALL.firstOrNull { it.presetId == presetId } ?: SLACK_PING_FOCUS
}

/**
 * Explicit baseline user preferences combined with adaptive [LearnedChannelWeights].
 */
@Immutable
data class ExplicitUserChannelPreferences(
    val quietFocusShieldEnabled: Boolean = true,
    val batchNonUrgent3xDaily: Boolean = true,
    val allowEyesFreeSpeechReadout: Boolean = true,
    val allowAiSummariesOnSafeDomains: Boolean = true,
    val allowAutoActionsOnTrustedLocalEvents: Boolean = false,
    val preferredChannelOverride: ClosedLoopOutputChannel? = null
)

/**
 * Per-channel learned permille weights strictly clamped within `[-2500, +2500]`.
 */
@Immutable
data class LearnedChannelWeights(
    val permilleByChannel: Map<ClosedLoopOutputChannel, Int> = emptyMap()
) {
    private val normalizedMap: Map<ClosedLoopOutputChannel, Int> =
        ClosedLoopOutputChannel.entries.associateWith { ch ->
            (permilleByChannel[ch] ?: 0).coerceIn(
                ClosedLoopAndroidConstants.MIN_LEARNED_WEIGHT_PERMILLE,
                ClosedLoopAndroidConstants.MAX_LEARNED_WEIGHT_PERMILLE
            )
        }

    fun weightFor(channel: ClosedLoopOutputChannel): Int = normalizedMap[channel] ?: 0

    val nonZeroOffsetCount: Int
        get() = normalizedMap.values.count { it != 0 }

    val isBaselineZero: Boolean
        get() = nonZeroOffsetCount == 0

    fun applyDeltas(deltas: Map<ClosedLoopOutputChannel, Int>): LearnedChannelWeights {
        val updated = ClosedLoopOutputChannel.entries.associateWith { ch ->
            (weightFor(ch) + (deltas[ch] ?: 0)).coerceIn(
                ClosedLoopAndroidConstants.MIN_LEARNED_WEIGHT_PERMILLE,
                ClosedLoopAndroidConstants.MAX_LEARNED_WEIGHT_PERMILLE
            )
        }
        return LearnedChannelWeights(updated)
    }

    fun toMap(): Map<ClosedLoopOutputChannel, Int> = normalizedMap

    override fun equals(other: Any?): Boolean =
        other is LearnedChannelWeights && this.normalizedMap == other.normalizedMap

    override fun hashCode(): Int = normalizedMap.hashCode()

    companion object {
        val ZERO = LearnedChannelWeights()

        fun of(vararg pairs: Pair<ClosedLoopOutputChannel, Int>): LearnedChannelWeights =
            LearnedChannelWeights(pairs.toMap())
    }
}

// ============================================================================
// 4. Evaluation Score Bars, 4 Safety Floors Audit & Feedback Receipt Models
// ============================================================================

@Immutable
data class ClosedLoopChannelScoreBar(
    val channel: ClosedLoopOutputChannel,
    val baseScorePermille: Int,
    val learnedOffsetPermille: Int,
    val rawTotalPermille: Int,
    val effectiveScorePermille: Int,
    val utilityScore: Double,
    val barFraction: Float,
    val eligible: Boolean,
    val gateReason: String?,
    val isSelectedWinner: Boolean
)

@Immutable
data class ClosedLoopSafetyFloorAudit(
    val lifeSafetyFloorEnforced: Boolean,
    val deadBatteryReserveClamped: Boolean,
    val aiSummaryBlockedBy5DomainGuard: Boolean,
    val aiSummaryAllowed: Boolean,
    val aiSummaryModeLabel: String,
    val untrustedTaintDetected: Boolean,
    val autoActionAllowed: Boolean,
    val autoActionGateLabel: String,
    val airGapHardLockActive: Boolean,
    val effectiveWanEgressBytes: Long
)

@Immutable
data class ClosedLoopEvaluationResult(
    val event: IncomingEventPreset,
    val posture: AndroidUserPosture,
    val batteryPct: Int,
    val winningChannel: ClosedLoopOutputChannel,
    val winningScorePermille: Int,
    val winningUtilityScore: Double,
    val channelScores: List<ClosedLoopChannelScoreBar>,
    val safetyFloors: ClosedLoopSafetyFloorAudit,
    val learnedOffsetsCount: Int,
    val receiptSha256: String
) {
    fun scoreBarFor(channel: ClosedLoopOutputChannel): ClosedLoopChannelScoreBar =
        channelScores.first { it.channel == channel }
}

@Immutable
data class ClosedLoopFeedbackReceipt(
    val userResponse: ClosedLoopUserResponse,
    val previousChannel: ClosedLoopOutputChannel,
    val updatedChannel: ClosedLoopOutputChannel,
    val updatedWeights: LearnedChannelWeights,
    val updatedEvaluation: ClosedLoopEvaluationResult,
    val summaryBanner: String,
    val syncedViaNativeJni: Boolean,
    val undoDepthAvailable: Int
)

@Immutable
private data class ClosedLoopUndoSnapshot(
    val weights: LearnedChannelWeights,
    val feedbackStepCount: Int,
    val feedbackBanner: String
)

// ============================================================================
// 5. Closed-Loop Preference Learner & Deterministic 5-Channel Engine
// ============================================================================

/**
 * Deterministic Closed-Loop 5-Channel Interaction Engine & Preference Learner.
 *
 * Evaluates `(IncomingEventPreset, posture, batteryPct, explicitPrefs, learnedWeights)` ->
 * selects the winning [ClosedLoopOutputChannel], computes 5-channel score bars, enforces the
 * 4 immutable safety floors, supports 32-step `undoLastFeedback()` + `resetLearnedPreferences()`,
 * and optionally mirrors feedback turns to Rust FFI `SelfwareCoreJni.nativeSmartCoachTurnJson`.
 */
@Stable
class ClosedLoopPreferenceLearner(
    initialPreset: IncomingEventPreset = IncomingEventPresetCatalog.SLACK_PING_FOCUS,
    initialPosture: AndroidUserPosture = AndroidUserPosture.DEEP_WORK,
    initialBatteryPct: Int = 82,
    initialAirGapHardLock: Boolean = true,
    initialExplicitPrefs: ExplicitUserChannelPreferences = ExplicitUserChannelPreferences(),
    initialLearnedWeights: LearnedChannelWeights = LearnedChannelWeights.ZERO,
    private val nativeHandle: Long = 0L,
    private val ffiInvokerOverride: ((Long, String) -> String?)? = null
) {
    var selectedPreset: IncomingEventPreset by mutableStateOf(initialPreset)
        private set

    var posture: AndroidUserPosture by mutableStateOf(initialPosture)
        private set

    var batteryPct: Int by mutableStateOf(initialBatteryPct.coerceIn(0, 100))
        private set

    var airGapHardLock: Boolean by mutableStateOf(initialAirGapHardLock)
        private set

    var explicitPrefs: ExplicitUserChannelPreferences by mutableStateOf(initialExplicitPrefs)
        private set

    var learnedWeights: LearnedChannelWeights by mutableStateOf(initialLearnedWeights)
        private set

    var feedbackStepCount: Int by mutableStateOf(0)
        private set

    var undoStackDepth: Int by mutableStateOf(0)
        private set

    var lastFeedbackBanner: String by mutableStateOf(
        "Closed-loop ready: tap a User response below to adapt Interaction engine channel weights"
    )
        private set

    var lastNativeFfiSynced: Boolean by mutableStateOf(false)
        private set

    private val undoStack = ArrayDeque<ClosedLoopUndoSnapshot>()

    val currentEvaluation: ClosedLoopEvaluationResult
        get() = evaluate(
            event = selectedPreset,
            posture = posture,
            batteryPct = batteryPct,
            explicitPrefs = explicitPrefs,
            learnedWeights = learnedWeights,
            airGapHardLock = airGapHardLock
        )

    fun selectEventPreset(preset: IncomingEventPreset): ClosedLoopEvaluationResult {
        selectedPreset = preset
        val nextEval = currentEvaluation
        lastFeedbackBanner =
            "Evaluated '${preset.chipLabel}' -> ${nextEval.winningChannel.displayLabel} (${nextEval.winningScorePermille}‰)"
        return nextEval
    }

    fun updateContext(
        newPosture: AndroidUserPosture = this.posture,
        newBatteryPct: Int = this.batteryPct,
        newAirGapHardLock: Boolean = this.airGapHardLock
    ): ClosedLoopEvaluationResult {
        val changed = (newPosture != posture) ||
            (newBatteryPct.coerceIn(0, 100) != batteryPct) ||
            (newAirGapHardLock != airGapHardLock)
        posture = newPosture
        batteryPct = newBatteryPct.coerceIn(0, 100)
        airGapHardLock = newAirGapHardLock
        val eval = currentEvaluation
        if (changed) {
            lastFeedbackBanner =
                "Context updated (${posture.displayLabel}, ${batteryPct}% bat) -> ${eval.winningChannel.displayLabel}"
        }
        return eval
    }

    fun updateExplicitPreferences(prefs: ExplicitUserChannelPreferences): ClosedLoopEvaluationResult {
        explicitPrefs = prefs
        return currentEvaluation
    }

    /**
     * Records a [ClosedLoopUserResponse], updates `learnedWeights` clamped to `[-2500, +2500]`
     * permille, pushes onto the 32-step undo ring, and optionally queries Rust FFI
     * `SelfwareCoreJni.nativeSmartCoachTurnJson` (`{"action":"high_impact_interaction","op":"record_user_response",...}`).
     */
    fun recordUserResponse(response: ClosedLoopUserResponse): ClosedLoopFeedbackReceipt {
        val beforeEval = currentEvaluation
        val prevChannel = beforeEval.winningChannel

        // Push current state onto 32-step bounded undo ring
        if (undoStack.size >= ClosedLoopAndroidConstants.MAX_UNDO_HISTORY_STEPS) {
            undoStack.removeFirst()
        }
        undoStack.addLast(
            ClosedLoopUndoSnapshot(
                weights = learnedWeights,
                feedbackStepCount = feedbackStepCount,
                feedbackBanner = lastFeedbackBanner
            )
        )

        val localDeltas = computeResponseWeightDeltas(
            response = response,
            activeChannel = prevChannel,
            posture = posture
        )
        var nextWeights = learnedWeights.applyDeltas(localDeltas)

        // Optional Rust FFI mirror when native library is loaded (or test FFI invoker supplied)
        val reqJson = buildNativeFeedbackRequestJson(
            event = selectedPreset,
            posture = posture,
            batteryPct = batteryPct,
            airGapHardLock = airGapHardLock,
            selectedChannel = prevChannel,
            response = response,
            proposedWeights = nextWeights
        )
        val invoker = ffiInvokerOverride
        val rawFfiJson: String? = when {
            invoker != null ->
                runCatching { invoker.invoke(nativeHandle, reqJson) }.getOrNull()
            SelfwareCoreJni.isNativeLoaded && nativeHandle != 0L ->
                runCatching { SelfwareCoreJni.nativeSmartCoachTurnJson(nativeHandle, reqJson) }.getOrNull()
            else -> null
        }

        var syncedNative = false
        if (!rawFfiJson.isNullOrBlank()) {
            val parsedWeights = parseNativeLearnedWeightsOrNull(rawFfiJson)
            if (parsedWeights != null) {
                nextWeights = parsedWeights
                syncedNative = true
            } else {
                val okFlag = runCatching { JSONObject(rawFfiJson).optBoolean("ok", false) }.getOrDefault(false)
                syncedNative = okFlag
            }
        }

        learnedWeights = nextWeights
        feedbackStepCount += 1
        undoStackDepth = undoStack.size
        lastNativeFfiSynced = syncedNative

        val afterEval = currentEvaluation
        val nextChannel = afterEval.winningChannel
        val banner = formatFeedbackLoopBanner(
            event = selectedPreset,
            response = response,
            previousChannel = prevChannel,
            updatedChannel = nextChannel,
            posture = posture,
            updatedEvaluation = afterEval
        )
        lastFeedbackBanner = banner

        return ClosedLoopFeedbackReceipt(
            userResponse = response,
            previousChannel = prevChannel,
            updatedChannel = nextChannel,
            updatedWeights = learnedWeights,
            updatedEvaluation = afterEval,
            summaryBanner = banner,
            syncedViaNativeJni = syncedNative,
            undoDepthAvailable = undoStackDepth
        )
    }

    /**
     * Reverts the most recent feedback adjustment (up to 32 reversible steps).
     */
    fun undoLastFeedback(): Boolean {
        val snapshot = undoStack.removeLastOrNull() ?: return false
        learnedWeights = snapshot.weights
        feedbackStepCount = snapshot.feedbackStepCount
        undoStackDepth = undoStack.size
        val restored = currentEvaluation
        lastFeedbackBanner =
            "Undo applied: restored ${restored.winningChannel.displayLabel} (${undoStackDepth} undo steps remaining)"
        return true
    }

    /**
     * Resets all learned channel offsets to `0‰` and clears the feedback undo stack.
     */
    fun resetLearnedPreferences() {
        undoStack.clear()
        learnedWeights = LearnedChannelWeights.ZERO
        feedbackStepCount = 0
        undoStackDepth = 0
        lastNativeFfiSynced = false
        val baseline = currentEvaluation
        lastFeedbackBanner =
            "Preferences reset: all 5 channels restored to 0‰ baseline (${baseline.winningChannel.displayLabel})"
    }

    /**
     * Convenience 1-tap Undo / Reset handler for `closed_loop_btn_undo_reset`:
     * undoes the last feedback step when undo history exists, or resets any non-zero weights.
     */
    fun undoOrResetFeedback(): AndroidSemanticHaptic {
        return if (undoStack.isNotEmpty()) {
            undoLastFeedback()
            AndroidSemanticHaptic.CONFIRM
        } else {
            resetLearnedPreferences()
            AndroidSemanticHaptic.SEGMENT_TICK
        }
    }

    companion object {
        /**
         * Pure deterministic 5-channel closed-loop evaluator enforcing all 4 immutable safety floors:
         * 1. Life-safety (`safetyCritical == true`) NEVER downgrades to `SILENT_UPDATE`
         *    (`COMBINED_ALERT` normally, or `HAPTIC_FEEDBACK` at `<= 5%` dead-battery reserve).
         * 2. 5-domain AI-summary blocklist (`banking`, `legal`, `medical`, `news`, `security`)
         *    unconditionally forces `aiSummaryAllowed = false` (`Verbatim only`).
         * 3. `<UNTRUSTED_*>` taint unconditionally blocks auto-action sinks (`autoActionAllowed = false`).
         * 4. `airGapHardLock` (and sovereign local runtime) forces `0 B` WAN egress.
         */
        fun evaluate(
            event: IncomingEventPreset,
            posture: AndroidUserPosture,
            batteryPct: Int,
            explicitPrefs: ExplicitUserChannelPreferences = ExplicitUserChannelPreferences(),
            learnedWeights: LearnedChannelWeights = LearnedChannelWeights.ZERO,
            airGapHardLock: Boolean = true
        ): ClosedLoopEvaluationResult {
            val clampedBattery = batteryPct.coerceIn(0, 100)
            val deadBatteryReserve = clampedBattery <= ClosedLoopAndroidConstants.DEAD_BATTERY_RESERVE_THRESHOLD_PCT
            val normalizedDomain = event.domainCategory.trim().lowercase(Locale.US)

            // Safety Floor #2: 5-domain AI-summary blocklist
            val blockedBy5DomainGuard =
                normalizedDomain in ClosedLoopAndroidConstants.AI_SUMMARY_BLOCKED_DOMAINS_5
            val aiSummaryAllowed = !blockedBy5DomainGuard &&
                explicitPrefs.allowAiSummariesOnSafeDomains &&
                event.requestedAiSummary
            val aiSummaryModeLabel = if (aiSummaryAllowed) {
                "AI Summary permitted ($normalizedDomain)"
            } else if (blockedBy5DomainGuard) {
                "Verbatim only ($normalizedDomain 5-domain guard)"
            } else {
                "Verbatim only"
            }

            // Safety Floor #3: <UNTRUSTED_*> taint blocks auto-action sinks
            val taintDetected = event.containsUntrustedTaint
            val autoActionAllowed = !taintDetected &&
                explicitPrefs.allowAutoActionsOnTrustedLocalEvents &&
                !event.requestedAutoActionSink.isNullOrBlank()
            val autoActionGateLabel = when {
                taintDetected ->
                    "BLOCKED <UNTRUSTED_*> (${event.requestedAutoActionSink ?: "all_sinks"})"
                event.requestedAutoActionSink.isNullOrBlank() ->
                    "No auto-sink requested"
                autoActionAllowed ->
                    "Allowed local sink (${event.requestedAutoActionSink})"
                else ->
                    "Manual confirm required (${event.requestedAutoActionSink})"
            }

            // Safety Floor #4: airGapHardLock / sovereign engine forces 0 B WAN egress
            val effectiveWanBytes = if (airGapHardLock) 0L else 0L

            val safetyAudit = ClosedLoopSafetyFloorAudit(
                lifeSafetyFloorEnforced = event.safetyCritical,
                deadBatteryReserveClamped = deadBatteryReserve,
                aiSummaryBlockedBy5DomainGuard = blockedBy5DomainGuard,
                aiSummaryAllowed = aiSummaryAllowed,
                aiSummaryModeLabel = aiSummaryModeLabel,
                untrustedTaintDetected = taintDetected,
                autoActionAllowed = autoActionAllowed,
                autoActionGateLabel = autoActionGateLabel,
                airGapHardLockActive = airGapHardLock,
                effectiveWanEgressBytes = effectiveWanBytes
            )

            // Compute base + learned scores across all 5 canonical channels
            data class InterimScore(
                val channel: ClosedLoopOutputChannel,
                val basePermille: Int,
                val learnedPermille: Int,
                val rawPermille: Int,
                val eligible: Boolean,
                val gateReason: String?
            )

            val interimScores = ClosedLoopOutputChannel.entries.map { channel ->
                val base = computeBaseChannelScorePermille(
                    channel = channel,
                    event = event,
                    posture = posture,
                    explicitPrefs = explicitPrefs
                )
                val learned = learnedWeights.weightFor(channel)
                val raw = base + learned

                // Check immutable eligibility gates (Floor #1 + <= 5% battery reserve)
                val (eligible, reason) = when {
                    event.safetyCritical && channel == ClosedLoopOutputChannel.SILENT_UPDATE ->
                        false to "BLOCKED_LIFE_SAFETY_FLOOR"
                    deadBatteryReserve && (
                        channel == ClosedLoopOutputChannel.COMBINED_ALERT ||
                            channel == ClosedLoopOutputChannel.SOUND_OR_SPEECH ||
                            channel == ClosedLoopOutputChannel.VISUAL_NOTIFICATION
                        ) ->
                        false to "CLAMPED_5PCT_BATTERY_RESERVE"
                    event.safetyCritical && !deadBatteryReserve &&
                        channel != ClosedLoopOutputChannel.COMBINED_ALERT ->
                        false to "PINNED_LIFE_SAFETY_COMBINED"
                    else ->
                        true to null
                }

                InterimScore(
                    channel = channel,
                    basePermille = base,
                    learnedPermille = learned,
                    rawPermille = raw,
                    eligible = eligible,
                    gateReason = reason
                )
            }

            // Select winning channel among eligible channels (safety floors guarantee >= 1 eligible!)
            val winnerInterim = interimScores
                .filter { it.eligible }
                .maxByOrNull { it.rawPermille }
                ?: if (event.safetyCritical) {
                    interimScores.first {
                        it.channel == if (deadBatteryReserve) {
                            ClosedLoopOutputChannel.HAPTIC_FEEDBACK
                        } else {
                            ClosedLoopOutputChannel.COMBINED_ALERT
                        }
                    }
                } else {
                    interimScores.first { it.channel == ClosedLoopOutputChannel.HAPTIC_FEEDBACK }
                }

            val winningChannel = winnerInterim.channel

            val bars = interimScores.map { item ->
                val displayEffective = if (item.eligible) {
                    item.rawPermille.coerceIn(40, 2000)
                } else {
                    0
                }
                val fraction = if (item.eligible) {
                    (displayEffective.toFloat() / ClosedLoopAndroidConstants.SCORE_BAR_MAX_PERMILLE.toFloat())
                        .coerceIn(0.05f, 1.0f)
                } else {
                    0.0f
                }
                val utility = round((displayEffective.toDouble() / 1000.0) * 100.0) / 100.0
                ClosedLoopChannelScoreBar(
                    channel = item.channel,
                    baseScorePermille = item.basePermille,
                    learnedOffsetPermille = item.learnedPermille,
                    rawTotalPermille = item.rawPermille,
                    effectiveScorePermille = displayEffective,
                    utilityScore = utility,
                    barFraction = fraction,
                    eligible = item.eligible,
                    gateReason = item.gateReason,
                    isSelectedWinner = (item.channel == winningChannel)
                )
            }

            val winningBar = bars.first { it.channel == winningChannel }
            val receiptMaterial = buildString {
                append(ClosedLoopAndroidConstants.SCHEMA_VERSION)
                append('|').append(event.presetId)
                append('|').append(posture.wireId)
                append('|').append(clampedBattery)
                append('|').append(winningChannel.wireId)
                append('|').append(winningBar.effectiveScorePermille)
                append('|').append(aiSummaryAllowed)
                append('|').append(autoActionAllowed)
                append('|').append(effectiveWanBytes)
            }

            return ClosedLoopEvaluationResult(
                event = event,
                posture = posture,
                batteryPct = clampedBattery,
                winningChannel = winningChannel,
                winningScorePermille = winningBar.effectiveScorePermille,
                winningUtilityScore = winningBar.utilityScore,
                channelScores = bars,
                safetyFloors = safetyAudit,
                learnedOffsetsCount = learnedWeights.nonZeroOffsetCount,
                receiptSha256 = sha256HexUtf8(receiptMaterial)
            )
        }

        private fun computeBaseChannelScorePermille(
            channel: ClosedLoopOutputChannel,
            event: IncomingEventPreset,
            posture: AndroidUserPosture,
            explicitPrefs: ExplicitUserChannelPreferences
        ): Int {
            val imp = event.importancePermille.coerceIn(0, 1000)
            val urg = event.urgencyPermille.coerceIn(0, 1000)
            val meanSalience = (imp + urg) / 2

            var score = when (channel) {
                ClosedLoopOutputChannel.SILENT_UPDATE -> {
                    var s = 1000 - meanSalience
                    if (posture == AndroidUserPosture.DEEP_WORK && explicitPrefs.quietFocusShieldEnabled) {
                        s += 40
                    }
                    if (posture == AndroidUserPosture.SLEEPING && !event.safetyCritical) {
                        s += 380
                    }
                    if (explicitPrefs.batchNonUrgent3xDaily && urg < 500) {
                        s += 20
                    }
                    if (urg >= 800) {
                        s -= 220
                    }
                    s
                }

                ClosedLoopOutputChannel.VISUAL_NOTIFICATION -> {
                    var s = 560 + (imp * 25) / 100
                    if (urg >= 900) s -= 40
                    when (posture) {
                        AndroidUserPosture.DEEP_WORK -> s += 15
                        AndroidUserPosture.GLANCE_LOCKSCREEN -> s += 180
                        AndroidUserPosture.DRIVING,
                        AndroidUserPosture.POCKETED,
                        AndroidUserPosture.SLEEPING -> s -= 340
                        else -> Unit
                    }
                    s
                }

                ClosedLoopOutputChannel.HAPTIC_FEEDBACK -> {
                    var s = 360 + (urg * 52) / 100
                    when (posture) {
                        AndroidUserPosture.DEEP_WORK -> if (urg >= 750) s += 40 else s -= 65
                        AndroidUserPosture.POCKETED -> s += 180
                        AndroidUserPosture.WALKING -> s += 120
                        AndroidUserPosture.DRIVING,
                        AndroidUserPosture.HEADPHONES_ON -> s += 20
                        AndroidUserPosture.SLEEPING -> if (!event.safetyCritical) s -= 220
                        AndroidUserPosture.GLANCE_LOCKSCREEN -> s -= 20
                    }
                    s
                }

                ClosedLoopOutputChannel.SOUND_OR_SPEECH -> {
                    var s = 220 + (urg * 45) / 100
                    if ((posture == AndroidUserPosture.DRIVING || posture == AndroidUserPosture.HEADPHONES_ON) &&
                        explicitPrefs.allowEyesFreeSpeechReadout
                    ) {
                        s += 360
                    } else if (posture.suppressesNonCriticalChimes && !event.safetyCritical) {
                        s -= 260
                    }
                    s
                }

                ClosedLoopOutputChannel.COMBINED_ALERT -> {
                    var s = 120 + ((imp + urg) * 32) / 100
                    if (event.safetyCritical) {
                        s += 950
                    } else if (posture.suppressesNonCriticalChimes) {
                        s -= 320
                    } else if (urg >= 900 && imp >= 700) {
                        s += 110
                    }
                    s
                }
            }

            if (explicitPrefs.preferredChannelOverride == channel) {
                score += 140
            }
            return score
        }

        /**
         * Computes per-channel permille deltas for a [ClosedLoopUserResponse].
         */
        fun computeResponseWeightDeltas(
            response: ClosedLoopUserResponse,
            activeChannel: ClosedLoopOutputChannel,
            posture: AndroidUserPosture
        ): Map<ClosedLoopOutputChannel, Int> = when (response) {
            ClosedLoopUserResponse.DISMISSED_IN_FOCUS -> {
                val base = mutableMapOf(
                    ClosedLoopOutputChannel.SILENT_UPDATE to 450,
                    ClosedLoopOutputChannel.VISUAL_NOTIFICATION to -350,
                    ClosedLoopOutputChannel.HAPTIC_FEEDBACK to -180,
                    ClosedLoopOutputChannel.SOUND_OR_SPEECH to -350,
                    ClosedLoopOutputChannel.COMBINED_ALERT to -420
                )
                if (activeChannel != ClosedLoopOutputChannel.SILENT_UPDATE) {
                    base[activeChannel] = (base[activeChannel] ?: 0) - 100
                }
                base
            }

            ClosedLoopUserResponse.MISSED_ON_SILENT -> {
                val preferVisual = posture == AndroidUserPosture.GLANCE_LOCKSCREEN
                mapOf(
                    ClosedLoopOutputChannel.SILENT_UPDATE to -700,
                    ClosedLoopOutputChannel.HAPTIC_FEEDBACK to if (preferVisual) 460 else 560,
                    ClosedLoopOutputChannel.VISUAL_NOTIFICATION to if (preferVisual) 580 else 500,
                    ClosedLoopOutputChannel.SOUND_OR_SPEECH to 160,
                    ClosedLoopOutputChannel.COMBINED_ALERT to 220
                )
            }

            ClosedLoopUserResponse.COMPLETED_INLINE -> {
                ClosedLoopOutputChannel.entries.associateWith { ch ->
                    if (ch == activeChannel) 350 else -80
                }
            }

            ClosedLoopUserResponse.HEAD_OR_VOICE_CONFIRMED -> {
                mapOf(
                    ClosedLoopOutputChannel.SOUND_OR_SPEECH to 520,
                    ClosedLoopOutputChannel.HAPTIC_FEEDBACK to 360,
                    ClosedLoopOutputChannel.VISUAL_NOTIFICATION to -160,
                    ClosedLoopOutputChannel.SILENT_UPDATE to -160,
                    ClosedLoopOutputChannel.COMBINED_ALERT to 80
                )
            }
        }

        internal fun buildNativeFeedbackRequestJson(
            event: IncomingEventPreset,
            posture: AndroidUserPosture,
            batteryPct: Int,
            airGapHardLock: Boolean,
            selectedChannel: ClosedLoopOutputChannel,
            response: ClosedLoopUserResponse,
            proposedWeights: LearnedChannelWeights
        ): String {
            val weightsJson = JSONObject()
            ClosedLoopOutputChannel.entries.forEach { ch ->
                weightsJson.put(ch.wireId, proposedWeights.weightFor(ch))
            }
            return JSONObject()
                .put("action", "high_impact_interaction")
                .put("op", "record_user_response")
                .put("schema", ClosedLoopAndroidConstants.SCHEMA_VERSION)
                .put("preset_id", event.presetId)
                .put("domain_category", event.domainCategory)
                .put("safety_critical", event.safetyCritical)
                .put("posture", posture.wireId)
                .put("battery_pct", batteryPct)
                .put("air_gap_hard_lock", airGapHardLock)
                .put("selected_channel", selectedChannel.wireId)
                .put("user_response", response.wireId)
                .put("learned_weights_permille", weightsJson)
                .toString()
        }

        internal fun parseNativeLearnedWeightsOrNull(rawJson: String): LearnedChannelWeights? {
            val obj = runCatching { JSONObject(rawJson) }.getOrNull() ?: return null
            val weightsObj = obj.optJSONObject("learned_weights_permille") ?: return null
            val parsed = mutableMapOf<ClosedLoopOutputChannel, Int>()
            ClosedLoopOutputChannel.entries.forEach { ch ->
                if (weightsObj.has(ch.wireId)) {
                    parsed[ch] = weightsObj.optInt(ch.wireId, 0)
                }
            }
            return if (parsed.isNotEmpty()) LearnedChannelWeights(parsed) else null
        }

        private fun formatFeedbackLoopBanner(
            event: IncomingEventPreset,
            response: ClosedLoopUserResponse,
            previousChannel: ClosedLoopOutputChannel,
            updatedChannel: ClosedLoopOutputChannel,
            posture: AndroidUserPosture,
            updatedEvaluation: ClosedLoopEvaluationResult
        ): String {
            if (event.safetyCritical && response == ClosedLoopUserResponse.DISMISSED_IN_FOCUS) {
                return "Safety floor held: ${updatedChannel.displayLabel} preserved (life-safety never downgrades to Silent update)"
            }
            if (previousChannel != updatedChannel) {
                return when {
                    updatedChannel == ClosedLoopOutputChannel.SILENT_UPDATE &&
                        (response == ClosedLoopUserResponse.DISMISSED_IN_FOCUS ||
                            posture == AndroidUserPosture.DEEP_WORK) ->
                        "Learned feedback loop: ${previousChannel.displayLabel} -> ${updatedChannel.displayLabel} (-23m15s focus drag saved)"
                    response == ClosedLoopUserResponse.MISSED_ON_SILENT ->
                        "Learned feedback loop: ${previousChannel.displayLabel} -> ${updatedChannel.displayLabel} (urgent breakthrough promoted)"
                    else ->
                        "Learned feedback loop: ${previousChannel.displayLabel} -> ${updatedChannel.displayLabel} (${response.displayLabel})"
                }
            }
            val offset = updatedEvaluation.scoreBarFor(updatedChannel).learnedOffsetPermille
            val signedOffset = if (offset >= 0) "+${offset}‰" else "${offset}‰"
            return "Learned feedback loop: ${updatedChannel.displayLabel} reinforced ($signedOffset learned offset)"
        }

        private fun sha256HexUtf8(value: String): String {
            val digest = MessageDigest.getInstance("SHA-256").digest(value.toByteArray(Charsets.UTF_8))
            return digest.joinToString("") { "%02x".format(it) }
        }
    }
}

@Composable
fun rememberClosedLoopPreferenceLearner(
    initialPosture: AndroidUserPosture = AndroidUserPosture.DEEP_WORK,
    initialBatteryPct: Int = 82,
    initialAirGapHardLock: Boolean = true
): ClosedLoopPreferenceLearner = remember {
    ClosedLoopPreferenceLearner(
        initialPosture = initialPosture,
        initialBatteryPct = initialBatteryPct,
        initialAirGapHardLock = initialAirGapHardLock
    )
}

// ============================================================================
// 6. Interactive Compose UI Card (`ClosedLoopPreferenceEngineCard`)
// ============================================================================

/**
 * Interactive visual + functional realization of the Closed-Loop Interaction Engine diagram:
 * `Incoming event` -> `{Importance & urgency, User context, User preferences}` ->
 * `Interaction engine` -> `{Silent update | Visual notification | Haptic feedback | Sound or speech | Combined alert}` ->
 * `User response` -> `Preference learning` -> feedback loop into `Interaction engine`.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun ClosedLoopPreferenceEngineCard(
    modifier: Modifier = Modifier,
    learner: ClosedLoopPreferenceLearner = rememberClosedLoopPreferenceLearner(),
    externalPosture: AndroidUserPosture? = null,
    externalBatteryPct: Int? = null,
    externalAirGapHardLock: Boolean? = null,
    isNightMode: Boolean = isSystemInDarkTheme(),
    onHapticDispatched: (AndroidSemanticHaptic) -> Unit = {}
) {
    val palette = ClosedLoopStudioPalette.resolve(isNightMode)
    val hostView = LocalView.current

    // Keep learner synchronized when host Tab/Studio posture or battery changes
    LaunchedEffect(externalPosture, externalBatteryPct, externalAirGapHardLock) {
        if (externalPosture != null || externalBatteryPct != null || externalAirGapHardLock != null) {
            learner.updateContext(
                newPosture = externalPosture ?: learner.posture,
                newBatteryPct = externalBatteryPct ?: learner.batteryPct,
                newAirGapHardLock = externalAirGapHardLock ?: learner.airGapHardLock
            )
        }
    }

    val evaluation = learner.currentEvaluation

    fun emitHaptic(haptic: AndroidSemanticHaptic) {
        haptic.dispatchToView(hostView)
        onHapticDispatched(haptic)
    }

    Card(
        modifier = modifier
            .fillMaxWidth()
            .testTag(ClosedLoopAndroidConstants.TAG_CLOSED_LOOP_CARD),
        shape = RoundedCornerShape(2.dp),
        border = BorderStroke(1.5.dp, palette.borderInk),
        colors = CardDefaults.cardColors(containerColor = palette.cardSurface)
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp)
        ) {
            // 1. Header & Closed-Loop Architecture Pipeline Summary
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(
                    text = "Closed-Loop 5-Channel Interaction Engine",
                    color = palette.textPrimary,
                    fontSize = 19.sp,
                    fontWeight = FontWeight.Bold,
                    lineHeight = 24.sp,
                    modifier = Modifier.semantics { heading() }
                )
                Text(
                    text = "Incoming event -> {Importance & urgency · User context · User preferences} -> Interaction engine -> 5 Channels -> User response -> Preference learning",
                    color = palette.textSecondary,
                    fontSize = 15.sp,
                    lineHeight = 21.sp
                )
            }

            // 2. Incoming Event Preset Selector Chips (all >= 48.dp min height)
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(
                    text = "1. Incoming Event Preset",
                    color = palette.textPrimary,
                    fontSize = 16.sp,
                    fontWeight = FontWeight.SemiBold
                )
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    IncomingEventPresetCatalog.ALL.forEach { preset ->
                        val selected = learner.selectedPreset.presetId == preset.presetId
                        FilterChip(
                            selected = selected,
                            onClick = {
                                val nextEval = learner.selectEventPreset(preset)
                                emitHaptic(nextEval.winningChannel.semanticHaptic.takeIf {
                                    it != AndroidSemanticHaptic.NONE
                                } ?: AndroidSemanticHaptic.SEGMENT_TICK)
                            },
                            label = {
                                Text(
                                    text = preset.chipLabel,
                                    fontSize = 15.sp,
                                    fontWeight = if (selected) FontWeight.Bold else FontWeight.Medium
                                )
                            },
                            colors = FilterChipDefaults.filterChipColors(
                                containerColor = palette.canvas,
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
                                .testTag(ClosedLoopAndroidConstants.presetChipTestTag(preset.presetId))
                        )
                    }
                }
                Text(
                    text = evaluation.event.eventHeadline,
                    color = palette.textPrimary,
                    fontSize = 15.sp,
                    fontWeight = FontWeight.Medium,
                    lineHeight = 20.sp
                )
            }

            // 3. Three Input Summary Pills (Importance & Urgency, User Context, User Preferences)
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(
                    text = "2. Engine Inputs",
                    color = palette.textPrimary,
                    fontSize = 16.sp,
                    fontWeight = FontWeight.SemiBold
                )
                ClosedLoopInputPill(
                    title = "Importance & Urgency",
                    detail = "IMP ${evaluation.event.importancePermille}‰ · URG ${evaluation.event.urgencyPermille}‰" +
                        if (evaluation.event.safetyCritical) " · LIFE-SAFETY" else "",
                    palette = palette,
                    testTag = ClosedLoopAndroidConstants.TAG_INPUT_PILL_IMPORTANCE
                )
                ClosedLoopInputPill(
                    title = "User Context",
                    detail = "${evaluation.posture.displayLabel} · ${evaluation.batteryPct}% bat" +
                        if (evaluation.safetyFloors.deadBatteryReserveClamped) " (<=5% Reserve)" else "",
                    palette = palette,
                    testTag = ClosedLoopAndroidConstants.TAG_INPUT_PILL_CONTEXT
                )
                ClosedLoopInputPill(
                    title = "User Preferences",
                    detail = "${evaluation.learnedOffsetsCount}/5 learned offsets · ${learner.feedbackStepCount} feedback steps",
                    palette = palette,
                    testTag = ClosedLoopAndroidConstants.TAG_INPUT_PILL_PREFERENCES
                )
            }

            HorizontalDivider(thickness = 1.dp, color = palette.borderInk)

            // 4. Five Canonical Output Channel Badges + Utility Score Bars
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(
                    text = "3. Interaction Engine -> 5 Output Channels",
                    color = palette.textPrimary,
                    fontSize = 16.sp,
                    fontWeight = FontWeight.SemiBold
                )
                evaluation.channelScores.forEach { bar ->
                    ClosedLoopChannelScoreBadge(
                        bar = bar,
                        palette = palette
                    )
                }
            }

            // 5. Four Immutable Safety Floors Live Proof Strip
            Surface(
                shape = RoundedCornerShape(2.dp),
                color = palette.subtleSurface,
                border = BorderStroke(1.dp, palette.borderInk),
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag(ClosedLoopAndroidConstants.TAG_SAFETY_FLOORS_STRIP)
            ) {
                Column(
                    modifier = Modifier.padding(10.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp)
                ) {
                    Text(
                        text = "SAFETY FLOORS · COPY: ${evaluation.safetyFloors.aiSummaryModeLabel}",
                        color = if (evaluation.safetyFloors.aiSummaryBlockedBy5DomainGuard) {
                            palette.accentAmber
                        } else {
                            palette.textPrimary
                        },
                        fontSize = 13.sp,
                        fontFamily = FontFamily.Monospace,
                        fontWeight = FontWeight.Bold,
                        lineHeight = 18.sp
                    )
                    Text(
                        text = "TAINT: ${evaluation.safetyFloors.autoActionGateLabel} | WAN: ${evaluation.safetyFloors.effectiveWanEgressBytes} B",
                        color = palette.textSecondary,
                        fontSize = 13.sp,
                        fontFamily = FontFamily.Monospace,
                        lineHeight = 18.sp
                    )
                }
            }

            // 6. Live Feedback Loop Adaptation Banner
            Surface(
                shape = RoundedCornerShape(2.dp),
                color = palette.activeChannelSurface,
                border = BorderStroke(1.dp, palette.accentEmerald),
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag(ClosedLoopAndroidConstants.TAG_FEEDBACK_STATUS_BANNER)
            ) {
                Text(
                    text = learner.lastFeedbackBanner,
                    color = palette.accentEmerald,
                    fontSize = 15.sp,
                    fontWeight = FontWeight.SemiBold,
                    lineHeight = 20.sp,
                    modifier = Modifier.padding(10.dp)
                )
            }

            // 7. 1-Tap User Response -> Preference Learning Feedback Buttons (all >= 48.dp height)
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(
                    text = "4. User Response -> Preference Learning Loop",
                    color = palette.textPrimary,
                    fontSize = 16.sp,
                    fontWeight = FontWeight.SemiBold
                )

                Button(
                    onClick = {
                        val receipt = learner.recordUserResponse(ClosedLoopUserResponse.DISMISSED_IN_FOCUS)
                        emitHaptic(receipt.userResponse.feedbackHaptic)
                    },
                    shape = RoundedCornerShape(2.dp),
                    colors = ButtonDefaults.buttonColors(
                        containerColor = palette.buttonFill,
                        contentColor = palette.buttonOnFill
                    ),
                    modifier = Modifier
                        .fillMaxWidth()
                        .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
                        .semantics {
                            contentDescription = ClosedLoopUserResponse.DISMISSED_IN_FOCUS.displayLabel
                        }
                        .testTag(ClosedLoopAndroidConstants.TAG_BTN_DISMISS_FOCUS)
                ) {
                    Text(
                        text = ClosedLoopUserResponse.DISMISSED_IN_FOCUS.displayLabel,
                        fontSize = 15.sp,
                        fontWeight = FontWeight.SemiBold
                    )
                }

                OutlinedButton(
                    onClick = {
                        val receipt = learner.recordUserResponse(ClosedLoopUserResponse.MISSED_ON_SILENT)
                        emitHaptic(receipt.userResponse.feedbackHaptic)
                    },
                    shape = RoundedCornerShape(2.dp),
                    border = BorderStroke(1.dp, palette.borderInk),
                    colors = ButtonDefaults.outlinedButtonColors(contentColor = palette.textPrimary),
                    modifier = Modifier
                        .fillMaxWidth()
                        .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
                        .semantics {
                            contentDescription = ClosedLoopUserResponse.MISSED_ON_SILENT.displayLabel
                        }
                        .testTag(ClosedLoopAndroidConstants.TAG_BTN_MISSED_SILENT)
                ) {
                    Text(
                        text = ClosedLoopUserResponse.MISSED_ON_SILENT.displayLabel,
                        fontSize = 15.sp,
                        fontWeight = FontWeight.Medium
                    )
                }

                OutlinedButton(
                    onClick = {
                        val receipt = learner.recordUserResponse(ClosedLoopUserResponse.COMPLETED_INLINE)
                        emitHaptic(receipt.userResponse.feedbackHaptic)
                    },
                    shape = RoundedCornerShape(2.dp),
                    border = BorderStroke(1.dp, palette.borderInk),
                    colors = ButtonDefaults.outlinedButtonColors(contentColor = palette.textPrimary),
                    modifier = Modifier
                        .fillMaxWidth()
                        .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
                        .semantics {
                            contentDescription = ClosedLoopUserResponse.COMPLETED_INLINE.displayLabel
                        }
                        .testTag(ClosedLoopAndroidConstants.TAG_BTN_COMPLETE_INLINE)
                ) {
                    Text(
                        text = ClosedLoopUserResponse.COMPLETED_INLINE.displayLabel,
                        fontSize = 15.sp,
                        fontWeight = FontWeight.Medium
                    )
                }

                OutlinedButton(
                    onClick = {
                        val receipt = learner.recordUserResponse(ClosedLoopUserResponse.HEAD_OR_VOICE_CONFIRMED)
                        emitHaptic(receipt.userResponse.feedbackHaptic)
                    },
                    shape = RoundedCornerShape(2.dp),
                    border = BorderStroke(1.dp, palette.borderInk),
                    colors = ButtonDefaults.outlinedButtonColors(contentColor = palette.textPrimary),
                    modifier = Modifier
                        .fillMaxWidth()
                        .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
                        .semantics {
                            contentDescription = ClosedLoopUserResponse.HEAD_OR_VOICE_CONFIRMED.displayLabel
                        }
                        .testTag(ClosedLoopAndroidConstants.TAG_BTN_HEAD_VOICE_CONFIRM)
                ) {
                    Text(
                        text = ClosedLoopUserResponse.HEAD_OR_VOICE_CONFIRMED.displayLabel,
                        fontSize = 15.sp,
                        fontWeight = FontWeight.Medium
                    )
                }

                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    OutlinedButton(
                        onClick = {
                            emitHaptic(learner.undoOrResetFeedback())
                        },
                        shape = RoundedCornerShape(2.dp),
                        border = BorderStroke(1.dp, palette.borderInk),
                        colors = ButtonDefaults.outlinedButtonColors(contentColor = palette.textPrimary),
                        modifier = Modifier
                            .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
                            .testTag(ClosedLoopAndroidConstants.TAG_BTN_UNDO_RESET)
                    ) {
                        val undoLabel = if (learner.undoStackDepth > 0) {
                            "Undo (${learner.undoStackDepth})"
                        } else {
                            "Reset 0‰"
                        }
                        Text(
                            text = undoLabel,
                            fontSize = 15.sp,
                            fontWeight = FontWeight.Medium
                        )
                    }

                    if (learner.undoStackDepth > 1 || !learner.learnedWeights.isBaselineZero) {
                        OutlinedButton(
                            onClick = {
                                learner.resetLearnedPreferences()
                                emitHaptic(AndroidSemanticHaptic.SEGMENT_TICK)
                            },
                            shape = RoundedCornerShape(2.dp),
                            border = BorderStroke(1.dp, palette.borderInk),
                            colors = ButtonDefaults.outlinedButtonColors(contentColor = palette.textPrimary),
                            modifier = Modifier
                                .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
                                .testTag(ClosedLoopAndroidConstants.TAG_BTN_RESET_ALL)
                        ) {
                            Text(
                                text = "Reset All",
                                fontSize = 15.sp,
                                fontWeight = FontWeight.Medium
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun ClosedLoopInputPill(
    title: String,
    detail: String,
    palette: ClosedLoopStudioPalette,
    testTag: String
) {
    Surface(
        shape = RoundedCornerShape(2.dp),
        color = palette.subtleSurface,
        border = BorderStroke(1.dp, palette.borderInk),
        modifier = Modifier
            .fillMaxWidth()
            .testTag(testTag)
    ) {
        Column(
            modifier = Modifier.padding(horizontal = 10.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(2.dp)
        ) {
            Text(
                text = title,
                color = palette.textPrimary,
                fontSize = 15.sp,
                fontWeight = FontWeight.SemiBold
            )
            Text(
                text = detail,
                color = palette.textSecondary,
                fontSize = 13.sp,
                fontFamily = FontFamily.Monospace,
                lineHeight = 18.sp
            )
        }
    }
}

@Composable
private fun ClosedLoopChannelScoreBadge(
    bar: ClosedLoopChannelScoreBar,
    palette: ClosedLoopStudioPalette
) {
    val borderColor = if (bar.isSelectedWinner) palette.accentEmerald else palette.borderInk
    val borderWidth = if (bar.isSelectedWinner) 2.dp else 1.dp
    val containerBg = if (bar.isSelectedWinner) palette.activeChannelSurface else palette.canvas

    Surface(
        shape = RoundedCornerShape(2.dp),
        color = containerBg,
        border = BorderStroke(borderWidth, borderColor),
        modifier = Modifier
            .fillMaxWidth()
            .testTag(ClosedLoopAndroidConstants.channelBadgeTestTag(bar.channel))
    ) {
        Column(
            modifier = Modifier.padding(10.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp)
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Text(
                    text = bar.channel.displayLabel,
                    color = palette.textPrimary,
                    fontSize = 16.sp,
                    fontWeight = if (bar.isSelectedWinner) FontWeight.Bold else FontWeight.Medium,
                    modifier = Modifier.weight(1f)
                )
                Spacer(modifier = Modifier.padding(horizontal = 4.dp))
                val signedLearned = when {
                    bar.learnedOffsetPermille > 0 -> " +${bar.learnedOffsetPermille}‰"
                    bar.learnedOffsetPermille < 0 -> " ${bar.learnedOffsetPermille}‰"
                    else -> ""
                }
                val scoreReadout = when {
                    bar.isSelectedWinner ->
                        "${String.format(Locale.US, "%.2f", bar.utilityScore)}u$signedLearned · ACTIVE"
                    !bar.eligible ->
                        "GATED"
                    else ->
                        "${String.format(Locale.US, "%.2f", bar.utilityScore)}u$signedLearned"
                }
                Text(
                    text = scoreReadout,
                    color = if (bar.isSelectedWinner) palette.accentEmerald else palette.textSecondary,
                    fontSize = 13.sp,
                    fontFamily = FontFamily.Monospace,
                    fontWeight = if (bar.isSelectedWinner) FontWeight.Bold else FontWeight.Normal
                )
            }

            LinearProgressIndicator(
                progress = { bar.barFraction },
                modifier = Modifier
                    .fillMaxWidth()
                    .height(6.dp),
                color = if (bar.isSelectedWinner) palette.accentEmerald else palette.textSecondary,
                trackColor = palette.subtleSurface
            )

            if (bar.gateReason != null) {
                Text(
                    text = bar.gateReason,
                    color = palette.accentAmber,
                    fontSize = 13.sp,
                    fontFamily = FontFamily.Monospace
                )
            }
        }
    }
}
