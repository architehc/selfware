import Foundation
import SelfwareCoreBridge
import SelfwareSubstrateUI
import XCTest

final class PhiMascotTests: XCTestCase {
    func testHeadGaussianEarSymmetryWithin1e9() {
        let earValues: [Double] = [
            PhiParametricGeometry.earsMin,
            PhiParametricGeometry.earsRest,
            PhiParametricGeometry.earsMax,
        ]
        let sampleCount = 72

        for ears in earValues {
            for i in 0...sampleCount {
                let t = (Double(i) / Double(sampleCount)) * (Double.pi * 2.0)
                let p = PhiParametricGeometry.headPoint(t: t, ears: ears)
                let mirrored = PhiParametricGeometry.headPoint(t: Double.pi - t, ears: ears)

                XCTAssertEqual(
                    p.x,
                    -mirrored.x,
                    accuracy: 1e-9,
                    "Expected headPoint(\(t), ears: \(ears)).x == -headPoint(pi - t).x"
                )
                XCTAssertEqual(
                    p.y,
                    mirrored.y,
                    accuracy: 1e-9,
                    "Expected headPoint(\(t), ears: \(ears)).y == headPoint(pi - t).y"
                )
            }
        }
    }

    func testGoldenSpiralTailQuarterTurnDecayRatioEqualsPhi() {
        let expectedPhi = (1.0 + sqrt(5.0)) / 2.0
        XCTAssertEqual(PhiParametricGeometry.PHI, expectedPhi, accuracy: 1e-12)

        let curls: [Double] = [
            PhiParametricGeometry.curlMin,
            PhiParametricGeometry.curlRest,
            PhiParametricGeometry.curlMax,
        ]
        let uValues: [Double] = [0.0, 0.1, 0.25, 0.4, 0.6]

        for curl in curls {
            let omega = 5.2 * curl
            let quarterTurnU = Double.pi / (2.0 * omega)
            for u in uValues {
                let first = PhiParametricGeometry.tailSample(u: u, curl: curl)
                let quarterLater = PhiParametricGeometry.tailSample(u: u + quarterTurnU, curl: curl)

                XCTAssertGreaterThan(first.radius, 0.0)
                XCTAssertGreaterThan(quarterLater.radius, 0.0)

                let ratio = first.radius / quarterLater.radius
                XCTAssertEqual(
                    ratio,
                    PhiParametricGeometry.PHI,
                    accuracy: 1e-6,
                    "Golden spiral tail radius must decay by PHI per quarter turn (u=\(u), curl=\(curl))"
                )

                // Unit normal verification
                XCTAssertEqual(hypot(first.nx, first.ny), 1.0, accuracy: 1e-9)
                XCTAssertGreaterThan(first.width, 0.0)
            }
        }

        // Verify canonical tail pivot anchor from phi_fox.js
        XCTAssertEqual(PhiParametricGeometry.TAIL_PIVOT_MASCOT.x, 0.22, accuracy: 1e-12)
        XCTAssertEqual(PhiParametricGeometry.TAIL_PIVOT_MASCOT.y, 0.58, accuracy: 1e-12)
    }

    func testBodySuperellipseSymmetryAndCanonicalPalette() {
        let p0 = PhiParametricGeometry.bodyPoint(t: 0.0, softness: PhiParametricGeometry.softnessRest)
        let pPi = PhiParametricGeometry.bodyPoint(t: Double.pi, softness: PhiParametricGeometry.softnessRest)
        XCTAssertEqual(p0.x, 0.455, accuracy: 1e-9)
        XCTAssertEqual(pPi.x, -0.455, accuracy: 1e-9)
        XCTAssertEqual(p0.y, 0.55, accuracy: 1e-9)
        XCTAssertEqual(pPi.y, 0.55, accuracy: 1e-9)

        XCTAssertEqual(PhiPalette.furHex, "#D4A373")
        XCTAssertEqual(PhiPalette.tailHex, "#B87333")
        XCTAssertEqual(PhiPalette.creamHex, "#FFF2DF")
        XCTAssertEqual(PhiPalette.inkHex, "#241B16")
        XCTAssertEqual(PhiPalette.sageHex, "#8F9779")
        XCTAssertEqual(PhiPalette.shadeHex, "#B98A5E")
        XCTAssertEqual(PhiPalette.sparkHex, "#E8C468")
    }

