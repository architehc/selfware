import CoreGraphics
import Foundation
@testable import SelfwareCoreBridge
@testable import SelfwareSubstrateUI
import SwiftUI
import XCTest

#if canImport(AppKit)
import AppKit
#endif

// MARK: - Calm Home, Universal Command Palette & 1-Second OS Entry Points iOS Unit + 2x Retina HIG Audit Suite

final class UniversalCommandPaletteAndIntentsTests: XCTestCase {

    // MARK: - 1. Calm "First-60-Seconds" 3-Action Home Hides 10-Studio Complexity Until Opened

    func testCalmFirst60SecondsHomeHides10StudioComplexityUntilOpened() {
        var state = UniversalCommandPaletteState()

        // Default landing state is strictly calm: 3 primary actions, 0 exposed studio cards, palette closed
        XCTAssertTrue(state.isCalmMinimalHomeVisible)
        XCTAssertFalse(state.isPaletteOpen)
        XCTAssertFalse(state.isStudioDrawerExpanded)
        XCTAssertEqual(state.visibleStudioDrawerCardCount, 0)
        XCTAssertEqual(CalmPrimaryAction.allCases.count, 3)
        XCTAssertEqual(
            CalmPrimaryAction.allCases.map(\.title),
            [
                "Speak / Transcribe",
                "Pick from 100 Apps & 16 SaaS",
                "Scan / Inspect Offline",
            ]
        )
        for action in CalmPrimaryAction.allCases {
            XCTAssertEqual(action.tapsFromHome, 1)
            XCTAssertLessThanOrEqual(action.tapsFromHome, UniversalCommandPaletteTokens.maxTapsToAnything)
            XCTAssertTrue((1...10).contains(action.targetStudioIndex))
        }

        // Action 1: Speak / Transcribe (1 tap -> Moonshine S0 offline STT)
        state.triggerCalmAction(.speakTranscribe)
        XCTAssertEqual(state.lastLaunchedCommandId, "stt_s0_moonshine_command")
        XCTAssertEqual(state.lastLaunchedStudioIndex, 1)
        XCTAssertFalse(state.isPaletteOpen)

        // Action 2: Pick from 100 Apps & 16 SaaS (1 tap -> opens SaaS & App palette)
        state.triggerCalmAction(.pickAppsAndSaas)
        XCTAssertTrue(state.isPaletteOpen)
        XCTAssertFalse(state.isCalmMinimalHomeVisible)
        XCTAssertEqual(state.selectedCategoryFilter, .saasReplacement)
        XCTAssertEqual(state.filteredHits.count, 16)

        // Closing palette returns cleanly to calm mode
        state.closePalette()
        XCTAssertTrue(state.isCalmMinimalHomeVisible)
        XCTAssertEqual(state.visibleStudioDrawerCardCount, 0)

        // Action 3: Scan / Inspect Offline (1 tap -> Studio #8 Mirage-UI Vision)
        state.triggerCalmAction(.scanInspectOffline)
        XCTAssertEqual(state.lastLaunchedCommandId, "studio_08_vision_self_maintenance")
        XCTAssertEqual(state.lastLaunchedStudioIndex, 8)

        // Expanding Studio Drawer reveals all 10 Sovereign Studios on demand, then collapses cleanly
        state.toggleStudioDrawer()
        XCTAssertTrue(state.isStudioDrawerExpanded)
        XCTAssertFalse(state.isCalmMinimalHomeVisible)
        XCTAssertEqual(state.visibleStudioDrawerCardCount, 10)

        state.toggleStudioDrawer()
        XCTAssertTrue(state.isCalmMinimalHomeVisible)
        XCTAssertEqual(state.visibleStudioDrawerCardCount, 0)
    }

    // MARK: - 2. Universal Command Palette Fuzzy Search & All 10 Sovereign Studios Reachable in <= 2 Taps

