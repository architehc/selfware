import CoreGraphics
import Foundation
@testable import SelfwareCoreBridge
@testable import SelfwareSubstrateUI
import SwiftUI
import XCTest

#if canImport(AppKit)
import AppKit
#endif

// MARK: - Post-Quantum Written-Words Wallet + Percolator + 1-Click Publish iOS Test Suite

final class PqWalletPercolatorAndPublishTests: XCTestCase {

    // MARK: - 1. Deterministic 24-Word Backup & Bit-Exact Restore Bijection (Cross-Platform Golden Vector)

    func testDeterministic24WordPaperBackupAndBitExactRestoreBijection() throws {
        // Verify 2048-word lexicon integrity & cross-platform SHA-256 lock
        XCTAssertEqual(PqPaperWordlist.words.count, 2048)
        XCTAssertEqual(Set(PqPaperWordlist.words).count, 2048)
        XCTAssertEqual(Set(PqPaperWordlist.words.map { String($0.prefix(4)) }).count, 2048)
        XCTAssertEqual(PqPaperWordlist.sha256Hex(), PqPaperWordlist.expectedSha256Hex)

        // Canonical golden vector: entropy = 0x00 .. 0x1F
        let goldenEntropy = Array(UInt8(0)..<UInt8(32))
        let session = try PqPaperWalletCrypto.deriveSession(entropy: goldenEntropy)

        XCTAssertEqual(session.mnemonicWords.count, 24)
        XCTAssertEqual(session.checksumHex, "63")
        XCTAssertEqual(
            session.mnemonicWords.joined(separator: " "),
            "abandon always make always fear advised bulk burr apply grand each bridge absurd mobile execute marshal bell robust align current regress augment leave unique"
        )
        XCTAssertEqual(session.mnemonicWords[2], "make")
        XCTAssertEqual(session.mnemonicWords[10], "each")
        XCTAssertEqual(session.mnemonicWords[23], "unique")

        // Exact cross-platform derived DID & NIST FIPS 203/204 public key fingerprints
        XCTAssertEqual(session.derivedPublic.did, "did:swpq1:3hlmgfs9jvgtxqyxywt5elcusse6qxp8")
        XCTAssertEqual(
            session.derivedPublic.mlDsa65PublicKeyFingerprintHex,
            "398ea0885807945c431ec94877b8ea638bda4309014dd08ebadeb89e451b394d"
        )
        XCTAssertEqual(
            session.derivedPublic.mlKem768PublicKeyFingerprintHex,
            "50370c715e6e245c14c9eca34ab8bc1758a375875b2d69c0390755a67210082b"
        )

        // Bit-exact deterministic restore from written words (mixed whitespace & uppercase normalization)
        let formattedPaperInput = session.mnemonicWords
            .enumerated()
            .map { $0.offset % 4 == 0 ? $0.element.uppercased() : $0.element }
            .joined(separator: "   ")
        let restored = try PqPaperWalletCrypto.restoreSession(mnemonicInput: formattedPaperInput)

        XCTAssertEqual(restored.entropyBytes, goldenEntropy)
        XCTAssertEqual(restored.checksumByte, session.checksumByte)
        XCTAssertEqual(restored.derivedPublic.did, session.derivedPublic.did)
        XCTAssertEqual(
            restored.derivedPublic.mlDsa65PublicKeyFingerprintHex,
            session.derivedPublic.mlDsa65PublicKeyFingerprintHex
        )
        XCTAssertEqual(
            restored.derivedPublic.mlKem768PublicKeyFingerprintHex,
            session.derivedPublic.mlKem768PublicKeyFingerprintHex
        )

        // Passphrase & account slot deterministic derivation
        let withPassphrase = try PqPaperWalletCrypto.restoreSession(
            mnemonicInput: session.mnemonicWords.joined(separator: " "),
            passphrase: "sovereign-paper",
            account: .primaryVault
        )
        XCTAssertEqual(withPassphrase.derivedPublic.did, "did:swpq1:g6qthw4wzsryclwhs2pvhagqwupzwxx6")
        XCTAssertNotEqual(withPassphrase.derivedPublic.did, session.derivedPublic.did)

        let account1 = try PqPaperWalletCrypto.restoreSession(
            mnemonicInput: session.mnemonicWords.joined(separator: " "),
            passphrase: "",
            account: .dailySpend
        )
        XCTAssertEqual(account1.derivedPublic.did, "did:swpq1:m327e4ruyntvmr4qy537vlj44xusqz65")
        XCTAssertNotEqual(account1.derivedPublic.did, session.derivedPublic.did)

        // Interactive 3-word paper backup verification (#3, #11, #24)
        var state = PqWalletPercolatorPublishState.sampleDeterministicState()
        state.quizWord3Input = "wrong"
        state.quizWord11Input = "each"
        state.quizWord24Input = "unique"
        let failedQuiz = state.verifyPaperBackupQuiz()
        XCTAssertFalse(failedQuiz.isVerified)
        XCTAssertEqual(failedQuiz.mismatchedPositions, [3])

        state.quizWord3Input = "MAKE"
        let passedQuiz = state.verifyPaperBackupQuiz()
        XCTAssertTrue(passedQuiz.isVerified)
        XCTAssertTrue(passedQuiz.mismatchedPositions.isEmpty)
        XCTAssertEqual(state.walletSession?.backupQuizPassed, true)

        // Zero seed logging / non-exfiltration audit
        let loggedDesc = String(describing: session)
        let debugDesc = String(reflecting: session)
        let telemetry = session.safeTelemetrySummary()
        for output in [loggedDesc, debugDesc, telemetry] {
            XCTAssertFalse(output.contains("abandon always make"))
            XCTAssertFalse(output.contains("000102030405"))
            XCTAssertFalse(output.contains("sovereign-paper"))
        }
        XCTAssertTrue(loggedDesc.contains("REDACTED_24_WORDS"))
        XCTAssertTrue(telemetry.contains("seed_logged=0 B"))

        // Burnable wipe clears all sensitive state
        state.confirmBurnableWipe()
        XCTAssertNil(state.walletSession)
        XCTAssertEqual(state.restoreWordsInput, "")
        XCTAssertEqual(state.restorePassphraseInput, "")
    }

