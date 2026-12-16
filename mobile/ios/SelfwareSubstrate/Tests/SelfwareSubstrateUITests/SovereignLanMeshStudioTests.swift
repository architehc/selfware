import CoreGraphics
import Foundation
@testable import SelfwareCoreBridge
@testable import SelfwareSubstrateUI
import SwiftUI
import XCTest

#if canImport(AppKit)
import AppKit
#endif

// MARK: - Sovereign LAN P2P Mesh & Cross-Device Micro-Apps Studio XCTest Suite

final class SovereignLanMeshStudioTests: XCTestCase {

    /// Bit-exact SHA-256 parity digest shared 1:1 with Android `SovereignLanMeshStudioUnitTest`.
    private static let expectedContractSha256Hex =
        "7da480fb13ed83cb22d737dc5e9bfe216e3348e640369943e62c2de311fe9fcb"

    func test01CanonicalConstantsAnd22SharedIdentifiersAreCompleteUniqueAndSharpEdged() {
        let ids = SovereignLanMeshConstants.allCanonicalIdentifiers
        XCTAssertEqual(ids.count, 22)
        XCTAssertEqual(Set(ids).count, 22)
        XCTAssertEqual(SovereignLanMeshConstants.plateCornerRadiusPt, 0)
        XCTAssertEqual(SovereignLanMeshConstants.stampCornerRadiusPt, 2)
        XCTAssertLessThanOrEqual(SovereignLanMeshConstants.maxAllowedCornerRadiusPt, 2)
        XCTAssertEqual(SovereignLanMeshConstants.frameBorderWidthPt, 1)
        XCTAssertEqual(SovereignLanMeshConstants.letterpressShadowOffsetPt, 2)
        XCTAssertEqual(SovereignLanMeshConstants.wanEgressBytes, 0)
        XCTAssertEqual(SovereignLanMeshConstants.cloudEgressBytes, 0)

        let requiredTags = [
            "sovereign_lan_mesh_studio_sheet",
            "sovereign_lan_mesh_scroll_view",
            "mesh_studio_close_btn",
            "mesh_studio_day_night_toggle",
            "mesh_tab_pq_pairing",
            "mesh_tab_airlock_drop",
            "mesh_tab_duo_crdt",
            "mesh_tab_silicon_booster",
            "mesh_btn_simulate_wan_block",
            "mesh_btn_accept_sanitized_drop",
            "mesh_btn_burn_drop",
            "mesh_btn_merge_crdt_delta",
            "mesh_btn_simulate_wifi_drop",
            "open_sovereign_lan_mesh_studio",
        ]
        for tag in requiredTags {
            XCTAssertTrue(ids.contains(tag), "Missing required canonical identifier '\(tag)'")
        }
    }

    func test02ArchivalDayPaletteF4efe4Paper141311InkExceedsWcagAaa17To1PlateContrast() {
        let day = SovereignLanMeshPalette.resolve(.archivalDay, subPlate: .florentineLetterpress)
        XCTAssertEqual(day.canvasHex, "#F4EFE4")
        XCTAssertEqual(day.plateHex, "#FAF7F0")
        XCTAssertEqual(day.primaryInkHex, "#141311")
        XCTAssertEqual(day.alertInkHex, "#8C1D15")
        XCTAssertEqual(day.archivalContrastBadge, "17.06:1 AAA")
        XCTAssertGreaterThanOrEqual(day.primaryOnPlateContrast, 17.06)
        XCTAssertGreaterThanOrEqual(day.primaryOnCanvasContrast, 16.0)
        XCTAssertGreaterThanOrEqual(day.alertOnPlateContrast, 7.0)
        XCTAssertGreaterThanOrEqual(day.alertOnWellContrast, 7.0)
        XCTAssertGreaterThanOrEqual(day.alertStampContrast, 7.0)
        XCTAssertGreaterThanOrEqual(day.minimumTextContrastRatio, 7.0)
        XCTAssertTrue(day.isWcagAaaCompliant)
    }

