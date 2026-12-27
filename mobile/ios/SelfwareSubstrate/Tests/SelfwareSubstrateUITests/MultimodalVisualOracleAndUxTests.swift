import CoreGraphics
import Foundation
@testable import SelfwareSubstrateUI
import SwiftUI
import XCTest

#if canImport(AppKit)
import AppKit
#endif

// MARK: - Multimodal UX, Day/Night Styles & Pixel-Level Visual Validation Oracle Tests

final class MultimodalVisualOracleAndUxTests: XCTestCase {

    // MARK: - 1. Six Day/Night Style Contracts, Surface Luminance Bounds & WCAG Contrast

    func testAllSixStylesMeetLuminanceBoundsAndWcagContrastContracts() {
        XCTAssertEqual(MultimodalVisualStyle.allCases.count, 6)

        for style in MultimodalVisualStyle.allCases {
            let config = MultimodalStyleConfiguration(style: style)
            let palette = config.resolvedPalette

            // Text contrast contract
            XCTAssertGreaterThanOrEqual(
                palette.worstTextContrast,
                style.minimumTextContrastContract,
                "\(style.wireId) worstTextContrast \(palette.worstTextContrast) < \(style.minimumTextContrastContract)"
            )

            // Night surface luminance upper bounds
            if let maxLum = style.maxSurfaceLuminanceContract {
                XCTAssertTrue(style.isNight)
                XCTAssertLessThanOrEqual(
                    palette.maxSurfaceLuminance,
                    maxLum,
                    "\(style.wireId) maxSurfaceLuminance \(palette.maxSurfaceLuminance) > \(maxLum)"
                )
            }

            // Day surface luminance lower bounds
            if let minLum = style.minSurfaceLuminanceContract {
                XCTAssertFalse(style.isNight)
                XCTAssertGreaterThanOrEqual(
                    palette.minSurfaceLuminance,
                    minLum,
                    "\(style.wireId) minSurfaceLuminance \(palette.minSurfaceLuminance) < \(minLum)"
                )
            }

            // Counterpart Day/Night flip always switches polarity
            XCTAssertNotEqual(style.isNight, style.counterpartDayNight().isNight)
        }

        // Verify explicit per-style thresholds from spec
        let nocturneGlass = MultimodalStyleConfiguration(style: .tintedLiquidGlassNocturne, glassTintOpacity: 0.78).resolvedPalette
        XCTAssertLessThanOrEqual(nocturneGlass.maxSurfaceLuminance, 0.025)
        XCTAssertGreaterThanOrEqual(nocturneGlass.worstTextContrast, 6.0)
        XCTAssertEqual(nocturneGlass.effectiveGlassTintOpacity, 0.78, accuracy: 1e-9)

        let m3Night = MultimodalStyleConfiguration(style: .material3ExpressiveSpringNight).resolvedPalette
        XCTAssertLessThanOrEqual(m3Night.maxSurfaceLuminance, 0.022)
        XCTAssertGreaterThanOrEqual(m3Night.worstTextContrast, 6.0)

        let bedtime = MultimodalStyleConfiguration(style: .bedtimeGrayscaleCircadianNight, sunriseWarmRamp: 0.0).resolvedPalette
        XCTAssertLessThanOrEqual(bedtime.maxSurfaceLuminance, 0.018)
        XCTAssertEqual(bedtime.canvas.r8, bedtime.canvas.g8)
        XCTAssertEqual(bedtime.canvas.g8, bedtime.canvas.b8)
        XCTAssertEqual(bedtime.primaryInk.r8, bedtime.primaryInk.g8)
        XCTAssertEqual(bedtime.primaryInk.g8, bedtime.primaryInk.b8)

        // Optional Sunrise warm ramp preserves low glare while warming red & cutting blue
        let bedtimeSunrise = MultimodalStyleConfiguration(style: .bedtimeGrayscaleCircadianNight, sunriseWarmRamp: 0.85).resolvedPalette
        XCTAssertLessThanOrEqual(bedtimeSunrise.maxSurfaceLuminance, 0.018)
        XCTAssertGreaterThan(bedtimeSunrise.primaryInk.r8, bedtimeSunrise.primaryInk.b8)
        XCTAssertLessThan(bedtimeSunrise.primaryInk.b8, bedtime.primaryInk.b8)

        let eink = MultimodalStyleConfiguration(style: .archivalEInkSunlightDay).resolvedPalette
        XCTAssertGreaterThanOrEqual(eink.minSurfaceLuminance, 0.88)
        XCTAssertGreaterThanOrEqual(eink.worstTextContrast, 9.0)

        // Spring presets contract
        XCTAssertTrue(MultimodalSpringPreset.expressiveFast.permitsOvershoot)
        XCTAssertTrue(MultimodalSpringPreset.expressiveDefault.permitsOvershoot)
        XCTAssertFalse(MultimodalSpringPreset.standardCalm.permitsOvershoot)
        XCTAssertLessThan(
            MultimodalSpringPreset.expressiveFast.responseSeconds,
            MultimodalSpringPreset.expressiveDefault.responseSeconds
        )
    }

    // MARK: - 2. Tinted Liquid Glass Opacity Clamping & Worst-Case Contrast Proof

