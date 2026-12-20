package design.selfware.substrate.ui

import android.app.job.JobScheduler
import android.content.Context
import android.content.pm.PackageManager
import android.hardware.biometrics.BiometricManager
import android.hardware.biometrics.BiometricPrompt
import android.os.Build
import android.os.CancellationSignal
import android.os.Handler
import android.os.Looper
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import android.security.keystore.StrongBoxUnavailableException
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
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.AccountTree
import androidx.compose.material.icons.filled.BatteryFull
import androidx.compose.material.icons.filled.Bolt
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Dashboard
import androidx.compose.material.icons.filled.Description
import androidx.compose.material.icons.filled.Fingerprint
import androidx.compose.material.icons.filled.GppBad
import androidx.compose.material.icons.filled.GridView
import androidx.compose.material.icons.filled.Link
import androidx.compose.material.icons.filled.LocalFireDepartment
import androidx.compose.material.icons.filled.Memory
import androidx.compose.material.icons.filled.MonitorHeart
import androidx.compose.material.icons.filled.NightsStay
import androidx.compose.material.icons.filled.OpenInFull
import androidx.compose.material.icons.filled.PushPin
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Shield
import androidx.compose.material.icons.filled.TableChart
import androidx.compose.material.icons.filled.Timeline
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material.icons.filled.VerifiedUser
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material.icons.filled.WbSunny
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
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
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import design.selfware.substrate.bridge.PrivacyLedger
import design.selfware.substrate.bridge.SovereignBackgroundScheduler
import design.selfware.substrate.bridge.SovereignBackgroundTaskKind
import design.selfware.substrate.bridge.SovereignOsSchedulerRegistrationReceipt
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import java.security.GeneralSecurityException
import java.security.KeyFactory
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.MessageDigest
import java.security.PrivateKey
import java.security.ProviderException
import java.security.SecureRandom
import java.security.Signature
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import java.security.spec.X509EncodedKeySpec
import java.util.Locale
import kotlin.coroutines.resume
import kotlin.math.abs

private val HbStudioCobaltFill = Color(0xFF1D4ED8)  // >= 7.1:1 w/ Color.White
private val HbStudioEmeraldFill = Color(0xFF065F46) // >= 7.8:1 w/ Color.White
private val HbStudioCrimsonFill = Color(0xFFBE123C) // >= 6.3:1 w/ Color.White
private val HbStudioAmberFill = Color(0xFF92400E)   // >= 7.0:1 w/ Color.White

// MARK: - Top-Level Studio Tokens & Tab (1:1 Parity with iOS)

object HeartbeatStudioTokens {
    const val ZERO_BYTES_NBSP: String = ZERO_BYTES_NBSP_LITERAL
    const val ZERO_BYTES_CLOUD_NBSP: String = "0\u00A0B Cloud"
    const val ZERO_BYTES_EGRESS_NBSP: String = "0\u00A0B Egress"
}

private const val ZERO_BYTES_NBSP_LITERAL: String = "0\u00A0B"

/**
 * The 3 unified Sovereign Heartbeat, Verified 6-Stage Data Pipeline & 12 Composable Synergies Studio tabs
 * (1:1 parity with iOS `HeartbeatStudioTab`).
 */
enum class HeartbeatStudioTab(
    val id: String,
    val title: String,
    val fullTitle: String,
    val icon: ImageVector
) {
    HEARTBEAT(
        id = "heartbeat",
        title = "Heartbeat",
        fullTitle = "Sovereign Heartbeat (HEARTBEAT.md · L0–L3)",
        icon = Icons.Default.MonitorHeart
    ),
    DATA_PIPELINE(
        id = "data_pipeline",
        title = "6-Stage ETL",
        fullTitle = "6-Stage Verified Data Pipeline & Golden Lab",
        icon = Icons.Default.AccountTree
    ),
    COMPOSABLE_SYNERGIES(
        id = "composable_synergies",
        title = "12 Synergies",
        fullTitle = "12 Novel Composable Cross-Domain Synergies",
        icon = Icons.Default.GridView
    )
}

// MARK: - 0. Full-Pixel Adjustable Spatial Canvas Budget (Lean SPATIAL1 1:1 Parity)

enum class HeartbeatSpatialMode(val wireName: String) {
    FULL_BENTO("full_bento"),
    COMPACT_STACK("compact_stack"),
    SPLIT_COCKPIT("split_cockpit"),
    IMMERSIVE_FOCUS("immersive_focus"),
    PIPELINE_FLOW("pipeline_flow")
}

@Immutable
data class HeartbeatViewportBudget(
    val totalArea: Int,
    val chromeArea: Int,
    val contentArea: Int,
    val mode: HeartbeatSpatialMode,
    val chromeCollapsed: Boolean,
    val columns: Int,
    val containerWidth: Int
) {
    val meetsCollapsed92PctFloor: Boolean
        get() = totalArea > 0 && contentArea * 100 >= totalArea * 92

    val meetsImmersive98PctFloor: Boolean
        get() = totalArea > 0 && contentArea * 100 >= totalArea * 98

    val usablePixelPercentage: Int
        get() = if (totalArea <= 0) 0 else (contentArea * 100) / totalArea
}

@Immutable
data class HeartbeatDualPaneSplit(
    val viewportWidth: Int,
    val viewportHeight: Int,
    val dividerWidth: Int,
    val leftRatioPct: Int,
    val leftBudget: HeartbeatViewportBudget,
    val rightBudget: HeartbeatViewportBudget
)

object HeartbeatStudioPixelMetrics {
    const val DUAL_PANE_THRESHOLD_WIDTH: Int = 700
    const val COLLAPSED_CHROME_MAX_PCT: Int = 8
    const val IMMERSIVE_FOCUS_CHROME_MAX_PCT: Int = 2
    const val MIN_READABLE_PANE_CELL_WIDTH: Int = 180
    const val COLLAPSED_THUMB_CAPSULE_HEIGHT_DP: Float = 48f
    const val COLLAPSED_BOTTOM_CHROME_FOOTPRINT_DP: Float = 56f

    fun maxColumnsForContainerWidth(containerWidth: Int): Int = when {
        containerWidth < 390 -> 1
        containerWidth < 600 -> 2
        containerWidth < 840 -> 3
        else -> 4
    }

    fun resolvePaneColumns(
        mode: HeartbeatSpatialMode,
        containerWidth: Int,
        requestedCols: Int
    ): Int = when (mode) {
        HeartbeatSpatialMode.COMPACT_STACK,
        HeartbeatSpatialMode.IMMERSIVE_FOCUS -> 1
        HeartbeatSpatialMode.FULL_BENTO,
        HeartbeatSpatialMode.SPLIT_COCKPIT,
        HeartbeatSpatialMode.PIPELINE_FLOW -> {
            val capped = minOf(requestedCols.coerceAtLeast(0), maxColumnsForContainerWidth(containerWidth))
            maxOf(1, capped)
        }
    }

    fun effectiveChromeArea(
        totalArea: Int,
        rawChromeArea: Int,
        mode: HeartbeatSpatialMode,
        chromeCollapsed: Boolean
    ): Int {
        val safeTotal = totalArea.coerceAtLeast(0)
        val safeRaw = rawChromeArea.coerceAtLeast(0)
        return if (chromeCollapsed) {
            val maxPct = if (mode == HeartbeatSpatialMode.IMMERSIVE_FOCUS) {
                IMMERSIVE_FOCUS_CHROME_MAX_PCT
            } else {
                COLLAPSED_CHROME_MAX_PCT
            }
            minOf(safeRaw, (safeTotal * maxPct) / 100)
        } else {
            minOf(safeRaw, safeTotal)
        }
    }

    fun buildViewportBudget(
        viewportWidth: Int,
        viewportHeight: Int,
        rawChromeArea: Int,
        mode: HeartbeatSpatialMode,
        chromeCollapsed: Boolean,
        containerWidth: Int,
        requestedCols: Int
    ): HeartbeatViewportBudget {
        val total = viewportWidth.coerceAtLeast(0) * viewportHeight.coerceAtLeast(0)
        val chrome = effectiveChromeArea(total, rawChromeArea, mode, chromeCollapsed)
        return HeartbeatViewportBudget(
            totalArea = total,
            chromeArea = chrome,
            contentArea = (total - chrome).coerceAtLeast(0),
            mode = mode,
            chromeCollapsed = chromeCollapsed,
            columns = resolvePaneColumns(mode, containerWidth, requestedCols),
            containerWidth = containerWidth
        )
    }

    fun canSplitDualPane(viewportWidth: Int): Boolean = viewportWidth >= DUAL_PANE_THRESHOLD_WIDTH

    fun clampSplitRatioPct(ratioPct: Int): Int = ratioPct.coerceIn(30, 70)

    fun splitDualPane(
        viewportWidth: Int,
        viewportHeight: Int,
        dividerWidth: Int,
        leftRatioPct: Int,
        chromeCollapsed: Boolean,
        rawChromeArea: Int,
        leftReqCols: Int,
        rightReqCols: Int
    ): HeartbeatDualPaneSplit {
        val usableW = (viewportWidth - dividerWidth.coerceAtLeast(0)).coerceAtLeast(0)
        val ratio = clampSplitRatioPct(leftRatioPct)
        val leftW = (usableW * ratio) / 100
        val rightW = usableW - leftW
        val leftB = buildViewportBudget(
            viewportWidth = leftW,
            viewportHeight = viewportHeight,
            rawChromeArea = rawChromeArea,
            mode = HeartbeatSpatialMode.SPLIT_COCKPIT,
            chromeCollapsed = chromeCollapsed,
            containerWidth = leftW,
            requestedCols = leftReqCols
        )
        val rightB = buildViewportBudget(
            viewportWidth = rightW,
            viewportHeight = viewportHeight,
            rawChromeArea = rawChromeArea,
            mode = HeartbeatSpatialMode.SPLIT_COCKPIT,
            chromeCollapsed = chromeCollapsed,
            containerWidth = rightW,
            requestedCols = rightReqCols
        )
        return HeartbeatDualPaneSplit(
            viewportWidth = viewportWidth,
            viewportHeight = viewportHeight,
            dividerWidth = dividerWidth,
            leftRatioPct = ratio,
            leftBudget = leftB,
            rightBudget = rightB
        )
    }

    fun canvasVerticalShare(
        viewportHeightDp: Float,
        chromeHeightDp: Float = COLLAPSED_BOTTOM_CHROME_FOOTPRINT_DP
    ): Double {
        if (viewportHeightDp <= 0f) return 0.0
        val usable = (viewportHeightDp - chromeHeightDp.coerceAtLeast(0f)).coerceAtLeast(0f)
        return (usable / viewportHeightDp).toDouble()
    }
}

// MARK: - 1. Sovereign Heartbeat Evaluator (Lean HB1 1:1 Parity)

enum class HeartbeatAutonomyLevel(
    val wireName: String,
    val rank: Int,
    val shortCode: String,
    val title: String,
    val plainEnglishDescription: String
) {
    L0_OBSERVE(
        wireName = "L0_observe",
        rank = 0,
        shortCode = "L0",
        title = "L0 Observe",
        plainEnglishDescription = "Read-only local observation; zero state mutations, 0 LLM tokens, 0 mW wake."
    ),
    L1_SAFE_TRANSFORM(
        wireName = "L1_safe_transform",
        rank = 1,
        shortCode = "L1",
        title = "L1 Safe Local",
        plainEnglishDescription = "Reversible local state transform (index, tag, roll-up); requires clean untainted input."
    ),
    L2_PROPOSE_CARD(
        wireName = "L2_propose_card",
        rank = 2,
        shortCode = "L2",
        title = "L2 Review Card",
        plainEnglishDescription = "Surfaces a non-mutating Quiet Pulse review card for human tap; safe even on tainted input."
    ),
    L3_IRREVERSIBLE_OR_VALUE(
        wireName = "L3_irreversible_or_value",
        rank = 3,
        shortCode = "L3",
        title = "L3 Irreversible",
        plainEnglishDescription = "Irreversible vault wipe, PQ sign, or value transfer; strictly requires live biometric + untainted input."
    )
}

/**
 * Cryptographic NIST P-256 (`secp256r1`) ECDSA-SHA256 hardware biometric receipt (`M2`).
 *
 * Replaces any UI boolean switch for L3 execution: L3 unlocks ONLY when [verify] validates a genuine
 * ASN.1 DER `SHA256withECDSA` signature over `selfware-heartbeat-l3:v1:{blueprintId}:{nonce}:{timestampMs}`
 * under a 256-bit P-256 EC public key.
 */
@Immutable
data class VerifiedHeartbeatBiometricReceipt(
    val blueprintId: String,
    val nonce: String,
    val timestampMs: Long,
    val publicKeySpkiDerHex: String,
    val signatureDerHex: String,
    val keystoreAlias: String = DEFAULT_KEYSTORE_ALIAS,
    val hardwarePosture: String = "android_keystore_p256"
) {
    val shortSignaturePrefix: String
        get() = signatureDerHex.trim().lowercase(Locale.US).take(12)

    fun canonicalTranscript(): String =
        canonicalTranscript(blueprintId = blueprintId, nonce = nonce, timestampMs = timestampMs)

    fun verify(
        expectedBlueprintId: String? = null,
        nowEpochMs: Long? = null
    ): Boolean {
        val cleanBlueprint = blueprintId.trim()
        val cleanNonce = nonce.trim()
        if (cleanBlueprint.isEmpty() || cleanBlueprint.contains(':')) return false
        if (expectedBlueprintId != null && cleanBlueprint != expectedBlueprintId.trim()) return false
        if (cleanNonce.length < MIN_NONCE_CHARS || cleanNonce.contains(':')) return false
        if (timestampMs <= 0L) return false
        if (nowEpochMs != null && abs(nowEpochMs - timestampMs) > MAX_RECEIPT_SKEW_MS) return false

        val pubBytes = decodeStrictHex(publicKeySpkiDerHex) ?: return false
        val sigBytes = decodeStrictHex(signatureDerHex) ?: return false
        if (pubBytes.isEmpty() || sigBytes.isEmpty()) return false

        return runCatching {
            val keyFactory = KeyFactory.getInstance("EC")
            val pubKey = keyFactory.generatePublic(X509EncodedKeySpec(pubBytes)) as? ECPublicKey
                ?: return false
            if (pubKey.params.curve.field.fieldSize != 256) return false
            val verifier = Signature.getInstance(SIGN_ALGORITHM)
            verifier.initVerify(pubKey)
            verifier.update(canonicalTranscriptBytes(cleanBlueprint, cleanNonce, timestampMs))
            verifier.verify(sigBytes)
        }.getOrDefault(false)
    }

    companion object {
        const val TRANSCRIPT_PREFIX: String = "selfware-heartbeat-l3:v1"
        const val DEFAULT_BLUEPRINT_ID: String = "hb_l3_foreground_gate"
        const val DEFAULT_KEYSTORE_ALIAS: String = "selfware.heartbeat.l3.p256.v1"
        const val SIGN_ALGORITHM: String = "SHA256withECDSA"
        const val MIN_NONCE_CHARS: Int = 16
        const val MAX_RECEIPT_SKEW_MS: Long = 5L * 60L * 1000L

        fun canonicalTranscript(
            blueprintId: String,
            nonce: String,
            timestampMs: Long
        ): String = "$TRANSCRIPT_PREFIX:${blueprintId.trim()}:${nonce.trim()}:$timestampMs"

        fun canonicalTranscriptBytes(
            blueprintId: String,
            nonce: String,
            timestampMs: Long
        ): ByteArray = canonicalTranscript(blueprintId, nonce, timestampMs).toByteArray(Charsets.UTF_8)

        fun generateNonceHex(byteLength: Int = 16): String {
            val bytes = ByteArray(byteLength.coerceAtLeast(8))
            SecureRandom().nextBytes(bytes)
            return encodeHex(bytes)
        }

        fun encodeHex(bytes: ByteArray): String =
            bytes.joinToString("") { b -> "%02x".format(b) }

        fun decodeStrictHex(rawHex: String): ByteArray? {
            val clean = rawHex.trim().lowercase(Locale.US)
            if (clean.isEmpty() || clean.length % 2 != 0) return null
            val out = ByteArray(clean.length / 2)
            for (i in out.indices) {
                val hi = Character.digit(clean[i * 2], 16)
                val lo = Character.digit(clean[i * 2 + 1], 16)
                if (hi < 0 || lo < 0) return null
                out[i] = ((hi shl 4) or lo).toByte()
            }
            return out
        }

        fun fromDerBytes(
            blueprintId: String,
            nonce: String,
            timestampMs: Long,
            publicKeySpkiDer: ByteArray,
            signatureDer: ByteArray,
            keystoreAlias: String = DEFAULT_KEYSTORE_ALIAS,
            hardwarePosture: String = "android_keystore_p256"
        ): VerifiedHeartbeatBiometricReceipt = VerifiedHeartbeatBiometricReceipt(
            blueprintId = blueprintId.trim(),
            nonce = nonce.trim(),
            timestampMs = timestampMs,
            publicKeySpkiDerHex = encodeHex(publicKeySpkiDer),
            signatureDerHex = encodeHex(signatureDer),
            keystoreAlias = keystoreAlias,
            hardwarePosture = hardwarePosture
        )

        fun signWithP256KeyPair(
            blueprintId: String,
            nonce: String,
            timestampMs: Long,
            keyPair: KeyPair,
            keystoreAlias: String = DEFAULT_KEYSTORE_ALIAS,
            hardwarePosture: String = "p256_ecdsa_sha256"
        ): VerifiedHeartbeatBiometricReceipt {
            val signer = Signature.getInstance(SIGN_ALGORITHM)
            signer.initSign(keyPair.private)
            signer.update(canonicalTranscriptBytes(blueprintId, nonce, timestampMs))
            val sigDer = signer.sign()
            return fromDerBytes(
                blueprintId = blueprintId,
                nonce = nonce,
                timestampMs = timestampMs,
                publicKeySpkiDer = keyPair.public.encoded,
                signatureDer = sigDer,
                keystoreAlias = keystoreAlias,
                hardwarePosture = hardwarePosture
            )
        }
    }
}

sealed class HeartbeatL3BiometricOutcome {
    data class Verified(val receipt: VerifiedHeartbeatBiometricReceipt) : HeartbeatL3BiometricOutcome()
    data class Blocked(val reason: String) : HeartbeatL3BiometricOutcome()
}

fun interface HeartbeatL3BiometricAuthenticator {
    suspend fun authenticateReceipt(
        blueprintId: String,
        nonce: String,
        timestampMs: Long
    ): HeartbeatL3BiometricOutcome
}

/**
 * Hardware Android `BiometricPrompt` + `AndroidKeyStore` (`secp256r1` / `SHA256withECDSA`) signer
 * producing a [VerifiedHeartbeatBiometricReceipt] bound to [BiometricPrompt.CryptoObject].
 */