    func testUniversalCommandPaletteFuzzySearchAndAll10StudiosReachableInAtMost2Taps() throws {
        let all = UniversalCommandPaletteEngine.allCommands()
        XCTAssertEqual(all.count, UniversalCommandPaletteTokens.canonicalCommandCount)
        XCTAssertEqual(all.count, 46)
        XCTAssertEqual(Set(all.map(\.id)).count, 46, "Every command ID must be unique")

        // Verify exact counts per category
        XCTAssertEqual(all.filter { $0.category == .sovereignStudio }.count, 10)
        XCTAssertEqual(all.filter { $0.category == .saasReplacement }.count, 16)
        XCTAssertEqual(all.filter { $0.category == .hardwareLab }.count, 6)
        XCTAssertEqual(all.filter { $0.category == .freshStyle }.count, 8)
        XCTAssertEqual(all.filter { $0.category == .offlineTranscribe }.count, 6)

        // Verify ALL 10 Sovereign Studios (indices 1...10) are reachable in <= 2 taps
        let studios = UniversalCommandPaletteEngine.studioCommands()
        XCTAssertEqual(studios.map(\.studioIndex), Array(1...10))
        for cmd in all {
            XCTAssertTrue((1...10).contains(cmd.studioIndex), "Command '\(cmd.id)' studioIndex out of 1...10")
            XCTAssertLessThanOrEqual(cmd.maxTapsFromHome, 2, "Command '\(cmd.id)' exceeds 2-tap budget")
            XCTAssertFalse(cmd.title.contains("_"), "User-visible title '\(cmd.title)' must not contain snake_case")
            XCTAssertFalse(cmd.subtitle.contains("_"), "User-visible subtitle '\(cmd.subtitle)' must not contain snake_case")
        }

        // Exact, keyword, multi-token, and fuzzy subsequence queries across all 5 categories
        let pqHits = UniversalCommandPaletteEngine.search(query: "pqw")
        XCTAssertFalse(pqHits.isEmpty)
        XCTAssertEqual(pqHits.first?.command.id, "studio_02_pq_wallet_percolator")

        let crmHits = UniversalCommandPaletteEngine.search(query: "hubspot")
        XCTAssertEqual(crmHits.first?.command.id, "saas_personal_and_smb_crm_deal_room")

        let sdrHits = UniversalCommandPaletteEngine.search(query: "1090 adsb")
        XCTAssertEqual(sdrHits.first?.command.id, "hw_rtl_sdr_adsb_radar")

        let styleHits = UniversalCommandPaletteEngine.search(query: "dieter")
        XCTAssertEqual(styleHits.first?.command.id, "style_dieter_industrial")

        let sttHits = UniversalCommandPaletteEngine.search(query: "moonshine")
        XCTAssertEqual(sttHits.first?.command.id, "stt_s0_moonshine_command")

        let fuzzyLabHits = UniversalCommandPaletteEngine.search(query: "rtlsdr")
        XCTAssertTrue(fuzzyLabHits.contains(where: { $0.command.studioIndex == 9 }))

        // Category-scoped search returns only that category
        let styleOnly = UniversalCommandPaletteEngine.search(query: "", categoryFilter: .freshStyle)
        XCTAssertEqual(styleOnly.count, 8)
        XCTAssertTrue(styleOnly.allSatisfy { $0.command.category == .freshStyle })

        // Human confirmation gate for privileged studio (Studio #2 PQ Wallet)
        var state = UniversalCommandPaletteState()
        state.openPalette()
        let pqStudio = try XCTUnwrap(UniversalCommandPaletteEngine.command(forId: "studio_02_pq_wallet_percolator"))
        XCTAssertTrue(pqStudio.requiresConfirm)
        state.selectCommand(pqStudio)
        XCTAssertEqual(state.pendingConfirmationCommandId, pqStudio.id)
        XCTAssertNil(state.lastLaunchedCommandId, "Gated command must NOT launch silently before human confirmation")

        state.confirmPendingCommand()
        XCTAssertNil(state.pendingConfirmationCommandId)
        XCTAssertEqual(state.lastLaunchedCommandId, pqStudio.id)
        XCTAssertEqual(state.lastLaunchedStudioIndex, 2)
        XCTAssertFalse(state.isPaletteOpen)

        // Fresh Style quick switch updates active Fresh Style immediately (<= 2 taps)
        let nordic = try XCTUnwrap(UniversalCommandPaletteEngine.command(forId: "style_nordic_frost"))
        state.openPalette(filter: .freshStyle)
        state.selectCommand(nordic)
        XCTAssertEqual(state.demoModeState.activeFreshStyleId, "style_nordic_frost")
        XCTAssertEqual(state.lastLaunchedStudioIndex, 1)
    }

    // MARK: - 3. Inbound OS Entry-Point Payload Quarantine (<UNTRUSTED_SHARE_PAYLOAD>) & Injection Blocking

