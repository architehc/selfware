package design.selfware.substrate.ui

import android.content.Context
import android.content.pm.ApplicationInfo
import android.os.Build
import androidx.biometric.BiometricManager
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
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.testTagsAsResourceId
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import design.selfware.substrate.R
import design.selfware.substrate.bridge.AirGapNetworkController
import design.selfware.substrate.bridge.AirGapQuiescenceReceipt
import design.selfware.substrate.bridge.AirGapSocketTelemetry
import design.selfware.substrate.bridge.AirGapTransferPolicyController
import design.selfware.substrate.bridge.DeviceConditionSnapshot
import design.selfware.substrate.bridge.DevicePromptPreview
import design.selfware.substrate.bridge.InterfaceToggleEntry
import design.selfware.substrate.bridge.KvPrecision
import design.selfware.substrate.bridge.MascotExpressionState
import design.selfware.substrate.bridge.MascotScreenContext
import design.selfware.substrate.bridge.MobileThermalLevel
import design.selfware.substrate.bridge.LedgerSecurityStatus
import design.selfware.substrate.bridge.NetworkSocketOutcome
import design.selfware.substrate.bridge.OsSocketTrafficStatsInspector
import design.selfware.substrate.bridge.OsSocketWitnessSnapshot
import design.selfware.substrate.bridge.PersonaCopyContext
import design.selfware.substrate.bridge.PersonaCopyOutput
import design.selfware.substrate.bridge.PersonaId
import design.selfware.substrate.bridge.PersonaProfile
import design.selfware.substrate.bridge.PrivacyDecodeState
import design.selfware.substrate.bridge.PrivacyLedger
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.SelfwareCoreJni
import design.selfware.substrate.bridge.SelfwarePersonaFallback
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import design.selfware.substrate.bridge.StrictPrivacySnapshotParser
import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import design.selfware.substrate.bridge.StrongBoxKeystoreManager.KeystoreSecurityLevel
import design.selfware.substrate.peripherals.AndroidPeripheralBridge
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.xmlpull.v1.XmlPullParser
import java.util.Locale

internal data class AirGapBadgeState(
    val label: String,
    val level: HonestStatusLevel
)

internal typealias HonestBadgeSpec = AirGapBadgeState

/**
 * Single-source LAN byte accounting resolver (`P1 #5`).
 *
 * `AirGapNetworkController.emitOutcome` forwards every HTTP socket outcome into the bound
 * native Rust `PrivacyLedger` (`ledger.lanBytesSent`), so `ledger.lanBytesSent` and
 * `socketTelemetry.lanTxBytes` reflect the SAME socket events and MUST NEVER be summed together!
 */
internal data class AuthoritativeLanByteAccounting(
    val lanTxBytes: Long,
    val lanRxBytes: Long,
    val modelDownloadRxBytes: Long,
    val measured: Boolean,
    val failClosedBlocked: Boolean,
    val txAccountingBasis: String = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY,
    val accountingSource: String
)