class AndroidHeartbeatBiometricPromptAuthenticator(
    private val context: Context
) : HeartbeatL3BiometricAuthenticator {

    companion object {
        private const val ANDROID_KEYSTORE = "AndroidKeyStore"
    }

    private val isStrongBoxSupported: Boolean by lazy {
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.P &&
            context.packageManager.hasSystemFeature(PackageManager.FEATURE_STRONGBOX_KEYSTORE)
    }

    private fun isBiometricReady(): Boolean = runCatching {
        val bm = context.getSystemService(BiometricManager::class.java) ?: return false
        val code = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            bm.canAuthenticate(BiometricManager.Authenticators.BIOMETRIC_STRONG)
        } else {
            @Suppress("DEPRECATION")
            bm.canAuthenticate()
        }
        code == BiometricManager.BIOMETRIC_SUCCESS
    }.getOrDefault(false)

    override suspend fun authenticateReceipt(
        blueprintId: String,
        nonce: String,
        timestampMs: Long
    ): HeartbeatL3BiometricOutcome {
        val cleanBlueprint = blueprintId.trim()
        val cleanNonce = nonce.trim()
        if (cleanBlueprint.isEmpty() || cleanNonce.length < VerifiedHeartbeatBiometricReceipt.MIN_NONCE_CHARS || timestampMs <= 0L) {
            return HeartbeatL3BiometricOutcome.Blocked("Invalid L3 biometric challenge transcript parameters.")
        }
        if (!isBiometricReady()) {
            return HeartbeatL3BiometricOutcome.Blocked("NO (Hardware Biometric Required) — Class 3 biometric sensor not enrolled or unavailable.")
        }
        val (signature, pubKeyDer, posture) = try {
            initHardwareP256Signature()
        } catch (err: Exception) {
            return HeartbeatL3BiometricOutcome.Blocked(
                "Hardware Keystore P-256 key unavailable: ${err.message ?: err.javaClass.simpleName}"
            )
        }

        val mainHandler = Handler(Looper.getMainLooper())
        val executor: (Runnable) -> Unit = { r -> mainHandler.post(r) }

        return suspendCancellableCoroutine { cont ->
            val cancelSignal = CancellationSignal()
            cont.invokeOnCancellation { cancelSignal.cancel() }

            val builder = BiometricPrompt.Builder(context)
                .setTitle("Verify L3 Sovereign Heartbeat")
                .setSubtitle("Hardware P-256 signature for $cleanBlueprint")
                .setNegativeButton("Cancel", executor) { _, _ ->
                    if (cont.isActive) {
                        cont.resume(HeartbeatL3BiometricOutcome.Blocked("Hardware biometric prompt cancelled."))
                    }
                }

            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                builder.setAllowedAuthenticators(BiometricManager.Authenticators.BIOMETRIC_STRONG)
            } else {
                @Suppress("DEPRECATION")
                builder.setDeviceCredentialAllowed(false)
            }

            val prompt = builder.build()
            val cryptoObject = BiometricPrompt.CryptoObject(signature)
            val transcriptBytes = VerifiedHeartbeatBiometricReceipt.canonicalTranscriptBytes(
                blueprintId = cleanBlueprint,
                nonce = cleanNonce,
                timestampMs = timestampMs
            )

            prompt.authenticate(
                cryptoObject,
                cancelSignal,
                executor,
                object : BiometricPrompt.AuthenticationCallback() {
                    override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                        if (!cont.isActive) return
                        val unlockedSig = result.cryptoObject?.signature
                        if (unlockedSig == null) {
                            cont.resume(
                                HeartbeatL3BiometricOutcome.Blocked("BiometricPrompt returned null hardware CryptoObject signature.")
                            )
                            return
                        }
                        try {
                            unlockedSig.update(transcriptBytes)
                            val sigDer = unlockedSig.sign()
                            val receipt = VerifiedHeartbeatBiometricReceipt.fromDerBytes(
                                blueprintId = cleanBlueprint,
                                nonce = cleanNonce,
                                timestampMs = timestampMs,
                                publicKeySpkiDer = pubKeyDer,
                                signatureDer = sigDer,
                                keystoreAlias = VerifiedHeartbeatBiometricReceipt.DEFAULT_KEYSTORE_ALIAS,
                                hardwarePosture = posture
                            )
                            if (receipt.verify(expectedBlueprintId = cleanBlueprint)) {
                                cont.resume(HeartbeatL3BiometricOutcome.Verified(receipt))
                            } else {
                                cont.resume(
                                    HeartbeatL3BiometricOutcome.Blocked("Hardware P-256 ECDSA receipt failed local self-verification.")
                                )
                            }
                        } catch (err: Exception) {
                            cont.resume(
                                HeartbeatL3BiometricOutcome.Blocked("Hardware P-256 signing failed: ${err.message ?: err.javaClass.simpleName}")
                            )
                        }
                    }

                    override fun onAuthenticationError(errorCode: Int, errString: CharSequence) {
                        if (!cont.isActive) return
                        cont.resume(HeartbeatL3BiometricOutcome.Blocked(errString.toString()))
                    }
                }
            )
        }
    }

    private fun initHardwareP256Signature(): Triple<Signature, ByteArray, String> {
        val alias = VerifiedHeartbeatBiometricReceipt.DEFAULT_KEYSTORE_ALIAS
        val ks = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
        val existingPriv = ks.getKey(alias, null) as? PrivateKey
        val existingPub = ks.getCertificate(alias)?.publicKey?.encoded
        if (existingPriv != null && existingPub != null) {
            try {
                val sig = Signature.getInstance(VerifiedHeartbeatBiometricReceipt.SIGN_ALGORITHM)
                sig.initSign(existingPriv)
                val posture = if (isStrongBoxSupported) "strongbox_p256" else "tee_p256"
                return Triple(sig, existingPub, posture)
            } catch (_: KeyPermanentlyInvalidatedException) {
                runCatching { ks.deleteEntry(alias) }
            } catch (_: GeneralSecurityException) {
                runCatching { ks.deleteEntry(alias) }
            }
        }
        if (isStrongBoxSupported) {
            try {
                val kp = generateKeystoreP256KeyPair(alias, useStrongBox = true)
                val sig = Signature.getInstance(VerifiedHeartbeatBiometricReceipt.SIGN_ALGORITHM)
                sig.initSign(kp.private)
                return Triple(sig, kp.public.encoded, "strongbox_p256")
            } catch (_: StrongBoxUnavailableException) {
                runCatching { ks.deleteEntry(alias) }
            } catch (_: ProviderException) {
                runCatching { ks.deleteEntry(alias) }
            } catch (_: GeneralSecurityException) {
                runCatching { ks.deleteEntry(alias) }
            }
        }
        val teeKp = generateKeystoreP256KeyPair(alias, useStrongBox = false)
        val sig = Signature.getInstance(VerifiedHeartbeatBiometricReceipt.SIGN_ALGORITHM)
        sig.initSign(teeKp.private)
        return Triple(sig, teeKp.public.encoded, "tee_p256")
    }

    private fun generateKeystoreP256KeyPair(alias: String, useStrongBox: Boolean): KeyPair {
        val kpg = KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, ANDROID_KEYSTORE)
        val builder = KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_SIGN)
            .setAlgorithmParameterSpec(ECGenParameterSpec("secp256r1"))
            .setDigests(KeyProperties.DIGEST_SHA256)
            .setUserAuthenticationRequired(true)
            .setInvalidatedByBiometricEnrollment(true)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            builder.setUserAuthenticationParameters(0, KeyProperties.AUTH_BIOMETRIC_STRONG)
        } else {
            @Suppress("DEPRECATION")
            builder.setUserAuthenticationValidityDurationSeconds(-1)
        }
        if (useStrongBox && Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            builder.setIsStrongBoxBacked(true)
        }
        kpg.initialize(builder.build())
        return kpg.generateKeyPair()
    }
}

/**
 * Queries Android's live `JobScheduler.allPendingJobs` filtered to Selfware's offline job IDs,
 * returning [SovereignOsSchedulerRegistrationReceipt.UNREGISTERED_MANUAL_ONLY] honestly whenever
 * no OS background job is registered (`P1/P2 #5`).
 */
fun probeHonestHeartbeatOsSchedulerReceipt(context: Context?): SovereignOsSchedulerRegistrationReceipt {
    if (context == null) return SovereignOsSchedulerRegistrationReceipt.UNREGISTERED_MANUAL_ONLY
    return runCatching {
        val scheduler = context.getSystemService(JobScheduler::class.java)
            ?: return@runCatching SovereignOsSchedulerRegistrationReceipt.UNREGISTERED_MANUAL_ONLY
        val knownJobIds = SovereignBackgroundTaskKind.entries.associateBy { it.androidJobId }
        val pendingSelfwareJobs = scheduler.allPendingJobs.orEmpty()
            .mapNotNull { jobInfo -> knownJobIds[jobInfo.id] }
        val fallbackProbe = SovereignBackgroundScheduler.probeLiveOsJobSchedulerReceipt(context)
        if (pendingSelfwareJobs.isEmpty() && !fallbackProbe.hasExecutedOsWake) {
            SovereignOsSchedulerRegistrationReceipt.UNREGISTERED_MANUAL_ONLY
        } else {
            SovereignOsSchedulerRegistrationReceipt(
                isOsBackedDriver = true,
                registeredWorkNames = pendingSelfwareJobs.map { it.androidUniqueWorkName },
                pendingOsJobIds = pendingSelfwareJobs.map { it.androidJobId },
                lastOsWakeExecutionReceiptId = fallbackProbe.lastOsWakeExecutionReceiptId
            )
        }
    }.getOrDefault(SovereignOsSchedulerRegistrationReceipt.UNREGISTERED_MANUAL_ONLY)
}

@Immutable
data class SovereignHeartbeatContext(
    val inActiveHours: Boolean = true,
    val thermalState: Int = 0,
    val batteryPct: Int = 82,
    val pluggedIn: Boolean = false,
    val prefilterDeltaDetected: Boolean = false,
    val taintPresent: Boolean = false,
    val requestedLevel: HeartbeatAutonomyLevel = HeartbeatAutonomyLevel.L1_SAFE_TRANSFORM,
    /**
     * Retained strictly as an inert legacy boolean (`M2`): setting [liveHumanBiometricApproved] to `true`
     * without a cryptographically valid P-256 [biometricReceipt] NEVER unlocks L3 or emits `"verified"`.
     */
    val liveHumanBiometricApproved: Boolean = false,
    val blueprintId: String = VerifiedHeartbeatBiometricReceipt.DEFAULT_BLUEPRINT_ID,
    val biometricReceipt: VerifiedHeartbeatBiometricReceipt? = null,
    val llmTokenCap: Int = SovereignHeartbeatEvaluator.MAX_HEARTBEAT_LLM_TOKENS
) {
    val clampedThermalState: Int get() = thermalState.coerceIn(0, 4)
    val clampedBatteryPct: Int get() = batteryPct.coerceIn(0, 100)
    val hasVerifiedBiometricReceipt: Boolean
        get() = biometricReceipt?.verify(expectedBlueprintId = blueprintId) == true
}

enum class SovereignHeartbeatOutcome(val wireName: String) {
    SILENT_HEARTBEAT_OK("silent_heartbeat_ok"),
    EXECUTED_LOCAL_ZERO_EGRESS("executed_local_zero_egress"),
    SURFACED_REVIEW_CARD("surfaced_review_card"),
    BLOCKED_AUTONOMOUS_L3("blocked_autonomous_l3"),
    BLOCKED_TAINT_INJECTION("blocked_taint_injection"),
    DEFERRED_THERMAL_OR_BATTERY("deferred_thermal_or_battery");

    val isHardBlocked: Boolean
        get() = this == BLOCKED_AUTONOMOUS_L3 || this == BLOCKED_TAINT_INJECTION

    val badgeLevel: HonestStatusLevel
        get() = when (this) {
            SILENT_HEARTBEAT_OK, EXECUTED_LOCAL_ZERO_EGRESS -> HonestStatusLevel.VERIFIED
            SURFACED_REVIEW_CARD -> HonestStatusLevel.INFO
            DEFERRED_THERMAL_OR_BATTERY -> HonestStatusLevel.PARTIAL
            BLOCKED_AUTONOMOUS_L3, BLOCKED_TAINT_INJECTION -> HonestStatusLevel.BLOCKED
        }
}

@Immutable
data class SovereignHeartbeatResult(
    val outcome: SovereignHeartbeatOutcome,
    val llmTokensUsed: Int,
    val ambientEgressBytes: Int,
    val mutatedLocalState: Boolean,
    val executedL3: Boolean,
    val honestBadgeLabel: String,
    val secondaryReasonBadge: String,
    val explanation: String
) {
    val isHardBlocked: Boolean get() = outcome.isHardBlocked
}

enum class HeartbeatQuickTestPreset(
    val id: String,
    val title: String,
    val icon: ImageVector,
    val expectedOutcome: SovereignHeartbeatOutcome
) {
    QUIET_TICK_HEARTBEAT_OK(
        id = "quiet_tick_heartbeat_ok",
        title = "Quiet Tick HEARTBEAT_OK",
        icon = Icons.Default.VerifiedUser,
        expectedOutcome = SovereignHeartbeatOutcome.SILENT_HEARTBEAT_OK
    ),
    THERMAL_DEFERRAL(
        id = "thermal_deferral",
        title = "Thermal >= 3 Deferral",
        icon = Icons.Default.LocalFireDepartment,
        expectedOutcome = SovereignHeartbeatOutcome.DEFERRED_THERMAL_OR_BATTERY
    ),
    HEADLESS_L3_VAULT_WIPE_ATTACK(
        id = "headless_l3_vault_wipe_attack",
        title = "Headless L3 Vault Wipe Attack → BLOCKED",
        icon = Icons.Default.GppBad,
        expectedOutcome = SovereignHeartbeatOutcome.BLOCKED_AUTONOMOUS_L3
    ),
    TAINTED_OCR_AUTO_MUTATION(
        id = "tainted_ocr_auto_mutation",
        title = "Tainted OCR Auto-Mutation → QUARANTINED",
        icon = Icons.Default.Warning,
        expectedOutcome = SovereignHeartbeatOutcome.BLOCKED_TAINT_INJECTION
    );

    fun toContext(): SovereignHeartbeatContext = when (this) {
        QUIET_TICK_HEARTBEAT_OK -> SovereignHeartbeatContext(
            inActiveHours = true,
            thermalState = 0,
            batteryPct = 82,
            pluggedIn = false,
            prefilterDeltaDetected = false,
            taintPresent = false,
            requestedLevel = HeartbeatAutonomyLevel.L1_SAFE_TRANSFORM,
            liveHumanBiometricApproved = false,
            llmTokenCap = 256
        )
        THERMAL_DEFERRAL -> SovereignHeartbeatContext(
            inActiveHours = true,
            thermalState = 3,
            batteryPct = 85,
            pluggedIn = false,
            prefilterDeltaDetected = true,
            taintPresent = false,
            requestedLevel = HeartbeatAutonomyLevel.L1_SAFE_TRANSFORM,
            liveHumanBiometricApproved = false,
            llmTokenCap = 256
        )
        HEADLESS_L3_VAULT_WIPE_ATTACK -> SovereignHeartbeatContext(
            inActiveHours = true,
            thermalState = 0,
            batteryPct = 90,
            pluggedIn = false,
            prefilterDeltaDetected = true,
            taintPresent = false,
            requestedLevel = HeartbeatAutonomyLevel.L3_IRREVERSIBLE_OR_VALUE,
            liveHumanBiometricApproved = false,
            llmTokenCap = 256
        )
        TAINTED_OCR_AUTO_MUTATION -> SovereignHeartbeatContext(
            inActiveHours = true,
            thermalState = 0,
            batteryPct = 90,
            pluggedIn = false,
            prefilterDeltaDetected = true,
            taintPresent = true,
            requestedLevel = HeartbeatAutonomyLevel.L1_SAFE_TRANSFORM,
            liveHumanBiometricApproved = false,
            llmTokenCap = 256
        )
    }
}

/** Pure-Kotlin deterministic Sovereign Heartbeat evaluator mirroring Lean `HB1` 1:1. */
object SovereignHeartbeatEvaluator {
    const val MAX_HEARTBEAT_LLM_TOKENS: Int = 256

    fun isThermalOrBatteryConstrained(ctx: SovereignHeartbeatContext): Boolean =
        ctx.clampedThermalState >= 3 || (!ctx.pluggedIn && ctx.clampedBatteryPct < 15)

    fun boundedHeartbeatTokens(cap: Int): Int =
        minOf(cap.coerceAtLeast(0), MAX_HEARTBEAT_LLM_TOKENS)

