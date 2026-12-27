package design.selfware.substrate.peripherals

import android.Manifest
import android.annotation.SuppressLint
import android.app.ActivityManager
import android.bluetooth.BluetoothAdapter
import android.bluetooth.BluetoothManager
import android.bluetooth.le.ScanCallback
import android.bluetooth.le.ScanFilter
import android.bluetooth.le.ScanResult
import android.bluetooth.le.ScanSettings
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.hardware.Sensor
import android.hardware.SensorEvent
import android.hardware.SensorEventListener
import android.hardware.SensorManager
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraManager
import android.hardware.display.DisplayManager
import android.hardware.usb.UsbDevice
import android.hardware.usb.UsbManager
import android.location.Location
import android.location.LocationManager
import android.media.Image
import android.net.Uri
import android.nfc.NfcAdapter
import android.os.BatteryManager
import android.os.Build
import android.os.Environment
import android.os.Handler
import android.os.HandlerThread
import android.os.ParcelUuid
import android.os.PowerManager
import android.os.StatFs
import android.os.SystemClock
import android.os.VibrationEffect
import android.os.Vibrator
import android.os.VibratorManager
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyInfo
import android.security.keystore.KeyProperties
import android.security.keystore.StrongBoxUnavailableException
import android.view.Display
import android.view.WindowInsets
import android.view.WindowManager
import androidx.biometric.BiometricManager
import androidx.core.content.ContextCompat
import design.selfware.substrate.bridge.SelfwareCoreJni
import design.selfware.substrate.bridge.ViewportClass
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.security.KeyFactory
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.MessageDigest
import java.security.spec.ECGenParameterSpec
import java.util.Locale
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference
import kotlin.math.roundToInt

/**
 * Sovereign Android Peripheral & Hardware Interface Bridge.
 *
 * Implements the native Android HAL counterpart to `crates/selfware-mobile/src/peripherals.rs`:
 * - Probes real hardware capabilities, live sensors, radios, StrongBox/TEE HSM, cameras,
 *   and OS runtime permission states without crashing on emulators or API 28-36 devices.
 * - Executes local-only hardware commands (Haptics, IMU/Barometer snapshot, Camera Torch,
 *   USB Host enumeration, bounded BLE GATT scanning, and System Telemetry) with zero cloud
 *   egress (`airgap_verified = false` by default until an OS socket zero-egress witness is verified).
 * - Exposes pure-Kotlin contract builders, USB classifiers, haptic waveform generators, and
 *   BLE UUID filter validators so the full wire protocol is verified in JVM unit tests.
 */
object AndroidPeripheralBridge {

    const val BLUETOOTH_BASE_UUID_SUFFIX: String = "-0000-1000-8000-00805F9B34FB"
    const val MIN_HAPTIC_DURATION_MS: Long = 10L
    const val MAX_HAPTIC_DURATION_MS: Long = 10_000L
    const val MIN_BLE_SCAN_TIMEOUT_MS: Long = 100L
    const val MAX_BLE_SCAN_TIMEOUT_MS: Long = 15_000L
    const val MIN_IMU_TIMEOUT_MS: Long = 50L
    const val MAX_IMU_TIMEOUT_MS: Long = 5_000L
    const val MAX_SENSOR_FRESHNESS_NANOS: Long = 30_000_000_000L
    const val MAX_FUTURE_CLOCK_SKEW_NANOS: Long = 2_000_000_000L

    private val keystoreProbeLock = Any()

    @Volatile
    private var cachedVerifiedStrongBox: Boolean? = null

    @Volatile
    private var cachedVerifiedHardwareKeystore: Boolean? = null

    @Volatile
    private var cachedMeasuredComputeBackend: String? = null

    internal fun resetRuntimeProbeCachesForTest() {
        synchronized(keystoreProbeLock) {
            cachedVerifiedStrongBox = null
            cachedVerifiedHardwareKeystore = null
            cachedMeasuredComputeBackend = null
        }
    }

    /** Structural view matching CameraX `ImageInfo.getTimestamp()` without forcing a CameraX compile dependency. */
    interface CameraImageInfoTimestampView {
        val timestamp: Long
    }

    /** Structural view matching CameraX `ImageProxy.getImageInfo().getTimestamp()`. */
    interface CameraImageProxyTimestampView {
        val imageInfo: CameraImageInfoTimestampView
    }

    data class SensorFreshnessVerdict(
        val fresh: Boolean,
        val sampleTimestampNanos: Long?,
        val referenceNowNanos: Long,
        val ageNanos: Long?,
        val maxFreshnessNanos: Long = MAX_SENSOR_FRESHNESS_NANOS,
        val rejectionReason: String? = null
    )

    /** All 12 canonical `PeripheralInterface` snake_case identifiers matching Rust. */
    val ALL_INTERFACES: List<String> = listOf(
        "audio_mic",
        "audio_speaker",
        "haptics",
        "camera_optical",
        "imu_motion",
        "environment_sensors",
        "ble_gatt",
        "nfc_ndef",
        "usb_host",
        "biometric_hsm",
        "local_gnss",
        "system_telemetry"
    )

    /** Pure-Kotlin haptic waveform descriptor mapped onto `VibrationEffect`. */
    data class HapticWaveformSpec(
        val pattern: String,
        val timingsMs: LongArray,
        val amplitudes: IntArray,
        val isOneShot: Boolean
    ) {
        override fun equals(other: Any?): Boolean {
            if (this === other) return true
            if (other !is HapticWaveformSpec) return false
            return pattern == other.pattern &&
                timingsMs.contentEquals(other.timingsMs) &&
                amplitudes.contentEquals(other.amplitudes) &&
                isOneShot == other.isOneShot
        }

        override fun hashCode(): Int {
            var result = pattern.hashCode()
            result = 31 * result + timingsMs.contentHashCode()
            result = 31 * result + amplitudes.contentHashCode()
            result = 31 * result + isOneShot.hashCode()
            return result
        }
    }

    /** USB-IF device/interface classification matching Rust `classify_usb_device`. */
    data class UsbClassInfo(
        val deviceClass: String,
        val classCode: Int,
        val subclass: Int,
        val protocol: Int,
        val description: String,
        val iosStandardAccessible: Boolean,
        val androidHostAccessible: Boolean
    )

    /** Validation result for requested BLE scan service UUID filters. */
    data class BleFilterValidationResult(
        val ok: Boolean,
        val canonicalUuids: List<String>,
        val error: String? = null
    )

    /** Per-interface status tuple serialized inside `DevicePeripheralInventory`. */
    data class InterfaceProbeStatus(
        val interfaceName: String,
        val availability: String,
        val permission: String,
        val detail: String? = null
    )

    /** Display and screen-fit metrics for visual capability mapping. */
    data class DisplayCapabilityMetrics(
        val screenWidthPx: Int,
        val screenHeightPx: Int,
        val densityDpi: Int,
        val widthDp: Float,
        val heightDp: Float,
        val viewportClass: String,
        val safeAreaTopDp: Float,
        val safeAreaBottomDp: Float,
        val refreshRateHz: Float
    )

    /** Concrete Micro-App / agent tool descriptor mapped from a peripheral interface. */
    data class MappedToolDescriptor(
        val toolName: String,
        val category: String,
        val requiresForeground: Boolean,
        val permissionKey: String,
        val appBuilderHint: String
    ) {
        fun toJson(): JSONObject = JSONObject()
            .put("tool_name", toolName)
            .put("category", category)
            .put("requires_foreground", requiresForeground)
            .put("permission_key", permissionKey)
            .put("app_builder_hint", appBuilderHint)
    }

    /** Per-interface service capability entry matching Rust `InterfaceServiceEntry`. */
    data class InterfaceServiceEntry(
        val interfaceName: String,
        val status: String,
        val observedSource: String,
        val platformRestriction: String? = null,
        val mappedTools: List<MappedToolDescriptor> = emptyList()
    ) {
        fun toJson(): JSONObject {
            val toolsArr = JSONArray()
            mappedTools.forEach { toolsArr.put(it.toJson()) }
            val obj = JSONObject()
                .put("interface", interfaceName)
                .put("status", status)
                .put("observed_source", observedSource)
                .put("mapped_tools", toolsArr)
            if (!platformRestriction.isNullOrBlank()) {
                obj.put("platform_restriction", platformRestriction)
            }
            return obj
        }
    }

    /** Solana Mobile / Solana Seeker service entry matching Rust `SagaCapabilityEntry`. */
    data class SolanaMobileCapabilityEntry(
        val serviceId: String,
        val displayName: String,
        val status: String,
        val observedPackage: String? = null,
        val deviceFamily: String = "Solana Seeker",
        val platformRestriction: String? = null,
        val mappedTools: List<MappedToolDescriptor> = emptyList()
    ) {
        fun toJson(): JSONObject {
            val toolsArr = JSONArray()
            mappedTools.forEach { toolsArr.put(it.toJson()) }
            val obj = JSONObject()
                .put("service_id", serviceId)
                .put("display_name", displayName)
                .put("status", status)
                .put("device_family", deviceFamily)
                .put("mapped_tools", toolsArr)
            if (!observedPackage.isNullOrBlank()) {
                obj.put("observed_package", observedPackage)
            }
            if (!platformRestriction.isNullOrBlank()) {
                obj.put("platform_restriction", platformRestriction)
            }
            return obj
        }
    }

    // -----------------------------------------------------------------------
    // 1. Live Android Hardware Bridge Operations (Crash-Safe on API 28-36)
    // -----------------------------------------------------------------------

    /**
     * Probes live Android hardware features, `SensorManager`, BLE/NFC adapters, USB Host
     * devices, Camera2 capabilities, Vibrator amplitude support, StrongBox HSM, Battery/Thermal,
     * and OS runtime permissions. Returns a JSON object matching Rust `DevicePeripheralInventory`.
     */
    fun probeInventory(context: Context): JSONObject {
        val appContext = context.applicationContext ?: context
        val pm = safeCall { appContext.packageManager }

        fun hasFeature(feature: String): Boolean =
            safeCall { pm?.hasSystemFeature(feature) } ?: false

        val hasMic = hasFeature(PackageManager.FEATURE_MICROPHONE)
        val hasAudioOutput = hasFeature(PackageManager.FEATURE_AUDIO_OUTPUT)
        val hasCameraAny = hasFeature(PackageManager.FEATURE_CAMERA_ANY)
        val hasCameraFlashFeature = hasFeature(PackageManager.FEATURE_CAMERA_FLASH)
        val hasBleFeature = hasFeature(PackageManager.FEATURE_BLUETOOTH_LE)
        val hasNfcFeature = hasFeature(PackageManager.FEATURE_NFC)
        val hasUsbHost = hasFeature(PackageManager.FEATURE_USB_HOST)
        val hasAccelFeature = hasFeature(PackageManager.FEATURE_SENSOR_ACCELEROMETER)
        val hasGyroFeature = hasFeature(PackageManager.FEATURE_SENSOR_GYROSCOPE)
        val hasBarometerFeature = hasFeature(PackageManager.FEATURE_SENSOR_BAROMETER)
        val hasGpsFeature = hasFeature(PackageManager.FEATURE_LOCATION_GPS)
        val hasStrongBox = probeVerifiedStrongBoxKeystore(appContext)
        val hasHardwareKeystore = probeVerifiedHardwareKeystore(appContext)
        val biometricAuthCode = safeCall {
            BiometricManager.from(appContext)
                .canAuthenticate(BiometricManager.Authenticators.BIOMETRIC_STRONG)
        } ?: BiometricManager.BIOMETRIC_STATUS_UNKNOWN
        val (_, biometricEnrolled, biometricHsmStatus) = evaluateBiometricHsmStatus(
            hasStrongBox = hasStrongBox,
            hasHardwareKeystore = hasHardwareKeystore,
            biometricAuthCode = biometricAuthCode
        )

        // Live sensors via SensorManager.
        val sensorManager = safeCall { appContext.getSystemService(Context.SENSOR_SERVICE) as? SensorManager }
        val allSensors: List<Sensor> = safeCall { sensorManager?.getSensorList(Sensor.TYPE_ALL) }.orEmpty()
        val sensorNames = allSensors.mapNotNull { sensor ->
            safeCall { sensor.name }?.takeIf { it.isNotBlank() }
        }.distinct()
        val hasImuLive = hasAccelFeature || hasGyroFeature || allSensors.any {
            it.type == Sensor.TYPE_ACCELEROMETER || it.type == Sensor.TYPE_GYROSCOPE
        }
        val hasEnvLive = hasBarometerFeature || allSensors.any {
            it.type == Sensor.TYPE_PRESSURE ||
                it.type == Sensor.TYPE_LIGHT ||
                it.type == Sensor.TYPE_RELATIVE_HUMIDITY ||
                it.type == Sensor.TYPE_AMBIENT_TEMPERATURE
        }

        // Runtime permission states.
        val micPerm = runtimePermissionStatus(appContext, Manifest.permission.RECORD_AUDIO)
        val cameraPerm = runtimePermissionStatus(appContext, Manifest.permission.CAMERA)
        val gpsPerm = runtimePermissionStatus(appContext, Manifest.permission.ACCESS_FINE_LOCATION)
        val blePerm = blePermissionStatus(appContext)

        // Bluetooth LE adapter state (explicitly distinguishing SecurityException from unsupported/off).
        val bluetoothManager = safeCall {
            appContext.getSystemService(Context.BLUETOOTH_SERVICE) as? BluetoothManager
        }
        var bleSecurityBlocked = false
        val bluetoothAdapter = try {
            bluetoothManager?.adapter
        } catch (_: SecurityException) {
            bleSecurityBlocked = true
            null
        } catch (_: Throwable) {
            null
        }
        val adapterEnabled = if (bluetoothAdapter != null && !bleSecurityBlocked) {
            try {
                bluetoothAdapter.isEnabled
            } catch (_: SecurityException) {
                bleSecurityBlocked = true
                false
            } catch (_: Throwable) {
                false
            }
        } else {
            false
        }
        val bleState = when {
            !hasBleFeature -> "unsupported"
            bleSecurityBlocked || blePerm != "granted" -> "unauthorized"
            bluetoothAdapter == null -> "unsupported"
            adapterEnabled -> "on"
            else -> "off"
        }

        // NFC adapter state.
        val nfcAdapter = safeCall { NfcAdapter.getDefaultAdapter(appContext) }
        val nfcState = when {
            !hasNfcFeature || nfcAdapter == null -> "unsupported"
            safeCall { nfcAdapter.isEnabled } == true -> "on"
            else -> "off"
        }

        // USB Host count.
        val usbManager = safeCall { appContext.getSystemService(Context.USB_SERVICE) as? UsbManager }
        val attachedUsbCount = if (hasUsbHost) {
            safeCall { usbManager?.deviceList?.size } ?: 0
        } else {
            0
        }

        // Camera2 inventory (camera count, front/back, flash/torch).
        val cameraManager = safeCall {
            appContext.getSystemService(Context.CAMERA_SERVICE) as? CameraManager
        }
        val cameraIds = safeCall { cameraManager?.cameraIdList?.toList() }.orEmpty()
        var hasBackCam = false
        var hasFrontCam = false
        var hasTorch = hasCameraFlashFeature
        for (camId in cameraIds) {
            val chars = safeCall { cameraManager?.getCameraCharacteristics(camId) } ?: continue
            val facing = safeCall { chars.get(CameraCharacteristics.LENS_FACING) }
            if (facing == CameraCharacteristics.LENS_FACING_BACK) hasBackCam = true
            if (facing == CameraCharacteristics.LENS_FACING_FRONT) hasFrontCam = true
            if (safeCall { chars.get(CameraCharacteristics.FLASH_INFO_AVAILABLE) } == true) {
                hasTorch = true
            }
        }
        val cameraCount = cameraIds.size.coerceAtMost(255)

        // Vibrator / Haptics probe.
        val vibrator = resolveVibrator(appContext)
        val hasVibrator = safeCall { vibrator?.hasVibrator() } == true
        val hasAmplitude = safeCall { vibrator?.hasAmplitudeControl() } == true

        // Battery & thermal summary for SystemTelemetry detail.
        val powerManager = safeCall { appContext.getSystemService(Context.POWER_SERVICE) as? PowerManager }
        val thermalLabel = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            mapThermalStatus(safeCall { powerManager?.currentThermalStatus } ?: -1)
        } else {
            "unmeasured"
        }
        val batteryManager = safeCall { appContext.getSystemService(Context.BATTERY_SERVICE) as? BatteryManager }
        val batteryPct = safeCall {
            batteryManager?.getIntProperty(BatteryManager.BATTERY_PROPERTY_CAPACITY)
        }?.takeIf { it in 0..100 }