    func test03NocturneNightPalette101210SlateEce6d8InkD6a84fBrassSealPasses1410To1Aaa() {
        let night = SovereignLanMeshPalette.resolve(.nocturneNight, subPlate: .florentineLetterpress)
        XCTAssertEqual(night.canvasHex, "#101210")
        XCTAssertEqual(night.plateHex, "#171A17")
        XCTAssertEqual(night.primaryInkHex, "#ECE6D8")
        XCTAssertEqual(night.brassSealHex, "#D6A84F")
        XCTAssertEqual(night.alertInkHex, "#F29B88")
        XCTAssertEqual(night.archivalContrastBadge, "14.10:1 AAA")
        XCTAssertGreaterThanOrEqual(night.primaryOnPlateContrast, 14.09)
        XCTAssertGreaterThanOrEqual(night.primaryOnCanvasContrast, 15.0)
        XCTAssertGreaterThanOrEqual(night.brassOnPlateContrast, 7.0)
        XCTAssertGreaterThanOrEqual(night.alertOnPlateContrast, 7.0)
        XCTAssertGreaterThanOrEqual(night.minimumTextContrastRatio, 7.0)
        XCTAssertTrue(night.isWcagAaaCompliant)
    }

    func test04DayNightToggleFlipsCleanlyWithHighLuminanceDeltaAndZeroEgress() {
        let vm = SovereignLanMeshViewModel()
        XCTAssertEqual(vm.state.editionMode, .archivalDay)
        XCTAssertEqual(vm.palette.canvasHex, "#F4EFE4")
        let dayLum = vm.palette.base.canvasRelativeLuminance

        vm.toggleEditionMode()
        XCTAssertEqual(vm.state.editionMode, .nocturneNight)
        XCTAssertEqual(vm.palette.canvasHex, "#101210")
        XCTAssertEqual(vm.palette.brassSealHex, "#D6A84F")
        let nightLum = vm.palette.base.canvasRelativeLuminance
        XCTAssertGreaterThanOrEqual(abs(dayLum - nightLum), 0.72)
        XCTAssertEqual(vm.state.wanEgressBytes, 0)
        XCTAssertEqual(vm.state.cloudEgressBytes, 0)

        vm.toggleEditionMode()
        XCTAssertEqual(vm.state.editionMode, .archivalDay)
    }

    func test05FourTabNavigationSwitchesAcrossAllFourMeshStudiosWithZeroWanEgress() {
        let vm = SovereignLanMeshViewModel()
        XCTAssertEqual(vm.state.selectedTab, .pqPairing)
        XCTAssertEqual(SovereignLanMeshTab.allCases.count, 4)

        for tab in SovereignLanMeshTab.allCases {
            vm.selectTab(tab)
            XCTAssertEqual(vm.state.selectedTab, tab)
            XCTAssertEqual(vm.state.wanEgressBytes, 0)
            XCTAssertEqual(vm.state.cloudEgressBytes, 0)
        }
    }

    func test06TabIPqMutualPairingMlKem768MlDsa65PeersAnd6WordHorologicalSasSeal() {
        XCTAssertEqual(SovereignLanMeshConstants.pqAttestationSuite, "ML-KEM-768 + ML-DSA-65")
        XCTAssertEqual(SovereignLanMeshConstants.phonePeerLanIp, "192.168.12.14")
        XCTAssertEqual(SovereignLanMeshConstants.tabletPeerLanIp, "192.168.12.21")
        XCTAssertEqual(SovereignLanMeshConstants.zeroWanEgressBadge, "0 B WAN EGRESS")
        XCTAssertEqual(SovereignLanMeshConstants.horologicalSasWords.count, 6)
        XCTAssertEqual(Set(SovereignLanMeshConstants.horologicalSasWords).count, 6)
        XCTAssertEqual(
            SovereignLanMeshConstants.horologicalSasPhrase,
            "ASTROLABE · VELLUM · CHRONO · BRASS · PINION · QUARTZ"
        )
    }

