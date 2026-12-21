package design.selfware.substrate.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.AccountTree
import androidx.compose.material.icons.filled.AutoAwesome
import androidx.compose.material.icons.filled.CenterFocusStrong
import androidx.compose.material.icons.filled.Description
import androidx.compose.material.icons.filled.Memory
import androidx.compose.material.icons.filled.MonitorHeart
import androidx.compose.material.icons.filled.Sensors
import androidx.compose.material.icons.filled.Shield
import androidx.compose.material.icons.filled.VerifiedUser
import androidx.compose.material.icons.filled.Work
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import design.selfware.substrate.bridge.LedgerSecurityStatus
import design.selfware.substrate.bridge.PrivacyLedger
import java.util.Locale

/**
 * Non-breaking zero-byte badge token (`"0\u00A0B"`).
 * Uses Unicode U+00A0 so Material 3 badges never split `"0"` and `"B"` onto two lines at `fontScale = 2.0f`.
 */
const val ZERO_BYTES_NBSP: String = "0\u00A0B"

/** Honest measured zero-byte badge label (`AGENTS.md` Rule 3). */
const val MEASURED_ZERO_BYTES_NBSP: String = "Measured 0\u00A0B"

/** Honest unmeasured zero-cloud-egress badge label (`AGENTS.md` Rule 3). */
const val UNMEASURED_ZERO_BYTES_CLOUD_NBSP: String = "0\u00A0B Cloud (Unmeasured)"

/** Compact honest unmeasured badge token for narrow multi-column cards (`AGENTS.md` Rule 3). */
const val UNMEASURED_EGRESS_BADGE_LABEL: String = "UNMEASURED"

/**
 * Lightweight privacy-ledger egress receipt snapshot for gating `"Measured 0 B"` `VERIFIED` badges
 * (`AGENTS.md` Rule 3).
 */
@Immutable
data class PrivacyLedgerSnapshot(
    val txAccountingBasis: String = "unmeasured",
    val cloudBytesSent: Long = -1L
) {
    val isMeasuredZeroCloudEgress: Boolean
        get() = txAccountingBasis.trim().equals("measured", ignoreCase = true) &&
            cloudBytesSent == 0L
}

/** Resolved honest label + status tier for zero-egress telemetry badges (`AGENTS.md` Rule 3). */
@Immutable
data class HonestZeroEgressBadgeSpec(
    val label: String,
    val level: HonestStatusLevel,
    val isMeasuredVerified: Boolean
)

/**
 * Fail-closed zero-egress badge resolver (`AGENTS.md` Rule 3).
 *
 * `HonestStatusLevel.VERIFIED` + `"Measured 0\u00A0B"` is returned STRICTLY when:
 * - [ledgerSnapshot] is present with `txAccountingBasis == "measured" && cloudBytesSent == 0L`, OR
 * - [privacyLedger] is present with `securityStatus == MEASURED`, `cloudBytesMeasured`,
 *   `!isFailClosedBlocked`, and `cloudBytesSent == 0L`, OR
 * - neither ledger object is provided and [hasMeasuredZeroEgressReceipt] is explicitly `true`.
 *
 * When unmeasured (default), returns [HonestStatusLevel.PARTIAL] with [unmeasuredLabel]
 * (`"0\u00A0B Cloud (Unmeasured)"` or `"UNMEASURED"`). Non-zero cloud bytes (`> 0L`) return
 * [HonestStatusLevel.BLOCKED].
 */
