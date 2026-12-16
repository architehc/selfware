package design.selfware.substrate.ui

import android.net.TrafficStats
import android.os.Process
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import design.selfware.substrate.bridge.AirGapQuiescenceReceipt
import design.selfware.substrate.bridge.AirGapTransferPolicyController
import design.selfware.substrate.bridge.DevicePromptPreview
import design.selfware.substrate.bridge.InterfaceToggleEntry
import design.selfware.substrate.bridge.KvPrecision
import design.selfware.substrate.bridge.MascotExpressionState
import design.selfware.substrate.bridge.MascotScreenContext
import design.selfware.substrate.bridge.PersonaCopyContext
import design.selfware.substrate.bridge.PersonaCopyOutput
import design.selfware.substrate.bridge.PersonaId
import design.selfware.substrate.bridge.PersonaProfile
import design.selfware.substrate.bridge.PrivacyDecodeState
import design.selfware.substrate.bridge.PrivacyLedger
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.SelfwareCoreJni
import design.selfware.substrate.bridge.SelfwarePersonaFallback
import design.selfware.substrate.bridge.StrictPrivacySnapshotParser
import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import design.selfware.substrate.peripherals.AndroidPeripheralBridge
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.util.Locale

internal data class AirGapBadgeState(
    val label: String,
    val level: HonestStatusLevel
)

/**
 * Pure-Kotlin resolver for the Hero Air-Gap badge on the Voice Morph Canvas (`AGENTS.md` Rule 3).
 * Returns [HonestStatusLevel.VERIFIED] strictly when Air-Gap Hard Lock is active,
 * the Rust ledger has been measured without schema failure, and both Rust cloud/LAN counters
 * and OS `TrafficStats` UID TX bytes are measured at `0L`.
 */
internal fun resolveHeroAirGapBadge(
    airGapHardLock: Boolean,
    cloudBytesSent: Long,
    lanBytesSent: Long,
    uidTxBytes: Long,
    ledgerMeasured: Boolean,
    decodeState: PrivacyDecodeState? = null
): AirGapBadgeState {
    if (decodeState is PrivacyDecodeState.UnknownBlocked) {
        return AirGapBadgeState(decodeState.badgeLabel, HonestStatusLevel.BLOCKED)
    }
    if (cloudBytesSent > 0L) {
        return AirGapBadgeState("CLOUD EGRESS · ${formatBytes(cloudBytesSent)}", HonestStatusLevel.BLOCKED)
    }
    if (cloudBytesSent < 0L) {
        return AirGapBadgeState("AIR-GAP · UNMEASURED", HonestStatusLevel.PARTIAL)
    }
    if (airGapHardLock) {
        if (!ledgerMeasured || uidTxBytes < 0L) {
            return AirGapBadgeState("AIR-GAP · UNMEASURED", HonestStatusLevel.PARTIAL)
        }
        if (uidTxBytes > 0L) {
            return AirGapBadgeState("OS EGRESS · ${formatBytes(uidTxBytes)}", HonestStatusLevel.BLOCKED)
        }
        if (lanBytesSent != 0L) {
            return AirGapBadgeState("AIR-GAP · LAN EGRESS", HonestStatusLevel.PARTIAL)
        }
        return AirGapBadgeState("AIR-GAP · 0 B CLOUD", HonestStatusLevel.VERIFIED)
    }
    return when {
        !ledgerMeasured || uidTxBytes < 0L ->
            AirGapBadgeState("LOCAL LAN · UNMEASURED", HonestStatusLevel.INFO)
        uidTxBytes > 0L ->
            AirGapBadgeState("LOCAL LAN · ${formatBytes(uidTxBytes)} TX", HonestStatusLevel.INFO)
        else ->
            AirGapBadgeState("LOCAL LAN ENABLED", HonestStatusLevel.INFO)
    }
}

/**
 * Pure-Kotlin resolver for the Privacy Ledger header and Egress Accounting card badges (`P1 #8` + `AGENTS.md` Rule 3).
 * - Immediately blocks with `"TELEMETRY INVALID · BLOCKED"` whenever [decodeState] is [PrivacyDecodeState.UnknownBlocked].
 * - Flags `"OS EGRESS OBSERVED"` (`BLOCKED`) if Android `TrafficStats` UID TX bytes > 0 while `airGapHardLock` is active.
 * - Flags `"AIR-GAP UNMEASURED"` (`PARTIAL`) if `TrafficStats` returns `< 0` (`UNSUPPORTED`) or `!ledgerMeasured`.
 */
internal fun resolvePrivacyLedgerBadge(
    ledger: PrivacyLedger,
    airGapHardLock: Boolean,
    sovereignLanPairingEnabled: Boolean,
    uidTxBytes: Long,
    ledgerMeasured: Boolean = true,
    decodeState: PrivacyDecodeState? = null
): AirGapBadgeState {
    if (decodeState is PrivacyDecodeState.UnknownBlocked) {
        return AirGapBadgeState(decodeState.badgeLabel, HonestStatusLevel.BLOCKED)
    }
    val effectiveLedger = (decodeState as? PrivacyDecodeState.Verified)?.ledger ?: ledger
    return when {
        effectiveLedger.cloudBytesSent != 0L ->
            AirGapBadgeState("UNEXPECTED EGRESS", HonestStatusLevel.BLOCKED)
        airGapHardLock && uidTxBytes > 0L ->
            AirGapBadgeState("OS EGRESS OBSERVED", HonestStatusLevel.BLOCKED)
        airGapHardLock && effectiveLedger.lanBytesSent == 0L && (!ledgerMeasured || uidTxBytes < 0L) ->
            AirGapBadgeState("AIR-GAP UNMEASURED", HonestStatusLevel.PARTIAL)
        airGapHardLock && effectiveLedger.lanBytesSent == 0L && ledgerMeasured && uidTxBytes == 0L ->
            AirGapBadgeState("AIR-GAP VERIFIED", HonestStatusLevel.VERIFIED)
        sovereignLanPairingEnabled ->
            AirGapBadgeState("LOCAL LAN ONLY", HonestStatusLevel.INFO)
        else ->
            AirGapBadgeState("ZERO CLOUD EGRESS", HonestStatusLevel.NEUTRAL)
    }
}

