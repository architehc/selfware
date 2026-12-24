package design.selfware.substrate

import android.media.AudioFormat
import android.media.AudioRecord
import android.net.TrafficStats
import android.os.Build
import android.os.Process
import android.speech.SpeechRecognizer
import android.speech.tts.TextToSpeech
import android.util.Log
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.SelfwareCoreJni
import design.selfware.substrate.bridge.SelfwareJsonParser
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import design.selfware.substrate.peripherals.AndroidPeripheralBridge
import design.selfware.substrate.ui.PhiMood
import design.selfware.substrate.ui.PhiParametricGeometry
import design.selfware.substrate.ui.PhiViseme
import design.selfware.substrate.ui.PhiVisemeMapper
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.util.UUID
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicReference
import kotlin.math.PI

/**
 * Non-Compose Android instrumented probes (JNI, hardware peripherals, DeviceServiceMap,
 * and on-device STT/TTS checks). Intentionally keeps zero Compose UI test rules so Android 17
 * (API 37) hardware probes run without Compose idling-resource synchronization hangs.
 */
@RunWith(AndroidJUnit4::class)
class HardwareProbeInstrumentedTest {

    @Test
    fun rustJniEndToEndVoiceMorphActionRollbackAndZeroEgress() {
        assertTrue(
            "Native libselfware_mobile.so + libselfware_mobile_jni.so must load on arm64-v8a: ${SelfwareCoreJni.loadError}",
            SelfwareCoreJni.isLoaded
        )

        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val probeId = UUID.randomUUID().toString().replace("-", "").take(12)
        val tempRoot = File(context.cacheDir, "selfware-substrate-e2e-$probeId").apply { mkdirs() }
        val modelsDir = File(tempRoot, "models").apply { mkdirs() }
        val vaultDir = File(tempRoot, "vault").apply { mkdirs() }
        val keystoreManager = StrongBoxKeystoreManager(
            context,
            keyAlias = "design.selfware.substrate.test.hwprobe1.$probeId",
            wrappedKeyFilename = "selfware_test_hwprobe1_$probeId.gcm",
            isolatedWipeOnly = true
        )
        val uid = Process.myUid()
        val uidTxBefore = TrafficStats.getUidTxBytes(uid)
        var fallbackHandle = 0L
        var client: SelfwareSubstrateClient? = null

        try {
            client = try {
                SelfwareSubstrateClient(
                    modelsDir = modelsDir,
                    vaultDir = vaultDir,
                    keystoreManager = keystoreManager,
                    privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY
                )
            } catch (ksErr: Throwable) {
                Log.i(
                    "SelfwareHardwareProbe",
                    "keystore_mode=ephemeral_bench_key (${ksErr.javaClass.simpleName}: ${ksErr.message?.take(140)})"
                )
                val ephemKey = ByteArray(32)
                java.security.SecureRandom().nextBytes(ephemKey)
                fallbackHandle = SelfwareCoreJni.nativeInit(vaultDir.absolutePath, ephemKey, 0.toByte())
                ephemKey.fill(0)
                assertTrue("Fallback nativeInit must succeed", fallbackHandle != 0L)
                null
            }
            if (client != null) {
                // 1. Hardware capability probe via native JNI.
                val probe = client.probeDevice()
                assertTrue("Expected positive recommendedMaxContext", probe.recommendedMaxContext > 0)
                assertTrue("Expected non-blank deviceTier", probe.deviceTier.isNotBlank())

                // 2. Turn 1: Create migraine tracker via voiceCommand (v1).
                val streamedChunks = mutableListOf<String>()
                val createResult = client.voiceCommand(
                    transcript = "Become a private migraine tracker with pain slider 1 to 10, trigger picker, and a 7-day trend chart",
                    activeAppId = null
                ) { chunk ->
                    streamedChunks.add(chunk)
                    true
                }
                assertTrue("Expected create voiceCommand ok=true", createResult.ok)
                val bundle = requireNotNull(createResult.bundle) {
                    "Expected MicroAppBundle from voiceCommand"
                }
                val initialState = requireNotNull(createResult.renderedState ?: bundle.renderedState) {
                    "Expected RenderedAppState from voiceCommand"
                }
                assertEquals(1, bundle.version)
                assertTrue(bundle.appId.isNotBlank())
                assertEquals(bundle.appId, initialState.appId)
                assertTrue("Expected streamed tokens during synthesis", streamedChunks.isNotEmpty())

                // 3. Turn 2: Log a severity-7 migraine entry with trigger "bright screens" and verify encrypted data.enc.
                val dispatchResult = client.dispatchAction(
                    appId = bundle.appId,
                    actionId = "append_entry",
                    inputs = mapOf(
                        "date" to "2026-12-03",
                        "severity" to 7,
                        "trigger" to "bright screens",
                        "medication" to "Magnesium 400mg",
                        "symptom" to "Visual aura"
                    )
                )
                assertTrue("Expected dispatchAction ok=true", dispatchResult.ok)
                assertEquals(1, dispatchResult.renderedState.recordCounts["daily_logs"])
                assertEquals("7", dispatchResult.renderedState.metrics["avg_severity"])

                val dataEnc = File(vaultDir, "apps/${bundle.appId}/data.enc")
                assertTrue("Encrypted data.enc must exist on disk", dataEnc.exists() && dataEnc.length() > 32L)
                val rawCipher = String(dataEnc.readBytes(), Charsets.ISO_8859_1)
                assertFalse(
                    "Encrypted data.enc must NOT contain plaintext trigger",
                    rawCipher.contains("bright screens", ignoreCase = true)
                )

                // 4. Turn 3: Voice morph edit v1 -> v2 (medication checklist + dark violet), then rollback to v1.
                val editResult = client.voiceCommand(
                    transcript = "Add a medication checklist and switch the theme to dark violet",
                    activeAppId = bundle.appId
                )
                assertTrue("Expected edit voiceCommand ok=true", editResult.ok)
                val v2Bundle = requireNotNull(editResult.bundle) { "Expected v2 bundle from edit" }
                assertEquals(2, v2Bundle.version)
                assertEquals("#7C3AED", v2Bundle.effectiveAccentHex)
                assertEquals(1, editResult.renderedState?.recordCounts?.get("daily_logs"))

                val rolledBack = client.rollbackMicroApp(bundle.appId, 1L)
                assertEquals(1, rolledBack.version)
                assertEquals(
                    "Encrypted migraine log must survive atomic rollback to v1",
                    1,
                    rolledBack.renderedState?.recordCounts?.get("daily_logs")
                )

                // 5. Strict zero cloud egress verification via Rust PrivacyLedger + Android OS TrafficStats delta.
                val ledger = client.privacyLedger()
                assertEquals(0L, ledger.cloudBytesSent)
                assertTrue("Expected Air-Gap hard lock active", ledger.airGapLocked)

                val uidTxAfter = TrafficStats.getUidTxBytes(uid)
                assertTrue(
                    "Expected supported OS UID TX counter before and after test (before=$uidTxBefore, after=$uidTxAfter)",
                    uidTxBefore != TrafficStats.UNSUPPORTED.toLong() &&
                        uidTxAfter != TrafficStats.UNSUPPORTED.toLong() &&
                        uidTxBefore >= 0L &&
                        uidTxAfter >= uidTxBefore
                )
                assertEquals(
                    "Expected zero OS UID TX egress delta during test (before=$uidTxBefore, after=$uidTxAfter)",
                    0L,
                    uidTxAfter - uidTxBefore
                )
            } else {
                val probe = SelfwareJsonParser.parseDeviceProbeReport(SelfwareCoreJni.nativeProbeDeviceJson(fallbackHandle)!!)
                assertTrue(probe.recommendedMaxContext > 0)
                val createJson = JSONObject(
                    SelfwareCoreJni.nativeVoiceCommand(
                        fallbackHandle,
                        "Become a private migraine tracker with pain slider 1 to 10, trigger picker, and a 7-day trend chart",
                        null,
                        null
                    )!!
                )
                assertTrue(createJson.optBoolean("ok", false))
                val bundleObj = createJson.getJSONObject("bundle")
                val appId = bundleObj.getString("id")
                assertEquals(1, bundleObj.getInt("version"))

                val dispJson = JSONObject(
                    SelfwareCoreJni.nativeDispatchAction(
                        fallbackHandle,
                        appId,
                        """{"action_id":"append_entry","inputs":{"date":"2026-12-03","severity":7,"trigger":"bright screens","medication":"Magnesium 400mg","symptom":"Visual aura"}}"""
                    )!!
                )
                assertTrue(dispJson.optBoolean("ok", false))
                val dataEnc = File(vaultDir, "apps/$appId/data.enc")
                assertTrue("Encrypted data.enc must exist on disk", dataEnc.exists() && dataEnc.length() > 32L)
                assertFalse(String(dataEnc.readBytes(), Charsets.ISO_8859_1).contains("bright screens", ignoreCase = true))

                val editJson = JSONObject(
                    SelfwareCoreJni.nativeVoiceCommand(
                        fallbackHandle,
                        "Add a medication checklist and switch the theme to dark violet",
                        appId,
                        null
                    )!!
                )
                assertTrue(editJson.optBoolean("ok", false))
                assertEquals(2, editJson.getJSONObject("bundle").getInt("version"))

                val rbJson = JSONObject(SelfwareCoreJni.nativeRollbackMicroApp(fallbackHandle, appId, 1L)!!)
                assertEquals(1, rbJson.getJSONObject("bundle").getInt("version"))

                val ledgerObj = JSONObject(SelfwareCoreJni.nativePrivacyLedgerJson(fallbackHandle)!!)
                assertEquals(0L, ledgerObj.getJSONObject("ledger").getLong("cloud_bytes_sent"))
                val uidTxAfter = TrafficStats.getUidTxBytes(uid)
                assertTrue(
                    "Expected supported OS UID TX counter before and after test (before=$uidTxBefore, after=$uidTxAfter)",
                    uidTxBefore != TrafficStats.UNSUPPORTED.toLong() &&
                        uidTxAfter != TrafficStats.UNSUPPORTED.toLong() &&
                        uidTxBefore >= 0L &&
                        uidTxAfter >= uidTxBefore
                )
                assertEquals(
                    "Expected zero OS UID TX egress delta during test (before=$uidTxBefore, after=$uidTxAfter)",
                    0L,
                    uidTxAfter - uidTxBefore
                )
            }
        } finally {
            runCatching { client?.close() }
            if (fallbackHandle != 0L) {
                runCatching { SelfwareCoreJni.nativeDestroy(fallbackHandle) }
            }
            runCatching { keystoreManager.deleteVaultKey() }
            tempRoot.deleteRecursively()
        }
    }

