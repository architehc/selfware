package design.selfware.substrate.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.ExpandLess
import androidx.compose.material.icons.filled.GppBad
import androidx.compose.material.icons.filled.History
import androidx.compose.material.icons.filled.Key
import androidx.compose.material.icons.filled.LocalFireDepartment
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.Memory
import androidx.compose.material.icons.filled.OpenInFull
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Restore
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Shield
import androidx.compose.material.icons.filled.VerifiedUser
import androidx.compose.material.icons.filled.Visibility
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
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
import design.selfware.substrate.bridge.AssistantBurnReceipt
import design.selfware.substrate.bridge.AssistantContextBudgetZone
import design.selfware.substrate.bridge.AssistantResponseEnvelope
import design.selfware.substrate.bridge.AssistantStageTrace
import design.selfware.substrate.bridge.AssistantThreadMode
import design.selfware.substrate.bridge.AssistantThreadState
import design.selfware.substrate.bridge.AssistantTurnOutcome
import design.selfware.substrate.bridge.AssistantTurnRecord
import design.selfware.substrate.bridge.AssistantTurnRequest
import design.selfware.substrate.bridge.AssistantTurnRole
import design.selfware.substrate.bridge.BestIntentionsAssessment
import design.selfware.substrate.bridge.DeepAssistantAndMigrationsState
import design.selfware.substrate.bridge.DeepAssistantDemoPreset
import design.selfware.substrate.bridge.DeepAssistantEngine
import design.selfware.substrate.bridge.DeepAssistantStudioTab
import design.selfware.substrate.bridge.KeyRotationReceiptModel
import design.selfware.substrate.bridge.MeasuredContextSummary
import design.selfware.substrate.bridge.PermissionAvailabilityStatus
import design.selfware.substrate.bridge.PermissionGuideCategory
import design.selfware.substrate.bridge.PlainLanguagePermissionCatalog
import design.selfware.substrate.bridge.PlainLanguagePermissionGuideEntry
import design.selfware.substrate.bridge.QuarantinedArtifactModel
import design.selfware.substrate.bridge.SacredSpaceDisclaimerBridgeModel
import design.selfware.substrate.bridge.SelfwareCoreJni
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import design.selfware.substrate.bridge.VaultMigrationAndRotationEngine
import design.selfware.substrate.bridge.VaultMigrationAndRotationState
import java.util.Locale
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

// High-contrast WCAG AA solid fills (>= 6.3:1 with Color.White)
private val R3CobaltFill = Color(0xFF1D4ED8)  // >= 7.1:1 w/ Color.White
private val R3EmeraldFill = Color(0xFF065F46) // >= 7.8:1 w/ Color.White
private val R3CrimsonFill = Color(0xFFBE123C) // >= 6.3:1 w/ Color.White
private val R3AmberFill = Color(0xFF92400E)   // >= 7.0:1 w/ Color.White
private val R3VioletFill = Color(0xFF4338CA)  // >= 8.3:1 w/ Color.White

private const val ZERO_BYTES_CLOUD_NBSP: String = "$ZERO_BYTES_NBSP Cloud"

// ============================================================================
// Studio #6: Deep Assistant, 16 Plain-Language Permissions & Vault v2 Studio
// Material 3 · >= 48dp targets · RoundedCornerShape(12dp) · >= 700dp 2-col Bento
// fontScale >= 1.5f vertical stacking · FlagSecureEffect on Burnable & Key Recovery
// ============================================================================

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun DeepAssistantAndMigrationsScreen(
    modifier: Modifier = Modifier,
    initialState: DeepAssistantAndMigrationsState = DeepAssistantAndMigrationsState.sampleDeterministicState(),
    onClose: (() -> Unit)? = null,
    client: SelfwareSubstrateClient? = if (SelfwareCoreJni.isLoaded) {
        SelfwareSubstrateClient.activeLiveClientOrNull()
    } else {
        null
    }
) {
    var state by remember { mutableStateOf(initialState) }
    var sacredSpaceDisclaimer by remember {
        mutableStateOf(SacredSpaceDisclaimerBridgeModel.deterministicFallback())
    }
    var livePermissionGuides by remember {
        mutableStateOf<List<PlainLanguagePermissionGuideEntry>?>(null)
    }
    val coroutineScope = rememberCoroutineScope()
    val liveJniActive = SelfwareCoreJni.isLoaded
    val liveClient = if (liveJniActive) client else null
    val updateState: ((DeepAssistantAndMigrationsState) -> DeepAssistantAndMigrationsState) -> Unit = { transform ->
        state = transform(state)
    }
    val density = LocalDensity.current
    val isLargeFont = density.fontScale >= FullPixelSpatialLayout.LARGE_FONT_STACK_THRESHOLD

    LaunchedEffect(liveJniActive, liveClient, state.isSeekerDevice, state.airGapLocked) {
        if (!liveJniActive) {
            sacredSpaceDisclaimer = SacredSpaceDisclaimerBridgeModel.deterministicFallback()
            livePermissionGuides = null
            return@LaunchedEffect
        }
        val seekerSnapshot = state.isSeekerDevice
        val airGapSnapshot = state.airGapLocked
        val vaultSnapshot = state.vaultState
        val (fetchedDisclaimer, fetchedCards, fetchedVault, hydratedThreads) = withContext(Dispatchers.IO) {
            val disc = runCatching {
                liveClient?.sacredSpaceDisclaimer() ?: SelfwareCoreJni.sacredSpaceDisclaimerOrFallback()
            }.getOrElse {
                SacredSpaceDisclaimerBridgeModel.deterministicFallback()
            }
            val cards = liveClient?.let { activeClient ->
                runCatching {
                    activeClient.permissionCards(
                        isSeekerDevice = seekerSnapshot,
                        airGapLocked = airGapSnapshot
                    )
                }.getOrNull()
            }
            val vault = liveClient?.let { activeClient ->
                runCatching { activeClient.vaultMigrationStatus(vaultSnapshot) }.getOrNull()
            }
            val encThreads = linkedMapOf<String, AssistantThreadState>()
            val burnThreads = linkedMapOf<String, AssistantThreadState>()
            if (liveClient != null) {
                val listed = runCatching { liveClient.assistantThread(op = "list") }.getOrNull()
                listed?.threads.orEmpty().forEach { summary ->
                    val detail = runCatching {
                        liveClient.assistantThread(
                            op = "get",
                            threadId = summary.threadId,
                            mode = summary.mode
                        ).thread
                    }.getOrNull()
                    if (detail != null) {
                        when (detail.mode) {
                            AssistantThreadMode.ENCRYPTED_VAULT -> encThreads[detail.threadId] = detail
                            AssistantThreadMode.BURNABLE -> burnThreads[detail.threadId] = detail
                        }
                    }
                }
            }
            LiveStudioHydrationSnapshot(
                disclaimer = disc,
                permissionGuides = cards,
                vaultState = vault,
                threads = encThreads to burnThreads
            )
        }
        sacredSpaceDisclaimer = fetchedDisclaimer
        if (fetchedCards != null) {
            livePermissionGuides = fetchedCards
        }
        if (fetchedVault != null || hydratedThreads.first.isNotEmpty() || hydratedThreads.second.isNotEmpty()) {
            updateState { latest ->
                val mergedSession = latest.assistantSession.copy(
                    encryptedThreads = if (hydratedThreads.first.isNotEmpty()) {
                        latest.assistantSession.encryptedThreads + hydratedThreads.first
                    } else {
                        latest.assistantSession.encryptedThreads
                    },
                    burnableThreads = if (hydratedThreads.second.isNotEmpty()) {
                        latest.assistantSession.burnableThreads + hydratedThreads.second
                    } else {
                        latest.assistantSession.burnableThreads
                    }
                )
                latest.copy(
                    assistantSession = mergedSession,
                    vaultState = fetchedVault ?: latest.vaultState
                )
            }
        }
    }

    // Hardware screenshot / Recents protection whenever viewing Burnable Confidant or Key Rotation recovery.
    // On ON_PAUSE/ON_STOP, also zeroizes active Burnable RAM turns (1:1 with Rust BACKGROUND lifecycle).
    FlagSecureEffect(
        enabled = state.shouldEnableFlagSecure,
        onPauseMask = {
            val hadLocalTurns = state.assistantSession.totalBurnableRamTurns > 0
            var localZeroizedCount = 0
            if (hadLocalTurns) {
                val (burnedSession, receipt) = DeepAssistantEngine.burnThread(
                    session = state.assistantSession,
                    threadId = null
                )
                localZeroizedCount = receipt.ramTurnsZeroized
                state = state.copy(
                    assistantSession = burnedSession,
                    statusBanner = "Auto-burned ${receipt.ramTurnsZeroized} RAM turn(s) on pause (FLAG_SECURE · $ZERO_BYTES_NBSP disk)."
                )
            }
            if (liveJniActive && liveClient != null &&
                (hadLocalTurns || state.assistantSession.activeMode == AssistantThreadMode.BURNABLE)
            ) {
                val capturedLocalZeroized = localZeroizedCount
                coroutineScope.launch {
                    val liveReceipt = withContext(Dispatchers.IO) {
                        runCatching { liveClient.assistantBurnThread(threadId = null) }.getOrNull()
                    }
                    if (liveReceipt != null) {
                        val totalZeroized = maxOf(capturedLocalZeroized, liveReceipt.ramTurnsZeroized)
                        if (totalZeroized > 0 || liveReceipt.burnedThreads > 0) {
                            updateState { latest ->
                                val mergedReceipt = liveReceipt.copy(
                                    burned = true,
                                    ramTurnsZeroized = totalZeroized
                                )
                                latest.copy(
                                    assistantSession = latest.assistantSession.copy(
                                        burnableThreads = emptyMap(),
                                        lastBurnReceipt = mergedReceipt
                                    ),
                                    statusBanner = "Auto-burned $totalZeroized RAM turn(s) on pause via Rust FFI (FLAG_SECURE · $ZERO_BYTES_NBSP disk)."
                                )
                            }
                        }
                    }
                }
            }
        }
    )

    BoxWithConstraints(
        modifier = modifier
            .fillMaxSize()
            .background(SelfwareColors.Canvas)
            .safeDrawingPadding()
            .testTag("deep_assistant_migrations_screen")
    ) {
        val isWideBento = FullPixelSpatialLayout.shouldUseDualPaneBento(
            availableWidthDp = maxWidth.value,
            fontScale = density.fontScale
        )
        val pixelBudget = FullPixelSpatialLayout.computeStudioPixelBudget(
            viewportHeightDp = maxHeight.value,
            isChromeCollapsed = state.isChromeCollapsed
        )

        Column(modifier = Modifier.fillMaxSize()) {
            if (!state.isChromeCollapsed) {
                R3StudioHeader(
                    state = state,
                    isLargeFont = isLargeFont,
                    onSelectTab = { nextTab -> state = state.copy(selectedTab = nextTab) },
                    onClose = onClose
                )
                HorizontalDivider(color = SelfwareColors.Hairline, thickness = 1.dp)
            }

            Column(
                modifier = Modifier
                    .weight(1f)
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState())
                    .padding(horizontal = 12.dp, vertical = 12.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp)
            ) {
                if (state.shouldEnableFlagSecure) {
                    R3FlagSecureBanner(
                        reason = if (state.selectedTab == DeepAssistantStudioTab.DEEP_ASSISTANT) {
                            "FLAG_SECURE active for Burnable RAM-Only Confidant — screenshots, screen recording, and Recents thumbnails are blocked; RAM auto-zeroizes on pause."
                        } else {
                            "FLAG_SECURE active for Vault Key Rotation & Recovery — screenshots and Recents captures are blocked while StrongBox epoch state is open."
                        }
                    )
                }

                state.statusBanner?.let { banner ->
                    R3StatusBannerCard(
                        text = banner,
                        isBlocked = state.selectedTab == DeepAssistantStudioTab.DEEP_ASSISTANT &&
                            state.assistantSession.lastEnvelope?.bestIntentions?.blocked == true ||
                            state.selectedTab == DeepAssistantStudioTab.VAULT_MIGRATIONS &&
                            state.vaultState.health.downgradeBlocked
                    )
                }

                R3SacredSpaceDisclaimerCard(
                    disclaimer = sacredSpaceDisclaimer,
                    isLargeFont = isLargeFont
                )

                when (state.selectedTab) {
                    DeepAssistantStudioTab.DEEP_ASSISTANT -> DeepAssistantTabContent(
                        state = state,
                        isWideBento = isWideBento,
                        isLargeFont = isLargeFont,
                        liveClient = liveClient,
                        onUpdateState = updateState
                    )
                    DeepAssistantStudioTab.PERMISSIONS_16 -> PlainLanguagePermissionsTabContent(
                        state = state,
                        isWideBento = isWideBento,
                        isLargeFont = isLargeFont,
                        liveClient = liveClient,
                        livePermissionGuides = livePermissionGuides,
                        onStateChange = { next -> updateState { next } }
                    )
                    DeepAssistantStudioTab.VAULT_MIGRATIONS -> VaultMigrationsAndKeyRotationTabContent(
                        state = state,
                        isWideBento = isWideBento,
                        isLargeFont = isLargeFont,
                        liveClient = liveClient,
                        onUpdateState = updateState
                    )
                }
            }

            R3StudioThumbCapsuleBar(
                state = state,
                pixelBudget = pixelBudget,
                onToggleChrome = { state = state.copy(isChromeCollapsed = !state.isChromeCollapsed) },
                onClose = onClose
            )
        }
    }
}