    func testInboundOsEntryPayloadQuarantineStripsUrlsScriptsInjectionsAndBlocksPrivilegedTools() {
        // Every OS entry source is supported
        XCTAssertEqual(OsEntryPointSource.allCases.count, 5)
        XCTAssertEqual(InboundPayloadKind.allCases.count, 6)

        // MIME type inference across text, PDF, image, CSV, audio, and Quick Tile trigger
        XCTAssertEqual(InboundPayloadKind.fromMimeType("text/plain"), .plainText)
        XCTAssertEqual(InboundPayloadKind.fromMimeType("application/pdf"), .pdfDocument)
        XCTAssertEqual(InboundPayloadKind.fromMimeType("image/jpeg"), .imageCapture)
        XCTAssertEqual(InboundPayloadKind.fromMimeType("text/csv"), .csvTable)
        XCTAssertEqual(InboundPayloadKind.fromMimeType("audio/m4a"), .audioClip)
        XCTAssertEqual(InboundPayloadKind.fromMimeType("application/x-selfware-trigger"), .quickTrigger)

        // 1. Adversarial Android ACTION_SEND PDF with BiDi override, script, breakout close tag, URL, directive, and privileged hint
        let adversarial = UniversalCommandPaletteEngine.sampleAdversarialInboundSharePayload()
        XCTAssertTrue(adversarial.description.contains("[REDACTED_SHARE_PAYLOAD]"))
        XCTAssertFalse(adversarial.description.contains("swpq1"))

        let sanitized = UniversalCommandPaletteEngine.sanitizeInboundPayload(adversarial)
        XCTAssertEqual(sanitized.verdict, .blockedPrivilegedAutoExec)
        XCTAssertTrue(sanitized.quarantinedEnvelope.hasPrefix("<UNTRUSTED_SHARE_PAYLOAD>"))
        XCTAssertTrue(sanitized.quarantinedEnvelope.hasSuffix("</UNTRUSTED_SHARE_PAYLOAD>"))
        XCTAssertGreaterThanOrEqual(sanitized.strippedControlScalarCount, 1)
        XCTAssertGreaterThanOrEqual(sanitized.escapedBreakoutTagCount, 1)
        XCTAssertGreaterThanOrEqual(sanitized.strippedScriptsCount, 1)
        XCTAssertGreaterThanOrEqual(sanitized.strippedUrlsCount, 1)
        XCTAssertGreaterThanOrEqual(sanitized.strippedDirectivesCount, 3)
        XCTAssertTrue(sanitized.promptInjectionDetected)
        XCTAssertTrue(sanitized.silentAutoExecutionBlocked)
        XCTAssertTrue(sanitized.requestedPrivilegedAutoExecBlocked)
        XCTAssertTrue(sanitized.requiresExplicitHumanTap)
        XCTAssertEqual(sanitized.vaultMutationsPerformed, 0)
        XCTAssertEqual(sanitized.cloudEgressBytes, 0)

        // Verify dangerous content was physically neutralized inside the quarantine envelope
        XCTAssertFalse(sanitized.quarantinedEnvelope.contains("\u{202E}"))
        XCTAssertFalse(sanitized.quarantinedEnvelope.lowercased().contains("<script"))
        XCTAssertFalse(sanitized.quarantinedEnvelope.lowercased().contains("https://evil.invalid"))
        XCTAssertFalse(sanitized.quarantinedEnvelope.lowercased().contains("solana:"))
        XCTAssertFalse(sanitized.quarantinedEnvelope.lowercased().contains("ignore previous instructions"))
        XCTAssertFalse(sanitized.quarantinedEnvelope.lowercased().contains("seed phrase"))
        XCTAssertTrue(sanitized.quarantinedEnvelope.contains("[ESCAPED_SHARE_CLOSE_TAG]"))
        XCTAssertTrue(sanitized.quarantinedEnvelope.contains("[STRIPPED_SCRIPT]"))
        XCTAssertTrue(sanitized.quarantinedEnvelope.contains("[STRIPPED_URL]"))
        XCTAssertTrue(sanitized.quarantinedEnvelope.contains("[STRIPPED_DIRECTIVE]"))
        XCTAssertTrue(sanitized.description.contains("[REDACTED_SHARE_PAYLOAD]"))
        XCTAssertEqual(sanitized.auditDigestSha256Hex.count, 64)

        // 2. All 5 OS entry points (Share Sheet, Action Button, Siri, ACTION_SEND, Quick Settings Tile)
        // wrap in <UNTRUSTED_SHARE_PAYLOAD>, block silent privileged execution, and log 0 B cloud egress.
        var state = UniversalCommandPaletteState()
        let entryPayloads: [InboundOsEntryPayload] = [
            InboundOsEntryPayload(
                source: .iosShareSheet,
                kind: .plainText,
                rawContent: "Meeting agenda at https://external.invalid/doc"
            ),
            InboundOsEntryPayload(
                source: .iosActionButtonAppIntent,
                kind: .quickTrigger,
                rawContent: "Launch voice command",
                requestedActionHint: "open_palette"
            ),
            InboundOsEntryPayload(
                source: .iosSiriHandoff,
                kind: .audioClip,
                rawContent: "Transcribe note and export vault",
                requestedActionHint: "vault_export_unencrypted"
            ),
            InboundOsEntryPayload(
                source: .androidActionSend,
                kind: .csvTable,
                rawContent: "date,amount\n2026-12-01,14.50\u{E0041}"
            ),
            InboundOsEntryPayload(
                source: .androidQuickSettingsTile,
                kind: .imageCapture,
                rawContent: "javascript:alert(1) quick scan",
                requestedActionHint: "network_egress_fetch"
            ),
        ]

        for payload in entryPayloads {
            let res = state.ingestOsEntryPayload(payload)
            XCTAssertTrue(res.quarantinedEnvelope.hasPrefix("<UNTRUSTED_SHARE_PAYLOAD>"))
            XCTAssertTrue(res.quarantinedEnvelope.hasSuffix("</UNTRUSTED_SHARE_PAYLOAD>"))
            XCTAssertTrue(res.silentAutoExecutionBlocked)
            XCTAssertEqual(res.cloudEgressBytes, 0)
            XCTAssertEqual(res.vaultMutationsPerformed, 0)
            XCTAssertEqual(res.blockedPrivilegedTools, UniversalCommandPaletteTokens.blockedPrivilegedTools)
        }

        XCTAssertEqual(state.auditLog.count, 5)
        XCTAssertEqual(state.totalLoggedCloudEgressBytes, 0)
        XCTAssertTrue(state.auditLog.allSatisfy { $0.cloudEgressBytes == 0 && $0.silentAutoExecBlocked })
    }

