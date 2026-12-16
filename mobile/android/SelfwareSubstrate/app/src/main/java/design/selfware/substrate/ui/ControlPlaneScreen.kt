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
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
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
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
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
import design.selfware.substrate.bridge.AirGapTransferPolicyController
import design.selfware.substrate.bridge.HardwareApprovalAssertion
import design.selfware.substrate.bridge.SovereignLanChannelValidator
import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import design.selfware.substrate.bridge.VerifiedLanHttpResponse
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.InetAddress
import java.net.URL
import java.security.SecureRandom
import java.util.Locale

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
    val serverNonce: String = "",
    val isLocalPreview: Boolean = false
) {
    fun hasValidNonce(): Boolean {
        val clean = serverNonce.trim()
        return clean.length >= StrongBoxKeystoreManager.MIN_APPROVAL_NONCE_LEN &&
            clean.none { it.isWhitespace() || it.code < 0x20 }
    }

    fun matchesCanonicalPayloadSha256(): Boolean =
        SovereignLanChannelValidator.verifyApprovalPayloadSha256(
            toolName = toolName,
            diffOrPreview = diffOrPreview,
            claimedSha256 = payloadSha256
        )
}

data class FrostCheckpointEntry(
    val id: String,
    val label: String,
    val timestamp: String,
    val state: TraceStepState
)

/** Explicit live remote approval lifecycle (`P0 #3`). */
enum class LiveApprovalLifecycleState {
    PENDING,
    SUBMITTING,
    APPROVED,
    DENIED
}

/** Structured outcome of a remote or preview approval interaction (`P0 #3`, `AGENTS.md` Rule 3). */
sealed class ApprovalTransactionOutcome {
    data class PreviewSandboxSimulated(
        val approvalId: String,
        val sandboxMessage: String
    ) : ApprovalTransactionOutcome()

    data class CommittedRemoteReceipt(
        val approvalId: String,
        val finalState: LiveApprovalLifecycleState,
        val serverReceipt: String,
        val statusCode: Int
    ) : ApprovalTransactionOutcome()

    data class BlockedFailClosed(
        val approvalId: String,
        val reason: String
    ) : ApprovalTransactionOutcome()
}

/**
 * Validates whether [rawUrl] is a syntactically AND DNS-resolved sovereign LAN endpoint (`P0 #4`).
 * Blocks DNS rebinding (`[192.168.1.5, 8.8.8.8]`), dotted-host spoofing (`10.1.2.3.attacker.com`),
 * cloud IMDS (`169.254.169.254`, `100.100.100.200`, `fd00:ec2::254`), and public WAN hosts.
 */
internal fun isSovereignLanEndpoint(
    rawUrl: String,
    dnsResolver: (String) -> Array<InetAddress> = SovereignLanChannelValidator.defaultDnsResolver
): Boolean = SovereignLanChannelValidator.isValidSovereignLanEndpoint(rawUrl, dnsResolver)

/**
 * Authenticated, zero-redirect, resolved-IP pinned LAN control-plane HTTP client (`P0 #4`).
 */
