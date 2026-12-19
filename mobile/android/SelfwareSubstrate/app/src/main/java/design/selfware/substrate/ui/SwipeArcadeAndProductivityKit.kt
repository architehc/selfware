package design.selfware.substrate.ui

import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.AutoAwesome
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.DarkMode
import androidx.compose.material.icons.filled.GridView
import androidx.compose.material.icons.filled.LightMode
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Shield
import androidx.compose.material.icons.filled.Verified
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
import androidx.compose.ui.input.pointer.pointerInput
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
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.view.WindowCompat
import design.selfware.substrate.bridge.HexColor
import org.json.JSONArray
import org.json.JSONObject
import java.util.Locale
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min

// MARK: - 1. Canonical Shared Accessibility / Test Identifiers & Architectural Invariants

object SwipeArcadeConstants {
    const val SCHEMA_VERSION: String = "selfware.swipe_arcade_productivity.v1"

    /** Razor-mitered `0dp` folio plate corners (zero rounded cards). */
    const val PLATE_CORNER_RADIUS_DP: Int = 0

    /** Micro-chamfered `2dp` letterpress stamp/button/tile corners (zero rounded pills). */
    const val STAMP_CORNER_RADIUS_DP: Int = 2

    /** Strict upper bound across every primitive in the Swipe-Arcade & Productivity Studio (`<= 2dp`). */
    const val MAX_ALLOWED_CORNER_RADIUS_DP: Int = 2

    /** Sharp `1dp` architectural border width. */
    const val FRAME_BORDER_WIDTH_DP: Int = 1

    /** Hard zero-blur `2dp` letterpress / intaglio offset shadow. */
    const val LETTERPRESS_SHADOW_OFFSET_DP: Int = 2

    /** WCAG 2.1 AAA contrast threshold enforced on all text, stamps, and 2048 tile plates. */
    const val MIN_WCAG_AAA_CONTRAST: Double = 7.0

    /** Responsive 2-column Folio Spread breakpoint on tablets & foldables (`>= 600dp`). */
    const val TABLET_FOLIO_SPREAD_BREAKPOINT_DP: Float = 600f

    /** Minimum swipe drag distance in pixels/dp before classifying a 4-way cardinal gesture. */
    const val MIN_SWIPE_THRESHOLD: Float = 24f

    /** Sovereign zero-ads, zero-lootboxes, zero-cloud-egress invariants. */
    const val CLOUD_EGRESS_BYTES: Long = 0L
    const val ADS_COUNT: Int = 0
    const val LOOTBOX_COUNT: Int = 0

    const val SOVEREIGN_ZERO_SEAL: String = "0 Ads / 0 Lootboxes / 0 B Cloud Egress"
    const val SHIPPED_MODEL_MIX_PIPELINE: String =
        "Silero-VAD -> Whisper-Tiny -> FunctionGemma-270M -> Qwen3.5-0.8B-Q4_K_M"

    // Canonical top-level Studio shell & tab tags (shared 1:1 with iOS accessibilityIdentifiers)
    const val TAG_STUDIO_SHEET: String = "swipe_arcade_studio_sheet"
    const val TAG_SCROLL_VIEW: String = "swipe_arcade_scroll_view"
    const val TAG_CLOSE_BTN: String = "swipe_arcade_close_btn"
    const val TAG_EDITION_TOGGLE_BTN: String = "swipe_arcade_edition_toggle_btn"
    const val TAG_TAB_DODGE_BTN: String = "swipe_arcade_tab_dodge_btn"
    const val TAG_TAB_2048_BTN: String = "swipe_arcade_tab_2048_btn"
    const val TAG_TAB_TRIAGE_BTN: String = "swipe_arcade_tab_triage_btn"
    const val TAG_TAB_CATALOG_BTN: String = "swipe_arcade_tab_catalog_btn"

    // Fox Lane Dodge (3-Lane Swipe-to-Avoid Obstacle Runner)
    const val TAG_FOX_DODGE_CANVAS: String = "fox_dodge_canvas"
    const val TAG_FOX_DODGE_LEFT_BTN: String = "fox_dodge_left_btn"
    const val TAG_FOX_DODGE_STAY_BTN: String = "fox_dodge_stay_btn"
    const val TAG_FOX_DODGE_RIGHT_BTN: String = "fox_dodge_right_btn"
    const val TAG_FOX_DODGE_JUMP_BTN: String = "fox_dodge_jump_btn"
    const val TAG_FOX_DODGE_DUCK_BTN: String = "fox_dodge_duck_btn"
    const val TAG_FOX_DODGE_RESET_BTN: String = "fox_dodge_reset_btn"

    // Vellum 2048 Press (4x4 Swipe-to-Merge Puzzle with 1-tap Undo)
    const val TAG_VELLUM_2048_BOARD: String = "vellum_2048_board"
    const val TAG_VELLUM_2048_LEFT_BTN: String = "vellum_2048_left_btn"
    const val TAG_VELLUM_2048_UP_BTN: String = "vellum_2048_up_btn"
    const val TAG_VELLUM_2048_DOWN_BTN: String = "vellum_2048_down_btn"
    const val TAG_VELLUM_2048_RIGHT_BTN: String = "vellum_2048_right_btn"
    const val TAG_VELLUM_2048_UNDO_BTN: String = "vellum_2048_undo_btn"

    // Inbox Zero 4-Way Swipe Triage & FSRS Productivity Deck
    const val TAG_TRIAGE_ACTIVE_CARD: String = "triage_active_card"
    const val TAG_TRIAGE_SWIPE_DONE_BTN: String = "triage_swipe_done_btn"
    const val TAG_TRIAGE_SWIPE_SNOOZE_BTN: String = "triage_swipe_snooze_btn"
    const val TAG_TRIAGE_SWIPE_AI_DRAFT_BTN: String = "triage_swipe_ai_draft_btn"
    const val TAG_TRIAGE_SWIPE_UNDO_BTN: String = "triage_swipe_undo_btn"

    // 8-App Sovereign Arcade & Productivity Catalog + Local Model-Mix Matrix
    const val TAG_8APP_CATALOG_CARD: String = "swipe_arcade_8app_catalog_card"

    val ALL_CANONICAL_IDS: List<String> = listOf(
        TAG_STUDIO_SHEET,
        TAG_SCROLL_VIEW,
        TAG_CLOSE_BTN,
        TAG_EDITION_TOGGLE_BTN,
        TAG_TAB_DODGE_BTN,
        TAG_TAB_2048_BTN,
        TAG_TAB_TRIAGE_BTN,
        TAG_TAB_CATALOG_BTN,
        TAG_FOX_DODGE_CANVAS,
        TAG_FOX_DODGE_LEFT_BTN,
        TAG_FOX_DODGE_STAY_BTN,
        TAG_FOX_DODGE_RIGHT_BTN,
        TAG_FOX_DODGE_JUMP_BTN,
        TAG_FOX_DODGE_DUCK_BTN,
        TAG_FOX_DODGE_RESET_BTN,
        TAG_VELLUM_2048_BOARD,
        TAG_VELLUM_2048_LEFT_BTN,
        TAG_VELLUM_2048_UP_BTN,
        TAG_VELLUM_2048_DOWN_BTN,
        TAG_VELLUM_2048_RIGHT_BTN,
        TAG_VELLUM_2048_UNDO_BTN,
        TAG_TRIAGE_ACTIVE_CARD,
        TAG_TRIAGE_SWIPE_DONE_BTN,
        TAG_TRIAGE_SWIPE_SNOOZE_BTN,
        TAG_TRIAGE_SWIPE_AI_DRAFT_BTN,
        TAG_TRIAGE_SWIPE_UNDO_BTN,
        TAG_8APP_CATALOG_CARD
    )
}

// MARK: - 2. Studio Tabs, Cardinal Gesture Classifier & Deterministic 64-Bit RNG

enum class SwipeArcadeTab(
    val wireId: String,
    val title: String,
    val shortStamp: String,
    val folioCode: String,
    val testTagId: String
) {
    FOX_DODGE(
        wireId = "fox_dodge",
        title = "Fox Lane Dodge",
        shortStamp = "FOX DODGE",
        folioCode = "PLATE I · ARCADE RUNNER",
        testTagId = SwipeArcadeConstants.TAG_TAB_DODGE_BTN
    ),
    VELLUM_2048(
        wireId = "vellum_2048",
        title = "Vellum 2048 Press",
        shortStamp = "2048 PRESS",
        folioCode = "PLATE II · NUMBER PRESS",
        testTagId = SwipeArcadeConstants.TAG_TAB_2048_BTN
    ),
    INBOX_TRIAGE(
        wireId = "inbox_triage",
        title = "Inbox Zero Triage",
        shortStamp = "INBOX ZERO",
        folioCode = "PLATE III · 4-WAY TRIAGE",
        testTagId = SwipeArcadeConstants.TAG_TAB_TRIAGE_BTN
    ),
    FAMOUS_CATALOG(
        wireId = "famous_catalog",
        title = "8-App Sovereign Folio",
        shortStamp = "8-APP FOLIO",
        folioCode = "PLATE IV · MODEL-MIX LEDGER",
        testTagId = SwipeArcadeConstants.TAG_TAB_CATALOG_BTN
    )
}

enum class SwipeCardinalDirection(val wireId: String) {
    LEFT("left"),
    RIGHT("right"),
    UP("up"),
    DOWN("down")
}

object SwipeVectorClassifier {
    /**
     * Classifies a 2D drag vector `(dx, dy)` (screen Y pointing downward) into one of 4 cardinal
     * swipe directions, or `null` if total dominant displacement is below [threshold].
     */
    fun classify(
        dx: Float,
        dy: Float,
        threshold: Float = SwipeArcadeConstants.MIN_SWIPE_THRESHOLD
    ): SwipeCardinalDirection? {
        if (!dx.isFinite() || !dy.isFinite()) return null
        val safeThreshold = max(1f, threshold)
        val ax = abs(dx)
        val ay = abs(dy)
        if (max(ax, ay) < safeThreshold) return null
        return if (ax >= ay) {
            if (dx >= 0f) SwipeCardinalDirection.RIGHT else SwipeCardinalDirection.LEFT
        } else {
            if (dy < 0f) SwipeCardinalDirection.UP else SwipeCardinalDirection.DOWN
        }
    }
}

/** Bit-exact XorShift64* deterministic PRNG shared 1:1 with iOS `SwipeArcadeRng`. */
object SwipeArcadeRng {
    const val DEFAULT_DODGE_SEED: ULong = 0x5E1F_F048_2026_0917uL
    const val DEFAULT_2048_SEED: ULong = 0x2048_F011_0000_0917uL

    fun nextU64(state: ULong): Pair<ULong, ULong> {
        var x = if (state == 0uL) 0x9E37_79B9_7F4A_7C15uL else state
        x = x xor (x shr 12)
        x = x xor (x shl 25)
        x = x xor (x shr 27)
        val value = x * 0x2545_F491_4F6C_DD1DuL
        return Pair(x, value)
    }

    fun nextInt(state: ULong, bound: Int): Pair<ULong, Int> {
        require(bound > 0) { "bound must be > 0" }
        val (nextState, raw) = nextU64(state)
        return Pair(nextState, (raw % bound.toULong()).toInt())
    }
}

// MARK: - 3. Neo-Archival Day & Nocturne Intaglio Night Palette + WCAG AAA 2048 Tile Plates

@Immutable
data class Vellum2048TilePigment(
    val value: Int,
    val fillHex: String,
    val foregroundHex: String,
    val borderHex: String,
    val labelStamp: String
) {
    val fillColor: Color get() = Color(HexColor.parseArgb(fillHex, 0xFFFAF7F0))
    val foregroundColor: Color get() = Color(HexColor.parseArgb(foregroundHex, 0xFF161513))
    val borderColor: Color get() = Color(HexColor.parseArgb(borderHex, 0xFF1B1917))

    val wcagContrastRatio: Double
        get() = KaleidoColorMath.wcagContrastRatio(foregroundHex, fillHex)

    val isWcagAaaCompliant: Boolean
        get() = wcagContrastRatio >= SwipeArcadeConstants.MIN_WCAG_AAA_CONTRAST
}

@Immutable
data class SwipeArcadePalette(
    val editionMode: KaleidoEditionMode,
    val tokens: KaleidoPaletteTokens
) {
    val bgCanvasHex: String get() = tokens.canvasHex
    val bgPlateHex: String get() = tokens.plateHex
    val bgWellHex: String get() = tokens.wellHex
    val primaryInkHex: String get() = tokens.primaryInkHex
    val secondaryInkHex: String get() = tokens.secondaryInkHex
    val frameHex: String get() = tokens.frameHex
    val shadowHex: String get() = tokens.shadowHex
    val cinnabarOrEmberHex: String get() = tokens.foxSealHex
    val prussianOrGoldHex: String get() = if (editionMode.isNight) tokens.brassOrLumenGoldHex else tokens.cobaltOrUltramarineHex
    val verdigrisOrCeladonHex: String get() = tokens.verdigrisOrCeladonHex
    val activeStampFillHex: String get() = tokens.activeStampFillHex
    val onActiveStampHex: String get() = tokens.onActiveStampHex

    val bgCanvas: Color get() = tokens.canvasColor
    val bgPlate: Color get() = tokens.plateColor
    val bgWell: Color get() = tokens.wellColor
    val primaryInk: Color get() = tokens.primaryInkColor
    val secondaryInk: Color get() = tokens.secondaryInkColor
    val frameBorder: Color get() = tokens.frameColor
    val shadowInk: Color get() = tokens.shadowColor
    val cinnabarOrEmber: Color get() = tokens.foxSealColor
    val prussianOrGold: Color get() = Color(HexColor.parseArgb(prussianOrGoldHex, 0xFF19445C))
    val verdigrisOrCeladon: Color get() = tokens.verdigrisOrCeladonColor
    val brassOrCobaltAccent: Color get() = tokens.brassOrLumenGoldColor
    val activeStampFill: Color get() = tokens.activeStampFillColor
    val onActiveStamp: Color get() = tokens.onActiveStampColor

    val plateCornerRadiusDp: Int get() = SwipeArcadeConstants.PLATE_CORNER_RADIUS_DP
    val stampCornerRadiusDp: Int get() = SwipeArcadeConstants.STAMP_CORNER_RADIUS_DP
    val maxCornerRadiusDp: Int get() = SwipeArcadeConstants.MAX_ALLOWED_CORNER_RADIUS_DP

    /**
     * Distinct Kaleido E-Ink / Nocturne Intaglio pigment plate for every 2048 tile tier.
     * Every tier satisfies `wcagContrastRatio(foregroundHex, fillHex) >= 7.0:1` (WCAG 2.1 AAA).
     */
    fun tilePigment(value: Int): Vellum2048TilePigment {
        if (!editionMode.isNight) {
            return when (value) {
                0 -> Vellum2048TilePigment(0, "#EFE9DC", "#3D3932", "#1B1917", "EMPTY")
                2 -> Vellum2048TilePigment(2, "#FAF7F0", "#161513", "#1B1917", "FOLIO II")
                4 -> Vellum2048TilePigment(4, "#F3EBD8", "#161513", "#6E4B11", "BUFF IV")
                8 -> Vellum2048TilePigment(8, "#E3EEF4", "#161513", "#19445C", "COBALT VIII")
                16 -> Vellum2048TilePigment(16, "#E0EFEA", "#161513", "#1E5647", "PATINA XVI")
                32 -> Vellum2048TilePigment(32, "#F6E2DC", "#161513", "#A62B22", "BLOT XXXII")
                64 -> Vellum2048TilePigment(64, "#8E2018", "#FAF7F0", "#1B1917", "WAX LXIV")
                128 -> Vellum2048TilePigment(128, "#1E5647", "#FAF7F0", "#1B1917", "SEAL 128")
                256 -> Vellum2048TilePigment(256, "#19445C", "#FAF7F0", "#1B1917", "PRUSSIAN 256")
                512 -> Vellum2048TilePigment(512, "#6E4B11", "#FAF7F0", "#1B1917", "BULLION 512")
                1024 -> Vellum2048TilePigment(1024, "#382452", "#FAF7F0", "#1B1917", "IMPERIAL 1K")
                else -> Vellum2048TilePigment(value, "#161513", "#FAF7F0", "#A62B22", "CROWN 2048")
            }
        } else {
            return when (value) {
                0 -> Vellum2048TilePigment(0, "#121512", "#BDB5A2", "#7A6C4D", "EMPTY")
                2 -> Vellum2048TilePigment(2, "#171A17", "#ECE6D8", "#7A6C4D", "SLATE II")
                4 -> Vellum2048TilePigment(4, "#211E15", "#ECE6D8", "#DFB45A", "UMBER IV")
                8 -> Vellum2048TilePigment(8, "#142029", "#ECE6D8", "#85B2D6", "LUNAR VIII")
                16 -> Vellum2048TilePigment(16, "#13231F", "#ECE6D8", "#72BEAA", "CELADON XVI")
                32 -> Vellum2048TilePigment(32, "#281714", "#ECE6D8", "#E06D58", "EMBER XXXII")
                64 -> Vellum2048TilePigment(64, "#EA8B78", "#070807", "#ECE6D8", "CORAL LXIV")
                128 -> Vellum2048TilePigment(128, "#72BEAA", "#070807", "#ECE6D8", "PATINA 128")
                256 -> Vellum2048TilePigment(256, "#85B2D6", "#070807", "#ECE6D8", "COBALT 256")
                512 -> Vellum2048TilePigment(512, "#DFB45A", "#070807", "#ECE6D8", "GOLD 512")
                1024 -> Vellum2048TilePigment(1024, "#EDD08A", "#070807", "#ECE6D8", "ELECTRUM 1K")
                else -> Vellum2048TilePigment(value, "#ECE6D8", "#101210", "#DFB45A", "CROWN 2048")
            }
        }
    }

    val canonical2048Tiers: List<Vellum2048TilePigment>
        get() = CANONICAL_TILE_VALUES.map { tilePigment(it) }

    val minimumAllSurfaceTextContrast: Double
        get() {
            val baseMin = tokens.minimumTextContrastRatio
            val tileMin = canonical2048Tiers.minOf { it.wcagContrastRatio }
            return min(baseMin, tileMin)
        }

    val isWcagAaaCompliant: Boolean
        get() = tokens.isWcagAaaCompliant &&
            minimumAllSurfaceTextContrast >= SwipeArcadeConstants.MIN_WCAG_AAA_CONTRAST &&
            maxCornerRadiusDp <= SwipeArcadeConstants.MAX_ALLOWED_CORNER_RADIUS_DP

    companion object {
        val CANONICAL_TILE_VALUES: List<Int> = listOf(0, 2, 4, 8, 16, 32, 64, 128, 256, 512, 1024, 2048)

        fun resolve(mode: KaleidoEditionMode): SwipeArcadePalette =
            SwipeArcadePalette(
                editionMode = mode,
                tokens = KaleidoPaletteTokens.resolve(
                    mode = mode,
                    subPlate = KaleidoAccentSubPlate.FLORENTINE_LETTERPRESS
                )
            )
    }
}