    func testAll12CanonicalMoodsHaveValidAccentsAndBoundedParameters() {
        XCTAssertEqual(PhiMood.allCases.count, 12)
        let expectedRaw: Set<String> = [
            "greeting", "thinking", "working", "success", "error", "idle",
            "curious", "evolve", "flow", "guard", "spark", "sleep",
        ]
        XCTAssertEqual(Set(PhiMood.allCases.map(\.rawValue)), expectedRaw)

        for mood in PhiMood.allCases {
            let spec = mood.spec
            XCTAssertFalse(spec.label.isEmpty, "\(mood) label must not be empty")
            XCTAssertFalse(spec.statusText.isEmpty, "\(mood) statusText must not be empty")

            // Valid #RRGGBB accent hex (must parse without falling back to amber unless actually amber)
            let parsed = HexColor.parse(spec.accentHex)
            XCTAssertEqual(parsed.hex, spec.accentHex.uppercased(), "\(mood) accentHex must be valid #RRGGBB")

            // Bounded facial and posture parameters matching phi_expression.js
            XCTAssertGreaterThanOrEqual(spec.browAngle, -20.0)
            XCTAssertLessThanOrEqual(spec.browAngle, 20.0)
            XCTAssertGreaterThanOrEqual(spec.browLift, -6.0)
            XCTAssertLessThanOrEqual(spec.browLift, 8.0)
            XCTAssertGreaterThanOrEqual(spec.browAsymmetry, -10.0)
            XCTAssertLessThanOrEqual(spec.browAsymmetry, 10.0)
            XCTAssertGreaterThanOrEqual(spec.eyeOpen, 0.0)
            XCTAssertLessThanOrEqual(spec.eyeOpen, 1.0)
            XCTAssertGreaterThanOrEqual(spec.eyeArc, 0.0)
            XCTAssertLessThanOrEqual(spec.eyeArc, 1.0)
            XCTAssertGreaterThanOrEqual(spec.pupilScale, 0.4)
            XCTAssertLessThanOrEqual(spec.pupilScale, 1.8)
            XCTAssertGreaterThanOrEqual(spec.earTilt, -25.0)
            XCTAssertLessThanOrEqual(spec.earTilt, 25.0)
            XCTAssertGreaterThanOrEqual(spec.smile, -1.0)
            XCTAssertLessThanOrEqual(spec.smile, 1.0)
            XCTAssertGreaterThanOrEqual(spec.tailEnergy, 0.0)
            XCTAssertLessThanOrEqual(spec.tailEnergy, 2.0)
        }

        // Verify key canonical accessories
        XCTAssertEqual(PhiMood.thinking.spec.accessory, .thoughts)
        XCTAssertEqual(PhiMood.success.spec.accessory, .sprout)
        XCTAssertEqual(PhiMood.curious.spec.accessory, .reticle)
        XCTAssertEqual(PhiMood.evolve.spec.accessory, .glyph)
        XCTAssertEqual(PhiMood.flow.spec.accessory, .speedlines)
        XCTAssertEqual(PhiMood.guard.spec.accessory, .shield)
        XCTAssertEqual(PhiMood.spark.spec.accessory, .sparkles)
        XCTAssertEqual(PhiMood.sleep.spec.accessory, .zs)
    }

