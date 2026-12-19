package design.selfware.substrate.ui

import android.app.DatePickerDialog
import android.app.TimePickerDialog
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Undo
import androidx.compose.material.icons.filled.AddCircle
import androidx.compose.material.icons.filled.BarChart
import androidx.compose.material.icons.filled.CalendarToday
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Checklist
import androidx.compose.material.icons.filled.Clear
import androidx.compose.material.icons.filled.Dashboard
import androidx.compose.material.icons.filled.GraphicEq
import androidx.compose.material.icons.filled.History
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.RemoveCircle
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.Timer
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material.icons.filled.Widgets
import androidx.compose.material3.AssistChip
import androidx.compose.material3.AssistChipDefaults
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CheckboxDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.ScrollableTabRow
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Tab
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TimePicker
import androidx.compose.material3.rememberTimePickerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.testTagsAsResourceId
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.zIndex
import design.selfware.substrate.bridge.ActionDispatchResult
import design.selfware.substrate.bridge.InferenceMode
import design.selfware.substrate.bridge.JepaNextStepSuggestion
import design.selfware.substrate.bridge.JepaPredictionReport
import design.selfware.substrate.bridge.MicroAppBundle
import design.selfware.substrate.bridge.RenderedAppState
import design.selfware.substrate.bridge.SelfwareCoreJni
import design.selfware.substrate.bridge.UiChartPoint
import design.selfware.substrate.bridge.UiListItem
import design.selfware.substrate.bridge.UiNode
import design.selfware.substrate.bridge.UiNodeKind
import design.selfware.substrate.bridge.ViewportClass
import design.selfware.substrate.bridge.WidgetOperationFence
import kotlinx.coroutines.delay
import java.text.SimpleDateFormat
import java.util.Calendar
import java.util.Date
import java.util.Locale
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicLong
import java.util.concurrent.locks.ReentrantLock
import kotlin.concurrent.withLock
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

private const val MAX_RENDER_DEPTH = 24

private val SUPPRESSED_UNIT_TOKENS = setOf("none", "null", "n/a", "unitless")
private val PREFIX_CURRENCY_UNITS = setOf("$", "€", "£")
private val COMPACT_UNIT_PREFIXES = setOf('%', '°', '/', '×')

/**
 * Returns a trimmed displayable unit string, or `null` when [unit] is blank or a placeholder
 * sentinel (`"none"`, `"null"`, `"n/a"`, `"unitless"`, case-insensitive).
 */
fun cleanDisplayUnit(unit: String?): String? {
    val trimmed = unit?.trim() ?: return null
    if (trimmed.isEmpty() || trimmed.lowercase(Locale.US) in SUPPRESSED_UNIT_TOKENS) {
        return null
    }
    return trimmed
}

/** Returns `true` when [unit] is a standalone leading currency symbol (`$`, `€`, `£`). */
fun isPrefixCurrencyUnit(unit: String?): Boolean {
    val cleaned = cleanDisplayUnit(unit) ?: return false
    return cleaned in PREFIX_CURRENCY_UNITS
}

/**
 * Cleanly formats a numeric [value] together with an optional model-emitted [unit] across
 * sliders, steppers, progress bars, metrics, and charts.
 */
fun formatNumericValueWithUnit(value: String, unit: String?): String {
    val trimmedValue = value.trim()
    val cleaned = cleanDisplayUnit(unit) ?: return trimmedValue
    if (cleaned in PREFIX_CURRENCY_UNITS) {
        return when {
            trimmedValue.startsWith(cleaned) -> trimmedValue
            trimmedValue.startsWith("-") -> "-$cleaned${trimmedValue.drop(1)}"
            else -> "$cleaned$trimmedValue"
        }
    }
    val first = cleaned[0]
    val isCompactX = (first == 'x' || first == 'X') &&
        (cleaned.length == 1 || !cleaned[1].isLetter())
    if (first in COMPACT_UNIT_PREFIXES || isCompactX) {
        return "$trimmedValue$cleaned"
    }
    return "$trimmedValue $cleaned"
}

typealias SubstrateActionDispatcher = (
    actionId: String,
    inputs: Map<String, Any?>,
    searchQuery: String?,
    activeTab: String?
) -> Unit

typealias SubstrateWidgetActionDispatcher = (
    actionId: String,
    widgetKind: String?,
    inputs: Map<String, Any?>,
    searchQuery: String?,
    activeTab: String?
) -> Unit

/**
 * Builds canonical FSRS-5 review inputs for `FlashcardDeck` (`P2 #9` & `P2 #10c`):
 * - Passes `"widget_kind" = "FlashcardDeck"` and forwards `stability_field`, `difficulty_field`,
 *   `due_field`, `reps_field`, `lapses_field`.
 * - Reads `current_day` from `record`, `appState`, or `renderedStateValues` before falling back to
 *   `nowUnixMs / 86_400_000L` (never hardcoding day `0` when `appState` tracks day).
 * - Leaves `prev_stability_days` / `stability_days` and `prev_difficulty` / `difficulty`
 *   `null`/omitted on brand-new unreviewed cards (`reps == 0 && stability == null`) so Rust FSRS-5
 *   runs genuine first-review parameterization instead of treating a new card as an already-reviewed card.
 */
fun buildCanonicalFsrs5ReviewInputs(
    cardId: String,
    grade: Int,
    record: Map<String, Any?> = emptyMap(),
    stabilityField: String = "stability_days",
    difficultyField: String = "difficulty",
    nowUnixMs: Long = System.currentTimeMillis(),
    appState: Map<String, String> = emptyMap(),
    renderedStateValues: Map<String, Any?> = emptyMap(),
    dueField: String = "due_day",
    repsField: String = "reps",
    lapsesField: String = "lapses"
): Map<String, Any?> {
    val clampedGrade = grade.coerceIn(1, 4)
    val epochDayNow = (nowUnixMs.coerceAtLeast(0L) / 86_400_000L)
    val priorReviewDay = parseFsrsLong(
        record["reviewed_at_day"] ?: record["last_review_day"] ?: record["last_reviewed_day"]
    )?.takeIf { it >= 0L }

    val stateCurrentDay = parseFsrsLong(
        appState["current_day"] ?: appState["day"] ?: appState["study_day"]
    )?.takeIf { it >= 0L }
        ?: parseFsrsLong(
            renderedStateValues["current_day"] ?: renderedStateValues["day"] ?: renderedStateValues["study_day"]
        )?.takeIf { it >= 0L }
    val recordCurrentDay = parseFsrsLong(record["current_day"])?.takeIf { it >= 0L }
    val currentDay = stateCurrentDay
        ?: when {
            recordCurrentDay == null -> epochDayNow
            priorReviewDay != null && recordCurrentDay <= priorReviewDay && epochDayNow > recordCurrentDay -> epochDayNow
            else -> recordCurrentDay
        }

    val rawReps = parseFsrsLong(
        record[repsField] ?: record["reps"] ?: record["prev_reps"] ?: record["review_count"]
    )?.coerceAtLeast(0L) ?: 0L
    val lapses = parseFsrsLong(
        record[lapsesField] ?: record["lapses"] ?: record["prev_lapses"]
    )?.coerceAtLeast(0L) ?: 0L

    val rawStability = parseFsrsDouble(
        record[stabilityField] ?: record["stability_days"] ?: record["prev_stability_days"] ?: record["stability"]
    )?.takeIf { it.isFinite() && it > 0.0 }
    val rawDifficulty = parseFsrsDouble(
        record[difficultyField] ?: record["difficulty"] ?: record["prev_difficulty"]
    )?.takeIf { it.isFinite() && it in 1.0..10.0 }

    val hasValidPrevFsrsPair = rawReps >= 1L && rawStability != null && rawDifficulty != null
    val effectiveReps = if (hasValidPrevFsrsPair) rawReps else 0L
    val explicitElapsedDays = parseFsrsDouble(record["elapsed_days"])
        ?.takeIf { it.isFinite() && it >= 0.0 }

    return linkedMapOf<String, Any?>().apply {
        put("id", cardId)
        put("widget_kind", "FlashcardDeck")
        put("fsrs_grade", clampedGrade)
        put("grade", clampedGrade)
        put("reps", effectiveReps)
        put("prev_reps", effectiveReps)
        put("lapses", lapses)
        put("prev_lapses", lapses)
        put("current_day", currentDay)
        put("reviewed_at_day", currentDay)
        put("stability_field", stabilityField)
        put("difficulty_field", difficultyField)
        put("due_field", dueField)
        put("reps_field", repsField)
        put("lapses_field", lapsesField)
        if (hasValidPrevFsrsPair) {
            put("stability_days", rawStability!!)
            put("prev_stability_days", rawStability)
            put("difficulty", rawDifficulty!!)
            put("prev_difficulty", rawDifficulty)
            val resolvedPriorDay = priorReviewDay ?: currentDay
            // Ignore stale record["elapsed_days"] == 0.0 when prior review day is known (`P1/P2 #8`).
            val elapsedDays = when {
                priorReviewDay != null && (explicitElapsedDays == null || explicitElapsedDays == 0.0) ->
                    (currentDay - priorReviewDay).coerceAtLeast(0L).toDouble()
                explicitElapsedDays != null -> explicitElapsedDays
                else -> (currentDay - resolvedPriorDay).coerceAtLeast(0L).toDouble()
            }
            if (priorReviewDay != null) {
                put("prior_review_day", priorReviewDay)
            }
            put("last_review_day", resolvedPriorDay)
            put("elapsed_days", elapsedDays)
        } else {
            if (priorReviewDay != null) {
                put("prior_review_day", priorReviewDay)
                put("last_review_day", priorReviewDay)
                val elapsedDays = if (explicitElapsedDays != null && explicitElapsedDays > 0.0) {
                    explicitElapsedDays
                } else {
                    (currentDay - priorReviewDay).coerceAtLeast(0L).toDouble()
                }
                put("elapsed_days", elapsedDays)
            } else if (explicitElapsedDays != null && explicitElapsedDays > 0.0) {
                put("elapsed_days", explicitElapsedDays)
            }
        }
    }
}

private fun parseFsrsDouble(raw: Any?): Double? = when (raw) {
    is Number -> raw.toDouble()
    is String -> raw.trim().toDoubleOrNull()
    else -> null
}

private fun parseFsrsLong(raw: Any?): Long? = when (raw) {
    is Number -> raw.toLong()
    is String -> raw.trim().toLongOrNull() ?: raw.trim().toDoubleOrNull()?.toLong()
    else -> null
}

/** Formats `(hour, minute)` in 24-hour canonical `"HH:mm"` notation (`P2 #9`). */
fun formatTimeHhMm(hour: Int, minute: Int): String {
    val cleanHour = ((hour % 24) + 24) % 24
    val cleanMinute = ((minute % 60) + 60) % 60
    return String.format(Locale.US, "%02d:%02d", cleanHour, cleanMinute)
}

/** Parses `"HH:mm"` or ISO `"yyyy-MM-dd'T'HH:mm"` into `(hour, minute)`, falling back to `fallbackDate`. */
fun parseTimeHhMm(raw: String?, fallbackDate: Date = Date()): Pair<Int, Int> {
    val candidate = raw?.trim().orEmpty()
    val timeSlice = candidate.substringAfter('T', candidate).substringBefore('Z').trim()
    val parts = timeSlice.split(':')
    if (parts.size >= 2) {
        val h = parts[0].trim().toIntOrNull()
        val m = parts[1].trim().take(2).toIntOrNull()
        if (h != null && m != null && h in 0..23 && m in 0..59) {
            return h to m
        }
    }
    val cal = Calendar.getInstance().apply { time = fallbackDate }
    return cal.get(Calendar.HOUR_OF_DAY) to cal.get(Calendar.MINUTE)
}

/** Shifts an `"HH:mm"` value by [deltaMinutes] modulo 24 hours, returning canonical `"HH:mm"`. */
fun shiftTimeHhMmMinutes(raw: String?, deltaMinutes: Int, fallbackDate: Date = Date()): String {
    val (h, m) = parseTimeHhMm(raw, fallbackDate)
    val total = (((h * 60 + m + deltaMinutes) % 1440) + 1440) % 1440
    return formatTimeHhMm(total / 60, total % 60)
}

/**
 * Monotonic operation fence token `(opGeneration, appId, expectedVersion)` preventing out-of-order
 * or cross-app/cross-version async completions from clobbering newer state (`P1 #8`).
 */
data class SubstrateOperationFenceToken(
    val opGeneration: Long,
    val appId: String,
    val expectedVersion: Long
)

/** Pre-dispatch widget state snapshot used to roll back optimistic mutations on dispatch failure (`P1 #8`). */
data class OptimisticWidgetSnapshot(
    val token: SubstrateOperationFenceToken,
    val stateKey: String? = null,
    val previousStateValue: String? = null,
    val hadPreviousStateKey: Boolean = false,
    val checklistItemId: String? = null,
    val previousChecked: Boolean? = null,
    val hadPreviousChecklistOverride: Boolean = false
)

/**
 * Thread-safe completion fence and optimistic widget state rollback controller (`P1 #8`).
 */
class SubstrateDispatchFenceController(
    initialAppId: String,
    initialVersion: Long
) {
    private val mutex = ReentrantLock()
    private val generationCounter = AtomicLong(0L)
    private val snapshots = ConcurrentHashMap<Long, OptimisticWidgetSnapshot>()
    private val latestKeyGeneration = ConcurrentHashMap<String, Long>()

    var activeAppId: String = initialAppId
        private set

    var activeVersion: Long = initialVersion
        private set

    var latestIssuedGeneration: Long = 0L
        private set

    var latestCommittedGeneration: Long = 0L
        private set

    var droppedStaleCompletionCount: Int = 0
        private set

    var rollbackCount: Int = 0
        private set

    fun updateActiveContext(appId: String, version: Long) = mutex.withLock {
        if (activeAppId != appId || activeVersion != version) {
            activeAppId = appId
            activeVersion = version
            val barrier = generationCounter.incrementAndGet()
            latestIssuedGeneration = barrier
            latestCommittedGeneration = barrier
            snapshots.clear()
            latestKeyGeneration.clear()
        }
    }

    fun beginFencedOperation(
        appId: String = activeAppId,
        expectedVersion: Long = activeVersion,
        stateKey: String? = null,
        previousStateValue: String? = null,
        hadPreviousStateKey: Boolean = previousStateValue != null,
        checklistItemId: String? = null,
        previousChecked: Boolean? = null,
        hadPreviousChecklistOverride: Boolean = false
    ): SubstrateOperationFenceToken = mutex.withLock {
        val gen = generationCounter.incrementAndGet()
        latestIssuedGeneration = gen
        val token = SubstrateOperationFenceToken(
            opGeneration = gen,
            appId = appId,
            expectedVersion = expectedVersion
        )
        if (stateKey != null) {
            latestKeyGeneration["state:$stateKey"] = gen
        }
        if (checklistItemId != null) {
            latestKeyGeneration["check:$checklistItemId"] = gen
        }
        snapshots[gen] = OptimisticWidgetSnapshot(
            token = token,
            stateKey = stateKey,
            previousStateValue = previousStateValue,
            hadPreviousStateKey = hadPreviousStateKey,
            checklistItemId = checklistItemId,
            previousChecked = previousChecked,
            hadPreviousChecklistOverride = hadPreviousChecklistOverride
        )
        token
    }

    fun shouldAcceptCompletion(
        token: SubstrateOperationFenceToken,
        resultRenderedState: RenderedAppState? = null
    ): Boolean = mutex.withLock {
        shouldAcceptCompletionLocked(token, resultRenderedState)
    }

    private fun shouldAcceptCompletionLocked(
        token: SubstrateOperationFenceToken,
        resultRenderedState: RenderedAppState?
    ): Boolean {
        if (token.appId != activeAppId) return false
        if (token.expectedVersion != activeVersion) return false
        if (token.opGeneration < latestIssuedGeneration) return false
        if (token.opGeneration <= latestCommittedGeneration) return false
        if (resultRenderedState != null) {
            if (resultRenderedState.appId.isNotEmpty() && resultRenderedState.appId != activeAppId) {
                return false
            }
            if (resultRenderedState.version.toLong() < token.expectedVersion) {
                return false
            }
        }
        return true
    }

    fun tryCommitCompletion(
        token: SubstrateOperationFenceToken,
        resultRenderedState: RenderedAppState? = null,
        onApplyCommittedState: ((RenderedAppState?) -> Unit)? = null
    ): Boolean = mutex.withLock {
        if (!shouldAcceptCompletionLocked(token, resultRenderedState)) {
            droppedStaleCompletionCount += 1
            snapshots.remove(token.opGeneration)
            return false
        }
        latestCommittedGeneration = token.opGeneration
        if (resultRenderedState != null && resultRenderedState.version.toLong() > activeVersion) {
            activeVersion = resultRenderedState.version.toLong()
        }
        snapshots.remove(token.opGeneration)
        onApplyCommittedState?.invoke(resultRenderedState)
        return true
    }

    fun rollbackOnDispatchFailure(
        token: SubstrateOperationFenceToken,
        onRestoreStateValue: ((key: String, restoredValue: String?) -> Unit)? = null,
        onRestoreChecklistOverride: ((itemId: String, restoredChecked: Boolean?, hadPreviousOverride: Boolean) -> Unit)? = null
    ): Boolean = mutex.withLock {
        val snap = snapshots.remove(token.opGeneration) ?: return false
        if (token.appId != activeAppId || token.expectedVersion != activeVersion) {
            return false
        }
        var rolledBack = false
        val sk = snap.stateKey
        if (sk != null && onRestoreStateValue != null) {
            val latestForKey = latestKeyGeneration["state:$sk"] ?: token.opGeneration
            if (latestForKey == token.opGeneration) {
                onRestoreStateValue(sk, if (snap.hadPreviousStateKey) snap.previousStateValue else snap.previousStateValue)
                rolledBack = true
            }
        }
        val ck = snap.checklistItemId
        if (ck != null && onRestoreChecklistOverride != null) {
            val latestForItem = latestKeyGeneration["check:$ck"] ?: token.opGeneration
            if (latestForItem == token.opGeneration) {
                onRestoreChecklistOverride(ck, snap.previousChecked, snap.hadPreviousChecklistOverride)
                rolledBack = true
            }
        }
        if (rolledBack) {
            rollbackCount += 1
        }
        rolledBack
    }
}

private data class RendererDispatchFenceSession(
    val controller: SubstrateDispatchFenceController,
    val appId: String,
    val expectedVersion: Long,
    val opGeneration: Long,
    val onFencedDispatch: ((
        token: SubstrateOperationFenceToken,
        actionId: String,
        inputs: Map<String, Any?>,
        searchQuery: String?,
        activeTab: String?
    ) -> Result<ActionDispatchResult>)?,
    val onReportDispatchError: (String?) -> Unit
)

typealias SubstratePreparedWidgetActionDispatcher = (
    actionId: String,
    widgetKind: String?,
    inputs: Map<String, Any?>,
    searchQuery: String?,
    activeTab: String?,
    preparedDispatch: PreparedOptimisticWidgetDispatch?,
    reconciler: WidgetOptimisticStateReconciler?
) -> Unit

private val LocalSubstrateDispatchFence = compositionLocalOf<RendererDispatchFenceSession?> { null }
private val LocalPreparedWidgetActionDispatcher = compositionLocalOf<SubstratePreparedWidgetActionDispatcher?> { null }

data class FlashcardViewSnapshot(
    val currentIndex: Int = 0,
    val flipped: Boolean = false,
    val lastGradeText: String? = null
)

data class PreparedOptimisticWidgetDispatch(
    val dispatchToken: Long,
    val fence: WidgetOperationFence,
    val actionId: String,
    val widgetKind: String,
    val canonicalActionJson: String
)

/**
 * Reconciles optimistic interactive widget mutations (`KanbanBoard`, `Checklist`, `Slider`,
 * `Toggle`, `SegmentedControl`, `FlashcardDeck`) against `(opGeneration, appId, expectedVersion)`
 * fenced `dispatchAction` completions (`P1 #7`).
 */