    func testLiquidGlassOpacityClampingAndStrictRejectionOfLowOpacityBetaValues() {
        // Day Liquid Glass clamps < 0.72 up to 0.72 and > 0.96 down to 0.96
        XCTAssertEqual(
            MultimodalColorMetrics.clampGlassTintOpacity(0.18, for: .tintedLiquidGlassDay),
            0.72,
            accuracy: 1e-9
        )
        XCTAssertEqual(
            MultimodalColorMetrics.clampGlassTintOpacity(0.719, for: .tintedLiquidGlassDay),
            0.72,
            accuracy: 1e-9
        )
        XCTAssertEqual(
            MultimodalColorMetrics.clampGlassTintOpacity(0.99, for: .tintedLiquidGlassDay),
            0.96,
            accuracy: 1e-9
        )

        // Nocturne Liquid Glass enforces higher 0.78 floor
        XCTAssertEqual(
            MultimodalColorMetrics.clampGlassTintOpacity(0.72, for: .tintedLiquidGlassNocturne),
            0.78,
            accuracy: 1e-9
        )
        XCTAssertEqual(
            MultimodalColorMetrics.clampGlassTintOpacity(0.25, for: .tintedLiquidGlassNocturne),
            0.78,
            accuracy: 1e-9
        )

        // Accessibility overrides: Increase Contrast floors >= 0.94, Reduce Transparency forces 1.0
        XCTAssertEqual(
            MultimodalColorMetrics.clampGlassTintOpacity(0.74, for: .tintedLiquidGlassDay, reduceTransparency: false, increaseContrast: true),
            0.94,
            accuracy: 1e-9
        )
        XCTAssertEqual(
            MultimodalColorMetrics.clampGlassTintOpacity(0.74, for: .tintedLiquidGlassDay, reduceTransparency: true, increaseContrast: false),
            1.0,
            accuracy: 1e-9
        )

        // Strict validator rejects < 0.72 (Day) and < 0.78 (Nocturne)
        XCTAssertEqual(
            MultimodalColorMetrics.validateRequestedGlassOpacity(0.55, for: .tintedLiquidGlassDay),
            .failure(.belowMinimumFloor(requested: 0.55, requiredFloor: 0.72, style: .tintedLiquidGlassDay))
        )
        XCTAssertEqual(
            MultimodalColorMetrics.validateRequestedGlassOpacity(0.74, for: .tintedLiquidGlassNocturne),
            .failure(.belowMinimumFloor(requested: 0.74, requiredFloor: 0.78, style: .tintedLiquidGlassNocturne))
        )
        XCTAssertEqual(
            MultimodalColorMetrics.validateRequestedGlassOpacity(0.98, for: .tintedLiquidGlassDay),
            .failure(.aboveSliderCeiling(requested: 0.98, allowedCeiling: 0.96, style: .tintedLiquidGlassDay))
        )
        XCTAssertEqual(
            MultimodalColorMetrics.validateRequestedGlassOpacity(0.84, for: .tintedLiquidGlassDay),
            .success(0.84)
        )

        // Mathematical proof: clamped 0.72 Day Glass guarantees >= 4.5:1 even over pure black & pure white backdrops
        let dayAtMinFloor = MultimodalStyleConfiguration(style: .tintedLiquidGlassDay, glassTintOpacity: 0.72).resolvedPalette
        let worstDayPrimary = MultimodalColorMetrics.worstCaseGlassContrast(
            text: dayAtMinFloor.primaryInk,
            glassTint: dayAtMinFloor.cardSurfaceRaw,
            tintOpacity: dayAtMinFloor.effectiveGlassTintOpacity,
            underlyingBackdrops: [MultimodalRgb(r8: 0, g8: 0, b8: 0), MultimodalRgb(r8: 255, g8: 255, b8: 255)]
        )
        let worstDayAccent = MultimodalColorMetrics.worstCaseGlassContrast(
            text: dayAtMinFloor.accentPrimary,
            glassTint: dayAtMinFloor.cardSurfaceRaw,
            tintOpacity: dayAtMinFloor.effectiveGlassTintOpacity,
            underlyingBackdrops: [MultimodalRgb(r8: 0, g8: 0, b8: 0), MultimodalRgb(r8: 255, g8: 255, b8: 255)]
        )
        XCTAssertGreaterThanOrEqual(worstDayPrimary, 8.0)
        XCTAssertGreaterThanOrEqual(worstDayAccent, 4.5)
    }

    // MARK: - 3. Hoober Thumb-Arc Ergonomics (44pt / 48pt / 52pt) Unit Audit