fun resolveHonestZeroEgressBadge(
    hasMeasuredZeroEgressReceipt: Boolean = false,
    ledgerSnapshot: PrivacyLedgerSnapshot? = null,
    privacyLedger: PrivacyLedger? = null,
    verifiedLabel: String = MEASURED_ZERO_BYTES_NBSP,
    unmeasuredLabel: String = UNMEASURED_ZERO_BYTES_CLOUD_NBSP
): HonestZeroEgressBadgeSpec {
    if (ledgerSnapshot != null) {
        return when {
            ledgerSnapshot.cloudBytesSent > 0L -> HonestZeroEgressBadgeSpec(
                label = "${formatNonBreakingBytes(ledgerSnapshot.cloudBytesSent)} Cloud",
                level = HonestStatusLevel.BLOCKED,
                isMeasuredVerified = false
            )
            ledgerSnapshot.isMeasuredZeroCloudEgress -> HonestZeroEgressBadgeSpec(
                label = verifiedLabel,
                level = HonestStatusLevel.VERIFIED,
                isMeasuredVerified = true
            )
            else -> HonestZeroEgressBadgeSpec(
                label = unmeasuredLabel,
                level = HonestStatusLevel.PARTIAL,
                isMeasuredVerified = false
            )
        }
    }
    if (privacyLedger != null) {
        return when {
            privacyLedger.cloudBytesSent > 0L -> HonestZeroEgressBadgeSpec(
                label = "${formatNonBreakingBytes(privacyLedger.cloudBytesSent)} Cloud",
                level = HonestStatusLevel.BLOCKED,
                isMeasuredVerified = false
            )
            privacyLedger.isTelemetrySchemaOrBridgeBlocked -> HonestZeroEgressBadgeSpec(
                label = "UNKNOWN / BLOCKED",
                level = HonestStatusLevel.BLOCKED,
                isMeasuredVerified = false
            )
            privacyLedger.airGapLocked && privacyLedger.isAuthoritativeMeasuredZeroCloud -> HonestZeroEgressBadgeSpec(
                label = verifiedLabel,
                level = HonestStatusLevel.VERIFIED,
                isMeasuredVerified = true
            )
            else -> HonestZeroEgressBadgeSpec(
                label = unmeasuredLabel,
                level = HonestStatusLevel.PARTIAL,
                isMeasuredVerified = false
            )
        }
    }
    return if (hasMeasuredZeroEgressReceipt) {
        HonestZeroEgressBadgeSpec(
            label = verifiedLabel,
            level = HonestStatusLevel.VERIFIED,
            isMeasuredVerified = true
        )
    } else {
        HonestZeroEgressBadgeSpec(
            label = unmeasuredLabel,
            level = HonestStatusLevel.PARTIAL,
            isMeasuredVerified = false
        )
    }
}

/**
 * Formats a byte magnitude with a Unicode Non-Breaking Space (`\u00A0`) between the value and unit
 * (`0\u00A0B`, `42\u00A0B`, `1.5\u00A0KiB`, `2.0\u00A0MiB`, `1.25\u00A0GiB`) so telemetry badges
 * stay atomic across compact viewports and `fontScale = 2.0f`.
 */
fun formatNonBreakingBytes(bytes: Long): String {
    if (bytes <= 0L) return ZERO_BYTES_NBSP
    val kib = 1024.0
    val mib = kib * 1024.0
    val gib = mib * 1024.0
    return when {
        bytes >= gib -> String.format(Locale.US, "%.2f\u00A0GiB", bytes / gib)
        bytes >= mib -> String.format(Locale.US, "%.1f\u00A0MiB", bytes / mib)
        bytes >= kib -> String.format(Locale.US, "%.1f\u00A0KiB", bytes / kib)
        else -> "$bytes\u00A0B"
    }
}

/** Formats an optional suffix after [formatNonBreakingBytes], keeping the number+unit glued by `\u00A0`. */
fun formatNonBreakingEgressLabel(bytes: Long, suffix: String? = null): String {
    val core = formatNonBreakingBytes(bytes)
    val cleanSuffix = suffix?.trim().orEmpty()
    return if (cleanSuffix.isEmpty()) core else "$core $cleanSuffix"
}

/**
 * Canonical 1-tap unified navigation routes for all 6 Sovereign Studios in the Android shell
 * (1:1 cross-platform parity with iOS).
 */
