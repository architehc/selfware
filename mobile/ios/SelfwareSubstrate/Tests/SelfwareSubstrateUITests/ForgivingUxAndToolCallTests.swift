import Foundation
import SelfwareCoreBridge
import SelfwareSubstrateUI
import XCTest

final class ForgivingUxAndToolCallTests: XCTestCase {

    func testForgivingUxTranslatorZeroBlameAndOneTapRecovery() {
        // 1. Cancellation -> calm reassurance + preserves prompt for Edit / Retry
        let cancelled = ForgivingUxFeedbackTranslator.translate(
            rawMessage: "Native operation cancelled.",
            isError: false,
            isCancelled: true,
            hasLastPrompt: true
        )
        XCTAssertNotNil(cancelled)
        XCTAssertEqual(cancelled?.primaryAction, .editLastPrompt)
        XCTAssertEqual(cancelled?.secondaryAction, .retryLastPrompt)
        XCTAssertEqual(cancelled?.preservePrompt, true)

        // 2. Schema / technical error -> never leaks raw error code, offers Edit Prompt
        let schemaErr = ForgivingUxFeedbackTranslator.translate(
            rawMessage: "SelfwareCoreError: schema_validation_failed on foo",
            isError: true,
            hasLastPrompt: true
        )
        XCTAssertNotNil(schemaErr)
        XCTAssertFalse(schemaErr?.message.contains("schema_validation_failed") ?? true)
        XCTAssertEqual(schemaErr?.primaryAction, .editLastPrompt)

        // 3. OOM / Jetsam refusal -> calm reassurance + Choose Lighter Model
        let oom = ForgivingUxFeedbackTranslator.translate(
            rawMessage: "oom_preflight_refused: iOS Jetsam limit exceeded",
            isError: true,
            hasLastPrompt: true
        )
        XCTAssertEqual(oom?.primaryAction, .openModels)
        XCTAssertTrue(oom?.message.contains("Nothing crashed") ?? false)

        // 4. Successful mutating tool -> verified receipt + 1-tap Undo
        let done = ForgivingUxFeedbackTranslator.translate(
            rawMessage: "Water Log v2 is ready.",
            isError: false,
            lastToolName: "create_micro_app",
            canUndo: true,
            cloudEgressBytes: 0
        )
        XCTAssertEqual(done?.level, .verified)
        XCTAssertEqual(done?.primaryAction, .undoLastChange)
        XCTAssertEqual(done?.primaryActionLabel, "Undo")
        XCTAssertTrue(done?.toolBadge?.contains("Built Offline Micro-App") ?? false)
    }

    func testVoiceCommandResultDecodesBoundedApprovalPromptAndBuildsHostApproval() throws {
        let json = """
        {
          "ok": true,
          "executed": false,
          "decision": "requires_user_approval",
          "requires_user_approval": true,
          "tool": "rollback_micro_app",
          "canonical_action": "rollback_micro_app",
          "target_scope": "micro_app:bp_tracker",
          "approval_id": "sw_fgap_deadbeef0123456789abcdef01234567",
          "approval_binding_sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
          "op_generation": 9,
          "app_id": "bp_tracker",
          "target_version": 0,
          "approval_descriptor": {
            "canonical_action": "rollback_micro_app",
            "target_scope": "micro_app:bp_tracker",
            "risk_class": "high",
            "approval_binding_sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            "title": "Confirm rollback_micro_app (high risk)",
            "approval_text": "Approve sensitive action 'rollback_micro_app' on scope 'micro_app:bp_tracker'",
            "model_authored_prose_excluded": true
          }
        }
        """
        let decoded = try JSONDecoder().decode(VoiceCommandResult.self, from: Data(json.utf8))
        XCTAssertTrue(decoded.ok)
        XCTAssertFalse(decoded.executed)
        XCTAssertTrue(decoded.requiresUserApproval)
        XCTAssertEqual(decoded.decision, "requires_user_approval")
        XCTAssertEqual(decoded.opGeneration, 9)

        let prompt = try XCTUnwrap(decoded.boundedApproval)
        XCTAssertEqual(prompt.approvalId, "sw_fgap_deadbeef0123456789abcdef01234567")
        XCTAssertEqual(prompt.canonicalAction, "rollback_micro_app")
        XCTAssertEqual(prompt.targetScope, "micro_app:bp_tracker")
        XCTAssertEqual(prompt.opGeneration, 9)
        XCTAssertTrue(prompt.descriptor.modelAuthoredProseExcluded)

        let hostDict = prompt.hostApprovalDictionary(approved: true)
        XCTAssertEqual(hostDict["approved"] as? Bool, true)
        XCTAssertEqual(hostDict["approval_id"] as? String, prompt.approvalId)
        XCTAssertEqual(hostDict["approval_binding_sha256"] as? String, prompt.approvalBindingSha256)
        XCTAssertEqual(hostDict["op_generation"] as? UInt64, 9)
    }

