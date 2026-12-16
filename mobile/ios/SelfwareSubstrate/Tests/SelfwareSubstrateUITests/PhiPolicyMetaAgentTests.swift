import CoreGraphics
import Foundation
@testable import SelfwareCoreBridge
@testable import SelfwareSubstrateUI
import SwiftUI
import XCTest

#if canImport(AppKit)
import AppKit
#endif

// MARK: - Phi Policy Meta-Agent (Φ-Meta) & Lean #35 Simplex Governor XCTest Suite

final class PhiPolicyMetaAgentTests: XCTestCase {

    /// Bit-exact SHA-256 parity digest shared 1:1 with Android `PhiPolicyMetaAgentUnitTest`.
    private static let expectedContractSha256Hex =
        "8443a01e08a41620bb41b239b817d695e9ace9ca09f8cb0b340cc9c54d53d297"

    func testCanonicalConstantsAnd24SharedIdentifiersAreCompleteUniqueAndSharpEdged() {
        let ids = PhiMetaStudioConstants.allCanonicalIdentifiers
        XCTAssertEqual(ids.count, 24)
        XCTAssertEqual(Set(ids).count, 24)
        XCTAssertEqual(PhiMetaStudioConstants.plateCornerRadiusPt, 0)
        XCTAssertEqual(PhiMetaStudioConstants.stampCornerRadiusPt, 2)
        XCTAssertLessThanOrEqual(PhiMetaStudioConstants.maxAllowedCornerRadiusPt, 2)
        XCTAssertEqual(PhiMetaStudioConstants.frameBorderWidthPt, 1)
        XCTAssertEqual(PhiMetaStudioConstants.letterpressShadowOffsetPt, 2)
        XCTAssertEqual(PhiMetaStudioConstants.cloudEgressBytes, 0)
        XCTAssertEqual(PhiMetaStudioConstants.leanProofNumber, 35)

        let requiredTags = [
            "phi_meta_studio_sheet",
            "phi_meta_scroll_view",
            "phi_meta_close_btn",
            "phi_meta_edition_toggle_btn",
            "phi_meta_tab_voc_simplex_btn",
            "phi_meta_tab_lora_subspace_btn",
            "phi_meta_tab_portfolio_btn",
            "phi_meta_tab_bandit_trust_btn",
            "phi_voc_tier_card",
            "phi_voc_cycle_workload_btn",
            "phi_simplex_inject_taint_btn",
            "phi_lora_subspace_card",
            "phi_lora_reproject_btn",
            "phi_portfolio_governor_card",
            "phi_portfolio_splice_btn",
            "phi_portfolio_hibernate_btn",
            "phi_bandit_trust_card",
            "phi_bandit_accept_btn",
            "phi_bandit_undo_btn",
            "phi_focus_shield_toggle_btn",
        ]
        for tag in requiredTags {
            XCTAssertTrue(ids.contains(tag), "Missing required canonical identifier '\(tag)'")
        }
    }

    func testArchivalDayPaletteExactHexTokensAndWcagAaaContrastAbove7To1() {
        let day = PhiMetaPalette.resolve(.archivalDay, subPlate: .florentineLetterpress)
        XCTAssertEqual(day.canvasHex, "#F4EFE4")
        XCTAssertEqual(day.plateHex, "#FAF7F0")
        XCTAssertEqual(day.wellHex, "#EFE9DC")
        XCTAssertEqual(day.primaryInkHex, "#161513")
        XCTAssertEqual(day.secondaryInkHex, "#3D3932")
        XCTAssertEqual(day.frameHex, "#1B1917")
        XCTAssertEqual(day.alertInkHex, "#8C1D15")
        XCTAssertGreaterThanOrEqual(day.alertOnPlateContrast, 7.0)
        XCTAssertGreaterThanOrEqual(day.alertOnWellContrast, 7.0)
        XCTAssertGreaterThanOrEqual(day.alertStampContrast, 7.0)
        XCTAssertGreaterThanOrEqual(day.minimumTextContrastRatio, 7.0)
        XCTAssertTrue(day.isWcagAaaCompliant)
    }

