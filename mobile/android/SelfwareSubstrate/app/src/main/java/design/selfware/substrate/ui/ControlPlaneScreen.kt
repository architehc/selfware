package design.selfware.substrate.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.ExpandLess
import androidx.compose.material.icons.filled.ExpandMore
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Stop
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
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
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import design.selfware.substrate.bridge.AirGapNetworkController
import design.selfware.substrate.bridge.MeshRemoteApprovalCard
import design.selfware.substrate.bridge.TransactionalDecisionOutcome
import kotlinx.coroutines.launch
import java.net.URI
import java.util.Locale

const val EXTRA_CONTROL_PREVIEW_MODE: String = "selfware_control_preview"

enum class ExecutionMode(
    val label: String,
    val riskSummary: String,
    val color: Color,
    val badgeLevel: HonestStatusLevel
) {
    ASK_FIRST("Ask-First", "Confirms shell, file writes & path guards", SelfwareColors.StateRunning, HonestStatusLevel.INFO),
    AUTO_EDIT("Auto-Edit", "Auto-applies file edits; confirms commands", SelfwareColors.StateVerified, HonestStatusLevel.VERIFIED),
    SAFE("Safe", "Read-only inspection & dry-run planning", SelfwareColors.StateApproval, HonestStatusLevel.PARTIAL),
    YOLO("YOLO", "Autonomous loop (remote YOLO still blocked 403)", SelfwareColors.StateGuardrail, HonestStatusLevel.BLOCKED)
}

enum class SwarmWorkerRole(val label: String) {
    ALL("All"),
    ARCHITECT("Architect"),
    CODER("Coder"),
    TESTER("Tester"),
    REVIEWER("Reviewer")
}

enum class TraceStepState(
    val label: String,
    val color: Color,
    val badgeLevel: HonestStatusLevel
) {
    RUNNING("RUNNING", SelfwareColors.StateRunning, HonestStatusLevel.INFO),
    APPROVAL("NEEDS APPROVAL", SelfwareColors.StateApproval, HonestStatusLevel.PARTIAL),
    VERIFIED("VERIFIED", SelfwareColors.StateVerified, HonestStatusLevel.VERIFIED),
    PARTIAL("PARTIAL", SelfwareColors.StateApproval, HonestStatusLevel.PARTIAL),
    GUARDRAIL("GUARDRAIL", SelfwareColors.StateGuardrail, HonestStatusLevel.BLOCKED)
}

data class PdvrTraceCardModel(
    val id: String,
    val stepLabel: String,
    val title: String,
    val role: SwarmWorkerRole,
    val state: TraceStepState,
    val filePath: String,
    val durationMs: Int,
    val tokensUsed: Int,
    val plan: String,
    val action: String,
    val verify: String,
    val reflect: String
)

data class MobilePendingApproval(
    val approvalId: String,
    val toolName: String,
    val riskLabel: String,
    val summary: String,
    val diffOrPreview: String,
    val payloadSha256: String,
    val biometricChallengeNonce: String = "",
    val createdAtMs: Long = 0L,
    val expiresAtMs: Long = 0L,
    val isLocalPreview: Boolean = false
) {
    fun toRemoteCard(): MeshRemoteApprovalCard = MeshRemoteApprovalCard(
        approvalId = approvalId,
        toolName = toolName,
        riskLabel = riskLabel,
        summary = summary,
        diffOrPreview = diffOrPreview,
        payloadSha256 = payloadSha256,
        biometricChallengeNonce = biometricChallengeNonce,
        createdAtMs = createdAtMs,
        expiresAtMs = expiresAtMs
    )

    companion object {
        fun fromRemoteCard(card: MeshRemoteApprovalCard): MobilePendingApproval = MobilePendingApproval(
            approvalId = card.approvalId,
            toolName = card.toolName,
            riskLabel = card.riskLabel,
            summary = card.summary,
            diffOrPreview = card.diffOrPreview,
            payloadSha256 = card.payloadSha256,
            biometricChallengeNonce = card.biometricChallengeNonce,
            createdAtMs = card.createdAtMs,
            expiresAtMs = card.expiresAtMs,
            isLocalPreview = false
        )
    }
}

data class FrostCheckpointEntry(
    val id: String,
    val label: String,
    val timestamp: String,
    val state: TraceStepState,
    val appId: String? = null,
    val targetVersion: Long = 0L
)

/**
 * Measured vs unmeasured context & compute budget telemetry (`P1 #8` & `AGENTS.md` Rule 4).
 * Defaults strictly to `UNMEASURED` in production (`contextUsedTokens == null`, `computeBudgetFraction == null`).
 */
data class ControlPlaneBudgetTelemetry(
    val contextUsedTokens: Int? = null,
    val contextWindowTokens: Int? = null,
    val computeBudgetFraction: Float? = null,
    val isPreviewDemo: Boolean = false
) {
    val isContextMeasured: Boolean
        get() = contextUsedTokens != null &&
            contextWindowTokens != null &&
            contextUsedTokens >= 0 &&
            contextWindowTokens > 0

    val isComputeMeasured: Boolean
        get() = computeBudgetFraction != null &&
            computeBudgetFraction.isFinite() &&
            computeBudgetFraction in 0f..1f

    val contextFraction: Float
        get() = if (isContextMeasured) {
            (contextUsedTokens!!.toFloat() / contextWindowTokens!!.toFloat()).coerceIn(0f, 1f)
        } else {
            0f
        }

    val contextValueLabel: String
        get() = if (isContextMeasured) {
            "${contextUsedTokens!!} / ${contextWindowTokens!!} tok"
        } else {
            "UNMEASURED"
        }

    val computeValueLabel: String
        get() = if (isComputeMeasured) {
            String.format(Locale.US, "%.0f%% used", computeBudgetFraction!! * 100f)
        } else {
            "UNMEASURED"
        }

    val badgeLabel: String
        get() = when {
            isPreviewDemo -> "PREVIEW · DEMO"
            !isContextMeasured && !isComputeMeasured -> "UNMEASURED"
            !isContextMeasured || !isComputeMeasured -> "PARTIAL · UNMEASURED"
            contextFraction >= 0.80f || (computeBudgetFraction ?: 0f) >= 0.80f -> "PARTIAL · NEAR CAP"
            else -> "MEASURED"
        }

    val badgeLevel: HonestStatusLevel
        get() = when {
            isPreviewDemo -> HonestStatusLevel.INFO
            !isContextMeasured || !isComputeMeasured -> HonestStatusLevel.PARTIAL
            contextFraction >= 0.80f || (computeBudgetFraction ?: 0f) >= 0.80f -> HonestStatusLevel.PARTIAL
            else -> HonestStatusLevel.INFO
        }
}

