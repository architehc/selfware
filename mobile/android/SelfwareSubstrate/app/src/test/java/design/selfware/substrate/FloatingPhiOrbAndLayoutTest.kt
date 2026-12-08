package design.selfware.substrate

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import design.selfware.substrate.bridge.AppLayoutTemplate
import design.selfware.substrate.bridge.ResponsiveColumns
import design.selfware.substrate.bridge.ResponsiveSpan
import design.selfware.substrate.bridge.SelfwareJsonParser
import design.selfware.substrate.bridge.UiNodeKind
import design.selfware.substrate.bridge.ViewportClass
import design.selfware.substrate.ui.FloatingPhiOrbController
import design.selfware.substrate.ui.HonestStatusLevel
import design.selfware.substrate.ui.OrbActivityState
import design.selfware.substrate.ui.OrbEdge
import design.selfware.substrate.ui.OrbPosition
import design.selfware.substrate.ui.OrbSheet
import design.selfware.substrate.ui.OrbSnapGeometry
import design.selfware.substrate.ui.RadialCommandAction
import design.selfware.substrate.ui.SafeAreaInsets
import design.selfware.substrate.ui.SelfwarePalette
import design.selfware.substrate.ui.ViewportMetrics
import design.selfware.substrate.ui.contrastContentColor
import design.selfware.substrate.ui.packGridRows
import design.selfware.substrate.ui.resolveGridColumns
import design.selfware.substrate.ui.resolveNodeSpan
import design.selfware.substrate.ui.resolveSpec
import design.selfware.substrate.ui.shouldStackHStack
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.math.hypot

class FloatingPhiOrbAndLayoutTest {

    private fun compactAndroid() = ViewportMetrics(
        widthDp = 360f,
        heightDp = 760f,
        safeArea = SafeAreaInsets(top = 32f, bottom = 24f, leading = 0f, trailing = 0f)
    )

    private fun compactIos() = ViewportMetrics(
        widthDp = 375f,
        heightDp = 812f,
        safeArea = SafeAreaInsets(top = 59f, bottom = 34f, leading = 0f, trailing = 0f)
    )

    private fun flagshipPhone() = ViewportMetrics(
        widthDp = 412f,
        heightDp = 915f,
        safeArea = SafeAreaInsets(top = 44f, bottom = 24f, leading = 0f, trailing = 0f)
    )

    private fun foldableUnfolded() = ViewportMetrics(
        widthDp = 680f,
        heightDp = 820f,
        safeArea = SafeAreaInsets(top = 24f, bottom = 20f, leading = 0f, trailing = 0f)
    )

    private fun tabletWide() = ViewportMetrics(
        widthDp = 840f,
        heightDp = 1280f,
        safeArea = SafeAreaInsets(top = 24f, bottom = 20f, leading = 0f, trailing = 0f)
    )

    @Test
    fun viewportSafeAreaSanitizationAndGridResolutionMatchRustM1() {
        val dirty = ViewportMetrics(
            widthDp = 412f,
            heightDp = 915f,
            safeArea = SafeAreaInsets(top = 44f, bottom = 24f, leading = -10f, trailing = Float.NaN)
        )
        assertEquals(ViewportClass.FLAGSHIP, dirty.viewportClass)
        assertEquals(412f, dirty.safeContentWidthDp(), 0.01f)
        assertEquals(847f, dirty.safeContentHeightDp(), 0.01f)

        val cols = ResponsiveColumns(compact = 2, flagship = 2, foldable = 3, tablet = 4)
        // 360dp compact with 32dp padding -> avail = 328dp -> minItemWidth = 180dp fits 1 column
        assertEquals(1, resolveGridColumns(cols, 180f, 12f, compactAndroid(), 32f))
        // 412dp flagship with 32dp padding -> avail = 380dp -> minItemWidth = 170dp fits 2 columns
        assertEquals(2, resolveGridColumns(cols, 170f, 12f, flagshipPhone(), 32f))
        // 680dp foldable with 48dp padding -> avail = 632dp -> minItemWidth = 170dp fits 3 columns
        assertEquals(3, resolveGridColumns(cols, 170f, 12f, foldableUnfolded(), 48f))
        // 840dp tablet with 48dp padding -> avail = 792dp -> minItemWidth = 170dp fits 4 columns
        assertEquals(4, resolveGridColumns(cols, 170f, 12f, tabletWide(), 48f))

        val span = ResponsiveSpan(compact = 4, flagship = 2, foldable = 3, tablet = 2)
        assertEquals(1, resolveNodeSpan(span, ViewportClass.COMPACT, 1))
        assertEquals(2, resolveNodeSpan(span, ViewportClass.FLAGSHIP, 2))
        assertEquals(2, resolveNodeSpan(span, ViewportClass.TABLET, 4))
    }

    @Test
    fun packGridRowsAndAdaptiveHStackPreventSqueeze() {
        val rows = packGridRows(
            childrenCount = 4,
            resolvedColumns = 3,
            spans = listOf(2, 1, 2, 1)
        )
        assertEquals(listOf(listOf(0 to 2, 1 to 1), listOf(2 to 2, 3 to 1)), rows)
        for (row in rows) {
            assertTrue(row.sumOf { it.second } <= 3)
        }

        // HStack stacks when wrapOnCompact == true on COMPACT, or when children squeeze < 130dp each
        assertTrue(shouldStackHStack(wrapOnCompact = true, childCount = 2, availableWidthDp = 328f, viewportClass = ViewportClass.COMPACT))
        assertFalse(shouldStackHStack(wrapOnCompact = true, childCount = 2, availableWidthDp = 640f, viewportClass = ViewportClass.FOLDABLE))
        assertTrue(shouldStackHStack(wrapOnCompact = null, childCount = 3, availableWidthDp = 328f, viewportClass = ViewportClass.COMPACT))
        assertFalse(shouldStackHStack(wrapOnCompact = false, childCount = 3, availableWidthDp = 328f, viewportClass = ViewportClass.COMPACT))
    }