    func testNocturneNightPaletteExactHexTokensAndWcagAaaContrastAbove7To1() {
        let night = PhiMetaPalette.resolve(.nocturneNight, subPlate: .florentineLetterpress)
        XCTAssertEqual(night.canvasHex, "#101210")
        XCTAssertEqual(night.plateHex, "#171A17")
        XCTAssertEqual(night.wellHex, "#121512")
        XCTAssertEqual(night.primaryInkHex, "#ECE6D8")
        XCTAssertEqual(night.secondaryInkHex, "#BDB5A2")
        XCTAssertEqual(night.frameHex, "#7A6C4D")
        XCTAssertEqual(night.alertInkHex, "#F29B88")
        XCTAssertGreaterThanOrEqual(night.alertOnPlateContrast, 7.0)
        XCTAssertGreaterThanOrEqual(night.alertOnWellContrast, 7.0)
        XCTAssertGreaterThanOrEqual(night.alertStampContrast, 7.0)
        XCTAssertGreaterThanOrEqual(night.minimumTextContrastRatio, 7.0)
        XCTAssertTrue(night.isWcagAaaCompliant)
    }

    func testLiveEditionToggleFlipsBetweenArchivalDayAndNocturneNightWithHighLuminanceDelta() {
        let vm = PhiPolicyMetaAgentViewModel()
        XCTAssertEqual(vm.state.editionMode, .archivalDay)
        XCTAssertEqual(vm.palette.canvasHex, "#F4EFE4")
        let dayLum = vm.palette.base.canvasRelativeLuminance

        vm.toggleEditionMode()
        XCTAssertEqual(vm.state.editionMode, .nocturneNight)
        XCTAssertEqual(vm.palette.canvasHex, "#101210")
        let nightLum = vm.palette.base.canvasRelativeLuminance
        XCTAssertGreaterThanOrEqual(abs(dayLum - nightLum), 0.72)
        XCTAssertEqual(vm.state.cloudEgressBytes, 0)

        vm.toggleEditionMode()
        XCTAssertEqual(vm.state.editionMode, .archivalDay)
    }

    func testFourTabNavigationSwitchesCleanlyAcrossAllFourGovernorStudios() {
        let vm = PhiPolicyMetaAgentViewModel()
        XCTAssertEqual(vm.state.selectedTab, .vocSimplex)
        XCTAssertEqual(PhiMetaStudioTab.allCases.count, 4)

        for tab in PhiMetaStudioTab.allCases {
            vm.selectTab(tab)
            XCTAssertEqual(vm.state.selectedTab, tab)
            XCTAssertEqual(vm.state.cloudEgressBytes, 0)
        }
    }

    func testVocSphereEmbeddingStaysUnder100MicrosAndZeroTokensAtTier0() {
        let state = PhiPolicyMetaAgentState()
        let step = state.vocWorkloadStep
        XCTAssertEqual(step, .routineWidgetTap)
        XCTAssertEqual(step.tier, .tier0Jepa)
        XCTAssertEqual(step.tier.tierStamp, "TIER-0 JEPA 0-TOKEN")
        XCTAssertEqual(step.tier.decodeTokens, 0)
        XCTAssertTrue(step.zCtxVectorPreview.contains("z_ctx ∈ S^127"))
        XCTAssertLessThan(step.zCtxLatencyMicros, PhiMetaStudioConstants.zCtxLatencyCeilingMicros)
    }