class WidgetOptimisticStateReconciler(
    initialAppId: String,
    initialVersion: Int,
    initialOpGeneration: Long
) {
    init {
        require(initialVersion >= 1) { "WidgetOptimisticStateReconciler initialVersion must be >= 1 (got $initialVersion)" }
        require(initialOpGeneration >= 1L) { "WidgetOptimisticStateReconciler initialOpGeneration must be >= 1 (got $initialOpGeneration)" }
    }
    var appId: String = initialAppId
        private set
    var expectedVersion: Int = initialVersion.coerceAtLeast(1)
        private set
    var opGeneration: Long = initialOpGeneration.coerceAtLeast(1L)
        private set

    private val nextToken = AtomicLong(1L)
    private val clientOperationSeq = AtomicLong(1L)
    private val pendingRollbacks = LinkedHashMap<Long, Pair<WidgetOperationFence, () -> Unit>>()

    /** Client-local monotonic UI action sequence (`1, 2, 3...`), kept strictly separate from authoritative core [opGeneration] (`Pass-2 P0 #2`). */
    val latestClientOpId: Long
        get() = (clientOperationSeq.get() - 1L).coerceAtLeast(0L)

    private val kanbanStatusByNode = mutableStateMapOf<String, MutableMap<String, String>>()
    private val kanbanAddedByNode = mutableStateMapOf<String, MutableList<Map<String, Any?>>>()
    private val checklistOverridesByNode = mutableStateMapOf<String, MutableMap<String, Boolean>>()
    private val checklistAddedByNode = mutableStateMapOf<String, MutableList<Map<String, Any?>>>()
    private val sliderOverridesByKey = mutableStateMapOf<String, Float>()
    private val toggleOverridesByKey = mutableStateMapOf<String, Boolean>()
    private val segmentedOverridesByKey = mutableStateMapOf<String, String>()
    private val flashcardStateByNode = mutableStateMapOf<String, FlashcardViewSnapshot>()

    val pendingCount: Int
        get() = pendingRollbacks.size

    fun syncFence(appId: String, version: Int, opGeneration: Long) {
        val cleanApp = appId.trim().ifEmpty { "micro_app" }
        val cleanVer = version.coerceAtLeast(1)
        val cleanGen = opGeneration.coerceAtLeast(1L)
        val switchedApp = this.appId != cleanApp
        this.appId = cleanApp
        this.expectedVersion = cleanVer
        this.opGeneration = cleanGen
        if (switchedApp) {
            pendingRollbacks.clear()
            kanbanStatusByNode.clear()
            kanbanAddedByNode.clear()
            checklistOverridesByNode.clear()
            checklistAddedByNode.clear()
            sliderOverridesByKey.clear()
            toggleOverridesByKey.clear()
            segmentedOverridesByKey.clear()
            flashcardStateByNode.clear()
        }
    }

    fun kanbanStatusOverrides(nodeId: String): MutableMap<String, String> =
        kanbanStatusByNode.getOrPut(nodeId) { mutableStateMapOf() }

    fun kanbanAddedCards(nodeId: String): MutableList<Map<String, Any?>> =
        kanbanAddedByNode.getOrPut(nodeId) { mutableStateListOf() }

    fun checklistOverrides(nodeId: String): MutableMap<String, Boolean> =
        checklistOverridesByNode.getOrPut(nodeId) { mutableStateMapOf() }

    fun checklistAddedItems(nodeId: String): MutableList<Map<String, Any?>> =
        checklistAddedByNode.getOrPut(nodeId) { mutableStateListOf() }

    fun sliderOverride(stateKey: String): Float? = sliderOverridesByKey[stateKey]

    fun toggleOverride(stateKey: String): Boolean? = toggleOverridesByKey[stateKey]

    fun segmentedOverride(stateKey: String): String? = segmentedOverridesByKey[stateKey]

    fun flashcardSnapshot(nodeId: String): FlashcardViewSnapshot =
        flashcardStateByNode.getOrPut(nodeId) { FlashcardViewSnapshot() }

    fun setFlashcardFlipped(nodeId: String, flipped: Boolean) {
        val cur = flashcardSnapshot(nodeId)
        flashcardStateByNode[nodeId] = cur.copy(flipped = flipped)
    }

    private fun registerDispatch(
        actionId: String,
        widgetKind: String,
        inputs: Map<String, Any?>,
        searchQuery: String?,
        activeTab: String?,
        rollback: () -> Unit
    ): PreparedOptimisticWidgetDispatch {
        val clientOpId = clientOperationSeq.getAndIncrement()
        val fence = WidgetOperationFence(
            opGeneration = opGeneration,
            appId = appId,
            expectedVersion = expectedVersion,
            clientOpId = clientOpId
        )
        val canonicalJson = SelfwareCoreJni.buildWidgetActionJson(
            appId = fence.appId,
            actionId = actionId,
            expectedVersion = fence.expectedVersion,
            opGeneration = fence.opGeneration,
            widgetKind = widgetKind,
            inputs = inputs,
            searchQuery = searchQuery,
            activeTab = activeTab,
            clientOpId = clientOpId
        )
        val token = nextToken.getAndIncrement()
        pendingRollbacks[token] = fence to rollback
        return PreparedOptimisticWidgetDispatch(
            dispatchToken = token,
            fence = fence,
            actionId = actionId,
            widgetKind = widgetKind,
            canonicalActionJson = canonicalJson
        )
    }

    fun stageKanbanMove(
        nodeId: String,
        cardId: String,
        previousLane: String?,
        nextLane: String,
        statusField: String,
        actionId: String,
        searchQuery: String? = null,
        activeTab: String? = null
    ): PreparedOptimisticWidgetDispatch {
        val statusMap = kanbanStatusOverrides(nodeId)
        val hadOverride = statusMap.containsKey(cardId)
        val priorOverride = statusMap[cardId]
        val inputs = mapOf("id" to cardId, "status_field" to statusField, statusField to nextLane)
        val prepared = registerDispatch(
            actionId = actionId,
            widgetKind = "KanbanBoard",
            inputs = inputs,
            searchQuery = searchQuery,
            activeTab = activeTab
        ) {
            if (hadOverride && priorOverride != null) {
                statusMap[cardId] = priorOverride
            } else {
                statusMap.remove(cardId)
            }
        }
        statusMap[cardId] = nextLane
        return prepared
    }

    fun stageKanbanQuickAdd(
        nodeId: String,
        title: String,
        lane: String,
        titleField: String,
        statusField: String,
        actionId: String,
        searchQuery: String? = null,
        activeTab: String? = null
    ): PreparedOptimisticWidgetDispatch {
        val trimmed = title.trim()
        val addedList = kanbanAddedCards(nodeId)
        val localCardId = "local-${nextToken.get()}"
        val cardRecord: Map<String, Any?> = mapOf(
            "id" to localCardId,
            titleField to trimmed,
            statusField to lane
        )
        val inputs = mapOf(
            titleField to trimmed,
            statusField to lane
        )
        val prepared = registerDispatch(
            actionId = actionId,
            widgetKind = "KanbanBoard",
            inputs = inputs,
            searchQuery = searchQuery,
            activeTab = activeTab
        ) {
            addedList.removeAll { it["id"] == localCardId }
        }
        addedList.add(cardRecord)
        return prepared
    }

    fun stageChecklistToggle(
        nodeId: String,
        itemId: String,
        previousChecked: Boolean,
        nextChecked: Boolean,
        checkedField: String,
        actionId: String,
        searchQuery: String? = null,
        activeTab: String? = null
    ): PreparedOptimisticWidgetDispatch {
        val overrides = checklistOverrides(nodeId)
        val hadPrior = overrides.containsKey(itemId)
        val priorVal = overrides[itemId]
        val inputs = mapOf(
            "id" to itemId,
            "item_id" to itemId,
            checkedField to nextChecked
        )
        val prepared = registerDispatch(
            actionId = actionId,
            widgetKind = "Checklist",
            inputs = inputs,
            searchQuery = searchQuery,
            activeTab = activeTab
        ) {
            if (hadPrior && priorVal != null) {
                overrides[itemId] = priorVal
            } else {
                overrides[itemId] = previousChecked
                overrides.remove(itemId)
            }
        }
        overrides[itemId] = nextChecked
        return prepared
    }

    fun stageChecklistQuickAdd(
        nodeId: String,
        label: String,
        labelField: String,
        checkedField: String,
        actionId: String,
        searchQuery: String? = null,
        activeTab: String? = null
    ): PreparedOptimisticWidgetDispatch {
        val trimmed = label.trim()
        val added = checklistAddedItems(nodeId)
        val localId = "chk-local-${nextToken.get()}"
        val itemMap: Map<String, Any?> = mapOf(
            "id" to localId,
            labelField to trimmed,
            checkedField to false
        )
        val inputs = mapOf(
            labelField to trimmed,
            checkedField to false
        )
        val prepared = registerDispatch(
            actionId = actionId,
            widgetKind = "Checklist",
            inputs = inputs,
            searchQuery = searchQuery,
            activeTab = activeTab
        ) {
            added.removeAll { it["id"] == localId }
        }
        added.add(itemMap)
        return prepared
    }

    fun stageSliderCommit(
        stateKey: String,
        previousValue: Float,
        nextValue: Float,
        actionId: String,
        baseInputs: Map<String, Any?> = emptyMap(),
        onRestoreExternalState: ((String, String) -> Unit)? = null
    ): PreparedOptimisticWidgetDispatch {
        val hadPrior = sliderOverridesByKey.containsKey(stateKey)
        val priorVal = sliderOverridesByKey[stateKey]
        val inputs = baseInputs.toMutableMap().apply {
            put(stateKey, nextValue.toDouble())
        }
        val prepared = registerDispatch(
            actionId = actionId,
            widgetKind = "Slider",
            inputs = inputs,
            searchQuery = null,
            activeTab = null
        ) {
            if (hadPrior && priorVal != null) {
                sliderOverridesByKey[stateKey] = priorVal
            } else {
                sliderOverridesByKey[stateKey] = previousValue
            }
            onRestoreExternalState?.invoke(stateKey, formatCompactDouble(previousValue.toDouble()))
        }
        sliderOverridesByKey[stateKey] = nextValue
        return prepared
    }

    fun stageToggleChange(
        stateKey: String,
        previousChecked: Boolean,
        nextChecked: Boolean,
        actionId: String,
        baseInputs: Map<String, Any?> = emptyMap(),
        onRestoreExternalState: ((String, String) -> Unit)? = null
    ): PreparedOptimisticWidgetDispatch {
        val hadPrior = toggleOverridesByKey.containsKey(stateKey)
        val priorVal = toggleOverridesByKey[stateKey]
        val inputs = baseInputs.toMutableMap().apply {
            put(stateKey, nextChecked)
        }
        val prepared = registerDispatch(
            actionId = actionId,
            widgetKind = "Toggle",
            inputs = inputs,
            searchQuery = null,
            activeTab = null
        ) {
            if (hadPrior && priorVal != null) {
                toggleOverridesByKey[stateKey] = priorVal
            } else {
                toggleOverridesByKey.remove(stateKey)
            }
            onRestoreExternalState?.invoke(stateKey, if (previousChecked) "true" else "false")
        }
        toggleOverridesByKey[stateKey] = nextChecked
        return prepared
    }

    fun stageSegmentedSelection(
        stateKey: String,
        previousOption: String,
        nextOption: String,
        actionId: String,
        baseInputs: Map<String, Any?> = emptyMap(),
        onRestoreExternalState: ((String, String) -> Unit)? = null
    ): PreparedOptimisticWidgetDispatch {
        val hadPrior = segmentedOverridesByKey.containsKey(stateKey)
        val priorVal = segmentedOverridesByKey[stateKey]
        val inputs = baseInputs.toMutableMap().apply {
            put(stateKey, nextOption)
        }
        val prepared = registerDispatch(
            actionId = actionId,
            widgetKind = "SegmentedControl",
            inputs = inputs,
            searchQuery = null,
            activeTab = null
        ) {
            if (hadPrior && priorVal != null) {
                segmentedOverridesByKey[stateKey] = priorVal
            } else {
                segmentedOverridesByKey.remove(stateKey)
            }
            onRestoreExternalState?.invoke(stateKey, previousOption)
        }
        segmentedOverridesByKey[stateKey] = nextOption
        return prepared
    }

    fun stageFlashcardReview(
        nodeId: String,
        cardId: String,
        grade: Int,
        gradeLabel: String,
        deckSize: Int,
        actionId: String,
        searchQuery: String? = null,
        activeTab: String? = null,
        record: Map<String, Any?> = emptyMap(),
        stabilityField: String = "stability_days",
        difficultyField: String = "difficulty",
        nowUnixMs: Long = System.currentTimeMillis(),
        appState: Map<String, String> = emptyMap(),
        renderedStateValues: Map<String, Any?> = emptyMap(),
        dueField: String = "due_day",
        repsField: String = "reps",
        lapsesField: String = "lapses"
    ): PreparedOptimisticWidgetDispatch {
        val prior = flashcardSnapshot(nodeId)
        val inputs = buildCanonicalFsrs5ReviewInputs(
            cardId = cardId,
            grade = grade,
            record = record,
            stabilityField = stabilityField,
            difficultyField = difficultyField,
            nowUnixMs = nowUnixMs,
            appState = appState,
            renderedStateValues = renderedStateValues,
            dueField = dueField,
            repsField = repsField,
            lapsesField = lapsesField
        )
        val prepared = registerDispatch(
            actionId = actionId,
            widgetKind = "FlashcardDeck",
            inputs = inputs,
            searchQuery = searchQuery,
            activeTab = activeTab
        ) {
            flashcardStateByNode[nodeId] = prior
        }
        val nextIdx = if (deckSize > 1) ((prior.currentIndex % deckSize) + 1) % deckSize else 0
        flashcardStateByNode[nodeId] = FlashcardViewSnapshot(
            currentIndex = nextIdx,
            flipped = false,
            lastGradeText = "$gradeLabel ($grade)"
        )
        return prepared
    }

    fun reconcileCompletion(
        dispatchToken: Long,
        dispatchSucceeded: Boolean,
        completedOpGeneration: Long = opGeneration,
        completedAppId: String? = appId,
        completedVersion: Int? = expectedVersion
    ): Boolean {
        val entry = pendingRollbacks.remove(dispatchToken) ?: return dispatchSucceeded
        val (fence, rollback) = entry
        val fenceAccepted = fence.acceptsCompletion(
            currentGeneration = completedOpGeneration,
            activeAppId = completedAppId,
            currentVersion = completedVersion
        )
        if (!dispatchSucceeded || !fenceAccepted) {
            rollback.invoke()
            return false
        }
        return true
    }

    fun rollbackDispatch(dispatchToken: Long): Boolean {
        val entry = pendingRollbacks.remove(dispatchToken) ?: return false
        entry.second.invoke()
        return true
    }

    fun rollbackAllPending(): Int {
        if (pendingRollbacks.isEmpty()) return 0
        val entries = pendingRollbacks.values.toList().asReversed()
        pendingRollbacks.clear()
        entries.forEach { (_, rollback) -> rollback.invoke() }
        return entries.size
    }

    fun clearCommittedOverridesIfIdle(): Boolean {
        if (pendingRollbacks.isNotEmpty()) {
            return false
        }
        kanbanStatusByNode.values.forEach { it.clear() }
        kanbanAddedByNode.values.forEach { it.clear() }
        checklistOverridesByNode.values.forEach { it.clear() }
        checklistAddedByNode.values.forEach { it.clear() }
        sliderOverridesByKey.clear()
        toggleOverridesByKey.clear()
        segmentedOverridesByKey.clear()
        return true
    }

    fun acknowledgeServerStateSync() {
        // Never wipe in-flight pendingRollbacks tokens when concurrent widget actions are still in flight (`P1 #6`).
        clearCommittedOverridesIfIdle()
    }
}

/**
 * Progressive "Liquid Substrate" spring-bloom entrance (`opacity 0 -> 1`, `scale 0.95 -> 1.0`,
 * `offsetY 10dp -> 0`, capped stagger `<= 280 ms`), keyed by bundle version + node ID.
 */
@Composable
private fun LiquidMaterializeBox(
    materializationKey: String,
    siblingIndex: Int,
    reduceMotion: Boolean,
    thermalThrottled: Boolean,
    modifier: Modifier = Modifier,
    content: @Composable () -> Unit
) {
    val calmMode = reduceMotion || thermalThrottled
    val progress = remember(materializationKey, calmMode) {
        Animatable(if (calmMode) 1f else 0f)
    }

    LaunchedEffect(materializationKey, calmMode) {
        if (calmMode) {
            progress.snapTo(1f)
        } else {
            val delayMs = LiquidSubstrateMotion.staggerDelayMs(
                index = siblingIndex,
                reduceMotion = reduceMotion,
                thermalThrottled = thermalThrottled
            )
            if (delayMs > 0) {
                delay(delayMs.toLong())
            }
            progress.animateTo(
                targetValue = 1f,
                animationSpec = spring(
                    dampingRatio = 0.82f,
                    stiffness = Spring.StiffnessMediumLow
                )
            )
        }
    }

    val density = LocalDensity.current
    val initialScale = LiquidSubstrateMotion.entranceInitialScale(reduceMotion, thermalThrottled)
    val initialOffsetPx = with(density) {
        LiquidSubstrateMotion.entranceOffsetYDp(reduceMotion, thermalThrottled).dp.toPx()
    }
    val p = progress.value.coerceIn(0f, 1f)

    Box(
        modifier = modifier.graphicsLayer {
            alpha = if (calmMode) 1f else p
            val s = initialScale + (1f - initialScale) * p
            scaleX = s
            scaleY = s
            translationY = initialOffsetPx * (1f - p)
        }
    ) {
        content()
    }
}

/**
 * Encrypted `RECORDS` pill with a crisp 550 ms emerald SWMV lock-shimmer border ripple
 * whenever an encrypted vault write increments [totalRecords].
 */
@Composable
private fun VaultSealRecordsBadge(
    totalRecords: Int,
    reduceMotion: Boolean,
    thermalThrottled: Boolean,
    modifier: Modifier = Modifier
) {
    val calmMode = reduceMotion || thermalThrottled
    var lastSeenCount by remember { mutableIntStateOf(totalRecords) }
    var shimmerActive by remember { mutableStateOf(false) }
    val shimmerSweep = remember { Animatable(0f) }

    LaunchedEffect(totalRecords) {
        val prev = lastSeenCount
        lastSeenCount = totalRecords
        if (totalRecords > prev) {
            shimmerActive = true
            val duration = LiquidSubstrateMotion.VAULT_SEAL_SHIMMER_DURATION_MS
            if (calmMode) {
                delay(duration.toLong())
            } else {
                shimmerSweep.snapTo(0f)
                shimmerSweep.animateTo(
                    targetValue = 1f,
                    animationSpec = tween(durationMillis = duration, easing = FastOutSlowInEasing)
                )
            }
            shimmerActive = false
        }
    }

    val shape = RoundedCornerShape(6.dp)
    val baseColor = if (shimmerActive) SelfwareColors.StatusVerified else SelfwareColors.StatusInfo
    val textColor = when {
        shimmerActive && !SelfwareColors.IsDark -> Color(0xFF065F46)
        else -> baseColor
    }
    val bgAlpha = when {
        shimmerActive -> 0.22f
        SelfwareColors.IsDark -> 0.14f
        else -> 0.06f
    }
    val borderBrush = if (shimmerActive && !calmMode) {
        val x = shimmerSweep.value * 240f
        Brush.linearGradient(
            colors = listOf(
                SelfwareColors.StatusVerified.copy(alpha = 0.35f),
                SelfwareColors.StatusVerified,
                Color.White.copy(alpha = 0.9f),
                SelfwareColors.StatusVerified,
                SelfwareColors.StatusVerified.copy(alpha = 0.35f)
            ),
            start = Offset(x - 100f, 0f),
            end = Offset(x + 80f, 60f)
        )
    } else {
        Brush.linearGradient(
            colors = listOf(
                baseColor.copy(alpha = if (shimmerActive) 0.92f else 0.45f),
                baseColor.copy(alpha = if (shimmerActive) 0.92f else 0.45f)
            )
        )
    }

    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
        modifier = modifier
            .background(baseColor.copy(alpha = bgAlpha), shape)
            .border(BorderStroke(if (shimmerActive) 1.6.dp else 1.dp, borderBrush), shape)
            .padding(horizontal = 8.dp, vertical = 4.dp)
            .semantics { contentDescription = "Encrypted vault records: $totalRecords" }
    ) {
        if (shimmerActive) {
            Icon(
                imageVector = Icons.Default.Lock,
                contentDescription = null,
                tint = textColor,
                modifier = Modifier.size(12.dp)
            )
        }
        Text(
            text = "$totalRecords RECORDS",
            color = textColor,
            fontFamily = FontFamily.Monospace,
            fontWeight = FontWeight.SemiBold,
            fontSize = 11.sp
        )
    }
}

/** Formats the honest measured JEPA encoder-only badge (`JEPA · <N>µs · 0 tok`). */
fun formatJepaLatencyBadgeLabel(report: JepaPredictionReport): String =
    "JEPA · ${report.encoderLatencyUs}µs · ${report.generatedTokens} tok"

/**
 * Compact non-intrusive `<100 µs` encoder-only JEPA next-step suggestion chips bar.
 */
