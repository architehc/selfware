package design.selfware.substrate.bridge

import android.content.ClipData
import android.content.ContentResolver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.hardware.Sensor
import android.hardware.SensorManager
import android.hardware.biometrics.BiometricManager
import android.net.Uri
import android.nfc.NfcAdapter
import android.os.Build
import android.speech.SpeechRecognizer
import androidx.core.content.FileProvider
import design.selfware.substrate.peripherals.AndroidPeripheralBridge
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.FileInputStream
import java.util.Locale

// MARK: - 1. Sovereign Workspace Share / Zip Bundle Guard & Android Share Intent Builder

/**
 * Typed fail-closed exceptions thrown by [WorkspaceSharePackage] and [buildAndroidShareIntent]
 * whenever a bundle violates `/exports/` sandbox isolation, secret-filename bans, DLP cleanliness,
 * or strict `0 B` cloud egress invariants.
 */
sealed class WorkspaceShareValidationException(
    val code: String,
    override val message: String
) : IllegalArgumentException(message) {
    class EmptyPath :
        WorkspaceShareValidationException("empty_path", "Workspace export bundle path cannot be empty.")

    class PathTraversal(path: String) :
        WorkspaceShareValidationException(
            "path_traversal",
            "Blocked unsafe path traversal or control sequence in export path: '$path'."
        )

    class OutsideExportsSandbox(path: String) :
        WorkspaceShareValidationException(
            "outside_exports_sandbox",
            "Blocked export outside sovereign /exports/ sandbox: '$path'."
        )

    class ForbiddenSecretFilename(name: String) :
        WorkspaceShareValidationException(
            "forbidden_secret_filename",
            "Blocked sensitive secret/credential filename from outbound share: '$name'."
        )

    class UnsupportedExtension(ext: String) :
        WorkspaceShareValidationException(
            "unsupported_extension",
            "Only signed .zip or .swzip workspace bundles may be shared (got '.$ext')."
        )

    class InvalidBundleSize(bytes: Long) :
        WorkspaceShareValidationException(
            "invalid_bundle_size",
            "Workspace bundle size ($bytes B) is empty or exceeds the 512 MiB share safety ceiling."
        )

    class DlpViolationBlocked(findings: Int) :
        WorkspaceShareValidationException(
            "dlp_violation_blocked",
            "Outbound share blocked by DLP policy: $findings finding(s) must be scrubbed first."
        )

    class NonZeroCloudEgressBlocked(bytes: Long) :
        WorkspaceShareValidationException(
            "non_zero_cloud_egress",
            "Sovereign local share requires 0 B cloud egress (observed $bytes B)."
        )

    class FileMissingOnDisk(path: String) :
        WorkspaceShareValidationException(
            "file_missing_on_disk",
            "Workspace bundle does not exist on disk: '$path'."
        )

    class InvalidZipSignature(path: String) :
        WorkspaceShareValidationException(
            "invalid_zip_signature",
            "File at '$path' does not start with a valid ZIP header (PK\\x03\\x04 / PK\\x05\\x06)."
        )
}

/**
 * Validated sovereign workspace `.zip` / `.swzip` bundle metadata and pre-share summary
 * (`0 B` Selfware cloud egress).
 */
