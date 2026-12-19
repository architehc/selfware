package design.selfware.substrate.ui

import android.app.ActivityManager
import android.content.Context
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.net.Uri
import android.provider.OpenableColumns
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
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
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import design.selfware.substrate.bridge.AirGapNetworkController
import design.selfware.substrate.bridge.AirGapNetworkException
import design.selfware.substrate.bridge.AirGapTransferPolicyController
import design.selfware.substrate.bridge.InferenceMode
import design.selfware.substrate.bridge.LoadedModelsReport
import design.selfware.substrate.bridge.ModelCompatibilityEntry
import design.selfware.substrate.bridge.ModelCompatibilityReport
import design.selfware.substrate.bridge.ModelCompatibilityStatus
import design.selfware.substrate.bridge.PinnedInetAddressSslSocketFactory
import design.selfware.substrate.bridge.SelfwareCoreJni
import design.selfware.substrate.peripherals.AndroidPeripheralBridge
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.InetAddress
import java.net.URL
import java.nio.ByteBuffer
import java.nio.channels.FileChannel
import java.nio.file.AtomicMoveNotSupportedException
import java.nio.file.Files
import java.nio.file.LinkOption
import java.nio.file.Path
import java.nio.file.StandardCopyOption
import java.nio.file.StandardOpenOption
import java.security.MessageDigest
import java.util.Locale
import java.util.UUID
import java.util.concurrent.locks.ReentrantLock
import javax.net.ssl.HttpsURLConnection
import kotlin.concurrent.withLock

private val MODEL_INSTALL_WRITER_MUTEX = Mutex()
private val MODEL_INSTALL_PROMOTION_LOCK = ReentrantLock()
private val DEFAULT_MODEL_HTTP_CONNECTION_FACTORY: (URL) -> HttpURLConnection =
    { url -> url.openConnection() as HttpURLConnection }

data class AndroidModelCatalogEntry(
    val id: String,
    val displayName: String,
    val filename: String,
    val role: String,
    val quantization: String,
    val approxSizeBytes: Long,
    val minRamGiB: Int,
    val expectedSha256: String,
    val downloadUrl: String,
    val expectedSizeBytes: Long = approxSizeBytes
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

/**
 * Tappable zero-key hardware-fit recipe card (`selfware boot --cards` style, Pass C).
 */
data class BootRecipeCardSpec(
    val id: String,
    val title: String,
    val subtitle: String,
    val footprint: String,
    val minRamGiB: Int,
    val modelIds: List<String>,
    val isLanOffload: Boolean
)

val DefaultBootRecipes = listOf(
    BootRecipeCardSpec(
        id = "fast-router",
        title = "Fast Offline Router",
        subtitle = "Voice intent routing & instant local tools",
        footprint = "273 MiB · 4 GB+",
        minRamGiB = 4,
        modelIds = listOf("functiongemma-270m-it"),
        isLanOffload = false
    ),
    BootRecipeCardSpec(
        id = "balanced-builder",
        title = "Balanced Local Builder",
        subtitle = "Router + LFM3-1.7B GSQ-RCO with 4-bit KV",
        footprint = "1.2 GiB · 6 GB+",
        minRamGiB = 6,
        modelIds = listOf("functiongemma-270m-it", "lfm3-1.7b-gsq-1gb"),
        isLanOffload = false
    ),
    BootRecipeCardSpec(
        id = "pro-cohort",
        title = "Pro Full Cohort",
        subtitle = "Flagship Q6_K_SLQ builder + full local prefill",
        footprint = "1.8 GiB · 8 GB+",
        minRamGiB = 8,
        modelIds = listOf("functiongemma-270m-it", "lfm3-1.7b-gsq-slq"),
        isLanOffload = false
    ),
    BootRecipeCardSpec(
        id = "desktop-lan",
        title = "Desktop LAN Offload",
        subtitle = "RFC-1918 LAN Ed25519 + Hardware-Attested Pairing",
        footprint = "0 MiB phone RAM · LAN",
        minRamGiB = 0,
        modelIds = emptyList(),
        isLanOffload = true
    )
)

sealed interface ModelDownloadState {
    data object NotInstalled : ModelDownloadState
    data class Downloading(val progress: Float) : ModelDownloadState
    data class Paused(val downloadedBytes: Long, val totalBytes: Long) : ModelDownloadState {
        val progress: Float
            get() = (downloadedBytes.toFloat() / totalBytes.coerceAtLeast(1L).toFloat()).coerceIn(0f, 1f)
    }
    data object VerifyingSha256 : ModelDownloadState
    data class Installed(val sha256Hex: String, val verified: Boolean) : ModelDownloadState
    data class Failed(val reason: String) : ModelDownloadState

    companion object {
        fun Error(reason: String): Failed = Failed(reason)
    }
}

/**
 * Durable `.part.meta.json` sidecar persisted alongside `${filename}.part` so paused/interrupted
 * HTTP `Range` downloads survive Activity and process recreation (`Pass-2 P1`).
 */
data class PersistedPartDownloadMetadata(
    val modelId: String,
    val filename: String,
    val downloadUrl: String,
    val expectedSha256: String,
    val expectedSizeBytes: Long,
    val downloadedBytes: Long,
    val paused: Boolean,
    val updatedAtUnixMs: Long = System.currentTimeMillis()
) {
    fun toJsonString(): String = JSONObject()
        .put("model_id", modelId)
        .put("filename", filename)
        .put("download_url", downloadUrl)
        .put("expected_sha256", expectedSha256)
        .put("expected_size_bytes", expectedSizeBytes)
        .put("downloaded_bytes", downloadedBytes)
        .put("paused", paused)
        .put("updated_at_unix_ms", updatedAtUnixMs)
        .toString()

    companion object {
        fun fromJsonOrNull(raw: String): PersistedPartDownloadMetadata? = runCatching {
            val obj = JSONObject(raw)
            val modelId = obj.optString("model_id", "").trim()
            val filename = obj.optString("filename", "").trim()
            if (modelId.isEmpty() || filename.isEmpty()) return@runCatching null
            PersistedPartDownloadMetadata(
                modelId = modelId,
                filename = filename,
                downloadUrl = obj.optString("download_url", "").trim(),
                expectedSha256 = obj.optString("expected_sha256", "").trim(),
                expectedSizeBytes = obj.optLong("expected_size_bytes", 0L).coerceAtLeast(0L),
                downloadedBytes = obj.optLong("downloaded_bytes", 0L).coerceAtLeast(0L),
                paused = obj.optBoolean("paused", true),
                updatedAtUnixMs = obj.optLong("updated_at_unix_ms", 0L)
            )
        }.getOrNull()
    }
}

object PartDownloadMetaStore {
    fun partFileFor(modelsDir: File, entry: AndroidModelCatalogEntry): File =
        File(modelsDir, "${entry.filename}.part")

    fun metaFileFor(modelsDir: File, entry: AndroidModelCatalogEntry): File =
        File(modelsDir, "${entry.filename}.part.meta.json")

    fun writeMetadata(modelsDir: File, entry: AndroidModelCatalogEntry, downloadedBytes: Long, paused: Boolean) {
        val modelsPath = modelsDir.toPath()
        if (Files.isSymbolicLink(modelsPath)) return
        modelsDir.mkdirs()
        val metaFile = metaFileFor(modelsDir, entry)
        if (Files.isSymbolicLink(metaFile.toPath())) return
        val total = entry.expectedSizeBytes.takeIf { it > 0L } ?: entry.approxSizeBytes
        val payload = PersistedPartDownloadMetadata(
            modelId = entry.id,
            filename = entry.filename,
            downloadUrl = entry.downloadUrl,
            expectedSha256 = entry.expectedSha256,
            expectedSizeBytes = total,
            downloadedBytes = downloadedBytes.coerceAtLeast(0L),
            paused = paused
        ).toJsonString().toByteArray(Charsets.UTF_8)
        val tmp = File(modelsDir, "${entry.filename}.part.meta.json.tmp")
        if (!Files.isSymbolicLink(tmp.toPath())) {
            tmp.writeBytes(payload)
            if (!tmp.renameTo(metaFile)) {
                metaFile.writeBytes(payload)
                tmp.delete()
            }
        }
    }

    fun readMetadataOrNull(modelsDir: File, entry: AndroidModelCatalogEntry): PersistedPartDownloadMetadata? {
        val metaFile = metaFileFor(modelsDir, entry)
        val metaPath = metaFile.toPath()
        if (Files.isSymbolicLink(metaPath) || !Files.isRegularFile(metaPath, LinkOption.NOFOLLOW_LINKS)) {
            return null
        }
        return runCatching {
            PersistedPartDownloadMetadata.fromJsonOrNull(metaFile.readText(Charsets.UTF_8))
        }.getOrNull()
    }

    fun inspectResumablePausedState(modelsDir: File, entry: AndroidModelCatalogEntry): ModelDownloadState.Paused? {
        val partPath = partFileFor(modelsDir, entry).toPath()
        if (Files.isSymbolicLink(partPath) || !Files.isRegularFile(partPath, LinkOption.NOFOLLOW_LINKS)) {
            return null
        }
        val partBytes = runCatching { Files.size(partPath) }.getOrDefault(0L)
        val meta = readMetadataOrNull(modelsDir, entry)
        if (partBytes <= 0L && (meta == null || !meta.paused)) {
            return null
        }
        if (meta != null && meta.expectedSha256.isNotEmpty() &&
            !meta.expectedSha256.equals(entry.expectedSha256, ignoreCase = true)
        ) {
            cancelAndDeletePart(modelsDir, entry)
            return null
        }
        val total = (entry.expectedSizeBytes.takeIf { it > 0L } ?: meta?.expectedSizeBytes?.takeIf { it > 0L } ?: entry.approxSizeBytes)
            .coerceAtLeast(1L)
        if (partBytes > total) {
            cancelAndDeletePart(modelsDir, entry)
            return null
        }
        return ModelDownloadState.Paused(downloadedBytes = partBytes, totalBytes = total)
    }

    fun deleteMetaOnly(modelsDir: File, entry: AndroidModelCatalogEntry) {
        val metaPath = metaFileFor(modelsDir, entry).toPath()
        if (!Files.isSymbolicLink(metaPath)) {
            runCatching { Files.deleteIfExists(metaPath) }
        }
    }

    fun cancelAndDeletePart(modelsDir: File, entry: AndroidModelCatalogEntry) {
        val partPath = partFileFor(modelsDir, entry).toPath()
        if (!Files.isSymbolicLink(partPath)) {
            runCatching { Files.deleteIfExists(partPath) }
        }
        deleteMetaOnly(modelsDir, entry)
    }
}

/**
 * Preflight confirmation summary separating recipe/model selection from WAN download consent (`Pass-2 P1`).
 */
data class ModelDownloadPreflightSpec(
    val title: String,
    val entries: List<AndroidModelCatalogEntry>,
    val totalBytes: Long,
    val remainingBytesToDownload: Long,
    val networkTransportLabel: String,
    val freeStorageBytes: Long?,
    val requiredStorageBytesWithHeadroom: Long,
    val hasEnoughStorage: Boolean,
    val preservedBackupFiles: List<String>
) {
    companion object {
        const val STORAGE_SAFETY_HEADROOM_BYTES: Long = 64L * 1024L * 1024L // 64 MiB

        fun build(
            title: String,
            entries: List<AndroidModelCatalogEntry>,
            modelsDir: File,
            freeStorageMb: Long?,
            networkTransportLabel: String
        ): ModelDownloadPreflightSpec {
            val totalBytes = entries.sumOf { (it.expectedSizeBytes.takeIf { s -> s > 0L } ?: it.approxSizeBytes).coerceAtLeast(0L) }
            val existingPartBytes = entries.sumOf { entry ->
                val partPath = PartDownloadMetaStore.partFileFor(modelsDir, entry).toPath()
                if (!Files.isSymbolicLink(partPath) && Files.isRegularFile(partPath, LinkOption.NOFOLLOW_LINKS)) {
                    runCatching { Files.size(partPath) }.getOrDefault(0L).coerceAtLeast(0L)
                } else {
                    0L
                }
            }
            val remaining = (totalBytes - existingPartBytes).coerceAtLeast(0L)
            val requiredWithHeadroom = remaining + STORAGE_SAFETY_HEADROOM_BYTES
            val freeBytes = freeStorageMb?.takeIf { it >= 0L }?.let { it * 1024L * 1024L }
            val enough = freeBytes != null && freeBytes >= requiredWithHeadroom
            val backups = entries.mapNotNull { entry ->
                val finalPath = File(modelsDir, entry.filename).toPath()
                val bakPath = File(modelsDir, "${entry.filename}.bak").toPath()
                when {
                    !Files.isSymbolicLink(finalPath) && Files.isRegularFile(finalPath, LinkOption.NOFOLLOW_LINKS) ->
                        "${entry.filename} (preserved as .bak until SHA-256 verified)"
                    !Files.isSymbolicLink(bakPath) && Files.isRegularFile(bakPath, LinkOption.NOFOLLOW_LINKS) ->
                        "${entry.filename}.bak (verified fallback preserved)"
                    else -> null
                }
            }
            return ModelDownloadPreflightSpec(
                title = title,
                entries = entries,
                totalBytes = totalBytes,
                remainingBytesToDownload = remaining,
                networkTransportLabel = networkTransportLabel,
                freeStorageBytes = freeBytes,
                requiredStorageBytesWithHeadroom = requiredWithHeadroom,
                hasEnoughStorage = enough,
                preservedBackupFiles = backups
            )
        }
    }
}

private fun measureLiveNetworkTransportLabel(context: Context): String = runCatching {
    val cm = context.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
        ?: return@runCatching "Unmeasured"
    val net = cm.activeNetwork ?: return@runCatching "Offline / No Active Network"
    val caps = cm.getNetworkCapabilities(net) ?: return@runCatching "Unmeasured"
    val metered = !caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)
    when {
        caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) ->
            if (metered) "Wi-Fi (Metered Hotspot)" else "Wi-Fi (Unmetered)"
        caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) -> "Ethernet"
        caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) -> "Cellular (Metered)"
        else -> if (metered) "Metered Network" else "Active Network"
    }
}.getOrDefault("Unmeasured")

internal fun isExpectedSha256Matched(
    expectedSha256: String,
    actualSha256Hex: String
): Boolean {
    val expected = expectedSha256.trim()
    val actual = actualSha256Hex.trim()
    return expected.isNotEmpty() && actual.isNotEmpty() && actual.equals(expected, ignoreCase = true)
}

internal fun isInstalledModelVerified(
    expectedSha256: String,
    installed: ModelDownloadState.Installed
): Boolean = installed.verified && isExpectedSha256Matched(expectedSha256, installed.sha256Hex)

internal fun recoverInterruptedModelInstallIfNeeded(
    dest: File,
    expectedMinBytes: Long = 1L,
    expectedSha256: String? = null
): Boolean = recoverInterruptedModelInstallIfNeeded(
    dest = dest.toPath(),
    expectedMinBytes = expectedMinBytes,
    expectedSha256 = expectedSha256
)

internal fun hasGgufMagicHeader(path: Path): Boolean = runCatching {
    if (Files.isSymbolicLink(path) || !Files.isRegularFile(path, LinkOption.NOFOLLOW_LINKS)) {
        return@runCatching false
    }
    if (Files.size(path) < 4L) {
        return@runCatching false
    }
    Files.newInputStream(path, LinkOption.NOFOLLOW_LINKS).use { stream ->
        val header = ByteArray(4)
        var offset = 0
        while (offset < 4) {
            val n = stream.read(header, offset, 4 - offset)
            if (n <= 0) return@runCatching false
            offset += n
        }
        header[0] == 'G'.code.toByte() &&
            header[1] == 'G'.code.toByte() &&
            header[2] == 'U'.code.toByte() &&
            header[3] == 'F'.code.toByte()
    }
}.getOrDefault(false)