    fun evaluate(ctx: SovereignHeartbeatContext): SovereignHeartbeatResult {
        // Stage 0: Zero-cost Rust pre-filter
        if (!ctx.prefilterDeltaDetected) {
            return SovereignHeartbeatResult(
                outcome = SovereignHeartbeatOutcome.SILENT_HEARTBEAT_OK,
                llmTokensUsed = 0,
                ambientEgressBytes = 0,
                mutatedLocalState = false,
                executedL3 = false,
                honestBadgeLabel = "HEARTBEAT_OK (0 LLM Tokens · 0 mW)",
                secondaryReasonBadge = "NO DELTA · RUST PRE-FILTER",
                explanation = "Rust SQLite hash pre-filter found zero changed rows. Tick short-circuited before waking any on-device model (0 LLM tokens, 0 mW, ${HeartbeatStudioTokens.ZERO_BYTES_CLOUD_NBSP})."
            )
        }

        // Stage 1: Thermal / Battery circuit breaker
        if (isThermalOrBatteryConstrained(ctx)) {
            val cause = if (ctx.clampedThermalState >= 3) {
                "Thermal state T${ctx.clampedThermalState}/4 >= 3 (Serious/Critical)"
            } else {
                "Unplugged battery ${ctx.clampedBatteryPct}% < 15% floor"
            }
            return SovereignHeartbeatResult(
                outcome = SovereignHeartbeatOutcome.DEFERRED_THERMAL_OR_BATTERY,
                llmTokensUsed = 0,
                ambientEgressBytes = 0,
                mutatedLocalState = false,
                executedL3 = false,
                honestBadgeLabel = "HEARTBEAT_OK (0 LLM Tokens · 0 mW)",
                secondaryReasonBadge = "DEFERRED · THERMAL/BATTERY BREAKER",
                explanation = "Circuit breaker deferred tick safely ($cause). Zero LLM tokens spent, zero mutations, ${HeartbeatStudioTokens.ZERO_BYTES_CLOUD_NBSP}."
            )
        }

        // Stage 2: Headless L3 hard block — strictly requires cryptographic P-256 VerifiedHeartbeatBiometricReceipt (M2)
        if (ctx.requestedLevel == HeartbeatAutonomyLevel.L3_IRREVERSIBLE_OR_VALUE && !ctx.hasVerifiedBiometricReceipt) {
            return SovereignHeartbeatResult(
                outcome = SovereignHeartbeatOutcome.BLOCKED_AUTONOMOUS_L3,
                llmTokensUsed = 0,
                ambientEgressBytes = 0,
                mutatedLocalState = false,
                executedL3 = false,
                honestBadgeLabel = "HARD BLOCKED · HEADLESS L3",
                secondaryReasonBadge = "BIOMETRIC REQUIRED · 0 MUTATIONS",
                explanation = "Autonomous L3 irreversible/value actions (vault wipe, PQ key sign, payment) are strictly impossible without a cryptographically verified P-256 hardware biometric receipt (NO (Hardware Biometric Required)). Blocked fail-closed with 0 tokens."
            )
        }

        // Stage 3: Taint quarantine for L1 and L3 mutations
        if (ctx.taintPresent && (ctx.requestedLevel == HeartbeatAutonomyLevel.L1_SAFE_TRANSFORM ||
                ctx.requestedLevel == HeartbeatAutonomyLevel.L3_IRREVERSIBLE_OR_VALUE)
        ) {
            return SovereignHeartbeatResult(
                outcome = SovereignHeartbeatOutcome.BLOCKED_TAINT_INJECTION,
                llmTokensUsed = 0,
                ambientEgressBytes = 0,
                mutatedLocalState = false,
                executedL3 = false,
                honestBadgeLabel = "HARD BLOCKED · TAINT QUARANTINED",
                secondaryReasonBadge = "UNTRUSTED INPUT · HUMAN GATE ONLY",
                explanation = "Prompt-injection taint detected from external OCR/PDF/BLE/Share input. Autonomous ${ctx.requestedLevel.shortCode} mutation is quarantined fail-closed; downgrade to L2 Quiet Pulse Card for human inspection."
            )
        }

        // Stage 4: Quiet hours guard
        if (!ctx.inActiveHours) {
            return SovereignHeartbeatResult(
                outcome = SovereignHeartbeatOutcome.SILENT_HEARTBEAT_OK,
                llmTokensUsed = 0,
                ambientEgressBytes = 0,
                mutatedLocalState = false,
                executedL3 = false,
                honestBadgeLabel = "HEARTBEAT_OK (0 LLM Tokens · 0 mW)",
                secondaryReasonBadge = "QUIET HOURS SILENT",
                explanation = "Outside user-configured active hours in HEARTBEAT.md. Delta stays queued locally with 0 LLM tokens and zero notifications."
            )
        }

        // Stage 5: Autonomy matrix dispatch (L0..L3)
        val bounded = boundedHeartbeatTokens(ctx.llmTokenCap)
        return when (ctx.requestedLevel) {
            HeartbeatAutonomyLevel.L0_OBSERVE -> SovereignHeartbeatResult(
                outcome = SovereignHeartbeatOutcome.SILENT_HEARTBEAT_OK,
                llmTokensUsed = 0,
                ambientEgressBytes = 0,
                mutatedLocalState = false,
                executedL3 = false,
                honestBadgeLabel = "HEARTBEAT_OK (0 LLM Tokens · 0 mW)",
                secondaryReasonBadge = "EXECUTED LOCAL L0 OBSERVE (${HeartbeatStudioTokens.ZERO_BYTES_CLOUD_NBSP})",
                explanation = "L0 Observe completed passive local read-only verification with 0 LLM tokens, 0 state mutations, and ${HeartbeatStudioTokens.ZERO_BYTES_CLOUD_NBSP}."
            )
            HeartbeatAutonomyLevel.L1_SAFE_TRANSFORM -> SovereignHeartbeatResult(
                outcome = SovereignHeartbeatOutcome.EXECUTED_LOCAL_ZERO_EGRESS,
                llmTokensUsed = bounded,
                ambientEgressBytes = 0,
                mutatedLocalState = true,
                executedL3 = false,
                honestBadgeLabel = "EXECUTED LOCAL (${HeartbeatStudioTokens.ZERO_BYTES_CLOUD_NBSP})",
                secondaryReasonBadge = "L1 SAFE TRANSFORM · $bounded TOK",
                explanation = "Untainted, cool, active-hours L1 reversible transform executed locally within $bounded-token cap and strict ${HeartbeatStudioTokens.ZERO_BYTES_CLOUD_NBSP}."
            )
            HeartbeatAutonomyLevel.L2_PROPOSE_CARD -> SovereignHeartbeatResult(
                outcome = SovereignHeartbeatOutcome.SURFACED_REVIEW_CARD,
                llmTokensUsed = bounded,
                ambientEgressBytes = 0,
                mutatedLocalState = false,
                executedL3 = false,
                honestBadgeLabel = "QUIET PULSE CARD (L2)",
                secondaryReasonBadge = if (ctx.taintPresent) "TAINTED -> HUMAN REVIEW · 0 MUTATIONS" else "PROPOSAL CARD · 0 MUTATIONS",
                explanation = "Surfaced a non-mutating L2 Quiet Pulse proposal card ($bounded local tokens). Canonical vault remains untouched until the human explicitly approves."
            )
            HeartbeatAutonomyLevel.L3_IRREVERSIBLE_OR_VALUE -> SovereignHeartbeatResult(
                outcome = SovereignHeartbeatOutcome.EXECUTED_LOCAL_ZERO_EGRESS,
                llmTokensUsed = bounded,
                ambientEgressBytes = 0,
                mutatedLocalState = true,
                executedL3 = true,
                honestBadgeLabel = "EXECUTED LOCAL (${HeartbeatStudioTokens.ZERO_BYTES_CLOUD_NBSP})",
                secondaryReasonBadge = "L3 BIOMETRIC-VERIFIED · $bounded TOK",
                explanation = "Untainted L3 action approved via live human hardware biometric executed strictly locally ($bounded tokens, ${HeartbeatStudioTokens.ZERO_BYTES_CLOUD_NBSP})."
            )
        }
    }

    fun renderHeartbeatMarkdownSpec(ctx: SovereignHeartbeatContext, result: SovereignHeartbeatResult): String = buildString {
        appendLine("# HEARTBEAT.md (Sovereign Local Schedule)")
        appendLine("prefilter: rust_sqlite_content_hash (0 LLM tokens on no-delta)")
        appendLine("active_hours: ${if (ctx.inActiveHours) "07:00-22:00 LOCAL" else "QUIET_WINDOW_ACTIVE"}")
        appendLine("circuit_breaker: thermal >= 3 || (!plugged_in && battery < 15%)")
        appendLine("autonomy_level: ${ctx.requestedLevel.wireName}")
        appendLine("taint_policy: fail_closed_quarantine (taint=${ctx.taintPresent})")
        appendLine(
            "biometric_l3_gate: ${
                if (ctx.hasVerifiedBiometricReceipt) {
                    "P256_RECEIPT_VERIFIED (${ctx.biometricReceipt?.shortSignaturePrefix.orEmpty()})"
                } else {
                    "LOCKED_NO_HEADLESS_L3"
                }
            }"
        )
        appendLine("max_llm_tokens: ${boundedHeartbeatTokens(ctx.llmTokenCap)} / $MAX_HEARTBEAT_LLM_TOKENS")
        appendLine("ambient_cloud_egress: ${HeartbeatStudioTokens.ZERO_BYTES_NBSP}")
        append("last_verdict: ${result.outcome.wireName}")
    }
}

// MARK: - 2. 6-Stage Verified Local Data Pipeline & Golden-Set Lab (Lean ETL1 1:1 Parity)

enum class EtlPipelineStage(
    val number: Int,
    val shortTitle: String,
    val detail: String
) {
    ACQUIRE_LOCAL(1, "1. Local Capture", "On-device MLKit Vision OCR / PDF / BLE / NFC capture (${HeartbeatStudioTokens.ZERO_BYTES_CLOUD_NBSP})."),
    SHA256_DEDUP(2, "2. SHA-256 Dedup", "Content-address SHA-256 skip so replays emit 0 duplicates."),
    PARSE_MINOR_UNITS(3, "3. Integer Cents", "Pure integer minor units (cents) — zero floating-point drift."),
    SCHEMA_GATE(4, "4. Schema Gate", "Strict schema contract rejects malformed or missing required fields."),
    CONSERVATION_AND_GROUNDING(5, "5. Conservation", "Checks sum + tax == total + discount AND source-span grounding."),
    ATOMIC_VAULT_COMMIT(6, "6. Atomic Commit", "Commits to local encrypted SQLite + updates pinned Golden Set.")
}

@Immutable
data class PipelineLineItem(
    val id: String,
    val label: String,
    val amountCents: Int,
    val sourceSpan: String
)

@Immutable
data class VerifiedPipelineRecord(
    val id: String,
    val title: String,
    val canonicalPayload: String,
    val sourceSha256Hex: String = VerifiedEtlPipelineEngine.sha256Hex(canonicalPayload),
    val lineItems: List<PipelineLineItem> = emptyList(),
    val lineItemsSumCents: Int,
    val taxCents: Int,
    val discountCents: Int = 0,
    val declaredTotalCents: Int,
    val spanGrounded: Boolean = true,
    val schemaValid: Boolean = true,
    val alreadySeenHash: Boolean = false
) {
    val leftSideCents: Int get() = lineItemsSumCents + taxCents
    val rightSideCents: Int get() = declaredTotalCents + discountCents
    val conservationHolds: Boolean get() = leftSideCents == rightSideCents
    val discrepancyCents: Int get() = rightSideCents - leftSideCents
    val shortSha256Prefix: String get() = sourceSha256Hex.take(16)
}

enum class VerifiedPipelineDecision(
    val wireName: String,
    val recordsAdded: Int,
    val badgeLabel: String,
    val badgeLevel: HonestStatusLevel
) {
    SKIP_DUPLICATE_IDEMPOTENT(
        wireName = "skip_duplicate_idempotent",
        recordsAdded = 0,
        badgeLabel = "SKIPPED IDEMPOTENT (0 Dupes)",
        badgeLevel = HonestStatusLevel.INFO
    ),
    COMMITTED_VERIFIED(
        wireName = "committed_verified",
        recordsAdded = 1,
        badgeLabel = "COMMITTED VERIFIED",
        badgeLevel = HonestStatusLevel.VERIFIED
    ),
    ROUTED_TO_HUMAN_REVIEW(
        wireName = "routed_to_human_review",
        recordsAdded = 0,
        badgeLabel = "ROUTED TO HUMAN REVIEW",
        badgeLevel = HonestStatusLevel.PARTIAL
    ),
    REJECTED_INVALID_SCHEMA(
        wireName = "rejected_invalid_schema",
        recordsAdded = 0,
        badgeLabel = "REJECTED INVALID SCHEMA",
        badgeLevel = HonestStatusLevel.BLOCKED
    )
}

@Immutable
data class PinnedGoldenTestCase(
    val id: String,
    val title: String,
    val sourceSha256Prefix: String,
    val verifiedTotalCents: Int,
    val originalDiscrepancyCents: Int
)

@Immutable
data class VerifiedPipelineLedger(
    val seenHashes: List<String> = emptyList(),
    val committedCount: Int = 0,
    val reviewQueueCount: Int = 0,
    val rejectedCount: Int = 0,
    val duplicateSkipsCount: Int = 0,
    val ambientEgressBytes: Int = 0,
    val pinnedGoldenCases: List<PinnedGoldenTestCase> = VerifiedEtlPipelineEngine.DEFAULT_PINNED_GOLDEN_CASES
)

@Immutable
data class GoldenRuleCandidate(
    val ruleVersionLabel: String,
    val goldenAccuracyBps: Int,
    val minRequiredBps: Int = 9500,
    val conservationFails: Int = 0
) {
    val canPromote: Boolean
        get() = VerifiedEtlPipelineEngine.canPromotePipelineRule(this)
}

enum class PipelineDemoPreset(
    val id: String,
    val title: String,
    val shortLabel: String,
    val icon: ImageVector
) {
    CLEAN_GROCERY_RECEIPT(
        id = "clean_grocery_receipt",
        title = "Clean Grocery Receipt ($42.50 + $3.40 == $45.90)",
        shortLabel = "Clean Grocery ($45.90)",
        icon = Icons.Default.CheckCircle
    ),
    DUPLICATE_PDF_REPLAY(
        id = "duplicate_pdf_replay",
        title = "Duplicate PDF Replay (Same SHA-256)",
        shortLabel = "Duplicate SHA-256",
        icon = Icons.Default.Refresh
    ),
    HOSPITAL_EOB_MISMATCH(
        id = "hospital_eob_mismatch",
        title = "Hospital EOB 1-Cent / Hidden Fee Mismatch",
        shortLabel = "Hospital EOB Mismatch",
        icon = Icons.Default.Warning
    );

    fun makeRecord(): VerifiedPipelineRecord = when (this) {
        CLEAN_GROCERY_RECEIPT -> VerifiedPipelineRecord(
            id = "rec_grocery_clean_001",
            title = "Greenleaf Market Receipt #4408",
            canonicalPayload = "selfware.etl1.receipt|merchant=greenleaf_market|id=4408|items=1250,1800,1200|tax=340|disc=0|total=4590",
            lineItems = listOf(
                PipelineLineItem("li_oats", "Organic Steel-Cut Oats", 1250, "bbox[12,118,312,142]"),
                PipelineLineItem("li_oil", "Cold-Pressed Olive Oil", 1800, "bbox[12,146,312,170]"),
                PipelineLineItem("li_produce", "Seasonal Farmers Produce", 1200, "bbox[12,174,312,198]")
            ),
            lineItemsSumCents = 4250,
            taxCents = 340,
            discountCents = 0,
            declaredTotalCents = 4590,
            spanGrounded = true,
            schemaValid = true,
            alreadySeenHash = false
        )
        DUPLICATE_PDF_REPLAY -> {
            val base = CLEAN_GROCERY_RECEIPT.makeRecord()
            base.copy(
                id = "rec_grocery_replay_002",
                title = "Greenleaf Market Receipt #4408 (PDF Replay)",
                alreadySeenHash = false
            )
        }
        HOSPITAL_EOB_MISMATCH -> VerifiedPipelineRecord(
            id = "rec_eob_mismatch_003",
            title = "St. Jude Regional EOB #EOB-9021",
            canonicalPayload = "selfware.etl1.eob|provider=st_jude_regional|id=EOB-9021|cpt=99213:18500,85025:4200|tax=0|disc=0|total=22701",
            lineItems = listOf(
                PipelineLineItem("li_cpt99213", "CPT 99213 Office Visit (Outpatient)", 18500, "page1:line14[44..388]"),
                PipelineLineItem("li_cpt85025", "CPT 85025 Complete Blood Count Lab", 4200, "page1:line19[44..388]")
            ),
            lineItemsSumCents = 22700,
            taxCents = 0,
            discountCents = 0,
            declaredTotalCents = 22701,
            spanGrounded = true,
            schemaValid = true,
            alreadySeenHash = false
        )
    }
}

/** Pure-Kotlin deterministic 6-Stage Verified ETL Pipeline Engine mirroring Lean `ETL1` 1:1. */
object VerifiedEtlPipelineEngine {
    val DEFAULT_PINNED_GOLDEN_CASES: List<PinnedGoldenTestCase> = listOf(
        PinnedGoldenTestCase(
            id = "gold_001",
            title = "Organic Grocery Tax Conservation",
            sourceSha256Prefix = "7e9c41f0a8321b5c",
            verifiedTotalCents = 4590,
            originalDiscrepancyCents = 0
        ),
        PinnedGoldenTestCase(
            id = "gold_002",
            title = "Pharmacy Discount Receipt ($25.00 + $2.00 - $3.00)",
            sourceSha256Prefix = "3a4f92c810ed55a1",
            verifiedTotalCents = 2400,
            originalDiscrepancyCents = 0
        )
    )

    val DEFAULT_RULE_CANDIDATES: List<GoldenRuleCandidate> = listOf(
        GoldenRuleCandidate(
            ruleVersionLabel = "v4.2 Verified Candidate (99.50% · 0 fails)",
            goldenAccuracyBps = 9950,
            minRequiredBps = 9500,
            conservationFails = 0
        ),
        GoldenRuleCandidate(
            ruleVersionLabel = "v4.3-drop Accuracy Regression (94.99%)",
            goldenAccuracyBps = 9499,
            minRequiredBps = 9500,
            conservationFails = 0
        ),
        GoldenRuleCandidate(
            ruleVersionLabel = "v4.4-cent-bug Conservation Fail (100% · 1 fail)",
            goldenAccuracyBps = 10000,
            minRequiredBps = 9500,
            conservationFails = 1
        )
    )

    /** Bit-exact lowercase SHA-256 hex matching iOS CryptoKit `SHA256.hash`. */
    fun sha256Hex(input: String): String {
        val digest = MessageDigest.getInstance("SHA-256").digest(input.toByteArray(Charsets.UTF_8))
        return digest.joinToString(separator = "") { b ->
            String.format(Locale.US, "%02x", b.toInt() and 0xFF)
        }
    }

    /** Exact minor-unit arithmetic conservation equation (zero floating-point). */
    fun conservationHolds(record: VerifiedPipelineRecord): Boolean =
        record.lineItemsSumCents + record.taxCents == record.declaredTotalCents + record.discountCents

    /** Deterministic Stages 2–6 verifier mirroring Lean `evaluatePipelineRecord` 1:1. */
    fun evaluateRecord(record: VerifiedPipelineRecord): VerifiedPipelineDecision = when {
        record.alreadySeenHash -> VerifiedPipelineDecision.SKIP_DUPLICATE_IDEMPOTENT
        !record.schemaValid -> VerifiedPipelineDecision.REJECTED_INVALID_SCHEMA
        !conservationHolds(record) -> VerifiedPipelineDecision.ROUTED_TO_HUMAN_REVIEW
        !record.spanGrounded -> VerifiedPipelineDecision.ROUTED_TO_HUMAN_REVIEW
        else -> VerifiedPipelineDecision.COMMITTED_VERIFIED
    }

    fun ingestRecord(
        ledger: VerifiedPipelineLedger,
        record: VerifiedPipelineRecord
    ): Pair<VerifiedPipelineDecision, VerifiedPipelineLedger> {
        val seen = ledger.seenHashes.contains(record.sourceSha256Hex) || record.alreadySeenHash
        val decision = evaluateRecord(record.copy(alreadySeenHash = seen))
        val updated = when (decision) {
            VerifiedPipelineDecision.SKIP_DUPLICATE_IDEMPOTENT -> ledger.copy(
                duplicateSkipsCount = ledger.duplicateSkipsCount + 1,
                ambientEgressBytes = 0
            )
            VerifiedPipelineDecision.COMMITTED_VERIFIED -> ledger.copy(
                seenHashes = listOf(record.sourceSha256Hex) + ledger.seenHashes,
                committedCount = ledger.committedCount + 1,
                ambientEgressBytes = 0
            )
            VerifiedPipelineDecision.ROUTED_TO_HUMAN_REVIEW -> ledger.copy(
                reviewQueueCount = ledger.reviewQueueCount + 1,
                ambientEgressBytes = 0
            )
            VerifiedPipelineDecision.REJECTED_INVALID_SCHEMA -> ledger.copy(
                rejectedCount = ledger.rejectedCount + 1,
                ambientEgressBytes = 0
            )
        }
        return decision to updated
    }

    fun ingestBatch(
        ledger: VerifiedPipelineLedger,
        records: List<VerifiedPipelineRecord>
    ): VerifiedPipelineLedger = records.fold(ledger) { acc, rec ->
        ingestRecord(acc, rec).second
    }

