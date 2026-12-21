package design.selfware.substrate

import android.os.SystemClock
import android.view.View
import android.view.ViewGroup
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.DeviceConfigurationOverride
import androidx.compose.ui.test.ForcedSize
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipe
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.DpRect
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import androidx.core.graphics.Insets
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import design.selfware.substrate.bridge.AppLayoutTemplate
import design.selfware.substrate.bridge.DeviceCompatibilityMetrics
import design.selfware.substrate.bridge.DevicePromptPreview
import design.selfware.substrate.bridge.HexColor
import design.selfware.substrate.bridge.InferenceMode
import design.selfware.substrate.bridge.InterfaceToggleEntry
import design.selfware.substrate.bridge.KvPrecision
import design.selfware.substrate.bridge.LoadedModelsReport
import design.selfware.substrate.bridge.MascotExpressionState
import design.selfware.substrate.bridge.MedGemmaResidencyTier
import design.selfware.substrate.bridge.MicroAppBundle
import design.selfware.substrate.bridge.ModelCompatibilityEntry
import design.selfware.substrate.bridge.ModelCompatibilityReport
import design.selfware.substrate.bridge.ModelCompatibilityStatus
import design.selfware.substrate.bridge.PrivacyLedger
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.VerifiedModelEntry
import design.selfware.substrate.bridge.RenderedAppState
import design.selfware.substrate.bridge.ResponsiveColumns
import design.selfware.substrate.bridge.ResponsiveSpan
import design.selfware.substrate.bridge.SelfwareCoreJni
import design.selfware.substrate.bridge.SelfwareJsonParser
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import design.selfware.substrate.bridge.TabItem
import design.selfware.substrate.bridge.UiChartPoint
import design.selfware.substrate.bridge.UiListItem
import design.selfware.substrate.bridge.UiNode
import design.selfware.substrate.bridge.UiNodeKind
import design.selfware.substrate.bridge.ViewportClass
import design.selfware.substrate.ui.FloatingPhiOrbController
import design.selfware.substrate.ui.FloatingPhiOrbOverlay
import design.selfware.substrate.ui.HonestStatusBadge
import design.selfware.substrate.ui.HonestStatusLevel
import design.selfware.substrate.ui.LocalViewportMetrics
import design.selfware.substrate.ui.ModelManagerScreen
import design.selfware.substrate.ui.MorphTypeSheetContent
import design.selfware.substrate.ui.OrbActivityState
import design.selfware.substrate.ui.OrbEdge
import design.selfware.substrate.ui.OrbSheet
import design.selfware.substrate.ui.OrbSnapGeometry
import design.selfware.substrate.ui.PhiMood
import design.selfware.substrate.ui.PhiViseme
import design.selfware.substrate.ui.PrivacyLedgerScreen
import design.selfware.substrate.ui.RadialCommandAction
import design.selfware.substrate.ui.SafeAreaInsets
import design.selfware.substrate.ui.SelfwareColors
import design.selfware.substrate.ui.SelfwarePalette
import design.selfware.substrate.ui.SelfwareSubstrateTheme
import design.selfware.substrate.ui.SubstrateRenderer
import design.selfware.substrate.ui.ViewportMetrics
import design.selfware.substrate.ui.contrastContentColor
import design.selfware.substrate.ui.orbRingColor
import design.selfware.substrate.ui.packGridRows
import design.selfware.substrate.ui.resolveGridColumns
import design.selfware.substrate.ui.resolveNodeSpan
import design.selfware.substrate.ui.resolveSpec
import design.selfware.substrate.ui.shouldStackHStack
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.util.UUID
import kotlin.math.abs
import kotlin.math.hypot
import kotlin.math.roundToInt

/**
 * Milestone E2E-3 (`File A`): Opaque-Box Jetpack Compose & JNI End-to-End Test Suite.
 *
 * Covers all Android-mapped test IDs from `e2e_spec_miner_1/handoff.md` (Tiers 1–4, excluding
 * M4 store-screenshot asset gates `T1-F11-*`, `T3-14`, `T4-07`) plus the Architectural Light + Dark
 * ("Less Phi") palette contract on `emulator-5554`.
 */
@RunWith(AndroidJUnit4::class)
class E2ESubstrateComposeTest {

    @get:Rule
    val composeRule = createEmptyComposeRule()

    // MARK: - Isolated Sandbox & Geometry Helpers

    private val sandboxKeystoresByVaultPath = java.util.concurrent.ConcurrentHashMap<String, StrongBoxKeystoreManager>()

    private data class SandboxEnv(
        val rootDir: File,
        val modelsDir: File,
        val vaultDir: File,
        val client: SelfwareSubstrateClient,
        val keystore: StrongBoxKeystoreManager? = null,
        val onCleanup: (() -> Unit)? = null
    ) : AutoCloseable {
        override fun close() {
            runCatching { client.close() }
            runCatching { onCleanup?.invoke() }
            runCatching { keystore?.deleteVaultKey() }
            rootDir.deleteRecursively()
        }
    }

    private fun openSandboxClient(label: String): SandboxEnv {
        assertTrue(
            "Native libselfware_mobile.so + libselfware_mobile_jni.so must load on arm64-v8a: ${SelfwareCoreJni.loadError}",
            SelfwareCoreJni.isLoaded
        )
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val sandboxId = UUID.randomUUID().toString().replace("-", "").take(12)
        val rootDir = File(context.cacheDir, "selfware-e2e-$label-$sandboxId").apply { mkdirs() }
        val modelsDir = File(rootDir, "models").apply { mkdirs() }
        val vaultDir = File(rootDir, "vault").apply { mkdirs() }
        val keystore = StrongBoxKeystoreManager(
            context,
            keyAlias = "design.selfware.substrate.test.e2e.$sandboxId",
            wrappedKeyFilename = "selfware_test_e2e_$sandboxId.gcm",
            isolatedWipeOnly = true
        )
        sandboxKeystoresByVaultPath[vaultDir.absolutePath] = keystore
        val client = SelfwareSubstrateClient(
            modelsDir = modelsDir,
            vaultDir = vaultDir,
            keystoreManager = keystore,
            privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY
        )
        return SandboxEnv(
            rootDir = rootDir,
            modelsDir = modelsDir,
            vaultDir = vaultDir,
            client = client,
            keystore = keystore,
            onCleanup = { sandboxKeystoresByVaultPath.remove(vaultDir.absolutePath) }
        )
    }

    private fun seedBundleInSandbox(
        vaultDir: File,
        prompt: String,
        bundleJson: String
    ): MicroAppBundle {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val existingKeystore = sandboxKeystoresByVaultPath[vaultDir.absolutePath]
        val ephemeralKeystore = if (existingKeystore == null) {
            val seedId = UUID.randomUUID().toString().replace("-", "").take(12)
            StrongBoxKeystoreManager(
                context,
                keyAlias = "design.selfware.substrate.test.seed.$seedId",
                wrappedKeyFilename = "selfware_test_seed_$seedId.gcm",
                isolatedWipeOnly = true
            )
        } else {
            null
        }
        val activeKeystore = existingKeystore ?: ephemeralKeystore!!
        val provisioned = activeKeystore.loadOrCreateVaultKey32()
        val handle = try {
            SelfwareCoreJni.nativeInit(
                vaultDir = vaultDir.absolutePath,
                deviceKey32 = provisioned.key32,
                privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY.wireValue
            )
        } finally {
            provisioned.zeroize()
            if (ephemeralKeystore != null) {
                runCatching { ephemeralKeystore.deleteVaultKey() }
            }
        }
        check(handle != 0L) { "nativeInit failed while seeding bundle" }
        try {
            val raw = SelfwareCoreJni.nativeBuildOrEditMicroApp(
                handle = handle,
                promptUtf8 = prompt,
                targetAppIdUtf8 = null,
                neuralBundleJsonUtf8 = bundleJson,
                callback = null
            ) ?: error("nativeBuildOrEditMicroApp returned null")
            return SelfwareJsonParser.parseMicroAppBundle(raw)
        } finally {
            SelfwareCoreJni.nativeDestroy(handle)
        }
    }

    private fun launchHostedCompose(
        edgeToEdge: Boolean = false,
        content: @Composable () -> Unit,
        block: (ComponentActivity) -> Unit
    ) {
        ActivityScenario.launch(ComponentActivity::class.java).use { scenario ->
            lateinit var activityRef: ComponentActivity
            scenario.onActivity { activity ->
                activityRef = activity
                if (edgeToEdge) {
                    WindowCompat.setDecorFitsSystemWindows(activity.window, false)
                }
                activity.setContent(content = content)
            }
            composeRule.waitForIdle()
            block(activityRef)
        }
    }

    private fun dispatchImeInset(targetView: View, imeBottomPx: Int) {
        val rootView = targetView.rootView
        val base = ViewCompat.getRootWindowInsets(rootView) ?: WindowInsetsCompat.CONSUMED
        val updated = WindowInsetsCompat.Builder(base)
            .setInsets(WindowInsetsCompat.Type.ime(), Insets.of(0, 0, 0, imeBottomPx))
            .build()
        ViewCompat.dispatchApplyWindowInsets(rootView, updated)
    }

    private fun waitUntilTagAbsent(tag: String, timeoutMs: Long = 8_000L) {
        composeRule.waitUntil(timeoutMillis = timeoutMs) {
            composeRule.onAllNodesWithTag(tag).fetchSemanticsNodes().isEmpty()
        }
    }

    /**
     * Waits for out-of-process IME (`LatinIME`) inset animations and sheet transitions to settle
     * before injecting the real touch click on `"Run local voice morph command"`, then awaits
     * sheet dismissal (`sheet_morph_type` absent within 8s).
     */
    private fun submitMorphCommandAndWaitForDismiss() {
        composeRule.waitForIdle()
        val startMs = SystemClock.uptimeMillis()
        var lastStableBounds: Rect? = null
        var stableSinceMs = 0L
        var stableChecks = 0
        composeRule.waitUntil(timeoutMillis = 5_000L) {
            val node = composeRule
                .onAllNodesWithContentDescription("Run local voice morph command")
                .fetchSemanticsNodes()
                .firstOrNull()
            if (node == null) {
                lastStableBounds = null
                stableSinceMs = 0L
                stableChecks = 0
                return@waitUntil false
            }
            val bounds = node.boundsInRoot
            if (bounds.isEmpty || bounds.width <= 0f || bounds.height <= 0f) {
                lastStableBounds = null
                stableSinceMs = 0L
                stableChecks = 0
                return@waitUntil false
            }
            val nowMs = SystemClock.uptimeMillis()
            val prev = lastStableBounds
            if (prev == null ||
                abs(bounds.left - prev.left) > 0.5f ||
                abs(bounds.top - prev.top) > 0.5f ||
                abs(bounds.right - prev.right) > 0.5f ||
                abs(bounds.bottom - prev.bottom) > 0.5f
            ) {
                lastStableBounds = bounds
                stableSinceMs = nowMs
                stableChecks = 1
                false
            } else {
                stableChecks += 1
                nowMs - startMs >= 750L && nowMs - stableSinceMs >= 200L && stableChecks >= 3
            }
        }
        composeRule.waitForIdle()
        composeRule.onNodeWithContentDescription("Run local voice morph command").performClick()
        waitUntilTagAbsent("sheet_morph_type")
    }

    /**
     * Converts pixel `boundsInRoot` from `fetchSemanticsNode()` into logical `DpRect` using the
     * `LocalDensity` captured **inside** `DeviceConfigurationOverride.ForcedSize`.
     */
    private fun SemanticsNodeInteraction.boundsInRootDp(insideDensity: Density): DpRect {
        val px = fetchSemanticsNode().boundsInRoot
        return with(insideDensity) {
            DpRect(
                left = px.left.toDp(),
                top = px.top.toDp(),
                right = px.right.toDp(),
                bottom = px.bottom.toDp()
            )
        }
    }

    private fun SemanticsNodeInteraction.touchBoundsInRootDp(insideDensity: Density): DpRect {
        val px = fetchSemanticsNode().touchBoundsInRoot
        return with(insideDensity) {
            DpRect(
                left = px.left.toDp(),
                top = px.top.toDp(),
                right = px.right.toDp(),
                bottom = px.bottom.toDp()
            )
        }
    }

    private fun quantToleranceDp(insideDensity: Density): Float =
        kotlin.math.max(0.5f, 0.6f / insideDensity.density)

    private fun rectsOverlap(a: DpRect, b: DpRect, tolerance: Dp = 0.5.dp): Boolean =
        a.left < b.right - tolerance &&
            a.right > b.left + tolerance &&
            a.top < b.bottom - tolerance &&
            a.bottom > b.top + tolerance

    private fun circlesOverlap(a: DpRect, b: DpRect, toleranceDp: Float = 0.5f): Boolean {
        val ax = (a.left.value + a.right.value) * 0.5f
        val ay = (a.top.value + a.bottom.value) * 0.5f
        val bx = (b.left.value + b.right.value) * 0.5f
        val by = (b.top.value + b.bottom.value) * 0.5f
        val ar = a.width.value * 0.5f
        val br = b.width.value * 0.5f
        return hypot(ax - bx, ay - by) < (ar + br - toleranceDp)
    }

    private fun assertZeroFixedChrome() {
        assertEquals(0, composeRule.onAllNodesWithText("Canvas").fetchSemanticsNodes().size)
        assertEquals(0, composeRule.onAllNodesWithText("Privacy").fetchSemanticsNodes().size)
        assertEquals(0, composeRule.onAllNodesWithText("Models").fetchSemanticsNodes().size)
        assertEquals(0, composeRule.onAllNodesWithText("Ask Phi").fetchSemanticsNodes().size)
        assertEquals(
            0,
            composeRule.onAllNodesWithText("Speak or type to morph this app...").fetchSemanticsNodes().size
        )
    }

    private fun assertRingOverlayGeometryAndNonOverlap(
        viewportW: Dp,
        viewportH: Dp,
        safeArea: SafeAreaInsets,
        insideDensity: Density,
        label: String
    ) {
        val sa = safeArea.sanitized()
        val orbBounds = composeRule.onNodeWithTag("floating_phi_orb").boundsInRootDp(insideDensity)
        assertTrue("Orb left clipped on $label: $orbBounds", orbBounds.left.value >= sa.leading - 0.5f)
        assertTrue("Orb right clipped on $label: $orbBounds", orbBounds.right.value <= viewportW.value - sa.trailing + 0.5f)
        assertTrue("Orb top clipped on $label: $orbBounds", orbBounds.top.value >= sa.top - 0.5f)
        assertTrue("Orb bottom clipped on $label: $orbBounds", orbBounds.bottom.value <= viewportH.value - sa.bottom + 0.5f)

        val minTargetDp = (48f - quantToleranceDp(insideDensity)).dp
        val minTargetPx = kotlin.math.floor(48f * insideDensity.density)
        composeRule.onNodeWithTag("radial_ring_overlay").assertIsDisplayed()
        val targetRects = RadialCommandAction.entries.map { action ->
            val node = composeRule.onNodeWithTag("radial_action_${action.wireId}")
            node.assertIsDisplayed()
            composeRule.onNodeWithContentDescription(action.label).assertIsDisplayed()
            val pxBounds = node.fetchSemanticsNode().boundsInRoot
            val rect = node.boundsInRootDp(insideDensity)
            assertTrue(
                "Target ${action.wireId} width < 48dp (quantized) on $label: $rect (${pxBounds.width}px < ${minTargetPx}px)",
                rect.width >= minTargetDp && pxBounds.width >= minTargetPx
            )
            assertTrue(
                "Target ${action.wireId} height < 48dp (quantized) on $label: $rect (${pxBounds.height}px < ${minTargetPx}px)",
                rect.height >= minTargetDp && pxBounds.height >= minTargetPx
            )
            assertTrue("Target ${action.wireId} left < safe on $label: $rect", rect.left.value >= sa.leading - 0.5f)
            assertTrue("Target ${action.wireId} right > safe on $label: $rect", rect.right.value <= viewportW.value - sa.trailing + 0.5f)
            assertTrue("Target ${action.wireId} top < safe on $label: $rect", rect.top.value >= sa.top - 0.5f)
            assertTrue("Target ${action.wireId} bottom > safe on $label: $rect", rect.bottom.value <= viewportH.value - sa.bottom + 0.5f)
            assertFalse("Target ${action.wireId} overlapped orb on $label", circlesOverlap(rect, orbBounds))
            action to rect
        }

        for (i in targetRects.indices) {
            for (j in (i + 1) until targetRects.size) {
                val (a1, r1) = targetRects[i]
                val (a2, r2) = targetRects[j]
                assertFalse(
                    "Targets ${a1.wireId} and ${a2.wireId} overlapped on $label: $r1 vs $r2",
                    circlesOverlap(r1, r2)
                )
            }
        }

        val captionRects = RadialCommandAction.entries.map { action ->
            val capNode = composeRule.onNodeWithTag("radial_caption_${action.wireId}")
            capNode.assertIsDisplayed()
            val cRect = capNode.boundsInRootDp(insideDensity)
            assertTrue("Caption ${action.wireId} left < safe on $label: $cRect", cRect.left.value >= sa.leading - 0.5f)
            assertTrue("Caption ${action.wireId} right > safe on $label: $cRect", cRect.right.value <= viewportW.value - sa.trailing + 0.5f)
            assertTrue("Caption ${action.wireId} top < safe on $label: $cRect", cRect.top.value >= sa.top - 0.5f)
            assertTrue("Caption ${action.wireId} bottom > safe on $label: $cRect", cRect.bottom.value <= viewportH.value - sa.bottom + 0.5f)
            assertFalse("Caption ${action.wireId} overlapped orb on $label: $cRect vs $orbBounds", rectsOverlap(cRect, orbBounds))
            for ((btnAction, btnRect) in targetRects) {
                assertFalse(
                    "Caption ${action.wireId} overlapped button ${btnAction.wireId} on $label: $cRect vs $btnRect",
                    rectsOverlap(cRect, btnRect)
                )
            }
            action to cRect
        }

        for (i in captionRects.indices) {
            for (j in (i + 1) until captionRects.size) {
                val (c1, r1) = captionRects[i]
                val (c2, r2) = captionRects[j]
                assertFalse(
                    "Captions ${c1.wireId} and ${c2.wireId} overlapped on $label: $r1 vs $r2",
                    rectsOverlap(r1, r2)
                )
            }
        }
    }

    private fun waitUntilNodeWithText(
        text: String,
        substring: Boolean = false,
        timeoutMs: Long = 8_000L
    ) {
        composeRule.waitUntil(timeoutMillis = timeoutMs) {
            runCatching {
                if (substring) {
                    composeRule.onAllNodesWithText(text, substring = true).onFirst().assertIsDisplayed()
                } else {
                    composeRule.onNodeWithText(text, substring = false).assertIsDisplayed()
                }
                true
            }.getOrDefault(false)
        }
    }

    private fun waitUntilNodeWithTag(tag: String, timeoutMs: Long = 8_000L) {
        composeRule.waitUntil(timeoutMillis = timeoutMs) {
            runCatching {
                composeRule.onNodeWithTag(tag).assertIsDisplayed()
                true
            }.getOrDefault(false)
        }
    }

    private fun waitUntilNodeWithDescription(
        desc: String,
        substring: Boolean = false,
        timeoutMs: Long = 8_000L
    ) {
        composeRule.waitUntil(timeoutMillis = timeoutMs) {
            runCatching {
                composeRule.onNodeWithContentDescription(desc, substring = substring).assertIsDisplayed()
                true
            }.getOrDefault(false)
        }
    }

    // MARK: - 1. Fullscreen Zero-Chrome & Safe Area (F-01, F-02, T2-F01-01..05)

    @Test
    fun t1F0102_04_05_and_t1F0204_mainActivityEdgeToEdgeZeroChromeAndWindowInsets() {
        val targetContext = InstrumentationRegistry.getInstrumentation().targetContext
        val pomodoroVaultDir = File(targetContext.noBackupFilesDir, "vault/apps/focus_pomodoro_coach")
        pomodoroVaultDir.deleteRecursively()
        try {
            ActivityScenario.launch(MainActivity::class.java).use { scenario ->
                composeRule.waitUntil(timeoutMillis = 12_000L) {
                    var ready = false
                    scenario.onActivity { activity ->
                        ready = activity.isSubstrateClientReadyForTest()
                    }
                    ready
                }
                waitUntilNodeWithDescription("Phi the Fox", substring = true)
                waitUntilNodeWithTag("floating_phi_orb")
                composeRule.onNodeWithText("Speak to become any app.").performScrollTo().assertIsDisplayed()
                assertZeroFixedChrome()

                // Verify enableEdgeToEdge() + WindowInsets clearance on live MainActivity.
                var decorWidth = 0
                var decorHeight = 0
                var contentWidth = 0
                var contentHeight = 0
                var safeTopDp = 0f
                var safeBottomDp = 0f
                var safeLeftDp = 0f
                var safeRightDp = 0f
                var activityDensity = 1f

                scenario.onActivity { activity ->
                    val decor = activity.window.decorView
                    val content = activity.findViewById<ViewGroup>(android.R.id.content)
                    decorWidth = decor.width
                    decorHeight = decor.height
                    contentWidth = content.width
                    contentHeight = content.height
                    activityDensity = activity.resources.displayMetrics.density
                    val insets = ViewCompat.getRootWindowInsets(decor)
                    val bars = insets?.getInsetsIgnoringVisibility(
                        WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout()
                    )
                    if (bars != null) {
                        safeTopDp = bars.top / activityDensity
                        safeBottomDp = bars.bottom / activityDensity
                        safeLeftDp = bars.left / activityDensity
                        safeRightDp = bars.right / activityDensity
                    }
                }

                assertTrue("Decor width must be > 0", decorWidth > 0)
                assertTrue("Decor height must be > 0", decorHeight > 0)
                // Edge-to-edge: android.R.id.content fills the full decor window height & width without top/bottom chrome framing.
                assertEquals("Content must span full decor width edge-to-edge", decorWidth, contentWidth)
                assertEquals("Content must span full decor height edge-to-edge", decorHeight, contentHeight)

                val rootWidthDp = contentWidth / activityDensity
                val rootHeightDp = contentHeight / activityDensity
                val orbBounds = composeRule.onNodeWithTag("floating_phi_orb").getUnclippedBoundsInRoot()
                assertTrue("Live MainActivity orb top < safeTop ($safeTopDp): $orbBounds", orbBounds.top.value >= safeTopDp - 0.5f)
                assertTrue("Live MainActivity orb bottom > safeBottom ($safeBottomDp): $orbBounds", orbBounds.bottom.value <= rootHeightDp - safeBottomDp + 0.5f)
                assertTrue("Live MainActivity orb left < safeLeft ($safeLeftDp): $orbBounds", orbBounds.left.value >= safeLeftDp - 0.5f)
                assertTrue("Live MainActivity orb right > safeRight ($safeRightDp): $orbBounds", orbBounds.right.value <= rootWidthDp - safeRightDp + 0.5f)

                // T2-F04-05 on live MainActivity: tapping Undo when no app/snapshot exists shows honest status non-destructively.
                composeRule.onNodeWithTag("floating_phi_orb").performClick()
                waitUntilNodeWithTag("radial_ring_overlay")
                composeRule.onNodeWithTag("radial_action_undo").performClick()
                composeRule.waitUntil(timeoutMillis = 8_000L) {
                    composeRule.onAllNodesWithText("No earlier snapshot to undo.").fetchSemanticsNodes().isNotEmpty()
                }
                composeRule.onNodeWithText("No earlier snapshot to undo.").performScrollTo().assertIsDisplayed()

                // T1-F01-04: Activate a micro-app via quick chip on live MainActivity -> fullscreen renders without fixed chrome.
                composeRule.onNodeWithText("\"Become a Pomodoro focus timer\"").performScrollTo().performClick()
                waitUntilNodeWithText("v1", timeoutMs = 10_000L)
                composeRule.onNodeWithTag("floating_phi_orb").assertIsDisplayed()
                assertZeroFixedChrome()

                // Return to Hero canvas via Switch App -> "New Morph Canvas" so vault/activity state remains clean.
                composeRule.onNodeWithTag("floating_phi_orb").performClick()
                waitUntilNodeWithTag("radial_ring_overlay")
                composeRule.onNodeWithTag("radial_action_switch_app").performClick()
                waitUntilNodeWithTag("sheet_switch_app")
                runCatching { composeRule.onNodeWithText("New Morph Canvas").performScrollTo() }
                composeRule.onNodeWithText("New Morph Canvas").performClick()
                waitUntilNodeWithText("Speak to become any app.")
            }
        } finally {
            pomodoroVaultDir.deleteRecursively()
        }
    }