private data class LiveStudioHydrationSnapshot(
    val disclaimer: SacredSpaceDisclaimerBridgeModel,
    val permissionGuides: List<PlainLanguagePermissionGuideEntry>?,
    val vaultState: VaultMigrationAndRotationState?,
    val threads: Pair<Map<String, AssistantThreadState>, Map<String, AssistantThreadState>>
)

@Composable
private fun R3SacredSpaceDisclaimerCard(
    disclaimer: SacredSpaceDisclaimerBridgeModel,
    isLargeFont: Boolean
) {
    Surface(
        color = SelfwareColors.Panel,
        shape = RoundedCornerShape(12.dp),
        border = BorderStroke(1.dp, SelfwareColors.Hairline),
        modifier = Modifier
            .fillMaxWidth()
            .testTag("r3_sacred_space_disclaimer_card")
    ) {
        Column(
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp)
        ) {
            if (isLargeFont) {
                Text(
                    text = disclaimer.headline,
                    style = MaterialTheme.typography.labelLarge,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextPrimary
                )
                HonestStatusBadge(
                    label = if (disclaimer.verifiedViaRustJni) "SACRED-SPACE FFI LIVE" else "OFFLINE DETERMINISTIC",
                    level = if (disclaimer.verifiedViaRustJni) HonestStatusLevel.VERIFIED else HonestStatusLevel.INFO
                )
            } else {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween
                ) {
                    Text(
                        text = disclaimer.headline,
                        style = MaterialTheme.typography.labelLarge,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextPrimary,
                        modifier = Modifier.weight(1f)
                    )
                    Spacer(modifier = Modifier.size(8.dp))
                    HonestStatusBadge(
                        label = if (disclaimer.verifiedViaRustJni) "SACRED-SPACE FFI LIVE" else "OFFLINE DETERMINISTIC",
                        level = if (disclaimer.verifiedViaRustJni) HonestStatusLevel.VERIFIED else HonestStatusLevel.INFO
                    )
                }
            }
            Text(
                text = ltrToken(disclaimer.nonAdvisoryNotice),
                style = MaterialTheme.typography.bodySmall,
                color = SelfwareColors.TextSecondary,
                softWrap = true
            )
        }
    }
}

private fun studioTabIcon(tab: DeepAssistantStudioTab): ImageVector = when (tab) {
    DeepAssistantStudioTab.DEEP_ASSISTANT -> Icons.Default.VerifiedUser
    DeepAssistantStudioTab.PERMISSIONS_16 -> Icons.Default.Shield
    DeepAssistantStudioTab.VAULT_MIGRATIONS -> Icons.Default.Key
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun R3StudioHeader(
    state: DeepAssistantAndMigrationsState,
    isLargeFont: Boolean,
    onSelectTab: (DeepAssistantStudioTab) -> Unit,
    onClose: (() -> Unit)?
) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(SelfwareColors.Panel)
            .padding(horizontal = 12.dp, vertical = 10.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp)
    ) {
        if (isLargeFont) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween
            ) {
                Text(
                    text = "Deep Assistant, Permissions & Vault",
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextPrimary,
                    modifier = Modifier
                        .weight(1f)
                        .semantics { heading() }
                )
                if (onClose != null) {
                    IconButton(
                        onClick = onClose,
                        modifier = Modifier
                            .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                            .testTag("r3_studio_close_btn")
                            .semantics { contentDescription = "Close Deep Assistant, Permissions and Vault Studio" }
                    ) {
                        Icon(Icons.Default.Close, contentDescription = null, tint = SelfwareColors.TextSecondary)
                    }
                }
            }
            Text(
                text = ltrToken("R1–R3 · <= 600 tok · Burnable RAM · 16 Guides · VaultManifest v2 · $ZERO_BYTES_CLOUD_NBSP"),
                fontFamily = FontFamily.Monospace,
                fontSize = 11.sp,
                color = SelfwareColors.TextMuted
            )
            HonestStatusBadge(ZERO_BYTES_CLOUD_NBSP, HonestStatusLevel.VERIFIED)
        } else {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(
                        text = "Deep Assistant, Permissions & Vault",
                        style = MaterialTheme.typography.titleMedium,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextPrimary,
                        modifier = Modifier.semantics { heading() }
                    )
                    Text(
                        text = ltrToken("R1–R3 · <= 600 tok · Burnable RAM · 16 Guides · Vault v2"),
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        color = SelfwareColors.TextMuted
                    )
                }
                HonestStatusBadge(ZERO_BYTES_CLOUD_NBSP, HonestStatusLevel.VERIFIED)
                if (onClose != null) {
                    IconButton(
                        onClick = onClose,
                        modifier = Modifier
                            .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                            .testTag("r3_studio_close_btn")
                            .semantics { contentDescription = "Close Deep Assistant, Permissions and Vault Studio" }
                    ) {
                        Icon(Icons.Default.Close, contentDescription = null, tint = SelfwareColors.TextSecondary)
                    }
                }
            }
        }

        FlowRow(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            DeepAssistantStudioTab.entries.forEach { tab ->
                val isSelected = state.selectedTab == tab
                Surface(
                    color = if (isSelected) R3CobaltFill else SelfwareColors.PanelAlt,
                    shape = RoundedCornerShape(12.dp),
                    border = BorderStroke(
                        if (isSelected) 1.5.dp else 1.dp,
                        if (isSelected) R3CobaltFill else SelfwareColors.Hairline
                    ),
                    modifier = Modifier
                        .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                        .clip(RoundedCornerShape(12.dp))
                        .testTag("r3_tab_${tab.id}")
                        .semantics {
                            role = Role.Tab
                            selected = isSelected
                            contentDescription = tab.fullTitle
                        }
                        .clickable { onSelectTab(tab) }
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        Icon(
                            imageVector = studioTabIcon(tab),
                            contentDescription = null,
                            tint = if (isSelected) Color.White else SelfwareColors.TextSecondary,
                            modifier = Modifier.size(18.dp)
                        )
                        Text(
                            text = tab.title,
                            style = MaterialTheme.typography.labelLarge,
                            fontWeight = FontWeight.SemiBold,
                            color = if (isSelected) Color.White else SelfwareColors.TextPrimary,
                            maxLines = 2,
                            softWrap = true
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun R3FlagSecureBanner(reason: String) {
    Surface(
        color = R3VioletFill.copy(alpha = if (SelfwareColors.IsDark) 0.24f else 0.10f),
        shape = RoundedCornerShape(12.dp),
        border = BorderStroke(1.dp, R3VioletFill.copy(alpha = 0.55f)),
        modifier = Modifier
            .fillMaxWidth()
            .testTag("r3_flag_secure_banner")
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            Icon(
                imageVector = Icons.Default.Lock,
                contentDescription = null,
                tint = if (SelfwareColors.IsDark) Color(0xFFA5B4FC) else R3VioletFill,
                modifier = Modifier.size(20.dp)
            )
            Text(
                text = reason,
                style = MaterialTheme.typography.bodySmall,
                color = SelfwareColors.TextPrimary,
                softWrap = true
            )
        }
    }
}

@Composable
private fun R3StatusBannerCard(text: String, isBlocked: Boolean) {
    val accent = if (isBlocked) SelfwareColors.StatusBlocked else SelfwareColors.StatusVerified
    Surface(
        color = accent.copy(alpha = if (SelfwareColors.IsDark) 0.16f else 0.08f),
        shape = RoundedCornerShape(12.dp),
        border = BorderStroke(1.dp, accent.copy(alpha = 0.45f)),
        modifier = Modifier
            .fillMaxWidth()
            .testTag("r3_status_banner")
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            Icon(
                imageVector = if (isBlocked) Icons.Default.GppBad else Icons.Default.CheckCircle,
                contentDescription = null,
                tint = accent,
                modifier = Modifier.size(18.dp)
            )
            Text(
                text = ltrToken(text),
                style = MaterialTheme.typography.bodySmall,
                color = SelfwareColors.TextPrimary,
                softWrap = true
            )
        }
    }
}

@Composable
private fun R3StudioThumbCapsuleBar(
    state: DeepAssistantAndMigrationsState,
    pixelBudget: StudioPixelBudget,
    onToggleChrome: () -> Unit,
    onClose: (() -> Unit)?
) {
    val pct = (pixelBudget.canvasHeightRatio * 100f).toInt()
    Surface(
        color = SelfwareColors.Panel,
        border = BorderStroke(1.dp, SelfwareColors.Hairline),
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 48.dp)
            .testTag("r3_thumb_capsule")
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 12.dp, vertical = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            Surface(
                color = SelfwareColors.PanelAlt,
                shape = RoundedCornerShape(12.dp),
                border = BorderStroke(1.dp, SelfwareColors.Hairline),
                modifier = Modifier
                    .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                    .clip(RoundedCornerShape(12.dp))
                    .testTag("r3_toggle_chrome_btn")
                    .clickable(onClick = onToggleChrome)
            ) {
                Row(
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Icon(
                        imageVector = if (state.isChromeCollapsed) Icons.Default.OpenInFull else Icons.Default.ExpandLess,
                        contentDescription = null,
                        tint = SelfwareColors.Accent,
                        modifier = Modifier.size(18.dp)
                    )
                    Text(
                        text = ltrToken(if (state.isChromeCollapsed) "Expand ($pct%)" else "Full-Pixel ($pct%)"),
                        style = MaterialTheme.typography.labelMedium,
                        color = SelfwareColors.TextPrimary,
                        fontWeight = FontWeight.SemiBold
                    )
                }
            }
            Spacer(modifier = Modifier.weight(1f))
            HonestStatusBadge(
                label = if (state.shouldEnableFlagSecure) "FLAG_SECURE · $ZERO_BYTES_NBSP" else ZERO_BYTES_CLOUD_NBSP,
                level = HonestStatusLevel.VERIFIED
            )
            if (onClose != null && state.isChromeCollapsed) {
                IconButton(
                    onClick = onClose,
                    modifier = Modifier.sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                ) {
                    Icon(Icons.Default.Close, contentDescription = "Close Studio", tint = SelfwareColors.TextSecondary)
                }
            }
        }
    }
}

// ============================================================================
// TAB 1: Deep Assistant (Encrypted vs Burnable Confidant, <= 600-tok, Best-Intentions)
// ============================================================================