data class WorkspaceSharePackage(
    val bundleFile: File,
    val workspaceId: String,
    val fileCount: Int,
    val byteSize: Long,
    val mlDsa65SignaturePrefix: String,
    val dlpClean: Boolean = true,
    val dlpFindingsCount: Int = 0,
    val cloudEgressBytes: Long = 0L
) {
    /** Honest pre-share DLP / zero-egress badge text (AGENTS.md Rule 3). */
    val sovereignBadgeLabel: String
        get() = when {
            dlpClean && dlpFindingsCount == 0 && cloudEgressBytes == 0L ->
                "DLP Clean · 0 B Cloud Egress"
            cloudEgressBytes > 0L ->
                "BLOCKED · $cloudEgressBytes B CLOUD EGRESS"
            else ->
                "DLP BLOCKED · ${maxOf(1, dlpFindingsCount)} FINDING(S)"
        }

    /** Honest ML-DSA-65 signature prefix summary. */
    val signatureSummaryLabel: String
        get() {
            val trimmed = mlDsa65SignaturePrefix.trim()
            return if (trimmed.isEmpty()) {
                "UNSIGNED (NO ML-DSA-65 ATTESTATION)"
            } else {
                "ML-DSA-65 · ${trimmed.take(16)}…"
            }
        }

    val formattedByteSize: String
        get() = formatByteCount(byteSize)

    val preShareSummaryText: String
        get() = "$workspaceId · $fileCount file${if (fileCount == 1) "" else "s"} · " +
            "$formattedByteSize · $signatureSummaryLabel · $sovereignBadgeLabel"

    val isReadyToShare: Boolean
        get() = dlpClean && dlpFindingsCount == 0 && cloudEgressBytes == 0L && byteSize > 0L

    val mimeType: String
        get() = "application/zip"

    companion object {
        const val MAX_ALLOWED_BUNDLE_BYTES: Long = 512L * 1024L * 1024L // 512 MiB
        val ALLOWED_EXTENSIONS: Set<String> = setOf("zip", "swzip")

        private val FORBIDDEN_EXACT_FILENAMES: Set<String> = setOf(
            "id_rsa",
            "id_ed25519",
            "id_ecdsa",
            "id_dsa",
            ".netrc",
            ".npmrc",
            ".pypirc",
            "credentials.json",
            "secrets.json",
            "secrets.yaml",
            "secrets.yml",
            "shadow",
            "passwd",
            "vault.key",
            "master.key"
        )

        private val FORBIDDEN_SECRET_SUBSTRINGS: List<String> = listOf(
            "swpq1",
            "swpqs1",
            "private_key",
            "secret_key",
            "seed_phrase",
            "mnemonic"
        )

        private val FORBIDDEN_SECRET_EXTENSIONS: Set<String> = setOf(
            "pem", "key", "p12", "pfx", "jks", "keystore", "kdbx", "swpq1", "swpqs1"
        )

        /**
         * Validates [rawPath] strictly against `/exports/` sandbox isolation, path traversal,
         * secret/credential filenames, `.zip`/`.swzip` extension allowlist, size bounds, DLP status,
         * and `0 B` cloud egress before constructing a [WorkspaceSharePackage].
         */
        @Throws(WorkspaceShareValidationException::class)
        fun createValidated(
            rawPath: String,
            workspaceId: String,
            fileCount: Int,
            byteSize: Long,
            mlDsa65SignaturePrefix: String,
            dlpClean: Boolean = true,
            dlpFindingsCount: Int = 0,
            cloudEgressBytes: Long = 0L,
            exportsRootDir: File? = null,
            requireExportsPathSegment: Boolean = true,
            verifyOnDiskZipHeader: Boolean = false
        ): WorkspaceSharePackage {
            val trimmed = rawPath.trim()
            if (trimmed.isEmpty()) {
                throw WorkspaceShareValidationException.EmptyPath()
            }
            if (containsUnsafePathSequence(trimmed)) {
                throw WorkspaceShareValidationException.PathTraversal(trimmed)
            }

            val rawFile = File(trimmed)
            val normalizedPath = rawFile.canonicalPathIfSafe()

            if (exportsRootDir != null) {
                val rootCanon = exportsRootDir.canonicalPathIfSafe().trimEnd('/') + "/"
                if (!normalizedPath.startsWith(rootCanon)) {
                    throw WorkspaceShareValidationException.OutsideExportsSandbox(normalizedPath)
                }
            } else if (requireExportsPathSegment) {
                val segments = normalizedPath.split('/').filter { it.isNotEmpty() }
                val parentSegments = if (segments.size > 1) segments.dropLast(1) else emptyList()
                if (parentSegments.none { it.equals("exports", ignoreCase = true) }) {
                    throw WorkspaceShareValidationException.OutsideExportsSandbox(normalizedPath)
                }
            }

            val filename = rawFile.name
            if (isForbiddenSecretFilename(filename)) {
                throw WorkspaceShareValidationException.ForbiddenSecretFilename(filename)
            }

            val ext = filename.substringAfterLast('.', missingDelimiterValue = "").lowercase(Locale.US)
            if (ext !in ALLOWED_EXTENSIONS) {
                throw WorkspaceShareValidationException.UnsupportedExtension(ext)
            }

            if (byteSize <= 0L || byteSize > MAX_ALLOWED_BUNDLE_BYTES) {
                throw WorkspaceShareValidationException.InvalidBundleSize(byteSize)
            }

            if (cloudEgressBytes != 0L) {
                throw WorkspaceShareValidationException.NonZeroCloudEgressBlocked(cloudEgressBytes)
            }

            if (!dlpClean || dlpFindingsCount != 0) {
                throw WorkspaceShareValidationException.DlpViolationBlocked(maxOf(1, dlpFindingsCount))
            }

            val resolvedFile = File(normalizedPath)
            if (verifyOnDiskZipHeader) {
                if (!resolvedFile.exists() || !resolvedFile.isFile) {
                    throw WorkspaceShareValidationException.FileMissingOnDisk(normalizedPath)
                }
                val header = ByteArray(4)
                val read = FileInputStream(resolvedFile).use { it.read(header) }
                val isLocal = read == 4 &&
                    header[0] == 0x50.toByte() &&
                    header[1] == 0x4B.toByte() &&
                    header[2] == 0x03.toByte() &&
                    header[3] == 0x04.toByte()
                val isEmptyZip = read == 4 &&
                    header[0] == 0x50.toByte() &&
                    header[1] == 0x4B.toByte() &&
                    header[2] == 0x05.toByte() &&
                    header[3] == 0x06.toByte()
                if (!isLocal && !isEmptyZip) {
                    throw WorkspaceShareValidationException.InvalidZipSignature(normalizedPath)
                }
            }

            val cleanWorkspaceId = workspaceId.trim().ifEmpty { "workspace" }
            return WorkspaceSharePackage(
                bundleFile = resolvedFile,
                workspaceId = cleanWorkspaceId,
                fileCount = fileCount.coerceAtLeast(0),
                byteSize = byteSize,
                mlDsa65SignaturePrefix = mlDsa65SignaturePrefix.trim(),
                dlpClean = dlpClean,
                dlpFindingsCount = dlpFindingsCount,
                cloudEgressBytes = cloudEgressBytes
            )
        }

        fun containsUnsafePathSequence(rawPath: String): Boolean {
            if (rawPath.isEmpty()) return true
            if (rawPath.indexOf('\u0000') >= 0 || rawPath.contains('\\')) return true
            val lower = rawPath.lowercase(Locale.US)
            if (lower.contains("%2e%2e") || lower.contains("%2f") || lower.contains("%5c") || lower.contains("%00")) {
                return true
            }
            for (ch in rawPath) {
                if (Character.isISOControl(ch)) return true
            }
            val segments = rawPath.split('/')
            for (seg in segments) {
                if (seg == "..") return true
            }
            return false
        }

        fun isForbiddenSecretFilename(filename: String): Boolean {
            val lower = filename.trim().lowercase(Locale.US)
            if (lower.isEmpty()) return true
            if (lower == ".env" || lower.startsWith(".env.") || lower.contains(".env.") || lower.endsWith(".env")) {
                return true
            }
            if (lower in FORBIDDEN_EXACT_FILENAMES) return true
            if (FORBIDDEN_SECRET_SUBSTRINGS.any { lower.contains(it) }) return true
            val ext = lower.substringAfterLast('.', missingDelimiterValue = "")
            return ext in FORBIDDEN_SECRET_EXTENSIONS
        }

        fun formatByteCount(bytes: Long): String {
            if (bytes < 1024L) return "$bytes B"
            val kb = bytes.toDouble() / 1024.0
            if (kb < 1024.0) return String.format(Locale.US, "%.1f KB", kb)
            val mb = kb / 1024.0
            if (mb < 1024.0) return String.format(Locale.US, "%.2f MB", mb)
            return String.format(Locale.US, "%.2f GB", mb / 1024.0)
        }

        private fun File.canonicalPathIfSafe(): String =
            runCatching { canonicalPath }.getOrElse { absolutePath }
    }
}

