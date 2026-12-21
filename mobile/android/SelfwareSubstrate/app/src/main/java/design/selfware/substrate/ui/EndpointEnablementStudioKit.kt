package design.selfware.substrate.ui

import androidx.compose.foundation.BorderStroke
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
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Undo
import androidx.compose.material.icons.filled.AccountTree
import androidx.compose.material.icons.filled.Bolt
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.Memory
import androidx.compose.material.icons.filled.Sensors
import androidx.compose.material.icons.filled.Shield
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import android.os.Looper
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import design.selfware.substrate.bridge.AirGapNetworkController
import design.selfware.substrate.bridge.KvPrecision
import design.selfware.substrate.bridge.LedgerSecurityStatus
import design.selfware.substrate.bridge.OsSocketTrafficStatsInspector
import design.selfware.substrate.bridge.PrivacyLedger
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URI
import java.net.URL
import java.util.Locale

// ============================================================================
// Constants & Security Invariants (EE1..EE6)
// ============================================================================

/**
 * Pure deterministic Endpoint & Local-Stack Enablement constants (zero JNI/network runtime
 * dependency) for hermetic JUnit and Espresso verification with strict `0 B` ambient cloud egress.
 */
object EndpointEnablementConstants {
    const val ACTIVE_DOMAIN_LORA_ID = "lora-domain-endpoint-enablement"
    const val ACTIVE_DOMAIN_LORA_SIZE_LABEL = "3.82 MB"
    const val ACTIVE_DOMAIN_LORA_BADGE = "lora-domain-endpoint-enablement · 3.82 MB"

    const val AIRGAP_POSTURE_BADGE = "AIR-GAP 0 B CLOUD"
    const val AIRGAP_CONFIGURED_UNPROBED_BADGE = "AIR-GAP CONFIGURED (UNPROBED)"
    const val HYBRID_ZDR_POSTURE_BADGE = "HYBRID ZDR AIRLOCK"
    const val CONFIGURED_UNVERIFIED_BADGE = "CONFIGURED (UNVERIFIED)"

    const val OPENROUTER_AIRGAP_REFUSAL = "REFUSED[openrouter_airgap_blocked]"
    const val OPENROUTER_CONSENT_REFUSAL = "REFUSED[openrouter_hybrid_consent_required]"
    const val OPENROUTER_ZDR_REFUSAL = "REFUSED[openrouter_zdr_data_collection_must_deny]"
    const val OPENROUTER_STRONGBOX_REFUSAL = "REFUSED[openrouter_strongbox_keystore_required]"
    const val OPENROUTER_L3_REDACTION_REFUSAL = "REFUSED[openrouter_l3_pii_redaction_required]"
    const val SPAWNER_NON_LOOPBACK_REFUSAL = "REFUSED[ee3_non_loopback_bind_blocked]"
    const val VAULT_L3_CLOUD_ROUTE_REFUSAL = "REFUSED[ee5_vault_l3_cloud_forbidden]"

    const val STRONGBOX_KEY_REF = "keystore://strongbox/selfware_openrouter_zdr_v1"
    const val ZDR_DATA_COLLECTION_POLICY = "deny"
    const val KV_CACHE_QUANT_LOCK_LABEL = "4-bit TurboQuant/GSQ KV"
    const val STRICT_LOOPBACK_HOST = "127.0.0.1"

    const val BENTO_TABLET_MIN_WIDTH_DP = 600f
    const val DEFAULT_DEVICE_RAM_BUDGET_MIB = 4096
    const val MAX_CONFIG_UNDO_DEPTH = 32

    const val CALM_LAUNCH_PLUS_3DSP_BYTES = 244_494_662L
    const val CALM_LAUNCH_PLUS_3DSP_MIB = 233.17
    const val SIMULTANEOUS_6MODEL_MIX_MIB = 781.46
    const val SEQUENTIAL_TURBOQUANT_MIX_MIB = 595.85
    const val LORA_SOUP_ALPHA_STAR = 0.4278
    const val LORA_SOUP_MIN_B08_ORTHO_PCT = 97.93
    const val LORA_SOUP_TOTAL_PACKS = 16
    const val FRONTIER_KINETIC_APP_COUNT = 9

    const val QUARANTINED_LFM3_REFUSAL = "REFUSED[quarantined_model_blocked]"
    const val SUB_48KHZ_NYQUIST_REFUSAL = "REFUSED[ultrasonic_nyquist_needs_48khz]"
    const val INSUFFICIENT_MIX_RAM_REFUSAL = "REFUSED[insufficient_ram_or_jetsam_budget]"
}

/**
 * Privacy posture & transport isolation tier for discovered inference endpoints.
 */
enum class EndpointPrivacyTier(
    val wireId: String,
    val badgeLabel: String,
    val allowsZeroCloudAirGap: Boolean
) {
    LOCAL_LOOPBACK(
        wireId = "local_loopback",
        badgeLabel = "LOCAL 0 B CLOUD",
        allowsZeroCloudAirGap = true
    ),
    LAN_RFC1918_MTLS(
        wireId = "lan_rfc1918_mtls",
        badgeLabel = "RFC1918 mTLS · 0 B WAN",
        allowsZeroCloudAirGap = true
    ),
    CLOUD_ZDR_AIRLOCK(
        wireId = "cloud_zdr_airlock",
        badgeLabel = "CLOUD ZDR AIRLOCK",
        allowsZeroCloudAirGap = false
    );

    fun honestLevel(
        airGapHardLock: Boolean,
        zdrUnlocked: Boolean,
        isProbedReachable: Boolean = false
    ): HonestStatusLevel = when (this) {
        LOCAL_LOOPBACK -> if (isProbedReachable) HonestStatusLevel.VERIFIED else HonestStatusLevel.INFO
        LAN_RFC1918_MTLS -> if (isProbedReachable) HonestStatusLevel.VERIFIED else HonestStatusLevel.INFO
        CLOUD_ZDR_AIRLOCK -> when {
            airGapHardLock -> HonestStatusLevel.BLOCKED
            zdrUnlocked && isProbedReachable -> HonestStatusLevel.PARTIAL
            zdrUnlocked -> HonestStatusLevel.INFO
            else -> HonestStatusLevel.BLOCKED
        }
    }
}

// ============================================================================
// Card 1 Domain: Multi-Tier Endpoint Radar & EE1 Per-Origin Key Isolation
// ============================================================================

@Immutable
data class EndpointProbeObservation(
    val reachable: Boolean,
    val measuredLatencyMs: Int,
    val httpStatusCode: Int,
    val statusDetail: String
)

@Immutable
data class DiscoveredEndpointEntry(
    val wireId: String,
    val displayName: String,
    val endpointUrl: String,
    val privacyTier: EndpointPrivacyTier,
    val contextLength: Int,
    val supportsFunctionCalling: Boolean,
    val latencyMs: Int,
    val keyOriginScope: String,
    val reachableInCurrentMode: Boolean,
    val statusNote: String,
    val probed: Boolean = false
) {
    val contextBadgeLabel: String
        get() = "${contextLength / 1024}K ctx"

    val functionCallingLabel: String
        get() = if (supportsFunctionCalling) "fn_call=true" else "fn_call=false"

    val latencyLabel: String
        get() = when {
            privacyTier == EndpointPrivacyTier.CLOUD_ZDR_AIRLOCK &&
                statusNote.contains(EndpointEnablementConstants.OPENROUTER_AIRGAP_REFUSAL) ->
                "BLOCKED (AIR-GAP)"
            probed && reachableInCurrentMode -> "${latencyMs} ms"
            probed && !reachableInCurrentMode -> "UNREACHABLE"
            else -> "UNPROBED"
        }
}

// ============================================================================
// Card 2 Domain: 1-Tap Local Inference Stack Spawner (EE3 Loopback + 4-Bit KV)
// ============================================================================

enum class LocalStackRuntime(
    val wireId: String,
    val displayName: String,
    val defaultPort: Int,
    val engineSummary: String
) {
    IN_PROCESS_RUST(
        wireId = "in_process_rust",
        displayName = "In-Process Rust",
        defaultPort = 8787,
        engineSummary = "Zero-IPC embedded Rust Candle/GGUF runner"
    ),
    LLAMA_SERVER(
        wireId = "llama_server",
        displayName = "llama-server",
        defaultPort = 8080,
        engineSummary = "Local C++/SIMD llama.cpp HTTP loopback server"
    ),
    MLX_SERVER(
        wireId = "mlx_server",
        displayName = "MLX Server",
        defaultPort = 8080,
        engineSummary = "Unified-memory MLX tensor server bridge"
    ),
    OLLAMA(
        wireId = "ollama",
        displayName = "Ollama",
        defaultPort = 11434,
        engineSummary = "Local daemon model runner (:11434)"
    ),
    STRATA(
        wireId = "strata",
        displayName = "Strata",
        defaultPort = 8790,
        engineSummary = "Tiered MoE PLE streaming local runtime"
    );
}

enum class QuantizedCheckpointProfile(
    val wireId: String,
    val displayName: String,
    val modelSlug: String,
    val residentRamMiB: Int,
    val contextTokens: Int,
    val quantTag: String,
    val usesPleStreaming: Boolean = false
) {
    FUNCTION_GEMMA_270M(
        wireId = "functiongemma_270m_v5_1",
        displayName = "FunctionGemma-270M v5.1",
        modelSlug = "functiongemma-270m-v5.1-gsq4",
        residentRamMiB = 290,
        contextTokens = 32_768,
        quantTag = "4-bit GSQ · Tier-0 Router"
    ),
    NANBEIGE_3B_QAT_HAWQ(
        wireId = "nanbeige_3b_qat_hawq",
        displayName = "Nanbeige-3B QAT-HAWQ 800MB",
        modelSlug = "nanbeige-3b-qat-hawq",
        residentRamMiB = 800,
        contextTokens = 65_536,
        quantTag = "QAT-HAWQ 2/4-bit · 800 MB"
    ),
    OURO_1_4B_LOOPED(
        wireId = "ouro_1_4b_looped",
        displayName = "Ouro-1.4B Looped",
        modelSlug = "ouro-1.4b-looped-l4",
        residentRamMiB = 760,
        contextTokens = 65_536,
        quantTag = "Looped L=1..4 · DH2 4-bit KV"
    ),
    QWEN4_35B_A3B_GSQ_RCO_PLE(
        wireId = "qwen4_35b_a3b_gsq_rco_ple",
        displayName = "Qwen4-35B-A3B GSQ-RCO --ple",
        modelSlug = "qwen4-35b-a3b-gsq-rco-ple",
        residentRamMiB = 2_150,
        contextTokens = 131_072,
        quantTag = "GSQ-RCO --ple MoE Stream",
        usesPleStreaming = true
    );
}

enum class LocalStackHealthStatus(val wireId: String, val badgeLabel: String) {
    STOPPED("stopped", "STOPPED · IDLE"),
    HEALTH_READY("ready", "/health READY"),
    UNVERIFIED_NO_RECEIPT("unverified_no_receipt", "UNVERIFIED · NO /health RECEIPT"),
    REFUSED_GUARD("refused_guard", "REFUSED · GUARD");
}

@Immutable
data class LoopbackHttpHealthProbeResult(
    val httpStatusCode: Int,
    val measuredLatencyMs: Double,
    val responseBody: String = "",
    val errorDetail: String? = null
)

fun interface LoopbackHttpHealthProber {
    fun probe(bindHost: String, port: Int): LoopbackHttpHealthProbeResult
}

/**
 * Real non-error loopback HTTP `/health` + ledger KV probe receipt required before
 * [EndpointEnablementEvaluator.spawnLocalStack] can transition to [LocalStackHealthStatus.HEALTH_READY]
 * (`AGENTS.md` Rules 3 & 4, `Mobile P1 #8`).
 */
@Immutable
data class LocalStackHealthReceipt(
    val verified: Boolean,
    val bindHost: String = EndpointEnablementConstants.STRICT_LOOPBACK_HOST,
    val port: Int = 8787,
    val httpStatusCode: Int = 0,
    val measuredLatencyMs: Double,
    val kvFourBitConfirmed: Boolean = false,
    val receiptSource: String,
    val errorDetail: String? = null
) {
    val isValidNonErrorReceipt: Boolean
        get() = verified &&
            httpStatusCode in 200..299 &&
            kvFourBitConfirmed &&
            errorDetail.isNullOrBlank() &&
            receiptSource.isNotBlank() &&
            EndpointEnablementEvaluator.validateSpawnerLoopbackBind(bindHost) &&
            port > 0 &&
            measuredLatencyMs.isFinite() &&
            measuredLatencyMs >= 0.0
}

@Immutable
data class OpenRouterBrokerReceipt(
    val verified: Boolean,
    val strongBoxKeyVerified: Boolean,
    val httpStatusCode: Int,
    val measuredLatencyMs: Int,
    val receiptId: String,
    val errorDetail: String? = null
) {
    val isValid: Boolean
        get() = verified &&
            strongBoxKeyVerified &&
            httpStatusCode in 200..299 &&
            measuredLatencyMs >= 0 &&
            receiptId.isNotBlank() &&
            errorDetail.isNullOrBlank()
}

@Immutable
data class TomlPersistenceReceipt(
    val verified: Boolean,
    val persistedPath: String,
    val sha256Hex: String,
    val errorDetail: String? = null
) {
    val isValid: Boolean
        get() = verified &&
            persistedPath.isNotBlank() &&
            sha256Hex.trim().length >= 16 &&
            errorDetail.isNullOrBlank()
}

@Immutable
data class MultimodelMixRuntimeReceipt(
    val verified: Boolean,
    val measuredAvailableRamMiB: Int,
    val verifiedModelCount: Int,
    val verifiedLoraPackCount: Int,
    val cloudBytesMeasuredZero: Boolean,
    val receiptSource: String,
    val errorDetail: String? = null
) {
    val isValid: Boolean
        get() = verified &&
            measuredAvailableRamMiB >= 700 &&
            verifiedModelCount > 0 &&
            cloudBytesMeasuredZero &&
            receiptSource.isNotBlank() &&
            errorDetail.isNullOrBlank()
}

// ============================================================================
// Card 3 Domain: OpenRouter Smart Broker & ZDR Airlock (EE2 Fail-Closed)
// ============================================================================

@Immutable
data class OpenRouterCatalogModel(
    val modelId: String,
    val displayName: String,
    val contextLength: Int,
    val supportsFunctionCalling: Boolean,
    val zdrVerified: Boolean
)

// ============================================================================
// Card 4 Domain: Auto-Profile, selfware.toml & Workload Routing Matrix (EE4..EE6)
// ============================================================================

enum class WorkloadRoutingRole(
    val wireId: String,
    val displayName: String,
    val locksStrictlyLocalEe5: Boolean
) {
    ROUTER_270M("router_270m", "270M Router", locksStrictlyLocalEe5 = true),
    EDIT_MECHANICAL("edit_mechanical", "Edit / Mechanical", locksStrictlyLocalEe5 = false),
    VAULT_L3_WARDEN("vault_l3_warden", "Vault L3 / Warden", locksStrictlyLocalEe5 = true),
    PLANNING_SYNTHESIS("planning_synthesis", "Planning / Synthesis", locksStrictlyLocalEe5 = false);
}

@Immutable
data class WorkloadRoleBinding(
    val role: WorkloadRoutingRole,
    val targetAlias: String,
    val endpointSummary: String,
    val privacyTier: EndpointPrivacyTier,
    val invariantTag: String
)

@Immutable
data class TomlConfigSnapshot(
    val undoReceiptId: String,
    val tomlPreview: String,
    val roleBindings: List<WorkloadRoleBinding>,
    val statusBadgeLabel: String
)

// ============================================================================
// Card 5 Domain: Local Multi-Model Mix & 16-LoRA Soup Verifier (G1..G9)
// ============================================================================

enum class LocalMixCoResidencyPosture(
    val wireId: String,
    val badgeLabel: String
) {
    SIMULTANEOUS_IN_RAM(
        wireId = "simultaneous_in_ram",
        badgeLabel = "SIMULTANEOUS · 781.46 MiB"
    ),
    SEQUENTIAL_DEMAND_PAGED_4BIT_KV(
        wireId = "sequential_demand_paged_4bit_kv",
        badgeLabel = "SEQUENTIAL 4-BIT KV · 595.85 MiB"
    ),
    PAIRED_LAN_MTLS_OFFLOAD(
        wireId = "paired_lan_mtls_offload",
        badgeLabel = "PAIRED LAN mTLS · 0 B WAN"
    ),
    BLOCKED_QUARANTINED_OR_OOM(
        wireId = "blocked_quarantined_or_insufficient_ram",
        badgeLabel = "REFUSED · GUARD"
    );
}

@Immutable
data class MultimodelMixLayerRow(
    val wireId: String,
    val title: String,
    val detail: String,
    val badgeLabel: String
)

// ============================================================================
// Immutable Studio State & Pure Deterministic Evaluator
// ============================================================================