    @Test
    fun appLayoutTemplatesResolveAcrossAllSixPresets() {
        assertEquals(6, AppLayoutTemplate.entries.size)
        val expectedTabletCols = mapOf(
            AppLayoutTemplate.DASHBOARD_GRID to 4,
            AppLayoutTemplate.MASTER_DETAIL_SPLIT to 2,
            AppLayoutTemplate.FOCUS_STAGE to 2,
            AppLayoutTemplate.TRACKER_LOG to 3,
            AppLayoutTemplate.FEED_JOURNAL to 2,
            AppLayoutTemplate.HARDWARE_CONSOLE to 4
        )
        for (tpl in AppLayoutTemplate.entries) {
            assertEquals(1, tpl.resolveSpec(ViewportClass.COMPACT).resolvedColumns)
            assertEquals(expectedTabletCols[tpl], tpl.resolveSpec(ViewportClass.TABLET).resolvedColumns)
        }
        assertNull(AppLayoutTemplate.MASTER_DETAIL_SPLIT.resolveSpec(ViewportClass.COMPACT).splitDetailRatio)
        assertEquals(0.38f, AppLayoutTemplate.MASTER_DETAIL_SPLIT.resolveSpec(ViewportClass.FOLDABLE).splitDetailRatio ?: 0f, 0.001f)
        assertEquals(0.38f, AppLayoutTemplate.MASTER_DETAIL_SPLIT.resolveSpec(ViewportClass.TABLET).splitDetailRatio ?: 0f, 0.001f)
        assertEquals(720f, AppLayoutTemplate.FOCUS_STAGE.resolveSpec(ViewportClass.TABLET).maxContentWidth ?: 0f, 0.01f)
        assertEquals(1040f, AppLayoutTemplate.TRACKER_LOG.resolveSpec(ViewportClass.TABLET).maxContentWidth ?: 0f, 0.01f)
        assertEquals(820f, AppLayoutTemplate.FEED_JOURNAL.resolveSpec(ViewportClass.TABLET).maxContentWidth ?: 0f, 0.01f)
    }

    @Test
    fun floatingPhiOrbDragMagneticSnapDimTuckWakeAndSheetTransitions() {
        val vp = flagshipPhone()
        val controller = FloatingPhiOrbController(vp)
        assertEquals(OrbActivityState.ACTIVE, controller.activityState)
        assertEquals(OrbEdge.TRAILING, controller.position.edge)
        assertEquals(1f, controller.currentAlpha(), 0.001f)

        // Idle -> AutoDimmed -> EdgeTucked (preserving >= 28dp visible strip) -> Wake -> Active
        controller.onIdleDimTimeout()
        assertEquals(OrbActivityState.AUTO_DIMMED, controller.activityState)
        assertTrue(controller.currentAlpha() < 0.6f)

        controller.onIdleTuckTimeout()
        assertEquals(OrbActivityState.EDGE_TUCKED, controller.activityState)
        val tuckedX = controller.currentRenderCenterX()
        assertTrue(tuckedX > controller.position.xDp)
        assertTrue(vp.widthDp - (tuckedX - OrbSnapGeometry.DEFAULT_ORB_DIAMETER * 0.5f) >= 28f - 0.01f)

        controller.onWake()
        assertEquals(OrbActivityState.ACTIVE, controller.activityState)
        assertEquals(1f, controller.currentAlpha(), 0.001f)

        // Drag from trailing edge across screen to leading edge -> magnetic snap to LEADING
        controller.onDragStart()
        assertTrue(controller.isDragging)
        controller.onDragBy(-350f, -200f)
        controller.onDragEnd()
        assertFalse(controller.isDragging)
        assertEquals(OrbEdge.LEADING, controller.position.edge)
        assertEquals(
            vp.safeArea.leading + OrbSnapGeometry.DEFAULT_EDGE_MARGIN + OrbSnapGeometry.DEFAULT_ORB_DIAMETER * 0.5f,
            controller.position.xDp,
            0.01f
        )

        // Edge tuck on leading edge still preserves >= 28dp visible strip
        controller.onIdleTuckTimeout()
        assertEquals(OrbActivityState.EDGE_TUCKED, controller.activityState)
        assertTrue(controller.currentRenderCenterX() + OrbSnapGeometry.DEFAULT_ORB_DIAMETER * 0.5f >= 28f - 0.01f)

        // Tap opens Radial Ring; idle timers do not close an open ring
        controller.onTapOrb()
        assertEquals(OrbActivityState.RING_OPEN, controller.activityState)
        controller.onIdleDimTimeout()
        controller.onIdleTuckTimeout()
        assertEquals(OrbActivityState.RING_OPEN, controller.activityState)

        // Selecting all 6 actions updates sheets cleanly
        assertEquals(6, RadialCommandAction.entries.size)
        controller.onSelectAction(RadialCommandAction.MORPH_TYPE)
        assertEquals(OrbActivityState.ACTIVE, controller.activityState)
        assertEquals(OrbSheet.MORPH_TYPE, controller.activeSheet)

        controller.onSelectAction(RadialCommandAction.SWITCH_APP)
        assertEquals(OrbSheet.SWITCH_APP, controller.activeSheet)

        controller.onSelectAction(RadialCommandAction.PRIVACY_PERIPHERALS)
        assertEquals(OrbSheet.PRIVACY_PERIPHERALS, controller.activeSheet)

        controller.onSelectAction(RadialCommandAction.MODELS)
        assertEquals(OrbSheet.MODELS, controller.activeSheet)

        controller.dismissSheet()
        assertNull(controller.activeSheet)

        controller.onTapOrb()
        controller.onSelectAction(RadialCommandAction.VOICE)
        assertNull(controller.activeSheet)
        assertEquals(OrbActivityState.ACTIVE, controller.activityState)

        controller.onTapOrb()
        controller.onSelectAction(RadialCommandAction.UNDO)
        assertNull(controller.activeSheet)
        assertEquals(OrbActivityState.ACTIVE, controller.activityState)
    }