/**
 * Pure-Kotlin descriptor of the Android `Intent.ACTION_SEND` payload so JVM unit tests can assert
 * flags, MIME type, authority, and `/exports/` sandbox guardrails without Android framework mocks.
 */
data class AndroidShareIntentSpec(
    val action: String,
    val mimeType: String,
    val authority: String,
    val flags: Int,
    val subject: String,
    val textSummary: String,
    val bundleFile: File,
    val cloudEgressBytes: Long = 0L
)

/**
 * Re-validates [sharePackage] strictly against `/exports/` containment and secret-filename bans,
 * returning a pure-Kotlin [AndroidShareIntentSpec] with `Intent.FLAG_GRANT_READ_URI_PERMISSION`
 * (never `FLAG_GRANT_WRITE_URI_PERMISSION`).
 */
@Throws(WorkspaceShareValidationException::class)
fun buildAndroidShareIntentSpec(
    sharePackage: WorkspaceSharePackage,
    authority: String,
    exportsRootDir: File? = null,
    verifyOnDiskZipHeader: Boolean = false
): AndroidShareIntentSpec {
    // Defense-in-depth re-validation (AGENTS.md Rule 5: enforce on every share path)
    val revalidated = WorkspaceSharePackage.createValidated(
        rawPath = sharePackage.bundleFile.path,
        workspaceId = sharePackage.workspaceId,
        fileCount = sharePackage.fileCount,
        byteSize = sharePackage.byteSize,
        mlDsa65SignaturePrefix = sharePackage.mlDsa65SignaturePrefix,
        dlpClean = sharePackage.dlpClean,
        dlpFindingsCount = sharePackage.dlpFindingsCount,
        cloudEgressBytes = sharePackage.cloudEgressBytes,
        exportsRootDir = exportsRootDir,
        requireExportsPathSegment = true,
        verifyOnDiskZipHeader = verifyOnDiskZipHeader
    )
    return AndroidShareIntentSpec(
        action = Intent.ACTION_SEND,
        mimeType = revalidated.mimeType,
        authority = authority,
        flags = Intent.FLAG_GRANT_READ_URI_PERMISSION,
        subject = "Selfware Workspace Bundle: ${revalidated.workspaceId}",
        textSummary = revalidated.preShareSummaryText,
        bundleFile = revalidated.bundleFile,
        cloudEgressBytes = 0L
    )
}

/**
 * Builds a live Android [Intent] backed by [FileProvider.getUriForFile], `Intent.ACTION_SEND`,
 * and `Intent.FLAG_GRANT_READ_URI_PERMISSION`, strictly rejecting files outside `/exports/` or
 * with `.env`/secret names (`0 B` Selfware cloud egress).
 */