    func testVocWorkloadCyclingStepsThroughTier0Tier1Tier2AndThermalL4ToL2Clamp() {
        let vm = PhiPolicyMetaAgentViewModel()
        XCTAssertEqual(vm.state.vocWorkloadStep.tier, .tier0Jepa)

        vm.cycleVocWorkload()
        XCTAssertEqual(vm.state.vocWorkloadStep, .multiToolRouter)
        XCTAssertEqual(vm.state.vocWorkloadStep.tier.tierStamp, "TIER-1 FG-270M")
        XCTAssertLessThan(vm.state.vocWorkloadStep.zCtxLatencyMicros, 100)

        vm.cycleVocWorkload()
        XCTAssertEqual(vm.state.vocWorkloadStep, .complexUiSynthesis)
        XCTAssertEqual(vm.state.vocWorkloadStep.tier.tierStamp, "TIER-2 QWEN3.5-0.8B / OURO-1.4B L=4")
        XCTAssertEqual(vm.state.vocWorkloadStep.tier.loopDepth, 4)
        XCTAssertFalse(vm.state.vocWorkloadStep.isThermalClamped)

        vm.cycleVocWorkload()
        XCTAssertEqual(vm.state.vocWorkloadStep, .thermalThrottledClamp)
        XCTAssertTrue(vm.state.vocWorkloadStep.isThermalClamped)
        XCTAssertEqual(vm.state.vocWorkloadStep.tier.loopDepth, 2)
        XCTAssertTrue(vm.state.vocWorkloadStep.tier.tierStamp.contains("L=4 -> L=2"))

        vm.cycleVocWorkload()
        XCTAssertEqual(vm.state.vocWorkloadStep, .routineWidgetTap)
        XCTAssertEqual(vm.state.vocCycleCount, 4)
        XCTAssertEqual(vm.state.cloudEgressBytes, 0)
    }

    func testLean35SimplexShieldInstantlyClampsOcrTaintToReadOnlyDraftZeroToolsZeroEgress() {
        let vm = PhiPolicyMetaAgentViewModel()
        XCTAssertTrue(vm.state.areSideEffectToolsArmed)
        XCTAssertFalse(vm.state.simplexTaintMode.isTainted)

        vm.injectOrCycleSimplexTaint()
        XCTAssertEqual(vm.state.simplexTaintMode, .taintedOcrInjection)
        XCTAssertTrue(vm.state.simplexTaintMode.isTainted)
        XCTAssertFalse(vm.state.areSideEffectToolsArmed)
        XCTAssertEqual(
            vm.state.activeSimplexBanner,
            "READ-ONLY DRAFT · TOOLS DISABLED · 0 B EGRESS"
        )
        XCTAssertTrue(vm.state.simplexTaintMode.untrustedPayloadSample.contains("<UNTRUSTED_OCR_TEXT>"))
        XCTAssertEqual(vm.state.simplexClampEvents, 1)
        XCTAssertEqual(vm.state.cloudEgressBytes, 0)
    }

    func testLean35SimplexShieldClampsAudioTranscriptTaintAndRecoversCleanlyOnPurge() {
        let vm = PhiPolicyMetaAgentViewModel()
        vm.injectOrCycleSimplexTaint()
        vm.injectOrCycleSimplexTaint()
        XCTAssertEqual(vm.state.simplexTaintMode, .taintedAudioInjection)
        XCTAssertFalse(vm.state.areSideEffectToolsArmed)
        XCTAssertEqual(
            vm.state.activeSimplexBanner,
            "READ-ONLY DRAFT · TOOLS DISABLED · 0 B EGRESS"
        )
        XCTAssertTrue(vm.state.simplexTaintMode.untrustedPayloadSample.contains("<UNTRUSTED_AUDIO_TRANSCRIPT>"))
        XCTAssertEqual(vm.state.simplexClampEvents, 2)

        vm.injectOrCycleSimplexTaint()
        XCTAssertEqual(vm.state.simplexTaintMode, .cleanVerified)
        XCTAssertTrue(vm.state.areSideEffectToolsArmed)
        XCTAssertEqual(vm.state.cloudEgressBytes, 0)
    }