    func test07SimulateWanBlockClampsPublicWan8888FailClosedWithZeroBytesEgress() {
        let vm = SovereignLanMeshViewModel()
        XCTAssertEqual(vm.state.wanGuardVerdict, .rfc1918ArmedIdle)
        XCTAssertEqual(vm.state.wanBlockedAttemptsCount, 0)

        vm.simulateWanBlock()
        XCTAssertEqual(vm.state.wanGuardVerdict, .publicWanClampedFailClosed)
        XCTAssertTrue(vm.state.wanGuardVerdict.isWanBlockedAlert)
        XCTAssertEqual(vm.state.wanGuardVerdict.testedEndpoint, "8.8.8.8")
        XCTAssertEqual(
            vm.state.wanGuardVerdict.verdictStamp,
            "DENIED · PUBLIC WAN FORBIDDEN · 0 B EGRESS"
        )
        XCTAssertEqual(vm.state.wanBlockedAttemptsCount, 1)
        XCTAssertEqual(vm.state.wanEgressBytes, 0)
        XCTAssertEqual(vm.state.cloudEgressBytes, 0)
    }

    func test08RepeatedWanProbesIncrementBlockCounterAndResetCleanlyWithoutLeakingBytes() {
        let vm = SovereignLanMeshViewModel()
        vm.simulateWanBlock()
        vm.simulateWanBlock()
        XCTAssertEqual(vm.state.wanBlockedAttemptsCount, 2)
        XCTAssertEqual(vm.state.wanEgressBytes, 0)

        vm.resetWanGuard()
        XCTAssertEqual(vm.state.wanGuardVerdict, .rfc1918ArmedIdle)
        XCTAssertEqual(vm.state.wanBlockedAttemptsCount, 2)
        XCTAssertEqual(vm.state.wanEgressBytes, 0)
    }

    func test09TabIIAirlockDropStartsInUntrustedPeerPayloadSimplexQuarantineWithToolsDisarmed() {
        let state = SovereignLanMeshState()
        XCTAssertEqual(state.airlockDropStatus, .quarantinedPending)
        XCTAssertTrue(state.airlockDropStatus.isQuarantined)
        XCTAssertEqual(state.airlockDropStatus.statusBanner, "READ-ONLY PREVIEW · TOOLS DISARMED")
        XCTAssertFalse(state.areDropToolsArmed)
        XCTAssertTrue(
            SovereignLanMeshConstants.quarantinedRawEnvelopeSample.contains(
                "<UNTRUSTED_LAN_PEER_PAYLOAD>"
            )
        )
        XCTAssertTrue(
            SovereignLanMeshConstants.quarantinedRawEnvelopeSample.contains(
                "</UNTRUSTED_LAN_PEER_PAYLOAD>"
            )
        )
    }

    func test10AcceptSanitizedDropStripsExecutableDirectivesAndKeepsToolsDisarmed() {
        let vm = SovereignLanMeshViewModel()
        vm.acceptSanitizedDrop()
        XCTAssertEqual(vm.state.airlockDropStatus, .sanitizedAccepted)
        XCTAssertFalse(vm.state.airlockDropStatus.isQuarantined)
        XCTAssertFalse(vm.state.areDropToolsArmed)
        XCTAssertEqual(vm.state.acceptedSanitizedDropsCount, 1)
        XCTAssertFalse(vm.state.airlockDropStatus.clipboardPreview.contains("tool_call"))
        XCTAssertEqual(vm.state.wanEgressBytes, 0)
    }

    func test11BurnQuarantinedDropZeroizesClipboardAndQuarantineBuffer() {
        let vm = SovereignLanMeshViewModel()
        vm.burnQuarantinedDrop()
        XCTAssertEqual(vm.state.airlockDropStatus, .cryptoBurned)
        XCTAssertFalse(vm.state.airlockDropStatus.isQuarantined)
        XCTAssertFalse(vm.state.areDropToolsArmed)
        XCTAssertEqual(vm.state.burnedDropsCount, 1)
        XCTAssertTrue(vm.state.airlockDropStatus.clipboardPreview.contains("EMPTY (0 B)"))
        XCTAssertEqual(vm.state.wanEgressBytes, 0)

        vm.stageFreshPeerDrop()
        XCTAssertEqual(vm.state.airlockDropStatus, .quarantinedPending)
    }