@Throws(WorkspaceShareValidationException::class)
fun buildAndroidShareIntent(
    context: Context,
    sharePackage: WorkspaceSharePackage,
    authority: String = "${context.packageName}.fileprovider",
    exportsRootDir: File? = null,
    verifyOnDiskZipHeader: Boolean = true,
    wrapInChooser: Boolean = true
): Intent {
    val spec = buildAndroidShareIntentSpec(
        sharePackage = sharePackage,
        authority = authority,
        exportsRootDir = exportsRootDir,
        verifyOnDiskZipHeader = verifyOnDiskZipHeader
    )
    val contentUri: Uri = FileProvider.getUriForFile(context, spec.authority, spec.bundleFile)
    val sendIntent = Intent(Intent.ACTION_SEND).apply {
        type = spec.mimeType
        putExtra(Intent.EXTRA_STREAM, contentUri)
        putExtra(Intent.EXTRA_SUBJECT, spec.subject)
        putExtra(Intent.EXTRA_TEXT, spec.textSummary)
        clipData = ClipData.newRawUri(spec.bundleFile.name, contentUri)
        addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    }
    return if (wrapInChooser) {
        Intent.createChooser(sendIntent, "Share Sovereign Workspace (0 B Cloud Egress)").apply {
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
    } else {
        sendIntent
    }
}

// MARK: - 2. Sovereign VFS Safe Viewer Router (Pure-Kotlin 3-Tier Mirror) + Android SAF Helper

enum class SovereignVfsSecurityTier(val wireName: String) {
    TIER_1_NATIVE_SOVEREIGN("tier1_native_sovereign"),
    TIER_2_EXTERNAL_WITH_EGRESS_WARNING("tier2_external_with_egress_warning"),
    TIER_3_HARD_BLOCKED("tier3_hard_blocked")
}

enum class SovereignVfsViewerKind(
    val wireName: String,
    val tier: SovereignVfsSecurityTier
) {
    CODE_DIFF_VIEWER("CodeDiffViewer", SovereignVfsSecurityTier.TIER_1_NATIVE_SOVEREIGN),
    CSV_TABLE_VIEWER("CsvTableViewer", SovereignVfsSecurityTier.TIER_1_NATIVE_SOVEREIGN),
    PDF_RENDERER_JS_DISABLED_VIEWER("PdfRendererJsDisabledViewer", SovereignVfsSecurityTier.TIER_1_NATIVE_SOVEREIGN),
    IMAGE_EXIF_SCRUB_VIEWER("ImageExifScrubViewer", SovereignVfsSecurityTier.TIER_1_NATIVE_SOVEREIGN),
    SAFE_ZIP_INSPECT_VIEWER("SafeZipInspectViewer", SovereignVfsSecurityTier.TIER_1_NATIVE_SOVEREIGN),
    AUDIO_OFFLINE_VIEWER("AudioOfflineViewer", SovereignVfsSecurityTier.TIER_1_NATIVE_SOVEREIGN),
    EXTERNAL_WITH_EGRESS_WARNING("ExternalWithEgressWarning", SovereignVfsSecurityTier.TIER_2_EXTERNAL_WITH_EGRESS_WARNING),
    HARD_BLOCKED("HardBlocked", SovereignVfsSecurityTier.TIER_3_HARD_BLOCKED)
}

data class SovereignVfsViewerDecision(
    val requestedPath: String,
    val normalizedFilename: String,
    val fileExtension: String,
    val viewer: SovereignVfsViewerKind,
    val tier: SovereignVfsSecurityTier = viewer.tier,
    val allowedInSandbox: Boolean,
    val requiresEgressWarning: Boolean,
    val javascriptDisabled: Boolean = true,
    val exifScrubRequired: Boolean = false,
    val blockedReason: String? = null,
    val securityNotice: String,
    val cloudEgressBytes: Long = 0L
)

/**
 * Pure-Kotlin 3-tier Sovereign VFS Safe Viewer Router mirroring iOS `SovereignVfsSafeViewerRouter`:
 * - Tier 1: Native in-process code/diff, CSV table, Android `PdfRenderer` (JS-disabled),
 *   EXIF-scrub image viewer, inspect-before-extract ZIP viewer, offline audio player.
 * - Tier 2: `EXTERNAL_WITH_EGRESS_WARNING` for Office documents (`.docx`/`.xlsx`/`.pptx`/etc.).
 * - Tier 3: `HARD_BLOCKED` for `.apk`/`.ipa`/`.sh`/`.exe`/`.html`/`.svg`/`.env`/secrets/`..` traversal.
 */
object SovereignVfsSafeViewerRouter {
    val CODE_DIFF_EXTENSIONS: Set<String> = setOf(
        "rs", "swift", "kt", "kts", "java", "py", "ts", "tsx", "js", "jsx", "mjs", "cjs",
        "c", "h", "cc", "cpp", "cxx", "hpp", "go", "rb", "toml", "yaml", "yml",
        "json", "jsonl", "md", "markdown", "txt", "log", "diff", "patch", "sql",
        "xml", "css", "scss", "gradle", "cmake", "proto", "graphql", "ini", "cfg", "conf"
    )
    val CSV_TABLE_EXTENSIONS: Set<String> = setOf("csv", "tsv")
    val PDF_EXTENSIONS: Set<String> = setOf("pdf")
    val IMAGE_EXIF_SCRUB_EXTENSIONS: Set<String> = setOf(
        "png", "jpg", "jpeg", "webp", "heic", "heif", "gif", "bmp", "tif", "tiff"
    )
    val SAFE_ZIP_EXTENSIONS: Set<String> = setOf("zip", "swzip")
    val AUDIO_OFFLINE_EXTENSIONS: Set<String> = setOf(
        "wav", "m4a", "mp3", "aac", "flac", "ogg", "opus", "caf", "aiff"
    )
    val OFFICE_EXTERNAL_WARNING_EXTENSIONS: Set<String> = setOf(
        "docx", "doc", "xlsx", "xls", "pptx", "ppt",
        "odt", "ods", "odp", "rtf", "pages", "numbers", "key", "epub"
    )
    val HARD_BLOCKED_EXTENSIONS: Set<String> = setOf(
        // Installers & executables
        "apk", "aab", "dex", "ipa", "app", "dmg", "pkg", "exe", "dll", "msi", "msp",
        "bat", "cmd", "ps1", "vbs", "vbe", "com", "scr", "pif", "jar", "so", "dylib",
        "elf", "wasm", "bin", "run", "deb", "rpm", "mobileconfig", "provisionprofile",
        // Scripts
        "sh", "bash", "zsh", "fish", "csh", "ksh", "command", "applescript", "scpt",
        // Active web / scriptable documents
        "html", "htm", "xhtml", "mhtml", "mht", "svg", "svgz", "swf", "hta", "jsp", "php", "asp", "aspx",
        // Credentials & secret keys
        "env", "pem", "key", "p12", "pfx", "jks", "keystore", "kdbx", "swpq1", "swpqs1"
    )

    fun classify(rawPath: String): SovereignVfsViewerDecision {
        val trimmed = rawPath.trim()
        if (trimmed.isEmpty()) {
            return blocked(rawPath, "", "", "empty_path", "Blocked: empty VFS path.")
        }
        if (WorkspaceSharePackage.containsUnsafePathSequence(trimmed) ||
            trimmed.startsWith("/") ||
            trimmed.startsWith("~")
        ) {
            val fname = trimmed.substringAfterLast('/')
            val ext = fname.substringAfterLast('.', "").lowercase(Locale.US)
            return blocked(
                rawPath,
                fname,
                ext,
                "path_traversal_or_escape",
                "Hard-blocked: path traversal ('..'), absolute root, or control sequence detected."
            )
        }

        val segments = trimmed.split('/').filter { it.isNotEmpty() }
        for (seg in segments) {
            if (seg == "." || seg == "..") {
                val fname = segments.lastOrNull().orEmpty()
                return blocked(
                    rawPath,
                    fname,
                    fname.substringAfterLast('.', "").lowercase(Locale.US),
                    "dot_segment_traversal",
                    "Hard-blocked: relative dot-segment navigation is prohibited in Sovereign VFS."
                )
            }
            if (WorkspaceSharePackage.isForbiddenSecretFilename(seg)) {
                return blocked(
                    rawPath,
                    seg,
                    seg.substringAfterLast('.', "").lowercase(Locale.US),
                    "secret_or_env_file",
                    "Hard-blocked: secret, credential, or .env file '$seg' cannot be opened in viewer."
                )
            }
        }

        val filename = segments.lastOrNull().orEmpty()
        val ext = filename.substringAfterLast('.', missingDelimiterValue = "").lowercase(Locale.US)

        if (ext in HARD_BLOCKED_EXTENSIONS) {
            return blocked(
                rawPath,
                filename,
                ext,
                "hard_blocked_extension_$ext",
                "Hard-blocked: '.$ext' files (executables, scripts, HTML/SVG, secrets) are prohibited."
            )
        }

        return when {
            ext in CODE_DIFF_EXTENSIONS -> SovereignVfsViewerDecision(
                requestedPath = rawPath,
                normalizedFilename = filename,
                fileExtension = ext,
                viewer = SovereignVfsViewerKind.CODE_DIFF_VIEWER,
                allowedInSandbox = true,
                requiresEgressWarning = false,
                javascriptDisabled = true,
                exifScrubRequired = false,
                securityNotice = "Tier 1 Native Code/Diff Viewer (read-only UTF-8 text, 0 B cloud egress)."
            )

            ext in CSV_TABLE_EXTENSIONS -> SovereignVfsViewerDecision(
                requestedPath = rawPath,
                normalizedFilename = filename,
                fileExtension = ext,
                viewer = SovereignVfsViewerKind.CSV_TABLE_VIEWER,
                allowedInSandbox = true,
                requiresEgressWarning = false,
                javascriptDisabled = true,
                exifScrubRequired = false,
                securityNotice = "Tier 1 Native CSV/TSV Table Viewer (formulas neutralized, 0 B cloud egress)."
            )

            ext in PDF_EXTENSIONS -> SovereignVfsViewerDecision(
                requestedPath = rawPath,
                normalizedFilename = filename,
                fileExtension = ext,
                viewer = SovereignVfsViewerKind.PDF_RENDERER_JS_DISABLED_VIEWER,
                allowedInSandbox = true,
                requiresEgressWarning = false,
                javascriptDisabled = true,
                exifScrubRequired = false,
                securityNotice = "Tier 1 Native Android PdfRenderer Viewer (bitmap rasterization only, JS disabled, 0 B egress)."
            )

            ext in IMAGE_EXIF_SCRUB_EXTENSIONS -> SovereignVfsViewerDecision(
                requestedPath = rawPath,
                normalizedFilename = filename,
                fileExtension = ext,
                viewer = SovereignVfsViewerKind.IMAGE_EXIF_SCRUB_VIEWER,
                allowedInSandbox = true,
                requiresEgressWarning = false,
                javascriptDisabled = true,
                exifScrubRequired = true,
                securityNotice = "Tier 1 Native Image Viewer with in-memory EXIF/GPS scrub (0 B egress)."
            )

            ext in SAFE_ZIP_EXTENSIONS -> SovereignVfsViewerDecision(
                requestedPath = rawPath,
                normalizedFilename = filename,
                fileExtension = ext,
                viewer = SovereignVfsViewerKind.SAFE_ZIP_INSPECT_VIEWER,
                allowedInSandbox = true,
                requiresEgressWarning = false,
                javascriptDisabled = true,
                exifScrubRequired = false,
                securityNotice = "Tier 1 Safe ZIP Inspect-Before-Extract Viewer (zip-slip & bomb guarded, 0 B egress)."
            )

            ext in AUDIO_OFFLINE_EXTENSIONS -> SovereignVfsViewerDecision(
                requestedPath = rawPath,
                normalizedFilename = filename,
                fileExtension = ext,
                viewer = SovereignVfsViewerKind.AUDIO_OFFLINE_VIEWER,
                allowedInSandbox = true,
                requiresEgressWarning = false,
                javascriptDisabled = true,
                exifScrubRequired = false,
                securityNotice = "Tier 1 Native Offline Audio Viewer (local MediaPlayer/AudioTrack only, 0 B egress)."
            )

            ext in OFFICE_EXTERNAL_WARNING_EXTENSIONS -> SovereignVfsViewerDecision(
                requestedPath = rawPath,
                normalizedFilename = filename,
                fileExtension = ext,
                viewer = SovereignVfsViewerKind.EXTERNAL_WITH_EGRESS_WARNING,
                allowedInSandbox = false,
                requiresEgressWarning = true,
                javascriptDisabled = true,
                exifScrubRequired = false,
                securityNotice = "Tier 2 External App Handoff: requires explicit egress warning before leaving sandbox."
            )

            else -> blocked(
                rawPath,
                filename,
                ext,
                if (ext.isEmpty()) "missing_extension" else "unknown_extension_$ext",
                "Hard-blocked (fail-closed): unrecognized file type '${if (ext.isEmpty()) "<none>" else ".$ext"}'."
            )
        }
    }

    private fun blocked(
        path: String,
        filename: String,
        ext: String,
        reason: String,
        notice: String
    ): SovereignVfsViewerDecision = SovereignVfsViewerDecision(
        requestedPath = path,
        normalizedFilename = filename,
        fileExtension = ext,
        viewer = SovereignVfsViewerKind.HARD_BLOCKED,
        allowedInSandbox = false,
        requiresEgressWarning = false,
        javascriptDisabled = true,
        exifScrubRequired = false,
        blockedReason = reason,
        securityNotice = notice,
        cloudEgressBytes = 0L
    )
}

/**
 * Android Storage Access Framework (SAF) read-only URI helper strictly scoping external picks
 * to `Intent.ACTION_OPEN_DOCUMENT` / `Intent.ACTION_OPEN_DOCUMENT_TREE` with read-only grants.
 */
object SovereignSafHelper {
    val DEFAULT_READONLY_MIME_TYPES: Array<String> = arrayOf(
        "text/plain",
        "text/markdown",
        "text/csv",
        "application/json",
        "application/pdf",
        "application/zip",
        "image/png",
        "image/jpeg",
        "image/webp",
        "audio/*"
    )

    /** Pure-Kotlin validation guaranteeing SAF URIs use `content://` and contain no traversal escapes. */
    fun validateReadOnlySafUri(uriString: String): Result<String> {
        val trimmed = uriString.trim()
        if (trimmed.isEmpty()) {
            return Result.failure(IllegalArgumentException("SAF URI cannot be empty."))
        }
        val lower = trimmed.lowercase(Locale.US)
        if (!lower.startsWith("content://")) {
            return Result.failure(
                IllegalArgumentException("SAF read-only helper strictly requires a content:// URI (got '$trimmed').")
            )
        }
        // Note: Android SAF document IDs legitimately percent-encode path separators (`%2F`, `%3A`),
        // so we allow `%2f` while strictly blocking traversal (`..`, `%2e%2e`), backslashes, and control chars.
        val hasControl = trimmed.any { Character.isISOControl(it) }
        val hasTraversal = trimmed.split('/').any { it == ".." } ||
            lower.contains("%2e%2e") ||
            lower.contains("..%2f") ||
            lower.contains("%2f..") ||
            trimmed.contains('\\') ||
            lower.contains("%5c") ||
            trimmed.indexOf('\u0000') >= 0 ||
            lower.contains("%00")
        if (hasControl || hasTraversal) {
            return Result.failure(
                IllegalArgumentException("SAF URI contains unsafe path traversal or control characters.")
            )
        }
        return Result.success(trimmed)
    }

    /** Creates a read-only `ACTION_OPEN_DOCUMENT` intent (never requests write permission). */
    fun buildReadOnlyOpenDocumentIntent(
        mimeTypes: Array<String> = DEFAULT_READONLY_MIME_TYPES,
        allowMultiple: Boolean = false
    ): Intent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
        addCategory(Intent.CATEGORY_OPENABLE)
        type = "*/*"
        if (mimeTypes.isNotEmpty()) {
            putExtra(Intent.EXTRA_MIME_TYPES, mimeTypes)
        }
        putExtra(Intent.EXTRA_ALLOW_MULTIPLE, allowMultiple)
        addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION)
    }

    /** Creates a read-only `ACTION_OPEN_DOCUMENT_TREE` intent (never requests write permission). */
    fun buildReadOnlyOpenDocumentTreeIntent(): Intent =
        Intent(Intent.ACTION_OPEN_DOCUMENT_TREE).apply {
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION)
        }

    /** Persists read-only SAF permission for a `content://` URI, rejecting non-content URIs. */
    fun takeReadOnlyPersistablePermission(
        contentResolver: ContentResolver,
        uri: Uri
    ): Result<Uri> {
        val validated = validateReadOnlySafUri(uri.toString())
        if (validated.isFailure) {
            return Result.failure(validated.exceptionOrNull()!!)
        }
        return runCatching {
            contentResolver.takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION)
            uri
        }
    }
}