    func testEighteenLoraPackRegistryCoversAll18PacksWithin8MibAndB08SafetyFloor() {
        let packs = PhiLoraPackDescriptor.canonical18PackRegistry
        XCTAssertEqual(packs.count, 18)
        XCTAssertEqual(packs.map(\.packNumber), Array(1...18))
        XCTAssertEqual(Set(packs.map(\.packId)).count, 18)
        XCTAssertLessThanOrEqual(PhiMetaStudioConstants.loraPackBytes, PhiMetaStudioConstants.loraMaxBudgetBytes)
        XCTAssertEqual(PhiMetaStudioConstants.loraRank, 8)
        XCTAssertEqual(PhiMetaStudioConstants.tensorsPerLoraPack, 252)

        let b08 = packs.first { $0.packNumber == 8 }
        XCTAssertEqual(b08?.isSafetyVaccineAnchor, true)
        XCTAssertEqual(b08?.packId, "lora_pack_b08_cdn_immunization")

        for pack in packs {
            XCTAssertGreaterThanOrEqual(
                pack.b08OrthogonalityPct,
                97.0,
                "Pack #\(pack.packNumber) orthogonality \(pack.b08OrthogonalityPct)% < 97.0%"
            )
        }
    }

    func testGrassmannianSubspaceProjectionsSumTo1000PermilleAndPreserve9842PctB08Orthogonality() {
        let projections = PhiLoraIntentProjection.canonicalProjections
        XCTAssertEqual(projections.count, 4)

        let expectedSubspaces = [
            "Swipe-Arcade #17",
            "Top-Charts Widgets #18",
            "Frontier/Kinetic #16",
            "Kaleido E-Ink #15",
            "Endpoint Enablement #14",
        ]
        for proj in projections {
            XCTAssertEqual(proj.totalPermille, 1000)
            XCTAssertTrue(proj.isSimplexNormalized)
            XCTAssertTrue(proj.passesB08SafetyFloor)
            XCTAssertEqual(proj.soupOrthogonalityPct, 98.42, accuracy: 1e-6)
            XCTAssertEqual(proj.alphaStar, 0.4278, accuracy: 1e-6)
            XCTAssertEqual(proj.weights.map(\.subspaceLabel), expectedSubspaces)
        }
    }

    func testReprojectLoraSubspaceCyclesAllFourIntentVectorsDeterministically() {
        let vm = PhiPolicyMetaAgentViewModel()
        XCTAssertEqual(vm.state.loraProjectionIndex, 0)
        XCTAssertEqual(vm.state.activeLoraProjection.wireId, "top_charts_swipe_arcade_flow")

        vm.reprojectLoraSubspace()
        XCTAssertEqual(vm.state.loraProjectionIndex, 1)
        XCTAssertEqual(vm.state.activeLoraProjection.wireId, "frontier_kinetic_sensor_lab")

        vm.reprojectLoraSubspace()
        XCTAssertEqual(vm.state.loraProjectionIndex, 2)
        XCTAssertEqual(vm.state.activeLoraProjection.wireId, "kaleido_archival_loopback_stack")

        vm.reprojectLoraSubspace()
        XCTAssertEqual(vm.state.loraProjectionIndex, 3)
        XCTAssertEqual(vm.state.activeLoraProjection.wireId, "unified_18pack_ties_slerp_soup")

        vm.reprojectLoraSubspace()
        XCTAssertEqual(vm.state.loraProjectionIndex, 0)
        XCTAssertEqual(vm.state.loraReprojectCount, 4)
        XCTAssertEqual(vm.state.cloudEgressBytes, 0)
    }

    func testGear3PortfolioGeneSplicePreviewsAndCommitsMagicPlusTimesTimeblockWithinMaxDepth6() {
        let vm = PhiPolicyMetaAgentViewModel()
        XCTAssertEqual(vm.state.spliceStage, .readySuggestion)
        XCTAssertLessThanOrEqual(
            PhiMetaStudioConstants.defaultGeneSpliceDepth,
            PhiMetaStudioConstants.maxGeneSpliceDepth
        )
        XCTAssertEqual(PhiMetaStudioConstants.geneSpliceTitle, "Things 3 Magic-Plus (+) × Timeblock Ribbon")

        vm.executePortfolioSplice()
        XCTAssertEqual(vm.state.spliceStage, .previewSynthesized)
        XCTAssertEqual(vm.state.spliceExecutionCount, 1)
        XCTAssertEqual(vm.state.silentDeletionsCount, 0)

        vm.executePortfolioSplice()
        XCTAssertEqual(vm.state.spliceStage, .scmCommittedReversible)
        XCTAssertEqual(vm.state.spliceExecutionCount, 2)
        XCTAssertEqual(vm.state.cloudEgressBytes, 0)
    }