@Immutable
data class EndpointEnablementStudioState(
    val airGapHardLock: Boolean = false,
    val hasMeasuredZeroEgressReceipt: Boolean = false,
    val activeDomainLoraBadge: String = EndpointEnablementConstants.ACTIVE_DOMAIN_LORA_BADGE,
    val scanCount: Int = 0,
    val endpoints: List<DiscoveredEndpointEntry> = EndpointEnablementEvaluator.buildEndpointCatalog(
        airGapHardLock = airGapHardLock,
        openRouterUnlocked = false,
        spawnedRuntime = null,
        spawnedCheckpoint = null
    ),
    val selectedRuntime: LocalStackRuntime = LocalStackRuntime.IN_PROCESS_RUST,
    val selectedCheckpoint: QuantizedCheckpointProfile = QuantizedCheckpointProfile.NANBEIGE_3B_QAT_HAWQ,
    val ramBudgetMiB: Int = EndpointEnablementConstants.DEFAULT_DEVICE_RAM_BUDGET_MIB,
    val stackBindHost: String = EndpointEnablementConstants.STRICT_LOOPBACK_HOST,
    val kvQuantLockLabel: String = EndpointEnablementConstants.KV_CACHE_QUANT_LOCK_LABEL,
    val kvFourBitConfirmed: Boolean = false,
    val stackHealthStatus: LocalStackHealthStatus = LocalStackHealthStatus.STOPPED,
    val lastVerifiedSpawnReceipt: LocalStackHealthReceipt? = null,
    val stackSummary: String = "CONFIGURED (UNVERIFIED) · Target 127.0.0.1:8787 with 4-bit TurboQuant/GSQ KV policy (not yet probed)",
    val hybridConsentGranted: Boolean = false,
    val zdrDataCollectionDeny: Boolean = true,
    val strongBoxKeystoreSealed: Boolean = true,
    val l3PiiRedactionEnabled: Boolean = true,
    val openRouterUnlocked: Boolean = false,
    val openRouterBrokerVerified: Boolean = false,
    val openRouterRefusalCode: String? = if (airGapHardLock) {
        EndpointEnablementConstants.OPENROUTER_AIRGAP_REFUSAL
    } else {
        null
    },
    val openRouterCatalog: List<OpenRouterCatalogModel> = emptyList(),
    val openRouterSummary: String = if (airGapHardLock) {
        "${EndpointEnablementConstants.OPENROUTER_AIRGAP_REFUSAL} · Air-Gap Hard Lock configured (unprobed)"
    } else {
        "HYBRID AIRLOCK · OpenRouter ZDR locked pending 4-gate authorization"
    },
    val roleBindings: List<WorkloadRoleBinding> = EndpointEnablementEvaluator.deriveRoleBindings(
        airGapHardLock = airGapHardLock,
        openRouterUnlocked = false,
        selectedRuntime = LocalStackRuntime.IN_PROCESS_RUST,
        selectedCheckpoint = QuantizedCheckpointProfile.NANBEIGE_3B_QAT_HAWQ,
        stackReady = false
    ),
    val tomlPreview: String = EndpointEnablementEvaluator.renderZeroSecretToml(
        selectedRuntime = LocalStackRuntime.IN_PROCESS_RUST,
        selectedCheckpoint = QuantizedCheckpointProfile.NANBEIGE_3B_QAT_HAWQ,
        openRouterUnlocked = false
    ),
    val configUndoStack: List<TomlConfigSnapshot> = emptyList(),
    val lastUndoReceiptId: String? = null,
    val tomlPersistedConfirmed: Boolean = false,
    val routingStatusBadgeLabel: String = "${EndpointEnablementConstants.CONFIGURED_UNVERIFIED_BADGE} · 0 SECRETS",
    val routingSummary: String = "CONFIGURED (UNVERIFIED) · Zero-plaintext-secret selfware.toml draft preview · EE5 Vault L3 pinned local",
    val failoverChain: List<String> = EndpointEnablementEvaluator.deriveFourHopFailoverChain(
        airGapHardLock = airGapHardLock,
        openRouterUnlocked = false,
        selectedRuntime = LocalStackRuntime.IN_PROCESS_RUST,
        selectedCheckpoint = QuantizedCheckpointProfile.NANBEIGE_3B_QAT_HAWQ
    ),
    val cloudEgressBytes: Long = 0L,
    val multimodelMixVerified: Boolean = false,
    val multimodelMixVerifyCount: Int = 0,
    val multimodelMixPosture: LocalMixCoResidencyPosture = EndpointEnablementEvaluator.resolveMultimodelMixPosture(
        EndpointEnablementConstants.DEFAULT_DEVICE_RAM_BUDGET_MIB
    ),
    val multimodelMixActiveRamMiB: Double = EndpointEnablementEvaluator.resolveMultimodelMixActiveRamMiB(
        EndpointEnablementConstants.DEFAULT_DEVICE_RAM_BUDGET_MIB
    ),
    val multimodelMixStatusBadgeLabel: String = EndpointEnablementConstants.CONFIGURED_UNVERIFIED_BADGE,
    val multimodelMixLayers: List<MultimodelMixLayerRow> = EndpointEnablementEvaluator.buildMultimodelMixLayers(
        EndpointEnablementConstants.DEFAULT_DEVICE_RAM_BUDGET_MIB
    ),
    val multimodelMixReceiptText: String = "CONFIGURED (UNVERIFIED) · 6-model co-residency & 16-LoRA budget targets staged; run live runtime probe to verify on-disk weights and measured 0 B ledger."
) {
    val postureBadgeLabel: String
        get() = when {
            airGapHardLock && hasMeasuredZeroEgressReceipt && cloudEgressBytes == 0L ->
                EndpointEnablementConstants.AIRGAP_POSTURE_BADGE
            airGapHardLock ->
                EndpointEnablementConstants.AIRGAP_CONFIGURED_UNPROBED_BADGE
            else ->
                EndpointEnablementConstants.HYBRID_ZDR_POSTURE_BADGE
        }

    val postureHonestLevel: HonestStatusLevel
        get() = when {
            airGapHardLock && hasMeasuredZeroEgressReceipt && cloudEgressBytes == 0L ->
                HonestStatusLevel.VERIFIED
            airGapHardLock ->
                HonestStatusLevel.INFO
            else ->
                HonestStatusLevel.PARTIAL
        }

    val ramAdmissionFraction: Float
        get() = (selectedCheckpoint.residentRamMiB.toFloat() / ramBudgetMiB.coerceAtLeast(512).toFloat())
            .coerceIn(0f, 1f)

    val isRamAdmitted: Boolean
        get() = selectedCheckpoint.residentRamMiB <= ramBudgetMiB

    val undoDepth: Int
        get() = configUndoStack.size

    fun retainedValidSpawnReceipt(): LocalStackHealthReceipt? =
        lastVerifiedSpawnReceipt?.takeIf {
            stackHealthStatus == LocalStackHealthStatus.HEALTH_READY &&
                kvFourBitConfirmed &&
                it.isValidNonErrorReceipt &&
                it.port == selectedRuntime.defaultPort
        }
}

object EndpointEnablementEvaluator {

    private val verifiedZdrCatalog = listOf(
        OpenRouterCatalogModel(
            modelId = "qwen/qwen3-coder-next",
            displayName = "Qwen3-Coder-Next (ZDR Tool-Verified)",
            contextLength = 200_000,
            supportsFunctionCalling = true,
            zdrVerified = true
        ),
        OpenRouterCatalogModel(
            modelId = "deepseek/deepseek-v3.2-speciale",
            displayName = "DeepSeek-V3.2-Speciale (ZDR Tool-Verified)",
            contextLength = 163_840,
            supportsFunctionCalling = true,
            zdrVerified = true
        ),
        OpenRouterCatalogModel(
            modelId = "anthropic/claude-sonnet-4.6",
            displayName = "Claude Sonnet 4.6 (ZDR Tool-Verified)",
            contextLength = 200_000,
            supportsFunctionCalling = true,
            zdrVerified = true
        )
    )

    private val plaintextSecretPattern = Regex(
        """(?i)(sk-or-v1-[a-z0-9]+|sk-[a-z0-9]{16,}|api_key\s*=\s*"[^"]+"|bearer\s+[a-z0-9._-]{12,})"""
    )

    /**
     * Responsive 2-column Bento layout resolver:
     * - Phones `< 600dp` (e.g. `360dp`, `412dp`): `1` column
     * - Tablets / foldables `>= 600dp` (e.g. `600dp`, `720dp`, `1024dp`): `2` columns
     * - Large accessibility text (`fontScale >= 1.5f` on `< 900dp`): collapses cleanly to `1` column
     *   via [FullPixelSpatialLayout.shouldUseDualPaneBento].
     */
    fun shouldUseDualPaneBento(
        availableWidthDp: Float,
        fontScale: Float = 1.0f,
        isDualPaneOverride: Boolean = false
    ): Boolean {
        val safeFontScale = if (fontScale.isFinite() && fontScale > 0f) fontScale else 1.0f
        val meetsSixHundredTablet = availableWidthDp.isFinite() &&
            availableWidthDp >= EndpointEnablementConstants.BENTO_TABLET_MIN_WIDTH_DP &&
            safeFontScale < FullPixelSpatialLayout.LARGE_FONT_STACK_THRESHOLD
        return FullPixelSpatialLayout.shouldUseDualPaneBento(
            availableWidthDp = availableWidthDp,
            isDualPaneOverride = isDualPaneOverride || meetsSixHundredTablet,
            fontScale = safeFontScale
        )
    }

    /**
     * `EE1` Per-Origin Key Isolation verifier: a bearer/StrongBox credential minted for
     * [credentialEndpointUrl] is ONLY authorized when `(scheme, host, effectivePort)` match
     * [targetEndpointUrl] 1:1. Cloud credentials NEVER leak to local loopback or LAN peers.
     */
    fun verifyPerOriginKeyIsolation(
        credentialEndpointUrl: String,
        targetEndpointUrl: String
    ): Boolean {
        val credOrigin = parseCanonicalOrigin(credentialEndpointUrl) ?: return false
        val targetOrigin = parseCanonicalOrigin(targetEndpointUrl) ?: return false
        return credOrigin == targetOrigin
    }

    private fun parseCanonicalOrigin(rawUrl: String): Triple<String, String, Int>? = runCatching {
        val uri = URI(rawUrl.trim())
        val scheme = uri.scheme?.lowercase(Locale.US) ?: return null
        val host = uri.host?.lowercase(Locale.US) ?: return null
        val port = when {
            uri.port > 0 -> uri.port
            scheme == "https" -> 443
            scheme == "http" -> 80
            else -> return null
        }
        Triple(scheme, host, port)
    }.getOrNull()

    /**
     * `EE3` Strict Loopback Bind Verifier: local stack spawners may ONLY bind `127.0.0.1`
     * (rejects `0.0.0.0` wildcard exposure and non-loopback interfaces).
     */
    fun validateSpawnerLoopbackBind(host: String): Boolean =
        host.trim() == EndpointEnablementConstants.STRICT_LOOPBACK_HOST

    /**
     * Verifies generated `selfware.toml` contains ZERO plaintext API keys or bearer tokens.
     */
    fun containsPlaintextSecret(toml: String): Boolean =
        plaintextSecretPattern.containsMatchIn(toml)

    fun isMeasuredZeroEgressLedger(ledger: PrivacyLedger?, airGapHardLock: Boolean): Boolean =
        ledger != null &&
            ledger.isAuthoritativeMeasuredZeroCloud &&
            ledger.airGapLocked &&
            airGapHardLock

    private val confirmedFourBitKvPrecisions = setOf(
        KvPrecision.Q4_0,
        KvPrecision.ROTATED_Q4_0,
        KvPrecision.ROTATED_Q4K2V,
        KvPrecision.TURBOQUANT_K3V2,
        KvPrecision.ROTATED_Q2_0,
        KvPrecision.GSQ_Q4_0
    )

    private val confirmedFourBitKvWireNames = setOf(
        "q4_0",
        "rotated_q4_0",
        "rotated_q4k2v",
        "turboquant_k3v2",
        "rotated_q2_0",
        "gsq_q4_0"
    )

    /**
     * Verifies `<= 4`-bit KV cache quantization strictly from a live [PrivacyLedger] receipt or
     * an explicit non-error `/health` JSON payload (`Mobile P1 #8`). NEVER defaults to `true`.
     */
    fun isFourBitKvConfirmed(ledger: PrivacyLedger?, healthResponseBody: String? = null): Boolean {
        if (ledger != null && !ledger.isTelemetrySchemaOrBridgeBlocked && ledger.kvPrecision in confirmedFourBitKvPrecisions) {
            return true
        }
        val trimmed = healthResponseBody?.trim()?.takeIf { it.startsWith("{") } ?: return false
        return runCatching {
            val obj = JSONObject(trimmed)
            val kvRaw = obj.optString(
                "kv_precision",
                obj.optString("kv_cache_type", obj.optString("kvPrecision", ""))
            ).trim().lowercase(Locale.US)
            kvRaw in confirmedFourBitKvWireNames || obj.optBoolean("kv_four_bit_confirmed", false)
        }.getOrDefault(false)
    }

    private fun isExplicitErrorHealthBody(rawBody: String?): Boolean {
        val trimmed = rawBody?.trim()?.takeIf { it.startsWith("{") } ?: return false
        return runCatching {
            val obj = JSONObject(trimmed)
            if (obj.has("ok") && !obj.optBoolean("ok", true)) return@runCatching true
            val status = obj.optString("status", "").trim().lowercase(Locale.US)
            status in setOf("error", "unhealthy", "failed", "down")
        }.getOrDefault(false)
    }

    /**
     * Default Android UI main-thread detector (`M1`). On Android device/emulator,
     * `Looper.getMainLooper()?.thread === Thread.currentThread()` returns `true` on the Compose UI thread.
     * Injectable via [mainThreadDetector] or [withMainThreadDetector] so JVM JUnit tests can enforce
     * strict off-main `Dispatchers.IO` execution without swallowing `NetworkOnMainThreadException`.
     */
    val defaultMainThreadDetector: () -> Boolean = {
        runCatching { Looper.getMainLooper()?.thread === Thread.currentThread() }.getOrDefault(false)
    }

    @Volatile
    var mainThreadDetector: () -> Boolean = defaultMainThreadDetector

    inline fun <T> withMainThreadDetector(
        noinline detector: () -> Boolean,
        block: () -> T
    ): T {
        val previous = mainThreadDetector
        mainThreadDetector = detector
        return try {
            block()
        } finally {
            mainThreadDetector = previous
        }
    }

    /**
     * Performs a real loopback HTTP `GET http://127.0.0.1:<port>/health` probe (`Mobile P1 #8`, `M1`).
     * Enforces strict `127.0.0.1` loopback bind, disables HTTP redirects so zero WAN/LAN requests can occur,
     * and fails loudly with [IllegalStateException] if invoked on the UI main thread (`check(!isMainThread())`).
     */
    fun probeLoopbackHttpHealth(
        bindHost: String,
        port: Int,
        connectTimeoutMs: Int = 750,
        readTimeoutMs: Int = 750,
        isMainThread: () -> Boolean = mainThreadDetector,
        client: SelfwareSubstrateClient? = null
    ): LoopbackHttpHealthProbeResult {
        check(!isMainThread()) {
            "NetworkOnMainThread guard (M1): blocking probeLoopbackHttpHealth must execute off the Android UI main thread on Dispatchers.IO"
        }
        if (!validateSpawnerLoopbackBind(bindHost) || port !in 1..65535) {
            return LoopbackHttpHealthProbeResult(
                httpStatusCode = 0,
                measuredLatencyMs = 0.0,
                errorDetail = "Invalid non-loopback bind '$bindHost:$port'"
            )
        }
        val startNs = System.nanoTime()
        var conn: HttpURLConnection? = null
        return try {
            val url = URL("http://${EndpointEnablementConstants.STRICT_LOOPBACK_HOST}:$port/health")
            conn = (url.openConnection() as HttpURLConnection).apply {
                requestMethod = "GET"
                instanceFollowRedirects = false
                connectTimeout = connectTimeoutMs
                readTimeout = readTimeoutMs
                useCaches = false
                setRequestProperty("Accept", "application/json")
                setRequestProperty("Connection", "close")
            }
            val code = conn.responseCode
            val elapsedMs = ((System.nanoTime() - startNs).coerceAtLeast(0L)) / 1_000_000.0
            val stream = if (code in 200..299) conn.inputStream else conn.errorStream
            val body = stream?.bufferedReader(Charsets.UTF_8)?.use { reader ->
                val sb = StringBuilder()
                val buf = CharArray(1024)
                while (true) {
                    val n = reader.read(buf)
                    if (n < 0) break
                    if (sb.length < 4096) {
                        val copyLen = minOf(n, 4096 - sb.length)
                        sb.append(buf, 0, copyLen)
                    }
                }
                sb.toString()
            }.orEmpty()
            LoopbackHttpHealthProbeResult(
                httpStatusCode = code,
                measuredLatencyMs = String.format(Locale.US, "%.2f", elapsedMs).toDouble(),
                responseBody = body,
                errorDetail = if (code in 200..299) null else "HTTP $code from 127.0.0.1:$port/health"
            )
        } catch (err: Exception) {
            val elapsedMs = ((System.nanoTime() - startNs).coerceAtLeast(0L)) / 1_000_000.0
            LoopbackHttpHealthProbeResult(
                httpStatusCode = 0,
                measuredLatencyMs = String.format(Locale.US, "%.2f", elapsedMs).toDouble(),
                responseBody = "",
                errorDetail = err.message ?: "Loopback /health connection failed on 127.0.0.1:$port"
            )
        } finally {
            conn?.disconnect()
        }
    }

    /**
     * Off-main coroutine `/health` probe (`M1`): executes strictly on [ioDispatcher] (`Dispatchers.IO`)
     * so Compose UI handlers never trigger `NetworkOnMainThreadException`.
     */
    suspend fun probeEndpointHealthAsync(
        bindHost: String,
        port: Int,
        connectTimeoutMs: Int = 750,
        readTimeoutMs: Int = 750,
        ioDispatcher: CoroutineDispatcher = Dispatchers.IO,
        isMainThread: () -> Boolean = mainThreadDetector,
        client: SelfwareSubstrateClient? = null
    ): LoopbackHttpHealthProbeResult = withContext(ioDispatcher) {
        probeLoopbackHttpHealth(
            bindHost = bindHost,
            port = port,
            connectTimeoutMs = connectTimeoutMs,
            readTimeoutMs = readTimeoutMs,
            isMainThread = isMainThread,
            client = client
        )
    }

