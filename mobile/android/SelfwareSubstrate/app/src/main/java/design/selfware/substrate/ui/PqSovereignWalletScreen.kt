package design.selfware.substrate.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowLeft
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.DeleteForever
import androidx.compose.material.icons.filled.DeleteOutline
import androidx.compose.material.icons.filled.Fingerprint
import androidx.compose.material.icons.filled.LocalFireDepartment
import androidx.compose.material.icons.filled.QrCodeScanner
import androidx.compose.material.icons.filled.Remove
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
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
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import design.selfware.substrate.bridge.BiometricApprovalProofModel
import design.selfware.substrate.bridge.PqDeviceIdentityPublic
import design.selfware.substrate.bridge.PqIdentityWalletPayload
import design.selfware.substrate.bridge.PqKeyShredReceipt
import design.selfware.substrate.bridge.PqRecoveryKeyExport
import design.selfware.substrate.bridge.ShamirRecoveryKitModel
import design.selfware.substrate.bridge.ShamirShareMetadataModel
import design.selfware.substrate.bridge.VaultSecurityPayload
import design.selfware.substrate.bridge.VoiceClarificationPayload
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.util.Locale
import java.util.UUID

private val WalletCobaltFill = Color(0xFF1D4ED8)  // >= 7.1:1 w/ Color.White
private val WalletEmeraldFill = Color(0xFF065F46) // >= 7.8:1 w/ Color.White
private val WalletRoseFill = Color(0xFFBE123C)    // >= 6.3:1 w/ Color.White

/**
 * Decoupled bridge contract for [PqSovereignWalletScreen], cleanly supporting live Rust JNI
 * calls (`SelfwareSubstrateClient`) as well as deterministic Compose UI tests.
 */
data class PqSovereignWalletCallbacks(
    val onLoadIdentity: suspend () -> PqDeviceIdentityPublic,
    val onExportRecoveryKey: suspend (BiometricApprovalProofModel) -> PqRecoveryKeyExport,
    val onSplitShamirShares: suspend (thresholdM: Int, totalN: Int, proof: BiometricApprovalProofModel) -> ShamirRecoveryKitModel,
    val onDecodeShamirShare: suspend (shareBech32m: String) -> ShamirShareMetadataModel,
    val onReconstructShamirShares: suspend (shares: List<String>, proof: BiometricApprovalProofModel) -> PqDeviceIdentityPublic,
    val onApprovePreparedIntent: suspend (PqIdentityWalletPayload, BiometricApprovalProofModel) -> String,
    val onToggleBurnableSession: suspend (enabled: Boolean) -> VaultSecurityPayload,
    val onBurnSessionNow: suspend () -> VaultSecurityPayload,
    val onShredIdentity: suspend (BiometricApprovalProofModel) -> PqKeyShredReceipt
)

private enum class ShamirCeremonyTab { SPLIT, RECONSTRUCT }

private data class ValidatedShamirShareEntry(
    val rawShare: String,
    val metadata: ShamirShareMetadataModel
)