enum class UnifiedStudioRoute(
    val wireId: String,
    val title: String,
    val subtitle: String,
    val badgeLabel: String,
    val cardTestTag: String,
    val modalTestTag: String
) {
    LIVE_UI_SCULPTOR(
        wireId = "live_ui_sculptor",
        title = "100-App Live UI Sculptor",
        subtitle = "100 Archetypes · Tap-to-Sculpt · JEPA 4-Chip Rail · 120 Hz Tuner",
        badgeLabel = ZERO_BYTES_NBSP,
        cardTestTag = "studio_card_live_ui_sculptor",
        modalTestTag = "studio_sheet_live_ui_sculptor"
    ),
    PQ_WALLET_PERCOLATOR_PUBLISH(
        wireId = "pq_wallet_percolator_publish",
        title = "PQ Wallet, Percolator & Publish",
        subtitle = "24-Word PQ Seed · Formal Percolator Guard · Signed Store Publish",
        badgeLabel = ZERO_BYTES_NBSP,
        cardTestTag = "studio_card_pq_wallet_percolator_publish",
        modalTestTag = "studio_sheet_pq_wallet_percolator_publish"
    ),
    HARDWARE_SETUP_HUMAN_PQ(
        wireId = "hardware_setup_human_pq",
        title = "Hardware Discovery & Human Key",
        subtitle = "4-Bit GSQ KV · swpoh1 Local Biometric PoH · 6-Step Guided Setup",
        badgeLabel = ZERO_BYTES_NBSP,
        cardTestTag = "studio_card_hardware_setup_human_pq",
        modalTestTag = "studio_sheet_hardware_setup_human_pq"
    ),
    MARKDOWN_CONTEXT_WORKSPACE(
        wireId = "markdown_context_workspace",
        title = "4-File Markdown Context",
        subtitle = "INTENT.md · CANONICAL.md · CONTEXT.md · EVOLUTION_LOG.md · Airlock",
        badgeLabel = ZERO_BYTES_NBSP,
        cardTestTag = "studio_card_markdown_context_workspace",
        modalTestTag = "studio_sheet_markdown_context_workspace"
    ),
    HEARTBEAT_PIPELINE_SYNERGY(
        wireId = "heartbeat_pipeline_synergy",
        title = "Heartbeat, Pipeline & Synergies",
        subtitle = "HEARTBEAT.md L0–L3 · 6-Stage ETL1 Cents · 12 Composable Synergies",
        badgeLabel = ZERO_BYTES_NBSP,
        cardTestTag = "studio_card_heartbeat_pipeline_synergy",
        modalTestTag = "studio_sheet_heartbeat_pipeline_synergy"
    ),
    DEEP_ASSISTANT_MIGRATIONS(
        wireId = "deep_assistant_migrations",
        title = "Deep Assistant, Permissions & Vault",
        subtitle = "Best-Intentions · Burnable Confidant · 16 Guides · Vault v2 Rotation",
        badgeLabel = ZERO_BYTES_NBSP,
        cardTestTag = "studio_card_deep_assistant_migrations",
        modalTestTag = "studio_sheet_deep_assistant_migrations"
    ),
    AUTOMATION_DATAFLOW(
        wireId = "automation_dataflow",
        title = "Automation Data-Flow & Requirements",
        subtitle = "SADG v1 Cron & Triggers · Dry-Run Tracer · Bijective HEARTBEAT · Kill-Switch",
        badgeLabel = ZERO_BYTES_NBSP,
        cardTestTag = "studio_card_automation_dataflow",
        modalTestTag = "studio_sheet_automation_dataflow"
    ),
    VISION_SELF_MAINTENANCE(
        wireId = "vision_self_maintenance",
        title = "Live Vision & 16 Self-Help Programs",
        subtitle = "Mirage-UI 22 MB · 3-Tier VLM Escalation · Burnable Health · DIY & Sensors",
        badgeLabel = ZERO_BYTES_NBSP,
        cardTestTag = "studio_card_vision_self_maintenance",
        modalTestTag = "studio_sheet_vision_self_maintenance"
    ),
    HARDWARE_EXPERIMENT_LAB(
        wireId = "hardware_experiment_lab",
        title = "Hardware & AI Experiment Lab",
        subtitle = "RTL-SDR RX · IMU · Audio DSP · Video ROI · Replay AI Sandbox",
        badgeLabel = ZERO_BYTES_NBSP,
        cardTestTag = "studio_card_hardware_experiment_lab",
        modalTestTag = "studio_sheet_hardware_experiment_lab"
    ),
    SOVEREIGN_SAAS_COWORK(
        wireId = "sovereign_saas_cowork",
        title = "Sovereign SaaS & Cowork (16 Apps)",
        subtitle = "Zero-Subscription CRM · Meeting Scribe STT · Redliner · $1,371/mo Saved",
        badgeLabel = ZERO_BYTES_NBSP,
        cardTestTag = "studio_card_sovereign_saas_cowork",
        modalTestTag = "studio_sheet_sovereign_saas_cowork"
    );

    companion object {
        const val STUDIO_COUNT: Int = 10

        fun fromWireId(wireId: String?): UnifiedStudioRoute? {
            if (wireId.isNullOrBlank()) return null
            val normalized = wireId.trim().lowercase(Locale.US)
            return entries.firstOrNull { it.wireId == normalized }
        }

        /** Maps Hardware Setup's guided next-step CTA directly to the matching studio route. */
        fun fromSetupNextStep(action: SetupNextStepAction): UnifiedStudioRoute = when (action) {
            SetupNextStepAction.BUILD_FIRST_APP_BY_VOICE -> LIVE_UI_SCULPTOR
            SetupNextStepAction.OPEN_PQ_WALLET -> PQ_WALLET_PERCOLATOR_PUBLISH
            SetupNextStepAction.EXPORT_OFFLINE_PROOF_QR -> PQ_WALLET_PERCOLATOR_PUBLISH
        }
    }
}