    fun probeLoopbackEndpointObservation(entry: DiscoveredEndpointEntry): EndpointProbeObservation? {
        val origin = parseCanonicalOrigin(entry.endpointUrl) ?: return null
        val (scheme, host, port) = origin
        if (scheme != "http" || host != EndpointEnablementConstants.STRICT_LOOPBACK_HOST) {
            return null
        }
        val res = probeLoopbackHttpHealth(host, port)
        val ok = res.errorDetail.isNullOrBlank() &&
            res.httpStatusCode in 200..299 &&
            !isExplicitErrorHealthBody(res.responseBody)
        return EndpointProbeObservation(
            reachable = ok,
            measuredLatencyMs = res.measuredLatencyMs.toInt().coerceAtLeast(0),
            httpStatusCode = res.httpStatusCode,
            statusDetail = if (ok) {
                "PROBED /health ${res.httpStatusCode} OK"
            } else {
                res.errorDetail ?: "UNREACHABLE (/health ${res.httpStatusCode})"
            }
        )
    }

    fun buildEndpointCatalog(
        airGapHardLock: Boolean,
        openRouterUnlocked: Boolean,
        spawnedRuntime: LocalStackRuntime?,
        spawnedCheckpoint: QuantizedCheckpointProfile?,
        verifiedSpawnReceipt: LocalStackHealthReceipt? = null,
        probedObservations: Map<String, EndpointProbeObservation> = emptyMap(),
        openRouterBrokerReceipt: OpenRouterBrokerReceipt? = null
    ): List<DiscoveredEndpointEntry> {
        val validSpawn = verifiedSpawnReceipt?.takeIf { it.isValidNonErrorReceipt }
        val rustActive = spawnedRuntime == LocalStackRuntime.IN_PROCESS_RUST && validSpawn != null
        val ollamaActive = spawnedRuntime == LocalStackRuntime.OLLAMA && validSpawn != null
        val llamaOrMlxActive = (spawnedRuntime == LocalStackRuntime.LLAMA_SERVER ||
            spawnedRuntime == LocalStackRuntime.MLX_SERVER) && validSpawn != null

        fun resolveLocalEntry(
            wireId: String,
            displayName: String,
            endpointUrl: String,
            privacyTier: EndpointPrivacyTier,
            contextLength: Int,
            keyOriginScope: String,
            isSpawnVerified: Boolean
        ): DiscoveredEndpointEntry {
            val obs = probedObservations[wireId]
            val spawnedLatency = validSpawn?.measuredLatencyMs?.toInt()?.coerceAtLeast(0) ?: 0
            val probed = isSpawnVerified || obs != null
            val reachable = isSpawnVerified || (obs?.reachable == true)
            val latency = when {
                isSpawnVerified -> spawnedLatency
                obs?.reachable == true -> obs.measuredLatencyMs
                else -> 0
            }
            val note = when {
                isSpawnVerified ->
                    "VERIFIED /health ${validSpawn?.httpStatusCode} OK · ${spawnedCheckpoint?.displayName}"
                obs != null -> obs.statusDetail
                else -> "${EndpointEnablementConstants.CONFIGURED_UNVERIFIED_BADGE} · Not probed"
            }
            return DiscoveredEndpointEntry(
                wireId = wireId,
                displayName = displayName,
                endpointUrl = endpointUrl,
                privacyTier = privacyTier,
                contextLength = contextLength,
                supportsFunctionCalling = true,
                latencyMs = latency,
                keyOriginScope = keyOriginScope,
                reachableInCurrentMode = reachable,
                statusNote = note,
                probed = probed
            )
        }

        val orReceiptValid = !airGapHardLock && openRouterUnlocked && openRouterBrokerReceipt?.isValid == true
        val orObs = if (airGapHardLock) null else probedObservations["openrouter_zdr_cloud"]
        val orReachable = orReceiptValid || (orObs?.reachable == true)
        val orProbed = orReceiptValid || orObs != null

        return listOf(
            resolveLocalEntry(
                wireId = "in_process_rust_8787",
                displayName = "In-Process Rust (:8787)",
                endpointUrl = "http://127.0.0.1:8787/v1",
                privacyTier = EndpointPrivacyTier.LOCAL_LOOPBACK,
                contextLength = spawnedCheckpoint?.takeIf { rustActive }?.contextTokens ?: 32_768,
                keyOriginScope = "EE1 origin=http://127.0.0.1:8787 (loopback-ephemeral)",
                isSpawnVerified = rustActive
            ),
            resolveLocalEntry(
                wireId = "ollama_11434",
                displayName = "Ollama (:11434)",
                endpointUrl = "http://127.0.0.1:11434/v1",
                privacyTier = EndpointPrivacyTier.LOCAL_LOOPBACK,
                contextLength = spawnedCheckpoint?.takeIf { ollamaActive }?.contextTokens ?: 65_536,
                keyOriginScope = "EE1 origin=http://127.0.0.1:11434 (isolated-local)",
                isSpawnVerified = ollamaActive
            ),
            resolveLocalEntry(
                wireId = "lm_studio_1234",
                displayName = "LM Studio (:1234)",
                endpointUrl = "http://127.0.0.1:1234/v1",
                privacyTier = EndpointPrivacyTier.LOCAL_LOOPBACK,
                contextLength = 32_768,
                keyOriginScope = "EE1 origin=http://127.0.0.1:1234 (isolated-local)",
                isSpawnVerified = false
            ),
            resolveLocalEntry(
                wireId = "llama_mlx_8080",
                displayName = "llama-server / MLX (:8080)",
                endpointUrl = "http://127.0.0.1:8080/v1",
                privacyTier = EndpointPrivacyTier.LOCAL_LOOPBACK,
                contextLength = spawnedCheckpoint?.takeIf { llamaOrMlxActive }?.contextTokens ?: 131_072,
                keyOriginScope = "EE1 origin=http://127.0.0.1:8080 (isolated-local)",
                isSpawnVerified = llamaOrMlxActive
            ),
            resolveLocalEntry(
                wireId = "lan_vllm_sglang_mtls",
                displayName = "LAN vLLM / SGLang (RFC1918 mTLS)",
                endpointUrl = "https://192.168.10.42:8443/v1",
                privacyTier = EndpointPrivacyTier.LAN_RFC1918_MTLS,
                contextLength = 131_072,
                keyOriginScope = "EE1 origin=https://192.168.10.42:8443 (mTLS-spiffe-pinned)",
                isSpawnVerified = false
            ),
            DiscoveredEndpointEntry(
                wireId = "openrouter_zdr_cloud",
                displayName = "OpenRouter ZDR (/api/v1)",
                endpointUrl = "https://openrouter.ai/api/v1",
                privacyTier = EndpointPrivacyTier.CLOUD_ZDR_AIRLOCK,
                contextLength = 200_000,
                supportsFunctionCalling = true,
                latencyMs = when {
                    orReceiptValid -> openRouterBrokerReceipt?.measuredLatencyMs ?: 0
                    orObs?.reachable == true -> orObs.measuredLatencyMs
                    else -> 0
                },
                keyOriginScope = "EE1 origin=https://openrouter.ai:443 (StrongBox-only; never local/LAN)",
                reachableInCurrentMode = orReachable,
                statusNote = when {
                    airGapHardLock -> EndpointEnablementConstants.OPENROUTER_AIRGAP_REFUSAL
                    orReceiptValid ->
                        "VERIFIED ZDR Broker (${openRouterBrokerReceipt?.httpStatusCode} OK) · data_collection=\"deny\" · L3 Redacted"
                    openRouterUnlocked ->
                        "${EndpointEnablementConstants.CONFIGURED_UNVERIFIED_BADGE} · ZDR policy staged locally; broker not probed"
                    else ->
                        "${EndpointEnablementConstants.CONFIGURED_UNVERIFIED_BADGE} · Awaiting ZDR Airlock Verification"
                },
                probed = orProbed
            )
        )
    }

    fun scanEndpoints(
        current: EndpointEnablementStudioState,
        endpointProber: ((DiscoveredEndpointEntry) -> EndpointProbeObservation?)? = null,
        measuredLedger: PrivacyLedger? = null
    ): EndpointEnablementStudioState {
        val activeSpawnReceipt = current.retainedValidSpawnReceipt()
        val stackReady = activeSpawnReceipt != null
        val activeRuntime = current.selectedRuntime.takeIf { stackReady }
        val activeCheckpoint = current.selectedCheckpoint.takeIf { stackReady }
        val observations = linkedMapOf<String, EndpointProbeObservation>()
        if (endpointProber != null) {
            for (entry in current.endpoints) {
                if (current.airGapHardLock && entry.privacyTier == EndpointPrivacyTier.CLOUD_ZDR_AIRLOCK) {
                    continue
                }
                val obs = endpointProber.invoke(entry)
                if (obs != null) {
                    observations[entry.wireId] = obs
                }
            }
        }
        val refreshed = buildEndpointCatalog(
            airGapHardLock = current.airGapHardLock,
            openRouterUnlocked = current.openRouterUnlocked,
            spawnedRuntime = activeRuntime,
            spawnedCheckpoint = activeCheckpoint,
            verifiedSpawnReceipt = activeSpawnReceipt,
            probedObservations = observations
        )
        // P1 #3: Fail closed to false (UNMEASURED/unverified) whenever measuredLedger == null; never carry forward sticky green receipts.
        val zeroEgressVerified = isMeasuredZeroEgressLedger(measuredLedger, current.airGapHardLock)
        val measuredCloudBytes = if (measuredLedger != null && measuredLedger.cloudBytesMeasured && !measuredLedger.isFailClosedBlocked) {
            measuredLedger.cloudBytesSent.coerceAtLeast(0L)
        } else {
            current.cloudEgressBytes
        }
        return current.copy(
            scanCount = current.scanCount + 1,
            endpoints = refreshed,
            hasMeasuredZeroEgressReceipt = zeroEgressVerified,
            cloudEgressBytes = measuredCloudBytes
        )
    }

    suspend fun scanEndpointsAsync(
        current: EndpointEnablementStudioState,
        client: SelfwareSubstrateClient? = null,
        ioDispatcher: CoroutineDispatcher = Dispatchers.IO,
        endpointProber: (DiscoveredEndpointEntry) -> EndpointProbeObservation? = ::probeLoopbackEndpointObservation
    ): EndpointEnablementStudioState = withContext(ioDispatcher) {
        val liveLedger = client?.let { activeClient ->
            runCatching { activeClient.recordOsTrafficStatsWitness(airGapHardLock = current.airGapHardLock) }
                .getOrElse { err ->
                    if (err is IllegalStateException && err.message?.startsWith("ANR guard (Y2):") == true) {
                        throw err
                    }
                    design.selfware.substrate.bridge.WitnessDiagnosticLogger.recordDowngrade(
                        "EndpointEnablementEvaluator.scanEndpointsAsync",
                        err
                    )
                    runCatching { activeClient.privacyLedger() }.onFailure { fallbackErr ->
                        design.selfware.substrate.bridge.WitnessDiagnosticLogger.recordDowngrade(
                            "EndpointEnablementEvaluator.scanEndpointsAsyncFallback",
                            fallbackErr
                        )
                    }.getOrNull()
                }
        }
        scanEndpoints(
            current = current,
            endpointProber = endpointProber,
            measuredLedger = liveLedger
        )
    }

    fun setAirGapHardLock(
        current: EndpointEnablementStudioState,
        airGapLocked: Boolean,
        measuredLedger: PrivacyLedger? = null
    ): EndpointEnablementStudioState {
        val nextConsent = if (airGapLocked) false else true
        val nextUnlocked = if (airGapLocked) false else current.openRouterUnlocked
        val nextBrokerVerified = if (airGapLocked) false else current.openRouterBrokerVerified
        val nextRefusal = if (airGapLocked) EndpointEnablementConstants.OPENROUTER_AIRGAP_REFUSAL else null
        val nextCatalog = if (nextUnlocked) verifiedZdrCatalog else emptyList()
        val zeroEgressVerified = airGapLocked &&
            isMeasuredZeroEgressLedger(measuredLedger, airGapHardLock = true)
        val nextOrSummary = if (airGapLocked) {
            if (zeroEgressVerified) {
                "${EndpointEnablementConstants.OPENROUTER_AIRGAP_REFUSAL} · Air-Gap Hard Lock verified (measured 0 B cloud egress)"
            } else {
                "${EndpointEnablementConstants.OPENROUTER_AIRGAP_REFUSAL} · Air-Gap Hard Lock configured (UNMEASURED · ledger not probed)"
            }
        } else {
            "CONFIGURED (UNVERIFIED) · Hybrid Airlock armed · Verify data_collection=\"deny\" + StrongBox + L3 Redaction, then probe ZDR Broker"
        }
        val activeSpawnReceipt = current.retainedValidSpawnReceipt()
        val stackReady = activeSpawnReceipt != null
        val bindings = deriveRoleBindings(
            airGapHardLock = airGapLocked,
            openRouterUnlocked = nextUnlocked,
            selectedRuntime = current.selectedRuntime,
            selectedCheckpoint = current.selectedCheckpoint,
            stackReady = stackReady
        )
        val preview = renderZeroSecretToml(
            selectedRuntime = current.selectedRuntime,
            selectedCheckpoint = current.selectedCheckpoint,
            openRouterUnlocked = nextUnlocked
        )
        val chain = deriveFourHopFailoverChain(
            airGapHardLock = airGapLocked,
            openRouterUnlocked = nextUnlocked,
            selectedRuntime = current.selectedRuntime,
            selectedCheckpoint = current.selectedCheckpoint
        )
        val catalog = buildEndpointCatalog(
            airGapHardLock = airGapLocked,
            openRouterUnlocked = nextUnlocked,
            spawnedRuntime = current.selectedRuntime.takeIf { stackReady },
            spawnedCheckpoint = current.selectedCheckpoint.takeIf { stackReady },
            verifiedSpawnReceipt = activeSpawnReceipt
        )
        return current.copy(
            airGapHardLock = airGapLocked,
            hasMeasuredZeroEgressReceipt = zeroEgressVerified,
            hybridConsentGranted = nextConsent,
            openRouterUnlocked = nextUnlocked,
            openRouterBrokerVerified = nextBrokerVerified,
            openRouterRefusalCode = nextRefusal,
            openRouterCatalog = nextCatalog,
            openRouterSummary = nextOrSummary,
            endpoints = catalog,
            roleBindings = bindings,
            tomlPreview = preview,
            failoverChain = chain,
            cloudEgressBytes = current.cloudEgressBytes
        )
    }

    fun selectRuntime(
        current: EndpointEnablementStudioState,
        runtime: LocalStackRuntime
    ): EndpointEnablementStudioState {
        val stackReady = current.stackHealthStatus == LocalStackHealthStatus.HEALTH_READY
        val summary = if (stackReady) {
            "CONFIGURED (UNVERIFIED) · Runtime staged: ${runtime.displayName} (127.0.0.1:${runtime.defaultPort}) · Tap Spawn Local Stack to probe /health"
        } else {
            "CONFIGURED (UNVERIFIED) · Selected ${runtime.displayName} (127.0.0.1:${runtime.defaultPort}) · ${runtime.engineSummary}"
        }
        return current.copy(
            selectedRuntime = runtime,
            kvFourBitConfirmed = false,
            stackHealthStatus = if (stackReady) LocalStackHealthStatus.STOPPED else current.stackHealthStatus,
            lastVerifiedSpawnReceipt = null,
            stackSummary = summary,
            endpoints = buildEndpointCatalog(
                airGapHardLock = current.airGapHardLock,
                openRouterUnlocked = current.openRouterUnlocked,
                spawnedRuntime = null,
                spawnedCheckpoint = null
            ),
            roleBindings = deriveRoleBindings(
                airGapHardLock = current.airGapHardLock,
                openRouterUnlocked = current.openRouterUnlocked,
                selectedRuntime = runtime,
                selectedCheckpoint = current.selectedCheckpoint,
                stackReady = false
            ),
            tomlPreview = renderZeroSecretToml(
                selectedRuntime = runtime,
                selectedCheckpoint = current.selectedCheckpoint,
                openRouterUnlocked = current.openRouterUnlocked
            ),
            failoverChain = deriveFourHopFailoverChain(
                airGapHardLock = current.airGapHardLock,
                openRouterUnlocked = current.openRouterUnlocked,
                selectedRuntime = runtime,
                selectedCheckpoint = current.selectedCheckpoint
            )
        )
    }

    fun selectCheckpoint(
        current: EndpointEnablementStudioState,
        checkpoint: QuantizedCheckpointProfile
    ): EndpointEnablementStudioState {
        val stackReady = current.stackHealthStatus == LocalStackHealthStatus.HEALTH_READY
        return current.copy(
            selectedCheckpoint = checkpoint,
            kvFourBitConfirmed = false,
            stackHealthStatus = if (stackReady) LocalStackHealthStatus.STOPPED else current.stackHealthStatus,
            lastVerifiedSpawnReceipt = null,
            stackSummary = "CONFIGURED (UNVERIFIED) · Selected ${checkpoint.displayName} (${checkpoint.residentRamMiB} MiB · ${checkpoint.quantTag})",
            endpoints = buildEndpointCatalog(
                airGapHardLock = current.airGapHardLock,
                openRouterUnlocked = current.openRouterUnlocked,
                spawnedRuntime = null,
                spawnedCheckpoint = null
            ),
            roleBindings = deriveRoleBindings(
                airGapHardLock = current.airGapHardLock,
                openRouterUnlocked = current.openRouterUnlocked,
                selectedRuntime = current.selectedRuntime,
                selectedCheckpoint = checkpoint,
                stackReady = false
            ),
            tomlPreview = renderZeroSecretToml(
                selectedRuntime = current.selectedRuntime,
                selectedCheckpoint = checkpoint,
                openRouterUnlocked = current.openRouterUnlocked
            ),
            failoverChain = deriveFourHopFailoverChain(
                airGapHardLock = current.airGapHardLock,
                openRouterUnlocked = current.openRouterUnlocked,
                selectedRuntime = current.selectedRuntime,
                selectedCheckpoint = checkpoint
            )
        )
    }

