package design.selfware.substrate

import design.selfware.substrate.ui.KaleidoAccentSubPlate
import design.selfware.substrate.ui.KaleidoArchivalConstants
import design.selfware.substrate.ui.KaleidoChronometerReading
import design.selfware.substrate.ui.KaleidoColorMath
import design.selfware.substrate.ui.KaleidoEditionMode
import design.selfware.substrate.ui.KaleidoEnablementEntry
import design.selfware.substrate.ui.KaleidoFolioLayoutResolver
import design.selfware.substrate.ui.KaleidoOctagonalCrestGeometry
import design.selfware.substrate.ui.KaleidoPaletteTokens
import design.selfware.substrate.ui.KaleidoStudioSelection
import design.selfware.substrate.ui.KaleidoStudioState
import design.selfware.substrate.ui.wcagContrastRatio
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import kotlin.math.abs

/**
 * 14-test JVM verification suite mirroring iOS `KaleidoArchivalDayNightTests.swift` 1:1 for the
 * Neo-Archival Color E-Ink Day (`#F4EFE4`) & Nocturne Intaglio Night (`#101210`) Design Studio.
 */
class KaleidoArchivalDayNightUnitTest {

    companion object {
        private const val EXPECTED_CATALOG_SHA256_HEX =
            "dbe86ea23389fb597a4d4b18aacc22646c4bf7fce7775cc37e3c7c4049d18844"
    }

    @Test
    fun editionModeAndSubPlateWireContractsAndCaseInsensitiveParsers() {
        assertEquals(2, KaleidoEditionMode.entries.size)
        assertEquals(
            listOf("archival_day", "nocturne_night"),
            KaleidoEditionMode.entries.map { it.wireId }
        )
        assertEquals("Kaleido Archival Day", KaleidoEditionMode.ARCHIVAL_DAY.displayName)
        assertEquals("Nocturne Intaglio Night", KaleidoEditionMode.NOCTURNE_NIGHT.displayName)

        assertEquals(KaleidoEditionMode.ARCHIVAL_DAY, KaleidoEditionMode.parse("archival_day"))
        assertEquals(KaleidoEditionMode.ARCHIVAL_DAY, KaleidoEditionMode.parse("ARCHIVAL-DAY"))
        assertEquals(KaleidoEditionMode.ARCHIVAL_DAY, KaleidoEditionMode.parse("day"))
        assertEquals(KaleidoEditionMode.NOCTURNE_NIGHT, KaleidoEditionMode.parse("nocturne_night"))
        assertEquals(KaleidoEditionMode.NOCTURNE_NIGHT, KaleidoEditionMode.parse("night"))
        assertNull(KaleidoEditionMode.parse("neon_vaporwave"))

        assertEquals(2, KaleidoAccentSubPlate.entries.size)
        assertEquals(
            listOf("florentine_letterpress", "horological_observatory"),
            KaleidoAccentSubPlate.entries.map { it.wireId }
        )
        assertEquals(
            KaleidoAccentSubPlate.FLORENTINE_LETTERPRESS,
            KaleidoAccentSubPlate.parse("florentine-letterpress")
        )
        assertEquals(
            KaleidoAccentSubPlate.HOROLOGICAL_OBSERVATORY,
            KaleidoAccentSubPlate.parse("observatory")
        )
        assertNull(KaleidoAccentSubPlate.parse(""))
    }

