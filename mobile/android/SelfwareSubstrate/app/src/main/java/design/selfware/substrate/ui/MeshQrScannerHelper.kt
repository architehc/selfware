package design.selfware.substrate.ui

import android.Manifest
import android.app.Activity
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.hardware.camera2.CameraManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.ContentPaste
import androidx.compose.material.icons.filled.QrCodeScanner
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import design.selfware.substrate.bridge.AndroidLocalVisionFastOcr
import design.selfware.substrate.bridge.DeviceMeshHubClient
import design.selfware.substrate.bridge.VisionOcrSanitizer
import java.net.URI
import java.util.Locale

/** Result of strictly validating a scanned or pasted `selfware://mesh/pair?...` QR payload. */
sealed interface MeshQrValidationResult {
    data class Valid(
        val pairingUri: String,
        val endpoint: String,
        val desktopPubkeyHex: String,
        val tlsFingerprintSha256Hex: String?
    ) : MeshQrValidationResult

    data class Invalid(val reason: String) : MeshQrValidationResult
}

/** Honest local probe of Android camera & offline QR intent availability (`0 B` cloud egress). */
data class AndroidCameraQrCapability(
    val hasCameraHardware: Boolean,
    val cameraPermissionGranted: Boolean,
    val hasOfflineQrIntentHandler: Boolean,
    val scannerBackend: String,
    val cloudEgressBytes: Long = 0L
)

/**
 * Sovereign zero-dependency Android QR pairing validator & native camera/intent helper (`0 B` egress).
 *
 * Uses strictly standard Android SDK APIs (`CameraManager`, `ActivityResultContracts`,
 * `ClipboardManager`, and optional local offline QR intent handler) with ZERO unvendored Gradle
 * dependencies, validating every scanned payload against `selfware://mesh/pair?...`, 64-hex `pk=`,
 * pinned HTTPS/loopback transport policy, and RFC-1918/loopback/Tailscale sovereign host bounds.
 */
object MeshQrScannerHelper {
    const val OFFLINE_QR_SCAN_INTENT_ACTION: String = "com.google.zxing.client.android.SCAN"
    const val MAX_QR_PAYLOAD_BYTES: Int = 2048

    private val ENDPOINT_PARAM_KEYS: Set<String> = setOf("ep", "endpoint", "url")
    private val PUBKEY_PARAM_KEYS: Set<String> = setOf("pk", "desktop_pubkey_hex", "desktop_public_key_hex", "pubkey")
    private val TLS_FP_PARAM_KEYS: Set<String> = setOf("tls_fp", "tls_cert_sha256_hex", "cert_sha256", "tls_fingerprint")