// MARK: - 3. Live Android Substrate API Capability Probe (Canonical JSON Report)

data class AndroidOfflineSpeechProbeResult(
    val sdkInt: Int,
    val available: Boolean,
    val status: String,
    val cloudFallbackBlocked: Boolean = true
)

/**
 * Live passive capability probe across Android API floor (`>= 29`), on-device `SpeechRecognizer`
 * (honestly reporting `unavailable_os_floor` on API `< 31`), `AndroidLocalVisionFastOcr`,
 * `BiometricManager`, `NfcAdapter`, `Sensor.TYPE_PRESSURE`, `FEATURE_UWB`, and `FileProvider`
 * Share Sheet readiness (`0 B` cloud egress, AGENTS.md Rule 3).
 */
object AndroidSubstrateApiProbe {
    const val MINIMUM_SUPPORTED_API_LEVEL: Int = 29
    const val ON_DEVICE_SPEECH_MIN_API_LEVEL: Int = 31
    const val FEATURE_UWB_COMPAT: String = "android.hardware.uwb"

    /**
     * Pure-Kotlin evaluator so JVM unit tests verify exact honest status strings across API 29,
     * API 30 (`unavailable_os_floor`), and API 31+ (`available_on_device` / `unavailable_no_offline_pack`).
     */
    fun evaluateOfflineSpeechProbe(
        sdkInt: Int,
        onDeviceRecognitionAvailable: Boolean
    ): AndroidOfflineSpeechProbeResult = when {
        sdkInt < ON_DEVICE_SPEECH_MIN_API_LEVEL -> AndroidOfflineSpeechProbeResult(
            sdkInt = sdkInt,
            available = false,
            status = "unavailable_os_floor",
            cloudFallbackBlocked = true
        )

        onDeviceRecognitionAvailable -> AndroidOfflineSpeechProbeResult(
            sdkInt = sdkInt,
            available = true,
            status = "available_on_device",
            cloudFallbackBlocked = true
        )

        else -> AndroidOfflineSpeechProbeResult(
            sdkInt = sdkInt,
            available = false,
            status = "unavailable_no_offline_pack",
            cloudFallbackBlocked = true
        )
    }