internal fun isSovereignLanEndpoint(rawUrl: String): Boolean {
    val uri = runCatching { URI(rawUrl.trim()) }.getOrNull() ?: return false
    val scheme = uri.scheme?.lowercase(Locale.US) ?: return false
    if (scheme != "http" && scheme != "https") return false
    if (uri.userInfo != null) return false
    val host = uri.host?.trim('[', ']')?.lowercase(Locale.US) ?: return false
    if (host.isEmpty()) return false
    if (host == "localhost") return true
    if ((host.endsWith(".local") || host.endsWith(".lan") || host.endsWith(".ts.net")) &&
        !host.startsWith(".") && !host.contains("..")
    ) {
        return true
    }
    return AirGapNetworkController.isAllowedSovereignMeshIpLiteral(host)
}

internal val PreviewApprovalCard = MobilePendingApproval(
    approvalId = "appr_preview_01",
    toolName = "file_edit",
    riskLabel = "[demo sandbox]",
    summary = "Preview Sandbox Demo: Tighten WCAG contrast tokens & 48dp touch targets",
    diffOrPreview = """
@@ -24,3 +24,3 @@
-    val Canvas = Color(0xFF0A0C0E)
-    val TextMuted = Color(0xFF6E7F91)
+    val Canvas = Color(0xFF0D1117)
+    val TextMuted = Color(0xFF8B98A8)
    """.trimIndent(),
    payloadSha256 = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    biometricChallengeNonce = "preview_demo_nonce_0001",
    isLocalPreview = true
)

internal val PreviewPdvrCards = listOf(
    PdvrTraceCardModel(
        id = "pdvr-1",
        stepLabel = "Demo Step 1",
        title = "Preview Sandbox: Audit mobile contrast & touch ergonomics",
        role = SwarmWorkerRole.ARCHITECT,
        state = TraceStepState.PARTIAL,
        filePath = "preview://sandbox/SelfwareTheme.kt",
        durationMs = 420,
        tokensUsed = 1840,
        plan = "Demo trace card rendered exclusively when Preview Sandbox Mode is enabled.",
        action = "Isolated from live production telemetry and FFI.",
        verify = "Preview sandbox only (not a live verification claim).",
        reflect = "Disable Preview Mode to return to live production controls."
    ),
    PdvrTraceCardModel(
        id = "pdvr-2",
        stepLabel = "Demo Step 2",
        title = "Preview Sandbox: Inspect single-column unified diff sheet",
        role = SwarmWorkerRole.CODER,
        state = TraceStepState.APPROVAL,
        filePath = "preview://sandbox/ControlPlaneScreen.kt",
        durationMs = 680,
        tokensUsed = 3120,
        plan = "Demonstrate draggable bottom sheet with red/green unified diff.",
        action = "Awaiting isolated sandbox decision (never touches live FFI or PrivacyLedger).",
        verify = "Preview sandbox only.",
        reflect = "Horizontal scroll locked strictly to diff code block."
    )
)

internal val PreviewCheckpoints = listOf(
    FrostCheckpointEntry("ckpt-preview-b", "Preview Demo: Pre-diff tree", "demo", TraceStepState.PARTIAL),
    FrostCheckpointEntry("ckpt-preview-a", "Preview Demo: Baseline snapshot", "demo", TraceStepState.PARTIAL)
)

private val PreviewDemoBudget = ControlPlaneBudgetTelemetry(
    contextUsedTokens = 8_192,
    contextWindowTokens = 32_768,
    computeBudgetFraction = 0.25f,
    isPreviewDemo = true
)

/**
 * Pure-Kotlin state machine driving [ControlPlaneScreen] (`P1 #8`, `P0 #2`, `P0 #3`).
 * Separates isolated `PREVIEW SANDBOX — DEMO DATA ONLY` state from production controls:
 * - Production (`previewSandboxMode == false`) defaults strictly to `0` pending approvals,
 *   `0` PDVR trace cards, `0` checkpoints, and `UNMEASURED` context & compute budget gauges.
 * - Preview mode (`previewSandboxMode == true`) isolates all actions in sandbox memory and
 *   NEVER invokes production FFI callbacks (`onPollLiveApprovals`, `onDecideLiveApproval`,
 *   `onAbortActiveOperation`, `onResumeCheckpoint`).
 * - Production approval decisions are strictly transactional: failed/`null` biometric signing,
 *   untrusted key provenance, missing hardware attestation on `"once"`, or non-200 HTTP responses
 *   keep the approval pending and NEVER emit `"Approved once"`.
 */
