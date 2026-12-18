package design.selfware.substrate.ui

import android.app.Activity
import android.content.ContextWrapper
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Undo
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.DarkMode
import androidx.compose.material.icons.filled.GridView
import androidx.compose.material.icons.filled.LightMode
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Shield
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.view.WindowCompat
import design.selfware.substrate.bridge.HexColor
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.security.MessageDigest
import java.util.Locale
import kotlin.math.max
import kotlin.math.min

// ============================================================================
// MARK: - 1. Shared 1:1 Cross-Platform Constants & Test Tags (`ComposableStudioConstants`)
// ============================================================================

object ComposableStudioConstants {
    const val SCHEMA_VERSION: String = "selfware.composable_component_studio.v1"

    /** Razor-mitered `0dp` folio plate corners (zero rounded cards). */
    const val PLATE_CORNER_RADIUS_DP: Int = KaleidoArchivalConstants.PLATE_CORNER_RADIUS_DP

    /** Micro-chamfered `2dp` letterpress stamp/button corners (zero rounded pills). */
    const val STAMP_CORNER_RADIUS_DP: Int = KaleidoArchivalConstants.STAMP_CORNER_RADIUS_DP

    /** Strict upper bound across every primitive (`<= 2dp`). */
    const val MAX_ALLOWED_CORNER_RADIUS_DP: Int = KaleidoArchivalConstants.MAX_ALLOWED_CORNER_RADIUS_DP

    /** Sharp `1dp` outer & inner double intaglio border stroke. */
    const val FRAME_BORDER_WIDTH_DP: Int = KaleidoArchivalConstants.FRAME_BORDER_WIDTH_DP

    /** Hard zero-blur `2dp` offset letterpress / intaglio shadow. */
    const val LETTERPRESS_SHADOW_OFFSET_DP: Int = KaleidoArchivalConstants.LETTERPRESS_SHADOW_OFFSET_DP

    /** WCAG 2.1 AAA body ink contrast threshold (`>= 7.0:1`). */
    const val MIN_BODY_INK_CONTRAST: Double = 7.0

    /** WCAG 2.1 SC 1.4.11 UI & chart non-text accent contrast threshold (`>= 3.0:1`). */
    const val MIN_UI_ACCENT_CONTRAST: Double = 3.0

    /** Responsive 2-column Tablet Folio Spread breakpoint (`>= 600dp`). */
    const val TABLET_FOLIO_SPREAD_BREAKPOINT_DP: Float = 600f

    /** Minimum interactive hit target on Android (`>= 48dp`). */
    const val MIN_HIT_TARGET_DP: Int = 48

    /** Maximum chain length accepted by `tryComposeChain`. */
    const val MAX_CHAIN_LENGTH: Int = 8

    /** Max chart ticks on phone vs tablet to prevent label overlap. */
    const val MAX_PHONE_CHART_TICKS: Int = 6
    const val MAX_TABLET_CHART_TICKS: Int = 12

    /** Focus acoustic cap (`<= 75.0 dBA`). */
    const val MAX_FOCUS_MASKER_DBA: Double = 75.0

    /** Mononote lock-screen pin cap (`active_notes <= 1`). */
    const val MONONOTE_MAX_ACTIVE_PINS: Int = 1

    /** Strict zero-cloud egress invariant (`0 B`). */
    const val CLOUD_EGRESS_BYTES: Long = 0L

    // Canonical Kaleido Archival Day & Nocturne Intaglio Night Hex Tokens
    const val DAY_CANVAS_HEX: String = "#F4EFE4"
    const val DAY_PLATE_HEX: String = "#FAF7F0"
    const val DAY_WELL_HEX: String = "#EFE9DC"
    const val DAY_BODY_INK_HEX: String = "#181A18"
    const val DAY_ACCENT_HEX: String = "#9E2A2B"

    const val NIGHT_CANVAS_HEX: String = "#101210"
    const val NIGHT_PLATE_HEX: String = "#171A17"
    const val NIGHT_WELL_HEX: String = "#121512"
    const val NIGHT_BODY_INK_HEX: String = "#EDE7DA"
    const val NIGHT_ACCENT_HEX: String = "#E09F3E"

    // Shell, Launcher & 5 Tabs testTags (shared 1:1 with iOS accessibilityIdentifiers)
    const val COMP_STUDIO_SHEET: String = "composable_component_studio_sheet"
    const val COMP_STUDIO_SCROLL_VIEW: String = "composable_component_scroll_view"
    const val COMP_STUDIO_CLOSE_BTN: String = "comp_studio_close_btn"
    const val COMP_STUDIO_DAY_NIGHT_TOGGLE: String = "comp_studio_day_night_toggle"
    const val COMP_BTN_UNDO: String = "comp_btn_undo"
    const val COMP_STUDIO_EGRESS_BADGE: String = "comp_studio_egress_badge"

    const val COMP_TAB_WORKFLOWS: String = "comp_tab_workflows"
    const val COMP_TAB_REMINDERS: String = "comp_tab_reminders"
    const val COMP_TAB_PRODUCTIVITY: String = "comp_tab_productivity"
    const val COMP_TAB_CHARTS: String = "comp_tab_charts"
    const val COMP_TAB_COMPOSER: String = "comp_tab_composer"

    // Chart & Composer interactive control tags
    const val COMP_BTN_CHART_DATASET_TOGGLE: String = "comp_btn_chart_dataset_toggle"
    const val COMP_COMPOSER_WORKBENCH_CARD: String = "comp_composer_workbench_card"
    const val COMP_COMPOSER_PREVIEW_CARD: String = "comp_composer_preview_card"
    const val COMP_BTN_PRESET_CROSS_DOMAIN: String = "comp_btn_preset_cross_domain"
    const val COMP_BTN_PRESET_BUDGET_CHART: String = "comp_btn_preset_budget_chart"
    const val COMP_BTN_PRESET_WORKFLOW_AIRLOCK: String = "comp_btn_preset_workflow_airlock"
    const val COMP_BTN_PRESET_MISMATCH_PROBE: String = "comp_btn_preset_mismatch_probe"
    const val COMP_BTN_COMPOSE_RUN: String = "comp_btn_compose_run"

    // Custom Port-to-Port Edge Wiring & .swapp.json App Forge Cartridge tags (kept out of 52-ID parity digest)
    const val COMP_BTN_WIRE_CLEAR: String = "comp_btn_wire_clear"
    const val COMP_BTN_WIRE_POP_LAST: String = "comp_btn_wire_pop_last"
    const val COMP_BTN_SAVE_SWAPP_CARTRIDGE: String = "comp_btn_save_swapp_cartridge"
    const val COMP_SWAPP_CARTRIDGE_LEDGER: String = "comp_swapp_cartridge_ledger"
    const val APP_FORGE_SUBDIR: String = "app_forge"

    // MainActivity & SelfwareSubstrateApp Entry Launcher Card testTag
    const val OPEN_COMPOSABLE_STUDIO: String = "open_composable_component_studio"

    // 16 Canonical Component IDs
    const val WF_TRIGGER_GATE: String = "wf_trigger_gate"
    const val WF_TAINT_AIRLOCK: String = "wf_taint_airlock"
    const val WF_HUMAN_SIGNOFF: String = "wf_human_signoff"
    const val WF_SNAPSHOT_COMMIT: String = "wf_snapshot_commit"

    const val REM_CADENCE_ALARM: String = "rem_cadence_alarm"
    const val REM_GRACE_SNOOZE: String = "rem_grace_snooze"
    const val REM_SINGLE_PIN: String = "rem_single_pin"
    const val REM_BIOMETRIC_NUDGE: String = "rem_biometric_nudge"

    const val PROD_INBOX_TRIAGE: String = "prod_inbox_triage"
    const val PROD_FOCUS_TIMER: String = "prod_focus_timer"
    const val PROD_CHECKLIST_ANVIL: String = "prod_checklist_anvil"
    const val PROD_BUDGET_TALLY: String = "prod_budget_tally"

    const val CHART_WORKFLOW_SPARK: String = "chart_workflow_spark"
    const val CHART_FOCUS_LINE: String = "chart_focus_line"
    const val CHART_HABIT_BARS: String = "chart_habit_bars"
    const val CHART_BUDGET_PROGRESS: String = "chart_budget_progress"

    val allComponentIds: List<String> = listOf(
        WF_TRIGGER_GATE,
        WF_TAINT_AIRLOCK,
        WF_HUMAN_SIGNOFF,
        WF_SNAPSHOT_COMMIT,
        REM_CADENCE_ALARM,
        REM_GRACE_SNOOZE,
        REM_SINGLE_PIN,
        REM_BIOMETRIC_NUDGE,
        PROD_INBOX_TRIAGE,
        PROD_FOCUS_TIMER,
        PROD_CHECKLIST_ANVIL,
        PROD_BUDGET_TALLY,
        CHART_WORKFLOW_SPARK,
        CHART_FOCUS_LINE,
        CHART_HABIT_BARS,
        CHART_BUDGET_PROGRESS
    )

    fun cardTag(componentId: String): String = "comp_card_$componentId"
    fun actionTag(componentId: String): String = "comp_btn_act_$componentId"
    fun composerToggleTag(componentId: String): String = "comp_compose_toggle_$componentId"

    val allCanonicalIdentifiers: List<String> = buildList {
        add(COMP_STUDIO_SHEET)
        add(COMP_STUDIO_SCROLL_VIEW)
        add(COMP_STUDIO_CLOSE_BTN)
        add(COMP_STUDIO_DAY_NIGHT_TOGGLE)
        add(COMP_BTN_UNDO)
        add(COMP_STUDIO_EGRESS_BADGE)
        add(COMP_TAB_WORKFLOWS)
        add(COMP_TAB_REMINDERS)
        add(COMP_TAB_PRODUCTIVITY)
        add(COMP_TAB_CHARTS)
        add(COMP_TAB_COMPOSER)
        add(COMP_BTN_CHART_DATASET_TOGGLE)
        add(COMP_COMPOSER_WORKBENCH_CARD)
        add(COMP_COMPOSER_PREVIEW_CARD)
        add(COMP_BTN_PRESET_CROSS_DOMAIN)
        add(COMP_BTN_PRESET_BUDGET_CHART)
        add(COMP_BTN_PRESET_WORKFLOW_AIRLOCK)
        add(COMP_BTN_PRESET_MISMATCH_PROBE)
        add(COMP_BTN_COMPOSE_RUN)
        add(OPEN_COMPOSABLE_STUDIO)
        for (id in allComponentIds) {
            add(cardTag(id))
            add(actionTag(id))
        }
    }
}

// ============================================================================
// MARK: - 2. WCAG Kaleido Day & Nocturne Night Palette (`ComposableStudioPalette`)
// ============================================================================