/** Measured vertical pixel budget for collapsible Full-Pixel studio chrome. */
@Immutable
data class StudioPixelBudget(
    val viewportHeightDp: Float,
    val topChromeHeightDp: Float,
    val bottomCapsuleHeightDp: Float,
    val canvasHeightDp: Float,
    val canvasHeightRatio: Float,
    val isChromeCollapsed: Boolean
) {
    /** True when the live app canvas reclaims at least `92%` (`>= 0.92f`) of vertical viewport pixels. */
    val meetsFullPixelTarget: Boolean
        get() = canvasHeightRatio >= FullPixelSpatialLayout.MIN_COLLAPSED_CONTENT_RATIO
}

/**
 * Deterministic Full-Pixel spatial layout & Bento breakpoint calculator shared across Android
 * Compose screens and JVM unit tests (`360dp -> 1`, `720dp -> 2`, `1024dp -> 2/3`).
 */
object FullPixelSpatialLayout {
    const val WIDE_BENTO_BREAKPOINT_DP: Float = 700f
    const val ULTRA_WIDE_BENTO_BREAKPOINT_DP: Float = 1024f
    const val LARGE_FONT_STACK_THRESHOLD: Float = 1.5f

    const val EXPANDED_TOP_CHROME_DP: Float = 148f
    const val COLLAPSED_TOP_CHROME_DP: Float = 0f
    const val THUMB_CAPSULE_HEIGHT_DP: Float = 48f
    const val MIN_COLLAPSED_CONTENT_RATIO: Float = 0.92f

    /**
     * Computes responsive Bento column count:
     * - Compact / flagship phones (`< 700dp`, e.g. `360dp`): `1` column
     * - Foldables / mid tablets (`700dp..1023dp`, e.g. `720dp`): `2` columns
     * - Large tablets (`>= 1024dp`, e.g. Galaxy Tab S11 `1024dp+`): `3` columns (clamped to [maxColumns])
     * - At `fontScale >= 1.5f` on viewports `< 900dp`, collapses cleanly to `1` column for zero wrapping/clipping.
     */
    fun resolveBentoColumns(
        availableWidthDp: Float,
        fontScale: Float = 1.0f,
        maxColumns: Int = 3
    ): Int {
        val safeCap = maxColumns.coerceIn(1, 4)
        if (!availableWidthDp.isFinite() || availableWidthDp <= 0f) return 1
        val safeFontScale = if (fontScale.isFinite() && fontScale > 0f) fontScale else 1.0f
        if (safeFontScale >= LARGE_FONT_STACK_THRESHOLD && availableWidthDp < 900f) {
            return 1
        }
        val rawColumns = when {
            availableWidthDp >= ULTRA_WIDE_BENTO_BREAKPOINT_DP -> 3
            availableWidthDp >= WIDE_BENTO_BREAKPOINT_DP -> 2
            else -> 1
        }
        return rawColumns.coerceAtMost(safeCap)
    }

    /**
     * Resolves whether a studio screen should activate its 2-column Bento dual-pane layout
     * (`isDualPaneOverride == true` OR responsive width `>= 700dp` on tablets/foldables).
     */
    fun shouldUseDualPaneBento(
        availableWidthDp: Float,
        isDualPaneOverride: Boolean = false,
        fontScale: Float = 1.0f
    ): Boolean {
        if (isDualPaneOverride) return true
        return resolveBentoColumns(
            availableWidthDp = availableWidthDp,
            fontScale = fontScale,
            maxColumns = 2
        ) >= 2
    }