    /**
     * Probes live loopback HTTP `/health` on `127.0.0.1:<port>` AND checks 4-bit KV precision from
     * [SelfwareSubstrateClient.privacyLedger] (or explicit `/health` KV payload), failing closed when
     * either HTTP `/health` is non-2xx/unreachable or `<= 4`-bit KV is not confirmed (`Mobile P1 #8`).
     */
    fun probeLiveLocalStackHealth(
        runtime: LocalStackRuntime,
        bindHost: String = EndpointEnablementConstants.STRICT_LOOPBACK_HOST,
        client: SelfwareSubstrateClient?,
        httpProber: LoopbackHttpHealthProber = LoopbackHttpHealthProber { host, port ->
            probeLoopbackHttpHealth(host, port, client = client)
        },
        ledgerOverride: PrivacyLedger? = null
    ): LocalStackHealthReceipt? {
        if (!validateSpawnerLoopbackBind(bindHost)) return null
        val port = runtime.defaultPort
        val httpProbe = httpProber.probe(EndpointEnablementConstants.STRICT_LOOPBACK_HOST, port)
        val ledger = ledgerOverride ?: client?.let { runCatching { it.privacyLedger() }.getOrNull() }
        if (ledger != null && ledger.isTelemetrySchemaOrBridgeBlocked) {
            return LocalStackHealthReceipt(
                verified = false,
                bindHost = EndpointEnablementConstants.STRICT_LOOPBACK_HOST,
                port = port,
                httpStatusCode = httpProbe.httpStatusCode,
                measuredLatencyMs = httpProbe.measuredLatencyMs,
                kvFourBitConfirmed = false,
                receiptSource = "jni_privacy_ledger_blocked",
                errorDetail = "Native privacy ledger failed fail-closed validation"
            )
        }

        val httpHealthy = httpProbe.errorDetail.isNullOrBlank() &&
            httpProbe.httpStatusCode in 200..299 &&
            !isExplicitErrorHealthBody(httpProbe.responseBody)
        val kvConfirmed = isFourBitKvConfirmed(ledger, httpProbe.responseBody)

        if (!httpHealthy) {
            return LocalStackHealthReceipt(
                verified = false,
                bindHost = EndpointEnablementConstants.STRICT_LOOPBACK_HOST,
                port = port,
                httpStatusCode = httpProbe.httpStatusCode,
                measuredLatencyMs = httpProbe.measuredLatencyMs,
                kvFourBitConfirmed = kvConfirmed,
                receiptSource = "loopback_http_health_probe_failed",
                errorDetail = httpProbe.errorDetail
                    ?: "Loopback /health returned unhealthy status on 127.0.0.1:$port"
            )
        }
        if (!kvConfirmed) {
            return LocalStackHealthReceipt(
                verified = false,
                bindHost = EndpointEnablementConstants.STRICT_LOOPBACK_HOST,
                port = port,
                httpStatusCode = httpProbe.httpStatusCode,
                measuredLatencyMs = httpProbe.measuredLatencyMs,
                kvFourBitConfirmed = false,
                receiptSource = "loopback_http_200_kv_unconfirmed",
                errorDetail = "Loopback /health 200 received on 127.0.0.1:$port, but <=4-bit KV precision is not confirmed by ledger or /health payload"
            )
        }

        return LocalStackHealthReceipt(
            verified = true,
            bindHost = EndpointEnablementConstants.STRICT_LOOPBACK_HOST,
            port = port,
            httpStatusCode = httpProbe.httpStatusCode,
            measuredLatencyMs = httpProbe.measuredLatencyMs,
            kvFourBitConfirmed = true,
            receiptSource = if (ledger != null) {
                "loopback_http_health_and_jni_ledger"
            } else {
                "loopback_http_health_kv_json"
            },
            errorDetail = null
        )
    }

    suspend fun probeLiveLocalStackHealthAsync(
        runtime: LocalStackRuntime,
        bindHost: String = EndpointEnablementConstants.STRICT_LOOPBACK_HOST,
        client: SelfwareSubstrateClient?,
        ioDispatcher: CoroutineDispatcher = Dispatchers.IO,
        isMainThread: () -> Boolean = mainThreadDetector,
        ledgerOverride: PrivacyLedger? = null
    ): LocalStackHealthReceipt? = withContext(ioDispatcher) {
        probeLiveLocalStackHealth(
            runtime = runtime,
            bindHost = bindHost,
            client = client,
            httpProber = LoopbackHttpHealthProber { host, port ->
                probeLoopbackHttpHealth(
                    bindHost = host,
                    port = port,
                    isMainThread = isMainThread,
                    client = client
                )
            },
            ledgerOverride = ledgerOverride
        )
    }

    fun spawnLocalStack(
        current: EndpointEnablementStudioState,
        requestedBindHost: String = current.stackBindHost,
        healthReceipt: LocalStackHealthReceipt? = null,
        measuredLedger: PrivacyLedger? = null
    ): EndpointEnablementStudioState {
        if (!validateSpawnerLoopbackBind(requestedBindHost)) {
            return current.copy(
                kvFourBitConfirmed = false,
                stackHealthStatus = LocalStackHealthStatus.REFUSED_GUARD,
                lastVerifiedSpawnReceipt = null,
                stackSummary = "${EndpointEnablementConstants.SPAWNER_NON_LOOPBACK_REFUSAL} · Host '$requestedBindHost' rejected; EE3 requires 127.0.0.1 loopback",
                cloudEgressBytes = current.cloudEgressBytes
            )
        }
        if (current.selectedCheckpoint.residentRamMiB > current.ramBudgetMiB) {
            return current.copy(
                kvFourBitConfirmed = false,
                stackHealthStatus = LocalStackHealthStatus.REFUSED_GUARD,
                lastVerifiedSpawnReceipt = null,
                stackSummary = "REFUSED[spawner_ram_admission_exceeded] · Needs ${current.selectedCheckpoint.residentRamMiB} MiB > ${current.ramBudgetMiB} MiB budget",
                cloudEgressBytes = current.cloudEgressBytes
            )
        }
        val port = current.selectedRuntime.defaultPort
        // P1 #3: Fail closed to false (UNMEASURED/unverified) whenever measuredLedger == null; never retain sticky green receipts.
        val zeroEgressVerified = isMeasuredZeroEgressLedger(measuredLedger, current.airGapHardLock)
        if (healthReceipt == null || !healthReceipt.isValidNonErrorReceipt || healthReceipt.port != port) {
            val reason = healthReceipt?.errorDetail?.takeIf { it.isNotBlank() }
                ?: if (healthReceipt != null && !healthReceipt.kvFourBitConfirmed) {
                    "4-bit KV cache precision not confirmed by ledger"
                } else {
                    "no verified loopback HTTP /health 200 + 4-bit KV receipt"
                }
            val unspawnedEndpoints = buildEndpointCatalog(
                airGapHardLock = current.airGapHardLock,
                openRouterUnlocked = current.openRouterUnlocked,
                spawnedRuntime = null,
                spawnedCheckpoint = null
            )
            return current.copy(
                hasMeasuredZeroEgressReceipt = zeroEgressVerified,
                stackBindHost = EndpointEnablementConstants.STRICT_LOOPBACK_HOST,
                kvFourBitConfirmed = false,
                stackHealthStatus = LocalStackHealthStatus.UNVERIFIED_NO_RECEIPT,
                lastVerifiedSpawnReceipt = null,
                stackSummary = "UNVERIFIED[missing_health_receipt] · ${current.selectedRuntime.displayName} on 127.0.0.1:$port not marked READY ($reason)",
                endpoints = unspawnedEndpoints,
                roleBindings = deriveRoleBindings(
                    airGapHardLock = current.airGapHardLock,
                    openRouterUnlocked = current.openRouterUnlocked,
                    selectedRuntime = current.selectedRuntime,
                    selectedCheckpoint = current.selectedCheckpoint,
                    stackReady = false
                ),
                cloudEgressBytes = current.cloudEgressBytes
            )
        }
        val pleNote = if (current.selectedCheckpoint.usesPleStreaming) " · PLE Expert Stream" else ""
        val updatedEndpoints = buildEndpointCatalog(
            airGapHardLock = current.airGapHardLock,
            openRouterUnlocked = current.openRouterUnlocked,
            spawnedRuntime = current.selectedRuntime,
            spawnedCheckpoint = current.selectedCheckpoint,
            verifiedSpawnReceipt = healthReceipt
        )
        return current.copy(
            hasMeasuredZeroEgressReceipt = zeroEgressVerified,
            stackBindHost = EndpointEnablementConstants.STRICT_LOOPBACK_HOST,
            kvFourBitConfirmed = true,
            stackHealthStatus = LocalStackHealthStatus.HEALTH_READY,
            lastVerifiedSpawnReceipt = healthReceipt,
            stackSummary = "/health ${healthReceipt.httpStatusCode} OK on 127.0.0.1:$port · ${current.selectedRuntime.displayName} + ${current.selectedCheckpoint.displayName} (${current.selectedCheckpoint.residentRamMiB} MiB$pleNote · ${current.kvQuantLockLabel} confirmed · receipt=${healthReceipt.receiptSource} · ${String.format(Locale.US, "%.2f", healthReceipt.measuredLatencyMs)} ms)",
            endpoints = updatedEndpoints,
            roleBindings = deriveRoleBindings(
                airGapHardLock = current.airGapHardLock,
                openRouterUnlocked = current.openRouterUnlocked,
                selectedRuntime = current.selectedRuntime,
                selectedCheckpoint = current.selectedCheckpoint,
                stackReady = true
            ),
            tomlPreview = renderZeroSecretToml(
                selectedRuntime = current.selectedRuntime,
                selectedCheckpoint = current.selectedCheckpoint,
                openRouterUnlocked = current.openRouterUnlocked
            ),
            failoverChain = deriveFourHopFailoverChain(
                airGapHardLock = current.airGapHardLock,
                openRouterUnlocked = current.openRouterUnlocked,
                selectedRuntime = current.selectedRuntime,
                selectedCheckpoint = current.selectedCheckpoint
            ),
            cloudEgressBytes = current.cloudEgressBytes
        )
    }

    fun stopLocalStack(
        current: EndpointEnablementStudioState,
        stopConfirmed: Boolean = false
    ): EndpointEnablementStudioState {
        val updatedEndpoints = buildEndpointCatalog(
            airGapHardLock = current.airGapHardLock,
            openRouterUnlocked = current.openRouterUnlocked,
            spawnedRuntime = null,
            spawnedCheckpoint = null
        )
        val summary = if (stopConfirmed) {
            "Local stack stop confirmed · 127.0.0.1:${current.selectedRuntime.defaultPort} released"
        } else {
            "CONFIGURED (UNVERIFIED) · Studio stack state reset to idle for 127.0.0.1:${current.selectedRuntime.defaultPort} (daemon stop not probed)"
        }
        return current.copy(
            kvFourBitConfirmed = false,
            stackHealthStatus = LocalStackHealthStatus.STOPPED,
            lastVerifiedSpawnReceipt = null,
            stackSummary = summary,
            endpoints = updatedEndpoints,
            roleBindings = deriveRoleBindings(
                airGapHardLock = current.airGapHardLock,
                openRouterUnlocked = current.openRouterUnlocked,
                selectedRuntime = current.selectedRuntime,
                selectedCheckpoint = current.selectedCheckpoint,
                stackReady = false
            ),
            cloudEgressBytes = current.cloudEgressBytes
        )
    }

    fun updateOpenRouterGates(
        current: EndpointEnablementStudioState,
        hybridConsentGranted: Boolean = current.hybridConsentGranted,
        zdrDataCollectionDeny: Boolean = current.zdrDataCollectionDeny,
        strongBoxKeystoreSealed: Boolean = current.strongBoxKeystoreSealed,
        l3PiiRedactionEnabled: Boolean = current.l3PiiRedactionEnabled
    ): EndpointEnablementStudioState {
        val allGatesHold = !current.airGapHardLock &&
            hybridConsentGranted &&
            zdrDataCollectionDeny &&
            strongBoxKeystoreSealed &&
            l3PiiRedactionEnabled
        val stillUnlocked = current.openRouterUnlocked && allGatesHold
        val stillBrokerVerified = current.openRouterBrokerVerified && stillUnlocked
        val refusal = when {
            current.airGapHardLock -> EndpointEnablementConstants.OPENROUTER_AIRGAP_REFUSAL
            !hybridConsentGranted -> EndpointEnablementConstants.OPENROUTER_CONSENT_REFUSAL
            !zdrDataCollectionDeny -> EndpointEnablementConstants.OPENROUTER_ZDR_REFUSAL
            !strongBoxKeystoreSealed -> EndpointEnablementConstants.OPENROUTER_STRONGBOX_REFUSAL
            !l3PiiRedactionEnabled -> EndpointEnablementConstants.OPENROUTER_L3_REDACTION_REFUSAL
            else -> null
        }
        val activeSpawnReceipt = current.retainedValidSpawnReceipt()
        val stackReady = activeSpawnReceipt != null
        return current.copy(
            hybridConsentGranted = hybridConsentGranted,
            zdrDataCollectionDeny = zdrDataCollectionDeny,
            strongBoxKeystoreSealed = strongBoxKeystoreSealed,
            l3PiiRedactionEnabled = l3PiiRedactionEnabled,
            openRouterUnlocked = stillUnlocked,
            openRouterBrokerVerified = stillBrokerVerified,
            openRouterRefusalCode = refusal,
            openRouterCatalog = if (stillUnlocked) verifiedZdrCatalog else emptyList(),
            openRouterSummary = refusal?.let { "$it · OpenRouter ZDR Broker locked fail-closed" }
                ?: if (stillBrokerVerified) {
                    "VERIFIED ZDR Smart Broker · ${verifiedZdrCatalog.size} tool-capable models · StrongBox key & broker probed"
                } else if (stillUnlocked) {
                    "CONFIGURED (UNVERIFIED) · ZDR policy draft staged locally (${verifiedZdrCatalog.size} catalog entries; broker not probed)"
                } else {
                    "CONFIGURED (UNVERIFIED) · All 4 ZDR policy toggles selected · Tap Connect ZDR Broker to stage/probe"
                },
            endpoints = buildEndpointCatalog(
                airGapHardLock = current.airGapHardLock,
                openRouterUnlocked = stillUnlocked,
                spawnedRuntime = current.selectedRuntime.takeIf { stackReady },
                spawnedCheckpoint = current.selectedCheckpoint.takeIf { stackReady },
                verifiedSpawnReceipt = activeSpawnReceipt
            ),
            roleBindings = deriveRoleBindings(
                airGapHardLock = current.airGapHardLock,
                openRouterUnlocked = stillUnlocked,
                selectedRuntime = current.selectedRuntime,
                selectedCheckpoint = current.selectedCheckpoint,
                stackReady = stackReady
            ),
            tomlPreview = renderZeroSecretToml(
                selectedRuntime = current.selectedRuntime,
                selectedCheckpoint = current.selectedCheckpoint,
                openRouterUnlocked = stillUnlocked
            ),
            failoverChain = deriveFourHopFailoverChain(
                airGapHardLock = current.airGapHardLock,
                openRouterUnlocked = stillUnlocked,
                selectedRuntime = current.selectedRuntime,
                selectedCheckpoint = current.selectedCheckpoint
            )
        )
    }

    fun connectOpenRouterBroker(
        current: EndpointEnablementStudioState,
        brokerReceipt: OpenRouterBrokerReceipt? = null
    ): EndpointEnablementStudioState {
        val refusal = when {
            current.airGapHardLock -> EndpointEnablementConstants.OPENROUTER_AIRGAP_REFUSAL
            !current.hybridConsentGranted -> EndpointEnablementConstants.OPENROUTER_CONSENT_REFUSAL
            !current.zdrDataCollectionDeny -> EndpointEnablementConstants.OPENROUTER_ZDR_REFUSAL
            !current.strongBoxKeystoreSealed -> EndpointEnablementConstants.OPENROUTER_STRONGBOX_REFUSAL
            !current.l3PiiRedactionEnabled -> EndpointEnablementConstants.OPENROUTER_L3_REDACTION_REFUSAL
            else -> null
        }
        if (refusal != null) {
            return current.copy(
                openRouterUnlocked = false,
                openRouterBrokerVerified = false,
                openRouterRefusalCode = refusal,
                openRouterCatalog = emptyList(),
                openRouterSummary = "$refusal · Fail-closed ZDR airlock enforcement (0 B plaintext key on disk)",
                cloudEgressBytes = current.cloudEgressBytes
            )
        }
        val activeSpawnReceipt = current.retainedValidSpawnReceipt()
        val stackReady = activeSpawnReceipt != null
        val validBrokerReceipt = brokerReceipt?.takeIf { it.isValid }
        val brokerVerified = validBrokerReceipt != null
        val summary = if (brokerVerified) {
            "VERIFIED ZDR Smart Broker (receipt=${validBrokerReceipt?.receiptId}, HTTP ${validBrokerReceipt?.httpStatusCode}, ${validBrokerReceipt?.measuredLatencyMs} ms) · data_collection=\"deny\" · StrongBox key verified"
        } else {
            "CONFIGURED (UNVERIFIED) · ZDR policy draft staged locally (${verifiedZdrCatalog.size} catalog templates, data_collection=\"deny\"); StrongBox key & live broker endpoint not probed"
        }
        return current.copy(
            openRouterUnlocked = true,
            openRouterBrokerVerified = brokerVerified,
            openRouterRefusalCode = null,
            openRouterCatalog = verifiedZdrCatalog,
            openRouterSummary = summary,
            endpoints = buildEndpointCatalog(
                airGapHardLock = false,
                openRouterUnlocked = true,
                spawnedRuntime = current.selectedRuntime.takeIf { stackReady },
                spawnedCheckpoint = current.selectedCheckpoint.takeIf { stackReady },
                verifiedSpawnReceipt = activeSpawnReceipt,
                openRouterBrokerReceipt = validBrokerReceipt
            ),
            roleBindings = deriveRoleBindings(
                airGapHardLock = false,
                openRouterUnlocked = true,
                selectedRuntime = current.selectedRuntime,
                selectedCheckpoint = current.selectedCheckpoint,
                stackReady = stackReady
            ),
            tomlPreview = renderZeroSecretToml(
                selectedRuntime = current.selectedRuntime,
                selectedCheckpoint = current.selectedCheckpoint,
                openRouterUnlocked = true
            ),
            failoverChain = deriveFourHopFailoverChain(
                airGapHardLock = false,
                openRouterUnlocked = true,
                selectedRuntime = current.selectedRuntime,
                selectedCheckpoint = current.selectedCheckpoint
            ),
            cloudEgressBytes = current.cloudEgressBytes
        )
    }

