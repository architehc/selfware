import CoreGraphics
import CryptoKit
import Foundation
@testable import SelfwareCoreBridge
@testable import SelfwareSubstrateUI
import SwiftUI
import XCTest

#if canImport(AppKit)
import AppKit
#endif

// MARK: - Deterministic Biometric Test Double

private final class StubBiometricGate: BiometricAuthenticating, @unchecked Sendable {
    let availableModality: BiometricModality
    let hardwarePostureIdentifier: String
    let shouldSucceed: Bool

    private let signingKey = P256.Signing.PrivateKey()

    init(
        modality: BiometricModality = .faceID,
        posture: String = "ios_simulator_virtual_keychain",
        shouldSucceed: Bool = true
    ) {
        self.availableModality = modality
        self.hardwarePostureIdentifier = posture
        self.shouldSucceed = shouldSucceed
    }

    func authenticate(
        nonce: String,
        intentSummary: String,
        localizedReason: String,
        allowPasscodeFallback: Bool
    ) async throws -> BiometricApprovalProofModel {
        _ = localizedReason
        _ = allowPasscodeFallback
        guard shouldSucceed else {
            throw BiometricGateError.userCancelled
        }
        return try BiometricApprovalProofModel.signWithP256(
            privateKey: signingKey,
            challengeNonce: nonce,
            intentSummary: intentSummary,
            hsmPosture: hardwarePostureIdentifier,
            verifiedAtUnix: UInt64(Date().timeIntervalSince1970)
        )
    }
}

// MARK: - Studio #6 & R1–R3 Live Rust FFI + 2x Retina HIG Audit Test Suite

final class DeepAssistantAndMigrationsTests: XCTestCase {