@Immutable
data class ComposableStudioPalette(
    val mode: KaleidoEditionMode,
    val canvasHex: String,
    val plateHex: String,
    val wellHex: String,
    val bodyInkHex: String,
    val secondaryInkHex: String,
    val accentHex: String,
    val onAccentStampHex: String,
    val verifiedInkHex: String,
    val chartLineHex: String,
    val chartBarHex: String,
    val chartSecondaryHex: String,
    val frameHex: String,
    val shadowHex: String
) {
    val canvasColor: Color get() = Color(HexColor.parseArgb(canvasHex, 0xFFF4EFE4))
    val plateColor: Color get() = Color(HexColor.parseArgb(plateHex, 0xFFFAF7F0))
    val wellColor: Color get() = Color(HexColor.parseArgb(wellHex, 0xFFEFE9DC))
    val bodyInkColor: Color get() = Color(HexColor.parseArgb(bodyInkHex, 0xFF181A18))
    val secondaryInkColor: Color get() = Color(HexColor.parseArgb(secondaryInkHex, 0xFF3D3932))
    val accentColor: Color get() = Color(HexColor.parseArgb(accentHex, 0xFF9E2A2B))
    val onAccentStampColor: Color get() = Color(HexColor.parseArgb(onAccentStampHex, 0xFFFFFFFF))
    val verifiedInkColor: Color get() = Color(HexColor.parseArgb(verifiedInkHex, 0xFF1E5647))
    val chartLineColor: Color get() = Color(HexColor.parseArgb(chartLineHex, 0xFF19445C))
    val chartBarColor: Color get() = Color(HexColor.parseArgb(chartBarHex, 0xFF9E2A2B))
    val chartSecondaryColor: Color get() = Color(HexColor.parseArgb(chartSecondaryHex, 0xFF6E4B11))
    val frameColor: Color get() = Color(HexColor.parseArgb(frameHex, 0xFF1B1917))
    val shadowColor: Color get() = Color(HexColor.parseArgb(shadowHex, 0xFF1B1917))

    val prefersDarkStatusBarIcons: Boolean
        get() = KaleidoColorMath.relativeLuminance(canvasHex) > 0.179

    val canvasRelativeLuminance: Double
        get() = KaleidoColorMath.relativeLuminance(canvasHex)

    val bodyOnCanvasContrast: Double
        get() = KaleidoColorMath.wcagContrastRatio(bodyInkHex, canvasHex)

    val bodyOnPlateContrast: Double
        get() = KaleidoColorMath.wcagContrastRatio(bodyInkHex, plateHex)

    val bodyOnWellContrast: Double
        get() = KaleidoColorMath.wcagContrastRatio(bodyInkHex, wellHex)

    val secondaryOnPlateContrast: Double
        get() = KaleidoColorMath.wcagContrastRatio(secondaryInkHex, plateHex)

    val accentOnCanvasContrast: Double
        get() = KaleidoColorMath.wcagContrastRatio(accentHex, canvasHex)

    val accentOnPlateContrast: Double
        get() = KaleidoColorMath.wcagContrastRatio(accentHex, plateHex)

    val onAccentStampContrast: Double
        get() = KaleidoColorMath.wcagContrastRatio(onAccentStampHex, accentHex)

    val chartLineOnPlateContrast: Double
        get() = KaleidoColorMath.wcagContrastRatio(chartLineHex, plateHex)

    val chartBarOnPlateContrast: Double
        get() = KaleidoColorMath.wcagContrastRatio(chartBarHex, plateHex)

    val frameOnPlateContrast: Double
        get() = KaleidoColorMath.wcagContrastRatio(frameHex, plateHex)

    val isWcagCompliant: Boolean
        get() = bodyOnCanvasContrast >= ComposableStudioConstants.MIN_BODY_INK_CONTRAST &&
            bodyOnPlateContrast >= ComposableStudioConstants.MIN_BODY_INK_CONTRAST &&
            bodyOnWellContrast >= ComposableStudioConstants.MIN_BODY_INK_CONTRAST &&
            secondaryOnPlateContrast >= ComposableStudioConstants.MIN_BODY_INK_CONTRAST &&
            onAccentStampContrast >= ComposableStudioConstants.MIN_BODY_INK_CONTRAST &&
            accentOnCanvasContrast >= ComposableStudioConstants.MIN_UI_ACCENT_CONTRAST &&
            chartLineOnPlateContrast >= ComposableStudioConstants.MIN_UI_ACCENT_CONTRAST &&
            chartBarOnPlateContrast >= ComposableStudioConstants.MIN_UI_ACCENT_CONTRAST &&
            frameOnPlateContrast >= ComposableStudioConstants.MIN_UI_ACCENT_CONTRAST

    val contrastBadgeLabel: String
        get() = String.format(Locale.US, "%.1f:1 AAA", bodyOnCanvasContrast)

    companion object {
        fun resolve(mode: KaleidoEditionMode): ComposableStudioPalette = when (mode) {
            KaleidoEditionMode.ARCHIVAL_DAY -> ComposableStudioPalette(
                mode = mode,
                canvasHex = ComposableStudioConstants.DAY_CANVAS_HEX,
                plateHex = ComposableStudioConstants.DAY_PLATE_HEX,
                wellHex = ComposableStudioConstants.DAY_WELL_HEX,
                bodyInkHex = ComposableStudioConstants.DAY_BODY_INK_HEX,
                secondaryInkHex = "#3D3932",
                accentHex = ComposableStudioConstants.DAY_ACCENT_HEX,
                onAccentStampHex = "#FFFFFF",
                verifiedInkHex = "#1E5647",
                chartLineHex = "#19445C",
                chartBarHex = "#9E2A2B",
                chartSecondaryHex = "#6E4B11",
                frameHex = "#1B1917",
                shadowHex = "#1B1917"
            )

            KaleidoEditionMode.NOCTURNE_NIGHT -> ComposableStudioPalette(
                mode = mode,
                canvasHex = ComposableStudioConstants.NIGHT_CANVAS_HEX,
                plateHex = ComposableStudioConstants.NIGHT_PLATE_HEX,
                wellHex = ComposableStudioConstants.NIGHT_WELL_HEX,
                bodyInkHex = ComposableStudioConstants.NIGHT_BODY_INK_HEX,
                secondaryInkHex = "#BDB5A2",
                accentHex = ComposableStudioConstants.NIGHT_ACCENT_HEX,
                onAccentStampHex = "#101210",
                verifiedInkHex = "#72BEAA",
                chartLineHex = "#85B2D6",
                chartBarHex = "#E09F3E",
                chartSecondaryHex = "#72BEAA",
                frameHex = "#7A6C4D",
                shadowHex = "#070807"
            )
        }
    }
}

// ============================================================================
// MARK: - 3. Domain Enums, Port Types, Charts & 16-Component Catalog
// ============================================================================

enum class ComposableDomain(
    val wireId: String,
    val displayTitle: String,
    val milestoneName: String
) {
    WORKFLOWS("workflows", "Workflows", "01_comp_workflows_dag_day"),
    REMINDERS("reminders", "Reminders", "02_comp_reminders_schedule_day"),
    PRODUCTIVITY("productivity", "Productivity", "03_comp_productivity_focus_night"),
    GENERAL_CHARTS("general_charts", "Charts", "04_comp_general_charts_multi_series_night");
}

enum class ComposableStudioTab(
    val wireId: String,
    val romanNumeral: String,
    val shortLabel: String,
    val fullTitle: String,
    val controlTag: String
) {
    WORKFLOWS(
        wireId = "workflows",
        romanNumeral = "I",
        shortLabel = "Workflows",
        fullTitle = "Workflows · DAG Gates & Airlock",
        controlTag = ComposableStudioConstants.COMP_TAB_WORKFLOWS
    ),
    REMINDERS(
        wireId = "reminders",
        romanNumeral = "II",
        shortLabel = "Reminders",
        fullTitle = "Reminders · Cadence, Grace & Pin",
        controlTag = ComposableStudioConstants.COMP_TAB_REMINDERS
    ),
    PRODUCTIVITY(
        wireId = "productivity",
        romanNumeral = "III",
        shortLabel = "Productivity",
        fullTitle = "Productivity · Triage, Focus & Split",
        controlTag = ComposableStudioConstants.COMP_TAB_PRODUCTIVITY
    ),
    CHARTS(
        wireId = "general_charts",
        romanNumeral = "IV",
        shortLabel = "Charts",
        fullTitle = "General Charts · Spark, Line, Bars & Allocation",
        controlTag = ComposableStudioConstants.COMP_TAB_CHARTS
    ),
    COMPOSER(
        wireId = "composer",
        romanNumeral = "V",
        shortLabel = "Composer",
        fullTitle = "Multi-Domain Composition Workbench",
        controlTag = ComposableStudioConstants.COMP_TAB_COMPOSER
    );
}

/**
 * Closed 7-variant port type matching `crates/selfware-mobile/src/formal_conformance.rs`.
 */
enum class ComposablePortType(val wireId: String, val shortLabel: String) {
    MONEY_MINOR_UNIT("MoneyMinorUnit", "MoneyMinorUnit"),
    EVIDENCE_BLOB("EvidenceBlob", "EvidenceBlob"),
    BIOMARKER_SAMPLE("BiomarkerSample", "BiomarkerSample"),
    INVENTORY_ITEM("InventoryItem", "InventoryItem"),
    SIGNED_SW_POH1("SignedSwPoh1", "SignedSwPoh1"),
    MARKDOWN_FACT("MarkdownFact", "MarkdownFact"),
    TRIGGER_EVENT("TriggerEvent", "TriggerEvent");
}

enum class ComposableAutonomyLevel(val wireId: String) {
    L0_READ_ONLY("L0"),
    L1_SAFE_LOCAL("L1"),
    L3_CONFIRMED("L3");
}

enum class ChartPrimitiveKind(val wireId: String, val displayLabel: String) {
    METRIC_SPARKLINE("metric_sparkline", "MetricSparkline"),
    LINE_SERIES("line_series", "LineSeries"),
    BAR_SERIES("bar_series", "BarSeries"),
    STACKED_PROGRESS("stacked_progress", "StackedProgress");
}

@Immutable
data class ChartSeriesPoint(
    val label: String,
    val rawValue: Double
) {
    fun clampedValue(minBound: Double, maxBound: Double): Double {
        if (!rawValue.isFinite()) return minBound
        val lo = min(minBound, maxBound)
        val hi = max(minBound, maxBound)
        return rawValue.coerceIn(lo, hi)
    }
}

@Immutable
data class ChartPrimitiveSpec(
    val kind: ChartPrimitiveKind,
    val unitLabel: String,
    val minBound: Double,
    val maxBound: Double,
    val primaryPoints: List<ChartSeriesPoint>,
    val alternatePoints: List<ChartSeriesPoint>
) {
    fun activePoints(useAlternate: Boolean): List<ChartSeriesPoint> =
        if (useAlternate) alternatePoints else primaryPoints

    fun sanitizedValues(useAlternate: Boolean, maxTicks: Int): List<Pair<String, Double>> {
        val raw = activePoints(useAlternate)
        val safeTickLimit = maxTicks.coerceAtLeast(1)
        val sliced = if (raw.size <= safeTickLimit) raw else raw.take(safeTickLimit)
        return sliced.map { pt -> pt.label to pt.clampedValue(minBound, maxBound) }
    }
}

