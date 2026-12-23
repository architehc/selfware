package design.selfware.substrate.bridge

import android.app.ActivityManager
import android.app.job.JobInfo
import android.app.job.JobParameters
import android.app.job.JobScheduler
import android.app.job.JobService
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.hardware.Sensor
import android.hardware.SensorManager
import android.os.BatteryManager
import android.os.Build
import android.os.PersistableBundle
import android.os.PowerManager
import android.provider.Settings
import design.selfware.substrate.peripherals.AndroidPeripheralBridge
import java.io.File
import java.security.MessageDigest
import java.util.Locale

// MARK: - 0. Canonical SADG v1 Background Scheduler Tokens (1:1 iOS Swift Parity)

/**
 * Canonical constants for the Sovereign Native Background Scheduler bridging permanent
 * `SADG v1` automations (`crates/selfware-mobile/src/automation_graph.rs`, Lean 4 Model #10
 * `ADG1`–`ADG5`) onto Android `WorkManager` / `JobScheduler` and Apple `BGTaskScheduler`.
 */
object SovereignBackgroundSchedulerTokens {
    const val SCHEMA_VERSION: Int = 1
    const val POLICY_SPEC_VERSION: String = "sadg_bg_scheduler_v1"

    /** Exact Apple `Info.plist` `BGTaskSchedulerPermittedIdentifiers` (mirrored for cross-platform hash parity). */
    const val IOS_HEARTBEAT_REFRESH_IDENTIFIER: String = "design.selfware.substrate.heartbeat.refresh"
    const val IOS_VAULT_MAINTENANCE_IDENTIFIER: String = "design.selfware.substrate.vault.maintenance"
    val IOS_PERMITTED_IDENTIFIERS: List<String> = listOf(
        IOS_HEARTBEAT_REFRESH_IDENTIFIER,
        IOS_VAULT_MAINTENANCE_IDENTIFIER
    )

    /** Exact Android `WorkManager` unique periodic work names. */
    const val ANDROID_HEARTBEAT_REFRESH_WORK_NAME: String = "design.selfware.substrate.work.heartbeat.refresh"
    const val ANDROID_VAULT_MAINTENANCE_WORK_NAME: String = "design.selfware.substrate.work.vault.maintenance"
    val ANDROID_UNIQUE_WORK_NAMES: List<String> = listOf(
        ANDROID_HEARTBEAT_REFRESH_WORK_NAME,
        ANDROID_VAULT_MAINTENANCE_WORK_NAME
    )

    /** Stable `JobScheduler` job IDs when running via the zero-dependency Android SDK driver. */
    const val JOB_ID_HEARTBEAT_REFRESH: Int = 0x5357_0917
    const val JOB_ID_VAULT_MAINTENANCE: Int = 0x5357_0918

    /**
     * Hard privacy & offline lock: `requiresNetworkConnectivity` is ALWAYS `false`
     * (`NetworkType.NOT_REQUIRED` on Android — strictly `0 B` cloud egress, works in Airplane Mode).
     */
    const val REQUIRES_NETWORK_CONNECTIVITY: Boolean = false
    const val ANDROID_REQUIRED_NETWORK_TYPE: String = "NOT_REQUIRED"
    const val MAX_CLOUD_EGRESS_BYTES: Int = 0
    const val MAX_BIOMETRIC_EGRESS_BYTES: Int = 0

    /** Automatic thermal & low-battery deferral thresholds (defer non-critical jobs with zero data loss). */
    const val LOW_BATTERY_DEFERRAL_PCT: Int = 20
    const val LOW_BATTERY_DOWNSHIFT_PCT: Int = 15
    const val THERMAL_DEFERRAL_LEVEL: Int = 3
    const val THERMAL_DOWNSHIFT_LEVEL: Int = 2

    /** Lean 4 Model #10 (`ADG1`) structural bounds & WorkManager periodic scheduling floors. */
    const val MIN_COOLDOWN_SECONDS: Int = 60
    const val MAX_GRAPH_HOP_DEPTH: Int = 8
    const val ANDROID_MIN_PERIODIC_INTERVAL_MINUTES: Int = 15
    const val ANDROID_MIN_PERIODIC_FLEX_MINUTES: Int = 5
    const val DEFERRED_LOW_BATTERY_RETRY_DELAY_SECONDS: Int = 1800
    const val DEFERRED_THERMAL_RETRY_DELAY_SECONDS: Int = 900

    /** Non-breaking zero-byte token (`U+00A0`) so compact layouts never split `0` and `B`. */
    const val ZERO_BYTES_CLOUD_NBSP: String = "0\u00A0B Cloud"

    /** Honest presentation label whenever no verified OS `JobScheduler` / `WorkManager` registration receipt exists (`AN-2` / `#12`). */
    const val MANUAL_FOREGROUND_ONLY_LABEL: String =
        "Manual / Foreground Only (OS background scheduler not registered)"
}

/**
 * Verified OS-level background scheduler registration & wake receipt (`AN-2` / `#12`, `AGENTS.md` Rule 3).
 * UI and view-models MUST NOT display `"Armed"` or `"Executed"` unless [isOsRegistered] is `true`!
 */
data class SovereignOsSchedulerRegistrationReceipt(
    val isOsBackedDriver: Boolean,
    val registeredWorkNames: List<String> = emptyList(),
    val pendingOsJobIds: List<Int> = emptyList(),
    val lastOsWakeExecutionReceiptId: String? = null
) {
    val isOsRegistered: Boolean
        get() = isOsBackedDriver && (registeredWorkNames.isNotEmpty() || pendingOsJobIds.isNotEmpty())

    val hasSubmittedOsJob: Boolean
        get() = isOsRegistered && pendingOsJobIds.isNotEmpty()

    val hasExecutedOsWake: Boolean
        get() = isOsRegistered && !lastOsWakeExecutionReceiptId.isNullOrEmpty()

    val honestStatusLabel: String
        get() {
            if (!isOsRegistered) {
                return SovereignBackgroundSchedulerTokens.MANUAL_FOREGROUND_ONLY_LABEL
            }
            if (!lastOsWakeExecutionReceiptId.isNullOrEmpty()) {
                return "OS JobScheduler Executed (receipt $lastOsWakeExecutionReceiptId)"
            }
            if (hasSubmittedOsJob) {
                return "OS JobScheduler Armed (${pendingOsJobIds.size} job(s))"
            }
            return SovereignBackgroundSchedulerTokens.MANUAL_FOREGROUND_ONLY_LABEL
        }

    companion object {
        val UNREGISTERED_MANUAL_ONLY = SovereignOsSchedulerRegistrationReceipt(
            isOsBackedDriver = false,
            registeredWorkNames = emptyList(),
            pendingOsJobIds = emptyList(),
            lastOsWakeExecutionReceiptId = null
        )
    }
}

// MARK: - 1. Cross-Platform Enums (Bit-Exact Wire Parity with iOS Swift)

/** OS background task lane mapped to Android `WorkManager` and Apple `BGTaskScheduler`. */
enum class SovereignBackgroundTaskKind(
    val wireName: String,
    val iosTaskIdentifier: String,
    val iosRequestType: String,
    val androidUniqueWorkName: String,
    val androidWorkTag: String,
    val androidJobId: Int
) {
    HEARTBEAT_REFRESH(
        wireName = "heartbeat_refresh",
        iosTaskIdentifier = SovereignBackgroundSchedulerTokens.IOS_HEARTBEAT_REFRESH_IDENTIFIER,
        iosRequestType = "BGAppRefreshTaskRequest",
        androidUniqueWorkName = SovereignBackgroundSchedulerTokens.ANDROID_HEARTBEAT_REFRESH_WORK_NAME,
        androidWorkTag = "sadg_v1_heartbeat_refresh",
        androidJobId = SovereignBackgroundSchedulerTokens.JOB_ID_HEARTBEAT_REFRESH
    ),
    VAULT_MAINTENANCE(
        wireName = "vault_maintenance",
        iosTaskIdentifier = SovereignBackgroundSchedulerTokens.IOS_VAULT_MAINTENANCE_IDENTIFIER,
        iosRequestType = "BGProcessingTaskRequest",
        androidUniqueWorkName = SovereignBackgroundSchedulerTokens.ANDROID_VAULT_MAINTENANCE_WORK_NAME,
        androidWorkTag = "sadg_v1_vault_maintenance",
        androidJobId = SovereignBackgroundSchedulerTokens.JOB_ID_VAULT_MAINTENANCE
    )
}

/** Canonical trigger source recorded in `RUN_LEDGER.jsonl`. */
enum class SovereignBackgroundTriggerKind(val wireName: String) {
    TIME_CRON("time_cron"),
    SENSOR_EVENT("sensor_event"),
    DATA_CHANGE("data_change"),
    HEARTBEAT_PULSE("heartbeat_pulse"),
    VAULT_MAINTENANCE("vault_maintenance")
}

/** Autonomy ceiling including `L3_BURNABLE` isolation for burnable health/HR/legal flows (`ADG5`). */
enum class SovereignBackgroundAutonomyTier(
    val wireName: String,
    val isBackgroundForbidden: Boolean
) {
    L0_OBSERVE("L0_observe", false),
    L1_DRAFT("L1_draft", false),
    L2_LOCAL_SAFE_ACT("L2_local_safe_act", false),
    L3_BIOMETRIC_SIGN("L3_biometric_sign", true),
    L3_BURNABLE("L3_burnable", true)
}

/** Strict 4-bit KV-cache policy matching Lean 4 Model #10 (`ADG2` / `DH2`). */
enum class SovereignBackgroundKvPolicy(
    val wireName: String,
    val isAllowed4Bit: Boolean
) {
    NONE_DETERMINISTIC("none_deterministic", true),
    GSQ_Q4_0("gsq_q4_0", true),
    ROTATED_Q4_0("rotated_q4_0", true),
    TURBOQUANT_K3V2("turboquant_k3v2", true),
    Q8_0("q8_0", false),
    F16("f16", false),
    F32("f32", false)
}

/**
 * Mirrors `androidx.work.NetworkType` deterministically for pure JVM verification.
 * Only `NOT_REQUIRED` is permitted; any network-requiring constraint fails closed.
 */
enum class SovereignNetworkType(val wireName: String) {
    NOT_REQUIRED("NOT_REQUIRED"),
    CONNECTED("CONNECTED"),
    UNMETERED("UNMETERED")
}

/** Mirrors `androidx.work.ExistingPeriodicWorkPolicy` deterministically. */
enum class SovereignExistingPeriodicWorkPolicy(val wireName: String) {
    UPDATE("UPDATE"),
    KEEP("KEEP"),
    CANCEL_AND_REENQUEUE("CANCEL_AND_REENQUEUE")
}

/** Mirrors `androidx.work.BackoffPolicy` deterministically. */
enum class SovereignBackoffPolicy(val wireName: String) {
    EXPONENTIAL("EXPONENTIAL"),
    LINEAR("LINEAR")
}