internal fun recoverInterruptedModelInstallIfNeeded(
    dest: Path,
    expectedMinBytes: Long = 1L,
    expectedSha256: String? = null
): Boolean {
    val parentPath = dest.parent ?: dest.toAbsolutePath().parent ?: return false
    if (Files.isSymbolicLink(parentPath) || Files.isSymbolicLink(dest)) {
        return false
    }
    val destName = dest.fileName?.toString() ?: return false

    runCatching {
        Files.newDirectoryStream(parentPath).use { stream ->
            for (candidate in stream) {
                val name = candidate.fileName?.toString().orEmpty()
                if ((name.startsWith("$destName.install-") && name.endsWith(".tmp")) ||
                    name.startsWith("$destName.verified.")
                ) {
                    deleteRegularFileNoFollow(candidate)
                }
            }
        }
    }

    val backupPath = dest.resolveSibling("$destName.bak")
    if (Files.isSymbolicLink(backupPath) || !Files.isRegularFile(backupPath, LinkOption.NOFOLLOW_LINKS)) {
        return false
    }
    val backupBytes = Files.size(backupPath)
    if (backupBytes <= 0L) {
        return false
    }

    val destIsSymlink = Files.isSymbolicLink(dest)
    val destExists = destIsSymlink || Files.exists(dest, LinkOption.NOFOLLOW_LINKS)
    if (destExists && !destIsSymlink && Files.isDirectory(dest, LinkOption.NOFOLLOW_LINKS)) {
        return false
    }
    if (destExists && !destIsSymlink && Files.isSameFile(dest, backupPath)) {
        return false
    }

    val minBytes = maxOf(1L, expectedMinBytes)
    val expectedTrimmed = expectedSha256?.trim().orEmpty()
    val isGgufFile = destName.lowercase(Locale.US).endsWith(".gguf")
    val bakHasGgufMagic = isGgufFile && hasGgufMagicHeader(backupPath)
    val bakShaHex = runCatching { computeFileSha256Hex(backupPath) }.getOrNull()
    if (bakShaHex == null) {
        deleteRegularFileNoFollow(backupPath)
        fsyncDirectoryBestEffort(parentPath)
        return false
    }

    val destIsRegular = destExists && !destIsSymlink && Files.isRegularFile(dest, LinkOption.NOFOLLOW_LINKS)
    val destSize = if (destIsRegular) Files.size(dest) else -1L
    val destHasValidGgufMagic = isGgufFile && destIsRegular && hasGgufMagicHeader(dest)
    val destMatchesExpectedSha = destIsRegular &&
        destSize >= minBytes &&
        expectedTrimmed.isNotEmpty() &&
        runCatching { isExpectedSha256Matched(expectedTrimmed, computeFileSha256Hex(dest)) }.getOrDefault(false)

    val bakMatchesExpectedSha = expectedTrimmed.isNotEmpty() && isExpectedSha256Matched(expectedTrimmed, bakShaHex)

    // Never clobber a valid GGUF destination with a corrupt non-GGUF .bak file.
    if (isGgufFile && destHasValidGgufMagic && !bakHasGgufMagic && (expectedTrimmed.isEmpty() || destMatchesExpectedSha)) {
        deleteRegularFileNoFollow(backupPath)
        fsyncDirectoryBestEffort(parentPath)
        return false
    }

    val needsRestore = when {
        !destExists -> true
        !destIsRegular -> true
        destSize <= 0L -> true
        destSize < minBytes -> true
        expectedTrimmed.isNotEmpty() -> !destMatchesExpectedSha
        isGgufFile && !destHasValidGgufMagic && bakHasGgufMagic -> true
        else -> destSize < backupBytes
    }

    if (!needsRestore) {
        deleteRegularFileNoFollow(backupPath)
        fsyncDirectoryBestEffort(parentPath)
        return false
    }

    // Verify .bak integrity (expected SHA-256 or valid GGUF magic header when expectedSha256 is pinned) before restoring!
    if (expectedTrimmed.isNotEmpty() && !bakMatchesExpectedSha && !bakHasGgufMagic) {
        deleteRegularFileNoFollow(backupPath)
        fsyncDirectoryBestEffort(parentPath)
        return false
    }

    if (destExists) {
        Files.deleteIfExists(dest)
    }
    fsyncRegularFile(backupPath)
    try {
        Files.move(
            backupPath,
            dest,
            StandardCopyOption.REPLACE_EXISTING,
            StandardCopyOption.ATOMIC_MOVE
        )
    } catch (_: AtomicMoveNotSupportedException) {
        Files.move(
            backupPath,
            dest,
            StandardCopyOption.REPLACE_EXISTING
        )
    }
    fsyncRegularFile(dest)
    val restoredSha = computeFileSha256Hex(dest)
    check(restoredSha.equals(bakShaHex, ignoreCase = true)) {
        "Recovered backup SHA-256 mismatch for $destName: expected $bakShaHex, got $restoredSha"
    }
    fsyncDirectoryBestEffort(parentPath)
    return true
}

internal fun verifyAndInstallDownloadedPartFile(
    entry: AndroidModelCatalogEntry,
    partFile: File,
    finalFile: File,
    atomicMover: (Path, Path) -> Unit = { src, dst ->
        Files.move(
            src,
            dst,
            StandardCopyOption.REPLACE_EXISTING,
            StandardCopyOption.ATOMIC_MOVE
        )
    },
    siblingCopier: (Path, Path) -> Unit = { src, siblingTmp ->
        Files.copy(src, siblingTmp, LinkOption.NOFOLLOW_LINKS)
    },
    siblingAtomicPromoter: (Path, Path) -> Unit = { siblingTmp, dst ->
        Files.move(
            siblingTmp,
            dst,
            StandardCopyOption.REPLACE_EXISTING,
            StandardCopyOption.ATOMIC_MOVE
        )
    },
    finalFsyncer: (Path) -> Unit = ::fsyncRegularFile
): ModelDownloadState = MODEL_INSTALL_PROMOTION_LOCK.withLock {
    val partPath = partFile.toPath()
    val finalPath = finalFile.toPath()
    val parentDir = finalFile.parentFile ?: finalFile.absoluteFile.parentFile
        ?: return@withLock ModelDownloadState.Failed("Missing parent directory for ${entry.filename}.")
    val parentPath = parentDir.toPath()
    val partParentPath = (partFile.parentFile ?: partFile.absoluteFile.parentFile)?.toPath()

    if (Files.isSymbolicLink(parentPath) ||
        (partParentPath != null && Files.isSymbolicLink(partParentPath)) ||
        Files.isSymbolicLink(partPath) ||
        Files.isSymbolicLink(finalPath)
    ) {
        return@withLock ModelDownloadState.Failed("Refusing symbolic link in model install path for ${entry.filename}.")
    }
    if (!Files.isRegularFile(partPath, LinkOption.NOFOLLOW_LINKS)) {
        return@withLock ModelDownloadState.Failed("Downloaded part file is missing or not a regular file.")
    }
    if (Files.exists(finalPath, LinkOption.NOFOLLOW_LINKS) &&
        !Files.isRegularFile(finalPath, LinkOption.NOFOLLOW_LINKS)
    ) {
        return@withLock ModelDownloadState.Failed("Destination path for ${entry.filename} is not a regular file.")
    }

    val expected = entry.expectedSha256.trim()
    if (expected.isEmpty()) {
        deleteRegularFileNoFollow(partPath)
        return@withLock ModelDownloadState.Failed("Missing pinned expected SHA-256.")
    }
    val partSizeBytes = Files.size(partPath)
    if (entry.expectedSizeBytes > 0L && partSizeBytes != entry.expectedSizeBytes) {
        deleteRegularFileNoFollow(partPath)
        return@withLock ModelDownloadState.Failed(
            "Pinned model size mismatch: .part length ($partSizeBytes B) != expectedSizeBytes (${entry.expectedSizeBytes} B)."
        )
    }
    val digestHex = computeFileSha256Hex(partPath)
    if (!digestHex.equals(expected, ignoreCase = true)) {
        deleteRegularFileNoFollow(partPath)
        return@withLock ModelDownloadState.Failed("SHA-256 mismatch: file rejected and deleted.")
    }

    if (!Files.exists(parentPath, LinkOption.NOFOLLOW_LINKS)) {
        Files.createDirectories(parentPath)
    }
    check(!Files.isSymbolicLink(parentPath) && Files.isDirectory(parentPath, LinkOption.NOFOLLOW_LINKS)) {
        "Model parent directory is not a regular directory: $parentPath"
    }

    val stagedPath = parentPath.resolve("${finalFile.name}.verified.${UUID.randomUUID()}")
    check(!Files.exists(stagedPath, LinkOption.NOFOLLOW_LINKS)) {
        "Staged model path collision for ${stagedPath.fileName}"
    }
    Files.move(partPath, stagedPath)
    val verifiedBytes = Files.size(stagedPath)
    try {
        fsyncRegularFile(stagedPath)
    } catch (t: Throwable) {
        deleteRegularFileNoFollow(stagedPath)
        throw t
    }

    val backupPath = finalPath.resolveSibling("${finalPath.fileName}.bak")
    if (Files.isSymbolicLink(backupPath)) {
        deleteRegularFileNoFollow(stagedPath)
        throw IllegalStateException("Refusing symbolic link at backup path ${backupPath.fileName}")
    }
    val hadExistingFinal = Files.exists(finalPath, LinkOption.NOFOLLOW_LINKS)
    if (hadExistingFinal && !Files.isRegularFile(finalPath, LinkOption.NOFOLLOW_LINKS)) {
        deleteRegularFileNoFollow(stagedPath)
        throw IllegalStateException("Refusing non-regular destination path ${finalPath.fileName}")
    }
    val isGgufTarget = finalFile.name.lowercase(Locale.US).endsWith(".gguf")
    val preExistingValidBak = Files.exists(backupPath, LinkOption.NOFOLLOW_LINKS) &&
        !Files.isSymbolicLink(backupPath) &&
        Files.isRegularFile(backupPath, LinkOption.NOFOLLOW_LINKS) &&
        Files.size(backupPath) > 0L &&
        (!isGgufTarget || hasGgufMagicHeader(backupPath))
    val finalSizeBeforeInstall = if (hadExistingFinal) runCatching { Files.size(finalPath) }.getOrDefault(0L) else 0L
    val finalAppearsCorrupt = !hadExistingFinal ||
        finalSizeBeforeInstall <= 0L ||
        (isGgufTarget && preExistingValidBak && !hasGgufMagicHeader(finalPath))

    val backupSha256: String?
    val hasRestorableBackup: Boolean
    if (preExistingValidBak && finalAppearsCorrupt) {
        // P1 #6: Preserve pre-existing valid `.bak` when `finalPath` is missing or corrupt instead of clobbering `.bak`!
        try {
            fsyncRegularFile(backupPath)
            backupSha256 = computeFileSha256Hex(backupPath)
            hasRestorableBackup = true
        } catch (bakErr: Throwable) {
            deleteRegularFileNoFollow(stagedPath)
            throw IllegalStateException("Failed to verify preserved backup copy at ${backupPath.fileName}", bakErr)
        }
    } else if (hadExistingFinal && finalSizeBeforeInstall > 0L) {
        val preCopyFinalSha = try {
            computeFileSha256Hex(finalPath)
        } catch (hashErr: Throwable) {
            deleteRegularFileNoFollow(stagedPath)
            throw IllegalStateException("Failed to hash existing ${entry.filename} before staging backup", hashErr)
        }
        if (Files.exists(backupPath, LinkOption.NOFOLLOW_LINKS)) {
            check(!Files.isSymbolicLink(backupPath)) {
                "Refusing symbolic link at backup path ${backupPath.fileName}"
            }
            Files.delete(backupPath)
        }
        try {
            Files.copy(
                finalPath,
                backupPath,
                StandardCopyOption.REPLACE_EXISTING,
                LinkOption.NOFOLLOW_LINKS
            )
            fsyncRegularFile(backupPath)
            check(!Files.isSameFile(finalPath, backupPath)) {
                "Backup copy at ${backupPath.fileName} must not alias ${finalPath.fileName}"
            }
            val copiedBakSha = computeFileSha256Hex(backupPath)
            check(copiedBakSha.equals(preCopyFinalSha, ignoreCase = true)) {
                "Backup copy SHA-256 mismatch at ${backupPath.fileName}: expected $preCopyFinalSha, got $copiedBakSha"
            }
            fsyncDirectoryBestEffort(parentPath)
            backupSha256 = preCopyFinalSha
            hasRestorableBackup = true
        } catch (copyErr: Throwable) {
            deleteRegularFileNoFollow(backupPath)
            deleteRegularFileNoFollow(stagedPath)
            throw IllegalStateException("Failed to stage durable backup copy of existing ${entry.filename}", copyErr)
        }
    } else {
        if (Files.exists(backupPath, LinkOption.NOFOLLOW_LINKS)) {
            deleteRegularFileNoFollow(backupPath)
        }
        backupSha256 = null
        hasRestorableBackup = false
    }

    fun isLiveFinalIntactWithBackup(): Boolean =
        backupSha256 != null &&
            !Files.isSymbolicLink(finalPath) &&
            Files.isRegularFile(finalPath, LinkOption.NOFOLLOW_LINKS) &&
            runCatching {
                Files.size(finalPath) == Files.size(backupPath) &&
                    computeFileSha256Hex(finalPath).equals(backupSha256, ignoreCase = true)
            }.getOrDefault(false)

    fun restoreBackupToFinalOnFailure() {
        if (hasRestorableBackup &&
            backupSha256 != null &&
            !Files.isSymbolicLink(backupPath) &&
            Files.isRegularFile(backupPath, LinkOption.NOFOLLOW_LINKS)
        ) {
            val finalIsSymlink = Files.isSymbolicLink(finalPath)
            val finalExists = finalIsSymlink || Files.exists(finalPath, LinkOption.NOFOLLOW_LINKS)
            if (finalExists) {
                check(finalIsSymlink || !Files.isDirectory(finalPath, LinkOption.NOFOLLOW_LINKS)) {
                    "Refusing rollback over directory at ${finalPath.fileName}"
                }
                if (!finalIsSymlink) {
                    check(!Files.isSameFile(finalPath, backupPath)) {
                        "Refusing rollback from aliased backup path ${backupPath.fileName}"
                    }
                }
                Files.deleteIfExists(finalPath)
            }
            fsyncRegularFile(backupPath)
            try {
                Files.move(
                    backupPath,
                    finalPath,
                    StandardCopyOption.REPLACE_EXISTING,
                    StandardCopyOption.ATOMIC_MOVE
                )
            } catch (_: AtomicMoveNotSupportedException) {
                Files.move(
                    backupPath,
                    finalPath,
                    StandardCopyOption.REPLACE_EXISTING
                )
            }
            fsyncRegularFile(finalPath)
            val restoredSha = computeFileSha256Hex(finalPath)
            check(restoredSha.equals(backupSha256, ignoreCase = true)) {
                "Restored backup SHA-256 mismatch for ${finalPath.fileName}: expected $backupSha256, got $restoredSha"
            }
            fsyncDirectoryBestEffort(parentPath)
        }
    }

    try {
        atomicMover(stagedPath, finalPath)
        check(
            !Files.isSymbolicLink(finalPath) &&
                Files.isRegularFile(finalPath, LinkOption.NOFOLLOW_LINKS) &&
                Files.size(finalPath) == verifiedBytes
        ) {
            "Installed model verification failed after atomic move for ${entry.filename}"
        }
        fsyncDirectoryBestEffort(parentPath)
    } catch (_: AtomicMoveNotSupportedException) {
        val siblingTmpPath = finalPath.resolveSibling("${finalPath.fileName}.install-${UUID.randomUUID()}.tmp")
        if (Files.isSymbolicLink(siblingTmpPath) || Files.exists(siblingTmpPath, LinkOption.NOFOLLOW_LINKS)) {
            deleteRegularFileNoFollow(stagedPath)
            if (hasRestorableBackup &&
                !Files.isSymbolicLink(backupPath) &&
                Files.isRegularFile(backupPath, LinkOption.NOFOLLOW_LINKS)
            ) {
                if (isLiveFinalIntactWithBackup()) {
                    deleteRegularFileNoFollow(backupPath)
                } else {
                    restoreBackupToFinalOnFailure()
                }
            }
            throw IllegalStateException("Staged sibling path collision or symlink at ${siblingTmpPath.fileName}")
        }

        try {
            // Stage full bytes onto a same-directory temporary sibling and fsync BEFORE touching finalPath,
            // eliminating any cross-volume O_TRUNC truncation window on the installed GGUF.
            siblingCopier(stagedPath, siblingTmpPath)
            check(
                !Files.isSymbolicLink(siblingTmpPath) &&
                    Files.isRegularFile(siblingTmpPath, LinkOption.NOFOLLOW_LINKS) &&
                    Files.size(siblingTmpPath) == verifiedBytes
            ) {
                "Same-volume temporary sibling verification failed for ${siblingTmpPath.fileName}"
            }
            FileChannel.open(siblingTmpPath, StandardOpenOption.WRITE, LinkOption.NOFOLLOW_LINKS).use { ch ->
                ch.force(true)
            }
            if (hasRestorableBackup && Files.exists(backupPath, LinkOption.NOFOLLOW_LINKS)) {
                fsyncRegularFile(backupPath)
            }
            check(!Files.isSymbolicLink(finalPath)) {
                "Refusing promotion over symbolic link at ${finalPath.fileName}"
            }
            siblingAtomicPromoter(siblingTmpPath, finalPath)
            val promotedOk = !Files.isSymbolicLink(finalPath) &&
                Files.isRegularFile(finalPath, LinkOption.NOFOLLOW_LINKS) &&
                Files.size(finalPath) == verifiedBytes
            if (!promotedOk) {
                throw IllegalStateException("Failed to atomically install ${entry.filename}")
            }
        } catch (t: Throwable) {
            deleteRegularFileNoFollow(siblingTmpPath)
            if (hasRestorableBackup &&
                !Files.isSymbolicLink(backupPath) &&
                Files.isRegularFile(backupPath, LinkOption.NOFOLLOW_LINKS)
            ) {
                if (isLiveFinalIntactWithBackup()) {
                    deleteRegularFileNoFollow(backupPath)
                } else {
                    restoreBackupToFinalOnFailure()
                }
            }
            deleteRegularFileNoFollow(stagedPath)
            throw t
        }

        deleteRegularFileNoFollow(stagedPath)
        fsyncDirectoryBestEffort(parentPath)
    } catch (t: Throwable) {
        deleteRegularFileNoFollow(stagedPath)
        if (hasRestorableBackup &&
            !Files.isSymbolicLink(backupPath) &&
            Files.isRegularFile(backupPath, LinkOption.NOFOLLOW_LINKS)
        ) {
            if (isLiveFinalIntactWithBackup()) {
                deleteRegularFileNoFollow(backupPath)
            } else {
                restoreBackupToFinalOnFailure()
            }
        }
        throw t
    }

    // Re-verify regular file, exact expectedSizeBytes, SHA-256, and durable fsync over the relocated destination (`P0 #3`, `P1 #6`),
    // keeping `backupPath` intact on disk until post-relocation size + SHA-256 + finalFsyncer verification 100% succeeds!
    val relocatedSha256Hex = try {
        if (Files.isSymbolicLink(finalPath) || !Files.isRegularFile(finalPath, LinkOption.NOFOLLOW_LINKS)) {
            if (Files.isSymbolicLink(finalPath) || !Files.isDirectory(finalPath, LinkOption.NOFOLLOW_LINKS)) {
                runCatching { Files.deleteIfExists(finalPath) }
            }
            restoreBackupToFinalOnFailure()
            return@withLock ModelDownloadState.Failed("Relocated destination ${entry.filename} is not a regular file.")
        }
        val relocatedSize = Files.size(finalPath)
        if (entry.expectedSizeBytes > 0L && relocatedSize != entry.expectedSizeBytes) {
            deleteRegularFileNoFollow(finalPath)
            restoreBackupToFinalOnFailure()
            return@withLock ModelDownloadState.Failed(
                "Relocated destination size ($relocatedSize B) != expectedSizeBytes (${entry.expectedSizeBytes} B)."
            )
        }
        val computedSha = computeFileSha256Hex(finalPath)
        if (!computedSha.equals(expected, ignoreCase = true)) {
            deleteRegularFileNoFollow(finalPath)
            restoreBackupToFinalOnFailure()
            return@withLock ModelDownloadState.Failed(
                "Post-relocation SHA-256 verification failed on destination ${entry.filename}; file rejected and prior model restored."
            )
        }
        finalFsyncer(finalPath)
        fsyncDirectoryBestEffort(parentPath)
        computedSha
    } catch (verifyErr: Throwable) {
        if (Files.isSymbolicLink(finalPath) || !Files.isDirectory(finalPath, LinkOption.NOFOLLOW_LINKS)) {
            runCatching { Files.deleteIfExists(finalPath) }
        }
        restoreBackupToFinalOnFailure()
        return@withLock ModelDownloadState.Failed(
            "Post-relocation verification/fsync failed (${verifyErr.javaClass.simpleName}: ${verifyErr.message}); prior model restored."
        )
    }

    if (hasRestorableBackup && !Files.isSymbolicLink(backupPath)) {
        Files.deleteIfExists(backupPath)
        fsyncDirectoryBestEffort(parentPath)
    }

    ModelDownloadState.Installed(relocatedSha256Hex, true)
}

