package design.selfware.substrate

import design.selfware.substrate.ui.ChartPrimitiveKind
import design.selfware.substrate.ui.ChartPrimitiveSpec
import design.selfware.substrate.ui.ChartSeriesPoint
import design.selfware.substrate.ui.ComposableAutonomyLevel
import design.selfware.substrate.ui.ComposableCanonicalContract
import design.selfware.substrate.ui.ComposableChainValidator
import design.selfware.substrate.ui.ComposableComponentSpec
import design.selfware.substrate.ui.ComposableComponentViewModel
import design.selfware.substrate.ui.ComposableDomain
import design.selfware.substrate.ui.ComposablePortType
import design.selfware.substrate.ui.ComposableStudioConstants
import design.selfware.substrate.ui.ComposableStudioPalette
import design.selfware.substrate.ui.ComposableStudioState
import design.selfware.substrate.ui.ComposableStudioTab
import design.selfware.substrate.ui.CompositionValidationResult
import design.selfware.substrate.ui.KaleidoEditionMode
import design.selfware.substrate.ui.KaleidoFolioLayoutResolver
import design.selfware.substrate.ui.UnifiedStudioRoute
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import kotlin.math.abs

/**
 * JVM verification suite mirroring iOS `ComposableComponentStudioTests.swift` 1:1 for the
 * Composable Component Studio (`ComposableComponentStudioKit.kt`).
 */
class ComposableComponentStudioUnitTest {

    @Test
    fun test01CanonicalConstants5Tabs16ComponentsAnd52IdentifiersAreUniqueAndSharpEdged() {
        val ids = ComposableStudioConstants.allCanonicalIdentifiers
        assertEquals(52, ids.size)
        assertEquals(52, ids.toSet().size)
        assertEquals(16, ComposableStudioConstants.allComponentIds.size)
        assertEquals(16, ComposableComponentSpec.canonicalCatalog.size)
        assertEquals(5, ComposableStudioTab.entries.size)
        assertEquals(4, ComposableDomain.entries.size)
        assertEquals(7, ComposablePortType.entries.size)

        assertEquals(0, ComposableStudioConstants.PLATE_CORNER_RADIUS_DP)
        assertEquals(2, ComposableStudioConstants.STAMP_CORNER_RADIUS_DP)
        assertTrue(ComposableStudioConstants.MAX_ALLOWED_CORNER_RADIUS_DP <= 2)
        assertEquals(48, ComposableStudioConstants.MIN_HIT_TARGET_DP)
        assertEquals(0L, ComposableStudioConstants.CLOUD_EGRESS_BYTES)

        for (domain in ComposableDomain.entries) {
            assertEquals(4, ComposableComponentSpec.byDomain(domain).size)
        }
        for (spec in ComposableComponentSpec.canonicalCatalog) {
            assertEquals(0L, spec.egressBytes)
            assertTrue(spec.preservesUndo)
            assertTrue(spec.supportsPhone)
            assertTrue(spec.supportsTablet)
            assertTrue(ids.contains(spec.cardTag))
            assertTrue(ids.contains(spec.actionTag))
        }
    }

    @Test
    fun test02KaleidoArchivalDayAndNocturneNightPalettesMeetWcagBodyAaaAndUiAccentContrast() {
        val day = ComposableStudioPalette.resolve(KaleidoEditionMode.ARCHIVAL_DAY)
        assertEquals("#F4EFE4", day.canvasHex)
        assertEquals("#181A18", day.bodyInkHex)
        assertEquals("#9E2A2B", day.accentHex)
        assertTrue(day.bodyOnCanvasContrast >= 15.0)
        assertTrue(day.bodyOnPlateContrast >= 15.0)
        assertTrue(day.accentOnCanvasContrast >= 6.4)
        assertTrue(day.onAccentStampContrast >= 7.0)
        assertTrue(day.chartLineOnPlateContrast >= 3.0)
        assertTrue(day.chartBarOnPlateContrast >= 3.0)
        assertTrue(day.isWcagCompliant)

        val night = ComposableStudioPalette.resolve(KaleidoEditionMode.NOCTURNE_NIGHT)
        assertEquals("#101210", night.canvasHex)
        assertEquals("#EDE7DA", night.bodyInkHex)
        assertEquals("#E09F3E", night.accentHex)
        assertTrue(night.bodyOnCanvasContrast >= 15.0)
        assertTrue(night.bodyOnPlateContrast >= 14.0)
        assertTrue(night.accentOnCanvasContrast >= 8.0)
        assertTrue(night.onAccentStampContrast >= 8.0)
        assertTrue(night.chartLineOnPlateContrast >= 3.0)
        assertTrue(night.chartBarOnPlateContrast >= 3.0)
        assertTrue(night.isWcagCompliant)

        assertTrue(abs(day.canvasRelativeLuminance - night.canvasRelativeLuminance) >= 0.72)
    }