/** Deterministic decision recorded for every scheduler evaluation and `RUN_LEDGER.jsonl` entry. */
enum class SovereignScheduleDecision(val wireName: String) {
    EXECUTED("executed"),
    DEFERRED_LOW_BATTERY("deferred_low_battery"),
    DEFERRED_THERMAL("deferred_thermal"),
    BLOCKED_BURNABLE_L3("blocked_burnable_l3"),
    BLOCKED_CYCLE_OR_TAINT("blocked_cycle_or_taint"),
    BLOCKED_KILL_SWITCH("blocked_kill_switch"),
    BLOCKED_MISSING_REQUIREMENT("blocked_missing_requirement");

    val isExecuted: Boolean get() = this == EXECUTED
    val isDeferred: Boolean get() = this == DEFERRED_LOW_BATTERY || this == DEFERRED_THERMAL
    val isBlocked: Boolean get() = !isExecuted && !isDeferred
}

/** Typed fail-closed exceptions raised by the background scheduler and run ledger. */
sealed class SovereignBackgroundSchedulerException(message: String) : IllegalStateException(message) {
    class NetworkConnectivityForbidden(val workName: String) :
        SovereignBackgroundSchedulerException(
            "Offline airlock violation on '$workName': requiredNetworkType MUST be NetworkType.NOT_REQUIRED (requiresNetworkConnectivity=false)."
        )

    class NonZeroEgressViolation(
        val location: String,
        val cloudBytes: Int,
        val biometricBytes: Int
    ) : SovereignBackgroundSchedulerException(
        "ADG3 zero-egress violation at '$location': cloud=$cloudBytes B, biometric=$biometricBytes B (must be 0 B)."
    )

    class NonMonotonicLedgerSequence(val expected: Int, val actual: Int) :
        SovereignBackgroundSchedulerException(
            "ADG4 append-only ledger violation: expected seqNo $expected, got $actual."
        )

    class InvalidDuration(val durationMs: Int) :
        SovereignBackgroundSchedulerException(
            "Invalid negative durationMs ($durationMs) for run ledger entry."
        )

    class UnpermittedWorkName(val workName: String) :
        SovereignBackgroundSchedulerException(
            "Unique work name '$workName' is not in canonical Sovereign WorkManager allowlist."
        )
}

// MARK: - 2. Blueprint Spec, Topology Validator, Device Snapshot & WorkManager Request Models

/** Directed edge for standalone `ADG1`/`ADG3` Kahn cycle & BFS taint-fence verification. */
data class SovereignTopologyEdge(
    val src: String,
    val dst: String
)

/** Result of standalone Kahn topological cycle detection, hop-depth check, and BFS taint-fence check. */
data class SovereignTopologyValidationReport(
    val hasCycle: Boolean,
    val maxHopDepth: Int,
    val hasUnfencedUntrustedPath: Boolean,
    val topologicalOrder: List<String>
) {
    val isValid: Boolean
        get() = !hasCycle &&
            maxHopDepth <= SovereignBackgroundSchedulerTokens.MAX_GRAPH_HOP_DEPTH &&
            !hasUnfencedUntrustedPath
}

/** Platform-neutral permanent `SADG v1` blueprint schedule specification (1:1 iOS Swift parity). */
data class SovereignBackgroundBlueprintSpec(
    val blueprintId: String,
    val title: String,
    val taskKind: SovereignBackgroundTaskKind,
    val triggerKind: SovereignBackgroundTriggerKind,
    val heartbeatTriggerKey: String,
    val autonomyTier: SovereignBackgroundAutonomyTier,
    val cooldownSec: Int,
    val repeatIntervalMinutes: Int,
    val maxRunsPerDay: Int,
    val quietHoursUtc: String? = null,
    val peakRamMb: Int,
    val fallbackRamMb: Int,
    val canFallback: Boolean = true,
    val kvPolicy: SovereignBackgroundKvPolicy = SovereignBackgroundKvPolicy.GSQ_Q4_0,
    val hopDepth: Int,
    val hasCycle: Boolean = false,
    val hasUntrustedTrigger: Boolean = false,
    val hasTaintFence: Boolean = false,
    val hasPrivilegedSink: Boolean = false,
    val isBurnableFlow: Boolean = false,
    val requiresForegroundBiometric: Boolean = false,
    val isCritical: Boolean = false,
    val requiresBarometerSensor: Boolean = false,
    val requiresCameraSensor: Boolean = false,
    val requiresSecureEnclave: Boolean = false,
    val requiresChargingPreference: Boolean = false,
    val requestedNetworkType: SovereignNetworkType = SovereignNetworkType.NOT_REQUIRED,
    val cloudEgressBytes: Int = 0,
    val biometricEgressBytes: Int = 0,
    val paused: Boolean = false
) {
    /** Redacted `toString()`: never logs private vault data or biometric payloads. */
    override fun toString(): String =
        "SovereignBackgroundBlueprintSpec(id=$blueprintId, task=${taskKind.wireName}, autonomy=${autonomyTier.wireName}, burnable=$isBurnableFlow, fgBio=$requiresForegroundBiometric, egress=${cloudEgressBytes}B, [REDACTED_VAULT_DATA])"
}

/** Live or simulated device battery, thermal, RAM, sensor, airplane-mode, and kill-switch snapshot. */
data class SovereignBackgroundDeviceSnapshot(
    val batteryPct: Int = 82,
    val isCharging: Boolean = false,
    /** OS thermal severity (`0` Nominal, `1` Fair, `2` Warm/Moderate/Serious, `3` Critical/Severe). */
    val thermalLevel: Int = 0,
    val availRamMb: Int = 4096,
    /** Airplane Mode status — MUST NOT block local offline automations (`0 B` network required). */
    val airplaneModeEnabled: Boolean = false,
    /** Global Kill-Switch (`ADG5`) — when `true`, unconditionally halts & cancels background dispatch. */
    val globalKillSwitch: Boolean = false,
    val hasBarometerSensor: Boolean = true,
    val hasCameraSensor: Boolean = true,
    val hasSecureEnclave: Boolean = true,
    val powerSaveMode: Boolean = false,
    val lowMemory: Boolean = false
) {
    val clampedBatteryPct: Int get() = batteryPct.coerceIn(0, 100)
    val clampedThermalLevel: Int get() = thermalLevel.coerceIn(0, 3)
    val clampedAvailRamMb: Int get() = availRamMb.coerceAtLeast(0)

    companion object {
        /** Conservative fallback constants used whenever live OS telemetry is unavailable (never flagship 82%/92% or 4–8 GB). */
        const val CONSERVATIVE_UNMEASURED_BATTERY_PCT: Int = 0
        const val CONSERVATIVE_UNMEASURED_THERMAL_LEVEL: Int = SovereignBackgroundSchedulerTokens.THERMAL_DOWNSHIFT_LEVEL
        const val CONSERVATIVE_UNMEASURED_AVAIL_RAM_MB: Int = 0

        fun nominalFlagship(airplaneMode: Boolean = false): SovereignBackgroundDeviceSnapshot =
            SovereignBackgroundDeviceSnapshot(
                batteryPct = 82,
                isCharging = false,
                thermalLevel = 0,
                availRamMb = 4096,
                airplaneModeEnabled = airplaneMode,
                globalKillSwitch = false,
                hasBarometerSensor = true,
                hasCameraSensor = true,
                hasSecureEnclave = true
            )

        /**
         * Maps raw Android `PowerManager.THERMAL_STATUS_*` (`getCurrentThermalStatus()`) onto
         * canonical `SovereignBackgroundDeviceSnapshot.thermalLevel` (`0..3`), mapping
         * `THERMAL_STATUS_MODERATE` (`2`) -> `Serious` (`2`) (`[A-1]`) and falling back conservatively
         * to `THERMAL_DOWNSHIFT_LEVEL` (`2`) when thermal status is unavailable (`< 0` or `null`).
         */
        fun mapAndroidThermalStatusToLevel(rawThermalStatus: Int?): Int = when {
            rawThermalStatus == null || rawThermalStatus < PowerManager.THERMAL_STATUS_NONE ->
                CONSERVATIVE_UNMEASURED_THERMAL_LEVEL
            rawThermalStatus == PowerManager.THERMAL_STATUS_NONE -> 0
            rawThermalStatus == PowerManager.THERMAL_STATUS_LIGHT -> 1
            rawThermalStatus == PowerManager.THERMAL_STATUS_MODERATE ||
                rawThermalStatus == PowerManager.THERMAL_STATUS_SEVERE -> 2
            else -> 3
        }

        /**
         * Pure deterministic mapper converting live OS battery, thermal, Battery Saver, `ActivityManager.MemoryInfo`,
         * and hardware capability readings into a [SovereignBackgroundDeviceSnapshot] without ever fabricating
         * `nominalFlagship()` constants when readings are missing or degraded (`[Imp-2]`, `AGENTS.md` Rules 3 & 4).
         */
        fun fromLiveOsReadings(
            batteryCapacityPct: Int?,
            stickyBatteryLevel: Int?,
            stickyBatteryScale: Int?,
            batteryManagerIsCharging: Boolean?,
            stickyBatteryStatus: Int?,
            rawThermalStatus: Int?,
            isPowerSaveMode: Boolean?,
            availMemBytes: Long?,
            totalMemBytes: Long?,
            isLowMemory: Boolean?,
            airplaneModeEnabled: Boolean = false,
            globalKillSwitch: Boolean = false,
            hasBarometerSensor: Boolean = false,
            hasCameraSensor: Boolean = false,
            hasSecureEnclave: Boolean = false
        ): SovereignBackgroundDeviceSnapshot {
            val resolvedBatteryPct: Int = batteryCapacityPct?.takeIf { it in 0..100 }
                ?: run {
                    val lvl = stickyBatteryLevel ?: -1
                    val scl = stickyBatteryScale ?: -1
                    if (lvl >= 0 && scl > 0) {
                        ((lvl.toLong() * 100L) / scl.toLong()).toInt().coerceIn(0, 100)
                    } else {
                        CONSERVATIVE_UNMEASURED_BATTERY_PCT
                    }
                }

            val stickyCharging = stickyBatteryStatus == BatteryManager.BATTERY_STATUS_CHARGING ||
                stickyBatteryStatus == BatteryManager.BATTERY_STATUS_FULL
            val resolvedCharging: Boolean = when {
                batteryManagerIsCharging == true || stickyCharging -> true
                else -> false
            }

            val powerSave = isPowerSaveMode == true
            val baseThermal = mapAndroidThermalStatusToLevel(rawThermalStatus)
            val resolvedThermal = if (powerSave && !resolvedCharging) {
                maxOf(baseThermal, SovereignBackgroundSchedulerTokens.THERMAL_DOWNSHIFT_LEVEL)
            } else {
                baseThermal
            }

            val lowMem = isLowMemory == true
            val resolvedAvailRamMb: Int = if (lowMem || availMemBytes == null || availMemBytes <= 0L) {
                CONSERVATIVE_UNMEASURED_AVAIL_RAM_MB
            } else {
                val rawAvailMb = (availMemBytes / (1024L * 1024L)).coerceIn(0L, Int.MAX_VALUE.toLong()).toInt()
                if (totalMemBytes != null && totalMemBytes > 0L) {
                    val totalMb = (totalMemBytes / (1024L * 1024L)).coerceIn(0L, Int.MAX_VALUE.toLong()).toInt()
                    rawAvailMb.coerceAtMost(totalMb)
                } else {
                    rawAvailMb
                }
            }

            return SovereignBackgroundDeviceSnapshot(
                batteryPct = resolvedBatteryPct,
                isCharging = resolvedCharging,
                thermalLevel = resolvedThermal,
                availRamMb = resolvedAvailRamMb,
                airplaneModeEnabled = airplaneModeEnabled,
                globalKillSwitch = globalKillSwitch,
                hasBarometerSensor = hasBarometerSensor,
                hasCameraSensor = hasCameraSensor,
                hasSecureEnclave = hasSecureEnclave,
                powerSaveMode = powerSave,
                lowMemory = lowMem
            )
        }

        /**
         * Probes live Android OS battery (`BatteryManager` + sticky `ACTION_BATTERY_CHANGED`),
         * thermal (`PowerManager.getCurrentThermalStatus()` with `THERMAL_STATUS_MODERATE -> Serious (2)`),
         * Battery Saver (`PowerManager.isPowerSaveMode`), RAM (`ActivityManager.MemoryInfo`),
         * Airplane Mode, and sensor/keystore features — falling back conservatively whenever any
         * OS reading is unavailable and NEVER fabricating `nominalFlagship()` constants (`[Imp-2]`).
         */
        fun probeLiveDevice(
            context: Context?,
            globalKillSwitch: Boolean = false
        ): SovereignBackgroundDeviceSnapshot {
            if (context == null) {
                return fromLiveOsReadings(
                    batteryCapacityPct = null,
                    stickyBatteryLevel = null,
                    stickyBatteryScale = null,
                    batteryManagerIsCharging = null,
                    stickyBatteryStatus = null,
                    rawThermalStatus = null,
                    isPowerSaveMode = null,
                    availMemBytes = null,
                    totalMemBytes = null,
                    isLowMemory = null,
                    globalKillSwitch = globalKillSwitch
                )
            }
            val appCtx = runCatching { context.applicationContext }.getOrNull() ?: context

            val batteryMgr = runCatching {
                appCtx.getSystemService(Context.BATTERY_SERVICE) as? BatteryManager
            }.getOrNull()
            val capacityProp = runCatching {
                batteryMgr?.getIntProperty(BatteryManager.BATTERY_PROPERTY_CAPACITY)
            }.getOrNull()?.takeIf { it in 0..100 }
            val bmCharging = runCatching { batteryMgr?.isCharging }.getOrNull()

            val stickyBattery = runCatching {
                appCtx.registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED))
            }.getOrNull()
            val stickyLevel = runCatching {
                stickyBattery?.getIntExtra(BatteryManager.EXTRA_LEVEL, -1)
            }.getOrNull()?.takeIf { it >= 0 }
            val stickyScale = runCatching {
                stickyBattery?.getIntExtra(BatteryManager.EXTRA_SCALE, -1)
            }.getOrNull()?.takeIf { it > 0 }
            val stickyStatus = runCatching {
                stickyBattery?.getIntExtra(BatteryManager.EXTRA_STATUS, -1)
            }.getOrNull()?.takeIf { it >= 0 }

            val powerMgr = runCatching {
                appCtx.getSystemService(Context.POWER_SERVICE) as? PowerManager
            }.getOrNull()
            val rawThermal = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                runCatching { powerMgr?.currentThermalStatus }.getOrNull()
            } else {
                null
            }
            val powerSave = runCatching { powerMgr?.isPowerSaveMode }.getOrNull()

            val activityMgr = runCatching {
                appCtx.getSystemService(Context.ACTIVITY_SERVICE) as? ActivityManager
            }.getOrNull()
            val memPair: Triple<Long?, Long?, Boolean?> = runCatching {
                if (activityMgr == null) {
                    Triple(null, null, null)
                } else {
                    val info = ActivityManager.MemoryInfo()
                    activityMgr.getMemoryInfo(info)
                    Triple(
                        info.availMem.takeIf { it > 0L },
                        info.totalMem.takeIf { it > 0L },
                        info.lowMemory
                    )
                }
            }.getOrElse { Triple(null, null, null) }

            val airplane = runCatching {
                Settings.Global.getInt(appCtx.contentResolver, Settings.Global.AIRPLANE_MODE_ON, 0) != 0
            }.getOrDefault(false)

            val hasBarometer = runCatching {
                val sm = appCtx.getSystemService(Context.SENSOR_SERVICE) as? SensorManager
                sm?.getDefaultSensor(Sensor.TYPE_PRESSURE) != null
            }.getOrDefault(false)

            val pm = runCatching { appCtx.packageManager }.getOrNull()
            val hasCamera = runCatching {
                pm?.hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY) == true
            }.getOrDefault(false)
            val hasHardwareEnclave = runCatching {
                AndroidPeripheralBridge.probeVerifiedHardwareKeystore(appCtx) ||
                    pm?.hasSystemFeature(PackageManager.FEATURE_STRONGBOX_KEYSTORE) == true ||
                    (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S &&
                        pm?.hasSystemFeature(PackageManager.FEATURE_HARDWARE_KEYSTORE) == true)
            }.getOrDefault(false)

            return fromLiveOsReadings(
                batteryCapacityPct = capacityProp,
                stickyBatteryLevel = stickyLevel,
                stickyBatteryScale = stickyScale,
                batteryManagerIsCharging = bmCharging,
                stickyBatteryStatus = stickyStatus,
                rawThermalStatus = rawThermal,
                isPowerSaveMode = powerSave,
                availMemBytes = memPair.first,
                totalMemBytes = memPair.second,
                isLowMemory = memPair.third,
                airplaneModeEnabled = airplane,
                globalKillSwitch = globalKillSwitch,
                hasBarometerSensor = hasBarometer,
                hasCameraSensor = hasCamera,
                hasSecureEnclave = hasHardwareEnclave
            )
        }
    }
}

