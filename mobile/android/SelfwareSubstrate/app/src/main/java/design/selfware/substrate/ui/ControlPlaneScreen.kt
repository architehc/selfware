package design.selfware.substrate.ui

import androidx.activity.compose.BackHandler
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
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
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
import design.selfware.substrate.bridge.MeshHealthEnvelope
import design.selfware.substrate.bridge.MeshOffloadFallbackReason
import design.selfware.substrate.bridge.MeshOffloadOutcome
import design.selfware.substrate.bridge.MeshRemoteApprovalCard
import design.selfware.substrate.bridge.MeshVaultSyncAckEnvelope
import design.selfware.substrate.bridge.MeshWireValidator
import design.selfware.substrate.bridge.SelfwareJsonParser
import design.selfware.substrate.bridge.SovereignLanChannelValidator
import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import design.selfware.substrate.bridge.TransactionalDecisionOutcome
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

const val EXTRA_CONTROL_PREVIEW_MODE: String = "selfware_control_preview"

enum class ExecutionMode(
    val label: String,
    val riskSummary: String,
    val color: Color,
    val badgeLevel: HonestStatusLevel
) {
    ASK_FIRST("Ask-First", "Confirms shell, file writes & path guards", SelfwareColors.StateRunning, HonestStatusLevel.INFO),
    AUTO_EDIT("Auto-Edit", "Auto-applies file edits; confirms commands", SelfwareColors.StateRunning, HonestStatusLevel.INFO),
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
    val reflect: String,
    val isPreviewFixture: Boolean = false
)