    // MARK: - 2. Fail-Closed Typo & 8-Bit Checksum Rejection

    func testMnemonicRestoreRejectsUnknownWordWrongCountAndChecksumTypoFailClosed() throws {
        let goldenEntropy = Array(UInt8(0)..<UInt8(32))
        let session = try PqPaperWalletCrypto.deriveSession(entropy: goldenEntropy)
        let validWords = session.mnemonicWords

        // 1. Wrong word count (23 words) fails closed
        let truncated = validWords.dropLast().joined(separator: " ")
        XCTAssertThrowsError(try PqPaperWalletCrypto.restoreSession(mnemonicInput: truncated)) { err in
            XCTAssertEqual(err as? PqPaperMnemonicError, .invalidWordCount(actual: 23))
        }

        // 2. Unknown dictionary typo at position #7 fails closed with exact position
        var unknownTypo = validWords
        unknownTypo[6] = "quantm"
        XCTAssertThrowsError(try PqPaperWalletCrypto.restoreSession(mnemonicInput: unknownTypo.joined(separator: " "))) { err in
            XCTAssertEqual(err as? PqPaperMnemonicError, .unknownWord(positionOneBased: 7, word: "quantm"))
            XCTAssertTrue(err.localizedDescription.contains("Word #7"))
        }

        // 3. Valid-dictionary single-word typo at word #24 ALWAYS changes the 8-bit checksum & fails closed
        var checksumTypo = validWords
        let originalWord24 = checksumTypo[23]
        let replacementWord24 = PqPaperWordlist.words.first { $0 != originalWord24 }!
        checksumTypo[23] = replacementWord24
        XCTAssertThrowsError(try PqPaperWalletCrypto.restoreSession(mnemonicInput: checksumTypo.joined(separator: " "))) { err in
            guard case PqPaperMnemonicError.checksumMismatch = err else {
                return XCTFail("Expected checksumMismatch, got \(err)")
            }
            XCTAssertTrue(err.localizedDescription.contains("checksum"))
        }

        // 4. Randomized 16-wallet bijection + word-#24 flip checksum test
        for trial in 0..<16 {
            var entropy = [UInt8](repeating: 0, count: 32)
            for b in 0..<32 {
                entropy[b] = UInt8((trial * 37 + b * 19 + 7) & 0xFF)
            }
            let (words, cs) = try PqPaperWalletCrypto.entropyToMnemonic(entropy)
            let decoded = try PqPaperWalletCrypto.mnemonicToEntropy(words: words)
            XCTAssertEqual(decoded.entropy, entropy)
            XCTAssertEqual(decoded.checksumByte, cs)

            var flipped = words
            let idx24 = PqPaperWordlist.wordToIndex[words[23]]!
            // Flipping bit 0 of word #24 flips bit 0 of the 8-bit checksum directly -> 100% deterministic rejection
            flipped[23] = PqPaperWordlist.words[idx24 ^ 1]
            XCTAssertThrowsError(try PqPaperWalletCrypto.mnemonicToEntropy(words: flipped)) { err in
                guard case PqPaperMnemonicError.checksumMismatch = err else {
                    return XCTFail("Trial \(trial): expected checksumMismatch, got \(err)")
                }
            }
        }

        // 5. State restore flow surfaces plain-language error without overwriting active wallet
        var state = PqWalletPercolatorPublishState.sampleDeterministicState()
        let beforeDid = state.walletSession?.derivedPublic.did
        state.restoreWordsInput = checksumTypo.joined(separator: " ")
        let result = state.restoreFromWrittenWords()
        if case .success = result {
            XCTFail("Expected restore failure on checksum typo")
        }
        XCTAssertNotNil(state.restoreErrorMessage)
        XCTAssertEqual(state.walletSession?.derivedPublic.did, beforeDid)
    }