    /**
     * Validates a raw scanned QR payload strictly before it can populate pairing state.
     * Rejects oversize payloads (>2048 B), control/BiDi smuggling, duplicate query parameter pollution,
     * non-`selfware://mesh/pair?...` URIs, missing 64-hex `pk=`, non-loopback cleartext `http://`,
     * Cloud IMDS (`169.254.169.254`, `100.100.100.200`) and public WAN endpoints fail closed.
     * Defaults [allowTailnet] to `false` to enforce Strict LAN Only mode (RFC-1918 + loopback, Lean 4 `LM1`),
     * permitting `100.64.0.0/10` and `*.ts.net` only when explicitly opted in (`allowTailnet = true`).
     */
    fun validatePairingUri(raw: String, allowTailnet: Boolean = false): MeshQrValidationResult {
        val trimmed = raw.trim()
        if (trimmed.isEmpty()) {
            return MeshQrValidationResult.Invalid("Blocked: QR payload is empty.")
        }
        if (trimmed.toByteArray(Charsets.UTF_8).size > MAX_QR_PAYLOAD_BYTES) {
            return MeshQrValidationResult.Invalid("Blocked: QR payload exceeded 2048-byte maximum pairing URI limit.")
        }
        if (containsForbiddenControlOrBidi(trimmed)) {
            return MeshQrValidationResult.Invalid(
                "Blocked: QR payload contains control, invisible, or BiDi characters."
            )
        }
        val uri = try {
            URI(trimmed)
        } catch (err: Exception) {
            return MeshQrValidationResult.Invalid("Blocked: Malformed pairing URI (${err.message ?: "parse error"}).")
        }
        if (!uri.scheme.equals("selfware", ignoreCase = true) ||
            !uri.host.equals("mesh", ignoreCase = true) ||
            uri.path != "/pair"
        ) {
            return MeshQrValidationResult.Invalid(
                "Blocked: QR code is not a selfware://mesh/pair?... pairing link."
            )
        }
        val dupParam = detectDuplicateQueryParameter(uri.rawQuery)
        if (dupParam != null) {
            return MeshQrValidationResult.Invalid(
                "Blocked: QR pairing URI contains duplicate '$dupParam' query parameter (parameter pollution)."
            )
        }

        val staged = try {
            DeviceMeshHubClient.parseQrPinnedPendingSessionOrThrow(
                pairingUri = trimmed,
                deviceId = "qr-preflight",
                allowTailnet = allowTailnet
            )
        } catch (err: Throwable) {
            return MeshQrValidationResult.Invalid(
                err.message?.takeIf { it.isNotBlank() } ?: "Blocked: Pairing URI failed QR-pin validation."
            )
        }

        if (!allowTailnet && isTailscaleEndpointHostSyntax(staged.endpoint)) {
            return MeshQrValidationResult.Invalid(
                "Blocked: Tailscale overlay (100.64.0.0/10 or *.ts.net) requires Sovereign Tailnet opt-in in Control Plane."
            )
        }
        if (!isAllowedSovereignEndpointHostSyntax(staged.endpoint, allowTailnet = allowTailnet)) {
            return MeshQrValidationResult.Invalid(
                "Blocked: Pairing endpoint '${staged.endpoint}' is outside sovereign RFC-1918 / loopback / Tailscale bounds."
            )
        }

        return MeshQrValidationResult.Valid(
            pairingUri = trimmed,
            endpoint = staged.endpoint,
            desktopPubkeyHex = staged.desktopPubkeyHex,
            tlsFingerprintSha256Hex = staged.tlsCertFingerprintSha256Hex
        )
    }

    private fun detectDuplicateQueryParameter(rawQuery: String?): String? {
        if (rawQuery.isNullOrBlank()) return null
        var epCount = 0
        var pkCount = 0
        var tlsCount = 0
        for (part in rawQuery.split('&')) {
            if (part.isEmpty()) continue
            val key = part.substringBefore('=').trim().lowercase(Locale.US)
            if (key in ENDPOINT_PARAM_KEYS) epCount += 1
            if (key in PUBKEY_PARAM_KEYS) pkCount += 1
            if (key in TLS_FP_PARAM_KEYS) tlsCount += 1
        }
        return when {
            epCount > 1 -> "ep"
            pkCount > 1 -> "pk"
            tlsCount > 1 -> "tls_fp"
            else -> null
        }
    }

