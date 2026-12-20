import Foundation
import SelfwareCoreBridge
import SelfwareSubstrateUI
import SwiftUI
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

    // MARK: - M2 Architectural Theme, Dual-Scale LOD, Almond Eyes & 6-State Tests

    func testArchitecturalLightAndDarkPaletteTokensAndZeroOrangeChrome() {
        XCTAssertEqual(SelfwarePalette.lightCanvasHex.hex, "#F8F9FA")
        XCTAssertEqual(SelfwarePalette.darkCanvasHex.hex, "#0A0C0F")
        XCTAssertEqual(SelfwarePalette.lightPanelHex.hex, "#FFFFFF")
        XCTAssertEqual(SelfwarePalette.darkPanelHex.hex, "#111418")
        XCTAssertEqual(SelfwarePalette.lightPanelAltHex.hex, "#F1F5F9")
        XCTAssertEqual(SelfwarePalette.darkPanelAltHex.hex, "#161B22")
        XCTAssertEqual(SelfwarePalette.lightHairlineHex.hex, "#E2E8F0")
        XCTAssertEqual(SelfwarePalette.darkHairlineHex.hex, "#232A34")
        XCTAssertEqual(SelfwarePalette.lightChromeAccentHex.hex, "#3B82F6")
        XCTAssertEqual(SelfwarePalette.darkChromeAccentHex.hex, "#60A5FA")
        XCTAssertEqual(SelfwarePalette.lightStatusVerifiedHex.hex, "#059669")
        XCTAssertEqual(SelfwarePalette.lightEmeraldAccentHex.hex, "#10B981")
        XCTAssertEqual(SelfwarePalette.darkStatusVerifiedHex.hex, "#34D399")
        XCTAssertEqual(SelfwarePalette.lightStatusBlockedHex.hex, "#E11D48")
        XCTAssertEqual(SelfwarePalette.darkStatusBlockedHex.hex, "#FB7185")

        // Ensure no mood accentHex carries orange/amber/gold chrome (#E07A24, #F59E0B, #FBBF24, #FDE047).
        let forbiddenOrangeHexes: Set<String> = ["#E07A24", "#F59E0B", "#FBBF24", "#FDE047"]
        for mood in PhiMood.allCases {
            XCTAssertFalse(
                forbiddenOrangeHexes.contains(mood.spec.accentHex.uppercased()),
                "\(mood) accentHex must not use orange/amber/gold UI chrome"
            )
        }
    }

    func testDualScaleHeroAndCompactOrbLodGeometry() {
        XCTAssertGreaterThanOrEqual(PhiMascotStyle.hero.defaultDimension, 96)
        XCTAssertGreaterThanOrEqual(PhiMascotStyle.compact.defaultDimension, 48)
        XCTAssertLessThanOrEqual(PhiMascotStyle.compact.defaultDimension, 52)

        let heroLayout = PhiMascotLayout.resolve(size: CGSize(width: 164, height: 164), style: .hero)
        XCTAssertEqual(heroLayout.tier, .hero)
        XCTAssertEqual(heroLayout.zoom, 1.0, accuracy: 1e-6)
        XCTAssertEqual(heroLayout.strokeScale, 1.0, accuracy: 1e-6)

        let compactLayout = PhiMascotLayout.resolve(size: CGSize(width: 46, height: 46), style: .compact)
        XCTAssertEqual(compactLayout.tier, .compact)
        XCTAssertGreaterThanOrEqual(compactLayout.zoom, 1.40)
        XCTAssertLessThan(compactLayout.focalPoint.y, 85.0)
        XCTAssertGreaterThan(compactLayout.strokeScale, 1.25)
        XCTAssertGreaterThan(compactLayout.eyeScale, 1.05)

        // Small frame with .hero style automatically promotes to compact LOD for legibility.
        let smallAutoCompact = PhiMascotLayout.resolve(size: CGSize(width: 52, height: 52), style: .hero)
        XCTAssertEqual(smallAutoCompact.tier, .compact)
    }

    func testCurvedAlmondEyeAnatomyAndSixStateDifferentiation() {
        // Curved almond aperture scales monotonically with eyeOpen and is closed only below threshold.
        let closedEye = PhiMascotEyeGeometry(center: PhiParametricGeometry.EYE_LEFT, isLeft: true, eyeOpen: 0.04)
        let alertIdleEye = PhiMascotEyeGeometry(center: PhiParametricGeometry.EYE_LEFT, isLeft: true, eyeOpen: 0.68)
        let wideEye = PhiMascotEyeGeometry(center: PhiParametricGeometry.EYE_LEFT, isLeft: true, eyeOpen: 1.0)

        XCTAssertTrue(closedEye.isClosedOrBlink)
        XCTAssertFalse(alertIdleEye.isClosedOrBlink)
        XCTAssertFalse(wideEye.isClosedOrBlink)
        XCTAssertLessThan(
            alertIdleEye.almondAperturePath().boundingRect.height,
            wideEye.almondAperturePath().boundingRect.height
        )
        XCTAssertGreaterThan(alertIdleEye.upperLashPath().boundingRect.width, alertIdleEye.apertureWidth)

        // Idle is alert & wry, NOT sleepy.
        XCTAssertGreaterThanOrEqual(PhiMood.idle.spec.eyeOpen, 0.60)

        // All 6 canonical MascotExpressionStates biject to distinct PhiMoods & facial feature vectors.
        struct FeatureVector: Hashable {
            let eyeOpen: Int
            let eyeArc: Int
            let browAngle: Int
            let browAsymmetry: Int
            let smile: Int
            let earTilt: Int
        }

        var vectors = Set<FeatureVector>()
        var mappedMoods = Set<PhiMood>()
        for state in MascotExpressionState.allCases {
            let mood = PhiMood.from(expressionState: state)
            XCTAssertEqual(mood.expressionState, state, "Round-trip mismatch for \(state)")
            mappedMoods.insert(mood)
            let s = mood.spec
            let vec = FeatureVector(
                eyeOpen: Int((s.eyeOpen * 100).rounded()),
                eyeArc: Int((s.eyeArc * 100).rounded()),
                browAngle: Int((s.browAngle * 10).rounded()),
                browAsymmetry: Int((s.browAsymmetry * 10).rounded()),
                smile: Int((s.smile * 100).rounded()),
                earTilt: Int((s.earTilt * 10).rounded())
            )
            vectors.insert(vec)
        }
        XCTAssertEqual(mappedMoods.count, 6)
        XCTAssertEqual(vectors.count, 6, "All 6 expression states must have distinct facial feature vectors")
    }

    @MainActor
    func testDerivePhiMoodSupportsActivePeripheralAndEurekaWithoutBreakingLegacyDefaults() {
        XCTAssertEqual(
            SubstrateAppCoordinator.derivePhiMood(
                isPrivacyTab: false,
                isMorphing: false,
                morphStreamPreview: "",
                voiceState: .idle,
                recentSuccessActive: false,
                hasError: false,
                isPeripheralActive: true
            ),
            .curious
        )
        XCTAssertEqual(
            SubstrateAppCoordinator.derivePhiMood(
                isPrivacyTab: false,
                isMorphing: false,
                morphStreamPreview: "",
                voiceState: .idle,
                recentSuccessActive: false,
                hasError: false,
                isEurekaActive: true
            ),
            .spark
        )
    }

    @MainActor
    func testPhiMascotRendersNonEmptyDistinctImagesAcrossScalesStatesAndThemes() {
        var signaturesByState: [MascotExpressionState: [UInt8]] = [:]

        for scheme in [ColorScheme.dark, ColorScheme.light] {
            for state in MascotExpressionState.allCases {
                let mood = PhiMood.from(expressionState: state)
                for style in [PhiMascotStyle.hero, PhiMascotStyle.compact] {
                    let dim = style.defaultDimension
                    let view = PhiMascotView(
                        mood: mood,
                        viseme: state == .listening ? .ai : .rest,
                        isListening: state == .listening,
                        isSpeaking: false,
                        audioLevel: state == .listening ? 0.65 : 0.0,
                        reduceMotion: true,
                        style: style,
                        size: dim
                    )
                    .frame(width: dim, height: dim)
                    .background(scheme == .dark ? Color(red: 0.04, green: 0.05, blue: 0.06) : Color(red: 0.97, green: 0.98, blue: 0.98))
                    .environment(\.colorScheme, scheme)

                    let renderer = ImageRenderer(content: view)
                    renderer.scale = 2.0
                    let cgImage = renderer.cgImage
                    XCTAssertNotNil(cgImage, "Expected rendered CGImage for \(state) \(style) \(scheme)")
                    if let cgImage {
                        XCTAssertGreaterThanOrEqual(cgImage.width, Int(dim))
                        XCTAssertGreaterThanOrEqual(cgImage.height, Int(dim))
                        if scheme == .dark, style == .hero, let bytes = cgImage.dataProvider?.data as Data? {
                            // Sample deterministic stride across pixel buffer to verify visual differentiation.
                            let strideStep = max(1, bytes.count / 256)
                            let sig = stride(from: 0, to: bytes.count, by: strideStep).map { bytes[$0] }
                            signaturesByState[state] = sig
                        }
                    }
                }
            }
        }
        XCTAssertEqual(Set(signaturesByState.values).count, MascotExpressionState.allCases.count)
    }

    func testCompactLodContainsAllHeadAndEarContoursAcrossEarsAndTiltRange() {
        let compactLayout = PhiMascotLayout.resolve(size: CGSize(width: 50, height: 50), style: .compact)
        XCTAssertEqual(compactLayout.tier, .compact)
        XCTAssertGreaterThanOrEqual(compactLayout.zoom, 1.40)
        XCTAssertLessThan(compactLayout.focalPoint.y, 85.0)

        let clipRadius = compactLayout.clipRadius
        let earValues: [Double] = (0...10).map { idx in
            PhiParametricGeometry.earsMin
                + (PhiParametricGeometry.earsMax - PhiParametricGeometry.earsMin) * (Double(idx) / 10.0)
        }
        let tilts: [Double] = [-7.0, -3.5, -2.5, 0.0, 2.5, 3.5, 7.0]
        let verticalOffsets: [Double] = [-3.65, -2.5, 0.0, 2.5, 3.65]

        var maxObservedDist: CGFloat = 0.0
        for ears in earValues {
            for step in 0...180 {
                let t = (Double(step) / 180.0) * (Double.pi * 2.0)
                let screenPt = PhiParametricGeometry.toScreen(PhiParametricGeometry.headPoint(t: t, ears: ears))
                for tilt in tilts {
                    for offsetY in verticalOffsets {
                        let projected = compactLayout.transformHeadPoint(
                            screenPt,
                            headAngleDegrees: tilt,
                            verticalOffset: offsetY
                        )
                        let dist = hypot(projected.x - 100.0, projected.y - 100.0)
                        maxObservedDist = max(maxObservedDist, dist)
                        XCTAssertLessThan(
                            dist,
                            clipRadius,
                            "Compact LOD contour (\(projected.x), \(projected.y)) exceeded clipRadius \(clipRadius) at dist=\(dist) (ears=\(ears), tilt=\(tilt), offsetY=\(offsetY))"
                        )
                    }
                }
            }
        }
        XCTAssertGreaterThan(maxObservedDist, 60.0)
    }

    @MainActor
    func testPhiMoodGuardExpressionStateMapsToIdleWhileNonPrivacyPeripheralPreserved() {
        XCTAssertEqual(PhiMood.guard.expressionState, .idle)

        let fm = FileManager.default
        let tempDir = fm.temporaryDirectory.appendingPathComponent(
            "selfware-guard-expr-\(UUID().uuidString)",
            isDirectory: true
        )
        let modelsDir = tempDir.appendingPathComponent("models", isDirectory: true)
        let vaultDir = tempDir.appendingPathComponent("vault", isDirectory: true)
        try? fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try? fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        addTeardownBlock { try? fm.removeItem(at: tempDir) }

        let coordinator = SubstrateAppCoordinator(modelsDirectory: modelsDir, vaultDirectory: vaultDir)
        XCTAssertEqual(coordinator.derivedMascotExpressionState(isPrivacyTab: true), .idle)

        // Active peripheral keeps .activePeripheral on non-privacy screens, while Privacy remains .idle when air-gapped.
        coordinator.activePeripheralName = "BLE Pulse Ox"
        XCTAssertEqual(coordinator.derivedMascotExpressionState(isPrivacyTab: false), .activePeripheral)
        XCTAssertEqual(coordinator.derivedMascotExpressionState(isPrivacyTab: true), .idle)

        // Error or unexpected egress on Privacy tab surfaces .skepticalError.
        coordinator.lastOperationError = "Unexpected egress detected"
        XCTAssertEqual(coordinator.derivedMascotExpressionState(isPrivacyTab: true), .skepticalError)

        coordinator.lastOperationError = nil
        coordinator.ledger = PrivacyLedger(
            privacyMode: .sovereignDeviceOnly,
            airGapLocked: false,
            cloudBytesSent: 64,
            lanBytesSent: 0,
            cloudBytesMeasured: true,
            lanBytesMeasured: true,
            securityStatus: .measured,
            kvPrecision: .rotatedQ4_0,
            kvCacheBytes: 0,
            kvCompressionRatio: 3.56,
            vaultEncrypted: true,
            activeModels: []
        )
        XCTAssertEqual(coordinator.derivedMascotExpressionState(isPrivacyTab: true), .skepticalError)
    }
}
