package design.selfware.substrate

import android.app.ActivityManager
import android.bluetooth.BluetoothManager
import android.content.Context
import android.content.pm.PackageManager
import android.hardware.Sensor
import android.hardware.SensorManager
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraManager
import android.hardware.biometrics.BiometricManager
import android.hardware.display.DisplayManager
import android.media.AudioManager
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.net.TrafficStats
import android.os.Build
import android.os.Environment
import android.os.PowerManager
import android.os.Process
import android.os.StatFs
import android.os.VibrationEffect
import android.os.Vibrator
import android.os.VibratorManager
import android.security.NetworkSecurityPolicy
import android.speech.SpeechRecognizer
import android.util.Log
import android.view.Display
import android.view.InputDevice
import android.view.RoundedCorner
import android.view.WindowInsets
import android.view.WindowManager
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import design.selfware.substrate.bridge.KvPrecision
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.SelfwareCoreJni
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import design.selfware.substrate.peripherals.AndroidPeripheralBridge
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.net.HttpURLConnection
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.net.URL
import java.util.UUID
import javax.net.ssl.HttpsURLConnection

/**
 * Comprehensive real-device hardware, native library (`dlopen` + ARM64 HWCAP + Vulkan + NNAPI),
 * Android HAL service, Rust C-ABI engine, and endpoint reachability probe.
 *
 * Emits chunked lossless JSON to logcat under tag `SelfwareDeviceProbe` so CI / BrowserStack
 * harnesses can aggregate an empirical cross-device capability matrix.
 */
@RunWith(AndroidJUnit4::class)
class DeviceLibraryAndEndpointProbeTest {

    companion object {
        private const val TAG = "SelfwareDeviceProbe"
        private const val CHUNK_SIZE = 700
    }