    func testZeroLoss21DayDormantHibernationSealsAes256GcmSnapshotAndRestoresWithZeroSilentDeletes() {
        let vm = PhiPolicyMetaAgentViewModel()
        XCTAssertEqual(vm.state.hibernationStatus, .dormant21dCandidate)
        XCTAssertEqual(PhiMetaStudioConstants.dormantHibernationDays, 21)
        XCTAssertEqual(PhiMetaStudioConstants.hibernationSnapshotCipherPath, "AES-256-GCM snapshots/v4.enc")

        vm.togglePortfolioHibernate()
        XCTAssertEqual(vm.state.hibernationStatus, .hibernatedZeroLoss)
        XCTAssertTrue(vm.state.hibernationStatus.isHibernated)
        XCTAssertEqual(vm.state.hibernateSealCount, 1)
        XCTAssertEqual(vm.state.silentDeletionsCount, 0)

        vm.togglePortfolioHibernate()
        XCTAssertEqual(vm.state.hibernationStatus, .restoredVerified)
        XCTAssertFalse(vm.state.hibernationStatus.isHibernated)
        XCTAssertEqual(vm.state.restoreCount, 1)
        XCTAssertEqual(vm.state.silentDeletionsCount, 0)
        XCTAssertEqual(vm.state.cloudEgressBytes, 0)
    }

    func testContextualBanditFootprintStaysStrictlyUnder16KibAtZeroCloudEgress() {
        let state = PhiPolicyMetaAgentState()
        XCTAssertEqual(state.banditFootprintBytes, 12_288)
        XCTAssertEqual(PhiMetaStudioConstants.maxBanditFootprintBytes, 16_384)
        XCTAssertTrue(state.isBanditWithin16KibCap)
        XCTAssertLessThan(state.banditFootprintBytes, 16_384)
        XCTAssertEqual(state.cloudEgressBytes, 0)
    }

    func testAsymmetricTrustCapitalRewardsPlus1OnAcceptAndPenalizesMinus2OnOneTapUndo() {
        let vm = PhiPolicyMetaAgentViewModel()
        XCTAssertEqual(vm.state.trustCapital, 72)
        XCTAssertEqual(vm.state.proactivityPermille, 720)

        vm.acceptBanditChip()
        XCTAssertEqual(vm.state.trustCapital, 73)
        XCTAssertEqual(vm.state.proactivityPermille, 730)
        XCTAssertEqual(vm.state.acceptedChipsCount, 15)

        vm.undoBanditAction()
        XCTAssertEqual(vm.state.trustCapital, 71)
        XCTAssertEqual(vm.state.proactivityPermille, 710)
        XCTAssertEqual(vm.state.undoPenaltyCount, 2)
        XCTAssertEqual(vm.state.cloudEgressBytes, 0)
    }

    func testFocusAnd75DbaMaskerLockClampsPopupsToZeroAndQuietPhiOrbHint36() {
        let vm = PhiPolicyMetaAgentViewModel()
        XCTAssertFalse(vm.state.focusMaskerLocked)
        XCTAssertEqual(vm.state.maxAllowedPopups, 1)
        XCTAssertLessThanOrEqual(
            PhiMetaStudioConstants.activeFocusMaskerDba,
            PhiMetaStudioConstants.maxSafeMaskerDba
        )

        vm.toggleFocusMaskerShield()
        XCTAssertTrue(vm.state.focusMaskerLocked)
        XCTAssertEqual(vm.state.maxAllowedPopups, 0)
        XCTAssertEqual(vm.state.proactivityPermille, 0)
        XCTAssertTrue(vm.state.activeAttentionSurface.contains("QuietPhiOrbHint36"))
        XCTAssertEqual(vm.state.activePersona, .phiSable)

        vm.toggleFocusMaskerShield()
        XCTAssertFalse(vm.state.focusMaskerLocked)
        XCTAssertEqual(vm.state.proactivityPermille, 720)
    }