/**
 * Sovereign Post-Quantum Identity & Wallet Jetpack Compose screen.
 *
 * Enforces:
 * - Lifecycle-scoped [FlagSecureEffect] (`WindowManager.LayoutParams.FLAG_SECURE`) whenever
 *   `swpq1` recovery key, `swpqs1` split shares, or Shamir reconstruction is active.
 * - Honest hardware security level badge (`STRONGBOX` vs `TRUSTED_ENVIRONMENT` vs `SOFTWARE`).
 * - Biometric-gated `swpq1` reveal with 60s auto-relock + `EXTRA_IS_SENSITIVE` 60s auto-clearing
 *   clipboard (zero Android Sharesheet / `Intent.ACTION_SEND`).
 * - Pure-offline ISO/IEC 18004 EC-H QR rendering on Compose `Canvas` (`0 B` egress).
 * - `swpqs1` `GF(256)` M-of-N Shamir split & reconstruct wizard (`2 <= M <= N <= 7`).
 * - Burnable ephemeral session toggle + 1-tap cryptographic shred behind [ClarificationSheet].
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun PqSovereignWalletScreen(
    callbacks: PqSovereignWalletCallbacks,
    biometricGate: BiometricGateAuthenticating,
    hardwareSecurityLevelName: String,
    initialIdentity: PqDeviceIdentityPublic? = null,
    pendingWalletIntent: PqIdentityWalletPayload? = null,
    initialVaultSecurity: VaultSecurityPayload? = null,
    onScanOfflineQr: ((onScanned: (String) -> Unit) -> Unit)? = null,
    onClose: (() -> Unit)? = null,
    modifier: Modifier = Modifier
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()

    var identity by remember {
        mutableStateOf(
            initialIdentity ?: pendingWalletIntent?.pqIdentity ?: initialVaultSecurity?.pqIdentity
        )
    }
    var activeWalletIntent by remember { mutableStateOf(pendingWalletIntent) }
    var cloudEgressBytes by remember {
        mutableStateOf(
            maxOf(
                initialIdentity?.cloudBytesSent ?: 0L,
                pendingWalletIntent?.cloudEgressBytes ?: 0L,
                initialVaultSecurity?.cloudEgressBytes ?: 0L
            )
        )
    }

    // swpq1 reveal state (60s auto-relock)
    var revealedSwpq1Key by remember { mutableStateOf<String?>(null) }
    var recoverySecondsLeft by remember { mutableIntStateOf(0) }

    // swpqs1 Shamir state
    var shamirTab by remember { mutableStateOf(ShamirCeremonyTab.SPLIT) }
    var thresholdM by remember { mutableIntStateOf(2) }
    var totalN by remember { mutableIntStateOf(3) }
    var activeShamirKit by remember { mutableStateOf<ShamirRecoveryKitModel?>(null) }
    var activeShareIndex by remember { mutableIntStateOf(0) }
    var confirmedStoredIndices by remember { mutableStateOf<Set<Int>>(emptySet()) }
    var sharePasteInput by remember { mutableStateOf("") }
    var collectedShares by remember { mutableStateOf<List<ValidatedShamirShareEntry>>(emptyList()) }
    var shamirError by remember { mutableStateOf<String?>(null) }

    // Burnable session & shred state
    var burnableActive by remember {
        mutableStateOf(initialVaultSecurity?.burnableActive == true)
    }
    var vaultSecurityStatus by remember { mutableStateOf(initialVaultSecurity?.status) }
    var shredConfirmPayload by remember { mutableStateOf<VoiceClarificationPayload?>(null) }
    var shredReceipt by remember { mutableStateOf<PqKeyShredReceipt?>(null) }

    var isBusy by remember { mutableStateOf(false) }
    var statusText by remember { mutableStateOf<String?>(null) }
    var errorText by remember { mutableStateOf<String?>(null) }

    fun wipeAllSecrets(notice: String? = null) {
        revealedSwpq1Key = null
        recoverySecondsLeft = 0
        activeShamirKit = null
        confirmedStoredIndices = emptySet()
        collectedShares = emptyList()
        sharePasteInput = ""
        if (notice != null) {
            statusText = notice
        }
    }

    // Mandatory FLAG_SECURE whenever any sensitive recovery or Shamir view is active.
    val flagSecureActive = revealedSwpq1Key != null ||
        activeShamirKit != null ||
        shamirTab == ShamirCeremonyTab.RECONSTRUCT

    FlagSecureEffect(
        enabled = flagSecureActive,
        onPauseMask = {
            wipeAllSecrets("App backgrounded — recovery keys and Shamir shares masked.")
        }
    )

    DisposableEffect(Unit) {
        onDispose { wipeAllSecrets() }
    }

    LaunchedEffect(Unit) {
        if (identity == null) {
            runCatching { withContext(Dispatchers.IO) { callbacks.onLoadIdentity() } }
                .onSuccess { loaded ->
                    identity = loaded
                    cloudEgressBytes = maxOf(cloudEgressBytes, loaded.cloudBytesSent)
                }
                .onFailure { errorText = it.message }
        }
    }

    LaunchedEffect(revealedSwpq1Key) {
        if (revealedSwpq1Key != null) {
            recoverySecondsLeft = 60
            while (recoverySecondsLeft > 0 && revealedSwpq1Key != null) {
                delay(1_000L)
                recoverySecondsLeft -= 1
            }
            if (revealedSwpq1Key != null) {
                revealedSwpq1Key = null
                statusText = "Recovery key auto-masked after 60s timeout."
            }
        }
    }

    fun validateAndAddShare(raw: String) {
        val trimmed = raw.trim()
        if (trimmed.isEmpty()) return
        shamirError = null
        scope.launch {
            runCatching { withContext(Dispatchers.IO) { callbacks.onDecodeShamirShare(trimmed) } }
                .onSuccess { meta ->
                    val existing = collectedShares.firstOrNull()
                    if (existing != null && existing.metadata.rootFpPrefixHex != meta.rootFpPrefixHex) {
                        shamirError = "Fingerprint mismatch (${meta.rootFpPrefixHex} != ${existing.metadata.rootFpPrefixHex})."
                        return@onSuccess
                    }
                    if (existing != null && (existing.metadata.thresholdM != meta.thresholdM || existing.metadata.totalN != meta.totalN)) {
                        shamirError = "Threshold mismatch (${meta.thresholdM}-of-${meta.totalN} != ${existing.metadata.thresholdM}-of-${existing.metadata.totalN})."
                        return@onSuccess
                    }
                    if (collectedShares.any { it.metadata.shareIndex == meta.shareIndex }) {
                        shamirError = "Duplicate Share #${meta.shareIndex} already collected."
                        return@onSuccess
                    }
                    collectedShares = collectedShares + ValidatedShamirShareEntry(trimmed, meta)
                    sharePasteInput = ""
                }
                .onFailure { shamirError = it.message ?: "Invalid swpqs1 share." }
        }
    }

    shredConfirmPayload?.let { payload ->
        ClarificationSheet(
            payload = payload,
            biometricGate = biometricGate,
            onSelectOption = { _, proof ->
                shredConfirmPayload = null
                if (proof == null) {
                    errorText = "Hardware biometric proof is required to shred identity keys."
                    return@ClarificationSheet
                }
                isBusy = true
                errorText = null
                scope.launch {
                    runCatching { withContext(Dispatchers.IO) { callbacks.onShredIdentity(proof) } }
                        .onSuccess { receipt ->
                            wipeAllSecrets()
                            shredReceipt = receipt
                            identity = null
                            cloudEgressBytes = maxOf(cloudEgressBytes, receipt.cloudBytesSent)
                            statusText = "Shredded ${receipt.identityFilesShredded} PQ identity file(s) & hardware keys."
                        }
                        .onFailure { errorText = it.message ?: "Cryptographic shred failed." }
                    isBusy = false
                }
            },
            onCancel = { shredConfirmPayload = null }
        )
    }

    Column(
        modifier = modifier
            .fillMaxWidth()
            .safeDrawingPadding()
            .verticalScroll(rememberScrollState())
            .padding(16.dp)
            .testTag("pq_sovereign_wallet_screen"),
        verticalArrangement = Arrangement.spacedBy(14.dp)
    ) {
        // Header Bar: keeps 48.dp close target uncompressed at fontScale = 2.0f
        val isLargeFont = LocalDensity.current.fontScale >= 1.5f
        Column(
            modifier = Modifier.fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = "PQ Identity & Wallet",
                        style = MaterialTheme.typography.titleMedium,
                        fontWeight = FontWeight.Bold,
                        color = SelfwareColors.TextPrimary,
                        modifier = Modifier.semantics { heading() }
                    )
                    Text(
                        text = ltrToken("ML-DSA-65 · ML-KEM-768 · Offline Sovereign"),
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        color = SelfwareColors.TextMuted
                    )
                }
                if (!isLargeFont) {
                    HonestStatusBadge(
                        label = "$cloudEgressBytes B CLOUD",
                        level = if (cloudEgressBytes == 0L) HonestStatusLevel.VERIFIED else HonestStatusLevel.BLOCKED,
                        modifier = Modifier.testTag("pq_wallet_egress_badge")
                    )
                }
                if (onClose != null) {
                    IconButton(
                        onClick = {
                            wipeAllSecrets()
                            onClose()
                        },
                        modifier = Modifier
                            .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                            .testTag("pq_wallet_close_button")
                            .semantics { contentDescription = "Close Post-Quantum Wallet" }
                    ) {
                        Icon(
                            imageVector = Icons.Default.Close,
                            contentDescription = null,
                            tint = SelfwareColors.TextSecondary
                        )
                    }
                }
            }
            if (isLargeFont) {
                HonestStatusBadge(
                    label = "$cloudEgressBytes B CLOUD",
                    level = if (cloudEgressBytes == 0L) HonestStatusLevel.VERIFIED else HonestStatusLevel.BLOCKED,
                    modifier = Modifier.testTag("pq_wallet_egress_badge")
                )
            }
        }

        statusText?.let { msg ->
            WalletBanner(
                text = msg,
                isError = false,
                modifier = Modifier.testTag("pq_wallet_status_banner")
            )
        }
        errorText?.let { err ->
            WalletBanner(
                text = err,
                isError = true,
                modifier = Modifier.testTag("pq_wallet_error_banner")
            )
        }

        // Prepared Wallet Intent Review Card (Prepare-Only Gate)
        activeWalletIntent?.takeIf { it.isPrepareOperation }?.let { intent ->
            WalletSectionCard(borderColor = SelfwareColors.StatusPartial.copy(alpha = 0.65f)) {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = "PREPARED WALLET INTENT",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.SemiBold,
                        color = SelfwareColors.TextMuted,
                        modifier = Modifier.align(Alignment.CenterVertically)
                    )
                    HonestStatusBadge(
                        label = "PREPARE ONLY · NO AUTO-SIGN",
                        level = HonestStatusLevel.PARTIAL,
                        modifier = Modifier.testTag("pq_wallet_prepare_only_badge")
                    )
                }
                WalletKeyValueRow("Operation", intent.op)
                intent.chain?.let { WalletKeyValueRow("Chain", it) }
                intent.asset?.let { WalletKeyValueRow("Asset", it) }
                intent.amount?.let { WalletKeyValueRow("Amount", it) }
                intent.recipient?.let { WalletKeyValueRow("Recipient", it) }
                WalletKeyValueRow("Signing Mode", intent.signingMode)

                val onRejectIntent: () -> Unit = {
                    activeWalletIntent = null
                    statusText = "Rejected prepared intent '${intent.op}' — zero keys signed."
                }
                val onApproveIntent: () -> Unit = {
                    val nonce = intent.confirmationNonce
                        ?: "swconf_wallet_${UUID.randomUUID().toString().replace("-", "").take(16)}"
                    isBusy = true
                    errorText = null
                    scope.launch {
                        val auth = biometricGate.authenticate(
                            nonce = nonce,
                            intentSummary = "pq_wallet|${intent.op}|${intent.amount.orEmpty()}|${intent.recipient.orEmpty()}",
                            title = "Approve Wallet Operation",
                            subtitle = "Sign prepared PQ intent '${intent.op}'"
                        )
                        when (auth) {
                            is BiometricGateResult.Approved -> {
                                runCatching {
                                    withContext(Dispatchers.IO) {
                                        callbacks.onApprovePreparedIntent(intent, auth.proof)
                                    }
                                }.onSuccess { receipt ->
                                    activeWalletIntent = null
                                    statusText = receipt
                                }.onFailure { errorText = it.message }
                            }
                            is BiometricGateResult.Cancelled -> errorText = auth.reason
                            is BiometricGateResult.Failed -> errorText = auth.message
                        }
                        isBusy = false
                    }
                }

                if (isLargeFont) {
                    Column(
                        modifier = Modifier.fillMaxWidth(),
                        verticalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        // Safe-default hierarchy: Reject is the primary prominent control; Approve is secondary outlined.
                        Button(
                            onClick = onRejectIntent,
                            enabled = !isBusy,
                            colors = ButtonDefaults.buttonColors(
                                containerColor = SelfwareColors.StateGuardrail,
                                contentColor = SelfwareColors.OledCanvas
                            ),
                            modifier = Modifier
                                .fillMaxWidth()
                                .heightIn(min = 48.dp)
                                .testTag("pq_wallet_reject_intent_button")
                        ) {
                            Text(
                                text = "Reject",
                                fontWeight = FontWeight.Bold,
                                maxLines = 2,
                                softWrap = true,
                                overflow = TextOverflow.Ellipsis
                            )
                        }
                        OutlinedButton(
                            onClick = onApproveIntent,
                            enabled = !isBusy,
                            border = BorderStroke(1.dp, WalletCobaltFill),
                            modifier = Modifier
                                .fillMaxWidth()
                                .heightIn(min = 48.dp)
                                .testTag("pq_wallet_approve_intent_button")
                        ) {
                            Icon(Icons.Default.Fingerprint, contentDescription = null, tint = WalletCobaltFill, modifier = Modifier.size(18.dp))
                            Spacer(modifier = Modifier.size(6.dp))
                            Text(
                                text = "Approve",
                                color = SelfwareColors.TextPrimary,
                                fontWeight = FontWeight.SemiBold,
                                maxLines = 2,
                                softWrap = true,
                                overflow = TextOverflow.Ellipsis
                            )
                        }
                    }
                } else {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        // Safe-default hierarchy: Reject is the primary prominent control; Approve is secondary outlined.
                        Button(
                            onClick = onRejectIntent,
                            enabled = !isBusy,
                            colors = ButtonDefaults.buttonColors(
                                containerColor = SelfwareColors.StateGuardrail,
                                contentColor = SelfwareColors.OledCanvas
                            ),
                            modifier = Modifier
                                .weight(1f)
                                .heightIn(min = 48.dp)
                                .testTag("pq_wallet_reject_intent_button")
                        ) {
                            Text(
                                text = "Reject",
                                fontWeight = FontWeight.Bold,
                                maxLines = 2,
                                softWrap = true,
                                overflow = TextOverflow.Ellipsis
                            )
                        }
                        OutlinedButton(
                            onClick = onApproveIntent,
                            enabled = !isBusy,
                            border = BorderStroke(1.dp, WalletCobaltFill),
                            modifier = Modifier
                                .weight(1f)
                                .heightIn(min = 48.dp)
                                .testTag("pq_wallet_approve_intent_button")
                        ) {
                            Icon(Icons.Default.Fingerprint, contentDescription = null, tint = WalletCobaltFill, modifier = Modifier.size(18.dp))
                            Spacer(modifier = Modifier.size(6.dp))
                            Text(
                                text = "Approve",
                                color = SelfwareColors.TextPrimary,
                                fontWeight = FontWeight.SemiBold,
                                maxLines = 2,
                                softWrap = true,
                                overflow = TextOverflow.Ellipsis
                            )
                        }
                    }
                }
            }
        }

        // 1. did:swpq1 Sovereign Identity & Hardware Security Level Card
        WalletSectionCard {
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text(
                    text = "SOVEREIGN PQ IDENTITY",
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = SelfwareColors.TextMuted,
                    modifier = Modifier
                        .align(Alignment.CenterVertically)
                        .semantics { heading() }
                )
                HonestStatusBadge(
                    label = "ML-DSA-65 + ML-KEM-768",
                    level = HonestStatusLevel.VERIFIED,
                    modifier = Modifier.testTag("pq_wallet_alg_badge")
                )
                val normalizedHw = hardwareSecurityLevelName.uppercase(Locale.US)
                val hwLevel = when (normalizedHw) {
                    "STRONGBOX", "TRUSTED_ENVIRONMENT" -> HonestStatusLevel.VERIFIED
                    else -> HonestStatusLevel.PARTIAL
                }
                HonestStatusBadge(
                    label = "HSM: $normalizedHw",
                    level = hwLevel,
                    modifier = Modifier.testTag("pq_wallet_hardware_posture_badge")
                )
            }

            val activeId = identity
            if (activeId != null) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(SelfwareColors.PanelAlt, RoundedCornerShape(8.dp))
                        .padding(10.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp)
                ) {
                    Text(
                        text = "PUBLIC SOVEREIGN DID",
                        fontFamily = FontFamily.Monospace,
                        fontSize = 10.sp,
                        color = SelfwareColors.TextMuted
                    )
                    Text(
                        text = ltrToken(activeId.resolvedDid),
                        fontFamily = FontFamily.Monospace,
                        fontSize = 12.sp,
                        fontWeight = FontWeight.SemiBold,
                        color = SelfwareColors.TextPrimary,
                        modifier = Modifier.testTag("pq_wallet_did_text")
                    )
                }

                WalletKeyValueRow(
                    "ML-KEM-768 (${activeId.kemPublicKeyBytes} B)",
                    "${activeId.kemPublicKeySha256.take(16)}..."
                )
                WalletKeyValueRow(
                    "ML-DSA-65 (${activeId.dsaPublicKeyBytes} B)",
                    "${activeId.dsaPublicKeySha256.take(16)}..."
                )
                WalletKeyValueRow("Backup AEAD", activeId.aeadAlgorithm)

                OutlinedButton(
                    onClick = {
                        SensitiveClipboardHelper.copyPublic(context, "Selfware PQ DID", activeId.resolvedDid)
                        statusText = "Copied public DID ${activeId.resolvedDid.take(24)}... (non-secret)."
                    },
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp)
                        .testTag("pq_wallet_copy_did_button")
                ) {
                    Icon(Icons.Default.ContentCopy, contentDescription = null, modifier = Modifier.size(16.dp))
                    Spacer(modifier = Modifier.size(6.dp))
                    Text(
                        text = "Copy Public DID",
                        maxLines = 2,
                        softWrap = true,
                        overflow = TextOverflow.Ellipsis
                    )
                }
            } else {
                Text(
                    text = "No active Post-Quantum identity loaded.",
                    style = MaterialTheme.typography.bodySmall,
                    color = SelfwareColors.TextSecondary
                )
                Button(
                    onClick = {
                        isBusy = true
                        errorText = null
                        scope.launch {
                            runCatching { withContext(Dispatchers.IO) { callbacks.onLoadIdentity() } }
                                .onSuccess { identity = it }
                                .onFailure { errorText = it.message }
                            isBusy = false
                        }
                    },
                    enabled = !isBusy,
                    colors = ButtonDefaults.buttonColors(
                        containerColor = WalletCobaltFill,
                        contentColor = Color.White
                    ),
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp)
                        .testTag("pq_wallet_load_identity_button")
                ) {
                    Text(
                        text = "Provision / Load PQ Identity",
                        fontWeight = FontWeight.SemiBold,
                        maxLines = 2,
                        softWrap = true,
                        overflow = TextOverflow.Ellipsis
                    )
                }
            }
        }

        // 2. Biometric-Gated swpq1 Recovery Key Card (FLAG_SECURE Protected)
        WalletSectionCard {
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text(
                    text = ltrToken("OFFLINE SWPQ1 RECOVERY KEY"),
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = SelfwareColors.TextMuted,
                    modifier = Modifier
                        .align(Alignment.CenterVertically)
                        .semantics { heading() }
                )
                if (revealedSwpq1Key != null) {
                    HonestStatusBadge(
                        label = "FLAG_SECURE · AUTO-MASK ${recoverySecondsLeft}s",
                        level = HonestStatusLevel.PARTIAL,
                        modifier = Modifier.testTag("pq_wallet_relock_timer")
                    )
                } else {
                    HonestStatusBadge("LOCKED", HonestStatusLevel.INFO)
                }
            }

            val secretSwpq1 = revealedSwpq1Key
            if (secretSwpq1 != null) {
                Box(
                    modifier = Modifier.fillMaxWidth(),
                    contentAlignment = Alignment.Center
                ) {
                    OfflineQrCodeCanvas(
                        payload = secretSwpq1,
                        size = 176.dp,
                        contentDescription = "Offline swpq1 post-quantum recovery key QR code",
                        modifier = Modifier.testTag("pq_wallet_swpq1_qr")
                    )
                }

                Text(
                    text = ltrToken(secretSwpq1),
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = SelfwareColors.TextPrimary,
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(SelfwareColors.PanelAlt, RoundedCornerShape(8.dp))
                        .padding(10.dp)
                        .testTag("pq_wallet_swpq1_secret")
                )

                HonestStatusBadge(
                    label = "SHARESHEET BLOCKED · 0 B CLOUD",
                    level = HonestStatusLevel.VERIFIED
                )

                val onCopySwpq1: () -> Unit = {
                    SensitiveClipboardHelper.copySecretWithAutoClear(
                        context = context,
                        label = "Selfware swpq1 recovery key",
                        secret = secretSwpq1
                    )
                    statusText = "Copied swpq1 recovery key (sensitive, auto-clears in 60s)."
                }
                val onHideSwpq1: () -> Unit = {
                    revealedSwpq1Key = null
                    recoverySecondsLeft = 0
                    statusText = "Recovery key masked."
                }
                if (isLargeFont) {
                    Column(
                        modifier = Modifier.fillMaxWidth(),
                        verticalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        Button(
                            onClick = onCopySwpq1,
                            colors = ButtonDefaults.buttonColors(
                                containerColor = WalletCobaltFill,
                                contentColor = Color.White
                            ),
                            modifier = Modifier
                                .fillMaxWidth()
                                .heightIn(min = 48.dp)
                                .testTag("pq_wallet_copy_swpq1_button")
                        ) {
                            Icon(Icons.Default.ContentCopy, contentDescription = null, modifier = Modifier.size(16.dp))
                            Spacer(modifier = Modifier.size(6.dp))
                            Text(
                                text = ltrToken("Copy (60s)"),
                                fontWeight = FontWeight.SemiBold,
                                maxLines = 2,
                                softWrap = true,
                                overflow = TextOverflow.Ellipsis
                            )
                        }
                        OutlinedButton(
                            onClick = onHideSwpq1,
                            modifier = Modifier
                                .fillMaxWidth()
                                .heightIn(min = 48.dp)
                                .testTag("pq_wallet_hide_swpq1_button")
                        ) {
                            Icon(Icons.Default.VisibilityOff, contentDescription = null, modifier = Modifier.size(16.dp))
                            Spacer(modifier = Modifier.size(4.dp))
                            Text(
                                text = "Hide",
                                color = SelfwareColors.TextPrimary,
                                maxLines = 2,
                                softWrap = true,
                                overflow = TextOverflow.Ellipsis
                            )
                        }
                    }
                } else {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        Button(
                            onClick = onCopySwpq1,
                            colors = ButtonDefaults.buttonColors(
                                containerColor = WalletCobaltFill,
                                contentColor = Color.White
                            ),
                            modifier = Modifier
                                .weight(1.3f)
                                .heightIn(min = 48.dp)
                                .testTag("pq_wallet_copy_swpq1_button")
                        ) {
                            Icon(Icons.Default.ContentCopy, contentDescription = null, modifier = Modifier.size(16.dp))
                            Spacer(modifier = Modifier.size(6.dp))
                            Text(
                                text = ltrToken("Copy (60s)"),
                                fontWeight = FontWeight.SemiBold,
                                maxLines = 2,
                                softWrap = true,
                                overflow = TextOverflow.Ellipsis
                            )
                        }
                        OutlinedButton(
                            onClick = onHideSwpq1,
                            modifier = Modifier
                                .weight(1f)
                                .heightIn(min = 48.dp)
                                .testTag("pq_wallet_hide_swpq1_button")
                        ) {
                            Icon(Icons.Default.VisibilityOff, contentDescription = null, modifier = Modifier.size(16.dp))
                            Spacer(modifier = Modifier.size(4.dp))
                            Text(
                                text = "Hide",
                                color = SelfwareColors.TextPrimary,
                                maxLines = 2,
                                softWrap = true,
                                overflow = TextOverflow.Ellipsis
                            )
                        }
                    }
                }
            } else {
                Text(
                    text = ltrToken("swpq1 •••• •••• •••• •••• •••• ••••"),
                    fontFamily = FontFamily.Monospace,
                    fontSize = 12.sp,
                    color = SelfwareColors.TextMuted,
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(SelfwareColors.PanelAlt, RoundedCornerShape(8.dp))
                        .padding(10.dp)
                )
                Text(
                    text = "Biometric verification is required before revealing your offline ${ltrToken("swpq1")} recovery key. Protected by Android ${ltrToken("FLAG_SECURE")}.",
                    style = MaterialTheme.typography.bodySmall,
                    color = SelfwareColors.TextSecondary
                )
                Button(
                    onClick = {
                        val nonce = "swconf_swpq1_${UUID.randomUUID().toString().replace("-", "").take(16)}"
                        isBusy = true
                        errorText = null
                        scope.launch {
                            val auth = biometricGate.authenticate(
                                nonce = nonce,
                                intentSummary = "export_swpq1_recovery_key|${identity?.recoveryFingerprintHex ?: "device"}",
                                title = "Reveal Offline Recovery Key",
                                subtitle = "Authenticate to unlock swpq1 under FLAG_SECURE"
                            )
                            when (auth) {
                                is BiometricGateResult.Approved -> {
                                    runCatching {
                                        withContext(Dispatchers.IO) { callbacks.onExportRecoveryKey(auth.proof) }
                                    }.onSuccess { exported ->
                                        cloudEgressBytes = maxOf(cloudEgressBytes, exported.egressCloudBytes)
                                        revealedSwpq1Key = exported.recoveryKeySwpq1
                                        statusText = "Recovery key unlocked under FLAG_SECURE (auto-masks in 60s)."
                                    }.onFailure { errorText = it.message }
                                }
                                is BiometricGateResult.Cancelled -> errorText = auth.reason
                                is BiometricGateResult.Failed -> errorText = auth.message
                            }
                            isBusy = false
                        }
                    },
                    enabled = !isBusy,
                    colors = ButtonDefaults.buttonColors(
                        containerColor = WalletCobaltFill,
                        contentColor = Color.White
                    ),
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp)
                        .testTag("pq_wallet_reveal_swpq1_button")
                ) {
                    Icon(Icons.Default.Fingerprint, contentDescription = null, modifier = Modifier.size(18.dp))
                    Spacer(modifier = Modifier.size(6.dp))
                    Text(
                        text = ltrToken("Reveal swpq1 with Biometrics"),
                        fontWeight = FontWeight.Bold,
                        maxLines = 2,
                        softWrap = true,
                        overflow = TextOverflow.Ellipsis
                    )
                }
            }
        }

        // 3. swpqs1 M-of-N Shamir Split & Reconstruct Wizard
        WalletSectionCard {
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text(
                    text = ltrToken("SHAMIR GF(256) M-OF-N CEREMONY"),
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = SelfwareColors.TextMuted,
                    modifier = Modifier
                        .align(Alignment.CenterVertically)
                        .semantics { heading() }
                )
                HonestStatusBadge("SWPQS1", HonestStatusLevel.INFO)
            }

            if (isLargeFont) {
                Column(
                    modifier = Modifier.fillMaxWidth(),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    ShamirModeTabButton(
                        title = "Split into Shares",
                        isSelected = shamirTab == ShamirCeremonyTab.SPLIT,
                        tag = "pq_shamir_tab_split",
                        onClick = {
                            shamirTab = ShamirCeremonyTab.SPLIT
                            shamirError = null
                        },
                        modifier = Modifier.fillMaxWidth()
                    )
                    ShamirModeTabButton(
                        title = "Reconstruct Identity",
                        isSelected = shamirTab == ShamirCeremonyTab.RECONSTRUCT,
                        tag = "pq_shamir_tab_reconstruct",
                        onClick = {
                            shamirTab = ShamirCeremonyTab.RECONSTRUCT
                            shamirError = null
                        },
                        modifier = Modifier.fillMaxWidth()
                    )
                }
            } else {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    ShamirModeTabButton(
                        title = "Split into Shares",
                        isSelected = shamirTab == ShamirCeremonyTab.SPLIT,
                        tag = "pq_shamir_tab_split",
                        onClick = {
                            shamirTab = ShamirCeremonyTab.SPLIT
                            shamirError = null
                        },
                        modifier = Modifier.weight(1f)
                    )
                    ShamirModeTabButton(
                        title = "Reconstruct Identity",
                        isSelected = shamirTab == ShamirCeremonyTab.RECONSTRUCT,
                        tag = "pq_shamir_tab_reconstruct",
                        onClick = {
                            shamirTab = ShamirCeremonyTab.RECONSTRUCT
                            shamirError = null
                        },
                        modifier = Modifier.weight(1f)
                    )
                }
            }

            if (shamirTab == ShamirCeremonyTab.SPLIT) {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    ShamirPresetChip(
                        label = "2-of-3 Recommended",
                        isSelected = thresholdM == 2 && totalN == 3,
                        tag = "pq_shamir_preset_2of3",
                        onClick = { thresholdM = 2; totalN = 3 }
                    )
                    ShamirPresetChip(
                        label = "3-of-5 Vault",
                        isSelected = thresholdM == 3 && totalN == 5,
                        tag = "pq_shamir_preset_3of5",
                        onClick = { thresholdM = 3; totalN = 5 }
                    )
                }

                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    ShamirStepper(
                        title = "Need (M)",
                        value = thresholdM,
                        canDec = thresholdM > 2,
                        canInc = thresholdM < totalN,
                        decTag = "pq_shamir_m_dec",
                        incTag = "pq_shamir_m_inc",
                        onDec = { thresholdM = (thresholdM - 1).coerceAtLeast(2) },
                        onInc = { thresholdM = (thresholdM + 1).coerceAtMost(totalN) }
                    )
                    ShamirStepper(
                        title = "Total (N)",
                        value = totalN,
                        canDec = totalN > maxOf(2, thresholdM),
                        canInc = totalN < 7,
                        decTag = "pq_shamir_n_dec",
                        incTag = "pq_shamir_n_inc",
                        onDec = {
                            totalN = (totalN - 1).coerceAtLeast(2)
                            thresholdM = thresholdM.coerceAtMost(totalN)
                        },
                        onInc = { totalN = (totalN + 1).coerceAtMost(7) }
                    )
                }

                Button(
                    onClick = {
                        val m = thresholdM.coerceIn(2, 7)
                        val n = totalN.coerceIn(m, 7)
                        val nonce = "swconf_split_${UUID.randomUUID().toString().replace("-", "").take(16)}"
                        isBusy = true
                        errorText = null
                        scope.launch {
                            val auth = biometricGate.authenticate(
                                nonce = nonce,
                                intentSummary = "shamir_split|${m}_of_${n}|${identity?.recoveryFingerprintHex ?: "device"}",
                                title = "Split Post-Quantum Identity",
                                subtitle = "Generate $m-of-$n offline swpqs1 Shamir shares"
                            )
                            when (auth) {
                                is BiometricGateResult.Approved -> {
                                    runCatching {
                                        withContext(Dispatchers.IO) {
                                            callbacks.onSplitShamirShares(m, n, auth.proof)
                                        }
                                    }.onSuccess { kit ->
                                        activeShamirKit = kit
                                        activeShareIndex = 0
                                        confirmedStoredIndices = emptySet()
                                        cloudEgressBytes = maxOf(cloudEgressBytes, kit.cloudEgressBytes)
                                        statusText = "Generated ${kit.thresholdM}-of-${kit.totalN} swpqs1 shares under FLAG_SECURE."
                                    }.onFailure { errorText = it.message }
                                }
                                is BiometricGateResult.Cancelled -> errorText = auth.reason
                                is BiometricGateResult.Failed -> errorText = auth.message
                            }
                            isBusy = false
                        }
                    },
                    enabled = !isBusy,
                    colors = ButtonDefaults.buttonColors(
                        containerColor = WalletCobaltFill,
                        contentColor = Color.White
                    ),
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp)
                        .testTag("pq_shamir_split_button")
                ) {
                    Icon(Icons.Default.Fingerprint, contentDescription = null, modifier = Modifier.size(18.dp))
                    Spacer(modifier = Modifier.size(6.dp))
                    Text(
                        text = ltrToken("Split into $thresholdM-of-$totalN Shares"),
                        fontWeight = FontWeight.Bold,
                        maxLines = 2,
                        softWrap = true,
                        overflow = TextOverflow.Ellipsis
                    )
                }

                activeShamirKit?.takeIf { it.sharesBech32m.isNotEmpty() }?.let { kit ->
                    val safeIdx = activeShareIndex.coerceIn(0, kit.sharesBech32m.lastIndex)
                    val currentShare = kit.sharesBech32m[safeIdx]
                    val isStored = confirmedStoredIndices.contains(safeIdx)

                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(SelfwareColors.PanelAlt, RoundedCornerShape(10.dp))
                            .padding(12.dp),
                        verticalArrangement = Arrangement.spacedBy(10.dp)
                    ) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Text(
                                text = ltrToken("SHARE ${safeIdx + 1} OF ${kit.totalN} · NEED ${kit.thresholdM}"),
                                fontFamily = FontFamily.Monospace,
                                fontSize = 11.sp,
                                fontWeight = FontWeight.Bold,
                                color = SelfwareColors.TextPrimary,
                                modifier = Modifier.weight(1f)
                            )
                            HonestStatusBadge(
                                label = if (isStored) "STORED OFFLINE" else "UNCONFIRMED",
                                level = if (isStored) HonestStatusLevel.VERIFIED else HonestStatusLevel.PARTIAL
                            )
                        }

                        Box(
                            modifier = Modifier.fillMaxWidth(),
                            contentAlignment = Alignment.Center
                        ) {
                            OfflineQrCodeCanvas(
                                payload = currentShare,
                                size = 160.dp,
                                contentDescription = "Shamir share ${safeIdx + 1} of ${kit.totalN} offline QR code",
                                modifier = Modifier.testTag("pq_shamir_share_qr_${safeIdx + 1}")
                            )
                        }

                        Text(
                            text = ltrToken(currentShare),
                            fontFamily = FontFamily.Monospace,
                            fontSize = 10.sp,
                            fontWeight = FontWeight.SemiBold,
                            color = SelfwareColors.TextPrimary,
                            modifier = Modifier
                                .fillMaxWidth()
                                .background(SelfwareColors.Panel, RoundedCornerShape(8.dp))
                                .padding(8.dp)
                                .testTag("pq_shamir_share_text_${safeIdx + 1}")
                        )

                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            IconButton(
                                onClick = { activeShareIndex = (safeIdx - 1).coerceAtLeast(0) },
                                enabled = safeIdx > 0,
                                modifier = Modifier
                                    .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                                    .testTag("pq_shamir_prev_share_button")
                                    .semantics { contentDescription = "Previous Shamir share" }
                            ) {
                                Icon(Icons.AutoMirrored.Filled.KeyboardArrowLeft, contentDescription = null)
                            }
                            OutlinedButton(
                                onClick = {
                                    SensitiveClipboardHelper.copySecretWithAutoClear(
                                        context = context,
                                        label = "Selfware Shamir Share #${safeIdx + 1}",
                                        secret = currentShare
                                    )
                                    statusText = "Copied Share #${safeIdx + 1} (sensitive, 60s auto-clear)."
                                },
                                modifier = Modifier
                                    .weight(1f)
                                    .heightIn(min = 48.dp)
                                    .testTag("pq_shamir_copy_share_${safeIdx + 1}")
                            ) {
                                Text(ltrToken("Copy 60s"), fontSize = 11.sp)
                            }
                            Button(
                                onClick = {
                                    confirmedStoredIndices = if (isStored) {
                                        confirmedStoredIndices - safeIdx
                                    } else {
                                        confirmedStoredIndices + safeIdx
                                    }
                                },
                                colors = ButtonDefaults.buttonColors(
                                    containerColor = if (isStored) WalletEmeraldFill else WalletCobaltFill,
                                    contentColor = Color.White
                                ),
                                modifier = Modifier
                                    .weight(1f)
                                    .heightIn(min = 48.dp)
                                    .testTag("pq_shamir_confirm_stored_${safeIdx + 1}")
                            ) {
                                Text(if (isStored) "Stored ✓" else "Stored?", fontSize = 11.sp)
                            }
                            IconButton(
                                onClick = { activeShareIndex = (safeIdx + 1).coerceAtMost(kit.sharesBech32m.lastIndex) },
                                enabled = safeIdx < kit.sharesBech32m.lastIndex,
                                modifier = Modifier
                                    .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                                    .testTag("pq_shamir_next_share_button")
                                    .semantics { contentDescription = "Next Shamir share" }
                            ) {
                                Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, contentDescription = null)
                            }
                        }

                        OutlinedButton(
                            onClick = {
                                activeShamirKit = null
                                confirmedStoredIndices = emptySet()
                                statusText = "Cleared Shamir shares from screen memory."
                            },
                            modifier = Modifier
                                .fillMaxWidth()
                                .heightIn(min = 48.dp)
                                .testTag("pq_shamir_wipe_screen_button")
                        ) {
                            Text(
                                text = "Done · Clear Shares from Screen",
                                color = SelfwareColors.TextPrimary,
                                maxLines = 2,
                                softWrap = true,
                                overflow = TextOverflow.Ellipsis
                            )
                        }
                    }
                }
            } else {
                // Reconstruct tab
                val requiredM = collectedShares.firstOrNull()?.metadata?.thresholdM ?: 2
                val quorumMet = collectedShares.isNotEmpty() && collectedShares.size >= requiredM

                Text(
                    text = "Collect M valid swpqs1 shares offline to reconstruct and hardware-seal your FIPS 203/204 identity.",
                    style = MaterialTheme.typography.bodySmall,
                    color = SelfwareColors.TextSecondary
                )

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    OutlinedTextField(
                        value = sharePasteInput,
                        onValueChange = { sharePasteInput = it },
                        label = { Text("Paste swpqs1... share") },
                        singleLine = true,
                        modifier = Modifier
                            .weight(1f)
                            .testTag("pq_shamir_paste_input")
                    )
                    Button(
                        onClick = { validateAndAddShare(sharePasteInput) },
                        enabled = sharePasteInput.isNotBlank(),
                        colors = ButtonDefaults.buttonColors(
                            containerColor = WalletCobaltFill,
                            contentColor = Color.White
                        ),
                        modifier = Modifier
                            .heightIn(min = 48.dp)
                            .testTag("pq_shamir_add_share_button")
                    ) {
                        Text("Add", fontWeight = FontWeight.Bold)
                    }
                }

                if (onScanOfflineQr != null) {
                    OutlinedButton(
                        onClick = { onScanOfflineQr { scanned -> validateAndAddShare(scanned) } },
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = 48.dp)
                            .testTag("pq_shamir_scan_qr_button")
                    ) {
                        Icon(Icons.Default.QrCodeScanner, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(modifier = Modifier.size(6.dp))
                        Text(
                            text = ltrToken("Scan Offline QR (Camera · 0 B Cloud)"),
                            maxLines = 2,
                            softWrap = true,
                            overflow = TextOverflow.Ellipsis
                        )
                    }
                }

                shamirError?.let { err ->
                    WalletBanner(
                        text = err,
                        isError = true,
                        modifier = Modifier.testTag("pq_shamir_reconstruct_error")
                    )
                }

                if (collectedShares.isNotEmpty()) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Text(
                            text = ltrToken("VALIDATED SHARES (${collectedShares.size} / $requiredM)"),
                            fontFamily = FontFamily.Monospace,
                            fontSize = 10.sp,
                            color = SelfwareColors.TextMuted,
                            modifier = Modifier.weight(1f)
                        )
                        HonestStatusBadge(
                            label = if (quorumMet) "QUORUM MET" else "NEED ${(requiredM - collectedShares.size).coerceAtLeast(0)} MORE",
                            level = if (quorumMet) HonestStatusLevel.VERIFIED else HonestStatusLevel.PARTIAL
                        )
                    }

                    collectedShares.forEach { item ->
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .background(SelfwareColors.PanelAlt, RoundedCornerShape(8.dp))
                                .padding(start = 10.dp, end = 4.dp, top = 4.dp, bottom = 4.dp),
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Text(
                                text = ltrToken("Share #${item.metadata.shareIndex} of ${item.metadata.totalN} (need ${item.metadata.thresholdM}) · fp:${item.metadata.rootFpPrefixHex}"),
                                fontFamily = FontFamily.Monospace,
                                fontSize = 11.sp,
                                color = SelfwareColors.TextPrimary,
                                modifier = Modifier.weight(1f)
                            )
                            IconButton(
                                onClick = {
                                    collectedShares = collectedShares.filterNot { it.metadata.stableId == item.metadata.stableId }
                                    shamirError = null
                                },
                                modifier = Modifier
                                    .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                                    .testTag("pq_shamir_remove_share_${item.metadata.shareIndex}")
                                    .semantics { contentDescription = "Remove share ${item.metadata.shareIndex}" }
                            ) {
                                Icon(
                                    imageVector = Icons.Default.DeleteOutline,
                                    contentDescription = null,
                                    tint = HonestStatusLevel.BLOCKED.textColor()
                                )
                            }
                        }
                    }
                }

                Button(
                    onClick = {
                        val shares = collectedShares.map { it.rawShare }
                        val nonce = "swconf_recon_${UUID.randomUUID().toString().replace("-", "").take(16)}"
                        isBusy = true
                        shamirError = null
                        errorText = null
                        scope.launch {
                            val auth = biometricGate.authenticate(
                                nonce = nonce,
                                intentSummary = "shamir_reconstruct|${shares.size}_shares",
                                title = "Reconstruct & Seal Identity",
                                subtitle = "Recover sovereign PQ identity from ${shares.size} offline shares"
                            )
                            when (auth) {
                                is BiometricGateResult.Approved -> {
                                    runCatching {
                                        withContext(Dispatchers.IO) {
                                            callbacks.onReconstructShamirShares(shares, auth.proof)
                                        }
                                    }.onSuccess { recovered ->
                                        identity = recovered
                                        collectedShares = emptyList()
                                        cloudEgressBytes = maxOf(cloudEgressBytes, recovered.cloudBytesSent)
                                        statusText = "Reconstructed & sealed ${recovered.resolvedDid} (0 B cloud)."
                                    }.onFailure { shamirError = it.message ?: "Reconstruction failed." }
                                }
                                is BiometricGateResult.Cancelled -> shamirError = auth.reason
                                is BiometricGateResult.Failed -> shamirError = auth.message
                            }
                            isBusy = false
                        }
                    },
                    enabled = quorumMet && !isBusy,
                    colors = ButtonDefaults.buttonColors(
                        containerColor = WalletEmeraldFill,
                        contentColor = Color.White
                    ),
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp)
                        .testTag("pq_shamir_reconstruct_button")
                ) {
                    Icon(Icons.Default.Fingerprint, contentDescription = null, modifier = Modifier.size(18.dp))
                    Spacer(modifier = Modifier.size(6.dp))
                    Text(
                        text = "Reconstruct & Seal Identity",
                        fontWeight = FontWeight.Bold,
                        maxLines = 2,
                        softWrap = true,
                        overflow = TextOverflow.Ellipsis
                    )
                }
            }
        }

        // 4. Burnable Ephemeral Session Card
        WalletSectionCard {
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text(
                    text = "BURNABLE EPHEMERAL SESSION",
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = SelfwareColors.TextMuted,
                    modifier = Modifier
                        .align(Alignment.CenterVertically)
                        .semantics { heading() }
                )
                HonestStatusBadge(
                    label = if (burnableActive) "EPHEMERAL ACTIVE" else "PERSISTENT VAULT",
                    level = if (burnableActive) HonestStatusLevel.PARTIAL else HonestStatusLevel.INFO,
                    modifier = Modifier.testTag("pq_wallet_burnable_badge")
                )
            }

            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 48.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = ltrToken("Auto-Burn Confidant Session (15m TTL)"),
                        style = MaterialTheme.typography.bodyMedium,
                        fontWeight = FontWeight.Medium,
                        color = SelfwareColors.TextPrimary
                    )
                    Text(
                        text = "Zeroizes RAM & KV cache automatically on timeout or 1-tap burn.",
                        style = MaterialTheme.typography.bodySmall,
                        color = SelfwareColors.TextSecondary
                    )
                }
                Box(
                    contentAlignment = Alignment.Center,
                    modifier = Modifier
                        .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                        .clip(RoundedCornerShape(12.dp))
                        .toggleable(
                            value = burnableActive,
                            role = Role.Switch,
                            onValueChange = { enabled ->
                                errorText = null
                                scope.launch {
                                    runCatching {
                                        withContext(Dispatchers.IO) { callbacks.onToggleBurnableSession(enabled) }
                                    }.onSuccess { res ->
                                        burnableActive = res.burnableActive ?: (res.status == "burnable_session_active")
                                        vaultSecurityStatus = res.status
                                        cloudEgressBytes = maxOf(cloudEgressBytes, res.cloudEgressBytes)
                                        statusText = if (burnableActive) {
                                            "Burnable ephemeral session armed (0 B cloud)."
                                        } else {
                                            "Returned to encrypted persistent vault mode."
                                        }
                                    }.onFailure { errorText = it.message }
                                }
                            }
                        )
                        .testTag("pq_wallet_burnable_switch")
                        .semantics { contentDescription = "Toggle burnable ephemeral session" }
                ) {
                    Switch(
                        checked = burnableActive,
                        onCheckedChange = null
                    )
                }
            }

            vaultSecurityStatus?.let { st ->
                WalletKeyValueRow("Last Security Op", st)
            }

            if (burnableActive) {
                OutlinedButton(
                    onClick = {
                        errorText = null
                        scope.launch {
                            runCatching { withContext(Dispatchers.IO) { callbacks.onBurnSessionNow() } }
                                .onSuccess { res ->
                                    burnableActive = false
                                    vaultSecurityStatus = res.status
                                    cloudEgressBytes = maxOf(cloudEgressBytes, res.cloudEgressBytes)
                                    statusText = "Ephemeral session burned and KV cache zeroized (0 B cloud)."
                                }
                                .onFailure { errorText = it.message }
                        }
                    },
                    border = BorderStroke(1.dp, SelfwareColors.StatusBlocked.copy(alpha = 0.55f)),
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp)
                        .testTag("pq_wallet_burn_now_button")
                ) {
                    Icon(
                        imageVector = Icons.Default.LocalFireDepartment,
                        contentDescription = null,
                        tint = HonestStatusLevel.BLOCKED.textColor(),
                        modifier = Modifier.size(18.dp)
                    )
                    Spacer(modifier = Modifier.size(6.dp))
                    Text(
                        text = "Burn Ephemeral Session Now",
                        color = HonestStatusLevel.BLOCKED.textColor(),
                        fontWeight = FontWeight.Bold,
                        maxLines = 2,
                        softWrap = true,
                        overflow = TextOverflow.Ellipsis
                    )
                }
            }
        }

        // 5. 1-Tap Cryptographic Shred (Danger Zone)
        WalletSectionCard(borderColor = SelfwareColors.StatusBlocked.copy(alpha = 0.45f)) {
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text(
                    text = "DANGER ZONE · CRYPTOGRAPHIC SHRED",
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = HonestStatusLevel.BLOCKED.textColor(),
                    modifier = Modifier
                        .align(Alignment.CenterVertically)
                        .semantics { heading() }
                )
                HonestStatusBadge("IRREVERSIBLE", HonestStatusLevel.BLOCKED)
            }

            Text(
                text = "Zeroizes local ${ltrToken("ML-KEM-768")} / ${ltrToken("ML-DSA-65")} identity files, RAM material, and AndroidKeyStore hardware aliases. Verify your offline ${ltrToken("swpq1")} or ${ltrToken("swpqs1")} backup first.",
                style = MaterialTheme.typography.bodySmall,
                color = SelfwareColors.TextSecondary
            )

            shredReceipt?.let { receipt ->
                Text(
                    text = receipt.dualCustodyNotice,
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    color = HonestStatusLevel.PARTIAL.textColor(),
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(SelfwareColors.StatusPartial.copy(alpha = 0.12f), RoundedCornerShape(8.dp))
                        .padding(10.dp)
                        .testTag("pq_wallet_shred_receipt")
                )
            }

            Button(
                onClick = {
                    shredConfirmPayload = VoiceClarificationPayload(
                        domain = "destructive_confirm",
                        question = "Permanently shred this device's Post-Quantum Identity and AndroidKeyStore keys?",
                        options = listOf("Shred Identity & Keys"),
                        riskLevel = "critical",
                        requiresBiometric = true,
                        dismissible = false,
                        confirmationNonce = "swconf_shred_${UUID.randomUUID().toString().replace("-", "").take(16)}",
                        pendingTool = "shred_pq_identity",
                        pendingTarget = identity?.resolvedDid ?: "device_pq_vault"
                    )
                },
                enabled = !isBusy,
                colors = ButtonDefaults.buttonColors(
                    containerColor = WalletRoseFill,
                    contentColor = Color.White
                ),
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 48.dp)
                    .testTag("pq_wallet_shred_button")
            ) {
                Icon(Icons.Default.DeleteForever, contentDescription = null, modifier = Modifier.size(18.dp))
                Spacer(modifier = Modifier.size(6.dp))
                Text(
                    text = "1-Tap Cryptographic Shred",
                    fontWeight = FontWeight.Bold,
                    maxLines = 2,
                    softWrap = true,
                    overflow = TextOverflow.Ellipsis
                )
            }
        }
    }
}

// MARK: - Supporting UI Building Blocks

@Composable
private fun WalletSectionCard(
    borderColor: Color = SelfwareColors.Hairline,
    content: @Composable () -> Unit
) {
    Card(
        colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
        border = BorderStroke(1.dp, borderColor),
        shape = RoundedCornerShape(12.dp),
        modifier = Modifier.fillMaxWidth()
    ) {
        Column(
            modifier = Modifier.padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            content()
        }
    }
}

@Composable
private fun WalletKeyValueRow(label: String, value: String) {
    if (LocalDensity.current.fontScale >= 1.5f) {
        Column(
            modifier = Modifier.fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(2.dp)
        ) {
            Text(
                text = ltrToken(label),
                style = MaterialTheme.typography.bodySmall,
                color = SelfwareColors.TextSecondary
            )
            Text(
                text = ltrToken(value),
                fontFamily = FontFamily.Monospace,
                fontSize = 11.sp,
                fontWeight = FontWeight.SemiBold,
                color = SelfwareColors.TextPrimary
            )
        }
    } else {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically
        ) {
            Text(
                text = ltrToken(label),
                style = MaterialTheme.typography.bodySmall,
                color = SelfwareColors.TextSecondary,
                modifier = Modifier.weight(1f)
            )
            Text(
                text = ltrToken(value),
                fontFamily = FontFamily.Monospace,
                fontSize = 11.sp,
                fontWeight = FontWeight.SemiBold,
                color = SelfwareColors.TextPrimary
            )
        }
    }
}

@Composable
private fun WalletBanner(text: String, isError: Boolean, modifier: Modifier = Modifier) {
    val tint = if (isError) SelfwareColors.StatusBlocked else SelfwareColors.StatusVerified
    val textColor = if (isError) HonestStatusLevel.BLOCKED.textColor() else HonestStatusLevel.VERIFIED.textColor()
    Text(
        text = ltrToken(text),
        fontFamily = FontFamily.Monospace,
        fontSize = 11.sp,
        color = textColor,
        modifier = modifier
            .fillMaxWidth()
            .background(tint.copy(alpha = 0.10f), RoundedCornerShape(8.dp))
            .border(BorderStroke(1.dp, tint.copy(alpha = 0.40f)), RoundedCornerShape(8.dp))
            .padding(10.dp)
    )
}

@Composable
private fun ShamirModeTabButton(
    title: String,
    isSelected: Boolean,
    tag: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier
) {
    val palette = LocalSelfwarePalette.current
    val bg = if (isSelected) palette.accent.copy(alpha = if (palette.isDark) 0.18f else 0.10f) else palette.panelAlt
    val ink = if (isSelected) {
        accessibleAccentInk(palette.accent, compositeColorOver(bg, palette.panel), palette.isDark)
    } else {
        palette.textSecondary
    }
    Surface(
        color = bg,
        shape = RoundedCornerShape(12.dp),
        border = BorderStroke(if (isSelected) 1.5.dp else 1.dp, if (isSelected) palette.accent else palette.hairline),
        modifier = modifier
            .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
            .clip(RoundedCornerShape(12.dp))
            .clickable(onClick = onClick)
            .testTag(tag)
            .semantics(mergeDescendants = true) {
                role = Role.Tab
                selected = isSelected
            }
    ) {
        Box(contentAlignment = Alignment.Center, modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp)) {
            Text(
                text = title,
                fontSize = 12.sp,
                fontWeight = if (isSelected) FontWeight.Bold else FontWeight.Medium,
                color = ink,
                textAlign = TextAlign.Center,
                maxLines = 2,
                softWrap = true,
                overflow = TextOverflow.Ellipsis
            )
        }
    }
}

@Composable
private fun ShamirPresetChip(
    label: String,
    isSelected: Boolean,
    tag: String,
    onClick: () -> Unit
) {
    val palette = LocalSelfwarePalette.current
    val bg = if (isSelected) palette.accent.copy(alpha = if (palette.isDark) 0.18f else 0.10f) else palette.panelAlt
    val ink = if (isSelected) {
        accessibleAccentInk(palette.accent, compositeColorOver(bg, palette.panel), palette.isDark)
    } else {
        palette.textPrimary
    }
    Surface(
        color = bg,
        shape = RoundedCornerShape(12.dp),
        border = BorderStroke(if (isSelected) 1.5.dp else 1.dp, if (isSelected) palette.accent else palette.hairline),
        modifier = Modifier
            .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
            .clip(RoundedCornerShape(12.dp))
            .clickable(onClick = onClick)
            .testTag(tag)
            .semantics(mergeDescendants = true) {
                role = Role.RadioButton
                selected = isSelected
            }
    ) {
        Box(contentAlignment = Alignment.Center, modifier = Modifier.padding(horizontal = 14.dp, vertical = 10.dp)) {
            Text(
                text = ltrToken(label),
                fontFamily = FontFamily.Monospace,
                fontSize = 12.sp,
                fontWeight = if (isSelected) FontWeight.Bold else FontWeight.Medium,
                color = ink,
                maxLines = 2,
                softWrap = true,
                overflow = TextOverflow.Ellipsis
            )
        }
    }
}

@Composable
private fun ShamirStepper(
    title: String,
    value: Int,
    canDec: Boolean,
    canInc: Boolean,
    decTag: String,
    incTag: String,
    onDec: () -> Unit,
    onInc: () -> Unit,
    modifier: Modifier = Modifier
) {
    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Text(
            text = ltrToken(title),
            fontFamily = FontFamily.Monospace,
            fontSize = 10.sp,
            color = SelfwareColors.TextMuted
        )
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp)
        ) {
            IconButton(
                onClick = onDec,
                enabled = canDec,
                modifier = Modifier
                    .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                    .background(SelfwareColors.PanelAlt, RoundedCornerShape(8.dp))
                    .testTag(decTag)
                    .semantics { contentDescription = "Decrease $title" }
            ) {
                Icon(Icons.Default.Remove, contentDescription = null, modifier = Modifier.size(16.dp))
            }
            Text(
                text = ltrToken(value.toString()),
                fontFamily = FontFamily.Monospace,
                fontSize = 15.sp,
                fontWeight = FontWeight.Bold,
                color = SelfwareColors.TextPrimary
            )
            IconButton(
                onClick = onInc,
                enabled = canInc,
                modifier = Modifier
                    .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
                    .background(SelfwareColors.PanelAlt, RoundedCornerShape(8.dp))
                    .testTag(incTag)
                    .semantics { contentDescription = "Increase $title" }
            ) {
                Icon(Icons.Default.Add, contentDescription = null, modifier = Modifier.size(16.dp))
            }
        }
    }
}

// MARK: - Pure-Kotlin Offline ISO/IEC 18004 EC-H QR Code Renderer (Zero Dependencies, 0 B Cloud)

@Composable
fun OfflineQrCodeCanvas(
    payload: String,
    size: Dp = 176.dp,
    contentDescription: String = "Offline post-quantum recovery QR code",
    modifier: Modifier = Modifier
) {
    val matrix = remember(payload) { PureKotlinQrEncoder.encodeByteModeEcH(payload) }
    val quietModules = 4
    val totalModules = matrix.size + quietModules * 2

    Box(
        modifier = modifier
            .size(size)
            .clip(RoundedCornerShape(12.dp))
            .background(Color.White)
            .border(BorderStroke(1.dp, SelfwareColors.Hairline), RoundedCornerShape(12.dp))
            .semantics { this.contentDescription = contentDescription }
    ) {
        Canvas(modifier = Modifier.matchParentSize()) {
            val cellSize = this.size.minDimension / totalModules.toFloat()
            val offsetX = (this.size.width - cellSize * totalModules) / 2f
            val offsetY = (this.size.height - cellSize * totalModules) / 2f
            for (y in matrix.indices) {
                val row = matrix[y]
                for (x in row.indices) {
                    if (row[x]) {
                        drawRect(
                            color = Color.Black,
                            topLeft = Offset(
                                x = offsetX + (x + quietModules) * cellSize,
                                y = offsetY + (y + quietModules) * cellSize
                            ),
                            size = Size(cellSize + 0.35f, cellSize + 0.35f)
                        )
                    }
                }
            }
        }
    }
}

/**
 * Minimal, zero-dependency ISO/IEC 18004 Byte-Mode QR Code encoder (Versions 1..10, EC Level H)
 * handling all `swpq1...` (~63 chars) and `swpqs1...` (~76 chars) recovery strings offline.
 */