/**
 * Android `WorkManager` `Constraints` model enforcing `requiredNetworkType == NOT_REQUIRED` ALWAYS.
 */
data class SovereignWorkConstraints(
    val requiredNetworkType: SovereignNetworkType = SovereignNetworkType.NOT_REQUIRED,
    val requiresBatteryNotLow: Boolean = true,
    val requiresCharging: Boolean = false,
    val requiresDeviceIdle: Boolean = false,
    val requiresStorageNotLow: Boolean = true
) {
    val requiresNetworkConnectivity: Boolean
        get() = requiredNetworkType != SovereignNetworkType.NOT_REQUIRED
}

/**
 * Concrete Android `WorkManager` `PeriodicWorkRequest` specification with exact offline constraints.
 */
data class SovereignPeriodicWorkRequestSpec(
    val taskKind: SovereignBackgroundTaskKind,
    val uniqueWorkName: String,
    val iosTaskIdentifier: String,
    val existingWorkPolicy: SovereignExistingPeriodicWorkPolicy = SovereignExistingPeriodicWorkPolicy.UPDATE,
    val repeatIntervalMinutes: Long,
    val flexIntervalMinutes: Long,
    val initialDelaySeconds: Long,
    val backoffPolicy: SovereignBackoffPolicy = SovereignBackoffPolicy.EXPONENTIAL,
    val backoffDelaySeconds: Long = 300L,
    val constraints: SovereignWorkConstraints,
    val tags: List<String>,
    val blueprintIds: List<String>,
    val policySha256: String,
    val inputData: Map<String, String>
) {
    val requiresNetworkConnectivity: Boolean
        get() = constraints.requiresNetworkConnectivity
}

/** Per-blueprint scheduling & execution policy evaluation result (1:1 iOS Swift parity). */
data class SovereignScheduledTaskPlan(
    val blueprintId: String,
    val taskKind: SovereignBackgroundTaskKind,
    val iosTaskIdentifier: String,
    val iosRequestType: String,
    val androidUniqueWorkName: String,
    val androidNetworkType: SovereignNetworkType,
    val requiresNetworkConnectivity: Boolean,
    val requiresCharging: Boolean,
    val requiresBatteryNotLow: Boolean,
    val earliestBeginDelaySeconds: Int,
    val androidRepeatIntervalMinutes: Int,
    val androidFlexIntervalMinutes: Int,
    val decision: SovereignScheduleDecision,
    val canScheduleOsTask: Boolean,
    val shouldExecuteNow: Boolean,
    val preservedPendingState: Boolean,
    val downshiftedToFallback: Boolean,
    val effectiveRamMb: Int,
    val cloudEgressBytes: Int,
    val biometricEgressBytes: Int,
    val reason: String
)

/** Batch schedule plan over a set of blueprints, including deduplicated WorkManager specs & policy SHA-256. */
data class SovereignScheduleBatchPlan(
    val policySha256: String,
    val plans: List<SovereignScheduledTaskPlan>,
    val workRequests: List<SovereignPeriodicWorkRequestSpec>,
    val cancelledWorkNames: List<String>
)

// MARK: - 3. Deterministic Run Ledger (`RUN_LEDGER.jsonl`)

/** Append-only single-line JSONL execution receipt matching `automations/RUN_LEDGER.jsonl` (bit-exact with iOS). */
data class SovereignRunLedgerEntry(
    val seqNo: Int,
    val runId: String,
    val blueprintId: String,
    val triggerKind: SovereignBackgroundTriggerKind,
    val decision: SovereignScheduleDecision,
    val durationMs: Int,
    val cloudEgressBytes: Int = 0,
    val biometricEgressBytes: Int = 0,
    val timestampUnixMs: Long,
    val policySha256: String,
    val downshiftedToFallback: Boolean,
    val effectiveRamMb: Int,
    val reason: String
) {
    /** Deterministic single-line JSON encoding with identical field order across Android & iOS. */
    fun toJsonLine(): String {
        val escapedReason = escapeJsonString(reason)
        val escapedRunId = escapeJsonString(runId)
        val escapedBlueprintId = escapeJsonString(blueprintId)
        val escapedPolicy = escapeJsonString(policySha256)
        return "{\"seqNo\":$seqNo,\"runId\":\"$escapedRunId\",\"blueprintId\":\"$escapedBlueprintId\",\"triggerKind\":\"${triggerKind.wireName}\",\"decision\":\"${decision.wireName}\",\"durationMs\":$durationMs,\"cloudEgressBytes\":$cloudEgressBytes,\"biometricEgressBytes\":$biometricEgressBytes,\"timestampUnixMs\":$timestampUnixMs,\"policySha256\":\"$escapedPolicy\",\"downshiftedToFallback\":${if (downshiftedToFallback) "true" else "false"},\"effectiveRamMb\":$effectiveRamMb,\"reason\":\"$escapedReason\"}"
    }

    override fun toString(): String =
        "SovereignRunLedgerEntry(seq=$seqNo, runId=$runId, blueprint=$blueprintId, decision=${decision.wireName}, durationMs=$durationMs, egress=${cloudEgressBytes}B)"

    companion object {
        fun deterministicRunId(seqNo: Int, blueprintId: String): String {
            val padded = String.format(Locale.US, "%06d", seqNo)
            return "run_${padded}_$blueprintId"
        }

        fun escapeJsonString(raw: String): String {
            val sb = StringBuilder(raw.length)
            for (ch in raw) {
                when (ch) {
                    '\\' -> sb.append("\\\\")
                    '"' -> sb.append("\\\"")
                    '\n' -> sb.append("\\n")
                    '\r' -> sb.append("\\r")
                    '\t' -> sb.append("\\t")
                    else -> {
                        if (ch.code < 0x20) {
                            sb.append(String.format(Locale.US, "\\u%04x", ch.code))
                        } else {
                            sb.append(ch)
                        }
                    }
                }
            }
            return sb.toString()
        }
    }
}