    @Test
    fun radialRingArcClampingStaysInsideSafeAreaAndNonOverlappingInAllFourCornersAndViewports() {
        val viewports = listOf(
            compactAndroid(),
            compactIos(),
            flagshipPhone(),
            foldableUnfolded(),
            tabletWide()
        )
        val orbD = OrbSnapGeometry.DEFAULT_ORB_DIAMETER
        val orbR = orbD * 0.5f
        val margin = OrbSnapGeometry.DEFAULT_EDGE_MARGIN

        for (vp in viewports) {
            val sa = vp.safeArea.sanitized()
            val corners = listOf(
                0f to 0f,
                vp.widthDp to 0f,
                0f to vp.heightDp,
                vp.widthDp to vp.heightDp,
                0f to vp.heightDp * 0.5f,
                vp.widthDp to vp.heightDp * 0.5f
            )
            for ((rx, ry) in corners) {
                val orb = OrbSnapGeometry.snapToSafeEdge(rx, ry, vp)
                assertTrue(orb.xDp - orbR >= sa.leading + margin - 0.01f)
                assertTrue(orb.xDp + orbR <= vp.widthDp - sa.trailing - margin + 0.01f)
                assertTrue(orb.yDp - orbR >= sa.top + margin - 0.01f)
                assertTrue(orb.yDp + orbR <= vp.heightDp - sa.bottom - margin + 0.01f)

                val targets = OrbSnapGeometry.clampRadialRingPositions(orb, vp)
                val angles = OrbSnapGeometry.clampRadialRingAngles(orb, vp)
                assertEquals(6, targets.size)
                assertEquals(6, angles.size)

                for (i in targets.indices) {
                    val t = targets[i]
                    assertTrue(t.diameterDp >= 48f)
                    val tr = t.diameterDp * 0.5f
                    assertTrue(
                        "Target ${t.action} left clipped on ${vp.widthDp}x${vp.heightDp}",
                        t.xDp - tr >= sa.leading + margin - 0.01f
                    )
                    assertTrue(
                        "Target ${t.action} right clipped on ${vp.widthDp}x${vp.heightDp}",
                        t.xDp + tr <= vp.widthDp - sa.trailing - margin + 0.01f
                    )
                    assertTrue(
                        "Target ${t.action} top clipped on ${vp.widthDp}x${vp.heightDp}",
                        t.yDp - tr >= sa.top + margin - 0.01f
                    )
                    assertTrue(
                        "Target ${t.action} bottom clipped on ${vp.widthDp}x${vp.heightDp}",
                        t.yDp + tr <= vp.heightDp - sa.bottom - margin + 0.01f
                    )
                    val orbDist = hypot(t.xDp - orb.xDp, t.yDp - orb.yDp)
                    assertTrue(
                        "Target ${t.action} overlaps orb ($orbDist) on ${vp.widthDp}x${vp.heightDp}",
                        orbDist >= orbR + tr - 0.5f
                    )
                    for (j in (i + 1) until targets.size) {
                        val other = targets[j]
                        val pairDist = hypot(t.xDp - other.xDp, t.yDp - other.yDp)
                        assertTrue(
                            "Targets ${t.action} and ${other.action} overlap ($pairDist) on ${vp.widthDp}x${vp.heightDp}",
                            pairDist >= t.diameterDp - 0.5f
                        )
                    }
                }
            }
        }

        // Degenerate oversized safe area never crashes or emits NaN, and stays strictly inside [0..w] x [0..h]
        val tinyVp = ViewportMetrics(
            widthDp = 80f,
            heightDp = 90f,
            safeArea = SafeAreaInsets(top = 60f, bottom = 50f, leading = 50f, trailing = 40f)
        )
        val tinySnapped = OrbSnapGeometry.snapToSafeEdge(10f, 10f, tinyVp)
        assertTrue(tinySnapped.xDp.isFinite() && tinySnapped.xDp in 0f..80f)
        assertTrue(tinySnapped.yDp.isFinite() && tinySnapped.yDp in 0f..90f)
        assertEquals(40f, tinySnapped.xDp, 0.01f)
        assertEquals(45f, tinySnapped.yDp, 0.01f)

        val tinyTuckedX = OrbSnapGeometry.tuckedCenterX(tinySnapped, OrbSnapGeometry.DEFAULT_ORB_DIAMETER, tinyVp)
        assertTrue(tinyTuckedX.isFinite() && tinyTuckedX in 0f..80f)

        val tinyTargets = OrbSnapGeometry.clampRadialRingPositions(
            orb = tinySnapped,
            viewport = tinyVp
        )
        assertEquals(6, tinyTargets.size)
        tinyTargets.forEach {
            assertTrue(it.xDp.isFinite() && it.yDp.isFinite() && it.angleRadians.isFinite())
            assertTrue("Target ${it.action} xDp=${it.xDp} out of [0..80]", it.xDp in 0f..80f)
            assertTrue("Target ${it.action} yDp=${it.yDp} out of [0..90]", it.yDp in 0f..90f)
        }

        // Controller drag under pathological insets also stays strictly inside [0..80] x [0..90]
        val tinyCtrl = FloatingPhiOrbController(tinyVp)
        tinyCtrl.onDragStart()
        tinyCtrl.onDragBy(-500f, 500f)
        assertTrue(tinyCtrl.dragCenterX in 0f..80f)
        assertTrue(tinyCtrl.dragCenterY in 0f..90f)
        tinyCtrl.onDragEnd()
        assertTrue(tinyCtrl.position.xDp in 0f..80f)
        assertTrue(tinyCtrl.position.yDp in 0f..90f)
    }