class SovereignLanControlClient(
    private val policyController: AirGapTransferPolicyController = AirGapTransferPolicyController.global,
    private val dnsResolver: (String) -> Array<InetAddress> = SovereignLanChannelValidator.defaultDnsResolver,
    private val connectionFactory: (URL) -> HttpURLConnection = { url -> url.openConnection() as HttpURLConnection }
) {
    /**
     * Polls `/api/mesh/approvals` over a literal-IP-pinned, zero-redirect socket,
     * verifies the response `X-Selfware-Transcript-MAC`, and filters/verifies every approval's
     * `serverNonce` (`>= 16` chars) and `payloadSha256 == sha256Hex(toolName + "\n" + diffOrPreview)`
     * BEFORE returning (`P0 #4`).
     */
    fun fetchVerifiedPendingApprovals(
        pairedEndpoint: String,
        sessionKey: ByteArray,
        requestNonce: String = generateFreshNonceHex()
    ): List<MobilePendingApproval> {
        val base = pairedEndpoint.trim().trimEnd('/')
        val resp = SovereignLanChannelValidator.executeAuthenticatedLanRequest(
            endpointUrl = "$base/api/mesh/approvals",
            method = "GET",
            requestNonce = requestNonce,
            sessionKey = sessionKey,
            requestBodyUtf8 = null,
            policyController = policyController,
            dnsResolver = dnsResolver,
            connectionFactory = connectionFactory
        )
        if (!resp.is2xx) {
            throw SecurityException("LAN approvals poll failed with HTTP ${resp.statusCode}.")
        }
        return parseAndVerifyRemoteApprovalsJson(resp.bodyUtf8)
    }

    /**
     * Submits a hardware-signed [HardwareApprovalAssertion] to `/api/mesh/approvals/{id}/decide`
     * over a literal-IP-pinned, zero-redirect socket and verifies `2xx` + mutual `X-Selfware-Transcript-MAC` (`P0 #3` + `P0 #4`).
     */
    fun submitSignedApprovalDecision(
        pairedEndpoint: String,
        sessionKey: ByteArray,
        approval: MobilePendingApproval,
        decision: String,
        assertion: HardwareApprovalAssertion,
        modifyNote: String? = null
    ): VerifiedLanHttpResponse {
        val base = pairedEndpoint.trim().trimEnd('/')
        val bodyJson = JSONObject().apply {
            put("approval_id", approval.approvalId)
            put("tool_name", approval.toolName)
            put("decision", decision.trim().lowercase(Locale.US))
            put("server_nonce", approval.serverNonce.trim())
            put("payload_sha256", approval.payloadSha256.trim().lowercase(Locale.US))
            put("signature_base64", assertion.signatureBase64)
            put("public_key_base64", assertion.publicKeyBase64)
            put("key_provenance", assertion.provenance.wireName)
            put("timestamp_ms", assertion.timestampMs)
            if (!modifyNote.isNullOrBlank()) {
                put("modify_note", modifyNote.trim())
            }
        }.toString()

        return SovereignLanChannelValidator.executeAuthenticatedLanRequest(
            endpointUrl = "$base/api/mesh/approvals/${approval.approvalId}/decide",
            method = "POST",
            requestNonce = approval.serverNonce.trim(),
            sessionKey = sessionKey,
            requestBodyUtf8 = bodyJson,
            policyController = policyController,
            dnsResolver = dnsResolver,
            connectionFactory = connectionFactory
        )
    }

    companion object {
        fun generateFreshNonceHex(numBytes: Int = 16): String {
            val bytes = ByteArray(numBytes.coerceAtLeast(16))
            SecureRandom().nextBytes(bytes)
            return bytes.joinToString("") { b -> String.format(Locale.US, "%02x", b.toInt() and 0xFF) }
        }

        /**
         * Parses remote approvals JSON and enforces fail-closed `server_nonce` (`>= 16` chars),
         * `isLocalPreview == false`, and `payload_sha256 == sha256Hex(toolName + "\n" + diffOrPreview)`
         * on EVERY item before displaying (`P0 #3` + `P0 #4`).
         * Throws [SecurityException] if any remote approval carries a tampered `payload_sha256` or invalid nonce.
         */
        fun parseAndVerifyRemoteApprovalsJson(rawJson: String): List<MobilePendingApproval> {
            val trimmed = rawJson.trim()
            val arr: JSONArray = try {
                when {
                    trimmed.startsWith("[") -> JSONArray(trimmed)
                    trimmed.startsWith("{") -> {
                        val root = JSONObject(trimmed)
                        root.optJSONArray("approvals") ?: JSONArray()
                    }
                    else -> throw SecurityException("Malformed remote approvals JSON payload.")
                }
            } catch (sec: SecurityException) {
                throw sec
            } catch (err: Exception) {
                throw SecurityException("Malformed remote approvals JSON payload: ${err.message}", err)
            }
            val verified = mutableListOf<MobilePendingApproval>()
            for (i in 0 until arr.length()) {
                val obj = arr.optJSONObject(i)
                    ?: throw SecurityException("Malformed approval object at index $i.")
                if (obj.optBoolean("is_local_preview", false) || obj.optBoolean("isLocalPreview", false)) {
                    throw SecurityException("Remote LAN channel attempted to inject isLocalPreview=true card.")
                }
                val approvalId = obj.optString("approval_id", obj.optString("approvalId", "")).trim()
                val toolName = obj.optString("tool_name", obj.optString("toolName", "")).trim()
                val riskLabel = obj.optString("risk_label", obj.optString("riskLabel", "[remote tool]")).trim()
                val summary = obj.optString("summary", "").trim()
                val diff = if (obj.has("diff_or_preview")) {
                    obj.optString("diff_or_preview", "")
                } else {
                    obj.optString("diffOrPreview", "")
                }
                val sha = obj.optString("payload_sha256", obj.optString("payloadSha256", "")).trim()
                val nonce = obj.optString("server_nonce", obj.optString("serverNonce", "")).trim()

                if (approvalId.isEmpty() || toolName.isEmpty()) {
                    throw SecurityException("Remote approval missing approval_id or tool_name.")
                }
                val candidate = MobilePendingApproval(
                    approvalId = approvalId,
                    toolName = toolName,
                    riskLabel = riskLabel,
                    summary = summary,
                    diffOrPreview = diff,
                    payloadSha256 = sha,
                    serverNonce = nonce,
                    isLocalPreview = false
                )
                if (!candidate.hasValidNonce()) {
                    throw SecurityException("Remote approval '$approvalId' rejected: missing or short server_nonce (<16 chars).")
                }
                if (!candidate.matchesCanonicalPayloadSha256()) {
                    throw SecurityException("Remote approval '$approvalId' rejected: payload_sha256 mismatch against diff payload.")
                }
                verified.add(candidate)
            }
            return verified
        }
    }
}

/**
 * Transactional, fail-closed state machine coordinating preview sandbox isolation and
 * hardware-attested, nonce-bound, server-confirmed remote approvals (`P0 #3`).
 *
 * Invariants:
 * 1. `previewApprovals` (`isLocalPreview == true`) are strictly isolated in a local preview sandbox
 *    and can NEVER mutate `livePendingApprovals`, trigger remote HTTP requests, or synthesize live receipts.
 * 2. Live remote approvals require:
 *    - `airGapHardLock == false` and `!policyController.isHardLocked`,
 *    - non-blank `serverNonce` (`>= 16` chars) + verified `payloadSha256 == sha256Hex(toolName + "\n" + diffOrPreview)`,
 *    - non-null, cryptographically verified [HardwareApprovalAssertion] with `HARDWARE_STRONGBOX` or `HARDWARE_TEE` provenance,
 *    - verified `200..299` authenticated server response.
 * 3. On ANY missing/null signature, software/legacy key provenance, or missing/non-`2xx` server receipt,
 *    the approval card stays in `livePendingApprovals` (`PENDING`), `lastReceipt` is NEVER set to
 *    `"Approved once: ..."`, `blockedBanner` surfaces `"BLOCKED: Hardware signature or server receipt missing"`,
 *    and `onGuardrailBlocked` fires.
 */