private fun deleteRegularFileNoFollow(path: Path) {
    if (!Files.isSymbolicLink(path) && Files.isRegularFile(path, LinkOption.NOFOLLOW_LINKS)) {
        runCatching { Files.deleteIfExists(path) }
    }
}

private fun fsyncRegularFile(path: Path) {
    check(!Files.isSymbolicLink(path) && Files.isRegularFile(path, LinkOption.NOFOLLOW_LINKS)) {
        "Refusing to fsync non-regular or symlink path: ${path.fileName}"
    }
    FileChannel.open(path, StandardOpenOption.WRITE, LinkOption.NOFOLLOW_LINKS).use { ch ->
        ch.force(true)
    }
}

private fun fsyncDirectoryBestEffort(dirPath: Path) {
    if (Files.isSymbolicLink(dirPath)) return
    runCatching {
        FileChannel.open(dirPath, StandardOpenOption.READ).use { ch ->
            ch.force(true)
        }
    }
}

private val GGUF_MAGIC_ASCII = byteArrayOf(0x47, 0x47, 0x55, 0x46) // "GGUF"
private val SHA256_HEX_REGEX = Regex("^[0-9a-fA-F]{64}$")

/**
 * Verified receipt returned by [sideloadLocalGgufStream] (`P1-2`).
 * Air-gapped local stream ingestion performs strictly `0 B` network egress and works under Air-Gap Hard Lock.
 */
data class SideloadGgufReceipt(
    val installedFile: File,
    val fileName: String,
    val sizeBytes: Long,
    val sha256Hex: String,
    val sha256VerifiedAgainstExpected: Boolean,
    val matchedCatalogModelId: String? = null,
    val networkEgressBytes: Long = 0L
)

data class LocalSideloadedGgufSummary(
    val fileName: String,
    val sizeBytes: Long,
    val sha256Hex: String
)

private data class PendingModelPurgeTarget(
    val catalogModelId: String?,
    val displayName: String,
    val file: File,
    val sizeBytes: Long
)

internal fun hasGgufMagicBytes(header: ByteArray, availableLength: Int = header.size): Boolean =
    availableLength >= 4 &&
        header[0] == GGUF_MAGIC_ASCII[0] &&
        header[1] == GGUF_MAGIC_ASCII[1] &&
        header[2] == GGUF_MAGIC_ASCII[2] &&
        header[3] == GGUF_MAGIC_ASCII[3]

/**
 * Extracts a clean basename from Android SAF `OpenableColumns.DISPLAY_NAME` or `Uri.lastPathSegment`
 * (e.g. `"primary:Download/functiongemma-270m-it-UD-Q6_K_XL.gguf"` -> `"functiongemma-270m-it-UD-Q6_K_XL.gguf"`)
 * before invoking [sideloadLocalGgufStream], which strictly rejects any remaining traversal tokens.
 */
fun extractSafeGgufPickerFileName(
    rawDisplayName: String?,
    fallbackUriLastSegment: String? = null
): String {
    val primary = rawDisplayName?.trim()?.takeIf { it.isNotEmpty() }
        ?: fallbackUriLastSegment?.trim().orEmpty()
    if (primary.isEmpty()) return ""
    return primary
        .substringAfterLast('/')
        .substringAfterLast('\\')
        .substringAfterLast(':')
        .trim()
}

private fun validateStrictSingleGgufFileName(
    rawName: String,
    allowPartSuffix: Boolean = false
): String {
    val trimmed = rawName.trim()
    if (trimmed.isEmpty() || trimmed == "." || trimmed == "..") {
        throw SecurityException("Rejected empty or dot GGUF filename '$rawName'.")
    }
    if (trimmed.startsWith(".")) {
        throw SecurityException("Rejected hidden dotfile GGUF filename '$rawName'.")
    }
    if (trimmed.contains('/') ||
        trimmed.contains('\\') ||
        trimmed.contains(':') ||
        trimmed.contains('\u0000') ||
        trimmed.contains("..") ||
        trimmed.any { it.code < 0x20 }
    ) {
        throw SecurityException("Rejected path traversal or control characters in GGUF filename '$rawName'.")
    }
    val lower = trimmed.lowercase(Locale.US)
    val validExt = if (allowPartSuffix) {
        (lower.endsWith(".gguf") && trimmed.length > 5) ||
            (lower.endsWith(".gguf.part") && trimmed.length > 10)
    } else {
        lower.endsWith(".gguf") && trimmed.length > 5
    }
    if (!validExt) {
        throw SecurityException("Rejected non-GGUF filename '$rawName': must end with '.gguf'.")
    }
    val parsedFile = File(trimmed)
    if (parsedFile.name != trimmed || parsedFile.parent != null) {
        throw SecurityException("Rejected multi-segment filename '$rawName'.")
    }
    return trimmed
}

/**
 * Air-gapped local `.gguf` sideload stream installer (`P1-2`):
 * - Performs `0 B` network egress and works even while Air-Gap Hard Lock is active.
 * - Rejects path traversal, multi-segment names, dotfiles, non-`.gguf` names, and symbolic links on
 *   `targetModelsDir`, `.part`, `.bak`, or final destination.
 * - Verifies `"GGUF"` (`0x47 0x47 0x55 0x46`) magic header bytes before writing any bytes to disk.
 * - Streams to a confined atomic `.part` file inside [targetModelsDir] with `fsync` while computing SHA-256.
 * - Verifies [expectedSha256Hex] when supplied (deleting `.part` and throwing [SecurityException] on mismatch).
 * - Atomically promotes `.part` into place (preserving `.bak` rollback if replacing an existing `.gguf`) and
 *   re-verifies `"GGUF"` magic bytes + SHA-256 on the promoted file.
 */
fun sideloadLocalGgufStream(
    inputStream: InputStream,
    targetModelsDir: File,
    displayFileName: String,
    expectedSha256Hex: String? = null
): SideloadGgufReceipt {
    val cleanFileName = validateStrictSingleGgufFileName(displayFileName, allowPartSuffix = false)
    val expectedNormalized = expectedSha256Hex?.trim()?.takeIf { it.isNotEmpty() }?.also { candidate ->
        if (!SHA256_HEX_REGEX.matches(candidate)) {
            throw IllegalArgumentException(
                "expectedSha256Hex must be a 64-character hexadecimal SHA-256 digest."
            )
        }
    }

    val modelsDirPath = targetModelsDir.toPath()
    if (Files.isSymbolicLink(modelsDirPath)) {
        throw SecurityException("Refusing symbolic link targetModelsDir '${targetModelsDir.path}'.")
    }
    if (Files.exists(modelsDirPath, LinkOption.NOFOLLOW_LINKS) &&
        !Files.isDirectory(modelsDirPath, LinkOption.NOFOLLOW_LINKS)
    ) {
        throw SecurityException("targetModelsDir '${targetModelsDir.path}' is not a regular directory.")
    }
    if (!Files.exists(modelsDirPath, LinkOption.NOFOLLOW_LINKS)) {
        Files.createDirectories(modelsDirPath)
    }
    if (Files.isSymbolicLink(modelsDirPath) ||
        !Files.isDirectory(modelsDirPath, LinkOption.NOFOLLOW_LINKS)
    ) {
        throw SecurityException("Refusing non-directory or symbolic link targetModelsDir '${targetModelsDir.path}'.")
    }

    val realModelsDir = modelsDirPath.toRealPath()
    val uncanonicalChild = modelsDirPath.resolve(cleanFileName)
    val finalPath = realModelsDir.resolve(cleanFileName).normalize()
    if (finalPath.parent != realModelsDir) {
        throw SecurityException("Resolved destination '$finalPath' escaped targetModelsDir.")
    }
    if (Files.isSymbolicLink(uncanonicalChild) || Files.isSymbolicLink(finalPath)) {
        throw SecurityException("Refusing symbolic link at destination '$cleanFileName'.")
    }
    if (Files.exists(finalPath, LinkOption.NOFOLLOW_LINKS) &&
        !Files.isRegularFile(finalPath, LinkOption.NOFOLLOW_LINKS)
    ) {
        throw SecurityException("Destination '$cleanFileName' exists and is not a regular file.")
    }

    // Verify 4-byte "GGUF" magic header before creating any .part file on disk.
    val magicBuf = ByteArray(4)
    var magicRead = 0
    while (magicRead < 4) {
        val n = inputStream.read(magicBuf, magicRead, 4 - magicRead)
        if (n < 0) break
        magicRead += n
    }
    if (!hasGgufMagicBytes(magicBuf, magicRead)) {
        throw IllegalArgumentException(
            "Invalid GGUF header for '$cleanFileName': missing 'GGUF' magic bytes."
        )
    }

    val partPath = realModelsDir.resolve(".${cleanFileName}.sideload-${UUID.randomUUID()}.part").normalize()
    if (partPath.parent != realModelsDir ||
        Files.isSymbolicLink(partPath) ||
        Files.exists(partPath, LinkOption.NOFOLLOW_LINKS)
    ) {
        throw SecurityException("Refusing unsafe or colliding sideload .part path for '$cleanFileName'.")
    }

    val shaDigest = MessageDigest.getInstance("SHA-256")
    var totalWritten = 0L

    try {
        FileChannel.open(
            partPath,
            StandardOpenOption.CREATE_NEW,
            StandardOpenOption.WRITE,
            LinkOption.NOFOLLOW_LINKS
        ).use { channel ->
            fun writeFully(bytes: ByteArray, length: Int) {
                var offset = 0
                while (offset < length) {
                    offset += channel.write(ByteBuffer.wrap(bytes, offset, length - offset))
                }
            }

            shaDigest.update(magicBuf, 0, 4)
            writeFully(magicBuf, 4)
            totalWritten += 4L

            val chunk = ByteArray(128 * 1024)
            while (true) {
                val read = inputStream.read(chunk)
                if (read < 0) break
                if (read == 0) continue
                shaDigest.update(chunk, 0, read)
                writeFully(chunk, read)
                totalWritten += read.toLong()
            }
            channel.force(true)
        }
    } catch (err: Throwable) {
        deleteRegularFileNoFollow(partPath)
        throw err
    }

    val streamedShaHex = shaDigest.digest().joinToString("") { "%02x".format(it) }
    if (expectedNormalized != null && !streamedShaHex.equals(expectedNormalized, ignoreCase = true)) {
        deleteRegularFileNoFollow(partPath)
        throw SecurityException(
            "SHA-256 verification failed for '$cleanFileName': expected ${expectedNormalized.lowercase(Locale.US)}, got $streamedShaHex."
        )
    }

    return MODEL_INSTALL_PROMOTION_LOCK.withLock {
        try {
            if (Files.isSymbolicLink(modelsDirPath) ||
                Files.isSymbolicLink(uncanonicalChild) ||
                Files.isSymbolicLink(finalPath) ||
                Files.isSymbolicLink(partPath)
            ) {
                deleteRegularFileNoFollow(partPath)
                throw SecurityException("Refusing symbolic link detected during atomic promotion of '$cleanFileName'.")
            }
            if (!Files.isRegularFile(partPath, LinkOption.NOFOLLOW_LINKS)) {
                throw IOException("Sideloaded .part file missing before promotion for '$cleanFileName'.")
            }

            val backupPath = finalPath.resolveSibling("${finalPath.fileName}.bak")
            if (Files.isSymbolicLink(backupPath)) {
                deleteRegularFileNoFollow(partPath)
                throw SecurityException("Refusing symbolic link at backup path '${backupPath.fileName}'.")
            }

            val hadExisting = Files.exists(finalPath, LinkOption.NOFOLLOW_LINKS)
            if (hadExisting) {
                if (!Files.isRegularFile(finalPath, LinkOption.NOFOLLOW_LINKS)) {
                    deleteRegularFileNoFollow(partPath)
                    throw SecurityException("Destination '$cleanFileName' is not a regular file.")
                }
                if (Files.exists(backupPath, LinkOption.NOFOLLOW_LINKS)) {
                    Files.delete(backupPath)
                }
                Files.copy(
                    finalPath,
                    backupPath,
                    StandardCopyOption.REPLACE_EXISTING,
                    LinkOption.NOFOLLOW_LINKS
                )
                fsyncRegularFile(backupPath)
                fsyncDirectoryBestEffort(realModelsDir)
            }

            fun restoreBackupOnFailure() {
                if (hadExisting &&
                    !Files.isSymbolicLink(backupPath) &&
                    Files.isRegularFile(backupPath, LinkOption.NOFOLLOW_LINKS)
                ) {
                    runCatching {
                        val finalIsSymlink = Files.isSymbolicLink(finalPath)
                        val finalExists = finalIsSymlink || Files.exists(finalPath, LinkOption.NOFOLLOW_LINKS)
                        if (finalExists) {
                            check(finalIsSymlink || !Files.isDirectory(finalPath, LinkOption.NOFOLLOW_LINKS)) {
                                "Refusing rollback over directory at ${finalPath.fileName}"
                            }
                            if (!finalIsSymlink) {
                                check(!Files.isSameFile(finalPath, backupPath)) {
                                    "Refusing rollback from aliased backup path ${backupPath.fileName}"
                                }
                            }
                            Files.deleteIfExists(finalPath)
                        }
                        fsyncRegularFile(backupPath)
                        try {
                            Files.move(
                                backupPath,
                                finalPath,
                                StandardCopyOption.REPLACE_EXISTING,
                                StandardCopyOption.ATOMIC_MOVE
                            )
                        } catch (_: AtomicMoveNotSupportedException) {
                            Files.move(backupPath, finalPath, StandardCopyOption.REPLACE_EXISTING)
                        }
                        fsyncRegularFile(finalPath)
                        fsyncDirectoryBestEffort(realModelsDir)
                    }
                }
            }

            try {
                try {
                    Files.move(
                        partPath,
                        finalPath,
                        StandardCopyOption.REPLACE_EXISTING,
                        StandardCopyOption.ATOMIC_MOVE
                    )
                } catch (_: AtomicMoveNotSupportedException) {
                    Files.move(
                        partPath,
                        finalPath,
                        StandardCopyOption.REPLACE_EXISTING
                    )
                }
                fsyncRegularFile(finalPath)
                fsyncDirectoryBestEffort(realModelsDir)
            } catch (moveErr: Throwable) {
                deleteRegularFileNoFollow(partPath)
                restoreBackupOnFailure()
                throw moveErr
            }

            // Re-verify regular file, confinement, GGUF magic bytes, exact size, and SHA-256 post-rename (`P1 #8c`),
            // keeping `backupPath` intact until post-relocation size + SHA-256 verification 100% succeeds!
            val (relocatedSize, relocatedShaHex) = try {
                if (Files.isSymbolicLink(finalPath) ||
                    !Files.isRegularFile(finalPath, LinkOption.NOFOLLOW_LINKS) ||
                    finalPath.toRealPath(LinkOption.NOFOLLOW_LINKS).parent != realModelsDir
                ) {
                    throw SecurityException("Post-promotion confinement check failed for '$cleanFileName'.")
                }

                val postMoveMagic = ByteArray(4)
                val postMoveMagicLen = Files.newInputStream(finalPath, LinkOption.NOFOLLOW_LINKS).use { verifyIn ->
                    var off = 0
                    while (off < 4) {
                        val r = verifyIn.read(postMoveMagic, off, 4 - off)
                        if (r < 0) break
                        off += r
                    }
                    off
                }
                val sizeAfterMove = Files.size(finalPath)
                val shaAfterMove = computeFileSha256Hex(finalPath)
                val expectedFailure = !hasGgufMagicBytes(postMoveMagic, postMoveMagicLen) ||
                    sizeAfterMove != totalWritten ||
                    !shaAfterMove.equals(streamedShaHex, ignoreCase = true) ||
                    (expectedNormalized != null && !shaAfterMove.equals(expectedNormalized, ignoreCase = true))

                if (expectedFailure) {
                    throw SecurityException("Post-promotion GGUF/SHA-256 verification failed for '$cleanFileName'.")
                }
                sizeAfterMove to shaAfterMove
            } catch (verifyErr: Throwable) {
                if (Files.isSymbolicLink(finalPath) || !Files.isDirectory(finalPath, LinkOption.NOFOLLOW_LINKS)) {
                    runCatching { Files.deleteIfExists(finalPath) }
                }
                restoreBackupOnFailure()
                throw verifyErr
            }

            if (hadExisting && !Files.isSymbolicLink(backupPath)) {
                Files.deleteIfExists(backupPath)
                fsyncDirectoryBestEffort(realModelsDir)
            }

            val matchedCatalog = AllPinnedModelCatalog.firstOrNull {
                it.filename.equals(cleanFileName, ignoreCase = false)
            }
            val verifiedAgainstExpected = when {
                expectedNormalized != null -> relocatedShaHex.equals(expectedNormalized, ignoreCase = true)
                matchedCatalog != null && matchedCatalog.expectedSha256.isNotBlank() ->
                    isExpectedSha256Matched(matchedCatalog.expectedSha256, relocatedShaHex)
                else -> false
            }

            SideloadGgufReceipt(
                installedFile = File(targetModelsDir, cleanFileName),
                fileName = cleanFileName,
                sizeBytes = relocatedSize,
                sha256Hex = relocatedShaHex,
                sha256VerifiedAgainstExpected = verifiedAgainstExpected,
                matchedCatalogModelId = matchedCatalog?.id,
                networkEgressBytes = 0L
            )
        } catch (err: Throwable) {
            deleteRegularFileNoFollow(partPath)
            throw err
        }
    }
}