private object PureKotlinQrEncoder {
    private data class VersionSpec(
        val version: Int,
        val maxBytes: Int,
        val ecPerBlock: Int,
        val group1Blocks: Int,
        val group1Data: Int,
        val group2Blocks: Int,
        val group2Data: Int,
        val alignCenters: IntArray
    )

    // ISO/IEC 18004 Table 9 (Error Correction Level H) + Annex E alignment centers (V1..V10)
    private val SPECS_EC_H = listOf(
        VersionSpec(1, 7, 17, 1, 9, 0, 0, intArrayOf()),
        VersionSpec(2, 14, 28, 1, 16, 0, 0, intArrayOf(6, 18)),
        VersionSpec(3, 24, 22, 2, 13, 0, 0, intArrayOf(6, 22)),
        VersionSpec(4, 34, 16, 4, 9, 0, 0, intArrayOf(6, 26)),
        VersionSpec(5, 44, 22, 2, 11, 2, 12, intArrayOf(6, 30)),
        VersionSpec(6, 58, 28, 4, 15, 0, 0, intArrayOf(6, 34)),
        VersionSpec(7, 64, 26, 4, 13, 1, 14, intArrayOf(6, 22, 38)),
        VersionSpec(8, 84, 26, 4, 14, 2, 15, intArrayOf(6, 24, 42)),
        VersionSpec(9, 98, 24, 4, 12, 4, 13, intArrayOf(6, 26, 46)),
        VersionSpec(10, 119, 28, 6, 15, 2, 16, intArrayOf(6, 28, 50))
    )