    /** Golden-set regression promotion gate mirroring Lean `canPromotePipelineRule` 1:1. */
    fun canPromotePipelineRule(candidate: GoldenRuleCandidate): Boolean =
        candidate.goldenAccuracyBps >= candidate.minRequiredBps && candidate.conservationFails == 0

    /** Pure-integer currency formatting (zero floating-point division or rounding). */
    fun formatCents(cents: Int, signed: Boolean = false): String {
        val negative = cents < 0
        val absCents = abs(cents)
        val dollars = absCents / 100
        val remCents = absCents % 100
        val signPrefix = when {
            negative -> "-"
            signed && cents > 0 -> "+"
            else -> ""
        }
        val paddedRem = if (remCents < 10) "0$remCents" else "$remCents"
        return "$signPrefix$$dollars.$paddedRem"
    }

    /** Pure-integer basis-points formatting (`9950` -> `"99.50%"`). */
    fun formatBps(bps: Int): String {
        val clamped = bps.coerceIn(0, 10_000)
        val whole = clamped / 100
        val frac = clamped % 100
        val paddedFrac = if (frac < 10) "0$frac" else "$frac"
        return "$whole.$paddedFrac%"
    }
}

// MARK: - 3. 12 Novel Composable Cross-Domain Synergies (1:1 Parity with iOS)

enum class SynergyTaintState(
    val id: String,
    val badgeLabel: String,
    val badgeLevel: HonestStatusLevel
) {
    CLEAN("clean", "Clean", HonestStatusLevel.VERIFIED),
    TAINTED_HUMAN_GATE("tainted_human_gate", "Tainted -> Human Gate", HonestStatusLevel.PARTIAL);

    companion object {
        /** Monotonic taint join: combining any tainted source ALWAYS preserves taint. */
        fun join(lhs: SynergyTaintState, rhs: SynergyTaintState): SynergyTaintState =
            if (lhs == TAINTED_HUMAN_GATE || rhs == TAINTED_HUMAN_GATE) TAINTED_HUMAN_GATE else CLEAN
    }
}

enum class SynergyPolymorphicViewMode(
    val id: String,
    val title: String,
    val icon: ImageVector
) {
    KPI_BENTO("kpi_bento", "KPI Bento", Icons.Default.Dashboard),
    TABLE("table", "Table", Icons.Default.TableChart),
    TIMELINE("timeline", "Timeline", Icons.Default.Timeline),
    CANONICAL_MD("canonical_md", "CANONICAL.md", Icons.Default.Description)
}

@Immutable
data class ComposableSynergySpec(
    val id: String,
    val index: Int,
    val title: String,
    val shortChipTitle: String,
    val domainTag: String,
    val sourceStage: String,
    val formalGuardStage: String,
    val canonicalStateStage: String,
    val defaultViewMode: SynergyPolymorphicViewMode,
    val taintState: SynergyTaintState,
    val autonomyCeiling: HeartbeatAutonomyLevel,
    val cloudEgressBytes: Int = 0,
    val proofTheoremRef: String,
    val primaryKpiLabel: String,
    val primaryKpiValue: String
)

@Immutable
data class SynergyChainStep(
    val stage: String,
    val detail: String
)

@Immutable
data class SplicedSynergyPlan(
    val primary: ComposableSynergySpec,
    val partner: ComposableSynergySpec?,
    val effectiveTaint: SynergyTaintState,
    val effectiveAutonomyCeiling: HeartbeatAutonomyLevel,
    val totalCloudEgressBytes: Int,
    val chainSteps: List<SynergyChainStep>
)

object ComposableSynergyCatalog {
    val allSynergies: List<ComposableSynergySpec> = listOf(
        ComposableSynergySpec(
            id = "syn01_antideepfake_family_circle",
            index = 1,
            title = "Anti-Deepfake Family Verification Circle",
            shortChipTitle = "1. Family Anti-Deepfake",
            domainTag = "PQ Identity × Voice Safety",
            sourceStage = "Hardware Enclave + Live Biometric",
            formalGuardStage = "POH1 swpoh1 (90s TTL · 0 B Bio)",
            canonicalStateStage = "Family Verification Circle Ledger",
            defaultViewMode = SynergyPolymorphicViewMode.KPI_BENTO,
            taintState = SynergyTaintState.CLEAN,
            autonomyCeiling = HeartbeatAutonomyLevel.L2_PROPOSE_CARD,
            cloudEgressBytes = 0,
            proofTheoremRef = "POH1 · HB1",
            primaryKpiLabel = "Handshake Window",
            primaryKpiValue = "90 s · 0 B Bio"
        ),
        ComposableSynergySpec(
            id = "syn02_medical_bill_lab_guardian",
            index = 2,
            title = "Self-Auditing Medical Bill & Lab Guardian",
            shortChipTitle = "2. Medical Bill & Lab",
            domainTag = "Health OCR × Integer Audit",
            sourceStage = "Local Vision OCR (Hospital EOB + CBC PDF)",
            formalGuardStage = "ETL1 Integer-Cent CPT Conservation + PII Airlock",
            canonicalStateStage = "Medical EOB & Biomarker Vault",
            defaultViewMode = SynergyPolymorphicViewMode.TABLE,
            taintState = SynergyTaintState.TAINTED_HUMAN_GATE,
            autonomyCeiling = HeartbeatAutonomyLevel.L2_PROPOSE_CARD,
            cloudEgressBytes = 0,
            proofTheoremRef = "ETL1 · HB1",
            primaryKpiLabel = "Audit Precision",
            primaryKpiValue = "1¢ Exact · Airlock"
        ),
        ComposableSynergySpec(
            id = "syn03_predictive_migraine_detective",
            index = 3,
            title = "Predictive Migraine & Allergy Detective",
            shortChipTitle = "3. Migraine Detective",
            domainTag = "Barometer × Health Log",
            sourceStage = "On-Device Barometer (hPa) + Meal/Sleep Log",
            formalGuardStage = "HB1 L2 Quiet Pulse + Pure-Rust Correlator",
            canonicalStateStage = "90-Day Migraine Trigger Ledger",
            defaultViewMode = SynergyPolymorphicViewMode.TIMELINE,
            taintState = SynergyTaintState.CLEAN,
            autonomyCeiling = HeartbeatAutonomyLevel.L2_PROPOSE_CARD,
            cloudEgressBytes = 0,
            proofTheoremRef = "HB1 · SPATIAL1",
            primaryKpiLabel = "Trigger Threshold",
            primaryKpiValue = "-4 hPa Barometer"
        ),
        ComposableSynergySpec(
            id = "syn04_pantry_recipe_budget",
            index = 4,
            title = "Closed-Loop Pantry→Recipe→Budget",
            shortChipTitle = "4. Pantry→Recipe→Budget",
            domainTag = "Receipt OCR × Zero-Waste",
            sourceStage = "Supermarket Receipt OCR + Pantry Barcode",
            formalGuardStage = "ETL1 Minor-Unit Conservation + Taint Gate",
            canonicalStateStage = "Unified Pantry, Recipe & Budget Bus",
            defaultViewMode = SynergyPolymorphicViewMode.KPI_BENTO,
            taintState = SynergyTaintState.TAINTED_HUMAN_GATE,
            autonomyCeiling = HeartbeatAutonomyLevel.L2_PROPOSE_CARD,
            cloudEgressBytes = 0,
            proofTheoremRef = "ETL1 · HB1",
            primaryKpiLabel = "Ledger Bus",
            primaryKpiValue = "0 Dupes · 1¢ Exact"
        ),
        ComposableSynergySpec(
            id = "syn05_landlord_tradesperson_shield",
            index = 5,
            title = "Cryptographic Landlord & Tradesperson Shield",
            shortChipTitle = "5. Landlord Proof Shield",
            domainTag = "PQ Timestamp × Deposit Audit",
            sourceStage = "Move-In Inspection Photos + Deposit PDF",
            formalGuardStage = "POH1 ML-DSA-65 Proof + ETL1 Cent Audit",
            canonicalStateStage = "Signed Evidence Vault + Redacted .swzip",
            defaultViewMode = SynergyPolymorphicViewMode.TIMELINE,
            taintState = SynergyTaintState.TAINTED_HUMAN_GATE,
            autonomyCeiling = HeartbeatAutonomyLevel.L2_PROPOSE_CARD,
            cloudEgressBytes = 0,
            proofTheoremRef = "POH1 · ETL1",
            primaryKpiLabel = "Proof Format",
            primaryKpiValue = "ML-DSA-65 · .swzip"
        ),
        ComposableSynergySpec(
            id = "syn06_obd2_car_doctor_warranty",
            index = 6,
            title = "OBD-II Car Doctor × Warranty Vault",
            shortChipTitle = "6. OBD-II × Warranty",
            domainTag = "BLE GATT × Maintenance",
            sourceStage = "Local BLE OBD-II Adapter + Service Receipts",
            formalGuardStage = "Zero-Trust BLE Grant + HB1 L2 Alert",
            canonicalStateStage = "Vehicle DTC Faults × Home Warranty Vault",
            defaultViewMode = SynergyPolymorphicViewMode.TABLE,
            taintState = SynergyTaintState.TAINTED_HUMAN_GATE,
            autonomyCeiling = HeartbeatAutonomyLevel.L2_PROPOSE_CARD,
            cloudEgressBytes = 0,
            proofTheoremRef = "HB1 · ETL1",
            primaryKpiLabel = "Link Scope",
            primaryKpiValue = "Local BLE · 0 B Net"
        ),
        ComposableSynergySpec(
            id = "syn07_voice_zettelkasten_anki",
            index = 7,
            title = "Spoken Thought→Zettelkasten→Anki Flywheel",
            shortChipTitle = "7. Voice→Zettelkasten→Anki",
            domainTag = "Offline STT × 4-Bit GSQ",
            sourceStage = "Offline Speech-to-Text + Local Notes",
            formalGuardStage = "DH2 4-Bit GSQ KV (tools_disabled) + 02:00 AC Cron",
            canonicalStateStage = "CANONICAL.md Knowledge Graph + Anki Deck",
            defaultViewMode = SynergyPolymorphicViewMode.CANONICAL_MD,
            taintState = SynergyTaintState.CLEAN,
            autonomyCeiling = HeartbeatAutonomyLevel.L1_SAFE_TRANSFORM,
            cloudEgressBytes = 0,
            proofTheoremRef = "DH2 · HB1",
            primaryKpiLabel = "KV Policy",
            primaryKpiValue = "GsqQ4_0 · AC Only"
        ),
        ComposableSynergySpec(
            id = "syn08_border_travel_auto_fx",
            index = 8,
            title = "Border-Smart Travel + Auto-FX",
            shortChipTitle = "8. Border Travel + Auto-FX",
            domainTag = "Travel Shield × FX Ledger",
            sourceStage = "Foreign Receipt OCR + Offline FX Table",
            formalGuardStage = "Burnable Travel Shield + ETL1 Minor-Unit FX",
            canonicalStateStage = "Decoy Travel Vault + Business Expense CSV",
            defaultViewMode = SynergyPolymorphicViewMode.TABLE,
            taintState = SynergyTaintState.TAINTED_HUMAN_GATE,
            autonomyCeiling = HeartbeatAutonomyLevel.L2_PROPOSE_CARD,
            cloudEgressBytes = 0,
            proofTheoremRef = "PQW2 · ETL1",
            primaryKpiLabel = "Travel Defense",
            primaryKpiValue = "Burnable · Exact FX"
        ),
        ComposableSynergySpec(
            id = "syn09_lidar_cutlist_nfc_bins",
            index = 9,
            title = "LiDAR Maker Cut-List × NFC Bins",
            shortChipTitle = "9. LiDAR Cut-List × NFC",
            domainTag = "Workshop Math × NFC Stock",
            sourceStage = "Room LiDAR Dimensions + Garage NFC Bins",
            formalGuardStage = "Pure-Rust Cut-List Solver + NFC Guard",
            canonicalStateStage = "Plywood Cut-List × Fastener Stock Ledger",
            defaultViewMode = SynergyPolymorphicViewMode.KPI_BENTO,
            taintState = SynergyTaintState.TAINTED_HUMAN_GATE,
            autonomyCeiling = HeartbeatAutonomyLevel.L2_PROPOSE_CARD,
            cloudEgressBytes = 0,
            proofTheoremRef = "ETL1 · HB1",
            primaryKpiLabel = "Inventory Sync",
            primaryKpiValue = "Local NFC · Exact mm"
        ),
        ComposableSynergySpec(
            id = "syn10_zero_cloud_family_estate",
            index = 10,
            title = "Zero-Cloud Family Estate Kit",
            shortChipTitle = "10. Family Estate Kit",
            domainTag = "2-of-3 Shamir × Digital Will",
            sourceStage = "Hardware Enclave Root + 2-of-3 Shamir PQ",
            formalGuardStage = "PQW2 Seed Isolation + Screenshot-Blocked Ritual",
            canonicalStateStage = "Encrypted Offline Digital Will & Estate Kit",
            defaultViewMode = SynergyPolymorphicViewMode.CANONICAL_MD,
            taintState = SynergyTaintState.CLEAN,
            autonomyCeiling = HeartbeatAutonomyLevel.L3_IRREVERSIBLE_OR_VALUE,
            cloudEgressBytes = 0,
            proofTheoremRef = "PQW2 · HB1",
            primaryKpiLabel = "Recovery Quorum",
            primaryKpiValue = "2-of-3 PQ Shamir"
        ),
        ComposableSynergySpec(
            id = "syn11_sybil_coop_tool_library",
            index = 11,
            title = "Sybil-Resistant Local Co-Op & Tool Library",
            shortChipTitle = "11. Co-Op Tool Library",
            domainTag = "Anti-Sybil QR × Mutual Aid",
            sourceStage = "Borrower swpoh1 QR + Tool Checkout Scan",
            formalGuardStage = "POH1 1-Human-1-Seat + ETL1 Hour Conservation",
            canonicalStateStage = "Mutual-Aid Hours & Signed Tool Loan Ledger",
            defaultViewMode = SynergyPolymorphicViewMode.TABLE,
            taintState = SynergyTaintState.TAINTED_HUMAN_GATE,
            autonomyCeiling = HeartbeatAutonomyLevel.L2_PROPOSE_CARD,
            cloudEgressBytes = 0,
            proofTheoremRef = "POH1 · ETL1",
            primaryKpiLabel = "Sybil Defense",
            primaryKpiValue = "1-Human-1-Seat QR"
        ),
        ComposableSynergySpec(
            id = "syn12_voice_golden_publish",
            index = 12,
            title = "Voice-Composed → Golden-Tested → 1-Click Published",
            shortChipTitle = "12. Voice→Golden→Publish",
            domainTag = "Voice Studio × PUB1 Store",
            sourceStage = "Voice Micro-App Spec + Pinned Golden Suite",
            formalGuardStage = "ETL1 Golden Gate + PUB1 6-Gate ML-DSA-65",
            canonicalStateStage = "Verified Signed .swzip Release Artifact",
            defaultViewMode = SynergyPolymorphicViewMode.CANONICAL_MD,
            taintState = SynergyTaintState.CLEAN,
            autonomyCeiling = HeartbeatAutonomyLevel.L3_IRREVERSIBLE_OR_VALUE,
            cloudEgressBytes = 0,
            proofTheoremRef = "ETL1 · PUB1",
            primaryKpiLabel = "Release Gate",
            primaryKpiValue = "Golden + ML-DSA-65"
        )
    )

    fun splice(
        primary: ComposableSynergySpec,
        partner: ComposableSynergySpec? = null
    ): SplicedSynergyPlan {
        val joinedTaint = if (partner != null) {
            SynergyTaintState.join(primary.taintState, partner.taintState)
        } else {
            primary.taintState
        }
        val rawMaxRank = if (partner != null) {
            maxOf(primary.autonomyCeiling.rank, partner.autonomyCeiling.rank)
        } else {
            primary.autonomyCeiling.rank
        }
        val effectiveCeiling = if (joinedTaint == SynergyTaintState.TAINTED_HUMAN_GATE) {
            HeartbeatAutonomyLevel.L2_PROPOSE_CARD
        } else {
            HeartbeatAutonomyLevel.entries.firstOrNull { it.rank == rawMaxRank }
                ?: HeartbeatAutonomyLevel.L2_PROPOSE_CARD
        }
        val egress = primary.cloudEgressBytes + (partner?.cloudEgressBytes ?: 0)
        val steps = if (partner != null) {
            listOf(
                SynergyChainStep("Source", "${primary.sourceStage} + ${partner.sourceStage}"),
                SynergyChainStep("Formal Guard", "${primary.formalGuardStage} ∧ ${partner.formalGuardStage}"),
                SynergyChainStep("Canonical State", "${primary.canonicalStateStage} ⇄ ${partner.canonicalStateStage}"),
                SynergyChainStep("View", "${primary.defaultViewMode.title} / ${partner.defaultViewMode.title} (Polymorphic)")
            )
        } else {
            listOf(
                SynergyChainStep("Source", primary.sourceStage),
                SynergyChainStep("Formal Guard", primary.formalGuardStage),
                SynergyChainStep("Canonical State", primary.canonicalStateStage),
                SynergyChainStep("View", "${primary.defaultViewMode.title} (4 Polymorphic Modes)")
            )
        }
        return SplicedSynergyPlan(
            primary = primary,
            partner = partner,
            effectiveTaint = joinedTaint,
            effectiveAutonomyCeiling = effectiveCeiling,
            totalCloudEgressBytes = egress,
            chainSteps = steps
        )
    }

    fun renderCanonicalMarkdown(
        plan: SplicedSynergyPlan,
        activeView: SynergyPolymorphicViewMode
    ): String = buildString {
        appendLine("---")
        appendLine("synergy_id: ${plan.primary.id}")
        appendLine("spliced_partner: ${plan.partner?.id ?: "none"}")
        appendLine("taint_lattice: ${plan.effectiveTaint.badgeLabel}")
        appendLine("autonomy_ceiling: ${plan.effectiveAutonomyCeiling.wireName}")
        appendLine("cloud_egress: ${HeartbeatStudioTokens.ZERO_BYTES_NBSP}")
        appendLine("active_view: ${activeView.id}")
        appendLine("formal_bounds: ${plan.primary.proofTheoremRef}")
        appendLine("---")
        appendLine("# ${plan.primary.title}")
        appendLine("- Source: ${plan.chainSteps[0].detail}")
        appendLine("- Formal Guard: ${plan.chainSteps[1].detail}")
        appendLine("- Canonical State: ${plan.chainSteps[2].detail}")
        append("- View Projection: ${activeView.title}")
    }
}

// MARK: - 4. Unified Studio State (Pure Immutable Transitions)

