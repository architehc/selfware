package design.selfware.substrate

import android.Manifest
import android.content.pm.PackageManager
import android.os.Build
import android.os.Looper
import android.os.NetworkOnMainThreadException
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import design.selfware.substrate.bridge.KvPrecision
import design.selfware.substrate.bridge.LedgerSecurityStatus
import design.selfware.substrate.bridge.PrivacyLedger
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.peripherals.AndroidPeripheralBridge
import design.selfware.substrate.ui.EndpointEnablementEvaluator
import design.selfware.substrate.ui.EndpointEnablementStudioState
import design.selfware.substrate.ui.LocalStackHealthReceipt
import design.selfware.substrate.ui.LocalStackHealthStatus
import design.selfware.substrate.ui.LocalStackRuntime
import java.io.BufferedReader
import java.io.InputStreamReader
import java.net.InetAddress
import java.net.ServerSocket
import java.nio.charset.StandardCharsets
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.xmlpull.v1.XmlPullParser

/**
 * v0.9.23 Connected Instrumentation Conformance Suite:
 * 1. `M1` Off-main `/health` probe invoked directly from the Android UI/Main thread (`Dispatchers.Main` /
 *    `runOnMainSync`) against a real local `127.0.0.1` `ServerSocket` reaches `HEALTH_READY` without
 *    `NetworkOnMainThreadException`, recording a non-`"main"` IO worker thread.
 * 2. API 29-30 legacy BLE (`BLUETOOTH`, `BLUETOOTH_ADMIN` with `maxSdkVersion="30"`) + API 31+
 *    `BLUETOOTH_SCAN` (`neverForLocation`) / `BLUETOOTH_CONNECT` packaged manifest & runtime
 *    permission contract under Selfware's zero-location (`0` `ACCESS_FINE_LOCATION`) policy, plus
 *    crash-safe BLE adapter status probing.
 */
@RunWith(AndroidJUnit4::class)
class V0923HealthProbeAndBleContractInstrumentedTest {

    @Test
    fun mainThreadProbeEndpointHealthAsyncReachesHealthReadyOnWorkerThreadWithoutNetworkOnMainThreadException() {
        val server = ServerSocket(0, 8, InetAddress.getByName("127.0.0.1"))
        val port = server.localPort
        val serverExecutor = Executors.newSingleThreadExecutor { r ->
            Thread(r, "sw-loopback-health-server").apply { isDaemon = true }
        }
        val requestPathRef = AtomicReference<String?>(null)
        serverExecutor.execute {
            runCatching {
                server.accept().use { sock ->
                    sock.soTimeout = 3_000
                    val reader = BufferedReader(InputStreamReader(sock.getInputStream(), StandardCharsets.US_ASCII))
                    val reqLine = reader.readLine().orEmpty()
                    requestPathRef.set(reqLine)
                    while (true) {
                        val hdr = reader.readLine() ?: break
                        if (hdr.isEmpty()) break
                    }
                    val bodyBytes = """{"status":"ok","ready":true,"kv_precision":"gsq_q4_0"}"""
                        .toByteArray(StandardCharsets.UTF_8)
                    val headerBytes = (
                        "HTTP/1.1 200 OK\r\n" +
                            "Content-Type: application/json\r\n" +
                            "Content-Length: ${bodyBytes.size}\r\n" +
                            "Connection: close\r\n\r\n"
                        ).toByteArray(StandardCharsets.US_ASCII)
                    sock.getOutputStream().apply {
                        write(headerBytes)
                        write(bodyBytes)
                        flush()
                    }
                }
            }
        }

        val probeWorkerThreadRef = AtomicReference<String?>(null)
        val mainCallerThreadRef = AtomicReference<String?>(null)
        val spawnedStateRef = AtomicReference<EndpointEnablementStudioState?>(null)
        val probeFailureRef = AtomicReference<Throwable?>(null)
        val doneLatch = CountDownLatch(1)

        try {
            val measuredZeroLedger = PrivacyLedger(
                privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY,
                airGapLocked = true,
                cloudBytesSent = 0L,
                lanBytesSent = 0L,
                kvPrecision = KvPrecision.GSQ_Q4_0,
                activeModels = emptyList(),
                cloudBytesMeasured = true,
                lanBytesMeasured = true,
                securityStatus = LedgerSecurityStatus.MEASURED
            )

            InstrumentationRegistry.getInstrumentation().runOnMainSync {
                assertEquals(Looper.getMainLooper().thread, Thread.currentThread())
                mainCallerThreadRef.set(Thread.currentThread().name)

                CoroutineScope(Dispatchers.Main.immediate).launch {
                    try {
                        val probeObs = EndpointEnablementEvaluator.probeEndpointHealthAsync(
                            bindHost = "127.0.0.1",
                            port = port,
                            connectTimeoutMs = 2_000,
                            readTimeoutMs = 2_000,
                            ioDispatcher = Dispatchers.IO,
                            isMainThread = {
                                val curr = Thread.currentThread()
                                probeWorkerThreadRef.set(curr.name)
                                curr === Looper.getMainLooper().thread
                            }
                        )
                        val receipt: LocalStackHealthReceipt? = EndpointEnablementEvaluator.probeLiveLocalStackHealth(
                            runtime = LocalStackRuntime.IN_PROCESS_RUST,
                            bindHost = "127.0.0.1",
                            client = null,
                            httpProber = { _, _ -> probeObs },
                            ledgerOverride = measuredZeroLedger
                        )
                        val nextState = EndpointEnablementEvaluator.spawnLocalStack(
                            current = EndpointEnablementStudioState(
                                airGapHardLock = true,
                                selectedRuntime = LocalStackRuntime.IN_PROCESS_RUST
                            ),
                            healthReceipt = receipt,
                            measuredLedger = measuredZeroLedger
                        )
                        spawnedStateRef.set(nextState)
                    } catch (err: Throwable) {
                        probeFailureRef.set(err)
                    } finally {
                        doneLatch.countDown()
                    }
                }
            }

            assertTrue("Timed out awaiting off-main /health probe callback", doneLatch.await(5, TimeUnit.SECONDS))
            val failure = probeFailureRef.get()
            assertFalse(
                "Main-thread launch must NEVER throw NetworkOnMainThreadException: $failure",
                failure is NetworkOnMainThreadException
            )
            assertNull("Unexpected failure during main-thread probeEndpointHealthAsync: $failure", failure)

            assertEquals("main", mainCallerThreadRef.get())
            val workerName = probeWorkerThreadRef.get()
            assertNotNull("Expected IO worker thread name to be recorded", workerName)
            assertNotEquals("HTTP /health socket I/O must NOT run on Android main thread", "main", workerName)
            assertTrue(requestPathRef.get().orEmpty().startsWith("GET /health "))

            val spawned = spawnedStateRef.get()
            assertNotNull(spawned)
            assertEquals(LocalStackHealthStatus.HEALTH_READY, spawned!!.stackHealthStatus)
            assertTrue(spawned.kvFourBitConfirmed)
            assertNotNull(spawned.lastVerifiedSpawnReceipt)
        } finally {
            runCatching { server.close() }
            serverExecutor.shutdownNow()
        }
    }