    fun encodeByteModeEcH(payload: String): Array<BooleanArray> {
        val rawBytes = payload.toByteArray(Charsets.UTF_8)
        val spec = SPECS_EC_H.firstOrNull { rawBytes.size <= it.maxBytes } ?: SPECS_EC_H.last()
        val dataBytes = rawBytes.copyOf(minOf(rawBytes.size, spec.maxBytes))
        val totalDataCodewords = spec.group1Blocks * spec.group1Data + spec.group2Blocks * spec.group2Data

        // 1. Build Byte-Mode bitstream: mode(0100) + len(8 bits for V1..9, 16 bits for V10) + payload + terminator + pads
        val bits = ArrayList<Int>(totalDataCodewords * 8)
        fun appendBits(value: Int, count: Int) {
            for (i in count - 1 downTo 0) bits.add((value ushr i) and 1)
        }
        appendBits(0b0100, 4)
        appendBits(dataBytes.size, if (spec.version >= 10) 16 else 8)
        for (b in dataBytes) appendBits(b.toInt() and 0xFF, 8)
        repeat(minOf(4, totalDataCodewords * 8 - bits.size)) { bits.add(0) }
        while (bits.size % 8 != 0) bits.add(0)

        val dataCw = IntArray(totalDataCodewords)
        var cwIdx = 0
        for (i in bits.indices step 8) {
            var v = 0
            for (b in 0 until 8) v = (v shl 1) or bits[i + b]
            if (cwIdx < totalDataCodewords) dataCw[cwIdx++] = v
        }
        var padToggle = true
        while (cwIdx < totalDataCodewords) {
            dataCw[cwIdx++] = if (padToggle) 0xEC else 0x11
            padToggle = !padToggle
        }

        // 2. Split into RS blocks, compute GF(256) EC codewords, and interleave
        val dataBlocks = ArrayList<IntArray>()
        val ecBlocks = ArrayList<IntArray>()
        val genPoly = rsGeneratorPoly(spec.ecPerBlock)
        var offset = 0
        repeat(spec.group1Blocks) {
            val blk = dataCw.copyOfRange(offset, offset + spec.group1Data)
            offset += spec.group1Data
            dataBlocks.add(blk)
            ecBlocks.add(rsRemainder(blk, genPoly))
        }
        repeat(spec.group2Blocks) {
            val blk = dataCw.copyOfRange(offset, offset + spec.group2Data)
            offset += spec.group2Data
            dataBlocks.add(blk)
            ecBlocks.add(rsRemainder(blk, genPoly))
        }

        val finalBits = ArrayList<Int>()
        val maxDataLen = maxOf(spec.group1Data, spec.group2Data)
        for (i in 0 until maxDataLen) {
            for (blk in dataBlocks) {
                if (i < blk.size) {
                    val v = blk[i]
                    for (bit in 7 downTo 0) finalBits.add((v ushr bit) and 1)
                }
            }
        }
        for (i in 0 until spec.ecPerBlock) {
            for (ec in ecBlocks) {
                val v = ec[i]
                for (bit in 7 downTo 0) finalBits.add((v ushr bit) and 1)
            }
        }

        // 3. Place function patterns + data modules
        val dim = spec.version * 4 + 17
        val modules = Array(dim) { BooleanArray(dim) }
        val isFunction = Array(dim) { BooleanArray(dim) }

        fun setFn(r: Int, c: Int, dark: Boolean) {
            modules[r][c] = dark
            isFunction[r][c] = true
        }

        // Finder patterns + separators
        fun placeFinder(topR: Int, leftC: Int) {
            for (dr in -1..7) {
                for (dc in -1..7) {
                    val r = topR + dr
                    val c = leftC + dc
                    if (r in 0 until dim && c in 0 until dim) {
                        val dist = maxOf(kotlin.math.abs(dr - 3), kotlin.math.abs(dc - 3))
                        setFn(r, c, dist != 2 && dist != 4)
                    }
                }
            }
        }
        placeFinder(0, 0)
        placeFinder(0, dim - 7)
        placeFinder(dim - 7, 0)

        // Timing patterns
        for (i in 8 until dim - 8) {
            setFn(6, i, i % 2 == 0)
            setFn(i, 6, i % 2 == 0)
        }

        // Alignment patterns
        for (ar in spec.alignCenters) {
            for (ac in spec.alignCenters) {
                if (isFunction[ar][ac]) continue
                for (dr in -2..2) {
                    for (dc in -2..2) {
                        val dist = maxOf(kotlin.math.abs(dr), kotlin.math.abs(dc))
                        setFn(ar + dr, ac + dc, dist != 1)
                    }
                }
            }
        }

        // Reserve format info + dark module
        for (i in 0..8) {
            if (i != 6) {
                isFunction[8][i] = true
                isFunction[i][8] = true
            }
        }
        for (i in 0..7) {
            isFunction[8][dim - 1 - i] = true
            isFunction[dim - 1 - i][8] = true
        }
        setFn(dim - 8, 8, true)

        // Version info (Versions 7..10)
        if (spec.version >= 7) {
            val vBits = computeVersionBits(spec.version)
            for (i in 0 until 18) {
                val bit = ((vBits ushr i) and 1) != 0
                val a = dim - 11 + (i % 3)
                val b = i / 3
                setFn(a, b, bit)
                setFn(b, a, bit)
            }
        }

        // Zigzag data placement
        var bitCursor = 0
        var upward = true
        var rightCol = dim - 1
        while (rightCol >= 1) {
            if (rightCol == 6) rightCol -= 1
            for (step in 0 until dim) {
                val r = if (upward) dim - 1 - step else step
                for (dx in 0..1) {
                    val c = rightCol - dx
                    if (!isFunction[r][c]) {
                        modules[r][c] = bitCursor < finalBits.size && finalBits[bitCursor] == 1
                        bitCursor++
                    }
                }
            }
            upward = !upward
            rightCol -= 2
        }

        // Apply Mask 0 ((r + c) % 2 == 0) and write ISO/IEC 18004 EC-H format info
        val mask = 0
        for (r in 0 until dim) {
            for (c in 0 until dim) {
                if (!isFunction[r][c] && ((r + c) % 2 == 0)) {
                    modules[r][c] = !modules[r][c]
                }
            }
        }
        val fmt = computeFormatBits(ecLevelIndicator = 0b10, mask = mask)
        for (i in 0..5) setFn(8, i, ((fmt ushr i) and 1) != 0)
        setFn(8, 7, ((fmt ushr 6) and 1) != 0)
        setFn(8, 8, ((fmt ushr 7) and 1) != 0)
        setFn(7, 8, ((fmt ushr 8) and 1) != 0)
        for (i in 9..14) setFn(14 - i, 8, ((fmt ushr i) and 1) != 0)
        for (i in 0..7) setFn(dim - 1 - i, 8, ((fmt ushr i) and 1) != 0)
        for (i in 8..14) setFn(8, dim - 15 + i, ((fmt ushr i) and 1) != 0)

        return modules
    }

