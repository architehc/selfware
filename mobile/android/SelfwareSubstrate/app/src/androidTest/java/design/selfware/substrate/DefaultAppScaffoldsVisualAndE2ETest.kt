package design.selfware.substrate

import android.graphics.Bitmap
import android.net.TrafficStats
import android.os.Process
import android.util.Log
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.Surface
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onRoot
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import design.selfware.substrate.bridge.InferenceMode
import design.selfware.substrate.bridge.KvPrecision
import design.selfware.substrate.bridge.MicroAppBundle
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.RenderedAppState
import design.selfware.substrate.bridge.SelfwareJsonParser
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import design.selfware.substrate.ui.SelfwareColors
import design.selfware.substrate.ui.SelfwareSubstrateTheme
import design.selfware.substrate.ui.SubstrateRenderer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.io.FileOutputStream
import java.util.UUID

/**
 * Live Android Jetpack Compose Visual & E2E validation suite covering all 10 built-in
 * default phone app scaffolds and their 30 composable evolution pathways (`0 B` cloud egress).
 */
@RunWith(AndroidJUnit4::class)
class DefaultAppScaffoldsVisualAndE2ETest {

    @get:Rule
    val composeRule = createComposeRule()

    private fun newLiveClient(tag: String): Pair<SelfwareSubstrateClient, File> {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val suffix = UUID.randomUUID().toString().replace("-", "").take(10)
        val rootDir = File(context.cacheDir, "default_apps_${tag}_$suffix").apply { mkdirs() }
        val modelsDir = File(rootDir, "models").apply { mkdirs() }
        val vaultDir = File(rootDir, "vault").apply { mkdirs() }
        val manager = StrongBoxKeystoreManager(
            context = context,
            keyAlias = "design.selfware.substrate.defaultapps.$tag.$suffix",
            wrappedKeyFilename = "defaultapps_${tag}_$suffix.gcm",
            isolatedWipeOnly = true
        )
        val client = SelfwareSubstrateClient(
            modelsDir = modelsDir,
            vaultDir = vaultDir,
            keystoreManager = manager,
            privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY,
            maxContext = 4096,
            kvPrecision = KvPrecision.Q8_0
        )
        return client to rootDir
    }

    private fun assertRichBitmapAndSave(bitmap: Bitmap, filename: String) {
        assertTrue("$filename width too small: ${bitmap.width}", bitmap.width >= 300)
        assertTrue("$filename height too small: ${bitmap.height}", bitmap.height >= 400)

        val buckets = HashSet<Int>()
        var minLum = 255
        var maxLum = 0
        val stepX = (bitmap.width / 40).coerceAtLeast(1)
        val stepY = (bitmap.height / 40).coerceAtLeast(1)
        var y = 0
        while (y < bitmap.height) {
            var x = 0
            while (x < bitmap.width) {
                val px = bitmap.getPixel(x, y)
                val r = (px shr 16) and 0xFF
                val g = (px shr 8) and 0xFF
                val b = px and 0xFF
                val lum = (r * 299 + g * 587 + b * 114) / 1000
                if (lum < minLum) minLum = lum
                if (lum > maxLum) maxLum = lum
                buckets.add(lum / 16)
                x += stepX
            }
            y += stepY
        }
        assertTrue("$filename appears blank (buckets=${buckets.size})", buckets.size >= 4)
        assertTrue("$filename insufficient contrast (range=${maxLum - minLum})", (maxLum - minLum) >= 40)

        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val outDir = File(context.getExternalFilesDir(null) ?: context.filesDir, "visual_captures")
        outDir.mkdirs()
        val outFile = File(outDir, filename)
        FileOutputStream(outFile).use { fos ->
            bitmap.compress(Bitmap.CompressFormat.PNG, 95, fos)
        }
        assertTrue("Expected PNG saved at ${outFile.absolutePath}", outFile.exists() && outFile.length() > 1024L)
    }

