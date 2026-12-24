package design.selfware.substrate

import android.net.TrafficStats
import android.os.Build
import android.os.Bundle
import android.os.Process
import android.util.Log
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.SelfwareCoreJni
import design.selfware.substrate.bridge.SelfwareJsonParser
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import design.selfware.substrate.peripherals.AndroidPeripheralBridge
import design.selfware.substrate.voice.VoiceGuideManager
import design.selfware.substrate.voice.VoiceResponseMode
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.security.SecureRandom
import java.util.UUID
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

/**
 * Non-Compose Android layered verification test (DTO parsing, offline TTS WAV synthesis,
 * JNI text/integration/E2E core lifecycle, peripheral HAL benchmark, energy telemetry,
 * model preflight feasibility, and TrafficStats 0 B egress check).
 *
 * Intentionally uses `@RunWith(AndroidJUnit4::class)` with ZERO Compose rules or imports
 * so Android 17 (API 37) execution runs cleanly without Compose synchronization hangs.
 */
@RunWith(AndroidJUnit4::class)
class SelfwareNeuralBenchmarkTest {

    @Test
    fun selfwareJsonParserEnforcesEnergyAndModelBenchmarkContracts() {
        val telemetryJson = JSONObject(
            """
            {
              "battery_percent": -1,
              "is_charging": true,
              "charging_source": "usb",
              "battery_temp_c": 31.5,
              "thermal_status": "nominal",
              "thermal_measured": true,
              "current_now_ua": -240000,
              "charge_counter_uah": 4100000,
              "energy_counter_nwh": 15200000,
              "voltage_mv": 4120,
              "energy_measurement_note": "External charger connected (is_charging=true, source=usb)",
              "mem_available_mb": 4210,
              "cloud_egress_bytes": 999
            }
            """.trimIndent()
        )
        val snap = SelfwareJsonParser.parseEnergyThermalSnapshot(telemetryJson)
        assertNull("Negative battery_percent must map to null", snap.batteryPercent)
        assertEquals(true, snap.isCharging)
        assertEquals("usb", snap.chargingSource)
        assertEquals("nominal", snap.thermalStatus)
        assertEquals(true, snap.thermalMeasured)
        assertEquals(-240000L, snap.currentNowUa)
        assertEquals(4100000L, snap.chargeCounterUah)
        assertEquals(15200000L, snap.energyCounterNwh)
        assertEquals(4120, snap.voltageMv)
        assertEquals(4210L, snap.availableRamMb)
        assertEquals(0L, snap.cloudEgressBytes)

        val measuredJson = """
            {
              "ok": true,
              "record": {
                "model_id": "functiongemma-270m-it",
                "size_bytes": 286162144,
                "device_model": "Seeker",
                "platform": "android",
                "status": "measured",
                "prefill_tps": 10.99,
                "decode_tps": 3.25,
                "peak_rss_mb": 941,
                "cloud_egress_bytes": 512,
                "compute_backend": "vulkan-gpu",
                "kv_precision": "RotatedQ4_0"
              }
            }
        """.trimIndent()
        val measured = SelfwareJsonParser.parseModelBenchmarkRecord(measuredJson)
        assertEquals("measured", measured.status)
        assertEquals(10.99, measured.prefillTps ?: 0.0, 0.001)
        assertEquals(3.25, measured.decodeTps ?: 0.0, 0.001)
        assertEquals(941L, measured.peakRssMb)
        assertEquals(0L, measured.cloudEgressBytes)

        for (nonMeasured in listOf("oom_preflight_refused", "unsupported")) {
            val refusedJson = """
                {
                  "model_id": "ternary-bonsai-2.5-27b-ptq1",
                  "size_bytes": 5993834848,
                  "device_model": "Seeker",
                  "platform": "android",
                  "status": "$nonMeasured",
                  "prefill_tps": 88.8,
                  "decode_tps": 22.2,
                  "cloud_egress_bytes": 4096,
                  "refusal_reason": "Required RAM exceeds available memory"
                }
            """.trimIndent()
            val parsed = SelfwareJsonParser.parseModelBenchmarkRecord(refusedJson)
            assertEquals(nonMeasured, parsed.status)
            assertNull("$nonMeasured must force prefillTps null", parsed.prefillTps)
            assertNull("$nonMeasured must force decodeTps null", parsed.decodeTps)
            assertEquals(0L, parsed.cloudEgressBytes)
            assertTrue(!parsed.refusalReason.isNullOrBlank())
        }
    }