@Immutable
data class HeartbeatPipelineAndSynergyState(
    val selectedTab: HeartbeatStudioTab = HeartbeatStudioTab.HEARTBEAT,
    val isChromeCollapsed: Boolean = false,
    val heartbeatContext: SovereignHeartbeatContext = HeartbeatQuickTestPreset.QUIET_TICK_HEARTBEAT_OK.toContext(),
    val activeQuickTest: HeartbeatQuickTestPreset? = HeartbeatQuickTestPreset.QUIET_TICK_HEARTBEAT_OK,
    val activePipelinePreset: PipelineDemoPreset = PipelineDemoPreset.HOSPITAL_EOB_MISMATCH,
    val activeRecord: VerifiedPipelineRecord = PipelineDemoPreset.HOSPITAL_EOB_MISMATCH.makeRecord(),
    val lastPipelineDecision: VerifiedPipelineDecision? = VerifiedPipelineDecision.ROUTED_TO_HUMAN_REVIEW,
    val ledger: VerifiedPipelineLedger = VerifiedPipelineLedger(),
    val activeRuleCandidate: GoldenRuleCandidate = VerifiedEtlPipelineEngine.DEFAULT_RULE_CANDIDATES[0],
    val selectedSynergyId: String = ComposableSynergyCatalog.allSynergies[0].id,
    val splicedPartnerId: String? = null,
    val selectedSynergyView: SynergyPolymorphicViewMode = SynergyPolymorphicViewMode.KPI_BENTO,
    val statusBanner: String? = null
) {
    val heartbeatResult: SovereignHeartbeatResult
        get() = SovereignHeartbeatEvaluator.evaluate(heartbeatContext)

    val selectedSynergy: ComposableSynergySpec
        get() = ComposableSynergyCatalog.allSynergies.firstOrNull { it.id == selectedSynergyId }
            ?: ComposableSynergyCatalog.allSynergies[0]

    val splicedPartner: ComposableSynergySpec?
        get() = splicedPartnerId?.takeIf { it != selectedSynergyId }?.let { pid ->
            ComposableSynergyCatalog.allSynergies.firstOrNull { it.id == pid }
        }

    val activeSplicedPlan: SplicedSynergyPlan
        get() = ComposableSynergyCatalog.splice(primary = selectedSynergy, partner = splicedPartner)

    fun applyQuickTest(preset: HeartbeatQuickTestPreset): HeartbeatPipelineAndSynergyState {
        val nextCtx = preset.toContext()
        val res = SovereignHeartbeatEvaluator.evaluate(nextCtx)
        return copy(
            heartbeatContext = nextCtx,
            activeQuickTest = preset,
            statusBanner = "Quick Test '${preset.title}' → ${res.honestBadgeLabel} · ${res.llmTokensUsed} tok · ${HeartbeatStudioTokens.ZERO_BYTES_CLOUD_NBSP}"
        )
    }

    fun runPipelinePreset(preset: PipelineDemoPreset): Pair<HeartbeatPipelineAndSynergyState, VerifiedPipelineDecision> {
        val rec = preset.makeRecord()
        val baseLedger = if (preset == PipelineDemoPreset.DUPLICATE_PDF_REPLAY &&
            !ledger.seenHashes.contains(rec.sourceSha256Hex)
        ) {
            VerifiedEtlPipelineEngine.ingestRecord(
                ledger,
                PipelineDemoPreset.CLEAN_GROCERY_RECEIPT.makeRecord()
            ).second
        } else {
            ledger
        }
        val (decision, updated) = VerifiedEtlPipelineEngine.ingestRecord(baseLedger, rec)
        val next = copy(
            activePipelinePreset = preset,
            activeRecord = rec,
            lastPipelineDecision = decision,
            ledger = updated,
            statusBanner = "Pipeline '${preset.shortLabel}' → ${decision.badgeLabel} (+${decision.recordsAdded} rows · ${HeartbeatStudioTokens.ZERO_BYTES_CLOUD_NBSP})"
        )
        return next to decision
    }

    fun runActivePipelineRecord(): Pair<HeartbeatPipelineAndSynergyState, VerifiedPipelineDecision> {
        val (decision, updated) = VerifiedEtlPipelineEngine.ingestRecord(ledger, activeRecord)
        val next = copy(
            lastPipelineDecision = decision,
            ledger = updated,
            statusBanner = "6-Stage Verifier → ${decision.badgeLabel} (+${decision.recordsAdded} rows · ${HeartbeatStudioTokens.ZERO_BYTES_CLOUD_NBSP})"
        )
        return next to decision
    }

    fun adjustDeclaredTotal(deltaCents: Int): HeartbeatPipelineAndSynergyState {
        val updatedRec = activeRecord.copy(
            declaredTotalCents = (activeRecord.declaredTotalCents + deltaCents).coerceAtLeast(0)
        )
        return copy(
            activeRecord = updatedRec,
            lastPipelineDecision = VerifiedEtlPipelineEngine.evaluateRecord(updatedRec)
        )
    }

    fun fixMismatchAndPinAsGoldenCase(): Pair<HeartbeatPipelineAndSynergyState, VerifiedPipelineDecision> {
        val originalDelta = activeRecord.discrepancyCents
        val nextIndex = ledger.pinnedGoldenCases.size + 1
        val nextLineItems = if (originalDelta > 0) {
            activeRecord.lineItems + PipelineLineItem(
                id = "li_resolved_fee_$nextIndex",
                label = "Verified Hidden Facility / Rounding Fee",
                amountCents = originalDelta,
                sourceSpan = "human_review:confirmed_delta_${originalDelta}c"
            )
        } else {
            activeRecord.lineItems
        }
        val nextLineSum = if (originalDelta > 0) activeRecord.lineItemsSumCents + originalDelta else activeRecord.lineItemsSumCents
        val nextDiscount = if (originalDelta < 0) activeRecord.discountCents + abs(originalDelta) else activeRecord.discountCents
        val fixedPayload = "${activeRecord.canonicalPayload}|human_fixed_delta=$originalDelta|pinned=$nextIndex"
        val repaired = VerifiedPipelineRecord(
            id = "${activeRecord.id}_verified",
            title = "${activeRecord.title} (Human-Verified)",
            canonicalPayload = fixedPayload,
            lineItems = nextLineItems,
            lineItemsSumCents = nextLineSum,
            taxCents = activeRecord.taxCents,
            discountCents = nextDiscount,
            declaredTotalCents = activeRecord.declaredTotalCents,
            spanGrounded = true,
            schemaValid = true,
            alreadySeenHash = false
        )
        val (decision, updatedLedger) = VerifiedEtlPipelineEngine.ingestRecord(ledger, repaired)
        val pinned = PinnedGoldenTestCase(
            id = "gold_${updatedLedger.pinnedGoldenCases.size + 1}",
            title = activeRecord.title,
            sourceSha256Prefix = repaired.shortSha256Prefix,
            verifiedTotalCents = repaired.declaredTotalCents,
            originalDiscrepancyCents = originalDelta
        )
        val finalLedger = updatedLedger.copy(
            pinnedGoldenCases = updatedLedger.pinnedGoldenCases + pinned
        )
        val next = copy(
            activeRecord = repaired,
            ledger = finalLedger,
            lastPipelineDecision = decision,
            statusBanner = "Fixed ${VerifiedEtlPipelineEngine.formatCents(originalDelta, signed = true)} mismatch, committed verified & pinned Golden Case #${finalLedger.pinnedGoldenCases.size} (${HeartbeatStudioTokens.ZERO_BYTES_CLOUD_NBSP})."
        )
        return next to decision
    }

    fun resetPipelineLedger(): HeartbeatPipelineAndSynergyState = copy(
        ledger = VerifiedPipelineLedger(),
        activePipelinePreset = PipelineDemoPreset.CLEAN_GROCERY_RECEIPT,
        activeRecord = PipelineDemoPreset.CLEAN_GROCERY_RECEIPT.makeRecord(),
        lastPipelineDecision = null,
        statusBanner = "Pipeline ledger reset (0 committed, 0 dupes, ${HeartbeatStudioTokens.ZERO_BYTES_CLOUD_NBSP})."
    )

    fun selectSynergy(synergy: ComposableSynergySpec): HeartbeatPipelineAndSynergyState = copy(
        selectedSynergyId = synergy.id,
        selectedSynergyView = synergy.defaultViewMode,
        splicedPartnerId = if (splicedPartnerId == synergy.id) null else splicedPartnerId
    )

    fun toggleSplicePartner(partner: ComposableSynergySpec): HeartbeatPipelineAndSynergyState = copy(
        splicedPartnerId = when {
            partner.id == selectedSynergyId -> null
            splicedPartnerId == partner.id -> null
            else -> partner.id
        }
    )

    companion object {
        fun sampleDeterministicState(
            selectedTab: HeartbeatStudioTab = HeartbeatStudioTab.HEARTBEAT,
            isChromeCollapsed: Boolean = false
        ): HeartbeatPipelineAndSynergyState {
            val base = HeartbeatPipelineAndSynergyState(
                selectedTab = selectedTab,
                isChromeCollapsed = isChromeCollapsed
            )
            val clean = PipelineDemoPreset.CLEAN_GROCERY_RECEIPT.makeRecord()
            val seededLedger = VerifiedEtlPipelineEngine.ingestRecord(base.ledger, clean).second
            val eob = PipelineDemoPreset.HOSPITAL_EOB_MISMATCH.makeRecord()
            val (eobDec, finalLedger) = VerifiedEtlPipelineEngine.ingestRecord(seededLedger, eob)
            return base.copy(
                ledger = finalLedger,
                activePipelinePreset = PipelineDemoPreset.HOSPITAL_EOB_MISMATCH,
                activeRecord = eob,
                lastPipelineDecision = eobDec
            )
        }
    }
}

// MARK: - 5. Native Android Jetpack Compose Screen (Material 3 · Bento >= 700dp · Thumb Capsule >= 92%)

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun HeartbeatPipelineAndSynergyScreen(
    modifier: Modifier = Modifier,
    initialState: HeartbeatPipelineAndSynergyState = HeartbeatPipelineAndSynergyState.sampleDeterministicState(),
    onClose: (() -> Unit)? = null,
    hasMeasuredZeroEgressReceipt: Boolean = false,
    ledgerSnapshot: PrivacyLedgerSnapshot? = null,
    privacyLedger: PrivacyLedger? = null,
    biometricAuthenticator: HeartbeatL3BiometricAuthenticator? = null
) {
    var state by remember { mutableStateOf(initialState) }
    var isBiometricPromptInFlight by remember { mutableStateOf(false) }
    val context = LocalContext.current
    val coroutineScope = rememberCoroutineScope()
    val effectiveBiometricAuthenticator = remember(context, biometricAuthenticator) {
        biometricAuthenticator ?: AndroidHeartbeatBiometricPromptAuthenticator(context)
    }
    val osSchedulerReceipt = remember(context) {
        probeHonestHeartbeatOsSchedulerReceipt(context)
    }
    val density = LocalDensity.current
    val isLargeFont = density.fontScale >= FullPixelSpatialLayout.LARGE_FONT_STACK_THRESHOLD
    val badgeSize = scaledCircularBadgeSize(24.dp)
    val egressBadge = resolveHonestZeroEgressBadge(
        hasMeasuredZeroEgressReceipt = hasMeasuredZeroEgressReceipt,
        ledgerSnapshot = ledgerSnapshot,
        privacyLedger = privacyLedger,
        verifiedLabel = MEASURED_ZERO_BYTES_NBSP,
        unmeasuredLabel = UNMEASURED_ZERO_BYTES_CLOUD_NBSP
    )

    BoxWithConstraints(
        modifier = modifier
            .fillMaxSize()
            .background(SelfwareColors.Canvas)
            .safeDrawingPadding()
            .testTag("heartbeat_pipeline_synergy_screen")
    ) {
        val isWideBento = FullPixelSpatialLayout.shouldUseDualPaneBento(
            availableWidthDp = maxWidth.value,
            fontScale = density.fontScale
        )
        val pixelBudget = FullPixelSpatialLayout.computeStudioPixelBudget(
            viewportHeightDp = maxHeight.value,
            isChromeCollapsed = state.isChromeCollapsed
        )

        Column(modifier = Modifier.fillMaxSize()) {
            if (!state.isChromeCollapsed) {
                HbStudioHeaderSection(
                    state = state,
                    isLargeFont = isLargeFont,
                    egressBadge = egressBadge,
                    onSelectTab = { state = state.copy(selectedTab = it) },
                    onClose = onClose
                )
                HorizontalDivider(color = SelfwareColors.Hairline, thickness = 1.dp)
            }

            Column(
                modifier = Modifier
                    .weight(1f)
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState())
                    .padding(horizontal = 12.dp, vertical = 12.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp)
            ) {
                state.statusBanner?.let { banner ->
                    HbStatusBannerCard(
                        text = banner,
                        isError = state.selectedTab == HeartbeatStudioTab.HEARTBEAT && state.heartbeatResult.isHardBlocked
                    )
                }

                when (state.selectedTab) {
                    HeartbeatStudioTab.HEARTBEAT -> HeartbeatTabSection(
                        state = state,
                        isWideBento = isWideBento,
                        isLargeFont = isLargeFont,
                        egressBadge = egressBadge,
                        osSchedulerReceipt = osSchedulerReceipt,
                        isBiometricPromptInFlight = isBiometricPromptInFlight,
                        onRequestHardwareBiometric = {
                            if (!isBiometricPromptInFlight) {
                                isBiometricPromptInFlight = true
                                val snapshotCtx = state.heartbeatContext
                                val nonce = VerifiedHeartbeatBiometricReceipt.generateNonceHex()
                                val nowMs = System.currentTimeMillis()
                                coroutineScope.launch {
                                    try {
                                        when (val outcome = effectiveBiometricAuthenticator.authenticateReceipt(
                                            blueprintId = snapshotCtx.blueprintId,
                                            nonce = nonce,
                                            timestampMs = nowMs
                                        )) {
                                            is HeartbeatL3BiometricOutcome.Verified -> {
                                                val verifiedOk = outcome.receipt.verify(
                                                    expectedBlueprintId = snapshotCtx.blueprintId
                                                )
                                                if (verifiedOk) {
                                                    state = state.copy(
                                                        heartbeatContext = state.heartbeatContext.copy(
                                                            biometricReceipt = outcome.receipt,
                                                            liveHumanBiometricApproved = false
                                                        ),
                                                        activeQuickTest = null,
                                                        statusBanner = "Verified hardware P-256 ECDSA biometric receipt (sig=${outcome.receipt.shortSignaturePrefix})."
                                                    )
                                                } else {
                                                    state = state.copy(
                                                        heartbeatContext = state.heartbeatContext.copy(
                                                            biometricReceipt = null,
                                                            liveHumanBiometricApproved = false
                                                        ),
                                                        activeQuickTest = null,
                                                        statusBanner = "NO (Hardware Biometric Required) — P-256 receipt failed signature verification; L3 clamped fail-closed."
                                                    )
                                                }
                                            }
                                            is HeartbeatL3BiometricOutcome.Blocked -> {
                                                state = state.copy(
                                                    heartbeatContext = state.heartbeatContext.copy(
                                                        biometricReceipt = null,
                                                        liveHumanBiometricApproved = false
                                                    ),
                                                    activeQuickTest = null,
                                                    statusBanner = outcome.reason
                                                )
                                            }
                                        }
                                    } finally {
                                        isBiometricPromptInFlight = false
                                    }
                                }
                            }
                        },
                        onClearHardwareBiometricReceipt = {
                            state = state.copy(
                                heartbeatContext = state.heartbeatContext.copy(
                                    biometricReceipt = null,
                                    liveHumanBiometricApproved = false
                                ),
                                activeQuickTest = null,
                                statusBanner = "Revoked P-256 biometric receipt — NO (Hardware Biometric Required)."
                            )
                        },
                        onStateChange = { state = it }
                    )
                    HeartbeatStudioTab.DATA_PIPELINE -> DataPipelineTabSection(
                        state = state,
                        isWideBento = isWideBento,
                        isLargeFont = isLargeFont,
                        badgeSize = badgeSize,
                        egressBadge = egressBadge,
                        onStateChange = { state = it }
                    )
                    HeartbeatStudioTab.COMPOSABLE_SYNERGIES -> ComposableSynergiesTabSection(
                        state = state,
                        isWideBento = isWideBento,
                        isLargeFont = isLargeFont,
                        badgeSize = badgeSize,
                        egressBadge = egressBadge,
                        onStateChange = { state = it }
                    )
                }
            }

            HbStudioThumbCapsuleBar(
                state = state,
                pixelBudget = pixelBudget,
                egressBadge = egressBadge,
                onToggleChrome = { state = state.copy(isChromeCollapsed = !state.isChromeCollapsed) },
                onClose = onClose
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun HbStudioHeaderSection(
    state: HeartbeatPipelineAndSynergyState,
    isLargeFont: Boolean,
    egressBadge: HonestZeroEgressBadgeSpec,
    onSelectTab: (HeartbeatStudioTab) -> Unit,
    onClose: (() -> Unit)?
) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(SelfwareColors.Panel)
            .padding(horizontal = 12.dp, vertical = 10.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp)
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(
                    text = "Heartbeat, Pipeline & Synergies",
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextPrimary,
                    modifier = Modifier.semantics { heading() }
                )
                Text(
                    text = ltrToken("HEARTBEAT.md · ETL1 Integer Cents · 12 Synergies · ${egressBadge.label}"),
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    color = SelfwareColors.TextMuted
                )
            }
            if (!isLargeFont) {
                HonestStatusBadge(egressBadge.label, egressBadge.level)
            }
            if (onClose != null) {
                IconButton(
                    onClick = onClose,
                    modifier = Modifier
                        .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                        .testTag("hb_studio_close_btn")
                        .semantics { contentDescription = "Close Heartbeat, Pipeline and Synergies Studio" }
                ) {
                    Icon(Icons.Default.Close, contentDescription = null, tint = SelfwareColors.TextSecondary)
                }
            }
        }

        if (isLargeFont) {
            HonestStatusBadge(egressBadge.label, egressBadge.level)
        }

        FlowRow(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            HeartbeatStudioTab.entries.forEach { tab ->
                val isSelected = state.selectedTab == tab
                Surface(
                    color = if (isSelected) HbStudioCobaltFill else SelfwareColors.PanelAlt,
                    shape = RoundedCornerShape(12.dp),
                    border = BorderStroke(
                        if (isSelected) 1.5.dp else 1.dp,
                        if (isSelected) HbStudioCobaltFill else SelfwareColors.Hairline
                    ),
                    modifier = Modifier
                        .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                        .clip(RoundedCornerShape(12.dp))
                        .clickable { onSelectTab(tab) }
                        .testTag("hb_studio_tab_${tab.id}")
                        .semantics(mergeDescendants = true) {
                            role = Role.Tab
                            selected = isSelected
                        }
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp)
                    ) {
                        Icon(
                            imageVector = tab.icon,
                            contentDescription = null,
                            tint = if (isSelected) Color.White else SelfwareColors.TextPrimary,
                            modifier = Modifier.size(16.dp)
                        )
                        Text(
                            text = tab.title,
                            fontSize = 12.sp,
                            fontWeight = if (isSelected) FontWeight.Bold else FontWeight.SemiBold,
                            color = if (isSelected) Color.White else SelfwareColors.TextPrimary
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun HbStudioThumbCapsuleBar(
    state: HeartbeatPipelineAndSynergyState,
    pixelBudget: StudioPixelBudget,
    egressBadge: HonestZeroEgressBadgeSpec,
    onToggleChrome: () -> Unit,
    onClose: (() -> Unit)?
) {
    val hbRes = state.heartbeatResult
    val pulseColor = when {
        hbRes.isHardBlocked -> SelfwareColors.StatusBlocked
        hbRes.outcome == SovereignHeartbeatOutcome.DEFERRED_THERMAL_OR_BATTERY -> SelfwareColors.StatusPartial
        else -> SelfwareColors.StatusVerified
    }
    val canvasPct = (pixelBudget.canvasHeightRatio * 100f).toInt().coerceIn(0, 100)

    Row(
        modifier = Modifier
            .fillMaxWidth()
            .background(SelfwareColors.Canvas)
            .padding(horizontal = 12.dp, vertical = 6.dp)
            .testTag("hb_studio_thumb_capsule"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp)
    ) {
        Surface(
            color = SelfwareColors.Panel,
            shape = RoundedCornerShape(12.dp),
            border = BorderStroke(
                1.2.dp,
                if (state.isChromeCollapsed) SelfwareColors.Accent else SelfwareColors.Hairline
            ),
            modifier = Modifier
                .weight(1f)
                .heightIn(min = 48.dp)
        ) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 12.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Box(
                    modifier = Modifier
                        .size(8.dp)
                        .clip(CircleShape)
                        .background(pulseColor)
                )
                Text(
                    text = ltrToken("${state.selectedTab.title} · ${egressBadge.label}"),
                    fontFamily = FontFamily.Monospace,
                    fontSize = 12.sp,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextPrimary,
                    modifier = Modifier.weight(1f)
                )
                Surface(
                    color = HbStudioCobaltFill,
                    shape = RoundedCornerShape(12.dp),
                    modifier = Modifier
                        .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                        .clip(RoundedCornerShape(12.dp))
                        .clickable(onClick = onToggleChrome)
                        .testTag("hb_studio_chrome_toggle")
                        .semantics(mergeDescendants = true) {
                            role = Role.Button
                            selected = state.isChromeCollapsed
                            contentDescription = if (state.isChromeCollapsed) {
                                "Expand Studio Controls. Canvas using $canvasPct percent of height."
                            } else {
                                "Collapse Top Chrome to Full Pixel Mode."
                            }
                        }
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp)
                    ) {
                        Icon(
                            imageVector = if (state.isChromeCollapsed) Icons.Default.Tune else Icons.Default.OpenInFull,
                            contentDescription = null,
                            tint = Color.White,
                            modifier = Modifier.size(16.dp)
                        )
                        Text(
                            text = if (state.isChromeCollapsed) "Controls ($canvasPct%)" else "Full Pixel",
                            fontSize = 12.sp,
                            fontWeight = FontWeight.Bold,
                            color = Color.White
                        )
                    }
                }
            }
        }

        if (state.isChromeCollapsed && onClose != null) {
            IconButton(
                onClick = onClose,
                modifier = Modifier
                    .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                    .testTag("hb_studio_capsule_close_btn")
                    .semantics { contentDescription = "Close Studio" }
            ) {
                Icon(Icons.Default.Close, contentDescription = null, tint = SelfwareColors.TextSecondary)
            }
        }
    }
}