// MARK: - 4. Pure Deterministic State Machine 1: `FoxLaneDodgeState` (3-Lane Swipe-to-Avoid)

enum class FoxRunnerStance(val wireId: String, val badgeLabel: String) {
    RUN("run", "STRIDE"),
    JUMP("jump", "VAULT JUMP"),
    DUCK("duck", "LOW DUCK")
}

enum class FoxTrackEntityKind(
    val wireId: String,
    val displayTitle: String,
    val shortGlyph: String,
    val clearanceHint: String
) {
    LOW_BARRIER(
        wireId = "low_barrier",
        displayTitle = "LOW BARRIER",
        shortGlyph = "BARRIER ▲JUMP",
        clearanceHint = "Swipe UP (Jump) or switch lanes"
    ),
    HIGH_ARCH(
        wireId = "high_arch",
        displayTitle = "HIGH ARCH",
        shortGlyph = "ARCH ▼DUCK",
        clearanceHint = "Swipe DOWN (Duck) or switch lanes"
    ),
    FULL_PILLAR(
        wireId = "full_pillar",
        displayTitle = "FULL PILLAR",
        shortGlyph = "PILLAR ◄►",
        clearanceHint = "Full-height monolith — swipe LEFT or RIGHT"
    ),
    WAX_SEAL_BONUS(
        wireId = "wax_seal_bonus",
        displayTitle = "WAX SEAL BONUS",
        shortGlyph = "★ WAX SEAL",
        clearanceHint = "Collectible sovereign seal (+50 × combo)"
    );

    val isHostile: Boolean
        get() = this != WAX_SEAL_BONUS
}

enum class FoxDodgeAction(val wireId: String) {
    MOVE_LEFT("move_left"),
    STAY("stay"),
    MOVE_RIGHT("move_right"),
    JUMP("jump"),
    DUCK("duck"),
    RESET("reset")
}

@Immutable
data class FoxTrackEntity(
    val id: Int,
    val lane: Int,
    val row: Int,
    val kind: FoxTrackEntityKind
)

@Immutable
data class FoxLaneDodgeState(
    val seed: ULong,
    val rngState: ULong,
    val nextEntityId: Int,
    val tick: Int,
    val lane: Int,
    val stance: FoxRunnerStance,
    val entities: List<FoxTrackEntity>,
    val score: Int,
    val combo: Int,
    val maxCombo: Int,
    val shields: Int,
    val avoidedCount: Int,
    val sealsCollected: Int,
    val collisionsCount: Int,
    val isGameOver: Boolean,
    val lastEventBanner: String,
    val bestScore: Int = 0
) {
    val formattedCombo: String
        get() = "${combo}x"

    val cloudEgressBytes: Long
        get() = SwipeArcadeConstants.CLOUD_EGRESS_BYTES

    fun apply(action: FoxDodgeAction): FoxLaneDodgeState = when (action) {
        FoxDodgeAction.MOVE_LEFT -> step(targetLane = (lane - 1).coerceIn(0, LANE_COUNT - 1), nextStance = FoxRunnerStance.RUN)
        FoxDodgeAction.STAY -> step(targetLane = lane, nextStance = FoxRunnerStance.RUN)
        FoxDodgeAction.MOVE_RIGHT -> step(targetLane = (lane + 1).coerceIn(0, LANE_COUNT - 1), nextStance = FoxRunnerStance.RUN)
        FoxDodgeAction.JUMP -> step(targetLane = lane, nextStance = FoxRunnerStance.JUMP)
        FoxDodgeAction.DUCK -> step(targetLane = lane, nextStance = FoxRunnerStance.DUCK)
        FoxDodgeAction.RESET -> initial(seed = seed, carryBestScore = max(bestScore, score))
    }

    fun applySwipe(direction: SwipeCardinalDirection): FoxLaneDodgeState = when (direction) {
        SwipeCardinalDirection.LEFT -> apply(FoxDodgeAction.MOVE_LEFT)
        SwipeCardinalDirection.RIGHT -> apply(FoxDodgeAction.MOVE_RIGHT)
        SwipeCardinalDirection.UP -> apply(FoxDodgeAction.JUMP)
        SwipeCardinalDirection.DOWN -> apply(FoxDodgeAction.DUCK)
    }

    fun swipeLeft(): FoxLaneDodgeState = apply(FoxDodgeAction.MOVE_LEFT)
    fun stay(): FoxLaneDodgeState = apply(FoxDodgeAction.STAY)
    fun swipeRight(): FoxLaneDodgeState = apply(FoxDodgeAction.MOVE_RIGHT)
    fun jump(): FoxLaneDodgeState = apply(FoxDodgeAction.JUMP)
    fun duck(): FoxLaneDodgeState = apply(FoxDodgeAction.DUCK)
    fun reset(newSeed: ULong = seed): FoxLaneDodgeState =
        initial(seed = newSeed, carryBestScore = max(bestScore, score))

    private fun step(targetLane: Int, nextStance: FoxRunnerStance): FoxLaneDodgeState {
        if (isGameOver) {
            return copy(lastEventBanner = "RUN ENDED · TAP RESET FOR NEW FOLIO TRACK")
        }

        val clampedLane = targetLane.coerceIn(0, LANE_COUNT - 1)
        val advanced = entities.map { it.copy(row = it.row + 1) }
        val atRunnerLine = advanced.filter { it.row == RUNNER_ROW }
        val remainingOnTrack = advanced.filter { it.row in 0 until RUNNER_ROW }.toMutableList()

        var nextScore = score
        var nextCombo = combo
        var nextMaxCombo = maxCombo
        var nextShields = shields
        var nextAvoided = avoidedCount
        var nextSeals = sealsCollected
        var nextCollisions = collisionsCount
        var hitThisTick = false
        var eventSummary: String? = null

        // Evaluate same-lane entities first, then off-lane dodged obstacles
        for (entity in atRunnerLine.filter { it.lane == clampedLane }) {
            when (entity.kind) {
                FoxTrackEntityKind.WAX_SEAL_BONUS -> {
                    nextCombo = min(MAX_COMBO, nextCombo + 1)
                    nextMaxCombo = max(nextMaxCombo, nextCombo)
                    val bonus = 50 * nextCombo
                    nextScore += bonus
                    nextSeals += 1
                    eventSummary = "WAX SEAL COLLECTED (+$bonus · ${nextCombo}x)"
                }

                FoxTrackEntityKind.LOW_BARRIER -> {
                    if (nextStance == FoxRunnerStance.JUMP) {
                        nextCombo = min(MAX_COMBO, nextCombo + 1)
                        nextMaxCombo = max(nextMaxCombo, nextCombo)
                        val pts = 25 * nextCombo
                        nextScore += pts
                        nextAvoided += 1
                        eventSummary = "VAULTED LOW BARRIER (+$pts · ${nextCombo}x)"
                    } else {
                        hitThisTick = true
                        nextShields = max(0, nextShields - 1)
                        nextCollisions += 1
                        nextCombo = 1
                        eventSummary = "HIT LOW BARRIER · SWIPE UP TO JUMP"
                    }
                }

                FoxTrackEntityKind.HIGH_ARCH -> {
                    if (nextStance == FoxRunnerStance.DUCK) {
                        nextCombo = min(MAX_COMBO, nextCombo + 1)
                        nextMaxCombo = max(nextMaxCombo, nextCombo)
                        val pts = 25 * nextCombo
                        nextScore += pts
                        nextAvoided += 1
                        eventSummary = "DUCKED HIGH ARCH (+$pts · ${nextCombo}x)"
                    } else {
                        hitThisTick = true
                        nextShields = max(0, nextShields - 1)
                        nextCollisions += 1
                        nextCombo = 1
                        eventSummary = "HIT HIGH ARCH · SWIPE DOWN TO DUCK"
                    }
                }

                FoxTrackEntityKind.FULL_PILLAR -> {
                    hitThisTick = true
                    nextShields = max(0, nextShields - 1)
                    nextCollisions += 1
                    nextCombo = 1
                    eventSummary = "STRUCK FULL PILLAR · SWIPE LEFT/RIGHT"
                }
            }
        }

        val offLaneHostiles = atRunnerLine.filter { it.lane != clampedLane && it.kind.isHostile }
        if (offLaneHostiles.isNotEmpty()) {
            nextAvoided += offLaneHostiles.size
            if (!hitThisTick) {
                nextCombo = min(MAX_COMBO, nextCombo + 1)
                nextMaxCombo = max(nextMaxCombo, nextCombo)
                val dodgePts = 15 * offLaneHostiles.size * nextCombo
                nextScore += dodgePts
                if (eventSummary == null) {
                    eventSummary = "DODGED ${offLaneHostiles.first().kind.displayTitle} (+$dodgePts · ${nextCombo}x)"
                }
            }
        }

        if (!hitThisTick) {
            nextScore += 10 * nextCombo
        }

        val nextGameOver = nextShields <= 0
        if (nextGameOver) {
            eventSummary = "SHIELDS DEPLETED · FINAL SCORE $nextScore"
        } else if (eventSummary == null) {
            val laneRoman = LANE_LABELS[clampedLane]
            eventSummary = "LANE $laneRoman · ${nextStance.badgeLabel} (${nextCombo}x)"
        }

        // Deterministically spawn next horizon wave at row = 0
        var rng = rngState
        var nextId = nextEntityId
        if (!nextGameOver) {
            val spawned = spawnHorizonWave(rngState = rng, startId = nextId, tickIndex = tick + 1)
            rng = spawned.first
            nextId = spawned.second
            remainingOnTrack.addAll(spawned.third)
        }

        return copy(
            rngState = rng,
            nextEntityId = nextId,
            tick = tick + 1,
            lane = clampedLane,
            stance = nextStance,
            entities = remainingOnTrack.sortedWith(compareBy<FoxTrackEntity> { it.row }.thenBy { it.lane }),
            score = nextScore,
            combo = nextCombo,
            maxCombo = nextMaxCombo,
            shields = nextShields,
            avoidedCount = nextAvoided,
            sealsCollected = nextSeals,
            collisionsCount = nextCollisions,
            isGameOver = nextGameOver,
            lastEventBanner = eventSummary ?: "READY",
            bestScore = max(bestScore, nextScore)
        )
    }

    companion object {
        const val LANE_COUNT: Int = 3
        const val TRACK_ROWS: Int = 6
        const val RUNNER_ROW: Int = 5
        const val INITIAL_SHIELDS: Int = 3
        const val MAX_COMBO: Int = 8
        val LANE_LABELS: List<String> = listOf("I · PORT", "II · MERIDIAN", "III · STARBOARD")

        private fun spawnHorizonWave(
            rngState: ULong,
            startId: Int,
            tickIndex: Int
        ): Triple<ULong, Int, List<FoxTrackEntity>> {
            var rng = rngState
            var id = startId
            val spawned = mutableListOf<FoxTrackEntity>()

            val (r1, primaryLane) = SwipeArcadeRng.nextInt(rng, LANE_COUNT)
            rng = r1
            val (r2, kindRoll) = SwipeArcadeRng.nextInt(rng, 100)
            rng = r2

            val primaryKind = when {
                kindRoll < 30 -> FoxTrackEntityKind.LOW_BARRIER
                kindRoll < 58 -> FoxTrackEntityKind.HIGH_ARCH
                kindRoll < 82 -> FoxTrackEntityKind.FULL_PILLAR
                else -> FoxTrackEntityKind.WAX_SEAL_BONUS
            }
            spawned.add(FoxTrackEntity(id = id++, lane = primaryLane, row = 0, kind = primaryKind))

            // Every other beat, add a secondary feature in a distinct lane (never 3 full pillars!)
            if (tickIndex % 2 == 0) {
                val (r3, offset) = SwipeArcadeRng.nextInt(rng, 2)
                rng = r3
                val secondaryLane = (primaryLane + 1 + offset) % LANE_COUNT
                val (r4, secRoll) = SwipeArcadeRng.nextInt(rng, 100)
                rng = r4
                val secondaryKind = when {
                    secRoll < 40 -> FoxTrackEntityKind.WAX_SEAL_BONUS
                    secRoll < 70 -> FoxTrackEntityKind.LOW_BARRIER
                    else -> FoxTrackEntityKind.HIGH_ARCH
                }
                spawned.add(FoxTrackEntity(id = id++, lane = secondaryLane, row = 0, kind = secondaryKind))
            }

            return Triple(rng, id, spawned)
        }

        fun initial(
            seed: ULong = SwipeArcadeRng.DEFAULT_DODGE_SEED,
            carryBestScore: Int = 0
        ): FoxLaneDodgeState {
            // Seed deterministic opening track on rows 0..3 so frame 0 renders an immediate tactical spread
            var rng = seed
            var nextId = 1
            val openingEntities = mutableListOf<FoxTrackEntity>()
            for (presetRow in listOf(3, 2, 1, 0)) {
                val (nextRng, updatedId, wave) = spawnHorizonWave(rng, nextId, tickIndex = 4 - presetRow)
                rng = nextRng
                nextId = updatedId
                openingEntities.addAll(wave.map { it.copy(row = presetRow) })
            }
            return FoxLaneDodgeState(
                seed = seed,
                rngState = rng,
                nextEntityId = nextId,
                tick = 0,
                lane = 1,
                stance = FoxRunnerStance.RUN,
                entities = openingEntities.sortedWith(compareBy<FoxTrackEntity> { it.row }.thenBy { it.lane }),
                score = 0,
                combo = 1,
                maxCombo = 1,
                shields = INITIAL_SHIELDS,
                avoidedCount = 0,
                sealsCollected = 0,
                collisionsCount = 0,
                isGameOver = false,
                lastEventBanner = "READY · LANE II MERIDIAN · SWIPE OR TAP",
                bestScore = carryBestScore.coerceAtLeast(0)
            )
        }

        /** Deterministic fixture builder for exact unit-test scenario verification. */
        fun fixture(
            lane: Int = 1,
            shields: Int = INITIAL_SHIELDS,
            combo: Int = 1,
            score: Int = 0,
            entities: List<FoxTrackEntity>,
            seed: ULong = SwipeArcadeRng.DEFAULT_DODGE_SEED
        ): FoxLaneDodgeState = FoxLaneDodgeState(
            seed = seed,
            rngState = seed,
            nextEntityId = (entities.maxOfOrNull { it.id } ?: 0) + 1,
            tick = 0,
            lane = lane.coerceIn(0, LANE_COUNT - 1),
            stance = FoxRunnerStance.RUN,
            entities = entities,
            score = score,
            combo = combo.coerceIn(1, MAX_COMBO),
            maxCombo = combo.coerceIn(1, MAX_COMBO),
            shields = shields.coerceAtLeast(0),
            avoidedCount = 0,
            sealsCollected = 0,
            collisionsCount = 0,
            isGameOver = shields <= 0,
            lastEventBanner = "FIXTURE READY"
        )
    }
}

