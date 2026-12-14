package design.selfware.substrate

import design.selfware.substrate.ui.FreshStyleDeckState
import design.selfware.substrate.ui.FreshStyleSelection
import design.selfware.substrate.ui.FreshStylesMaterialKit
import design.selfware.substrate.ui.FreshThemeMode
import design.selfware.substrate.ui.PalettePreset
import design.selfware.substrate.ui.SurfaceMaterial
import design.selfware.substrate.ui.wcagContrastRatio
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.math.abs

/**
 * JVM unit test suite mirroring iOS `FreshStylesMaterialKitTests.swift` 1:1 to guarantee
 * bit-exact cross-platform parity for all 16 [PalettePreset]s, 6 [SurfaceMaterial]s, 4
 * [FreshThemeMode]s, WCAG 2.1 AA/AAA contrast algebra, status-bar polarity recommendations,
 * 1-tap deck state transitions, and the canonical SHA-256 catalog fingerprint.
 */
class FreshStylesMaterialKitUnitTest {

    companion object {
        /** Bit-exact SHA-256 parity digest shared 1:1 with iOS `FreshStylesMaterialKitTests`. */
        private const val EXPECTED_CATALOG_SHA256_HEX =
            "cd889f92801721abce46ee838fd29ffed92dc0cea2cb4e3eac674d97fb19b7dc"
    }

    @Test
    fun canonical16PalettesAnd6SurfaceMaterialsSchemaAndParsers() {
        val expectedPaletteIds = listOf(
            "midnight_emerald",
            "warm_paper",
            "tactile_play",
            "swiss_finance",
            "calm_timeline",
            "brutalist_ink",
            "oled_focus",
            "solar_amber",
            "high_legibility",
            "material_you_seed",
            "nordic_frost",
            "matcha_studio",
            "terracotta_clay",
            "dieter_industrial",
            "cyber_acid",
            "eink_monochrome"
        )
        assertEquals(16, PalettePreset.entries.size)
        assertEquals(expectedPaletteIds, PalettePreset.entries.map { it.wireId })
        assertEquals(10, PalettePreset.corePresets.size)
        assertEquals(6, PalettePreset.freshPresets.size)
        assertEquals(
            listOf(
                "nordic_frost",
                "matcha_studio",
                "terracotta_clay",
                "dieter_industrial",
                "cyber_acid",
                "eink_monochrome"
            ),
            PalettePreset.freshPresets.map { it.wireId }
        )

        val expectedMaterialIds = listOf(
            "matte_flat",
            "frosted_glass",
            "hairline_grid",
            "tactile_hardware",
            "paper_grain",
            "eink_flat"
        )
        assertEquals(6, SurfaceMaterial.entries.size)
        assertEquals(expectedMaterialIds, SurfaceMaterial.entries.map { it.wireId })

        val expectedThemeIds = listOf("dark", "light", "night_recovery", "hc_a11y")
        assertEquals(4, FreshThemeMode.entries.size)
        assertEquals(expectedThemeIds, FreshThemeMode.entries.map { it.wireId })

        val wireRegex = Regex("^[a-z0-9_]+$")
        val hexRegex = Regex("^#[0-9A-F]{6}$")

        for (preset in PalettePreset.entries) {
            assertTrue("Invalid wireId '${preset.wireId}'", wireRegex.matches(preset.wireId))
            assertFalse("Display name must not contain snake_case", preset.displayName.contains("_"))
            assertEquals(preset, PalettePreset.parse(preset.wireId))
            assertEquals(preset, PalettePreset.parse(preset.wireId.uppercase().replace('_', '-')))

            for (theme in FreshThemeMode.entries) {
                val tokens = preset.tokens(theme)
                assertEquals(preset, tokens.preset)
                assertEquals(theme, tokens.themeMode)
                for (hex in tokens.allHexTokens) {
                    assertTrue(
                        "Invalid uppercase #RRGGBB hex '$hex' for ${preset.wireId}/${theme.wireId}",
                        hexRegex.matches(hex)
                    )
                }
            }
        }

        for (material in SurfaceMaterial.entries) {
            assertTrue(wireRegex.matches(material.wireId))
            assertFalse(material.displayName.contains("_"))
            assertEquals(material, SurfaceMaterial.parse(material.wireId))
            assertEquals(material, SurfaceMaterial.parse(material.wireId.replace('_', '-')))
        }

        // Alias resolution parity
        assertEquals(PalettePreset.NORDIC_FROST, PalettePreset.parse("nordic"))
        assertEquals(PalettePreset.DIETER_INDUSTRIAL, PalettePreset.parse("rams"))
        assertEquals(PalettePreset.EINK_MONOCHROME, PalettePreset.parse("e-ink"))
        assertEquals(SurfaceMaterial.FROSTED_GLASS, SurfaceMaterial.parse("ultra_thin_material"))
        assertEquals(SurfaceMaterial.EINK_FLAT, SurfaceMaterial.parse("epaper"))
        assertEquals(FreshThemeMode.HC_A11Y, FreshThemeMode.parse("hc-a11y"))
    }

