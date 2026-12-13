package design.selfware.substrate

import androidx.compose.ui.graphics.Color
import design.selfware.substrate.bridge.AndroidLocalVisionFastOcr
import design.selfware.substrate.bridge.AndroidSubstrateApiProbe
import design.selfware.substrate.bridge.SovereignSafHelper
import design.selfware.substrate.bridge.SovereignVfsSafeViewerRouter
import design.selfware.substrate.bridge.SovereignVfsSecurityTier
import design.selfware.substrate.bridge.SovereignVfsViewerKind
import design.selfware.substrate.bridge.WorkspaceSharePackage
import design.selfware.substrate.bridge.WorkspaceShareValidationException
import design.selfware.substrate.bridge.buildAndroidShareIntentSpec
import design.selfware.substrate.ui.HonestStatusLevel
import design.selfware.substrate.ui.SafeAreaInsets
import design.selfware.substrate.ui.SelfwarePalette
import design.selfware.substrate.ui.ViewportMetrics
import design.selfware.substrate.ui.accessibleAccentInk
import design.selfware.substrate.ui.compositeColorOver
import design.selfware.substrate.ui.wcagContrastRatio
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File

/**
 * Fast JVM unit tests verifying:
 * 1. Sovereign VFS 3-tier Safe Viewer routing + path traversal / `.env` / executable blocking
 * 2. Workspace Share `.zip`/`.swzip` bundle validation + `/exports/` sandbox & secret-name guardrails
 * 3. Android SAF read-only URI validation
 * 4. `AndroidSubstrateApiProbe` API-floor honesty (`unavailable_os_floor` on API < 31) & canonical JSON
 * 5. WCAG 2.1 AA contrast math & Material 3 viewport / touch-target geometry invariants
 */
class WorkspaceShareVfsAndGuidelineUnitTest {

    @get:Rule
    val tempFolder = TemporaryFolder()

    // MARK: - 1. Sovereign VFS Safe Viewer 3-Tier Policy