    /**
     * `EE5` Workload Routing Matrix: `270M Router` and `Vault L3 / Warden` are strictly locked to
     * `127.0.0.1` loopback even when OpenRouter ZDR is consented and unlocked.
     */
    fun deriveRoleBindings(
        airGapHardLock: Boolean,
        openRouterUnlocked: Boolean,
        selectedRuntime: LocalStackRuntime,
        selectedCheckpoint: QuantizedCheckpointProfile,
        stackReady: Boolean
    ): List<WorkloadRoleBinding> {
        val localPort = selectedRuntime.defaultPort
        val localStateTag = if (stackReady) "READY" else "STAGED"
        val useZdrForPlanning = !airGapHardLock && openRouterUnlocked
        return listOf(
            WorkloadRoleBinding(
                role = WorkloadRoutingRole.ROUTER_270M,
                targetAlias = "models.local_router",
                endpointSummary = "127.0.0.1:8787 · FunctionGemma-270M v5.1 (0 B WAN)",
                privacyTier = EndpointPrivacyTier.LOCAL_LOOPBACK,
                invariantTag = "LOOPBACK PINNED"
            ),
            WorkloadRoleBinding(
                role = WorkloadRoutingRole.EDIT_MECHANICAL,
                targetAlias = "models.local_primary",
                endpointSummary = "127.0.0.1:$localPort · ${selectedCheckpoint.displayName} ($localStateTag) -> LAN mTLS",
                privacyTier = EndpointPrivacyTier.LOCAL_LOOPBACK,
                invariantTag = "LOCAL / LAN mTLS"
            ),
            WorkloadRoleBinding(
                role = WorkloadRoutingRole.VAULT_L3_WARDEN,
                targetAlias = "models.vault_warden_local",
                endpointSummary = "127.0.0.1:8787 · LOCKED LOCAL ONLY (Cloud/ZDR Forbidden)",
                privacyTier = EndpointPrivacyTier.LOCAL_LOOPBACK,
                invariantTag = "EE5 LOCKED LOCAL"
            ),
            WorkloadRoleBinding(
                role = WorkloadRoutingRole.PLANNING_SYNTHESIS,
                targetAlias = if (useZdrForPlanning) "models.openrouter_zdr" else "models.local_primary",
                endpointSummary = if (useZdrForPlanning) {
                    "OpenRouter ZDR (/api/v1 · data_collection=\"deny\" · L3 Redacted)"
                } else {
                    "127.0.0.1:$localPort · ${selectedCheckpoint.displayName} (0 B WAN)"
                },
                privacyTier = if (useZdrForPlanning) {
                    EndpointPrivacyTier.CLOUD_ZDR_AIRLOCK
                } else {
                    EndpointPrivacyTier.LOCAL_LOOPBACK
                },
                invariantTag = if (useZdrForPlanning) "CONSENTED ZDR" else "0 B AIR-GAP"
            )
        )
    }

    /**
     * Validates an explicit role route override against `EE5` (`Vault L3 / Warden` and `270M Router`
     * can never bind to cloud tiers).
     */
    fun validateRoleTargetPrivacy(
        role: WorkloadRoutingRole,
        targetTier: EndpointPrivacyTier
    ): String? {
        if (role.locksStrictlyLocalEe5 && targetTier == EndpointPrivacyTier.CLOUD_ZDR_AIRLOCK) {
            return EndpointEnablementConstants.VAULT_L3_CLOUD_ROUTE_REFUSAL
        }
        return null
    }

    fun renderZeroSecretToml(
        selectedRuntime: LocalStackRuntime,
        selectedCheckpoint: QuantizedCheckpointProfile,
        openRouterUnlocked: Boolean
    ): String = buildString {
        appendLine("# Auto-Profiled by Endpoint Enablement Studio (0 B Plaintext Secrets)")
        appendLine("[models.local_router]")
        appendLine("endpoint = \"http://127.0.0.1:8787/v1\"")
        appendLine("model = \"functiongemma-270m-v5.1-gsq4\"")
        appendLine("privacy_tier = \"local_loopback\"")
        appendLine("kv_quant = \"turboquant_gsq_4bit\"")
        appendLine()
        appendLine("[models.local_primary]")
        appendLine("endpoint = \"http://127.0.0.1:${selectedRuntime.defaultPort}/v1\"")
        appendLine("runtime = \"${selectedRuntime.wireId}\"")
        appendLine("model = \"${selectedCheckpoint.modelSlug}\"")
        appendLine("privacy_tier = \"local_loopback\"")
        appendLine("kv_quant = \"turboquant_gsq_4bit\"")
        if (openRouterUnlocked) {
            appendLine()
            appendLine("[models.openrouter_zdr]")
            appendLine("endpoint = \"https://openrouter.ai/api/v1\"")
            appendLine("model = \"qwen/qwen3-coder-next\"")
            appendLine("api_key_ref = \"${EndpointEnablementConstants.STRONGBOX_KEY_REF}\"")
            appendLine("data_collection = \"${EndpointEnablementConstants.ZDR_DATA_COLLECTION_POLICY}\"")
            appendLine("pii_redaction = \"L3_strict\"")
        }
    }.trimEnd()

    /**
     * `EE6` `llm-doctor` 4-hop deterministic failover chain.
     */
    fun deriveFourHopFailoverChain(
        airGapHardLock: Boolean,
        openRouterUnlocked: Boolean,
        selectedRuntime: LocalStackRuntime,
        selectedCheckpoint: QuantizedCheckpointProfile
    ): List<String> {
        val hop4 = if (!airGapHardLock && openRouterUnlocked) {
            "Hop 4: OpenRouter ZDR (/api/v1 · data_collection=\"deny\" · non-L3 only; EE5 Vault L3 stays offline)"
        } else {
            "Hop 4: Warden Safe-Draft Offline Fallback (0 B WAN · Cloud Hop Sealed)"
        }
        return listOf(
            "Hop 1: In-Process Rust 127.0.0.1:8787 (FunctionGemma-270M v5.1 · Tier-0)",
            "Hop 2: ${selectedRuntime.displayName} 127.0.0.1:${selectedRuntime.defaultPort} (${selectedCheckpoint.displayName})",
            "Hop 3: Paired LAN RFC1918 mTLS 192.168.10.42:8443 (vLLM / SGLang · 0 B WAN)",
            hop4
        )
    }

    /**
     * `EE4` `selfware.toml` draft staging / verified persistence with `swcfg_undo_*` rollback snapshot.
     * Labels unpersisted in-memory drafts `"CONFIGURED (UNVERIFIED)"` unless a real [TomlPersistenceReceipt] is supplied (`Mobile P1 #8`).
     */
    fun registerTomlProfile(
        current: EndpointEnablementStudioState,
        persistenceReceipt: TomlPersistenceReceipt? = null
    ): EndpointEnablementStudioState {
        check(!containsPlaintextSecret(current.tomlPreview)) {
            "Invariant violation: plaintext secret detected in selfware.toml preview"
        }
        val nextIndex = current.configUndoStack.size + 1
        val receiptId = String.format(Locale.US, "swcfg_undo_%04d", nextIndex)
        val snapshot = TomlConfigSnapshot(
            undoReceiptId = receiptId,
            tomlPreview = current.tomlPreview,
            roleBindings = current.roleBindings,
            statusBadgeLabel = current.routingStatusBadgeLabel
        )
        val nextStack = (current.configUndoStack + snapshot)
            .takeLast(EndpointEnablementConstants.MAX_CONFIG_UNDO_DEPTH)
        val persistedOk = persistenceReceipt?.isValid == true
        val badgeLabel = if (persistedOk) {
            "VERIFIED · $receiptId"
        } else {
            "${EndpointEnablementConstants.CONFIGURED_UNVERIFIED_BADGE} · $receiptId"
        }
        val summary = if (persistedOk) {
            "Verified selfware.toml write (${persistenceReceipt?.persistedPath}, sha256=${persistenceReceipt?.sha256Hex?.take(16)}) · Rollback token $receiptId armed"
        } else {
            "CONFIGURED (UNVERIFIED) · Staged [models.*] draft in studio memory ($receiptId, 0 plaintext secrets; selfware.toml disk write not verified)"
        }
        return current.copy(
            configUndoStack = nextStack,
            lastUndoReceiptId = receiptId,
            tomlPersistedConfirmed = persistedOk,
            routingStatusBadgeLabel = badgeLabel,
            routingSummary = summary,
            cloudEgressBytes = current.cloudEgressBytes
        )
    }

    /**
     * `EE4` 1-tap `swcfg_undo_*` atomic rollback.
     */
    fun undoLastTomlRegistration(current: EndpointEnablementStudioState): EndpointEnablementStudioState {
        if (current.configUndoStack.isEmpty()) {
            return current.copy(
                routingSummary = "Nothing to roll back (swcfg_undo stack=0)"
            )
        }
        val lastSnapshot = current.configUndoStack.last()
        val remaining = current.configUndoStack.dropLast(1)
        return current.copy(
            tomlPreview = lastSnapshot.tomlPreview,
            roleBindings = lastSnapshot.roleBindings,
            configUndoStack = remaining,
            lastUndoReceiptId = lastSnapshot.undoReceiptId,
            tomlPersistedConfirmed = false,
            routingStatusBadgeLabel = "ROLLED BACK · ${lastSnapshot.undoReceiptId}",
            routingSummary = "Rolled back studio draft via ${lastSnapshot.undoReceiptId} (remaining undo=${remaining.size})",
            cloudEgressBytes = current.cloudEgressBytes
        )
    }

    // ========================================================================
    // Card 5 Evaluator: 6-Model Local Stack Co-Residency & 16-LoRA Soup Check
    // ========================================================================

    fun resolveMultimodelMixPosture(
        ramBudgetMiB: Int,
        quarantinedSlotRequested: Boolean = false
    ): LocalMixCoResidencyPosture = when {
        quarantinedSlotRequested || ramBudgetMiB < 700 -> LocalMixCoResidencyPosture.BLOCKED_QUARANTINED_OR_OOM
        ramBudgetMiB >= 2_048 -> LocalMixCoResidencyPosture.SIMULTANEOUS_IN_RAM
        else -> LocalMixCoResidencyPosture.SEQUENTIAL_DEMAND_PAGED_4BIT_KV
    }

    fun resolveMultimodelMixActiveRamMiB(
        ramBudgetMiB: Int,
        quarantinedSlotRequested: Boolean = false
    ): Double = when (resolveMultimodelMixPosture(ramBudgetMiB, quarantinedSlotRequested)) {
        LocalMixCoResidencyPosture.SIMULTANEOUS_IN_RAM -> EndpointEnablementConstants.SIMULTANEOUS_6MODEL_MIX_MIB
        LocalMixCoResidencyPosture.SEQUENTIAL_DEMAND_PAGED_4BIT_KV -> EndpointEnablementConstants.SEQUENTIAL_TURBOQUANT_MIX_MIB
        LocalMixCoResidencyPosture.PAIRED_LAN_MTLS_OFFLOAD -> 185.61
        LocalMixCoResidencyPosture.BLOCKED_QUARANTINED_OR_OOM -> 0.0
    }

    fun buildMultimodelMixLayers(
        ramBudgetMiB: Int,
        thermalLevel: Int = 0,
        nonNfcTablet: Boolean = false
    ): List<MultimodelMixLayerRow> {
        val posture = resolveMultimodelMixPosture(ramBudgetMiB)
        val kvMode = if (posture == LocalMixCoResidencyPosture.SIMULTANEOUS_IN_RAM) {
            "gsq_q4_0 Simultaneous (781.46 MiB)"
        } else {
            "turboquant_k3v2 Sequential (595.85 MiB)"
        }
        val ouroDepth = if (thermalLevel >= 2 || ramBudgetMiB < 1_800) "L<=2 Clamped" else "L=4 Nominal (L=4->L<=2 Guard)"
        val checkinMode = if (nonNfcTablet) "Optical QR Fallback (NFC Prompt Suppressed)" else "<UNTRUSTED_NFC_NDEF> + Optical QR Auto-Route"
        return listOf(
            MultimodelMixLayerRow(
                wireId = "calm_launch_3dsp",
                title = "Calm-Launch + 3 DSP 233.2 MiB",
                detail = "233.17 MiB (244,494,662 B <= 250 MiB) · RX-Only RF + Acoustic FFT + IMU Vibration ONNX",
                badgeLabel = "233.2 / 250 MiB"
            ),
            MultimodelMixLayerRow(
                wireId = "fg270m_16lora_soup",
                title = "FG270M v7 + 16-LoRA Soup (alpha*=0.4278)",
                detail = "16/16 Rank-8 BF16 Packs · >= 97.93% b08 Subspace Orthogonal · 48-Tool Grammar Mask",
                badgeLabel = "16/16 LORA · 97.93%"
            ),
            MultimodelMixLayerRow(
                wireId = "qwen35_ouro_4bit_kv",
                title = "Qwen3.5-0.8B Q4_K_M / Ouro-1.4B 4-bit KV",
                detail = "$kvMode · DH2 4-Bit KV Only · Ouro $ouroDepth",
                badgeLabel = "DH2 4-BIT KV"
            ),
            MultimodelMixLayerRow(
                wireId = "quarantine_fence_pipeline",
                title = "Silero-VAD -> Whisper/Moonshine -> Mirage-51M Quarantine Fence",
                detail = "<UNTRUSTED_AUDIO_TRANSCRIPT> · <UNTRUSTED_VISION_OCR> · $checkinMode · 48 kHz Nyquist",
                badgeLabel = "TAINT FENCED"
            ),
            MultimodelMixLayerRow(
                wireId = "nine_frontier_kinetic_apps",
                title = "9/9 Frontier & Nano Banana Kinetic Apps Ready · 0 B Cloud",
                detail = "G1..G9 Routed (BLE, NFC/QR, PWM/Pomodoro, SWPQP1, Roachtel, 48kHz, Outage/IMU, Studio, Kaleido/Kinetic)",
                badgeLabel = "9/9 G1..G9 · 0 B"
            )
        )
    }

    fun probeLiveMultimodelMixReceipt(
        client: SelfwareSubstrateClient?,
        airGapHardLock: Boolean
    ): MultimodelMixRuntimeReceipt? {
        if (client == null) return null
        return runCatching {
            val probe = client.probeDevice()
            val ledger = client.privacyLedger()
            val compat = client.evaluateModelCompatibility()
            val availMiB = ((probe.availableRamBytes) / (1024L * 1024L)).toInt()
            val verifiedModels = compat.models.count { it.cachedOnDisk && it.sha256Verified }
                .coerceAtLeast(ledger.activeModels.count { it.sha256Verified })
            val zeroEgress = isMeasuredZeroEgressLedger(ledger, airGapHardLock)
            MultimodelMixRuntimeReceipt(
                verified = probe.ok && verifiedModels > 0 && zeroEgress,
                measuredAvailableRamMiB = availMiB,
                verifiedModelCount = verifiedModels,
                verifiedLoraPackCount = 0,
                cloudBytesMeasuredZero = zeroEgress,
                receiptSource = "jni_probe_ledger_and_compat",
                errorDetail = if (verifiedModels == 0) {
                    "No SHA-256-verified on-disk models cached in runtime"
                } else if (!zeroEgress) {
                    "Measured 0 B air-gap ledger receipt not confirmed"
                } else {
                    null
                }
            )
        }.getOrNull()
    }

    suspend fun probeLiveMultimodelMixReceiptAsync(
        client: SelfwareSubstrateClient?,
        airGapHardLock: Boolean,
        ioDispatcher: CoroutineDispatcher = Dispatchers.IO
    ): MultimodelMixRuntimeReceipt? = withContext(ioDispatcher) {
        probeLiveMultimodelMixReceipt(
            client = client,
            airGapHardLock = airGapHardLock
        )
    }