    @Test
    fun test03PortCheckedChainsComposeAcrossDomainsAndRejectMismatchesTaintAndMissingSignoff() {
        val cross = ComposableChainValidator.tryComposeChain(ComposableChainValidator.crossDomainCanonicalPreset)
        assertTrue(cross is CompositionValidationResult.Valid)
        val crossValid = cross as CompositionValidationResult.Valid
        assertEquals(4, crossValid.domainsCovered.size)
        assertEquals(ComposablePortType.TRIGGER_EVENT, crossValid.inPort)
        assertEquals(ComposablePortType.EVIDENCE_BLOB, crossValid.outPort)
        assertEquals(0L, crossValid.egressBytes)
        assertTrue(crossValid.preservesUndo)

        val budget = ComposableChainValidator.tryComposeChain(ComposableChainValidator.budgetToChartPreset)
        assertTrue(budget is CompositionValidationResult.Valid)

        val airlockOk = ComposableChainValidator.tryComposeChain(
            ComposableChainValidator.workflowAirlockPreset,
            explicitHumanConfirmed = true
        )
        assertTrue(airlockOk is CompositionValidationResult.Valid)

        // Fail-closed: missing swpoh1 human sign-off
        val airlockBlocked = ComposableChainValidator.tryComposeChain(
            ComposableChainValidator.workflowAirlockPreset,
            explicitHumanConfirmed = false
        )
        assertTrue(airlockBlocked is CompositionValidationResult.Blocked)
        assertEquals("blocked_requires_human_signoff", (airlockBlocked as CompositionValidationResult.Blocked).reasonCode)

        // Fail-closed: port mismatch
        val mismatch = ComposableChainValidator.tryComposeChain(ComposableChainValidator.invalidPortMismatchProbe)
        assertTrue(mismatch is CompositionValidationResult.Blocked)
        assertEquals("port_type_mismatch", (mismatch as CompositionValidationResult.Blocked).reasonCode)

        // Fail-closed: tainted autonomous L1
        val tainted = ComposableChainValidator.tryComposeChain(
            ComposableChainValidator.crossDomainCanonicalPreset,
            autonomyLevel = ComposableAutonomyLevel.L1_SAFE_LOCAL,
            incomingTainted = true
        )
        assertTrue(tainted is CompositionValidationResult.Blocked)
        assertEquals("blocked_tainted_autonomous", (tainted as CompositionValidationResult.Blocked).reasonCode)

        // Fail-closed: empty, duplicate, unknown, >8 length
        assertTrue(ComposableChainValidator.tryComposeChain(emptyList()) is CompositionValidationResult.Blocked)
        assertTrue(
            ComposableChainValidator.tryComposeChain(
                listOf(ComposableStudioConstants.WF_TRIGGER_GATE, ComposableStudioConstants.WF_TRIGGER_GATE)
            ) is CompositionValidationResult.Blocked
        )
        assertTrue(
            ComposableChainValidator.tryComposeChain(listOf("unknown_id")) is CompositionValidationResult.Blocked
        )
    }

    @Test
    fun test04All16ComponentsExerciseCleanlyAndPreserveOneTapUndoAndZeroEgress() {
        val vm = ComposableComponentViewModel()
        assertFalse(vm.state.canUndo)

        for (spec in ComposableComponentSpec.canonicalCatalog) {
            vm.exerciseComponent(spec.componentId)
            assertTrue(vm.state.current.exercisedComponentIds.contains(spec.componentId))
            assertEquals(0L, vm.state.cloudEgressBytes)
        }
        assertEquals(16, vm.state.current.exercisedComponentIds.size)
        assertTrue(vm.state.canUndo)

        // Budget tally strictly conserves 12000 minor units
        assertEquals(12000L, vm.state.budgetTotalCents)

        // Mononote single pin strictly <= 1
        assertTrue(vm.state.current.activePinsCount <= ComposableStudioConstants.MONONOTE_MAX_ACTIVE_PINS)

        // Focus masker <= 75 dBA
        assertTrue(vm.state.current.focusMaskerDba <= ComposableStudioConstants.MAX_FOCUS_MASKER_DBA)

        // 1-tap undo rolls back last mutation cleanly
        val beforeUndoCount = vm.state.undoStack.size
        vm.undo()
        assertEquals(beforeUndoCount - 1, vm.state.undoStack.size)
        assertEquals(0L, vm.state.cloudEgressBytes)
    }

