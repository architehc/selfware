package design.selfware.substrate.ui

import android.net.TrafficStats
import android.net.Uri
import android.os.Process
import android.provider.OpenableColumns
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.AttachFile
import androidx.compose.material.icons.filled.AudioFile
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.DeleteForever
import androidx.compose.material.icons.filled.DeleteOutline
import androidx.compose.material.icons.filled.Key
import androidx.compose.material.icons.filled.LocalFireDepartment
import androidx.compose.material.icons.filled.MedicalServices
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Shield
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import design.selfware.substrate.bridge.BiomedicalEvidenceItem
import design.selfware.substrate.bridge.CalibrationProfile
import design.selfware.substrate.bridge.ClinicalMathResult
import design.selfware.substrate.bridge.EvidenceRegulatoryStatus
import design.selfware.substrate.bridge.HealthBurnResult
import design.selfware.substrate.bridge.HealthCalibrationCatalog
import design.selfware.substrate.bridge.HealthCapabilityReport
import design.selfware.substrate.bridge.HealthInferenceMode
import design.selfware.substrate.bridge.HealthInteractRequest
import design.selfware.substrate.bridge.HealthInteractResult
import design.selfware.substrate.bridge.HealthOverviewResult
import design.selfware.substrate.bridge.HealthPersistenceMode
import design.selfware.substrate.bridge.HealthSnapshotExportResult
import design.selfware.substrate.bridge.HealthSnapshotRestoreResult
import design.selfware.substrate.bridge.HealthTimelineRecord
import design.selfware.substrate.bridge.HealthWipeResult
import design.selfware.substrate.bridge.LedgerSecurityStatus
import design.selfware.substrate.bridge.MultimodalAttachmentValidator
import design.selfware.substrate.bridge.NetworkSocketOutcome
import design.selfware.substrate.bridge.OsSocketTrafficStatsInspector
import design.selfware.substrate.bridge.OsSocketWitnessSnapshot
import design.selfware.substrate.bridge.PrivacyLedger
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import design.selfware.substrate.bridge.UrgentEscalation
import design.selfware.substrate.bridge.WavHeaderParser
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.security.SecureRandom
import java.util.Locale

/**
 * Calm, trustworthy, high-clarity MedGemma 2 4B (E4B) first-interaction health & self-diagnostics UI.
 *
 * Enforces:
 * - `0 B` post-download cloud egress & live OS `TrafficStats` verification
 * - Honest `Neural Live` vs `Deterministic Fallback` & fail-closed RAM capability banner
 * - Explicit HAI-DEF non-diagnostic preliminary-information framing & offline red-flag escalation
 * - 1-tap `Ephemeral Burn` vs `Encrypted Local Timeline` persistence choice first
 * - Optional zero-typing multiple-choice calibration interview with per-card & 1-tap full Skip
 * - Supplied-only multimodal attachments (photo/PDF before text; `16 kHz <= 30s` audio after text)
 * - 1-action Burn / Cryptographic Panic-Wipe + deterministic boring historical overview + offline PQ recovery
 */
internal data class HealthDiagnosticsEgressBadgeSpec(
    val label: String,
    val level: HonestStatusLevel,
    val postLockDeltaBytes: Long?,
    val baselineUidTxBytes: Long?,
    val rawUidTxBytes: Long,
    val telemetrySummaryText: String
)

/**
 * Pure fail-closed zero-egress badge & post-lock `TrafficStats` delta resolver for [HealthDiagnosticsScreen]
 * (`AGENTS.md` Rules 3, 4 & 5).
 *
 * Returns `"MEASURED 0 B CLOUD"` ([HonestStatusLevel.VERIFIED]) strictly when:
 * - [airGapHardLock] is `true`,
 * - [ledger] is live, non-degraded, `airGapLocked`, `cloudBytesSent == 0L`, `cloudBytesMeasured`,
 *   `osSocketPosture == "measured_zero"`, and `txAccountingBasis == "measured"`,
 * - `(capability?.egressCloudBytes ?: 0L) == 0L`, and
 * - post-lock session delta (`rawUidTxBytes - baselineUidTxBytes`) is measured at `0L`.
 */
