package design.selfware.substrate.ui

import android.app.ActivityManager
import android.content.Context
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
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
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.net.HttpURLConnection
import java.net.InetAddress
import java.net.URL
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
    data object VerifyingSha256 : ModelDownloadState
    data class Installed(val sha256Hex: String, val verified: Boolean) : ModelDownloadState
    data class Failed(val reason: String) : ModelDownloadState

    companion object {
        fun Error(reason: String): Failed = Failed(reason)
    }
}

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

    val destExists = Files.exists(dest, LinkOption.NOFOLLOW_LINKS)
    if (destExists && !Files.isRegularFile(dest, LinkOption.NOFOLLOW_LINKS)) {
        return false
    }
    if (destExists && Files.isSameFile(dest, backupPath)) {
        return false
    }

    val minBytes = maxOf(1L, expectedMinBytes)
    val expectedTrimmed = expectedSha256?.trim().orEmpty()
    val destSize = if (destExists) Files.size(dest) else -1L
    val destMatchesExpectedSha = destExists &&
        destSize >= minBytes &&
        expectedTrimmed.isNotEmpty() &&
        isExpectedSha256Matched(expectedTrimmed, computeFileSha256Hex(dest))

    val needsRestore = when {
        !destExists -> true
        destSize <= 0L -> true
        destSize < minBytes -> true
        expectedTrimmed.isNotEmpty() -> !destMatchesExpectedSha && destSize < backupBytes
        else -> destSize < backupBytes
    }

    if (!needsRestore) {
        deleteRegularFileNoFollow(backupPath)
        fsyncDirectoryBestEffort(parentPath)
        return false
    }

    fsyncRegularFile(backupPath)
    Files.move(
        backupPath,
        dest,
        StandardCopyOption.REPLACE_EXISTING,
        StandardCopyOption.ATOMIC_MOVE
    )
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
    }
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
    val hadExisting = Files.exists(finalPath, LinkOption.NOFOLLOW_LINKS)
    if (hadExisting) {
        if (!Files.isRegularFile(finalPath, LinkOption.NOFOLLOW_LINKS)) {
            deleteRegularFileNoFollow(stagedPath)
            throw IllegalStateException("Refusing non-regular destination path ${finalPath.fileName}")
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
            fsyncDirectoryBestEffort(parentPath)
        } catch (copyErr: Throwable) {
            deleteRegularFileNoFollow(backupPath)
            deleteRegularFileNoFollow(stagedPath)
            throw IllegalStateException("Failed to stage durable backup copy of existing ${entry.filename}", copyErr)
        }
    }

    fun restoreBackupToFinalOnFailure() {
        if (hadExisting &&
            !Files.isSymbolicLink(backupPath) &&
            Files.isRegularFile(backupPath, LinkOption.NOFOLLOW_LINKS)
        ) {
            check(!Files.isSymbolicLink(finalPath)) {
                "Refusing rollback over symbolic link at ${finalPath.fileName}"
            }
            if (Files.exists(finalPath, LinkOption.NOFOLLOW_LINKS)) {
                check(!Files.isSameFile(finalPath, backupPath)) {
                    "Refusing rollback from aliased backup path ${backupPath.fileName}"
                }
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
            deleteRegularFileNoFollow(backupPath)
            deleteRegularFileNoFollow(stagedPath)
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
            if (hadExisting && Files.exists(backupPath, LinkOption.NOFOLLOW_LINKS)) {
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
            if (hadExisting &&
                !Files.isSymbolicLink(backupPath) &&
                Files.isRegularFile(backupPath, LinkOption.NOFOLLOW_LINKS)
            ) {
                val liveIntact = !Files.isSymbolicLink(finalPath) &&
                    Files.isRegularFile(finalPath, LinkOption.NOFOLLOW_LINKS) &&
                    Files.size(finalPath) == Files.size(backupPath) &&
                    computeFileSha256Hex(finalPath).equals(computeFileSha256Hex(backupPath), ignoreCase = true)
                if (liveIntact) {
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
        if (hadExisting &&
            !Files.isSymbolicLink(backupPath) &&
            Files.isRegularFile(backupPath, LinkOption.NOFOLLOW_LINKS)
        ) {
            val liveIntact = !Files.isSymbolicLink(finalPath) &&
                Files.isRegularFile(finalPath, LinkOption.NOFOLLOW_LINKS) &&
                Files.size(finalPath) == Files.size(backupPath) &&
                computeFileSha256Hex(finalPath).equals(computeFileSha256Hex(backupPath), ignoreCase = true)
            if (liveIntact) {
                deleteRegularFileNoFollow(backupPath)
            } else {
                restoreBackupToFinalOnFailure()
            }
        }
        throw t
    }

    // Re-verify regular file, exact expectedSizeBytes, and SHA-256 over the relocated destination file (`P0 #3` & `P1 #7`),
    // keeping `backupPath` intact on disk until `relocatedSha256Hex.equals(expected, ignoreCase = true)` succeeds!
    if (Files.isSymbolicLink(finalPath) || !Files.isRegularFile(finalPath, LinkOption.NOFOLLOW_LINKS)) {
        if (!Files.isSymbolicLink(finalPath)) {
            deleteRegularFileNoFollow(finalPath)
            restoreBackupToFinalOnFailure()
        }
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
    val relocatedSha256Hex = computeFileSha256Hex(finalPath)
    if (!relocatedSha256Hex.equals(expected, ignoreCase = true)) {
        deleteRegularFileNoFollow(finalPath)
        restoreBackupToFinalOnFailure()
        return@withLock ModelDownloadState.Failed(
            "Post-relocation SHA-256 verification failed on destination ${entry.filename}; file rejected and prior model restored."
        )
    }

    if (hadExisting && !Files.isSymbolicLink(backupPath)) {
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
    transferPolicyController: AirGapTransferPolicyController = AirGapTransferPolicyController.global
) {
    val context = LocalContext.current
    val view = LocalView.current
    val scope = rememberCoroutineScope()
    val states = remember { mutableStateMapOf<String, ModelDownloadState>() }
    var selectedRecipeId by remember { mutableStateOf("balanced-builder") }
    var showLanPairingSheet by remember { mutableStateOf(false) }
    var pairingUriInput by remember { mutableStateOf("") }
    var pairingStatusMessage by remember { mutableStateOf<String?>(null) }
    var isPairingInFlight by remember { mutableStateOf(false) }
    var localPairedEndpoint by remember(pairedEndpoint) { mutableStateOf(pairedEndpoint) }
    var recipeHintMessage by remember { mutableStateOf<String?>(null) }

    // P0 #2: Authoritatively synchronize both AirGapNetworkController and AirGapTransferPolicyController.
    LaunchedEffect(airGapHardLock) {
        if (airGapHardLock) {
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
        } else {
            networkController.unlockPrivateLanWindow()
            transferPolicyController.setAirGapMode(hardLock = false, allowDownloadsOrLan = true)
        }
    }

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
            val modelsDirPath = modelsDir.toPath()
            AllPinnedModelCatalog.filter { it.downloadUrl.isNotBlank() }.associate { entry ->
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
                    else -> ModelDownloadState.NotInstalled
                }
                entry.id to nextState
            }
        }
        states.putAll(scanned)
    }

    val compatById = remember(compatibilityReport) {
        compatibilityReport?.models?.associateBy { it.modelId }.orEmpty()
    }
    val effectivePairedEndpoint = pairedEndpoint ?: localPairedEndpoint

    fun launchControlledModelDownload(entry: AndroidModelCatalogEntry) {
        scope.launch {
            downloadResumableSha256(
                entry = entry,
                modelsDir = modelsDir,
                networkController = networkController,
                transferPolicyController = transferPolicyController
            ) { next ->
                states[entry.id] = next
                if (next is ModelDownloadState.Installed && next.verified) {
                    SelfwareHaptics.milestoneVerified(view)
                    onModelsChanged()
                }
            }
        }
    }

    Column(
        modifier = modifier
            .imePadding()
            .verticalScroll(rememberScrollState())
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
            val fits = recipe.isLanOffload || totalRamGiB >= (recipe.minRamGiB - 0.8)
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
                            if (airGapHardLock) {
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
                            recipe.modelIds.forEach { modelId ->
                                val catalogEntry = DefaultAndroidModelCohort.firstOrNull { it.id == modelId }
                                val current = states[modelId] ?: ModelDownloadState.NotInstalled
                                val compat = compatById[modelId]
                                if (catalogEntry != null &&
                                    current is ModelDownloadState.NotInstalled &&
                                    compat?.status != ModelCompatibilityStatus.INCOMPATIBLE
                                ) {
                                    launchControlledModelDownload(catalogEntry)
                                }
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
            val effectiveLocked = airGapHardLock || transferPolicyController.isHardLocked || networkController.isHardLocked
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
                        onLaunchDownload = { launchControlledModelDownload(entry) },
                        onBlockedFailure = { reason ->
                            SelfwareHaptics.milestoneGuardrail(view)
                            states[entry.id] = ModelDownloadState.Failed(reason)
                        }
                    )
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
                val totalRamMb = metrics?.totalRamMb ?: (memInfo.totalMem / (1024L * 1024L))
                val availRamMb = metrics?.availableRamMb ?: (memInfo.availMem / (1024L * 1024L))
                val thermal = metrics?.thermalState ?: "nominal"
                val socLabel = metrics?.soc ?: android.os.Build.HARDWARE ?: "unknown"
                val accelLabel = metrics?.accelerators?.takeIf { it.isNotEmpty() }?.joinToString(", ") ?: "aarch64"
                Text(
                    text = "Total RAM: $totalRamMb MiB · Available RAM: $availRamMb MiB · Free Storage (StatFs): $liveFreeStorageMb MiB",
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
            val effectiveLocked = airGapHardLock || transferPolicyController.isHardLocked || networkController.isHardLocked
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
                            onLaunchDownload = { launchControlledModelDownload(entry) },
                            onBlockedFailure = { reason ->
                                SelfwareHaptics.milestoneGuardrail(view)
                                states[entry.id] = ModelDownloadState.Failed(reason)
                            }
                        )
                    }
                }
            }
        }
    }

    // Pass C: Pair Desktop LAN Node Sheet (governed by AirGapNetworkController + AirGapTransferPolicyController + P0 #4 validator)
    if (showLanPairingSheet) {
        val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = false)
        ModalBottomSheet(
            onDismissRequest = { showLanPairingSheet = false },
            sheetState = sheetState,
            containerColor = SelfwareColors.Panel,
            contentColor = SelfwareColors.TextPrimary
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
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

@Composable
private fun ModelDownloadActionArea(
    entry: AndroidModelCatalogEntry,
    state: ModelDownloadState,
    effectiveLocked: Boolean,
    compat: ModelCompatibilityEntry?,
    downloadBlocked: Boolean,
    modelsDir: File,
    onLaunchDownload: () -> Unit,
    onBlockedFailure: (String) -> Unit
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
                val partFile = File(modelsDir, "${entry.filename}.part")
                val finalFile = File(modelsDir, entry.filename)
                if (Files.isSymbolicLink(partFile.toPath()) || Files.isSymbolicLink(finalFile.toPath())) {
                    emitDownloadState(ModelDownloadState.Failed("Refusing symbolic link at ${entry.filename}."), onState)
                    return@executeTransfer
                }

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
                emitDownloadState(outcome, onState)
            }
        } catch (cancelled: CancellationException) {
            emitDownloadState(ModelDownloadState.Failed("Aborted by Air-Gap Hard Lock."), onState)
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
            urlForOutcome: String = entry.downloadUrl,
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
            onRecordNetworkOutcome?.invoke(
                design.selfware.substrate.bridge.NetworkSocketOutcome(
                    purpose = "verified_model_download",
                    url = urlForOutcome,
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
                    txAccountingBasis = basis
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
                        urlForOutcome = entry.downloadUrl,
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
                                urlForOutcome = currentTargetUrl.toString(),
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
                                    urlForOutcome = currentTargetUrl.toString(),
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
                        val code = opened.responseCode
                        estimatedHeaderTx += estimateHttpRequestTxBytes(
                            method = "GET",
                            url = currentTargetUrl,
                            headers = hopHeaders
                        )
                        if (code in 300..399) {
                            val location = opened.getHeaderField("Location")
                            runCatching { opened.disconnect() }
                            conn = null
                            if (code !in AirGapNetworkController.VALIDATED_HF_REDIRECT_STATUS_CODES ||
                                location.isNullOrBlank() ||
                                hops >= effectiveMaxHops
                            ) {
                                emitSingleOutcome(
                                    urlForOutcome = currentTargetUrl.toString(),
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
                                    urlForOutcome = location,
                                    statusCode = code,
                                    blocked = true,
                                    blockReason = "malformed_redirect_location"
                                )
                                throw AirGapNetworkException.RedirectBlocked(code)
                            }
                            if (!AirGapNetworkController.isAllowedHuggingFaceCdnRedirectUrl(resolvedRedirect)) {
                                emitSingleOutcome(
                                    urlForOutcome = resolvedRedirect,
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
                            urlForOutcome = currentTargetUrl.toString(),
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
                        urlForOutcome = currentTargetUrl.toString(),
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
            emitSingleOutcome(
                blocked = true,
                blockReason = "cancelled_by_hard_lock",
                hardLockedFlag = true
            )
            emitDownloadState(ModelDownloadState.Failed("Aborted by Air-Gap Hard Lock."), onState)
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

private fun computeFileSha256Hex(path: Path): String {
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