    func testAll10PrestonBlairVisemesAndWordMapper() {
        XCTAssertEqual(PhiViseme.allCases.count, 10)
        let expectedVisemes: Set<PhiViseme> = [
            .rest, .mbp, .fv, .lTh, .wq, .ai, .e, .o, .u, .etc,
        ]
        XCTAssertEqual(Set(PhiViseme.allCases), expectedVisemes)

        for viseme in PhiViseme.allCases {
            let pose = viseme.mouthPose
            XCTAssertGreaterThan(pose.halfWidth, 0.0)
            XCTAssertGreaterThanOrEqual(pose.bottom, pose.top)
            XCTAssertGreaterThanOrEqual(pose.roundness, 0.0)
            XCTAssertLessThanOrEqual(pose.roundness, 1.0)
        }

        // Canonical lexicon mappings from phi_viseme.js
        XCTAssertEqual(PhiVisemeMapper.visemes(forWord: "phi"), [.fv, .ai])
        XCTAssertEqual(PhiVisemeMapper.visemes(forWord: "Phi!"), [.fv, .ai])
        XCTAssertEqual(
            PhiVisemeMapper.visemes(forWord: "selfware"),
            [.etc, .e, .lTh, .fv, .wq, .e, .etc]
        )
        XCTAssertEqual(PhiVisemeMapper.visemes(forWord: "fox"), [.fv, .ai, .etc, .etc])

        // Silence & punctuation map cleanly to .rest
        XCTAssertEqual(PhiVisemeMapper.visemes(forWord: ""), [.rest])
        XCTAssertEqual(PhiVisemeMapper.visemes(forWord: "   "), [.rest])
        XCTAssertEqual(PhiVisemeMapper.visemes(forWord: "..."), [.rest])
        XCTAssertEqual(PhiVisemeMapper.dominantViseme(forWord: ""), .rest)
        XCTAssertEqual(PhiVisemeMapper.dominantViseme(forWord: "   "), .rest)

        // Heuristic English digraph & grapheme coverage (bilabials, labiodentals, rounded vowels, lingual-dentals)
        XCTAssertEqual(PhiVisemeMapper.visemes(forWord: "map"), [.mbp, .ai, .mbp])
        XCTAssertEqual(PhiVisemeMapper.visemes(forWord: "photo"), [.fv, .o, .etc, .o])
        XCTAssertEqual(PhiVisemeMapper.visemes(forWord: "boot"), [.mbp, .u, .etc])
        XCTAssertEqual(PhiVisemeMapper.visemes(forWord: "think").first, .lTh)
        XCTAssertEqual(PhiVisemeMapper.visemes(forWord: "wave"), [.wq, .ai, .fv, .e])

        // Sentence timeline includes rest gaps and positive durations
        let timeline = PhiVisemeMapper.sentenceToVisemes("Hello Phi selfware")
        XCTAssertGreaterThanOrEqual(timeline.count, 10)
        XCTAssertTrue(timeline.allSatisfy { $0.durationMs > 0 })
        XCTAssertEqual(timeline.last?.viseme, .rest)
    }

    @MainActor
    func testLiveMoodDerivationCoversAllAppStates() {
        XCTAssertEqual(
            SubstrateAppCoordinator.derivePhiMood(
                isPrivacyTab: true,
                isMorphing: false,
                morphStreamPreview: "",
                voiceState: .idle,
                recentSuccessActive: false,
                hasError: false
            ),
            .guard
        )
        XCTAssertEqual(
            SubstrateAppCoordinator.derivePhiMood(
                isPrivacyTab: false,
                isMorphing: false,
                morphStreamPreview: "",
                voiceState: .listening(mode: .pushToTalk, partialTranscript: ""),
                recentSuccessActive: false,
                hasError: false
            ),
            .greeting
        )
        XCTAssertEqual(
            SubstrateAppCoordinator.derivePhiMood(
                isPrivacyTab: false,
                isMorphing: false,
                morphStreamPreview: "",
                voiceState: .listening(mode: .pushToTalk, partialTranscript: "Become a migraine tracker"),
                recentSuccessActive: false,
                hasError: false
            ),
            .curious
        )
        XCTAssertEqual(
            SubstrateAppCoordinator.derivePhiMood(
                isPrivacyTab: false,
                isMorphing: true,
                morphStreamPreview: "",
                voiceState: .idle,
                recentSuccessActive: false,
                hasError: false
            ),
            .evolve
        )
        XCTAssertEqual(
            SubstrateAppCoordinator.derivePhiMood(
                isPrivacyTab: false,
                isMorphing: true,
                morphStreamPreview: "{\"type\":\"VStack\"",
                voiceState: .idle,
                recentSuccessActive: false,
                hasError: false
            ),
            .flow
        )
        XCTAssertEqual(
            SubstrateAppCoordinator.derivePhiMood(
                isPrivacyTab: false,
                isMorphing: false,
                morphStreamPreview: "",
                voiceState: .routingIntent(transcript: "add timer"),
                recentSuccessActive: false,
                hasError: false
            ),
            .thinking
        )
        XCTAssertEqual(
            SubstrateAppCoordinator.derivePhiMood(
                isPrivacyTab: false,
                isMorphing: false,
                morphStreamPreview: "",
                voiceState: .error(message: "Permission denied"),
                recentSuccessActive: false,
                hasError: false
            ),
            .error
        )
        XCTAssertEqual(
            SubstrateAppCoordinator.derivePhiMood(
                isPrivacyTab: false,
                isMorphing: false,
                morphStreamPreview: "",
                voiceState: .idle,
                recentSuccessActive: true,
                hasError: false
            ),
            .success
        )
        XCTAssertEqual(
            SubstrateAppCoordinator.derivePhiMood(
                isPrivacyTab: false,
                isMorphing: false,
                morphStreamPreview: "",
                voiceState: .idle,
                recentSuccessActive: false,
                hasError: false
            ),
            .idle
        )
    }
}