    @Test
    fun all10DefaultAppScaffoldsAnd30PathwaysE2EAndZeroEgress() {
        val uid = Process.myUid()
        val txBefore = TrafficStats.getUidTxBytes(uid)
        val (client, rootDir) = newLiveClient("e2e")
        try {
            client.use { rt ->
                val catalog = rt.listDefaultAppScaffoldsJson()
                assertTrue(catalog.optBoolean("ok"))
                assertEquals(10, catalog.getInt("scaffold_count"))
                assertEquals(30, catalog.getInt("pathway_count"))
                assertEquals(0L, catalog.getLong("cloud_egress_bytes"))

                val scaffolds = catalog.getJSONArray("scaffolds")
                assertEquals(10, scaffolds.length())

                for (i in 0 until scaffolds.length()) {
                    val spec = scaffolds.getJSONObject(i)
                    val scaffoldId = spec.getString("scaffold_id")
                    val pathways = spec.getJSONArray("pathways")
                    assertEquals("$scaffoldId must have 3 pathways", 3, pathways.length())

                    val installed = rt.installDefaultAppScaffoldJson(scaffoldId, seedDemoData = true)
                    assertTrue(installed.optBoolean("ok"))
                    assertEquals(0L, installed.getLong("cloud_egress_bytes"))
                    val v1Bundle = SelfwareJsonParser.parseMicroAppBundle(installed.getJSONObject("bundle").toString())
                    val v1Rendered = SelfwareJsonParser.parseRenderedAppState(installed.getJSONObject("rendered_state").toString())
                    assertEquals(scaffoldId, v1Bundle.appId)
                    assertEquals(1, v1Bundle.version)
                    assertTrue(v1Rendered.collections.isNotEmpty())

                    // Stack all 3 pathways: v1 -> v2 -> v3 -> v4
                    for (pIdx in 0 until pathways.length()) {
                        val pwId = pathways.getJSONObject(pIdx).getString("pathway_id")
                        val evolved = rt.evolveDefaultAppPathwayJson(scaffoldId, pwId)
                        assertTrue("$scaffoldId+$pwId failed: $evolved", evolved.optBoolean("ok"))
                        assertEquals(0L, evolved.getLong("cloud_egress_bytes"))
                        assertEquals((pIdx + 2).toLong(), evolved.getLong("new_version"))
                        assertEquals(pIdx + 1, evolved.getJSONArray("active_pathways").length())
                    }

                    // Rollback cleanly
                    val rolled = rt.rollbackMicroApp(scaffoldId)
                    assertEquals(3, rolled.version)
                }

                // Live SWL guardrail + valid action + offline export on evolved Health app
                val health = rt.installDefaultAppScaffoldJson("default_health_ble", seedDemoData = true)
                val healthExportPw = health.getJSONArray("pathways").getJSONObject(2).getString("pathway_id")
                assertTrue(rt.evolveDefaultAppPathwayJson("default_health_ble", healthExportPw).optBoolean("ok"))

                val badOutcome = runCatching {
                    rt.dispatchAction(
                        appId = "default_health_ble",
                        actionId = "log_vital",
                        inputs = mapOf("day" to "Fri", "systolic" to 999.0, "heart_rate" to 64.0, "temp_c" to 36.7)
                    )
                }
                assertTrue(
                    "BP=999 must be rejected by NumericRange guardrail (got $badOutcome)",
                    badOutcome.isFailure || badOutcome.getOrNull()?.ok == false
                )

                val okLog = rt.dispatchAction(
                    appId = "default_health_ble",
                    actionId = "log_vital",
                    inputs = mapOf("day" to "Fri", "systolic" to 116.0, "heart_rate" to 61.0, "temp_c" to 36.6)
                )
                assertTrue("Valid BP log must succeed: ${okLog.error}", okLog.ok)
                assertEquals(5, okLog.renderedState?.collections?.get("vitals")?.size)

                val exp = rt.dispatchAction(
                    appId = "default_health_ble",
                    actionId = "export_vitals_md",
                    inputs = emptyMap()
                )
                assertTrue("Offline Markdown export must succeed", exp.ok)
                assertNotNull(exp.exportPath)
            }
        } finally {
            rootDir.deleteRecursively()
        }

        val txAfter = TrafficStats.getUidTxBytes(uid)
        assertTrue(
            "Expected supported OS UID TX counter before and after test (before=$txBefore, after=$txAfter)",
            txBefore != TrafficStats.UNSUPPORTED.toLong() &&
                txAfter != TrafficStats.UNSUPPORTED.toLong() &&
                txBefore >= 0L &&
                txAfter >= txBefore
        )
        assertEquals("Expected strict 0 B UID TX network egress", 0L, txAfter - txBefore)
    }