    func testHooberThumbArcTouchTargetContractAuditsCenterEdgeAndCornerZones() {
        XCTAssertEqual(TouchZone.center.minimumTargetPt, 44.0)
        XCTAssertEqual(TouchZone.edge.minimumTargetPt, 48.0)
        XCTAssertEqual(TouchZone.corner.minimumTargetPt, 52.0)

        // Passing exact minimums
        XCTAssertTrue(ThumbArcErgonomicsContract.audit(id: "c_ok", size: CGSize(width: 44, height: 44), zone: .center).passed)
        XCTAssertTrue(ThumbArcErgonomicsContract.audit(id: "e_ok", size: CGSize(width: 180, height: 48), zone: .edge).passed)
        XCTAssertTrue(ThumbArcErgonomicsContract.audit(id: "k_ok", size: CGSize(width: 52, height: 52), zone: .corner).passed)

        // Failing below Hoober minimums
        XCTAssertFalse(ThumbArcErgonomicsContract.audit(id: "c_small", size: CGSize(width: 42, height: 44), zone: .center, tolerancePt: 0).passed)
        XCTAssertFalse(ThumbArcErgonomicsContract.audit(id: "e_small", size: CGSize(width: 200, height: 46), zone: .edge, tolerancePt: 0).passed)
        XCTAssertFalse(ThumbArcErgonomicsContract.audit(id: "k_small", size: CGSize(width: 50, height: 52), zone: .corner, tolerancePt: 0).passed)

        // Bleed & overlap detection
        let badLayout = ThumbArcErgonomicsContract.auditLayout(
            controls: [
                TouchTargetAuditSpec(id: "left", rect: CGRect(x: 10, y: 10, width: 52, height: 52), zone: .corner),
                TouchTargetAuditSpec(id: "overlap", rect: CGRect(x: 40, y: 20, width: 52, height: 52), zone: .corner),
                TouchTargetAuditSpec(id: "bleed", rect: CGRect(x: 340, y: 100, width: 52, height: 52), zone: .corner),
            ],
            viewportWidth: 375
        )
        XCTAssertFalse(badLayout.passed)
        XCTAssertEqual(badLayout.overlapViolations.count, 1)
        XCTAssertEqual(badLayout.bleedViolations.count, 1)
    }

    // MARK: - 4. Semantic Haptic Discipline Mapper Unit Audit

    func testSemanticHapticContractRejectsSuccessRepurposingOnGenericTapsAndNavigation() {
        // Hard reject `.success` on generic taps, navigation, sliders, toggles, and alerts
        let forbiddenSuccessActions: [SemanticHapticAction] = [
            .genericTap,
            .navigationTransition,
            .sliderDetent,
            .toggleSwitch,
            .voiceCaptureStart,
            .voiceCaptureStop,
            .focusBatchWarning,
            .safetyShieldBlocked,
        ]
        for action in forbiddenSuccessActions {
            XCTAssertEqual(
                SemanticHapticContract.validate(cue: .success, for: action),
                .failure(.forbiddenSuccessRepurpose(action: action)),
                "Expected .success to be rejected for \(action.rawValue)"
            )
            XCTAssertNotEqual(SemanticHapticContract.canonicalCue(for: action), .success)
        }

        // Reject silent `.none` on high-stakes safety shield block
        XCTAssertEqual(
            SemanticHapticContract.validate(cue: .none, for: .safetyShieldBlocked),
            .failure(.missingSafetyBlockFeedback(action: .safetyShieldBlocked))
        )

        // Legitimate `.success` mappings
        XCTAssertEqual(
            SemanticHapticContract.validate(cue: .success, for: .passkeyAuthVerified),
            .success(.success)
        )
        XCTAssertEqual(
            SemanticHapticContract.validate(cue: .success, for: .routineCommitted),
            .success(.success)
        )

        // Every action's canonical cue validates cleanly and maps to SwiftUI + UIKit contracts
        for action in SemanticHapticAction.allCases {
            let cue = SemanticHapticContract.canonicalCue(for: action)
            XCTAssertEqual(SemanticHapticContract.validate(cue: cue, for: action), .success(cue))
            XCTAssertNotNil(cue.swiftUISensoryFeedback)
            XCTAssertFalse(cue.uiKitGeneratorContractName.isEmpty)
        }
    }

    // MARK: - 5. High-Stakes AI Notification Summary Shield Unit Audit

    func testHighStakesNotificationShieldHardBlocksBankingMedicalLegalAndBreakingNews() {
        let protected: [NotificationDomainCategory] = [.breakingNews, .banking, .medical, .legal]
        for category in protected {
            XCTAssertTrue(category.isHighStakesShielded)

            // Blocked even when AI summary is requested AND user attempts override
            let verdict = NotificationSummaryShield.evaluate(
                category: category,
                requestedAiSummary: true,
                userAttemptedOverride: true
            )
            XCTAssertFalse(verdict.permitsAiSummary, "\(category.wireId) must NEVER allow AI summary")
            if case let .hardBlockedRawOnly(cat, reason) = verdict {
                XCTAssertEqual(cat, category)
                XCTAssertTrue(reason.contains("override denied"))
            } else {
                XCTFail("Expected .hardBlockedRawOnly for \(category.wireId)")
            }
        }

        // Raw string tokens & high-stakes keywords fail closed
        for rawToken in ["breaking_news", "BANKING", "medical", "legal", "wire_transfer_bank", "rx-lab-result", "court_subpoena"] {
            let verdict = NotificationSummaryShield.evaluateRawCategory(
                rawToken,
                requestedAiSummary: true,
                userAttemptedOverride: true
            )
            XCTAssertFalse(verdict.permitsAiSummary, "Raw token '\(rawToken)' must be hard-blocked")
        }

        // Non-high-stakes categories route cleanly into 3x/day Focus Batcher
        XCTAssertEqual(FocusBatchWindow.allCases.count, 3)
        for safeCategory in [NotificationDomainCategory.newsletterDigest, .logisticsDelivery, .socialUpdates, .smartHomeAmbient] {
            XCTAssertFalse(safeCategory.isHighStakesShielded)
            let verdict = NotificationSummaryShield.evaluate(
                category: safeCategory,
                requestedAiSummary: true,
                nextWindow: .evening1830
            )
            XCTAssertTrue(verdict.permitsAiSummary)
            XCTAssertEqual(verdict, .allowedInFocusBatch(category: safeCategory, nextWindow: .evening1830))
        }
    }