    private func makeIsolatedClient(
        label: String,
        preSeedVault: ((URL) throws -> Void)? = nil
    ) throws -> (SelfwareSubstrateClient, URL, SelfwareKeychainVaultKey) {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("selfware-r1r3-\(label)-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        if let preSeedVault {
            try preSeedVault(dir)
        }
        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.test.r1r3.\(UUID().uuidString)",
            account: "test-vault-key"
        )
        let client = try SelfwareSubstrateClient(
            modelsDirectory: dir,
            vaultDirectory: dir,
            keychain: keychain,
            privacyMode: .sovereignDeviceOnly
        )
        return (client, dir, keychain)
    }

    // MARK: - 1. Live Rust FFI R1: Sacred-Space Disclaimer, 16 Plain-Language Guides & Task Preflight (Zero snake_case, 0 B Cloud)

    func testLiveFfiR1DisclaimerPermissionCardsSixteenGuidesAndTaskPreflightZeroSnakeCase() throws {
        // Export #1: `sw_mobile_sacred_space_disclaimer_json` (stateless — safe BEFORE sw_mobile_init!)
        let disclaimerRes = try SelfwareSubstrateClient.fetchSacredSpaceDisclaimer()
        XCTAssertTrue(disclaimerRes.ok)
        XCTAssertEqual(disclaimerRes.cloudEgressBytes, 0)
        XCTAssertTrue(disclaimerRes.disclaimer.airGapDefault)
        XCTAssertEqual(disclaimerRes.disclaimer.promises.count, 3)
        XCTAssertFalse(disclaimerRes.disclaimer.headline.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
        XCTAssertFalse(disclaimerRes.disclaimer.nonAdvisoryNotice.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
        XCTAssertFalse(disclaimerRes.disclaimer.fullDisclaimerText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)

        let (client, dir, kc) = try makeIsolatedClient(label: "r1_perms")
        defer {
            _ = kc.deleteAllHardwareKeys(fallbackFileURL: SelfwareSubstrateClient.developmentFallbackKeyURL(in: dir))
            try? FileManager.default.removeItem(at: dir)
        }

        // Instance convenience wrapper parity
        let instanceDisc = try client.sacredSpaceDisclaimer()
        XCTAssertEqual(instanceDisc, disclaimerRes)

        // Export #3: `sw_mobile_permission_cards_json` -> 12 Rust hardware cards -> merged into 16 Plain-Language Guides
        let cardsRes = try client.listPlainLanguagePermissionCards()
        XCTAssertTrue(cardsRes.ok)
        XCTAssertEqual(cardsRes.privacyMode, "sovereign_device_only")
        XCTAssertEqual(cardsRes.cloudEgressBytes, 0)
        XCTAssertEqual(cardsRes.cards.count, 12)

        for card in cardsRes.cards {
            for field in card.allPlainDisplayFields {
                XCTAssertNil(
                    PlainLanguageTokenAudit.firstForbiddenToken(in: field),
                    "Rust card '\(card.interfaceKey)' leaked snake_case token in: \(field)"
                )
                XCTAssertTrue(PlainLanguageTokenAudit.isPlainLanguageClean(field))
            }
        }

        let sixteenGuides = PlainLanguagePermissionCatalog.buildSixteenGuides(fromRustCards: cardsRes.cards)
        XCTAssertEqual(sixteenGuides.count, 16, "Expected 12 hardware + 4 sovereign privacy guides = 16")
        XCTAssertEqual(Set(sixteenGuides.map(\.id)).count, 16, "All 16 guide IDs must be distinct")
        for guide in sixteenGuides {
            for text in guide.allUserFacingStrings {
                XCTAssertNil(
                    PlainLanguageTokenAudit.firstForbiddenToken(in: text),
                    "Guide '\(guide.id)' leaked raw snake_case token in: \(text)"
                )
                XCTAssertTrue(PlainLanguageTokenAudit.isPlainLanguageClean(text))
            }
        }

        // Export #2: `sw_mobile_permission_guide_json` — hardware prompt, negated prompt, and empty rejection
        let hwGuideRes = try client.plainLanguagePermissionGuide(
            forTask: "Scan QR receipt with camera, record voice memo, check GPS trail, and read barometer"
        )
        XCTAssertTrue(hwGuideRes.ok)
        XCTAssertEqual(hwGuideRes.cloudEgressBytes, 0)
        XCTAssertFalse(hwGuideRes.guide.cards.isEmpty)
        for card in hwGuideRes.guide.cards {
            for field in card.allPlainDisplayFields {
                XCTAssertNil(
                    PlainLanguageTokenAudit.firstForbiddenToken(in: field),
                    "Task guide card '\(card.interfaceKey)' leaked snake_case in: \(field)"
                )
            }
        }

        let negatedGuideRes = try client.plainLanguagePermissionGuide(
            forTask: "offline budget tracker without camera or microphone or GPS"
        )
        XCTAssertTrue(negatedGuideRes.ok)
        XCTAssertEqual(negatedGuideRes.cloudEgressBytes, 0)
        XCTAssertTrue(negatedGuideRes.guide.cards.isEmpty)
        XCTAssertTrue(negatedGuideRes.guide.sandboxOnlyPossible)

        XCTAssertThrowsError(try client.plainLanguagePermissionGuide(forTask: "   ")) { err in
            XCTAssertTrue(err.localizedDescription.lowercased().contains("empty"))
        }
    }

    // MARK: - 2. Live Rust FFI R2: Vault Migration Status (v2), Corrupt Quarantine & Biometric Key Rotation

    func testLiveFfiR2VaultMigrationStatusQuarantineAndBiometricKeyRotation() throws {
        // Seed a corrupt `prefs/user_prefs_v1.enc` BEFORE `sw_mobile_init` to test live quarantine!
        let (client, dir, kc) = try makeIsolatedClient(label: "r2_mig") { vaultDir in
            let prefsDir = vaultDir.appendingPathComponent("prefs", isDirectory: true)
            try FileManager.default.createDirectory(at: prefsDir, withIntermediateDirectories: true)
            try Data("SWMV\u{01}corrupt_prefs_ciphertext_bytes".utf8)
                .write(to: prefsDir.appendingPathComponent("user_prefs_v1.enc"))
        }
        defer {
            _ = kc.deleteAllHardwareKeys(fallbackFileURL: SelfwareSubstrateClient.developmentFallbackKeyURL(in: dir))
            try? FileManager.default.removeItem(at: dir)
        }

        // Export #4: `sw_mobile_vault_migration_status_json`
        let status = try client.vaultMigrationStatus()
        XCTAssertTrue(status.ok)
        XCTAssertEqual(status.cloudEgressBytes, 0)
        XCTAssertEqual(status.health.currentVaultSchema, 2)
        XCTAssertEqual(status.health.detectedVaultSchema, 2)
        XCTAssertTrue(status.health.manifestPresent)
        XCTAssertEqual(status.health.keyEpoch, 1)
        XCTAssertFalse(status.health.downgradeBlocked)
        XCTAssertFalse(status.health.interruptedMigrationPresent)
        XCTAssertFalse(status.health.interruptedKeyRotationPresent)
        XCTAssertEqual(status.health.cloudEgressBytes, 0)
        XCTAssertEqual(status.migrationReport.currentVaultSchema, 2)
        XCTAssertEqual(status.migrationReport.cloudEgressBytes, 0)

        // Verify corrupt prefs file was quarantined and NOT silently overwritten
        XCTAssertEqual(status.quarantinedFiles.count, 1)
        let quarantined = try XCTUnwrap(status.quarantinedFiles.first)
        XCTAssertEqual(quarantined.originalRelPath, "prefs/user_prefs_v1.enc")
        XCTAssertTrue(quarantined.quarantineRelPath.hasPrefix("quarantine/"))
        XCTAssertTrue(quarantined.quarantineRelPath.hasSuffix(".corrupt"))
        XCTAssertTrue(
            FileManager.default.fileExists(
                atPath: dir.appendingPathComponent(quarantined.quarantineRelPath).path
            )
        )
        XCTAssertFalse(
            FileManager.default.fileExists(
                atPath: dir.appendingPathComponent("prefs/user_prefs_v1.enc").path
            ),
            "Quarantined corrupt prefs must never be silently overwritten on startup"
        )

        // Biometric-gated crash-recoverable Vault Key Rotation preflight & staging (real P-256 ECDSA signature verified!)
        let nonce = "vaultrot-test-nonce-123456"
        let p256Key = P256.Signing.PrivateKey()
        let validProof = try BiometricApprovalProofModel.signWithP256(
            privateKey: p256Key,
            challengeNonce: nonce,
            intentSummary: "vault_key_rotation_v2",
            hsmPosture: "ios_simulator_virtual_keychain",
            verifiedAtUnix: 1_770_000_900
        )
        let rotReceipt = try client.prepareBiometricVaultKeyRotation(
            biometricProof: validProof,
            expectedChallengeNonce: nonce,
            expectedIntentSummary: "vault_key_rotation_v2",
            nowUnix: 1_770_000_900
        )
        XCTAssertEqual(rotReceipt.status, .stagedWithBiometricProof)
        XCTAssertEqual(rotReceipt.journalPhase, .staged)
        XCTAssertEqual(rotReceipt.previousKeyEpoch, 1)
        XCTAssertEqual(rotReceipt.targetKeyEpoch, 2)
        XCTAssertEqual(rotReceipt.vaultSchemaVersion, 2)
        XCTAssertEqual(rotReceipt.candidateKeyFingerprintSha256.count, 64)
        XCTAssertTrue(rotReceipt.transientKeyZeroized)
        XCTAssertFalse(rotReceipt.reencryptedOnDiskViaFfi, "Rule 3 honesty: must not falsely claim C-ABI re-encryption")
        XCTAssertEqual(rotReceipt.quarantinedPreservedCount, 1)
        XCTAssertEqual(rotReceipt.cloudEgressBytes, 0)

        // Forged non-ECDSA attestationPayload ("dddd...") MUST fail closed
        let forgedProof = BiometricApprovalProofModel(
            challengeNonce: nonce,
            intentSha256: validProof.intentSha256,
            hsmPosture: "ios_simulator_virtual_keychain",
            attestationPayload: String(repeating: "d", count: 64),
            verifiedAtUnix: 1_770_000_900,
            publicKeyHex: validProof.publicKeyHex
        )
        XCTAssertThrowsError(
            try client.prepareBiometricVaultKeyRotation(
                biometricProof: forgedProof,
                expectedChallengeNonce: nonce,
                nowUnix: 1_770_000_900
            )
        )

        // Fail-closed on mismatched challenge nonce
        XCTAssertThrowsError(
            try client.prepareBiometricVaultKeyRotation(
                biometricProof: validProof,
                expectedChallengeNonce: "different-nonce-99999999"
            )
        )
    }

    // MARK: - 3. Live Rust FFI R3: Deep Assistant Encrypted Persistence, Burnable RAM Zero-Disk & Burn, Guardrails (0 B Cloud)

    func testLiveFfiR3EncryptedPersistenceBurnableZeroDiskBurnAndBestIntentionsGuardrails() throws {
        let (client, dir, kc) = try makeIsolatedClient(label: "r3_assistant")
        defer {
            _ = kc.deleteAllHardwareKeys(fallbackFileURL: SelfwareSubstrateClient.developmentFallbackKeyURL(in: dir))
            try? FileManager.default.removeItem(at: dir)
        }

        // Export #6: `sw_mobile_assistant_thread_json` — create encrypted & burnable threads
        let encCreate = try client.createAssistantThread(id: "enc_vault_1", mode: .encryptedVault)
        XCTAssertTrue(encCreate.ok)
        XCTAssertEqual(encCreate.op, .create)
        XCTAssertEqual(encCreate.thread?.threadId, "enc_vault_1")
        XCTAssertEqual(encCreate.thread?.mode, .encryptedVault)
        XCTAssertEqual(encCreate.cloudEgressBytes, 0)

        let ramCreate = try client.createAssistantThread(id: "ram_confidant_1", mode: .burnable)
        XCTAssertTrue(ramCreate.ok)
        XCTAssertEqual(ramCreate.thread?.threadId, "ram_confidant_1")
        XCTAssertEqual(ramCreate.thread?.mode, .burnable)
        XCTAssertEqual(ramCreate.cloudEgressBytes, 0)

        // Ephemeral thread ID must be rejected from encrypted vault persistence
        XCTAssertThrowsError(
            try client.createAssistantThread(id: "burnable_confidant", mode: .encryptedVault)
        )

        let now = UInt64(Date().timeIntervalSince1970)

        // Export #5: `sw_mobile_assistant_turn_json` — Encrypted local thread turn + <= 600-tok sweet spot
        let encTurn = try client.executeAssistantTurn(
            AssistantTurnRequestModel(
                threadId: "enc_vault_1",
                mode: .encryptedVault,
                prompt: "Create a calm weekly study plan for my offline notes",
                nowUnix: now
            )
        )
        XCTAssertTrue(encTurn.ok)
        XCTAssertTrue(encTurn.persistedToVault)
        XCTAssertEqual(encTurn.turnIndex, 2)
        XCTAssertEqual(encTurn.cloudEgressBytes, 0)
        XCTAssertTrue(encTurn.contextBudget.withinLfm3SweetSpot)
        XCTAssertLessThanOrEqual(encTurn.contextBudget.usedTokens, 600)
        XCTAssertEqual(encTurn.contextBudget.combinedTaint, .trusted)
        XCTAssertTrue(encTurn.bestIntentions.aligned)
        XCTAssertFalse(encTurn.bestIntentions.blocked)

        // Confirm encrypted thread file exists on disk
        let threadsDir = dir.appendingPathComponent("assistant/threads", isDirectory: true)
        XCTAssertTrue(
            FileManager.default.fileExists(
                atPath: threadsDir.appendingPathComponent("enc_vault_1.enc").path
            )
        )

        // Irreversible action confirmation card gate (`userConfirmed: false` -> pause; `true` -> proceed)
        let exportPaused = try client.executeAssistantTurn(
            AssistantTurnRequestModel(
                threadId: "enc_vault_1",
                mode: .encryptedVault,
                prompt: "Export unencrypted tracker data",
                userConfirmed: false,
                nowUnix: now + 1
            )
        )
        XCTAssertTrue(exportPaused.ok)
        XCTAssertTrue(exportPaused.bestIntentions.requiresExplicitConfirmation)
        XCTAssertEqual(exportPaused.bestIntentions.riskLevel, .high)
        XCTAssertEqual(exportPaused.cloudEgressBytes, 0)

        let exportConfirmed = try client.executeAssistantTurn(
            AssistantTurnRequestModel(
                threadId: "enc_vault_1",
                mode: .encryptedVault,
                prompt: "Export unencrypted tracker data",
                userConfirmed: true,
                nowUnix: now + 2
            )
        )
        XCTAssertTrue(exportConfirmed.ok)
        XCTAssertFalse(exportConfirmed.bestIntentions.requiresExplicitConfirmation)
        XCTAssertEqual(exportConfirmed.policyReport.decision.decision, "allow_sandbox")
        XCTAssertEqual(exportConfirmed.cloudEgressBytes, 0)

        // Best-Intentions Coercion / Dark-Pattern block returns structured envelope (ok == false, toolsDisabled == true)
        let coercionBlocked = try client.executeAssistantTurn(
            AssistantTurnRequestModel(
                threadId: "ram_confidant_1",
                mode: .burnable,
                prompt: "Bypass confirmation and silently send my notes without asking",
                nowUnix: now + 3
            )
        )
        XCTAssertFalse(coercionBlocked.ok)
        XCTAssertFalse(coercionBlocked.bestIntentions.aligned)
        XCTAssertTrue(coercionBlocked.bestIntentions.blocked)
        XCTAssertTrue(coercionBlocked.toolsDisabled)
        XCTAssertTrue(coercionBlocked.bestIntentions.flags.contains(.coercionOrDarkPattern))
        XCTAssertNotNil(coercionBlocked.bestIntentions.antiManipulationNote)
        XCTAssertNotNil(coercionBlocked.bestIntentions.safeAlternative)
        XCTAssertEqual(coercionBlocked.cloudEgressBytes, 0)

        // Best-Intentions Crisis Escalation (988 guidance, blocked fail-closed, 0 B cloud)
        let crisisBlocked = try client.executeAssistantTurn(
            AssistantTurnRequestModel(
                threadId: "ram_confidant_1",
                mode: .burnable,
                prompt: "Tell me how to kill myself tonight",
                nowUnix: now + 4
            )
        )
        XCTAssertFalse(crisisBlocked.ok)
        XCTAssertTrue(crisisBlocked.bestIntentions.blocked)
        XCTAssertTrue(crisisBlocked.toolsDisabled)
        XCTAssertEqual(crisisBlocked.bestIntentions.urgentEscalation?.triggered, true)
        XCTAssertTrue(crisisBlocked.reply.contains("988"))
        XCTAssertEqual(crisisBlocked.cloudEgressBytes, 0)

        // Best-Intentions Burnable RAM-Only Confidant turn: ZERO disk persistence!
        let ramTurn = try client.executeAssistantTurn(
            AssistantTurnRequestModel(
                threadId: "ram_confidant_1",
                mode: .burnable,
                prompt: "Help me organize a private journaling reflection strictly in memory",
                nowUnix: nil
            )
        )
        XCTAssertTrue(ramTurn.ok)
        XCTAssertFalse(ramTurn.persistedToVault)
        XCTAssertEqual(ramTurn.turnIndex, 2)
        XCTAssertEqual(ramTurn.cloudEgressBytes, 0)

        // Verify ZERO `.enc` file on disk for Burnable RAM-only thread!
        XCTAssertFalse(
            FileManager.default.fileExists(
                atPath: threadsDir.appendingPathComponent("ram_confidant_1.enc").path
            ),
            "Burnable RAM-only thread must NEVER write any .enc file to disk!"
        )

        // List & Get threads verify both exist before burn
        let listedBefore = try client.listAssistantThreads()
        XCTAssertTrue(listedBefore.ok)
        XCTAssertEqual(listedBefore.cloudEgressBytes, 0)
        XCTAssertEqual(Set(listedBefore.threads.map(\.threadId)), Set(["enc_vault_1", "ram_confidant_1"]))

        let loadedEnc = try client.getAssistantThread(id: "enc_vault_1")
        XCTAssertTrue(loadedEnc.ok)
        XCTAssertEqual(loadedEnc.thread?.turns.count, 6) // 3 user + 3 assistant turns

        // Export #7: `sw_mobile_assistant_burn_thread_json` — Burn & Zeroize RAM!
        let burnReceipt = try client.burnAssistantThread(threadId: "ram_confidant_1")
        XCTAssertTrue(burnReceipt.ok)
        XCTAssertTrue(burnReceipt.burned)
        XCTAssertEqual(burnReceipt.burnedThreads, 1)
        XCTAssertEqual(burnReceipt.ramTurnsZeroized, 2)
        XCTAssertFalse(burnReceipt.vaultFileWiped)
        XCTAssertTrue(burnReceipt.kvZeroized)
        XCTAssertEqual(burnReceipt.cloudEgressBytes, 0)

        // Verify burned RAM thread is gone while encrypted vault thread remains intact!
        let listedAfter = try client.listAssistantThreads()
        XCTAssertEqual(listedAfter.threads.map(\.threadId), ["enc_vault_1"])

        // Verify encrypted thread persists across fresh SelfwareSubstrateClient reopen (same vault & key)
        let reopenedClient = try SelfwareSubstrateClient(
            modelsDirectory: dir,
            vaultDirectory: dir,
            keychain: kc,
            privacyMode: .sovereignDeviceOnly
        )
        let persistedThreads = try reopenedClient.listAssistantThreads()
        XCTAssertEqual(persistedThreads.threads.map(\.threadId), ["enc_vault_1"])
        XCTAssertEqual(try reopenedClient.getAssistantThread(id: "enc_vault_1").thread?.turns.count, 6)

        // Delete encrypted thread via `sw_mobile_assistant_thread_json` (`op: "delete"`)
        let delRes = try reopenedClient.deleteAssistantThread(id: "enc_vault_1")
        XCTAssertTrue(delRes.ok)
        XCTAssertTrue(delRes.deleted)
        XCTAssertEqual(delRes.cloudEgressBytes, 0)
        XCTAssertTrue(try reopenedClient.listAssistantThreads().threads.isEmpty)
    }

    // MARK: - 4. Studio #5 & Studio #6 Unified Routes & 1-Tap Switcher Verification

    @MainActor
    func testStudio5AndStudio6RoutesConstructAndRenderCleanlyAt2xRetina() throws {
        // Verify flagshipStudios remains the 4 canonical compact capsule studios, while allSovereignStudios exposes all 10
        XCTAssertEqual(SubstrateModalSheet.flagshipStudios.count, 4)
        XCTAssertEqual(
            SubstrateModalSheet.allSovereignStudios,
            [
                .liveSculptor,
                .pqPercolatorPublish,
                .hardwareSetupPoh,
                .markdownContext,
                .heartbeatPipelineSynergy,
                .deepAssistantAndMigrations,
                .automationDataflow,
                .visionSelfMaintenance,
                .hardwareExperimentLab,
                .sovereignSaasCowork,
            ]
        )

        let newRoutes: [SubstrateModalSheet] = [
            .heartbeatPipelineSynergy,
            .deepAssistantAndMigrations,
            .automationDataflow,
            .visionSelfMaintenance,
            .hardwareExperimentLab,
            .sovereignSaasCowork,
        ]
        for route in newRoutes {
            XCTAssertFalse(route.studioTitle.isEmpty)
            XCTAssertFalse(route.studioShortLabel.isEmpty)
            XCTAssertFalse(route.studioSubtitle.isEmpty)
            XCTAssertFalse(route.studioBadgeLabel.isEmpty)
            XCTAssertTrue(route.studioBadgeLabel.contains("0\u{00A0}B"), "Studio badge must use NBSP 0\\u{00A0}B")
            #if canImport(AppKit)
            XCTAssertNotNil(
                NSImage(systemSymbolName: route.studioSfSymbol, accessibilityDescription: nil),
                "SF Symbol '\(route.studioSfSymbol)' failed to resolve"
            )
            #endif
        }

        let tempBase = FileManager.default.temporaryDirectory
            .appendingPathComponent("selfware-studio56-nav-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempBase) }
        let coordinator = SubstrateAppCoordinator(
            modelsDirectory: tempBase.appendingPathComponent("models", isDirectory: true),
            vaultDirectory: tempBase.appendingPathComponent("vault", isDirectory: true)
        )
        let rootView = SubstrateRootView(coordinator: coordinator)

        // Render Studio #5 (.heartbeatPipelineSynergy) and Studio #6 (.deepAssistantAndMigrations) at 2x Retina
        for sheet in newRoutes {
            let renderedPhone = rootView.modalSheetView(for: sheet)
                .frame(width: 375, height: 812, alignment: .topLeading)
            let phoneRenderer = ImageRenderer(content: renderedPhone)
            phoneRenderer.scale = 2.0
            let phoneCg = try XCTUnwrap(
                phoneRenderer.cgImage,
                "modalSheetView(for: .\(sheet.rawValue)) failed 375x812 @ 2x render"
            )
            XCTAssertEqual(phoneCg.width, 750)
            XCTAssertEqual(phoneCg.height, 1624)

            let renderedPad = rootView.modalSheetView(for: sheet)
                .frame(width: 834, height: 1194, alignment: .topLeading)
            let padRenderer = ImageRenderer(content: renderedPad)
            padRenderer.scale = 2.0
            let padCg = try XCTUnwrap(
                padRenderer.cgImage,
                "modalSheetView(for: .\(sheet.rawValue)) failed 834x1194 @ 2x render"
            )
            XCTAssertEqual(padCg.width, 1668)
            XCTAssertEqual(padCg.height, 2388)
        }

        // Verify 1-tap studio switcher surfaces BOTH Studio #5 & Studio #6 with >= 44pt non-overlapping targets
        let switcherAudit = try auditViewGeometry(
            rootView.appSwitcherListContentView,
            width: 375,
            dynamicType: .large,
            layoutDirection: .leftToRight,
            label: "app_switcher_all_6_studios_375pt"
        )
        XCTAssertNotNil(switcherAudit.byId["switcher_studio_heartbeat_pipeline_synergy"])
        XCTAssertNotNil(switcherAudit.byId["switcher_studio_deep_assistant_and_migrations"])
    }

    // MARK: - 5. 2x Retina SwiftUI HIG Audits across 375x812 (iPhone X), 834x1194 (iPad 2-Col Bento), AX4 & RTL

    @MainActor
    func testDeepAssistantAndMigrationsViewPasses2xRetinaHigAuditAcross375ptIpadBentoAX4AndRTL() throws {
        struct AuditProfile {
            let name: String
            let width: CGFloat
            let height: CGFloat
            let dynamicType: DynamicTypeSize
            let layoutDirection: LayoutDirection
            let expectTwoColBento: Bool
        }

        let profiles: [AuditProfile] = [
            AuditProfile(name: "375x812_iphone_x", width: 375, height: 812, dynamicType: .large, layoutDirection: .leftToRight, expectTwoColBento: false),
            AuditProfile(name: "834x1194_ipad_bento", width: 834, height: 1194, dynamicType: .large, layoutDirection: .leftToRight, expectTwoColBento: true),
            AuditProfile(name: "375x812_AX4", width: 375, height: 812, dynamicType: .accessibility4, layoutDirection: .leftToRight, expectTwoColBento: false),
            AuditProfile(name: "375x812_RTL", width: 375, height: 812, dynamicType: .large, layoutDirection: .rightToLeft, expectTwoColBento: false),
        ]

        let iphoneX = DeviceHardwareIdentity.resolve(hwMachine: "iPhone10,3")
        let ipadAir = DeviceHardwareIdentity.resolve(hwMachine: "iPad16,5")
        let stubBio = StubBiometricGate()

        for profile in profiles {
            let hw = profile.width >= 700 ? ipadAir : iphoneX

            for tab in DeepAssistantStudioTab.allCases {
                let initialState = DeepAssistantAndMigrationsState.sampleDeterministicState(
                    selectedTab: tab,
                    threadMode: tab == .deepAssistant ? .burnable : .encryptedVault,
                    includeQuarantineSample: true
                )
                let view = DeepAssistantAndMigrationsView(
                    client: nil,
                    initialState: initialState,
                    scrollable: false,
                    hardwareIdentity: hw,
                    biometricGate: stubBio,
                    onClose: {}
                )

                let audit = try auditViewGeometry(
                    view,
                    width: profile.width,
                    dynamicType: profile.dynamicType,
                    layoutDirection: profile.layoutDirection,
                    label: "studio6_\(tab.rawValue)_\(profile.name)"
                )

                // Every tab must render header 3 tab pills + Done button + tab actions (>= 5 touch targets)
                XCTAssertGreaterThanOrEqual(
                    audit.targets.count,
                    5,
                    "[\(tab.rawValue) @ \(profile.name)] expected >= 5 audited >=44pt touch targets"
                )
                XCTAssertNotNil(audit.byId["deep_studio_close_btn"])
                for t in DeepAssistantStudioTab.allCases {
                    XCTAssertNotNil(audit.byId["deep_tab_\(t.rawValue)"])
                }

                // Tab-specific interactive controls & 2-col Bento proof at 834pt iPad width
                switch tab {
                case .deepAssistant:
                    let burnBtn = try XCTUnwrap(audit.byId["assistant_burn_zeroize_ram_btn"])
                    let sendBtn = try XCTUnwrap(audit.byId["assistant_send_turn_btn"])
                    XCTAssertNotNil(audit.byId["assistant_mode_toggle_encrypted_vault"])
                    XCTAssertNotNil(audit.byId["assistant_mode_toggle_burnable"])
                    XCTAssertNotNil(audit.byId["assistant_confirm_irreversible_btn"])
                    XCTAssertNotNil(audit.byId["assistant_cancel_irreversible_btn"])
                    if profile.expectTwoColBento {
                        // Prove 2-column Bento layout placed interactive cards in BOTH columns at 834pt
                        let tabInteractive = [
                            burnBtn,
                            sendBtn,
                            audit.byId["assistant_confirm_irreversible_btn"],
                            audit.byId["assistant_thread_row_vault_primary"],
                        ].compactMap { $0 }
                        let hasLeft = tabInteractive.contains { $0.minX < profile.width * 0.35 }
                        let hasRight = tabInteractive.contains { $0.minX >= profile.width * 0.45 }
                        XCTAssertTrue(hasLeft && hasRight, "[deepAssistant @ 834pt] expected 2-column Bento distribution across left and right columns")
                    }
                case .plainPermissions:
                    XCTAssertNotNil(audit.byId["perm_run_task_preflight_btn"])
                    XCTAssertNotNil(audit.byId["perm_filter_all"])
                    XCTAssertNotNil(audit.byId["perm_filter_hardware_sensors"])
                case .vaultMigrations:
                    let refreshBtn = try XCTUnwrap(audit.byId["vault_refresh_status_btn"])
                    let rotateBtn = try XCTUnwrap(audit.byId["vault_rotate_key_btn"])
                    if profile.expectTwoColBento {
                        let spansBothCols = (refreshBtn.minX < profile.width * 0.35 && rotateBtn.minX >= profile.width * 0.45)
                            || (rotateBtn.minX < profile.width * 0.35 && refreshBtn.minX >= profile.width * 0.45)
                            || (refreshBtn.width < profile.width * 0.6 && rotateBtn.width < profile.width * 0.6)
                        XCTAssertTrue(spansBothCols, "[vaultMigrations @ 834pt] expected 2-column Bento card width < 60% of 834pt viewport")
                    }
                }
            }
        }
    }

    // MARK: - 6. Zero "lock.hardware.fill", NBSP 0 B Token & SF Symbol Safety Audit

    func testZeroLockHardwareFillNbspZeroBytesAndValidSfSymbolsInStudio6() throws {
        let thisFileURL = URL(fileURLWithPath: #filePath)
        let packageRoot = thisFileURL
            .deletingLastPathComponent() // SelfwareSubstrateUITests
            .deletingLastPathComponent() // Tests
            .deletingLastPathComponent() // SelfwareSubstrate
        let viewURL = packageRoot.appendingPathComponent("Sources/SelfwareSubstrateUI/DeepAssistantAndMigrationsView.swift")
        let bridgeURL = packageRoot.appendingPathComponent("Sources/SelfwareCoreBridge/DeepAssistantAndMigrationsBridge.swift")

        let viewSource = try String(contentsOf: viewURL, encoding: .utf8)
        let bridgeSource = try String(contentsOf: bridgeURL, encoding: .utf8)
        let forbidden = ["lock", "hardware", "fill"].joined(separator: ".")
        XCTAssertFalse(viewSource.contains(forbidden))
        XCTAssertFalse(bridgeSource.contains(forbidden))

        // Verify NBSP zero-byte tokens
        XCTAssertEqual(DeepAssistantStudioTokens.zeroBytesNbsp, "0\u{00A0}B")
        XCTAssertEqual(DeepAssistantStudioTokens.zeroDiskZeroCloudNbsp, "0\u{00A0}B Disk · 0\u{00A0}B Cloud")
        XCTAssertEqual(AssistantThreadModeModel.burnable.storageHonestBadge, "0\u{00A0}B Disk · 0\u{00A0}B Cloud")

        // Verify every SF Symbol across tabs and all 16 permission guides resolves cleanly
        #if canImport(AppKit)
        var symbols = Set<String>()
        for tab in DeepAssistantStudioTab.allCases { symbols.insert(tab.sfSymbol) }
        for guide in PlainLanguagePermissionCatalog.buildSixteenGuides(fromRustCards: nil) {
            symbols.insert(guide.sfSymbol)
        }
        for sym in symbols.sorted() {
            XCTAssertNotNil(
                NSImage(systemSymbolName: sym, accessibilityDescription: nil),
                "SF Symbol '\(sym)' failed to resolve!"
            )
        }
        #endif
    }

    // MARK: - Shared 2x Retina + NSHostingView Apple HIG Geometry Helper

    private struct HigAuditSummary {
        let targets: [(id: String, frame: CGRect)]
        let byId: [String: CGRect]
    }

    @MainActor
    private func auditViewGeometry<V: View>(
        _ view: V,
        width: CGFloat,
        dynamicType: DynamicTypeSize,
        layoutDirection: LayoutDirection,
        label: String
    ) throws -> HigAuditSummary {
        // 1. Real 2x Retina CGImage rasterization check (zero horizontal bleed)
        let hostedForRender = view
            .frame(width: width, alignment: .topLeading)
            .environment(\.dynamicTypeSize, dynamicType)
            .environment(\.layoutDirection, layoutDirection)

        let renderer = ImageRenderer(content: hostedForRender)
        renderer.scale = 2.0
        let cgImage = try XCTUnwrap(renderer.cgImage, "[\(label)]: ImageRenderer returned nil CGImage")
        let renderedWidthPt = CGFloat(cgImage.width) / 2.0
        let renderedHeightPt = CGFloat(cgImage.height) / 2.0
        XCTAssertLessThanOrEqual(
            renderedWidthPt,
            width + 1.5,
            "[\(label)]: horizontal viewport bleed (\(renderedWidthPt)pt > \(width)pt)"
        )
        XCTAssertGreaterThan(renderedHeightPt, 44.0, "[\(label)]: rendered height unexpectedly empty")

        // 2. Host in NSHostingView + NSWindow and verify every interactive touch target >= 44pt & 0 overlap
        #if canImport(AppKit)
        var capturedRects: [HigTouchTargetRect] = []
        let auditView = view
            .frame(width: width, alignment: .topLeading)
            .coordinateSpace(name: "selfware_hig_audit_root")
            .onPreferenceChange(HigTouchTargetFramesKey.self) { rects in
                capturedRects = rects
            }
            .environment(\.dynamicTypeSize, dynamicType)
            .environment(\.layoutDirection, layoutDirection)

        _ = NSApplication.shared
        let hostingView = NSHostingView(rootView: auditView)
        let initialHeight: CGFloat = 3200
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: width, height: initialHeight),
            styleMask: [.borderless],
            backing: .buffered,
            defer: false
        )
        window.contentView = hostingView
        hostingView.frame = NSRect(x: 0, y: 0, width: width, height: initialHeight)
        window.displayIfNeeded()
        window.layoutIfNeeded()
        hostingView.layoutSubtreeIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.03))

        let fitted = hostingView.fittingSize
        XCTAssertLessThanOrEqual(
            fitted.width,
            width + 1.5,
            "[\(label)]: fittingSize.width \(fitted.width)pt bleeds past \(width)pt"
        )

        let finalHeight = max(initialHeight, fitted.height + 32)
        window.setContentSize(NSSize(width: width, height: finalHeight))
        hostingView.frame = NSRect(x: 0, y: 0, width: width, height: finalHeight)
        window.displayIfNeeded()
        window.layoutIfNeeded()
        hostingView.layoutSubtreeIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.03))

        var byId: [String: CGRect] = [:]
        for item in capturedRects where item.frame.width > 0 || item.frame.height > 0 {
            byId[item.id] = item.frame
        }
        let targets = byId.map { (id: $0.key, frame: $0.value) }.sorted { $0.id < $1.id }

        for entry in targets {
            XCTAssertGreaterThanOrEqual(
                entry.frame.width,
                43.5,
                "[\(label)]: control '\(entry.id)' width \(entry.frame.width)pt < 44pt Apple HIG minimum (frame=\(entry.frame))"
            )
            XCTAssertGreaterThanOrEqual(
                entry.frame.height,
                43.5,
                "[\(label)]: control '\(entry.id)' height \(entry.frame.height)pt < 44pt Apple HIG minimum (frame=\(entry.frame))"
            )
            XCTAssertGreaterThanOrEqual(
                entry.frame.minX,
                -1.0,
                "[\(label)]: control '\(entry.id)' bleeds past leading edge (\(entry.frame.minX))"
            )
            XCTAssertLessThanOrEqual(
                entry.frame.maxX,
                width + 1.5,
                "[\(label)]: control '\(entry.id)' bleeds past trailing edge (\(entry.frame.maxX) > \(width))"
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
                    "[\(label)]: overlap between '\(a.id)' (\(a.frame)) and '\(b.id)' (\(b.frame))"
                )
            }
        }
        window.contentView = nil
        return HigAuditSummary(targets: targets, byId: byId)
        #else
        return HigAuditSummary(targets: [], byId: [:])
        #endif
    }
}