    @Test
    fun probeDeviceLibrariesHardwareAndEndpoints() {
        val ctx = InstrumentationRegistry.getInstrumentation().targetContext
        val pm = ctx.packageManager
        val root = JSONObject()

        // 1. Verify Sovereign Air-Gap 0 B TX BEFORE running any optional network probes
        val txBeforeAirgap = TrafficStats.getUidTxBytes(Process.myUid())
        val suffix = UUID.randomUUID().toString().replace("-", "").take(10)
        val probeDir = File(ctx.cacheDir, "sw_device_probe_$suffix").apply { mkdirs() }
        val modelsDir = File(probeDir, "models").apply { mkdirs() }
        val vaultDir = File(probeDir, "vault").apply { mkdirs() }

        val nativeLibsJson = runCatching {
            SelfwareCoreJni.nativeProbeRuntimeLibrariesJson() ?: "{}"
        }.getOrElse { "{\"error\":\"${it.message}\"}" }

        val keystore = StrongBoxKeystoreManager(
            context = ctx,
            keyAlias = "design.selfware.substrate.probe.$suffix",
            wrappedKeyFilename = "probe_$suffix.gcm",
            isolatedWipeOnly = true
        )

        var rustCloudBytes = -1L
        var strongBoxBacked = false
        var rustDeviceProfile = JSONObject()
        var rustPeripheralsSummary = JSONObject()
        var rustModelsSummary = JSONArray()
        var rustRecommendedKv = "unknown"
        var rustPromptChars = 0
        var rustPromptText = ""
        var rustAvailableEndpoints = 0
        var rustRestrictedEndpoints = 0
        var rustDeviceGroupId = "unknown"
        var rustRecommendedUseCases = JSONArray()
        var rustRuntimePlan = JSONObject()
        var androidServiceMap = JSONObject()
        var rustBenchMetrics = JSONObject()

        SelfwareSubstrateClient(
            modelsDir = modelsDir,
            vaultDir = vaultDir,
            keystoreManager = keystore,
            privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY,
            maxContext = 4096,
            kvPrecision = KvPrecision.Q8_0
        ).use { client ->
            strongBoxBacked = client.strongBoxBacked
            val ledger = client.privacyLedger()
            rustCloudBytes = ledger.cloudBytesSent

            val dp = client.probeDevice()
            rustDeviceProfile = JSONObject()
                .put("ram_mb", dp.totalRamBytes / (1024 * 1024))
                .put("avail_ram_mb", dp.availableRamBytes / (1024 * 1024))
                .put("cpu_cores", dp.perfCpuCores)
                .put("cpu_isa", dp.cpuIsa)
                .put("gpu_backend", dp.gpuBackend)
                .put("gpu_name", dp.gpuName ?: "none")
                .put("kv_precision", dp.recommendedKvPrecision?.name ?: "UNMEASURED")
                .put("max_context", dp.recommendedMaxContext)
                .put("tier", dp.deviceTier)

            rustPeripheralsSummary = runCatching {
                client.syncPeripheralInventory(ctx)
            }.getOrElse { JSONObject().put("error", it.message) }

            androidServiceMap = runCatching {
                AndroidPeripheralBridge.probeDeviceServiceMap(ctx)
            }.getOrElse { JSONObject() }

            val compat = runCatching {
                client.evaluateModelCompatibility(context = ctx, modelsDir = modelsDir)
            }.getOrNull()
            if (compat != null) {
                rustRecommendedKv = dp.recommendedKvPrecision?.name ?: "UNMEASURED"
                for (m in compat.models) {
                    rustModelsSummary.put(
                        JSONObject()
                            .put("id", m.modelId)
                            .put("tier", m.tier)
                            .put("status", m.status.name)
                            .put("est_ram_mb", m.estimatedRamMb)
                    )
                }
            }

            val rawProbe = runCatching { client.probeDeviceRawJson() }.getOrNull()
            if (rawProbe != null) {
                rustDeviceGroupId = rawProbe.optString("device_group_id", "unknown")
                rustRecommendedUseCases = rawProbe.optJSONArray("recommended_use_cases") ?: JSONArray()
                rustRuntimePlan = rawProbe.optJSONObject("plan") ?: JSONObject()
            }

            val prompt = runCatching {
                client.buildDevicePromptForContext(ctx)
            }.getOrNull()
            if (prompt != null) {
                rustPromptChars = prompt.prompt.length
                rustPromptText = prompt.prompt.take(3500)
                rustAvailableEndpoints = prompt.readyCount
                rustRestrictedEndpoints = prompt.permissionRequiredCount + prompt.unavailableCount
            }

            runCatching {
                val bench = client.benchmarkPeripherals(iterations = 300)
                val reportObj = bench.optJSONObject("report") ?: bench
                val arr = reportObj.optJSONArray("metrics") ?: JSONArray()
                for (i in 0 until arr.length()) {
                    val m = arr.optJSONObject(i) ?: continue
                    val name = m.optString("name", "")
                    if (name in setOf(
                            "policy_check_allow_ble",
                            "policy_panic_kill_switch_12",
                            "ble_decode_heart_rate_2a37",
                            "ndef_encode_decode_2rec",
                            "recommend_peripherals_prompt"
                        )
                    ) {
                        rustBenchMetrics.put(name, kotlin.math.round(m.optDouble("ops_per_sec", 0.0)).toLong())
                    }
                }
            }
        }

        val txAfterAirgap = TrafficStats.getUidTxBytes(Process.myUid())
        assertTrue(
            "Expected supported OS UID TX counter before and after Air-Gap probe (before=$txBeforeAirgap, after=$txAfterAirgap)",
            txBeforeAirgap != TrafficStats.UNSUPPORTED.toLong() &&
                txAfterAirgap != TrafficStats.UNSUPPORTED.toLong() &&
                txBeforeAirgap >= 0L &&
                txAfterAirgap >= txBeforeAirgap
        )
        val airgapDeltaTx = txAfterAirgap - txBeforeAirgap
        assertEquals(
            "Expected zero OS UID TX egress delta during Air-Gap probe (before=$txBeforeAirgap, after=$txAfterAirgap)",
            0L,
            airgapDeltaTx
        )

        // 2. Device identity, SoC, CPU, RAM, Thermal
        val am = ctx.getSystemService(Context.ACTIVITY_SERVICE) as ActivityManager
        val memInfo = ActivityManager.MemoryInfo()
        am.getMemoryInfo(memInfo)
        val power = ctx.getSystemService(Context.POWER_SERVICE) as PowerManager

        val identity = JSONObject()
            .put("platform", "android")
            .put("manufacturer", Build.MANUFACTURER)
            .put("brand", Build.BRAND)
            .put("model", Build.MODEL)
            .put("device", Build.DEVICE)
            .put("hardware", Build.HARDWARE)
            .put("board", Build.BOARD)
            .put("soc_manufacturer", if (Build.VERSION.SDK_INT >= 31) Build.SOC_MANUFACTURER else "unknown")
            .put("soc_model", if (Build.VERSION.SDK_INT >= 31) Build.SOC_MODEL else "unknown")
            .put("os_release", Build.VERSION.RELEASE)
            .put("sdk_int", Build.VERSION.SDK_INT)
            .put("security_patch", Build.VERSION.SECURITY_PATCH)
            .put("abis", JSONArray(Build.SUPPORTED_ABIS.toList()))
            .put("cpu_cores", Runtime.getRuntime().availableProcessors())

        val statFs = runCatching { StatFs(Environment.getDataDirectory().path) }.getOrNull()
        val storageAvailMb = statFs?.let { it.availableBytes / (1024 * 1024) } ?: -1L
        val storageTotalMb = statFs?.let { it.totalBytes / (1024 * 1024) } ?: -1L
        val displayMetrics = ctx.resources.displayMetrics
        val refreshHz = runCatching {
            val wm = ctx.getSystemService(WindowManager::class.java)
            if (Build.VERSION.SDK_INT >= 30) {
                val d = ctx.display
                d?.mode?.refreshRate?.toDouble() ?: wm?.defaultDisplay?.refreshRate?.toDouble() ?: 60.0
            } else {
                @Suppress("DEPRECATION")
                wm?.defaultDisplay?.refreshRate?.toDouble() ?: 60.0
            }
        }.getOrElse { 60.0 }

        val memory = JSONObject()
            .put("total_ram_mb", memInfo.totalMem / (1024 * 1024))
            .put("avail_ram_mb", memInfo.availMem / (1024 * 1024))
            .put("low_mem_threshold_mb", memInfo.threshold / (1024 * 1024))
            .put("is_low_memory", memInfo.lowMemory)
            .put("heap_class_mb", am.memoryClass)
            .put("large_heap_class_mb", am.largeMemoryClass)
            .put("storage_avail_mb", storageAvailMb)
            .put("storage_total_mb", storageTotalMb)
            .put("display_px", "${displayMetrics.widthPixels}x${displayMetrics.heightPixels}")
            .put("display_refresh_hz", kotlin.math.round(refreshHz * 10.0) / 10.0)
            .put("thermal_status", power.currentThermalStatus)
            .put("thermal_headroom_10s", runCatching {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                    val h = power.getThermalHeadroom(10).toDouble()
                    if (h.isFinite()) kotlin.math.round(h * 1000.0) / 1000.0 else -1.0
                } else {
                    -1.0
                }
            }.getOrElse { -1.0 })