class RemoteApprovalTransactionCoordinator(
    initialPreviewApprovals: List<MobilePendingApproval> = listOf(PreviewApprovalCard),
    initialLiveApprovals: List<MobilePendingApproval> = emptyList(),
    private val policyController: AirGapTransferPolicyController = AirGapTransferPolicyController.global
) {
    val previewApprovals: MutableList<MobilePendingApproval> =
        initialPreviewApprovals.filter { it.isLocalPreview }.toMutableList()

    val livePendingApprovals: MutableList<MobilePendingApproval> =
        initialLiveApprovals.filter { !it.isLocalPreview }.toMutableList()

    private val lifecycleStates = mutableMapOf<String, LiveApprovalLifecycleState>().apply {
        livePendingApprovals.forEach { put(it.approvalId, LiveApprovalLifecycleState.PENDING) }
    }

    var lastReceipt: String? = null
        private set

    var blockedBanner: String? = null
        private set

    var previewSandboxBanner: String? = null
        private set

    var guardrailTrippedCount: Int = 0
        private set

    var verifiedCommitCount: Int = 0
        private set

    fun stateFor(approvalId: String): LiveApprovalLifecycleState =
        lifecycleStates[approvalId] ?: LiveApprovalLifecycleState.PENDING

    fun enqueueVerifiedLiveApprovals(approvals: List<MobilePendingApproval>) {
        for (item in approvals) {
            require(!item.isLocalPreview) { "Preview cards must never enter livePendingApprovals." }
            if (!item.hasValidNonce() || !item.matchesCanonicalPayloadSha256()) {
                guardrailTrippedCount += 1
                blockedBanner = "$BLOCKED_RECEIPT_PREFIX (invalid server nonce or payload SHA-256)"
                throw SecurityException(blockedBanner!!)
            }
            val existingIdx = livePendingApprovals.indexOfFirst { it.approvalId == item.approvalId }
            if (existingIdx >= 0) {
                livePendingApprovals[existingIdx] = item
            } else {
                livePendingApprovals.add(item)
            }
            lifecycleStates[item.approvalId] = LiveApprovalLifecycleState.PENDING
        }
    }

    fun executeDecision(
        approval: MobilePendingApproval,
        decision: String,
        airGapHardLock: Boolean,
        modifyNote: String? = null,
        onSignHardwareApproval: ((MobilePendingApproval, String) -> HardwareApprovalAssertion?)? = null,
        onSubmitRemoteDecision: ((MobilePendingApproval, String, HardwareApprovalAssertion, String?) -> VerifiedLanHttpResponse?)? = null,
        onGuardrailHaptic: () -> Unit = {},
        onVerifiedHaptic: () -> Unit = {}
    ): ApprovalTransactionOutcome {
        val cleanDecision = decision.trim().lowercase(Locale.US)

        // 1. Strict Preview Sandbox Isolation: NEVER mutate livePendingApprovals or set live lastReceipt.
        if (approval.isLocalPreview) {
            val detail = if (cleanDecision == "modify" && !modifyNote.isNullOrBlank()) {
                "$cleanDecision (${modifyNote.trim()})"
            } else {
                cleanDecision
            }
            val msg = "[PREVIEW SANDBOX] Simulated '$detail' on ${approval.toolName} — NO REMOTE MUTATION"
            previewSandboxBanner = msg
            return ApprovalTransactionOutcome.PreviewSandboxSimulated(
                approvalId = approval.approvalId,
                sandboxMessage = msg
            )
        }

        fun failClosed(detail: String): ApprovalTransactionOutcome.BlockedFailClosed {
            lifecycleStates[approval.approvalId] = LiveApprovalLifecycleState.PENDING
            guardrailTrippedCount += 1
            val message = "$BLOCKED_RECEIPT_PREFIX ($detail)"
            blockedBanner = message
            onGuardrailHaptic()
            return ApprovalTransactionOutcome.BlockedFailClosed(
                approvalId = approval.approvalId,
                reason = message
            )
        }

        if (livePendingApprovals.none { it.approvalId == approval.approvalId }) {
            return failClosed("approval not present in livePendingApprovals")
        }

        if (airGapHardLock || policyController.isHardLocked) {
            return failClosed("Air-Gap Hard Lock engaged")
        }

        if (!approval.hasValidNonce()) {
            return failClosed("serverNonce missing or < 16 chars")
        }

        if (!approval.matchesCanonicalPayloadSha256()) {
            return failClosed("payloadSha256 mismatch against unified diff")
        }

        if (onSignHardwareApproval == null) {
            return failClosed("hardware approval signer unavailable")
        }

        val assertion = try {
            onSignHardwareApproval(approval, cleanDecision)
        } catch (err: Throwable) {
            return failClosed("hardware signing error: ${err.message ?: err.javaClass.simpleName}")
        }

        if (assertion == null) {
            return failClosed("hardware signature returned null")
        }

        if (!assertion.provenance.isHardwareBacked) {
            return failClosed("untrusted key provenance ${assertion.provenance.name}")
        }

        val signatureValid = StrongBoxKeystoreManager.verifyHardwareApprovalAssertion(
            assertion = assertion,
            expectedApprovalId = approval.approvalId,
            expectedDecision = cleanDecision,
            expectedNonce = approval.serverNonce,
            expectedPayloadSha256 = approval.payloadSha256
        )
        if (!signatureValid) {
            return failClosed("hardware ECDSA assertion failed cryptographic verification")
        }

        if (onSubmitRemoteDecision == null) {
            return failClosed("authenticated LAN transport unavailable")
        }

        // Transition PENDING -> SUBMITTING only after local hardware signature & SHA-256 checks pass.
        lifecycleStates[approval.approvalId] = LiveApprovalLifecycleState.SUBMITTING

        val response = try {
            onSubmitRemoteDecision(approval, cleanDecision, assertion, modifyNote)
        } catch (err: Throwable) {
            return failClosed("LAN server transport rejected: ${err.message ?: err.javaClass.simpleName}")
        }

        if (response == null || !response.is2xx) {
            val codeLabel = response?.statusCode?.toString() ?: "no-receipt"
            return failClosed("server returned non-2xx ($codeLabel)")
        }

        // Verified 200..299 authenticated server receipt -> commit terminal transition & remove from livePendingApprovals.
        val terminalState = if (cleanDecision == "deny" || cleanDecision == "reject") {
            LiveApprovalLifecycleState.DENIED
        } else {
            LiveApprovalLifecycleState.APPROVED
        }
        lifecycleStates[approval.approvalId] = terminalState
        livePendingApprovals.removeAll { it.approvalId == approval.approvalId }
        blockedBanner = null
        verifiedCommitCount += 1
        val receiptSummary = runCatching {
            val obj = JSONObject(response.bodyUtf8)
            obj.optString("receipt", "").takeIf { it.isNotBlank() }
        }.getOrNull() ?: "Verified HTTP ${response.statusCode} (${terminalState.name.lowercase(Locale.US)}): ${approval.toolName} [mac:${response.transcriptMacHex.take(12)}]"
        lastReceipt = receiptSummary
        onVerifiedHaptic()

        return ApprovalTransactionOutcome.CommittedRemoteReceipt(
            approvalId = approval.approvalId,
            finalState = terminalState,
            serverReceipt = receiptSummary,
            statusCode = response.statusCode
        )
    }

    companion object {
        const val BLOCKED_RECEIPT_PREFIX: String =
            "BLOCKED: Hardware signature or server receipt missing"
    }
}

private const val PREVIEW_DIFF_TEXT = """@@ -24,3 +24,3 @@
-    val Canvas = Color(0xFF0A0C0E)
-    val TextMuted = Color(0xFF6E7F91) // 3.85:1
+    val Canvas = Color(0xFF0D1117)
+    val TextMuted = Color(0xFF8B98A8) // 4.8:1 AA"""