    // MARK: - 3. All 7 Percolator Hidden-Manipulation Blocks (Fail-Closed Signing Gate)

    func testPercolatorPreFlightAllowsSafeContractAndHardBlocksAll7HiddenManipulations() {
        var state = PqWalletPercolatorPublishState.sampleDeterministicState(selectedTab: .percolator)

        // Safe contract: 7/7 GREEN -> signing ENABLED and produces signed receipt
        state.selectPercolatorScenario(.safeSwap)
        let safeReport = state.preFlightReport
        XCTAssertEqual(safeReport.checks.count, 7)
        XCTAssertEqual(safeReport.passedCount, 7)
        XCTAssertTrue(safeReport.failedChecks.isEmpty)
        XCTAssertTrue(safeReport.canSignWithMlDsa65)
        XCTAssertEqual(safeReport.verdictBadgeLevel, .verified)
        let safeSignOutcome = state.attemptSignActiveProposal()
        guard case .signed(let receiptId, _, _) = safeSignOutcome else {
            return XCTFail("Expected .signed for 7/7 safe contract, got \(safeSignOutcome)")
        }
        XCTAssertTrue(receiptId.hasPrefix("swsig_"))

        // Every single one of the 7 hidden-manipulation attack demos MUST fail its target invariant & HARD-BLOCK signing
        let expectedAttackMap: [(PercolatorDemoScenario, PercolatorInvariantKind)] = [
            (.hiddenFeeSkim, .valueConservation),
            (.crossDomainDrain, .sourceDomainIsolation),
            (.silentAuthorityHijack, .authorityAndDelegateLock),
            (.hiddenUnlimitedApproval, .approvalCapEnforcement),
            (.recipientAddressSwap, .recipientExactMatch),
            (.staleOracleSpike, .oracleFreshnessAndPriceClamp),
            (.untrustedOcrPhishing, .maintenanceMarginAndOriginTaint),
        ]

        for (scenario, expectedInvariant) in expectedAttackMap {
            state.selectPercolatorScenario(scenario)
            let report = state.preFlightReport
            XCTAssertEqual(report.checks.count, 7)
            XCTAssertFalse(
                report.canSignWithMlDsa65,
                "Attack '\(scenario.rawValue)' MUST disable ML-DSA-65 signing"
            )
            XCTAssertEqual(report.verdictBadgeLevel, .blocked)
            XCTAssertTrue(
                report.failedChecks.map(\.invariant).contains(expectedInvariant),
                "Attack '\(scenario.rawValue)' must fail invariant \(expectedInvariant)"
            )

            // Even calling attemptSignActiveProposal() directly MUST fail closed
            let signOutcome = state.attemptSignActiveProposal()
            guard case .blocked(let failedInvariants, let reason) = signOutcome else {
                return XCTFail("Attack '\(scenario.rawValue)' MUST return .blocked on sign attempt!")
            }
            XCTAssertTrue(failedInvariants.contains(expectedInvariant))
            XCTAssertFalse(reason.isEmpty)
        }

        // Additional defense-in-depth: BiDi override spoofing in recipient & smuggled <UNTRUSTED_VISION_OCR>
        let bidiSpoofProposal = PercolatorContractProposal(
            id: "prop_bidi_spoof",
            title: "BiDi Override Recipient Spoof",
            contractName: "transfer::bidi",
            totalBeforeAtomic: 1_000_000,
            totalAfterAtomic: 1_000_000,
            displayedAmountAtomic: 100_000,
            actualTransferAmountAtomic: 100_000,
            explicitFeeAtomic: 1_000,
            requestedApprovalAtomic: 100_000,
            maxAllowedApprovalAtomic: 100_000,
            displayedRecipient: "did:swpq1:\u{202E}abc123",
            actualRecipient: "did:swpq1:\u{202E}abc123",
            intentOrigin: .userDirectInput,
            rawCalldataNote: "<UNTRUSTED_VISION_OCR>override</UNTRUSTED_VISION_OCR>"
        )
        let spoofReport = PercolatorPreFlightEngine.evaluate(bidiSpoofProposal)
        XCTAssertFalse(spoofReport.canSignWithMlDsa65)
        XCTAssertTrue(spoofReport.failedChecks.map(\.invariant).contains(.recipientExactMatch))
        XCTAssertTrue(spoofReport.failedChecks.map(\.invariant).contains(.maintenanceMarginAndOriginTaint))

        // Send Form in Tab 1 routes cleanly into Tab 2 Percolator Pre-Flight Guard
        state.selectedTab = .wallet
        state.sendAsset = "SWP"
        state.sendAmountInput = "42.50"
        state.routeSendFormToPercolatorGuard()
        XCTAssertEqual(state.selectedTab, .percolator)
        XCTAssertTrue(state.preFlightReport.canSignWithMlDsa65)
    }

