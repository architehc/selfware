package design.selfware.substrate.ui

import android.content.Context
import android.content.pm.ApplicationInfo
import android.net.TrafficStats
import android.os.Build
import android.os.Process
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.testTagsAsResourceId
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.biometric.BiometricManager
import design.selfware.substrate.R
import design.selfware.substrate.bridge.AirGapNetworkController
import design.selfware.substrate.bridge.DeviceConditionSnapshot
import design.selfware.substrate.bridge.KvPrecision
import design.selfware.substrate.bridge.MobileThermalLevel
import design.selfware.substrate.bridge.PrivacyLedger
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.StrongBoxKeystoreManager.KeystoreSecurityLevel
import java.util.Locale
import org.xmlpull.v1.XmlPullParser

internal data class AirGapBadgeState(
    val label: String,
    val level: HonestStatusLevel
)

internal typealias HonestBadgeSpec = AirGapBadgeState

/**
 * Pure-Kotlin resolver for the Hero Air-Gap badge on the Voice Morph Canvas.
 * Returns [HonestStatusLevel.VERIFIED] strictly when Air-Gap Hard Lock is active,
 * the Rust ledger has been measured, and both Rust cloud/LAN counters and OS `TrafficStats`
 * UID TX bytes are measured at `0L`.
 */