    /**
     * Computes exact vertical canvas pixel allocation & ratio when studio top chrome is expanded
     * vs collapsed behind the compact `48dp` Thumb Capsule + Quiet Pulse Dot toggle.
     */
    fun computeStudioPixelBudget(
        viewportHeightDp: Float,
        isChromeCollapsed: Boolean,
        expandedTopChromeDp: Float = EXPANDED_TOP_CHROME_DP,
        bottomCapsuleDp: Float = THUMB_CAPSULE_HEIGHT_DP
    ): StudioPixelBudget {
        val safeHeight = if (viewportHeightDp.isFinite() && viewportHeightDp > 0f) viewportHeightDp else 800f
        val topDp = if (isChromeCollapsed) COLLAPSED_TOP_CHROME_DP else expandedTopChromeDp.coerceAtLeast(0f)
        val bottomDp = bottomCapsuleDp.coerceAtLeast(0f)
        val canvasDp = (safeHeight - topDp - bottomDp).coerceAtLeast(0f)
        val ratio = (canvasDp / safeHeight).coerceIn(0f, 1f)
        return StudioPixelBudget(
            viewportHeightDp = safeHeight,
            topChromeHeightDp = topDp,
            bottomCapsuleHeightDp = bottomDp,
            canvasHeightDp = canvasDp,
            canvasHeightRatio = ratio,
            isChromeCollapsed = isChromeCollapsed
        )
    }
}

private fun studioRouteIcon(route: UnifiedStudioRoute): ImageVector = when (route) {
    UnifiedStudioRoute.LIVE_UI_SCULPTOR -> Icons.Default.AutoAwesome
    UnifiedStudioRoute.PQ_WALLET_PERCOLATOR_PUBLISH -> Icons.Default.Shield
    UnifiedStudioRoute.HARDWARE_SETUP_HUMAN_PQ -> Icons.Default.Memory
    UnifiedStudioRoute.MARKDOWN_CONTEXT_WORKSPACE -> Icons.Default.Description
    UnifiedStudioRoute.HEARTBEAT_PIPELINE_SYNERGY -> Icons.Default.MonitorHeart
    UnifiedStudioRoute.DEEP_ASSISTANT_MIGRATIONS -> Icons.Default.VerifiedUser
    UnifiedStudioRoute.AUTOMATION_DATAFLOW -> Icons.Default.AccountTree
    UnifiedStudioRoute.VISION_SELF_MAINTENANCE -> Icons.Default.CenterFocusStrong
    UnifiedStudioRoute.HARDWARE_EXPERIMENT_LAB -> Icons.Default.Sensors
    UnifiedStudioRoute.SOVEREIGN_SAAS_COWORK -> Icons.Default.Work
}

/**
 * 1-Tap Unified Studio Switcher cards wired into the main Android shell.
 * Automatically adapts from 1 column (`360dp`) to 2-column Bento (`>= 700dp`), while enforcing
 * `>= 48.dp` touch targets, `RoundedCornerShape(12.dp)`, `maxLines = 2`, and honest zero-egress badges.
 */
@Composable
fun UnifiedStudioSwitcherSection(
    availableWidthDp: Float,
    accentColor: Color,
    onSelectStudio: (UnifiedStudioRoute) -> Unit,
    modifier: Modifier = Modifier,
    hasMeasuredZeroEgressReceipt: Boolean = false,
    ledgerSnapshot: PrivacyLedgerSnapshot? = null,
    privacyLedger: PrivacyLedger? = null
) {
    val fontScale = LocalDensity.current.fontScale
    val columns = FullPixelSpatialLayout.resolveBentoColumns(
        availableWidthDp = availableWidthDp,
        fontScale = fontScale,
        maxColumns = 2
    )

    Column(
        modifier = modifier
            .fillMaxWidth()
            .testTag("unified_studio_switcher_section"),
        verticalArrangement = Arrangement.spacedBy(10.dp)
    ) {
        Text(
            text = "SOVEREIGN STUDIOS · 1-TAP",
            fontFamily = FontFamily.Monospace,
            fontSize = 11.sp,
            fontWeight = FontWeight.SemiBold,
            color = SelfwareColors.TextMuted,
            maxLines = 2,
            softWrap = true
        )

        UnifiedStudioRoute.entries.chunked(columns).forEach { rowRoutes ->
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                rowRoutes.forEach { route ->
                    UnifiedStudioSwitcherCard(
                        route = route,
                        accentColor = accentColor,
                        onClick = { onSelectStudio(route) },
                        modifier = Modifier.weight(1f),
                        hasMeasuredZeroEgressReceipt = hasMeasuredZeroEgressReceipt,
                        ledgerSnapshot = ledgerSnapshot,
                        privacyLedger = privacyLedger
                    )
                }
                if (rowRoutes.size < columns) {
                    Spacer(modifier = Modifier.weight(1f))
                }
            }
        }
    }
}

