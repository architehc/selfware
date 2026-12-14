import XCTest
@testable import SelfwareSubstrateUI

final class FoxWaxSealAndDeviceMotionTests: XCTestCase {
    func testFoxWaxSealGeometryIsDeterministicClosedAndWithinUnitBounds() {
        let contour = FoxWaxSealGeometry.waxContourPoints()
        XCTAssertEqual(contour.count, FoxWaxSealGeometry.contourSampleCount)
        XCTAssertEqual(FoxWaxSealGeometry.scallopLobes, 12)
        XCTAssertEqual(contour, FoxWaxSealGeometry.waxContourPoints())

        for pt in contour {
            XCTAssertGreaterThan(pt.x, 0.0)
            XCTAssertLessThan(pt.x, 1.0)
            XCTAssertGreaterThan(pt.y, 0.0)
            XCTAssertLessThan(pt.y, 1.0)
        }

        XCTAssertEqual(FoxWaxSealGeometry.foxHeadOutline.count, 10)
        for pt in FoxWaxSealGeometry.foxHeadOutline {
            XCTAssertGreaterThanOrEqual(pt.x, 0.20)
            XCTAssertLessThanOrEqual(pt.x, 0.80)
            XCTAssertGreaterThanOrEqual(pt.y, 0.20)
            XCTAssertLessThanOrEqual(pt.y, 0.80)
        }
    }

    func testAllFoxWaxSealPalettesClearWcagTextReliefContrast() {
        XCTAssertEqual(FoxWaxSealPalette.allCases.count, 4)
        for pal in FoxWaxSealPalette.allCases {
            let ratio = FreshStylesMaterialKit.wcagContrastRatio(
                foregroundHex: pal.foxReliefHex,
                backgroundHex: pal.waxInnerHex
            )
            XCTAssertGreaterThanOrEqual(
                ratio,
                4.5,
                "Fox wax seal palette '\(pal.wireId)' failed WCAG AA relief contrast (got \(ratio):1)"
            )
        }
        let aaaRatio = FreshStylesMaterialKit.wcagContrastRatio(
            foregroundHex: FoxWaxSealPalette.obsidianAaa.foxReliefHex,
            backgroundHex: FoxWaxSealPalette.obsidianAaa.waxInnerHex
        )
        XCTAssertGreaterThanOrEqual(aaaRatio, 7.0)
    }

    func testAllIosHardwareTiersMapToDistinctHonestMotionSignatures() {
        XCTAssertEqual(
            IosDeviceMotionSignature.forHardwareTier(.iphonePro),
            .neuralOrbitPro
        )
        XCTAssertEqual(
            IosDeviceMotionSignature.forHardwareTier(.iphoneSeBudget),
            .compactOledHeartbeat
        )
        XCTAssertTrue(IosDeviceMotionSignature.compactOledHeartbeat.prefersLowPowerBudget)
        XCTAssertEqual(IosDeviceMotionSignature.compactOledHeartbeat.frameRateCapHz, 30)
        XCTAssertEqual(
            IosDeviceMotionSignature.forHardwareTier(.ipadProPencil),
            .bentoPencilGlide
        )
        XCTAssertEqual(IosDeviceMotionSignature.bentoPencilGlide.frameRateCapHz, 120)
        XCTAssertEqual(
            IosDeviceMotionSignature.forHardwareTier(.ipad9thGen),
            .balancedSlatePulse
        )
        XCTAssertEqual(
            IosDeviceMotionSignature.forHardwareTier(.simulator),
            .sandboxTelemetryRing
        )
        XCTAssertEqual(FoxWaxSealState.allCases.count, 4)
    }
}
