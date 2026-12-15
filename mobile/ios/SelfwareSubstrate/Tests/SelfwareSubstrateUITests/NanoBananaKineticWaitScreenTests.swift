import XCTest
@testable import SelfwareSubstrateUI

final class NanoBananaKineticWaitScreenTests: XCTestCase {
    func testAllThreeSignatureScenesExposeCanonicalWireIdsAndAccessibilityIdentifiers() {
        XCTAssertEqual(NanoBananaWaitScene.allCases.count, 3)
        XCTAssertEqual(
            NanoBananaWaitScene.allCases.map(\.wireId),
            [
                "kaleido_fox_wax_press_day",
                "nocturne_astrolabe_fox_night",
                "tensor_prism_chronograph",
            ]
        )
        XCTAssertEqual(
            NanoBananaWaitScene.fromWireId("  KALEIDO_FOX_WAX_PRESS_DAY "),
            .kaleidoFoxWaxPressDay
        )
        XCTAssertEqual(
            NanoBananaWaitScene.fromWireId("nocturne_astrolabe_fox_night"),
            .nocturneAstrolabeFoxNight
        )
        XCTAssertEqual(
            NanoBananaWaitScene.fromWireId("tensor_prism_chronograph"),
            .tensorPrismChronograph
        )
        XCTAssertNil(NanoBananaWaitScene.fromWireId(nil))
        XCTAssertNil(NanoBananaWaitScene.fromWireId("   "))
        XCTAssertNil(NanoBananaWaitScene.fromWireId("neon_casino_wheel"))

        XCTAssertEqual(NanoBananaAccessibilityIds.studioRoot, "nano_banana_wait_studio_root")
        XCTAssertEqual(NanoBananaAccessibilityIds.kineticCanvas, "nano_banana_kinetic_canvas")
        XCTAssertEqual(NanoBananaAccessibilityIds.tabDay, "nano_banana_tab_day")
        XCTAssertEqual(NanoBananaAccessibilityIds.tabNight, "nano_banana_tab_night")
        XCTAssertEqual(NanoBananaAccessibilityIds.tabPrism, "nano_banana_tab_prism")
        XCTAssertEqual(NanoBananaAccessibilityIds.stampTrigger, "nano_banana_stamp_trigger")
        XCTAssertEqual(NanoBananaAccessibilityIds.telemetryStrip, "nano_banana_telemetry_strip")
        XCTAssertEqual(NanoBananaAccessibilityIds.closeButton, "nano_banana_close_button")
        XCTAssertEqual(
            NanoBananaAccessibilityIds.telemetryStripText,
            "0 B EGRESS · 60/120 HZ VECTOR · REDUCE-MOTION SAFE"
        )
    }

    func testKineticCadenceTiersAndHydrationStageProgression() {
        XCTAssertEqual(
            NanoBananaKineticCadence.allCases.map(\.badgeLabel),
            ["CALM ARCHIVAL 0.5x", "HOROLOGICAL FLASH 1.0x", "OVERDRIVE STAMP 1.6x"]
        )
        XCTAssertEqual(NanoBananaKineticCadence.calmArchival.speedMultiplier, 0.5, accuracy: 1e-9)
        XCTAssertEqual(NanoBananaKineticCadence.horologicalFlash.speedMultiplier, 1.0, accuracy: 1e-9)
        XCTAssertEqual(NanoBananaKineticCadence.overdriveStamp.speedMultiplier, 1.6, accuracy: 1e-9)

        XCTAssertEqual(NanoBananaHydrationStage.forProgress(0.10), .endpointRadar)
        XCTAssertEqual(NanoBananaHydrationStage.forProgress(0.40), .localStackSpawn)
        XCTAssertEqual(NanoBananaHydrationStage.forProgress(0.75), .ggufTensorHydration)
        XCTAssertEqual(NanoBananaHydrationStage.forProgress(0.96), .zdrAirlockReady)
        XCTAssertEqual(NanoBananaHydrationStage.forProgress(nil), .ggufTensorHydration)
        XCTAssertEqual(
            NanoBananaHydrationStage.canonicalTrail,
            "Endpoint Radar -> Local Stack Spawn -> GGUF Tensor Hydration -> ZDR Airlock Ready"
        )
    }