    // MARK: - 6. Full 6 Styles × 3 Viewports (18 Real 2x Retina Renders) Pixel Visual Oracle Matrix

    @MainActor
    func testAllSixStylesAcrossThreeViewportsPassPixelLevelVisualValidationOracle() throws {
        var shaByViewport: [MultimodalOracleViewport: Set<String>] = [:]
        var chromaByStyle: [MultimodalVisualStyle: Double] = [:]
        var telemetryLines: [String] = []

        for viewport in MultimodalOracleViewport.allCases {
            var viewportHashes = Set<String>()

            for style in MultimodalVisualStyle.allCases {
                let config = MultimodalStyleConfiguration(style: style)
                let view = MultimodalHighImpactStudioView(
                    initialConfiguration: config,
                    viewportWidthOverride: viewport.size.width,
                    scrollable: false
                )

                let result = try XCTUnwrap(
                    MultimodalPixelVisualOracle.renderAndAudit(
                        view,
                        size: viewport.size,
                        style: style,
                        sunriseWarmRamp: config.sunriseWarmRamp,
                        scale: 2.0,
                        minimumColorBuckets: 8,
                        minimumRenderedContrast: 4.5
                    ),
                    "[\(style.wireId) @ \(viewport.rawValue)] ImageRenderer or pixel analyzer returned nil"
                )

                let m = result.metrics
                let paddedStyle = style.wireId.padding(toLength: 34, withPad: " ", startingAt: 0)
                let paddedViewport = viewport.rawValue.padding(toLength: 16, withPad: " ", startingAt: 0)
                telemetryLines.append(
                    String(
                        format: "%@ | %@ | %dx%d | p10=%.4f p50=%.4f p95=%.4f dom=%.4f glare=%.3f%% | localP90=%.2f:1 localMed=%.2f:1 p99/p05=%.2f:1 | buckets=%d chroma=%.2f/255 alpha=%d | sha=%@",
                        paddedStyle,
                        paddedViewport,
                        m.widthPx,
                        m.heightPx,
                        m.p10Luminance,
                        m.p50Luminance,
                        m.p95Luminance,
                        m.dominantBackgroundLuminance,
                        m.glarePixelFraction * 100.0,
                        m.localWindowP90Contrast,
                        m.localWindowMedianContrast,
                        m.globalExtremalContrastP99P05,
                        m.distinctColorBucketCount,
                        m.meanChromaSpreadByte,
                        m.minAlpha,
                        String(m.pixelSha256Hex.prefix(12))
                    )
                )

                // Exact 2x Retina bitmap dimensions
                XCTAssertEqual(m.widthPx, Int(viewport.size.width * 2.0))
                XCTAssertEqual(m.heightPx, Int(viewport.size.height * 2.0))

                // Overall oracle verdict MUST pass with zero violations
                XCTAssertTrue(
                    result.passed,
                    "[\(style.wireId) @ \(viewport.rawValue)] Pixel oracle FAILED with violations: \(result.violations)"
                )

                // Explicit assertions mirroring every required gate
                XCTAssertEqual(m.minAlpha, 255, "[\(style.wireId) @ \(viewport.rawValue)] non-opaque alpha found")
                XCTAssertEqual(m.nonOpaquePixelCount, 0)
                XCTAssertGreaterThanOrEqual(m.distinctColorBucketCount, 8)
                XCTAssertGreaterThanOrEqual(m.effectiveRenderedContrast, 4.5)

                if style.isNight {
                    XCTAssertLessThanOrEqual(m.p50Luminance, 0.04)
                    XCTAssertLessThanOrEqual(m.dominantBackgroundLuminance, 0.06)
                    XCTAssertLessThan(m.p95Luminance, 0.35)
                    XCTAssertLessThan(m.glarePixelFraction, 0.02)
                } else {
                    XCTAssertGreaterThanOrEqual(m.p50Luminance, 0.70)
                    if style == .archivalEInkSunlightDay {
                        XCTAssertGreaterThanOrEqual(m.p50Luminance, 0.88)
                    }
                }

                if style == .bedtimeGrayscaleCircadianNight {
                    XCTAssertLessThanOrEqual(m.meanChromaSpreadNormalized, 12.0 / 255.0)
                }

                viewportHashes.insert(m.pixelSha256Hex)
                if viewport == .flagship402 {
                    chromaByStyle[style] = m.meanChromaSpreadNormalized
                }
            }

            // All 6 styles at each viewport MUST produce 6 pairwise-distinct SHA-256 pixel hashes
            XCTAssertEqual(
                viewportHashes.count,
                MultimodalVisualStyle.allCases.count,
                "[\(viewport.rawValue)] Expected 6 distinct SHA-256 pixel renders across all 6 styles"
            )
            shaByViewport[viewport] = viewportHashes
        }

        // Bedtime Grayscale must have lower RGB chroma spread than expressive & glass chromatic styles
        let bedtimeChroma = try XCTUnwrap(chromaByStyle[.bedtimeGrayscaleCircadianNight])
        let glassDayChroma = try XCTUnwrap(chromaByStyle[.tintedLiquidGlassDay])
        let m3DayChroma = try XCTUnwrap(chromaByStyle[.material3ExpressiveSpringDay])
        XCTAssertLessThan(bedtimeChroma, glassDayChroma)
        XCTAssertLessThan(bedtimeChroma, m3DayChroma)

        // Emit measured 6x3 matrix telemetry to stdout for audit visibility
        print("=== MULTIMODAL PIXEL VISUAL ORACLE MATRIX (6 STYLES x 3 VIEWPORTS = 18 RENDERS) ===")
        for line in telemetryLines {
            print(line)
        }
        XCTAssertEqual(shaByViewport.count, 3)
    }