    @Test
    fun wcag21AaAndAaaContrastAcrossAll64PaletteThemeMatricesAnd6Materials() {
        assertEquals(21.0, FreshStylesMaterialKit.wcagContrastRatio("#FFFFFF", "#000000"), 0.001)
        assertEquals(1.0, FreshStylesMaterialKit.wcagContrastRatio("#777777", "#777777"), 0.001)

        var totalChecked = 0
        for (preset in PalettePreset.entries) {
            for (theme in FreshThemeMode.entries) {
                val tokens = preset.tokens(theme)
                val requiresAaa = preset.requiresAaa || theme.requiresAaa
                val expectedTextMin = if (requiresAaa) 7.0 else 4.5
                val expectedFocusMin = if (requiresAaa) 7.0 else 3.0

                val minText = tokens.minimumTextContrastRatio()
                assertTrue(
                    "${preset.wireId}/${theme.wireId} min text contrast $minText < $expectedTextMin",
                    minText >= expectedTextMin
                )
                val minFocus = tokens.minimumFocusContrastRatio()
                assertTrue(
                    "${preset.wireId}/${theme.wireId} min focus contrast $minFocus < $expectedFocusMin",
                    minFocus >= expectedFocusMin
                )
                assertTrue(tokens.isAaCompliant)
                if (requiresAaa) {
                    assertTrue("${preset.wireId}/${theme.wireId} must pass WCAG AAA", tokens.isAaaCompliant)
                    assertEquals("AAA", tokens.wcagComplianceBadge)
                }

                // Pure zero-chroma monochrome guarantee for eink_monochrome
                if (preset == PalettePreset.EINK_MONOCHROME) {
                    for (hex in tokens.allHexTokens) {
                        val rgb = FreshStylesMaterialKit.parseHexRgb(hex)
                        assertNotNull(rgb)
                        assertEquals("eink_monochrome '$hex' must be grayscale", rgb!!.r, rgb.g, 1e-9)
                        assertEquals("eink_monochrome '$hex' must be grayscale", rgb.g, rgb.b, 1e-9)
                    }
                }

                // Verify effective composited backdrop contrast across all 6 SurfaceMaterials (including frosted_glass!)
                for (material in SurfaceMaterial.entries) {
                    val compositedMin = material.effectiveSurfaceContrastRatio(tokens)
                    assertTrue(
                        "${preset.wireId}/${theme.wireId}/${material.wireId} composited contrast $compositedMin < $expectedTextMin",
                        compositedMin >= expectedTextMin
                    )
                    totalChecked++
                }
            }
        }
        assertEquals(16 * 4 * 6, totalChecked)
    }

