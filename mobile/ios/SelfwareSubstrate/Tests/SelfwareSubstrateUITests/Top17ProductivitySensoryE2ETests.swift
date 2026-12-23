import CoreGraphics
import Foundation
@testable import SelfwareCoreBridge
@testable import SelfwareSubstrateUI
import Speech
import SwiftUI
import XCTest

#if canImport(AppKit)
import AppKit
#endif

// MARK: - Deterministic Biometric & Offline Speech Test Doubles

private struct Top17FaceIdApprovedDouble: BiometricAuthenticating {
    let availableModality: BiometricModality = .faceID
    let hardwarePostureIdentifier: String = "secure_enclave"

    func authenticate(
        nonce: String,
        intentSummary: String,
        localizedReason: String,
        allowPasscodeFallback: Bool
    ) async throws -> BiometricApprovalProofModel {
        guard nonce.trimmingCharacters(in: .whitespacesAndNewlines).count >= 16 else {
            throw BiometricGateError.invalidChallengeNonce
        }
        return BiometricApprovalProofModel(
            challengeNonce: nonce,
            intentSha256: String(repeating: "a", count: 64),
            hsmPosture: hardwarePostureIdentifier,
            attestationPayload: "deadbeefcafebabe01020304",
            verifiedAtUnix: UInt64(Date().timeIntervalSince1970)
        )
    }
}

private struct Top17BiometricCancelledDouble: BiometricAuthenticating {
    let availableModality: BiometricModality = .faceID
    let hardwarePostureIdentifier: String = "secure_enclave"

    func authenticate(
        nonce: String,
        intentSummary: String,
        localizedReason: String,
        allowPasscodeFallback: Bool
    ) async throws -> BiometricApprovalProofModel {
        throw BiometricGateError.userCancelled
    }
}

private struct Top17OfflineSpeechProbe: OfflineSpeechCapabilityProbing {
    let recognizerAvailable: Bool
    let onDeviceSupported: Bool

    func isRecognizerAvailable(for locale: Locale) -> Bool {
        recognizerAvailable
    }

    func supportsOnDeviceRecognition(for locale: Locale) -> Bool {
        onDeviceSupported
    }
}

// MARK: - Top-17 Productivity Sensory E2E Test Suite (iOS / Apple HIG / Private Singularity Bubble)

/// Comprehensive native iOS E2E sensory proof across the **5 Sovereign Productivity Super-Loops**
/// and **iOS Top-10 Productivity Anchors**:
/// Todoist, Things 3, Notion, Microsoft Outlook (Focused Inbox + Calendar), Fantastical,
/// Bear `#tags` (-> Obsidian), Sovereign Voice Mode (ChatGPT-in-bubble), 1Password / PQ Wallet,
/// Apple Shortcuts chainer, and Toggl Track.
final class Top17ProductivitySensoryE2ETests: XCTestCase {

    // MARK: - Helpers

    private struct RenderAuditProfile {
        let name: String
        let width: CGFloat
        let dynamicType: DynamicTypeSize
        let layoutDirection: LayoutDirection
    }

