package design.selfware.substrate.ui

import android.app.ActivityManager
import android.content.Context
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import design.selfware.substrate.bridge.InferenceMode
import design.selfware.substrate.bridge.LoadedModelsReport
import design.selfware.substrate.bridge.ModelCompatibilityEntry
import design.selfware.substrate.bridge.ModelCompatibilityReport
import design.selfware.substrate.bridge.ModelCompatibilityStatus
import design.selfware.substrate.peripherals.AndroidPeripheralBridge
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest
import java.util.Locale

data class AndroidModelCatalogEntry(
    val id: String,
    val displayName: String,
    val filename: String,
    val role: String,
    val quantization: String,
    val approxSizeBytes: Long,
    val minRamGiB: Int,
    val expectedSha256: String,
    val downloadUrl: String
)

val DefaultAndroidModelCohort = listOf(
    AndroidModelCatalogEntry(
        id = "functiongemma-270m-it",
        displayName = "FunctionGemma 270M UD-Q6_K_XL",
        filename = "functiongemma-270m-it-UD-Q6_K_XL.gguf",
        role = "Voice Intent Router (Tier 1, 18L 5:1 SWA)",
        quantization = "UD-Q6_K_XL",
        approxSizeBytes = 286_162_144L,
        minRamGiB = 4,
        expectedSha256 = "906f29fc5343b33a8d7d5ccd7433a82d8d3cefe61893825ca0e504c402add759",
        downloadUrl = "https://huggingface.co/unsloth/functiongemma-270m-it-GGUF/resolve/main/functiongemma-270m-it-UD-Q6_K_XL.gguf"
    ),
    AndroidModelCatalogEntry(
        id = "lfm3-1.7b-gsq-1gb",
        displayName = "LFM3-1.7B GSQ-RCO IQ4_XS_RCO",
        filename = "LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf",
        role = "Micro-App Builder & Reasoning (Tier 2, 24L Hybrid)",
        quantization = "IQ4_XS_RCO + RotatedQ4_0 KV",
        approxSizeBytes = 999_984_736L,
        minRamGiB = 6,
        expectedSha256 = "e606ed8376b95afc09553f424560fb33e47ca95ae0caaedb33073f9b2ad4129f",
        downloadUrl = "https://huggingface.co/kaitchup/LFM3-1.7B-GSQ-GGUF/resolve/main/LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf"
    ),
    AndroidModelCatalogEntry(
        id = "lfm3-1.7b-gsq-slq",
        displayName = "LFM3-1.7B GSQ+SLQ Q6_K_SLQ",
        filename = "LFM3-1.7B-GSQ-Q6_K_SLQ.gguf",
        role = "Flagship Micro-App Builder (8 GB+ Android)",
        quantization = "Q6_K_SLQ + RotatedQ4_0 KV",
        approxSizeBytes = 1_587_721_664L,
        minRamGiB = 8,
        expectedSha256 = "9541a534e5b88e0b9bd180b885b16bb1fd3e252e40a0c6aef95f858c1b2e9506",
        downloadUrl = "https://huggingface.co/kaitchup/LFM3-1.7B-GSQ-GGUF/resolve/main/LFM3-1.7B-GSQ-Q6_K_SLQ.gguf"
    )
)