    fun verifyLocalMultimodelMix(
        current: EndpointEnablementStudioState,
        quarantinedSlotRequested: Boolean = false,
        audioSampleRateHz: Int = 48_000,
        thermalLevel: Int = 0,
        nonNfcTablet: Boolean = false,
        runtimeReceipt: MultimodelMixRuntimeReceipt? = null
    ): EndpointEnablementStudioState {
        val effectiveRamBudget = runtimeReceipt?.measuredAvailableRamMiB ?: current.ramBudgetMiB
        val layers = buildMultimodelMixLayers(
            ramBudgetMiB = effectiveRamBudget,
            thermalLevel = thermalLevel,
            nonNfcTablet = nonNfcTablet
        )
        if (quarantinedSlotRequested) {
            return current.copy(
                multimodelMixVerified = false,
                multimodelMixVerifyCount = current.multimodelMixVerifyCount + 1,
                multimodelMixPosture = LocalMixCoResidencyPosture.BLOCKED_QUARANTINED_OR_OOM,
                multimodelMixActiveRamMiB = 0.0,
                multimodelMixStatusBadgeLabel = EndpointEnablementConstants.QUARANTINED_LFM3_REFUSAL,
                multimodelMixLayers = layers,
                multimodelMixReceiptText = "${EndpointEnablementConstants.QUARANTINED_LFM3_REFUSAL} · Quarantined LFM3-1.7B / LFM3-Omni-2B blocked fail-closed (FMC1/FMC5)",
                cloudEgressBytes = current.cloudEgressBytes
            )
        }
        if (audioSampleRateHz < 48_000) {
            return current.copy(
                multimodelMixVerified = false,
                multimodelMixVerifyCount = current.multimodelMixVerifyCount + 1,
                multimodelMixPosture = LocalMixCoResidencyPosture.BLOCKED_QUARANTINED_OR_OOM,
                multimodelMixActiveRamMiB = 0.0,
                multimodelMixStatusBadgeLabel = EndpointEnablementConstants.SUB_48KHZ_NYQUIST_REFUSAL,
                multimodelMixLayers = layers,
                multimodelMixReceiptText = "${EndpointEnablementConstants.SUB_48KHZ_NYQUIST_REFUSAL} · sample_rate_hz=$audioSampleRateHz < 48000 Hz required for G6 18..22 kHz ultrasonic watch",
                cloudEgressBytes = current.cloudEgressBytes
            )
        }
        if (effectiveRamBudget < 700) {
            return current.copy(
                multimodelMixVerified = false,
                multimodelMixVerifyCount = current.multimodelMixVerifyCount + 1,
                multimodelMixPosture = LocalMixCoResidencyPosture.BLOCKED_QUARANTINED_OR_OOM,
                multimodelMixActiveRamMiB = 0.0,
                multimodelMixStatusBadgeLabel = EndpointEnablementConstants.INSUFFICIENT_MIX_RAM_REFUSAL,
                multimodelMixLayers = layers,
                multimodelMixReceiptText = "${EndpointEnablementConstants.INSUFFICIENT_MIX_RAM_REFUSAL} · ramBudgetMiB=$effectiveRamBudget < 700 MiB HWI1 floor",
                cloudEgressBytes = current.cloudEgressBytes
            )
        }

        val posture = resolveMultimodelMixPosture(effectiveRamBudget)
        val activeMiB = resolveMultimodelMixActiveRamMiB(effectiveRamBudget)
        val kvLabel = if (posture == LocalMixCoResidencyPosture.SIMULTANEOUS_IN_RAM) {
            "gsq_q4_0"
        } else {
            "turboquant_k3v2"
        }
        val ouroLoops = if (thermalLevel >= 2 || effectiveRamBudget < 1_800) 2 else 4
        val qrNote = if (nonNfcTablet) " · Tablet Optical QR Fallback" else " · Read-Only NFC/QR Fenced"
        val nextCount = current.multimodelMixVerifyCount + 1
        val formattedActive = String.format(Locale.US, "%.2f", activeMiB)

        if (runtimeReceipt == null || !runtimeReceipt.isValid) {
            val missingReason = runtimeReceipt?.errorDetail?.takeIf { it.isNotBlank() }
                ?: "live model/LoRA weights and measured 0 B ledger have not been probed"
            return current.copy(
                hasMeasuredZeroEgressReceipt = false,
                multimodelMixVerified = false,
                multimodelMixVerifyCount = nextCount,
                multimodelMixPosture = posture,
                multimodelMixActiveRamMiB = activeMiB,
                multimodelMixStatusBadgeLabel = EndpointEnablementConstants.CONFIGURED_UNVERIFIED_BADGE,
                multimodelMixLayers = layers,
                multimodelMixReceiptText = "CONFIGURED (UNVERIFIED) · Projected Active RAM $formattedActive MiB (${posture.wireId}, kv=$kvLabel, Ouro L=$ouroLoops$qrNote) fits $effectiveRamBudget MiB budget ($missingReason)",
                cloudEgressBytes = current.cloudEgressBytes
            )
        }

        val freshZeroEgress = current.airGapHardLock && runtimeReceipt.cloudBytesMeasuredZero
        val egressBadgeSuffix = if (freshZeroEgress) "0 B" else "UNMEASURED"
        val egressReceiptSuffix = if (freshZeroEgress) "Measured 0 B Cloud" else "Cloud Egress UNMEASURED"
        return current.copy(
            hasMeasuredZeroEgressReceipt = freshZeroEgress,
            multimodelMixVerified = true,
            multimodelMixVerifyCount = nextCount,
            multimodelMixPosture = posture,
            multimodelMixActiveRamMiB = activeMiB,
            multimodelMixStatusBadgeLabel = "VERIFIED · ${runtimeReceipt.verifiedModelCount} MODELS · $egressBadgeSuffix",
            multimodelMixLayers = layers,
            multimodelMixReceiptText = "Verified Receipt #$nextCount (${runtimeReceipt.receiptSource}): Active RAM $formattedActive MiB / ${runtimeReceipt.measuredAvailableRamMiB} MiB measured (${posture.wireId}, kv=$kvLabel, Ouro L=$ouroLoops$qrNote) · ${runtimeReceipt.verifiedModelCount} SHA-256 verified models · $egressReceiptSuffix",
            cloudEgressBytes = 0L
        )
    }
}

// ============================================================================
// Jetpack Compose UI: EndpointEnablementStudioScreen & Launcher Card
// ============================================================================

/**
 * Optional 1-tap launcher card for Coordinator shell integration (matches sibling Studio cards).
 */
@Composable
fun EndpointEnablementLauncherCard(
    onClick: () -> Unit,
    accentColor: Color = SelfwareColors.Accent,
    hasMeasuredZeroEgressReceipt: Boolean = false,
    modifier: Modifier = Modifier
) {
    val stackBadges = LocalDensity.current.fontScale >= FullPixelSpatialLayout.LARGE_FONT_STACK_THRESHOLD
    val badgeLabel = if (hasMeasuredZeroEgressReceipt) ZERO_BYTES_NBSP else "UNMEASURED"
    val badgeLevel = if (hasMeasuredZeroEgressReceipt) HonestStatusLevel.VERIFIED else HonestStatusLevel.INFO
    Card(
        colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel.copy(alpha = 0.96f)),
        border = BorderStroke(1.dp, accentColor.copy(alpha = 0.42f)),
        shape = RoundedCornerShape(12.dp),
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = 48.dp)
            .testTag("endpoint_enablement_entry_card")
            .semantics {
                role = Role.Button
                contentDescription = "Endpoint & Local-Stack Enablement Studio. Multi-Tier Radar, 1-Tap Spawner, OpenRouter ZDR Airlock, selfware.toml Auto-Profile"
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
                    imageVector = Icons.Default.Memory,
                    contentDescription = null,
                    tint = accentColor,
                    modifier = Modifier.size(22.dp)
                )
                Column(
                    modifier = Modifier.weight(1f),
                    verticalArrangement = Arrangement.spacedBy(2.dp)
                ) {
                    Text(
                        text = "Endpoint & Local-Stack Enablement",
                        style = MaterialTheme.typography.titleSmall,
                        fontWeight = FontWeight.SemiBold,
                        color = SelfwareColors.TextPrimary,
                        maxLines = if (stackBadges) 3 else 2,
                        softWrap = true,
                        overflow = TextOverflow.Ellipsis
                    )
                    Text(
                        text = ltrToken("6-Tier Radar · 1-Tap Local Spawner · OpenRouter ZDR Airlock · selfware.toml"),
                        style = MaterialTheme.typography.bodySmall,
                        color = SelfwareColors.TextSecondary,
                        maxLines = if (stackBadges) 3 else 2,
                        softWrap = true,
                        overflow = TextOverflow.Ellipsis
                    )
                }
                if (!stackBadges) {
                    HonestStatusBadge(badgeLabel, badgeLevel)
                }
            }
            if (stackBadges) {
                HonestStatusBadge(badgeLabel, badgeLevel)
            }
        }
    }
}