/**
 * Safely deletes an installed `.gguf` model file (and any regular non-symlink `.part` / `.bak`
 * staging siblings) strictly confined within [targetModelsDir] (`P1-2`).
 *
 * Rejects symbolic links, path traversal (`..`), directories, non-`.gguf` files, and any path
 * outside [targetModelsDir] with [SecurityException]. Returns total reclaimed bytes (`>= 0L`).
 */
fun purgeInstalledModelFile(
    modelFile: File,
    targetModelsDir: File
): Long = MODEL_INSTALL_PROMOTION_LOCK.withLock {
    val modelsDirPath = targetModelsDir.toPath()
    if (Files.isSymbolicLink(modelsDirPath)) {
        throw SecurityException("Refusing symbolic link targetModelsDir '${targetModelsDir.path}'.")
    }
    if (modelFile.path.isBlank()) {
        throw SecurityException("Refusing blank modelFile path.")
    }

    val modelPath = modelFile.toPath()
    if (modelPath.any { seg -> seg.toString() == ".." }) {
        throw SecurityException("Rejected path traversal in modelFile '${modelFile.path}'.")
    }
    if (Files.isSymbolicLink(modelPath)) {
        throw SecurityException("Refusing to purge symbolic link '${modelFile.path}'.")
    }

    val cleanFileName = validateStrictSingleGgufFileName(modelFile.name, allowPartSuffix = true)
    val parentFile = modelFile.parentFile ?: modelFile.absoluteFile.parentFile
        ?: throw SecurityException("Missing parent directory for '${modelFile.path}'.")
    val parentPath = parentFile.toPath()
    if (Files.isSymbolicLink(parentPath)) {
        throw SecurityException("Refusing symbolic link parent directory '$parentPath'.")
    }

    if (!Files.exists(modelsDirPath, LinkOption.NOFOLLOW_LINKS)) {
        val absModelsDir = modelsDirPath.toAbsolutePath().normalize()
        val absParent = parentPath.toAbsolutePath().normalize()
        if (absParent != absModelsDir) {
            throw SecurityException(
                "Refusing to purge '${modelFile.path}': outside targetModelsDir '${targetModelsDir.path}'."
            )
        }
        return@withLock 0L
    }

    if (!Files.isDirectory(modelsDirPath, LinkOption.NOFOLLOW_LINKS)) {
        throw SecurityException("targetModelsDir '${targetModelsDir.path}' is not a regular directory.")
    }
    if (!Files.exists(parentPath, LinkOption.NOFOLLOW_LINKS) ||
        !Files.isDirectory(parentPath, LinkOption.NOFOLLOW_LINKS)
    ) {
        throw SecurityException(
            "Refusing to purge '${modelFile.path}': parent directory does not match targetModelsDir."
        )
    }

    val realModelsDir = modelsDirPath.toRealPath()
    val realParentDir = parentPath.toRealPath()
    if (realParentDir != realModelsDir) {
        throw SecurityException(
            "Refusing to purge '${modelFile.path}': confined strictly within '${targetModelsDir.path}'."
        )
    }

    val uncanonicalChild = modelsDirPath.resolve(cleanFileName)
    val canonicalTarget = realModelsDir.resolve(cleanFileName).normalize()
    if (canonicalTarget.parent != realModelsDir) {
        throw SecurityException("Resolved purge target '$canonicalTarget' escaped targetModelsDir.")
    }
    if (Files.isSymbolicLink(uncanonicalChild) || Files.isSymbolicLink(canonicalTarget)) {
        throw SecurityException("Refusing to purge symbolic link '$cleanFileName'.")
    }

    var reclaimedBytes = 0L
    if (Files.exists(canonicalTarget, LinkOption.NOFOLLOW_LINKS)) {
        if (!Files.isRegularFile(canonicalTarget, LinkOption.NOFOLLOW_LINKS)) {
            throw SecurityException("Refusing to purge non-regular file '$cleanFileName'.")
        }
        if (canonicalTarget.toRealPath(LinkOption.NOFOLLOW_LINKS).parent != realModelsDir) {
            throw SecurityException("Real path of '$cleanFileName' escaped targetModelsDir.")
        }
        val sizeBytes = Files.size(canonicalTarget).coerceAtLeast(0L)
        Files.delete(canonicalTarget)
        reclaimedBytes += sizeBytes
    }

    if (cleanFileName.lowercase(Locale.US).endsWith(".gguf")) {
        for (suffix in listOf(".part", ".part.meta.json", ".bak")) {
            val sibling = realModelsDir.resolve("$cleanFileName$suffix").normalize()
            if (sibling.parent == realModelsDir &&
                !Files.isSymbolicLink(sibling) &&
                Files.isRegularFile(sibling, LinkOption.NOFOLLOW_LINKS)
            ) {
                val sibBytes = Files.size(sibling).coerceAtLeast(0L)
                if (Files.deleteIfExists(sibling)) {
                    reclaimedBytes += sibBytes
                }
            }
        }
    }

    if (reclaimedBytes > 0L) {
        fsyncDirectoryBestEffort(realModelsDir)
    }
    reclaimedBytes
}

/**
 * Android Model Manager combining:
 * - Endpoint & Hardware Pill (`models_endpoint_pill`), 4 Zero-Key Boot Recipe Cards (`models_recipe_*`),
 *   and `Pair Desktop LAN Node` sheet (`models_lan_pair_input`, `models_lan_pair_submit`) supporting
 *   both StrongBox/TEE `DeviceMeshHubClient` (`POST /api/mesh/pair`) and `meshParsePairingUri`,
 * - Live Rust `sw_mobile_evaluate_model_compatibility_json` 10-model compatibility evaluations (`MedGemma 2 E4B` + extended catalog),
 * - Unified `AirGapNetworkController` + `AirGapTransferPolicyController` (`P0 #2`) so engaging `airGapHardLock`
 *   immediately cancels active transfers and awaits quiescence!
 */
