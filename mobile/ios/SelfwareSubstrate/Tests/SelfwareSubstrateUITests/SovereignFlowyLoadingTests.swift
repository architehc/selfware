import XCTest
@testable import SelfwareSubstrateUI

final class SovereignFlowyLoadingTests: XCTestCase {
    func testAllSixCanvasStylesExposeDistinctWireIdsAndHonestPresets() {
        XCTAssertEqual(SovereignLoadingCanvasStyle.allCases.count, 6)
        let wireIds = Set(SovereignLoadingCanvasStyle.allCases.map(\.wireId))
        XCTAssertEqual(wireIds, [
            "model_cold_load_hawq",
            "voice_thinking_morph",
            "pq_signing_attestation",
            "lean4_formal_verification",
            "vision_ocr_sensor_dsp",
            "app_builder_migration",
        ])
        for style in SovereignLoadingCanvasStyle.allCases {
            XCTAssertFalse(style.displayName.isEmpty)
            XCTAssertFalse(style.defaultPhaseTitle.isEmpty)
            XCTAssertFalse(style.defaultSubtitle.isEmpty)
            XCTAssertFalse(style.telemetryTag.isEmpty)
            XCTAssertGreaterThan(style.cycleDurationSeconds, 1.0)
        }
    }

    func testAllSixEvaluatorsAreDeterministicAndStrictlyBoundedInUnitSquare() {
        let phases: [Double] = [0.0, 0.13, 0.25, 0.5, 0.77, 0.99]
        for style in SovereignLoadingCanvasStyle.allCases {
            for phase in phases {
                let first = SovereignFlowyMath.samplePrimaryPath(for: style, phase: phase, reduceMotion: false)
                let second = SovereignFlowyMath.samplePrimaryPath(for: style, phase: phase, reduceMotion: false)
                XCTAssertEqual(first, second, "Non-deterministic output for \(style.wireId) at phase \(phase)")
                XCTAssertGreaterThanOrEqual(first.count, 16, "Too few points for \(style.wireId)")
                for pt in first {
                    XCTAssertGreaterThanOrEqual(pt.x, 0.0, "x < 0 for \(style.wireId)")
                    XCTAssertLessThanOrEqual(pt.x, 1.0, "x > 1 for \(style.wireId)")
                    XCTAssertGreaterThanOrEqual(pt.y, 0.0, "y < 0 for \(style.wireId)")
                    XCTAssertLessThanOrEqual(pt.y, 1.0, "y > 1 for \(style.wireId)")
                }
            }
        }
    }

    func testReduceMotionFreezesAllSixStylesWithZeroOscillation() {
        for style in SovereignLoadingCanvasStyle.allCases {
            let p0 = SovereignFlowyMath.samplePrimaryPath(for: style, phase: 0.0, reduceMotion: true)
            let p1 = SovereignFlowyMath.samplePrimaryPath(for: style, phase: 0.37, reduceMotion: true)
            let p2 = SovereignFlowyMath.samplePrimaryPath(for: style, phase: 0.89, reduceMotion: true)
            let pNan = SovereignFlowyMath.samplePrimaryPath(for: style, phase: .nan, reduceMotion: true)
            XCTAssertEqual(p0, p1, "Reduce Motion leaked motion for \(style.wireId)")
            XCTAssertEqual(p1, p2, "Reduce Motion leaked motion for \(style.wireId)")
            XCTAssertEqual(p0, pNan, "Reduce Motion failed NaN fallback for \(style.wireId)")
        }
    }

    func testActiveMotionAdvancesSmoothlyAndAllSixStylesAreGeometricallyDistinct() {
        var signatures: Set<[SovereignFlowyPoint]> = []
        for style in SovereignLoadingCanvasStyle.allCases {
            let t0 = SovereignFlowyMath.samplePrimaryPath(for: style, phase: 0.0, reduceMotion: false)
            let t1 = SovereignFlowyMath.samplePrimaryPath(for: style, phase: 0.37, reduceMotion: false)
            XCTAssertNotEqual(t0, t1, "Expected live motion progression for \(style.wireId)")
            signatures.insert(t0)
        }
        XCTAssertEqual(signatures.count, 6, "All 6 styles must produce distinct geometric paths")

        // Verify celestial orrery orbital nodes remain bounded in [0, 1]
        for orbit in 0..<3 {
            let node = SovereignFlowyMath.celestialOrreryNode(orbitIndex: orbit, phase: 0.42)
            XCTAssertTrue(node.x >= 0.0 && node.x <= 1.0)
            XCTAssertTrue(node.y >= 0.0 && node.y <= 1.0)
        }
    }