    @Test
    fun lessPhiArchitecturalLightAndDarkPaletteValuesAndContrast() {
        val light = SelfwarePalette.Light
        val dark = SelfwarePalette.Dark

        assertEquals(Color(0xFFF8F9FA), light.canvas)
        assertEquals(Color(0xFFFFFFFF), light.panel)
        assertEquals(Color(0xFF2563EB), light.accent)
        assertEquals(Color(0xFF059669), light.statusVerified)
        assertFalse(light.isDark)

        assertEquals(Color(0xFF0A0C0F), dark.canvas)
        assertEquals(Color(0xFF111418), dark.panel)
        assertEquals(Color(0xFF1F242C), dark.hairline)
        assertEquals(Color(0xFF60A5FA), dark.accent)
        assertEquals(Color(0xFF34D399), dark.statusVerified)
        assertTrue(dark.isDark)

        assertEquals(light.statusVerified, HonestStatusLevel.VERIFIED.resolveColor(light))
        assertEquals(dark.statusVerified, HonestStatusLevel.VERIFIED.resolveColor(dark))
        assertNotNull(HonestStatusLevel.INFO.resolveColor(light))

        // Dark cobalt accent needs white text; light sky-cobalt accent needs dark text
        assertEquals(Color.White, contrastContentColor(light.accent))
        assertEquals(Color(0xFF0A0C0F), contrastContentColor(dark.accent))

        // WCAG 2.1 AA >= 4.5:1 for textMuted and HonestStatusBadge label colors across Light & Dark surfaces
        fun contrastRatio(fg: Color, bg: Color): Double {
            val l1 = fg.luminance().toDouble()
            val l2 = bg.luminance().toDouble()
            return (maxOf(l1, l2) + 0.05) / (minOf(l1, l2) + 0.05)
        }
        fun blendOver(fg: Color, bg: Color, alpha: Float): Color = Color(
            red = fg.red * alpha + bg.red * (1f - alpha),
            green = fg.green * alpha + bg.green * (1f - alpha),
            blue = fg.blue * alpha + bg.blue * (1f - alpha),
            alpha = 1f
        )

        for (bg in listOf(light.canvas, light.panel, light.panelAlt)) {
            assertTrue("Light textMuted contrast < 4.5 on $bg", contrastRatio(light.textMuted, bg) >= 4.5)
            assertTrue("Light textSecondary contrast < 4.5 on $bg", contrastRatio(light.textSecondary, bg) >= 4.5)
        }
        for (bg in listOf(dark.canvas, dark.panel, dark.panelAlt)) {
            assertTrue("Dark textMuted contrast < 4.5 on $bg", contrastRatio(dark.textMuted, bg) >= 4.5)
            assertTrue("Dark textSecondary contrast < 4.5 on $bg", contrastRatio(dark.textSecondary, bg) >= 4.5)
        }
        for (level in HonestStatusLevel.entries) {
            val lightChipBg = blendOver(level.resolveColor(light), light.panel, 0.06f)
            assertTrue(
                "Light badge $level contrast < 4.5 on 6% tint chip",
                contrastRatio(level.resolveTextColor(light), lightChipBg) >= 4.5
            )
            val darkChipBg = blendOver(level.resolveColor(dark), dark.panel, 0.14f)
            assertTrue(
                "Dark badge $level contrast < 4.5 on 14% tint chip",
                contrastRatio(level.resolveTextColor(dark), darkChipBg) >= 4.5
            )
        }

        // Animated Light-mode emerald pills (KvReusePulseBadge on panelAlt & VaultSealRecordsBadge shimmer on panel)
        val strongEmeraldLight = Color(0xFF065F46)
        val kvIdleBg = blendOver(light.statusVerified, light.panelAlt, 0.14f)
        val kvPulseBg = blendOver(light.statusVerified, light.panelAlt, 0.24f)
        val vaultShimmerBg = blendOver(light.statusVerified, light.panel, 0.22f)
        assertTrue(
            "KvReusePulseBadge idle contrast < 4.5 (${contrastRatio(strongEmeraldLight, kvIdleBg)})",
            contrastRatio(strongEmeraldLight, kvIdleBg) >= 4.5
        )
        assertTrue(
            "KvReusePulseBadge pulse contrast < 4.5 (${contrastRatio(strongEmeraldLight, kvPulseBg)})",
            contrastRatio(strongEmeraldLight, kvPulseBg) >= 4.5
        )
        assertTrue(
            "VaultSealRecordsBadge shimmer contrast < 4.5 (${contrastRatio(strongEmeraldLight, vaultShimmerBg)})",
            contrastRatio(strongEmeraldLight, vaultShimmerBg) >= 4.5
        )

        // Solid-surface Light-mode small text via HonestStatusLevel.VERIFIED / BLOCKED
        val verifiedLightText = HonestStatusLevel.VERIFIED.resolveTextColor(light)
        val blockedLightText = HonestStatusLevel.BLOCKED.resolveTextColor(light)
        for (bg in listOf(light.canvas, light.panel, light.panelAlt)) {
            assertTrue(
                "Verified Light text contrast < 4.5 on $bg",
                contrastRatio(verifiedLightText, bg) >= 4.5
            )
            assertTrue(
                "Blocked Light text contrast < 4.5 on $bg",
                contrastRatio(blockedLightText, bg) >= 4.5
            )
        }
    }

    @Test
    fun collapsedAxisStripFallbacksAndTier2TightBoundsMatchRustLayoutRs() {
        // 1. 800x120 collapsed vertical strip (top=50, bottom=40): fans horizontally with zero overlaps
        val stripH = ViewportMetrics(
            widthDp = 800f,
            heightDp = 120f,
            safeArea = SafeAreaInsets(top = 50f, bottom = 40f, leading = 0f, trailing = 0f)
        )
        val orbH = OrbSnapGeometry.snapToSafeEdge(0f, 60f, stripH)
        assertEquals(60f, orbH.yDp, 0.01f)
        val targetsH = OrbSnapGeometry.clampRadialRingPositions(orbH, stripH)
        assertEquals(6, targetsH.size)
        for (i in targetsH.indices) {
            val t = targetsH[i]
            assertTrue(t.xDp.isFinite() && t.yDp.isFinite())
            assertTrue("800x120 target $i out of horizontal safe bounds: ${t.xDp}", t.xDp in 36f..764f)
            assertTrue(
                "800x120 target ${t.action} overlaps orb",
                hypot(t.xDp - orbH.xDp, t.yDp - orbH.yDp) >= 52f
            )
            for (j in (i + 1) until targetsH.size) {
                val pairDist = hypot(t.xDp - targetsH[j].xDp, t.yDp - targetsH[j].yDp)
                assertTrue("800x120 targets ${t.action}/${targetsH[j].action} overlap: $pairDist", pairDist >= 48f)
            }
        }

        // 2. 120x800 collapsed horizontal strip (top=40, bottom=30, leading=50, trailing=40): distributes vertically
        val stripV = ViewportMetrics(
            widthDp = 120f,
            heightDp = 800f,
            safeArea = SafeAreaInsets(top = 40f, bottom = 30f, leading = 50f, trailing = 40f)
        )
        val orbV = OrbSnapGeometry.snapToSafeEdge(60f, 200f, stripV)
        assertEquals(60f, orbV.xDp, 0.01f)
        assertEquals(200f, orbV.yDp, 0.01f)
        val targetsV = OrbSnapGeometry.clampRadialRingPositions(orbV, stripV)
        assertEquals(6, targetsV.size)
        for (i in targetsV.indices) {
            val t = targetsV[i]
            assertTrue(t.xDp.isFinite() && t.yDp.isFinite())
            assertEquals(60f, t.xDp, 0.01f)
            assertTrue("120x800 target ${t.action} outside vertical safe bounds: ${t.yDp}", t.yDp in 76f..734f)
            assertTrue(
                "120x800 target ${t.action} overlaps orb: dist=${hypot(t.xDp - orbV.xDp, t.yDp - orbV.yDp)}",
                hypot(t.xDp - orbV.xDp, t.yDp - orbV.yDp) >= 52f
            )
            for (j in (i + 1) until targetsV.size) {
                val pairDist = hypot(t.xDp - targetsV[j].xDp, t.yDp - targetsV[j].yDp)
                assertTrue("120x800 targets ${t.action}/${targetsV[j].action} overlap: $pairDist", pairDist >= 48f)
            }
        }

        // 3. Tier-2 tight-bounds fallback (56dp <= safeWidth < 80dp with asymmetric insets)
        val tightVp = ViewportMetrics(
            widthDp = 76f,
            heightDp = 400f,
            safeArea = SafeAreaInsets(top = 0f, bottom = 0f, leading = 20f, trailing = 0f)
        )
        val tightOrb = OrbSnapGeometry.snapToSafeEdge(10f, 200f, tightVp)
        assertEquals(48f, tightOrb.xDp, 0.01f)
        assertTrue("Tight orb left edge ${tightOrb.xDp - 28f} breached leading inset", tightOrb.xDp - 28f >= 20f - 0.01f)
    }

