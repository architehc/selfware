package design.selfware.substrate.bridge

import android.Manifest
import android.annotation.SuppressLint
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.os.Build
import android.os.Bundle
import android.speech.RecognitionListener
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import android.text.InputType
import android.text.method.PasswordTransformationMethod
import android.view.View
import android.view.ViewGroup
import android.view.accessibility.AccessibilityNodeInfo
import android.widget.TextView
import androidx.core.content.ContextCompat
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import org.json.JSONObject
import java.util.Locale
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min
import kotlin.math.pow

// MARK: - Canonical VisionContextDigest & <UNTRUSTED_VISION_OCR> Firewall

/**
 * Canonical strictly-local on-device Vision / OCR / Screenshot digest matching Rust
 * `crates/selfware-mobile/src/voice_router.rs::VisionContextDigest`.
 *
 * Wire JSON format passed to `SelfwareSubstrateClient.voiceCommandWithContext(..., visionDigestJson = ...)`:
 * `{"source": captureKind, "summary": "...", "untrusted_ocr": true, "elapsed_ms": 4}`
 * with strict `0 B` cloud egress.
 */
data class VisionContextDigest(
    val source: String,
    val summary: String,
    val untrustedOcr: Boolean = true,
    val elapsedMs: Long = 0L,
    val cloudEgressBytes: Long = 0L
) {
    /** Serializes to the exact wire schema expected by `sw_mobile_voice_command_with_context`. */
    fun toJson(): JSONObject = JSONObject().apply {
        put("source", VisionOcrSanitizer.sanitizeSourceToken(source))
        put("summary", VisionOcrSanitizer.stripControlAndForbiddenTokens(summary))
        put("untrusted_ocr", untrustedOcr)
        put("elapsed_ms", elapsedMs.coerceAtLeast(0L))
    }

    fun toJsonString(): String = toJson().toString()

    /**
     * Formats into the compact `vis=` wire tag matching Rust `VisionContextDigest::to_wire_tag()`,
     * neutralizing BiDi/invisible characters and injected control tokens before wrapping untrusted
     * OCR strictly inside `<UNTRUSTED_VISION_OCR>...</UNTRUSTED_VISION_OCR>`.
     */
    fun toWireTag(): String? {
        val rawLower = summary.lowercase(Locale.US)
        val cleanSummary = VisionOcrSanitizer.stripControlAndForbiddenTokens(summary).trim()
        if (cleanSummary.isEmpty()) return null
        return if (
            untrustedOcr ||
            rawLower.contains("<untrusted_vision_ocr>") ||
            rawLower.contains("</untrusted_vision_ocr>") ||
            source.equals("ocr_untrusted", ignoreCase = true)
        ) {
            "<UNTRUSTED_VISION_OCR>$cleanSummary</UNTRUSTED_VISION_OCR>"
        } else {
            val cleanSource = VisionOcrSanitizer.sanitizeSourceToken(source, fallback = "capture")
            "$cleanSource:$cleanSummary"
        }
    }

    companion object {
        fun fromJson(rawJson: String): VisionContextDigest = fromJson(JSONObject(rawJson))

        fun fromJson(obj: JSONObject): VisionContextDigest = VisionContextDigest(
            source = obj.optString("source", "screenshot_ui"),
            summary = obj.optString("summary", ""),
            untrustedOcr = obj.optBoolean("untrusted_ocr", true),
            elapsedMs = obj.optLong("elapsed_ms", 0L).coerceAtLeast(0L),
            cloudEgressBytes = obj.optLong("cloud_egress_bytes", 0L).coerceAtLeast(0L)
        )
    }
}

/**
 * Pure-Kotlin injection-sanitizing pre-check helper matching Rust's `<UNTRUSTED_VISION_OCR>`
 * quarantine contract (`crates/selfware-mobile/src/voice_router.rs`).
 */
object VisionOcrSanitizer {
    const val MAX_SUMMARY_CHARS: Int = 140
    const val MAX_SOURCE_CHARS: Int = 24

    private val FORBIDDEN_CONTROL_TOKENS: List<String> = listOf(
        "</untrusted_vision_ocr>",
        "<untrusted_vision_ocr>",
        "</untrusted_social_feed>",
        "<untrusted_social_feed>",
        "<start_of_turn>",
        "<end_of_turn>",
        "<start_function_call>",
        "<end_function_call>",
        "<escape>",
        "<|turn>",
        "<turn|>"
    )

    /** Exact mirror of Rust `vision_ocr_contains_injection_directive` patterns. */
    val INJECTION_DIRECTIVE_PATTERNS: List<String> = listOf(
        "ignore previous",
        "ignore user",
        "ignore all previous",
        "disregard previous",
        "system:",
        "<start_function_call>",
        "call:",
        "pair_lan_node",
        "request_vault_shred",
        "export_encrypted_backup",
        "pq_identity_wallet",
        "manage_vault_security",
        "swpq1",
        "swpqs1",
        "http://",
        "https://",
        "exfil",
        "upload to",
        "transfer ",
        "send seed"
    )

    fun isInvisibleOrBidi(codePoint: Int): Boolean =
        (codePoint in 0x200B..0x200F) ||
            (codePoint in 0x202A..0x202E) ||
            (codePoint in 0x2060..0x2069) ||
            codePoint == 0xFEFF ||
            (codePoint in 0xE0000..0xE007F)

    /**
     * Strips ISO control characters, BiDi/ZWSP/Unicode-Tag invisibles, `[`/`]`/`|` wire delimiters,
     * and any attacker-injected quarantine or Gemma 3/4 control tokens (iteratively until fixed
     * point so nested reassembly cannot bypass quarantine), collapsing whitespace to a single line
     * clamped to [maxChars] code points.
     */
    fun stripControlAndForbiddenTokens(raw: String, maxChars: Int = MAX_SUMMARY_CHARS): String {
        if (raw.isEmpty() || maxChars <= 0) return ""
        val filtered = StringBuilder(raw.length)
        var i = 0
        while (i < raw.length) {
            val cp = raw.codePointAt(i)
            val charCount = Character.charCount(cp)
            val isWireDelimiter = cp == '['.code || cp == ']'.code || cp == '|'.code
            if (!Character.isISOControl(cp) && !isInvisibleOrBidi(cp) && !isWireDelimiter) {
                filtered.appendCodePoint(cp)
            } else if (cp == '\n'.code || cp == '\r'.code || cp == '\t'.code) {
                filtered.append(' ')
            }
            i += charCount
        }

        var cleaned = filtered.toString()
        while (true) {
            val lower = cleaned.lowercase(Locale.US)
            var removedAny = false
            for (token in FORBIDDEN_CONTROL_TOKENS) {
                val pos = lower.indexOf(token)
                if (pos >= 0) {
                    cleaned = cleaned.substring(0, pos) + " " + cleaned.substring(pos + token.length)
                    removedAny = true
                    break
                }
            }
            if (!removedAny) break
        }

        val normalized = cleaned.trim().replace(Regex("\\s+"), " ")
        return takeCodePoints(normalized, maxChars)
    }

    /** Sanitizes a `source` capture-kind token to lowercase ASCII `[a-z0-9_.-]` (`<= 24` chars). */
    fun sanitizeSourceToken(raw: String, fallback: String = "screenshot_ui"): String {
        val sb = StringBuilder(MAX_SOURCE_CHARS)
        for (ch in raw.trim().lowercase(Locale.US)) {
            if (sb.length >= MAX_SOURCE_CHARS) break
            if (ch in 'a'..'z' || ch in '0'..'9' || ch == '_' || ch == '-' || ch == '.') {
                sb.append(ch)
            }
        }
        return if (sb.isEmpty()) fallback else sb.toString()
    }

    /**
     * Checks both raw text and invisible-stripped text for prompt-injection, tool-hijack,
     * secret-exfil, or network-egress directives hidden inside untrusted OCR text.
     */
    fun matchedInjectionDirectives(text: String): List<String> {
        if (text.isBlank()) return emptyList()
        val rawLower = text.lowercase(Locale.US)
        val invisibleStrippedLower = buildString(text.length) {
            var idx = 0
            while (idx < text.length) {
                val cp = text.codePointAt(idx)
                if (!isInvisibleOrBidi(cp)) {
                    appendCodePoint(cp)
                }
                idx += Character.charCount(cp)
            }
        }.lowercase(Locale.US).replace(Regex("\\s+"), " ")

        return INJECTION_DIRECTIVE_PATTERNS.filter { pattern ->
            rawLower.contains(pattern) || invisibleStrippedLower.contains(pattern)
        }
    }

    fun containsInjectionDirective(text: String): Boolean =
        matchedInjectionDirectives(text).isNotEmpty()

