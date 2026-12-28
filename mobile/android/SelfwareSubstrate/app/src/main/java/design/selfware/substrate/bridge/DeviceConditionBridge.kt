package design.selfware.substrate.bridge

import android.Manifest
import android.annotation.SuppressLint
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.ApplicationInfo
import android.content.pm.PackageManager
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraManager
import android.location.Location
import android.location.LocationManager
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.TrafficStats
import android.os.BatteryManager
import android.os.Build
import android.os.PowerManager
import android.os.Process
import android.telephony.TelephonyManager
import androidx.biometric.BiometricManager
import androidx.biometric.BiometricPrompt
import androidx.core.content.ContextCompat
import androidx.fragment.app.FragmentActivity
import design.selfware.substrate.peripherals.AndroidPeripheralBridge
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import java.util.Locale
import java.util.concurrent.atomic.AtomicBoolean

data class DeviceConditionSnapshot(
    val biometricStatusCode: Int = BiometricManager.BIOMETRIC_STATUS_UNKNOWN,
    val biometricStatusLabel: String = "unknown",
    val lastBiometricOutcome: String = "pending",
    val biometricAuthenticated: Boolean = false,
    val isEmulatorRuntime: Boolean = false,
    val cameraCount: Int = 0,
    val hasFrontCamera: Boolean = false,
    val hasBackCamera: Boolean = false,
    val cameraPermissionGranted: Boolean = false,
    val cameraFrameReady: Boolean = false,
    val injectedMediaLabel: String? = null,
    val locationPermissionGranted: Boolean = false,
    val locationProvider: String = "unavailable",
    val latitude: Double? = null,
    val longitude: Double? = null,
    val batteryPercent: Int = -1,
    val isCharging: Boolean = false,
    val batteryTemperatureCelsius: Float? = null,
    val thermalLevel: MobileThermalLevel = MobileThermalLevel.UNMEASURED,
    val networkTransport: String = "unknown",
    val networkGeneration: String = "unknown",
    val networkValidated: Boolean = false,
    val downstreamBandwidthKbps: Int = 0,
    val uidTxBytes: Long = TrafficStats.UNSUPPORTED.toLong(),
    val uidRxBytes: Long = TrafficStats.UNSUPPORTED.toLong(),
    val overrideActive: Boolean = false
) {
    val isUidTxMeasured: Boolean
        get() = uidTxBytes >= 0L

    val airGapZeroEgressOk: Boolean
        get() = uidTxBytes == 0L
}

internal interface IntentExtrasReader {
    fun hasExtra(name: String): Boolean
    fun getStringExtra(name: String): String?
}

internal class MapIntentExtrasReader(
    private val extras: Map<String, String?>
) : IntentExtrasReader {
    override fun hasExtra(name: String): Boolean = extras.containsKey(name)
    override fun getStringExtra(name: String): String? = extras[name]
}

/**
 * Real-world Android device-condition bridge for biometrics (`BiometricManager` / `BiometricPrompt`),
 * Camera2 inventory/frame readiness, on-device `LocationManager`, `BatteryManager` + `PowerManager`
 * thermal telemetry, `ConnectivityManager` 2G-5G network state, and OS `TrafficStats` Air-Gap checks.
 *
 * Also supports deterministic intent-extra / programmatic test overrides for reproducible Espresso and
 * Appium real-device / emulator testing without mutating or fabricating `TrafficStats` OS counters.
 * Intent-extra overrides are gated behind `ApplicationInfo.FLAG_DEBUGGABLE` so release builds ignore
 * external intent extras sent to exported `MainActivity`.
 */
