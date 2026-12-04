package design.selfware.substrate

import android.net.TrafficStats
import android.os.Process
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.SelfwareCoreJni
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import design.selfware.substrate.ui.PhiMood
import design.selfware.substrate.ui.PhiParametricGeometry
import design.selfware.substrate.ui.PhiViseme
import design.selfware.substrate.ui.PhiVisemeMapper
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.util.UUID
import kotlin.math.PI

@RunWith(AndroidJUnit4::class)
class SelfwareSubstrateInstrumentedTest {

    @get:Rule
    val composeTestRule = createAndroidComposeRule<MainActivity>()

    @Test
    fun rustJniEndToEndVoiceMorphActionRollbackAndZeroEgress() {
        assertTrue(
            "Native libselfware_mobile.so + libselfware_mobile_jni.so must load on arm64-v8a: ${SelfwareCoreJni.loadError}",
            SelfwareCoreJni.isLoaded
        )

        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val tempRoot = File(context.cacheDir, "selfware-substrate-e2e-${UUID.randomUUID()}").apply { mkdirs() }
        val modelsDir = File(tempRoot, "models").apply { mkdirs() }
        val vaultDir = File(tempRoot, "vault").apply { mkdirs() }
        val keystoreManager = StrongBoxKeystoreManager(context)

        try {
            SelfwareSubstrateClient(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreManager = keystoreManager,
                privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY
            ).use { client ->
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

                // 5. Strict zero cloud egress verification via Rust PrivacyLedger + Android OS TrafficStats.
                val ledger = client.privacyLedger()
                assertEquals(0L, ledger.cloudBytesSent)
                assertTrue("Expected Air-Gap hard lock active", ledger.airGapLocked)

                val uidTxBytes = TrafficStats.getUidTxBytes(Process.myUid())
                assertTrue(
                    "Expected zero OS UID TX egress (0 or TrafficStats.UNSUPPORTED -1), got $uidTxBytes",
                    uidTxBytes == TrafficStats.UNSUPPORTED.toLong() || uidTxBytes <= 0L
                )
            }
        } finally {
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
    fun mainActivityLaunchesWithAnimatedPhiWithoutCrash() {
        // Verify Hero animated Phi the Fox + mood status pill + Voice Morph Canvas render cleanly.
        waitUntilContentDescriptionDisplayed("Phi the Fox", substring = true)
        waitUntilTextDisplayed("Phi · ", substring = true)
        composeTestRule
            .onNodeWithText("Speak to become any app.")
            .performScrollTo()
            .assertIsDisplayed()

        // Verify Privacy Ledger tab renders compact Guard Phi with Privacy Shield without crash.
        // PhiMascot runs a continuous infinite transition, so waitUntil gives Compose up to 5s
        // to complete the tab-switch recomposition & layout pass before strictly asserting display.
        composeTestRule.onNodeWithText("Privacy").performClick()
        waitUntilTextDisplayed("Phi · Guarding")

        // Return to Canvas tab cleanly.
        composeTestRule.onNodeWithText("Canvas").performClick()
        waitUntilContentDescriptionDisplayed("Phi the Fox", substring = true)
    }

    private fun waitUntilTextDisplayed(
        text: String,
        substring: Boolean = false,
        timeoutMillis: Long = 5_000L
    ) {
        composeTestRule.waitUntil(timeoutMillis = timeoutMillis) {
            runCatching {
                composeTestRule
                    .onNodeWithText(text, substring = substring)
                    .assertIsDisplayed()
                true
            }.getOrDefault(false)
        }
        composeTestRule
            .onNodeWithText(text, substring = substring)
            .assertIsDisplayed()
    }

    private fun waitUntilContentDescriptionDisplayed(
        description: String,
        substring: Boolean = false,
        timeoutMillis: Long = 5_000L
    ) {
        composeTestRule.waitUntil(timeoutMillis = timeoutMillis) {
            runCatching {
                composeTestRule
                    .onNodeWithContentDescription(description, substring = substring)
                    .assertIsDisplayed()
                true
            }.getOrDefault(false)
        }
        composeTestRule
            .onNodeWithContentDescription(description, substring = substring)
            .assertIsDisplayed()
    }
}