// MARK: - 5. Pure Deterministic State Machine 2: `Vellum2048State` (4x4 Merge + 1-Tap Undo)

enum class SwipeDirection2048(val wireId: String, val label: String) {
    LEFT("left", "LEFT"),
    UP("up", "UP"),
    DOWN("down", "DOWN"),
    RIGHT("right", "RIGHT");

    companion object {
        fun fromCardinal(cardinal: SwipeCardinalDirection): SwipeDirection2048 = when (cardinal) {
            SwipeCardinalDirection.LEFT -> LEFT
            SwipeCardinalDirection.UP -> UP
            SwipeCardinalDirection.DOWN -> DOWN
            SwipeCardinalDirection.RIGHT -> RIGHT
        }
    }
}

@Immutable
data class Vellum2048Snapshot(
    val grid: List<Int>,
    val score: Int,
    val rngState: ULong,
    val moveCount: Int
)

@Immutable
data class Vellum2048State(
    val seed: ULong,
    val rngState: ULong,
    val grid: List<Int>,
    val score: Int,
    val bestScore: Int,
    val moveCount: Int,
    val undoCount: Int,
    val undoStack: List<Vellum2048Snapshot>,
    val lastMergedGain: Int,
    val statusStamp: String
) {
    init {
        require(grid.size == BOARD_CELL_COUNT) { "Vellum 2048 grid must have exactly 16 cells" }
    }

    val highestTile: Int
        get() = grid.maxOrNull() ?: 0

    val hasWon2048: Boolean
        get() = highestTile >= 2048

    val canUndo: Boolean
        get() = undoStack.isNotEmpty()

    val isGameOver: Boolean
        get() = !hasAnyValidMove(grid)

    val cloudEgressBytes: Long
        get() = SwipeArcadeConstants.CLOUD_EGRESS_BYTES

    fun tileAt(row: Int, col: Int): Int = grid[row * BOARD_SIDE + col]

    fun swipe(direction: SwipeDirection2048, spawnNewTile: Boolean = true): Vellum2048State {
        val (mergedGrid, gain) = slideAndMergeBoard(grid, direction)
        if (mergedGrid == grid) {
            return copy(
                lastMergedGain = 0,
                statusStamp = "NO SHIFT (${direction.label}) · TRY ANOTHER VECTOR"
            )
        }

        val snapshot = Vellum2048Snapshot(
            grid = grid,
            score = score,
            rngState = rngState,
            moveCount = moveCount
        )
        val nextUndoStack = (undoStack + snapshot).takeLast(MAX_UNDO_DEPTH)

        var nextRng = rngState
        var finalGrid = mergedGrid
        if (spawnNewTile) {
            val spawned = spawnTileDeterministically(mergedGrid, nextRng)
            finalGrid = spawned.first
            nextRng = spawned.second
        }

        val nextScore = score + gain
        val nextBest = max(bestScore, nextScore)
        val peak = finalGrid.maxOrNull() ?: 0
        val nextStatus = when {
            peak >= 2048 -> "FOLIO 2048 CROWN FORGED (+$gain)"
            !hasAnyValidMove(finalGrid) -> "PRESS LOCKED · TAP UNDO TO REWIND"
            gain > 0 -> "MERGED +$gain · PEAK $peak"
            else -> "SHIFTED ${direction.label} · PEAK $peak"
        }

        return copy(
            rngState = nextRng,
            grid = finalGrid,
            score = nextScore,
            bestScore = nextBest,
            moveCount = moveCount + 1,
            undoStack = nextUndoStack,
            lastMergedGain = gain,
            statusStamp = nextStatus
        )
    }

    fun applyCardinalSwipe(cardinal: SwipeCardinalDirection): Vellum2048State =
        swipe(SwipeDirection2048.fromCardinal(cardinal))

    fun undo(): Vellum2048State {
        val prev = undoStack.lastOrNull() ?: return copy(statusStamp = "UNDO STACK EMPTY")
        return copy(
            rngState = prev.rngState,
            grid = prev.grid,
            score = prev.score,
            moveCount = prev.moveCount,
            undoCount = undoCount + 1,
            undoStack = undoStack.dropLast(1),
            lastMergedGain = 0,
            statusStamp = "REWIND COMPLETE · RESTORED MOVE #${prev.moveCount}"
        )
    }

    fun reset(newSeed: ULong = seed): Vellum2048State =
        initial(seed = newSeed, carryBestScore = bestScore)

    companion object {
        const val BOARD_SIDE: Int = 4
        const val BOARD_CELL_COUNT: Int = 16
        const val MAX_UNDO_DEPTH: Int = 32

        /** Pure 1D 2048 line slide-and-single-merge toward index 0. */
        fun mergeLineLeft(line: List<Int>): Pair<List<Int>, Int> {
            val nonZero = line.filter { it > 0 }
            val result = ArrayList<Int>(BOARD_SIDE)
            var gain = 0
            var i = 0
            while (i < nonZero.size) {
                if (i + 1 < nonZero.size && nonZero[i] == nonZero[i + 1]) {
                    val merged = nonZero[i] * 2
                    result.add(merged)
                    gain += merged
                    i += 2
                } else {
                    result.add(nonZero[i])
                    i += 1
                }
            }
            while (result.size < BOARD_SIDE) {
                result.add(0)
            }
            return Pair(result, gain)
        }

        fun slideAndMergeBoard(grid: List<Int>, direction: SwipeDirection2048): Pair<List<Int>, Int> {
            val out = MutableList(BOARD_CELL_COUNT) { 0 }
            var totalGain = 0

            for (idx in 0 until BOARD_SIDE) {
                val extracted = when (direction) {
                    SwipeDirection2048.LEFT -> List(BOARD_SIDE) { col -> grid[idx * BOARD_SIDE + col] }
                    SwipeDirection2048.RIGHT -> List(BOARD_SIDE) { col -> grid[idx * BOARD_SIDE + (BOARD_SIDE - 1 - col)] }
                    SwipeDirection2048.UP -> List(BOARD_SIDE) { row -> grid[row * BOARD_SIDE + idx] }
                    SwipeDirection2048.DOWN -> List(BOARD_SIDE) { row -> grid[(BOARD_SIDE - 1 - row) * BOARD_SIDE + idx] }
                }
                val (mergedLine, gain) = mergeLineLeft(extracted)
                totalGain += gain
                for (step in 0 until BOARD_SIDE) {
                    when (direction) {
                        SwipeDirection2048.LEFT -> out[idx * BOARD_SIDE + step] = mergedLine[step]
                        SwipeDirection2048.RIGHT -> out[idx * BOARD_SIDE + (BOARD_SIDE - 1 - step)] = mergedLine[step]
                        SwipeDirection2048.UP -> out[step * BOARD_SIDE + idx] = mergedLine[step]
                        SwipeDirection2048.DOWN -> out[(BOARD_SIDE - 1 - step) * BOARD_SIDE + idx] = mergedLine[step]
                    }
                }
            }
            return Pair(out, totalGain)
        }

        fun hasAnyValidMove(grid: List<Int>): Boolean {
            if (grid.any { it == 0 }) return true
            for (r in 0 until BOARD_SIDE) {
                for (c in 0 until BOARD_SIDE) {
                    val v = grid[r * BOARD_SIDE + c]
                    if (c + 1 < BOARD_SIDE && v == grid[r * BOARD_SIDE + c + 1]) return true
                    if (r + 1 < BOARD_SIDE && v == grid[(r + 1) * BOARD_SIDE + c]) return true
                }
            }
            return false
        }

        private fun spawnTileDeterministically(grid: List<Int>, rngState: ULong): Pair<List<Int>, ULong> {
            val emptyIndices = grid.indices.filter { grid[it] == 0 }
            if (emptyIndices.isEmpty()) return Pair(grid, rngState)
            val (r1, slotIdx) = SwipeArcadeRng.nextInt(rngState, emptyIndices.size)
            val (r2, valueRoll) = SwipeArcadeRng.nextInt(r1, 10)
            val tileValue = if (valueRoll == 0) 4 else 2
            val next = grid.toMutableList()
            next[emptyIndices[slotIdx]] = tileValue
            return Pair(next, r2)
        }

        fun initial(
            seed: ULong = SwipeArcadeRng.DEFAULT_2048_SEED,
            carryBestScore: Int = 0
        ): Vellum2048State {
            val blank = List(BOARD_CELL_COUNT) { 0 }
            val (g1, r1) = spawnTileDeterministically(blank, seed)
            val (g2, r2) = spawnTileDeterministically(g1, r1)
            return Vellum2048State(
                seed = seed,
                rngState = r2,
                grid = g2,
                score = 0,
                bestScore = carryBestScore,
                moveCount = 0,
                undoCount = 0,
                undoStack = emptyList(),
                lastMergedGain = 0,
                statusStamp = "VELLUM 4×4 PRESS READY · SWIPE TO MERGE"
            )
        }

        fun fromGrid(
            grid: List<Int>,
            score: Int = 0,
            seed: ULong = SwipeArcadeRng.DEFAULT_2048_SEED
        ): Vellum2048State = Vellum2048State(
            seed = seed,
            rngState = seed,
            grid = grid,
            score = score,
            bestScore = score,
            moveCount = 0,
            undoCount = 0,
            undoStack = emptyList(),
            lastMergedGain = 0,
            statusStamp = "CUSTOM PRESS LOADED"
        )
    }
}

// MARK: - 6. Pure Deterministic State Machine 3: `InboxSwipeTriageState` (4-Way Triage + Local Qwen3.5-0.8B Draft)

enum class TriageSwipeDisposition(
    val wireId: String,
    val stampLabel: String
) {
    STAMP_DONE("stamp_done", "STAMPED DONE"),
    SMART_SNOOZE("smart_snooze", "ANCHOR SNOOZED"),
    LOCAL_AI_DRAFT("local_ai_draft", "QWEN3.5-0.8B DRAFTED"),
    PIN_TO_RIBBON("pin_to_ribbon", "TIMEBLOCK PINNED")
}

@Immutable
data class InboxDossierCard(
    val id: String,
    val senderOrSource: String,
    val subjectTitle: String,
    val summaryBody: String,
    val fsrsOrPriorityBadge: String,
    val snoozeAnchorLabel: String,
    val localQwenDraftText: String,
    val modelPipelineBadge: String = SwipeArcadeConstants.SHIPPED_MODEL_MIX_PIPELINE
) {
    companion object {
        val canonicalDeck: List<InboxDossierCard> = listOf(
            InboxDossierCard(
                id = "dossier_01_zdr_gate",
                senderOrSource = "SIGNAL · SUBSTRATE SECURITY BOARD",
                subjectTitle = "Sign off v0.9.17 Mobile Zero-Egress Release Ledger",
                summaryBody = "Verify all 8 tactile arcade & productivity micro-apps execute strictly on loopback GGUF/ONNX weights with 0 B cloud telemetry.",
                fsrsOrPriorityBadge = "P0 RELEASE · FSRS S=18.4d · R=96%",
                snoozeAnchorLabel = "08:30 Morning Standup Folio",
                localQwenDraftText = "[Qwen3.5-0.8B-Q4_K_M · 0 B Egress] Approved: Loopback FFI & 4-bit GSQ KV residency verified across Android & iOS with zero external sockets."
            ),
            InboxDossierCard(
                id = "dossier_02_fsrs_rust_ffi",
                senderOrSource = "FSRS ANVIL · SPACED MEMORY DECK",
                subjectTitle = "Recall: Why align Android 15/16 JNI .so pages to 16 KB?",
                summaryBody = "Flashcard prompt: Explain bionic mmap() page-alignment invariant for uncompressed FunctionGemma & Whisper-Tiny native libraries.",
                fsrsOrPriorityBadge = "FSRS S=14.2d · D=4.1 · R=93%",
                snoozeAnchorLabel = "19:00 Evening FSRS Review",
                localQwenDraftText = "[Qwen3.5-0.8B-Q4_K_M · 0 B Egress] Answer synthesis: 16 KB ZIP-aligned uncompressed .so segments let bionic mmap() weights directly with zero page-fault copy."
            ),
            InboxDossierCard(
                id = "dossier_03_things_timeblock",
                senderOrSource = "THINGS FOLIO · DEEP WORK RIBBON",
                subjectTitle = "Lock 90-min Horological Deep-Work Block for Kaleido E-Ink",
                summaryBody = "Protect uninterrupted afternoon craft block for WCAG AAA 7.0:1 contrast proofs and iPadOS 2-column Folio Spread.",
                fsrsOrPriorityBadge = "P1 CRAFT · FSRS S=9.6d · R=91%",
                snoozeAnchorLabel = "13:30 Observatory Bell",
                localQwenDraftText = "[Qwen3.5-0.8B-Q4_K_M · 0 B Egress] Scheduled: 14:00-15:30 locked in local Timeblock Ribbon; notifications silenced via FunctionGemma-270M intent."
            ),
            InboxDossierCard(
                id = "dossier_04_voice_memo",
                senderOrSource = "VOICE MEMO · SILERO-VAD -> WHISPER-TINY",
                subjectTitle = "Transcribed 14s Cockpit Note: 1-Tap Undo Everywhere",
                summaryBody = "Every destructive or accidental swipe in 2048 Press and Inbox Triage must reverse deterministically in a single tap.",
                fsrsOrPriorityBadge = "P1 UX · FSRS S=21.0d · R=97%",
                snoozeAnchorLabel = "Tomorrow 09:00 Design Critique",
                localQwenDraftText = "[Qwen3.5-0.8B-Q4_K_M · 0 B Egress] Action item logged: Bounded 32-step immutable snapshot stack wired to Vellum 2048 and Inbox Zero Undo stamps."
            )
        )
    }
}

