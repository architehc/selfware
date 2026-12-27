package design.selfware.substrate

import design.selfware.substrate.bridge.BoundedVoiceApprovalPrompt
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.SelfwareCoreJni
import design.selfware.substrate.bridge.SelfwareJsonParser
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import design.selfware.substrate.ui.ForgivingRecoveryAction
import design.selfware.substrate.ui.ForgivingUxFeedbackTranslator
import design.selfware.substrate.ui.HonestStatusLevel
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.nio.file.Files

/**
 * Verifies Google Material 3 / PAIR Forgiving UX translation, zero-blame recovery actions,
 * non-model-authored `BoundedVoiceApprovalPrompt` parsing, and real end-to-end host-JNI tool-call
 * execution (including the full 2-step `rollback_micro_app` bounded approval round-trip).
 */
class ForgivingUxAndToolCallUnitTest {

    @Test
    fun forgivingErrorTranslatorNeverBlamesUserOrLeaksRawExceptionsAndOffersOneTapRecovery() {
        // 1. Safe-Mode block -> 1-tap Switch to Ask-First & Retry
        val safeMode = ForgivingUxFeedbackTranslator.translate(
            rawMessage = "Blocked by ExecutionMode.SAFE (read-only mode): switch Execution Mode...",
            isError = true,
            hasLastPrompt = true
        )
        assertNotNull(safeMode)
        assertEquals(ForgivingRecoveryAction.SWITCH_TO_ASK_FIRST_AND_RETRY, safeMode!!.primaryAction)
        assertTrue(safeMode.message.contains("Nothing was changed"))
        assertFalse(safeMode.title.contains("ExecutionMode.SAFE"))

        // 2. Cancellation -> calm reassurance + preserves prompt for Edit / Retry
        val cancelled = ForgivingUxFeedbackTranslator.translate(
            rawMessage = "Voice command cancelled",
            isError = false,
            isCancelled = true,
            hasLastPrompt = true
        )
        assertNotNull(cancelled)
        assertEquals(ForgivingRecoveryAction.EDIT_LAST_PROMPT, cancelled!!.primaryAction)
        assertEquals(ForgivingRecoveryAction.RETRY_LAST_PROMPT, cancelled.secondaryAction)
        assertTrue(cancelled.preservePrompt)

        // 3. Technical schema / IllegalStateException leak -> zero-blame guidance + Edit Prompt
        val schemaErr = ForgivingUxFeedbackTranslator.translate(
            rawMessage = "java.lang.IllegalStateException: schema_validation_failed on foo",
            isError = true,
            hasLastPrompt = true
        )
        assertNotNull(schemaErr)
        assertFalse(schemaErr!!.message.contains("IllegalStateException"))
        assertFalse(schemaErr.message.contains("schema_validation_failed"))
        assertEquals(ForgivingRecoveryAction.EDIT_LAST_PROMPT, schemaErr.primaryAction)

        // 4. Successful mutating tool call -> verified receipt + 1-tap Undo
        val done = ForgivingUxFeedbackTranslator.translate(
            rawMessage = "Built Blood Pressure Log v2.",
            isError = false,
            lastToolName = "create_micro_app",
            canUndo = true,
            cloudEgressBytes = 0L
        )
        assertNotNull(done)
        assertEquals(HonestStatusLevel.VERIFIED, done!!.level)
        assertEquals(ForgivingRecoveryAction.UNDO_LAST_CHANGE, done.primaryAction)
        assertEquals("Undo", done.primaryActionLabel)
        assertTrue(done.toolBadge!!.contains("Built Offline Micro-App"))
        assertTrue(done.toolBadge!!.contains("0\u00A0B Cloud"))

        // 5. OOM / Jetsam preflight refusal -> calm reassurance + Choose Lighter Model
        val oom = ForgivingUxFeedbackTranslator.translate(
            rawMessage = "oom_preflight_refused: iOS Jetsam limit exceeded",
            isError = true,
            hasLastPrompt = true
        )
        assertNotNull(oom)
        assertEquals(ForgivingRecoveryAction.OPEN_MODELS, oom!!.primaryAction)
        assertTrue(oom.message.contains("Nothing crashed"))
    }