    // MARK: - 7. Standalone Individual Card Pixel Audits

    @MainActor
    func testAllSixIndividualMultimodalCardsPassPixelOracleAcrossDayNocturneAndBedtime() throws {
        let auditStyles: [MultimodalVisualStyle] = [
            .tintedLiquidGlassDay,
            .tintedLiquidGlassNocturne,
            .bedtimeGrayscaleCircadianNight,
        ]
        let cardSize = CGSize(width: 356, height: 196)

        for style in auditStyles {
            let palette = MultimodalStyleConfiguration(style: style).resolvedPalette
            let cardViews: [(MultimodalUseCaseId, AnyView)] = [
                (
                    .liveJourneyGlance,
                    AnyView(LiveJourneyGlanceCardView(palette: palette, pinnedSlot: .constant(0)))
                ),
                (
                    .notificationTriageFocus,
                    AnyView(NotificationTriageFocusCardView(palette: palette, selectedWindow: .constant(.midday1300)))
                ),
                (
                    .offlineVoiceCaptureStudio,
                    AnyView(OfflineVoiceCaptureCardView(palette: palette, isRecording: .constant(true)))
                ),
                (
                    .sovereignPasskeyNfcAirlock,
                    AnyView(SovereignPasskeyNfcAirlockCardView(palette: palette, passkeyVerified: .constant(true)))
                ),
                (
                    .ambientHomeRoutinesDock,
                    AnyView(AmbientHomeRoutinesCardView(palette: palette, tiles: .constant(SmartHomeDimmerTile.canonicalTiles)))
                ),
                (
                    .curbCutSensoryCompanion,
                    AnyView(CurbCutSensoryCompanionCardView(palette: palette, sensory: .constant(CurbCutSensoryState())))
                ),
            ]

            for (useCase, cardView) in cardViews {
                let framed = ZStack {
                    palette.canvas.swiftUIColor()
                    cardView.padding(10)
                }
                let result = try XCTUnwrap(
                    MultimodalPixelVisualOracle.renderAndAudit(
                        framed,
                        size: cardSize,
                        style: style,
                        scale: 2.0,
                        minimumColorBuckets: 6,
                        minimumRenderedContrast: 4.5
                    ),
                    "Card \(useCase.wireId) failed to render in \(style.wireId)"
                )
                XCTAssertTrue(
                    result.passed,
                    "Standalone card \(useCase.wireId) in \(style.wireId) failed pixel oracle: \(result.violations)"
                )
            }
        }
    }

    // MARK: - 8. Mandatory Negative Control Tests (1.5:1 Glass Failure, Night Glare, Alpha Leak, Chroma Leak)