class DeviceConditionBridge private constructor(
    private val context: Context?,
    private val debuggableProvider: () -> Boolean
) {
    constructor(context: Context) : this(
        context = context as Context?,
        debuggableProvider = { isContextDebuggable(context) }
    )

    private val _snapshot = MutableStateFlow(DeviceConditionSnapshot())
    val snapshot: StateFlow<DeviceConditionSnapshot> = _snapshot.asStateFlow()

    private var simThermal: MobileThermalLevel? = null
    private var simNetworkGeneration: String? = null
    private var simGpsCoords: Pair<Double, Double>? = null
    private var simBiometricMode: String? = null
    private var simCameraLabel: String? = null
    private var lastBiometricOutcome: String = "pending"
    private var hardwareBiometricAuthenticated: Boolean = false

    private val callbackLock = Any()
    private val refreshScope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private val refreshInFlight = AtomicBoolean(false)
    private val refreshPendingAgain = AtomicBoolean(false)
    @Volatile
    private var pendingRefreshJob: Job? = null
    @Volatile
    private var cameraInventoryProbed: Boolean = false
    @Volatile
    private var cachedCameraCount: Int = 0
    @Volatile
    private var cachedHasFrontCamera: Boolean = false
    @Volatile
    private var cachedHasBackCamera: Boolean = false

    private var networkCallback: ConnectivityManager.NetworkCallback? = null
    private var batteryReceiver: BroadcastReceiver? = null
    private var callbacksRegistered = false

    /**
     * Schedules a coalesced off-main-thread hardware telemetry refresh (`Dispatchers.Default`).
     * In headless JVM tests (`context == null`), runs synchronously with zero I/O overhead.
     */
    fun scheduleBackgroundRefresh() {
        if (context == null) {
            refresh()
            return
        }
        if (!refreshInFlight.compareAndSet(false, true)) {
            refreshPendingAgain.set(true)
            return
        }
        pendingRefreshJob = refreshScope.launch {
            try {
                do {
                    refreshPendingAgain.set(false)
                    runCatching { refresh() }
                } while (refreshPendingAgain.getAndSet(false))
            } finally {
                refreshInFlight.set(false)
            }
        }
    }

    fun registerCallbacks(runInitialRefreshSync: Boolean = false) {
        if (context == null) {
            refresh()
            return
        }
        synchronized(callbackLock) {
            if (!callbacksRegistered) {
                callbacksRegistered = true
                registerNetworkCallback()
                registerBatteryReceiver()
            }
        }
        if (runInitialRefreshSync) {
            refresh()
        } else {
            scheduleBackgroundRefresh()
        }
    }

    fun unregisterCallbacks() {
        val ctx: Context?
        val netCb: ConnectivityManager.NetworkCallback?
        val batRx: BroadcastReceiver?
        synchronized(callbackLock) {
            pendingRefreshJob?.cancel()
            pendingRefreshJob = null
            refreshPendingAgain.set(false)
            if (!callbacksRegistered) return
            callbacksRegistered = false
            ctx = context
            netCb = networkCallback
            batRx = batteryReceiver
            networkCallback = null
            batteryReceiver = null
        }
        if (ctx == null) return
        netCb?.let { cb ->
            runCatching {
                val cm = ctx.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
                cm?.unregisterNetworkCallback(cb)
            }
        }
        batRx?.let { rx ->
            runCatching { ctx.unregisterReceiver(rx) }
        }
    }

    fun applyIntentOverrides(intent: Intent?) {
        if (intent == null || !debuggableProvider()) return
        applyIntentOverridesFromReader(
            object : IntentExtrasReader {
                override fun hasExtra(name: String): Boolean = intent.hasExtra(name)
                override fun getStringExtra(name: String): String? = intent.getStringExtra(name)
            }
        )
    }

    internal fun applyIntentOverridesFromReader(reader: IntentExtrasReader?) {
        if (reader == null || !debuggableProvider()) return
        var touched = false
        reader.getStringExtra(EXTRA_SIM_THERMAL)?.trim()?.lowercase(Locale.US)?.let { raw ->
            touched = true
            simThermal = when (raw) {
                "nominal", "0" -> MobileThermalLevel.NOMINAL
                "fair", "1" -> MobileThermalLevel.FAIR
                "serious", "2" -> MobileThermalLevel.SERIOUS
                "critical", "3" -> MobileThermalLevel.CRITICAL
                "unmeasured" -> MobileThermalLevel.UNMEASURED
                else -> null
            }
        }
        if (reader.hasExtra(EXTRA_SIM_NETWORK)) {
            touched = true
            val rawNet = reader.getStringExtra(EXTRA_SIM_NETWORK)
            if (rawNet?.trim().equals("reset", ignoreCase = true)) {
                simNetworkGeneration = null
            } else {
                normalizeSimulatedNetworkToken(rawNet)?.let { simNetworkGeneration = it }
            }
        }
        reader.getStringExtra(EXTRA_SIM_GPS)?.trim()?.let { raw ->
            touched = true
            if (raw.equals("reset", ignoreCase = true)) {
                simGpsCoords = null
            } else {
                parseSimulatedGpsCoords(raw)?.let { simGpsCoords = it }
            }
        }
        reader.getStringExtra(EXTRA_SIM_BIOMETRIC)?.trim()?.lowercase(Locale.US)?.let { raw ->
            touched = true
            if (raw == "reset") {
                simBiometricMode = null
            } else if (raw.isNotEmpty()) {
                simBiometricMode = raw
            }
        }
        reader.getStringExtra(EXTRA_SIM_CAMERA)?.trim()?.let { raw ->
            touched = true
            if (raw.equals("reset", ignoreCase = true)) {
                simCameraLabel = null
            } else if (raw.isNotEmpty()) {
                simCameraLabel = raw
            }
        }
        if (!touched) return
        if (context == null) {
            refresh()
        } else {
            applyOverridesToCurrentSnapshotSync()
            scheduleBackgroundRefresh()
        }
    }

    /**
     * Synchronously projects deterministic intent/test overrides into [snapshot] in pure memory
     * without blocking the main thread on `CameraManager` / `BiometricManager` / `LocationManager`
     * Binder IPC during `MainActivity.onCreate`.
     */
    private fun applyOverridesToCurrentSnapshotSync() {
        val prev = _snapshot.value
        val activeThermal = simThermal
        val activeNet = simNetworkGeneration
        val activeGps = simGpsCoords
        val activeBio = simBiometricMode
        val activeCam = simCameraLabel
        if (activeBio != null) {
            hardwareBiometricAuthenticated = false
        }
        val overrideActive = activeThermal != null ||
            activeNet != null ||
            activeGps != null ||
            activeBio != null ||
            activeCam != null
        val net = activeNet?.let { resolveSimulatedNetworkTelemetry(it) }
        val bioLabel = resolveSimulatedBiometricStatusLabel(activeBio)
        _snapshot.value = prev.copy(
            biometricStatusLabel = bioLabel ?: if (!overrideActive && prev.overrideActive) "unknown" else prev.biometricStatusLabel,
            biometricAuthenticated = if (overrideActive) false else prev.biometricAuthenticated,
            cameraFrameReady = (prev.cameraCount > 0 && prev.cameraPermissionGranted) || !activeCam.isNullOrEmpty(),
            injectedMediaLabel = activeCam,
            locationProvider = when {
                activeGps != null -> "simulated_gnss"
                prev.locationProvider == "simulated_gnss" -> "unavailable"
                else -> prev.locationProvider
            },
            latitude = when {
                activeGps != null -> activeGps.first
                prev.locationProvider == "simulated_gnss" -> null
                else -> prev.latitude
            },
            longitude = when {
                activeGps != null -> activeGps.second
                prev.locationProvider == "simulated_gnss" -> null
                else -> prev.longitude
            },
            thermalLevel = activeThermal ?: if (!overrideActive && prev.overrideActive) MobileThermalLevel.UNMEASURED else prev.thermalLevel,
            networkTransport = net?.transport ?: if (!overrideActive && prev.overrideActive) "unknown" else prev.networkTransport,
            networkGeneration = net?.generation ?: if (!overrideActive && prev.overrideActive) "unknown" else prev.networkGeneration,
            networkValidated = net?.validated ?: if (!overrideActive && prev.overrideActive) false else prev.networkValidated,
            downstreamBandwidthKbps = net?.downstreamKbps ?: if (!overrideActive && prev.overrideActive) 0 else prev.downstreamBandwidthKbps,
            overrideActive = overrideActive
        )
    }

    fun setConditionOverride(
        thermal: MobileThermalLevel? = simThermal,
        networkGeneration: String? = simNetworkGeneration,
        gpsCoords: Pair<Double, Double>? = simGpsCoords,
        biometricMode: String? = simBiometricMode,
        cameraLabel: String? = simCameraLabel
    ) {
        simThermal = thermal
        simNetworkGeneration = normalizeSimulatedNetworkToken(networkGeneration)
        simGpsCoords = gpsCoords?.takeIf { (lat, lon) -> isValidSimulatedGpsCoords(lat, lon) }
        simBiometricMode = biometricMode?.trim()?.lowercase(Locale.US)?.takeIf { it.isNotEmpty() && it != "reset" }
        if (simBiometricMode != null) {
            hardwareBiometricAuthenticated = false
        }
        simCameraLabel = cameraLabel?.trim()?.takeIf { it.isNotEmpty() && !it.equals("reset", ignoreCase = true) }
        refresh()
    }

    fun clearConditionOverrides() {
        simThermal = null
        simNetworkGeneration = null
        simGpsCoords = null
        simBiometricMode = null
        simCameraLabel = null
        hardwareBiometricAuthenticated = false
        refresh()
    }

    fun stageLocalCameraFrame(label: String) {
        val trimmed = label.trim()
        if (trimmed.isEmpty()) return
        simCameraLabel = trimmed
        refresh()
    }

    fun authenticate(
        activity: FragmentActivity,
        reason: String = "Verify local vault unlock",
        onResult: (Boolean, String) -> Unit
    ) {
        resolveSimulatedBiometricAuthResult(simBiometricMode)?.let { (ok, outcome) ->
            hardwareBiometricAuthenticated = false
            lastBiometricOutcome = outcome
            refresh()
            onResult(ok, outcome)
            return
        }

        val ctx = context ?: run {
            hardwareBiometricAuthenticated = false
            lastBiometricOutcome = "unavailable:unknown"
            refresh()
            onResult(false, "unknown")
            return
        }

        val isEmulator = isAndroidEmulatorBuild()
        val authenticators = BiometricManager.Authenticators.BIOMETRIC_STRONG or
            BiometricManager.Authenticators.BIOMETRIC_WEAK
        val status = BiometricManager.from(ctx).canAuthenticate(authenticators)
        if (status != BiometricManager.BIOMETRIC_SUCCESS) {
            hardwareBiometricAuthenticated = false
            val label = mapBiometricStatus(status, isEmulator = isEmulator)
            lastBiometricOutcome = "unavailable:$label"
            refresh()
            onResult(false, label)
            return
        }

        val executor = ContextCompat.getMainExecutor(activity)
        val prompt = BiometricPrompt(
            activity,
            executor,
            object : BiometricPrompt.AuthenticationCallback() {
                override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) {
                    if (isEmulator) {
                        hardwareBiometricAuthenticated = false
                        lastBiometricOutcome = "simulated_authenticated"
                        refresh()
                        onResult(true, "simulated_authenticated")
                    } else {
                        hardwareBiometricAuthenticated = true
                        lastBiometricOutcome = "authenticated"
                        refresh()
                        onResult(true, "authenticated")
                    }
                }

                override fun onAuthenticationError(errorCode: Int, errString: CharSequence) {
                    hardwareBiometricAuthenticated = false
                    val outcome = if (errorCode == BiometricPrompt.ERROR_NEGATIVE_BUTTON ||
                        errorCode == BiometricPrompt.ERROR_USER_CANCELED
                    ) {
                        "cancelled"
                    } else {
                        "failed:$errString"
                    }
                    lastBiometricOutcome = outcome
                    refresh()
                    onResult(false, outcome)
                }

                override fun onAuthenticationFailed() {
                    hardwareBiometricAuthenticated = false
                    lastBiometricOutcome = "failed:not_recognized"
                    refresh()
                }
            }
        )

        val promptInfo = BiometricPrompt.PromptInfo.Builder()
            .setTitle("Selfware Sovereign Vault")
            .setSubtitle(reason)
            .setAllowedAuthenticators(authenticators)
            .setNegativeButtonText("Cancel")
            .build()
        prompt.authenticate(promptInfo)
    }

    fun refresh(): DeviceConditionSnapshot {
        val ctx = context
        val isEmulator = ctx != null && isAndroidEmulatorBuild()
        val rawBiometricCode = if (ctx != null) {
            val biometricAuthenticators = BiometricManager.Authenticators.BIOMETRIC_STRONG or
                BiometricManager.Authenticators.BIOMETRIC_WEAK
            runCatching {
                BiometricManager.from(ctx).canAuthenticate(biometricAuthenticators)
            }.getOrDefault(BiometricManager.BIOMETRIC_STATUS_UNKNOWN)
        } else {
            BiometricManager.BIOMETRIC_STATUS_UNKNOWN
        }
        if (rawBiometricCode != BiometricManager.BIOMETRIC_SUCCESS || isEmulator || simBiometricMode != null) {
            hardwareBiometricAuthenticated = false
        }
        val biometricLabel = resolveSimulatedBiometricStatusLabel(simBiometricMode)
            ?: mapBiometricStatus(rawBiometricCode, isEmulator = isEmulator)

        val camPermission = ctx != null && runCatching {
            ContextCompat.checkSelfPermission(ctx, Manifest.permission.CAMERA) ==
                PackageManager.PERMISSION_GRANTED
        }.getOrDefault(false)
        var cameraCount = cachedCameraCount
        var hasFront = cachedHasFrontCamera
        var hasBack = cachedHasBackCamera
        if (ctx != null && !cameraInventoryProbed) {
            runCatching {
                val cm = ctx.getSystemService(Context.CAMERA_SERVICE) as? CameraManager
                val ids = cm?.cameraIdList.orEmpty()
                var probedFront = false
                var probedBack = false
                for (camId in ids) {
                    val facing = cm?.getCameraCharacteristics(camId)?.get(CameraCharacteristics.LENS_FACING)
                    when (facing) {
                        CameraCharacteristics.LENS_FACING_FRONT -> probedFront = true
                        CameraCharacteristics.LENS_FACING_BACK -> probedBack = true
                    }
                }
                cachedCameraCount = ids.size
                cachedHasFrontCamera = probedFront
                cachedHasBackCamera = probedBack
                cameraInventoryProbed = true
                cameraCount = cachedCameraCount
                hasFront = cachedHasFrontCamera
                hasBack = cachedHasBackCamera
            }
        }
        val cameraFrameReady = (cameraCount > 0 && camPermission) || !simCameraLabel.isNullOrEmpty()

        val locationGranted = if (ctx != null) {
            val coarseGranted = runCatching {
                ContextCompat.checkSelfPermission(
                    ctx,
                    Manifest.permission.ACCESS_COARSE_LOCATION
                ) == PackageManager.PERMISSION_GRANTED
            }.getOrDefault(false)
            val fineGranted = runCatching {
                ContextCompat.checkSelfPermission(
                    ctx,
                    Manifest.permission.ACCESS_FINE_LOCATION
                ) == PackageManager.PERMISSION_GRANTED
            }.getOrDefault(false)
            coarseGranted || fineGranted
        } else {
            false
        }
        val (locProvider, lat, lon) = resolveLocation(locationGranted)

        val (batteryPct, charging, tempC) = readBatteryTelemetry()
        val thermal = simThermal ?: readThermalLevel()
        val (netTransport, netGen, netValidated, netKbps) = readNetworkTelemetry()

        val (txBytes, rxBytes) = if (ctx != null) {
            runCatching {
                val uid = Process.myUid()
                TrafficStats.getUidTxBytes(uid) to TrafficStats.getUidRxBytes(uid)
            }.getOrDefault(TrafficStats.UNSUPPORTED.toLong() to TrafficStats.UNSUPPORTED.toLong())
        } else {
            TrafficStats.UNSUPPORTED.toLong() to TrafficStats.UNSUPPORTED.toLong()
        }

        val overrideActive = simThermal != null ||
            simNetworkGeneration != null ||
            simGpsCoords != null ||
            simBiometricMode != null ||
            simCameraLabel != null

        val snap = DeviceConditionSnapshot(
            biometricStatusCode = rawBiometricCode,
            biometricStatusLabel = biometricLabel,
            lastBiometricOutcome = lastBiometricOutcome,
            biometricAuthenticated = hardwareBiometricAuthenticated && !overrideActive && !isEmulator,
            isEmulatorRuntime = isEmulator,
            cameraCount = cameraCount,
            hasFrontCamera = hasFront,
            hasBackCamera = hasBack,
            cameraPermissionGranted = camPermission,
            cameraFrameReady = cameraFrameReady,
            injectedMediaLabel = simCameraLabel,
            locationPermissionGranted = locationGranted,
            locationProvider = locProvider,
            latitude = lat,
            longitude = lon,
            batteryPercent = batteryPct,
            isCharging = charging,
            batteryTemperatureCelsius = tempC,
            thermalLevel = thermal,
            networkTransport = netTransport,
            networkGeneration = netGen,
            networkValidated = netValidated,
            downstreamBandwidthKbps = netKbps,
            uidTxBytes = txBytes,
            uidRxBytes = rxBytes,
            overrideActive = overrideActive
        )
        _snapshot.value = snap
        return snap
    }

    @SuppressLint("MissingPermission")
    private fun resolveLocation(permissionGranted: Boolean): Triple<String, Double?, Double?> {
        simGpsCoords?.let { (lat, lon) ->
            return Triple("simulated_gnss", lat, lon)
        }
        if (!permissionGranted) {
            return Triple("permission_denied", null, null)
        }
        val ctx = context ?: return Triple("unavailable", null, null)
        return runCatching {
            val lm = ctx.getSystemService(Context.LOCATION_SERVICE) as? LocationManager
                ?: return@runCatching Triple("unavailable", null, null)
            val providers = listOf(
                LocationManager.GPS_PROVIDER,
                LocationManager.NETWORK_PROVIDER,
                LocationManager.PASSIVE_PROVIDER
            )
            var best: Location? = null
            var bestAgeNanos: Long = Long.MAX_VALUE
            var usedProvider = "no_fix"
            var sawStaleFix = false
            val nowElapsedNs = AndroidPeripheralBridge.safeElapsedRealtimeNanos()
            for (provider in providers) {
                if (runCatching { lm.isProviderEnabled(provider) }.getOrDefault(false)) {
                    val loc = runCatching { lm.getLastKnownLocation(provider) }.getOrNull()
                    if (loc != null) {
                        val verdict = AndroidPeripheralBridge.validateGnssLocationFreshness(
                            location = loc,
                            nowElapsedRealtimeNanos = nowElapsedNs,
                            maxAgeNanos = AndroidPeripheralBridge.MAX_SENSOR_FRESHNESS_NANOS
                        )
                        if (verdict.fresh) {
                            val age = verdict.ageNanos ?: Long.MAX_VALUE
                            if (age < bestAgeNanos) {
                                best = loc
                                bestAgeNanos = age
                                usedProvider = provider
                            }
                        } else {
                            sawStaleFix = true
                        }
                    }
                }
            }
            if (best != null) {
                Triple(usedProvider, best.latitude, best.longitude)
            } else if (sawStaleFix) {
                Triple("stale_fix_rejected", null, null)
            } else {
                Triple("no_fix", null, null)
            }
        }.getOrDefault(Triple("unavailable", null, null))
    }

    private fun readBatteryTelemetry(): Triple<Int, Boolean, Float?> {
        val ctx = context ?: return Triple(-1, false, null)
        val bm = ctx.getSystemService(Context.BATTERY_SERVICE) as? BatteryManager
        val pct = runCatching {
            bm?.getIntProperty(BatteryManager.BATTERY_PROPERTY_CAPACITY) ?: -1
        }.getOrDefault(-1)
        val intent = runCatching {
            ContextCompat.registerReceiver(
                ctx,
                null,
                IntentFilter(Intent.ACTION_BATTERY_CHANGED),
                ContextCompat.RECEIVER_NOT_EXPORTED
            )
        }.getOrNull()
        val status = intent?.getIntExtra(BatteryManager.EXTRA_STATUS, -1) ?: -1
        val charging = bm?.isCharging ?: (
            status == BatteryManager.BATTERY_STATUS_CHARGING ||
                status == BatteryManager.BATTERY_STATUS_FULL
            )
        val rawTemp = intent?.getIntExtra(BatteryManager.EXTRA_TEMPERATURE, Int.MIN_VALUE) ?: Int.MIN_VALUE
        val tempC = if (rawTemp != Int.MIN_VALUE && rawTemp > -500) rawTemp / 10f else null
        return Triple(pct, charging, tempC)
    }

    private fun readThermalLevel(): MobileThermalLevel = Companion.readThermalLevel(context)

    internal data class NetworkTelemetry(
        val transport: String,
        val generation: String,
        val validated: Boolean,
        val downstreamKbps: Int
    )

    private fun readNetworkTelemetry(): NetworkTelemetry {
        simNetworkGeneration?.let { simNet ->
            return resolveSimulatedNetworkTelemetry(simNet)
        }
        val ctx = context ?: return NetworkTelemetry("unknown", "unknown", false, 0)
        val netPerm = ContextCompat.checkSelfPermission(ctx, Manifest.permission.ACCESS_NETWORK_STATE) ==
            PackageManager.PERMISSION_GRANTED
        if (!netPerm) {
            return NetworkTelemetry("permission_denied", "permission_denied", false, 0)
        }
        return runCatching {
            val cm = ctx.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
                ?: return@runCatching NetworkTelemetry("offline", "offline", false, 0)
            val active = cm.activeNetwork
                ?: return@runCatching NetworkTelemetry("offline", "offline", false, 0)
            val caps = cm.getNetworkCapabilities(active)
                ?: return@runCatching NetworkTelemetry("offline", "offline", false, 0)
            val validated = caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED)
            val downstream = caps.linkDownstreamBandwidthKbps.coerceAtLeast(0)
            val transport = when {
                caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) -> "wifi"
                caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) -> "cellular"
                caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) -> "ethernet"
                caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN) -> "vpn"
                else -> "other"
            }
            val generation = if (transport == "cellular") {
                readCellularGeneration()
            } else {
                transport
            }
            NetworkTelemetry(transport, generation, validated, downstream)
        }.getOrDefault(NetworkTelemetry("unknown", "unknown", false, 0))
    }

    @Suppress("DEPRECATION")
    private fun readCellularGeneration(): String {
        val ctx = context ?: return "cellular_unprivileged"
        val tm = ctx.getSystemService(Context.TELEPHONY_SERVICE) as? TelephonyManager
            ?: return "cellular_unprivileged"
        return try {
            val networkType = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
                tm.dataNetworkType
            } else {
                @Suppress("DEPRECATION")
                tm.networkType
            }
            when (networkType) {
                TelephonyManager.NETWORK_TYPE_GPRS,
                TelephonyManager.NETWORK_TYPE_EDGE,
                TelephonyManager.NETWORK_TYPE_CDMA,
                TelephonyManager.NETWORK_TYPE_1xRTT,
                TelephonyManager.NETWORK_TYPE_IDEN,
                TelephonyManager.NETWORK_TYPE_GSM -> "2g"
                TelephonyManager.NETWORK_TYPE_UMTS,
                TelephonyManager.NETWORK_TYPE_EVDO_0,
                TelephonyManager.NETWORK_TYPE_EVDO_A,
                TelephonyManager.NETWORK_TYPE_HSDPA,
                TelephonyManager.NETWORK_TYPE_HSUPA,
                TelephonyManager.NETWORK_TYPE_HSPA,
                TelephonyManager.NETWORK_TYPE_EVDO_B,
                TelephonyManager.NETWORK_TYPE_EHRPD,
                TelephonyManager.NETWORK_TYPE_HSPAP,
                TelephonyManager.NETWORK_TYPE_TD_SCDMA -> "3g"
                TelephonyManager.NETWORK_TYPE_LTE,
                TelephonyManager.NETWORK_TYPE_IWLAN -> "4g"
                TelephonyManager.NETWORK_TYPE_NR -> "5g"
                else -> "cellular_unknown"
            }
        } catch (_: SecurityException) {
            "cellular_unprivileged"
        }
    }

    private fun registerNetworkCallback() {
        val ctx = context ?: return
        val netPerm = ContextCompat.checkSelfPermission(ctx, Manifest.permission.ACCESS_NETWORK_STATE) ==
            PackageManager.PERMISSION_GRANTED
        if (!netPerm) return
        runCatching {
            val cm = ctx.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager ?: return
            val cb = object : ConnectivityManager.NetworkCallback() {
                override fun onAvailable(network: Network) {
                    scheduleBackgroundRefresh()
                }

                override fun onLost(network: Network) {
                    scheduleBackgroundRefresh()
                }

                override fun onCapabilitiesChanged(network: Network, networkCapabilities: NetworkCapabilities) {
                    scheduleBackgroundRefresh()
                }
            }
            cm.registerDefaultNetworkCallback(cb)
            networkCallback = cb
        }
    }

    private fun registerBatteryReceiver() {
        val ctx = context ?: return
        runCatching {
            val rx = object : BroadcastReceiver() {
                override fun onReceive(context: Context?, intent: Intent?) {
                    scheduleBackgroundRefresh()
                }
            }
            ContextCompat.registerReceiver(
                ctx,
                rx,
                IntentFilter(Intent.ACTION_BATTERY_CHANGED),
                ContextCompat.RECEIVER_NOT_EXPORTED
            )
            batteryReceiver = rx
        }
    }

    private fun mapBiometricStatus(code: Int, isEmulator: Boolean = false): String = Companion.mapBiometricStatus(code, isEmulator)

    companion object {
        const val EXTRA_TEST_SEED = "selfware_test_seed"
        const val TEST_SEED_27_WIDGETS = "27_widgets"
        const val EXTRA_SIM_THERMAL = "selfware_sim_thermal"
        const val EXTRA_SIM_NETWORK = "selfware_sim_network"
        const val EXTRA_SIM_GPS = "selfware_sim_gps"
        const val EXTRA_SIM_BIOMETRIC = "selfware_sim_biometric"
        const val EXTRA_SIM_CAMERA = "selfware_sim_camera"

        internal fun isAndroidEmulatorBuild(
            fingerprint: String? = Build.FINGERPRINT,
            model: String? = Build.MODEL,
            manufacturer: String? = Build.MANUFACTURER,
            brand: String? = Build.BRAND,
            device: String? = Build.DEVICE,
            product: String? = Build.PRODUCT,
            hardware: String? = Build.HARDWARE
        ): Boolean {
            val fp = fingerprint.orEmpty().lowercase(Locale.US)
            val mdl = model.orEmpty().lowercase(Locale.US)
            val mfg = manufacturer.orEmpty().lowercase(Locale.US)
            val brd = brand.orEmpty().lowercase(Locale.US)
            val dev = device.orEmpty().lowercase(Locale.US)
            val prd = product.orEmpty().lowercase(Locale.US)
            val hw = hardware.orEmpty().lowercase(Locale.US)
            if (fp.startsWith("generic") ||
                fp.startsWith("unknown") ||
                fp.contains("emulator") ||
                fp.contains("sdk_gphone") ||
                (fp.contains("test-keys") && (prd.contains("sdk") || hw.contains("goldfish") || hw.contains("ranchu")))
            ) {
                return true
            }
            if (mdl.contains("google_sdk") ||
                mdl.contains("emulator") ||
                mdl.contains("android sdk built for") ||
                mdl.contains("sdk_gphone")
            ) {
                return true
            }
            if (mfg.contains("genymotion")) return true
            if (hw.contains("goldfish") ||
                hw.contains("ranchu") ||
                hw.contains("vbox86") ||
                hw.contains("cutf_cvm") ||
                hw.contains("vsoc")
            ) {
                return true
            }
            if (prd.contains("sdk_gphone") ||
                prd.contains("google_sdk") ||
                prd.contains("sdk_x86") ||
                prd.contains("sdk_google") ||
                prd.contains("vbox86p") ||
                prd.contains("emulator") ||
                prd.contains("simulator")
            ) {
                return true
            }
            return brd.startsWith("generic") && dev.startsWith("generic")
        }

        internal fun mapBiometricStatus(code: Int, isEmulator: Boolean = false): String {
            if (isEmulator) {
                return if (code == BiometricManager.BIOMETRIC_SUCCESS) {
                    "simulated_biometric"
                } else {
                    "simulated_unavailable"
                }
            }
            return when (code) {
                BiometricManager.BIOMETRIC_SUCCESS -> "enrolled_ready"
                BiometricManager.BIOMETRIC_ERROR_NONE_ENROLLED -> "none_enrolled"
                BiometricManager.BIOMETRIC_ERROR_NO_HARDWARE -> "no_hardware"
                BiometricManager.BIOMETRIC_ERROR_HW_UNAVAILABLE -> "hw_unavailable"
                BiometricManager.BIOMETRIC_ERROR_SECURITY_UPDATE_REQUIRED -> "security_update_required"
                BiometricManager.BIOMETRIC_ERROR_UNSUPPORTED -> "unsupported"
                else -> "unknown"
            }
        }

        internal fun isDebuggableFlags(flags: Int): Boolean =
            (flags and ApplicationInfo.FLAG_DEBUGGABLE) != 0

        internal fun isContextDebuggable(context: Context): Boolean =
            isDebuggableFlags(runCatching { context.applicationInfo?.flags ?: 0 }.getOrDefault(0))

        internal fun createForTesting(applicationFlags: Int = 0): DeviceConditionBridge =
            DeviceConditionBridge(
                context = null,
                debuggableProvider = { isDebuggableFlags(applicationFlags) }
            )

        internal fun readThermalLevel(
            context: Context?,
            sdkInt: Int = Build.VERSION.SDK_INT
        ): MobileThermalLevel {
            val ctx = context ?: return MobileThermalLevel.UNMEASURED
            if (sdkInt < Build.VERSION_CODES.Q) return MobileThermalLevel.UNMEASURED
            return runCatching {
                val pm = ctx.getSystemService(Context.POWER_SERVICE) as? PowerManager
                    ?: return MobileThermalLevel.UNMEASURED
                when (val status = pm.currentThermalStatus) {
                    PowerManager.THERMAL_STATUS_NONE,
                    PowerManager.THERMAL_STATUS_LIGHT -> MobileThermalLevel.NOMINAL
                    PowerManager.THERMAL_STATUS_MODERATE -> MobileThermalLevel.SERIOUS
                    PowerManager.THERMAL_STATUS_SEVERE -> MobileThermalLevel.SERIOUS
                    else -> if (status >= PowerManager.THERMAL_STATUS_CRITICAL) {
                        MobileThermalLevel.CRITICAL
                    } else {
                        MobileThermalLevel.UNMEASURED
                    }
                }
            }.getOrDefault(MobileThermalLevel.UNMEASURED)
        }

        internal fun isValidSimulatedGpsCoords(lat: Double, lon: Double): Boolean =
            lat.isFinite() && lon.isFinite() && lat in -90.0..90.0 && lon in -180.0..180.0

        internal fun parseSimulatedGpsCoords(raw: String?): Pair<Double, Double>? {
            val cleaned = raw?.trim() ?: return null
            val parts = cleaned.split(",")
            if (parts.size != 2) return null
            val lat = parts[0].trim().toDoubleOrNull() ?: return null
            val lon = parts[1].trim().toDoubleOrNull() ?: return null
            return if (isValidSimulatedGpsCoords(lat, lon)) lat to lon else null
        }

        internal fun normalizeSimulatedNetworkToken(raw: String?): String? {
            val cleaned = raw?.trim()?.lowercase(Locale.US) ?: return null
            if (cleaned.isEmpty() || cleaned == "reset") return null
            return cleaned
        }

        internal fun resolveSimulatedNetworkTelemetry(simNet: String): NetworkTelemetry =
            when (simNet.trim().lowercase(Locale.US)) {
                "offline", "none" -> NetworkTelemetry("offline", "offline", false, 0)
                "2g", "2g-gprs-lossy" -> NetworkTelemetry("cellular", "2g", true, 50)
                "3g", "3g-umts-good" -> NetworkTelemetry("cellular", "3g", true, 1500)
                "4g", "4g-lte-advanced-good" -> NetworkTelemetry("cellular", "4g", true, 25000)
                "5g" -> NetworkTelemetry("cellular", "5g", true, 100000)
                "wifi" -> NetworkTelemetry("wifi", "wifi", true, 100000)
                else -> NetworkTelemetry("unknown", "unknown", false, 0)
            }

        internal fun resolveSimulatedBiometricStatusLabel(simMode: String?): String? =
            when (simMode?.trim()?.lowercase(Locale.US)) {
                "pass", "matched", "enrolled", "authenticated" -> "enrolled_ready"
                "fail", "failed" -> "none_enrolled"
                else -> null
            }

        internal fun resolveSimulatedBiometricAuthResult(simMode: String?): Pair<Boolean, String>? =
            when (simMode?.trim()?.lowercase(Locale.US)) {
                "pass", "matched", "enrolled", "authenticated" -> true to "authenticated"
                "fail", "failed" -> false to "failed:override_rejected"
                else -> null
            }
    }
}