internal val PreviewApprovalCard = MobilePendingApproval(
    approvalId = "appr_preview_01",
    toolName = "file_edit",
    riskLabel = "[writes workspace]",
    summary = "Tighten WCAG contrast tokens & 48dp touch targets in SelfwareTheme.kt",
    diffOrPreview = PREVIEW_DIFF_TEXT,
    payloadSha256 = SovereignLanChannelValidator.computeApprovalPayloadSha256("file_edit", PREVIEW_DIFF_TEXT),
    serverNonce = "",
    isLocalPreview = true
)

private val PreviewPdvrCards = listOf(
    PdvrTraceCardModel(
        id = "pdvr-1",
        stepLabel = "Step 1",
        title = "Audit mobile contrast & touch ergonomics",
        role = SwarmWorkerRole.ARCHITECT,
        state = TraceStepState.VERIFIED,
        filePath = "mobile/android/SelfwareSubstrate/app/src/main/java/design/selfware/substrate/ui/SelfwareTheme.kt",
        durationMs = 420,
        tokensUsed = 1840,
        plan = "Verify all text/surface pairs hit WCAG AA >= 4.5:1 and enforce 48dp minimums.",
        action = "Upgraded to elevated #0D1117/#161B22/#1C232D surfaces and #8B98A8 muted text.",
        verify = "ControlPlaneP0P1SecurityUnitTest passed all contrast & typography checks.",
        reflect = "Zero pure-black voids; muted labels clear 5.39:1 (>= 4.8:1 AA) on elevated panels."
    ),
    PdvrTraceCardModel(
        id = "pdvr-2",
        stepLabel = "Step 2",
        title = "Apply transactional hardware-attested approval & diff sheet",
        role = SwarmWorkerRole.CODER,
        state = TraceStepState.APPROVAL,
        filePath = "mobile/android/SelfwareSubstrate/app/src/main/java/design/selfware/substrate/ui/ControlPlaneScreen.kt",
        durationMs = 680,
        tokensUsed = 3120,
        plan = "Require serverNonce >= 16, payloadSha256 match, hardware StrongBox/TEE signature, and verified 2xx MAC receipt.",
        action = "Awaiting hardware-signed human gate approval before committing edit to desktop workspace.",
        verify = "Pending verified 2xx authenticated server receipt (Ask-First mode).",
        reflect = "Preview demo cards isolated strictly inside LOCAL PREVIEW SANDBOX."
    ),
    PdvrTraceCardModel(
        id = "pdvr-3",
        stepLabel = "Step 3",
        title = "Validate resolved-IP pinned LAN channel & air-gap quiescence",
        role = SwarmWorkerRole.TESTER,
        state = TraceStepState.RUNNING,
        filePath = "mobile/android/SelfwareSubstrate/app/src/test/java/design/selfware/substrate/ControlPlaneP0P1SecurityUnitTest.kt",
        durationMs = 910,
        tokensUsed = 1290,
        plan = "Run JUnit P0/P1 security suite against DNS rebinding, 3xx redirects, IMDS, and MAC checks.",
        action = "Executing unit verification across bridge, theme, models, privacy, and renderer.",
        verify = "Zero cloud egress observed in Rust + Android TrafficStats.",
        reflect = "Preserve all existing Compose testTags."
    ),
    PdvrTraceCardModel(
        id = "pdvr-4",
        stepLabel = "Step 4",
        title = "Sweep sibling views for fail-closed telemetry & fencing",
        role = SwarmWorkerRole.REVIEWER,
        state = TraceStepState.VERIFIED,
        filePath = "mobile/android/SelfwareSubstrate/app/src/main/java/design/selfware/substrate/ui/SubstrateRenderer.kt",
        durationMs = 310,
        tokensUsed = 940,
        plan = "Apply AGENTS.md Rule 3 & Rule 5 across Control, Privacy, Models, and Renderer.",
        action = "Added StrictPrivacySnapshotParser fail-closed decoding and (opGeneration, appId, expectedVersion) fencing.",
        verify = "Stale completions dropped; failed dispatches roll back optimistic widget overrides.",
        reflect = "Single-column flow keeps primary controls in 48dp thumb reach."
    )
)

private val PreviewCheckpoints = listOf(
    FrostCheckpointEntry("ckpt-0918-b", "Pre-diff clean tree", "07:42", TraceStepState.VERIFIED),
    FrostCheckpointEntry("ckpt-0918-a", "Theme & WCAG pass", "07:36", TraceStepState.VERIFIED)
)

/**
 * Turnkey modal overlay wrapper so `MainActivity.kt` can mount the hardened Control Plane in ~5 lines.
 */