internal fun resolveHeroAirGapBadge(
    airGapHardLock: Boolean,
    cloudBytesSent: Long,
    lanBytesSent: Long,
    uidTxBytes: Long,
    ledgerMeasured: Boolean
): AirGapBadgeState {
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
 * Pure-Kotlin resolver for the Privacy Ledger header and Egress Accounting card badges.
 */
internal fun resolvePrivacyLedgerBadge(
    ledger: PrivacyLedger,
    airGapHardLock: Boolean,
    sovereignLanPairingEnabled: Boolean,
    uidTxBytes: Long,
    ledgerMeasured: Boolean = true
): AirGapBadgeState = when {
    ledger.isFailClosedBlocked ->
        AirGapBadgeState("UNKNOWN / BLOCKED", HonestStatusLevel.BLOCKED)
    ledger.cloudBytesSent != 0L ->
        AirGapBadgeState("UNEXPECTED EGRESS", HonestStatusLevel.BLOCKED)
    airGapHardLock && uidTxBytes > 0L ->
        AirGapBadgeState("OS EGRESS OBSERVED", HonestStatusLevel.BLOCKED)
    airGapHardLock && ledger.lanBytesSent == 0L && (!ledgerMeasured || uidTxBytes < 0L) ->
        AirGapBadgeState("AIR-GAP UNMEASURED", HonestStatusLevel.PARTIAL)
    airGapHardLock && ledger.lanBytesSent == 0L && ledgerMeasured && uidTxBytes == 0L ->
        AirGapBadgeState("AIR-GAP VERIFIED", HonestStatusLevel.VERIFIED)
    sovereignLanPairingEnabled ->
        AirGapBadgeState("LOCAL LAN ONLY", HonestStatusLevel.INFO)
    else ->
        AirGapBadgeState("ZERO CLOUD EGRESS", HonestStatusLevel.PARTIAL)
}

/**
 * Pure-Kotlin resolver for [DeviceConditionsCard] OS `TrafficStats` UID TX status.
 * Requires Air-Gap Hard Lock, measured Rust ledger, zero cloud/LAN bytes, and `uidTxBytes == 0L`
 * before returning [HonestStatusLevel.VERIFIED].
 */
internal fun resolveDeviceConditionsAirGapBadge(
    uidTxBytes: Long,
    airGapHardLock: Boolean,
    cloudBytesSent: Long,
    lanBytesSent: Long,
    ledgerMeasured: Boolean
): AirGapBadgeState = when {
    cloudBytesSent > 0L ->
        AirGapBadgeState("CLOUD EGRESS · ${formatBytes(cloudBytesSent)}", HonestStatusLevel.BLOCKED)
    cloudBytesSent < 0L ->
        AirGapBadgeState("AIR-GAP UNMEASURED", HonestStatusLevel.PARTIAL)
    uidTxBytes > 0L ->
        AirGapBadgeState("EGRESS OBSERVED", HonestStatusLevel.BLOCKED)
    !airGapHardLock ->
        AirGapBadgeState("LOCAL LAN ONLY", HonestStatusLevel.INFO)
    uidTxBytes < 0L ->
        AirGapBadgeState("OS TX UNSUPPORTED", HonestStatusLevel.PARTIAL)
    !ledgerMeasured ->
        AirGapBadgeState("AIR-GAP UNMEASURED", HonestStatusLevel.PARTIAL)
    lanBytesSent != 0L ->
        AirGapBadgeState("LAN EGRESS OBSERVED", HonestStatusLevel.PARTIAL)
    else ->
        AirGapBadgeState("AIR-GAP 0 B OK", HonestStatusLevel.VERIFIED)
}

internal fun resolveKeystoreSecurityBadge(
    keystoreSecurityLevel: KeystoreSecurityLevel?,
    @Suppress("UNUSED_PARAMETER") strongBoxBacked: Boolean = false
): AirGapBadgeState = when (keystoreSecurityLevel) {
    KeystoreSecurityLevel.STRONGBOX ->
        AirGapBadgeState("STRONGBOX HSM", HonestStatusLevel.VERIFIED)
    KeystoreSecurityLevel.TRUSTED_ENVIRONMENT ->
        AirGapBadgeState("HARDWARE TEE", HonestStatusLevel.INFO)
    KeystoreSecurityLevel.SECURE_HARDWARE_UNCLASSIFIED ->
        AirGapBadgeState("SECURE HW (CLASS UNREAD)", HonestStatusLevel.PARTIAL)
    KeystoreSecurityLevel.SOFTWARE ->
        AirGapBadgeState("SOFTWARE KEYSTORE", HonestStatusLevel.PARTIAL)
    KeystoreSecurityLevel.UNMEASURED,
    null ->
        AirGapBadgeState("UNMEASURED", HonestStatusLevel.PARTIAL)
}

internal fun resolveThermalValueColor(
    thermalLevel: MobileThermalLevel,
    overrideActive: Boolean = false
): androidx.compose.ui.graphics.Color = when {
    overrideActive && thermalLevel == MobileThermalLevel.CRITICAL -> SelfwareColors.StatusBlocked
    overrideActive -> SelfwareColors.StatusPartial
    thermalLevel == MobileThermalLevel.NOMINAL -> SelfwareColors.StatusVerified
    thermalLevel == MobileThermalLevel.FAIR || thermalLevel == MobileThermalLevel.SERIOUS -> SelfwareColors.StatusPartial
    thermalLevel == MobileThermalLevel.CRITICAL -> SelfwareColors.StatusBlocked
    else -> SelfwareColors.TextMuted
}

internal data class ExtractionRuleEntry(
    val section: String,
    val tag: String,
    val domain: String,
    val path: String
)

internal fun evaluateVaultExcludedInExtractionRules(
    entries: List<ExtractionRuleEntry>
): Boolean {
    if (entries.isEmpty()) return false
    fun coversVault(domain: String, rawPath: String): Boolean {
        val cleanPath = rawPath.trim().trimEnd('/').removePrefix("./")
        return when (domain.trim()) {
            "root" -> cleanPath.isEmpty() ||
                cleanPath == "." ||
                cleanPath == "no_backup" ||
                cleanPath == "no_backup/vault"
            "file" -> cleanPath.isEmpty() ||
                cleanPath == "." ||
                cleanPath == "vault"
            else -> false
        }
    }
    for (requiredSection in listOf("cloud-backup", "device-transfer")) {
        val sectionEntries = entries.filter { it.section == requiredSection }
        val hasVaultExclude = sectionEntries.any {
            it.tag == "exclude" && coversVault(it.domain, it.path)
        }
        val hasConflictingInclude = sectionEntries.any {
            it.tag == "include" && (
                coversVault(it.domain, it.path) ||
                    it.domain.trim() == "root" ||
                    it.domain.trim() == "file"
                )
        }
        if (!hasVaultExclude || hasConflictingInclude) {
            return false
        }
    }
    return true
}

/**
 * Pure-Kotlin resolver for the `Android Cloud Backup` line on the Hardware Keystore Vault card.
 * Never claims [HonestStatusLevel.VERIFIED] unless `FLAG_ALLOW_BACKUP` was actually read at
 * runtime as `false` and (on API 31+) `res/xml/data_extraction_rules.xml` was verified to exclude
 * the encrypted vault from both `<cloud-backup>` and `<device-transfer>`.
 */
internal fun resolveAndroidCloudBackupBadge(
    allowBackupFlagSet: Boolean?,
    vaultExcludedInExtractionRules: Boolean? = null,
    sdkInt: Int = Build.VERSION.SDK_INT
): HonestBadgeSpec = when (allowBackupFlagSet) {
    null -> HonestBadgeSpec("UNMEASURED", HonestStatusLevel.PARTIAL)
    true -> HonestBadgeSpec("Enabled (allowBackup=true)", HonestStatusLevel.BLOCKED)
    false -> when {
        sdkInt < Build.VERSION_CODES.S || vaultExcludedInExtractionRules == true ->
            HonestBadgeSpec("Disabled (allowBackup=false)", HonestStatusLevel.VERIFIED)
        vaultExcludedInExtractionRules == null ->
            HonestBadgeSpec("allowBackup=false (extraction rules unmeasured)", HonestStatusLevel.PARTIAL)
        else ->
            HonestBadgeSpec("Extraction Rules Missing Exclusion", HonestStatusLevel.BLOCKED)
    }
}

internal fun measureAndroidCloudBackupState(context: Context): Pair<Boolean?, Boolean?> {
    val allowBackupSet = runCatching {
        val info = context.applicationInfo ?: return@runCatching null
        (info.flags and ApplicationInfo.FLAG_ALLOW_BACKUP) != 0
    }.getOrNull()

    val vaultExcluded = runCatching {
        val parser = context.resources.getXml(R.xml.data_extraction_rules)
        try {
            val entries = mutableListOf<ExtractionRuleEntry>()
            var currentSection = ""
            var event = parser.eventType
            while (event != XmlPullParser.END_DOCUMENT) {
                when (event) {
                    XmlPullParser.START_TAG -> {
                        when (val tagName = parser.name) {
                            "cloud-backup", "device-transfer" -> currentSection = tagName
                            "exclude", "include" -> if (currentSection.isNotEmpty()) {
                                val domain = parser.getAttributeValue(null, "domain")?.trim().orEmpty()
                                val path = parser.getAttributeValue(null, "path")?.trim().orEmpty()
                                entries.add(ExtractionRuleEntry(currentSection, tagName, domain, path))
                            }
                        }
                    }
                    XmlPullParser.END_TAG -> {
                        if (parser.name == "cloud-backup" || parser.name == "device-transfer") {
                            currentSection = ""
                        }
                    }
                }
                event = parser.next()
            }
            evaluateVaultExcludedInExtractionRules(entries)
        } finally {
            parser.close()
        }
    }.getOrNull()

    return allowBackupSet to vaultExcluded
}

/**
 * Pure-Kotlin status resolver for [DeviceConditionsCard] sensor rows (`AGENTS.md` Rule 3).
 * Any injected override (`overrideActive == true`) or simulated provider (`isSimulatedProvider == true`)
 * resolves to `"SIMULATED"` at [HonestStatusLevel.PARTIAL] and never [HonestStatusLevel.VERIFIED].
 */
internal fun resolveDeviceConditionStatusLevel(
    overrideActive: Boolean,
    isSimulatedProvider: Boolean,
    rawVerified: Boolean,
    rawUnverifiedLevel: HonestStatusLevel = HonestStatusLevel.INFO,
    rawUnverifiedLabel: String = "UNVERIFIED"
): Pair<String, HonestStatusLevel> {
    if (overrideActive || isSimulatedProvider) {
        return "SIMULATED" to HonestStatusLevel.PARTIAL
    }
    if (rawVerified) {
        return "VERIFIED" to HonestStatusLevel.VERIFIED
    }
    val nonVerified = if (rawUnverifiedLevel == HonestStatusLevel.VERIFIED) {
        HonestStatusLevel.PARTIAL
    } else {
        rawUnverifiedLevel
    }
    return rawUnverifiedLabel to nonVerified
}

internal data class ConditionRowSpec(
    val value: String,
    val statusLabel: String,
    val level: HonestStatusLevel,
    val valueColor: androidx.compose.ui.graphics.Color
)

internal data class DeviceConditionsDisplaySpec(
    val isAnySimulated: Boolean,
    val biometrics: ConditionRowSpec,
    val cameras: ConditionRowSpec,
    val stagedCameraFrame: ConditionRowSpec?,
    val gnss: ConditionRowSpec,
    val batteryThermal: ConditionRowSpec,
    val network: ConditionRowSpec
)

internal fun resolveDeviceConditionsDisplay(
    snapshot: DeviceConditionSnapshot
): DeviceConditionsDisplaySpec {
    val bioSim = snapshot.overrideActive ||
        snapshot.isEmulatorRuntime ||
        snapshot.biometricStatusLabel.startsWith("simulated", ignoreCase = true) ||
        snapshot.lastBiometricOutcome.contains("override", ignoreCase = true) ||
        snapshot.lastBiometricOutcome.startsWith("simulated", ignoreCase = true)
    val bioEnrolled = !bioSim &&
        snapshot.biometricStatusLabel == "enrolled_ready" &&
        snapshot.biometricStatusCode == BiometricManager.BIOMETRIC_SUCCESS
    val bioRawVerified = bioEnrolled && snapshot.biometricAuthenticated
    val (bioStatus, bioLevel) = resolveDeviceConditionStatusLevel(
        overrideActive = snapshot.overrideActive,
        isSimulatedProvider = bioSim,
        rawVerified = bioRawVerified,
        rawUnverifiedLevel = if (bioEnrolled) HonestStatusLevel.INFO else HonestStatusLevel.PARTIAL,
        rawUnverifiedLabel = if (bioEnrolled) "AVAILABLE" else "UNVERIFIED"
    )
    val bioBaseText = "${snapshot.biometricStatusLabel} (${snapshot.lastBiometricOutcome})"
    val bioText = if (bioStatus == "SIMULATED") "SIMULATED · $bioBaseText" else bioBaseText
    val bioColor = if (bioStatus == "SIMULATED") {
        SelfwareColors.StatusPartial
    } else {
        bioLevel.color
    }

    val camSim = snapshot.overrideActive || !snapshot.injectedMediaLabel.isNullOrBlank()
    val (camStatus, camLevel) = resolveDeviceConditionStatusLevel(
        overrideActive = snapshot.overrideActive,
        isSimulatedProvider = camSim,
        rawVerified = false,
        rawUnverifiedLevel = if (snapshot.cameraCount > 0) HonestStatusLevel.INFO else HonestStatusLevel.PARTIAL
    )
    val camBaseText =
        "${snapshot.cameraCount} (F=${snapshot.hasFrontCamera}, B=${snapshot.hasBackCamera}, ready=${snapshot.cameraFrameReady})"
    val camText = if (camStatus == "SIMULATED") "SIMULATED · $camBaseText" else camBaseText
    val camColor = when {
        camStatus == "SIMULATED" -> SelfwareColors.StatusPartial
        snapshot.cameraCount > 0 -> SelfwareColors.TextPrimary
        else -> SelfwareColors.StatusPartial
    }

    val stagedRow = snapshot.injectedMediaLabel?.let { label ->
        ConditionRowSpec(
            value = "SIMULATED · $label",
            statusLabel = "SIMULATED",
            level = HonestStatusLevel.PARTIAL,
            valueColor = SelfwareColors.StatusPartial
        )
    }

    val gnssSim = snapshot.overrideActive ||
        snapshot.locationProvider.equals("simulated_gnss", ignoreCase = true)
    val gnssHasCoords = snapshot.latitude != null && snapshot.longitude != null
    val (gnssStatus, gnssLevel) = resolveDeviceConditionStatusLevel(
        overrideActive = snapshot.overrideActive,
        isSimulatedProvider = gnssSim,
        rawVerified = gnssHasCoords && !gnssSim,
        rawUnverifiedLevel = HonestStatusLevel.INFO
    )
    val gnssBaseText = if (snapshot.latitude != null && snapshot.longitude != null) {
        String.format(Locale.US, "%s (%.4f, %.4f)", snapshot.locationProvider, snapshot.latitude, snapshot.longitude)
    } else {
        snapshot.locationProvider
    }
    val gnssText = if (gnssStatus == "SIMULATED") "SIMULATED · $gnssBaseText" else gnssBaseText
    val gnssColor = when {
        gnssStatus == "SIMULATED" -> SelfwareColors.StatusPartial
        gnssLevel == HonestStatusLevel.VERIFIED -> SelfwareColors.StatusVerified
        else -> SelfwareColors.TextSecondary
    }

    val thermalRawLevel = when (snapshot.thermalLevel) {
        MobileThermalLevel.NOMINAL -> HonestStatusLevel.VERIFIED
        MobileThermalLevel.FAIR,
        MobileThermalLevel.SERIOUS -> HonestStatusLevel.PARTIAL
        MobileThermalLevel.CRITICAL -> HonestStatusLevel.BLOCKED
        MobileThermalLevel.UNMEASURED -> HonestStatusLevel.PARTIAL
    }
    val (thermalStatus, thermalResolvedLevel) = if (snapshot.overrideActive) {
        val simLevel = if (snapshot.thermalLevel == MobileThermalLevel.CRITICAL) {
            HonestStatusLevel.BLOCKED
        } else {
            HonestStatusLevel.PARTIAL
        }
        "SIMULATED" to simLevel
    } else {
        resolveDeviceConditionStatusLevel(
            overrideActive = false,
            isSimulatedProvider = false,
            rawVerified = snapshot.thermalLevel == MobileThermalLevel.NOMINAL,
            rawUnverifiedLevel = thermalRawLevel
        )
    }
    val thermalBaseText = buildString {
        append(if (snapshot.batteryPercent >= 0) "${snapshot.batteryPercent}%" else "unknown")
        if (snapshot.isCharging) append(" (charging)")
        snapshot.batteryTemperatureCelsius?.let { append(String.format(Locale.US, " · %.1f°C", it)) }
        append(" · ${snapshot.thermalLevel.label}")
    }
    val thermalText = if (thermalStatus == "SIMULATED") "SIMULATED · $thermalBaseText" else thermalBaseText
    val thermalColor = resolveThermalValueColor(snapshot.thermalLevel, overrideActive = snapshot.overrideActive)

    val (netStatus, netLevel) = resolveDeviceConditionStatusLevel(
        overrideActive = snapshot.overrideActive,
        isSimulatedProvider = snapshot.overrideActive,
        rawVerified = false,
        rawUnverifiedLevel = HonestStatusLevel.INFO
    )
    val netBaseText =
        "${snapshot.networkTransport} / ${snapshot.networkGeneration} (${snapshot.downstreamBandwidthKbps} kbps)"
    val netText = if (netStatus == "SIMULATED") "SIMULATED · $netBaseText" else netBaseText
    val netColor = if (netStatus == "SIMULATED") SelfwareColors.StatusPartial else SelfwareColors.TextPrimary

    return DeviceConditionsDisplaySpec(
        isAnySimulated = bioStatus == "SIMULATED" ||
            camStatus == "SIMULATED" ||
            gnssStatus == "SIMULATED" ||
            thermalStatus == "SIMULATED" ||
            netStatus == "SIMULATED",
        biometrics = ConditionRowSpec(bioText, bioStatus, bioLevel, bioColor),
        cameras = ConditionRowSpec(camText, camStatus, camLevel, camColor),
        stagedCameraFrame = stagedRow,
        gnss = ConditionRowSpec(gnssText, gnssStatus, gnssLevel, gnssColor),
        batteryThermal = ConditionRowSpec(thermalText, thermalStatus, thermalResolvedLevel, thermalColor),
        network = ConditionRowSpec(netText, netStatus, netLevel, netColor)
    )
}

internal fun resolveKvTelemetryBadge(kvPrecision: KvPrecision?): AirGapBadgeState = when (kvPrecision) {
    null -> AirGapBadgeState("KV UNMEASURED", HonestStatusLevel.PARTIAL)
    KvPrecision.ROTATED_Q4_0 -> AirGapBadgeState("4-BIT FWHT ACTIVE", HonestStatusLevel.VERIFIED)
    KvPrecision.ROTATED_Q4K2V -> AirGapBadgeState("K4/V2 TURBOQUANT", HonestStatusLevel.INFO)
    KvPrecision.Q4_0 -> AirGapBadgeState("4-BIT Q4_0", HonestStatusLevel.INFO)
    KvPrecision.GSQ_Q4_0 -> AirGapBadgeState("4-BIT GSQ Q4_0", HonestStatusLevel.INFO)
    else -> AirGapBadgeState(kvPrecision.label, HonestStatusLevel.INFO)
}

internal fun formatKvCompressionRow(
    ratio: Double?,
    kvPrecision: KvPrecision? = null
): String {
    if (ratio == null || !ratio.isFinite()) return "UNMEASURED"
    return when (kvPrecision) {
        KvPrecision.ROTATED_Q4_0, KvPrecision.Q4_0 ->
            String.format(Locale.US, "%.2fx (18B / 32-elem block)", ratio)
        else ->
            String.format(Locale.US, "%.2fx", ratio)
    }
}

internal const val ATTESTED_SWMV_AES_256_GCM = "SWMV-AES-256-GCM"

internal fun parseVaultCipherAttested(rawJson: String?): String? {
    if (rawJson.isNullOrBlank()) return null
    return try {
        val obj = org.json.JSONObject(rawJson)
        val raw = if (obj.has("vault_cipher_attested") && !obj.isNull("vault_cipher_attested")) {
            obj.opt("vault_cipher_attested") as? String
        } else if (obj.has("vaultCipherAttested") && !obj.isNull("vaultCipherAttested")) {
            obj.opt("vaultCipherAttested") as? String
        } else {
            null
        }
        raw?.trim()?.takeIf { it.isNotEmpty() }
    } catch (_: Exception) {
        null
    }
}

internal fun resolveVaultCipherBadge(
    vaultEncrypted: Boolean?,
    vaultCipherAttested: String? = null
): AirGapBadgeState = when (vaultEncrypted) {
    true -> if (vaultCipherAttested?.trim() == ATTESTED_SWMV_AES_256_GCM) {
        AirGapBadgeState("AES-256-GCM", HonestStatusLevel.VERIFIED)
    } else {
        AirGapBadgeState("ENCRYPTED", HonestStatusLevel.PARTIAL)
    }
    false -> AirGapBadgeState("UNENCRYPTED", HonestStatusLevel.BLOCKED)
    null -> AirGapBadgeState("UNMEASURED", HonestStatusLevel.PARTIAL)
}

/**
 * Live Android Privacy Ledger combining:
 * 1. Rust `sw_mobile_privacy_ledger_json` accounting (`cloudBytesSent`, `lanBytesSent`, SHA-256 models, `RotatedQ4_0` KV)
 * 2. Live OS-level kernel counter via `TrafficStats.getUidTxBytes(Process.myUid())` / `getUidRxBytes`
 * 3. Air-Gap Hard Lock & Optional Sovereign LAN Pairing toggles
 * 4. Android StrongBox / Hardware TEE Keystore attestation state.
 */
@OptIn(ExperimentalComposeUiApi::class)
@Composable
fun PrivacyLedgerScreen(
    ledger: PrivacyLedger,
    airGapHardLock: Boolean,
    sovereignLanPairingEnabled: Boolean,
    strongBoxBacked: Boolean,
    onRefresh: () -> Unit,
    onPrivacyModeChanged: (PrivacyMode) -> Unit,
    viseme: PhiViseme = PhiViseme.REST,
    deviceConditions: DeviceConditionSnapshot? = null,
    onRefreshConditions: (() -> Unit)? = null,
    onTriggerBiometric: (() -> Unit)? = null,
    ledgerMeasured: Boolean = true,
    keystoreSecurityLevel: KeystoreSecurityLevel? = null,
    vaultCipherAttested: String? = null,
    networkController: AirGapNetworkController = AirGapNetworkController.shared,
    modifier: Modifier = Modifier
) {
    val context = LocalContext.current
    val socketTelemetry by networkController.telemetryFlow.collectAsState()
    val cloudBackupBadge = remember(context) {
        val (allowBackupSet, vaultExcluded) = measureAndroidCloudBackupState(context)
        resolveAndroidCloudBackupBadge(
            allowBackupFlagSet = allowBackupSet,
            vaultExcludedInExtractionRules = vaultExcluded
        )
    }
    val uid = remember { Process.myUid() }
    var uidTxBytes by remember { mutableLongStateOf(TrafficStats.getUidTxBytes(uid)) }
    var uidRxBytes by remember { mutableLongStateOf(TrafficStats.getUidRxBytes(uid)) }

    val effectiveUidTxBytes = deviceConditions?.uidTxBytes ?: uidTxBytes
    val effectiveUidRxBytes = deviceConditions?.uidRxBytes ?: uidRxBytes
    val txKnown = effectiveUidTxBytes >= 0L

    val badgeState = resolvePrivacyLedgerBadge(
        ledger = ledger,
        airGapHardLock = airGapHardLock,
        sovereignLanPairingEnabled = sovereignLanPairingEnabled,
        uidTxBytes = effectiveUidTxBytes,
        ledgerMeasured = ledgerMeasured
    )
    val badgeLabel = badgeState.label
    val badgeLevel = badgeState.level

    val view = LocalView.current

    Column(
        modifier = modifier
            .semantics { testTagsAsResourceId = true }
            .testTag("privacy_ledger_screen")
            .verticalScroll(rememberScrollState())
            .padding(SelfwareMetrics.ScreenPadding),
        verticalArrangement = Arrangement.spacedBy(SelfwareMetrics.SectionSpacing)
    ) {
        // 0. Privacy Shield Phi Header
        LedgerCard {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(14.dp),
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
                    Text(
                        text = "Sovereign Privacy Ledger",
                        style = MaterialTheme.typography.titleMedium,
                        color = SelfwareColors.TextPrimary
                    )
                    PhiStatusPill(mood = PhiMood.GUARD)
                    Text(
                        text = when {
                            badgeLevel == HonestStatusLevel.VERIFIED ->
                                "Air-gap shield active: 0 B cloud egress verified by Rust + Android TrafficStats."
                            badgeLevel == HonestStatusLevel.BLOCKED ->
                                "Non-zero egress observed in Rust ledger or Android TrafficStats."
                            airGapHardLock ->
                                "Air-gap lock enabled; OS egress counter unmeasured on this runtime."
                            else ->
                                "Live egress telemetry from Rust core and Android OS counters."
                        },
                        style = MaterialTheme.typography.bodyLarge,
                        color = SelfwareColors.TextSecondary
                    )
                }
            }
        }

        // 1. OS + Rust Egress Accounting
        LedgerCard {
            @OptIn(ExperimentalLayoutApi::class)
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text("EGRESS ACCOUNTING", style = SelfwareTypography.SectionLabel, color = SelfwareColors.TextMuted)
                HonestStatusBadge(badgeLabel, badgeLevel)
            }
            Spacer(Modifier.height(4.dp))
            MetricLine(
                label = "Core Cloud Bytes Sent",
                value = when {
                    ledger.isFailClosedBlocked || !ledger.cloudBytesMeasured -> "UNKNOWN / BLOCKED"
                    !ledgerMeasured -> "UNMEASURED"
                    else -> formatBytes(ledger.cloudBytesSent)
                },
                valueColor = when {
                    ledger.isFailClosedBlocked || !ledger.cloudBytesMeasured -> SelfwareColors.StatusBlocked
                    !ledgerMeasured || ledger.cloudBytesSent < 0L -> SelfwareColors.StatusPartial
                    ledger.cloudBytesSent == 0L -> SelfwareColors.StatusVerified
                    else -> SelfwareColors.StatusBlocked
                }
            )
            MetricLine(
                label = "Core Private LAN Bytes",
                value = when {
                    ledger.isFailClosedBlocked || !ledger.lanBytesMeasured -> "UNKNOWN / BLOCKED"
                    !ledgerMeasured -> "UNMEASURED"
                    else -> formatBytes(ledger.lanBytesSent)
                },
                valueColor = when {
                    ledger.isFailClosedBlocked || !ledger.lanBytesMeasured -> SelfwareColors.StatusBlocked
                    !ledgerMeasured -> SelfwareColors.StatusPartial
                    else -> SelfwareColors.TextPrimary
                }
            )
            MetricLine(
                label = "Controller LAN Socket TX / RX",
                value = "${formatBytes(socketTelemetry.lanTxBytes)} / ${formatBytes(socketTelemetry.lanRxBytes)}",
                valueColor = SelfwareColors.TextPrimary
            )
            MetricLine(
                label = "Controller Model Download RX",
                value = formatBytes(socketTelemetry.modelDownloadRxBytes),
                valueColor = SelfwareColors.TextPrimary
            )
            MetricLine(
                label = "Controller Active Tasks",
                value = "${socketTelemetry.activeTaskCount} active · ${socketTelemetry.blockedRequests} blocked",
                valueColor = if (airGapHardLock && socketTelemetry.activeTaskCount == 0) {
                    SelfwareColors.StatusVerified
                } else {
                    SelfwareColors.StatusInfo
                }
            )
            HorizontalDivider(color = SelfwareColors.Hairline)
            MetricLine(
                label = "OS Kernel TrafficStats UID TX",
                value = if (txKnown) formatBytes(effectiveUidTxBytes) else "UNSUPPORTED",
                valueColor = when {
                    !txKnown -> SelfwareColors.StatusPartial
                    effectiveUidTxBytes == 0L -> SelfwareColors.StatusVerified
                    airGapHardLock -> SelfwareColors.StatusBlocked
                    else -> SelfwareColors.StatusInfo
                }
            )
            MetricLine(
                label = "OS Kernel TrafficStats UID RX",
                value = if (effectiveUidRxBytes >= 0L) formatBytes(effectiveUidRxBytes) else "UNSUPPORTED",
                valueColor = SelfwareColors.TextPrimary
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
                Text("Re-Verify Egress Counters", style = MaterialTheme.typography.labelLarge)
            }
        }

        // 2. Air-Gap Hard Lock & Optional Sovereign LAN Pairing
        LedgerCard {
            Text("NETWORK ISOLATION", style = SelfwareTypography.SectionLabel, color = SelfwareColors.TextMuted)
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .m3TouchTarget(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Column(
                    modifier = Modifier
                        .weight(1f)
                        .padding(end = 12.dp),
                    verticalArrangement = Arrangement.spacedBy(3.dp)
                ) {
                    Text(
                        "Air-Gap Hard Lock",
                        style = MaterialTheme.typography.titleMedium,
                        color = SelfwareColors.TextPrimary
                    )
                    Text(
                        "Keeps inference and vault strictly on-device. Disables downloads and LAN pairing.",
                        color = SelfwareColors.TextSecondary,
                        style = MaterialTheme.typography.bodySmall
                    )
                }
                Switch(
                    checked = airGapHardLock,
                    onCheckedChange = { locked ->
                        SelfwareHaptics.selection(view)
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
                modifier = Modifier
                    .fillMaxWidth()
                    .m3TouchTarget(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Column(
                    modifier = Modifier
                        .weight(1f)
                        .padding(end = 12.dp),
                    verticalArrangement = Arrangement.spacedBy(3.dp)
                ) {
                    Text(
                        "Sovereign LAN Pairing",
                        style = MaterialTheme.typography.titleMedium,
                        color = SelfwareColors.TextPrimary
                    )
                    Text(
                        "Private RFC-1918 mTLS sync with your desktop workstation. Never uses cloud servers.",
                        color = SelfwareColors.TextSecondary,
                        style = MaterialTheme.typography.bodySmall
                    )
                }
                Switch(
                    checked = sovereignLanPairingEnabled && !airGapHardLock,
                    enabled = !airGapHardLock,
                    onCheckedChange = { enabled ->
                        SelfwareHaptics.selection(view)
                        onPrivacyModeChanged(
                            if (enabled) PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING
                            else PrivacyMode.SOVEREIGN_DEVICE_ONLY
                        )
                    },
                    colors = SwitchDefaults.colors(checkedThumbColor = SelfwareColors.PhiAmber)
                )
            }
        }

        // 3. 4-Bit RotatedQ4_0 GPU KV Cache Telemetry
        LedgerCard {
            @OptIn(ExperimentalLayoutApi::class)
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text("GPU KV CACHE", style = SelfwareTypography.SectionLabel, color = SelfwareColors.TextMuted)
                val kvBadge = resolveKvTelemetryBadge(ledger.kvPrecision)
                HonestStatusBadge(kvBadge.label, kvBadge.level)
            }
            MetricLine("KV Precision", ledger.kvPrecision?.label ?: "UNMEASURED", SelfwareColors.TextPrimary)
            MetricLine(
                "KV Cache Footprint",
                ledger.kvCacheBytes?.let(::formatBytes) ?: "UNMEASURED",
                SelfwareColors.TextPrimary
            )
            MetricLine(
                "Compression vs F16",
                formatKvCompressionRow(ledger.kvCompressionRatio, ledger.kvPrecision),
                SelfwareColors.TextPrimary
            )
        }

        // 4. Active SHA-256 Verified Models
        LedgerCard {
            Text("ACTIVE VERIFIED MODELS", style = SelfwareTypography.SectionLabel, color = SelfwareColors.TextMuted)
            if (ledger.activeModels.isEmpty()) {
                Text(
                    "No verified GGUF weights loaded yet. Install models in the Models tab to enable local neural inference.",
                    style = MaterialTheme.typography.bodyLarge,
                    color = SelfwareColors.TextSecondary
                )
            } else {
                ledger.activeModels.forEach { model ->
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(SelfwareColors.PanelAlt, RoundedCornerShape(10.dp))
                            .padding(12.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Text(
                                model.name,
                                style = MaterialTheme.typography.bodyLarge,
                                fontWeight = FontWeight.SemiBold,
                                color = SelfwareColors.TextPrimary
                            )
                            HonestStatusBadge(
                                if (model.sha256Verified) "SHA-256 VERIFIED" else "UNVERIFIED",
                                if (model.sha256Verified) HonestStatusLevel.VERIFIED else HonestStatusLevel.BLOCKED
                            )
                        }
                        Text(
                            "${model.filename} · ${model.quantization} · ${formatBytes(model.sizeBytes)}",
                            style = SelfwareTypography.MonoCode,
                            color = SelfwareColors.TextSecondary
                        )
                        if (model.sha256.isNotEmpty()) {
                            Text(
                                "sha256: ${model.sha256.take(24)}…",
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
            @OptIn(ExperimentalLayoutApi::class)
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Text("HARDWARE KEYSTORE VAULT", style = SelfwareTypography.SectionLabel, color = SelfwareColors.TextMuted)
                val keystoreBadge = resolveKeystoreSecurityBadge(
                    keystoreSecurityLevel = keystoreSecurityLevel,
                    strongBoxBacked = strongBoxBacked
                )
                HonestStatusBadge(keystoreBadge.label, keystoreBadge.level)
            }
            val vaultCipher = resolveVaultCipherBadge(ledger.vaultEncrypted, vaultCipherAttested)
            val vaultCipherColor = when (vaultCipher.level) {
                HonestStatusLevel.VERIFIED -> SelfwareColors.StatusVerified
                HonestStatusLevel.BLOCKED -> SelfwareColors.StatusBlocked
                else -> SelfwareColors.StatusPartial
            }
            MetricLine("Vault Cipher", vaultCipher.label, vaultCipherColor)
            val cloudBackupColor = when (cloudBackupBadge.level) {
                HonestStatusLevel.VERIFIED -> SelfwareColors.StatusVerified
                HonestStatusLevel.BLOCKED -> SelfwareColors.StatusBlocked
                HonestStatusLevel.INFO -> SelfwareColors.StatusInfo
                HonestStatusLevel.PARTIAL -> SelfwareColors.StatusPartial
            }
            MetricLine("Android Cloud Backup", cloudBackupBadge.label, cloudBackupColor)
        }

        // 6. Real-World Device Conditions & Air-Gap Invariance Telemetry
        if (deviceConditions != null) {
            DeviceConditionsCard(
                snapshot = deviceConditions,
                airGapHardLock = airGapHardLock,
                cloudBytesSent = ledger.cloudBytesSent,
                lanBytesSent = ledger.lanBytesSent,
                ledgerMeasured = ledgerMeasured,
                onRefreshConditions = onRefreshConditions,
                onTriggerBiometric = onTriggerBiometric
            )
        }
    }
}

@Composable
fun DeviceConditionsCard(
    snapshot: DeviceConditionSnapshot,
    airGapHardLock: Boolean = true,
    cloudBytesSent: Long = 0L,
    lanBytesSent: Long = 0L,
    ledgerMeasured: Boolean = true,
    onRefreshConditions: (() -> Unit)? = null,
    onTriggerBiometric: (() -> Unit)? = null
) {
    val view = LocalView.current
    val display = resolveDeviceConditionsDisplay(snapshot)
    LedgerCard {
        @OptIn(ExperimentalLayoutApi::class)
        FlowRow(
            modifier = Modifier
                .fillMaxWidth()
                .testTag("device_conditions_card"),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp)
        ) {
            Text(
                text = "DEVICE CONDITIONS",
                style = SelfwareTypography.SectionLabel,
                color = SelfwareColors.TextMuted
            )
            if (display.isAnySimulated) {
                HonestStatusBadge(
                    label = "SIMULATED",
                    level = HonestStatusLevel.PARTIAL
                )
            }
            val airGapBadge = resolveDeviceConditionsAirGapBadge(
                uidTxBytes = snapshot.uidTxBytes,
                airGapHardLock = airGapHardLock,
                cloudBytesSent = cloudBytesSent,
                lanBytesSent = lanBytesSent,
                ledgerMeasured = ledgerMeasured
            )
            HonestStatusBadge(
                label = airGapBadge.label,
                level = airGapBadge.level
            )
        }
        MetricLine(
            label = "Biometrics",
            value = display.biometrics.value,
            valueColor = display.biometrics.valueColor
        )
        MetricLine(
            label = "Cameras",
            value = display.cameras.value,
            valueColor = display.cameras.valueColor
        )
        display.stagedCameraFrame?.let { staged ->
            MetricLine("Staged Camera Frame", staged.value, staged.valueColor)
        }
        MetricLine(
            label = "Location",
            value = display.gnss.value,
            valueColor = display.gnss.valueColor
        )
        MetricLine(
            label = "Battery & Thermal",
            value = display.batteryThermal.value,
            valueColor = display.batteryThermal.valueColor
        )
        MetricLine(
            label = "Network Path",
            value = display.network.value,
            valueColor = display.network.valueColor
        )
        MetricLine(
            label = "TrafficStats UID TX",
            value = if (snapshot.uidTxBytes >= 0L) formatBytes(snapshot.uidTxBytes) else "UNSUPPORTED",
            valueColor = when {
                snapshot.uidTxBytes == 0L -> SelfwareColors.StatusVerified
                snapshot.uidTxBytes < 0L -> SelfwareColors.StatusPartial
                else -> SelfwareColors.StatusBlocked
            }
        )
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            if (onRefreshConditions != null) {
                OutlinedButton(
                    onClick = {
                        SelfwareHaptics.tap(view)
                        onRefreshConditions()
                    },
                    modifier = Modifier
                        .weight(1f)
                        .m3TouchTarget()
                        .testTag("device_conditions_refresh_btn")
                ) {
                    Text("Probe", style = MaterialTheme.typography.labelLarge)
                }
            }
            if (onTriggerBiometric != null) {
                OutlinedButton(
                    onClick = {
                        SelfwareHaptics.tap(view)
                        onTriggerBiometric()
                    },
                    modifier = Modifier
                        .weight(1f)
                        .m3TouchTarget()
                        .testTag("device_conditions_biometric_btn")
                ) {
                    Text("Biometric", style = MaterialTheme.typography.labelLarge)
                }
            }
        }
    }
}

@Composable
private fun LedgerCard(content: @Composable () -> Unit) {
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
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically
    ) {
        Text(label, style = MaterialTheme.typography.bodyLarge, color = SelfwareColors.TextSecondary)
        Text(value, style = SelfwareTypography.MonoBadge, color = valueColor)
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
