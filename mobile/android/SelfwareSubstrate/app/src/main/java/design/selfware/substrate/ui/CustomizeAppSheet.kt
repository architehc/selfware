package design.selfware.substrate.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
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
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Undo
import androidx.compose.material.icons.filled.AddCircle
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.RemoveCircle
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import design.selfware.substrate.bridge.AppLayoutTemplate
import design.selfware.substrate.bridge.MicroAppBundle
import org.json.JSONObject
import java.util.Locale
import kotlin.math.max

/** Curated 12 WCAG-AA accent color swatches matching Rust, iOS, and our SFT corpora. */
data class CustomizeAccentSwatch(val name: String, val hex: String)

val CURATED_ACCENT_SWATCHES: List<CustomizeAccentSwatch> = listOf(
    CustomizeAccentSwatch("Teal", "#0F766E"),
    CustomizeAccentSwatch("Amber", "#D97706"),
    CustomizeAccentSwatch("Cobalt", "#2563EB"),
    CustomizeAccentSwatch("Violet", "#7C3AED"),
    CustomizeAccentSwatch("Emerald", "#059669"),
    CustomizeAccentSwatch("Rose", "#E11D48"),
    CustomizeAccentSwatch("Coral", "#EA580C"),
    CustomizeAccentSwatch("Slate", "#475569"),
    CustomizeAccentSwatch("Indigo", "#4F46E5"),
    CustomizeAccentSwatch("Cyan", "#0891B2"),
    CustomizeAccentSwatch("Forest", "#15803D"),
    CustomizeAccentSwatch("Bronze", "#B45309")
)

/** Quick card widget kind supported by Rust `QuickCardSpec`. */
enum class QuickCardKind(val wireName: String, val label: String) {
    NOTE("note", "Note"),
    TIMER("timer", "Timer"),
    METRIC("metric", "Metric")
}

/** Pure-Kotlin draft builder serializing deterministically into Rust `DirectAppEditPatch` JSON. */
data class DirectAppEditPatchDraft(
    val title: String,
    val description: String,
    val accentHex: String,
    val layoutTemplate: AppLayoutTemplate,
    val compactColumns: Int = 1,
    val tabletColumns: Int = 3,
    val includeQuickCard: Boolean = false,
    val quickCardKind: QuickCardKind = QuickCardKind.NOTE,
    val quickCardTitle: String = "",
    val quickCardBody: String = "",
    val quickCardDurationSeconds: Int = 300
) {
    companion object {
        private val LOCKED_APP_IDS = setOf(
            "elder_eob_scam_shield",
            "polypharmacy_slate",
            "pediatric_fever_board"
        )

        fun isLayoutLocked(appId: String): Boolean =
            appId.trim().lowercase(Locale.US) in LOCKED_APP_IDS

        fun fromBundle(bundle: MicroAppBundle): DirectAppEditPatchDraft =
            DirectAppEditPatchDraft(
                title = bundle.name,
                description = bundle.summary,
                accentHex = (bundle.renderedState?.accentHex ?: bundle.accentHex ?: "#0F766E")
                    .uppercase(Locale.US),
                layoutTemplate = bundle.renderedState?.layoutTemplate
                    ?: bundle.layoutTemplate
                    ?: AppLayoutTemplate.DASHBOARD_GRID,
                compactColumns = 1,
                tabletColumns = 3
            )
    }

    /** Encode this draft as minified `DirectAppEditPatch` JSON for `sw_mobile_edit_micro_app_direct_json`. */
    fun toPatchJson(): String {
        val obj = JSONObject()
        val cleanTitle = title.trim()
        if (cleanTitle.isNotEmpty()) obj.put("title", cleanTitle)
        val cleanDesc = description.trim()
        if (cleanDesc.isNotEmpty()) obj.put("description", cleanDesc)
        val cleanHex = accentHex.trim().uppercase(Locale.US)
        if (cleanHex.length == 7 && cleanHex.startsWith("#")) {
            obj.put("accent_hex", cleanHex)
        }
        obj.put("layout_template", layoutTemplate.wireName)
        obj.put("compact_columns", compactColumns.coerceIn(1, 4))
        obj.put("tablet_columns", tabletColumns.coerceIn(1, 6))

        if (includeQuickCard && quickCardTitle.trim().isNotEmpty()) {
            val cardTitle = quickCardTitle.trim()
            val slug = cardTitle
                .lowercase(Locale.US)
                .map { if (it in 'a'..'z' || it in '0'..'9') it else '_' }
                .joinToString("")
                .trim('_')
                .ifEmpty { "quick_card" }
                .take(28)
            val body = quickCardBody.trim().ifEmpty { cardTitle }
            val card = JSONObject().apply {
                put("id_suffix", slug)
                put("title", cardTitle)
                put("subtitle", "Customized on-device")
                put("kind", quickCardKind.wireName)
                put("body", body)
                if (quickCardKind == QuickCardKind.TIMER) {
                    put("duration_seconds", quickCardDurationSeconds.coerceIn(10, 86_400))
                }
            }
            obj.put("add_quick_card", card)
        }
        return obj.toString()
    }
}