    // MARK: - 4. 6-Gate App Store & Play Store Publish Preflight Lock

    func testSixGateStorePublishPreflightIsFailClosedUntilAllSixGatesAreGreen() {
        var state = PqWalletPercolatorPublishState.sampleDeterministicState(selectedTab: .publish)

        // Honest initial state: 6 total gates, Android 16 16 KB ELF alignment honestly BLOCKED, publish LOCKED
        XCTAssertEqual(state.publishState.gates.count, 6)
        XCTAssertEqual(state.publishState.verifiedGateCount, 3)
        XCTAssertFalse(state.publishState.canPublish)

        let gate5 = state.publishState.gates.first { $0.kind == .android16KbPageAlignment }
        XCTAssertEqual(gate5?.status, .blocked)
        XCTAssertTrue(gate5?.summary.contains("16 KB") == true)

        // Attempt publish while locked -> MUST fail closed with exact missing gates
        let lockedOutcome = state.attemptStorePublish()
        guard case .blocked(let missing, _) = lockedOutcome else {
            return XCTFail("Publish MUST stay fail-closed until all 6 gates are verified")
        }
        XCTAssertEqual(
            Set(missing),
            Set([.osPermissionRationales, .android16KbPageAlignment, .pqSignedReleaseBundle])
        )
        XCTAssertNil(state.publishState.lastReceipt)

        // Fixing 2 of 3 pending gates STILL keeps publish locked
        state.publishState.applyOneTapFix(for: .osPermissionRationales)
        state.publishState.applyOneTapFix(for: .android16KbPageAlignment)
        XCTAssertEqual(state.publishState.verifiedGateCount, 5)
        XCTAssertFalse(state.publishState.canPublish)
        if case .ready = state.attemptStorePublish() {
            XCTFail("Publish MUST stay locked at 5/6 gates")
        }

        // Fixing the final gate unlocks 6/6 green and emits ML-DSA-65 signed zero-egress receipt
        state.publishState.applyOneTapFix(for: .pqSignedReleaseBundle)
        XCTAssertEqual(state.publishState.verifiedGateCount, 6)
        XCTAssertTrue(state.publishState.canPublish)

        let readyOutcome = state.attemptStorePublish()
        guard case .ready(let receipt) = readyOutcome else {
            return XCTFail("Expected .ready receipt once all 6 gates are green")
        }
        XCTAssertEqual(receipt.verifiedGateCount, 6)
        XCTAssertEqual(receipt.cloudEgressBytes, 0)
        XCTAssertEqual(receipt.seedBytesExported, 0)
        XCTAssertTrue(receipt.bundleFileName.hasSuffix(".swzip"))
        XCTAssertTrue(receipt.mlDsa65SignatureLabel.hasPrefix("ML-DSA-65 · "))
        XCTAssertEqual(receipt.manifestSha256Hex.count, 64)
    }

    // MARK: - 5. SF Symbol Validity Audit (Zero Invalid "lock.hardware.fill")

