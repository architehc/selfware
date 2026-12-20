import SwiftUI
import XCTest
@testable import SelfwareCoreBridge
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
        XCTAssertFalse(indeterminate.zeroEgressVerified, "Unprobed loading preset must default to unmeasured")
        XCTAssertTrue(indeterminate.egressBadgeText.contains("Unmeasured"))
        XCTAssertFalse(indeterminate.egressBadgeText.contains("0 B"))

        let measuredZero = SovereignWaitingContext.preset(for: .inkSumiBloom, zeroEgressVerified: true)
        XCTAssertTrue(measuredZero.zeroEgressVerified)
        XCTAssertEqual(measuredZero.egressBadgeText, "Measured 0 B · Local")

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

    func testSovereignLoadingRouterMapsAllSixRuntimePhasesBijectivelyWithHonestTelemetry() {
        XCTAssertEqual(SovereignRuntimeWaitingPhase.allCases.count, 6)
        XCTAssertEqual(SovereignLoadingRouter.style(for: .modelColdLoadHawq), .auroraSilkRibbon)
        XCTAssertEqual(SovereignLoadingRouter.style(for: .voiceThinkingMorph), .inkSumiBloom)
        XCTAssertEqual(SovereignLoadingRouter.style(for: .pqSigningAttestation), .moltenWaxPour)
        XCTAssertEqual(SovereignLoadingRouter.style(for: .lean4PrivacyAirlock), .celestialOrrery)
        XCTAssertEqual(SovereignLoadingRouter.style(for: .visionOcrSensorCapture), .prismCausticWave)
        XCTAssertEqual(SovereignLoadingRouter.style(for: .appBuilderMigration), .kineticPaperFold)

        var seenStyles: Set<SovereignLoadingCanvasStyle> = []
        for phase in SovereignRuntimeWaitingPhase.allCases {
            let style = SovereignLoadingRouter.style(for: phase)
            seenStyles.insert(style)
            XCTAssertEqual(SovereignLoadingRouter.phase(for: style), phase)
            XCTAssertEqual(SovereignLoadingCanvasStyle.fromWireId(style.wireId), style)
            XCTAssertEqual(SovereignLoadingCanvasStyle.fromWireId("  \(style.wireId.uppercased())  "), style)
        }
        XCTAssertEqual(seenStyles.count, 6)
        XCTAssertNil(SovereignLoadingCanvasStyle.fromWireId(nil))
        XCTAssertNil(SovereignLoadingCanvasStyle.fromWireId("   "))
        XCTAssertNil(SovereignLoadingCanvasStyle.fromWireId("unknown_style"))

        // Idle resolves cleanly to nil
        XCTAssertNil(SovereignLoadingRouter.resolveActiveContext())

        // 1. Model cold-load / QAT-HAWQ hydration -> .auroraSilkRibbon (measured vs indeterminate)
        let coldIndeterminate = SovereignLoadingRouter.resolveActiveContext(isHydratingModels: true)
        XCTAssertEqual(coldIndeterminate?.style, .auroraSilkRibbon)
        XCTAssertFalse(coldIndeterminate?.hasMeasuredByteProgress ?? true)
        XCTAssertNil(coldIndeterminate?.clampedProgressFraction)

        let coldMeasured = SovereignLoadingRouter.resolveActiveContext(
            isHydratingModels: true,
            loadedMiB: 260,
            totalMiB: 780
        )
        XCTAssertEqual(coldMeasured?.style, .auroraSilkRibbon)
        XCTAssertTrue(coldMeasured?.hasMeasuredByteProgress ?? false)
        XCTAssertEqual(coldMeasured?.clampedProgressFraction ?? -1, 260.0 / 780.0, accuracy: 1e-6)

        // Invalid byte metrics must degrade honestly to indeterminate (nil)
        let coldNan = SovereignLoadingRouter.resolveActiveContext(
            isHydratingModels: true,
            loadedMiB: .nan,
            totalMiB: 780
        )
        XCTAssertEqual(coldNan?.style, .auroraSilkRibbon)
        XCTAssertFalse(coldNan?.hasMeasuredByteProgress ?? true)

        // 2. Voice command thinking / micro-app morphing -> .inkSumiBloom
        let voiceCtx = SovereignLoadingRouter.resolveActiveContext(
            isVoiceCommandRunning: true,
            activePrompt: "Become a Pomodoro focus timer",
            isCancellable: true
        )
        XCTAssertEqual(voiceCtx?.style, .inkSumiBloom)
        XCTAssertTrue(voiceCtx?.subtitle.contains("Pomodoro") ?? false)
        XCTAssertFalse(voiceCtx?.hasMeasuredByteProgress ?? true)
        XCTAssertTrue(voiceCtx?.isCancellable ?? false)

        // 3. PQ ML-DSA-65 signing / vault export sealing -> .moltenWaxPour (unmeasured until active ledger receipt supplied)
        let pqUnprobedCtx = SovereignLoadingRouter.resolveActiveContext(isPqSigningOrExporting: true)
        XCTAssertEqual(pqUnprobedCtx?.style, .moltenWaxPour)
        XCTAssertFalse(pqUnprobedCtx?.zeroEgressVerified ?? true)
        XCTAssertEqual(pqUnprobedCtx?.egressBadgeText, "Unmeasured · Unverified")

        let pqMeasuredCtx = SovereignLoadingRouter.resolveActiveContext(
            isPqSigningOrExporting: true,
            zeroEgressVerified: true
        )
        XCTAssertTrue(pqMeasuredCtx?.zeroEgressVerified ?? false)
        XCTAssertEqual(pqMeasuredCtx?.egressBadgeText, "Measured 0 B · Local")

        // 4. Lean 4 formal / privacy airlock check -> .celestialOrrery
        let airlockCtx = SovereignLoadingRouter.resolveActiveContext(
            isVerifyingFormalAirlock: true,
            zeroEgressVerified: false
        )
        XCTAssertEqual(airlockCtx?.style, .celestialOrrery)
        XCTAssertFalse(airlockCtx?.zeroEgressVerified ?? true)
        XCTAssertTrue(airlockCtx?.egressBadgeText.contains("Unverified") ?? false)

        // 5. Vision OCR / hardware sensor capture -> .prismCausticWave
        let visionCtx = SovereignLoadingRouter.resolveActiveContext(isVisionOrSensorCapturing: true)
        XCTAssertEqual(visionCtx?.style, .prismCausticWave)

        // 6. App builder / migration transition -> .kineticPaperFold
        let migrationCtx = SovereignLoadingRouter.resolveActiveContext(isAppBuildingOrMigrating: true)
        XCTAssertEqual(migrationCtx?.style, .kineticPaperFold)
    }

    func testSovereignLoadingRouterIntentClassifierCoversAllSixPhases() {
        XCTAssertEqual(SovereignLoadingRouter.classifyPhase(forIntent: "Hydrate QAT-HAWQ GGUF weights"), .modelColdLoadHawq)
        XCTAssertEqual(SovereignLoadingRouter.classifyPhase(forIntent: "Become a private migraine tracker"), .voiceThinkingMorph)
        XCTAssertEqual(SovereignLoadingRouter.classifyPhase(forIntent: "Sign ML-DSA-65 vault export"), .pqSigningAttestation)
        XCTAssertEqual(SovereignLoadingRouter.classifyPhase(forIntent: "Verify Lean 4 privacy airlock"), .lean4PrivacyAirlock)
        XCTAssertEqual(SovereignLoadingRouter.classifyPhase(forIntent: "Run Vision OCR receipt scan"), .visionOcrSensorCapture)
        XCTAssertEqual(SovereignLoadingRouter.classifyPhase(forIntent: "Rollback workspace migration snapshot"), .appBuilderMigration)

        let gallery = SovereignLoadingRouter.galleryContexts()
        XCTAssertEqual(gallery.count, 6)
        XCTAssertEqual(Set(gallery.map(\.style)), Set(SovereignLoadingCanvasStyle.allCases))
        for item in gallery {
            XCTAssertFalse(item.hasMeasuredByteProgress, "Gallery defaults must remain honestly indeterminate")
            XCTAssertFalse(item.zeroEgressVerified, "Unprobed gallery defaults must remain Unmeasured")
            XCTAssertEqual(item.egressBadgeText, "Unmeasured · Unverified")
        }
        let measuredGallery = SovereignLoadingRouter.galleryContexts(zeroEgressVerified: true)
        for item in measuredGallery {
            XCTAssertEqual(item.egressBadgeText, "Measured 0 B · Local")
        }
    }

    @MainActor
    func testCoordinatorLiveWaitingStatesAndLoadingGalleryPreviewRoute() throws {
        let tempBase = FileManager.default.temporaryDirectory
            .appendingPathComponent("selfware-flowy-router-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempBase) }
        let modelsDir = tempBase.appendingPathComponent("models", isDirectory: true)
        let vaultDir = tempBase.appendingPathComponent("vault", isDirectory: true)
        try FileManager.default.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: vaultDir, withIntermediateDirectories: true)

        XCTAssertFalse(SubstrateAppCoordinator.hasHydratableModelPayloads(in: modelsDir))

        let coordinator = SubstrateAppCoordinator(modelsDirectory: modelsDir, vaultDirectory: vaultDir)
        XCTAssertFalse(coordinator.isProcessing)
        XCTAssertFalse(coordinator.isVoiceCommandRunning)
        XCTAssertNil(coordinator.activeWaitingContext)

        // 1. Model hydration -> .auroraSilkRibbon (indeterminate then measured)
        coordinator.isHydratingModels = true
        XCTAssertTrue(coordinator.isProcessing)
        XCTAssertEqual(coordinator.activeWaitingContext?.style, .auroraSilkRibbon)
        XCTAssertFalse(coordinator.activeWaitingContext?.hasMeasuredByteProgress ?? true)
        coordinator.updateModelHydrationProgress(loadedMiB: 320, totalMiB: 640)
        XCTAssertEqual(coordinator.activeWaitingContext?.clampedProgressFraction ?? -1, 0.5, accuracy: 1e-9)
        coordinator.isHydratingModels = false

        // 2. Voice command morphing -> .inkSumiBloom
        coordinator.isMorphing = true
        coordinator.morphPrompt = "Become an encrypted expense log"
        XCTAssertTrue(coordinator.isVoiceCommandRunning)
        XCTAssertTrue(coordinator.isProcessing)
        XCTAssertEqual(coordinator.activeWaitingContext?.style, .inkSumiBloom)
        coordinator.isMorphing = false

        // 3. PQ signing / export -> .moltenWaxPour
        coordinator.isPqSigningOrExporting = true
        XCTAssertEqual(coordinator.activeWaitingContext?.style, .moltenWaxPour)
        coordinator.isPqSigningOrExporting = false

        // 4. Lean 4 / privacy airlock -> .celestialOrrery
        coordinator.isVerifyingFormalAirlock = true
        XCTAssertEqual(coordinator.activeWaitingContext?.style, .celestialOrrery)
        coordinator.isVerifyingFormalAirlock = false

        // 5. Vision OCR / sensor capture -> .prismCausticWave
        coordinator.isVisionOrSensorCapturing = true
        XCTAssertEqual(coordinator.activeWaitingContext?.style, .prismCausticWave)
        coordinator.isVisionOrSensorCapturing = false

        // 6. App builder / migration -> .kineticPaperFold
        coordinator.isAppBuildingOrMigrating = true
        XCTAssertEqual(coordinator.activeWaitingContext?.style, .kineticPaperFold)
        coordinator.isAppBuildingOrMigrating = false

        XCTAssertFalse(coordinator.isProcessing)
        XCTAssertNil(coordinator.activeWaitingContext)

        // Preview route resolution (`SELFWARE_SIM_SHEET=loading_gallery`) without disturbing studio counts
        XCTAssertEqual(SubstrateModalSheet.flagshipStudios.count, 4)
        XCTAssertEqual(SubstrateModalSheet.allSovereignStudios.count, 10)
        XCTAssertEqual(
            SubstrateModalSheet.fromLaunchEnvironment(["SELFWARE_SIM_SHEET": "loading_gallery"]),
            .loadingGallery
        )

        // Verify AppEntry wires `SELFWARE_SIM_SHEET=loading_gallery` and `--selfware-loading-gallery`
        let appEntryURL = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .appendingPathComponent("SelfwareSubstrateApp/Sources/AppEntry.swift")
        let appEntrySource = try String(contentsOf: appEntryURL, encoding: .utf8)
        XCTAssertTrue(appEntrySource.contains("loading_gallery"))
        XCTAssertTrue(appEntrySource.contains("--selfware-loading-gallery"))

        // Render gallery view at 2x to verify clean layout across all 6 canvases
        let rootView = SubstrateRootView(coordinator: coordinator)
        let galleryRenderer = ImageRenderer(
            content: rootView.modalSheetView(for: .loadingGallery)
                .frame(width: 390, height: 844)
        )
        galleryRenderer.scale = 2.0
        XCTAssertNotNil(galleryRenderer.cgImage, "Expected SovereignFlowyLoadingGalleryView to render cleanly")
    }

    @MainActor
    func testCompactIphoneFlowyCanvasFooterRendersWithoutHorizontalOverflowAcrossAllSixStyles() throws {
        // Verify all 6 canvases at iPhone 16e (390pt -> 358pt card) and iPhone 16 Pro Max (440pt -> 408pt card)
        for viewportWidth in [CGFloat(390), CGFloat(440)] {
            let cardWidth = viewportWidth - 32
            for style in SovereignLoadingCanvasStyle.allCases {
                let ctx = SovereignWaitingContext.preset(for: style)
                let view = SovereignFlowyLoadingView(context: ctx, compact: false, scrollable: false)
                    .frame(width: cardWidth)
                    .environment(\.dynamicTypeSize, .large)
                let renderer = ImageRenderer(content: view)
                renderer.scale = 2.0
                let img = try XCTUnwrap(
                    renderer.cgImage,
                    "Expected CGImage for \(style.wireId) at width \(viewportWidth)"
                )
                let renderedWidthPt = CGFloat(img.width) / 2.0
                let renderedHeightPt = CGFloat(img.height) / 2.0
                XCTAssertLessThanOrEqual(
                    renderedWidthPt,
                    cardWidth + 1.0,
                    "Flowy canvas '\(style.wireId)' overflowed \(cardWidth)pt card width (got \(renderedWidthPt)pt)"
                )
                XCTAssertGreaterThan(renderedHeightPt, 300.0)
            }
        }
    }

    @MainActor
    func testLoadingCancelAndMeasuredZeroVsUnmeasuredPrivacyBadges() throws {
        let tempBase = FileManager.default.temporaryDirectory
            .appendingPathComponent("selfware-cancel-privacy-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempBase) }
        let modelsDir = tempBase.appendingPathComponent("models", isDirectory: true)
        let vaultDir = tempBase.appendingPathComponent("vault", isDirectory: true)
        try FileManager.default.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: vaultDir, withIntermediateDirectories: true)

        let coordinator = SubstrateAppCoordinator(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            clientFactory: { _ in
                .failure(NSError(domain: "test", code: 1, userInfo: [NSLocalizedDescriptionKey: "unprobed"]))
            }
        )
        // Unprobed coordinator (isNativeLedgerBacked == false) starts fail-closed UNKNOWN / BLOCKED, never Measured 0 B
        XCTAssertFalse(coordinator.isNativeLedgerBacked)
        XCTAssertTrue(coordinator.ledger.isFailClosedBlocked)
        XCTAssertFalse(coordinator.isMeasuredZeroEgressActive)
        let unprobedFooter = SubstrateAppCoordinator.resolvePrivacyFooterTelemetry(
            airGapHardLock: true,
            isNativeLedgerBacked: false,
            ledger: coordinator.ledger,
            activeTransferCount: 0
        )
        XCTAssertEqual(unprobedFooter.badgeLabel, "UNKNOWN / BLOCKED")
        XCTAssertEqual(unprobedFooter.badgeLevel, .blocked)
        XCTAssertTrue(unprobedFooter.detailText.contains("CORE: UNKNOWN / BLOCKED"))

        XCTAssertEqual(
            PrivacyLedgerView.formatMeasuredLedgerBytes(
                0,
                measured: true,
                securityStatus: .measured,
                isNativeLedgerBacked: false
            ),
            SovereignOsSocketEgressEvaluator.unmeasuredIosSandboxBadge
        )
        XCTAssertEqual(
            PrivacyLedgerView.formatMeasuredLedgerBytes(
                0,
                measured: true,
                securityStatus: .measured,
                isNativeLedgerBacked: true
            ),
            SovereignOsSocketEgressEvaluator.coreGateUnmeasuredBadge
        )
        XCTAssertEqual(
            PrivacyLedgerView.formatMeasuredLedgerBytes(
                0,
                measured: true,
                securityStatus: .measured,
                isNativeLedgerBacked: true,
                osSocketPosture: "measured_zero",
                txAccountingBasis: "measured",
                ledgerDegraded: false
            ),
            "Measured: 0 B"
        )

        let coreOnlyUnmeasuredLedger = PrivacyLedger(
            privacyMode: .sovereignDeviceOnly,
            airGapLocked: true,
            cloudBytesSent: 0,
            lanBytesSent: 0,
            cloudBytesMeasured: true,
            lanBytesMeasured: true,
            securityStatus: .measured,
            activeModels: [],
            txAccountingBasis: "unmeasured",
            osSocketPosture: "unmeasured"
        )
        let unsupportedPlatformFooter = SubstrateAppCoordinator.resolvePrivacyFooterTelemetry(
            airGapHardLock: true,
            isNativeLedgerBacked: true,
            ledger: coreOnlyUnmeasuredLedger,
            activeTransferCount: 0
        )
        XCTAssertEqual(unsupportedPlatformFooter.badgeLabel, "CORE GATE 0\u{00A0}B · UNSUPPORTED-PLATFORM (OS SOCKET)")
        XCTAssertEqual(unsupportedPlatformFooter.badgeLevel, .partial)

        let strictlyMeasuredZeroLedger = PrivacyLedger(
            privacyMode: .sovereignDeviceOnly,
            airGapLocked: true,
            cloudBytesSent: 0,
            lanBytesSent: 0,
            cloudBytesMeasured: true,
            lanBytesMeasured: true,
            securityStatus: .measured,
            activeModels: [],
            txAccountingBasis: "measured",
            osSocketPosture: "measured_zero",
            ledgerDegraded: false
        )
        let measuredFooter = SubstrateAppCoordinator.resolvePrivacyFooterTelemetry(
            airGapHardLock: true,
            isNativeLedgerBacked: true,
            ledger: strictlyMeasuredZeroLedger,
            activeTransferCount: 0
        )
        XCTAssertEqual(measuredFooter.badgeLabel, "AIR-GAP · MEASURED 0\u{00A0}B")
        XCTAssertEqual(measuredFooter.badgeLevel, .verified)
        XCTAssertTrue(measuredFooter.detailText.contains("CORE: Measured 0 B"))

        // Loading-screen cancel transitions coordinator immediately to terminal cancelled state
        coordinator.isMorphing = true
        coordinator.morphStreamPreview = "partial stream"
        coordinator.activeWaitingDetail = "Synthesizing..."
        coordinator.cancelActiveSynthesisImmediately()
        XCTAssertFalse(coordinator.isMorphing)
        XCTAssertNil(coordinator.activeWaitingDetail)
        XCTAssertEqual(coordinator.morphStreamPreview, "")
        XCTAssertTrue(coordinator.lastOperationCancelled)
        XCTAssertEqual(coordinator.statusMessage, "Operation cancelled.")
    }
}
