package design.selfware.substrate.peripherals

import android.os.Build
import android.security.keystore.KeyProperties
import androidx.biometric.BiometricManager
import design.selfware.substrate.bridge.SelfwareCoreJni
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class AndroidPeripheralBridgeTest {

    @Test
    fun inventoryJsonContractMatchesRustDevicePeripheralInventorySchema() {
        val statuses = AndroidPeripheralBridge.ALL_INTERFACES.map { iface ->
            AndroidPeripheralBridge.InterfaceProbeStatus(
                interfaceName = iface,
                availability = if (iface == "nfc_ndef") "disabled_by_user" else "available",
                permission = if (iface == "audio_mic") "granted" else "not_applicable",
                detail = "test_probe"
            )
        }
        val json = AndroidPeripheralBridge.buildInventoryJson(
            platform = "android",
            osVersion = "Android 15 (API 35)",
            probedAtMs = 1_765_000_000_000L,
            interfaces = statuses,
            sensorNames = listOf("LSM6DSO Accelerometer", "BMP390 Barometer"),
            bleState = "on",
            nfcState = "off",
            usbHostSupported = true,
            attachedUsbCount = 1,
            strongBoxOrSecureEnclave = true,
            hardwareBiometricEnrolled = true,
            cameraCount = 3,
            hasBackCamera = true,
            hasFrontCamera = true,
            hasTorch = true
        )

        assertEquals("android", json.getString("platform"))
        assertEquals("Android 15 (API 35)", json.getString("os_version"))
        assertEquals(1_765_000_000_000L, json.getLong("probed_at_ms"))
        assertEquals(12, json.getJSONArray("interfaces").length())
        assertEquals(2, json.getJSONArray("sensor_names").length())
        assertEquals("on", json.getString("ble_state"))
        assertEquals("off", json.getString("nfc_state"))
        assertTrue(json.getBoolean("usb_host_supported"))
        assertEquals(1, json.getInt("attached_usb_count"))
        assertTrue(json.getBoolean("strongbox_or_secure_enclave"))
        assertTrue(json.getBoolean("hardware_biometric_enrolled"))
        assertFalse(json.getBoolean("airgap_verified"))

        val cameras = json.getJSONObject("cameras")
        assertEquals(3, cameras.getInt("camera_count"))
        assertTrue(cameras.getBoolean("has_back_camera"))
        assertTrue(cameras.getBoolean("has_front_camera"))
        assertTrue(cameras.getBoolean("has_torch"))
    }

    @Test
    fun hapticWaveformGenerationCoversAllPatternsAndClampsExtremes() {
        val click = AndroidPeripheralBridge.buildHapticWaveform("click", intensity = 0.8f, durationMs = 30L)
        assertTrue(click.isOneShot)
        assertEquals("click", click.pattern)
        assertEquals(1, click.timingsMs.size)
        assertEquals(30L, click.timingsMs[0])
        assertEquals(204, click.amplitudes[0])

        val dbl = AndroidPeripheralBridge.buildHapticWaveform("double_click", intensity = 1.0f, durationMs = 50L)
        assertFalse(dbl.isOneShot)
        assertEquals(4, dbl.timingsMs.size)
        assertEquals(dbl.timingsMs.size, dbl.amplitudes.size)
        assertEquals(255, dbl.amplitudes[1])
        assertEquals(255, dbl.amplitudes[3])

        val wave = AndroidPeripheralBridge.buildHapticWaveform("breathing_wave", intensity = 0.6f, durationMs = 1_600L)
        assertFalse(wave.isOneShot)
        assertEquals("breathing_wave", wave.pattern)
        assertEquals(5, wave.timingsMs.size)
        assertTrue(wave.amplitudes.all { it in 0..255 })

        val errorBuzz = AndroidPeripheralBridge.buildHapticWaveform("error_buzz", intensity = 0.9f, durationMs = 200L)
        assertFalse(errorBuzz.isOneShot)
        assertEquals(6, errorBuzz.timingsMs.size)

        // NaN intensity, negative duration, and unknown pattern fall back cleanly without throwing.
        val sanitized = AndroidPeripheralBridge.buildHapticWaveform(
            pattern = "unknown_pattern_xyz",
            intensity = Float.NaN,
            durationMs = -500L
        )
        assertEquals("click", sanitized.pattern)
        assertTrue(sanitized.isOneShot)
        assertEquals(AndroidPeripheralBridge.MIN_HAPTIC_DURATION_MS, sanitized.timingsMs[0])
        assertTrue(sanitized.amplitudes[0] in 1..255)
    }

    @Test
    fun usbClassMappingMatchesRustUsbDeviceClassifier() {
        assertEquals("audio", AndroidPeripheralBridge.classifyUsbClass(0x01, 0x01, 0x00).deviceClass)
        assertEquals("midi", AndroidPeripheralBridge.classifyUsbClass(0x01, 0x03, 0x00).deviceClass)
        assertEquals("cdc_serial", AndroidPeripheralBridge.classifyUsbClass(0x02, 0x02, 0x01).deviceClass)
        assertEquals("cdc_serial", AndroidPeripheralBridge.classifyUsbClass(0x0A, 0x00, 0x00).deviceClass)
        assertEquals("hid", AndroidPeripheralBridge.classifyUsbClass(0x03, 0x01, 0x02).deviceClass)
        assertEquals("mass_storage", AndroidPeripheralBridge.classifyUsbClass(0x08, 0x06, 0x50).deviceClass)
        assertEquals("video", AndroidPeripheralBridge.classifyUsbClass(0x0E, 0x01, 0x00).deviceClass)
        assertEquals("vendor_specific", AndroidPeripheralBridge.classifyUsbClass(0xFF, 0x00, 0x00).deviceClass)
        assertEquals("unknown", AndroidPeripheralBridge.classifyUsbClass(0xFE, 0x00, 0x00).deviceClass)

        // Honest iOS vs Android Host accessibility flags.
        val cdc = AndroidPeripheralBridge.classifyUsbClass(0x02, 0x02, 0x00)
        assertFalse(cdc.iosStandardAccessible)
        assertTrue(cdc.androidHostAccessible)

        val midi = AndroidPeripheralBridge.classifyUsbClass(0x01, 0x03, 0x00)
        assertTrue(midi.iosStandardAccessible)
        assertTrue(midi.androidHostAccessible)
    }

    @Test
    fun bleScanFilterValidationCanonicalizesAndRejectsMalformedUuids() {
        val valid = AndroidPeripheralBridge.validateBleScanFilters(
            listOf(
                "0x180d",
                "180D", // duplicate after canonicalization
                "6e400001-b5a3-f393-e0a9-e50e24dcca9e"
            )
        )
        assertTrue(valid.ok)
        assertNull(valid.error)
        assertEquals(
            listOf(
                "0000180D-0000-1000-8000-00805F9B34FB",
                "6E400001-B5A3-F393-E0A9-E50E24DCCA9E"
            ),
            valid.canonicalUuids
        )

        // Malformed UUIDs fail closed with descriptive error.
        for (bad in listOf("", "ZZZZ", "180D-invalid", "0000180D00001000800000805F9B34FB")) {
            val res = AndroidPeripheralBridge.validateBleScanFilters(listOf(bad))
            assertFalse("Expected '$bad' to be rejected", res.ok)
            assertTrue(res.canonicalUuids.isEmpty())
            assertTrue(!res.error.isNullOrBlank())
        }
    }

    @Test
    fun peripheralResultEnvelopeThermalMappingAndPrivacyHashingAreSafe() {
        val okEnvelope = AndroidPeripheralBridge.buildPeripheralResultJson(
            ok = true,
            iface = "system_telemetry",
            payload = JSONObject().put("battery_percent", 84),
            latencyUs = 420L
        )
        assertTrue(okEnvelope.getBoolean("ok"))
        assertEquals("system_telemetry", okEnvelope.getString("interface"))
        assertEquals(84, okEnvelope.getJSONObject("payload").getInt("battery_percent"))
        assertEquals(420L, okEnvelope.getLong("latency_us"))
        assertFalse(okEnvelope.getBoolean("airgap_verified"))
        assertFalse(okEnvelope.has("error"))

        val errEnvelope = AndroidPeripheralBridge.buildPeripheralResultJson(
            ok = false,
            iface = "ble_gatt",
            latencyUs = -10L, // clamped to 0
            error = "BLUETOOTH_SCAN runtime permission not granted"
        )
        assertFalse(errEnvelope.getBoolean("ok"))
        assertEquals(0L, errEnvelope.getLong("latency_us"))
        assertFalse(errEnvelope.getBoolean("airgap_verified"))
        assertEquals("BLUETOOTH_SCAN runtime permission not granted", errEnvelope.getString("error"))

        // Thermal mapping and non-finite float sanitization.
        assertEquals("nominal", AndroidPeripheralBridge.mapThermalStatus(0))
        assertEquals("severe", AndroidPeripheralBridge.mapThermalStatus(3))
        assertEquals("critical", AndroidPeripheralBridge.mapThermalStatus(4))
        assertEquals("unmeasured", AndroidPeripheralBridge.mapThermalStatus(-1))
        assertEquals("unmeasured", AndroidPeripheralBridge.mapThermalStatus(99))
        assertEquals(0.0, AndroidPeripheralBridge.sanitizeFloat(Float.NaN), 1e-9)
        assertEquals(0.0, AndroidPeripheralBridge.sanitizeFloat(Float.POSITIVE_INFINITY), 1e-9)
        assertEquals(9.81, AndroidPeripheralBridge.sanitizeFloat(9.81f), 1e-4)

        // MAC address redaction hash is deterministic, opaque, and omits raw MAC octets.
        val mac = "AA:BB:CC:DD:EE:FF"
        val h1 = AndroidPeripheralBridge.hashOpaqueDeviceId(mac)
        val h2 = AndroidPeripheralBridge.hashOpaqueDeviceId(mac.lowercase())
        assertEquals(h1, h2)
        assertTrue(h1.startsWith("ble_"))
        assertEquals(20, h1.length)
        assertFalse(h1.contains("AA:BB"))
        assertNotEquals(h1, AndroidPeripheralBridge.hashOpaqueDeviceId("11:22:33:44:55:66"))

        // Availability resolver covers hardware absent, permission required, and available.
        assertEquals("hardware_absent", AndroidPeripheralBridge.resolveAvailability(false, "granted"))
        assertEquals("permission_required", AndroidPeripheralBridge.resolveAvailability(true, "denied"))
        assertEquals("available", AndroidPeripheralBridge.resolveAvailability(true, "granted"))
        assertEquals("available", AndroidPeripheralBridge.resolveAvailability(true, "not_applicable"))
    }

    @Test
    fun deviceServiceMapViewportClassificationPlatformDetectionAndSeekerCapabilities() {
        val (compactDp, compactClass) = AndroidPeripheralBridge.computeViewportClassFromPx(1080, 480)
        assertEquals(360f, compactDp, 0.01f)
        assertEquals("compact", compactClass)

        val (flagshipDp, flagshipClass) = AndroidPeripheralBridge.computeViewportClassFromPx(1080, 420)
        assertEquals(411.43f, flagshipDp, 0.1f)
        assertEquals("flagship", flagshipClass)

        val (_, foldableClass) = AndroidPeripheralBridge.computeViewportClassFromPx(2040, 480)
        assertEquals("foldable", foldableClass)

        val (_, tabletClass) = AndroidPeripheralBridge.computeViewportClassFromPx(2560, 400)
        assertEquals("tablet", tabletClass)

        assertEquals(
            "android_emulator",
            AndroidPeripheralBridge.detectAndroidPlatform(
                fingerprint = "google/sdk_gphone64_arm64/emu64a:14/UE1A",
                hardware = "ranchu",
                product = "sdk_gphone64_arm64",
                model = "sdk_gphone64_arm64"
            )
        )
        assertEquals(
            "android",
            AndroidPeripheralBridge.detectAndroidPlatform(
                fingerprint = "solanamobile/seeker/seeker:15/AP3A",
                hardware = "mt6893",
                product = "seeker",
                model = "Seeker"
            )
        )

        val statuses = AndroidPeripheralBridge.ALL_INTERFACES.map { iface ->
            AndroidPeripheralBridge.InterfaceProbeStatus(
                interfaceName = iface,
                availability = if (iface == "usb_host") "available" else "available",
                permission = "not_applicable",
                detail = "unit_test"
            )
        }
        val seekerCaps = listOf(
            AndroidPeripheralBridge.SolanaMobileCapabilityEntry(
                serviceId = "solana_seed_vault",
                displayName = "Solana Seeker Seed Vault",
                status = "available",
                observedPackage = "com.solanamobile.seedvaultimpl",
                deviceFamily = "Solana Seeker",
                platformRestriction = "Hardware-isolated seed signing",
                mappedTools = listOf(
                    AndroidPeripheralBridge.MappedToolDescriptor(
                        toolName = "solana_seed_vault_sign",
                        category = "security",
                        requiresForeground = true,
                        permissionKey = "com.solanamobile.seedvault.ACCESS_SEED_VAULT",
                        appBuilderHint = "Sign locally via Seed Vault"
                    )
                )
            ),
            AndroidPeripheralBridge.SolanaMobileCapabilityEntry(
                serviceId = "solana_teepin",
                displayName = "Solana Seeker TEEPIN Attestation",
                status = "available",
                observedPackage = "com.solanamobile.teepin",
                deviceFamily = "Solana Seeker"
            )
        )
        val display = AndroidPeripheralBridge.DisplayCapabilityMetrics(
            screenWidthPx = 1080,
            screenHeightPx = 2400,
            densityDpi = 420,
            widthDp = flagshipDp,
            heightDp = 2400f * 160f / 420f,
            viewportClass = flagshipClass,
            safeAreaTopDp = 28f,
            safeAreaBottomDp = 16f,
            refreshRateHz = 120f
        )

        val mapJson = AndroidPeripheralBridge.buildDeviceServiceMapJson(
            deviceId = "SM02G4061995835",
            platform = "android",
            osVersion = "Android 15 (API 35)",
            totalRamMb = 8192L,
            deviceModel = "Seeker",
            manufacturer = "Solana Mobile Inc.",
            socOrPlatform = "mt6893",
            display = display,
            interfaces = statuses,
            observedSource = "unit_test",
            solanaMobileSpecific = seekerCaps
        )

        assertEquals("SM02G4061995835", mapJson.getString("device_id"))
        assertEquals("android", mapJson.getString("platform"))
        assertEquals("flagship", mapJson.getString("viewport_class"))
        assertEquals(8192L, mapJson.getLong("total_ram_mb"))
        assertEquals(12, mapJson.getJSONArray("interfaces").length())
        assertEquals(2, mapJson.getJSONArray("saga_specific").length())
        assertFalse(mapJson.getBoolean("airgap_verified"))
        val firstIface = mapJson.getJSONArray("interfaces").getJSONObject(0)
        assertTrue(firstIface.getJSONArray("mapped_tools").length() >= 1)
    }

    @Test
    fun systemTelemetryFiltersSentinelsParsesMemAvailableAndFlagsChargingCaveat() {
        assertNull(AndroidPeripheralBridge.filterBatteryCurrentUa(Int.MIN_VALUE.toLong()))
        assertNull(AndroidPeripheralBridge.filterBatteryCurrentUa(Long.MIN_VALUE))
        assertEquals(-412_000L, AndroidPeripheralBridge.filterBatteryCurrentUa(-412_000L))

        assertNull(AndroidPeripheralBridge.filterPositiveBatteryCounter(0L))
        assertNull(AndroidPeripheralBridge.filterPositiveBatteryCounter(-1L))
        assertNull(AndroidPeripheralBridge.filterPositiveBatteryCounter(Long.MIN_VALUE))
        assertEquals(1_090_020L, AndroidPeripheralBridge.filterPositiveBatteryCounter(1_090_020L))

        assertEquals(2_717L, AndroidPeripheralBridge.parseProcMemAvailableMbLine("MemAvailable:    2782392 kB"))
        assertNull(AndroidPeripheralBridge.parseProcMemAvailableMbLine("MemTotal:        7657788 kB"))

        assertEquals("usb", AndroidPeripheralBridge.mapChargingSource(2, true))
        assertEquals("ac", AndroidPeripheralBridge.mapChargingSource(1, true))
        assertEquals("battery", AndroidPeripheralBridge.mapChargingSource(0, false))

        // USB-tethered payload with unsupported ENERGY_COUNTER sentinel
        val usbPayload = AndroidPeripheralBridge.buildSystemTelemetryPayload(
            batteryPercent = 37,
            isCharging = true,
            chargingSource = "usb",
            batteryTempC = 30.0,
            thermalStatus = "nominal",
            powerSaveMode = false,
            currentNowUa = 382_600L,
            currentAvgUa = Int.MIN_VALUE.toLong(),
            chargeCounterUah = 1_090_020L,
            energyCounterNwh = Long.MIN_VALUE,
            voltageMv = 3_846,
            availableRamMb = 2_400L,
            memAvailableMb = 2_717L,
            totalRamMb = 7_478L,
            lowMemory = false,
            availableStorageMb = 52_000L,
            totalStorageMb = 110_000L
        )
        assertEquals(37, usbPayload.getInt("battery_percent"))
        assertTrue(usbPayload.getBoolean("is_charging"))
        assertEquals("usb", usbPayload.getString("charging_source"))
        assertEquals(382_600L, usbPayload.getLong("current_now_ua"))
        assertFalse(usbPayload.has("current_avg_ua"))
        assertEquals(1_090_020L, usbPayload.getLong("charge_counter_uah"))
        assertFalse(usbPayload.has("energy_counter_nwh"))
        assertEquals(3_846, usbPayload.getInt("voltage_mv"))
        assertEquals(2_717L, usbPayload.getLong("mem_available_mb"))
        assertEquals(2_717L, usbPayload.getLong("available_ram_mb"))
        assertEquals(0L, usbPayload.getLong("cloud_egress_bytes"))
        assertTrue(usbPayload.getString("energy_measurement_note").contains("is_charging=true"))

        // Battery-only discharging payload omits charging caveat
        val batteryPayload = AndroidPeripheralBridge.buildSystemTelemetryPayload(
            batteryPercent = 82,
            isCharging = false,
            chargingSource = "battery",
            batteryTempC = 28.5,
            thermalStatus = "nominal",
            powerSaveMode = false,
            currentNowUa = -520_000L,
            currentAvgUa = -490_000L,
            chargeCounterUah = 3_500_000L,
            energyCounterNwh = 13_400_000L,
            voltageMv = 3_920,
            availableRamMb = 5_100L,
            memAvailableMb = 5_400L,
            totalRamMb = 11_647L,
            lowMemory = false,
            availableStorageMb = 80_000L,
            totalStorageMb = 128_000L
        )
        assertFalse(batteryPayload.getBoolean("is_charging"))
        assertEquals("battery", batteryPayload.getString("charging_source"))
        assertEquals(-520_000L, batteryPayload.getLong("current_now_ua"))
        assertEquals(13_400_000L, batteryPayload.getLong("energy_counter_nwh"))
        assertFalse(batteryPayload.has("energy_measurement_note"))
        assertEquals(0L, batteryPayload.getLong("cloud_egress_bytes"))
    }

    @Test
    fun unmeasuredToolMappingStrongBoxKeyInfoBiometricEnrollmentAndComputeBackendStayHonest() {
        // 1. "unmeasured" InterfaceAvailability yields zero mapped tools across all 12 interfaces
        for (iface in AndroidPeripheralBridge.ALL_INTERFACES) {
            val tools = AndroidPeripheralBridge.mapToolsForAndroidInterface(iface, "unmeasured")
            assertTrue("Expected empty tools for unmeasured $iface, got $tools", tools.isEmpty())
        }

        // 2. Omitted computeBackend and omitted interfaces default to "unmeasured" (never "vulkan-gpu")
        val display = AndroidPeripheralBridge.DisplayCapabilityMetrics(
            screenWidthPx = 1080,
            screenHeightPx = 2400,
            densityDpi = 420,
            widthDp = 411.4f,
            heightDp = 914.3f,
            viewportClass = "flagship",
            safeAreaTopDp = 24f,
            safeAreaBottomDp = 16f,
            refreshRateHz = 60f
        )
        val minimalMap = AndroidPeripheralBridge.buildDeviceServiceMapJson(
            deviceId = "android_test",
            platform = "android",
            osVersion = "Android 15 (API 35)",
            totalRamMb = 8192L,
            deviceModel = "Pixel",
            manufacturer = "Google",
            socOrPlatform = null,
            display = display,
            interfaces = emptyList(),
            observedSource = "unit_test",
            solanaMobileSpecific = emptyList()
        )
        assertEquals("unmeasured", minimalMap.getString("compute_backend"))
        val firstMissingIface = minimalMap.getJSONArray("interfaces").getJSONObject(0)
        assertEquals("unmeasured", firstMissingIface.getString("status"))
        assertEquals(0, firstMissingIface.getJSONArray("mapped_tools").length())

        // 3. KeyInfo StrongBox & Hardware TEE evaluators reject TEE/software fallbacks for StrongBox
        assertTrue(
            AndroidPeripheralBridge.evaluateStrongBoxKeyInfo(
                sdkInt = Build.VERSION_CODES.UPSIDE_DOWN_CAKE,
                securityLevel = KeyProperties.SECURITY_LEVEL_STRONGBOX,
                isInsideSecureHardware = true
            )
        )
        assertFalse(
            AndroidPeripheralBridge.evaluateStrongBoxKeyInfo(
                sdkInt = Build.VERSION_CODES.UPSIDE_DOWN_CAKE,
                securityLevel = KeyProperties.SECURITY_LEVEL_TRUSTED_ENVIRONMENT,
                isInsideSecureHardware = true
            )
        )
        assertFalse(
            AndroidPeripheralBridge.evaluateStrongBoxKeyInfo(
                sdkInt = Build.VERSION_CODES.UPSIDE_DOWN_CAKE,
                securityLevel = KeyProperties.SECURITY_LEVEL_SOFTWARE,
                isInsideSecureHardware = false
            )
        )
        assertTrue(
            AndroidPeripheralBridge.evaluateStrongBoxKeyInfo(
                sdkInt = Build.VERSION_CODES.Q,
                securityLevel = null,
                isInsideSecureHardware = true
            )
        )
        assertFalse(
            AndroidPeripheralBridge.evaluateStrongBoxKeyInfo(
                sdkInt = Build.VERSION_CODES.O_MR1,
                securityLevel = null,
                isInsideSecureHardware = true
            )
        )

        assertTrue(
            AndroidPeripheralBridge.evaluateHardwareKeystoreKeyInfo(
                sdkInt = Build.VERSION_CODES.UPSIDE_DOWN_CAKE,
                securityLevel = KeyProperties.SECURITY_LEVEL_TRUSTED_ENVIRONMENT,
                isInsideSecureHardware = true
            )
        )
        assertFalse(
            AndroidPeripheralBridge.evaluateHardwareKeystoreKeyInfo(
                sdkInt = Build.VERSION_CODES.UPSIDE_DOWN_CAKE,
                securityLevel = KeyProperties.SECURITY_LEVEL_SOFTWARE,
                isInsideSecureHardware = false
            )
        )

        // 4. Biometric enrollment honesty: sensor hardware without enrolled biometrics is NEVER enrolled
        val (hwUnenrolled, enrolledUnenrolled, statusUnenrolledNoHsm) =
            AndroidPeripheralBridge.evaluateBiometricHsmStatus(
                hasStrongBox = false,
                hasHardwareKeystore = false,
                biometricAuthCode = BiometricManager.BIOMETRIC_ERROR_NONE_ENROLLED
            )
        assertTrue(hwUnenrolled)
        assertFalse("Unenrolled sensor must report biometricEnrolled=false", enrolledUnenrolled)
        assertEquals("hardware_absent", statusUnenrolledNoHsm.availability)
        assertEquals(
            "strongbox=false,tee=false,biometric_hw=true,biometric_enrolled=false",
            statusUnenrolledNoHsm.detail
        )

        val (_, enrolledWithTeeOnly, statusWithTeeOnly) =
            AndroidPeripheralBridge.evaluateBiometricHsmStatus(
                hasStrongBox = false,
                hasHardwareKeystore = true,
                biometricAuthCode = BiometricManager.BIOMETRIC_ERROR_NONE_ENROLLED
            )
        assertFalse(enrolledWithTeeOnly)
        assertEquals("available", statusWithTeeOnly.availability)
        assertEquals(
            "strongbox=false,tee=true,biometric_hw=true,biometric_enrolled=false",
            statusWithTeeOnly.detail
        )

        val (hwEnrolled, enrolledOk, statusEnrolled) =
            AndroidPeripheralBridge.evaluateBiometricHsmStatus(
                hasStrongBox = true,
                hasHardwareKeystore = true,
                biometricAuthCode = BiometricManager.BIOMETRIC_SUCCESS
            )
        assertTrue(hwEnrolled)
        assertTrue(enrolledOk)
        assertEquals("available", statusEnrolled.availability)
        assertEquals(
            "strongbox=true,tee=true,biometric_hw=true,biometric_enrolled=true",
            statusEnrolled.detail
        )

        // 5. Verified compute backend extractor & unprobed fallback honesty
        assertEquals(
            "cpu-arm64-neon-dotprod",
            AndroidPeripheralBridge.extractVerifiedComputeBackendFromProbeJson(
                """{"ok":true,"backend_verification":{"recommended_backend":"cpu-arm64-neon-dotprod"}}"""
            )
        )
        assertEquals(
            "vulkan-gpu",
            AndroidPeripheralBridge.extractVerifiedComputeBackendFromProbeJson(
                """{"ok":true,"substrate_api_matrix":{"gpu_compute_backend":{"implementation":"vulkan-gpu","verified_live":true}}}"""
            )
        )
        assertNull(
            AndroidPeripheralBridge.extractVerifiedComputeBackendFromProbeJson(
                """{"ok":true,"substrate_api_matrix":{"gpu_compute_backend":{"implementation":"vulkan-gpu","verified_live":false}}}"""
            )
        )
        assertNull(
            AndroidPeripheralBridge.extractVerifiedComputeBackendFromProbeJson(
                """{"ok":false,"backend_verification":{"recommended_backend":"vulkan-gpu"}}"""
            )
        )
        if (!SelfwareCoreJni.isLoaded) {
            AndroidPeripheralBridge.resetRuntimeProbeCachesForTest()
            assertEquals("unmeasured", AndroidPeripheralBridge.resolveMeasuredComputeBackend())
        }
    }
}