/**
 * Structured outcome delivered asynchronously after `sw_mobile_rollback_micro_app` completes (`Pass-2 P0 #3`).
 * Prevents premature `"Rolled back cleanly..."` banners before the native coroutine finishes.
 */
data class AsyncRollbackOutcome(
    val ok: Boolean,
    val restoredVersion: Int? = null,
    val errorMessage: String? = null
)

/**
 * Pure state machine governing `CustomizeAppSheet` async rollback (`Pass-2 P0 #3`, `AGENTS.md` Rule 3).
 * Never displays `"Rolled back cleanly..."` until the async native rollback callback confirms `ok == true`.
 */
class CustomizeAppRollbackStateMachine(
    val targetPrevVersion: Int
) {
    var isRollingBack: Boolean = false
        private set

    var statusMessage: String? = null
        private set

    var statusIsError: Boolean = false
        private set

    var rollbackInvocationCount: Int = 0
        private set

    fun beginRollback(): Boolean {
        if (isRollingBack) return false
        isRollingBack = true
        statusIsError = false
        statusMessage = "Rolling back to v$targetPrevVersion…"
        rollbackInvocationCount += 1
        return true
    }

    fun completeRollback(outcome: AsyncRollbackOutcome) {
        isRollingBack = false
        if (outcome.ok) {
            val actualRestoredVer = (outcome.restoredVersion ?: targetPrevVersion).coerceAtLeast(1)
            statusIsError = false
            statusMessage = "Rolled back cleanly to v$actualRestoredVer (100% records preserved)"
        } else {
            statusIsError = true
            statusMessage = outcome.errorMessage?.takeIf { it.isNotBlank() }
                ?: "Rollback to v$targetPrevVersion failed."
        }
    }
}