@Immutable
data class ComposableComponentSpec(
    val componentId: String,
    val domain: ComposableDomain,
    val title: String,
    val subtitle: String,
    val inPort: ComposablePortType,
    val outPort: ComposablePortType,
    val requiresHumanSignoff: Boolean,
    val chartKind: ChartPrimitiveKind? = null,
    val chartSpec: ChartPrimitiveSpec? = null,
    val actionLabel: String,
    val egressBytes: Long = 0L,
    val preservesUndo: Boolean = true,
    val supportsPhone: Boolean = true,
    val supportsTablet: Boolean = true,
    val tabletColumnSpan: Int = 1
) {
    val cardTag: String get() = ComposableStudioConstants.cardTag(componentId)
    val actionTag: String get() = ComposableStudioConstants.actionTag(componentId)
    val portSignature: String get() = "${inPort.shortLabel} -> ${outPort.shortLabel}"

    companion object {
        val canonicalCatalog: List<ComposableComponentSpec> = listOf(
            // 1-4: Workflows
            ComposableComponentSpec(
                componentId = ComposableStudioConstants.WF_TRIGGER_GATE,
                domain = ComposableDomain.WORKFLOWS,
                title = "Trigger Gate",
                subtitle = "Local schedule/sensor trigger & cooldown guard",
                inPort = ComposablePortType.TRIGGER_EVENT,
                outPort = ComposablePortType.TRIGGER_EVENT,
                requiresHumanSignoff = false,
                actionLabel = "Pulse Trigger Gate"
            ),
            ComposableComponentSpec(
                componentId = ComposableStudioConstants.WF_TAINT_AIRLOCK,
                domain = ComposableDomain.WORKFLOWS,
                title = "Taint Airlock",
                subtitle = "Untrusted payload sanitizer fence (tools disarmed)",
                inPort = ComposablePortType.EVIDENCE_BLOB,
                outPort = ComposablePortType.MARKDOWN_FACT,
                requiresHumanSignoff = false,
                actionLabel = "Sanitize Payload"
            ),
            ComposableComponentSpec(
                componentId = ComposableStudioConstants.WF_HUMAN_SIGNOFF,
                domain = ComposableDomain.WORKFLOWS,
                title = "Human Sign-Off (swpoh1)",
                subtitle = "Explicit L3 biometric human confirmation step",
                inPort = ComposablePortType.MARKDOWN_FACT,
                outPort = ComposablePortType.SIGNED_SW_POH1,
                requiresHumanSignoff = true,
                actionLabel = "Grant swpoh1 Sign-Off"
            ),
            ComposableComponentSpec(
                componentId = ComposableStudioConstants.WF_SNAPSHOT_COMMIT,
                domain = ComposableDomain.WORKFLOWS,
                title = "Snapshot Commit",
                subtitle = "Atomic snapshots/v<N>.enc + 1-tap undo commit",
                inPort = ComposablePortType.SIGNED_SW_POH1,
                outPort = ComposablePortType.TRIGGER_EVENT,
                requiresHumanSignoff = false,
                actionLabel = "Seal Snapshot Commit"
            ),
            // 5-8: Reminders
            ComposableComponentSpec(
                componentId = ComposableStudioConstants.REM_CADENCE_ALARM,
                domain = ComposableDomain.REMINDERS,
                title = "Cadence Alarm",
                subtitle = "Deterministic local cadence/geofence reminder",
                inPort = ComposablePortType.TRIGGER_EVENT,
                outPort = ComposablePortType.TRIGGER_EVENT,
                requiresHumanSignoff = false,
                actionLabel = "Cycle Cadence"
            ),
            ComposableComponentSpec(
                componentId = ComposableStudioConstants.REM_GRACE_SNOOZE,
                domain = ComposableDomain.REMINDERS,
                title = "Grace Snooze",
                subtitle = "Zero-shame grace-shield snooze & deferral",
                inPort = ComposablePortType.TRIGGER_EVENT,
                outPort = ComposablePortType.MARKDOWN_FACT,
                requiresHumanSignoff = false,
                actionLabel = "Apply +15m Grace"
            ),
            ComposableComponentSpec(
                componentId = ComposableStudioConstants.REM_SINGLE_PIN,
                domain = ComposableDomain.REMINDERS,
                title = "Mononote Single Pin",
                subtitle = "Lock-screen single active pin (active_notes <= 1)",
                inPort = ComposablePortType.MARKDOWN_FACT,
                outPort = ComposablePortType.MARKDOWN_FACT,
                requiresHumanSignoff = false,
                actionLabel = "Toggle Active Pin"
            ),
            ComposableComponentSpec(
                componentId = ComposableStudioConstants.REM_BIOMETRIC_NUDGE,
                domain = ComposableDomain.REMINDERS,
                title = "Biometric Nudge",
                subtitle = "Local wellness & hydration cadence check-in",
                inPort = ComposablePortType.SIGNED_SW_POH1,
                outPort = ComposablePortType.BIOMARKER_SAMPLE,
                requiresHumanSignoff = true,
                actionLabel = "Log Check-In"
            ),
            // 9-12: Productivity
            ComposableComponentSpec(
                componentId = ComposableStudioConstants.PROD_INBOX_TRIAGE,
                domain = ComposableDomain.PRODUCTIVITY,
                title = "Inbox 4-Way Triage",
                subtitle = "4-way swipe triage & draft queue with undo",
                inPort = ComposablePortType.MARKDOWN_FACT,
                outPort = ComposablePortType.MARKDOWN_FACT,
                requiresHumanSignoff = false,
                actionLabel = "Triage Next Item"
            ),
            ComposableComponentSpec(
                componentId = ComposableStudioConstants.PROD_FOCUS_TIMER,
                domain = ComposableDomain.PRODUCTIVITY,
                title = "Focus Chronometer",
                subtitle = "25m focus timer + <= 75 dBA acoustic masker cap",
                inPort = ComposablePortType.TRIGGER_EVENT,
                outPort = ComposablePortType.BIOMARKER_SAMPLE,
                requiresHumanSignoff = false,
                actionLabel = "Step 25m Focus"
            ),
            ComposableComponentSpec(
                componentId = ComposableStudioConstants.PROD_CHECKLIST_ANVIL,
                domain = ComposableDomain.PRODUCTIVITY,
                title = "Checklist Anvil",
                subtitle = "Toggleable checklist & FSRS spaced-review card",
                inPort = ComposablePortType.INVENTORY_ITEM,
                outPort = ComposablePortType.MARKDOWN_FACT,
                requiresHumanSignoff = false,
                actionLabel = "Advance FSRS Check"
            ),
            ComposableComponentSpec(
                componentId = ComposableStudioConstants.PROD_BUDGET_TALLY,
                domain = ComposableDomain.PRODUCTIVITY,
                title = "Budget Minor-Unit Tally",
                subtitle = "Integer-cent value-conserving split tally",
                inPort = ComposablePortType.MONEY_MINOR_UNIT,
                outPort = ComposablePortType.MONEY_MINOR_UNIT,
                requiresHumanSignoff = false,
                actionLabel = "Rebalance Split"
            ),
            // 13-16: General Charts
            ComposableComponentSpec(
                componentId = ComposableStudioConstants.CHART_WORKFLOW_SPARK,
                domain = ComposableDomain.GENERAL_CHARTS,
                title = "Workflow Latency Spark",
                subtitle = "Local inference & gate latency MetricSparkline",
                inPort = ComposablePortType.TRIGGER_EVENT,
                outPort = ComposablePortType.MARKDOWN_FACT,
                requiresHumanSignoff = false,
                chartKind = ChartPrimitiveKind.METRIC_SPARKLINE,
                chartSpec = ChartPrimitiveSpec(
                    kind = ChartPrimitiveKind.METRIC_SPARKLINE,
                    unitLabel = "ms",
                    minBound = 0.0,
                    maxBound = 100.0,
                    primaryPoints = listOf(
                        ChartSeriesPoint("T1", 24.0),
                        ChartSeriesPoint("T2", 19.0),
                        ChartSeriesPoint("T3", 31.0),
                        ChartSeriesPoint("T4", 16.0),
                        ChartSeriesPoint("T5", 22.0),
                        ChartSeriesPoint("T6", 14.0)
                    ),
                    alternatePoints = listOf(
                        ChartSeriesPoint("T1", 18.0),
                        ChartSeriesPoint("T2", 26.0),
                        ChartSeriesPoint("T3", 15.0),
                        ChartSeriesPoint("T4", 12.0),
                        ChartSeriesPoint("T5", 17.0),
                        ChartSeriesPoint("T6", 11.0)
                    )
                ),
                actionLabel = "Inspect Sparkline"
            ),
            ComposableComponentSpec(
                componentId = ComposableStudioConstants.CHART_FOCUS_LINE,
                domain = ComposableDomain.GENERAL_CHARTS,
                title = "Focus Cadence Line",
                subtitle = "Time-series deep-work cadence LineSeries",
                inPort = ComposablePortType.BIOMARKER_SAMPLE,
                outPort = ComposablePortType.MARKDOWN_FACT,
                requiresHumanSignoff = false,
                chartKind = ChartPrimitiveKind.LINE_SERIES,
                chartSpec = ChartPrimitiveSpec(
                    kind = ChartPrimitiveKind.LINE_SERIES,
                    unitLabel = "min",
                    minBound = 0.0,
                    maxBound = 90.0,
                    primaryPoints = listOf(
                        ChartSeriesPoint("08h", 25.0),
                        ChartSeriesPoint("10h", 50.0),
                        ChartSeriesPoint("12h", 40.0),
                        ChartSeriesPoint("14h", 65.0),
                        ChartSeriesPoint("16h", 55.0),
                        ChartSeriesPoint("18h", 75.0)
                    ),
                    alternatePoints = listOf(
                        ChartSeriesPoint("08h", 35.0),
                        ChartSeriesPoint("10h", 60.0),
                        ChartSeriesPoint("12h", 52.0),
                        ChartSeriesPoint("14h", 78.0),
                        ChartSeriesPoint("16h", 70.0),
                        ChartSeriesPoint("18h", 82.0)
                    )
                ),
                actionLabel = "Inspect Line Series"
            ),
            ComposableComponentSpec(
                componentId = ComposableStudioConstants.CHART_HABIT_BARS,
                domain = ComposableDomain.GENERAL_CHARTS,
                title = "Habit Adherence Bars",
                subtitle = "Multi-day adherence & throughput BarSeries",
                inPort = ComposablePortType.MARKDOWN_FACT,
                outPort = ComposablePortType.EVIDENCE_BLOB,
                requiresHumanSignoff = false,
                chartKind = ChartPrimitiveKind.BAR_SERIES,
                chartSpec = ChartPrimitiveSpec(
                    kind = ChartPrimitiveKind.BAR_SERIES,
                    unitLabel = "%",
                    minBound = 0.0,
                    maxBound = 100.0,
                    primaryPoints = listOf(
                        ChartSeriesPoint("Mon", 80.0),
                        ChartSeriesPoint("Tue", 92.0),
                        ChartSeriesPoint("Wed", 75.0),
                        ChartSeriesPoint("Thu", 88.0),
                        ChartSeriesPoint("Fri", 95.0),
                        ChartSeriesPoint("Sat", 84.0)
                    ),
                    alternatePoints = listOf(
                        ChartSeriesPoint("Mon", 90.0),
                        ChartSeriesPoint("Tue", 96.0),
                        ChartSeriesPoint("Wed", 85.0),
                        ChartSeriesPoint("Thu", 91.0),
                        ChartSeriesPoint("Fri", 98.0),
                        ChartSeriesPoint("Sat", 94.0)
                    )
                ),
                actionLabel = "Inspect Habit Bars"
            ),
            ComposableComponentSpec(
                componentId = ComposableStudioConstants.CHART_BUDGET_PROGRESS,
                domain = ComposableDomain.GENERAL_CHARTS,
                title = "Budget Allocation Stacked",
                subtitle = "Goal & envelope allocation StackedProgress",
                inPort = ComposablePortType.MONEY_MINOR_UNIT,
                outPort = ComposablePortType.EVIDENCE_BLOB,
                requiresHumanSignoff = false,
                chartKind = ChartPrimitiveKind.STACKED_PROGRESS,
                chartSpec = ChartPrimitiveSpec(
                    kind = ChartPrimitiveKind.STACKED_PROGRESS,
                    unitLabel = "%",
                    minBound = 0.0,
                    maxBound = 100.0,
                    primaryPoints = listOf(
                        ChartSeriesPoint("Core", 45.0),
                        ChartSeriesPoint("Reserve", 30.0),
                        ChartSeriesPoint("Ops", 15.0),
                        ChartSeriesPoint("Buffer", 10.0)
                    ),
                    alternatePoints = listOf(
                        ChartSeriesPoint("Core", 50.0),
                        ChartSeriesPoint("Reserve", 25.0),
                        ChartSeriesPoint("Ops", 15.0),
                        ChartSeriesPoint("Buffer", 10.0)
                    )
                ),
                actionLabel = "Inspect Allocation"
            )
        )

        fun find(componentId: String): ComposableComponentSpec? =
            canonicalCatalog.firstOrNull { it.componentId == componentId }

        fun byDomain(domain: ComposableDomain): List<ComposableComponentSpec> =
            canonicalCatalog.filter { it.domain == domain }
    }
}

sealed class CompositionValidationResult {
    data class Valid(
        val componentIds: List<String>,
        val inPort: ComposablePortType,
        val outPort: ComposablePortType,
        val domainsCovered: List<ComposableDomain>,
        val requiresHumanSignoff: Boolean,
        val egressBytes: Long,
        val preservesUndo: Boolean
    ) : CompositionValidationResult()

    data class Blocked(
        val reasonCode: String,
        val message: String
    ) : CompositionValidationResult()
}

object ComposableChainValidator {
    fun tryComposeChain(
        componentIds: List<String>,
        explicitHumanConfirmed: Boolean = true,
        autonomyLevel: ComposableAutonomyLevel = ComposableAutonomyLevel.L1_SAFE_LOCAL,
        incomingTainted: Boolean = false
    ): CompositionValidationResult {
        if (componentIds.isEmpty()) {
            return CompositionValidationResult.Blocked(
                reasonCode = "empty_chain",
                message = "Chain must contain 1..${ComposableStudioConstants.MAX_CHAIN_LENGTH} components."
            )
        }
        if (componentIds.size > ComposableStudioConstants.MAX_CHAIN_LENGTH) {
            return CompositionValidationResult.Blocked(
                reasonCode = "chain_too_long",
                message = "Chain exceeds max length ${ComposableStudioConstants.MAX_CHAIN_LENGTH}."
            )
        }
        if (componentIds.toSet().size != componentIds.size) {
            return CompositionValidationResult.Blocked(
                reasonCode = "duplicate_component",
                message = "Duplicate component IDs are forbidden inside a single chain."
            )
        }

        val specs = mutableListOf<ComposableComponentSpec>()
        for (id in componentIds) {
            val spec = ComposableComponentSpec.find(id)
                ?: return CompositionValidationResult.Blocked(
                    reasonCode = "unknown_component",
                    message = "Unknown component ID '$id'."
                )
            if (spec.egressBytes != 0L || !spec.preservesUndo) {
                return CompositionValidationResult.Blocked(
                    reasonCode = "privacy_or_undo_violation",
                    message = "Component '$id' violates 0 B egress or undo invariant."
                )
            }
            specs.add(spec)
        }

        if (incomingTainted && autonomyLevel != ComposableAutonomyLevel.L0_READ_ONLY) {
            return CompositionValidationResult.Blocked(
                reasonCode = "blocked_tainted_autonomous",
                message = "Tainted input blocked under autonomous level ${autonomyLevel.wireId}."
            )
        }

        for (i in 0 until specs.size - 1) {
            val left = specs[i]
            val right = specs[i + 1]
            if (left.outPort != right.inPort) {
                return CompositionValidationResult.Blocked(
                    reasonCode = "port_type_mismatch",
                    message = "Port mismatch: ${left.componentId} (${left.outPort.wireId}) != ${right.componentId} (${right.inPort.wireId})."
                )
            }
        }

        val needsHuman = specs.any { it.requiresHumanSignoff } || autonomyLevel == ComposableAutonomyLevel.L3_CONFIRMED
        if (needsHuman && !explicitHumanConfirmed) {
            return CompositionValidationResult.Blocked(
                reasonCode = "blocked_requires_human_signoff",
                message = "L3 / swpoh1 sign-off requires explicit human confirmation."
            )
        }

        return CompositionValidationResult.Valid(
            componentIds = componentIds,
            inPort = specs.first().inPort,
            outPort = specs.last().outPort,
            domainsCovered = specs.map { it.domain }.distinct(),
            requiresHumanSignoff = needsHuman,
            egressBytes = 0L,
            preservesUndo = true
        )
    }

    val crossDomainCanonicalPreset: List<String> = listOf(
        ComposableStudioConstants.WF_TRIGGER_GATE,
        ComposableStudioConstants.REM_GRACE_SNOOZE,
        ComposableStudioConstants.PROD_INBOX_TRIAGE,
        ComposableStudioConstants.CHART_HABIT_BARS
    )

    val budgetToChartPreset: List<String> = listOf(
        ComposableStudioConstants.PROD_BUDGET_TALLY,
        ComposableStudioConstants.CHART_BUDGET_PROGRESS
    )

    val workflowAirlockPreset: List<String> = listOf(
        ComposableStudioConstants.WF_TAINT_AIRLOCK,
        ComposableStudioConstants.WF_HUMAN_SIGNOFF,
        ComposableStudioConstants.WF_SNAPSHOT_COMMIT
    )

    val invalidPortMismatchProbe: List<String> = listOf(
        ComposableStudioConstants.CHART_BUDGET_PROGRESS,
        ComposableStudioConstants.WF_TRIGGER_GATE
    )

    fun derivePortEdges(componentIds: List<String>): List<ComposablePortEdge> {
        val specs = componentIds.mapNotNull { ComposableComponentSpec.find(it) }
        if (specs.size < 2) return emptyList()
        return (0 until specs.size - 1).map { idx ->
            val left = specs[idx]
            val right = specs[idx + 1]
            ComposablePortEdge(
                fromComponentId = left.componentId,
                outPort = left.outPort,
                toComponentId = right.componentId,
                inPort = right.inPort
            )
        }
    }

    fun compatibleNextComponents(componentIds: List<String>): List<ComposableComponentSpec> {
        if (componentIds.size >= ComposableStudioConstants.MAX_CHAIN_LENGTH) return emptyList()
        val tailSpec = componentIds.lastOrNull()?.let { ComposableComponentSpec.find(it) }
            ?: return ComposableComponentSpec.canonicalCatalog
        return ComposableComponentSpec.canonicalCatalog.filter { candidate ->
            !componentIds.contains(candidate.componentId) && candidate.inPort == tailSpec.outPort
        }
    }
}

@Immutable
data class ComposablePortEdge(
    val fromComponentId: String,
    val outPort: ComposablePortType,
    val toComponentId: String,
    val inPort: ComposablePortType
) {
    val isTypeCompatible: Boolean get() = outPort == inPort

    val edgeSignature: String
        get() = "$fromComponentId (${outPort.shortLabel}) -> $toComponentId (${inPort.shortLabel})"
}

@Immutable
data class ComposableSwappCartridge(
    val cartridgeId: String,
    val fileName: String,
    val title: String,
    val componentIds: List<String>,
    val edges: List<ComposablePortEdge>,
    val inPort: ComposablePortType,
    val outPort: ComposablePortType,
    val requiresHumanSignoff: Boolean,
    val sha256Hex: String,
    val egressBytes: Long = 0L
)

/**
 * Local `.swapp.json` cartridge persistence inside `<context.filesDir>/app_forge/` with
 * fail-closed port-chain validation on both write and reload (`0 B` cloud egress).
 */