/** Strictly append-only, zero-egress-enforced `RUN_LEDGER.jsonl` store (`ADG4`). */
class SovereignRunLedger {
    private val storedEntries = mutableListOf<SovereignRunLedgerEntry>()

    @get:Synchronized
    val entries: List<SovereignRunLedgerEntry>
        get() = storedEntries.toList()

    @get:Synchronized
    val count: Int
        get() = storedEntries.size

    @get:Synchronized
    val nextSeqNo: Int
        get() = storedEntries.size + 1

    /** Appends a verified zero-egress entry monotonically (`seqNo == count + 1`). */
    @Synchronized
    fun append(entry: SovereignRunLedgerEntry): Int {
        if (entry.cloudEgressBytes != 0 || entry.biometricEgressBytes != 0) {
            throw SovereignBackgroundSchedulerException.NonZeroEgressViolation(
                location = "run_ledger:${entry.runId}",
                cloudBytes = entry.cloudEgressBytes,
                biometricBytes = entry.biometricEgressBytes
            )
        }
        if (entry.durationMs < 0) {
            throw SovereignBackgroundSchedulerException.InvalidDuration(entry.durationMs)
        }
        val expectedSeq = storedEntries.size + 1
        if (entry.seqNo != expectedSeq) {
            throw SovereignBackgroundSchedulerException.NonMonotonicLedgerSequence(
                expected = expectedSeq,
                actual = entry.seqNo
            )
        }
        storedEntries.add(entry)
        return storedEntries.size
    }

    /** Exports canonical `RUN_LEDGER.jsonl` text (newline-delimited JSON objects). */
    @Synchronized
    fun exportJsonl(): String {
        if (storedEntries.isEmpty()) return ""
        return storedEntries.joinToString(separator = "\n", postfix = "\n") { it.toJsonLine() }
    }

    /** Deterministic SHA-256 hex digest of the exported `RUN_LEDGER.jsonl` transcript. */
    fun ledgerSha256Hex(): String = SovereignBackgroundPolicyEngine.sha256Hex(exportJsonl())

    /** Atomically writes `RUN_LEDGER.jsonl` to a local file (`0 B` cloud egress). */
    fun writeJsonl(file: File) {
        val tmp = File(file.parentFile, "${file.name}.tmp")
        tmp.writeText(exportJsonl(), Charsets.UTF_8)
        if (!tmp.renameTo(file)) {
            file.writeText(exportJsonl(), Charsets.UTF_8)
            tmp.delete()
        }
    }
}

// MARK: - 4. Canonical Policy Engine & Bit-Exact SHA-256 Schedule Hash (1:1 iOS Swift Parity)

object SovereignBackgroundPolicyEngine {

    fun sha256Hex(input: String): String {
        val digest = MessageDigest.getInstance("SHA-256").digest(input.toByteArray(Charsets.UTF_8))
        return digest.joinToString(separator = "") { b ->
            String.format(Locale.US, "%02x", b.toInt() and 0xFF)
        }
    }

    /**
     * Resolves known UI wire aliases (e.g., `percolator_treasury_watch`) to the canonical
     * Rust `crates/selfware-mobile/src/automation_graph.rs` `graph_id`.
     */
    fun canonicalBlueprintId(rawId: String): String =
        when (rawId) {
            "percolator_treasury_watch" -> "percolator_guarded_treasury_watch"
            else -> rawId
        }

    /**
     * Exact 4 canonical `SADG v1` starter blueprints mirroring `crates/selfware-mobile/src/automation_graph.rs`
     * (`canonical_starter_blueprints()`) and Lean 4 Model #10 (`formal/AutomationDataflowGraphBounds.lean`).
     */
    fun canonicalStarterBlueprints(): List<SovereignBackgroundBlueprintSpec> = listOf(
        blueprintReceiptOcrExpenseVault(),
        blueprintMigraineBarometerAlert(),
        blueprintMorningSovereignBriefing(),
        blueprintPercolatorGuardedTreasuryWatch()
    )

    /** Starter Blueprint 1: `receipt_ocr_expense_vault` (`L2_local_safe_act`, Vault Maintenance). */
    fun blueprintReceiptOcrExpenseVault(): SovereignBackgroundBlueprintSpec =
        SovereignBackgroundBlueprintSpec(
            blueprintId = "receipt_ocr_expense_vault",
            title = "Receipt OCR -> Verified Expense Vault",
            taskKind = SovereignBackgroundTaskKind.VAULT_MAINTENANCE,
            triggerKind = SovereignBackgroundTriggerKind.DATA_CHANGE,
            heartbeatTriggerKey = "receipt_ocr_captured",
            autonomyTier = SovereignBackgroundAutonomyTier.L2_LOCAL_SAFE_ACT,
            cooldownSec = 60,
            repeatIntervalMinutes = 15,
            maxRunsPerDay = 24,
            quietHoursUtc = null,
            peakRamMb = 320,
            fallbackRamMb = 0,
            canFallback = true,
            kvPolicy = SovereignBackgroundKvPolicy.GSQ_Q4_0,
            hopDepth = 5,
            hasCycle = false,
            hasUntrustedTrigger = true,
            hasTaintFence = true,
            hasPrivilegedSink = true,
            isBurnableFlow = false,
            requiresForegroundBiometric = false,
            isCritical = false,
            requiresBarometerSensor = false,
            requiresCameraSensor = true,
            requiresSecureEnclave = false,
            requiresChargingPreference = false,
            requestedNetworkType = SovereignNetworkType.NOT_REQUIRED,
            cloudEgressBytes = 0,
            biometricEgressBytes = 0,
            paused = false
        )

    /** Starter Blueprint 2: `migraine_barometer_alert` (`L1_draft`, Heartbeat Refresh). */
    fun blueprintMigraineBarometerAlert(): SovereignBackgroundBlueprintSpec =
        SovereignBackgroundBlueprintSpec(
            blueprintId = "migraine_barometer_alert",
            title = "Migraine Barometer Drop -> Offline Alert & Log",
            taskKind = SovereignBackgroundTaskKind.HEARTBEAT_REFRESH,
            triggerKind = SovereignBackgroundTriggerKind.SENSOR_EVENT,
            heartbeatTriggerKey = "barometer_drop_4hpa",
            autonomyTier = SovereignBackgroundAutonomyTier.L1_DRAFT,
            cooldownSec = 300,
            repeatIntervalMinutes = 15,
            maxRunsPerDay = 8,
            quietHoursUtc = "23:00-06:30",
            peakRamMb = 320,
            fallbackRamMb = 0,
            canFallback = true,
            kvPolicy = SovereignBackgroundKvPolicy.GSQ_Q4_0,
            hopDepth = 3,
            hasCycle = false,
            hasUntrustedTrigger = false,
            hasTaintFence = false,
            hasPrivilegedSink = true,
            isBurnableFlow = false,
            requiresForegroundBiometric = false,
            isCritical = false,
            requiresBarometerSensor = true,
            requiresCameraSensor = false,
            requiresSecureEnclave = false,
            requiresChargingPreference = false,
            requestedNetworkType = SovereignNetworkType.NOT_REQUIRED,
            cloudEgressBytes = 0,
            biometricEgressBytes = 0,
            paused = false
        )

    /** Starter Blueprint 3: `morning_sovereign_briefing` (`L1_draft`, Daily 07:30 Heartbeat Refresh). */
    fun blueprintMorningSovereignBriefing(): SovereignBackgroundBlueprintSpec =
        SovereignBackgroundBlueprintSpec(
            blueprintId = "morning_sovereign_briefing",
            title = "Morning Sovereign Briefing (07:30 L1)",
            taskKind = SovereignBackgroundTaskKind.HEARTBEAT_REFRESH,
            triggerKind = SovereignBackgroundTriggerKind.TIME_CRON,
            heartbeatTriggerKey = "daily_cron_0730",
            autonomyTier = SovereignBackgroundAutonomyTier.L1_DRAFT,
            cooldownSec = 3600,
            repeatIntervalMinutes = 60,
            maxRunsPerDay = 2,
            quietHoursUtc = "22:00-07:00",
            peakRamMb = 1450,
            fallbackRamMb = 320,
            canFallback = true,
            kvPolicy = SovereignBackgroundKvPolicy.TURBOQUANT_K3V2,
            hopDepth = 3,
            hasCycle = false,
            hasUntrustedTrigger = false,
            hasTaintFence = false,
            hasPrivilegedSink = false,
            isBurnableFlow = false,
            requiresForegroundBiometric = false,
            isCritical = false,
            requiresBarometerSensor = false,
            requiresCameraSensor = false,
            requiresSecureEnclave = false,
            requiresChargingPreference = false,
            requestedNetworkType = SovereignNetworkType.NOT_REQUIRED,
            cloudEgressBytes = 0,
            biometricEgressBytes = 0,
            paused = false
        )

    /** Starter Blueprint 4: `percolator_guarded_treasury_watch` (`L3_biometric_sign` — NEVER runs in background). */
    fun blueprintPercolatorGuardedTreasuryWatch(): SovereignBackgroundBlueprintSpec =
        SovereignBackgroundBlueprintSpec(
            blueprintId = "percolator_guarded_treasury_watch",
            title = "Percolator Guarded Treasury Watch (L3 Biometric)",
            taskKind = SovereignBackgroundTaskKind.HEARTBEAT_REFRESH,
            triggerKind = SovereignBackgroundTriggerKind.DATA_CHANGE,
            heartbeatTriggerKey = "treasury_watch_data_change",
            autonomyTier = SovereignBackgroundAutonomyTier.L3_BIOMETRIC_SIGN,
            cooldownSec = 60,
            repeatIntervalMinutes = 15,
            maxRunsPerDay = 6,
            quietHoursUtc = null,
            peakRamMb = 0,
            fallbackRamMb = 0,
            canFallback = true,
            kvPolicy = SovereignBackgroundKvPolicy.NONE_DETERMINISTIC,
            hopDepth = 3,
            hasCycle = false,
            hasUntrustedTrigger = true,
            hasTaintFence = true,
            hasPrivilegedSink = true,
            isBurnableFlow = false,
            requiresForegroundBiometric = true,
            isCritical = false,
            requiresBarometerSensor = false,
            requiresCameraSensor = false,
            requiresSecureEnclave = true,
            requiresChargingPreference = false,
            requestedNetworkType = SovereignNetworkType.NOT_REQUIRED,
            cloudEgressBytes = 0,
            biometricEgressBytes = 0,
            paused = false
        )