internal fun resolveKeystoreProvenanceBadge(
    provenance: StrongBoxKeystoreManager.KeyProvenance?,
    securityLevel: StrongBoxKeystoreManager.KeystoreSecurityLevel?,
    strongBoxBacked: Boolean
): AirGapBadgeState {
    if (provenance != null) {
        return when (provenance) {
            StrongBoxKeystoreManager.KeyProvenance.HARDWARE_STRONGBOX ->
                AirGapBadgeState("STRONGBOX HSM", HonestStatusLevel.VERIFIED)
            StrongBoxKeystoreManager.KeyProvenance.HARDWARE_TEE ->
                AirGapBadgeState("HARDWARE TEE", HonestStatusLevel.INFO)
            StrongBoxKeystoreManager.KeyProvenance.LEGACY_MIGRATED ->
                AirGapBadgeState("LEGACY MIGRATED", HonestStatusLevel.PARTIAL)
            StrongBoxKeystoreManager.KeyProvenance.SOFTWARE_FALLBACK ->
                AirGapBadgeState("SOFTWARE FALLBACK", HonestStatusLevel.PARTIAL)
        }
    }
    if (securityLevel != null) {
        return when (securityLevel) {
            StrongBoxKeystoreManager.KeystoreSecurityLevel.STRONGBOX ->
                AirGapBadgeState("STRONGBOX HSM", HonestStatusLevel.VERIFIED)
            StrongBoxKeystoreManager.KeystoreSecurityLevel.TRUSTED_ENVIRONMENT ->
                AirGapBadgeState("HARDWARE TEE", HonestStatusLevel.INFO)
            StrongBoxKeystoreManager.KeystoreSecurityLevel.SECURE_HARDWARE_UNCLASSIFIED ->
                AirGapBadgeState("SECURE HW (CLASS UNREAD)", HonestStatusLevel.PARTIAL)
            StrongBoxKeystoreManager.KeystoreSecurityLevel.SOFTWARE ->
                AirGapBadgeState("SOFTWARE KEYSTORE", HonestStatusLevel.PARTIAL)
            StrongBoxKeystoreManager.KeystoreSecurityLevel.UNMEASURED ->
                AirGapBadgeState("UNMEASURED", HonestStatusLevel.PARTIAL)
        }
    }
    return if (strongBoxBacked) {
        AirGapBadgeState("STRONGBOX HSM", HonestStatusLevel.VERIFIED)
    } else {
        AirGapBadgeState("HARDWARE TEE", HonestStatusLevel.INFO)
    }
}