    @Test
    fun vfsSafeViewerRoutesAllThreeTiersAndBlocksTraversalSecretsAndExecutables() {
        val tier1Cases = listOf(
            Triple("src/main.rs", SovereignVfsViewerKind.CODE_DIFF_VIEWER, false),
            Triple("app/MainActivity.kt", SovereignVfsViewerKind.CODE_DIFF_VIEWER, false),
            Triple("changes/0001.diff", SovereignVfsViewerKind.CODE_DIFF_VIEWER, false),
            Triple("docs/architecture.md", SovereignVfsViewerKind.CODE_DIFF_VIEWER, false),
            Triple("data/budget.csv", SovereignVfsViewerKind.CSV_TABLE_VIEWER, false),
            Triple("data/metrics.tsv", SovereignVfsViewerKind.CSV_TABLE_VIEWER, false),
            Triple("reports/clinical.pdf", SovereignVfsViewerKind.PDF_RENDERER_JS_DISABLED_VIEWER, false),
            Triple("receipts/coffee.png", SovereignVfsViewerKind.IMAGE_EXIF_SCRUB_VIEWER, true),
            Triple("photos/scan.JPG", SovereignVfsViewerKind.IMAGE_EXIF_SCRUB_VIEWER, true),
            Triple("photos/receipt.webp", SovereignVfsViewerKind.IMAGE_EXIF_SCRUB_VIEWER, true),
            Triple("exports/workspace.zip", SovereignVfsViewerKind.SAFE_ZIP_INSPECT_VIEWER, false),
            Triple("exports/signed.swzip", SovereignVfsViewerKind.SAFE_ZIP_INSPECT_VIEWER, false),
            Triple("voice/memo.m4a", SovereignVfsViewerKind.AUDIO_OFFLINE_VIEWER, false),
            Triple("voice/recording.wav", SovereignVfsViewerKind.AUDIO_OFFLINE_VIEWER, false)
        )

        for ((path, expectedViewer, expectedExifScrub) in tier1Cases) {
            val d = SovereignVfsSafeViewerRouter.classify(path)
            assertEquals("Viewer mismatch for '$path'", expectedViewer, d.viewer)
            assertEquals("Expected Tier 1 for '$path'", SovereignVfsSecurityTier.TIER_1_NATIVE_SOVEREIGN, d.tier)
            assertTrue("Tier 1 must stay in sandbox for '$path'", d.allowedInSandbox)
            assertFalse("Tier 1 must not need egress warning for '$path'", d.requiresEgressWarning)
            assertTrue("JavaScript must remain disabled for '$path'", d.javascriptDisabled)
            assertEquals("EXIF scrub mismatch for '$path'", expectedExifScrub, d.exifScrubRequired)
            assertNull("Tier 1 must have null blockedReason for '$path'", d.blockedReason)
            assertEquals(0L, d.cloudEgressBytes)
        }

        val tier2Cases = listOf(
            "docs/contract.docx",
            "finance/ledger.xlsx",
            "slides/pitch.pptx",
            "docs/letter.odt",
            "docs/memo.rtf"
        )
        for (path in tier2Cases) {
            val d = SovereignVfsSafeViewerRouter.classify(path)
            assertEquals("Expected EXTERNAL_WITH_EGRESS_WARNING for '$path'", SovereignVfsViewerKind.EXTERNAL_WITH_EGRESS_WARNING, d.viewer)
            assertEquals(SovereignVfsSecurityTier.TIER_2_EXTERNAL_WITH_EGRESS_WARNING, d.tier)
            assertFalse(d.allowedInSandbox)
            assertTrue(d.requiresEgressWarning)
            assertNull(d.blockedReason)
            assertEquals(0L, d.cloudEgressBytes)
        }

        val tier3BlockedCases = listOf(
            "builds/release.apk",
            "builds/bundle.aab",
            "builds/ios.ipa",
            "scripts/setup.sh",
            "scripts/run.bash",
            "tools/dropper.exe",
            "tools/native.dll",
            "web/index.html",
            "web/landing.htm",
            "icons/logo.svg",
            ".env",
            ".env.local",
            "config/.env.production",
            "keys/signing.pem",
            "keys/private.key",
            "keys/id_rsa",
            "keys/backup.swpq1",
            "../etc/passwd",
            "notes/../../secret.md",
            "notes/%2e%2e/secret.md",
            "/etc/shadow",
            "~/.ssh/id_ed25519",
            "sub\\..\\escape.md",
            "notes/null\u0000byte.md",
            "",
            "no_extension_file",
            "payload.weirdbin"
        )
        for (path in tier3BlockedCases) {
            val d = SovereignVfsSafeViewerRouter.classify(path)
            assertEquals("Expected HARD_BLOCKED for '$path'", SovereignVfsViewerKind.HARD_BLOCKED, d.viewer)
            assertEquals(SovereignVfsSecurityTier.TIER_3_HARD_BLOCKED, d.tier)
            assertFalse(d.allowedInSandbox)
            assertFalse(d.requiresEgressWarning)
            assertNotNull("Expected typed blockedReason for '$path'", d.blockedReason)
            assertEquals(0L, d.cloudEgressBytes)
        }
    }

    // MARK: - 2. WorkspaceSharePackage & Share Intent Guardrails