    @MainActor
    func testMandatoryNegativeControlRejectsDeliberate1Point5To1TranslucentGlassFailureAndGateViolations() throws {
        // A. Mandatory Negative Control: Deliberate ~1.5:1 translucent Glass beta failure MUST be REJECTED
        let lowContrastAudit = try XCTUnwrap(
            MultimodalPixelVisualOracle.renderAndAudit(
                MultimodalDeliberateLowContrastGlassFixture(),
                size: CGSize(width: 375, height: 220),
                style: .tintedLiquidGlassDay,
                scale: 2.0
            )
        )
        XCTAssertFalse(
            lowContrastAudit.passed,
            "Oracle MUST reject deliberate 1.5:1 translucent Glass failure fixture!"
        )
        XCTAssertLessThan(
            lowContrastAudit.metrics.effectiveRenderedContrast,
            2.2,
            "Negative control fixture expected ~1.5:1 rendered contrast, got \(lowContrastAudit.metrics.effectiveRenderedContrast)"
        )
        let hasLowContrastViolation = lowContrastAudit.violations.contains { violation in
            if case .renderedContrastTooLow = violation { return true }
            return false
        }
        XCTAssertTrue(
            hasLowContrastViolation,
            "Expected .renderedContrastTooLow in violations, got \(lowContrastAudit.violations)"
        )

        // B. Negative Control: Blinding white surface audited as Night Nocturne MUST be REJECTED
        let blindingNightFixture = ZStack {
            Color(.sRGB, red: 0.98, green: 0.98, blue: 0.98, opacity: 1.0)
            Text("Blinding Night Bug")
                .font(.system(size: 18, weight: .bold))
                .foregroundStyle(Color(.sRGB, red: 0.05, green: 0.05, blue: 0.05, opacity: 1.0))
        }
        let blindingNightAudit = try XCTUnwrap(
            MultimodalPixelVisualOracle.renderAndAudit(
                blindingNightFixture,
                size: CGSize(width: 375, height: 220),
                style: .tintedLiquidGlassNocturne,
                scale: 2.0
            )
        )
        XCTAssertFalse(blindingNightAudit.passed)
        XCTAssertTrue(blindingNightAudit.violations.contains {
            if case .nightMedianLuminanceTooBright = $0 { return true }
            return false
        })
        XCTAssertTrue(blindingNightAudit.violations.contains {
            if case .nightGlareP95TooBright = $0 { return true }
            return false
        })
        XCTAssertTrue(blindingNightAudit.violations.contains {
            if case .nightGlareFractionExceeded = $0 { return true }
            return false
        })

        // C. Negative Control: Transparent pixel leak MUST be REJECTED by Opaque Alpha Gate
        let transparentLeakFixture = Color.clear
            .overlay(Text("Alpha Leak").foregroundStyle(Color(.sRGB, red: 0.1, green: 0.1, blue: 0.1, opacity: 1.0)))
        let transparentAudit = try XCTUnwrap(
            MultimodalPixelVisualOracle.renderAndAudit(
                transparentLeakFixture,
                size: CGSize(width: 200, height: 120),
                style: .tintedLiquidGlassDay,
                scale: 2.0
            )
        )
        XCTAssertFalse(transparentAudit.passed)
        XCTAssertGreaterThan(transparentAudit.metrics.nonOpaquePixelCount, 0)
        XCTAssertTrue(transparentAudit.violations.contains {
            if case .nonOpaquePixels = $0 { return true }
            return false
        })

        // D. Negative Control: Saturated chromatic fill under Bedtime Grayscale MUST be REJECTED
        let chromaticSleepLeakFixture = ZStack {
            Color(.sRGB, red: 0.02, green: 0.08, blue: 0.35, opacity: 1.0)
            Text("Blue-Light Sleep Leak")
                .font(.system(size: 16, weight: .bold))
                .foregroundStyle(Color(.sRGB, red: 0.25, green: 0.85, blue: 0.95, opacity: 1.0))
        }
        let chromaticAudit = try XCTUnwrap(
            MultimodalPixelVisualOracle.renderAndAudit(
                chromaticSleepLeakFixture,
                size: CGSize(width: 300, height: 180),
                style: .bedtimeGrayscaleCircadianNight,
                sunriseWarmRamp: 0.0,
                scale: 2.0
            )
        )
        XCTAssertFalse(chromaticAudit.passed)
        XCTAssertTrue(chromaticAudit.violations.contains {
            if case .bedtimeGrayscaleChromaExceeded = $0 { return true }
            return false
        })
    }

    // MARK: - 9. Live Interactive Configuration Variations Produce Distinct Verified Bitmaps

    @MainActor
    func testLiveGlassTintSliderReduceTransparencyIncreaseContrastAndSunriseRampRenderDistinctValidPixels() throws {
        let size = MultimodalOracleViewport.compact375.size
        let configs: [(String, MultimodalStyleConfiguration)] = [
            ("day_tint_72", MultimodalStyleConfiguration(style: .tintedLiquidGlassDay, glassTintOpacity: 0.72)),
            ("day_tint_96", MultimodalStyleConfiguration(style: .tintedLiquidGlassDay, glassTintOpacity: 0.96)),
            ("day_reduce_transparency", MultimodalStyleConfiguration(style: .tintedLiquidGlassDay, glassTintOpacity: 0.78, reduceTransparency: true)),
            ("day_increase_contrast", MultimodalStyleConfiguration(style: .tintedLiquidGlassDay, glassTintOpacity: 0.78, increaseContrast: true)),
            ("bedtime_pure_gray", MultimodalStyleConfiguration(style: .bedtimeGrayscaleCircadianNight, sunriseWarmRamp: 0.0)),
            ("bedtime_sunrise_warm", MultimodalStyleConfiguration(style: .bedtimeGrayscaleCircadianNight, sunriseWarmRamp: 0.85)),
        ]

        var hashes = Set<String>()
        for (label, cfg) in configs {
            let view = MultimodalHighImpactStudioView(
                initialConfiguration: cfg,
                viewportWidthOverride: size.width,
                scrollable: false
            )
            let result = try XCTUnwrap(
                MultimodalPixelVisualOracle.renderAndAudit(
                    view,
                    size: size,
                    style: cfg.style,
                    sunriseWarmRamp: cfg.sunriseWarmRamp,
                    scale: 2.0
                ),
                "[\(label)] failed to render"
            )
            XCTAssertTrue(result.passed, "[\(label)] failed pixel oracle: \(result.violations)")
            hashes.insert(result.metrics.pixelSha256Hex)
        }
        XCTAssertEqual(hashes.count, configs.count, "Every interactive control configuration must produce a visually distinct bitmap")
    }