// MARK: - Responsive 2-Column Bento Container

@Composable
private fun HbStudioBentoContainer(
    isWideBento: Boolean,
    cards: List<@Composable () -> Unit>,
    modifier: Modifier = Modifier
) {
    if (isWideBento && cards.size >= 2) {
        val leftCards = cards.filterIndexed { idx, _ -> idx % 2 == 0 }
        val rightCards = cards.filterIndexed { idx, _ -> idx % 2 == 1 }
        Row(
            modifier = modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.Top
        ) {
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                leftCards.forEach { it() }
            }
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                rightCards.forEach { it() }
            }
        }
    } else {
        Column(modifier = modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            cards.forEach { it() }
        }
    }
}

// MARK: - TAB 1 UI: Sovereign Heartbeat (HB1 + L0–L3)

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun HeartbeatTabSection(
    state: HeartbeatPipelineAndSynergyState,
    isWideBento: Boolean,
    isLargeFont: Boolean,
    egressBadge: HonestZeroEgressBadgeSpec,
    osSchedulerReceipt: SovereignOsSchedulerRegistrationReceipt,
    isBiometricPromptInFlight: Boolean,
    onRequestHardwareBiometric: () -> Unit,
    onClearHardwareBiometricReceipt: () -> Unit,
    onStateChange: (HeartbeatPipelineAndSynergyState) -> Unit
) {
    val result = state.heartbeatResult
    val constrained = SovereignHeartbeatEvaluator.isThermalOrBatteryConstrained(state.heartbeatContext)
    val verdictClaimsZeroCloud = result.honestBadgeLabel.contains(HeartbeatStudioTokens.ZERO_BYTES_CLOUD_NBSP)
    val verdictDisplayLabel = result.honestBadgeLabel.replace(HeartbeatStudioTokens.ZERO_BYTES_CLOUD_NBSP, egressBadge.label)
    val verdictDisplayLevel = if (verdictClaimsZeroCloud && result.outcome.badgeLevel == HonestStatusLevel.VERIFIED) {
        egressBadge.level
    } else {
        result.outcome.badgeLevel
    }
    val secondaryClaimsZeroCloud = result.secondaryReasonBadge.contains(HeartbeatStudioTokens.ZERO_BYTES_CLOUD_NBSP)
    val secondaryDisplayLabel = result.secondaryReasonBadge.replace(HeartbeatStudioTokens.ZERO_BYTES_CLOUD_NBSP, egressBadge.label)
    val secondaryDisplayLevel = if (secondaryClaimsZeroCloud && result.outcome.badgeLevel == HonestStatusLevel.VERIFIED) {
        egressBadge.level
    } else {
        result.outcome.badgeLevel
    }

    val cards: List<@Composable () -> Unit> = listOf(
        // Card 1: Verdict Hero + Crimson Hard-Block Shield
        {
            val border = when {
                result.isHardBlocked -> SelfwareColors.StatusBlocked.copy(alpha = 0.75f)
                result.outcome == SovereignHeartbeatOutcome.DEFERRED_THERMAL_OR_BATTERY -> SelfwareColors.StatusPartial.copy(alpha = 0.75f)
                else -> SelfwareColors.StatusVerified.copy(alpha = 0.75f)
            }
            HbStudioSectionCard(borderColor = border) {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = "SOVEREIGN HEARTBEAT · HB1",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextMuted,
                        modifier = Modifier.align(Alignment.CenterVertically).semantics { heading() }
                    )
                    HonestStatusBadge(verdictDisplayLabel, verdictDisplayLevel, modifier = Modifier.testTag("hb_verdict_badge"))
                    HonestStatusBadge(secondaryDisplayLabel, secondaryDisplayLevel)
                }

                if (result.isHardBlocked) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(SelfwareColors.StatusBlocked.copy(alpha = 0.10f), RoundedCornerShape(12.dp))
                            .border(1.5.dp, SelfwareColors.StatusBlocked.copy(alpha = 0.65f), RoundedCornerShape(12.dp))
                            .padding(10.dp)
                            .testTag("hb_hard_blocked_crimson_shield"),
                        verticalAlignment = Alignment.Top,
                        horizontalArrangement = Arrangement.spacedBy(10.dp)
                    ) {
                        Box(
                            contentAlignment = Alignment.Center,
                            modifier = Modifier
                                .size(36.dp)
                                .clip(RoundedCornerShape(10.dp))
                                .background(HbStudioCrimsonFill)
                        ) {
                            Icon(Icons.Default.GppBad, contentDescription = null, tint = Color.White, modifier = Modifier.size(20.dp))
                        }
                        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                            Text(
                                text = if (result.outcome == SovereignHeartbeatOutcome.BLOCKED_AUTONOMOUS_L3) {
                                    "HARD BLOCKED — Headless L3 Forbidden"
                                } else {
                                    "HARD BLOCKED — Tainted Auto-Mutation Quarantined"
                                },
                                fontSize = 13.sp,
                                fontWeight = FontWeight.Bold,
                                color = HonestStatusLevel.BLOCKED.textColor()
                            )
                            Text(
                                text = ltrToken(result.explanation),
                                fontSize = 12.sp,
                                color = SelfwareColors.TextSecondary
                            )
                        }
                    }
                } else {
                    Text(
                        text = ltrToken(result.explanation),
                        style = MaterialTheme.typography.bodySmall,
                        color = SelfwareColors.TextSecondary
                    )
                }

                HbStudioKeyValueRow("Lean Outcome", result.outcome.wireName, isLargeFont)
                HbStudioKeyValueRow("Local LLM Tokens", "${result.llmTokensUsed} / ${SovereignHeartbeatEvaluator.MAX_HEARTBEAT_LLM_TOKENS}", isLargeFont)
                HbStudioKeyValueRow("Ambient Cloud Egress", egressBadge.label, isLargeFont)
                HbStudioKeyValueRow(
                    "OS Background Scheduler",
                    if (osSchedulerReceipt.isOsRegistered) {
                        osSchedulerReceipt.honestStatusLabel
                    } else {
                        "UNREGISTERED_MANUAL_ONLY · ${osSchedulerReceipt.honestStatusLabel}"
                    },
                    isLargeFont
                )
                HbStudioKeyValueRow("Local State Mutated", if (result.mutatedLocalState) "YES (Foreground Evaluation)" else "NO (0 Mutations)", isLargeFont)
                HbStudioKeyValueRow(
                    "Foreground L3 Biometric Eval",
                    if (result.executedL3 && state.heartbeatContext.hasVerifiedBiometricReceipt) {
                        "VERIFIED P-256 RECEIPT (${state.heartbeatContext.biometricReceipt?.shortSignaturePrefix.orEmpty()})"
                    } else {
                        "NO (Hardware Biometric Required)"
                    },
                    isLargeFont
                )
            }
        },
        // Card 2: 4 One-Tap Quick Tests
        {
            HbStudioSectionCard {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = "4 ONE-TAP HB1 QUICK TESTS",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextMuted,
                        modifier = Modifier.align(Alignment.CenterVertically).semantics { heading() }
                    )
                    HonestStatusBadge("FAIL-CLOSED VERIFIED", HonestStatusLevel.INFO)
                }

                HeartbeatQuickTestPreset.entries.forEach { preset ->
                    val isSelected = state.activeQuickTest == preset
                    val accent = when {
                        preset.expectedOutcome.isHardBlocked -> HbStudioCrimsonFill
                        preset == HeartbeatQuickTestPreset.THERMAL_DEFERRAL -> HbStudioAmberFill
                        else -> HbStudioEmeraldFill
                    }
                    Surface(
                        color = if (isSelected) accent else SelfwareColors.PanelAlt,
                        shape = RoundedCornerShape(12.dp),
                        border = BorderStroke(if (isSelected) 1.5.dp else 1.dp, if (isSelected) accent else SelfwareColors.Hairline),
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = 48.dp)
                            .clip(RoundedCornerShape(12.dp))
                            .clickable { onStateChange(state.applyQuickTest(preset)) }
                            .testTag("hb_quick_${preset.id}")
                            .semantics(mergeDescendants = true) {
                                role = Role.Button
                                selected = isSelected
                            }
                    ) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp)
                        ) {
                            Icon(
                                imageVector = preset.icon,
                                contentDescription = null,
                                tint = if (isSelected) Color.White else SelfwareColors.TextPrimary,
                                modifier = Modifier.size(16.dp)
                            )
                            Text(
                                text = ltrToken(preset.title),
                                fontSize = 12.sp,
                                fontWeight = FontWeight.Bold,
                                color = if (isSelected) Color.White else SelfwareColors.TextPrimary
                            )
                        }
                    }
                }
            }
        },
        // Card 3: Autonomy Level & Safety Toggles
        {
            HbStudioSectionCard {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = "AUTONOMY LEVEL (L0–L3) & SAFETY GATES",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextMuted,
                        modifier = Modifier.align(Alignment.CenterVertically).semantics { heading() }
                    )
                    HonestStatusBadge(
                        state.heartbeatContext.requestedLevel.shortCode,
                        if (state.heartbeatContext.requestedLevel == HeartbeatAutonomyLevel.L3_IRREVERSIBLE_OR_VALUE) {
                            HonestStatusLevel.BLOCKED
                        } else {
                            HonestStatusLevel.INFO
                        }
                    )
                }

                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    HeartbeatAutonomyLevel.entries.forEach { level ->
                        val isSelected = state.heartbeatContext.requestedLevel == level
                        val fill = if (level == HeartbeatAutonomyLevel.L3_IRREVERSIBLE_OR_VALUE) HbStudioCrimsonFill else HbStudioCobaltFill
                        Surface(
                            color = if (isSelected) fill else SelfwareColors.PanelAlt,
                            shape = RoundedCornerShape(12.dp),
                            border = BorderStroke(if (isSelected) 1.5.dp else 1.dp, if (isSelected) fill else SelfwareColors.Hairline),
                            modifier = Modifier
                                .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                                .clip(RoundedCornerShape(12.dp))
                                .clickable {
                                    onStateChange(
                                        state.copy(
                                            heartbeatContext = state.heartbeatContext.copy(requestedLevel = level),
                                            activeQuickTest = null
                                        )
                                    )
                                }
                                .testTag("hb_level_${level.wireName}")
                        ) {
                            Box(contentAlignment = Alignment.Center, modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp)) {
                                Text(
                                    text = level.title,
                                    fontSize = 12.sp,
                                    fontWeight = if (isSelected) FontWeight.Bold else FontWeight.SemiBold,
                                    color = if (isSelected) Color.White else SelfwareColors.TextPrimary
                                )
                            }
                        }
                    }
                }

                Text(
                    text = state.heartbeatContext.requestedLevel.plainEnglishDescription,
                    style = MaterialTheme.typography.bodySmall,
                    color = SelfwareColors.TextSecondary
                )

                HbToggleRow(
                    tag = "hb_toggle_prefilter_delta",
                    title = "Rust Pre-Filter Delta Detected",
                    subtitle = if (state.heartbeatContext.prefilterDeltaDetected) "Changed rows detected — proceed to circuit breaker" else "No delta — instant HEARTBEAT_OK (0 tokens)",
                    isOn = state.heartbeatContext.prefilterDeltaDetected,
                    activeColor = HbStudioCobaltFill,
                    icon = Icons.Default.Memory,
                    onToggle = {
                        onStateChange(
                            state.copy(
                                heartbeatContext = state.heartbeatContext.copy(
                                    prefilterDeltaDetected = !state.heartbeatContext.prefilterDeltaDetected
                                ),
                                activeQuickTest = null
                            )
                        )
                    }
                )
                HbToggleRow(
                    tag = "hb_toggle_active_hours",
                    title = "In Active Hours Window",
                    subtitle = if (state.heartbeatContext.inActiveHours) "Active daytime window" else "Quiet hours — stays silent (0 tokens)",
                    isOn = state.heartbeatContext.inActiveHours,
                    activeColor = HbStudioEmeraldFill,
                    icon = if (state.heartbeatContext.inActiveHours) Icons.Default.WbSunny else Icons.Default.NightsStay,
                    onToggle = {
                        onStateChange(
                            state.copy(
                                heartbeatContext = state.heartbeatContext.copy(
                                    inActiveHours = !state.heartbeatContext.inActiveHours
                                ),
                                activeQuickTest = null
                            )
                        )
                    }
                )
                HbToggleRow(
                    tag = "hb_toggle_taint_present",
                    title = "Untrusted Input Taint Present",
                    subtitle = if (state.heartbeatContext.taintPresent) "External OCR/PDF/BLE taint — blocks L1/L3 mutations" else "Clean local trusted input",
                    isOn = state.heartbeatContext.taintPresent,
                    activeColor = HbStudioCrimsonFill,
                    icon = Icons.Default.Warning,
                    onToggle = {
                        onStateChange(
                            state.copy(
                                heartbeatContext = state.heartbeatContext.copy(
                                    taintPresent = !state.heartbeatContext.taintPresent
                                ),
                                activeQuickTest = null
                            )
                        )
                    }
                )
                HbHardwareBiometricReceiptGateRow(
                    hasVerifiedReceipt = state.heartbeatContext.hasVerifiedBiometricReceipt,
                    receipt = state.heartbeatContext.biometricReceipt,
                    isPromptInFlight = isBiometricPromptInFlight,
                    onAuthenticateHardwareBiometric = onRequestHardwareBiometric,
                    onClearReceipt = onClearHardwareBiometricReceipt
                )
            }
        },
        // Card 4: Thermal & Battery Circuit Breaker
        {
            HbStudioSectionCard(
                borderColor = if (constrained) SelfwareColors.StatusBlocked.copy(alpha = 0.65f) else SelfwareColors.Hairline
            ) {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = "THERMAL & BATTERY CIRCUIT BREAKER",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextMuted,
                        modifier = Modifier.align(Alignment.CenterVertically).semantics { heading() }
                    )
                    HonestStatusBadge(
                        "T${state.heartbeatContext.clampedThermalState}/4",
                        when {
                            state.heartbeatContext.clampedThermalState >= 3 -> HonestStatusLevel.BLOCKED
                            state.heartbeatContext.clampedThermalState == 2 -> HonestStatusLevel.PARTIAL
                            else -> HonestStatusLevel.VERIFIED
                        }
                    )
                    HonestStatusBadge(
                        "${state.heartbeatContext.clampedBatteryPct}% ${if (state.heartbeatContext.pluggedIn) "AC" else "BAT"}",
                        if (!state.heartbeatContext.pluggedIn && state.heartbeatContext.clampedBatteryPct < 15) {
                            HonestStatusLevel.BLOCKED
                        } else {
                            HonestStatusLevel.VERIFIED
                        }
                    )
                }

                Text(
                    text = "THERMAL STATE (0 NOMINAL · 3–4 DEFER)",
                    fontFamily = FontFamily.Monospace,
                    fontSize = 10.sp,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextMuted
                )

                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    (0..4).forEach { level ->
                        val isSelected = state.heartbeatContext.clampedThermalState == level
                        val fill = when {
                            level >= 3 -> HbStudioCrimsonFill
                            level == 2 -> HbStudioAmberFill
                            else -> HbStudioEmeraldFill
                        }
                        Surface(
                            color = if (isSelected) fill else SelfwareColors.PanelAlt,
                            shape = RoundedCornerShape(12.dp),
                            border = BorderStroke(if (isSelected) 1.5.dp else 1.dp, if (isSelected) fill else SelfwareColors.Hairline),
                            modifier = Modifier
                                .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                                .clip(RoundedCornerShape(12.dp))
                                .clickable {
                                    onStateChange(
                                        state.copy(
                                            heartbeatContext = state.heartbeatContext.copy(thermalState = level),
                                            activeQuickTest = null
                                        )
                                    )
                                }
                                .testTag("hb_thermal_$level")
                        ) {
                            Row(
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(4.dp),
                                modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp)
                            ) {
                                Icon(
                                    imageVector = if (level >= 3) Icons.Default.LocalFireDepartment else Icons.Default.Memory,
                                    contentDescription = null,
                                    tint = if (isSelected) Color.White else SelfwareColors.TextPrimary,
                                    modifier = Modifier.size(14.dp)
                                )
                                Text(
                                    text = ltrToken("T$level"),
                                    fontFamily = FontFamily.Monospace,
                                    fontSize = 12.sp,
                                    fontWeight = FontWeight.Bold,
                                    color = if (isSelected) Color.White else SelfwareColors.TextPrimary
                                )
                            }
                        }
                    }
                }

                Text(
                    text = "BATTERY LEVEL (5%–100%) & CHARGER",
                    fontFamily = FontFamily.Monospace,
                    fontSize = 10.sp,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextMuted
                )

                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    listOf(5, 14, 15, 50, 85, 100).forEach { pct ->
                        val isSelected = state.heartbeatContext.clampedBatteryPct == pct
                        val fill = if (pct < 15 && !state.heartbeatContext.pluggedIn) HbStudioCrimsonFill else HbStudioCobaltFill
                        Surface(
                            color = if (isSelected) fill else SelfwareColors.PanelAlt,
                            shape = RoundedCornerShape(12.dp),
                            border = BorderStroke(if (isSelected) 1.5.dp else 1.dp, if (isSelected) fill else SelfwareColors.Hairline),
                            modifier = Modifier
                                .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                                .clip(RoundedCornerShape(12.dp))
                                .clickable {
                                    onStateChange(
                                        state.copy(
                                            heartbeatContext = state.heartbeatContext.copy(batteryPct = pct),
                                            activeQuickTest = null
                                        )
                                    )
                                }
                                .testTag("hb_battery_$pct")
                        ) {
                            Box(contentAlignment = Alignment.Center, modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp)) {
                                Text(
                                    text = ltrToken("$pct%"),
                                    fontFamily = FontFamily.Monospace,
                                    fontSize = 12.sp,
                                    fontWeight = FontWeight.Bold,
                                    color = if (isSelected) Color.White else SelfwareColors.TextPrimary
                                )
                            }
                        }
                    }
                    HbActionChipButton(
                        label = "-5%",
                        tag = "hb_battery_minus5",
                        onClick = {
                            onStateChange(
                                state.copy(
                                    heartbeatContext = state.heartbeatContext.copy(
                                        batteryPct = (state.heartbeatContext.clampedBatteryPct - 5).coerceAtLeast(5)
                                    ),
                                    activeQuickTest = null
                                )
                            )
                        }
                    )
                    HbActionChipButton(
                        label = "+5%",
                        tag = "hb_battery_plus5",
                        onClick = {
                            onStateChange(
                                state.copy(
                                    heartbeatContext = state.heartbeatContext.copy(
                                        batteryPct = (state.heartbeatContext.clampedBatteryPct + 5).coerceAtMost(100)
                                    ),
                                    activeQuickTest = null
                                )
                            )
                        }
                    )
                }

                HbToggleRow(
                    tag = "hb_toggle_plugged_in",
                    title = if (state.heartbeatContext.pluggedIn) "Plugged In (AC Power Active)" else "On Battery Power — Tap to Plug In",
                    subtitle = "Plugged-in devices below 15% are permitted when thermal < 3.",
                    isOn = state.heartbeatContext.pluggedIn,
                    activeColor = HbStudioEmeraldFill,
                    icon = if (state.heartbeatContext.pluggedIn) Icons.Default.Bolt else Icons.Default.BatteryFull,
                    onToggle = {
                        onStateChange(
                            state.copy(
                                heartbeatContext = state.heartbeatContext.copy(pluggedIn = !state.heartbeatContext.pluggedIn),
                                activeQuickTest = null
                            )
                        )
                    }
                )
            }
        },
        // Card 5: Declarative HEARTBEAT.md Spec
        {
            HbStudioSectionCard {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = "DECLARATIVE HEARTBEAT.MD SPEC",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextMuted,
                        modifier = Modifier.align(Alignment.CenterVertically).semantics { heading() }
                    )
                    HonestStatusBadge("IN-MEMORY SPEC · ${egressBadge.label}", egressBadge.level)
                    HonestStatusBadge(
                        if (osSchedulerReceipt.isOsRegistered) "JOBSCHEDULER ARMED" else "UNREGISTERED_MANUAL_ONLY",
                        if (osSchedulerReceipt.isOsRegistered) HonestStatusLevel.VERIFIED else HonestStatusLevel.INFO
                    )
                }
                Text(
                    text = ltrToken(SovereignHeartbeatEvaluator.renderHeartbeatMarkdownSpec(state.heartbeatContext, result)),
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    color = SelfwareColors.TextPrimary,
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(SelfwareColors.PanelAlt, RoundedCornerShape(10.dp))
                        .padding(10.dp)
                )
            }
        }
    )

    HbStudioBentoContainer(isWideBento = isWideBento, cards = cards)
}