@Composable
fun UnifiedStudioSwitcherCard(
    route: UnifiedStudioRoute,
    accentColor: Color,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    hasMeasuredZeroEgressReceipt: Boolean = false,
    ledgerSnapshot: PrivacyLedgerSnapshot? = null,
    privacyLedger: PrivacyLedger? = null
) {
    val isLargeFont = LocalDensity.current.fontScale >= FullPixelSpatialLayout.LARGE_FONT_STACK_THRESHOLD
    val egressBadge = resolveHonestZeroEgressBadge(
        hasMeasuredZeroEgressReceipt = hasMeasuredZeroEgressReceipt,
        ledgerSnapshot = ledgerSnapshot,
        privacyLedger = privacyLedger,
        verifiedLabel = MEASURED_ZERO_BYTES_NBSP,
        unmeasuredLabel = if (isLargeFont) UNMEASURED_ZERO_BYTES_CLOUD_NBSP else UNMEASURED_EGRESS_BADGE_LABEL
    )
    Card(
        colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel.copy(alpha = 0.96f)),
        border = BorderStroke(1.dp, accentColor.copy(alpha = 0.35f)),
        shape = RoundedCornerShape(12.dp),
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = 48.dp)
            .testTag(route.cardTestTag)
            .semantics {
                role = Role.Button
                contentDescription = "${route.title}. ${route.subtitle}"
            }
            .clickable(onClick = onClick)
    ) {
        if (isLargeFont) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 14.dp, vertical = 12.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Icon(
                        imageVector = studioRouteIcon(route),
                        contentDescription = null,
                        tint = accentColor,
                        modifier = Modifier.size(20.dp)
                    )
                    Text(
                        text = route.title,
                        style = MaterialTheme.typography.titleSmall,
                        fontWeight = FontWeight.SemiBold,
                        color = SelfwareColors.TextPrimary,
                        maxLines = 2,
                        softWrap = true,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f)
                    )
                }
                Text(
                    text = ltrToken(route.subtitle),
                    style = MaterialTheme.typography.bodySmall,
                    color = SelfwareColors.TextSecondary,
                    maxLines = 2,
                    softWrap = true,
                    overflow = TextOverflow.Ellipsis
                )
                HonestStatusBadge(egressBadge.label, egressBadge.level)
            }
        } else {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 14.dp, vertical = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp)
            ) {
                Icon(
                    imageVector = studioRouteIcon(route),
                    contentDescription = null,
                    tint = accentColor,
                    modifier = Modifier.size(22.dp)
                )
                Column(
                    modifier = Modifier.weight(1f),
                    verticalArrangement = Arrangement.spacedBy(2.dp)
                ) {
                    Text(
                        text = route.title,
                        style = MaterialTheme.typography.titleSmall,
                        fontWeight = FontWeight.SemiBold,
                        color = SelfwareColors.TextPrimary,
                        maxLines = 2,
                        softWrap = true,
                        overflow = TextOverflow.Ellipsis
                    )
                    Text(
                        text = ltrToken(route.subtitle),
                        style = MaterialTheme.typography.bodySmall,
                        color = SelfwareColors.TextSecondary,
                        maxLines = 2,
                        softWrap = true,
                        overflow = TextOverflow.Ellipsis
                    )
                }
                HonestStatusBadge(egressBadge.label, egressBadge.level)
            }
        }
    }
}

/**
 * 1-Tap Launcher Card for the Multi-Sensor Invisible Forces & Smart/Forgiving Coach screen
 * (additive entry point preserving `UnifiedStudioRoute.STUDIO_COUNT == 10`).
 */