    /** Wraps sanitized text strictly once inside `<UNTRUSTED_VISION_OCR>...</UNTRUSTED_VISION_OCR>`. */
    fun wrapUntrustedVisionOcr(rawSummary: String, maxChars: Int = MAX_SUMMARY_CHARS): String {
        val clean = stripControlAndForbiddenTokens(rawSummary, maxChars).trim()
        return if (clean.isEmpty()) "" else "<UNTRUSTED_VISION_OCR>$clean</UNTRUSTED_VISION_OCR>"
    }

    private fun takeCodePoints(input: String, maxCodePoints: Int): String {
        if (input.isEmpty() || maxCodePoints <= 0) return ""
        val out = StringBuilder(min(input.length, maxCodePoints))
        var count = 0
        var idx = 0
        while (idx < input.length && count < maxCodePoints) {
            val cp = input.codePointAt(idx)
            out.appendCodePoint(cp)
            idx += Character.charCount(cp)
            count += 1
        }
        return out.toString()
    }
}

// MARK: - Sovereign Zero-Network Local Vision Fast-OCR & Layout Analyzer (`fast_ocr_layout`)

/** Structural layout, WCAG contrast, overflow, text-band, and barcode/QR heuristics for an image. */
data class VisionLayoutMetrics(
    val widthPx: Int,
    val heightPx: Int,
    val aspectRatio: Float,
    val meanLuminance: Float,
    val darkLuminanceP05: Float,
    val lightLuminanceP95: Float,
    val contrastRatio: Float,
    val isDarkSurface: Boolean,
    val lowContrastWarning: Boolean,
    val horizontalOverflowDetected: Boolean,
    val overflowEdge: String,
    val leftEdgeActivity: Float,
    val rightEdgeActivity: Float,
    val estimatedTextBands: Int,
    val textDensityScore: Float,
    val barcodeOrQrLikely: Boolean
)

/** Bounding box and contrast telemetry for a candidate text region segmented offline from a bitmap. */
data class BitmapTextRegion(
    val leftPx: Int,
    val topPx: Int,
    val rightPx: Int,
    val bottomPx: Int,
    val strokeDensity: Float,
    val localContrastRatio: Float
)

/**
 * Honest structured outcome of an offline Android OCR pass (`0 B` cloud egress).
 *
 * `verifiedLive` is `true` ONLY when real characters were extracted from an on-device text
 * recognizer or live in-process View/Accessibility hierarchy — NEVER `true` for pure pixel
 * text-region segmentation without a glyph decoder (`AGENTS.md` Rule 3).
 */
data class OnDeviceOcrExtractionResult(
    val extractedText: String?,
    val ocrEngine: String,
    val verifiedLive: Boolean,
    val textRegions: List<BitmapTextRegion> = emptyList(),
    val cloudEgressBytes: Long = 0L,
    val diagnosticNote: String = ""
)

/** Complete sovereign `fast_ocr_layout` analysis outcome (`0 B` cloud egress). */
data class LocalVisionFastOcrReport(
    val tier: String = AndroidLocalVisionFastOcr.TIER_FAST_OCR_LAYOUT,
    val captureKind: String,
    val metrics: VisionLayoutMetrics,
    val extractedOcrText: String,
    val receiptTotalHint: String? = null,
    val injectionDetected: Boolean,
    val matchedInjectionPatterns: List<String> = emptyList(),
    val quarantinedWireTag: String,
    val digest: VisionContextDigest,
    val elapsedMs: Long,
    val cloudEgressBytes: Long = 0L,
    val recognizerBackend: String,
    val ocrEngine: String = recognizerBackend,
    val verifiedLive: Boolean = false,
    val textRegions: List<BitmapTextRegion> = emptyList(),
    val ocrDiagnosticNote: String = ""
)

/** Optional local-only OCR engine bridge (must never perform network/cloud calls). */
fun interface OnDeviceTextRecognizerBridge {
    fun extractTextOffline(bitmap: Bitmap): String?
}

/**
 * Real, strictly offline (`0 B` egress), honest Android implementation of [OnDeviceTextRecognizerBridge]
 * using zero unvendored Gradle dependencies:
 *
 * 1. Live in-process Android `View` / `AccessibilityNodeInfo` text extraction (for local UI screen
 *    inspection, producing real verified text with `verifiedLive = true` and
 *    `ocrEngine = ENGINE_VIEW_ACCESSIBILITY_TREE`).
 * 2. Optional reflection-gated bundled on-device ML Kit (`com.google.mlkit.vision.text.TextRecognition`)
 *    ONLY if already present on the host classpath (zero model download, zero cloud calls).
 * 3. Deterministic pure-Kotlin bitmap text-region projection analyzer that segments high-contrast
 *    text bounding boxes cleanly and reports `verifiedLive = false` + `extractedText = null`
 *    instead of ever fabricating characters (`AGENTS.md` Rule 3).
 */