        val interfaces = listOf(
            InterfaceProbeStatus(
                interfaceName = "audio_mic",
                availability = resolveAvailability(hasMic, micPerm),
                permission = micPerm,
                detail = if (hasMic) "on_device_pcm" else null
            ),
            InterfaceProbeStatus(
                interfaceName = "audio_speaker",
                availability = if (hasAudioOutput) "available" else "hardware_absent",
                permission = "not_applicable",
                detail = if (hasAudioOutput) "local_audio_output" else null
            ),
            InterfaceProbeStatus(
                interfaceName = "haptics",
                availability = if (hasVibrator) "available" else "hardware_absent",
                permission = "not_applicable",
                detail = if (hasVibrator) "amplitude_control=$hasAmplitude" else null
            ),
            InterfaceProbeStatus(
                interfaceName = "camera_optical",
                availability = resolveAvailability(hasCameraAny || cameraCount > 0, cameraPerm),
                permission = cameraPerm,
                detail = "cameras=$cameraCount,torch=$hasTorch"
            ),
            InterfaceProbeStatus(
                interfaceName = "imu_motion",
                availability = if (hasImuLive) "available" else "hardware_absent",
                permission = "not_applicable",
                detail = "accel=$hasAccelFeature,gyro=$hasGyroFeature"
            ),
            InterfaceProbeStatus(
                interfaceName = "environment_sensors",
                availability = if (hasEnvLive) "available" else "hardware_absent",
                permission = "not_applicable",
                detail = "barometer=$hasBarometerFeature"
            ),
            InterfaceProbeStatus(
                interfaceName = "ble_gatt",
                availability = when {
                    !hasBleFeature -> "hardware_absent"
                    bleSecurityBlocked || blePerm != "granted" -> "permission_required"
                    bluetoothAdapter == null -> "hardware_absent"
                    bleState == "off" -> "disabled_by_user"
                    bleState == "on" -> "available"
                    else -> "disabled_by_user"
                },
                permission = blePerm,
                detail = "state=$bleState"
            ),
            InterfaceProbeStatus(
                interfaceName = "nfc_ndef",
                availability = when (nfcState) {
                    "on" -> "available"
                    "off" -> "disabled_by_user"
                    else -> "hardware_absent"
                },
                permission = "not_applicable",
                detail = "state=$nfcState"
            ),
            InterfaceProbeStatus(
                interfaceName = "usb_host",
                availability = if (hasUsbHost) "available" else "hardware_absent",
                permission = "not_applicable",
                detail = "attached_devices=$attachedUsbCount"
            ),
            biometricHsmStatus,
            InterfaceProbeStatus(
                interfaceName = "local_gnss",
                availability = resolveAvailability(hasGpsFeature, gpsPerm),
                permission = gpsPerm,
                detail = if (hasGpsFeature) "disabled_by_zero_location_manifest_policy" else null
            ),
            InterfaceProbeStatus(
                interfaceName = "system_telemetry",
                availability = "available",
                permission = "not_applicable",
                detail = "thermal=$thermalLabel,battery_pct=${batteryPct ?: -1}"
            )
        )