    @Test
    fun workspaceSharePackageValidatesExportsSandboxZipMagicAndBlocksViolations() {
        val root = tempFolder.newFolder("sandbox")
        val exportsDir = File(root, "exports").apply { mkdirs() }

        val validSwzip = File(exportsDir, "clinical_kit_v3.swzip")
        validSwzip.writeBytes(byteArrayOf(0x50, 0x4B, 0x03, 0x04) + ByteArray(2048) { 0x42 })

        val pkg = WorkspaceSharePackage.createValidated(
            rawPath = validSwzip.absolutePath,
            workspaceId = "clinical_kit",
            fileCount = 9,
            byteSize = validSwzip.length(),
            mlDsa65SignaturePrefix = "f0e1d2c3b4a596877869",
            dlpClean = true,
            dlpFindingsCount = 0,
            cloudEgressBytes = 0L,
            exportsRootDir = exportsDir,
            verifyOnDiskZipHeader = true
        )

        assertTrue(pkg.isReadyToShare)
        assertEquals("DLP Clean · 0 B Cloud Egress", pkg.sovereignBadgeLabel)
        assertEquals("ML-DSA-65 · f0e1d2c3b4a59687…", pkg.signatureSummaryLabel)
        assertTrue(pkg.preShareSummaryText.contains("9 files"))
        assertTrue(pkg.preShareSummaryText.contains("DLP Clean · 0 B Cloud Egress"))

        val spec = buildAndroidShareIntentSpec(
            sharePackage = pkg,
            authority = "design.selfware.substrate.fileprovider",
            exportsRootDir = exportsDir,
            verifyOnDiskZipHeader = true
        )
        assertEquals("application/zip", spec.mimeType)
        assertEquals("design.selfware.substrate.fileprovider", spec.authority)
        assertEquals(0L, spec.cloudEgressBytes)
        // FLAG_GRANT_READ_URI_PERMISSION == 0x1; FLAG_GRANT_WRITE_URI_PERMISSION == 0x2
        assertTrue((spec.flags and 0x1) != 0)
        assertEquals(0, spec.flags and 0x2)

        // Reject outside /exports/
        val outsideFile = File(root, "vault_leak.zip").apply {
            writeBytes(byteArrayOf(0x50, 0x4B, 0x03, 0x04))
        }
        assertThrowsValidation("outside_exports_sandbox") {
            WorkspaceSharePackage.createValidated(
                rawPath = outsideFile.absolutePath,
                workspaceId = "leak",
                fileCount = 1,
                byteSize = 4L,
                mlDsa65SignaturePrefix = "deadbeef",
                exportsRootDir = exportsDir
            )
        }

        // Reject path traversal
        assertThrowsValidation("path_traversal") {
            WorkspaceSharePackage.createValidated(
                rawPath = "${exportsDir.absolutePath}/../vault/secret.zip",
                workspaceId = "bad",
                fileCount = 1,
                byteSize = 512L,
                mlDsa65SignaturePrefix = "deadbeef"
            )
        }

        // Reject .env / secret filenames even when zipped
        assertThrowsValidation("forbidden_secret_filename") {
            WorkspaceSharePackage.createValidated(
                rawPath = File(exportsDir, ".env.prod.zip").absolutePath,
                workspaceId = "bad",
                fileCount = 1,
                byteSize = 512L,
                mlDsa65SignaturePrefix = "deadbeef",
                exportsRootDir = exportsDir
            )
        }

        assertThrowsValidation("forbidden_secret_filename") {
            WorkspaceSharePackage.createValidated(
                rawPath = File(exportsDir, "my_swpq1_backup.zip").absolutePath,
                workspaceId = "bad",
                fileCount = 1,
                byteSize = 512L,
                mlDsa65SignaturePrefix = "deadbeef",
                exportsRootDir = exportsDir
            )
        }

        // Reject unsupported extension
        assertThrowsValidation("unsupported_extension") {
            WorkspaceSharePackage.createValidated(
                rawPath = File(exportsDir, "install.apk").absolutePath,
                workspaceId = "bad",
                fileCount = 1,
                byteSize = 512L,
                mlDsa65SignaturePrefix = "deadbeef",
                exportsRootDir = exportsDir
            )
        }

        // Reject DLP-dirty package
        assertThrowsValidation("dlp_violation_blocked") {
            WorkspaceSharePackage.createValidated(
                rawPath = validSwzip.absolutePath,
                workspaceId = "dirty",
                fileCount = 3,
                byteSize = validSwzip.length(),
                mlDsa65SignaturePrefix = "deadbeef",
                dlpClean = false,
                dlpFindingsCount = 2,
                exportsRootDir = exportsDir
            )
        }

        // Reject non-zero cloud egress
        assertThrowsValidation("non_zero_cloud_egress") {
            WorkspaceSharePackage.createValidated(
                rawPath = validSwzip.absolutePath,
                workspaceId = "egress",
                fileCount = 3,
                byteSize = validSwzip.length(),
                mlDsa65SignaturePrefix = "deadbeef",
                cloudEgressBytes = 64L,
                exportsRootDir = exportsDir
            )
        }

        // Reject invalid ZIP magic signature
        val fakeZip = File(exportsDir, "spoofed.zip").apply { writeText("NOT_A_ZIP") }
        assertThrowsValidation("invalid_zip_signature") {
            WorkspaceSharePackage.createValidated(
                rawPath = fakeZip.absolutePath,
                workspaceId = "spoof",
                fileCount = 1,
                byteSize = fakeZip.length(),
                mlDsa65SignaturePrefix = "deadbeef",
                exportsRootDir = exportsDir,
                verifyOnDiskZipHeader = true
            )
        }
    }