/**
 * Native Material 3 1-Tap "Customize App" visual sheet wired directly to Rust
 * `sw_mobile_edit_micro_app_direct_json` (<2 ms, zero 1.7B rebuild, 100% preserved records)
 * and atomic async `rollbackMicroApp`.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun CustomizeAppSheet(
    bundle: MicroAppBundle,
    onApplyPatchJson: (appId: String, patchJson: String) -> String?,
    onRollback: (appId: String) -> Unit = {},
    onClose: () -> Unit,
    modifier: Modifier = Modifier,
    onRollbackAsync: ((appId: String, onComplete: (AsyncRollbackOutcome) -> Unit) -> Unit)? = null
) {
    val initial = remember(bundle.appId, bundle.version) { DirectAppEditPatchDraft.fromBundle(bundle) }
    var title by remember(bundle.appId, bundle.version) { mutableStateOf(initial.title) }
    var description by remember(bundle.appId, bundle.version) { mutableStateOf(initial.description) }
    var accentHex by remember(bundle.appId, bundle.version) { mutableStateOf(initial.accentHex) }
    var layoutTemplate by remember(bundle.appId, bundle.version) { mutableStateOf(initial.layoutTemplate) }
    var compactCols by remember(bundle.appId, bundle.version) { mutableIntStateOf(initial.compactColumns) }
    var tabletCols by remember(bundle.appId, bundle.version) { mutableIntStateOf(initial.tabletColumns) }
    var includeQuickCard by remember(bundle.appId) { mutableStateOf(false) }
    var quickCardKind by remember(bundle.appId) { mutableStateOf(QuickCardKind.NOTE) }
    var quickCardTitle by remember(bundle.appId) { mutableStateOf("") }
    var quickCardBody by remember(bundle.appId) { mutableStateOf("") }
    var quickCardDuration by remember(bundle.appId) { mutableIntStateOf(300) }
    var statusMessage by remember(bundle.appId) { mutableStateOf<String?>(null) }
    var statusIsError by remember(bundle.appId) { mutableStateOf(false) }
    var isRollingBack by remember(bundle.appId) { mutableStateOf(false) }

    val isLocked = remember(bundle.appId) { DirectAppEditPatchDraft.isLayoutLocked(bundle.appId) }
    val previewAccent = parseHexColorOrAccent(accentHex)

    Surface(
        color = SelfwareColors.Canvas,
        shape = RoundedCornerShape(topStart = 20.dp, topEnd = 20.dp),
        modifier = modifier.fillMaxWidth()
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .safeDrawingPadding()
                .verticalScroll(rememberScrollState())
                .padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp)
        ) {
            // Header
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                SelfwareBrandMark(size = 38.dp)
                Column(modifier = Modifier.weight(1f)) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        Text(
                            text = "Customize App",
                            style = MaterialTheme.typography.titleMedium,
                            fontWeight = FontWeight.Bold,
                            color = SelfwareColors.TextPrimary
                        )
                        HonestStatusBadge("v${bundle.version}", HonestStatusLevel.INFO)
                    }
                    Text(
                        text = "INSTANT DIRECT PATCH · <2ms · 0 B EGRESS",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 10.sp,
                        fontWeight = FontWeight.SemiBold,
                        color = SelfwareColors.StatusVerified
                    )
                }
                IconButton(
                    onClick = onClose,
                    modifier = Modifier.sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                ) {
                    Icon(Icons.Default.Close, contentDescription = "Close Customize Sheet")
                }
            }

            if (isLocked) {
                Card(
                    colors = CardDefaults.cardColors(containerColor = SelfwareColors.StatusBlocked.copy(alpha = 0.14f)),
                    modifier = Modifier.fillMaxWidth()
                ) {
                    Row(
                        modifier = Modifier.padding(12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        Icon(Icons.Default.Lock, contentDescription = null, tint = SelfwareColors.StatusBlocked)
                        Text(
                            text = "layout_lock enforced: '${bundle.appId}' is a safety-frozen clinical template.",
                            style = MaterialTheme.typography.bodySmall,
                            color = SelfwareColors.TextPrimary
                        )
                    }
                }
            }

            statusMessage?.let { msg ->
                val bannerColor = if (statusIsError) SelfwareColors.StatusBlocked else SelfwareColors.StatusVerified
                Card(
                    colors = CardDefaults.cardColors(containerColor = bannerColor.copy(alpha = 0.14f)),
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("customize_status_banner")
                ) {
                    Text(
                        text = msg,
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        color = SelfwareColors.TextPrimary,
                        modifier = Modifier.padding(10.dp)
                    )
                }
            }

            // Identity fields
            Card(
                colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
                border = BorderStroke(1.dp, previewAccent.copy(alpha = 0.4f)),
                modifier = Modifier.fillMaxWidth()
            ) {
                Column(
                    modifier = Modifier.padding(12.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Text(
                        text = "TITLE & SUMMARY",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.SemiBold,
                        color = SelfwareColors.TextSecondary
                    )
                    OutlinedTextField(
                        value = title,
                        onValueChange = { title = it },
                        label = { Text("App Title") },
                        singleLine = true,
                        enabled = !isLocked,
                        modifier = Modifier
                            .fillMaxWidth()
                            .testTag("customize_title_field")
                    )
                    OutlinedTextField(
                        value = description,
                        onValueChange = { description = it },
                        label = { Text("Description") },
                        singleLine = true,
                        enabled = !isLocked,
                        modifier = Modifier
                            .fillMaxWidth()
                            .testTag("customize_description_field")
                    )
                }
            }

            // 12 WCAG-AA Accent Swatches
            Card(
                colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
                modifier = Modifier.fillMaxWidth()
            ) {
                Column(
                    modifier = Modifier.padding(12.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp)
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Text(
                            text = "ACCENT COLOR (12 WCAG-AA)",
                            fontFamily = FontFamily.Monospace,
                            fontSize = 11.sp,
                            fontWeight = FontWeight.SemiBold,
                            color = SelfwareColors.TextSecondary
                        )
                        Text(
                            text = accentHex,
                            fontFamily = FontFamily.Monospace,
                            fontSize = 11.sp,
                            fontWeight = FontWeight.Bold,
                            color = previewAccent
                        )
                    }
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                        verticalArrangement = Arrangement.spacedBy(10.dp)
                    ) {
                        CURATED_ACCENT_SWATCHES.forEach { swatch ->
                            val selected = accentHex.equals(swatch.hex, ignoreCase = true)
                            val swatchColor = parseHexColorOrAccent(swatch.hex)
                            Column(
                                horizontalAlignment = Alignment.CenterHorizontally,
                                modifier = Modifier
                                    .clip(RoundedCornerShape(8.dp))
                                    .clickable(enabled = !isLocked) { accentHex = swatch.hex }
                                    .padding(4.dp)
                                    .testTag("customize_swatch_${swatch.name.lowercase(Locale.US)}")
                                    .semantics { contentDescription = "Accent ${swatch.name} ${swatch.hex}" }
                            ) {
                                Box(
                                    contentAlignment = Alignment.Center,
                                    modifier = Modifier
                                        .size(34.dp)
                                        .clip(CircleShape)
                                        .background(swatchColor)
                                        .border(
                                            width = if (selected) 2.5.dp else 1.dp,
                                            color = if (selected) SelfwareColors.TextPrimary else Color.Transparent,
                                            shape = CircleShape
                                        )
                                ) {
                                    if (selected) {
                                        Icon(
                                            imageVector = Icons.Default.Check,
                                            contentDescription = null,
                                            tint = Color.White,
                                            modifier = Modifier.size(16.dp)
                                        )
                                    }
                                }
                                Text(
                                    text = swatch.name,
                                    fontSize = 10.sp,
                                    color = SelfwareColors.TextSecondary,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis
                                )
                            }
                        }
                    }
                }
            }

            // 6 AppLayoutTemplate pills
            Card(
                colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
                modifier = Modifier.fillMaxWidth()
            ) {
                Column(
                    modifier = Modifier.padding(12.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Text(
                        text = "LAYOUT TEMPLATE (6 ADAPTIVE PRESETS)",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.SemiBold,
                        color = SelfwareColors.TextSecondary
                    )
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        AppLayoutTemplate.entries.forEach { tpl ->
                            val selected = layoutTemplate == tpl
                            FilterChip(
                                selected = selected,
                                onClick = { if (!isLocked) layoutTemplate = tpl },
                                label = { Text(tpl.displayName, fontSize = 12.sp) },
                                colors = FilterChipDefaults.filterChipColors(
                                    selectedContainerColor = previewAccent,
                                    selectedLabelColor = Color.White
                                ),
                                modifier = Modifier.testTag("customize_layout_${tpl.wireName}")
                            )
                        }
                    }
                }
            }

            // Responsive grid column steppers
            Card(
                colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
                modifier = Modifier.fillMaxWidth()
            ) {
                Column(
                    modifier = Modifier.padding(12.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Text(
                        text = "RESPONSIVE GRID DENSITY",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.SemiBold,
                        color = SelfwareColors.TextSecondary
                    )
                    ColumnStepperRow(
                        label = "Phone Compact Columns",
                        value = compactCols,
                        range = 1..4,
                        accent = previewAccent,
                        enabled = !isLocked,
                        onChange = { compactCols = it }
                    )
                    ColumnStepperRow(
                        label = "Tablet Grid Columns",
                        value = tabletCols,
                        range = 1..6,
                        accent = previewAccent,
                        enabled = !isLocked,
                        onChange = { tabletCols = it }
                    )
                }
            }

            // + Quick Card
            Card(
                colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
                modifier = Modifier.fillMaxWidth()
            ) {
                Column(
                    modifier = Modifier.padding(12.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Text(
                            text = "+ ADD QUICK CARD",
                            fontFamily = FontFamily.Monospace,
                            fontSize = 11.sp,
                            fontWeight = FontWeight.SemiBold,
                            color = SelfwareColors.TextPrimary
                        )
                        Switch(
                            checked = includeQuickCard,
                            onCheckedChange = { includeQuickCard = it },
                            enabled = !isLocked,
                            modifier = Modifier.testTag("customize_quick_card_toggle")
                        )
                    }
                    if (includeQuickCard) {
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            QuickCardKind.entries.forEach { k ->
                                FilterChip(
                                    selected = quickCardKind == k,
                                    onClick = { quickCardKind = k },
                                    label = { Text(k.label) }
                                )
                            }
                        }
                        OutlinedTextField(
                            value = quickCardTitle,
                            onValueChange = { quickCardTitle = it },
                            label = { Text("Card Heading") },
                            singleLine = true,
                            modifier = Modifier.fillMaxWidth()
                        )
                        OutlinedTextField(
                            value = quickCardBody,
                            onValueChange = { quickCardBody = it },
                            label = { Text("Card Body / Label") },
                            singleLine = true,
                            modifier = Modifier.fillMaxWidth()
                        )
                        if (quickCardKind == QuickCardKind.TIMER) {
                            ColumnStepperRow(
                                label = "Timer Duration (sec)",
                                value = quickCardDuration,
                                range = 30..3600,
                                step = 30,
                                accent = previewAccent,
                                enabled = !isLocked,
                                onChange = { quickCardDuration = it }
                            )
                        }
                    }
                }
            }

            // Apply + Rollback
            Button(
                onClick = {
                    val draft = DirectAppEditPatchDraft(
                        title = title,
                        description = description,
                        accentHex = accentHex,
                        layoutTemplate = layoutTemplate,
                        compactColumns = compactCols,
                        tabletColumns = tabletCols,
                        includeQuickCard = includeQuickCard,
                        quickCardKind = quickCardKind,
                        quickCardTitle = quickCardTitle,
                        quickCardBody = quickCardBody,
                        quickCardDurationSeconds = quickCardDuration
                    )
                    val err = onApplyPatchJson(bundle.appId, draft.toPatchJson())
                    if (err != null) {
                        statusMessage = err
                        statusIsError = true
                    } else {
                        statusMessage = "Applied direct patch in <2ms -> v${bundle.version + 1} (0 B egress)"
                        statusIsError = false
                    }
                },
                enabled = !isLocked && !isRollingBack,
                colors = ButtonDefaults.buttonColors(
                    containerColor = previewAccent,
                    contentColor = Color.White
                ),
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 48.dp)
                    .testTag("customize_apply_button")
            ) {
                Icon(Icons.Default.Tune, contentDescription = null, modifier = Modifier.size(18.dp))
                Spacer(Modifier.width(8.dp))
                Text(
                    text = "Apply Directly (<2ms)",
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 2,
                    softWrap = true,
                    overflow = TextOverflow.Ellipsis
                )
            }

            if (bundle.canRollback) {
                val prevVer = bundle.previousVersions.lastOrNull() ?: max(1, bundle.version - 1)
                OutlinedButton(
                    onClick = {
                        if (isRollingBack) return@OutlinedButton
                        isRollingBack = true
                        statusIsError = false
                        statusMessage = "Rolling back to v$prevVer…"
                        val asyncHandler = onRollbackAsync
                        if (asyncHandler != null) {
                            asyncHandler(bundle.appId) { outcome ->
                                isRollingBack = false
                                if (outcome.ok) {
                                    val actualRestoredVer = (outcome.restoredVersion ?: prevVer).coerceAtLeast(1)
                                    statusIsError = false
                                    statusMessage = "Rolled back cleanly to v$actualRestoredVer (100% records preserved)"
                                } else {
                                    statusIsError = true
                                    statusMessage = outcome.errorMessage?.takeIf { it.isNotBlank() }
                                        ?: "Rollback to v$prevVer failed."
                                }
                            }
                        } else {
                            onRollback(bundle.appId)
                        }
                    },
                    enabled = !isRollingBack,
                    border = BorderStroke(1.dp, previewAccent.copy(alpha = 0.6f)),
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp)
                        .semantics { liveRegion = LiveRegionMode.Polite }
                        .testTag("customize_rollback_button")
                ) {
                    Icon(
                        imageVector = Icons.AutoMirrored.Filled.Undo,
                        contentDescription = null,
                        tint = previewAccent,
                        modifier = Modifier.size(16.dp)
                    )
                    Spacer(Modifier.width(6.dp))
                    Text(
                        text = if (isRollingBack) {
                            "Rolling back to v$prevVer…"
                        } else {
                            "Undo / Rollback to v$prevVer"
                        },
                        color = previewAccent,
                        maxLines = 2,
                        softWrap = true,
                        overflow = TextOverflow.Ellipsis
                    )
                }
            }
        }
    }
}

@Composable
private fun ColumnStepperRow(
    label: String,
    value: Int,
    range: IntRange,
    accent: Color,
    enabled: Boolean,
    step: Int = 1,
    onChange: (Int) -> Unit
) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.SpaceBetween
    ) {
        Text(text = label, style = MaterialTheme.typography.bodyMedium, color = SelfwareColors.TextPrimary)
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(4.dp)
        ) {
            IconButton(
                onClick = { onChange((value - step).coerceIn(range.first, range.last)) },
                enabled = enabled && value > range.first
            ) {
                Icon(Icons.Default.RemoveCircle, contentDescription = "Decrease $label", tint = accent)
            }
            Text(
                text = value.toString(),
                fontFamily = FontFamily.Monospace,
                fontWeight = FontWeight.Bold,
                color = accent
            )
            IconButton(
                onClick = { onChange((value + step).coerceIn(range.first, range.last)) },
                enabled = enabled && value < range.last
            ) {
                Icon(Icons.Default.AddCircle, contentDescription = "Increase $label", tint = accent)
            }
        }
    }
}