    /** Runs all live passive Android runtime probes and returns a structured [JSONObject]. */
    fun probeLive(context: Context): JSONObject {
        val appContext = context.applicationContext ?: context
        val pm = runCatching { appContext.packageManager }.getOrNull()
        val sdkInt = Build.VERSION.SDK_INT

        // 1. OS floor (>= API 29)
        val osObj = JSONObject()
            .put("platform", "android")
            .put("sdk_int", sdkInt)
            .put("release", Build.VERSION.RELEASE ?: "unknown")
            .put("device_model", "${Build.MANUFACTURER} ${Build.MODEL}".trim())
            .put("minimum_required_api", MINIMUM_SUPPORTED_API_LEVEL)
            .put("meets_api29_floor", sdkInt >= MINIMUM_SUPPORTED_API_LEVEL)

        // 2. On-device SpeechRecognizer (honestly reports unavailable_os_floor on API < 31)
        val rawOnDeviceSpeech = if (sdkInt >= Build.VERSION_CODES.S) {
            runCatching { SpeechRecognizer.isOnDeviceRecognitionAvailable(appContext) }
                .getOrDefault(false)
        } else {
            false
        }
        val speechEval = evaluateOfflineSpeechProbe(sdkInt, rawOnDeviceSpeech)
        val speechObj = JSONObject()
            .put("available", speechEval.available)
            .put("status", speechEval.status)
            .put("min_required_api", ON_DEVICE_SPEECH_MIN_API_LEVEL)
            .put("cloud_fallback_blocked", speechEval.cloudFallbackBlocked)

        // 3. Local Vision Fast OCR (`AndroidLocalVisionFastOcr`)
        val visionObj = JSONObject()
            .put("available", true)
            .put("tier", AndroidLocalVisionFastOcr.TIER_FAST_OCR_LAYOUT)
            .put("status", "available_on_device")
            .put("cloud_egress_bytes", 0L)

        // 4. BiometricManager + StrongBox Keystore (verified KeyInfo probe + declared feature flag)
        val hasStrongBoxFeature = runCatching {
            pm?.hasSystemFeature(PackageManager.FEATURE_STRONGBOX_KEYSTORE) == true
        }.getOrDefault(false)
        val strongBoxVerified = AndroidPeripheralBridge.probeVerifiedStrongBoxKeystore(appContext)
        val hardwareKeystoreVerified = AndroidPeripheralBridge.probeVerifiedHardwareKeystore(appContext)
        val bioCode = runCatching {
            val bm = appContext.getSystemService(BiometricManager::class.java)
            if (bm == null) {
                BiometricManager.BIOMETRIC_ERROR_NO_HARDWARE
            } else if (sdkInt >= Build.VERSION_CODES.R) {
                bm.canAuthenticate(BiometricManager.Authenticators.BIOMETRIC_STRONG)
            } else {
                @Suppress("DEPRECATION")
                bm.canAuthenticate()
            }
        }.getOrDefault(BiometricManager.BIOMETRIC_ERROR_HW_UNAVAILABLE)

        val (bioAvailable, bioStatus) = when (bioCode) {
            BiometricManager.BIOMETRIC_SUCCESS -> true to "available"
            BiometricManager.BIOMETRIC_ERROR_NONE_ENROLLED -> false to "none_enrolled"
            BiometricManager.BIOMETRIC_ERROR_NO_HARDWARE -> false to "no_hardware"
            BiometricManager.BIOMETRIC_ERROR_HW_UNAVAILABLE -> false to "hardware_unavailable"
            BiometricManager.BIOMETRIC_ERROR_SECURITY_UPDATE_REQUIRED -> false to "security_update_required"
            else -> false to "unsupported"
        }
        val biometricsObj = JSONObject()
            .put("available", bioAvailable)
            .put("status", bioStatus)
            .put("biometric_code", bioCode)
            .put("strongbox_feature_declared", hasStrongBoxFeature)
            .put("strongbox_verified", strongBoxVerified)
            .put("hardware_keystore_verified", hardwareKeystoreVerified)

        // 5. NFC Adapter
        val hasNfcFeature = runCatching { pm?.hasSystemFeature(PackageManager.FEATURE_NFC) == true }.getOrDefault(false)
        val nfcAdapter = runCatching { NfcAdapter.getDefaultAdapter(appContext) }.getOrNull()
        val nfcEnabled = runCatching { nfcAdapter?.isEnabled == true }.getOrDefault(false)
        val nfcStatus = when {
            nfcAdapter == null && !hasNfcFeature -> "hardware_absent"
            nfcAdapter == null -> "adapter_unavailable"
            nfcEnabled -> "available_enabled"
            else -> "hardware_present_disabled"
        }
        val nfcObj = JSONObject()
            .put("available", nfcAdapter != null)
            .put("enabled", nfcEnabled)
            .put("feature_declared", hasNfcFeature)
            .put("status", nfcStatus)

        // 6. Barometer (`Sensor.TYPE_PRESSURE`)
        val sensorManager = runCatching { appContext.getSystemService(SensorManager::class.java) }.getOrNull()
        val pressureSensor = runCatching { sensorManager?.getDefaultSensor(Sensor.TYPE_PRESSURE) }.getOrNull()
        val barometerObj = JSONObject()
            .put("available", pressureSensor != null)
            .put("status", if (pressureSensor != null) "available" else "hardware_absent")
            .put("sensor_name", pressureSensor?.name ?: "")
            .put("vendor", pressureSensor?.vendor ?: "")

        // 7. Ultra-Wideband (`FEATURE_UWB`)
        val hasUwb = runCatching { pm?.hasSystemFeature(FEATURE_UWB_COMPAT) == true }.getOrDefault(false)
        val uwbObj = JSONObject()
            .put("available", hasUwb)
            .put("feature", FEATURE_UWB_COMPAT)
            .put("status", if (hasUwb) "available" else "hardware_absent")

        // 8. FileProvider & Android Share Sheet readiness
        val authority = "${appContext.packageName}.fileprovider"
        val providerRegistered = runCatching {
            if (pm == null) {
                false
            } else if (sdkInt >= Build.VERSION_CODES.TIRAMISU) {
                pm.resolveContentProvider(authority, PackageManager.ComponentInfoFlags.of(0L)) != null
            } else {
                @Suppress("DEPRECATION")
                pm.resolveContentProvider(authority, 0) != null
            }
        }.getOrDefault(false)
        val sendActivitiesCount = runCatching {
            val probeIntent = Intent(Intent.ACTION_SEND).apply { type = "application/zip" }
            if (pm == null) {
                0
            } else if (sdkInt >= Build.VERSION_CODES.TIRAMISU) {
                pm.queryIntentActivities(probeIntent, PackageManager.ResolveInfoFlags.of(0L)).size
            } else {
                @Suppress("DEPRECATION")
                pm.queryIntentActivities(probeIntent, 0).size
            }
        }.getOrDefault(0)
        val shareStatus = when {
            providerRegistered && sendActivitiesCount > 0 -> "ready_fileprovider_and_sharesheet"
            providerRegistered -> "ready_fileprovider_registered"
            else -> "fileprovider_not_registered"
        }
        val shareObj = JSONObject()
            .put("file_provider_registered", providerRegistered)
            .put("authority", authority)
            .put("share_sheet_handlers_count", sendActivitiesCount)
            .put("exports_sandbox_enforced", true)
            .put("saf_readonly_supported", true)
            .put("status", shareStatus)

        return JSONObject()
            .put("schema_version", 1)
            .put("probed_at_unix_ms", System.currentTimeMillis())
            .put("airgap_verified", false)
            .put("cloud_egress_bytes", 0L)
            .put("os", osObj)
            .put("offline_speech", speechObj)
            .put("local_vision_fast_ocr", visionObj)
            .put("biometrics", biometricsObj)
            .put("nfc", nfcObj)
            .put("barometer", barometerObj)
            .put("uwb", uwbObj)
            .put("file_provider_share_sheet", shareObj)
    }