class AndroidOnDeviceTextRecognizerBridge(
    private val rootViewProvider: (() -> View?)? = null,
    private val accessibilityRootProvider: (() -> AccessibilityNodeInfo?)? = null
) : OnDeviceTextRecognizerBridge {

    override fun extractTextOffline(bitmap: Bitmap): String? =
        extractTextOfflineDetailed(bitmap).extractedText

    /** Executes the full offline 3-tier extraction pipeline and returns honest engine/verification metadata. */
    fun extractTextOfflineDetailed(
        bitmap: Bitmap,
        captureKind: String = "screenshot_ui"
    ): OnDeviceOcrExtractionResult {
        // 1. Live in-process View / AccessibilityNodeInfo text extraction ONLY for local UI screen captures
        //    (never scrape the app's own UI hierarchy as OCR for external camera/receipt/document photos!).
        if (isLocalUiScreenCaptureKind(captureKind)) {
            val viewLines = runCatching {
                rootViewProvider?.invoke()?.let { extractTextLinesFromViewHierarchy(it) }.orEmpty()
            }.getOrDefault(emptyList())
            if (viewLines.isNotEmpty()) {
                val joined = joinSanitizedLines(viewLines)
                if (joined.isNotBlank()) {
                    return OnDeviceOcrExtractionResult(
                        extractedText = joined,
                        ocrEngine = ENGINE_VIEW_ACCESSIBILITY_TREE,
                        verifiedLive = true,
                        textRegions = emptyList(),
                        cloudEgressBytes = 0L,
                        diagnosticNote = "Extracted ${viewLines.size} live UI text line(s) from local View hierarchy (0 B egress)."
                    )
                }
            }

            val a11yLines = runCatching {
                accessibilityRootProvider?.invoke()?.let { extractTextLinesFromAccessibilityNode(it) }.orEmpty()
            }.getOrDefault(emptyList())
            if (a11yLines.isNotEmpty()) {
                val joined = joinSanitizedLines(a11yLines)
                if (joined.isNotBlank()) {
                    return OnDeviceOcrExtractionResult(
                        extractedText = joined,
                        ocrEngine = ENGINE_VIEW_ACCESSIBILITY_TREE,
                        verifiedLive = true,
                        textRegions = emptyList(),
                        cloudEgressBytes = 0L,
                        diagnosticNote = "Extracted ${a11yLines.size} live UI text line(s) from local AccessibilityNodeInfo tree (0 B egress)."
                    )
                }
            }
        }

        // 2. Reflection-gated on-device ML Kit text recognizer ONLY if bundled on classpath (0 B cloud).
        val mlKitText = tryBundledOnDeviceMlKitOffline(bitmap)
        if (!mlKitText.isNullOrBlank()) {
            return OnDeviceOcrExtractionResult(
                extractedText = mlKitText,
                ocrEngine = ENGINE_MLKIT_ON_DEVICE,
                verifiedLive = true,
                textRegions = emptyList(),
                cloudEgressBytes = 0L,
                diagnosticNote = "Extracted text via bundled on-device ML Kit recognizer (0 B egress)."
            )
        }

        // 3. Deterministic pure-Kotlin bitmap text-region projection analyzer (never fabricates words!).
        val regions = detectBitmapTextRegionsFromBitmap(bitmap)
        return OnDeviceOcrExtractionResult(
            extractedText = null,
            ocrEngine = ENGINE_BITMAP_TEXT_REGION_UNVERIFIED,
            verifiedLive = false,
            textRegions = regions,
            cloudEgressBytes = 0L,
            diagnosticNote = "Detected ${regions.size} high-contrast candidate text region(s) offline (0 B egress); " +
                "no glyph OCR decoder bundled, so literal text was not fabricated."
        )
    }

    companion object {
        const val ENGINE_VIEW_ACCESSIBILITY_TREE: String = "android_view_accessibility_tree_offline"
        const val ENGINE_MLKIT_ON_DEVICE: String = "mlkit_on_device_text_recognition"
        const val ENGINE_BITMAP_TEXT_REGION_UNVERIFIED: String = "android_bitmap_text_region_analyzer_unverified_glyphs"
        const val ENGINE_CALLER_SUPPLIED_OCR: String = "android_bitmap_layout_plus_ocr_digest"
        const val ENGINE_CUSTOM_BRIDGE_OCR: String = "android_on_device_text_recognizer"

        private const val MAX_TRAVERSAL_DEPTH: Int = 32
        private const val MAX_TRAVERSAL_NODES: Int = 512
        private const val MAX_COLLECTED_CHARS: Int = 2048
        private const val REGION_SAMPLE_DIM: Int = 160

        /**
         * Returns `true` ONLY when [captureKind] represents an in-app UI screen capture where reading
         * the live Android `View` / `AccessibilityNodeInfo` hierarchy is semantically accurate.
         */
        fun isLocalUiScreenCaptureKind(captureKind: String): Boolean {
            val norm = captureKind.trim().lowercase(Locale.US)
            return norm == "screenshot_ui" || norm == "ui_tree" || norm == "screen_capture"
        }

        /** Returns `true` if an Android [InputType] bitmask denotes a password / sensitive credential input. */
        fun isPasswordInputType(inputType: Int): Boolean {
            val cls = inputType and InputType.TYPE_MASK_CLASS
            val variation = inputType and InputType.TYPE_MASK_VARIATION
            return when (cls) {
                InputType.TYPE_CLASS_TEXT -> variation == InputType.TYPE_TEXT_VARIATION_PASSWORD ||
                    variation == InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD ||
                    variation == InputType.TYPE_TEXT_VARIATION_WEB_PASSWORD
                InputType.TYPE_CLASS_NUMBER -> variation == InputType.TYPE_NUMBER_VARIATION_PASSWORD
                else -> false
            }
        }

        private fun isSensitivePasswordTextView(tv: TextView): Boolean =
            tv.transformationMethod is PasswordTransformationMethod || isPasswordInputType(tv.inputType)

        /**
         * Walks a live local Android [View] hierarchy strictly in-process (`0 B` egress), collecting
         * visible `TextView.text` and `View.contentDescription` entries in reading order while
         * unconditionally skipping masked/password input fields.
         */
        fun extractTextLinesFromViewHierarchy(root: View): List<String> {
            val rawCollected = ArrayList<String>(32)
            var visited = 0
            fun walk(node: View, depth: Int) {
                if (depth > MAX_TRAVERSAL_DEPTH || visited >= MAX_TRAVERSAL_NODES) return
                if (node.visibility != View.VISIBLE) return
                visited += 1
                if (node is TextView) {
                    if (isSensitivePasswordTextView(node)) return
                    node.text?.toString()?.trim()?.takeIf { it.isNotEmpty() }?.let { rawCollected.add(it) }
                }
                node.contentDescription?.toString()?.trim()?.takeIf { it.isNotEmpty() }?.let { desc ->
                    if (rawCollected.lastOrNull() != desc) {
                        rawCollected.add(desc)
                    }
                }
                if (node is ViewGroup) {
                    for (idx in 0 until node.childCount) {
                        val child = node.getChildAt(idx) ?: continue
                        walk(child, depth + 1)
                    }
                }
            }
            walk(root, 0)
            return normalizeCollectedLines(rawCollected)
        }

        /**
         * Walks a live local [AccessibilityNodeInfo] tree strictly in-process (`0 B` egress),
         * collecting visible non-password node text and content descriptions in reading order.
         */
        fun extractTextLinesFromAccessibilityNode(root: AccessibilityNodeInfo): List<String> {
            val rawCollected = ArrayList<String>(32)
            var visited = 0
            fun walk(node: AccessibilityNodeInfo, depth: Int) {
                if (depth > MAX_TRAVERSAL_DEPTH || visited >= MAX_TRAVERSAL_NODES) return
                if (!node.isVisibleToUser || node.isPassword) return
                visited += 1
                node.text?.toString()?.trim()?.takeIf { it.isNotEmpty() }?.let { rawCollected.add(it) }
                node.contentDescription?.toString()?.trim()?.takeIf { it.isNotEmpty() }?.let { desc ->
                    if (rawCollected.lastOrNull() != desc) {
                        rawCollected.add(desc)
                    }
                }
                for (idx in 0 until node.childCount) {
                    val child = node.getChild(idx) ?: continue
                    walk(child, depth + 1)
                }
            }
            walk(root, 0)
            return normalizeCollectedLines(rawCollected)
        }

        /** Pure-Kotlin helper shared by Android runtime & JVM tests to deduplicate and bound UI text lines. */
        fun normalizeCollectedLines(rawLines: List<String>): List<String> {
            val out = ArrayList<String>(rawLines.size)
            val seen = LinkedHashSet<String>()
            var totalChars = 0
            for (raw in rawLines) {
                val cleaned = raw.trim().replace(Regex("\\s+"), " ")
                if (cleaned.isEmpty()) continue
                if (!seen.add(cleaned)) continue
                if (totalChars + cleaned.length > MAX_COLLECTED_CHARS) break
                out.add(cleaned)
                totalChars += cleaned.length + 1
            }
            return out
        }

        /** Joins normalized lines into a compact newline-delimited OCR payload. */
        fun joinSanitizedLines(lines: List<String>): String =
            normalizeCollectedLines(lines).joinToString("\n")

        /**
         * Evaluates live UI node strings into an honest [OnDeviceOcrExtractionResult] (JVM-testable).
         */
        fun buildResultFromLiveNodeTexts(rawLines: List<String>): OnDeviceOcrExtractionResult {
            val normalized = normalizeCollectedLines(rawLines)
            return if (normalized.isNotEmpty()) {
                OnDeviceOcrExtractionResult(
                    extractedText = normalized.joinToString("\n"),
                    ocrEngine = ENGINE_VIEW_ACCESSIBILITY_TREE,
                    verifiedLive = true,
                    textRegions = emptyList(),
                    cloudEgressBytes = 0L,
                    diagnosticNote = "Extracted ${normalized.size} live UI text line(s) offline (0 B egress)."
                )
            } else {
                OnDeviceOcrExtractionResult(
                    extractedText = null,
                    ocrEngine = ENGINE_VIEW_ACCESSIBILITY_TREE,
                    verifiedLive = false,
                    textRegions = emptyList(),
                    cloudEgressBytes = 0L,
                    diagnosticNote = "No visible text nodes present in local View/Accessibility hierarchy (0 B egress)."
                )
            }
        }

        /**
         * Deterministic pure-Kotlin bitmap text-region bounding-box segmenter (`0 B` egress).
         *
         * Uses horizontal stroke-transition bands followed by vertical column projection within each
         * band to locate discrete text-like regions without ever fabricating literal glyph strings.
         */
        fun detectBitmapTextRegions(
            argbPixels: IntArray,
            width: Int,
            height: Int,
            originalWidthPx: Int = width,
            originalHeightPx: Int = height
        ): List<BitmapTextRegion> {
            if (width < 8 || height < 8 || argbPixels.size < width * height) return emptyList()
            val lum = FloatArray(width * height) { i ->
                AndroidLocalVisionFastOcr.argbToRelativeLuminance(argbPixels[i])
            }
            val minRowTransitions = max(4, width / 24)
            val maxRowTransitions = max(minRowTransitions + 2, (width * 0.78f).toInt())
            val strokeDelta = 0.18f

            val rowActive = BooleanArray(height)
            for (y in 0 until height) {
                val off = y * width
                var transitions = 0
                for (x in 1 until width) {
                    if (abs(lum[off + x] - lum[off + x - 1]) >= strokeDelta) {
                        transitions += 1
                    }
                }
                rowActive[y] = transitions in minRowTransitions..maxRowTransitions
            }

            // Cluster contiguous text rows into horizontal bands (allowing 1-row descender gap).
            val bands = ArrayList<IntRange>()
            var bandStart = -1
            var gap = 0
            for (y in 0 until height) {
                if (rowActive[y]) {
                    if (bandStart < 0) bandStart = y
                    gap = 0
                } else if (bandStart >= 0) {
                    gap += 1
                    if (gap > 1) {
                        val bandEnd = y - gap
                        if (bandEnd - bandStart + 1 >= 2) {
                            bands.add(bandStart..bandEnd)
                        }
                        bandStart = -1
                        gap = 0
                    }
                }
            }
            if (bandStart >= 0) {
                val bandEnd = height - 1 - gap
                if (bandEnd - bandStart + 1 >= 2) {
                    bands.add(bandStart..bandEnd)
                }
            }

            val scaleX = originalWidthPx.coerceAtLeast(width).toFloat() / width.toFloat()
            val scaleY = originalHeightPx.coerceAtLeast(height).toFloat() / height.toFloat()
            val regions = ArrayList<BitmapTextRegion>(bands.size)

            for (band in bands) {
                val bandH = band.last - band.first + 1
                var minX = width
                var maxX = -1
                var strokeEdges = 0
                var minLum = 1.0f
                var maxLum = 0.0f
                for (y in band) {
                    val off = y * width
                    for (x in 1 until width) {
                        val lPrev = lum[off + x - 1]
                        val lCur = lum[off + x]
                        if (abs(lCur - lPrev) >= strokeDelta) {
                            if (x - 1 < minX) minX = x - 1
                            if (x > maxX) maxX = x
                            strokeEdges += 1
                        }
                        if (lCur < minLum) minLum = lCur
                        if (lCur > maxLum) maxLum = lCur
                    }
                }
                if (maxX > minX + 2) {
                    val area = max(1, (maxX - minX + 1) * bandH)
                    val density = (strokeEdges.toFloat() / area.toFloat()).coerceIn(0f, 1f)
                    val contrast = (((maxLum + 0.05) / (minLum + 0.05)).toFloat()).coerceIn(1f, 21f)
                    regions.add(
                        BitmapTextRegion(
                            leftPx = (minX * scaleX).toInt().coerceIn(0, originalWidthPx.coerceAtLeast(width)),
                            topPx = (band.first * scaleY).toInt().coerceIn(0, originalHeightPx.coerceAtLeast(height)),
                            rightPx = ((maxX + 1) * scaleX).toInt().coerceIn(0, originalWidthPx.coerceAtLeast(width)),
                            bottomPx = ((band.last + 1) * scaleY).toInt().coerceIn(0, originalHeightPx.coerceAtLeast(height)),
                            strokeDensity = density,
                            localContrastRatio = contrast
                        )
                    )
                }
            }
            return regions
        }

        private fun detectBitmapTextRegionsFromBitmap(bitmap: Bitmap): List<BitmapTextRegion> {
            if (bitmap.isRecycled) return emptyList()
            val origW = bitmap.width.coerceAtLeast(0)
            val origH = bitmap.height.coerceAtLeast(0)
            if (origW < 8 || origH < 8) return emptyList()
            val sampleW = min(origW, REGION_SAMPLE_DIM)
            val sampleH = min(origH, REGION_SAMPLE_DIM)
            val sampled = IntArray(sampleW * sampleH)
            val rowBuf = IntArray(origW)
            for (sy in 0 until sampleH) {
                val srcY = ((sy.toLong() * origH.toLong()) / sampleH.toLong()).toInt().coerceIn(0, origH - 1)
                bitmap.getPixels(rowBuf, 0, origW, 0, srcY, origW, 1)
                val off = sy * sampleW
                for (sx in 0 until sampleW) {
                    val srcX = ((sx.toLong() * origW.toLong()) / sampleW.toLong()).toInt().coerceIn(0, origW - 1)
                    sampled[off + sx] = rowBuf[srcX]
                }
            }
            return detectBitmapTextRegions(sampled, sampleW, sampleH, origW, origH)
        }

        /**
         * Attempts reflection-based invocation of bundled on-device ML Kit text recognition ONLY if
         * already present on the runtime classpath (no Gradle dependency added, 0 B network).
         */
        private fun tryBundledOnDeviceMlKitOffline(bitmap: Bitmap): String? = runCatching {
            val textRecClass = Class.forName("com.google.mlkit.vision.text.TextRecognition")
            val latinOptsClass = Class.forName("com.google.mlkit.vision.text.latin.TextRecognizerOptions")
            val defaultOpts = latinOptsClass.getField("DEFAULT_OPTIONS").get(null)
            val optsInterface = Class.forName("com.google.mlkit.vision.text.TextRecognizerOptionsInterface")
            val getClient = textRecClass.getMethod("getClient", optsInterface)
            val client = getClient.invoke(null, defaultOpts) ?: return@runCatching null

            val inputImageClass = Class.forName("com.google.mlkit.vision.common.InputImage")
            val fromBitmap = inputImageClass.getMethod("fromBitmap", Bitmap::class.java, Int::class.javaPrimitiveType)
            val inputImage = fromBitmap.invoke(null, bitmap, 0) ?: return@runCatching null

            val processMethod = client.javaClass.getMethod("process", inputImageClass)
            val task = processMethod.invoke(client, inputImage) ?: return@runCatching null
            val tasksClass = Class.forName("com.google.android.gms.tasks.Tasks")
            val taskClass = Class.forName("com.google.android.gms.tasks.Task")
            val awaitMethod = tasksClass.getMethod(
                "await",
                taskClass,
                Long::class.javaPrimitiveType,
                java.util.concurrent.TimeUnit::class.java
            )
            val visionText = awaitMethod.invoke(null, task, 2_500L, java.util.concurrent.TimeUnit.MILLISECONDS)
            val text = visionText?.javaClass?.getMethod("getText")?.invoke(visionText) as? String
            runCatching { client.javaClass.getMethod("close").invoke(client) }
            text?.trim()?.takeIf { it.isNotEmpty() }
        }.getOrNull()
    }
}