@Immutable
data class InboxTriageHistoryEntry(
    val previousIndex: Int,
    val previousDoneCount: Int,
    val previousSnoozedCount: Int,
    val previousPinnedCount: Int,
    val previousDraftGeneratedCount: Int,
    val previousDraftCardId: String?,
    val previousBanner: String,
    val disposition: TriageSwipeDisposition
)

@Immutable
data class InboxSwipeTriageState(
    val deck: List<InboxDossierCard>,
    val activeIndex: Int,
    val doneCount: Int,
    val snoozedCount: Int,
    val pinnedCount: Int,
    val draftGeneratedCount: Int,
    val activeDraftForCardId: String?,
    val undoHistory: List<InboxTriageHistoryEntry>,
    val statusBanner: String
) {
    val activeCard: InboxDossierCard?
        get() = deck.getOrNull(activeIndex)

    val remainingCount: Int
        get() = (deck.size - activeIndex).coerceAtLeast(0)

    val isInboxZero: Boolean
        get() = activeIndex >= deck.size

    val activeLocalDraftPreview: String?
        get() {
            val card = activeCard ?: return null
            return if (activeDraftForCardId == card.id) card.localQwenDraftText else null
        }

    val canUndo: Boolean
        get() = undoHistory.isNotEmpty()

    val cloudEgressBytes: Long
        get() = SwipeArcadeConstants.CLOUD_EGRESS_BYTES

    fun applyDisposition(disposition: TriageSwipeDisposition): InboxSwipeTriageState {
        val card = activeCard
        if (card == null) {
            return copy(statusBanner = "INBOX ZERO COMPLETE · TAP UNDO OR RESET DECK")
        }

        val entry = InboxTriageHistoryEntry(
            previousIndex = activeIndex,
            previousDoneCount = doneCount,
            previousSnoozedCount = snoozedCount,
            previousPinnedCount = pinnedCount,
            previousDraftGeneratedCount = draftGeneratedCount,
            previousDraftCardId = activeDraftForCardId,
            previousBanner = statusBanner,
            disposition = disposition
        )
        val nextHistory = (undoHistory + entry).takeLast(32)

        return when (disposition) {
            TriageSwipeDisposition.STAMP_DONE -> {
                val nextIdx = activeIndex + 1
                val banner = if (nextIdx >= deck.size) {
                    "INBOX ZERO ACHIEVED · ALL ${deck.size} DOSSIERS TRIAGED (0 B EGRESS)"
                } else {
                    "STAMPED DONE: ${card.subjectTitle.take(28)}…"
                }
                copy(
                    activeIndex = nextIdx,
                    doneCount = doneCount + 1,
                    activeDraftForCardId = null,
                    undoHistory = nextHistory,
                    statusBanner = banner
                )
            }

            TriageSwipeDisposition.SMART_SNOOZE -> {
                val nextIdx = activeIndex + 1
                val banner = "SNOOZED -> ${card.snoozeAnchorLabel}"
                copy(
                    activeIndex = nextIdx,
                    snoozedCount = snoozedCount + 1,
                    activeDraftForCardId = null,
                    undoHistory = nextHistory,
                    statusBanner = banner
                )
            }

            TriageSwipeDisposition.LOCAL_AI_DRAFT -> {
                copy(
                    draftGeneratedCount = draftGeneratedCount + 1,
                    activeDraftForCardId = card.id,
                    undoHistory = nextHistory,
                    statusBanner = "LOCAL QWEN3.5-0.8B DRAFT READY · 0 B CLOUD EGRESS"
                )
            }

            TriageSwipeDisposition.PIN_TO_RIBBON -> {
                val nextIdx = activeIndex + 1
                copy(
                    activeIndex = nextIdx,
                    pinnedCount = pinnedCount + 1,
                    activeDraftForCardId = null,
                    undoHistory = nextHistory,
                    statusBanner = "PINNED TO 14:00 TIMEBLOCK RIBBON"
                )
            }
        }
    }

    fun applyCardinalSwipe(direction: SwipeCardinalDirection): InboxSwipeTriageState = when (direction) {
        SwipeCardinalDirection.RIGHT -> stampDone()
        SwipeCardinalDirection.LEFT -> smartSnooze()
        SwipeCardinalDirection.UP -> generateLocalAiDraft()
        SwipeCardinalDirection.DOWN -> pinToRibbon()
    }

    fun stampDone(): InboxSwipeTriageState = applyDisposition(TriageSwipeDisposition.STAMP_DONE)
    fun smartSnooze(): InboxSwipeTriageState = applyDisposition(TriageSwipeDisposition.SMART_SNOOZE)
    fun generateLocalAiDraft(): InboxSwipeTriageState = applyDisposition(TriageSwipeDisposition.LOCAL_AI_DRAFT)
    fun pinToRibbon(): InboxSwipeTriageState = applyDisposition(TriageSwipeDisposition.PIN_TO_RIBBON)

    fun undo(): InboxSwipeTriageState {
        val last = undoHistory.lastOrNull() ?: return copy(statusBanner = "NOTHING TO UNDO")
        return copy(
            activeIndex = last.previousIndex,
            doneCount = last.previousDoneCount,
            snoozedCount = last.previousSnoozedCount,
            pinnedCount = last.previousPinnedCount,
            draftGeneratedCount = last.previousDraftGeneratedCount,
            activeDraftForCardId = last.previousDraftCardId,
            undoHistory = undoHistory.dropLast(1),
            statusBanner = "UNDID ${last.disposition.stampLabel} · DOSSIER RESTORED"
        )
    }

    fun resetDeck(): InboxSwipeTriageState = initial(deck = deck)

    companion object {
        fun initial(deck: List<InboxDossierCard> = InboxDossierCard.canonicalDeck): InboxSwipeTriageState =
            InboxSwipeTriageState(
                deck = deck,
                activeIndex = 0,
                doneCount = 0,
                snoozedCount = 0,
                pinnedCount = 0,
                draftGeneratedCount = 0,
                activeDraftForCardId = null,
                undoHistory = emptyList(),
                statusBanner = "4-WAY SWIPE: ► DONE · ◄ SNOOZE · ▲ QWEN3.5 DRAFT · ▼ PIN"
            )
    }
}

// MARK: - 7. Pure Deterministic Catalog 4: `FamousSwipeCatalog` (8 Famous Apps + Model-Mix Matrix)

enum class SwipeAppDomain(val label: String) {
    SWIPE_ARCADE("SWIPE ARCADE"),
    ONE_GESTURE_PRODUCTIVITY("1-GESTURE PRODUCTIVITY")
}

@Immutable
data class FamousSwipeAppSpec(
    val id: String,
    val ordinalPlate: String,
    val title: String,
    val domain: SwipeAppDomain,
    val primaryGestureSignature: String,
    val localModelMix: String,
    val architecturalHighlight: String,
    val interactiveTab: SwipeArcadeTab?,
    val adsCount: Int = SwipeArcadeConstants.ADS_COUNT,
    val lootboxCount: Int = SwipeArcadeConstants.LOOTBOX_COUNT,
    val cloudEgressBytes: Long = SwipeArcadeConstants.CLOUD_EGRESS_BYTES
)

@Immutable
data class ShippedLocalModelSpec(
    val id: String,
    val modelName: String,
    val footprintLabel: String,
    val roleSummary: String,
    val loopbackOnly: Boolean = true
)

object FamousSwipeCatalog {
    const val REQUIRED_APP_COUNT: Int = 8
    const val SOVEREIGN_SEAL: String = SwipeArcadeConstants.SOVEREIGN_ZERO_SEAL
    const val CANONICAL_PIPELINE: String = SwipeArcadeConstants.SHIPPED_MODEL_MIX_PIPELINE

    val shippedModelMixLedger: List<ShippedLocalModelSpec> = listOf(
        ShippedLocalModelSpec(
            id = "silero_vad",
            modelName = "Silero-VAD",
            footprintLabel = "1.8 MB ONNX",
            roleSummary = "Sub-millisecond voice activity gate; zero wake-word cloud leak"
        ),
        ShippedLocalModelSpec(
            id = "whisper_tiny",
            modelName = "Whisper-Tiny",
            footprintLabel = "39 MB Q5_1",
            roleSummary = "On-device 16 kHz PCM voice-to-dossier transcription"
        ),
        ShippedLocalModelSpec(
            id = "function_gemma_270m",
            modelName = "FunctionGemma-270M v7",
            footprintLabel = "182 MB GGUF",
            roleSummary = "Deterministic swipe-intent router & structured tool dispatch"
        ),
        ShippedLocalModelSpec(
            id = "qwen35_08b",
            modelName = "Qwen3.5-0.8B-Q4_K_M",
            footprintLabel = "512 MB GGUF",
            roleSummary = "Instant on-card inbox reply & FSRS flashcard synthesis"
        ),
        ShippedLocalModelSpec(
            id = "ouro_14b",
            modelName = "Ouro-1.4B",
            footprintLabel = "890 MB GGUF",
            roleSummary = "Deep local timeblock solver & multi-step schedule reasoning"
        ),
        ShippedLocalModelSpec(
            id = "mirage_ui_51m",
            modelName = "Mirage-UI-51M",
            footprintLabel = "34 MB INT8",
            roleSummary = "Tactile micro-surface layout & gesture-affordance ranker"
        )
    )

    val apps: List<FamousSwipeAppSpec> = listOf(
        FamousSwipeAppSpec(
            id = "fox_lane_dodge",
            ordinalPlate = "APP 01",
            title = "Fox Lane Dodge",
            domain = SwipeAppDomain.SWIPE_ARCADE,
            primaryGestureSignature = "4-Way Lane / Vault / Duck Swipe",
            localModelMix = "Mirage-UI-51M + FunctionGemma-270M v7",
            architecturalHighlight = "Engraved 3-lane horological runner with cinnabar barriers, arches & wax seals",
            interactiveTab = SwipeArcadeTab.FOX_DODGE
        ),
        FamousSwipeAppSpec(
            id = "orbital_meteor_shield",
            ordinalPlate = "APP 02",
            title = "Orbital Meteor Shield",
            domain = SwipeAppDomain.SWIPE_ARCADE,
            primaryGestureSignature = "Radial Bezel Arc Swipe",
            localModelMix = "Mirage-UI-51M",
            architecturalHighlight = "360° brass vernier shield parry with zero-blur intaglio vectors",
            interactiveTab = null
        ),
        FamousSwipeAppSpec(
            id = "vellum_2048_press",
            ordinalPlate = "APP 03",
            title = "Vellum 2048 Press",
            domain = SwipeAppDomain.SWIPE_ARCADE,
            primaryGestureSignature = "4-Way Merge Swipe + 1-Tap Undo",
            localModelMix = "Mirage-UI-51M + FunctionGemma-270M v7",
            architecturalHighlight = "4×4 Kaleido E-Ink pigment plates (WCAG AAA >= 7.0:1) & 32-step undo",
            interactiveTab = SwipeArcadeTab.VELLUM_2048
        ),
        FamousSwipeAppSpec(
            id = "intaglio_brick_zen",
            ordinalPlate = "APP 04",
            title = "Intaglio Brick Zen",
            domain = SwipeAppDomain.SWIPE_ARCADE,
            primaryGestureSignature = "1-Thumb Horizontal Rail Glide",
            localModelMix = "Mirage-UI-51M",
            architecturalHighlight = "Zero-timer meditative letterpress mason blocks & harmonic ricochet",
            interactiveTab = null
        ),
        FamousSwipeAppSpec(
            id = "inbox_zero_swipe_triage",
            ordinalPlate = "APP 05",
            title = "Inbox Zero Swipe Triage",
            domain = SwipeAppDomain.ONE_GESTURE_PRODUCTIVITY,
            primaryGestureSignature = "Right Done · Left Snooze · Up AI Draft",
            localModelMix = "Silero-VAD + Whisper-Tiny + FunctionGemma-270M v7 + Qwen3.5-0.8B",
            architecturalHighlight = "Superhuman/Things-grade dossier deck with instant local 0 B egress draft",
            interactiveTab = SwipeArcadeTab.INBOX_TRIAGE
        ),
        FamousSwipeAppSpec(
            id = "timeblock_ribbon_slider",
            ordinalPlate = "APP 06",
            title = "Timeblock Ribbon Slider",
            domain = SwipeAppDomain.ONE_GESTURE_PRODUCTIVITY,
            primaryGestureSignature = "Vertical 15-Min Vernier Drag",
            localModelMix = "FunctionGemma-270M v7 + Ouro-1.4B",
            architecturalHighlight = "Tactile day-ribbon sculptor backed by Ouro-1.4B constraint solver",
            interactiveTab = null
        ),
        FamousSwipeAppSpec(
            id = "fsrs_swipe_flashcard_anvil",
            ordinalPlate = "APP 07",
            title = "FSRS Swipe Flashcard Anvil",
            domain = SwipeAppDomain.ONE_GESTURE_PRODUCTIVITY,
            primaryGestureSignature = "4-Grade Memory Recall Swipe",
            localModelMix = "Qwen3.5-0.8B + Ouro-1.4B + Whisper-Tiny",
            architecturalHighlight = "Spaced-repetition stability & retrievability math on cotton-vellum plates",
            interactiveTab = SwipeArcadeTab.INBOX_TRIAGE
        ),
        FamousSwipeAppSpec(
            id = "habit_press_streak_grid",
            ordinalPlate = "APP 08",
            title = "Habit Press Streak Grid",
            domain = SwipeAppDomain.ONE_GESTURE_PRODUCTIVITY,
            primaryGestureSignature = "1-Tap Wax Stamp Punch",
            localModelMix = "FunctionGemma-270M v7 + Mirage-UI-51M",
            architecturalHighlight = "Engraved 90-day punch-card matrix with deterministic streak proofs",
            interactiveTab = null
        )
    )

    val totalCloudEgressBytes: Long
        get() = apps.sumOf { it.cloudEgressBytes }

    val totalAdsAndLootboxes: Int
        get() = apps.sumOf { it.adsCount + it.lootboxCount }

    fun resolveFolioColumns(widthDp: Float, fontScale: Float = 1.0f): Int =
        KaleidoFolioLayoutResolver.resolveFolioColumns(widthDp = widthDp, fontScale = fontScale)
}

// MARK: - 8. Top-Level Deterministic Studio State Container

@Immutable
data class SwipeArcadeStudioState(
    val editionMode: KaleidoEditionMode = KaleidoEditionMode.ARCHIVAL_DAY,
    val activeTab: SwipeArcadeTab = SwipeArcadeTab.FOX_DODGE,
    val dodgeState: FoxLaneDodgeState = FoxLaneDodgeState.initial(),
    val vellum2048State: Vellum2048State = Vellum2048State.initial(),
    val triageState: InboxSwipeTriageState = InboxSwipeTriageState.initial()
) {
    val palette: SwipeArcadePalette
        get() = SwipeArcadePalette.resolve(editionMode)

    val cloudEgressBytes: Long
        get() = SwipeArcadeConstants.CLOUD_EGRESS_BYTES

    fun toggleEdition(): SwipeArcadeStudioState =
        copy(editionMode = editionMode.toggled())

    fun selectTab(tab: SwipeArcadeTab): SwipeArcadeStudioState =
        copy(activeTab = tab)
}

/**
 * Local `SharedPreferences` JSON snapshot persistence for Arcade high scores (Fox Lane Dodge &
 * Vellum 2048 Press), Vellum 2048 active board, and FSRS / Inbox Zero 4-way swipe triage state
 * (including undo history) so user progress survives sheet dismissal (`0 B` cloud egress).
 */
object SwipeArcadeSnapshotStore {
    const val PREFS_NAME: String = "selfware_swipe_arcade_studio_v1"
    const val KEY_SNAPSHOT_JSON: String = "swipe_arcade_snapshot_json"
    private const val SNAPSHOT_SCHEMA: String = "selfware.swipe_arcade_snapshot.v1"