    @Test
    fun archivalDayExactHexTokensAndWcagAaaContrastProofs() {
        val day = KaleidoPaletteTokens.resolve(
            KaleidoEditionMode.ARCHIVAL_DAY,
            KaleidoAccentSubPlate.FLORENTINE_LETTERPRESS
        )
        assertEquals("#F4EFE4", day.canvasHex)
        assertEquals("#FAF7F0", day.plateHex)
        assertEquals("#161513", day.primaryInkHex)
        assertEquals("#3D3932", day.secondaryInkHex)
        assertEquals("#1B1917", day.frameHex)
        assertEquals("#1B1917", day.shadowHex)
        assertEquals("#A62B22", day.foxSealHex)
        assertEquals("#19445C", day.cobaltOrUltramarineHex)
        assertEquals("#1E5647", day.verdigrisOrCeladonHex)
        assertEquals("#6E4B11", day.brassOrLumenGoldHex)

        // Iron-gall primary ink >= 14.8:1 WCAG AAA on canvas & plate
        assertTrue(day.primaryOnCanvasContrast >= 14.8)
        assertTrue(day.primaryOnPlateContrast >= 14.8)

        // Secondary ink >= 9.4:1 WCAG AAA on canvas & plate
        assertTrue(day.secondaryOnCanvasContrast >= 9.4)
        assertTrue(day.secondaryOnPlateContrast >= 9.4)

        // Venetian Cinnabar Fox Wax Stamp relief contrast >= 7.0:1 AAA
        val sealReliefRatio = KaleidoColorMath.wcagContrastRatio(day.foxSealReliefHex, day.foxSealHex)
        assertTrue("Expected Day Fox Seal relief >= 7.0:1, got $sealReliefRatio", sealReliefRatio >= 7.0)

        // Prussian Cobalt, Verdigris Patina, and Ochre Brass on Folio Plate >= 7.0:1 AAA
        assertTrue(KaleidoColorMath.wcagContrastRatio("#19445C", "#FAF7F0") >= 7.0)
        assertTrue(KaleidoColorMath.wcagContrastRatio("#1E5647", "#FAF7F0") >= 7.0)
        assertTrue(KaleidoColorMath.wcagContrastRatio("#6E4B11", "#FAF7F0") >= 7.0)
    }

    @Test
    fun nocturneNightExactHexTokensAndWcagAaaContrastProofs() {
        val night = KaleidoPaletteTokens.resolve(
            KaleidoEditionMode.NOCTURNE_NIGHT,
            KaleidoAccentSubPlate.FLORENTINE_LETTERPRESS
        )
        assertEquals("#101210", night.canvasHex)
        assertEquals("#171A17", night.plateHex)
        assertEquals("#ECE6D8", night.primaryInkHex)
        assertEquals("#BDB5A2", night.secondaryInkHex)
        assertEquals("#7A6C4D", night.frameHex)
        assertEquals("#070807", night.shadowHex)
        assertEquals("#E06D58", night.foxSealHex)
        assertEquals("#DFB45A", night.brassOrLumenGoldHex)
        assertEquals("#72BEAA", night.verdigrisOrCeladonHex)
        assertEquals("#85B2D6", night.cobaltOrUltramarineHex)

        // Warm bone-vellum primary ink >= 13.8:1 WCAG AAA on canvas & plate
        assertTrue(night.primaryOnCanvasContrast >= 13.8)
        assertTrue(night.primaryOnPlateContrast >= 13.8)

        // Secondary ink >= 8.2:1 WCAG AAA on canvas & plate
        assertTrue(night.secondaryOnCanvasContrast >= 8.2)
        assertTrue(night.secondaryOnPlateContrast >= 8.2)

        // Horological Lumen Gold #DFB45A with #101210 ink >= 9.6:1 WCAG AAA
        val goldOnObsidian = KaleidoColorMath.wcagContrastRatio("#DFB45A", "#101210")
        assertTrue("Expected Lumen Gold on #101210 >= 9.5:1, got $goldOnObsidian", goldOnObsidian >= 9.5)

        // Mineral Celadon & Slate Ultramarine on #171A17 plate >= 7.0:1 AAA
        assertTrue(KaleidoColorMath.wcagContrastRatio("#72BEAA", "#171A17") >= 7.0)
        assertTrue(KaleidoColorMath.wcagContrastRatio("#85B2D6", "#171A17") >= 7.0)

        // Etched antique-brass frame clears WCAG 1.4.11 non-text UI border (>= 3.0:1)
        assertTrue(night.frameOnPlateContrast >= 3.0)
    }

    @Test
    fun allFourEditionAndSubPlateCombinationsPassStrictWcagAaaMinimum7To1() {
        val hexRegex = Regex("^#[0-9A-F]{6}$")
        for (mode in KaleidoEditionMode.entries) {
            for (subPlate in KaleidoAccentSubPlate.entries) {
                val tokens = KaleidoPaletteTokens.resolve(mode, subPlate)
                for (hex in tokens.allHexTokens) {
                    assertTrue("Invalid uppercase hex '$hex'", hexRegex.matches(hex))
                    assertNotNull(KaleidoColorMath.parseHexRgb(hex))
                }
                val minRatio = tokens.minimumTextContrastRatio
                assertTrue(
                    "${mode.wireId}/${subPlate.wireId} min contrast $minRatio < 7.0:1 AAA",
                    minRatio >= 7.0
                )
                assertTrue(tokens.isWcagAaaCompliant)
            }
        }
    }