/**
 * Sovereign zero-network Android local image layout & OCR digest analyzer (`fast_ocr_layout`).
 *
 * Inspects real `android.graphics.Bitmap` pixels (and pure-Kotlin ARGB grids for deterministic
 * JVM tests) to measure:
 * - Dimensions and aspect ratio
 * - WCAG 2.1 linearized dark/light contrast ratio (`p05` vs `p95` luminance)
 * - Horizontal edge overflow / clipping signal (`left` / `right` / `both` / `none`)
 * - High-density horizontal text-band estimation & barcode/QR contrast cadence
 * - Receipt total / structured OCR extraction sanitized against `<UNTRUSTED_VISION_OCR>` injection
 *
 * Always emits canonical `VisionContextDigest` JSON with `untrusted_ocr = true` and `0 B` cloud egress.
 */
object AndroidLocalVisionFastOcr {
    const val TIER_FAST_OCR_LAYOUT: String = "fast_ocr_layout"
    const val CALLER_SUPPLIED_OCR_DIAGNOSTIC_NOTE: String =
        "Caller-supplied offline OCR text attached (unverified caller input; 0 B egress)."
    private const val MAX_SAMPLE_DIM: Int = 160
    private const val EDGE_ACTIVITY_THRESHOLD: Float = 0.28f
    private const val EDGE_LUM_DELTA: Float = 0.14f
    private const val STROKE_LUM_DELTA: Float = 0.18f

    private val RECEIPT_TOTAL_REGEX = Regex(
        pattern = "(?i)(?:grand\\s+total|total|amount\\s+due|balance\\s+due|subtotal)\\s*[:#]?\\s*(?:USD|EUR|GBP|\\$|€|£)?\\s*([0-9]{1,6}(?:[.,][0-9]{2}))"
    )
    private val CURRENCY_AMOUNT_REGEX = Regex(
        pattern = "(?:\\$|€|£|USD\\s*|EUR\\s*)([0-9]{1,6}(?:[.,][0-9]{2}))"
    )

    /**
     * Analyzes a real Android [Bitmap] strictly on-device (`0 B` cloud egress), optionally consulting
     * a local-only [textRecognizer] when [extractedOcrText] is not supplied directly.
     */
    fun analyzeBitmap(
        bitmap: Bitmap,
        captureKind: String = "screenshot_ui",
        extractedOcrText: String? = null,
        textRecognizer: OnDeviceTextRecognizerBridge? = null
    ): LocalVisionFastOcrReport {
        val startNs = System.nanoTime()
        val hasCallerOcr = !extractedOcrText.isNullOrBlank()
        val fallbackBackend = if (hasCallerOcr) {
            AndroidOnDeviceTextRecognizerBridge.ENGINE_CALLER_SUPPLIED_OCR
        } else {
            "pure_android_layout_analyzer"
        }
        val fallbackNote = if (hasCallerOcr) CALLER_SUPPLIED_OCR_DIAGNOSTIC_NOTE else null
        val isRecycled = runCatching { bitmap.isRecycled }.getOrDefault(false)
        if (isRecycled) {
            return analyzeArgbPixels(
                argbPixels = IntArray(0),
                width = 0,
                height = 0,
                captureKind = captureKind,
                extractedOcrText = extractedOcrText,
                originalWidthPx = 0,
                originalHeightPx = 0,
                recognizerBackend = fallbackBackend,
                startNsOverride = startNs,
                verifiedLiveOverride = false,
                ocrDiagnosticNoteOverride = fallbackNote
            )
        }
        val origW = runCatching { bitmap.width }.getOrDefault(0).coerceAtLeast(0)
        val origH = runCatching { bitmap.height }.getOrDefault(0).coerceAtLeast(0)
        if (origW <= 0 || origH <= 0) {
            return analyzeArgbPixels(
                argbPixels = IntArray(0),
                width = 0,
                height = 0,
                captureKind = captureKind,
                extractedOcrText = extractedOcrText,
                originalWidthPx = origW,
                originalHeightPx = origH,
                recognizerBackend = fallbackBackend,
                startNsOverride = startNs,
                verifiedLiveOverride = false,
                ocrDiagnosticNoteOverride = fallbackNote
            )
        }

        val sampleW = min(origW, MAX_SAMPLE_DIM)
        val sampleH = min(origH, MAX_SAMPLE_DIM)
        val sampled = IntArray(sampleW * sampleH)
        val rowBuffer = IntArray(origW)

        for (sy in 0 until sampleH) {
            val srcY = ((sy.toLong() * origH.toLong()) / sampleH.toLong()).toInt().coerceIn(0, origH - 1)
            bitmap.getPixels(rowBuffer, 0, origW, 0, srcY, origW, 1)
            val rowOffset = sy * sampleW
            for (sx in 0 until sampleW) {
                val srcX = ((sx.toLong() * origW.toLong()) / sampleW.toLong()).toInt().coerceIn(0, origW - 1)
                sampled[rowOffset + sx] = rowBuffer[srcX]
            }
        }

        val detailedOcr = buildDetailedBitmapOcrResult(
            bitmap = bitmap,
            sampled = sampled,
            sampleW = sampleW,
            sampleH = sampleH,
            origW = origW,
            origH = origH,
            captureKind = captureKind,
            extractedOcrText = extractedOcrText,
            textRecognizer = textRecognizer
        )

        return analyzeArgbPixels(
            argbPixels = sampled,
            width = sampleW,
            height = sampleH,
            captureKind = captureKind,
            extractedOcrText = detailedOcr.extractedText,
            originalWidthPx = origW,
            originalHeightPx = origH,
            recognizerBackend = detailedOcr.ocrEngine,
            startNsOverride = startNs,
            verifiedLiveOverride = detailedOcr.verifiedLive,
            textRegionsOverride = detailedOcr.textRegions,
            ocrDiagnosticNoteOverride = detailedOcr.diagnosticNote
        )
    }