    func testLiveCAbiEndToEndToolCallsAndTwoStepBoundedApprovalRoundTrip() throws {
        let tmp = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-forgiving-ios-\(UUID().uuidString.lowercased())", isDirectory: true)
        try FileManager.default.createDirectory(at: tmp, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tmp) }

        let modelsDir = tmp.appendingPathComponent("models", isDirectory: true)
        let vaultDir = tmp.appendingPathComponent("vault", isDirectory: true)
        try FileManager.default.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: vaultDir, withIntermediateDirectories: true)

        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.test.forgiving.\(UUID().uuidString.lowercased())",
            account: "vault_key"
        )
        let client = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .sovereignDeviceOnly,
            maxContext: 4096
        )
        defer { client.destroy() }

        // 1. Read-only tool: check_privacy_ledger
        let ledgerRes = try client.voiceCommandWithContext(
            transcript: "Show my privacy ledger",
            activeAppId: nil,
            activeWorkspaceId: nil,
            uxContextJson: nil,
            visionDigestJson: nil
        )
        XCTAssertTrue(ledgerRes.ok)
        XCTAssertEqual(ledgerRes.toolName, "check_privacy_ledger")

        // 2. Local mutation: create_micro_app -> direct edit v1 -> v2
        let createRes = try client.voiceCommandWithContext(
            transcript: "Create an offline hydration tracker app",
            activeAppId: nil,
            activeWorkspaceId: nil,
            uxContextJson: nil,
            visionDigestJson: nil
        )
        XCTAssertTrue(createRes.ok)
        let appId = try XCTUnwrap(createRes.bundle?.appId)
        XCTAssertEqual(createRes.bundle?.version, 1)

        _ = try client.editMicroAppDirectJson(
            appId: appId,
            patchJson: "{\"title\":\"Hydration V2\",\"accent_hex\":\"#10B981\"}"
        )

        // 3. Sensitive tool: rollback_micro_app stages one-time bounded approval (executed=false)
        let stageRes = try client.voiceCommandWithContext(
            transcript: "Roll back my app to the previous version",
            activeAppId: appId,
            activeWorkspaceId: nil,
            uxContextJson: nil,
            visionDigestJson: nil
        )
        XCTAssertTrue(stageRes.ok)
        XCTAssertFalse(stageRes.executed)
        XCTAssertTrue(stageRes.requiresUserApproval)
        let approval = try XCTUnwrap(stageRes.boundedApproval)

        // 4. Commit with exact host_approval -> executes and restores v1!
        let approvePayload: [String: Any] = ["host_approval": approval.hostApprovalDictionary(approved: true)]
        let approveData = try JSONSerialization.data(withJSONObject: approvePayload)
        let approveJson = String(decoding: approveData, as: UTF8.self)
        let commitRes = try client.voiceCommandWithContext(
            transcript: "Roll back my app to the previous version",
            activeAppId: appId,
            activeWorkspaceId: nil,
            uxContextJson: approveJson,
            visionDigestJson: nil
        )
        XCTAssertTrue(commitRes.ok)
        XCTAssertEqual(commitRes.bundle?.version, 1)

        // 5. Replay same one-time approval -> must fail closed!
        do {
            let replayRes = try client.voiceCommandWithContext(
                transcript: "Roll back my app to the previous version",
                activeAppId: appId,
                activeWorkspaceId: nil,
                uxContextJson: approveJson,
                visionDigestJson: nil
            )
            XCTAssertFalse(replayRes.ok)
        } catch {
            // Throwing on ok == false also proves fail-closed replay rejection!
        }
    }
}
