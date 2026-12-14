package design.selfware.substrate

import design.selfware.substrate.ui.FullPixelSpatialLayout
import design.selfware.substrate.ui.SetupNextStepAction
import design.selfware.substrate.ui.UnifiedStudioRoute
import design.selfware.substrate.ui.ZERO_BYTES_NBSP
import design.selfware.substrate.ui.formatNonBreakingBytes
import design.selfware.substrate.ui.formatNonBreakingEgressLabel
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * JVM unit tests verifying:
 * 1. Unified 1-tap studio route enum & mapping (all 6 Sovereign Studios reachable + intent keys preserved).
 * 2. Non-breaking `"0\u00A0B"` byte formatting helper for crisp `fontScale = 2.0f` badges.
 * 3. Full-pixel responsive Bento column calculation (`360dp -> 1`, `720dp -> 2`, `1024dp -> 2/3`).
 * 4. Collapsible top chrome (`isChromeCollapsed`) vertical pixel-ratio math (`>= 92%`).
 */
class UnifiedFullPixelNavigationUnitTest {

    @Test
    fun unifiedStudioRoutesExposeAllTenStudiosWithDeterministicWireMapping() {
        val routes = UnifiedStudioRoute.entries
        assertEquals(UnifiedStudioRoute.STUDIO_COUNT, routes.size)
        assertEquals(10, routes.size)

        val expectedIds = listOf(
            "live_ui_sculptor",
            "pq_wallet_percolator_publish",
            "hardware_setup_human_pq",
            "markdown_context_workspace",
            "heartbeat_pipeline_synergy",
            "deep_assistant_migrations",
            "automation_dataflow",
            "vision_self_maintenance",
            "hardware_experiment_lab",
            "sovereign_saas_cowork"
        )
        assertEquals(expectedIds, routes.map { it.wireId })
        assertEquals(10, routes.map { it.cardTestTag }.toSet().size)
        assertEquals(10, routes.map { it.modalTestTag }.toSet().size)

        for (route in routes) {
            assertTrue("Route ${route.name} must have a title", route.title.isNotBlank())
            assertTrue("Route ${route.name} must have a subtitle", route.subtitle.isNotBlank())
            assertEquals("Route ${route.name} badge must use non-breaking 0 B", ZERO_BYTES_NBSP, route.badgeLabel)
            assertEquals(route, UnifiedStudioRoute.fromWireId(route.wireId))
            assertEquals(route, UnifiedStudioRoute.fromWireId("  ${route.wireId.uppercase()}  "))
        }

        assertNull(UnifiedStudioRoute.fromWireId(null))
        assertNull(UnifiedStudioRoute.fromWireId(""))
        assertNull(UnifiedStudioRoute.fromWireId("   "))
        assertNull(UnifiedStudioRoute.fromWireId("unknown_studio"))

        // Guided Hardware Setup next-step actions resolve cleanly to UnifiedStudioRoute targets
        assertEquals(
            UnifiedStudioRoute.LIVE_UI_SCULPTOR,
            UnifiedStudioRoute.fromSetupNextStep(SetupNextStepAction.BUILD_FIRST_APP_BY_VOICE)
        )
        assertEquals(
            UnifiedStudioRoute.PQ_WALLET_PERCOLATOR_PUBLISH,
            UnifiedStudioRoute.fromSetupNextStep(SetupNextStepAction.OPEN_PQ_WALLET)
        )
        assertEquals(
            UnifiedStudioRoute.PQ_WALLET_PERCOLATOR_PUBLISH,
            UnifiedStudioRoute.fromSetupNextStep(SetupNextStepAction.EXPORT_OFFLINE_PROOF_QR)
        )

        // Existing and new Activity intent extras are both present and non-colliding
        assertEquals("open_health_diagnostics", MainActivity.EXTRA_OPEN_HEALTH_DIAGNOSTICS)
        assertEquals("open_studio_route", MainActivity.EXTRA_OPEN_STUDIO_ROUTE)
    }

    @Test
    fun nonBreakingByteFormatterKeepsZeroBytesAndUnitsGluedWithNbsp() {
        assertEquals("0\u00A0B", ZERO_BYTES_NBSP)
        assertTrue(ZERO_BYTES_NBSP.contains('\u00A0'))
        assertFalse("ZERO_BYTES_NBSP must never contain an ASCII breakable space", ZERO_BYTES_NBSP.contains(' '))

        assertEquals("0\u00A0B", formatNonBreakingBytes(0L))
        assertEquals("0\u00A0B", formatNonBreakingBytes(-4096L))
        assertEquals("512\u00A0B", formatNonBreakingBytes(512L))
        assertEquals("1.5\u00A0KiB", formatNonBreakingBytes(1536L))
        assertEquals("2.0\u00A0MiB", formatNonBreakingBytes(2L * 1024L * 1024L))
        assertEquals("2.00\u00A0GiB", formatNonBreakingBytes(2L * 1024L * 1024L * 1024L))

        val samples = listOf(0L, 42L, 2048L, 5L * 1024L * 1024L, 3L * 1024L * 1024L * 1024L)
        for (bytes in samples) {
            val formatted = formatNonBreakingBytes(bytes)
            assertTrue("Expected NBSP in '$formatted'", formatted.contains('\u00A0'))
            assertFalse("Unexpected ASCII space in '$formatted'", formatted.contains(' '))
        }

        assertEquals("0\u00A0B", formatNonBreakingEgressLabel(0L))
        assertEquals("0\u00A0B", formatNonBreakingEgressLabel(0L, "   "))
        assertEquals("0\u00A0B CLOUD", formatNonBreakingEgressLabel(0L, "CLOUD"))
    }