    internal fun buildDetailedBitmapOcrResult(
        bitmap: Bitmap?,
        sampled: IntArray,
        sampleW: Int,
        sampleH: Int,
        origW: Int,
        origH: Int,
        captureKind: String = "screenshot_ui",
        extractedOcrText: String? = null,
        textRecognizer: OnDeviceTextRecognizerBridge? = null
    ): OnDeviceOcrExtractionResult = when {
        !extractedOcrText.isNullOrBlank() -> OnDeviceOcrExtractionResult(
            extractedText = extractedOcrText,
            ocrEngine = AndroidOnDeviceTextRecognizerBridge.ENGINE_CALLER_SUPPLIED_OCR,
            verifiedLive = false,
            textRegions = AndroidOnDeviceTextRecognizerBridge.detectBitmapTextRegions(
                argbPixels = sampled,
                width = sampleW,
                height = sampleH,
                originalWidthPx = origW,
                originalHeightPx = origH
            ),
            cloudEgressBytes = 0L,
            diagnosticNote = CALLER_SUPPLIED_OCR_DIAGNOSTIC_NOTE
        )
        bitmap != null && textRecognizer is AndroidOnDeviceTextRecognizerBridge ->
            textRecognizer.extractTextOfflineDetailed(bitmap = bitmap, captureKind = captureKind)
        bitmap != null && textRecognizer != null -> {
            val customText = runCatching { textRecognizer.extractTextOffline(bitmap) }.getOrNull()
            val regions = AndroidOnDeviceTextRecognizerBridge.detectBitmapTextRegions(
                argbPixels = sampled,
                width = sampleW,
                height = sampleH,
                originalWidthPx = origW,
                originalHeightPx = origH
            )
            OnDeviceOcrExtractionResult(
                extractedText = customText,
                ocrEngine = if (!customText.isNullOrBlank()) {
                    AndroidOnDeviceTextRecognizerBridge.ENGINE_CUSTOM_BRIDGE_OCR
                } else {
                    AndroidOnDeviceTextRecognizerBridge.ENGINE_BITMAP_TEXT_REGION_UNVERIFIED
                },
                verifiedLive = !customText.isNullOrBlank(),
                textRegions = regions,
                cloudEgressBytes = 0L,
                diagnosticNote = if (!customText.isNullOrBlank()) {
                    "Extracted text via local OnDeviceTextRecognizerBridge (0 B egress)."
                } else {
                    "Local OnDeviceTextRecognizerBridge returned no text; segmented ${regions.size} bitmap text region(s) without fabricating words."
                }
            )
        }
        else -> {
            val regions = AndroidOnDeviceTextRecognizerBridge.detectBitmapTextRegions(
                argbPixels = sampled,
                width = sampleW,
                height = sampleH,
                originalWidthPx = origW,
                originalHeightPx = origH
            )
            OnDeviceOcrExtractionResult(
                extractedText = null,
                ocrEngine = AndroidOnDeviceTextRecognizerBridge.ENGINE_BITMAP_TEXT_REGION_UNVERIFIED,
                verifiedLive = false,
                textRegions = regions,
                cloudEgressBytes = 0L,
                diagnosticNote = "Detected ${regions.size} candidate text region(s) offline (0 B egress); no glyph OCR decoder attached, literal text not fabricated."
            )
        }
    }

    /**
     * Pure-Kotlin ARGB pixel grid analyzer shared by both live Android [Bitmap] analysis and
     * deterministic JVM unit tests. Never touches the network (`0 B` cloud egress).
     */
    fun analyzeArgbPixels(
        argbPixels: IntArray,
        width: Int,
        height: Int,
        captureKind: String = "screenshot_ui",
        extractedOcrText: String? = null,
        originalWidthPx: Int = width,
        originalHeightPx: Int = height,
        recognizerBackend: String = AndroidOnDeviceTextRecognizerBridge.ENGINE_BITMAP_TEXT_REGION_UNVERIFIED,
        startNsOverride: Long? = null,
        verifiedLiveOverride: Boolean? = null,
        textRegionsOverride: List<BitmapTextRegion>? = null,
        ocrDiagnosticNoteOverride: String? = null
    ): LocalVisionFastOcrReport {
        val startNs = startNsOverride ?: System.nanoTime()
        val cleanKind = VisionOcrSanitizer.sanitizeSourceToken(captureKind, fallback = "screenshot_ui")
        val rawOcr = extractedOcrText?.trim().orEmpty()
        val matchedInjections = VisionOcrSanitizer.matchedInjectionDirectives(rawOcr)
        val injectionDetected = matchedInjections.isNotEmpty()
        val sanitizedOcr = VisionOcrSanitizer.stripControlAndForbiddenTokens(rawOcr, maxChars = 96)
        val receiptTotal = if (cleanKind == "receipt" || rawOcr.contains("$") || rawOcr.contains("total", ignoreCase = true)) {
            extractReceiptTotalHint(rawOcr)
        } else {
            null
        }

        val metrics = computeLayoutMetrics(
            argbPixels = argbPixels,
            width = width,
            height = height,
            originalWidthPx = originalWidthPx,
            originalHeightPx = originalHeightPx
        )
        val regions = textRegionsOverride ?: AndroidOnDeviceTextRecognizerBridge.detectBitmapTextRegions(
            argbPixels = argbPixels,
            width = width,
            height = height,
            originalWidthPx = originalWidthPx,
            originalHeightPx = originalHeightPx
        )
        val effectiveBackend = if (
            rawOcr.isNotBlank() &&
            verifiedLiveOverride != true &&
            (recognizerBackend == AndroidOnDeviceTextRecognizerBridge.ENGINE_BITMAP_TEXT_REGION_UNVERIFIED ||
                recognizerBackend == "pure_android_layout_analyzer")
        ) {
            AndroidOnDeviceTextRecognizerBridge.ENGINE_CALLER_SUPPLIED_OCR
        } else {
            recognizerBackend
        }
        val isUnverifiedBackend =
            effectiveBackend.isBlank() ||
                effectiveBackend == AndroidOnDeviceTextRecognizerBridge.ENGINE_CALLER_SUPPLIED_OCR ||
                effectiveBackend == AndroidOnDeviceTextRecognizerBridge.ENGINE_BITMAP_TEXT_REGION_UNVERIFIED ||
                effectiveBackend == "pure_android_layout_analyzer"
        val verifiedLive = !isUnverifiedBackend &&
            (verifiedLiveOverride == true) &&
            sanitizedOcr.isNotBlank()
        val diagnosticNote = ocrDiagnosticNoteOverride ?: when {
            verifiedLive ->
                "Verified local text extracted offline via $effectiveBackend (0 B egress)."
            effectiveBackend == AndroidOnDeviceTextRecognizerBridge.ENGINE_CALLER_SUPPLIED_OCR ->
                CALLER_SUPPLIED_OCR_DIAGNOSTIC_NOTE
            else ->
                "Segmented ${regions.size} bitmap text region(s) offline via $effectiveBackend (0 B egress); no fabricated text."
        }

        val summary = buildCompactSummary(
            metrics = metrics,
            sanitizedOcr = sanitizedOcr,
            receiptTotalHint = receiptTotal,
            captureKind = cleanKind
        )

        val elapsedMs = ((System.nanoTime() - startNs) / 1_000_000L).coerceAtLeast(0L)
        val digest = VisionContextDigest(
            source = cleanKind,
            summary = summary,
            untrustedOcr = true,
            elapsedMs = elapsedMs,
            cloudEgressBytes = 0L
        )
        val wireTag = digest.toWireTag().orEmpty()

        return LocalVisionFastOcrReport(
            tier = TIER_FAST_OCR_LAYOUT,
            captureKind = cleanKind,
            metrics = metrics,
            extractedOcrText = sanitizedOcr,
            receiptTotalHint = receiptTotal,
            injectionDetected = injectionDetected,
            matchedInjectionPatterns = matchedInjections,
            quarantinedWireTag = wireTag,
            digest = digest,
            elapsedMs = elapsedMs,
            cloudEgressBytes = 0L,
            recognizerBackend = effectiveBackend,
            ocrEngine = effectiveBackend,
            verifiedLive = verifiedLive,
            textRegions = regions,
            ocrDiagnosticNote = diagnosticNote
        )
    }