    @Test
    fun radialCaptionLayoutHasZeroButtonOrbOrSiblingCaptionOverlapsAcrossAsymmetricViewports() {
        val asymmetricSa = SafeAreaInsets(top = 96f, bottom = 48f, leading = 32f, trailing = 16f)
        val viewports = listOf(
            ViewportMetrics(360f, 780f, asymmetricSa),
            ViewportMetrics(412f, 915f, asymmetricSa),
            ViewportMetrics(680f, 840f, asymmetricSa),
            ViewportMetrics(840f, 1180f, asymmetricSa),
            ViewportMetrics(1280f, 800f, asymmetricSa)
        )

        for (vp in viewports) {
            val positions = listOf(
                0f to 0f,
                vp.widthDp to 0f,
                0f to vp.heightDp * 0.5f,
                vp.widthDp to vp.heightDp * 0.5f,
                0f to vp.heightDp,
                vp.widthDp to vp.heightDp
            )
            for ((rx, ry) in positions) {
                val orb = OrbSnapGeometry.snapToSafeEdge(rx, ry, vp)
                val targets = OrbSnapGeometry.clampRadialRingPositions(orb, vp)
                val captions = OrbSnapGeometry.layoutRadialCaptions(targets, orb, vp)
                assertEquals(6, captions.size)

                val orbR = OrbSnapGeometry.DEFAULT_ORB_DIAMETER * 0.5f
                val orbLeft = orb.xDp - orbR
                val orbTop = orb.yDp - orbR
                val orbRight = orb.xDp + orbR
                val orbBottom = orb.yDp + orbR

                for (i in captions.indices) {
                    val c = captions[i]
                    val cRight = c.leftDp + c.widthDp
                    val cBottom = c.topDp + c.heightDp
                    assertTrue(c.leftDp >= asymmetricSa.leading - 0.01f)
                    assertTrue(cRight <= vp.widthDp - asymmetricSa.trailing + 0.01f)
                    assertTrue(c.topDp >= asymmetricSa.top - 0.01f)
                    assertTrue(cBottom <= vp.heightDp - asymmetricSa.bottom + 0.01f)

                    val overlapsOrb = c.leftDp < orbRight && cRight > orbLeft && c.topDp < orbBottom && cBottom > orbTop
                    assertFalse("Caption ${c.action} overlapped orb on ${vp.widthDp}x${vp.heightDp}", overlapsOrb)

                    for (t in targets) {
                        val tr = t.diameterDp * 0.5f
                        val overlapsBtn = c.leftDp < t.xDp + tr && cRight > t.xDp - tr && c.topDp < t.yDp + tr && cBottom > t.yDp - tr
                        assertFalse(
                            "Caption ${c.action} overlapped button ${t.action} on ${vp.widthDp}x${vp.heightDp}",
                            overlapsBtn
                        )
                    }
                    for (j in (i + 1) until captions.size) {
                        val o = captions[j]
                        val overlapsCaption = c.leftDp < o.leftDp + o.widthDp &&
                            cRight > o.leftDp &&
                            c.topDp < o.topDp + o.heightDp &&
                            cBottom > o.topDp
                        assertFalse(
                            "Captions ${c.action} and ${o.action} overlapped on ${vp.widthDp}x${vp.heightDp}",
                            overlapsCaption
                        )
                    }
                }
            }
        }
    }