    // MARK: - 3. SAF Read-Only URI Validation & AndroidSubstrateApiProbe Logic

    @Test
    fun safReadOnlyUriValidationAcceptsContentUrisAndRejectsFileOrNetworkUris() {
        assertTrue(
            SovereignSafHelper.validateReadOnlySafUri(
                "content://com.android.externalstorage.documents/document/primary%3ADocuments%2Fnotes.md"
            ).isSuccess
        )
        assertTrue(SovereignSafHelper.validateReadOnlySafUri("file:///data/data/design.selfware.substrate/vault").isFailure)
        assertTrue(SovereignSafHelper.validateReadOnlySafUri("https://example.com/file.pdf").isFailure)
        assertTrue(SovereignSafHelper.validateReadOnlySafUri("content://provider/../secret").isFailure)
        assertTrue(SovereignSafHelper.validateReadOnlySafUri("").isFailure)
    }

    @Test
    fun androidSubstrateApiProbeHonestyOnApiFloorAndCanonicalJsonOrdering() {
        // API 29 & 30 MUST honestly report `unavailable_os_floor` (never claim available!)
        val api29 = AndroidSubstrateApiProbe.evaluateOfflineSpeechProbe(sdkInt = 29, onDeviceRecognitionAvailable = true)
        assertFalse(api29.available)
        assertEquals("unavailable_os_floor", api29.status)
        assertTrue(api29.cloudFallbackBlocked)

        val api30 = AndroidSubstrateApiProbe.evaluateOfflineSpeechProbe(sdkInt = 30, onDeviceRecognitionAvailable = false)
        assertFalse(api30.available)
        assertEquals("unavailable_os_floor", api30.status)

        // API 31+ reports real pack status honestly
        val api31Ready = AndroidSubstrateApiProbe.evaluateOfflineSpeechProbe(sdkInt = 31, onDeviceRecognitionAvailable = true)
        assertTrue(api31Ready.available)
        assertEquals("available_on_device", api31Ready.status)

        val api35MissingPack = AndroidSubstrateApiProbe.evaluateOfflineSpeechProbe(sdkInt = 35, onDeviceRecognitionAvailable = false)
        assertFalse(api35MissingPack.available)
        assertEquals("unavailable_no_offline_pack", api35MissingPack.status)

        // Canonical sorted-key JSON determinism
        val obj = JSONObject()
            .put("zeta", 1)
            .put("alpha", JSONObject().put("b", true).put("a", "ok"))
        val canonical = AndroidSubstrateApiProbe.toCanonicalJsonString(obj)
        assertEquals("""{"alpha":{"a":"ok","b":true},"zeta":1}""", canonical)
    }

    // MARK: - 4. WCAG 2.1 AA Contrast Audit & Material 3 Geometry Checks