@Composable
fun JepaNextStepChipsBar(
    report: JepaPredictionReport,
    accentColor: Color,
    onSelectSuggestion: (JepaNextStepSuggestion) -> Unit,
    modifier: Modifier = Modifier
) {
    if (report.suggestions.isEmpty()) return
    val view = LocalView.current
    val badgeText = formatJepaLatencyBadgeLabel(report)
    Row(
        modifier = modifier
            .fillMaxWidth()
            .testTag("jepa_next_step_chips_bar")
            .horizontalScroll(rememberScrollState()),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Text(
            text = badgeText,
            style = SelfwareTypography.MonoBadge,
            color = SelfwareColors.StatusVerified,
            modifier = Modifier
                .testTag("jepa_latency_badge")
                .background(SelfwareColors.StatusVerified.copy(alpha = 0.14f), RoundedCornerShape(999.dp))
                .border(BorderStroke(1.dp, SelfwareColors.StatusVerified.copy(alpha = 0.45f)), RoundedCornerShape(999.dp))
                .padding(horizontal = 10.dp, vertical = 5.dp)
                .semantics { contentDescription = "JEPA next-step predictor latency: $badgeText" }
        )

        report.suggestions.forEach { suggestion ->
            AssistChip(
                onClick = {
                    SelfwareHaptics.tap(view)
                    onSelectSuggestion(suggestion)
                },
                label = {
                    Text(
                        text = suggestion.chipLabel,
                        style = SelfwareTypography.MonoBadge,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                },
                colors = AssistChipDefaults.assistChipColors(
                    containerColor = SelfwareColors.PanelAlt,
                    labelColor = SelfwareColors.TextPrimary
                ),
                border = BorderStroke(1.dp, accentColor.copy(alpha = 0.45f)),
                modifier = Modifier
                    .m3TouchTarget()
                    .testTag("jepa_next_step_chip_${suggestion.id}")
            )
        }
    }
}

/**
 * Native Material 3 Jetpack Compose renderer for versioned declarative `MicroAppBundle` trees.
 * Renders all 28 `UiNodeKind` primitives natively (zero WebView / zero dynamic code execution),
 * morphs accent colors via `bundle.accentHex` / `renderedState.accentHex`, adapts layout templates
 * and responsive `Grid` / `HStack` across viewports, enforces 48dp touch targets, and reconciles
 * optimistic widget state across fenced dispatches.
 */
@OptIn(ExperimentalComposeUiApi::class, ExperimentalLayoutApi::class)
@Composable
fun SubstrateRenderer(
    bundle: MicroAppBundle,
    appState: Map<String, String>,
    onStateChanged: (String, String) -> Unit,
    onDispatchAction: SubstrateActionDispatcher,
    onVoicePrompt: (String) -> Unit,
    onRollback: (String) -> Unit,
    modifier: Modifier = Modifier,
    onCustomize: (() -> Unit)? = null,
    renderedState: RenderedAppState? = bundle.renderedState,
    inferenceMode: InferenceMode = InferenceMode.OFFLINE_DETERMINISTIC,
    computeBackend: String? = null,
    reduceMotion: Boolean = false,
    thermalThrottled: Boolean = false,
    viewportMetrics: ViewportMetrics = LocalViewportMetrics.current,
    jepaReport: JepaPredictionReport? = null,
    onJepaSuggestionSelected: ((JepaNextStepSuggestion) -> Unit)? = null,
    opGeneration: Long = design.selfware.substrate.bridge.SelfwareSubstrateClient.activeLiveClientOrNull()?.currentRuntimeOpGeneration ?: 1L,
    rollbackSignal: Int = 0,
    optimisticReconciler: WidgetOptimisticStateReconciler? = null,
    fenceController: SubstrateDispatchFenceController? = null,
    onFencedDispatchAction: ((
        token: SubstrateOperationFenceToken,
        actionId: String,
        inputs: Map<String, Any?>,
        searchQuery: String?,
        activeTab: String?
    ) -> Result<ActionDispatchResult>)? = null,
    onDispatchWidgetAction: SubstrateWidgetActionDispatcher? = null,
    onDispatchPreparedWidgetAction: SubstratePreparedWidgetActionDispatcher? = null
) {
    val view = LocalView.current
    val effectiveState = renderedState ?: bundle.renderedState
    val effectiveVersionInt = (effectiveState?.version ?: bundle.version).coerceAtLeast(1)
    val effectiveVersionLong = effectiveVersionInt.toLong()
    val effectiveFence = fenceController ?: remember(bundle.appId) {
        SubstrateDispatchFenceController(bundle.appId, effectiveVersionLong)
    }
    LaunchedEffect(bundle.appId, effectiveVersionLong) {
        effectiveFence.updateActiveContext(bundle.appId, effectiveVersionLong)
    }
    var lastDispatchErrorBanner by remember(bundle.appId, effectiveVersionInt) { mutableStateOf<String?>(null) }
    val fenceSession = remember(effectiveFence, bundle.appId, effectiveVersionLong, opGeneration, onFencedDispatchAction) {
        RendererDispatchFenceSession(
            controller = effectiveFence,
            appId = bundle.appId,
            expectedVersion = effectiveVersionLong,
            opGeneration = opGeneration,
            onFencedDispatch = onFencedDispatchAction,
            onReportDispatchError = { msg -> lastDispatchErrorBanner = msg }
        )
    }

    val reconciler = optimisticReconciler ?: remember(bundle.appId) {
        WidgetOptimisticStateReconciler(
            initialAppId = bundle.appId,
            initialVersion = effectiveVersionInt,
            initialOpGeneration = opGeneration
        )
    }
    reconciler.syncFence(bundle.appId, effectiveVersionInt, opGeneration)
    LaunchedEffect(rollbackSignal) {
        if (rollbackSignal > 0) {
            reconciler.rollbackAllPending()
        }
    }
    var lastSeenRenderedState by remember(bundle.appId) { mutableStateOf(effectiveState) }
    LaunchedEffect(effectiveState) {
        if (effectiveState != null && effectiveState !== lastSeenRenderedState) {
            lastSeenRenderedState = effectiveState
            reconciler.clearCommittedOverridesIfIdle()
        }
    }

    val accentColor = parseHexColorOrAccent(effectiveState?.accentHex ?: bundle.accentHex)
    val searchQueries = remember(bundle.appId) { mutableStateMapOf<String, String>() }
    val activeTabs = remember(bundle.appId) { mutableStateMapOf<String, String>() }
    val bundleVersionKey = "${bundle.appId}-v${bundle.version}"
    val safeArea = viewportMetrics.safeArea.sanitized()
    val horizontalPad = when (viewportMetrics.viewportClass) {
        ViewportClass.COMPACT, ViewportClass.FLAGSHIP -> 16f
        ViewportClass.FOLDABLE, ViewportClass.TABLET -> 24f
    }
    val templateSpec = (effectiveState?.layoutTemplate ?: bundle.layoutTemplate)
        ?.resolveSpec(viewportMetrics.viewportClass)

    Box(
        modifier = modifier
            .semantics { testTagsAsResourceId = true }
            .fillMaxWidth()
            .imePadding()
            .padding(top = safeArea.top.dp)
            .clipToBounds(),
        contentAlignment = Alignment.TopCenter
    ) {
        val maxW = templateSpec?.maxContentWidth
        val columnModifier = Modifier
            .let { base -> if (maxW != null) base.widthIn(max = maxW.dp) else base }
            .fillMaxWidth()
            .testTag("substrate_renderer_root")
            .verticalScroll(rememberScrollState())
            .padding(
                start = (safeArea.leading + horizontalPad).dp,
                end = (safeArea.trailing + horizontalPad).dp,
                top = 16.dp,
                bottom = (safeArea.bottom + 92f).dp
            )

        Column(
            modifier = columnModifier,
            verticalArrangement = Arrangement.spacedBy((templateSpec?.spacing ?: 14f).dp)
        ) {
            // Header banner with dynamic accent indicator, honest inference badge & atomic rollback
            Card(
                colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
                border = BorderStroke(1.dp, accentColor.copy(alpha = 0.5f)),
                shape = RoundedCornerShape(SelfwareMetrics.CardRadius),
                modifier = Modifier.fillMaxWidth()
            ) {
                Column(
                    modifier = Modifier.padding(12.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            modifier = Modifier.weight(1f)
                        ) {
                            Box(
                                modifier = Modifier
                                    .size(10.dp)
                                    .background(accentColor, CircleShape)
                            )
                            Text(
                                text = bundle.name,
                                style = MaterialTheme.typography.titleMedium,
                                color = SelfwareColors.TextPrimary,
                                fontWeight = FontWeight.SemiBold,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis
                            )
                        }
                        HonestStatusBadge("v${bundle.version}", HonestStatusLevel.INFO)
                    }

                    if (bundle.summary.isNotEmpty()) {
                        Text(
                            text = bundle.summary,
                            style = MaterialTheme.typography.bodySmall,
                            color = SelfwareColors.TextSecondary
                        )
                    }

                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        FlowRow(
                            modifier = Modifier.weight(1f),
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                            verticalArrangement = Arrangement.spacedBy(6.dp)
                        ) {
                            HonestStatusBadge(
                                label = InferenceMode.formatComputeBadge(inferenceMode, computeBackend),
                                level = if (inferenceMode == InferenceMode.NEURAL_LIVE) HonestStatusLevel.VERIFIED else HonestStatusLevel.PARTIAL,
                                modifier = Modifier.align(Alignment.CenterVertically)
                            )
                            val totalRecords = effectiveState?.recordCounts?.values?.sum() ?: 0
                            if (totalRecords > 0) {
                                VaultSealRecordsBadge(
                                    totalRecords = totalRecords,
                                    reduceMotion = reduceMotion,
                                    thermalThrottled = thermalThrottled,
                                    modifier = Modifier.align(Alignment.CenterVertically)
                                )
                            }
                        }

                        if (onCustomize != null) {
                            TextButton(
                                onClick = {
                                    SelfwareHaptics.tap(view)
                                    onCustomize()
                                },
                                modifier = Modifier
                                    .m3TouchTarget()
                                    .testTag("renderer_customize_button")
                                    .semantics {
                                        contentDescription = "Customize ${bundle.name} directly"
                                    }
                            ) {
                                Icon(
                                    imageVector = Icons.Default.Tune,
                                    contentDescription = null,
                                    tint = accentColor,
                                    modifier = Modifier.size(16.dp)
                                )
                                Spacer(Modifier.width(4.dp))
                                Text(
                                    text = "Customize",
                                    color = accentColor,
                                    fontFamily = FontFamily.Monospace,
                                    fontSize = 11.sp
                                )
                            }
                        }

                        if (bundle.canRollback) {
                            val prevVersion = bundle.previousVersions.lastOrNull() ?: max(1, bundle.version - 1)
                            TextButton(
                                onClick = {
                                    SelfwareHaptics.tap(view)
                                    onRollback(bundle.appId)
                                },
                                modifier = Modifier
                                    .m3TouchTarget()
                                    .semantics {
                                        contentDescription = "Undo or rollback ${bundle.name} to version $prevVersion"
                                    }
                            ) {
                                Icon(
                                    imageVector = Icons.AutoMirrored.Filled.Undo,
                                    contentDescription = null,
                                    tint = accentColor,
                                    modifier = Modifier.size(16.dp)
                                )
                                Spacer(Modifier.width(4.dp))
                                Text(
                                    text = "Undo v$prevVersion",
                                    color = accentColor,
                                    fontFamily = FontFamily.Monospace,
                                    fontSize = 11.sp
                                )
                            }
                        }
                    }
                }
            }

            if (jepaReport != null && jepaReport.suggestions.isNotEmpty() && onJepaSuggestionSelected != null) {
                JepaNextStepChipsBar(
                    report = jepaReport,
                    accentColor = accentColor,
                    onSelectSuggestion = onJepaSuggestionSelected
                )
            }

            val searchFilterFields = remember(bundle.appId, bundle.version, bundle.ui) {
                collectSearchFilterFields(bundle.ui)
            }
            lastDispatchErrorBanner?.let { errMsg ->
                HonestStatusBadge(
                    label = "DISPATCH ROLLED BACK · $errMsg",
                    level = HonestStatusLevel.BLOCKED,
                    modifier = Modifier.testTag("renderer_dispatch_rollback_badge")
                )
            }
            val splitRatio = templateSpec?.splitDetailRatio
            val canSplitRoot = bundle.ui.kind == UiNodeKind.VStack || bundle.ui.kind == UiNodeKind.HStack
            CompositionLocalProvider(
                LocalSearchFilterFields provides searchFilterFields,
                LocalSubstrateDispatchFence provides fenceSession,
                LocalPreparedWidgetActionDispatcher provides onDispatchPreparedWidgetAction
            ) {
                if (splitRatio != null && canSplitRoot && bundle.ui.children.size >= 2) {
                    Row(
                        modifier = Modifier
                            .then(widgetAccessibilityModifier(bundle.ui))
                            .fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(templateSpec.spacing.dp),
                        verticalAlignment = Alignment.Top
                    ) {
                        Box(modifier = Modifier.weight(splitRatio)) {
                            UiNodeRenderer(
                                node = bundle.ui.children.first(),
                                depth = 0,
                                accentColor = accentColor,
                                renderedState = effectiveState,
                                appState = appState,
                                searchQueries = searchQueries,
                                activeTabs = activeTabs,
                                onStateChanged = onStateChanged,
                                onDispatchAction = onDispatchAction,
                                onVoicePrompt = onVoicePrompt,
                                siblingIndex = 0,
                                bundleVersionKey = bundleVersionKey,
                                reduceMotion = reduceMotion,
                                thermalThrottled = thermalThrottled,
                                viewportMetrics = viewportMetrics,
                                optimisticReconciler = reconciler,
                                onDispatchWidgetAction = onDispatchWidgetAction
                            )
                        }
                        Column(
                            modifier = Modifier.weight(1f - splitRatio),
                            verticalArrangement = Arrangement.spacedBy(templateSpec.spacing.dp)
                        ) {
                            bundle.ui.children.drop(1).forEachIndexed { idx, detailNode ->
                                UiNodeRenderer(
                                    node = detailNode,
                                    depth = 0,
                                    accentColor = accentColor,
                                    renderedState = effectiveState,
                                    appState = appState,
                                    searchQueries = searchQueries,
                                    activeTabs = activeTabs,
                                    onStateChanged = onStateChanged,
                                    onDispatchAction = onDispatchAction,
                                    onVoicePrompt = onVoicePrompt,
                                    siblingIndex = idx + 1,
                                    bundleVersionKey = bundleVersionKey,
                                    reduceMotion = reduceMotion,
                                    thermalThrottled = thermalThrottled,
                                    viewportMetrics = viewportMetrics,
                                    optimisticReconciler = reconciler,
                                    onDispatchWidgetAction = onDispatchWidgetAction
                                )
                            }
                        }
                    }
                } else {
                    UiNodeRenderer(
                        node = bundle.ui,
                        depth = 0,
                        accentColor = accentColor,
                        renderedState = effectiveState,
                        appState = appState,
                        searchQueries = searchQueries,
                        activeTabs = activeTabs,
                        onStateChanged = onStateChanged,
                        onDispatchAction = onDispatchAction,
                        onVoicePrompt = onVoicePrompt,
                        siblingIndex = 0,
                        bundleVersionKey = bundleVersionKey,
                        reduceMotion = reduceMotion,
                        thermalThrottled = thermalThrottled,
                        viewportMetrics = viewportMetrics,
                        optimisticReconciler = reconciler,
                        onDispatchWidgetAction = onDispatchWidgetAction
                    )
                }
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun UiNodeRenderer(
    node: UiNode,
    depth: Int,
    accentColor: Color,
    renderedState: RenderedAppState?,
    appState: Map<String, String>,
    searchQueries: MutableMap<String, String>,
    activeTabs: MutableMap<String, String>,
    onStateChanged: (String, String) -> Unit,
    onDispatchAction: SubstrateActionDispatcher,
    onVoicePrompt: (String) -> Unit,
    siblingIndex: Int = 0,
    bundleVersionKey: String = "",
    reduceMotion: Boolean = false,
    thermalThrottled: Boolean = false,
    viewportMetrics: ViewportMetrics = LocalViewportMetrics.current,
    optimisticReconciler: WidgetOptimisticStateReconciler? = null,
    onDispatchWidgetAction: SubstrateWidgetActionDispatcher? = null,
    onDispatchPreparedWidgetAction: SubstratePreparedWidgetActionDispatcher? = LocalPreparedWidgetActionDispatcher.current
) {
    if (depth > MAX_RENDER_DEPTH) {
        HonestStatusBadge("MAX TREE DEPTH EXCEEDED", HonestStatusLevel.BLOCKED)
        return
    }

    val nodeAccent = if (!node.accentHex.isNullOrBlank()) parseHexColorOrAccent(node.accentHex, accentColor) else accentColor
    val nodeMaterializationKey = "$bundleVersionKey::${node.id}"
    val searchFilterFields = LocalSearchFilterFields.current
    val fenceSession = LocalSubstrateDispatchFence.current
    val widgetModifier = widgetAccessibilityModifier(node)

    fun dispatchWithContext(
        actionId: String,
        inputs: Map<String, Any?>,
        searchQueryOverride: String? = null,
        activeTabOverride: String? = null,
        widgetKind: String = node.kind.wireName,
        optimisticStateKey: String? = null,
        previousStateValue: String? = null,
        optimisticChecklistItemId: String? = null,
        previousChecklistChecked: Boolean? = null,
        onLocalRollback: ((String?) -> Unit)? = null,
        preparedDispatch: PreparedOptimisticWidgetDispatch? = null
    ) {
        val currentQuery = searchQueryOverride ?: searchQueries.values.firstOrNull { it.isNotEmpty() }
        val currentTab = activeTabOverride ?: activeTabs.values.firstOrNull() ?: renderedState?.activeTabId
        // Deterministically validate & construct canonical ActionDispatchRequest JSON (`P1 #7` & `P2 #10c`),
        // requiring real expectedVersion and live opGeneration (no `?: 1` or `?: 1L` defaults).
        val resolvedAppId = preparedDispatch?.fence?.appId ?: optimisticReconciler?.appId ?: fenceSession?.appId
            ?: error("UiNodeRenderer dispatch requires an active appId from optimisticReconciler or fenceSession")
        val resolvedExpectedVersion = preparedDispatch?.fence?.expectedVersion ?: optimisticReconciler?.expectedVersion ?: fenceSession?.expectedVersion?.toInt()
            ?: error("UiNodeRenderer dispatch requires real expectedVersion from optimisticReconciler or fenceSession")
        val resolvedOpGeneration = preparedDispatch?.fence?.opGeneration ?: optimisticReconciler?.opGeneration ?: fenceSession?.opGeneration
            ?: error("UiNodeRenderer dispatch requires live opGeneration from optimisticReconciler or fenceSession")
        SelfwareCoreJni.buildWidgetActionJson(
            appId = resolvedAppId,
            actionId = actionId,
            expectedVersion = resolvedExpectedVersion,
            opGeneration = resolvedOpGeneration,
            widgetKind = widgetKind,
            inputs = inputs,
            searchQuery = currentQuery,
            activeTab = currentTab,
            clientOpId = preparedDispatch?.fence?.clientOpId
        )
        val session = fenceSession
        if (session == null) {
            if (onDispatchPreparedWidgetAction != null) {
                onDispatchPreparedWidgetAction(
                    actionId,
                    widgetKind,
                    inputs,
                    currentQuery,
                    currentTab,
                    preparedDispatch,
                    optimisticReconciler
                )
            } else if (onDispatchWidgetAction != null) {
                onDispatchWidgetAction(actionId, widgetKind, inputs, currentQuery, currentTab)
            } else {
                onDispatchAction(actionId, inputs, currentQuery, currentTab)
            }
            return
        }
        val token = session.controller.beginFencedOperation(
            appId = session.appId,
            expectedVersion = session.expectedVersion,
            stateKey = optimisticStateKey,
            previousStateValue = previousStateValue,
            hadPreviousStateKey = previousStateValue != null,
            checklistItemId = optimisticChecklistItemId,
            previousChecked = previousChecklistChecked,
            hadPreviousChecklistOverride = previousChecklistChecked != null
        )
        val fencedHandler = session.onFencedDispatch
        try {
            if (fencedHandler != null) {
                val res = fencedHandler(token, actionId, inputs, currentQuery, currentTab)
                val failedMsg = when {
                    res.isFailure -> res.exceptionOrNull()?.message ?: "dispatch failed"
                    res.getOrNull()?.ok == false -> res.getOrNull()?.error ?: "action rejected"
                    else -> null
                }
                if (failedMsg != null) {
                    session.controller.rollbackOnDispatchFailure(
                        token = token,
                        onRestoreStateValue = { k, prev ->
                            onStateChanged(k, prev.orEmpty())
                            onLocalRollback?.invoke(prev)
                        },
                        onRestoreChecklistOverride = { _, _, _ ->
                            onLocalRollback?.invoke(null)
                        }
                    )
                    if (preparedDispatch != null) {
                        optimisticReconciler?.reconcileCompletion(
                            dispatchToken = preparedDispatch.dispatchToken,
                            dispatchSucceeded = false,
                            completedOpGeneration = resolvedOpGeneration,
                            completedAppId = resolvedAppId,
                            completedVersion = resolvedExpectedVersion
                        )
                    } else {
                        optimisticReconciler?.rollbackAllPending()
                    }
                    session.onReportDispatchError(failedMsg)
                } else {
                    session.controller.tryCommitCompletion(token, res.getOrNull()?.renderedState)
                    if (preparedDispatch != null) {
                        optimisticReconciler?.reconcileCompletion(
                            dispatchToken = preparedDispatch.dispatchToken,
                            dispatchSucceeded = true,
                            completedOpGeneration = resolvedOpGeneration,
                            completedAppId = resolvedAppId,
                            completedVersion = resolvedExpectedVersion
                        )
                    }
                    session.onReportDispatchError(null)
                }
            } else {
                if (onDispatchPreparedWidgetAction != null) {
                    onDispatchPreparedWidgetAction(
                        actionId,
                        widgetKind,
                        inputs,
                        currentQuery,
                        currentTab,
                        preparedDispatch,
                        optimisticReconciler
                    )
                } else if (onDispatchWidgetAction != null) {
                    onDispatchWidgetAction(actionId, widgetKind, inputs, currentQuery, currentTab)
                } else {
                    onDispatchAction(actionId, inputs, currentQuery, currentTab)
                }
                session.controller.tryCommitCompletion(token, null)
                session.onReportDispatchError(null)
            }
        } catch (err: Throwable) {
            session.controller.rollbackOnDispatchFailure(
                token = token,
                onRestoreStateValue = { k, prev ->
                    onStateChanged(k, prev.orEmpty())
                    onLocalRollback?.invoke(prev)
                },
                onRestoreChecklistOverride = { _, _, _ ->
                    onLocalRollback?.invoke(null)
                }
            )
            if (preparedDispatch != null) {
                optimisticReconciler?.reconcileCompletion(
                    dispatchToken = preparedDispatch.dispatchToken,
                    dispatchSucceeded = false,
                    completedOpGeneration = resolvedOpGeneration,
                    completedAppId = resolvedAppId,
                    completedVersion = resolvedExpectedVersion
                )
            } else {
                optimisticReconciler?.rollbackAllPending()
            }
            session.onReportDispatchError(err.message ?: err.javaClass.simpleName)
        }
    }

    when (node.kind) {
        UiNodeKind.VStack -> {
            val gapDp = node.spacing?.takeIf { it.isFinite() && it >= 0f } ?: 12f
            Column(
                modifier = widgetModifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(gapDp.dp)
            ) {
                node.children.forEachIndexed { idx, child ->
                    LiquidMaterializeBox(
                        materializationKey = "$bundleVersionKey::${child.id}",
                        siblingIndex = idx,
                        reduceMotion = reduceMotion,
                        thermalThrottled = thermalThrottled,
                        modifier = Modifier.fillMaxWidth()
                    ) {
                        UiNodeRenderer(
                            child, depth + 1, accentColor, renderedState, appState,
                            searchQueries, activeTabs, onStateChanged, onDispatchAction, onVoicePrompt,
                            siblingIndex = idx,
                            bundleVersionKey = bundleVersionKey,
                            reduceMotion = reduceMotion,
                            thermalThrottled = thermalThrottled,
                            viewportMetrics = viewportMetrics,
                            optimisticReconciler = optimisticReconciler,
                            onDispatchWidgetAction = onDispatchWidgetAction
                        )
                    }
                }
            }
        }

        UiNodeKind.HStack -> {
            BoxWithConstraints(modifier = widgetModifier.fillMaxWidth()) {
                val gap = (node.spacing?.takeIf { it.isFinite() && it >= 0f } ?: 10f).dp
                val shouldStack = shouldStackHStack(
                    wrapOnCompact = node.wrapOnCompact,
                    childCount = node.children.size,
                    availableWidthDp = maxWidth.value,
                    viewportClass = viewportMetrics.viewportClass
                )
                if (shouldStack) {
                    Column(
                        modifier = Modifier.fillMaxWidth(),
                        verticalArrangement = Arrangement.spacedBy(gap)
                    ) {
                        node.children.forEachIndexed { idx, child ->
                            UiNodeRenderer(
                                child, depth + 1, accentColor, renderedState, appState,
                                searchQueries, activeTabs, onStateChanged, onDispatchAction, onVoicePrompt,
                                siblingIndex = idx,
                                bundleVersionKey = bundleVersionKey,
                                reduceMotion = reduceMotion,
                                thermalThrottled = thermalThrottled,
                                viewportMetrics = viewportMetrics,
                                optimisticReconciler = optimisticReconciler,
                                onDispatchWidgetAction = onDispatchWidgetAction
                            )
                        }
                    }
                } else {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(gap),
                        verticalAlignment = Alignment.Top
                    ) {
                        node.children.forEachIndexed { idx, child ->
                            Column(modifier = Modifier.weight(1f)) {
                                UiNodeRenderer(
                                    child, depth + 1, accentColor, renderedState, appState,
                                    searchQueries, activeTabs, onStateChanged, onDispatchAction, onVoicePrompt,
                                    siblingIndex = idx,
                                    bundleVersionKey = bundleVersionKey,
                                    reduceMotion = reduceMotion,
                                    thermalThrottled = thermalThrottled,
                                    viewportMetrics = viewportMetrics,
                                    optimisticReconciler = optimisticReconciler,
                                    onDispatchWidgetAction = onDispatchWidgetAction
                                )
                            }
                        }
                    }
                }
            }
        }

        UiNodeKind.Grid -> {
            BoxWithConstraints(
                modifier = widgetModifier.fillMaxWidth()
            ) {
                val gapDp = node.spacing?.takeIf { it.isFinite() && it >= 0f } ?: 12f
                val effectivePad = (viewportMetrics.safeContentWidthDp() - maxWidth.value).coerceAtLeast(0f)
                val resolvedColumns = resolveGridColumns(
                    columns = node.gridColumns,
                    minItemWidth = node.minItemWidth,
                    spacing = gapDp,
                    viewport = viewportMetrics,
                    horizontalPadding = effectivePad
                )
                val resolvedSpans = node.children.indices.map { idx ->
                    resolveNodeSpan(
                        span = node.spans.getOrNull(idx),
                        viewportClass = viewportMetrics.viewportClass,
                        resolvedColumns = resolvedColumns
                    )
                }
                val packedRows = packGridRows(
                    childrenCount = node.children.size,
                    resolvedColumns = resolvedColumns,
                    spans = resolvedSpans
                )
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("substrate_grid_${node.id}"),
                    verticalArrangement = Arrangement.spacedBy(gapDp.dp)
                ) {
                    packedRows.forEach { rowEntries ->
                        val rowSpanSum = rowEntries.sumOf { it.second }
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(gapDp.dp),
                            verticalAlignment = Alignment.Top
                        ) {
                            rowEntries.forEach { (childIdx, span) ->
                                val child = node.children[childIdx]
                                LiquidMaterializeBox(
                                    materializationKey = "$bundleVersionKey::${child.id}",
                                    siblingIndex = childIdx,
                                    reduceMotion = reduceMotion,
                                    thermalThrottled = thermalThrottled,
                                    modifier = Modifier
                                        .weight(span.toFloat())
                                        .testTag("substrate_grid_item_${child.id}")
                                ) {
                                    UiNodeRenderer(
                                        child, depth + 1, accentColor, renderedState, appState,
                                        searchQueries, activeTabs, onStateChanged, onDispatchAction, onVoicePrompt,
                                        siblingIndex = childIdx,
                                        bundleVersionKey = bundleVersionKey,
                                        reduceMotion = reduceMotion,
                                        thermalThrottled = thermalThrottled,
                                        viewportMetrics = viewportMetrics,
                                        optimisticReconciler = optimisticReconciler,
                                        onDispatchWidgetAction = onDispatchWidgetAction
                                    )
                                }
                            }
                            if (rowSpanSum < resolvedColumns) {
                                Spacer(modifier = Modifier.weight((resolvedColumns - rowSpanSum).toFloat()))
                            }
                        }
                    }
                }
            }
        }

        UiNodeKind.Card -> {
            LiquidMaterializeBox(
                materializationKey = nodeMaterializationKey,
                siblingIndex = siblingIndex,
                reduceMotion = reduceMotion,
                thermalThrottled = thermalThrottled,
                modifier = Modifier.fillMaxWidth()
            ) {
                val cardAction = node.action?.takeIf { it.isNotEmpty() && node.children.isEmpty() }
                Card(
                    colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
                    border = BorderStroke(1.dp, SelfwareColors.Hairline),
                    shape = RoundedCornerShape(12.dp),
                    modifier = widgetModifier
                        .fillMaxWidth()
                        .let { base ->
                            if (cardAction != null) {
                                base.clickable {
                                    dispatchWithContext(cardAction, typedInputsMap(appState), widgetKind = "Card")
                                }
                            } else {
                                base
                            }
                        }
                ) {
                    Column(
                        modifier = Modifier.padding(14.dp),
                        verticalArrangement = Arrangement.spacedBy(10.dp)
                    ) {
                        node.title?.takeIf { it.isNotEmpty() }?.let {
                            Text(
                                text = it,
                                style = MaterialTheme.typography.titleSmall,
                                color = SelfwareColors.TextPrimary,
                                fontWeight = FontWeight.SemiBold
                            )
                        }
                        node.text?.takeIf { it.isNotEmpty() }?.let {
                            Text(
                                text = it,
                                style = MaterialTheme.typography.bodyMedium,
                                color = SelfwareColors.TextSecondary
                            )
                        }
                        node.children.forEachIndexed { idx, child ->
                            UiNodeRenderer(
                                child, depth + 1, accentColor, renderedState, appState,
                                searchQueries, activeTabs, onStateChanged, onDispatchAction, onVoicePrompt,
                                siblingIndex = idx,
                                bundleVersionKey = bundleVersionKey,
                                reduceMotion = reduceMotion,
                                thermalThrottled = thermalThrottled,
                                viewportMetrics = viewportMetrics,
                                optimisticReconciler = optimisticReconciler,
                                onDispatchWidgetAction = onDispatchWidgetAction
                            )
                        }
                    }
                }
            }
        }

        UiNodeKind.Text -> {
            val styleNorm = node.style?.trim()?.lowercase(Locale.US)
            val textStyle = when (styleNorm) {
                "headline", "title" -> MaterialTheme.typography.titleMedium
                "caption", "footnote" -> MaterialTheme.typography.bodySmall
                else -> MaterialTheme.typography.bodyMedium
            }
            val textColor = if (styleNorm == "caption" || styleNorm == "footnote") {
                SelfwareColors.TextSecondary
            } else {
                SelfwareColors.TextPrimary
            }
            Text(
                text = node.text ?: node.title.orEmpty(),
                style = textStyle,
                color = textColor,
                modifier = widgetModifier.fillMaxWidth()
            )
        }

        UiNodeKind.Markdown -> {
            val annotated = remember(node.text, accentColor) { parseInlineMarkdown(node.text.orEmpty(), accentColor) }
            Text(
                text = annotated,
                style = MaterialTheme.typography.bodyMedium,
                color = SelfwareColors.TextPrimary,
                modifier = widgetModifier.fillMaxWidth()
            )
        }

        UiNodeKind.Metric -> {
            val resolvedValue = resolveMetricValue(node, renderedState, appState)
            Column(
                modifier = widgetModifier
                    .fillMaxWidth()
                    .background(SelfwareColors.PanelAlt, RoundedCornerShape(10.dp))
                    .border(BorderStroke(1.dp, SelfwareColors.Hairline), RoundedCornerShape(10.dp))
                    .padding(12.dp),
                verticalArrangement = Arrangement.spacedBy(4.dp)
            ) {
                node.title?.let {
                    Text(
                        text = it.uppercase(),
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        color = SelfwareColors.TextMuted
                    )
                }
                val cleanUnit = cleanDisplayUnit(node.unit)
                Row(verticalAlignment = Alignment.Bottom) {
                    if (cleanUnit != null && isPrefixCurrencyUnit(cleanUnit) && resolvedValue != "—" && !resolvedValue.startsWith(cleanUnit)) {
                        Text(
                            text = formatNumericValueWithUnit(resolvedValue, cleanUnit),
                            fontFamily = FontFamily.Monospace,
                            fontWeight = FontWeight.Bold,
                            fontSize = 22.sp,
                            color = SelfwareColors.TextPrimary
                        )
                    } else {
                        Text(
                            text = resolvedValue,
                            fontFamily = FontFamily.Monospace,
                            fontWeight = FontWeight.Bold,
                            fontSize = 22.sp,
                            color = SelfwareColors.TextPrimary
                        )
                        if (cleanUnit != null) {
                            Spacer(Modifier.width(6.dp))
                            Text(
                                text = cleanUnit,
                                fontFamily = FontFamily.Monospace,
                                fontSize = 12.sp,
                                color = accentColor
                            )
                        }
                    }
                }
                val resolvedDelta: String? = run {
                    val tk = node.trendKey?.takeIf { it.isNotEmpty() }
                    if (tk != null) {
                        renderedState?.metrics?.get(tk)?.takeIf { it.isNotEmpty() }
                            ?: renderedState?.stringStateValues?.get(tk)?.takeIf { it.isNotEmpty() }
                            ?: appState[tk]?.takeIf { it.isNotEmpty() }
                    } else {
                        node.delta?.takeIf { it.isNotEmpty() }?.let { raw ->
                            renderedState?.metrics?.get(raw) ?: raw
                        }
                    }
                }
                resolvedDelta?.let { trendText ->
                    Text(
                        text = trendText,
                        fontFamily = FontFamily.Monospace,
                        fontSize = 12.sp,
                        color = if (trendText.startsWith("-")) HonestStatusLevel.BLOCKED.textColor() else HonestStatusLevel.VERIFIED.textColor()
                    )
                }
            }
        }

        UiNodeKind.LineChart -> {
            val points = resolveChartPoints(node, renderedState, searchQueries, searchFilterFields, maxCount = node.maxPoints)
            SubstrateLineChart(
                title = node.title,
                unit = node.unit,
                points = points,
                accentColor = nodeAccent,
                modifier = widgetModifier
            )
        }

        UiNodeKind.BarChart -> {
            val points = resolveChartPoints(node, renderedState, searchQueries, searchFilterFields, maxCount = node.maxBars ?: 14)
            SubstrateBarChart(
                title = node.title,
                unit = node.unit,
                points = points,
                accentColor = nodeAccent,
                modifier = widgetModifier
            )
        }

        UiNodeKind.List -> {
            val items = resolveListItems(node, renderedState, searchQueries, searchFilterFields)
            Column(
                modifier = widgetModifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                node.title?.takeIf { it.isNotEmpty() }?.let {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Text(
                            text = it,
                            style = MaterialTheme.typography.titleSmall,
                            color = SelfwareColors.TextPrimary,
                            fontWeight = FontWeight.SemiBold,
                            modifier = Modifier.weight(1f)
                        )
                        Text(
                            text = "${items.size}",
                            fontFamily = FontFamily.Monospace,
                            fontSize = 11.sp,
                            color = SelfwareColors.TextMuted
                        )
                    }
                }
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(SelfwareColors.Panel, RoundedCornerShape(10.dp))
                        .border(BorderStroke(1.dp, SelfwareColors.Hairline), RoundedCornerShape(10.dp))
                ) {
                    if (items.isEmpty()) {
                        Text(
                            text = "No entries yet.",
                            style = MaterialTheme.typography.bodySmall,
                            color = SelfwareColors.TextMuted,
                            modifier = Modifier.padding(12.dp)
                        )
                    } else {
                        val rowAction = node.action?.takeIf { it.isNotEmpty() }
                        items.forEachIndexed { idx, item ->
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .let { base ->
                                        if (rowAction != null) {
                                            base
                                                .m3TouchTarget()
                                                .clickable {
                                                    dispatchWithContext(
                                                        rowAction,
                                                        mapOf("id" to item.id, "title" to item.title),
                                                        widgetKind = "List"
                                                    )
                                                }
                                        } else {
                                            base
                                        }
                                    }
                                    .padding(horizontal = 12.dp, vertical = 10.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(8.dp)
                            ) {
                                Column(modifier = Modifier.weight(1f)) {
                                    Text(item.title, color = SelfwareColors.TextPrimary, style = MaterialTheme.typography.bodyMedium)
                                    item.subtitle?.takeIf { it.isNotEmpty() }?.let {
                                        Text(it, color = SelfwareColors.TextSecondary, style = MaterialTheme.typography.bodySmall)
                                    }
                                }
                                item.badge?.takeIf { it.isNotEmpty() }?.let { badge ->
                                    HonestStatusBadge(badge, HonestStatusLevel.INFO)
                                }
                            }
                            if (idx < items.lastIndex) {
                                HorizontalDivider(color = SelfwareColors.Hairline)
                            }
                        }
                    }
                }
            }
        }

        UiNodeKind.Table -> {
            val rows = resolveTableRows(node, renderedState, searchQueries, searchFilterFields)
            LiquidMaterializeBox(
                materializationKey = nodeMaterializationKey,
                siblingIndex = siblingIndex,
                reduceMotion = reduceMotion,
                thermalThrottled = thermalThrottled,
                modifier = Modifier.fillMaxWidth()
            ) {
                Column(
                    modifier = widgetModifier.fillMaxWidth(),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    node.title?.takeIf { it.isNotEmpty() }?.let {
                        Text(
                            text = it,
                            style = MaterialTheme.typography.titleSmall,
                            color = SelfwareColors.TextPrimary,
                            fontWeight = FontWeight.SemiBold
                        )
                    }
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(SelfwareColors.Panel, RoundedCornerShape(10.dp))
                            .border(BorderStroke(1.dp, SelfwareColors.Hairline), RoundedCornerShape(10.dp))
                            .horizontalScroll(rememberScrollState())
                            .padding(12.dp),
                        verticalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        if (node.columns.isNotEmpty()) {
                            Row(horizontalArrangement = Arrangement.spacedBy(20.dp)) {
                                node.columns.forEach { col ->
                                    Text(
                                        text = col.uppercase(),
                                        fontFamily = FontFamily.Monospace,
                                        fontWeight = FontWeight.SemiBold,
                                        fontSize = 11.sp,
                                        color = SelfwareColors.TextSecondary,
                                        modifier = Modifier.width(108.dp)
                                    )
                                }
                            }
                            HorizontalDivider(color = SelfwareColors.Hairline)
                        }
                        rows.forEach { row ->
                            Row(horizontalArrangement = Arrangement.spacedBy(20.dp)) {
                                row.forEach { cell ->
                                    Text(
                                        text = cell,
                                        fontFamily = FontFamily.Monospace,
                                        fontSize = 13.sp,
                                        color = SelfwareColors.TextPrimary,
                                        modifier = Modifier.width(108.dp)
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }

        UiNodeKind.Form -> {
            LiquidMaterializeBox(
                materializationKey = nodeMaterializationKey,
                siblingIndex = siblingIndex,
                reduceMotion = reduceMotion,
                thermalThrottled = thermalThrottled,
                modifier = Modifier.fillMaxWidth()
            ) {
                Card(
                    colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
                    border = BorderStroke(1.dp, SelfwareColors.Hairline),
                    shape = RoundedCornerShape(12.dp),
                    modifier = widgetModifier.fillMaxWidth()
                ) {
                    Column(
                        modifier = Modifier.padding(14.dp),
                        verticalArrangement = Arrangement.spacedBy(12.dp)
                    ) {
                        node.title?.takeIf { it.isNotEmpty() }?.let {
                            Text(it, style = MaterialTheme.typography.titleSmall, color = SelfwareColors.TextPrimary)
                        }
                        node.children.forEachIndexed { idx, child ->
                            UiNodeRenderer(
                                child, depth + 1, accentColor, renderedState, appState,
                                searchQueries, activeTabs, onStateChanged, onDispatchAction, onVoicePrompt,
                                siblingIndex = idx,
                                bundleVersionKey = bundleVersionKey,
                                reduceMotion = reduceMotion,
                                thermalThrottled = thermalThrottled,
                                viewportMetrics = viewportMetrics,
                                optimisticReconciler = optimisticReconciler,
                                onDispatchWidgetAction = onDispatchWidgetAction
                            )
                        }
                        node.action?.takeIf { it.isNotEmpty() }?.let { action ->
                            val view = LocalView.current
                            Button(
                                onClick = {
                                    SelfwareHaptics.tap(view)
                                    dispatchWithContext(action, typedInputsMap(appState), widgetKind = "Form")
                                },
                                colors = ButtonDefaults.buttonColors(containerColor = accentColor),
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .m3TouchTarget()
                            ) {
                                Text(node.text ?: "Submit", fontWeight = FontWeight.SemiBold, color = contrastContentColor(accentColor))
                            }
                        }
                    }
                }
            }
        }

        UiNodeKind.TextInput -> {
            val key = node.stateKey ?: node.id
            val currentValue = appState[key] ?: renderedState?.stringStateValues?.get(key) ?: node.value.orEmpty()
            val placeholderText = node.placeholder
            val placeholderSlot: (@Composable () -> Unit)? = if (placeholderText != null) {
                { Text(placeholderText) }
            } else {
                null
            }
            val isMultiline = node.multiline == true
            val standaloneAction = node.action?.takeIf { it.isNotEmpty() && !isMultiline }
            OutlinedTextField(
                value = currentValue,
                onValueChange = { onStateChanged(key, it) },
                label = { Text(node.title ?: node.placeholder ?: "Input") },
                placeholder = placeholderSlot,
                keyboardOptions = if (standaloneAction != null) {
                    KeyboardOptions(imeAction = ImeAction.Done)
                } else {
                    KeyboardOptions.Default
                },
                keyboardActions = if (standaloneAction != null) {
                    KeyboardActions(
                        onDone = {
                            val inputs = typedInputsMap(appState).toMutableMap()
                            inputs[key] = currentValue
                            dispatchWithContext(
                                actionId = standaloneAction,
                                inputs = inputs,
                                widgetKind = "TextInput",
                                optimisticStateKey = key,
                                previousStateValue = currentValue
                            )
                        }
                    )
                } else {
                    KeyboardActions.Default
                },
                modifier = widgetModifier.fillMaxWidth(),
                singleLine = !isMultiline,
                minLines = if (isMultiline) 3 else 1,
                maxLines = if (isMultiline) 6 else 1
            )
        }

        UiNodeKind.Toggle -> {
            val key = node.stateKey ?: node.id
            val raw = (appState[key] ?: renderedState?.stringStateValues?.get(key) ?: node.value ?: "false").lowercase()
            val baseChecked = raw == "true" || raw == "1" || raw == "yes"
            val checked = optimisticReconciler?.toggleOverride(key) ?: baseChecked
            Row(
                modifier = widgetModifier
                    .fillMaxWidth()
                    .background(SelfwareColors.PanelAlt, RoundedCornerShape(8.dp))
                    .padding(horizontal = 12.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Text(
                    text = node.title ?: node.text ?: "Toggle",
                    color = SelfwareColors.TextPrimary,
                    style = MaterialTheme.typography.bodyMedium,
                    modifier = Modifier.weight(1f)
                )
                Switch(
                    checked = checked,
                    onCheckedChange = { next ->
                        val prev = checked
                        val prevRaw = appState[key] ?: renderedState?.stringStateValues?.get(key) ?: node.value ?: "false"
                        onStateChanged(key, if (next) "true" else "false")
                        node.action?.takeIf { it.isNotEmpty() }?.let { act ->
                            val baseInputs = typedInputsMap(appState)
                            val prepared = optimisticReconciler?.stageToggleChange(
                                stateKey = key,
                                previousChecked = prev,
                                nextChecked = next,
                                actionId = act,
                                baseInputs = baseInputs,
                                onRestoreExternalState = onStateChanged
                            )
                            val inputs = baseInputs.toMutableMap()
                            inputs[key] = next
                            dispatchWithContext(
                                actionId = act,
                                inputs = inputs,
                                widgetKind = "Toggle",
                                optimisticStateKey = key,
                                previousStateValue = prevRaw,
                                preparedDispatch = prepared
                            )
                        }
                    },
                    modifier = Modifier.m3TouchTarget(),
                    colors = SwitchDefaults.colors(checkedThumbColor = accentColor)
                )
            }
        }

        UiNodeKind.Button -> {
            val view = LocalView.current
            val styleNorm = node.style?.trim()?.lowercase(Locale.US) ?: "primary"
            when (styleNorm) {
                "secondary" -> {
                    OutlinedButton(
                        onClick = {
                            SelfwareHaptics.tap(view)
                            dispatchWithContext(node.action ?: node.id, typedInputsMap(appState))
                        },
                        border = BorderStroke(1.dp, accentColor),
                        modifier = widgetModifier
                            .fillMaxWidth()
                            .m3TouchTarget()
                    ) {
                        Text(node.title ?: node.text ?: "Run Action", fontWeight = FontWeight.SemiBold, color = accentColor)
                    }
                }
                "destructive" -> {
                    val dangerBg = HonestStatusLevel.BLOCKED.textColor()
                    Button(
                        onClick = {
                            SelfwareHaptics.tap(view)
                            dispatchWithContext(node.action ?: node.id, typedInputsMap(appState))
                        },
                        colors = ButtonDefaults.buttonColors(containerColor = dangerBg),
                        modifier = widgetModifier
                            .fillMaxWidth()
                            .m3TouchTarget()
                    ) {
                        Text(node.title ?: node.text ?: "Run Action", fontWeight = FontWeight.SemiBold, color = Color.White)
                    }
                }
                else -> {
                    Button(
                        onClick = {
                            SelfwareHaptics.tap(view)
                            dispatchWithContext(node.action ?: node.id, typedInputsMap(appState))
                        },
                        colors = ButtonDefaults.buttonColors(
                            containerColor = accentColor,
                            contentColor = contrastContentColor(accentColor)
                        ),
                        modifier = widgetModifier
                            .fillMaxWidth()
                            .m3TouchTarget()
                    ) {
                        Text(node.title ?: node.text ?: "Run Action", style = MaterialTheme.typography.labelLarge)
                    }
                }
            }
        }

        UiNodeKind.Timer -> {
            SubstrateTimerWidget(
                title = node.title ?: "Timer",
                initialSeconds = max(1, node.durationSeconds ?: 60),
                actionId = node.action,
                accentColor = accentColor,
                modifier = widgetModifier,
                onSaveSession = { actionId, elapsedSeconds, completed ->
                    dispatchWithContext(
                        actionId,
                        mapOf(
                            "duration_seconds" to elapsedSeconds,
                            "elapsed_seconds" to elapsedSeconds,
                            "completed" to completed
                        )
                    )
                }
            )
        }

        UiNodeKind.VoicePromptButton -> {
            val view = LocalView.current
            val prompt = node.prompt ?: node.text ?: node.title ?: "Edit this micro-app"
            OutlinedButton(
                onClick = {
                    SelfwareHaptics.tap(view)
                    node.action?.takeIf { it.isNotEmpty() }?.let { actId ->
                        onStateChanged("voice_target_action_id", actId)
                    }
                    onVoicePrompt(prompt)
                },
                border = BorderStroke(1.dp, accentColor),
                shape = RoundedCornerShape(12.dp),
                modifier = Modifier
                    .testTag("widget_${node.kind.wireName}_${node.id}")
                    .fillMaxWidth()
                    .m3TouchTarget()
                    .background(accentColor.copy(alpha = 0.14f), RoundedCornerShape(12.dp))
                    .semantics { contentDescription = "On-device voice prompt: $prompt" }
            ) {
                Icon(Icons.Default.GraphicEq, contentDescription = null, tint = accentColor)
                Spacer(Modifier.width(10.dp))
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = node.title ?: "Speak to Modify",
                        color = SelfwareColors.TextPrimary,
                        style = MaterialTheme.typography.labelLarge
                    )
                    Text(
                        text = prompt,
                        color = SelfwareColors.TextSecondary,
                        style = MaterialTheme.typography.bodySmall
                    )
                }
            }
        }

        // MARK: - Phase 4 Interactive 9 Widgets

        UiNodeKind.TabGroup -> {
            val tabs = node.tabs
            if (tabs.isNotEmpty()) {
                val activeId = activeTabs[node.id]
                    ?: renderedState?.activeTabId
                    ?: node.activeTabId
                    ?: tabs.first().id
                val selectedIdx = tabs.indexOfFirst { it.id == activeId }.coerceAtLeast(0)

                Column(
                    modifier = widgetModifier.fillMaxWidth(),
                    verticalArrangement = Arrangement.spacedBy(12.dp)
                ) {
                    ScrollableTabRow(
                        selectedTabIndex = selectedIdx,
                        containerColor = SelfwareColors.Panel,
                        contentColor = accentColor,
                        edgePadding = 4.dp
                    ) {
                        tabs.forEachIndexed { idx, tab ->
                            val iconName = tab.icon
                            val tabIconSlot: (@Composable () -> Unit)? = if (iconName != null) {
                                {
                                    Icon(
                                        imageVector = mapTabIcon(iconName),
                                        contentDescription = tab.title,
                                        modifier = Modifier.size(18.dp)
                                    )
                                }
                            } else {
                                null
                            }
                            Tab(
                                selected = idx == selectedIdx,
                                onClick = {
                                    activeTabs[node.id] = tab.id
                                    node.action?.takeIf { it.isNotEmpty() }?.let { act ->
                                        dispatchWithContext(
                                            act,
                                            mapOf("tab_id" to tab.id),
                                            activeTabOverride = tab.id
                                        )
                                    }
                                },
                                icon = tabIconSlot,
                                text = {
                                    Text(
                                        text = tab.title,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                        fontWeight = if (idx == selectedIdx) FontWeight.SemiBold else FontWeight.Normal
                                    )
                                },
                                selectedContentColor = accentColor,
                                unselectedContentColor = SelfwareColors.TextSecondary,
                                modifier = Modifier.m3TouchTarget()
                            )
                        }
                    }

                    UiNodeRenderer(
                        node = tabs[selectedIdx].content,
                        depth = depth + 1,
                        accentColor = accentColor,
                        renderedState = renderedState,
                        appState = appState,
                        searchQueries = searchQueries,
                        activeTabs = activeTabs,
                        onStateChanged = onStateChanged,
                        onDispatchAction = onDispatchAction,
                        onVoicePrompt = onVoicePrompt,
                        siblingIndex = selectedIdx,
                        bundleVersionKey = "$bundleVersionKey::tab-${tabs[selectedIdx].id}",
                        reduceMotion = reduceMotion,
                        thermalThrottled = thermalThrottled,
                        viewportMetrics = viewportMetrics,
                        optimisticReconciler = optimisticReconciler,
                        onDispatchWidgetAction = onDispatchWidgetAction
                    )
                }
            }
        }

        UiNodeKind.Slider -> {
            val key = node.stateKey ?: node.id
            val minVal = (node.minValue ?: 0.0).toFloat()
            val maxVal = max((node.maxValue ?: 10.0).toFloat(), minVal + 1e-4f)
            val stepVal = max((node.stepValue ?: 1.0).toFloat(), 1e-4f)
            val reconciledOverride = optimisticReconciler?.sliderOverride(key)
            val rawInit = reconciledOverride ?: (appState[key] ?: renderedState?.stringStateValues?.get(key) ?: node.value)
                ?.toFloatOrNull()
                ?: minVal
            var sliderValue by remember(key, rawInit) { mutableFloatStateOf(rawInit.coerceIn(minVal, maxVal)) }
            var dragStartValue by remember(key) { mutableFloatStateOf(sliderValue) }
            var dragging by remember(key) { mutableStateOf(false) }
            var preDragCommittedValue by remember(key, rawInit) {
                mutableStateOf(formatCompactDouble(rawInit.coerceIn(minVal, maxVal).toDouble()))
            }
            val stepCount = if (stepVal > 0f && (maxVal - minVal) / stepVal <= 100f) {
                (((maxVal - minVal) / stepVal).roundToInt() - 1).coerceAtLeast(0)
            } else {
                0
            }

            Column(
                modifier = widgetModifier
                    .fillMaxWidth()
                    .background(SelfwareColors.PanelAlt, RoundedCornerShape(10.dp))
                    .border(BorderStroke(1.dp, SelfwareColors.Hairline), RoundedCornerShape(10.dp))
                    .padding(12.dp),
                verticalArrangement = Arrangement.spacedBy(4.dp)
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text(
                        text = node.title ?: "Slider",
                        style = MaterialTheme.typography.bodySmall,
                        color = SelfwareColors.TextSecondary,
                        fontWeight = FontWeight.SemiBold,
                        modifier = Modifier.weight(1f)
                    )
                    val formatted = formatCompactDouble(sliderValue.toDouble())
                    Text(
                        text = formatNumericValueWithUnit(formatted, node.unit),
                        fontFamily = FontFamily.Monospace,
                        fontWeight = FontWeight.Bold,
                        color = accentColor
                    )
                }
                Slider(
                    value = sliderValue,
                    onValueChange = { next ->
                        if (!dragging) {
                            dragStartValue = sliderValue
                            dragging = true
                        }
                        sliderValue = next
                        onStateChanged(key, formatCompactDouble(next.toDouble()))
                    },
                    onValueChangeFinished = {
                        val committedFrom = if (dragging) dragStartValue else sliderValue
                        dragging = false
                        node.action?.takeIf { it.isNotEmpty() }?.let { actionId ->
                            val prevVal = preDragCommittedValue
                            val committedStr = formatCompactDouble(sliderValue.toDouble())
                            preDragCommittedValue = committedStr
                            val baseInputs = typedInputsMap(appState)
                            val prepared = optimisticReconciler?.stageSliderCommit(
                                stateKey = key,
                                previousValue = committedFrom,
                                nextValue = sliderValue,
                                actionId = actionId,
                                baseInputs = baseInputs,
                                onRestoreExternalState = onStateChanged
                            )
                            val inputs = baseInputs.toMutableMap()
                            inputs[key] = sliderValue.toDouble()
                            dispatchWithContext(
                                actionId = actionId,
                                inputs = inputs,
                                widgetKind = "Slider",
                                optimisticStateKey = key,
                                previousStateValue = prevVal,
                                onLocalRollback = { restored ->
                                    val fallbackFloat = restored?.toFloatOrNull()?.coerceIn(minVal, maxVal) ?: rawInit.coerceIn(minVal, maxVal)
                                    sliderValue = fallbackFloat
                                    preDragCommittedValue = formatCompactDouble(fallbackFloat.toDouble())
                                },
                                preparedDispatch = prepared
                            )
                        }
                    },
                    valueRange = minVal..maxVal,
                    steps = stepCount,
                    colors = SliderDefaults.colors(
                        thumbColor = accentColor,
                        activeTrackColor = accentColor
                    )
                )
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Text(
                        text = formatCompactDouble(minVal.toDouble()),
                        fontFamily = FontFamily.Monospace,
                        fontSize = 10.sp,
                        color = SelfwareColors.TextMuted,
                        modifier = Modifier.weight(1f)
                    )
                    Text(formatCompactDouble(maxVal.toDouble()), fontFamily = FontFamily.Monospace, fontSize = 10.sp, color = SelfwareColors.TextMuted)
                }
            }
        }

        UiNodeKind.ProgressBar -> {
            val key = node.valueKey ?: node.stateKey ?: node.id
            val goal = max(node.goal ?: 100.0, 1e-6)
            val ratio = resolveProgressRatio(node.id, key, node.value, goal, renderedState, appState)
            val cleanUnit = cleanDisplayUnit(node.unit)
            val detail = if (cleanUnit != null && cleanUnit != "%") {
                val achievedText = formatCompactDouble(ratio * goal)
                val goalText = formatCompactDouble(goal)
                if (isPrefixCurrencyUnit(cleanUnit)) {
                    "${formatNumericValueWithUnit(achievedText, cleanUnit)} / ${formatNumericValueWithUnit(goalText, cleanUnit)}"
                } else {
                    "$achievedText / ${formatNumericValueWithUnit(goalText, cleanUnit)}"
                }
            } else {
                "${(ratio * 100.0).roundToInt()}%"
            }

            Column(
                modifier = widgetModifier
                    .fillMaxWidth()
                    .background(SelfwareColors.PanelAlt, RoundedCornerShape(10.dp))
                    .border(BorderStroke(1.dp, SelfwareColors.Hairline), RoundedCornerShape(10.dp))
                    .padding(12.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text(
                        text = node.title ?: "Progress",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.SemiBold,
                        color = SelfwareColors.TextSecondary,
                        modifier = Modifier.weight(1f)
                    )
                    Text(
                        text = detail,
                        fontFamily = FontFamily.Monospace,
                        fontSize = 12.sp,
                        fontWeight = FontWeight.Bold,
                        color = nodeAccent
                    )
                }
                LinearProgressIndicator(
                    progress = { ratio.toFloat().coerceIn(0f, 1f) },
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(8.dp),
                    color = nodeAccent,
                    trackColor = SelfwareColors.Hairline
                )
            }
        }

        UiNodeKind.Checklist -> {
            val records = filteredCollectionRecords(node, renderedState, searchQueries, searchFilterFields)
            val checklistOverrides = optimisticReconciler?.checklistOverrides(node.id)
                ?: remember(node.id) { mutableStateMapOf() }
            val checklistAdded = optimisticReconciler?.checklistAddedItems(node.id)
                ?: remember(node.id) { mutableStateListOf() }
            SubstrateChecklistWidget(
                title = node.title,
                records = records,
                fallbackItems = node.items,
                labelField = node.labelField ?: "label",
                checkedField = node.checkedField ?: "checked",
                canQuickAdd = !node.addActionId.isNullOrEmpty(),
                accentColor = accentColor,
                localOverrides = checklistOverrides,
                localAddedItems = checklistAdded,
                modifier = widgetModifier,
                onToggle = { itemId, prevChecked, nextChecked ->
                    val actionId = node.toggleActionId ?: node.action ?: "toggle_item"
                    val checkedKey = node.checkedField ?: "checked"
                    val currentQuery = searchQueries.values.firstOrNull { it.isNotEmpty() }
                    val currentTab = activeTabs.values.firstOrNull() ?: renderedState?.activeTabId
                    val prepared = optimisticReconciler?.stageChecklistToggle(
                        nodeId = node.id,
                        itemId = itemId,
                        previousChecked = prevChecked,
                        nextChecked = nextChecked,
                        checkedField = checkedKey,
                        actionId = actionId,
                        searchQuery = currentQuery,
                        activeTab = currentTab
                    ) ?: run {
                        checklistOverrides[itemId] = nextChecked
                        null
                    }
                    dispatchWithContext(
                        actionId = actionId,
                        inputs = mapOf(
                            "id" to itemId,
                            "item_id" to itemId,
                            checkedKey to nextChecked
                        ),
                        widgetKind = "Checklist",
                        optimisticChecklistItemId = itemId,
                        previousChecklistChecked = prevChecked,
                        onLocalRollback = { checklistOverrides[itemId] = prevChecked },
                        preparedDispatch = prepared
                    )
                },
                onAdd = { text ->
                    val actionId = node.addActionId?.takeIf { it.isNotEmpty() } ?: return@SubstrateChecklistWidget
                    val labelKey = node.labelField ?: "label"
                    val checkedKey = node.checkedField ?: "checked"
                    val currentQuery = searchQueries.values.firstOrNull { it.isNotEmpty() }
                    val currentTab = activeTabs.values.firstOrNull() ?: renderedState?.activeTabId
                    val prepared = optimisticReconciler?.stageChecklistQuickAdd(
                        nodeId = node.id,
                        label = text,
                        labelField = labelKey,
                        checkedField = checkedKey,
                        actionId = actionId,
                        searchQuery = currentQuery,
                        activeTab = currentTab
                    )
                    dispatchWithContext(
                        actionId = actionId,
                        inputs = mapOf(
                            labelKey to text,
                            checkedKey to false
                        ),
                        widgetKind = "Checklist",
                        preparedDispatch = prepared
                    )
                }
            )
        }

        UiNodeKind.NumberInput -> {
            val key = node.stateKey ?: node.id
            val optMin = node.minValue
            val optMax = node.maxValue
            val stepVal = max(node.stepValue ?: 1.0, 1e-6)
            val currentText = appState[key] ?: renderedState?.stringStateValues?.get(key) ?: node.value.orEmpty()

            fun nudge(delta: Double) {
                val prevText = currentText
                val base = currentText.toDoubleOrNull() ?: (optMin ?: 0.0)
                var next = base + delta
                if (optMin != null) next = max(next, optMin)
                if (optMax != null) next = min(next, optMax)
                val formattedNext = formatCompactDouble(next)
                onStateChanged(key, formattedNext)
                node.action?.takeIf { it.isNotEmpty() }?.let { act ->
                    val inputs = typedInputsMap(appState).toMutableMap()
                    inputs[key] = next
                    dispatchWithContext(
                        actionId = act,
                        inputs = inputs,
                        widgetKind = "NumberInput",
                        optimisticStateKey = key,
                        previousStateValue = prevText
                    )
                }
            }

            Column(
                modifier = widgetModifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(4.dp)
            ) {
                node.title?.takeIf { it.isNotEmpty() }?.let {
                    Text(it, style = MaterialTheme.typography.bodySmall, color = SelfwareColors.TextSecondary, fontWeight = FontWeight.SemiBold)
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    IconButton(
                        onClick = { nudge(-stepVal) },
                        modifier = Modifier.m3TouchTarget()
                    ) {
                        Icon(Icons.Default.RemoveCircle, contentDescription = "Decrease", tint = accentColor)
                    }
                    val numberPlaceholder = node.placeholder
                    val numberPlaceholderSlot: (@Composable () -> Unit)? = if (numberPlaceholder != null) {
                        { Text(numberPlaceholder) }
                    } else {
                        null
                    }
                    val numberUnit = cleanDisplayUnit(node.unit)
                    val numberSuffixSlot: (@Composable () -> Unit)? = if (numberUnit != null) {
                        { Text(numberUnit, fontFamily = FontFamily.Monospace) }
                    } else {
                        null
                    }
                    OutlinedTextField(
                        value = currentText,
                        onValueChange = { onStateChanged(key, it) },
                        placeholder = numberPlaceholderSlot,
                        suffix = numberSuffixSlot,
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal),
                        singleLine = true,
                        modifier = Modifier.weight(1f)
                    )
                    IconButton(
                        onClick = { nudge(stepVal) },
                        modifier = Modifier.m3TouchTarget()
                    ) {
                        Icon(Icons.Default.AddCircle, contentDescription = "Increase", tint = accentColor)
                    }
                }
            }
        }

        UiNodeKind.SegmentedControl -> {
            val key = node.stateKey ?: node.id
            val choices = node.options.ifEmpty { listOf("Low", "Med", "High") }
            val fallback = node.selected ?: choices.first()
            val baseSelected = (appState[key] ?: renderedState?.stringStateValues?.get(key) ?: fallback)
                .takeIf { it in choices } ?: fallback
            val selectedValue = (optimisticReconciler?.segmentedOverride(key) ?: baseSelected)
                .takeIf { it in choices } ?: baseSelected

            fun commitSegmentOption(option: String) {
                val prevSelected = selectedValue
                onStateChanged(key, option)
                node.action?.takeIf { it.isNotEmpty() }?.let { actionId ->
                    val baseInputs = typedInputsMap(appState)
                    val prepared = optimisticReconciler?.stageSegmentedSelection(
                        stateKey = key,
                        previousOption = prevSelected,
                        nextOption = option,
                        actionId = actionId,
                        baseInputs = baseInputs,
                        onRestoreExternalState = onStateChanged
                    )
                    val inputs = baseInputs.toMutableMap()
                    inputs[key] = option
                    dispatchWithContext(
                        actionId = actionId,
                        inputs = inputs,
                        widgetKind = "SegmentedControl",
                        optimisticStateKey = key,
                        previousStateValue = prevSelected,
                        preparedDispatch = prepared
                    )
                }
            }

            Column(
                modifier = widgetModifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                node.title?.takeIf { it.isNotEmpty() }?.let {
                    Text(it, style = MaterialTheme.typography.bodySmall, color = SelfwareColors.TextSecondary, fontWeight = FontWeight.SemiBold)
                }
                if (choices.size < 4) {
                    SingleChoiceSegmentedButtonRow(modifier = Modifier.fillMaxWidth()) {
                        choices.forEachIndexed { idx, option ->
                            SegmentedButton(
                                shape = SegmentedButtonDefaults.itemShape(index = idx, count = choices.size),
                                selected = option == selectedValue,
                                onClick = { commitSegmentOption(option) },
                                colors = SegmentedButtonDefaults.colors(
                                    activeContainerColor = accentColor,
                                    activeContentColor = contrastContentColor(accentColor),
                                    inactiveContainerColor = SelfwareColors.PanelAlt,
                                    inactiveContentColor = SelfwareColors.TextPrimary
                                ),
                                modifier = Modifier.m3TouchTarget()
                            ) {
                                Text(option, maxLines = 1, overflow = TextOverflow.Ellipsis)
                            }
                        }
                    }
                } else {
                    val activeContent = contrastContentColor(accentColor)
                    val borderStrokeColor = SelfwareColors.Hairline
                    BoxWithConstraints(modifier = Modifier.fillMaxWidth()) {
                        val segWidthDp = maxWidth.value / choices.size.coerceAtLeast(1)
                        val compactFontSize = when {
                            choices.size >= 5 && segWidthDp < 58f -> 10.sp
                            choices.size >= 5 -> 11.sp
                            else -> 12.sp
                        }
                        val compactLetterSpacing = if (choices.size >= 5 && segWidthDp < 58f) (-0.3).sp else (-0.2).sp
                        val horizontalPad = if (choices.size >= 5) 1.dp else 4.dp
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .selectableGroup(),
                            horizontalArrangement = Arrangement.spacedBy((-1).dp),
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            choices.forEachIndexed { idx, option ->
                                val isSelected = option == selectedValue
                                val shape = SegmentedButtonDefaults.itemShape(index = idx, count = choices.size)
                                val bg = if (isSelected) accentColor else SelfwareColors.PanelAlt
                                val fg = if (isSelected) activeContent else SelfwareColors.TextPrimary
                                Surface(
                                    shape = shape,
                                    color = bg,
                                    contentColor = fg,
                                    border = BorderStroke(
                                        width = 1.dp,
                                        color = if (isSelected) accentColor else borderStrokeColor
                                    ),
                                    modifier = Modifier
                                        .weight(1f)
                                        .heightIn(min = 48.dp)
                                        .zIndex(if (isSelected) 1f else 0f)
                                        .selectable(
                                            selected = isSelected,
                                            role = Role.RadioButton,
                                            onClick = { commitSegmentOption(option) }
                                        )
                                ) {
                                    Row(
                                        modifier = Modifier
                                            .fillMaxWidth()
                                            .padding(horizontal = horizontalPad, vertical = 6.dp),
                                        horizontalArrangement = Arrangement.Center,
                                        verticalAlignment = Alignment.CenterVertically
                                    ) {
                                        if (isSelected && choices.size == 4) {
                                            Icon(
                                                imageVector = Icons.Default.Check,
                                                contentDescription = null,
                                                tint = fg,
                                                modifier = Modifier.size(13.dp)
                                            )
                                            Spacer(Modifier.width(2.dp))
                                        }
                                        Text(
                                            text = option,
                                            color = fg,
                                            fontSize = compactFontSize,
                                            letterSpacing = compactLetterSpacing,
                                            fontWeight = if (isSelected) FontWeight.SemiBold else FontWeight.Medium,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                            textAlign = TextAlign.Center,
                                            modifier = if (choices.size >= 5) Modifier.fillMaxWidth() else Modifier
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        UiNodeKind.DatePicker -> {
            val context = LocalContext.current
            val key = node.stateKey ?: node.id
            if (node.timeOnly) {
                val rawTime = appState[key]
                    ?: renderedState?.stringStateValues?.get(key)
                    ?: node.value
                val (curHour, curMinute) = parseTimeHhMm(rawTime)
                val currentHhMm = formatTimeHhMm(curHour, curMinute)
                var showMaterialTimeModal by remember(node.id) { mutableStateOf(false) }

                fun commitTimeHhMm(nextHhMm: String) {
                    val prevHhMm = currentHhMm
                    onStateChanged(key, nextHhMm)
                    node.action?.takeIf { it.isNotEmpty() }?.let { act ->
                        val inputs = typedInputsMap(appState).toMutableMap()
                        inputs[key] = nextHhMm
                        dispatchWithContext(
                            actionId = act,
                            inputs = inputs,
                            widgetKind = "TimePicker",
                            optimisticStateKey = key,
                            previousStateValue = prevHhMm
                        )
                    }
                }

                if (showMaterialTimeModal) {
                    val pickerState = rememberTimePickerState(
                        initialHour = curHour,
                        initialMinute = curMinute,
                        is24Hour = true
                    )
                    AlertDialog(
                        onDismissRequest = { showMaterialTimeModal = false },
                        title = {
                            Text(
                                text = node.title ?: "Select Time",
                                style = MaterialTheme.typography.titleSmall
                            )
                        },
                        text = {
                            Box(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .testTag("time_picker_dialog_${node.id}"),
                                contentAlignment = Alignment.Center
                            ) {
                                TimePicker(state = pickerState)
                            }
                        },
                        confirmButton = {
                            TextButton(
                                onClick = {
                                    val picked = formatTimeHhMm(pickerState.hour, pickerState.minute)
                                    showMaterialTimeModal = false
                                    commitTimeHhMm(picked)
                                },
                                modifier = Modifier
                                    .m3TouchTarget()
                                    .testTag("time_picker_confirm_${node.id}")
                            ) {
                                Text("Confirm", color = accentColor, fontWeight = FontWeight.SemiBold)
                            }
                        },
                        dismissButton = {
                            TextButton(
                                onClick = { showMaterialTimeModal = false },
                                modifier = Modifier.m3TouchTarget()
                            ) {
                                Text("Cancel", color = SelfwareColors.TextSecondary)
                            }
                        }
                    )
                }

                Column(
                    modifier = widgetModifier
                        .fillMaxWidth()
                        .background(SelfwareColors.PanelAlt, RoundedCornerShape(10.dp))
                        .border(BorderStroke(1.dp, SelfwareColors.Hairline), RoundedCornerShape(10.dp))
                        .padding(12.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Column(
                            modifier = Modifier
                                .weight(1f)
                                .clickable { showMaterialTimeModal = true }
                                .testTag("time_picker_value_${node.id}")
                        ) {
                            Text(
                                text = node.title ?: "Time",
                                style = MaterialTheme.typography.bodySmall,
                                color = SelfwareColors.TextSecondary,
                                fontWeight = FontWeight.SemiBold
                            )
                            Text(
                                text = currentHhMm,
                                fontFamily = FontFamily.Monospace,
                                fontWeight = FontWeight.Bold,
                                fontSize = 15.sp,
                                color = SelfwareColors.TextPrimary
                            )
                        }
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(4.dp),
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            TextButton(
                                onClick = {
                                    commitTimeHhMm(shiftTimeHhMmMinutes(currentHhMm, -15))
                                },
                                contentPadding = PaddingValues(horizontal = 6.dp, vertical = 4.dp),
                                modifier = Modifier
                                    .m3TouchTarget()
                                    .testTag("time_picker_minus15_${node.id}")
                            ) {
                                Text("-15m", color = SelfwareColors.TextSecondary, fontFamily = FontFamily.Monospace, fontSize = 11.sp)
                            }
                            TextButton(
                                onClick = {
                                    commitTimeHhMm(shiftTimeHhMmMinutes(currentHhMm, 15))
                                },
                                contentPadding = PaddingValues(horizontal = 6.dp, vertical = 4.dp),
                                modifier = Modifier
                                    .m3TouchTarget()
                                    .testTag("time_picker_plus15_${node.id}")
                            ) {
                                Text("+15m", color = accentColor, fontFamily = FontFamily.Monospace, fontSize = 11.sp)
                            }
                            TextButton(
                                onClick = {
                                    val cal = Calendar.getInstance()
                                    commitTimeHhMm(
                                        formatTimeHhMm(cal.get(Calendar.HOUR_OF_DAY), cal.get(Calendar.MINUTE))
                                    )
                                },
                                contentPadding = PaddingValues(horizontal = 6.dp, vertical = 4.dp),
                                modifier = Modifier
                                    .m3TouchTarget()
                                    .testTag("time_picker_now_${node.id}")
                            ) {
                                Text("Now", color = accentColor, fontFamily = FontFamily.Monospace, fontSize = 11.sp)
                            }
                            IconButton(
                                onClick = { showMaterialTimeModal = true },
                                modifier = Modifier
                                    .m3TouchTarget()
                                    .testTag("time_picker_open_${node.id}")
                            ) {
                                Icon(Icons.Default.Timer, contentDescription = "Pick time", tint = accentColor)
                            }
                        }
                    }
                }
            } else {
                val includeTime = node.includeTime ?: false
                val currentIso = appState[key]
                    ?: renderedState?.stringStateValues?.get(key)
                    ?: node.value?.takeIf { it.isNotBlank() }
                    ?: formatIsoDate(Date(), includeTime)

                fun commitDateIso(pickedIso: String) {
                    val prevIso = currentIso
                    onStateChanged(key, pickedIso)
                    node.action?.takeIf { it.isNotEmpty() }?.let { act ->
                        val inputs = typedInputsMap(appState).toMutableMap()
                        inputs[key] = pickedIso
                        dispatchWithContext(
                            actionId = act,
                            inputs = inputs,
                            widgetKind = "DatePicker",
                            optimisticStateKey = key,
                            previousStateValue = prevIso
                        )
                    }
                }

                Column(
                    modifier = widgetModifier
                        .fillMaxWidth()
                        .background(SelfwareColors.PanelAlt, RoundedCornerShape(10.dp))
                        .border(BorderStroke(1.dp, SelfwareColors.Hairline), RoundedCornerShape(10.dp))
                        .padding(12.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Column(modifier = Modifier.weight(1f)) {
                            Text(
                                text = node.title ?: "Date",
                                style = MaterialTheme.typography.bodySmall,
                                color = SelfwareColors.TextSecondary,
                                fontWeight = FontWeight.SemiBold
                            )
                            Text(
                                text = currentIso,
                                fontFamily = FontFamily.Monospace,
                                fontSize = 13.sp,
                                color = SelfwareColors.TextPrimary
                            )
                        }
                        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            TextButton(
                                onClick = {
                                    commitDateIso(formatIsoDate(Date(), includeTime))
                                },
                                modifier = Modifier.m3TouchTarget()
                            ) {
                                Text("Now", color = accentColor, fontFamily = FontFamily.Monospace, fontSize = 11.sp)
                            }
                            IconButton(
                                onClick = {
                                    val cal = Calendar.getInstance()
                                    val (initH, initM) = parseTimeHhMm(currentIso)
                                    DatePickerDialog(
                                        context,
                                        { _, y, m, d ->
                                            cal.set(y, m, d, initH, initM, 0)
                                            if (includeTime) {
                                                TimePickerDialog(
                                                    context,
                                                    { _, pickedH, pickedM ->
                                                        cal.set(Calendar.HOUR_OF_DAY, pickedH)
                                                        cal.set(Calendar.MINUTE, pickedM)
                                                        commitDateIso(formatIsoDate(cal.time, true))
                                                    },
                                                    initH,
                                                    initM,
                                                    true
                                                ).show()
                                            } else {
                                                commitDateIso(formatIsoDate(cal.time, false))
                                            }
                                        },
                                        cal.get(Calendar.YEAR),
                                        cal.get(Calendar.MONTH),
                                        cal.get(Calendar.DAY_OF_MONTH)
                                    ).show()
                                },
                                modifier = Modifier.m3TouchTarget()
                            ) {
                                Icon(Icons.Default.CalendarToday, contentDescription = "Pick date", tint = accentColor)
                            }
                        }
                    }
                }
            }
        }

        UiNodeKind.SearchBar -> {
            val targetKey = node.collection ?: node.stateKey ?: "*"
            val currentQuery = searchQueries[targetKey].orEmpty()
            OutlinedTextField(
                value = currentQuery,
                onValueChange = { next ->
                    searchQueries[targetKey] = next
                },
                placeholder = { Text(node.placeholder ?: "Search...") },
                leadingIcon = {
                    Icon(Icons.Default.Search, contentDescription = null, tint = SelfwareColors.TextMuted)
                },
                trailingIcon = {
                    if (currentQuery.isNotEmpty()) {
                        IconButton(
                            onClick = {
                                searchQueries[targetKey] = ""
                                node.action?.takeIf { it.isNotEmpty() }?.let { act ->
                                    dispatchWithContext(
                                        act,
                                        mapOf("query" to "", "collection" to targetKey),
                                        searchQueryOverride = ""
                                    )
                                }
                            },
                            modifier = Modifier.m3TouchTarget()
                        ) {
                            Icon(Icons.Default.Clear, contentDescription = "Clear search", tint = SelfwareColors.TextMuted)
                        }
                    }
                },
                singleLine = true,
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                keyboardActions = KeyboardActions(
                    onSearch = {
                        node.action?.takeIf { it.isNotEmpty() }?.let { act ->
                            dispatchWithContext(
                                act,
                                mapOf("query" to currentQuery, "collection" to targetKey),
                                searchQueryOverride = currentQuery
                            )
                        }
                    }
                ),
                modifier = widgetModifier.fillMaxWidth()
            )
        }

        // MARK: - M2.2 Adaptive 3 Widgets

        UiNodeKind.SuggestionChips -> {
            val sourceKey = resolveSuggestionChipsSourceKey(node)
            val maxChips = (node.maxChips ?: 2).coerceIn(1, 6)
            val chips = resolveSuggestionChips(node, sourceKey, renderedState, appState).take(maxChips)

            Column(
                modifier = widgetModifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                node.title?.takeIf { it.isNotEmpty() }?.let {
                    Text(
                        text = it,
                        style = MaterialTheme.typography.titleSmall,
                        color = SelfwareColors.TextPrimary,
                        fontWeight = FontWeight.SemiBold
                    )
                }
                if (chips.isEmpty()) {
                    Text(
                        text = "No suggestions available yet.",
                        style = MaterialTheme.typography.bodySmall,
                        color = SelfwareColors.TextMuted
                    )
                } else {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .horizontalScroll(rememberScrollState()),
                        horizontalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        val view = LocalView.current
                        chips.forEachIndexed { idx, label ->
                            AssistChip(
                                onClick = {
                                    SelfwareHaptics.tap(view)
                                    val act = node.action?.takeIf { it.isNotEmpty() }
                                    if (act != null) {
                                        dispatchWithContext(
                                            act,
                                            mapOf(
                                                "chip" to label,
                                                "source_key" to sourceKey,
                                                sourceKey to label
                                            )
                                        )
                                    } else {
                                        onVoicePrompt(label)
                                    }
                                },
                                label = {
                                    Text(
                                        text = label,
                                        style = SelfwareTypography.MonoBadge,
                                        color = SelfwareColors.TextPrimary
                                    )
                                },
                                colors = AssistChipDefaults.assistChipColors(
                                    containerColor = SelfwareColors.PanelAlt,
                                    labelColor = SelfwareColors.TextPrimary
                                ),
                                border = BorderStroke(1.dp, nodeAccent.copy(alpha = 0.6f)),
                                modifier = Modifier
                                    .m3TouchTarget()
                                    .testTag("chip_${node.id}_$idx")
                                    .semantics { contentDescription = "Suggestion chip: $label" }
                            )
                        }
                    }
                }
            }
        }

        UiNodeKind.KanbanBoard -> {
            val titleField = node.titleField ?: "title"
            val statusField = node.statusField ?: "status"
            val lanes = normalizeKanbanColumns(node.columns)
            val remoteRecords = filteredCollectionRecords(node, renderedState, searchQueries, searchFilterFields)
            val localStatusOverrides = optimisticReconciler?.kanbanStatusOverrides(node.id)
                ?: remember(node.id) { mutableStateMapOf<String, String>() }
            val localAddedCards = optimisticReconciler?.kanbanAddedCards(node.id)
                ?: remember(node.id) { mutableStateListOf<Map<String, Any?>>() }
            var quickAddText by remember(node.id) { mutableStateOf("") }

            val baseRecords = if (remoteRecords.isNotEmpty()) {
                remoteRecords
            } else {
                node.items.map { item ->
                    mapOf(
                        "id" to item.id,
                        titleField to item.title,
                        statusField to (item.badge ?: lanes.first())
                    )
                }
            }
            val combinedRecords = buildList {
                addAll(baseRecords)
                val existingIds = baseRecords.mapNotNull { it["id"]?.toString() }.toSet()
                val existingTitles = baseRecords.mapNotNull {
                    (it[titleField] ?: it["title"] ?: it["label"])?.toString()?.trim()?.lowercase(Locale.US)
                }.toSet()
                localAddedCards.forEach { card ->
                    val cardId = card["id"]?.toString()
                    val cardTitle = (card[titleField] ?: card["title"] ?: card["label"])?.toString()?.trim()?.lowercase(Locale.US)
                    if (cardId !in existingIds && (cardTitle == null || cardTitle !in existingTitles)) {
                        add(card)
                    }
                }
            }

            Column(
                modifier = widgetModifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                node.title?.takeIf { it.isNotEmpty() }?.let {
                    Text(
                        text = it,
                        style = MaterialTheme.typography.titleSmall,
                        color = SelfwareColors.TextPrimary,
                        fontWeight = FontWeight.SemiBold
                    )
                }

                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .horizontalScroll(rememberScrollState()),
                    horizontalArrangement = Arrangement.spacedBy(10.dp)
                ) {
                    lanes.forEachIndexed { laneIdx, lane ->
                        val laneCards = combinedRecords.filterIndexed { idx, rec ->
                            val recId = rec["id"]?.toString() ?: "card-$idx"
                            val rawStatus = localStatusOverrides[recId]
                                ?: rec[statusField]?.toString()
                                ?: rec["status"]?.toString()
                            val matchedLane = lanes.firstOrNull { it.equals(rawStatus, ignoreCase = true) } ?: lanes.first()
                            matchedLane == lane
                        }
                        Card(
                            colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
                            border = BorderStroke(1.dp, SelfwareColors.Hairline),
                            shape = RoundedCornerShape(12.dp),
                            modifier = Modifier
                                .width(240.dp)
                                .testTag("kanban_lane_${node.id}_$laneIdx")
                        ) {
                            Column(
                                modifier = Modifier.padding(10.dp),
                                verticalArrangement = Arrangement.spacedBy(8.dp)
                            ) {
                                Row(
                                    modifier = Modifier.fillMaxWidth(),
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                    verticalAlignment = Alignment.CenterVertically
                                ) {
                                    Text(
                                        text = lane.uppercase(),
                                        fontFamily = FontFamily.Monospace,
                                        fontWeight = FontWeight.Bold,
                                        fontSize = 11.sp,
                                        color = nodeAccent
                                    )
                                    Text(
                                        text = "${laneCards.size}",
                                        fontFamily = FontFamily.Monospace,
                                        fontSize = 11.sp,
                                        color = SelfwareColors.TextMuted
                                    )
                                }
                                HorizontalDivider(color = SelfwareColors.Hairline)
                                if (laneCards.isEmpty()) {
                                    Text(
                                        text = "No cards",
                                        style = MaterialTheme.typography.bodySmall,
                                        color = SelfwareColors.TextMuted
                                    )
                                } else {
                                    laneCards.forEachIndexed { cardIdx, rec ->
                                        val recId = rec["id"]?.toString() ?: "card-$laneIdx-$cardIdx"
                                        val cardTitle = (rec[titleField] ?: rec["title"] ?: rec["label"] ?: "Card").toString()
                                        val nextLane = lanes[(laneIdx + 1) % lanes.size]
                                        Column(
                                            modifier = Modifier
                                                .fillMaxWidth()
                                                .background(SelfwareColors.PanelAlt, RoundedCornerShape(8.dp))
                                                .border(BorderStroke(1.dp, SelfwareColors.Hairline), RoundedCornerShape(8.dp))
                                                .padding(8.dp),
                                            verticalArrangement = Arrangement.spacedBy(4.dp)
                                        ) {
                                            Text(
                                                text = cardTitle,
                                                style = MaterialTheme.typography.bodyMedium,
                                                color = SelfwareColors.TextPrimary
                                            )
                                            if (lanes.size > 1) {
                                                Row(
                                                    modifier = Modifier.fillMaxWidth(),
                                                    horizontalArrangement = Arrangement.End
                                                ) {
                                                    if (laneIdx > 0) {
                                                        val prevLane = lanes[laneIdx - 1]
                                                        TextButton(
                                                            onClick = {
                                                                val moveAction = node.moveActionId ?: node.action ?: "move_card"
                                                                val currentQuery = searchQueries.values.firstOrNull { it.isNotEmpty() }
                                                                val currentTab = activeTabs.values.firstOrNull() ?: renderedState?.activeTabId
                                                                val prepared = if (optimisticReconciler != null) {
                                                                    optimisticReconciler.stageKanbanMove(
                                                                        nodeId = node.id,
                                                                        cardId = recId,
                                                                        previousLane = lane,
                                                                        nextLane = prevLane,
                                                                        statusField = statusField,
                                                                        actionId = moveAction,
                                                                        searchQuery = currentQuery,
                                                                        activeTab = currentTab
                                                                    )
                                                                } else {
                                                                    localStatusOverrides[recId] = prevLane
                                                                    null
                                                                }
                                                                dispatchWithContext(
                                                                    moveAction,
                                                                    mapOf("id" to recId, "status_field" to statusField, statusField to prevLane),
                                                                    widgetKind = "KanbanBoard",
                                                                    preparedDispatch = prepared
                                                                )
                                                            },
                                                            modifier = Modifier.m3TouchTarget()
                                                        ) {
                                                            Text("← $prevLane", fontSize = 10.sp, fontFamily = FontFamily.Monospace, color = SelfwareColors.TextSecondary)
                                                        }
                                                    }
                                                    TextButton(
                                                        onClick = {
                                                            val moveAction = node.moveActionId ?: node.action ?: "move_card"
                                                            val currentQuery = searchQueries.values.firstOrNull { it.isNotEmpty() }
                                                            val currentTab = activeTabs.values.firstOrNull() ?: renderedState?.activeTabId
                                                            val prepared = if (optimisticReconciler != null) {
                                                                optimisticReconciler.stageKanbanMove(
                                                                    nodeId = node.id,
                                                                    cardId = recId,
                                                                    previousLane = lane,
                                                                    nextLane = nextLane,
                                                                    statusField = statusField,
                                                                    actionId = moveAction,
                                                                    searchQuery = currentQuery,
                                                                    activeTab = currentTab
                                                                )
                                                            } else {
                                                                localStatusOverrides[recId] = nextLane
                                                                null
                                                            }
                                                            dispatchWithContext(
                                                                moveAction,
                                                                mapOf("id" to recId, "status_field" to statusField, statusField to nextLane),
                                                                widgetKind = "KanbanBoard",
                                                                preparedDispatch = prepared
                                                            )
                                                        },
                                                        modifier = Modifier
                                                            .m3TouchTarget()
                                                            .testTag("kanban_move_${node.id}_$recId")
                                                            .semantics { contentDescription = "Move $cardTitle to $nextLane" }
                                                    ) {
                                                        Text("Move → $nextLane", fontSize = 10.sp, fontFamily = FontFamily.Monospace, color = nodeAccent)
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                if (!node.addActionId.isNullOrEmpty()) {
                    val focusManager = LocalFocusManager.current
                    val keyboardController = LocalSoftwareKeyboardController.current
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        OutlinedTextField(
                            value = quickAddText,
                            onValueChange = { quickAddText = it },
                            placeholder = { Text("Add card to ${lanes.first()}...") },
                            singleLine = true,
                            modifier = Modifier
                                .weight(1f)
                                .testTag("kanban_add_input_${node.id}")
                        )
                        IconButton(
                            onClick = {
                                val trimmed = quickAddText.trim()
                                if (trimmed.isNotEmpty()) {
                                    quickAddText = ""
                                    focusManager.clearFocus()
                                    keyboardController?.hide()
                                    val currentQuery = searchQueries.values.firstOrNull { it.isNotEmpty() }
                                    val currentTab = activeTabs.values.firstOrNull() ?: renderedState?.activeTabId
                                    val prepared = if (optimisticReconciler != null) {
                                        optimisticReconciler.stageKanbanQuickAdd(
                                            nodeId = node.id,
                                            title = trimmed,
                                            lane = lanes.first(),
                                            titleField = titleField,
                                            statusField = statusField,
                                            actionId = node.addActionId,
                                            searchQuery = currentQuery,
                                            activeTab = currentTab
                                        )
                                    } else {
                                        val newId = "local-${localAddedCards.size + 1}"
                                        localAddedCards.add(
                                            mapOf(
                                                "id" to newId,
                                                titleField to trimmed,
                                                statusField to lanes.first()
                                            )
                                        )
                                        null
                                    }
                                    dispatchWithContext(
                                        node.addActionId,
                                        mapOf(
                                            titleField to trimmed,
                                            statusField to lanes.first()
                                        ),
                                        widgetKind = "KanbanBoard",
                                        preparedDispatch = prepared
                                    )
                                }
                            },
                            modifier = Modifier
                                .m3TouchTarget()
                                .testTag("kanban_add_${node.id}")
                                .semantics { contentDescription = "Add card to ${lanes.first()}" }
                        ) {
                            Icon(Icons.Default.AddCircle, contentDescription = "Add card", tint = nodeAccent)
                        }
                    }
                }
            }
        }

        UiNodeKind.FlashcardDeck -> {
            val frontField = node.frontField ?: "front"
            val backField = node.backField ?: "back"
            val stabilityField = node.stabilityField ?: "stability_days"
            val difficultyField = node.difficultyField ?: "difficulty"
            val dueField = node.dueField ?: "due_day"
            val repsField = node.repsField ?: "reps"
            val lapsesField = node.lapsesField ?: "lapses"
            val remoteRecords = filteredCollectionRecords(node, renderedState, searchQueries, searchFilterFields)
            val records = if (remoteRecords.isNotEmpty()) {
                remoteRecords
            } else {
                node.items.map { item ->
                    mapOf(
                        "id" to item.id,
                        frontField to item.title,
                        backField to (item.subtitle ?: item.badge ?: "Answer")
                    )
                }
            }

            val flashSnapshot = optimisticReconciler?.flashcardSnapshot(node.id)
            var localCurrentIndex by remember(node.id) { mutableIntStateOf(0) }
            var localFlipped by remember(node.id) { mutableStateOf(false) }
            var localLastGradeText by remember(node.id) { mutableStateOf<String?>(null) }
            val currentIndex = flashSnapshot?.currentIndex ?: localCurrentIndex
            val flipped = flashSnapshot?.flipped ?: localFlipped
            val lastGradeText = if (optimisticReconciler != null) flashSnapshot?.lastGradeText else localLastGradeText

            Column(
                modifier = widgetModifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text(
                        text = node.title ?: "Flashcards",
                        style = MaterialTheme.typography.titleSmall,
                        color = SelfwareColors.TextPrimary,
                        fontWeight = FontWeight.SemiBold
                    )
                    if (records.isNotEmpty()) {
                        Text(
                            text = "${(currentIndex % records.size) + 1}/${records.size}",
                            fontFamily = FontFamily.Monospace,
                            fontSize = 11.sp,
                            color = SelfwareColors.TextMuted
                        )
                    }
                }

                if (records.isEmpty()) {
                    Text(
                        text = "No flashcards in deck.",
                        style = MaterialTheme.typography.bodySmall,
                        color = SelfwareColors.TextMuted
                    )
                } else {
                    val cardIdx = currentIndex % records.size
                    val rec = records[cardIdx]
                    val recId = rec["id"]?.toString() ?: "card-$cardIdx"
                    val frontText = (rec[frontField] ?: rec["front"] ?: rec["title"] ?: "Front").toString()
                    val backText = (rec[backField] ?: rec["back"] ?: "Back").toString()
                    val cardReps = parseFsrsLong(rec[repsField] ?: rec["reps"] ?: rec["prev_reps"]) ?: 0L
                    val rawCardStability = parseFsrsDouble(rec[stabilityField] ?: rec["stability_days"])?.takeIf { it > 0.0 }
                    val isNewCard = (cardReps == 0L && rawCardStability == null)
                    val stabilityText = if (isNewCard) "new" else formatFsrsNumber(rec[stabilityField] ?: rec["stability_days"], "1.0")
                    val difficultyText = if (isNewCard) "new" else formatFsrsNumber(rec[difficultyField] ?: rec["difficulty"], "5.0")
                    val dueText = (rec[dueField] ?: rec["due_day"] ?: "today").toString()

                    Card(
                        colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
                        border = BorderStroke(1.dp, nodeAccent.copy(alpha = if (flipped) 0.85f else 0.45f)),
                        shape = RoundedCornerShape(12.dp),
                        modifier = Modifier
                            .fillMaxWidth()
                            .m3TouchTarget()
                            .testTag("flashcard_card_${node.id}")
                            .clickable {
                                if (optimisticReconciler != null) {
                                    optimisticReconciler.setFlashcardFlipped(node.id, !flipped)
                                } else {
                                    localFlipped = !localFlipped
                                }
                            }
                            .semantics {
                                contentDescription = if (flipped) {
                                    "Flashcard back: $backText"
                                } else {
                                    "Flashcard front: $frontText. Tap to flip"
                                }
                            }
                    ) {
                        Column(
                            modifier = Modifier.padding(14.dp),
                            verticalArrangement = Arrangement.spacedBy(8.dp)
                        ) {
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.SpaceBetween,
                                verticalAlignment = Alignment.CenterVertically
                            ) {
                                Text(
                                    text = "S=${stabilityText}d · D=$difficultyText · Due $dueText",
                                    fontFamily = FontFamily.Monospace,
                                    fontSize = 10.sp,
                                    color = nodeAccent
                                )
                                Text(
                                    text = if (flipped) "BACK · TAP" else "FRONT · TAP",
                                    fontFamily = FontFamily.Monospace,
                                    fontSize = 10.sp,
                                    color = SelfwareColors.TextMuted
                                )
                            }
                            Text(
                                text = frontText,
                                style = MaterialTheme.typography.titleMedium,
                                fontWeight = FontWeight.SemiBold,
                                color = SelfwareColors.TextPrimary
                            )
                            if (flipped) {
                                HorizontalDivider(color = SelfwareColors.Hairline)
                                Text(
                                    text = backText,
                                    style = MaterialTheme.typography.bodyMedium,
                                    color = HonestStatusLevel.VERIFIED.textColor()
                                )
                            }
                            lastGradeText?.let { graded ->
                                Text(
                                    text = "Last review: $graded",
                                    fontFamily = FontFamily.Monospace,
                                    fontSize = 10.sp,
                                    color = SelfwareColors.TextSecondary
                                )
                            }
                        }
                    }

                    val grades = listOf(1 to "Again", 2 to "Hard", 3 to "Good", 4 to "Easy")
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        grades.forEach { (grade, label) ->
                            OutlinedButton(
                                onClick = {
                                    val reviewAction = node.reviewActionId ?: node.action ?: "review_card"
                                    val currentQuery = searchQueries.values.firstOrNull { it.isNotEmpty() }
                                    val currentTab = activeTabs.values.firstOrNull() ?: renderedState?.activeTabId
                                    val reviewInputs = buildCanonicalFsrs5ReviewInputs(
                                        cardId = recId,
                                        grade = grade,
                                        record = rec,
                                        stabilityField = stabilityField,
                                        difficultyField = difficultyField,
                                        appState = appState,
                                        renderedStateValues = renderedState?.stateValues.orEmpty(),
                                        dueField = dueField,
                                        repsField = repsField,
                                        lapsesField = lapsesField
                                    )
                                    val prepared = if (optimisticReconciler != null) {
                                        optimisticReconciler.stageFlashcardReview(
                                            nodeId = node.id,
                                            cardId = recId,
                                            grade = grade,
                                            gradeLabel = label,
                                            deckSize = records.size,
                                            actionId = reviewAction,
                                            searchQuery = currentQuery,
                                            activeTab = currentTab,
                                            record = rec,
                                            stabilityField = stabilityField,
                                            difficultyField = difficultyField,
                                            appState = appState,
                                            renderedStateValues = renderedState?.stateValues.orEmpty(),
                                            dueField = dueField,
                                            repsField = repsField,
                                            lapsesField = lapsesField
                                        )
                                    } else {
                                        localLastGradeText = "$label ($grade)"
                                        localFlipped = false
                                        if (records.size > 1) {
                                            localCurrentIndex = (cardIdx + 1) % records.size
                                        }
                                        null
                                    }
                                    dispatchWithContext(
                                        reviewAction,
                                        reviewInputs,
                                        widgetKind = "FlashcardDeck",
                                        preparedDispatch = prepared
                                    )
                                },
                                border = BorderStroke(1.dp, nodeAccent.copy(alpha = 0.55f)),
                                contentPadding = PaddingValues(horizontal = 4.dp, vertical = 8.dp),
                                modifier = Modifier
                                    .weight(1f)
                                    .m3TouchTarget()
                                    .testTag("flashcard_grade_${node.id}_$grade")
                                    .semantics { contentDescription = "FSRS grade $grade $label" }
                            ) {
                                Text(
                                    text = "$grade $label",
                                    fontFamily = FontFamily.Monospace,
                                    fontSize = 10.sp,
                                    maxLines = 1,
                                    color = SelfwareColors.TextPrimary
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}

// MARK: - Live State & Collection Resolution Helpers

private fun widgetAccessibilityModifier(node: UiNode): Modifier {
    val wireKind = if (node.kind == UiNodeKind.DatePicker && node.timeOnly) {
        "TimePicker"
    } else {
        node.kind.wireName
    }
    val tag = "widget_${wireKind}_${node.id}"
    val label = node.title?.takeIf { it.isNotBlank() }
        ?: node.text?.takeIf { it.isNotBlank() }
        ?: node.placeholder?.takeIf { it.isNotBlank() }
        ?: node.prompt?.takeIf { it.isNotBlank() }
        ?: node.id
    val desc = "${wireKind}: $label"
    return Modifier
        .testTag(tag)
        .semantics { contentDescription = desc }
}

internal fun resolveSuggestionChipsSourceKey(node: UiNode): String =
    node.sourceKey ?: node.valueKey ?: node.stateKey ?: "proactive_chips"

internal fun normalizeKanbanColumns(columns: List<String>): List<String> =
    columns.asSequence()
        .map { it.trim() }
        .filter { it.isNotEmpty() }
        .take(8)
        .toList()
        .ifEmpty { listOf("To Do", "In Progress", "Done") }

internal fun resolveSuggestionChips(
    node: UiNode,
    sourceKey: String,
    renderedState: RenderedAppState?,
    appState: Map<String, String>
): List<String> {
    fun extractFromAny(raw: Any?): List<String> = when (raw) {
        is List<*> -> raw.mapNotNull { item ->
            when (item) {
                is Map<*, *> -> sequenceOf(
                    item["chip_label"],
                    item["label"],
                    item["title"],
                    item["text"],
                    item["value"],
                    item["voice_prompt"],
                    item["prompt"]
                ).mapNotNull { it?.toString()?.trim() }.firstOrNull { it.isNotEmpty() }
                else -> item?.toString()?.trim()
            }
        }.filter { it.isNotEmpty() }
        is String -> raw.split(",", "|", ";").map { it.trim() }.filter { it.isNotEmpty() }
        else -> emptyList()
    }

    val fromStateValues = extractFromAny(renderedState?.stateValues?.get(sourceKey))
    if (fromStateValues.isNotEmpty()) return fromStateValues
    val fromAppState = extractFromAny(appState[sourceKey])
    if (fromAppState.isNotEmpty()) return fromAppState
    if (node.options.isNotEmpty()) return node.options
    if (node.items.isNotEmpty()) return node.items.map { it.title }
    return emptyList()
}

private fun formatFsrsNumber(raw: Any?, fallback: String): String = when (raw) {
    is Number -> String.format(Locale.US, "%.1f", raw.toDouble())
    is String -> raw.toDoubleOrNull()?.let { String.format(Locale.US, "%.1f", it) } ?: raw.ifBlank { fallback }
    else -> fallback
}

private fun typedInputsMap(appState: Map<String, String>): Map<String, Any?> =
    appState.mapValues { (_, raw) ->
        val trimmed = raw.trim()
        when {
            trimmed.equals("true", ignoreCase = true) -> true
            trimmed.equals("false", ignoreCase = true) -> false
            trimmed.toLongOrNull() != null -> trimmed.toLong()
            trimmed.toDoubleOrNull() != null -> trimmed.toDouble()
            else -> raw
        }
    }

private fun resolveMetricValue(
    node: UiNode,
    renderedState: RenderedAppState?,
    appState: Map<String, String>
): String {
    val vk = node.valueKey
    if (!vk.isNullOrEmpty()) {
        renderedState?.metrics?.get(vk)?.takeIf { it.isNotEmpty() }?.let { return it }
        renderedState?.stringStateValues?.get(vk)?.takeIf { it.isNotEmpty() }?.let { return it }
        appState[vk]?.takeIf { it.isNotEmpty() }?.let { return it }
    }
    return node.value ?: "—"
}

private fun resolveProgressRatio(
    nodeId: String,
    key: String,
    literalValue: String?,
    goal: Double,
    renderedState: RenderedAppState?,
    appState: Map<String, String>
): Double {
    (renderedState?.progress?.get(nodeId) ?: renderedState?.progress?.get(key))?.let { p ->
        return (if (p > 1.0 && goal > 1.0) p / goal else p).coerceIn(0.0, 1.0)
    }
    renderedState?.metrics?.get(key)?.toDoubleOrNull()?.let { m ->
        return (m / goal).coerceIn(0.0, 1.0)
    }
    appState[key]?.toDoubleOrNull()?.let { s ->
        return (s / goal).coerceIn(0.0, 1.0)
    }
    literalValue?.toDoubleOrNull()?.let { lit ->
        return (if (lit <= 1.0) lit else lit / goal).coerceIn(0.0, 1.0)
    }
    return 0.0
}

private val LocalSearchFilterFields = compositionLocalOf<Map<String, List<String>>> { emptyMap() }

private fun collectSearchFilterFields(root: UiNode): Map<String, List<String>> {
    val map = mutableMapOf<String, List<String>>()
    fun walk(node: UiNode, depth: Int) {
        if (depth >= MAX_RENDER_DEPTH) return
        if (node.kind == UiNodeKind.SearchBar && node.filterFields.isNotEmpty()) {
            val targetKey = node.collection ?: node.stateKey ?: "*"
            map[targetKey] = node.filterFields
        }
        node.children.forEach { walk(it, depth + 1) }
        node.tabs.forEach { walk(it.content, depth + 1) }
    }
    walk(root, 0)
    return map
}

private fun filteredCollectionRecords(
    node: UiNode,
    renderedState: RenderedAppState?,
    searchQueries: Map<String, String>,
    searchFilterFields: Map<String, List<String>> = emptyMap()
): List<Map<String, Any?>> {
    val colKey = node.collection ?: node.stateKey ?: return emptyList()
    val records = renderedState?.collections?.get(colKey) ?: return emptyList()
    val query = (searchQueries[colKey] ?: searchQueries["*"]).orEmpty().trim().lowercase()
    if (query.isEmpty()) return records
    val fields = searchFilterFields[colKey] ?: searchFilterFields["*"] ?: node.filterFields
    return records.filter { rec ->
        if (fields.isNotEmpty()) {
            fields.any { field -> rec[field]?.toString()?.lowercase()?.contains(query) == true }
        } else {
            rec.values.any { it?.toString()?.lowercase()?.contains(query) == true }
        }
    }
}

private fun resolveChartPoints(
    node: UiNode,
    renderedState: RenderedAppState?,
    searchQueries: Map<String, String>,
    searchFilterFields: Map<String, List<String>> = emptyMap(),
    maxCount: Int?
): List<UiChartPoint> {
    if (node.points.isNotEmpty()) {
        return if (maxCount != null && maxCount > 0 && node.points.size > maxCount) {
            node.points.takeLast(maxCount)
        } else {
            node.points
        }
    }
    val records = filteredCollectionRecords(node, renderedState, searchQueries, searchFilterFields)
    if (records.isEmpty()) return emptyList()
    val xKey = node.xField ?: "label"
    val yKey = node.yField ?: "value"
    val mapped = records.mapIndexedNotNull { idx, rec ->
        val label = (rec[xKey] ?: rec["date"] ?: rec["day"] ?: rec["time"] ?: rec["title"] ?: "#${idx + 1}").toString()
        val rawY = rec[yKey] ?: rec["value"] ?: rec["severity"] ?: rec["amount"] ?: rec["count"] ?: rec["ml"]
        val yVal = when (rawY) {
            is Number -> rawY.toDouble()
            is String -> rawY.toDoubleOrNull()
            else -> null
        } ?: return@mapIndexedNotNull null
        UiChartPoint(id = rec["id"]?.toString() ?: "$label-$idx", label = label, value = yVal)
    }
    return if (maxCount != null && maxCount > 0 && mapped.size > maxCount) mapped.takeLast(maxCount) else mapped
}

private fun resolveListItems(
    node: UiNode,
    renderedState: RenderedAppState?,
    searchQueries: Map<String, String>,
    searchFilterFields: Map<String, List<String>> = emptyMap()
): List<UiListItem> {
    val records = filteredCollectionRecords(node, renderedState, searchQueries, searchFilterFields)
    if (records.isNotEmpty()) {
        return records.mapIndexed { idx, rec ->
            val id = rec["id"]?.toString() ?: "${node.id}-rec-$idx"
            val title = (rec["title"] ?: rec["label"] ?: rec["name"] ?: rec["trigger"] ?: rec["category"] ?: rec["notes"] ?: "Entry ${idx + 1}").toString()
            val badge = rec["badge"]?.toString()
                ?: rec["severity"]?.let { "$it/10" }
                ?: rec["amount"]?.let { "\$$it" }
                ?: rec["status"]?.toString()
            val subtitle = rec.entries
                .filter { (k, _) -> k !in setOf("id", "title", "label", "name", "badge") }
                .sortedBy { it.key }
                .take(3)
                .joinToString(" · ") { (k, v) -> "$k: ${v ?: ""}" }
                .ifEmpty { null }
            UiListItem(id = id, title = title, subtitle = subtitle, badge = badge)
        }
    }
    val colKey = node.collection ?: node.stateKey ?: ""
    val query = (searchQueries[colKey] ?: searchQueries["*"]).orEmpty().trim().lowercase()
    if (query.isEmpty()) return node.items
    return node.items.filter { item ->
        item.title.lowercase().contains(query) ||
            (item.subtitle?.lowercase()?.contains(query) == true) ||
            (item.badge?.lowercase()?.contains(query) == true)
    }
}

private fun resolveTableRows(
    node: UiNode,
    renderedState: RenderedAppState?,
    searchQueries: Map<String, String>,
    searchFilterFields: Map<String, List<String>> = emptyMap()
): List<List<String>> {
    val records = filteredCollectionRecords(node, renderedState, searchQueries, searchFilterFields)
    if (records.isNotEmpty()) {
        val keys = node.columnKeys.ifEmpty { records.first().keys.sorted() }
        return records.map { rec ->
            keys.map { k -> (rec[k] ?: rec[k.lowercase()] ?: "—").toString() }
        }
    }
    return node.rows
}

private fun formatCompactDouble(value: Double): String =
    if (value % 1.0 == 0.0 && abs(value) < 1e12) value.toLong().toString()
    else String.format(Locale.US, "%.1f", value)

private fun formatIsoDate(date: Date, includeTime: Boolean): String {
    val pattern = if (includeTime) "yyyy-MM-dd'T'HH:mm" else "yyyy-MM-dd"
    return SimpleDateFormat(pattern, Locale.US).format(date)
}

private fun mapTabIcon(name: String): ImageVector = when (name.lowercase()) {
    "overview", "home", "dashboard", "house" -> Icons.Default.Dashboard
    "chart", "charts", "stats", "analytics", "bar", "trends" -> Icons.Default.BarChart
    "history", "list", "entries", "records" -> Icons.Default.History
    "timer", "clock", "focus", "pomodoro" -> Icons.Default.Timer
    "check", "checklist", "habits", "tasks" -> Icons.Default.Checklist
    "settings", "gear", "config" -> Icons.Default.Settings
    "calendar", "date", "schedule" -> Icons.Default.CalendarToday
    else -> Icons.Default.Widgets
}

// MARK: - Native Canvas Charts, Checklist & Countdown Timer

@Composable
private fun SubstrateLineChart(
    title: String?,
    unit: String?,
    points: List<UiChartPoint>,
    accentColor: Color,
    modifier: Modifier = Modifier
) {
    Card(
        colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
        border = BorderStroke(1.dp, SelfwareColors.Hairline),
        shape = RoundedCornerShape(12.dp),
        modifier = modifier.fillMaxWidth()
    ) {
        Column(
            modifier = Modifier.padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                Text(
                    text = title ?: "Line Chart",
                    style = MaterialTheme.typography.titleSmall,
                    color = SelfwareColors.TextPrimary,
                    fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.weight(1f)
                )
                points.lastOrNull()?.let { last ->
                    Text(
                        text = formatNumericValueWithUnit(String.format(Locale.US, "%.1f", last.value), unit),
                        fontFamily = FontFamily.Monospace,
                        fontWeight = FontWeight.SemiBold,
                        fontSize = 12.sp,
                        color = accentColor
                    )
                }
            }

            if (points.size < 2) {
                Text(
                    text = "Need at least 2 points to plot series.",
                    style = MaterialTheme.typography.bodySmall,
                    color = SelfwareColors.TextMuted
                )
            } else {
                val minVal = points.minOf { it.value }
                val maxVal = points.maxOf { it.value }
                val span = max(maxVal - minVal, 1e-6)
                val hairlineColor = SelfwareColors.Hairline

                Canvas(
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(150.dp)
                ) {
                    val inset = 12.dp.toPx()
                    val plotHeight = size.height - inset * 2
                    val dash = PathEffect.dashPathEffect(floatArrayOf(8f, 8f), 0f)

                    for (step in 0..3) {
                        val y = inset + plotHeight * step / 3f
                        drawLine(
                            color = hairlineColor,
                            start = Offset(0f, y),
                            end = Offset(size.width, y),
                            strokeWidth = 1.dp.toPx(),
                            pathEffect = dash
                        )
                    }

                    val linePath = Path()
                    val coords = points.mapIndexed { idx, pt ->
                        val x = size.width * idx / max(points.lastIndex, 1).toFloat()
                        val norm = ((pt.value - minVal) / span).toFloat()
                        val y = (size.height - inset) - norm * plotHeight
                        Offset(x, y)
                    }

                    coords.forEachIndexed { idx, offset ->
                        if (idx == 0) linePath.moveTo(offset.x, offset.y) else linePath.lineTo(offset.x, offset.y)
                    }

                    drawPath(
                        path = linePath,
                        color = accentColor,
                        style = Stroke(width = 2.5.dp.toPx(), cap = StrokeCap.Round, join = StrokeJoin.Round)
                    )

                    coords.forEach { offset ->
                        drawCircle(color = accentColor, radius = 3.5.dp.toPx(), center = offset)
                    }
                }

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text(points.first().label, fontFamily = FontFamily.Monospace, fontSize = 11.sp, color = SelfwareColors.TextMuted, maxLines = 1)
                    Text(
                        text = String.format(Locale.US, "Min %.1f · Max %.1f", minVal, maxVal),
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        color = SelfwareColors.TextMuted,
                        textAlign = TextAlign.Center,
                        modifier = Modifier.weight(1f)
                    )
                    Text(points.last().label, fontFamily = FontFamily.Monospace, fontSize = 11.sp, color = SelfwareColors.TextMuted, maxLines = 1)
                }
            }
        }
    }
}

@Composable
private fun SubstrateBarChart(
    title: String?,
    unit: String?,
    points: List<UiChartPoint>,
    accentColor: Color,
    modifier: Modifier = Modifier
) {
    Card(
        colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
        border = BorderStroke(1.dp, SelfwareColors.Hairline),
        shape = RoundedCornerShape(12.dp),
        modifier = modifier.fillMaxWidth()
    ) {
        Column(
            modifier = Modifier.padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                Text(
                    text = title ?: "Bar Chart",
                    style = MaterialTheme.typography.titleSmall,
                    color = SelfwareColors.TextPrimary,
                    fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.weight(1f)
                )
                points.maxByOrNull { it.value }?.let { peak ->
                    Text(
                        text = "Peak ${formatNumericValueWithUnit(String.format(Locale.US, "%.1f", peak.value), unit)}",
                        fontFamily = FontFamily.Monospace,
                        fontWeight = FontWeight.SemiBold,
                        fontSize = 12.sp,
                        color = accentColor
                    )
                }
            }

            if (points.isEmpty()) {
                Text(
                    text = "Log entries to populate bar chart.",
                    style = MaterialTheme.typography.bodySmall,
                    color = SelfwareColors.TextMuted
                )
            } else {
                val maxVal = max(points.maxOf { it.value }, 1e-6)
                val hairlineColor = SelfwareColors.Hairline
                Canvas(
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(148.dp)
                ) {
                    val gap = 6.dp.toPx()
                    val count = points.size.coerceAtLeast(1)
                    val barWidth = ((size.width - gap * (count - 1)) / count).coerceAtLeast(8f)
                    val corner = CornerRadius(4.dp.toPx(), 4.dp.toPx())
                    val dash = PathEffect.dashPathEffect(floatArrayOf(8f, 8f), 0f)

                    for (step in 0..2) {
                        val y = size.height * step / 2f
                        drawLine(
                            color = hairlineColor,
                            start = Offset(0f, y),
                            end = Offset(size.width, y),
                            strokeWidth = 1.dp.toPx(),
                            pathEffect = dash
                        )
                    }

                    val brush = Brush.verticalGradient(
                        colors = listOf(accentColor, accentColor.copy(alpha = 0.5f))
                    )
                    points.forEachIndexed { idx, pt ->
                        val ratio = (pt.value / maxVal).toFloat().coerceIn(0.05f, 1f)
                        val h = size.height * ratio
                        val left = idx * (barWidth + gap)
                        drawRoundRect(
                            brush = brush,
                            topLeft = Offset(left, size.height - h),
                            size = Size(barWidth, h),
                            cornerRadius = corner
                        )
                    }
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(if (points.size <= 6) 8.dp else 4.dp)
                ) {
                    points.forEach { pt ->
                        Text(
                            text = pt.label.take(4),
                            fontFamily = FontFamily.Monospace,
                            fontSize = 9.sp,
                            color = SelfwareColors.TextMuted,
                            maxLines = 1,
                            textAlign = TextAlign.Center,
                            modifier = Modifier.weight(1f)
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun SubstrateChecklistWidget(
    title: String?,
    records: List<Map<String, Any?>>,
    fallbackItems: List<UiListItem>,
    labelField: String,
    checkedField: String,
    canQuickAdd: Boolean,
    accentColor: Color,
    localOverrides: MutableMap<String, Boolean>,
    localAddedItems: MutableList<Map<String, Any?>>,
    onToggle: (itemId: String, previousChecked: Boolean, nextChecked: Boolean) -> Unit,
    onAdd: (text: String) -> Unit,
    modifier: Modifier = Modifier
) {
    var quickAdd by remember { mutableStateOf("") }

    val baseEntries: List<Triple<String, String, Boolean>> = if (records.isNotEmpty()) {
        records.mapIndexed { idx, rec ->
            val id = rec["id"]?.toString() ?: "chk-$idx"
            val label = (rec[labelField] ?: rec["label"] ?: rec["title"] ?: "Item ${idx + 1}").toString()
            val remote = when (val raw = rec[checkedField] ?: rec["checked"]) {
                is Boolean -> raw
                is Number -> raw.toInt() != 0
                is String -> raw.equals("true", ignoreCase = true) || raw == "1"
                else -> false
            }
            Triple(id, label, localOverrides[id] ?: remote)
        }
    } else {
        fallbackItems.map { item ->
            val init = item.badge?.equals("done", ignoreCase = true) == true
            Triple(item.id, item.title, localOverrides[item.id] ?: init)
        }
    }
    val existingLabels = baseEntries.map { it.second.trim().lowercase(Locale.US) }.toSet()
    val entries: List<Triple<String, String, Boolean>> = buildList {
        addAll(baseEntries)
        localAddedItems.forEach { added ->
            val id = added["id"]?.toString() ?: return@forEach
            val label = (added[labelField] ?: added["label"] ?: "").toString()
            if (label.isNotBlank() && label.trim().lowercase(Locale.US) !in existingLabels) {
                val initChecked = (added[checkedField] as? Boolean) ?: false
                add(Triple(id, label, localOverrides[id] ?: initChecked))
            }
        }
    }

    Card(
        colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
        border = BorderStroke(1.dp, SelfwareColors.Hairline),
        shape = RoundedCornerShape(12.dp),
        modifier = modifier.fillMaxWidth()
    ) {
        Column(
            modifier = Modifier.padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            if (!title.isNullOrEmpty()) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text(
                        text = title,
                        style = MaterialTheme.typography.titleSmall,
                        color = SelfwareColors.TextPrimary,
                        fontWeight = FontWeight.SemiBold,
                        modifier = Modifier.weight(1f)
                    )
                    val doneCount = entries.count { it.third }
                    Text(
                        text = "$doneCount/${entries.size}",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 12.sp,
                        fontWeight = FontWeight.SemiBold,
                        color = accentColor
                    )
                }
            }

            if (entries.isEmpty()) {
                Text(
                    text = "No checklist items yet. Add one below.",
                    style = MaterialTheme.typography.bodySmall,
                    color = SelfwareColors.TextMuted
                )
            } else {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(SelfwareColors.PanelAlt, RoundedCornerShape(10.dp))
                ) {
                    entries.forEachIndexed { idx, (itemId, label, checked) ->
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .m3TouchTarget()
                                .clickable {
                                    val next = !checked
                                    onToggle(itemId, checked, next)
                                }
                                .padding(horizontal = 8.dp, vertical = 4.dp),
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Checkbox(
                                checked = checked,
                                onCheckedChange = { next ->
                                    onToggle(itemId, checked, next)
                                },
                                colors = CheckboxDefaults.colors(
                                    checkedColor = accentColor,
                                    checkmarkColor = contrastContentColor(accentColor)
                                )
                            )
                            Text(
                                text = label,
                                style = MaterialTheme.typography.bodyMedium,
                                color = if (checked) SelfwareColors.TextMuted else SelfwareColors.TextPrimary,
                                textDecoration = if (checked) TextDecoration.LineThrough else TextDecoration.None
                            )
                        }
                        if (idx < entries.lastIndex) {
                            HorizontalDivider(color = SelfwareColors.Hairline)
                        }
                    }
                }
            }

            if (canQuickAdd) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    OutlinedTextField(
                        value = quickAdd,
                        onValueChange = { quickAdd = it },
                        placeholder = { Text("Quick add item...") },
                        singleLine = true,
                        modifier = Modifier.weight(1f)
                    )
                    IconButton(
                        onClick = {
                            val trimmed = quickAdd.trim()
                            if (trimmed.isNotEmpty()) {
                                quickAdd = ""
                                onAdd(trimmed)
                            }
                        },
                        modifier = Modifier.m3TouchTarget()
                    ) {
                        Icon(Icons.Default.AddCircle, contentDescription = "Add item", tint = accentColor)
                    }
                }
            }
        }
    }
}

@Composable
private fun SubstrateTimerWidget(
    title: String,
    initialSeconds: Int,
    actionId: String?,
    accentColor: Color,
    onSaveSession: (actionId: String, elapsedSeconds: Int, completed: Boolean) -> Unit,
    modifier: Modifier = Modifier
) {
    var remaining by remember(initialSeconds) { mutableIntStateOf(initialSeconds) }
    var running by remember { mutableStateOf(false) }

    LaunchedEffect(running, remaining) {
        if (running && remaining > 0) {
            delay(1000L)
            remaining -= 1
            if (remaining == 0) {
                running = false
                if (!actionId.isNullOrEmpty()) {
                    onSaveSession(actionId, initialSeconds, true)
                }
            }
        }
    }

    val elapsed = (initialSeconds - remaining).coerceAtLeast(0)
    val formatted = if (remaining >= 3600) {
        String.format(Locale.US, "%d:%02d:%02d", remaining / 3600, (remaining % 3600) / 60, remaining % 60)
    } else {
        String.format(Locale.US, "%02d:%02d", remaining / 60, remaining % 60)
    }

    Column(
        modifier = modifier
            .fillMaxWidth()
            .background(SelfwareColors.Panel, RoundedCornerShape(10.dp))
            .border(BorderStroke(1.dp, SelfwareColors.Hairline), RoundedCornerShape(10.dp))
            .padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp)
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text(title, fontFamily = FontFamily.Monospace, fontSize = 11.sp, color = SelfwareColors.TextSecondary)
                Text(
                    text = formatted,
                    fontFamily = FontFamily.Monospace,
                    fontWeight = FontWeight.Bold,
                    fontSize = if (formatted.length > 5) 20.sp else 25.sp,
                    maxLines = 1,
                    softWrap = false,
                    color = if (remaining == 0) SelfwareColors.StatusVerified else SelfwareColors.TextPrimary
                )
            }
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Button(
                    onClick = {
                        if (remaining == 0) remaining = initialSeconds
                        running = !running
                    },
                    contentPadding = PaddingValues(horizontal = 14.dp, vertical = 8.dp),
                    colors = ButtonDefaults.buttonColors(containerColor = accentColor),
                    modifier = Modifier.m3TouchTarget()
                ) {
                    Text(if (running) "Pause" else "Start", color = contrastContentColor(accentColor), fontWeight = FontWeight.SemiBold)
                }
                OutlinedButton(
                    onClick = {
                        running = false
                        remaining = initialSeconds
                    },
                    contentPadding = PaddingValues(horizontal = 14.dp, vertical = 8.dp),
                    modifier = Modifier.m3TouchTarget()
                ) {
                    Text("Reset")
                }
            }
        }
        if (!actionId.isNullOrEmpty() && (elapsed > 0 || remaining == 0)) {
            OutlinedButton(
                onClick = {
                    running = false
                    onSaveSession(actionId, max(1, elapsed), remaining == 0)
                },
                border = BorderStroke(1.dp, accentColor),
                modifier = Modifier
                    .fillMaxWidth()
                    .m3TouchTarget()
            ) {
                Text("Save Session (${max(1, elapsed)}s)", color = accentColor, fontFamily = FontFamily.Monospace)
            }
        }
    }
}

/** Lightweight inline markdown formatter supporting **bold**, *italic*, and `code` spans safely. */
private fun parseInlineMarkdown(source: String, accentColor: Color) = buildAnnotatedString {
    var idx = 0
    while (idx < source.length) {
        when {
            source.startsWith("**", idx) -> {
                val end = source.indexOf("**", idx + 2)
                if (end > idx + 2) {
                    withStyle(SpanStyle(fontWeight = FontWeight.Bold)) {
                        append(source.substring(idx + 2, end))
                    }
                    idx = end + 2
                } else {
                    append(source[idx++])
                }
            }
            source[idx] == '`' -> {
                val end = source.indexOf('`', idx + 1)
                if (end > idx + 1) {
                    withStyle(SpanStyle(fontFamily = FontFamily.Monospace, color = accentColor)) {
                        append(source.substring(idx + 1, end))
                    }
                    idx = end + 1
                } else {
                    append(source[idx++])
                }
            }
            source[idx] == '*' -> {
                val end = source.indexOf('*', idx + 1)
                if (end > idx + 1) {
                    withStyle(SpanStyle(fontStyle = FontStyle.Italic)) {
                        append(source.substring(idx + 1, end))
                    }
                    idx = end + 1
                } else {
                    append(source[idx++])
                }
            }
            else -> append(source[idx++])
        }
    }
}
