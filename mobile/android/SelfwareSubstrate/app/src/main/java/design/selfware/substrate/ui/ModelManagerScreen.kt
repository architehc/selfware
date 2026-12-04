package design.selfware.substrate.ui

import android.app.ActivityManager
import android.content.Context
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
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
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import design.selfware.substrate.bridge.InferenceMode
import design.selfware.substrate.bridge.LoadedModelsReport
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

sealed interface ModelDownloadState {
    data object NotInstalled : ModelDownloadState
    data class Downloading(val progress: Float) : ModelDownloadState
    data object VerifyingSha256 : ModelDownloadState
    data class Installed(val sha256Hex: String, val verified: Boolean) : ModelDownloadState
    data class Failed(val reason: String) : ModelDownloadState
}

/**
 * Android Model Manager displaying measured `ActivityManager.MemoryInfo` fit badges
 * and a user-initiated, resumable, SHA-256 verified local GGUF installer.
 * Downloads are strictly refused whenever `airGapHardLock == true`.
 */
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
    modifier: Modifier = Modifier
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

    val (tierLabel, tierLevel, tierNotes) = when {
        totalRamGiB >= 11.2 -> Triple(
            "12–16 GB Flagship",
            HonestStatusLevel.VERIFIED,
            "Co-resident FunctionGemma 270M + LFM3-1.7B GSQ-RCO with 4-bit RotatedQ4_0 KV (8k–16k ctx)."
        )
        totalRamGiB >= 7.2 -> Triple(
            "8 GB Android",
            HonestStatusLevel.VERIFIED,
            "Co-resident FunctionGemma 270M + LFM3-1.7B GSQ-RCO with 4-bit RotatedQ4_0 KV (8k ctx)."
        )
        totalRamGiB >= 5.2 -> Triple(
            "6 GB Android",
            HonestStatusLevel.INFO,
            "FunctionGemma 270M + LFM3-1.7B GSQ-RCO with 4-bit RotatedQ4_0 KV (4k ctx)."
        )
        else -> Triple(
            "4 GB Android (Tight RAM)",
            HonestStatusLevel.PARTIAL,
            "Single-resident LFM3-1.7B swap with 4-bit RotatedQ4_0 KV (2k ctx) + aggressive onTrimMemory eviction."
        )
    }

    LaunchedEffect(modelsDir) {
        val scanned = withContext(Dispatchers.IO) {
            DefaultAndroidModelCohort.associate { entry ->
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

    Column(
        modifier = modifier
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
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text("DEVICE MEMORY FIT PROFILE", fontFamily = FontFamily.Monospace, fontSize = 11.sp, color = SelfwareColors.TextMuted)
                    HonestStatusBadge(tierLabel, tierLevel)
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
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    HonestStatusBadge(
                        label = InferenceMode.formatComputeBadge(runtimeMode, modelsReport?.backend),
                        level = if (runtimeMode == InferenceMode.NEURAL_LIVE) HonestStatusLevel.VERIFIED else HonestStatusLevel.PARTIAL
                    )
                    if (modelsReport != null) {
                        Text(
                            text = "${modelsReport.residency} · ${modelsReport.kvPrecision.name}",
                            fontFamily = FontFamily.Monospace,
                            fontSize = 10.sp,
                            color = SelfwareColors.TextMuted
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
            val fits = totalRamGiB >= (entry.minRamGiB - 0.8)
            Card(
                colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
                border = BorderStroke(1.dp, SelfwareColors.Hairline),
                shape = RoundedCornerShape(12.dp),
                modifier = Modifier.fillMaxWidth()
            ) {
                Column(
                    modifier = Modifier.padding(14.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.Top
                    ) {
                        Column(modifier = Modifier.weight(1f)) {
                            Text(entry.displayName, color = SelfwareColors.TextPrimary, fontWeight = FontWeight.SemiBold)
                            Text(entry.role, style = MaterialTheme.typography.bodySmall, color = SelfwareColors.TextSecondary)
                        }
                        HonestStatusBadge(
                            if (fits) "FITS ${entry.minRamGiB}GB+" else "TIGHT RAM",
                            if (fits) HonestStatusLevel.VERIFIED else HonestStatusLevel.PARTIAL
                        )
                    }

                    Text(
                        "${entry.filename} · ${entry.quantization} · ~${formatBytes(entry.approxSizeBytes)}",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        color = SelfwareColors.TextMuted
                    )

                    when (state) {
                        ModelDownloadState.NotInstalled -> {
                            Button(
                                onClick = {
                                    if (airGapHardLock) {
                                        states[entry.id] = ModelDownloadState.Failed(
                                            "Blocked by Air-Gap Hard Lock. Unlock in Privacy tab or adb-push the GGUF to ${modelsDir.absolutePath}."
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
                                colors = ButtonDefaults.buttonColors(
                                    containerColor = if (airGapHardLock) SelfwareColors.TextMuted else SelfwareColors.PhiAmber
                                ),
                                modifier = Modifier.fillMaxWidth()
                            ) {
                                Text(if (airGapHardLock) "Air-Gap Locked (Unlock to Download)" else "Download & Verify SHA-256")
                            }
                        }

                        is ModelDownloadState.Downloading -> {
                            LinearProgressIndicator(
                                progress = { state.progress },
                                modifier = Modifier.fillMaxWidth(),
                                color = SelfwareColors.PhiAmber
                            )
                            Text(
                                text = String.format(Locale.US, "Downloading %.0f%% (HTTP Range Resumable)", state.progress * 100f),
                                fontFamily = FontFamily.Monospace,
                                fontSize = 11.sp,
                                color = SelfwareColors.TextSecondary
                            )
                        }

                        ModelDownloadState.VerifyingSha256 -> {
                            LinearProgressIndicator(modifier = Modifier.fillMaxWidth(), color = SelfwareColors.PhiGold)
                            Text(
                                "Streaming SHA-256 Verification...",
                                fontFamily = FontFamily.Monospace,
                                fontSize = 11.sp,
                                color = SelfwareColors.PhiGold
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
                            Text(state.reason, style = MaterialTheme.typography.bodySmall, color = SelfwareColors.StatusBlocked)
                            OutlinedButton(
                                onClick = {
                                    if (!airGapHardLock) {
                                        scope.launch {
                                            downloadResumableSha256(entry, modelsDir) { next ->
                                                states[entry.id] = next
                                                if (next is ModelDownloadState.Installed && next.verified) {
                                                    onModelsChanged()
                                                }
                                            }
                                        }
                                    }
                                }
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