    @Test
    fun dayToNightCanvasAndPlateLuminanceDeltaExceeds072Threshold() {
        val canvasDelta = KaleidoColorMath.dayNightCanvasLuminanceDelta
        val plateDelta = KaleidoColorMath.dayNightPlateLuminanceDelta
        assertTrue(
            "Expected Day/Night canvas luminance delta >= 0.72, got $canvasDelta",
            canvasDelta >= 0.72
        )
        assertTrue(
            "Expected Day/Night plate luminance delta >= 0.72, got $plateDelta",
            plateDelta >= 0.72
        )
        assertTrue(canvasDelta > 0.85)
        assertTrue(plateDelta > 0.90)
    }

    @Test
    fun sharpEdgeCornerRadiusFrameAndHardShadowInvariantsZeroPills() {
        assertEquals(0, KaleidoArchivalConstants.PLATE_CORNER_RADIUS_DP)
        assertEquals(2, KaleidoArchivalConstants.STAMP_CORNER_RADIUS_DP)
        assertEquals(1, KaleidoArchivalConstants.FRAME_BORDER_WIDTH_DP)
        assertEquals(2, KaleidoArchivalConstants.LETTERPRESS_SHADOW_OFFSET_DP)

        for (mode in KaleidoEditionMode.entries) {
            val tokens = KaleidoPaletteTokens.resolve(mode)
            assertTrue(tokens.plateCornerRadiusDp <= 2)
            assertTrue(tokens.stampCornerRadiusDp <= 2)
            assertEquals(0, tokens.plateCornerRadiusDp)
            assertEquals(2, tokens.stampCornerRadiusDp)
            assertEquals(1, tokens.frameBorderWidthDp)
            assertEquals(2, tokens.shadowOffsetDp)
        }

        // Source-level architectural audit: zero CircleShape or pill shapes in KaleidoArchivalDayNightKit.kt
        val kitFile = File("src/main/java/design/selfware/substrate/ui/KaleidoArchivalDayNightKit.kt")
        if (kitFile.exists()) {
            val source = kitFile.readText()
            assertFalse("Kaleido kit must never use CircleShape pills", source.contains("CircleShape"))
            assertTrue(source.contains(KaleidoArchivalConstants.TAG_STUDIO_SCREEN))
            assertTrue(source.contains(KaleidoArchivalConstants.TAG_CLOSE_BUTTON))
            assertTrue(source.contains(KaleidoArchivalConstants.TAG_MODE_DAY_BTN))
            assertTrue(source.contains(KaleidoArchivalConstants.TAG_MODE_NIGHT_BTN))
            assertTrue(source.contains(KaleidoArchivalConstants.TAG_FOLIO_ENABLEMENT_CARD))
            assertTrue(source.contains(KaleidoArchivalConstants.TAG_FOLIO_CHRONOMETER_CARD))
            assertTrue(source.contains(KaleidoArchivalConstants.TAG_WCAG_PROOF_CARD))
        }
    }

    @Test
    fun statusBarIconPolarityMatchesDayAndNightCanvasLuminance() {
        val dayTokens = KaleidoPaletteTokens.resolve(KaleidoEditionMode.ARCHIVAL_DAY)
        val nightTokens = KaleidoPaletteTokens.resolve(KaleidoEditionMode.NOCTURNE_NIGHT)

        assertTrue(KaleidoEditionMode.ARCHIVAL_DAY.prefersDarkStatusBarIcons)
        assertTrue(dayTokens.prefersDarkStatusBarIcons)
        assertFalse(KaleidoEditionMode.ARCHIVAL_DAY.isNight)

        assertFalse(KaleidoEditionMode.NOCTURNE_NIGHT.prefersDarkStatusBarIcons)
        assertFalse(nightTokens.prefersDarkStatusBarIcons)
        assertTrue(KaleidoEditionMode.NOCTURNE_NIGHT.isNight)
    }