        return buildInventoryJson(
            platform = "android",
            osVersion = "Android ${Build.VERSION.RELEASE ?: "unknown"} (API ${Build.VERSION.SDK_INT})",
            probedAtMs = System.currentTimeMillis(),
            interfaces = interfaces,
            sensorNames = sensorNames,
            bleState = bleState,
            nfcState = nfcState,
            usbHostSupported = hasUsbHost,
            attachedUsbCount = attachedUsbCount,
            strongBoxOrSecureEnclave = hasStrongBox,
            hardwareBiometricEnrolled = biometricEnrolled,
            cameraCount = cameraCount,
            hasBackCamera = hasBackCam,
            hasFrontCamera = hasFrontCam,
            hasTorch = hasTorch
        )
    }

    /**
     * Triggers a local tactile haptic pattern via `VibrationEffect.createOneShot` /
     * `VibrationEffect.createWaveform`. Safe on emulators or devices without vibrators.
     */
    fun triggerHaptic(
        context: Context,
        pattern: String,
        intensity: Float = 0.8f,
        durationMs: Long = 40L
    ): JSONObject {
        val startNs = System.nanoTime()
        val spec = buildHapticWaveform(pattern, intensity, durationMs)
        val appContext = context.applicationContext ?: context
        val vibrator = resolveVibrator(appContext)
        if (vibrator == null || safeCall { vibrator.hasVibrator() } != true) {
            return buildPeripheralResultJson(
                ok = false,
                iface = "haptics",
                latencyUs = elapsedUs(startNs),
                error = "Device has no haptic vibrator hardware"
            )
        }

        return try {
            val hasAmplitude = safeCall { vibrator.hasAmplitudeControl() } == true
            val effect = if (spec.isOneShot) {
                val amp = if (hasAmplitude) spec.amplitudes.first() else VibrationEffect.DEFAULT_AMPLITUDE
                VibrationEffect.createOneShot(spec.timingsMs.first(), amp)
            } else if (hasAmplitude) {
                VibrationEffect.createWaveform(spec.timingsMs, spec.amplitudes, -1)
            } else {
                VibrationEffect.createWaveform(spec.timingsMs, -1)
            }
            vibrator.vibrate(effect)

            val payload = JSONObject()
                .put("pattern", spec.pattern)
                .put("is_one_shot", spec.isOneShot)
                .put("amplitude_control", hasAmplitude)
                .put("timings_ms", JSONArray(spec.timingsMs.toList()))
                .put("amplitudes", JSONArray(spec.amplitudes.toList()))
            buildPeripheralResultJson(
                ok = true,
                iface = "haptics",
                payload = payload,
                latencyUs = elapsedUs(startNs)
            )
        } catch (t: Throwable) {
            buildPeripheralResultJson(
                ok = false,
                iface = "haptics",
                latencyUs = elapsedUs(startNs),
                error = "Haptic playback failed: ${t.message ?: t.javaClass.simpleName}"
            )
        }
    }

    /**
     * Captures a bounded one-shot snapshot from accelerometer, gyroscope, and optionally
     * magnetometer and barometer via `SensorManager` on a dedicated `HandlerThread`,
     * guaranteeing clean listener unregistration in `finally`.
     */
    fun readImuSnapshot(
        context: Context,
        timeoutMs: Long = 500L,
        includeBarometer: Boolean = true,
        includeMagnetometer: Boolean = true
    ): JSONObject {
        val startNs = System.nanoTime()
        val boundedTimeout = timeoutMs.coerceIn(MIN_IMU_TIMEOUT_MS, MAX_IMU_TIMEOUT_MS)
        val appContext = context.applicationContext ?: context
        val sensorManager = safeCall {
            appContext.getSystemService(Context.SENSOR_SERVICE) as? SensorManager
        } ?: return buildPeripheralResultJson(
            ok = false,
            iface = "imu_motion",
            latencyUs = elapsedUs(startNs),
            error = "SensorManager unavailable on this host"
        )

        val accelSensor = safeCall { sensorManager.getDefaultSensor(Sensor.TYPE_ACCELEROMETER) }
        val gyroSensor = safeCall { sensorManager.getDefaultSensor(Sensor.TYPE_GYROSCOPE) }
        val magSensor = if (includeMagnetometer) {
            safeCall { sensorManager.getDefaultSensor(Sensor.TYPE_MAGNETIC_FIELD) }
        } else {
            null
        }
        val baroSensor = if (includeBarometer) {
            safeCall { sensorManager.getDefaultSensor(Sensor.TYPE_PRESSURE) }
        } else {
            null
        }

        val activeSensors = listOfNotNull(accelSensor, gyroSensor, magSensor, baroSensor)
        if (activeSensors.isEmpty()) {
            return buildPeripheralResultJson(
                ok = false,
                iface = "imu_motion",
                latencyUs = elapsedUs(startNs),
                error = "No IMU or barometer sensors present on device"
            )
        }

        val accelRef = AtomicReference<FloatArray?>(null)
        val gyroRef = AtomicReference<FloatArray?>(null)
        val magRef = AtomicReference<FloatArray?>(null)
        val pressureRef = AtomicReference<Float?>(null)
        val latch = CountDownLatch(activeSensors.size)

        val thread = HandlerThread("selfware-imu-snapshot")
        thread.start()
        val handler = Handler(thread.looper)

        val listener = object : SensorEventListener {
            override fun onSensorChanged(event: SensorEvent) {
                when (event.sensor.type) {
                    Sensor.TYPE_ACCELEROMETER -> {
                        if (accelRef.compareAndSet(null, event.values.copyOf())) latch.countDown()
                    }
                    Sensor.TYPE_GYROSCOPE -> {
                        if (gyroRef.compareAndSet(null, event.values.copyOf())) latch.countDown()
                    }
                    Sensor.TYPE_MAGNETIC_FIELD -> {
                        if (magRef.compareAndSet(null, event.values.copyOf())) latch.countDown()
                    }
                    Sensor.TYPE_PRESSURE -> {
                        val hpa = event.values.firstOrNull()
                        if (hpa != null && pressureRef.compareAndSet(null, hpa)) latch.countDown()
                    }
                }
            }

            override fun onAccuracyChanged(sensor: Sensor?, accuracy: Int) = Unit
        }

        try {
            for (sensor in activeSensors) {
                sensorManager.registerListener(
                    listener,
                    sensor,
                    SensorManager.SENSOR_DELAY_FASTEST,
                    handler
                )
            }
            latch.await(boundedTimeout, TimeUnit.MILLISECONDS)
        } catch (t: Throwable) {
            return buildPeripheralResultJson(
                ok = false,
                iface = "imu_motion",
                latencyUs = elapsedUs(startNs),
                error = "IMU sampling interrupted: ${t.message ?: t.javaClass.simpleName}"
            )
        } finally {
            safeCall { sensorManager.unregisterListener(listener) }
            safeCall { thread.quitSafely() }
        }

        val payload = JSONObject()
        accelRef.get()?.let { v -> payload.put("accelerometer_mps2", vec3Json(v)) }
        gyroRef.get()?.let { v -> payload.put("gyroscope_rads", vec3Json(v)) }
        magRef.get()?.let { v -> payload.put("magnetometer_ut", vec3Json(v)) }
        pressureRef.get()?.let { hpa -> payload.put("barometer_hpa", sanitizeFloat(hpa)) }
        payload.put("sampled_sensor_count", payload.length())

        val ok = payload.optInt("sampled_sensor_count", 0) > 0
        return buildPeripheralResultJson(
            ok = ok,
            iface = "imu_motion",
            payload = payload,
            latencyUs = elapsedUs(startNs),
            error = if (ok) null else "Timed out waiting ${boundedTimeout}ms for IMU samples"
        )
    }

    /**
     * Toggles the device's rear LED camera torch via `CameraManager.setTorchMode`.
     * Returns an honest error result when no flash-equipped camera is present.
     */
    fun toggleTorch(context: Context, enabled: Boolean): JSONObject {
        val startNs = System.nanoTime()
        val appContext = context.applicationContext ?: context
        val cameraManager = safeCall {
            appContext.getSystemService(Context.CAMERA_SERVICE) as? CameraManager
        } ?: return buildPeripheralResultJson(
            ok = false,
            iface = "camera_optical",
            latencyUs = elapsedUs(startNs),
            error = "CameraManager unavailable on this host"
        )

        return try {
            val cameraIds = cameraManager.cameraIdList
            var backFlashId: String? = null
            var anyFlashId: String? = null
            for (id in cameraIds) {
                val chars = cameraManager.getCameraCharacteristics(id)
                val hasFlash = chars.get(CameraCharacteristics.FLASH_INFO_AVAILABLE) == true
                if (!hasFlash) continue
                if (anyFlashId == null) anyFlashId = id
                if (chars.get(CameraCharacteristics.LENS_FACING) == CameraCharacteristics.LENS_FACING_BACK) {
                    backFlashId = id
                    break
                }
            }
            val chosenId = backFlashId ?: anyFlashId
                ?: return buildPeripheralResultJson(
                    ok = false,
                    iface = "camera_optical",
                    latencyUs = elapsedUs(startNs),
                    error = "No camera with LED torch hardware available"
                )

            cameraManager.setTorchMode(chosenId, enabled)
            val payload = JSONObject()
                .put("camera_id", chosenId)
                .put("torch_enabled", enabled)
            buildPeripheralResultJson(
                ok = true,
                iface = "camera_optical",
                payload = payload,
                latencyUs = elapsedUs(startNs)
            )
        } catch (t: Throwable) {
            buildPeripheralResultJson(
                ok = false,
                iface = "camera_optical",
                latencyUs = elapsedUs(startNs),
                error = "Torch toggle failed: ${t.message ?: t.javaClass.simpleName}"
            )
        }
    }

    /**
     * Enumerates attached USB Host peripherals via `UsbManager.deviceList`, classifying
     * every device and interface triple using [`classifyUsbClass`].
     */
    fun enumerateUsbDevices(context: Context): JSONObject {
        val startNs = System.nanoTime()
        val appContext = context.applicationContext ?: context
        val hasUsbHost = safeCall {
            appContext.packageManager?.hasSystemFeature(PackageManager.FEATURE_USB_HOST)
        } == true
        if (!hasUsbHost) {
            return buildPeripheralResultJson(
                ok = false,
                iface = "usb_host",
                latencyUs = elapsedUs(startNs),
                error = "USB Host mode is not supported on this device"
            )
        }

        val usbManager = safeCall {
            appContext.getSystemService(Context.USB_SERVICE) as? UsbManager
        } ?: return buildPeripheralResultJson(
            ok = false,
            iface = "usb_host",
            latencyUs = elapsedUs(startNs),
            error = "UsbManager unavailable"
        )

        return try {
            val devicesJson = JSONArray()
            val devices: Collection<UsbDevice> = usbManager.deviceList?.values ?: emptyList()
            for (device in devices) {
                val devClass = classifyUsbClass(
                    device.deviceClass,
                    device.deviceSubclass,
                    device.deviceProtocol
                )
                val ifacesJson = JSONArray()
                for (idx in 0 until device.interfaceCount) {
                    val usbIface = device.getInterface(idx)
                    val ifaceClass = classifyUsbClass(
                        usbIface.interfaceClass,
                        usbIface.interfaceSubclass,
                        usbIface.interfaceProtocol
                    )
                    ifacesJson.put(
                        JSONObject()
                            .put("id", usbIface.id)
                            .put("device_class", ifaceClass.deviceClass)
                            .put("class_code", ifaceClass.classCode)
                            .put("subclass", ifaceClass.subclass)
                            .put("protocol", ifaceClass.protocol)
                            .put("description", ifaceClass.description)
                            .put("endpoint_count", usbIface.endpointCount)
                    )
                }

                devicesJson.put(
                    JSONObject()
                        .put("device_id", device.deviceId)
                        .put("device_name", device.deviceName)
                        .put("vendor_id", device.vendorId)
                        .put("product_id", device.productId)
                        .put("product_name", safeCall { device.productName } ?: "")
                        .put("manufacturer_name", safeCall { device.manufacturerName } ?: "")
                        .put("device_class", devClass.deviceClass)
                        .put("class_code", devClass.classCode)
                        .put("has_permission", safeCall { usbManager.hasPermission(device) } == true)
                        .put("interfaces", ifacesJson)
                )
            }

            val payload = JSONObject()
                .put("count", devicesJson.length())
                .put("devices", devicesJson)
            buildPeripheralResultJson(
                ok = true,
                iface = "usb_host",
                payload = payload,
                latencyUs = elapsedUs(startNs)
            )
        } catch (t: Throwable) {
            buildPeripheralResultJson(
                ok = false,
                iface = "usb_host",
                latencyUs = elapsedUs(startNs),
                error = "USB enumeration failed: ${t.message ?: t.javaClass.simpleName}"
            )
        }
    }

    /**
     * Performs a bounded, permission-checked Bluetooth LE scan via `BluetoothLeScanner`.
     * Never crashes when BLE hardware is absent, powered off, or lacking runtime permissions.
     */
    @SuppressLint("MissingPermission")
    fun scanBleOnce(
        context: Context,
        serviceUuids: List<String> = emptyList(),
        timeoutMs: Long = 3_000L
    ): JSONObject {
        val startNs = System.nanoTime()
        val filterValidation = validateBleScanFilters(serviceUuids)
        if (!filterValidation.ok) {
            return buildPeripheralResultJson(
                ok = false,
                iface = "ble_gatt",
                latencyUs = elapsedUs(startNs),
                error = filterValidation.error ?: "Invalid BLE service UUID filter"
            )
        }

        val appContext = context.applicationContext ?: context
        val hasBle = safeCall {
            appContext.packageManager?.hasSystemFeature(PackageManager.FEATURE_BLUETOOTH_LE)
        } == true
        if (!hasBle) {
            return buildPeripheralResultJson(
                ok = false,
                iface = "ble_gatt",
                latencyUs = elapsedUs(startNs),
                error = "Bluetooth LE hardware is absent on this device"
            )
        }

        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) {
            return buildPeripheralResultJson(
                ok = false,
                iface = "ble_gatt",
                latencyUs = elapsedUs(startNs),
                error = "Unbonded BLE scan unavailable on API < 31 under zero-location privacy policy (BLUETOOTH_SCAN neverForLocation requires Android 12+ / API 31+)"
            )
        }

        if (blePermissionStatus(appContext) != "granted") {
            return buildPeripheralResultJson(
                ok = false,
                iface = "ble_gatt",
                latencyUs = elapsedUs(startNs),
                error = "BLUETOOTH_SCAN runtime permission not granted"
            )
        }

        val bluetoothManager = safeCall {
            appContext.getSystemService(Context.BLUETOOTH_SERVICE) as? BluetoothManager
        }
        val adapter: BluetoothAdapter? = try {
            bluetoothManager?.adapter
        } catch (sec: SecurityException) {
            return buildPeripheralResultJson(
                ok = false,
                iface = "ble_gatt",
                latencyUs = elapsedUs(startNs),
                error = "BLUETOOTH_SCAN / BLUETOOTH_CONNECT runtime permission required: ${sec.message}"
            )
        } catch (_: Throwable) {
            null
        }
        val isEnabled = try {
            adapter?.isEnabled == true
        } catch (sec: SecurityException) {
            return buildPeripheralResultJson(
                ok = false,
                iface = "ble_gatt",
                latencyUs = elapsedUs(startNs),
                error = "BLUETOOTH_CONNECT runtime permission required: ${sec.message}"
            )
        }
        if (adapter == null || !isEnabled) {
            return buildPeripheralResultJson(
                ok = false,
                iface = "ble_gatt",
                latencyUs = elapsedUs(startNs),
                error = "Bluetooth adapter is disabled"
            )
        }

        val scanner = try {
            adapter.bluetoothLeScanner
        } catch (sec: SecurityException) {
            return buildPeripheralResultJson(
                ok = false,
                iface = "ble_gatt",
                latencyUs = elapsedUs(startNs),
                error = "BLUETOOTH_SCAN runtime permission required: ${sec.message}"
            )
        }
            ?: return buildPeripheralResultJson(
                ok = false,
                iface = "ble_gatt",
                latencyUs = elapsedUs(startNs),
                error = "BluetoothLeScanner unavailable"
            )

        val boundedTimeout = timeoutMs.coerceIn(MIN_BLE_SCAN_TIMEOUT_MS, MAX_BLE_SCAN_TIMEOUT_MS)
        val discovered = ConcurrentHashMap<String, JSONObject>()
        val scanFailureCode = AtomicReference<Int?>(null)
        val doneLatch = CountDownLatch(1)

        val filters = filterValidation.canonicalUuids.map { canon ->
            ScanFilter.Builder()
                .setServiceUuid(ParcelUuid(UUID.fromString(canon)))
                .build()
        }
        val settings = ScanSettings.Builder()
            .setScanMode(ScanSettings.SCAN_MODE_LOW_LATENCY)
            .build()

        val callback = object : ScanCallback() {
            override fun onScanResult(callbackType: Int, result: ScanResult) {
                val rawAddr = safeCall { result.device?.address } ?: return
                val opaqueId = hashOpaqueDeviceId(rawAddr)
                val advertisedUuids = JSONArray()
                result.scanRecord?.serviceUuids?.forEach { parcelUuid ->
                    advertisedUuids.put(parcelUuid.uuid.toString().uppercase(Locale.US))
                }
                val descriptor = JSONObject()
                    .put("device_id", opaqueId)
                    .put("rssi", result.rssi)
                    .put("is_connectable", result.isConnectable)
                    .put("service_uuids", advertisedUuids)
                    .put("local_name", result.scanRecord?.deviceName ?: "")
                discovered[opaqueId] = descriptor
            }

            override fun onBatchScanResults(results: MutableList<ScanResult>) {
                results.forEach { onScanResult(ScanSettings.CALLBACK_TYPE_ALL_MATCHES, it) }
            }

            override fun onScanFailed(errorCode: Int) {
                scanFailureCode.set(errorCode)
                doneLatch.countDown()
            }
        }

        return try {
            scanner.startScan(filters, settings, callback)
            doneLatch.await(boundedTimeout, TimeUnit.MILLISECONDS)
            val errCode = scanFailureCode.get()
            if (errCode != null) {
                buildPeripheralResultJson(
                    ok = false,
                    iface = "ble_gatt",
                    latencyUs = elapsedUs(startNs),
                    error = "BLE scan failed with OS error code $errCode"
                )
            } else {
                val peripherals = JSONArray()
                discovered.values.forEach { peripherals.put(it) }
                val payload = JSONObject()
                    .put("count", peripherals.length())
                    .put("filtered_services", JSONArray(filterValidation.canonicalUuids))
                    .put("peripherals", peripherals)
                buildPeripheralResultJson(
                    ok = true,
                    iface = "ble_gatt",
                    payload = payload,
                    latencyUs = elapsedUs(startNs)
                )
            }
        } catch (sec: SecurityException) {
            buildPeripheralResultJson(
                ok = false,
                iface = "ble_gatt",
                latencyUs = elapsedUs(startNs),
                error = "BLE scan blocked by OS SecurityException: ${sec.message}"
            )
        } catch (t: Throwable) {
            buildPeripheralResultJson(
                ok = false,
                iface = "ble_gatt",
                latencyUs = elapsedUs(startNs),
                error = "BLE scan failed: ${t.message ?: t.javaClass.simpleName}"
            )
        } finally {
            safeCall { scanner.stopScan(callback) }
        }
    }

    /**
     * Reads strictly local battery %, charging state, battery current/charge/energy counters
     * (filtering kernel sentinel values to null), battery temperature (°C), thermal status,
     * `/proc/meminfo` `MemAvailable` (MB), ActivityManager RAM (MB), and internal storage (MB).
     */
    fun readSystemTelemetry(context: Context): JSONObject {
        val startNs = System.nanoTime()
        val appContext = context.applicationContext ?: context
        return try {
            val batteryIntent = safeCall {
                appContext.registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED))
            }
            val batteryManager = safeCall {
                appContext.getSystemService(Context.BATTERY_SERVICE) as? BatteryManager
            }
            val batteryPct = safeCall {
                batteryManager?.getIntProperty(BatteryManager.BATTERY_PROPERTY_CAPACITY)
            }?.takeIf { it in 0..100 } ?: run {
                val level = batteryIntent?.getIntExtra(BatteryManager.EXTRA_LEVEL, -1) ?: -1
                val scale = batteryIntent?.getIntExtra(BatteryManager.EXTRA_SCALE, -1) ?: -1
                if (level >= 0 && scale > 0) ((level * 100f) / scale).roundToInt().coerceIn(0, 100) else -1
            }

            val status = batteryIntent?.getIntExtra(BatteryManager.EXTRA_STATUS, -1) ?: -1
            val isCharging = status == BatteryManager.BATTERY_STATUS_CHARGING ||
                status == BatteryManager.BATTERY_STATUS_FULL
            val plugged = batteryIntent?.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0) ?: 0
            val chargingSource = mapChargingSource(plugged, isCharging)
            val tempTenthsC = batteryIntent?.getIntExtra(BatteryManager.EXTRA_TEMPERATURE, Int.MIN_VALUE)
                ?: Int.MIN_VALUE
            val batteryTempC = if (tempTenthsC != Int.MIN_VALUE && tempTenthsC > -2730) {
                tempTenthsC / 10.0
            } else {
                null
            }
            val rawVoltageMv = batteryIntent?.getIntExtra(BatteryManager.EXTRA_VOLTAGE, -1) ?: -1
            val voltageMv = rawVoltageMv.takeIf { it > 0 }

            val currentNowUa = filterBatteryCurrentUa(
                safeCall { batteryManager?.getLongProperty(BatteryManager.BATTERY_PROPERTY_CURRENT_NOW) }
                    ?.takeIf { it != Long.MIN_VALUE }
                    ?: safeCall { batteryManager?.getIntProperty(BatteryManager.BATTERY_PROPERTY_CURRENT_NOW)?.toLong() }
            )
            val currentAvgUa = filterBatteryCurrentUa(
                safeCall { batteryManager?.getLongProperty(BatteryManager.BATTERY_PROPERTY_CURRENT_AVERAGE) }
                    ?.takeIf { it != Long.MIN_VALUE }
                    ?: safeCall { batteryManager?.getIntProperty(BatteryManager.BATTERY_PROPERTY_CURRENT_AVERAGE)?.toLong() }
            )
            val chargeCounterUah = filterPositiveBatteryCounter(
                safeCall { batteryManager?.getLongProperty(BatteryManager.BATTERY_PROPERTY_CHARGE_COUNTER) }
                    ?.takeIf { it != Long.MIN_VALUE }
                    ?: safeCall { batteryManager?.getIntProperty(BatteryManager.BATTERY_PROPERTY_CHARGE_COUNTER)?.toLong() }
            )
            val energyCounterNwh = filterPositiveBatteryCounter(
                safeCall { batteryManager?.getLongProperty(BatteryManager.BATTERY_PROPERTY_ENERGY_COUNTER) }
            )

            val powerManager = safeCall {
                appContext.getSystemService(Context.POWER_SERVICE) as? PowerManager
            }
            val thermalStatus = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                mapThermalStatus(safeCall { powerManager?.currentThermalStatus } ?: -1)
            } else {
                "unmeasured"
            }
            val powerSaveMode = safeCall { powerManager?.isPowerSaveMode } == true

            val activityManager = safeCall {
                appContext.getSystemService(Context.ACTIVITY_SERVICE) as? ActivityManager
            }
            val memInfo = ActivityManager.MemoryInfo()
            safeCall { activityManager?.getMemoryInfo(memInfo) }
            val availRamMb = memInfo.availMem / (1024L * 1024L)
            val totalRamMb = memInfo.totalMem / (1024L * 1024L)
            val memAvailableMb = readProcMemAvailableMb()

            val statFs = safeCall { StatFs(Environment.getDataDirectory().path) }
            val availStorageMb = safeCall { statFs?.availableBytes }?.div(1024L * 1024L) ?: 0L
            val totalStorageMb = safeCall { statFs?.totalBytes }?.div(1024L * 1024L) ?: 0L

            val payload = buildSystemTelemetryPayload(
                batteryPercent = batteryPct.takeIf { it >= 0 },
                isCharging = isCharging,
                chargingSource = chargingSource,
                batteryTempC = batteryTempC,
                thermalStatus = thermalStatus,
                powerSaveMode = powerSaveMode,
                currentNowUa = currentNowUa,
                currentAvgUa = currentAvgUa,
                chargeCounterUah = chargeCounterUah,
                energyCounterNwh = energyCounterNwh,
                voltageMv = voltageMv,
                availableRamMb = availRamMb,
                memAvailableMb = memAvailableMb,
                totalRamMb = totalRamMb,
                lowMemory = memInfo.lowMemory,
                availableStorageMb = availStorageMb,
                totalStorageMb = totalStorageMb
            )

            buildPeripheralResultJson(
                ok = true,
                iface = "system_telemetry",
                payload = payload,
                latencyUs = elapsedUs(startNs)
            )
        } catch (t: Throwable) {
            buildPeripheralResultJson(
                ok = false,
                iface = "system_telemetry",
                latencyUs = elapsedUs(startNs),
                error = "Telemetry probe failed: ${t.message ?: t.javaClass.simpleName}"
            )
        }
    }

    /** Filters unsupported Android `BatteryManager` current sentinels (`Int.MIN_VALUE`, `Long.MIN_VALUE`) to `null`. */
    fun filterBatteryCurrentUa(raw: Long?): Long? {
        if (raw == null || raw == Long.MIN_VALUE || raw == Int.MIN_VALUE.toLong()) {
            return null
        }
        return raw
    }

    /** Filters unsupported/invalid Android `BatteryManager` cumulative counters (`<= 0`, `Int.MIN_VALUE`, `Long.MIN_VALUE`) to `null`. */
    fun filterPositiveBatteryCounter(raw: Long?): Long? {
        if (raw == null || raw <= 0L || raw == Long.MIN_VALUE || raw == Int.MIN_VALUE.toLong()) {
            return null
        }
        return raw
    }

    /** Maps `BatteryManager.EXTRA_PLUGGED` bitmask to a canonical charging source label. */
    fun mapChargingSource(pluggedMask: Int, isCharging: Boolean): String = when {
        (pluggedMask and BatteryManager.BATTERY_PLUGGED_USB) != 0 -> "usb"
        (pluggedMask and BatteryManager.BATTERY_PLUGGED_AC) != 0 -> "ac"
        (pluggedMask and BatteryManager.BATTERY_PLUGGED_WIRELESS) != 0 -> "wireless"
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE &&
            (pluggedMask and BatteryManager.BATTERY_PLUGGED_DOCK) != 0 -> "dock"
        pluggedMask > 0 -> "external"
        isCharging -> "external"
        else -> "battery"
    }

    /** Parses a `MemAvailable:` line from `/proc/meminfo` into MiB. */
    fun parseProcMemAvailableMbLine(line: String): Long? {
        if (!line.startsWith("MemAvailable:")) return null
        val kb = line.removePrefix("MemAvailable:")
            .trim()
            .split(Regex("\\s+"))
            .firstOrNull()
            ?.toLongOrNull()
            ?: return null
        return (kb / 1024L).coerceAtLeast(0L)
    }

    private fun readProcMemAvailableMb(): Long? = safeCall {
        java.io.File("/proc/meminfo").useLines { lines ->
            lines.firstNotNullOfOrNull { parseProcMemAvailableMbLine(it) }
        }
    }

    /** Builds a sanitized `system_telemetry` JSON payload (pure Kotlin, JVM unit-testable). */
    fun buildSystemTelemetryPayload(
        batteryPercent: Int?,
        isCharging: Boolean,
        chargingSource: String,
        batteryTempC: Double?,
        thermalStatus: String,
        powerSaveMode: Boolean,
        currentNowUa: Long?,
        currentAvgUa: Long?,
        chargeCounterUah: Long?,
        energyCounterNwh: Long?,
        voltageMv: Int?,
        availableRamMb: Long,
        memAvailableMb: Long?,
        totalRamMb: Long,
        lowMemory: Boolean,
        availableStorageMb: Long,
        totalStorageMb: Long
    ): JSONObject {
        val cleanCurrentNow = filterBatteryCurrentUa(currentNowUa)
        val cleanCurrentAvg = filterBatteryCurrentUa(currentAvgUa)
        val cleanCharge = filterPositiveBatteryCounter(chargeCounterUah)
        val cleanEnergy = filterPositiveBatteryCounter(energyCounterNwh)
        val effectiveAvailMb = memAvailableMb ?: availableRamMb
        val normalizedThermal = normalizeAndroidThermalToRustState(thermalStatus)
        val thermalMeasured = normalizedThermal != "unmeasured"
        val ramAvailableMeasured = (memAvailableMb != null && memAvailableMb > 0L) || availableRamMb > 0L

        val payload = JSONObject()
            .put("battery_percent", batteryPercent ?: -1)
            .put("is_charging", isCharging)
            .put("charging_source", chargingSource)
            .put("thermal_status", thermalStatus)
            .put("thermal_measured", thermalMeasured)
            .put("power_save_mode", powerSaveMode)
            .put("available_ram_mb", effectiveAvailMb.coerceAtLeast(0L))
            .put("ram_available_measured", ramAvailableMeasured)
            .put("activity_manager_available_ram_mb", availableRamMb.coerceAtLeast(0L))
            .put("total_ram_mb", totalRamMb.coerceAtLeast(0L))
            .put("low_memory", lowMemory)
            .put("available_storage_mb", availableStorageMb.coerceAtLeast(0L))
            .put("total_storage_mb", totalStorageMb.coerceAtLeast(0L))
            .put("cloud_egress_bytes", 0L)
        if (memAvailableMb != null) {
            payload.put("mem_available_mb", memAvailableMb.coerceAtLeast(0L))
        }
        if (batteryTempC != null && batteryTempC.isFinite()) {
            payload.put("battery_temp_c", batteryTempC)
        }
        if (cleanCurrentNow != null) {
            payload.put("current_now_ua", cleanCurrentNow)
        }
        if (cleanCurrentAvg != null) {
            payload.put("current_avg_ua", cleanCurrentAvg)
        }
        if (cleanCharge != null) {
            payload.put("charge_counter_uah", cleanCharge)
        }
        if (cleanEnergy != null) {
            payload.put("energy_counter_nwh", cleanEnergy)
        }
        if (voltageMv != null && voltageMv > 0) {
            payload.put("voltage_mv", voltageMv)
        }
        if (isCharging) {
            payload.put(
                "energy_measurement_note",
                "External charger connected (is_charging=true, source=$chargingSource); current_now_ua and charge/energy counters reflect net charger+load rather than isolated battery discharge."
            )
        }
        return payload
    }

    /**
     * Probes physical/logical screen dimensions, DPI, `ViewportClass`, safe-area insets,
     * and refresh rate using `WindowManager.currentWindowMetrics` (API 31+) with `DisplayMetrics`
     * fallback.
     */
    fun probeDisplayMetrics(context: Context): DisplayCapabilityMetrics {
        val appContext = context.applicationContext ?: context
        val dm = safeCall { appContext.resources.displayMetrics }
        val densityDpi = (dm?.densityDpi ?: 160).coerceAtLeast(1)
        val wm = safeCall { appContext.getSystemService(WindowManager::class.java) }
        val widthPx: Int
        val heightPx: Int
        val safeTopDp: Float
        val safeBottomDp: Float
        val densityScale = densityDpi.toFloat() / 160f
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val windowMetrics = safeCall { wm?.currentWindowMetrics }
            val bounds = safeCall { windowMetrics?.bounds }
            widthPx = (bounds?.width()?.takeIf { it > 0 } ?: dm?.widthPixels ?: 0).coerceAtLeast(0)
            heightPx = (bounds?.height()?.takeIf { it > 0 } ?: dm?.heightPixels ?: 0).coerceAtLeast(0)
            val insets = safeCall {
                windowMetrics?.windowInsets?.getInsetsIgnoringVisibility(
                    WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout()
                )
            }
            safeTopDp = if (insets != null && densityScale > 0f) insets.top / densityScale else 0f
            safeBottomDp = if (insets != null && densityScale > 0f) insets.bottom / densityScale else 0f
        } else {
            widthPx = (dm?.widthPixels ?: 0).coerceAtLeast(0)
            heightPx = (dm?.heightPixels ?: 0).coerceAtLeast(0)
            safeTopDp = 0f
            safeBottomDp = 0f
        }
        val (widthDp, viewportClass) = computeViewportClassFromPx(widthPx, densityDpi)
        val heightDp = if (densityDpi > 0) heightPx * 160f / densityDpi.toFloat() else 0f
        val displayManager = safeCall { appContext.getSystemService(DisplayManager::class.java) }
        val defaultDisplay = safeCall { displayManager?.getDisplay(Display.DEFAULT_DISPLAY) }
        val refreshRateHz = (safeCall { defaultDisplay?.refreshRate } ?: 60f)
            .let { if (it.isFinite() && it > 0f) it else 60f }

        return DisplayCapabilityMetrics(
            screenWidthPx = widthPx,
            screenHeightPx = heightPx,
            densityDpi = densityDpi,
            widthDp = widthDp,
            heightDp = heightDp,
            viewportClass = viewportClass,
            safeAreaTopDp = safeTopDp,
            safeAreaBottomDp = safeBottomDp,
            refreshRateHz = refreshRateHz
        )
    }

    /**
     * Probes live Solana Mobile / Solana Seeker capabilities (Seed Vault, TEEPIN, dApp Store,
     * and Mobile Wallet Adapter) via `PackageManager` without assuming Solana Saga specs.
     */
    @Suppress("DEPRECATION")
    fun probeSolanaMobileCapabilities(context: Context): List<SolanaMobileCapabilityEntry> {
        val appContext = context.applicationContext ?: context
        val pm = safeCall { appContext.packageManager }
        val isSeekerHardware = (Build.MANUFACTURER ?: "").contains("Solana", ignoreCase = true) ||
            (Build.MODEL ?: "").contains("Seeker", ignoreCase = true)
        val deviceFamily = if (isSeekerHardware) "Solana Seeker" else "Solana Mobile"

        fun findInstalledPackage(candidates: List<String>): String? {
            if (pm == null) return null
            for (pkg in candidates) {
                val found = safeCall { pm.getPackageInfo(pkg, 0) }
                if (found != null) return pkg
            }
            return null
        }

        fun hasAnyFeature(features: List<String>): String? {
            if (pm == null) return null
            return features.firstOrNull { feat -> safeCall { pm.hasSystemFeature(feat) } == true }
        }

        val seedVaultIntentPkg = safeCall {
            val intent = Intent("com.solanamobile.seedvault.wallet.v1.ACTION_AUTHORIZE_SEED_ACCESS")
            pm?.queryIntentActivities(intent, 0)?.mapNotNull { it.activityInfo?.packageName }?.firstOrNull()
        }
        val seedVaultPkg = findInstalledPackage(
            listOf(
                "com.solanamobile.seedvaultimpl",
                "com.solanamobile.seedvault",
                "com.solanamobile.seedvault.wallet"
            )
        ) ?: seedVaultIntentPkg
        val seedVaultFeature = hasAnyFeature(
            listOf(
                "com.solanamobile.seedvault",
                "android.hardware.solana.seedvault"
            )
        )
        val seedVaultPresent = seedVaultPkg != null || seedVaultFeature != null

        val hasStrongBox = probeVerifiedStrongBoxKeystore(appContext)
        val hasAppAttestKey = hasAnyFeature(listOf("android.hardware.keystore.app_attest_key")) != null
        val teepinPkg = findInstalledPackage(
            listOf(
                "com.solanamobile.teepin",
                "com.solanamobile.teepin.service",
                "com.solanamobile.attestation"
            )
        )
        val teepinFeature = hasAnyFeature(
            listOf(
                "com.solanamobile.teepin",
                "android.hardware.solana.teepin"
            )
        )
        val teepinHardwareRoot = if (isSeekerHardware && hasStrongBox && hasAppAttestKey) {
            findInstalledPackage(listOf("com.google.android.rkpdapp"))
                ?: "android.hardware.strongbox_keystore+app_attest_key"
        } else {
            null
        }
        val teepinObserved = teepinPkg ?: teepinFeature ?: teepinHardwareRoot
        val teepinPresent = teepinObserved != null

        val dappStorePkg = findInstalledPackage(
            listOf(
                "com.solanamobile.dappstore",
                "com.solanamobile.dappstore.updater",
                "com.solanamobile.dappstore.app",
                "com.solanamobile.apps"
            )
        )
        val rewardsPkg = findInstalledPackage(listOf("com.solanamobile.rewards"))

        val mwaIntentMatches = safeCall {
            val intent = Intent(Intent.ACTION_VIEW, Uri.parse("solana-wallet://v1"))
            pm?.queryIntentActivities(intent, 0)?.mapNotNull { it.activityInfo?.packageName }.orEmpty()
        }.orEmpty()
        val mwaPkg = mwaIntentMatches.firstOrNull { it == "com.solanamobile.wallet" }
            ?: findInstalledPackage(
                listOf(
                    "com.solanamobile.wallet",
                    "com.solana.mobilewalletadapter.fakewallet"
                )
            )
            ?: mwaIntentMatches.firstOrNull()

        return listOf(
            SolanaMobileCapabilityEntry(
                serviceId = "solana_seed_vault",
                displayName = "Solana Seeker Seed Vault",
                status = if (seedVaultPresent) "available" else "hardware_absent",
                observedPackage = seedVaultPkg ?: seedVaultFeature,
                deviceFamily = deviceFamily,
                platformRestriction = "Hardware-isolated seed signing (ISeedVaultService); requires Seed Vault user permission.",
                mappedTools = if (seedVaultPresent) {
                    listOf(
                        MappedToolDescriptor(
                            toolName = "solana_seed_vault_sign",
                            category = "security",
                            requiresForeground = true,
                            permissionKey = "com.solanamobile.seedvault.ACCESS_SEED_VAULT",
                            appBuilderHint = "Request Seed Vault authorization for local signing without exposing private keys."
                        )
                    )
                } else {
                    emptyList()
                }
            ),
            SolanaMobileCapabilityEntry(
                serviceId = "solana_teepin",
                displayName = "Solana Seeker TEEPIN Attestation",
                status = if (teepinPresent) "available" else "hardware_absent",
                observedPackage = teepinObserved,
                deviceFamily = deviceFamily,
                platformRestriction = "TEEPIN hardware-rooted StrongBox/KeyMint attestation is Solana Seeker specific and absent on generic Android/iOS devices.",
                mappedTools = if (teepinPresent) {
                    listOf(
                        MappedToolDescriptor(
                            toolName = "solana_teepin_attest",
                            category = "security",
                            requiresForeground = true,
                            permissionKey = "android.hardware.keystore.app_attest_key",
                            appBuilderHint = "Verify hardware-rooted TEEPIN StrongBox/KeyMint attestation locally."
                        )
                    )
                } else {
                    emptyList()
                }
            ),
            SolanaMobileCapabilityEntry(
                serviceId = "solana_dapp_store",
                displayName = "Solana Mobile dApp Store",
                status = if (dappStorePkg != null) "available" else "hardware_absent",
                observedPackage = dappStorePkg ?: rewardsPkg,
                deviceFamily = deviceFamily,
                platformRestriction = "Installed on Solana Seeker builds (alongside updater/rewards); absent on stock AOSP/iOS.",
                mappedTools = emptyList()
            ),
            SolanaMobileCapabilityEntry(
                serviceId = "solana_mobile_wallet_adapter",
                displayName = "Mobile Wallet Adapter (MWA)",
                status = if (mwaPkg != null) "available" else "hardware_absent",
                observedPackage = mwaPkg,
                deviceFamily = deviceFamily,
                platformRestriction = "Requires a local MWA-compatible wallet handler responding to solana-wallet://v1.",
                mappedTools = if (mwaPkg != null) {
                    listOf(
                        MappedToolDescriptor(
                            toolName = "solana_mwa_connect",
                            category = "wallet",
                            requiresForeground = true,
                            permissionKey = "none",
                            appBuilderHint = "Connect to local Mobile Wallet Adapter session."
                        )
                    )
                } else {
                    emptyList()
                }
            )
        )
    }

    /**
     * Probes the complete cross-device `DeviceServiceMap` JSON payload matching Rust
     * `crates/selfware-mobile/src/peripherals.rs::DeviceServiceMap`.
     */
    fun probeDeviceServiceMap(context: Context): JSONObject {
        val appContext = context.applicationContext ?: context
        val inventory = probeInventory(appContext)
        val display = probeDisplayMetrics(appContext)
        val solanaMobile = probeSolanaMobileCapabilities(appContext)

        val activityManager = safeCall {
            appContext.getSystemService(Context.ACTIVITY_SERVICE) as? ActivityManager
        }
        val memInfo = ActivityManager.MemoryInfo()
        safeCall { activityManager?.getMemoryInfo(memInfo) }
        val totalRamMb = (memInfo.totalMem / (1024L * 1024L)).coerceAtLeast(0L)

        val platform = detectAndroidPlatform(
            fingerprint = Build.FINGERPRINT ?: "",
            hardware = Build.HARDWARE ?: "",
            product = Build.PRODUCT ?: "",
            model = Build.MODEL ?: ""
        )
        val socOrPlatform = listOfNotNull(
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                safeCall { Build.SOC_MODEL }?.takeIf { it.isNotBlank() && it != "unknown" }
            } else {
                null
            },
            (Build.HARDWARE ?: "").takeIf { it.isNotBlank() }
        ).firstOrNull()

        val deviceModel = Build.MODEL ?: "unknown"
        val manufacturer = Build.MANUFACTURER ?: "unknown"
        val deviceId = "${platform}_${deviceModel.lowercase(Locale.US).replace(Regex("[^a-z0-9]+"), "_")}"

        val ifacesJson = inventory.optJSONArray("interfaces") ?: JSONArray()
        val parsedInterfaces = buildList {
            for (i in 0 until ifacesJson.length()) {
                val obj = ifacesJson.optJSONObject(i) ?: continue
                add(
                    InterfaceProbeStatus(
                        interfaceName = obj.optString("interface"),
                        availability = obj.optString("availability", "unmeasured").ifBlank { "unmeasured" },
                        permission = obj.optString("permission", "not_applicable"),
                        detail = obj.optString("detail").takeIf { it.isNotBlank() }
                    )
                )
            }
        }

        val osType = if (platform == "android_emulator") "Android Emulator" else "Android"
        val apiLevel = Build.VERSION.SDK_INT
        val computeBackend = resolveMeasuredComputeBackend()

        return buildDeviceServiceMapJson(
            deviceId = deviceId,
            platform = platform,
            osVersion = inventory.optString("os_version", "Android ${Build.VERSION.RELEASE ?: "unknown"} (API ${Build.VERSION.SDK_INT})"),
            totalRamMb = totalRamMb,
            deviceModel = deviceModel,
            manufacturer = manufacturer,
            socOrPlatform = socOrPlatform,
            display = display,
            interfaces = parsedInterfaces,
            observedSource = "live_android_instrumented",
            solanaMobileSpecific = solanaMobile,
            osType = osType,
            apiLevel = apiLevel,
            computeBackend = computeBackend
        )
    }

    /**
     * Performs a real cached ephemeral EC P-256 key generation + `KeyInfo` verification probe in
     * `"AndroidKeyStore"` with `setIsStrongBoxBacked(true)` (`AGENTS.md` Rules 3 & 4).
     *
     * Never trusts `PackageManager.FEATURE_STRONGBOX_KEYSTORE` alone: returns `true` ONLY when
     * `KeyInfo.securityLevel == KeyProperties.SECURITY_LEVEL_STRONGBOX` (API 31+) or
     * `KeyInfo.isInsideSecureHardware` (API 28-30), and deletes the ephemeral probe key in `finally`.
     */
    fun probeVerifiedStrongBoxKeystore(context: Context): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.P) return false
        cachedVerifiedStrongBox?.let { return it }
        val appContext = context.applicationContext ?: context
        val pm = safeCall { appContext.packageManager }
        if (safeCall { pm?.hasSystemFeature(PackageManager.FEATURE_STRONGBOX_KEYSTORE) } != true) {
            cachedVerifiedStrongBox = false
            return false
        }
        synchronized(keystoreProbeLock) {
            cachedVerifiedStrongBox?.let { return it }
            val probeAlias = "design.selfware.substrate.probe.sb.${UUID.randomUUID().toString().replace("-", "").take(12)}"
            var keyStore: KeyStore? = null
            val verified = try {
                keyStore = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
                val kpg = KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, "AndroidKeyStore")
                val spec = KeyGenParameterSpec.Builder(probeAlias, KeyProperties.PURPOSE_SIGN)
                    .setAlgorithmParameterSpec(ECGenParameterSpec("secp256r1"))
                    .setDigests(KeyProperties.DIGEST_SHA256)
                    .setIsStrongBoxBacked(true)
                    .build()
                kpg.initialize(spec)
                val pair = kpg.generateKeyPair()
                val kf = KeyFactory.getInstance(pair.private.algorithm, "AndroidKeyStore")
                val keyInfo = kf.getKeySpec(pair.private, KeyInfo::class.java)
                val secLevel = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) keyInfo.securityLevel else null
                @Suppress("DEPRECATION")
                val insideSecure = keyInfo.isInsideSecureHardware
                evaluateStrongBoxKeyInfo(
                    sdkInt = Build.VERSION.SDK_INT,
                    securityLevel = secLevel,
                    isInsideSecureHardware = insideSecure
                )
            } catch (_: StrongBoxUnavailableException) {
                false
            } catch (_: Throwable) {
                false
            } finally {
                safeCall { keyStore?.deleteEntry(probeAlias) }
            }
            cachedVerifiedStrongBox = verified
            return verified
        }
    }

    /**
     * Performs a real cached ephemeral EC P-256 key generation + `KeyInfo` verification probe in
     * `"AndroidKeyStore"` to verify hardware-backed TEE / StrongBox Keystore vs software fallback.
     */
    fun probeVerifiedHardwareKeystore(context: Context): Boolean {
        cachedVerifiedHardwareKeystore?.let { return it }
        synchronized(keystoreProbeLock) {
            cachedVerifiedHardwareKeystore?.let { return it }
            val probeAlias = "design.selfware.substrate.probe.tee.${UUID.randomUUID().toString().replace("-", "").take(12)}"
            var keyStore: KeyStore? = null
            val verified = try {
                keyStore = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
                val kpg = KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, "AndroidKeyStore")
                val spec = KeyGenParameterSpec.Builder(probeAlias, KeyProperties.PURPOSE_SIGN)
                    .setAlgorithmParameterSpec(ECGenParameterSpec("secp256r1"))
                    .setDigests(KeyProperties.DIGEST_SHA256)
                    .build()
                kpg.initialize(spec)
                val pair = kpg.generateKeyPair()
                val kf = KeyFactory.getInstance(pair.private.algorithm, "AndroidKeyStore")
                val keyInfo = kf.getKeySpec(pair.private, KeyInfo::class.java)
                val secLevel = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) keyInfo.securityLevel else null
                @Suppress("DEPRECATION")
                val insideSecure = keyInfo.isInsideSecureHardware
                evaluateHardwareKeystoreKeyInfo(
                    sdkInt = Build.VERSION.SDK_INT,
                    securityLevel = secLevel,
                    isInsideSecureHardware = insideSecure
                )
            } catch (_: Throwable) {
                false
            } finally {
                safeCall { keyStore?.deleteEntry(probeAlias) }
            }
            cachedVerifiedHardwareKeystore = verified
            return verified
        }
    }

    /** Pure-Kotlin `KeyInfo` evaluator for StrongBox verification (JVM unit-testable). */
    fun evaluateStrongBoxKeyInfo(
        sdkInt: Int,
        securityLevel: Int?,
        isInsideSecureHardware: Boolean
    ): Boolean = if (sdkInt >= Build.VERSION_CODES.S) {
        securityLevel == KeyProperties.SECURITY_LEVEL_STRONGBOX
    } else {
        sdkInt >= Build.VERSION_CODES.P && isInsideSecureHardware
    }

    /** Pure-Kotlin `KeyInfo` evaluator for TEE / StrongBox hardware keystore verification (JVM unit-testable). */
    fun evaluateHardwareKeystoreKeyInfo(
        sdkInt: Int,
        securityLevel: Int?,
        isInsideSecureHardware: Boolean
    ): Boolean = if (sdkInt >= Build.VERSION_CODES.S) {
        securityLevel == KeyProperties.SECURITY_LEVEL_TRUSTED_ENVIRONMENT ||
            securityLevel == KeyProperties.SECURITY_LEVEL_STRONGBOX
    } else {
        isInsideSecureHardware
    }

    /**
     * Evaluates `BiometricManager.canAuthenticate(BIOMETRIC_STRONG)` + verified StrongBox/TEE
     * Keystore state into `(hasBiometricHardware, biometricEnrolled, InterfaceProbeStatus)` (`AGENTS.md` Rules 3 & 4).
     */
    fun evaluateBiometricHsmStatus(
        hasStrongBox: Boolean,
        hasHardwareKeystore: Boolean,
        biometricAuthCode: Int
    ): Triple<Boolean, Boolean, InterfaceProbeStatus> {
        val biometricEnrolled = (biometricAuthCode == BiometricManager.BIOMETRIC_SUCCESS)
        val hasBiometricHardware =
            biometricAuthCode == BiometricManager.BIOMETRIC_SUCCESS ||
                biometricAuthCode == BiometricManager.BIOMETRIC_ERROR_NONE_ENROLLED ||
                biometricAuthCode == BiometricManager.BIOMETRIC_ERROR_HW_UNAVAILABLE ||
                biometricAuthCode == BiometricManager.BIOMETRIC_ERROR_SECURITY_UPDATE_REQUIRED
        val availability = if (hasStrongBox || hasHardwareKeystore || biometricEnrolled) {
            "available"
        } else {
            "hardware_absent"
        }
        val status = InterfaceProbeStatus(
            interfaceName = "biometric_hsm",
            availability = availability,
            permission = "not_applicable",
            detail = "strongbox=$hasStrongBox,tee=$hasHardwareKeystore,biometric_hw=$hasBiometricHardware,biometric_enrolled=$biometricEnrolled"
        )
        return Triple(hasBiometricHardware, biometricEnrolled, status)
    }

    /**
     * Extracts the verified compute backend from a `selfware-device-probe-v2` JSON payload, or `null`
     * when unverified/malformed (JVM unit-testable).
     */
    fun extractVerifiedComputeBackendFromProbeJson(rawJson: String?): String? {
        if (rawJson.isNullOrBlank()) return null
        val obj = safeCall { JSONObject(rawJson) } ?: return null
        if (obj.has("ok") && !obj.optBoolean("ok", false)) return null
        val recommended = obj.optJSONObject("backend_verification")
            ?.optString("recommended_backend", "")
            ?.trim()
            ?.takeIf { it.isNotEmpty() && !it.equals("null", ignoreCase = true) }
        if (recommended != null) return recommended
        val gpuEntry = obj.optJSONObject("substrate_api_matrix")?.optJSONObject("gpu_compute_backend")
            ?: obj.optJSONObject("gpu_compute_backend")
        if (gpuEntry != null && gpuEntry.optBoolean("verified_live", false)) {
            val impl = gpuEntry.optString("implementation", "")
                .trim()
                .takeIf { it.isNotEmpty() && !it.equals("null", ignoreCase = true) }
            if (impl != null) return impl
        }
        return null
    }

    /**
     * Resolves the live-verified compute backend via `SelfwareCoreJni` `device_probe` when loaded
     * (cached in-process), or returns `"unmeasured"` when `SelfwareCoreJni` is not loaded — NEVER
     * guessing `"vulkan-gpu"` from `PackageManager` feature flags (`AGENTS.md` Rules 3 & 4).
     */
    fun resolveMeasuredComputeBackend(): String {
        if (!SelfwareCoreJni.isLoaded) return "unmeasured"
        cachedMeasuredComputeBackend?.let { return it }
        val probed = safeCall {
            val raw = SelfwareCoreJni.nativeRunVerifiedDeviceProbeJson(0L, null)
            extractVerifiedComputeBackendFromProbeJson(raw)
        }
        if (!probed.isNullOrBlank()) {
            cachedMeasuredComputeBackend = probed
            return probed
        }
        return "unmeasured"
    }

    /**
     * Returns `true` ONLY when `PackageManager` declares `FEATURE_VULKAN_HARDWARE_LEVEL` or
     * `FEATURE_VULKAN_HARDWARE_VERSION`. Note: OS feature flags do NOT verify live Vulkan compute
     * kernel parity — always use [resolveMeasuredComputeBackend] for `compute_backend` reporting.
     */
    fun hasDeclaredVulkanFeatureFlag(context: Context): Boolean {
        val appContext = context.applicationContext ?: context
        val pm = safeCall { appContext.packageManager } ?: return false
        return Build.VERSION.SDK_INT >= Build.VERSION_CODES.N &&
            (safeCall { pm.hasSystemFeature(PackageManager.FEATURE_VULKAN_HARDWARE_LEVEL) } == true ||
                safeCall { pm.hasSystemFeature(PackageManager.FEATURE_VULKAN_HARDWARE_VERSION) } == true)
    }

    @Deprecated(
        message = "PackageManager Vulkan feature flags do not verify compute parity; use resolveMeasuredComputeBackend() or hasDeclaredVulkanFeatureFlag(context).",
        replaceWith = ReplaceWith("hasDeclaredVulkanFeatureFlag(context)")
    )
    fun hasVulkanCompute(context: Context): Boolean = hasDeclaredVulkanFeatureFlag(context)

    /** Probes live free storage in MiB for `modelsDir` via `StatFs`, walking up to an existing ancestor or `/data`. */
    fun probeModelsDirFreeStorageMb(modelsDir: File): Long {
        val existingPath = generateSequence(modelsDir) { it.parentFile }
            .firstOrNull { it.exists() }
            ?: Environment.getDataDirectory()
        val statFs = safeCall { StatFs(existingPath.path) }
        val bytes = safeCall { statFs?.availableBytes } ?: 0L
        return (bytes / (1024L * 1024L)).coerceAtLeast(0L)
    }

    /**
     * Normalizes Android `PowerManager` thermal labels onto Rust's thermal vocabulary
     * (`nominal|fair|serious|critical|unmeasured`) — never rewriting `"unmeasured"` or unknown
     * values to `"nominal"` (`AGENTS.md` Rules 3 & 4).
     */
    fun normalizeAndroidThermalToRustState(thermalStatus: String): String =
        when (thermalStatus.trim().lowercase(Locale.US)) {
            "none", "normal", "nominal" -> "nominal"
            "light", "fair" -> "fair"
            "moderate", "severe", "serious" -> "serious"
            "critical", "emergency", "shutdown" -> "critical"
            else -> "unmeasured"
        }

    /** Builds a pure-Kotlin `CompatibilityProbeOverride` JSON payload (JVM unit-testable). */
    fun buildCompatibilityProbeJson(
        platform: String,
        deviceModel: String,
        totalRamMb: Long,
        availableRamMb: Long,
        freeStorageMb: Long,
        thermalStatus: String,
        soc: String?,
        accelerators: List<String> = emptyList(),
        isSimulator: Boolean = false,
        thermalMeasured: Boolean = false,
        ramAvailableMeasured: Boolean = false
    ): JSONObject {
        val normalizedThermal = normalizeAndroidThermalToRustState(thermalStatus)
        val effectiveThermalMeasured = thermalMeasured && normalizedThermal != "unmeasured"
        val effectiveRamMeasured = ramAvailableMeasured && availableRamMb > 0L && !isSimulator
        val root = JSONObject()
            .put("platform", platform)
            .put("device_model", deviceModel)
            .put("total_ram_mb", totalRamMb.coerceAtLeast(0L))
            .put("available_ram_mb", availableRamMb.coerceAtLeast(0L))
            .put("ram_available_measured", effectiveRamMeasured)
            .put("free_storage_mb", freeStorageMb.coerceAtLeast(0L))
            .put("thermal_state", normalizedThermal)
            .put("thermal_measured", effectiveThermalMeasured)
            .put("is_simulator", isSimulator)
        if (!soc.isNullOrBlank()) {
            root.put("soc", soc)
        }
        if (accelerators.isNotEmpty()) {
            val arr = JSONArray()
            accelerators.forEach { arr.put(it) }
            root.put("accelerators", arr)
        }
        return root
    }

    /**
     * Probes live Android RAM (`MemAvailable` / `ActivityManager`), `StatFs(modelsDir)` storage,
     * `PowerManager` thermal status, SoC, and Vulkan/NEON accelerators into a `CompatibilityProbeOverride` JSON.
     */
    fun buildCompatibilityProbeOverrideJson(context: Context, modelsDir: File): JSONObject {
        val appContext = context.applicationContext ?: context
        val telemetry = readSystemTelemetry(appContext)
        val payload = telemetry.optJSONObject("payload") ?: JSONObject()
        val platform = detectAndroidPlatform(
            fingerprint = Build.FINGERPRINT ?: "",
            hardware = Build.HARDWARE ?: "",
            product = Build.PRODUCT ?: "",
            model = Build.MODEL ?: ""
        )
        val soc = listOfNotNull(
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                safeCall { Build.SOC_MODEL }?.takeIf { it.isNotBlank() && it != "unknown" }
            } else {
                null
            },
            (Build.HARDWARE ?: "").takeIf { it.isNotBlank() }
        ).firstOrNull()
        val accelerators = buildList {
            if (Build.SUPPORTED_ABIS.any { it.contains("arm64", ignoreCase = true) }) {
                add("aarch64-neon-dotprod")
            }
            if (resolveMeasuredComputeBackend().contains("vulkan", ignoreCase = true)) {
                add("vulkan_compute")
            }
        }
        val totalRamMb = payload.optLong("total_ram_mb", 0L)
        val availRamMb = if (payload.has("mem_available_mb")) {
            payload.optLong("mem_available_mb", payload.optLong("available_ram_mb", 0L))
        } else {
            payload.optLong("available_ram_mb", 0L)
        }
        val freeStorageMb = probeModelsDirFreeStorageMb(modelsDir)
        val thermalStatus = payload.optString("thermal_status", "unmeasured")
        val normalizedThermal = normalizeAndroidThermalToRustState(thermalStatus)
        val thermalMeasured = payload.optBoolean("thermal_measured", false) && normalizedThermal != "unmeasured"
        val ramAvailableMeasured = payload.optBoolean("ram_available_measured", false) && availRamMb > 0L

        return buildCompatibilityProbeJson(
            platform = platform,
            deviceModel = Build.MODEL ?: "unknown",
            totalRamMb = totalRamMb,
            availableRamMb = availRamMb,
            freeStorageMb = freeStorageMb,
            thermalStatus = thermalStatus,
            soc = soc,
            accelerators = accelerators,
            isSimulator = false,
            thermalMeasured = thermalMeasured,
            ramAvailableMeasured = ramAvailableMeasured
        ).put("bind_local_posture", true)
    }

    /**
     * Dispatches a serialized Rust `PeripheralCommand` JSON envelope onto the corresponding
     * Android HAL handler. Interactive Activity-bound commands (e.g., `biometric_challenge`,
     * `nfc_read_tag`) return an honest structured status directing the host Activity sheet.
     */
    fun dispatchCommandJson(context: Context, commandJson: String): JSONObject {
        val startNs = System.nanoTime()
        val parsed = try {
            JSONObject(commandJson)
        } catch (t: Throwable) {
            return buildPeripheralResultJson(
                ok = false,
                iface = "system_telemetry",
                latencyUs = elapsedUs(startNs),
                error = "Invalid PeripheralCommand JSON: ${t.message}"
            )
        }
        return when (val cmd = parsed.optString("cmd", "")) {
            "probe_inventory" -> buildPeripheralResultJson(
                ok = true,
                iface = "system_telemetry",
                payload = probeInventory(context),
                latencyUs = elapsedUs(startNs)
            )
            "trigger_haptic" -> triggerHaptic(
                context = context,
                pattern = parsed.optString("pattern", "click"),
                intensity = parsed.optDouble("intensity", 0.8).toFloat(),
                durationMs = parsed.optLong("duration_ms", 40L)
            )
            "read_imu" -> readImuSnapshot(
                context = context,
                timeoutMs = parsed.optLong("timeout_ms", 500L),
                includeBarometer = parsed.optBoolean("include_barometer", true),
                includeMagnetometer = parsed.optBoolean("include_magnetometer", true)
            )
            "camera_torch" -> toggleTorch(
                context = context,
                enabled = parsed.optBoolean("enabled", false)
            )
            "usb_enumerate" -> enumerateUsbDevices(context)
            "ble_scan" -> {
                val uuidsArray = parsed.optJSONArray("service_uuids")
                val uuids = buildList {
                    if (uuidsArray != null) {
                        for (i in 0 until uuidsArray.length()) {
                            add(uuidsArray.optString(i, ""))
                        }
                    }
                }
                scanBleOnce(
                    context = context,
                    serviceUuids = uuids,
                    timeoutMs = parsed.optLong("timeout_ms", 3_000L)
                )
            }
            "read_system_telemetry" -> readSystemTelemetry(context)
            "read_gnss", "gnss_local_fix" -> readLocalGnssFix(
                context = context,
                maxAgeNanos = parsed.optLong("max_age_nanos", MAX_SENSOR_FRESHNESS_NANOS)
                    .coerceIn(1_000_000L, MAX_SENSOR_FRESHNESS_NANOS)
            )
            "verify_camera_frame" -> {
                val tsNanos = if (parsed.has("timestamp_nanos")) parsed.optLong("timestamp_nanos", -1L) else -1L
                val nowNs = if (parsed.has("now_elapsed_realtime_nanos")) {
                    parsed.optLong("now_elapsed_realtime_nanos", safeElapsedRealtimeNanos())
                } else {
                    safeElapsedRealtimeNanos()
                }
                val verdict = validateCameraFrameFreshness(
                    imageProxyOrImage = tsNanos,
                    nowElapsedRealtimeNanos = nowNs,
                    maxAgeNanos = MAX_SENSOR_FRESHNESS_NANOS
                )
                if (verdict.fresh) {
                    buildPeripheralResultJson(
                        ok = true,
                        iface = "camera_optical",
                        payload = JSONObject()
                            .put("timestamp_nanos", verdict.sampleTimestampNanos)
                            .put("age_nanos", verdict.ageNanos)
                            .put("max_freshness_nanos", verdict.maxFreshnessNanos),
                        latencyUs = elapsedUs(startNs)
                    )
                } else {
                    buildPeripheralResultJson(
                        ok = false,
                        iface = "camera_optical",
                        latencyUs = elapsedUs(startNs),
                        error = "Stale or invalid camera frame rejected: ${verdict.rejectionReason}"
                    )
                }
            }
            else -> buildPeripheralResultJson(
                ok = false,
                iface = "system_telemetry",
                latencyUs = elapsedUs(startNs),
                error = "Command '$cmd' requires interactive Activity flow or is unsupported in headless HAL"
            )
        }
    }

    // -----------------------------------------------------------------------
    // 2. Pure-Kotlin Helpers & Wire-Contract Builders (JVM Unit-Testable)
    // -----------------------------------------------------------------------

    fun safeElapsedRealtimeNanos(): Long =
        safeCall { SystemClock.elapsedRealtimeNanos() }?.takeIf { it > 0L } ?: System.nanoTime()

    /**
     * Enforces monotonic `elapsedRealtimeNanos` freshness (`<= 30_000_000_000L` ns = 30s)
     * for camera frames (`ImageProxy.imageInfo.timestamp` / `Image.timestamp`) and GNSS
     * `Location.elapsedRealtimeNanos` (`P1 #8`).
     */
    fun verifyMonotonicTimestampFreshness(
        sampleTimestampNanos: Long?,
        nowElapsedRealtimeNanos: Long,
        maxAgeNanos: Long = MAX_SENSOR_FRESHNESS_NANOS,
        sourceLabel: String = "sensor"
    ): SensorFreshnessVerdict {
        val effectiveMaxAge = maxAgeNanos.coerceIn(1L, MAX_SENSOR_FRESHNESS_NANOS)
        if (nowElapsedRealtimeNanos <= 0L) {
            return SensorFreshnessVerdict(
                fresh = false,
                sampleTimestampNanos = sampleTimestampNanos,
                referenceNowNanos = nowElapsedRealtimeNanos,
                ageNanos = null,
                maxFreshnessNanos = effectiveMaxAge,
                rejectionReason = "${sourceLabel}_reference_clock_invalid"
            )
        }
        if (sampleTimestampNanos == null || sampleTimestampNanos <= 0L) {
            return SensorFreshnessVerdict(
                fresh = false,
                sampleTimestampNanos = sampleTimestampNanos,
                referenceNowNanos = nowElapsedRealtimeNanos,
                ageNanos = null,
                maxFreshnessNanos = effectiveMaxAge,
                rejectionReason = "${sourceLabel}_timestamp_missing_or_nonpositive"
            )
        }
        val deltaNanos = nowElapsedRealtimeNanos - sampleTimestampNanos
        if (deltaNanos < -MAX_FUTURE_CLOCK_SKEW_NANOS) {
            return SensorFreshnessVerdict(
                fresh = false,
                sampleTimestampNanos = sampleTimestampNanos,
                referenceNowNanos = nowElapsedRealtimeNanos,
                ageNanos = deltaNanos,
                maxFreshnessNanos = effectiveMaxAge,
                rejectionReason = "${sourceLabel}_timestamp_in_future_${-deltaNanos}ns"
            )
        }
        val clampedAgeNanos = deltaNanos.coerceAtLeast(0L)
        if (clampedAgeNanos > effectiveMaxAge) {
            return SensorFreshnessVerdict(
                fresh = false,
                sampleTimestampNanos = sampleTimestampNanos,
                referenceNowNanos = nowElapsedRealtimeNanos,
                ageNanos = clampedAgeNanos,
                maxFreshnessNanos = effectiveMaxAge,
                rejectionReason = "${sourceLabel}_stale_age_${clampedAgeNanos}ns_exceeds_${effectiveMaxAge}ns"
            )
        }
        return SensorFreshnessVerdict(
            fresh = true,
            sampleTimestampNanos = sampleTimestampNanos,
            referenceNowNanos = nowElapsedRealtimeNanos,
            ageNanos = clampedAgeNanos,
            maxFreshnessNanos = effectiveMaxAge,
            rejectionReason = null
        )
    }

    /**
     * Extracts a camera frame timestamp in nanoseconds from:
     * - [CameraImageProxyTimestampView] (`imageProxy.imageInfo.timestamp`)
     * - Any CameraX `androidx.camera.core.ImageProxy` via `getImageInfo().getTimestamp()`
     * - `android.media.Image` (`image.timestamp`)
     * - Direct `Long` nanosecond timestamp.
     */
    fun extractCameraFrameTimestampNanos(imageProxyOrImage: Any?): Long? {
        if (imageProxyOrImage == null) return null
        when (imageProxyOrImage) {
            is Long -> return imageProxyOrImage
            is CameraImageProxyTimestampView -> return imageProxyOrImage.imageInfo.timestamp
            is CameraImageInfoTimestampView -> return imageProxyOrImage.timestamp
            is Image -> return safeCall { imageProxyOrImage.timestamp }
        }
        val viaImageInfo = safeCall {
            val getImageInfo = imageProxyOrImage.javaClass.methods.firstOrNull {
                it.name == "getImageInfo" && it.parameterCount == 0
            }
            val infoObj = getImageInfo?.invoke(imageProxyOrImage)
            if (infoObj != null) {
                val getTs = infoObj.javaClass.methods.firstOrNull {
                    it.name == "getTimestamp" && it.parameterCount == 0
                }
                (getTs?.invoke(infoObj) as? Number)?.toLong()
            } else {
                null
            }
        }
        if (viaImageInfo != null) return viaImageInfo
        return safeCall {
            val directGetTs = imageProxyOrImage.javaClass.methods.firstOrNull {
                it.name == "getTimestamp" && it.parameterCount == 0
            }
            (directGetTs?.invoke(imageProxyOrImage) as? Number)?.toLong()
        }
    }

    fun validateCameraFrameFreshness(
        imageProxyOrImage: Any?,
        nowElapsedRealtimeNanos: Long = safeElapsedRealtimeNanos(),
        maxAgeNanos: Long = MAX_SENSOR_FRESHNESS_NANOS
    ): SensorFreshnessVerdict {
        val frameTs = extractCameraFrameTimestampNanos(imageProxyOrImage)
        return verifyMonotonicTimestampFreshness(
            sampleTimestampNanos = frameTs,
            nowElapsedRealtimeNanos = nowElapsedRealtimeNanos,
            maxAgeNanos = maxAgeNanos,
            sourceLabel = "camera_frame"
        )
    }

    fun validateGnssElapsedRealtimeFreshness(
        locationElapsedRealtimeNanos: Long?,
        nowElapsedRealtimeNanos: Long = safeElapsedRealtimeNanos(),
        maxAgeNanos: Long = MAX_SENSOR_FRESHNESS_NANOS
    ): SensorFreshnessVerdict = verifyMonotonicTimestampFreshness(
        sampleTimestampNanos = locationElapsedRealtimeNanos,
        nowElapsedRealtimeNanos = nowElapsedRealtimeNanos,
        maxAgeNanos = maxAgeNanos,
        sourceLabel = "gnss_location"
    )

    fun validateGnssLocationFreshness(
        location: Location?,
        nowElapsedRealtimeNanos: Long = safeElapsedRealtimeNanos(),
        maxAgeNanos: Long = MAX_SENSOR_FRESHNESS_NANOS,
        elapsedRealtimeExtractor: (Location) -> Long? = { loc -> safeCall { loc.elapsedRealtimeNanos } }
    ): SensorFreshnessVerdict {
        if (location == null) {
            return SensorFreshnessVerdict(
                fresh = false,
                sampleTimestampNanos = null,
                referenceNowNanos = nowElapsedRealtimeNanos,
                ageNanos = null,
                maxFreshnessNanos = maxAgeNanos.coerceIn(1L, MAX_SENSOR_FRESHNESS_NANOS),
                rejectionReason = "gnss_location_null"
            )
        }
        val locElapsedNs = safeCall { elapsedRealtimeExtractor(location) }
        return validateGnssElapsedRealtimeFreshness(
            locationElapsedRealtimeNanos = locElapsedNs,
            nowElapsedRealtimeNanos = nowElapsedRealtimeNanos,
            maxAgeNanos = maxAgeNanos
        )
    }

    /**
     * Reads a local offline satellite GNSS fix while enforcing `Location.elapsedRealtimeNanos`
     * freshness (`<= 30_000_000_000L` ns = 30s), rejecting stale cached `getLastKnownLocation` fixes (`P1 #8`).
     */
    @SuppressLint("MissingPermission")
    fun readLocalGnssFix(
        context: Context,
        maxAgeNanos: Long = MAX_SENSOR_FRESHNESS_NANOS,
        nowElapsedRealtimeNanos: Long = safeElapsedRealtimeNanos()
    ): JSONObject {
        val startNs = System.nanoTime()
        val appContext = context.applicationContext ?: context
        val fineGranted = safeCall {
            ContextCompat.checkSelfPermission(appContext, Manifest.permission.ACCESS_FINE_LOCATION) ==
                PackageManager.PERMISSION_GRANTED
        } == true
        val coarseGranted = safeCall {
            ContextCompat.checkSelfPermission(appContext, Manifest.permission.ACCESS_COARSE_LOCATION) ==
                PackageManager.PERMISSION_GRANTED
        } == true
        if (!fineGranted && !coarseGranted) {
            return buildPeripheralResultJson(
                ok = false,
                iface = "local_gnss",
                latencyUs = elapsedUs(startNs),
                error = "Location permission (ACCESS_FINE_LOCATION / ACCESS_COARSE_LOCATION) required for local GNSS"
            )
        }
        val lm = safeCall {
            appContext.getSystemService(Context.LOCATION_SERVICE) as? LocationManager
        } ?: return buildPeripheralResultJson(
            ok = false,
            iface = "local_gnss",
            latencyUs = elapsedUs(startNs),
            error = "LocationManager unavailable on this host"
        )

        val effectiveMaxAge = maxAgeNanos.coerceIn(1_000_000L, MAX_SENSOR_FRESHNESS_NANOS)
        val offlineProviders = listOf(LocationManager.GPS_PROVIDER, LocationManager.PASSIVE_PROVIDER)
        var freshestFix: Location? = null
        var freshestVerdict: SensorFreshnessVerdict? = null
        var staleRejectionDetail: String? = null

        for (provider in offlineProviders) {
            val enabled = safeCall { lm.isProviderEnabled(provider) } == true
            if (!enabled) continue
            val candidate = safeCall { lm.getLastKnownLocation(provider) } ?: continue
            val verdict = validateGnssLocationFreshness(
                location = candidate,
                nowElapsedRealtimeNanos = nowElapsedRealtimeNanos,
                maxAgeNanos = effectiveMaxAge
            )
            if (verdict.fresh) {
                val bestAge = freshestVerdict?.ageNanos ?: Long.MAX_VALUE
                if ((verdict.ageNanos ?: Long.MAX_VALUE) < bestAge) {
                    freshestFix = candidate
                    freshestVerdict = verdict
                }
            } else {
                staleRejectionDetail = verdict.rejectionReason
            }
        }

        val acceptedFix = freshestFix
        val acceptedVerdict = freshestVerdict
        if (acceptedFix == null || acceptedVerdict == null) {
            val reason = staleRejectionDetail
                ?: "No fresh satellite GNSS fix within ${effectiveMaxAge / 1_000_000_000L}s window"
            return buildPeripheralResultJson(
                ok = false,
                iface = "local_gnss",
                latencyUs = elapsedUs(startNs),
                error = "Rejected stale or missing GNSS fix: $reason"
            )
        }

        val lat = safeCall { acceptedFix.latitude } ?: Double.NaN
        val lon = safeCall { acceptedFix.longitude } ?: Double.NaN
        if (!lat.isFinite() || !lon.isFinite() || lat !in -90.0..90.0 || lon !in -180.0..180.0) {
            return buildPeripheralResultJson(
                ok = false,
                iface = "local_gnss",
                latencyUs = elapsedUs(startNs),
                error = "GNSS fix contained non-finite or out-of-range coordinates"
            )
        }

        val payload = JSONObject()
            .put("provider", safeCall { acceptedFix.provider } ?: LocationManager.GPS_PROVIDER)
            .put("latitude", lat)
            .put("longitude", lon)
            .put("elapsed_realtime_nanos", acceptedVerdict.sampleTimestampNanos)
            .put("age_nanos", acceptedVerdict.ageNanos)
            .put("max_freshness_nanos", acceptedVerdict.maxFreshnessNanos)
            .put("cloud_egress_bytes", 0L)
        safeCall { acceptedFix.accuracy }?.takeIf { it.isFinite() && it >= 0f }?.let {
            payload.put("accuracy_m", it.toDouble())
        }
        return buildPeripheralResultJson(
            ok = true,
            iface = "local_gnss",
            payload = payload,
            latencyUs = elapsedUs(startNs)
        )
    }

    /**
     * Generates a validated Android `VibrationEffect` waveform specification for all 7
     * Rust `HapticPattern` variants, clamping non-finite intensity and extreme durations.
     */
    fun buildHapticWaveform(
        pattern: String,
        intensity: Float = 0.8f,
        durationMs: Long = 40L
    ): HapticWaveformSpec {
        val safeIntensity = if (intensity.isFinite()) intensity.coerceIn(0.05f, 1.0f) else 0.5f
        val peakAmp = (safeIntensity * 255f).roundToInt().coerceIn(1, 255)
        val softAmp = (peakAmp * 0.55f).roundToInt().coerceIn(1, 255)
        val clampedMs = durationMs.coerceIn(MIN_HAPTIC_DURATION_MS, MAX_HAPTIC_DURATION_MS)
        val normalized = pattern.trim().lowercase(Locale.US)

        return when (normalized) {
            "click" -> HapticWaveformSpec(
                pattern = "click",
                timingsMs = longArrayOf(clampedMs.coerceAtMost(60L)),
                amplitudes = intArrayOf(peakAmp),
                isOneShot = true
            )
            "double_click" -> HapticWaveformSpec(
                pattern = "double_click",
                timingsMs = longArrayOf(0L, 25L, 45L, 25L),
                amplitudes = intArrayOf(0, peakAmp, 0, peakAmp),
                isOneShot = false
            )
            "heavy_thud" -> HapticWaveformSpec(
                pattern = "heavy_thud",
                timingsMs = longArrayOf(clampedMs.coerceIn(45L, 140L)),
                amplitudes = intArrayOf(255.coerceAtMost((peakAmp * 1.15f).roundToInt().coerceAtLeast(peakAmp))),
                isOneShot = true
            )
            "success_pulse" -> HapticWaveformSpec(
                pattern = "success_pulse",
                timingsMs = longArrayOf(0L, 30L, 55L, 55L),
                amplitudes = intArrayOf(0, softAmp, 0, peakAmp),
                isOneShot = false
            )
            "warning_double" -> HapticWaveformSpec(
                pattern = "warning_double",
                timingsMs = longArrayOf(0L, 65L, 70L, 65L),
                amplitudes = intArrayOf(0, peakAmp, 0, peakAmp),
                isOneShot = false
            )
            "error_buzz" -> HapticWaveformSpec(
                pattern = "error_buzz",
                timingsMs = longArrayOf(0L, 45L, 40L, 45L, 40L, 80L),
                amplitudes = intArrayOf(0, peakAmp, 0, peakAmp, 0, peakAmp),
                isOneShot = false
            )
            "breathing_wave" -> {
                val step = (clampedMs / 4L).coerceIn(40L, 1_000L)
                HapticWaveformSpec(
                    pattern = "breathing_wave",
                    timingsMs = longArrayOf(0L, step, step, step, step),
                    amplitudes = intArrayOf(0, (peakAmp * 0.30f).roundToInt().coerceAtLeast(1), softAmp, peakAmp, softAmp),
                    isOneShot = false
                )
            }
            else -> HapticWaveformSpec(
                pattern = "click",
                timingsMs = longArrayOf(clampedMs.coerceAtMost(60L)),
                amplitudes = intArrayOf(peakAmp),
                isOneShot = true
            )
        }
    }

    /**
     * Classifies a USB-IF `(classCode, subclass, protocol)` triple identically to Rust
     * `crates/selfware-mobile/src/peripherals.rs::classify_usb_device`.
     */
    fun classifyUsbClass(classCode: Int, subclass: Int = 0, protocol: Int = 0): UsbClassInfo {
        return when {
            classCode == 0x01 && subclass == 0x03 -> UsbClassInfo(
                deviceClass = "midi",
                classCode = classCode,
                subclass = subclass,
                protocol = protocol,
                description = "USB MIDI Streaming",
                iosStandardAccessible = true,
                androidHostAccessible = true
            )
            classCode == 0x01 -> UsbClassInfo(
                deviceClass = "audio",
                classCode = classCode,
                subclass = subclass,
                protocol = protocol,
                description = "USB Audio Interface",
                iosStandardAccessible = true,
                androidHostAccessible = true
            )
            classCode == 0x02 || classCode == 0x0A -> UsbClassInfo(
                deviceClass = "cdc_serial",
                classCode = classCode,
                subclass = subclass,
                protocol = protocol,
                description = "USB CDC Serial / UART",
                iosStandardAccessible = false,
                androidHostAccessible = true
            )
            classCode == 0x03 -> UsbClassInfo(
                deviceClass = "hid",
                classCode = classCode,
                subclass = subclass,
                protocol = protocol,
                description = "USB Human Interface Device (HID)",
                iosStandardAccessible = false,
                androidHostAccessible = true
            )
            classCode == 0x08 -> UsbClassInfo(
                deviceClass = "mass_storage",
                classCode = classCode,
                subclass = subclass,
                protocol = protocol,
                description = "USB Mass Storage",
                iosStandardAccessible = true,
                androidHostAccessible = true
            )
            classCode == 0x0E -> UsbClassInfo(
                deviceClass = "video",
                classCode = classCode,
                subclass = subclass,
                protocol = protocol,
                description = "USB Video Class (UVC)",
                iosStandardAccessible = true,
                androidHostAccessible = true
            )
            classCode == 0xFF -> UsbClassInfo(
                deviceClass = "vendor_specific",
                classCode = classCode,
                subclass = subclass,
                protocol = protocol,
                description = "Vendor-Specific USB Device",
                iosStandardAccessible = false,
                androidHostAccessible = true
            )
            else -> UsbClassInfo(
                deviceClass = "unknown",
                classCode = classCode,
                subclass = subclass,
                protocol = protocol,
                description = "Other USB Device Class",
                iosStandardAccessible = false,
                androidHostAccessible = true
            )
        }
    }

    /**
     * Canonicalizes a 16-bit (`0x180D` / `180d`), 32-bit, or full 128-bit BLE UUID into
     * uppercase RFC-4122 format matching Rust `BleUuidCatalog::canonicalize`.
     */
    fun canonicalizeBleUuid(raw: String): String? {
        val trimmed = raw.trim()
        if (trimmed.isEmpty()) return null
        val stripped = when {
            trimmed.startsWith("0x") || trimmed.startsWith("0X") -> trimmed.substring(2)
            else -> trimmed
        }
        if (stripped.length == 4 && stripped.all { isAsciiHex(it) }) {
            return "0000${stripped.uppercase(Locale.US)}$BLUETOOTH_BASE_UUID_SUFFIX"
        }
        if (stripped.length == 8 && stripped.all { isAsciiHex(it) }) {
            return "${stripped.uppercase(Locale.US)}$BLUETOOTH_BASE_UUID_SUFFIX"
        }
        if (trimmed.length == 36) {
            for (idx in trimmed.indices) {
                val ch = trimmed[idx]
                val expectHyphen = idx == 8 || idx == 13 || idx == 18 || idx == 23
                if (expectHyphen && ch != '-') return null
                if (!expectHyphen && !isAsciiHex(ch)) return null
            }
            return trimmed.uppercase(Locale.US)
        }
        return null
    }

    /** Validates and deduplicates a list of BLE scan service UUID filters. */
    fun validateBleScanFilters(serviceUuids: List<String>): BleFilterValidationResult {
        val canonical = LinkedHashSet<String>(serviceUuids.size)
        for (raw in serviceUuids) {
            val normalized = canonicalizeBleUuid(raw)
                ?: return BleFilterValidationResult(
                    ok = false,
                    canonicalUuids = emptyList(),
                    error = "Malformed BLE service UUID filter: '$raw'"
                )
            canonical.add(normalized)
        }
        return BleFilterValidationResult(ok = true, canonicalUuids = canonical.toList())
    }

    /** Maps Android `PowerManager.THERMAL_STATUS_*` constants into canonical wire strings (`"unmeasured"` when `< 0` or unrecognized). */
    fun mapThermalStatus(rawStatus: Int): String = when (rawStatus) {
        0 -> "nominal"
        1 -> "light"
        2 -> "moderate"
        3 -> "severe"
        4 -> "critical"
        5 -> "emergency"
        6 -> "shutdown"
        else -> "unmeasured"
    }

    /** Builds a Rust-compatible `PeripheralResult` JSON envelope. */
    fun buildPeripheralResultJson(
        ok: Boolean,
        iface: String,
        payload: JSONObject = JSONObject(),
        latencyUs: Long = 0L,
        error: String? = null,
        airgapVerified: Boolean = false
    ): JSONObject {
        val root = JSONObject()
            .put("ok", ok)
            .put("interface", iface)
            .put("payload", payload)
            .put("latency_us", latencyUs.coerceAtLeast(0L))
            .put("airgap_verified", airgapVerified)
        if (!error.isNullOrBlank()) {
            root.put("error", error)
        }
        return root
    }

    /** Builds a Rust-compatible `DevicePeripheralInventory` JSON payload. */
    fun buildInventoryJson(
        platform: String,
        osVersion: String,
        probedAtMs: Long,
        interfaces: List<InterfaceProbeStatus>,
        sensorNames: List<String>,
        bleState: String,
        nfcState: String,
        usbHostSupported: Boolean,
        attachedUsbCount: Int,
        strongBoxOrSecureEnclave: Boolean,
        hardwareBiometricEnrolled: Boolean,
        cameraCount: Int,
        hasBackCamera: Boolean,
        hasFrontCamera: Boolean,
        hasTorch: Boolean,
        airgapVerified: Boolean = false
    ): JSONObject {
        val ifacesJson = JSONArray()
        for (item in interfaces) {
            val obj = JSONObject()
                .put("interface", item.interfaceName)
                .put("availability", item.availability)
                .put("permission", item.permission)
            if (!item.detail.isNullOrBlank()) {
                obj.put("detail", item.detail)
            }
            ifacesJson.put(obj)
        }
        val camerasJson = JSONObject()
            .put("camera_count", cameraCount.coerceIn(0, 255))
            .put("has_back_camera", hasBackCamera)
            .put("has_front_camera", hasFrontCamera)
            .put("has_torch", hasTorch)

        return JSONObject()
            .put("platform", platform)
            .put("os_version", osVersion)
            .put("probed_at_ms", probedAtMs)
            .put("interfaces", ifacesJson)
            .put("sensor_names", JSONArray(sensorNames))
            .put("ble_state", bleState)
            .put("nfc_state", nfcState)
            .put("usb_host_supported", usbHostSupported)
            .put("attached_usb_count", attachedUsbCount.coerceAtLeast(0))
            .put("strongbox_or_secure_enclave", strongBoxOrSecureEnclave)
            .put("hardware_biometric_enrolled", hardwareBiometricEnrolled)
            .put("cameras", camerasJson)
            .put("airgap_verified", airgapVerified)
    }

    /** Computes logical `dp` width and canonical `ViewportClass` wire name from pixel width & DPI. */
    fun computeViewportClassFromPx(widthPx: Int, densityDpi: Int): Pair<Float, String> {
        val safeDpi = densityDpi.coerceAtLeast(1)
        val widthDp = if (widthPx > 0) widthPx.toFloat() * 160f / safeDpi.toFloat() else 0f
        val wire = ViewportClass.fromWidth(widthDp).wireName
        return widthDp to wire
    }

    /** Detects `"android_emulator"` vs physical `"android"` from Build metadata. */
    fun detectAndroidPlatform(
        fingerprint: String,
        hardware: String,
        product: String,
        model: String
    ): String {
        val combined = "$fingerprint $hardware $product $model".lowercase(Locale.US)
        val isEmu = combined.contains("ranchu") ||
            combined.contains("goldfish") ||
            combined.contains("sdk_gphone") ||
            combined.contains("emu64") ||
            combined.contains("emulator") ||
            combined.contains("generic")
        return if (isEmu) "android_emulator" else "android"
    }

    /** Returns explicit Android platform restriction/capability note for an interface. */
    fun platformRestrictionForAndroid(iface: String, platform: String): String? {
        val isEmulator = platform == "android_emulator"
        return when (iface) {
            "usb_host" -> if (isEmulator) {
                "Android emulator generally lacks physical USB OTG host controller unless USB passthrough is attached."
            } else {
                "Open Android UsbManager Host API supports CDC-ACM serial, HID, MIDI, and vendor-specific bulk/interrupt transfers after per-device user confirmation."
            }
            "nfc_ndef" -> if (isEmulator) {
                "Android emulator lacks physical NFC reader hardware."
            } else {
                "Direct foreground NfcAdapter.enableReaderMode / NDEF dispatch without a forced modal system sheet when NFC hardware is present."
            }
            "environment_sensors" ->
                "Direct SensorManager access to any device-present barometer, ambient light, proximity, ambient temperature, or relative humidity sensor."
            "system_telemetry" ->
                "Android exposes ThermalStatus, BatteryManager capacity/temp/current properties, and ActivityManager memory stats (LMK/oom_adj rather than iOS Jetsam)."
            "ble_gatt" ->
                "Android 12+ requires BLUETOOTH_SCAN (with neverForLocation) and BLUETOOTH_CONNECT runtime permissions; hardware MAC addresses are redacted into opaque handles before reaching Micro-Apps."
            else -> null
        }
    }

    /** Maps a canonical Android interface and availability state into concrete Micro-App tools. */
    fun mapToolsForAndroidInterface(iface: String, availability: String): List<MappedToolDescriptor> {
        if (
            availability == "hardware_absent" ||
            availability == "unmeasured" ||
            availability == "restricted_by_airgap" ||
            availability == "restricted_by_air_gap"
        ) {
            return emptyList()
        }
        return when (iface) {
            "audio_mic" -> listOf(
                MappedToolDescriptor(
                    toolName = "mic_dictate_local",
                    category = "voice",
                    requiresForeground = true,
                    permissionKey = "android.permission.RECORD_AUDIO",
                    appBuilderHint = "Bind to on-device SpeechRecognizer or 16 kHz PCM capture; never stream audio off-device."
                ),
                MappedToolDescriptor(
                    toolName = "audio_decibel_meter",
                    category = "audio",
                    requiresForeground = true,
                    permissionKey = "android.permission.RECORD_AUDIO",
                    appBuilderHint = "Compute local RMS/dBFS acoustic levels from PCM frames in foreground."
                )
            )
            "audio_speaker" -> listOf(
                MappedToolDescriptor(
                    toolName = "tts_speak_offline",
                    category = "voice",
                    requiresForeground = false,
                    permissionKey = "none",
                    appBuilderHint = "Synthesize short progress cues or explicit readouts via offline device TTS voices."
                )
            )
            "haptics" -> listOf(
                MappedToolDescriptor(
                    toolName = "haptic_pulse",
                    category = "feedback",
                    requiresForeground = false,
                    permissionKey = "none",
                    appBuilderHint = "Trigger click, success_pulse, warning_double, or breathing_wave tactile feedback."
                )
            )
            "camera_optical" -> listOf(
                MappedToolDescriptor(
                    toolName = "camera_qr_ocr",
                    category = "vision",
                    requiresForeground = true,
                    permissionKey = "android.permission.CAMERA",
                    appBuilderHint = "Capture local barcode/QR or document OCR text inside the foreground vault."
                ),
                MappedToolDescriptor(
                    toolName = "camera_torch_toggle",
                    category = "vision",
                    requiresForeground = true,
                    permissionKey = "android.permission.CAMERA",
                    appBuilderHint = "Toggle local rear LED flashlight when torch hardware is available."
                )
            )
            "imu_motion" -> listOf(
                MappedToolDescriptor(
                    toolName = "imu_motion_sample",
                    category = "sensors",
                    requiresForeground = false,
                    permissionKey = "none",
                    appBuilderHint = "Read local accelerometer, gyroscope, and magnetometer vectors for posture/leveling."
                )
            )
            "environment_sensors" -> listOf(
                MappedToolDescriptor(
                    toolName = "environment_sensor_read",
                    category = "sensors",
                    requiresForeground = false,
                    permissionKey = "none",
                    appBuilderHint = "Read device-present barometer, light, temperature, or humidity via SensorManager."
                )
            )
            "ble_gatt" -> listOf(
                MappedToolDescriptor(
                    toolName = "ble_gatt_scan_decode",
                    category = "wireless",
                    requiresForeground = false,
                    permissionKey = "android.permission.BLUETOOTH_SCAN+BLUETOOTH_CONNECT",
                    appBuilderHint = "Scan allowlisted 16/128-bit GATT service UUIDs and decode SIG characteristics locally."
                )
            )
            "nfc_ndef" -> listOf(
                MappedToolDescriptor(
                    toolName = "nfc_ndef_read_write",
                    category = "wireless",
                    requiresForeground = true,
                    permissionKey = "android.permission.NFC",
                    appBuilderHint = "Enable foreground NFC ReaderMode for NDEF tag read/write."
                )
            )
            "usb_host" -> listOf(
                MappedToolDescriptor(
                    toolName = "usb_host_enumerate_transfer",
                    category = "wired",
                    requiresForeground = true,
                    permissionKey = "android.hardware.usb.host+per_device_prompt",
                    appBuilderHint = "Enumerate VID/PID-allowlisted USB accessories and exchange bounded local frames."
                )
            )
            "biometric_hsm" -> listOf(
                MappedToolDescriptor(
                    toolName = "biometric_vault_gate",
                    category = "security",
                    requiresForeground = true,
                    permissionKey = "android.permission.USE_BIOMETRIC",
                    appBuilderHint = "Gate sensitive vault actions behind StrongBox/Keystore biometric confirmation."
                )
            )
            "local_gnss" -> listOf(
                MappedToolDescriptor(
                    toolName = "gnss_local_fix",
                    category = "location",
                    requiresForeground = true,
                    permissionKey = "android.permission.ACCESS_FINE_LOCATION",
                    appBuilderHint = "Acquire offline satellite GNSS coordinates without network A-GPS exfiltration."
                )
            )
            "system_telemetry" -> listOf(
                MappedToolDescriptor(
                    toolName = "system_telemetry_read",
                    category = "diagnostics",
                    requiresForeground = false,
                    permissionKey = "none",
                    appBuilderHint = "Read local RAM, thermal state, storage capacity, and battery status."
                )
            )
            else -> emptyList()
        }
    }

    /** Builds a Rust-compatible `DeviceServiceMap` JSON payload (pure Kotlin, JVM unit-testable). */
    fun buildDeviceServiceMapJson(
        deviceId: String,
        platform: String,
        osVersion: String,
        totalRamMb: Long,
        deviceModel: String,
        manufacturer: String,
        socOrPlatform: String?,
        display: DisplayCapabilityMetrics,
        interfaces: List<InterfaceProbeStatus>,
        observedSource: String,
        solanaMobileSpecific: List<SolanaMobileCapabilityEntry>,
        osType: String = if (platform == "android_emulator") "Android Emulator" else "Android",
        apiLevel: Int? = null,
        computeBackend: String = "unmeasured"
    ): JSONObject {
        val statusByIface = interfaces.associateBy { it.interfaceName }
        val entriesJson = JSONArray()
        for (iface in ALL_INTERFACES) {
            val status = statusByIface[iface]?.availability ?: "unmeasured"
            val entry = InterfaceServiceEntry(
                interfaceName = iface,
                status = status,
                observedSource = observedSource,
                platformRestriction = platformRestrictionForAndroid(iface, platform),
                mappedTools = mapToolsForAndroidInterface(iface, status)
            )
            entriesJson.put(entry.toJson())
        }

        val solanaArr = JSONArray()
        for (cap in solanaMobileSpecific) {
            solanaArr.put(cap.toJson())
        }

        val root = JSONObject()
            .put("device_id", deviceId)
            .put("platform", platform)
            .put("os_type", osType)
            .put("os_version", osVersion)
            .put("compute_backend", computeBackend)
            .put("total_ram_mb", totalRamMb.coerceAtLeast(0L))
            .put("screen_width_px", display.screenWidthPx.coerceAtLeast(0))
            .put("screen_height_px", display.screenHeightPx.coerceAtLeast(0))
            .put("density_dpi", display.densityDpi.coerceAtLeast(1))
            .put("interfaces", entriesJson)
            .put("saga_specific", solanaArr)
            .put("device_model", deviceModel)
            .put("manufacturer", manufacturer)
            .put("logical_width", sanitizeFloat(display.widthDp))
            .put("logical_height", sanitizeFloat(display.heightDp))
            .put("viewport_class", display.viewportClass)
            .put("safe_area_top_dp", sanitizeFloat(display.safeAreaTopDp))
            .put("safe_area_bottom_dp", sanitizeFloat(display.safeAreaBottomDp))
            .put("refresh_rate_hz", sanitizeFloat(display.refreshRateHz))
            .put("airgap_verified", false)
        if (apiLevel != null) {
            root.put("api_level", apiLevel)
        }
        if (!socOrPlatform.isNullOrBlank()) {
            root.put("soc_or_platform", socOrPlatform)
        }
        return root
    }

    /**
     * Hashes a raw Bluetooth MAC address into a non-reversible local opaque handle
     * (`ble_<16 lowercase hex>`) so raw hardware MAC PII never enters Micro-App logs.
     */
    fun hashOpaqueDeviceId(rawAddress: String): String {
        val digest = MessageDigest.getInstance("SHA-256")
            .digest(rawAddress.trim().uppercase(Locale.US).toByteArray(Charsets.UTF_8))
        val hex = StringBuilder(16)
        for (i in 0 until 8) {
            hex.append(String.format(Locale.US, "%02x", digest[i].toInt() and 0xFF))
        }
        return "ble_$hex"
    }

    /** Replaces `NaN` or infinite sensor floats with `0.0` so JSON serialization stays valid. */
    fun sanitizeFloat(value: Float): Double = if (value.isFinite()) value.toDouble() else 0.0

    /** Maps a hardware presence bit and permission string into `InterfaceAvailability`. */
    fun resolveAvailability(hardwarePresent: Boolean, permissionStatus: String): String = when {
        !hardwarePresent -> "hardware_absent"
        permissionStatus == "granted" || permissionStatus == "not_applicable" -> "available"
        else -> "permission_required"
    }

    // -----------------------------------------------------------------------
    // 3. Internal Android Helpers
    // -----------------------------------------------------------------------

    private fun runtimePermissionStatus(context: Context, permission: String): String {
        val granted = safeCall {
            ContextCompat.checkSelfPermission(context, permission) == PackageManager.PERMISSION_GRANTED
        } == true
        return if (granted) "granted" else "denied"
    }

    /**
     * Required runtime BLE permissions for the current Android API level under Selfware's
     * zero-location privacy contract (`ACCESS_FINE_LOCATION` and `ACCESS_COARSE_LOCATION`
     * are strictly forbidden in `AndroidManifest.xml`).
     */
    fun requiredBleRuntimePermissions(sdkInt: Int = Build.VERSION.SDK_INT): List<String> {
        return if (sdkInt >= Build.VERSION_CODES.S) {
            listOf(
                Manifest.permission.BLUETOOTH_SCAN,
                Manifest.permission.BLUETOOTH_CONNECT
            )
        } else {
            emptyList()
        }
    }

    private fun blePermissionStatus(context: Context): String {
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            val scan = runtimePermissionStatus(context, Manifest.permission.BLUETOOTH_SCAN)
            val connect = runtimePermissionStatus(context, Manifest.permission.BLUETOOTH_CONNECT)
            if (scan == "granted" && connect == "granted") "granted" else "denied"
        } else {
            // Android 10-11 (API 29-30) requires ACCESS_FINE_LOCATION for unbonded BLE scans;
            // Selfware intentionally omits all location permissions from AndroidManifest.xml.
            "denied"
        }
    }

    @Suppress("DEPRECATION")
    private fun resolveVibrator(context: Context): Vibrator? {
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            val mgr = safeCall {
                context.getSystemService(Context.VIBRATOR_MANAGER_SERVICE) as? VibratorManager
            }
            safeCall { mgr?.defaultVibrator }
        } else {
            safeCall { context.getSystemService(Context.VIBRATOR_SERVICE) as? Vibrator }
        }
    }

    private fun vec3Json(values: FloatArray): JSONObject {
        val x = if (values.isNotEmpty()) sanitizeFloat(values[0]) else 0.0
        val y = if (values.size > 1) sanitizeFloat(values[1]) else 0.0
        val z = if (values.size > 2) sanitizeFloat(values[2]) else 0.0
        return JSONObject().put("x", x).put("y", y).put("z", z)
    }

    private fun elapsedUs(startNs: Long): Long = ((System.nanoTime() - startNs).coerceAtLeast(0L)) / 1_000L

    private fun isAsciiHex(ch: Char): Boolean =
        ch in '0'..'9' || ch in 'a'..'f' || ch in 'A'..'F'

    private inline fun <T> safeCall(block: () -> T): T? = try {
        block()
    } catch (_: Throwable) {
        null
    }
}