    fun encodeSnapshotJson(state: SwipeArcadeStudioState): String {
        val foxBest = max(state.dodgeState.bestScore, state.dodgeState.score)
        val vellumBest = max(state.vellum2048State.bestScore, state.vellum2048State.score)
        val gridArr = JSONArray().apply { state.vellum2048State.grid.forEach { put(it) } }

        val historyArr = JSONArray().apply {
            state.triageState.undoHistory.takeLast(32).forEach { h ->
                put(
                    JSONObject()
                        .put("previous_index", h.previousIndex)
                        .put("previous_done", h.previousDoneCount)
                        .put("previous_snoozed", h.previousSnoozedCount)
                        .put("previous_pinned", h.previousPinnedCount)
                        .put("previous_draft_count", h.previousDraftGeneratedCount)
                        .put("previous_draft_card_id", h.previousDraftCardId ?: "")
                        .put("previous_banner", h.previousBanner)
                        .put("disposition", h.disposition.wireId)
                )
            }
        }

        val triageObj = JSONObject()
            .put("active_index", state.triageState.activeIndex)
            .put("done_count", state.triageState.doneCount)
            .put("snoozed_count", state.triageState.snoozedCount)
            .put("pinned_count", state.triageState.pinnedCount)
            .put("draft_generated_count", state.triageState.draftGeneratedCount)
            .put("active_draft_for_card_id", state.triageState.activeDraftForCardId ?: "")
            .put("status_banner", state.triageState.statusBanner)
            .put("undo_history", historyArr)

        val vellumObj = JSONObject()
            .put("grid", gridArr)
            .put("score", state.vellum2048State.score)
            .put("best_score", vellumBest)
            .put("move_count", state.vellum2048State.moveCount)
            .put("undo_count", state.vellum2048State.undoCount)
            .put("rng_state_hex", state.vellum2048State.rngState.toString(16))

        return JSONObject()
            .put("schema", SNAPSHOT_SCHEMA)
            .put("fox_dodge_best_score", foxBest)
            .put("vellum_2048", vellumObj)
            .put("fsrs_inbox_triage", triageObj)
            .put("cloud_egress_bytes", 0L)
            .toString()
    }

    fun decodeSnapshotJson(
        rawJson: String,
        baseState: SwipeArcadeStudioState = SwipeArcadeStudioState()
    ): SwipeArcadeStudioState = runCatching {
        val root = JSONObject(rawJson)
        val foxBest = root.optInt("fox_dodge_best_score", 0).coerceAtLeast(0)
        val restoredDodge = baseState.dodgeState.copy(
            bestScore = max(baseState.dodgeState.bestScore, foxBest)
        )

        val restoredVellum = root.optJSONObject("vellum_2048")?.let { vObj ->
            val best = vObj.optInt("best_score", 0).coerceAtLeast(0)
            val gridArr = vObj.optJSONArray("grid")
            val parsedGrid = buildList {
                if (gridArr != null) {
                    for (i in 0 until gridArr.length()) {
                        add(gridArr.optInt(i, 0).coerceAtLeast(0))
                    }
                }
            }
            if (parsedGrid.size == Vellum2048State.BOARD_CELL_COUNT && parsedGrid.any { it > 0 }) {
                val rng = vObj.optString("rng_state_hex")
                    .takeIf { it.isNotBlank() }
                    ?.toULongOrNull(16)
                    ?: baseState.vellum2048State.rngState
                val score = vObj.optInt("score", 0).coerceAtLeast(0)
                baseState.vellum2048State.copy(
                    rngState = rng,
                    grid = parsedGrid,
                    score = score,
                    bestScore = max(best, score),
                    moveCount = vObj.optInt("move_count", 0).coerceAtLeast(0),
                    undoCount = vObj.optInt("undo_count", 0).coerceAtLeast(0)
                )
            } else {
                baseState.vellum2048State.copy(bestScore = best)
            }
        } ?: baseState.vellum2048State

        val restoredTriage = root.optJSONObject("fsrs_inbox_triage")?.let { tObj ->
            val deck = baseState.triageState.deck
            val activeIndex = tObj.optInt("active_index", 0).coerceIn(0, deck.size)
            val draftCardId = tObj.optString("active_draft_for_card_id").trim().takeIf { it.isNotEmpty() }
            val historyArr = tObj.optJSONArray("undo_history")
            val history = buildList {
                if (historyArr != null) {
                    for (i in 0 until historyArr.length()) {
                        val hObj = historyArr.optJSONObject(i) ?: continue
                        val dispWire = hObj.optString("disposition")
                        val disp = TriageSwipeDisposition.entries.firstOrNull { it.wireId == dispWire }
                            ?: continue
                        add(
                            InboxTriageHistoryEntry(
                                previousIndex = hObj.optInt("previous_index", 0).coerceIn(0, deck.size),
                                previousDoneCount = hObj.optInt("previous_done", 0).coerceAtLeast(0),
                                previousSnoozedCount = hObj.optInt("previous_snoozed", 0).coerceAtLeast(0),
                                previousPinnedCount = hObj.optInt("previous_pinned", 0).coerceAtLeast(0),
                                previousDraftGeneratedCount = hObj.optInt("previous_draft_count", 0).coerceAtLeast(0),
                                previousDraftCardId = hObj.optString("previous_draft_card_id").trim().takeIf { it.isNotEmpty() },
                                previousBanner = hObj.optString("previous_banner", baseState.triageState.statusBanner),
                                disposition = disp
                            )
                        )
                    }
                }
            }
            baseState.triageState.copy(
                activeIndex = activeIndex,
                doneCount = tObj.optInt("done_count", 0).coerceAtLeast(0),
                snoozedCount = tObj.optInt("snoozed_count", 0).coerceAtLeast(0),
                pinnedCount = tObj.optInt("pinned_count", 0).coerceAtLeast(0),
                draftGeneratedCount = tObj.optInt("draft_generated_count", 0).coerceAtLeast(0),
                activeDraftForCardId = draftCardId,
                undoHistory = history,
                statusBanner = tObj.optString("status_banner", baseState.triageState.statusBanner)
            )
        } ?: baseState.triageState

        baseState.copy(
            dodgeState = restoredDodge,
            vellum2048State = restoredVellum,
            triageState = restoredTriage
        )
    }.getOrDefault(baseState)

    fun load(
        context: Context,
        initialMode: KaleidoEditionMode,
        initialTab: SwipeArcadeTab
    ): SwipeArcadeStudioState {
        val base = SwipeArcadeStudioState(
            editionMode = initialMode,
            activeTab = initialTab
        )
        val raw = runCatching {
            context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                .getString(KEY_SNAPSHOT_JSON, null)
        }.getOrNull()?.takeIf { it.isNotBlank() } ?: return base
        return decodeSnapshotJson(raw, baseState = base)
    }

    fun save(context: Context, state: SwipeArcadeStudioState) {
        runCatching {
            val encoded = encodeSnapshotJson(state)
            context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
                .edit()
                .putString(KEY_SNAPSHOT_JSON, encoded)
                .apply()
        }
    }
}

// MARK: - 9. Sharp-Edge Compose Visual Primitives (0-2dp Miter, 1dp Border, 2dp Hard Shadow)

private val ArcadeMonoStyle = TextStyle(
    fontFamily = FontFamily.Monospace,
    fontFeatureSettings = "tnum"
)

private fun Modifier.arcadeHardOffsetShadow(
    shadowColor: Color,
    offsetDp: Dp = SwipeArcadeConstants.LETTERPRESS_SHADOW_OFFSET_DP.dp
): Modifier = this.drawBehind {
    val px = offsetDp.toPx()
    drawRect(
        color = shadowColor,
        topLeft = Offset(px, px),
        size = Size(size.width, size.height)
    )
}

@Composable
private fun SwipeArcadeStampButton(
    label: String,
    palette: SwipeArcadePalette,
    testTagId: String,
    accessibilityText: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    selected: Boolean = false,
    accentFillColor: Color? = null,
    accentTextColor: Color? = null,
    enabled: Boolean = true,
    leadingIcon: (@Composable (Color) -> Unit)? = null
) {
    val shape = RoundedCornerShape(palette.stampCornerRadiusDp.dp)
    val bgColor = when {
        !enabled -> palette.bgWell
        selected -> palette.activeStampFill
        accentFillColor != null -> accentFillColor
        else -> palette.bgPlate
    }
    val fgColor = when {
        !enabled -> palette.secondaryInk
        selected -> palette.onActiveStamp
        accentTextColor != null -> accentTextColor
        else -> palette.primaryInk
    }
    val borderWidth = if (selected) 2.dp else 1.dp

    Row(
        modifier = modifier
            .padding(end = 2.dp, bottom = 2.dp)
            .arcadeHardOffsetShadow(palette.shadowInk, offsetDp = 2.dp)
            .defaultMinSize(minWidth = 48.dp, minHeight = 48.dp)
            .clip(shape)
            .background(bgColor, shape)
            .border(BorderStroke(borderWidth, palette.frameBorder), shape)
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .padding(horizontal = 10.dp, vertical = 10.dp)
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
            Spacer(modifier = Modifier.width(5.dp))
        }
        Text(
            text = label,
            color = fgColor,
            style = ArcadeMonoStyle,
            fontWeight = FontWeight.Bold,
            fontSize = 12.sp,
            textAlign = TextAlign.Center
        )
    }
}

@Composable
private fun SwipeArcadeBadgeChip(
    text: String,
    palette: SwipeArcadePalette,
    highlightColor: Color = palette.primaryInk
) {
    val shape = RoundedCornerShape(palette.stampCornerRadiusDp.dp)
    Text(
        text = text,
        style = ArcadeMonoStyle,
        fontSize = 10.sp,
        fontWeight = FontWeight.Bold,
        color = highlightColor,
        maxLines = 1,
        softWrap = false,
        overflow = TextOverflow.Ellipsis,
        modifier = Modifier
            .background(palette.bgWell, shape)
            .border(BorderStroke(1.dp, palette.frameBorder), shape)
            .padding(horizontal = 8.dp, vertical = 4.dp)
    )
}

// MARK: - 10. Flagship Full-Screen Sheet (`SwipeArcadeProductivityStudioSheet`)

@Composable
fun SwipeArcadeProductivityStudioScreen(
    initialMode: KaleidoEditionMode = KaleidoEditionMode.ARCHIVAL_DAY,
    initialTab: SwipeArcadeTab = SwipeArcadeTab.FOX_DODGE,
    syncSystemBars: Boolean = true,
    onModeChanged: ((KaleidoEditionMode) -> Unit)? = null,
    onClose: (() -> Unit)? = null,
    modifier: Modifier = Modifier
) {
    SwipeArcadeProductivityStudioSheet(
        initialMode = initialMode,
        initialTab = initialTab,
        syncSystemBars = syncSystemBars,
        onModeChanged = onModeChanged,
        onClose = onClose,
        modifier = modifier
    )
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun SwipeArcadeProductivityStudioSheet(
    initialMode: KaleidoEditionMode = KaleidoEditionMode.ARCHIVAL_DAY,
    initialTab: SwipeArcadeTab = SwipeArcadeTab.FOX_DODGE,
    syncSystemBars: Boolean = true,
    onModeChanged: ((KaleidoEditionMode) -> Unit)? = null,
    onClose: (() -> Unit)? = null,
    modifier: Modifier = Modifier
) {
    val context = LocalContext.current
    var studioState by remember(initialMode, initialTab) {
        mutableStateOf(
            SwipeArcadeSnapshotStore.load(
                context = context,
                initialMode = initialMode,
                initialTab = initialTab
            )
        )
    }
    fun commitStudioState(next: SwipeArcadeStudioState) {
        studioState = next
        SwipeArcadeSnapshotStore.save(context, next)
    }
    val palette = studioState.palette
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
                    controller.isAppearanceLightStatusBars = palette.tokens.prefersDarkStatusBarIcons
                    controller.isAppearanceLightNavigationBars = palette.tokens.prefersDarkStatusBarIcons
                }
            }
        }
    }

    Box(
        modifier = modifier
            .fillMaxSize()
            .background(palette.bgCanvas)
            .testTag(SwipeArcadeConstants.TAG_STUDIO_SHEET)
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
                SwipeArcadeMasthead(
                    studioState = studioState,
                    palette = palette,
                    isLargeFontScale = isLargeFontScale,
                    onToggleEdition = {
                        studioState = studioState.toggleEdition()
                        onModeChanged?.invoke(studioState.editionMode)
                    },
                    onClose = { onClose?.invoke() }
                )

                Column(
                    modifier = Modifier
                        .fillMaxSize()
                        .verticalScroll(rememberScrollState())
                        .padding(horizontal = 14.dp, vertical = 12.dp)
                        .testTag(SwipeArcadeConstants.TAG_SCROLL_VIEW),
                    verticalArrangement = Arrangement.spacedBy(14.dp)
                ) {
                    SwipeArcadeTabSelectorPlate(
                        activeTab = studioState.activeTab,
                        palette = palette,
                        isLargeFontScale = isLargeFontScale,
                        onSelectTab = { tab ->
                            studioState = studioState.selectTab(tab)
                        }
                    )

                    KaleidoDoubleHairlineRule(tokens = palette.tokens)

                    when (studioState.activeTab) {
                        SwipeArcadeTab.FOX_DODGE -> {
                            FoxLaneDodgeFolioSection(
                                state = studioState.dodgeState,
                                palette = palette,
                                isTwoColumnSpread = isTwoColumnSpread,
                                isLargeFontScale = isLargeFontScale,
                                onUpdate = { next -> commitStudioState(studioState.copy(dodgeState = next)) }
                            )
                        }

                        SwipeArcadeTab.VELLUM_2048 -> {
                            Vellum2048FolioSection(
                                state = studioState.vellum2048State,
                                palette = palette,
                                isTwoColumnSpread = isTwoColumnSpread,
                                isLargeFontScale = isLargeFontScale,
                                onUpdate = { next -> commitStudioState(studioState.copy(vellum2048State = next)) }
                            )
                        }

                        SwipeArcadeTab.INBOX_TRIAGE -> {
                            InboxZeroTriageFolioSection(
                                state = studioState.triageState,
                                palette = palette,
                                isTwoColumnSpread = isTwoColumnSpread,
                                isLargeFontScale = isLargeFontScale,
                                onUpdate = { next -> commitStudioState(studioState.copy(triageState = next)) }
                            )
                        }

                        SwipeArcadeTab.FAMOUS_CATALOG -> {
                            Famous8AppCatalogFolioCard(
                                palette = palette,
                                isTwoColumnSpread = isTwoColumnSpread,
                                onLaunchPlayableTab = { tab ->
                                    studioState = studioState.selectTab(tab)
                                }
                            )
                        }
                    }

                    // Keep the 8-App Sovereign Catalog & Model-Mix Ledger inspectable below playable decks
                    // with zero duplicate testTag instances when FAMOUS_CATALOG is already the active stage.
                    if (studioState.activeTab != SwipeArcadeTab.FAMOUS_CATALOG) {
                        KaleidoDoubleHairlineRule(tokens = palette.tokens)
                        Famous8AppCatalogFolioCard(
                            palette = palette,
                            isTwoColumnSpread = isTwoColumnSpread,
                            onLaunchPlayableTab = { tab ->
                                studioState = studioState.selectTab(tab)
                            }
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun SwipeArcadeMasthead(
    studioState: SwipeArcadeStudioState,
    palette: SwipeArcadePalette,
    isLargeFontScale: Boolean,
    onToggleEdition: () -> Unit,
    onClose: () -> Unit
) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(palette.bgPlate)
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 14.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            if (!isLargeFontScale) {
                KaleidoOctagonalFoxCrest(tokens = palette.tokens, sizeDp = 42.dp)
            }

            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(2.dp)
            ) {
                Text(
                    text = "${studioState.activeTab.folioCode} · 0 B CLOUD",
                    style = ArcadeMonoStyle,
                    fontSize = 10.sp,
                    fontWeight = FontWeight.Bold,
                    color = palette.tokens.accentInkColor
                )
                Text(
                    text = "Sovereign Swipe-Arcade & Productivity",
                    fontFamily = FontFamily.Serif,
                    fontWeight = FontWeight.Bold,
                    fontSize = 17.sp,
                    color = palette.primaryInk,
                    modifier = Modifier.semantics { heading() }
                )
                Text(
                    text = "${studioState.editionMode.displayName} (${palette.bgCanvasHex})",
                    style = ArcadeMonoStyle,
                    fontSize = 11.sp,
                    color = palette.secondaryInk
                )
            }

            SwipeArcadeStampButton(
                label = if (isLargeFontScale) "×" else "CLOSE",
                palette = palette,
                testTagId = SwipeArcadeConstants.TAG_CLOSE_BTN,
                accessibilityText = "Close Swipe-Arcade and Productivity Studio",
                onClick = onClose,
                leadingIcon = { tint ->
                    Icon(Icons.Default.Close, contentDescription = null, tint = tint, modifier = Modifier.size(16.dp))
                }
            )
        }

        // Dedicated live Day (#F4EFE4) <-> Night (#101210) polarity ribbon (never squeezes on 360dp / AX4)
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 14.dp)
                .padding(bottom = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            SwipeArcadeStampButton(
                label = if (studioState.editionMode.isNight) {
                    "EDITION: NOCTURNE NIGHT (#101210) -> FLIP DAY"
                } else {
                    "EDITION: ARCHIVAL DAY (#F4EFE4) -> FLIP NIGHT"
                },
                palette = palette,
                testTagId = SwipeArcadeConstants.TAG_EDITION_TOGGLE_BTN,
                accessibilityText = "Toggle between Kaleido Archival Day and Nocturne Intaglio Night",
                onClick = onToggleEdition,
                modifier = Modifier.fillMaxWidth(),
                leadingIcon = { tint ->
                    Icon(
                        imageVector = if (studioState.editionMode.isNight) Icons.Default.DarkMode else Icons.Default.LightMode,
                        contentDescription = null,
                        tint = tint,
                        modifier = Modifier.size(16.dp)
                    )
                }
            )
        }

        Box(modifier = Modifier.fillMaxWidth().height(1.dp).background(palette.frameBorder))
        Spacer(modifier = Modifier.fillMaxWidth().height(2.dp).background(palette.bgCanvas))
        Box(modifier = Modifier.fillMaxWidth().height(1.dp).background(palette.frameBorder))
    }
}