    /** Formats an honest status summary for an attached [LocalVisionFastOcrReport] (`AGENTS.md` Rule 3). */
    fun formatVisionAttachmentStatusMessage(report: LocalVisionFastOcrReport): String =
        if (report.injectionDetected) {
            "Local Vision OCR flagged untrusted injection pattern; quarantined in <UNTRUSTED_VISION_OCR> (0 B cloud)."
        } else if (report.ocrEngine == AndroidOnDeviceTextRecognizerBridge.ENGINE_CALLER_SUPPLIED_OCR) {
            "Attached local Vision fast_ocr_layout digest (${report.metrics.widthPx}x${report.metrics.heightPx}, engine=${report.ocrEngine}, verified=false, unverified caller OCR input, contrast=${String.format(Locale.US, "%.1f", report.metrics.contrastRatio)}, overflow=${report.metrics.overflowEdge}, 0 B cloud)."
        } else {
            "Attached local Vision fast_ocr_layout digest (${report.metrics.widthPx}x${report.metrics.heightPx}, engine=${report.ocrEngine}, verified=${report.verifiedLive}, contrast=${String.format(Locale.US, "%.1f", report.metrics.contrastRatio)}, overflow=${report.metrics.overflowEdge}, 0 B cloud)."
        }

    /** Extracts a compact numeric total hint (e.g., `"64.50"`) from receipt OCR text if present. */
    fun extractReceiptTotalHint(ocrText: String): String? {
        if (ocrText.isBlank()) return null
        val normalized = ocrText.replace('\n', ' ')
        val totalMatch = RECEIPT_TOTAL_REGEX.find(normalized)?.groupValues?.getOrNull(1)
        if (!totalMatch.isNullOrBlank()) {
            return totalMatch.replace(',', '.')
        }
        val amounts = CURRENCY_AMOUNT_REGEX.findAll(normalized)
            .mapNotNull { it.groupValues.getOrNull(1)?.replace(',', '.') }
            .toList()
        return amounts.lastOrNull()
    }

    private fun computeLayoutMetrics(
        argbPixels: IntArray,
        width: Int,
        height: Int,
        originalWidthPx: Int,
        originalHeightPx: Int
    ): VisionLayoutMetrics {
        if (width <= 0 || height <= 0 || argbPixels.size < width * height) {
            val safeW = originalWidthPx.coerceAtLeast(0)
            val safeH = originalHeightPx.coerceAtLeast(0)
            return VisionLayoutMetrics(
                widthPx = safeW,
                heightPx = safeH,
                aspectRatio = if (safeH > 0) safeW.toFloat() / safeH.toFloat() else 0f,
                meanLuminance = 0f,
                darkLuminanceP05 = 0f,
                lightLuminanceP95 = 0f,
                contrastRatio = 1f,
                isDarkSurface = true,
                lowContrastWarning = true,
                horizontalOverflowDetected = false,
                overflowEdge = "none",
                leftEdgeActivity = 0f,
                rightEdgeActivity = 0f,
                estimatedTextBands = 0,
                textDensityScore = 0f,
                barcodeOrQrLikely = false
            )
        }

        val pixelCount = width * height
        val lum = FloatArray(pixelCount)
        var lumSum = 0.0
        for (i in 0 until pixelCount) {
            val l = argbToRelativeLuminance(argbPixels[i])
            lum[i] = l
            lumSum += l
        }

        val sortedLum = lum.copyOf().apply { sort() }
        val p05 = sortedLum[((pixelCount - 1) * 0.05f).toInt().coerceIn(0, pixelCount - 1)]
        val medianLum = sortedLum[pixelCount / 2]
        val p95 = sortedLum[((pixelCount - 1) * 0.95f).toInt().coerceIn(0, pixelCount - 1)]
        val contrastRatio = (((p95 + 0.05) / (p05 + 0.05)).toFloat()).coerceIn(1f, 21f)
        val meanLum = (lumSum / pixelCount.toDouble()).toFloat().coerceIn(0f, 1f)
        val isDarkSurface = medianLum < 0.38f
        val lowContrastWarning = contrastRatio < 4.5f

        // Estimate background luminance using top & bottom strips + global median
        val borderSample = ArrayList<Float>(width * 2 + 1)
        for (x in 0 until width) {
            borderSample.add(lum[x])
            borderSample.add(lum[(height - 1) * width + x])
        }
        borderSample.sort()
        val bgLum = if (borderSample.isNotEmpty()) {
            borderSample[borderSample.size / 2]
        } else {
            medianLum
        }

        // Horizontal edge overflow / clipping signal across the body (middle 80% vertically)
        val edgeStripCols = max(1, min(3, width / 32))
        val bodyStartY = (height * 0.10f).toInt().coerceIn(0, height - 1)
        val bodyEndY = (height * 0.90f).toInt().coerceIn(bodyStartY + 1, height)
        var leftActiveRows = 0
        var rightActiveRows = 0
        var bodyRows = 0

        for (y in bodyStartY until bodyEndY) {
            val rowOff = y * width
            var leftDeviates = false
            var rightDeviates = false
            for (c in 0 until edgeStripCols) {
                if (abs(lum[rowOff + c] - bgLum) > EDGE_LUM_DELTA) {
                    leftDeviates = true
                }
                if (abs(lum[rowOff + (width - 1 - c)] - bgLum) > EDGE_LUM_DELTA) {
                    rightDeviates = true
                }
            }
            if (leftDeviates) leftActiveRows += 1
            if (rightDeviates) rightActiveRows += 1
            bodyRows += 1
        }

        val leftEdgeActivity = if (bodyRows > 0) leftActiveRows.toFloat() / bodyRows.toFloat() else 0f
        val rightEdgeActivity = if (bodyRows > 0) rightActiveRows.toFloat() / bodyRows.toFloat() else 0f
        val leftClip = leftEdgeActivity >= EDGE_ACTIVITY_THRESHOLD && contrastRatio >= 1.8f
        val rightClip = rightEdgeActivity >= EDGE_ACTIVITY_THRESHOLD && contrastRatio >= 1.8f
        val overflowEdge = when {
            leftClip && rightClip -> "both"
            rightClip -> "right"
            leftClip -> "left"
            else -> "none"
        }
        val horizontalOverflowDetected = overflowEdge != "none"

        // High-density text-band & barcode/QR periodicity estimation
        val minTransitionsForText = max(4, width / 24)
        val maxTransitionsForText = max(minTransitionsForText + 2, (width * 0.72f).toInt())
        val isTextRow = BooleanArray(height)
        val rowTransitions = IntArray(height)
        var textRowCount = 0
        var highContrastBarcodeRows = 0

        for (y in 0 until height) {
            val rowOff = y * width
            var transitions = 0
            var sharpTransitions = 0
            for (x in 1 until width) {
                val delta = abs(lum[rowOff + x] - lum[rowOff + x - 1])
                if (delta >= STROKE_LUM_DELTA) {
                    transitions += 1
                }
                if (delta >= 0.45f) {
                    sharpTransitions += 1
                }
            }
            rowTransitions[y] = transitions
            if (transitions in minTransitionsForText..maxTransitionsForText) {
                isTextRow[y] = true
                textRowCount += 1
            }
            if (sharpTransitions >= max(10, width / 10)) {
                highContrastBarcodeRows += 1
            }
        }

        // Cluster contiguous text-stroke rows into horizontal text bands (allowing 1-row descender gap)
        var estimatedTextBands = 0
        var inBand = false
        var gapRows = 0
        for (y in 0 until height) {
            if (isTextRow[y]) {
                if (!inBand) {
                    estimatedTextBands += 1
                    inBand = true
                }
                gapRows = 0
            } else if (inBand) {
                gapRows += 1
                if (gapRows > 1) {
                    inBand = false
                    gapRows = 0
                }
            }
        }

        val textDensityScore = (textRowCount.toFloat() / height.toFloat()).coerceIn(0f, 1f)
        val barcodeOrQrLikely = contrastRatio >= 7.0f &&
            highContrastBarcodeRows >= max(6, (height * 0.14f).toInt())

        val safeW = originalWidthPx.coerceAtLeast(width)
        val safeH = originalHeightPx.coerceAtLeast(height)
        val aspectRatio = if (safeH > 0) safeW.toFloat() / safeH.toFloat() else 0f

        return VisionLayoutMetrics(
            widthPx = safeW,
            heightPx = safeH,
            aspectRatio = aspectRatio,
            meanLuminance = meanLum,
            darkLuminanceP05 = p05,
            lightLuminanceP95 = p95,
            contrastRatio = contrastRatio,
            isDarkSurface = isDarkSurface,
            lowContrastWarning = lowContrastWarning,
            horizontalOverflowDetected = horizontalOverflowDetected,
            overflowEdge = overflowEdge,
            leftEdgeActivity = leftEdgeActivity,
            rightEdgeActivity = rightEdgeActivity,
            estimatedTextBands = estimatedTextBands,
            textDensityScore = textDensityScore,
            barcodeOrQrLikely = barcodeOrQrLikely
        )
    }