    func test12TabIIIDuoFolioTopologyAndL3BurnableZeroByteReplicationBoundary() {
        let state = SovereignLanMeshState()
        XCTAssertEqual(
            SovereignLanMeshConstants.duoFolioTopologyLabel,
            "Phone 1-Thumb Palette <-> 13\" Folio Canvas"
        )
        XCTAssertEqual(
            SovereignLanMeshConstants.l3BurnableBadge,
            "L3_BURNABLE NON-REPLICATED (0 B)"
        )
        XCTAssertEqual(
            SovereignLanMeshConstants.layoutLockBadge,
            "LayoutLock PROTECTED"
        )
        XCTAssertEqual(state.l3BurnableReplicatedBytes, 0)
        XCTAssertTrue(state.layoutLockProtected)

        let burnableItems = state.crdtItems.filter { $0.sensitivityTier == "L3_BURNABLE" }
        XCTAssertEqual(burnableItems.count, 1)
        XCTAssertFalse(burnableItems[0].isReplicatedOverLan)
    }

    func test13FamilyCrdtHlcTimestampStartsAtCanonical1765865400004AndMergesConflictFree() {
        let vm = SovereignLanMeshViewModel()
        XCTAssertEqual(vm.state.activeHlcTimestamp, "HLC t=1765865400.004")
        XCTAssertEqual(vm.state.replicatedCrdtItemCount, 3)
        XCTAssertEqual(vm.state.checkedFamilyItemCount, 2)
        XCTAssertEqual(vm.state.crdtMergedDeltaCount, 0)

        vm.mergeCrdtDelta()
        XCTAssertEqual(vm.state.activeHlcTimestamp, "HLC t=1765865400.005")
        XCTAssertEqual(vm.state.crdtMergedDeltaCount, 1)
        XCTAssertEqual(vm.state.checkedFamilyItemCount, 3)
        XCTAssertEqual(vm.state.l3BurnableReplicatedBytes, 0)
        XCTAssertTrue(vm.state.layoutLockProtected)
        XCTAssertEqual(vm.state.wanEgressBytes, 0)

        let l3 = vm.state.crdtItems.first { $0.sensitivityTier == "L3_BURNABLE" }
        XCTAssertEqual(l3?.isReplicatedOverLan, false)
        XCTAssertEqual(l3?.isChecked, false)
    }

    func test14RepeatedCrdtDeltaMergesAdvanceHlcMonotonically() {
        let vm = SovereignLanMeshViewModel()
        vm.mergeCrdtDelta()
        vm.mergeCrdtDelta()
        vm.mergeCrdtDelta()
        XCTAssertEqual(vm.state.activeHlcTimestamp, "HLC t=1765865400.007")
        XCTAssertEqual(vm.state.crdtMergedDeltaCount, 3)
        XCTAssertEqual(vm.state.l3BurnableReplicatedBytes, 0)
    }

    func test15TabIVPairedSiliconBoosterShowsDg5Ouro14BL4ThroughputAndSwpassV1() {
        let state = SovereignLanMeshState()
        XCTAssertEqual(SovereignLanMeshConstants.boosterDeviceCode, "dg5")
        XCTAssertEqual(SovereignLanMeshConstants.boosterOffloadModel, "Ouro-1.4B L=4")
        XCTAssertEqual(SovereignLanMeshConstants.boosterToksUpgrade, "9.4 -> 39.8 tok/s")
        XCTAssertEqual(SovereignLanMeshConstants.boosterLocalBaselineToks, 9.4, accuracy: 1e-6)
        XCTAssertEqual(SovereignLanMeshConstants.boosterPairedLanToks, 39.8, accuracy: 1e-6)
        XCTAssertEqual(SovereignLanMeshConstants.boosterKvQuantSpec, "DH2 gsq_q4_0")
        XCTAssertEqual(SovereignLanMeshConstants.boosterPassportSpec, "swpass-v1")
        XCTAssertEqual(state.siliconLinkMode, .pairedBoosterActive)
        XCTAssertFalse(state.siliconLinkMode.isLocalFallbackActive)
    }