object ComposableAppForgeStore {
    const val SCHEMA: String = "selfware.app_forge.swapp.v1"
    private const val ACTIVE_WORKBENCH_FILE: String = "_active_workbench.swapp.json"

    private fun forgeDirectory(baseFilesDir: File): File =
        File(baseFilesDir, ComposableStudioConstants.APP_FORGE_SUBDIR).apply { mkdirs() }

    private fun sha256Hex(payload: String): String {
        val digest = MessageDigest.getInstance("SHA-256")
            .digest(payload.toByteArray(Charsets.UTF_8))
        return digest.joinToString("") { b -> String.format(Locale.US, "%02x", b.toInt() and 0xFF) }
    }

    fun buildCartridge(
        componentIds: List<String>,
        customSlug: String? = null
    ): ComposableSwappCartridge? {
        val valid = ComposableChainValidator.tryComposeChain(componentIds) as? CompositionValidationResult.Valid
            ?: return null
        val edges = ComposableChainValidator.derivePortEdges(valid.componentIds)
        val rawSlug = (customSlug?.trim()?.takeIf { it.isNotEmpty() }
            ?: "${valid.componentIds.first()}_to_${valid.componentIds.last()}_${valid.componentIds.size}step")
            .lowercase(Locale.US)
            .replace(Regex("[^a-z0-9_-]"), "_")
            .take(48)
        val cartridgeId = if (rawSlug.startsWith("swapp_")) rawSlug else "swapp_$rawSlug"
        val fileName = "$cartridgeId.swapp.json"
        val firstTitle = ComposableComponentSpec.find(valid.componentIds.first())?.title ?: valid.componentIds.first()
        val lastTitle = ComposableComponentSpec.find(valid.componentIds.last())?.title ?: valid.componentIds.last()
        val title = if (valid.componentIds.size == 1) {
            "$firstTitle (1-Node Cartridge)"
        } else {
            "$firstTitle -> $lastTitle (${valid.componentIds.size} Nodes)"
        }
        val digestInput = buildString {
            append(SCHEMA).append('|').append(cartridgeId).append('|')
            append(valid.componentIds.joinToString("->")).append('|')
            append(edges.joinToString(",") { it.edgeSignature })
        }
        return ComposableSwappCartridge(
            cartridgeId = cartridgeId,
            fileName = fileName,
            title = title,
            componentIds = valid.componentIds,
            edges = edges,
            inPort = valid.inPort,
            outPort = valid.outPort,
            requiresHumanSignoff = valid.requiresHumanSignoff,
            sha256Hex = sha256Hex(digestInput),
            egressBytes = 0L
        )
    }

    fun encodeCartridgeJson(cartridge: ComposableSwappCartridge): String {
        val idsArr = JSONArray()
        cartridge.componentIds.forEach { idsArr.put(it) }
        val edgesArr = JSONArray()
        cartridge.edges.forEach { edge ->
            edgesArr.put(
                JSONObject()
                    .put("from_component", edge.fromComponentId)
                    .put("out_port", edge.outPort.wireId)
                    .put("to_component", edge.toComponentId)
                    .put("in_port", edge.inPort.wireId)
            )
        }
        return JSONObject()
            .put("schema", SCHEMA)
            .put("cartridge_id", cartridge.cartridgeId)
            .put("title", cartridge.title)
            .put("component_ids", idsArr)
            .put("port_edges", edgesArr)
            .put("in_port", cartridge.inPort.wireId)
            .put("out_port", cartridge.outPort.wireId)
            .put("requires_human_signoff", cartridge.requiresHumanSignoff)
            .put("cloud_egress_bytes", 0L)
            .put("sha256", cartridge.sha256Hex)
            .toString(2)
    }

    fun decodeCartridgeJson(rawJson: String): ComposableSwappCartridge? = runCatching {
        val obj = JSONObject(rawJson)
        val idsArr = obj.optJSONArray("component_ids") ?: return null
        val ids = buildList {
            for (i in 0 until idsArr.length()) {
                val id = idsArr.optString(i).trim()
                if (id.isNotEmpty()) add(id)
            }
        }
        val slug = obj.optString("cartridge_id").trim().takeIf { it.isNotEmpty() }
        buildCartridge(ids, customSlug = slug)
    }.getOrNull()

    fun saveCartridgeToFilesDir(
        baseFilesDir: File,
        componentIds: List<String>,
        customSlug: String? = null
    ): ComposableSwappCartridge? {
        val cartridge = buildCartridge(componentIds, customSlug = customSlug) ?: return null
        val dir = forgeDirectory(baseFilesDir)
        val target = File(dir, cartridge.fileName)
        val json = encodeCartridgeJson(cartridge)
        target.writeText(json, Charsets.UTF_8)
        saveActiveWorkbenchChain(baseFilesDir, cartridge.componentIds)
        return cartridge
    }

    fun saveActiveWorkbenchChain(baseFilesDir: File, componentIds: List<String>) {
        runCatching {
            val dir = forgeDirectory(baseFilesDir)
            val idsArr = JSONArray()
            componentIds.forEach { idsArr.put(it) }
            val payload = JSONObject()
                .put("schema", SCHEMA)
                .put("component_ids", idsArr)
                .put("cloud_egress_bytes", 0L)
                .toString()
            File(dir, ACTIVE_WORKBENCH_FILE).writeText(payload, Charsets.UTF_8)
        }
    }

    fun loadActiveWorkbenchChain(baseFilesDir: File): List<String>? = runCatching {
        val file = File(File(baseFilesDir, ComposableStudioConstants.APP_FORGE_SUBDIR), ACTIVE_WORKBENCH_FILE)
        if (!file.exists()) return null
        val obj = JSONObject(file.readText(Charsets.UTF_8))
        val arr = obj.optJSONArray("component_ids") ?: return null
        val ids = buildList {
            for (i in 0 until arr.length()) {
                val id = arr.optString(i).trim()
                if (ComposableComponentSpec.find(id) != null) add(id)
            }
        }
        ids.takeIf { it.isNotEmpty() && it.size <= ComposableStudioConstants.MAX_CHAIN_LENGTH }
    }.getOrNull()

    fun listSavedCartridges(baseFilesDir: File): List<ComposableSwappCartridge> = runCatching {
        val dir = File(baseFilesDir, ComposableStudioConstants.APP_FORGE_SUBDIR)
        if (!dir.exists()) return emptyList()
        dir.listFiles()
            ?.filter { it.isFile && it.name.endsWith(".swapp.json") && it.name != ACTIVE_WORKBENCH_FILE }
            ?.sortedBy { it.name }
            ?.mapNotNull { file ->
                runCatching { decodeCartridgeJson(file.readText(Charsets.UTF_8)) }.getOrNull()
            }
            ?: emptyList()
    }.getOrDefault(emptyList())
}

// ============================================================================
// MARK: - 4. Deterministic Cross-Platform Parity Digest (`ComposableCanonicalContract`)
// ============================================================================

object ComposableCanonicalContract {
    val canonicalContractPayload: String by lazy {
        buildString {
            append(ComposableStudioConstants.SCHEMA_VERSION)
            append("|plate_r=").append(ComposableStudioConstants.PLATE_CORNER_RADIUS_DP)
            append("|stamp_r=").append(ComposableStudioConstants.STAMP_CORNER_RADIUS_DP)
            append("|border_w=").append(ComposableStudioConstants.FRAME_BORDER_WIDTH_DP)
            append("|shadow_off=").append(ComposableStudioConstants.LETTERPRESS_SHADOW_OFFSET_DP)
            append("|day_bg=").append(ComposableStudioConstants.DAY_CANVAS_HEX)
            append("|day_ink=").append(ComposableStudioConstants.DAY_BODY_INK_HEX)
            append("|day_acc=").append(ComposableStudioConstants.DAY_ACCENT_HEX)
            append("|night_bg=").append(ComposableStudioConstants.NIGHT_CANVAS_HEX)
            append("|night_ink=").append(ComposableStudioConstants.NIGHT_BODY_INK_HEX)
            append("|night_acc=").append(ComposableStudioConstants.NIGHT_ACCENT_HEX)
            append("|egress=").append(ComposableStudioConstants.CLOUD_EGRESS_BYTES)
            for (tag in ComposableStudioConstants.allCanonicalIdentifiers) {
                append('\n').append("ID|").append(tag)
            }
            for (spec in ComposableComponentSpec.canonicalCatalog) {
                append('\n')
                    .append("COMP|")
                    .append(spec.componentId)
                    .append('|')
                    .append(spec.domain.wireId)
                    .append('|')
                    .append(spec.inPort.wireId)
                    .append("->")
                    .append(spec.outPort.wireId)
            }
        }
    }

    val contractSha256Hex: String by lazy {
        val digest = MessageDigest.getInstance("SHA-256")
            .digest(canonicalContractPayload.toByteArray(Charsets.UTF_8))
        digest.joinToString("") { b -> String.format(Locale.US, "%02x", b.toInt() and 0xFF) }
    }

    val contractSha256Short: String
        get() = contractSha256Hex.take(12)
}

// ============================================================================
// MARK: - 5. Immutable State, 1-Tap Undo Stack & ViewModel
// ============================================================================

@Immutable
data class ComposableStudioSnapshot(
    val editionMode: KaleidoEditionMode = KaleidoEditionMode.ARCHIVAL_DAY,
    val selectedTab: ComposableStudioTab = ComposableStudioTab.WORKFLOWS,
    val exercisedComponentIds: Set<String> = emptySet(),
    val triggerGateArmed: Boolean = true,
    val triggerPulseCount: Int = 0,
    val airlockSanitizedCount: Int = 0,
    val humanSignoffGranted: Boolean = false,
    val snapshotVersion: Int = 1,
    val reminderCadenceIndex: Int = 0,
    val graceSnoozeMinutes: Int = 0,
    val activePinsCount: Int = 1,
    val biometricCheckinsCount: Int = 0,
    val triageProcessedCount: Int = 0,
    val focusElapsedMinutes: Int = 25,
    val focusMaskerDba: Double = 68.0,
    val checklistCompletedCount: Int = 2,
    val budgetPrimaryCents: Long = 8000L,
    val budgetReserveCents: Long = 4000L,
    val useAlternateChartDataset: Boolean = false,
    val composerChainIds: List<String> = ComposableChainValidator.crossDomainCanonicalPreset,
    val composedRunsCount: Int = 0,
    val cloudEgressBytes: Long = ComposableStudioConstants.CLOUD_EGRESS_BYTES
)