val MedGemmaPinnedModelCohort = listOf(
    AndroidModelCatalogEntry(
        id = "medgemma-2-e4b-it-ud-q4-k-xl",
        displayName = "MedGemma 2 E4B UD-Q4_K_XL",
        filename = "medgemma-2-E4B-it-UD-Q4_K_XL.gguf",
        role = "Clinical Reasoning & Health Diagnostics (8 GB+ Swap / 12 GB+ Full)",
        quantization = "UD-Q4_K_XL + RotatedQ4_0 KV",
        approxSizeBytes = 5_126_245_600L,
        minRamGiB = 8,
        expectedSha256 = "a197e29718b3195847f858c85063a519758ecaf4a1e4ecf549843c05c2b4e551",
        downloadUrl = "https://huggingface.co/unsloth/medgemma-2-E4B-it-GGUF/resolve/main/medgemma-2-E4B-it-UD-Q4_K_XL.gguf"
    ),
    AndroidModelCatalogEntry(
        id = "medgemma-2-e4b-it-ud-q3-k-xl",
        displayName = "MedGemma 2 E4B UD-Q3_K_XL",
        filename = "medgemma-2-E4B-it-UD-Q3_K_XL.gguf",
        role = "Clinical Reasoning Compact Quant (8 GB+ Android)",
        quantization = "UD-Q3_K_XL",
        approxSizeBytes = 4_588_408_032L,
        minRamGiB = 8,
        expectedSha256 = "6d68942c6c9f70d657c05e40471c20b60c5bc9bc5cb5bc3cc4429c995aa9ca08",
        downloadUrl = "https://huggingface.co/unsloth/medgemma-2-E4B-it-GGUF/resolve/main/medgemma-2-E4B-it-UD-Q3_K_XL.gguf"
    ),
    AndroidModelCatalogEntry(
        id = "medgemma-2-e4b-it-ud-q2-k-xl",
        displayName = "MedGemma 2 E4B UD-Q2_K_XL",
        filename = "medgemma-2-E4B-it-UD-Q2_K_XL.gguf",
        role = "Clinical Reasoning Low-RAM Quant (8 GB Tight)",
        quantization = "UD-Q2_K_XL",
        approxSizeBytes = 3_717_111_008L,
        minRamGiB = 8,
        expectedSha256 = "de7e33e7c20e509c1cde9c300ea04d715e14cbeb60f147b10d1909733801cd9e",
        downloadUrl = "https://huggingface.co/unsloth/medgemma-2-E4B-it-GGUF/resolve/main/medgemma-2-E4B-it-UD-Q2_K_XL.gguf"
    ),
    AndroidModelCatalogEntry(
        id = "medgemma-2-e4b-it-ud-iq2-m",
        displayName = "MedGemma 2 E4B UD-IQ2_M",
        filename = "medgemma-2-E4B-it-UD-IQ2_M.gguf",
        role = "Clinical Reasoning Minimal-RAM Quant (8 GB Tight)",
        quantization = "UD-IQ2_M",
        approxSizeBytes = 3_545_079_008L,
        minRamGiB = 8,
        expectedSha256 = "cde46226c11d6b0b946bfdc8a8d0a730dbbbda3298b379ce838c5a093acefc51",
        downloadUrl = "https://huggingface.co/unsloth/medgemma-2-E4B-it-GGUF/resolve/main/medgemma-2-E4B-it-UD-IQ2_M.gguf"
    ),
    AndroidModelCatalogEntry(
        id = "medgemma-2-e4b-mmproj-f16",
        displayName = "MedGemma 2 E4B Vision mmproj-F16",
        filename = "mmproj-F16.gguf",
        role = "Multimodal Vision Projector (12 GB+ Full Resident Only)",
        quantization = "F16",
        approxSizeBytes = 990_372_800L,
        minRamGiB = 12,
        expectedSha256 = "20a9200140cd7d1d9fd53e050f78ea50b1c50aa8b53752f834e07e95bda0470e",
        downloadUrl = "https://huggingface.co/unsloth/medgemma-2-E4B-it-GGUF/resolve/main/mmproj-F16.gguf"
    )
)

val ExtendedBenchmarkModelCohort = listOf(
    AndroidModelCatalogEntry(
        id = "ternary-bonsai-2.5-27b-ptq1",
        displayName = "Ternary Bonsai 2.5 27B PTQ1",
        filename = "ternary-bonsai-2.5-27b-ptq1.gguf",
        role = "27B Frontier Ternary Benchmark (12 GB+ / Fail-Closed on <= 8 GB)",
        quantization = "1.58-bit PTQ1",
        approxSizeBytes = 5_993_834_848L,
        minRamGiB = 12,
        expectedSha256 = "",
        downloadUrl = ""
    ),
    AndroidModelCatalogEntry(
        id = "inkling-2-mini-gsq-rco-q2k-xl",
        displayName = "Inkling-2-Mini GSQ-RCO Q2_K_XL",
        filename = "inkling-2-mini-gsq-rco-q2k-xl.gguf",
        role = "MoE Benchmark Model (12–16 GB Tier Only)",
        quantization = "GSQ-RCO Q2_K_XL",
        approxSizeBytes = 9_792_516_224L,
        minRamGiB = 16,
        expectedSha256 = "",
        downloadUrl = ""
    )
)