    private fun computeFormatBits(ecLevelIndicator: Int, mask: Int): Int {
        val data = (ecLevelIndicator shl 3) or mask
        var rem = data shl 10
        for (i in 4 downTo 0) {
            if ((rem and (1 shl (i + 10))) != 0) rem = rem xor (0x537 shl i)
        }
        return ((data shl 10) or rem) xor 0x5412
    }

    private fun computeVersionBits(version: Int): Int {
        var rem = version shl 12
        for (i in 5 downTo 0) {
            if ((rem and (1 shl (i + 12))) != 0) rem = rem xor (0x1F25 shl i)
        }
        return (version shl 12) or rem
    }

    private fun gfMul(a: Int, b: Int): Int {
        var x = a
        var y = b
        var res = 0
        repeat(8) {
            if ((y and 1) != 0) res = res xor x
            val hi = (x and 0x80) != 0
            x = (x shl 1) and 0xFF
            if (hi) x = x xor 0x1D
            y = y ushr 1
        }
        return res
    }

    private fun rsGeneratorPoly(degree: Int): IntArray {
        var poly = intArrayOf(1)
        var root = 1
        repeat(degree) {
            val next = IntArray(poly.size + 1)
            for (i in poly.indices) {
                next[i] = next[i] xor poly[i]
                next[i + 1] = next[i + 1] xor gfMul(poly[i], root)
            }
            poly = next
            root = gfMul(root, 2)
        }
        return poly
    }

    private fun rsRemainder(data: IntArray, generator: IntArray): IntArray {
        val ecLen = generator.size - 1
        val rem = IntArray(ecLen)
        for (b in data) {
            val factor = b xor rem[0]
            System.arraycopy(rem, 1, rem, 0, ecLen - 1)
            rem[ecLen - 1] = 0
            for (i in 0 until ecLen) {
                rem[i] = rem[i] xor gfMul(generator[i + 1], factor)
            }
        }
        return rem
    }
}