@Composable
private fun SwipeArcadeTabSelectorPlate(
    activeTab: SwipeArcadeTab,
    palette: SwipeArcadePalette,
    isLargeFontScale: Boolean,
    onSelectTab: (SwipeArcadeTab) -> Unit
) {
    KaleidoFolioPlateCard(tokens = palette.tokens, contentPadding = 12.dp) {
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(
                text = "SELECT TACTILE STUDIO FOLIO (1-THUMB SWIPE + >= 48DP STAMPS)",
                style = ArcadeMonoStyle,
                fontSize = 10.sp,
                fontWeight = FontWeight.Bold,
                color = palette.tokens.accentInkColor
            )

            if (isLargeFontScale) {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    for (tab in SwipeArcadeTab.entries) {
                        SwipeArcadeStampButton(
                            label = tab.title,
                            palette = palette,
                            selected = activeTab == tab,
                            testTagId = tab.testTagId,
                            accessibilityText = "Open ${tab.title}",
                            onClick = { onSelectTab(tab) },
                            modifier = Modifier.fillMaxWidth()
                        )
                    }
                }
            } else {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    for (tab in listOf(SwipeArcadeTab.FOX_DODGE, SwipeArcadeTab.VELLUM_2048)) {
                        SwipeArcadeStampButton(
                            label = tab.shortStamp,
                            palette = palette,
                            selected = activeTab == tab,
                            testTagId = tab.testTagId,
                            accessibilityText = "Open ${tab.title}",
                            onClick = { onSelectTab(tab) },
                            modifier = Modifier.weight(1f)
                        )
                    }
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    for (tab in listOf(SwipeArcadeTab.INBOX_TRIAGE, SwipeArcadeTab.FAMOUS_CATALOG)) {
                        SwipeArcadeStampButton(
                            label = tab.shortStamp,
                            palette = palette,
                            selected = activeTab == tab,
                            testTagId = tab.testTagId,
                            accessibilityText = "Open ${tab.title}",
                            onClick = { onSelectTab(tab) },
                            modifier = Modifier.weight(1f)
                        )
                    }
                }
            }
        }
    }
}

// MARK: - 11. Playable Tab 1: Fox Lane Dodge (3-Lane Swipe-to-Avoid Obstacle Runner)

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun FoxLaneDodgeFolioSection(
    state: FoxLaneDodgeState,
    palette: SwipeArcadePalette,
    isTwoColumnSpread: Boolean,
    isLargeFontScale: Boolean,
    onUpdate: (FoxLaneDodgeState) -> Unit
) {
    val trackCard: @Composable () -> Unit = {
        KaleidoFolioPlateCard(tokens = palette.tokens) {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text(
                        text = "FOX LANE DODGE · 3-LANE HOROLOGICAL TRACK",
                        style = ArcadeMonoStyle,
                        fontWeight = FontWeight.Bold,
                        fontSize = 11.sp,
                        color = palette.tokens.accentInkColor,
                        modifier = Modifier
                            .weight(1f)
                            .semantics { heading() }
                    )
                    Text(
                        text = "SCORE ${state.score} · BEST ${state.bestScore} · ${state.formattedCombo}",
                        style = ArcadeMonoStyle,
                        fontWeight = FontWeight.Bold,
                        fontSize = 11.sp,
                        color = palette.tokens.verifiedInkColor,
                        maxLines = 1,
                        softWrap = false,
                        overflow = TextOverflow.Ellipsis
                    )
                }

                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    SwipeArcadeBadgeChip("SHIELDS ${state.shields}/3", palette, palette.tokens.verifiedInkColor)
                    SwipeArcadeBadgeChip("AVOIDED ${state.avoidedCount}", palette)
                    SwipeArcadeBadgeChip("SEALS ${state.sealsCollected}", palette)
                    SwipeArcadeBadgeChip("STANCE: ${state.stance.badgeLabel}", palette, palette.tokens.accentInkColor)
                }

                FoxLaneDodgeInteractiveCanvas(
                    state = state,
                    palette = palette,
                    onCardinalSwipe = { dir -> onUpdate(state.applySwipe(dir)) }
                )

                Text(
                    text = state.lastEventBanner,
                    style = ArcadeMonoStyle,
                    fontWeight = FontWeight.Bold,
                    fontSize = 11.sp,
                    color = if (state.isGameOver) palette.tokens.accentInkColor else palette.primaryInk
                )
            }
        }
    }

    val controlsCard: @Composable () -> Unit = {
        KaleidoFolioPlateCard(tokens = palette.tokens) {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(
                    text = "TACTILE LANE & STANCE KEYCAPS (OR SWIPE TRACK)",
                    style = ArcadeMonoStyle,
                    fontWeight = FontWeight.Bold,
                    fontSize = 11.sp,
                    color = palette.tokens.accentInkColor
                )
                Text(
                    text = "• Cinnabar LOW BARRIER: Swipe UP (Jump) or switch lanes.\n" +
                        "• Prussian/Gold HIGH ARCH: Swipe DOWN (Duck) or switch lanes.\n" +
                        "• Carbon/Silver FULL PILLAR: Swipe LEFT or RIGHT.\n" +
                        "• Verdigris/Celadon WAX SEAL: Run through for +50 × combo!",
                    fontFamily = FontFamily.Serif,
                    fontSize = 12.sp,
                    color = palette.secondaryInk
                )

                if (isLargeFontScale) {
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        SwipeArcadeStampButton(
                            label = "◄ SWIPE LEFT",
                            palette = palette,
                            testTagId = SwipeArcadeConstants.TAG_FOX_DODGE_LEFT_BTN,
                            accessibilityText = "Move Fox Runner left one lane and advance",
                            onClick = { onUpdate(state.swipeLeft()) },
                            modifier = Modifier.fillMaxWidth()
                        )
                        SwipeArcadeStampButton(
                            label = "● STAY IN LANE",
                            palette = palette,
                            testTagId = SwipeArcadeConstants.TAG_FOX_DODGE_STAY_BTN,
                            accessibilityText = "Advance Fox Runner one beat in current lane",
                            onClick = { onUpdate(state.stay()) },
                            modifier = Modifier.fillMaxWidth()
                        )
                        SwipeArcadeStampButton(
                            label = "SWIPE RIGHT ►",
                            palette = palette,
                            testTagId = SwipeArcadeConstants.TAG_FOX_DODGE_RIGHT_BTN,
                            accessibilityText = "Move Fox Runner right one lane and advance",
                            onClick = { onUpdate(state.swipeRight()) },
                            modifier = Modifier.fillMaxWidth()
                        )
                        SwipeArcadeStampButton(
                            label = "▲ JUMP BARRIER",
                            palette = palette,
                            testTagId = SwipeArcadeConstants.TAG_FOX_DODGE_JUMP_BTN,
                            accessibilityText = "Jump over low cinnabar barrier",
                            onClick = { onUpdate(state.jump()) },
                            modifier = Modifier.fillMaxWidth()
                        )
                        SwipeArcadeStampButton(
                            label = "▼ DUCK ARCH",
                            palette = palette,
                            testTagId = SwipeArcadeConstants.TAG_FOX_DODGE_DUCK_BTN,
                            accessibilityText = "Duck under high arch",
                            onClick = { onUpdate(state.duck()) },
                            modifier = Modifier.fillMaxWidth()
                        )
                        SwipeArcadeStampButton(
                            label = "↺ RESET TRACK",
                            palette = palette,
                            testTagId = SwipeArcadeConstants.TAG_FOX_DODGE_RESET_BTN,
                            accessibilityText = "Deterministically reset Fox Lane Dodge track",
                            onClick = { onUpdate(state.reset()) },
                            modifier = Modifier.fillMaxWidth()
                        )
                    }
                } else {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        SwipeArcadeStampButton(
                            label = "◄ LEFT",
                            palette = palette,
                            testTagId = SwipeArcadeConstants.TAG_FOX_DODGE_LEFT_BTN,
                            accessibilityText = "Move Fox Runner left one lane and advance",
                            onClick = { onUpdate(state.swipeLeft()) },
                            modifier = Modifier.weight(1f)
                        )
                        SwipeArcadeStampButton(
                            label = "● STAY",
                            palette = palette,
                            testTagId = SwipeArcadeConstants.TAG_FOX_DODGE_STAY_BTN,
                            accessibilityText = "Advance Fox Runner one beat in current lane",
                            onClick = { onUpdate(state.stay()) },
                            modifier = Modifier.weight(1f)
                        )
                        SwipeArcadeStampButton(
                            label = "RIGHT ►",
                            palette = palette,
                            testTagId = SwipeArcadeConstants.TAG_FOX_DODGE_RIGHT_BTN,
                            accessibilityText = "Move Fox Runner right one lane and advance",
                            onClick = { onUpdate(state.swipeRight()) },
                            modifier = Modifier.weight(1f)
                        )
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        SwipeArcadeStampButton(
                            label = "▲ JUMP",
                            palette = palette,
                            testTagId = SwipeArcadeConstants.TAG_FOX_DODGE_JUMP_BTN,
                            accessibilityText = "Jump over low cinnabar barrier",
                            onClick = { onUpdate(state.jump()) },
                            modifier = Modifier.weight(1f)
                        )
                        SwipeArcadeStampButton(
                            label = "▼ DUCK",
                            palette = palette,
                            testTagId = SwipeArcadeConstants.TAG_FOX_DODGE_DUCK_BTN,
                            accessibilityText = "Duck under high arch",
                            onClick = { onUpdate(state.duck()) },
                            modifier = Modifier.weight(1f)
                        )
                        SwipeArcadeStampButton(
                            label = "↺ RESET",
                            palette = palette,
                            testTagId = SwipeArcadeConstants.TAG_FOX_DODGE_RESET_BTN,
                            accessibilityText = "Deterministically reset Fox Lane Dodge track",
                            onClick = { onUpdate(state.reset()) },
                            modifier = Modifier.weight(1f)
                        )
                    }
                }
            }
        }
    }

    if (isTwoColumnSpread) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(14.dp),
            verticalAlignment = Alignment.Top
        ) {
            Box(modifier = Modifier.weight(1.1f)) { trackCard() }
            Box(modifier = Modifier.weight(0.9f)) { controlsCard() }
        }
    } else {
        trackCard()
        controlsCard()
    }
}