@Composable
private fun DeepAssistantTabContent(
    state: DeepAssistantAndMigrationsState,
    isWideBento: Boolean,
    isLargeFont: Boolean,
    liveClient: SelfwareSubstrateClient?,
    onUpdateState: ((DeepAssistantAndMigrationsState) -> DeepAssistantAndMigrationsState) -> Unit
) {
    val coroutineScope = rememberCoroutineScope()
    val applyTurnOutcome: (AssistantTurnOutcome, AssistantThreadMode) -> Unit = { outcome, mode ->
        when (outcome) {
            is AssistantTurnOutcome.Success -> {
                val env = outcome.envelope
                val msg = when {
                    env.bestIntentions.blocked -> "Fail-closed guardrail blocked unsafe turn ($ZERO_BYTES_CLOUD_NBSP)."
                    env.bestIntentions.requiresExplicitConfirmation -> "Explicit confirmation card surfaced before gated action."
                    mode == AssistantThreadMode.BURNABLE -> "Burnable RAM-only turn recorded ($ZERO_BYTES_NBSP disk · FLAG_SECURE active)."
                    else -> "Turn #${env.turnIndex} verified (${env.contextBudget.summaryTokenLabel} · $ZERO_BYTES_CLOUD_NBSP)."
                }
                onUpdateState { latest ->
                    latest.copy(
                        assistantSession = outcome.updatedSession,
                        composerText = "",
                        statusBanner = msg
                    )
                }
            }
            is AssistantTurnOutcome.Rejected -> {
                onUpdateState { latest ->
                    latest.copy(
                        assistantSession = latest.assistantSession.copy(
                            activeMode = mode,
                            lastError = outcome.message
                        ),
                        statusBanner = outcome.message
                    )
                }
            }
        }
    }

    val submitTurn: (String, AssistantThreadMode, Boolean) -> Unit = { promptText, mode, confirmed ->
        val targetThreadId = when (mode) {
            AssistantThreadMode.ENCRYPTED_VAULT -> state.assistantSession.activeEncryptedThreadId
            AssistantThreadMode.BURNABLE -> state.assistantSession.activeBurnableThreadId
        }
        val sessionWithMode = state.assistantSession.copy(activeMode = mode)
        val turnRequest = AssistantTurnRequest(
            threadId = targetThreadId,
            mode = mode,
            prompt = promptText,
            userConfirmed = confirmed
        )
        if (SelfwareCoreJni.isLoaded && liveClient != null) {
            val seekerNow = state.isSeekerDevice
            val airGapNow = state.airGapLocked
            coroutineScope.launch {
                val outcome = withContext(Dispatchers.IO) {
                    runCatching {
                        liveClient.assistantTurn(
                            request = turnRequest,
                            session = sessionWithMode
                        )
                    }.getOrElse {
                        DeepAssistantEngine.executeTurn(
                            session = sessionWithMode,
                            request = turnRequest,
                            isSeekerDevice = seekerNow,
                            airGapLocked = airGapNow
                        )
                    }
                }
                applyTurnOutcome(outcome, mode)
            }
        } else {
            val outcome = DeepAssistantEngine.executeTurn(
                session = sessionWithMode,
                request = turnRequest,
                isSeekerDevice = state.isSeekerDevice,
                airGapLocked = state.airGapLocked
            )
            applyTurnOutcome(outcome, mode)
        }
    }

    val burnNow: () -> Unit = {
        val (burnedSession, localReceipt) = DeepAssistantEngine.burnThread(
            session = state.assistantSession,
            threadId = null
        )
        onUpdateState { latest ->
            latest.copy(
                assistantSession = burnedSession,
                statusBanner = "Burned & zeroized ${localReceipt.ramTurnsZeroized} RAM turn(s) across ${localReceipt.burnedThreads} burnable thread(s) (KV zeroized · $ZERO_BYTES_CLOUD_NBSP)."
            )
        }
        if (SelfwareCoreJni.isLoaded && liveClient != null) {
            coroutineScope.launch {
                val liveReceipt = withContext(Dispatchers.IO) {
                    runCatching { liveClient.assistantBurnThread(threadId = null) }.getOrNull()
                }
                if (liveReceipt != null) {
                    val mergedZeroized = maxOf(localReceipt.ramTurnsZeroized, liveReceipt.ramTurnsZeroized)
                    val mergedThreads = maxOf(localReceipt.burnedThreads, liveReceipt.burnedThreads)
                    val mergedReceipt = liveReceipt.copy(
                        burned = localReceipt.burned || liveReceipt.burned,
                        burnedThreads = mergedThreads,
                        ramTurnsZeroized = mergedZeroized
                    )
                    onUpdateState { latest ->
                        latest.copy(
                            assistantSession = latest.assistantSession.copy(
                                burnableThreads = emptyMap(),
                                lastBurnReceipt = mergedReceipt
                            ),
                            statusBanner = "Burned & zeroized $mergedZeroized RAM turn(s) across $mergedThreads burnable thread(s) via Rust FFI (KV zeroized · $ZERO_BYTES_CLOUD_NBSP)."
                        )
                    }
                }
            }
        }
    }

    val selectThreadMode: (AssistantThreadMode) -> Unit = { mode ->
        val targetThreadId = when (mode) {
            AssistantThreadMode.ENCRYPTED_VAULT -> state.assistantSession.activeEncryptedThreadId
            AssistantThreadMode.BURNABLE -> state.assistantSession.activeBurnableThreadId
        }
        onUpdateState { latest ->
            latest.copy(
                assistantSession = latest.assistantSession.copy(activeMode = mode),
                statusBanner = if (mode == AssistantThreadMode.BURNABLE) {
                    "Switched to Burnable RAM-Only Confidant ($ZERO_BYTES_NBSP disk · FLAG_SECURE ON)."
                } else {
                    "Switched to Encrypted Vault thread (${latest.assistantSession.activeEncryptedThreadId})."
                }
            )
        }
        if (SelfwareCoreJni.isLoaded && liveClient != null) {
            coroutineScope.launch {
                val syncedThread = withContext(Dispatchers.IO) {
                    runCatching {
                        liveClient.assistantThread(
                            op = "get",
                            threadId = targetThreadId,
                            mode = mode
                        ).thread
                    }.getOrNull()
                }
                if (syncedThread != null) {
                    onUpdateState { latest ->
                        val nextSession = when (mode) {
                            AssistantThreadMode.ENCRYPTED_VAULT -> latest.assistantSession.copy(
                                encryptedThreads = latest.assistantSession.encryptedThreads +
                                    (syncedThread.threadId to syncedThread)
                            )
                            AssistantThreadMode.BURNABLE -> latest.assistantSession.copy(
                                burnableThreads = latest.assistantSession.burnableThreads +
                                    (syncedThread.threadId to syncedThread)
                            )
                        }
                        latest.copy(assistantSession = nextSession)
                    }
                }
            }
        }
    }

    if (isWideBento) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.Top
        ) {
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(12.dp)
            ) {
                DeepAssistantModeAndBurnCard(
                    state = state,
                    isLargeFont = isLargeFont,
                    onSelectMode = selectThreadMode,
                    onBurnNow = burnNow
                )
                MeasuredTokenBudgetCard(
                    budget = state.assistantSession.lastEnvelope?.contextBudget ?: MeasuredContextSummary(
                        usedTokens = 42,
                        zone = AssistantContextBudgetZone.LFM3_SWEET_SPOT,
                        withinLfm3SweetSpot = true
                    ),
                    isLargeFont = isLargeFont
                )
                DeepAssistantComposerCard(
                    state = state,
                    isLargeFont = isLargeFont,
                    onComposerChange = { text -> onUpdateState { latest -> latest.copy(composerText = text) } },
                    onSelectPreset = { preset ->
                        submitTurn(preset.prompt, preset.recommendedMode, false)
                    },
                    onSend = { confirmed ->
                        submitTurn(state.composerText, state.assistantSession.activeMode, confirmed)
                    }
                )
                DeepAssistantTranscriptCard(
                    turns = state.assistantSession.activeThread?.turns.orEmpty(),
                    mode = state.assistantSession.activeMode,
                    diskBytes = state.assistantSession.activeThread?.diskBytesWritten ?: 0L,
                    isLargeFont = isLargeFont
                )
            }
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(12.dp)
            ) {
                state.assistantSession.lastEnvelope?.let { env ->
                    BestIntentionsVerdictCard(
                        envelope = env,
                        isLargeFont = isLargeFont,
                        onConfirmGatedAction = {
                            val lastPrompt = state.assistantSession.activeThread?.turns
                                ?.lastOrNull { it.role == AssistantTurnRole.USER }?.content
                                ?: DeepAssistantDemoPreset.HARDWARE_CONFIRM_GATE.prompt
                            submitTurn(lastPrompt, env.mode, true)
                        },
                        onSelectJepaChip = { chipText ->
                            if (chipText.contains("Burn", ignoreCase = true)) {
                                burnNow()
                            } else if (chipText.contains("16 Plain-Language", ignoreCase = true)) {
                                onUpdateState { latest -> latest.copy(selectedTab = DeepAssistantStudioTab.PERMISSIONS_16) }
                            } else if (chipText.contains("VaultManifest", ignoreCase = true)) {
                                onUpdateState { latest -> latest.copy(selectedTab = DeepAssistantStudioTab.VAULT_MIGRATIONS) }
                            } else {
                                onUpdateState { latest -> latest.copy(composerText = chipText) }
                            }
                        }
                    )
                    EightStagePipelineTraceCard(traces = env.stageTrace)
                }
                state.assistantSession.lastBurnReceipt?.let { receipt ->
                    BurnReceiptCard(receipt = receipt)
                }
            }
        }
    } else {
        DeepAssistantModeAndBurnCard(
            state = state,
            isLargeFont = isLargeFont,
            onSelectMode = selectThreadMode,
            onBurnNow = burnNow
        )
        MeasuredTokenBudgetCard(
            budget = state.assistantSession.lastEnvelope?.contextBudget ?: MeasuredContextSummary(
                usedTokens = 42,
                zone = AssistantContextBudgetZone.LFM3_SWEET_SPOT,
                withinLfm3SweetSpot = true
            ),
            isLargeFont = isLargeFont
        )
        DeepAssistantComposerCard(
            state = state,
            isLargeFont = isLargeFont,
            onComposerChange = { text -> onUpdateState { latest -> latest.copy(composerText = text) } },
            onSelectPreset = { preset ->
                submitTurn(preset.prompt, preset.recommendedMode, false)
            },
            onSend = { confirmed ->
                submitTurn(state.composerText, state.assistantSession.activeMode, confirmed)
            }
        )
        state.assistantSession.lastEnvelope?.let { env ->
            BestIntentionsVerdictCard(
                envelope = env,
                isLargeFont = isLargeFont,
                onConfirmGatedAction = {
                    val lastPrompt = state.assistantSession.activeThread?.turns
                        ?.lastOrNull { it.role == AssistantTurnRole.USER }?.content
                        ?: DeepAssistantDemoPreset.HARDWARE_CONFIRM_GATE.prompt
                    submitTurn(lastPrompt, env.mode, true)
                },
                onSelectJepaChip = { chipText ->
                    if (chipText.contains("Burn", ignoreCase = true)) {
                        burnNow()
                    } else if (chipText.contains("16 Plain-Language", ignoreCase = true)) {
                        onUpdateState { latest -> latest.copy(selectedTab = DeepAssistantStudioTab.PERMISSIONS_16) }
                    } else if (chipText.contains("VaultManifest", ignoreCase = true)) {
                        onUpdateState { latest -> latest.copy(selectedTab = DeepAssistantStudioTab.VAULT_MIGRATIONS) }
                    } else {
                        onUpdateState { latest -> latest.copy(composerText = chipText) }
                    }
                }
            )
            EightStagePipelineTraceCard(traces = env.stageTrace)
        }
        DeepAssistantTranscriptCard(
            turns = state.assistantSession.activeThread?.turns.orEmpty(),
            mode = state.assistantSession.activeMode,
            diskBytes = state.assistantSession.activeThread?.diskBytesWritten ?: 0L,
            isLargeFont = isLargeFont
        )
        state.assistantSession.lastBurnReceipt?.let { receipt ->
            BurnReceiptCard(receipt = receipt)
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun DeepAssistantModeAndBurnCard(
    state: DeepAssistantAndMigrationsState,
    isLargeFont: Boolean,
    onSelectMode: (AssistantThreadMode) -> Unit,
    onBurnNow: () -> Unit
) {
    val activeMode = state.assistantSession.activeMode
    Card(
        colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
        border = BorderStroke(
            1.dp,
            if (activeMode == AssistantThreadMode.BURNABLE) R3CrimsonFill.copy(alpha = 0.55f) else SelfwareColors.Hairline
        ),
        shape = RoundedCornerShape(14.dp),
        modifier = Modifier
            .fillMaxWidth()
            .testTag("deep_assistant_mode_card")
    ) {
        Column(
            modifier = Modifier.padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            if (isLargeFont) {
                Text(
                    text = "Thread Confidentiality Mode",
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextPrimary
                )
                HonestStatusBadge(
                    label = if (activeMode == AssistantThreadMode.BURNABLE) "RAM-ONLY · $ZERO_BYTES_NBSP DISK" else "SWMV v1 · AES-256-GCM",
                    level = if (activeMode == AssistantThreadMode.BURNABLE) HonestStatusLevel.PARTIAL else HonestStatusLevel.VERIFIED
                )
            } else {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween
                ) {
                    Text(
                        text = "Thread Confidentiality Mode",
                        style = MaterialTheme.typography.titleSmall,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextPrimary
                    )
                    HonestStatusBadge(
                        label = if (activeMode == AssistantThreadMode.BURNABLE) "RAM-ONLY · $ZERO_BYTES_NBSP DISK" else "SWMV v1 · AES-256-GCM",
                        level = if (activeMode == AssistantThreadMode.BURNABLE) HonestStatusLevel.PARTIAL else HonestStatusLevel.VERIFIED
                    )
                }
            }

            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                AssistantThreadMode.entries.forEach { mode ->
                    val selectedNow = activeMode == mode
                    val fill = if (mode == AssistantThreadMode.BURNABLE) R3VioletFill else R3CobaltFill
                    Surface(
                        color = if (selectedNow) fill else SelfwareColors.PanelAlt,
                        shape = RoundedCornerShape(12.dp),
                        border = BorderStroke(1.dp, if (selectedNow) fill else SelfwareColors.Hairline),
                        modifier = Modifier
                            .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                            .clip(RoundedCornerShape(12.dp))
                            .testTag("assistant_mode_${mode.wireValue}")
                            .semantics {
                                role = Role.RadioButton
                                selected = selectedNow
                            }
                            .clickable { onSelectMode(mode) }
                    ) {
                        Column(
                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                            verticalArrangement = Arrangement.spacedBy(2.dp)
                        ) {
                            Text(
                                text = mode.displayTitle,
                                style = MaterialTheme.typography.labelLarge,
                                fontWeight = FontWeight.SemiBold,
                                color = if (selectedNow) Color.White else SelfwareColors.TextPrimary
                            )
                            Text(
                                text = ltrToken(mode.subtitle),
                                style = MaterialTheme.typography.bodySmall,
                                color = if (selectedNow) Color.White.copy(alpha = 0.88f) else SelfwareColors.TextSecondary
                            )
                        }
                    }
                }
            }

            // 1-Tap Burn & Zeroize button
            Button(
                onClick = onBurnNow,
                colors = ButtonDefaults.buttonColors(
                    containerColor = R3CrimsonFill,
                    contentColor = Color.White
                ),
                shape = RoundedCornerShape(12.dp),
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 48.dp)
                    .testTag("deep_assistant_burn_btn")
            ) {
                Icon(
                    imageVector = Icons.Default.LocalFireDepartment,
                    contentDescription = null,
                    modifier = Modifier.size(18.dp)
                )
                Spacer(modifier = Modifier.size(8.dp))
                Text(
                    text = ltrToken("1-Tap Burn & Zeroize RAM (${state.assistantSession.totalBurnableRamTurns} turns)"),
                    fontWeight = FontWeight.SemiBold
                )
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun MeasuredTokenBudgetCard(
    budget: MeasuredContextSummary,
    isLargeFont: Boolean
) {
    Card(
        colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
        border = BorderStroke(1.dp, SelfwareColors.Hairline),
        shape = RoundedCornerShape(14.dp),
        modifier = Modifier
            .fillMaxWidth()
            .testTag("deep_assistant_token_meter_card")
    ) {
        Column(
            modifier = Modifier.padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            if (isLargeFont) {
                Text(
                    text = "Measured Working-Memory Meter",
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextPrimary
                )
                HonestStatusBadge(
                    label = budget.zone.badgeLabel,
                    level = if (budget.withinLfm3SweetSpot) HonestStatusLevel.VERIFIED else HonestStatusLevel.PARTIAL
                )
            } else {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween
                ) {
                    Text(
                        text = "Measured Working-Memory Meter",
                        style = MaterialTheme.typography.titleSmall,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextPrimary
                    )
                    HonestStatusBadge(
                        label = budget.zone.badgeLabel,
                        level = if (budget.withinLfm3SweetSpot) HonestStatusLevel.VERIFIED else HonestStatusLevel.PARTIAL
                    )
                }
            }

            LinearProgressIndicator(
                progress = { budget.sweetSpotUtilizationFraction },
                color = if (budget.withinLfm3SweetSpot) SelfwareColors.StatusVerified else SelfwareColors.StatusPartial,
                trackColor = SelfwareColors.PanelAlt,
                modifier = Modifier
                    .fillMaxWidth()
                    .height(8.dp)
                    .clip(RoundedCornerShape(6.dp))
            )

            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                HonestStatusBadge(
                    label = ltrToken("${budget.usedTokens} / ${budget.sweetSpotTokens} tok"),
                    level = HonestStatusLevel.INFO
                )
                HonestStatusBadge(
                    label = ltrToken("Ceiling ${budget.globalCeilingTokens} tok"),
                    level = HonestStatusLevel.INFO
                )
                HonestStatusBadge(
                    label = ltrToken("Excluded Secrets: ${budget.excludedDeniedSecrets}"),
                    level = HonestStatusLevel.VERIFIED
                )
                HonestStatusBadge(
                    label = ltrToken("Excluded Burnable: ${budget.excludedEphemeralSources}"),
                    level = HonestStatusLevel.VERIFIED
                )
            }

            Text(
                text = ltrToken("pref=${budget.prefWireTag} · Sources: ${budget.includedSources.size} · Untrusted Quarantined: ${budget.excludedUntrustedBlocks}"),
                fontFamily = FontFamily.Monospace,
                fontSize = 11.sp,
                color = SelfwareColors.TextSecondary
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun DeepAssistantComposerCard(
    state: DeepAssistantAndMigrationsState,
    isLargeFont: Boolean,
    onComposerChange: (String) -> Unit,
    onSelectPreset: (DeepAssistantDemoPreset) -> Unit,
    onSend: (Boolean) -> Unit
) {
    Card(
        colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
        border = BorderStroke(1.dp, SelfwareColors.Hairline),
        shape = RoundedCornerShape(14.dp),
        modifier = Modifier
            .fillMaxWidth()
            .testTag("deep_assistant_composer_card")
    ) {
        Column(
            modifier = Modifier.padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            Text(
                text = "Ask Phi Locally (8-Stage Best-Intentions Pipeline)",
                style = MaterialTheme.typography.titleSmall,
                fontWeight = FontWeight.Bold,
                color = SelfwareColors.TextPrimary
            )

            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                DeepAssistantDemoPreset.entries.forEach { preset ->
                    Surface(
                        color = SelfwareColors.PanelAlt,
                        shape = RoundedCornerShape(12.dp),
                        border = BorderStroke(1.dp, SelfwareColors.Hairline),
                        modifier = Modifier
                            .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                            .clip(RoundedCornerShape(12.dp))
                            .testTag("assistant_preset_${preset.id}")
                            .clickable { onSelectPreset(preset) }
                    ) {
                        Box(
                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                            contentAlignment = Alignment.CenterStart
                        ) {
                            Text(
                                text = ltrToken(preset.label),
                                style = MaterialTheme.typography.labelMedium,
                                fontWeight = FontWeight.Medium,
                                color = SelfwareColors.TextPrimary,
                                maxLines = 2,
                                softWrap = true
                            )
                        }
                    }
                }
            }

            OutlinedTextField(
                value = state.composerText,
                onValueChange = onComposerChange,
                label = { Text("Enter local prompt (0\u00A0B cloud egress)") },
                placeholder = { Text("Summarize local records, test a guardrail, or reflect privately...") },
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("deep_assistant_prompt_input"),
                maxLines = 4
            )

            if (isLargeFont) {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Button(
                        onClick = { onSend(false) },
                        enabled = state.composerText.isNotBlank(),
                        colors = ButtonDefaults.buttonColors(containerColor = R3CobaltFill, contentColor = Color.White),
                        shape = RoundedCornerShape(12.dp),
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = 48.dp)
                            .testTag("deep_assistant_send_btn")
                    ) {
                        Icon(Icons.AutoMirrored.Filled.Send, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(modifier = Modifier.size(8.dp))
                        Text("Run 8-Stage Local Turn", fontWeight = FontWeight.SemiBold)
                    }
                }
            } else {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.End
                ) {
                    Button(
                        onClick = { onSend(false) },
                        enabled = state.composerText.isNotBlank(),
                        colors = ButtonDefaults.buttonColors(containerColor = R3CobaltFill, contentColor = Color.White),
                        shape = RoundedCornerShape(12.dp),
                        modifier = Modifier
                            .heightIn(min = 48.dp)
                            .testTag("deep_assistant_send_btn")
                    ) {
                        Icon(Icons.AutoMirrored.Filled.Send, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(modifier = Modifier.size(8.dp))
                        Text("Run 8-Stage Local Turn", fontWeight = FontWeight.SemiBold)
                    }
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun BestIntentionsVerdictCard(
    envelope: AssistantResponseEnvelope,
    isLargeFont: Boolean,
    onConfirmGatedAction: () -> Unit,
    onSelectJepaChip: (String) -> Unit
) {
    val bi: BestIntentionsAssessment = envelope.bestIntentions
    val borderColor = when {
        bi.blocked -> SelfwareColors.StatusBlocked
        bi.urgentEscalation?.triggered == true -> SelfwareColors.StatusBlocked
        bi.requiresExplicitConfirmation -> SelfwareColors.StatusPartial
        else -> SelfwareColors.StatusVerified
    }
    Card(
        colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
        border = BorderStroke(1.2.dp, borderColor.copy(alpha = 0.6f)),
        shape = RoundedCornerShape(14.dp),
        modifier = Modifier
            .fillMaxWidth()
            .testTag("best_intentions_verdict_card")
    ) {
        Column(
            modifier = Modifier.padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            if (isLargeFont) {
                Text(
                    text = "Best-Intentions Safety & Alignment Verdict",
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextPrimary
                )
                HonestStatusBadge(
                    label = when {
                        bi.blocked -> "BLOCKED FAIL-CLOSED"
                        bi.requiresExplicitConfirmation -> "CONFIRMATION GATE"
                        bi.aligned -> "GOAL ALIGNED"
                        else -> "ISOLATED · TOOLS OFF"
                    },
                    level = when {
                        bi.blocked -> HonestStatusLevel.BLOCKED
                        bi.requiresExplicitConfirmation || !bi.aligned -> HonestStatusLevel.PARTIAL
                        else -> HonestStatusLevel.VERIFIED
                    }
                )
            } else {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween
                ) {
                    Text(
                        text = "Best-Intentions Safety Verdict",
                        style = MaterialTheme.typography.titleSmall,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextPrimary
                    )
                    HonestStatusBadge(
                        label = when {
                            bi.blocked -> "BLOCKED FAIL-CLOSED"
                            bi.requiresExplicitConfirmation -> "CONFIRMATION GATE"
                            bi.aligned -> "GOAL ALIGNED"
                            else -> "ISOLATED · TOOLS OFF"
                        },
                        level = when {
                            bi.blocked -> HonestStatusLevel.BLOCKED
                            bi.requiresExplicitConfirmation || !bi.aligned -> HonestStatusLevel.PARTIAL
                            else -> HonestStatusLevel.VERIFIED
                        }
                    )
                }
            }

            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                bi.flags.forEach { flag ->
                    Surface(
                        color = SelfwareColors.PanelAlt,
                        shape = RoundedCornerShape(12.dp),
                        border = BorderStroke(1.dp, SelfwareColors.Hairline)
                    ) {
                        Text(
                            text = flag.plainLabel,
                            style = MaterialTheme.typography.labelSmall,
                            fontWeight = FontWeight.SemiBold,
                            color = SelfwareColors.TextPrimary,
                            modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp)
                        )
                    }
                }
                HonestStatusBadge(label = ltrToken(envelope.trustBadge), level = HonestStatusLevel.INFO)
                HonestStatusBadge(label = ZERO_BYTES_CLOUD_NBSP, level = HonestStatusLevel.VERIFIED)
            }

            bi.urgentEscalation?.takeIf { it.triggered }?.let { esc ->
                Surface(
                    color = R3CrimsonFill.copy(alpha = if (SelfwareColors.IsDark) 0.24f else 0.10f),
                    shape = RoundedCornerShape(12.dp),
                    border = BorderStroke(1.dp, R3CrimsonFill),
                    modifier = Modifier.fillMaxWidth()
                ) {
                    Column(
                        modifier = Modifier.padding(12.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(6.dp)
                        ) {
                            Icon(Icons.Default.Warning, contentDescription = null, tint = SelfwareColors.StatusBlocked, modifier = Modifier.size(18.dp))
                            Text(
                                text = esc.banner,
                                style = MaterialTheme.typography.labelLarge,
                                fontWeight = FontWeight.Bold,
                                color = SelfwareColors.TextPrimary
                            )
                        }
                        esc.guidance.forEach { step ->
                            Text(
                                text = "• $step",
                                style = MaterialTheme.typography.bodySmall,
                                color = SelfwareColors.TextPrimary
                            )
                        }
                    }
                }
            }

            bi.antiManipulationNote?.let { note ->
                Text(
                    text = note,
                    style = MaterialTheme.typography.bodySmall,
                    fontWeight = FontWeight.SemiBold,
                    color = SelfwareColors.StatusBlocked
                )
            }

            bi.confirmationReason?.let { reason ->
                Surface(
                    color = R3AmberFill.copy(alpha = if (SelfwareColors.IsDark) 0.22f else 0.08f),
                    shape = RoundedCornerShape(12.dp),
                    border = BorderStroke(1.dp, R3AmberFill.copy(alpha = 0.6f)),
                    modifier = Modifier.fillMaxWidth()
                ) {
                    Column(
                        modifier = Modifier.padding(12.dp),
                        verticalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        Text(
                            text = "Explicit Human Confirmation Required",
                            style = MaterialTheme.typography.labelLarge,
                            fontWeight = FontWeight.Bold,
                            color = SelfwareColors.TextPrimary
                        )
                        Text(
                            text = reason,
                            style = MaterialTheme.typography.bodySmall,
                            color = SelfwareColors.TextPrimary
                        )
                        envelope.permissionGuideCards.forEach { card ->
                            Text(
                                text = "• ${card.displayTitle}: ${card.localBoundary}",
                                style = MaterialTheme.typography.bodySmall,
                                color = SelfwareColors.TextSecondary
                            )
                        }
                        Button(
                            onClick = onConfirmGatedAction,
                            colors = ButtonDefaults.buttonColors(containerColor = R3EmeraldFill, contentColor = Color.White),
                            shape = RoundedCornerShape(12.dp),
                            modifier = Modifier
                                .fillMaxWidth()
                                .heightIn(min = 48.dp)
                                .testTag("best_intentions_confirm_btn")
                        ) {
                            Text("Confirm On-Device Action", fontWeight = FontWeight.SemiBold)
                        }
                    }
                }
            }

            bi.safeAlternative?.let { alt ->
                Text(
                    text = "Safe Local Alternative: $alt",
                    style = MaterialTheme.typography.bodySmall,
                    color = SelfwareColors.TextSecondary
                )
            }

            bi.nonAdvisoryNotice?.let { notice ->
                Text(
                    text = notice,
                    style = MaterialTheme.typography.bodySmall,
                    color = SelfwareColors.TextMuted
                )
            }

            if (envelope.jepaSuggestions.isNotEmpty()) {
                Text(
                    text = "JEPA Next-Step Chips (0 Decode Tokens)",
                    style = MaterialTheme.typography.labelSmall,
                    fontWeight = FontWeight.SemiBold,
                    color = SelfwareColors.TextMuted
                )
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    envelope.jepaSuggestions.forEach { chip ->
                        Surface(
                            color = SelfwareColors.PanelAlt,
                            shape = RoundedCornerShape(12.dp),
                            border = BorderStroke(1.dp, SelfwareColors.Accent.copy(alpha = 0.45f)),
                            modifier = Modifier
                                .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                                .clip(RoundedCornerShape(12.dp))
                                .clickable { onSelectJepaChip(chip) }
                        ) {
                            Box(
                                modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                                contentAlignment = Alignment.CenterStart
                            ) {
                                Text(
                                    text = chip,
                                    style = MaterialTheme.typography.labelMedium,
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

@Composable
private fun EightStagePipelineTraceCard(traces: List<AssistantStageTrace>) {
    Card(
        colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
        border = BorderStroke(1.dp, SelfwareColors.Hairline),
        shape = RoundedCornerShape(14.dp),
        modifier = Modifier
            .fillMaxWidth()
            .testTag("eight_stage_trace_card")
    ) {
        Column(
            modifier = Modifier.padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            Text(
                text = "8-Stage Orchestrator Trace",
                style = MaterialTheme.typography.titleSmall,
                fontWeight = FontWeight.Bold,
                color = SelfwareColors.TextPrimary
            )
            traces.forEach { step ->
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.Top,
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Icon(
                        imageVector = if (step.passed) Icons.Default.CheckCircle else Icons.Default.GppBad,
                        contentDescription = null,
                        tint = if (step.passed) SelfwareColors.StatusVerified else SelfwareColors.StatusBlocked,
                        modifier = Modifier
                            .padding(top = 2.dp)
                            .size(16.dp)
                    )
                    Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                        Text(
                            text = ltrToken(step.stage.title),
                            style = MaterialTheme.typography.labelMedium,
                            fontWeight = FontWeight.SemiBold,
                            color = SelfwareColors.TextPrimary
                        )
                        Text(
                            text = ltrToken(step.summary),
                            style = MaterialTheme.typography.bodySmall,
                            color = SelfwareColors.TextSecondary
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun DeepAssistantTranscriptCard(
    turns: List<AssistantTurnRecord>,
    mode: AssistantThreadMode,
    diskBytes: Long,
    isLargeFont: Boolean
) {
    Card(
        colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
        border = BorderStroke(1.dp, SelfwareColors.Hairline),
        shape = RoundedCornerShape(14.dp),
        modifier = Modifier
            .fillMaxWidth()
            .testTag("deep_assistant_transcript_card")
    ) {
        Column(
            modifier = Modifier.padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            if (isLargeFont) {
                Text(
                    text = "Local Thread Transcript (${turns.size} turns)",
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextPrimary
                )
                HonestStatusBadge(
                    label = if (mode == AssistantThreadMode.BURNABLE) "Disk: $ZERO_BYTES_NBSP" else "Vault: ${formatNonBreakingBytes(diskBytes)}",
                    level = HonestStatusLevel.VERIFIED
                )
            } else {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween
                ) {
                    Text(
                        text = "Local Thread Transcript (${turns.size} turns)",
                        style = MaterialTheme.typography.titleSmall,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextPrimary
                    )
                    HonestStatusBadge(
                        label = if (mode == AssistantThreadMode.BURNABLE) "Disk: $ZERO_BYTES_NBSP" else "Vault: ${formatNonBreakingBytes(diskBytes)}",
                        level = HonestStatusLevel.VERIFIED
                    )
                }
            }

            if (turns.isEmpty()) {
                Text(
                    text = if (mode == AssistantThreadMode.BURNABLE) {
                        "Burnable RAM-Only Confidant is clean (0 turns in memory, $ZERO_BYTES_NBSP on disk). Send a message or tap a quick scenario above."
                    } else {
                        "No turns recorded yet in this encrypted thread."
                    },
                    style = MaterialTheme.typography.bodySmall,
                    color = SelfwareColors.TextSecondary
                )
            } else {
                turns.forEach { turn ->
                    Surface(
                        color = if (turn.role == AssistantTurnRole.USER) SelfwareColors.PanelAlt else SelfwareColors.Canvas,
                        shape = RoundedCornerShape(12.dp),
                        border = BorderStroke(1.dp, SelfwareColors.Hairline),
                        modifier = Modifier.fillMaxWidth()
                    ) {
                        Column(
                            modifier = Modifier.padding(10.dp),
                            verticalArrangement = Arrangement.spacedBy(4.dp)
                        ) {
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.SpaceBetween,
                                verticalAlignment = Alignment.CenterVertically
                            ) {
                                Text(
                                    text = "${turn.role.label} · #${turn.turnIndex}",
                                    style = MaterialTheme.typography.labelSmall,
                                    fontWeight = FontWeight.Bold,
                                    color = SelfwareColors.Accent
                                )
                                turn.trustBadge?.let { badge ->
                                    Text(
                                        text = ltrToken(badge),
                                        fontFamily = FontFamily.Monospace,
                                        fontSize = 10.sp,
                                        color = SelfwareColors.TextMuted
                                    )
                                }
                            }
                            Text(
                                text = turn.content,
                                style = MaterialTheme.typography.bodySmall,
                                color = SelfwareColors.TextPrimary
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun BurnReceiptCard(receipt: AssistantBurnReceipt) {
    Card(
        colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
        border = BorderStroke(1.dp, R3CrimsonFill.copy(alpha = 0.55f)),
        shape = RoundedCornerShape(14.dp),
        modifier = Modifier
            .fillMaxWidth()
            .testTag("burn_receipt_card")
    ) {
        Column(
            modifier = Modifier.padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp)
        ) {
            Text(
                text = "Latest Cryptographic Burn & Zeroize Receipt",
                style = MaterialTheme.typography.titleSmall,
                fontWeight = FontWeight.Bold,
                color = SelfwareColors.TextPrimary
            )
            Text(
                text = ltrToken(
                    "burnedThreads=${receipt.burnedThreads} · ramTurnsZeroized=${receipt.ramTurnsZeroized} · kvZeroized=${receipt.kvZeroized} · vaultWiped=${receipt.vaultFileWiped} · cloud=$ZERO_BYTES_NBSP"
                ),
                fontFamily = FontFamily.Monospace,
                fontSize = 11.sp,
                color = SelfwareColors.TextSecondary
            )
        }
    }
}

// ============================================================================
// TAB 2: 16 Plain-Language Permission Guides (Zero snake_case, Searchable)
// ============================================================================

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun PlainLanguagePermissionsTabContent(
    state: DeepAssistantAndMigrationsState,
    isWideBento: Boolean,
    isLargeFont: Boolean,
    liveClient: SelfwareSubstrateClient?,
    livePermissionGuides: List<PlainLanguagePermissionGuideEntry>?,
    onStateChange: (DeepAssistantAndMigrationsState) -> Unit
) {
    var liveTaskMatches by remember {
        mutableStateOf<List<PlainLanguagePermissionGuideEntry>>(emptyList())
    }
    LaunchedEffect(SelfwareCoreJni.isLoaded, liveClient, state.permissionSearchQuery, state.isSeekerDevice, state.airGapLocked) {
        val trimmedQuery = state.permissionSearchQuery.trim()
        if (!SelfwareCoreJni.isLoaded || liveClient == null || trimmedQuery.isEmpty()) {
            liveTaskMatches = emptyList()
            return@LaunchedEffect
        }
        val seekerNow = state.isSeekerDevice
        val airGapNow = state.airGapLocked
        liveTaskMatches = withContext(Dispatchers.IO) {
            runCatching {
                liveClient.permissionGuide(
                    task = trimmedQuery,
                    isSeekerDevice = seekerNow,
                    airGapLocked = airGapNow
                )
            }.getOrDefault(emptyList())
        }
    }

    val visibleCards = if (livePermissionGuides != null) {
        val categoryFiltered = livePermissionGuides.filter { entry ->
            state.permissionCategoryFilter == null || entry.category == state.permissionCategoryFilter
        }
        val q = state.permissionSearchQuery.trim().lowercase(Locale.US)
        if (q.isEmpty()) {
            categoryFiltered
        } else {
            val matchedTaskKeys = liveTaskMatches.map { it.internalKey }.toSet()
            categoryFiltered.filter { entry ->
                entry.internalKey in matchedTaskKeys ||
                    entry.displayTitle.lowercase(Locale.US).contains(q) ||
                    entry.whatItReads.lowercase(Locale.US).contains(q) ||
                    entry.localBoundary.lowercase(Locale.US).contains(q) ||
                    entry.ifDeniedFallback.lowercase(Locale.US).contains(q) ||
                    entry.revokePath.lowercase(Locale.US).contains(q) ||
                    entry.availabilityStatus.plainLabel.lowercase(Locale.US).contains(q)
            }
        }
    } else {
        state.filteredPermissions
    }

    Card(
        colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
        border = BorderStroke(1.dp, SelfwareColors.Hairline),
        shape = RoundedCornerShape(14.dp),
        modifier = Modifier
            .fillMaxWidth()
            .testTag("permissions_16_header_card")
    ) {
        Column(
            modifier = Modifier.padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            if (isLargeFont) {
                Text(
                    text = "16 Plain-Language Permission Guides",
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextPrimary
                )
                HonestStatusBadge(
                    label = "${visibleCards.size} / ${PlainLanguagePermissionCatalog.EXPECTED_COUNT} Guides",
                    level = HonestStatusLevel.VERIFIED
                )
            } else {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween
                ) {
                    Text(
                        text = "16 Plain-Language Permission Guides",
                        style = MaterialTheme.typography.titleSmall,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextPrimary
                    )
                    HonestStatusBadge(
                        label = "${visibleCards.size} / ${PlainLanguagePermissionCatalog.EXPECTED_COUNT} Guides",
                        level = HonestStatusLevel.VERIFIED
                    )
                }
            }

            Text(
                text = "Every permission explains in clear human English what it reads, what stays strictly on your phone ($ZERO_BYTES_NBSP cloud egress), what works if you say no, and how to revoke access immediately.",
                style = MaterialTheme.typography.bodySmall,
                color = SelfwareColors.TextSecondary
            )

            OutlinedTextField(
                value = state.permissionSearchQuery,
                onValueChange = { onStateChange(state.copy(permissionSearchQuery = it)) },
                leadingIcon = { Icon(Icons.Default.Search, contentDescription = null) },
                label = { Text("Search all 16 permissions (e.g. camera, GPS, Wi-Fi, NFC)") },
                singleLine = true,
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("permissions_search_input")
            )

            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                PermissionFilterChip(
                    label = "All (16)",
                    selected = state.permissionCategoryFilter == null,
                    testTag = "perm_filter_all",
                    onClick = { onStateChange(state.copy(permissionCategoryFilter = null)) }
                )
                PermissionFilterChip(
                    label = "Hardware & Sensors (12)",
                    selected = state.permissionCategoryFilter == PermissionGuideCategory.HARDWARE_SENSOR,
                    testTag = "perm_filter_hardware",
                    onClick = { onStateChange(state.copy(permissionCategoryFilter = PermissionGuideCategory.HARDWARE_SENSOR)) }
                )
                PermissionFilterChip(
                    label = "Network, Alerts & Gates (4)",
                    selected = state.permissionCategoryFilter == PermissionGuideCategory.SOVEREIGN_FLOW,
                    testTag = "perm_filter_flows",
                    onClick = { onStateChange(state.copy(permissionCategoryFilter = PermissionGuideCategory.SOVEREIGN_FLOW)) }
                )
                PermissionFilterChip(
                    label = if (state.airGapLocked) "Air-Gap Lock: ON" else "Air-Gap Lock: LAN Opt-In",
                    selected = state.airGapLocked,
                    testTag = "perm_toggle_airgap",
                    onClick = { onStateChange(state.copy(airGapLocked = !state.airGapLocked)) }
                )
                PermissionFilterChip(
                    label = if (state.isSeekerDevice) "Device: Solana Seeker" else "Device: Standard Phone",
                    selected = state.isSeekerDevice,
                    testTag = "perm_toggle_seeker",
                    onClick = { onStateChange(state.copy(isSeekerDevice = !state.isSeekerDevice)) }
                )
            }
        }
    }

    if (visibleCards.isEmpty()) {
        Card(
            colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
            border = BorderStroke(1.dp, SelfwareColors.Hairline),
            shape = RoundedCornerShape(14.dp),
            modifier = Modifier.fillMaxWidth()
        ) {
            Text(
                text = "No permission guides matched \"${state.permissionSearchQuery}\". Clear your search to view all 16 plain-language guides.",
                style = MaterialTheme.typography.bodySmall,
                color = SelfwareColors.TextSecondary,
                modifier = Modifier.padding(14.dp)
            )
        }
    } else if (isWideBento) {
        visibleCards.chunked(2).forEach { pair ->
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalAlignment = Alignment.Top
            ) {
                pair.forEach { entry ->
                    PlainLanguagePermissionCardItem(
                        entry = entry,
                        isLargeFont = isLargeFont,
                        modifier = Modifier.weight(1f)
                    )
                }
                if (pair.size == 1) {
                    Spacer(modifier = Modifier.weight(1f))
                }
            }
        }
    } else {
        visibleCards.forEach { entry ->
            PlainLanguagePermissionCardItem(
                entry = entry,
                isLargeFont = isLargeFont,
                modifier = Modifier.fillMaxWidth()
            )
        }
    }
}

@Composable
private fun PermissionFilterChip(
    label: String,
    selected: Boolean,
    testTag: String,
    onClick: () -> Unit
) {
    Surface(
        color = if (selected) R3CobaltFill else SelfwareColors.PanelAlt,
        shape = RoundedCornerShape(12.dp),
        border = BorderStroke(1.dp, if (selected) R3CobaltFill else SelfwareColors.Hairline),
        modifier = Modifier
            .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
            .clip(RoundedCornerShape(12.dp))
            .testTag(testTag)
            .semantics {
                role = Role.Checkbox
                this.selected = selected
            }
            .clickable(onClick = onClick)
    ) {
        Box(
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
            contentAlignment = Alignment.Center
        ) {
            Text(
                text = label,
                style = MaterialTheme.typography.labelMedium,
                fontWeight = FontWeight.SemiBold,
                color = if (selected) Color.White else SelfwareColors.TextPrimary,
                maxLines = 2,
                softWrap = true
            )
        }
    }
}

@Composable
private fun PlainLanguagePermissionCardItem(
    entry: PlainLanguagePermissionGuideEntry,
    isLargeFont: Boolean,
    modifier: Modifier = Modifier
) {
    val badgeLevel = when (entry.availabilityStatus) {
        PermissionAvailabilityStatus.READY -> HonestStatusLevel.VERIFIED
        PermissionAvailabilityStatus.NEEDS_PERMISSION -> HonestStatusLevel.INFO
        PermissionAvailabilityStatus.PAUSED_BY_AIR_GAP,
        PermissionAvailabilityStatus.TURNED_OFF -> HonestStatusLevel.PARTIAL
        PermissionAvailabilityStatus.NOT_AVAILABLE -> HonestStatusLevel.BLOCKED
    }

    Card(
        colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
        border = BorderStroke(1.dp, SelfwareColors.Hairline),
        shape = RoundedCornerShape(14.dp),
        modifier = modifier.testTag("permission_guide_card_${entry.index}")
    ) {
        Column(
            modifier = Modifier.padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            if (isLargeFont) {
                Text(
                    text = "${entry.index}. ${entry.displayTitle}",
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextPrimary
                )
                HonestStatusBadge(entry.availabilityStatus.plainLabel, badgeLevel)
            } else {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Text(
                        text = "${entry.index}. ${entry.displayTitle}",
                        style = MaterialTheme.typography.titleSmall,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextPrimary,
                        modifier = Modifier.weight(1f),
                        maxLines = 2,
                        softWrap = true,
                        overflow = TextOverflow.Ellipsis
                    )
                    HonestStatusBadge(entry.availabilityStatus.plainLabel, badgeLevel)
                }
            }

            PermissionDetailRow(label = "What It Reads", value = entry.whatItReads)
            PermissionDetailRow(label = "Local Boundary", value = entry.localBoundary)
            PermissionDetailRow(label = "If You Say No", value = entry.ifDeniedFallback)
            PermissionDetailRow(label = "Access Duration", value = entry.grantDurationLabel)
            PermissionDetailRow(label = "How To Revoke", value = entry.revokePath)
        }
    }
}

@Composable
private fun PermissionDetailRow(label: String, value: String) {
    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelSmall,
            fontWeight = FontWeight.Bold,
            color = SelfwareColors.Accent
        )
        Text(
            text = value,
            style = MaterialTheme.typography.bodySmall,
            color = SelfwareColors.TextPrimary,
            softWrap = true
        )
    }
}

// ============================================================================
// TAB 3: VaultManifest v2 Migrations, Quarantine & Crash-Safe Atomic Key Rotation
// ============================================================================

@Composable
private fun VaultMigrationsAndKeyRotationTabContent(
    state: DeepAssistantAndMigrationsState,
    isWideBento: Boolean,
    isLargeFont: Boolean,
    liveClient: SelfwareSubstrateClient?,
    onUpdateState: ((DeepAssistantAndMigrationsState) -> DeepAssistantAndMigrationsState) -> Unit
) {
    val coroutineScope = rememberCoroutineScope()
    val updateVault: (VaultMigrationAndRotationState) -> Unit = { nextVault ->
        onUpdateState { latest ->
            latest.copy(
                vaultState = nextVault,
                statusBanner = nextVault.recoveryNotice
            )
        }
    }
    val syncLiveVaultStatus: (() -> Unit)? = if (SelfwareCoreJni.isLoaded && liveClient != null) {
        {
            val baseVaultSnapshot = state.vaultState
            coroutineScope.launch {
                val synced = withContext(Dispatchers.IO) {
                    runCatching { liveClient.vaultMigrationStatus(baseVaultSnapshot) }.getOrNull()
                }
                if (synced != null) {
                    updateVault(synced)
                }
            }
        }
    } else {
        null
    }

    if (isWideBento) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.Top
        ) {
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(12.dp)
            ) {
                VaultManifestStatusCard(
                    vaultState = state.vaultState,
                    isLargeFont = isLargeFont,
                    onRunMigration = {
                        updateVault(VaultMigrationAndRotationEngine.runAtomicMigrationV1ToV2(state.vaultState))
                    },
                    onToggleDowngradeSim = {
                        val next = if (state.vaultState.health.downgradeBlocked) {
                            VaultMigrationAndRotationEngine.clearDowngradeSimulation(state.vaultState)
                        } else {
                            VaultMigrationAndRotationEngine.simulateDowngradeHazard(state.vaultState, futureVersion = 3)
                        }
                        updateVault(next)
                    },
                    onResetLegacyV1 = {
                        updateVault(VaultMigrationAndRotationEngine.sampleLegacyV1WithQuarantineState())
                    },
                    onSyncLiveVaultStatus = syncLiveVaultStatus
                )
                QuarantineReportCard(
                    vaultState = state.vaultState,
                    onAcknowledge = { relPath ->
                        updateVault(VaultMigrationAndRotationEngine.acknowledgeQuarantinedArtifact(state.vaultState, relPath))
                    }
                )
            }
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(12.dp)
            ) {
                AtomicKeyRotationCard(
                    vaultState = state.vaultState,
                    isLargeFont = isLargeFont,
                    onRotateNow = {
                        val (next, _) = VaultMigrationAndRotationEngine.rotateVaultKeyAtomic(
                            state = state.vaultState,
                            biometricConfirmed = true
                        )
                        updateVault(next)
                    },
                    onSimulateCrash = {
                        updateVault(VaultMigrationAndRotationEngine.simulateInterruptedKeyRotation(state.vaultState))
                    },
                    onRecoverForward = {
                        val (next, _) = VaultMigrationAndRotationEngine.recoverInterruptedKeyRotation(
                            state = state.vaultState,
                            promotePendingKey = true
                        )
                        updateVault(next)
                    },
                    onRecoverRollback = {
                        val (next, _) = VaultMigrationAndRotationEngine.recoverInterruptedKeyRotation(
                            state = state.vaultState,
                            promotePendingKey = false
                        )
                        updateVault(next)
                    },
                    onToggleRecoveryVisibility = {
                        onUpdateState { latest ->
                            latest.copy(
                                vaultState = latest.vaultState.copy(
                                    showKeyRotationRecoveryDetails = !latest.vaultState.showKeyRotationRecoveryDetails
                                )
                            )
                        }
                    }
                )
                MigrationHistoryCard(vaultState = state.vaultState)
            }
        }
    } else {
        VaultManifestStatusCard(
            vaultState = state.vaultState,
            isLargeFont = isLargeFont,
            onRunMigration = {
                updateVault(VaultMigrationAndRotationEngine.runAtomicMigrationV1ToV2(state.vaultState))
            },
            onToggleDowngradeSim = {
                val next = if (state.vaultState.health.downgradeBlocked) {
                    VaultMigrationAndRotationEngine.clearDowngradeSimulation(state.vaultState)
                } else {
                    VaultMigrationAndRotationEngine.simulateDowngradeHazard(state.vaultState, futureVersion = 3)
                }
                updateVault(next)
            },
            onResetLegacyV1 = {
                updateVault(VaultMigrationAndRotationEngine.sampleLegacyV1WithQuarantineState())
            },
            onSyncLiveVaultStatus = syncLiveVaultStatus
        )
        QuarantineReportCard(
            vaultState = state.vaultState,
            onAcknowledge = { relPath ->
                updateVault(VaultMigrationAndRotationEngine.acknowledgeQuarantinedArtifact(state.vaultState, relPath))
            }
        )
        AtomicKeyRotationCard(
            vaultState = state.vaultState,
            isLargeFont = isLargeFont,
            onRotateNow = {
                val (next, _) = VaultMigrationAndRotationEngine.rotateVaultKeyAtomic(
                    state = state.vaultState,
                    biometricConfirmed = true
                )
                updateVault(next)
            },
            onSimulateCrash = {
                updateVault(VaultMigrationAndRotationEngine.simulateInterruptedKeyRotation(state.vaultState))
            },
            onRecoverForward = {
                val (next, _) = VaultMigrationAndRotationEngine.recoverInterruptedKeyRotation(
                    state = state.vaultState,
                    promotePendingKey = true
                )
                updateVault(next)
            },
            onRecoverRollback = {
                val (next, _) = VaultMigrationAndRotationEngine.recoverInterruptedKeyRotation(
                    state = state.vaultState,
                    promotePendingKey = false
                )
                updateVault(next)
            },
            onToggleRecoveryVisibility = {
                onUpdateState { latest ->
                    latest.copy(
                        vaultState = latest.vaultState.copy(
                            showKeyRotationRecoveryDetails = !latest.vaultState.showKeyRotationRecoveryDetails
                        )
                    )
                }
            }
        )
        MigrationHistoryCard(vaultState = state.vaultState)
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun VaultManifestStatusCard(
    vaultState: VaultMigrationAndRotationState,
    isLargeFont: Boolean,
    onRunMigration: () -> Unit,
    onToggleDowngradeSim: () -> Unit,
    onResetLegacyV1: () -> Unit,
    onSyncLiveVaultStatus: (() -> Unit)? = null
) {
    val health = vaultState.health
    Card(
        colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
        border = BorderStroke(
            1.dp,
            if (health.downgradeBlocked) SelfwareColors.StatusBlocked else SelfwareColors.Hairline
        ),
        shape = RoundedCornerShape(14.dp),
        modifier = Modifier
            .fillMaxWidth()
            .testTag("vault_manifest_status_card")
    ) {
        Column(
            modifier = Modifier.padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            if (isLargeFont) {
                Text(
                    text = "VaultManifest v2 & Schema Health",
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextPrimary
                )
                HonestStatusBadge(
                    label = when {
                        health.downgradeBlocked -> "DOWNGRADE BLOCKED (v${health.detectedVaultSchema})"
                        health.needsMigration -> "MIGRATION PENDING (v${health.detectedVaultSchema} -> v${health.currentVaultSchema})"
                        else -> "VAULT v${health.currentVaultSchema} CURRENT"
                    },
                    level = when {
                        health.downgradeBlocked -> HonestStatusLevel.BLOCKED
                        health.needsMigration -> HonestStatusLevel.PARTIAL
                        else -> HonestStatusLevel.VERIFIED
                    }
                )
            } else {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween
                ) {
                    Text(
                        text = "VaultManifest v2 & Schema Health",
                        style = MaterialTheme.typography.titleSmall,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextPrimary
                    )
                    HonestStatusBadge(
                        label = when {
                            health.downgradeBlocked -> "DOWNGRADE BLOCKED (v${health.detectedVaultSchema})"
                            health.needsMigration -> "v${health.detectedVaultSchema} -> v${health.currentVaultSchema} PENDING"
                            else -> "VAULT v${health.currentVaultSchema} CURRENT"
                        },
                        level = when {
                            health.downgradeBlocked -> HonestStatusLevel.BLOCKED
                            health.needsMigration -> HonestStatusLevel.PARTIAL
                            else -> HonestStatusLevel.VERIFIED
                        }
                    )
                }
            }

            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                HonestStatusBadge(label = ltrToken("Epoch #${vaultState.manifest.keyEpoch}"), level = HonestStatusLevel.INFO)
                HonestStatusBadge(
                    label = ltrToken(if (vaultState.strongBoxHardwareBacked) "StrongBox AES-256-GCM" else "TEE AES-256-GCM"),
                    level = HonestStatusLevel.VERIFIED
                )
                HonestStatusBadge(label = ltrToken("Zero SQLite · SWMV v1"), level = HonestStatusLevel.INFO)
                HonestStatusBadge(label = ZERO_BYTES_CLOUD_NBSP, level = HonestStatusLevel.VERIFIED)
            }

            health.downgradeDetail?.let { detail ->
                Text(
                    text = "Fail-Closed Protection: $detail",
                    style = MaterialTheme.typography.bodySmall,
                    fontWeight = FontWeight.SemiBold,
                    color = SelfwareColors.StatusBlocked
                )
            }

            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Button(
                    onClick = onRunMigration,
                    colors = ButtonDefaults.buttonColors(containerColor = R3EmeraldFill, contentColor = Color.White),
                    shape = RoundedCornerShape(12.dp),
                    modifier = Modifier
                        .heightIn(min = 48.dp)
                        .testTag("vault_run_migration_btn")
                ) {
                    Icon(Icons.Default.Memory, contentDescription = null, modifier = Modifier.size(18.dp))
                    Spacer(modifier = Modifier.size(6.dp))
                    Text(ltrToken("Run Atomic v1 -> v2 Migration"), fontWeight = FontWeight.SemiBold)
                }

                OutlinedButton(
                    onClick = onToggleDowngradeSim,
                    shape = RoundedCornerShape(12.dp),
                    modifier = Modifier
                        .heightIn(min = 48.dp)
                        .testTag("vault_downgrade_sim_btn")
                ) {
                    Text(
                        text = if (health.downgradeBlocked) "Clear v3 Guard Demo" else "Test v3 Downgrade Guard",
                        fontWeight = FontWeight.SemiBold
                    )
                }

                OutlinedButton(
                    onClick = onResetLegacyV1,
                    shape = RoundedCornerShape(12.dp),
                    modifier = Modifier
                        .heightIn(min = 48.dp)
                        .testTag("vault_reset_v1_btn")
                ) {
                    Icon(Icons.Default.Refresh, contentDescription = null, modifier = Modifier.size(16.dp))
                    Spacer(modifier = Modifier.size(4.dp))
                    Text("Reset v1 Demo")
                }

                if (onSyncLiveVaultStatus != null) {
                    OutlinedButton(
                        onClick = onSyncLiveVaultStatus,
                        shape = RoundedCornerShape(12.dp),
                        modifier = Modifier
                            .heightIn(min = 48.dp)
                            .testTag("vault_sync_live_ffi_btn")
                    ) {
                        Icon(Icons.Default.Refresh, contentDescription = null, modifier = Modifier.size(16.dp))
                        Spacer(modifier = Modifier.size(4.dp))
                        Text("Sync Live Vault FFI")
                    }
                }
            }
        }
    }
}

@Composable
private fun QuarantineReportCard(
    vaultState: VaultMigrationAndRotationState,
    onAcknowledge: (String) -> Unit
) {
    val quarantined: List<QuarantinedArtifactModel> = vaultState.health.quarantinedFiles
    val unreadable: List<String> = vaultState.health.unreadableStores

    Card(
        colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
        border = BorderStroke(1.dp, SelfwareColors.Hairline),
        shape = RoundedCornerShape(14.dp),
        modifier = Modifier
            .fillMaxWidth()
            .testTag("vault_quarantine_report_card")
    ) {
        Column(
            modifier = Modifier.padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            Text(
                text = "Non-Destructive Corruption Quarantine Report",
                style = MaterialTheme.typography.titleSmall,
                fontWeight = FontWeight.Bold,
                color = SelfwareColors.TextPrimary
            )
            Text(
                text = "Unreadable encrypted stores are moved to quarantine/ with encrypted metadata instead of silently overwriting user preferences or triggers with defaults.",
                style = MaterialTheme.typography.bodySmall,
                color = SelfwareColors.TextSecondary
            )

            if (unreadable.isNotEmpty()) {
                Surface(
                    color = R3AmberFill.copy(alpha = if (SelfwareColors.IsDark) 0.22f else 0.08f),
                    shape = RoundedCornerShape(12.dp),
                    border = BorderStroke(1.dp, R3AmberFill.copy(alpha = 0.55f)),
                    modifier = Modifier.fillMaxWidth()
                ) {
                    Column(
                        modifier = Modifier.padding(10.dp),
                        verticalArrangement = Arrangement.spacedBy(4.dp)
                    ) {
                        Text(
                            text = "Unreadable Stores Pending Quarantine (${unreadable.size})",
                            style = MaterialTheme.typography.labelMedium,
                            fontWeight = FontWeight.Bold,
                            color = SelfwareColors.TextPrimary
                        )
                        unreadable.forEach { path ->
                            Text(
                                text = ltrToken("• $path (run v1 -> v2 migration to isolate cleanly)"),
                                fontFamily = FontFamily.Monospace,
                                fontSize = 11.sp,
                                color = SelfwareColors.TextSecondary
                            )
                        }
                    }
                }
            }

            if (quarantined.isEmpty() && unreadable.isEmpty()) {
                Text(
                    text = "Zero unreadable or quarantined stores detected across the vault.",
                    style = MaterialTheme.typography.bodySmall,
                    color = SelfwareColors.StatusVerified
                )
            } else {
                quarantined.forEach { artifact ->
                    Surface(
                        color = SelfwareColors.PanelAlt,
                        shape = RoundedCornerShape(12.dp),
                        border = BorderStroke(1.dp, SelfwareColors.Hairline),
                        modifier = Modifier.fillMaxWidth()
                    ) {
                        Column(
                            modifier = Modifier.padding(10.dp),
                            verticalArrangement = Arrangement.spacedBy(6.dp)
                        ) {
                            Text(
                                text = ltrToken("${artifact.originalRelPath} -> ${artifact.quarantineRelPath}"),
                                fontFamily = FontFamily.Monospace,
                                fontSize = 11.sp,
                                fontWeight = FontWeight.SemiBold,
                                color = SelfwareColors.TextPrimary
                            )
                            Text(
                                text = artifact.reason,
                                style = MaterialTheme.typography.bodySmall,
                                color = SelfwareColors.TextSecondary
                            )
                            if (!artifact.resolvedByUser) {
                                OutlinedButton(
                                    onClick = { onAcknowledge(artifact.quarantineRelPath) },
                                    shape = RoundedCornerShape(12.dp),
                                    modifier = Modifier.heightIn(min = 48.dp)
                                ) {
                                    Text("Acknowledge Forensic Archive")
                                }
                            } else {
                                HonestStatusBadge("REVIEWED · FORENSIC COPY PRESERVED", HonestStatusLevel.VERIFIED)
                            }
                        }
                    }
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun AtomicKeyRotationCard(
    vaultState: VaultMigrationAndRotationState,
    isLargeFont: Boolean,
    onRotateNow: () -> Unit,
    onSimulateCrash: () -> Unit,
    onRecoverForward: () -> Unit,
    onRecoverRollback: () -> Unit,
    onToggleRecoveryVisibility: () -> Unit
) {
    val receipt: KeyRotationReceiptModel? = vaultState.lastRotationReceipt
    Card(
        colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
        border = BorderStroke(
            1.dp,
            if (vaultState.requiresFlagSecure) R3VioletFill.copy(alpha = 0.65f) else SelfwareColors.Hairline
        ),
        shape = RoundedCornerShape(14.dp),
        modifier = Modifier
            .fillMaxWidth()
            .testTag("vault_key_rotation_card")
    ) {
        Column(
            modifier = Modifier.padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            if (isLargeFont) {
                Text(
                    text = "Crash-Safe Atomic Vault Key Rotation",
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextPrimary
                )
                HonestStatusBadge(
                    label = vaultState.rotationStage.displayLabel,
                    level = if (vaultState.health.interruptedKeyRotationPresent) HonestStatusLevel.PARTIAL else HonestStatusLevel.VERIFIED
                )
            } else {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween
                ) {
                    Text(
                        text = "Crash-Safe Atomic Vault Key Rotation",
                        style = MaterialTheme.typography.titleSmall,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextPrimary
                    )
                    HonestStatusBadge(
                        label = vaultState.rotationStage.displayLabel,
                        level = if (vaultState.health.interruptedKeyRotationPresent) HonestStatusLevel.PARTIAL else HonestStatusLevel.VERIFIED
                    )
                }
            }

            Text(
                text = "Uses a 2-phase StrongBox pending slot (selfware_vault_key_pending.gcm) and dual recovery journals (rotation_journal.enc & rotation_journal_next.enc) across all 9 vault areas while excluding exports/.",
                style = MaterialTheme.typography.bodySmall,
                color = SelfwareColors.TextSecondary
            )

            OutlinedButton(
                onClick = onToggleRecoveryVisibility,
                shape = RoundedCornerShape(12.dp),
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 48.dp)
                    .testTag("vault_toggle_recovery_flag_secure_btn")
            ) {
                Icon(
                    imageVector = if (vaultState.showKeyRotationRecoveryDetails) Icons.Default.VisibilityOff else Icons.Default.Visibility,
                    contentDescription = null,
                    modifier = Modifier.size(18.dp)
                )
                Spacer(modifier = Modifier.size(8.dp))
                Text(
                    text = if (vaultState.showKeyRotationRecoveryDetails) {
                        "Hide Key Rotation Recovery Details"
                    } else {
                        "Inspect Key Rotation Recovery (Enables FLAG_SECURE)"
                    },
                    fontWeight = FontWeight.SemiBold
                )
            }

            if (vaultState.showKeyRotationRecoveryDetails) {
                Surface(
                    color = SelfwareColors.PanelAlt,
                    shape = RoundedCornerShape(12.dp),
                    border = BorderStroke(1.dp, R3VioletFill.copy(alpha = 0.45f)),
                    modifier = Modifier.fillMaxWidth()
                ) {
                    Column(
                        modifier = Modifier.padding(10.dp),
                        verticalArrangement = Arrangement.spacedBy(4.dp)
                    ) {
                        Text(
                            text = ltrToken("Primary Slot: noBackupFilesDir/selfware_vault_key_v1.gcm (Epoch #${vaultState.manifest.keyEpoch})"),
                            fontFamily = FontFamily.Monospace,
                            fontSize = 11.sp,
                            color = SelfwareColors.TextPrimary
                        )
                        Text(
                            text = ltrToken(
                                "Pending Slot: ${if (vaultState.pendingKeySlotToken != null) "PROVISIONED [STRONGBOX_WRAPPED]" else "CLEAN (empty)"}"
                            ),
                            fontFamily = FontFamily.Monospace,
                            fontSize = 11.sp,
                            color = SelfwareColors.TextSecondary
                        )
                        Text(
                            text = "Crash Recovery Rule: If rotation_journal_next.enc authenticates under the pending key, finish swapping forward; otherwise roll back from backup/ under the active key.",
                            style = MaterialTheme.typography.bodySmall,
                            color = SelfwareColors.TextSecondary
                        )
                    }
                }
            }

            if (vaultState.health.interruptedKeyRotationPresent) {
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Button(
                        onClick = onRecoverForward,
                        colors = ButtonDefaults.buttonColors(containerColor = R3EmeraldFill, contentColor = Color.White),
                        shape = RoundedCornerShape(12.dp),
                        modifier = Modifier
                            .heightIn(min = 48.dp)
                            .testTag("vault_recover_forward_btn")
                    ) {
                        Text("Promote Forward (New Key)", fontWeight = FontWeight.SemiBold)
                    }
                    OutlinedButton(
                        onClick = onRecoverRollback,
                        shape = RoundedCornerShape(12.dp),
                        modifier = Modifier
                            .heightIn(min = 48.dp)
                            .testTag("vault_recover_rollback_btn")
                    ) {
                        Icon(Icons.Default.Restore, contentDescription = null, modifier = Modifier.size(16.dp))
                        Spacer(modifier = Modifier.size(6.dp))
                        Text("Roll Back to Old Epoch")
                    }
                }
            } else {
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Button(
                        onClick = onRotateNow,
                        colors = ButtonDefaults.buttonColors(containerColor = R3CobaltFill, contentColor = Color.White),
                        shape = RoundedCornerShape(12.dp),
                        modifier = Modifier
                            .heightIn(min = 48.dp)
                            .testTag("vault_rotate_key_btn")
                    ) {
                        Icon(Icons.Default.Key, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(modifier = Modifier.size(6.dp))
                        Text(ltrToken("Rotate Vault Key (Epoch #${vaultState.manifest.keyEpoch + 1})"), fontWeight = FontWeight.SemiBold)
                    }
                    OutlinedButton(
                        onClick = onSimulateCrash,
                        shape = RoundedCornerShape(12.dp),
                        modifier = Modifier
                            .heightIn(min = 48.dp)
                            .testTag("vault_simulate_rotation_crash_btn")
                    ) {
                        Text("Simulate Mid-Swap Crash")
                    }
                }
            }

            if (receipt != null) {
                Surface(
                    color = SelfwareColors.Canvas,
                    shape = RoundedCornerShape(12.dp),
                    border = BorderStroke(1.dp, SelfwareColors.StatusVerified.copy(alpha = 0.45f)),
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("key_rotation_receipt_box")
                ) {
                    Column(
                        modifier = Modifier.padding(10.dp),
                        verticalArrangement = Arrangement.spacedBy(4.dp)
                    ) {
                        Text(
                            text = ltrToken("Epoch #${receipt.previousKeyEpoch} -> #${receipt.newKeyEpoch} · ${receipt.filesReencrypted} files re-encrypted"),
                            style = MaterialTheme.typography.labelMedium,
                            fontWeight = FontWeight.Bold,
                            color = SelfwareColors.StatusVerified
                        )
                        Text(
                            text = ltrToken("oldKeyZeroized=${receipt.oldKeyZeroized} · exportsExcluded=${receipt.exportsExcludedCount} · fp=${receipt.recoveryFingerprintShort} · $ZERO_BYTES_CLOUD_NBSP"),
                            fontFamily = FontFamily.Monospace,
                            fontSize = 11.sp,
                            color = SelfwareColors.TextSecondary
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun MigrationHistoryCard(vaultState: VaultMigrationAndRotationState) {
    val history = vaultState.manifest.migrationHistory
    Card(
        colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
        border = BorderStroke(1.dp, SelfwareColors.Hairline),
        shape = RoundedCornerShape(14.dp),
        modifier = Modifier
            .fillMaxWidth()
            .testTag("vault_migration_history_card")
    ) {
        Column(
            modifier = Modifier.padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Icon(Icons.Default.History, contentDescription = null, tint = SelfwareColors.Accent, modifier = Modifier.size(18.dp))
                Text(
                    text = "Append-Only Migration Audit Receipts (${history.size})",
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextPrimary
                )
            }
            if (history.isEmpty()) {
                Text(
                    text = "No committed migration receipts yet. Run v1 -> v2 migration above to seal VaultManifest v2.",
                    style = MaterialTheme.typography.bodySmall,
                    color = SelfwareColors.TextSecondary
                )
            } else {
                history.forEach { rec ->
                    Surface(
                        color = SelfwareColors.PanelAlt,
                        shape = RoundedCornerShape(12.dp),
                        border = BorderStroke(1.dp, SelfwareColors.Hairline),
                        modifier = Modifier.fillMaxWidth()
                    ) {
                        Column(
                            modifier = Modifier.padding(10.dp),
                            verticalArrangement = Arrangement.spacedBy(4.dp)
                        ) {
                            Text(
                                text = ltrToken("${rec.txId} · v${rec.fromVersion} -> v${rec.toVersion} (${rec.status.displayLabel})"),
                                fontFamily = FontFamily.Monospace,
                                fontSize = 11.sp,
                                fontWeight = FontWeight.SemiBold,
                                color = SelfwareColors.TextPrimary
                            )
                            Text(
                                text = ltrToken("before=${rec.checksumBefore.take(16)} · after=${rec.checksumAfter.take(16)}"),
                                fontFamily = FontFamily.Monospace,
                                fontSize = 11.sp,
                                color = SelfwareColors.TextSecondary
                            )
                            Text(
                                text = ltrToken("Artifacts: ${rec.migratedArtifacts.joinToString(", ")}"),
                                style = MaterialTheme.typography.bodySmall,
                                color = SelfwareColors.TextSecondary
                            )
                        }
                    }
                }
            }
        }
    }
}