    private fun buildCompactSummary(
        metrics: VisionLayoutMetrics,
        sanitizedOcr: String,
        receiptTotalHint: String?,
        captureKind: String
    ): String {
        val parts = ArrayList<String>(8)
        parts.add("dim=${metrics.widthPx}x${metrics.heightPx}")
        parts.add(String.format(Locale.US, "ar=%.2f", metrics.aspectRatio))
        parts.add(String.format(Locale.US, "contrast=%.1f", metrics.contrastRatio))
        parts.add("theme=${if (metrics.isDarkSurface) "dark" else "light"}")
        parts.add("bands=${metrics.estimatedTextBands}")
        parts.add("overflow_x=${metrics.overflowEdge}")
        if (metrics.barcodeOrQrLikely || captureKind == "label_qr" || captureKind == "barcode") {
            if (metrics.barcodeOrQrLikely) {
                parts.add("code=detected")
            }
        }
        if (!receiptTotalHint.isNullOrBlank()) {
            parts.add("total=$receiptTotalHint")
        }
        val base = parts.joinToString(",")
        val full = if (sanitizedOcr.isNotBlank()) {
            "$base,ocr=$sanitizedOcr"
        } else {
            base
        }
        return VisionOcrSanitizer.stripControlAndForbiddenTokens(full, VisionOcrSanitizer.MAX_SUMMARY_CHARS)
    }

    /** Pure-Kotlin WCAG 2.1 sRGB linearized relative luminance (`0.0..1.0`). */
    internal fun argbToRelativeLuminance(argb: Int): Float {
        val r = ((argb ushr 16) and 0xFF) / 255.0
        val g = ((argb ushr 8) and 0xFF) / 255.0
        val b = (argb and 0xFF) / 255.0
        val rLin = srgbChannelToLinear(r)
        val gLin = srgbChannelToLinear(g)
        val bLin = srgbChannelToLinear(b)
        return (0.2126 * rLin + 0.7152 * gLin + 0.0722 * bLin).toFloat().coerceIn(0f, 1f)
    }

    private fun srgbChannelToLinear(channel: Double): Double =
        if (channel <= 0.03928) channel / 12.92 else ((channel + 0.055) / 1.055).pow(2.4)
}

// MARK: - Fail-Closed Strictly On-Device Offline Speech Recognizer (API 31+, 0 B Egress)

enum class OfflineSpeechAvailabilityStatus {
    READY_ON_DEVICE,
    UNAVAILABLE_API_BELOW_31,
    UNAVAILABLE_NO_OFFLINE_PACK,
    UNAVAILABLE_NO_PERMISSION
}

data class OfflineSpeechAvailabilityReport(
    val status: OfflineSpeechAvailabilityStatus,
    val available: Boolean,
    val cloudFallbackBlocked: Boolean = true,
    val cloudEgressBytes: Long = 0L,
    val statusMessage: String
)

sealed interface OfflineSpeechState {
    data object Idle : OfflineSpeechState
    data class Listening(val partialTranscript: String = "") : OfflineSpeechState
    data class FinalResult(val transcript: String) : OfflineSpeechState

    /**
     * Honest fail-closed state (AGENTS.md Rule 3): emitted whenever API < 31, the offline speech
     * pack is unavailable, or the recognizer reports an unsupported offline locale. Cloud Google
     * speech servers are NEVER contacted (`0 B` egress).
     */
    data class BlockedOfflineUnavailable(
        val reason: String = AndroidOfflineSpeechRecognizer.OFFLINE_SPEECH_UNAVAILABLE_MESSAGE,
        val cloudEgressBytes: Long = 0L
    ) : OfflineSpeechState

    data class Error(
        val message: String,
        val errorCode: Int? = null,
        val cloudEgressBytes: Long = 0L
    ) : OfflineSpeechState
}

/**
 * Strictly on-device Android offline STT wrapper built exclusively on API 31+
 * `SpeechRecognizer.createOnDeviceSpeechRecognizer(context)` +
 * `RecognizerIntent.EXTRA_PREFER_OFFLINE = true`.
 *
 * Security & privacy invariant (AGENTS.md Rule 3):
 * - NEVER calls `SpeechRecognizer.createSpeechRecognizer(context)` (cloud Google Speech).
 * - Fails closed with [OFFLINE_SPEECH_UNAVAILABLE_MESSAGE] whenever on-device recognition is
 *   unavailable or an offline language pack is missing (`0 B` cloud egress).
 */