    @Test
    fun wcagAlgebraMatchesComposeThemeColorLuminance() {
        for (preset in PalettePreset.entries) {
            for (theme in FreshThemeMode.entries) {
                val tokens = preset.tokens(theme)
                val hexRatio = FreshStylesMaterialKit.wcagContrastRatio(tokens.textPrimaryHex, tokens.panelHex)
                val composeRatio = wcagContrastRatio(tokens.textPrimaryColor, tokens.panelColor)
                assertTrue(
                    "Hex WCAG ($hexRatio) vs Compose WCAG ($composeRatio) drifted for ${preset.wireId}/${theme.wireId}",
                    abs(hexRatio - composeRatio) < 0.05
                )
            }
        }
    }

    @Test
    fun lightDarkStatusBarPolarityRecommendationsAndMaterialSpecs() {
        for (preset in PalettePreset.entries) {
            for (theme in FreshThemeMode.entries) {
                val tokens = preset.tokens(theme)
                val expectedDarkIcons = (theme == FreshThemeMode.LIGHT)
                assertEquals(
                    "${preset.wireId}/${theme.wireId} isDarkSurface mismatch",
                    !expectedDarkIcons,
                    tokens.isDarkSurface
                )
                assertEquals(
                    "${preset.wireId}/${theme.wireId} status bar polarity mismatch",
                    expectedDarkIcons,
                    tokens.prefersDarkStatusBarIcons
                )
                for (material in SurfaceMaterial.entries) {
                    assertEquals(
                        "${preset.wireId}/${theme.wireId}/${material.wireId} composited polarity mismatch",
                        expectedDarkIcons,
                        material.prefersDarkStatusBarIcons(tokens)
                    )
                    val selection = FreshStyleSelection(preset, material, theme)
                    assertEquals(expectedDarkIcons, selection.prefersDarkStatusBarIcons)
                    assertEquals(
                        "pal=${preset.wireId} mat=${material.wireId} theme=${theme.wireId}",
                        selection.wireSignature
                    )
                }
            }
        }

        // Exact material property parity
        assertTrue(SurfaceMaterial.FROSTED_GLASS.usesPlatformBlur)
        assertEquals(78, SurfaceMaterial.FROSTED_GLASS.backdropOpacityPct)
        assertEquals(60, SurfaceMaterial.FROSTED_GLASS.elevationTenths)

        assertTrue(SurfaceMaterial.HAIRLINE_GRID.usesTechnicalGrid)
        assertEquals(0, SurfaceMaterial.HAIRLINE_GRID.elevationTenths)

        assertEquals(15, SurfaceMaterial.TACTILE_HARDWARE.borderWidthTenths)
        assertEquals(35, SurfaceMaterial.TACTILE_HARDWARE.bevelOpacityPct)

        assertTrue(SurfaceMaterial.PAPER_GRAIN.usesPaperTint)
        assertEquals(6, SurfaceMaterial.PAPER_GRAIN.grainOpacityPct)

        assertTrue(SurfaceMaterial.EINK_FLAT.prefersReducedMotion)
        assertEquals(0, SurfaceMaterial.EINK_FLAT.elevationTenths)
        assertEquals(0, SurfaceMaterial.EINK_FLAT.shadowOpacityPct)
        assertEquals(15, SurfaceMaterial.EINK_FLAT.borderWidthTenths)
    }

    @Test
    fun bitExactCrossPlatformCatalogSha256ParityHashMatchesIos() {
        val payload = FreshStylesMaterialKit.canonicalCatalogPayload
        val lines = payload.split("\n")
        assertEquals(FreshStylesMaterialKit.CATALOG_SCHEMA_VERSION, lines.first())
        assertEquals(16, lines.count { it.startsWith("P|") })
        assertEquals(64, lines.count { it.startsWith("T|") })
        assertEquals(6, lines.count { it.startsWith("M|") })
        assertEquals(8102, payload.toByteArray(Charsets.UTF_8).size)

        val digest = FreshStylesMaterialKit.catalogSha256Hex
        assertEquals(64, digest.length)
        assertEquals(
            "Android catalog SHA-256 diverged from bit-exact iOS golden parity hash!",
            EXPECTED_CATALOG_SHA256_HEX,
            digest
        )
        assertEquals(EXPECTED_CATALOG_SHA256_HEX.take(12), FreshStylesMaterialKit.catalogSha256Short)
    }

