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
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import design.selfware.substrate.bridge.AirGapNetworkController
import design.selfware.substrate.bridge.InferenceMode
import design.selfware.substrate.bridge.LoadedModelsReport
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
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

    // Clean up any abandoned same-directory temporary install siblings from an interrupted install.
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
        // Destination is healthy and complete; clean up stale .bak residue left before crash.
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
): ModelDownloadState {
    val partPath = partFile.toPath()
    val finalPath = finalFile.toPath()
    val parentDir = finalFile.parentFile ?: finalFile.absoluteFile.parentFile
        ?: return ModelDownloadState.Failed("Missing parent directory for ${entry.filename}.")
    val parentPath = parentDir.toPath()
    val partParentPath = (partFile.parentFile ?: partFile.absoluteFile.parentFile)?.toPath()

    // Refuse symlinks on parent directories, .part source, or final destination BEFORE reading, deleting, or moving.
    if (Files.isSymbolicLink(parentPath) ||
        (partParentPath != null && Files.isSymbolicLink(partParentPath)) ||
        Files.isSymbolicLink(partPath) ||
        Files.isSymbolicLink(finalPath)
    ) {
        return ModelDownloadState.Failed("Refusing symbolic link in model install path for ${entry.filename}.")
    }
    if (!Files.isRegularFile(partPath, LinkOption.NOFOLLOW_LINKS)) {
        return ModelDownloadState.Failed("Downloaded part file is missing or not a regular file.")
    }
    if (Files.exists(finalPath, LinkOption.NOFOLLOW_LINKS) &&
        !Files.isRegularFile(finalPath, LinkOption.NOFOLLOW_LINKS)
    ) {
        return ModelDownloadState.Failed("Destination path for ${entry.filename} is not a regular file.")
    }

    val expected = entry.expectedSha256.trim()
    if (expected.isEmpty()) {
        deleteRegularFileNoFollow(partPath)
        return ModelDownloadState.Failed("Missing pinned expected SHA-256.")
    }
    val digestHex = computeFileSha256Hex(partPath)
    if (!digestHex.equals(expected, ignoreCase = true)) {
        deleteRegularFileNoFollow(partPath)
        return ModelDownloadState.Failed("SHA-256 mismatch: file rejected and deleted.")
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
                check(!Files.isSymbolicLink(finalPath)) {
                    "Refusing rollback over symbolic link at ${finalPath.fileName}"
                }
                val liveIntact = Files.isRegularFile(finalPath, LinkOption.NOFOLLOW_LINKS) &&
                    Files.size(finalPath) == Files.size(backupPath)
                if (liveIntact) {
                    deleteRegularFileNoFollow(backupPath)
                } else {
                    if (Files.exists(finalPath, LinkOption.NOFOLLOW_LINKS)) {
                        check(!Files.isSameFile(finalPath, backupPath)) {
                            "Refusing rollback from aliased backup path ${backupPath.fileName}"
                        }
                    }
                    fsyncRegularFile(backupPath)
                    Files.move(
                        backupPath,
                        finalPath,
                        StandardCopyOption.REPLACE_EXISTING,
                        StandardCopyOption.ATOMIC_MOVE
                    )
                }
                fsyncDirectoryBestEffort(parentPath)
            }
            deleteRegularFileNoFollow(stagedPath)
            throw t
        }

        deleteRegularFileNoFollow(stagedPath)
        fsyncDirectoryBestEffort(parentPath)
        if (hadExisting && !Files.isSymbolicLink(backupPath)) {
            Files.deleteIfExists(backupPath)
            fsyncDirectoryBestEffort(parentPath)
        }
    } catch (t: Throwable) {
        deleteRegularFileNoFollow(stagedPath)
        throw t
    }

    return ModelDownloadState.Installed(digestHex, true)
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
 * Tappable zero-key hardware-fit recipe card (`selfware boot --cards` style).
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
        subtitle = "Pair Mac/Linux workstation over RFC-1918 LAN",
        footprint = "0 MiB phone RAM · LAN",
        minRamGiB = 0,
        modelIds = emptyList(),
        isLanOffload = true
    )
)