    /** Produces deterministic sorted-key canonical JSON for telemetry and contract testing. */
    fun probeLiveCanonicalJson(context: Context): String = toCanonicalJsonString(probeLive(context))

    /** Recursively serializes a [JSONObject] with lexicographically sorted keys. */
    fun toCanonicalJsonString(obj: JSONObject): String {
        val sb = StringBuilder()
        appendCanonicalJson(obj, sb)
        return sb.toString()
    }

    private fun appendCanonicalJson(value: Any?, sb: StringBuilder) {
        when (value) {
            null, JSONObject.NULL -> sb.append("null")
            is JSONObject -> {
                sb.append('{')
                val keys = value.keys().asSequence().toList().sorted()
                keys.forEachIndexed { idx, key ->
                    if (idx > 0) sb.append(',')
                    sb.append(JSONObject.quote(key)).append(':')
                    appendCanonicalJson(value.opt(key), sb)
                }
                sb.append('}')
            }
            is JSONArray -> {
                sb.append('[')
                for (i in 0 until value.length()) {
                    if (i > 0) sb.append(',')
                    appendCanonicalJson(value.opt(i), sb)
                }
                sb.append(']')
            }
            is String -> sb.append(JSONObject.quote(value))
            is Boolean, is Number -> sb.append(value.toString())
            else -> sb.append(JSONObject.quote(value.toString()))
        }
    }
}