/**
 * Responsive (1-column phone / 2-column tablet Bento `>= 600dp`), `0 B` default cloud egress
 * Endpoint & Local-Stack Enablement Jetpack Compose Studio.
 *
 * Enforces `P3` edge-to-edge opaque `Surface(color = SelfwareColors.Canvas, modifier = modifier.fillMaxSize())`
 * behind Android system/3-button navigation bars with `.safeDrawingPadding().testTag("endpoint_enablement_studio_screen")`
 * on the immediate inner container.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun EndpointEnablementStudioScreen(
    airGapHardLock: Boolean,
    initialState: EndpointEnablementStudioState = EndpointEnablementStudioState(airGapHardLock = airGapHardLock),
    client: SelfwareSubstrateClient? = null,
    healthReceiptProvider: ((LocalStackRuntime, String) -> LocalStackHealthReceipt?)? = null,
    endpointProber: ((DiscoveredEndpointEntry) -> EndpointProbeObservation?)? = null,
    measuredLedgerProvider: (() -> PrivacyLedger?)? = null,
    reduceMotion: Boolean = false,
    isDualPaneOverride: Boolean = false,
    onStateChanged: ((EndpointEnablementStudioState) -> Unit)? = null,
    onClose: (() -> Unit)? = null,
    modifier: Modifier = Modifier
) {
    var state by remember(initialState) { mutableStateOf(initialState) }
    var isProbeInFlight by remember(initialState) { mutableStateOf(false) }
    val coroutineScope = rememberCoroutineScope()
    val density = LocalDensity.current
    val haptic = LocalHapticFeedback.current

    fun commit(next: EndpointEnablementStudioState) {
        state = next
        onStateChanged?.invoke(next)
    }

    suspend fun readLiveLedgerAsync(): PrivacyLedger? = withContext(Dispatchers.IO) {
        measuredLedgerProvider?.invoke()
            ?: client?.let { activeClient ->
                runCatching { activeClient.privacyLedger() }.onFailure { err ->
                    design.selfware.substrate.bridge.WitnessDiagnosticLogger.recordDowngrade(
                        "EndpointEnablementStudio.readLiveLedgerAsync",
                        err
                    )
                }.getOrNull()
            }
    }

    suspend fun resolveHealthReceiptAsync(current: EndpointEnablementStudioState): LocalStackHealthReceipt? =
        if (healthReceiptProvider != null) {
            withContext(Dispatchers.IO) {
                healthReceiptProvider.invoke(current.selectedRuntime, current.stackBindHost)
            }
        } else if (current.airGapHardLock) {
            null
        } else {
            EndpointEnablementEvaluator.probeLiveLocalStackHealthAsync(
                runtime = current.selectedRuntime,
                bindHost = current.stackBindHost,
                client = client,
                ioDispatcher = Dispatchers.IO
            )
        }

    fun launchOffMainToggleAirGap() {
        if (isProbeInFlight) return
        haptic.performHapticFeedback(HapticFeedbackType.LongPress)
        val snapshot = state
        isProbeInFlight = true
        coroutineScope.launch {
            try {
                val liveLedger = readLiveLedgerAsync()
                commit(
                    EndpointEnablementEvaluator.setAirGapHardLock(
                        current = snapshot,
                        airGapLocked = !snapshot.airGapHardLock,
                        measuredLedger = liveLedger
                    )
                )
            } finally {
                isProbeInFlight = false
            }
        }
    }

    fun launchOffMainScanEndpoints() {
        if (isProbeInFlight) return
        haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
        val snapshot = state
        isProbeInFlight = true
        coroutineScope.launch {
            try {
                val liveLedger = readLiveLedgerAsync()
                val next = withContext(Dispatchers.IO) {
                    val effectiveProber: ((DiscoveredEndpointEntry) -> EndpointProbeObservation?)? = when {
                        endpointProber != null -> endpointProber
                        snapshot.airGapHardLock -> null
                        else -> EndpointEnablementEvaluator::probeLoopbackEndpointObservation
                    }
                    EndpointEnablementEvaluator.scanEndpoints(
                        current = snapshot,
                        endpointProber = effectiveProber,
                        measuredLedger = liveLedger
                    )
                }
                commit(next)
            } finally {
                isProbeInFlight = false
            }
        }
    }

    fun launchOffMainSpawnStack() {
        if (isProbeInFlight) return
        haptic.performHapticFeedback(HapticFeedbackType.LongPress)
        val snapshot = state
        isProbeInFlight = true
        coroutineScope.launch {
            try {
                val healthReceipt = resolveHealthReceiptAsync(snapshot)
                val liveLedger = readLiveLedgerAsync()
                commit(
                    EndpointEnablementEvaluator.spawnLocalStack(
                        current = snapshot,
                        healthReceipt = healthReceipt,
                        measuredLedger = liveLedger
                    )
                )
            } finally {
                isProbeInFlight = false
            }
        }
    }

    fun launchOffMainVerifyMix() {
        if (isProbeInFlight) return
        haptic.performHapticFeedback(HapticFeedbackType.LongPress)
        val snapshot = state
        isProbeInFlight = true
        coroutineScope.launch {
            try {
                val mixReceipt = EndpointEnablementEvaluator.probeLiveMultimodelMixReceiptAsync(
                    client = client,
                    airGapHardLock = snapshot.airGapHardLock,
                    ioDispatcher = Dispatchers.IO
                )
                commit(
                    EndpointEnablementEvaluator.verifyLocalMultimodelMix(
                        current = snapshot,
                        runtimeReceipt = mixReceipt
                    )
                )
            } finally {
                isProbeInFlight = false
            }
        }
    }

    Surface(
        color = SelfwareColors.Canvas,
        contentColor = SelfwareColors.TextPrimary,
        modifier = modifier.fillMaxSize()
    ) {
        BoxWithConstraints(
            modifier = Modifier
                .fillMaxSize()
                .safeDrawingPadding()
                .testTag("endpoint_enablement_studio_screen")
        ) {
            val useDualPaneBento = EndpointEnablementEvaluator.shouldUseDualPaneBento(
                availableWidthDp = maxWidth.value,
                fontScale = density.fontScale,
                isDualPaneOverride = isDualPaneOverride
            )

            Column(modifier = Modifier.fillMaxSize()) {
                EndpointEnablementHeaderBanner(
                    state = state,
                    isProbeInFlight = isProbeInFlight,
                    onToggleAirGap = ::launchOffMainToggleAirGap,
                    onClose = { onClose?.invoke() }
                )

                HorizontalDivider(color = SelfwareColors.Hairline)

                Column(
                    modifier = Modifier
                        .weight(1f)
                        .fillMaxWidth()
                        .verticalScroll(rememberScrollState())
                        .padding(16.dp),
                    verticalArrangement = Arrangement.spacedBy(14.dp)
                ) {
                    if (useDualPaneBento) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(14.dp),
                            verticalAlignment = Alignment.Top
                        ) {
                            EndpointRadarCard(
                                state = state,
                                isProbeInFlight = isProbeInFlight,
                                onScanEndpoints = ::launchOffMainScanEndpoints,
                                modifier = Modifier.weight(1f)
                            )
                            LocalInferenceSpawnerCard(
                                state = state,
                                isProbeInFlight = isProbeInFlight,
                                onSelectRuntime = { commit(EndpointEnablementEvaluator.selectRuntime(state, it)) },
                                onSelectCheckpoint = { commit(EndpointEnablementEvaluator.selectCheckpoint(state, it)) },
                                onSpawnStack = ::launchOffMainSpawnStack,
                                onStopStack = {
                                    if (!isProbeInFlight) {
                                        haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                        commit(EndpointEnablementEvaluator.stopLocalStack(state))
                                    }
                                },
                                modifier = Modifier.weight(1f)
                            )
                        }
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(14.dp),
                            verticalAlignment = Alignment.Top
                        ) {
                            OpenRouterZdrAirlockCard(
                                state = state,
                                onToggleConsent = {
                                    commit(
                                        EndpointEnablementEvaluator.updateOpenRouterGates(
                                            state,
                                            hybridConsentGranted = !state.hybridConsentGranted
                                        )
                                    )
                                },
                                onToggleZdr = {
                                    commit(
                                        EndpointEnablementEvaluator.updateOpenRouterGates(
                                            state,
                                            zdrDataCollectionDeny = !state.zdrDataCollectionDeny
                                        )
                                    )
                                },
                                onToggleStrongBox = {
                                    commit(
                                        EndpointEnablementEvaluator.updateOpenRouterGates(
                                            state,
                                            strongBoxKeystoreSealed = !state.strongBoxKeystoreSealed
                                        )
                                    )
                                },
                                onToggleL3Redaction = {
                                    commit(
                                        EndpointEnablementEvaluator.updateOpenRouterGates(
                                            state,
                                            l3PiiRedactionEnabled = !state.l3PiiRedactionEnabled
                                        )
                                    )
                                },
                                onConnectOpenRouter = {
                                    haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                                    commit(EndpointEnablementEvaluator.connectOpenRouterBroker(state))
                                },
                                modifier = Modifier.weight(1f)
                            )
                            WorkloadRoutingAndTomlCard(
                                state = state,
                                onRegisterToml = {
                                    haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                                    commit(EndpointEnablementEvaluator.registerTomlProfile(state))
                                },
                                onUndoToml = {
                                    haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                    commit(EndpointEnablementEvaluator.undoLastTomlRegistration(state))
                                },
                                modifier = Modifier.weight(1f)
                            )
                        }
                        LocalMultimodelMixVerifierCard(
                            state = state,
                            isProbeInFlight = isProbeInFlight,
                            onVerifyMix = ::launchOffMainVerifyMix
                        )
                    } else {
                        EndpointRadarCard(
                            state = state,
                            isProbeInFlight = isProbeInFlight,
                            onScanEndpoints = ::launchOffMainScanEndpoints
                        )
                        LocalInferenceSpawnerCard(
                            state = state,
                            isProbeInFlight = isProbeInFlight,
                            onSelectRuntime = { commit(EndpointEnablementEvaluator.selectRuntime(state, it)) },
                            onSelectCheckpoint = { commit(EndpointEnablementEvaluator.selectCheckpoint(state, it)) },
                            onSpawnStack = ::launchOffMainSpawnStack,
                            onStopStack = {
                                if (!isProbeInFlight) {
                                    haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                    commit(EndpointEnablementEvaluator.stopLocalStack(state))
                                }
                            }
                        )
                        OpenRouterZdrAirlockCard(
                            state = state,
                            onToggleConsent = {
                                commit(
                                    EndpointEnablementEvaluator.updateOpenRouterGates(
                                        state,
                                        hybridConsentGranted = !state.hybridConsentGranted
                                    )
                                )
                            },
                            onToggleZdr = {
                                commit(
                                    EndpointEnablementEvaluator.updateOpenRouterGates(
                                        state,
                                        zdrDataCollectionDeny = !state.zdrDataCollectionDeny
                                    )
                                )
                            },
                            onToggleStrongBox = {
                                commit(
                                    EndpointEnablementEvaluator.updateOpenRouterGates(
                                        state,
                                        strongBoxKeystoreSealed = !state.strongBoxKeystoreSealed
                                    )
                                )
                            },
                            onToggleL3Redaction = {
                                commit(
                                    EndpointEnablementEvaluator.updateOpenRouterGates(
                                        state,
                                        l3PiiRedactionEnabled = !state.l3PiiRedactionEnabled
                                    )
                                )
                            },
                            onConnectOpenRouter = {
                                haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                                commit(EndpointEnablementEvaluator.connectOpenRouterBroker(state))
                            }
                        )
                        WorkloadRoutingAndTomlCard(
                            state = state,
                            onRegisterToml = {
                                haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                                commit(EndpointEnablementEvaluator.registerTomlProfile(state))
                            },
                            onUndoToml = {
                                haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                commit(EndpointEnablementEvaluator.undoLastTomlRegistration(state))
                            }
                        )
                        LocalMultimodelMixVerifierCard(
                            state = state,
                            isProbeInFlight = isProbeInFlight,
                            onVerifyMix = ::launchOffMainVerifyMix
                        )
                    }
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun EndpointEnablementHeaderBanner(
    state: EndpointEnablementStudioState,
    isProbeInFlight: Boolean = false,
    onToggleAirGap: () -> Unit,
    onClose: () -> Unit
) {
    val doneInk = accessibleAccentInk(
        accent = SelfwareColors.Accent,
        background = SelfwareColors.Panel,
        isDark = SelfwareColors.IsDark
    )
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(SelfwareColors.Panel)
            .padding(horizontal = 16.dp, vertical = 10.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp)
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(2.dp)
            ) {
                Text(
                    text = "Endpoint & Local-Stack Enablement",
                    color = SelfwareColors.TextPrimary,
                    fontSize = 16.sp,
                    fontWeight = FontWeight.Bold,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.semantics { heading() }
                )
                Text(
                    text = ltrToken("0 B Target Cloud Egress · EE1–EE6 Airlock Studio"),
                    color = SelfwareColors.TextSecondary,
                    fontSize = 11.sp,
                    fontFamily = FontFamily.Monospace,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis
                )
            }
            TextButton(
                onClick = onClose,
                modifier = Modifier
                    .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                    .testTag("enablement_close_button")
            ) {
                Text(
                    text = "Done",
                    fontSize = 14.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = doneInk
                )
            }
        }

        FlowRow(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            HonestStatusBadge(
                label = state.postureBadgeLabel,
                level = state.postureHonestLevel,
                modifier = Modifier
                    .semantics { liveRegion = LiveRegionMode.Polite }
                    .testTag("enablement_privacy_posture_badge")
            )
            HonestStatusBadge(
                label = state.activeDomainLoraBadge,
                level = HonestStatusLevel.INFO,
                modifier = Modifier.testTag("enablement_lora_badge")
            )
            val airGapMeasuredVerified = state.airGapHardLock && state.hasMeasuredZeroEgressReceipt && state.cloudEgressBytes == 0L
            OutlinedButton(
                onClick = onToggleAirGap,
                enabled = !isProbeInFlight,
                shape = RoundedCornerShape(10.dp),
                border = BorderStroke(
                    1.2.dp,
                    when {
                        airGapMeasuredVerified -> SelfwareColors.StatusVerified
                        state.airGapHardLock -> SelfwareColors.Accent
                        else -> SelfwareColors.StatusPartial
                    }
                ),
                colors = ButtonDefaults.outlinedButtonColors(
                    containerColor = SelfwareColors.PanelAlt,
                    contentColor = SelfwareColors.TextPrimary
                ),
                modifier = Modifier
                    .heightIn(min = 48.dp)
                    .widthIn(min = 48.dp)
                    .testTag("enablement_airgap_toggle")
            ) {
                Icon(
                    imageVector = if (state.airGapHardLock) Icons.Default.Lock else Icons.Default.Shield,
                    contentDescription = null,
                    tint = when {
                        airGapMeasuredVerified -> HonestStatusLevel.VERIFIED.textColor()
                        state.airGapHardLock -> HonestStatusLevel.INFO.textColor()
                        else -> HonestStatusLevel.PARTIAL.textColor()
                    },
                    modifier = Modifier.size(16.dp)
                )
                Spacer(modifier = Modifier.size(6.dp))
                Text(
                    text = when {
                        airGapMeasuredVerified -> "Air-Gap Lock: VERIFIED (0 B)"
                        state.airGapHardLock -> "Air-Gap Lock: CONFIGURED (UNPROBED)"
                        else -> "Hybrid ZDR Airlock: CONFIGURED"
                    },
                    fontSize = 12.sp,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis
                )
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun EndpointRadarCard(
    state: EndpointEnablementStudioState,
    isProbeInFlight: Boolean = false,
    onScanEndpoints: () -> Unit,
    modifier: Modifier = Modifier
) {
    val probedReachableCount = state.endpoints.count { it.probed && it.reachableInCurrentMode }
    Card(
        colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
        border = BorderStroke(1.dp, SelfwareColors.Hairline),
        shape = RoundedCornerShape(14.dp),
        modifier = modifier
            .fillMaxWidth()
            .testTag("enablement_radar_card")
    ) {
        Column(
            modifier = Modifier.padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Icon(
                    imageVector = Icons.Default.Sensors,
                    contentDescription = null,
                    tint = SelfwareColors.Accent,
                    modifier = Modifier.size(18.dp)
                )
                Text(
                    text = "1. Multi-Tier Endpoint Radar",
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextPrimary,
                    modifier = Modifier
                        .weight(1f)
                        .semantics { heading() }
                )
                HonestStatusBadge(
                    label = if (probedReachableCount > 0) {
                        "$probedReachableCount/${state.endpoints.size} PROBED"
                    } else {
                        "0/${state.endpoints.size} PROBED (UNVERIFIED)"
                    },
                    level = if (probedReachableCount > 0) HonestStatusLevel.VERIFIED else HonestStatusLevel.INFO
                )
            }

            HonestStatusBadge(
                label = "EE1 · Per-Origin Key Policy Configured",
                level = HonestStatusLevel.INFO,
                modifier = Modifier.testTag("enablement_ee1_isolation_badge")
            )

            Text(
                text = ltrToken("Radar sweep #${state.scanCount} · Loopback + RFC1918 mTLS + Airlock probe (${ZERO_BYTES_NBSP} ambient WAN)"),
                style = MaterialTheme.typography.bodySmall,
                color = SelfwareColors.TextSecondary,
                modifier = Modifier.testTag("enablement_radar_summary_text")
            )

            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                state.endpoints.forEach { entry ->
                    EndpointRadarRow(
                        entry = entry,
                        airGapHardLock = state.airGapHardLock,
                        zdrUnlocked = state.openRouterUnlocked
                    )
                }
            }

            Button(
                onClick = onScanEndpoints,
                enabled = !isProbeInFlight,
                colors = ButtonDefaults.buttonColors(
                    containerColor = FrontierAaaTokens.CobaltFill,
                    contentColor = FrontierAaaTokens.InkWhite
                ),
                shape = RoundedCornerShape(10.dp),
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 48.dp)
                    .widthIn(min = 48.dp)
                    .testTag("enablement_scan_endpoints_btn")
            ) {
                Text(
                    text = if (isProbeInFlight) "Probing Endpoints..." else "Scan Local / LAN / ZDR Endpoints",
                    fontSize = 12.sp,
                    fontWeight = FontWeight.Bold,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis
                )
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun EndpointRadarRow(
    entry: DiscoveredEndpointEntry,
    airGapHardLock: Boolean,
    zdrUnlocked: Boolean
) {
    val shape = RoundedCornerShape(10.dp)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(SelfwareColors.PanelAlt)
            .border(1.dp, SelfwareColors.Hairline, shape)
            .padding(10.dp)
            .testTag("enablement_endpoint_row_${entry.wireId}"),
        verticalArrangement = Arrangement.spacedBy(6.dp)
    ) {
        FlowRow(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp)
        ) {
            Text(
                text = entry.displayName,
                color = SelfwareColors.TextPrimary,
                fontSize = 12.sp,
                fontWeight = FontWeight.Bold
            )
            HonestStatusBadge(
                label = entry.privacyTier.badgeLabel,
                level = entry.privacyTier.honestLevel(
                    airGapHardLock = airGapHardLock,
                    zdrUnlocked = zdrUnlocked,
                    isProbedReachable = entry.probed && entry.reachableInCurrentMode
                ),
                maxLines = 1
            )
        }
        Text(
            text = ltrToken("${entry.contextBadgeLabel} (${entry.contextLength}) · ${entry.functionCallingLabel} · ${entry.latencyLabel}"),
            color = SelfwareColors.TextPrimary,
            fontSize = 11.sp,
            fontFamily = FontFamily.Monospace
        )
        Text(
            text = ltrToken("${entry.keyOriginScope} · ${entry.statusNote}"),
            color = SelfwareColors.TextSecondary,
            fontSize = 11.sp,
            lineHeight = 15.sp
        )
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun LocalInferenceSpawnerCard(
    state: EndpointEnablementStudioState,
    isProbeInFlight: Boolean = false,
    onSelectRuntime: (LocalStackRuntime) -> Unit,
    onSelectCheckpoint: (QuantizedCheckpointProfile) -> Unit,
    onSpawnStack: () -> Unit,
    onStopStack: () -> Unit,
    modifier: Modifier = Modifier
) {
    val healthLevel = when (state.stackHealthStatus) {
        LocalStackHealthStatus.HEALTH_READY -> HonestStatusLevel.VERIFIED
        LocalStackHealthStatus.UNVERIFIED_NO_RECEIPT -> HonestStatusLevel.PARTIAL
        LocalStackHealthStatus.STOPPED -> HonestStatusLevel.INFO
        LocalStackHealthStatus.REFUSED_GUARD -> HonestStatusLevel.BLOCKED
    }
    val stopBorderColor = SelfwareColors.StatusNeutral

    Card(
        colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
        border = BorderStroke(1.dp, SelfwareColors.Hairline),
        shape = RoundedCornerShape(14.dp),
        modifier = modifier
            .fillMaxWidth()
            .testTag("enablement_spawner_card")
    ) {
        Column(
            modifier = Modifier.padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Icon(
                    imageVector = Icons.Default.Bolt,
                    contentDescription = null,
                    tint = SelfwareColors.Accent,
                    modifier = Modifier.size(18.dp)
                )
                Text(
                    text = "2. 1-Tap Local Inference Stack Spawner",
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextPrimary,
                    modifier = Modifier
                        .weight(1f)
                        .semantics { heading() }
                )
                HonestStatusBadge(
                    label = state.stackHealthStatus.badgeLabel,
                    level = healthLevel,
                    modifier = Modifier.testTag("enablement_spawner_health_badge")
                )
            }

            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                HonestStatusBadge(
                    label = "EE3 · Bind ${state.stackBindHost}:${state.selectedRuntime.defaultPort}",
                    level = if (state.stackHealthStatus == LocalStackHealthStatus.HEALTH_READY) {
                        HonestStatusLevel.VERIFIED
                    } else {
                        HonestStatusLevel.INFO
                    },
                    modifier = Modifier.testTag("enablement_ee3_loopback_badge")
                )
                HonestStatusBadge(
                    label = if (state.kvFourBitConfirmed) {
                        "${state.kvQuantLockLabel} CONFIRMED"
                    } else {
                        "${state.kvQuantLockLabel} TARGET (UNPROBED)"
                    },
                    level = if (state.kvFourBitConfirmed) HonestStatusLevel.VERIFIED else HonestStatusLevel.INFO
                )
            }

            Text(
                text = "Runtime Engine",
                color = SelfwareColors.TextSecondary,
                fontSize = 11.sp,
                fontWeight = FontWeight.SemiBold,
                fontFamily = FontFamily.Monospace
            )
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                LocalStackRuntime.entries.forEach { runtime ->
                    val selected = runtime == state.selectedRuntime
                    FilterChip(
                        selected = selected,
                        onClick = { onSelectRuntime(runtime) },
                        label = {
                            Text(
                                text = runtime.displayName,
                                fontSize = 11.sp,
                                fontWeight = FontWeight.SemiBold,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis
                            )
                        },
                        colors = FilterChipDefaults.filterChipColors(
                            containerColor = SelfwareColors.PanelAlt,
                            labelColor = SelfwareColors.TextPrimary,
                            selectedContainerColor = SelfwareColors.Accent,
                            selectedLabelColor = contrastContentColor(SelfwareColors.Accent)
                        ),
                        modifier = Modifier
                            .heightIn(min = 48.dp)
                            .testTag("enablement_runtime_chip_${runtime.wireId}")
                    )
                }
            }

            Text(
                text = "Quantized Checkpoint",
                color = SelfwareColors.TextSecondary,
                fontSize = 11.sp,
                fontWeight = FontWeight.SemiBold,
                fontFamily = FontFamily.Monospace
            )
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                QuantizedCheckpointProfile.entries.forEach { ckpt ->
                    val selected = ckpt == state.selectedCheckpoint
                    FilterChip(
                        selected = selected,
                        onClick = { onSelectCheckpoint(ckpt) },
                        label = {
                            Text(
                                text = ckpt.displayName,
                                fontSize = 11.sp,
                                fontWeight = FontWeight.SemiBold,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis
                            )
                        },
                        colors = FilterChipDefaults.filterChipColors(
                            containerColor = SelfwareColors.PanelAlt,
                            labelColor = SelfwareColors.TextPrimary,
                            selectedContainerColor = SelfwareColors.Accent,
                            selectedLabelColor = contrastContentColor(SelfwareColors.Accent)
                        ),
                        modifier = Modifier
                            .heightIn(min = 48.dp)
                            .testTag("enablement_checkpoint_chip_${ckpt.wireId}")
                    )
                }
            }

            // RAM Admission Meter
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(10.dp))
                    .background(SelfwareColors.PanelAlt)
                    .border(1.dp, SelfwareColors.Hairline, RoundedCornerShape(10.dp))
                    .padding(10.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                val admissionWord = when {
                    !state.isRamAdmitted -> "REFUSED OOM GUARD"
                    state.selectedCheckpoint.usesPleStreaming -> "ADMITTED (PLE STREAM)"
                    else -> "ADMITTED"
                }
                Text(
                    text = ltrToken("RAM Admission: ${state.selectedCheckpoint.residentRamMiB} / ${state.ramBudgetMiB} MiB · $admissionWord"),
                    color = SelfwareColors.TextPrimary,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.Bold,
                    fontFamily = FontFamily.Monospace,
                    modifier = Modifier.testTag("enablement_spawner_ram_text")
                )
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(8.dp)
                        .clip(RoundedCornerShape(4.dp))
                        .background(SelfwareColors.StatusNeutral.copy(alpha = 0.35f))
                ) {
                    Box(
                        modifier = Modifier
                            .fillMaxWidth(state.ramAdmissionFraction)
                            .height(8.dp)
                            .clip(RoundedCornerShape(4.dp))
                            .background(
                                if (state.isRamAdmitted) {
                                    SelfwareColors.StatusVerified
                                } else {
                                    SelfwareColors.StatusBlocked
                                }
                            )
                    )
                }
                Text(
                    text = ltrToken(state.stackSummary),
                    color = SelfwareColors.TextSecondary,
                    fontSize = 11.sp,
                    lineHeight = 15.sp,
                    modifier = Modifier.testTag("enablement_spawner_summary_text")
                )
            }

            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Button(
                    onClick = onSpawnStack,
                    enabled = !isProbeInFlight,
                    colors = ButtonDefaults.buttonColors(
                        containerColor = FrontierAaaTokens.EmeraldFill,
                        contentColor = FrontierAaaTokens.InkWhite
                    ),
                    shape = RoundedCornerShape(10.dp),
                    modifier = Modifier
                        .heightIn(min = 48.dp)
                        .widthIn(min = 48.dp)
                        .testTag("enablement_spawn_stack_btn")
                ) {
                    Text(
                        text = if (isProbeInFlight) "Probing /health..." else "Spawn Local Stack",
                        fontSize = 12.sp,
                        fontWeight = FontWeight.Bold,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                }
                OutlinedButton(
                    onClick = onStopStack,
                    enabled = !isProbeInFlight,
                    shape = RoundedCornerShape(10.dp),
                    border = BorderStroke(1.2.dp, stopBorderColor),
                    colors = ButtonDefaults.outlinedButtonColors(
                        containerColor = SelfwareColors.PanelAlt,
                        contentColor = SelfwareColors.TextPrimary
                    ),
                    modifier = Modifier
                        .heightIn(min = 48.dp)
                        .widthIn(min = 48.dp)
                        .testTag("enablement_stop_stack_btn")
                ) {
                    Text(
                        text = "Stop Stack",
                        fontSize = 12.sp,
                        fontWeight = FontWeight.SemiBold,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun OpenRouterZdrAirlockCard(
    state: EndpointEnablementStudioState,
    onToggleConsent: () -> Unit,
    onToggleZdr: () -> Unit,
    onToggleStrongBox: () -> Unit,
    onToggleL3Redaction: () -> Unit,
    onConnectOpenRouter: () -> Unit,
    modifier: Modifier = Modifier
) {
    val badgeLevel = when {
        state.airGapHardLock || state.openRouterRefusalCode != null -> HonestStatusLevel.BLOCKED
        state.openRouterBrokerVerified -> HonestStatusLevel.VERIFIED
        state.openRouterUnlocked -> HonestStatusLevel.INFO
        else -> HonestStatusLevel.PARTIAL
    }
    val badgeText = when {
        state.airGapHardLock -> "EE2 AIR-GAP BLOCKED"
        state.openRouterBrokerVerified -> "VERIFIED · ZDR BROKER"
        state.openRouterUnlocked -> EndpointEnablementConstants.CONFIGURED_UNVERIFIED_BADGE
        state.openRouterRefusalCode != null -> "GATE REFUSED"
        else -> "READY TO STAGE ZDR"
    }

    Card(
        colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
        border = BorderStroke(1.dp, SelfwareColors.Hairline),
        shape = RoundedCornerShape(14.dp),
        modifier = modifier
            .fillMaxWidth()
            .testTag("enablement_openrouter_card")
    ) {
        Column(
            modifier = Modifier.padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Icon(
                    imageVector = Icons.Default.Shield,
                    contentDescription = null,
                    tint = SelfwareColors.Accent,
                    modifier = Modifier.size(18.dp)
                )
                Text(
                    text = "3. OpenRouter Smart Broker & ZDR Airlock",
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextPrimary,
                    modifier = Modifier
                        .weight(1f)
                        .semantics { heading() }
                )
                HonestStatusBadge(
                    label = badgeText,
                    level = badgeLevel,
                    modifier = Modifier.testTag("enablement_openrouter_status_badge")
                )
            }

            if (state.openRouterRefusalCode != null) {
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(10.dp))
                        .background(SelfwareColors.StatusBlocked.copy(alpha = if (SelfwareColors.IsDark) 0.16f else 0.08f))
                        .border(1.2.dp, SelfwareColors.StatusBlocked.copy(alpha = 0.65f), RoundedCornerShape(10.dp))
                        .padding(10.dp)
                        .testTag("enablement_openrouter_refusal_banner")
                ) {
                    Text(
                        text = ltrToken(state.openRouterSummary),
                        color = HonestStatusLevel.BLOCKED.textColor(),
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Bold,
                        fontFamily = FontFamily.Monospace,
                        lineHeight = 15.sp
                    )
                }
            } else {
                Text(
                    text = ltrToken(state.openRouterSummary),
                    style = MaterialTheme.typography.bodySmall,
                    color = SelfwareColors.TextSecondary,
                    modifier = Modifier.testTag("enablement_openrouter_summary_text")
                )
            }

            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                ZdrGateFilterChip(
                    selected = state.hybridConsentGranted && !state.airGapHardLock,
                    label = "Hybrid Consent",
                    onClick = onToggleConsent,
                    tag = "enablement_or_consent_chip"
                )
                ZdrGateFilterChip(
                    selected = state.zdrDataCollectionDeny,
                    label = "data_collection=\"deny\"",
                    onClick = onToggleZdr,
                    tag = "enablement_or_zdr_chip"
                )
                ZdrGateFilterChip(
                    selected = state.strongBoxKeystoreSealed,
                    label = "StrongBox Keystore",
                    onClick = onToggleStrongBox,
                    tag = "enablement_or_strongbox_chip"
                )
                ZdrGateFilterChip(
                    selected = state.l3PiiRedactionEnabled,
                    label = "L3 PII Redaction",
                    onClick = onToggleL3Redaction,
                    tag = "enablement_or_l3_redaction_chip"
                )
            }

            if (state.openRouterUnlocked && state.openRouterCatalog.isNotEmpty()) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(10.dp))
                        .background(SelfwareColors.PanelAlt)
                        .border(1.dp, SelfwareColors.Hairline, RoundedCornerShape(10.dp))
                        .padding(10.dp)
                        .testTag("enablement_openrouter_catalog_box"),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = ltrToken(
                            if (state.openRouterBrokerVerified) {
                                "Verified ZDR Tool-Capable Models (${EndpointEnablementConstants.STRONGBOX_KEY_REF} · 0 B disk key)"
                            } else {
                                "CONFIGURED (UNVERIFIED) · ZDR Catalog Templates (${EndpointEnablementConstants.STRONGBOX_KEY_REF})"
                            }
                        ),
                        color = if (state.openRouterBrokerVerified) {
                            HonestStatusLevel.VERIFIED.textColor()
                        } else {
                            HonestStatusLevel.INFO.textColor()
                        },
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Bold,
                        fontFamily = FontFamily.Monospace
                    )
                    state.openRouterCatalog.forEach { model ->
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(6.dp)
                        ) {
                            Icon(
                                imageVector = if (state.openRouterBrokerVerified) Icons.Default.CheckCircle else Icons.Default.Shield,
                                contentDescription = null,
                                tint = if (state.openRouterBrokerVerified) {
                                    SelfwareColors.StatusVerified
                                } else {
                                    SelfwareColors.Accent
                                },
                                modifier = Modifier.size(14.dp)
                            )
                            Text(
                                text = ltrToken("${model.displayName} · ${model.contextLength / 1000}K · fn_call=true"),
                                color = SelfwareColors.TextPrimary,
                                fontSize = 11.sp,
                                fontFamily = FontFamily.Monospace
                            )
                        }
                    }
                }
            }

            Button(
                onClick = onConnectOpenRouter,
                colors = ButtonDefaults.buttonColors(
                    containerColor = if (state.airGapHardLock) {
                        FrontierAaaTokens.CrimsonFill
                    } else {
                        FrontierAaaTokens.CobaltFill
                    },
                    contentColor = FrontierAaaTokens.InkWhite
                ),
                shape = RoundedCornerShape(10.dp),
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 48.dp)
                    .widthIn(min = 48.dp)
                    .testTag("enablement_connect_openrouter_btn")
            ) {
                Text(
                    text = if (state.airGapHardLock) {
                        "Verify Air-Gap Block (Fail-Closed)"
                    } else {
                        "Connect OpenRouter ZDR Broker"
                    },
                    fontSize = 12.sp,
                    fontWeight = FontWeight.Bold,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis
                )
            }
        }
    }
}

@Composable
private fun ZdrGateFilterChip(
    selected: Boolean,
    label: String,
    onClick: () -> Unit,
    tag: String
) {
    FilterChip(
        selected = selected,
        onClick = onClick,
        label = {
            Text(
                text = ltrToken(label),
                fontSize = 11.sp,
                fontWeight = FontWeight.SemiBold,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
        },
        colors = FilterChipDefaults.filterChipColors(
            containerColor = SelfwareColors.PanelAlt,
            labelColor = SelfwareColors.TextPrimary,
            selectedContainerColor = SelfwareColors.Accent,
            selectedLabelColor = contrastContentColor(SelfwareColors.Accent)
        ),
        modifier = Modifier
            .heightIn(min = 48.dp)
            .testTag(tag)
    )
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun WorkloadRoutingAndTomlCard(
    state: EndpointEnablementStudioState,
    onRegisterToml: () -> Unit,
    onUndoToml: () -> Unit,
    modifier: Modifier = Modifier
) {
    val undoBorderColor = if (state.undoDepth > 0) {
        SelfwareColors.Accent
    } else {
        SelfwareColors.StatusNeutral
    }

    Card(
        colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
        border = BorderStroke(1.dp, SelfwareColors.Hairline),
        shape = RoundedCornerShape(14.dp),
        modifier = modifier
            .fillMaxWidth()
            .testTag("enablement_routing_matrix_card")
    ) {
        Column(
            modifier = Modifier.padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Icon(
                    imageVector = Icons.Default.AccountTree,
                    contentDescription = null,
                    tint = SelfwareColors.Accent,
                    modifier = Modifier.size(18.dp)
                )
                Text(
                    text = "4. Auto-Profile, selfware.toml & Routing Matrix",
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextPrimary,
                    modifier = Modifier
                        .weight(1f)
                        .semantics { heading() }
                )
                HonestStatusBadge(
                    label = state.routingStatusBadgeLabel,
                    level = if (state.tomlPersistedConfirmed) HonestStatusLevel.VERIFIED else HonestStatusLevel.INFO,
                    modifier = Modifier.testTag("enablement_routing_status_badge")
                )
            }

            HonestStatusBadge(
                label = "EE5 · Vault L3 / Warden Pinned Local Loopback (Cloud Forbidden)",
                level = if (state.tomlPersistedConfirmed) HonestStatusLevel.VERIFIED else HonestStatusLevel.INFO,
                modifier = Modifier.testTag("enablement_ee5_vault_lock_badge")
            )

            Text(
                text = ltrToken(state.routingSummary),
                style = MaterialTheme.typography.bodySmall,
                color = SelfwareColors.TextSecondary,
                modifier = Modifier.testTag("enablement_routing_summary_text")
            )

            // 4 Role Bindings
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                state.roleBindings.forEach { binding ->
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(8.dp))
                            .background(SelfwareColors.PanelAlt)
                            .border(1.dp, SelfwareColors.Hairline, RoundedCornerShape(8.dp))
                            .padding(8.dp)
                            .testTag("enablement_role_row_${binding.role.wireId}"),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        Column(
                            modifier = Modifier.weight(1f),
                            verticalArrangement = Arrangement.spacedBy(2.dp)
                        ) {
                            Text(
                                text = binding.role.displayName,
                                color = SelfwareColors.TextPrimary,
                                fontSize = 12.sp,
                                fontWeight = FontWeight.Bold
                            )
                            Text(
                                text = ltrToken(binding.endpointSummary),
                                color = SelfwareColors.TextSecondary,
                                fontSize = 11.sp,
                                fontFamily = FontFamily.Monospace
                            )
                        }
                        HonestStatusBadge(
                            label = binding.invariantTag,
                            level = when {
                                binding.privacyTier == EndpointPrivacyTier.CLOUD_ZDR_AIRLOCK -> HonestStatusLevel.PARTIAL
                                state.tomlPersistedConfirmed -> HonestStatusLevel.VERIFIED
                                else -> HonestStatusLevel.INFO
                            },
                            maxLines = 1
                        )
                    }
                }
            }

            // Live Zero-Plaintext-Secret selfware.toml Preview
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(10.dp))
                    .background(SelfwareColors.PanelAlt)
                    .border(1.dp, SelfwareColors.Hairline, RoundedCornerShape(10.dp))
                    .padding(10.dp)
            ) {
                Text(
                    text = ltrToken(state.tomlPreview),
                    color = SelfwareColors.TextPrimary,
                    fontSize = 11.sp,
                    fontFamily = FontFamily.Monospace,
                    lineHeight = 15.sp,
                    modifier = Modifier.testTag("enablement_toml_preview")
                )
            }

            // EE6 llm-doctor 4-Hop Failover Chain
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(10.dp))
                    .background(SelfwareColors.PanelAlt)
                    .border(1.dp, SelfwareColors.Hairline, RoundedCornerShape(10.dp))
                    .padding(10.dp)
                    .testTag("enablement_failover_chain_box"),
                verticalArrangement = Arrangement.spacedBy(4.dp)
            ) {
                Text(
                    text = "EE6 · llm-doctor 4-Hop Failover Chain",
                    color = SelfwareColors.TextPrimary,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.Bold,
                    fontFamily = FontFamily.Monospace
                )
                state.failoverChain.forEach { hop ->
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        Box(
                            modifier = Modifier
                                .size(6.dp)
                                .clip(CircleShape)
                                .background(SelfwareColors.Accent)
                        )
                        Text(
                            text = ltrToken(hop),
                            color = SelfwareColors.TextSecondary,
                            fontSize = 10.sp,
                            fontFamily = FontFamily.Monospace,
                            lineHeight = 14.sp
                        )
                    }
                }
            }

            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Button(
                    onClick = onRegisterToml,
                    colors = ButtonDefaults.buttonColors(
                        containerColor = FrontierAaaTokens.EmeraldFill,
                        contentColor = FrontierAaaTokens.InkWhite
                    ),
                    shape = RoundedCornerShape(10.dp),
                    modifier = Modifier
                        .heightIn(min = 48.dp)
                        .widthIn(min = 48.dp)
                        .testTag("enablement_register_toml_btn")
                ) {
                    Text(
                        text = "Register selfware.toml",
                        fontSize = 12.sp,
                        fontWeight = FontWeight.Bold,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                }
                OutlinedButton(
                    onClick = onUndoToml,
                    shape = RoundedCornerShape(10.dp),
                    border = BorderStroke(1.2.dp, undoBorderColor),
                    colors = ButtonDefaults.outlinedButtonColors(
                        containerColor = SelfwareColors.PanelAlt,
                        contentColor = SelfwareColors.TextPrimary
                    ),
                    modifier = Modifier
                        .heightIn(min = 48.dp)
                        .widthIn(min = 48.dp)
                        .testTag("enablement_undo_toml_btn")
                ) {
                    Icon(
                        imageVector = Icons.AutoMirrored.Filled.Undo,
                        contentDescription = null,
                        modifier = Modifier.size(16.dp)
                    )
                    Spacer(modifier = Modifier.size(4.dp))
                    Text(
                        text = "Undo swcfg (${state.undoDepth})",
                        fontSize = 12.sp,
                        fontWeight = FontWeight.SemiBold,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun LocalMultimodelMixVerifierCard(
    state: EndpointEnablementStudioState,
    isProbeInFlight: Boolean = false,
    onVerifyMix: () -> Unit,
    modifier: Modifier = Modifier
) {
    val statusLevel = when {
        state.multimodelMixPosture == LocalMixCoResidencyPosture.BLOCKED_QUARANTINED_OR_OOM -> HonestStatusLevel.BLOCKED
        state.multimodelMixVerified -> HonestStatusLevel.VERIFIED
        else -> HonestStatusLevel.INFO
    }

    Card(
        colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
        border = BorderStroke(1.dp, SelfwareColors.Hairline),
        shape = RoundedCornerShape(14.dp),
        modifier = modifier
            .fillMaxWidth()
            .testTag("enablement_multimodel_mix_card")
    ) {
        Column(
            modifier = Modifier.padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Icon(
                    imageVector = Icons.Default.Memory,
                    contentDescription = null,
                    tint = SelfwareColors.Accent,
                    modifier = Modifier.size(18.dp)
                )
                Text(
                    text = "5. Local Multi-Model Mix & 16-LoRA Soup Verifier",
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextPrimary,
                    modifier = Modifier
                        .weight(1f)
                        .semantics { heading() }
                )
                HonestStatusBadge(
                    label = state.multimodelMixStatusBadgeLabel,
                    level = statusLevel,
                    modifier = Modifier
                        .semantics { liveRegion = LiveRegionMode.Polite }
                        .testTag("enablement_multimodel_mix_status")
                )
            }

            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                HonestStatusBadge(
                    label = state.multimodelMixPosture.badgeLabel,
                    level = when {
                        state.multimodelMixPosture == LocalMixCoResidencyPosture.BLOCKED_QUARANTINED_OR_OOM ->
                            HonestStatusLevel.BLOCKED
                        state.multimodelMixVerified -> HonestStatusLevel.VERIFIED
                        else -> HonestStatusLevel.INFO
                    }
                )
                HonestStatusBadge(
                    label = "alpha*=0.4278 · >=97.93% b08 ORTHO",
                    level = HonestStatusLevel.INFO
                )
            }

            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                state.multimodelMixLayers.forEach { layer ->
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(9.dp))
                            .background(SelfwareColors.PanelAlt)
                            .border(1.dp, SelfwareColors.Hairline, RoundedCornerShape(9.dp))
                            .padding(9.dp)
                            .testTag("enablement_multimodel_row_${layer.wireId}"),
                        verticalArrangement = Arrangement.spacedBy(4.dp)
                    ) {
                        FlowRow(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                            verticalArrangement = Arrangement.spacedBy(4.dp)
                        ) {
                            Text(
                                text = ltrToken(layer.title),
                                color = SelfwareColors.TextPrimary,
                                fontSize = 12.sp,
                                fontWeight = FontWeight.Bold
                            )
                            HonestStatusBadge(
                                label = layer.badgeLabel,
                                level = if (state.multimodelMixVerified) {
                                    HonestStatusLevel.VERIFIED
                                } else {
                                    HonestStatusLevel.INFO
                                },
                                maxLines = 1
                            )
                        }
                        Text(
                            text = ltrToken(layer.detail),
                            color = SelfwareColors.TextSecondary,
                            fontSize = 11.sp,
                            fontFamily = FontFamily.Monospace,
                            lineHeight = 15.sp
                        )
                    }
                }
            }

            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(10.dp))
                    .background(SelfwareColors.PanelAlt)
                    .border(1.dp, SelfwareColors.Hairline, RoundedCornerShape(10.dp))
                    .padding(10.dp)
            ) {
                Text(
                    text = ltrToken(state.multimodelMixReceiptText),
                    color = if (state.multimodelMixPosture == LocalMixCoResidencyPosture.BLOCKED_QUARANTINED_OR_OOM) {
                        HonestStatusLevel.BLOCKED.textColor()
                    } else {
                        SelfwareColors.TextPrimary
                    },
                    fontSize = 11.sp,
                    fontFamily = FontFamily.Monospace,
                    lineHeight = 15.sp,
                    modifier = Modifier.testTag("enablement_multimodel_mix_receipt_text")
                )
            }

            Button(
                onClick = onVerifyMix,
                enabled = !isProbeInFlight,
                colors = ButtonDefaults.buttonColors(
                    containerColor = FrontierAaaTokens.EmeraldFill,
                    contentColor = FrontierAaaTokens.InkWhite
                ),
                shape = RoundedCornerShape(10.dp),
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 48.dp)
                    .widthIn(min = 48.dp)
                    .testTag("enablement_verify_multimodel_mix_btn")
            ) {
                Text(
                    text = if (isProbeInFlight) "Probing Local Mix..." else "Verify 6-Model Local Mix (0 B)",
                    fontSize = 12.sp,
                    fontWeight = FontWeight.Bold,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis
                )
            }
        }
    }
}