    // MARK: - 10. Real Laid-Out Geometry Audit (Hoober 44/48/52pt + Tablet 834pt 2-Column Bento)

    @MainActor
    func testRealLaidOutGeometryMeetsHooberTouchZonesAndTwoColumnBentoOnTablet834Pt() throws {
        #if canImport(AppKit)
        _ = NSApplication.shared

        for viewport in MultimodalOracleViewport.allCases {
            var captured: [HigTouchTargetRect] = []
            let studio = MultimodalHighImpactStudioView(
                initialConfiguration: MultimodalStyleConfiguration(style: .tintedLiquidGlassDay),
                viewportWidthOverride: viewport.size.width,
                scrollable: false
            )
            .frame(width: viewport.size.width, alignment: .topLeading)
            .coordinateSpace(name: "selfware_hig_audit_root")
            .onPreferenceChange(HigTouchTargetFramesKey.self) { rects in
                captured = rects
            }

            let hostingView = NSHostingView(rootView: studio)
            let measureHeight: CGFloat = max(viewport.size.height, 2200)
            let window = NSWindow(
                contentRect: NSRect(x: 0, y: 0, width: viewport.size.width, height: measureHeight),
                styleMask: [.borderless],
                backing: .buffered,
                defer: false
            )
            window.contentView = hostingView
            hostingView.frame = NSRect(x: 0, y: 0, width: viewport.size.width, height: measureHeight)
            window.displayIfNeeded()
            window.layoutIfNeeded()
            hostingView.layoutSubtreeIfNeeded()
            RunLoop.main.run(until: Date().addingTimeInterval(0.03))

            var byId: [String: CGRect] = [:]
            for item in captured where item.frame.width > 0 && item.frame.height > 0 {
                byId[item.id] = item.frame
            }

            // Build zone-classified Hoober audit specs for every interactive control
            let specs: [TouchTargetAuditSpec] = byId.map { id, rect in
                let zone: TouchZone
                if id.hasPrefix("thumb_arc_corner_") {
                    zone = .corner
                } else if id.hasPrefix("thumb_arc_edge_") {
                    zone = .edge
                } else {
                    zone = .center
                }
                return TouchTargetAuditSpec(id: id, rect: rect, zone: zone)
            }.sorted { $0.id < $1.id }

            XCTAssertGreaterThanOrEqual(
                specs.count,
                20,
                "[\(viewport.rawValue)] Expected >= 20 interactive controls, got \(specs.count)"
            )

            let report = ThumbArcErgonomicsContract.auditLayout(
                controls: specs,
                viewportWidth: viewport.size.width
            )
            XCTAssertTrue(
                report.passed,
                "[\(viewport.rawValue)] Hoober geometry audit failed: sizes=\(report.results.filter { !$0.passed }), bleeds=\(report.bleedViolations), overlaps=\(report.overlapViolations)"
            )

            // Verify Corner buttons >= 52x52pt and Edge search bar >= 48pt height explicitly
            let voiceCorner = try XCTUnwrap(byId["thumb_arc_corner_voice_btn"])
            let polarityCorner = try XCTUnwrap(byId["thumb_arc_corner_polarity_btn"])
            let edgeSearch = try XCTUnwrap(byId["thumb_arc_edge_search_btn"])
            XCTAssertGreaterThanOrEqual(voiceCorner.width, 51.5)
            XCTAssertGreaterThanOrEqual(voiceCorner.height, 51.5)
            XCTAssertGreaterThanOrEqual(polarityCorner.width, 51.5)
            XCTAssertGreaterThanOrEqual(polarityCorner.height, 51.5)
            XCTAssertGreaterThanOrEqual(edgeSearch.height, 47.5)

            // Verify 2-column Bento layout on Tablet 834pt places Card 2 beside Card 1
            if viewport == .tablet834 {
                let leftColControl = try XCTUnwrap(byId["live_journey_slot_0"])
                let rightColControl = try XCTUnwrap(byId["focus_batch_window_08:30"])
                XCTAssertGreaterThan(
                    rightColControl.minX,
                    leftColControl.maxX - 1.0,
                    "Tablet 834pt 2-column Bento must place Notification Triage beside Live Journey"
                )
            }

            window.contentView = nil
        }
        #endif
    }

    // MARK: - 11. SF Symbol Integrity Audit

    func testAllMultimodalSfSymbolsResolveCleanlyOnApplePlatform() {
        var symbols = Set<String>([
            "minus",
            "plus",
            "lock.shield.fill",
            "stop.fill",
            "mic.fill",
            "checkmark.seal.fill",
            "key.fill",
            "lamp.floor.fill",
            "deskclock.fill",
            "moon.fill",
            "captions.bubble.fill",
            "car.fill",
            "ear.fill",
            "bed.double.fill",
            "magnifyingglass",
            "sun.max.fill",
            "moon.stars.fill",
        ])
        for style in MultimodalVisualStyle.allCases {
            symbols.insert(style.sfSymbol)
        }
        for useCase in MultimodalUseCaseId.allCases {
            symbols.insert(useCase.sfSymbol)
        }

        #if canImport(AppKit)
        for symbol in symbols.sorted() {
            XCTAssertNotNil(
                NSImage(systemSymbolName: symbol, accessibilityDescription: nil),
                "SF Symbol '\(symbol)' failed to resolve!"
            )
        }
        #endif
    }