@OptIn(ExperimentalLayoutApi::class, ExperimentalMaterial3Api::class)
@Composable
fun ModelManagerScreen(
    modelsDir: File,
    airGapHardLock: Boolean,
    modelsReport: LoadedModelsReport? = null,
    inferenceMode: InferenceMode = if (modelsReport?.isVerifiedNeuralLiveReady == true) {
        InferenceMode.NEURAL_LIVE
    } else {
        InferenceMode.OFFLINE_DETERMINISTIC
    },
    onModelsChanged: () -> Unit = {},
    modifier: Modifier = Modifier,
    compatibilityReport: ModelCompatibilityReport? = null,
    onEvaluateCompatibility: (() -> Unit)? = null,
    pairedEndpoint: String? = null,
    onPairDesktopUri: ((String) -> Result<String>)? = null,
    onPairDesktopUriSuspend: (suspend (String) -> Result<String>)? = null,
    networkController: AirGapNetworkController = AirGapNetworkController.shared,
    transferPolicyController: AirGapTransferPolicyController = AirGapTransferPolicyController.global,
    onApprovePublicDownloadConsent: (() -> Unit)? = null
) {
    val context = LocalContext.current
    val view = LocalView.current
    val scope = rememberCoroutineScope()
    val states = remember { mutableStateMapOf<String, ModelDownloadState>() }
    val activeDownloadJobs = remember { mutableStateMapOf<String, Job>() }
    val userPausedModelIds = remember { mutableStateMapOf<String, Boolean>() }
    var selectedRecipeId by rememberSaveable { mutableStateOf("balanced-builder") }
    var pendingDownloadPreflight by remember { mutableStateOf<ModelDownloadPreflightSpec?>(null) }
    var showLanPairingSheet by remember { mutableStateOf(false) }
    var pairingUriInput by remember { mutableStateOf("") }
    var pairingStatusMessage by remember { mutableStateOf<String?>(null) }
    var isPairingInFlight by remember { mutableStateOf(false) }
    var localPairedEndpoint by remember(pairedEndpoint) { mutableStateOf(pairedEndpoint) }
    var recipeHintMessage by remember { mutableStateOf<String?>(null) }
    var customSideloadedModels by remember { mutableStateOf<List<LocalSideloadedGgufSummary>>(emptyList()) }
    var sideloadExpectedShaInput by remember { mutableStateOf("") }
    var isSideloadingInFlight by remember { mutableStateOf(false) }
    var sideloadOrPurgeStatus by remember { mutableStateOf<String?>(null) }
    var sideloadOrPurgeIsError by remember { mutableStateOf(false) }
    var pendingPurgeTarget by remember { mutableStateOf<PendingModelPurgeTarget?>(null) }
    var localScanGeneration by remember { mutableStateOf(0) }

    // P0 #2 & Pass-2 P0 #4: When Air-Gap Hard Lock engages, abort active transfers & await quiescence.
    // NEVER auto-unlock public WAN downloads merely because `!airGapHardLock` (e.g. when LAN pairing is enabled)!
    LaunchedEffect(airGapHardLock) {
        if (airGapHardLock) {
            pendingDownloadPreflight = null
            withContext(Dispatchers.IO) {
                networkController.engageHardLock()
                val receipt = transferPolicyController.engageHardLockAndAwaitQuiescence()
                if (receipt.cancelledCount > 0) {
                    withContext(Dispatchers.Main) {
                        recipeHintMessage =
                            "Air-Gap Hard Lock engaged: aborted ${receipt.cancelledCount} active transfer(s) (remaining=${receipt.activeRemaining})."
                    }
                }
            }
        }
    }

    // Pass-2 P1: Probe MemoryInfo & StatFs off the Main thread (`Dispatchers.IO`) so UI composition never blocks on disk/OS I/O.
    var totalRamBytesMeasured by remember { mutableStateOf(compatibilityReport?.deviceMetrics?.totalRamMb?.times(1024L * 1024L) ?: 0L) }
    var availRamBytesMeasured by remember { mutableStateOf(compatibilityReport?.deviceMetrics?.availableRamMb?.times(1024L * 1024L) ?: 0L) }
    var liveFreeStorageMb by remember(compatibilityReport) { mutableStateOf<Long?>(compatibilityReport?.deviceMetrics?.freeStorageMb) }

    LaunchedEffect(modelsDir, compatibilityReport) {
        val (totBytes, avBytes, freeMb) = withContext(Dispatchers.IO) {
            val info = ActivityManager.MemoryInfo()
            runCatching {
                val am = context.getSystemService(Context.ACTIVITY_SERVICE) as? ActivityManager
                am?.getMemoryInfo(info)
            }
            val freeStorage = compatibilityReport?.deviceMetrics?.freeStorageMb
                ?: AndroidPeripheralBridge.probeModelsDirFreeStorageMb(modelsDir)
            Triple(info.totalMem, info.availMem, freeStorage)
        }
        if (totBytes > 0L) totalRamBytesMeasured = totBytes
        if (avBytes > 0L) availRamBytesMeasured = avBytes
        liveFreeStorageMb = freeMb
    }

    val totalRamGiB = totalRamBytesMeasured.toDouble() / (1024.0 * 1024.0 * 1024.0)
    val availRamGiB = availRamBytesMeasured.toDouble() / (1024.0 * 1024.0 * 1024.0)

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

    LaunchedEffect(modelsDir, localScanGeneration) {
        val (scannedCatalog, scannedCustom) = withContext(Dispatchers.IO) {
            val modelsDirPath = modelsDir.toPath()
            val catalogFilenames = AllPinnedModelCatalog.map { it.filename }.toSet()
            val catalogStates = AllPinnedModelCatalog.filter { it.downloadUrl.isNotBlank() }.associate { entry ->
                val target = File(modelsDir, entry.filename)
                val targetPath = target.toPath()
                if (!Files.isSymbolicLink(modelsDirPath) && !Files.isSymbolicLink(targetPath)) {
                    runCatching {
                        recoverInterruptedModelInstallIfNeeded(
                            dest = targetPath,
                            expectedMinBytes = 1L,
                            expectedSha256 = entry.expectedSha256
                        )
                    }
                }
                val nextState = when {
                    Files.isSymbolicLink(modelsDirPath) || Files.isSymbolicLink(targetPath) ->
                        ModelDownloadState.Failed("Refusing symbolic link at ${entry.filename}")
                    Files.isRegularFile(targetPath, LinkOption.NOFOLLOW_LINKS) -> {
                        val hex = computeFileSha256Hex(targetPath)
                        val matched = isExpectedSha256Matched(entry.expectedSha256, hex)
                        ModelDownloadState.Installed(hex, matched)
                    }
                    else -> PartDownloadMetaStore.inspectResumablePausedState(modelsDir, entry)
                        ?: ModelDownloadState.NotInstalled
                }
                entry.id to nextState
            }

            val customEntries = mutableListOf<LocalSideloadedGgufSummary>()
            if (!Files.isSymbolicLink(modelsDirPath) &&
                Files.isDirectory(modelsDirPath, LinkOption.NOFOLLOW_LINKS)
            ) {
                runCatching {
                    Files.newDirectoryStream(modelsDirPath).use { dirStream ->
                        for (candidate in dirStream) {
                            val name = candidate.fileName?.toString().orEmpty()
                            if (name.startsWith(".") ||
                                !name.lowercase(Locale.US).endsWith(".gguf") ||
                                name in catalogFilenames ||
                                Files.isSymbolicLink(candidate) ||
                                !Files.isRegularFile(candidate, LinkOption.NOFOLLOW_LINKS)
                            ) {
                                continue
                            }
                            val size = runCatching { Files.size(candidate) }.getOrDefault(0L)
                            if (size < 4L || !hasGgufMagicHeader(candidate)) {
                                continue
                            }
                            val sha = runCatching { computeFileSha256Hex(candidate) }.getOrDefault("")
                            if (sha.length != 64 || !sha.all { it in '0'..'9' || it in 'a'..'f' || it in 'A'..'F' }) {
                                continue
                            }
                            customEntries.add(
                                LocalSideloadedGgufSummary(
                                    fileName = name,
                                    sizeBytes = size,
                                    sha256Hex = sha.lowercase(Locale.US)
                                )
                            )
                        }
                    }
                }
            }
            catalogStates to customEntries.sortedBy { it.fileName.lowercase(Locale.US) }
        }
        states.clear()
        states.putAll(scannedCatalog)
        customSideloadedModels = scannedCustom
    }

    val sideloadDocumentLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.OpenDocument()
    ) { pickedUri: Uri? ->
        if (pickedUri == null) return@rememberLauncherForActivityResult
        val expectedShaSnapshot = sideloadExpectedShaInput.trim().takeIf { it.isNotEmpty() }
        isSideloadingInFlight = true
        sideloadOrPurgeIsError = false
        sideloadOrPurgeStatus = "Verifying GGUF magic bytes & streaming local SHA-256 (0 B egress)…"
        scope.launch {
            val result = withContext(Dispatchers.IO) {
                MODEL_INSTALL_WRITER_MUTEX.withLock {
                    runCatching {
                        val queriedDisplayName = runCatching {
                            context.contentResolver.query(
                                pickedUri,
                                arrayOf(OpenableColumns.DISPLAY_NAME),
                                null,
                                null,
                                null
                            )?.use { cursor ->
                                val idx = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                                if (idx >= 0 && cursor.moveToFirst()) cursor.getString(idx) else null
                            }
                        }.getOrNull()
                        val safeFileName = extractSafeGgufPickerFileName(
                            rawDisplayName = queriedDisplayName,
                            fallbackUriLastSegment = pickedUri.lastPathSegment
                        )
                        val openedStream = context.contentResolver.openInputStream(pickedUri)
                            ?: throw IOException("Unable to open selected document stream.")
                        openedStream.use { stream ->
                            sideloadLocalGgufStream(
                                inputStream = stream,
                                targetModelsDir = modelsDir,
                                displayFileName = safeFileName,
                                expectedSha256Hex = expectedShaSnapshot
                            )
                        }
                    }
                }
            }
            isSideloadingInFlight = false
            result.onSuccess { receipt ->
                SelfwareHaptics.milestoneVerified(view)
                sideloadOrPurgeIsError = false
                sideloadOrPurgeStatus =
                    "Sideloaded ${receipt.fileName} (${formatBytes(receipt.sizeBytes)} · sha256 ${receipt.sha256Hex.take(16)}… · 0 B egress)"
                localScanGeneration += 1
                onModelsChanged()
            }.onFailure { err ->
                SelfwareHaptics.milestoneGuardrail(view)
                sideloadOrPurgeIsError = true
                sideloadOrPurgeStatus = "Blocked sideload: ${err.message ?: err.javaClass.simpleName}"
            }
        }
    }

    val compatById = remember(compatibilityReport) {
        compatibilityReport?.models?.associateBy { it.modelId }.orEmpty()
    }
    val effectivePairedEndpoint = sanitizePairedDesktopEndpointOrNull(pairedEndpoint ?: localPairedEndpoint)

    fun launchControlledModelDownload(entry: AndroidModelCatalogEntry, explicitUserApproved: Boolean = true) {
        if (airGapHardLock) {
            states[entry.id] = ModelDownloadState.Failed("Blocked by Air-Gap Hard Lock (0 B egress).")
            return
        }
        if (explicitUserApproved && AirGapNetworkController.isAllowedModelDownloadUrl(entry.downloadUrl)) {
            onApprovePublicDownloadConsent?.invoke()
            transferPolicyController.unlockDownloadWindow()
            networkController.unlockVerifiedDownloadWindow()
        }
        userPausedModelIds.remove(entry.id)
        activeDownloadJobs[entry.id]?.cancel()
        val job = scope.launch {
            try {
                downloadResumableSha256(
                    entry = entry,
                    modelsDir = modelsDir,
                    networkController = networkController,
                    transferPolicyController = transferPolicyController,
                    isPausedByUser = { userPausedModelIds[entry.id] == true }
                ) { next ->
                    states[entry.id] = next
                    if (next is ModelDownloadState.Installed && next.verified) {
                        SelfwareHaptics.milestoneVerified(view)
                        onModelsChanged()
                    }
                }
            } finally {
                activeDownloadJobs.remove(entry.id)
            }
        }
        activeDownloadJobs[entry.id] = job
    }

    fun requestDownloadPreflight(title: String, entries: List<AndroidModelCatalogEntry>) {
        if (entries.isEmpty()) return
        scope.launch {
            val spec = withContext(Dispatchers.IO) {
                val netLabel = measureLiveNetworkTransportLabel(context)
                val freeMb = liveFreeStorageMb ?: AndroidPeripheralBridge.probeModelsDirFreeStorageMb(modelsDir)
                ModelDownloadPreflightSpec.build(
                    title = title,
                    entries = entries,
                    modelsDir = modelsDir,
                    freeStorageMb = freeMb,
                    networkTransportLabel = netLabel
                )
            }
            pendingDownloadPreflight = spec
        }
    }

    fun pauseActiveModelDownload(entry: AndroidModelCatalogEntry) {
        userPausedModelIds[entry.id] = true
        activeDownloadJobs[entry.id]?.cancel(CancellationException("Paused by user"))
        scope.launch(Dispatchers.IO) {
            val partBytes = PartDownloadMetaStore.partFileFor(modelsDir, entry)
                .takeIf { it.isFile }?.length() ?: 0L
            PartDownloadMetaStore.writeMetadata(modelsDir, entry, downloadedBytes = partBytes, paused = true)
            val total = (entry.expectedSizeBytes.takeIf { it > 0L } ?: entry.approxSizeBytes).coerceAtLeast(1L)
            withContext(Dispatchers.Main) {
                states[entry.id] = ModelDownloadState.Paused(downloadedBytes = partBytes, totalBytes = total)
            }
        }
    }

    fun cancelAndCleanModelDownload(entry: AndroidModelCatalogEntry) {
        userPausedModelIds.remove(entry.id)
        activeDownloadJobs.remove(entry.id)?.cancel(CancellationException("Cancelled by user"))
        scope.launch(Dispatchers.IO) {
            PartDownloadMetaStore.cancelAndDeletePart(modelsDir, entry)
            withContext(Dispatchers.Main) {
                states[entry.id] = ModelDownloadState.NotInstalled
            }
        }
    }

    val opaqueModelsCanvas = SelfwareColors.Canvas.copy(alpha = 1f)
    Surface(
        color = opaqueModelsCanvas,
        contentColor = SelfwareColors.TextPrimary,
        modifier = modifier
            .fillMaxSize()
            .background(opaqueModelsCanvas)
    ) {
    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(opaqueModelsCanvas)
            .verticalScroll(rememberScrollState())
            .navigationBarsPadding()
            .imePadding()
            .padding(SelfwareMetrics.ScreenPadding),
        verticalArrangement = Arrangement.spacedBy(SelfwareMetrics.SectionSpacing)
    ) {
        // 1. Pass C Endpoint & Hardware Telemetry Pill
        Card(
            colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
            border = BorderStroke(1.dp, SelfwareColors.Hairline),
            shape = RoundedCornerShape(SelfwareMetrics.CardRadius),
            modifier = Modifier
                .fillMaxWidth()
                .testTag("models_endpoint_pill")
        ) {
            Column(
                modifier = Modifier.padding(SelfwareMetrics.CardPadding),
                verticalArrangement = Arrangement.spacedBy(SelfwareMetrics.ElementSpacing)
            ) {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = "ENDPOINT & HARDWARE",
                        style = SelfwareTypography.SectionLabel,
                        color = SelfwareColors.TextMuted,
                        modifier = Modifier.align(Alignment.CenterVertically)
                    )
                    HonestStatusBadge(
                        label = when {
                            !airGapHardLock && effectivePairedEndpoint != null -> "LAN PAIRED"
                            airGapHardLock -> "AIR-GAP LOCAL"
                            else -> "LOCAL READY"
                        },
                        level = when {
                            !airGapHardLock && effectivePairedEndpoint != null -> HonestStatusLevel.VERIFIED
                            airGapHardLock -> HonestStatusLevel.INFO
                            else -> HonestStatusLevel.PARTIAL
                        },
                        modifier = Modifier.align(Alignment.CenterVertically)
                    )
                    HonestStatusBadge(tierLabel, tierLevel, modifier = Modifier.align(Alignment.CenterVertically))
                }

                val runtimeMode = if (inferenceMode == InferenceMode.NEURAL_LIVE &&
                    modelsReport?.routerVerified != false
                ) {
                    InferenceMode.NEURAL_LIVE
                } else if (modelsReport?.isVerifiedNeuralLiveReady == true) {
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
                        level = if (runtimeMode == InferenceMode.NEURAL_LIVE) HonestStatusLevel.VERIFIED else HonestStatusLevel.PARTIAL,
                        modifier = Modifier.align(Alignment.CenterVertically)
                    )
                    Text(
                        text = String.format(Locale.US, "Total RAM: %.2f GiB · Available: %.2f GiB", totalRamGiB, availRamGiB),
                        style = SelfwareTypography.MonoBadge,
                        color = SelfwareColors.TextPrimary,
                        modifier = Modifier.align(Alignment.CenterVertically)
                    )
                }

                if (modelsReport != null) {
                    Text(
                        text = "Residency · ${modelsReport.residency} · KV ${modelsReport.kvPrecision?.name ?: "UNMEASURED"}",
                        style = SelfwareTypography.MonoCode,
                        color = SelfwareColors.TextMuted
                    )
                }
                if (!airGapHardLock && effectivePairedEndpoint != null) {
                    Text(
                        text = "Desktop LAN · $effectivePairedEndpoint",
                        style = SelfwareTypography.MonoCode,
                        color = SelfwareColors.StateRunning
                    )
                }
                Text(tierNotes, style = MaterialTheme.typography.bodySmall, color = SelfwareColors.TextSecondary)
                OutlinedButton(
                    onClick = {
                        SelfwareHaptics.tap(view)
                        onModelsChanged()
                    },
                    modifier = Modifier
                        .fillMaxWidth()
                        .m3TouchTarget()
                ) {
                    Text("Scan & Load Local GGUF Weights", style = MaterialTheme.typography.labelLarge)
                }
            }
        }

        // 2. Pass C Zero-Key Boot Recipe Cards (`selfware boot --cards` style)
        Text(
            text = "ZERO-KEY RECIPES (BOOT --CARDS)",
            style = SelfwareTypography.SectionLabel,
            color = SelfwareColors.TextMuted
        )

        DefaultBootRecipes.forEach { recipe ->
            val isSelected = selectedRecipeId == recipe.id
            val fits = recipe.isLanOffload || (totalRamGiB > 0.0 && totalRamGiB >= (recipe.minRamGiB - 0.8))
            Card(
                colors = CardDefaults.cardColors(
                    containerColor = if (isSelected) SelfwareColors.PanelAlt else SelfwareColors.Panel
                ),
                border = BorderStroke(
                    width = if (isSelected) 1.5.dp else 1.dp,
                    color = if (isSelected) SelfwareColors.PhiAmber else SelfwareColors.Hairline
                ),
                shape = RoundedCornerShape(SelfwareMetrics.CardRadius),
                modifier = Modifier
                    .fillMaxWidth()
                    .m3TouchTarget()
                    .clip(RoundedCornerShape(SelfwareMetrics.CardRadius))
                    .clickable {
                        SelfwareHaptics.selection(view)
                        selectedRecipeId = recipe.id
                        recipeHintMessage = null
                        val effectiveLocked = airGapHardLock || transferPolicyController.isHardLocked || networkController.isHardLocked
                        if (recipe.isLanOffload) {
                            if (effectiveLocked) {
                                SelfwareHaptics.milestoneGuardrail(view)
                                recipeHintMessage =
                                    "Air-Gap Hard Lock active — unlock in Privacy Ledger before pairing a Desktop LAN node."
                            } else {
                                showLanPairingSheet = true
                            }
                        } else if (effectiveLocked) {
                            SelfwareHaptics.milestoneGuardrail(view)
                            recipeHintMessage =
                                "Selected ${recipe.title}. Air-Gap Hard Lock blocks network download — unlock in Privacy or sideload GGUF."
                        } else {
                            // Pass-2 P1: Separate recipe selection from download execution via explicit Preflight Card!
                            val candidates = recipe.modelIds.mapNotNull { modelId ->
                                val catalogEntry = DefaultAndroidModelCohort.firstOrNull { it.id == modelId }
                                val current = states[modelId] ?: ModelDownloadState.NotInstalled
                                val compat = compatById[modelId]
                                if (catalogEntry != null &&
                                    (current is ModelDownloadState.NotInstalled || current is ModelDownloadState.Paused) &&
                                    compat?.status != ModelCompatibilityStatus.INCOMPATIBLE
                                ) {
                                    catalogEntry
                                } else {
                                    null
                                }
                            }
                            if (candidates.isEmpty()) {
                                recipeHintMessage = "Selected ${recipe.title} (all compatible weights already installed)."
                            } else {
                                recipeHintMessage = "Selected ${recipe.title} — review preflight size & storage below to start download."
                                requestDownloadPreflight(recipe.title, candidates)
                            }
                        }
                    }
                    .testTag("models_recipe_${recipe.id}")
            ) {
                Column(
                    modifier = Modifier.padding(SelfwareMetrics.CardPadding),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    FlowRow(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalArrangement = Arrangement.spacedBy(4.dp)
                    ) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp)
                        ) {
                            Text(
                                text = recipe.title,
                                style = MaterialTheme.typography.titleMedium,
                                color = SelfwareColors.TextPrimary
                            )
                            if (isSelected) {
                                Box(
                                    modifier = Modifier
                                        .size(8.dp)
                                        .clip(CircleShape)
                                        .background(SelfwareColors.PhiAmber)
                                )
                            }
                        }
                        HonestStatusBadge(
                            label = when {
                                recipe.isLanOffload && !airGapHardLock && effectivePairedEndpoint != null -> "PAIRED"
                                recipe.isLanOffload -> "PAIR"
                                fits -> "FIT"
                                else -> "TIGHT"
                            },
                            level = when {
                                recipe.isLanOffload && !airGapHardLock && effectivePairedEndpoint != null -> HonestStatusLevel.VERIFIED
                                recipe.isLanOffload -> HonestStatusLevel.INFO
                                fits -> HonestStatusLevel.VERIFIED
                                else -> HonestStatusLevel.PARTIAL
                            }
                        )
                    }
                    Text(
                        text = recipe.subtitle,
                        style = MaterialTheme.typography.bodySmall,
                        color = SelfwareColors.TextSecondary
                    )
                    Text(
                        text = recipe.footprint,
                        style = SelfwareTypography.MonoCode,
                        color = SelfwareColors.TextMuted
                    )
                }
            }
        }

        if (recipeHintMessage != null) {
            Text(
                text = recipeHintMessage.orEmpty(),
                style = SelfwareTypography.MonoCode,
                color = HonestStatusLevel.PARTIAL.textColor()
            )
        }

        // 3. Default Cohort GGUF Cards
        Text(
            text = "VERIFIED GGUF COHORT",
            style = SelfwareTypography.SectionLabel,
            color = SelfwareColors.TextMuted
        )

        DefaultAndroidModelCohort.forEach { entry ->
            val state = states[entry.id] ?: ModelDownloadState.NotInstalled
            val compat = compatById[entry.id]
            val effectiveLocked = airGapHardLock
            val downloadBlocked = effectiveLocked || compat?.status == ModelCompatibilityStatus.INCOMPATIBLE
            val (badgeLabel, badgeLevel) = when (compat?.status) {
                ModelCompatibilityStatus.COMPATIBLE -> "COMPATIBLE" to HonestStatusLevel.VERIFIED
                ModelCompatibilityStatus.TIGHT -> "TIGHT" to HonestStatusLevel.PARTIAL
                ModelCompatibilityStatus.INCOMPATIBLE -> "INCOMPATIBLE" to HonestStatusLevel.BLOCKED
                null -> "PROBING RAM…" to HonestStatusLevel.PARTIAL
            }
            Card(
                colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
                border = BorderStroke(1.dp, SelfwareColors.Hairline),
                shape = RoundedCornerShape(SelfwareMetrics.CardRadius),
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("model_compat_card_${entry.id}")
            ) {
                Column(
                    modifier = Modifier.padding(SelfwareMetrics.CardPadding),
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
                        style = SelfwareTypography.MonoCode,
                        color = SelfwareColors.TextMuted
                    )

                    if (compat != null) {
                        ModelCompatibilityDetailStrip(compat)
                    }

                    ModelDownloadActionArea(
                        entry = entry,
                        state = state,
                        effectiveLocked = effectiveLocked,
                        compat = compat,
                        downloadBlocked = downloadBlocked,
                        modelsDir = modelsDir,
                        onLaunchDownload = { requestDownloadPreflight(entry.displayName, listOf(entry)) },
                        onResumePausedDownload = { launchControlledModelDownload(entry, explicitUserApproved = true) },
                        onPauseDownload = { pauseActiveModelDownload(entry) },
                        onCancelDownload = { cancelAndCleanModelDownload(entry) },
                        onBlockedFailure = { reason ->
                            SelfwareHaptics.milestoneGuardrail(view)
                            states[entry.id] = ModelDownloadState.Failed(reason)
                        },
                        onRequestPurge = {
                            val targetFile = File(modelsDir, entry.filename)
                            val measuredBytes = runCatching {
                                if (!Files.isSymbolicLink(targetFile.toPath()) &&
                                    Files.isRegularFile(targetFile.toPath(), LinkOption.NOFOLLOW_LINKS)
                                ) {
                                    Files.size(targetFile.toPath())
                                } else {
                                    entry.approxSizeBytes
                                }
                            }.getOrDefault(entry.approxSizeBytes)
                            pendingPurgeTarget = PendingModelPurgeTarget(
                                catalogModelId = entry.id,
                                displayName = entry.displayName,
                                file = targetFile,
                                sizeBytes = measuredBytes
                            )
                        }
                    )
                }
            }
        }

        // 3B. Air-Gapped Local .gguf Sideload Picker & Custom Local Model Purge (`P1-2`, 0 B Egress)
        Card(
            colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
            border = BorderStroke(1.dp, SelfwareColors.Hairline),
            shape = RoundedCornerShape(SelfwareMetrics.CardRadius),
            modifier = Modifier
                .fillMaxWidth()
                .testTag("models_sideload_card")
        ) {
            Column(
                modifier = Modifier.padding(SelfwareMetrics.CardPadding),
                verticalArrangement = Arrangement.spacedBy(SelfwareMetrics.ElementSpacing)
            ) {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = "AIR-GAPPED LOCAL .GGUF SIDELOAD",
                        style = SelfwareTypography.SectionLabel,
                        color = SelfwareColors.TextMuted,
                        modifier = Modifier.align(Alignment.CenterVertically)
                    )
                    HonestStatusBadge(
                        label = "0 B EGRESS · AIR-GAP READY",
                        level = HonestStatusLevel.VERIFIED,
                        modifier = Modifier.align(Alignment.CenterVertically)
                    )
                }
                Text(
                    text = "Import local .gguf weights from on-device storage or USB-C drive. Verifies 'GGUF' magic bytes, streams SHA-256 to an atomic .part file, and rejects symlinks/traversal with 0 B network egress.",
                    style = MaterialTheme.typography.bodySmall,
                    color = SelfwareColors.TextSecondary
                )
                OutlinedTextField(
                    value = sideloadExpectedShaInput,
                    onValueChange = { sideloadExpectedShaInput = it },
                    placeholder = {
                        Text(
                            "Optional expected SHA-256 (64-hex)",
                            style = SelfwareTypography.MonoCode,
                            color = SelfwareColors.TextMuted
                        )
                    },
                    textStyle = SelfwareTypography.MonoCode.copy(color = SelfwareColors.TextPrimary),
                    singleLine = true,
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("models_sideload_expected_sha256_input")
                )
                Button(
                    onClick = {
                        SelfwareHaptics.tap(view)
                        sideloadDocumentLauncher.launch(arrayOf("application/octet-stream", "*/*"))
                    },
                    enabled = !isSideloadingInFlight,
                    colors = ButtonDefaults.buttonColors(
                        containerColor = SelfwareColors.PhiAmber,
                        contentColor = contrastContentColor(SelfwareColors.PhiAmber)
                    ),
                    modifier = Modifier
                        .fillMaxWidth()
                        .m3TouchTarget()
                        .testTag("models_sideload_gguf_button")
                ) {
                    Text(
                        text = if (isSideloadingInFlight) "Verifying & Sideloading .gguf…" else "Sideload Local .gguf",
                        style = MaterialTheme.typography.labelLarge
                    )
                }

                sideloadOrPurgeStatus?.let { statusText ->
                    Text(
                        text = statusText,
                        style = SelfwareTypography.MonoCode,
                        color = if (sideloadOrPurgeIsError) {
                            HonestStatusLevel.BLOCKED.textColor()
                        } else {
                            HonestStatusLevel.VERIFIED.textColor()
                        },
                        modifier = Modifier.testTag("models_sideload_status_text")
                    )
                }

                if (customSideloadedModels.isNotEmpty()) {
                    Text(
                        text = "SIDELOADED CUSTOM WEIGHTS (${customSideloadedModels.size})",
                        style = SelfwareTypography.SectionLabel,
                        color = SelfwareColors.TextMuted
                    )
                    customSideloadedModels.forEach { custom ->
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .background(SelfwareColors.PanelAlt, RoundedCornerShape(10.dp))
                                .padding(12.dp)
                                .testTag("models_custom_sideload_row_${custom.fileName}"),
                            verticalArrangement = Arrangement.spacedBy(6.dp)
                        ) {
                            FlowRow(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                                verticalArrangement = Arrangement.spacedBy(4.dp)
                            ) {
                                Text(
                                    text = custom.fileName,
                                    color = SelfwareColors.TextPrimary,
                                    fontWeight = FontWeight.SemiBold,
                                    modifier = Modifier.align(Alignment.CenterVertically)
                                )
                                HonestStatusBadge(
                                    label = "LOCAL GGUF · ${formatBytes(custom.sizeBytes)}",
                                    level = HonestStatusLevel.INFO,
                                    modifier = Modifier.align(Alignment.CenterVertically)
                                )
                            }
                            if (custom.sha256Hex.isNotEmpty()) {
                                Text(
                                    text = "sha256: ${custom.sha256Hex.take(32)}…",
                                    style = SelfwareTypography.MonoCode,
                                    color = SelfwareColors.TextMuted
                                )
                            }
                            OutlinedButton(
                                onClick = {
                                    SelfwareHaptics.tap(view)
                                    pendingPurgeTarget = PendingModelPurgeTarget(
                                        catalogModelId = null,
                                        displayName = custom.fileName,
                                        file = File(modelsDir, custom.fileName),
                                        sizeBytes = custom.sizeBytes
                                    )
                                },
                                border = BorderStroke(1.dp, SelfwareColors.StatusBlocked.copy(alpha = 0.75f)),
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .m3TouchTarget()
                                    .testTag("model_purge_custom_btn_${custom.fileName}")
                            ) {
                                Text(
                                    text = "Delete / Purge Model",
                                    color = HonestStatusLevel.BLOCKED.textColor(),
                                    style = MaterialTheme.typography.labelLarge
                                )
                            }
                        }
                    }
                }
            }
        }

        // 4. Live Device Compatibility Header Card (StatFs storage, RAM, thermal, SoC/accelerators, MedGemma tier)
        Card(
            colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
            border = BorderStroke(1.dp, SelfwareColors.Hairline),
            shape = RoundedCornerShape(SelfwareMetrics.CardRadius),
            modifier = Modifier
                .fillMaxWidth()
                .testTag("model_compat_header_card")
        ) {
            val metrics = compatibilityReport?.deviceMetrics
            Column(
                modifier = Modifier.padding(SelfwareMetrics.CardPadding),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = "LIVE DEVICE MODEL COMPATIBILITY",
                        style = SelfwareTypography.SectionLabel,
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
                val totalRamMb = metrics?.totalRamMb ?: (totalRamBytesMeasured / (1024L * 1024L))
                val availRamMb = metrics?.availableRamMb ?: (availRamBytesMeasured / (1024L * 1024L))
                val thermal = metrics?.thermalState?.takeIf { it.isNotBlank() } ?: "Unmeasured"
                val socLabel = metrics?.soc ?: android.os.Build.HARDWARE ?: "Unmeasured"
                val accelLabel = metrics?.accelerators?.takeIf { it.isNotEmpty() }?.joinToString(", ") ?: "aarch64"
                val freeStorageLabel = liveFreeStorageMb?.let { "$it MiB" } ?: "Unmeasured"
                Text(
                    text = "Total RAM: ${if (totalRamMb > 0L) "$totalRamMb MiB" else "Unmeasured"} · Available RAM: ${if (availRamMb > 0L) "$availRamMb MiB" else "Unmeasured"} · Free Storage (StatFs): $freeStorageLabel",
                    style = SelfwareTypography.MonoCode,
                    color = SelfwareColors.TextPrimary
                )
                Text(
                    text = "Thermal State: $thermal · SoC / Accelerators: $socLabel ($accelLabel) · MedGemma Residency Tier: ${metrics?.medgemmaResidencyTier?.wireValue ?: "pending_probe"}",
                    style = MaterialTheme.typography.bodySmall,
                    color = SelfwareColors.TextSecondary
                )
                OutlinedButton(
                    onClick = {
                        SelfwareHaptics.tap(view)
                        onEvaluateCompatibility?.invoke() ?: onModelsChanged()
                    },
                    modifier = Modifier
                        .fillMaxWidth()
                        .m3TouchTarget()
                        .testTag("model_compat_refresh_button")
                ) {
                    Text("Check Live Compatibility")
                }
            }
        }

        // 5. MedGemma 2 E4B Pinned Variants + Extended Catalog Cards
        (MedGemmaPinnedModelCohort + ExtendedBenchmarkModelCohort).forEach { entry ->
            val state = states[entry.id] ?: ModelDownloadState.NotInstalled
            val compat = compatById[entry.id]
            val effectiveLocked = airGapHardLock
            val downloadBlocked = effectiveLocked || compat?.status == ModelCompatibilityStatus.INCOMPATIBLE
            Card(
                colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
                border = BorderStroke(1.dp, SelfwareColors.Hairline),
                shape = RoundedCornerShape(SelfwareMetrics.CardRadius),
                modifier = Modifier
                    .fillMaxWidth()
                    .testTag("model_compat_card_${entry.id}")
            ) {
                Column(
                    modifier = Modifier.padding(SelfwareMetrics.CardPadding),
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
                        style = SelfwareTypography.MonoCode,
                        color = SelfwareColors.TextMuted
                    )

                    if (compat != null) {
                        ModelCompatibilityDetailStrip(compat, includeBadge = false)
                    }

                    if (entry.downloadUrl.isNotBlank()) {
                        ModelDownloadActionArea(
                            entry = entry,
                            state = state,
                            effectiveLocked = effectiveLocked,
                            compat = compat,
                            downloadBlocked = downloadBlocked,
                            modelsDir = modelsDir,
                            onLaunchDownload = { requestDownloadPreflight(entry.displayName, listOf(entry)) },
                            onResumePausedDownload = { launchControlledModelDownload(entry, explicitUserApproved = true) },
                            onPauseDownload = { pauseActiveModelDownload(entry) },
                            onCancelDownload = { cancelAndCleanModelDownload(entry) },
                            onBlockedFailure = { reason ->
                                SelfwareHaptics.milestoneGuardrail(view)
                                states[entry.id] = ModelDownloadState.Failed(reason)
                            },
                            onRequestPurge = {
                                val targetFile = File(modelsDir, entry.filename)
                                val measuredBytes = runCatching {
                                    if (!Files.isSymbolicLink(targetFile.toPath()) &&
                                        Files.isRegularFile(targetFile.toPath(), LinkOption.NOFOLLOW_LINKS)
                                    ) {
                                        Files.size(targetFile.toPath())
                                    } else {
                                        entry.approxSizeBytes
                                    }
                                }.getOrDefault(entry.approxSizeBytes)
                                pendingPurgeTarget = PendingModelPurgeTarget(
                                    catalogModelId = entry.id,
                                    displayName = entry.displayName,
                                    file = targetFile,
                                    sizeBytes = measuredBytes
                                )
                            }
                        )
                    }
                }
            }
        }
    }
    }

    // Pass-2 P1: Download Consent Preflight Confirmation Dialog (separates recipe/model selection from WAN download!)
    pendingDownloadPreflight?.let { preflight ->
        AlertDialog(
            onDismissRequest = { pendingDownloadPreflight = null },
            containerColor = SelfwareColors.Panel,
            titleContentColor = SelfwareColors.TextPrimary,
            textContentColor = SelfwareColors.TextSecondary,
            modifier = Modifier.testTag("models_download_preflight_dialog"),
            title = {
                Text(
                    text = "Confirm Verified Model Download",
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold
                )
            },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Text(
                        text = preflight.title,
                        color = SelfwareColors.TextPrimary,
                        fontWeight = FontWeight.SemiBold
                    )
                    Text(
                        text = "Pinned Size: ${formatBytes(preflight.totalBytes)} (Remaining: ${formatBytes(preflight.remainingBytesToDownload)})",
                        style = SelfwareTypography.MonoCode,
                        color = SelfwareColors.TextPrimary
                    )
                    Text(
                        text = "Network: ${preflight.networkTransportLabel}",
                        style = SelfwareTypography.MonoCode,
                        color = SelfwareColors.TextSecondary
                    )
                    val freeLabel = preflight.freeStorageBytes?.let(::formatBytes) ?: "Unmeasured"
                    Text(
                        text = "Free Storage (StatFs): $freeLabel · Required (+64 MiB headroom): ${formatBytes(preflight.requiredStorageBytesWithHeadroom)}",
                        style = SelfwareTypography.MonoCode,
                        color = if (preflight.hasEnoughStorage) {
                            HonestStatusLevel.VERIFIED.textColor()
                        } else {
                            HonestStatusLevel.BLOCKED.textColor()
                        }
                    )
                    Text(
                        text = if (preflight.preservedBackupFiles.isNotEmpty()) {
                            "Rollback Safety: ${preflight.preservedBackupFiles.joinToString("; ")}."
                        } else {
                            "Rollback Safety: Streams to confined .part + .part.meta.json (resumable Pause/Resume) and preserves any existing verified .bak weights until SHA-256 passes."
                        },
                        style = MaterialTheme.typography.bodySmall,
                        color = SelfwareColors.TextSecondary
                    )
                    if (!preflight.hasEnoughStorage) {
                        Text(
                            text = "Insufficient free storage to safely stage & verify this download.",
                            style = MaterialTheme.typography.bodySmall,
                            color = HonestStatusLevel.BLOCKED.textColor()
                        )
                    }
                }
            },
            dismissButton = {
                TextButton(
                    onClick = { pendingDownloadPreflight = null },
                    modifier = Modifier
                        .m3TouchTarget()
                        .testTag("models_preflight_cancel_btn")
                ) {
                    Text("Cancel", color = SelfwareColors.TextSecondary)
                }
            },
            confirmButton = {
                Button(
                    onClick = {
                        val approvedEntries = preflight.entries
                        pendingDownloadPreflight = null
                        approvedEntries.forEach { entry ->
                            launchControlledModelDownload(entry, explicitUserApproved = true)
                        }
                    },
                    enabled = !airGapHardLock && preflight.hasEnoughStorage,
                    colors = ButtonDefaults.buttonColors(
                        containerColor = SelfwareColors.PhiAmber,
                        contentColor = contrastContentColor(SelfwareColors.PhiAmber)
                    ),
                    modifier = Modifier
                        .m3TouchTarget()
                        .testTag("models_preflight_approve_btn")
                ) {
                    Text("Approve & Download")
                }
            }
        )
    }

    // P1-2: Delete / Purge Model Confirmation Dialog
    pendingPurgeTarget?.let { target ->
        AlertDialog(
            onDismissRequest = { pendingPurgeTarget = null },
            containerColor = SelfwareColors.Panel,
            titleContentColor = SelfwareColors.TextPrimary,
            textContentColor = SelfwareColors.TextSecondary,
            modifier = Modifier.testTag("models_purge_confirm_dialog"),
            title = {
                Text(
                    text = "Purge Local Model Weights?",
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold
                )
            },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Text(
                        text = "${target.displayName} (${target.file.name} · ~${formatBytes(target.sizeBytes)})",
                        style = SelfwareTypography.MonoCode,
                        color = SelfwareColors.TextPrimary
                    )
                    Text(
                        text = "Permanently deletes this local GGUF file from confined on-device model storage (0 B network egress). You can re-sideload or re-download it later.",
                        style = MaterialTheme.typography.bodySmall,
                        color = SelfwareColors.TextSecondary
                    )
                }
            },
            dismissButton = {
                TextButton(
                    onClick = { pendingPurgeTarget = null },
                    modifier = Modifier
                        .m3TouchTarget()
                        .testTag("models_purge_cancel_btn")
                ) {
                    Text("Cancel", color = SelfwareColors.TextSecondary)
                }
            },
            confirmButton = {
                Button(
                    onClick = {
                        pendingPurgeTarget = null
                        scope.launch {
                            val purgeOutcome = withContext(Dispatchers.IO) {
                                MODEL_INSTALL_WRITER_MUTEX.withLock {
                                    runCatching {
                                        purgeInstalledModelFile(
                                            modelFile = target.file,
                                            targetModelsDir = modelsDir
                                        )
                                    }
                                }
                            }
                            purgeOutcome.onSuccess { reclaimedBytes ->
                                SelfwareHaptics.milestoneVerified(view)
                                target.catalogModelId?.let { id ->
                                    states[id] = ModelDownloadState.NotInstalled
                                }
                                sideloadOrPurgeIsError = false
                                sideloadOrPurgeStatus =
                                    "Purged ${target.file.name} · Reclaimed ${formatBytes(reclaimedBytes)}"
                                localScanGeneration += 1
                                onModelsChanged()
                            }.onFailure { err ->
                                SelfwareHaptics.milestoneGuardrail(view)
                                sideloadOrPurgeIsError = true
                                sideloadOrPurgeStatus =
                                    "Blocked purge: ${err.message ?: err.javaClass.simpleName}"
                            }
                        }
                    },
                    colors = ButtonDefaults.buttonColors(
                        containerColor = SelfwareColors.StatusBlocked,
                        contentColor = contrastContentColor(SelfwareColors.StatusBlocked)
                    ),
                    modifier = Modifier
                        .m3TouchTarget()
                        .testTag("models_purge_confirm_btn")
                ) {
                    Text("Delete / Purge")
                }
            }
        )
    }

    // Pass C: Pair Desktop LAN Node Sheet (governed by AirGapNetworkController + AirGapTransferPolicyController + P0 #4 validator)
    if (showLanPairingSheet) {
        val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = false)
        val opaquePanel = SelfwareColors.Panel.copy(alpha = 1f)
        ModalBottomSheet(
            onDismissRequest = { showLanPairingSheet = false },
            sheetState = sheetState,
            containerColor = opaquePanel,
            contentColor = SelfwareColors.TextPrimary
        ) {
            Surface(
                color = opaquePanel,
                contentColor = SelfwareColors.TextPrimary,
                modifier = Modifier
                    .fillMaxWidth()
                    .background(opaquePanel)
            ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .navigationBarsPadding()
                    .padding(horizontal = SelfwareMetrics.ScreenPadding, vertical = 12.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp)
            ) {
                Text(
                    text = "PAIR DESKTOP LAN NODE",
                    style = SelfwareTypography.SectionLabel,
                    color = SelfwareColors.TextMuted
                )
                Text(
                    text = "Paste a QR-pinned selfware://mesh/pair?v=1&ep=…&pk=<64-hex> URI from your desktop Selfware server (RFC-1918 LAN Ed25519 + Hardware-Attested Pairing, DNS-resolved & IP-pinned).",
                    style = MaterialTheme.typography.bodySmall,
                    color = SelfwareColors.TextSecondary
                )
                OutlinedTextField(
                    value = pairingUriInput,
                    onValueChange = { pairingUriInput = it },
                    placeholder = {
                        Text(
                            "selfware://mesh/pair?v=1&ep=…",
                            style = SelfwareTypography.MonoCode,
                            color = SelfwareColors.TextMuted
                        )
                    },
                    textStyle = SelfwareTypography.MonoCode.copy(color = SelfwareColors.TextPrimary),
                    singleLine = true,
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("models_lan_pair_input")
                )
                if (pairingStatusMessage != null) {
                    Text(
                        text = pairingStatusMessage.orEmpty(),
                        style = SelfwareTypography.MonoCode,
                        color = HonestStatusLevel.PARTIAL.textColor()
                    )
                }
                Button(
                    onClick = {
                        SelfwareHaptics.tap(view)
                        fun formatBlockedError(raw: String?): String {
                            val msg = raw?.takeIf { it.isNotBlank() } ?: "Invalid LAN pairing URI."
                            return if (msg.contains("Blocked", ignoreCase = false)) msg else "Blocked: $msg"
                        }

                        if (airGapHardLock || transferPolicyController.isHardLocked || networkController.isHardLocked) {
                            SelfwareHaptics.milestoneGuardrail(view)
                            pairingStatusMessage = "Blocked by Air-Gap Hard Lock (0 B egress)."
                        } else {
                            val trimmedInput = pairingUriInput.trim()
                            val asyncHandler = onPairDesktopUriSuspend
                            val syncHandler = onPairDesktopUri
                            when {
                                asyncHandler != null -> {
                                    isPairingInFlight = true
                                    pairingStatusMessage = "Enrolling StrongBox/TEE P-256 key & posting /api/mesh/pair…"
                                    scope.launch {
                                        val result = runCatching { asyncHandler(trimmedInput) }
                                            .getOrElse { Result.failure(it) }
                                        isPairingInFlight = false
                                        result.onSuccess { summary ->
                                            SelfwareHaptics.milestoneVerified(view)
                                            pairingStatusMessage = summary
                                            showLanPairingSheet = false
                                        }.onFailure { err ->
                                            SelfwareHaptics.milestoneGuardrail(view)
                                            pairingStatusMessage = formatBlockedError(err.message)
                                        }
                                    }
                                }
                                syncHandler != null -> {
                                    syncHandler(trimmedInput)
                                        .onSuccess { summary ->
                                            SelfwareHaptics.milestoneVerified(view)
                                            pairingStatusMessage = summary
                                            showLanPairingSheet = false
                                        }
                                        .onFailure { err ->
                                            SelfwareHaptics.milestoneGuardrail(view)
                                            pairingStatusMessage = formatBlockedError(err.message)
                                        }
                                }
                                else -> {
                                    SelfwareHaptics.milestoneGuardrail(view)
                                    pairingStatusMessage =
                                        "Blocked: Hardware-attested DeviceMeshHubClient pairing handler unavailable; refusing unverified local pairing."
                                }
                            }
                        }
                    },
                    enabled = pairingUriInput.isNotBlank() && !isPairingInFlight,
                    colors = ButtonDefaults.buttonColors(
                        containerColor = SelfwareColors.PhiAmber,
                        contentColor = contrastContentColor(SelfwareColors.PhiAmber)
                    ),
                    modifier = Modifier
                        .fillMaxWidth()
                        .m3TouchTarget()
                        .testTag("models_lan_pair_submit")
                ) {
                    Text(
                        if (isPairingInFlight) "Pairing Over LAN…" else "Verify & Pair Desktop Node",
                        style = MaterialTheme.typography.labelLarge
                    )
                }
            }
            }
        }
    }
}