@Immutable
data class ComposableStudioState(
    val current: ComposableStudioSnapshot = ComposableStudioSnapshot(),
    val undoStack: List<ComposableStudioSnapshot> = emptyList()
) {
    val editionMode: KaleidoEditionMode get() = current.editionMode
    val selectedTab: ComposableStudioTab get() = current.selectedTab
    val palette: ComposableStudioPalette get() = ComposableStudioPalette.resolve(current.editionMode)
    val canUndo: Boolean get() = undoStack.isNotEmpty()
    val cloudEgressBytes: Long get() = current.cloudEgressBytes
    val composerValidation: CompositionValidationResult
        get() = ComposableChainValidator.tryComposeChain(current.composerChainIds)
    val wiredPortEdges: List<ComposablePortEdge>
        get() = ComposableChainValidator.derivePortEdges(current.composerChainIds)
    val compatibleNextSpecs: List<ComposableComponentSpec>
        get() = ComposableChainValidator.compatibleNextComponents(current.composerChainIds)

    val cadenceLabel: String
        get() = when (current.reminderCadenceIndex % 3) {
            0 -> "15m Interval"
            1 -> "1h Interval"
            else -> "Daily 09:00"
        }

    val budgetTotalCents: Long
        get() = current.budgetPrimaryCents + current.budgetReserveCents

    private fun pushSnapshot(next: ComposableStudioSnapshot): ComposableStudioState {
        val trimmedHistory = (undoStack + current).takeLast(24)
        return ComposableStudioState(
            current = next.copy(cloudEgressBytes = 0L),
            undoStack = trimmedHistory
        )
    }

    fun toggleEditionMode(): ComposableStudioState =
        pushSnapshot(current.copy(editionMode = current.editionMode.toggled()))

    fun selectTab(tab: ComposableStudioTab): ComposableStudioState =
        copy(current = current.copy(selectedTab = tab, cloudEgressBytes = 0L))

    fun undo(): ComposableStudioState {
        val prev = undoStack.lastOrNull() ?: return this
        return ComposableStudioState(
            current = prev.copy(cloudEgressBytes = 0L),
            undoStack = undoStack.dropLast(1)
        )
    }

    fun toggleChartDataset(): ComposableStudioState =
        pushSnapshot(current.copy(useAlternateChartDataset = !current.useAlternateChartDataset))

    fun applyComposerPreset(ids: List<String>): ComposableStudioState =
        pushSnapshot(current.copy(composerChainIds = ids))

    fun toggleComponentInComposer(componentId: String): ComposableStudioState {
        val existing = current.composerChainIds
        val updated = if (existing.contains(componentId)) {
            existing.filterNot { it == componentId }
        } else if (existing.size < ComposableStudioConstants.MAX_CHAIN_LENGTH) {
            existing + componentId
        } else {
            existing
        }
        return pushSnapshot(current.copy(composerChainIds = updated))
    }

    /**
     * Wires an explicit directed `outPort -> inPort` edge `fromComponentId -> toComponentId`.
     * If the chain is empty, seeds `[fromComponentId, toComponentId]`; if `fromComponentId` is the
     * current tail node, appends `toComponentId` up to `MAX_CHAIN_LENGTH`.
     */
    fun connectPortEdge(fromComponentId: String, toComponentId: String): ComposableStudioState {
        if (fromComponentId == toComponentId) return this
        if (ComposableComponentSpec.find(fromComponentId) == null ||
            ComposableComponentSpec.find(toComponentId) == null
        ) {
            return this
        }
        val existing = current.composerChainIds
        val updated = when {
            existing.isEmpty() -> listOf(fromComponentId, toComponentId)
            existing.last() == fromComponentId &&
                !existing.contains(toComponentId) &&
                existing.size < ComposableStudioConstants.MAX_CHAIN_LENGTH -> existing + toComponentId
            else -> listOf(fromComponentId, toComponentId)
        }
        return pushSnapshot(current.copy(composerChainIds = updated))
    }

    fun popLastComposerComponent(): ComposableStudioState {
        if (current.composerChainIds.isEmpty()) return this
        return pushSnapshot(current.copy(composerChainIds = current.composerChainIds.dropLast(1)))
    }

    fun clearComposerChain(): ComposableStudioState {
        if (current.composerChainIds.isEmpty()) return this
        return pushSnapshot(current.copy(composerChainIds = emptyList()))
    }

    fun executeComposedChain(): ComposableStudioState {
        val result = composerValidation
        if (result !is CompositionValidationResult.Valid) {
            return this
        }
        return pushSnapshot(
            current.copy(
                composedRunsCount = current.composedRunsCount + 1,
                exercisedComponentIds = current.exercisedComponentIds + current.composerChainIds
            )
        )
    }

    fun exerciseComponent(componentId: String): ComposableStudioState {
        val marked = current.exercisedComponentIds + componentId
        val next = when (componentId) {
            ComposableStudioConstants.WF_TRIGGER_GATE -> current.copy(
                exercisedComponentIds = marked,
                triggerGateArmed = true,
                triggerPulseCount = current.triggerPulseCount + 1
            )
            ComposableStudioConstants.WF_TAINT_AIRLOCK -> current.copy(
                exercisedComponentIds = marked,
                airlockSanitizedCount = current.airlockSanitizedCount + 1
            )
            ComposableStudioConstants.WF_HUMAN_SIGNOFF -> current.copy(
                exercisedComponentIds = marked,
                humanSignoffGranted = true
            )
            ComposableStudioConstants.WF_SNAPSHOT_COMMIT -> current.copy(
                exercisedComponentIds = marked,
                snapshotVersion = current.snapshotVersion + 1
            )
            ComposableStudioConstants.REM_CADENCE_ALARM -> current.copy(
                exercisedComponentIds = marked,
                reminderCadenceIndex = (current.reminderCadenceIndex + 1) % 3
            )
            ComposableStudioConstants.REM_GRACE_SNOOZE -> current.copy(
                exercisedComponentIds = marked,
                graceSnoozeMinutes = current.graceSnoozeMinutes + 15
            )
            ComposableStudioConstants.REM_SINGLE_PIN -> current.copy(
                exercisedComponentIds = marked,
                activePinsCount = if (current.activePinsCount == 0) 1 else 0
            )
            ComposableStudioConstants.REM_BIOMETRIC_NUDGE -> current.copy(
                exercisedComponentIds = marked,
                biometricCheckinsCount = current.biometricCheckinsCount + 1
            )
            ComposableStudioConstants.PROD_INBOX_TRIAGE -> current.copy(
                exercisedComponentIds = marked,
                triageProcessedCount = current.triageProcessedCount + 1
            )
            ComposableStudioConstants.PROD_FOCUS_TIMER -> current.copy(
                exercisedComponentIds = marked,
                focusElapsedMinutes = if (current.focusElapsedMinutes >= 50) 25 else current.focusElapsedMinutes + 5,
                focusMaskerDba = min(ComposableStudioConstants.MAX_FOCUS_MASKER_DBA, 68.0)
            )
            ComposableStudioConstants.PROD_CHECKLIST_ANVIL -> current.copy(
                exercisedComponentIds = marked,
                checklistCompletedCount = (current.checklistCompletedCount + 1).coerceAtMost(6)
            )
            ComposableStudioConstants.PROD_BUDGET_TALLY -> {
                // Conserves total 12000 cents exactly across split rebalance
                val nextPrimary = if (current.budgetPrimaryCents >= 9000L) 7000L else current.budgetPrimaryCents + 500L
                val nextReserve = 12000L - nextPrimary
                current.copy(
                    exercisedComponentIds = marked,
                    budgetPrimaryCents = nextPrimary,
                    budgetReserveCents = nextReserve
                )
            }
            ComposableStudioConstants.CHART_WORKFLOW_SPARK,
            ComposableStudioConstants.CHART_FOCUS_LINE,
            ComposableStudioConstants.CHART_HABIT_BARS,
            ComposableStudioConstants.CHART_BUDGET_PROGRESS -> current.copy(
                exercisedComponentIds = marked,
                useAlternateChartDataset = !current.useAlternateChartDataset
            )
            else -> current.copy(exercisedComponentIds = marked)
        }
        return pushSnapshot(next)
    }

    fun statusSummaryFor(componentId: String): String = when (componentId) {
        ComposableStudioConstants.WF_TRIGGER_GATE ->
            "ARMED=${current.triggerGateArmed} · PULSES=${current.triggerPulseCount} · 0 B CLOUD"
        ComposableStudioConstants.WF_TAINT_AIRLOCK ->
            "TOOLS_DISARMED=true · SANITIZED=${current.airlockSanitizedCount} · 0 B CLOUD"
        ComposableStudioConstants.WF_HUMAN_SIGNOFF ->
            "SWPOH1_SIGNED=${current.humanSignoffGranted} · L3_GUARD=ACTIVE"
        ComposableStudioConstants.WF_SNAPSHOT_COMMIT ->
            "SNAPSHOT=v${current.snapshotVersion}.enc · 1-TAP_UNDO=READY"
        ComposableStudioConstants.REM_CADENCE_ALARM ->
            "CADENCE=$cadenceLabel · LOCAL_CRON=ON"
        ComposableStudioConstants.REM_GRACE_SNOOZE ->
            "GRACE_SHIELD=+${current.graceSnoozeMinutes}m · ZERO_SHAME=true"
        ComposableStudioConstants.REM_SINGLE_PIN ->
            "ACTIVE_PINS=${current.activePinsCount}/1 (MONONOTE CAP)"
        ComposableStudioConstants.REM_BIOMETRIC_NUDGE ->
            "CHECKINS=${current.biometricCheckinsCount} · LOCAL_ENCLAVE=true"
        ComposableStudioConstants.PROD_INBOX_TRIAGE ->
            "TRIAGED=${current.triageProcessedCount} · 4-WAY_UNDO=READY"
        ComposableStudioConstants.PROD_FOCUS_TIMER ->
            "FOCUS=${current.focusElapsedMinutes}m · MASKER=${current.focusMaskerDba.toInt()} dBA <= 75"
        ComposableStudioConstants.PROD_CHECKLIST_ANVIL ->
            "COMPLETED=${current.checklistCompletedCount}/6 · FSRS_READY"
        ComposableStudioConstants.PROD_BUDGET_TALLY ->
            "SPLIT=${current.budgetPrimaryCents}c + ${current.budgetReserveCents}c = ${budgetTotalCents}c"
        ComposableStudioConstants.CHART_WORKFLOW_SPARK,
        ComposableStudioConstants.CHART_FOCUS_LINE,
        ComposableStudioConstants.CHART_HABIT_BARS,
        ComposableStudioConstants.CHART_BUDGET_PROGRESS ->
            "SERIES=${if (current.useAlternateChartDataset) "B (OPTIMIZED)" else "A (BASELINE)"} · FINITE_OK"
        else -> "VERIFIED · 0 B CLOUD"
    }
}

class ComposableComponentViewModel(
    initialState: ComposableStudioState = ComposableStudioState()
) {
    var state: ComposableStudioState by mutableStateOf(initialState)
        private set

    val palette: ComposableStudioPalette get() = state.palette

    fun toggleEditionMode() {
        state = state.toggleEditionMode()
    }

    fun selectTab(tab: ComposableStudioTab) {
        state = state.selectTab(tab)
    }

    fun undo() {
        state = state.undo()
    }

    fun exerciseComponent(componentId: String) {
        state = state.exerciseComponent(componentId)
    }

    fun toggleChartDataset() {
        state = state.toggleChartDataset()
    }

    fun applyComposerPreset(ids: List<String>) {
        state = state.applyComposerPreset(ids)
    }

    fun toggleComponentInComposer(componentId: String) {
        state = state.toggleComponentInComposer(componentId)
    }

    fun connectPortEdge(fromComponentId: String, toComponentId: String) {
        state = state.connectPortEdge(fromComponentId, toComponentId)
    }

    fun popLastComposerComponent() {
        state = state.popLastComposerComponent()
    }

    fun clearComposerChain() {
        state = state.clearComposerChain()
    }

    fun saveSwappCartridge(baseFilesDir: File, customSlug: String? = null): ComposableSwappCartridge? =
        ComposableAppForgeStore.saveCartridgeToFilesDir(
            baseFilesDir = baseFilesDir,
            componentIds = state.current.composerChainIds,
            customSlug = customSlug
        )

    fun loadSwappCartridge(cartridge: ComposableSwappCartridge) {
        state = state.applyComposerPreset(cartridge.componentIds)
    }

    fun executeComposedChain() {
        state = state.executeComposedChain()
    }
}

// ============================================================================
// MARK: - 6. Neo-Archival Sharp-Edge Primitives & General Charts Canvas
// ============================================================================

private val ComposableMonospaceStyle = TextStyle(
    fontFamily = FontFamily.Monospace,
    fontFeatureSettings = "tnum"
)

private fun Modifier.composableHardOffsetShadow(
    shadowColor: Color,
    offsetDp: Dp = ComposableStudioConstants.LETTERPRESS_SHADOW_OFFSET_DP.dp
): Modifier = this.drawBehind {
    val px = offsetDp.toPx()
    drawRect(
        color = shadowColor,
        topLeft = Offset(px, px),
        size = Size(size.width, size.height)
    )
}

@Composable
private fun ComposableDoubleIntaglioPlateCard(
    palette: ComposableStudioPalette,
    modifier: Modifier = Modifier,
    contentPadding: Dp = 14.dp,
    content: @Composable () -> Unit
) {
    val outerFrame = palette.frameColor
    val innerIntaglio = palette.frameColor.copy(alpha = 0.45f)
    val tickColor = palette.accentColor

    Box(
        modifier = modifier
            .padding(end = 2.dp, bottom = 2.dp)
            .composableHardOffsetShadow(palette.shadowColor)
            .background(palette.plateColor, RectangleShape)
            .border(BorderStroke(1.dp, outerFrame), RectangleShape)
            .drawBehind {
                val stroke = 1.dp.toPx()
                val innerInset = 3.dp.toPx()
                if (size.width > innerInset * 4f && size.height > innerInset * 4f) {
                    drawRect(
                        color = innerIntaglio,
                        topLeft = Offset(innerInset, innerInset),
                        size = Size(size.width - innerInset * 2f, size.height - innerInset * 2f),
                        style = Stroke(width = stroke)
                    )
                }
                val tickInset = 5.dp.toPx()
                val arm = 6.dp.toPx()
                if (size.width > arm * 3f && size.height > arm * 3f) {
                    drawLine(tickColor, Offset(tickInset, tickInset), Offset(tickInset + arm, tickInset), stroke)
                    drawLine(tickColor, Offset(tickInset, tickInset), Offset(tickInset, tickInset + arm), stroke)
                    drawLine(tickColor, Offset(size.width - tickInset - arm, tickInset), Offset(size.width - tickInset, tickInset), stroke)
                    drawLine(tickColor, Offset(size.width - tickInset, tickInset), Offset(size.width - tickInset, tickInset + arm), stroke)
                    drawLine(tickColor, Offset(tickInset, size.height - tickInset), Offset(tickInset + arm, size.height - tickInset), stroke)
                    drawLine(tickColor, Offset(tickInset, size.height - tickInset - arm), Offset(tickInset, size.height - tickInset), stroke)
                    drawLine(tickColor, Offset(size.width - tickInset - arm, size.height - tickInset), Offset(size.width - tickInset, size.height - tickInset), stroke)
                    drawLine(tickColor, Offset(size.width - tickInset, size.height - tickInset - arm), Offset(size.width - tickInset, size.height - tickInset), stroke)
                }
            }
            .padding(contentPadding)
    ) {
        content()
    }
}

@Composable
private fun ComposableSharpStampButton(
    label: String,
    palette: ComposableStudioPalette,
    selected: Boolean,
    testTagId: String,
    accessibilityText: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    leadingIcon: (@Composable (Color) -> Unit)? = null
) {
    val shape = RoundedCornerShape(ComposableStudioConstants.STAMP_CORNER_RADIUS_DP.dp)
    val bgColor = when {
        !enabled -> palette.wellColor
        selected -> palette.accentColor
        else -> palette.plateColor
    }
    val fgColor = when {
        !enabled -> palette.secondaryInkColor
        selected -> palette.onAccentStampColor
        else -> palette.bodyInkColor
    }
    val borderWidth = if (selected) 2.dp else 1.dp

    Row(
        modifier = modifier
            .padding(end = 2.dp, bottom = 2.dp)
            .composableHardOffsetShadow(palette.shadowColor)
            .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
            .clip(shape)
            .background(bgColor, shape)
            .border(BorderStroke(borderWidth, palette.frameColor), shape)
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .padding(horizontal = 12.dp, vertical = 10.dp)
            .testTag(testTagId)
            .semantics {
                role = Role.Button
                this.selected = selected
                contentDescription = accessibilityText
            },
        horizontalArrangement = Arrangement.Center,
        verticalAlignment = Alignment.CenterVertically
    ) {
        if (leadingIcon != null) {
            leadingIcon(fgColor)
            Spacer(modifier = Modifier.width(6.dp))
        }
        Text(
            text = label,
            color = fgColor,
            fontFamily = FontFamily.Serif,
            fontWeight = FontWeight.Bold,
            fontSize = 13.sp,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis
        )
    }
}