    @Test
    fun phiMascotGeometryMoodsAndVisemesValidOnDevice() {
        // Verify mirrored Gaussian ears and golden-spiral quarter-turn decay on Android runtime.
        val (lx, ly) = PhiParametricGeometry.headPoint(0.75, PhiParametricGeometry.EARS_REST)
        val (rx, ry) = PhiParametricGeometry.headPoint(PI - 0.75, PhiParametricGeometry.EARS_REST)
        assertEquals(-lx, rx, 1e-9)
        assertEquals(ly, ry, 1e-9)

        val omega = 5.2 * PhiParametricGeometry.CURL_REST
        val deltaU = PI / (2.0 * omega)
        val s1 = PhiParametricGeometry.tailSample(0.15, PhiParametricGeometry.CURL_REST)
        val s2 = PhiParametricGeometry.tailSample(0.15 + deltaU, PhiParametricGeometry.CURL_REST)
        assertEquals(PhiParametricGeometry.PHI, s1.radius / s2.radius, 1e-9)

        // Verify all 12 canonical moods & all 10 Preston Blair visemes.
        assertEquals(12, PhiMood.entries.size)
        for (mood in PhiMood.entries) {
            assertTrue(mood.spec.statusText.startsWith("Phi · "))
            assertEquals(mood, PhiMood.fromId(mood.spec.id))
        }
        assertEquals(10, PhiViseme.entries.size)
        assertEquals(listOf(PhiViseme.FV, PhiViseme.AI), PhiVisemeMapper.mapWordToVisemes("phi").map { it.viseme })
        assertNotNull(PhiVisemeMapper.mapTextToVisemes("Selfware private migraine tracker").firstOrNull())
    }