        // 3. Hardware Features & HAL Endpoints
        val features = JSONObject()
        val featureMap = linkedMapOf(
            "vulkan_hardware_level" to PackageManager.FEATURE_VULKAN_HARDWARE_LEVEL,
            "vulkan_hardware_version" to PackageManager.FEATURE_VULKAN_HARDWARE_VERSION,
            "vulkan_hardware_compute" to PackageManager.FEATURE_VULKAN_HARDWARE_COMPUTE,
            "vulkan_deqp_level" to "android.software.vulkan.deqp.level",
            "strongbox_keystore" to PackageManager.FEATURE_STRONGBOX_KEYSTORE,
            "hardware_keystore" to "android.hardware.hardware_keystore",
            "fingerprint" to PackageManager.FEATURE_FINGERPRINT,
            "face" to "android.hardware.biometrics.face",
            "nfc" to PackageManager.FEATURE_NFC,
            "nfc_hce" to PackageManager.FEATURE_NFC_HOST_CARD_EMULATION,
            "bluetooth" to PackageManager.FEATURE_BLUETOOTH,
            "ble" to PackageManager.FEATURE_BLUETOOTH_LE,
            "uwb" to "android.hardware.uwb",
            "usb_host" to PackageManager.FEATURE_USB_HOST,
            "camera_any" to PackageManager.FEATURE_CAMERA_ANY,
            "camera_flash" to PackageManager.FEATURE_CAMERA_FLASH,
            "location_gps" to PackageManager.FEATURE_LOCATION_GPS,
            "sensor_accelerometer" to PackageManager.FEATURE_SENSOR_ACCELEROMETER,
            "sensor_gyroscope" to PackageManager.FEATURE_SENSOR_GYROSCOPE,
            "sensor_compass" to PackageManager.FEATURE_SENSOR_COMPASS,
            "sensor_barometer" to PackageManager.FEATURE_SENSOR_BAROMETER,
            "sensor_hinge_angle" to "android.hardware.sensor.hinge_angle",
            "wifi_direct" to PackageManager.FEATURE_WIFI_DIRECT,
            "wifi_aware" to PackageManager.FEATURE_WIFI_AWARE,
            "audio_low_latency" to PackageManager.FEATURE_AUDIO_LOW_LATENCY,
            "audio_pro" to PackageManager.FEATURE_AUDIO_PRO,
            "midi" to PackageManager.FEATURE_MIDI,
            "telephony" to PackageManager.FEATURE_TELEPHONY,
            "keystore_app_attest_key" to "android.hardware.keystore.app_attest_key",
            "identity_credential_hardware" to "android.hardware.identity_credential",
            "security_model_compatible" to "android.hardware.security.model.compatible",
            "ram_low" to PackageManager.FEATURE_RAM_LOW,
            "ram_normal" to PackageManager.FEATURE_RAM_NORMAL,
            "screen_foldable" to "android.hardware.type.foldable",
            "pc_mode" to "android.hardware.type.pc"
        )
        for ((k, feat) in featureMap) {
            features.put(k, pm.hasSystemFeature(feat))
        }
        val featureVersions = JSONObject()
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
            runCatching {
                pm.systemAvailableFeatures?.forEach { fi ->
                    val fname = fi.name ?: return@forEach
                    if (fname in setOf(
                            PackageManager.FEATURE_VULKAN_HARDWARE_LEVEL,
                            PackageManager.FEATURE_VULKAN_HARDWARE_VERSION,
                            PackageManager.FEATURE_VULKAN_HARDWARE_COMPUTE,
                            "android.software.vulkan.deqp.level",
                            PackageManager.FEATURE_STRONGBOX_KEYSTORE,
                            "android.hardware.hardware_keystore",
                            "android.hardware.keystore.app_attest_key"
                        )
                    ) {
                        featureVersions.put(fname, fi.version)
                    }
                }
            }
        }
        features.put("feature_versions", featureVersions)
        val glEsVersion = runCatching { am.deviceConfigurationInfo.glEsVersion }.getOrElse { "unknown" }
        features.put("opengles_version", glEsVersion)

        val sm = ctx.getSystemService(Context.SENSOR_SERVICE) as SensorManager
        val allSensors = sm.getSensorList(Sensor.TYPE_ALL)
        val sensorTypes = linkedSetOf<String>()
        val sensorHardwareSummary = JSONArray()
        val seenSensorKeys = linkedSetOf<String>()
        allSensors.forEach { s ->
            val cat = when (s.type) {
                Sensor.TYPE_ACCELEROMETER -> "accelerometer"
                Sensor.TYPE_GYROSCOPE -> "gyroscope"
                Sensor.TYPE_MAGNETIC_FIELD -> "magnetometer"
                Sensor.TYPE_PRESSURE -> "barometer"
                Sensor.TYPE_LIGHT -> "light"
                Sensor.TYPE_PROXIMITY -> "proximity"
                Sensor.TYPE_STEP_COUNTER -> "step_counter"
                Sensor.TYPE_HEART_RATE -> "heart_rate"
                Sensor.TYPE_AMBIENT_TEMPERATURE -> "ambient_temp"
                Sensor.TYPE_ROTATION_VECTOR -> "rotation_vector"
                Sensor.TYPE_RELATIVE_HUMIDITY -> "humidity"
                36 -> "hinge_angle"
                else -> "type_${s.type}"
            }
            sensorTypes.add(cat)
            val key = "${s.type}:${s.vendor}:${s.name}"
            if (seenSensorKeys.add(key) && sensorHardwareSummary.length() < 32) {
                sensorHardwareSummary.put(
                    JSONObject()
                        .put("cat", cat)
                        .put("type", s.type)
                        .put("name", s.name.take(48))
                        .put("vendor", s.vendor.take(32))
                        .put("power_ma", kotlin.math.round(s.power.toDouble() * 100.0) / 100.0)
                )
            }
        }

        val cameraProfiles = JSONArray()
        val cameraCount = runCatching {
            val cmgr = ctx.getSystemService(Context.CAMERA_SERVICE) as CameraManager
            val ids = cmgr.cameraIdList
            for (cid in ids.take(8)) {
                runCatching {
                    val ch = cmgr.getCameraCharacteristics(cid)
                    val facing = when (ch.get(CameraCharacteristics.LENS_FACING)) {
                        CameraCharacteristics.LENS_FACING_FRONT -> "front"
                        CameraCharacteristics.LENS_FACING_BACK -> "back"
                        CameraCharacteristics.LENS_FACING_EXTERNAL -> "external"
                        else -> "unknown"
                    }
                    val hwLvl = when (ch.get(CameraCharacteristics.INFO_SUPPORTED_HARDWARE_LEVEL)) {
                        CameraCharacteristics.INFO_SUPPORTED_HARDWARE_LEVEL_3 -> "level_3"
                        CameraCharacteristics.INFO_SUPPORTED_HARDWARE_LEVEL_FULL -> "full"
                        CameraCharacteristics.INFO_SUPPORTED_HARDWARE_LEVEL_LIMITED -> "limited"
                        CameraCharacteristics.INFO_SUPPORTED_HARDWARE_LEVEL_LEGACY -> "legacy"
                        CameraCharacteristics.INFO_SUPPORTED_HARDWARE_LEVEL_EXTERNAL -> "external"
                        else -> "unknown"
                    }
                    val caps = ch.get(CameraCharacteristics.REQUEST_AVAILABLE_CAPABILITIES)?.toSet() ?: emptySet()
                    val focals = ch.get(CameraCharacteristics.LENS_INFO_AVAILABLE_FOCAL_LENGTHS)?.map {
                        kotlin.math.round(it.toDouble() * 100.0) / 100.0
                    } ?: emptyList()
                    cameraProfiles.put(
                        JSONObject()
                            .put("id", cid)
                            .put("facing", facing)
                            .put("hw_level", hwLvl)
                            .put("flash", ch.get(CameraCharacteristics.FLASH_INFO_AVAILABLE) == true)
                            .put("raw", CameraCharacteristics.REQUEST_AVAILABLE_CAPABILITIES_RAW in caps)
                            .put("depth", CameraCharacteristics.REQUEST_AVAILABLE_CAPABILITIES_DEPTH_OUTPUT in caps)
                            .put("logical_multi", if (Build.VERSION.SDK_INT >= 28) CameraCharacteristics.REQUEST_AVAILABLE_CAPABILITIES_LOGICAL_MULTI_CAMERA in caps else false)
                            .put("focal_mm", JSONArray(focals))
                    )
                }
            }
            ids.size
        }.getOrElse { -1 }

        val biometricStrongStatus = runCatching {
            val bm = ctx.getSystemService(BiometricManager::class.java)
            val code = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                bm?.canAuthenticate(BiometricManager.Authenticators.BIOMETRIC_STRONG) ?: -98
            } else {
                @Suppress("DEPRECATION")
                bm?.canAuthenticate() ?: -98
            }
            when (code) {
                BiometricManager.BIOMETRIC_SUCCESS -> "ready"
                BiometricManager.BIOMETRIC_ERROR_NONE_ENROLLED -> "hardware_present_unenrolled"
                BiometricManager.BIOMETRIC_ERROR_NO_HARDWARE -> "no_hardware"
                BiometricManager.BIOMETRIC_ERROR_HW_UNAVAILABLE -> "hw_unavailable"
                else -> "code_$code"
            }
        }.getOrElse { e ->
            if (e is SecurityException) "permission_not_declared" else "err_${e.javaClass.simpleName}"
        }

        val onDeviceSpeech = runCatching {
            if (Build.VERSION.SDK_INT >= 31) SpeechRecognizer.isOnDeviceRecognitionAvailable(ctx) else false
        }.getOrElse { false }
        val genericSpeech = runCatching { SpeechRecognizer.isRecognitionAvailable(ctx) }.getOrElse { false }

        val specialPackages = JSONObject()
        listOf(
            "com.google.android.apps.healthdata",
            "com.google.android.gms",
            "com.google.android.aicore",
            "com.samsung.android.aicore",
            "com.sec.android.desktopmode.uiservice",
            "com.huawei.hwid",
            "com.qualcomm.qti.qnn",
            "com.mediatek.neuropilot",
            "com.solanamobile.seedvaultimpl",
            "com.solanamobile.seedvault",
            "com.solanamobile.teepin",
            "com.solanamobile.dappstore"
        ).forEach { pkg ->
            val installed = runCatching { pm.getPackageInfo(pkg, 0); true }.getOrElse { false }
            specialPackages.put(pkg, installed)
        }

        // 3b. Device-Specific Extensions: HDR/Cutout/RoundedCorners, Android 12–17 Haptic Primitives/Envelope,
        // Spatial/Low-Latency Audio, Stylus, BLE Coded PHY/LE Audio, Satellite Telephony
        val displayHdr = JSONObject()
        runCatching {
            val dm = ctx.getSystemService(DisplayManager::class.java)
            val disp = dm?.getDisplay(Display.DEFAULT_DISPLAY)
            val cfg = ctx.resources.configuration
            val currentRefreshHz = disp?.refreshRate?.toDouble() ?: -1.0
            val maxRefreshHz = if (Build.VERSION.SDK_INT >= 23 && disp != null) {
                runCatching { disp.supportedModes.maxOfOrNull { it.refreshRate.toDouble() } ?: currentRefreshHz }
                    .getOrElse { currentRefreshHz }
            } else {
                currentRefreshHz
            }
            displayHdr
                .put("density_dpi", displayMetrics.densityDpi)
                .put("smallest_screen_width_dp", cfg.smallestScreenWidthDp)
                .put("refresh_rate_hz", kotlin.math.round(currentRefreshHz * 10.0) / 10.0)
                .put("max_supported_refresh_rate_hz", kotlin.math.round(maxRefreshHz * 10.0) / 10.0)
                .put("is_wide_color_gamut", if (Build.VERSION.SDK_INT >= 26) (disp?.isWideColorGamut == true) else false)
            if (Build.VERSION.SDK_INT >= 24 && disp != null) {
                val hdr = disp.hdrCapabilities
                val hdrNames = JSONArray()
                @Suppress("DEPRECATION")
                hdr?.supportedHdrTypes?.forEach { t ->
                    hdrNames.put(
                        when (t) {
                            1 -> "dolby_vision"
                            2 -> "hdr10"
                            3 -> "hlg"
                            4 -> "hdr10_plus"
                            else -> "hdr_type_$t"
                        }
                    )
                }
                displayHdr
                    .put("supported_hdr_types", hdrNames)
                    .put("max_luminance_nits", hdr?.desiredMaxLuminance?.toDouble() ?: -1.0)
            }
            if (Build.VERSION.SDK_INT >= 29 && disp != null) {
                runCatching {
                    val cutout = disp.cutout
                    val cutoutRects = JSONArray()
                    cutout?.boundingRects?.forEach { r ->
                        cutoutRects.put("${r.left},${r.top},${r.right},${r.bottom}")
                    }
                    displayHdr.put("cutout_bounding_rects", cutoutRects)
                }
            }
            if (Build.VERSION.SDK_INT >= 31 && disp != null) {
                runCatching {
                    val corners = JSONObject()
                    listOf(
                        "top_left" to RoundedCorner.POSITION_TOP_LEFT,
                        "top_right" to RoundedCorner.POSITION_TOP_RIGHT,
                        "bottom_left" to RoundedCorner.POSITION_BOTTOM_LEFT,
                        "bottom_right" to RoundedCorner.POSITION_BOTTOM_RIGHT
                    ).forEach { (label, pos) ->
                        corners.put(label, disp.getRoundedCorner(pos)?.radius ?: 0)
                    }
                    displayHdr.put("rounded_corner_radii_px", corners)
                }
            }
        }

        val hapticsProbe = JSONObject()
        runCatching {
            val vib: Vibrator? = if (Build.VERSION.SDK_INT >= 31) {
                (ctx.getSystemService(Context.VIBRATOR_MANAGER_SERVICE) as? VibratorManager)?.defaultVibrator
            } else {
                @Suppress("DEPRECATION")
                ctx.getSystemService(Context.VIBRATOR_SERVICE) as? Vibrator
            }
            hapticsProbe
                .put("has_vibrator", vib?.hasVibrator() == true)
                .put("has_amplitude_control", if (Build.VERSION.SDK_INT >= 26) (vib?.hasAmplitudeControl() == true) else false)
            if (Build.VERSION.SDK_INT >= 30 && vib != null) {
                val primList = listOf(
                    "click" to VibrationEffect.Composition.PRIMITIVE_CLICK,
                    "tick" to VibrationEffect.Composition.PRIMITIVE_TICK,
                    "quick_rise" to VibrationEffect.Composition.PRIMITIVE_QUICK_RISE,
                    "slow_rise" to VibrationEffect.Composition.PRIMITIVE_SLOW_RISE,
                    "quick_fall" to VibrationEffect.Composition.PRIMITIVE_QUICK_FALL
                ) + if (Build.VERSION.SDK_INT >= 31) {
                    listOf(
                        "thud" to VibrationEffect.Composition.PRIMITIVE_THUD,
                        "spin" to VibrationEffect.Composition.PRIMITIVE_SPIN,
                        "low_tick" to VibrationEffect.Composition.PRIMITIVE_LOW_TICK
                    )
                } else {
                    emptyList()
                }
                val supportedPrims = JSONArray()
                val res = vib.arePrimitivesSupported(*primList.map { it.second }.toIntArray())
                primList.forEachIndexed { idx, (name, _) ->
                    if (idx < res.size && res[idx]) supportedPrims.put(name)
                }
                hapticsProbe.put("supported_primitives", supportedPrims)
            }
            if (Build.VERSION.SDK_INT >= 34 && vib != null) {
                val freq = vib.resonantFrequency
                val q = vib.qFactor
                hapticsProbe
                    .put("resonant_frequency_hz", if (freq.isFinite()) kotlin.math.round(freq.toDouble() * 10.0) / 10.0 else -1.0)
                    .put("q_factor", if (q.isFinite()) kotlin.math.round(q.toDouble() * 100.0) / 100.0 else -1.0)
            }
            // Android 16 (API 36+) WaveformEnvelopeBuilder native hardware support via reflection so compileSdk stays portable
            val envelopeSupported = if (Build.VERSION.SDK_INT >= 36 && vib != null) {
                runCatching {
                    val m = vib.javaClass.getMethod("areEnvelopeEffectsSupported")
                    (m.invoke(vib) as? Boolean) == true
                }.getOrElse { false }
            } else {
                false
            }
            hapticsProbe.put("android16_envelope_effects_supported", envelopeSupported)
        }

        val audioAndIo = JSONObject()
        runCatching {
            val audioMgr = ctx.getSystemService(Context.AUDIO_SERVICE) as? AudioManager
            val sampleRate = audioMgr?.getProperty(AudioManager.PROPERTY_OUTPUT_SAMPLE_RATE)?.toIntOrNull() ?: -1
            val framesPerBuf = audioMgr?.getProperty(AudioManager.PROPERTY_OUTPUT_FRAMES_PER_BUFFER)?.toIntOrNull() ?: -1
            audioAndIo
                .put("output_sample_rate_hz", sampleRate)
                .put("output_frames_per_buffer", framesPerBuf)
            if (Build.VERSION.SDK_INT >= 32 && audioMgr != null) {
                val spat = audioMgr.spatializer
                audioAndIo
                    .put("spatializer_available", spat.isAvailable)
                    .put("spatializer_head_tracker", spat.isHeadTrackerAvailable)
            }
            val hasStylusDevice = InputDevice.getDeviceIds().any { id ->
                val dev = InputDevice.getDevice(id)
                dev != null && (dev.sources and InputDevice.SOURCE_STYLUS) == InputDevice.SOURCE_STYLUS
            }
            audioAndIo
                .put("stylus_feature_supported", pm.hasSystemFeature("android.hardware.touchscreen.multitouch.jazzhand") || hasStylusDevice)
                .put("stylus_input_device_present", hasStylusDevice)
                .put("ble_le_audio", pm.hasSystemFeature("android.hardware.bluetooth_le.audio"))
                .put("telephony_satellite", pm.hasSystemFeature("android.hardware.telephony.satellite"))
            val btAdapter = (ctx.getSystemService(Context.BLUETOOTH_SERVICE) as? BluetoothManager)?.adapter
            val codedPhy = if (Build.VERSION.SDK_INT >= 26 && btAdapter != null) {
                runCatching { btAdapter.isLeCodedPhySupported }.getOrElse { false }
            } else {
                false
            }
            audioAndIo.put("ble_le_coded_phy", codedPhy)
        }

        val deviceSpecificExtensions = JSONObject()
            .put("display_hdr", displayHdr)
            .put("haptics", hapticsProbe)
            .put("audio_and_io", audioAndIo)

        val halEndpoints = JSONObject()
            .put("features", features)
            .put("sensor_total_count", allSensors.size)
            .put("sensor_categories", JSONArray(sensorTypes.toList()))
            .put("sensor_hardware_catalog", sensorHardwareSummary)
            .put("camera_count", cameraCount)
            .put("camera_profiles", cameraProfiles)
            .put("biometric_strong_status", biometricStrongStatus)
            .put("strongbox_supported_feature", keystore.isStrongBoxSupportedByDevice)
            .put("strongbox_active_vault", strongBoxBacked)
            .put("speech_on_device_available", onDeviceSpeech)
            .put("speech_recognition_available", genericSpeech)
            .put("special_packages", specialPackages)
            .put("service_map", androidServiceMap)
            .put("device_specific_extensions", deviceSpecificExtensions)

        // 4. Rust Engine Summary
        val rustSummary = JSONObject()
            .put("airgap_cloud_bytes_ledger", rustCloudBytes)
            .put("airgap_uid_tx_delta_bytes", airgapDeltaTx)
            .put("device_group_id", rustDeviceGroupId)
            .put("device_profile", rustDeviceProfile)
            .put("runtime_plan", rustRuntimePlan)
            .put("recommended_use_cases", rustRecommendedUseCases)
            .put("peripherals_inventory", rustPeripheralsSummary)
            .put("recommended_kv_precision", rustRecommendedKv)
            .put("models", rustModelsSummary)
            .put("device_prompt_chars", rustPromptChars)
            .put("device_prompt_text", rustPromptText)
            .put("available_endpoints_count", rustAvailableEndpoints)
            .put("restricted_endpoints_count", rustRestrictedEndpoints)
            .put("rust_benchmarks_ops_per_sec", rustBenchMetrics)

        // 5. Network & Endpoint Reachability Probe (strictly after Air-Gap 0 B check)
        val cm = ctx.getSystemService(Context.CONNECTIVITY_SERVICE) as ConnectivityManager
        val activeNet = runCatching { cm.activeNetwork }.getOrNull()
        val caps = activeNet?.let { runCatching { cm.getNetworkCapabilities(it) }.getOrNull() }
        val transports = JSONArray()
        if (caps != null) {
            if (caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)) transports.put("wifi")
            if (caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR)) transports.put("cellular")
            if (caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)) transports.put("ethernet")
            if (caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN)) transports.put("vpn")
        }

        val endpointChecks = JSONObject()
            .put("loopback_127_0_0_1", probeLoopback())
            .put("huggingface_co", probeHttpsHead("https://huggingface.co"))
            .put("api_hubapi_com", probeHttpsHead("https://api.hubapi.com"))
            .put("dns_google", probeHttpsHead("https://dns.google"))

        val network = JSONObject()
            .put("access_network_state_permission_held", activeNet != null)
            .put("active_transports", transports)
            .put("has_internet_cap", caps?.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET) == true)
            .put("is_validated", caps?.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED) == true)
            .put("cleartext_permitted", NetworkSecurityPolicy.getInstance().isCleartextTrafficPermitted)
            .put("endpoints", endpointChecks)

        root.put("identity", identity)
            .put("memory_and_thermal", memory)
            .put("native_runtime_probe", runCatching { JSONObject(nativeLibsJson) }.getOrElse { nativeLibsJson })
            .put("hal_endpoints", halEndpoints)
            .put("rust_engine", rustSummary)
            .put("network_endpoints", network)

        val payload = root.toString()
        val totalChunks = (payload.length + CHUNK_SIZE - 1) / CHUNK_SIZE
        Log.i(TAG, "SELFWARE_DEVICE_PROBE_BEGIN:chunks=$totalChunks:bytes=${payload.length}")
        for (i in 0 until totalChunks) {
            val start = i * CHUNK_SIZE
            val end = minOf(start + CHUNK_SIZE, payload.length)
            Log.i(TAG, "SELFWARE_PROBE_CHUNK:$i/$totalChunks:${payload.substring(start, end)}")
        }
        Log.i(TAG, "SELFWARE_DEVICE_PROBE_END")

        probeDir.deleteRecursively()
        assertTrue("Expected non-empty device probe JSON", payload.length > 200)
        assertTrue("Expected air-gap cloud bytes ledger == 0", rustCloudBytes == 0L)
    }

    private fun probeLoopback(): JSONObject {
        val t0 = System.nanoTime()
        return runCatching {
            ServerSocket(0, 1, InetAddress.getByName("127.0.0.1")).use { server ->
                val port = server.localPort
                val t = Thread {
                    runCatching {
                        server.soTimeout = 1500
                        server.accept().use { s ->
                            s.getOutputStream().write("OK".toByteArray())
                            s.getOutputStream().flush()
                        }
                    }
                }
                t.start()
                val resp = Socket("127.0.0.1", port).use { client ->
                    client.soTimeout = 1500
                    client.getInputStream().readBytes().toString(Charsets.UTF_8)
                }
                t.join(1500)
                JSONObject()
                    .put("reachable", resp == "OK")
                    .put("port", port)
                    .put("latency_ms", ((System.nanoTime() - t0) / 1_000_000.0).let { kotlin.math.round(it * 10.0) / 10.0 })
            }
        }.getOrElse { e ->
            JSONObject()
                .put("reachable", false)
                .put("error", "${e.javaClass.simpleName}: ${e.message}")
        }
    }

    private fun probeHttpsHead(urlStr: String): JSONObject {
        val t0 = System.nanoTime()
        return runCatching {
            val conn = (URL(urlStr).openConnection() as HttpURLConnection).apply {
                requestMethod = "HEAD"
                connectTimeout = 3500
                readTimeout = 3500
                instanceFollowRedirects = false
                useCaches = false
                setRequestProperty("User-Agent", "SelfwareDeviceProbe/0.9.17")
                setRequestProperty("Connection", "close")
            }
            try {
                val code = conn.responseCode
                val cipher = if (conn is HttpsURLConnection) runCatching { conn.cipherSuite }.getOrNull() else null
                JSONObject()
                    .put("reachable", true)
                    .put("http_status", code)
                    .put("latency_ms", ((System.nanoTime() - t0) / 1_000_000.0).let { kotlin.math.round(it * 10.0) / 10.0 })
                    .put("tls_cipher", cipher ?: "unknown")
            } finally {
                conn.disconnect()
            }
        }.getOrElse { e ->
            JSONObject()
                .put("reachable", false)
                .put("latency_ms", ((System.nanoTime() - t0) / 1_000_000.0).let { kotlin.math.round(it * 10.0) / 10.0 })
                .put("error", "${e.javaClass.simpleName}: ${e.message}")
        }
    }
}
