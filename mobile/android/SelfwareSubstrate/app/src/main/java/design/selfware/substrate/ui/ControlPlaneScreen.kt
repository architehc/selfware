package design.selfware.substrate.ui

import android.content.Context
import android.content.SharedPreferences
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
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.systemBars
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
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
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import design.selfware.substrate.bridge.AirGapNetworkController
import design.selfware.substrate.bridge.AirGapTransferPolicyController
import design.selfware.substrate.bridge.DeviceConditionBridge
import design.selfware.substrate.bridge.HardwareApprovalAssertion
import design.selfware.substrate.bridge.LanTlsServerPin
import design.selfware.substrate.bridge.MeshCoreBridge
import design.selfware.substrate.bridge.MeshProtocolVerificationException
import design.selfware.substrate.bridge.MeshRemoteApprovalCard
import design.selfware.substrate.bridge.NetworkSocketOutcome
import design.selfware.substrate.bridge.SelfwareCoreJni
import design.selfware.substrate.bridge.SelfwareJsonParser
import design.selfware.substrate.bridge.SelfwareSubstrateClient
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
import java.nio.charset.StandardCharsets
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
    val biometricChallengeNonce: String = serverNonce,
    val createdAtMs: Long = 0L,
    val expiresAtMs: Long = System.currentTimeMillis() + DEFAULT_APPROVAL_TTL_MS,
    val isLocalPreview: Boolean = false
) {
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
        expiresAtMs = expiresAtMs
    )

    companion object {
        const val DEFAULT_APPROVAL_TTL_MS: Long = 300_000L

        fun fromRemoteCard(card: MeshRemoteApprovalCard): MobilePendingApproval = MobilePendingApproval(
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

/** Explicit live remote approval lifecycle (`P0 #3`). */
enum class LiveApprovalLifecycleState {
    PENDING,
    SUBMITTING,
    APPROVED,
    DENIED,
    ALREADY_DECIDED,
    EXPIRED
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

const val MAX_BLOCKED_APPROVE_CTA_ALPHA: Float = 0.38f

/**
 * Honest presentation & fail-closed enablement state for the `Approve` (`Approve Once`) CTA (`P0-1`, `AGENTS.md` Rule 3).
 * Guarantees `enabled == false` with a desaturated neutral surface container (`alpha <= 0.38f`, NEVER solid bright green)
 * and displays `"Blocked (Air-Gap)"` or `"Signing Blocked"` whenever release is blocked.
 */
data class ApprovalReleaseCtaState(
    val enabled: Boolean,
    val label: String,
    val containerColor: Color,
    val contentColor: Color,
    val disabledContainerColor: Color,
    val disabledContentColor: Color,
    val blockedReason: String? = null
) {
    val effectiveContainerColor: Color
        get() = if (enabled) containerColor else disabledContainerColor

    val effectiveContentColor: Color
        get() = if (enabled) contentColor else disabledContentColor
}

fun resolveApprovalReleaseCtaState(
    approval: MobilePendingApproval,
    airGapHardLock: Boolean,
    policyHardLocked: Boolean = false,
    isPreviewSandbox: Boolean = false,
    pairedEndpoint: String? = null,
    hasVerifiedQrPinnedDesktopAck: Boolean = false,
    keyProvenance: StrongBoxKeystoreManager.KeyProvenance? = null,
    signingBlocked: Boolean = false,
    isSubmitting: Boolean = false,
    nowUnixMs: Long = System.currentTimeMillis()
): ApprovalReleaseCtaState {
    val mutedDisabledContainer = SelfwareColors.SurfaceElevated.copy(alpha = MAX_BLOCKED_APPROVE_CTA_ALPHA)
    val mutedDisabledContent = SelfwareColors.OledTextMuted
    val isPreviewCard = isPreviewSandbox || approval.isLocalPreview

    if (isPreviewCard) {
        val previewLabel = when {
            isSubmitting -> "Simulating…"
            !isPreviewSandbox -> "Simulate"
            else -> "Simulate Demo"
        }
        return ApprovalReleaseCtaState(
            enabled = !isSubmitting,
            label = previewLabel,
            containerColor = SelfwareColors.StateRunning,
            contentColor = SelfwareColors.OledCanvas,
            disabledContainerColor = mutedDisabledContainer,
            disabledContentColor = mutedDisabledContent,
            blockedReason = null
        )
    }

    if (airGapHardLock || policyHardLocked) {
        return ApprovalReleaseCtaState(
            enabled = false,
            label = "Blocked (Air-Gap)",
            containerColor = mutedDisabledContainer,
            contentColor = mutedDisabledContent,
            disabledContainerColor = mutedDisabledContainer,
            disabledContentColor = mutedDisabledContent,
            blockedReason = "BLOCKED: Air-Gap Hard Lock active — remote approval release disabled (0 B egress)."
        )
    }

    val validLanEndpoint = !pairedEndpoint.isNullOrBlank() && isSovereignLanEndpoint(pairedEndpoint)
    if (!validLanEndpoint || !hasVerifiedQrPinnedDesktopAck) {
        return ApprovalReleaseCtaState(
            enabled = false,
            label = "Signing Blocked",
            containerColor = mutedDisabledContainer,
            contentColor = mutedDisabledContent,
            disabledContainerColor = mutedDisabledContainer,
            disabledContentColor = mutedDisabledContent,
            blockedReason = "BLOCKED: Missing verified QR-pinned desktop ack — pair a desktop LAN node first."
        )
    }

    if (keyProvenance != null && !keyProvenance.isHardwareBacked) {
        return ApprovalReleaseCtaState(
            enabled = false,
            label = "Signing Blocked",
            containerColor = mutedDisabledContainer,
            contentColor = mutedDisabledContent,
            disabledContainerColor = mutedDisabledContainer,
            disabledContentColor = mutedDisabledContent,
            blockedReason = "BLOCKED: Untrusted non-hardware key provenance (${keyProvenance.name}) cannot sign approvals."
        )
    }

    if (signingBlocked ||
        approval.isExpired(nowUnixMs) ||
        !approval.hasValidNonce() ||
        !approval.matchesCanonicalPayloadSha256()
    ) {
        val detail = when {
            approval.isExpired(nowUnixMs) -> "approval card expired"
            !approval.hasValidNonce() -> "server nonce missing or < 16 chars"
            !approval.matchesCanonicalPayloadSha256() -> "payload SHA-256 mismatch against diff"
            else -> "hardware biometric signer unavailable or blocked"
        }
        return ApprovalReleaseCtaState(
            enabled = false,
            label = "Signing Blocked",
            containerColor = mutedDisabledContainer,
            contentColor = mutedDisabledContent,
            disabledContainerColor = mutedDisabledContainer,
            disabledContentColor = mutedDisabledContent,
            blockedReason = "BLOCKED: Signing blocked ($detail)."
        )
    }

    if (isSubmitting) {
        return ApprovalReleaseCtaState(
            enabled = false,
            label = "Signing…",
            containerColor = mutedDisabledContainer,
            contentColor = mutedDisabledContent,
            disabledContainerColor = mutedDisabledContainer,
            disabledContentColor = mutedDisabledContent,
            blockedReason = null
        )
    }

    return ApprovalReleaseCtaState(
        enabled = true,
        label = "Approve Once",
        containerColor = SelfwareColors.StateVerified,
        contentColor = SelfwareColors.OledCanvas,
        disabledContainerColor = mutedDisabledContainer,
        disabledContentColor = mutedDisabledContent,
        blockedReason = null
    )
}

const val PAIRED_DESKTOP_NODES_PREFS_NAME: String = "selfware_paired_desktop_nodes_prefs"
const val PAIRED_DESKTOP_NODES_KEY_RECENT_JSON: String = "recent_paired_desktop_nodes_v1"
const val PAIRED_DESKTOP_NODES_KEY_ACTIVE_ENDPOINT: String = "active_paired_desktop_endpoint_v1"
const val MAX_RECENT_PAIRED_DESKTOP_NODES: Int = 6

private val FORBIDDEN_PAIRED_NODE_SECRET_MARKERS = listOf(
    "selfware://",
    "sec=",
    "secret=",
    "token=",
    "totp=",
    "password=",
    "passwd=",
    "session_key",
    "sessionkey",
    "bearer ",
    "authorization"
)

/**
 * Non-secret summary of a recently paired sovereign LAN desktop node (`P1-2`).
 * Persisted in `SharedPreferences` strictly WITHOUT pairing secrets, TOTP codes,
 * session keys, bearer tokens, or query parameters.
 */
data class PairedDesktopNodeSummary(
    val nodeId: String,
    val displayName: String,
    val endpoint: String,
    val desktopFingerprintPrefix: String = "",
    val lastSelectedAtUnixMs: Long = 0L
) {
    companion object {
        fun fromEndpoint(
            endpoint: String,
            displayName: String? = null,
            nodeId: String? = null,
            desktopFingerprintPrefix: String = "",
            lastSelectedAtUnixMs: Long = System.currentTimeMillis()
        ): PairedDesktopNodeSummary? {
            val cleanEndpoint = sanitizePairedDesktopEndpointOrNull(endpoint) ?: return null
            val hostLabel = cleanEndpoint
                .removePrefix("https://")
                .removePrefix("http://")
            val resolvedName = displayName?.trim()?.takeIf { it.isNotEmpty() } ?: "Desktop $hostLabel"
            val resolvedId = nodeId?.trim()?.takeIf { it.isNotEmpty() }
                ?: "node_${hostLabel.lowercase(Locale.US).replace(Regex("[^a-z0-9]+"), "_").trim('_')}"
            return sanitizePairedDesktopNodeSummaryOrNull(
                PairedDesktopNodeSummary(
                    nodeId = resolvedId,
                    displayName = resolvedName,
                    endpoint = cleanEndpoint,
                    desktopFingerprintPrefix = desktopFingerprintPrefix,
                    lastSelectedAtUnixMs = lastSelectedAtUnixMs
                )
            )
        }
    }
}

private fun containsForbiddenPairedNodeSecret(raw: String): Boolean {
    val lower = raw.lowercase(Locale.US)
    if (FORBIDDEN_PAIRED_NODE_SECRET_MARKERS.any { lower.contains(it) }) {
        return true
    }
    // Reject 64+ contiguous hex characters in display/id metadata to prevent accidental raw key/secret persistence.
    return Regex("[0-9a-fA-F]{64,}").containsMatchIn(raw)
}

fun sanitizePairedDesktopEndpointOrNull(rawEndpoint: String?): String? {
    val trimmed = rawEndpoint?.trim()?.trimEnd('/') ?: return null
    if (trimmed.isEmpty()) return null
    if (trimmed.any { it.isWhitespace() || it.code < 0x20 }) return null
    if (trimmed.contains('?') || trimmed.contains('#') || trimmed.contains('@')) return null
    if (containsForbiddenPairedNodeSecret(trimmed)) return null

    val parsed = runCatching { URL(trimmed) }.getOrNull() ?: return null
    val protocol = parsed.protocol?.lowercase(Locale.US) ?: return null
    if (protocol != "https") return null
    if (!parsed.userInfo.isNullOrEmpty() || !parsed.query.isNullOrEmpty() || !parsed.ref.isNullOrEmpty()) {
        return null
    }
    val rawPath = parsed.path.orEmpty()
    if (rawPath.isNotEmpty() && rawPath != "/") {
        return null
    }
    val host = parsed.host?.trim()?.takeIf { it.isNotEmpty() } ?: return null
    val formattedHost = if (host.contains(':') && !host.startsWith("[")) "[$host]" else host
    val portPart = if (parsed.port > 0) ":${parsed.port}" else ""
    val canonicalOrigin = "$protocol://$formattedHost$portPart"
    return if (isSovereignLanEndpoint(canonicalOrigin)) canonicalOrigin else null
}

fun sanitizePairedDesktopNodeSummaryOrNull(node: PairedDesktopNodeSummary): PairedDesktopNodeSummary? {
    val cleanEndpoint = sanitizePairedDesktopEndpointOrNull(node.endpoint) ?: return null
    if (containsForbiddenPairedNodeSecret(node.displayName) || containsForbiddenPairedNodeSecret(node.nodeId)) {
        return null
    }
    val hostLabel = cleanEndpoint.removePrefix("https://").removePrefix("http://")
    val cleanId = node.nodeId.trim()
        .replace(Regex("[^A-Za-z0-9._-]"), "_")
        .trim('_')
        .take(48)
        .ifEmpty {
            "node_${hostLabel.lowercase(Locale.US).replace(Regex("[^a-z0-9]+"), "_").trim('_').take(40)}"
        }
    val cleanDisplayName = node.displayName.trim()
        .filter { it.code >= 0x20 }
        .take(48)
        .ifEmpty { "Desktop $hostLabel" }
    val cleanFpPrefix = node.desktopFingerprintPrefix.trim()
        .lowercase(Locale.US)
        .filter { it in '0'..'9' || it in 'a'..'f' }
        .take(16)
    return PairedDesktopNodeSummary(
        nodeId = cleanId,
        displayName = cleanDisplayName,
        endpoint = cleanEndpoint,
        desktopFingerprintPrefix = cleanFpPrefix,
        lastSelectedAtUnixMs = node.lastSelectedAtUnixMs.coerceAtLeast(0L)
    )
}

fun upsertRecentPairedDesktopNode(
    existing: List<PairedDesktopNodeSummary>,
    candidate: PairedDesktopNodeSummary,
    maxNodes: Int = MAX_RECENT_PAIRED_DESKTOP_NODES
): List<PairedDesktopNodeSummary> {
    val sanitizedCandidate = sanitizePairedDesktopNodeSummaryOrNull(candidate)
        ?: throw SecurityException("Rejected PairedDesktopNodeSummary with non-LAN endpoint or secret metadata.")
    val cap = maxNodes.coerceIn(1, 16)
    val sanitizedExisting = existing.mapNotNull(::sanitizePairedDesktopNodeSummaryOrNull)
    val priorMatch = sanitizedExisting.firstOrNull {
        it.endpoint.equals(sanitizedCandidate.endpoint, ignoreCase = true) ||
            it.nodeId.equals(sanitizedCandidate.nodeId, ignoreCase = true)
    }
    val mergedCandidate = sanitizedCandidate.copy(
        desktopFingerprintPrefix = sanitizedCandidate.desktopFingerprintPrefix.ifEmpty {
            priorMatch?.desktopFingerprintPrefix.orEmpty()
        },
        displayName = if (sanitizedCandidate.displayName.startsWith("Desktop ") &&
            priorMatch != null &&
            !priorMatch.displayName.startsWith("Desktop ")
        ) {
            priorMatch.displayName
        } else {
            sanitizedCandidate.displayName
        }
    )
    val remaining = sanitizedExisting.filterNot {
        it.endpoint.equals(mergedCandidate.endpoint, ignoreCase = true) ||
            it.nodeId.equals(mergedCandidate.nodeId, ignoreCase = true)
    }
    return (listOf(mergedCandidate) + remaining).take(cap)
}

fun serializePairedDesktopNodesJson(nodes: List<PairedDesktopNodeSummary>): String {
    val arr = JSONArray()
    nodes.mapNotNull(::sanitizePairedDesktopNodeSummaryOrNull)
        .distinctBy { it.endpoint.lowercase(Locale.US) }
        .take(MAX_RECENT_PAIRED_DESKTOP_NODES)
        .forEach { item ->
            arr.put(
                JSONObject().apply {
                    put("node_id", item.nodeId)
                    put("display_name", item.displayName)
                    put("endpoint", item.endpoint)
                    put("desktop_fingerprint_prefix", item.desktopFingerprintPrefix)
                    put("last_selected_at_unix_ms", item.lastSelectedAtUnixMs)
                }
            )
        }
    return arr.toString()
}

fun parsePairedDesktopNodesJson(rawJson: String?): List<PairedDesktopNodeSummary> {
    val trimmed = rawJson?.trim().orEmpty()
    if (trimmed.isEmpty()) return emptyList()
    val arr = runCatching { JSONArray(trimmed) }.getOrNull() ?: return emptyList()
    val results = mutableListOf<PairedDesktopNodeSummary>()
    for (i in 0 until arr.length()) {
        val obj = arr.optJSONObject(i) ?: continue
        // Refuse any tampered JSON object containing secret-bearing keys
        val hasSecretKey = obj.keys().asSequence().any { key ->
            val k = key.lowercase(Locale.US)
            k.contains("secret") || k.contains("token") || k.contains("totp") || k.contains("session_key") || k == "sec"
        }
        if (hasSecretKey) continue
        val candidate = PairedDesktopNodeSummary(
            nodeId = obj.optString("node_id", ""),
            displayName = obj.optString("display_name", ""),
            endpoint = obj.optString("endpoint", ""),
            desktopFingerprintPrefix = obj.optString("desktop_fingerprint_prefix", ""),
            lastSelectedAtUnixMs = obj.optLong("last_selected_at_unix_ms", 0L)
        )
        sanitizePairedDesktopNodeSummaryOrNull(candidate)?.let { clean ->
            if (results.none { it.endpoint.equals(clean.endpoint, ignoreCase = true) }) {
                results.add(clean)
            }
        }
    }
    return results.take(MAX_RECENT_PAIRED_DESKTOP_NODES)
}

fun loadRecentPairedDesktopNodes(prefs: SharedPreferences): List<PairedDesktopNodeSummary> =
    parsePairedDesktopNodesJson(prefs.getString(PAIRED_DESKTOP_NODES_KEY_RECENT_JSON, null))

fun loadActivePairedDesktopEndpoint(prefs: SharedPreferences): String? =
    sanitizePairedDesktopEndpointOrNull(prefs.getString(PAIRED_DESKTOP_NODES_KEY_ACTIVE_ENDPOINT, null))

fun persistRecentPairedDesktopNodes(
    prefs: SharedPreferences,
    nodes: List<PairedDesktopNodeSummary>,
    activeEndpoint: String? = null
) {
    val serialized = serializePairedDesktopNodesJson(nodes)
    val cleanActive = sanitizePairedDesktopEndpointOrNull(activeEndpoint)
    prefs.edit().apply {
        putString(PAIRED_DESKTOP_NODES_KEY_RECENT_JSON, serialized)
        if (cleanActive != null) {
            putString(PAIRED_DESKTOP_NODES_KEY_ACTIVE_ENDPOINT, cleanActive)
        } else {
            remove(PAIRED_DESKTOP_NODES_KEY_ACTIVE_ENDPOINT)
        }
    }.apply()
}

fun clearActivePairedDesktopEndpointInPrefs(prefs: SharedPreferences) {
    prefs.edit().remove(PAIRED_DESKTOP_NODES_KEY_ACTIVE_ENDPOINT).apply()
}

fun recordPairedDesktopNodeInPrefs(
    prefs: SharedPreferences,
    candidate: PairedDesktopNodeSummary,
    desktopAckVerified: Boolean = true
): List<PairedDesktopNodeSummary> {
    val existing = loadRecentPairedDesktopNodes(prefs)
    if (!desktopAckVerified) {
        clearActivePairedDesktopEndpointInPrefs(prefs)
        return existing
    }
    val updated = upsertRecentPairedDesktopNode(existing, candidate)
    persistRecentPairedDesktopNodes(
        prefs = prefs,
        nodes = updated,
        activeEndpoint = updated.firstOrNull()?.endpoint
    )
    return updated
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
 * Authenticated, zero-redirect, resolved-IP + TLS-pinned LAN control-plane HTTPS client (`P0 #4`, `P1 #5`, `P1 #6`).
 */
class SovereignLanControlClient(
    private val policyController: AirGapTransferPolicyController = AirGapTransferPolicyController.global,
    private val dnsResolver: (String) -> Array<InetAddress> = SovereignLanChannelValidator.defaultDnsResolver,
    private val connectionFactory: (URL) -> HttpURLConnection = { url -> url.openConnection() as HttpURLConnection },
    private val lanTlsPin: LanTlsServerPin? = null,
    private val networkController: AirGapNetworkController = AirGapNetworkController.shared,
    private val onRecordNetworkOutcome: ((NetworkSocketOutcome) -> Unit)? = null
) {
    fun executeAuthenticatedLanRequest(
        endpointUrl: String,
        method: String,
        requestNonce: String,
        sessionKey: ByteArray,
        requestBodyUtf8: String? = null,
        lanTlsPin: LanTlsServerPin? = this.lanTlsPin,
        purposeOverride: String? = null,
        includeDecideResponseInOutcome: Boolean = false,
        expectedApprovalId: String? = null,
        expectedDecision: String? = null,
        expectedPayloadSha256: String? = null,
        expectedApprovalExpiresAtMs: Long? = null,
        failClosedOnOutcomeRejection: Boolean = false
    ): VerifiedLanHttpResponse = SovereignLanChannelValidator.executeAuthenticatedLanRequest(
        endpointUrl = endpointUrl,
        method = method,
        requestNonce = requestNonce,
        sessionKey = sessionKey,
        requestBodyUtf8 = requestBodyUtf8,
        policyController = policyController,
        dnsResolver = dnsResolver,
        connectionFactory = connectionFactory,
        lanTlsPin = lanTlsPin,
        purposeOverride = purposeOverride,
        includeDecideResponseInOutcome = includeDecideResponseInOutcome,
        expectedApprovalId = expectedApprovalId,
        expectedDecision = expectedDecision,
        expectedPayloadSha256 = expectedPayloadSha256,
        expectedApprovalExpiresAtMs = expectedApprovalExpiresAtMs,
        failClosedOnOutcomeRejection = failClosedOnOutcomeRejection,
        onRecordNetworkOutcome = { outcome ->
            if (onRecordNetworkOutcome != null) {
                onRecordNetworkOutcome.invoke(outcome)
            } else if (failClosedOnOutcomeRejection) {
                networkController.emitOutcomeFailClosed(outcome)
            } else {
                networkController.emitOutcome(outcome)
            }
        }
    )

    fun fetchVerifiedPendingApprovals(
        pairedEndpoint: String,
        sessionKey: ByteArray,
        requestNonce: String = generateFreshNonceHex(),
        lanTlsPin: LanTlsServerPin? = this.lanTlsPin
    ): List<MobilePendingApproval> {
        val base = pairedEndpoint.trim().trimEnd('/')
        val resp = executeAuthenticatedLanRequest(
            endpointUrl = "$base/api/mesh/approvals",
            method = "GET",
            requestNonce = requestNonce,
            sessionKey = sessionKey,
            requestBodyUtf8 = null,
            lanTlsPin = lanTlsPin
        )
        if (!resp.is2xx) {
            throw SecurityException("LAN approvals poll failed with HTTP ${resp.statusCode}.")
        }
        return parseAndVerifyRemoteApprovalsJson(resp.bodyUtf8)
    }

    fun submitSignedApprovalDecision(
        pairedEndpoint: String,
        sessionKey: ByteArray,
        approval: MobilePendingApproval,
        decision: String,
        assertion: HardwareApprovalAssertion,
        modifyNote: String? = null,
        lanTlsPin: LanTlsServerPin? = this.lanTlsPin
    ): VerifiedLanHttpResponse {
        val base = pairedEndpoint.trim().trimEnd('/')
        val nonce = approval.effectiveNonce.trim()
        val canonicalDecision = when (decision.trim().lowercase(Locale.US)) {
            "once", "approve_once", "approve", "allow" -> "once"
            "deny", "reject" -> "deny"
            else -> throw SecurityException("Remote approvals strictly support 'once' or 'deny' (got '$decision').")
        }
        val cleanSha256 = approval.payloadSha256.trim().lowercase(Locale.US)
        val bodyJson = JSONObject().apply {
            put("approval_id", approval.approvalId)
            put("tool_name", approval.toolName)
            put("decision", canonicalDecision)
            put("server_nonce", nonce)
            put("payload_sha256", cleanSha256)
            put("signature_base64", assertion.signatureBase64)
            put("public_key_base64", assertion.publicKeyBase64)
            put("key_provenance", assertion.provenance.wireName)
            put("timestamp_ms", assertion.timestampMs)
            if (!modifyNote.isNullOrBlank()) {
                put("modify_note", modifyNote.trim())
            }
        }.toString()

        return executeAuthenticatedLanRequest(
            endpointUrl = "$base/api/mesh/approvals/${approval.approvalId}/decide",
            method = "POST",
            requestNonce = nonce,
            sessionKey = sessionKey,
            requestBodyUtf8 = bodyJson,
            lanTlsPin = lanTlsPin,
            purposeOverride = "mesh_decide_approval",
            includeDecideResponseInOutcome = true,
            expectedApprovalId = approval.approvalId,
            expectedDecision = canonicalDecision,
            expectedPayloadSha256 = cleanSha256,
            expectedApprovalExpiresAtMs = approval.expiresAtUnixMs,
            failClosedOnOutcomeRejection = true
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
            expectedDeviceId: String? = null,
            requestTimestampMs: Long? = null,
            expectedDesktopPublicKeyHex: String? = null,
            nowUnixMs: Long = System.currentTimeMillis()
        ): List<MobilePendingApproval> {
            val trimmed = rawJson.trim()
            if (!expectedDesktopPublicKeyHex.isNullOrBlank() &&
                !expectedDeviceId.isNullOrBlank() &&
                requestTimestampMs != null &&
                requestTimestampMs > 0L
            ) {
                try {
                    SelfwareJsonParser.parseAndVerifyMeshPollApprovalsEnvelope(
                        json = trimmed,
                        expectedDeviceId = expectedDeviceId,
                        requestTimestampMs = requestTimestampMs,
                        expectedDesktopPublicKeyHex = expectedDesktopPublicKeyHex,
                        nowUnixMs = nowUnixMs
                    )
                } catch (err: Exception) {
                    throw SecurityException(
                        "Remote approvals poll-ack Ed25519 signature verification failed: ${err.message}",
                        err
                    )
                }
            }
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
                val expiresAtMs = when {
                    obj.has("expires_at_ms") -> obj.optLong("expires_at_ms", 0L)
                    obj.has("expires_at_unix_ms") -> obj.optLong("expires_at_unix_ms", 0L)
                    obj.has("expiresAtMs") -> obj.optLong("expiresAtMs", 0L)
                    obj.has("expiresAtUnixMs") -> obj.optLong("expiresAtUnixMs", 0L)
                    else -> System.currentTimeMillis() + MobilePendingApproval.DEFAULT_APPROVAL_TTL_MS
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
 */
class RemoteApprovalTransactionCoordinator(
    initialPreviewApprovals: List<MobilePendingApproval> = listOf(PreviewApprovalCard),
    initialLiveApprovals: List<MobilePendingApproval> = emptyList(),
    private val policyController: AirGapTransferPolicyController = AirGapTransferPolicyController.global,
    private val pinnedDeviceId: String? = null,
    private val pinnedDesktopPublicKeyHex: String? = null,
    private val coreBridge: MeshCoreBridge? = null,
    private val networkController: AirGapNetworkController? = null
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
        onVerifiedHaptic: () -> Unit = {},
        nowUnixMs: Long = System.currentTimeMillis(),
        expectedDeviceId: String? = pinnedDeviceId,
        expectedDesktopPublicKeyHex: String? = pinnedDesktopPublicKeyHex,
        pairedEndpoint: String? = null,
        decideOutcomeAlreadyVerifiedInTransport: Boolean = false
    ): ApprovalTransactionOutcome {
        val cleanDecision = decision.trim().lowercase(Locale.US)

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

        val verifyNowMs = maxOf(nowUnixMs, System.currentTimeMillis())
        val verifiedAck = try {
            SelfwareJsonParser.parseAndVerifyMeshDecideAckEnvelope(
                json = response.bodyUtf8,
                expectedApprovalId = approval.approvalId,
                expectedPayloadSha256 = approval.payloadSha256,
                requestedDecision = cleanDecision,
                approvalExpiresAtUnixMs = approval.expiresAtUnixMs,
                approvalCreatedAtUnixMs = approval.createdAtMs.takeIf { it > 0L },
                nowUnixMs = verifyNowMs,
                expectedDeviceId = expectedDeviceId,
                expectedDesktopPublicKeyHex = expectedDesktopPublicKeyHex,
                requireDesktopSignature = !expectedDesktopPublicKeyHex.isNullOrBlank()
            )
        } catch (err: Throwable) {
            return failClosed("desktop MeshDecideAckEnvelope verification failed: ${err.message ?: err.javaClass.simpleName}")
        }

        val canonicalDecision = if (cleanDecision == "deny" || cleanDecision == "reject") "deny" else "once"
        if (canonicalDecision != "deny" && !verifiedAck.toctouVerified) {
            return failClosed("desktop reported toctou_verified == false; keeping approval pending")
        }

        val activeBridge = coreBridge
        if (activeBridge != null && !decideOutcomeAlreadyVerifiedInTransport) {
            val decideUrl = "${(pairedEndpoint ?: "https://127.0.0.1").trimEnd('/')}/api/mesh/approvals/${approval.approvalId}/decide"
            val decideLedger = try {
                activeBridge.recordNetworkOutcome(
                    NetworkSocketOutcome(
                        purpose = "mesh_decide_approval",
                        url = decideUrl,
                        resolvedIp = response.pinnedIpLiteral,
                        method = "POST",
                        statusCode = response.statusCode,
                        rxBytes = response.bodyUtf8.toByteArray(StandardCharsets.UTF_8).size.toLong(),
                        blocked = false,
                        hardLocked = false,
                        deviceId = verifiedAck.decidedByDeviceId ?: expectedDeviceId,
                        desktopPublicKeyHex = verifiedAck.desktopPublicKeyHex,
                        desktopFingerprintHex = verifiedAck.desktopFingerprintHex,
                        desktopSignatureHex = verifiedAck.desktopSignatureHex,
                        txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY,
                        decideResponseJson = response.bodyUtf8,
                        expectedApprovalId = approval.approvalId,
                        expectedDecision = canonicalDecision,
                        expectedPayloadSha256 = approval.payloadSha256.trim().lowercase(Locale.US),
                        expectedApprovalExpiresAtMs = approval.expiresAtUnixMs,
                        clientNowUnixMs = verifyNowMs
                    )
                )
            } catch (protocolErr: MeshProtocolVerificationException) {
                return failClosed(
                    "native decide_response_json verification rejected (${protocolErr.errorCode}): ${protocolErr.message ?: "unverified"}"
                )
            } catch (recordErr: Throwable) {
                networkController?.markControllerLedgerDegraded(
                    recordErr.message ?: recordErr.javaClass.simpleName,
                    activeBridge
                )
                return failClosed(
                    "native recordNetworkOutcome FFI failed closed: ${recordErr.message ?: recordErr.javaClass.simpleName}"
                )
            }
            if (decideLedger != null && (decideLedger.ledgerDegraded || decideLedger.isFailClosedBlocked)) {
                val reason = decideLedger.ledgerDegradedReason ?: "privacy ledger degraded during decide verification"
                networkController?.markControllerLedgerDegraded(reason, activeBridge)
                return failClosed("privacy ledger degraded during decide verification: $reason")
            }
            val requiresNativeDecideAck = activeBridge is SelfwareSubstrateClient ||
                SelfwareCoreJni.isLoaded ||
                decideLedger?.decideAckVerified != null
            if (requiresNativeDecideAck && decideLedger?.decideAckVerified != true) {
                return failClosed("native sw_mobile_record_network_outcome did not confirm decide_ack_verified == true")
            }
        }

        val terminalState = if (cleanDecision == "deny" || cleanDecision == "reject") {
            LiveApprovalLifecycleState.DENIED
        } else {
            LiveApprovalLifecycleState.APPROVED
        }
        lifecycleStates[approval.approvalId] = terminalState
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
    isLocalPreview = true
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
        plan = "Require serverNonce >= 16, payloadSha256 match, hardware StrongBox/TEE signature, and verified 2xx receipt.",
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
        plan = "Run JUnit P0/P1 security suite against DNS rebinding, 3xx redirects, IMDS, and MAC/Ed25519 checks.",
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
        action = "Added fail-closed decoding and (opGeneration, appId, expectedVersion) optimistic widget fencing.",
        verify = "Stale completions dropped; failed dispatches roll back optimistic widget overrides.",
        reflect = "Single-column flow keeps primary controls in 48dp thumb reach."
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

    private val _liveApprovals = initialLiveApprovals.filter { !it.isLocalPreview }.toMutableList()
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

    private val reconciledTerminalStates = mutableMapOf<String, LiveApprovalLifecycleState>()

    fun reconciledLifecycleStateFor(approvalId: String): LiveApprovalLifecycleState? =
        reconciledTerminalStates[approvalId]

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
     * Executes an approval decision (`"once"` or `"deny"`) (`P0 #2`).
     * Requires a verified desktop [MeshDecideAckEnvelope] (`toctouVerified == true`, valid expiry & skew windows);
     * NO legacy nonblank-receipt string fallback is permitted.
     */
    suspend fun decideApproval(
        approval: MobilePendingApproval,
        decision: String,
        onDecideLiveApproval: (suspend (MobilePendingApproval, String) -> TransactionalDecisionOutcome)?,
        nowUnixMs: Long = clockMs(),
        expectedDeviceId: String? = null,
        expectedDesktopPublicKeyHex: String? = null
    ): Boolean {
        val canonical = decision.trim().lowercase(Locale.US)
        if (previewSandboxMode || approval.isLocalPreview) {
            _previewApprovals.removeAll { it.approvalId == approval.approvalId }
            previewLastReceipt = "PREVIEW SANDBOX ONLY (${canonical.uppercase(Locale.US)}): ${approval.toolName}"
            return true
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
            if (!outcome.keepPending && outcome.reconciledViaSignedPoll && outcome.reconciledTerminalState != null) {
                val terminalLifecycle = if (outcome.reconciledTerminalState.equals("EXPIRED", ignoreCase = true)) {
                    LiveApprovalLifecycleState.EXPIRED
                } else {
                    LiveApprovalLifecycleState.ALREADY_DECIDED
                }
                reconciledTerminalStates[approval.approvalId] = terminalLifecycle
                val syncedRemaining = outcome.reconciledRemainingApprovals?.map(MobilePendingApproval::fromRemoteCard)
                if (syncedRemaining != null) {
                    _liveApprovals.clear()
                    _liveApprovals.addAll(syncedRemaining.filter { !it.isLocalPreview })
                } else {
                    _liveApprovals.removeAll { it.approvalId == approval.approvalId }
                }
                if (!outcome.committed) {
                    liveErrorNote = null
                    liveLastReceipt =
                        "RECONCILED (${terminalLifecycle.name}): ${approval.toolName} confirmed no longer pending via signed desktop poll."
                    return false
                }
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
            if (canonical == "once" && !ack.toctouVerified) {
                liveLastReceipt = null
                liveErrorNote =
                    "BLOCKED: Desktop hub reported toctou_verified == false; approval kept pending."
                return false
            }
            val resolvedExpectedDeviceId = expectedDeviceId ?: outcome.verifiedDeviceId ?: ack.deviceId
            val resolvedExpectedDesktopPk = expectedDesktopPublicKeyHex ?: outcome.verifiedDesktopPublicKeyHex
            val commitCheck = runCatching {
                ack.verifyForCommit(
                    expectedApprovalId = approval.approvalId,
                    expectedPayloadSha256 = approval.payloadSha256,
                    requestedDecision = canonical,
                    approvalExpiresAtUnixMs = approval.expiresAtUnixMs,
                    approvalCreatedAtUnixMs = approval.createdAtMs.takeIf { it > 0L },
                    nowUnixMs = maxOf(nowUnixMs, clockMs()),
                    expectedDeviceId = resolvedExpectedDeviceId,
                    expectedDesktopPublicKeyHex = resolvedExpectedDesktopPk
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
            _liveApprovals.removeAll { it.approvalId == approval.approvalId }
            if (ack.idempotentReplay) {
                reconciledTerminalStates[approval.approvalId] = LiveApprovalLifecycleState.ALREADY_DECIDED
                liveLastReceipt =
                    "RECONCILED (ALREADY_DECIDED · IDEMPOTENT REPLAY): ${approval.toolName} (sha256 ${approval.payloadSha256.take(12)}…)"
            } else {
                reconciledTerminalStates[approval.approvalId] =
                    if (canonical == "deny") LiveApprovalLifecycleState.DENIED else LiveApprovalLifecycleState.APPROVED
                liveLastReceipt =
                    "Desktop committed ${canonical.uppercase(Locale.US)}: ${approval.toolName} (sha256 ${approval.payloadSha256.take(12)}…)"
            }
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
internal fun shouldRenderControlPreviewModeToggle(
    allowDebugPreviewToggle: Boolean?,
    isContextDebuggable: Boolean,
    initialPreviewSandboxMode: Boolean = false
): Boolean = allowDebugPreviewToggle ?: (isContextDebuggable || initialPreviewSandboxMode)

@Composable
fun ControlPlaneModalOverlay(
    visible: Boolean,
    airGapHardLock: Boolean,
    onClose: () -> Unit,
    pairedEndpoint: String? = null,
    lanSessionKey: ByteArray? = null,
    initialPreviewSandboxMode: Boolean = false,
    initialLiveApprovals: List<MobilePendingApproval> = emptyList(),
    livePdvrCards: List<PdvrTraceCardModel> = emptyList(),
    liveCheckpoints: List<FrostCheckpointEntry> = emptyList(),
    liveBudget: ControlPlaneBudgetTelemetry = ControlPlaneBudgetTelemetry(),
    showLocalPreviewSandbox: Boolean = false,
    allowDebugPreviewToggle: Boolean? = null,
    onPollLiveApprovals: (suspend () -> Result<List<MobilePendingApproval>>)? = null,
    onDecideLiveApproval: (suspend (MobilePendingApproval, String) -> TransactionalDecisionOutcome)? = null,
    onAbortActiveOperation: (() -> Int)? = null,
    onResumeCheckpoint: (suspend (FrostCheckpointEntry) -> Result<String>)? = null,
    onSignHardwareApproval: ((MobilePendingApproval, String) -> HardwareApprovalAssertion?)? = null,
    desktopAckVerified: Boolean? = null,
    keyProvenance: StrongBoxKeystoreManager.KeyProvenance? = null,
    signingBlocked: Boolean = false,
    recentPairedNodes: List<PairedDesktopNodeSummary> = emptyList(),
    onSelectPairedNode: ((PairedDesktopNodeSummary) -> Unit)? = null,
    modifier: Modifier = Modifier
) {
    if (!visible) return
    val opaqueOledCanvas = SelfwareColors.OledCanvas.copy(alpha = 1f)
    ProvidePassAOledDarkPalette {
        Surface(
            color = opaqueOledCanvas,
            contentColor = SelfwareColors.OledTextPrimary,
            modifier = modifier
                .fillMaxSize()
                .background(opaqueOledCanvas)
                .testTag("sheet_control_plane")
        ) {
            Column(
                modifier = Modifier
                    .fillMaxSize()
                    .background(opaqueOledCanvas)
                    .windowInsetsPadding(
                        WindowInsets.systemBars
                            .only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal)
                            .union(WindowInsets.displayCutout.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal))
                    )
            ) {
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
                HorizontalDivider(color = SelfwareColors.OledHairline)
                ControlPlaneScreen(
                    airGapHardLock = airGapHardLock,
                    pairedEndpoint = pairedEndpoint,
                    initialPreviewSandboxMode = initialPreviewSandboxMode,
                    liveApprovals = initialLiveApprovals,
                    livePdvrCards = livePdvrCards,
                    liveCheckpoints = liveCheckpoints,
                    liveBudget = liveBudget,
                    showLocalPreviewSandbox = showLocalPreviewSandbox,
                    allowDebugPreviewToggle = allowDebugPreviewToggle,
                    lanSessionKey = lanSessionKey,
                    onPollLiveApprovals = onPollLiveApprovals,
                    onDecideLiveApproval = onDecideLiveApproval,
                    onAbortActiveOperation = onAbortActiveOperation,
                    onResumeCheckpoint = onResumeCheckpoint,
                    onSignHardwareApproval = onSignHardwareApproval,
                    desktopAckVerified = desktopAckVerified,
                    keyProvenance = keyProvenance,
                    signingBlocked = signingBlocked,
                    recentPairedNodes = recentPairedNodes,
                    onSelectPairedNode = onSelectPairedNode,
                    modifier = Modifier
                        .weight(1f)
                        .fillMaxWidth()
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
    allowDebugPreviewToggle: Boolean? = null,
    lanSessionKey: ByteArray? = null,
    onPollLiveApprovals: (suspend () -> Result<List<MobilePendingApproval>>)? = null,
    onDecideLiveApproval: (suspend (MobilePendingApproval, String) -> TransactionalDecisionOutcome)? = null,
    onAbortActiveOperation: (() -> Int)? = null,
    onResumeCheckpoint: (suspend (FrostCheckpointEntry) -> Result<String>)? = null,
    onSignHardwareApproval: ((MobilePendingApproval, String) -> HardwareApprovalAssertion?)? = null,
    lanControlClient: SovereignLanControlClient = remember { SovereignLanControlClient() },
    policyController: AirGapTransferPolicyController = AirGapTransferPolicyController.global,
    ioDispatcher: CoroutineDispatcher = Dispatchers.IO,
    desktopAckVerified: Boolean? = null,
    keyProvenance: StrongBoxKeystoreManager.KeyProvenance? = null,
    signingBlocked: Boolean = false,
    recentPairedNodes: List<PairedDesktopNodeSummary> = emptyList(),
    onSelectPairedNode: ((PairedDesktopNodeSummary) -> Unit)? = null,
    modifier: Modifier = Modifier
) {
    ProvidePassAOledDarkPalette {
        val context = LocalContext.current
        val view = LocalView.current
        val scope = rememberCoroutineScope()
        val pairedNodePrefs = remember(context) {
            runCatching {
                context.getSharedPreferences(PAIRED_DESKTOP_NODES_PREFS_NAME, Context.MODE_PRIVATE)
            }.getOrNull()
        }
        var persistedPairedNodes by remember(pairedNodePrefs) {
            mutableStateOf(
                pairedNodePrefs?.let { prefs ->
                    runCatching { loadRecentPairedDesktopNodes(prefs) }.getOrDefault(emptyList())
                } ?: emptyList()
            )
        }
        val sanitizedPropPairedEndpoint = sanitizePairedDesktopEndpointOrNull(pairedEndpoint)
        val propEndpointIsVerified = when (desktopAckVerified) {
            true -> sanitizedPropPairedEndpoint != null
            false -> false
            null -> sanitizedPropPairedEndpoint != null &&
                (onDecideLiveApproval != null || (lanSessionKey != null && onSignHardwareApproval != null))
        }
        var selectedPairedEndpoint by remember(pairedEndpoint, desktopAckVerified) {
            mutableStateOf(if (propEndpointIsVerified) sanitizedPropPairedEndpoint else null)
        }
        var nodeSwitchNotice by remember { mutableStateOf<String?>(null) }

        LaunchedEffect(pairedEndpoint, desktopAckVerified, pairedNodePrefs) {
            val cleanPropEndpoint = sanitizePairedDesktopEndpointOrNull(pairedEndpoint)
            if (cleanPropEndpoint != null && propEndpointIsVerified) {
                selectedPairedEndpoint = cleanPropEndpoint
                val candidate = PairedDesktopNodeSummary.fromEndpoint(
                    endpoint = cleanPropEndpoint,
                    lastSelectedAtUnixMs = System.currentTimeMillis()
                )
                if (candidate != null) {
                    val updated = if (pairedNodePrefs != null) {
                        runCatching {
                            recordPairedDesktopNodeInPrefs(
                                prefs = pairedNodePrefs,
                                candidate = candidate,
                                desktopAckVerified = true
                            )
                        }.getOrElse { upsertRecentPairedDesktopNode(persistedPairedNodes, candidate) }
                    } else {
                        upsertRecentPairedDesktopNode(persistedPairedNodes, candidate)
                    }
                    persistedPairedNodes = updated
                }
            } else {
                selectedPairedEndpoint = null
                if (pairedNodePrefs != null && desktopAckVerified == false) {
                    runCatching { clearActivePairedDesktopEndpointInPrefs(pairedNodePrefs) }
                }
            }
        }

        val effectivePairedNodes = remember(recentPairedNodes, persistedPairedNodes, pairedEndpoint, propEndpointIsVerified) {
            val merged = mutableListOf<PairedDesktopNodeSummary>()
            val propSummary = if (propEndpointIsVerified) {
                sanitizedPropPairedEndpoint?.let { ep ->
                    PairedDesktopNodeSummary.fromEndpoint(endpoint = ep, lastSelectedAtUnixMs = 0L)
                }
            } else {
                null
            }
            for (item in (recentPairedNodes + persistedPairedNodes + listOfNotNull(propSummary))) {
                val clean = sanitizePairedDesktopNodeSummaryOrNull(item) ?: continue
                if (merged.none { it.endpoint.equals(clean.endpoint, ignoreCase = true) }) {
                    merged.add(clean)
                }
            }
            merged.take(MAX_RECENT_PAIRED_DESKTOP_NODES)
        }

        val effectivePairedEndpoint = selectedPairedEndpoint
            ?: if (propEndpointIsVerified) sanitizedPropPairedEndpoint else null
        val hasActiveVerifiedDesktopSession = !effectivePairedEndpoint.isNullOrBlank() &&
            propEndpointIsVerified &&
            sanitizedPropPairedEndpoint != null &&
            effectivePairedEndpoint.equals(sanitizedPropPairedEndpoint, ignoreCase = true)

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

        var executionMode by remember { mutableStateOf(ExecutionMode.ASK_FIRST) }
        var modeMenuExpanded by remember { mutableStateOf(false) }
        var selectedRole by remember { mutableStateOf(SwarmWorkerRole.ALL) }
        var activeSheetApproval by remember { mutableStateOf<MobilePendingApproval?>(null) }
        var isSubmittingDecision by remember { mutableStateOf(false) }
        var blockedBanner by remember { mutableStateOf<String?>(null) }
        var previewSandboxBanner by remember { mutableStateOf<String?>(null) }
        var expandedCards by remember { mutableStateOf(emptySet<String>()) }
        var showCheckpoints by remember { mutableStateOf(false) }
        val effectiveAllowDebugPreviewToggle = shouldRenderControlPreviewModeToggle(
            allowDebugPreviewToggle = allowDebugPreviewToggle,
            isContextDebuggable = DeviceConditionBridge.isContextDebuggable(context),
            initialPreviewSandboxMode = initialPreviewSandboxMode
        )

        val liveLifecycleStates = remember {
            mutableStateMapOf<String, LiveApprovalLifecycleState>().apply {
                effectiveInitialLive.filter { !it.isLocalPreview }.forEach {
                    put(it.approvalId, LiveApprovalLifecycleState.PENDING)
                }
            }
        }

        val previewMode = coordinator.previewSandboxMode
        val isPaired = !airGapHardLock &&
            !effectivePairedEndpoint.isNullOrBlank() &&
            isSovereignLanEndpoint(effectivePairedEndpoint) &&
            hasActiveVerifiedDesktopSession
        val displayedApprovals = coordinator.displayedApprovals
        val displayedLiveApprovals = displayedApprovals.filter { !it.isLocalPreview }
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
            if (previewMode || approval.isLocalPreview) {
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

            if (onDecideLiveApproval != null && isPaired) {
                liveLifecycleStates[approval.approvalId] = LiveApprovalLifecycleState.SUBMITTING
                val committed = coordinator.decideApproval(
                    approval = approval,
                    decision = cleanDecision,
                    onDecideLiveApproval = onDecideLiveApproval
                )
                val reconciledTerminal = coordinator.reconciledLifecycleStateFor(approval.approvalId)
                if (committed) {
                    liveLifecycleStates[approval.approvalId] = reconciledTerminal
                        ?: if (cleanDecision == "deny") LiveApprovalLifecycleState.DENIED else LiveApprovalLifecycleState.APPROVED
                    blockedBanner = null
                } else if (reconciledTerminal == LiveApprovalLifecycleState.ALREADY_DECIDED ||
                    reconciledTerminal == LiveApprovalLifecycleState.EXPIRED
                ) {
                    liveLifecycleStates[approval.approvalId] = reconciledTerminal
                    blockedBanner = null
                } else {
                    liveLifecycleStates[approval.approvalId] = LiveApprovalLifecycleState.PENDING
                    blockedBanner = coordinator.displayedErrorNote
                        ?: "${RemoteApprovalTransactionCoordinator.BLOCKED_RECEIPT_PREFIX} (desktop rejected approval)"
                }
                return committed
            }

            val boundBridge = AirGapNetworkController.shared.currentBoundCoreBridge
            val usesBuiltInLanSubmit = !effectivePairedEndpoint.isNullOrBlank() && lanSessionKey != null
            val txCoordinator = RemoteApprovalTransactionCoordinator(
                initialPreviewApprovals = emptyList(),
                initialLiveApprovals = displayedLiveApprovals,
                policyController = policyController,
                coreBridge = boundBridge,
                networkController = AirGapNetworkController.shared
            )
            liveLifecycleStates[approval.approvalId] = LiveApprovalLifecycleState.SUBMITTING
            val outcome = withContext(ioDispatcher) {
                txCoordinator.executeDecision(
                    approval = approval,
                    decision = cleanDecision,
                    airGapHardLock = airGapHardLock,
                    modifyNote = modifyNote,
                    onSignHardwareApproval = onSignHardwareApproval,
                    onSubmitRemoteDecision = if (usesBuiltInLanSubmit) {
                        { item, dec, assertion, note ->
                            lanControlClient.submitSignedApprovalDecision(
                                pairedEndpoint = effectivePairedEndpoint!!,
                                sessionKey = lanSessionKey!!,
                                approval = item,
                                decision = dec,
                                assertion = assertion,
                                modifyNote = note
                            )
                        }
                    } else {
                        null
                    },
                    pairedEndpoint = effectivePairedEndpoint,
                    decideOutcomeAlreadyVerifiedInTransport = usesBuiltInLanSubmit && boundBridge != null
                )
            }

            return when (outcome) {
                is ApprovalTransactionOutcome.CommittedRemoteReceipt -> {
                    liveLifecycleStates[approval.approvalId] = outcome.finalState
                    coordinator.updateLiveSnapshot(
                        approvals = displayedLiveApprovals.filterNot { it.approvalId == approval.approvalId }
                    )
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

        val opaqueOledCanvas = SelfwareColors.OledCanvas.copy(alpha = 1f)
        Surface(
            color = opaqueOledCanvas,
            contentColor = SelfwareColors.OledTextPrimary,
            modifier = modifier
                .fillMaxSize()
                .background(opaqueOledCanvas)
        ) {
        Column(
            modifier = Modifier
                .fillMaxSize()
                .background(opaqueOledCanvas)
                .testTag("control_plane_screen")
                .verticalScroll(rememberScrollState())
                .navigationBarsPadding()
                .imePadding()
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
                            color = SelfwareColors.OledTextPrimary
                        )
                    }
                }
            }

            // 1. Execution Mode Switcher, Preview Mode Toggle & Real Emergency Abort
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
                                previewMode -> "PREVIEW SANDBOX"
                                isPaired && (onPollLiveApprovals != null || lanSessionKey != null) -> "LAN PAIRED · PINNED"
                                isPaired -> "LAN PAIRED"
                                airGapHardLock -> "AIR-GAP · LOCKED"
                                else -> "UNPAIRED"
                            },
                            level = when {
                                previewMode -> HonestStatusLevel.PARTIAL
                                isPaired -> HonestStatusLevel.VERIFIED
                                else -> HonestStatusLevel.PARTIAL
                            }
                        )

                        if (effectiveAllowDebugPreviewToggle) {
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
                                    containerColor = SelfwareColors.SurfaceElevated,
                                    labelColor = SelfwareColors.OledTextSecondary,
                                    selectedContainerColor = SelfwareColors.StateApproval.copy(alpha = 0.20f),
                                    selectedLabelColor = SelfwareColors.StateApproval
                                ),
                                border = FilterChipDefaults.filterChipBorder(
                                    enabled = true,
                                    selected = previewMode,
                                    borderColor = SelfwareColors.OledHairline,
                                    selectedBorderColor = SelfwareColors.StateApproval
                                ),
                                modifier = Modifier
                                    .m3TouchTarget()
                                    .testTag("control_preview_mode_toggle")
                            )
                        }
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
                                    if (!previewMode && onPollLiveApprovals == null && !airGapHardLock && !effectivePairedEndpoint.isNullOrBlank() && lanSessionKey != null) {
                                        val fetched = runCatching {
                                            withContext(ioDispatcher) {
                                                lanControlClient.fetchVerifiedPendingApprovals(
                                                    pairedEndpoint = effectivePairedEndpoint,
                                                    sessionKey = lanSessionKey
                                                )
                                            }
                                        }
                                        coordinator.pollApprovals(
                                            airGapHardLock = airGapHardLock,
                                            isPaired = isPaired,
                                            pairedEndpoint = effectivePairedEndpoint,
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
                                            pairedEndpoint = effectivePairedEndpoint,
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
                                tint = SelfwareColors.OledTextPrimary
                            )
                        }
                    }

                    // P1-2: Recent Paired Desktop Nodes Switcher (persisted in SharedPreferences without secrets)
                    HorizontalDivider(color = SelfwareColors.OledHairline)
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .testTag("control_paired_node_switcher"),
                        verticalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        Text(
                            text = "PAIRED DESKTOP NODES (${effectivePairedNodes.size})",
                            style = SelfwareTypography.SectionLabel,
                            color = SelfwareColors.OledTextMuted
                        )
                        if (effectivePairedNodes.isEmpty()) {
                            Text(
                                text = "No recent desktop nodes saved · Pair QR in Models tab (0 secrets stored).",
                                style = SelfwareTypography.MonoCode,
                                color = SelfwareColors.OledTextSecondary
                            )
                        } else {
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .horizontalScroll(rememberScrollState()),
                                horizontalArrangement = Arrangement.spacedBy(8.dp)
                            ) {
                                effectivePairedNodes.forEach { node ->
                                    val isNodeVerifiedActive = isPaired &&
                                        effectivePairedEndpoint != null &&
                                        node.endpoint.equals(effectivePairedEndpoint, ignoreCase = true)
                                    val fpBadge = if (node.desktopFingerprintPrefix.isNotEmpty()) {
                                        " · ${node.desktopFingerprintPrefix.take(8)}"
                                    } else {
                                        ""
                                    }
                                    FilterChip(
                                        selected = isNodeVerifiedActive,
                                        onClick = {
                                            SelfwareHaptics.selection(view)
                                            val selectedNode = node.copy(
                                                lastSelectedAtUnixMs = System.currentTimeMillis()
                                            )
                                            val matchesVerifiedActive = propEndpointIsVerified &&
                                                sanitizedPropPairedEndpoint != null &&
                                                selectedNode.endpoint.equals(sanitizedPropPairedEndpoint, ignoreCase = true)
                                            selectedPairedEndpoint = selectedNode.endpoint
                                            if (matchesVerifiedActive && pairedNodePrefs != null) {
                                                persistedPairedNodes = runCatching {
                                                    recordPairedDesktopNodeInPrefs(
                                                        prefs = pairedNodePrefs,
                                                        candidate = selectedNode,
                                                        desktopAckVerified = true
                                                    )
                                                }.getOrDefault(persistedPairedNodes)
                                            } else if (!matchesVerifiedActive && pairedNodePrefs != null) {
                                                runCatching { clearActivePairedDesktopEndpointInPrefs(pairedNodePrefs) }
                                            }
                                            nodeSwitchNotice = when {
                                                airGapHardLock ->
                                                    "Selected ${selectedNode.displayName} (${selectedNode.endpoint}) — unlock Air-Gap Hard Lock to pair/poll LAN."
                                                matchesVerifiedActive ->
                                                    "Active verified desktop node: ${selectedNode.displayName} (${selectedNode.endpoint})."
                                                else ->
                                                    "${selectedNode.displayName} (${selectedNode.endpoint}) is UNPAIRED — scan QR in Models tab to verify desktop ack."
                                            }
                                            onSelectPairedNode?.invoke(selectedNode)
                                        },
                                        label = {
                                            Text(
                                                text = "${node.displayName}$fpBadge",
                                                style = SelfwareTypography.MonoBadge,
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis
                                            )
                                        },
                                        colors = FilterChipDefaults.filterChipColors(
                                            containerColor = SelfwareColors.SurfaceElevated,
                                            labelColor = SelfwareColors.OledTextSecondary,
                                            selectedContainerColor = SelfwareColors.StateRunning.copy(alpha = 0.20f),
                                            selectedLabelColor = SelfwareColors.StateRunning
                                        ),
                                        border = FilterChipDefaults.filterChipBorder(
                                            enabled = true,
                                            selected = isNodeVerifiedActive,
                                            borderColor = SelfwareColors.OledHairline,
                                            selectedBorderColor = SelfwareColors.StateRunning
                                        ),
                                        modifier = Modifier
                                            .m3TouchTarget()
                                            .testTag("control_paired_node_chip_${node.nodeId}")
                                    )
                                }
                            }
                        }
                        nodeSwitchNotice?.let { switchMsg ->
                            Text(
                                text = switchMsg,
                                style = SelfwareTypography.MonoCode,
                                color = SelfwareColors.OledTextMuted
                            )
                        }
                    }

                    coordinator.displayedStatusNote?.let { note ->
                        Text(note, style = SelfwareTypography.MonoCode, color = SelfwareColors.OledTextMuted)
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

            // 2. Honest Context & Compute Budget Gauge (`UNMEASURED` by default in production)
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
                        HonestStatusBadge(budget.badgeLabel, budget.badgeLevel)
                    }

                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween
                    ) {
                        Text("Context Window", style = MaterialTheme.typography.bodyLarge, color = SelfwareColors.OledTextSecondary)
                        Text(
                            budget.contextValueLabel,
                            style = SelfwareTypography.MonoBadge,
                            color = if (budget.isContextMeasured) SelfwareColors.OledTextPrimary else SelfwareColors.OledTextMuted,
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
                        trackColor = SelfwareColors.OledHairline
                    )

                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween
                    ) {
                        Text("Compute Budget", style = MaterialTheme.typography.bodyLarge, color = SelfwareColors.OledTextSecondary)
                        Text(
                            budget.computeValueLabel,
                            style = SelfwareTypography.MonoBadge,
                            color = if (budget.isComputeMeasured) SelfwareColors.OledTextPrimary else SelfwareColors.OledTextMuted,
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
                Text(
                    if (previewMode) "PERMISSION GATES (PREVIEW)" else "LIVE REMOTE PERMISSION GATES",
                    style = SelfwareTypography.SectionLabel,
                    color = if (displayedApprovals.isNotEmpty()) SelfwareColors.StateApproval else SelfwareColors.OledTextMuted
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
                    colors = CardDefaults.cardColors(containerColor = SelfwareColors.Surface),
                    border = BorderStroke(1.dp, SelfwareColors.OledHairline),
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
                            else -> "0 pending remote approvals from $effectivePairedEndpoint. Tap Sync to poll /api/mesh/approvals."
                        },
                        style = MaterialTheme.typography.bodyLarge,
                        color = SelfwareColors.OledTextSecondary,
                        modifier = Modifier.padding(SelfwareMetrics.CardPadding)
                    )
                }
            } else {
                primaryApprovalCards.forEach { approval ->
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
                                color = SelfwareColors.OledTextPrimary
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
                                color = SelfwareColors.StateRunning
                            )
                        }
                        Card(
                            colors = CardDefaults.cardColors(containerColor = SelfwareColors.SurfaceElevated),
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
                                    Text(PreviewApprovalCard.riskLabel, style = SelfwareTypography.MonoCode, color = SelfwareColors.OledTextMuted)
                                    HonestStatusBadge("[PREVIEW SANDBOX]", HonestStatusLevel.INFO)
                                }
                                Text(
                                    PreviewApprovalCard.summary,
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
            if (filteredCards.isEmpty()) {
                Card(
                    colors = CardDefaults.cardColors(containerColor = SelfwareColors.Surface),
                    border = BorderStroke(1.dp, SelfwareColors.OledHairline),
                    shape = RoundedCornerShape(SelfwareMetrics.CardRadius),
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("control_empty_pdvr_card")
                ) {
                    Text(
                        text = "No live PDVR trace steps recorded in this session.",
                        style = MaterialTheme.typography.bodyLarge,
                        color = SelfwareColors.OledTextSecondary,
                        modifier = Modifier.padding(SelfwareMetrics.CardPadding)
                    )
                }
            } else {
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
                        Text(
                            "FROST RECOVERY (${displayedCheckpoints.size})",
                            style = SelfwareTypography.SectionLabel,
                            color = SelfwareColors.OledTextMuted
                        )
                        Icon(
                            imageVector = if (showCheckpoints) Icons.Default.ExpandLess else Icons.Default.ExpandMore,
                            contentDescription = "Toggle Frost Recovery checkpoints",
                            tint = SelfwareColors.OledTextMuted
                        )
                    }

                    if (showCheckpoints) {
                        if (displayedCheckpoints.isEmpty()) {
                            Text(
                                text = "No vaulted rollback checkpoints available yet.",
                                style = MaterialTheme.typography.bodyLarge,
                                color = SelfwareColors.OledTextSecondary
                            )
                        } else {
                            displayedCheckpoints.forEach { ckpt ->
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
        }

        // Draggable 50% / 90% Detent Approval & Single-Column Unified Diff ModalBottomSheet
        activeSheetApproval?.let { approval ->
            val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = false)
            var showModifyInput by remember(approval.approvalId) { mutableStateOf(false) }
            var modifyNote by remember(approval.approvalId) { mutableStateOf("") }
            var sheetError by remember(approval.approvalId) { mutableStateOf<String?>(null) }
            var sheetSigningHardBlocked by remember(approval.approvalId) { mutableStateOf(false) }
            val isPreviewCard = previewMode || approval.isLocalPreview
            val approveCtaState = resolveApprovalReleaseCtaState(
                approval = approval,
                airGapHardLock = airGapHardLock,
                policyHardLocked = policyController.isHardLocked,
                isPreviewSandbox = previewMode,
                pairedEndpoint = effectivePairedEndpoint,
                hasVerifiedQrPinnedDesktopAck = hasActiveVerifiedDesktopSession,
                keyProvenance = keyProvenance,
                signingBlocked = signingBlocked || sheetSigningHardBlocked,
                isSubmitting = isSubmittingDecision
            )
            val opaqueSheetSurface = SelfwareColors.Surface.copy(alpha = 1f)

            ModalBottomSheet(
                onDismissRequest = { if (!isSubmittingDecision) activeSheetApproval = null },
                sheetState = sheetState,
                containerColor = opaqueSheetSurface,
                scrimColor = SelfwareColors.OledCanvas.copy(alpha = 0.88f)
            ) {
                Surface(
                    color = opaqueSheetSurface,
                    contentColor = SelfwareColors.OledTextPrimary,
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(opaqueSheetSurface)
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
                        if (isPreviewCard) {
                            HonestStatusBadge("[PREVIEW SANDBOX]", HonestStatusLevel.INFO)
                        } else if (!approveCtaState.enabled && !isSubmittingDecision) {
                            HonestStatusBadge(
                                approveCtaState.label.uppercase(Locale.US),
                                HonestStatusLevel.BLOCKED
                            )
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
                        color = SelfwareColors.OledTextPrimary,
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
                        color = SelfwareColors.OledTextMuted,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )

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

                    if (showModifyInput) {
                        OutlinedTextField(
                            value = modifyNote,
                            onValueChange = { modifyNote = it },
                            placeholder = { Text("Constraint or edit note…") },
                            singleLine = true,
                            modifier = Modifier.fillMaxWidth()
                        )
                    }

                    (sheetError ?: if (!isPreviewCard) (blockedBanner ?: approveCtaState.blockedReason) else null)?.let { errText ->
                        Text(
                            text = errText,
                            style = SelfwareTypography.MonoCode,
                            color = SelfwareColors.StateGuardrail,
                            modifier = Modifier.testTag("approval_sheet_error")
                        )
                    }

                    HorizontalDivider(color = SelfwareColors.OledHairline)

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
                            border = BorderStroke(1.dp, SelfwareColors.StateGuardrail),
                            contentPadding = PaddingValues(horizontal = 6.dp, vertical = 8.dp),
                            modifier = Modifier
                                .weight(0.8f)
                                .m3TouchTarget()
                                .testTag("approval_sheet_reject")
                        ) {
                            Text(
                                "Reject",
                                color = SelfwareColors.StateGuardrail,
                                style = MaterialTheme.typography.labelLarge.copy(fontSize = 13.5.sp),
                                maxLines = 1,
                                softWrap = false,
                                overflow = TextOverflow.Ellipsis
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
                            contentPadding = PaddingValues(horizontal = 6.dp, vertical = 8.dp),
                            modifier = Modifier
                                .weight(0.85f)
                                .m3TouchTarget()
                                .testTag("approval_sheet_modify")
                        ) {
                            Text(
                                if (showModifyInput) "Send" else "Modify",
                                color = SelfwareColors.StateApproval,
                                style = MaterialTheme.typography.labelLarge.copy(fontSize = 13.5.sp),
                                maxLines = 1,
                                softWrap = false,
                                overflow = TextOverflow.Ellipsis
                            )
                        }

                        Button(
                            enabled = approveCtaState.enabled,
                            onClick = {
                                if (!approveCtaState.enabled) return@Button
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
                                        val errDetail = blockedBanner ?: coordinator.displayedErrorNote
                                        sheetError = errDetail
                                        if (errDetail != null && (
                                                errDetail.contains("provenance", ignoreCase = true) ||
                                                    errDetail.contains("hardware", ignoreCase = true) ||
                                                    errDetail.contains("attestation", ignoreCase = true) ||
                                                    errDetail.contains("Air-Gap", ignoreCase = true) ||
                                                    errDetail.contains("unpaired", ignoreCase = true) ||
                                                    errDetail.contains("expired", ignoreCase = true)
                                                )
                                        ) {
                                            sheetSigningHardBlocked = true
                                        }
                                    }
                                }
                            },
                            colors = ButtonDefaults.buttonColors(
                                containerColor = approveCtaState.containerColor,
                                contentColor = approveCtaState.contentColor,
                                disabledContainerColor = approveCtaState.disabledContainerColor,
                                disabledContentColor = approveCtaState.disabledContentColor
                            ),
                            contentPadding = PaddingValues(horizontal = 6.dp, vertical = 8.dp),
                            modifier = Modifier
                                .weight(1.45f)
                                .m3TouchTarget()
                                .testTag("approval_sheet_approve")
                        ) {
                            Text(
                                approveCtaState.label,
                                style = MaterialTheme.typography.labelLarge.copy(fontSize = 13.5.sp),
                                maxLines = 1,
                                softWrap = false,
                                overflow = TextOverflow.Ellipsis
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
private fun PdvrPhaseLine(phase: String, body: String) {
    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
        Text(phase, style = SelfwareTypography.SectionLabel, color = SelfwareColors.OledTextMuted)
        Text(body, style = MaterialTheme.typography.bodyLarge, color = SelfwareColors.OledTextSecondary)
    }
}