    /// Renders `view` unclipped at 2x Retina via `ImageRenderer` and audits every reported Apple HIG
    /// touch target in a real `NSHostingView` + `NSWindow`: `>= 44pt`, `0` horizontal bleed, `0` overlap.
    @MainActor
    private func renderAndAuditAppleHig<V: View>(
        _ view: V,
        profile: RenderAuditProfile,
        minExpectedTargets: Int,
        label: String
    ) throws -> (renderedWidthPt: CGFloat, renderedHeightPt: CGFloat, targetCount: Int) {
        let hostedForRender = view
            .frame(width: profile.width, alignment: .topLeading)
            .environment(\.dynamicTypeSize, profile.dynamicType)
            .environment(\.layoutDirection, profile.layoutDirection)

        let renderer = ImageRenderer(content: hostedForRender)
        renderer.scale = 2.0
        let cgImage = try XCTUnwrap(
            renderer.cgImage,
            "[\(label) / \(profile.name)]: ImageRenderer returned nil CGImage"
        )
        let renderedWidthPt = CGFloat(cgImage.width) / 2.0
        let renderedHeightPt = CGFloat(cgImage.height) / 2.0
        XCTAssertLessThanOrEqual(
            renderedWidthPt,
            profile.width + 1.0,
            "[\(label) / \(profile.name)]: horizontal viewport bleed (\(renderedWidthPt)pt > \(profile.width)pt)"
        )
        XCTAssertGreaterThan(
            renderedHeightPt,
            350.0,
            "[\(label) / \(profile.name)]: rendered canvas unexpectedly empty (\(renderedHeightPt)pt)"
        )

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
        let initialHeight: CGFloat = 3400
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: profile.width, height: initialHeight),
            styleMask: [.borderless],
            backing: .buffered,
            defer: false
        )
        window.contentView = hostingView
        hostingView.frame = NSRect(x: 0, y: 0, width: profile.width, height: initialHeight)
        window.displayIfNeeded()
        window.layoutIfNeeded()
        hostingView.layoutSubtreeIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.03))

        let fitted = hostingView.fittingSize
        XCTAssertLessThanOrEqual(
            fitted.width,
            profile.width + 1.5,
            "[\(label) / \(profile.name)]: fittingSize.width \(fitted.width)pt bleeds past \(profile.width)pt"
        )

        let finalHeight = max(initialHeight, fitted.height + 32)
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
            minExpectedTargets,
            "[\(label) / \(profile.name)]: expected >= \(minExpectedTargets) interactive targets, found \(targets.count)"
        )

        for entry in targets {
            XCTAssertGreaterThanOrEqual(
                entry.frame.width,
                43.5,
                "[\(label) / \(profile.name)]: control '\(entry.id)' width \(entry.frame.width)pt < 44pt Apple HIG minimum"
            )
            XCTAssertGreaterThanOrEqual(
                entry.frame.height,
                43.5,
                "[\(label) / \(profile.name)]: control '\(entry.id)' height \(entry.frame.height)pt < 44pt Apple HIG minimum"
            )
            XCTAssertGreaterThanOrEqual(
                entry.frame.minX,
                -1.0,
                "[\(label) / \(profile.name)]: control '\(entry.id)' bleeds past leading edge (\(entry.frame.minX))"
            )
            XCTAssertLessThanOrEqual(
                entry.frame.maxX,
                profile.width + 1.0,
                "[\(label) / \(profile.name)]: control '\(entry.id)' bleeds past trailing edge (\(entry.frame.maxX) > \(profile.width))"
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
                    "[\(label) / \(profile.name)]: overlap between '\(a.id)' (\(a.frame)) and '\(b.id)' (\(b.frame))"
                )
            }
        }
        window.contentView = nil
        return (renderedWidthPt, renderedHeightPt, targets.count)
        #else
        return (renderedWidthPt, renderedHeightPt, 0)
        #endif
    }

    private func makeIsolatedSovereignClient(label: String) throws -> (SelfwareSubstrateClient, URL, SelfwareKeychainVaultKey) {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("selfware-top17-\(label)-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.test.top17.\(UUID().uuidString)",
            account: "top17-vault-key"
        )
        let client = try SelfwareSubstrateClient(
            modelsDirectory: dir,
            vaultDirectory: dir,
            keychain: keychain,
            privacyMode: .sovereignDeviceOnly
        )
        return (client, dir, keychain)
    }

    // MARK: - Test 1: Super-Loop 1 & 2 Live Sculpt + 1-Click Cascade + 2x Retina HIG Audit

    /// Super-Loop 1 (GTD Task Capture: `Things 3`, `Todoist`) & Super-Loop 2 (Block Knowledge,
    /// `#tag` Markdown & Billable Time: `Notion`, `Bear` -> `Obsidian`, `Toggl Track`):
    /// - Tap-to-point `sel=<slot>` emission & compact `<= 128`-char wire header
    /// - 3-hop 1-click next-step cascade with strict zero duplicate chips & `< 16 ms` latency
    /// - Bit-exact Undo revert `v4 -> v3 -> v2 -> v1`
    /// - Real 2x Retina SwiftUI `LiveUiSculptorCanvasView` renders at `375pt`, `AX4`, and `RTL`
    ///   verifying `>= 44pt` targets, `0` horizontal bleed, and `0` pairwise overlap!
    @MainActor
    func testSuperLoop1And2LiveSculptOneClickCascadeAndAppleHigAudit() throws {
        let loop1And2Anchors: [(anchorLabel: String, archetypeId: String, expectedIcon: String, tier: IosDeviceHardwareTier)] = [
            ("Things 3 / Todoist GTD Inbox", "things_gtd_inbox_tasks", "Things 3", .iphonePro),
            ("Notion Block Workspace", "notion_blocks_knowledge_wiki", "Notion", .iphoneSeBudget),
            ("Bear #tags -> Obsidian Local Graph", "obsidian_local_graph_notes", "Obsidian", .ipadProPencil),
            ("Toggl Track Billable Timer", "toggl_billable_time_tracker", "Toggl Track", .iphonePro),
        ]

        var allHopLatenciesMs: [Double] = []

        for spec in loop1And2Anchors {
            let catalogEntry = try XCTUnwrap(
                ArchetypeQuickPreview.archetype(id: spec.archetypeId),
                "Missing canonical catalog entry for \(spec.anchorLabel) ('\(spec.archetypeId)')"
            )
            XCTAssertEqual(catalogEntry.family, .productivityTime)
            XCTAssertEqual(catalogEntry.referenceIconName, spec.expectedIcon)

            var studio = LiveUiSculptorState(
                archetypeId: spec.archetypeId,
                selectedSlot: .heroKpi,
                deviceTier: spec.tier
            )
            let baseSnapshot = studio.current
            let baseChips = studio.jepaChips
            XCTAssertEqual(baseSnapshot.version, 1)
            XCTAssertFalse(studio.canUndo)
            XCTAssertEqual(studio.undoButtonLabel, "v1 · Base")
            XCTAssertEqual(baseChips.count, 4)
            XCTAssertEqual(baseChips.map(\.number), [1, 2, 3, 4])
            XCTAssertEqual(baseChips.map(\.category), [.aesthetic, .addObject, .deviceSensorData, .shareLock])

            // 1. Tap-to-point semantic slot cycling (`sel=<slot>`) + compact wire context check
            for slot in [SemanticObjectSlot.mainList, .quickAdd, .primaryChart, .bottomCta, .heroKpi] {
                studio.selectSlot(slot)
                XCTAssertEqual(studio.wireContext.compactSelectionTag, "sel=\(slot.rawValue)")
                XCTAssertTrue(studio.wireContext.wireContextHeader.hasPrefix("sel=\(slot.rawValue) "))
                XCTAssertTrue(studio.wireContext.wireContextHeader.contains("app=\(spec.archetypeId)"))
                XCTAssertLessThanOrEqual(
                    studio.wireContext.wireContextHeader.count,
                    128,
                    "[\(spec.anchorLabel)] wire header exceeded 128-char FunctionGemma ceiling"
                )
            }
            // Unwind tap-to-point hops cleanly back to bit-exact v1 base
            while studio.canUndo {
                XCTAssertTrue(studio.undo())
            }
            XCTAssertEqual(studio.current, baseSnapshot)
            XCTAssertEqual(studio.jepaChips, baseChips)

            // 2. Execute 3-hop 1-Click Next-Step Cascade (Chip 1 Aesthetic -> Chip 2 Add Object -> Chip 3 Device Sensor)
            var historySnapshots: [StudioSculptSnapshot] = [baseSnapshot]
            var appliedKeys = Set<String>()

            for hop in 1...3 {
                let chipsBefore = studio.jepaChips
                let targetChip = try XCTUnwrap(chipsBefore.first(where: { $0.number == hop }))
                XCTAssertFalse(
                    appliedKeys.contains(targetChip.suggestionKey),
                    "[\(spec.anchorLabel)] hop \(hop) offered already-applied chip '\(targetChip.suggestionKey)'"
                )

                let t0 = CFAbsoluteTimeGetCurrent()
                let applied = studio.applyJepaChip(number: hop)
                let elapsedMs = (CFAbsoluteTimeGetCurrent() - t0) * 1000.0
                allHopLatenciesMs.append(elapsedMs)

                XCTAssertEqual(applied?.suggestionKey, targetChip.suggestionKey)
                XCTAssertLessThan(
                    elapsedMs,
                    16.0,
                    "[\(spec.anchorLabel)] 1-click hop \(hop) exceeded 16 ms 120 Hz budget (\(elapsedMs) ms)"
                )
                XCTAssertEqual(studio.current.version, hop + 1)
                appliedKeys.insert(targetChip.suggestionKey)
                historySnapshots.append(studio.current)

                // Verify dynamic zero-duplicate refresh across all 4 refreshed chips!
                let chipsAfter = studio.jepaChips
                XCTAssertEqual(chipsAfter.count, 4)
                XCTAssertEqual(chipsAfter.map(\.number), [1, 2, 3, 4])
                XCTAssertEqual(chipsAfter.map(\.category), [.aesthetic, .addObject, .deviceSensorData, .shareLock])
                let refreshedKeys = Set(chipsAfter.map(\.suggestionKey))
                XCTAssertEqual(refreshedKeys.count, 4, "[\(spec.anchorLabel)] duplicate keys inside refreshed rail")
                XCTAssertTrue(
                    appliedKeys.isDisjoint(with: refreshedKeys),
                    "[\(spec.anchorLabel)] refreshed rail repeated an applied key after hop \(hop)"
                )
            }

            // Confirm live state mutations accumulated across the 3 hops
            XCTAssertEqual(studio.current.version, 4)
            XCTAssertTrue(studio.current.highContrastAaa)
            XCTAssertGreaterThanOrEqual(studio.resolvedTokens.minimumTextContrastRatio, 7.0)
            XCTAssertEqual(studio.current.addedObjects.count, 1)
            XCTAssertEqual(studio.current.boundFeatures.count, 1)
            XCTAssertEqual(studio.wireContext.compactSelectionTag, "sel=device_hud")
            XCTAssertEqual(studio.undoButtonLabel, "Undo v4 -> v3")

            // 3. Bit-exact Undo revert v4 -> v3 -> v2 -> v1
            for expectedStep in stride(from: 2, through: 0, by: -1) {
                XCTAssertTrue(studio.undo())
                XCTAssertEqual(
                    studio.current,
                    historySnapshots[expectedStep],
                    "[\(spec.anchorLabel)] Undo revert mismatch at version \(expectedStep + 1)"
                )
            }
            XCTAssertFalse(studio.canUndo)
            XCTAssertFalse(studio.undo())
            XCTAssertEqual(studio.current, baseSnapshot)
            XCTAssertEqual(studio.jepaChips, baseChips)
        }

        // 4. Bear (#tags) warm_paper + editorial_serif & Toggl Track swiss_finance live styling + 2x Retina HIG audit
        var thingsState = LiveUiSculptorState(
            archetypeId: "things_gtd_inbox_tasks",
            selectedSlot: .mainList,
            deviceTier: .iphonePro
        )
        _ = thingsState.applyJepaChip(number: 2) // adds local trend card on Things 3 / Todoist

        var notionAx4State = LiveUiSculptorState(
            archetypeId: "notion_blocks_knowledge_wiki",
            selectedSlot: .quickAdd,
            deviceTier: .iphoneSeBudget
        )
        _ = notionAx4State.applyJepaChip(number: 1)
        _ = notionAx4State.applyJepaChip(number: 2)
        _ = notionAx4State.applyJepaChip(number: 3)

        var bearObsidianState = LiveUiSculptorState(
            archetypeId: "obsidian_local_graph_notes",
            selectedSlot: .mainList,
            deviceTier: .ipadProPencil
        )
        bearObsidianState.setPalette(.warmPaper)
        bearObsidianState.setFontPair(.editorialSerif)
        XCTAssertEqual(bearObsidianState.effectivePalette, .warmPaper)
        XCTAssertEqual(bearObsidianState.current.fontPair, .editorialSerif)
        XCTAssertEqual(bearObsidianState.current.fontPair.fontDesign, .serif)
        XCTAssertGreaterThanOrEqual(bearObsidianState.resolvedTokens.minimumTextContrastRatio, 4.5)

        var togglRtlState = LiveUiSculptorState(
            archetypeId: "toggl_billable_time_tracker",
            selectedSlot: .heroKpi,
            deviceTier: .iphonePro
        )
        togglRtlState.setPalette(.swissFinance)
        togglRtlState.setFontPair(.swissFinance)
        XCTAssertEqual(togglRtlState.effectivePalette, .swissFinance)
        XCTAssertTrue(togglRtlState.current.fontPair.usesTabularDigits)
        XCTAssertGreaterThanOrEqual(togglRtlState.resolvedTokens.minimumTextContrastRatio, 4.5)

        let renderMatrix: [(label: String, state: LiveUiSculptorState, profile: RenderAuditProfile)] = [
            (
                "Things3_Todoist_375pt",
                thingsState,
                RenderAuditProfile(name: "375pt_standard", width: 375, dynamicType: .large, layoutDirection: .leftToRight)
            ),
            (
                "Notion_375pt_AX4_3Hop",
                notionAx4State,
                RenderAuditProfile(name: "375pt_AX4", width: 375, dynamicType: .accessibility4, layoutDirection: .leftToRight)
            ),
            (
                "Bear_Obsidian_375pt_WarmPaper_Editorial",
                bearObsidianState,
                RenderAuditProfile(name: "375pt_editorial", width: 375, dynamicType: .large, layoutDirection: .leftToRight)
            ),
            (
                "Toggl_375pt_RTL_SwissFinance",
                togglRtlState,
                RenderAuditProfile(name: "375pt_RTL", width: 375, dynamicType: .large, layoutDirection: .rightToLeft)
            ),
        ]

        for entry in renderMatrix {
            let canvas = LiveUiSculptorCanvasView(initialState: entry.state, scrollable: false)
            let stats = try renderAndAuditAppleHig(
                canvas,
                profile: entry.profile,
                minExpectedTargets: 40,
                label: entry.label
            )
            XCTAssertGreaterThanOrEqual(stats.targetCount, 40)
        }

        let maxMs = allHopLatenciesMs.max() ?? 0.0
        let avgMs = allHopLatenciesMs.reduce(0.0, +) / Double(max(1, allHopLatenciesMs.count))
        print(
            String(
                format: "[Top17 iOS Test 1] 12 one-click hops across 4 anchors | avg=%.4f ms | max=%.4f ms (< 16 ms) | 4x 2x-Retina HIG audits PASS",
                avgMs,
                maxMs
            )
        )
    }

    // MARK: - Test 2: Super-Loop 3, 4 & 5 Sensory & Private-Singularity Bubble Proof

    /// Super-Loop 3 (`Fantastical`, `Outlook`), Super-Loop 4 (`1Password/PQ`, Local VFS/Share),
    /// and Super-Loop 5 (`Apple Shortcuts`, `Sovereign Voice Mode` / ChatGPT-in-bubble):
    /// - Honest iOS hardware gating (`iPhone Pro` vs `iPhone SE budget` vs `iPad 9th` vs `Simulator`)
    /// - Secure Enclave / biometric guard on PQ wallet + real FIPS 203/204 `0 B` cloud egress
    /// - OKLCH `warm_paper` / `editorial_serif` (Bear), `swiss_finance` (Toggl) & `high_legibility` WCAG AA/AAA
    /// - Fail-closed offline Speech (`requiresOnDeviceRecognition = true`), local Apple Vision OCR,
    ///   and strict zero-egress 3-tier Sovereign VFS & `.swzip` share sandbox invariants!
    @MainActor
    func testSuperLoop345SensoryAndPrivateSingularityBubbleProof() async throws {
        // 1. Verify Super-Loop 3, 4 & 5 anchors exist in the canonical 100-app catalog
        let loop345Anchors: [(label: String, id: String, family: AppArchetypeFamily)] = [
            ("Fantastical Agenda", "fantastical_agenda_timeblock", .productivityTime),
            ("Outlook Focused Queue", "zendesk_support_sla_queue", .saasRevopsWork),
            ("Outlook Calm Cadence", "clay_relationship_cadence_crm", .journalCalmComms),
            ("1Password / PQ Sovereign Vault", "sovereign_pq_multisig_vault", .financeLedgerPq),
            ("Apple Shortcuts Matter Hub", "apple_home_matter_scene_hub", .iotHardwareDev),
            ("Apple Shortcuts LAN Script", "home_assistant_local_bridge", .iotHardwareDev),
            ("Sovereign Voice Mode Studio", "voice_memos_studio_transcript", .mediaAudioCreative),
            ("Offline OCR / Drive PDF Vault", "camscanner_vision_pdf_vault", .productivityTime),
        ]
        for anchor in loop345Anchors {
            let found = try XCTUnwrap(
                ArchetypeQuickPreview.archetype(id: anchor.id),
                "Missing canonical anchor \(anchor.label) ('\(anchor.id)')"
            )
            XCTAssertEqual(found.family, anchor.family)
        }

        // 2. Honest iOS hardware gating across iPhone Pro vs iPhone SE budget vs iPad 9th vs Simulator
        let proCaps = Dictionary(
            uniqueKeysWithValues: IosDeviceCapabilityGate.evaluateAll(for: .iphonePro).map { ($0.feature, $0) }
        )
        XCTAssertEqual(proCaps[.liveActivity]?.availability, .hardwareReady)
        XCTAssertEqual(proCaps[.coreHaptics]?.availability, .hardwareReady)
        XCTAssertEqual(proCaps[.appleVisionOcr]?.availability, .hardwareReady)
        XCTAssertEqual(proCaps[.barometer]?.availability, .hardwareReady)
        XCTAssertEqual(proCaps[.secureEnclave]?.availability, .hardwareReady)
        XCTAssertEqual(proCaps[.applePencil]?.availability, .gracefulFallback)
        XCTAssertEqual(proCaps[.applePencil]?.badgeLevel, .partial)

        let seCaps = Dictionary(
            uniqueKeysWithValues: IosDeviceCapabilityGate.evaluateAll(for: .iphoneSeBudget).map { ($0.feature, $0) }
        )
        XCTAssertEqual(seCaps[.liveActivity]?.availability, .gracefulFallback)
        XCTAssertEqual(seCaps[.liveActivity]?.statusLabel, "Lock Screen Only")
        XCTAssertNotEqual(seCaps[.liveActivity]?.badgeLevel, .verified, "iPhone SE must NOT claim Dynamic Island green")
        XCTAssertEqual(seCaps[.secureEnclave]?.availability, .hardwareReady)
        XCTAssertEqual(seCaps[.coreHaptics]?.availability, .hardwareReady)

        let ipad9Caps = Dictionary(
            uniqueKeysWithValues: IosDeviceCapabilityGate.evaluateAll(for: .ipad9thGen).map { ($0.feature, $0) }
        )
        XCTAssertEqual(ipad9Caps[.applePencil]?.availability, .hardwareReady)
        XCTAssertEqual(ipad9Caps[.secureEnclave]?.availability, .hardwareReady)
        XCTAssertEqual(ipad9Caps[.appleVisionOcr]?.availability, .hardwareReady)
        XCTAssertEqual(ipad9Caps[.coreHaptics]?.availability, .gracefulFallback)
        XCTAssertEqual(ipad9Caps[.barometer]?.availability, .gracefulFallback)
        XCTAssertEqual(ipad9Caps[.liveActivity]?.availability, .gracefulFallback)
        XCTAssertNotEqual(ipad9Caps[.coreHaptics]?.badgeLevel, .verified, "iPad 9th Gen lacks Taptic actuator")

        let simCaps = IosDeviceCapabilityGate.evaluateAll(for: .simulator)
        XCTAssertTrue(
            simCaps.allSatisfy { !$0.isHardwareVerified && $0.badgeLevel != .verified },
            "Simulator must NEVER report hardware-verified green badges"
        )

        // Verify Chip #3 reflects honest hardware status on Fantastical (Live Activity)
        let fantasticalPro = LiveUiSculptorState(archetypeId: "fantastical_agenda_timeblock", deviceTier: .iphonePro)
        let fantasticalSe = LiveUiSculptorState(archetypeId: "fantastical_agenda_timeblock", deviceTier: .iphoneSeBudget)
        XCTAssertEqual(fantasticalPro.jepaChips[2].title, "Bind Live Activity")
        XCTAssertEqual(fantasticalSe.jepaChips[2].title, "Local Live Activity Mode")

        // 3. OKLCH / WCAG AA & AAA Contrast Proof (Bear warm_paper + editorial_serif, Toggl swiss_finance, AAA high_legibility)
        let bearTokens = PaletteGenomeOption.warmPaper.tokens
        XCTAssertFalse(bearTokens.isDark)
        XCTAssertGreaterThanOrEqual(bearTokens.minimumTextContrastRatio, 4.5, "Bear warm_paper must clear WCAG AA >= 4.5:1")
        XCTAssertGreaterThanOrEqual(
            PaletteGenomeTokens.wcagContrastRatio(bearTokens.focusRingHex, over: bearTokens.panelHex),
            3.0,
            "Bear warm_paper focus ring must clear WCAG 1.4.11 >= 3.0:1"
        )
        XCTAssertEqual(FontPairGenomeOption.editorialSerif.fontDesign, .serif)

        let togglTokens = PaletteGenomeOption.swissFinance.tokens
        XCTAssertFalse(togglTokens.isDark)
        XCTAssertGreaterThanOrEqual(togglTokens.minimumTextContrastRatio, 4.5, "Toggl swiss_finance must clear WCAG AA >= 4.5:1")
        XCTAssertGreaterThanOrEqual(
            PaletteGenomeTokens.wcagContrastRatio(togglTokens.focusRingHex, over: togglTokens.panelHex),
            3.0,
            "Toggl swiss_finance focus ring must clear WCAG 1.4.11 >= 3.0:1"
        )
        XCTAssertTrue(FontPairGenomeOption.swissFinance.usesTabularDigits)

        let aaaTokens = PaletteGenomeOption.highLegibility.tokens
        XCTAssertGreaterThanOrEqual(aaaTokens.minimumTextContrastRatio, 7.0, "high_legibility must clear WCAG AAA >= 7.0:1")

        // 4. 1Password / PQ Sovereign Wallet: Secure Enclave Gate + Biometric Proof + Live Rust FIPS 203/204 0 B Egress
        let pqArch = try XCTUnwrap(ArchetypeQuickPreview.archetype(id: "sovereign_pq_multisig_vault"))
        XCTAssertEqual(pqArch.highlightedBadge, .secureEnclave)
        let pqProState = LiveUiSculptorState(archetypeId: "sovereign_pq_multisig_vault", deviceTier: .iphonePro)
        XCTAssertEqual(pqProState.jepaChips[2].title, "Bind Secure Enclave")
        let pqSimState = LiveUiSculptorState(archetypeId: "sovereign_pq_multisig_vault", deviceTier: .simulator)
        XCTAssertEqual(pqSimState.jepaChips[2].title, "Local Secure Enclave Mode")

        // Biometric gate fail-closed checks: short nonce rejected + user cancel throws cleanly
        let realGate = AppleBiometricGateService()
        do {
            _ = try await realGate.authenticate(
                nonce: "too_short",
                intentSummary: "reveal_swpq1",
                localizedReason: "Verify PQ Vault"
            )
            XCTFail("Expected invalidChallengeNonce for < 16-char challenge nonce")
        } catch let err as BiometricGateError {
            XCTAssertEqual(err, .invalidChallengeNonce)
        }

        let cancelledDouble = Top17BiometricCancelledDouble()
        do {
            _ = try await cancelledDouble.authenticate(
                nonce: "selfware_top17_pq_nonce_2026_01",
                intentSummary: "approve_prepared_pq_intent",
                localizedReason: "Approve Sovereign PQ Attestation"
            )
            XCTFail("Expected cancelled biometric gate to fail closed")
        } catch let err as BiometricGateError {
            XCTAssertEqual(err, .userCancelled)
        }

        let approvedDouble = Top17FaceIdApprovedDouble()
        let bioProof = try await approvedDouble.authenticate(
            nonce: "selfware_top17_pq_nonce_2026_02",
            intentSummary: "approve_prepared_pq_intent",
            localizedReason: "Approve Sovereign PQ Attestation"
        )
        XCTAssertEqual(bioProof.hsmPosture, "secure_enclave")
        XCTAssertEqual(bioProof.challengeNonce, "selfware_top17_pq_nonce_2026_02")

        // Live Rust FIPS 203/204 identity + ML-DSA-65 signing + strict 0 B cloud egress verification
        let (pqClient, pqDir, pqKc) = try makeIsolatedSovereignClient(label: "pq_wallet")
        defer {
            _ = pqKc.deleteAllHardwareKeys()
            try? FileManager.default.removeItem(at: pqDir)
        }
        let pqIdentityResult = try pqClient.getOrCreatePqIdentity()
        XCTAssertEqual(pqIdentityResult.identity.kem_algorithm, "ML-KEM-768")
        XCTAssertEqual(pqIdentityResult.identity.sig_algorithm, "ML-DSA-65")
        XCTAssertEqual(pqIdentityResult.identity.cloud_bytes_sent, 0)

        XCTAssertNil(pqClient.biometricProofSigner)
        XCTAssertThrowsError(
            try pqClient.signPqChallenge(
                message: "top17-1password-pq-attestation",
                context: "selfware-ios-top17-e2e"
            )
        ) { err in
            XCTAssertEqual(err as? SelfwareCoreError, .biometricProofRequired)
        }
        _ = try pqClient.enrollBiometricP256Key()

        let pqChallenge = try pqClient.signPqChallenge(
            message: "top17-1password-pq-attestation",
            context: "selfware-ios-top17-e2e"
        )
        XCTAssertEqual(pqChallenge.signature_bytes, 3309)
        XCTAssertTrue(
            try SelfwareSubstrateClient.verifyPqSignature(
                verifyingKeyHex: pqChallenge.verifying_key_hex,
                message: "top17-1password-pq-attestation",
                context: "selfware-ios-top17-e2e",
                signatureHex: pqChallenge.signature_hex
            )
        )
        let ledger = try pqClient.privacyLedger()
        XCTAssertEqual(ledger.cloudBytesSent, 0, "PQ wallet operations must emit strictly 0 B cloud egress")
        XCTAssertEqual(ledger.lanBytesSent, 0, "Sovereign air-gap mode must emit strictly 0 B LAN egress")
        XCTAssertTrue(ledger.airGapLocked, "Sovereign bubble must keep airGapLocked=true")
        XCTAssertTrue(ledger.vaultEncrypted, "Sovereign bubble must keep vaultEncrypted=true")

        // Render live 2x Retina PqSovereignWalletView with a prepare-only intent & biometric guard
        let preparedIntent = PqIdentityWalletPayload(
            op: "prepare_attestation",
            prepareOnly: true,
            autonomousSigningAllowed: false,
            requiresBiometricHsm: true,
            signingMode: "secure_enclave",
            confirmationNonce: "selfware_top17_pq_nonce_2026_03",
            pqIdentity: pqIdentityResult.identity,
            cloudEgressBytes: 0
        )
        XCTAssertTrue(preparedIntent.isPrepareOperation)
        XCTAssertFalse(preparedIntent.autonomousSigningAllowed)

        let walletActions = PqSovereignWalletActions(
            onLoadIdentity: { pqIdentityResult.identity },
            onExportRecoveryKey: { _ in throw SelfwareCoreError.backendError("biometric-gated") },
            onSplitShamirShares: { _, _, _ in throw SelfwareCoreError.backendError("biometric-gated") },
            onDecodeShamirShare: { _ in throw SelfwareCoreError.backendError("stub") },
            onReconstructShamirShares: { _, _ in pqIdentityResult.identity },
            onApprovePreparedIntent: { _, _ in "approved_with_faceid" },
            onToggleBurnableSession: { VaultSecurityPayload(op: "security_status", burnableActive: $0) },
            onBurnSessionNow: { VaultSecurityPayload(op: "wipe_ephemeral_session", burnableActive: false) },
            onShredIdentity: { _ in throw SelfwareCoreError.backendError("biometric-gated") }
        )
        let walletView = PqSovereignWalletView(
            actions: walletActions,
            biometricService: approvedDouble,
            initialIdentity: pqIdentityResult.identity,
            pendingWalletIntent: preparedIntent,
            initialVaultSecurity: VaultSecurityPayload(
                op: "security_status",
                status: "security_status_ok",
                burnableActive: false,
                pqIdentity: pqIdentityResult.identity,
                cloudEgressBytes: 0
            ),
            scrollable: false,
            onClose: {}
        )
        .background(SelfwarePalette.canvas)

        _ = try renderAndAuditAppleHig(
            walletView,
            profile: RenderAuditProfile(name: "375pt_pq_wallet", width: 375, dynamicType: .large, layoutDirection: .leftToRight),
            minExpectedTargets: 10,
            label: "PqSovereignWalletView_1Password"
        )

        // 5. Sovereign Voice Mode (ChatGPT-in-Bubble) & Apple Shortcuts Chainer (0 B cloud egress)
        let unavailableSpeech = AppleOfflineSpeechService(
            locale: Locale(identifier: "en_US"),
            capabilityProbe: Top17OfflineSpeechProbe(recognizerAvailable: true, onDeviceSupported: false)
        )
        XCTAssertEqual(unavailableSpeech.cloudEgressBytes, 0)
        XCTAssertThrowsError(try unavailableSpeech.makeStrictOnDeviceRecognitionRequest()) { err in
            guard case OfflineSpeechError.onDeviceModelUnavailable = err else {
                return XCTFail("Expected fail-closed onDeviceModelUnavailable, got \(err)")
            }
        }
        let startResult = unavailableSpeech.startOfflineListening()
        if case .failure(.onDeviceModelUnavailable) = startResult {
            // Expected fail-closed behavior: NEVER silently falls back to Apple cloud STT
        } else {
            XCTFail("Expected startOfflineListening to fail closed when offline STT model is missing")
        }

        let offlineSpeech = AppleOfflineSpeechService(
            locale: Locale(identifier: "en_US"),
            capabilityProbe: Top17OfflineSpeechProbe(recognizerAvailable: true, onDeviceSupported: true)
        )
        let strictReq = try offlineSpeech.makeStrictOnDeviceRecognitionRequest()
        XCTAssertTrue(strictReq.requiresOnDeviceRecognition, "Offline STT request MUST enforce requiresOnDeviceRecognition=true")
        XCTAssertEqual(offlineSpeech.cloudEgressBytes, 0)

        var capturedUtterance: String?
        offlineSpeech.onFinalTranscript = { capturedUtterance = $0 }
        offlineSpeech.ingestOfflineTranscriptForTesting("do number 2", isFinal: true)
        let parsedChipNum = try XCTUnwrap(
            JepaNextStepChip.parseVoiceSelectionNumber(try XCTUnwrap(capturedUtterance))
        )
        XCTAssertEqual(parsedChipNum, 2)

        // Drive Apple Shortcuts chainer (`apple_home_matter_scene_hub`) & Sovereign Voice Mode via voice chip selection
        var shortcutStudio = LiveUiSculptorState(archetypeId: "apple_home_matter_scene_hub", deviceTier: .ipad9thGen)
        let tVoice0 = CFAbsoluteTimeGetCurrent()
        let appliedShortcutChip = shortcutStudio.applyJepaChip(number: parsedChipNum)
        let voiceMutationMs = (CFAbsoluteTimeGetCurrent() - tVoice0) * 1000.0
        XCTAssertNotNil(appliedShortcutChip)
        XCTAssertLessThan(voiceMutationMs, 16.0)
        XCTAssertEqual(shortcutStudio.current.addedObjects.count, 1)

        // Local Apple Vision OCR fast_ocr_layout (`0 B` egress, `untrusted_ocr = true`)
        let receiptPng = try AppleLocalVisionOcrEngine.renderSyntheticReceiptPngData(
            text: "TOGGL TRACK BILLABLE\nTOTAL 5H 20M"
        )
        let ocrOutcome = try AppleLocalVisionOcrEngine().recognizeFastOcrLayout(
            imageData: receiptPng,
            captureKind: "invoice_scan",
            accuracy: .fast
        )
        XCTAssertEqual(ocrOutcome.cloudEgressBytes, 0)
        XCTAssertEqual(ocrOutcome.digest.cloudEgressBytes, 0)
        XCTAssertTrue(ocrOutcome.digest.untrustedOcr, "Vision OCR must always be quarantined as untrusted_ocr=true")

        // 6. Strict Zero-Egress Local VFS (3-Tier Router) & Signed `.swzip` Export Sandbox Invariants
        let tier1Paths: [(String, SovereignVfsViewerKind, Bool)] = [
            ("notes/bear_tags.md", .codeDiffViewer, false),
            ("exports/toggl_billable.csv", .csvTableViewer, false),
            ("scans/camscanner_contract.pdf", .pdfKitJsDisabledViewer, false),
            ("scans/whiteboard.png", .imageExifScrubViewer, true),
            ("exports/sovereign_productivity.swzip", .safeZipInspectViewer, false),
            ("voice/sovereign_brief.m4a", .audioOfflineViewer, false),
        ]
        for (path, expectedViewer, expectedExifScrub) in tier1Paths {
            let decision = SovereignVfsSafeViewerRouter.classify(path: path)
            XCTAssertEqual(decision.viewer, expectedViewer, "Unexpected VFS viewer for '\(path)'")
            XCTAssertEqual(decision.tier, .tier1NativeSovereign)
            XCTAssertTrue(decision.allowedInSandbox)
            XCTAssertFalse(decision.requiresEgressWarning)
            XCTAssertTrue(decision.javascriptDisabled)
            XCTAssertEqual(decision.exifScrubRequired, expectedExifScrub)
            XCTAssertEqual(decision.cloudEgressBytes, 0)
        }

        let outlookDocx = SovereignVfsSafeViewerRouter.classify(path: "outlook/q4_roadmap.docx")
        XCTAssertEqual(outlookDocx.viewer, .quickLookWithEgressWarning)
        XCTAssertEqual(outlookDocx.tier, .tier2ExternalWithEgressWarning)
        XCTAssertTrue(outlookDocx.requiresEgressWarning)
        XCTAssertFalse(outlookDocx.allowedInSandbox)
        XCTAssertEqual(outlookDocx.cloudEgressBytes, 0)

        let hardBlockedPaths = [
            "../../etc/passwd",
            "secrets/.env",
            "vault/recovery.swpq1",
            "scripts/shortcut_payload.sh",
            "dropper/app.ipa",
            "phish/outlook_login.html",
            "xss/vector.svg",
        ]
        for blockedPath in hardBlockedPaths {
            let decision = SovereignVfsSafeViewerRouter.classify(path: blockedPath)
            XCTAssertEqual(decision.viewer, .hardBlocked, "Expected hard-block for '\(blockedPath)'")
            XCTAssertEqual(decision.tier, .tier3HardBlocked)
            XCTAssertFalse(decision.allowedInSandbox)
            XCTAssertEqual(decision.cloudEgressBytes, 0)
        }

        // Validated `.swzip` export package inside `/exports/` + fail-closed negative guards
        let tempRoot = FileManager.default.temporaryDirectory
            .appendingPathComponent("selfware-top17-share-\(UUID().uuidString)", isDirectory: true)
        let exportsDir = tempRoot.appendingPathComponent("exports", isDirectory: true)
        try FileManager.default.createDirectory(at: exportsDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tempRoot) }

        let swzipURL = exportsDir.appendingPathComponent("top17_sovereign_bundle.swzip")
        let zipMagic = Data([0x50, 0x4B, 0x03, 0x04, 0x14, 0x00, 0x00, 0x00])
        try zipMagic.write(to: swzipURL)

        let validPkg = try WorkspaceSharePackage(
            validatedBundleURL: swzipURL,
            workspaceId: "ws_top17_productivity",
            fileCount: 10,
            byteSize: UInt64(zipMagic.count),
            mlDsa65SignaturePrefix: "f0e1d2c3b4a5968778695a4b",
            dlpClean: true,
            dlpFindingsCount: 0,
            cloudEgressBytes: 0,
            exportsRootDirectory: exportsDir,
            verifyOnDiskZipHeader: true
        )
        XCTAssertTrue(validPkg.isReadyToShare)
        XCTAssertEqual(validPkg.sovereignBadgeLabel, "DLP Clean · 0 B Cloud Egress")
        XCTAssertEqual(validPkg.sovereignBadgeLevel, .verified)
        let sharePayload = try validPkg.buildShareLinkPayload()
        XCTAssertEqual(sharePayload.cloudEgressBytes, 0)
        XCTAssertEqual(sharePayload.utTypeIdentifier, "design.selfware.swzip")

        // Fail-closed share rejections: non-zero egress, DLP violation, outside `/exports/`, secret filename
        XCTAssertThrowsError(
            try WorkspaceSharePackage(
                validatedBundleURL: swzipURL,
                workspaceId: "egress_leak",
                fileCount: 1,
                byteSize: 64,
                mlDsa65SignaturePrefix: "deadbeef",
                dlpClean: true,
                dlpFindingsCount: 0,
                cloudEgressBytes: 1,
                exportsRootDirectory: exportsDir
            )
        ) { err in
            guard case WorkspaceShareError.nonZeroCloudEgressBlocked(1) = err else {
                return XCTFail("Expected nonZeroCloudEgressBlocked(1), got \(err)")
            }
        }
        XCTAssertThrowsError(
            try WorkspaceSharePackage(
                validatedBundleURL: swzipURL,
                workspaceId: "dlp_dirty",
                fileCount: 1,
                byteSize: 64,
                mlDsa65SignaturePrefix: "deadbeef",
                dlpClean: false,
                dlpFindingsCount: 1,
                cloudEgressBytes: 0,
                exportsRootDirectory: exportsDir
            )
        ) { err in
            guard case WorkspaceShareError.dlpViolationBlocked = err else {
                return XCTFail("Expected dlpViolationBlocked, got \(err)")
            }
        }
        XCTAssertThrowsError(
            try WorkspaceSharePackage(
                validatedBundleURL: tempRoot.appendingPathComponent("outside.swzip"),
                workspaceId: "escape",
                fileCount: 1,
                byteSize: 64,
                mlDsa65SignaturePrefix: "deadbeef",
                exportsRootDirectory: exportsDir
            )
        ) { err in
            guard case WorkspaceShareError.outsideExportsSandbox = err else {
                return XCTFail("Expected outsideExportsSandbox, got \(err)")
            }
        }
        XCTAssertThrowsError(
            try WorkspaceSharePackage(
                validatedBundleURL: exportsDir.appendingPathComponent("swpq1_master.swzip"),
                workspaceId: "secret_key",
                fileCount: 1,
                byteSize: 64,
                mlDsa65SignaturePrefix: "deadbeef",
                exportsRootDirectory: exportsDir
            )
        ) { err in
            guard case WorkspaceShareError.forbiddenSecretFilename = err else {
                return XCTFail("Expected forbiddenSecretFilename, got \(err)")
            }
        }

        // 7. Render 2x Retina LiveUiSculptorCanvasView across Super-Loop 3, 4 & 5 anchors (iPhone Pro / SE / iPad 9th AX4)
        let loop345Canvases: [(String, LiveUiSculptorState, RenderAuditProfile)] = [
            (
                "Fantastical_iPhonePro_375pt",
                fantasticalPro,
                RenderAuditProfile(name: "375pt_pro", width: 375, dynamicType: .large, layoutDirection: .leftToRight)
            ),
            (
                "PQ_1Password_iPhoneSE_375pt",
                LiveUiSculptorState(archetypeId: "sovereign_pq_multisig_vault", deviceTier: .iphoneSeBudget),
                RenderAuditProfile(name: "375pt_se", width: 375, dynamicType: .large, layoutDirection: .leftToRight)
            ),
            (
                "AppleShortcuts_iPad9th_375pt_AX4",
                shortcutStudio,
                RenderAuditProfile(name: "375pt_AX4_ipad9", width: 375, dynamicType: .accessibility4, layoutDirection: .leftToRight)
            ),
        ]
        for (label, state, profile) in loop345Canvases {
            _ = try renderAndAuditAppleHig(
                LiveUiSculptorCanvasView(initialState: state, scrollable: false),
                profile: profile,
                minExpectedTargets: 40,
                label: label
            )
        }

        print(
            String(
                format: "[Top17 iOS Test 2] Super-Loops 3-5 verified | voiceChip=%.4f ms | ocr=%.2f ms | PQ cloud_bytes_sent=0 B | VFS & .swzip 0 B PASS",
                voiceMutationMs,
                ocrOutcome.digest.elapsedMs
            )
        )
    }
}