@Composable
private fun ComposableStampBadge(
    text: String,
    palette: ComposableStudioPalette,
    isAccent: Boolean = false
) {
    val shape = RoundedCornerShape(ComposableStudioConstants.STAMP_CORNER_RADIUS_DP.dp)
    val bg = if (isAccent) palette.accentColor else palette.wellColor
    val fg = if (isAccent) palette.onAccentStampColor else palette.bodyInkColor
    Text(
        text = text,
        style = ComposableMonospaceStyle,
        fontSize = 10.sp,
        fontWeight = FontWeight.Bold,
        color = fg,
        modifier = Modifier
            .background(bg, shape)
            .border(BorderStroke(1.dp, palette.frameColor), shape)
            .padding(horizontal = 7.dp, vertical = 3.dp)
    )
}

@Composable
private fun ComposableChartCanvas(
    spec: ChartPrimitiveSpec,
    useAlternate: Boolean,
    isTablet: Boolean,
    palette: ComposableStudioPalette
) {
    val maxTicks = if (isTablet) ComposableStudioConstants.MAX_TABLET_CHART_TICKS else ComposableStudioConstants.MAX_PHONE_CHART_TICKS
    val points = spec.sanitizedValues(useAlternate, maxTicks)
    val range = (spec.maxBound - spec.minBound).coerceAtLeast(1.0)
    val primaryStroke = palette.chartLineColor
    val barFill = palette.chartBarColor
    val secondaryBar = palette.chartSecondaryColor
    val gridColor = palette.frameColor.copy(alpha = 0.25f)

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(palette.wellColor, RectangleShape)
            .border(BorderStroke(1.dp, palette.frameColor), RectangleShape)
            .padding(10.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp)
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically
        ) {
            Text(
                text = "${spec.kind.displayLabel.uppercase(Locale.US)} (${spec.unitLabel})",
                style = ComposableMonospaceStyle,
                fontSize = 10.sp,
                fontWeight = FontWeight.Bold,
                color = palette.bodyInkColor
            )
            Text(
                text = "TICKS=${points.size}/$maxTicks · FINITE",
                style = ComposableMonospaceStyle,
                fontSize = 10.sp,
                fontWeight = FontWeight.Bold,
                color = palette.verifiedInkColor
            )
        }

        Canvas(
            modifier = Modifier
                .fillMaxWidth()
                .height(74.dp)
        ) {
            val w = size.width
            val h = size.height
            drawLine(gridColor, Offset(0f, h * 0.5f), Offset(w, h * 0.5f), 1.dp.toPx())
            drawLine(gridColor, Offset(0f, h - 1.dp.toPx()), Offset(w, h - 1.dp.toPx()), 1.dp.toPx())

            if (points.isEmpty()) return@Canvas

            when (spec.kind) {
                ChartPrimitiveKind.METRIC_SPARKLINE,
                ChartPrimitiveKind.LINE_SERIES -> {
                    val path = Path()
                    val count = points.size
                    val stepX = if (count > 1) w / (count - 1).toFloat() else w
                    points.forEachIndexed { idx, (_, value) ->
                        val norm = ((value - spec.minBound) / range).toFloat().coerceIn(0f, 1f)
                        val x = idx * stepX
                        val y = h - 6.dp.toPx() - norm * (h - 12.dp.toPx())
                        if (idx == 0) path.moveTo(x, y) else path.lineTo(x, y)
                        drawRect(
                            color = barFill,
                            topLeft = Offset(x - 3.dp.toPx(), y - 3.dp.toPx()),
                            size = Size(6.dp.toPx(), 6.dp.toPx())
                        )
                    }
                    drawPath(path, color = primaryStroke, style = Stroke(width = 2.5.dp.toPx()))
                }

                ChartPrimitiveKind.BAR_SERIES -> {
                    val count = points.size
                    val slotW = w / count.toFloat()
                    val barW = (slotW * 0.58f).coerceAtLeast(8.dp.toPx())
                    points.forEachIndexed { idx, (_, value) ->
                        val norm = ((value - spec.minBound) / range).toFloat().coerceIn(0.05f, 1f)
                        val barH = norm * (h - 8.dp.toPx())
                        val left = idx * slotW + (slotW - barW) * 0.5f
                        drawRect(
                            color = if (idx % 2 == 0) barFill else primaryStroke,
                            topLeft = Offset(left, h - barH),
                            size = Size(barW, barH)
                        )
                    }
                }

                ChartPrimitiveKind.STACKED_PROGRESS -> {
                    val total = points.sumOf { it.second }.coerceAtLeast(1.0)
                    var curX = 0f
                    val barH = 26.dp.toPx()
                    val topY = (h - barH) * 0.5f
                    val colors = listOf(barFill, primaryStroke, secondaryBar, palette.verifiedInkColor)
                    points.forEachIndexed { idx, (_, value) ->
                        val segW = ((value / total).toFloat() * w).coerceAtLeast(4f)
                        drawRect(
                            color = colors[idx % colors.size],
                            topLeft = Offset(curX, topY),
                            size = Size(segW, barH)
                        )
                        curX += segW
                    }
                }
            }
        }

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween
        ) {
            points.forEach { (label, value) ->
                Text(
                    text = "$label:${value.toInt()}",
                    style = ComposableMonospaceStyle,
                    fontSize = 10.sp,
                    color = palette.secondaryInkColor
                )
            }
        }
    }
}

// ============================================================================
// MARK: - 7. Launcher Card (`open_composable_component_studio`)
// ============================================================================

@Composable
fun ComposableComponentLauncherCard(
    accentColor: Color,
    containerColor: Color,
    borderColor: Color,
    titleColor: Color,
    subtitleColor: Color,
    stackBadgeVertically: Boolean = false,
    onClick: () -> Unit,
    modifier: Modifier = Modifier
) {
    val shape = RoundedCornerShape(ComposableStudioConstants.STAMP_CORNER_RADIUS_DP.dp)
    Row(
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = 48.dp)
            .clip(shape)
            .background(containerColor, shape)
            .border(BorderStroke(1.dp, borderColor), shape)
            .testTag(ComposableStudioConstants.OPEN_COMPOSABLE_STUDIO)
            .clickable(role = Role.Button, onClick = onClick)
            .semantics {
                role = Role.Button
                contentDescription = "Open Composable Component Studio across Workflows, Reminders, Productivity, and General Charts"
            }
            .padding(horizontal = 14.dp, vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp)
    ) {
        Icon(
            imageVector = Icons.Default.GridView,
            contentDescription = null,
            tint = accentColor,
            modifier = Modifier.size(22.dp)
        )
        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(2.dp)
        ) {
            Text(
                text = "Composable Component Studio (16 Modules)",
                fontWeight = FontWeight.SemiBold,
                fontSize = 14.sp,
                color = titleColor
            )
            Text(
                text = "Workflows · Reminders · Productivity · General Charts · 0 B Cloud",
                fontSize = 12.sp,
                color = subtitleColor
            )
        }
        if (!stackBadgeVertically) {
            HonestStatusBadge("16 COMPS", HonestStatusLevel.VERIFIED)
        }
    }
}

// ============================================================================
// MARK: - 8. Full-Screen Native Compose Studio (`ComposableComponentStudioSheet`)
// ============================================================================