    @Test
    fun wcag21AaContrastAuditPassesForAllLightAndDarkPalettePairs() {
        val palettes = listOf("Light" to SelfwarePalette.Light, "Dark" to SelfwarePalette.Dark)
        for ((name, palette) in palettes) {
            val surfaces = listOf("canvas" to palette.canvas, "panel" to palette.panel, "panelAlt" to palette.panelAlt)
            for ((surfaceName, bg) in surfaces) {
                val primaryRatio = wcagContrastRatio(palette.textPrimary, bg)
                assertTrue("$name textPrimary on $surfaceName failed AA ($primaryRatio)", primaryRatio >= 4.5)

                val secondaryRatio = wcagContrastRatio(palette.textSecondary, bg)
                assertTrue("$name textSecondary on $surfaceName failed AA ($secondaryRatio)", secondaryRatio >= 4.5)

                val mutedRatio = wcagContrastRatio(palette.textMuted, bg)
                assertTrue("$name textMuted on $surfaceName failed AA ($mutedRatio)", mutedRatio >= 4.5)

                val accentInk = accessibleAccentInk(palette.accent, bg, palette.isDark)
                val accentRatio = wcagContrastRatio(accentInk, bg)
                assertTrue("$name accessibleAccentInk on $surfaceName failed AA ($accentRatio)", accentRatio >= 4.5)
            }

            // HonestStatusBadge composite tint contrast check across every status level
            val bgAlpha = if (palette.isDark) 0.14f else 0.06f
            for (level in HonestStatusLevel.entries) {
                val tint = level.resolveColor(palette).copy(alpha = bgAlpha)
                val compositeBg = compositeColorOver(tint, palette.panel)
                val ink = level.resolveTextColor(palette)
                val ratio = wcagContrastRatio(ink, compositeBg)
                assertTrue("$name HonestStatusBadge($level) failed AA ($ratio)", ratio >= 4.5)
            }
        }

        // Critical & primary solid button fills with Color.White
        assertTrue(wcagContrastRatio(Color.White, Color(0xFF1D4ED8)) >= 4.5)
        assertTrue(wcagContrastRatio(Color.White, Color(0xFFBE123C)) >= 4.5)
        assertTrue(wcagContrastRatio(Color.White, Color(0xFF065F46)) >= 4.5)
    }

    @Test
    fun material3ViewportBreakpointsAndLocalVisionLayoutMetricsHoldAcrossFormFactors() {
        val compact = ViewportMetrics(360f, 800f, SafeAreaInsets(top = 28f, bottom = 24f))
        val flagship = ViewportMetrics(412f, 915f, SafeAreaInsets(top = 48f, bottom = 24f))
        val tablet = ViewportMetrics(1280f, 800f, SafeAreaInsets(top = 24f, bottom = 20f))

        assertTrue(compact.safeContentWidthDp() >= 320f)
        assertTrue(flagship.safeContentWidthDp() >= 380f)
        assertTrue(tablet.safeContentWidthDp() >= 1200f)

        // Verify local fast_ocr_layout detects clean high-contrast UI without overflow
        val w = 120
        val h = 120
        val pixels = IntArray(w * h) { 0xFFFFFFFF.toInt() }
        // Draw centered dark card text bars (>= 10% dark ink so p05 luminance captures text ink) inside 16px margins
        for (y in 20 until 100 step 10) {
            for (dy in 0 until 4) {
                for (x in 20 until 100) {
                    if ((x / 4) % 2 == 0) {
                        pixels[(y + dy) * w + x] = 0xFF0F172A.toInt()
                    }
                }
            }
        }
        val report = AndroidLocalVisionFastOcr.analyzeArgbPixels(
            argbPixels = pixels,
            width = w,
            height = h,
            captureKind = "screenshot_ui"
        )
        assertEquals(0L, report.cloudEgressBytes)
        assertFalse("Clean padded UI should report zero horizontal overflow", report.metrics.horizontalOverflowDetected)
        assertTrue("Expected crisp WCAG contrast", report.metrics.contrastRatio >= 10f)
    }

    private fun assertThrowsValidation(expectedCode: String, block: () -> Unit) {
        try {
            block()
            fail("Expected WorkspaceShareValidationException(code=$expectedCode), but succeeded")
        } catch (ex: WorkspaceShareValidationException) {
            assertEquals("Unexpected validation error code", expectedCode, ex.code)
        }
    }
}