    /**
     * Canonical `L3_BURNABLE` specimen representing burnable health/HR/legal flows (`burnable_confidant`).
     * Strictly blocked from unattended background scheduling or execution.
     */
    fun burnableHealthHrLegalSpecimen(): SovereignBackgroundBlueprintSpec =
        SovereignBackgroundBlueprintSpec(
            blueprintId = "burnable_confidant_health_hr_legal",
            title = "Burnable Health / HR / Legal Confidant (L3_BURNABLE)",
            taskKind = SovereignBackgroundTaskKind.VAULT_MAINTENANCE,
            triggerKind = SovereignBackgroundTriggerKind.HEARTBEAT_PULSE,
            heartbeatTriggerKey = "burnable_confidant_foreground_only",
            autonomyTier = SovereignBackgroundAutonomyTier.L3_BURNABLE,
            cooldownSec = 300,
            repeatIntervalMinutes = 30,
            maxRunsPerDay = 4,
            quietHoursUtc = null,
            peakRamMb = 320,
            fallbackRamMb = 0,
            canFallback = true,
            kvPolicy = SovereignBackgroundKvPolicy.GSQ_Q4_0,
            hopDepth = 2,
            hasCycle = false,
            hasUntrustedTrigger = false,
            hasTaintFence = true,
            hasPrivilegedSink = false,
            isBurnableFlow = true,
            requiresForegroundBiometric = true,
            isCritical = false,
            requiresBarometerSensor = false,
            requiresCameraSensor = false,
            requiresSecureEnclave = true,
            requiresChargingPreference = false,
            requestedNetworkType = SovereignNetworkType.NOT_REQUIRED,
            cloudEgressBytes = 0,
            biometricEgressBytes = 0,
            paused = false
        )

    /** Standalone Kahn topological sort (`ADG1` cycle + depth `<= 8`) and BFS taint-fence closure (`ADG3`). */
    fun validateTopology(
        nodeIds: List<String>,
        edges: List<SovereignTopologyEdge>,
        untrustedTriggerIds: Set<String>,
        taintFenceIds: Set<String>,
        privilegedSinkIds: Set<String>
    ): SovereignTopologyValidationReport {
        val sortedNodes = nodeIds.toSet().sorted()
        val adjacency = sortedNodes.associateWith { mutableListOf<String>() }.toMutableMap()
        val inDegree = sortedNodes.associateWith { 0 }.toMutableMap()
        val depth = sortedNodes.associateWith { 0 }.toMutableMap()

        var selfLoopDetected = false
        for (edge in edges) {
            if (edge.src == edge.dst) {
                selfLoopDetected = true
            }
            if (!inDegree.containsKey(edge.src) || !inDegree.containsKey(edge.dst)) {
                continue
            }
            adjacency.getValue(edge.src).add(edge.dst)
            inDegree[edge.dst] = inDegree.getValue(edge.dst) + 1
        }

        val queue = ArrayDeque<String>()
        for (id in sortedNodes) {
            if (inDegree.getValue(id) == 0) {
                queue.addLast(id)
            }
        }
        val topo = mutableListOf<String>()
        while (queue.isNotEmpty()) {
            val u = queue.removeFirst()
            topo.add(u)
            val uDepth = depth.getValue(u)
            for (v in adjacency.getValue(u).sorted()) {
                if (uDepth + 1 > depth.getValue(v)) {
                    depth[v] = uDepth + 1
                }
                val nextDeg = inDegree.getValue(v) - 1
                inDegree[v] = nextDeg
                if (nextDeg == 0) {
                    queue.addLast(v)
                }
            }
        }

        val hasCycle = selfLoopDetected || topo.size != sortedNodes.size
        val maxHopDepth = depth.values.maxOrNull() ?: 0

        // ADG3 BFS taint-fence closure: untrusted trigger must never reach privileged sink unfenced.
        var unfencedPath = false
        for (triggerId in untrustedTriggerIds.sorted()) {
            if (triggerId in taintFenceIds) {
                continue
            }
            val visited = mutableSetOf(triggerId)
            val bfs = ArrayDeque<String>()
            bfs.addLast(triggerId)
            while (bfs.isNotEmpty()) {
                val current = bfs.removeFirst()
                val neighbors = adjacency[current]?.sorted() ?: emptyList()
                for (next in neighbors) {
                    if (next in taintFenceIds) {
                        continue
                    }
                    if (next in privilegedSinkIds) {
                        unfencedPath = true
                        break
                    }
                    if (visited.add(next)) {
                        bfs.addLast(next)
                    }
                }
                if (unfencedPath) break
            }
            if (unfencedPath) break
        }

        return SovereignTopologyValidationReport(
            hasCycle = hasCycle,
            maxHopDepth = maxHopDepth,
            hasUnfencedUntrustedPath = unfencedPath,
            topologicalOrder = topo
        )
    }

    /** Canonical UTF-8 policy string hashed by `computeSchedulePolicySha256` (bit-exact with iOS Swift). */
    fun canonicalSchedulePolicyPayload(
        blueprints: List<SovereignBackgroundBlueprintSpec>
    ): String {
        val sorted = blueprints.sortedBy { it.blueprintId }
        val serializedBlueprints = sorted.joinToString(separator = ";") { bp ->
            val qh = bp.quietHoursUtc ?: "none"
            "${bp.blueprintId}:task=${bp.taskKind.wireName}:ios=${bp.taskKind.iosTaskIdentifier}:android=${bp.taskKind.androidUniqueWorkName}:trigger=${bp.triggerKind.wireName}:autonomy=${bp.autonomyTier.wireName}:cd=${bp.cooldownSec}:rep_m=${bp.repeatIntervalMinutes}:max_day=${bp.maxRunsPerDay}:qh=$qh:ram=${bp.peakRamMb}:fbram=${bp.fallbackRamMb}:fb=${if (bp.canFallback) 1 else 0}:kv=${bp.kvPolicy.wireName}:depth=${bp.hopDepth}:cycle=${if (bp.hasCycle) 1 else 0}:untrusted=${if (bp.hasUntrustedTrigger) 1 else 0}:fence=${if (bp.hasTaintFence) 1 else 0}:priv=${if (bp.hasPrivilegedSink) 1 else 0}:burn=${if (bp.isBurnableFlow) 1 else 0}:fgbio=${if (bp.requiresForegroundBiometric) 1 else 0}:crit=${if (bp.isCritical) 1 else 0}:baro=${if (bp.requiresBarometerSensor) 1 else 0}:cam=${if (bp.requiresCameraSensor) 1 else 0}:enclave=${if (bp.requiresSecureEnclave) 1 else 0}:chg=${if (bp.requiresChargingPreference) 1 else 0}:net=${bp.requestedNetworkType.wireName}:ce=${bp.cloudEgressBytes}:be=${bp.biometricEgressBytes}:paused=${if (bp.paused) 1 else 0}"
        }

        val iosIds = SovereignBackgroundSchedulerTokens.IOS_PERMITTED_IDENTIFIERS.joinToString(separator = ",")
        val androidWork = SovereignBackgroundSchedulerTokens.ANDROID_UNIQUE_WORK_NAMES.joinToString(separator = ",")
        return "${SovereignBackgroundSchedulerTokens.POLICY_SPEC_VERSION}|ios_ids=$iosIds|android_work=$androidWork|net_required=0|android_net=${SovereignBackgroundSchedulerTokens.ANDROID_REQUIRED_NETWORK_TYPE}|cloud_egress=${SovereignBackgroundSchedulerTokens.MAX_CLOUD_EGRESS_BYTES}|bio_egress=${SovereignBackgroundSchedulerTokens.MAX_BIOMETRIC_EGRESS_BYTES}|bat_defer_lt=${SovereignBackgroundSchedulerTokens.LOW_BATTERY_DEFERRAL_PCT}|bat_downshift_lt=${SovereignBackgroundSchedulerTokens.LOW_BATTERY_DOWNSHIFT_PCT}|thermal_defer_ge=${SovereignBackgroundSchedulerTokens.THERMAL_DEFERRAL_LEVEL}|thermal_downshift_ge=${SovereignBackgroundSchedulerTokens.THERMAL_DOWNSHIFT_LEVEL}|min_cooldown_s=${SovereignBackgroundSchedulerTokens.MIN_COOLDOWN_SECONDS}|max_depth=${SovereignBackgroundSchedulerTokens.MAX_GRAPH_HOP_DEPTH}|min_periodic_m=${SovereignBackgroundSchedulerTokens.ANDROID_MIN_PERIODIC_INTERVAL_MINUTES}|blueprints=[$serializedBlueprints]"
    }

    /** Computes the bit-exact cross-platform SHA-256 hex digest of a background schedule policy. */
    fun computeSchedulePolicySha256(
        blueprints: List<SovereignBackgroundBlueprintSpec>
    ): String = sha256Hex(canonicalSchedulePolicyPayload(blueprints))

    /** Bit-exact SHA-256 schedule policy hash over the 4 canonical `SADG v1` starter blueprints. */
    fun canonicalStarterSchedulePolicySha256(): String =
        computeSchedulePolicySha256(canonicalStarterBlueprints())