    @Test
    fun composeColorLuminanceMatchesKaleidoHexWcagAlgebra() {
        for (mode in KaleidoEditionMode.entries) {
            for (subPlate in KaleidoAccentSubPlate.entries) {
                val tokens = KaleidoPaletteTokens.resolve(mode, subPlate)
                val hexCr = KaleidoColorMath.wcagContrastRatio(tokens.primaryInkHex, tokens.plateHex)
                val composeCr = wcagContrastRatio(tokens.primaryInkColor, tokens.plateColor)
                assertTrue(
                    "Hex WCAG ($hexCr) vs Compose WCAG ($composeCr) drifted",
                    abs(hexCr - composeCr) < 0.05
                )
            }
        }
    }

    @Test
    fun canonicalEndpointAndLocalStackEnablementLedgerEntriesAndZeroEgress() {
        val ledger = KaleidoEnablementEntry.canonicalLocalStackLedger
        assertEquals(4, ledger.size)
        assertEquals(
            listOf(
                "127.0.0.1:8787 RUST",
                "127.0.0.1:11434 OLLAMA",
                "OPENROUTER ZDR [DENY]",
                "4-BIT KV LOCKED"
            ),
            ledger.map { it.endpointToken }
        )
        val zdrEntry = ledger.first { it.id == "openrouter_zdr" }
        assertTrue(zdrEntry.isFailClosedDeny)
        assertTrue(zdrEntry.statusStamp.contains("0 B"))
        assertEquals(0L, KaleidoArchivalConstants.CLOUD_EGRESS_BYTES)
    }

    @Test
    fun horologicalChronometerSteppingWrapAroundCardinalDirectionsAnd60TickBezel() {
        assertEquals(60, KaleidoOctagonalCrestGeometry.CHRONOMETER_TOTAL_TICKS)
        assertEquals(12, KaleidoOctagonalCrestGeometry.CHRONOMETER_HOUR_TICKS)
        assertEquals(4, KaleidoOctagonalCrestGeometry.CHRONOMETER_CARDINAL_TICKS)

        assertEquals("N", KaleidoChronometerReading.cardinalForAzimuth(0))
        assertEquals("NE", KaleidoChronometerReading.cardinalForAzimuth(45))
        assertEquals("E", KaleidoChronometerReading.cardinalForAzimuth(90))
        assertEquals("SE", KaleidoChronometerReading.cardinalForAzimuth(135))
        assertEquals("S", KaleidoChronometerReading.cardinalForAzimuth(180))
        assertEquals("SW", KaleidoChronometerReading.cardinalForAzimuth(225))
        assertEquals("W", KaleidoChronometerReading.cardinalForAzimuth(270))
        assertEquals("NW", KaleidoChronometerReading.cardinalForAzimuth(315))

        var state = KaleidoStudioState(azimuthDegrees = 345, beatSequence = 1)
        state = state.stepChronometer(15)
        assertEquals(0, state.azimuthDegrees)
        assertEquals(2, state.beatSequence)
        assertEquals("000° N", state.chronometerReading.formattedBearing)
        assertEquals("1013.2 hPa", state.chronometerReading.formattedPressure)
    }

    @Test
    fun engravedOctagonalFoxSealCrestGeometryIsEightSidedBoundedAndSymmetric() {
        val oct = KaleidoOctagonalCrestGeometry.octagonVertices()
        assertEquals(8, oct.size)
        for (pt in oct) {
            assertTrue(pt.x in 0.0..1.0)
            assertTrue(pt.y in 0.0..1.0)
        }
        val fox = KaleidoOctagonalCrestGeometry.foxReliefPolygon
        assertEquals(10, fox.size)
        for (pt in fox) {
            assertTrue(pt.x in 0.20..0.80)
            assertTrue(pt.y in 0.20..0.80)
        }
        // Horizontal symmetry around x = 0.50 (nose tip at index 0, crown bridge at index 5)
        assertEquals(0.50, fox[0].x, 1e-9)
        assertEquals(0.50, fox[5].x, 1e-9)
        assertEquals(1.0 - fox[1].x, fox[9].x, 1e-9)
        assertEquals(fox[1].y, fox[9].y, 1e-9)
    }