    @Test
    fun t1F0205_t2F0201_02_landscapeZeroAndExtremeAsymmetricSafeAreaClearance() {
        val configs = listOf(
            // T1-F02-05: Landscape 874x402 with leading/trailing cutouts + bottom home bar
            Triple("T1-F02-05 landscape", 874.dp to 402.dp, SafeAreaInsets(top = 0f, bottom = 21f, leading = 59f, trailing = 59f)),
            // T2-F02-01: Zero safe-area insets
            Triple("T2-F02-01 zero insets", 412.dp to 915.dp, SafeAreaInsets(0f, 0f, 0f, 0f)),
            // T2-F02-02: Extreme asymmetric cutout insets
            Triple("T2-F02-02 asymmetric", 412.dp to 915.dp, SafeAreaInsets(top = 64f, bottom = 40f, leading = 59f, trailing = 16f)),
            // T1-F02-04: Android cutout + gesture bar
            Triple("T1-F02-04 cutout+gesture", 412.dp to 915.dp, SafeAreaInsets(top = 48f, bottom = 24f, leading = 0f, trailing = 0f))
        )

        var idxState by mutableIntStateOf(0)
        var insideDensity = Density(1f)
        var latestCtrl: FloatingPhiOrbController? = null

        val bundle = MicroAppBundle(
            appId = "safe-area-grid",
            name = "Safe Area Grid",
            version = 1,
            summary = "Inset geometry verification",
            layoutTemplate = AppLayoutTemplate.DASHBOARD_GRID,
            ui = UiNode(
                id = "sa_grid",
                kind = UiNodeKind.Grid,
                gridColumns = ResponsiveColumns(1, 2, 3, 4),
                children = listOf(
                    UiNode(id = "sa_m1", kind = UiNodeKind.Metric, title = "Alpha", value = "42", unit = "ms"),
                    UiNode(id = "sa_m2", kind = UiNodeKind.Metric, title = "Beta", value = "99", unit = "%")
                )
            )
        )

        launchHostedCompose(
            content = {
                val (label, size, sa) = configs[idxState]
                key(idxState, label) {
                    DeviceConfigurationOverride(DeviceConfigurationOverride.ForcedSize(DpSize(size.first, size.second))) {
                        insideDensity = LocalDensity.current
                        SelfwareSubstrateTheme(darkTheme = true) {
                            BoxWithConstraints(
                                modifier = Modifier
                                    .fillMaxSize()
                                    .background(SelfwareColors.Canvas)
                            ) {
                                val vp = ViewportMetrics(maxWidth.value, maxHeight.value, sa)
                                val ctrl = remember { FloatingPhiOrbController(vp) }
                                latestCtrl = ctrl
                                CompositionLocalProvider(LocalViewportMetrics provides vp) {
                                    Box(modifier = Modifier.fillMaxSize()) {
                                        SubstrateRenderer(
                                            bundle = bundle,
                                            appState = emptyMap(),
                                            onStateChanged = { _, _ -> },
                                            onDispatchAction = { _, _, _, _ -> },
                                            onVoicePrompt = {},
                                            onRollback = {},
                                            reduceMotion = true,
                                            viewportMetrics = vp,
                                            modifier = Modifier.fillMaxSize()
                                        )
                                        FloatingPhiOrbOverlay(
                                            controller = ctrl,
                                            phiMood = PhiMood.IDLE,
                                            phiViseme = PhiViseme.REST,
                                            isListening = false,
                                            audioLevel = 0f,
                                            audioBands = emptyList(),
                                            streamingTokenCount = 0,
                                            reduceMotion = true,
                                            thermalThrottled = false,
                                            accentColor = SelfwareColors.Accent,
                                            apps = listOf(bundle),
                                            activeApp = bundle,
                                            canUndo = false,
                                            onToggleVoice = {},
                                            onUndo = {},
                                            onSelectApp = {},
                                            onNewMorph = {},
                                            morphSheetContent = { Text("Morph") },
                                            privacySheetContent = { Text("Privacy") },
                                            modelsSheetContent = { Text("Models") },
                                            modifier = Modifier.fillMaxSize()
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            }
        ) {
            for (i in configs.indices) {
                composeRule.runOnUiThread { idxState = i }
                composeRule.waitForIdle()
                val (label, size, sa) = configs[i]
                val (w, h) = size

                // Grid items stay strictly clear of leading/trailing/top safe insets.
                for (itemId in listOf("sa_m1", "sa_m2")) {
                    val r = composeRule.onNodeWithTag("substrate_grid_item_$itemId").boundsInRootDp(insideDensity)
                    assertTrue("Item $itemId left breached safe leading on $label: $r", r.left.value >= sa.leading - 0.5f)
                    assertTrue("Item $itemId right breached safe trailing on $label: $r", r.right.value <= w.value - sa.trailing + 0.5f)
                    assertTrue("Item $itemId top breached safe top on $label: $r", r.top.value >= sa.top - 0.5f)
                }

                // Trailing edge radial ring check
                composeRule.onNodeWithTag("floating_phi_orb").performClick()
                composeRule.waitForIdle()
                assertRingOverlayGeometryAndNonOverlap(w, h, sa, insideDensity, "$label trailing")
                composeRule.onNodeWithTag("radial_ring_scrim").performClick()
                composeRule.waitForIdle()

                // Snap to leading edge and verify leading cutout clearance too
                val ctrl = requireNotNull(latestCtrl)
                composeRule.runOnUiThread {
                    ctrl.onDragStart()
                    ctrl.onDragBy(-w.value, 0f)
                    ctrl.onDragEnd()
                }
                composeRule.waitForIdle()
                assertEquals(OrbEdge.LEADING, ctrl.position.edge)
                composeRule.onNodeWithTag("floating_phi_orb").performClick()
                composeRule.waitForIdle()
                assertRingOverlayGeometryAndNonOverlap(w, h, sa, insideDensity, "$label leading")
            }
        }
    }

    @Test
    fun t2F0101_02_03_04_05_oversizedTitleRapidToggleCompactScrollComposerAndCorruptJson() {
        // T2-F01-05: Corrupt JSON fails closed with typed exception without crashing runtime.
        for (badJson in listOf("", "{not-json", """{"app_id":"x","name":"No UI"}""", """{"app_id":"x","ui":{"id":"r","type":"UnknownWidget"}}""")) {
            val res = runCatching { SelfwareJsonParser.parseMicroAppBundle(badJson) }
            assertTrue("Expected failure on corrupt JSON: $badJson", res.isFailure)
        }

        // T2-F01-01, T2-F01-02, T2-F01-03, T2-F01-04 in compact 320x640 viewport.
        val longTitle = "Sovereign Private Encrypted Field Telemetry & Multi-Sensor Diagnostic Studio " +
            "Operating Completely Offline Without Any Cloud Connectivity Whatsoever v9"
        assertTrue(longTitle.length > 120)

        fun makeApp(id: String, title: String) = MicroAppBundle(
            appId = id,
            name = title,
            version = 1,
            summary = "Compact viewport stress bundle",
            ui = UiNode(
                id = "v_$id",
                kind = UiNodeKind.VStack,
                children = (1..8).map { idx ->
                    UiNode(id = "${id}_card_$idx", kind = UiNodeKind.Metric, title = "Metric $idx", value = "${idx * 10}")
                } + listOf(
                    UiNode(id = "${id}_bottom_btn", kind = UiNodeKind.Button, title = "Bottom Action $id", action = "act")
                )
            )
        )

        val appA = makeApp("app-a", longTitle)
        val appB = makeApp("app-b", "Secondary Studio")
        var active by mutableStateOf<MicroAppBundle?>(appA)
        var typedPrompt by mutableStateOf("")
        var submittedPrompt by mutableStateOf("")
        var insideDensity = Density(1f)
        var ctrlRef: FloatingPhiOrbController? = null
        var morphSheetView: View? = null

        launchHostedCompose(
            edgeToEdge = true,
            content = {
                DeviceConfigurationOverride(DeviceConfigurationOverride.ForcedSize(DpSize(320.dp, 640.dp))) {
                    insideDensity = LocalDensity.current
                    SelfwareSubstrateTheme(darkTheme = false) {
                        val vp = ViewportMetrics(320f, 640f, SafeAreaInsets(top = 24f, bottom = 16f))
                        val ctrl = remember { FloatingPhiOrbController(vp) }
                        ctrlRef = ctrl
                        val focusRequester = remember { FocusRequester() }
                        CompositionLocalProvider(LocalViewportMetrics provides vp) {
                            Box(
                                modifier = Modifier
                                    .fillMaxSize()
                                    .background(SelfwareColors.Canvas)
                            ) {
                                val current = active
                                if (current != null) {
                                    SubstrateRenderer(
                                        bundle = current,
                                        appState = emptyMap(),
                                        onStateChanged = { _, _ -> },
                                        onDispatchAction = { _, _, _, _ -> },
                                        onVoicePrompt = {},
                                        onRollback = {},
                                        reduceMotion = true,
                                        viewportMetrics = vp,
                                        modifier = Modifier.fillMaxSize()
                                    )
                                } else {
                                    Text("Hero Fallback Stage")
                                }
                                FloatingPhiOrbOverlay(
                                    controller = ctrl,
                                    phiMood = PhiMood.IDLE,
                                    phiViseme = PhiViseme.REST,
                                    isListening = false,
                                    audioLevel = 0f,
                                    audioBands = emptyList(),
                                    streamingTokenCount = 0,
                                    reduceMotion = true,
                                    thermalThrottled = false,
                                    accentColor = SelfwareColors.Accent,
                                    apps = listOf(appA, appB),
                                    activeApp = current,
                                    canUndo = false,
                                    onToggleVoice = {},
                                    onUndo = {},
                                    onSelectApp = { active = it },
                                    onNewMorph = { active = null },
                                    morphSheetContent = {
                                        morphSheetView = LocalView.current
                                        MorphTypeSheetContent(
                                            typedInstruction = typedPrompt,
                                            onTypedInstructionChange = { typedPrompt = it },
                                            onSubmitInstruction = {
                                                submittedPrompt = it
                                                ctrl.dismissSheet()
                                            },
                                            isListening = false,
                                            onToggleVoice = {},
                                            composerFocusRequester = focusRequester,
                                            accentColor = SelfwareColors.Accent,
                                            examplePrompts = listOf("Become a Pomodoro focus timer"),
                                            voiceStatusBanner = { Text("On-Device · Nominal") }
                                        )
                                    },
                                    privacySheetContent = { Text("Privacy") },
                                    modelsSheetContent = { Text("Models") },
                                    modifier = Modifier.fillMaxSize()
                                )
                            }
                        }
                    }
                }
            }
        ) {
            // T2-F01-01: Long title stays inside 320dp without overlapping the "v1" badge.
            val titleBounds = composeRule.onNodeWithText(longTitle).boundsInRootDp(insideDensity)
            val badgeBounds = composeRule.onNodeWithText("v1").boundsInRootDp(insideDensity)
            assertTrue("Long title overflowed right edge: $titleBounds", titleBounds.right <= 320.dp)
            assertTrue("Long title overlapped version badge: $titleBounds vs $badgeBounds", titleBounds.right <= badgeBounds.left + 0.5.dp)

            // T2-F01-03: 320x640 compact viewport scrolls to bottom action & orb remains reachable.
            composeRule.onNodeWithText("Bottom Action app-a").performScrollTo().assertIsDisplayed()
            assertEquals(1, composeRule.onAllNodesWithTag("floating_phi_orb").fetchSemanticsNodes().size)

            // T2-F01-02: Rapidly toggle active app -> empty -> new app 10 times -> zero duplicate orbs or orphan modals.
            repeat(10) { step ->
                composeRule.runOnUiThread {
                    active = when (step % 3) {
                        0 -> null
                        1 -> appB
                        else -> appA
                    }
                }
                composeRule.waitForIdle()
            }
            assertEquals(1, composeRule.onAllNodesWithTag("floating_phi_orb").fetchSemanticsNodes().size)
            assertEquals(0, composeRule.onAllNodesWithTag("radial_ring_overlay").fetchSemanticsNodes().size)
            assertNull(ctrlRef?.activeSheet)

            // T2-F01-04: Open Morph/Type sheet, dispatch active IME inset, type instruction into focused composer, and verify non-occlusion above IME.
            composeRule.onNodeWithTag("floating_phi_orb").performClick()
            waitUntilNodeWithTag("radial_ring_overlay")
            composeRule.onNodeWithTag("radial_action_morph_type").performClick()
            waitUntilNodeWithTag("sheet_morph_type")
            val sheetV = requireNotNull(morphSheetView)
            val sheetDensity = sheetV.resources.displayMetrics.density
            val imePx = (180f * sheetDensity).roundToInt()
            composeRule.runOnUiThread {
                dispatchImeInset(sheetV, imePx)
            }
            composeRule.waitForIdle()
            composeRule.onNodeWithText("Speak or type to morph this app...").performClick()
            composeRule.onNodeWithText("Speak or type to morph this app...").performTextInput("Become a water tracker")
            composeRule.waitForIdle()
            val sheetRootH = sheetV.rootView.height.toFloat()
            val inputPx = composeRule.onNodeWithText("Become a water tracker").fetchSemanticsNode().boundsInRoot
            val sendPx = composeRule.onNodeWithContentDescription("Run local voice morph command").fetchSemanticsNode().boundsInRoot
            assertTrue(
                "Morph composer occluded by IME (${inputPx.bottom} > ${sheetRootH - imePx})",
                inputPx.bottom <= sheetRootH - imePx + 2f
            )
            assertTrue(
                "Morph submit button occluded by IME (${sendPx.bottom} > ${sheetRootH - imePx})",
                sendPx.bottom <= sheetRootH - imePx + 2f
            )
            submitMorphCommandAndWaitForDismiss()
            assertEquals("Become a water tracker", submittedPrompt)
            assertEquals(0, composeRule.onAllNodesWithTag("sheet_morph_type").fetchSemanticsNodes().size)
        }
    }

    // MARK: - 2. Floating Phi Orb & 6-Action Radial Ring (F-03, F-04)

    @Test
    fun t1F0303_04_05_and_t2F0302_03_04_05_orbLifecycleTouchDragSnapAndRingDismissal() {
        var insideDensity = Density(1f)
        var ctrlRef: FloatingPhiOrbController? = null

        composeRule.mainClock.autoAdvance = false
        try {
            launchHostedCompose(
                content = {
                    DeviceConfigurationOverride(DeviceConfigurationOverride.ForcedSize(DpSize(412.dp, 915.dp))) {
                        insideDensity = LocalDensity.current
                        SelfwareSubstrateTheme(darkTheme = true) {
                            val vp = ViewportMetrics(412f, 915f, SafeAreaInsets(top = 44f, bottom = 24f))
                            val ctrl = remember { FloatingPhiOrbController(vp) }
                            ctrlRef = ctrl
                            FloatingPhiOrbOverlay(
                                controller = ctrl,
                                phiMood = PhiMood.IDLE,
                                phiViseme = PhiViseme.REST,
                                isListening = false,
                                audioLevel = 0f,
                                audioBands = emptyList(),
                                streamingTokenCount = 0,
                                reduceMotion = true,
                                thermalThrottled = false,
                                accentColor = SelfwareColors.Accent,
                                apps = emptyList(),
                                activeApp = null,
                                canUndo = false,
                                onToggleVoice = {},
                                onUndo = {},
                                onSelectApp = {},
                                onNewMorph = {},
                                morphSheetContent = { Text("Morph") },
                                privacySheetContent = { Text("Privacy") },
                                modelsSheetContent = { Text("Models") },
                                modifier = Modifier.fillMaxSize()
                            )
                        }
                    }
                }
            ) {
                val ctrl = requireNotNull(ctrlRef)
                composeRule.mainClock.advanceTimeByFrame()
                assertEquals(OrbActivityState.ACTIVE, ctrl.activityState)
                assertEquals(1f, ctrl.currentAlpha(), 0.001f)

                // T1-F03-03: Advance mainClock -> AUTO_DIMMED -> EDGE_TUCKED
                composeRule.mainClock.advanceTimeBy(FloatingPhiOrbController.AUTO_DIM_DELAY_MS + 250L)
                assertEquals(OrbActivityState.AUTO_DIMMED, ctrl.activityState)
                assertTrue("Expected dimmed alpha < 0.6", ctrl.currentAlpha() < 0.6f)

                val beforeTuckBounds = composeRule.onNodeWithTag("floating_phi_orb").boundsInRootDp(insideDensity)
                composeRule.mainClock.advanceTimeBy(
                    FloatingPhiOrbController.EDGE_TUCK_DELAY_MS - FloatingPhiOrbController.AUTO_DIM_DELAY_MS + 250L
                )
                assertEquals(OrbActivityState.EDGE_TUCKED, ctrl.activityState)
                val tuckedBounds = composeRule.onNodeWithTag("floating_phi_orb").boundsInRootDp(insideDensity)
                assertTrue("Tucked trailing orb should shift right: $beforeTuckBounds -> $tuckedBounds", tuckedBounds.left > beforeTuckBounds.left)
                assertTrue("Tucked orb must keep >= 28dp visible strip", 412f - tuckedBounds.left.value >= 27.5f)

                // T1-F03-04 & T1-F03-05: Real touch drag wakes EDGE_TUCKED -> ACTIVE and snaps magnetically to LEADING edge.
                composeRule.mainClock.autoAdvance = true
                val dragSpanPx = (412f * 0.8f) * insideDensity.density
                composeRule.onNodeWithTag("floating_phi_orb").performTouchInput {
                    down(center)
                    moveBy(Offset(-dragSpanPx, -120f * insideDensity.density))
                    up()
                }
                composeRule.waitForIdle()
                assertEquals(OrbActivityState.ACTIVE, ctrl.activityState)
                assertEquals(OrbEdge.LEADING, ctrl.position.edge)
                val snappedLeading = composeRule.onNodeWithTag("floating_phi_orb").boundsInRootDp(insideDensity)
                val expectedLeadingLeft = OrbSnapGeometry.DEFAULT_EDGE_MARGIN
                assertEquals(expectedLeadingLeft, snappedLeading.left.value, 1.5f)

                // T2-F03-02: Out-of-bounds drag releases clamp strictly inside safe corners
                composeRule.runOnUiThread {
                    ctrl.onDragStart()
                    ctrl.onDragBy(-5000f, -5000f)
                    ctrl.onDragEnd()
                }
                composeRule.waitForIdle()
                val topLeading = composeRule.onNodeWithTag("floating_phi_orb").boundsInRootDp(insideDensity)
                assertTrue(topLeading.top.value >= 44f + OrbSnapGeometry.DEFAULT_EDGE_MARGIN - 1f)
                assertTrue(topLeading.left.value >= OrbSnapGeometry.DEFAULT_EDGE_MARGIN - 1f)

                composeRule.runOnUiThread {
                    ctrl.onDragStart()
                    ctrl.onDragBy(9999f, 9999f)
                    ctrl.onDragEnd()
                }
                composeRule.waitForIdle()
                assertEquals(OrbEdge.TRAILING, ctrl.position.edge)
                val botTrailing = composeRule.onNodeWithTag("floating_phi_orb").boundsInRootDp(insideDensity)
                assertTrue(botTrailing.bottom.value <= 915f - 24f - OrbSnapGeometry.DEFAULT_EDGE_MARGIN + 1f)
                assertTrue(botTrailing.right.value <= 412f - OrbSnapGeometry.DEFAULT_EDGE_MARGIN + 1f)

                // T2-F03-03: 4 corner drag releases clamp inside safe bounds
                val corners = listOf(
                    -412f to -915f,
                    412f to -915f,
                    -412f to 915f,
                    412f to 915f
                )
                for ((dx, dy) in corners) {
                    composeRule.runOnUiThread {
                        ctrl.onDragStart()
                        ctrl.onDragBy(dx, dy)
                        ctrl.onDragEnd()
                    }
                    composeRule.waitForIdle()
                    assertTrue(ctrl.position.yDp in (44f + 28f + 11f)..(915f - 24f - 28f - 11f))
                }

                // T2-F03-04: Rapid state transitions EDGE_TUCKED -> dragStart -> dragEnd -> AUTO_DIMMED -> onWake
                composeRule.runOnUiThread {
                    ctrl.onIdleDimTimeout()
                    ctrl.onIdleTuckTimeout()
                    assertEquals(OrbActivityState.EDGE_TUCKED, ctrl.activityState)
                    ctrl.onDragStart()
                    assertEquals(OrbActivityState.ACTIVE, ctrl.activityState)
                    ctrl.onDragEnd()
                    ctrl.onIdleDimTimeout()
                    assertEquals(OrbActivityState.AUTO_DIMMED, ctrl.activityState)
                    ctrl.onWake()
                    assertEquals(OrbActivityState.ACTIVE, ctrl.activityState)
                    assertEquals(1f, ctrl.currentAlpha(), 0.001f)
                }

                // T2-F03-05: Opening Radial Ring then starting a touch drag dismisses ring cleanly with zero stale hit targets.
                composeRule.onNodeWithTag("floating_phi_orb").performClick()
                composeRule.waitForIdle()
                composeRule.onNodeWithTag("radial_ring_overlay").assertIsDisplayed()
                composeRule.onNodeWithTag("floating_phi_orb").performTouchInput {
                    down(center)
                    moveBy(Offset(-dragSpanPx, 0f))
                    up()
                }
                composeRule.waitForIdle()
                assertEquals(OrbActivityState.ACTIVE, ctrl.activityState)
                composeRule.onNodeWithTag("radial_ring_overlay").assertDoesNotExist()
                composeRule.onNodeWithTag("radial_action_voice").assertDoesNotExist()
            }
        } finally {
            composeRule.mainClock.autoAdvance = true
        }
    }

    @Test
    fun t2F0401_02_03_04_radialArcClampingInAllFourCornersAndAllFourMidEdges() {
        val wDp = 412.dp
        val hDp = 915.dp
        val sa = SafeAreaInsets(top = 48f, bottom = 24f, leading = 12f, trailing = 12f)
        var insideDensity = Density(1f)
        var ctrlRef: FloatingPhiOrbController? = null

        launchHostedCompose(
            content = {
                DeviceConfigurationOverride(DeviceConfigurationOverride.ForcedSize(DpSize(wDp, hDp))) {
                    insideDensity = LocalDensity.current
                    SelfwareSubstrateTheme(darkTheme = false) {
                        val vp = ViewportMetrics(wDp.value, hDp.value, sa)
                        val ctrl = remember { FloatingPhiOrbController(vp) }
                        ctrlRef = ctrl
                        FloatingPhiOrbOverlay(
                            controller = ctrl,
                            phiMood = PhiMood.IDLE,
                            phiViseme = PhiViseme.REST,
                            isListening = false,
                            audioLevel = 0f,
                            audioBands = emptyList(),
                            streamingTokenCount = 0,
                            reduceMotion = true,
                            thermalThrottled = false,
                            accentColor = SelfwareColors.Accent,
                            apps = emptyList(),
                            activeApp = null,
                            canUndo = true,
                            onToggleVoice = {},
                            onUndo = {},
                            onSelectApp = {},
                            onNewMorph = {},
                            morphSheetContent = { Text("Morph") },
                            privacySheetContent = { Text("Privacy") },
                            modelsSheetContent = { Text("Models") },
                            modifier = Modifier.fillMaxSize()
                        )
                    }
                }
            }
        ) {
            val ctrl = requireNotNull(ctrlRef)
            val anchorPoints = listOf(
                "top-leading" to (0f to 0f),
                "top-trailing" to (wDp.value to 0f),
                "bottom-leading" to (0f to hDp.value),
                "bottom-trailing" to (wDp.value to hDp.value),
                "mid-top" to (wDp.value * 0.5f to 0f),
                "mid-bottom" to (wDp.value * 0.5f to hDp.value),
                "mid-leading" to (0f to hDp.value * 0.5f),
                "mid-trailing" to (wDp.value to hDp.value * 0.5f)
            )
            for ((name, coords) in anchorPoints) {
                composeRule.runOnUiThread {
                    ctrl.dismissRing()
                    ctrl.onDragStart()
                    ctrl.onDragBy(coords.first - ctrl.dragCenterX, coords.second - ctrl.dragCenterY)
                    ctrl.onDragEnd()
                    ctrl.onTapOrb()
                }
                composeRule.waitForIdle()
                assertRingOverlayGeometryAndNonOverlap(wDp, hDp, sa, insideDensity, "anchor-$name")
            }
        }
    }

    @Test
    fun t1F0401_02_03_04_05_radialCommandRingActionsAndLiveJniSheetsAndRollback() {
        openSandboxClient("f04-sheets").use { env ->
            val created = env.client.voiceCommand("Become an encrypted expense log", null)
            val v1 = requireNotNull(created.bundle)
            val second = env.client.voiceCommand("Become a private migraine tracker", null)
            val appTwo = requireNotNull(second.bundle)

            // Bump v1 -> v2 so Undo rolls back v2 -> v1 atomically via JNI
            val edited = env.client.voiceCommand("Switch the theme to dark violet and add a progress bar", v1.appId)
            val v2 = requireNotNull(edited.bundle)
            assertEquals(2, v2.version)

            var activeAppState by mutableStateOf<MicroAppBundle?>(v2)
            var appsList by mutableStateOf(listOf(v2, appTwo))
            var typedText by mutableStateOf("")
            var voiceToggles by mutableIntStateOf(0)
            var ctrlRef: FloatingPhiOrbController? = null
            var observedThemeAccent by mutableStateOf(Color.Unspecified)

            launchHostedCompose(
                content = {
                    DeviceConfigurationOverride(DeviceConfigurationOverride.ForcedSize(DpSize(412.dp, 915.dp))) {
                        val current = activeAppState
                        SelfwareSubstrateTheme(accentHex = current?.accentHex, darkTheme = true) {
                            observedThemeAccent = SelfwareColors.Accent
                            val vp = ViewportMetrics(412f, 915f, SafeAreaInsets(top = 28f, bottom = 20f))
                            val ctrl = remember { FloatingPhiOrbController(vp) }
                            ctrlRef = ctrl
                            val focusReq = remember { FocusRequester() }
                            Box(modifier = Modifier.fillMaxSize().background(SelfwareColors.Canvas)) {
                                if (current != null) {
                                    SubstrateRenderer(
                                        bundle = current,
                                        appState = emptyMap(),
                                        onStateChanged = { _, _ -> },
                                        onDispatchAction = { _, _, _, _ -> },
                                        onVoicePrompt = {},
                                        onRollback = {},
                                        reduceMotion = true,
                                        viewportMetrics = vp,
                                        modifier = Modifier.fillMaxSize()
                                    )
                                }
                                FloatingPhiOrbOverlay(
                                    controller = ctrl,
                                    phiMood = PhiMood.IDLE,
                                    phiViseme = PhiViseme.REST,
                                    isListening = false,
                                    audioLevel = 0f,
                                    audioBands = emptyList(),
                                    streamingTokenCount = 0,
                                    reduceMotion = true,
                                    thermalThrottled = false,
                                    accentColor = SelfwareColors.Accent,
                                    apps = appsList,
                                    activeApp = current,
                                    canUndo = current?.canRollback == true,
                                    onToggleVoice = { voiceToggles += 1 },
                                    onUndo = {
                                        val cur = activeAppState ?: return@FloatingPhiOrbOverlay
                                        val reverted = env.client.rollbackMicroApp(cur.appId)
                                        activeAppState = reverted
                                        appsList = appsList.map { if (it.appId == reverted.appId) reverted else it }
                                    },
                                    onSelectApp = { activeAppState = it },
                                    onNewMorph = { activeAppState = null },
                                    morphSheetContent = {
                                        MorphTypeSheetContent(
                                            typedInstruction = typedText,
                                            onTypedInstructionChange = { typedText = it },
                                            onSubmitInstruction = { prompt ->
                                                val res = env.client.voiceCommand(prompt, activeAppState?.appId)
                                                res.bundle?.let { morphed ->
                                                    activeAppState = morphed
                                                    appsList = listOf(morphed) + appsList.filterNot { it.appId == morphed.appId }
                                                }
                                                ctrl.dismissSheet()
                                            },
                                            isListening = false,
                                            onToggleVoice = { voiceToggles += 1 },
                                            composerFocusRequester = focusReq,
                                            accentColor = SelfwareColors.Accent,
                                            examplePrompts = emptyList(),
                                            voiceStatusBanner = { Text("On-Device · Nominal") }
                                        )
                                    },
                                    privacySheetContent = {
                                        PrivacyLedgerScreen(
                                            ledger = env.client.privacyLedger(),
                                            airGapHardLock = true,
                                            sovereignLanPairingEnabled = false,
                                            strongBoxBacked = false,
                                            onRefresh = {},
                                            onPrivacyModeChanged = {},
                                            client = env.client,
                                            modifier = Modifier.fillMaxSize()
                                        )
                                    },
                                    modelsSheetContent = {
                                        ModelManagerScreen(
                                            modelsDir = env.modelsDir,
                                            airGapHardLock = true,
                                            modelsReport = null,
                                            inferenceMode = InferenceMode.OFFLINE_DETERMINISTIC,
                                            modifier = Modifier.fillMaxSize()
                                        )
                                    },
                                    modifier = Modifier.fillMaxSize()
                                )
                            }
                        }
                    }
                }
            ) {
                // T1-F04-01 & T1-F04-05 (Voice + v2 ProgressBar/accent verification before Undo)
                assertEquals("#7C3AED", activeAppState?.accentHex)
                assertEquals(Color(0xFF7C3AED), observedThemeAccent)
                composeRule.onNodeWithText("v2").performScrollTo().assertIsDisplayed()
                composeRule.onNodeWithText("Daily Progress").performScrollTo().assertIsDisplayed()

                composeRule.onNodeWithTag("floating_phi_orb").performClick()
                waitUntilNodeWithTag("radial_ring_overlay")
                for (action in RadialCommandAction.entries) {
                    composeRule.onNodeWithTag("radial_action_${action.wireId}").assertIsDisplayed()
                }
                composeRule.onNodeWithTag("radial_action_voice").performClick()
                composeRule.waitForIdle()
                assertEquals(1, voiceToggles)

                // T1-F04-05 (Undo v2 -> v1 via JNI: Daily Progress disappears & accentHex reverts to v1.accentHex)
                composeRule.onNodeWithTag("floating_phi_orb").performClick()
                waitUntilNodeWithTag("radial_ring_overlay")
                composeRule.onNodeWithTag("radial_action_undo").performClick()
                composeRule.waitUntil(timeoutMillis = 8_000L) {
                    activeAppState?.version == 1
                }
                composeRule.waitForIdle()
                assertEquals(1, activeAppState?.version)
                assertEquals(v1.accentHex, activeAppState?.accentHex)
                assertEquals(Color(HexColor.parseArgb(v1.accentHex)), observedThemeAccent)
                composeRule.onNodeWithText("v1").performScrollTo().assertIsDisplayed()
                composeRule.onNodeWithText("Daily Progress").assertDoesNotExist()

                // T1-F04-02 (Morph/Type sheet -> JNI voiceCommand -> dismiss)
                composeRule.onNodeWithTag("floating_phi_orb").performClick()
                waitUntilNodeWithTag("radial_ring_overlay")
                composeRule.onNodeWithTag("radial_action_morph_type").performClick()
                waitUntilNodeWithTag("sheet_morph_type")
                composeRule.onNodeWithText("Speak or type to morph this app...").performScrollTo().performTextInput("Build a 25m pomodoro focus timer")
                submitMorphCommandAndWaitForDismiss()
                composeRule.waitForIdle()
                assertEquals(AppLayoutTemplate.FOCUS_STAGE, activeAppState?.layoutTemplate)
                assertNull(ctrlRef?.activeSheet)

                // T1-F04-03 (Switch App sheet -> select Migraine Tracker)
                composeRule.onNodeWithTag("floating_phi_orb").performClick()
                waitUntilNodeWithTag("radial_ring_overlay")
                composeRule.onNodeWithTag("radial_action_switch_app").performClick()
                waitUntilNodeWithTag("sheet_switch_app")
                composeRule.onNodeWithText(appTwo.name).performScrollTo().performClick()
                waitUntilTagAbsent("sheet_switch_app")
                composeRule.waitForIdle()
                assertEquals(appTwo.appId, activeAppState?.appId)

                // T1-F04-04 (Privacy & Peripherals sheet + Models sheet)
                composeRule.onNodeWithTag("floating_phi_orb").performClick()
                waitUntilNodeWithTag("radial_ring_overlay")
                composeRule.onNodeWithTag("radial_action_privacy_peripherals").performClick()
                waitUntilNodeWithTag("sheet_privacy_peripherals")
                composeRule.waitUntil(timeoutMillis = 8_000L) {
                    composeRule.onAllNodesWithText("AIR-GAP VERIFIED", substring = true).fetchSemanticsNodes().isNotEmpty()
                }
                composeRule.onAllNodesWithText("AIR-GAP VERIFIED", substring = true).onFirst().performScrollTo()
                waitUntilNodeWithText("AIR-GAP VERIFIED", substring = true)
                composeRule.onNodeWithContentDescription("Close Privacy & Peripherals").performClick()
                waitUntilTagAbsent("sheet_privacy_peripherals")

                composeRule.onNodeWithTag("floating_phi_orb").performClick()
                waitUntilNodeWithTag("radial_ring_overlay")
                composeRule.onNodeWithTag("radial_action_models").performClick()
                waitUntilNodeWithTag("sheet_models")
                composeRule.onNodeWithContentDescription("Close Models").performClick()
                waitUntilTagAbsent("sheet_models")
                composeRule.waitForIdle()
                assertNull(ctrlRef?.activeSheet)
            }
        }
    }

    // MARK: - 3. Breakpoints, Grid, Adaptive HStack, Templates, 25 Widgets (F-05..F-09)

    @Test
    fun t1F0501_to_05_and_t2F0501_to_04_canonicalBreakpointsAndDynamicResize() {
        // Exact 13 canonical probe widths across Rust / Swift / Kotlin contracts.
        val canonicalMatrix = listOf(
            360f to ViewportClass.COMPACT,
            375f to ViewportClass.COMPACT,
            389.9f to ViewportClass.COMPACT,
            390.0f to ViewportClass.FLAGSHIP,
            402f to ViewportClass.FLAGSHIP,
            412f to ViewportClass.FLAGSHIP,
            599.9f to ViewportClass.FLAGSHIP,
            600.0f to ViewportClass.FOLDABLE,
            680f to ViewportClass.FOLDABLE,
            839.9f to ViewportClass.FOLDABLE,
            840.0f to ViewportClass.TABLET,
            1024f to ViewportClass.TABLET,
            1366f to ViewportClass.TABLET
        )
        for ((w, expected) in canonicalMatrix) {
            assertEquals("Width $w misclassified", expected, ViewportClass.fromWidth(w))
        }

        // T1-F05-05: Dynamic viewport resize transition (Compact 360 -> Foldable 680 -> Tablet 1024)
        var sizeState by mutableStateOf(360.dp to 760.dp)
        var insideDensity = Density(1f)
        val resizeBundle = MicroAppBundle(
            appId = "resize-grid",
            name = "Resize Grid",
            version = 1,
            summary = "Dynamic viewport resize",
            ui = UiNode(
                id = "rg",
                kind = UiNodeKind.Grid,
                gridColumns = ResponsiveColumns(1, 2, 3, 4),
                spacing = 12f,
                children = (1..4).map { i ->
                    UiNode(id = "r$i", kind = UiNodeKind.Metric, title = "M$i", value = "$i")
                }
            )
        )

        launchHostedCompose(
            content = {
                val (w, h) = sizeState
                key(w) {
                    DeviceConfigurationOverride(DeviceConfigurationOverride.ForcedSize(DpSize(w, h))) {
                        insideDensity = LocalDensity.current
                        SelfwareSubstrateTheme {
                            val vp = ViewportMetrics(w.value, h.value)
                            SubstrateRenderer(
                                bundle = resizeBundle,
                                appState = emptyMap(),
                                onStateChanged = { _, _ -> },
                                onDispatchAction = { _, _, _, _ -> },
                                onVoicePrompt = {},
                                onRollback = {},
                                reduceMotion = true,
                                viewportMetrics = vp,
                                modifier = Modifier.fillMaxSize()
                            )
                        }
                    }
                }
            }
        ) {
            // 360dp -> 1 col (r1..r4 stacked)
            val r1Compact = composeRule.onNodeWithTag("substrate_grid_item_r1").boundsInRootDp(insideDensity)
            val r2Compact = composeRule.onNodeWithTag("substrate_grid_item_r2").boundsInRootDp(insideDensity)
            assertTrue(r2Compact.top >= r1Compact.bottom)

            // 680dp -> 3 cols (r1, r2, r3 share row 1; r4 on row 2)
            composeRule.runOnUiThread { sizeState = 680.dp to 820.dp }
            composeRule.waitForIdle()
            val r1Fold = composeRule.onNodeWithTag("substrate_grid_item_r1").boundsInRootDp(insideDensity)
            val r3Fold = composeRule.onNodeWithTag("substrate_grid_item_r3").boundsInRootDp(insideDensity)
            val r4Fold = composeRule.onNodeWithTag("substrate_grid_item_r4").boundsInRootDp(insideDensity)
            assertEquals(r1Fold.top.value, r3Fold.top.value, 1f)
            assertTrue(r4Fold.top >= r1Fold.bottom)

            // 1024dp -> 4 cols (all 4 share row 1)
            composeRule.runOnUiThread { sizeState = 1024.dp to 1200.dp }
            composeRule.waitForIdle()
            val r1Tab = composeRule.onNodeWithTag("substrate_grid_item_r1").boundsInRootDp(insideDensity)
            val r4Tab = composeRule.onNodeWithTag("substrate_grid_item_r4").boundsInRootDp(insideDensity)
            assertEquals(r1Tab.top.value, r4Tab.top.value, 1f)
            assertTrue(r4Tab.left > r1Tab.right)
        }
    }

    @Test
    fun t1F0601_to_05_and_t2F0601_to_05_gridRoundTripSpansMinWidthClampingNestedAndInvalid() {
        // T1-F06-01, T1-F06-02, T1-F06-04: JSON round-trip, col counts, minItemWidth=180f fallback.
        val gridJson = """
            {
              "app_id": "grid-wire",
              "name": "Grid Wire",
              "version": 1,
              "ui": {
                "id": "g_main",
                "type": "Grid",
                "columns": { "compact": 1, "flagship": 2, "foldable": 3, "tablet": 4 },
                "spacing": 12,
                "spans": [{ "compact": 1, "flagship": 2, "foldable": 2, "tablet": 2 }, 1, 1, 1],
                "children": [
                  { "id": "c1", "type": "Metric", "title": "C1", "value": "1" },
                  { "id": "c2", "type": "Metric", "title": "C2", "value": "2" },
                  { "id": "c3", "type": "Metric", "title": "C3", "value": "3" },
                  { "id": "c4", "type": "Metric", "title": "C4", "value": "4" }
                ]
              }
            }
        """.trimIndent()
        val parsed = SelfwareJsonParser.parseMicroAppBundle(gridJson)
        assertEquals(ResponsiveColumns(1, 2, 3, 4), parsed.ui.gridColumns)
        assertEquals(12f, parsed.ui.spacing ?: 0f, 0.01f)
        assertEquals(listOf(375f to 1, 402f to 2, 680f to 3, 1024f to 4), listOf(375f, 402f, 680f, 1024f).map { w ->
            w to resolveGridColumns(parsed.ui.gridColumns, null, 12f, ViewportMetrics(w, 800f))
        })

        // min_item_width = 180 fallback when columns allow up to 12
        val wideCols = ResponsiveColumns(12, 12, 12, 12)
        assertEquals(1, resolveGridColumns(wideCols, 180f, 12f, ViewportMetrics(360f, 760f)))
        assertEquals(2, resolveGridColumns(wideCols, 180f, 12f, ViewportMetrics(412f, 915f)))
        assertEquals(3, resolveGridColumns(wideCols, 180f, 12f, ViewportMetrics(680f, 820f)))
        assertEquals(5, resolveGridColumns(wideCols, 180f, 12f, ViewportMetrics(1024f, 1280f)))

        // T2-F06-01: Clamping bounds 0 -> 1, 13 / 255 -> 12
        assertEquals(ResponsiveColumns.fixed(1), ResponsiveColumns.fromJsonAny(0))
        assertEquals(ResponsiveColumns.fixed(12), ResponsiveColumns.fromJsonAny(13))
        assertEquals(ResponsiveColumns.fixed(12), ResponsiveColumns.fromJsonAny(255))

        // T2-F06-04: Spans edge cases (missing, extra, 0 -> 1, 12 -> resolvedCols=2)
        assertEquals(1, resolveNodeSpan(ResponsiveSpan.fixed(0), ViewportClass.FLAGSHIP, 2))
        assertEquals(2, resolveNodeSpan(ResponsiveSpan.fixed(12), ViewportClass.FLAGSHIP, 2))
        val packedMissing = packGridRows(3, 2, listOf(1))
        assertEquals(listOf(listOf(0 to 1, 1 to 1), listOf(2 to 1)), packedMissing)

        // T2-F06-05: Negative / NaN spacing & negative minItemWidth sanitized safely; invalid JSON rejected
        assertEquals(2, resolveGridColumns(ResponsiveColumns(1, 2, 3, 4), -50f, Float.NaN, ViewportMetrics(412f, 915f)))
        assertTrue(runCatching { SelfwareJsonParser.parseMicroAppBundle("""{"app_id":"x","ui":{"id":"<script>","type":"WebView"}}""") }.isFailure)

        // T1-F06-03, T1-F06-05, T2-F06-02, T2-F06-03: Rendered Grid geometry (spans, empty, nested Grid inside Grid & TabGroup)
        val nestedBundle = MicroAppBundle(
            appId = "nested-grid-test",
            name = "Nested Grid",
            version = 1,
            summary = "Empty + Nested Grid + TabGroup Grid + Hero Span",
            ui = UiNode(
                id = "outer_grid",
                kind = UiNodeKind.Grid,
                gridColumns = ResponsiveColumns(1, 2, 3, 4),
                spacing = 12f,
                spans = listOf(
                    ResponsiveSpan(1, 2, 2, 2),
                    ResponsiveSpan.fixed(1),
                    ResponsiveSpan.fixed(1),
                    ResponsiveSpan(1, 2, 3, 4)
                ),
                children = listOf(
                    UiNode(id = "hero_chart", kind = UiNodeKind.LineChart, title = "Hero Span", points = listOf(UiChartPoint("1", "A", 1.0), UiChartPoint("2", "B", 3.0))),
                    UiNode(id = "empty_grid", kind = UiNodeKind.Grid, children = emptyList()),
                    UiNode(
                        id = "inner_card",
                        kind = UiNodeKind.Card,
                        title = "Inner Card",
                        children = listOf(
                            UiNode(
                                id = "inner_grid",
                                kind = UiNodeKind.Grid,
                                gridColumns = ResponsiveColumns(1, 2, 2, 2),
                                spacing = -5f, // T2-F06-05 negative spacing in compose must not crash
                                children = listOf(
                                    UiNode(id = "in1", kind = UiNodeKind.Metric, title = "In1", value = "10"),
                                    UiNode(id = "in2", kind = UiNodeKind.Metric, title = "In2", value = "20")
                                )
                            )
                        )
                    ),
                    UiNode(
                        id = "nested_tab_group",
                        kind = UiNodeKind.TabGroup,
                        activeTabId = "tg_tab_grid",
                        tabs = listOf(
                            TabItem(
                                id = "tg_tab_grid",
                                title = "GridTab",
                                icon = "overview",
                                content = UiNode(
                                    id = "tab_inner_grid",
                                    kind = UiNodeKind.Grid,
                                    gridColumns = ResponsiveColumns(1, 2, 2, 2),
                                    spacing = 8f,
                                    children = listOf(
                                        UiNode(id = "tg_g1", kind = UiNodeKind.Metric, title = "TabM1", value = "30"),
                                        UiNode(id = "tg_g2", kind = UiNodeKind.Metric, title = "TabM2", value = "40")
                                    )
                                )
                            )
                        )
                    )
                )
            )
        )

        var vpIdx by mutableIntStateOf(0)
        val viewports = listOf(360.dp to 760.dp, 412.dp to 915.dp, 680.dp to 820.dp, 840.dp to 1180.dp, 1024.dp to 1280.dp)
        var insideDensity = Density(1f)

        launchHostedCompose(
            content = {
                val (w, h) = viewports[vpIdx]
                key(vpIdx) {
                    DeviceConfigurationOverride(DeviceConfigurationOverride.ForcedSize(DpSize(w, h))) {
                        insideDensity = LocalDensity.current
                        SelfwareSubstrateTheme {
                            val vp = ViewportMetrics(w.value, h.value)
                            SubstrateRenderer(
                                bundle = nestedBundle,
                                appState = emptyMap(),
                                onStateChanged = { _, _ -> },
                                onDispatchAction = { _, _, _, _ -> },
                                onVoicePrompt = {},
                                onRollback = {},
                                reduceMotion = true,
                                viewportMetrics = vp,
                                modifier = Modifier.fillMaxSize()
                            )
                        }
                    }
                }
            }
        ) {
            for (i in viewports.indices) {
                composeRule.runOnUiThread { vpIdx = i }
                composeRule.waitForIdle()
                val (w, _) = viewports[i]
                val outerGrid = composeRule.onNodeWithTag("substrate_grid_outer_grid").boundsInRootDp(insideDensity)
                val hero = composeRule.onNodeWithTag("substrate_grid_item_hero_chart").boundsInRootDp(insideDensity)
                val innerCard = composeRule.onNodeWithTag("substrate_grid_item_inner_card").boundsInRootDp(insideDensity)
                val in1 = composeRule.onNodeWithTag("substrate_grid_item_in1").boundsInRootDp(insideDensity)
                val in2 = composeRule.onNodeWithTag("substrate_grid_item_in2").boundsInRootDp(insideDensity)

                assertTrue("Hero overflowed outer grid on $w", hero.left >= outerGrid.left - 0.5.dp && hero.right <= outerGrid.right + 0.5.dp)
                assertFalse("Hero overlapped innerCard on $w", rectsOverlap(hero, innerCard))
                assertFalse("Nested in1 & in2 overlapped on $w", rectsOverlap(in1, in2))
                assertTrue("Nested in1 outside innerCard on $w", in1.left >= innerCard.left && in1.right <= innerCard.right)
                assertTrue("Nested in2 outside innerCard on $w", in2.left >= innerCard.left && in2.right <= innerCard.right)

                // T2-F06-03: Grid inside TabGroup stays inside outerGrid without sibling overlap
                val tg1Node = composeRule.onNodeWithTag("substrate_grid_item_tg_g1")
                val tg2Node = composeRule.onNodeWithTag("substrate_grid_item_tg_g2")
                tg2Node.performScrollTo()
                composeRule.waitForIdle()
                val tg1 = tg1Node.boundsInRootDp(insideDensity)
                val tg2 = tg2Node.boundsInRootDp(insideDensity)
                val outerGridAfterScroll = composeRule.onNodeWithTag("substrate_grid_outer_grid").boundsInRootDp(insideDensity)
                assertFalse("TabGroup Grid tg_g1 & tg_g2 overlapped on $w: $tg1 vs $tg2", rectsOverlap(tg1, tg2))
                assertTrue("TabGroup Grid tg_g1 overflowed outerGrid on $w: $tg1 vs $outerGridAfterScroll", tg1.left >= outerGridAfterScroll.left - 0.5.dp && tg1.right <= outerGridAfterScroll.right + 0.5.dp)
                assertTrue("TabGroup Grid tg_g2 overflowed outerGrid on $w: $tg2 vs $outerGridAfterScroll", tg2.left >= outerGridAfterScroll.left - 0.5.dp && tg2.right <= outerGridAfterScroll.right + 0.5.dp)

                // Hero spans full width on 360 (1/1) & 412 (2/2), half width on 1024 (2/4)
                if (w == 412.dp) {
                    assertTrue("Hero span=2 should fill full 2-col row on 412dp", hero.width > outerGrid.width * 0.85f)
                } else if (w == 1024.dp) {
                    assertTrue("Hero span=2 should take ~half of 4-col row on 1024dp", hero.width < outerGrid.width * 0.60f)
                }
            }
        }
    }

    @Test
    fun t1F0701_to_05_and_t2F0701_to_05_adaptiveHStackAcrossThresholdsAndLongLabels() {
        // T1-F07-01: wrap_on_compact JSON roundtrip & omission
        val withWrapJson = """{"app_id":"hs1","name":"HS1","version":1,"ui":{"id":"h","type":"HStack","wrap_on_compact":true,"children":[]}}"""
        val omittedWrapJson = """{"app_id":"hs2","name":"HS2","version":1,"ui":{"id":"h","type":"HStack","children":[]}}"""
        assertEquals(true, SelfwareJsonParser.parseMicroAppBundle(withWrapJson).ui.wrapOnCompact)
        assertNull(SelfwareJsonParser.parseMicroAppBundle(omittedWrapJson).ui.wrapOnCompact)

        // T2-F07-04 boundary: 389.9 -> COMPACT (stacks), 390.0 -> FLAGSHIP (horizontal for 2 buttons)
        assertTrue(shouldStackHStack(true, 2, 357.9f, ViewportClass.fromWidth(389.9f)))
        assertFalse(shouldStackHStack(true, 2, 358.0f, ViewportClass.fromWidth(390.0f)))

        // Render T1-F07-02/03/04/05 and T2-F07-01/02/03/04/05 in Compose ForcedSize
        val threeButtonsBundle = MicroAppBundle(
            appId = "hs-3btn",
            name = "HStack Long Buttons",
            version = 1,
            summary = "No weight squeeze",
            ui = UiNode(
                id = "v_hs",
                kind = UiNodeKind.VStack,
                children = listOf(
                    UiNode(id = "hs_empty", kind = UiNodeKind.HStack, wrapOnCompact = true, children = emptyList()),
                    UiNode(
                        id = "hs_long",
                        kind = UiNodeKind.HStack,
                        wrapOnCompact = true,
                        spacing = 8f,
                        children = listOf(
                            UiNode(id = "lb1", kind = UiNodeKind.Button, title = "Log Migraine Episode Now", action = "a1"),
                            UiNode(id = "lb2", kind = UiNodeKind.Button, title = "Export Encrypted Markdown", action = "a2"),
                            UiNode(id = "lb3", kind = UiNodeKind.Button, title = "Analyze Weekly Triggers", action = "a3")
                        )
                    ),
                    UiNode(
                        id = "hs_nowrap",
                        kind = UiNodeKind.HStack,
                        wrapOnCompact = false,
                        spacing = 8f,
                        children = listOf(
                            UiNode(id = "nw1", kind = UiNodeKind.Metric, title = "M1", value = "10"),
                            UiNode(id = "nw2", kind = UiNodeKind.Metric, title = "M2", value = "20")
                        )
                    ),
                    UiNode(
                        id = "hs_hetero",
                        kind = UiNodeKind.HStack,
                        wrapOnCompact = true,
                        spacing = 8f,
                        children = listOf(
                            UiNode(id = "ht_ti", kind = UiNodeKind.TextInput, title = "Note", stateKey = "note"),
                            UiNode(id = "ht_bt", kind = UiNodeKind.Button, title = "Commit Entry", action = "commit"),
                            UiNode(id = "ht_tg", kind = UiNodeKind.Toggle, title = "Flag", stateKey = "flag"),
                            UiNode(id = "ht_ni", kind = UiNodeKind.NumberInput, title = "Dose", stateKey = "dose")
                        )
                    ),
                    UiNode(
                        id = "hs_legacy_4",
                        kind = UiNodeKind.HStack,
                        wrapOnCompact = null, // omitted legacy field with 4 wide buttons on 360dp (< 130dp each -> auto-stacks!)
                        children = (1..4).map { idx ->
                            UiNode(id = "leg_$idx", kind = UiNodeKind.Button, title = "LegacyWide$idx", action = "l$idx")
                        }
                    )
                )
            )
        )

        var widthState by mutableStateOf(360.dp)
        var insideDensity = Density(1f)
        launchHostedCompose(
            content = {
                val w = widthState
                key(w) {
                    DeviceConfigurationOverride(DeviceConfigurationOverride.ForcedSize(DpSize(w, 1200.dp))) {
                        insideDensity = LocalDensity.current
                        SelfwareSubstrateTheme {
                            val vp = ViewportMetrics(w.value, 1200f)
                            SubstrateRenderer(
                                bundle = threeButtonsBundle,
                                appState = emptyMap(),
                                onStateChanged = { _, _ -> },
                                onDispatchAction = { _, _, _, _ -> },
                                onVoicePrompt = {},
                                onRollback = {},
                                reduceMotion = true,
                                viewportMetrics = vp,
                                modifier = Modifier.fillMaxSize()
                            )
                        }
                    }
                }
            }
        ) {
            // 360dp compact: long buttons stack vertically, each >= 40dp visual M3 Button min height and >= 48dp interactive touch target, zero horizontal overflow; legacy 4 buttons also stack cleanly!
            val qTol = quantToleranceDp(insideDensity)
            val minVisualBtnH = (40f - qTol).dp
            val minTouchTargetH = (48f - qTol).dp
            val btnNodes = listOf(
                composeRule.onNodeWithText("Log Migraine Episode Now"),
                composeRule.onNodeWithText("Export Encrypted Markdown"),
                composeRule.onNodeWithText("Analyze Weekly Triggers")
            )
            val b1 = btnNodes[0].boundsInRootDp(insideDensity)
            val b2 = btnNodes[1].boundsInRootDp(insideDensity)
            val b3 = btnNodes[2].boundsInRootDp(insideDensity)
            for (idx in btnNodes.indices) {
                val b = btnNodes[idx].boundsInRootDp(insideDensity)
                val touch = btnNodes[idx].touchBoundsInRootDp(insideDensity)
                assertTrue("Compact button left < 0: $b", b.left >= 0.dp)
                assertTrue("Compact button right > 360dp: $b", b.right <= 360.dp)
                assertTrue("Compact button visual height < 40dp (squeezed): $b", b.height >= minVisualBtnH)
                assertTrue("Compact button touch target height < 48dp: $touch", touch.height >= minTouchTargetH)
            }
            assertTrue("Expected stacked buttons on 360dp", b2.top >= b1.bottom && b3.top >= b2.bottom)

            // Heterogeneous widgets on 360dp stack cleanly without overlap and TextInput keeps usable width
            val htInput = composeRule.onNodeWithText("Note").boundsInRootDp(insideDensity)
            assertTrue("Hetero TextInput squeezed on 360dp: $htInput", htInput.width >= 200.dp && htInput.height >= 40.dp && htInput.right <= 360.dp)
            val htBtnNode = composeRule.onNodeWithText("Commit Entry")
            val htBtn = htBtnNode.boundsInRootDp(insideDensity)
            val htTouch = htBtnNode.touchBoundsInRootDp(insideDensity)
            assertTrue("Hetero button visual height < 40dp or overflow: $htBtn", htBtn.height >= minVisualBtnH && htBtn.right <= 360.dp)
            assertTrue("Hetero button touch target < 48dp: $htTouch", htTouch.height >= minTouchTargetH)
            assertTrue("Expected hetero TextInput stacked above Button on 360dp", htBtn.top >= htInput.bottom)

            val leg1 = composeRule.onNodeWithText("LegacyWide1").boundsInRootDp(insideDensity)
            val leg2 = composeRule.onNodeWithText("LegacyWide2").boundsInRootDp(insideDensity)
            assertTrue("Legacy omitted wrap_on_compact with 4 buttons should stack on 360dp", leg2.top >= leg1.bottom)

            // 412dp flagship: wrapOnCompact = false stays horizontal side-by-side
            composeRule.runOnUiThread { widthState = 412.dp }
            composeRule.waitForIdle()
            val nw1 = composeRule.onNodeWithText("M1").boundsInRootDp(insideDensity)
            val nw2 = composeRule.onNodeWithText("M2").boundsInRootDp(insideDensity)
            assertEquals(nw1.top.value, nw2.top.value, 1f)
            assertTrue(nw2.left > nw1.right)

            // 680dp foldable: wrapOnCompact = true renders horizontally on a single row
            composeRule.runOnUiThread { widthState = 680.dp }
            composeRule.waitForIdle()
            val b1Fold = composeRule.onNodeWithText("Log Migraine Episode Now").boundsInRootDp(insideDensity)
            val b2Fold = composeRule.onNodeWithText("Export Encrypted Markdown").boundsInRootDp(insideDensity)
            assertEquals(b1Fold.top.value, b2Fold.top.value, 1f)
            assertTrue(b2Fold.left > b1Fold.right)
        }
    }

    @Test
    fun t1F0801_to_05_and_t2F0801_02_03_05_allSixTemplatesAndEdgeCases() {
        // T1-F08-01 & T2-F08-01: All 6 AppLayoutTemplate wire roundtrips + unknown template rejected cleanly.
        val expectedWire = listOf(
            "dashboard_grid" to AppLayoutTemplate.DASHBOARD_GRID,
            "master_detail_split" to AppLayoutTemplate.MASTER_DETAIL_SPLIT,
            "focus_stage" to AppLayoutTemplate.FOCUS_STAGE,
            "tracker_log" to AppLayoutTemplate.TRACKER_LOG,
            "feed_journal" to AppLayoutTemplate.FEED_JOURNAL,
            "hardware_console" to AppLayoutTemplate.HARDWARE_CONSOLE
        )
        assertEquals(6, AppLayoutTemplate.entries.size)
        for ((wire, expected) in expectedWire) {
            val json = """{"app_id":"tpl-$wire","name":"$wire","version":1,"layout_template":"$wire","ui":{"id":"r","type":"Text","text":"ok"},"rendered_state":{"app_id":"tpl-$wire","version":1,"layout_template":"$wire"}}"""
            val bundle = SelfwareJsonParser.parseMicroAppBundle(json)
            assertEquals(expected, bundle.layoutTemplate)
            assertEquals(expected, bundle.renderedState?.layoutTemplate)
        }
        assertNull(AppLayoutTemplate.fromWire("carousel_3d"))
        val unknownTplJson = """{"app_id":"tpl-unknown","name":"Unknown Template","version":1,"layout_template":"carousel_3d","ui":{"id":"r","type":"Text","text":"ok"}}"""
        val unknownTplBundle = SelfwareJsonParser.parseMicroAppBundle(unknownTplJson)
        assertEquals("tpl-unknown", unknownTplBundle.appId)
        assertNull("Kotlin SelfwareJsonParser maps unknown layout_template to null gracefully", unknownTplBundle.layoutTemplate)

        // Gap 12 (T2-F08-01 parity with iOS): Rust JNI buildOrEditMicroApp fails closed on unknown layout_template "carousel_3d".
        openSandboxClient("t2-f08-01-carousel-reject").use { env ->
            val badFfiJson = """
                {
                  "id": "tpl_bad_jni",
                  "title": "Bad Template JNI",
                  "version": 1,
                  "summary": "Unknown template",
                  "accent_hex": "#2563EB",
                  "layout_template": "carousel_3d",
                  "ui_tree": { "id": "root", "type": "VStack", "children": [{ "id": "txt", "type": "Text", "text": "ok" }] }
                }
            """.trimIndent()
            val rejection = runCatching {
                seedBundleInSandbox(env.vaultDir, "Carousel 3d template", badFfiJson)
            }.exceptionOrNull()
            assertNotNull("SelfwareCoreJni.nativeBuildOrEditMicroApp must reject carousel_3d", rejection)
            val errMsg = rejection?.message.orEmpty()
            assertTrue(
                "Expected Rust FFI unknown variant carousel_3d error, got: $errMsg",
                errMsg.contains("unknown variant") && errMsg.contains("carousel_3d")
            )
        }

        // T2-F08-03: 12-card dashboard_grid across 360dp, 412dp, 680dp, 1366dp
        val dash12 = MicroAppBundle(
            appId = "dash-12",
            name = "Dashboard 12",
            version = 1,
            summary = "12 KPI cards",
            layoutTemplate = AppLayoutTemplate.DASHBOARD_GRID,
            ui = UiNode(
                id = "g_12",
                kind = UiNodeKind.Grid,
                gridColumns = ResponsiveColumns(1, 2, 3, 4),
                children = (1..12).map { i ->
                    UiNode(id = "k$i", kind = UiNodeKind.Metric, title = "KPI $i", value = "$i")
                }
            )
        )

        // T1-F08-03 & T2-F08-02: master_detail_split (multi-child vs single-child fallback)
        val splitBundle = MicroAppBundle(
            appId = "split-app",
            name = "Split App",
            version = 1,
            summary = "Master detail",
            layoutTemplate = AppLayoutTemplate.MASTER_DETAIL_SPLIT,
            ui = UiNode(
                id = "split_root",
                kind = UiNodeKind.VStack,
                children = listOf(
                    UiNode(id = "master_pane", kind = UiNodeKind.List, title = "Master Devices", items = listOf(UiListItem("d1", "Sensor Alpha"))),
                    UiNode(id = "detail_pane", kind = UiNodeKind.Card, title = "Detail Inspector", children = listOf(UiNode(id = "d_txt", kind = UiNodeKind.Text, text = "Telemetry Live")))
                )
            )
        )
        val singleChildSplit = MicroAppBundle(
            appId = "single-split",
            name = "Single Split",
            version = 1,
            summary = "Single child fallback",
            layoutTemplate = AppLayoutTemplate.MASTER_DETAIL_SPLIT,
            ui = UiNode(
                id = "solo_root",
                kind = UiNodeKind.VStack,
                children = listOf(UiNode(id = "solo_card", kind = UiNodeKind.Card, title = "Solo Pane", children = listOf(UiNode(id = "st", kind = UiNodeKind.Text, text = "Full width"))))
            )
        )

        // T1-F08-04, T1-F08-05, T2-F08-05: focus_stage, tracker_log, feed_journal, hardware_console (empty frames)
        val hwEmpty = MicroAppBundle(
            appId = "hw-empty",
            name = "Hardware Console",
            version = 1,
            summary = "Empty frames",
            layoutTemplate = AppLayoutTemplate.HARDWARE_CONSOLE,
            ui = UiNode(
                id = "hw_g",
                kind = UiNodeKind.Grid,
                gridColumns = ResponsiveColumns(1, 2, 3, 4),
                children = listOf(
                    UiNode(id = "hw_tbl", kind = UiNodeKind.Table, title = "Packet Frames", collection = "frames", columns = listOf("TS", "HEX")),
                    UiNode(id = "hw_ch", kind = UiNodeKind.LineChart, title = "RSSI", collection = "frames", xField = "ts", yField = "rssi")
                )
            ),
            renderedState = RenderedAppState(appId = "hw-empty", version = 1, collections = mapOf("frames" to emptyList()), layoutTemplate = AppLayoutTemplate.HARDWARE_CONSOLE)
        )

        var activeBundle by mutableStateOf(dash12)
        var sizeState by mutableStateOf(360.dp to 800.dp)
        var insideDensity = Density(1f)

        launchHostedCompose(
            content = {
                val (w, h) = sizeState
                val b = activeBundle
                key(w, b.appId) {
                    DeviceConfigurationOverride(DeviceConfigurationOverride.ForcedSize(DpSize(w, h))) {
                        insideDensity = LocalDensity.current
                        SelfwareSubstrateTheme {
                            val vp = ViewportMetrics(w.value, h.value)
                            SubstrateRenderer(
                                bundle = b,
                                appState = emptyMap(),
                                onStateChanged = { _, _ -> },
                                onDispatchAction = { _, _, _, _ -> },
                                onVoicePrompt = {},
                                onRollback = {},
                                reduceMotion = true,
                                viewportMetrics = vp,
                                modifier = Modifier.fillMaxSize()
                            )
                        }
                    }
                }
            }
        ) {
            for ((w, h) in listOf(360.dp to 800.dp, 412.dp to 915.dp, 680.dp to 820.dp, 1366.dp to 1024.dp)) {
                composeRule.runOnUiThread {
                    activeBundle = dash12
                    sizeState = w to h
                }
                composeRule.waitForIdle()
                val rects = (1..12).map { i ->
                    composeRule.onNodeWithTag("substrate_grid_item_k$i").boundsInRootDp(insideDensity)
                }
                for (i in rects.indices) {
                    assertTrue("KPI ${i + 1} clipped horizontally on $w: ${rects[i]}", rects[i].left >= 0.dp && rects[i].right <= w)
                    for (j in (i + 1) until rects.size) {
                        assertFalse("KPI ${i + 1} and ${j + 1} overlapped on $w", rectsOverlap(rects[i], rects[j]))
                    }
                }
            }

            // master_detail_split: stacked on 360dp, side-by-side on 840dp
            composeRule.runOnUiThread {
                activeBundle = splitBundle
                sizeState = 360.dp to 760.dp
            }
            composeRule.waitForIdle()
            val mCompact = composeRule.onNodeWithText("Master Devices").boundsInRootDp(insideDensity)
            val dCompact = composeRule.onNodeWithText("Detail Inspector").boundsInRootDp(insideDensity)
            assertTrue("Expected vertical stack on 360dp", dCompact.top >= mCompact.bottom)

            composeRule.runOnUiThread { sizeState = 840.dp to 1024.dp }
            composeRule.waitForIdle()
            val mTab = composeRule.onNodeWithText("Master Devices").boundsInRootDp(insideDensity)
            val dTab = composeRule.onNodeWithText("Detail Inspector").boundsInRootDp(insideDensity)
            assertTrue("Expected side-by-side master/detail on 840dp: master=$mTab detail=$dTab", dTab.left >= mTab.right)

            // T2-F08-02: single-child master_detail_split on 1024dp uses full content width without blank split pane
            composeRule.runOnUiThread {
                activeBundle = singleChildSplit
                sizeState = 1024.dp to 1024.dp
            }
            composeRule.waitForIdle()
            composeRule.onNodeWithText("Solo Pane").assertIsDisplayed()
            val solo = composeRule.onNodeWithText("Full width").boundsInRootDp(insideDensity)
            assertTrue("Single-child split should span > 70% of 1024dp width: $solo", solo.width > 720.dp)

            // T2-F08-05: hardware_console with empty frames on 360dp renders cleanly
            composeRule.runOnUiThread {
                activeBundle = hwEmpty
                sizeState = 360.dp to 760.dp
            }
            composeRule.waitForIdle()
            composeRule.onNodeWithText("Packet Frames").assertIsDisplayed()
            composeRule.onNodeWithText("Need at least 2 points to plot series.").assertIsDisplayed()
        }
    }

    @Test
    fun t1F0901_03_and_t2F0905_all24LegacyWidgetsInsideGridAndWebViewFailClosed() {
        // T2-F09-05: Unknown "WebView" fails closed in SelfwareJsonParser
        val webViewErr = runCatching {
            SelfwareJsonParser.parseMicroAppBundle("""{"app_id":"bad","name":"Bad","version":1,"ui":{"id":"wv","type":"WebView","text":"<script>alert(1)</script>"}}""")
        }.exceptionOrNull()
        assertNotNull("Expected IllegalArgumentException for WebView", webViewErr)
        assertTrue(webViewErr is IllegalArgumentException)

        // T1-F09-01: Legacy 24-widget JSON (no Grid, no wrap_on_compact, no layout_template) decodes cleanly.
        val legacy24Json = """
            {
              "app_id": "legacy-24",
              "name": "Legacy 24",
              "version": 1,
              "ui": {
                "id": "l_root",
                "type": "VStack",
                "children": [
                  { "id": "l_sb", "type": "SearchBar", "placeholder": "Search" },
                  {
                    "id": "l_tg",
                    "type": "TabGroup",
                    "active_tab_id": "t1",
                    "tabs": [{
                      "id": "t1",
                      "title": "Main",
                      "content": {
                        "id": "l_c",
                        "type": "Card",
                        "title": "Legacy",
                        "children": [
                          { "id": "l_hs", "type": "HStack", "children": [
                            { "id": "l_tx", "type": "Text", "text": "Txt" },
                            { "id": "l_md", "type": "Markdown", "text": "**Md**" },
                            { "id": "l_mt", "type": "Metric", "title": "M", "value": "1" }
                          ]},
                          { "id": "l_pb", "type": "ProgressBar", "title": "P", "value": "0.5", "goal": 100 },
                          { "id": "l_lc", "type": "LineChart", "title": "LC", "points": [{"label":"A","value":1},{"label":"B","value":2}] },
                          { "id": "l_bc", "type": "BarChart", "title": "BC", "points": [{"label":"A","value":3}] },
                          { "id": "l_ls", "type": "List", "title": "LS", "items": [{"id":"i1","title":"Item"}] },
                          { "id": "l_tb", "type": "Table", "title": "TB", "columns": ["K"], "rows": [["V"]] },
                          { "id": "l_cl", "type": "Checklist", "title": "CL", "items": [{"id":"c1","title":"Check"}] },
                          { "id": "l_fm", "type": "Form", "title": "FM", "action": "save", "children": [
                            { "id": "l_ti", "type": "TextInput", "title": "TI" },
                            { "id": "l_to", "type": "Toggle", "title": "TO" },
                            { "id": "l_bt", "type": "Button", "title": "BT", "action": "save" },
                            { "id": "l_sl", "type": "Slider", "title": "SL", "min": 1, "max": 5, "step": 1 },
                            { "id": "l_ni", "type": "NumberInput", "title": "NI", "min": 0, "max": 10, "step": 1 },
                            { "id": "l_sc", "type": "SegmentedControl", "title": "SC", "options": ["A","B"], "selected": "A" },
                            { "id": "l_dp", "type": "DatePicker", "title": "DP" }
                          ]},
                          { "id": "l_tm", "type": "Timer", "title": "TM", "duration_seconds": 30 },
                          { "id": "l_vp", "type": "VoicePromptButton", "title": "VP", "prompt": "Edit" }
                        ]
                      }
                    }]
                  }
                ]
              }
            }
        """.trimIndent()
        val legacyBundle = SelfwareJsonParser.parseMicroAppBundle(legacy24Json)
        assertNull(legacyBundle.layoutTemplate)
        val phase5AndGridAdditions = setOf(
            UiNodeKind.Grid,
            UiNodeKind.SuggestionChips,
            UiNodeKind.KanbanBoard,
            UiNodeKind.FlashcardDeck
        )
        assertEquals(UiNodeKind.entries.toSet() - phase5AndGridAdditions, legacyBundle.ui.distinctKinds())

        // T1-F09-03: All 24 legacy widgets inside a Grid container render cleanly without error fallback.
        val all25InGrid = MicroAppBundle(
            appId = "all-25-in-grid",
            name = "All 25 In Grid",
            version = 1,
            summary = "24 legacy widgets inside Grid",
            layoutTemplate = AppLayoutTemplate.DASHBOARD_GRID,
            ui = UiNode(
                id = "grid_all_25",
                kind = UiNodeKind.Grid,
                gridColumns = ResponsiveColumns(1, 2, 3, 4),
                children = listOf(
                    UiNode(id = "g_vs", kind = UiNodeKind.VStack, children = listOf(UiNode(id = "g_tx", kind = UiNodeKind.Text, text = "Grid Text"))),
                    UiNode(id = "g_hs", kind = UiNodeKind.HStack, wrapOnCompact = true, children = listOf(
                        UiNode(id = "g_mt", kind = UiNodeKind.Metric, title = "Grid Metric", value = "42"),
                        UiNode(id = "g_pb", kind = UiNodeKind.ProgressBar, title = "Grid Goal", value = "0.5", goal = 100.0)
                    )),
                    UiNode(id = "g_cd", kind = UiNodeKind.Card, title = "Grid Card", children = listOf(UiNode(id = "g_md", kind = UiNodeKind.Markdown, text = "**Grid Md**"))),
                    UiNode(id = "g_tg", kind = UiNodeKind.TabGroup, activeTabId = "gt1", tabs = listOf(
                        TabItem("gt1", "TabA", null, UiNode(id = "g_lc", kind = UiNodeKind.LineChart, title = "Grid Line", points = listOf(UiChartPoint("1", "A", 2.0), UiChartPoint("2", "B", 5.0))))
                    )),
                    UiNode(id = "g_bc", kind = UiNodeKind.BarChart, title = "Grid Bar", points = listOf(UiChartPoint("1", "B", 4.0))),
                    UiNode(id = "g_ls", kind = UiNodeKind.List, title = "Grid List", items = listOf(UiListItem("1", "Row 1"))),
                    UiNode(id = "g_tb", kind = UiNodeKind.Table, title = "Grid Table", columns = listOf("K"), rows = listOf(listOf("V"))),
                    UiNode(id = "g_cl", kind = UiNodeKind.Checklist, title = "Grid Checklist", items = listOf(UiListItem("1", "Check 1"))),
                    UiNode(id = "g_fm", kind = UiNodeKind.Form, title = "Grid Form", action = "save", children = listOf(
                        UiNode(id = "g_ti", kind = UiNodeKind.TextInput, title = "Grid Input", stateKey = "gi"),
                        UiNode(id = "g_to", kind = UiNodeKind.Toggle, title = "Grid Toggle", stateKey = "gt"),
                        UiNode(id = "g_bt", kind = UiNodeKind.Button, title = "Grid Button", action = "save"),
                        UiNode(id = "g_sl", kind = UiNodeKind.Slider, title = "Grid Slider", stateKey = "gs", minValue = 1.0, maxValue = 10.0, stepValue = 1.0),
                        UiNode(id = "g_ni", kind = UiNodeKind.NumberInput, title = "Grid Number", stateKey = "gn", minValue = 0.0, maxValue = 100.0, stepValue = 1.0),
                        UiNode(id = "g_sc", kind = UiNodeKind.SegmentedControl, title = "Grid Seg", stateKey = "gsc", options = listOf("One", "Two"), selected = "One"),
                        UiNode(id = "g_dp", kind = UiNodeKind.DatePicker, title = "Grid Date", stateKey = "gd")
                    )),
                    UiNode(id = "g_tm", kind = UiNodeKind.Timer, title = "Grid Timer", durationSeconds = 30),
                    UiNode(id = "g_vp", kind = UiNodeKind.VoicePromptButton, title = "Grid Voice", prompt = "Modify"),
                    UiNode(id = "g_sb", kind = UiNodeKind.SearchBar, placeholder = "Grid Search")
                )
            )
        )
        val phase5OnlyAdditions = setOf(
            UiNodeKind.SuggestionChips,
            UiNodeKind.KanbanBoard,
            UiNodeKind.FlashcardDeck
        )
        assertEquals(UiNodeKind.entries.toSet() - phase5OnlyAdditions, all25InGrid.ui.distinctKinds())

        launchHostedCompose(
            content = {
                DeviceConfigurationOverride(DeviceConfigurationOverride.ForcedSize(DpSize(412.dp, 915.dp))) {
                    SelfwareSubstrateTheme {
                        val vp = ViewportMetrics(412f, 915f)
                        SubstrateRenderer(
                            bundle = all25InGrid,
                            appState = emptyMap(),
                            onStateChanged = { _, _ -> },
                            onDispatchAction = { _, _, _, _ -> },
                            onVoicePrompt = {},
                            onRollback = {},
                            reduceMotion = true,
                            viewportMetrics = vp,
                            modifier = Modifier.fillMaxSize()
                        )
                    }
                }
            }
        ) {
            composeRule.onNodeWithTag("substrate_grid_grid_all_25").assertIsDisplayed()
            assertEquals(0, composeRule.onAllNodesWithText("MAX TREE DEPTH EXCEEDED").fetchSemanticsNodes().size)
            composeRule.onNodeWithText("Grid Search").performScrollTo().assertIsDisplayed()
        }
    }

    // MARK: - 4. Tier 3 Cross-Feature Pairwise Workflows & Parity (`T3-01..07`, `T3-09..13`)

    @Test
    fun t301_to_07_and_t309_to_13_crossFeatureE2EAndRustParityVectors() {
        // T3-13: Canonical Rust-Swift-Kotlin layout parity reference vectors
        val refCols = ResponsiveColumns(1, 2, 3, 4)
        val refSpan = ResponsiveSpan(2, 2, 2, 4)
        for ((w, expClass, expCols, expSpan) in listOf(
            listOf(375f, ViewportClass.COMPACT, 1, 1),
            listOf(402f, ViewportClass.FLAGSHIP, 2, 2),
            listOf(680f, ViewportClass.FOLDABLE, 3, 2),
            listOf(1024f, ViewportClass.TABLET, 4, 4)
        )) {
            val width = w as Float
            val cls = expClass as ViewportClass
            val vp = ViewportMetrics(width, 900f)
            assertEquals(cls, vp.viewportClass)
            val resolvedCols = resolveGridColumns(refCols, null, 12f, vp, 0f)
            assertEquals(expCols as Int, resolvedCols)
            assertEquals(expSpan as Int, resolveNodeSpan(refSpan, cls, resolvedCols))
        }
        assertEquals(0.38f, AppLayoutTemplate.MASTER_DETAIL_SPLIT.resolveSpec(ViewportClass.FOLDABLE).splitDetailRatio ?: 0f, 1e-6f)
        assertEquals(4, AppLayoutTemplate.DASHBOARD_GRID.resolveSpec(ViewportClass.TABLET).resolvedColumns)

        openSandboxClient("t3-suite").use { env ->
            // T3-01 & T3-02: EdgeTucked -> Wake -> Ring -> Switch App / Morph v1->v2 -> Undo preserves template & data.enc
            val v1Res = env.client.voiceCommand("Become an encrypted expense log", null)
            val v1Bundle = requireNotNull(v1Res.bundle)
            assertEquals(AppLayoutTemplate.DASHBOARD_GRID, v1Bundle.layoutTemplate)
            val afterAppend = env.client.dispatchAction(
                appId = v1Bundle.appId,
                actionId = "append_entry",
                inputs = mapOf("date" to "2026-12-06", "merchant" to "Local Market", "category" to "Food", "amount" to 24.5)
            )
            assertEquals(1, afterAppend.renderedState.recordCounts["expenses"])
            val v2Res = env.client.voiceCommand("Switch the theme to dark violet and add a progress bar", v1Bundle.appId)
            val v2Bundle = requireNotNull(v2Res.bundle)
            assertEquals(2, v2Bundle.version)
            val rolledBack = env.client.rollbackMicroApp(v1Bundle.appId)
            assertEquals(1, rolledBack.version)
            assertEquals(AppLayoutTemplate.DASHBOARD_GRID, rolledBack.layoutTemplate)
            assertEquals(1, rolledBack.renderedState?.recordCounts?.get("expenses"))

            // T3-06: Grid + TabGroup + LineChart/BarChart + live dispatchAction updating RenderedAppState
            val chartDispatch = env.client.dispatchAction(
                appId = v1Bundle.appId,
                actionId = "append_entry",
                inputs = mapOf("date" to "2026-12-06", "merchant" to "Bakery", "category" to "Food", "amount" to 12.0)
            )
            assertEquals(2, chartDispatch.renderedState.recordCounts["expenses"])

            // T3-03, T3-04, T3-07, T3-09, T3-10, T3-11, T3-12 rendered in Compose across viewports
            val t304Bundle = MicroAppBundle(
                appId = "t3-04",
                name = "HStack Inside Grid",
                version = 1,
                summary = "Compact wrapping inside Grid",
                layoutTemplate = AppLayoutTemplate.DASHBOARD_GRID,
                ui = UiNode(
                    id = "outer_g",
                    kind = UiNodeKind.Grid,
                    gridColumns = ResponsiveColumns(1, 2, 3, 4),
                    children = listOf(
                        UiNode(
                            id = "card_c",
                            kind = UiNodeKind.Card,
                            title = "Controls",
                            children = listOf(
                                UiNode(
                                    id = "inner_hs",
                                    kind = UiNodeKind.HStack,
                                    wrapOnCompact = true,
                                    children = listOf(
                                        UiNode(id = "tb1", kind = UiNodeKind.Button, title = "Action Alpha", action = "a"),
                                        UiNode(id = "tb2", kind = UiNodeKind.Button, title = "Action Beta", action = "b"),
                                        UiNode(id = "tb3", kind = UiNodeKind.Button, title = "Action Gamma", action = "c")
                                    )
                                )
                            )
                        )
                    )
                )
            )

            val splitSearchBundle = MicroAppBundle(
                appId = "t3-07",
                name = "Master Detail Search",
                version = 1,
                summary = "Search filtering across breakpoints",
                layoutTemplate = AppLayoutTemplate.MASTER_DETAIL_SPLIT,
                ui = UiNode(
                    id = "sd_root",
                    kind = UiNodeKind.VStack,
                    children = listOf(
                        UiNode(
                            id = "master_col",
                            kind = UiNodeKind.VStack,
                            children = listOf(
                                UiNode(id = "sb_rows", kind = UiNodeKind.SearchBar, placeholder = "Filter items...", collection = "rows", filterFields = listOf("title")),
                                UiNode(id = "ls_rows", kind = UiNodeKind.List, title = "Entries", collection = "rows")
                            )
                        ),
                        UiNode(id = "det_card", kind = UiNodeKind.Card, title = "Inspector", children = listOf(UiNode(id = "dt", kind = UiNodeKind.Text, text = "Detail View")))
                    )
                ),
                renderedState = RenderedAppState(
                    appId = "t3-07",
                    version = 1,
                    layoutTemplate = AppLayoutTemplate.MASTER_DETAIL_SPLIT,
                    collections = mapOf(
                        "rows" to listOf(
                            mapOf("id" to "1", "title" to "Alpha Sensor"),
                            mapOf("id" to "2", "title" to "Beta Beacon")
                        )
                    )
                )
            )

            // T3-11: Boundary tree stress (depth=12, nodes=256) mixing Grid, Card, HStack, TabGroup, Checklist
            var chain = UiNode(id = "leaf_chk", kind = UiNodeKind.Checklist, title = "Stress Checklist", items = listOf(UiListItem("i0", "Item 0")))
            val level11Children = mutableListOf<UiNode>(chain)
            for (i in 0 until 244) {
                level11Children.add(UiNode(id = "st_$i", kind = UiNodeKind.Text, text = "ok"))
            }
            chain = UiNode(id = "d11_grid", kind = UiNodeKind.Grid, gridColumns = ResponsiveColumns(1, 2, 3, 4), children = level11Children)
            for (d in 10 downTo 1) {
                chain = when {
                    d == 2 -> UiNode(id = "d2_hs", kind = UiNodeKind.HStack, wrapOnCompact = true, children = listOf(chain))
                    d % 2 == 0 -> UiNode(id = "d${d}_card", kind = UiNodeKind.Card, title = "L$d", children = listOf(chain))
                    else -> UiNode(id = "d${d}_grid", kind = UiNodeKind.Grid, gridColumns = ResponsiveColumns.fixed(1), children = listOf(chain))
                }
            }
            assertEquals(256, chain.totalNodeCount())
            val stress256Bundle = MicroAppBundle(
                appId = "stress-256",
                name = "Depth 12 Stress",
                version = 1,
                summary = "256 nodes depth 12",
                layoutTemplate = AppLayoutTemplate.DASHBOARD_GRID,
                ui = chain
            )

            // T3-12: Long TrackerLog scroll + TextInput + orb accessibility on 412x915
            val longTracker = MicroAppBundle(
                appId = "t3-12-tracker",
                name = "Long Tracker",
                version = 1,
                summary = "Scroll + keyboard avoidance",
                layoutTemplate = AppLayoutTemplate.TRACKER_LOG,
                ui = UiNode(
                    id = "lt_form",
                    kind = UiNodeKind.Form,
                    title = "Daily Inputs",
                    action = "save",
                    children = (0 until 10).map { i ->
                        UiNode(id = "lt_ti_$i", kind = UiNodeKind.TextInput, title = "Field $i", stateKey = "f_$i")
                    } + listOf(UiNode(id = "lt_btn", kind = UiNodeKind.Button, title = "Commit Tracker Log", action = "save"))
                )
            )

            var activeScreen by mutableStateOf(t304Bundle)
            var sizeState by mutableStateOf(360.dp to 760.dp)
            var appStateMap by mutableStateOf<Map<String, String>>(emptyMap())
            var insideDensity = Density(1f)
            var ctrlRef: FloatingPhiOrbController? = null
            var observedThemeAccent by mutableStateOf(Color.Unspecified)

            launchHostedCompose(
                content = {
                    val (w, h) = sizeState
                    val b = activeScreen
                    key(w, b.appId) {
                        DeviceConfigurationOverride(DeviceConfigurationOverride.ForcedSize(DpSize(w, h))) {
                            insideDensity = LocalDensity.current
                            SelfwareSubstrateTheme(accentHex = b.accentHex) {
                                observedThemeAccent = SelfwareColors.Accent
                                val vp = ViewportMetrics(w.value, h.value, SafeAreaInsets(top = 59f, bottom = 34f))
                                val ctrl = remember { FloatingPhiOrbController(vp) }
                                ctrlRef = ctrl
                                CompositionLocalProvider(LocalViewportMetrics provides vp) {
                                    Box(modifier = Modifier.fillMaxSize().background(SelfwareColors.Canvas)) {
                                        SubstrateRenderer(
                                            bundle = b,
                                            appState = appStateMap,
                                            onStateChanged = { k, v -> appStateMap = appStateMap + (k to v) },
                                            onDispatchAction = { _, _, _, _ -> },
                                            onVoicePrompt = {},
                                            onRollback = {},
                                            reduceMotion = true,
                                            viewportMetrics = vp,
                                            modifier = Modifier.fillMaxSize()
                                        )
                                        FloatingPhiOrbOverlay(
                                            controller = ctrl,
                                            phiMood = PhiMood.IDLE,
                                            phiViseme = PhiViseme.REST,
                                            isListening = false,
                                            audioLevel = 0f,
                                            audioBands = emptyList(),
                                            streamingTokenCount = 0,
                                            reduceMotion = true,
                                            thermalThrottled = false,
                                            accentColor = SelfwareColors.Accent,
                                            apps = listOf(b),
                                            activeApp = b,
                                            canUndo = true,
                                            onToggleVoice = {},
                                            onUndo = {},
                                            onSelectApp = {},
                                            onNewMorph = {},
                                            morphSheetContent = { Text("Morph") },
                                            privacySheetContent = { Text("Privacy") },
                                            modelsSheetContent = { Text("Models") },
                                            modifier = Modifier.fillMaxSize()
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            ) {
                // T3-04: 360dp Grid(1 col) + inner HStack stacked cleanly
                val aAlphaNode = composeRule.onNodeWithText("Action Alpha")
                val aAlpha = aAlphaNode.boundsInRootDp(insideDensity)
                val aAlphaTouch = aAlphaNode.touchBoundsInRootDp(insideDensity)
                val aBeta = composeRule.onNodeWithText("Action Beta").boundsInRootDp(insideDensity)
                val qTol304 = quantToleranceDp(insideDensity)
                assertTrue("T3-04 button visual height/bounds: $aAlpha", aAlpha.height >= (40f - qTol304).dp && aAlpha.right <= 360.dp)
                assertTrue("T3-04 button touch target < 48dp: $aAlphaTouch", aAlphaTouch.height >= (48f - qTol304).dp)
                assertTrue(aBeta.top >= aAlpha.bottom)

                // T3-05: Dynamic Island (top=59) -> Gesture bar (bottom=34) drag snap + ring clamping on 402x874
                composeRule.runOnUiThread { sizeState = 402.dp to 874.dp }
                composeRule.waitForIdle()
                val ctrl305 = requireNotNull(ctrlRef)
                composeRule.runOnUiThread {
                    ctrl305.onDragStart()
                    ctrl305.onDragBy(-400f, -874f)
                    ctrl305.onDragEnd()
                    ctrl305.onTapOrb()
                }
                composeRule.waitForIdle()
                assertRingOverlayGeometryAndNonOverlap(402.dp, 874.dp, SafeAreaInsets(top = 59f, bottom = 34f), insideDensity, "T3-05")

                // T3-07: MasterDetailSplit + SearchBar filtering across 360dp and 1366dp
                for (w in listOf(360.dp, 1366.dp)) {
                    composeRule.runOnUiThread {
                        activeScreen = splitSearchBundle
                        sizeState = w to 900.dp
                    }
                    composeRule.waitForIdle()
                    composeRule.onNodeWithText("Alpha Sensor").assertIsDisplayed()
                    composeRule.onNodeWithText("Beta Beacon").assertIsDisplayed()
                    composeRule.onNodeWithText("Filter items...").performTextInput("Alpha")
                    composeRule.waitForIdle()
                    composeRule.onNodeWithText("Alpha Sensor").assertIsDisplayed()
                    composeRule.onNodeWithText("Beta Beacon").assertDoesNotExist()
                    if (w == 1366.dp) {
                        val mRect = composeRule.onNodeWithText("Entries").boundsInRootDp(insideDensity)
                        val dRect = composeRule.onNodeWithText("Inspector").boundsInRootDp(insideDensity)
                        assertTrue("Expected side-by-side panes on 1366dp", dRect.left >= mRect.right)
                    }
                }

                // T3-09 & T3-10: Dynamic accent_hex #8B5CF6 wake from EdgeTucked + Models sheet preserving FocusStage
                val focusBundle = MicroAppBundle(
                    appId = "t3-10-focus",
                    name = "Tactile Focus Pacer",
                    version = 1,
                    summary = "Centered focus",
                    accentHex = "#8B5CF6",
                    layoutTemplate = AppLayoutTemplate.FOCUS_STAGE,
                    ui = UiNode(id = "tm_focus", kind = UiNodeKind.Timer, title = "4-7-8 Pacer", durationSeconds = 180)
                )
                composeRule.runOnUiThread {
                    ctrlRef?.onIdleTuckTimeout()
                    assertEquals(OrbActivityState.EDGE_TUCKED, ctrlRef?.activityState)
                    activeScreen = focusBundle
                    ctrlRef?.onWake()
                }
                composeRule.waitForIdle()
                assertEquals(OrbActivityState.ACTIVE, ctrlRef?.activityState)
                assertEquals(Color(0xFF8B5CF6), observedThemeAccent)
                assertZeroFixedChrome()
                composeRule.onNodeWithTag("floating_phi_orb").performClick()
                waitUntilNodeWithTag("radial_ring_overlay")
                composeRule.onNodeWithTag("radial_action_models").performClick()
                waitUntilNodeWithTag("sheet_models")
                composeRule.onNodeWithContentDescription("Close Models").performClick()
                waitUntilTagAbsent("sheet_models")
                composeRule.onNodeWithText("4-7-8 Pacer").assertIsDisplayed()

                // T3-11: Depth 12, 256 nodes renders cleanly on 412dp without MAX TREE DEPTH EXCEEDED
                composeRule.runOnUiThread {
                    activeScreen = stress256Bundle
                    sizeState = 412.dp to 915.dp
                }
                composeRule.waitForIdle()
                assertEquals(0, composeRule.onAllNodesWithText("MAX TREE DEPTH EXCEEDED").fetchSemanticsNodes().size)

                // T3-12: TrackerLog scroll to bottom + TextInput + orb clear of bottom gesture bar
                composeRule.runOnUiThread {
                    activeScreen = longTracker
                    sizeState = 412.dp to 915.dp
                }
                composeRule.waitForIdle()
                composeRule.onNodeWithText("Commit Tracker Log").performScrollTo().assertIsDisplayed()
                val orb312 = composeRule.onNodeWithTag("floating_phi_orb").boundsInRootDp(insideDensity)
                assertTrue(orb312.bottom.value <= 915f - 34f + 0.5f)
            }
        }
    }

    // MARK: - 5. Tier 4 Real-World Workloads & Less-Phi Light/Dark Theme (`T4-01..06`)

    @Test
    fun t401_to_06_realWorldWorkloadsAcrossFourViewportsAndLessPhiLightDarkContract() {
        // Architectural Light + Dark ("Less Phi") Palette Contract
        val light = SelfwarePalette.Light
        val dark = SelfwarePalette.Dark
        assertEquals(Color(0xFFF8F9FA), light.canvas)
        assertEquals(Color(0xFFFFFFFF), light.panel)
        assertEquals(Color(0xFF2563EB), light.accent)
        assertEquals(Color(0xFF3B82F6), light.accentAlt)
        assertEquals(Color(0xFF059669), light.statusVerified)
        assertFalse(light.isDark)

        assertEquals(Color(0xFF0A0C0F), dark.canvas)
        assertEquals(Color(0xFF111418), dark.panel)
        assertEquals(Color(0xFF1F242C), dark.hairline)
        assertEquals(Color(0xFF60A5FA), dark.accent)
        assertEquals(Color(0xFF34D399), dark.statusVerified)
        assertTrue(dark.isDark)

        // Ensure Floating Phi Orb ring uses Cool Steel-Cobalt / Emerald / Slate / Rose (NOT orange/amber)
        val amberOrange = Color(0xFFE07A24)
        for (state in MascotExpressionState.entries) {
            assertFalse(orbRingColor(state, light) == amberOrange)
            assertFalse(orbRingColor(state, dark) == amberOrange)
        }
        assertEquals(Color.White, contrastContentColor(light.accent))
        assertEquals(Color(0xFF0A0C0F), contrastContentColor(dark.accent))
        assertTrue(light.canvas.luminance() > 0.9f)
        assertTrue(dark.canvas.luminance() < 0.02f)

        openSandboxClient("t4-workloads").use { env ->
            // T4-01: Compact 360dp — Private Migraine & Barometric Tracker (tracker_log)
            val t401Res = env.client.voiceCommand("Become a private migraine tracker", null)
            val t401Bundle = requireNotNull(t401Res.bundle)
            assertEquals(AppLayoutTemplate.TRACKER_LOG, t401Bundle.layoutTemplate)
            val t401Dispatch = env.client.dispatchAction(
                appId = t401Bundle.appId,
                actionId = "append_entry",
                inputs = mapOf(
                    "date" to "2026-12-05",
                    "severity" to 7,
                    "trigger" to "barometric drop",
                    "medication" to "Magnesium 400mg",
                    "symptom" to "Visual aura"
                )
            )
            assertTrue(t401Dispatch.ok)
            assertEquals("7", t401Dispatch.renderedState.metrics["avg_severity"])

            // T4-02: Flagship 412dp — BLE Heart Rate Recovery Coach (dashboard_grid) + BLE 0x2A37 + v1->v2 + Undo
            val hr = env.client.decodeBleCharacteristic("2A37", "064A")
            assertTrue(hr.optBoolean("ok", false))
            assertEquals(74, hr.getJSONObject("decoded").getInt("bpm"))
            val t402Bundle = MicroAppBundle(
                appId = "ble_hr_recovery_coach",
                name = "BLE HR Coach",
                version = 1,
                summary = "On-device BLE HR recovery",
                layoutTemplate = AppLayoutTemplate.DASHBOARD_GRID,
                ui = UiNode(
                    id = "hr_grid",
                    kind = UiNodeKind.Grid,
                    gridColumns = ResponsiveColumns(1, 2, 3, 4),
                    children = listOf(
                        UiNode(id = "hr_m1", kind = UiNodeKind.Metric, title = "Heart Rate", value = "74", unit = "bpm"),
                        UiNode(id = "hr_m2", kind = UiNodeKind.Metric, title = "Battery", value = "88", unit = "%"),
                        UiNode(id = "hr_lc", kind = UiNodeKind.LineChart, title = "HR Trend", points = listOf(UiChartPoint("1", "0m", 72.0), UiChartPoint("2", "1m", 74.0)))
                    )
                )
            )

            // T4-03: Foldable 680dp — Home Vitals Hub (master_detail_split) + BLE 0x2A9D
            val wt = env.client.decodeBleCharacteristic("2A9D", "007837")
            assertTrue(wt.optBoolean("ok", false))
            val t403Bundle = MicroAppBundle(
                appId = "home_vitals_hub",
                name = "Home Vitals Hub",
                version = 1,
                summary = "Local vitals & BLE scales",
                layoutTemplate = AppLayoutTemplate.MASTER_DETAIL_SPLIT,
                ui = UiNode(
                    id = "vh_root",
                    kind = UiNodeKind.VStack,
                    children = listOf(
                        UiNode(id = "vh_list", kind = UiNodeKind.List, title = "Vitals", items = listOf(UiListItem("1", "Weight 71.0 kg"))),
                        UiNode(id = "vh_chart", kind = UiNodeKind.LineChart, title = "Trend", points = listOf(UiChartPoint("1", "Mon", 71.0), UiChartPoint("2", "Tue", 70.8)))
                    )
                )
            )

            // T4-04: Tablet 840dp — Pocket ESP32 Field Lab (hardware_console) + USB VID 0x303A allowlist + panic kill-switch
            val nowMs = System.currentTimeMillis()
            val usbGrant = """{"app_id":"pocket_esp32_field_lab","interface":"usb_host","scope":{"kind":"foreground_session"},"granted_at_ms":$nowMs,"expires_at_ms":null,"allowed_ble_services":[],"allowed_usb_vids":[12346],"user_confirmed":true}"""
            assertTrue(env.client.authorizePeripheralGrant(usbGrant).optBoolean("ok", false))
            val usbCmd = """{"cmd":"usb_transfer","device_id":"esp32","endpoint":2,"payload_hex":"aa55","timeout_ms":500}"""
            val allowRes = env.client.authorizePeripheralCommand("pocket_esp32_field_lab", usbCmd, isForeground = true, usbVid = 0x303A)
            assertTrue(allowRes.optBoolean("allowed", false))
            val denyRes = env.client.authorizePeripheralCommand("pocket_esp32_field_lab", usbCmd, isForeground = true, usbVid = 0x1234)
            assertFalse(denyRes.optBoolean("allowed", true))
            assertEquals("usb_vid_not_allowlisted", denyRes.optString("reason"))
            val panicRes = env.client.revokePeripherals(null)
            assertTrue(panicRes.optBoolean("panic_kill_switch", false))

            val t404Bundle = MicroAppBundle(
                appId = "pocket_esp32_field_lab",
                name = "Pocket ESP32 Field Lab",
                version = 1,
                summary = "ESP32-S3 USB telemetry",
                layoutTemplate = AppLayoutTemplate.HARDWARE_CONSOLE,
                ui = UiNode(
                    id = "hw_4col",
                    kind = UiNodeKind.Grid,
                    gridColumns = ResponsiveColumns(1, 2, 3, 4),
                    children = listOf(
                        UiNode(id = "hw1", kind = UiNodeKind.Metric, title = "VID", value = "0x303A"),
                        UiNode(id = "hw2", kind = UiNodeKind.Metric, title = "Frames", value = "2"),
                        UiNode(id = "hw3", kind = UiNodeKind.Table, title = "Packets", columns = listOf("TS", "HEX"), rows = listOf(listOf("10:00", "AA55"))),
                        UiNode(id = "hw4", kind = UiNodeKind.Button, title = "Panic Revoke", action = "panic")
                    )
                )
            )

            // T4-05: FocusStage + #14B8A6 morph
            val focusRes = env.client.voiceCommand("Build a 25m pomodoro focus timer", null)
            val focusApp = requireNotNull(focusRes.bundle)
            assertEquals(AppLayoutTemplate.FOCUS_STAGE, focusApp.layoutTemplate)
            val focusMorphed = env.client.voiceCommand("Change the accent color to #14B8A6", focusApp.appId)
            assertEquals("#14B8A6", focusMorphed.bundle?.accentHex)

            // T4-06: Multi-app encrypted vault isolation (feed_journal + dashboard_grid) + negative amount guardrail
            val journalRes = env.client.voiceCommand("Create a private gratitude journal", null)
            val journalBundle = requireNotNull(journalRes.bundle)
            assertEquals(AppLayoutTemplate.FEED_JOURNAL, journalBundle.layoutTemplate)

            val expenseRes = env.client.voiceCommand("Create a private expense log", null)
            val expenseBundle = requireNotNull(expenseRes.bundle)
            assertEquals(AppLayoutTemplate.DASHBOARD_GRID, expenseBundle.layoutTemplate)

            val badExpense = runCatching {
                env.client.dispatchAction(
                    appId = expenseBundle.appId,
                    actionId = "append_entry",
                    inputs = mapOf("date" to "2026-12-05", "merchant" to "Invalid", "category" to "Test", "amount" to -5.0)
                )
            }
            assertTrue("Negative expense amount (-5.0) must be rejected by guardrail", badExpense.isFailure)

            // Verify zero cloud egress & encrypted ciphertext isolation on disk
            val ledger = env.client.privacyLedger()
            assertEquals(0L, ledger.cloudBytesSent)
            assertTrue(ledger.airGapLocked)
            val dataEnc = File(env.vaultDir, "apps/${t401Bundle.appId}/data.enc")
            assertTrue(dataEnc.exists() && dataEnc.length() > 32L)
            assertFalse(String(dataEnc.readBytes(), Charsets.ISO_8859_1).contains("barometric drop"))

            // Render T4-01 (Light 360dp), T4-02 (Dark 412dp), T4-03 (Light 680dp), T4-04 (Dark 840dp), and T4-06 Switch App transition
            var currentBundle by mutableStateOf(t401Bundle.copy(renderedState = t401Dispatch.renderedState))
            var currentViewport by mutableStateOf(360.dp to 760.dp)
            var isDark by mutableStateOf(false)
            var insideDensity = Density(1f)

            launchHostedCompose(
                content = {
                    val b = currentBundle
                    val (w, h) = currentViewport
                    val darkMode = isDark
                    key(b.appId, w, darkMode) {
                        DeviceConfigurationOverride(DeviceConfigurationOverride.ForcedSize(DpSize(w, h))) {
                            insideDensity = LocalDensity.current
                            SelfwareSubstrateTheme(accentHex = b.accentHex, darkTheme = darkMode) {
                                val vp = ViewportMetrics(w.value, h.value, SafeAreaInsets(top = 28f, bottom = 20f))
                                val ctrl = remember { FloatingPhiOrbController(vp) }
                                CompositionLocalProvider(LocalViewportMetrics provides vp) {
                                    Box(modifier = Modifier.fillMaxSize().background(SelfwareColors.Canvas)) {
                                        SubstrateRenderer(
                                            bundle = b,
                                            appState = emptyMap(),
                                            onStateChanged = { _, _ -> },
                                            onDispatchAction = { _, _, _, _ -> },
                                            onVoicePrompt = {},
                                            onRollback = {},
                                            reduceMotion = true,
                                            viewportMetrics = vp,
                                            modifier = Modifier.fillMaxSize()
                                        )
                                        FloatingPhiOrbOverlay(
                                            controller = ctrl,
                                            phiMood = PhiMood.IDLE,
                                            phiViseme = PhiViseme.REST,
                                            isListening = false,
                                            audioLevel = 0f,
                                            audioBands = emptyList(),
                                            streamingTokenCount = 0,
                                            reduceMotion = true,
                                            thermalThrottled = false,
                                            accentColor = SelfwareColors.Accent,
                                            apps = listOf(journalBundle, expenseBundle, t402Bundle),
                                            activeApp = b,
                                            canUndo = false,
                                            onToggleVoice = {},
                                            onUndo = {},
                                            onSelectApp = { currentBundle = it },
                                            onNewMorph = {},
                                            morphSheetContent = { Text("Morph") },
                                            privacySheetContent = { Text("Privacy") },
                                            modelsSheetContent = { Text("Models") },
                                            modifier = Modifier.fillMaxSize()
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            ) {
                // T4-01 Light 360dp
                composeRule.onNodeWithText(t401Bundle.name).assertIsDisplayed()
                assertZeroFixedChrome()

                // T4-02 Dark 412dp -> 2-column Grid (hr_m1 & hr_m2 side-by-side)
                composeRule.runOnUiThread {
                    currentBundle = t402Bundle
                    currentViewport = 412.dp to 915.dp
                    isDark = true
                }
                composeRule.waitForIdle()
                val hr1 = composeRule.onNodeWithTag("substrate_grid_item_hr_m1").boundsInRootDp(insideDensity)
                val hr2 = composeRule.onNodeWithTag("substrate_grid_item_hr_m2").boundsInRootDp(insideDensity)
                assertEquals(hr1.top.value, hr2.top.value, 1f)
                assertTrue(hr2.left > hr1.right)

                // T4-03 Light 680dp -> MasterDetailSplit side-by-side
                composeRule.runOnUiThread {
                    currentBundle = t403Bundle
                    currentViewport = 680.dp to 820.dp
                    isDark = false
                }
                composeRule.waitForIdle()
                val vhList = composeRule.onNodeWithText("Vitals").boundsInRootDp(insideDensity)
                val vhChart = composeRule.onNodeWithText("Trend").boundsInRootDp(insideDensity)
                assertTrue("Expected side-by-side Home Vitals Hub on 680dp", vhChart.left >= vhList.right)

                // T4-04 Dark 840dp -> 4-column hardware_console Grid
                composeRule.runOnUiThread {
                    currentBundle = t404Bundle
                    currentViewport = 840.dp to 1180.dp
                    isDark = true
                }
                composeRule.waitForIdle()
                val hw1 = composeRule.onNodeWithTag("substrate_grid_item_hw1").boundsInRootDp(insideDensity)
                val hw4 = composeRule.onNodeWithTag("substrate_grid_item_hw4").boundsInRootDp(insideDensity)
                assertEquals(hw1.top.value, hw4.top.value, 1f)
                assertTrue(hw4.left > hw1.right)

                // T4-06 Switch App sheet transitions between journalBundle and expenseBundle cleanly
                composeRule.onNodeWithTag("floating_phi_orb").performClick()
                waitUntilNodeWithTag("radial_ring_overlay")
                composeRule.onNodeWithTag("radial_action_switch_app").performClick()
                waitUntilNodeWithTag("sheet_switch_app")
                composeRule.onNodeWithText(journalBundle.name).performScrollTo().performClick()
                waitUntilTagAbsent("sheet_switch_app")
                composeRule.waitForIdle()
                assertEquals(journalBundle.appId, currentBundle.appId)
            }
        }
    }

    @Test
    fun t301_edgeTuckedTapWakeRadialRingSwitchAppTo3ColFoldableGrid680dp() {
        openSandboxClient("t3-01").use { env ->
            val starter = requireNotNull(env.client.voiceCommand("Become a private migraine tracker", null).bundle)
            val foldableGrid = MicroAppBundle(
                appId = "t301-foldable-dash",
                name = "Foldable Metrics Studio",
                version = 1,
                summary = "3-column foldable dashboard_grid",
                layoutTemplate = AppLayoutTemplate.DASHBOARD_GRID,
                ui = UiNode(
                    id = "fg_grid",
                    kind = UiNodeKind.Grid,
                    gridColumns = ResponsiveColumns(1, 2, 3, 4),
                    spacing = 12f,
                    children = (1..4).map { idx ->
                        UiNode(id = "fg_$idx", kind = UiNodeKind.Metric, title = "Slot $idx", value = "${idx * 10}")
                    }
                )
            )

            var activeApp by mutableStateOf(starter)
            var insideDensity = Density(1f)
            var ctrlRef: FloatingPhiOrbController? = null

            composeRule.mainClock.autoAdvance = false
            try {
                launchHostedCompose(
                    content = {
                        DeviceConfigurationOverride(DeviceConfigurationOverride.ForcedSize(DpSize(680.dp, 820.dp))) {
                            insideDensity = LocalDensity.current
                            SelfwareSubstrateTheme(accentHex = activeApp.accentHex, darkTheme = true) {
                                val vp = ViewportMetrics(680f, 820f, SafeAreaInsets(top = 24f, bottom = 20f))
                                val ctrl = remember { FloatingPhiOrbController(vp) }
                                ctrlRef = ctrl
                                CompositionLocalProvider(LocalViewportMetrics provides vp) {
                                    Box(modifier = Modifier.fillMaxSize().background(SelfwareColors.Canvas)) {
                                        SubstrateRenderer(
                                            bundle = activeApp,
                                            appState = emptyMap(),
                                            onStateChanged = { _, _ -> },
                                            onDispatchAction = { _, _, _, _ -> },
                                            onVoicePrompt = {},
                                            onRollback = {},
                                            reduceMotion = true,
                                            viewportMetrics = vp,
                                            modifier = Modifier.fillMaxSize()
                                        )
                                        FloatingPhiOrbOverlay(
                                            controller = ctrl,
                                            phiMood = PhiMood.IDLE,
                                            phiViseme = PhiViseme.REST,
                                            isListening = false,
                                            audioLevel = 0f,
                                            audioBands = emptyList(),
                                            streamingTokenCount = 0,
                                            reduceMotion = true,
                                            thermalThrottled = false,
                                            accentColor = SelfwareColors.Accent,
                                            apps = listOf(starter, foldableGrid),
                                            activeApp = activeApp,
                                            canUndo = false,
                                            onToggleVoice = {},
                                            onUndo = {},
                                            onSelectApp = { activeApp = it },
                                            onNewMorph = {},
                                            morphSheetContent = { Text("Morph") },
                                            privacySheetContent = { Text("Privacy") },
                                            modelsSheetContent = { Text("Models") },
                                            modifier = Modifier.fillMaxSize()
                                        )
                                    }
                                }
                            }
                        }
                    }
                ) {
                    val ctrl = requireNotNull(ctrlRef)
                    composeRule.mainClock.advanceTimeByFrame()
                    composeRule.mainClock.advanceTimeBy(FloatingPhiOrbController.AUTO_DIM_DELAY_MS + 250L)
                    assertEquals(OrbActivityState.AUTO_DIMMED, ctrl.activityState)
                    composeRule.mainClock.advanceTimeBy(
                        FloatingPhiOrbController.EDGE_TUCK_DELAY_MS - FloatingPhiOrbController.AUTO_DIM_DELAY_MS + 250L
                    )
                    assertEquals(OrbActivityState.EDGE_TUCKED, ctrl.activityState)

                    // Tap tucked orb to wake -> RingOpen -> Switch App -> 3-column dashboard_grid on 680dp
                    composeRule.mainClock.autoAdvance = true
                    composeRule.onNodeWithTag("floating_phi_orb").performClick()
                    waitUntilNodeWithTag("radial_ring_overlay")
                    assertEquals(OrbActivityState.RING_OPEN, ctrl.activityState)
                    composeRule.onNodeWithTag("radial_action_switch_app").performClick()
                    waitUntilNodeWithTag("sheet_switch_app")
                    composeRule.onNodeWithText(foldableGrid.name).performScrollTo().performClick()
                    waitUntilTagAbsent("sheet_switch_app")
                    composeRule.waitForIdle()

                    assertEquals(foldableGrid.appId, activeApp.appId)
                    assertEquals(ViewportClass.FOLDABLE, ViewportClass.fromWidth(680f))
                    val fg1 = composeRule.onNodeWithTag("substrate_grid_item_fg_1").boundsInRootDp(insideDensity)
                    val fg2 = composeRule.onNodeWithTag("substrate_grid_item_fg_2").boundsInRootDp(insideDensity)
                    val fg3 = composeRule.onNodeWithTag("substrate_grid_item_fg_3").boundsInRootDp(insideDensity)
                    val fg4 = composeRule.onNodeWithTag("substrate_grid_item_fg_4").boundsInRootDp(insideDensity)
                    assertEquals(fg1.top.value, fg2.top.value, 1f)
                    assertEquals(fg2.top.value, fg3.top.value, 1f)
                    assertTrue(fg2.left > fg1.right && fg3.left > fg2.right)
                    assertTrue("Expected 4th item on row 2 in 3-col foldable grid", fg4.top >= fg1.bottom)
                    assertFalse(rectsOverlap(fg1, fg2))
                    assertFalse(rectsOverlap(fg2, fg3))
                    assertTrue(fg3.right <= 680.dp)
                }
            } finally {
                composeRule.mainClock.autoAdvance = true
            }
        }
    }

    @Test
    fun t302_morphTypeV1ToV2AndUndoUiMutationAndTemplatePreservation() {
        openSandboxClient("t3-02").use { env ->
            val created = env.client.voiceCommand("Become an encrypted expense log", null)
            val v1 = requireNotNull(created.bundle)
            val afterAppend = env.client.dispatchAction(
                appId = v1.appId,
                actionId = "append_entry",
                inputs = mapOf("date" to "2026-12-06", "merchant" to "Local Market", "category" to "Food", "amount" to 24.5)
            )
            val v1WithData = v1.copy(renderedState = afterAppend.renderedState)
            assertEquals(1, afterAppend.renderedState.recordCounts["expenses"])

            var currentBundle by mutableStateOf(v1WithData)
            var typedText by mutableStateOf("")
            var observedThemeAccent by mutableStateOf(Color.Unspecified)
            var ctrlRef: FloatingPhiOrbController? = null

            launchHostedCompose(
                content = {
                    DeviceConfigurationOverride(DeviceConfigurationOverride.ForcedSize(DpSize(412.dp, 915.dp))) {
                        val b = currentBundle
                        SelfwareSubstrateTheme(accentHex = b.accentHex, darkTheme = true) {
                            observedThemeAccent = SelfwareColors.Accent
                            val vp = ViewportMetrics(412f, 915f, SafeAreaInsets(top = 28f, bottom = 20f))
                            val ctrl = remember { FloatingPhiOrbController(vp) }
                            ctrlRef = ctrl
                            val focusReq = remember { FocusRequester() }
                            Box(modifier = Modifier.fillMaxSize().background(SelfwareColors.Canvas)) {
                                SubstrateRenderer(
                                    bundle = b,
                                    appState = emptyMap(),
                                    onStateChanged = { _, _ -> },
                                    onDispatchAction = { _, _, _, _ -> },
                                    onVoicePrompt = {},
                                    onRollback = {},
                                    reduceMotion = true,
                                    viewportMetrics = vp,
                                    modifier = Modifier.fillMaxSize()
                                )
                                FloatingPhiOrbOverlay(
                                    controller = ctrl,
                                    phiMood = PhiMood.IDLE,
                                    phiViseme = PhiViseme.REST,
                                    isListening = false,
                                    audioLevel = 0f,
                                    audioBands = emptyList(),
                                    streamingTokenCount = 0,
                                    reduceMotion = true,
                                    thermalThrottled = false,
                                    accentColor = SelfwareColors.Accent,
                                    apps = listOf(b),
                                    activeApp = b,
                                    canUndo = b.canRollback,
                                    onToggleVoice = {},
                                    onUndo = {
                                        currentBundle = env.client.rollbackMicroApp(b.appId)
                                    },
                                    onSelectApp = {},
                                    onNewMorph = {},
                                    morphSheetContent = {
                                        MorphTypeSheetContent(
                                            typedInstruction = typedText,
                                            onTypedInstructionChange = { typedText = it },
                                            onSubmitInstruction = { prompt ->
                                                val res = env.client.voiceCommand(prompt, b.appId)
                                                res.bundle?.let { currentBundle = it }
                                                ctrl.dismissSheet()
                                            },
                                            isListening = false,
                                            onToggleVoice = {},
                                            composerFocusRequester = focusReq,
                                            accentColor = SelfwareColors.Accent,
                                            examplePrompts = emptyList(),
                                            voiceStatusBanner = { Text("On-Device · Nominal") }
                                        )
                                    },
                                    privacySheetContent = { Text("Privacy") },
                                    modelsSheetContent = { Text("Models") },
                                    modifier = Modifier.fillMaxSize()
                                )
                            }
                        }
                    }
                }
            ) {
                // Verify v1 initial state
                composeRule.onNodeWithText("v1").performScrollTo().assertIsDisplayed()
                composeRule.onNodeWithText("1 RECORDS").performScrollTo().assertIsDisplayed()
                composeRule.onNodeWithText("Daily Progress").assertDoesNotExist()
                assertEquals(Color(HexColor.parseArgb(v1.accentHex)), observedThemeAccent)

                // Morph v1 -> v2 via Radial Morph/Type sheet
                composeRule.onNodeWithTag("floating_phi_orb").performClick()
                waitUntilNodeWithTag("radial_ring_overlay")
                composeRule.onNodeWithTag("radial_action_morph_type").performClick()
                waitUntilNodeWithTag("sheet_morph_type")
                composeRule.onNodeWithText("Speak or type to morph this app...")
                    .performScrollTo()
                    .performTextInput("Switch the theme to dark violet and add a progress bar")
                submitMorphCommandAndWaitForDismiss()
                composeRule.waitUntil(timeoutMillis = 8_000L) { currentBundle.version == 2 }
                composeRule.waitForIdle()

                assertEquals("#7C3AED", currentBundle.accentHex)
                assertEquals(Color(0xFF7C3AED), observedThemeAccent)
                assertEquals(AppLayoutTemplate.DASHBOARD_GRID, currentBundle.layoutTemplate)
                assertEquals(1, currentBundle.renderedState?.recordCounts?.get("expenses"))
                composeRule.onNodeWithText("v2").performScrollTo().assertIsDisplayed()
                composeRule.onNodeWithText("Daily Progress").performScrollTo().assertIsDisplayed()

                // Undo v2 -> v1 via Radial Ring and verify UI widget removal, accent restoration & record preservation
                composeRule.onNodeWithTag("floating_phi_orb").performClick()
                waitUntilNodeWithTag("radial_ring_overlay")
                composeRule.onNodeWithTag("radial_action_undo").performClick()
                composeRule.waitUntil(timeoutMillis = 8_000L) { currentBundle.version == 1 }
                composeRule.waitForIdle()

                assertEquals(v1.accentHex, currentBundle.accentHex)
                assertEquals(Color(HexColor.parseArgb(v1.accentHex)), observedThemeAccent)
                assertEquals(AppLayoutTemplate.DASHBOARD_GRID, currentBundle.layoutTemplate)
                assertEquals(1, currentBundle.renderedState?.recordCounts?.get("expenses"))
                composeRule.onNodeWithText("v1").performScrollTo().assertIsDisplayed()
                composeRule.onNodeWithText("1 RECORDS").performScrollTo().assertIsDisplayed()
                composeRule.onNodeWithText("Daily Progress").assertDoesNotExist()
            }
        }
    }

    @Test
    fun t303_privacySheetZeroEgressAndHardwareConsoleCompact360VsTablet1024() {
        openSandboxClient("t3-03").use { env ->
            val hwConsole = MicroAppBundle(
                appId = "pocket_esp32_field_lab",
                name = "Pocket ESP32 Field Lab",
                version = 1,
                summary = "Hardware console across compact 360dp & tablet 1024dp",
                layoutTemplate = AppLayoutTemplate.HARDWARE_CONSOLE,
                ui = UiNode(
                    id = "hw_console_grid",
                    kind = UiNodeKind.Grid,
                    gridColumns = ResponsiveColumns(1, 2, 3, 4),
                    spacing = 12f,
                    children = listOf(
                        UiNode(id = "hw_c1", kind = UiNodeKind.Metric, title = "USB VID", value = "0x303A"),
                        UiNode(id = "hw_c2", kind = UiNodeKind.Metric, title = "Transport", value = "USB-C"),
                        UiNode(id = "hw_c3", kind = UiNodeKind.Table, title = "Captured Frames", columns = listOf("SEQ", "HEX"), rows = listOf(listOf("1", "AA55"))),
                        UiNode(id = "hw_c4", kind = UiNodeKind.LineChart, title = "RSSI", points = listOf(UiChartPoint("1", "0s", -48.0), UiChartPoint("2", "1s", -46.0)))
                    )
                )
            )

            var sizeState by mutableStateOf(360.dp to 760.dp)
            var insideDensity = Density(1f)

            launchHostedCompose(
                content = {
                    val (w, h) = sizeState
                    key(w) {
                        DeviceConfigurationOverride(DeviceConfigurationOverride.ForcedSize(DpSize(w, h))) {
                            insideDensity = LocalDensity.current
                            SelfwareSubstrateTheme(darkTheme = true) {
                                val vp = ViewportMetrics(w.value, h.value, SafeAreaInsets(top = 24f, bottom = 20f))
                                val ctrl = remember { FloatingPhiOrbController(vp) }
                                CompositionLocalProvider(LocalViewportMetrics provides vp) {
                                    Box(modifier = Modifier.fillMaxSize().background(SelfwareColors.Canvas)) {
                                        SubstrateRenderer(
                                            bundle = hwConsole,
                                            appState = emptyMap(),
                                            onStateChanged = { _, _ -> },
                                            onDispatchAction = { _, _, _, _ -> },
                                            onVoicePrompt = {},
                                            onRollback = {},
                                            reduceMotion = true,
                                            viewportMetrics = vp,
                                            modifier = Modifier.fillMaxSize()
                                        )
                                        FloatingPhiOrbOverlay(
                                            controller = ctrl,
                                            phiMood = PhiMood.IDLE,
                                            phiViseme = PhiViseme.REST,
                                            isListening = false,
                                            audioLevel = 0f,
                                            audioBands = emptyList(),
                                            streamingTokenCount = 0,
                                            reduceMotion = true,
                                            thermalThrottled = false,
                                            accentColor = SelfwareColors.Accent,
                                            apps = listOf(hwConsole),
                                            activeApp = hwConsole,
                                            canUndo = false,
                                            onToggleVoice = {},
                                            onUndo = {},
                                            onSelectApp = {},
                                            onNewMorph = {},
                                            morphSheetContent = { Text("Morph") },
                                            privacySheetContent = {
                                                PrivacyLedgerScreen(
                                                    ledger = env.client.privacyLedger(),
                                                    airGapHardLock = true,
                                                    sovereignLanPairingEnabled = false,
                                                    strongBoxBacked = false,
                                                    onRefresh = {},
                                                    onPrivacyModeChanged = {},
                                                    client = env.client,
                                                    modifier = Modifier.fillMaxSize()
                                                )
                                            },
                                            modelsSheetContent = { Text("Models") },
                                            modifier = Modifier.fillMaxSize()
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            ) {
                // Open Privacy & Peripherals sheet -> inspect 0 B egress -> dismiss
                composeRule.onNodeWithTag("floating_phi_orb").performClick()
                waitUntilNodeWithTag("radial_ring_overlay")
                composeRule.onNodeWithTag("radial_action_privacy_peripherals").performClick()
                waitUntilNodeWithTag("sheet_privacy_peripherals")
                composeRule.waitUntil(timeoutMillis = 8_000L) {
                    composeRule.onAllNodesWithText("AIR-GAP VERIFIED", substring = true).fetchSemanticsNodes().isNotEmpty()
                }
                composeRule.onAllNodesWithText("AIR-GAP VERIFIED", substring = true).onFirst().performScrollTo()
                waitUntilNodeWithText("AIR-GAP VERIFIED", substring = true)
                composeRule.onAllNodesWithText("0 B").onFirst().performScrollTo().assertIsDisplayed()
                composeRule.onNodeWithContentDescription("Close Privacy & Peripherals").performClick()
                waitUntilTagAbsent("sheet_privacy_peripherals")
                composeRule.waitForIdle()

                // Compact 360dp -> 1-col vertical stack without clipping or overlap
                val c1Compact = composeRule.onNodeWithTag("substrate_grid_item_hw_c1").boundsInRootDp(insideDensity)
                val c2Compact = composeRule.onNodeWithTag("substrate_grid_item_hw_c2").boundsInRootDp(insideDensity)
                val c3Compact = composeRule.onNodeWithTag("substrate_grid_item_hw_c3").boundsInRootDp(insideDensity)
                val c4Compact = composeRule.onNodeWithTag("substrate_grid_item_hw_c4").boundsInRootDp(insideDensity)
                assertTrue(c2Compact.top >= c1Compact.bottom && c3Compact.top >= c2Compact.bottom && c4Compact.top >= c3Compact.bottom)
                assertTrue(c1Compact.right <= 360.dp && c4Compact.right <= 360.dp)

                // Tablet 1024dp -> 4-col horizontal expansion with zero overlap
                composeRule.runOnUiThread { sizeState = 1024.dp to 1280.dp }
                composeRule.waitForIdle()
                val c1Tab = composeRule.onNodeWithTag("substrate_grid_item_hw_c1").boundsInRootDp(insideDensity)
                val c2Tab = composeRule.onNodeWithTag("substrate_grid_item_hw_c2").boundsInRootDp(insideDensity)
                val c3Tab = composeRule.onNodeWithTag("substrate_grid_item_hw_c3").boundsInRootDp(insideDensity)
                val c4Tab = composeRule.onNodeWithTag("substrate_grid_item_hw_c4").boundsInRootDp(insideDensity)
                assertEquals(c1Tab.top.value, c2Tab.top.value, 1f)
                assertEquals(c2Tab.top.value, c3Tab.top.value, 1f)
                assertEquals(c3Tab.top.value, c4Tab.top.value, 1f)
                assertTrue(c2Tab.left > c1Tab.right && c3Tab.left > c2Tab.right && c4Tab.left > c3Tab.right)
                assertTrue(c4Tab.right <= 1024.dp)
            }
        }
    }

    @Test
    fun t306_gridTabGroupChartSwitchAndLiveActionDispatch() {
        openSandboxClient("t3-06").use { env ->
            val bundleJson = """
                {
                  "id": "t306_grid_tabs",
                  "title": "Grid TabGroup Charts",
                  "version": 1,
                  "description": "Grid + TabGroup + LineChart/BarChart + live dispatch",
                  "layout_template": "dashboard_grid",
                  "created_by_model": "deterministic-fallback",
                  "kv_precision": "RotatedQ4_0",
                  "swl_workflow": {
                    "name": "t306_wf",
                    "triggers": [],
                    "actions": [
                      { "type": "AppendRecord", "id": "append_sample", "collection": "samples", "fields": ["date", "value"] },
                      { "type": "ComputeSummary", "id": "sum_count", "source_collection": "samples", "target_metric": "sample_count", "operation": "count" }
                    ],
                    "guardrails": [
                      { "id": "g1", "description": "Airgap", "check": { "type": "ForbidNetworkEgress" } },
                      { "id": "g2", "description": "Local", "check": { "type": "RequireLocalStorageOnly" } }
                    ]
                  },
                  "ui_tree": {
                    "type": "Grid",
                    "id": "t306_grid",
                    "columns": { "compact": 1, "flagship": 2, "foldable": 2, "tablet": 2 },
                    "spacing": 12,
                    "children": [
                      { "type": "Metric", "id": "t306_m", "label": "Samples", "value_key": "sample_count" },
                      {
                        "type": "TabGroup",
                        "id": "t306_tabs",
                        "active_tab_id": "tab_line",
                        "tabs": [
                          {
                            "id": "tab_line",
                            "title": "Trend",
                            "icon": "chart",
                            "content": { "type": "LineChart", "id": "t306_lc", "title": "Sample Line", "series_key": "samples", "x_field": "date", "y_field": "value" }
                          },
                          {
                            "id": "tab_bar",
                            "title": "Breakdown",
                            "icon": "bar",
                            "content": { "type": "BarChart", "id": "t306_bc", "title": "Sample Bars", "collection": "samples", "x_field": "date", "y_field": "value" }
                          }
                        ]
                      },
                      {
                        "type": "Form",
                        "id": "t306_form",
                        "title": "Add Sample",
                        "submit_action_id": "append_sample",
                        "children": [
                          { "type": "NumberInput", "id": "t306_ni", "label": "Reading", "field": "value", "min": 0, "max": 100, "step": 1 },
                          { "type": "Button", "id": "t306_btn", "label": "Record Reading", "action_id": "append_sample" }
                        ]
                      }
                    ]
                  }
                }
            """.trimIndent()
            val seeded = seedBundleInSandbox(env.vaultDir, "Grid tabs", bundleJson)
            env.client.dispatchAction(seeded.appId, "append_sample", mapOf("date" to "2026-12-05", "value" to 10.0))
            val d2 = env.client.dispatchAction(seeded.appId, "append_sample", mapOf("date" to "2026-12-06", "value" to 25.0))
            var activeBundle by mutableStateOf(seeded.copy(renderedState = d2.renderedState))
            var appStateMap by mutableStateOf(mapOf("value" to "40"))

            launchHostedCompose(
                content = {
                    DeviceConfigurationOverride(DeviceConfigurationOverride.ForcedSize(DpSize(412.dp, 915.dp))) {
                        SelfwareSubstrateTheme {
                            SubstrateRenderer(
                                bundle = activeBundle,
                                appState = appStateMap,
                                onStateChanged = { k, v -> appStateMap = appStateMap + (k to v) },
                                onDispatchAction = { actionId, inputs, searchQ, activeTab ->
                                    val res = env.client.dispatchAction(activeBundle.appId, actionId, inputs, searchQ, activeTab)
                                    activeBundle = activeBundle.copy(renderedState = res.renderedState)
                                },
                                onVoicePrompt = {},
                                onRollback = {},
                                reduceMotion = true,
                                viewportMetrics = ViewportMetrics(412f, 915f),
                                modifier = Modifier.fillMaxSize()
                            )
                        }
                    }
                }
            ) {
                composeRule.onNodeWithTag("substrate_grid_t306_grid").assertIsDisplayed()
                composeRule.onNodeWithText("Sample Line").performScrollTo().assertIsDisplayed()
                composeRule.onNodeWithText("2 RECORDS").performScrollTo().assertIsDisplayed()

                // Switch tab in Compose -> BarChart renders
                composeRule.onNodeWithText("Breakdown").performScrollTo().performClick()
                composeRule.waitForIdle()
                composeRule.onNodeWithText("Sample Bars").performScrollTo().assertIsDisplayed()
                composeRule.onNodeWithText("Sample Line").assertDoesNotExist()

                // Switch back and dispatch live action via Form Button
                composeRule.onNodeWithText("Trend").performScrollTo().performClick()
                composeRule.waitForIdle()
                composeRule.onNodeWithText("Sample Line").performScrollTo().assertIsDisplayed()
                composeRule.onNodeWithText("Record Reading").performScrollTo().performClick()
                composeRule.waitUntil(timeoutMillis = 8_000L) {
                    activeBundle.renderedState?.recordCounts?.get("samples") == 3
                }
                composeRule.waitForIdle()
                composeRule.onNodeWithText("3 RECORDS").performScrollTo().assertIsDisplayed()
                assertEquals("3", activeBundle.renderedState?.metrics?.get("sample_count"))
            }
        }
    }

    @Test
    fun t312_trackerLogScrollTextInputAndImeNonOcclusion() {
        val longTracker = MicroAppBundle(
            appId = "t3-12-tracker",
            name = "Long Tracker",
            version = 1,
            summary = "Scroll + keyboard avoidance",
            layoutTemplate = AppLayoutTemplate.TRACKER_LOG,
            ui = UiNode(
                id = "lt_form",
                kind = UiNodeKind.Form,
                title = "Daily Inputs",
                action = "save",
                children = (0 until 10).map { i ->
                    UiNode(id = "lt_ti_$i", kind = UiNodeKind.TextInput, title = "Field $i", stateKey = "f_$i")
                } + listOf(UiNode(id = "lt_btn", kind = UiNodeKind.Button, title = "Commit Tracker Log", action = "save"))
            )
        )

        var appStateMap by mutableStateOf<Map<String, String>>(emptyMap())
        var insideDensity = Density(1f)
        var hostView: View? = null

        launchHostedCompose(
            edgeToEdge = true,
            content = {
                DeviceConfigurationOverride(DeviceConfigurationOverride.ForcedSize(DpSize(412.dp, 915.dp))) {
                    insideDensity = LocalDensity.current
                    hostView = LocalView.current
                    SelfwareSubstrateTheme {
                        val vp = ViewportMetrics(412f, 915f, SafeAreaInsets(top = 59f, bottom = 34f))
                        val ctrl = remember { FloatingPhiOrbController(vp) }
                        CompositionLocalProvider(LocalViewportMetrics provides vp) {
                            Box(modifier = Modifier.fillMaxSize().background(SelfwareColors.Canvas)) {
                                SubstrateRenderer(
                                    bundle = longTracker,
                                    appState = appStateMap,
                                    onStateChanged = { k, v -> appStateMap = appStateMap + (k to v) },
                                    onDispatchAction = { _, _, _, _ -> },
                                    onVoicePrompt = {},
                                    onRollback = {},
                                    reduceMotion = true,
                                    viewportMetrics = vp,
                                    modifier = Modifier.fillMaxSize()
                                )
                                FloatingPhiOrbOverlay(
                                    controller = ctrl,
                                    phiMood = PhiMood.IDLE,
                                    phiViseme = PhiViseme.REST,
                                    isListening = false,
                                    audioLevel = 0f,
                                    audioBands = emptyList(),
                                    streamingTokenCount = 0,
                                    reduceMotion = true,
                                    thermalThrottled = false,
                                    accentColor = SelfwareColors.Accent,
                                    apps = listOf(longTracker),
                                    activeApp = longTracker,
                                    canUndo = false,
                                    onToggleVoice = {},
                                    onUndo = {},
                                    onSelectApp = {},
                                    onNewMorph = {},
                                    morphSheetContent = { Text("Morph") },
                                    privacySheetContent = { Text("Privacy") },
                                    modelsSheetContent = { Text("Models") },
                                    modifier = Modifier.fillMaxSize()
                                )
                            }
                        }
                    }
                }
            }
        ) {
            composeRule.onNodeWithText("Field 9").performScrollTo().performClick()
            composeRule.onNodeWithText("Field 9").performTextInput("last entry")
            composeRule.waitForIdle()
            assertEquals("last entry", appStateMap["f_9"])

            // Dispatch active 280dp IME inset and verify focused TextInput, Commit button, and Orb clear the IME top edge
            val imeDp = 280f
            val view = requireNotNull(hostView)
            val imePx = (imeDp * insideDensity.density).roundToInt()
            composeRule.runOnUiThread {
                dispatchImeInset(view, imePx)
            }
            composeRule.waitForIdle()
            composeRule.onNodeWithText("Commit Tracker Log").performScrollTo().assertIsDisplayed()
            val commitBounds = composeRule.onNodeWithText("Commit Tracker Log").boundsInRootDp(insideDensity)
            val field9Bounds = composeRule.onNodeWithText("Field 9").boundsInRootDp(insideDensity)
            val orbBounds = composeRule.onNodeWithTag("floating_phi_orb").boundsInRootDp(insideDensity)

            assertTrue(
                "T3-12 M3 bug: Commit Tracker Log occluded by ${imeDp}dp IME (bottom=${commitBounds.bottom} > ${915f - imeDp})",
                commitBounds.bottom.value <= 915f - imeDp + 1f
            )
            assertTrue(
                "T3-12 M3 bug: Field 9 occluded by ${imeDp}dp IME (bottom=${field9Bounds.bottom} > ${915f - imeDp})",
                field9Bounds.bottom.value <= 915f - imeDp + 1f
            )
            assertTrue(
                "T3-12 M3 bug: Floating Phi Orb occluded by ${imeDp}dp IME (bottom=${orbBounds.bottom} > ${915f - imeDp})",
                orbBounds.bottom.value <= 915f - imeDp + 1f
            )
        }
    }

    @Test
    fun t402_bleHeartRateCoachFlagship412DragMorphPercentOfGoalUndoAndBleDecoders() {
        openSandboxClient("t4-02").use { env ->
            // Decode BLE 0x2A37 (Heart Rate) & 0x2A19 (Battery Level)
            val hr = env.client.decodeBleCharacteristic("2A37", "064A")
            assertTrue(hr.optBoolean("ok", false))
            assertEquals(74, hr.getJSONObject("decoded").getInt("bpm"))
            val bat = env.client.decodeBleCharacteristic("2A19", "58")
            assertTrue(bat.optBoolean("ok", false))
            assertEquals(88, bat.getJSONObject("decoded").getInt("battery_percent"))

            val hrJson = """
                {
                  "id": "ble_hr_recovery_coach",
                  "title": "BLE HR Coach",
                  "version": 1,
                  "description": "On-device BLE HR recovery coach",
                  "accent_hex": "#EF4444",
                  "layout_template": "dashboard_grid",
                  "created_by_model": "deterministic-fallback",
                  "kv_precision": "RotatedQ4_0",
                  "swl_workflow": {
                    "name": "ble_hr_wf",
                    "triggers": [],
                    "actions": [
                      { "type": "AppendRecord", "id": "log_hr_sample", "collection": "hr_samples", "fields": ["elapsed_s", "bpm", "strap_battery_pct"] },
                      { "type": "ComputeSummary", "id": "sum_latest_bpm", "source_collection": "hr_samples", "target_metric": "latest_bpm", "operation": "latest" },
                      { "type": "ComputeSummary", "id": "sum_zone_pct", "source_collection": "hr_samples", "target_metric": "zone_pct", "operation": { "percent_of_goal": { "goal": 165.0 } } }
                    ],
                    "guardrails": [
                      { "id": "gr_airgap", "description": "Airgap", "check": { "type": "ForbidNetworkEgress" } },
                      { "id": "gr_local", "description": "Local", "check": { "type": "RequireLocalStorageOnly" } }
                    ]
                  },
                  "ui_tree": {
                    "type": "Grid",
                    "id": "hr_grid",
                    "columns": { "compact": 1, "flagship": 2, "foldable": 3, "tablet": 4 },
                    "spacing": 12,
                    "children": [
                      { "type": "Metric", "id": "hr_m1", "label": "Heart Rate", "value_key": "latest_bpm", "unit": "bpm" },
                      { "type": "Metric", "id": "hr_m2", "label": "Battery", "value_key": "strap_battery_pct", "unit": "%" },
                      { "type": "ProgressBar", "id": "hr_pb", "label": "Zone Ceiling", "value_key": "latest_bpm", "goal": 165.0, "unit": "bpm" },
                      { "type": "LineChart", "id": "hr_lc", "title": "HR Trend", "series_key": "hr_samples", "x_field": "elapsed_s", "y_field": "bpm" }
                    ]
                  }
                }
            """.trimIndent()
            val v1 = seedBundleInSandbox(env.vaultDir, "BLE HR Coach", hrJson)
            val d1 = env.client.dispatchAction(
                v1.appId,
                "log_hr_sample",
                mapOf("elapsed_s" to 10, "bpm" to 74, "strap_battery_pct" to 88)
            )
            assertEquals("74", d1.renderedState.metrics["latest_bpm"])
            val pctRes = env.client.dispatchAction(v1.appId, "sum_zone_pct", emptyMap())
            val zonePct = pctRes.renderedState.metrics["zone_pct"]?.toDoubleOrNull() ?: 0.0
            assertTrue("Expected PercentOfGoal ~44.8%, got $zonePct", zonePct in 44.0..46.0)

            var activeBundle by mutableStateOf(v1.copy(renderedState = pctRes.renderedState))
            var typedText by mutableStateOf("")
            var insideDensity = Density(1f)
            var ctrlRef: FloatingPhiOrbController? = null

            launchHostedCompose(
                content = {
                    DeviceConfigurationOverride(DeviceConfigurationOverride.ForcedSize(DpSize(412.dp, 915.dp))) {
                        insideDensity = LocalDensity.current
                        val b = activeBundle
                        SelfwareSubstrateTheme(accentHex = b.accentHex, darkTheme = true) {
                            val vp = ViewportMetrics(412f, 915f, SafeAreaInsets(top = 59f, bottom = 34f))
                            val ctrl = remember { FloatingPhiOrbController(vp) }
                            ctrlRef = ctrl
                            val focusReq = remember { FocusRequester() }
                            Box(modifier = Modifier.fillMaxSize().background(SelfwareColors.Canvas)) {
                                SubstrateRenderer(
                                    bundle = b,
                                    appState = mapOf("strap_battery_pct" to "88"),
                                    onStateChanged = { _, _ -> },
                                    onDispatchAction = { _, _, _, _ -> },
                                    onVoicePrompt = {},
                                    onRollback = {},
                                    reduceMotion = true,
                                    viewportMetrics = vp,
                                    modifier = Modifier.fillMaxSize()
                                )
                                FloatingPhiOrbOverlay(
                                    controller = ctrl,
                                    phiMood = PhiMood.IDLE,
                                    phiViseme = PhiViseme.REST,
                                    isListening = false,
                                    audioLevel = 0f,
                                    audioBands = emptyList(),
                                    streamingTokenCount = 0,
                                    reduceMotion = true,
                                    thermalThrottled = false,
                                    accentColor = SelfwareColors.Accent,
                                    apps = listOf(b),
                                    activeApp = b,
                                    canUndo = b.canRollback,
                                    onToggleVoice = {},
                                    onUndo = { activeBundle = env.client.rollbackMicroApp(b.appId) },
                                    onSelectApp = {},
                                    onNewMorph = {},
                                    morphSheetContent = {
                                        MorphTypeSheetContent(
                                            typedInstruction = typedText,
                                            onTypedInstructionChange = { typedText = it },
                                            onSubmitInstruction = { prompt ->
                                                val res = env.client.voiceCommand(prompt, b.appId)
                                                res.bundle?.let { activeBundle = it }
                                                ctrl.dismissSheet()
                                            },
                                            isListening = false,
                                            onToggleVoice = {},
                                            composerFocusRequester = focusReq,
                                            accentColor = SelfwareColors.Accent,
                                            examplePrompts = emptyList(),
                                            voiceStatusBanner = { Text("On-Device · Nominal") }
                                        )
                                    },
                                    privacySheetContent = { Text("Privacy") },
                                    modelsSheetContent = { Text("Models") },
                                    modifier = Modifier.fillMaxSize()
                                )
                            }
                        }
                    }
                }
            ) {
                val ctrl = requireNotNull(ctrlRef)
                val hr1 = composeRule.onNodeWithTag("substrate_grid_item_hr_m1").boundsInRootDp(insideDensity)
                val hr2 = composeRule.onNodeWithTag("substrate_grid_item_hr_m2").boundsInRootDp(insideDensity)
                assertTrue("Safe-area top=59 breached: $hr1", hr1.top.value >= 59f - 0.5f)
                assertEquals(hr1.top.value, hr2.top.value, 1f)
                assertTrue(hr2.left > hr1.right)

                // Drag orb across screen to leading edge & verify safe area top=59, bottom=34
                val dragSpanPx = (412f * 0.8f) * insideDensity.density
                composeRule.onNodeWithTag("floating_phi_orb").performTouchInput {
                    down(center)
                    moveBy(Offset(-dragSpanPx, 0f))
                    up()
                }
                composeRule.waitForIdle()
                assertEquals(OrbEdge.LEADING, ctrl.position.edge)
                val orbLeading = composeRule.onNodeWithTag("floating_phi_orb").boundsInRootDp(insideDensity)
                assertTrue(orbLeading.top.value >= 59f - 0.5f && orbLeading.bottom.value <= 915f - 34f + 0.5f)

                // Radial Morph/Type v1 -> v2
                composeRule.onNodeWithTag("floating_phi_orb").performClick()
                waitUntilNodeWithTag("radial_ring_overlay")
                composeRule.onNodeWithTag("radial_action_morph_type").performClick()
                waitUntilNodeWithTag("sheet_morph_type")
                composeRule.onNodeWithText("Speak or type to morph this app...")
                    .performScrollTo()
                    .performTextInput("Switch the theme to dark violet and add a progress bar")
                submitMorphCommandAndWaitForDismiss()
                composeRule.waitUntil(timeoutMillis = 8_000L) { activeBundle.version == 2 }
                composeRule.waitForIdle()
                assertEquals("#7C3AED", activeBundle.accentHex)
                composeRule.onNodeWithText("Daily Progress").performScrollTo().assertIsDisplayed()

                // Open Radial Ring and verify safe-area clamping at top=59, bottom=34, then Undo -> v1
                composeRule.onNodeWithTag("floating_phi_orb").performClick()
                waitUntilNodeWithTag("radial_ring_overlay")
                assertRingOverlayGeometryAndNonOverlap(412.dp, 915.dp, SafeAreaInsets(top = 59f, bottom = 34f), insideDensity, "T4-02")
                composeRule.onNodeWithTag("radial_action_undo").performClick()
                composeRule.waitUntil(timeoutMillis = 8_000L) { activeBundle.version == 1 }
                composeRule.waitForIdle()
                assertEquals("#EF4444", activeBundle.accentHex)
                assertEquals(1, activeBundle.renderedState?.recordCounts?.get("hr_samples"))
                composeRule.onNodeWithText("Daily Progress").assertDoesNotExist()
            }
        }
    }

    @Test
    fun t403_homeVitalsHubFoldable680UpdateRecordMinMaxCsvAndBleAudit() {
        openSandboxClient("t4-03").use { env ->
            val wt = env.client.decodeBleCharacteristic("2A9D", "007837")
            assertTrue(wt.optBoolean("ok", false))
            val temp = env.client.decodeBleCharacteristic("2A1C", "006E0100FF")
            assertTrue(temp.optBoolean("ok", false))
            assertEquals(36.6, temp.getJSONObject("decoded").getDouble("temperature_c"), 0.05)

            val nowMs = System.currentTimeMillis()
            val bleGrant = """{"app_id":"home_vitals_hub","interface":"ble_gatt","scope":{"kind":"single_shot"},"granted_at_ms":$nowMs,"expires_at_ms":null,"allowed_ble_services":["181D","1809"],"allowed_usb_vids":[],"user_confirmed":true}"""
            assertTrue(env.client.authorizePeripheralGrant(bleGrant).optBoolean("ok", false))
            val allowScale = env.client.authorizePeripheralCommand(
                "home_vitals_hub",
                """{"cmd":"ble_scan","service_uuids":["181D"],"timeout_ms":1000}""",
                isForeground = true
            )
            assertTrue(allowScale.optBoolean("allowed", false))
            val denyOther = env.client.authorizePeripheralCommand(
                "home_vitals_hub",
                """{"cmd":"ble_scan","service_uuids":["180D"],"timeout_ms":1000}""",
                isForeground = true
            )
            assertFalse(denyOther.optBoolean("allowed", true))
            val audit = env.client.peripheralAuditJson()
            assertFalse(audit.optBoolean("airgap_verified", true))
            assertTrue(audit.getJSONArray("audit").length() >= 3)

            val vitalsJson = """
                {
                  "id": "home_vitals_hub",
                  "title": "Home Vitals Hub",
                  "version": 1,
                  "description": "Local vitals & BLE scales",
                  "accent_hex": "#3B82F6",
                  "layout_template": "master_detail_split",
                  "created_by_model": "deterministic-fallback",
                  "kv_precision": "RotatedQ4_0",
                  "swl_workflow": {
                    "name": "vitals_wf",
                    "triggers": [],
                    "actions": [
                      { "type": "AppendRecord", "id": "append_weight", "collection": "weight_log", "fields": ["id", "date", "weight_kg"] },
                      { "type": "UpdateRecord", "id": "update_weight", "collection": "weight_log", "key_field": "id", "fields": ["weight_kg"] },
                      { "type": "AppendRecord", "id": "append_temp", "collection": "temp_log", "fields": ["id", "date", "temp_c"] },
                      { "type": "ComputeSummary", "id": "compute_min_weight", "source_collection": "weight_log", "target_metric": "min_weight_kg", "operation": "min" },
                      { "type": "ComputeSummary", "id": "compute_max_temp", "source_collection": "temp_log", "target_metric": "max_temp_c", "operation": "max" },
                      { "type": "ExportLocalFile", "id": "export_vitals_csv", "collection": "weight_log", "format": "csv" }
                    ],
                    "guardrails": [
                      { "id": "gr_airgap", "description": "Airgap", "check": { "type": "ForbidNetworkEgress" } },
                      { "id": "gr_local", "description": "Local", "check": { "type": "RequireLocalStorageOnly" } }
                    ]
                  },
                  "ui_tree": {
                    "type": "VStack",
                    "id": "vh_root",
                    "children": [
                      { "type": "List", "id": "vh_list", "title": "Vitals", "collection": "weight_log", "item_template": { "type": "Text", "id": "vh_row", "content": "{{date}}: {{weight_kg}}" } },
                      { "type": "LineChart", "id": "vh_chart", "title": "Trend", "series_key": "weight_log", "x_field": "date", "y_field": "weight_kg" }
                    ]
                  }
                }
            """.trimIndent()
            val seeded = seedBundleInSandbox(env.vaultDir, "Home Vitals Hub", vitalsJson)
            val w1 = env.client.dispatchAction(seeded.appId, "append_weight", mapOf("id" to "w_1", "date" to "2026-12-05", "weight_kg" to 71.0))
            env.client.dispatchAction(seeded.appId, "append_weight", mapOf("id" to "w_2", "date" to "2026-12-06", "weight_kg" to 72.5))
            assertEquals("71", w1.renderedState.metrics["min_weight_kg"])
            val wUpd = env.client.dispatchAction(seeded.appId, "update_weight", mapOf("id" to "w_1", "weight_kg" to 70.2))
            assertEquals("70.20", wUpd.renderedState.metrics["min_weight_kg"])

            env.client.dispatchAction(seeded.appId, "append_temp", mapOf("id" to "t_1", "date" to "2026-12-05", "temp_c" to 36.6))
            val t2 = env.client.dispatchAction(seeded.appId, "append_temp", mapOf("id" to "t_2", "date" to "2026-12-06", "temp_c" to 37.4))
            assertEquals("37.40", t2.renderedState.metrics["max_temp_c"])

            val csvRes = env.client.dispatchAction(seeded.appId, "export_vitals_csv", emptyMap())
            val csvPath = requireNotNull(csvRes.exportPath)
            val csvFile = File(csvPath)
            assertTrue("CSV export missing: $csvPath", csvFile.exists() && csvFile.readText().contains("70.2"))

            var insideDensity = Density(1f)
            launchHostedCompose(
                content = {
                    DeviceConfigurationOverride(DeviceConfigurationOverride.ForcedSize(DpSize(680.dp, 820.dp))) {
                        insideDensity = LocalDensity.current
                        SelfwareSubstrateTheme(accentHex = seeded.accentHex, darkTheme = false) {
                            val vp = ViewportMetrics(680f, 820f, SafeAreaInsets(top = 24f, bottom = 20f))
                            val ctrl = remember { FloatingPhiOrbController(vp) }
                            Box(modifier = Modifier.fillMaxSize().background(SelfwareColors.Canvas)) {
                                SubstrateRenderer(
                                    bundle = seeded.copy(renderedState = t2.renderedState),
                                    appState = emptyMap(),
                                    onStateChanged = { _, _ -> },
                                    onDispatchAction = { _, _, _, _ -> },
                                    onVoicePrompt = {},
                                    onRollback = {},
                                    reduceMotion = true,
                                    viewportMetrics = vp,
                                    modifier = Modifier.fillMaxSize()
                                )
                                FloatingPhiOrbOverlay(
                                    controller = ctrl,
                                    phiMood = PhiMood.IDLE,
                                    phiViseme = PhiViseme.REST,
                                    isListening = false,
                                    audioLevel = 0f,
                                    audioBands = emptyList(),
                                    streamingTokenCount = 0,
                                    reduceMotion = true,
                                    thermalThrottled = false,
                                    accentColor = SelfwareColors.Accent,
                                    apps = listOf(seeded),
                                    activeApp = seeded,
                                    canUndo = false,
                                    onToggleVoice = {},
                                    onUndo = {},
                                    onSelectApp = {},
                                    onNewMorph = {},
                                    morphSheetContent = { Text("Morph") },
                                    privacySheetContent = {
                                        PrivacyLedgerScreen(
                                            ledger = env.client.privacyLedger(),
                                            airGapHardLock = true,
                                            sovereignLanPairingEnabled = false,
                                            strongBoxBacked = false,
                                            onRefresh = {},
                                            onPrivacyModeChanged = {},
                                            client = env.client,
                                            modifier = Modifier.fillMaxSize()
                                        )
                                    },
                                    modelsSheetContent = { Text("Models") },
                                    modifier = Modifier.fillMaxSize()
                                )
                            }
                        }
                    }
                }
            ) {
                val vhList = composeRule.onNodeWithText("Vitals").boundsInRootDp(insideDensity)
                val vhChart = composeRule.onNodeWithText("Trend").boundsInRootDp(insideDensity)
                assertTrue("Expected side-by-side master_detail_split on 680dp", vhChart.left >= vhList.right)

                composeRule.onNodeWithTag("floating_phi_orb").performClick()
                waitUntilNodeWithTag("radial_ring_overlay")
                composeRule.onNodeWithTag("radial_action_privacy_peripherals").performClick()
                waitUntilNodeWithTag("sheet_privacy_peripherals")
                composeRule.waitUntil(timeoutMillis = 8_000L) {
                    composeRule.onAllNodesWithText("AIR-GAP VERIFIED", substring = true).fetchSemanticsNodes().isNotEmpty()
                }
                composeRule.onAllNodesWithText("AIR-GAP VERIFIED", substring = true).onFirst().performScrollTo()
                waitUntilNodeWithText("AIR-GAP VERIFIED", substring = true)
                composeRule.onNodeWithContentDescription("Close Privacy & Peripherals").performClick()
                waitUntilTagAbsent("sheet_privacy_peripherals")
            }
        }
    }

    @Test
    fun t405_focusStageOrbLifecycleMainClockTimerAndProgressUpdate() {
        openSandboxClient("t4-05").use { env ->
            val pacerJson = """
                {
                  "id": "tactile_focus_pacer",
                  "title": "Tactile Focus Pacer",
                  "version": 1,
                  "description": "FocusStage timer and progress coach",
                  "accent_hex": "#3B82F6",
                  "layout_template": "focus_stage",
                  "created_by_model": "deterministic-fallback",
                  "kv_precision": "RotatedQ4_0",
                  "swl_workflow": {
                    "name": "pacer_wf",
                    "triggers": [],
                    "actions": [
                      { "type": "AppendRecord", "id": "append_entry", "collection": "sessions", "fields": ["date", "minutes", "completed"] },
                      { "type": "ComputeSummary", "id": "sum_mins", "source_collection": "sessions", "target_metric": "minutes_today", "operation": "sum" },
                      { "type": "ComputeSummary", "id": "sum_streak", "source_collection": "sessions", "target_metric": "focus_streak", "operation": "streak" }
                    ],
                    "guardrails": [
                      { "id": "gr_airgap", "description": "Airgap", "check": { "type": "ForbidNetworkEgress" } },
                      { "id": "gr_local", "description": "Local", "check": { "type": "RequireLocalStorageOnly" } }
                    ]
                  },
                  "ui_tree": {
                    "type": "VStack",
                    "id": "fp_root",
                    "children": [
                      {
                        "type": "HStack",
                        "id": "fp_kpis",
                        "wrap_on_compact": true,
                        "children": [
                          { "type": "Metric", "id": "fp_m1", "label": "Streak", "value_key": "focus_streak", "unit": "sessions" },
                          { "type": "Metric", "id": "fp_m2", "label": "Today", "value_key": "minutes_today", "unit": "min" }
                        ]
                      },
                      { "type": "ProgressBar", "id": "fp_pb", "label": "Daily Deep Focus Goal", "value_key": "minutes_today", "goal": 120.0, "unit": "min" },
                      { "type": "Timer", "id": "fp_tm", "label": "Focus Block", "duration_seconds": 5, "on_complete_action_id": "append_entry" }
                    ]
                  }
                }
            """.trimIndent()
            val v1 = seedBundleInSandbox(env.vaultDir, "Focus pacer", pacerJson)
            var activeBundle by mutableStateOf(v1)
            var typedText by mutableStateOf("")
            var ctrlRef: FloatingPhiOrbController? = null

            composeRule.mainClock.autoAdvance = false
            try {
                launchHostedCompose(
                    content = {
                        DeviceConfigurationOverride(DeviceConfigurationOverride.ForcedSize(DpSize(412.dp, 915.dp))) {
                            val b = activeBundle
                            SelfwareSubstrateTheme(accentHex = b.accentHex, darkTheme = true) {
                                val vp = ViewportMetrics(412f, 915f, SafeAreaInsets(top = 28f, bottom = 20f))
                                val ctrl = remember { FloatingPhiOrbController(vp) }
                                ctrlRef = ctrl
                                val focusReq = remember { FocusRequester() }
                                Box(modifier = Modifier.fillMaxSize().background(SelfwareColors.Canvas)) {
                                    SubstrateRenderer(
                                        bundle = b,
                                        appState = emptyMap(),
                                        onStateChanged = { _, _ -> },
                                        onDispatchAction = { actionId, inputs, _, _ ->
                                            val minutes = (inputs["elapsed_seconds"] as? Number)?.toDouble()?.coerceAtLeast(30.0) ?: 30.0
                                            val res = env.client.dispatchAction(
                                                b.appId,
                                                actionId,
                                                mapOf("date" to "2026-12-06", "minutes" to minutes, "completed" to true)
                                            )
                                            activeBundle = activeBundle.copy(renderedState = res.renderedState)
                                        },
                                        onVoicePrompt = {},
                                        onRollback = {},
                                        reduceMotion = true,
                                        viewportMetrics = vp,
                                        modifier = Modifier.fillMaxSize()
                                    )
                                    FloatingPhiOrbOverlay(
                                        controller = ctrl,
                                        phiMood = PhiMood.IDLE,
                                        phiViseme = PhiViseme.REST,
                                        isListening = false,
                                        audioLevel = 0f,
                                        audioBands = emptyList(),
                                        streamingTokenCount = 0,
                                        reduceMotion = true,
                                        thermalThrottled = false,
                                        accentColor = SelfwareColors.Accent,
                                        apps = listOf(b),
                                        activeApp = b,
                                        canUndo = false,
                                        onToggleVoice = {},
                                        onUndo = {},
                                        onSelectApp = {},
                                        onNewMorph = {},
                                        morphSheetContent = {
                                            MorphTypeSheetContent(
                                                typedInstruction = typedText,
                                                onTypedInstructionChange = { typedText = it },
                                                onSubmitInstruction = { prompt ->
                                                    val res = env.client.voiceCommand(prompt, b.appId)
                                                    res.bundle?.let { morphed ->
                                                        activeBundle = morphed.copy(renderedState = activeBundle.renderedState)
                                                    }
                                                    ctrl.dismissSheet()
                                                },
                                                isListening = false,
                                                onToggleVoice = {},
                                                composerFocusRequester = focusReq,
                                                accentColor = SelfwareColors.Accent,
                                                examplePrompts = emptyList(),
                                                voiceStatusBanner = { Text("On-Device · Nominal") }
                                            )
                                        },
                                        privacySheetContent = { Text("Privacy") },
                                        modelsSheetContent = { Text("Models") },
                                        modifier = Modifier.fillMaxSize()
                                    )
                                }
                            }
                        }
                    }
                ) {
                    val ctrl = requireNotNull(ctrlRef)
                    composeRule.mainClock.advanceTimeByFrame()
                    composeRule.onNodeWithText("00:05").assertIsDisplayed()
                    assertZeroFixedChrome()

                    // Exercise OrbActivityState ACTIVE -> AUTO_DIMMED -> EDGE_TUCKED via mainClock
                    composeRule.mainClock.advanceTimeBy(FloatingPhiOrbController.AUTO_DIM_DELAY_MS + 250L)
                    assertEquals(OrbActivityState.AUTO_DIMMED, ctrl.activityState)
                    composeRule.mainClock.advanceTimeBy(
                        FloatingPhiOrbController.EDGE_TUCK_DELAY_MS - FloatingPhiOrbController.AUTO_DIM_DELAY_MS + 250L
                    )
                    assertEquals(OrbActivityState.EDGE_TUCKED, ctrl.activityState)

                    // Tap tucked orb -> Wake + RingOpen -> Morph accent to #14B8A6
                    composeRule.mainClock.autoAdvance = true
                    composeRule.onNodeWithTag("floating_phi_orb").performClick()
                    waitUntilNodeWithTag("radial_ring_overlay")
                    composeRule.onNodeWithTag("radial_action_morph_type").performClick()
                    waitUntilNodeWithTag("sheet_morph_type")
                    composeRule.onNodeWithText("Speak or type to morph this app...")
                        .performScrollTo()
                        .performTextInput("Change the accent color to #14B8A6")
                    submitMorphCommandAndWaitForDismiss()
                    composeRule.waitUntil(timeoutMillis = 8_000L) { activeBundle.accentHex == "#14B8A6" }

                    // Start Timer, advance 2 seconds via mainClock, save session -> verify ProgressBar & Metric update
                    composeRule.mainClock.autoAdvance = false
                    composeRule.onNodeWithText("Start").performClick()
                    repeat(2) {
                        composeRule.mainClock.advanceTimeBy(1_050L)
                        composeRule.mainClock.advanceTimeByFrame()
                    }
                    composeRule.onNodeWithText("00:03").assertIsDisplayed()
                    composeRule.mainClock.autoAdvance = true
                    composeRule.onNodeWithText("Save Session (2s)").performClick()
                    composeRule.waitUntil(timeoutMillis = 8_000L) {
                        activeBundle.renderedState?.recordCounts?.get("sessions") == 1
                    }
                    composeRule.waitForIdle()
                    assertEquals("30", activeBundle.renderedState?.metrics?.get("minutes_today"))
                    assertEquals("1", activeBundle.renderedState?.metrics?.get("focus_streak"))
                    composeRule.onNodeWithText("30 / 120 min").performScrollTo().assertIsDisplayed()
                }
            } finally {
                composeRule.mainClock.autoAdvance = true
            }
        }
    }

    @Test
    fun t406_journalSearchBarLiveFilteringAndCrossAppRollbackIsolation() {
        openSandboxClient("t4-06").use { env ->
            val journalV1 = requireNotNull(env.client.voiceCommand("Create a private gratitude journal", null).bundle)
            val expenseV1 = requireNotNull(env.client.voiceCommand("Create a private expense log", null).bundle)

            val e1 = env.client.dispatchAction(
                expenseV1.appId,
                "append_entry",
                mapOf("date" to "2026-12-06", "merchant" to "Coffee Shop", "category" to "Dining", "amount" to 4.75)
            )
            assertEquals(1, e1.renderedState.recordCounts["expenses"])
            assertTrue(
                runCatching {
                    env.client.dispatchAction(
                        expenseV1.appId,
                        "append_entry",
                        mapOf("date" to "2026-12-06", "merchant" to "Bad", "category" to "Other", "amount" to -5.0)
                    )
                }.isFailure
            )

            env.client.dispatchAction(
                journalV1.appId,
                "append_entry",
                mapOf("date" to "2026-12-05", "mood" to "Energized", "energy" to 8, "note" to "Sunny morning walk")
            )
            val j2 = env.client.dispatchAction(
                journalV1.appId,
                "append_entry",
                mapOf("date" to "2026-12-06", "mood" to "Calm", "energy" to 6, "note" to "Quiet evening chapter")
            )
            assertEquals(2, j2.renderedState.recordCounts["entries"])

            // Edit journal v1 -> v2, then rollback journal v2 -> v1 and verify expenseV1 is untouched
            val journalV2 = requireNotNull(env.client.voiceCommand("Add a progress bar", journalV1.appId).bundle)
            assertEquals(2, journalV2.version)
            val journalRolled = env.client.rollbackMicroApp(journalV1.appId)
            assertEquals(1, journalRolled.version)
            assertEquals(2, journalRolled.renderedState?.recordCounts?.get("entries"))
            val untouchedExpense = env.client.getMicroApp(expenseV1.appId)
            assertEquals(1, untouchedExpense.version)
            assertEquals(1, untouchedExpense.renderedState?.recordCounts?.get("expenses"))

            var activeBundle by mutableStateOf(journalRolled)
            var appStateMap by mutableStateOf<Map<String, String>>(emptyMap())

            launchHostedCompose(
                content = {
                    DeviceConfigurationOverride(DeviceConfigurationOverride.ForcedSize(DpSize(412.dp, 915.dp))) {
                        val b = activeBundle
                        SelfwareSubstrateTheme(accentHex = b.accentHex, darkTheme = false) {
                            val vp = ViewportMetrics(412f, 915f, SafeAreaInsets(top = 24f, bottom = 20f))
                            val ctrl = remember { FloatingPhiOrbController(vp) }
                            Box(modifier = Modifier.fillMaxSize().background(SelfwareColors.Canvas)) {
                                SubstrateRenderer(
                                    bundle = b,
                                    appState = appStateMap,
                                    onStateChanged = { k, v -> appStateMap = appStateMap + (k to v) },
                                    onDispatchAction = { _, _, _, _ -> },
                                    onVoicePrompt = {},
                                    onRollback = {},
                                    reduceMotion = true,
                                    viewportMetrics = vp,
                                    modifier = Modifier.fillMaxSize()
                                )
                                FloatingPhiOrbOverlay(
                                    controller = ctrl,
                                    phiMood = PhiMood.IDLE,
                                    phiViseme = PhiViseme.REST,
                                    isListening = false,
                                    audioLevel = 0f,
                                    audioBands = emptyList(),
                                    streamingTokenCount = 0,
                                    reduceMotion = true,
                                    thermalThrottled = false,
                                    accentColor = SelfwareColors.Accent,
                                    apps = listOf(journalRolled, untouchedExpense),
                                    activeApp = b,
                                    canUndo = false,
                                    onToggleVoice = {},
                                    onUndo = {},
                                    onSelectApp = { activeBundle = it },
                                    onNewMorph = {},
                                    morphSheetContent = { Text("Morph") },
                                    privacySheetContent = { Text("Privacy") },
                                    modelsSheetContent = { Text("Models") },
                                    modifier = Modifier.fillMaxSize()
                                )
                            }
                        }
                    }
                }
            ) {
                composeRule.onNodeWithText("mood: Energized", substring = true).performScrollTo().assertIsDisplayed()
                composeRule.onNodeWithText("mood: Calm", substring = true).performScrollTo().assertIsDisplayed()

                // Live SearchBar filtering on journalBundle
                composeRule.onNodeWithText("Search encrypted journal...").performScrollTo().performTextInput("Energized")
                composeRule.waitForIdle()
                composeRule.onNodeWithText("mood: Energized", substring = true).performScrollTo().assertIsDisplayed()
                composeRule.onAllNodesWithText("mood: Calm", substring = true).fetchSemanticsNodes().let {
                    assertEquals("Filtered-out entry must not appear", 0, it.size)
                }

                // Switch App to untouchedExpense and verify its state
                composeRule.onNodeWithTag("floating_phi_orb").performClick()
                waitUntilNodeWithTag("radial_ring_overlay")
                composeRule.onNodeWithTag("radial_action_switch_app").performClick()
                waitUntilNodeWithTag("sheet_switch_app")
                composeRule.onNodeWithText(untouchedExpense.name).performScrollTo().performClick()
                waitUntilTagAbsent("sheet_switch_app")
                composeRule.waitForIdle()
                assertEquals(untouchedExpense.appId, activeBundle.appId)
                composeRule.onNodeWithText("1 RECORDS").performScrollTo().assertIsDisplayed()
            }
        }
    }

    // MARK: - 13. Tier-5 Hardening Regression & Adversarial Geometry Tests (Gaps 3, 4, 5)

    @Test
    fun t5Gap3_scrolledCanvasNeverOverlapsStatusBar() {
        val safeTopDp = 44f
        var insideDensity = Density(1f)
        val longCards = (1..18).map { idx ->
            UiNode(
                id = "scroll_card_$idx",
                kind = UiNodeKind.Card,
                title = "Telemetry Section $idx",
                children = listOf(
                    UiNode(id = "scroll_txt_$idx", kind = UiNodeKind.Text, text = "Entry row $idx value 100%")
                )
            )
        }
        val scrollBundle = MicroAppBundle(
            appId = "gap3-scroll",
            name = "Personal Telemetry Dashboard Grid",
            version = 1,
            summary = "Long scrollable telemetry canvas",
            ui = UiNode(id = "root_scroll", kind = UiNodeKind.VStack, children = longCards)
        )

        var ctrlRef: FloatingPhiOrbController? = null
        launchHostedCompose(
            content = {
                DeviceConfigurationOverride(DeviceConfigurationOverride.ForcedSize(DpSize(412.dp, 720.dp))) {
                    insideDensity = LocalDensity.current
                    SelfwareSubstrateTheme(darkTheme = false) {
                        val vp = ViewportMetrics(412f, 720f, SafeAreaInsets(top = safeTopDp, bottom = 24f))
                        val ctrl = remember { FloatingPhiOrbController(vp) }
                        ctrlRef = ctrl
                        Box(modifier = Modifier.fillMaxSize().background(SelfwareColors.Canvas)) {
                            SubstrateRenderer(
                                bundle = scrollBundle,
                                appState = emptyMap(),
                                onStateChanged = { _, _ -> },
                                onDispatchAction = { _, _, _, _ -> },
                                onVoicePrompt = {},
                                onRollback = {},
                                reduceMotion = true,
                                viewportMetrics = vp,
                                modifier = Modifier.fillMaxSize()
                            )
                            FloatingPhiOrbOverlay(
                                controller = ctrl,
                                phiMood = PhiMood.IDLE,
                                phiViseme = PhiViseme.REST,
                                isListening = false,
                                audioLevel = 0f,
                                audioBands = emptyList(),
                                streamingTokenCount = 0,
                                reduceMotion = true,
                                thermalThrottled = false,
                                accentColor = SelfwareColors.Accent,
                                apps = listOf(scrollBundle),
                                activeApp = scrollBundle,
                                canUndo = false,
                                onToggleVoice = {},
                                onUndo = {},
                                onSelectApp = {},
                                onNewMorph = {},
                                morphSheetContent = { Text("Morph") },
                                privacySheetContent = { Text("Privacy Sheet Body") },
                                modelsSheetContent = { Text("Models") },
                                modifier = Modifier.fillMaxSize()
                            )
                        }
                    }
                }
            }
        ) {
            val safeTopPx = with(insideDensity) { safeTopDp.dp.toPx() }
            // Scroll down significantly so the top header & OFFLINE DETERMINISTIC chip move above the scroll viewport,
            // then open Privacy ModalBottomSheet to reproduce the 03_privacy_ledger state.
            composeRule.onNodeWithText("Telemetry Section 12").performScrollTo()
            composeRule.waitForIdle()
            composeRule.runOnUiThread {
                ctrlRef?.openSheet(design.selfware.substrate.ui.OrbSheet.PRIVACY_PERIPHERALS)
            }
            waitUntilNodeWithTag("sheet_privacy_peripherals")

            for (label in listOf("OFFLINE DETERMINISTIC", "Personal Telemetry Dashboard Grid")) {
                composeRule.onAllNodesWithText(label).fetchSemanticsNodes().forEach { node ->
                    val b = node.boundsInRoot
                    if (!b.isEmpty && b.height > 0.5f && b.width > 0.5f) {
                        assertTrue(
                            "Scrolled SubstrateRenderer node '$label' entered status bar [0, $safeTopPx): $b",
                            b.top >= safeTopPx - 1f
                        )
                    }
                }
            }
        }

        // Also verify live MainActivity HeroVoiceMorphCanvas remains clipped below system safeTop when scrolled.
        ActivityScenario.launch(MainActivity::class.java).use { scenario ->
            var liveSafeTopPx = 0f
            scenario.onActivity { activity ->
                val decorInsets = ViewCompat.getRootWindowInsets(activity.window.decorView)
                val topPx = decorInsets
                    ?.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout())
                    ?.top
                    ?: 0
                liveSafeTopPx = topPx.toFloat()
            }
            composeRule.waitForIdle()
            composeRule.onNodeWithText("Become a daily habit checklist", substring = true).performScrollTo()
            composeRule.waitForIdle()
            if (liveSafeTopPx > 1f) {
                for (label in listOf("AIR-GAP · 0 B CLOUD", "OFFLINE DETERMINISTIC")) {
                    composeRule.onAllNodesWithText(label).fetchSemanticsNodes().forEach { node ->
                        val b = node.boundsInRoot
                        if (!b.isEmpty && b.height > 0.5f && b.width > 0.5f) {
                            assertTrue(
                                "Scrolled HeroVoiceMorphCanvas node '$label' entered status bar [0, $liveSafeTopPx): $b",
                                b.top >= liveSafeTopPx - 1f
                            )
                        }
                    }
                }
            }
        }
    }

    @Test
    fun t5Gap4_modelManagerAndPrivacyLedgerEnforceRowSpacingAt360dpLargeFont() {
        var insideDensity = Density(1f)
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val tmpModelsDir = File(context.cacheDir, "gap4-models-${UUID.randomUUID()}").apply { mkdirs() }
        try {
            val report = LoadedModelsReport(
                ok = true,
                modelsDir = tmpModelsDir.absolutePath,
                routerReady = false,
                builderReady = false,
                backend = "cpu",
                kvPrecision = KvPrecision.ROTATED_Q4_0,
                memoryMode = "single_resident_swap"
            )
            val ledger = PrivacyLedger(
                privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY,
                airGapLocked = true,
                cloudBytesSent = 0L,
                lanBytesSent = 0L,
                kvPrecision = KvPrecision.ROTATED_Q4_0,
                kvCacheBytes = 128L * 1024L * 1024L,
                kvCompressionRatio = 3.56,
                vaultEncrypted = true,
                cloudBytesMeasured = true,
                lanBytesMeasured = true,
                securityStatus = design.selfware.substrate.bridge.LedgerSecurityStatus.MEASURED,
                txAccountingBasis = design.selfware.substrate.bridge.NetworkSocketOutcome.TX_ACCOUNTING_BASIS_MEASURED,
                osSocketPosture = PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_ZERO,
                activeModels = listOf(
                    VerifiedModelEntry(
                        id = "functiongemma-270m-it",
                        name = "FunctionGemma 270M UD-Q6_K_XL",
                        filename = "functiongemma-270m-it-UD-Q6_K_XL.gguf",
                        role = "Voice Intent Router",
                        quantization = "UD-Q6_K_XL",
                        sizeBytes = 286_162_144L,
                        sha256 = "906f29fc5343b33a8d7d5ccd7433a82d",
                        sha256Verified = true,
                        loaded = true
                    )
                )
            )

            fun assertGapOrCleanWrap(label: String, leftBounds: DpRect, rightBounds: DpRect) {
                val verticalOverlap = minOf(leftBounds.bottom.value, rightBounds.bottom.value) -
                    maxOf(leftBounds.top.value, rightBounds.top.value)
                if (verticalOverlap > 0.5f) {
                    val hGap = rightBounds.left.value - leftBounds.right.value
                    assertTrue(
                        "$label horizontal gap < 8.dp ($hGap dp): left=$leftBounds right=$rightBounds",
                        hGap >= 8f - 0.5f
                    )
                } else {
                    val vGap = rightBounds.top.value - leftBounds.bottom.value
                    assertTrue(
                        "$label wrapped cleanly requires vertical gap >= 4.dp ($vGap dp): left=$leftBounds right=$rightBounds",
                        vGap >= 4f - 0.5f
                    )
                }
            }

            launchHostedCompose(
                content = {
                    DeviceConfigurationOverride(DeviceConfigurationOverride.ForcedSize(DpSize(360.dp, 800.dp))) {
                        val base = LocalDensity.current
                        val scaled = Density(density = base.density, fontScale = 1.3f)
                        insideDensity = scaled
                        CompositionLocalProvider(LocalDensity provides scaled) {
                            SelfwareSubstrateTheme(darkTheme = true) {
                                ModelManagerScreen(
                                    modelsDir = tmpModelsDir,
                                    airGapHardLock = true,
                                    modelsReport = report,
                                    inferenceMode = InferenceMode.OFFLINE_DETERMINISTIC,
                                    modifier = Modifier.fillMaxSize()
                                )
                            }
                        }
                    }
                }
            ) {
                val fitLabel = composeRule.onNodeWithText("ENDPOINT & HARDWARE").boundsInRootDp(insideDensity)
                val airGapBadge = composeRule.onNodeWithText("AIR-GAP LOCAL").boundsInRootDp(insideDensity)
                assertGapOrCleanWrap("ModelManager endpoint vs airgap badge", fitLabel, airGapBadge)

                val modeBadge = composeRule.onNodeWithText("OFFLINE DETERMINISTIC").boundsInRootDp(insideDensity)
                val ramSummaryLabel = composeRule.onNodeWithText(" GiB · Available: ", substring = true).boundsInRootDp(insideDensity)
                assertGapOrCleanWrap("ModelManager compute vs RAM summary", modeBadge, ramSummaryLabel)

                composeRule.onNodeWithText("FunctionGemma 270M UD-Q6_K_XL").performScrollTo()
                val modelTitle = composeRule.onNodeWithText("FunctionGemma 270M UD-Q6_K_XL").boundsInRootDp(insideDensity)
                val modelTier = composeRule.onAllNodes(
                    SemanticsMatcher("Model fit badge") { node ->
                        val text = node.config.getOrNull(androidx.compose.ui.semantics.SemanticsProperties.Text)
                            ?.joinToString("") { it.text }.orEmpty()
                        text == "PROBING RAM…" || text == "COMPATIBLE" || text == "TIGHT" || text == "INCOMPATIBLE"
                    }
                ).onFirst().boundsInRootDp(insideDensity)
                assertGapOrCleanWrap("ModelManager entry title vs badge", modelTitle, modelTier)
            }

            launchHostedCompose(
                content = {
                    DeviceConfigurationOverride(DeviceConfigurationOverride.ForcedSize(DpSize(360.dp, 800.dp))) {
                        val base = LocalDensity.current
                        val scaled = Density(density = base.density, fontScale = 1.3f)
                        insideDensity = scaled
                        CompositionLocalProvider(LocalDensity provides scaled) {
                            SelfwareSubstrateTheme(darkTheme = false) {
                                PrivacyLedgerScreen(
                                    ledger = ledger,
                                    airGapHardLock = true,
                                    sovereignLanPairingEnabled = false,
                                    strongBoxBacked = true,
                                    keystoreSecurityLevel = StrongBoxKeystoreManager.KeystoreSecurityLevel.STRONGBOX,
                                    onRefresh = {},
                                    onPrivacyModeChanged = {},
                                    modifier = Modifier.fillMaxSize()
                                )
                            }
                        }
                    }
                }
            ) {
                val egressLabel = composeRule.onNodeWithText("EGRESS ACCOUNTING").boundsInRootDp(insideDensity)
                val egressBadge = composeRule.onAllNodesWithText("AIR-GAP UNMEASURED")[1].boundsInRootDp(insideDensity)
                assertGapOrCleanWrap("PrivacyLedger egress row", egressLabel, egressBadge)

                composeRule.onNodeWithText("4-BIT FWHT ACTIVE").performScrollTo()
                val kvLabel = composeRule.onNodeWithText("KV CACHE TELEMETRY").boundsInRootDp(insideDensity)
                val kvBadge = composeRule.onNodeWithText("4-BIT FWHT ACTIVE").boundsInRootDp(insideDensity)
                assertGapOrCleanWrap("PrivacyLedger KV row", kvLabel, kvBadge)

                composeRule.onNodeWithText("SHA-256 VERIFIED").performScrollTo()
                val mName = composeRule.onNodeWithText("FunctionGemma 270M UD-Q6_K_XL").boundsInRootDp(insideDensity)
                val mBadge = composeRule.onNodeWithText("SHA-256 VERIFIED").boundsInRootDp(insideDensity)
                assertGapOrCleanWrap("PrivacyLedger active model row", mName, mBadge)

                composeRule.onNodeWithText("STRONGBOX HSM").performScrollTo()
                val ksLabel = composeRule.onNodeWithText("HARDWARE KEYSTORE VAULT").boundsInRootDp(insideDensity)
                val ksBadge = composeRule.onNodeWithText("STRONGBOX HSM").boundsInRootDp(insideDensity)
                assertGapOrCleanWrap("PrivacyLedger keystore row", ksLabel, ksBadge)
            }
        } finally {
            tmpModelsDir.deleteRecursively()
        }
    }

    @Test
    fun t5Gap5_fiveOptionSegmentedControlRendersWeatherUntruncatedAt360dp() {
        val options = listOf("Stress", "Sleep", "Light", "Food", "Weather")
        val bundle = MicroAppBundle(
            appId = "gap5-seg",
            name = "Migraine Trigger Test",
            version = 1,
            summary = "5-option SegmentedControl",
            ui = UiNode(
                id = "c_root",
                kind = UiNodeKind.Card,
                title = "Card Wrapper",
                children = listOf(
                    UiNode(
                        id = "f_root",
                        kind = UiNodeKind.Form,
                        title = "Log Dose & Symptom",
                        children = listOf(
                            UiNode(
                                id = "seg_trigger",
                                kind = UiNodeKind.SegmentedControl,
                                title = "Primary Trigger",
                                stateKey = "trigger",
                                options = options,
                                selected = "Stress"
                            )
                        )
                    )
                )
            )
        )
        var insideDensity = Density(1f)
        launchHostedCompose(
            content = {
                DeviceConfigurationOverride(DeviceConfigurationOverride.ForcedSize(DpSize(360.dp, 760.dp))) {
                    insideDensity = LocalDensity.current
                    SelfwareSubstrateTheme(darkTheme = false) {
                        val vp = ViewportMetrics(360f, 760f, SafeAreaInsets(top = 32f, bottom = 24f))
                        SubstrateRenderer(
                            bundle = bundle,
                            appState = mapOf("trigger" to "Stress"),
                            onStateChanged = { _, _ -> },
                            onDispatchAction = { _, _, _, _ -> },
                            onVoicePrompt = {},
                            onRollback = {},
                            reduceMotion = true,
                            viewportMetrics = vp,
                            modifier = Modifier.fillMaxSize()
                        )
                    }
                }
            }
        ) {
            val rowTops = mutableListOf<Float>()
            for (opt in options) {
                val node = composeRule.onNodeWithText(opt).performScrollTo().assertIsDisplayed()
                val bounds = node.boundsInRootDp(insideDensity)
                assertTrue("$opt right overflowed 360dp: $bounds", bounds.right <= 360.dp)
                rowTops.add(bounds.top.value)

                val layouts = mutableListOf<TextLayoutResult>()
                val semNode = node.fetchSemanticsNode()
                val invoked = semNode.config.getOrNull(SemanticsActions.GetTextLayoutResult)?.action?.invoke(layouts) == true
                assertTrue("Expected GetTextLayoutResult for '$opt' (invoked=$invoked, count=${layouts.size})", invoked && layouts.isNotEmpty())
                val res = layouts.first()
                assertFalse(
                    "'$opt' ellipsized or overflowed! ellipsized=${res.isLineEllipsized(0)} didOverflowWidth=${res.didOverflowWidth} didOverflowHeight=${res.didOverflowHeight} lineRight=${res.getLineRight(0)} textSize=${res.size} multiInputMaxW=${res.layoutInput.constraints.maxWidth} nodeBounds=${semNode.boundsInRoot} density=${insideDensity.density}",
                    res.isLineEllipsized(0) ||
                        res.hasVisualOverflow ||
                        res.didOverflowWidth ||
                        res.getLineRight(0) > res.layoutInput.constraints.maxWidth + 0.5f
                )
            }
            // All 5 options sit cleanly on a single segmented row.
            assertTrue(
                "5-option SegmentedControl options should share a single row: $rowTops",
                (rowTops.maxOrNull() ?: 0f) - (rowTops.minOrNull() ?: 0f) <= 2f
            )
        }
    }

    @Test
    fun m5_privacyInterfaceTogglesPromptModelCompatAndWorkspaceOrbSheet() {
        val ctx = InstrumentationRegistry.getInstrumentation().targetContext
        val tmpModelsDir = java.io.File(ctx.cacheDir, "m5-e2e-${java.util.UUID.randomUUID()}").apply { mkdirs() }
        try {
            val ledger = PrivacyLedger(
                privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY,
                airGapLocked = true,
                cloudBytesSent = 0L,
                lanBytesSent = 0L,
                kvPrecision = KvPrecision.ROTATED_Q4_0,
                kvCacheBytes = 0L,
                kvCompressionRatio = 3.56,
                vaultEncrypted = true,
                activeModels = emptyList()
            )
            val toggles = listOf(
                InterfaceToggleEntry(
                    interfaceId = "haptics",
                    displayName = "Haptics Engine",
                    status = "available",
                    userEnabled = true,
                    granted = true
                )
            )
            val promptPreview = DevicePromptPreview(
                ok = true,
                prompt = "OS: Android 16 (API 36) · 0 B cloud egress",
                osType = "Android",
                osVersion = "Android 16 (API 36)",
                apiLevel = 36,
                deviceModel = "Seeker",
                computeBackend = "vulkan-gpu",
                readyCount = 7
            )
            var toggledFlag = false
            var killSwitchInvoked = false
            launchHostedCompose(
                content = {
                    SelfwareSubstrateTheme(darkTheme = true) {
                        PrivacyLedgerScreen(
                            ledger = ledger,
                            airGapHardLock = true,
                            sovereignLanPairingEnabled = false,
                            strongBoxBacked = true,
                            onRefresh = {},
                            onPrivacyModeChanged = {},
                            selectedAppId = "pediatric_fever_board",
                            availableAppIds = listOf("pediatric_fever_board"),
                            interfaceToggles = toggles,
                            devicePromptPreview = promptPreview,
                            onSetInterfaceEnabled = { _, _, enabled -> toggledFlag = !enabled },
                            onRevokeAllKillSwitch = { killSwitchInvoked = true },
                            modifier = Modifier.fillMaxSize()
                        )
                    }
                }
            ) {
                composeRule.onNodeWithTag("interface_toggle_haptics").performScrollTo().performClick()
                composeRule.onNodeWithTag("privacy_revoke_all_killswitch_button").performScrollTo().performClick()
                composeRule.onNodeWithTag("privacy_toggle_prompt_preview_button").performScrollTo().performClick()
                composeRule.onNodeWithTag("privacy_device_prompt_text").performScrollTo().assertIsDisplayed()
                assertTrue(toggledFlag)
                assertTrue(killSwitchInvoked)
            }

            val compatReport = ModelCompatibilityReport(
                ok = true,
                deviceMetrics = DeviceCompatibilityMetrics(
                    platform = "android",
                    totalRamMb = 8192L,
                    availableRamMb = 4400L,
                    freeStorageMb = 45000L,
                    soc = "MT6878",
                    accelerators = listOf("aarch64-neon-dotprod", "vulkan_compute"),
                    thermalState = "nominal",
                    medgemmaResidencyTier = MedGemmaResidencyTier.SINGLE_RESIDENT_SWAP
                ),
                models = listOf(
                    ModelCompatibilityEntry(
                        modelId = "medgemma-2-e4b-it-ud-q4-k-xl",
                        filename = "medgemma-2-E4B-it-UD-Q4_K_XL.gguf",
                        tier = "medgemma_e4b",
                        sizeBytes = 5_126_245_600L,
                        estimatedRamMb = 4800L,
                        storageRequiredMb = 5000L,
                        status = ModelCompatibilityStatus.TIGHT,
                        reasons = listOf("8 GB SingleResidentSwap")
                    ),
                    ModelCompatibilityEntry(
                        modelId = "medgemma-2-e4b-mmproj-f16",
                        filename = "mmproj-F16.gguf",
                        tier = "medgemma_e4b_mmproj",
                        sizeBytes = 990_372_800L,
                        estimatedRamMb = 1200L,
                        storageRequiredMb = 1000L,
                        status = ModelCompatibilityStatus.INCOMPATIBLE,
                        reasons = listOf("Projector requires 12 GB+ FullResident")
                    )
                )
            )
            launchHostedCompose(
                content = {
                    SelfwareSubstrateTheme(darkTheme = false) {
                        ModelManagerScreen(
                            modelsDir = tmpModelsDir,
                            airGapHardLock = true,
                            compatibilityReport = compatReport,
                            modifier = Modifier.fillMaxSize()
                        )
                    }
                }
            ) {
                composeRule.onNodeWithTag("model_compat_header_card").performScrollTo().assertIsDisplayed()
                composeRule.onNodeWithTag("model_compat_badge_medgemma-2-e4b-it-ud-q4-k-xl").performScrollTo().assertIsDisplayed()
                composeRule.onNodeWithTag("model_compat_badge_medgemma-2-e4b-mmproj-f16").performScrollTo().assertIsDisplayed()
            }

            assertEquals(6, RadialCommandAction.entries.size)
            assertTrue(OrbSheet.entries.contains(OrbSheet.WORKSPACE_SCM))
        } finally {
            tmpModelsDir.deleteRecursively()
        }
    }
}