    @Test
    fun layeredNativeAudioPerformanceIntegrationAndZeroEgressChecks() {
        System.setProperty("http.keepAlive", "false")
        assertTrue(
            "Native libselfware_mobile.so + libselfware_mobile_jni.so must load: ${SelfwareCoreJni.loadError}",
            SelfwareCoreJni.isLoaded
        )

        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val context = instrumentation.targetContext
        val heartbeatExec = Executors.newSingleThreadScheduledExecutor()
        val heartbeatFuture = heartbeatExec.scheduleAtFixedRate({
            runCatching {
                val bundle = Bundle().apply {
                    putString("stream", "SELFWARE_LAYERED_HEARTBEAT\n")
                }
                instrumentation.sendStatus(2, bundle)
            }
        }, 20L, 20L, TimeUnit.SECONDS)

        val tempRoot = File(context.cacheDir, "selfware-layered-${UUID.randomUUID()}").apply { mkdirs() }
        val modelsDir = File(tempRoot, "models").apply { mkdirs() }
        val vaultDir = File(tempRoot, "vault").apply { mkdirs() }
        val wavFile = File(tempRoot, "offline_tts_verify.wav")

        val uid = Process.myUid()
        val txBefore = TrafficStats.getUidTxBytes(uid)

        var voiceManager: VoiceGuideManager? = null
        var fallbackHandle = 0L
        var client: SelfwareSubstrateClient? = null

        var keystore: StrongBoxKeystoreManager? = null
        try {
            // 1. Audio Layer: Offline TTS WAV verification (honest unavailable_no_offline_voices when 0)
            instrumentation.runOnMainSync {
                voiceManager = VoiceGuideManager(context) { }
            }
            val vm = requireNotNull(voiceManager)
            val deadline = System.currentTimeMillis() + 6_000L
            while (System.currentTimeMillis() < deadline) {
                if (vm.capabilityDiagnostics.value.ttsStatus != "initializing") {
                    break
                }
                Thread.sleep(100L)
            }
            val diag = vm.capabilityDiagnostics.value
            val ttsWavVerified: Boolean
            val ttsWavBytes: Long
            val offlineTtsStatus: String
            if (diag.offlineTtsVoiceCount > 0 && diag.ttsStatus == "ready_offline") {
                val ok = vm.verifyOfflineTtsToFile(wavFile, "Phi ready.", 6_000L)
                ttsWavBytes = if (wavFile.exists()) wavFile.length() else 0L
                ttsWavVerified = ok && ttsWavBytes > 44L
                offlineTtsStatus = if (ttsWavVerified) "available_wav_verified" else "tts_synthesis_failed"
                if (ok) {
                    assertTrue("Expected offline TTS WAV > 44 bytes, got $ttsWavBytes", ttsWavBytes > 44L)
                }
            } else {
                ttsWavVerified = vm.verifyOfflineTtsToFile(wavFile, "Phi ready.", 500L)
                assertFalse("verifyOfflineTtsToFile must return false with 0 offline voices", ttsWavVerified)
                ttsWavBytes = 0L
                offlineTtsStatus = if (diag.offlineTtsVoiceCount == 0) {
                    "unavailable_no_offline_voices"
                } else {
                    diag.ttsStatus
                }
            }

            // 2. Text Layer: F5 VoiceResponseMode budget shaping parity check
            val shapedBg = VoiceGuideManager.shapeReplyForMode(
                "Building your encrypted migraine tracker now. Wait for completion. Extra details omitted.",
                VoiceResponseMode.BackgroundProgress(12)
            )
            assertTrue(shapedBg.split(Regex("\\s+")).filter { it.isNotBlank() }.size <= 12)
            val explicitRead = "Read the full report aloud."
            assertTrue(VoiceGuideManager.isExplicitUserReadRequest(explicitRead))

            // 3. Integration & Core E2E Lifecycle via JNI (StrongBox or ephemeral bench fallback)
            val benchKeyId = UUID.randomUUID().toString().replace("-", "").take(12)
            val benchKeystore = StrongBoxKeystoreManager(
                context,
                keyAlias = "design.selfware.substrate.test.bench.$benchKeyId",
                wrappedKeyFilename = "selfware_test_bench_$benchKeyId.gcm",
                isolatedWipeOnly = true
            )
            keystore = benchKeystore
            var keystoreMode = "hardware_keystore"
            client = try {
                SelfwareSubstrateClient(
                    modelsDir = modelsDir,
                    vaultDir = vaultDir,
                    keystoreManager = benchKeystore,
                    privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY
                )
            } catch (ksErr: Throwable) {
                keystoreMode = "ephemeral_bench_key (${ksErr.javaClass.simpleName}: ${ksErr.message?.take(140)})"
                Log.i("SelfwareLayeredBench", "keystore_mode=$keystoreMode")
                val ephem = ByteArray(32)
                SecureRandom().nextBytes(ephem)
                fallbackHandle = SelfwareCoreJni.nativeInit(vaultDir.absolutePath, ephem, 0.toByte())
                ephem.fill(0)
                assertTrue("Fallback nativeInit must succeed", fallbackHandle != 0L)
                null
            }

            val probeRaw: String
            val voiceV1Raw: String
            val v1AppId: String
            val dispatchRaw: String
            val v2Raw: String
            val rollbackRaw: String
            val cloudBytesSent: Long
            val periphBenchJson: JSONObject
            val energyRecJson: JSONObject
            val preflightRecords = JSONArray()

            val telEnv = AndroidPeripheralBridge.readSystemTelemetry(context)
            val telPayload = telEnv.optJSONObject("payload") ?: JSONObject()
            val liveThermalStatus = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                runCatching {
                    (context.getSystemService(android.content.Context.POWER_SERVICE) as? android.os.PowerManager)
                        ?.currentThermalStatus ?: -1
                }.getOrDefault(-1)
            } else {
                -1
            }
            if (liveThermalStatus >= 0) {
                telPayload.put("thermal_measured", true)
            }
            val telPayloadStr = telPayload.toString()
            val platformStr = AndroidPeripheralBridge.detectAndroidPlatform(
                fingerprint = Build.FINGERPRINT ?: "",
                hardware = Build.HARDWARE ?: "",
                product = Build.PRODUCT ?: "",
                model = Build.MODEL ?: ""
            )
            val totalRamMb = telPayload.optLong("total_ram_mb", 0L)
            val availRamMb = telPayload.optLong("mem_available_mb", telPayload.optLong("available_ram_mb", 0L))

            if (client != null) {
                val probe = client.probeDevice()
                assertTrue(probe.recommendedMaxContext > 0)
                probeRaw = probe.deviceTier

                val v1 = client.voiceCommand(
                    "Become a private migraine tracker with pain slider 1 to 10",
                    null
                ) { true }
                assertTrue("Expected v1 voiceCommand ok=true", v1.ok)
                val bundle = requireNotNull(v1.bundle)
                assertEquals(1, bundle.version)
                v1AppId = bundle.appId
                voiceV1Raw = bundle.name

                val disp = client.dispatchAction(
                    appId = v1AppId,
                    actionId = "append_entry",
                    inputs = mapOf("date" to "2026-12-06", "severity" to 7, "trigger" to "bright screens")
                )
                assertTrue("Expected dispatchAction ok=true", disp.ok)
                dispatchRaw = disp.renderedState.recordCounts["daily_logs"].toString()

                val dataEnc = File(vaultDir, "apps/$v1AppId/data.enc")
                assertTrue("data.enc must exist", dataEnc.exists() && dataEnc.length() > 32L)
                val cipherText = String(dataEnc.readBytes(), Charsets.ISO_8859_1)
                assertFalse(cipherText.contains("bright screens", ignoreCase = true))

                val v2 = client.voiceCommand("Add a medication checklist", v1AppId) { true }
                assertTrue("Expected v2 morph ok=true", v2.ok)
                assertEquals(2, requireNotNull(v2.bundle).version)
                v2Raw = "v2"

                val rolled = client.rollbackMicroApp(v1AppId, 1L)
                assertEquals(1, rolled.version)
                rollbackRaw = "v1"

                periphBenchJson = client.benchmarkPeripherals(500)
                assertTrue(periphBenchJson.optBoolean("ok", false))
                energyRecJson = client.recordEnergySnapshot(telPayloadStr)
                assertTrue(energyRecJson.optBoolean("ok", false))

                for (modelId in listOf("functiongemma-270m-it", "lfm3-1.7b-gsq-1gb", "ternary-bonsai-2.5-27b-ptq1")) {
                    val req = JSONObject()
                        .put("model_id", modelId)
                        .put("device_model", Build.MODEL ?: "Android")
                        .put("platform", platformStr)
                        .put("total_ram_mb", totalRamMb)
                        .put("available_ram_mb", availRamMb)
                        .put("context_len", 4096)
                        .put("pre_energy", telPayload)
                    val resp = client.benchmarkModel(req.toString())
                    assertTrue(resp.optBoolean("ok", false))
                    val parsedRec = SelfwareJsonParser.parseModelBenchmarkRecord(resp.toString())
                    assertEquals(0L, parsedRec.cloudEgressBytes)
                    if (parsedRec.status != "measured") {
                        assertNull(parsedRec.prefillTps)
                        assertNull(parsedRec.decodeTps)
                    }
                    preflightRecords.put(resp.getJSONObject("record"))
                }
                cloudBytesSent = client.privacyLedger().cloudBytesSent
            } else {
                val pJson = JSONObject(SelfwareCoreJni.nativeProbeDeviceJson(fallbackHandle)!!)
                probeRaw = pJson.optString("device_tier")
                val v1Json = JSONObject(
                    SelfwareCoreJni.nativeVoiceCommand(
                        fallbackHandle,
                        "Become a private migraine tracker with pain slider 1 to 10",
                        null,
                        null
                    )!!
                )
                assertTrue(v1Json.optBoolean("ok", false))
                val bundleObj = v1Json.getJSONObject("bundle")
                v1AppId = bundleObj.optString("id")
                voiceV1Raw = bundleObj.optString("title")

                val dispJson = JSONObject(
                    SelfwareCoreJni.nativeDispatchAction(
                        fallbackHandle,
                        v1AppId,
                        """{"action_id":"append_entry","inputs":{"date":"2026-12-06","severity":7,"trigger":"bright screens"}}"""
                    )!!
                )
                assertTrue(dispJson.optBoolean("ok", false))
                dispatchRaw = "dispatched"

                val dataEnc = File(vaultDir, "apps/$v1AppId/data.enc")
                assertTrue("data.enc must exist", dataEnc.exists() && dataEnc.length() > 32L)
                assertFalse(String(dataEnc.readBytes(), Charsets.ISO_8859_1).contains("bright screens", ignoreCase = true))

                val v2Json = JSONObject(
                    SelfwareCoreJni.nativeVoiceCommand(fallbackHandle, "Add a medication checklist", v1AppId, null)!!
                )
                assertTrue(v2Json.optBoolean("ok", false))
                v2Raw = "v2"

                val rbJson = JSONObject(SelfwareCoreJni.nativeRollbackMicroApp(fallbackHandle, v1AppId, 1L)!!)
                assertTrue(rbJson.optBoolean("ok", false))
                rollbackRaw = "v1"

                periphBenchJson = JSONObject(SelfwareCoreJni.nativePeripheralsBenchmarkJson(500)!!)
                assertTrue(periphBenchJson.optBoolean("ok", false))
                energyRecJson = JSONObject(SelfwareCoreJni.nativeRecordEnergySnapshot(fallbackHandle, telPayloadStr)!!)
                assertTrue(energyRecJson.optBoolean("ok", false))

                for (modelId in listOf("functiongemma-270m-it", "lfm3-1.7b-gsq-1gb", "ternary-bonsai-2.5-27b-ptq1")) {
                    val req = JSONObject()
                        .put("model_id", modelId)
                        .put("device_model", Build.MODEL ?: "Android")
                        .put("platform", platformStr)
                        .put("total_ram_mb", totalRamMb)
                        .put("available_ram_mb", availRamMb)
                        .put("context_len", 4096)
                        .put("pre_energy", telPayload)
                    val resp = JSONObject(SelfwareCoreJni.nativeBenchmarkModelJson(fallbackHandle, req.toString())!!)
                    assertTrue(resp.optBoolean("ok", false))
                    val parsedRec = SelfwareJsonParser.parseModelBenchmarkRecord(resp.toString())
                    assertEquals(0L, parsedRec.cloudEgressBytes)
                    if (parsedRec.status != "measured") {
                        assertNull(parsedRec.prefillTps)
                        assertNull(parsedRec.decodeTps)
                    }
                    preflightRecords.put(resp.getJSONObject("record"))
                }
                val ledgerObj = JSONObject(SelfwareCoreJni.nativePrivacyLedgerJson(fallbackHandle)!!)
                cloudBytesSent = ledgerObj.optJSONObject("ledger")?.optLong("cloud_bytes_sent", 0L) ?: 0L
            }

            assertEquals(0L, cloudBytesSent)
            val txAfter = TrafficStats.getUidTxBytes(uid)
            assertTrue(
                "Expected supported OS UID TX counter before and after benchmark (before=$txBefore, after=$txAfter)",
                txBefore != TrafficStats.UNSUPPORTED.toLong() &&
                    txAfter != TrafficStats.UNSUPPORTED.toLong() &&
                    txBefore >= 0L &&
                    txAfter >= txBefore
            )
            val txDelta = txAfter - txBefore
            assertEquals(
                "Expected zero OS UID TX delta (before=$txBefore, after=$txAfter)",
                0L,
                txDelta
            )

            val out = JSONObject()
                .put("device_model", Build.MODEL)
                .put("device_manufacturer", Build.MANUFACTURER)
                .put("android_sdk", Build.VERSION.SDK_INT)
                .put("platform", platformStr)
                .put("keystore_mode", keystoreMode)
                .put("device_tier", probeRaw)
                .put("v1_title", voiceV1Raw)
                .put("dispatch", dispatchRaw)
                .put("morph", "$v2Raw->$rollbackRaw")
                .put("offline_tts_voice_count", diag.offlineTtsVoiceCount)
                .put("offline_tts_status", offlineTtsStatus)
                .put("offline_tts_wav_verified", ttsWavVerified)
                .put("offline_tts_wav_bytes", ttsWavBytes)
                .put("on_device_stt_available", diag.isOnDeviceRecognitionAvailable)
                .put("telemetry", telPayload)
                .put("peripheral_hal_metrics", periphBenchJson.getJSONObject("report").getJSONArray("metrics").length())
                .put("preflight_records", preflightRecords)
                .put("cloud_egress_bytes", cloudBytesSent)
                .put("os_uid_tx_delta_bytes", txDelta)

            val serialized = out.toString()
            val chunks = serialized.chunked(2048)
            Log.i("SelfwareLayeredBench", "SELFWARE_LAYERED_BENCH_BEGIN len=${serialized.length} chunks=${chunks.size}")
            chunks.forEachIndexed { idx, chunk ->
                Log.i("SelfwareLayeredBench", "SELFWARE_LAYERED_BENCH_CHUNK ${idx + 1}/${chunks.size} $chunk")
            }
            Log.i("SelfwareLayeredBench", "SELFWARE_LAYERED_BENCH_END chunks=${chunks.size}")
            assertNotNull(serialized)
        } finally {
            heartbeatFuture.cancel(true)
            heartbeatExec.shutdownNow()
            runCatching { voiceManager?.shutdown() }
            runCatching { client?.close() }
            if (fallbackHandle != 0L) {
                runCatching { SelfwareCoreJni.nativeDestroy(fallbackHandle) }
            }
            runCatching { keystore?.deleteVaultKey() }
            tempRoot.deleteRecursively()
        }
    }
}