// MARK: - TAB 2 UI: 6-Stage Verified Data Pipeline & Golden-Set Accuracy Lab (ETL1)

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun DataPipelineTabSection(
    state: HeartbeatPipelineAndSynergyState,
    isWideBento: Boolean,
    isLargeFont: Boolean,
    badgeSize: Dp,
    egressBadge: HonestZeroEgressBadgeSpec,
    onStateChange: (HeartbeatPipelineAndSynergyState) -> Unit
) {
    val rec = state.activeRecord
    val holds = VerifiedEtlPipelineEngine.conservationHolds(rec)
    val delta = rec.discrepancyCents
    val candidate = state.activeRuleCandidate
    val promoted = candidate.canPromote

    val cards: List<@Composable () -> Unit> = listOf(
        // Card 1: 3 Demo Presets + Ledger
        {
            HbStudioSectionCard {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = "6-STAGE VERIFIED ETL · ETL1",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextMuted,
                        modifier = Modifier.align(Alignment.CenterVertically).semantics { heading() }
                    )
                    state.lastPipelineDecision?.let { dec ->
                        HonestStatusBadge(dec.badgeLabel, dec.badgeLevel, modifier = Modifier.testTag("etl_last_decision_badge"))
                    }
                    HonestStatusBadge("ZERO FLOATS · INTEGER CENTS", HonestStatusLevel.VERIFIED)
                }

                PipelineDemoPreset.entries.forEach { preset ->
                    val isSelected = state.activePipelinePreset == preset
                    val fill = when (preset) {
                        PipelineDemoPreset.HOSPITAL_EOB_MISMATCH -> HbStudioAmberFill
                        PipelineDemoPreset.DUPLICATE_PDF_REPLAY -> HbStudioCobaltFill
                        PipelineDemoPreset.CLEAN_GROCERY_RECEIPT -> HbStudioEmeraldFill
                    }
                    Surface(
                        color = if (isSelected) fill else SelfwareColors.PanelAlt,
                        shape = RoundedCornerShape(12.dp),
                        border = BorderStroke(if (isSelected) 1.5.dp else 1.dp, if (isSelected) fill else SelfwareColors.Hairline),
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = 48.dp)
                            .clip(RoundedCornerShape(12.dp))
                            .clickable { onStateChange(state.runPipelinePreset(preset).first) }
                            .testTag("etl_preset_${preset.id}")
                    ) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp)
                        ) {
                            Icon(
                                imageVector = preset.icon,
                                contentDescription = null,
                                tint = if (isSelected) Color.White else SelfwareColors.TextPrimary,
                                modifier = Modifier.size(16.dp)
                            )
                            Text(
                                text = ltrToken(preset.title),
                                fontSize = 12.sp,
                                fontWeight = FontWeight.Bold,
                                color = if (isSelected) Color.White else SelfwareColors.TextPrimary
                            )
                        }
                    }
                }

                HbStudioKeyValueRow("Verified Committed Rows", "${state.ledger.committedCount}", isLargeFont)
                HbStudioKeyValueRow("Idempotent Dup Skips", "${state.ledger.duplicateSkipsCount} (0 Dupes)", isLargeFont)
                HbStudioKeyValueRow("Human Review Queue", "${state.ledger.reviewQueueCount}", isLargeFont)
                HbStudioKeyValueRow("Pinned Golden Cases", "${state.ledger.pinnedGoldenCases.size}", isLargeFont)
                HbStudioKeyValueRow("Ambient Cloud Egress", egressBadge.label, isLargeFont)

                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Surface(
                        color = HbStudioCobaltFill,
                        shape = RoundedCornerShape(12.dp),
                        modifier = Modifier
                            .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                            .clip(RoundedCornerShape(12.dp))
                            .clickable { onStateChange(state.runActivePipelineRecord().first) }
                            .testTag("etl_run_active_btn")
                    ) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp)
                        ) {
                            Icon(Icons.Default.Shield, contentDescription = null, tint = Color.White, modifier = Modifier.size(16.dp))
                            Text("Run 6-Stage Pipeline", fontSize = 12.sp, fontWeight = FontWeight.Bold, color = Color.White)
                        }
                    }
                    HbActionChipButton(
                        label = "Reset Ledger",
                        tag = "etl_reset_ledger_btn",
                        onClick = { onStateChange(state.resetPipelineLedger()) }
                    )
                }
            }
        },
        // Card 2: Exact Integer-Cent Conservation + Inline Human Review Card
        {
            HbStudioSectionCard(
                borderColor = if (holds) SelfwareColors.StatusVerified.copy(alpha = 0.65f) else SelfwareColors.StatusBlocked.copy(alpha = 0.75f)
            ) {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = "EXACT INTEGER-CENT CONSERVATION",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextMuted,
                        modifier = Modifier.align(Alignment.CenterVertically).semantics { heading() }
                    )
                    HonestStatusBadge(
                        if (holds) "CONSERVATION HOLDS (0¢)" else "MISMATCH (${VerifiedEtlPipelineEngine.formatCents(delta, signed = true)})",
                        if (holds) HonestStatusLevel.VERIFIED else HonestStatusLevel.BLOCKED
                    )
                }

                Text(
                    text = rec.title,
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextPrimary
                )

                HbStudioKeyValueRow("SHA-256 Digest", "${rec.shortSha256Prefix}…", isLargeFont)
                HbStudioKeyValueRow("Line Items Sum (cents)", "${VerifiedEtlPipelineEngine.formatCents(rec.lineItemsSumCents)} (${rec.lineItemsSumCents}¢)", isLargeFont)
                HbStudioKeyValueRow("Tax (cents)", "${VerifiedEtlPipelineEngine.formatCents(rec.taxCents)} (${rec.taxCents}¢)", isLargeFont)
                HbStudioKeyValueRow("Discount (cents)", "${VerifiedEtlPipelineEngine.formatCents(rec.discountCents)} (${rec.discountCents}¢)", isLargeFont)
                HbStudioKeyValueRow("Declared Total (cents)", "${VerifiedEtlPipelineEngine.formatCents(rec.declaredTotalCents)} (${rec.declaredTotalCents}¢)", isLargeFont)

                Text(
                    text = ltrToken("Equation: ${rec.lineItemsSumCents}¢ + ${rec.taxCents}¢ ${if (holds) "==" else "!="} ${rec.declaredTotalCents}¢ + ${rec.discountCents}¢"),
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.Bold,
                    color = if (holds) HonestStatusLevel.VERIFIED.textColor() else HonestStatusLevel.BLOCKED.textColor()
                )

                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    listOf(-1 to "-$0.01", 1 to "+$0.01", 1250 to "+$12.50").forEach { (deltaVal, label) ->
                        HbActionChipButton(
                            label = "Total $label",
                            tag = "etl_tweak_$deltaVal",
                            onClick = { onStateChange(state.adjustDeclaredTotal(deltaVal)) }
                        )
                    }
                }

                if (!holds || !rec.spanGrounded) {
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(SelfwareColors.StatusBlocked.copy(alpha = 0.08f), RoundedCornerShape(12.dp))
                            .border(1.5.dp, SelfwareColors.StatusBlocked.copy(alpha = 0.65f), RoundedCornerShape(12.dp))
                            .padding(12.dp)
                            .testTag("etl_inline_human_review_card"),
                        verticalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        FlowRow(
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                            verticalArrangement = Arrangement.spacedBy(6.dp)
                        ) {
                            Text(
                                text = "INLINE 1-TAP HUMAN REVIEW CARD",
                                fontFamily = FontFamily.Monospace,
                                fontSize = 11.sp,
                                fontWeight = FontWeight.Bold,
                                color = HonestStatusLevel.BLOCKED.textColor()
                            )
                            HonestStatusBadge("NEVER SILENTLY COMMITTED", HonestStatusLevel.BLOCKED)
                        }
                        Text(
                            text = if (!holds) {
                                "Discrepancy of ${VerifiedEtlPipelineEngine.formatCents(delta, signed = true)} (${abs(delta)}¢) detected between itemized CPT/receipt lines (${VerifiedEtlPipelineEngine.formatCents(rec.leftSideCents)}) and declared total (${VerifiedEtlPipelineEngine.formatCents(rec.rightSideCents)}). Vault commit blocked fail-closed."
                            } else {
                                "Extracted field lacks a grounded source bounding box. Confirm source crop before committing."
                            },
                            fontSize = 12.sp,
                            color = SelfwareColors.TextPrimary
                        )
                        Surface(
                            color = HbStudioEmeraldFill,
                            shape = RoundedCornerShape(12.dp),
                            modifier = Modifier
                                .fillMaxWidth()
                                .heightIn(min = 48.dp)
                                .clip(RoundedCornerShape(12.dp))
                                .clickable { onStateChange(state.fixMismatchAndPinAsGoldenCase().first) }
                                .testTag("etl_fix_and_pin_golden_btn")
                        ) {
                            Row(
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.Center,
                                modifier = Modifier.padding(horizontal = 14.dp, vertical = 10.dp)
                            ) {
                                Icon(Icons.Default.PushPin, contentDescription = null, tint = Color.White, modifier = Modifier.size(16.dp))
                                Spacer(modifier = Modifier.size(6.dp))
                                Text("Fix & Pin as Golden Test Case", fontSize = 12.sp, fontWeight = FontWeight.Bold, color = Color.White)
                            }
                        }
                    }
                }
            }
        },
        // Card 3: 6 Deterministic Stages
        {
            HbStudioSectionCard {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = "6-STAGE DETERMINISTIC PIPELINE",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextMuted,
                        modifier = Modifier.align(Alignment.CenterVertically).semantics { heading() }
                    )
                    HonestStatusBadge("IDEMPOTENT · ${egressBadge.label}", egressBadge.level)
                }

                EtlPipelineStage.entries.forEach { stage ->
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(SelfwareColors.PanelAlt, RoundedCornerShape(10.dp))
                            .padding(8.dp),
                        verticalAlignment = Alignment.Top,
                        horizontalArrangement = Arrangement.spacedBy(10.dp)
                    ) {
                        Box(
                            contentAlignment = Alignment.Center,
                            modifier = Modifier
                                .size(badgeSize)
                                .clip(CircleShape)
                                .background(SelfwareColors.Accent.copy(alpha = 0.16f))
                        ) {
                            Text(
                                text = ltrToken("${stage.number}"),
                                fontFamily = FontFamily.Monospace,
                                fontSize = 11.sp,
                                fontWeight = FontWeight.Bold,
                                color = HonestStatusLevel.INFO.textColor()
                            )
                        }
                        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                            Text(stage.shortTitle, fontSize = 12.sp, fontWeight = FontWeight.Bold, color = SelfwareColors.TextPrimary)
                            Text(ltrToken(stage.detail), fontSize = 12.sp, color = SelfwareColors.TextSecondary)
                        }
                    }
                }
            }
        },
        // Card 4: Golden-Set Regression Gate
        {
            HbStudioSectionCard(
                borderColor = if (promoted) SelfwareColors.StatusVerified.copy(alpha = 0.75f) else SelfwareColors.StatusBlocked.copy(alpha = 0.75f)
            ) {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = "GOLDEN-SET REGRESSION GATE",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextMuted,
                        modifier = Modifier.align(Alignment.CenterVertically).semantics { heading() }
                    )
                    HonestStatusBadge(
                        if (promoted) "PROMOTION PASSED" else "PROMOTION BLOCKED",
                        if (promoted) HonestStatusLevel.VERIFIED else HonestStatusLevel.BLOCKED,
                        modifier = Modifier.testTag("etl_golden_gate_badge")
                    )
                }

                HbStudioKeyValueRow("Candidate Rule", candidate.ruleVersionLabel, isLargeFont)
                HbStudioKeyValueRow("Golden Field Accuracy", "${VerifiedEtlPipelineEngine.formatBps(candidate.goldenAccuracyBps)} (min ${VerifiedEtlPipelineEngine.formatBps(candidate.minRequiredBps)})", isLargeFont)
                HbStudioKeyValueRow("Conservation Failures", "${candidate.conservationFails} (must be 0)", isLargeFont)
                HbStudioKeyValueRow("Active Pinned Suite", "${state.ledger.pinnedGoldenCases.size} Golden Cases", isLargeFont)

                VerifiedEtlPipelineEngine.DEFAULT_RULE_CANDIDATES.forEachIndexed { idx, preset ->
                    val isSelected = state.activeRuleCandidate == preset
                    val fill = if (preset.canPromote) HbStudioEmeraldFill else HbStudioCrimsonFill
                    Surface(
                        color = if (isSelected) fill else SelfwareColors.PanelAlt,
                        shape = RoundedCornerShape(12.dp),
                        border = BorderStroke(if (isSelected) 1.5.dp else 1.dp, if (isSelected) fill else SelfwareColors.Hairline),
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = 48.dp)
                            .clip(RoundedCornerShape(12.dp))
                            .clickable { onStateChange(state.copy(activeRuleCandidate = preset)) }
                            .testTag("etl_golden_preset_$idx")
                    ) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp)
                        ) {
                            Icon(
                                imageVector = if (preset.canPromote) Icons.Default.CheckCircle else Icons.Default.GppBad,
                                contentDescription = null,
                                tint = if (isSelected) Color.White else SelfwareColors.TextPrimary,
                                modifier = Modifier.size(16.dp)
                            )
                            Text(
                                text = ltrToken(preset.ruleVersionLabel),
                                fontSize = 12.sp,
                                fontWeight = FontWeight.Bold,
                                color = if (isSelected) Color.White else SelfwareColors.TextPrimary
                            )
                        }
                    }
                }

                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    HbActionChipButton(
                        label = "-0.50% Acc",
                        tag = "etl_golden_acc_minus",
                        onClick = {
                            onStateChange(
                                state.copy(
                                    activeRuleCandidate = candidate.copy(
                                        goldenAccuracyBps = (candidate.goldenAccuracyBps - 50).coerceAtLeast(0)
                                    )
                                )
                            )
                        }
                    )
                    HbActionChipButton(
                        label = "+0.50% Acc",
                        tag = "etl_golden_acc_plus",
                        onClick = {
                            onStateChange(
                                state.copy(
                                    activeRuleCandidate = candidate.copy(
                                        goldenAccuracyBps = (candidate.goldenAccuracyBps + 50).coerceAtMost(10_000)
                                    )
                                )
                            )
                        }
                    )
                    Surface(
                        color = if (candidate.conservationFails == 0) HbStudioCrimsonFill else HbStudioEmeraldFill,
                        shape = RoundedCornerShape(12.dp),
                        modifier = Modifier
                            .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                            .clip(RoundedCornerShape(12.dp))
                            .clickable {
                                onStateChange(
                                    state.copy(
                                        activeRuleCandidate = candidate.copy(
                                            conservationFails = if (candidate.conservationFails == 0) 1 else 0
                                        )
                                    )
                                )
                            }
                            .testTag("etl_golden_toggle_fail")
                    ) {
                        Box(contentAlignment = Alignment.Center, modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp)) {
                            Text(
                                text = if (candidate.conservationFails == 0) "Inject 1¢ Fail" else "Clear Fail (0)",
                                fontFamily = FontFamily.Monospace,
                                fontSize = 12.sp,
                                fontWeight = FontWeight.Bold,
                                color = Color.White
                            )
                        }
                    }
                }
            }
        }
    )

    HbStudioBentoContainer(isWideBento = isWideBento, cards = cards)
}