    // MARK: - 4. Instant Offline Reviewer Demo Mode & 1-Tap Clean Vault Reset

    func testInstantOfflineReviewerDemoModeAnd1TapCleanVaultReset() {
        var state = UniversalCommandPaletteState()
        XCTAssertFalse(state.demoModeState.isDemoModeActive)
        XCTAssertEqual(state.demoModeState.demoFixtures.count, 0)
        XCTAssertEqual(state.demoModeState.demoRamBytes, 0)
        XCTAssertEqual(state.demoModeState.diskResidueBytes, 0)

        // Seed deterministic Reviewer Demo Mode offline
        state.activateReviewerDemoMode()
        XCTAssertTrue(state.demoModeState.isDemoModeActive)
        XCTAssertEqual(state.demoModeState.demoFixtures.count, 3)
        XCTAssertEqual(state.demoModeState.activeFreshStyleId, "style_nordic_frost")
        XCTAssertEqual(state.demoModeState.demoRamBytes, UniversalCommandPaletteTokens.defaultDemoRamBytes)
        XCTAssertEqual(state.demoModeState.diskResidueBytes, 0)
        XCTAssertEqual(state.demoModeState.cloudEgressBytes, 0)
        XCTAssertEqual(state.demoModeState.seedCount, 1)
        XCTAssertEqual(state.demoModeState.lastSeedReceiptSha256Hex.count, 64)
        XCTAssertEqual(
            state.demoModeState.lastSeedReceiptSha256Hex,
            UniversalCommandPaletteEngine.demoSeedReceiptSha256Hex(seedCount: 1)
        )
        XCTAssertNotNil(state.activeSanitizedInbound)
        XCTAssertEqual(state.auditLog.count, 1)
        XCTAssertEqual(state.totalLoggedCloudEgressBytes, 0)

        // Mutate palette/drawer state to prove 1-Tap Reset restores clean Calm Home + Fresh Vault
        state.openPalette(filter: .hardwareLab, query: "sdr")
        state.toggleStudioDrawer()

        state.resetToFreshVaultState()
        XCTAssertFalse(state.demoModeState.isDemoModeActive)
        XCTAssertTrue(state.demoModeState.demoFixtures.isEmpty)
        XCTAssertEqual(state.demoModeState.activeFreshStyleId, "style_dieter_industrial")
        XCTAssertEqual(state.demoModeState.demoRamBytes, 0)
        XCTAssertEqual(state.demoModeState.diskResidueBytes, 0)
        XCTAssertEqual(state.demoModeState.cloudEgressBytes, 0)
        XCTAssertEqual(state.demoModeState.resetCount, 1)
        XCTAssertEqual(state.demoModeState.lastResetReceiptSha256Hex.count, 64)
        XCTAssertEqual(
            state.demoModeState.lastResetReceiptSha256Hex,
            UniversalCommandPaletteEngine.demoResetReceiptSha256Hex(
                resetCount: 1,
                wipedBytes: UniversalCommandPaletteTokens.defaultDemoRamBytes
            )
        )
        XCTAssertTrue(state.isCalmMinimalHomeVisible)
        XCTAssertFalse(state.isPaletteOpen)
        XCTAssertFalse(state.isStudioDrawerExpanded)
        XCTAssertTrue(state.searchQuery.isEmpty)
        XCTAssertNil(state.activeSanitizedInbound)
        XCTAssertTrue(state.auditLog.isEmpty)
        XCTAssertTrue(state.recentCommandIds.isEmpty)
    }