internal fun resolveAuthoritativeLanByteAccounting(
    ledger: PrivacyLedger,
    ledgerMeasured: Boolean,
    socketTelemetry: AirGapSocketTelemetry,
    hasCoreBridgeBound: Boolean
): AuthoritativeLanByteAccounting {
    if (ledger.isTelemetrySchemaOrBridgeBlocked || !ledger.lanBytesMeasured) {
        return AuthoritativeLanByteAccounting(
            lanTxBytes = -1L,
            lanRxBytes = -1L,
            modelDownloadRxBytes = socketTelemetry.modelDownloadRxBytes.coerceAtLeast(0L),
            measured = false,
            failClosedBlocked = true,
            txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY,
            accountingSource = "fail_closed_blocked"
        )
    }
    if (ledgerMeasured && hasCoreBridgeBound) {
        return AuthoritativeLanByteAccounting(
            lanTxBytes = ledger.lanBytesSent.coerceAtLeast(0L),
            lanRxBytes = socketTelemetry.lanRxBytes.coerceAtLeast(0L),
            modelDownloadRxBytes = socketTelemetry.modelDownloadRxBytes.coerceAtLeast(0L),
            measured = true,
            failClosedBlocked = false,
            txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY,
            accountingSource = "rust_ledger_single_source"
        )
    }
    if (ledgerMeasured) {
        return AuthoritativeLanByteAccounting(
            lanTxBytes = maxOf(ledger.lanBytesSent.coerceAtLeast(0L), socketTelemetry.lanTxBytes.coerceAtLeast(0L)),
            lanRxBytes = socketTelemetry.lanRxBytes.coerceAtLeast(0L),
            modelDownloadRxBytes = socketTelemetry.modelDownloadRxBytes.coerceAtLeast(0L),
            measured = true,
            failClosedBlocked = false,
            txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY,
            accountingSource = "single_source_non_additive"
        )
    }
    return AuthoritativeLanByteAccounting(
        lanTxBytes = socketTelemetry.lanTxBytes.coerceAtLeast(0L),
        lanRxBytes = socketTelemetry.lanRxBytes.coerceAtLeast(0L),
        modelDownloadRxBytes = socketTelemetry.modelDownloadRxBytes.coerceAtLeast(0L),
        measured = false,
        failClosedBlocked = false,
        txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY,
        accountingSource = "unmeasured_core_controller_only"
    )
}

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
    decodeState: PrivacyDecodeState? = null,
    postLockUidTxDelta: Long? = null,
    lanBytesMeasured: Boolean = true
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
        val evaluatedAirGapTx = if (uidTxBytes < 0L) {
            uidTxBytes
        } else {
            postLockUidTxDelta ?: OsSocketWitnessSnapshot.UNSUPPORTED_BYTES
        }
        if (!ledgerMeasured || !lanBytesMeasured || evaluatedAirGapTx < 0L) {
            return AirGapBadgeState("AIR-GAP · UNMEASURED", HonestStatusLevel.PARTIAL)
        }
        if (evaluatedAirGapTx > 0L) {
            return AirGapBadgeState("OS EGRESS · ${formatBytes(evaluatedAirGapTx)}", HonestStatusLevel.BLOCKED)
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
 * - Immediately blocks with `"UNKNOWN / BLOCKED"` whenever [PrivacyLedger.isTelemetrySchemaOrBridgeBlocked] is true.
 * - Flags `"OS EGRESS OBSERVED"` (`BLOCKED`) if post-lock `TrafficStats` UID TX delta > 0 while `airGapHardLock` is active.
 * - Flags `"AIR-GAP UNMEASURED"` (`PARTIAL`) if `TrafficStats` returns `< 0` (`UNSUPPORTED`), `!ledgerMeasured`,
 *   or [PrivacyLedger.isAuthoritativeMeasuredZeroCloud] is false.
 */
internal fun resolvePrivacyLedgerBadge(
    ledger: PrivacyLedger,
    airGapHardLock: Boolean,
    sovereignLanPairingEnabled: Boolean,
    uidTxBytes: Long,
    ledgerMeasured: Boolean = true,
    decodeState: PrivacyDecodeState? = null,
    postLockUidTxDelta: Long? = null
): AirGapBadgeState {
    if (decodeState is PrivacyDecodeState.UnknownBlocked) {
        return AirGapBadgeState(decodeState.badgeLabel, HonestStatusLevel.BLOCKED)
    }
    val effectiveLedger = (decodeState as? PrivacyDecodeState.Verified)?.ledger ?: ledger
    val evaluatedAirGapTx = if (airGapHardLock) {
        if (uidTxBytes < 0L) {
            uidTxBytes
        } else {
            postLockUidTxDelta ?: OsSocketWitnessSnapshot.UNSUPPORTED_BYTES
        }
    } else {
        uidTxBytes
    }
    return when {
        effectiveLedger.cloudBytesSent > 0L ->
            AirGapBadgeState("UNEXPECTED EGRESS", HonestStatusLevel.BLOCKED)
        effectiveLedger.isTelemetrySchemaOrBridgeBlocked ->
            AirGapBadgeState("UNKNOWN / BLOCKED", HonestStatusLevel.BLOCKED)
        airGapHardLock && evaluatedAirGapTx > 0L ->
            AirGapBadgeState("OS EGRESS OBSERVED", HonestStatusLevel.BLOCKED)
        airGapHardLock &&
            (!ledgerMeasured || !effectiveLedger.airGapLocked || !effectiveLedger.lanBytesMeasured || !effectiveLedger.isAuthoritativeMeasuredZeroCloud || evaluatedAirGapTx < 0L) ->
            AirGapBadgeState("AIR-GAP UNMEASURED", HonestStatusLevel.PARTIAL)
        airGapHardLock && effectiveLedger.airGapLocked && effectiveLedger.lanBytesMeasured && effectiveLedger.lanBytesSent == 0L &&
            ledgerMeasured && effectiveLedger.isAuthoritativeMeasuredZeroCloud && evaluatedAirGapTx == 0L ->
            AirGapBadgeState("AIR-GAP VERIFIED", HonestStatusLevel.VERIFIED)
        sovereignLanPairingEnabled ->
            AirGapBadgeState("LOCAL LAN ONLY", HonestStatusLevel.INFO)
        else ->
            AirGapBadgeState("ZERO CLOUD EGRESS", HonestStatusLevel.PARTIAL)
    }
}

/**
 * Pure-Kotlin resolver for [DeviceConditionsCard] OS `TrafficStats` UID TX status.
 * Requires Air-Gap Hard Lock, measured Rust ledger, zero cloud/LAN bytes, and zero post-lock UID TX delta
 * before returning [HonestStatusLevel.VERIFIED].
 */
internal fun resolveDeviceConditionsAirGapBadge(
    uidTxBytes: Long,
    airGapHardLock: Boolean,
    cloudBytesSent: Long,
    lanBytesSent: Long,
    ledgerMeasured: Boolean,
    postLockUidTxDelta: Long? = null,
    lanBytesMeasured: Boolean = true
): AirGapBadgeState {
    if (cloudBytesSent > 0L) {
        return AirGapBadgeState("CLOUD EGRESS · ${formatBytes(cloudBytesSent)}", HonestStatusLevel.BLOCKED)
    }
    if (cloudBytesSent < 0L) {
        return AirGapBadgeState("AIR-GAP UNMEASURED", HonestStatusLevel.PARTIAL)
    }
    if (!airGapHardLock) {
        return when {
            uidTxBytes < 0L ->
                AirGapBadgeState("LOCAL LAN · UNMEASURED", HonestStatusLevel.INFO)
            uidTxBytes > 0L ->
                AirGapBadgeState("LOCAL LAN · ${formatBytes(uidTxBytes)} TX", HonestStatusLevel.INFO)
            else ->
                AirGapBadgeState("LOCAL LAN ONLY", HonestStatusLevel.INFO)
        }
    }
    if (uidTxBytes < 0L) {
        return AirGapBadgeState("OS TX UNSUPPORTED", HonestStatusLevel.PARTIAL)
    }
    // V1: Never fall back to cumulative pre-lock `uidTxBytes` when `postLockUidTxDelta` is null (unanchored baseline).
    val anchoredDelta = postLockUidTxDelta
        ?: return AirGapBadgeState("AIR-GAP UNMEASURED", HonestStatusLevel.PARTIAL)
    return when {
        anchoredDelta < 0L ->
            AirGapBadgeState("AIR-GAP UNMEASURED", HonestStatusLevel.PARTIAL)
        anchoredDelta > 0L ->
            AirGapBadgeState("EGRESS OBSERVED", HonestStatusLevel.BLOCKED)
        !ledgerMeasured || !lanBytesMeasured ->
            AirGapBadgeState("AIR-GAP UNMEASURED", HonestStatusLevel.PARTIAL)
        lanBytesSent != 0L ->
            AirGapBadgeState("LAN EGRESS OBSERVED", HonestStatusLevel.PARTIAL)
        else ->
            AirGapBadgeState("AIR-GAP 0 B OK", HonestStatusLevel.VERIFIED)
    }
}

/**
 * Pure-Kotlin status-level resolver for cumulative OS `TrafficStats` UID TX metric rows
 * (`PrivacyLedgerScreen` `"OS UID TX Bytes (TrafficStats)"` and `DeviceConditionsCard` `"TrafficStats UID TX"`, `N1`).
 *
 * Follows the same post-lock baseline rule as the Air-Gap badges (`V1` / `N1`):
 * - Unsupported/negative `uidTxBytes` (`< 0L`) -> [HonestStatusLevel.PARTIAL] (`UNMEASURED` styling).
 * - Unlocked (`!airGapHardLock`) -> [HonestStatusLevel.INFO] (informational LAN-enabled styling, never `VERIFIED`).
 * - Locked (`airGapHardLock`) with `postLockUidTxDelta == null || postLockUidTxDelta < 0L` (unanchored or wrapped baseline) ->
 *   [HonestStatusLevel.PARTIAL] (`UNMEASURED` styling — never falls back to cumulative `uidTxBytes`, preventing false `BLOCKED` red on pre-lock TX or false `VERIFIED` green at zero).
 * - Locked (`airGapHardLock`) with `postLockUidTxDelta > 0L` -> [HonestStatusLevel.BLOCKED].
 * - Locked (`airGapHardLock`) with `postLockUidTxDelta == 0L` -> [HonestStatusLevel.VERIFIED].
 */
internal fun resolveCumulativeUidTxRowStatusLevel(
    uidTxBytes: Long,
    airGapHardLock: Boolean,
    postLockUidTxDelta: Long? = null
): HonestStatusLevel {
    if (uidTxBytes < 0L) {
        return HonestStatusLevel.PARTIAL
    }
    if (!airGapHardLock) {
        return HonestStatusLevel.INFO
    }
    val anchoredDelta = postLockUidTxDelta ?: return HonestStatusLevel.PARTIAL
    return when {
        anchoredDelta < 0L -> HonestStatusLevel.PARTIAL
        anchoredDelta > 0L -> HonestStatusLevel.BLOCKED
        else -> HonestStatusLevel.VERIFIED
    }
}

internal fun resolveCumulativeUidTxRowValueColor(
    uidTxBytes: Long,
    airGapHardLock: Boolean,
    postLockUidTxDelta: Long? = null,
    palette: SelfwarePalette = SelfwarePalette.Dark
): Color = resolveCumulativeUidTxRowStatusLevel(
    uidTxBytes = uidTxBytes,
    airGapHardLock = airGapHardLock,
    postLockUidTxDelta = postLockUidTxDelta
).resolveTextColor(palette)

/**
 * Selects the authoritative [PrivacyLedger] for [PrivacyLedgerScreen] without ever regressing to a stale
 * unwitnessed parent snapshot when `ledger` updates, while still immediately honoring any newer degraded
 * or non-zero-egress parent snapshot fail-closed (`P2`).
 */
internal fun selectEffectiveWitnessedPrivacyLedger(
    ledger: PrivacyLedger,
    witnessedLedger: PrivacyLedger?,
    decodeState: PrivacyDecodeState? = null
): PrivacyLedger {
    val base = (decodeState as? PrivacyDecodeState.Verified)?.ledger ?: ledger
    if (witnessedLedger == null) {
        return base
    }
    val parentMoreDegraded = base.ledgerDegraded ||
        base.cloudBytesSent > witnessedLedger.cloudBytesSent ||
        base.osSocketPosture == PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_CLOUD_NON_ZERO ||
        (witnessedLedger.airGapLocked && !base.airGapLocked)
    return if (parentMoreDegraded) base else witnessedLedger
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

internal fun resolveKeystoreProvenanceBadge(
    provenance: StrongBoxKeystoreManager.KeyProvenance?,
    securityLevel: KeystoreSecurityLevel?,
    @Suppress("UNUSED_PARAMETER") strongBoxBacked: Boolean = false
): AirGapBadgeState {
    if (provenance != null) {
        return when (provenance) {
            StrongBoxKeystoreManager.KeyProvenance.HARDWARE_STRONGBOX ->
                AirGapBadgeState("STRONGBOX HSM", HonestStatusLevel.VERIFIED)
            StrongBoxKeystoreManager.KeyProvenance.HARDWARE_TEE ->
                AirGapBadgeState("HARDWARE TEE", HonestStatusLevel.INFO)
            StrongBoxKeystoreManager.KeyProvenance.UNKNOWN_SECURE_UNVERIFIED ->
                AirGapBadgeState("UNKNOWN SECURE (UNVERIFIED)", HonestStatusLevel.PARTIAL)
            StrongBoxKeystoreManager.KeyProvenance.LEGACY_MIGRATED,
            StrongBoxKeystoreManager.KeyProvenance.LEGACY_UNATTESTED ->
                AirGapBadgeState("LEGACY MIGRATED", HonestStatusLevel.PARTIAL)
            StrongBoxKeystoreManager.KeyProvenance.SOFTWARE_FALLBACK ->
                AirGapBadgeState("SOFTWARE FALLBACK", HonestStatusLevel.PARTIAL)
        }
    }
    return resolveKeystoreSecurityBadge(securityLevel, strongBoxBacked = false)
}

internal fun resolveThermalValueColor(
    thermalLevel: MobileThermalLevel,
    overrideActive: Boolean = false
): Color = when {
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
    val valueColor: Color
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

private fun statusColorForNonComposable(level: HonestStatusLevel): Color = when (level) {
    HonestStatusLevel.VERIFIED -> SelfwareColors.StatusVerified
    HonestStatusLevel.PARTIAL -> SelfwareColors.StatusPartial
    HonestStatusLevel.BLOCKED -> SelfwareColors.StatusBlocked
    HonestStatusLevel.INFO -> SelfwareColors.StatusInfo
    HonestStatusLevel.NEUTRAL -> SelfwareColors.TextMuted
}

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
        statusColorForNonComposable(bioLevel)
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
 *    with fail-closed schema validation via [StrictPrivacySnapshotParser] (`P1 #8`) & `UNKNOWN_BLOCKED` decoding
 * 2. Live OS-level kernel counter via `TrafficStats.getUidTxBytes(Process.myUid())` / `getUidRxBytes`
 *    plus [AirGapNetworkController] socket telemetry
 * 3. Air-Gap Hard Lock & Optional Sovereign LAN Pairing toggles wired through BOTH [AirGapNetworkController]
 *    and [AirGapTransferPolicyController] so toggling Air-Gap Hard Lock ON immediately aborts active transfers
 *    and awaits quiescence (`P0 #2`)
 * 4. Android StrongBox / Hardware TEE Keystore provenance & runtime `allowBackup` / `data_extraction_rules.xml` attestation
 * 5. Real-world [DeviceConditionsCard] sensor & simulation honesty telemetry
 * 6. Per-Micro-App interface permission Grant & Take-Back (Revoke) toggles + Panic Kill-Switch + Device Endpoint Prompt Preview.
 */
@OptIn(ExperimentalLayoutApi::class, ExperimentalComposeUiApi::class)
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
    deviceConditions: DeviceConditionSnapshot? = null,
    onRefreshConditions: (() -> Unit)? = null,
    onTriggerBiometric: (() -> Unit)? = null,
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
    keystoreSecurityLevel: KeystoreSecurityLevel? = null,
    keystoreProvenance: StrongBoxKeystoreManager.KeyProvenance? = null,
    vaultCipherAttested: String? = null,
    client: SelfwareSubstrateClient? = null,
    onLedgerWitnessed: ((PrivacyLedger, Long, Long?) -> Unit)? = null,
    networkController: AirGapNetworkController = AirGapNetworkController.shared,
    transferPolicyController: AirGapTransferPolicyController = AirGapTransferPolicyController.global,
    reduceMotion: Boolean = false
) {
    val context = LocalContext.current
    val view = LocalView.current
    val scope = rememberCoroutineScope()
    val socketTelemetry by networkController.telemetryFlow.collectAsState()
    val cloudBackupBadge = remember(context) {
        val (allowBackupSet, vaultExcluded) = measureAndroidCloudBackupState(context)
        resolveAndroidCloudBackupBadge(
            allowBackupFlagSet = allowBackupSet,
            vaultExcludedInExtractionRules = vaultExcluded
        )
    }
    var uidTxBytes by remember(client) {
        mutableLongStateOf(deviceConditions?.uidTxBytes ?: OsSocketWitnessSnapshot.UNSUPPORTED_BYTES)
    }
    var uidRxBytes by remember(client) {
        mutableLongStateOf(deviceConditions?.uidRxBytes ?: OsSocketWitnessSnapshot.UNSUPPORTED_BYTES)
    }
    var witnessedLedger by remember(client, airGapHardLock) { mutableStateOf<PrivacyLedger?>(null) }
    var lastQuiescenceReceipt by remember { mutableStateOf<AirGapQuiescenceReceipt?>(null) }

    // P0 #2, P2 & U3: Ensure AirGapNetworkController & AirGapTransferPolicyController mirror airGapHardLock
    // AND witness live OS TrafficStats off the main thread on Dispatchers.IO whenever client, ledger, airGapHardLock, or pairing state updates.
    LaunchedEffect(client, ledger, airGapHardLock, sovereignLanPairingEnabled) {
        if (airGapHardLock) {
            val receipt = withContext(Dispatchers.IO) {
                networkController.engageHardLock()
                transferPolicyController.engageHardLockAndAwaitQuiescence()
            }
            if (receipt.cancelledCount > 0) {
                lastQuiescenceReceipt = receipt
            }
        } else {
            networkController.unlockPrivateLanWindow()
            transferPolicyController.setAirGapMode(
                hardLock = false,
                allowDownloadsOrLan = true
            )
        }
        if (client != null) {
            val (snap, recorded, postLockDelta) = withContext(Dispatchers.IO) {
                val s = runCatching { client.osSocketInspector.inspectUidTrafficStats() }
                    .getOrElse { err ->
                        design.selfware.substrate.bridge.WitnessDiagnosticLogger.recordDowngrade(
                            "PrivacyLedgerScreen.inspectUidTrafficStats",
                            err
                        )
                        OsSocketWitnessSnapshot.UNSUPPORTED
                    }
                val updated = runCatching {
                    client.recordOsTrafficStatsWitness(
                        airGapHardLock = airGapHardLock,
                        inspector = OsSocketTrafficStatsInspector { s }
                    )
                }.onFailure { err ->
                    design.selfware.substrate.bridge.WitnessDiagnosticLogger.recordDowngrade(
                        "PrivacyLedgerScreen.recordOsTrafficStatsWitness",
                        err
                    )
                }.getOrNull()
                val delta = if (s.uidTxBytes >= 0L) client.postLockUidTxDeltaFor(s.uidTxBytes) else null
                Triple(s, updated, delta)
            }
            uidTxBytes = snap.uidTxBytes
            uidRxBytes = snap.uidRxBytes
            if (recorded != null) {
                witnessedLedger = recorded
                onLedgerWitnessed?.invoke(recorded, snap.uidTxBytes, postLockDelta)
            }
        } else if (deviceConditions == null) {
            val snap = withContext(Dispatchers.IO) {
                OsSocketTrafficStatsInspector.DEFAULT.inspectUidTrafficStats()
            }
            uidTxBytes = snap.uidTxBytes
            uidRxBytes = snap.uidRxBytes
        }
    }

    val effectiveDecodeState: PrivacyDecodeState? = remember(ledgerDecodeState, rawLedgerJson) {
        ledgerDecodeState ?: rawLedgerJson?.let { StrictPrivacySnapshotParser.parseFailClosed(it) }
    }
    val isTelemetryInvalidBlocked = effectiveDecodeState is PrivacyDecodeState.UnknownBlocked
    val effectiveLedger = selectEffectiveWitnessedPrivacyLedger(
        ledger = ledger,
        witnessedLedger = witnessedLedger,
        decodeState = effectiveDecodeState
    )

    val effectiveUidTxBytes = if (client != null) uidTxBytes else (deviceConditions?.uidTxBytes ?: uidTxBytes)
    val effectiveUidRxBytes = if (client != null) uidRxBytes else (deviceConditions?.uidRxBytes ?: uidRxBytes)
    val txKnown = effectiveUidTxBytes >= 0L
    val effectivePostLockUidTxDelta: Long? = when {
        !airGapHardLock -> null
        !txKnown -> null
        client != null -> client.postLockUidTxDeltaFor(effectiveUidTxBytes)
        else -> null
    }

    val badgeState = resolvePrivacyLedgerBadge(
        ledger = effectiveLedger,
        airGapHardLock = airGapHardLock,
        sovereignLanPairingEnabled = sovereignLanPairingEnabled,
        uidTxBytes = effectiveUidTxBytes,
        ledgerMeasured = ledgerMeasured && client != null,
        decodeState = effectiveDecodeState,
        postLockUidTxDelta = effectivePostLockUidTxDelta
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
            .semantics { testTagsAsResourceId = true }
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
                    size = PhiMascotSize.COMPACT,
                    reduceMotion = reduceMotion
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
                                "Unexpected egress or unverified telemetry observed in Rust core or Android TrafficStats."
                            airGapHardLock ->
                                "Air-gap lock enabled; OS egress counter unmeasured on this runtime."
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
                    effectiveLedger.cloudBytesSent > 0L -> "Measured ${formatBytes(effectiveLedger.cloudBytesSent)}"
                    effectiveLedger.isFailClosedBlocked || !effectiveLedger.isAuthoritativeMeasuredZeroCloud -> "UNKNOWN / BLOCKED"
                    !ledgerMeasured || !zeroEgressVerified -> "Unmeasured"
                    else -> "Measured 0 B"
                },
                valueColor = when {
                    isTelemetryInvalidBlocked ||
                        effectiveLedger.cloudBytesSent > 0L ||
                        effectiveLedger.isFailClosedBlocked ||
                        !effectiveLedger.isAuthoritativeMeasuredZeroCloud ->
                        HonestStatusLevel.BLOCKED.textColor()
                    !ledgerMeasured || !zeroEgressVerified -> HonestStatusLevel.PARTIAL.textColor()
                    else -> HonestStatusLevel.VERIFIED.textColor()
                }
            )
            val authoritativeLan = resolveAuthoritativeLanByteAccounting(
                ledger = effectiveLedger,
                ledgerMeasured = ledgerMeasured,
                socketTelemetry = socketTelemetry,
                hasCoreBridgeBound = networkController.hasCoreBridgeBound
            )
            MetricLine(
                label = "Private LAN Bytes Sent / RX",
                value = when {
                    isTelemetryInvalidBlocked -> PrivacyDecodeState.UnknownBlocked.BLOCKED_BADGE_LABEL
                    authoritativeLan.failClosedBlocked -> "UNKNOWN / BLOCKED"
                    !ledgerMeasured -> "UNMEASURED"
                    else -> "${formatBytes(authoritativeLan.lanTxBytes)} / ${formatBytes(authoritativeLan.lanRxBytes)}"
                },
                valueColor = when {
                    isTelemetryInvalidBlocked || authoritativeLan.failClosedBlocked ->
                        HonestStatusLevel.BLOCKED.textColor()
                    !ledgerMeasured -> HonestStatusLevel.PARTIAL.textColor()
                    else -> SelfwareColors.TextPrimary
                }
            )
            MetricLine(
                label = "TX Accounting Basis",
                value = authoritativeLan.txAccountingBasis,
                valueColor = SelfwareColors.TextSecondary
            )
            MetricLine(
                label = "Controller Model Download RX",
                value = formatBytes(authoritativeLan.modelDownloadRxBytes),
                valueColor = SelfwareColors.TextPrimary
            )
            MetricLine(
                label = "Controller Active Tasks",
                value = "${socketTelemetry.activeTaskCount} active · ${socketTelemetry.blockedRequests} blocked",
                valueColor = if (airGapHardLock && socketTelemetry.activeTaskCount == 0) {
                    HonestStatusLevel.VERIFIED.textColor()
                } else {
                    SelfwareColors.StatusInfo
                }
            )
            HorizontalDivider(color = SelfwareColors.Hairline)
            MetricLine(
                label = "Post-Lock UID TX Delta (Hard Lock)",
                value = when {
                    !airGapHardLock -> "UNLOCKED"
                    effectivePostLockUidTxDelta == null || effectivePostLockUidTxDelta < 0L -> "UNMEASURED"
                    else -> formatBytes(effectivePostLockUidTxDelta)
                },
                valueColor = when {
                    !airGapHardLock -> SelfwareColors.StatusInfo
                    effectivePostLockUidTxDelta == null || effectivePostLockUidTxDelta < 0L -> HonestStatusLevel.PARTIAL.textColor()
                    effectivePostLockUidTxDelta == 0L -> HonestStatusLevel.VERIFIED.textColor()
                    else -> HonestStatusLevel.BLOCKED.textColor()
                }
            )
            MetricLine(
                label = "OS UID TX Bytes (TrafficStats)",
                value = if (txKnown) formatBytes(effectiveUidTxBytes) else "UNSUPPORTED",
                valueColor = resolveCumulativeUidTxRowStatusLevel(
                    uidTxBytes = effectiveUidTxBytes,
                    airGapHardLock = airGapHardLock,
                    postLockUidTxDelta = effectivePostLockUidTxDelta
                ).textColor()
            )
            MetricLine(
                label = "OS UID RX Bytes (TrafficStats)",
                value = if (effectiveUidRxBytes >= 0L) formatBytes(effectiveUidRxBytes) else "UNSUPPORTED",
                valueColor = SelfwareColors.TextPrimary
            )
            OutlinedButton(
                onClick = {
                    SelfwareHaptics.tap(view)
                    if (client != null) {
                        scope.launch {
                            val (snap, updated, postLockDelta) = withContext(Dispatchers.IO) {
                                val s = runCatching { client.osSocketInspector.inspectUidTrafficStats() }
                                    .getOrElse { err ->
                                        design.selfware.substrate.bridge.WitnessDiagnosticLogger.recordDowngrade(
                                            "PrivacyLedgerScreen.reverifyButton.inspectUidTrafficStats",
                                            err
                                        )
                                        OsSocketWitnessSnapshot.UNSUPPORTED
                                    }
                                val rec = runCatching {
                                    client.recordOsTrafficStatsWitness(
                                        airGapHardLock = airGapHardLock,
                                        inspector = OsSocketTrafficStatsInspector { s }
                                    )
                                }.onFailure { err ->
                                    design.selfware.substrate.bridge.WitnessDiagnosticLogger.recordDowngrade(
                                        "PrivacyLedgerScreen.reverifyButton",
                                        err
                                    )
                                }.getOrNull()
                                val delta = if (s.uidTxBytes >= 0L) client.postLockUidTxDeltaFor(s.uidTxBytes) else null
                                Triple(s, rec, delta)
                            }
                            uidTxBytes = snap.uidTxBytes
                            uidRxBytes = snap.uidRxBytes
                            if (updated != null) {
                                witnessedLedger = updated
                                onLedgerWitnessed?.invoke(updated, snap.uidTxBytes, postLockDelta)
                            }
                            onRefresh()
                        }
                    } else {
                        scope.launch {
                            val snap = withContext(Dispatchers.IO) {
                                OsSocketTrafficStatsInspector.DEFAULT.inspectUidTrafficStats()
                            }
                            uidTxBytes = snap.uidTxBytes
                            uidRxBytes = snap.uidRxBytes
                            onRefresh()
                        }
                    }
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
                                    runCatching { client?.engageAirGapHardLockBaseline() }
                                    networkController.engageHardLock()
                                    transferPolicyController.engageHardLockAndAwaitQuiescence()
                                }
                                lastQuiescenceReceipt = receipt
                            }
                            onPrivacyModeChanged(PrivacyMode.SOVEREIGN_DEVICE_ONLY)
                        } else {
                            lastQuiescenceReceipt = null
                            networkController.unlockPrivateLanWindow()
                            transferPolicyController.setAirGapMode(
                                hardLock = false,
                                allowDownloadsOrLan = true
                            )
                            onPrivacyModeChanged(
                                if (sovereignLanPairingEnabled) PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING
                                else PrivacyMode.SOVEREIGN_DEVICE_ONLY
                            )
                        }
                    },
                    modifier = Modifier
                        .m3TouchTarget()
                        .semantics { contentDescription = "Air-Gap Hard Lock" }
                        .testTag("privacy_switch_airgap_hard_lock"),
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
                        "RFC-1918 LAN Ed25519 + Hardware-Attested Pairing sync with your own desktop Selfware workstation. Never touches cloud endpoints.",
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
                            onPrivacyModeChanged(PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING)
                        } else {
                            onPrivacyModeChanged(PrivacyMode.SOVEREIGN_DEVICE_ONLY)
                        }
                    },
                    modifier = Modifier
                        .m3TouchTarget()
                        .semantics { contentDescription = "Sovereign LAN Pairing (Optional)" }
                        .testTag("privacy_switch_sovereign_lan_pairing"),
                    colors = SwitchDefaults.colors(checkedThumbColor = SelfwareColors.PhiAmber)
                )
            }
        }

        // 3. 4-Bit RotatedQ4_0 GPU KV Cache Telemetry
        LedgerCard {
            val kvBadge = resolveKvTelemetryBadge(effectiveLedger.kvPrecision)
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
                    kvBadge.label,
                    kvBadge.level,
                    modifier = Modifier.align(Alignment.CenterVertically)
                )
            }
            MetricLine("KV Precision", effectiveLedger.kvPrecision?.label ?: "UNMEASURED", SelfwareColors.TextPrimary)
            MetricLine(
                "KV Cache Footprint",
                effectiveLedger.kvCacheBytes?.let(::formatBytes) ?: "UNMEASURED",
                SelfwareColors.TextPrimary
            )
            MetricLine(
                "Compression vs F16",
                formatKvCompressionRow(effectiveLedger.kvCompressionRatio, effectiveLedger.kvPrecision),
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
            val effectiveCipherAttested = vaultCipherAttested ?: parseVaultCipherAttested(rawLedgerJson)
            val vaultCipher = if (isTelemetryInvalidBlocked) {
                AirGapBadgeState(PrivacyDecodeState.UnknownBlocked.BLOCKED_BADGE_LABEL, HonestStatusLevel.BLOCKED)
            } else {
                resolveVaultCipherBadge(effectiveLedger.vaultEncrypted, effectiveCipherAttested)
            }
            MetricLine(
                label = "Vault Cipher",
                value = vaultCipher.label,
                valueColor = vaultCipher.level.textColor()
            )
            MetricLine(
                label = "Android Cloud Backup",
                value = cloudBackupBadge.label,
                valueColor = cloudBackupBadge.level.textColor()
            )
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

        // 6. Real-World Device Conditions & Air-Gap Invariance Telemetry
        if (deviceConditions != null) {
            DeviceConditionsCard(
                snapshot = deviceConditions,
                airGapHardLock = airGapHardLock,
                cloudBytesSent = effectiveLedger.cloudBytesSent,
                lanBytesSent = effectiveLedger.lanBytesSent,
                ledgerMeasured = ledgerMeasured && effectiveLedger.isAuthoritativeMeasuredZeroCloud,
                postLockUidTxDelta = effectivePostLockUidTxDelta,
                lanBytesMeasured = effectiveLedger.lanBytesMeasured,
                onRefreshConditions = onRefreshConditions,
                onTriggerBiometric = onTriggerBiometric
            )
        }

        // 7. Per-Micro-App Device Interface Permission Toggles, Grant & Take Back (Revoke) + Kill-Switch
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
                        val level = when (cap.status) {
                            "available" -> HonestStatusLevel.VERIFIED
                            "unmeasured" -> HonestStatusLevel.PARTIAL
                            else -> HonestStatusLevel.NEUTRAL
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
                    val statusBadge = resolveInterfaceStatusBadge(entry.status)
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

        // 8. Live Device-Specific Endpoint Prompt Preview (OS Type, Exact Version/API, Device Model)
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
                    label = when {
                        isTelemetryInvalidBlocked || effectiveLedger.isTelemetrySchemaOrBridgeBlocked -> "UNKNOWN / BLOCKED"
                        effectiveLedger.cloudBytesSent > 0L -> "EGRESS · ${formatBytes(effectiveLedger.cloudBytesSent)}"
                        airGapHardLock && (effectivePostLockUidTxDelta ?: 0L) > 0L ->
                            "OS EGRESS · ${formatBytes(effectivePostLockUidTxDelta ?: 0L)}"
                        !zeroEgressVerified ||
                            !ledgerMeasured ||
                            !effectiveLedger.isAuthoritativeMeasuredZeroCloud ||
                            !txKnown ||
                            effectivePostLockUidTxDelta != 0L -> "UNMEASURED"
                        else -> "MEASURED 0 B"
                    },
                    level = when {
                        isTelemetryInvalidBlocked ||
                            effectiveLedger.isTelemetrySchemaOrBridgeBlocked ||
                            effectiveLedger.cloudBytesSent > 0L ||
                            (airGapHardLock && (effectivePostLockUidTxDelta ?: 0L) > 0L) ->
                            HonestStatusLevel.BLOCKED
                        !zeroEgressVerified ||
                            !ledgerMeasured ||
                            !effectiveLedger.isAuthoritativeMeasuredZeroCloud ||
                            !txKnown ||
                            effectivePostLockUidTxDelta != 0L -> HonestStatusLevel.PARTIAL
                        else -> HonestStatusLevel.VERIFIED
                    },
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
                    HonestStatusBadge(devicePromptPreview.computeBackend, HonestStatusLevel.INFO)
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

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun DeviceConditionsCard(
    snapshot: DeviceConditionSnapshot,
    airGapHardLock: Boolean,
    cloudBytesSent: Long = 0L,
    lanBytesSent: Long = 0L,
    ledgerMeasured: Boolean = false,
    postLockUidTxDelta: Long? = null,
    lanBytesMeasured: Boolean = true,
    onRefreshConditions: (() -> Unit)? = null,
    onTriggerBiometric: (() -> Unit)? = null
) {
    val view = LocalView.current
    val display = resolveDeviceConditionsDisplay(snapshot)
    LedgerCard {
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
                ledgerMeasured = ledgerMeasured,
                postLockUidTxDelta = postLockUidTxDelta,
                lanBytesMeasured = lanBytesMeasured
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
            valueColor = resolveCumulativeUidTxRowStatusLevel(
                uidTxBytes = snapshot.uidTxBytes,
                airGapHardLock = airGapHardLock,
                postLockUidTxDelta = postLockUidTxDelta
            ).textColor()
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
    valueColor: Color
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

internal fun resolveInterfaceStatusBadge(status: String): Pair<String, HonestStatusLevel> =
    when (status) {
        "available" -> "AVAILABLE" to HonestStatusLevel.VERIFIED
        "permission_required" -> "PERMISSION REQ" to HonestStatusLevel.INFO
        "disabled_by_user" -> "DISABLED BY USER" to HonestStatusLevel.PARTIAL
        "restricted_by_airgap", "restricted_by_air_gap" -> "AIR-GAP LOCK" to HonestStatusLevel.PARTIAL
        "unmeasured" -> "UNMEASURED" to HonestStatusLevel.PARTIAL
        else -> "ABSENT" to HonestStatusLevel.NEUTRAL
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