val AllPinnedModelCatalog = DefaultAndroidModelCohort + MedGemmaPinnedModelCohort + ExtendedBenchmarkModelCohort

sealed interface ModelDownloadState {
    data object NotInstalled : ModelDownloadState
    data class Downloading(val progress: Float) : ModelDownloadState
    data object VerifyingSha256 : ModelDownloadState
    data class Installed(val sha256Hex: String, val verified: Boolean) : ModelDownloadState
    data class Failed(val reason: String) : ModelDownloadState
}

/**
 * Android Model Manager displaying measured `ActivityManager.MemoryInfo` fit badges,
 * live Rust `sw_mobile_evaluate_model_compatibility_json` compatibility evaluations
 * across all 10 pinned `4 GB` + `MedGemma 2 E4B` + catalog models, and a user-initiated,
 * resumable, SHA-256 verified local GGUF installer.
 * Downloads are strictly refused whenever `airGapHardLock == true`.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun ModelManagerScreen(
    modelsDir: File,
    airGapHardLock: Boolean,
    modelsReport: LoadedModelsReport? = null,
    inferenceMode: InferenceMode = if (modelsReport?.isNeuralLiveReady == true) {
        InferenceMode.NEURAL_LIVE
    } else {
        InferenceMode.OFFLINE_DETERMINISTIC
    },
    onModelsChanged: () -> Unit = {},
    modifier: Modifier = Modifier,
    compatibilityReport: ModelCompatibilityReport? = null,
    onEvaluateCompatibility: (() -> Unit)? = null
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val states = remember { mutableStateMapOf<String, ModelDownloadState>() }

    val memInfo = remember {
        ActivityManager.MemoryInfo().also { info ->
            val am = context.getSystemService(Context.ACTIVITY_SERVICE) as ActivityManager
            am.getMemoryInfo(info)
        }
    }
    val totalRamGiB = memInfo.totalMem.toDouble() / (1024.0 * 1024.0 * 1024.0)
    val availRamGiB = memInfo.availMem.toDouble() / (1024.0 * 1024.0 * 1024.0)
    val liveFreeStorageMb = remember(modelsDir, compatibilityReport) {
        compatibilityReport?.deviceMetrics?.freeStorageMb
            ?: AndroidPeripheralBridge.probeModelsDirFreeStorageMb(modelsDir)
    }

    val (tierLabel, tierLevel, tierNotes) = when {
        totalRamGiB >= 11.2 -> Triple(
            "12–16 GB Flagship",
            HonestStatusLevel.VERIFIED,
            "Co-resident FunctionGemma 270M + LFM3-1.7B GSQ-RCO + FullResident MedGemma 2 E4B with RotatedQ4_0 / TurboQuantK3V2 KV (16k–64k ctx)."
        )
        totalRamGiB >= 7.2 -> Triple(
            "8 GB Android",
            HonestStatusLevel.VERIFIED,
            "Co-resident FunctionGemma 270M + LFM3-1.7B GSQ-RCO; MedGemma 2 E4B SingleResidentSwap with TurboQuantK3V2+QJL KV (5.57× F16, 8k ctx)."
        )
        totalRamGiB >= 5.2 -> Triple(
            "6 GB Android",
            HonestStatusLevel.INFO,
            "FunctionGemma 270M + LFM3-1.7B GSQ-RCO with TurboQuantK3V2+QJL KV (5.57× F16, 8k ctx)."
        )
        else -> Triple(
            "4 GB Android (Tight RAM)",
            HonestStatusLevel.PARTIAL,
            "Single-resident LFM3-1.7B swap with TurboQuantK3V2+QJL KV (5.57× F16, 4k ctx) + aggressive onTrimMemory eviction."
        )
    }

    LaunchedEffect(modelsDir) {
        val scanned = withContext(Dispatchers.IO) {
            AllPinnedModelCatalog.filter { it.downloadUrl.isNotBlank() }.associate { entry ->
                val target = File(modelsDir, entry.filename)
                val nextState = if (target.exists()) {
                    val hex = computeFileSha256Hex(target)
                    val matched = entry.expectedSha256.isEmpty() || hex.equals(entry.expectedSha256, ignoreCase = true)
                    ModelDownloadState.Installed(hex, matched)
                } else {
                    ModelDownloadState.NotInstalled
                }
                entry.id to nextState
            }
        }
        states.putAll(scanned)
    }

    val compatById = remember(compatibilityReport) {
        compatibilityReport?.models?.associateBy { it.modelId }.orEmpty()
    }

    Column(
        modifier = modifier
            .imePadding()
            .verticalScroll(rememberScrollState())
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp)
    ) {
        Card(
            colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
            border = BorderStroke(1.dp, SelfwareColors.Hairline),
            shape = RoundedCornerShape(12.dp),
            modifier = Modifier.fillMaxWidth()
        ) {
            Column(
                modifier = Modifier.padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = "DEVICE MEMORY FIT PROFILE",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        color = SelfwareColors.TextMuted,
                        modifier = Modifier.align(Alignment.CenterVertically)
                    )
                    HonestStatusBadge(tierLabel, tierLevel, modifier = Modifier.align(Alignment.CenterVertically))
                }
                Text(
                    text = String.format(Locale.US, "Total RAM: %.2f GiB · Available: %.2f GiB", totalRamGiB, availRamGiB),
                    fontFamily = FontFamily.Monospace,
                    fontWeight = FontWeight.SemiBold,
                    color = SelfwareColors.TextPrimary
                )
                val runtimeMode = if (inferenceMode == InferenceMode.NEURAL_LIVE || modelsReport?.isNeuralLiveReady == true) {
                    InferenceMode.NEURAL_LIVE
                } else {
                    InferenceMode.OFFLINE_DETERMINISTIC
                }
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    HonestStatusBadge(
                        label = InferenceMode.formatComputeBadge(runtimeMode, modelsReport?.backend),
                        level = if (runtimeMode == InferenceMode.NEURAL_LIVE) HonestStatusLevel.VERIFIED else HonestStatusLevel.NEUTRAL,
                        modifier = Modifier.align(Alignment.CenterVertically)
                    )
                    if (modelsReport != null) {
                        Text(
                            text = "${modelsReport.residency} · ${modelsReport.kvPrecision.name}",
                            fontFamily = FontFamily.Monospace,
                            fontSize = 10.sp,
                            color = SelfwareColors.TextMuted,
                            modifier = Modifier.align(Alignment.CenterVertically)
                        )
                    }
                }
                Text(tierNotes, style = MaterialTheme.typography.bodySmall, color = SelfwareColors.TextSecondary)
                OutlinedButton(
                    onClick = onModelsChanged,
                    modifier = Modifier.fillMaxWidth()
                ) {
                    Text("Scan & Load Local GGUF Weights")
                }
            }
        }

        DefaultAndroidModelCohort.forEach { entry ->
            val state = states[entry.id] ?: ModelDownloadState.NotInstalled
            val compat = compatById[entry.id]
            val downloadBlocked = airGapHardLock || compat?.status == ModelCompatibilityStatus.INCOMPATIBLE
            val (badgeLabel, badgeLevel) = when (compat?.status) {
                ModelCompatibilityStatus.COMPATIBLE -> "COMPATIBLE" to HonestStatusLevel.VERIFIED
                ModelCompatibilityStatus.TIGHT -> "TIGHT" to HonestStatusLevel.PARTIAL
                ModelCompatibilityStatus.INCOMPATIBLE -> "INCOMPATIBLE" to HonestStatusLevel.BLOCKED
                // AGENTS.md Rule 3: never render an optimistic green "FITS" badge before
                // the live Rust hardware/RAM compatibility probe completes.
                null -> "PROBING RAM…" to HonestStatusLevel.PARTIAL
            }
            Card(
                colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
                border = BorderStroke(1.dp, SelfwareColors.Hairline),
                shape = RoundedCornerShape(12.dp),
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("model_compat_card_${entry.id}")
            ) {
                Column(
                    modifier = Modifier.padding(14.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalAlignment = Alignment.Top
                    ) {
                        Column(modifier = Modifier.weight(1f)) {
                            Text(entry.displayName, color = SelfwareColors.TextPrimary, fontWeight = FontWeight.SemiBold)
                            Text(entry.role, style = MaterialTheme.typography.bodySmall, color = SelfwareColors.TextSecondary)
                        }
                        HonestStatusBadge(badgeLabel, badgeLevel)
                    }

                    Text(
                        "${entry.filename} · ${entry.quantization} · ~${formatBytes(entry.approxSizeBytes)}",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        color = SelfwareColors.TextMuted
                    )

                    if (compat != null) {
                        ModelCompatibilityDetailStrip(compat)
                    }

                    when (state) {
                        ModelDownloadState.NotInstalled -> {
                                val btnContainer = if (downloadBlocked) SelfwareColors.TextMuted else SelfwareColors.Accent
                                Button(
                                    onClick = {
                                        if (airGapHardLock) {
                                            states[entry.id] = ModelDownloadState.Failed(
                                                "Blocked by Air-Gap Hard Lock. Unlock in Privacy & Peripherals or adb-push the GGUF to ${modelsDir.absolutePath}."
                                            )
                                        } else if (compat?.status == ModelCompatibilityStatus.INCOMPATIBLE) {
                                            states[entry.id] = ModelDownloadState.Failed(
                                                compat.reasons.firstOrNull() ?: "Incompatible with live device hardware metrics."
                                            )
                                        } else {
                                            scope.launch {
                                                downloadResumableSha256(entry, modelsDir) { next ->
                                                    states[entry.id] = next
                                                    if (next is ModelDownloadState.Installed && next.verified) {
                                                        onModelsChanged()
                                                    }
                                                }
                                            }
                                        }
                                    },
                                    enabled = compat?.status != ModelCompatibilityStatus.INCOMPATIBLE,
                                    colors = ButtonDefaults.buttonColors(
                                        containerColor = btnContainer,
                                        contentColor = contrastContentColor(btnContainer)
                                    ),
                                    modifier = Modifier.fillMaxWidth()
                                ) {
                                    Text(
                                        when {
                                            airGapHardLock -> "Air-Gap Locked (Unlock to Download)"
                                            compat?.status == ModelCompatibilityStatus.INCOMPATIBLE -> "Incompatible With This Device"
                                            else -> "Download & Verify SHA-256"
                                        }
                                    )
                                }
                            }

                            is ModelDownloadState.Downloading -> {
                                LinearProgressIndicator(
                                    progress = { state.progress },
                                    modifier = Modifier.fillMaxWidth(),
                                    color = SelfwareColors.Accent
                                )
                                Text(
                                    text = String.format(Locale.US, "Downloading %.0f%% (HTTP Range Resumable)", state.progress * 100f),
                                    fontFamily = FontFamily.Monospace,
                                    fontSize = 11.sp,
                                    color = SelfwareColors.TextSecondary
                                )
                            }

                            ModelDownloadState.VerifyingSha256 -> {
                                LinearProgressIndicator(modifier = Modifier.fillMaxWidth(), color = SelfwareColors.StatusInfo)
                                Text(
                                    "Streaming SHA-256 Verification...",
                                    fontFamily = FontFamily.Monospace,
                                    fontSize = 11.sp,
                                    color = SelfwareColors.StatusInfo
                                )
                            }

                        is ModelDownloadState.Installed -> {
                            HonestStatusBadge(
                                if (state.verified) "INSTALLED · SHA-256 VERIFIED" else "SHA-256 CHECK REQUIRED",
                                if (state.verified) HonestStatusLevel.VERIFIED else HonestStatusLevel.PARTIAL
                            )
                            Text(
                                "sha256: ${state.sha256Hex.take(32)}...",
                                fontFamily = FontFamily.Monospace,
                                fontSize = 10.sp,
                                color = SelfwareColors.TextMuted
                            )
                        }

                        is ModelDownloadState.Failed -> {
                            Text(state.reason, style = MaterialTheme.typography.bodySmall, color = HonestStatusLevel.BLOCKED.textColor())
                            OutlinedButton(
                                onClick = {
                                    if (!downloadBlocked) {
                                        scope.launch {
                                            downloadResumableSha256(entry, modelsDir) { next ->
                                                states[entry.id] = next
                                                if (next is ModelDownloadState.Installed && next.verified) {
                                                    onModelsChanged()
                                                }
                                            }
                                        }
                                    }
                                },
                                enabled = !downloadBlocked
                            ) {
                                Text("Retry / Resume")
                            }
                        }
                    }
                }
            }
        }

        // Live Device Compatibility Header Card (StatFs storage, RAM, thermal, SoC/accelerators, MedGemma tier)
        Card(
            colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
            border = BorderStroke(1.dp, SelfwareColors.Hairline),
            shape = RoundedCornerShape(12.dp),
            modifier = Modifier
                .fillMaxWidth()
                .testTag("model_compat_header_card")
        ) {
            val metrics = compatibilityReport?.deviceMetrics
            Column(
                modifier = Modifier.padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = "LIVE DEVICE MODEL COMPATIBILITY",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        color = SelfwareColors.TextMuted,
                        modifier = Modifier.align(Alignment.CenterVertically)
                    )
                    HonestStatusBadge(
                        label = metrics?.medgemmaResidencyTier?.displayLabel ?: "PROBE READY",
                        level = when (metrics?.medgemmaResidencyTier?.wireValue) {
                            "FullResident", "SingleResidentSwap" -> HonestStatusLevel.VERIFIED
                            "UnsupportedThermalCritical" -> HonestStatusLevel.BLOCKED
                            null -> HonestStatusLevel.INFO
                            else -> HonestStatusLevel.PARTIAL
                        },
                        modifier = Modifier.align(Alignment.CenterVertically)
                    )
                }
                val totalRamMb = metrics?.totalRamMb ?: (memInfo.totalMem / (1024L * 1024L))
                val availRamMb = metrics?.availableRamMb ?: (memInfo.availMem / (1024L * 1024L))
                val thermal = metrics?.thermalState ?: "nominal"
                val socLabel = metrics?.soc ?: android.os.Build.HARDWARE ?: "unknown"
                val accelLabel = metrics?.accelerators?.takeIf { it.isNotEmpty() }?.joinToString(", ") ?: "aarch64"
                Text(
                    text = "Total RAM: $totalRamMb MiB · Available RAM: $availRamMb MiB · Free Storage (StatFs): $liveFreeStorageMb MiB",
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    color = SelfwareColors.TextPrimary
                )
                Text(
                    text = "Thermal State: $thermal · SoC / Accelerators: $socLabel ($accelLabel) · MedGemma Residency Tier: ${metrics?.medgemmaResidencyTier?.wireValue ?: "pending_probe"}",
                    style = MaterialTheme.typography.bodySmall,
                    color = SelfwareColors.TextSecondary
                )
                OutlinedButton(
                    onClick = { onEvaluateCompatibility?.invoke() ?: onModelsChanged() },
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("model_compat_refresh_button")
                ) {
                    Text("Check Live Compatibility")
                }
            }
        }

        // MedGemma 2 E4B Pinned Variants + Extended Catalog Cards
        (MedGemmaPinnedModelCohort + ExtendedBenchmarkModelCohort).forEach { entry ->
            val state = states[entry.id] ?: ModelDownloadState.NotInstalled
            val compat = compatById[entry.id]
            val downloadBlocked = airGapHardLock || compat?.status == ModelCompatibilityStatus.INCOMPATIBLE
            Card(
                colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
                border = BorderStroke(1.dp, SelfwareColors.Hairline),
                shape = RoundedCornerShape(12.dp),
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("model_compat_card_${entry.id}")
            ) {
                Column(
                    modifier = Modifier.padding(14.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    FlowRow(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        Column(modifier = Modifier.weight(1f)) {
                            Text(entry.displayName, color = SelfwareColors.TextPrimary, fontWeight = FontWeight.SemiBold)
                            Text(entry.role, style = MaterialTheme.typography.bodySmall, color = SelfwareColors.TextSecondary)
                        }
                        if (compat != null) {
                            CompatibilityStatusBadge(compat)
                        } else {
                            HonestStatusBadge(
                                label = "REQUIRES ${entry.minRamGiB}GB+",
                                level = HonestStatusLevel.INFO,
                                modifier = Modifier.testTag("model_compat_badge_${entry.id}")
                            )
                        }
                    }

                    Text(
                        "${entry.filename} · ${entry.quantization} · ~${formatBytes(entry.approxSizeBytes)}",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        color = SelfwareColors.TextMuted
                    )

                    if (compat != null) {
                        ModelCompatibilityDetailStrip(compat, includeBadge = false)
                    }

                    if (entry.downloadUrl.isNotBlank()) {
                        when (state) {
                            ModelDownloadState.NotInstalled -> {
                                val btnContainer = if (downloadBlocked) SelfwareColors.TextMuted else SelfwareColors.Accent
                                Button(
                                    onClick = {
                                        if (airGapHardLock) {
                                            states[entry.id] = ModelDownloadState.Failed(
                                                "Blocked by Air-Gap Hard Lock. Unlock in Privacy & Peripherals or adb-push ${entry.filename} to ${modelsDir.absolutePath}."
                                            )
                                        } else if (compat?.status == ModelCompatibilityStatus.INCOMPATIBLE) {
                                            states[entry.id] = ModelDownloadState.Failed(
                                                compat.reasons.firstOrNull() ?: "Incompatible with this device."
                                            )
                                        } else {
                                            scope.launch {
                                                downloadResumableSha256(entry, modelsDir) { next ->
                                                    states[entry.id] = next
                                                    if (next is ModelDownloadState.Installed && next.verified) {
                                                        onModelsChanged()
                                                    }
                                                }
                                            }
                                        }
                                    },
                                    enabled = compat?.status != ModelCompatibilityStatus.INCOMPATIBLE,
                                    colors = ButtonDefaults.buttonColors(
                                        containerColor = btnContainer,
                                        contentColor = contrastContentColor(btnContainer)
                                    ),
                                    modifier = Modifier.fillMaxWidth()
                                ) {
                                    Text(
                                        when {
                                            airGapHardLock -> "Air-Gap Locked (Unlock to Download)"
                                            compat?.status == ModelCompatibilityStatus.INCOMPATIBLE -> "Incompatible With This Device"
                                            else -> "Download & Verify SHA-256"
                                        }
                                    )
                                }
                            }
                            is ModelDownloadState.Downloading -> {
                                LinearProgressIndicator(
                                    progress = { state.progress },
                                    modifier = Modifier.fillMaxWidth(),
                                    color = SelfwareColors.Accent
                                )
                            }
                            ModelDownloadState.VerifyingSha256 -> {
                                LinearProgressIndicator(modifier = Modifier.fillMaxWidth(), color = SelfwareColors.StatusInfo)
                            }
                            is ModelDownloadState.Installed -> {
                                HonestStatusBadge(
                                    if (state.verified) "INSTALLED · SHA-256 VERIFIED" else "SHA-256 CHECK REQUIRED",
                                    if (state.verified) HonestStatusLevel.VERIFIED else HonestStatusLevel.PARTIAL
                                )
                            }
                            is ModelDownloadState.Failed -> {
                                Text(state.reason, style = MaterialTheme.typography.bodySmall, color = HonestStatusLevel.BLOCKED.textColor())
                                OutlinedButton(
                                    onClick = {
                                        if (!downloadBlocked) {
                                            scope.launch {
                                                downloadResumableSha256(entry, modelsDir) { next ->
                                                    states[entry.id] = next
                                                    if (next is ModelDownloadState.Installed && next.verified) {
                                                        onModelsChanged()
                                                    }
                                                }
                                            }
                                        }
                                    },
                                    enabled = !downloadBlocked
                                ) {
                                    Text("Retry / Resume")
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun CompatibilityStatusBadge(compat: ModelCompatibilityEntry) {
    val level = when (compat.status) {
        ModelCompatibilityStatus.COMPATIBLE -> HonestStatusLevel.VERIFIED
        ModelCompatibilityStatus.TIGHT -> HonestStatusLevel.PARTIAL
        ModelCompatibilityStatus.INCOMPATIBLE -> HonestStatusLevel.BLOCKED
    }
    HonestStatusBadge(
        label = compat.status.badgeLabel,
        level = level,
        modifier = Modifier.testTag("model_compat_badge_${compat.modelId}")
    )
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ModelCompatibilityDetailStrip(
    compat: ModelCompatibilityEntry,
    includeBadge: Boolean = true
) {
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp)
        ) {
            if (includeBadge) {
                CompatibilityStatusBadge(compat)
            }
            HonestStatusBadge(
                label = "Est. RAM ${compat.estimatedRamMb} MiB",
                level = HonestStatusLevel.NEUTRAL
            )
            HonestStatusBadge(
                label = "Storage ${compat.storageRequiredMb} MiB",
                level = HonestStatusLevel.NEUTRAL
            )
            if (compat.cachedOnDisk) {
                HonestStatusBadge(
                    label = if (compat.sha256Verified) "CACHED · SHA-256 OK" else "CACHED · UNVERIFIED",
                    level = if (compat.sha256Verified) HonestStatusLevel.VERIFIED else HonestStatusLevel.PARTIAL
                )
            }
        }
        compat.reasons.forEach { reason ->
            Text(
                text = "• $reason",
                style = MaterialTheme.typography.bodySmall,
                color = SelfwareColors.TextSecondary
            )
        }
    }
}

private suspend fun emitDownloadState(
    next: ModelDownloadState,
    onState: (ModelDownloadState) -> Unit
) {
    withContext(Dispatchers.Main) {
        onState(next)
    }
}

private suspend fun downloadResumableSha256(
    entry: AndroidModelCatalogEntry,
    modelsDir: File,
    onState: (ModelDownloadState) -> Unit
) = withContext(Dispatchers.IO) {
    try {
        modelsDir.mkdirs()
        val partFile = File(modelsDir, "${entry.filename}.part")
        val finalFile = File(modelsDir, entry.filename)
        val existingBytes = if (partFile.exists()) partFile.length() else 0L

        val conn = (URL(entry.downloadUrl).openConnection() as HttpURLConnection).apply {
            connectTimeout = 15_000
            readTimeout = 30_000
            if (existingBytes > 0L) {
                setRequestProperty("Range", "bytes=$existingBytes-")
            }
        }
        val code = conn.responseCode
        val append = (code == HttpURLConnection.HTTP_PARTIAL && existingBytes > 0L)
        if (code != HttpURLConnection.HTTP_OK && code != HttpURLConnection.HTTP_PARTIAL) {
            emitDownloadState(ModelDownloadState.Failed("HTTP $code while downloading ${entry.filename}"), onState)
            return@withContext
        }

        val contentLen = conn.contentLengthLong
        val totalExpected = if (contentLen > 0L) (if (append) existingBytes + contentLen else contentLen) else entry.approxSizeBytes

        conn.inputStream.use { input ->
            FileOutputStream(partFile, append).use { output ->
                val buf = ByteArray(128 * 1024)
                var written = if (append) existingBytes else 0L
                while (true) {
                    val n = input.read(buf)
                    if (n <= 0) break
                    output.write(buf, 0, n)
                    written += n
                    val ratio = (written.toFloat() / totalExpected.coerceAtLeast(1L).toFloat()).coerceIn(0f, 1f)
                    emitDownloadState(ModelDownloadState.Downloading(ratio), onState)
                }
            }
        }

        emitDownloadState(ModelDownloadState.VerifyingSha256, onState)
        val digestHex = computeFileSha256Hex(partFile)
        if (entry.expectedSha256.isNotEmpty() && !digestHex.equals(entry.expectedSha256, ignoreCase = true)) {
            partFile.delete()
            emitDownloadState(ModelDownloadState.Failed("SHA-256 mismatch: file rejected and deleted."), onState)
            return@withContext
        }

        if (finalFile.exists()) finalFile.delete()
        check(partFile.renameTo(finalFile)) { "Failed to atomically install ${entry.filename}" }
        emitDownloadState(ModelDownloadState.Installed(digestHex, true), onState)
    } catch (e: Exception) {
        emitDownloadState(ModelDownloadState.Failed(e.message ?: "Download failed"), onState)
    }
}

private fun computeFileSha256Hex(file: File): String {
    val digest = MessageDigest.getInstance("SHA-256")
    val buffer = ByteArray(1024 * 1024)
    FileInputStream(file).use { input ->
        while (true) {
            val read = input.read(buffer)
            if (read <= 0) break
            digest.update(buffer, 0, read)
        }
    }
    return digest.digest().joinToString("") { "%02x".format(it) }
}