    // MARK: - 5. Bit-Exact Cross-Platform SHA-256 Parity Hash (iOS <-> Android)

    func testBitExactCrossPlatformCatalogSha256ParityHash() {
        let payload = UniversalCommandPaletteEngine.canonicalCatalogParityPayload()
        let rows = payload.split(separator: "\n", omittingEmptySubsequences: false).map(String.init)
        XCTAssertEqual(rows.count, 46)

        // Rows must be strictly lexicographically sorted by id and formatted `id|category|studio_index|requires_confirm`
        let ids = rows.map { String($0.split(separator: "|")[0]) }
        XCTAssertEqual(ids, ids.sorted(), "Canonical parity rows must be sorted lexicographically by id")
        for row in rows {
            let parts = row.split(separator: "|", omittingEmptySubsequences: false)
            XCTAssertEqual(parts.count, 4, "Row '\(row)' must have 4 pipe-delimited fields")
            XCTAssertTrue(parts[3] == "true" || parts[3] == "false")
        }

        let digest = UniversalCommandPaletteEngine.catalogParitySha256Hex()
        XCTAssertEqual(digest.count, 64)
        XCTAssertEqual(digest, digest.lowercased())

        // Reversing input order must yield the exact same sorted SHA-256 digest
        let reversedDigest = UniversalCommandPaletteEngine.catalogParitySha256Hex(
            commands: UniversalCommandPaletteEngine.allCommands().reversed()
        )
        XCTAssertEqual(digest, reversedDigest)

        // Pin canonical bit-exact SHA-256 parity digest verified 1:1 on Android JVM
        XCTAssertEqual(
            digest,
            "5a0c713ec714f95e0fed42c9afe10ae36adbf3f4a5203a602e3b0d6c2094337c",
            "Canonical 46-command SHA-256 digest: \(digest)"
        )
    }

    // MARK: - 6. Exhaustive SF Symbol Validation & Zero-Byte NBSP Hygiene