@Composable
private fun FoxLaneDodgeInteractiveCanvas(
    state: FoxLaneDodgeState,
    palette: SwipeArcadePalette,
    onCardinalSwipe: (SwipeCardinalDirection) -> Unit
) {
    var dragAccum by remember { mutableStateOf(Offset.Zero) }

    Canvas(
        modifier = Modifier
            .fillMaxWidth()
            .height(276.dp)
            .background(palette.bgWell, RectangleShape)
            .border(BorderStroke(1.dp, palette.frameBorder), RectangleShape)
            .pointerInput(state.tick, state.lane, state.isGameOver) {
                detectDragGestures(
                    onDragStart = { dragAccum = Offset.Zero },
                    onDrag = { change, dragAmount ->
                        change.consume()
                        dragAccum += dragAmount
                    },
                    onDragEnd = {
                        SwipeVectorClassifier.classify(dragAccum.x, dragAccum.y)?.let(onCardinalSwipe)
                        dragAccum = Offset.Zero
                    },
                    onDragCancel = { dragAccum = Offset.Zero }
                )
            }
            .testTag(SwipeArcadeConstants.TAG_FOX_DODGE_CANVAS)
            .semantics {
                contentDescription =
                    "Fox Lane Dodge 3-lane track. Active lane ${state.lane + 1}, stance ${state.stance.badgeLabel}, score ${state.score}, combo ${state.formattedCombo}, shields ${state.shields}"
            }
    ) {
        val w = size.width
        val h = size.height
        val laneW = w / FoxLaneDodgeState.LANE_COUNT.toFloat()
        val rowH = h / FoxLaneDodgeState.TRACK_ROWS.toFloat()
        val stroke1 = 1.dp.toPx()
        val stroke2 = 2.dp.toPx()

        // Active lane vertical highlight ribbon
        drawRect(
            color = palette.bgPlate,
            topLeft = Offset(state.lane * laneW, 0f),
            size = Size(laneW, h)
        )

        // Vertical lane dividers & horological row registration ticks
        for (i in 1 until FoxLaneDodgeState.LANE_COUNT) {
            val x = i * laneW
            drawLine(palette.frameBorder, Offset(x, 0f), Offset(x, h), stroke1)
        }
        for (r in 1 until FoxLaneDodgeState.TRACK_ROWS) {
            val y = r * rowH
            val isRunnerHorizon = r == FoxLaneDodgeState.RUNNER_ROW
            drawLine(
                color = if (isRunnerHorizon) palette.brassOrCobaltAccent else palette.frameBorder.copy(alpha = 0.35f),
                start = Offset(0f, y),
                end = Offset(w, y),
                strokeWidth = if (isRunnerHorizon) stroke2 else stroke1
            )
            // Horological vernier ticks along left & right rails
            val tickLen = 6.dp.toPx()
            drawLine(palette.brassOrCobaltAccent, Offset(0f, y), Offset(tickLen, y), stroke1)
            drawLine(palette.brassOrCobaltAccent, Offset(w - tickLen, y), Offset(w, y), stroke1)
        }

        // Obstacles & collectible wax seals
        for (entity in state.entities) {
            if (entity.row !in 0 until FoxLaneDodgeState.TRACK_ROWS) continue
            val cellLeft = entity.lane * laneW + 8.dp.toPx()
            val cellTop = entity.row * rowH + 6.dp.toPx()
            val cellW = (laneW - 16.dp.toPx()).coerceAtLeast(12f)
            val cellH = (rowH - 12.dp.toPx()).coerceAtLeast(12f)

            when (entity.kind) {
                FoxTrackEntityKind.LOW_BARRIER -> {
                    // Cinnabar lower barrier block (cleared by Jump)
                    val bh = cellH * 0.56f
                    val by = cellTop + (cellH - bh)
                    drawRect(palette.shadowInk, Offset(cellLeft + stroke2, by + stroke2), Size(cellW, bh))
                    drawRect(palette.cinnabarOrEmber, Offset(cellLeft, by), Size(cellW, bh))
                    drawRect(palette.frameBorder, Offset(cellLeft, by), Size(cellW, bh), style = Stroke(stroke1))
                }

                FoxTrackEntityKind.HIGH_ARCH -> {
                    // Prussian / Horological Gold overhead lintel arch with twin pillars (cleared by Duck)
                    val lintelH = cellH * 0.46f
                    val legW = 5.dp.toPx()
                    drawRect(palette.shadowInk, Offset(cellLeft + stroke2, cellTop + stroke2), Size(cellW, lintelH))
                    drawRect(palette.prussianOrGold, Offset(cellLeft, cellTop), Size(cellW, lintelH))
                    drawRect(palette.prussianOrGold, Offset(cellLeft, cellTop), Size(legW, cellH))
                    drawRect(palette.prussianOrGold, Offset(cellLeft + cellW - legW, cellTop), Size(legW, cellH))
                    drawRect(palette.frameBorder, Offset(cellLeft, cellTop), Size(cellW, lintelH), style = Stroke(stroke1))
                }

                FoxTrackEntityKind.FULL_PILLAR -> {
                    // Full-height carbon/silverpoint monolith with crossed X brace (must change lanes)
                    drawRect(palette.shadowInk, Offset(cellLeft + stroke2, cellTop + stroke2), Size(cellW, cellH))
                    drawRect(palette.primaryInk, Offset(cellLeft, cellTop), Size(cellW, cellH))
                    drawLine(
                        palette.bgPlate,
                        Offset(cellLeft + 4f, cellTop + 4f),
                        Offset(cellLeft + cellW - 4f, cellTop + cellH - 4f),
                        stroke1
                    )
                    drawLine(
                        palette.bgPlate,
                        Offset(cellLeft + cellW - 4f, cellTop + 4f),
                        Offset(cellLeft + 4f, cellTop + cellH - 4f),
                        stroke1
                    )
                }

                FoxTrackEntityKind.WAX_SEAL_BONUS -> {
                    // Sharp octagonal Verdigris / Celadon wax seal bonus
                    val side = min(cellW, cellH) * 0.86f
                    val ox = cellLeft + (cellW - side) * 0.5f
                    val oy = cellTop + (cellH - side) * 0.5f
                    val oct = Path().apply {
                        KaleidoOctagonalCrestGeometry.octagonVertices(0.46).forEachIndexed { idx, pt ->
                            val px = ox + (pt.x * side).toFloat()
                            val py = oy + (pt.y * side).toFloat()
                            if (idx == 0) moveTo(px, py) else lineTo(px, py)
                        }
                        close()
                    }
                    drawPath(oct, color = palette.verdigrisOrCeladon)
                    drawPath(oct, color = palette.frameBorder, style = Stroke(stroke1))
                }
            }
        }

        // Sharp geometric Fox Runner Crest in active lane at RUNNER_ROW
        val runnerSide = min(laneW * 0.66f, rowH * 0.84f)
        val stanceScaleY = when (state.stance) {
            FoxRunnerStance.RUN -> 1.0f
            FoxRunnerStance.JUMP -> 1.08f
            FoxRunnerStance.DUCK -> 0.68f
        }
        val stanceLiftY = when (state.stance) {
            FoxRunnerStance.JUMP -> -6.dp.toPx()
            FoxRunnerStance.DUCK -> 5.dp.toPx()
            FoxRunnerStance.RUN -> 0f
        }
        val rx = state.lane * laneW + (laneW - runnerSide) * 0.5f
        val ry = FoxLaneDodgeState.RUNNER_ROW * rowH + (rowH - runnerSide) * 0.5f + stanceLiftY

        val runnerOct = Path().apply {
            KaleidoOctagonalCrestGeometry.octagonVertices(0.46).forEachIndexed { idx, pt ->
                val px = rx + (pt.x * runnerSide).toFloat()
                val py = ry + (((pt.y - 0.5) * stanceScaleY + 0.5) * runnerSide).toFloat()
                if (idx == 0) moveTo(px, py) else lineTo(px, py)
            }
            close()
        }
        drawPath(runnerOct, color = palette.cinnabarOrEmber)
        drawPath(runnerOct, color = palette.frameBorder, style = Stroke(stroke2))

        val foxHead = Path().apply {
            KaleidoOctagonalCrestGeometry.foxReliefPolygon.forEachIndexed { idx, pt ->
                val px = rx + (pt.x * runnerSide).toFloat()
                val py = ry + (((pt.y - 0.5) * stanceScaleY + 0.5) * runnerSide).toFloat()
                if (idx == 0) moveTo(px, py) else lineTo(px, py)
            }
            close()
        }
        drawPath(foxHead, color = palette.tokens.foxSealReliefColor)
    }
}

// MARK: - 12. Playable Tab 2: Vellum 2048 Press (`4x4` Sharp Engraved Grid + 1-Tap Undo)

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Vellum2048FolioSection(
    state: Vellum2048State,
    palette: SwipeArcadePalette,
    isTwoColumnSpread: Boolean,
    isLargeFontScale: Boolean,
    onUpdate: (Vellum2048State) -> Unit
) {
    val boardCard: @Composable () -> Unit = {
        KaleidoFolioPlateCard(tokens = palette.tokens) {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text(
                        text = "VELLUM 2048 PRESS · 4×4 LETTERPRESS GRID",
                        style = ArcadeMonoStyle,
                        fontWeight = FontWeight.Bold,
                        fontSize = 11.sp,
                        color = palette.tokens.accentInkColor,
                        modifier = Modifier
                            .weight(1f)
                            .semantics { heading() }
                    )
                    Text(
                        text = "SCORE ${state.score} · BEST ${state.bestScore}",
                        style = ArcadeMonoStyle,
                        fontWeight = FontWeight.Bold,
                        fontSize = 11.sp,
                        color = palette.tokens.verifiedInkColor,
                        maxLines = 1,
                        softWrap = false,
                        overflow = TextOverflow.Ellipsis
                    )
                }

                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    SwipeArcadeBadgeChip("PEAK ${state.highestTile}", palette, palette.tokens.accentInkColor)
                    SwipeArcadeBadgeChip("MOVES ${state.moveCount}", palette)
                    SwipeArcadeBadgeChip("UNDOS ${state.undoCount}", palette)
                    SwipeArcadeBadgeChip("WCAG AAA >= 7.0:1", palette, palette.tokens.verifiedInkColor)
                }

                Vellum2048InteractiveBoard(
                    state = state,
                    palette = palette,
                    onCardinalSwipe = { dir -> onUpdate(state.applyCardinalSwipe(dir)) }
                )

                Text(
                    text = state.statusStamp,
                    style = ArcadeMonoStyle,
                    fontWeight = FontWeight.Bold,
                    fontSize = 11.sp,
                    color = palette.primaryInk
                )
            }
        }
    }

    val controlsCard: @Composable () -> Unit = {
        KaleidoFolioPlateCard(tokens = palette.tokens) {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(
                    text = "4-WAY PRESS VECTORS & 1-TAP SNAPSHOT UNDO",
                    style = ArcadeMonoStyle,
                    fontWeight = FontWeight.Bold,
                    fontSize = 11.sp,
                    color = palette.tokens.accentInkColor
                )
                Text(
                    text = "Swipe directly across the 4×4 vellum press or stamp the directional keycaps below. Every valid merge snapshots the board for instant 1-tap Undo.",
                    fontFamily = FontFamily.Serif,
                    fontSize = 12.sp,
                    color = palette.secondaryInk
                )

                if (isLargeFontScale) {
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        SwipeArcadeStampButton(
                            label = "▲ MERGE UP",
                            palette = palette,
                            testTagId = SwipeArcadeConstants.TAG_VELLUM_2048_UP_BTN,
                            accessibilityText = "Swipe 2048 board up",
                            onClick = { onUpdate(state.swipe(SwipeDirection2048.UP)) },
                            modifier = Modifier.fillMaxWidth()
                        )
                        SwipeArcadeStampButton(
                            label = "◄ MERGE LEFT",
                            palette = palette,
                            testTagId = SwipeArcadeConstants.TAG_VELLUM_2048_LEFT_BTN,
                            accessibilityText = "Swipe 2048 board left",
                            onClick = { onUpdate(state.swipe(SwipeDirection2048.LEFT)) },
                            modifier = Modifier.fillMaxWidth()
                        )
                        SwipeArcadeStampButton(
                            label = "▼ MERGE DOWN",
                            palette = palette,
                            testTagId = SwipeArcadeConstants.TAG_VELLUM_2048_DOWN_BTN,
                            accessibilityText = "Swipe 2048 board down",
                            onClick = { onUpdate(state.swipe(SwipeDirection2048.DOWN)) },
                            modifier = Modifier.fillMaxWidth()
                        )
                        SwipeArcadeStampButton(
                            label = "MERGE RIGHT ►",
                            palette = palette,
                            testTagId = SwipeArcadeConstants.TAG_VELLUM_2048_RIGHT_BTN,
                            accessibilityText = "Swipe 2048 board right",
                            onClick = { onUpdate(state.swipe(SwipeDirection2048.RIGHT)) },
                            modifier = Modifier.fillMaxWidth()
                        )
                        SwipeArcadeStampButton(
                            label = "↺ 1-TAP UNDO (${state.undoStack.size})",
                            palette = palette,
                            testTagId = SwipeArcadeConstants.TAG_VELLUM_2048_UNDO_BTN,
                            accessibilityText = "Undo last 2048 move",
                            onClick = { onUpdate(state.undo()) },
                            modifier = Modifier.fillMaxWidth(),
                            leadingIcon = { tint ->
                                Icon(Icons.Default.Refresh, contentDescription = null, tint = tint, modifier = Modifier.size(16.dp))
                            }
                        )
                    }
                } else {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        SwipeArcadeStampButton(
                            label = "▲ UP",
                            palette = palette,
                            testTagId = SwipeArcadeConstants.TAG_VELLUM_2048_UP_BTN,
                            accessibilityText = "Swipe 2048 board up",
                            onClick = { onUpdate(state.swipe(SwipeDirection2048.UP)) },
                            modifier = Modifier.weight(1f)
                        )
                        SwipeArcadeStampButton(
                            label = "↺ UNDO (${state.undoStack.size})",
                            palette = palette,
                            testTagId = SwipeArcadeConstants.TAG_VELLUM_2048_UNDO_BTN,
                            accessibilityText = "Undo last 2048 move",
                            onClick = { onUpdate(state.undo()) },
                            modifier = Modifier.weight(1f),
                            leadingIcon = { tint ->
                                Icon(Icons.Default.Refresh, contentDescription = null, tint = tint, modifier = Modifier.size(15.dp))
                            }
                        )
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        SwipeArcadeStampButton(
                            label = "◄ LEFT",
                            palette = palette,
                            testTagId = SwipeArcadeConstants.TAG_VELLUM_2048_LEFT_BTN,
                            accessibilityText = "Swipe 2048 board left",
                            onClick = { onUpdate(state.swipe(SwipeDirection2048.LEFT)) },
                            modifier = Modifier.weight(1f)
                        )
                        SwipeArcadeStampButton(
                            label = "▼ DOWN",
                            palette = palette,
                            testTagId = SwipeArcadeConstants.TAG_VELLUM_2048_DOWN_BTN,
                            accessibilityText = "Swipe 2048 board down",
                            onClick = { onUpdate(state.swipe(SwipeDirection2048.DOWN)) },
                            modifier = Modifier.weight(1f)
                        )
                        SwipeArcadeStampButton(
                            label = "RIGHT ►",
                            palette = palette,
                            testTagId = SwipeArcadeConstants.TAG_VELLUM_2048_RIGHT_BTN,
                            accessibilityText = "Swipe 2048 board right",
                            onClick = { onUpdate(state.swipe(SwipeDirection2048.RIGHT)) },
                            modifier = Modifier.weight(1f)
                        )
                    }
                }
            }
        }
    }

    if (isTwoColumnSpread) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(14.dp),
            verticalAlignment = Alignment.Top
        ) {
            Box(modifier = Modifier.weight(1.05f)) { boardCard() }
            Box(modifier = Modifier.weight(0.95f)) { controlsCard() }
        }
    } else {
        boardCard()
        controlsCard()
    }
}

@Composable
private fun Vellum2048InteractiveBoard(
    state: Vellum2048State,
    palette: SwipeArcadePalette,
    onCardinalSwipe: (SwipeCardinalDirection) -> Unit
) {
    var dragAccum by remember { mutableStateOf(Offset.Zero) }
    val tileShape = RoundedCornerShape(palette.stampCornerRadiusDp.dp)

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(palette.bgWell, RectangleShape)
            .border(BorderStroke(1.dp, palette.frameBorder), RectangleShape)
            .pointerInput(state.grid, state.moveCount) {
                detectDragGestures(
                    onDragStart = { dragAccum = Offset.Zero },
                    onDrag = { change, dragAmount ->
                        change.consume()
                        dragAccum += dragAmount
                    },
                    onDragEnd = {
                        SwipeVectorClassifier.classify(dragAccum.x, dragAccum.y)?.let(onCardinalSwipe)
                        dragAccum = Offset.Zero
                    },
                    onDragCancel = { dragAccum = Offset.Zero }
                )
            }
            .padding(8.dp)
            .testTag(SwipeArcadeConstants.TAG_VELLUM_2048_BOARD)
            .semantics {
                contentDescription =
                    "Vellum 2048 4 by 4 press board. Highest tile ${state.highestTile}, score ${state.score}"
            },
        verticalArrangement = Arrangement.spacedBy(8.dp)
    ) {
        for (row in 0 until Vellum2048State.BOARD_SIDE) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                for (col in 0 until Vellum2048State.BOARD_SIDE) {
                    val value = state.tileAt(row, col)
                    val pigment = palette.tilePigment(value)
                    val borderW = if (value >= 64) 2.dp else 1.dp
                    Box(
                        modifier = Modifier
                            .weight(1f)
                            .aspectRatio(1f)
                            .let { base ->
                                if (value > 0) {
                                    base
                                        .padding(end = 1.dp, bottom = 1.dp)
                                        .arcadeHardOffsetShadow(palette.shadowInk, offsetDp = 1.dp)
                                } else {
                                    base
                                }
                            }
                            .clip(tileShape)
                            .background(pigment.fillColor, tileShape)
                            .border(BorderStroke(borderW, pigment.borderColor), tileShape),
                        contentAlignment = Alignment.Center
                    ) {
                        if (value > 0) {
                            Text(
                                text = value.toString(),
                                style = ArcadeMonoStyle,
                                fontWeight = FontWeight.Bold,
                                fontSize = when {
                                    value >= 1024 -> 14.sp
                                    value >= 128 -> 16.sp
                                    else -> 19.sp
                                },
                                color = pigment.foregroundColor
                            )
                        }
                    }
                }
            }
        }
    }
}