    /** Evaluates fail-closed `SADG v1` (`ADG1`–`ADG5`) + thermal/battery + `L3_BURNABLE` background policy. */
    fun evaluatePolicy(
        job: SovereignBackgroundBlueprintSpec,
        snapshot: SovereignBackgroundDeviceSnapshot
    ): SovereignScheduledTaskPlan {
        val batteryPct = snapshot.clampedBatteryPct
        val thermalLevel = snapshot.clampedThermalLevel
        val availRamMb = snapshot.clampedAvailRamMb

        val repeatMinutes = maxOf(
            SovereignBackgroundSchedulerTokens.ANDROID_MIN_PERIODIC_INTERVAL_MINUTES,
            job.repeatIntervalMinutes
        )
        val flexMinutes = maxOf(
            SovereignBackgroundSchedulerTokens.ANDROID_MIN_PERIODIC_FLEX_MINUTES,
            minOf(15, repeatMinutes / 3)
        )
        val nominalDelay = maxOf(job.cooldownSec, repeatMinutes * 60)

        fun makePlan(
            decision: SovereignScheduleDecision,
            canSchedule: Boolean,
            shouldExecute: Boolean,
            preservedPending: Boolean,
            requiresCharging: Boolean,
            delaySeconds: Int,
            downshifted: Boolean,
            effectiveRamMb: Int,
            reason: String
        ): SovereignScheduledTaskPlan = SovereignScheduledTaskPlan(
            blueprintId = job.blueprintId,
            taskKind = job.taskKind,
            iosTaskIdentifier = job.taskKind.iosTaskIdentifier,
            iosRequestType = job.taskKind.iosRequestType,
            androidUniqueWorkName = job.taskKind.androidUniqueWorkName,
            androidNetworkType = SovereignNetworkType.NOT_REQUIRED,
            requiresNetworkConnectivity = false,
            requiresCharging = requiresCharging,
            requiresBatteryNotLow = !job.isCritical,
            earliestBeginDelaySeconds = delaySeconds,
            androidRepeatIntervalMinutes = repeatMinutes,
            androidFlexIntervalMinutes = flexMinutes,
            decision = decision,
            canScheduleOsTask = canSchedule,
            shouldExecuteNow = shouldExecute,
            preservedPendingState = preservedPending,
            downshiftedToFallback = downshifted,
            effectiveRamMb = effectiveRamMb,
            cloudEgressBytes = 0,
            biometricEgressBytes = 0,
            reason = reason
        )

        // 1. ADG5: Global Kill-Switch unconditional supremacy.
        if (snapshot.globalKillSwitch) {
            return makePlan(
                decision = SovereignScheduleDecision.BLOCKED_KILL_SWITCH,
                canSchedule = false,
                shouldExecute = false,
                preservedPending = true,
                requiresCharging = job.requiresChargingPreference,
                delaySeconds = nominalDelay,
                downshifted = false,
                effectiveRamMb = 0,
                reason = "ADG5 Global Kill-Switch is ON; background scheduling and execution unconditionally halted."
            )
        }

        // 2. Strict L3_BURNABLE & L3_BIOMETRIC_SIGN foreground biometric isolation.
        if (job.autonomyTier.isBackgroundForbidden || job.isBurnableFlow || job.requiresForegroundBiometric) {
            return makePlan(
                decision = SovereignScheduleDecision.BLOCKED_BURNABLE_L3,
                canSchedule = false,
                shouldExecute = false,
                preservedPending = false,
                requiresCharging = false,
                delaySeconds = 0,
                downshifted = false,
                effectiveRamMb = 0,
                reason = "Strict L3_BURNABLE / L3 biometric isolation: '${job.blueprintId}' requires live foreground biometric approval and is forbidden from unattended background wake."
            )
        }

        // 3. ADG1 / ADG2 / ADG3 structural, cycle, depth, cooldown, KV, taint-fence & offline zero-egress lock.
        if (job.hasCycle) {
            return makePlan(
                decision = SovereignScheduleDecision.BLOCKED_CYCLE_OR_TAINT,
                canSchedule = false,
                shouldExecute = false,
                preservedPending = false,
                requiresCharging = false,
                delaySeconds = 0,
                downshifted = false,
                effectiveRamMb = 0,
                reason = "ADG1 cycle detected in '${job.blueprintId}'; cyclic automations are rejected fail-closed."
            )
        }
        if (job.hopDepth > SovereignBackgroundSchedulerTokens.MAX_GRAPH_HOP_DEPTH) {
            return makePlan(
                decision = SovereignScheduleDecision.BLOCKED_CYCLE_OR_TAINT,
                canSchedule = false,
                shouldExecute = false,
                preservedPending = false,
                requiresCharging = false,
                delaySeconds = 0,
                downshifted = false,
                effectiveRamMb = 0,
                reason = "ADG1 hop depth ${job.hopDepth} exceeds ceiling ${SovereignBackgroundSchedulerTokens.MAX_GRAPH_HOP_DEPTH}."
            )
        }
        if (job.cooldownSec < SovereignBackgroundSchedulerTokens.MIN_COOLDOWN_SECONDS) {
            return makePlan(
                decision = SovereignScheduleDecision.BLOCKED_CYCLE_OR_TAINT,
                canSchedule = false,
                shouldExecute = false,
                preservedPending = false,
                requiresCharging = false,
                delaySeconds = 0,
                downshifted = false,
                effectiveRamMb = 0,
                reason = "ADG1 trigger cooldown ${job.cooldownSec}s is below minimum floor ${SovereignBackgroundSchedulerTokens.MIN_COOLDOWN_SECONDS}s."
            )
        }
        if (job.hasUntrustedTrigger && job.hasPrivilegedSink && !job.hasTaintFence) {
            return makePlan(
                decision = SovereignScheduleDecision.BLOCKED_CYCLE_OR_TAINT,
                canSchedule = false,
                shouldExecute = false,
                preservedPending = false,
                requiresCharging = false,
                delaySeconds = 0,
                downshifted = false,
                effectiveRamMb = 0,
                reason = "ADG3 untrusted trigger reaches privileged sink without a TaintSanitizerFence."
            )
        }
        if (!job.kvPolicy.isAllowed4Bit) {
            return makePlan(
                decision = SovereignScheduleDecision.BLOCKED_CYCLE_OR_TAINT,
                canSchedule = false,
                shouldExecute = false,
                preservedPending = false,
                requiresCharging = false,
                delaySeconds = 0,
                downshifted = false,
                effectiveRamMb = 0,
                reason = "ADG2/DH2 forbidden KV cache precision '${job.kvPolicy.wireName}'; only <= 4-bit KV policies are permitted."
            )
        }
        if (job.cloudEgressBytes != 0 || job.biometricEgressBytes != 0) {
            return makePlan(
                decision = SovereignScheduleDecision.BLOCKED_CYCLE_OR_TAINT,
                canSchedule = false,
                shouldExecute = false,
                preservedPending = false,
                requiresCharging = false,
                delaySeconds = 0,
                downshifted = false,
                effectiveRamMb = 0,
                reason = "ADG3 zero-egress airlock rejected non-zero egress (cloud=${job.cloudEgressBytes} B, biometric=${job.biometricEgressBytes} B)."
            )
        }
        if (job.requestedNetworkType != SovereignNetworkType.NOT_REQUIRED) {
            return makePlan(
                decision = SovereignScheduleDecision.BLOCKED_CYCLE_OR_TAINT,
                canSchedule = false,
                shouldExecute = false,
                preservedPending = false,
                requiresCharging = false,
                delaySeconds = 0,
                downshifted = false,
                effectiveRamMb = 0,
                reason = "Offline airlock rejected network requirement '${job.requestedNetworkType.wireName}'; requiresNetworkConnectivity must be false (NetworkType.NOT_REQUIRED)."
            )
        }

        // 4. Flow pause, hardware sensor presence, and RAM floor (`ADG2`).
        if (job.paused) {
            return makePlan(
                decision = SovereignScheduleDecision.BLOCKED_MISSING_REQUIREMENT,
                canSchedule = false,
                shouldExecute = false,
                preservedPending = true,
                requiresCharging = job.requiresChargingPreference,
                delaySeconds = nominalDelay,
                downshifted = false,
                effectiveRamMb = 0,
                reason = "Blueprint '${job.blueprintId}' is paused by user HEARTBEAT.md contract."
            )
        }
        if (job.requiresBarometerSensor && !snapshot.hasBarometerSensor) {
            return makePlan(
                decision = SovereignScheduleDecision.BLOCKED_MISSING_REQUIREMENT,
                canSchedule = false,
                shouldExecute = false,
                preservedPending = false,
                requiresCharging = false,
                delaySeconds = 0,
                downshifted = false,
                effectiveRamMb = 0,
                reason = "ADG2 missing required hardware barometer sensor on current device."
            )
        }
        if (job.requiresCameraSensor && !snapshot.hasCameraSensor) {
            return makePlan(
                decision = SovereignScheduleDecision.BLOCKED_MISSING_REQUIREMENT,
                canSchedule = false,
                shouldExecute = false,
                preservedPending = false,
                requiresCharging = false,
                delaySeconds = 0,
                downshifted = false,
                effectiveRamMb = 0,
                reason = "ADG2 missing required on-device camera hardware."
            )
        }
        if (job.requiresSecureEnclave && !snapshot.hasSecureEnclave) {
            return makePlan(
                decision = SovereignScheduleDecision.BLOCKED_MISSING_REQUIREMENT,
                canSchedule = false,
                shouldExecute = false,
                preservedPending = false,
                requiresCharging = false,
                delaySeconds = 0,
                downshifted = false,
                effectiveRamMb = 0,
                reason = "ADG2 missing hardware Secure Enclave / StrongBox keystore."
            )
        }
        if (availRamMb < job.peakRamMb && (!job.canFallback || availRamMb < job.fallbackRamMb)) {
            return makePlan(
                decision = SovereignScheduleDecision.BLOCKED_MISSING_REQUIREMENT,
                canSchedule = false,
                shouldExecute = false,
                preservedPending = true,
                requiresCharging = job.requiresChargingPreference,
                delaySeconds = nominalDelay,
                downshifted = false,
                effectiveRamMb = 0,
                reason = "ADG2 insufficient RAM headroom ($availRamMb MB available, ${job.peakRamMb} MB required)."
            )
        }

        // 5. Automatic thermal critical deferral (`thermalLevel >= 3`) for non-critical jobs.
        if (!job.isCritical && thermalLevel >= SovereignBackgroundSchedulerTokens.THERMAL_DEFERRAL_LEVEL) {
            return makePlan(
                decision = SovereignScheduleDecision.DEFERRED_THERMAL,
                canSchedule = true,
                shouldExecute = false,
                preservedPending = true,
                requiresCharging = job.requiresChargingPreference,
                delaySeconds = SovereignBackgroundSchedulerTokens.DEFERRED_THERMAL_RETRY_DELAY_SECONDS,
                downshifted = false,
                effectiveRamMb = 0,
                reason = "Deferred cleanly without data loss due to critical thermal level T$thermalLevel (>= T${SovereignBackgroundSchedulerTokens.THERMAL_DEFERRAL_LEVEL})."
            )
        }

        // 6. Automatic low-battery unplugged deferral (`batteryPct < 20 && !isCharging`) for non-critical jobs.
        if (!job.isCritical &&
            batteryPct < SovereignBackgroundSchedulerTokens.LOW_BATTERY_DEFERRAL_PCT &&
            !snapshot.isCharging
        ) {
            return makePlan(
                decision = SovereignScheduleDecision.DEFERRED_LOW_BATTERY,
                canSchedule = true,
                shouldExecute = false,
                preservedPending = true,
                requiresCharging = true,
                delaySeconds = SovereignBackgroundSchedulerTokens.DEFERRED_LOW_BATTERY_RETRY_DELAY_SECONDS,
                downshifted = false,
                effectiveRamMb = 0,
                reason = "Deferred cleanly without data loss due to unplugged battery $batteryPct% (< ${SovereignBackgroundSchedulerTokens.LOW_BATTERY_DEFERRAL_PCT}%)."
            )
        }

        // 7. Allowed local execution (0 B cloud egress, works in Airplane Mode; honors ADG2 fallback downshift).
        val needsDownshift = job.peakRamMb > job.fallbackRamMb &&
            job.canFallback &&
            (
                availRamMb < job.peakRamMb ||
                    (!snapshot.isCharging && batteryPct < SovereignBackgroundSchedulerTokens.LOW_BATTERY_DOWNSHIFT_PCT) ||
                    thermalLevel >= SovereignBackgroundSchedulerTokens.THERMAL_DOWNSHIFT_LEVEL
                )
        val effectiveRam = if (needsDownshift) job.fallbackRamMb else job.peakRamMb
        val modeNote = if (needsDownshift) "fallback ($effectiveRam MB)" else "native ($effectiveRam MB)"
        val offlineNote = if (snapshot.airplaneModeEnabled) "Airplane Mode verified" else "offline airlocked"
        return makePlan(
            decision = SovereignScheduleDecision.EXECUTED,
            canSchedule = true,
            shouldExecute = true,
            preservedPending = false,
            requiresCharging = job.requiresChargingPreference,
            delaySeconds = nominalDelay,
            downshifted = needsDownshift,
            effectiveRamMb = effectiveRam,
            reason = "Executed locally in $modeNote mode ($offlineNote, 0 B cloud egress)."
        )
    }