@Composable
private fun ModelDownloadActionArea(
    entry: AndroidModelCatalogEntry,
    state: ModelDownloadState,
    effectiveLocked: Boolean,
    compat: ModelCompatibilityEntry?,
    downloadBlocked: Boolean,
    modelsDir: File,
    onLaunchDownload: () -> Unit,
    onBlockedFailure: (String) -> Unit,
    onRequestPurge: (() -> Unit)? = null,
    onResumePausedDownload: (() -> Unit)? = null,
    onPauseDownload: (() -> Unit)? = null,
    onCancelDownload: (() -> Unit)? = null
) {
    when (state) {
        ModelDownloadState.NotInstalled -> {
            val btnContainer = if (downloadBlocked) SelfwareColors.TextMuted else SelfwareColors.PhiAmber
            Button(
                onClick = {
                    if (effectiveLocked) {
                        onBlockedFailure(
                            "Blocked by Air-Gap Hard Lock. Unlock in Privacy & Peripherals or adb-push ${entry.filename} to ${modelsDir.absolutePath}."
                        )
                    } else if (compat?.status == ModelCompatibilityStatus.INCOMPATIBLE) {
                        onBlockedFailure(
                            compat.reasons.firstOrNull() ?: "Incompatible with live device hardware metrics."
                        )
                    } else {
                        onLaunchDownload()
                    }
                },
                enabled = compat?.status != ModelCompatibilityStatus.INCOMPATIBLE,
                colors = ButtonDefaults.buttonColors(
                    containerColor = btnContainer,
                    contentColor = contrastContentColor(btnContainer)
                ),
                modifier = Modifier
                    .fillMaxWidth()
                    .m3TouchTarget()
            ) {
                Text(
                    when {
                        effectiveLocked -> "Air-Gap Locked (Unlock to Download)"
                        compat?.status == ModelCompatibilityStatus.INCOMPATIBLE -> "Incompatible With This Device"
                        else -> "Download & Verify SHA-256"
                    },
                    style = MaterialTheme.typography.labelLarge
                )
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
                style = SelfwareTypography.MonoCode,
                color = SelfwareColors.TextSecondary
            )
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                if (onPauseDownload != null) {
                    OutlinedButton(
                        onClick = onPauseDownload,
                        modifier = Modifier
                            .weight(1f)
                            .m3TouchTarget()
                            .testTag("models_pause_btn_${entry.id}")
                    ) {
                        Text("Pause")
                    }
                }
                if (onCancelDownload != null) {
                    OutlinedButton(
                        onClick = onCancelDownload,
                        border = BorderStroke(1.dp, SelfwareColors.StatusBlocked.copy(alpha = 0.75f)),
                        modifier = Modifier
                            .weight(1f)
                            .m3TouchTarget()
                            .testTag("models_cancel_btn_${entry.id}")
                    ) {
                        Text("Cancel", color = HonestStatusLevel.BLOCKED.textColor())
                    }
                }
            }
        }

        is ModelDownloadState.Paused -> {
            LinearProgressIndicator(
                progress = { state.progress },
                modifier = Modifier.fillMaxWidth(),
                color = SelfwareColors.StatusInfo
            )
            Text(
                text = "Paused at ${formatBytes(state.downloadedBytes)} / ${formatBytes(state.totalBytes)} (.part + .part.meta.json saved)",
                style = SelfwareTypography.MonoCode,
                color = SelfwareColors.TextSecondary
            )
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Button(
                    onClick = {
                        if (effectiveLocked) {
                            onBlockedFailure("Blocked by Air-Gap Hard Lock (0 B egress).")
                        } else {
                            (onResumePausedDownload ?: onLaunchDownload).invoke()
                        }
                    },
                    enabled = !downloadBlocked,
                    colors = ButtonDefaults.buttonColors(
                        containerColor = SelfwareColors.PhiAmber,
                        contentColor = contrastContentColor(SelfwareColors.PhiAmber)
                    ),
                    modifier = Modifier
                        .weight(1f)
                        .m3TouchTarget()
                        .testTag("models_resume_btn_${entry.id}")
                ) {
                    Text("Resume")
                }
                if (onCancelDownload != null) {
                    OutlinedButton(
                        onClick = onCancelDownload,
                        border = BorderStroke(1.dp, SelfwareColors.StatusBlocked.copy(alpha = 0.75f)),
                        modifier = Modifier
                            .weight(1f)
                            .m3TouchTarget()
                            .testTag("models_cancel_btn_${entry.id}")
                    ) {
                        Text("Cancel", color = HonestStatusLevel.BLOCKED.textColor())
                    }
                }
            }
        }

        ModelDownloadState.VerifyingSha256 -> {
            LinearProgressIndicator(modifier = Modifier.fillMaxWidth(), color = SelfwareColors.StatusInfo)
            Text(
                "Streaming SHA-256 Verification...",
                style = SelfwareTypography.MonoCode,
                color = SelfwareColors.StatusInfo
            )
        }

        is ModelDownloadState.Installed -> {
            val isVerified = isInstalledModelVerified(entry.expectedSha256, state)
            HonestStatusBadge(
                if (isVerified) "INSTALLED · SHA-256 VERIFIED" else "SHA-256 CHECK REQUIRED",
                if (isVerified) HonestStatusLevel.VERIFIED else HonestStatusLevel.PARTIAL
            )
            Text(
                "sha256: ${state.sha256Hex.take(32)}...",
                style = SelfwareTypography.MonoCode,
                color = SelfwareColors.TextMuted
            )
            if (onRequestPurge != null) {
                OutlinedButton(
                    onClick = onRequestPurge,
                    border = BorderStroke(1.dp, SelfwareColors.StatusBlocked.copy(alpha = 0.75f)),
                    modifier = Modifier
                        .fillMaxWidth()
                        .m3TouchTarget()
                        .testTag("model_purge_btn_${entry.id}")
                ) {
                    Text(
                        text = "Delete / Purge Model",
                        color = HonestStatusLevel.BLOCKED.textColor(),
                        style = MaterialTheme.typography.labelLarge
                    )
                }
            }
        }

        is ModelDownloadState.Failed -> {
            Text(state.reason, style = MaterialTheme.typography.bodySmall, color = HonestStatusLevel.BLOCKED.textColor())
            OutlinedButton(
                onClick = {
                    if (!downloadBlocked) {
                        onLaunchDownload()
                    }
                },
                enabled = !downloadBlocked,
                modifier = Modifier.m3TouchTarget()
            ) {
                Text("Retry / Resume")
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
    val hasAndroidMainLooper = runCatching { android.os.Looper.getMainLooper() != null }.getOrDefault(false)
    if (hasAndroidMainLooper) {
        withContext(Dispatchers.Main) {
            onState(next)
        }
    } else {
        onState(next)
    }
}

/**
 * Controlled model downloader integrated with unified [AirGapNetworkController] (supporting
 * controlled HuggingFace CDN redirects + active task quiescence) and [AirGapTransferPolicyController].
 */
internal suspend fun downloadResumableSha256(
    entry: AndroidModelCatalogEntry,
    modelsDir: File,
    networkController: AirGapNetworkController,
    transferPolicyController: AirGapTransferPolicyController = AirGapTransferPolicyController.global,
    requestHeaders: Map<String, String> = emptyMap(),
    maxHops: Int = AirGapNetworkController.MAX_HUGGING_FACE_REDIRECT_HOPS,
    isPausedByUser: () -> Boolean = { false },
    onState: (ModelDownloadState) -> Unit
) = withContext(Dispatchers.IO) {
    MODEL_INSTALL_WRITER_MUTEX.withLock {
        val activeJob = currentCoroutineContext()[Job]
        val policyHandle = transferPolicyController.beginTransfer(
            purpose = "gguf_download:${entry.id}",
            url = entry.downloadUrl,
            job = activeJob
        )
        if (policyHandle == null || networkController.isHardLocked) {
            policyHandle?.close()
            emitDownloadState(
                ModelDownloadState.Failed("Blocked by Air-Gap Hard Lock policy controller (0 B egress)."),
                onState
            )
            return@withLock
        }

        val partFile = File(modelsDir, "${entry.filename}.part")
        val expectedTotal = (entry.expectedSizeBytes.takeIf { it > 0L } ?: entry.approxSizeBytes).coerceAtLeast(1L)
        try {
            policyHandle.executeTransfer { tx ->
                if (entry.expectedSha256.trim().isEmpty()) {
                    emitDownloadState(ModelDownloadState.Failed("Missing pinned expected SHA-256."), onState)
                    return@executeTransfer
                }
                val modelsDirPath = modelsDir.toPath()
                if (Files.isSymbolicLink(modelsDirPath)) {
                    emitDownloadState(ModelDownloadState.Failed("Refusing symbolic link models directory."), onState)
                    return@executeTransfer
                }
                modelsDir.mkdirs()
                val finalFile = File(modelsDir, entry.filename)
                if (Files.isSymbolicLink(partFile.toPath()) || Files.isSymbolicLink(finalFile.toPath())) {
                    emitDownloadState(ModelDownloadState.Failed("Refusing symbolic link at ${entry.filename}."), onState)
                    return@executeTransfer
                }

                val resumeOffset = if (partFile.isFile) partFile.length() else 0L
                PartDownloadMetaStore.writeMetadata(modelsDir, entry, downloadedBytes = resumeOffset, paused = false)

                tx.ensurePermittedOrThrow()
                networkController.downloadPinnedModelToFile(
                    modelId = entry.id,
                    downloadUrl = entry.downloadUrl,
                    partFile = partFile,
                    fallbackApproxBytes = entry.approxSizeBytes,
                    allowControlledHuggingFaceCdnRedirect = true,
                    expectedSizeBytes = entry.expectedSizeBytes,
                    requestHeaders = requestHeaders,
                    maxHops = maxHops
                ) { written, totalExpected ->
                    tx.ensurePermittedOrThrow()
                    val ratio = (written.toFloat() / totalExpected.coerceAtLeast(1L).toFloat()).coerceIn(0f, 1f)
                    onState(ModelDownloadState.Downloading(ratio))
                }

                tx.ensurePermittedOrThrow()
                emitDownloadState(ModelDownloadState.VerifyingSha256, onState)
                val outcome = verifyAndInstallDownloadedPartFile(entry, partFile, finalFile)
                if (outcome is ModelDownloadState.Installed && outcome.verified) {
                    PartDownloadMetaStore.deleteMetaOnly(modelsDir, entry)
                }
                emitDownloadState(outcome, onState)
            }
        } catch (cancelled: CancellationException) {
            val hardLockAborted = policyHandle.isCancelled ||
                transferPolicyController.isHardLocked ||
                networkController.isHardLocked
            if (isPausedByUser() && !hardLockAborted) {
                val savedBytes = if (partFile.isFile) partFile.length() else 0L
                PartDownloadMetaStore.writeMetadata(modelsDir, entry, downloadedBytes = savedBytes, paused = true)
                emitDownloadState(ModelDownloadState.Paused(savedBytes, expectedTotal), onState)
            } else if (hardLockAborted) {
                emitDownloadState(ModelDownloadState.Failed("Aborted by Air-Gap Hard Lock."), onState)
            } else {
                emitDownloadState(ModelDownloadState.Failed("Download cancelled."), onState)
            }
            throw cancelled
        } catch (sec: SecurityException) {
            emitDownloadState(ModelDownloadState.Failed(sec.message ?: "Aborted by Air-Gap Hard Lock."), onState)
        } catch (e: Exception) {
            val msg = if (policyHandle.isCancelled || transferPolicyController.isHardLocked || networkController.isHardLocked) {
                "Aborted by Air-Gap Hard Lock."
            } else {
                e.message ?: "Download failed"
            }
            emitDownloadState(ModelDownloadState.Failed(msg), onState)
        }
    }
}

/**
 * Custom-[connectionFactory] resumable SHA-256 downloader governed by [AirGapTransferPolicyController] (`P0 #2` & `P0 #3`):
 * - Serializes model writers under [MODEL_INSTALL_WRITER_MUTEX]
 * - Manual redirect loop (`instanceFollowRedirects = false`, `maxHops = 3`) over HTTPS only (`301`/`302`/`303`/`307`/`308`)
 * - Validates every `Location` hop is `https://` on an allowlisted HF host (`huggingface.co`, `*.hf.co`, `*.huggingface.co`, `cas-bridge.xethub.hf.co`)
 * - Strips auth/cookie headers across host transitions
 * - Re-verifies Air-Gap Hard Lock is NOT active before opening each hop
 * - Validates all DNS-resolved `InetAddress`es are global unicast (when using real connections or an explicit [dnsResolver])
 * - Enforces exact pinned `entry.expectedSizeBytes` ceiling while streaming to `.part` (aborting & deleting `.part` immediately on oversize or length mismatch)
 * - Re-computes SHA-256 over the relocated destination file before marking installed.
 */
internal fun estimateHttpRequestTxBytes(
    method: String = "GET",
    url: URL,
    headers: Map<String, String> = emptyMap(),
    bodyBytesLen: Long = 0L
): Long = AirGapNetworkController.estimateHttpRequestTxBytes(
    method = method,
    url = url,
    headers = headers,
    bodyBytesLen = bodyBytesLen
)

internal suspend fun downloadResumableSha256(
    entry: AndroidModelCatalogEntry,
    modelsDir: File,
    policyController: AirGapTransferPolicyController = AirGapTransferPolicyController.global,
    connectionFactory: (URL) -> HttpURLConnection = DEFAULT_MODEL_HTTP_CONNECTION_FACTORY,
    dnsResolver: ((String) -> Array<InetAddress>)? = null,
    requestHeaders: Map<String, String> = emptyMap(),
    maxHops: Int = AirGapNetworkController.MAX_HUGGING_FACE_REDIRECT_HOPS,
    onRecordNetworkOutcome: ((design.selfware.substrate.bridge.NetworkSocketOutcome) -> Unit)? = { outcome ->
        AirGapNetworkController.shared.emitOutcome(outcome)
    },
    onState: (ModelDownloadState) -> Unit
) = withContext(Dispatchers.IO) {
    MODEL_INSTALL_WRITER_MUTEX.withLock {
        val activeJob = currentCoroutineContext()[Job]
        val handle = policyController.beginTransfer(
            purpose = "gguf_download:${entry.id}",
            url = entry.downloadUrl,
            job = activeJob
        )
        if (handle == null || policyController.isHardLocked) {
            handle?.close()
            onRecordNetworkOutcome?.invoke(
                design.selfware.substrate.bridge.NetworkSocketOutcome(
                    purpose = "verified_model_download",
                    url = entry.downloadUrl,
                    method = "GET",
                    txBytes = 0L,
                    rxBytes = 0L,
                    blocked = true,
                    blockReason = "air_gap_hard_locked",
                    hardLocked = true,
                    estimatedHeaderTxBytes = 0L,
                    measuredBodyTxBytes = 0L,
                    txAccountingBasis = design.selfware.substrate.bridge.NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ZERO_BLOCKED
                )
            )
            emitDownloadState(
                ModelDownloadState.Failed("Blocked by Air-Gap Hard Lock policy controller (0 B egress)."),
                onState
            )
            return@withLock
        }

        var estimatedHeaderTx = 0L
        var rxThisSession = 0L
        var lastResolvedIp: String? = null
        var outcomeRecorded = false

        fun emitSingleOutcome(
            finalUrlForOutcome: String? = null,
            statusCode: Int? = null,
            blocked: Boolean = false,
            blockReason: String? = null,
            hardLockedFlag: Boolean = false
        ) {
            if (outcomeRecorded) return
            outcomeRecorded = true
            val basis = if (blocked && estimatedHeaderTx == 0L) {
                design.selfware.substrate.bridge.NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ZERO_BLOCKED
            } else {
                design.selfware.substrate.bridge.NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY
            }
            val authorizedPinnedDownload = !blocked &&
                !hardLockedFlag &&
                AirGapNetworkController.isAllowedModelDownloadUrl(entry.downloadUrl)
            onRecordNetworkOutcome?.invoke(
                design.selfware.substrate.bridge.NetworkSocketOutcome(
                    purpose = "verified_model_download",
                    url = entry.downloadUrl,
                    resolvedIp = lastResolvedIp,
                    method = "GET",
                    statusCode = statusCode,
                    txBytes = estimatedHeaderTx,
                    rxBytes = rxThisSession,
                    blocked = blocked,
                    blockReason = blockReason,
                    hardLocked = hardLockedFlag,
                    estimatedHeaderTxBytes = estimatedHeaderTx,
                    measuredBodyTxBytes = 0L,
                    txAccountingBasis = basis,
                    unlockVerifiedDownloadWindow = authorizedPinnedDownload,
                    finalUrl = finalUrlForOutcome
                )
            )
        }

        try {
            handle.executeTransfer { tx ->
                if (entry.expectedSha256.trim().isEmpty()) {
                    emitDownloadState(ModelDownloadState.Failed("Missing pinned expected SHA-256."), onState)
                    return@executeTransfer
                }
                if (!AirGapNetworkController.isAllowedModelDownloadUrl(entry.downloadUrl)) {
                    emitSingleOutcome(
                        finalUrlForOutcome = entry.downloadUrl,
                        blocked = true,
                        blockReason = "unpinned_model_download_url"
                    )
                    emitDownloadState(
                        ModelDownloadState.Failed("Blocked unpinned model download URL: ${entry.downloadUrl}"),
                        onState
                    )
                    return@executeTransfer
                }
                val modelsDirPath = modelsDir.toPath()
                if (Files.isSymbolicLink(modelsDirPath)) {
                    emitDownloadState(ModelDownloadState.Failed("Refusing symbolic link models directory."), onState)
                    return@executeTransfer
                }
                modelsDir.mkdirs()
                val partFile = File(modelsDir, "${entry.filename}.part")
                val finalFile = File(modelsDir, entry.filename)
                if (Files.isSymbolicLink(partFile.toPath()) || Files.isSymbolicLink(finalFile.toPath())) {
                    emitDownloadState(ModelDownloadState.Failed("Refusing symbolic link at ${entry.filename}."), onState)
                    return@executeTransfer
                }
                if (entry.expectedSizeBytes > 0L &&
                    Files.isRegularFile(partFile.toPath(), LinkOption.NOFOLLOW_LINKS) &&
                    Files.size(partFile.toPath()) > entry.expectedSizeBytes
                ) {
                    deleteRegularFileNoFollow(partFile.toPath())
                }
                val existingBytes = if (Files.isRegularFile(partFile.toPath(), LinkOption.NOFOLLOW_LINKS)) {
                    Files.size(partFile.toPath())
                } else {
                    0L
                }

                val effectiveDnsResolver: ((String) -> Array<InetAddress>)? = when {
                    dnsResolver != null -> dnsResolver
                    connectionFactory === DEFAULT_MODEL_HTTP_CONNECTION_FACTORY -> { host -> InetAddress.getAllByName(host) }
                    else -> null
                }

                var currentTargetUrl = URL(entry.downloadUrl)
                var activeHeaders = requestHeaders.toMap()
                var hops = 0
                val effectiveMaxHops = maxHops.coerceIn(0, AirGapNetworkController.MAX_HUGGING_FACE_REDIRECT_HOPS)
                var conn: HttpURLConnection? = null

                try {
                    while (true) {
                        tx.ensurePermittedOrThrow()
                        if (policyController.isHardLocked) {
                            throw SecurityException("Aborted by Air-Gap Hard Lock.")
                        }
                        val hopHost = AirGapNetworkController.stripIpv6Brackets(currentTargetUrl.host ?: "").trim()
                        if (hopHost.isEmpty() || !AirGapNetworkController.isAllowedHuggingFaceRedirectHost(hopHost)) {
                            emitSingleOutcome(
                                finalUrlForOutcome = currentTargetUrl.toString(),
                                blocked = true,
                                blockReason = "untrusted_redirect_host"
                            )
                            throw SecurityException("Blocked untrusted redirect host '$hopHost'")
                        }
                        val resolvedHopAddresses: List<InetAddress>? = if (effectiveDnsResolver != null) {
                            try {
                                AirGapNetworkController.validateAllResolvedGlobalUnicastOrThrow(hopHost, effectiveDnsResolver)
                            } catch (dnsErr: Throwable) {
                                emitSingleOutcome(
                                    finalUrlForOutcome = currentTargetUrl.toString(),
                                    blocked = true,
                                    blockReason = dnsErr.message ?: "disallowed_wan_dns"
                                )
                                throw dnsErr
                            }
                        } else {
                            null
                        }
                        lastResolvedIp = resolvedHopAddresses?.firstOrNull()?.hostAddress

                        tx.ensurePermittedOrThrow()
                        if (policyController.isHardLocked) {
                            throw SecurityException("Aborted by Air-Gap Hard Lock.")
                        }

                        val hopHeaders = LinkedHashMap<String, String>().apply {
                            put("User-Agent", "SelfwareSubstrateAndroid/1.0")
                            putAll(activeHeaders)
                            if (existingBytes > 0L) {
                                put("Range", "bytes=$existingBytes-")
                            }
                        }
                        val opened = connectionFactory(currentTargetUrl).apply {
                            instanceFollowRedirects = false
                            connectTimeout = 15_000
                            readTimeout = 30_000
                            useCaches = false
                            requestMethod = "GET"
                            for ((k, v) in hopHeaders) {
                                setRequestProperty(k, v)
                            }
                        }
                        if (opened is HttpsURLConnection && !resolvedHopAddresses.isNullOrEmpty()) {
                            PinnedInetAddressSslSocketFactory.installOnConnection(
                                conn = opened,
                                originalHost = hopHost,
                                pinnedAddress = resolvedHopAddresses.first(),
                                allowedResolvedAddresses = resolvedHopAddresses,
                                connectTimeoutMs = 15_000
                            )
                        }
                        conn = opened
                        tx.attachConnection(opened)

                        tx.ensurePermittedOrThrow()
                        // Compute estimatedHeaderTx BEFORE opened.responseCode so failed/4xx/5xx/disconnected
                        // HTTP attempts still account for transmitted request headers.
                        estimatedHeaderTx += estimateHttpRequestTxBytes(
                            method = "GET",
                            url = currentTargetUrl,
                            headers = hopHeaders
                        )
                        val code = opened.responseCode
                        if (code in 300..399) {
                            val location = opened.getHeaderField("Location")
                            runCatching { opened.disconnect() }
                            conn = null
                            if (code !in AirGapNetworkController.VALIDATED_HF_REDIRECT_STATUS_CODES ||
                                location.isNullOrBlank() ||
                                hops >= effectiveMaxHops
                            ) {
                                emitSingleOutcome(
                                    finalUrlForOutcome = currentTargetUrl.toString(),
                                    statusCode = code,
                                    blocked = true,
                                    blockReason = "redirect_blocked_$code"
                                )
                                throw AirGapNetworkException.RedirectBlocked(code)
                            }
                            val resolvedRedirect = try {
                                currentTargetUrl.toURI().resolve(location.trim()).toString()
                            } catch (err: Exception) {
                                emitSingleOutcome(
                                    finalUrlForOutcome = location,
                                    statusCode = code,
                                    blocked = true,
                                    blockReason = "malformed_redirect_location"
                                )
                                throw AirGapNetworkException.RedirectBlocked(code)
                            }
                            if (!AirGapNetworkController.isAllowedHuggingFaceCdnRedirectUrl(resolvedRedirect)) {
                                emitSingleOutcome(
                                    finalUrlForOutcome = resolvedRedirect,
                                    statusCode = code,
                                    blocked = true,
                                    blockReason = "untrusted_redirect_host"
                                )
                                throw AirGapNetworkException.RedirectBlocked(code)
                            }
                            val nextUrl = URL(resolvedRedirect)
                            activeHeaders = AirGapNetworkController.sanitizeHeadersAcrossHostTransition(
                                headers = activeHeaders,
                                previousHost = hopHost,
                                nextHost = nextUrl.host.orEmpty()
                            )
                            currentTargetUrl = nextUrl
                            hops += 1
                            continue
                        }
                        break
                    }

                    val activeConn = conn ?: error("Download connection was not initialized")
                    val code = activeConn.responseCode
                    val append = (code == HttpURLConnection.HTTP_PARTIAL && existingBytes > 0L)
                    if (code != HttpURLConnection.HTTP_OK && code != HttpURLConnection.HTTP_PARTIAL) {
                        emitSingleOutcome(
                            finalUrlForOutcome = currentTargetUrl.toString(),
                            statusCode = code,
                            blocked = false,
                            blockReason = "http_$code"
                        )
                        emitDownloadState(ModelDownloadState.Failed("HTTP $code while downloading ${entry.filename}"), onState)
                        return@executeTransfer
                    }

                    val contentLen = activeConn.contentLengthLong
                    if (entry.expectedSizeBytes > 0L && contentLen > 0L) {
                        val projectedTotal = if (append) existingBytes + contentLen else contentLen
                        if (projectedTotal != entry.expectedSizeBytes) {
                            deleteRegularFileNoFollow(partFile.toPath())
                            throw IOException(
                                "Pinned model size mismatch: Content-Length projected $projectedTotal B != expectedSizeBytes ${entry.expectedSizeBytes} B"
                            )
                        }
                    }
                    val totalExpected = when {
                        entry.expectedSizeBytes > 0L -> entry.expectedSizeBytes
                        contentLen > 0L -> if (append) existingBytes + contentLen else contentLen
                        else -> entry.approxSizeBytes
                    }

                    activeConn.inputStream.use { input ->
                        FileOutputStream(partFile, append).use { output ->
                            val buf = ByteArray(128 * 1024)
                            var written = if (append) existingBytes else 0L
                            while (true) {
                                tx.ensurePermittedOrThrow()
                                val n = input.read(buf)
                                if (n <= 0) break
                                tx.ensurePermittedOrThrow()
                                if (entry.expectedSizeBytes > 0L && written + n > entry.expectedSizeBytes) {
                                    output.close()
                                    deleteRegularFileNoFollow(partFile.toPath())
                                    throw IOException(
                                        "Model stream exceeded expectedSizeBytes (${entry.expectedSizeBytes} B); aborted and deleted .part"
                                    )
                                }
                                output.write(buf, 0, n)
                                written += n
                                rxThisSession += n
                                val ratio = (written.toFloat() / totalExpected.coerceAtLeast(1L).toFloat()).coerceIn(0f, 1f)
                                emitDownloadState(ModelDownloadState.Downloading(ratio), onState)
                            }
                            output.fd.sync()
                        }
                    }

                    if (entry.expectedSizeBytes > 0L) {
                        val finalPartSize = if (partFile.exists()) partFile.length() else -1L
                        if (finalPartSize != entry.expectedSizeBytes) {
                            deleteRegularFileNoFollow(partFile.toPath())
                            throw IOException(
                                "Downloaded .part length ($finalPartSize B) != expectedSizeBytes (${entry.expectedSizeBytes} B); deleted .part"
                            )
                        }
                    }

                    emitSingleOutcome(
                        finalUrlForOutcome = currentTargetUrl.toString(),
                        statusCode = code,
                        blocked = false,
                        hardLockedFlag = false
                    )
                } finally {
                    runCatching { conn?.disconnect() }
                }

                tx.ensurePermittedOrThrow()
                emitDownloadState(ModelDownloadState.VerifyingSha256, onState)
                val outcome = verifyAndInstallDownloadedPartFile(entry, partFile, finalFile)
                emitDownloadState(outcome, onState)
            }
        } catch (cancelled: CancellationException) {
            val hardLockedAbort = handle.isCancelled || policyController.isHardLocked
            emitSingleOutcome(
                blocked = hardLockedAbort,
                blockReason = if (hardLockedAbort) "cancelled_by_hard_lock" else "cancelled_by_user",
                hardLockedFlag = hardLockedAbort
            )
            val msg = if (hardLockedAbort) "Aborted by Air-Gap Hard Lock." else "Download cancelled."
            emitDownloadState(ModelDownloadState.Failed(msg), onState)
            throw cancelled
        } catch (sec: SecurityException) {
            val hardLockedAbort = handle.isCancelled || policyController.isHardLocked
            emitSingleOutcome(
                blocked = true,
                blockReason = sec.message ?: "security_blocked",
                hardLockedFlag = hardLockedAbort
            )
            emitDownloadState(ModelDownloadState.Failed(sec.message ?: "Aborted by Air-Gap Hard Lock."), onState)
        } catch (e: Exception) {
            val hardLockedAbort = handle.isCancelled || policyController.isHardLocked
            emitSingleOutcome(
                blocked = hardLockedAbort || e is AirGapNetworkException,
                blockReason = e.message ?: "download_failed",
                hardLockedFlag = hardLockedAbort
            )
            val msg = if (hardLockedAbort) {
                "Aborted by Air-Gap Hard Lock."
            } else {
                e.message ?: "Download failed"
            }
            emitDownloadState(ModelDownloadState.Failed(msg), onState)
        }
    }
}

internal fun computeFileSha256Hex(path: Path): String {
    check(!Files.isSymbolicLink(path) && Files.isRegularFile(path, LinkOption.NOFOLLOW_LINKS)) {
        "Refusing to hash non-regular or symlink file: ${path.fileName}"
    }
    val digest = MessageDigest.getInstance("SHA-256")
    val buffer = ByteArray(1024 * 1024)
    Files.newInputStream(path, LinkOption.NOFOLLOW_LINKS).use { input ->
        while (true) {
            val read = input.read(buffer)
            if (read <= 0) break
            digest.update(buffer, 0, read)
        }
    }
    return digest.digest().joinToString("") { "%02x".format(it) }
}