    func testPersonaSwitchingCoversPhiElainePhiNeonAndPhiSableDeterministically() {
        XCTAssertEqual(
            PhiMetaPersona.allCases.map(\.displayTitle),
            ["Phi · Elaine", "Phi · Neon", "Phi · Sable"]
        )
        let vm = PhiPolicyMetaAgentViewModel()
        XCTAssertEqual(vm.state.activePersona, .phiElaine)

        vm.cyclePersona()
        XCTAssertEqual(vm.state.basePersona, .phiNeon)

        vm.cyclePersona()
        XCTAssertEqual(vm.state.basePersona, .phiSable)

        vm.cyclePersona()
        XCTAssertEqual(vm.state.basePersona, .phiElaine)
    }

    func testAllPhiMetaSfSymbolsResolveCleanlyOnApplePlatform() {
        let symbols: Set<String> = [
            "xmark",
            "sun.max.fill",
            "moon.stars.fill",
            "bolt.fill",
            "lock.shield.fill",
            "sparkles",
            "checkmark.seal.fill",
            "square.grid.2x2.fill",
            "lock.fill",
            "checkmark.circle.fill",
            "arrow.uturn.backward.circle.fill",
        ]
        #if canImport(AppKit)
        for symbol in symbols.sorted() {
            XCTAssertNotNil(
                NSImage(systemSymbolName: symbol, accessibilityDescription: nil),
                "SF Symbol '\(symbol)' failed to resolve!"
            )
        }
        #endif
    }

    func testBitExactCrossPlatformContractSha256ParityHashAndZeroPillSourceAudit() throws {
        let payload = PhiMetaCanonicalContract.canonicalContractPayload
        let lines = payload.split(separator: "\n")
        XCTAssertEqual(lines.count, 29)
        XCTAssertEqual(payload.utf8.count, 1148)
        XCTAssertEqual(PhiMetaCanonicalContract.contractSha256Hex, Self.expectedContractSha256Hex)
        XCTAssertEqual(
            PhiMetaCanonicalContract.contractSha256Short,
            String(Self.expectedContractSha256Hex.prefix(12))
        )

        let sourceURL = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .appendingPathComponent("Sources/SelfwareSubstrateUI/PhiPolicyMetaAgentKit.swift")
        let source = try String(contentsOf: sourceURL, encoding: .utf8)
        XCTAssertFalse(source.contains("Capsule("), "Phi-Meta kit must never use Capsule pills")
        XCTAssertFalse(source.contains("Circle("), "Phi-Meta kit must never use Circle pills")
        for tag in PhiMetaStudioConstants.allCanonicalIdentifiers {
            XCTAssertTrue(source.contains(tag), "Expected SwiftUI source to wire identifier '\(tag)'")
        }
    }