    @Test
    fun parseVoiceCommandResultDecodesBoundedApprovalPromptAndBuildsExactHostApprovalJson() {
        val raw = """
            {
              "ok": true,
              "executed": false,
              "decision": "requires_user_approval",
              "requires_user_approval": true,
              "tool": "rollback_micro_app",
              "canonical_action": "rollback_micro_app",
              "target_scope": "micro_app:bp_tracker",
              "approval_id": "sw_fgap_deadbeef0123456789abcdef01234567",
              "approval_binding_sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
              "op_generation": 7,
              "app_id": "bp_tracker",
              "target_version": 0,
              "approval_descriptor": {
                "canonical_action": "rollback_micro_app",
                "target_scope": "micro_app:bp_tracker",
                "risk_class": "high",
                "approval_binding_sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "title": "Confirm rollback_micro_app (high risk)",
                "approval_text": "Approve sensitive action 'rollback_micro_app' on scope 'micro_app:bp_tracker'",
                "model_authored_prose_excluded": true
              },
              "cloud_egress_bytes": 0
            }
        """.trimIndent()

        val parsed = SelfwareJsonParser.parseVoiceCommandResult(raw)
        assertTrue(parsed.ok)
        assertFalse(parsed.executed)
        assertTrue(parsed.requiresUserApproval)
        assertEquals("requires_user_approval", parsed.decision)
        assertEquals(7L, parsed.opGeneration)

        val prompt: BoundedVoiceApprovalPrompt? = parsed.boundedApproval
        assertNotNull(prompt)
        assertEquals("sw_fgap_deadbeef0123456789abcdef01234567", prompt!!.approvalId)
        assertEquals("rollback_micro_app", prompt.canonicalAction)
        assertEquals("micro_app:bp_tracker", prompt.targetScope)
        assertEquals(7L, prompt.opGeneration)
        assertTrue(prompt.descriptor.modelAuthoredProseExcluded)

        val hostJson = prompt.toHostApprovalJson(approved = true)
        assertTrue(hostJson.getBoolean("approved"))
        assertEquals(prompt.approvalId, hostJson.getString("approval_id"))
        assertEquals(prompt.approvalBindingSha256, hostJson.getString("approval_binding_sha256"))
        assertEquals("rollback_micro_app", hostJson.getString("canonical_action"))
        assertEquals("micro_app:bp_tracker", hostJson.getString("target_scope"))
        assertEquals(7L, hostJson.getLong("op_generation"))
        assertEquals("bp_tracker", hostJson.getString("app_id"))
        assertEquals(0L, hostJson.getLong("target_version"))
    }

    @Test
    fun hostJniLiveEndToEndToolCallsAndTwoStepBoundedApprovalRoundTrip() {
        val requireHostJni = System.getenv("SELFWARE_REQUIRE_HOST_JNI") == "1"
        if (!SelfwareCoreJni.isLoaded) {
            if (requireHostJni) {
                throw AssertionError("Host JNI required but not loaded: ${SelfwareCoreJni.loadError}")
            }
            return
        }

        val tmpRoot = Files.createTempDirectory("sw_forgiving_ux_e2e").toFile()
        try {
            val vaultDir = File(tmpRoot, "vault").apply { mkdirs() }
            val key = ByteArray(32) { 0x42.toByte() }
            val h = SelfwareCoreJni.nativeInit(
                vaultDir.absolutePath,
                key,
                PrivacyMode.SOVEREIGN_DEVICE_ONLY.wireValue.toByte()
            )
            assertTrue("nativeInit must succeed", h != 0L)
            try {
                // 1. Read-only tool: check_privacy_ledger
                val ledgerJson = SelfwareCoreJni.nativeVoiceCommandWithContext(
                    h, "Show my privacy ledger", null, null, null, null, null
                )!!
                val ledgerRes = SelfwareJsonParser.parseVoiceCommandResult(ledgerJson)
                assertTrue("check_privacy_ledger must succeed: $ledgerJson", ledgerRes.ok)
                assertEquals("check_privacy_ledger", ledgerRes.toolName)
                assertEquals(0L, ledgerRes.cloudEgressBytes)

                // 2. Create micro-app -> edit v1 -> v2
                val createJson = SelfwareCoreJni.nativeVoiceCommandWithContext(
                    h, "Create an offline water intake tracker app", null, null, null, null, null
                )!!
                val createRes = SelfwareJsonParser.parseVoiceCommandResult(createJson)
                assertTrue("create_micro_app must succeed: $createJson", createRes.ok)
                val appId = createRes.bundle!!.appId
                assertEquals(1, createRes.bundle!!.version)

                val editJson = SelfwareCoreJni.nativeEditMicroAppDirectJson(
                    h, appId, """{"title":"Water V2","accent_hex":"#10B981"}"""
                )!!
                assertTrue(JSONObject(editJson).getBoolean("ok"))

                // 3. Stage sensitive rollback_micro_app -> must return requires_user_approval
                val stageJson = SelfwareCoreJni.nativeVoiceCommandWithContext(
                    h, "Roll back my app to the previous version", appId, null, null, null, null
                )!!
                val stageRes = SelfwareJsonParser.parseVoiceCommandResult(stageJson)
                assertTrue("rollback staging must succeed: $stageJson", stageRes.ok)
                assertFalse("rollback must not execute before approval", stageRes.executed)
                assertTrue("rollback must require user approval", stageRes.requiresUserApproval)
                val approvalPrompt = stageRes.boundedApproval
                assertNotNull("boundedApproval must be decoded", approvalPrompt)

                // 4. Approve via host_approval JSON -> must execute and restore v1!
                val uxApprove = JSONObject().put("host_approval", approvalPrompt!!.toHostApprovalJson(approved = true)).toString()
                val commitJson = SelfwareCoreJni.nativeVoiceCommandWithContext(
                    h, "Roll back my app to the previous version", appId, null, uxApprove, null, null
                )!!
                val commitRes = SelfwareJsonParser.parseVoiceCommandResult(commitJson)
                assertTrue("approved rollback must execute: $commitJson", commitRes.ok)
                assertEquals(1, commitRes.bundle?.version)

                // 5. Replay same one-time approval -> must fail closed!
                val replayJson = SelfwareCoreJni.nativeVoiceCommandWithContext(
                    h, "Roll back my app to the previous version", appId, null, uxApprove, null, null
                )!!
                val replayRes = SelfwareJsonParser.parseVoiceCommandResult(replayJson)
                assertFalse("replayed one-time approval must fail closed: $replayJson", replayRes.ok)
            } finally {
                SelfwareCoreJni.nativeDestroy(h)
            }
        } finally {
            tmpRoot.deleteRecursively()
        }
    }
}