internal fun resolveHealthDiagnosticsEgressBadge(
    airGapHardLock: Boolean,
    ledger: PrivacyLedger?,
    capability: HealthCapabilityReport?,
    rawUidTxBytes: Long,
    baselineUidTxBytes: Long?,
    postLockUidTxDeltaOverride: Long? = null
): HealthDiagnosticsEgressBadgeSpec {
    // P1 #8 & P1 #9: Treat negative rawUidTxBytes - baselineUidTxBytes (counter wrap/reset) or unanchored baseline as
    // unmeasured discontinuity (null, NEVER 0L!), and align 1:1 with PrivacyLedgerScreen's postLockUidTxDeltaFor computation.
    val hasCounterDiscontinuity = airGapHardLock &&
        rawUidTxBytes >= 0L &&
        baselineUidTxBytes != null &&
        baselineUidTxBytes >= 0L &&
        rawUidTxBytes < baselineUidTxBytes
    val postLockDelta = when {
        !airGapHardLock || rawUidTxBytes < 0L || hasCounterDiscontinuity ->
            postLockUidTxDeltaOverride?.takeIf { it > 0L }
        postLockUidTxDeltaOverride != null ->
            postLockUidTxDeltaOverride
        baselineUidTxBytes != null && baselineUidTxBytes >= 0L ->
            rawUidTxBytes - baselineUidTxBytes
        else -> null
    }
    val observedLedgerCloudBytes = maxOf(capability?.egressCloudBytes ?: 0L, ledger?.cloudBytesSent ?: 0L)
    val egressViolated = observedLedgerCloudBytes > 0L ||
        (postLockDelta != null && postLockDelta > 0L) ||
        ledger?.osSocketPosture == PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_CLOUD_NON_ZERO

    val verifiedZero = !egressViolated &&
        airGapHardLock &&
        ledger != null &&
        ledger.airGapLocked &&
        !ledger.ledgerDegraded &&
        !ledger.isFailClosedBlocked &&
        ledger.securityStatus == LedgerSecurityStatus.MEASURED &&
        ledger.cloudBytesMeasured &&
        ledger.cloudBytesSent == 0L &&
        ledger.osSocketPosture == PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_ZERO &&
        ledger.txAccountingBasis == NetworkSocketOutcome.TX_ACCOUNTING_BASIS_MEASURED &&
        postLockDelta == 0L

    val label = when {
        egressViolated -> "CLOUD EGRESS DETECTED"
        verifiedZero -> "MEASURED 0 B CLOUD"
        else -> "EGRESS UNMEASURED"
    }
    val level = when {
        egressViolated -> HonestStatusLevel.BLOCKED
        verifiedZero -> HonestStatusLevel.VERIFIED
        else -> HonestStatusLevel.INFO
    }
    val rawDisplay = if (rawUidTxBytes >= 0L) formatBytes(rawUidTxBytes) else "UNSUPPORTED"
    val deltaDisplay = when {
        postLockDelta != null -> formatBytes(postLockDelta)
        !airGapHardLock -> "UNLOCKED"
        else -> "UNMEASURED"
    }
    val baselineDisplay = if (baselineUidTxBytes != null && baselineUidTxBytes >= 0L) {
        formatBytes(baselineUidTxBytes)
    } else {
        "UNSET"
    }
    return HealthDiagnosticsEgressBadgeSpec(
        label = label,
        level = level,
        postLockDeltaBytes = postLockDelta,
        baselineUidTxBytes = baselineUidTxBytes,
        rawUidTxBytes = rawUidTxBytes,
        telemetrySummaryText = "Post-lock UID TX delta: $deltaDisplay · Raw OS UID TX: $rawDisplay (lock baseline: $baselineDisplay)"
    )
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun HealthDiagnosticsScreen(
    client: SelfwareSubstrateClient?,
    airGapHardLock: Boolean,
    sessionKey: Int = 0,
    wipePendingReinit: Boolean = false,
    onDismiss: () -> Unit,
    onWipeCompleted: () -> Unit,
    onRequestReinitAfterWipe: () -> SelfwareSubstrateClient? = { client },
    onSyncWipePendingState: (Boolean) -> Unit = {},
    modifier: Modifier = Modifier,
    trimResetTrigger: Int = 0,
    biometricGate: BiometricGateAuthenticating? = null
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val uid = remember { Process.myUid() }

    var capability by remember(sessionKey) { mutableStateOf<HealthCapabilityReport?>(null) }
    var persistenceMode by remember(sessionKey) { mutableStateOf(HealthPersistenceMode.EPHEMERAL_BURN) }
    var skippedAll by remember(sessionKey) { mutableStateOf(false) }
    var selectedAgeGroup by remember(sessionKey) { mutableStateOf<String?>(null) }
    var selectedPhysio by remember(sessionKey) { mutableStateOf<String?>(null) }
    var selectedGoals by remember(sessionKey) { mutableStateOf<Set<String>>(emptySet()) }
    var selectedUrgency by remember(sessionKey) { mutableStateOf<String?>(null) }
    var selectedBaseline by remember(sessionKey) { mutableStateOf<Set<String>>(emptySet()) }
    var interviewExpanded by remember(sessionKey) { mutableStateOf(true) }

    var promptText by remember(sessionKey) { mutableStateOf("") }
    var attachedImageName by remember(sessionKey) { mutableStateOf<String?>(null) }
    var selectedSoftTokens by remember(sessionKey) { mutableIntStateOf(280) }
    var attachedAudioName by remember(sessionKey) { mutableStateOf<String?>(null) }
    var attachedAudioSampleRateHz by remember(sessionKey) { mutableStateOf<Int?>(null) }
    var attachedAudioDurationMs by remember(sessionKey) { mutableStateOf<Int?>(null) }
    var enableThinking by remember(sessionKey) { mutableStateOf(false) }

    var isBusy by remember(sessionKey) { mutableStateOf(false) }
    var errorMessage by remember(sessionKey) { mutableStateOf<String?>(null) }
    var statusBanner by remember(sessionKey) { mutableStateOf<String?>(null) }
    var latestInteraction by remember(sessionKey) { mutableStateOf<HealthInteractResult?>(null) }
    var failedUrgentEscalation by remember(sessionKey) { mutableStateOf<UrgentEscalation?>(null) }
    var latestBurn by remember(sessionKey) { mutableStateOf<HealthBurnResult?>(null) }
    var timelineRecords by remember(sessionKey) { mutableStateOf<List<HealthTimelineRecord>>(emptyList()) }
    var latestOverview by remember(sessionKey) { mutableStateOf<HealthOverviewResult?>(null) }
    var latestWipe by remember(sessionKey) { mutableStateOf<HealthWipeResult?>(null) }
    var showWipeConfirmDialog by remember(sessionKey) { mutableStateOf(false) }

    var recoveryKeyHex by remember(sessionKey) { mutableStateOf("") }
    var snapshotPayload by remember(sessionKey) { mutableStateOf("") }
    var latestExport by remember(sessionKey) { mutableStateOf<HealthSnapshotExportResult?>(null) }
    var latestRestore by remember(sessionKey) { mutableStateOf<HealthSnapshotRestoreResult?>(null) }
    fun inspectUidTx(activeClient: SelfwareSubstrateClient? = client): Long =
        runCatching {
            if (activeClient != null) {
                activeClient.osSocketInspector.inspectUidTrafficStats().uidTxBytes
            } else {
                TrafficStats.getUidTxBytes(uid)
            }
        }.getOrElse { err ->
            design.selfware.substrate.bridge.WitnessDiagnosticLogger.recordDowngrade(
                "HealthDiagnosticsScreen.inspectUidTx",
                err
            )
            OsSocketWitnessSnapshot.UNSUPPORTED_BYTES
        }

    // U3: Never execute synchronous JNI ledger or binder TrafficStats reads inside Compose remember{} on main thread;
    // LaunchedEffect below populates both off-main on Dispatchers.IO.
    var witnessedHealthLedger by remember(client, sessionKey) {
        mutableStateOf<PrivacyLedger?>(null)
    }
    var baselineUidTxBytes by remember(client, sessionKey, airGapHardLock) {
        mutableStateOf(
            if (airGapHardLock) {
                client?.currentAirGapLockBaselineUidTx()
            } else {
                null
            }
        )
    }
    var uidTxBytes by remember(client, sessionKey) {
        mutableLongStateOf(OsSocketWitnessSnapshot.UNSUPPORTED_BYTES)
    }
    var calcExpanded by remember(sessionKey) { mutableStateOf(false) }
    var pedWeightKg by remember(sessionKey) { mutableStateOf("14.0") }
    var pedAgeMonths by remember(sessionKey) { mutableStateOf("36") }
    var pedMed by remember(sessionKey) { mutableStateOf("acetaminophen") }
    var calcResult by remember(sessionKey) { mutableStateOf<ClinicalMathResult?>(null) }

    fun refreshUidTx(activeClient: SelfwareSubstrateClient? = client) {
        scope.launch(Dispatchers.IO) {
            val sampledTx = inspectUidTx(activeClient)
            val sampledBaseline = if (airGapHardLock) {
                activeClient?.currentAirGapLockBaselineUidTx()
            } else {
                null
            }
            withContext(Dispatchers.Main) {
                uidTxBytes = sampledTx
                baselineUidTxBytes = sampledBaseline
            }
        }
    }

    fun refreshCapabilityAndRecords(activeClient: SelfwareSubstrateClient?) {
        if (activeClient == null) {
            witnessedHealthLedger = null
            baselineUidTxBytes = null
            refreshUidTx(null)
            return
        }
        scope.launch(Dispatchers.IO) {
            val snap = runCatching {
                activeClient.osSocketInspector.inspectUidTrafficStats()
            }.getOrElse { err ->
                design.selfware.substrate.bridge.WitnessDiagnosticLogger.recordDowngrade(
                    "HealthDiagnosticsScreen.inspectUidTrafficStats",
                    err
                )
                OsSocketWitnessSnapshot.UNSUPPORTED
            }
            val recordedLedger = runCatching {
                if (activeClient.osSocketInspector === OsSocketTrafficStatsInspector.DEFAULT) {
                    activeClient.recordOsTrafficStatsWitness(airGapHardLock = airGapHardLock)
                } else {
                    activeClient.recordOsTrafficStatsWitness(
                        airGapHardLock = airGapHardLock,
                        inspector = OsSocketTrafficStatsInspector { snap }
                    )
                }
            }.getOrElse { err ->
                if (err is IllegalStateException && err.message?.startsWith("ANR guard (Y2):") == true) {
                    throw err
                }
                design.selfware.substrate.bridge.WitnessDiagnosticLogger.recordDowngrade(
                    "HealthDiagnosticsScreen.recordOsTrafficStatsWitness",
                    err
                )
                runCatching { activeClient.privacyLedger() }.onFailure { fallbackErr ->
                    design.selfware.substrate.bridge.WitnessDiagnosticLogger.recordDowngrade(
                        "HealthDiagnosticsScreen.privacyLedgerFallback",
                        fallbackErr
                    )
                }.getOrNull()
            }
            val anchoredBaseline = if (airGapHardLock) {
                activeClient.currentAirGapLockBaselineUidTx()
            } else {
                null
            }
            val capRes = runCatching { activeClient.healthCapability() }.getOrNull()
            val listRes = runCatching { activeClient.listHealthRecords() }.getOrNull()
            withContext(Dispatchers.Main) {
                witnessedHealthLedger = recordedLedger
                baselineUidTxBytes = anchoredBaseline
                uidTxBytes = snap.uidTxBytes
                if (capRes != null) capability = capRes
                if (listRes != null && listRes.ok) timelineRecords = listRes.records
            }
        }
    }

    LaunchedEffect(client, sessionKey, airGapHardLock, wipePendingReinit) {
        if (wipePendingReinit) {
            witnessedHealthLedger = null
            baselineUidTxBytes = null
            refreshUidTx(client)
        } else {
            refreshCapabilityAndRecords(client)
        }
    }

    LaunchedEffect(trimResetTrigger) {
        if (trimResetTrigger > 0) {
            if (persistenceMode == HealthPersistenceMode.EPHEMERAL_BURN) {
                runCatching { client?.burnEphemeralHealth() }
                runCatching { client?.burnConfidantSession(burnNow = true) }
            }
            latestInteraction = null
            failedUrgentEscalation = null
            promptText = ""
            attachedImageName = null
            attachedAudioName = null
            attachedAudioSampleRateHz = null
            attachedAudioDurationMs = null
            calcResult = null
        }
    }

    val lifecycleOwner = LocalLifecycleOwner.current
    DisposableEffect(lifecycleOwner, client, persistenceMode) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_STOP && persistenceMode == HealthPersistenceMode.EPHEMERAL_BURN) {
                runCatching { client?.burnEphemeralHealth() }
                runCatching { client?.burnConfidantSession(burnNow = true) }
                latestInteraction = null
                failedUrgentEscalation = null
                promptText = ""
                attachedImageName = null
                attachedAudioName = null
                attachedAudioSampleRateHz = null
                attachedAudioDurationMs = null
                calcResult = null
            }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose {
            lifecycleOwner.lifecycle.removeObserver(observer)
            if (persistenceMode == HealthPersistenceMode.EPHEMERAL_BURN) {
                runCatching { client?.burnEphemeralHealth() }
                runCatching { client?.burnConfidantSession(burnNow = true) }
            }
            calcResult = null
        }
    }

    val imageOrPdfLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.OpenDocument()
    ) { uri: Uri? ->
        if (uri == null) return@rememberLauncherForActivityResult
        errorMessage = null
        val displayName = queryUriDisplayName(context, uri) ?: "supplied_attachment"
        attachedImageName = displayName
    }

    val audioLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.OpenDocument()
    ) { uri: Uri? ->
        if (uri == null) return@rememberLauncherForActivityResult
        errorMessage = null
        scope.launch(Dispatchers.IO) {
            val parsed = runCatching {
                val bytes = context.contentResolver.openInputStream(uri)?.use { it.readBytes() }
                    ?: error("Unable to read selected audio file.")
                WavHeaderParser.parseAndValidate(bytes)
            }
            val displayName = queryUriDisplayName(context, uri) ?: "supplied_audio.wav"
            withContext(Dispatchers.Main) {
                parsed.onSuccess { meta ->
                    attachedAudioName = displayName
                    attachedAudioSampleRateHz = meta.sampleRateHz
                    attachedAudioDurationMs = meta.durationMs
                }.onFailure { err ->
                    attachedAudioName = null
                    attachedAudioSampleRateHz = null
                    attachedAudioDurationMs = null
                    errorMessage = err.message ?: "Supplied audio must be 16 kHz WAV <= 30 s."
                }
            }
        }
    }

    val currentCalibration = CalibrationProfile(
        skippedAll = skippedAll,
        ageGroup = selectedAgeGroup,
        physiologicalContext = selectedPhysio,
        primaryGoals = selectedGoals.toList(),
        urgency = selectedUrgency,
        baselineContext = selectedBaseline.toList()
    )

    val immediateUrgentPreview = remember(selectedUrgency, latestInteraction, failedUrgentEscalation) {
        when {
            latestInteraction?.urgentEscalation?.triggered == true -> latestInteraction?.urgentEscalation
            failedUrgentEscalation?.triggered == true -> failedUrgentEscalation
            selectedUrgency == HealthCalibrationCatalog.URGENT_WARNING_SIGNS_WIRE ->
                UrgentEscalation.offlineImmediateRedFlag()
            else -> null
        }
    }

    Surface(
        color = SelfwareColors.Canvas,
        modifier = modifier
            .fillMaxSize()
            .testTag("health_diagnostics_screen")
    ) {
        Box(
            modifier = Modifier
                .fillMaxSize()
                .windowInsetsPadding(WindowInsets.safeDrawing)
                .imePadding(),
            contentAlignment = Alignment.TopCenter
        ) {
            Column(
                modifier = Modifier
                    .widthIn(max = 760.dp)
                    .fillMaxSize()
            ) {
                // Top Bar
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(SelfwareColors.Panel)
                        .padding(horizontal = 16.dp, vertical = 12.dp),
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Icon(
                        imageVector = Icons.Default.MedicalServices,
                        contentDescription = null,
                        tint = SelfwareColors.Accent,
                        modifier = Modifier.size(22.dp)
                    )
                    Column(modifier = Modifier.weight(1f)) {
                        Text(
                            text = "Private Health & Self-Diagnostics",
                            style = MaterialTheme.typography.titleMedium,
                            fontWeight = FontWeight.Bold,
                            color = SelfwareColors.TextPrimary
                        )
                        Text(
                            text = "MedGemma 2 4B (E4B) · Preliminary Information Only",
                            style = MaterialTheme.typography.bodySmall,
                            color = SelfwareColors.TextSecondary
                        )
                    }
                    IconButton(
                        onClick = onDismiss,
                        modifier = Modifier.testTag("health_close_button")
                    ) {
                        Icon(
                            imageVector = Icons.Default.Close,
                            contentDescription = "Close Private Health & Self-Diagnostics",
                            tint = SelfwareColors.TextPrimary
                        )
                    }
                }
                HorizontalDivider(color = SelfwareColors.Hairline)

                if (isBusy) {
                    LinearProgressIndicator(
                        modifier = Modifier.fillMaxWidth(),
                        color = SelfwareColors.Accent,
                        trackColor = SelfwareColors.Hairline
                    )
                }

                Column(
                    modifier = Modifier
                        .weight(1f)
                        .fillMaxWidth()
                        .verticalScroll(rememberScrollState())
                        .padding(16.dp),
                    verticalArrangement = Arrangement.spacedBy(14.dp)
                ) {
                    // 1. Live 0 B Egress + Honest Inference Mode + RAM Capability Banner
                    HealthCard {
                        val cap = capability
                        val egressSpec = resolveHealthDiagnosticsEgressBadge(
                            airGapHardLock = airGapHardLock,
                            ledger = if (wipePendingReinit || client == null) null else witnessedHealthLedger,
                            capability = cap,
                            rawUidTxBytes = uidTxBytes,
                            baselineUidTxBytes = if (airGapHardLock) {
                                client?.currentAirGapLockBaselineUidTx() ?: baselineUidTxBytes
                            } else {
                                null
                            },
                            postLockUidTxDeltaOverride = if (airGapHardLock && !wipePendingReinit) {
                                client?.postLockUidTxDeltaFor(uidTxBytes)
                            } else {
                                null
                            }
                        )
                        val egressBadgeLabel = egressSpec.label
                        val egressBadgeLevel = egressSpec.level
                        val modeLabel = when (cap?.inferenceMode ?: HealthInferenceMode.DETERMINISTIC_FALLBACK) {
                            HealthInferenceMode.NEURAL_LIVE -> "NEURAL LIVE"
                            HealthInferenceMode.DETERMINISTIC_FALLBACK -> "DETERMINISTIC FALLBACK"
                        }
                        val modeLevel = if (cap?.inferenceMode == HealthInferenceMode.NEURAL_LIVE) {
                            HonestStatusLevel.VERIFIED
                        } else {
                            HonestStatusLevel.INFO
                        }

                        FlowRow(
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalArrangement = Arrangement.spacedBy(6.dp)
                        ) {
                            HonestStatusBadge(
                                label = egressBadgeLabel,
                                level = egressBadgeLevel,
                                modifier = Modifier.testTag("health_zero_egress_badge")
                            )
                            HonestStatusBadge(
                                label = modeLabel,
                                level = modeLevel,
                                modifier = Modifier.testTag("health_inference_mode_badge")
                            )
                            if (cap != null) {
                                HonestStatusBadge(
                                    label = if (cap.medgemmaE4bSupported) {
                                        cap.residencyPolicy.uppercase(Locale.US)
                                    } else {
                                        "RAM GATED · ${cap.totalRamMb} MiB"
                                    },
                                    level = if (cap.medgemmaE4bSupported) {
                                        HonestStatusLevel.VERIFIED
                                    } else {
                                        HonestStatusLevel.PARTIAL
                                    },
                                    modifier = Modifier.testTag("health_capability_badge")
                                )
                            }
                        }

                        Text(
                            text = egressSpec.telemetrySummaryText,
                            fontFamily = FontFamily.Monospace,
                            fontSize = 11.sp,
                            color = when (egressSpec.level) {
                                HonestStatusLevel.BLOCKED -> HonestStatusLevel.BLOCKED.textColor()
                                HonestStatusLevel.VERIFIED -> HonestStatusLevel.VERIFIED.textColor()
                                else -> SelfwareColors.TextSecondary
                            },
                            modifier = Modifier.testTag("health_uid_tx_telemetry")
                        )

                        if (cap != null) {
                            Text(
                                text = if (cap.medgemmaE4bSupported) {
                                    "Device profile (${cap.totalRamMb} MiB RAM, ${cap.availableRamMb} MiB available) supports ${cap.residencyPolicy}."
                                } else {
                                    "Fail-closed RAM capability gate (${cap.residencyPolicy}): ${cap.reason}. Text self-help runs deterministically on-device; multimodal encoders are disabled cleanly."
                                },
                                style = MaterialTheme.typography.bodySmall,
                                color = SelfwareColors.TextSecondary,
                                modifier = Modifier.testTag("health_capability_reason")
                            )
                        }

                        // HAI-DEF Non-Diagnostic Framing
                        Box(
                            modifier = Modifier
                                .fillMaxWidth()
                                .background(SelfwareColors.PanelAlt, RoundedCornerShape(8.dp))
                                .padding(10.dp)
                        ) {
                            Text(
                                text = cap?.haiDefNotice?.takeIf { it.isNotBlank() }
                                    ?: "HAI-DEF Preliminary Information Notice: Outputs are strictly educational and require clinical correlation with a licensed clinician. Not a medical diagnosis or prescription.",
                                style = MaterialTheme.typography.bodySmall,
                                color = SelfwareColors.TextSecondary
                            )
                        }
                    }

                    // Immediate Offline Red-Flag Urgent Escalation Card
                    immediateUrgentPreview?.let { esc ->
                        Card(
                            colors = CardDefaults.cardColors(
                                containerColor = SelfwareColors.StatusBlocked.copy(
                                    alpha = if (SelfwareColors.IsDark) 0.18f else 0.08f
                                )
                            ),
                            border = BorderStroke(1.5.dp, SelfwareColors.StatusBlocked),
                            shape = RoundedCornerShape(12.dp),
                            modifier = Modifier
                                .fillMaxWidth()
                                .testTag("health_urgent_escalation_card")
                        ) {
                            Column(
                                modifier = Modifier.padding(14.dp),
                                verticalArrangement = Arrangement.spacedBy(8.dp)
                            ) {
                                Row(
                                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                                    verticalAlignment = Alignment.CenterVertically
                                ) {
                                    Icon(
                                        imageVector = Icons.Default.Warning,
                                        contentDescription = null,
                                        tint = HonestStatusLevel.BLOCKED.textColor()
                                    )
                                    Text(
                                        text = esc.banner,
                                        style = MaterialTheme.typography.titleSmall,
                                        fontWeight = FontWeight.Bold,
                                        color = HonestStatusLevel.BLOCKED.textColor()
                                    )
                                }
                                esc.guidance.forEach { step ->
                                    Text(
                                        text = "• $step",
                                        style = MaterialTheme.typography.bodySmall,
                                        color = SelfwareColors.TextPrimary
                                    )
                                }
                            }
                        }
                    }

                    // Status or Error Banner
                    errorMessage?.let { err ->
                        HealthAlertBox(
                            text = err,
                            level = HonestStatusLevel.BLOCKED,
                            modifier = Modifier.testTag("health_error_banner")
                        )
                    }
                    statusBanner?.let { msg ->
                        HealthAlertBox(
                            text = msg,
                            level = HonestStatusLevel.VERIFIED,
                            modifier = Modifier.testTag("health_status_banner")
                        )
                    }

                    // 2. 1-Tap Privacy Persistence Choice FIRST
                    HealthCard {
                        Text(
                            text = "1. PRIVACY PERSISTENCE CHOICE (1 TAP)",
                            fontFamily = FontFamily.Monospace,
                            fontSize = 11.sp,
                            fontWeight = FontWeight.SemiBold,
                            color = SelfwareColors.TextMuted
                        )
                        Text(
                            text = "Choose before interacting whether this session burns completely on completion or saves compact deterministic summaries to your local AES-256-GCM vault.",
                            style = MaterialTheme.typography.bodySmall,
                            color = SelfwareColors.TextSecondary
                        )
                        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                            PersistenceModeChoiceCard(
                                mode = HealthPersistenceMode.EPHEMERAL_BURN,
                                selected = persistenceMode == HealthPersistenceMode.EPHEMERAL_BURN,
                                onClick = { persistenceMode = HealthPersistenceMode.EPHEMERAL_BURN },
                                modifier = Modifier.testTag("health_mode_ephemeral")
                            )
                            PersistenceModeChoiceCard(
                                mode = HealthPersistenceMode.ENCRYPTED_LOCAL_TIMELINE,
                                selected = persistenceMode == HealthPersistenceMode.ENCRYPTED_LOCAL_TIMELINE,
                                onClick = { persistenceMode = HealthPersistenceMode.ENCRYPTED_LOCAL_TIMELINE },
                                modifier = Modifier.testTag("health_mode_timeline")
                            )
                        }
                    }

                    // 3. Optional Multiple-Choice Calibration Interview
                    HealthCard {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Column(modifier = Modifier.weight(1f)) {
                                Text(
                                    text = "2. OPTIONAL CALIBRATION INTERVIEW",
                                    fontFamily = FontFamily.Monospace,
                                    fontSize = 11.sp,
                                    fontWeight = FontWeight.SemiBold,
                                    color = SelfwareColors.TextMuted
                                )
                                Text(
                                    text = if (skippedAll) {
                                        "Interview skipped (neutral deterministic defaults; urgent red-flags still active)."
                                    } else {
                                        "Zero-typing chips for calibrated, reproducible guidance. Skip any card or skip all."
                                    },
                                    style = MaterialTheme.typography.bodySmall,
                                    color = SelfwareColors.TextSecondary
                                )
                            }
                            TextButton(
                                onClick = {
                                    skippedAll = true
                                    selectedAgeGroup = null
                                    selectedPhysio = null
                                    selectedGoals = emptySet()
                                    if (selectedUrgency != HealthCalibrationCatalog.URGENT_WARNING_SIGNS_WIRE) {
                                        selectedUrgency = null
                                    }
                                    selectedBaseline = emptySet()
                                    interviewExpanded = false
                                },
                                modifier = Modifier.testTag("health_skip_interview")
                            ) {
                                Text("Skip interview")
                            }
                        }

                        if (!interviewExpanded) {
                            OutlinedButton(
                                onClick = {
                                    skippedAll = false
                                    interviewExpanded = true
                                },
                                modifier = Modifier.fillMaxWidth()
                            ) {
                                Text("Open Calibration Chips")
                            }
                        } else {
                            // Card 1: Age Group
                            SingleSelectCalibrationGroup(
                                title = "Age Group",
                                options = HealthCalibrationCatalog.AGE_GROUPS,
                                selectedWire = selectedAgeGroup,
                                onSelect = { wire ->
                                    skippedAll = false
                                    selectedAgeGroup = wire
                                },
                                tagPrefix = "health_age"
                            )
                            // Card 2: Physiological Reference
                            SingleSelectCalibrationGroup(
                                title = "Physiological Reference (for lab/risk ranges)",
                                options = HealthCalibrationCatalog.PHYSIO_CONTEXTS,
                                selectedWire = selectedPhysio,
                                onSelect = { wire ->
                                    skippedAll = false
                                    selectedPhysio = wire
                                },
                                tagPrefix = "health_physio"
                            )
                            // Card 3: Primary Goals (multi-select)
                            MultiSelectCalibrationGroup(
                                title = "Primary Goal (multi-select)",
                                options = HealthCalibrationCatalog.PRIMARY_GOALS,
                                selectedWires = selectedGoals,
                                onToggle = { wire ->
                                    skippedAll = false
                                    selectedGoals = if (wire in selectedGoals) selectedGoals - wire else selectedGoals + wire
                                },
                                onSkip = { selectedGoals = emptySet() },
                                tagPrefix = "health_goal"
                            )
                            // Card 4: Urgency / Red-Flag Check
                            SingleSelectCalibrationGroup(
                                title = "Urgency / Red-Flag Check",
                                options = HealthCalibrationCatalog.URGENCY_LEVELS,
                                selectedWire = selectedUrgency,
                                onSelect = { wire ->
                                    if (wire != HealthCalibrationCatalog.URGENT_WARNING_SIGNS_WIRE && skippedAll) {
                                        skippedAll = false
                                    }
                                    selectedUrgency = wire
                                },
                                tagPrefix = "health_urgency"
                            )
                            // Card 5: Baseline Context (multi-select)
                            MultiSelectCalibrationGroup(
                                title = "Baseline Context (multi-select)",
                                options = HealthCalibrationCatalog.BASELINE_CONTEXTS,
                                selectedWires = selectedBaseline,
                                onToggle = { wire ->
                                    skippedAll = false
                                    selectedBaseline = if (wire in selectedBaseline) selectedBaseline - wire else selectedBaseline + wire
                                },
                                onSkip = { selectedBaseline = emptySet() },
                                tagPrefix = "health_baseline"
                            )
                        }
                    }

                    // 4. Prompt & Supplied-Only Multimodal Attachments
                    HealthCard {
                        Text(
                            text = "3. SYMPTOMS, LABS OR QUESTION (LOCAL VAULT)",
                            fontFamily = FontFamily.Monospace,
                            fontSize = 11.sp,
                            fontWeight = FontWeight.SemiBold,
                            color = SelfwareColors.TextMuted
                        )

                        // Image / PDF BEFORE text (Gemma 4 modality order)
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            OutlinedButton(
                                onClick = {
                                    imageOrPdfLauncher.launch(arrayOf("image/*", "application/pdf"))
                                },
                                modifier = Modifier.weight(1f)
                            ) {
                                Icon(Icons.Default.AttachFile, contentDescription = null, modifier = Modifier.size(16.dp))
                                Spacer(Modifier.size(6.dp))
                                Text(
                                    text = attachedImageName?.let { "Image/PDF: $it" } ?: "Attach Photo / PDF (Before Text)"
                                )
                            }
                            if (attachedImageName != null) {
                                TextButton(onClick = { attachedImageName = null }) {
                                    Text("Clear")
                                }
                            }
                        }

                        if (attachedImageName != null) {
                            Text(
                                text = "Vision soft-token budget (max_soft_tokens):",
                                style = MaterialTheme.typography.bodySmall,
                                color = SelfwareColors.TextSecondary
                            )
                            FlowRow(
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                                verticalArrangement = Arrangement.spacedBy(6.dp)
                            ) {
                                HealthCalibrationCatalog.VALID_IMAGE_SOFT_TOKENS.forEach { tier ->
                                    FilterChip(
                                        selected = selectedSoftTokens == tier,
                                        onClick = { selectedSoftTokens = tier },
                                        label = { Text("$tier tok", fontFamily = FontFamily.Monospace, fontSize = 11.sp) }
                                    )
                                }
                            }
                        }

                        OutlinedTextField(
                            value = promptText,
                            onValueChange = { promptText = it },
                            label = { Text("Describe symptoms, medication question, or lab values") },
                            placeholder = { Text("e.g., Mild tension headache since morning, no fever") },
                            minLines = 3,
                            maxLines = 6,
                            modifier = Modifier
                                .fillMaxWidth()
                                .testTag("health_prompt_input")
                        )

                        // Supplied 16 kHz <= 30 s audio AFTER text (zero ambient listening)
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            OutlinedButton(
                                onClick = {
                                    audioLauncher.launch(arrayOf("audio/wav", "audio/x-wav", "audio/*"))
                                },
                                modifier = Modifier.weight(1f)
                            ) {
                                Icon(Icons.Default.AudioFile, contentDescription = null, modifier = Modifier.size(16.dp))
                                Spacer(Modifier.size(6.dp))
                                Text(
                                    text = attachedAudioName?.let {
                                        "Audio: $it (${attachedAudioSampleRateHz} Hz, ${attachedAudioDurationMs} ms)"
                                    } ?: "Attach Supplied 16 kHz Audio <= 30 s (After Text)"
                                )
                            }
                            if (attachedAudioName != null) {
                                TextButton(
                                    onClick = {
                                        attachedAudioName = null
                                        attachedAudioSampleRateHz = null
                                        attachedAudioDurationMs = null
                                    }
                                ) {
                                    Text("Clear")
                                }
                            }
                        }

                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Text(
                                text = "Enable `<|think|>` trace (off by default for boring deterministic output)",
                                style = MaterialTheme.typography.bodySmall,
                                color = SelfwareColors.TextSecondary,
                                modifier = Modifier.weight(1f)
                            )
                            Switch(
                                checked = enableThinking,
                                onCheckedChange = { enableThinking = it },
                                modifier = Modifier.testTag("health_enable_thinking_toggle")
                            )
                        }

                        Button(
                            onClick = {
                                val activeClient = client ?: run {
                                    errorMessage = "Native substrate handle is not initialized."
                                    return@Button
                                }
                                errorMessage = null
                                statusBanner = null
                                failedUrgentEscalation = null
                                latestWipe = null
                                isBusy = true
                                val req = HealthInteractRequest(
                                    persistenceMode = persistenceMode,
                                    calibration = currentCalibration,
                                    prompt = promptText.trim(),
                                    hasImage = attachedImageName != null,
                                    imageSoftTokensCount = if (attachedImageName != null) selectedSoftTokens else null,
                                    audioSampleRateHz = attachedAudioSampleRateHz,
                                    audioDurationMs = attachedAudioDurationMs,
                                    enableThinking = enableThinking
                                )
                                scope.launch(Dispatchers.IO) {
                                    val result = runCatching { activeClient.healthInteract(req) }
                                    val refreshedRecords = runCatching { activeClient.listHealthRecords() }.getOrNull()
                                    val pendingAfter = activeClient.vaultWipedPendingReinit
                                    withContext(Dispatchers.Main) {
                                        isBusy = false
                                        onSyncWipePendingState(pendingAfter)
                                        refreshUidTx()
                                        result.onSuccess { res ->
                                            if (res.ok) {
                                                latestInteraction = res
                                                failedUrgentEscalation = null
                                                latestBurn = null
                                                statusBanner = if (res.burned) {
                                                    "Ephemeral session completed and zeroized (KV zeroized=${res.kvZeroized}, 0 B cloud egress)."
                                                } else {
                                                    "Encrypted local record ${res.recordId ?: ""} saved (0 B cloud egress)."
                                                }
                                            } else {
                                                if (res.urgentEscalation.triggered) {
                                                    failedUrgentEscalation = res.urgentEscalation
                                                }
                                                errorMessage = res.error ?: "Health assessment failed cleanly."
                                            }
                                        }.onFailure { err ->
                                            errorMessage = err.message ?: "Unable to run private health assessment."
                                        }
                                        if (refreshedRecords != null && refreshedRecords.ok) {
                                            timelineRecords = refreshedRecords.records
                                        }
                                    }
                                }
                            },
                            enabled = !isBusy && client != null && (
                                promptText.isNotBlank() ||
                                    selectedUrgency == HealthCalibrationCatalog.URGENT_WARNING_SIGNS_WIRE
                                ),
                            colors = ButtonDefaults.buttonColors(
                                containerColor = SelfwareColors.Accent,
                                contentColor = contrastContentColor(SelfwareColors.Accent)
                            ),
                            modifier = Modifier
                                .fillMaxWidth()
                                .testTag("health_submit_button")
                        ) {
                            Text("Run Local Private Assessment")
                        }
                    }

                    // 5. Latest Interaction Result & Citation-Grounded Biomedical Evidence
                    latestInteraction?.let { res ->
                        HealthCard(modifier = Modifier.testTag("health_result_card")) {
                            FlowRow(
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                                verticalArrangement = Arrangement.spacedBy(6.dp)
                            ) {
                                HonestStatusBadge(
                                    label = if (res.persistenceMode == HealthPersistenceMode.EPHEMERAL_BURN) {
                                        "EPHEMERAL BURNED"
                                    } else {
                                        "ENCRYPTED RECORD"
                                    },
                                    level = HonestStatusLevel.VERIFIED
                                )
                                HonestStatusBadge(
                                    label = res.inferenceMode.displayLabel.uppercase(Locale.US),
                                    level = if (res.inferenceMode == HealthInferenceMode.NEURAL_LIVE) {
                                        HonestStatusLevel.VERIFIED
                                    } else {
                                        HonestStatusLevel.INFO
                                    }
                                )
                                HonestStatusBadge(
                                    label = "KV ZEROIZED: ${res.kvZeroized}",
                                    level = if (res.kvZeroized) HonestStatusLevel.VERIFIED else HonestStatusLevel.NEUTRAL
                                )
                            }
                            Text(
                                text = res.responseText,
                                style = MaterialTheme.typography.bodyMedium,
                                color = SelfwareColors.TextPrimary
                            )
                            Text(
                                text = String.format(
                                    Locale.US,
                                    "Header: %s\nPrefill: %.2f tok/s · Decode: %.2f tok/s · Cloud Egress: %d B",
                                    res.canonicalHeader,
                                    res.prefillTps,
                                    res.decodeTps,
                                    res.egressCloudBytes
                                ),
                                fontFamily = FontFamily.Monospace,
                                fontSize = 11.sp,
                                color = SelfwareColors.TextMuted
                            )
                            if (res.evidenceItems.isNotEmpty()) {
                                HorizontalDivider(color = SelfwareColors.Hairline)
                                Text(
                                    text = "CITATION-GROUNDED BIOMEDICAL EVIDENCE (EDUCATIONAL ONLY)",
                                    fontFamily = FontFamily.Monospace,
                                    fontSize = 11.sp,
                                    fontWeight = FontWeight.SemiBold,
                                    color = SelfwareColors.TextMuted
                                )
                                res.evidenceItems.forEach { ev ->
                                    EvidenceItemCard(ev)
                                }
                            }
                        }
                    }

                    // 6. Deterministic Boring Historical Overview & Timeline Records
                    HealthCard {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Column(modifier = Modifier.weight(1f)) {
                                Text(
                                    text = "4. DETERMINISTIC BORING HISTORICAL OVERVIEW",
                                    fontFamily = FontFamily.Monospace,
                                    fontSize = 11.sp,
                                    fontWeight = FontWeight.SemiBold,
                                    color = SelfwareColors.TextMuted
                                )
                                Text(
                                    text = "Greedy decoding (temp=0.0, seed=42, thinking stripped) produces byte-for-byte identical overviews over remaining non-destroyed records.",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = SelfwareColors.TextSecondary
                                )
                            }
                        }

                        OutlinedButton(
                            onClick = {
                                val activeClient = client ?: return@OutlinedButton
                                errorMessage = null
                                isBusy = true
                                scope.launch(Dispatchers.IO) {
                                    val overviewRes = runCatching { activeClient.regenerateHealthOverview() }
                                    val listRes = runCatching { activeClient.listHealthRecords() }.getOrNull()
                                    withContext(Dispatchers.Main) {
                                        isBusy = false
                                        refreshUidTx()
                                        overviewRes.onSuccess { ov ->
                                            if (ov.ok) {
                                                latestOverview = ov
                                            } else {
                                                errorMessage = ov.error ?: "Failed to regenerate overview."
                                            }
                                        }.onFailure { err ->
                                            errorMessage = err.message
                                        }
                                        if (listRes != null && listRes.ok) {
                                            timelineRecords = listRes.records
                                        }
                                    }
                                }
                            },
                            enabled = !isBusy && client != null,
                            modifier = Modifier
                                .fillMaxWidth()
                                .testTag("health_regenerate_overview_button")
                        ) {
                            Icon(Icons.Default.Refresh, contentDescription = null, modifier = Modifier.size(16.dp))
                            Spacer(Modifier.size(6.dp))
                            Text("Regenerate Boring Overview")
                        }

                        latestOverview?.let { ov ->
                            Column(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .background(SelfwareColors.PanelAlt, RoundedCornerShape(8.dp))
                                    .padding(12.dp)
                                    .testTag("health_overview_card"),
                                verticalArrangement = Arrangement.spacedBy(6.dp)
                            ) {
                                Text(
                                    text = ov.overviewText,
                                    style = MaterialTheme.typography.bodySmall,
                                    color = SelfwareColors.TextPrimary
                                )
                                Text(
                                    text = String.format(
                                        Locale.US,
                                        "Mode: %s · Records: %d · Latency: %.2f ms · Prefill: %.2f tok/s · Decode: %.2f tok/s\nSHA-256: %s",
                                        ov.inferenceMode.wireValue,
                                        ov.recordIdsIncluded.size,
                                        ov.latencyMs,
                                        ov.prefillTps,
                                        ov.decodeTps,
                                        ov.canonicalInputSha256
                                    ),
                                    fontFamily = FontFamily.Monospace,
                                    fontSize = 10.sp,
                                    color = SelfwareColors.TextMuted
                                )
                                ov.evidenceItems.forEach { ev ->
                                    EvidenceItemCard(ev)
                                }
                            }
                        }

                        if (timelineRecords.isNotEmpty()) {
                            HorizontalDivider(color = SelfwareColors.Hairline)
                            Text(
                                text = "ENCRYPTED LOCAL TIMELINE (${timelineRecords.size} RECORDS)",
                                fontFamily = FontFamily.Monospace,
                                fontSize = 11.sp,
                                color = SelfwareColors.TextMuted
                            )
                            timelineRecords.forEach { rec ->
                                Column(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .background(SelfwareColors.PanelAlt, RoundedCornerShape(8.dp))
                                        .padding(10.dp),
                                    verticalArrangement = Arrangement.spacedBy(4.dp)
                                ) {
                                    Row(
                                        modifier = Modifier.fillMaxWidth(),
                                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                                        verticalAlignment = Alignment.CenterVertically
                                    ) {
                                        Text(
                                            text = "${rec.recordId} (seq ${rec.seq})",
                                            fontFamily = FontFamily.Monospace,
                                            fontSize = 11.sp,
                                            fontWeight = FontWeight.SemiBold,
                                            color = SelfwareColors.TextPrimary,
                                            modifier = Modifier.weight(1f)
                                        )
                                        IconButton(
                                            onClick = {
                                                val activeClient = client ?: return@IconButton
                                                errorMessage = null
                                                isBusy = true
                                                scope.launch(Dispatchers.IO) {
                                                    val del = runCatching { activeClient.deleteHealthRecord(rec.recordId) }
                                                    val list = runCatching { activeClient.listHealthRecords() }.getOrNull()
                                                    withContext(Dispatchers.Main) {
                                                        isBusy = false
                                                        del.onSuccess { d ->
                                                            if (!d.ok) {
                                                                errorMessage = d.error ?: "Delete failed."
                                                            } else {
                                                                statusBanner = "Deleted ${rec.recordId}; ${d.remainingCount} remaining."
                                                            }
                                                        }.onFailure { errorMessage = it.message }
                                                        if (list != null && list.ok) {
                                                            timelineRecords = list.records
                                                        }
                                                    }
                                                }
                                            },
                                            modifier = Modifier.testTag("health_delete_record_${rec.recordId}")
                                        ) {
                                            Icon(
                                                imageVector = Icons.Default.DeleteOutline,
                                                contentDescription = "Delete record ${rec.recordId}",
                                                tint = HonestStatusLevel.BLOCKED.textColor()
                                            )
                                        }
                                    }
                                    Text(
                                        text = rec.promptSummary,
                                        style = MaterialTheme.typography.bodySmall,
                                        color = SelfwareColors.TextSecondary
                                    )
                                }
                            }
                        }
                    }

                    // 7. Prominent 1-Action Evidence Destruction (Burn & Cryptographic Panic-Wipe)
                    HealthCard(
                        borderColor = SelfwareColors.StatusBlocked.copy(alpha = 0.55f)
                    ) {
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Icon(
                                imageVector = Icons.Default.Shield,
                                contentDescription = null,
                                tint = HonestStatusLevel.BLOCKED.textColor(),
                                modifier = Modifier.size(18.dp)
                            )
                            Text(
                                text = "5. 1-ACTION EVIDENCE DESTRUCTION",
                                fontFamily = FontFamily.Monospace,
                                fontSize = 11.sp,
                                fontWeight = FontWeight.Bold,
                                color = HonestStatusLevel.BLOCKED.textColor()
                            )
                        }
                        Text(
                            text = "Burn Session clears active RAM, calibration chips, and KV cache while keeping encrypted timeline entries. Cryptographic Panic-Wipe destroys all encrypted health records, snapshots, KV buffers, and your Android StrongBox/Keystore vault key.",
                            style = MaterialTheme.typography.bodySmall,
                            color = SelfwareColors.TextSecondary
                        )

                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(10.dp)
                        ) {
                            OutlinedButton(
                                onClick = {
                                    val activeClient = client ?: return@OutlinedButton
                                    errorMessage = null
                                    isBusy = true
                                    scope.launch(Dispatchers.IO) {
                                        val burnRes = runCatching { activeClient.burnEphemeralHealth() }
                                        runCatching { activeClient.burnConfidantSession(burnNow = true) }
                                        withContext(Dispatchers.Main) {
                                            isBusy = false
                                            refreshUidTx()
                                            burnRes.onSuccess { b ->
                                                if (b.ok) {
                                                    latestBurn = b
                                                    latestInteraction = null
                                                    failedUrgentEscalation = null
                                                    calcResult = null
                                                    promptText = ""
                                                    attachedImageName = null
                                                    attachedAudioName = null
                                                    attachedAudioSampleRateHz = null
                                                    attachedAudioDurationMs = null
                                                    skippedAll = false
                                                    selectedAgeGroup = null
                                                    selectedPhysio = null
                                                    selectedGoals = emptySet()
                                                    selectedUrgency = null
                                                    selectedBaseline = emptySet()
                                                    statusBanner = "Ephemeral interaction burned (kv_zeroized=${b.kvZeroized}, vault_entries_remaining=${b.vaultEntriesRemaining})."
                                                } else {
                                                    errorMessage = b.error ?: "Burn failed."
                                                }
                                            }.onFailure { errorMessage = it.message }
                                        }
                                    }
                                },
                                enabled = !isBusy && client != null,
                                modifier = Modifier
                                    .weight(1f)
                                    .testTag("health_burn_button")
                            ) {
                                Icon(Icons.Default.LocalFireDepartment, contentDescription = null, modifier = Modifier.size(16.dp))
                                Spacer(Modifier.size(4.dp))
                                Text("Burn Session")
                            }

                            Button(
                                onClick = { showWipeConfirmDialog = true },
                                enabled = !isBusy && client != null,
                                colors = ButtonDefaults.buttonColors(
                                    containerColor = SelfwareColors.StatusBlocked,
                                    contentColor = contrastContentColor(SelfwareColors.StatusBlocked)
                                ),
                                modifier = Modifier
                                    .weight(1f)
                                    .testTag("health_wipe_all_button")
                            ) {
                                Icon(Icons.Default.DeleteForever, contentDescription = null, modifier = Modifier.size(16.dp))
                                Spacer(Modifier.size(4.dp))
                                Text("Panic-Wipe All")
                            }
                        }

                        latestBurn?.let { b ->
                            Text(
                                text = "Burn receipt: burned=${b.burned}, kv_zeroized=${b.kvZeroized}, remaining_timeline=${b.vaultEntriesRemaining}",
                                fontFamily = FontFamily.Monospace,
                                fontSize = 11.sp,
                                color = HonestStatusLevel.VERIFIED.textColor()
                            )
                        }

                        latestWipe?.let { w ->
                            val wipeVerifiedComplete =
                                w.ok && w.keystoreVerifiedEmpty && w.residualArtifacts == 0 && w.isCompleteVerifiedErasure
                            val keyNeedsReprovision = wipePendingReinit || (client?.vaultWipedPendingReinit == true)
                            val panelBorderColor = if (wipeVerifiedComplete) {
                                HonestStatusLevel.VERIFIED.color().copy(alpha = 0.55f)
                            } else {
                                HonestStatusLevel.BLOCKED.color().copy(alpha = 0.75f)
                            }
                            Column(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .background(SelfwareColors.PanelAlt, RoundedCornerShape(8.dp))
                                    .border(1.dp, panelBorderColor, RoundedCornerShape(8.dp))
                                    .padding(10.dp)
                                    .testTag("health_wipe_receipt"),
                                verticalArrangement = Arrangement.spacedBy(4.dp)
                            ) {
                                if (wipeVerifiedComplete) {
                                    Text(
                                        text = "Cryptographic Wipe Complete · files_wiped=${w.filesWiped} · key_zeroized=${w.keyZeroized} · kv_zeroized=${w.kvZeroized} · strongbox_deleted=${w.platformKeyDeleted} · keystore_empty=${w.keystoreVerifiedEmpty} · residual=${w.residualArtifacts}",
                                        fontFamily = FontFamily.Monospace,
                                        fontSize = 11.sp,
                                        fontWeight = FontWeight.SemiBold,
                                        color = HonestStatusLevel.VERIFIED.textColor(),
                                        modifier = Modifier.testTag("health_wipe_verified_banner")
                                    )
                                } else {
                                    Text(
                                        text = w.failureBannerTitle,
                                        fontFamily = FontFamily.Monospace,
                                        fontSize = 11.sp,
                                        fontWeight = FontWeight.Bold,
                                        color = HonestStatusLevel.BLOCKED.textColor(),
                                        modifier = Modifier.testTag("health_wipe_failure_banner")
                                    )
                                    Text(
                                        text = "ok=${w.ok} · files_wiped=${w.filesWiped} · key_zeroized=${w.keyZeroized} · keystore_empty=${w.keystoreVerifiedEmpty} · residual_artifacts=${w.residualArtifacts}",
                                        fontFamily = FontFamily.Monospace,
                                        fontSize = 10.sp,
                                        color = HonestStatusLevel.PARTIAL.textColor()
                                    )
                                }
                                Text(
                                    text = w.offlinePqKeyNotice,
                                    style = MaterialTheme.typography.bodySmall,
                                    color = SelfwareColors.TextSecondary
                                )
                                if (keyNeedsReprovision) {
                                    OutlinedButton(
                                        onClick = {
                                            errorMessage = null
                                            scope.launch(Dispatchers.IO) {
                                                val reinitClient = onRequestReinitAfterWipe()
                                                withContext(Dispatchers.Main) {
                                                    if (reinitClient != null) {
                                                        val postReinitLedger = witnessedHealthLedger
                                                        val verifiedZeroAfterReinit = airGapHardLock &&
                                                            postReinitLedger != null &&
                                                            postReinitLedger.isAuthoritativeMeasuredZeroCloud &&
                                                            reinitClient.currentPostLockUidTxDelta() == 0L
                                                        val egressSummary = if (verifiedZeroAfterReinit) {
                                                            "measured 0 B cloud egress"
                                                        } else {
                                                            "egress unmeasured pending witness"
                                                        }
                                                        statusBanner =
                                                            "Fresh vault key provisioned (${reinitClient.honestKeyProvenanceLabel} · $egressSummary)."
                                                        refreshCapabilityAndRecords(reinitClient)
                                                    } else {
                                                        errorMessage = "Unable to provision fresh hardware vault key."
                                                    }
                                                }
                                            }
                                        },
                                        modifier = Modifier
                                            .fillMaxWidth()
                                            .testTag("health_provision_fresh_key_button")
                                    ) {
                                        Text("Provision Fresh Hardware Vault Key")
                                    }
                                } else if (wipeVerifiedComplete) {
                                    Text(
                                        text = "Fresh hardware vault key active · ready for encrypted timeline or PQ restore.",
                                        fontFamily = FontFamily.Monospace,
                                        fontSize = 10.sp,
                                        color = HonestStatusLevel.VERIFIED.textColor(),
                                        modifier = Modifier.testTag("health_fresh_key_active_label")
                                    )
                                }
                            }
                        }
                    }

                    // 8. Dual-Custody Offline Post-Quantum Recovery Key (Export / Restore, 0 B Cloud Escrow)
                    HealthCard {
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Icon(
                                imageVector = Icons.Default.Key,
                                contentDescription = null,
                                tint = SelfwareColors.Accent,
                                modifier = Modifier.size(18.dp)
                            )
                            Text(
                                text = "6. DUAL-CUSTODY OFFLINE PQ RECOVERY KEY",
                                fontFamily = FontFamily.Monospace,
                                fontSize = 11.sp,
                                fontWeight = FontWeight.SemiBold,
                                color = SelfwareColors.TextMuted
                            )
                        }
                        Text(
                            text = "Optional offline Post-Quantum Recovery Key (${HealthCalibrationCatalog.PQ_PROVIDER_PREFIX}, ml-kem-768+ml-dsa-65-ready) with 0 B cloud escrow. Requires >= 64 hex chars.",
                            style = MaterialTheme.typography.bodySmall,
                            color = SelfwareColors.TextSecondary
                        )

                        OutlinedTextField(
                            value = recoveryKeyHex,
                            onValueChange = { recoveryKeyHex = it },
                            label = { Text("Offline PQ Recovery Key (64+ hex chars)") },
                            singleLine = true,
                            modifier = Modifier
                                .fillMaxWidth()
                                .testTag("health_pq_key_input")
                        )

                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(8.dp)
                        ) {
                            OutlinedButton(
                                onClick = {
                                    val bytes = ByteArray(32)
                                    SecureRandom().nextBytes(bytes)
                                    recoveryKeyHex = bytes.joinToString("") { b -> "%02x".format(b) }
                                },
                                modifier = Modifier.weight(1f)
                            ) {
                                Text("Generate 256-bit Key")
                            }
                            OutlinedButton(
                                onClick = {
                                    val activeClient = client ?: return@OutlinedButton
                                    errorMessage = null
                                    val validatedKey = runCatching {
                                        MultimodalAttachmentValidator.validateRecoveryKeyHex(recoveryKeyHex)
                                    }.getOrElse {
                                        errorMessage = it.message
                                        return@OutlinedButton
                                    }
                                    isBusy = true
                                    scope.launch(Dispatchers.IO) {
                                        val exportRes = runCatching { activeClient.exportHealthSnapshot(validatedKey) }
                                        withContext(Dispatchers.Main) {
                                            isBusy = false
                                            refreshUidTx()
                                            exportRes.onSuccess { exp ->
                                                if (exp.ok) {
                                                    latestExport = exp
                                                    snapshotPayload = exp.snapshot
                                                    statusBanner = "Exported ${exp.recordCount} record(s) offline (${exp.providerDescriptor}, cloud_escrow=${exp.cloudEscrow})."
                                                } else {
                                                    errorMessage = exp.error ?: "Snapshot export failed."
                                                }
                                            }.onFailure { errorMessage = it.message }
                                        }
                                    }
                                },
                                enabled = !isBusy && client != null,
                                modifier = Modifier
                                    .weight(1f)
                                    .testTag("health_pq_export_button")
                            ) {
                                Text("Export Snapshot")
                            }
                        }

                        OutlinedTextField(
                            value = snapshotPayload,
                            onValueChange = { snapshotPayload = it },
                            label = { Text("Sealed Offline Snapshot (SWPQ1:...)") },
                            minLines = 2,
                            maxLines = 4,
                            modifier = Modifier
                                .fillMaxWidth()
                                .testTag("health_pq_snapshot_input")
                        )

                        OutlinedButton(
                            onClick = {
                                val activeClient = client ?: return@OutlinedButton
                                errorMessage = null
                                val validatedKey = runCatching {
                                    MultimodalAttachmentValidator.validateRecoveryKeyHex(recoveryKeyHex)
                                }.getOrElse {
                                    errorMessage = it.message
                                    return@OutlinedButton
                                }
                                isBusy = true
                                scope.launch(Dispatchers.IO) {
                                    val restoreRes = runCatching {
                                        activeClient.restoreHealthSnapshot(snapshotPayload.trim(), validatedKey)
                                    }
                                    val listRes = runCatching { activeClient.listHealthRecords() }.getOrNull()
                                    val pendingAfter = activeClient.vaultWipedPendingReinit
                                    withContext(Dispatchers.Main) {
                                        isBusy = false
                                        onSyncWipePendingState(pendingAfter)
                                        refreshUidTx()
                                        restoreRes.onSuccess { rst ->
                                            if (rst.ok) {
                                                latestRestore = rst
                                                statusBanner = "Restored ${rst.restoredCount} record(s) offline (SHA-256: ${rst.canonicalInputSha256.take(16)}...)."
                                            } else {
                                                errorMessage = rst.error ?: "Snapshot restore failed."
                                            }
                                        }.onFailure { errorMessage = it.message }
                                        if (listRes != null && listRes.ok) {
                                            timelineRecords = listRes.records
                                        }
                                    }
                                }
                            },
                            enabled = !isBusy && client != null && snapshotPayload.isNotBlank(),
                            modifier = Modifier
                                .fillMaxWidth()
                                .testTag("health_pq_restore_button")
                        ) {
                            Text("Restore Offline Snapshot")
                        }

                        latestExport?.let { exp ->
                            Text(
                                text = "Provider: ${exp.providerDescriptor} · cloud_escrow=${exp.cloudEscrow} · records=${exp.recordCount}",
                                fontFamily = FontFamily.Monospace,
                                fontSize = 10.sp,
                                color = SelfwareColors.TextMuted
                            )
                        }
                        latestRestore?.let { rst ->
                            Text(
                                text = "Restored: ${rst.restoredCount} · canonical_sha256=${rst.canonicalInputSha256}",
                                fontFamily = FontFamily.Monospace,
                                fontSize = 10.sp,
                                color = SelfwareColors.TextMuted
                            )
                        }
                    }

                    // 9. Collapsible Deterministic Clinical Calculators (Compiled Rust Math, 0 B Cloud)
                    HealthCard(modifier = Modifier.testTag("health_clinical_math_card")) {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clickable { calcExpanded = !calcExpanded }
                                .testTag("health_clinical_math_toggle"),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Column(modifier = Modifier.weight(1f)) {
                                Text(
                                    text = "Deterministic Clinical Calculators",
                                    style = MaterialTheme.typography.titleSmall,
                                    fontWeight = FontWeight.SemiBold,
                                    color = SelfwareColors.TextPrimary
                                )
                                Text(
                                    text = "Compiled Rust math (never LLM-generated) · Pediatric fever & polypharmacy lockout",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = SelfwareColors.TextSecondary
                                )
                            }
                            HonestStatusBadge(
                                label = if (calcExpanded) "HIDE" else "OPEN",
                                level = HonestStatusLevel.INFO
                            )
                        }

                        if (calcExpanded) {
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.spacedBy(8.dp)
                            ) {
                                OutlinedTextField(
                                    value = pedWeightKg,
                                    onValueChange = { pedWeightKg = it },
                                    label = { Text("Weight (kg)") },
                                    singleLine = true,
                                    modifier = Modifier
                                        .weight(1f)
                                        .testTag("health_calc_weight_input")
                                )
                                OutlinedTextField(
                                    value = pedAgeMonths,
                                    onValueChange = { pedAgeMonths = it },
                                    label = { Text("Age (months)") },
                                    singleLine = true,
                                    modifier = Modifier
                                        .weight(1f)
                                        .testTag("health_calc_age_input")
                                )
                            }
                            FlowRow(
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                                verticalArrangement = Arrangement.spacedBy(6.dp)
                            ) {
                                listOf("acetaminophen", "ibuprofen").forEach { med ->
                                    FilterChip(
                                        selected = pedMed == med,
                                        onClick = { pedMed = med },
                                        label = { Text(med) }
                                    )
                                }
                            }
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.spacedBy(8.dp)
                            ) {
                                OutlinedButton(
                                    onClick = {
                                        val activeClient = client ?: return@OutlinedButton
                                        val validated = PediatricFeverInputValidator.validate(
                                            weightText = pedWeightKg,
                                            ageText = pedAgeMonths
                                        )
                                        val parsed = validated.getOrNull()
                                        if (parsed == null) {
                                            calcResult = null
                                            errorMessage = validated.exceptionOrNull()?.message
                                                ?: "Enter a valid positive weight (kg) and whole-number age (months)."
                                            return@OutlinedButton
                                        }
                                        errorMessage = null
                                        val (w, a) = parsed
                                        scope.launch(Dispatchers.IO) {
                                            val res = runCatching {
                                                activeClient.calculatePediatricFeverGuidance(
                                                    weightKg = w,
                                                    ageMonths = a,
                                                    medication = pedMed
                                                )
                                            }
                                            withContext(Dispatchers.Main) {
                                                res.onSuccess { calcResult = it }
                                                    .onFailure {
                                                        calcResult = null
                                                        errorMessage = it.message
                                                    }
                                            }
                                        }
                                    },
                                    enabled = client != null,
                                    modifier = Modifier
                                        .weight(1f)
                                        .testTag("health_calc_pediatric_button")
                                ) {
                                    Text("Pediatric Fever Ref", fontSize = 11.sp)
                                }
                                OutlinedButton(
                                    onClick = {
                                        val activeClient = client ?: return@OutlinedButton
                                        val nowS = System.currentTimeMillis() / 1000L
                                        errorMessage = null
                                        scope.launch(Dispatchers.IO) {
                                            val res = runCatching {
                                                activeClient.calculatePolypharmacyLockout(
                                                    regimenEvents = listOf("levothyroxine" to (nowS - 3600L)),
                                                    candidateMed = "calcium_carbonate",
                                                    nowEpochS = nowS
                                                )
                                            }
                                            withContext(Dispatchers.Main) {
                                                res.onSuccess { calcResult = it }
                                                    .onFailure {
                                                        calcResult = null
                                                        errorMessage = it.message
                                                    }
                                            }
                                        }
                                    },
                                    enabled = client != null,
                                    modifier = Modifier
                                        .weight(1f)
                                        .testTag("health_calc_polypharmacy_button")
                                ) {
                                    Text("Check Ca/T4 Lockout", fontSize = 11.sp)
                                }
                            }

                            calcResult?.let { cr ->
                                Column(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .background(SelfwareColors.PanelAlt, RoundedCornerShape(8.dp))
                                        .padding(10.dp)
                                        .testTag("health_clinical_math_result"),
                                    verticalArrangement = Arrangement.spacedBy(4.dp)
                                ) {
                                    FlowRow(
                                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                                        verticalArrangement = Arrangement.spacedBy(4.dp)
                                    ) {
                                        HonestStatusBadge(
                                            label = if (cr.ok) "COMPILED MATH OK" else "CLINICAL SAFETY GUARD",
                                            level = if (cr.ok) HonestStatusLevel.VERIFIED else HonestStatusLevel.BLOCKED
                                        )
                                        if (cr.locked) {
                                            HonestStatusBadge(
                                                label = "LOCKOUT ${cr.lockoutRemainingMin} MIN",
                                                level = HonestStatusLevel.PARTIAL
                                            )
                                        }
                                    }
                                    cr.referenceRangeMg?.let { (lo, hi) ->
                                        Text(
                                            text = String.format(
                                                Locale.US,
                                                "Reference range: %.1f – %.1f mg (interval %d min)",
                                                lo,
                                                hi,
                                                cr.intervalMin ?: 0L
                                            ),
                                            fontFamily = FontFamily.Monospace,
                                            fontSize = 11.sp,
                                            color = SelfwareColors.TextPrimary
                                        )
                                    }
                                    Text(
                                        text = cr.summary.ifBlank { cr.error ?: "" },
                                        style = MaterialTheme.typography.bodySmall,
                                        color = SelfwareColors.TextPrimary
                                    )
                                    if (cr.haiDefDisclaimer.isNotBlank()) {
                                        Text(
                                            text = cr.haiDefDisclaimer,
                                            style = MaterialTheme.typography.bodySmall,
                                            color = SelfwareColors.TextMuted
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    if (showWipeConfirmDialog) {
        AlertDialog(
            onDismissRequest = { showWipeConfirmDialog = false },
            containerColor = SelfwareColors.Panel,
            title = {
                Text(
                    text = "Cryptographic Panic-Wipe?",
                    color = SelfwareColors.TextPrimary,
                    fontWeight = FontWeight.Bold
                )
            },
            text = {
                Text(
                    text = "This permanently overwrites and deletes all encrypted local health records, clears active memory/KV cache, and deletes the Android StrongBox/Keystore wrapping key. Any offline PQ snapshot without your recovery key becomes permanently unrecoverable.",
                    color = SelfwareColors.TextSecondary,
                    style = MaterialTheme.typography.bodySmall
                )
            },
            confirmButton = {
                Button(
                    onClick = {
                        showWipeConfirmDialog = false
                        val activeClient = client ?: return@Button
                        errorMessage = null
                        isBusy = true
                        scope.launch {
                            val wipeRes = executeFailClosedHealthVaultWipe(
                                activeClient = activeClient,
                                biometricGate = biometricGate
                            )
                            isBusy = false
                            refreshUidTx()
                            wipeRes.onSuccess { w ->
                                latestWipe = w
                                if (!w.biometricVerified && !w.ok) {
                                    errorMessage = w.failureBannerTitle
                                    return@onSuccess
                                }
                                val wipeVerifiedComplete =
                                    w.ok && w.keystoreVerifiedEmpty && w.residualArtifacts == 0 && w.isCompleteVerifiedErasure
                                if (w.keyZeroized || wipeVerifiedComplete) {
                                    latestInteraction = null
                                    failedUrgentEscalation = null
                                    latestBurn = null
                                    latestOverview = null
                                    calcResult = null
                                    timelineRecords = emptyList()
                                    promptText = ""
                                    attachedImageName = null
                                    attachedAudioName = null
                                    attachedAudioSampleRateHz = null
                                    attachedAudioDurationMs = null
                                    skippedAll = false
                                    selectedAgeGroup = null
                                    selectedPhysio = null
                                    selectedGoals = emptySet()
                                    selectedUrgency = null
                                    selectedBaseline = emptySet()
                                    recoveryKeyHex = ""
                                    snapshotPayload = ""
                                    latestExport = null
                                    latestRestore = null
                                    persistenceMode = HealthPersistenceMode.EPHEMERAL_BURN
                                }
                                if (wipeVerifiedComplete) {
                                    statusBanner = "Cryptographic Panic-Wipe complete (0 B cloud egress)."
                                    onWipeCompleted()
                                } else {
                                    statusBanner = null
                                    onSyncWipePendingState(activeClient.vaultWipedPendingReinit)
                                    errorMessage = w.failureBannerTitle
                                }
                            }.onFailure {
                                errorMessage = it.message ?: "Wipe Incomplete: Cryptographic Erasure Verification Failed"
                            }
                        }
                    },
                    colors = ButtonDefaults.buttonColors(
                        containerColor = SelfwareColors.StatusBlocked,
                        contentColor = contrastContentColor(SelfwareColors.StatusBlocked)
                    ),
                    modifier = Modifier.testTag("health_wipe_confirm_button")
                ) {
                    Text("Confirm Wipe All")
                }
            },
            dismissButton = {
                TextButton(onClick = { showWipeConfirmDialog = false }) {
                    Text("Cancel")
                }
            },
            modifier = Modifier.testTag("health_wipe_confirm_dialog")
        )
    }
}

@Composable
private fun HealthCard(
    modifier: Modifier = Modifier,
    borderColor: androidx.compose.ui.graphics.Color? = null,
    content: @Composable () -> Unit
) {
    Card(
        colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
        border = BorderStroke(1.dp, borderColor ?: SelfwareColors.Hairline),
        shape = RoundedCornerShape(12.dp),
        modifier = modifier.fillMaxWidth()
    ) {
        Column(
            modifier = Modifier.padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            content()
        }
    }
}

@Composable
private fun HealthAlertBox(
    text: String,
    level: HonestStatusLevel,
    modifier: Modifier = Modifier
) {
    val border = level.color()
    val ink = level.textColor()
    Card(
        colors = CardDefaults.cardColors(
            containerColor = border.copy(alpha = if (SelfwareColors.IsDark) 0.14f else 0.06f)
        ),
        border = BorderStroke(1.dp, border.copy(alpha = 0.55f)),
        shape = RoundedCornerShape(10.dp),
        modifier = modifier.fillMaxWidth()
    ) {
        Text(
            text = text,
            style = MaterialTheme.typography.bodySmall,
            color = ink,
            modifier = Modifier.padding(12.dp)
        )
    }
}

@Composable
private fun PersistenceModeChoiceCard(
    mode: HealthPersistenceMode,
    selected: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier
) {
    val borderColor = if (selected) SelfwareColors.Accent else SelfwareColors.Hairline
    val bgColor = if (selected) {
        SelfwareColors.Accent.copy(alpha = if (SelfwareColors.IsDark) 0.14f else 0.07f)
    } else {
        SelfwareColors.PanelAlt
    }
    Card(
        colors = CardDefaults.cardColors(containerColor = bgColor),
        border = BorderStroke(if (selected) 1.5.dp else 1.dp, borderColor),
        shape = RoundedCornerShape(10.dp),
        modifier = modifier
            .fillMaxWidth()
            .clickable(onClick = onClick)
    ) {
        Column(
            modifier = Modifier.padding(12.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp)
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Text(
                    text = mode.displayTitle,
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.SemiBold,
                    color = SelfwareColors.TextPrimary
                )
                HonestStatusBadge(
                    label = if (selected) "SELECTED" else "TAP TO USE",
                    level = if (selected) HonestStatusLevel.VERIFIED else HonestStatusLevel.NEUTRAL
                )
            }
            Text(
                text = mode.subtitle,
                style = MaterialTheme.typography.bodySmall,
                color = SelfwareColors.TextSecondary
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun SingleSelectCalibrationGroup(
    title: String,
    options: List<HealthCalibrationCatalog.ChipOption>,
    selectedWire: String?,
    onSelect: (String?) -> Unit,
    tagPrefix: String
) {
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(
            text = title,
            style = MaterialTheme.typography.labelLarge,
            fontWeight = FontWeight.SemiBold,
            color = SelfwareColors.TextPrimary
        )
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp)
        ) {
            options.forEach { opt ->
                val isSelected = selectedWire == opt.wireValue
                FilterChip(
                    selected = isSelected,
                    onClick = { onSelect(if (isSelected) null else opt.wireValue) },
                    label = { Text(opt.label, fontSize = 12.sp) },
                    colors = FilterChipDefaults.filterChipColors(
                        selectedContainerColor = SelfwareColors.Accent.copy(alpha = 0.16f),
                        selectedLabelColor = accessibleAccentInk(
                            SelfwareColors.Accent,
                            SelfwareColors.Panel,
                            SelfwareColors.IsDark
                        )
                    ),
                    modifier = Modifier.testTag("${tagPrefix}_${opt.wireValue}")
                )
            }
            FilterChip(
                selected = selectedWire == null,
                onClick = { onSelect(null) },
                label = { Text("Skip", fontSize = 12.sp) },
                modifier = Modifier.testTag("${tagPrefix}_skip")
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun MultiSelectCalibrationGroup(
    title: String,
    options: List<HealthCalibrationCatalog.ChipOption>,
    selectedWires: Set<String>,
    onToggle: (String) -> Unit,
    onSkip: () -> Unit,
    tagPrefix: String
) {
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(
            text = title,
            style = MaterialTheme.typography.labelLarge,
            fontWeight = FontWeight.SemiBold,
            color = SelfwareColors.TextPrimary
        )
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp)
        ) {
            options.forEach { opt ->
                val isSelected = opt.wireValue in selectedWires
                FilterChip(
                    selected = isSelected,
                    onClick = { onToggle(opt.wireValue) },
                    label = { Text(opt.label, fontSize = 12.sp) },
                    colors = FilterChipDefaults.filterChipColors(
                        selectedContainerColor = SelfwareColors.Accent.copy(alpha = 0.16f),
                        selectedLabelColor = accessibleAccentInk(
                            SelfwareColors.Accent,
                            SelfwareColors.Panel,
                            SelfwareColors.IsDark
                        )
                    ),
                    modifier = Modifier.testTag("${tagPrefix}_${opt.wireValue}")
                )
            }
            FilterChip(
                selected = selectedWires.isEmpty(),
                onClick = onSkip,
                label = { Text("Skip", fontSize = 12.sp) },
                modifier = Modifier.testTag("${tagPrefix}_skip")
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun EvidenceItemCard(item: BiomedicalEvidenceItem) {
    val level = when (item.regulatoryStatus) {
        EvidenceRegulatoryStatus.FDA_APPROVED -> HonestStatusLevel.VERIFIED
        EvidenceRegulatoryStatus.CLINICAL_TRIAL_PHASE -> HonestStatusLevel.INFO
        EvidenceRegulatoryStatus.PRECLINICAL_ONLY -> HonestStatusLevel.PARTIAL
        EvidenceRegulatoryStatus.UNVERIFIED -> HonestStatusLevel.NEUTRAL
    }
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(SelfwareColors.PanelAlt, RoundedCornerShape(8.dp))
            .padding(10.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp)
    ) {
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp)
        ) {
            HonestStatusBadge(item.regulatoryStatus.displayBadge, level)
            item.pmid?.let { HonestStatusBadge(it, HonestStatusLevel.INFO) }
            item.nctId?.let { HonestStatusBadge(it, HonestStatusLevel.INFO) }
        }
        Text(
            text = item.claim,
            style = MaterialTheme.typography.bodySmall,
            fontWeight = FontWeight.SemiBold,
            color = SelfwareColors.TextPrimary
        )
        item.guidelineCitation?.let { guide ->
            Text(
                text = "Guideline: $guide",
                fontFamily = FontFamily.Monospace,
                fontSize = 10.sp,
                color = SelfwareColors.TextSecondary
            )
        }
        Text(
            text = item.educationalDiscussionNote,
            style = MaterialTheme.typography.bodySmall,
            color = SelfwareColors.TextSecondary
        )
    }
}

internal object PediatricFeverInputValidator {
    fun validate(weightText: String, ageText: String): Result<Pair<Double, Int>> {
        val trimmedWeight = weightText.trim()
        val lowerWeight = trimmedWeight.lowercase(Locale.US)
        if (trimmedWeight.isEmpty()
            || trimmedWeight.contains(',')
            || lowerWeight.startsWith("0x")
            || lowerWeight.startsWith("+0x")
            || lowerWeight.startsWith("-0x")
        ) {
            return Result.failure(
                IllegalArgumentException("Enter a valid positive weight in kg (e.g., 14.0).")
            )
        }
        val weight = trimmedWeight.toDoubleOrNull()
        if (weight == null || !weight.isFinite() || weight <= 0.0) {
            return Result.failure(
                IllegalArgumentException("Enter a valid positive weight in kg (e.g., 14.0).")
            )
        }

        val trimmedAge = ageText.trim()
        if (trimmedAge.isEmpty() || !trimmedAge.all { it in '0'..'9' }) {
            return Result.failure(
                IllegalArgumentException("Enter a valid whole-number age in months (e.g., 36).")
            )
        }
        val ageMonths = trimmedAge.toIntOrNull()
        if (ageMonths == null || ageMonths < 0 || ageMonths > 65535) {
            return Result.failure(
                IllegalArgumentException("Enter a valid whole-number age in months (e.g., 36).")
            )
        }
        return Result.success(weight to ageMonths)
    }
}

/**
 * Fail-closed caller gate for [SelfwareSubstrateClient.wipeAllHealthRecords] (`M8`).
 *
 * `requireBiometricVerification` is ALWAYS `true`: a `null` [biometricGate], unavailable hardware sensor,
 * user cancellation, or failed `BiometricPrompt` refuses the wipe fail-closed without touching the vault.
 */
internal suspend fun executeFailClosedHealthVaultWipe(
    activeClient: SelfwareSubstrateClient?,
    biometricGate: BiometricGateAuthenticating?
): Result<HealthWipeResult> {
    if (biometricGate == null) {
        val failureDetail = "Class 3 Biometric Authentication Required (hardware biometric gate unavailable)"
        return Result.success(
            HealthWipeResult(
                ok = false,
                filesWiped = 0,
                keyZeroized = false,
                kvZeroized = false,
                requiresPlatformKeyDelete = true,
                offlinePqKeyNotice = "Vault untouched: null biometric gate refused unauthenticated wipe (M8 fail-closed).",
                egressCloudBytes = 0L,
                platformKeyDeleted = false,
                keystoreVerifiedEmpty = false,
                residualArtifacts = -1,
                failedSubsystems = listOf(failureDetail),
                biometricVerified = false,
                error = "Wipe Blocked: $failureDetail"
            )
        )
    }

    val challengeBytes = ByteArray(16).also { SecureRandom().nextBytes(it) }
    val challengeHex = challengeBytes.joinToString("") { "%02x".format(it) }
    val authResult = runCatching {
        biometricGate.authenticate(
            nonce = challengeHex,
            intentSummary = "whole_vault_cryptographic_wipe",
            title = "Confirm Cryptographic Vault Wipe",
            subtitle = "Permanent erasure of encrypted vault records and StrongBox/Keystore keys"
        )
    }.getOrElse { err ->
        BiometricGateResult.Failed(
            err.message ?: "Class 3 biometric authentication failed."
        )
    }

    if (authResult !is BiometricGateResult.Approved) {
        val failureDetail = when (authResult) {
            is BiometricGateResult.Cancelled -> authResult.reason
            is BiometricGateResult.Failed -> authResult.message
            is BiometricGateResult.Approved -> ""
        }.ifBlank { "Class 3 Biometric Authentication Required" }
        return Result.success(
            HealthWipeResult(
                ok = false,
                filesWiped = 0,
                keyZeroized = false,
                kvZeroized = false,
                requiresPlatformKeyDelete = true,
                offlinePqKeyNotice = "Vault untouched: Class 3 biometric authentication was not completed.",
                egressCloudBytes = 0L,
                platformKeyDeleted = false,
                keystoreVerifiedEmpty = false,
                residualArtifacts = -1,
                failedSubsystems = listOf(failureDetail),
                biometricVerified = false,
                error = "Wipe Blocked: $failureDetail"
            )
        )
    }

    if (activeClient == null) {
        val failureDetail = "Active substrate client unavailable"
        return Result.success(
            HealthWipeResult(
                ok = false,
                filesWiped = 0,
                keyZeroized = false,
                kvZeroized = false,
                requiresPlatformKeyDelete = true,
                offlinePqKeyNotice = "Vault untouched: no active substrate client bound.",
                egressCloudBytes = 0L,
                platformKeyDeleted = false,
                keystoreVerifiedEmpty = false,
                residualArtifacts = -1,
                failedSubsystems = listOf(failureDetail),
                biometricVerified = false,
                error = "Wipe Blocked: $failureDetail"
            )
        )
    }

    return withContext(Dispatchers.IO) {
        runCatching {
            activeClient.wipeAllHealthRecords(
                biometricVerified = true,
                requireBiometricVerification = true
            )
        }
    }
}

private fun queryUriDisplayName(context: android.content.Context, uri: Uri): String? =
    runCatching {
        context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)
            ?.use { cursor ->
                if (cursor.moveToFirst()) cursor.getString(0) else null
            }
    }.getOrNull() ?: uri.lastPathSegment