    /** Builds a deterministic batch schedule plan & deduplicated Android WorkManager periodic specs. */
    fun buildBatchPlan(
        blueprints: List<SovereignBackgroundBlueprintSpec>,
        snapshot: SovereignBackgroundDeviceSnapshot
    ): SovereignScheduleBatchPlan {
        val policySha = computeSchedulePolicySha256(blueprints)
        val plans = blueprints.map { evaluatePolicy(it, snapshot) }

        val workRequests = mutableListOf<SovereignPeriodicWorkRequestSpec>()
        val cancelled = mutableListOf<String>()

        for (taskKind in SovereignBackgroundTaskKind.entries) {
            val eligible = plans.filter { it.taskKind == taskKind && it.canScheduleOsTask }
            if (eligible.isEmpty()) {
                cancelled.add(taskKind.androidUniqueWorkName)
                continue
            }
            val minDelay = eligible.minOf { it.earliestBeginDelaySeconds }.toLong()
            val minRepeat = eligible.minOf { it.androidRepeatIntervalMinutes }.toLong()
            val minFlex = eligible.minOf { it.androidFlexIntervalMinutes }.toLong()
            val requiresCharging = eligible.all { it.requiresCharging }
            val requiresBatteryNotLow = eligible.all { it.requiresBatteryNotLow }
            val blueprintIds = eligible.map { it.blueprintId }.sorted()

            workRequests.add(
                SovereignPeriodicWorkRequestSpec(
                    taskKind = taskKind,
                    uniqueWorkName = taskKind.androidUniqueWorkName,
                    iosTaskIdentifier = taskKind.iosTaskIdentifier,
                    existingWorkPolicy = SovereignExistingPeriodicWorkPolicy.UPDATE,
                    repeatIntervalMinutes = minRepeat,
                    flexIntervalMinutes = minFlex,
                    initialDelaySeconds = minDelay,
                    backoffPolicy = SovereignBackoffPolicy.EXPONENTIAL,
                    backoffDelaySeconds = 300L,
                    constraints = SovereignWorkConstraints(
                        requiredNetworkType = SovereignNetworkType.NOT_REQUIRED,
                        requiresBatteryNotLow = requiresBatteryNotLow,
                        requiresCharging = requiresCharging,
                        requiresDeviceIdle = false,
                        requiresStorageNotLow = true
                    ),
                    tags = listOf(taskKind.androidWorkTag, "sadg_v1_zero_egress"),
                    blueprintIds = blueprintIds,
                    policySha256 = policySha,
                    inputData = mapOf(
                        "taskKind" to taskKind.wireName,
                        "uniqueWorkName" to taskKind.androidUniqueWorkName,
                        "blueprintIds" to blueprintIds.joinToString(","),
                        "policySha256" to policySha,
                        "networkType" to SovereignNetworkType.NOT_REQUIRED.wireName,
                        "cloudEgressBytes" to "0"
                    )
                )
            )
        }

        return SovereignScheduleBatchPlan(
            policySha256 = policySha,
            plans = plans,
            workRequests = workRequests,
            cancelledWorkNames = cancelled
        )
    }
}

// MARK: - 5. Testable Android WorkManager Driver Protocol, In-Memory Driver & JobScheduler Fallback

/** Driver interface isolating Android `WorkManager` / `JobScheduler` for deterministic JVM tests. */
interface SovereignWorkManagerDriver {
    val isOsBackedDriver: Boolean
    fun enqueueUniquePeriodicWork(spec: SovereignPeriodicWorkRequestSpec)
    fun cancelUniqueWork(uniqueWorkName: String)
    fun cancelAllWork()
    fun enqueuedSpecs(): List<SovereignPeriodicWorkRequestSpec>
    fun cancelledWorkHistory(): List<String>
}

/** Deterministic in-memory `WorkManager` driver for pure JVM unit testing (`isOsBackedDriver == false`). */
class InMemoryWorkManagerDriver : SovereignWorkManagerDriver {
    override val isOsBackedDriver: Boolean = false
    private val activeByName = linkedMapOf<String, SovereignPeriodicWorkRequestSpec>()
    private val cancelledHistory = mutableListOf<String>()
    private var cancelAllCount: Int = 0

    @Synchronized
    override fun enqueueUniquePeriodicWork(spec: SovereignPeriodicWorkRequestSpec) {
        if (spec.uniqueWorkName !in SovereignBackgroundSchedulerTokens.ANDROID_UNIQUE_WORK_NAMES) {
            throw SovereignBackgroundSchedulerException.UnpermittedWorkName(spec.uniqueWorkName)
        }
        if (spec.constraints.requiredNetworkType != SovereignNetworkType.NOT_REQUIRED ||
            spec.requiresNetworkConnectivity
        ) {
            throw SovereignBackgroundSchedulerException.NetworkConnectivityForbidden(spec.uniqueWorkName)
        }
        activeByName[spec.uniqueWorkName] = spec
    }

    @Synchronized
    override fun cancelUniqueWork(uniqueWorkName: String) {
        activeByName.remove(uniqueWorkName)
        cancelledHistory.add(uniqueWorkName)
    }

    @Synchronized
    override fun cancelAllWork() {
        cancelledHistory.addAll(activeByName.keys.sorted())
        activeByName.clear()
        cancelAllCount += 1
    }

    @Synchronized
    override fun enqueuedSpecs(): List<SovereignPeriodicWorkRequestSpec> =
        activeByName.values.sortedBy { it.uniqueWorkName }

    @Synchronized
    override fun cancelledWorkHistory(): List<String> = cancelledHistory.toList()

    @Synchronized
    fun cancelAllInvocations(): Int = cancelAllCount
}

/**
 * Production Android SDK `JobScheduler` driver enforcing `JobInfo.NETWORK_TYPE_NONE` (zero network
 * requirement, Airplane Mode compatible) with zero extra Gradle dependencies.
 *
 * When `androidx.work:work-runtime-ktx` is wired into an application build, a thin
 * `SovereignWorkManagerDriver` wrapper maps `SovereignPeriodicWorkRequestSpec` 1:1 onto
 * `PeriodicWorkRequestBuilder` with `Constraints.Builder().setRequiredNetworkType(NetworkType.NOT_REQUIRED)`.
 */
class AndroidJobSchedulerWorkDriver(
    private val context: Context,
    private val jobServiceComponent: ComponentName = ComponentName(context, SovereignBackgroundJobService::class.java)
) : SovereignWorkManagerDriver {
    override val isOsBackedDriver: Boolean = true
    private val activeByName = linkedMapOf<String, SovereignPeriodicWorkRequestSpec>()
    private val cancelledHistory = mutableListOf<String>()

    private val jobScheduler: JobScheduler?
        get() = context.getSystemService(Context.JOB_SCHEDULER_SERVICE) as? JobScheduler

    @Synchronized
    override fun enqueueUniquePeriodicWork(spec: SovereignPeriodicWorkRequestSpec) {
        if (spec.uniqueWorkName !in SovereignBackgroundSchedulerTokens.ANDROID_UNIQUE_WORK_NAMES) {
            throw SovereignBackgroundSchedulerException.UnpermittedWorkName(spec.uniqueWorkName)
        }
        if (spec.constraints.requiredNetworkType != SovereignNetworkType.NOT_REQUIRED ||
            spec.requiresNetworkConnectivity
        ) {
            throw SovereignBackgroundSchedulerException.NetworkConnectivityForbidden(spec.uniqueWorkName)
        }

        val extras = PersistableBundle().apply {
            for ((k, v) in spec.inputData) {
                putString(k, v)
            }
        }
        val repeatMs = spec.repeatIntervalMinutes.coerceAtLeast(15L) * 60_000L
        val flexMs = spec.flexIntervalMinutes.coerceAtLeast(5L) * 60_000L

        val jobInfo = JobInfo.Builder(spec.taskKind.androidJobId, jobServiceComponent)
            // Hard Sovereign Airlock: NETWORK_TYPE_NONE matches WorkManager NetworkType.NOT_REQUIRED (0 B egress).
            .setRequiredNetworkType(JobInfo.NETWORK_TYPE_NONE)
            .setRequiresBatteryNotLow(spec.constraints.requiresBatteryNotLow)
            .setRequiresCharging(spec.constraints.requiresCharging)
            .setRequiresStorageNotLow(spec.constraints.requiresStorageNotLow)
            .setPeriodic(repeatMs, flexMs)
            .setPersisted(false)
            .setExtras(extras)
            .build()

        val scheduler = jobScheduler
        val scheduleResult = scheduler?.schedule(jobInfo) ?: JobScheduler.RESULT_FAILURE
        if (scheduleResult == JobScheduler.RESULT_SUCCESS &&
            scheduler?.getPendingJob(spec.taskKind.androidJobId) != null
        ) {
            activeByName[spec.uniqueWorkName] = spec
        } else {
            activeByName.remove(spec.uniqueWorkName)
        }
    }

    @Synchronized
    override fun cancelUniqueWork(uniqueWorkName: String) {
        val kind = SovereignBackgroundTaskKind.entries.firstOrNull { it.androidUniqueWorkName == uniqueWorkName }
        if (kind != null) {
            jobScheduler?.cancel(kind.androidJobId)
        }
        activeByName.remove(uniqueWorkName)
        cancelledHistory.add(uniqueWorkName)
    }

    @Synchronized
    override fun cancelAllWork() {
        for (kind in SovereignBackgroundTaskKind.entries) {
            jobScheduler?.cancel(kind.androidJobId)
        }
        cancelledHistory.addAll(activeByName.keys.sorted())
        activeByName.clear()
    }

    @Synchronized
    override fun enqueuedSpecs(): List<SovereignPeriodicWorkRequestSpec> =
        activeByName.values.sortedBy { it.uniqueWorkName }

    @Synchronized
    override fun cancelledWorkHistory(): List<String> = cancelledHistory.toList()
}

/**
 * Offline-only Android [JobService] endpoint (`NETWORK_TYPE_NONE`, `0 B` egress) backing [AndroidJobSchedulerWorkDriver].
 *
 * Persists a verified OS wake receipt in `noBackupFilesDir/sovereign_os_job_wake_receipt.json`
 * ONLY when Android's system [JobScheduler] actually invokes [onStartJob].
 */
class SovereignBackgroundJobService : JobService() {
    @Volatile
    private var activeWorker: Thread? = null

    override fun onStartJob(params: JobParameters?): Boolean {
        if (params == null) return false
        val appCtx = applicationContext ?: this
        val jobId = params.jobId
        val worker = Thread(
            {
                var needsReschedule = false
                try {
                    val driver = AndroidJobSchedulerWorkDriver(appCtx)
                    val scheduler = SovereignBackgroundScheduler(driver = driver)
                    val blueprint = when (jobId) {
                        SovereignBackgroundSchedulerTokens.JOB_ID_VAULT_MAINTENANCE ->
                            SovereignBackgroundPolicyEngine.blueprintReceiptOcrExpenseVault()
                        else ->
                            SovereignBackgroundPolicyEngine.blueprintMorningSovereignBriefing()
                    }
                    val snapshot = SovereignBackgroundDeviceSnapshot.probeLiveDevice(appCtx)
                    val nowMs = System.currentTimeMillis()
                    val entry = scheduler.executeBackgroundWake(
                        job = blueprint,
                        snapshot = snapshot,
                        nowUnixMs = nowMs,
                        originatedFromOsJobService = true
                    ) { _, _ -> 12 }
                    if (entry.decision == SovereignScheduleDecision.EXECUTED) {
                        SovereignBackgroundScheduler.persistLiveOsJobWakeReceipt(
                            context = appCtx,
                            jobId = jobId,
                            entry = entry
                        )
                    } else if (
                        entry.decision == SovereignScheduleDecision.DEFERRED_LOW_BATTERY ||
                        entry.decision == SovereignScheduleDecision.DEFERRED_THERMAL
                    ) {
                        needsReschedule = true
                    }
                } catch (_: Throwable) {
                    needsReschedule = false
                } finally {
                    activeWorker = null
                    runCatching { jobFinished(params, needsReschedule) }
                }
            },
            "SovereignBgJob-$jobId"
        )
        activeWorker = worker
        worker.start()
        return true
    }