/**
 * Android Model Manager displaying measured `ActivityManager.MemoryInfo` fit badges,
 * Zero-Key Boot Recipe Cards, Desktop LAN pairing sheet, and a user-initiated,
 * resumable, SHA-256 verified local GGUF installer.
 * Downloads are strictly refused whenever `airGapHardLock == true`.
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
    pairedEndpoint: String? = null,
    onPairDesktopUri: ((String) -> Result<String>)? = null,
    onPairDesktopUriSuspend: (suspend (String) -> Result<String>)? = null,
    networkController: AirGapNetworkController = AirGapNetworkController.shared,
    onModelsChanged: () -> Unit = {},
    modifier: Modifier = Modifier
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val states = remember { mutableStateMapOf<String, ModelDownloadState>() }
    var selectedRecipeId by remember { mutableStateOf("balanced-builder") }
    var showLanPairingSheet by remember { mutableStateOf(false) }
    var pairingUriInput by remember { mutableStateOf("") }
    var pairingStatusMessage by remember { mutableStateOf<String?>(null) }
    var isPairingInFlight by remember { mutableStateOf(false) }
    var recipeHintMessage by remember { mutableStateOf<String?>(null) }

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
            val modelsDirPath = modelsDir.toPath()
            DefaultAndroidModelCohort.associate { entry ->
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

    val view = LocalView.current

    Column(
        modifier = modifier
            .verticalScroll(rememberScrollState())
            .padding(SelfwareMetrics.ScreenPadding),
        verticalArrangement = Arrangement.spacedBy(SelfwareMetrics.SectionSpacing)
    ) {
        // 1. Endpoint & Hardware Telemetry Pill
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
                        "ENDPOINT & HARDWARE",
                        style = SelfwareTypography.SectionLabel,
                        color = SelfwareColors.TextMuted,
                        modifier = Modifier.align(Alignment.CenterVertically)
                    )
                    HonestStatusBadge(
                        label = when {
                            pairedEndpoint != null -> "LAN PAIRED"
                            airGapHardLock -> "AIR-GAP LOCAL"
                            else -> "LOCAL READY"
                        },
                        level = when {
                            pairedEndpoint != null -> HonestStatusLevel.VERIFIED
                            airGapHardLock -> HonestStatusLevel.INFO
                            else -> HonestStatusLevel.PARTIAL
                        }
                    )
                    HonestStatusBadge(tierLabel, tierLevel)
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
                        level = if (runtimeMode == InferenceMode.NEURAL_LIVE) HonestStatusLevel.VERIFIED else HonestStatusLevel.PARTIAL
                    )
                    Text(
                        text = String.format(Locale.US, "RAM %.2f / %.2f GiB", availRamGiB, totalRamGiB),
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

                if (pairedEndpoint != null) {
                    Text(
                        text = "Desktop LAN · $pairedEndpoint",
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

        // 2. Zero-Key Boot Recipe Cards (`selfware boot --cards` style)
        Text(
            "ZERO-KEY RECIPES (BOOT --CARDS)",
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
                        if (recipe.isLanOffload) {
                            showLanPairingSheet = true
                        } else if (airGapHardLock) {
                            recipeHintMessage = "Selected ${recipe.title}. Air-Gap Hard Lock blocks network download — unlock in Privacy or sideload GGUF."
                        } else {
                            recipe.modelIds.forEach { modelId ->
                                val catalogEntry = DefaultAndroidModelCohort.firstOrNull { it.id == modelId }
                                val current = states[modelId] ?: ModelDownloadState.NotInstalled
                                if (catalogEntry != null && current is ModelDownloadState.NotInstalled) {
                                    scope.launch {
                                        downloadResumableSha256(catalogEntry, modelsDir, networkController) { next ->
                                            states[catalogEntry.id] = next
                                            if (next is ModelDownloadState.Installed && next.verified) {
                                                SelfwareHaptics.milestoneVerified(view)
                                                onModelsChanged()
                                            }
                                        }
                                    }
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
                                recipe.isLanOffload && pairedEndpoint != null -> "PAIRED"
                                recipe.isLanOffload -> "PAIR"
                                fits -> "FIT"
                                else -> "TIGHT"
                            },
                            level = when {
                                recipe.isLanOffload && pairedEndpoint != null -> HonestStatusLevel.VERIFIED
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
                color = SelfwareColors.StatusPartial
            )
        }

        // 3. Verified GGUF Cohort
        Text(
            "VERIFIED GGUF COHORT",
            style = SelfwareTypography.SectionLabel,
            color = SelfwareColors.TextMuted
        )

        DefaultAndroidModelCohort.forEach { entry ->
            val state = states[entry.id] ?: ModelDownloadState.NotInstalled
            val fits = totalRamGiB >= (entry.minRamGiB - 0.8)
            Card(
                colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
                border = BorderStroke(1.dp, SelfwareColors.Hairline),
                shape = RoundedCornerShape(SelfwareMetrics.CardRadius),
                modifier = Modifier.fillMaxWidth()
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
                            entry.displayName,
                            style = MaterialTheme.typography.titleMedium,
                            color = SelfwareColors.TextPrimary,
                            modifier = Modifier.align(Alignment.CenterVertically)
                        )
                        HonestStatusBadge(
                            if (fits) "FITS ${entry.minRamGiB}GB+" else "TIGHT RAM",
                            if (fits) HonestStatusLevel.VERIFIED else HonestStatusLevel.PARTIAL
                        )
                    }
                    Text(
                        entry.role,
                        style = MaterialTheme.typography.bodySmall,
                        color = SelfwareColors.TextSecondary
                    )

                    Text(
                        "${entry.quantization} · ~${formatBytes(entry.approxSizeBytes)}",
                        style = SelfwareTypography.MonoCode,
                        color = SelfwareColors.TextMuted
                    )

                    when (state) {
                        ModelDownloadState.NotInstalled -> {
                            Button(
                                onClick = {
                                    SelfwareHaptics.tap(view)
                                    if (airGapHardLock) {
                                        SelfwareHaptics.milestoneGuardrail(view)
                                        states[entry.id] = ModelDownloadState.Failed(
                                            "Blocked by Air-Gap Hard Lock. Unlock in Privacy tab or sideload GGUF."
                                        )
                                    } else {
                                        scope.launch {
                                            downloadResumableSha256(entry, modelsDir, networkController) { next ->
                                                states[entry.id] = next
                                                if (next is ModelDownloadState.Installed && next.verified) {
                                                    SelfwareHaptics.milestoneVerified(view)
                                                    onModelsChanged()
                                                }
                                            }
                                        }
                                    }
                                },
                                colors = ButtonDefaults.buttonColors(
                                    containerColor = if (airGapHardLock) SelfwareColors.PanelAlt else SelfwareColors.PhiAmber,
                                    contentColor = if (airGapHardLock) SelfwareColors.TextSecondary else SelfwareColors.Canvas
                                ),
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .m3TouchTarget()
                            ) {
                                Text(
                                    if (airGapHardLock) "Air-Gap Locked (Unlock to Download)" else "Download & Verify SHA-256",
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
                                text = String.format(Locale.US, "Downloading %.0f%% (Resumable)", state.progress * 100f),
                                style = SelfwareTypography.MonoCode,
                                color = SelfwareColors.TextSecondary
                            )
                        }

                        ModelDownloadState.VerifyingSha256 -> {
                            LinearProgressIndicator(modifier = Modifier.fillMaxWidth(), color = SelfwareColors.PhiGold)
                            Text(
                                "Verifying SHA-256…",
                                style = SelfwareTypography.MonoCode,
                                color = SelfwareColors.PhiGold
                            )
                        }

                        is ModelDownloadState.Installed -> {
                            val isVerified = isInstalledModelVerified(entry.expectedSha256, state)
                            HonestStatusBadge(
                                if (isVerified) "INSTALLED · SHA-256 VERIFIED" else "SHA-256 CHECK REQUIRED",
                                if (isVerified) HonestStatusLevel.VERIFIED else HonestStatusLevel.PARTIAL
                            )
                            Text(
                                "sha256: ${state.sha256Hex.take(32)}…",
                                style = SelfwareTypography.MonoCode,
                                color = SelfwareColors.TextMuted
                            )
                        }

                        is ModelDownloadState.Failed -> {
                            Text(state.reason, style = MaterialTheme.typography.bodyLarge, color = SelfwareColors.StatusBlocked)
                            OutlinedButton(
                                onClick = {
                                    SelfwareHaptics.tap(view)
                                    if (!airGapHardLock) {
                                        scope.launch {
                                            downloadResumableSha256(entry, modelsDir, networkController) { next ->
                                                states[entry.id] = next
                                                if (next is ModelDownloadState.Installed && next.verified) {
                                                    SelfwareHaptics.milestoneVerified(view)
                                                    onModelsChanged()
                                                }
                                            }
                                        }
                                    }
                                },
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .m3TouchTarget()
                            ) {
                                Text("Retry / Resume", style = MaterialTheme.typography.labelLarge)
                            }
                        }
                    }
                }
            }
        }
    }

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
                    "PAIR DESKTOP LAN NODE",
                    style = SelfwareTypography.SectionLabel,
                    color = SelfwareColors.TextMuted
                )
                Text(
                    "Paste a selfware://mesh/pair?... URI from your desktop Selfware server (RFC-1918 / Tailscale LAN only).",
                    style = MaterialTheme.typography.bodySmall,
                    color = SelfwareColors.TextSecondary
                )
                OutlinedTextField(
                    value = pairingUriInput,
                    onValueChange = { pairingUriInput = it },
                    placeholder = {
                        Text(
                            "selfware://mesh/pair?v=1&endpoint=…",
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
                        color = SelfwareColors.StatusPartial
                    )
                }
                Button(
                    onClick = {
                        SelfwareHaptics.tap(view)
                        val trimmedUri = pairingUriInput.trim()
                        val asyncHandler = onPairDesktopUriSuspend
                        val syncHandler = onPairDesktopUri
                        when {
                            airGapHardLock -> {
                                SelfwareHaptics.milestoneGuardrail(view)
                                pairingStatusMessage = "Blocked by Air-Gap Hard Lock. Enable Sovereign LAN Pairing in Privacy tab first."
                            }
                            asyncHandler != null -> {
                                isPairingInFlight = true
                                pairingStatusMessage = "Enrolling StrongBox/TEE P-256 key & posting /api/mesh/pair…"
                                scope.launch {
                                    val result = runCatching { asyncHandler(trimmedUri) }
                                        .getOrElse { Result.failure(it) }
                                    isPairingInFlight = false
                                    result.onSuccess { summary ->
                                        SelfwareHaptics.milestoneVerified(view)
                                        pairingStatusMessage = summary
                                        showLanPairingSheet = false
                                    }.onFailure { err ->
                                        SelfwareHaptics.milestoneGuardrail(view)
                                        pairingStatusMessage = err.message ?: "Desktop LAN pairing rejected."
                                    }
                                }
                            }
                            syncHandler != null -> {
                                val result = syncHandler(trimmedUri)
                                result.onSuccess { summary ->
                                    SelfwareHaptics.milestoneVerified(view)
                                    pairingStatusMessage = summary
                                    showLanPairingSheet = false
                                }.onFailure { err ->
                                    SelfwareHaptics.milestoneGuardrail(view)
                                    pairingStatusMessage = err.message ?: "Invalid LAN pairing URI."
                                }
                            }
                            else -> {
                                pairingStatusMessage = "Pairing handler unavailable."
                            }
                        }
                    },
                    enabled = pairingUriInput.isNotBlank() && !isPairingInFlight,
                    colors = ButtonDefaults.buttonColors(
                        containerColor = SelfwareColors.PhiAmber,
                        contentColor = SelfwareColors.Canvas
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
    networkController: AirGapNetworkController = AirGapNetworkController.shared,
    onState: (ModelDownloadState) -> Unit
) = withContext(Dispatchers.IO) {
    try {
        if (entry.expectedSha256.trim().isEmpty()) {
            emitDownloadState(ModelDownloadState.Failed("Missing pinned expected SHA-256."), onState)
            return@withContext
        }
        val modelsDirPath = modelsDir.toPath()
        if (Files.isSymbolicLink(modelsDirPath)) {
            emitDownloadState(ModelDownloadState.Failed("Refusing symbolic link models directory."), onState)
            return@withContext
        }
        modelsDir.mkdirs()
        val partFile = File(modelsDir, "${entry.filename}.part")
        val finalFile = File(modelsDir, entry.filename)
        if (Files.isSymbolicLink(partFile.toPath()) || Files.isSymbolicLink(finalFile.toPath())) {
            emitDownloadState(ModelDownloadState.Failed("Refusing symbolic link at ${entry.filename}."), onState)
            return@withContext
        }

        networkController.downloadPinnedModelToFile(
            modelId = entry.id,
            downloadUrl = entry.downloadUrl,
            partFile = partFile,
            fallbackApproxBytes = entry.approxSizeBytes,
            allowControlledHuggingFaceCdnRedirect = true
        ) { written, totalExpected ->
            val ratio = (written.toFloat() / totalExpected.coerceAtLeast(1L).toFloat()).coerceIn(0f, 1f)
            onState(ModelDownloadState.Downloading(ratio))
        }

        emitDownloadState(ModelDownloadState.VerifyingSha256, onState)
        val outcome = verifyAndInstallDownloadedPartFile(entry, partFile, finalFile)
        emitDownloadState(outcome, onState)
    } catch (e: Exception) {
        emitDownloadState(ModelDownloadState.Failed(e.message ?: "Download failed"), onState)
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