    @Test
    fun deckStateOneTapSelectionApplyMatchPairAndLosslessUndo() {
        var state = FreshStyleDeckState(
            selection = FreshStyleSelection(
                palette = PalettePreset.NORDIC_FROST,
                surfaceMaterial = SurfaceMaterial.FROSTED_GLASS,
                themeMode = FreshThemeMode.LIGHT
            )
        )
        assertTrue(state.isApplied)
        assertFalse(state.canUndo)

        state = state.selectPalette(PalettePreset.CYBER_ACID)
        assertEquals(PalettePreset.CYBER_ACID, state.selection.palette)
        assertFalse(state.isApplied)
        assertTrue(state.canUndo)

        state = state.matchRecommendedPair()
        assertEquals(SurfaceMaterial.HAIRLINE_GRID, state.selection.surfaceMaterial)
        assertEquals(FreshThemeMode.DARK, state.selection.themeMode)
        assertFalse(state.selection.prefersDarkStatusBarIcons)

        state = state.selectMaterial(SurfaceMaterial.TACTILE_HARDWARE)
        assertEquals(SurfaceMaterial.TACTILE_HARDWARE, state.selection.surfaceMaterial)

        state = state.applyCurrentSelection()
        assertEquals(state.selection, state.appliedSelection)
        assertTrue(state.isApplied)

        // Lossless undo restores step by step
        state = state.undo()
        assertEquals(SurfaceMaterial.HAIRLINE_GRID, state.selection.surfaceMaterial)
        state = state.undo()
        assertEquals(FreshThemeMode.LIGHT, state.selection.themeMode)
        state = state.undo()
        assertEquals(PalettePreset.NORDIC_FROST, state.selection.palette)
        assertFalse(state.canUndo)
    }

    @Test
    fun fresh6PalettesHaveDistinctVisualIdentitiesAndRecommendedMaterials() {
        val fresh = PalettePreset.freshPresets
        assertEquals(6, fresh.size)
        // Each fresh palette has a distinct default canvas or accent hex identity
        val defaultAccents = fresh.map { it.defaultTokens.accentHex }.toSet()
        assertEquals(6, defaultAccents.size)
        // High legibility & E-Ink Monochrome both enforce AAA across all 4 modes
        assertTrue(PalettePreset.HIGH_LEGIBILITY.requiresAaa)
        assertTrue(PalettePreset.EINK_MONOCHROME.requiresAaa)
        assertEquals(2, PalettePreset.entries.count { it.requiresAaa })
        // Recommended materials cover key fresh surface pairings
        assertEquals(SurfaceMaterial.FROSTED_GLASS, PalettePreset.NORDIC_FROST.recommendedMaterial)
        assertEquals(SurfaceMaterial.PAPER_GRAIN, PalettePreset.MATCHA_STUDIO.recommendedMaterial)
        assertEquals(SurfaceMaterial.PAPER_GRAIN, PalettePreset.TERRACOTTA_CLAY.recommendedMaterial)
        assertEquals(SurfaceMaterial.TACTILE_HARDWARE, PalettePreset.DIETER_INDUSTRIAL.recommendedMaterial)
        assertEquals(SurfaceMaterial.HAIRLINE_GRID, PalettePreset.CYBER_ACID.recommendedMaterial)
        assertEquals(SurfaceMaterial.EINK_FLAT, PalettePreset.EINK_MONOCHROME.recommendedMaterial)
    }
}