    @Test
    fun nonFiniteOrbInputsAndGridSpansSpacingEdgeCasesAreSanitized() {
        val vp = flagshipPhone()
        val nanTuck = OrbSnapGeometry.tuckedCenterX(
            pos = OrbPosition(Float.NaN, Float.POSITIVE_INFINITY, OrbEdge.LEADING),
            orbDiameterDp = OrbSnapGeometry.DEFAULT_ORB_DIAMETER,
            viewport = vp
        )
        assertTrue("tuckedCenterX(NaN) must be finite", nanTuck.isFinite())
        assertTrue(nanTuck in 0f..vp.widthDp)

        val ctrl = FloatingPhiOrbController(vp)
        val initialX = ctrl.dragCenterX
        val initialY = ctrl.dragCenterY
        ctrl.onDragBy(Float.NaN, Float.NaN)
        ctrl.onDragBy(Float.POSITIVE_INFINITY, -10f)
        assertTrue(ctrl.dragCenterX.isFinite() && ctrl.dragCenterY.isFinite())
        assertEquals(initialX, ctrl.dragCenterX, 0.01f)
        assertEquals(initialY, ctrl.dragCenterY, 0.01f)

        // Grid.spans null entry preserves child index alignment
        val gridJson = """
            {
              "app_id": "span-align",
              "name": "Span Align",
              "version": 1,
              "ui": {
                "id": "g3",
                "type": "Grid",
                "columns": 2,
                "spans": [null, {"flagship": 2}],
                "children": [
                  {"id": "c0", "type": "Text", "text": "Zero"},
                  {"id": "c1", "type": "Text", "text": "One"}
                ]
              }
            }
        """.trimIndent()
        val bundle = SelfwareJsonParser.parseMicroAppBundle(gridJson)
        assertEquals(UiNodeKind.Grid, bundle.ui.kind)
        assertEquals(2, bundle.ui.spans.size)
        assertEquals(ResponsiveSpan(1, 1, 1, 1), bundle.ui.spans[0])
        assertEquals(ResponsiveSpan(1, 2, 2, 2), bundle.ui.spans[1])

        // Negative / NaN Grid spacing falls back to 12dp matching resolveGridColumns
        val cols = ResponsiveColumns(1, 2, 3, 4)
        val expected12 = resolveGridColumns(cols, 180f, 12f, flagshipPhone(), 32f)
        assertEquals(expected12, resolveGridColumns(cols, 180f, -8f, flagshipPhone(), 32f))
        assertEquals(expected12, resolveGridColumns(cols, 180f, Float.NaN, flagshipPhone(), 32f))
        assertEquals(expected12, resolveGridColumns(cols, 180f, Float.POSITIVE_INFINITY, flagshipPhone(), 32f))
    }