    @Test
    fun fullPixelResponsiveBentoColumnCalculationMatchesViewportBreakpoints() {
        // Compact phone 360dp -> 1 column
        assertEquals(1, FullPixelSpatialLayout.resolveBentoColumns(availableWidthDp = 360f))
        assertEquals(1, FullPixelSpatialLayout.resolveBentoColumns(availableWidthDp = 699f))
        assertFalse(FullPixelSpatialLayout.shouldUseDualPaneBento(availableWidthDp = 360f))

        // Foldable / compact tablet 700dp..720dp -> 2 columns
        assertEquals(2, FullPixelSpatialLayout.resolveBentoColumns(availableWidthDp = 700f))
        assertEquals(2, FullPixelSpatialLayout.resolveBentoColumns(availableWidthDp = 720f))
        assertTrue(FullPixelSpatialLayout.shouldUseDualPaneBento(availableWidthDp = 720f))

        // Large tablet (Galaxy Tab S11) 1024dp -> 3 columns (or 2 when capped to 2-column Bento)
        assertEquals(3, FullPixelSpatialLayout.resolveBentoColumns(availableWidthDp = 1024f, maxColumns = 3))
        assertEquals(2, FullPixelSpatialLayout.resolveBentoColumns(availableWidthDp = 1024f, maxColumns = 2))
        assertTrue(FullPixelSpatialLayout.shouldUseDualPaneBento(availableWidthDp = 1024f))

        // Accessibility fontScale = 2.0f collapses narrow/mid viewports cleanly to 1 column
        assertEquals(1, FullPixelSpatialLayout.resolveBentoColumns(availableWidthDp = 360f, fontScale = 2.0f))
        assertEquals(1, FullPixelSpatialLayout.resolveBentoColumns(availableWidthDp = 720f, fontScale = 2.0f))
        assertFalse(FullPixelSpatialLayout.shouldUseDualPaneBento(availableWidthDp = 720f, fontScale = 2.0f))
        assertEquals(2, FullPixelSpatialLayout.resolveBentoColumns(availableWidthDp = 1024f, fontScale = 2.0f, maxColumns = 2))
        assertEquals(3, FullPixelSpatialLayout.resolveBentoColumns(availableWidthDp = 1024f, fontScale = 2.0f, maxColumns = 3))

        // Explicit foldable dual-pane override & invalid width safety
        assertTrue(FullPixelSpatialLayout.shouldUseDualPaneBento(availableWidthDp = 360f, isDualPaneOverride = true))
        assertEquals(1, FullPixelSpatialLayout.resolveBentoColumns(availableWidthDp = 0f))
        assertEquals(1, FullPixelSpatialLayout.resolveBentoColumns(availableWidthDp = -200f))
        assertEquals(1, FullPixelSpatialLayout.resolveBentoColumns(availableWidthDp = Float.NaN))
    }

    @Test
    fun collapsedChromePixelBudgetFreesAtLeast92PercentVerticalCanvas() {
        // Compact 360x800 phone
        val expanded800 = FullPixelSpatialLayout.computeStudioPixelBudget(
            viewportHeightDp = 800f,
            isChromeCollapsed = false
        )
        val collapsed800 = FullPixelSpatialLayout.computeStudioPixelBudget(
            viewportHeightDp = 800f,
            isChromeCollapsed = true
        )

        assertEquals(FullPixelSpatialLayout.EXPANDED_TOP_CHROME_DP, expanded800.topChromeHeightDp, 1e-4f)
        assertEquals(0f, collapsed800.topChromeHeightDp, 1e-4f)
        assertEquals(48f, collapsed800.bottomCapsuleHeightDp, 1e-4f)
        assertEquals(752f, collapsed800.canvasHeightDp, 1e-4f)
        assertEquals(0.94f, collapsed800.canvasHeightRatio, 1e-4f)
        assertTrue(
            "Collapsed chrome on 800dp phone must free >= 92% vertical pixels (got ${collapsed800.canvasHeightRatio})",
            collapsed800.canvasHeightRatio >= 0.92f
        )
        assertTrue(collapsed800.meetsFullPixelTarget)
        assertFalse(expanded800.meetsFullPixelTarget)
        assertTrue(
            "Collapsing top chrome must strictly increase vertical canvas ratio",
            collapsed800.canvasHeightRatio > expanded800.canvasHeightRatio + 0.15f
        )

        // Small compact phone (640dp) & flagship OnePlus 11R (915dp) both clear >= 92% when collapsed
        val collapsed640 = FullPixelSpatialLayout.computeStudioPixelBudget(
            viewportHeightDp = 640f,
            isChromeCollapsed = true
        )
        assertEquals(0.925f, collapsed640.canvasHeightRatio, 1e-4f)
        assertTrue(collapsed640.meetsFullPixelTarget)

        val collapsed915 = FullPixelSpatialLayout.computeStudioPixelBudget(
            viewportHeightDp = 915f,
            isChromeCollapsed = true
        )
        assertTrue(collapsed915.canvasHeightRatio >= 0.94f)
        assertTrue(collapsed915.meetsFullPixelTarget)
    }
}