class ControlPlaneCoordinator(
    initialPreviewSandboxMode: Boolean = false,
    initialLiveApprovals: List<MobilePendingApproval> = emptyList(),
    initialLivePdvrCards: List<PdvrTraceCardModel> = emptyList(),
    initialLiveCheckpoints: List<FrostCheckpointEntry> = emptyList(),
    initialLiveBudget: ControlPlaneBudgetTelemetry = ControlPlaneBudgetTelemetry()
) {
    var previewSandboxMode: Boolean = initialPreviewSandboxMode
        private set

    private val _liveApprovals = initialLiveApprovals.toMutableList()
    private val _livePdvrCards = initialLivePdvrCards.toMutableList()
    private val _liveCheckpoints = initialLiveCheckpoints.toMutableList()
    var liveBudget: ControlPlaneBudgetTelemetry = initialLiveBudget

    private val _previewApprovals = mutableListOf(PreviewApprovalCard)
    private val _previewPdvrCards = PreviewPdvrCards.toMutableList()
    private val _previewCheckpoints = PreviewCheckpoints.toMutableList()

    var liveStatusNote: String? = null
        private set
    var liveLastReceipt: String? = null
        private set
    var liveErrorNote: String? = null
        private set
    var liveIsPaused: Boolean = false
        private set

    var previewStatusNote: String? = null
        private set
    var previewLastReceipt: String? = null
        private set
    var previewIsPaused: Boolean = false
        private set

    val displayedApprovals: List<MobilePendingApproval>
        get() = if (previewSandboxMode) _previewApprovals.toList() else _liveApprovals.toList()

    val displayedPdvrCards: List<PdvrTraceCardModel>
        get() = if (previewSandboxMode) _previewPdvrCards.toList() else _livePdvrCards.toList()

    val displayedCheckpoints: List<FrostCheckpointEntry>
        get() = if (previewSandboxMode) _previewCheckpoints.toList() else _liveCheckpoints.toList()

    val displayedBudget: ControlPlaneBudgetTelemetry
        get() = if (previewSandboxMode) PreviewDemoBudget else liveBudget

    val displayedStatusNote: String?
        get() = if (previewSandboxMode) previewStatusNote else liveStatusNote

    val displayedLastReceipt: String?
        get() = if (previewSandboxMode) previewLastReceipt else liveLastReceipt

    val displayedErrorNote: String?
        get() = if (previewSandboxMode) null else liveErrorNote

    val displayedIsPaused: Boolean
        get() = if (previewSandboxMode) previewIsPaused else liveIsPaused

    fun setPreviewMode(enabled: Boolean) {
        previewSandboxMode = enabled
        if (enabled && _previewApprovals.isEmpty()) {
            _previewApprovals.add(PreviewApprovalCard)
        }
    }

    fun updateLiveSnapshot(
        approvals: List<MobilePendingApproval>? = null,
        pdvrCards: List<PdvrTraceCardModel>? = null,
        checkpoints: List<FrostCheckpointEntry>? = null,
        budget: ControlPlaneBudgetTelemetry? = null
    ) {
        if (approvals != null) {
            _liveApprovals.clear()
            _liveApprovals.addAll(approvals.filter { !it.isLocalPreview })
        }
        if (pdvrCards != null) {
            _livePdvrCards.clear()
            _livePdvrCards.addAll(pdvrCards)
        }
        if (checkpoints != null) {
            _liveCheckpoints.clear()
            _liveCheckpoints.addAll(checkpoints)
        }
        if (budget != null) {
            liveBudget = budget.copy(isPreviewDemo = false)
        }
    }

    suspend fun pollApprovals(
        airGapHardLock: Boolean,
        isPaired: Boolean,
        pairedEndpoint: String?,
        onPollLiveApprovals: (suspend () -> Result<List<MobilePendingApproval>>)?
    ) {
        if (previewSandboxMode) {
            previewStatusNote = "PREVIEW SANDBOX — demo approvals reset locally (0 live network calls)."
            if (_previewApprovals.isEmpty()) {
                _previewApprovals.add(PreviewApprovalCard)
            }
            return
        }
        liveErrorNote = null
        if (airGapHardLock) {
            liveStatusNote = "Air-Gap Hard Lock active — LAN polling blocked (0 B egress)."
            return
        }
        if (!isPaired || pairedEndpoint.isNullOrBlank()) {
            liveStatusNote = "No verified desktop LAN node paired. Pair in Models tab first."
            return
        }
        if (onPollLiveApprovals == null) {
            liveErrorNote = "Live mesh polling handler unavailable."
            return
        }
        val polled = onPollLiveApprovals()
        polled.onSuccess { cards ->
            _liveApprovals.clear()
            _liveApprovals.addAll(cards.filter { !it.isLocalPreview })
            liveStatusNote = "Synced ${_liveApprovals.size} pending approval(s) from $pairedEndpoint."
        }.onFailure { err ->
            liveErrorNote = err.message ?: "Failed polling /api/mesh/approvals."
        }
    }

    /**
     * Executes an approval decision (`"once"` or `"deny"`).
     * Returns `true` ONLY when the card should be dismissed from the sheet (committed or preview-only).
     */
    suspend fun decideApproval(
        approval: MobilePendingApproval,
        decision: String,
        onDecideLiveApproval: (suspend (MobilePendingApproval, String) -> TransactionalDecisionOutcome)?,
        legacyFallbackSigner: ((MobilePendingApproval, String) -> String?)? = null
    ): Boolean {
        val canonical = decision.trim().lowercase(Locale.US)
        if (previewSandboxMode || approval.isLocalPreview) {
            // Isolated Preview Sandbox: NEVER call production FFI or mutate livePendingApprovals!
            _previewApprovals.removeAll { it.approvalId == approval.approvalId }
            previewLastReceipt = "PREVIEW SANDBOX ONLY (${canonical.uppercase(Locale.US)}): ${approval.toolName}"
            return true
        }

        liveErrorNote = null
        if (canonical != "once" && canonical != "deny") {
            liveLastReceipt = null
            liveErrorNote = "Remote approvals map strictly to 'once' or 'deny'; approval kept pending."
            return false
        }

        if (onDecideLiveApproval != null) {
            val outcome = runCatching { onDecideLiveApproval(approval, canonical) }.getOrElse { err ->
                TransactionalDecisionOutcome.keepPendingFailure(
                    approvalId = approval.approvalId,
                    errorCode = "exception",
                    errorMessage = err.message ?: "Remote approval failed; approval kept pending."
                )
            }
            if (!outcome.committed || outcome.keepPending) {
                liveLastReceipt = null
                liveErrorNote = outcome.errorMessage
                    ?: "Remote approval was not committed by desktop; kept pending."
                return false
            }
            _liveApprovals.removeAll { it.approvalId == approval.approvalId }
            liveLastReceipt =
                "Desktop committed ${canonical.uppercase(Locale.US)}: ${approval.toolName} (sha256 ${approval.payloadSha256.take(12)}…)"
            return true
        }

        if (legacyFallbackSigner != null) {
            val signedReceipt = runCatching { legacyFallbackSigner(approval, canonical) }.getOrNull()
            if (signedReceipt.isNullOrBlank()) {
                liveLastReceipt = null
                liveErrorNote = "Biometric signing returned null or failed; approval kept pending."
                return false
            }
            _liveApprovals.removeAll { it.approvalId == approval.approvalId }
            liveLastReceipt = signedReceipt
            return true
        }

        liveLastReceipt = null
        liveErrorNote = "No verified desktop mesh session available; approval kept pending."
        return false
    }

    fun triggerPauseOrAbort(
        executionMode: ExecutionMode,
        onAbortActiveOperation: (() -> Int)?
    ) {
        if (previewSandboxMode) {
            previewIsPaused = !previewIsPaused
            previewStatusNote = if (previewIsPaused) {
                "PREVIEW SANDBOX — demo run paused locally."
            } else {
                "PREVIEW SANDBOX — demo run resumed in ${executionMode.label} mode."
            }
            return
        }
        liveErrorNote = null
        val rc = runCatching { onAbortActiveOperation?.invoke() ?: -1 }.getOrDefault(-1)
        liveIsPaused = true
        liveStatusNote = if (rc == 0) {
            "Cancelled active on-device operation via sw_mobile_cancel_operation."
        } else {
            "Cancellation signal sent (no active native synthesis operation running)."
        }
    }

    suspend fun resumeCheckpoint(
        checkpoint: FrostCheckpointEntry,
        onResumeCheckpoint: (suspend (FrostCheckpointEntry) -> Result<String>)?
    ) {
        if (previewSandboxMode) {
            previewIsPaused = false
            previewStatusNote = "PREVIEW SANDBOX — simulated checkpoint ${checkpoint.id} locally."
            return
        }
        liveErrorNote = null
        if (onResumeCheckpoint == null) {
            liveErrorNote = "No vaulted Micro-App rollback handler connected."
            return
        }
        onResumeCheckpoint(checkpoint).onSuccess { msg ->
            liveIsPaused = false
            liveStatusNote = msg
        }.onFailure { err ->
            liveErrorNote = err.message ?: "Rollback to checkpoint ${checkpoint.id} failed."
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
fun ControlPlaneScreen(
    airGapHardLock: Boolean,
    pairedEndpoint: String? = null,
    initialPreviewSandboxMode: Boolean = false,
    liveApprovals: List<MobilePendingApproval> = emptyList(),
    livePdvrCards: List<PdvrTraceCardModel> = emptyList(),
    liveCheckpoints: List<FrostCheckpointEntry> = emptyList(),
    liveBudget: ControlPlaneBudgetTelemetry = ControlPlaneBudgetTelemetry(),
    onPollLiveApprovals: (suspend () -> Result<List<MobilePendingApproval>>)? = null,
    onDecideLiveApproval: (suspend (MobilePendingApproval, String) -> TransactionalDecisionOutcome)? = null,
    onAbortActiveOperation: (() -> Int)? = null,
    onResumeCheckpoint: (suspend (FrostCheckpointEntry) -> Result<String>)? = null,
    onSignApprovalDecision: ((MobilePendingApproval, String) -> String?)? = null,
    modifier: Modifier = Modifier
) {
    val view = LocalView.current
    val scope = rememberCoroutineScope()
    val coordinator = remember {
        ControlPlaneCoordinator(
            initialPreviewSandboxMode = initialPreviewSandboxMode,
            initialLiveApprovals = liveApprovals,
            initialLivePdvrCards = livePdvrCards,
            initialLiveCheckpoints = liveCheckpoints,
            initialLiveBudget = liveBudget
        )
    }

    var uiTick by remember { mutableStateOf(0) }
    fun bumpUi() {
        uiTick += 1
    }

    LaunchedEffect(initialPreviewSandboxMode) {
        coordinator.setPreviewMode(initialPreviewSandboxMode)
        bumpUi()
    }

    LaunchedEffect(liveApprovals, livePdvrCards, liveCheckpoints, liveBudget) {
        coordinator.updateLiveSnapshot(
            approvals = liveApprovals,
            pdvrCards = livePdvrCards,
            checkpoints = liveCheckpoints,
            budget = liveBudget
        )
        bumpUi()
    }

    @Suppress("UNUSED_EXPRESSION")
    uiTick

    var executionMode by remember { mutableStateOf(ExecutionMode.ASK_FIRST) }
    var modeMenuExpanded by remember { mutableStateOf(false) }
    var selectedRole by remember { mutableStateOf(SwarmWorkerRole.ALL) }
    var activeSheetApproval by remember { mutableStateOf<MobilePendingApproval?>(null) }
    var isSubmittingDecision by remember { mutableStateOf(false) }
    var expandedCards by remember { mutableStateOf(setOf<String>()) }
    var showCheckpoints by remember { mutableStateOf(false) }

    val previewMode = coordinator.previewSandboxMode
    val isPaired = !pairedEndpoint.isNullOrBlank() && isSovereignLanEndpoint(pairedEndpoint)
    val displayedApprovals = coordinator.displayedApprovals
    val displayedPdvr = coordinator.displayedPdvrCards
    val displayedCheckpoints = coordinator.displayedCheckpoints
    val budget = coordinator.displayedBudget

    val filteredCards = if (selectedRole == SwarmWorkerRole.ALL) {
        displayedPdvr
    } else {
        displayedPdvr.filter { it.role == selectedRole }
    }

    Column(
        modifier = modifier
            .testTag("control_plane_screen")
            .verticalScroll(rememberScrollState())
            .padding(SelfwareMetrics.ScreenPadding),
        verticalArrangement = Arrangement.spacedBy(SelfwareMetrics.SectionSpacing)
    ) {
        // 0. Explicit Preview Sandbox Isolation Banner (`P1 #8`)
        if (previewMode) {
            Card(
                colors = CardDefaults.cardColors(containerColor = SelfwareColors.StateApproval.copy(alpha = 0.16f)),
                border = BorderStroke(1.5.dp, SelfwareColors.StateApproval),
                shape = RoundedCornerShape(SelfwareMetrics.CardRadius),
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("control_preview_sandbox_banner")
            ) {
                Column(
                    modifier = Modifier.padding(SelfwareMetrics.CardPadding),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = "PREVIEW SANDBOX — DEMO DATA ONLY",
                        style = SelfwareTypography.MonoBadge,
                        color = SelfwareColors.StateApproval
                    )
                    Text(
                        text = "Sandbox controls are isolated from production FFI, desktop approvals, and Privacy Ledger counters.",
                        style = MaterialTheme.typography.bodySmall,
                        color = SelfwareColors.TextPrimary
                    )
                }
            }
        }

        // 1. Execution Mode Switcher, Preview Mode Toggle & Real Emergency Abort
        Card(
            colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
            border = BorderStroke(1.dp, SelfwareColors.Hairline),
            shape = RoundedCornerShape(SelfwareMetrics.CardRadius),
            modifier = Modifier.fillMaxWidth()
        ) {
            Column(
                modifier = Modifier.padding(SelfwareMetrics.CardPadding),
                verticalArrangement = Arrangement.spacedBy(12.dp)
            ) {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Box {
                        FilterChip(
                            selected = true,
                            onClick = {
                                SelfwareHaptics.selection(view)
                                modeMenuExpanded = true
                            },
                            label = {
                                Text(
                                    executionMode.label,
                                    style = SelfwareTypography.MonoBadge
                                )
                            },
                            colors = FilterChipDefaults.filterChipColors(
                                selectedContainerColor = executionMode.color.copy(alpha = 0.16f),
                                selectedLabelColor = executionMode.color
                            ),
                            border = FilterChipDefaults.filterChipBorder(
                                enabled = true,
                                selected = true,
                                selectedBorderColor = executionMode.color.copy(alpha = 0.6f)
                            ),
                            modifier = Modifier
                                .m3TouchTarget()
                                .testTag("control_execution_mode_pill")
                        )
                        DropdownMenu(
                            expanded = modeMenuExpanded,
                            onDismissRequest = { modeMenuExpanded = false }
                        ) {
                            ExecutionMode.entries.forEach { mode ->
                                DropdownMenuItem(
                                    text = {
                                        Column {
                                            Text(
                                                mode.label,
                                                style = SelfwareTypography.MonoBadge,
                                                color = mode.color
                                            )
                                            Text(
                                                mode.riskSummary,
                                                style = MaterialTheme.typography.bodySmall,
                                                color = SelfwareColors.TextSecondary
                                            )
                                        }
                                    },
                                    onClick = {
                                        SelfwareHaptics.selection(view)
                                        executionMode = mode
                                        modeMenuExpanded = false
                                    }
                                )
                            }
                        }
                    }

                    HonestStatusBadge(
                        label = when {
                            previewMode -> "PREVIEW SANDBOX"
                            isPaired && !airGapHardLock -> "LAN PAIRED"
                            airGapHardLock -> "AIR-GAP LOCKED"
                            else -> "UNPAIRED"
                        },
                        level = when {
                            previewMode -> HonestStatusLevel.PARTIAL
                            isPaired && !airGapHardLock -> HonestStatusLevel.VERIFIED
                            else -> HonestStatusLevel.PARTIAL
                        }
                    )

                    FilterChip(
                        selected = previewMode,
                        onClick = {
                            SelfwareHaptics.selection(view)
                            activeSheetApproval = null
                            coordinator.setPreviewMode(!previewMode)
                            bumpUi()
                        },
                        label = {
                            Text(
                                if (previewMode) "Exit Preview" else "Preview Mode",
                                style = SelfwareTypography.MonoBadge
                            )
                        },
                        colors = FilterChipDefaults.filterChipColors(
                            containerColor = SelfwareColors.PanelAlt,
                            labelColor = SelfwareColors.TextSecondary,
                            selectedContainerColor = SelfwareColors.StateApproval.copy(alpha = 0.20f),
                            selectedLabelColor = SelfwareColors.StateApproval
                        ),
                        border = FilterChipDefaults.filterChipBorder(
                            enabled = true,
                            selected = previewMode,
                            borderColor = SelfwareColors.Hairline,
                            selectedBorderColor = SelfwareColors.StateApproval
                        ),
                        modifier = Modifier
                            .m3TouchTarget()
                            .testTag("control_preview_mode_toggle")
                    )
                }

                Text(
                    text = executionMode.riskSummary,
                    style = MaterialTheme.typography.bodyLarge,
                    color = SelfwareColors.TextSecondary
                )

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    val isPaused = coordinator.displayedIsPaused
                    Button(
                        onClick = {
                            SelfwareHaptics.milestoneGuardrail(view)
                            coordinator.triggerPauseOrAbort(executionMode, onAbortActiveOperation)
                            bumpUi()
                        },
                        colors = ButtonDefaults.buttonColors(
                            containerColor = if (previewMode && isPaused) SelfwareColors.StateRunning else SelfwareColors.StateGuardrail,
                            contentColor = SelfwareColors.Canvas
                        ),
                        modifier = Modifier
                            .weight(1f)
                            .m3TouchTarget()
                            .testTag("control_kill_switch_btn")
                    ) {
                        Icon(
                            imageVector = if (previewMode && isPaused) Icons.Default.PlayArrow else Icons.Default.Stop,
                            contentDescription = null
                        )
                        Spacer(Modifier.width(6.dp))
                        Text(
                            if (previewMode && isPaused) "Resume Demo" else "Pause / Abort",
                            style = MaterialTheme.typography.labelLarge
                        )
                    }

                    IconButton(
                        onClick = {
                            SelfwareHaptics.tap(view)
                            scope.launch {
                                coordinator.pollApprovals(
                                    airGapHardLock = airGapHardLock,
                                    isPaired = isPaired,
                                    pairedEndpoint = pairedEndpoint,
                                    onPollLiveApprovals = onPollLiveApprovals
                                )
                                bumpUi()
                            }
                        },
                        modifier = Modifier
                            .m3TouchTarget()
                            .testTag("control_sync_approvals_btn")
                    ) {
                        Icon(
                            imageVector = Icons.Default.Refresh,
                            contentDescription = "Sync desktop approvals",
                            tint = SelfwareColors.TextPrimary
                        )
                    }
                }

                coordinator.displayedStatusNote?.let { note ->
                    Text(note, style = SelfwareTypography.MonoCode, color = SelfwareColors.TextMuted)
                }
                coordinator.displayedErrorNote?.let { err ->
                    Text(
                        err,
                        style = SelfwareTypography.MonoCode,
                        color = SelfwareColors.StateGuardrail,
                        modifier = Modifier.testTag("control_error_note")
                    )
                }
                coordinator.displayedLastReceipt?.let { receipt ->
                    Text(
                        receipt,
                        style = SelfwareTypography.MonoCode,
                        color = if (previewMode) SelfwareColors.StateApproval else SelfwareColors.StateVerified,
                        modifier = Modifier.testTag("control_last_receipt")
                    )
                }
            }
        }

        // 2. Honest Context & Compute Budget Gauge (`UNMEASURED` by default in production)
        Card(
            colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
            border = BorderStroke(1.dp, SelfwareColors.Hairline),
            shape = RoundedCornerShape(SelfwareMetrics.CardRadius),
            modifier = Modifier.fillMaxWidth()
        ) {
            Column(
                modifier = Modifier.padding(SelfwareMetrics.CardPadding),
                verticalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text("CONTEXT & BUDGET", style = SelfwareTypography.SectionLabel, color = SelfwareColors.TextMuted)
                    Spacer(Modifier.weight(1f))
                    HonestStatusBadge(budget.badgeLabel, budget.badgeLevel)
                }

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween
                ) {
                    Text("Context Window", style = MaterialTheme.typography.bodyLarge, color = SelfwareColors.TextSecondary)
                    Text(
                        budget.contextValueLabel,
                        style = SelfwareTypography.MonoBadge,
                        color = if (budget.isContextMeasured) SelfwareColors.TextPrimary else SelfwareColors.TextMuted,
                        modifier = Modifier.testTag("control_context_value")
                    )
                }
                LinearProgressIndicator(
                    progress = { budget.contextFraction },
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(6.dp)
                        .clip(RoundedCornerShape(999.dp)),
                    color = if (budget.contextFraction >= 0.80f) SelfwareColors.StateApproval else SelfwareColors.StateRunning,
                    trackColor = SelfwareColors.Hairline
                )

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween
                ) {
                    Text("Compute Budget", style = MaterialTheme.typography.bodyLarge, color = SelfwareColors.TextSecondary)
                    Text(
                        budget.computeValueLabel,
                        style = SelfwareTypography.MonoBadge,
                        color = if (budget.isComputeMeasured) SelfwareColors.TextPrimary else SelfwareColors.TextMuted,
                        modifier = Modifier.testTag("control_budget_value")
                    )
                }
                LinearProgressIndicator(
                    progress = { if (budget.isComputeMeasured) budget.computeBudgetFraction!!.coerceIn(0f, 1f) else 0f },
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(6.dp)
                        .clip(RoundedCornerShape(999.dp)),
                    color = SelfwareColors.PhiAmber,
                    trackColor = SelfwareColors.Hairline
                )
            }
        }

        // 3. Pending Permission Gates (`0` in production until real `/api/mesh/approvals` sync)
        FlowRow(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp)
        ) {
            Text(
                "PERMISSION GATES",
                style = SelfwareTypography.SectionLabel,
                color = if (displayedApprovals.isNotEmpty()) SelfwareColors.StateApproval else SelfwareColors.TextMuted
            )
            Spacer(Modifier.weight(1f))
            HonestStatusBadge(
                label = "${displayedApprovals.size} PENDING",
                level = if (displayedApprovals.isNotEmpty()) HonestStatusLevel.PARTIAL else HonestStatusLevel.INFO
            )
        }

        if (displayedApprovals.isEmpty()) {
            Card(
                colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
                border = BorderStroke(1.dp, SelfwareColors.Hairline),
                shape = RoundedCornerShape(SelfwareMetrics.CardRadius),
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("control_empty_approvals_card")
            ) {
                Text(
                    text = when {
                        previewMode -> "No sandbox demo approvals remaining."
                        airGapHardLock -> "0 pending remote approvals (Air-Gap Hard Lock enabled)."
                        !isPaired -> "0 pending remote approvals. Pair a desktop node in Models tab and tap Sync."
                        else -> "0 pending remote approvals from $pairedEndpoint. Tap Sync to poll /api/mesh/approvals."
                    },
                    style = MaterialTheme.typography.bodyLarge,
                    color = SelfwareColors.TextSecondary,
                    modifier = Modifier.padding(SelfwareMetrics.CardPadding)
                )
            }
        } else {
            displayedApprovals.forEach { approval ->
                Card(
                    colors = CardDefaults.cardColors(containerColor = SelfwareColors.PanelAlt),
                    border = BorderStroke(1.dp, SelfwareColors.StateApproval.copy(alpha = 0.6f)),
                    shape = RoundedCornerShape(SelfwareMetrics.CardRadius),
                    modifier = Modifier
                        .fillMaxWidth()
                        .m3TouchTarget()
                        .testTag("control_approval_card_${approval.approvalId}")
                        .clickable {
                            SelfwareHaptics.milestoneApproval(view)
                            activeSheetApproval = approval
                        }
                ) {
                    Column(
                        modifier = Modifier.padding(SelfwareMetrics.CardPadding),
                        verticalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        FlowRow(
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalArrangement = Arrangement.spacedBy(6.dp)
                        ) {
                            Text(approval.toolName, style = SelfwareTypography.MonoBadge, color = SelfwareColors.StateApproval)
                            Text(approval.riskLabel, style = SelfwareTypography.MonoCode, color = SelfwareColors.TextMuted)
                            if (approval.isLocalPreview || previewMode) {
                                HonestStatusBadge("PREVIEW", HonestStatusLevel.INFO)
                            }
                        }
                        Text(
                            approval.summary,
                            style = MaterialTheme.typography.bodyLarge,
                            fontWeight = FontWeight.Medium,
                            color = SelfwareColors.TextPrimary
                        )
                        Text(
                            "Tap to inspect unified diff & approve",
                            style = SelfwareTypography.MonoBadge,
                            color = SelfwareColors.PhiAmber
                        )
                    }
                }
            }
        }

        // 4. Swarm Worker Role Tabs
        Text("SWARM WORKERS", style = SelfwareTypography.SectionLabel, color = SelfwareColors.TextMuted)
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .horizontalScroll(rememberScrollState()),
            horizontalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            SwarmWorkerRole.entries.forEach { role ->
                val selected = selectedRole == role
                FilterChip(
                    selected = selected,
                    onClick = {
                        SelfwareHaptics.selection(view)
                        selectedRole = role
                    },
                    label = { Text(role.label, style = SelfwareTypography.MonoBadge) },
                    colors = FilterChipDefaults.filterChipColors(
                        containerColor = SelfwareColors.PanelAlt,
                        labelColor = SelfwareColors.TextPrimary,
                        selectedContainerColor = SelfwareColors.PhiAmber,
                        selectedLabelColor = SelfwareColors.Canvas
                    ),
                    border = FilterChipDefaults.filterChipBorder(
                        enabled = true,
                        selected = selected,
                        borderColor = SelfwareColors.Hairline
                    ),
                    modifier = Modifier
                        .m3TouchTarget()
                        .testTag("control_role_tab_${role.label.lowercase(Locale.US)}")
                )
            }
        }

        // 5. Collapsible PDVR Trace Cards (`0` in production unless measured trace cards arrive)
        Text("PDVR TRACE", style = SelfwareTypography.SectionLabel, color = SelfwareColors.TextMuted)
        if (filteredCards.isEmpty()) {
            Card(
                colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
                border = BorderStroke(1.dp, SelfwareColors.Hairline),
                shape = RoundedCornerShape(SelfwareMetrics.CardRadius),
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("control_empty_pdvr_card")
            ) {
                Text(
                    text = "No live PDVR trace steps recorded in this session.",
                    style = MaterialTheme.typography.bodyLarge,
                    color = SelfwareColors.TextSecondary,
                    modifier = Modifier.padding(SelfwareMetrics.CardPadding)
                )
            }
        } else {
            filteredCards.forEach { card ->
                val isExpanded = card.id in expandedCards
                Card(
                    colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
                    border = BorderStroke(1.dp, SelfwareColors.Hairline),
                    shape = RoundedCornerShape(SelfwareMetrics.CardRadius),
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("control_pdvr_${card.id}")
                ) {
                    Column(
                        modifier = Modifier.padding(SelfwareMetrics.CardPadding),
                        verticalArrangement = Arrangement.spacedBy(10.dp)
                    ) {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .m3TouchTarget()
                                .clickable {
                                    SelfwareHaptics.tap(view)
                                    expandedCards = if (isExpanded) expandedCards - card.id else expandedCards + card.id
                                },
                            verticalAlignment = Alignment.Top,
                            horizontalArrangement = Arrangement.spacedBy(10.dp)
                        ) {
                            Box(
                                modifier = Modifier
                                    .padding(top = 6.dp)
                                    .size(10.dp)
                                    .background(card.state.color, CircleShape)
                            )
                            Column(
                                modifier = Modifier.weight(1f),
                                verticalArrangement = Arrangement.spacedBy(4.dp)
                            ) {
                                FlowRow(
                                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                                    verticalArrangement = Arrangement.spacedBy(4.dp)
                                ) {
                                    Text("${card.stepLabel} · ${card.role.label}", style = SelfwareTypography.MonoCode, color = SelfwareColors.TextMuted)
                                    HonestStatusBadge(card.state.label, card.state.badgeLevel)
                                }
                                Text(
                                    card.title,
                                    style = MaterialTheme.typography.titleMedium,
                                    color = SelfwareColors.TextPrimary
                                )
                                Text(
                                    "${card.durationMs}ms · ${card.tokensUsed} tok",
                                    style = SelfwareTypography.MonoCode,
                                    color = SelfwareColors.TextSecondary
                                )
                            }
                            Icon(
                                imageVector = if (isExpanded) Icons.Default.ExpandLess else Icons.Default.ExpandMore,
                                contentDescription = if (isExpanded) "Collapse step" else "Expand step",
                                tint = SelfwareColors.TextMuted
                            )
                        }

                        if (isExpanded) {
                            HorizontalDivider(color = SelfwareColors.Hairline)
                            Text(
                                text = card.filePath,
                                style = SelfwareTypography.MonoCode,
                                color = SelfwareColors.StateRunning,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis
                            )
                            PdvrPhaseLine("PLAN", card.plan)
                            PdvrPhaseLine("DO", card.action)
                            PdvrPhaseLine("VERIFY", card.verify)
                            PdvrPhaseLine("REFLECT", card.reflect)
                        }
                    }
                }
            }
        }

        // 6. Frost Recovery Checkpoint Timeline (`0` in production unless real vault snapshots exist)
        Card(
            colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
            border = BorderStroke(1.dp, SelfwareColors.Hairline),
            shape = RoundedCornerShape(SelfwareMetrics.CardRadius),
            modifier = Modifier.fillMaxWidth()
        ) {
            Column(
                modifier = Modifier.padding(SelfwareMetrics.CardPadding),
                verticalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .m3TouchTarget()
                        .clickable {
                            SelfwareHaptics.tap(view)
                            showCheckpoints = !showCheckpoints
                        },
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text(
                        "FROST RECOVERY (${displayedCheckpoints.size})",
                        style = SelfwareTypography.SectionLabel,
                        color = SelfwareColors.TextMuted
                    )
                    Icon(
                        imageVector = if (showCheckpoints) Icons.Default.ExpandLess else Icons.Default.ExpandMore,
                        contentDescription = "Toggle Frost Recovery checkpoints",
                        tint = SelfwareColors.TextMuted
                    )
                }

                if (showCheckpoints) {
                    if (displayedCheckpoints.isEmpty()) {
                        Text(
                            text = "No vaulted rollback checkpoints available yet.",
                            style = MaterialTheme.typography.bodyLarge,
                            color = SelfwareColors.TextSecondary
                        )
                    } else {
                        displayedCheckpoints.forEach { ckpt ->
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .background(SelfwareColors.PanelAlt, RoundedCornerShape(10.dp))
                                    .padding(12.dp),
                                horizontalArrangement = Arrangement.SpaceBetween,
                                verticalAlignment = Alignment.CenterVertically
                            ) {
                                Column(modifier = Modifier.weight(1f)) {
                                    Text(ckpt.label, style = MaterialTheme.typography.bodyLarge, color = SelfwareColors.TextPrimary)
                                    Text("${ckpt.id} · ${ckpt.timestamp}", style = SelfwareTypography.MonoCode, color = SelfwareColors.TextMuted)
                                }
                                OutlinedButton(
                                    onClick = {
                                        SelfwareHaptics.tap(view)
                                        scope.launch {
                                            coordinator.resumeCheckpoint(ckpt, onResumeCheckpoint)
                                            bumpUi()
                                        }
                                    },
                                    modifier = Modifier
                                        .m3TouchTarget()
                                        .testTag("control_resume_ckpt_${ckpt.id}")
                                ) {
                                    Text("Resume", style = SelfwareTypography.MonoBadge)
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // Draggable 50% / 90% Detent Approval & Single-Column Unified Diff ModalBottomSheet
    activeSheetApproval?.let { approval ->
        val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = false)
        var showModifyInput by remember(approval.approvalId) { mutableStateOf(false) }
        var modifyNote by remember(approval.approvalId) { mutableStateOf("") }
        var sheetError by remember(approval.approvalId) { mutableStateOf<String?>(null) }
        val isPreviewCard = previewMode || approval.isLocalPreview

        ModalBottomSheet(
            onDismissRequest = { if (!isSubmittingDecision) activeSheetApproval = null },
            sheetState = sheetState,
            containerColor = SelfwareColors.Panel
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .navigationBarsPadding()
                    .padding(horizontal = SelfwareMetrics.ScreenPadding)
                    .padding(bottom = 12.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp)
                ) {
                    HonestStatusBadge(approval.toolName.uppercase(Locale.US), HonestStatusLevel.PARTIAL)
                    Text(
                        approval.riskLabel,
                        style = SelfwareTypography.MonoCode,
                        color = SelfwareColors.TextSecondary,
                        modifier = Modifier.align(Alignment.CenterVertically)
                    )
                    if (isPreviewCard) {
                        HonestStatusBadge("PREVIEW SANDBOX", HonestStatusLevel.INFO)
                    } else {
                        HonestStatusBadge("HARDWARE BIOMETRIC REQUIRED", HonestStatusLevel.INFO)
                    }
                }

                Text(
                    text = approval.summary,
                    style = MaterialTheme.typography.titleMedium,
                    color = SelfwareColors.TextPrimary,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis
                )

                Text(
                    text = "UNIFIED DIFF · sha256 ${approval.payloadSha256.take(16)}…",
                    style = SelfwareTypography.MonoCode,
                    color = SelfwareColors.TextMuted,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis
                )

                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(max = 112.dp)
                        .background(SelfwareColors.Canvas, RoundedCornerShape(10.dp))
                        .padding(8.dp)
                        .verticalScroll(rememberScrollState())
                        .horizontalScroll(rememberScrollState())
                ) {
                    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                        approval.diffOrPreview.lines().forEach { line ->
                            val (fg, bg) = when {
                                line.startsWith("+") && !line.startsWith("+++") ->
                                    SelfwareColors.StateVerified to SelfwareColors.StateVerified.copy(alpha = 0.14f)
                                line.startsWith("-") && !line.startsWith("---") ->
                                    SelfwareColors.StateGuardrail to SelfwareColors.StateGuardrail.copy(alpha = 0.14f)
                                line.startsWith("@@") ->
                                    SelfwareColors.StateRunning to SelfwareColors.StateRunning.copy(alpha = 0.10f)
                                else ->
                                    SelfwareColors.TextSecondary to Color.Transparent
                            }
                            Text(
                                text = line.ifEmpty { " " },
                                style = SelfwareTypography.MonoCode,
                                color = fg,
                                modifier = Modifier
                                    .background(bg)
                                    .padding(horizontal = 6.dp, vertical = 1.dp)
                            )
                        }
                    }
                }

                if (showModifyInput) {
                    OutlinedTextField(
                        value = modifyNote,
                        onValueChange = { modifyNote = it },
                        placeholder = { Text("Constraint or edit note…") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth()
                    )
                }

                sheetError?.let { errText ->
                    Text(
                        text = errText,
                        style = SelfwareTypography.MonoCode,
                        color = SelfwareColors.StateGuardrail,
                        modifier = Modifier.testTag("approval_sheet_error")
                    )
                }

                HorizontalDivider(color = SelfwareColors.Hairline)

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    OutlinedButton(
                        enabled = !isSubmittingDecision,
                        onClick = {
                            isSubmittingDecision = true
                            sheetError = null
                            scope.launch {
                                val committed = coordinator.decideApproval(
                                    approval = approval,
                                    decision = "deny",
                                    onDecideLiveApproval = onDecideLiveApproval,
                                    legacyFallbackSigner = onSignApprovalDecision
                                )
                                isSubmittingDecision = false
                                bumpUi()
                                if (committed) {
                                    SelfwareHaptics.milestoneGuardrail(view)
                                    activeSheetApproval = null
                                } else {
                                    SelfwareHaptics.milestoneGuardrail(view)
                                    sheetError = coordinator.displayedErrorNote
                                }
                            }
                        },
                        border = BorderStroke(1.dp, SelfwareColors.StateGuardrail),
                        contentPadding = PaddingValues(horizontal = 8.dp, vertical = 8.dp),
                        modifier = Modifier
                            .weight(1f)
                            .m3TouchTarget()
                            .testTag("approval_sheet_reject")
                    ) {
                        Text(
                            "Reject",
                            color = SelfwareColors.StateGuardrail,
                            style = MaterialTheme.typography.labelLarge,
                            maxLines = 1,
                            softWrap = false
                        )
                    }

                    if (isPreviewCard) {
                        OutlinedButton(
                            enabled = !isSubmittingDecision,
                            onClick = {
                                if (showModifyInput) {
                                    SelfwareHaptics.milestoneApproval(view)
                                    scope.launch {
                                        coordinator.decideApproval(
                                            approval = approval,
                                            decision = "deny",
                                            onDecideLiveApproval = null
                                        )
                                        bumpUi()
                                        activeSheetApproval = null
                                    }
                                } else {
                                    SelfwareHaptics.selection(view)
                                    showModifyInput = true
                                }
                            },
                            border = BorderStroke(1.dp, SelfwareColors.StateApproval),
                            contentPadding = PaddingValues(horizontal = 8.dp, vertical = 8.dp),
                            modifier = Modifier
                                .weight(1f)
                                .m3TouchTarget()
                                .testTag("approval_sheet_modify")
                        ) {
                            Text(
                                if (showModifyInput) "Send" else "Modify",
                                color = SelfwareColors.StateApproval,
                                style = MaterialTheme.typography.labelLarge,
                                maxLines = 1,
                                softWrap = false
                            )
                        }
                    }

                    Button(
                        enabled = !isSubmittingDecision,
                        onClick = {
                            isSubmittingDecision = true
                            sheetError = null
                            scope.launch {
                                val committed = coordinator.decideApproval(
                                    approval = approval,
                                    decision = "once",
                                    onDecideLiveApproval = onDecideLiveApproval,
                                    legacyFallbackSigner = onSignApprovalDecision
                                )
                                isSubmittingDecision = false
                                bumpUi()
                                if (committed) {
                                    SelfwareHaptics.milestoneVerified(view)
                                    activeSheetApproval = null
                                } else {
                                    SelfwareHaptics.milestoneGuardrail(view)
                                    sheetError = coordinator.displayedErrorNote
                                }
                            }
                        },
                        colors = ButtonDefaults.buttonColors(
                            containerColor = SelfwareColors.StateVerified,
                            contentColor = SelfwareColors.Canvas
                        ),
                        contentPadding = PaddingValues(horizontal = 8.dp, vertical = 8.dp),
                        modifier = Modifier
                            .weight(1f)
                            .m3TouchTarget()
                            .testTag("approval_sheet_approve")
                    ) {
                        Text(
                            "Approve",
                            style = MaterialTheme.typography.labelLarge,
                            maxLines = 1,
                            softWrap = false
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun PdvrPhaseLine(phase: String, body: String) {
    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
        Text(phase, style = SelfwareTypography.SectionLabel, color = SelfwareColors.TextMuted)
        Text(body, style = MaterialTheme.typography.bodyLarge, color = SelfwareColors.TextSecondary)
    }
}