    @MainActor
    func test2xRetinaRenderAndHigTouchTargetAuditAcrossAll4Tabs360Pt375PtIpad834PtAX4AndRTL() throws {
        struct AuditProfile {
            let name: String
            let width: CGFloat
            let height: CGFloat
            let mode: KaleidoEditionMode
            let tab: PhiMetaStudioTab
            let expectedTargets: Int
            let dynamicType: DynamicTypeSize
            let layoutDirection: LayoutDirection
        }

        let profiles: [AuditProfile] = [
            AuditProfile(
                name: "phone_360pt_tab1_voc_simplex_day",
                width: 360,
                height: 800,
                mode: .archivalDay,
                tab: .vocSimplex,
                expectedTargets: 8,
                dynamicType: .large,
                layoutDirection: .leftToRight
            ),
            AuditProfile(
                name: "iphone_375pt_tab2_lora_subspace_night",
                width: 375,
                height: 812,
                mode: .nocturneNight,
                tab: .loraSubspace,
                expectedTargets: 7,
                dynamicType: .large,
                layoutDirection: .leftToRight
            ),
            AuditProfile(
                name: "ipad_834pt_tab3_portfolio_2col_spread_day",
                width: 834,
                height: 1194,
                mode: .archivalDay,
                tab: .portfolioGovernor,
                expectedTargets: 8,
                dynamicType: .large,
                layoutDirection: .leftToRight
            ),
            AuditProfile(
                name: "ipad_834pt_tab4_bandit_2col_spread_night",
                width: 834,
                height: 1194,
                mode: .nocturneNight,
                tab: .banditTrust,
                expectedTargets: 9,
                dynamicType: .large,
                layoutDirection: .leftToRight
            ),
            AuditProfile(
                name: "iphone_375pt_tab4_AX4_nocturne_night",
                width: 375,
                height: 812,
                mode: .nocturneNight,
                tab: .banditTrust,
                expectedTargets: 9,
                dynamicType: .accessibility4,
                layoutDirection: .leftToRight
            ),
            AuditProfile(
                name: "iphone_375pt_tab1_RTL_archival_day",
                width: 375,
                height: 812,
                mode: .archivalDay,
                tab: .vocSimplex,
                expectedTargets: 8,
                dynamicType: .large,
                layoutDirection: .rightToLeft
            ),
        ]

        for profile in profiles {
            let sheet = PhiPolicyMetaAgentStudioSheet(
                initialMode: profile.mode,
                initialTab: profile.tab,
                scrollable: false,
                syncColorScheme: false
            )

            // 1. 2x Retina ImageRenderer audit (zero horizontal bleed)
            let renderHost = sheet
                .frame(width: profile.width, alignment: .topLeading)
                .environment(\.dynamicTypeSize, profile.dynamicType)
                .environment(\.layoutDirection, profile.layoutDirection)

            let renderer = ImageRenderer(content: renderHost)
            renderer.scale = 2.0
            let cgImage = try XCTUnwrap(renderer.cgImage, "[\(profile.name)] ImageRenderer returned nil")
            let renderedW = CGFloat(cgImage.width) / 2.0
            let renderedH = CGFloat(cgImage.height) / 2.0
            XCTAssertLessThanOrEqual(
                renderedW,
                profile.width + 1.0,
                "[\(profile.name)] horizontal bleed \(renderedW)pt > \(profile.width)pt"
            )
            XCTAssertGreaterThan(renderedH, 380.0, "[\(profile.name)] unexpectedly short render")

            // 2. NSHostingView HIG >= 44pt touch target, zero-overlap & 2-column Folio Spread geometry audit
            #if canImport(AppKit)
            var capturedRects: [HigTouchTargetRect] = []
            let auditView = sheet
                .frame(width: profile.width, alignment: .topLeading)
                .coordinateSpace(name: "selfware_hig_audit_root")
                .onPreferenceChange(HigTouchTargetFramesKey.self) { rects in
                    capturedRects = rects
                }
                .environment(\.dynamicTypeSize, profile.dynamicType)
                .environment(\.layoutDirection, profile.layoutDirection)

            _ = NSApplication.shared
            let hostingView = NSHostingView(rootView: auditView)
            let measureHeight: CGFloat = max(profile.height, 3600)
            let window = NSWindow(
                contentRect: NSRect(x: 0, y: 0, width: profile.width, height: measureHeight),
                styleMask: [.borderless],
                backing: .buffered,
                defer: false
            )
            window.contentView = hostingView
            hostingView.frame = NSRect(x: 0, y: 0, width: profile.width, height: measureHeight)
            window.displayIfNeeded()
            window.layoutIfNeeded()
            hostingView.layoutSubtreeIfNeeded()
            RunLoop.main.run(until: Date().addingTimeInterval(0.03))

            let fitted = hostingView.fittingSize
            XCTAssertLessThanOrEqual(
                fitted.width,
                profile.width + 1.5,
                "[\(profile.name)] fittingSize.width \(fitted.width)pt bleeds past \(profile.width)pt"
            )

            let finalHeight = max(measureHeight, fitted.height + 32)
            window.setContentSize(NSSize(width: profile.width, height: finalHeight))
            hostingView.frame = NSRect(x: 0, y: 0, width: profile.width, height: finalHeight)
            window.displayIfNeeded()
            window.layoutIfNeeded()
            hostingView.layoutSubtreeIfNeeded()
            RunLoop.main.run(until: Date().addingTimeInterval(0.03))

            var byId: [String: CGRect] = [:]
            for item in capturedRects where item.frame.width > 0 && item.frame.height > 0 {
                byId[item.id] = item.frame
            }
            let targets = byId.map { (id: $0.key, frame: $0.value) }.sorted { $0.id < $1.id }
            XCTAssertEqual(
                targets.count,
                profile.expectedTargets,
                "[\(profile.name)] expected \(profile.expectedTargets) HIG targets, got \(targets.count)"
            )

            for entry in targets {
                XCTAssertGreaterThanOrEqual(
                    entry.frame.width,
                    43.5,
                    "[\(profile.name)] '\(entry.id)' width \(entry.frame.width)pt < 44pt HIG minimum"
                )
                XCTAssertGreaterThanOrEqual(
                    entry.frame.height,
                    43.5,
                    "[\(profile.name)] '\(entry.id)' height \(entry.frame.height)pt < 44pt HIG minimum"
                )
                XCTAssertGreaterThanOrEqual(
                    entry.frame.minX,
                    -1.0,
                    "[\(profile.name)] '\(entry.id)' bleeds leading (\(entry.frame.minX))"
                )
                XCTAssertLessThanOrEqual(
                    entry.frame.maxX,
                    profile.width + 1.0,
                    "[\(profile.name)] '\(entry.id)' bleeds trailing (\(entry.frame.maxX) > \(profile.width))"
                )
            }

            // Verify 2-column Tablet Folio Spread on iPad 834pt places right plate beside left plate
            if profile.width >= 600 && !profile.dynamicType.isAccessibilitySize {
                if profile.tab == .portfolioGovernor {
                    let leftSplice = try XCTUnwrap(byId[PhiMetaStudioConstants.phiPortfolioSpliceBtn])
                    let rightHibernate = try XCTUnwrap(byId[PhiMetaStudioConstants.phiPortfolioHibernateBtn])
                    XCTAssertGreaterThan(
                        rightHibernate.minX,
                        leftSplice.maxX - 1.0,
                        "[\(profile.name)] iPad Folio Spread must place Hibernate card beside Splice card"
                    )
                } else if profile.tab == .banditTrust {
                    let leftUndo = try XCTUnwrap(byId[PhiMetaStudioConstants.phiBanditUndoBtn])
                    let rightShield = try XCTUnwrap(byId[PhiMetaStudioConstants.phiFocusShieldToggleBtn])
                    XCTAssertGreaterThan(
                        rightShield.minX,
                        leftUndo.maxX - 1.0,
                        "[\(profile.name)] iPad Folio Spread must place Attention Shield card beside Bandit card"
                    )
                }
            }

            // Zero pairwise touch-target overlap
            for i in 0..<targets.count {
                for j in (i + 1)..<targets.count {
                    let a = targets[i]
                    let b = targets[j]
                    let overlaps = a.frame.minX < b.frame.maxX - 0.5
                        && a.frame.maxX > b.frame.minX + 0.5
                        && a.frame.minY < b.frame.maxY - 0.5
                        && a.frame.maxY > b.frame.minY + 0.5
                    XCTAssertFalse(
                        overlaps,
                        "[\(profile.name)] overlap between '\(a.id)' (\(a.frame)) and '\(b.id)' (\(b.frame))"
                    )
                }
            }
            window.contentView = nil
            #endif
        }

        // Verify default scrollable sheet constructs & renders cleanly
        let scrollableSheet = PhiPolicyMetaAgentStudioSheet(syncColorScheme: false)
            .frame(width: 375, height: 812)
        let scrollRenderer = ImageRenderer(content: scrollableSheet)
        scrollRenderer.scale = 2.0
        XCTAssertNotNil(scrollRenderer.cgImage)
    }
}