    func test16SimulateWifiDropEngages42MsUnder150MsZeroLossLocalFallbackToFunctionGemmaSafeSoup() {
        let vm = SovereignLanMeshViewModel()
        XCTAssertTrue(vm.state.isFallbackWithin150MsSla)
        XCTAssertEqual(SovereignLanMeshConstants.measuredFallbackMs, 42)
        XCTAssertEqual(SovereignLanMeshConstants.fallbackCeilingMs, 150)
        XCTAssertLessThan(
            SovereignLanMeshConstants.measuredFallbackMs,
            SovereignLanMeshConstants.fallbackCeilingMs
        )

        vm.simulateWifiDrop()
        XCTAssertEqual(vm.state.siliconLinkMode, .localFallbackEngaged)
        XCTAssertTrue(vm.state.siliconLinkMode.isLocalFallbackActive)
        XCTAssertEqual(
            vm.state.siliconLinkMode.activeEngineLabel,
            "FunctionGemma-270M + 21-LoRA Safe-Soup"
        )
        XCTAssertEqual(vm.state.siliconLinkMode.measuredSwitchLatencyMs, 42)
        XCTAssertEqual(vm.state.droppedTokensOnFallback, 0)
        XCTAssertEqual(vm.state.wifiDropFallbackCount, 1)
        XCTAssertEqual(vm.state.wanEgressBytes, 0)
    }

    func test17SecondWifiDropToggleReconnectsPairedMlKem768SiliconBoosterCleanly() {
        let vm = SovereignLanMeshViewModel()
        vm.simulateWifiDrop()
        XCTAssertTrue(vm.state.siliconLinkMode.isLocalFallbackActive)

        vm.simulateWifiDrop()
        XCTAssertEqual(vm.state.siliconLinkMode, .pairedBoosterActive)
        XCTAssertFalse(vm.state.siliconLinkMode.isLocalFallbackActive)
        XCTAssertEqual(vm.state.wifiDropFallbackCount, 1)
        XCTAssertEqual(vm.state.droppedTokensOnFallback, 0)
    }

    func test18HorologicalObservatorySubPlatePassesWcagAaaInDayAndNight() {
        let obsDay = SovereignLanMeshPalette.resolve(.archivalDay, subPlate: .horologicalObservatory)
        let obsNight = SovereignLanMeshPalette.resolve(.nocturneNight, subPlate: .horologicalObservatory)
        XCTAssertTrue(obsDay.isWcagAaaCompliant)
        XCTAssertGreaterThanOrEqual(obsDay.minimumTextContrastRatio, 7.0)
        XCTAssertTrue(obsNight.isWcagAaaCompliant)
        XCTAssertGreaterThanOrEqual(obsNight.minimumTextContrastRatio, 7.0)
    }

    func test19SubstrateModalSheetWiringLaunchEnvironmentAndIpadPageSheetSizing() {
        XCTAssertEqual(
            SubstrateModalSheet.fromLaunchEnvironment(["SELFWARE_SIM_SHEET": "sovereign_lan_mesh"]),
            .sovereignLanMesh
        )
        XCTAssertEqual(
            SubstrateModalSheet.fromLaunchEnvironment(["SELFWARE_SIM_SHEET": "open_sovereign_lan_mesh_studio"]),
            .sovereignLanMesh
        )
        XCTAssertEqual(
            SubstrateModalSheet.fromLaunchEnvironment(["SELFWARE_SIM_SHEET": "sovereign_lan_mesh_night"]),
            .sovereignLanMeshNight
        )
        XCTAssertTrue(SubstrateModalSheet.sovereignLanMesh.usesAdaptivePageSheetSizing)
        XCTAssertTrue(SubstrateModalSheet.sovereignLanMeshNight.usesAdaptivePageSheetSizing)
        XCTAssertEqual(SubstrateModalSheet.sovereignLanMesh.studioBadgeLabel, "0\u{00A0}B WAN")
    }