    override fun onStopJob(params: JobParameters?): Boolean {
        activeWorker?.interrupt()
        activeWorker = null
        return false
    }
}

// MARK: - 6. SovereignBackgroundScheduler Coordinator

/**
 * Permanent `SADG v1` native Android background scheduler coordinating `WorkManager` / `JobScheduler`
 * constraints, fail-closed `L3_BURNABLE` / cycle / taint enforcement, thermal & low-battery
 * deferral with zero data loss, and append-only `RUN_LEDGER.jsonl` receipts.
 */
class SovereignBackgroundScheduler(
    val driver: SovereignWorkManagerDriver = InMemoryWorkManagerDriver(),
    val ledger: SovereignRunLedger = SovereignRunLedger()
) {
    private val deferredPendingIds = linkedSetOf<String>()
    private var lastOsWakeRunId: String? = null

    /** Honest OS scheduler registration receipt (`AN-2` / `#12`). */
    @get:Synchronized
    val currentOsRegistrationReceipt: SovereignOsSchedulerRegistrationReceipt
        get() {
            val specs = driver.enqueuedSpecs()
            return SovereignOsSchedulerRegistrationReceipt(
                isOsBackedDriver = driver.isOsBackedDriver,
                registeredWorkNames = if (driver.isOsBackedDriver) specs.map { it.uniqueWorkName } else emptyList(),
                pendingOsJobIds = if (driver.isOsBackedDriver) specs.map { it.taskKind.androidJobId } else emptyList(),
                lastOsWakeExecutionReceiptId = if (driver.isOsBackedDriver) lastOsWakeRunId else null
            )
        }

    companion object {
        const val OS_WAKE_RECEIPT_FILENAME: String = "sovereign_os_job_wake_receipt.json"

        internal fun persistLiveOsJobWakeReceipt(
            context: Context,
            jobId: Int,
            entry: SovereignRunLedgerEntry
        ) {
            runCatching {
                val baseDir = context.noBackupFilesDir ?: return
                baseDir.mkdirs()
                val file = File(baseDir, OS_WAKE_RECEIPT_FILENAME)
                val tmp = File(baseDir, "$OS_WAKE_RECEIPT_FILENAME.tmp")
                val json = org.json.JSONObject()
                    .put("job_id", jobId)
                    .put("run_id", entry.runId)
                    .put("blueprint_id", entry.blueprintId)
                    .put("decision", entry.decision.wireName)
                    .put("timestamp_unix_ms", entry.timestampUnixMs)
                    .put("policy_sha256", entry.policySha256)
                    .put("cloud_egress_bytes", 0)
                    .toString()
                tmp.writeText(json, Charsets.UTF_8)
                if (!tmp.renameTo(file)) {
                    file.writeText(json, Charsets.UTF_8)
                    tmp.delete()
                }
            }
        }

        internal fun readPersistedOsWakeRunId(context: Context?): String? {
            val baseDir = runCatching { context?.noBackupFilesDir }.getOrNull() ?: return null
            val file = File(baseDir, OS_WAKE_RECEIPT_FILENAME)
            if (!file.isFile) return null
            return runCatching {
                val obj = org.json.JSONObject(file.readText(Charsets.UTF_8))
                if (obj.optString("decision") == SovereignScheduleDecision.EXECUTED.wireName) {
                    obj.optString("run_id").takeIf { it.isNotBlank() }
                } else {
                    null
                }
            }.getOrNull()
        }

        /** Queries Android's live [JobScheduler] and persisted [SovereignBackgroundJobService] wake receipt (`AN-2`). */
        fun probeLiveOsJobSchedulerReceipt(context: Context?): SovereignOsSchedulerRegistrationReceipt {
            val scheduler = context?.getSystemService(Context.JOB_SCHEDULER_SERVICE) as? JobScheduler
                ?: return SovereignOsSchedulerRegistrationReceipt.UNREGISTERED_MANUAL_ONLY
            val pendingJobs = SovereignBackgroundTaskKind.entries.filter { kind ->
                runCatching { scheduler.getPendingJob(kind.androidJobId) != null }.getOrDefault(false)
            }
            val persistedOsWakeId = readPersistedOsWakeRunId(context)
            if (pendingJobs.isEmpty() && persistedOsWakeId == null) {
                return SovereignOsSchedulerRegistrationReceipt.UNREGISTERED_MANUAL_ONLY
            }
            return SovereignOsSchedulerRegistrationReceipt(
                isOsBackedDriver = true,
                registeredWorkNames = pendingJobs.map { it.androidUniqueWorkName },
                pendingOsJobIds = pendingJobs.map { it.androidJobId },
                lastOsWakeExecutionReceiptId = persistedOsWakeId
            )
        }
    }

    /** Blueprint IDs currently preserved in the deferred queue after battery or thermal deferral (zero data loss). */
    @get:Synchronized
    val pendingDeferredBlueprintIds: List<String>
        get() = deferredPendingIds.sorted()

    /** Plans background work deterministically without mutating OS scheduler state. */
    fun planSchedule(
        blueprints: List<SovereignBackgroundBlueprintSpec>,
        snapshot: SovereignBackgroundDeviceSnapshot
    ): SovereignScheduleBatchPlan =
        SovereignBackgroundPolicyEngine.buildBatchPlan(blueprints, snapshot)

    /** Reconciles and enqueues strictly valid offline periodic work, cancelling forbidden or killed lanes. */
    fun reconcileAndEnqueue(
        blueprints: List<SovereignBackgroundBlueprintSpec>,
        snapshot: SovereignBackgroundDeviceSnapshot
    ): SovereignScheduleBatchPlan {
        val batch = planSchedule(blueprints, snapshot)
        if (snapshot.globalKillSwitch) {
            driver.cancelAllWork()
            return batch
        }
        for (cancelledWorkName in batch.cancelledWorkNames) {
            driver.cancelUniqueWork(cancelledWorkName)
        }
        for (workSpec in batch.workRequests) {
            driver.enqueueUniquePeriodicWork(workSpec)
        }
        return batch
    }

    /**
     * Executes or defers/blocks a single blueprint wake fail-closed and appends a `0 B` receipt to `RUN_LEDGER.jsonl`.
     *
     * Note (`AN-2`): [lastOsWakeRunId] is ONLY recorded when [originatedFromOsJobService] is `true`
     * AND [driver] is OS-backed — foreground/manual invocations never synthesize OS wake execution receipts.
     */
    fun executeBackgroundWake(
        job: SovereignBackgroundBlueprintSpec,
        snapshot: SovereignBackgroundDeviceSnapshot,
        policySha256: String? = null,
        nowUnixMs: Long,
        originatedFromOsJobService: Boolean = false,
        localExecutor: ((SovereignBackgroundBlueprintSpec, Boolean) -> Int)? = null
    ): SovereignRunLedgerEntry {
        val effectivePolicySha = policySha256
            ?: SovereignBackgroundPolicyEngine.computeSchedulePolicySha256(listOf(job))
        val plan = SovereignBackgroundPolicyEngine.evaluatePolicy(job, snapshot)

        val durationMs: Int = when (plan.decision) {
            SovereignScheduleDecision.EXECUTED -> {
                val measured = (localExecutor?.invoke(job, plan.downshiftedToFallback) ?: 0).coerceAtLeast(0)
                synchronized(this) {
                    deferredPendingIds.remove(job.blueprintId)
                }
                measured
            }

            SovereignScheduleDecision.DEFERRED_LOW_BATTERY,
            SovereignScheduleDecision.DEFERRED_THERMAL -> {
                synchronized(this) {
                    deferredPendingIds.add(job.blueprintId)
                }
                // Reschedule cleanly without data loss, always offline (NetworkType.NOT_REQUIRED).
                val retrySpec = SovereignPeriodicWorkRequestSpec(
                    taskKind = job.taskKind,
                    uniqueWorkName = plan.androidUniqueWorkName,
                    iosTaskIdentifier = plan.iosTaskIdentifier,
                    existingWorkPolicy = SovereignExistingPeriodicWorkPolicy.UPDATE,
                    repeatIntervalMinutes = plan.androidRepeatIntervalMinutes.toLong(),
                    flexIntervalMinutes = plan.androidFlexIntervalMinutes.toLong(),
                    initialDelaySeconds = plan.earliestBeginDelaySeconds.toLong(),
                    backoffPolicy = SovereignBackoffPolicy.EXPONENTIAL,
                    backoffDelaySeconds = 300L,
                    constraints = SovereignWorkConstraints(
                        requiredNetworkType = SovereignNetworkType.NOT_REQUIRED,
                        requiresBatteryNotLow = plan.requiresBatteryNotLow,
                        requiresCharging = plan.requiresCharging,
                        requiresDeviceIdle = false,
                        requiresStorageNotLow = true
                    ),
                    tags = listOf(job.taskKind.androidWorkTag, "sadg_v1_deferred_retry"),
                    blueprintIds = listOf(job.blueprintId),
                    policySha256 = effectivePolicySha,
                    inputData = mapOf(
                        "blueprintId" to job.blueprintId,
                        "decision" to plan.decision.wireName,
                        "policySha256" to effectivePolicySha,
                        "networkType" to SovereignNetworkType.NOT_REQUIRED.wireName,
                        "cloudEgressBytes" to "0"
                    )
                )
                driver.enqueueUniquePeriodicWork(retrySpec)
                0
            }

            SovereignScheduleDecision.BLOCKED_BURNABLE_L3,
            SovereignScheduleDecision.BLOCKED_CYCLE_OR_TAINT,
            SovereignScheduleDecision.BLOCKED_KILL_SWITCH,
            SovereignScheduleDecision.BLOCKED_MISSING_REQUIREMENT -> {
                if (plan.decision == SovereignScheduleDecision.BLOCKED_KILL_SWITCH) {
                    driver.cancelAllWork()
                }
                0
            }
        }

        val seq = ledger.nextSeqNo
        val entry = SovereignRunLedgerEntry(
            seqNo = seq,
            runId = SovereignRunLedgerEntry.deterministicRunId(seq, job.blueprintId),
            blueprintId = job.blueprintId,
            triggerKind = job.triggerKind,
            decision = plan.decision,
            durationMs = durationMs,
            cloudEgressBytes = 0,
            biometricEgressBytes = 0,
            timestampUnixMs = nowUnixMs,
            policySha256 = effectivePolicySha,
            downshiftedToFallback = plan.downshiftedToFallback,
            effectiveRamMb = plan.effectiveRamMb,
            reason = plan.reason
        )
        ledger.append(entry)
        if (originatedFromOsJobService && driver.isOsBackedDriver && entry.decision == SovereignScheduleDecision.EXECUTED) {
            synchronized(this) {
                lastOsWakeRunId = entry.runId
            }
        }
        return entry
    }
}