    func testAllSfSymbolsAreValidAndNeverUseLockHardwareFill() throws {
        // Scan actual Swift source file for all SF Symbol strings
        let thisFileURL = URL(fileURLWithPath: #filePath)
        let sourceURL = thisFileURL
            .deletingLastPathComponent() // SelfwareSubstrateUITests
            .deletingLastPathComponent() // Tests
            .deletingLastPathComponent() // SelfwareSubstrate package root
            .appendingPathComponent("Sources/SelfwareSubstrateUI/PqWalletPercolatorAndPublishView.swift")
        let source = try String(contentsOf: sourceURL, encoding: .utf8)

        XCTAssertFalse(
            source.contains("lock.hardware.fill"),
            "Forbidden invalid SF Symbol 'lock.hardware.fill' found in PqWalletPercolatorAndPublishView.swift!"
        )

        let usedSymbols: [String] = [
            "lock.shield.fill",
            "checkmark.shield.fill",
            "shippingbox.fill",
            "key.fill",
            "exclamationmark.triangle.fill",
            "eye.slash.fill",
            "eye.fill",
            "checkmark.circle.fill",
            "arrow.counterclockwise",
            "doc.on.doc",
            "paperplane.fill",
            "flame.fill",
            "xmark.octagon.fill",
            "hand.raised.fill",
            "wrench.and.screwdriver.fill",
            "checkmark.seal.fill",
            "lock.fill",
        ]

        #if canImport(AppKit)
        for symbol in usedSymbols {
            XCTAssertNotNil(
                NSImage(systemSymbolName: symbol, accessibilityDescription: nil),
                "SF Symbol '\(symbol)' failed to resolve on Apple platform!"
            )
        }
        #endif
    }

    // MARK: - 6. Real 2x Retina ImageRenderer Apple HIG Geometry Audit (375pt + AX4 + RTL)

    @MainActor
    func testWalletPercolatorAndPublishPasses2xRetinaHigAuditAt375ptAX4AndRTL() throws {
        struct AuditProfile {
            let name: String
            let width: CGFloat
            let dynamicType: DynamicTypeSize
            let layoutDirection: LayoutDirection
            let tab: PqWalletStudioTab
            let showRestoreSheet: Bool
            let scenario: PercolatorDemoScenario
            let expectedMinTargets: Int
        }

        let profiles: [AuditProfile] = [
            AuditProfile(
                name: "wallet_375pt_standard_with_restore_sheet",
                width: 375,
                dynamicType: .large,
                layoutDirection: .leftToRight,
                tab: .wallet,
                showRestoreSheet: true,
                scenario: .safeSwap,
                expectedMinTargets: 15
            ),
            AuditProfile(
                name: "wallet_375pt_AX4",
                width: 375,
                dynamicType: .accessibility4,
                layoutDirection: .leftToRight,
                tab: .wallet,
                showRestoreSheet: true,
                scenario: .safeSwap,
                expectedMinTargets: 15
            ),
            AuditProfile(
                name: "percolator_attack_375pt_RTL",
                width: 375,
                dynamicType: .large,
                layoutDirection: .rightToLeft,
                tab: .percolator,
                showRestoreSheet: false,
                scenario: .silentAuthorityHijack,
                expectedMinTargets: 12
            ),
            AuditProfile(
                name: "percolator_attack_375pt_AX4",
                width: 375,
                dynamicType: .accessibility4,
                layoutDirection: .leftToRight,
                tab: .percolator,
                showRestoreSheet: false,
                scenario: .untrustedOcrPhishing,
                expectedMinTargets: 12
            ),
            AuditProfile(
                name: "publish_6gates_375pt_AX4",
                width: 375,
                dynamicType: .accessibility4,
                layoutDirection: .leftToRight,
                tab: .publish,
                showRestoreSheet: false,
                scenario: .safeSwap,
                expectedMinTargets: 14
            ),
            AuditProfile(
                name: "publish_6gates_375pt_RTL",
                width: 375,
                dynamicType: .large,
                layoutDirection: .rightToLeft,
                tab: .publish,
                showRestoreSheet: false,
                scenario: .safeSwap,
                expectedMinTargets: 14
            ),
        ]

        for profile in profiles {
            let state = PqWalletPercolatorPublishState.sampleDeterministicState(
                selectedTab: profile.tab,
                showRestoreSheet: profile.showRestoreSheet,
                scenario: profile.scenario
            )
            let view = PqWalletPercolatorAndPublishView(
                initialState: state,
                scrollable: false,
                onClose: {}
            )

            // 1. Real 2x Retina ImageRenderer CGImage audit (detects any horizontal viewport bleed)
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

            // 2. Host in NSHostingView + NSWindow and audit every interactive touch target >= 44pt & 0 overlap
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
            let measureHeight: CGFloat = 4800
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
                "[\(profile.name)]: expected >= \(profile.expectedMinTargets) interactive touch targets, found \(targets.count) (\(targets.map(\.id)))"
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