    @Test
    fun universalPhonePeripheralsZeroTrustProbeTelemetryAndCodecs() {
        assertTrue(
            "Native libselfware_mobile.so + libselfware_mobile_jni.so must load: ${SelfwareCoreJni.loadError}",
            SelfwareCoreJni.isLoaded
        )
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val periphId = UUID.randomUUID().toString().replace("-", "").take(12)
        val tempRoot = File(context.cacheDir, "selfware-peripherals-e2e-$periphId").apply { mkdirs() }
        val modelsDir = File(tempRoot, "models").apply { mkdirs() }
        val vaultDir = File(tempRoot, "vault").apply { mkdirs() }
        val keystoreManager = StrongBoxKeystoreManager(
            context,
            keyAlias = "design.selfware.substrate.test.hwprobe2.$periphId",
            wrappedKeyFilename = "selfware_test_hwprobe2_$periphId.gcm",
            isolatedWipeOnly = true
        )
        val uid = Process.myUid()
        val uidTxBefore = TrafficStats.getUidTxBytes(uid)
        var fallbackHandle = 0L
        var client: SelfwareSubstrateClient? = null

        try {
            client = try {
                SelfwareSubstrateClient(
                    modelsDir = modelsDir,
                    vaultDir = vaultDir,
                    keystoreManager = keystoreManager,
                    privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY
                )
            } catch (ksErr: Throwable) {
                Log.i(
                    "SelfwareHardwareProbe",
                    "keystore_mode=ephemeral_bench_key (${ksErr.javaClass.simpleName}: ${ksErr.message?.take(140)})"
                )
                val ephemKey = ByteArray(32)
                java.security.SecureRandom().nextBytes(ephemKey)
                fallbackHandle = SelfwareCoreJni.nativeInit(vaultDir.absolutePath, ephemKey, 0.toByte())
                ephemKey.fill(0)
                assertTrue("Fallback nativeInit must succeed", fallbackHandle != 0L)
                null
            }
            if (client != null) {
                // 1. Live Android 12-interface inventory probe synced into Rust policy engine.
                val invSync = client.syncPeripheralInventory(context)
                assertTrue("Expected inventory sync ok=true: $invSync", invSync.optBoolean("ok", false))
                assertEquals(12, invSync.optInt("interfaces_reported", 0))
                assertFalse("Expected unmeasured inventory airgap_verified=false", invSync.optBoolean("airgap_verified", true))

                // 2. Deny-by-default before any user-confirmed grant.
                val telemetryCmd = """{"cmd":"read_system_telemetry"}"""
                val denied = client.executeAuthorizedPeripheralCommand(
                    context = context,
                    appId = "health_tracker",
                    commandJson = telemetryCmd
                )
                assertFalse("Expected ungranted peripheral command denied", denied.optBoolean("ok", true))
                assertEquals("no_active_grant", denied.optString("error"))

                // 3. Grant user-confirmed foreground telemetry access and execute live on device.
                val nowMs = System.currentTimeMillis()
                val grantJson = """{
                    "app_id":"health_tracker",
                    "interface":"system_telemetry",
                    "scope":{"kind":"foreground_session"},
                    "granted_at_ms":$nowMs,
                    "expires_at_ms":null,
                    "allowed_ble_services":[],
                    "allowed_usb_vids":[],
                    "user_confirmed":true
                }"""
                val granted = client.authorizePeripheralGrant(grantJson)
                assertTrue("Expected peripheral grant ok=true: $granted", granted.optBoolean("ok", false))

                val liveTelemetry = client.executeAuthorizedPeripheralCommand(
                    context = context,
                    appId = "health_tracker",
                    commandJson = telemetryCmd
                )
                assertTrue("Expected live telemetry ok=true: $liveTelemetry", liveTelemetry.optBoolean("ok", false))
                assertEquals("system_telemetry", liveTelemetry.optString("interface"))
                assertFalse(liveTelemetry.optBoolean("airgap_verified", true))

                // 4. Pure-Rust BLE GATT 0x2A37 & NFC NDEF 1.0 codecs + prompt recommender via JNI.
                val hr = client.decodeBleCharacteristic("2A37", "0648")
                assertTrue("Expected BLE 0x2A37 decode ok=true: $hr", hr.optBoolean("ok", false))
                assertEquals(72, hr.getJSONObject("decoded").getInt("bpm"))

                val ndef = client.decodeNdef("d1010f5402656e4173706972696e2038316d67")
                assertTrue("Expected NDEF decode ok=true: $ndef", ndef.optBoolean("ok", false))
                assertEquals(
                    "Aspirin 81mg",
                    ndef.getJSONArray("records").getJSONObject(0).getJSONObject("decoded_text").getString("text")
                )

                val recs = client.recommendPeripherals("Pair my BLE heart rate strap and scan NFC medication tags")
                assertTrue("Expected recommendations ok=true: $recs", recs.optBoolean("ok", false))
                assertTrue(recs.getJSONArray("recommendations").length() >= 2)

                // 5. Instant panic kill-switch revokes all grants and blocks subsequent access.
                val killed = client.revokePeripherals(null)
                assertTrue(killed.optBoolean("ok", false))
                assertTrue(killed.optBoolean("panic_kill_switch", false))
                assertTrue(killed.optInt("revoked_count", 0) >= 1)

                val afterKill = client.executeAuthorizedPeripheralCommand(
                    context = context,
                    appId = "health_tracker",
                    commandJson = telemetryCmd
                )
                assertFalse("Expected command denied after panic kill-switch", afterKill.optBoolean("ok", true))

                val audit = client.peripheralAuditJson()
                assertTrue(audit.optBoolean("ok", false))
                assertFalse(audit.optBoolean("airgap_verified", true))
                assertTrue(audit.getJSONArray("audit").length() >= 4)

                // 6. Live on-device peripheral HAL & real Android hardware latency benchmarks.
                val rustBench = client.benchmarkPeripherals(500)
                assertTrue("Expected Rust peripheral benchmark ok=true: $rustBench", rustBench.optBoolean("ok", false))
                assertEquals(10, rustBench.getJSONObject("report").getJSONArray("metrics").length())

                val benchNow = System.currentTimeMillis()
                for (iface in listOf("system_telemetry", "imu_motion", "haptics", "usb_host")) {
                    val g = """{"app_id":"bench_app","interface":"$iface","scope":{"kind":"foreground_session"},"granted_at_ms":$benchNow,"expires_at_ms":null,"allowed_ble_services":[],"allowed_usb_vids":[],"user_confirmed":true}"""
                    assertTrue(client.authorizePeripheralGrant(g).optBoolean("ok", false))
                }

                fun measureMs(runs: Int, block: () -> Unit): Double {
                    block() // warmup
                    val t0 = System.nanoTime()
                    repeat(runs) { block() }
                    return (System.nanoTime() - t0) / 1_000_000.0 / runs
                }

                val probeInventoryMs = measureMs(5) {
                    AndroidPeripheralBridge.probeInventory(context)
                }
                val syncInventoryJniMs = measureMs(5) {
                    client.syncPeripheralInventory(context)
                }
                val telemetryMs = measureMs(10) {
                    client.executeAuthorizedPeripheralCommand(context, "bench_app", telemetryCmd)
                }
                val imuCmd = """{"cmd":"read_imu","include_barometer":true,"include_magnetometer":true}"""
                val imuT0 = System.nanoTime()
                val imuRes = client.executeAuthorizedPeripheralCommand(context, "bench_app", imuCmd)
                val imuFirstSampleMs = (System.nanoTime() - imuT0) / 1_000_000.0
                val hapticCmd = """{"cmd":"trigger_haptic","pattern":"tap","intensity":0.5,"duration_ms":20}"""
                val hapticMs = measureMs(5) {
                    client.executeAuthorizedPeripheralCommand(context, "bench_app", hapticCmd)
                }
                val usbCmd = """{"cmd":"usb_enumerate"}"""
                val usbEnumMs = measureMs(5) {
                    client.executeAuthorizedPeripheralCommand(context, "bench_app", usbCmd)
                }
                val bleDecodeJniUs = measureMs(100) {
                    client.decodeBleCharacteristic("2A37", "0648")
                } * 1_000.0
                val ndefDecodeJniUs = measureMs(100) {
                    client.decodeNdef("d1010f5402656e4173706972696e2038316d67")
                } * 1_000.0
                val jniPolicyGateUs = measureMs(100) {
                    val gate = client.authorizePeripheralCommand("bench_app", telemetryCmd, true, -1)
                    assertTrue(gate.optBoolean("allowed", false))
                } * 1_000.0

                val liveInventory = AndroidPeripheralBridge.probeInventory(context)
                val benchSummary = JSONObject()
                    .put("device_model", Build.MODEL)
                    .put("device_manufacturer", Build.MANUFACTURER)
                    .put("android_sdk", Build.VERSION.SDK_INT)
                    .put("probe_inventory_12_ms", probeInventoryMs)
                    .put("sync_inventory_jni_ms", syncInventoryJniMs)
                    .put("read_system_telemetry_ms", telemetryMs)
                    .put("read_imu_first_sample_ms", imuFirstSampleMs)
                    .put("imu_ok", imuRes.optBoolean("ok", false))
                    .put("trigger_haptic_ms", hapticMs)
                    .put("usb_enumerate_ms", usbEnumMs)
                    .put("ble_decode_jni_us", bleDecodeJniUs)
                    .put("ndef_decode_jni_us", ndefDecodeJniUs)
                    .put("jni_boundary_us", jniPolicyGateUs)
                    .put("rust_hal_benchmark", rustBench.getJSONObject("report"))
                    .put("hardware_inventory", liveInventory)
                Log.i("SelfwarePeripheralsBench", "SELFWARE_PERIPHERALS_BENCH_JSON=$benchSummary")
                client.revokePeripherals(null)
            } else {
                val invJson = AndroidPeripheralBridge.probeInventory(context).toString()
                val invSync = JSONObject(SelfwareCoreJni.nativePeripheralsUpdateInventory(fallbackHandle, invJson)!!)
                assertTrue(invSync.optBoolean("ok", false))
                assertEquals(12, invSync.optInt("interfaces_reported", 0))

                val telemetryCmd = """{"cmd":"read_system_telemetry"}"""
                val denied = JSONObject(SelfwareCoreJni.nativePeripheralsAuthorizeCommand(fallbackHandle, "health_tracker", telemetryCmd, System.currentTimeMillis(), true, -1)!!)
                assertFalse(denied.optBoolean("allowed", true))

                val grantJson = """{"app_id":"health_tracker","interface":"system_telemetry","scope":{"kind":"foreground_session"},"granted_at_ms":${System.currentTimeMillis()},"expires_at_ms":null,"allowed_ble_services":[],"allowed_usb_vids":[],"user_confirmed":true}"""
                assertTrue(JSONObject(SelfwareCoreJni.nativePeripheralsAuthorize(fallbackHandle, grantJson)!!).optBoolean("ok", false))
                assertTrue(JSONObject(SelfwareCoreJni.nativePeripheralsAuthorizeCommand(fallbackHandle, "health_tracker", telemetryCmd, System.currentTimeMillis(), true, -1)!!).optBoolean("allowed", false))

                val hr = JSONObject(SelfwareCoreJni.nativePeripheralsDecodeBleJson("2A37", "0648")!!)
                assertEquals(72, hr.getJSONObject("decoded").getInt("bpm"))
                val ndef = JSONObject(SelfwareCoreJni.nativePeripheralsDecodeNdefJson("d1010f5402656e4173706972696e2038316d67")!!)
                assertEquals("Aspirin 81mg", ndef.getJSONArray("records").getJSONObject(0).getJSONObject("decoded_text").getString("text"))
                val recs = JSONObject(SelfwareCoreJni.nativePeripheralsRecommendJson("Pair my BLE heart rate strap and scan NFC medication tags")!!)
                assertTrue(recs.getJSONArray("recommendations").length() >= 2)
                val killed = JSONObject(SelfwareCoreJni.nativePeripheralsRevoke(fallbackHandle, null)!!)
                assertTrue(killed.optBoolean("panic_kill_switch", false))
                val rustBench = JSONObject(SelfwareCoreJni.nativePeripheralsBenchmarkJson(500)!!)
                assertEquals(10, rustBench.getJSONObject("report").getJSONArray("metrics").length())
            }
            val uidTxAfter = TrafficStats.getUidTxBytes(uid)
            assertTrue(
                "Expected supported OS UID TX counter before and after peripherals test (before=$uidTxBefore, after=$uidTxAfter)",
                uidTxBefore != TrafficStats.UNSUPPORTED.toLong() &&
                    uidTxAfter != TrafficStats.UNSUPPORTED.toLong() &&
                    uidTxBefore >= 0L &&
                    uidTxAfter >= uidTxBefore
            )
            assertEquals(
                "Expected zero OS UID TX egress delta during peripherals test (before=$uidTxBefore, after=$uidTxAfter)",
                0L,
                uidTxAfter - uidTxBefore
            )
        } finally {
            runCatching { client?.close() }
            if (fallbackHandle != 0L) {
                runCatching { SelfwareCoreJni.nativeDestroy(fallbackHandle) }
            }
            runCatching { keystoreManager.deleteVaultKey() }
            tempRoot.deleteRecursively()
        }
    }