    func testWcagAaaContrastLuminanceSeparationAndMineralHsvGuardPassAcrossAllScenes() {
        let lumSep = NanoBananaColorAudit.dayNightLuminanceSeparation()
        XCTAssertGreaterThanOrEqual(lumSep, 0.72)

        for scene in NanoBananaWaitScene.allCases {
            let primaryRatio = NanoBananaColorAudit.wcagContrastRatio(
                foregroundHex: scene.inkHex,
                backgroundHex: scene.surfaceHex
            )
            XCTAssertGreaterThanOrEqual(
                primaryRatio,
                13.5,
                "Primary text contrast for \(scene.wireId) must clear >= 13.5:1 (got \(primaryRatio))"
            )

            let mutedRatio = NanoBananaColorAudit.wcagContrastRatio(
                foregroundHex: scene.mutedInkHex,
                backgroundHex: scene.surfaceHex
            )
            XCTAssertGreaterThanOrEqual(mutedRatio, 7.0)

            let nonTextTokens = [
                scene.borderRuleHex,
                scene.claspAccentHex,
                scene.primaryAccentHex,
                scene.secondaryAccentHex,
                scene.tertiaryAccentHex,
            ]
            for token in nonTextTokens {
                let geomRatio = NanoBananaColorAudit.wcagContrastRatio(
                    foregroundHex: token,
                    backgroundHex: scene.surfaceHex
                )
                XCTAssertGreaterThanOrEqual(
                    geomRatio,
                    3.0,
                    "Non-text geometry token \(token) on \(scene.surfaceHex) for \(scene.wireId) must clear >= 3.0:1 (got \(geomRatio))"
                )
            }

            let allHexes = nonTextTokens + [
                scene.surfaceHex,
                scene.surfaceAltHex,
                scene.inkHex,
                scene.mutedInkHex,
                scene.waxCoreHex,
                scene.waxHighlightHex,
                scene.waxShadowHex,
            ]
            for hex in allHexes {
                XCTAssertTrue(
                    NanoBananaColorAudit.isMineralLuxurySafe(hex),
                    "Expected mineral/metallic luxury HSV safety for \(hex) in \(scene.wireId)"
                )
            }
        }

        XCTAssertFalse(NanoBananaColorAudit.isMineralLuxurySafe("#FF00FF"))
        XCTAssertFalse(NanoBananaColorAudit.isMineralLuxurySafe("#39FF14"))
        XCTAssertFalse(NanoBananaColorAudit.isMineralLuxurySafe("#00FFFF"))
    }

    func testDeterministicKeyframeMathAndReduceMotionThermalFreeze() {
        let keyframes: [Double] = [0.0, 0.25, 0.50, 0.75]
        for kf in keyframes {
            let calipers = NanoBananaHorologicalMath.radialCalipers(phase: kf)
            XCTAssertEqual(calipers.count, 8)
            XCTAssertEqual(calipers, NanoBananaHorologicalMath.radialCalipers(phase: kf))
            for cal in calipers {
                XCTAssertTrue((0.0...1.0).contains(cal.pivot.x))
                XCTAssertTrue((0.0...1.0).contains(cal.pivot.y))
                XCTAssertTrue((0.0...1.0).contains(cal.needleTip.x))
                XCTAssertTrue((0.0...1.0).contains(cal.needleTip.y))
            }

            let gears = NanoBananaHorologicalMath.planetaryEscapementGears(phase: kf)
            XCTAssertEqual(gears.count, 8)
            for gear in gears {
                XCTAssertTrue((0.0...1.0).contains(gear.center.x))
                XCTAssertTrue((0.0...1.0).contains(gear.center.y))
            }

            let facets = NanoBananaHorologicalMath.origamiFoxCrestFacets(phase: kf)
            XCTAssertEqual(facets.count, 14)
            for facet in facets {
                XCTAssertGreaterThanOrEqual(facet.vertices.count, 3)
                for pt in facet.vertices {
                    XCTAssertTrue((0.35...0.65).contains(pt.x))
                    XCTAssertTrue((0.35...0.65).contains(pt.y))
                }
            }

            let shockR = NanoBananaHorologicalMath.waxShockwaveRadius(phase: kf)
            XCTAssertTrue((0.16...0.36).contains(shockR))

            let embers = NanoBananaHorologicalMath.goldLeafEmbers(phase: kf)
            XCTAssertEqual(embers.count, 18)

            let ribbons = NanoBananaHorologicalMath.prismDispersionRibbons(phase: kf, phaseProgress: 0.8)
            XCTAssertEqual(ribbons.count, 4)
        }

        let g0 = NanoBananaHorologicalMath.planetaryEscapementGears(phase: 0.0)[0]
        let g25 = NanoBananaHorologicalMath.planetaryEscapementGears(phase: 0.25)[0]
        XCTAssertNotEqual(g0.center, g25.center)
        XCTAssertLessThan(g25.orbitAngleRad, g0.orbitAngleRad)

        let frozenA = NanoBananaHorologicalMath.resolvePhase(clockPhase: 0.11, reduceMotion: true)
        let frozenB = NanoBananaHorologicalMath.resolvePhase(clockPhase: 0.87, reduceMotion: true)
        let thermalFrozen = NanoBananaHorologicalMath.resolvePhase(
            clockPhase: 0.63,
            reduceMotion: false,
            thermalCritical: true
        )
        XCTAssertEqual(frozenA, 0.25, accuracy: 1e-9)
        XCTAssertEqual(frozenA, frozenB, accuracy: 1e-9)
        XCTAssertEqual(frozenA, thermalFrozen, accuracy: 1e-9)

        XCTAssertEqual(
            NanoBananaHorologicalMath.resolvePhase(
                clockPhase: 0.12,
                reduceMotion: true,
                deterministicPhaseOverride: 0.75
            ),
            0.75,
            accuracy: 1e-9
        )
    }

    func testSwiftUIViewsInstantiateCleanlyWithDeterministicOverrides() {
        let canvas = NanoBananaKineticWaitCanvas(
            scene: .tensorPrismChronograph,
            phaseProgress: 0.68,
            reduceMotionOverride: true,
            deterministicPhaseOverride: 0.50
        )
        XCTAssertEqual(canvas.scene, .tensorPrismChronograph)

        let studio = NanoBananaWaitScreenStudioView(
            initialScene: .kaleidoFoxWaxPressDay,
            initialCadence: .horologicalFlash,
            phaseProgress: 0.42,
            reduceMotionOverride: false,
            deterministicPhaseOverride: 0.25
        )
        XCTAssertEqual(studio.phaseProgress, 0.42)
    }
}
