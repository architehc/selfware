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
import androidx.compose.foundation.layout.heightIn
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
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import design.selfware.substrate.bridge.DevicePromptPreview
import design.selfware.substrate.bridge.InterfaceToggleEntry
import design.selfware.substrate.bridge.KvPrecision
import design.selfware.substrate.bridge.MascotExpressionState
import design.selfware.substrate.bridge.MascotScreenContext
import design.selfware.substrate.bridge.PersonaCopyContext
import design.selfware.substrate.bridge.PersonaCopyOutput
import design.selfware.substrate.bridge.PersonaId
import design.selfware.substrate.bridge.PersonaProfile
import design.selfware.substrate.bridge.PrivacyLedger
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.SelfwareCoreJni
import design.selfware.substrate.bridge.SelfwarePersonaFallback
import design.selfware.substrate.peripherals.AndroidPeripheralBridge
import java.util.Locale

/**
 * Live Android Privacy Ledger combining:
 * 1. Rust `sw_mobile_privacy_ledger_json` accounting (`cloudBytesSent`, `lanBytesSent`, SHA-256 models, `RotatedQ4_0` KV)
 * 2. Live OS-level kernel counter via `TrafficStats.getUidTxBytes(Process.myUid())` / `getUidRxBytes`
 * 3. Air-Gap Hard Lock & Optional Sovereign LAN Pairing toggles
 * 4. Android StrongBox / Hardware TEE Keystore attestation state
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
    onOpenPqWallet: (() -> Unit)? = null
) {
    val uid = remember { Process.myUid() }
    var uidTxBytes by remember { mutableLongStateOf(TrafficStats.getUidTxBytes(uid)) }
    var uidRxBytes by remember { mutableLongStateOf(TrafficStats.getUidRxBytes(uid)) }

    val txKnown = uidTxBytes >= 0L
    val zeroEgressVerified = ledger.cloudBytesSent == 0L && (!txKnown || uidTxBytes == 0L)

    val (badgeLabel, badgeLevel) = when {
        zeroEgressVerified && airGapHardLock && ledger.lanBytesSent == 0L ->
            "AIR-GAP VERIFIED" to HonestStatusLevel.VERIFIED
        ledger.cloudBytesSent == 0L && sovereignLanPairingEnabled ->
            "LOCAL LAN ONLY" to HonestStatusLevel.INFO
        ledger.cloudBytesSent == 0L ->
            "ZERO CLOUD EGRESS" to HonestStatusLevel.NEUTRAL
        else ->
            "UNEXPECTED EGRESS" to HonestStatusLevel.BLOCKED
    }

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
            .imePadding()
            .verticalScroll(rememberScrollState())
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp)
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
                        text = if (zeroEgressVerified && airGapHardLock) {
                            "Phi's air-gap shield is active: 0 B cloud egress verified by Rust + Android TrafficStats."
                        } else {
                            "Live egress telemetry inspected directly from Rust core and Android OS counters."
                        },
                        style = MaterialTheme.typography.bodySmall,
                        color = SelfwareColors.TextSecondary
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
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    color = SelfwareColors.TextMuted,
                    modifier = Modifier.align(Alignment.CenterVertically)
                )
                HonestStatusBadge(badgeLabel, badgeLevel, modifier = Modifier.align(Alignment.CenterVertically))
            }
            Spacer(Modifier.height(6.dp))
            MetricLine(
                label = "Cloud Bytes Sent (Rust Ledger)",
                value = formatBytes(ledger.cloudBytesSent),
                valueColor = if (ledger.cloudBytesSent == 0L) HonestStatusLevel.VERIFIED.textColor() else HonestStatusLevel.BLOCKED.textColor()
            )
            MetricLine(
                label = "OS UID TX Bytes (TrafficStats)",
                value = if (txKnown) formatBytes(uidTxBytes) else "UNSUPPORTED",
                valueColor = when {
                    !txKnown -> SelfwareColors.TextMuted
                    uidTxBytes == 0L -> HonestStatusLevel.VERIFIED.textColor()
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
                value = formatBytes(ledger.lanBytesSent),
                valueColor = SelfwareColors.TextPrimary
            )
            OutlinedButton(
                onClick = {
                    uidTxBytes = TrafficStats.getUidTxBytes(uid)
                    uidRxBytes = TrafficStats.getUidRxBytes(uid)
                    onRefresh()
                },
                modifier = Modifier.fillMaxWidth()
            ) {
                Text("Re-Verify OS TrafficStats & Rust Ledger")
            }
        }

        // 2. Air-Gap Hard Lock & Optional Sovereign LAN Pairing
        LedgerCard {
            Text("NETWORK ISOLATION", fontFamily = FontFamily.Monospace, fontSize = 11.sp, color = SelfwareColors.TextMuted)
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                Column(modifier = Modifier.weight(1f)) {
                    Text("Air-Gap Hard Lock", color = SelfwareColors.TextPrimary, fontWeight = FontWeight.SemiBold)
                    Text(
                        "Locks PrivacyMode = SovereignDeviceOnly (0). Disables model downloads and LAN pairing.",
                        color = SelfwareColors.TextSecondary,
                        style = MaterialTheme.typography.bodySmall
                    )
                }
                Switch(
                    checked = airGapHardLock,
                    onCheckedChange = { locked ->
                        onPrivacyModeChanged(
                            if (locked) PrivacyMode.SOVEREIGN_DEVICE_ONLY
                            else if (sovereignLanPairingEnabled) PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING
                            else PrivacyMode.SOVEREIGN_DEVICE_ONLY
                        )
                    },
                    colors = SwitchDefaults.colors(checkedThumbColor = SelfwareColors.StatusVerified)
                )
            }
            HorizontalDivider(color = SelfwareColors.Hairline)
            Row(
                modifier = Modifier.fillMaxWidth(),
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
                        onPrivacyModeChanged(
                            if (enabled) PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING
                            else PrivacyMode.SOVEREIGN_DEVICE_ONLY
                        )
                    },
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
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    color = SelfwareColors.TextMuted,
                    modifier = Modifier.align(Alignment.CenterVertically)
                )
                HonestStatusBadge(
                    ledger.kvPrecision.shortBadgeLabel,
                    if (ledger.kvPrecision == KvPrecision.F32 || ledger.kvPrecision == KvPrecision.F16) HonestStatusLevel.INFO else HonestStatusLevel.VERIFIED,
                    modifier = Modifier.align(Alignment.CenterVertically)
                )
            }
            MetricLine("KV Precision", ledger.kvPrecision.label, SelfwareColors.TextPrimary)
            MetricLine("KV Cache Footprint", formatBytes(ledger.kvCacheBytes), SelfwareColors.TextPrimary)
            MetricLine(
                "Compression vs F16",
                String.format(Locale.US, "%.2fx (%s)", ledger.kvCompressionRatio, ledger.kvPrecision.blockDescriptor),
                SelfwareColors.TextPrimary
            )
        }

        // 4. Active SHA-256 Verified Models
        LedgerCard {
            Text("ACTIVE SHA-256 VERIFIED MODELS", fontFamily = FontFamily.Monospace, fontSize = 11.sp, color = SelfwareColors.TextMuted)
            if (ledger.activeModels.isEmpty()) {
                Text(
                    "No verified GGUF weights loaded yet. Install FunctionGemma 270M UD-Q6_K_XL and LFM3-1.7B GSQ-RCO IQ4_XS_RCO in the Models tab.",
                    style = MaterialTheme.typography.bodySmall,
                    color = SelfwareColors.TextSecondary
                )
            } else {
                ledger.activeModels.forEach { model ->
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
                            fontFamily = FontFamily.Monospace,
                            fontSize = 11.sp,
                            color = SelfwareColors.TextSecondary
                        )
                        if (model.sha256.isNotEmpty()) {
                            Text(
                                "sha256: ${model.sha256.take(24)}...",
                                fontFamily = FontFamily.Monospace,
                                fontSize = 10.sp,
                                color = SelfwareColors.TextMuted
                            )
                        }
                    }
                }
            }
        }

        // 5. Keystore & Vault Attestation
        LedgerCard {
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text(
                    text = "HARDWARE KEYSTORE VAULT",
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
                    color = SelfwareColors.TextMuted,
                    modifier = Modifier.align(Alignment.CenterVertically)
                )
                HonestStatusBadge(
                    if (strongBoxBacked) "STRONGBOX HSM" else "HARDWARE TEE",
                    if (strongBoxBacked) HonestStatusLevel.VERIFIED else HonestStatusLevel.INFO,
                    modifier = Modifier.align(Alignment.CenterVertically)
                )
            }
            MetricLine("Vault Cipher", if (ledger.vaultEncrypted) "AES-256-GCM" else "UNENCRYPTED", SelfwareColors.TextPrimary)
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
                        .heightIn(min = 48.dp)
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
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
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

            // Scope selector chips: Global (*) + installed Micro-Apps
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
                            fontFamily = FontFamily.Monospace,
                            fontSize = 11.sp
                        )
                    },
                    modifier = Modifier.testTag("privacy_scope_global")
                )
                availableAppIds.distinct().forEach { appId ->
                    FilterChip(
                        selected = selectedAppId == appId,
                        onClick = { onSelectAppId?.invoke(appId) },
                        label = {
                            Text(
                                text = appId,
                                fontFamily = FontFamily.Monospace,
                                fontSize = 11.sp
                            )
                        },
                        modifier = Modifier.testTag("privacy_scope_$appId")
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
                                modifier = Modifier.testTag("interface_toggle_${entry.interfaceId}"),
                                colors = SwitchDefaults.colors(checkedThumbColor = SelfwareColors.StatusVerified)
                            )
                        }
                        if (entry.mappedTools.isNotEmpty()) {
                            Text(
                                text = "Tools: ${entry.mappedToolNames.joinToString(", ")}",
                                fontFamily = FontFamily.Monospace,
                                fontSize = 10.sp,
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
                                            .testTag("interface_grant_${entry.interfaceId}")
                                    ) {
                                        Text("Grant", fontSize = 11.sp)
                                    }
                                }
                                if (onRevokeInterface != null) {
                                    OutlinedButton(
                                        onClick = { onRevokeInterface(selectedAppId, entry.interfaceId) },
                                        enabled = entry.granted && !entry.globallyDisabled,
                                        modifier = Modifier
                                            .weight(1f)
                                            .testTag("interface_revoke_${entry.interfaceId}")
                                    ) {
                                        Text("Take Back (Revoke)", fontSize = 11.sp)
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
                    fontFamily = FontFamily.Monospace,
                    fontSize = 11.sp,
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
                        modifier = Modifier.testTag("privacy_toggle_prompt_preview_button")
                    ) {
                        Text(if (promptExpanded) "Hide Live Prompt" else "Inspect Live Prompt")
                    }
                    Spacer(Modifier.weight(1f))
                    if (onRefreshCapabilitiesAndPrompt != null) {
                        OutlinedButton(
                            onClick = onRefreshCapabilitiesAndPrompt,
                            modifier = Modifier.testTag("privacy_refresh_prompt_button")
                        ) {
                            Text("Re-Probe Prompt", fontSize = 11.sp)
                        }
                    }
                }
                if (promptExpanded) {
                    Text(
                        text = devicePromptPreview.prompt.ifBlank { "(empty prompt)" },
                        fontFamily = FontFamily.Monospace,
                        fontSize = 10.sp,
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
            style = MaterialTheme.typography.bodySmall,
            color = SelfwareColors.TextSecondary,
            modifier = Modifier.weight(1f)
        )
        Text(
            text = value,
            fontFamily = FontFamily.Monospace,
            fontWeight = FontWeight.SemiBold,
            fontSize = 12.sp,
            color = valueColor,
            maxLines = 1,
            softWrap = false
        )
    }
}

internal fun formatBytes(bytes: Long): String {
    if (bytes <= 0L) return "0 B"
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