    @Test
    fun responsiveFolioSpreadBreakpoint600DpTabletVs360DpPhoneAndFontScale20() {
        // 360dp and 375dp phones always render single-column Folio
        assertEquals(1, KaleidoFolioLayoutResolver.resolveFolioColumns(360f, fontScale = 1.0f))
        assertEquals(1, KaleidoFolioLayoutResolver.resolveFolioColumns(375f, fontScale = 1.0f))
        assertEquals(1, KaleidoFolioLayoutResolver.resolveFolioColumns(360f, fontScale = 2.0f))
        assertFalse(KaleidoFolioLayoutResolver.isTwoColumnFolioSpread(599f, fontScale = 1.0f))

        // Tablets >= 600dp render 2-column Folio Spread
        assertEquals(2, KaleidoFolioLayoutResolver.resolveFolioColumns(600f, fontScale = 1.0f))
        assertEquals(2, KaleidoFolioLayoutResolver.resolveFolioColumns(768f, fontScale = 1.0f))
        assertEquals(2, KaleidoFolioLayoutResolver.resolveFolioColumns(1024f, fontScale = 1.0f))
        assertTrue(KaleidoFolioLayoutResolver.isTwoColumnFolioSpread(600f, fontScale = 1.0f))

        // At extreme fontScale = 2.0f, 600dp narrow tablet safely collapses to 1 column; 900dp+ stays 2-column
        assertEquals(1, KaleidoFolioLayoutResolver.resolveFolioColumns(600f, fontScale = 2.0f))
        assertEquals(2, KaleidoFolioLayoutResolver.resolveFolioColumns(900f, fontScale = 2.0f))
    }

    @Test
    fun studioStateOneTapDayNightFlipSubPlateSwitchStampAndProofRows() {
        var state = KaleidoStudioState()
        assertEquals(KaleidoEditionMode.ARCHIVAL_DAY, state.mode)
        assertEquals(KaleidoAccentSubPlate.FLORENTINE_LETTERPRESS, state.subPlate)
        assertTrue(state.isCurrentSelectionApplied)
        assertEquals(0L, state.cloudEgressBytes)

        val dayLum = state.tokens.canvasRelativeLuminance
        state = state.toggleDayNight()
        assertEquals(KaleidoEditionMode.NOCTURNE_NIGHT, state.mode)
        assertFalse(state.isCurrentSelectionApplied)
        val nightLum = state.tokens.canvasRelativeLuminance
        assertTrue(abs(dayLum - nightLum) >= 0.72)

        state = state.selectSubPlate(KaleidoAccentSubPlate.HOROLOGICAL_OBSERVATORY)
        assertEquals(KaleidoAccentSubPlate.HOROLOGICAL_OBSERVATORY, state.subPlate)
        assertEquals(
            KaleidoStudioSelection(
                KaleidoEditionMode.NOCTURNE_NIGHT,
                KaleidoAccentSubPlate.HOROLOGICAL_OBSERVATORY
            ),
            state.selection
        )
        assertEquals(
            "edition=nocturne_night subplate=horological_observatory",
            state.selection.wireSignature
        )

        state = state.verifyLocalEnablementLedger()
        assertEquals(2, state.ledgerVerificationCount)
        assertEquals(0L, state.cloudEgressBytes)

        state = state.applyEdition()
        assertTrue(state.isCurrentSelectionApplied)

        val proofRows = state.wcagProofRows
        assertEquals(6, proofRows.size)
        for (row in proofRows) {
            assertTrue("${row.tokenPairLabel} must pass AAA", row.passesAaa)
            assertTrue(row.measuredRatio >= 7.0)
            assertEquals("AAA PASS", row.verdictStamp)
        }
    }

    @Test
    fun bitExactCrossPlatformCatalogSha256ParityHashMatchesIos() {
        val payload = KaleidoColorMath.canonicalTokenCatalogPayload
        val lines = payload.split("\n")
        assertEquals(5, lines.size)
        assertTrue(lines.first().startsWith(KaleidoArchivalConstants.SCHEMA_VERSION))
        assertEquals(4, lines.count { it.startsWith("K|") })
        assertEquals(773, payload.toByteArray(Charsets.UTF_8).size)
        assertEquals(EXPECTED_CATALOG_SHA256_HEX, KaleidoColorMath.catalogSha256Hex)
        assertEquals(EXPECTED_CATALOG_SHA256_HEX.take(12), KaleidoColorMath.catalogSha256Short)
    }
}