// MARK: - 13. Playable Tab 3: Inbox Zero 4-Way Swipe Triage & Local `Qwen3.5-0.8B` Draft

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun InboxZeroTriageFolioSection(
    state: InboxSwipeTriageState,
    palette: SwipeArcadePalette,
    isTwoColumnSpread: Boolean,
    isLargeFontScale: Boolean,
    onUpdate: (InboxSwipeTriageState) -> Unit
) {
    var dragAccum by remember { mutableStateOf(Offset.Zero) }

    val activeDossierPlate: @Composable () -> Unit = {
        KaleidoFolioPlateCard(
            tokens = palette.tokens,
            modifier = Modifier
                .pointerInput(state.activeIndex, state.activeDraftForCardId) {
                    detectDragGestures(
                        onDragStart = { dragAccum = Offset.Zero },
                        onDrag = { change, dragAmount ->
                            change.consume()
                            dragAccum += dragAmount
                        },
                        onDragEnd = {
                            SwipeVectorClassifier.classify(dragAccum.x, dragAccum.y)?.let { dir ->
                                onUpdate(state.applyCardinalSwipe(dir))
                            }
                            dragAccum = Offset.Zero
                        },
                        onDragCancel = { dragAccum = Offset.Zero }
                    )
                }
                .testTag(SwipeArcadeConstants.TAG_TRIAGE_ACTIVE_CARD)
        ) {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text(
                        text = "INBOX ZERO 4-WAY SWIPE TRIAGE & FSRS DECK",
                        style = ArcadeMonoStyle,
                        fontWeight = FontWeight.Bold,
                        fontSize = 11.sp,
                        color = palette.tokens.accentInkColor,
                        modifier = Modifier
                            .weight(1f)
                            .semantics { heading() }
                    )
                    Text(
                        text = "QUEUE ${state.remainingCount}/${state.deck.size} · 0 B EGRESS",
                        style = ArcadeMonoStyle,
                        fontWeight = FontWeight.Bold,
                        fontSize = 11.sp,
                        color = palette.tokens.verifiedInkColor,
                        maxLines = 1,
                        softWrap = false,
                        overflow = TextOverflow.Ellipsis
                    )
                }

                val card = state.activeCard
                if (card != null) {
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        SwipeArcadeBadgeChip(card.fsrsOrPriorityBadge, palette, palette.tokens.accentInkColor)
                        SwipeArcadeBadgeChip("DONE ${state.doneCount} · SNOOZED ${state.snoozedCount}", palette)
                    }

                    Text(
                        text = card.senderOrSource,
                        style = ArcadeMonoStyle,
                        fontWeight = FontWeight.Bold,
                        fontSize = 11.sp,
                        color = palette.secondaryInk
                    )

                    Text(
                        text = card.subjectTitle,
                        fontFamily = FontFamily.Serif,
                        fontWeight = FontWeight.Bold,
                        fontSize = 17.sp,
                        color = palette.primaryInk
                    )

                    Text(
                        text = card.summaryBody,
                        fontFamily = FontFamily.Serif,
                        fontSize = 13.sp,
                        color = palette.secondaryInk
                    )

                    // Shipped Local Model-Mix Pipeline Seal on every active dossier card
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(palette.bgWell, RectangleShape)
                            .border(BorderStroke(1.dp, palette.frameBorder), RectangleShape)
                            .padding(10.dp),
                        verticalArrangement = Arrangement.spacedBy(4.dp)
                    ) {
                        Text(
                            text = "LOCAL MODEL-MIX PIPELINE (0 B EGRESS)",
                            style = ArcadeMonoStyle,
                            fontWeight = FontWeight.Bold,
                            fontSize = 10.sp,
                            color = palette.tokens.verifiedInkColor
                        )
                        Text(
                            text = card.modelPipelineBadge,
                            style = ArcadeMonoStyle,
                            fontSize = 11.sp,
                            color = palette.primaryInk
                        )
                    }

                    val draftPreview = state.activeLocalDraftPreview
                    if (draftPreview != null) {
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .background(palette.bgWell, RectangleShape)
                                .border(BorderStroke(2.dp, palette.verdigrisOrCeladon), RectangleShape)
                                .padding(10.dp),
                            verticalArrangement = Arrangement.spacedBy(4.dp)
                        ) {
                            Text(
                                text = "ON-CARD LOCAL QWEN3.5-0.8B DRAFT PREVIEW · 0 B EGRESS",
                                style = ArcadeMonoStyle,
                                fontWeight = FontWeight.Bold,
                                fontSize = 10.sp,
                                color = palette.tokens.verifiedInkColor
                            )
                            Text(
                                text = draftPreview,
                                fontFamily = FontFamily.Serif,
                                fontSize = 13.sp,
                                color = palette.primaryInk
                            )
                        }
                    }
                } else {
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(palette.bgWell, RectangleShape)
                            .border(BorderStroke(2.dp, palette.verdigrisOrCeladon), RectangleShape)
                            .padding(14.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        Text(
                            text = "INBOX ZERO SEAL · ALL DOSSIERS DISPOSED",
                            style = ArcadeMonoStyle,
                            fontWeight = FontWeight.Bold,
                            fontSize = 12.sp,
                            color = palette.tokens.verifiedInkColor
                        )
                        Text(
                            text = "Done ${state.doneCount} · Snoozed ${state.snoozedCount} · Pinned ${state.pinnedCount} · Local Qwen3.5 Drafts ${state.draftGeneratedCount} · 0 B Cloud Egress.",
                            fontFamily = FontFamily.Serif,
                            fontSize = 13.sp,
                            color = palette.primaryInk
                        )
                    }
                }

                Text(
                    text = state.statusBanner,
                    style = ArcadeMonoStyle,
                    fontWeight = FontWeight.Bold,
                    fontSize = 11.sp,
                    color = palette.primaryInk
                )
            }
        }
    }

    val controlsPlate: @Composable () -> Unit = {
        KaleidoFolioPlateCard(tokens = palette.tokens) {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(
                    text = "4-WAY DISPOSITION STAMPS (OR SWIPE DOSSIER CARD)",
                    style = ArcadeMonoStyle,
                    fontWeight = FontWeight.Bold,
                    fontSize = 11.sp,
                    color = palette.tokens.accentInkColor
                )

                if (isLargeFontScale) {
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        SwipeArcadeStampButton(
                            label = "STAMP DONE ►",
                            palette = palette,
                            testTagId = SwipeArcadeConstants.TAG_TRIAGE_SWIPE_DONE_BTN,
                            accessibilityText = "Swipe right to stamp active dossier Done",
                            onClick = { onUpdate(state.stampDone()) },
                            modifier = Modifier.fillMaxWidth(),
                            leadingIcon = { tint ->
                                Icon(Icons.Default.Verified, contentDescription = null, tint = tint, modifier = Modifier.size(16.dp))
                            }
                        )
                        SwipeArcadeStampButton(
                            label = "◄ SMART SNOOZE",
                            palette = palette,
                            testTagId = SwipeArcadeConstants.TAG_TRIAGE_SWIPE_SNOOZE_BTN,
                            accessibilityText = "Swipe left to snooze dossier to smart anchor",
                            onClick = { onUpdate(state.smartSnooze()) },
                            modifier = Modifier.fillMaxWidth()
                        )
                        SwipeArcadeStampButton(
                            label = "▲ QWEN3.5-0.8B DRAFT",
                            palette = palette,
                            testTagId = SwipeArcadeConstants.TAG_TRIAGE_SWIPE_AI_DRAFT_BTN,
                            accessibilityText = "Swipe up to synthesize instant local Qwen3.5-0.8B draft with 0 bytes egress",
                            onClick = { onUpdate(state.generateLocalAiDraft()) },
                            modifier = Modifier.fillMaxWidth(),
                            leadingIcon = { tint ->
                                Icon(Icons.Default.AutoAwesome, contentDescription = null, tint = tint, modifier = Modifier.size(16.dp))
                            }
                        )
                        SwipeArcadeStampButton(
                            label = "↺ UNDO TRIAGE",
                            palette = palette,
                            testTagId = SwipeArcadeConstants.TAG_TRIAGE_SWIPE_UNDO_BTN,
                            accessibilityText = "Undo last inbox triage disposition",
                            onClick = { onUpdate(state.undo()) },
                            modifier = Modifier.fillMaxWidth(),
                            leadingIcon = { tint ->
                                Icon(Icons.Default.Refresh, contentDescription = null, tint = tint, modifier = Modifier.size(16.dp))
                            }
                        )
                    }
                } else {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        SwipeArcadeStampButton(
                            label = "◄ SNOOZE",
                            palette = palette,
                            testTagId = SwipeArcadeConstants.TAG_TRIAGE_SWIPE_SNOOZE_BTN,
                            accessibilityText = "Swipe left to snooze dossier to smart anchor",
                            onClick = { onUpdate(state.smartSnooze()) },
                            modifier = Modifier.weight(1f)
                        )
                        SwipeArcadeStampButton(
                            label = "DONE ►",
                            palette = palette,
                            testTagId = SwipeArcadeConstants.TAG_TRIAGE_SWIPE_DONE_BTN,
                            accessibilityText = "Swipe right to stamp active dossier Done",
                            onClick = { onUpdate(state.stampDone()) },
                            modifier = Modifier.weight(1f),
                            leadingIcon = { tint ->
                                Icon(Icons.Default.Verified, contentDescription = null, tint = tint, modifier = Modifier.size(15.dp))
                            }
                        )
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        SwipeArcadeStampButton(
                            label = "▲ AI DRAFT",
                            palette = palette,
                            testTagId = SwipeArcadeConstants.TAG_TRIAGE_SWIPE_AI_DRAFT_BTN,
                            accessibilityText = "Swipe up to synthesize instant local Qwen3.5-0.8B draft with 0 bytes egress",
                            onClick = { onUpdate(state.generateLocalAiDraft()) },
                            modifier = Modifier.weight(1f),
                            leadingIcon = { tint ->
                                Icon(Icons.Default.AutoAwesome, contentDescription = null, tint = tint, modifier = Modifier.size(15.dp))
                            }
                        )
                        SwipeArcadeStampButton(
                            label = "↺ UNDO",
                            palette = palette,
                            testTagId = SwipeArcadeConstants.TAG_TRIAGE_SWIPE_UNDO_BTN,
                            accessibilityText = "Undo last inbox triage disposition",
                            onClick = { onUpdate(state.undo()) },
                            modifier = Modifier.weight(1f),
                            leadingIcon = { tint ->
                                Icon(Icons.Default.Refresh, contentDescription = null, tint = tint, modifier = Modifier.size(15.dp))
                            }
                        )
                    }
                }
            }
        }
    }

    if (isTwoColumnSpread) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(14.dp),
            verticalAlignment = Alignment.Top
        ) {
            Box(modifier = Modifier.weight(1.15f)) { activeDossierPlate() }
            Box(modifier = Modifier.weight(0.85f)) { controlsPlate() }
        }
    } else {
        activeDossierPlate()
        controlsPlate()
    }
}

// MARK: - 14. 8-App Sovereign Catalog & Shipped Local Model-Mix Verification Card

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Famous8AppCatalogFolioCard(
    palette: SwipeArcadePalette,
    isTwoColumnSpread: Boolean,
    onLaunchPlayableTab: (SwipeArcadeTab) -> Unit
) {
    KaleidoFolioPlateCard(
        tokens = palette.tokens,
        modifier = Modifier.testTag(SwipeArcadeConstants.TAG_8APP_CATALOG_CARD)
    ) {
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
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
                        imageVector = Icons.Default.GridView,
                        contentDescription = null,
                        tint = palette.tokens.accentInkColor,
                        modifier = Modifier.size(16.dp)
                    )
                    Text(
                        text = "8-APP SOVEREIGN ARCADE & PRODUCTIVITY CATALOG",
                        style = ArcadeMonoStyle,
                        fontWeight = FontWeight.Bold,
                        fontSize = 11.sp,
                        color = palette.tokens.accentInkColor,
                        modifier = Modifier.semantics { heading() }
                    )
                }
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp)
                ) {
                    Icon(
                        imageVector = Icons.Default.Shield,
                        contentDescription = null,
                        tint = palette.tokens.verifiedInkColor,
                        modifier = Modifier.size(15.dp)
                    )
                    Text(
                        text = FamousSwipeCatalog.SOVEREIGN_SEAL,
                        style = ArcadeMonoStyle,
                        fontWeight = FontWeight.Bold,
                        fontSize = 10.sp,
                        color = palette.tokens.verifiedInkColor
                    )
                }
            }

            // Responsive 2-column Tablet Folio Spread (>= 600dp) vs 1-column Phone Stack
            val apps = FamousSwipeCatalog.apps
            if (isTwoColumnSpread) {
                for (pair in apps.chunked(2)) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                        verticalAlignment = Alignment.Top
                    ) {
                        for (spec in pair) {
                            FamousAppEntryBox(
                                spec = spec,
                                palette = palette,
                                onSelectTab = onLaunchPlayableTab,
                                modifier = Modifier.weight(1f)
                            )
                        }
                    }
                }
            } else {
                for (spec in apps) {
                    FamousAppEntryBox(
                        spec = spec,
                        palette = palette,
                        onSelectTab = onLaunchPlayableTab,
                        modifier = Modifier.fillMaxWidth()
                    )
                }
            }

            KaleidoDoubleHairlineRule(tokens = palette.tokens)

            Text(
                text = "VERIFIED LOCAL MODEL-MIX PIPELINE · LOOPBACK ONLY",
                style = ArcadeMonoStyle,
                fontWeight = FontWeight.Bold,
                fontSize = 11.sp,
                color = palette.tokens.accentInkColor
            )

            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                for (model in FamousSwipeCatalog.shippedModelMixLedger) {
                    SwipeArcadeBadgeChip(
                        text = "${model.modelName} (${model.footprintLabel})",
                        palette = palette,
                        highlightColor = palette.primaryInk
                    )
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun FamousAppEntryBox(
    spec: FamousSwipeAppSpec,
    palette: SwipeArcadePalette,
    onSelectTab: (SwipeArcadeTab) -> Unit,
    modifier: Modifier = Modifier
) {
    val interactive = spec.interactiveTab
    Column(
        modifier = modifier
            .background(palette.bgWell, RectangleShape)
            .border(BorderStroke(1.dp, palette.frameBorder), RectangleShape)
            .let { base ->
                if (interactive != null) {
                    base.clickable(role = Role.Button) { onSelectTab(interactive) }
                } else {
                    base
                }
            }
            .padding(10.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp)
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically
        ) {
            Text(
                text = "${spec.ordinalPlate} · ${spec.domain.label}",
                style = ArcadeMonoStyle,
                fontWeight = FontWeight.Bold,
                fontSize = 10.sp,
                color = palette.tokens.accentInkColor,
                modifier = Modifier.weight(1f)
            )
            Text(
                text = if (interactive != null) "PLAYABLE LIVE ►" else "0 B EGRESS",
                style = ArcadeMonoStyle,
                fontWeight = FontWeight.Bold,
                fontSize = 10.sp,
                color = palette.tokens.verifiedInkColor,
                maxLines = 1,
                softWrap = false,
                overflow = TextOverflow.Ellipsis
            )
        }
        Text(
            text = spec.title,
            fontFamily = FontFamily.Serif,
            fontWeight = FontWeight.Bold,
            fontSize = 14.sp,
            color = palette.primaryInk
        )
        Text(
            text = "Gesture: ${spec.primaryGestureSignature}",
            style = ArcadeMonoStyle,
            fontSize = 10.sp,
            color = palette.secondaryInk
        )
        Text(
            text = "Models: ${spec.localModelMix}",
            style = ArcadeMonoStyle,
            fontSize = 10.sp,
            color = palette.tokens.verifiedInkColor
        )
        Text(
            text = spec.architecturalHighlight,
            fontFamily = FontFamily.Serif,
            fontSize = 12.sp,
            color = palette.secondaryInk
        )
    }
}