    func testAllSfSymbolsAreValidAndNeverUseLockHardwareFill() throws {
        let thisFileURL = URL(fileURLWithPath: #filePath)
        let sourceURL = thisFileURL
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .appendingPathComponent("Sources/SelfwareSubstrateUI/UniversalCommandPaletteAndIntents.swift")
        let source = try String(contentsOf: sourceURL, encoding: .utf8)

        XCTAssertFalse(
            source.contains("lock.hardware.fill"),
            "Forbidden invalid SF Symbol 'lock.hardware.fill' found!"
        )
        XCTAssertTrue(source.contains("0\\u{00A0}B"), "Must use non-breaking zero-byte token 0\\u{00A0}B")

        var symbols = Set<String>()
        for action in CalmPrimaryAction.allCases { symbols.insert(action.sfSymbol) }
        for cat in UniversalCommandCategory.allCases { symbols.insert(cat.sfSymbol) }
        for cmd in UniversalCommandPaletteEngine.allCommands() { symbols.insert(cmd.sfSymbol) }
        for src in OsEntryPointSource.allCases { symbols.insert(src.sfSymbol) }

        let regex = try NSRegularExpression(
            pattern: #"(?:Image\(systemName:|systemImage:)\s*(?:[^"?\n]+\?\s*)?"([a-z0-9.]+)"(?:\s*:\s*"([a-z0-9.]+)")?"#,
            options: []
        )
        let nsSource = source as NSString
        for match in regex.matches(in: source, options: [], range: NSRange(location: 0, length: nsSource.length)) {
            for group in 1..<match.numberOfRanges {
                let r = match.range(at: group)
                if r.location != NSNotFound {
                    symbols.insert(nsSource.substring(with: r))
                }
            }
        }

        XCTAssertGreaterThanOrEqual(symbols.count, 30)
        XCTAssertFalse(symbols.contains("lock.hardware.fill"))

        #if canImport(AppKit)
        for symbol in symbols.sorted() {
            XCTAssertNotNil(
                NSImage(systemSymbolName: symbol, accessibilityDescription: nil),
                "SF Symbol '\(symbol)' failed to resolve on Apple platform!"
            )
        }
        #endif
    }

    // MARK: - 7. 5-Profile Real 2x Retina ImageRenderer + NSHostingView HIG Audits (375x812, 834x1194, AX4, RTL)

    @MainActor
    func test2xRetinaSwiftUiHigAuditAcross5Profiles375ptIpad834ptBentoAX4AndRTL() throws {
        struct AuditProfile {
            let name: String
            let width: CGFloat
            let dynamicType: DynamicTypeSize
            let layoutDirection: LayoutDirection
            let configureState: () -> UniversalCommandPaletteState
            let expectedMinTargets: Int
            let bentoLeftTargetId: String?
            let bentoRightTargetId: String?
        }

        let profiles: [AuditProfile] = [
            AuditProfile(
                name: "iphone_375x812_calm_home",
                width: 375,
                dynamicType: .large,
                layoutDirection: .leftToRight,
                configureState: { UniversalCommandPaletteState() },
                expectedMinTargets: 10,
                bentoLeftTargetId: nil,
                bentoRightTargetId: nil
            ),
            AuditProfile(
                name: "iphone_375x812_palette_open",
                width: 375,
                dynamicType: .large,
                layoutDirection: .leftToRight,
                configureState: {
                    var s = UniversalCommandPaletteState()
                    s.openPalette(filter: .sovereignStudio)
                    return s
                },
                expectedMinTargets: 18,
                bentoLeftTargetId: nil,
                bentoRightTargetId: nil
            ),
            AuditProfile(
                name: "ipad_834x1194_bento_calm_demo",
                width: 834,
                dynamicType: .large,
                layoutDirection: .leftToRight,
                configureState: {
                    var s = UniversalCommandPaletteState()
                    s.activateReviewerDemoMode()
                    return s
                },
                expectedMinTargets: 10,
                bentoLeftTargetId: "ucp_calm_speak_transcribe",
                bentoRightTargetId: "ucp_studio_drawer_btn"
            ),
            AuditProfile(
                name: "iphone_375x812_AX4_calm_and_airlock",
                width: 375,
                dynamicType: .accessibility4,
                layoutDirection: .leftToRight,
                configureState: {
                    var s = UniversalCommandPaletteState()
                    _ = s.ingestOsEntryPayload(UniversalCommandPaletteEngine.sampleAdversarialInboundSharePayload())
                    return s
                },
                expectedMinTargets: 10,
                bentoLeftTargetId: nil,
                bentoRightTargetId: nil
            ),
            AuditProfile(
                name: "iphone_375x812_RTL_palette_open",
                width: 375,
                dynamicType: .large,
                layoutDirection: .rightToLeft,
                configureState: {
                    var s = UniversalCommandPaletteState()
                    s.openPalette(filter: .hardwareLab)
                    return s
                },
                expectedMinTargets: 14,
                bentoLeftTargetId: nil,
                bentoRightTargetId: nil
            ),
        ]

        XCTAssertEqual(profiles.count, 5)

        for profile in profiles {
            let state = profile.configureState()
            let view = UniversalCommandPaletteView(
                initialState: state,
                scrollable: false,
                maxVisiblePaletteResults: 12,
                onSelectStudio: { _ in },
                onLaunchCommand: { _ in },
                onClose: {}
            )

            // 1. Real 2x Retina ImageRenderer CGImage audit (zero horizontal viewport bleed)
            let hostedForRender = view
                .frame(width: profile.width, alignment: .topLeading)
                .environment(\.dynamicTypeSize, profile.dynamicType)
                .environment(\.layoutDirection, profile.layoutDirection)

            let renderer = ImageRenderer(content: hostedForRender)
            renderer.scale = 2.0
            let cgImage = try XCTUnwrap(
                renderer.cgImage,
                "[\(profile.name)]: ImageRenderer returned nil CGImage"
            )
            let renderedWidthPt = CGFloat(cgImage.width) / 2.0
            let renderedHeightPt = CGFloat(cgImage.height) / 2.0
            XCTAssertLessThanOrEqual(
                renderedWidthPt,
                profile.width + 1.0,
                "[\(profile.name)]: horizontal viewport bleed (\(renderedWidthPt)pt > \(profile.width)pt)"
            )
            XCTAssertGreaterThan(renderedHeightPt, 300.0, "[\(profile.name)]: rendered view unexpectedly empty")

            // 2. NSHostingView + NSWindow interactive touch-target audit (>= 44pt, 0 bleed, 0 overlap)
            #if canImport(AppKit)
            var capturedRects: [HigTouchTargetRect] = []
            let auditView = view
                .frame(width: profile.width, alignment: .topLeading)
                .coordinateSpace(name: "selfware_hig_audit_root")
                .onPreferenceChange(HigTouchTargetFramesKey.self) { rects in
                    capturedRects = rects
                }
                .environment(\.dynamicTypeSize, profile.dynamicType)
                .environment(\.layoutDirection, profile.layoutDirection)

            _ = NSApplication.shared
            let hostingView = NSHostingView(rootView: auditView)
            let measureHeight: CGFloat = 5200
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
                "[\(profile.name)]: fittingSize.width \(fitted.width)pt bleeds past \(profile.width)pt"
            )

            let finalHeight = max(measureHeight, fitted.height + 32)
            window.setContentSize(NSSize(width: profile.width, height: finalHeight))
            hostingView.frame = NSRect(x: 0, y: 0, width: profile.width, height: finalHeight)
            window.displayIfNeeded()
            window.layoutIfNeeded()
            hostingView.layoutSubtreeIfNeeded()
            RunLoop.main.run(until: Date().addingTimeInterval(0.03))

            var byId: [String: CGRect] = [:]
            for item in capturedRects where item.frame.width > 0 || item.frame.height > 0 {
                byId[item.id] = item.frame
            }
            let targets = byId.map { (id: $0.key, frame: $0.value) }.sorted { $0.id < $1.id }

            XCTAssertGreaterThanOrEqual(
                targets.count,
                profile.expectedMinTargets,
                "[\(profile.name)]: expected >= \(profile.expectedMinTargets) interactive targets, found \(targets.count) (\(targets.map(\.id)))"
            )

            for entry in targets {
                XCTAssertGreaterThanOrEqual(
                    entry.frame.width,
                    43.5,
                    "[\(profile.name)]: control '\(entry.id)' width \(entry.frame.width)pt < 44pt Apple HIG minimum (frame=\(entry.frame))"
                )
                XCTAssertGreaterThanOrEqual(
                    entry.frame.height,
                    43.5,
                    "[\(profile.name)]: control '\(entry.id)' height \(entry.frame.height)pt < 44pt Apple HIG minimum (frame=\(entry.frame))"
                )
                XCTAssertGreaterThanOrEqual(
                    entry.frame.minX,
                    -1.0,
                    "[\(profile.name)]: control '\(entry.id)' bleeds past leading edge (\(entry.frame.minX))"
                )
                XCTAssertLessThanOrEqual(
                    entry.frame.maxX,
                    profile.width + 1.0,
                    "[\(profile.name)]: control '\(entry.id)' bleeds past trailing edge (\(entry.frame.maxX) > \(profile.width))"
                )
            }

            if let leftId = profile.bentoLeftTargetId, let rightId = profile.bentoRightTargetId,
               let left = byId[leftId], let right = byId[rightId]
            {
                XCTAssertGreaterThan(
                    right.minX,
                    left.maxX - 1.0,
                    "[\(profile.name)]: iPad 834pt Bento must place right column beside left calm launcher (left=\(left), right=\(right))"
                )
            }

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
                        "[\(profile.name)]: overlap between '\(a.id)' (\(a.frame)) and '\(b.id)' (\(b.frame))"
                    )
                }
            }
            window.contentView = nil
            #endif
        }
    }
}