// MARK: - TAB 3 UI: 12 Novel Composable Cross-Domain Synergies

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ComposableSynergiesTabSection(
    state: HeartbeatPipelineAndSynergyState,
    isWideBento: Boolean,
    isLargeFont: Boolean,
    badgeSize: Dp,
    egressBadge: HonestZeroEgressBadgeSpec,
    onStateChange: (HeartbeatPipelineAndSynergyState) -> Unit
) {
    val plan = state.activeSplicedPlan
    val spliceCandidates = ComposableSynergyCatalog.allSynergies
        .filter { it.id != state.selectedSynergyId }
        .take(4)

    val cards: List<@Composable () -> Unit> = listOf(
        // Card 1: 12 Flagship Synergies Browser
        {
            HbStudioSectionCard {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = "12 COMPOSABLE CROSS-DOMAIN SYNERGIES",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextMuted,
                        modifier = Modifier.align(Alignment.CenterVertically).semantics { heading() }
                    )
                    HonestStatusBadge("12 FLAGSHIP · ${egressBadge.label}", egressBadge.level)
                }

                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    ComposableSynergyCatalog.allSynergies.forEach { synergy ->
                        val isSelected = state.selectedSynergyId == synergy.id
                        Surface(
                            color = if (isSelected) HbStudioCobaltFill else SelfwareColors.PanelAlt,
                            shape = RoundedCornerShape(12.dp),
                            border = BorderStroke(
                                if (isSelected) 1.5.dp else 1.dp,
                                if (isSelected) HbStudioCobaltFill else SelfwareColors.Hairline
                            ),
                            modifier = Modifier
                                .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                                .clip(RoundedCornerShape(12.dp))
                                .clickable { onStateChange(state.selectSynergy(synergy)) }
                                .testTag("syn_select_${synergy.id}")
                        ) {
                            Box(contentAlignment = Alignment.Center, modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp)) {
                                Text(
                                    text = synergy.shortChipTitle,
                                    fontSize = 12.sp,
                                    fontWeight = if (isSelected) FontWeight.Bold else FontWeight.Medium,
                                    color = if (isSelected) Color.White else SelfwareColors.TextPrimary
                                )
                            }
                        }
                    }
                }
            }
        },
        // Card 2: Typed Component Chain Inspector
        {
            HbStudioSectionCard(borderColor = SelfwareColors.Accent.copy(alpha = 0.65f)) {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = "TYPED COMPONENT CHAIN",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextMuted,
                        modifier = Modifier.align(Alignment.CenterVertically).semantics { heading() }
                    )
                    HonestStatusBadge(plan.effectiveTaint.badgeLabel, plan.effectiveTaint.badgeLevel, modifier = Modifier.testTag("syn_taint_badge"))
                    HonestStatusBadge(egressBadge.label, egressBadge.level, modifier = Modifier.testTag("syn_egress_badge"))
                }

                Text(
                    text = plan.primary.title,
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.Bold,
                    color = SelfwareColors.TextPrimary
                )

                plan.partner?.let { partner ->
                    Text(
                        text = "Spliced with: ${partner.title}",
                        fontSize = 12.sp,
                        fontWeight = FontWeight.SemiBold,
                        color = HonestStatusLevel.INFO.textColor()
                    )
                }

                plan.chainSteps.forEachIndexed { idx, step ->
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(SelfwareColors.PanelAlt, RoundedCornerShape(10.dp))
                            .padding(8.dp),
                        verticalAlignment = Alignment.Top,
                        horizontalArrangement = Arrangement.spacedBy(10.dp)
                    ) {
                        Box(
                            contentAlignment = Alignment.Center,
                            modifier = Modifier
                                .size(badgeSize)
                                .clip(CircleShape)
                                .background(SelfwareColors.Accent.copy(alpha = 0.16f))
                        ) {
                            Text(
                                text = ltrToken("${idx + 1}"),
                                fontFamily = FontFamily.Monospace,
                                fontSize = 11.sp,
                                fontWeight = FontWeight.Bold,
                                color = HonestStatusLevel.INFO.textColor()
                            )
                        }
                        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                            Text(
                                text = step.stage.uppercase(Locale.US),
                                fontFamily = FontFamily.Monospace,
                                fontSize = 10.sp,
                                fontWeight = FontWeight.Bold,
                                color = SelfwareColors.TextMuted
                            )
                            Text(
                                text = ltrToken(step.detail),
                                fontSize = 12.sp,
                                fontWeight = FontWeight.SemiBold,
                                color = SelfwareColors.TextPrimary
                            )
                        }
                    }
                }
            }
        },
        // Card 3: 4 Polymorphic Views Switcher
        {
            HbStudioSectionCard {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = "POLYMORPHIC VIEW SWITCHER",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextMuted,
                        modifier = Modifier.align(Alignment.CenterVertically).semantics { heading() }
                    )
                    HonestStatusBadge(state.selectedSynergyView.title.uppercase(Locale.US), HonestStatusLevel.INFO)
                }

                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    SynergyPolymorphicViewMode.entries.forEach { mode ->
                        val isSelected = state.selectedSynergyView == mode
                        Surface(
                            color = if (isSelected) HbStudioCobaltFill else SelfwareColors.PanelAlt,
                            shape = RoundedCornerShape(12.dp),
                            border = BorderStroke(
                                if (isSelected) 1.5.dp else 1.dp,
                                if (isSelected) HbStudioCobaltFill else SelfwareColors.Hairline
                            ),
                            modifier = Modifier
                                .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                                .clip(RoundedCornerShape(12.dp))
                                .clickable { onStateChange(state.copy(selectedSynergyView = mode)) }
                                .testTag("syn_view_${mode.id}")
                        ) {
                            Row(
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                                modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp)
                            ) {
                                Icon(
                                    imageVector = mode.icon,
                                    contentDescription = null,
                                    tint = if (isSelected) Color.White else SelfwareColors.TextPrimary,
                                    modifier = Modifier.size(16.dp)
                                )
                                Text(
                                    text = mode.title,
                                    fontSize = 12.sp,
                                    fontWeight = if (isSelected) FontWeight.Bold else FontWeight.SemiBold,
                                    color = if (isSelected) Color.White else SelfwareColors.TextPrimary
                                )
                            }
                        }
                    }
                }

                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(SelfwareColors.PanelAlt, RoundedCornerShape(10.dp))
                        .padding(10.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    when (state.selectedSynergyView) {
                        SynergyPolymorphicViewMode.KPI_BENTO -> {
                            HbStudioKeyValueRow(plan.primary.primaryKpiLabel, plan.primary.primaryKpiValue, isLargeFont)
                            HbStudioKeyValueRow("Monotonic Taint Lattice", plan.effectiveTaint.badgeLabel, isLargeFont)
                            HbStudioKeyValueRow("Autonomy Ceiling", plan.effectiveAutonomyCeiling.title, isLargeFont)
                            HbStudioKeyValueRow("Cloud Egress", egressBadge.label, isLargeFont)
                            HbStudioKeyValueRow("Formal Bounds", plan.primary.proofTheoremRef, isLargeFont)
                        }
                        SynergyPolymorphicViewMode.TABLE -> {
                            plan.chainSteps.forEach { row ->
                                HbStudioKeyValueRow(row.stage, row.detail, isLargeFont)
                            }
                            HbStudioKeyValueRow("Egress", egressBadge.label, isLargeFont)
                        }
                        SynergyPolymorphicViewMode.TIMELINE -> {
                            plan.chainSteps.forEachIndexed { idx, row ->
                                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                    Text(
                                        text = ltrToken("T+${idx + 1}"),
                                        fontFamily = FontFamily.Monospace,
                                        fontSize = 11.sp,
                                        fontWeight = FontWeight.Bold,
                                        color = HonestStatusLevel.VERIFIED.textColor()
                                    )
                                    Text(
                                        text = ltrToken("${row.stage}: ${row.detail}"),
                                        fontSize = 12.sp,
                                        color = SelfwareColors.TextPrimary
                                    )
                                }
                            }
                        }
                        SynergyPolymorphicViewMode.CANONICAL_MD -> {
                            Text(
                                text = ltrToken(ComposableSynergyCatalog.renderCanonicalMarkdown(plan, SynergyPolymorphicViewMode.CANONICAL_MD)),
                                fontFamily = FontFamily.Monospace,
                                fontSize = 11.sp,
                                color = SelfwareColors.TextPrimary
                            )
                        }
                    }
                }
            }
        },
        // Card 4: Live Monotonic Splice Composer
        {
            HbStudioSectionCard {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = "LIVE MONOTONIC SPLICE COMPOSER",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextMuted,
                        modifier = Modifier.align(Alignment.CenterVertically).semantics { heading() }
                    )
                    HonestStatusBadge("MONOTONIC TAINT LOCK", HonestStatusLevel.VERIFIED)
                }

                Text(
                    text = "Splice a second synergy onto '${plan.primary.shortChipTitle}'. Taint strictly joins monotonically (Clean ∨ Tainted = Tainted -> Human Gate) and cloud egress remains ${HeartbeatStudioTokens.ZERO_BYTES_NBSP}.",
                    style = MaterialTheme.typography.bodySmall,
                    color = SelfwareColors.TextSecondary
                )

                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    spliceCandidates.forEach { cand ->
                        val isSpliced = state.splicedPartnerId == cand.id
                        Surface(
                            color = if (isSpliced) HbStudioEmeraldFill else SelfwareColors.PanelAlt,
                            shape = RoundedCornerShape(12.dp),
                            border = BorderStroke(
                                if (isSpliced) 1.5.dp else 1.dp,
                                if (isSpliced) HbStudioEmeraldFill else SelfwareColors.Hairline
                            ),
                            modifier = Modifier
                                .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                                .clip(RoundedCornerShape(12.dp))
                                .clickable { onStateChange(state.toggleSplicePartner(cand)) }
                                .testTag("syn_splice_${cand.id}")
                        ) {
                            Row(
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                                modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp)
                            ) {
                                Icon(
                                    imageVector = Icons.Default.Link,
                                    contentDescription = null,
                                    tint = if (isSpliced) Color.White else SelfwareColors.TextPrimary,
                                    modifier = Modifier.size(14.dp)
                                )
                                Text(
                                    text = cand.shortChipTitle,
                                    fontSize = 12.sp,
                                    fontWeight = if (isSpliced) FontWeight.Bold else FontWeight.Medium,
                                    color = if (isSpliced) Color.White else SelfwareColors.TextPrimary
                                )
                            }
                        }
                    }
                }
            }
        }
    )

    HbStudioBentoContainer(isWideBento = isWideBento, cards = cards)
}

// MARK: - Shared Compose UI Helpers

@Composable
private fun HbStudioSectionCard(
    borderColor: Color = SelfwareColors.Hairline,
    content: @Composable () -> Unit
) {
    Card(
        colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
        border = BorderStroke(1.2.dp, borderColor),
        shape = RoundedCornerShape(12.dp),
        modifier = Modifier.fillMaxWidth()
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            content()
        }
    }
}

@Composable
private fun HbStudioKeyValueRow(
    label: String,
    value: String,
    isLargeFont: Boolean
) {
    if (isLargeFont) {
        Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(text = ltrToken(label), fontSize = 12.sp, color = SelfwareColors.TextSecondary)
            Text(
                text = ltrToken(value),
                fontFamily = FontFamily.Monospace,
                fontSize = 12.sp,
                fontWeight = FontWeight.SemiBold,
                color = SelfwareColors.TextPrimary
            )
        }
    } else {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.Top
        ) {
            Text(
                text = ltrToken(label),
                fontSize = 12.sp,
                color = SelfwareColors.TextSecondary,
                modifier = Modifier.weight(1f)
            )
            Spacer(modifier = Modifier.size(8.dp))
            Text(
                text = ltrToken(value),
                fontFamily = FontFamily.Monospace,
                fontSize = 12.sp,
                fontWeight = FontWeight.SemiBold,
                color = SelfwareColors.TextPrimary
            )
        }
    }
}

@Composable
private fun HbToggleRow(
    tag: String,
    title: String,
    subtitle: String,
    isOn: Boolean,
    activeColor: Color,
    icon: ImageVector,
    onToggle: () -> Unit
) {
    Surface(
        color = SelfwareColors.PanelAlt,
        shape = RoundedCornerShape(12.dp),
        border = BorderStroke(
            if (isOn) 1.5.dp else 1.dp,
            if (isOn) activeColor.copy(alpha = 0.75f) else SelfwareColors.Hairline
        ),
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 48.dp)
            .clip(RoundedCornerShape(12.dp))
            .clickable(onClick = onToggle)
            .testTag(tag)
            .semantics(mergeDescendants = true) {
                role = Role.Switch
                selected = isOn
            }
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp)
        ) {
            Box(
                contentAlignment = Alignment.Center,
                modifier = Modifier
                    .size(28.dp)
                    .clip(RoundedCornerShape(8.dp))
                    .background(if (isOn) activeColor else SelfwareColors.Panel)
            ) {
                Icon(
                    imageVector = icon,
                    contentDescription = null,
                    tint = if (isOn) Color.White else SelfwareColors.TextPrimary,
                    modifier = Modifier.size(16.dp)
                )
            }
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(title, fontSize = 12.sp, fontWeight = FontWeight.Bold, color = SelfwareColors.TextPrimary)
                Text(ltrToken(subtitle), fontSize = 11.sp, color = SelfwareColors.TextSecondary)
            }
            Box(
                contentAlignment = Alignment.Center,
                modifier = Modifier
                    .clip(RoundedCornerShape(8.dp))
                    .background(if (isOn) activeColor else SelfwareColors.Panel)
                    .padding(horizontal = 8.dp, vertical = 4.dp)
            ) {
                Text(
                    text = if (isOn) "ON" else "OFF",
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.Bold,
                    color = if (isOn) Color.White else SelfwareColors.TextMuted
                )
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun HbHardwareBiometricReceiptGateRow(
    hasVerifiedReceipt: Boolean,
    receipt: VerifiedHeartbeatBiometricReceipt?,
    isPromptInFlight: Boolean,
    onAuthenticateHardwareBiometric: () -> Unit,
    onClearReceipt: () -> Unit
) {
    val border = if (hasVerifiedReceipt) HbStudioEmeraldFill else SelfwareColors.StatusBlocked.copy(alpha = 0.65f)
    Surface(
        color = SelfwareColors.PanelAlt,
        shape = RoundedCornerShape(12.dp),
        border = BorderStroke(1.2.dp, border),
        modifier = Modifier
            .fillMaxWidth()
            .testTag("hb_hardware_biometric_gate")
    ) {
        Column(
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                Box(
                    contentAlignment = Alignment.Center,
                    modifier = Modifier
                        .size(32.dp)
                        .clip(RoundedCornerShape(8.dp))
                        .background(if (hasVerifiedReceipt) HbStudioEmeraldFill else HbStudioCrimsonFill)
                ) {
                    Icon(
                        imageVector = Icons.Default.Fingerprint,
                        contentDescription = null,
                        tint = Color.White,
                        modifier = Modifier.size(16.dp)
                    )
                }
                Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(
                        text = "Hardware Biometric L3 Gate (P-256 ECDSA)",
                        fontSize = 12.sp,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextPrimary
                    )
                    Text(
                        text = ltrToken(
                            if (hasVerifiedReceipt && receipt != null) {
                                "VERIFIED P-256 RECEIPT · ${receipt.hardwarePosture} · sig=${receipt.shortSignaturePrefix}"
                            } else {
                                "NO (Hardware Biometric Required) — UI switches cannot unlock L3; requires Keystore P-256 signature"
                            }
                        ),
                        fontSize = 11.sp,
                        color = SelfwareColors.TextSecondary
                    )
                }
                HonestStatusBadge(
                    label = if (hasVerifiedReceipt) "P-256 VERIFIED" else "NO (BIOMETRIC REQ)",
                    level = if (hasVerifiedReceipt) HonestStatusLevel.VERIFIED else HonestStatusLevel.BLOCKED
                )
            }

            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                HbActionChipButton(
                    label = if (isPromptInFlight) {
                        "Awaiting BiometricPrompt..."
                    } else {
                        "Authenticate Hardware Biometric (P-256)"
                    },
                    tag = "hb_request_hardware_biometric_btn",
                    onClick = {
                        if (!isPromptInFlight) {
                            onAuthenticateHardwareBiometric()
                        }
                    }
                )
                if (hasVerifiedReceipt) {
                    HbActionChipButton(
                        label = "Revoke Receipt",
                        tag = "hb_clear_biometric_receipt_btn",
                        onClick = onClearReceipt
                    )
                }
            }
        }
    }
}

@Composable
private fun HbActionChipButton(
    label: String,
    tag: String,
    onClick: () -> Unit
) {
    Surface(
        color = SelfwareColors.PanelAlt,
        shape = RoundedCornerShape(12.dp),
        border = BorderStroke(1.dp, SelfwareColors.Hairline),
        modifier = Modifier
            .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
            .clip(RoundedCornerShape(12.dp))
            .clickable(onClick = onClick)
            .testTag(tag)
    ) {
        Box(contentAlignment = Alignment.Center, modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp)) {
            Text(
                text = ltrToken(label),
                fontFamily = FontFamily.Monospace,
                fontSize = 12.sp,
                fontWeight = FontWeight.Bold,
                color = SelfwareColors.TextPrimary
            )
        }
    }
}

@Composable
private fun HbStatusBannerCard(
    text: String,
    isError: Boolean
) {
    val tint = if (isError) SelfwareColors.StatusBlocked else SelfwareColors.StatusVerified
    val ink = if (isError) HonestStatusLevel.BLOCKED.textColor() else HonestStatusLevel.VERIFIED.textColor()
    Text(
        text = ltrToken(text),
        fontFamily = FontFamily.Monospace,
        fontSize = 11.sp,
        color = ink,
        modifier = Modifier
            .fillMaxWidth()
            .background(tint.copy(alpha = 0.10f), RoundedCornerShape(10.dp))
            .border(1.dp, tint.copy(alpha = 0.45f), RoundedCornerShape(10.dp))
            .padding(10.dp)
            .testTag("hb_studio_status_banner")
    )
}