    @Test
    fun narrowStripSweepsBilateralOppositeEdgeAndCaptionsStayNonOverlapping() {
        val orbR = OrbSnapGeometry.DEFAULT_ORB_DIAMETER * 0.5f

        // 1. Vertical strip viewports (w = 80..220 x 800, including 200x800).
        for (w in listOf(80f, 120f, 160f, 200f, 220f)) {
            val vp = ViewportMetrics(
                widthDp = w,
                heightDp = 800f,
                safeArea = SafeAreaInsets(top = 40f, bottom = 30f, leading = 0f, trailing = 0f)
            )
            for (ry in listOf(0f, 120f, 400f, 800f)) {
                for (rx in listOf(0f, w)) {
                    val orb = OrbSnapGeometry.snapToSafeEdge(rx, ry, vp)
                    val targets = OrbSnapGeometry.clampRadialRingPositions(orb, vp)
                    assertEquals(6, targets.size)
                    for (i in targets.indices) {
                        val t = targets[i]
                        val tr = t.diameterDp * 0.5f
                        assertTrue("${w}x800 x OOB: ${t.xDp}", t.xDp - tr >= 12f - 0.01f && t.xDp + tr <= w - 12f + 0.01f)
                        assertTrue("${w}x800 y OOB: ${t.yDp}", t.yDp - tr >= 52f - 0.01f && t.yDp + tr <= 758f + 0.01f)
                        val orbDist = hypot(t.xDp - orb.xDp, t.yDp - orb.yDp)
                        assertTrue("${w}x800 orb overlap: $orbDist", orbDist >= orbR + tr - 0.5f)
                        for (j in (i + 1) until targets.size) {
                            val other = targets[j]
                            val pairDist = hypot(t.xDp - other.xDp, t.yDp - other.yDp)
                            assertTrue("${w}x800 pair overlap: $pairDist", pairDist >= t.diameterDp - 0.5f)
                        }
                    }
                }
            }
        }

        // 2. Horizontal strip viewports (800 x h = 80..220, including 800x200).
        for (h in listOf(80f, 120f, 160f, 200f, 220f)) {
            val vp = ViewportMetrics(
                widthDp = 800f,
                heightDp = h,
                safeArea = SafeAreaInsets()
            )
            for (rx in listOf(0f, 200f, 400f, 800f)) {
                for (ry in listOf(0f, h)) {
                    val orb = OrbSnapGeometry.snapToSafeEdge(rx, ry, vp)
                    val targets = OrbSnapGeometry.clampRadialRingPositions(orb, vp)
                    assertEquals(6, targets.size)
                    for (i in targets.indices) {
                        val t = targets[i]
                        val tr = t.diameterDp * 0.5f
                        assertTrue("800x$h x OOB: ${t.xDp}", t.xDp - tr >= 12f - 0.01f && t.xDp + tr <= 788f + 0.01f)
                        assertTrue("800x$h y OOB: ${t.yDp}", t.yDp - tr >= 12f - 0.01f && t.yDp + tr <= h - 12f + 0.01f)
                        val orbDist = hypot(t.xDp - orb.xDp, t.yDp - orb.yDp)
                        assertTrue("800x$h orb overlap: $orbDist", orbDist >= orbR + tr - 0.5f)
                        for (j in (i + 1) until targets.size) {
                            val other = targets[j]
                            val pairDist = hypot(t.xDp - other.xDp, t.yDp - other.yDp)
                            assertTrue("800x$h pair overlap: $pairDist", pairDist >= t.diameterDp - 0.5f)
                        }
                    }
                }
            }
        }

        // 3. Bilateral horizontal balancing when orb sits near the opposite edge on 800x120.
        val vp800x120 = ViewportMetrics(
            widthDp = 800f,
            heightDp = 120f,
            safeArea = SafeAreaInsets(top = 50f, bottom = 40f, leading = 0f, trailing = 0f)
        )
        for (orb in listOf(
            OrbPosition(100f, 60f, OrbEdge.TRAILING),
            OrbPosition(700f, 60f, OrbEdge.LEADING),
            OrbPosition(400f, 60f, OrbEdge.LEADING)
        )) {
            val targets = OrbSnapGeometry.clampRadialRingPositions(orb, vp800x120)
            assertEquals(6, targets.size)
            for (i in targets.indices) {
                val t = targets[i]
                assertEquals(60f, t.yDp, 0.01f)
                assertTrue("bilateral x OOB: ${t.xDp}", t.xDp in 36f..764f)
                val orbDist = hypot(t.xDp - orb.xDp, t.yDp - orb.yDp)
                assertTrue("bilateral orb overlap: $orbDist", orbDist >= 52f - 0.5f)
                for (j in (i + 1) until targets.size) {
                    val other = targets[j]
                    val pairDist = hypot(t.xDp - other.xDp, t.yDp - other.yDp)
                    assertTrue("bilateral pair overlap: $pairDist", pairDist >= t.diameterDp - 0.5f)
                }
            }
        }

        // 4. layoutRadialCaptions non-overlap & safe-area bounds on narrow split-screen strips.
        val captionStrips = listOf(
            ViewportMetrics(800f, 180f, SafeAreaInsets(top = 20f, bottom = 20f)),
            ViewportMetrics(800f, 200f, SafeAreaInsets(top = 20f, bottom = 20f)),
            ViewportMetrics(500f, 200f, SafeAreaInsets(top = 20f, bottom = 20f, leading = 16f, trailing = 16f)),
            ViewportMetrics(200f, 800f, SafeAreaInsets(top = 40f, bottom = 30f))
        )
        for (vp in captionStrips) {
            val sa = vp.safeArea.sanitized()
            val positions = listOf(
                0f to 0f,
                vp.widthDp to 0f,
                0f to vp.heightDp * 0.5f,
                vp.widthDp to vp.heightDp * 0.5f,
                0f to vp.heightDp,
                vp.widthDp to vp.heightDp
            )
            for ((rx, ry) in positions) {
                val orb = OrbSnapGeometry.snapToSafeEdge(rx, ry, vp)
                val targets = OrbSnapGeometry.clampRadialRingPositions(orb, vp)
                val captions = OrbSnapGeometry.layoutRadialCaptions(targets, orb, vp)
                assertEquals(6, captions.size)

                val orbLeft = orb.xDp - orbR
                val orbTop = orb.yDp - orbR
                val orbRight = orb.xDp + orbR
                val orbBottom = orb.yDp + orbR

                for (i in captions.indices) {
                    val c = captions[i]
                    val cRight = c.leftDp + c.widthDp
                    val cBottom = c.topDp + c.heightDp
                    assertTrue("Caption ${c.action} left OOB on ${vp.widthDp}x${vp.heightDp}", c.leftDp >= sa.leading - 0.01f)
                    assertTrue("Caption ${c.action} right OOB on ${vp.widthDp}x${vp.heightDp}", cRight <= vp.widthDp - sa.trailing + 0.01f)
                    assertTrue("Caption ${c.action} top OOB on ${vp.widthDp}x${vp.heightDp}", c.topDp >= sa.top - 0.01f)
                    assertTrue("Caption ${c.action} bottom OOB on ${vp.widthDp}x${vp.heightDp}", cBottom <= vp.heightDp - sa.bottom + 0.01f)

                    val overlapsOrb = c.leftDp < orbRight && cRight > orbLeft && c.topDp < orbBottom && cBottom > orbTop
                    assertFalse("Caption ${c.action} overlapped orb on ${vp.widthDp}x${vp.heightDp}", overlapsOrb)

                    for (t in targets) {
                        val tr = t.diameterDp * 0.5f
                        val overlapsBtn = c.leftDp < t.xDp + tr && cRight > t.xDp - tr && c.topDp < t.yDp + tr && cBottom > t.yDp - tr
                        assertFalse("Caption ${c.action} overlapped button ${t.action} on ${vp.widthDp}x${vp.heightDp}", overlapsBtn)
                    }
                    for (j in (i + 1) until captions.size) {
                        val o = captions[j]
                        val overlapsCaption = c.leftDp < o.leftDp + o.widthDp &&
                            cRight > o.leftDp &&
                            c.topDp < o.topDp + o.heightDp &&
                            cBottom > o.topDp
                        assertFalse("Captions ${c.action} and ${o.action} overlapped on ${vp.widthDp}x${vp.heightDp}", overlapsCaption)
                    }
                }
            }
        }

        // 5. Verify compact 320x480 through tablet 1366x1024 retain 2D radial arc geometry (not collapsed to 1D).
        val arcViewports = listOf(
            ViewportMetrics(320f, 480f, SafeAreaInsets(top = 20f, bottom = 16f)),
            ViewportMetrics(360f, 760f, SafeAreaInsets(top = 32f, bottom = 24f)),
            ViewportMetrics(375f, 812f, SafeAreaInsets(top = 59f, bottom = 34f)),
            ViewportMetrics(402f, 874f, SafeAreaInsets(top = 62f, bottom = 34f)),
            ViewportMetrics(680f, 820f, SafeAreaInsets(top = 24f, bottom = 20f)),
            ViewportMetrics(1366f, 1024f, SafeAreaInsets(top = 24f, bottom = 20f))
        )
        for (vp in arcViewports) {
            val sa = vp.safeArea.sanitized()
            for (step in 0..10) {
                val ry = vp.heightDp * (step.toFloat() / 10f)
                for (rx in listOf(0f, vp.widthDp)) {
                    val orb = OrbSnapGeometry.snapToSafeEdge(rx, ry, vp)
                    val targets = OrbSnapGeometry.clampRadialRingPositions(orb, vp)
                    assertEquals(6, targets.size)
                    val minX = targets.minOf { it.xDp }
                    val maxX = targets.maxOf { it.xDp }
                    val minY = targets.minOf { it.yDp }
                    val maxY = targets.maxOf { it.yDp }
                    assertTrue("${vp.widthDp}x${vp.heightDp} collapsed to 1D", maxX - minX > 1f && maxY - minY > 1f)
                    for (i in targets.indices) {
                        val t = targets[i]
                        val tr = t.diameterDp * 0.5f
                        assertTrue(t.xDp - tr >= sa.leading + 12f - 0.01f && t.xDp + tr <= vp.widthDp - sa.trailing - 12f + 0.01f)
                        assertTrue(t.yDp - tr >= sa.top + 12f - 0.01f && t.yDp + tr <= vp.heightDp - sa.bottom - 12f + 0.01f)
                        assertTrue(hypot(t.xDp - orb.xDp, t.yDp - orb.yDp) >= orbR + tr - 0.5f)
                        for (j in (i + 1) until targets.size) {
                            assertTrue(hypot(t.xDp - targets[j].xDp, t.yDp - targets[j].yDp) >= t.diameterDp - 0.5f)
                        }
                    }
                }
            }
        }
    }