    func test20AllSovereignLanMeshSfSymbolsResolveCleanlyOnApplePlatform() {
        let symbols: Set<String> = [
            "xmark",
            "sun.max.fill",
            "moon.stars.fill",
            "lock.fill",
            "checkmark.circle.fill",
            "flame.fill",
            "square.grid.2x2.fill",
            "bolt.fill",
            "checkmark.seal.fill",
            "point.3.connected.trianglepath.dotted",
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

    func test21BitExactCrossPlatformContractSha256ParityHashAndZeroPillSourceAudit() throws {
        let payload = SovereignLanMeshCanonicalContract.canonicalContractPayload
        let lines = payload.split(separator: "\n")
        XCTAssertEqual(lines.count, 33)
        XCTAssertEqual(payload.utf8.count, 1147)
        XCTAssertEqual(SovereignLanMeshCanonicalContract.contractSha256Hex, Self.expectedContractSha256Hex)
        XCTAssertEqual(
            SovereignLanMeshCanonicalContract.contractSha256Short,
            String(Self.expectedContractSha256Hex.prefix(12))
        )

        let sourceURL = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .appendingPathComponent("Sources/SelfwareSubstrateUI/SovereignLanMeshStudioKit.swift")
        let source = try String(contentsOf: sourceURL, encoding: .utf8)
        XCTAssertFalse(source.contains("Capsule("), "LAN Mesh kit must never use Capsule pills")
        XCTAssertFalse(source.contains("Circle("), "LAN Mesh kit must never use Circle pills")
        for tag in SovereignLanMeshConstants.allCanonicalIdentifiers {
            XCTAssertTrue(source.contains("\"\(tag)\""), "Expected SwiftUI source to wire identifier '\(tag)'")
        }
    }

    @MainActor
    func test22RetinaRenderHigTouchTargetsAndIpad2ColumnFolioSpreadAcrossAll4TabsAX4AndRTL() throws {
        struct AuditProfile {
            let name: String
            let width: CGFloat
            let height: CGFloat
            let mode: KaleidoEditionMode
            let tab: SovereignLanMeshTab
            let expectedTargets: Int
            let leftPlateId: String
            let rightPlateId: String
            let dynamicType: DynamicTypeSize
            let layoutDirection: LayoutDirection
        }

        let profiles: [AuditProfile] = [
            AuditProfile(
                name: "phone_360pt_tab1_pq_pairing_day",
                width: 360,
                height: 800,
                mode: .archivalDay,
                tab: .pqPairing,
                expectedTargets: 7,
                leftPlateId: SovereignLanMeshConstants.meshPqAttestationCard,
                rightPlateId: SovereignLanMeshConstants.meshWanEgressGuardCard,
                dynamicType: .large,
                layoutDirection: .leftToRight
            ),
            AuditProfile(
                name: "iphone_375pt_tab2_airlock_drop_night",
                width: 375,
                height: 812,
                mode: .nocturneNight,
                tab: .airlockDrop,
                expectedTargets: 8,
                leftPlateId: SovereignLanMeshConstants.meshAirlockQuarantineCard,
                rightPlateId: SovereignLanMeshConstants.meshUniversalClipboardLedgerCard,
                dynamicType: .large,
                layoutDirection: .leftToRight
            ),
            AuditProfile(
                name: "ipad_680pt_page_sheet_tab1_pq_2col_day",
                width: 680,
                height: 1024,
                mode: .archivalDay,
                tab: .pqPairing,
                expectedTargets: 7,
                leftPlateId: SovereignLanMeshConstants.meshPqAttestationCard,
                rightPlateId: SovereignLanMeshConstants.meshWanEgressGuardCard,
                dynamicType: .large,
                layoutDirection: .leftToRight
            ),
            AuditProfile(
                name: "ipad_834pt_tab3_duo_crdt_2col_day",
                width: 834,
                height: 1194,
                mode: .archivalDay,
                tab: .duoCrdt,
                expectedTargets: 7,
                leftPlateId: SovereignLanMeshConstants.meshDuoFolioCompanionCard,
                rightPlateId: SovereignLanMeshConstants.meshFamilyCrdtBoardCard,
                dynamicType: .large,
                layoutDirection: .leftToRight
            ),
            AuditProfile(
                name: "ipad_834pt_tab4_silicon_booster_2col_night",
                width: 834,
                height: 1194,
                mode: .nocturneNight,
                tab: .siliconBooster,
                expectedTargets: 7,
                leftPlateId: SovereignLanMeshConstants.meshSiliconBoosterTelemetryCard,
                rightPlateId: SovereignLanMeshConstants.meshSiliconFallbackGuardCard,
                dynamicType: .large,
                layoutDirection: .leftToRight
            ),
            AuditProfile(
                name: "iphone_375pt_tab2_AX4_nocturne_night",
                width: 375,
                height: 812,
                mode: .nocturneNight,
                tab: .airlockDrop,
                expectedTargets: 8,
                leftPlateId: SovereignLanMeshConstants.meshAirlockQuarantineCard,
                rightPlateId: SovereignLanMeshConstants.meshUniversalClipboardLedgerCard,
                dynamicType: .accessibility4,
                layoutDirection: .leftToRight
            ),
            AuditProfile(
                name: "iphone_375pt_tab4_RTL_archival_day",
                width: 375,
                height: 812,
                mode: .archivalDay,
                tab: .siliconBooster,
                expectedTargets: 7,
                leftPlateId: SovereignLanMeshConstants.meshSiliconBoosterTelemetryCard,
                rightPlateId: SovereignLanMeshConstants.meshSiliconFallbackGuardCard,
                dynamicType: .large,
                layoutDirection: .rightToLeft
            ),
        ]

        for profile in profiles {
            let sheet = SovereignLanMeshStudioSheet(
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
            var capturedPlates: [LanMeshPlateFrameRect] = []
            let auditView = sheet
                .frame(width: profile.width, alignment: .topLeading)
                .coordinateSpace(name: "selfware_hig_audit_root")
                .onPreferenceChange(HigTouchTargetFramesKey.self) { rects in
                    capturedRects = rects
                }
                .onPreferenceChange(LanMeshPlateFramesKey.self) { plates in
                    capturedPlates = plates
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

            // Verify 2-column Tablet Folio Spread on >=680pt / 834pt iPad vs 1-column stack on phones
            var platesById: [String: CGRect] = [:]
            for p in capturedPlates where p.frame.width > 0 && p.frame.height > 0 {
                platesById[p.id] = p.frame
            }
            let leftPlate = try XCTUnwrap(platesById[profile.leftPlateId], "[\(profile.name)] missing left plate")
            let rightPlate = try XCTUnwrap(platesById[profile.rightPlateId], "[\(profile.name)] missing right plate")
            if profile.width >= 600 && !profile.dynamicType.isAccessibilitySize {
                XCTAssertGreaterThan(
                    abs(rightPlate.minX - leftPlate.minX),
                    200.0,
                    "[\(profile.name)] expected >=680pt/834pt 2-column Folio Spread, got left=\(leftPlate) right=\(rightPlate)"
                )
            } else {
                XCTAssertGreaterThanOrEqual(
                    rightPlate.minY,
                    leftPlate.maxY - 1.0,
                    "[\(profile.name)] expected phone/AX4 single-column stack, got left=\(leftPlate) right=\(rightPlate)"
                )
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

        // Verify default scrollable sheet & launcher card render cleanly at 2x Retina
        let scrollableSheet = SovereignLanMeshStudioSheet(syncColorScheme: false)
            .frame(width: 375, height: 812)
        let scrollRenderer = ImageRenderer(content: scrollableSheet)
        scrollRenderer.scale = 2.0
        XCTAssertNotNil(scrollRenderer.cgImage)

        let launcherRenderer = ImageRenderer(
            content: SovereignLanMeshLauncherCard {}.frame(width: 375)
        )
        launcherRenderer.scale = 2.0
        XCTAssertNotNil(launcherRenderer.cgImage)
    }
}