    /** Probes camera hardware, runtime `CAMERA` permission, and offline QR intent availability locally. */
    fun probeCameraCapability(context: Context): AndroidCameraQrCapability {
        val pm = context.packageManager
        val hasCameraFeature = runCatching {
            pm.hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY) ||
                ((context.getSystemService(Context.CAMERA_SERVICE) as? CameraManager)?.cameraIdList?.isNotEmpty() == true)
        }.getOrDefault(false)
        val permissionGranted = ContextCompat.checkSelfPermission(
            context,
            Manifest.permission.CAMERA
        ) == PackageManager.PERMISSION_GRANTED
        val qrIntent = buildOfflineQrScanIntent()
        val hasIntentHandler = runCatching {
            qrIntent.resolveActivity(pm) != null
        }.getOrDefault(false)
        val backend = when {
            hasIntentHandler -> "android_offline_qr_intent_plus_camera"
            hasCameraFeature -> "android_camera_preview_plus_validated_paste"
            else -> "validated_paste_fallback_no_camera"
        }
        return AndroidCameraQrCapability(
            hasCameraHardware = hasCameraFeature,
            cameraPermissionGranted = permissionGranted,
            hasOfflineQrIntentHandler = hasIntentHandler,
            scannerBackend = backend,
            cloudEgressBytes = 0L
        )
    }

    /** Builds an offline local QR scan Intent (strictly `QR_CODE_MODE`). */
    fun buildOfflineQrScanIntent(): Intent = Intent(OFFLINE_QR_SCAN_INTENT_ACTION).apply {
        putExtra("SCAN_MODE", "QR_CODE_MODE")
        putExtra("PROMPT_MESSAGE", "Scan Selfware desktop pairing QR (0 B cloud)")
    }

    /** Extracts a scanned QR payload string from an Activity result [Intent], if present. */
    fun extractQrResultFromIntent(data: Intent?): String? {
        if (data == null) return null
        val direct = data.getStringExtra("SCAN_RESULT")
            ?: data.getStringExtra(Intent.EXTRA_TEXT)
            ?: data.dataString
        return direct?.trim()?.takeIf { it.isNotEmpty() }
    }

    /** Returns `true` iff `host` is a canonical RFC-1123 `*.ts.net` Tailscale MagicDNS hostname (`>= 3` labels). */
    fun isCanonicalTailscaleMagicDnsHost(host: String): Boolean {
        val lower = host.trim().lowercase(Locale.US)
        if (!lower.endsWith(".ts.net") || lower.length > 253) return false
        val labels = lower.split('.')
        if (labels.size < 3) return false
        return labels.all { label ->
            label.isNotEmpty() &&
                label.length <= 63 &&
                !label.startsWith('-') &&
                !label.endsWith('-') &&
                label.all { ch -> ch in 'a'..'z' || ch in '0'..'9' || ch == '-' }
        }
    }

    /** Returns `true` iff [endpointUrl] targets Tailscale CGNAT (`100.64.0.0/10` \ `100.100.100.200`, incl. `::ffff:`) or `*.ts.net`. */
    fun isTailscaleEndpointHostSyntax(endpointUrl: String): Boolean {
        return DeviceMeshHubClient.isTailscaleEndpointHost(endpointUrl)
    }

    /** Pure-Kotlin sovereign host check rejecting public WAN, IMDS, and obfuscated IPs before network I/O. */
    internal fun isAllowedSovereignEndpointHostSyntax(
        endpointUrl: String,
        allowTailnet: Boolean = false
    ): Boolean {
        val parsed = runCatching { URI(endpointUrl.trim()) }.getOrNull() ?: return false
        val rawHost = parsed.host?.removeSurrounding("[", "]")?.trim()?.lowercase(Locale.US) ?: return false
        if (rawHost.isEmpty()) return false
        if (rawHost == "localhost" || rawHost == "::1" || rawHost == "0:0:0:0:0:0:0:1") return true
        val cleanNoDot = rawHost.trimEnd('.')
        if (cleanNoDot == "ts.net" || cleanNoDot.endsWith(".ts.net")) {
            return allowTailnet && isCanonicalTailscaleMagicDnsHost(rawHost)
        }
        if ((rawHost.endsWith(".local") || rawHost.endsWith(".lan")) &&
            !rawHost.startsWith(".") &&
            !rawHost.contains("..") &&
            rawHost.split('.').size >= 2
        ) {
            return true
        }
        if (rawHost.contains(':')) {
            if (!design.selfware.substrate.bridge.AirGapNetworkController.isAllowedSovereignMeshIpLiteral(rawHost)) {
                return false
            }
            if (!allowTailnet && design.selfware.substrate.bridge.AirGapNetworkController.isTailscaleCgnatIpLiteral(rawHost)) {
                return false
            }
            return true
        }
        val parts = rawHost.split('.')
        if (parts.size == 4 && parts.all { p -> p.isNotEmpty() && p.all { it in '0'..'9' } && (p.length == 1 || !p.startsWith('0')) }) {
            val octets = parts.map { it.toIntOrNull() ?: return false }
            if (octets.any { it !in 0..255 }) return false
            val (a, b, c, d) = octets
            if (a == 169 && b == 254) return false // AWS/GCP/Azure IMDS
            if (a == 100 && b == 100 && c == 100 && d == 200) return false // Alibaba IMDS
            if (a == 127) return true // Loopback
            if (a == 10) return true // RFC-1918
            if (a == 172 && b in 16..31) return true // RFC-1918
            if (a == 192 && b == 168) return true // RFC-1918
            if (a == 100 && b in 64..127) return allowTailnet // Tailscale CGNAT (opt-in policy)
            return false
        }
        return false
    }

    private fun containsForbiddenControlOrBidi(raw: String): Boolean {
        var idx = 0
        while (idx < raw.length) {
            val cp = raw.codePointAt(idx)
            if (Character.isISOControl(cp) || VisionOcrSanitizer.isInvisibleOrBidi(cp)) {
                return true
            }
            idx += Character.charCount(cp)
        }
        return false
    }
}