    @Test
    fun visualRenderAndCaptureAll10DefaultAppScaffoldsAndEvolvedPathways() {
        val (client, rootDir) = newLiveClient("visual")
        var currentBundle by mutableStateOf<MicroAppBundle?>(null)
        var currentRendered by mutableStateOf<RenderedAppState?>(null)
        var appState by mutableStateOf<Map<String, String>>(emptyMap())

        composeRule.setContent {
            SelfwareSubstrateTheme(darkTheme = false) {
                Surface(
                    modifier = Modifier.fillMaxSize(),
                    color = SelfwareColors.Canvas
                ) {
                    val b = currentBundle
                    if (b != null) {
                        SubstrateRenderer(
                            bundle = b,
                            renderedState = currentRendered,
                            appState = appState,
                            onStateChanged = { k, v -> appState = appState + (k to v) },
                            onDispatchAction = { _, _, _, _ -> },
                            onVoicePrompt = {},
                            onRollback = {},
                            inferenceMode = InferenceMode.NEURAL_LIVE,
                            computeBackend = "Vulkan/CPU (FunctionGemma 270M ONNX-GQA)",
                            reduceMotion = true
                        )
                    }
                }
            }
        }

        try {
            client.use { rt ->
                val scaffolds = rt.listDefaultAppScaffoldsJson().getJSONArray("scaffolds")
                assertEquals(10, scaffolds.length())

                for (i in 0 until scaffolds.length()) {
                    val spec = scaffolds.getJSONObject(i)
                    val scaffoldId = spec.getString("scaffold_id")
                    val title = spec.getString("title")
                    val pathways = spec.getJSONArray("pathways")

                    // 1. Mount & capture v1 Scaffold
                    val v1Json = rt.installDefaultAppScaffoldJson(scaffoldId, seedDemoData = true)
                    val v1Bundle = SelfwareJsonParser.parseMicroAppBundle(v1Json.getJSONObject("bundle").toString())
                    val v1Rendered = SelfwareJsonParser.parseRenderedAppState(v1Json.getJSONObject("rendered_state").toString())
                    composeRule.runOnIdle {
                        appState = emptyMap()
                        currentBundle = v1Bundle
                        currentRendered = v1Rendered
                    }
                    composeRule.waitForIdle()
                    composeRule.waitUntil(timeoutMillis = 5_000L) {
                        composeRule.onAllNodesWithText(title, substring = true, useUnmergedTree = true)
                            .fetchSemanticsNodes().isNotEmpty()
                    }
                    Log.i("SelfwareVisual", "BS_FRAME_START:${scaffoldId}_v1_scaffold")
                    Thread.sleep(750L)
                    val v1Bitmap = composeRule.onRoot().captureToImage().asAndroidBitmap()
                    assertRichBitmapAndSave(v1Bitmap, "${scaffoldId}_v1_scaffold.png")
                    Log.i("SelfwareVisual", "BS_FRAME_DONE:${scaffoldId}_v1_scaffold:${v1Bitmap.width}x${v1Bitmap.height}")

                    // 2. Evolve across all 3 pathways & capture v4 Evolved state
                    var evolvedBundle = v1Bundle
                    var evolvedRendered = v1Rendered
                    for (pIdx in 0 until pathways.length()) {
                        val pwId = pathways.getJSONObject(pIdx).getString("pathway_id")
                        val evJson = rt.evolveDefaultAppPathwayJson(scaffoldId, pwId)
                        assertTrue(evJson.optBoolean("ok"))
                        evolvedBundle = SelfwareJsonParser.parseMicroAppBundle(evJson.getJSONObject("bundle").toString())
                        evolvedRendered = SelfwareJsonParser.parseRenderedAppState(evJson.getJSONObject("rendered_state").toString())
                    }
                    composeRule.runOnIdle {
                        appState = emptyMap()
                        currentBundle = evolvedBundle
                        currentRendered = evolvedRendered
                    }
                    composeRule.waitForIdle()
                    Log.i("SelfwareVisual", "BS_FRAME_START:${scaffoldId}_v4_evolved")
                    Thread.sleep(750L)
                    val v4Bitmap = composeRule.onRoot().captureToImage().asAndroidBitmap()
                    assertRichBitmapAndSave(v4Bitmap, "${scaffoldId}_v4_evolved.png")
                    Log.i("SelfwareVisual", "BS_FRAME_DONE:${scaffoldId}_v4_evolved:${v4Bitmap.width}x${v4Bitmap.height}")
                }
            }
        } finally {
            rootDir.deleteRecursively()
        }
    }
}