    @Test
    fun packagedManifestDeclaresApi29To30LegacyAndApi31BlePermissionsUnderZeroLocationContractAndAdapterCheckIsCrashSafe() {
        val ctx = InstrumentationRegistry.getInstrumentation().targetContext
        val pkgInfo = ctx.packageManager.getPackageInfo(ctx.packageName, PackageManager.GET_PERMISSIONS)
        val requestedPerms = pkgInfo.requestedPermissions?.toSet().orEmpty()

        // Zero-location privacy contract: ACCESS_FINE_LOCATION and ACCESS_COARSE_LOCATION are strictly absent
        assertFalse(Manifest.permission.ACCESS_FINE_LOCATION in requestedPerms)
        assertFalse(Manifest.permission.ACCESS_COARSE_LOCATION in requestedPerms)

        if (Build.VERSION.SDK_INT <= Build.VERSION_CODES.R) {
            assertTrue("API 29-30 must expose legacy BLUETOOTH permission", Manifest.permission.BLUETOOTH in requestedPerms)
            assertTrue(
                "API 29-30 must expose legacy BLUETOOTH_ADMIN permission",
                Manifest.permission.BLUETOOTH_ADMIN in requestedPerms
            )
        } else {
            assertTrue("API 31+ must expose BLUETOOTH_SCAN", "android.permission.BLUETOOTH_SCAN" in requestedPerms)
            assertTrue("API 31+ must expose BLUETOOTH_CONNECT", "android.permission.BLUETOOTH_CONNECT" in requestedPerms)
        }

        // Also inspect packaged binary AndroidManifest.xml in the APK so API 29-30 maxSdkVersion="30" entries
        // are verified directly even when running on an API 31-35 emulator/device.
        val manifestDeclaredPerms = mutableSetOf<String>()
        ctx.assets.openXmlResourceParser("AndroidManifest.xml").use { parser ->
            val androidNs = "http://schemas.android.com/apk/res/android"
            var event = parser.eventType
            while (event != XmlPullParser.END_DOCUMENT) {
                if (event == XmlPullParser.START_TAG && parser.name == "uses-permission") {
                    val permName = parser.getAttributeValue(androidNs, "name")
                    if (!permName.isNullOrBlank()) {
                        manifestDeclaredPerms += permName
                    }
                }
                event = parser.next()
            }
        }
        assertTrue(Manifest.permission.BLUETOOTH in manifestDeclaredPerms)
        assertTrue(Manifest.permission.BLUETOOTH_ADMIN in manifestDeclaredPerms)
        assertTrue("android.permission.BLUETOOTH_SCAN" in manifestDeclaredPerms)
        assertTrue("android.permission.BLUETOOTH_CONNECT" in manifestDeclaredPerms)
        assertFalse(Manifest.permission.ACCESS_FINE_LOCATION in manifestDeclaredPerms)
        assertFalse(Manifest.permission.ACCESS_COARSE_LOCATION in manifestDeclaredPerms)

        // Verify requiredBleRuntimePermissions contract across API 29, 30, and 31+ and crash-safe BLE adapter check
        assertTrue(AndroidPeripheralBridge.requiredBleRuntimePermissions(sdkInt = 29).isEmpty())
        assertTrue(AndroidPeripheralBridge.requiredBleRuntimePermissions(sdkInt = 30).isEmpty())
        assertEquals(
            listOf("android.permission.BLUETOOTH_SCAN", "android.permission.BLUETOOTH_CONNECT"),
            AndroidPeripheralBridge.requiredBleRuntimePermissions(sdkInt = 31)
        )

        val bleJson: JSONObject = AndroidPeripheralBridge.scanBleOnce(
            context = ctx,
            serviceUuids = listOf("0000180d-0000-1000-8000-00805f9b34fb"),
            timeoutMs = 250L
        )
        assertEquals("ble_gatt", bleJson.optString("interface"))
        assertTrue(bleJson.has("ok"))
    }
}
