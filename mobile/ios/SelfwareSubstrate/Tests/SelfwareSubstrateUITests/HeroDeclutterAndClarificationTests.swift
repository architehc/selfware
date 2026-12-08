import Foundation
import SelfwareCoreBridge
import SelfwareSubstrateUI
import XCTest

final class HeroDeclutterAndClarificationTests: XCTestCase {

    func testHeroStallGuideTransitionsAndClearsOnInteraction() {
        XCTAssertEqual(
            HeroStallGuideLogic.resolveStage(idleSeconds: 0.0, hasInteracted: false, isListening: false, isMorphing: false),
            .active
        )
        XCTAssertEqual(
            HeroStallGuideLogic.resolveStage(idleSeconds: 4.4, hasInteracted: false, isListening: false, isMorphing: false),
            .active
        )
        XCTAssertEqual(
            HeroStallGuideLogic.resolveStage(idleSeconds: 4.5, hasInteracted: false, isListening: false, isMorphing: false),
            .guidePrimaryCta
        )
        XCTAssertEqual(
            HeroStallGuideLogic.resolveStage(idleSeconds: 8.9, hasInteracted: false, isListening: false, isMorphing: false),
            .guidePrimaryCta
        )
        XCTAssertEqual(
            HeroStallGuideLogic.resolveStage(idleSeconds: 9.0, hasInteracted: false, isListening: false, isMorphing: false),
            .guideFloatingOrb
        )
        XCTAssertEqual(
            HeroStallGuideLogic.resolveStage(idleSeconds: 20.0, hasInteracted: true, isListening: false, isMorphing: false),
            .active
        )
        XCTAssertEqual(
            HeroStallGuideLogic.resolveStage(idleSeconds: 20.0, hasInteracted: false, isListening: true, isMorphing: false),
            .active
        )
        XCTAssertEqual(
            HeroStallGuideLogic.resolveStage(idleSeconds: 20.0, hasInteracted: false, isListening: false, isMorphing: true),
            .active
        )
    }

    func testAmbientCurveClampsWcagContrastBounds() throws {
        let high = AmbientCurveBackdropModel(normalizedPoints: [0.1, 0.9], polarity: .rising, intensity: 0.99)
        XCTAssertEqual(high.clampedIntensity, 0.22, accuracy: 1e-6)

        let low = AmbientCurveBackdropModel(normalizedPoints: [0.5, 0.5], polarity: .flat, intensity: 0.001)
        XCTAssertEqual(low.clampedIntensity, 0.04, accuracy: 1e-6)
    }

    func testNativeClarificationAndAmbientCurveFfiRoundTrip() throws {
        let prompt = try SelfwareCoreClient.detectClarification(
            instruction: "Become an encrypted expense log",
            appId: "private_expense_log",
            localeCurrency: "de_DE"
        )
        XCTAssertNotNil(prompt)
        XCTAssertEqual(prompt?.domain, "currency")
        XCTAssertLessThanOrEqual(prompt?.options.count ?? 0, 4)
        XCTAssertEqual(prompt?.options.first?.label, "EUR")

        let noPrompt = try SelfwareCoreClient.detectClarification(
            instruction: "Become an encrypted expense log in EUR",
            appId: "private_expense_log",
            localeCurrency: "en_US"
        )
        XCTAssertNil(noPrompt)

        let curve = try SelfwareCoreClient.computeAmbientCurve(
            values: [10.0, 14.0, 19.0, 28.0],
            subject: "Focus",
            windowLabel: "7d"
        )
        XCTAssertNotNil(curve)
        XCTAssertEqual(curve?.polarity, .rising)
        XCTAssertEqual(curve?.normalizedPoints.count, 4)
        XCTAssertGreaterThanOrEqual(curve?.clampedIntensity ?? 0, 0.04)
        XCTAssertLessThanOrEqual(curve?.clampedIntensity ?? 1, 0.22)
    }
}