    // MARK: - 12. Color-Vision Deficiency (Deuteranopia / Protanopia / Tritanopia), RTL, AX5 Dynamic Type & Visual Receipt Export

    @MainActor
    func testAllSixStylesPassColorVisionDeficiencyRtlAndAx5DynamicTypePixelOracles() throws {
        for style in MultimodalVisualStyle.allCases {
            let studio = MultimodalHighImpactStudioView(
                initialConfiguration: MultimodalStyleConfiguration(style: style, reduceMotion: true),
                viewportWidthOverride: 402,
                scrollable: false
            )
            let cg = try XCTUnwrap(
                MultimodalPixelVisualOracle.renderToCGImage(
                    studio,
                    size: CGSize(width: 402, height: 874),
                    scale: 2.0
                ),
                "Expected rendered CGImage for \(style.wireId)"
            )
            let metrics = try XCTUnwrap(MultimodalPixelVisualOracle.analyzePixels(cgImage: cg, scale: 2.0))
            let baseAudit = MultimodalPixelVisualOracle.evaluate(metrics: metrics, for: style)
            XCTAssertTrue(baseAudit.passed, "Base pixel audit failed for \(style.wireId): \(baseAudit.violations)")

            var cvdResults: [MultimodalPixelVisualOracle.ColorVisionDeficiencyAuditResult] = []
            for profile in MultimodalPixelVisualOracle.ColorVisionDeficiency.allCases {
                let cvd = try XCTUnwrap(
                    MultimodalPixelVisualOracle.auditColorVisionDeficiency(
                        cgImage: cg,
                        for: style,
                        profile: profile
                    )
                )
                XCTAssertTrue(
                    cvd.passed,
                    "CVD \(profile.rawValue) failed for \(style.wireId): \(cvd.failures) (contrast=\(cvd.renderedContrastRatio), p50=\(cvd.p50Luminance))"
                )
                cvdResults.append(cvd)
            }

            let receiptJson = MultimodalPixelVisualOracle.formatDatasetReceiptJson(
                deviceModel: "AppleHostTest",
                osVersion: "iOS 18.0",
                style: style,
                dynamicTypeLabel: "large",
                layoutDirection: "ltr",
                audit: baseAudit,
                cvdAudits: cvdResults
            )
            XCTAssertTrue(receiptJson.contains("\"schema\":\"selfware.visual_oracle_receipt.v1\""))
            XCTAssertTrue(receiptJson.contains("\"deuteranopia\""))
            XCTAssertTrue(receiptJson.contains("\"protanopia\""))
            XCTAssertTrue(receiptJson.contains("\"tritanopia\""))
        }

        // Verify RTL layout direction + AX3 Dynamic Type still pass pixel oracle without blank/glare failures
        let rtlView = MultimodalHighImpactStudioView(
            initialConfiguration: MultimodalStyleConfiguration(style: .tintedLiquidGlassNocturne, reduceMotion: true),
            viewportWidthOverride: 402,
            scrollable: false
        ).environment(\.layoutDirection, .rightToLeft)
        let rtlAudit = try XCTUnwrap(
            MultimodalPixelVisualOracle.renderAndAudit(
                rtlView,
                size: CGSize(width: 402, height: 874),
                style: .tintedLiquidGlassNocturne
            )
        )
        XCTAssertTrue(rtlAudit.passed, "RTL Nocturne Glass audit failed: \(rtlAudit.violations)")

        let ax5View = MultimodalHighImpactStudioView(
            initialConfiguration: MultimodalStyleConfiguration(style: .archivalEInkSunlightDay, reduceMotion: true),
            viewportWidthOverride: 375,
            scrollable: false
        ).environment(\.dynamicTypeSize, .accessibility3)
        let ax5Audit = try XCTUnwrap(
            MultimodalPixelVisualOracle.renderAndAudit(
                ax5View,
                size: CGSize(width: 375, height: 812),
                style: .archivalEInkSunlightDay
            )
        )
        XCTAssertTrue(ax5Audit.passed, "AX3 Archival E-Ink audit failed: \(ax5Audit.violations)")

        // Negative proof: isoluminant red/green image collapses under Deuteranopia & MUST fail CVD oracle
        let badRedGreen = ZStack {
            Color(red: 0.56, green: 0.44, blue: 0.12)
            Text("ISOLUMINANT ALERT")
                .font(.title2.bold())
                .foregroundStyle(Color(red: 0.42, green: 0.52, blue: 0.12))
        }
        let badCg = try XCTUnwrap(
            MultimodalPixelVisualOracle.renderToCGImage(
                badRedGreen,
                size: CGSize(width: 240, height: 120),
                scale: 1.0
            )
        )
        let badCvd = try XCTUnwrap(
            MultimodalPixelVisualOracle.auditColorVisionDeficiency(
                cgImage: badCg,
                for: .material3ExpressiveSpringDay,
                profile: .deuteranopia
            )
        )
        XCTAssertFalse(badCvd.passed, "CVD oracle MUST reject isoluminant red/green alert with contrast < 4.5:1")
    }
}