@Composable
fun ComposableComponentStudioSheet(
    initialMode: KaleidoEditionMode = KaleidoEditionMode.ARCHIVAL_DAY,
    initialTab: ComposableStudioTab = ComposableStudioTab.WORKFLOWS,
    syncSystemBars: Boolean = true,
    onModeChanged: ((KaleidoEditionMode) -> Unit)? = null,
    onClose: (() -> Unit)? = null,
    modifier: Modifier = Modifier
) {
    val context = LocalContext.current
    var savedCartridges by remember {
        mutableStateOf(ComposableAppForgeStore.listSavedCartridges(context.filesDir))
    }
    var lastSavedCartridgeNotice by remember { mutableStateOf<String?>(null) }
    var state by remember(initialMode, initialTab) {
        val restoredChain = ComposableAppForgeStore.loadActiveWorkbenchChain(context.filesDir)
            ?: ComposableChainValidator.crossDomainCanonicalPreset
        mutableStateOf(
            ComposableStudioState(
                current = ComposableStudioSnapshot(
                    editionMode = initialMode,
                    selectedTab = initialTab,
                    composerChainIds = restoredChain
                )
            )
        )
    }
    val palette = state.palette
    val density = LocalDensity.current
    val isLargeFontScale = density.fontScale >= 1.45f

    if (syncSystemBars) {
        val view = LocalView.current
        if (!view.isInEditMode) {
            SideEffect {
                runCatching {
                    var ctx = view.context
                    while (ctx is ContextWrapper && ctx !is Activity) {
                        ctx = ctx.baseContext
                    }
                    val window = (ctx as? Activity)?.window ?: return@runCatching
                    val controller = WindowCompat.getInsetsController(window, view)
                    controller.isAppearanceLightStatusBars = palette.prefersDarkStatusBarIcons
                    controller.isAppearanceLightNavigationBars = palette.prefersDarkStatusBarIcons
                }
            }
        }
    }

    Box(
        modifier = modifier
            .fillMaxSize()
            .background(palette.canvasColor)
            .testTag(ComposableStudioConstants.COMP_STUDIO_SHEET)
    ) {
        BoxWithConstraints(
            modifier = Modifier
                .fillMaxSize()
                .safeDrawingPadding()
        ) {
            val isTwoColumnSpread = KaleidoFolioLayoutResolver.isTwoColumnFolioSpread(
                widthDp = maxWidth.value,
                fontScale = density.fontScale
            )

            Column(modifier = Modifier.fillMaxSize()) {
                ComposableMastheadHeader(
                    state = state,
                    palette = palette,
                    isLargeFontScale = isLargeFontScale,
                    onUndo = { state = state.undo() },
                    onToggleEdition = {
                        state = state.toggleEditionMode()
                        onModeChanged?.invoke(state.editionMode)
                    },
                    onClose = { onClose?.invoke() }
                )

                Column(
                    modifier = Modifier
                        .fillMaxSize()
                        .verticalScroll(rememberScrollState())
                        .padding(horizontal = 14.dp, vertical = 14.dp)
                        .testTag(ComposableStudioConstants.COMP_STUDIO_SCROLL_VIEW),
                    verticalArrangement = Arrangement.spacedBy(14.dp)
                ) {
                    ComposableFiveTabNavigationPlate(
                        state = state,
                        palette = palette,
                        isLargeFontScale = isLargeFontScale,
                        onSelectTab = { nextTab -> state = state.selectTab(nextTab) }
                    )

                    when (state.selectedTab) {
                        ComposableStudioTab.WORKFLOWS -> ComposableDomainGridContent(
                            domain = ComposableDomain.WORKFLOWS,
                            state = state,
                            palette = palette,
                            isTwoColumnSpread = isTwoColumnSpread,
                            onExercise = { id -> state = state.exerciseComponent(id) }
                        )

                        ComposableStudioTab.REMINDERS -> ComposableDomainGridContent(
                            domain = ComposableDomain.REMINDERS,
                            state = state,
                            palette = palette,
                            isTwoColumnSpread = isTwoColumnSpread,
                            onExercise = { id -> state = state.exerciseComponent(id) }
                        )

                        ComposableStudioTab.PRODUCTIVITY -> ComposableDomainGridContent(
                            domain = ComposableDomain.PRODUCTIVITY,
                            state = state,
                            palette = palette,
                            isTwoColumnSpread = isTwoColumnSpread,
                            onExercise = { id -> state = state.exerciseComponent(id) }
                        )

                        ComposableStudioTab.CHARTS -> Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                            ComposableSharpStampButton(
                                label = if (state.current.useAlternateChartDataset) {
                                    "Dataset: B (Optimized) · Switch to A"
                                } else {
                                    "Dataset: A (Baseline) · Switch to B"
                                },
                                palette = palette,
                                selected = state.current.useAlternateChartDataset,
                                testTagId = ComposableStudioConstants.COMP_BTN_CHART_DATASET_TOGGLE,
                                accessibilityText = "Switch active chart dataset between Baseline and Optimized",
                                onClick = { state = state.toggleChartDataset() },
                                modifier = Modifier.fillMaxWidth(),
                                leadingIcon = { tint ->
                                    Icon(
                                        imageVector = Icons.Default.Refresh,
                                        contentDescription = null,
                                        tint = tint,
                                        modifier = Modifier.size(16.dp)
                                    )
                                }
                            )
                            ComposableDomainGridContent(
                                domain = ComposableDomain.GENERAL_CHARTS,
                                state = state,
                                palette = palette,
                                isTwoColumnSpread = isTwoColumnSpread,
                                onExercise = { id -> state = state.exerciseComponent(id) }
                            )
                        }

                        ComposableStudioTab.COMPOSER -> ComposableMultiDomainWorkbenchContent(
                            state = state,
                            palette = palette,
                            isTwoColumnSpread = isTwoColumnSpread,
                            savedCartridges = savedCartridges,
                            lastSavedCartridgeNotice = lastSavedCartridgeNotice,
                            onApplyPreset = { ids ->
                                state = state.applyComposerPreset(ids)
                            },
                            onToggleWireComponent = { componentId ->
                                val next = state.toggleComponentInComposer(componentId)
                                state = next
                                ComposableAppForgeStore.saveActiveWorkbenchChain(
                                    context.filesDir,
                                    next.current.composerChainIds
                                )
                            },
                            onPopLastNode = {
                                val next = state.popLastComposerComponent()
                                state = next
                                ComposableAppForgeStore.saveActiveWorkbenchChain(
                                    context.filesDir,
                                    next.current.composerChainIds
                                )
                            },
                            onClearChain = {
                                val next = state.clearComposerChain()
                                state = next
                                ComposableAppForgeStore.saveActiveWorkbenchChain(
                                    context.filesDir,
                                    next.current.composerChainIds
                                )
                            },
                            onSaveSwappCartridge = {
                                val saved = ComposableAppForgeStore.saveCartridgeToFilesDir(
                                    baseFilesDir = context.filesDir,
                                    componentIds = state.current.composerChainIds
                                )
                                if (saved != null) {
                                    savedCartridges = ComposableAppForgeStore.listSavedCartridges(context.filesDir)
                                    lastSavedCartridgeNotice = "SAVED app_forge/${saved.fileName} (${saved.sha256Hex.take(12)} · 0 B)"
                                }
                            },
                            onLoadSwappCartridge = { cartridge ->
                                val next = state.applyComposerPreset(cartridge.componentIds)
                                state = next
                                ComposableAppForgeStore.saveActiveWorkbenchChain(
                                    context.filesDir,
                                    cartridge.componentIds
                                )
                                lastSavedCartridgeNotice = "LOADED app_forge/${cartridge.fileName}"
                            },
                            onExecuteChain = { state = state.executeComposedChain() }
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun ComposableMastheadHeader(
    state: ComposableStudioState,
    palette: ComposableStudioPalette,
    isLargeFontScale: Boolean,
    onUndo: () -> Unit,
    onToggleEdition: () -> Unit,
    onClose: () -> Unit
) {
    val stampShape = RoundedCornerShape(ComposableStudioConstants.STAMP_CORNER_RADIUS_DP.dp)

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(palette.plateColor)
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 12.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(2.dp)
            ) {
                Text(
                    text = "COMPOSABLE PIPELINE · ${state.current.exercisedComponentIds.size}/16 VERIFIED · 0 B CLOUD",
                    style = ComposableMonospaceStyle,
                    fontSize = 10.sp,
                    fontWeight = FontWeight.Bold,
                    color = palette.verifiedInkColor,
                    modifier = Modifier.testTag(ComposableStudioConstants.COMP_STUDIO_EGRESS_BADGE)
                )
                Text(
                    text = "Composable Component Studio",
                    fontFamily = FontFamily.Serif,
                    fontWeight = FontWeight.Bold,
                    fontSize = 18.sp,
                    color = palette.bodyInkColor,
                    modifier = Modifier.semantics { heading() }
                )
                Text(
                    text = "${state.editionMode.shortLabel} (${palette.canvasHex}) · ${palette.contrastBadgeLabel}",
                    style = ComposableMonospaceStyle,
                    fontSize = 11.sp,
                    color = palette.secondaryInkColor
                )
            }

            // 1-Tap Undo Button
            Row(
                modifier = Modifier
                    .padding(end = 2.dp, bottom = 2.dp)
                    .composableHardOffsetShadow(palette.shadowColor)
                    .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
                    .clip(stampShape)
                    .background(palette.wellColor, stampShape)
                    .border(BorderStroke(1.dp, palette.frameColor), stampShape)
                    .clickable(enabled = state.canUndo, role = Role.Button, onClick = onUndo)
                    .padding(horizontal = 8.dp, vertical = 8.dp)
                    .testTag(ComposableStudioConstants.COMP_BTN_UNDO)
                    .semantics {
                        role = Role.Button
                        contentDescription = "Undo last composable studio action"
                    },
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.Center
            ) {
                Icon(
                    imageVector = Icons.AutoMirrored.Filled.Undo,
                    contentDescription = null,
                    tint = if (state.canUndo) palette.bodyInkColor else palette.secondaryInkColor,
                    modifier = Modifier.size(16.dp)
                )
            }

            // 1-tap Kaleido Archival Day <-> Nocturne Intaglio Night toggle
            Row(
                modifier = Modifier
                    .padding(end = 2.dp, bottom = 2.dp)
                    .composableHardOffsetShadow(palette.shadowColor)
                    .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
                    .clip(stampShape)
                    .background(palette.accentColor, stampShape)
                    .border(BorderStroke(1.dp, palette.frameColor), stampShape)
                    .clickable(role = Role.Button, onClick = onToggleEdition)
                    .padding(horizontal = 10.dp, vertical = 8.dp)
                    .testTag(ComposableStudioConstants.COMP_STUDIO_DAY_NIGHT_TOGGLE)
                    .semantics {
                        role = Role.Button
                        contentDescription = "Toggle Kaleido Archival Day and Nocturne Intaglio Night edition"
                    },
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.Center
            ) {
                Icon(
                    imageVector = if (state.editionMode.isNight) Icons.Default.LightMode else Icons.Default.DarkMode,
                    contentDescription = null,
                    tint = palette.onAccentStampColor,
                    modifier = Modifier.size(16.dp)
                )
                if (!isLargeFontScale) {
                    Spacer(modifier = Modifier.width(4.dp))
                    Text(
                        text = if (state.editionMode.isNight) "DAY" else "NIGHT",
                        style = ComposableMonospaceStyle,
                        fontWeight = FontWeight.Bold,
                        fontSize = 11.sp,
                        color = palette.onAccentStampColor
                    )
                }
            }

            // Sharp-edged >= 48dp Close Stamp Button
            Row(
                modifier = Modifier
                    .padding(end = 2.dp, bottom = 2.dp)
                    .composableHardOffsetShadow(palette.shadowColor)
                    .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
                    .clip(stampShape)
                    .background(palette.wellColor, stampShape)
                    .border(BorderStroke(1.dp, palette.frameColor), stampShape)
                    .clickable(role = Role.Button, onClick = onClose)
                    .padding(horizontal = 10.dp, vertical = 8.dp)
                    .testTag(ComposableStudioConstants.COMP_STUDIO_CLOSE_BTN)
                    .semantics {
                        role = Role.Button
                        contentDescription = "Close Composable Component Studio"
                    },
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.Center
            ) {
                Icon(
                    imageVector = Icons.Default.Close,
                    contentDescription = null,
                    tint = palette.bodyInkColor,
                    modifier = Modifier.size(16.dp)
                )
                if (!isLargeFontScale) {
                    Spacer(modifier = Modifier.width(4.dp))
                    Text(
                        text = "CLOSE",
                        style = ComposableMonospaceStyle,
                        fontWeight = FontWeight.Bold,
                        fontSize = 11.sp,
                        color = palette.bodyInkColor
                    )
                }
            }
        }

        Box(modifier = Modifier.fillMaxWidth().height(1.dp).background(palette.frameColor))
        Spacer(modifier = Modifier.fillMaxWidth().height(2.dp).background(palette.canvasColor))
        Box(modifier = Modifier.fillMaxWidth().height(1.dp).background(palette.frameColor))
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ComposableFiveTabNavigationPlate(
    state: ComposableStudioState,
    palette: ComposableStudioPalette,
    isLargeFontScale: Boolean,
    onSelectTab: (ComposableStudioTab) -> Unit
) {
    ComposableDoubleIntaglioPlateCard(palette = palette) {
        Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                Text(
                    text = "FOLIO REGISTER · 5 INTERACTIVE WORKBENCHES",
                    style = ComposableMonospaceStyle,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.Bold,
                    color = palette.bodyInkColor,
                    modifier = Modifier
                        .weight(1f)
                        .semantics { heading() }
                )
                Text(
                    text = "0 B EGRESS · UNDO=${state.undoStack.size}",
                    style = ComposableMonospaceStyle,
                    fontSize = 10.sp,
                    fontWeight = FontWeight.Bold,
                    color = palette.verifiedInkColor,
                    maxLines = 1,
                    softWrap = false,
                    overflow = TextOverflow.Ellipsis
                )
            }

            if (isLargeFontScale) {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    for (tab in ComposableStudioTab.entries) {
                        ComposableSharpStampButton(
                            label = "${tab.romanNumeral}. ${tab.shortLabel}",
                            palette = palette,
                            selected = state.selectedTab == tab,
                            testTagId = tab.controlTag,
                            accessibilityText = "Open ${tab.fullTitle}",
                            onClick = { onSelectTab(tab) },
                            modifier = Modifier.fillMaxWidth()
                        )
                    }
                }
            } else {
                val tabs = ComposableStudioTab.entries
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    for (idx in 0..1) {
                        val tab = tabs[idx]
                        ComposableSharpStampButton(
                            label = "${tab.romanNumeral}. ${tab.shortLabel}",
                            palette = palette,
                            selected = state.selectedTab == tab,
                            testTagId = tab.controlTag,
                            accessibilityText = "Open ${tab.fullTitle}",
                            onClick = { onSelectTab(tab) },
                            modifier = Modifier.weight(1f)
                        )
                    }
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    for (idx in 2..3) {
                        val tab = tabs[idx]
                        ComposableSharpStampButton(
                            label = "${tab.romanNumeral}. ${tab.shortLabel}",
                            palette = palette,
                            selected = state.selectedTab == tab,
                            testTagId = tab.controlTag,
                            accessibilityText = "Open ${tab.fullTitle}",
                            onClick = { onSelectTab(tab) },
                            modifier = Modifier.weight(1f)
                        )
                    }
                }
                ComposableSharpStampButton(
                    label = "${tabs[4].romanNumeral}. ${tabs[4].shortLabel} (Multi-Domain DAG)",
                    palette = palette,
                    selected = state.selectedTab == tabs[4],
                    testTagId = tabs[4].controlTag,
                    accessibilityText = "Open ${tabs[4].fullTitle}",
                    onClick = { onSelectTab(tabs[4]) },
                    modifier = Modifier.fillMaxWidth()
                )
            }
        }
    }
}

@Composable
private fun ComposableDomainGridContent(
    domain: ComposableDomain,
    state: ComposableStudioState,
    palette: ComposableStudioPalette,
    isTwoColumnSpread: Boolean,
    onExercise: (String) -> Unit
) {
    val specs = ComposableComponentSpec.byDomain(domain)
    if (isTwoColumnSpread) {
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            specs.chunked(2).forEach { rowSpecs ->
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                    verticalAlignment = Alignment.Top
                ) {
                    rowSpecs.forEach { spec ->
                        Box(modifier = Modifier.weight(1f)) {
                            ComposableComponentCard(
                                spec = spec,
                                state = state,
                                palette = palette,
                                isTablet = true,
                                onExercise = { onExercise(spec.componentId) }
                            )
                        }
                    }
                    if (rowSpecs.size == 1) {
                        Spacer(modifier = Modifier.weight(1f))
                    }
                }
            }
        }
    } else {
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            specs.forEach { spec ->
                ComposableComponentCard(
                    spec = spec,
                    state = state,
                    palette = palette,
                    isTablet = false,
                    onExercise = { onExercise(spec.componentId) }
                )
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ComposableComponentCard(
    spec: ComposableComponentSpec,
    state: ComposableStudioState,
    palette: ComposableStudioPalette,
    isTablet: Boolean,
    onExercise: () -> Unit
) {
    val isExercised = state.current.exercisedComponentIds.contains(spec.componentId)
    ComposableDoubleIntaglioPlateCard(
        palette = palette,
        modifier = Modifier
            .fillMaxWidth()
            .testTag(spec.cardTag)
    ) {
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                Text(
                    text = spec.componentId.uppercase(Locale.US),
                    style = ComposableMonospaceStyle,
                    fontSize = 10.sp,
                    fontWeight = FontWeight.Bold,
                    color = palette.verifiedInkColor,
                    modifier = Modifier.weight(1f)
                )
                Text(
                    text = if (isExercised) "VERIFIED · 0 B" else "READY · 0 B",
                    style = ComposableMonospaceStyle,
                    fontSize = 10.sp,
                    fontWeight = FontWeight.Bold,
                    color = if (isExercised) palette.verifiedInkColor else palette.secondaryInkColor,
                    maxLines = 1,
                    softWrap = false,
                    overflow = TextOverflow.Ellipsis
                )
            }

            Text(
                text = spec.title,
                fontFamily = FontFamily.Serif,
                fontWeight = FontWeight.Bold,
                fontSize = 16.sp,
                color = palette.bodyInkColor,
                modifier = Modifier.semantics { heading() }
            )

            Text(
                text = spec.subtitle,
                fontSize = 13.sp,
                color = palette.secondaryInkColor
            )

            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(4.dp)
            ) {
                ComposableStampBadge(text = spec.portSignature, palette = palette)
                if (spec.requiresHumanSignoff) {
                    ComposableStampBadge(text = "SWPOH1 L3", palette = palette, isAccent = true)
                }
            }

            if (spec.chartSpec != null) {
                ComposableChartCanvas(
                    spec = spec.chartSpec,
                    useAlternate = state.current.useAlternateChartDataset,
                    isTablet = isTablet,
                    palette = palette
                )
            }

            Text(
                text = state.statusSummaryFor(spec.componentId),
                style = ComposableMonospaceStyle,
                fontSize = 11.sp,
                fontWeight = FontWeight.Bold,
                color = palette.bodyInkColor,
                modifier = Modifier
                    .fillMaxWidth()
                    .background(palette.wellColor, RectangleShape)
                    .border(BorderStroke(1.dp, palette.frameColor), RectangleShape)
                    .padding(8.dp)
            )

            ComposableSharpStampButton(
                label = spec.actionLabel,
                palette = palette,
                selected = isExercised,
                testTagId = spec.actionTag,
                accessibilityText = "${spec.actionLabel} for ${spec.title}",
                onClick = onExercise,
                modifier = Modifier.fillMaxWidth(),
                leadingIcon = { tint ->
                    Icon(
                        imageVector = if (spec.requiresHumanSignoff) Icons.Default.Lock else Icons.Default.CheckCircle,
                        contentDescription = null,
                        tint = tint,
                        modifier = Modifier.size(16.dp)
                    )
                }
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ComposableMultiDomainWorkbenchContent(
    state: ComposableStudioState,
    palette: ComposableStudioPalette,
    isTwoColumnSpread: Boolean,
    savedCartridges: List<ComposableSwappCartridge> = emptyList(),
    lastSavedCartridgeNotice: String? = null,
    onApplyPreset: (List<String>) -> Unit,
    onToggleWireComponent: (String) -> Unit = {},
    onPopLastNode: () -> Unit = {},
    onClearChain: () -> Unit = {},
    onSaveSwappCartridge: () -> Unit = {},
    onLoadSwappCartridge: (ComposableSwappCartridge) -> Unit = {},
    onExecuteChain: () -> Unit
) {
    if (isTwoColumnSpread) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.Top
        ) {
            Box(modifier = Modifier.weight(1f)) {
                ComposerWorkbenchCard(
                    state = state,
                    palette = palette,
                    onApplyPreset = onApplyPreset,
                    onToggleWireComponent = onToggleWireComponent,
                    onPopLastNode = onPopLastNode,
                    onClearChain = onClearChain,
                    onSaveSwappCartridge = onSaveSwappCartridge,
                    onExecuteChain = onExecuteChain
                )
            }
            Box(modifier = Modifier.weight(1f)) {
                ComposerLivePreviewCard(
                    state = state,
                    palette = palette,
                    savedCartridges = savedCartridges,
                    lastSavedCartridgeNotice = lastSavedCartridgeNotice,
                    onLoadSwappCartridge = onLoadSwappCartridge
                )
            }
        }
    } else {
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            ComposerWorkbenchCard(
                state = state,
                palette = palette,
                onApplyPreset = onApplyPreset,
                onToggleWireComponent = onToggleWireComponent,
                onPopLastNode = onPopLastNode,
                onClearChain = onClearChain,
                onSaveSwappCartridge = onSaveSwappCartridge,
                onExecuteChain = onExecuteChain
            )
            ComposerLivePreviewCard(
                state = state,
                palette = palette,
                savedCartridges = savedCartridges,
                lastSavedCartridgeNotice = lastSavedCartridgeNotice,
                onLoadSwappCartridge = onLoadSwappCartridge
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ComposerWorkbenchCard(
    state: ComposableStudioState,
    palette: ComposableStudioPalette,
    onApplyPreset: (List<String>) -> Unit,
    onToggleWireComponent: (String) -> Unit = {},
    onPopLastNode: () -> Unit = {},
    onClearChain: () -> Unit = {},
    onSaveSwappCartridge: () -> Unit = {},
    onExecuteChain: () -> Unit
) {
    val activeChain = state.current.composerChainIds
    val tailOutPort = activeChain.lastOrNull()?.let { ComposableComponentSpec.find(it)?.outPort }
    ComposableDoubleIntaglioPlateCard(
        palette = palette,
        modifier = Modifier
            .fillMaxWidth()
            .testTag(ComposableStudioConstants.COMP_COMPOSER_WORKBENCH_CARD)
    ) {
        Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Text(
                text = "V-A. MULTI-DOMAIN PORT CHAIN WORKBENCH",
                style = ComposableMonospaceStyle,
                fontSize = 11.sp,
                fontWeight = FontWeight.Bold,
                color = palette.verifiedInkColor,
                modifier = Modifier.semantics { heading() }
            )

            ComposableSharpStampButton(
                label = "Cross-Domain 4-Step (WF -> REM -> PROD -> CHART)",
                palette = palette,
                selected = activeChain == ComposableChainValidator.crossDomainCanonicalPreset,
                testTagId = ComposableStudioConstants.COMP_BTN_PRESET_CROSS_DOMAIN,
                accessibilityText = "Select Cross-Domain 4-Step Chain",
                onClick = { onApplyPreset(ComposableChainValidator.crossDomainCanonicalPreset) },
                modifier = Modifier.fillMaxWidth()
            )

            ComposableSharpStampButton(
                label = "Budget -> Stacked Allocation Chart",
                palette = palette,
                selected = activeChain == ComposableChainValidator.budgetToChartPreset,
                testTagId = ComposableStudioConstants.COMP_BTN_PRESET_BUDGET_CHART,
                accessibilityText = "Select Budget to Chart Chain",
                onClick = { onApplyPreset(ComposableChainValidator.budgetToChartPreset) },
                modifier = Modifier.fillMaxWidth()
            )

            ComposableSharpStampButton(
                label = "Airlock -> swpoh1 -> Snapshot Commit",
                palette = palette,
                selected = activeChain == ComposableChainValidator.workflowAirlockPreset,
                testTagId = ComposableStudioConstants.COMP_BTN_PRESET_WORKFLOW_AIRLOCK,
                accessibilityText = "Select Airlock to Snapshot Commit Chain",
                onClick = { onApplyPreset(ComposableChainValidator.workflowAirlockPreset) },
                modifier = Modifier.fillMaxWidth()
            )

            ComposableSharpStampButton(
                label = "Probe Port Mismatch (Fail-Closed)",
                palette = palette,
                selected = activeChain == ComposableChainValidator.invalidPortMismatchProbe,
                testTagId = ComposableStudioConstants.COMP_BTN_PRESET_MISMATCH_PROBE,
                accessibilityText = "Probe fail-closed port mismatch rejection",
                onClick = { onApplyPreset(ComposableChainValidator.invalidPortMismatchProbe) },
                modifier = Modifier.fillMaxWidth()
            )

            // Interactive Custom Port-to-Port Edge Wiring Builder (all 16 typed modules)
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(palette.wellColor, RectangleShape)
                    .border(BorderStroke(1.dp, palette.frameColor), RectangleShape)
                    .padding(10.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Text(
                    text = if (tailOutPort != null) {
                        "CUSTOM PORT-TO-PORT EDGE WIRING · TAIL OUT=${tailOutPort.shortLabel} (${activeChain.size}/${ComposableStudioConstants.MAX_CHAIN_LENGTH})"
                    } else {
                        "CUSTOM PORT-TO-PORT EDGE WIRING · TAP ANY ENTRY MODULE (0/${ComposableStudioConstants.MAX_CHAIN_LENGTH})"
                    },
                    style = ComposableMonospaceStyle,
                    fontSize = 10.sp,
                    fontWeight = FontWeight.Bold,
                    color = palette.verifiedInkColor
                )

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    ComposableSharpStampButton(
                        label = "Pop Tail Edge",
                        palette = palette,
                        selected = false,
                        enabled = activeChain.isNotEmpty(),
                        testTagId = ComposableStudioConstants.COMP_BTN_WIRE_POP_LAST,
                        accessibilityText = "Remove last wired module from custom port chain",
                        onClick = onPopLastNode,
                        modifier = Modifier.weight(1f)
                    )
                    ComposableSharpStampButton(
                        label = "Clear Canvas",
                        palette = palette,
                        selected = false,
                        enabled = activeChain.isNotEmpty(),
                        testTagId = ComposableStudioConstants.COMP_BTN_WIRE_CLEAR,
                        accessibilityText = "Clear custom port chain wiring canvas",
                        onClick = onClearChain,
                        modifier = Modifier.weight(1f)
                    )
                }

                // 2-column grid of all 16 typed port modules showing live port compatibility
                ComposableComponentSpec.canonicalCatalog.chunked(2).forEach { pair ->
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        pair.forEach { spec ->
                            val stepIndex = activeChain.indexOf(spec.componentId)
                            val isWired = stepIndex >= 0
                            val portMatchesTail = tailOutPort == null || spec.inPort == tailOutPort
                            val wireBadge = when {
                                isWired -> "#${stepIndex + 1} "
                                portMatchesTail -> "+ "
                                else -> "× "
                            }
                            ComposableSharpStampButton(
                                label = "$wireBadge${spec.title} [${spec.inPort.shortLabel.take(6)}->${spec.outPort.shortLabel.take(6)}]",
                                palette = palette,
                                selected = isWired,
                                testTagId = ComposableStudioConstants.composerToggleTag(spec.componentId),
                                accessibilityText = "Wire or unwire ${spec.title} (${spec.portSignature})",
                                onClick = { onToggleWireComponent(spec.componentId) },
                                modifier = Modifier.weight(1f)
                            )
                        }
                    }
                }
            }

            ComposableSharpStampButton(
                label = "Save .swapp.json Cartridge (app_forge/)",
                palette = palette,
                selected = false,
                enabled = state.composerValidation is CompositionValidationResult.Valid,
                testTagId = ComposableStudioConstants.COMP_BTN_SAVE_SWAPP_CARTRIDGE,
                accessibilityText = "Persist port-checked micro-app cartridge as .swapp.json in local app_forge directory",
                onClick = onSaveSwappCartridge,
                modifier = Modifier.fillMaxWidth()
            )

            ComposableSharpStampButton(
                label = "Execute Composed Micro-App (0 B Cloud)",
                palette = palette,
                selected = state.current.composedRunsCount > 0 && state.composerValidation is CompositionValidationResult.Valid,
                enabled = state.composerValidation is CompositionValidationResult.Valid,
                testTagId = ComposableStudioConstants.COMP_BTN_COMPOSE_RUN,
                accessibilityText = "Execute composed multi-domain micro-app locally",
                onClick = onExecuteChain,
                modifier = Modifier.fillMaxWidth(),
                leadingIcon = { tint ->
                    Icon(
                        imageVector = Icons.Default.Shield,
                        contentDescription = null,
                        tint = tint,
                        modifier = Modifier.size(16.dp)
                    )
                }
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ComposerLivePreviewCard(
    state: ComposableStudioState,
    palette: ComposableStudioPalette,
    savedCartridges: List<ComposableSwappCartridge> = emptyList(),
    lastSavedCartridgeNotice: String? = null,
    onLoadSwappCartridge: (ComposableSwappCartridge) -> Unit = {}
) {
    val validation = state.composerValidation
    val edges = state.wiredPortEdges
    ComposableDoubleIntaglioPlateCard(
        palette = palette,
        modifier = Modifier
            .fillMaxWidth()
            .testTag(ComposableStudioConstants.COMP_COMPOSER_PREVIEW_CARD)
    ) {
        Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Text(
                text = "V-B. LIVE COMPOSED MINI-APP PREVIEW",
                style = ComposableMonospaceStyle,
                fontSize = 11.sp,
                fontWeight = FontWeight.Bold,
                color = palette.verifiedInkColor,
                modifier = Modifier.semantics { heading() }
            )

            when (validation) {
                is CompositionValidationResult.Valid -> {
                    Text(
                        text = "PORT CHAIN VALID · ${validation.inPort.shortLabel} -> ${validation.outPort.shortLabel} · 0 B EGRESS",
                        style = ComposableMonospaceStyle,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Bold,
                        color = palette.verifiedInkColor
                    )
                    Text(
                        text = "CHAIN: ${validation.componentIds.joinToString(" -> ")}",
                        style = ComposableMonospaceStyle,
                        fontSize = 11.sp,
                        color = palette.bodyInkColor,
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(palette.wellColor, RectangleShape)
                            .border(BorderStroke(1.dp, palette.frameColor), RectangleShape)
                            .padding(8.dp)
                    )
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        verticalArrangement = Arrangement.spacedBy(4.dp)
                    ) {
                        ComposableStampBadge(
                            text = "DOMAINS=${validation.domainsCovered.size}",
                            palette = palette
                        )
                        ComposableStampBadge(
                            text = "EDGES=${edges.size}",
                            palette = palette
                        )
                        ComposableStampBadge(
                            text = "RUNS=${state.current.composedRunsCount}",
                            palette = palette
                        )
                        ComposableStampBadge(
                            text = "UNDO=READY",
                            palette = palette
                        )
                    }
                }

                is CompositionValidationResult.Blocked -> {
                    Text(
                        text = "BLOCKED · ${validation.reasonCode.uppercase(Locale.US)}",
                        style = ComposableMonospaceStyle,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Bold,
                        color = palette.accentColor
                    )
                    Text(
                        text = validation.message,
                        style = ComposableMonospaceStyle,
                        fontSize = 11.sp,
                        color = palette.bodyInkColor,
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(palette.wellColor, RectangleShape)
                            .border(BorderStroke(1.dp, palette.frameColor), RectangleShape)
                            .padding(8.dp)
                    )
                }
            }

            if (edges.isNotEmpty()) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(palette.wellColor, RectangleShape)
                        .border(BorderStroke(1.dp, palette.frameColor), RectangleShape)
                        .padding(8.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp)
                ) {
                    Text(
                        text = "TYPED PORT-TO-PORT EDGES (${edges.size})",
                        style = ComposableMonospaceStyle,
                        fontSize = 10.sp,
                        fontWeight = FontWeight.Bold,
                        color = palette.verifiedInkColor
                    )
                    edges.forEachIndexed { idx, edge ->
                        Text(
                            text = "E${idx + 1}: ${edge.edgeSignature} [${if (edge.isTypeCompatible) "MATCH" else "MISMATCH"}]",
                            style = ComposableMonospaceStyle,
                            fontSize = 10.sp,
                            color = if (edge.isTypeCompatible) palette.bodyInkColor else palette.accentColor
                        )
                    }
                }
            }

            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(palette.wellColor, RectangleShape)
                    .border(BorderStroke(1.dp, palette.frameColor), RectangleShape)
                    .padding(8.dp)
                    .testTag(ComposableStudioConstants.COMP_SWAPP_CARTRIDGE_LEDGER),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text(
                    text = "APP FORGE .SWAPP.JSON CARTRIDGES (${savedCartridges.size} SAVED · files/app_forge/)",
                    style = ComposableMonospaceStyle,
                    fontSize = 10.sp,
                    fontWeight = FontWeight.Bold,
                    color = palette.verifiedInkColor
                )
                lastSavedCartridgeNotice?.let { notice ->
                    Text(
                        text = notice,
                        style = ComposableMonospaceStyle,
                        fontSize = 10.sp,
                        fontWeight = FontWeight.Bold,
                        color = palette.bodyInkColor
                    )
                }
                if (savedCartridges.isEmpty()) {
                    Text(
                        text = "Tap 'Save .swapp.json Cartridge' to persist any valid custom port chain locally.",
                        style = ComposableMonospaceStyle,
                        fontSize = 10.sp,
                        color = palette.secondaryInkColor
                    )
                } else {
                    savedCartridges.forEach { cartridge ->
                        ComposableSharpStampButton(
                            label = "Load ${cartridge.title} (${cartridge.fileName})",
                            palette = palette,
                            selected = state.current.composerChainIds == cartridge.componentIds,
                            testTagId = "comp_load_cartridge_${cartridge.cartridgeId}",
                            accessibilityText = "Load saved cartridge ${cartridge.title}",
                            onClick = { onLoadSwappCartridge(cartridge) },
                            modifier = Modifier.fillMaxWidth()
                        )
                    }
                }
            }
        }
    }
}
