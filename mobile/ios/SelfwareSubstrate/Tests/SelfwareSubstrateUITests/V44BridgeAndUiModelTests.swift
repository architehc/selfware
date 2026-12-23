import Foundation
@testable import SelfwareCoreBridge
@testable import SelfwareSubstrateUI
import SwiftUI
import XCTest

final class V44BridgeAndUiModelTests: XCTestCase {
    private func makeIsolatedClient(label: String) throws -> (SelfwareSubstrateClient, URL, SelfwareKeychainVaultKey) {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("selfware-v44-\(label)-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.test.v44.\(UUID().uuidString)",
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

    // MARK: - V44SubstrateModels & VoiceCommandResult Decoding

    func testVoiceCommandResultDecodesStandardAndCriticalClarificationPayloads() throws {
        let lowRiskJson = """
        {
          "ok": true,
          "tool": "ask_clarification",
          "substrate_tool": "ask_clarification",
          "inference_mode": "offline_deterministic",
          "spoken_reply": "Which currency should I use?",
          "substrate_result": {
            "domain": "currency",
            "question": "Which currency should I use?",
            "options": ["USD", "EUR", "GBP", "JPY", "CHF"],
            "risk_level": "low",
            "requires_biometric": false,
            "dismissible": true,
            "confirmation_nonce": "swconf_0123456789abcdef",
            "pending_tool": "create_micro_app",
            "pending_target": "expense_tracker"
          }
        }
        """
        let lowResult = try JSONDecoder().decode(VoiceCommandResult.self, from: Data(lowRiskJson.utf8))
        XCTAssertTrue(lowResult.ok)
        XCTAssertFalse(lowResult.safetyAbstained)
        let lowPayload = try XCTUnwrap(lowResult.clarificationPayload)
        XCTAssertEqual(lowPayload.domain, "currency")
        XCTAssertEqual(lowPayload.options, ["USD", "EUR", "GBP", "JPY"]) // clamped <= 4
        XCTAssertFalse(lowPayload.isBiometricGated)
        XCTAssertTrue(lowPayload.dismissible)

        let criticalJson = """
        {
          "ok": true,
          "tool": "ask_clarification",
          "inference_mode": "offline_deterministic",
          "spoken_reply": "Confirm permanent vault deletion?",
          "substrate_result": {
            "domain": "destructive_confirm",
            "question": "Permanently delete encrypted records?",
            "options": ["Delete Forever"],
            "risk_level": "low",
            "requires_biometric": false,
            "dismissible": true,
            "confirmation_nonce": "swconf_fedcba9876543210",
            "pending_tool": "wipe_vault",
            "pending_target": "expense_tracker"
          }
        }
        """
        let criticalResult = try JSONDecoder().decode(VoiceCommandResult.self, from: Data(criticalJson.utf8))
        let criticalPayload = try XCTUnwrap(criticalResult.clarificationPayload)
        XCTAssertTrue(criticalPayload.isBiometricGated)
        XCTAssertTrue(criticalPayload.requiresBiometric)
        XCTAssertFalse(criticalPayload.dismissible)
        XCTAssertEqual(criticalPayload.riskLevel, "critical")
    }

    func testVoiceCommandResultDecodesSafetyAbstentionPqWalletVaultSecurityAndChain() throws {
        let abstainedJson = """
        {
          "ok": true,
          "tool": "none_safety_abstained",
          "safety_abstained": true,
          "abstained_reason": "REFUSED[wallet_phishing]: Untrusted payload cannot trigger PQ wallet signing.",
          "inference_mode": "offline_deterministic",
          "spoken_reply": "Refused locally."
        }
        """
        let abstained = try JSONDecoder().decode(VoiceCommandResult.self, from: Data(abstainedJson.utf8))
        XCTAssertTrue(abstained.safetyAbstained)
        XCTAssertEqual(
            abstained.abstainedReason,
            "REFUSED[wallet_phishing]: Untrusted payload cannot trigger PQ wallet signing."
        )

        let walletJson = """
        {
          "ok": true,
          "tool": "pq_identity_wallet",
          "inference_mode": "offline_deterministic",
          "spoken_reply": "Prepared PQ wallet intent.",
          "substrate_result": {
            "op": "prepare_transfer",
            "prepare_only": true,
            "autonomous_signing_allowed": false,
            "requires_biometric_hsm": true,
            "chain": "solana",
            "asset": "USDC",
            "amount": "25.00",
            "recipient": "did:swpq1:abcd1234",
            "signing_mode": "secure_enclave_mldsa65",
            "cloud_egress_bytes": 0
          }
        }
        """
        let walletResult = try JSONDecoder().decode(VoiceCommandResult.self, from: Data(walletJson.utf8))
        let wallet = try XCTUnwrap(walletResult.pqWalletPayload)
        XCTAssertEqual(wallet.op, "prepare_transfer")
        XCTAssertTrue(wallet.prepareOnly)
        XCTAssertFalse(wallet.autonomousSigningAllowed)
        XCTAssertTrue(wallet.isPrepareOperation)
        XCTAssertEqual(wallet.cloudEgressBytes, 0)

        let vaultSecJson = """
        {
          "ok": true,
          "tool": "manage_vault_security",
          "inference_mode": "offline_deterministic",
          "spoken_reply": "Recovery kit ceremony ready.",
          "substrate_result": {
            "op": "open_recovery_kit_ceremony",
            "scope": "confidant",
            "status": "requires_biometric_ceremony",
            "requires_biometric_hsm": true,
            "flag_secure_sheet": true,
            "kit_format": "swpqs1",
            "cloud_egress_bytes": 0
          }
        }
        """
        let vaultSecResult = try JSONDecoder().decode(VoiceCommandResult.self, from: Data(vaultSecJson.utf8))
        let vaultSec = try XCTUnwrap(vaultSecResult.vaultSecurityPayload)
        XCTAssertEqual(vaultSec.op, "open_recovery_kit_ceremony")
        XCTAssertTrue(vaultSec.flagSecureSheet)
        XCTAssertTrue(vaultSec.requiresBiometricHsm)

        let chainJson = """
        {
          "ok": true,
          "tool": "chain",
          "tools": ["create_micro_app", "edit_micro_app_direct"],
          "chain_executed": true,
          "paused_for_clarification": false,
          "rollback_snapshot_id": "chain_snap_1765530158123_1",
          "can_rollback": true,
          "rollback_targets": [
            {
              "kind": "micro_app_version",
              "app_id": "travel_offline_kit",
              "target_version": 1,
              "created_in_chain": true
            }
          ],
          "chain_steps": [
            {
              "ok": true,
              "tool": "create_micro_app",
              "app_id": "travel_offline_kit",
              "fast_path": true,
              "elapsed_ms": 1.4
            },
            {
              "ok": true,
              "tool": "edit_micro_app_direct",
              "app_id": "travel_offline_kit",
              "substituted_placeholders": ["$LAST_APP_ID"],
              "applied_changes": ["ambient_curve=night_recovery", "accent_hex=#334155"],
              "new_version": 2,
              "fast_path": true,
              "elapsed_ms": 0.9
            }
          ],
          "last_app_id": "travel_offline_kit",
          "spoken_reply": "Built travel kit and switched to night recovery.",
          "inference_mode": "offline_deterministic",
          "cloud_egress_bytes": 0
        }
        """
        let chainResult = try JSONDecoder().decode(VoiceCommandResult.self, from: Data(chainJson.utf8))
        let chain = try XCTUnwrap(chainResult.chainResult)
        XCTAssertTrue(chain.ok)
        XCTAssertEqual(chain.tools, ["create_micro_app", "edit_micro_app_direct"])
        XCTAssertEqual(chain.steps.count, 2)
        XCTAssertEqual(chain.steps[0].stepIndex, 0)
        XCTAssertEqual(chain.steps[1].stepIndex, 1)
        XCTAssertEqual(chain.steps[1].substitutedPlaceholders, ["$LAST_APP_ID"])
        XCTAssertEqual(chain.steps[1].newVersion, 2)
        XCTAssertEqual(chain.rollbackSnapshotId, "chain_snap_1765530158123_1")
        XCTAssertTrue(chain.canRollback)
        XCTAssertEqual(chain.rollbackTargets.count, 1)
        XCTAssertEqual(chain.cloudEgressBytes, 0)
    }

    func testWorkspaceCommitEntryBackwardCompatibleAndPqSignedDecoding() throws {
        let legacyJson = """
        {
          "commit_id": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
          "branch": "main",
          "message": "legacy v1 checkpoint",
          "file_count": 2,
          "created_at_unix": 1765530000
        }
        """
        let legacy = try JSONDecoder().decode(WorkspaceCommitEntry.self, from: Data(legacyJson.utf8))
        XCTAssertFalse(legacy.pqSigned)
        XCTAssertNil(legacy.pqAlg)
        XCTAssertNil(legacy.pqSignerFingerprintHex)

        let signedJson = """
        {
          "commit_id": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
          "parent_commit_id": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
          "branch": "main",
          "message": "pq signed checkpoint",
          "file_count": 3,
          "created_at_unix": 1765530100,
          "pq_signed": true,
          "pq_alg": "ML-DSA-65",
          "pq_signer_fingerprint_hex": "0123456789abcdef0123456789abcdef"
        }
        """
        let signed = try JSONDecoder().decode(WorkspaceCommitEntry.self, from: Data(signedJson.utf8))
        XCTAssertTrue(signed.pqSigned)
        XCTAssertEqual(signed.pqAlg, "ML-DSA-65")
        XCTAssertEqual(signed.pqSignerFingerprintHex, "0123456789abcdef0123456789abcdef")
    }

    // MARK: - Live Rust C-FFI Roundtrips (Shamir GF(256), ML-DSA-65 Workspace Chain, Fail-Closed Gates)

    func testShamirGf256SplitDecodeReconstructAndWorkspacePqChainVerifyFfiRoundtrips() throws {
        let (client, dir, kc) = try makeIsolatedClient(label: "ffi")
        defer {
            _ = kc.deleteAllHardwareKeys()
            try? FileManager.default.removeItem(at: dir)
        }

        // 1. Provision identity & verify did_swpq1 + resolvedDid.
        let initial = try client.getOrCreatePqIdentity()
        let expectedDid = "did:swpq1:\(initial.identity.recovery_fingerprint_hex)"
        XCTAssertEqual(initial.identity.resolvedDid, expectedDid)
        XCTAssertEqual(initial.identity.did_swpq1, expectedDid)
        XCTAssertEqual(initial.identity.cloud_bytes_sent, 0)

        // 2. Fresh client defaults to `biometricProofSigner == nil` and refuses unauthenticated Shamir split fail-closed;
        //    enroll `#if DEBUG` test signer explicitly, then split into 2-of-3 GF(256) swpqs1 Shamir shares (`0 B` egress).
        XCTAssertNil(client.biometricProofSigner)
        XCTAssertThrowsError(try client.splitPqShamirShares(thresholdM: 2, totalN: 3)) { err in
            XCTAssertEqual(err as? SelfwareCoreError, .biometricProofRequired)
        }
        _ = try client.enrollBiometricP256Key()

        let kit = try client.splitPqShamirShares(thresholdM: 2, totalN: 3)
        XCTAssertEqual(kit.thresholdM, 2)
        XCTAssertEqual(kit.totalN, 3)
        XCTAssertEqual(kit.sharesBech32m.count, 3)
        XCTAssertEqual(kit.recoveryFingerprintHex, initial.identity.recovery_fingerprint_hex)
        XCTAssertEqual(kit.cloudEgressBytes, 0)

        var seenIndices: [UInt8] = []
        var prefixHex: String?
        for share in kit.sharesBech32m {
            XCTAssertTrue(share.hasPrefix("swpqs1"))
            let meta = try SelfwareSubstrateClient.decodePqShamirShare(share)
            XCTAssertEqual(meta.version, 1)
            XCTAssertEqual(meta.thresholdM, 2)
            XCTAssertEqual(meta.totalN, 3)
            seenIndices.append(meta.shareIndex)
            if let existingPrefix = prefixHex {
                XCTAssertEqual(meta.rootFpPrefixHex, existingPrefix)
            } else {
                prefixHex = meta.rootFpPrefixHex
            }
        }
        XCTAssertEqual(seenIndices, [1, 2, 3])

        // Corrupted share checksum must fail closed.
        let badShare = String(kit.sharesBech32m[0].dropLast()) + (kit.sharesBech32m[0].last == "q" ? "p" : "q")
        XCTAssertThrowsError(try SelfwareSubstrateClient.decodePqShamirShare(badShare))

        // 3. Shred local identity, verify 1 share fails closed, then reconstruct from shares #1 & #3.
        let shred = try client.shredPqIdentity(alsoDeletePlatformKeys: false)
        XCTAssertTrue(shred.ok)
        XCTAssertThrowsError(try client.reconstructPqFromShamirShares([kit.sharesBech32m[0]], persistToVault: false))

        let reconstructed = try client.reconstructPqFromShamirShares(
            [kit.sharesBech32m[0], kit.sharesBech32m[2]],
            persistToVault: true
        )
        XCTAssertEqual(reconstructed.resolvedDid, expectedDid)
        XCTAssertEqual(reconstructed.kem_public_key_sha256, initial.identity.kem_public_key_sha256)
        XCTAssertEqual(reconstructed.dsa_public_key_sha256, initial.identity.dsa_public_key_sha256)

        // 4. Workspace ML-DSA-65 signed commit + cryptographic chain verification (`0 B` egress).
        _ = try client.createWorkspace(id: "ws_v44_pq_test", description: "PQ SCM verification test")
        _ = try client.writeWorkspaceFile(
            workspaceId: "ws_v44_pq_test",
            relPath: "src/main.rs",
            contentUtf8: "fn main() { println!(\"sovereign\"); }\n"
        )
        _ = try client.commitWorkspace(workspaceId: "ws_v44_pq_test", message: "PQ signed initial commit")

        let log = try client.workspaceLog(workspaceId: "ws_v44_pq_test")
        XCTAssertEqual(log.commits.count, 1)
        XCTAssertTrue(log.commits[0].pqSigned)
        XCTAssertEqual(log.commits[0].pqAlg, "ML-DSA-65")
        XCTAssertEqual(log.commits[0].pqSignerFingerprintHex, initial.identity.recovery_fingerprint_hex)

        let verifiedChain = try client.verifyWorkspacePqChain(workspaceId: "ws_v44_pq_test")
        XCTAssertTrue(verifiedChain.valid)
        XCTAssertEqual(verifiedChain.workspaceId, "ws_v44_pq_test")
        XCTAssertEqual(verifiedChain.commitsChecked, 1)
        XCTAssertEqual(verifiedChain.pqSignedCommits, 1)
        XCTAssertEqual(verifiedChain.cloudEgressBytes, 0)

        // 5. Fail-closed verification on unknown biometric nonce and unknown chain rollback snapshot.
        let fakeProof = BiometricApprovalProofModel(
            challengeNonce: "swbio_0000000000000000_0",
            intentSha256: String(repeating: "a", count: 64),
            hsmPosture: "ios_simulator_virtual_keychain",
            attestationPayload: "deadbeef",
            verifiedAtUnix: UInt64(Date().timeIntervalSince1970)
        )
        XCTAssertThrowsError(
            try client.confirmBiometricIntent(
                nonce: fakeProof.challengeNonce,
                selectedOption: "confirm",
                proof: fakeProof
            )
        )
        XCTAssertThrowsError(try client.rollbackChainSnapshot(snapshotId: "chain_snap_nonexistent"))
    }

    @MainActor
    func testV44SwiftUIViewsConstructCleanly() {
        let clarification = VoiceClarificationPayload(
            domain: "destructive_confirm",
            question: "Permanently wipe local vault?",
            options: ["Confirm Wipe"],
            riskLevel: "critical",
            requiresBiometric: true,
            dismissible: false,
            confirmationNonce: "swconf_0123456789abcdef",
            pendingTool: "wipe_vault",
            pendingTarget: "all_records"
        )
        let sheet = ClarificationSheetView(
            payload: clarification,
            onSelectOption: { _, _ in },
            onCancel: {}
        )
        XCTAssertNotNil(sheet.body)

        let chain = ChainedVoiceDispatchResult(
            ok: true,
            tools: ["create_micro_app", "edit_micro_app_direct"],
            steps: [
                ChainStepOutcome(stepIndex: 0, ok: true, tool: "create_micro_app", fastPath: true, appId: "travel_kit"),
                ChainStepOutcome(
                    stepIndex: 1,
                    ok: true,
                    tool: "edit_micro_app_direct",
                    fastPath: true,
                    appId: "travel_kit",
                    substitutedPlaceholders: ["$LAST_APP_ID"],
                    newVersion: 2
                ),
            ],
            rollbackSnapshotId: "chain_snap_test_1",
            canRollback: true
        )
        let card = ChainExecutionTimelineCard(
            chain: chain,
            onAtomicRollback: { _ in },
            onDismiss: {}
        )
        XCTAssertNotNil(card.body)

        let badge = WorkspaceCommitPqBadgeView(
            commitIdPrefix: "12345678",
            pqSigned: true,
            verification: nil,
            verificationError: nil
        )
        XCTAssertNotNil(badge.body)
    }

    @MainActor
    func testWorkspaceRollbackOutcomeDecodesOpGenerationAdvancesClientOpGenerationAndRefreshesCaches() throws {
        let (client, dir, kc) = try makeIsolatedClient(label: "ws-rollback-opgen")
        defer {
            client.destroy()
            _ = kc.deleteAllHardwareKeys()
            try? FileManager.default.removeItem(at: dir)
        }

        // 1. Decode `WorkspaceRollbackOutcome` (`WorkspaceBranchOrRollbackResult`) with `"op_generation"` and legacy omitted field.
        let rollbackWithOpGenJson = """
        {
          "ok": true,
          "workspace_id": "ws_wave29",
          "branch": "main",
          "head_commit": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
          "file_count": 2,
          "restored_app_count": 1,
          "op_generation": 47,
          "cloud_egress_bytes": 0
        }
        """
        let decodedOutcome = try JSONDecoder().decode(
            WorkspaceRollbackOutcome.self,
            from: Data(rollbackWithOpGenJson.utf8)
        )
        XCTAssertTrue(decodedOutcome.ok)
        XCTAssertEqual(decodedOutcome.workspaceId, "ws_wave29")
        XCTAssertEqual(decodedOutcome.restoredAppCount, 1)
        XCTAssertEqual(decodedOutcome.opGeneration, 47)
        XCTAssertEqual(decodedOutcome.cloudEgressBytes, 0)

        let legacyRollbackJson = """
        {
          "ok": true,
          "workspace_id": "ws_legacy",
          "branch": "main",
          "file_count": 1,
          "cloud_egress_bytes": 0
        }
        """
        let legacyOutcome = try JSONDecoder().decode(
            WorkspaceRollbackOutcome.self,
            from: Data(legacyRollbackJson.utf8)
        )
        XCTAssertNil(legacyOutcome.opGeneration)

        // 2. Standalone workspace rollback through `WorkspaceScmViewModel` advances real Rust + Swift
        //    `client.currentOpGeneration` (`op_generation` from `sw_mobile_workspace_rollback`)
        //    and triggers micro-app cache refresh callbacks!
        let initialOpGen = client.currentOpGeneration
        XCTAssertGreaterThanOrEqual(initialOpGen, 1)

        _ = try client.installDefaultAppScaffold("default_health_ble", seedDemoData: true)
        _ = try client.createWorkspace(id: "ws_wave29_live", description: "Wave 29 standalone rollback cache test")
        _ = try client.writeWorkspaceFile(
            workspaceId: "ws_wave29_live",
            relPath: "notes.md",
            contentUtf8: "checkpoint_v1"
        )
        let commit1 = try client.commitWorkspace(workspaceId: "ws_wave29_live", message: "checkpoint v1")
        _ = try client.writeWorkspaceFile(
            workspaceId: "ws_wave29_live",
            relPath: "notes.md",
            contentUtf8: "mutated_draft_v2"
        )

        let preRollbackGen = client.resolveCurrentCoreOpGeneration()
        var refreshedCallbacks: [[MicroAppBundle]] = []
        let scmVm = WorkspaceScmViewModel(
            client: client,
            onMicroAppsRefreshed: { bundles in
                refreshedCallbacks.append(bundles)
            }
        )
        scmVm.refreshAll()
        scmVm.selectedWorkspaceId = "ws_wave29_live"
        let callbacksBeforeRollback = refreshedCallbacks.count

        scmVm.rollback(to: commit1.commitHash)
        XCTAssertNil(scmVm.errorMessage)
        XCTAssertGreaterThan(client.currentOpGeneration, preRollbackGen)
        XCTAssertEqual(scmVm.lastObservedOpGeneration, client.currentOpGeneration)
        XCTAssertGreaterThan(refreshedCallbacks.count, callbacksBeforeRollback)
        XCTAssertTrue(scmVm.cachedMicroApps.contains(where: { $0.appId == "default_health_ble" }))
        let restoredFile = try client.readWorkspaceFile(workspaceId: "ws_wave29_live", relPath: "notes.md")
        XCTAssertEqual(restoredFile.contentUtf8, "checkpoint_v1")

        // 3. Observing `decodedOutcome.opGeneration` monotonically advances `client.currentOpGeneration` without ever regressing.
        client.observeOpGeneration(decodedOutcome.opGeneration)
        XCTAssertEqual(client.currentOpGeneration, 47)
        client.observeOpGeneration(12)
        XCTAssertEqual(client.currentOpGeneration, 47, "observeOpGeneration must be monotonic and never regress")
    }
}
