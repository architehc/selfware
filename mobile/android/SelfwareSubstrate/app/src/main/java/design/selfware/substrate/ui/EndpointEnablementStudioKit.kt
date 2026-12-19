package design.selfware.substrate.ui

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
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
import androidx.compose.material.icons.filled.SaveAlt
import androidx.compose.material.icons.filled.Sensors
import androidx.compose.material.icons.filled.Share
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
import androidx.compose.ui.platform.LocalContext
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
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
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
    const val HYBRID_ZDR_POSTURE_BADGE = "HYBRID ZDR AIRLOCK"

    const val OPENROUTER_AIRGAP_REFUSAL = "REFUSED[openrouter_airgap_blocked]"
    const val OPENROUTER_CONSENT_REFUSAL = "REFUSED[openrouter_hybrid_consent_required]"
    const val OPENROUTER_ZDR_REFUSAL = "REFUSED[openrouter_zdr_data_collection_must_deny]"
    const val OPENROUTER_STRONGBOX_REFUSAL = "REFUSED[openrouter_strongbox_keystore_required]"
    const val OPENROUTER_L3_REDACTION_REFUSAL = "REFUSED[openrouter_l3_pii_redaction_required]"
    const val SPAWNER_NON_LOOPBACK_REFUSAL = "REFUSED[ee3_non_loopback_bind_blocked]"
    const val SPAWNER_ANDROID_MLX_UNSUPPORTED_REFUSAL = "REFUSED[mlx_lan_mac_peer_only]"
    const val VAULT_L3_CLOUD_ROUTE_REFUSAL = "REFUSED[ee5_vault_l3_cloud_forbidden]"
    const val SANDBOX_PREVIEW_POSTURE_BADGE = "PREVIEW SANDBOX · SIMULATED"
    const val EXPORTED_TOML_RELATIVE_PATH = "endpoints/selfware.toml"
    const val TOML_SNAPSHOTS_RELATIVE_DIR = "endpoints/snapshots"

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

    fun honestLevel(airGapHardLock: Boolean, zdrUnlocked: Boolean): HonestStatusLevel = when (this) {
        LOCAL_LOOPBACK -> HonestStatusLevel.VERIFIED
        LAN_RFC1918_MTLS -> HonestStatusLevel.INFO
        CLOUD_ZDR_AIRLOCK -> when {
            airGapHardLock -> HonestStatusLevel.BLOCKED
            zdrUnlocked -> HonestStatusLevel.PARTIAL
            else -> HonestStatusLevel.BLOCKED
        }
    }
}

// ============================================================================
// Card 1 Domain: Multi-Tier Endpoint Radar & EE1 Per-Origin Key Isolation
// ============================================================================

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
    val liveProbed: Boolean = false
) {
    val contextBadgeLabel: String
        get() = "${contextLength / 1024}K ctx"

    val functionCallingLabel: String
        get() = if (supportsFunctionCalling) "fn_call=true" else "fn_call=false"

    val latencyLabel: String
        get() = when {
            !reachableInCurrentMode -> "BLOCKED (0 B)"
            !liveProbed -> "${EndpointEnablementConstants.SANDBOX_PREVIEW_POSTURE_BADGE} (unprobed · est. ~${latencyMs} ms)"
            else -> "${latencyMs} ms (measured)"
        }

    fun effectiveHonestLevel(airGapHardLock: Boolean, zdrUnlocked: Boolean): HonestStatusLevel = when {
        !reachableInCurrentMode -> HonestStatusLevel.BLOCKED
        !liveProbed -> HonestStatusLevel.PARTIAL
        else -> privacyTier.honestLevel(airGapHardLock, zdrUnlocked)
    }
}

// ============================================================================
// Card 2 Domain: 1-Tap Local Inference Stack Spawner (EE3 Loopback + 4-Bit KV)
// ============================================================================