@Composable
fun ControlPlaneModalOverlay(
    visible: Boolean,
    airGapHardLock: Boolean,
    onClose: () -> Unit,
    pairedEndpoint: String? = null,
    lanSessionKey: ByteArray? = null,
    initialLiveApprovals: List<MobilePendingApproval> = emptyList(),
    onSignHardwareApproval: ((MobilePendingApproval, String) -> HardwareApprovalAssertion?)? = null,
    modifier: Modifier = Modifier
) {
    if (!visible) return
    ProvidePassAOledDarkPalette {
        Surface(
            color = SelfwareColors.OledCanvas,
            contentColor = SelfwareColors.OledTextPrimary,
            modifier = modifier
                .fillMaxSize()
                .safeDrawingPadding()
                .testTag("sheet_control_plane")
        ) {
            Column(modifier = Modifier.fillMaxSize()) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = SelfwareMetrics.ScreenPadding, vertical = 8.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text(
                        text = "SOVEREIGN CONTROL PLANE",
                        style = SelfwareTypography.SectionLabel,
                        color = SelfwareColors.OledTextPrimary
                    )
                    IconButton(
                        onClick = onClose,
                        modifier = Modifier
                            .m3TouchTarget()
                            .testTag("control_plane_close_btn")
                    ) {
                        Icon(
                            imageVector = Icons.Default.Close,
                            contentDescription = "Close Control Plane",
                            tint = SelfwareColors.OledTextPrimary
                        )
                    }
                }
                ControlPlaneScreen(
                    airGapHardLock = airGapHardLock,
                    pairedEndpoint = pairedEndpoint,
                    lanSessionKey = lanSessionKey,
                    initialLiveApprovals = initialLiveApprovals,
                    onSignHardwareApproval = onSignHardwareApproval,
                    modifier = Modifier.weight(1f)
                )
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
fun ControlPlaneScreen(
    airGapHardLock: Boolean,
    pairedEndpoint: String? = null,
    onSignApprovalDecision: ((MobilePendingApproval, String) -> String?)? = null,
    modifier: Modifier = Modifier,
    lanSessionKey: ByteArray? = null,
    initialLiveApprovals: List<MobilePendingApproval> = emptyList(),
    showLocalPreviewSandbox: Boolean = true,
    onSignHardwareApproval: ((MobilePendingApproval, String) -> HardwareApprovalAssertion?)? = null,
    lanControlClient: SovereignLanControlClient = remember { SovereignLanControlClient() },
    policyController: AirGapTransferPolicyController = AirGapTransferPolicyController.global,
    ioDispatcher: CoroutineDispatcher = Dispatchers.IO
) {
    ProvidePassAOledDarkPalette {
        val view = LocalView.current
        val scope = rememberCoroutineScope()
        var executionMode by remember { mutableStateOf(ExecutionMode.ASK_FIRST) }
        var modeMenuExpanded by remember { mutableStateOf(false) }
        var selectedRole by remember { mutableStateOf(SwarmWorkerRole.ALL) }
        var isPaused by remember { mutableStateOf(false) }
        var statusNote by remember { mutableStateOf<String?>(null) }
        var lastReceipt by remember { mutableStateOf<String?>(null) }
        var blockedBanner by remember { mutableStateOf<String?>(null) }
        var previewSandboxBanner by remember { mutableStateOf<String?>(null) }
        var activeSheetApproval by remember { mutableStateOf<MobilePendingApproval?>(null) }
        var expandedCards by remember { mutableStateOf(setOf("pdvr-2")) }
        var showCheckpoints by remember { mutableStateOf(false) }

        val previewApprovals = remember(showLocalPreviewSandbox) {
            mutableStateListOf<MobilePendingApproval>().apply {
                if (showLocalPreviewSandbox) add(PreviewApprovalCard)
            }
        }
        val livePendingApprovals = remember {
            mutableStateListOf<MobilePendingApproval>().apply {
                addAll(initialLiveApprovals.filter { !it.isLocalPreview })
            }
        }
        val liveLifecycleStates = remember {
            mutableStateMapOf<String, LiveApprovalLifecycleState>().apply {
                initialLiveApprovals.filter { !it.isLocalPreview }.forEach {
                    put(it.approvalId, LiveApprovalLifecycleState.PENDING)
                }
            }
        }

        val isPaired = remember(pairedEndpoint, airGapHardLock) {
            !airGapHardLock && !pairedEndpoint.isNullOrBlank() && isSovereignLanEndpoint(pairedEndpoint)
        }

        val contextUsed = 14_200
        val contextWindow = 32_768
        val contextFraction = (contextUsed.toFloat() / contextWindow.toFloat()).coerceIn(0f, 1f)
        val budgetUsed = 0.34f
        val isPartialAlert = contextFraction >= 0.80f || budgetUsed >= 0.80f

        val filteredCards = remember(selectedRole) {
            if (selectedRole == SwarmWorkerRole.ALL) PreviewPdvrCards
            else PreviewPdvrCards.filter { it.role == selectedRole }
        }

        fun handleApprovalAction(
            approval: MobilePendingApproval,
            decision: String,
            modifyNote: String? = null
        ) {
            // Strict P0 #3 segregation: Preview Sandbox cards NEVER mutate live state or invoke remote transport.
            if (approval.isLocalPreview) {
                SelfwareHaptics.selection(view)
                val label = if (decision == "modify" && !modifyNote.isNullOrBlank()) {
                    "modify (${modifyNote.trim()})"
                } else {
                    decision
                }
                previewSandboxBanner =
                    "[PREVIEW SANDBOX] Simulated '$label' on ${approval.toolName} — NO REMOTE MUTATION"
                activeSheetApproval = null
                return
            }

            // Live remote approval path: strictly fail-closed via RemoteApprovalTransactionCoordinator off main thread.
            if (liveLifecycleStates[approval.approvalId] == LiveApprovalLifecycleState.SUBMITTING) {
                return
            }
            scope.launch {
                val coordinator = RemoteApprovalTransactionCoordinator(
                    initialPreviewApprovals = emptyList(),
                    initialLiveApprovals = livePendingApprovals.toList(),
                    policyController = policyController
                )
                liveLifecycleStates[approval.approvalId] = LiveApprovalLifecycleState.SUBMITTING

                val outcome = withContext(ioDispatcher) {
                    coordinator.executeDecision(
                        approval = approval,
                        decision = decision,
                        airGapHardLock = airGapHardLock,
                        modifyNote = modifyNote,
                        onSignHardwareApproval = { item, dec ->
                            // Note: legacy String-returning onSignApprovalDecision CANNOT satisfy P0 #3
                            // hardware attestation without a verified HardwareApprovalAssertion; invoke it
                            // only to observe explicit null rejection if provided, and require real
                            // HardwareApprovalAssertion from onSignHardwareApproval.
                            if (onSignHardwareApproval != null) {
                                onSignHardwareApproval(item, dec)
                            } else {
                                onSignApprovalDecision?.invoke(item, dec)
                                null
                            }
                        },
                        onSubmitRemoteDecision = if (!pairedEndpoint.isNullOrBlank() && lanSessionKey != null) {
                            { item, dec, assertion, note ->
                                lanControlClient.submitSignedApprovalDecision(
                                    pairedEndpoint = pairedEndpoint,
                                    sessionKey = lanSessionKey,
                                    approval = item,
                                    decision = dec,
                                    assertion = assertion,
                                    modifyNote = note
                                )
                            }
                        } else {
                            null
                        }
                    )
                }

                when (outcome) {
                    is ApprovalTransactionOutcome.CommittedRemoteReceipt -> {
                        SelfwareHaptics.milestoneVerified(view)
                        liveLifecycleStates[approval.approvalId] = outcome.finalState
                        livePendingApprovals.removeAll { it.approvalId == approval.approvalId }
                        blockedBanner = null
                        lastReceipt = outcome.serverReceipt
                        activeSheetApproval = null
                    }
                    is ApprovalTransactionOutcome.BlockedFailClosed -> {
                        // NEVER remove from livePendingApprovals or set optimistic lastReceipt!
                        SelfwareHaptics.milestoneGuardrail(view)
                        liveLifecycleStates[approval.approvalId] = LiveApprovalLifecycleState.PENDING
                        blockedBanner = outcome.reason
                    }
                    is ApprovalTransactionOutcome.PreviewSandboxSimulated -> {
                        previewSandboxBanner = outcome.sandboxMessage
                        activeSheetApproval = null
                    }
                }
            }
        }

        Column(
            modifier = modifier
                .background(SelfwareColors.OledCanvas)
                .testTag("control_plane_screen")
                .verticalScroll(rememberScrollState())
                .padding(SelfwareMetrics.ScreenPadding),
            verticalArrangement = Arrangement.spacedBy(SelfwareMetrics.SectionSpacing)
        ) {
            // 1. Execution Mode Switcher & Emergency Kill Switch
            Card(
                colors = CardDefaults.cardColors(containerColor = SelfwareColors.Surface),
                border = BorderStroke(1.dp, SelfwareColors.OledHairline),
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
                                                    color = SelfwareColors.OledTextSecondary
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
                                isPaired && lanSessionKey != null -> "LAN PAIRED · PINNED"
                                isPaired -> "LAN ENDPOINT · KEY REQ"
                                airGapHardLock -> "AIR-GAP · LOCKED"
                                else -> "UNPAIRED"
                            },
                            level = if (isPaired && lanSessionKey != null) {
                                HonestStatusLevel.VERIFIED
                            } else {
                                HonestStatusLevel.PARTIAL
                            }
                        )
                    }

                    Text(
                        text = executionMode.riskSummary,
                        style = MaterialTheme.typography.bodyLarge,
                        color = SelfwareColors.OledTextSecondary
                    )

                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Button(
                            onClick = {
                                isPaused = !isPaused
                                if (isPaused) {
                                    SelfwareHaptics.milestoneGuardrail(view)
                                    statusNote = "Run paused. Inspect checkpoints or resume when ready."
                                } else {
                                    SelfwareHaptics.milestoneVerified(view)
                                    statusNote = "Autonomous loop resumed in ${executionMode.label} mode."
                                }
                            },
                            colors = ButtonDefaults.buttonColors(
                                containerColor = if (isPaused) SelfwareColors.StateVerified else SelfwareColors.StateGuardrail,
                                contentColor = SelfwareColors.OledCanvas
                            ),
                            modifier = Modifier
                                .weight(1f)
                                .m3TouchTarget()
                                .testTag("control_kill_switch_btn")
                        ) {
                            Icon(
                                imageVector = if (isPaused) Icons.Default.PlayArrow else Icons.Default.Stop,
                                contentDescription = null
                            )
                            Spacer(Modifier.width(6.dp))
                            Text(
                                if (isPaused) "Resume Run" else "Pause / Abort",
                                style = MaterialTheme.typography.labelLarge
                            )
                        }

                        IconButton(
                            onClick = {
                                SelfwareHaptics.tap(view)
                                if (airGapHardLock || policyController.isHardLocked) {
                                    statusNote = "Air-Gap Hard Lock active — LAN polling disabled (0 B egress)."
                                } else if (pairedEndpoint.isNullOrBlank()) {
                                    statusNote = "No desktop LAN node paired yet. Pair in Models tab."
                                } else if (lanSessionKey == null) {
                                    SelfwareHaptics.milestoneGuardrail(view)
                                    blockedBanner = "BLOCKED: Paired LAN session key missing for transcript MAC."
                                } else {
                                    scope.launch {
                                        val fetched = runCatching {
                                            withContext(ioDispatcher) {
                                                lanControlClient.fetchVerifiedPendingApprovals(
                                                    pairedEndpoint = pairedEndpoint,
                                                    sessionKey = lanSessionKey
                                                )
                                            }
                                        }
                                        fetched.onSuccess { verifiedList ->
                                            verifiedList.forEach { item ->
                                                val idx = livePendingApprovals.indexOfFirst { it.approvalId == item.approvalId }
                                                if (idx >= 0) livePendingApprovals[idx] = item else livePendingApprovals.add(item)
                                                liveLifecycleStates.putIfAbsent(item.approvalId, LiveApprovalLifecycleState.PENDING)
                                            }
                                            blockedBanner = null
                                            statusNote = "Verified ${verifiedList.size} live remote approval(s) from pinned LAN peer."
                                        }.onFailure { err ->
                                            SelfwareHaptics.milestoneGuardrail(view)
                                            blockedBanner = "BLOCKED: ${err.message ?: "LAN poll verification failed"}"
                                        }
                                    }
                                }
                            },
                            modifier = Modifier
                                .m3TouchTarget()
                                .testTag("control_sync_approvals_btn")
                        ) {
                            Icon(
                                imageVector = Icons.Default.Refresh,
                                contentDescription = "Sync desktop approvals",
                                tint = SelfwareColors.OledTextPrimary
                            )
                        }
                    }

                    statusNote?.let { note ->
                        Text(note, style = SelfwareTypography.MonoCode, color = SelfwareColors.OledTextMuted)
                    }
                    blockedBanner?.let { blocked ->
                        Text(
                            text = blocked,
                            style = SelfwareTypography.MonoCode,
                            color = SelfwareColors.StateGuardrail,
                            modifier = Modifier.testTag("control_blocked_banner")
                        )
                    }
                    lastReceipt?.let { receipt ->
                        Text(
                            text = receipt,
                            style = SelfwareTypography.MonoCode,
                            color = SelfwareColors.StateVerified,
                            modifier = Modifier.testTag("control_verified_receipt")
                        )
                    }
                }
            }

            // 2. Slim Live Context & Budget Gauge
            Card(
                colors = CardDefaults.cardColors(containerColor = SelfwareColors.Surface),
                border = BorderStroke(1.dp, SelfwareColors.OledHairline),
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
                        Text("CONTEXT & BUDGET", style = SelfwareTypography.SectionLabel, color = SelfwareColors.OledTextMuted)
                        Spacer(Modifier.weight(1f))
                        HonestStatusBadge(
                            if (isPartialAlert) "PARTIAL · NEAR CAP" else "NOMINAL",
                            if (isPartialAlert) HonestStatusLevel.PARTIAL else HonestStatusLevel.VERIFIED
                        )
                    }

                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween
                    ) {
                        Text("Context Window", style = MaterialTheme.typography.bodyLarge, color = SelfwareColors.OledTextSecondary)
                        Text("${contextUsed / 1000}k / ${contextWindow / 1000}k tok", style = SelfwareTypography.MonoBadge, color = SelfwareColors.OledTextPrimary)
                    }
                    LinearProgressIndicator(
                        progress = { contextFraction },
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(6.dp)
                            .clip(RoundedCornerShape(999.dp)),
                        color = if (isPartialAlert) SelfwareColors.StateApproval else SelfwareColors.StateRunning,
                        trackColor = SelfwareColors.OledHairline
                    )

                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween
                    ) {
                        Text("Compute Budget", style = MaterialTheme.typography.bodyLarge, color = SelfwareColors.OledTextSecondary)
                        Text(String.format(Locale.US, "%.0f%% used", budgetUsed * 100f), style = SelfwareTypography.MonoBadge, color = SelfwareColors.OledTextPrimary)
                    }
                    LinearProgressIndicator(
                        progress = { budgetUsed },
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(6.dp)
                            .clip(RoundedCornerShape(999.dp)),
                        color = SelfwareColors.PhiAmber,
                        trackColor = SelfwareColors.OledHairline
                    )
                }
            }

            // 3A. Live Remote Permission Gates (Strictly Nonce-Bound + Hardware-Attested)
            FlowRow(
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("control_live_approvals_section"),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text("LIVE REMOTE PERMISSION GATES", style = SelfwareTypography.SectionLabel, color = SelfwareColors.StateApproval)
                Spacer(Modifier.weight(1f))
                HonestStatusBadge(
                    label = "${livePendingApprovals.size} LIVE PENDING",
                    level = if (livePendingApprovals.isEmpty()) HonestStatusLevel.VERIFIED else HonestStatusLevel.PARTIAL
                )
            }

            if (livePendingApprovals.isEmpty()) {
                Text(
                    text = "No live remote desktop approvals pending.",
                    style = MaterialTheme.typography.bodyLarge,
                    color = SelfwareColors.OledTextMuted
                )
            } else {
                livePendingApprovals.forEach { approval ->
                    val lifecycle = liveLifecycleStates[approval.approvalId] ?: LiveApprovalLifecycleState.PENDING
                    Card(
                        colors = CardDefaults.cardColors(containerColor = SelfwareColors.SurfaceElevated),
                        border = BorderStroke(1.dp, SelfwareColors.StateApproval.copy(alpha = 0.65f)),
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
                                Text(approval.riskLabel, style = SelfwareTypography.MonoCode, color = SelfwareColors.OledTextMuted)
                                HonestStatusBadge(
                                    label = lifecycle.name,
                                    level = if (lifecycle == LiveApprovalLifecycleState.SUBMITTING) HonestStatusLevel.INFO else HonestStatusLevel.PARTIAL
                                )
                            }
                            Text(
                                approval.summary,
                                style = MaterialTheme.typography.bodyLarge,
                                fontWeight = FontWeight.Medium,
                                color = SelfwareColors.OledTextPrimary
                            )
                            Text(
                                "nonce:${approval.serverNonce.take(12)}… · sha256:${approval.payloadSha256.take(12)}… · Tap for hardware-signed gate",
                                style = SelfwareTypography.MonoCode,
                                color = SelfwareColors.PhiAmber
                            )
                        }
                    }
                }
            }

            // 3B. Strictly Segregated Local Preview Sandbox (NEVER Mutates Live Remote Approvals)
            if (previewApprovals.isNotEmpty()) {
                Card(
                    colors = CardDefaults.cardColors(containerColor = SelfwareColors.Surface),
                    border = BorderStroke(1.dp, SelfwareColors.OledHairline),
                    shape = RoundedCornerShape(SelfwareMetrics.CardRadius),
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("control_preview_sandbox_section")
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
                            Text(
                                "LOCAL PREVIEW SANDBOX (NO REMOTE MUTATION)",
                                style = SelfwareTypography.SectionLabel,
                                color = SelfwareColors.OledTextMuted
                            )
                            HonestStatusBadge("[PREVIEW SANDBOX]", HonestStatusLevel.INFO)
                        }
                        previewSandboxBanner?.let { sandboxNote ->
                            Text(
                                text = sandboxNote,
                                style = SelfwareTypography.MonoCode,
                                color = SelfwareColors.StateRunning,
                                modifier = Modifier.testTag("control_preview_sandbox_banner")
                            )
                        }
                        previewApprovals.forEach { approval ->
                            Card(
                                colors = CardDefaults.cardColors(containerColor = SelfwareColors.SurfaceElevated),
                                border = BorderStroke(1.dp, SelfwareColors.StateRunning.copy(alpha = 0.45f)),
                                shape = RoundedCornerShape(SelfwareMetrics.CardRadius),
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .m3TouchTarget()
                                    .testTag("control_approval_card_${approval.approvalId}")
                                    .clickable {
                                        SelfwareHaptics.selection(view)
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
                                        Text(approval.toolName, style = SelfwareTypography.MonoBadge, color = SelfwareColors.StateRunning)
                                        Text(approval.riskLabel, style = SelfwareTypography.MonoCode, color = SelfwareColors.OledTextMuted)
                                        HonestStatusBadge("[PREVIEW SANDBOX]", HonestStatusLevel.INFO)
                                    }
                                    Text(
                                        approval.summary,
                                        style = MaterialTheme.typography.bodyLarge,
                                        fontWeight = FontWeight.Medium,
                                        color = SelfwareColors.OledTextPrimary
                                    )
                                    Text(
                                        "Tap to inspect local preview diff (sandbox only — never mutates remote server)",
                                        style = SelfwareTypography.MonoCode,
                                        color = SelfwareColors.OledTextSecondary
                                    )
                                }
                            }
                        }
                    }
                }
            }

            // 4. Swarm Worker Role Tabs
            Text("SWARM WORKERS", style = SelfwareTypography.SectionLabel, color = SelfwareColors.OledTextMuted)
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
                            containerColor = SelfwareColors.SurfaceElevated,
                            labelColor = SelfwareColors.OledTextPrimary,
                            selectedContainerColor = SelfwareColors.PhiAmber,
                            selectedLabelColor = SelfwareColors.OledCanvas
                        ),
                        border = FilterChipDefaults.filterChipBorder(
                            enabled = true,
                            selected = selected,
                            borderColor = SelfwareColors.OledHairline
                        ),
                        modifier = Modifier
                            .m3TouchTarget()
                            .testTag("control_role_tab_${role.label.lowercase(Locale.US)}")
                    )
                }
            }

            // 5. Collapsible PDVR Trace Cards
            Text("PDVR TRACE", style = SelfwareTypography.SectionLabel, color = SelfwareColors.OledTextMuted)
            filteredCards.forEach { card ->
                val isExpanded = card.id in expandedCards
                Card(
                    colors = CardDefaults.cardColors(containerColor = SelfwareColors.Surface),
                    border = BorderStroke(1.dp, SelfwareColors.OledHairline),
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
                                    Text("${card.stepLabel} · ${card.role.label}", style = SelfwareTypography.MonoCode, color = SelfwareColors.OledTextMuted)
                                    HonestStatusBadge(card.state.label, card.state.badgeLevel)
                                }
                                Text(
                                    card.title,
                                    style = MaterialTheme.typography.titleMedium,
                                    color = SelfwareColors.OledTextPrimary
                                )
                                Text(
                                    "${card.durationMs}ms · ${card.tokensUsed} tok",
                                    style = SelfwareTypography.MonoCode,
                                    color = SelfwareColors.OledTextSecondary
                                )
                            }
                            Icon(
                                imageVector = if (isExpanded) Icons.Default.ExpandLess else Icons.Default.ExpandMore,
                                contentDescription = if (isExpanded) "Collapse step" else "Expand step",
                                tint = SelfwareColors.OledTextMuted
                            )
                        }

                        if (isExpanded) {
                            HorizontalDivider(color = SelfwareColors.OledHairline)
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

            // 6. Frost Recovery Checkpoint Timeline
            Card(
                colors = CardDefaults.cardColors(containerColor = SelfwareColors.Surface),
                border = BorderStroke(1.dp, SelfwareColors.OledHairline),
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
                        Text("FROST RECOVERY", style = SelfwareTypography.SectionLabel, color = SelfwareColors.OledTextMuted)
                        Icon(
                            imageVector = if (showCheckpoints) Icons.Default.ExpandLess else Icons.Default.ExpandMore,
                            contentDescription = "Toggle Frost Recovery checkpoints",
                            tint = SelfwareColors.OledTextMuted
                        )
                    }

                    if (showCheckpoints) {
                        PreviewCheckpoints.forEach { ckpt ->
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .background(SelfwareColors.SurfaceElevated, RoundedCornerShape(10.dp))
                                    .padding(12.dp),
                                horizontalArrangement = Arrangement.SpaceBetween,
                                verticalAlignment = Alignment.CenterVertically
                            ) {
                                Column(modifier = Modifier.weight(1f)) {
                                    Text(ckpt.label, style = MaterialTheme.typography.bodyLarge, color = SelfwareColors.OledTextPrimary)
                                    Text("${ckpt.id} · ${ckpt.timestamp}", style = SelfwareTypography.MonoCode, color = SelfwareColors.OledTextMuted)
                                }
                                OutlinedButton(
                                    onClick = {
                                        isPaused = false
                                        SelfwareHaptics.milestoneVerified(view)
                                        statusNote = "Resumed checkpoint ${ckpt.id} (${ckpt.label})."
                                    },
                                    modifier = Modifier.m3TouchTarget()
                                ) {
                                    Text("Resume", style = SelfwareTypography.MonoBadge)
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
            val isSubmitting = !approval.isLocalPreview &&
                liveLifecycleStates[approval.approvalId] == LiveApprovalLifecycleState.SUBMITTING

            ModalBottomSheet(
                onDismissRequest = { if (!isSubmitting) activeSheetApproval = null },
                sheetState = sheetState,
                containerColor = SelfwareColors.Surface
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
                            color = SelfwareColors.OledTextSecondary,
                            modifier = Modifier.align(Alignment.CenterVertically)
                        )
                        if (approval.isLocalPreview) {
                            HonestStatusBadge("[PREVIEW SANDBOX]", HonestStatusLevel.INFO)
                        } else {
                            HonestStatusBadge(
                                if (isSubmitting) "SUBMITTING" else "HW SIGNATURE REQ",
                                if (isSubmitting) HonestStatusLevel.INFO else HonestStatusLevel.PARTIAL
                            )
                        }
                    }

                    Text(
                        text = approval.summary,
                        style = MaterialTheme.typography.titleMedium,
                        color = SelfwareColors.OledTextPrimary,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis
                    )

                    Text(
                        text = if (approval.isLocalPreview) {
                            "PREVIEW DIFF · [PREVIEW SANDBOX] · NO REMOTE MUTATION"
                        } else {
                            "UNIFIED DIFF · sha256 ${approval.payloadSha256.take(16)}… · nonce ${approval.serverNonce.take(12)}…"
                        },
                        style = SelfwareTypography.MonoCode,
                        color = SelfwareColors.OledTextMuted,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )

                    // Single-column stacked unified diff with scroll locked strictly to the code block
                    Box(
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(max = 128.dp)
                            .background(SelfwareColors.OledCanvas, RoundedCornerShape(10.dp))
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
                                        SelfwareColors.OledTextSecondary to Color.Transparent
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

                    if (!approval.isLocalPreview && blockedBanner != null) {
                        Text(
                            text = blockedBanner.orEmpty(),
                            style = SelfwareTypography.MonoCode,
                            color = SelfwareColors.StateGuardrail
                        )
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

                    HorizontalDivider(color = SelfwareColors.OledHairline)

                    // Sticky thumb-zone Approve / Modify / Reject controls (48dp height)
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        OutlinedButton(
                            onClick = { handleApprovalAction(approval, "deny") },
                            enabled = !isSubmitting,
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

                        OutlinedButton(
                            onClick = {
                                if (showModifyInput) {
                                    handleApprovalAction(approval, "modify", modifyNote)
                                } else {
                                    SelfwareHaptics.selection(view)
                                    showModifyInput = true
                                }
                            },
                            enabled = !isSubmitting,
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

                        Button(
                            onClick = { handleApprovalAction(approval, "once") },
                            enabled = !isSubmitting,
                            colors = ButtonDefaults.buttonColors(
                                containerColor = SelfwareColors.StateVerified,
                                contentColor = SelfwareColors.OledCanvas
                            ),
                            contentPadding = PaddingValues(horizontal = 8.dp, vertical = 8.dp),
                            modifier = Modifier
                                .weight(1f)
                                .m3TouchTarget()
                                .testTag("approval_sheet_approve")
                        ) {
                            Text(
                                if (approval.isLocalPreview) "Simulate" else "Approve",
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
}

@Composable
private fun PdvrPhaseLine(phase: String, body: String) {
    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
        Text(phase, style = SelfwareTypography.SectionLabel, color = SelfwareColors.OledTextMuted)
        Text(body, style = MaterialTheme.typography.bodyLarge, color = SelfwareColors.OledTextSecondary)
    }
}