    func testHonestWaitingContextNeverFabricatesProgressOrZeroEgress() {
        let indeterminate = SovereignWaitingContext.preset(for: .inkSumiBloom)
        XCTAssertFalse(indeterminate.hasMeasuredByteProgress)
        XCTAssertNil(indeterminate.clampedProgressFraction)
        XCTAssertTrue(indeterminate.honestProgressSummary.contains("indeterminate"))
        XCTAssertTrue(indeterminate.egressBadgeText.contains("0 B"))

        let withElapsed = SovereignWaitingContext.preset(for: .celestialOrrery, elapsedSeconds: 2.3)
        XCTAssertFalse(withElapsed.hasMeasuredByteProgress)
        XCTAssertTrue(withElapsed.honestProgressSummary.contains("2.3s"))
        XCTAssertTrue(withElapsed.honestProgressSummary.contains("indeterminate"))

        let invalidTotal = SovereignWaitingContext.preset(for: .auroraSilkRibbon, loadedMiB: 100, totalMiB: 0)
        XCTAssertFalse(invalidTotal.hasMeasuredByteProgress)
        XCTAssertNil(invalidTotal.clampedProgressFraction)

        let measured = SovereignWaitingContext.preset(for: .auroraSilkRibbon, loadedMiB: 390, totalMiB: 780)
        XCTAssertTrue(measured.hasMeasuredByteProgress)
        XCTAssertEqual(measured.clampedProgressFraction ?? -1, 0.5, accuracy: 1e-9)
        XCTAssertEqual(measured.honestProgressSummary, "390 / 780 MiB (50%)")

        let overByte = SovereignWaitingContext.preset(for: .auroraSilkRibbon, loadedMiB: 900, totalMiB: 780)
        XCTAssertEqual(overByte.clampedProgressFraction ?? -1, 1.0, accuracy: 1e-9)

        let unverified = SovereignWaitingContext(style: .moltenWaxPour, zeroEgressVerified: false)
        XCTAssertFalse(unverified.egressBadgeText.contains("0 B"))
        XCTAssertTrue(unverified.egressBadgeText.contains("Unverified"))
    }

    func testAllSixCanvasPalettesMeetWcagAaAndAaaContrast() {
        for style in SovereignLoadingCanvasStyle.allCases {
            let inkRatio = FreshStylesMaterialKit.wcagContrastRatio(
                foregroundHex: style.inkHex,
                backgroundHex: style.surfaceHex
            )
            XCTAssertGreaterThanOrEqual(
                inkRatio,
                7.0,
                "Primary text contrast for '\(style.wireId)' must meet WCAG AAA >= 7:1 (got \(inkRatio):1)"
            )
            let mutedRatio = FreshStylesMaterialKit.wcagContrastRatio(
                foregroundHex: style.mutedHex,
                backgroundHex: style.surfaceHex
            )
            XCTAssertGreaterThanOrEqual(
                mutedRatio,
                4.5,
                "Subtitle contrast for '\(style.wireId)' must meet WCAG AA >= 4.5:1 (got \(mutedRatio):1)"
            )
            let accentRatio = FreshStylesMaterialKit.wcagContrastRatio(
                foregroundHex: style.primaryAccentHex,
                backgroundHex: style.surfaceHex
            )
            XCTAssertGreaterThanOrEqual(
                accentRatio,
                3.0,
                "Primary accent contrast for '\(style.wireId)' must meet WCAG 1.4.11 >= 3:1 (got \(accentRatio):1)"
            )
        }
    }
}