/**
 * Sovereign Android QR pairing scanner dialog launched from `ModelManagerScreen`'s `"Scan Pair QR"` button.
 *
 * Uses native Android camera permission + local offline QR scanner Intent (when installed) +
 * local camera frame verification (`0 B` egress) alongside one-tap clipboard & validated paste fallback.
 */
@Composable
fun MeshQrScannerDialog(
    allowTailnet: Boolean = false,
    onValidatedUriCaptured: (String) -> Unit,
    onDismiss: () -> Unit
) {
    val context = LocalContext.current
    var capability by remember { mutableStateOf(MeshQrScannerHelper.probeCameraCapability(context)) }
    var statusMessage by remember { mutableStateOf<String?>(null) }
    var isError by remember { mutableStateOf(false) }
    var manualFallbackInput by remember { mutableStateOf("") }

    fun handleScannedCandidate(raw: String) {
        when (val result = MeshQrScannerHelper.validatePairingUri(raw, allowTailnet = allowTailnet)) {
            is MeshQrValidationResult.Valid -> {
                isError = false
                statusMessage = null
                onValidatedUriCaptured(result.pairingUri)
                onDismiss()
            }
            is MeshQrValidationResult.Invalid -> {
                isError = true
                statusMessage = result.reason
            }
        }
    }

    val qrIntentLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.StartActivityForResult()
    ) { activityResult ->
        if (activityResult.resultCode == Activity.RESULT_OK) {
            val payload = MeshQrScannerHelper.extractQrResultFromIntent(activityResult.data)
            if (payload != null) {
                handleScannedCandidate(payload)
            } else {
                isError = true
                statusMessage = "QR scanner returned an empty payload."
            }
        } else {
            isError = false
            statusMessage = "QR scan cancelled — you can retry or paste the URI below."
        }
    }

    val cameraFrameLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.TakePicturePreview()
    ) { bitmap ->
        if (bitmap == null) {
            isError = false
            statusMessage = "Camera capture cancelled."
        } else {
            val analysis = AndroidLocalVisionFastOcr.analyzeBitmap(
                bitmap = bitmap,
                captureKind = "label_qr"
            )
            bitmap.recycle()
            isError = false
            statusMessage = if (analysis.metrics.barcodeOrQrLikely) {
                "QR pattern detected locally (${analysis.metrics.widthPx}x${analysis.metrics.heightPx}, 0 B cloud). " +
                    "No offline QR decoder app is installed; tap Paste from Clipboard or enter the URI below."
            } else {
                "Frame analyzed locally (0 B cloud) — no crisp QR pattern detected. Try again or paste the URI below."
            }
        }
    }

    val cameraPermissionLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestPermission()
    ) { granted ->
        capability = MeshQrScannerHelper.probeCameraCapability(context)
        if (!granted) {
            isError = true
            statusMessage = "Camera permission denied — paste the selfware://mesh/pair?... URI below instead."
        } else if (capability.hasOfflineQrIntentHandler) {
            runCatching { qrIntentLauncher.launch(MeshQrScannerHelper.buildOfflineQrScanIntent()) }
                .onFailure {
                    isError = true
                    statusMessage = "Unable to launch local QR scanner intent: ${it.message}"
                }
        } else if (capability.hasCameraHardware) {
            runCatching { cameraFrameLauncher.launch(null) }
                .onFailure {
                    isError = true
                    statusMessage = "Unable to open local camera capture: ${it.message}"
                }
        }
    }

    AlertDialog(
        onDismissRequest = onDismiss,
        containerColor = SelfwareColors.Panel,
        titleContentColor = SelfwareColors.TextPrimary,
        textContentColor = SelfwareColors.TextSecondary,
        title = {
            Text(
                text = "Scan Desktop Pair QR",
                style = MaterialTheme.typography.titleMedium
            )
        },
        text = {
            Column(
                modifier = Modifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                Text(
                    text = "Validates selfware://mesh/pair?... locally (RFC-1918 / loopback / Tailscale, pinned HTTPS, 0 B cloud egress).",
                    style = MaterialTheme.typography.bodySmall,
                    color = SelfwareColors.TextSecondary
                )
                Text(
                    text = "Scanner engine: ${capability.scannerBackend}",
                    style = SelfwareTypography.MonoCode,
                    color = SelfwareColors.TextMuted
                )

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Button(
                        onClick = {
                            if (!capability.cameraPermissionGranted) {
                                cameraPermissionLauncher.launch(Manifest.permission.CAMERA)
                            } else if (capability.hasOfflineQrIntentHandler) {
                                runCatching { qrIntentLauncher.launch(MeshQrScannerHelper.buildOfflineQrScanIntent()) }
                                    .onFailure {
                                        isError = true
                                        statusMessage = "Local QR intent failed: ${it.message}"
                                    }
                            } else if (capability.hasCameraHardware) {
                                runCatching { cameraFrameLauncher.launch(null) }
                                    .onFailure {
                                        isError = true
                                        statusMessage = "Camera capture unavailable: ${it.message}"
                                    }
                            } else {
                                isError = true
                                statusMessage = "No camera hardware detected; use Clipboard or manual URI paste."
                            }
                        },
                        enabled = capability.hasCameraHardware || capability.hasOfflineQrIntentHandler,
                        colors = ButtonDefaults.buttonColors(
                            containerColor = SelfwareColors.PhiAmber,
                            contentColor = contrastContentColor(SelfwareColors.PhiAmber)
                        ),
                        modifier = Modifier
                            .weight(1f)
                            .testTag("models_qr_dialog_launch_camera")
                    ) {
                        Icon(Icons.Default.QrCodeScanner, contentDescription = null)
                        Text(
                            text = if (capability.hasOfflineQrIntentHandler) " Open QR Scanner" else " Capture QR",
                            style = MaterialTheme.typography.labelMedium
                        )
                    }

                    OutlinedButton(
                        onClick = {
                            val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                            val clipText = cm?.primaryClip?.getItemAt(0)?.coerceToText(context)?.toString()?.trim().orEmpty()
                            if (clipText.isEmpty()) {
                                isError = true
                                statusMessage = "Clipboard is empty."
                            } else {
                                manualFallbackInput = clipText
                                handleScannedCandidate(clipText)
                            }
                        },
                        modifier = Modifier.testTag("models_qr_dialog_paste_clipboard")
                    ) {
                        Icon(Icons.Default.ContentPaste, contentDescription = null)
                        Text(" Paste", style = MaterialTheme.typography.labelMedium)
                    }
                }

                OutlinedTextField(
                    value = manualFallbackInput,
                    onValueChange = { manualFallbackInput = it },
                    placeholder = {
                        Text(
                            "selfware://mesh/pair?v=1&ep=https://…&pk=…",
                            style = SelfwareTypography.MonoCode,
                            color = SelfwareColors.TextMuted
                        )
                    },
                    textStyle = SelfwareTypography.MonoCode.copy(color = SelfwareColors.TextPrimary),
                    singleLine = true,
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("models_qr_dialog_manual_input")
                )

                if (!statusMessage.isNullOrBlank()) {
                    Text(
                        text = statusMessage.orEmpty(),
                        style = SelfwareTypography.MonoCode,
                        color = if (isError) HonestStatusLevel.BLOCKED.textColor() else HonestStatusLevel.PARTIAL.textColor(),
                        modifier = Modifier.testTag("models_qr_dialog_status")
                    )
                }
            }
        },
        confirmButton = {
            Button(
                onClick = { handleScannedCandidate(manualFallbackInput) },
                enabled = manualFallbackInput.isNotBlank(),
                modifier = Modifier.testTag("models_qr_dialog_validate_confirm")
            ) {
                Text("Validate URI")
            }
        },
        dismissButton = {
            TextButton(
                onClick = onDismiss,
                modifier = Modifier.testTag("models_qr_dialog_close")
            ) {
                Text("Close")
            }
        },
        modifier = Modifier.testTag("models_qr_scanner_dialog")
    )
}