    @Test
    fun floatingPhiOrbControllerImeClampingDoesNotDoubleSubtractAndRestoresPreImePosition() {
        val vp = ViewportMetrics(
            widthDp = 412f,
            heightDp = 915f,
            safeArea = SafeAreaInsets(top = 59f, bottom = 34f, leading = 0f, trailing = 0f)
        )
        val controller = FloatingPhiOrbController(vp)
        val initialY = controller.position.yDp
        val orbR = OrbSnapGeometry.DEFAULT_ORB_DIAMETER * 0.5f
        val margin = OrbSnapGeometry.DEFAULT_EDGE_MARGIN

        // Small IME inset below hardware safeArea.bottom keeps effective safeArea.bottom at 34f
        controller.updateImeBottom(20f)
        assertEquals(34f, controller.effectiveViewport.safeArea.bottom, 0.01f)
        assertEquals(initialY, controller.position.yDp, 0.01f)

        // Active 280dp IME replaces bottom safe area with max(34, 280) = 280dp (no double-subtraction)
        val imeDp = 280f
        controller.updateImeBottom(imeDp)
        assertEquals(34f, controller.viewport.safeArea.bottom, 0.01f)
        assertEquals(59f, controller.viewport.safeArea.top, 0.01f)
        assertEquals(280f, controller.effectiveViewport.safeArea.bottom, 0.01f)

        val expectedMaxCenterY = vp.heightDp - imeDp - margin - orbR
        assertEquals(expectedMaxCenterY, controller.position.yDp, 0.01f)
        assertEquals(expectedMaxCenterY, controller.currentRenderCenterY(), 0.01f)
        assertTrue(controller.currentRenderCenterY() + orbR <= vp.heightDp - imeDp + 0.01f)

        // Radial targets and captions clamp above IME as well
        val targets = controller.currentTargets()
        assertEquals(6, targets.size)
        targets.forEach { t ->
            val tr = t.diameterDp * 0.5f
            assertTrue("Target ${t.action} top < safe top", t.yDp - tr >= 59f + margin - 0.01f)
            assertTrue("Target ${t.action} bottom > IME top", t.yDp + tr <= vp.heightDp - imeDp - margin + 0.01f)
        }
        val captions = OrbSnapGeometry.layoutRadialCaptions(
            targets = targets,
            orb = controller.position,
            viewport = controller.effectiveViewport
        )
        captions.forEach { c ->
            assertTrue("Caption ${c.action} top < safe top", c.topDp >= 59f - 0.01f)
            assertTrue("Caption ${c.action} bottom > IME top", c.topDp + c.heightDp <= vp.heightDp - imeDp + 0.01f)
        }

        // Dismissing IME restores pre-IME vertical position
        controller.updateImeBottom(0f)
        assertEquals(34f, controller.effectiveViewport.safeArea.bottom, 0.01f)
        assertEquals(initialY, controller.position.yDp, 0.01f)

        // User drag while IME is open clamps to effectiveViewport (without margin during drag, with margin on snap) and persists after IME closes
        controller.updateImeBottom(imeDp)
        controller.onDragStart()
        controller.onDragBy(-350f, 300f)
        assertTrue(controller.dragCenterY + orbR <= vp.heightDp - imeDp + 0.01f)
        controller.onDragEnd()
        assertEquals(OrbEdge.LEADING, controller.position.edge)
        val draggedY = controller.position.yDp
        assertEquals(expectedMaxCenterY, draggedY, 0.01f)

        controller.updateImeBottom(0f)
        assertEquals(OrbEdge.LEADING, controller.position.edge)
        assertEquals(draggedY, controller.position.yDp, 0.01f)
    }

    @Test
    fun extremeLandscapeRadialCaptionFallbackStaysInsideSafeBounds() {
        val extremeLandscape = ViewportMetrics(
            widthDp = 560f,
            heightDp = 130f,
            safeArea = SafeAreaInsets(top = 28f, bottom = 24f, leading = 44f, trailing = 0f)
        )
        val sa = extremeLandscape.safeArea.sanitized()
        val probes = listOf(
            0f to 65f,
            560f to 65f,
            0f to 0f,
            560f to 130f
        )
        for ((rx, ry) in probes) {
            val orb = OrbSnapGeometry.snapToSafeEdge(rx, ry, extremeLandscape)
            val targets = OrbSnapGeometry.clampRadialRingPositions(orb, extremeLandscape)
            val captions = OrbSnapGeometry.layoutRadialCaptions(targets, orb, extremeLandscape)
            assertEquals(6, captions.size)
            for (c in captions) {
                assertTrue("Caption ${c.action} left < safeLeft: ${c.leftDp}", c.leftDp >= sa.leading - 0.01f)
                assertTrue(
                    "Caption ${c.action} right > safeRight: ${c.leftDp + c.widthDp}",
                    c.leftDp + c.widthDp <= extremeLandscape.widthDp - sa.trailing + 0.01f
                )
                assertTrue("Caption ${c.action} top < safeTop: ${c.topDp}", c.topDp >= sa.top - 0.01f)
                assertTrue(
                    "Caption ${c.action} bottom > safeBottom: ${c.topDp + c.heightDp}",
                    c.topDp + c.heightDp <= extremeLandscape.heightDp - sa.bottom + 0.01f
                )
            }
        }

        // Ultra-compressed safe band (safeH = 10dp < captionHeight = 20dp) centers inside [safeTop, safeBottom] and stays in [0, h]
        val ultraCompressed = ViewportMetrics(
            widthDp = 560f,
            heightDp = 60f,
            safeArea = SafeAreaInsets(top = 25f, bottom = 25f, leading = 44f, trailing = 0f)
        )
        val orbU = OrbSnapGeometry.snapToSafeEdge(0f, 30f, ultraCompressed)
        val targetsU = OrbSnapGeometry.clampRadialRingPositions(orbU, ultraCompressed)
        val captionsU = OrbSnapGeometry.layoutRadialCaptions(targetsU, orbU, ultraCompressed)
        assertEquals(6, captionsU.size)
        for (c in captionsU) {
            assertTrue(c.leftDp >= 44f - 0.01f && c.leftDp + c.widthDp <= 560f + 0.01f)
            assertEquals(20f, c.topDp, 0.01f)
            assertEquals(40f, c.topDp + c.heightDp, 0.01f)
        }
    }
}