@Composable
fun InvisibleForcesAndCoachLauncherCard(
    accentColor: Color,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    hasMeasuredZeroEgressReceipt: Boolean = false,
    ledgerSnapshot: PrivacyLedgerSnapshot? = null,
    privacyLedger: PrivacyLedger? = null
) {
    val stackBadges = LocalDensity.current.fontScale >= FullPixelSpatialLayout.LARGE_FONT_STACK_THRESHOLD
    val egressBadge = resolveHonestZeroEgressBadge(
        hasMeasuredZeroEgressReceipt = hasMeasuredZeroEgressReceipt,
        ledgerSnapshot = ledgerSnapshot,
        privacyLedger = privacyLedger,
        verifiedLabel = MEASURED_ZERO_BYTES_NBSP,
        unmeasuredLabel = if (stackBadges) UNMEASURED_ZERO_BYTES_CLOUD_NBSP else UNMEASURED_EGRESS_BADGE_LABEL
    )
    Card(
        colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel.copy(alpha = 0.96f)),
        border = BorderStroke(1.dp, accentColor.copy(alpha = 0.42f)),
        shape = RoundedCornerShape(12.dp),
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = 48.dp)
            .testTag("invisible_forces_coach_entry_card")
            .semantics {
                role = Role.Button
                contentDescription = "Invisible Forces & Smart Coach. RX-Only RF, Acoustic Nyquist, BLE/OCR Quarantine, Forgiving Coach"
            }
            .clickable(onClick = onClick)
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 14.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp)
            ) {
                Icon(
                    imageVector = Icons.Default.Sensors,
                    contentDescription = null,
                    tint = accentColor,
                    modifier = Modifier.size(22.dp)
                )
                Column(
                    modifier = Modifier.weight(1f),
                    verticalArrangement = Arrangement.spacedBy(2.dp)
                ) {
                    Text(
                        text = "Invisible Forces & Smart Coach",
                        style = MaterialTheme.typography.titleSmall,
                        fontWeight = FontWeight.SemiBold,
                        color = SelfwareColors.TextPrimary,
                        maxLines = if (stackBadges) 3 else 2,
                        softWrap = true,
                        overflow = TextOverflow.Ellipsis
                    )
                    Text(
                        text = ltrToken("RX-Only RF (24–1766 MHz) · Nyquist Audio · BLE/OCR Quarantine · Forgiving Coach"),
                        style = MaterialTheme.typography.bodySmall,
                        color = SelfwareColors.TextSecondary,
                        maxLines = if (stackBadges) 3 else 2,
                        softWrap = true,
                        overflow = TextOverflow.Ellipsis
                    )
                }
                if (!stackBadges) {
                    HonestStatusBadge(egressBadge.label, egressBadge.level)
                }
            }
            if (stackBadges) {
                HonestStatusBadge(egressBadge.label, egressBadge.level)
            }
        }
    }
}

/**
 * 1-Tap Launcher Card for Self-Singularity & Privacy Progression (`SovereignSingularityJourneySheet`),
 * additive entry point preserving `UnifiedStudioRoute.STUDIO_COUNT == 10`.
 */
@Composable
fun SingularityJourneyLauncherCard(
    accentColor: Color,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    hasMeasuredZeroEgressReceipt: Boolean = false,
    ledgerSnapshot: PrivacyLedgerSnapshot? = null,
    privacyLedger: PrivacyLedger? = null
) {
    val stackBadges = LocalDensity.current.fontScale >= FullPixelSpatialLayout.LARGE_FONT_STACK_THRESHOLD
    val egressBadge = resolveHonestZeroEgressBadge(
        hasMeasuredZeroEgressReceipt = hasMeasuredZeroEgressReceipt,
        ledgerSnapshot = ledgerSnapshot,
        privacyLedger = privacyLedger,
        verifiedLabel = MEASURED_ZERO_BYTES_NBSP,
        unmeasuredLabel = if (stackBadges) UNMEASURED_ZERO_BYTES_CLOUD_NBSP else UNMEASURED_EGRESS_BADGE_LABEL
    )
    Card(
        colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel.copy(alpha = 0.96f)),
        border = BorderStroke(1.dp, accentColor.copy(alpha = 0.42f)),
        shape = RoundedCornerShape(12.dp),
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = 48.dp)
            .testTag("singularity_journey_entry_card")
            .semantics {
                role = Role.Button
                contentDescription = "Self-Singularity & Privacy Journey. Dual-Ring Privacy & Compute Unlocks, 5 Post-Quantum Proofs"
            }
            .clickable(onClick = onClick)
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 14.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp)
            ) {
                Icon(
                    imageVector = Icons.Default.AutoAwesome,
                    contentDescription = null,
                    tint = accentColor,
                    modifier = Modifier.size(22.dp)
                )
                Column(
                    modifier = Modifier.weight(1f),
                    verticalArrangement = Arrangement.spacedBy(2.dp)
                ) {
                    Text(
                        text = "Self-Singularity & Privacy Journey",
                        style = MaterialTheme.typography.titleSmall,
                        fontWeight = FontWeight.SemiBold,
                        color = SelfwareColors.TextPrimary,
                        maxLines = if (stackBadges) 3 else 2,
                        softWrap = true,
                        overflow = TextOverflow.Ellipsis
                    )
                    Text(
                        text = ltrToken("Dual-Ring Privacy & Agency · Mechanistic Compute · 5 PQ Proofs"),
                        style = MaterialTheme.typography.bodySmall,
                        color = SelfwareColors.TextSecondary,
                        maxLines = if (stackBadges) 3 else 2,
                        softWrap = true,
                        overflow = TextOverflow.Ellipsis
                    )
                }
                if (!stackBadges) {
                    HonestStatusBadge(egressBadge.label, egressBadge.level)
                }
            }
            if (stackBadges) {
                HonestStatusBadge(egressBadge.label, egressBadge.level)
            }
        }
    }
}