    @Test
    fun deviceServiceMapCapabilityAndSttTtsProbe() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val serviceMap = AndroidPeripheralBridge.probeDeviceServiceMap(context)

        assertTrue("Expected non-blank device_id", serviceMap.optString("device_id").isNotBlank())
        val platform = serviceMap.optString("platform")
        assertTrue(
            "Expected android or android_emulator, got '$platform'",
            platform == "android" || platform == "android_emulator"
        )
        assertTrue("Expected non-blank os_version", serviceMap.optString("os_version").isNotBlank())
        assertTrue("Expected total_ram_mb > 0", serviceMap.optLong("total_ram_mb", 0L) > 0L)
        assertTrue("Expected screen_width_px > 0", serviceMap.optInt("screen_width_px", 0) > 0)
        assertTrue("Expected screen_height_px > 0", serviceMap.optInt("screen_height_px", 0) > 0)
        assertTrue("Expected density_dpi > 0", serviceMap.optInt("density_dpi", 0) > 0)
        assertTrue("Expected logical_width > 0", serviceMap.optDouble("logical_width", 0.0) > 0.0)
        assertTrue(
            "Unexpected viewport_class",
            serviceMap.optString("viewport_class") in listOf("compact", "flagship", "foldable", "tablet")
        )
        assertFalse("Expected unmeasured service map airgap_verified=false", serviceMap.optBoolean("airgap_verified", true))