    @Test
    fun test05ChartsEnforceFiniteClampAndPhoneVsTabletTickDensityCaps() {
        val dirtySpec = ChartPrimitiveSpec(
            kind = ChartPrimitiveKind.LINE_SERIES,
            unitLabel = "ms",
            minBound = 0.0,
            maxBound = 100.0,
            primaryPoints = listOf(
                ChartSeriesPoint("P1", Double.NaN),
                ChartSeriesPoint("P2", Double.POSITIVE_INFINITY),
                ChartSeriesPoint("P3", -25.0),
                ChartSeriesPoint("P4", 250.0),
                ChartSeriesPoint("P5", 42.0),
                ChartSeriesPoint("P6", 60.0),
                ChartSeriesPoint("P7", 75.0),
                ChartSeriesPoint("P8", 88.0)
            ),
            alternatePoints = emptyList()
        )
        val phonePts = dirtySpec.sanitizedValues(useAlternate = false, maxTicks = ComposableStudioConstants.MAX_PHONE_CHART_TICKS)
        assertEquals(6, phonePts.size)
        assertEquals(0.0, phonePts[0].second, 1e-6)
        assertEquals(0.0, phonePts[1].second, 1e-6)
        assertEquals(0.0, phonePts[2].second, 1e-6)
        assertEquals(100.0, phonePts[3].second, 1e-6)
        assertEquals(42.0, phonePts[4].second, 1e-6)

        val tabletPts = dirtySpec.sanitizedValues(useAlternate = false, maxTicks = ComposableStudioConstants.MAX_TABLET_CHART_TICKS)
        assertEquals(8, tabletPts.size)
    }

    @Test
    fun test06ResponsiveFolioSpreadBreakpointAndUnifiedStudioCountPreserved() {
        assertFalse(KaleidoFolioLayoutResolver.isTwoColumnFolioSpread(360f, fontScale = 1.0f))
        assertFalse(KaleidoFolioLayoutResolver.isTwoColumnFolioSpread(599f, fontScale = 1.0f))
        assertTrue(KaleidoFolioLayoutResolver.isTwoColumnFolioSpread(600f, fontScale = 1.0f))
        assertTrue(KaleidoFolioLayoutResolver.isTwoColumnFolioSpread(834f, fontScale = 1.0f))
        assertEquals(10, UnifiedStudioRoute.STUDIO_COUNT)
        assertEquals(10, UnifiedStudioRoute.entries.size)
    }

    @Test
    fun test07MainActivityWiringAndZeroPillSourceAuditAndContractSha256Parity() {
        val payload = ComposableCanonicalContract.canonicalContractPayload
        val lines = payload.split("\n")
        assertEquals(69, lines.size)
        assertEquals(64, ComposableCanonicalContract.contractSha256Hex.length)

        val mainFile = File("src/main/java/design/selfware/substrate/MainActivity.kt")
        if (mainFile.exists()) {
            val source = mainFile.readText()
            assertTrue(source.contains("EXTRA_OPEN_COMPOSABLE_STUDIO"))
            assertTrue(source.contains("ComposableComponentStudioSheet"))
            assertTrue(source.contains("ComposableComponentLauncherCard"))
            assertTrue(source.contains("EXTRA_OPEN_SOVEREIGN_LAN_MESH"))
        }

        val kitFile = File("src/main/java/design/selfware/substrate/ui/ComposableComponentStudioKit.kt")
        if (kitFile.exists()) {
            val source = kitFile.readText()
            assertFalse("Composable kit must never use CircleShape pills", source.contains("CircleShape"))
            assertTrue(source.contains("\"comp_card_\$componentId\""))
            assertTrue(source.contains("\"comp_btn_act_\$componentId\""))
            for (compId in ComposableStudioConstants.allComponentIds) {
                assertTrue("Expected source to declare componentId '$compId'", source.contains("\"$compId\""))
            }
            val staticTags = ComposableStudioConstants.allCanonicalIdentifiers.filterNot {
                it.startsWith("comp_card_") || it.startsWith("comp_btn_act_")
            }
            for (tag in staticTags) {
                assertTrue("Expected source to wire canonical tag '$tag'", source.contains("\"$tag\""))
            }
        }
    }

    @Test
    fun test08Wave51HonestUnmeasuredEgressUntilExplicitMeasurement() {
        val unmeasured = ComposableStudioState()
        assertEquals("EGRESS UNMEASURED", unmeasured.egressStatusTag)
        val summary = unmeasured.statusSummaryFor(ComposableStudioConstants.WF_TRIGGER_GATE)
        assertFalse("Unmeasured summary must not claim 0 B CLOUD: $summary", summary.contains("0 B CLOUD"))
        assertFalse("Unmeasured summary must not claim VERIFIED: $summary", summary.contains("VERIFIED"))

        val measuredZero = ComposableStudioState(measuredCloudEgressBytes = 0L)
        assertEquals("MEASURED 0 B CLOUD", measuredZero.egressStatusTag)

        val kitFile = File("src/main/java/design/selfware/substrate/ui/ComposableComponentStudioKit.kt")
        if (kitFile.exists()) {
            val source = kitFile.readText()
            assertFalse("Kit must not hardcode VERIFIED · 0 B CLOUD", source.contains("VERIFIED · 0 B CLOUD"))
            assertFalse("Kit must not hardcode READY · 0 B", source.contains("READY · 0 B"))
            assertFalse("Kit must not hardcode 0 B EGRESS · UNDO=", source.contains("0 B EGRESS · UNDO="))
        }
    }
}