/**
 * 1-Tap Launcher Card for the 10-Axis Model Doctor & Safety Passports (`SovereignModelHealthSheet`),
 * additive entry point preserving `UnifiedStudioRoute.STUDIO_COUNT == 10`.
 */
@Composable
fun SovereignModelHealthLauncherCard(
    accentColor: Color,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    hasMeasuredZeroEgressReceipt: Boolean = false,
    ledgerSnapshot: PrivacyLedgerSnapshot? = null,
    privacyLedger: PrivacyLedger? = null
) {
    val stackBadges = LocalDensity.current.fontScale >= FullPixelSpatialLayout.LARGE_FONT_STACK_THRESHOLD
    val egressBadge = resolveHonestZeroEgressBadge(
        hasMeasuredZeroEgressReceipt = hasMeasuredZeroEgressReceipt,
        ledgerSnapshot = ledgerSnapshot,
        privacyLedger = privacyLedger,
        verifiedLabel = MEASURED_ZERO_BYTES_NBSP,
        unmeasuredLabel = if (stackBadges) UNMEASURED_ZERO_BYTES_CLOUD_NBSP else UNMEASURED_EGRESS_BADGE_LABEL
    )
    Card(
        colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel.copy(alpha = 0.96f)),
        border = BorderStroke(1.dp, accentColor.copy(alpha = 0.42f)),
        shape = RoundedCornerShape(12.dp),
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = 48.dp)
            .testTag("model_health_doctor_entry_card")
            .semantics {
                role = Role.Button
                contentDescription = "10-Axis Model Doctor & swpass-v1 Passports. Sleeper & Abliteration Shield, Looped Depth Guard"
            }
            .clickable(onClick = onClick)
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 14.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp)
            ) {
                Icon(
                    imageVector = Icons.Default.VerifiedUser,
                    contentDescription = null,
                    tint = accentColor,
                    modifier = Modifier.size(22.dp)
                )
                Column(
                    modifier = Modifier.weight(1f),
                    verticalArrangement = Arrangement.spacedBy(2.dp)
                ) {
                    Text(
                        text = "10-Axis Model Doctor & Safety Passports",
                        style = MaterialTheme.typography.titleSmall,
                        fontWeight = FontWeight.SemiBold,
                        color = SelfwareColors.TextPrimary,
                        maxLines = if (stackBadges) 3 else 2,
                        softWrap = true,
                        overflow = TextOverflow.Ellipsis
                    )
                    Text(
                        text = ltrToken("swpass-v1 Trust Shield · Looped L=1..4 Clamp · Quarantine Airlock"),
                        style = MaterialTheme.typography.bodySmall,
                        color = SelfwareColors.TextSecondary,
                        maxLines = if (stackBadges) 3 else 2,
                        softWrap = true,
                        overflow = TextOverflow.Ellipsis
                    )
                }
                if (!stackBadges) {
                    HonestStatusBadge(egressBadge.label, egressBadge.level)
                }
            }
            if (stackBadges) {
                HonestStatusBadge(egressBadge.label, egressBadge.level)
            }
        }
    }
}