        val interfaces = serviceMap.getJSONArray("interfaces")
        assertEquals(12, interfaces.length())
        for (i in 0 until interfaces.length()) {
            val entry = interfaces.getJSONObject(i)
            assertTrue(entry.optString("interface").isNotBlank())
            assertTrue(entry.optString("status").isNotBlank())
            assertTrue(entry.optString("observed_source").isNotBlank())
            assertNotNull(entry.optJSONArray("mapped_tools"))
        }
        assertNotNull(serviceMap.optJSONArray("saga_specific"))

        // Probe on-device STT, 16 kHz PCM AudioRecord buffer, and offline TTS voices honestly.
        val onDeviceSttAvailable = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            runCatching { SpeechRecognizer.isOnDeviceRecognitionAvailable(context) }.getOrDefault(false)
        } else {
            false
        }
        val pcmMinBufferBytes = runCatching {
            AudioRecord.getMinBufferSize(
                16_000,
                AudioFormat.CHANNEL_IN_MONO,
                AudioFormat.ENCODING_PCM_16BIT
            )
        }.getOrDefault(-1)

        val ttsLatch = CountDownLatch(1)
        val ttsInitOk = AtomicBoolean(false)
        val offlineVoiceCount = AtomicInteger(0)
        val ttsEngineRef = AtomicReference<TextToSpeech?>(null)
        val sampleVoices = JSONArray()

        try {
            InstrumentationRegistry.getInstrumentation().runOnMainSync {
                val engine = TextToSpeech(context.applicationContext) { status ->
                    if (status == TextToSpeech.SUCCESS) {
                        ttsInitOk.set(true)
                        val instance = ttsEngineRef.get()
                        val localVoices = runCatching {
                            instance?.voices?.filter { voice ->
                                !voice.isNetworkConnectionRequired &&
                                    (voice.features == null ||
                                        !voice.features.contains(TextToSpeech.Engine.KEY_FEATURE_NOT_INSTALLED))
                            }.orEmpty()
                        }.getOrDefault(emptyList())
                        offlineVoiceCount.set(localVoices.size)
                        localVoices.take(5).forEach { v -> sampleVoices.put(v.name) }
                    }
                    ttsLatch.countDown()
                }
                ttsEngineRef.set(engine)
            }
            ttsLatch.await(5L, TimeUnit.SECONDS)
        } catch (_: Throwable) {
            // Keep honest status when TextToSpeech binder is unavailable on headless targets.
        } finally {
            runCatching { ttsEngineRef.get()?.shutdown() }
        }

        val voiceProbe = JSONObject()
            .put("on_device_stt_available", onDeviceSttAvailable)
            .put("pcm_16khz_min_buffer_bytes", pcmMinBufferBytes)
            .put("pcm_16khz_supported", pcmMinBufferBytes > 0)
            .put("tts_init_ok", ttsInitOk.get())
            .put("offline_tts_voice_count", offlineVoiceCount.get())
            .put(
                "offline_tts_status",
                if (ttsInitOk.get() && offlineVoiceCount.get() > 0) {
                    "available"
                } else if (ttsInitOk.get()) {
                    "unavailable_no_offline_voices"
                } else {
                    "unavailable_tts_init"
                }
            )
            .put("offline_tts_sample_voices", sampleVoices)
        serviceMap.put("voice_probe", voiceProbe)

        val serialized = serviceMap.toString()
        val chunkSize = 2048
        val chunks = serialized.chunked(chunkSize)
        Log.i("SelfwareDeviceServiceMap", "SELFWARE_ANDROID_MAP_BEGIN len=${serialized.length} chunks=${chunks.size}")
        chunks.forEachIndexed { idx, chunk ->
            Log.i("SelfwareDeviceServiceMap", "SELFWARE_ANDROID_MAP_CHUNK ${idx + 1}/${chunks.size} $chunk")
        }
        Log.i("SelfwareDeviceServiceMap", "SELFWARE_ANDROID_MAP_END")
    }

    @Test
    fun turboQuantKvSwitchingMeasuredHardwareProbeAndCapabilityPrompts() {
        assertTrue(
            "Native libselfware_mobile.so + libselfware_mobile_jni.so must load on arm64-v8a: ${SelfwareCoreJni.loadError}",
            SelfwareCoreJni.isLoaded
        )

        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val tempRoot = File(context.cacheDir, "selfware-turboquant-e2e-${UUID.randomUUID()}").apply { mkdirs() }
        val vaultDir = File(tempRoot, "vault").apply { mkdirs() }
        val ephemKey = ByteArray(32).also { java.security.SecureRandom().nextBytes(it) }
        val handle = SelfwareCoreJni.nativeInit(vaultDir.absolutePath, ephemKey, 0.toByte())
        ephemKey.fill(0)
        assertTrue("nativeInit must succeed", handle != 0L)

        try {
            // 1. Live OS-measured Android hardware probe (/proc/meminfo, perf cores, ISA)
            val probeRaw = requireNotNull(SelfwareCoreJni.nativeProbeDeviceJson(handle))
            val probe = SelfwareJsonParser.parseDeviceProbeReport(probeRaw)
            Log.i(
                "SelfwareTurboQuantProbe",
                "totalMb=${probe.totalRamBytes / (1024 * 1024)} availMb=${probe.availableRamBytes / (1024 * 1024)} " +
                    "source=${probe.ramMeasurementSource} pcores=${probe.perfCpuCores} isa=${probe.cpuIsa} " +
                    "kv=${probe.recommendedKvPrecision} ctx=${probe.recommendedMaxContext}"
            )
            assertTrue("Measured total RAM must be > 0", probe.totalRamBytes > 0L)
            assertTrue("Measured available RAM must be > 0", probe.availableRamBytes > 0L)
            assertTrue(
                "Android probe must measure real /proc/meminfo RAM, got: ${probe.ramMeasurementSource}",
                probe.ramMeasurementSource.contains("meminfo", ignoreCase = true) ||
                    probe.ramMeasurementSource.contains("sysconf", ignoreCase = true)
            )
            assertTrue("Expected positive perfCpuCores", probe.perfCpuCores > 0)

            // 2. Live TurboQuantK3V2 -> RotatedQ4_0 -> Auto switching + invalid rejection
            val setTq = SelfwareJsonParser.parseSetKvPrecisionResponse(
                requireNotNull(SelfwareCoreJni.nativeSetKvPrecisionJson(handle, "turboquant_k3v2"))
            )
            assertTrue("setKvPrecision(turboquant_k3v2) must succeed", setTq.ok)
            assertEquals(design.selfware.substrate.bridge.KvPrecision.TURBOQUANT_K3V2, setTq.kvPrecision)
            assertEquals("turboquant_k3v2", setTq.kvPrecisionCli)
            assertTrue("overrideActive must be true for manual TurboQuant", setTq.overrideActive)
            assertTrue("TurboQuant compression vs F16 must exceed 5.5x", setTq.compressionVsF16 > 5.5)

            val unmeasuredQ4 = SelfwareJsonParser.parseSetKvPrecisionResponse(
                requireNotNull(SelfwareCoreJni.nativeSetKvPrecisionJson(handle, "rotated_q4_0"))
            )
            assertFalse(
                "Cool KV rotated_q4_0 must fail closed before thermal posture is measured",
                unmeasuredQ4.ok
            )
            assertTrue(
                "notifyLifecycleUrgent(NOMINAL) must register measured cool thermal witness",
                SelfwareCoreJni.notifyLifecycleUrgent(
                    handle,
                    design.selfware.substrate.bridge.MobileLifecycleEvent.THERMAL_CHANGE,
                    design.selfware.substrate.bridge.MobileThermalLevel.NOMINAL
                )
            )

            val setQ4 = SelfwareJsonParser.parseSetKvPrecisionResponse(
                requireNotNull(SelfwareCoreJni.nativeSetKvPrecisionJson(handle, "rotated_q4_0"))
            )
            assertTrue("setKvPrecision(rotated_q4_0) must succeed once thermal is measured cool", setQ4.ok)
            assertEquals(design.selfware.substrate.bridge.KvPrecision.ROTATED_Q4_0, setQ4.kvPrecision)
            assertTrue("RotatedQ4_0 compression vs F16 must exceed 3.5x", setQ4.compressionVsF16 > 3.5)

            val setAuto = SelfwareJsonParser.parseSetKvPrecisionResponse(
                requireNotNull(SelfwareCoreJni.nativeSetKvPrecisionJson(handle, "auto"))
            )
            assertTrue("setKvPrecision(auto) must succeed", setAuto.ok)
            assertFalse("overrideActive must be false after auto reset", setAuto.overrideActive)

            val setInvalid = SelfwareJsonParser.parseSetKvPrecisionResponse(
                requireNotNull(SelfwareCoreJni.nativeSetKvPrecisionJson(handle, "nonexistent_quant"))
            )
            assertFalse("Invalid KV precision must return ok=false", setInvalid.ok)

            // 3. Capability-tiered prompt matrix reflects live Android RAM & restrictions
            val promptRaw = requireNotNull(SelfwareCoreJni.nativeBuildCapabilityPromptJson(handle, null, null))
            val budget = SelfwareJsonParser.parseCapabilityPromptBudget(promptRaw)
            Log.i(
                "SelfwareTurboQuantProbe",
                "tier=${budget.tier} maxCtx=${budget.maxContextTokens} maxBuilder=${budget.maxBuilderTokens} " +
                    "widgets=${budget.maxWidgets} kv=${budget.kvPrecision} backend=${budget.computeBackend}"
            )
            assertTrue("Tier must be non-blank", budget.tier.isNotBlank())
            assertTrue("Router prompt must be populated", budget.routerSystemPrompt.length > 40)
            assertTrue("Builder prompt must be populated", budget.builderSystemPrompt.length > 40)
            assertTrue("maxContextTokens must be >= 512", budget.maxContextTokens >= 512)
            assertTrue("maxWidgets must be in 4..32", budget.maxWidgets in 4..32)
            assertEquals(0L, budget.cloudEgressBytes)
        } finally {
            SelfwareCoreJni.nativeDestroy(handle)
            tempRoot.deleteRecursively()
        }
    }
}