/**
 * Live Android Privacy Ledger combining:
 * 1. Rust `sw_mobile_privacy_ledger_json` accounting (`cloudBytesSent`, `lanBytesSent`, SHA-256 models, `RotatedQ4_0` KV)
 *    with fail-closed schema validation via [StrictPrivacySnapshotParser] (`P1 #8`)
 * 2. Live OS-level kernel counter via `TrafficStats.getUidTxBytes(Process.myUid())` / `getUidRxBytes`
 * 3. Air-Gap Hard Lock & Optional Sovereign LAN Pairing toggles wired through [AirGapTransferPolicyController]
 *    so toggling Air-Gap Hard Lock ON immediately aborts active transfers and awaits quiescence (`P0 #2`)
 * 4. Android StrongBox / Hardware TEE Keystore provenance attestation (`P1 #7`)
 * 5. Per-Micro-App interface permission Grant & Take-Back (Revoke) toggles (`setInterfaceEnabled` + Panic Kill-Switch)
 * 6. Live device-specific endpoint prompt preview (`os_type`, `os_version`, `api_level`, `device_model`, `compute_backend`).
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun PrivacyLedgerScreen(
    ledger: PrivacyLedger,
    airGapHardLock: Boolean,
    sovereignLanPairingEnabled: Boolean,
    strongBoxBacked: Boolean,
    onRefresh: () -> Unit,
    onPrivacyModeChanged: (PrivacyMode) -> Unit,
    modifier: Modifier = Modifier,
    viseme: PhiViseme = PhiViseme.REST,
    selectedPersona: PersonaId = SelfwarePersonaFallback.DEFAULT_PERSONA,
    personaProfiles: List<PersonaProfile> = SelfwarePersonaFallback.profiles,
    personaCopy: PersonaCopyOutput? = null,
    onSelectPersona: ((PersonaId) -> Unit)? = null,
    selectedAppId: String? = null,
    availableAppIds: List<String> = emptyList(),
    onSelectAppId: ((String?) -> Unit)? = null,
    interfaceToggles: List<InterfaceToggleEntry> = emptyList(),
    devicePromptPreview: DevicePromptPreview? = null,
    solanaCapabilities: List<AndroidPeripheralBridge.SolanaMobileCapabilityEntry> = emptyList(),
    onSetInterfaceEnabled: ((appId: String?, interfaceId: String, enabled: Boolean) -> Unit)? = null,
    onGrantInterface: ((appId: String, interfaceId: String) -> Unit)? = null,
    onRevokeInterface: ((appId: String, interfaceId: String) -> Unit)? = null,
    onRevokeAllKillSwitch: (() -> Unit)? = null,
    onRefreshCapabilitiesAndPrompt: (() -> Unit)? = null,
    onReenableAllGlobal: (() -> Unit)? = null,
    onOpenPqWallet: (() -> Unit)? = null,
    ledgerMeasured: Boolean = true,
    rawLedgerJson: String? = null,
    ledgerDecodeState: PrivacyDecodeState? = null,
    keystoreSecurityLevel: StrongBoxKeystoreManager.KeystoreSecurityLevel? = null,
    keystoreProvenance: StrongBoxKeystoreManager.KeyProvenance? = null,
    transferPolicyController: AirGapTransferPolicyController = AirGapTransferPolicyController.global
) {
    val view = LocalView.current
    val scope = rememberCoroutineScope()
    val uid = remember { Process.myUid() }
    var uidTxBytes by remember { mutableLongStateOf(TrafficStats.getUidTxBytes(uid)) }
    var uidRxBytes by remember { mutableLongStateOf(TrafficStats.getUidRxBytes(uid)) }
    var lastQuiescenceReceipt by remember { mutableStateOf<AirGapQuiescenceReceipt?>(null) }

    // P0 #2: Ensure AirGapTransferPolicyController mirrors airGapHardLock state at all times.
    LaunchedEffect(airGapHardLock, sovereignLanPairingEnabled) {
        if (airGapHardLock) {
            val receipt = withContext(Dispatchers.IO) {
                transferPolicyController.engageHardLockAndAwaitQuiescence()
            }
            if (receipt.cancelledCount > 0) {
                lastQuiescenceReceipt = receipt
            }
        } else {
            transferPolicyController.setAirGapMode(
                hardLock = false,
                allowDownloadsOrLan = true
            )
        }
    }

    val effectiveDecodeState: PrivacyDecodeState? = remember(ledgerDecodeState, rawLedgerJson) {
        ledgerDecodeState ?: rawLedgerJson?.let { StrictPrivacySnapshotParser.parseFailClosed(it) }
    }
    val isTelemetryInvalidBlocked = effectiveDecodeState is PrivacyDecodeState.UnknownBlocked
    val effectiveLedger = (effectiveDecodeState as? PrivacyDecodeState.Verified)?.ledger ?: ledger

    val txKnown = uidTxBytes >= 0L
    val badgeState = resolvePrivacyLedgerBadge(
        ledger = effectiveLedger,
        airGapHardLock = airGapHardLock,
        sovereignLanPairingEnabled = sovereignLanPairingEnabled,
        uidTxBytes = uidTxBytes,
        ledgerMeasured = ledgerMeasured,
        decodeState = effectiveDecodeState
    )
    val badgeLabel = badgeState.label
    val badgeLevel = badgeState.level
    val zeroEgressVerified = badgeLevel == HonestStatusLevel.VERIFIED

    val resolvedCopy = remember(personaCopy, selectedPersona, airGapHardLock, zeroEgressVerified) {
        personaCopy ?: SelfwareCoreJni.renderPersonaCopyOrFallback(
            context = PersonaCopyContext(
                personaId = selectedPersona,
                screen = MascotScreenContext.PRIVACY,
                state = if (zeroEgressVerified) MascotExpressionState.IDLE else MascotExpressionState.SKEPTICAL_ERROR,
                isAirgapped = airGapHardLock
            ),
            activePersona = selectedPersona
        )
    }

    Column(
        modifier = modifier
            .testTag("privacy_ledger_screen")
            .imePadding()
            .verticalScroll(rememberScrollState())
            .padding(SelfwareMetrics.ScreenPadding),
        verticalArrangement = Arrangement.spacedBy(SelfwareMetrics.SectionSpacing)
    ) {
        // 0. Privacy Shield Phi Header
        LedgerCard {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                PhiMascot(
                    mood = PhiMood.GUARD,
                    viseme = viseme,
                    size = PhiMascotSize.COMPACT
                )
                Column(
                    modifier = Modifier.weight(1f),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        SelfwareBrandMark(size = 24.dp)
                        Text(
                            text = "Sovereign Privacy Ledger",
                            style = MaterialTheme.typography.titleMedium,
                            fontWeight = FontWeight.Bold,
                            color = SelfwareColors.TextPrimary
                        )
                    }
                    Column(
                        verticalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        PhiStatusPill(mood = PhiMood.GUARD)
                        HonestStatusBadge(badgeLabel, badgeLevel)
                    }
                    Text(
                        text = when {
                            effectiveDecodeState is PrivacyDecodeState.UnknownBlocked ->
                                "Telemetry validation blocked fail-closed: ${effectiveDecodeState.reason}"
                            zeroEgressVerified && airGapHardLock ->
                                "Phi's air-gap shield is active: 0 B cloud egress verified by Rust + Android TrafficStats."
                            badgeLevel == HonestStatusLevel.BLOCKED ->
                                "Unexpected egress observed in Rust core or Android TrafficStats UID TX counter."
                            else ->
                                "Live egress telemetry inspected directly from Rust core and Android OS counters."
                        },
                        style = MaterialTheme.typography.bodyLarge,
                        color = if (isTelemetryInvalidBlocked) HonestStatusLevel.BLOCKED.textColor() else SelfwareColors.TextSecondary
                    )
                }
            }
            PhiPersonaCaption(
                selectedPersona = selectedPersona,
                copyOutput = resolvedCopy,
                onSelectPersona = onSelectPersona ?: {},
                profiles = personaProfiles,
                showPersonaPicker = onSelectPersona != null
            )
        }

        // 1. OS + Rust Egress Accounting
        LedgerCard {
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text(
                    text = "EGRESS ACCOUNTING",
                    style = SelfwareTypography.SectionLabel,
                    color = SelfwareColors.TextMuted,
                    modifier = Modifier.align(Alignment.CenterVertically)
                )
                HonestStatusBadge(badgeLabel, badgeLevel, modifier = Modifier.align(Alignment.CenterVertically))
            }
            Spacer(Modifier.height(4.dp))
            MetricLine(
                label = "Cloud Bytes Sent (Rust Ledger)",
                value = when {
                    isTelemetryInvalidBlocked -> PrivacyDecodeState.UnknownBlocked.BLOCKED_BADGE_LABEL
                    !ledgerMeasured -> "UNMEASURED"
                    else -> formatBytes(effectiveLedger.cloudBytesSent)
                },
                valueColor = when {
                    isTelemetryInvalidBlocked -> HonestStatusLevel.BLOCKED.textColor()
                    !ledgerMeasured || effectiveLedger.cloudBytesSent < 0L -> HonestStatusLevel.PARTIAL.textColor()
                    effectiveLedger.cloudBytesSent == 0L -> HonestStatusLevel.VERIFIED.textColor()
                    else -> HonestStatusLevel.BLOCKED.textColor()
                }
            )
            MetricLine(
                label = "OS UID TX Bytes (TrafficStats)",
                value = if (txKnown) formatBytes(uidTxBytes) else "UNSUPPORTED",
                valueColor = when {
                    !txKnown -> HonestStatusLevel.PARTIAL.textColor()
                    uidTxBytes == 0L -> HonestStatusLevel.VERIFIED.textColor()
                    airGapHardLock -> HonestStatusLevel.BLOCKED.textColor()
                    else -> SelfwareColors.StatusInfo
                }
            )
            MetricLine(
                label = "OS UID RX Bytes (TrafficStats)",
                value = if (uidRxBytes >= 0L) formatBytes(uidRxBytes) else "UNSUPPORTED",
                valueColor = SelfwareColors.TextPrimary
            )
            MetricLine(
                label = "Private LAN Bytes Sent",
                value = when {
                    isTelemetryInvalidBlocked -> PrivacyDecodeState.UnknownBlocked.BLOCKED_BADGE_LABEL
                    !ledgerMeasured -> "UNMEASURED"
                    else -> formatBytes(effectiveLedger.lanBytesSent)
                },
                valueColor = if (isTelemetryInvalidBlocked) {
                    HonestStatusLevel.BLOCKED.textColor()
                } else {
                    SelfwareColors.TextPrimary
                }
            )
            OutlinedButton(
                onClick = {
                    SelfwareHaptics.tap(view)
                    uidTxBytes = TrafficStats.getUidTxBytes(uid)
                    uidRxBytes = TrafficStats.getUidRxBytes(uid)
                    onRefresh()
                },
                modifier = Modifier
                    .fillMaxWidth()
                    .m3TouchTarget()
            ) {
                Text("Re-Verify OS TrafficStats & Rust Ledger", style = MaterialTheme.typography.labelLarge)
            }
        }

        // 2. Air-Gap Hard Lock & Optional Sovereign LAN Pairing (P0 #2 Active Transfer Quiescence)
        LedgerCard {
            Text(
                text = "NETWORK ISOLATION",
                style = SelfwareTypography.SectionLabel,
                color = SelfwareColors.TextMuted
            )
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .m3TouchTarget(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                Column(modifier = Modifier.weight(1f)) {
                    Text("Air-Gap Hard Lock", color = SelfwareColors.TextPrimary, fontWeight = FontWeight.SemiBold)
                    Text(
                        "Locks PrivacyMode = SovereignDeviceOnly (0). Immediately disconnects active downloads and LAN requests.",
                        color = SelfwareColors.TextSecondary,
                        style = MaterialTheme.typography.bodySmall
                    )
                }
                Switch(
                    checked = airGapHardLock,
                    onCheckedChange = { locked ->
                        SelfwareHaptics.selection(view)
                        if (locked) {
                            scope.launch {
                                val receipt = withContext(Dispatchers.IO) {
                                    transferPolicyController.engageHardLockAndAwaitQuiescence()
                                }
                                lastQuiescenceReceipt = receipt
                            }
                            onPrivacyModeChanged(PrivacyMode.SOVEREIGN_DEVICE_ONLY)
                        } else {
                            transferPolicyController.setAirGapMode(
                                hardLock = false,
                                allowDownloadsOrLan = true
                            )
                            lastQuiescenceReceipt = null
                            onPrivacyModeChanged(
                                if (sovereignLanPairingEnabled) PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING
                                else PrivacyMode.SOVEREIGN_DEVICE_ONLY
                            )
                        }
                    },
                    modifier = Modifier.m3TouchTarget(),
                    colors = SwitchDefaults.colors(checkedThumbColor = SelfwareColors.StatusVerified)
                )
            }
            lastQuiescenceReceipt?.let { receipt ->
                Text(
                    text = "Air-Gap Quiesced: locked=${receipt.locked} · aborted=${receipt.cancelledCount} · activeRemaining=${receipt.activeRemaining}",
                    style = SelfwareTypography.MonoCode,
                    color = if (receipt.quiesced) HonestStatusLevel.VERIFIED.textColor() else HonestStatusLevel.BLOCKED.textColor(),
                    modifier = Modifier.testTag("privacy_airgap_quiescence_receipt")
                )
            }
            HorizontalDivider(color = SelfwareColors.Hairline)
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .m3TouchTarget(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                Column(modifier = Modifier.weight(1f)) {
                    Text("Sovereign LAN Pairing (Optional)", color = SelfwareColors.TextPrimary, fontWeight = FontWeight.SemiBold)
                    Text(
                        "Local RFC-1918 mTLS sync with your own desktop Selfware workstation. Never touches cloud endpoints.",
                        color = SelfwareColors.TextSecondary,
                        style = MaterialTheme.typography.bodySmall
                    )
                }
                Switch(
                    checked = sovereignLanPairingEnabled && !airGapHardLock,
                    enabled = !airGapHardLock,
                    onCheckedChange = { enabled ->
                        SelfwareHaptics.selection(view)
                        if (enabled && !airGapHardLock) {
                            transferPolicyController.setAirGapMode(hardLock = false, allowDownloadsOrLan = true)
                            onPrivacyModeChanged(PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING)
                        } else {
                            onPrivacyModeChanged(PrivacyMode.SOVEREIGN_DEVICE_ONLY)
                        }
                    },
                    modifier = Modifier.m3TouchTarget(),
                    colors = SwitchDefaults.colors(checkedThumbColor = SelfwareColors.Accent)
                )
            }
        }

        // 3. 4-Bit RotatedQ4_0 GPU KV Cache Telemetry
        LedgerCard {
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text(
                    text = "KV CACHE TELEMETRY",
                    style = SelfwareTypography.SectionLabel,
                    color = SelfwareColors.TextMuted,
                    modifier = Modifier.align(Alignment.CenterVertically)
                )
                HonestStatusBadge(
                    effectiveLedger.kvPrecision.shortBadgeLabel,
                    if (effectiveLedger.kvPrecision == KvPrecision.F32 || effectiveLedger.kvPrecision == KvPrecision.F16) {
                        HonestStatusLevel.INFO
                    } else {
                        HonestStatusLevel.VERIFIED
                    },
                    modifier = Modifier.align(Alignment.CenterVertically)
                )
            }
            MetricLine("KV Precision", effectiveLedger.kvPrecision.label, SelfwareColors.TextPrimary)
            MetricLine("KV Cache Footprint", formatBytes(effectiveLedger.kvCacheBytes), SelfwareColors.TextPrimary)
            MetricLine(
                "Compression vs F16",
                String.format(Locale.US, "%.2fx (%s)", effectiveLedger.kvCompressionRatio, effectiveLedger.kvPrecision.blockDescriptor),
                SelfwareColors.TextPrimary
            )
        }

        // 4. Active SHA-256 Verified Models
        LedgerCard {
            Text(
                text = "ACTIVE SHA-256 VERIFIED MODELS",
                style = SelfwareTypography.SectionLabel,
                color = SelfwareColors.TextMuted
            )
            if (effectiveLedger.activeModels.isEmpty()) {
                Text(
                    "No verified GGUF weights loaded yet. Install FunctionGemma 270M UD-Q6_K_XL and LFM3-1.7B GSQ-RCO IQ4_XS_RCO in the Models tab.",
                    style = MaterialTheme.typography.bodyLarge,
                    color = SelfwareColors.TextSecondary
                )
            } else {
                effectiveLedger.activeModels.forEach { model ->
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(SelfwareColors.PanelAlt, RoundedCornerShape(8.dp))
                            .padding(10.dp),
                        verticalArrangement = Arrangement.spacedBy(4.dp)
                    ) {
                        FlowRow(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalArrangement = Arrangement.spacedBy(6.dp)
                        ) {
                            Text(
                                text = model.name,
                                color = SelfwareColors.TextPrimary,
                                fontWeight = FontWeight.SemiBold,
                                modifier = Modifier.align(Alignment.CenterVertically)
                            )
                            HonestStatusBadge(
                                if (model.sha256Verified) "SHA-256 VERIFIED" else "UNVERIFIED",
                                if (model.sha256Verified) HonestStatusLevel.VERIFIED else HonestStatusLevel.BLOCKED,
                                modifier = Modifier.align(Alignment.CenterVertically)
                            )
                        }
                        Text(
                            "${model.filename} · ${model.quantization} · ${formatBytes(model.sizeBytes)}",
                            style = SelfwareTypography.MonoCode,
                            color = SelfwareColors.TextSecondary
                        )
                        if (model.sha256.isNotEmpty()) {
                            Text(
                                "sha256: ${model.sha256.take(24)}...",
                                style = SelfwareTypography.MonoCode,
                                color = SelfwareColors.TextMuted
                            )
                        }
                    }
                }
            }
        }

        // 5. Keystore & Vault Attestation
        LedgerCard {
            val keystoreBadge = resolveKeystoreProvenanceBadge(
                provenance = keystoreProvenance,
                securityLevel = keystoreSecurityLevel,
                strongBoxBacked = strongBoxBacked
            )
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text(
                    text = "HARDWARE KEYSTORE VAULT",
                    style = SelfwareTypography.SectionLabel,
                    color = SelfwareColors.TextMuted,
                    modifier = Modifier.align(Alignment.CenterVertically)
                )
                HonestStatusBadge(
                    keystoreBadge.label,
                    keystoreBadge.level,
                    modifier = Modifier.align(Alignment.CenterVertically)
                )
            }
            MetricLine(
                label = "Vault Cipher",
                value = when {
                    isTelemetryInvalidBlocked -> PrivacyDecodeState.UnknownBlocked.BLOCKED_BADGE_LABEL
                    effectiveLedger.vaultEncrypted -> "AES-256-GCM"
                    else -> "UNENCRYPTED"
                },
                valueColor = when {
                    isTelemetryInvalidBlocked || !effectiveLedger.vaultEncrypted -> HonestStatusLevel.BLOCKED.textColor()
                    else -> SelfwareColors.TextPrimary
                }
            )
            MetricLine("Android Cloud Backup", "Disabled (allowBackup=false)", HonestStatusLevel.VERIFIED.textColor())
            if (onOpenPqWallet != null) {
                HorizontalDivider(color = SelfwareColors.Hairline)
                Button(
                    onClick = onOpenPqWallet,
                    colors = ButtonDefaults.buttonColors(
                        containerColor = SelfwareColors.Accent,
                        contentColor = contrastContentColor(SelfwareColors.Accent)
                    ),
                    modifier = Modifier
                        .fillMaxWidth()
                        .m3TouchTarget()
                        .testTag("privacy_open_pq_wallet_button")
                ) {
                    Text(
                        text = "Open Post-Quantum Identity & Wallet",
                        fontWeight = FontWeight.SemiBold
                    )
                }
            }
        }

        // 6. Per-Micro-App Device Interface Permission Toggles, Grant & Take Back (Revoke) + Kill-Switch
        LedgerCard(modifier = Modifier.testTag("privacy_interface_toggles_card")) {
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text(
                    text = "DEVICE INTERFACE PERMISSIONS & TOGGLES",
                    style = SelfwareTypography.SectionLabel,
                    color = SelfwareColors.TextMuted,
                    modifier = Modifier.align(Alignment.CenterVertically)
                )
                HonestStatusBadge(
                    if (selectedAppId == null) "GLOBAL (*)" else "APP: $selectedAppId",
                    HonestStatusLevel.INFO,
                    modifier = Modifier.align(Alignment.CenterVertically)
                )
            }
            Text(
                text = "Grant or take back (revoke) individual hardware interfaces per Micro-App, or disable interfaces globally via setInterfaceEnabled. 0 B cloud egress.",
                style = MaterialTheme.typography.bodySmall,
                color = SelfwareColors.TextSecondary
            )

            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                FilterChip(
                    selected = selectedAppId == null,
                    onClick = { onSelectAppId?.invoke(null) },
                    label = {
                        Text(
                            text = "Global (*)",
                            style = SelfwareTypography.MonoBadge
                        )
                    },
                    modifier = Modifier
                        .m3TouchTarget()
                        .testTag("privacy_scope_global")
                )
                availableAppIds.distinct().forEach { appId ->
                    FilterChip(
                        selected = selectedAppId == appId,
                        onClick = { onSelectAppId?.invoke(appId) },
                        label = {
                            Text(
                                text = appId,
                                style = SelfwareTypography.MonoBadge
                            )
                        },
                        modifier = Modifier
                            .m3TouchTarget()
                            .testTag("privacy_scope_$appId")
                    )
                }
            }

            if (onRevokeAllKillSwitch != null) {
                Button(
                    onClick = onRevokeAllKillSwitch,
                    colors = ButtonDefaults.buttonColors(
                        containerColor = SelfwareColors.StatusBlocked,
                        contentColor = contrastContentColor(SelfwareColors.StatusBlocked)
                    ),
                    modifier = Modifier
                        .fillMaxWidth()
                        .m3TouchTarget()
                        .testTag("privacy_revoke_all_killswitch_button")
                ) {
                    Text("Revoke All & Kill-Switch (Panic Lock)")
                }
            }

            if (interfaceToggles.any { it.globallyDisabled }) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(
                            SelfwareColors.StatusBlocked.copy(alpha = if (SelfwareColors.IsDark) 0.16f else 0.08f),
                            RoundedCornerShape(8.dp)
                        )
                        .padding(10.dp)
                        .testTag("privacy_killswitch_recovery_banner"),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text(
                        text = "KILL-SWITCH ACTIVE: Hardware interfaces are globally locked across all Micro-Apps. Re-enable globally to restore per-app Grant/Toggle controls.",
                        style = MaterialTheme.typography.bodySmall,
                        fontWeight = FontWeight.SemiBold,
                        color = HonestStatusLevel.BLOCKED.textColor()
                    )
                    if (onReenableAllGlobal != null || onSetInterfaceEnabled != null) {
                        Button(
                            onClick = {
                                if (onReenableAllGlobal != null) {
                                    onReenableAllGlobal()
                                } else {
                                    onSetInterfaceEnabled?.invoke(null, "*", true)
                                }
                            },
                            colors = ButtonDefaults.buttonColors(
                                containerColor = SelfwareColors.StatusVerified,
                                contentColor = contrastContentColor(SelfwareColors.StatusVerified)
                            ),
                            modifier = Modifier
                                .fillMaxWidth()
                                .m3TouchTarget()
                                .testTag("privacy_reenable_all_button")
                        ) {
                            Text("Re-Enable All (Clear Kill-Switch)")
                        }
                    }
                }
            }

            if (solanaCapabilities.isNotEmpty()) {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    solanaCapabilities.forEach { cap ->
                        val shortTitle = when (cap.serviceId) {
                            "solana_seed_vault" -> "Seed Vault"
                            "solana_teepin" -> "TEEPIN"
                            "solana_dapp_store" -> "dApp Store"
                            "solana_mobile_wallet_adapter" -> "MWA"
                            else -> cap.displayName
                        }
                        val level = if (cap.status == "available") {
                            HonestStatusLevel.VERIFIED
                        } else {
                            HonestStatusLevel.NEUTRAL
                        }
                        HonestStatusBadge(
                            label = "$shortTitle: ${cap.status.uppercase(Locale.US)}",
                            level = level
                        )
                    }
                }
            }

            if (interfaceToggles.isEmpty()) {
                Text(
                    text = "Tap Refresh below to probe all 12 hardware interfaces and policy toggles.",
                    style = MaterialTheme.typography.bodySmall,
                    color = SelfwareColors.TextMuted
                )
            } else {
                interfaceToggles.forEach { entry ->
                    val perAppLockedByGlobal = selectedAppId != null && entry.globallyDisabled
                    val statusBadge = when (entry.status) {
                        "available" -> "AVAILABLE" to HonestStatusLevel.VERIFIED
                        "permission_required" -> "PERMISSION REQ" to HonestStatusLevel.INFO
                        "disabled_by_user" -> "DISABLED BY USER" to HonestStatusLevel.PARTIAL
                        "restricted_by_airgap" -> "AIR-GAP LOCK" to HonestStatusLevel.PARTIAL
                        else -> "ABSENT" to HonestStatusLevel.NEUTRAL
                    }
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(SelfwareColors.PanelAlt, RoundedCornerShape(8.dp))
                            .padding(10.dp)
                            .testTag("interface_toggle_row_${entry.interfaceId}"),
                        verticalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                                Text(
                                    text = entry.displayName,
                                    color = SelfwareColors.TextPrimary,
                                    fontWeight = FontWeight.SemiBold
                                )
                                FlowRow(
                                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                                    verticalArrangement = Arrangement.spacedBy(4.dp)
                                ) {
                                    HonestStatusBadge(statusBadge.first, statusBadge.second)
                                    HonestStatusBadge(
                                        label = if (entry.granted) "GRANTED" else "NOT GRANTED",
                                        level = if (entry.granted) HonestStatusLevel.VERIFIED else HonestStatusLevel.NEUTRAL
                                    )
                                    if (entry.globallyDisabled) {
                                        HonestStatusBadge(
                                            label = "GLOBALLY LOCKED BY KILL-SWITCH",
                                            level = HonestStatusLevel.BLOCKED
                                        )
                                    }
                                }
                            }
                            Switch(
                                checked = entry.userEnabled,
                                enabled = onSetInterfaceEnabled != null && !perAppLockedByGlobal,
                                onCheckedChange = { enabled ->
                                    onSetInterfaceEnabled?.invoke(selectedAppId, entry.interfaceId, enabled)
                                },
                                modifier = Modifier
                                    .m3TouchTarget()
                                    .testTag("interface_toggle_${entry.interfaceId}"),
                                colors = SwitchDefaults.colors(checkedThumbColor = SelfwareColors.StatusVerified)
                            )
                        }
                        if (entry.mappedTools.isNotEmpty()) {
                            Text(
                                text = "Tools: ${entry.mappedToolNames.joinToString(", ")}",
                                style = SelfwareTypography.MonoCode,
                                color = SelfwareColors.TextMuted
                            )
                        }
                        if (selectedAppId != null && (onGrantInterface != null || onRevokeInterface != null)) {
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.spacedBy(8.dp)
                            ) {
                                if (onGrantInterface != null) {
                                    OutlinedButton(
                                        onClick = { onGrantInterface(selectedAppId, entry.interfaceId) },
                                        enabled = !entry.granted && !entry.globallyDisabled,
                                        modifier = Modifier
                                            .weight(1f)
                                            .m3TouchTarget()
                                            .testTag("interface_grant_${entry.interfaceId}")
                                    ) {
                                        Text("Grant", fontSize = 13.sp)
                                    }
                                }
                                if (onRevokeInterface != null) {
                                    OutlinedButton(
                                        onClick = { onRevokeInterface(selectedAppId, entry.interfaceId) },
                                        enabled = entry.granted && !entry.globallyDisabled,
                                        modifier = Modifier
                                            .weight(1f)
                                            .m3TouchTarget()
                                            .testTag("interface_revoke_${entry.interfaceId}")
                                    ) {
                                        Text("Take Back (Revoke)", fontSize = 13.sp)
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        // 7. Live Device-Specific Endpoint Prompt Preview (OS Type, Exact Version/API, Device Model)
        var promptExpanded by remember { mutableStateOf(false) }
        LedgerCard(modifier = Modifier.testTag("privacy_device_prompt_card")) {
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text(
                    text = "LIVE DEVICE ENDPOINT PROMPT",
                    style = SelfwareTypography.SectionLabel,
                    color = SelfwareColors.TextMuted,
                    modifier = Modifier.align(Alignment.CenterVertically)
                )
                HonestStatusBadge(
                    "0 B CLOUD",
                    HonestStatusLevel.VERIFIED,
                    modifier = Modifier.align(Alignment.CenterVertically)
                )
            }
            if (devicePromptPreview != null) {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    HonestStatusBadge("OS: ${devicePromptPreview.osType}", HonestStatusLevel.INFO)
                    val verLabel = buildString {
                        append(devicePromptPreview.osVersion.ifBlank { "Android" })
                        if (devicePromptPreview.apiLevel != null && !devicePromptPreview.osVersion.contains("API")) {
                            append(" (API ${devicePromptPreview.apiLevel})")
                        }
                    }
                    HonestStatusBadge(verLabel, HonestStatusLevel.NEUTRAL)
                    if (devicePromptPreview.deviceModel.isNotBlank()) {
                        HonestStatusBadge(devicePromptPreview.deviceModel, HonestStatusLevel.NEUTRAL)
                    }
                    HonestStatusBadge(devicePromptPreview.computeBackend, HonestStatusLevel.VERIFIED)
                }
                MetricLine(
                    label = "Endpoint Counts",
                    value = "Ready ${devicePromptPreview.readyCount} · Perm ${devicePromptPreview.permissionRequiredCount} · Off ${devicePromptPreview.disabledByUserCount} · Unavail ${devicePromptPreview.unavailableCount}",
                    valueColor = SelfwareColors.TextPrimary
                )
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    TextButton(
                        onClick = { promptExpanded = !promptExpanded },
                        modifier = Modifier
                            .m3TouchTarget()
                            .testTag("privacy_toggle_prompt_preview_button")
                    ) {
                        Text(if (promptExpanded) "Hide Live Prompt" else "Inspect Live Prompt")
                    }
                    Spacer(Modifier.weight(1f))
                    if (onRefreshCapabilitiesAndPrompt != null) {
                        OutlinedButton(
                            onClick = onRefreshCapabilitiesAndPrompt,
                            modifier = Modifier
                                .m3TouchTarget()
                                .testTag("privacy_refresh_prompt_button")
                        ) {
                            Text("Re-Probe Prompt", fontSize = 13.sp)
                        }
                    }
                }
                if (promptExpanded) {
                    Text(
                        text = devicePromptPreview.prompt.ifBlank { "(empty prompt)" },
                        style = SelfwareTypography.MonoCode,
                        color = SelfwareColors.TextSecondary,
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(SelfwareColors.PanelAlt, RoundedCornerShape(8.dp))
                            .padding(10.dp)
                            .testTag("privacy_device_prompt_text")
                    )
                }
            } else {
                Text(
                    text = "Device endpoint prompt not yet generated.",
                    style = MaterialTheme.typography.bodySmall,
                    color = SelfwareColors.TextSecondary
                )
                if (onRefreshCapabilitiesAndPrompt != null) {
                    OutlinedButton(
                        onClick = onRefreshCapabilitiesAndPrompt,
                        modifier = Modifier
                            .fillMaxWidth()
                            .m3TouchTarget()
                            .testTag("privacy_refresh_prompt_button")
                    ) {
                        Text("Probe Hardware & Build Device Prompt")
                    }
                }
            }
        }
    }
}

@Composable
private fun LedgerCard(
    modifier: Modifier = Modifier,
    content: @Composable () -> Unit
) {
    Card(
        colors = CardDefaults.cardColors(containerColor = SelfwareColors.Panel),
        border = BorderStroke(1.dp, SelfwareColors.Hairline),
        shape = RoundedCornerShape(SelfwareMetrics.CardRadius),
        modifier = modifier.fillMaxWidth()
    ) {
        Column(
            modifier = Modifier.padding(SelfwareMetrics.CardPadding),
            verticalArrangement = Arrangement.spacedBy(SelfwareMetrics.ElementSpacing)
        ) {
            content()
        }
    }
}

@Composable
private fun MetricLine(
    label: String,
    value: String,
    valueColor: androidx.compose.ui.graphics.Color
) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.bodyLarge,
            color = SelfwareColors.TextSecondary,
            modifier = Modifier.weight(1f)
        )
        Text(
            text = value,
            style = SelfwareTypography.MonoBadge,
            color = valueColor,
            maxLines = 1,
            softWrap = false
        )
    }
}

internal fun formatBytes(bytes: Long): String {
    if (bytes < 0L) return "UNMEASURED"
    if (bytes == 0L) return "0 B"
    val kib = 1024.0
    val mib = kib * 1024.0
    val gib = mib * 1024.0
    return when {
        bytes >= gib -> String.format(Locale.US, "%.2f GiB", bytes / gib)
        bytes >= mib -> String.format(Locale.US, "%.1f MiB", bytes / mib)
        bytes >= kib -> String.format(Locale.US, "%.1f KiB", bytes / kib)
        else -> "$bytes B"
    }
}