data class MobilePendingApproval(
    val approvalId: String,
    val toolName: String,
    val riskLabel: String,
    val summary: String,
    val diffOrPreview: String,
    val payloadSha256: String,
    val serverNonce: String = "",
    val biometricChallengeNonce: String = serverNonce,
    val createdAtMs: Long = 0L,
    val expiresAtMs: Long = System.currentTimeMillis() + DEFAULT_APPROVAL_TTL_MS,
    val isLocalPreview: Boolean = false,
    val isPreviewFixture: Boolean = isLocalPreview,
    val hubId: String = "",
    val toctouMode: String = "none",
    val desktopPublicKeyHex: String = "",
    val cardTranscriptSha256: String = "",
    val desktopSignatureHex: String = ""
) {
    val isFixtureOrPreview: Boolean
        get() = isPreviewFixture || isLocalPreview

    val expiresAtUnixMs: Long
        get() = expiresAtMs

    val effectiveNonce: String
        get() = serverNonce.ifBlank { biometricChallengeNonce }

    fun isExpired(nowUnixMs: Long = System.currentTimeMillis()): Boolean =
        expiresAtUnixMs <= nowUnixMs

    fun hasValidNonce(): Boolean {
        val clean = effectiveNonce.trim()
        return clean.length >= StrongBoxKeystoreManager.MIN_APPROVAL_NONCE_LEN &&
            clean.none { it.isWhitespace() || it.code < 0x20 }
    }

    fun matchesCanonicalPayloadSha256(): Boolean =
        SovereignLanChannelValidator.verifyApprovalPayloadSha256(
            toolName = toolName,
            diffOrPreview = diffOrPreview,
            claimedSha256 = payloadSha256
        )

    fun toRemoteCard(): MeshRemoteApprovalCard = MeshRemoteApprovalCard(
        approvalId = approvalId,
        toolName = toolName,
        riskLabel = riskLabel,
        summary = summary,
        diffOrPreview = diffOrPreview,
        payloadSha256 = payloadSha256,
        biometricChallengeNonce = biometricChallengeNonce.ifBlank { serverNonce },
        createdAtMs = createdAtMs,
        expiresAtMs = expiresAtMs,
        hubId = hubId,
        toctouMode = toctouMode,
        desktopPublicKeyHex = desktopPublicKeyHex,
        cardTranscriptSha256 = cardTranscriptSha256,
        desktopSignatureHex = desktopSignatureHex,
        isPreviewFixture = isFixtureOrPreview
    )

    companion object {
        const val DEFAULT_APPROVAL_TTL_MS: Long = 300_000L

        fun fromRemoteCard(card: MeshRemoteApprovalCard): MobilePendingApproval {
            require(!card.isPreviewFixture) {
                "Preview/demo fixture cards cannot be hydrated as live remote approvals."
            }
            return MobilePendingApproval(
                approvalId = card.approvalId,
                toolName = card.toolName,
                riskLabel = card.riskLabel,
                summary = card.summary,
                diffOrPreview = card.diffOrPreview,
                payloadSha256 = card.payloadSha256,
                serverNonce = card.biometricChallengeNonce,
                biometricChallengeNonce = card.biometricChallengeNonce,
                createdAtMs = card.createdAtMs,
                expiresAtMs = card.expiresAtMs,
                isLocalPreview = false,
                isPreviewFixture = false,
                hubId = card.hubId,
                toctouMode = card.toctouMode,
                desktopPublicKeyHex = card.desktopPublicKeyHex,
                cardTranscriptSha256 = card.cardTranscriptSha256,
                desktopSignatureHex = card.desktopSignatureHex
            )
        }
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
 * Validates whether [rawUrl] is a syntactically valid sovereign LAN endpoint (`P0 #4`),
 * and when an explicit [dnsResolver] is provided, also performs DNS resolved-IP pinning validation.
 * Blocks dotted-host spoofing (`10.1.2.3.attacker.com`), cloud IMDS (`169.254.169.254`,
 * `100.100.100.200`, `fd00:ec2::254`), octal/integer IP encodings, credentials, traversal, and WAN hosts.
 */
internal fun isSovereignLanEndpoint(
    rawUrl: String,
    dnsResolver: ((String) -> Array<InetAddress>)? = null
): Boolean = if (dnsResolver == null) {
    runCatching { SovereignLanChannelValidator.validateSyntactic(rawUrl) }.isSuccess
} else {
    SovereignLanChannelValidator.isValidSovereignLanEndpoint(rawUrl, dnsResolver)
}

/**
 * Authenticated, zero-redirect, resolved-IP pinned LAN control-plane HTTP client (`P0 #4`).
 */
class SovereignLanControlClient(
    private val policyController: AirGapTransferPolicyController = AirGapTransferPolicyController.global,
    private val dnsResolver: (String) -> Array<InetAddress> = SovereignLanChannelValidator.defaultDnsResolver,
    private val connectionFactory: (URL) -> HttpURLConnection = { url -> url.openConnection() as HttpURLConnection }
) {
    fun fetchVerifiedPendingApprovals(
        pairedEndpoint: String,
        sessionKey: ByteArray,
        requestNonce: String = generateFreshNonceHex(),
        expectedDesktopPubkeyHex: String? = null,
        expectedDeviceId: String? = null,
        expectedRequestTimestampMs: Long? = null,
        requireDesktopSignatures: Boolean = true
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
        return parseAndVerifyRemoteApprovalsJson(
            rawJson = resp.bodyUtf8,
            expectedDesktopPubkeyHex = expectedDesktopPubkeyHex,
            expectedDeviceId = expectedDeviceId,
            expectedRequestTimestampMs = expectedRequestTimestampMs,
            requireDesktopSignatures = requireDesktopSignatures
        )
    }

    fun submitSignedApprovalDecision(
        pairedEndpoint: String,
        sessionKey: ByteArray,
        approval: MobilePendingApproval,
        decision: String,
        assertion: HardwareApprovalAssertion,
        modifyNote: String? = null
    ): VerifiedLanHttpResponse {
        if (approval.isFixtureOrPreview) {
            throw SecurityException(
                "BLOCKED: Preview/demo fixture card '${approval.approvalId}' rejected at live /decide transport boundary."
            )
        }
        val base = pairedEndpoint.trim().trimEnd('/')
        val nonce = approval.effectiveNonce.trim()
        val bodyJson = JSONObject().apply {
            put("approval_id", approval.approvalId)
            put("tool_name", approval.toolName)
            put("decision", decision.trim().lowercase(Locale.US))
            put("server_nonce", nonce)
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
            requestNonce = nonce,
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

        fun parseAndVerifyRemoteApprovalsJson(
            rawJson: String,
            expectedDesktopPubkeyHex: String? = null,
            expectedDeviceId: String? = null,
            expectedRequestTimestampMs: Long? = null,
            requireDesktopSignatures: Boolean = true
        ): List<MobilePendingApproval> {
            val trimmed = rawJson.trim()
            var rootObj: JSONObject? = null
            val arr: JSONArray = try {
                when {
                    trimmed.startsWith("[") -> JSONArray(trimmed)
                    trimmed.startsWith("{") -> {
                        val root = JSONObject(trimmed)
                        rootObj = root
                        root.optJSONArray("approvals") ?: JSONArray()
                    }
                    else -> throw SecurityException("Malformed remote approvals JSON payload.")
                }
            } catch (sec: SecurityException) {
                throw sec
            } catch (err: Exception) {
                throw SecurityException("Malformed remote approvals JSON payload: ${err.message}", err)
            }

            val expectedDesktopPkBytes = expectedDesktopPubkeyHex?.trim()?.takeIf { it.isNotEmpty() }?.let { hex ->
                MeshWireValidator.decodeHexOrNull(hex, 32)
                    ?: throw SecurityException("Malformed pinned expectedDesktopPubkeyHex.")
            }
            val envelopeHubId = rootObj?.optString("hub_id", rootObj.optString("hubId", ""))?.trim().orEmpty()
            val envelopeDesktopPkHex = rootObj
                ?.optString("desktop_public_key_hex", rootObj.optString("desktopPublicKeyHex", ""))
                ?.trim()
                ?.lowercase(Locale.US)
                .orEmpty()
            val envelopeTxSha = rootObj
                ?.optString("approvals_transcript_sha256", rootObj.optString("approvalsTranscriptSha256", ""))
                ?.trim()
                ?.lowercase(Locale.US)
                .orEmpty()
            val envelopeSigHex = rootObj
                ?.optString("desktop_signature_hex", rootObj.optString("desktopSignatureHex", ""))
                ?.trim()
                ?.lowercase(Locale.US)
                .orEmpty()

            val computedCardTxShas = ArrayList<String>(arr.length())
            val verified = mutableListOf<MobilePendingApproval>()
            for (i in 0 until arr.length()) {
                val obj = arr.optJSONObject(i)
                    ?: throw SecurityException("Malformed approval object at index $i.")
                if (obj.optBoolean("is_local_preview", false) ||
                    obj.optBoolean("isLocalPreview", false) ||
                    obj.optBoolean("is_preview_fixture", false) ||
                    obj.optBoolean("isPreviewFixture", false)
                ) {
                    throw SecurityException("Remote LAN channel attempted to inject isLocalPreview/isPreviewFixture=true card.")
                }
                val approvalId = obj.optString("approval_id", obj.optString("approvalId", "")).trim()
                val toolName = obj.optString("tool_name", obj.optString("toolName", "")).trim()
                val riskLabel = obj.optString("risk_label", obj.optString("riskLabel", "[remote tool]")).trim()
                val summary = if (obj.has("summary") && !obj.isNull("summary")) obj.optString("summary", "") else ""
                val diff = if (obj.has("diff_or_preview")) {
                    obj.optString("diff_or_preview", "")
                } else {
                    obj.optString("diffOrPreview", "")
                }
                val sha = obj.optString("payload_sha256", obj.optString("payloadSha256", "")).trim()
                val nonce = obj.optString(
                    "server_nonce",
                    obj.optString("serverNonce", obj.optString("biometric_challenge_nonce", ""))
                ).trim()

                if (approvalId.isEmpty() || toolName.isEmpty()) {
                    throw SecurityException("Remote approval missing approval_id or tool_name.")
                }
                val createdAtMs = when {
                    obj.has("created_at_ms") -> obj.optLong("created_at_ms", 0L)
                    obj.has("created_at_unix_ms") -> obj.optLong("created_at_unix_ms", 0L)
                    obj.has("createdAtMs") -> obj.optLong("createdAtMs", 0L)
                    else -> 0L
                }
                val hasWireExpiresAt = obj.has("expires_at_ms") ||
                    obj.has("expires_at_unix_ms") ||
                    obj.has("expiresAtMs") ||
                    obj.has("expiresAtUnixMs")
                val wireExpiresAtMs = when {
                    obj.has("expires_at_ms") -> obj.optLong("expires_at_ms", 0L)
                    obj.has("expires_at_unix_ms") -> obj.optLong("expires_at_unix_ms", 0L)
                    obj.has("expiresAtMs") -> obj.optLong("expiresAtMs", 0L)
                    obj.has("expiresAtUnixMs") -> obj.optLong("expiresAtUnixMs", 0L)
                    else -> 0L
                }
                val expiresAtMs = if (hasWireExpiresAt) {
                    wireExpiresAtMs
                } else {
                    System.currentTimeMillis() + MobilePendingApproval.DEFAULT_APPROVAL_TTL_MS
                }
                val toctouMode = obj.optString("toctou_mode", obj.optString("toctouMode", "none")).trim()
                    .ifEmpty { "none" }
                val cardHubId = obj.optString("hub_id", obj.optString("hubId", "")).trim()
                    .ifEmpty { envelopeHubId }
                val cardDesktopPkHex = obj.optString("desktop_public_key_hex", obj.optString("desktopPublicKeyHex", ""))
                    .trim()
                    .lowercase(Locale.US)
                    .ifEmpty { envelopeDesktopPkHex }
                val cardTxSha = obj.optString("card_transcript_sha256", obj.optString("cardTranscriptSha256", ""))
                    .trim()
                    .lowercase(Locale.US)
                val cardSigHex = obj.optString("desktop_signature_hex", obj.optString("desktopSignatureHex", ""))
                    .trim()
                    .lowercase(Locale.US)

                val rawPreviewSandbox = if (obj.has("preview_sandbox") && !obj.isNull("preview_sandbox")) {
                    obj.opt("preview_sandbox")
                } else {
                    null
                }
                val previewSandbox = rawPreviewSandbox as? Boolean
                    ?: throw SecurityException(
                        "Remote approval '$approvalId' rejected: missing required signed preview_sandbox boolean (legacy v1 cards rejected)."
                    )

                val cardTx = MeshWireValidator.buildApprovalCardTranscriptV2(
                    hubId = cardHubId,
                    approvalId = approvalId,
                    toolName = toolName,
                    riskLabel = riskLabel,
                    summary = summary,
                    diffOrPreview = diff,
                    payloadSha256 = sha,
                    biometricChallengeNonce = nonce,
                    toctouMode = toctouMode,
                    createdAtMs = createdAtMs,
                    expiresAtMs = if (hasWireExpiresAt) wireExpiresAtMs else 0L,
                    previewSandbox = previewSandbox
                )
                val expectedCardTxSha = MeshWireValidator.sha256Hex(cardTx.toByteArray(java.nio.charset.StandardCharsets.UTF_8))
                computedCardTxShas.add(expectedCardTxSha)

                val shouldVerifyCardSig = requireDesktopSignatures ||
                    expectedDesktopPkBytes != null ||
                    cardSigHex.isNotEmpty() ||
                    cardDesktopPkHex.isNotEmpty() ||
                    cardTxSha.isNotEmpty()

                if (shouldVerifyCardSig) {
                    if (cardHubId.isEmpty()) {
                        throw SecurityException("Remote approval '$approvalId' rejected: missing hub_id for desktop v2 signature.")
                    }
                    if (!hasWireExpiresAt) {
                        throw SecurityException("Remote approval '$approvalId' rejected: missing signed expires_at_ms.")
                    }
                    val cardPkBytes = MeshWireValidator.decodeHexOrNull(cardDesktopPkHex, 32)
                        ?: throw SecurityException("Remote approval '$approvalId' rejected: missing or malformed desktop_public_key_hex.")
                    if (expectedDesktopPkBytes != null &&
                        !MeshWireValidator.constantTimeEquals(cardPkBytes, expectedDesktopPkBytes)
                    ) {
                        throw SecurityException("Remote approval '$approvalId' rejected: desktop_public_key_hex mismatch against enrolled key.")
                    }
                    if (cardTxSha.isNotEmpty() &&
                        !MeshWireValidator.constantTimeHexEquals(cardTxSha, expectedCardTxSha)
                    ) {
                        throw SecurityException("Remote approval '$approvalId' rejected: card_transcript_sha256 mismatch.")
                    }
                    val sigBytes = MeshWireValidator.decodeHexOrNull(cardSigHex, 64)
                        ?: throw SecurityException("Remote approval '$approvalId' rejected: missing or malformed desktop_signature_hex.")
                    val verifyKey = expectedDesktopPkBytes ?: cardPkBytes
                    if (!MeshWireValidator.verifyEd25519Signature(
                            publicKey32 = verifyKey,
                            messageUtf8 = cardTx.toByteArray(java.nio.charset.StandardCharsets.UTF_8),
                            signature64 = sigBytes
                        )
                    ) {
                        throw SecurityException("Remote approval '$approvalId' rejected: desktop Ed25519 v2 signature verification failed.")
                    }
                }
                if (previewSandbox) {
                    throw SecurityException(
                        "approval_preview_sandbox_rejected: Remote approval '$approvalId' isolated in preview_sandbox mode cannot authorize live execution."
                    )
                }

                val candidate = MobilePendingApproval(
                    approvalId = approvalId,
                    toolName = toolName,
                    riskLabel = riskLabel,
                    summary = summary,
                    diffOrPreview = diff,
                    payloadSha256 = sha,
                    serverNonce = nonce,
                    biometricChallengeNonce = nonce,
                    createdAtMs = createdAtMs,
                    expiresAtMs = expiresAtMs,
                    isLocalPreview = false,
                    isPreviewFixture = false,
                    hubId = cardHubId,
                    toctouMode = toctouMode,
                    desktopPublicKeyHex = cardDesktopPkHex,
                    cardTranscriptSha256 = expectedCardTxSha,
                    desktopSignatureHex = cardSigHex
                )
                if (!candidate.hasValidNonce()) {
                    throw SecurityException("Remote approval '$approvalId' rejected: missing or short server_nonce (<16 chars).")
                }
                if (!candidate.matchesCanonicalPayloadSha256()) {
                    throw SecurityException("Remote approval '$approvalId' rejected: payload_sha256 mismatch against diff payload.")
                }
                verified.add(candidate)
            }

            val shouldVerifyEnvelopeSig = (expectedDesktopPkBytes != null &&
                !expectedDeviceId.isNullOrBlank() &&
                expectedRequestTimestampMs != null) ||
                envelopeSigHex.isNotEmpty() ||
                envelopeTxSha.isNotEmpty()

            if (shouldVerifyEnvelopeSig) {
                if (envelopeHubId.isEmpty()) {
                    throw SecurityException("Remote approvals envelope rejected: missing hub_id.")
                }
                val envPkBytes = MeshWireValidator.decodeHexOrNull(envelopeDesktopPkHex, 32)
                    ?: throw SecurityException("Remote approvals envelope rejected: missing or malformed desktop_public_key_hex.")
                if (expectedDesktopPkBytes != null &&
                    !MeshWireValidator.constantTimeEquals(envPkBytes, expectedDesktopPkBytes)
                ) {
                    throw SecurityException("Remote approvals envelope rejected: desktop_public_key_hex mismatch against enrolled key.")
                }
                val devId = expectedDeviceId?.trim()?.takeIf { it.isNotEmpty() }
                    ?: rootObj?.optString("device_id", rootObj.optString("deviceId", ""))?.trim().orEmpty()
                if (devId.isEmpty()) {
                    throw SecurityException("Remote approvals envelope rejected: missing device_id.")
                }
                val reqTs = expectedRequestTimestampMs
                    ?: rootObj?.takeIf { it.has("request_timestamp_ms") }?.optLong("request_timestamp_ms", -1L)?.takeIf { it >= 0L }
                    ?: throw SecurityException("Remote approvals envelope rejected: missing requestTimestampMs.")
                val cardsDigestLower = MeshWireValidator.computeApprovalCardsDigestSha256(computedCardTxShas)
                val listTx = MeshWireValidator.buildPollApprovalsListTranscriptV1(
                    hubId = envelopeHubId,
                    deviceId = devId,
                    requestTimestampMs = reqTs,
                    cardsDigestSha256 = cardsDigestLower
                )
                val expectedListTxSha = MeshWireValidator.sha256Hex(listTx.toByteArray(java.nio.charset.StandardCharsets.UTF_8))
                if (envelopeTxSha.isNotEmpty() &&
                    !MeshWireValidator.constantTimeHexEquals(envelopeTxSha, expectedListTxSha)
                ) {
                    throw SecurityException("Remote approvals envelope rejected: approvals_transcript_sha256 mismatch.")
                }
                val envSigBytes = MeshWireValidator.decodeHexOrNull(envelopeSigHex, 64)
                    ?: throw SecurityException("Remote approvals envelope rejected: missing or malformed desktop_signature_hex.")
                val verifyKey = expectedDesktopPkBytes ?: envPkBytes
                if (!MeshWireValidator.verifyEd25519Signature(
                        publicKey32 = verifyKey,
                        messageUtf8 = listTx.toByteArray(java.nio.charset.StandardCharsets.UTF_8),
                        signature64 = envSigBytes
                    )
                ) {
                    throw SecurityException("Remote approvals envelope rejected: desktop Ed25519 v1 signature verification failed.")
                }
            }

            return verified
        }
    }
}

/**
 * Transactional, fail-closed state machine coordinating preview sandbox isolation and
 * hardware-attested, nonce-bound, server-confirmed remote approvals (`P0 #3`).
 */
class RemoteApprovalTransactionCoordinator(
    initialPreviewApprovals: List<MobilePendingApproval> = listOf(PreviewApprovalCard),
    initialLiveApprovals: List<MobilePendingApproval> = emptyList(),
    private val policyController: AirGapTransferPolicyController = AirGapTransferPolicyController.global
) {
    val previewApprovals: MutableList<MobilePendingApproval> =
        initialPreviewApprovals.filter { it.isFixtureOrPreview }.toMutableList()

    val livePendingApprovals: MutableList<MobilePendingApproval> =
        initialLiveApprovals.filter { !it.isFixtureOrPreview }.toMutableList()

    private val lifecycleStates = mutableMapOf<String, LiveApprovalLifecycleState>().apply {
        livePendingApprovals.forEach { put(it.approvalId, LiveApprovalLifecycleState.PENDING) }
    }

    private val consumedApprovalIds = mutableSetOf<String>()
    private val consumedNonces = mutableSetOf<String>()

    fun isApprovalConsumed(approvalId: String, nonce: String = ""): Boolean =
        approvalId in consumedApprovalIds || (nonce.isNotBlank() && nonce in consumedNonces)

    fun syncPendingApprovalsForTransaction(approvals: List<MobilePendingApproval>) {
        livePendingApprovals.clear()
        for (item in approvals) {
            if (item.isFixtureOrPreview) continue
            if (isApprovalConsumed(item.approvalId, item.effectiveNonce)) continue
            livePendingApprovals.add(item)
            if (lifecycleStates[item.approvalId] == null) {
                lifecycleStates[item.approvalId] = LiveApprovalLifecycleState.PENDING
            }
        }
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
            require(!item.isFixtureOrPreview) { "Preview fixture cards must never enter livePendingApprovals." }
            if (isApprovalConsumed(item.approvalId, item.effectiveNonce)) {
                guardrailTrippedCount += 1
                blockedBanner = "$BLOCKED_RECEIPT_PREFIX (approval '${item.approvalId}' already consumed; replay refused)"
                continue
            }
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
        onVerifiedHaptic: () -> Unit = {},
        nowUnixMs: Long = System.currentTimeMillis(),
        expectedDesktopPubkeyHex: String? = null,
        expectedDeviceId: String? = null,
        requireDesktopSignature: Boolean = true,
        rejectPreviewFixtureAtLiveBoundary: Boolean = false
    ): ApprovalTransactionOutcome {
        val cleanDecision = decision.trim().lowercase(Locale.US)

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

        if (approval.isFixtureOrPreview) {
            if (rejectPreviewFixtureAtLiveBoundary) {
                return failClosed("preview fixture card '${approval.approvalId}' hard-rejected at live decision boundary")
            }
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

        if (isApprovalConsumed(approval.approvalId, approval.effectiveNonce)) {
            guardrailTrippedCount += 1
            val message = "$BLOCKED_RECEIPT_PREFIX (approval '${approval.approvalId}' already consumed; single-use replay refused)"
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

        if (approval.isExpired(nowUnixMs)) {
            return failClosed("approval card '${approval.approvalId}' expired (${approval.expiresAtUnixMs} <= $nowUnixMs)")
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
            expectedNonce = approval.effectiveNonce,
            expectedPayloadSha256 = approval.payloadSha256
        )
        if (!signatureValid) {
            return failClosed("hardware ECDSA assertion failed cryptographic verification")
        }

        if (onSubmitRemoteDecision == null) {
            return failClosed("authenticated LAN transport unavailable")
        }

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

        val verifiedAck = try {
            SelfwareJsonParser.parseAndVerifyMeshDecideAckEnvelope(
                json = response.bodyUtf8,
                expectedApprovalId = approval.approvalId,
                expectedPayloadSha256 = approval.payloadSha256,
                requestedDecision = cleanDecision,
                approvalExpiresAtUnixMs = approval.expiresAtUnixMs,
                approvalCreatedAtUnixMs = approval.createdAtMs.takeIf { it > 0L },
                nowUnixMs = nowUnixMs,
                expectedDesktopPubkeyHex = expectedDesktopPubkeyHex
                    ?: approval.desktopPublicKeyHex.takeIf { it.isNotBlank() },
                expectedDeviceId = expectedDeviceId,
                expectedChallengeNonce = approval.effectiveNonce,
                requireDesktopSignature = requireDesktopSignature
            )
        } catch (err: Throwable) {
            return failClosed("desktop MeshDecideAckEnvelope verification failed: ${err.message ?: err.javaClass.simpleName}")
        }

        if (!verifiedAck.toctouVerified) {
            return failClosed("desktop reported toctou_verified == false; keeping approval pending")
        }

        val terminalState = if (cleanDecision == "deny" || cleanDecision == "reject") {
            LiveApprovalLifecycleState.DENIED
        } else {
            LiveApprovalLifecycleState.APPROVED
        }
        lifecycleStates[approval.approvalId] = terminalState
        consumedApprovalIds.add(approval.approvalId)
        if (approval.effectiveNonce.isNotBlank()) {
            consumedNonces.add(approval.effectiveNonce)
        }
        livePendingApprovals.removeAll { it.approvalId == approval.approvalId }
        blockedBanner = null
        verifiedCommitCount += 1
        val receiptSummary = verifiedAck.receipt?.takeIf { it.isNotBlank() }
            ?: "Verified HTTP ${response.statusCode} (${terminalState.name.lowercase(Locale.US)}): ${approval.toolName} [mac:${response.transcriptMacHex.take(12)}]"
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
    riskLabel = "[demo sandbox]",
    summary = "Preview Sandbox Demo: Tighten WCAG contrast tokens & 48dp touch targets in SelfwareTheme.kt",
    diffOrPreview = PREVIEW_DIFF_TEXT,
    payloadSha256 = SovereignLanChannelValidator.computeApprovalPayloadSha256("file_edit", PREVIEW_DIFF_TEXT),
    serverNonce = "",
    biometricChallengeNonce = "preview_demo_nonce_0001",
    isLocalPreview = true,
    isPreviewFixture = true
)

internal val PreviewPdvrCards = listOf(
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
        verify = "ControlPlaneP0P1SecurityUnitTest & DesignSystemAccessibilityTest passed all contrast checks.",
        reflect = "Zero pure-black voids; muted labels clear 5.39:1 (>= 4.8:1 AA) on elevated panels.",
        isPreviewFixture = true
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
        plan = "Require serverNonce >= 16, payloadSha256 match, hardware StrongBox/TEE signature, and verified 2xx receipt.",
        action = "Awaiting hardware-signed human gate approval before committing edit to desktop workspace.",
        verify = "Pending verified 2xx authenticated server receipt (Ask-First mode).",
        reflect = "Preview demo cards isolated strictly inside LOCAL PREVIEW SANDBOX.",
        isPreviewFixture = true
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
        plan = "Run JUnit P0/P1 security suite against DNS rebinding, 3xx redirects, IMDS, and MAC/Ed25519 checks.",
        action = "Executing unit verification across bridge, theme, models, privacy, and renderer.",
        verify = "Zero cloud egress observed in Rust + Android TrafficStats.",
        reflect = "Preserve all existing Compose testTags.",
        isPreviewFixture = true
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
        action = "Added fail-closed decoding and (opGeneration, appId, expectedVersion) optimistic widget fencing.",
        verify = "Stale completions dropped; failed dispatches roll back optimistic widget overrides.",
        reflect = "Single-column flow keeps primary controls in 48dp thumb reach.",
        isPreviewFixture = true
    )
)

internal val PreviewCheckpoints = listOf(
    FrostCheckpointEntry("ckpt-0920-b", "Preview Demo: Pre-diff clean tree", "07:42", TraceStepState.PARTIAL),
    FrostCheckpointEntry("ckpt-0920-a", "Preview Demo: Theme & WCAG pass", "07:36", TraceStepState.PARTIAL)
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
    initialLiveBudget: ControlPlaneBudgetTelemetry = ControlPlaneBudgetTelemetry(),
    private val clockMs: () -> Long = { System.currentTimeMillis() }
) {
    var previewSandboxMode: Boolean = initialPreviewSandboxMode
        private set

    private val _liveApprovals = initialLiveApprovals.filter { !it.isFixtureOrPreview }.toMutableList()
    private val _livePdvrCards = initialLivePdvrCards.filter { !it.isPreviewFixture }.toMutableList()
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
    var activeRecoveryGuidance: AndroidRecoveryGuidance? = null
        private set

    fun setRecoveryGuidance(guidance: AndroidRecoveryGuidance?) {
        activeRecoveryGuidance = guidance
    }

    fun clearRecoveryGuidance() {
        activeRecoveryGuidance = null
        liveErrorNote = null
    }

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

    private val consumedApprovalIds = mutableSetOf<String>()
    private val consumedNonces = mutableSetOf<String>()

    fun isApprovalConsumed(approvalId: String, nonce: String = ""): Boolean =
        approvalId in consumedApprovalIds || (nonce.isNotBlank() && nonce in consumedNonces)

    fun markApprovalConsumed(approval: MobilePendingApproval) {
        consumedApprovalIds.add(approval.approvalId)
        if (approval.effectiveNonce.isNotBlank()) {
            consumedNonces.add(approval.effectiveNonce)
        }
        _liveApprovals.removeAll { it.approvalId == approval.approvalId }
    }

    fun updateLiveSnapshot(
        approvals: List<MobilePendingApproval>? = null,
        pdvrCards: List<PdvrTraceCardModel>? = null,
        checkpoints: List<FrostCheckpointEntry>? = null,
        budget: ControlPlaneBudgetTelemetry? = null
    ) {
        if (approvals != null) {
            _liveApprovals.clear()
            _liveApprovals.addAll(
                approvals.filter { !it.isFixtureOrPreview && !isApprovalConsumed(it.approvalId, it.effectiveNonce) }
            )
        }
        if (pdvrCards != null) {
            _livePdvrCards.clear()
            _livePdvrCards.addAll(pdvrCards.filter { !it.isPreviewFixture })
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
            liveStatusNote = "Air-Gap Hard Lock active — LAN polling blocked (OS egress unmeasured)."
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
            _liveApprovals.addAll(
                cards.filter { !it.isFixtureOrPreview && !isApprovalConsumed(it.approvalId, it.effectiveNonce) }
            )
            liveStatusNote = "Synced ${_liveApprovals.size} pending approval(s) from $pairedEndpoint."
        }.onFailure { err ->
            liveErrorNote = err.message ?: "Failed polling /api/mesh/approvals."
        }
    }

    /**
     * Executes an approval decision (`"once"` or `"deny"`) (`P0 #2`).
     * Requires a verified desktop [MeshDecideAckEnvelope] (`toctouVerified == true`, valid expiry & skew windows);
     * NO legacy nonblank-receipt string fallback is permitted, and preview/demo fixture cards are hard-rejected
     * at the live decision boundary when `previewSandboxMode == false`.
     */
    suspend fun decideApproval(
        approval: MobilePendingApproval,
        decision: String,
        onDecideLiveApproval: (suspend (MobilePendingApproval, String) -> TransactionalDecisionOutcome)?,
        nowUnixMs: Long = clockMs()
    ): Boolean {
        val canonical = decision.trim().lowercase(Locale.US)
        if (previewSandboxMode) {
            _previewApprovals.removeAll { it.approvalId == approval.approvalId }
            previewLastReceipt = "PREVIEW SANDBOX ONLY (${canonical.uppercase(Locale.US)}): ${approval.toolName}"
            return true
        }
        if (approval.isFixtureOrPreview) {
            liveLastReceipt = null
            liveErrorNote =
                "BLOCKED: Preview/demo fixture card '${approval.approvalId}' rejected at live decision callback boundary."
            return false
        }

        if (isApprovalConsumed(approval.approvalId, approval.effectiveNonce)) {
            liveLastReceipt = null
            liveErrorNote =
                "BLOCKED: Approval '${approval.approvalId}' was already consumed (single-use; replay refused)."
            return false
        }

        liveErrorNote = null
        if (canonical != "once" && canonical != "deny") {
            liveLastReceipt = null
            liveErrorNote = "BLOCKED: Remote approvals map strictly to 'once' or 'deny'; approval kept pending."
            return false
        }
        if (approval.isExpired(nowUnixMs)) {
            liveLastReceipt = null
            liveErrorNote =
                "BLOCKED: Approval card '${approval.approvalId}' expired (${approval.expiresAtUnixMs} <= $nowUnixMs); approval kept pending."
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
                val rawErr = outcome.errorMessage
                    ?: "Remote approval was not committed by desktop; kept pending."
                liveErrorNote = if (rawErr.startsWith("BLOCKED:", ignoreCase = true)) {
                    rawErr
                } else {
                    "BLOCKED: $rawErr"
                }
                return false
            }
            val ack = outcome.serverAck
            if (ack == null) {
                liveLastReceipt = null
                liveErrorNote =
                    "BLOCKED: Missing verified desktop MeshDecideAckEnvelope; approval kept pending."
                return false
            }
            if (!ack.toctouVerified) {
                liveLastReceipt = null
                liveErrorNote =
                    "BLOCKED: Desktop hub reported toctou_verified == false; approval kept pending."
                return false
            }
            val commitCheck = runCatching {
                ack.verifyForCommit(
                    expectedApprovalId = approval.approvalId,
                    expectedPayloadSha256 = approval.payloadSha256,
                    requestedDecision = canonical,
                    approvalExpiresAtUnixMs = approval.expiresAtUnixMs,
                    approvalCreatedAtUnixMs = approval.createdAtMs.takeIf { it > 0L },
                    nowUnixMs = nowUnixMs
                )
            }
            if (commitCheck.isFailure) {
                liveLastReceipt = null
                val detail = commitCheck.exceptionOrNull()?.message
                    ?: "Desktop MeshDecideAckEnvelope failed commit verification"
                liveErrorNote = if (detail.startsWith("BLOCKED:", ignoreCase = true)) {
                    detail
                } else {
                    "BLOCKED: $detail"
                }
                return false
            }
            markApprovalConsumed(approval)
            liveLastReceipt =
                "Desktop committed ${canonical.uppercase(Locale.US)}: ${approval.toolName} (sha256 ${approval.payloadSha256.take(12)}…)"
            return true
        }

        liveLastReceipt = null
        liveErrorNote = "BLOCKED: No verified desktop mesh session available; approval kept pending."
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
        if (onAbortActiveOperation != null) {
            val rc = runCatching { onAbortActiveOperation.invoke() }.getOrDefault(-1)
            liveIsPaused = true
            liveStatusNote = if (rc == 0) {
                "Cancelled active on-device operation via sw_mobile_cancel_operation."
            } else {
                "Cancellation signal sent (no active native synthesis operation running)."
            }
        } else {
            liveIsPaused = !liveIsPaused
            liveStatusNote = if (liveIsPaused) {
                "Run paused. Inspect checkpoints or resume when ready."
            } else {
                "Autonomous loop resumed in ${executionMode.label} mode."
            }
        }
    }

    fun clearPairedSession() {
        _liveApprovals.clear()
        liveStatusNote = null
        liveLastReceipt = null
        liveErrorNote = null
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

/**
 * Turnkey modal overlay wrapper so `MainActivity.kt` can mount the hardened Control Plane
 * with both `DeviceMeshHubClient` live callbacks and segregated preview sandbox support.
 */
@Composable
fun ControlPlaneModalOverlay(
    visible: Boolean,
    airGapHardLock: Boolean,
    onClose: () -> Unit,
    pairedEndpoint: String? = null,
    lanSessionKey: ByteArray? = null,
    expectedDesktopPubkeyHex: String? = null,
    expectedDeviceId: String? = null,
    initialPreviewSandboxMode: Boolean = false,
    initialLiveApprovals: List<MobilePendingApproval> = emptyList(),
    livePdvrCards: List<PdvrTraceCardModel> = emptyList(),
    liveCheckpoints: List<FrostCheckpointEntry> = emptyList(),
    liveBudget: ControlPlaneBudgetTelemetry = ControlPlaneBudgetTelemetry(),
    showLocalPreviewSandbox: Boolean = false,
    selectedExecutionMode: ExecutionMode = ExecutionMode.ASK_FIRST,
    onExecutionModeChanged: ((ExecutionMode) -> Unit)? = null,
    onPollLiveApprovals: (suspend () -> Result<List<MobilePendingApproval>>)? = null,
    onDecideLiveApproval: (suspend (MobilePendingApproval, String) -> TransactionalDecisionOutcome)? = null,
    onAbortActiveOperation: (() -> Int)? = null,
    onResumeCheckpoint: (suspend (FrostCheckpointEntry) -> Result<String>)? = null,
    onSignHardwareApproval: ((MobilePendingApproval, String) -> HardwareApprovalAssertion?)? = null,
    sovereignTailnetOptIn: Boolean = false,
    onSovereignTailnetOptInChanged: ((Boolean) -> Unit)? = null,
    onCheckDesktopHealth: (suspend () -> Result<MeshHealthEnvelope>)? = null,
    onRunDesktopOffloadTest: (suspend (String) -> MeshOffloadOutcome)? = null,
    onSyncEncryptedVaultDelta: (suspend () -> Result<MeshVaultSyncAckEnvelope>)? = null,
    onUnpairDesktopMesh: (() -> Unit)? = null,
    recoveryGuidance: AndroidRecoveryGuidance? = null,
    onRecoveryAction: (suspend (RecoveryNextAction) -> Result<String>)? = null,
    onConfirmRecoveryReset: (suspend () -> Result<String>)? = null,
    modifier: Modifier = Modifier
) {
    if (!visible) return
    run {
        Surface(
            color = SelfwareColors.Canvas,
            contentColor = SelfwareColors.TextPrimary,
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
                        color = SelfwareColors.TextPrimary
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
                            tint = SelfwareColors.TextPrimary
                        )
                    }
                }
                ControlPlaneScreen(
                    airGapHardLock = airGapHardLock,
                    pairedEndpoint = pairedEndpoint,
                    initialPreviewSandboxMode = initialPreviewSandboxMode,
                    liveApprovals = initialLiveApprovals,
                    livePdvrCards = livePdvrCards,
                    liveCheckpoints = liveCheckpoints,
                    liveBudget = liveBudget,
                    showLocalPreviewSandbox = showLocalPreviewSandbox,
                    selectedExecutionMode = selectedExecutionMode,
                    onExecutionModeChanged = onExecutionModeChanged,
                    lanSessionKey = lanSessionKey,
                    expectedDesktopPubkeyHex = expectedDesktopPubkeyHex,
                    expectedDeviceId = expectedDeviceId,
                    onPollLiveApprovals = onPollLiveApprovals,
                    onDecideLiveApproval = onDecideLiveApproval,
                    onAbortActiveOperation = onAbortActiveOperation,
                    onResumeCheckpoint = onResumeCheckpoint,
                    onSignHardwareApproval = onSignHardwareApproval,
                    sovereignTailnetOptIn = sovereignTailnetOptIn,
                    onSovereignTailnetOptInChanged = onSovereignTailnetOptInChanged,
                    onCheckDesktopHealth = onCheckDesktopHealth,
                    onRunDesktopOffloadTest = onRunDesktopOffloadTest,
                    onSyncEncryptedVaultDelta = onSyncEncryptedVaultDelta,
                    onUnpairDesktopMesh = onUnpairDesktopMesh,
                    recoveryGuidance = recoveryGuidance,
                    onRecoveryAction = onRecoveryAction,
                    onConfirmRecoveryReset = onConfirmRecoveryReset,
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
    initialPreviewSandboxMode: Boolean = false,
    liveApprovals: List<MobilePendingApproval> = emptyList(),
    initialLiveApprovals: List<MobilePendingApproval> = liveApprovals,
    livePdvrCards: List<PdvrTraceCardModel> = emptyList(),
    liveCheckpoints: List<FrostCheckpointEntry> = emptyList(),
    liveBudget: ControlPlaneBudgetTelemetry = ControlPlaneBudgetTelemetry(),
    showLocalPreviewSandbox: Boolean = false,
    selectedExecutionMode: ExecutionMode = ExecutionMode.ASK_FIRST,
    onExecutionModeChanged: ((ExecutionMode) -> Unit)? = null,
    lanSessionKey: ByteArray? = null,
    expectedDesktopPubkeyHex: String? = null,
    expectedDeviceId: String? = null,
    onPollLiveApprovals: (suspend () -> Result<List<MobilePendingApproval>>)? = null,
    onDecideLiveApproval: (suspend (MobilePendingApproval, String) -> TransactionalDecisionOutcome)? = null,
    onAbortActiveOperation: (() -> Int)? = null,
    onResumeCheckpoint: (suspend (FrostCheckpointEntry) -> Result<String>)? = null,
    onSignHardwareApproval: ((MobilePendingApproval, String) -> HardwareApprovalAssertion?)? = null,
    sovereignTailnetOptIn: Boolean = false,
    onSovereignTailnetOptInChanged: ((Boolean) -> Unit)? = null,
    onCheckDesktopHealth: (suspend () -> Result<MeshHealthEnvelope>)? = null,
    onRunDesktopOffloadTest: (suspend (String) -> MeshOffloadOutcome)? = null,
    onSyncEncryptedVaultDelta: (suspend () -> Result<MeshVaultSyncAckEnvelope>)? = null,
    onUnpairDesktopMesh: (() -> Unit)? = null,
    recoveryGuidance: AndroidRecoveryGuidance? = null,
    onRecoveryAction: (suspend (RecoveryNextAction) -> Result<String>)? = null,
    onConfirmRecoveryReset: (suspend () -> Result<String>)? = null,
    lanControlClient: SovereignLanControlClient = remember { SovereignLanControlClient() },
    policyController: AirGapTransferPolicyController = AirGapTransferPolicyController.global,
    ioDispatcher: CoroutineDispatcher = Dispatchers.IO,
    modifier: Modifier = Modifier
) {
    run {
        val view = LocalView.current
        val scope = rememberCoroutineScope()
        val effectiveInitialLive = if (liveApprovals.isNotEmpty()) liveApprovals else initialLiveApprovals
        val coordinator = remember {
            ControlPlaneCoordinator(
                initialPreviewSandboxMode = initialPreviewSandboxMode,
                initialLiveApprovals = effectiveInitialLive,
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

        LaunchedEffect(effectiveInitialLive, livePdvrCards, liveCheckpoints, liveBudget) {
            coordinator.updateLiveSnapshot(
                approvals = effectiveInitialLive,
                pdvrCards = livePdvrCards,
                checkpoints = liveCheckpoints,
                budget = liveBudget
            )
            bumpUi()
        }

        @Suppress("UNUSED_EXPRESSION")
        uiTick

        var executionModeName by rememberSaveable(selectedExecutionMode.name) {
            mutableStateOf(selectedExecutionMode.name)
        }
        val executionMode = remember(executionModeName) {
            runCatching { ExecutionMode.valueOf(executionModeName) }.getOrDefault(selectedExecutionMode)
        }
        var modeMenuExpanded by remember { mutableStateOf(false) }
        var selectedRoleName by rememberSaveable { mutableStateOf(SwarmWorkerRole.ALL.name) }
        val selectedRole = remember(selectedRoleName) {
            runCatching { SwarmWorkerRole.valueOf(selectedRoleName) }.getOrDefault(SwarmWorkerRole.ALL)
        }
        var activeSheetApproval by remember { mutableStateOf<MobilePendingApproval?>(null) }
        var isSubmittingDecision by remember { mutableStateOf(false) }
        var blockedBanner by remember { mutableStateOf<String?>(null) }
        var previewSandboxBanner by remember { mutableStateOf<String?>(null) }
        var expandedCards by remember { mutableStateOf(setOf("pdvr-2")) }
        var showCheckpoints by rememberSaveable { mutableStateOf(false) }
        var localTailnetOptIn by rememberSaveable(sovereignTailnetOptIn) { mutableStateOf(sovereignTailnetOptIn) }
        val tailnetEndpointBlocked = !localTailnetOptIn &&
            !pairedEndpoint.isNullOrBlank() &&
            MeshQrScannerHelper.isTailscaleEndpointHostSyntax(pairedEndpoint)
        var lastMeshHealth by remember { mutableStateOf<MeshHealthEnvelope?>(null) }
        var lastMeshHealthError by remember { mutableStateOf<String?>(null) }
        var isCheckingMeshHealth by remember { mutableStateOf(false) }
        var lastOffloadOutcome by remember { mutableStateOf<MeshOffloadOutcome?>(null) }
        var isRunningOffload by remember { mutableStateOf(false) }
        var lastVaultSyncAck by remember { mutableStateOf<MeshVaultSyncAckEnvelope?>(null) }
        var lastVaultSyncError by remember { mutableStateOf<String?>(null) }
        var isSyncingVault by remember { mutableStateOf(false) }
        var isHandlingRecoveryAction by remember { mutableStateOf(false) }
        var localRecoveryGuidance by remember(recoveryGuidance) { mutableStateOf(recoveryGuidance) }
        var localRecoveryStatus by remember { mutableStateOf<String?>(null) }

        val txCoordinator = remember(policyController) {
            RemoteApprovalTransactionCoordinator(
                initialPreviewApprovals = emptyList(),
                initialLiveApprovals = emptyList(),
                policyController = policyController
            )
        }

        val liveLifecycleStates = remember {
            mutableStateMapOf<String, LiveApprovalLifecycleState>().apply {
                effectiveInitialLive.filter { !it.isFixtureOrPreview }.forEach {
                    put(it.approvalId, LiveApprovalLifecycleState.PENDING)
                }
            }
        }

        fun resetLocalMeshHubUiState() {
            lastMeshHealth = null
            lastMeshHealthError = null
            lastOffloadOutcome = null
            lastVaultSyncAck = null
            lastVaultSyncError = null
            blockedBanner = null
            if (activeSheetApproval?.isFixtureOrPreview != true) {
                activeSheetApproval = null
            }
            liveLifecycleStates.clear()
            coordinator.clearPairedSession()
            bumpUi()
        }

        LaunchedEffect(pairedEndpoint) {
            if (pairedEndpoint.isNullOrBlank()) {
                resetLocalMeshHubUiState()
            }
        }

        val previewMode = coordinator.previewSandboxMode
        val isPaired = !airGapHardLock && !pairedEndpoint.isNullOrBlank() && isSovereignLanEndpoint(pairedEndpoint)
        val displayedApprovals = coordinator.displayedApprovals
        val displayedLiveApprovals = displayedApprovals.filter { !it.isFixtureOrPreview }
        val displayedPdvr = coordinator.displayedPdvrCards
        val displayedCheckpoints = coordinator.displayedCheckpoints
        val budget = coordinator.displayedBudget

        val filteredCards = if (selectedRole == SwarmWorkerRole.ALL) {
            displayedPdvr
        } else {
            displayedPdvr.filter { it.role == selectedRole }
        }

        suspend fun executeApprovalActionSuspend(
            approval: MobilePendingApproval,
            decision: String,
            modifyNote: String? = null
        ): Boolean {
            val cleanDecision = decision.trim().lowercase(Locale.US)
            if (previewMode || (showLocalPreviewSandbox && approval.isFixtureOrPreview)) {
                val detail = if (cleanDecision == "modify" && !modifyNote.isNullOrBlank()) {
                    "modify (${modifyNote.trim()})"
                } else {
                    cleanDecision
                }
                if (previewMode) {
                    coordinator.decideApproval(
                        approval = approval,
                        decision = cleanDecision,
                        onDecideLiveApproval = null
                    )
                }
                previewSandboxBanner =
                    "[PREVIEW SANDBOX] Simulated '$detail' on ${approval.toolName} — NO REMOTE MUTATION"
                return true
            }

            if (approval.isFixtureOrPreview) {
                blockedBanner =
                    "BLOCKED: Preview/demo fixture card '${approval.approvalId}' rejected at live decision boundary."
                return false
            }
            if (coordinator.isApprovalConsumed(approval.approvalId, approval.effectiveNonce) ||
                txCoordinator.isApprovalConsumed(approval.approvalId, approval.effectiveNonce)
            ) {
                blockedBanner =
                    "BLOCKED: Approval '${approval.approvalId}' was already consumed (single-use; replay refused)."
                return false
            }
            if (tailnetEndpointBlocked) {
                liveLifecycleStates[approval.approvalId] = LiveApprovalLifecycleState.PENDING
                blockedBanner =
                    "BLOCKED: Tailscale overlay (100.64.0.0/10 or *.ts.net) is disabled in Strict LAN mode — enable Sovereign Tailnet opt-in."
                return false
            }

            if (onDecideLiveApproval != null && isPaired) {
                liveLifecycleStates[approval.approvalId] = LiveApprovalLifecycleState.SUBMITTING
                val committed = coordinator.decideApproval(
                    approval = approval,
                    decision = cleanDecision,
                    onDecideLiveApproval = onDecideLiveApproval
                )
                if (committed) {
                    liveLifecycleStates[approval.approvalId] =
                        if (cleanDecision == "deny") LiveApprovalLifecycleState.DENIED else LiveApprovalLifecycleState.APPROVED
                    blockedBanner = null
                } else {
                    liveLifecycleStates[approval.approvalId] = LiveApprovalLifecycleState.PENDING
                    blockedBanner = coordinator.displayedErrorNote
                        ?: "${RemoteApprovalTransactionCoordinator.BLOCKED_RECEIPT_PREFIX} (desktop rejected approval)"
                }
                return committed
            }

            txCoordinator.syncPendingApprovalsForTransaction(displayedLiveApprovals)
            liveLifecycleStates[approval.approvalId] = LiveApprovalLifecycleState.SUBMITTING
            val outcome = withContext(ioDispatcher) {
                txCoordinator.executeDecision(
                    approval = approval,
                    decision = cleanDecision,
                    airGapHardLock = airGapHardLock,
                    modifyNote = modifyNote,
                    expectedDesktopPubkeyHex = expectedDesktopPubkeyHex,
                    expectedDeviceId = expectedDeviceId,
                    requireDesktopSignature = true,
                    rejectPreviewFixtureAtLiveBoundary = true,
                    onSignHardwareApproval = onSignHardwareApproval,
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

            return when (outcome) {
                is ApprovalTransactionOutcome.CommittedRemoteReceipt -> {
                    liveLifecycleStates[approval.approvalId] = outcome.finalState
                    coordinator.markApprovalConsumed(approval)
                    blockedBanner = null
                    true
                }
                is ApprovalTransactionOutcome.BlockedFailClosed -> {
                    liveLifecycleStates[approval.approvalId] = LiveApprovalLifecycleState.PENDING
                    blockedBanner = outcome.reason
                    false
                }
                is ApprovalTransactionOutcome.PreviewSandboxSimulated -> {
                    previewSandboxBanner = outcome.sandboxMessage
                    true
                }
            }
        }

        Column(
            modifier = modifier
                .background(SelfwareColors.Canvas)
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

            // 0B. Actionable Recovery Guidance Card (`v0.9.40 P1-5`)
            val effectiveControlRecoveryGuidance: AndroidRecoveryGuidance? = localRecoveryGuidance
                ?: coordinator.activeRecoveryGuidance
                ?: (blockedBanner ?: coordinator.displayedErrorNote)?.takeIf { !previewMode && it.isNotBlank() }?.let { errText ->
                    AndroidRecoveryGuidance(
                        whatHappened = errText,
                        protectedStateChanged = false,
                        availableActions = AndroidRecoveryGuidance.ALL_STANDARD_ACTIONS,
                        draftsPreserved = true,
                        diagnosticsDetail = "surface=control_plane\nair_gap_hard_lock=$airGapHardLock\npaired=$isPaired\nerror=$errText",
                        opGeneration = 1L
                    )
                }

            if (!previewMode && effectiveControlRecoveryGuidance != null) {
                ActionableRecoveryCard(
                    guidance = effectiveControlRecoveryGuidance,
                    isBusy = isHandlingRecoveryAction,
                    cardTestTag = "control_plane_recovery_card",
                    retryButtonTestTag = "control_recovery_action_retry",
                    tagPrefix = "control_recovery",
                    onAction = { action ->
                        SelfwareHaptics.tap(view)
                        when (action) {
                            RecoveryNextAction.RETRY -> {
                                isHandlingRecoveryAction = true
                                scope.launch {
                                    val res = if (onRecoveryAction != null) {
                                        runCatching { onRecoveryAction.invoke(RecoveryNextAction.RETRY) }.getOrElse { Result.failure(it) }
                                    } else {
                                        coordinator.pollApprovals(
                                            airGapHardLock = airGapHardLock,
                                            isPaired = isPaired,
                                            pairedEndpoint = pairedEndpoint,
                                            onPollLiveApprovals = onPollLiveApprovals
                                        )
                                        Result.success("Retried Control Plane synchronization.")
                                    }
                                    res.onSuccess { msg ->
                                        localRecoveryStatus = msg
                                        blockedBanner = null
                                        localRecoveryGuidance = null
                                        coordinator.clearRecoveryGuidance()
                                    }.onFailure { err ->
                                        blockedBanner = err.message ?: "Retry failed."
                                    }
                                    isHandlingRecoveryAction = false
                                    bumpUi()
                                }
                            }

                            RecoveryNextAction.RESUME -> {
                                isHandlingRecoveryAction = true
                                scope.launch {
                                    val res = if (onRecoveryAction != null) {
                                        runCatching { onRecoveryAction.invoke(RecoveryNextAction.RESUME) }.getOrElse { Result.failure(it) }
                                    } else {
                                        Result.success("Resumed Control Plane session; protected state unchanged.")
                                    }
                                    res.onSuccess { msg ->
                                        localRecoveryStatus = msg
                                        blockedBanner = null
                                        localRecoveryGuidance = null
                                        coordinator.clearRecoveryGuidance()
                                    }.onFailure { err ->
                                        blockedBanner = err.message ?: "Resume failed."
                                    }
                                    isHandlingRecoveryAction = false
                                    bumpUi()
                                }
                            }

                            RecoveryNextAction.RESTORE_PREVIOUS -> {
                                isHandlingRecoveryAction = true
                                scope.launch {
                                    val res = if (onRecoveryAction != null) {
                                        runCatching { onRecoveryAction.invoke(RecoveryNextAction.RESTORE_PREVIOUS) }.getOrElse { Result.failure(it) }
                                    } else {
                                        val latestCkpt = displayedCheckpoints.firstOrNull()
                                        if (latestCkpt != null && onResumeCheckpoint != null) {
                                            coordinator.resumeCheckpoint(latestCkpt, onResumeCheckpoint)
                                            Result.success("Restored previous checkpoint '${latestCkpt.label}'.")
                                        } else {
                                            Result.success("Previous verified state retained (no checkpoint change needed).")
                                        }
                                    }
                                    res.onSuccess { msg ->
                                        localRecoveryStatus = msg
                                        blockedBanner = null
                                        localRecoveryGuidance = null
                                        coordinator.clearRecoveryGuidance()
                                    }.onFailure { err ->
                                        blockedBanner = err.message ?: "Restore previous failed."
                                    }
                                    isHandlingRecoveryAction = false
                                    bumpUi()
                                }
                            }

                            RecoveryNextAction.INSPECT_DIAGNOSTICS,
                            RecoveryNextAction.RESET_AFTER_CONFIRMATION -> {
                                // Handled inside ActionableRecoveryCard
                            }
                        }
                    },
                    onConfirmReset = {
                        SelfwareHaptics.milestoneGuardrail(view)
                        isHandlingRecoveryAction = true
                        scope.launch {
                            val res = if (onConfirmRecoveryReset != null) {
                                runCatching { onConfirmRecoveryReset.invoke() }.getOrElse { Result.failure(it) }
                            } else {
                                resetLocalMeshHubUiState()
                                Result.success("Control Plane recovery state reset after explicit confirmation.")
                            }
                            res.onSuccess { msg ->
                                localRecoveryStatus = msg
                                blockedBanner = null
                                localRecoveryGuidance = null
                                coordinator.clearRecoveryGuidance()
                            }.onFailure { err ->
                                blockedBanner = err.message ?: "Confirmed reset failed."
                            }
                            isHandlingRecoveryAction = false
                            bumpUi()
                        }
                    }
                )
            }
            localRecoveryStatus?.let { recMsg ->
                Text(
                    text = recMsg,
                    style = SelfwareTypography.MonoCode,
                    color = SelfwareColors.StateVerified,
                    modifier = Modifier.testTag("control_recovery_status")
                )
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
                                            executionModeName = mode.name
                                            onExecutionModeChanged?.invoke(mode)
                                            modeMenuExpanded = false
                                        }
                                    )
                                }
                            }
                        }

                        val hasPinnedLanSession = isPaired &&
                            !expectedDesktopPubkeyHex.isNullOrBlank() &&
                            (onPollLiveApprovals != null || lanSessionKey != null)
                        HonestStatusBadge(
                            label = when {
                                previewMode -> "PREVIEW SANDBOX"
                                hasPinnedLanSession -> "LAN PAIRED · PINNED"
                                isPaired -> "LAN CONFIGURED (UNPINNED)"
                                airGapHardLock -> "AIR-GAP · CONFIGURED"
                                else -> "UNPAIRED"
                            },
                            level = when {
                                previewMode -> HonestStatusLevel.PARTIAL
                                hasPinnedLanSession -> HonestStatusLevel.VERIFIED
                                isPaired -> HonestStatusLevel.PARTIAL
                                else -> HonestStatusLevel.INFO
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
                                containerColor = if (isPaused && (previewMode || onAbortActiveOperation == null)) {
                                    SelfwareColors.StateVerified
                                } else {
                                    SelfwareColors.StateGuardrail
                                },
                                contentColor = SelfwareColors.OledCanvas
                            ),
                            modifier = Modifier
                                .weight(1f)
                                .m3TouchTarget()
                                .testTag("control_kill_switch_btn")
                        ) {
                            val showResumeLabel = isPaused && (previewMode || onAbortActiveOperation == null)
                            Icon(
                                imageVector = if (showResumeLabel) Icons.Default.PlayArrow else Icons.Default.Stop,
                                contentDescription = null
                            )
                            Spacer(Modifier.width(6.dp))
                            Text(
                                when {
                                    previewMode && isPaused -> "Resume Demo"
                                    showResumeLabel -> "Resume Run"
                                    else -> "Pause / Abort"
                                },
                                style = MaterialTheme.typography.labelLarge
                            )
                        }

                        IconButton(
                            onClick = {
                                SelfwareHaptics.tap(view)
                                scope.launch {
                                    if (!previewMode && tailnetEndpointBlocked) {
                                        SelfwareHaptics.milestoneGuardrail(view)
                                        blockedBanner =
                                            "BLOCKED: Tailscale overlay (100.64.0.0/10 or *.ts.net) is disabled in Strict LAN mode — enable Sovereign Tailnet opt-in."
                                    } else if (!previewMode && onPollLiveApprovals == null && !airGapHardLock && !pairedEndpoint.isNullOrBlank() && lanSessionKey != null) {
                                        val fetched = runCatching {
                                            withContext(ioDispatcher) {
                                                lanControlClient.fetchVerifiedPendingApprovals(
                                                    pairedEndpoint = pairedEndpoint,
                                                    sessionKey = lanSessionKey,
                                                    expectedDesktopPubkeyHex = expectedDesktopPubkeyHex,
                                                    expectedDeviceId = expectedDeviceId,
                                                    requireDesktopSignatures = true
                                                )
                                            }
                                        }
                                        coordinator.pollApprovals(
                                            airGapHardLock = airGapHardLock,
                                            isPaired = isPaired,
                                            pairedEndpoint = pairedEndpoint,
                                            onPollLiveApprovals = { fetched }
                                        )
                                        fetched.onFailure { err ->
                                            SelfwareHaptics.milestoneGuardrail(view)
                                            blockedBanner = "BLOCKED: ${err.message ?: "LAN poll verification failed"}"
                                        }.onSuccess {
                                            blockedBanner = null
                                        }
                                    } else {
                                        coordinator.pollApprovals(
                                            airGapHardLock = airGapHardLock,
                                            isPaired = isPaired,
                                            pairedEndpoint = pairedEndpoint,
                                            onPollLiveApprovals = onPollLiveApprovals
                                        )
                                    }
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
                    (blockedBanner ?: coordinator.displayedErrorNote)?.let { err ->
                        Text(
                            text = err,
                            style = SelfwareTypography.MonoCode,
                            color = SelfwareColors.StateGuardrail,
                            modifier = Modifier.testTag("control_blocked_banner")
                        )
                    }
                    coordinator.displayedLastReceipt?.let { receipt ->
                        Text(
                            text = receipt,
                            style = SelfwareTypography.MonoCode,
                            color = if (previewMode) SelfwareColors.StateApproval else SelfwareColors.StateVerified,
                            modifier = Modifier.testTag("control_last_receipt")
                        )
                    }
                }
            }

            // 1B. Interactive Big-Brain Mesh Hub Controls (Health, Offload, Vault Sync & Opt-In Tailnet)
            val meshHealthBadgeLabel = when {
                previewMode -> "PREVIEW · OFFLINE"
                airGapHardLock -> "AIR-GAP LOCKED"
                tailnetEndpointBlocked -> "TAILNET BLOCKED"
                lastMeshHealth != null -> "HEALTHY · ${lastMeshHealth!!.hubId.take(12)}"
                lastMeshHealthError != null -> "HEALTH FAILED"
                isPaired -> "UNCHECKED"
                else -> "UNPAIRED"
            }
            val meshHealthBadgeLevel = when {
                previewMode -> HonestStatusLevel.PARTIAL
                airGapHardLock || tailnetEndpointBlocked || lastMeshHealthError != null -> HonestStatusLevel.BLOCKED
                lastMeshHealth != null -> HonestStatusLevel.VERIFIED
                else -> HonestStatusLevel.PARTIAL
            }
            val meshHubStatusText = when {
                previewMode -> "Preview mode isolates live mesh endpoints (sandbox · OS egress unmeasured)."
                lastOffloadOutcome != null -> {
                    val outcome = lastOffloadOutcome!!
                    val reason = outcome.fallbackReason?.wireValue ?: "blocked"
                    val detail = outcome.fallbackDetail ?: "desktop offload unavailable"
                    when {
                        outcome.servedByDesktop && outcome.desktopResponse != null ->
                            "Offload: ${outcome.desktopResponse.model} (${outcome.desktopResponse.privacyTier} · LAN local)"
                        outcome.fallbackToLocalFg270m ->
                            "Offload fallback -> FG-270M ($reason): $detail"
                        else ->
                            "Offload blocked ($reason): $detail (no local GGUF loaded)"
                    }
                }
                lastVaultSyncAck != null -> {
                    val ack = lastVaultSyncAck!!
                    "Vault Sync: ${ack.appId}/${ack.artifactKind} v${ack.version} (${ack.storedBytes} B · LAN synced)"
                }
                !lastVaultSyncError.isNullOrBlank() -> "Vault Sync blocked: $lastVaultSyncError"
                !lastMeshHealthError.isNullOrBlank() -> "Health blocked: $lastMeshHealthError"
                lastMeshHealth != null -> "Hub ${lastMeshHealth!!.hubId} TLS-pinned & Ed25519 verified (LAN peer)."
                isPaired -> "Paired endpoint ready — tap Check Health, Test Offload, or Sync Vault."
                else -> "Pair a desktop node via Models -> Scan Pair QR to enable live Big-Brain routes."
            }

            Card(
                colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
                border = BorderStroke(1.dp, SelfwareColors.Hairline),
                shape = RoundedCornerShape(SelfwareMetrics.CardRadius),
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("control_mesh_hub_card")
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
                            "BIG-BRAIN MESH HUB",
                            style = SelfwareTypography.SectionLabel,
                            color = SelfwareColors.TextMuted
                        )
                        Spacer(Modifier.weight(1f))
                        Box(modifier = Modifier.testTag("control_mesh_health_badge")) {
                            HonestStatusBadge(meshHealthBadgeLabel, meshHealthBadgeLevel)
                        }
                    }

                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Column(
                            modifier = Modifier
                                .weight(1f)
                                .padding(end = 10.dp),
                            verticalArrangement = Arrangement.spacedBy(2.dp)
                        ) {
                            Text(
                                text = "Sovereign Tailnet Opt-In",
                                style = MaterialTheme.typography.titleSmall,
                                color = SelfwareColors.TextPrimary
                            )
                            Text(
                                text = if (localTailnetOptIn) {
                                    "Permits 100.64.0.0/10 & *.ts.net over pinned TLS (IMDS & WAN remain hard-blocked)."
                                } else {
                                    "Strict LAN Only (RFC-1918 + loopback, Lean 4 LM1 default; Tailscale blocked)."
                                },
                                style = MaterialTheme.typography.bodySmall,
                                color = SelfwareColors.TextSecondary
                            )
                        }
                        Switch(
                            checked = localTailnetOptIn,
                            onCheckedChange = { enabled ->
                                SelfwareHaptics.selection(view)
                                localTailnetOptIn = enabled
                                onSovereignTailnetOptInChanged?.invoke(enabled)
                            },
                            colors = SwitchDefaults.colors(
                                checkedThumbColor = SelfwareColors.OledCanvas,
                                checkedTrackColor = SelfwareColors.PhiAmber
                            ),
                            modifier = Modifier
                                .m3TouchTarget()
                                .testTag("control_tailnet_opt_in_toggle")
                        )
                    }

                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        OutlinedButton(
                            onClick = {
                                SelfwareHaptics.tap(view)
                                scope.launch {
                                    isCheckingMeshHealth = true
                                    try {
                                        if (airGapHardLock) {
                                            lastMeshHealth = null
                                            lastMeshHealthError = "Air-Gap Hard Lock active — /api/mesh/health blocked."
                                        } else if (tailnetEndpointBlocked) {
                                            lastMeshHealth = null
                                            lastMeshHealthError = "Tailscale overlay blocked in Strict LAN mode — enable Sovereign Tailnet opt-in."
                                        } else if (onCheckDesktopHealth != null) {
                                            val res = onCheckDesktopHealth.invoke()
                                            res.onSuccess { env ->
                                                lastMeshHealth = env
                                                lastMeshHealthError = null
                                            }.onFailure { err ->
                                                lastMeshHealth = null
                                                lastMeshHealthError = err.message ?: "Health check failed"
                                            }
                                        } else {
                                            lastMeshHealth = null
                                            lastMeshHealthError = "No live DeviceMeshHub session paired."
                                        }
                                    } finally {
                                        isCheckingMeshHealth = false
                                    }
                                }
                            },
                            enabled = !previewMode && !isCheckingMeshHealth,
                            modifier = Modifier
                                .weight(1f)
                                .m3TouchTarget()
                                .testTag("control_mesh_health_btn")
                        ) {
                            Text(
                                text = if (isCheckingMeshHealth) "Checking…" else "Health",
                                style = MaterialTheme.typography.labelMedium,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis
                            )
                        }

                        OutlinedButton(
                            onClick = {
                                SelfwareHaptics.tap(view)
                                scope.launch {
                                    isRunningOffload = true
                                    try {
                                        val prompt = "Return concise readiness status for sovereign coding offload."
                                        lastOffloadOutcome = when {
                                            airGapHardLock -> MeshOffloadOutcome(
                                                servedByDesktop = false,
                                                fallbackToLocalFg270m = false,
                                                fallbackReason = MeshOffloadFallbackReason.AIR_GAP_HARD_LOCKED,
                                                fallbackDetail = "Air-Gap Hard Lock active.",
                                                localFg270mOutput = null
                                            )
                                            tailnetEndpointBlocked -> MeshOffloadOutcome(
                                                servedByDesktop = false,
                                                fallbackToLocalFg270m = false,
                                                fallbackReason = MeshOffloadFallbackReason.UNPAIRED_SESSION,
                                                fallbackDetail = "Tailscale overlay blocked in Strict LAN mode.",
                                                localFg270mOutput = null
                                            )
                                            onRunDesktopOffloadTest != null -> onRunDesktopOffloadTest.invoke(prompt)
                                            else -> MeshOffloadOutcome(
                                                servedByDesktop = false,
                                                fallbackToLocalFg270m = false,
                                                fallbackReason = MeshOffloadFallbackReason.UNPAIRED_SESSION,
                                                fallbackDetail = "No verified desktop hub paired.",
                                                localFg270mOutput = null
                                            )
                                        }
                                    } finally {
                                        isRunningOffload = false
                                    }
                                }
                            },
                            enabled = !previewMode && !isRunningOffload,
                            modifier = Modifier
                                .weight(1f)
                                .m3TouchTarget()
                                .testTag("control_mesh_offload_btn")
                        ) {
                            Text(
                                text = if (isRunningOffload) "Running…" else "Offload",
                                style = MaterialTheme.typography.labelMedium,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis
                            )
                        }

                        OutlinedButton(
                            onClick = {
                                SelfwareHaptics.tap(view)
                                scope.launch {
                                    isSyncingVault = true
                                    try {
                                        if (airGapHardLock) {
                                            lastVaultSyncAck = null
                                            lastVaultSyncError = "Air-Gap Hard Lock active — /api/mesh/vault/sync blocked."
                                        } else if (tailnetEndpointBlocked) {
                                            lastVaultSyncAck = null
                                            lastVaultSyncError = "Tailscale overlay blocked in Strict LAN mode — enable Sovereign Tailnet opt-in."
                                        } else if (onSyncEncryptedVaultDelta != null) {
                                            val res = onSyncEncryptedVaultDelta.invoke()
                                            res.onSuccess { ack ->
                                                lastVaultSyncAck = ack
                                                lastVaultSyncError = null
                                            }.onFailure { err ->
                                                lastVaultSyncAck = null
                                                lastVaultSyncError = err.message ?: "Vault sync failed"
                                            }
                                        } else {
                                            lastVaultSyncAck = null
                                            lastVaultSyncError = "No live DeviceMeshHub session paired."
                                        }
                                    } finally {
                                        isSyncingVault = false
                                    }
                                }
                            },
                            enabled = !previewMode && !isSyncingVault,
                            modifier = Modifier
                                .weight(1f)
                                .m3TouchTarget()
                                .testTag("control_mesh_vault_sync_btn")
                        ) {
                            Text(
                                text = if (isSyncingVault) "Syncing…" else "Sync Vault",
                                style = MaterialTheme.typography.labelMedium,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis
                            )
                        }
                    }

                    if (!pairedEndpoint.isNullOrBlank() && onUnpairDesktopMesh != null) {
                        OutlinedButton(
                            onClick = {
                                SelfwareHaptics.tap(view)
                                resetLocalMeshHubUiState()
                                onUnpairDesktopMesh.invoke()
                            },
                            enabled = !previewMode,
                            colors = ButtonDefaults.outlinedButtonColors(
                                contentColor = SelfwareColors.StateGuardrail
                            ),
                            border = BorderStroke(1.dp, SelfwareColors.StateGuardrail.copy(alpha = 0.7f)),
                            modifier = Modifier
                                .fillMaxWidth()
                                .m3TouchTarget()
                                .testTag("control_mesh_unpair_btn")
                        ) {
                            Text(
                                text = "Unpair Desktop Mesh Session",
                                style = MaterialTheme.typography.labelMedium
                            )
                        }
                    }

                    Text(
                        text = meshHubStatusText,
                        style = SelfwareTypography.MonoCode,
                        color = if (lastMeshHealth != null || lastVaultSyncAck != null || lastOffloadOutcome?.servedByDesktop == true) {
                            SelfwareColors.StateVerified
                        } else {
                            SelfwareColors.TextSecondary
                        },
                        modifier = Modifier.testTag("control_mesh_action_status")
                    )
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

            // 3A. Live Remote Permission Gates (Strictly Nonce-Bound + Hardware-Attested)
            FlowRow(
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("control_live_approvals_section"),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text(
                    if (previewMode) "PERMISSION GATES (PREVIEW)" else "LIVE REMOTE PERMISSION GATES",
                    style = SelfwareTypography.SectionLabel,
                    color = if (displayedApprovals.isNotEmpty()) SelfwareColors.StateApproval else SelfwareColors.TextMuted
                )
                Spacer(Modifier.weight(1f))
                HonestStatusBadge(
                    label = if (previewMode) "${displayedApprovals.size} PREVIEW" else "${displayedLiveApprovals.size} LIVE PENDING",
                    level = if (displayedApprovals.isEmpty()) HonestStatusLevel.INFO else HonestStatusLevel.PARTIAL
                )
            }

            val primaryApprovalCards = if (previewMode) displayedApprovals else displayedLiveApprovals
            if (primaryApprovalCards.isEmpty()) {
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
                primaryApprovalCards.forEach { approval ->
                    val lifecycle = liveLifecycleStates[approval.approvalId] ?: LiveApprovalLifecycleState.PENDING
                    Card(
                        colors = CardDefaults.cardColors(containerColor = SelfwareColors.PanelAlt),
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
                                Text(approval.riskLabel, style = SelfwareTypography.MonoCode, color = SelfwareColors.TextMuted)
                                if (approval.isLocalPreview || previewMode) {
                                    HonestStatusBadge("PREVIEW", HonestStatusLevel.INFO)
                                } else {
                                    HonestStatusBadge(
                                        label = lifecycle.name,
                                        level = if (lifecycle == LiveApprovalLifecycleState.SUBMITTING) HonestStatusLevel.INFO else HonestStatusLevel.PARTIAL
                                    )
                                }
                            }
                            Text(
                                approval.summary,
                                style = MaterialTheme.typography.bodyLarge,
                                fontWeight = FontWeight.Medium,
                                color = SelfwareColors.TextPrimary
                            )
                            Text(
                                if (approval.isLocalPreview || previewMode) {
                                    "Tap to inspect preview unified diff (sandbox only)"
                                } else {
                                    "nonce:${approval.effectiveNonce.take(12)}… · sha256:${approval.payloadSha256.take(12)}… · Tap for hardware-signed gate"
                                },
                                style = SelfwareTypography.MonoCode,
                                color = SelfwareColors.PhiAmber
                            )
                        }
                    }
                }
            }

            // 3B. Strictly Segregated Local Preview Sandbox (NEVER Mutates Live Remote Approvals)
            if (showLocalPreviewSandbox && !previewMode) {
                Card(
                    colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
                    border = BorderStroke(1.dp, SelfwareColors.Hairline),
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
                                color = SelfwareColors.TextMuted
                            )
                            HonestStatusBadge("[PREVIEW SANDBOX]", HonestStatusLevel.INFO)
                        }
                        previewSandboxBanner?.let { sandboxNote ->
                            Text(
                                text = sandboxNote,
                                style = SelfwareTypography.MonoCode,
                                color = SelfwareColors.StateRunning
                            )
                        }
                        Card(
                            colors = CardDefaults.cardColors(containerColor = SelfwareColors.PanelAlt),
                            border = BorderStroke(1.dp, SelfwareColors.StateRunning.copy(alpha = 0.45f)),
                            shape = RoundedCornerShape(SelfwareMetrics.CardRadius),
                            modifier = Modifier
                                .fillMaxWidth()
                                .m3TouchTarget()
                                .testTag("control_approval_card_${PreviewApprovalCard.approvalId}")
                                .clickable {
                                    SelfwareHaptics.selection(view)
                                    activeSheetApproval = PreviewApprovalCard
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
                                    Text(PreviewApprovalCard.toolName, style = SelfwareTypography.MonoBadge, color = SelfwareColors.StateRunning)
                                    Text(PreviewApprovalCard.riskLabel, style = SelfwareTypography.MonoCode, color = SelfwareColors.TextMuted)
                                    HonestStatusBadge("[PREVIEW SANDBOX]", HonestStatusLevel.INFO)
                                }
                                Text(
                                    PreviewApprovalCard.summary,
                                    style = MaterialTheme.typography.bodyLarge,
                                    fontWeight = FontWeight.Medium,
                                    color = SelfwareColors.TextPrimary
                                )
                                Text(
                                    "Tap to inspect local preview diff (sandbox only — never mutates remote server)",
                                    style = SelfwareTypography.MonoCode,
                                    color = SelfwareColors.TextSecondary
                                )
                            }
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
                            selectedRoleName = role.name
                        },
                        label = { Text(role.label, style = SelfwareTypography.MonoBadge) },
                        colors = FilterChipDefaults.filterChipColors(
                            containerColor = SelfwareColors.PanelAlt,
                            labelColor = SelfwareColors.TextPrimary,
                            selectedContainerColor = SelfwareColors.PhiAmber,
                            selectedLabelColor = SelfwareColors.OledCanvas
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

            // 5. Collapsible PDVR Trace Cards (Defaults strictly to empty / UNMEASURED in production)
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text("PDVR TRACE", style = SelfwareTypography.SectionLabel, color = SelfwareColors.TextMuted)
                Spacer(Modifier.weight(1f))
                HonestStatusBadge(
                    label = when {
                        previewMode -> "PREVIEW · DEMO"
                        filteredCards.isEmpty() -> "UNMEASURED"
                        else -> "${filteredCards.size} LIVE"
                    },
                    level = when {
                        previewMode -> HonestStatusLevel.INFO
                        filteredCards.isEmpty() -> HonestStatusLevel.PARTIAL
                        else -> HonestStatusLevel.INFO
                    }
                )
            }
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
                        text = "UNMEASURED · No live PDVR trace steps recorded in this session.",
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

            // 6. Frost Recovery Checkpoint Timeline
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
            BackHandler(enabled = !isSubmittingDecision) {
                activeSheetApproval = null
            }
            val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = false)
            var showModifyInput by remember(approval.approvalId) { mutableStateOf(false) }
            var modifyNote by remember(approval.approvalId) { mutableStateOf("") }
            var sheetError by remember(approval.approvalId) { mutableStateOf<String?>(null) }
            val isPreviewCard = previewMode || approval.isFixtureOrPreview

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
                            HonestStatusBadge("[PREVIEW SANDBOX]", HonestStatusLevel.INFO)
                        } else {
                            HonestStatusBadge(
                                if (isSubmittingDecision) "SUBMITTING" else "HARDWARE BIOMETRIC REQUIRED",
                                if (isSubmittingDecision) HonestStatusLevel.INFO else HonestStatusLevel.PARTIAL
                            )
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
                        text = if (isPreviewCard) {
                            "UNIFIED DIFF · [PREVIEW SANDBOX] · NO REMOTE MUTATION"
                        } else {
                            "UNIFIED DIFF · sha256 ${approval.payloadSha256.take(16)}… · nonce ${approval.effectiveNonce.take(12)}…"
                        },
                        style = SelfwareTypography.MonoCode,
                        color = SelfwareColors.TextMuted,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )

                    Box(
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(max = 128.dp)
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

                    (sheetError ?: if (!isPreviewCard) blockedBanner else null)?.let { errText ->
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
                        // Safe-default hierarchy: Reject is the primary prominent button; Approve is a
                        // secondary outlined action so the UI never biases users toward approving mutations.
                        Button(
                            enabled = !isSubmittingDecision,
                            onClick = {
                                isSubmittingDecision = true
                                sheetError = null
                                scope.launch {
                                    val committed = executeApprovalActionSuspend(approval, "deny")
                                    isSubmittingDecision = false
                                    bumpUi()
                                    if (committed) {
                                        SelfwareHaptics.milestoneGuardrail(view)
                                        activeSheetApproval = null
                                    } else {
                                        SelfwareHaptics.milestoneGuardrail(view)
                                        sheetError = blockedBanner ?: coordinator.displayedErrorNote
                                    }
                                }
                            },
                            colors = ButtonDefaults.buttonColors(
                                containerColor = SelfwareColors.StateGuardrail,
                                contentColor = SelfwareColors.OledCanvas
                            ),
                            contentPadding = PaddingValues(horizontal = 8.dp, vertical = 8.dp),
                            modifier = Modifier
                                .weight(1f)
                                .m3TouchTarget()
                                .testTag("approval_sheet_reject")
                        ) {
                            Text(
                                "Reject",
                                style = MaterialTheme.typography.labelLarge,
                                maxLines = 1,
                                softWrap = false
                            )
                        }

                        OutlinedButton(
                            enabled = !isSubmittingDecision,
                            onClick = {
                                if (showModifyInput) {
                                    isSubmittingDecision = true
                                    sheetError = null
                                    scope.launch {
                                        val committed = executeApprovalActionSuspend(approval, "modify", modifyNote)
                                        isSubmittingDecision = false
                                        bumpUi()
                                        if (committed) {
                                            SelfwareHaptics.milestoneApproval(view)
                                            activeSheetApproval = null
                                        } else {
                                            SelfwareHaptics.milestoneGuardrail(view)
                                            sheetError = blockedBanner ?: coordinator.displayedErrorNote
                                        }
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

                        OutlinedButton(
                            enabled = !isSubmittingDecision,
                            onClick = {
                                isSubmittingDecision = true
                                sheetError = null
                                scope.launch {
                                    val committed = executeApprovalActionSuspend(approval, "once")
                                    isSubmittingDecision = false
                                    bumpUi()
                                    if (committed) {
                                        SelfwareHaptics.milestoneVerified(view)
                                        activeSheetApproval = null
                                    } else {
                                        SelfwareHaptics.milestoneGuardrail(view)
                                        sheetError = blockedBanner ?: coordinator.displayedErrorNote
                                    }
                                }
                            },
                            border = BorderStroke(1.dp, SelfwareColors.StateVerified),
                            contentPadding = PaddingValues(horizontal = 8.dp, vertical = 8.dp),
                            modifier = Modifier
                                .weight(1f)
                                .m3TouchTarget()
                                .testTag("approval_sheet_approve")
                        ) {
                            Text(
                                if (isPreviewCard && !previewMode) "Simulate" else "Approve",
                                color = SelfwareColors.StateVerified,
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
        Text(phase, style = SelfwareTypography.SectionLabel, color = SelfwareColors.TextMuted)
        Text(body, style = MaterialTheme.typography.bodyLarge, color = SelfwareColors.TextSecondary)
    }
}