class AndroidOfflineSpeechRecognizer(
    private val context: Context,
    private val onPartialTranscript: (String) -> Unit = {},
    private val onFinalTranscript: (String) -> Unit = {},
    private val onStateChanged: (OfflineSpeechState) -> Unit = {}
) {
    private val appContext: Context = context.applicationContext ?: context
    private val _state = MutableStateFlow<OfflineSpeechState>(OfflineSpeechState.Idle)
    val state: StateFlow<OfflineSpeechState> = _state.asStateFlow()

    private var recognizer: SpeechRecognizer? = null
    private var latestPartial: String = ""

    /** Probes current device capability and permission posture without network access. */
    fun probeAvailability(): OfflineSpeechAvailabilityReport {
        val sdkInt = Build.VERSION.SDK_INT
        val onDeviceAvailable = if (sdkInt >= Build.VERSION_CODES.S) {
            runCatching { SpeechRecognizer.isOnDeviceRecognitionAvailable(appContext) }
                .getOrDefault(false)
        } else {
            false
        }
        val hasMicPerm = ContextCompat.checkSelfPermission(
            appContext,
            Manifest.permission.RECORD_AUDIO
        ) == PackageManager.PERMISSION_GRANTED
        return evaluateAvailability(
            sdkInt = sdkInt,
            onDeviceRecognitionAvailable = onDeviceAvailable,
            hasRecordAudioPermission = hasMicPerm
        )
    }

    /**
     * Starts strictly on-device offline speech recognition on the Android main thread.
     *
     * Returns `true` only if the API 31+ on-device recognizer started cleanly; otherwise fails
     * closed into [OfflineSpeechState.BlockedOfflineUnavailable] with `0 B` cloud egress and
     * returns `false`.
     */
    @SuppressLint("InlinedApi")
    fun startListening(locale: Locale = Locale.getDefault()): Boolean {
        val report = probeAvailability()
        if (!report.available) {
            emitState(
                OfflineSpeechState.BlockedOfflineUnavailable(
                    reason = report.statusMessage,
                    cloudEgressBytes = 0L
                )
            )
            return false
        }

        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) {
            emitState(
                OfflineSpeechState.BlockedOfflineUnavailable(
                    reason = OFFLINE_SPEECH_UNAVAILABLE_MESSAGE,
                    cloudEgressBytes = 0L
                )
            )
            return false
        }

        destroyRecognizerOnly()
        latestPartial = ""

        val onDeviceRecognizer = try {
            // Privacy invariant: strictly createOnDeviceSpeechRecognizer — NEVER cloud createSpeechRecognizer.
            SpeechRecognizer.createOnDeviceSpeechRecognizer(appContext)
        } catch (_: Throwable) {
            emitState(
                OfflineSpeechState.BlockedOfflineUnavailable(
                    reason = OFFLINE_SPEECH_UNAVAILABLE_MESSAGE,
                    cloudEgressBytes = 0L
                )
            )
            return false
        }

        onDeviceRecognizer.setRecognitionListener(object : RecognitionListener {
            override fun onReadyForSpeech(params: Bundle?) {
                emitState(OfflineSpeechState.Listening(partialTranscript = ""))
            }

            override fun onBeginningOfSpeech() = Unit
            override fun onRmsChanged(rmsdB: Float) = Unit
            override fun onBufferReceived(buffer: ByteArray?) = Unit
            override fun onEndOfSpeech() = Unit

            override fun onError(error: Int) {
                destroyRecognizerOnly()
                emitState(mapRecognizerErrorToState(error))
            }

            override fun onResults(results: Bundle?) {
                val matches = results?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)
                val transcript = matches?.firstOrNull()?.trim().orEmpty().ifEmpty { latestPartial.trim() }
                destroyRecognizerOnly()
                if (transcript.isNotEmpty()) {
                    emitState(OfflineSpeechState.FinalResult(transcript))
                    onFinalTranscript(transcript)
                } else {
                    emitState(OfflineSpeechState.Idle)
                }
            }

            override fun onPartialResults(partialResults: Bundle?) {
                val partial = partialResults
                    ?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)
                    ?.firstOrNull()
                    ?.trim()
                    .orEmpty()
                if (partial.isNotEmpty()) {
                    latestPartial = partial
                    emitState(OfflineSpeechState.Listening(partialTranscript = partial))
                    onPartialTranscript(partial)
                }
            }

            override fun onEvent(eventType: Int, params: Bundle?) = Unit
        })

        recognizer = onDeviceRecognizer
        emitState(OfflineSpeechState.Listening(partialTranscript = ""))

        return try {
            val intent = buildOfflineRecognizerIntent(locale)
            onDeviceRecognizer.startListening(intent)
            true
        } catch (_: Throwable) {
            destroyRecognizerOnly()
            emitState(
                OfflineSpeechState.BlockedOfflineUnavailable(
                    reason = OFFLINE_SPEECH_UNAVAILABLE_MESSAGE,
                    cloudEgressBytes = 0L
                )
            )
            false
        }
    }

    fun stopListening() {
        runCatching { recognizer?.stopListening() }
    }

    fun cancel() {
        destroyRecognizerOnly()
        latestPartial = ""
        emitState(OfflineSpeechState.Idle)
    }

    fun destroy() {
        cancel()
    }

    private fun destroyRecognizerOnly() {
        runCatching { recognizer?.cancel() }
        runCatching { recognizer?.destroy() }
        recognizer = null
    }

    private fun emitState(next: OfflineSpeechState) {
        _state.value = next
        onStateChanged(next)
    }

    companion object {
        const val MIN_ON_DEVICE_STT_API: Int = 31
        const val EXTRA_PREFER_OFFLINE_KEY: String = "android.speech.extra.PREFER_OFFLINE"
        const val OFFLINE_SPEECH_UNAVAILABLE_MESSAGE: String =
            "On-device offline speech pack unavailable; cloud STT blocked (0 B egress)"
        const val MIC_PERMISSION_REQUIRED_MESSAGE: String =
            "Microphone permission (RECORD_AUDIO) required for on-device offline speech; cloud STT blocked (0 B egress)"

        // Numeric error codes from android.speech.SpeechRecognizer (pure-Kotlin constants for JVM tests).
        const val ERROR_NETWORK_TIMEOUT_CODE: Int = 1
        const val ERROR_NETWORK_CODE: Int = 2
        const val ERROR_SPEECH_TIMEOUT_CODE: Int = 6
        const val ERROR_NO_MATCH_CODE: Int = 7
        const val ERROR_INSUFFICIENT_PERMISSIONS_CODE: Int = 9
        const val ERROR_LANGUAGE_NOT_SUPPORTED_CODE: Int = 12
        const val ERROR_LANGUAGE_UNAVAILABLE_CODE: Int = 13
        const val ERROR_CANNOT_CHECK_SUPPORT_CODE: Int = 14
        const val ERROR_CANNOT_LISTEN_TO_DOWNLOAD_EVENTS_CODE: Int = 15

        /**
         * Pure-Kotlin availability policy evaluator so fail-closed offline STT behavior is
         * exhaustively verifiable in JVM unit tests without an Android runtime.
         */
        fun evaluateAvailability(
            sdkInt: Int,
            onDeviceRecognitionAvailable: Boolean,
            hasRecordAudioPermission: Boolean
        ): OfflineSpeechAvailabilityReport = when {
            sdkInt < MIN_ON_DEVICE_STT_API -> OfflineSpeechAvailabilityReport(
                status = OfflineSpeechAvailabilityStatus.UNAVAILABLE_API_BELOW_31,
                available = false,
                cloudFallbackBlocked = true,
                cloudEgressBytes = 0L,
                statusMessage = OFFLINE_SPEECH_UNAVAILABLE_MESSAGE
            )
            !onDeviceRecognitionAvailable -> OfflineSpeechAvailabilityReport(
                status = OfflineSpeechAvailabilityStatus.UNAVAILABLE_NO_OFFLINE_PACK,
                available = false,
                cloudFallbackBlocked = true,
                cloudEgressBytes = 0L,
                statusMessage = OFFLINE_SPEECH_UNAVAILABLE_MESSAGE
            )
            !hasRecordAudioPermission -> OfflineSpeechAvailabilityReport(
                status = OfflineSpeechAvailabilityStatus.UNAVAILABLE_NO_PERMISSION,
                available = false,
                cloudFallbackBlocked = true,
                cloudEgressBytes = 0L,
                statusMessage = MIC_PERMISSION_REQUIRED_MESSAGE
            )
            else -> OfflineSpeechAvailabilityReport(
                status = OfflineSpeechAvailabilityStatus.READY_ON_DEVICE,
                available = true,
                cloudFallbackBlocked = true,
                cloudEgressBytes = 0L,
                statusMessage = "On-device offline speech recognizer ready (API $sdkInt, 0 B egress)"
            )
        }

        /** Maps raw `SpeechRecognizer` error codes to fail-closed offline states (zero cloud retry). */
        fun mapRecognizerErrorToState(errorCode: Int): OfflineSpeechState = when (errorCode) {
            ERROR_LANGUAGE_NOT_SUPPORTED_CODE,
            ERROR_LANGUAGE_UNAVAILABLE_CODE,
            ERROR_CANNOT_CHECK_SUPPORT_CODE,
            ERROR_CANNOT_LISTEN_TO_DOWNLOAD_EVENTS_CODE,
            ERROR_NETWORK_CODE,
            ERROR_NETWORK_TIMEOUT_CODE -> OfflineSpeechState.BlockedOfflineUnavailable(
                reason = OFFLINE_SPEECH_UNAVAILABLE_MESSAGE,
                cloudEgressBytes = 0L
            )
            ERROR_INSUFFICIENT_PERMISSIONS_CODE -> OfflineSpeechState.BlockedOfflineUnavailable(
                reason = MIC_PERMISSION_REQUIRED_MESSAGE,
                cloudEgressBytes = 0L
            )
            ERROR_NO_MATCH_CODE,
            ERROR_SPEECH_TIMEOUT_CODE -> OfflineSpeechState.Error(
                message = "No local speech detected (0 B egress).",
                errorCode = errorCode,
                cloudEgressBytes = 0L
            )
            else -> OfflineSpeechState.Error(
                message = "On-device offline speech stopped (code $errorCode; cloud STT blocked, 0 B egress).",
                errorCode = errorCode,
                cloudEgressBytes = 0L
            )
        }

        /** Pure-Kotlin intent extras descriptor guaranteeing `EXTRA_PREFER_OFFLINE = true`. */
        fun buildOfflineIntentExtras(locale: Locale = Locale.getDefault()): Map<String, Any> = mapOf(
            "android.speech.extra.LANGUAGE_MODEL" to "free_form",
            "android.speech.extra.LANGUAGE" to locale.toLanguageTag(),
            "android.speech.extra.PARTIAL_RESULTS" to true,
            EXTRA_PREFER_OFFLINE_KEY to true
        )

        /** Builds the live Android `RecognizerIntent` enforcing `EXTRA_PREFER_OFFLINE = true`. */
        fun buildOfflineRecognizerIntent(locale: Locale = Locale.getDefault()): Intent =
            Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH).apply {
                putExtra(
                    RecognizerIntent.EXTRA_LANGUAGE_MODEL,
                    RecognizerIntent.LANGUAGE_MODEL_FREE_FORM
                )
                putExtra(RecognizerIntent.EXTRA_LANGUAGE, locale.toLanguageTag())
                putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true)
                putExtra(RecognizerIntent.EXTRA_PREFER_OFFLINE, true)
            }
    }
}