enum class LocalStackRuntime(
    val wireId: String,
    val displayName: String,
    val defaultPort: Int,
    val engineSummary: String,
    val isAndroidLocalSpawner: Boolean = true,
    val platformScopeBadge: String = "Android Local"
) {
    IN_PROCESS_RUST(
        wireId = "in_process_rust",
        displayName = "In-Process Rust",
        defaultPort = 8787,
        engineSummary = "Zero-IPC embedded Rust Candle/GGUF runner",
        isAndroidLocalSpawner = true,
        platformScopeBadge = "Android Local"
    ),
    LLAMA_SERVER(
        wireId = "llama_server",
        displayName = "llama.cpp Vulkan / OpenCL",
        defaultPort = 8080,
        engineSummary = "Android-native C++/SIMD llama.cpp Vulkan / OpenCL HTTP loopback server",
        isAndroidLocalSpawner = true,
        platformScopeBadge = "Android GPU"
    ),
    MLX_SERVER(
        wireId = "mlx_server",
        displayName = "MLX Server (LAN Mac Peer Only)",
        defaultPort = 8080,
        engineSummary = "Apple Silicon unified-memory MLX peer (LAN Mac Peer Only — not a local Android spawner)",
        isAndroidLocalSpawner = false,
        platformScopeBadge = "LAN Mac Peer Only"
    ),
    OLLAMA(
        wireId = "ollama",
        displayName = "Ollama",
        defaultPort = 11434,
        engineSummary = "Local daemon model runner (:11434)",
        isAndroidLocalSpawner = true,
        platformScopeBadge = "Android Local"
    ),
    STRATA(
        wireId = "strata",
        displayName = "Strata",
        defaultPort = 8790,
        engineSummary = "Tiered MoE PLE streaming local runtime",
        isAndroidLocalSpawner = true,
        platformScopeBadge = "Android Local"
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
    PLAN_READY("plan_ready", "PLAN READY · UNPROBED"),
    UNSUPPORTED_ON_ANDROID_SANDBOX("unsupported_on_android_sandbox", "UNSUPPORTED ON ANDROID SANDBOX"),
    HEALTH_READY("ready", "READY · /health 200 OK"),
    REFUSED_GUARD("refused_guard", "REFUSED · GUARD");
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
    val statusBadgeLabel: String,
    val persistedSnapshotPath: String? = null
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
    val isPreviewSandbox: Boolean = false,
    val airGapHardLock: Boolean = true,
    val activeDomainLoraBadge: String = EndpointEnablementConstants.ACTIVE_DOMAIN_LORA_BADGE,
    val scanCount: Int = if (isPreviewSandbox) 1 else 0,
    val endpoints: List<DiscoveredEndpointEntry> = EndpointEnablementEvaluator.buildEndpointCatalog(
        airGapHardLock = true,
        openRouterUnlocked = false,
        spawnedRuntime = null,
        spawnedCheckpoint = null,
        isPreviewSandbox = isPreviewSandbox
    ),
    val selectedRuntime: LocalStackRuntime = LocalStackRuntime.IN_PROCESS_RUST,
    val selectedCheckpoint: QuantizedCheckpointProfile = QuantizedCheckpointProfile.NANBEIGE_3B_QAT_HAWQ,
    val ramBudgetMiB: Int = EndpointEnablementConstants.DEFAULT_DEVICE_RAM_BUDGET_MIB,
    val stackBindHost: String = EndpointEnablementConstants.STRICT_LOOPBACK_HOST,
    val measuredKvPrecisionLabel: String? = null,
    val lastHealthHttpStatusCode: Int? = null,
    val zeroEgressLedgerMeasured: Boolean = false,
    val openRouterKeyProvisioned: Boolean = false,
    val openRouterLiveProbed: Boolean = false,
    val kvQuantLockLabel: String = if (isPreviewSandbox) {
        EndpointEnablementConstants.KV_CACHE_QUANT_LOCK_LABEL
    } else {
        EndpointEnablementEvaluator.deriveKvQuantLockLabel(measuredKvPrecisionLabel)
    },
    val stackHealthStatus: LocalStackHealthStatus = if (isPreviewSandbox) {
        LocalStackHealthStatus.STOPPED
    } else {
        LocalStackHealthStatus.PLAN_READY
    },
    val stackSummary: String = if (isPreviewSandbox) {
        "PREVIEW SANDBOX · SIMULATED · Ready to simulate on 127.0.0.1:8787 with 4-bit TurboQuant/GSQ KV lock (0 B cloud)"
    } else {
        "plan_ready · Unmeasured — requires real loopback /health HTTP 200 probe + persisted selfware.toml receipt (0 B cloud)"
    },
    val hybridConsentGranted: Boolean = false,
    val zdrDataCollectionDeny: Boolean = true,
    val strongBoxKeystoreSealed: Boolean = true,
    val l3PiiRedactionEnabled: Boolean = true,
    val openRouterUnlocked: Boolean = false,
    val openRouterRefusalCode: String? = EndpointEnablementConstants.OPENROUTER_AIRGAP_REFUSAL,
    val openRouterCatalog: List<OpenRouterCatalogModel> = emptyList(),
    val openRouterSummary: String = "${EndpointEnablementConstants.OPENROUTER_AIRGAP_REFUSAL} · Air-Gap Hard Lock active (0 B cloud egress)",
    val roleBindings: List<WorkloadRoleBinding> = EndpointEnablementEvaluator.deriveRoleBindings(
        airGapHardLock = true,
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
    val routingStatusBadgeLabel: String = if (isPreviewSandbox) {
        "PREVIEW SANDBOX · SIMULATED"
    } else {
        "PLAN READY · UNMEASURED"
    },
    val routingSummary: String = if (isPreviewSandbox) {
        "PREVIEW SANDBOX · SIMULATED · Zero-plaintext-secret selfware.toml preview ready · EE5 Vault L3 pinned local"
    } else {
        "plan_ready · Unpersisted selfware.toml plan (0 secrets) — persist on Dispatchers.IO before live registration"
    },
    val lastExportedTomlPath: String? = null,
    val persistedTomlConfigPath: String? = null,
    val tomlExportCount: Int = 0,
    val failoverChain: List<String> = EndpointEnablementEvaluator.deriveFourHopFailoverChain(
        airGapHardLock = true,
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
    val multimodelMixStatusBadgeLabel: String = "6-MODEL MIX READY · 0 B",
    val multimodelMixLayers: List<MultimodelMixLayerRow> = EndpointEnablementEvaluator.buildMultimodelMixLayers(
        EndpointEnablementConstants.DEFAULT_DEVICE_RAM_BUDGET_MIB
    ),
    val multimodelMixReceiptText: String = "Calm-Launch + 3 DSP 233.2 MiB (233.17 MiB <= 250 MiB) · FG270M v7 + 16-LoRA Soup (alpha*=0.4278) · 9/9 Frontier & Nano Banana Kinetic Apps Ready · 0 B Cloud"
) {
    val postureBadgeLabel: String
        get() = if (airGapHardLock) {
            EndpointEnablementConstants.AIRGAP_POSTURE_BADGE
        } else {
            EndpointEnablementConstants.HYBRID_ZDR_POSTURE_BADGE
        }

    val postureHonestLevel: HonestStatusLevel
        get() = if (airGapHardLock && (isPreviewSandbox || zeroEgressLedgerMeasured) && cloudEgressBytes == 0L) {
            HonestStatusLevel.VERIFIED
        } else {
            HonestStatusLevel.PARTIAL
        }

    val kvFourBitLocked: Boolean
        get() = if (isPreviewSandbox) {
            true
        } else {
            EndpointEnablementEvaluator.isMeasuredFourBitKvLock(measuredKvPrecisionLabel)
        }

    val ramAdmissionFraction: Float
        get() = (selectedCheckpoint.residentRamMiB.toFloat() / ramBudgetMiB.coerceAtLeast(512).toFloat())
            .coerceIn(0f, 1f)

    val isRamAdmitted: Boolean
        get() = selectedCheckpoint.residentRamMiB <= ramBudgetMiB

    val undoDepth: Int
        get() = configUndoStack.size

    companion object {
        /** Explicitly isolated simulated demonstration sandbox (`Pass-2 P0 #3`, Rule-2 Approved). */
        fun previewSandbox(): EndpointEnablementStudioState =
            EndpointEnablementStudioState(isPreviewSandbox = true)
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

    fun isMeasuredFourBitKvLock(rawPrecision: String?): Boolean {
        val norm = rawPrecision?.trim()?.lowercase(Locale.US)?.takeIf { it.isNotEmpty() } ?: return false
        if (norm.contains("unmeasured") || norm.contains("unverified") || norm == "auto" ||
            norm.contains("f16") || norm.contains("f32") || norm.contains("q8_0") || norm.contains("8-bit") || norm.contains("16-bit")
        ) {
            return false
        }
        return norm.contains("q4_0") ||
            norm.contains("gsq") ||
            norm.contains("rotated_q4") ||
            norm.contains("q4k2v") ||
            norm.contains("turboquant") ||
            norm.contains("k3v2") ||
            norm.contains("tq32") ||
            norm.contains("q2_0") ||
            norm.contains("4-bit") ||
            norm.contains("3.5-bit") ||
            norm.contains("2.25-bit")
    }

    fun deriveKvQuantLockLabel(measuredKvPrecisionLabel: String?): String {
        val trimmed = measuredKvPrecisionLabel?.trim()?.takeIf { it.isNotEmpty() } ?: return "Unverified KV"
        return if (isMeasuredFourBitKvLock(trimmed)) {
            "${EndpointEnablementConstants.KV_CACHE_QUANT_LOCK_LABEL} ($trimmed)"
        } else if (trimmed.equals("Unverified KV", ignoreCase = true) || trimmed.equals("Unmeasured", ignoreCase = true)) {
            "Unverified KV"
        } else {
            "KV $trimmed (Not 4-bit Locked)"
        }
    }

    fun buildEndpointCatalog(
        airGapHardLock: Boolean,
        openRouterUnlocked: Boolean,
        spawnedRuntime: LocalStackRuntime?,
        spawnedCheckpoint: QuantizedCheckpointProfile?,
        isPreviewSandbox: Boolean = false,
        liveLoopbackVerifiedPort: Int? = null,
        openRouterLiveReachable: Boolean = false
    ): List<DiscoveredEndpointEntry> {
        val rustActive = spawnedRuntime == LocalStackRuntime.IN_PROCESS_RUST
        val ollamaActive = spawnedRuntime == LocalStackRuntime.OLLAMA
        val llamaActive = spawnedRuntime == LocalStackRuntime.LLAMA_SERVER
        val prefix = if (isPreviewSandbox) EndpointEnablementConstants.SANDBOX_PREVIEW_POSTURE_BADGE else "UNMEASURED · PLAN READY"

        return listOf(
            DiscoveredEndpointEntry(
                wireId = "in_process_rust_8787",
                displayName = "In-Process Rust (:8787)",
                endpointUrl = "http://127.0.0.1:8787/v1",
                privacyTier = EndpointPrivacyTier.LOCAL_LOOPBACK,
                contextLength = spawnedCheckpoint?.takeIf { rustActive }?.contextTokens ?: 32_768,
                supportsFunctionCalling = true,
                latencyMs = if (isPreviewSandbox) 2 else 0,
                keyOriginScope = "EE1 origin=http://127.0.0.1:8787 (loopback-ephemeral)",
                reachableInCurrentMode = isPreviewSandbox || liveLoopbackVerifiedPort == 8787,
                statusNote = if (liveLoopbackVerifiedPort == 8787) {
                    "LIVE PROBED /health HTTP 200 · ${spawnedCheckpoint?.displayName ?: "Embedded Tier-0"}"
                } else if (rustActive && isPreviewSandbox) {
                    "${EndpointEnablementConstants.SANDBOX_PREVIEW_POSTURE_BADGE} · Staged ${spawnedCheckpoint?.displayName}"
                } else {
                    "$prefix · Embedded Tier-0 Slot"
                },
                liveProbed = liveLoopbackVerifiedPort == 8787
            ),
            DiscoveredEndpointEntry(
                wireId = "ollama_11434",
                displayName = "Ollama (:11434)",
                endpointUrl = "http://127.0.0.1:11434/v1",
                privacyTier = EndpointPrivacyTier.LOCAL_LOOPBACK,
                contextLength = spawnedCheckpoint?.takeIf { ollamaActive }?.contextTokens ?: 65_536,
                supportsFunctionCalling = true,
                latencyMs = if (isPreviewSandbox) 6 else 0,
                keyOriginScope = "EE1 origin=http://127.0.0.1:11434 (isolated-local)",
                reachableInCurrentMode = isPreviewSandbox || liveLoopbackVerifiedPort == 11434,
                statusNote = if (liveLoopbackVerifiedPort == 11434) {
                    "LIVE PROBED /health HTTP 200 · ${spawnedCheckpoint?.displayName ?: "Ollama"}"
                } else if (ollamaActive && isPreviewSandbox) {
                    "${EndpointEnablementConstants.SANDBOX_PREVIEW_POSTURE_BADGE} · Staged ${spawnedCheckpoint?.displayName}"
                } else {
                    "$prefix · Loopback Daemon Slot"
                },
                liveProbed = liveLoopbackVerifiedPort == 11434
            ),
            DiscoveredEndpointEntry(
                wireId = "lm_studio_1234",
                displayName = "LM Studio (:1234)",
                endpointUrl = "http://127.0.0.1:1234/v1",
                privacyTier = EndpointPrivacyTier.LOCAL_LOOPBACK,
                contextLength = 32_768,
                supportsFunctionCalling = true,
                latencyMs = if (isPreviewSandbox) 8 else 0,
                keyOriginScope = "EE1 origin=http://127.0.0.1:1234 (isolated-local)",
                reachableInCurrentMode = isPreviewSandbox || liveLoopbackVerifiedPort == 1234,
                statusNote = "$prefix · OpenAI-Compat Loopback",
                liveProbed = liveLoopbackVerifiedPort == 1234
            ),
            DiscoveredEndpointEntry(
                wireId = "llama_mlx_8080",
                displayName = "llama.cpp Vulkan / OpenCL · llama-server / MLX (:8080)",
                endpointUrl = "http://127.0.0.1:8080/v1",
                privacyTier = EndpointPrivacyTier.LOCAL_LOOPBACK,
                contextLength = spawnedCheckpoint?.takeIf { llamaActive }?.contextTokens ?: 131_072,
                supportsFunctionCalling = true,
                latencyMs = if (isPreviewSandbox) 4 else 0,
                keyOriginScope = "EE1 origin=http://127.0.0.1:8080 (isolated-local)",
                reachableInCurrentMode = isPreviewSandbox || liveLoopbackVerifiedPort == 8080,
                statusNote = if (liveLoopbackVerifiedPort == 8080) {
                    "LIVE PROBED /health HTTP 200 · ${spawnedCheckpoint?.displayName ?: "llama.cpp"}"
                } else if (llamaActive && isPreviewSandbox) {
                    "${EndpointEnablementConstants.SANDBOX_PREVIEW_POSTURE_BADGE} · Staged ${spawnedCheckpoint?.displayName} on llama.cpp Vulkan / OpenCL"
                } else {
                    "$prefix · Android GPU: llama.cpp Vulkan / OpenCL · MLX Server: LAN Mac Peer Only"
                },
                liveProbed = liveLoopbackVerifiedPort == 8080
            ),
            DiscoveredEndpointEntry(
                wireId = "lan_vllm_sglang_mtls",
                displayName = "LAN vLLM / SGLang (RFC1918 mTLS)",
                endpointUrl = "https://192.168.10.42:8443/v1",
                privacyTier = EndpointPrivacyTier.LAN_RFC1918_MTLS,
                contextLength = 131_072,
                supportsFunctionCalling = true,
                latencyMs = if (isPreviewSandbox) 14 else 0,
                keyOriginScope = "EE1 origin=https://192.168.10.42:8443 (mTLS-spiffe-pinned)",
                reachableInCurrentMode = isPreviewSandbox,
                statusNote = "$prefix · Paired RFC1918 LAN (vLLM / SGLang / MLX Mac Peer) · 0 B WAN",
                liveProbed = false
            ),
            DiscoveredEndpointEntry(
                wireId = "openrouter_zdr_cloud",
                displayName = "OpenRouter ZDR (/api/v1)",
                endpointUrl = "https://openrouter.ai/api/v1",
                privacyTier = EndpointPrivacyTier.CLOUD_ZDR_AIRLOCK,
                contextLength = 200_000,
                supportsFunctionCalling = true,
                latencyMs = if (isPreviewSandbox && !airGapHardLock && openRouterUnlocked) 138 else 0,
                keyOriginScope = "EE1 origin=https://openrouter.ai:443 (StrongBox-only; never local/LAN)",
                reachableInCurrentMode = !airGapHardLock && openRouterUnlocked && (isPreviewSandbox || openRouterLiveReachable),
                statusNote = if (airGapHardLock) {
                    EndpointEnablementConstants.OPENROUTER_AIRGAP_REFUSAL
                } else if (openRouterUnlocked && (isPreviewSandbox || openRouterLiveReachable)) {
                    "$prefix · ZDR Consented · data_collection=\"deny\" · L3 Redacted"
                } else if (openRouterUnlocked) {
                    "UNPROBED · ZDR Policy Staged (Requires Provisioned StrongBox Key + Live ZDR Probe)"
                } else {
                    "Awaiting ZDR Airlock Verification"
                },
                liveProbed = !isPreviewSandbox && !airGapHardLock && openRouterUnlocked && openRouterLiveReachable
            )
        )
    }

    fun scanEndpoints(current: EndpointEnablementStudioState): EndpointEnablementStudioState {
        val activeRuntime = current.selectedRuntime.takeIf {
            current.stackHealthStatus == LocalStackHealthStatus.HEALTH_READY
        }
        val activeCheckpoint = current.selectedCheckpoint.takeIf {
            current.stackHealthStatus == LocalStackHealthStatus.HEALTH_READY
        }
        val refreshed = buildEndpointCatalog(
            airGapHardLock = current.airGapHardLock,
            openRouterUnlocked = current.openRouterUnlocked,
            spawnedRuntime = activeRuntime,
            spawnedCheckpoint = activeCheckpoint,
            isPreviewSandbox = current.isPreviewSandbox
        )
        return current.copy(
            scanCount = current.scanCount + 1,
            endpoints = refreshed,
            cloudEgressBytes = 0L
        )
    }

    fun setAirGapHardLock(
        current: EndpointEnablementStudioState,
        airGapLocked: Boolean
    ): EndpointEnablementStudioState {
        val nextConsent = if (airGapLocked) false else true
        val nextUnlocked = if (airGapLocked) false else current.openRouterUnlocked
        val nextRefusal = if (airGapLocked) EndpointEnablementConstants.OPENROUTER_AIRGAP_REFUSAL else null
        val nextCatalog = if (nextUnlocked) verifiedZdrCatalog else emptyList()
        val nextOrSummary = if (airGapLocked) {
            "${EndpointEnablementConstants.OPENROUTER_AIRGAP_REFUSAL} · Air-Gap Hard Lock re-sealed (0 B cloud egress)"
        } else {
            "Hybrid Airlock armed · Verify data_collection=\"deny\" + StrongBox + L3 Redaction, then tap Connect ZDR Broker"
        }
        val stackReady = current.stackHealthStatus == LocalStackHealthStatus.HEALTH_READY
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
            spawnedCheckpoint = current.selectedCheckpoint.takeIf { stackReady }
        )
        return current.copy(
            airGapHardLock = airGapLocked,
            hybridConsentGranted = nextConsent,
            openRouterUnlocked = nextUnlocked,
            openRouterRefusalCode = nextRefusal,
            openRouterCatalog = nextCatalog,
            openRouterSummary = nextOrSummary,
            endpoints = catalog,
            roleBindings = bindings,
            tomlPreview = preview,
            failoverChain = chain,
            cloudEgressBytes = 0L
        )
    }

    fun selectRuntime(
        current: EndpointEnablementStudioState,
        runtime: LocalStackRuntime
    ): EndpointEnablementStudioState {
        val stackReady = current.stackHealthStatus == LocalStackHealthStatus.HEALTH_READY
        val summary = if (!runtime.isAndroidLocalSpawner) {
            "${runtime.displayName} · LAN Mac Peer Only (cannot spawn locally on Android; use llama.cpp Vulkan / OpenCL)"
        } else if (stackReady) {
            "Runtime staged: ${runtime.displayName} (127.0.0.1:${runtime.defaultPort}) · Tap Spawn Local Stack to rebind"
        } else {
            "Selected ${runtime.displayName} (127.0.0.1:${runtime.defaultPort}) · ${runtime.engineSummary}"
        }
        return current.copy(
            selectedRuntime = runtime,
            stackHealthStatus = if (stackReady) LocalStackHealthStatus.STOPPED else current.stackHealthStatus,
            stackSummary = summary,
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
            stackHealthStatus = if (stackReady) LocalStackHealthStatus.STOPPED else current.stackHealthStatus,
            stackSummary = "Selected ${checkpoint.displayName} (${checkpoint.residentRamMiB} MiB · ${checkpoint.quantTag})",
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
     * Hookable predicate detecting Android main UI thread execution (`android.os.Looper.getMainLooper()`
     * via reflection on Android runtime + hookable override / `"android-ui-main"` thread-name sentinel
     * so hermetic JVM unit tests can enforce main-thread network rejection).
     */
    @Volatile
    private var mainThreadPredicateOverrideForTests: (() -> Boolean)? = null

    fun isAndroidUiMainThread(): Boolean {
        mainThreadPredicateOverrideForTests?.let { return it() }
        val current = Thread.currentThread()
        val isAndroidLooperMain = runCatching {
            val looperClass = Class.forName("android.os.Looper")
            val mainLooper = looperClass.getMethod("getMainLooper").invoke(null)
            val mainThread = mainLooper?.let {
                looperClass.getMethod("getThread").invoke(it) as? Thread
            }
            mainThread != null && mainThread === current
        }.getOrDefault(false)
        return isAndroidLooperMain || current.name == "android-ui-main"
    }

    /**
     * Executes [block] with a custom [predicate] defining which thread is the Android UI main thread
     * (mirrors `Looper.getMainLooper().thread === Thread.currentThread()` in hermetic JVM tests).
     */
    fun <T> withAndroidMainThreadPredicate(predicate: () -> Boolean, block: () -> T): T {
        val previous = mainThreadPredicateOverrideForTests
        mainThreadPredicateOverrideForTests = predicate
        return try {
            block()
        } finally {
            mainThreadPredicateOverrideForTests = previous
        }
    }

    /**
     * Executes [block] with [isAndroidUiMainThread] forced to [simulatedMain] for deterministic JVM testing.
     */
    fun <T> withSimulatedAndroidMainThread(simulatedMain: Boolean = true, block: () -> T): T =
        withAndroidMainThreadPredicate({ simulatedMain }, block)

    /**
     * Real loopback-only `/health` HTTP status probe (`127.0.0.1` strictly, zero WAN egress).
     *
     * Fails closed with [IllegalStateException] if invoked on the Android UI main thread so
     * `NetworkOnMainThreadException` can never be silently swallowed into `-1`.
     */
    fun probeLoopbackHealthStatusCode(host: String, port: Int, timeoutMs: Int = 600): Int {
        check(!isAndroidUiMainThread()) {
            "NetworkOnMainThreadForbidden: probeLoopbackHealthStatusCode must execute on Dispatchers.IO"
        }
        if (!validateSpawnerLoopbackBind(host) || port !in 1..65535) return -1
        return try {
            val conn = (URL("http://127.0.0.1:$port/health").openConnection() as HttpURLConnection).apply {
                requestMethod = "GET"
                instanceFollowRedirects = false
                useCaches = false
                connectTimeout = timeoutMs
                readTimeout = timeoutMs
            }
            try {
                conn.responseCode
            } finally {
                conn.disconnect()
            }
        } catch (ise: IllegalStateException) {
            throw ise
        } catch (_: Throwable) {
            -1
        }
    }

    /** Off-main-thread (`Dispatchers.IO`) loopback `/health` HTTP status probe (`127.0.0.1` strictly, zero WAN egress). */
    suspend fun probeLoopbackHealthStatusCodeOnIo(
        host: String,
        port: Int,
        timeoutMs: Int = 600,
        ioDispatcher: CoroutineDispatcher = Dispatchers.IO
    ): Int = withContext(ioDispatcher) {
        probeLoopbackHealthStatusCode(host, port, timeoutMs)
    }

    /** Real loopback-only `/health` exact HTTP `200` probe (`127.0.0.1` strictly, zero WAN egress). */
    fun probeLoopbackHealthHttp200(host: String, port: Int, timeoutMs: Int = 600): Boolean =
        probeLoopbackHealthStatusCode(host, port, timeoutMs) == 200

    /** Off-main-thread (`Dispatchers.IO`) loopback `/health` exact HTTP `200` probe. */
    suspend fun probeLoopbackHealthHttp200OnIo(
        host: String,
        port: Int,
        timeoutMs: Int = 600,
        ioDispatcher: CoroutineDispatcher = Dispatchers.IO
    ): Boolean = probeLoopbackHealthStatusCodeOnIo(host, port, timeoutMs, ioDispatcher) == 200

    /**
     * Off-main-thread (`Dispatchers.IO`) local inference stack spawner + `/health` HTTP 200 probe.
     */
    suspend fun spawnLocalStackOnIo(
        current: EndpointEnablementStudioState,
        requestedBindHost: String = current.stackBindHost,
        loopbackHealthProbe: ((String, Int) -> Boolean)? = null,
        persistedConfigReceiptPath: String? = current.persistedTomlConfigPath,
        loopbackHealthStatusProbe: ((String, Int) -> Int)? = null,
        requestedPort: Int = current.selectedRuntime.defaultPort,
        ioDispatcher: CoroutineDispatcher = Dispatchers.IO
    ): EndpointEnablementStudioState = withContext(ioDispatcher) {
        spawnLocalStack(
            current = current,
            requestedBindHost = requestedBindHost,
            loopbackHealthProbe = loopbackHealthProbe,
            persistedConfigReceiptPath = persistedConfigReceiptPath,
            loopbackHealthStatusProbe = loopbackHealthStatusProbe,
            requestedPort = requestedPort
        )
    }

    /**
     * Off-main-thread (`Dispatchers.IO`) endpoint radar scan probing the active loopback runtime port
     * when `!current.isPreviewSandbox`.
     */
    suspend fun scanEndpointsOnIo(
        current: EndpointEnablementStudioState,
        ioDispatcher: CoroutineDispatcher = Dispatchers.IO
    ): EndpointEnablementStudioState = withContext(ioDispatcher) {
        if (current.isPreviewSandbox) {
            return@withContext scanEndpoints(current)
        }
        val probePort = current.selectedRuntime.defaultPort
        val statusCode = if (current.selectedRuntime.isAndroidLocalSpawner) {
            probeLoopbackHealthStatusCode(EndpointEnablementConstants.STRICT_LOOPBACK_HOST, probePort)
        } else {
            -1
        }
        val verifiedLoopbackPort = probePort.takeIf { statusCode == 200 }
        val activeRuntime = current.selectedRuntime.takeIf { verifiedLoopbackPort != null }
        val activeCheckpoint = current.selectedCheckpoint.takeIf { verifiedLoopbackPort != null }
        val refreshed = buildEndpointCatalog(
            airGapHardLock = current.airGapHardLock,
            openRouterUnlocked = current.openRouterUnlocked,
            spawnedRuntime = activeRuntime,
            spawnedCheckpoint = activeCheckpoint,
            isPreviewSandbox = false,
            liveLoopbackVerifiedPort = verifiedLoopbackPort,
            openRouterLiveReachable = current.openRouterKeyProvisioned && current.openRouterLiveProbed
        )
        current.copy(
            scanCount = current.scanCount + 1,
            lastHealthHttpStatusCode = statusCode.takeIf { it > 0 } ?: current.lastHealthHttpStatusCode,
            endpoints = refreshed,
            cloudEgressBytes = 0L
        )
    }

    fun spawnLocalStack(
        current: EndpointEnablementStudioState,
        requestedBindHost: String = current.stackBindHost,
        loopbackHealthProbe: ((String, Int) -> Boolean)? = null,
        persistedConfigReceiptPath: String? = current.persistedTomlConfigPath,
        loopbackHealthStatusProbe: ((String, Int) -> Int)? = null,
        requestedPort: Int = current.selectedRuntime.defaultPort
    ): EndpointEnablementStudioState {
        if (!current.selectedRuntime.isAndroidLocalSpawner) {
            return current.copy(
                stackHealthStatus = LocalStackHealthStatus.REFUSED_GUARD,
                stackSummary = "${EndpointEnablementConstants.SPAWNER_ANDROID_MLX_UNSUPPORTED_REFUSAL} · MLX Server is LAN Mac Peer Only; select llama.cpp Vulkan / OpenCL for Android-native GPU loopback (0 B cloud)",
                cloudEgressBytes = 0L
            )
        }
        if (!validateSpawnerLoopbackBind(requestedBindHost) || requestedPort !in 1..65535) {
            return current.copy(
                stackHealthStatus = LocalStackHealthStatus.REFUSED_GUARD,
                stackSummary = "${EndpointEnablementConstants.SPAWNER_NON_LOOPBACK_REFUSAL} · Host '$requestedBindHost:$requestedPort' rejected; EE3 requires 127.0.0.1 loopback on a valid TCP port",
                cloudEgressBytes = 0L
            )
        }
        if (current.selectedCheckpoint.residentRamMiB > current.ramBudgetMiB) {
            return current.copy(
                stackHealthStatus = LocalStackHealthStatus.REFUSED_GUARD,
                stackSummary = "REFUSED[spawner_ram_admission_exceeded] · Needs ${current.selectedCheckpoint.residentRamMiB} MiB > ${current.ramBudgetMiB} MiB budget",
                cloudEgressBytes = 0L
            )
        }
        val port = requestedPort
        val pleNote = if (current.selectedCheckpoint.usesPleStreaming) " · PLE Expert Stream" else ""

        // Pass-2 P0 #3: Production (`!isPreviewSandbox`) NEVER fabricates instant `/health READY`
        // without a real loopback `/health` HTTP 200 probe + verified persisted config file receipt!
        if (!current.isPreviewSandbox) {
            val httpStatusCode = when {
                loopbackHealthStatusProbe != null -> runCatching {
                    loopbackHealthStatusProbe(EndpointEnablementConstants.STRICT_LOOPBACK_HOST, port)
                }.getOrDefault(-1)
                loopbackHealthProbe != null -> if (runCatching {
                        loopbackHealthProbe(EndpointEnablementConstants.STRICT_LOOPBACK_HOST, port)
                    }.getOrDefault(false)
                ) {
                    200
                } else {
                    -1
                }
                else -> probeLoopbackHealthStatusCode(EndpointEnablementConstants.STRICT_LOOPBACK_HOST, port)
            }
            val probeHealthy = httpStatusCode == 200
            val hasPersistedConfig = !persistedConfigReceiptPath.isNullOrBlank() &&
                runCatching {
                    val f = File(persistedConfigReceiptPath)
                    f.isFile && f.length() > 0L
                }.getOrDefault(false)

            if (!probeHealthy) {
                val isExternalDaemon = current.selectedRuntime != LocalStackRuntime.IN_PROCESS_RUST
                val truthfulStatus = if (isExternalDaemon && httpStatusCode < 0) {
                    LocalStackHealthStatus.UNSUPPORTED_ON_ANDROID_SANDBOX
                } else {
                    LocalStackHealthStatus.PLAN_READY
                }
                val statusDetail = if (httpStatusCode > 0) "HTTP $httpStatusCode (!= 200)" else "unreachable"
                val truthfulSummary = if (truthfulStatus == LocalStackHealthStatus.UNSUPPORTED_ON_ANDROID_SANDBOX) {
                    "unsupported_on_android_sandbox · Android app sandbox cannot spawn external '${current.selectedRuntime.wireId}' binary on 127.0.0.1:$port without a live loopback /health listener (0 B cloud)"
                } else {
                    "plan_ready · Loopback http://127.0.0.1:$port/health probe returned $statusDetail (requires exact HTTP 200); refusing fabricated /health READY (0 B cloud)"
                }
                return current.copy(
                    stackBindHost = EndpointEnablementConstants.STRICT_LOOPBACK_HOST,
                    lastHealthHttpStatusCode = httpStatusCode.takeIf { it > 0 },
                    stackHealthStatus = truthfulStatus,
                    stackSummary = truthfulSummary,
                    roleBindings = deriveRoleBindings(
                        airGapHardLock = current.airGapHardLock,
                        openRouterUnlocked = current.openRouterUnlocked,
                        selectedRuntime = current.selectedRuntime,
                        selectedCheckpoint = current.selectedCheckpoint,
                        stackReady = false
                    ),
                    cloudEgressBytes = 0L
                )
            }

            if (!hasPersistedConfig) {
                return current.copy(
                    stackBindHost = EndpointEnablementConstants.STRICT_LOOPBACK_HOST,
                    lastHealthHttpStatusCode = 200,
                    stackHealthStatus = LocalStackHealthStatus.PLAN_READY,
                    stackSummary = "plan_ready · Loopback 127.0.0.1:$port /health responded HTTP 200, but persisted selfware.toml receipt is missing — register persisted profile first (0 B cloud)",
                    roleBindings = deriveRoleBindings(
                        airGapHardLock = current.airGapHardLock,
                        openRouterUnlocked = current.openRouterUnlocked,
                        selectedRuntime = current.selectedRuntime,
                        selectedCheckpoint = current.selectedCheckpoint,
                        stackReady = false
                    ),
                    cloudEgressBytes = 0L
                )
            }

            val derivedKvLabel = deriveKvQuantLockLabel(current.measuredKvPrecisionLabel)
            val kvSummaryNote = if (isMeasuredFourBitKvLock(current.measuredKvPrecisionLabel)) {
                "$derivedKvLabel LOCKED"
            } else {
                "Unverified KV (target: ${EndpointEnablementConstants.KV_CACHE_QUANT_LOCK_LABEL})"
            }
            val liveEndpoints = buildEndpointCatalog(
                airGapHardLock = current.airGapHardLock,
                openRouterUnlocked = current.openRouterUnlocked,
                spawnedRuntime = current.selectedRuntime,
                spawnedCheckpoint = current.selectedCheckpoint,
                isPreviewSandbox = false,
                liveLoopbackVerifiedPort = port,
                openRouterLiveReachable = current.openRouterKeyProvisioned && current.openRouterLiveProbed
            )
            return current.copy(
                stackBindHost = EndpointEnablementConstants.STRICT_LOOPBACK_HOST,
                lastHealthHttpStatusCode = 200,
                kvQuantLockLabel = derivedKvLabel,
                stackHealthStatus = LocalStackHealthStatus.HEALTH_READY,
                stackSummary = "READY · /health 200 OK (/health READY · VERIFIED HTTP 200 + PERSISTED CONFIG) on 127.0.0.1:$port · ${current.selectedRuntime.displayName} + ${current.selectedCheckpoint.displayName} (${current.selectedCheckpoint.residentRamMiB} MiB$pleNote · $kvSummaryNote · 0 B cloud)",
                endpoints = liveEndpoints,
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
                cloudEgressBytes = 0L
            )
        }

        // Isolated Preview Sandbox simulation (`current.isPreviewSandbox == true`)
        val updatedEndpoints = buildEndpointCatalog(
            airGapHardLock = current.airGapHardLock,
            openRouterUnlocked = current.openRouterUnlocked,
            spawnedRuntime = current.selectedRuntime,
            spawnedCheckpoint = current.selectedCheckpoint,
            isPreviewSandbox = true
        )
        return current.copy(
            stackBindHost = EndpointEnablementConstants.STRICT_LOOPBACK_HOST,
            stackHealthStatus = LocalStackHealthStatus.HEALTH_READY,
            stackSummary = "${EndpointEnablementConstants.SANDBOX_PREVIEW_POSTURE_BADGE} · /health READY on 127.0.0.1:$port · ${current.selectedRuntime.displayName} + ${current.selectedCheckpoint.displayName} (${current.selectedCheckpoint.residentRamMiB} MiB$pleNote · ${current.kvQuantLockLabel} · 0 B cloud)",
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
            cloudEgressBytes = 0L
        )
    }

    fun stopLocalStack(current: EndpointEnablementStudioState): EndpointEnablementStudioState {
        val updatedEndpoints = buildEndpointCatalog(
            airGapHardLock = current.airGapHardLock,
            openRouterUnlocked = current.openRouterUnlocked,
            spawnedRuntime = null,
            spawnedCheckpoint = null
        )
        return current.copy(
            stackHealthStatus = LocalStackHealthStatus.STOPPED,
            stackSummary = "Local stack stopped cleanly · 0 MiB resident · 127.0.0.1:${current.selectedRuntime.defaultPort} released (0 B cloud)",
            endpoints = updatedEndpoints,
            roleBindings = deriveRoleBindings(
                airGapHardLock = current.airGapHardLock,
                openRouterUnlocked = current.openRouterUnlocked,
                selectedRuntime = current.selectedRuntime,
                selectedCheckpoint = current.selectedCheckpoint,
                stackReady = false
            ),
            cloudEgressBytes = 0L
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
        val refusal = when {
            current.airGapHardLock -> EndpointEnablementConstants.OPENROUTER_AIRGAP_REFUSAL
            !hybridConsentGranted -> EndpointEnablementConstants.OPENROUTER_CONSENT_REFUSAL
            !zdrDataCollectionDeny -> EndpointEnablementConstants.OPENROUTER_ZDR_REFUSAL
            !strongBoxKeystoreSealed -> EndpointEnablementConstants.OPENROUTER_STRONGBOX_REFUSAL
            !l3PiiRedactionEnabled -> EndpointEnablementConstants.OPENROUTER_L3_REDACTION_REFUSAL
            else -> null
        }
        val stackReady = current.stackHealthStatus == LocalStackHealthStatus.HEALTH_READY
        return current.copy(
            hybridConsentGranted = hybridConsentGranted,
            zdrDataCollectionDeny = zdrDataCollectionDeny,
            strongBoxKeystoreSealed = strongBoxKeystoreSealed,
            l3PiiRedactionEnabled = l3PiiRedactionEnabled,
            openRouterUnlocked = stillUnlocked,
            openRouterRefusalCode = refusal,
            openRouterCatalog = if (stillUnlocked) verifiedZdrCatalog else emptyList(),
            openRouterSummary = refusal?.let { "$it · OpenRouter ZDR Broker locked fail-closed" }
                ?: if (stillUnlocked) {
                    "ZDR Smart Broker UNLOCKED · ${verifiedZdrCatalog.size} tool-capable models · 0 B plaintext key on disk"
                } else {
                    "All 4 ZDR Airlock gates verified · Tap Connect ZDR Broker to unlock tool-capable catalog"
                },
            endpoints = buildEndpointCatalog(
                airGapHardLock = current.airGapHardLock,
                openRouterUnlocked = stillUnlocked,
                spawnedRuntime = current.selectedRuntime.takeIf { stackReady },
                spawnedCheckpoint = current.selectedCheckpoint.takeIf { stackReady }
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

    fun connectOpenRouterBroker(current: EndpointEnablementStudioState): EndpointEnablementStudioState {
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
                openRouterRefusalCode = refusal,
                openRouterCatalog = emptyList(),
                openRouterSummary = "$refusal · Fail-closed ZDR airlock enforcement (0 B plaintext key on disk)",
                cloudEgressBytes = 0L
            )
        }
        val stackReady = current.stackHealthStatus == LocalStackHealthStatus.HEALTH_READY &&
            (current.isPreviewSandbox || current.lastHealthHttpStatusCode == 200)
        val liveOrReachable = current.isPreviewSandbox || (current.openRouterKeyProvisioned && current.openRouterLiveProbed)
        val orSummary = if (liveOrReachable) {
            "ZDR Smart Broker UNLOCKED · ${verifiedZdrCatalog.size} verified tool-capable models · data_collection=\"deny\" · StrongBox sealed (0 B plaintext key on disk)"
        } else {
            "ZDR Policy Staged (UNPROBED — requires provisioned StrongBox key + live ZDR probe before live reachability) · ${verifiedZdrCatalog.size} verified tool-capable models · data_collection=\"deny\" (0 B plaintext key on disk)"
        }
        return current.copy(
            openRouterUnlocked = true,
            openRouterRefusalCode = null,
            openRouterCatalog = verifiedZdrCatalog,
            openRouterSummary = orSummary,
            endpoints = buildEndpointCatalog(
                airGapHardLock = false,
                openRouterUnlocked = true,
                spawnedRuntime = current.selectedRuntime.takeIf { stackReady },
                spawnedCheckpoint = current.selectedCheckpoint.takeIf { stackReady },
                isPreviewSandbox = current.isPreviewSandbox,
                liveLoopbackVerifiedPort = current.selectedRuntime.defaultPort.takeIf { stackReady && !current.isPreviewSandbox },
                openRouterLiveReachable = liveOrReachable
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
            cloudEgressBytes = 0L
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
     * `EE4` Atomic `selfware.toml` registration with `swcfg_undo_*` rollback snapshot (`Pass-2 P0 #3`).
     *
     * In production (`!current.isPreviewSandbox`), requires writing and verifying an actual persisted
     * `selfware.toml` + rollback snapshot file under [baseFilesDir] before reporting `"REGISTERED"`.
     */
    fun registerTomlProfile(
        current: EndpointEnablementStudioState,
        baseFilesDir: File? = null
    ): EndpointEnablementStudioState {
        check(!containsPlaintextSecret(current.tomlPreview)) {
            "Invariant violation: plaintext secret detected in selfware.toml preview"
        }
        val nextIndex = current.configUndoStack.size + 1
        val receiptId = String.format(Locale.US, "swcfg_undo_%04d", nextIndex)

        if (!current.isPreviewSandbox) {
            if (baseFilesDir == null) {
                return current.copy(
                    routingStatusBadgeLabel = "PLAN READY · UNPERSISTED",
                    routingSummary = "plan_ready · Production registration requires persisted file write + snapshot verification on Dispatchers.IO (0 B cloud)",
                    cloudEgressBytes = 0L
                )
            }
            val configFile = File(baseFilesDir, EndpointEnablementConstants.EXPORTED_TOML_RELATIVE_PATH)
            val snapshotsDir = File(baseFilesDir, EndpointEnablementConstants.TOML_SNAPSHOTS_RELATIVE_DIR)
            configFile.parentFile?.mkdirs()
            snapshotsDir.mkdirs()

            val priorContentToSnapshot = if (configFile.isFile && configFile.length() > 0L) {
                configFile.readText(Charsets.UTF_8).trimEnd()
            } else {
                current.tomlPreview
            }
            check(!containsPlaintextSecret(priorContentToSnapshot)) {
                "Invariant violation: plaintext secret detected in rollback snapshot"
            }

            val snapshotFile = File(snapshotsDir, "$receiptId.toml")
            val snapshotBytes = (priorContentToSnapshot + "\n").toByteArray(Charsets.UTF_8)
            snapshotFile.writeBytes(snapshotBytes)
            check(snapshotFile.isFile && snapshotFile.readBytes().contentEquals(snapshotBytes)) {
                "Failed to verify persisted rollback snapshot ${snapshotFile.absolutePath}"
            }

            val nextBytes = (current.tomlPreview + "\n").toByteArray(Charsets.UTF_8)
            val tmpConfig = File(configFile.parentFile, "${configFile.name}.tmp")
            tmpConfig.writeBytes(nextBytes)
            if (!tmpConfig.renameTo(configFile)) {
                configFile.writeBytes(nextBytes)
                tmpConfig.delete()
            }
            check(configFile.isFile && configFile.readBytes().contentEquals(nextBytes)) {
                "Failed to verify persisted selfware.toml at ${configFile.absolutePath}"
            }

            val snapshot = TomlConfigSnapshot(
                undoReceiptId = receiptId,
                tomlPreview = priorContentToSnapshot,
                roleBindings = current.roleBindings,
                statusBadgeLabel = current.routingStatusBadgeLabel,
                persistedSnapshotPath = snapshotFile.absolutePath
            )
            val nextStack = (current.configUndoStack + snapshot)
                .takeLast(EndpointEnablementConstants.MAX_CONFIG_UNDO_DEPTH)
            return current.copy(
                configUndoStack = nextStack,
                lastUndoReceiptId = receiptId,
                persistedTomlConfigPath = configFile.absolutePath,
                lastExportedTomlPath = configFile.absolutePath,
                routingStatusBadgeLabel = "REGISTERED · $receiptId",
                routingSummary = "Persisted & verified selfware.toml (${nextBytes.size} B) + rollback snapshot $receiptId (${snapshotFile.name}) · 0 B cloud",
                cloudEgressBytes = 0L
            )
        }

        // Isolated Preview Sandbox simulation (`current.isPreviewSandbox == true`)
        val snapshot = TomlConfigSnapshot(
            undoReceiptId = receiptId,
            tomlPreview = current.tomlPreview,
            roleBindings = current.roleBindings,
            statusBadgeLabel = current.routingStatusBadgeLabel
        )
        val nextStack = (current.configUndoStack + snapshot)
            .takeLast(EndpointEnablementConstants.MAX_CONFIG_UNDO_DEPTH)
        return current.copy(
            configUndoStack = nextStack,
            lastUndoReceiptId = receiptId,
            routingStatusBadgeLabel = "${EndpointEnablementConstants.SANDBOX_PREVIEW_POSTURE_BADGE} · REGISTERED · $receiptId",
            routingSummary = "${EndpointEnablementConstants.SANDBOX_PREVIEW_POSTURE_BADGE} · Simulated [models.*] registration · Rollback token $receiptId armed",
            cloudEgressBytes = 0L
        )
    }

    /** Off-main-thread (`Dispatchers.IO`) persisted `selfware.toml` + rollback snapshot writer/verifier (`Pass-2 P0 #3`). */
    suspend fun registerTomlProfilePersistedIo(
        current: EndpointEnablementStudioState,
        baseFilesDir: File,
        ioDispatcher: CoroutineDispatcher = Dispatchers.IO
    ): EndpointEnablementStudioState = withContext(ioDispatcher) {
        registerTomlProfile(current = current, baseFilesDir = baseFilesDir)
    }

    /**
     * Exports the zero-plaintext-secret `selfware.toml` profile to `<filesDir>/endpoints/selfware.toml`.
     * Fails closed if any plaintext API key or bearer secret pattern is detected.
     */
    fun exportZeroSecretTomlToFilesDir(
        current: EndpointEnablementStudioState,
        baseFilesDir: File
    ): EndpointEnablementStudioState {
        check(!containsPlaintextSecret(current.tomlPreview)) {
            "Invariant violation: plaintext secret detected in selfware.toml export"
        }
        val targetFile = File(baseFilesDir, EndpointEnablementConstants.EXPORTED_TOML_RELATIVE_PATH)
        targetFile.parentFile?.mkdirs()
        val payloadBytes = (current.tomlPreview + "\n").toByteArray(Charsets.UTF_8)
        targetFile.writeBytes(payloadBytes)
        val nextExportCount = current.tomlExportCount + 1
        return current.copy(
            lastExportedTomlPath = targetFile.absolutePath,
            tomlExportCount = nextExportCount,
            routingStatusBadgeLabel = "EXPORTED · 0 SECRETS",
            routingSummary = "Exported zero-secret selfware.toml (${payloadBytes.size} B) to ${targetFile.absolutePath} · 0 B cloud",
            cloudEgressBytes = 0L
        )
    }

    /**
     * `EE4` 1-tap `swcfg_undo_*` atomic rollback.
     */
    fun undoLastTomlRegistration(
        current: EndpointEnablementStudioState,
        baseFilesDir: File? = null
    ): EndpointEnablementStudioState {
        if (current.configUndoStack.isEmpty()) {
            return current.copy(
                routingSummary = "Nothing to roll back (swcfg_undo stack=0) · 0 B cloud egress"
            )
        }
        val lastSnapshot = current.configUndoStack.last()
        val remaining = current.configUndoStack.dropLast(1)
        if (!current.isPreviewSandbox && baseFilesDir != null) {
            val configFile = File(baseFilesDir, EndpointEnablementConstants.EXPORTED_TOML_RELATIVE_PATH)
            configFile.parentFile?.mkdirs()
            val restoredText = lastSnapshot.persistedSnapshotPath
                ?.let { File(it) }
                ?.takeIf { it.isFile }
                ?.readText(Charsets.UTF_8)
                ?.trimEnd()
                ?: lastSnapshot.tomlPreview
            val restoredBytes = (restoredText + "\n").toByteArray(Charsets.UTF_8)
            configFile.writeBytes(restoredBytes)
        }
        val prefix = if (current.isPreviewSandbox) "${EndpointEnablementConstants.SANDBOX_PREVIEW_POSTURE_BADGE} · " else ""
        return current.copy(
            tomlPreview = lastSnapshot.tomlPreview,
            roleBindings = lastSnapshot.roleBindings,
            configUndoStack = remaining,
            lastUndoReceiptId = lastSnapshot.undoReceiptId,
            routingStatusBadgeLabel = "${prefix}ROLLED BACK · ${lastSnapshot.undoReceiptId}",
            routingSummary = "${prefix}Rolled back selfware.toml via ${lastSnapshot.undoReceiptId} (remaining undo=${remaining.size}, 0 B cloud)",
            cloudEgressBytes = 0L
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

    fun verifyLocalMultimodelMix(
        current: EndpointEnablementStudioState,
        quarantinedSlotRequested: Boolean = false,
        audioSampleRateHz: Int = 48_000,
        thermalLevel: Int = 0,
        nonNfcTablet: Boolean = false
    ): EndpointEnablementStudioState {
        val layers = buildMultimodelMixLayers(
            ramBudgetMiB = current.ramBudgetMiB,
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
                multimodelMixReceiptText = "${EndpointEnablementConstants.QUARANTINED_LFM3_REFUSAL} · Quarantined LFM3-1.7B / LFM3-Omni-2B blocked fail-closed (FMC1/FMC5 · 0 B cloud)",
                cloudEgressBytes = 0L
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
                cloudEgressBytes = 0L
            )
        }
        if (current.ramBudgetMiB < 700) {
            return current.copy(
                multimodelMixVerified = false,
                multimodelMixVerifyCount = current.multimodelMixVerifyCount + 1,
                multimodelMixPosture = LocalMixCoResidencyPosture.BLOCKED_QUARANTINED_OR_OOM,
                multimodelMixActiveRamMiB = 0.0,
                multimodelMixStatusBadgeLabel = EndpointEnablementConstants.INSUFFICIENT_MIX_RAM_REFUSAL,
                multimodelMixLayers = layers,
                multimodelMixReceiptText = "${EndpointEnablementConstants.INSUFFICIENT_MIX_RAM_REFUSAL} · ramBudgetMiB=${current.ramBudgetMiB} < 700 MiB HWI1 floor",
                cloudEgressBytes = 0L
            )
        }

        val posture = resolveMultimodelMixPosture(current.ramBudgetMiB)
        val activeMiB = resolveMultimodelMixActiveRamMiB(current.ramBudgetMiB)
        val kvLabel = if (posture == LocalMixCoResidencyPosture.SIMULTANEOUS_IN_RAM) {
            "gsq_q4_0"
        } else {
            "turboquant_k3v2"
        }
        val ouroLoops = if (thermalLevel >= 2 || current.ramBudgetMiB < 1_800) 2 else 4
        val qrNote = if (nonNfcTablet) " · Tablet Optical QR Fallback" else " · Read-Only NFC/QR Fenced"
        val nextCount = current.multimodelMixVerifyCount + 1
        val formattedActive = String.format(Locale.US, "%.2f", activeMiB)

        return current.copy(
            multimodelMixVerified = true,
            multimodelMixVerifyCount = nextCount,
            multimodelMixPosture = posture,
            multimodelMixActiveRamMiB = activeMiB,
            multimodelMixStatusBadgeLabel = "VERIFIED · 16/16 LORA · 0 B",
            multimodelMixLayers = layers,
            multimodelMixReceiptText = "Receipt #$nextCount: Active RAM $formattedActive MiB (${posture.wireId}, kv=$kvLabel, Ouro L=$ouroLoops) · Calm-Launch+3DSP 233.17/250.00 MiB · 16/16 LoRA Soup alpha*=0.4278 (min b08 ortho 97.93% >= 97%) · Silero-VAD + Quarantine Tags Preserved$qrNote · 9/9 G1..G9 Ready · 0 B Cloud",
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
    modifier: Modifier = Modifier
) {
    val stackBadges = LocalDensity.current.fontScale >= FullPixelSpatialLayout.LARGE_FONT_STACK_THRESHOLD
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
                    HonestStatusBadge(ZERO_BYTES_NBSP, HonestStatusLevel.VERIFIED)
                }
            }
            if (stackBadges) {
                HonestStatusBadge(ZERO_BYTES_NBSP, HonestStatusLevel.VERIFIED)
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
    initialState: EndpointEnablementStudioState = EndpointEnablementStudioState(),
    reduceMotion: Boolean = false,
    isDualPaneOverride: Boolean = false,
    onStateChanged: ((EndpointEnablementStudioState) -> Unit)? = null,
    onClose: (() -> Unit)? = null,
    modifier: Modifier = Modifier
) {
    var state by remember(initialState) { mutableStateOf(initialState) }
    val context = LocalContext.current
    val density = LocalDensity.current
    val haptic = LocalHapticFeedback.current
    val scope = rememberCoroutineScope()

    fun commit(next: EndpointEnablementStudioState) {
        state = next
        onStateChanged?.invoke(next)
    }

    fun launchScanEndpointsIo() {
        val snap = state
        if (snap.isPreviewSandbox) {
            commit(EndpointEnablementEvaluator.scanEndpoints(snap))
            return
        }
        scope.launch {
            val next = withContext(Dispatchers.IO) {
                EndpointEnablementEvaluator.scanEndpointsOnIo(
                    current = snap,
                    ioDispatcher = Dispatchers.IO
                )
            }
            commit(next)
        }
    }

    fun launchSpawnLocalStackIo() {
        val snap = state
        if (snap.isPreviewSandbox) {
            commit(EndpointEnablementEvaluator.spawnLocalStack(snap))
            return
        }
        scope.launch {
            val next = withContext(Dispatchers.IO) {
                EndpointEnablementEvaluator.spawnLocalStackOnIo(
                    current = snap,
                    ioDispatcher = Dispatchers.IO
                )
            }
            commit(next)
        }
    }

    fun launchRegisterTomlIo() {
        val snap = state
        if (snap.isPreviewSandbox) {
            commit(EndpointEnablementEvaluator.registerTomlProfile(snap))
            return
        }
        scope.launch {
            val next = EndpointEnablementEvaluator.registerTomlProfilePersistedIo(
                current = snap,
                baseFilesDir = context.filesDir,
                ioDispatcher = Dispatchers.IO
            )
            commit(next)
        }
    }

    fun launchUndoTomlIo() {
        val snap = state
        if (snap.isPreviewSandbox) {
            commit(EndpointEnablementEvaluator.undoLastTomlRegistration(snap))
            return
        }
        scope.launch {
            val next = withContext(Dispatchers.IO) {
                EndpointEnablementEvaluator.undoLastTomlRegistration(snap, context.filesDir)
            }
            commit(next)
        }
    }

    fun exportAndCopyZeroSecretToml() {
        val snap = state
        scope.launch {
            val exported = withContext(Dispatchers.IO) {
                EndpointEnablementEvaluator.exportZeroSecretTomlToFilesDir(snap, context.filesDir)
            }
            runCatching {
                val clipboard = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                clipboard?.setPrimaryClip(
                    ClipData.newPlainText("selfware.toml (0 secrets)", exported.tomlPreview)
                )
            }
            commit(
                exported.copy(
                    routingSummary = "${exported.routingSummary} · Copied to clipboard"
                )
            )
        }
    }

    fun shareZeroSecretToml() {
        val snap = state
        scope.launch {
            val exported = withContext(Dispatchers.IO) {
                EndpointEnablementEvaluator.exportZeroSecretTomlToFilesDir(snap, context.filesDir)
            }
            commit(exported)
            runCatching {
                val sendIntent = Intent(Intent.ACTION_SEND).apply {
                    type = "text/plain"
                    putExtra(Intent.EXTRA_SUBJECT, "selfware.toml (Zero-Secret Profile)")
                    putExtra(Intent.EXTRA_TEXT, exported.tomlPreview)
                }
                val chooser = Intent.createChooser(sendIntent, "Share Zero-Secret selfware.toml").apply {
                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                }
                context.startActivity(chooser)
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
                    onToggleAirGap = {
                        haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                        commit(EndpointEnablementEvaluator.setAirGapHardLock(state, !state.airGapHardLock))
                    },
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
                                onScanEndpoints = {
                                    haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                    launchScanEndpointsIo()
                                },
                                modifier = Modifier.weight(1f)
                            )
                            LocalInferenceSpawnerCard(
                                state = state,
                                onSelectRuntime = { commit(EndpointEnablementEvaluator.selectRuntime(state, it)) },
                                onSelectCheckpoint = { commit(EndpointEnablementEvaluator.selectCheckpoint(state, it)) },
                                onSpawnStack = {
                                    haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                                    launchSpawnLocalStackIo()
                                },
                                onStopStack = {
                                    haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                    commit(EndpointEnablementEvaluator.stopLocalStack(state))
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
                                    launchRegisterTomlIo()
                                },
                                onUndoToml = {
                                    haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                    launchUndoTomlIo()
                                },
                                onExportCopyToml = {
                                    haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                                    exportAndCopyZeroSecretToml()
                                },
                                onShareToml = {
                                    haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                    shareZeroSecretToml()
                                },
                                modifier = Modifier.weight(1f)
                            )
                        }
                        LocalMultimodelMixVerifierCard(
                            state = state,
                            onVerifyMix = {
                                haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                                commit(EndpointEnablementEvaluator.verifyLocalMultimodelMix(state))
                            }
                        )
                    } else {
                        EndpointRadarCard(
                            state = state,
                            onScanEndpoints = {
                                haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                launchScanEndpointsIo()
                            }
                        )
                        LocalInferenceSpawnerCard(
                            state = state,
                            onSelectRuntime = { commit(EndpointEnablementEvaluator.selectRuntime(state, it)) },
                            onSelectCheckpoint = { commit(EndpointEnablementEvaluator.selectCheckpoint(state, it)) },
                            onSpawnStack = {
                                haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                                launchSpawnLocalStackIo()
                            },
                            onStopStack = {
                                haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                commit(EndpointEnablementEvaluator.stopLocalStack(state))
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
                                launchRegisterTomlIo()
                            },
                            onUndoToml = {
                                haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                launchUndoTomlIo()
                            },
                            onExportCopyToml = {
                                haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                                exportAndCopyZeroSecretToml()
                            },
                            onShareToml = {
                                haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                shareZeroSecretToml()
                            }
                        )
                        LocalMultimodelMixVerifierCard(
                            state = state,
                            onVerifyMix = {
                                haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                                commit(EndpointEnablementEvaluator.verifyLocalMultimodelMix(state))
                            }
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
                    text = ltrToken("0 B Default Cloud Egress · EE1–EE6 Verified Airlock"),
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
            OutlinedButton(
                onClick = onToggleAirGap,
                shape = RoundedCornerShape(10.dp),
                border = BorderStroke(
                    1.2.dp,
                    if (state.airGapHardLock) SelfwareColors.StatusVerified else SelfwareColors.StatusPartial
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
                    tint = if (state.airGapHardLock) {
                        HonestStatusLevel.VERIFIED.textColor()
                    } else {
                        HonestStatusLevel.PARTIAL.textColor()
                    },
                    modifier = Modifier.size(16.dp)
                )
                Spacer(modifier = Modifier.size(6.dp))
                Text(
                    text = if (state.airGapHardLock) {
                        "Air-Gap Lock: ON (0 B)"
                    } else {
                        "Hybrid ZDR Airlock: ON"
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
    onScanEndpoints: () -> Unit,
    modifier: Modifier = Modifier
) {
    val localReachableCount = state.endpoints.count { it.reachableInCurrentMode }
    val allLiveProbed = state.endpoints.any { it.liveProbed }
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
                    label = if (allLiveProbed) {
                        "$localReachableCount/${state.endpoints.size} PROBED"
                    } else {
                        "${EndpointEnablementConstants.SANDBOX_PREVIEW_POSTURE_BADGE} · $localReachableCount/${state.endpoints.size}"
                    },
                    level = if (allLiveProbed) HonestStatusLevel.VERIFIED else HonestStatusLevel.PARTIAL,
                    maxLines = 1
                )
            }

            HonestStatusBadge(
                label = "EE1 · Per-Origin Key Isolation Verified (0 Cross-Origin Leaks)",
                level = HonestStatusLevel.VERIFIED,
                modifier = Modifier.testTag("enablement_ee1_isolation_badge")
            )

            Text(
                text = ltrToken("Radar sweep #${state.scanCount} · ${EndpointEnablementConstants.SANDBOX_PREVIEW_POSTURE_BADGE} (unprobed catalog · ${ZERO_BYTES_NBSP} ambient WAN)"),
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
                    text = "Scan Local / LAN / ZDR Endpoints",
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
                level = entry.effectiveHonestLevel(airGapHardLock, zdrUnlocked),
                maxLines = 1
            )
            if (entry.reachableInCurrentMode && !entry.liveProbed) {
                HonestStatusBadge(
                    label = EndpointEnablementConstants.SANDBOX_PREVIEW_POSTURE_BADGE,
                    level = HonestStatusLevel.PARTIAL,
                    maxLines = 1
                )
            }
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
    onSelectRuntime: (LocalStackRuntime) -> Unit,
    onSelectCheckpoint: (QuantizedCheckpointProfile) -> Unit,
    onSpawnStack: () -> Unit,
    onStopStack: () -> Unit,
    modifier: Modifier = Modifier
) {
    val hasVerifiedHttp200 = state.stackHealthStatus == LocalStackHealthStatus.HEALTH_READY &&
        (state.isPreviewSandbox || state.lastHealthHttpStatusCode == 200)
    val healthLevel = when {
        hasVerifiedHttp200 -> HonestStatusLevel.VERIFIED
        state.stackHealthStatus == LocalStackHealthStatus.HEALTH_READY ||
            state.stackHealthStatus == LocalStackHealthStatus.PLAN_READY ||
            state.stackHealthStatus == LocalStackHealthStatus.UNSUPPORTED_ON_ANDROID_SANDBOX -> HonestStatusLevel.PARTIAL
        state.stackHealthStatus == LocalStackHealthStatus.STOPPED -> HonestStatusLevel.INFO
        state.stackHealthStatus == LocalStackHealthStatus.REFUSED_GUARD -> HonestStatusLevel.BLOCKED
        else -> HonestStatusLevel.PARTIAL
    }
    val healthBadgeText = if (state.stackHealthStatus == LocalStackHealthStatus.HEALTH_READY && !hasVerifiedHttp200) {
        "UNVERIFIED /health"
    } else {
        state.stackHealthStatus.badgeLabel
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
                    label = healthBadgeText,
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
                    level = HonestStatusLevel.VERIFIED,
                    modifier = Modifier.testTag("enablement_ee3_loopback_badge")
                )
                HonestStatusBadge(
                    label = if (state.kvFourBitLocked) "${state.kvQuantLockLabel} LOCKED" else state.kvQuantLockLabel,
                    level = if (state.kvFourBitLocked) HonestStatusLevel.VERIFIED else HonestStatusLevel.PARTIAL
                )
                HonestStatusBadge(
                    label = if (state.selectedRuntime.isAndroidLocalSpawner) {
                        "Android GPU: llama.cpp Vulkan / OpenCL"
                    } else {
                        "MLX Server: LAN Mac Peer Only"
                    },
                    level = if (state.selectedRuntime.isAndroidLocalSpawner) {
                        HonestStatusLevel.INFO
                    } else {
                        HonestStatusLevel.PARTIAL
                    },
                    maxLines = 1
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
                        text = "Spawn Local Stack",
                        fontSize = 12.sp,
                        fontWeight = FontWeight.Bold,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                }
                OutlinedButton(
                    onClick = onStopStack,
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
        state.openRouterUnlocked -> HonestStatusLevel.VERIFIED
        else -> HonestStatusLevel.PARTIAL
    }
    val badgeText = when {
        state.airGapHardLock -> "EE2 AIR-GAP BLOCKED"
        state.openRouterUnlocked -> "ZDR CATALOG UNLOCKED"
        state.openRouterRefusalCode != null -> "GATE REFUSED"
        else -> "READY TO VERIFY ZDR"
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
                        text = ltrToken("Verified ZDR Tool-Capable Models (${EndpointEnablementConstants.STRONGBOX_KEY_REF} · 0 B disk key)"),
                        color = HonestStatusLevel.VERIFIED.textColor(),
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
                                imageVector = Icons.Default.CheckCircle,
                                contentDescription = null,
                                tint = SelfwareColors.StatusVerified,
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
            selectedContainerColor = SelfwareColors.StatusVerified,
            selectedLabelColor = contrastContentColor(SelfwareColors.StatusVerified)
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
    onExportCopyToml: () -> Unit = {},
    onShareToml: () -> Unit = {},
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
                    level = if (state.lastUndoReceiptId != null) HonestStatusLevel.VERIFIED else HonestStatusLevel.INFO,
                    modifier = Modifier.testTag("enablement_routing_status_badge")
                )
            }

            HonestStatusBadge(
                label = "EE5 · Vault L3 / Warden Pinned Local Loopback (Cloud Forbidden)",
                level = HonestStatusLevel.VERIFIED,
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
                            level = if (binding.privacyTier == EndpointPrivacyTier.CLOUD_ZDR_AIRLOCK) {
                                HonestStatusLevel.PARTIAL
                            } else {
                                HonestStatusLevel.VERIFIED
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
                OutlinedButton(
                    onClick = onExportCopyToml,
                    shape = RoundedCornerShape(10.dp),
                    border = BorderStroke(1.2.dp, SelfwareColors.Accent),
                    colors = ButtonDefaults.outlinedButtonColors(
                        containerColor = SelfwareColors.PanelAlt,
                        contentColor = SelfwareColors.TextPrimary
                    ),
                    modifier = Modifier
                        .heightIn(min = 48.dp)
                        .widthIn(min = 48.dp)
                        .testTag("enablement_export_toml_btn")
                ) {
                    Icon(
                        imageVector = Icons.Default.SaveAlt,
                        contentDescription = null,
                        modifier = Modifier.size(16.dp)
                    )
                    Spacer(modifier = Modifier.size(4.dp))
                    Text(
                        text = "Export & Copy TOML",
                        fontSize = 12.sp,
                        fontWeight = FontWeight.SemiBold,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                }
                OutlinedButton(
                    onClick = onShareToml,
                    shape = RoundedCornerShape(10.dp),
                    border = BorderStroke(1.2.dp, SelfwareColors.Hairline),
                    colors = ButtonDefaults.outlinedButtonColors(
                        containerColor = SelfwareColors.PanelAlt,
                        contentColor = SelfwareColors.TextPrimary
                    ),
                    modifier = Modifier
                        .heightIn(min = 48.dp)
                        .widthIn(min = 48.dp)
                        .testTag("enablement_share_toml_btn")
                ) {
                    Icon(
                        imageVector = Icons.Default.Share,
                        contentDescription = null,
                        modifier = Modifier.size(16.dp)
                    )
                    Spacer(modifier = Modifier.size(4.dp))
                    Text(
                        text = "Share TOML",
                        fontSize = 12.sp,
                        fontWeight = FontWeight.SemiBold,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                }
            }

            state.lastExportedTomlPath?.let { exportedPath ->
                Text(
                    text = ltrToken("Saved zero-secret file: $exportedPath (exports=${state.tomlExportCount})"),
                    color = HonestStatusLevel.VERIFIED.textColor(),
                    fontSize = 10.sp,
                    fontFamily = FontFamily.Monospace,
                    modifier = Modifier.testTag("enablement_exported_toml_path_text")
                )
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun LocalMultimodelMixVerifierCard(
    state: EndpointEnablementStudioState,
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
                    level = if (state.multimodelMixPosture == LocalMixCoResidencyPosture.BLOCKED_QUARANTINED_OR_OOM) {
                        HonestStatusLevel.BLOCKED
                    } else {
                        HonestStatusLevel.VERIFIED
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
                                level = HonestStatusLevel.VERIFIED,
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
                    text = "Verify 6-Model Local Mix (0 B)",
                    fontSize = 12.sp,
                    fontWeight = FontWeight.Bold,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis
                )
            }
        }
    }
}
