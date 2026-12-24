package design.selfware.substrate

import android.net.TrafficStats
import android.os.Process
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextReplacement
import androidx.test.ext.junit.runners.AndroidJUnit4
import design.selfware.substrate.ui.RadialCommandAction
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Isolated Jetpack Compose UI tests for Milestone M5:
 * - Privacy Ledger interactive interface toggles, grant/revoke & Panic Kill-Switch + Device Prompt preview
 * - Model Manager live compatibility header & 10-model badges (`4 GB` + `MedGemma 2 E4B`)
 * - Encrypted Workspaces & SCM sheet CRUD, commit, branch & rollback
 * - Hero Medical Mini-App Templates launch + `0 B` UID TX egress delta
 */
@RunWith(AndroidJUnit4::class)
class M5SubstrateComposeTest {

    @get:Rule
    val composeRule = createAndroidComposeRule<MainActivity>()

    private fun waitForTag(tag: String, scrollTo: Boolean = true, timeoutMs: Long = 12_000L) {
        composeRule.waitUntil(timeoutMillis = timeoutMs) {
            runCatching {
                val candidate = composeRule.onNodeWithTag(tag, useUnmergedTree = true)
                if (scrollTo) {
                    runCatching { candidate.performScrollTo() }
                }
                candidate.assertIsDisplayed()
                true
            }.getOrDefault(false)
        }
        val node = composeRule.onNodeWithTag(tag, useUnmergedTree = true)
        if (scrollTo) {
            runCatching { node.performScrollTo() }
        }
        composeRule.waitForIdle()
        node.assertIsDisplayed()
    }

    @Test
    fun privacyLedgerTogglesKillSwitchAndDevicePromptPreview() {
        composeRule.waitUntil(timeoutMillis = 12_000L) {
            composeRule.activity.isSubstrateClientReadyForTest()
        }
        val uid = Process.myUid()
        val txBefore = TrafficStats.getUidTxBytes(uid)

        // Launch a medical template first so per-app scope chip is populated deterministically
        waitForTag("medical_template_elder_eob_scam_shield")
        composeRule.onNodeWithTag("medical_template_elder_eob_scam_shield").performClick()
        waitForTag("elder_hal_firewall_banner", scrollTo = false)

        // Open Privacy & Peripherals sheet via Floating Phi Orb
        composeRule.onNodeWithTag("floating_phi_orb").performClick()
        waitForTag("radial_action_${RadialCommandAction.PRIVACY_PERIPHERALS.wireId}", scrollTo = false)
        composeRule.onNodeWithTag("radial_action_${RadialCommandAction.PRIVACY_PERIPHERALS.wireId}").performClick()

        waitForTag("sheet_privacy_peripherals", scrollTo = false)
        waitForTag("privacy_interface_toggles_card")
        waitForTag("privacy_scope_elder_eob_scam_shield")
        composeRule.onNodeWithTag("privacy_scope_elder_eob_scam_shield").performClick()
        waitForTag("privacy_revoke_all_killswitch_button")
        waitForTag("interface_toggle_haptics")

        // Grant haptics in per-app scope, then trigger global Panic Kill-Switch
        composeRule.onNodeWithTag("interface_grant_haptics").performScrollTo().performClick()
        composeRule.waitUntil(timeoutMillis = 10_000L) {
            runCatching {
                composeRule.onNodeWithTag("interface_revoke_haptics", useUnmergedTree = true).assertIsEnabled()
                true
            }.getOrDefault(false)
        }
        composeRule.onNodeWithTag("privacy_revoke_all_killswitch_button").performScrollTo().performClick()

        // Verify recovery banner/button appears and per-app controls reflect global lock
        waitForTag("privacy_reenable_all_button")
        composeRule.waitUntil(timeoutMillis = 10_000L) {
            composeRule.onAllNodesWithText("GLOBALLY LOCKED BY KILL-SWITCH", useUnmergedTree = true)
                .fetchSemanticsNodes().isNotEmpty()
        }
        composeRule.onNodeWithTag("interface_toggle_haptics", useUnmergedTree = true).performScrollTo().assertIsNotEnabled()
        composeRule.onNodeWithTag("interface_grant_haptics", useUnmergedTree = true).performScrollTo().assertIsNotEnabled()
        composeRule.onNodeWithTag("interface_revoke_haptics", useUnmergedTree = true).performScrollTo().assertIsNotEnabled()

        // Tap Re-Enable All, verify toggles recover and can be granted/toggled cleanly
        composeRule.onNodeWithTag("privacy_reenable_all_button").performScrollTo().performClick()
        composeRule.waitUntil(timeoutMillis = 10_000L) {
            composeRule.onAllNodesWithTag("privacy_reenable_all_button", useUnmergedTree = true)
                .fetchSemanticsNodes().isEmpty()
        }
        composeRule.onNodeWithTag("interface_grant_haptics", useUnmergedTree = true).performScrollTo().assertIsEnabled().performClick()
        composeRule.waitUntil(timeoutMillis = 10_000L) {
            runCatching {
                composeRule.onNodeWithTag("interface_revoke_haptics", useUnmergedTree = true).assertIsEnabled()
                true
            }.getOrDefault(false)
        }
        composeRule.onNodeWithTag("interface_toggle_haptics", useUnmergedTree = true).performScrollTo().assertIsEnabled().performClick()

        // Inspect live device prompt card
        waitForTag("privacy_device_prompt_card")
        waitForTag("privacy_toggle_prompt_preview_button")
        composeRule.onNodeWithTag("privacy_toggle_prompt_preview_button").performClick()
        waitForTag("privacy_device_prompt_text")

        val txAfter = TrafficStats.getUidTxBytes(uid)
        assertTrue(
            "Expected supported OS UID TX counter before and after test (before=$txBefore, after=$txAfter)",
            txBefore != TrafficStats.UNSUPPORTED.toLong() &&
                txAfter != TrafficStats.UNSUPPORTED.toLong() &&
                txBefore >= 0L &&
                txAfter >= txBefore
        )
        assertEquals("Expected 0 B UID TX egress delta", 0L, txAfter - txBefore)
    }

    @Test
    fun modelManagerLiveCompatibilityHeaderAndMedGemmaBadges() {
        composeRule.waitUntil(timeoutMillis = 12_000L) {
            composeRule.activity.isSubstrateClientReadyForTest()
        }
        val uid = Process.myUid()
        val txBefore = TrafficStats.getUidTxBytes(uid)

        composeRule.onNodeWithTag("floating_phi_orb").performClick()
        waitForTag("radial_action_${RadialCommandAction.MODELS.wireId}", scrollTo = false)
        composeRule.onNodeWithTag("radial_action_${RadialCommandAction.MODELS.wireId}").performClick()

        waitForTag("sheet_models", scrollTo = false)
        waitForTag("model_compat_header_card")
        waitForTag("model_compat_refresh_button")
        composeRule.onNodeWithTag("model_compat_refresh_button").performClick()

        waitForTag("model_compat_badge_medgemma-2-e4b-it-ud-q4-k-xl")
        waitForTag("model_compat_badge_medgemma-2-e4b-mmproj-f16")

        val txAfter = TrafficStats.getUidTxBytes(uid)
        assertTrue(
            "Expected supported OS UID TX counter before and after test (before=$txBefore, after=$txAfter)",
            txBefore != TrafficStats.UNSUPPORTED.toLong() &&
                txAfter != TrafficStats.UNSUPPORTED.toLong() &&
                txBefore >= 0L &&
                txAfter >= txBefore
        )
        assertEquals("Expected 0 B UID TX egress delta", 0L, txAfter - txBefore)
    }

    @Test
    fun workspaceScmSheetCreateWriteCommitBranchAndRollback() {
        composeRule.waitUntil(timeoutMillis = 12_000L) {
            composeRule.activity.isSubstrateClientReadyForTest()
        }
        val uid = Process.myUid()
        val txBefore = TrafficStats.getUidTxBytes(uid)

        waitForTag("workspace_scm_entry_card")
        composeRule.onNodeWithTag("workspace_scm_entry_card").performClick()
        waitForTag("sheet_workspace_scm", scrollTo = false)
        waitForTag("workspace_vault_badge")

        val wsId = "compose_ws_${System.currentTimeMillis()}"
        // Create workspace
        composeRule.onNodeWithTag("workspace_create_id_input").performScrollTo().performTextReplacement(wsId)
        composeRule.onNodeWithTag("workspace_create_button").performClick()
        waitForTag("workspace_chip_$wsId")

        // Write encrypted file v1 & commit
        composeRule.onNodeWithTag("workspace_file_path_input").performScrollTo().performTextReplacement("clinician_questions.txt")
        composeRule.onNodeWithTag("workspace_file_content_input").performScrollTo().performTextReplacement("First draft questions")
        composeRule.onNodeWithTag("workspace_write_file_button").performScrollTo().performClick()
        waitForTag("workspace_file_row_clinician_questions.txt")

        composeRule.onNodeWithTag("workspace_commit_message_input").performScrollTo().performTextReplacement("v1 questions")
        composeRule.onNodeWithTag("workspace_commit_button").performScrollTo().performClick()

        // Create branch, switch to it, write v2 & commit, then roll back to v1 via UI button
        composeRule.onNodeWithTag("workspace_branch_name_input").performScrollTo().performTextReplacement("followup")
        composeRule.onNodeWithTag("workspace_branch_create_button").performScrollTo().performClick()
        waitForTag("workspace_branch_switch_followup")
        composeRule.onNodeWithTag("workspace_branch_switch_followup").performScrollTo().performClick()

        composeRule.onNodeWithTag("workspace_file_content_input").performScrollTo().performTextReplacement("Second draft questions")
        composeRule.onNodeWithTag("workspace_write_file_button").performScrollTo().performClick()
        composeRule.onNodeWithTag("workspace_commit_message_input").performScrollTo().performTextReplacement("v2 questions")
        composeRule.onNodeWithTag("workspace_commit_button").performScrollTo().performClick()

        // Verify commit log is populated with >= 2 commits and tap rollback to v1
        waitForTag("workspace_commit_log_list")
        val rollbackMatcher = SemanticsMatcher("workspace_rollback_button") { node ->
            node.config.getOrNull(SemanticsProperties.TestTag)?.startsWith("workspace_rollback_") == true
        }
        composeRule.waitUntil(timeoutMillis = 10_000L) {
            composeRule.onAllNodes(rollbackMatcher, useUnmergedTree = true).fetchSemanticsNodes().size >= 2
        }
        composeRule.onAllNodes(rollbackMatcher, useUnmergedTree = true)[1].performScrollTo().performClick()
        composeRule.waitUntil(timeoutMillis = 10_000L) {
            composeRule.onAllNodesWithText("Rolled back to", substring = true, useUnmergedTree = true)
                .fetchSemanticsNodes().isNotEmpty()
        }
        composeRule.onNodeWithTag("workspace_read_file_button").performScrollTo().performClick()
        composeRule.waitUntil(timeoutMillis = 10_000L) {
            composeRule.onAllNodesWithText("First draft questions", substring = true, useUnmergedTree = true)
                .fetchSemanticsNodes().isNotEmpty()
        }

        val txAfter = TrafficStats.getUidTxBytes(uid)
        assertTrue(
            "Expected supported OS UID TX counter before and after test (before=$txBefore, after=$txAfter)",
            txBefore != TrafficStats.UNSUPPORTED.toLong() &&
                txAfter != TrafficStats.UNSUPPORTED.toLong() &&
                txBefore >= 0L &&
                txAfter >= txBefore
        )
        assertEquals("Expected 0 B UID TX egress delta", 0L, txAfter - txBefore)
    }

    @Test
    fun heroMedicalTemplatesLaunchElderFirewallAndConfidantBurn() {
        composeRule.waitUntil(timeoutMillis = 12_000L) {
            composeRule.activity.isSubstrateClientReadyForTest()
        }
        val uid = Process.myUid()
        val txBefore = TrafficStats.getUidTxBytes(uid)

        waitForTag("medical_templates_section")
        waitForTag("medical_routing_tier_badge")
        waitForTag("medical_template_elder_eob_scam_shield")

        // Launch Elder EOB Scam Shield and verify HAL firewall banner
        composeRule.onNodeWithTag("medical_template_elder_eob_scam_shield").performClick()
        waitForTag("elder_hal_firewall_banner", scrollTo = false)

        // Switch back to Hero and launch Burnable Confidant
        composeRule.onNodeWithTag("floating_phi_orb").performClick()
        waitForTag("radial_action_${RadialCommandAction.SWITCH_APP.wireId}", scrollTo = false)
        composeRule.onNodeWithTag("radial_action_${RadialCommandAction.SWITCH_APP.wireId}").performClick()
        waitForTag("sheet_switch_app", scrollTo = false)
        runCatching { composeRule.onNodeWithText("New Morph Canvas").performScrollTo() }
        composeRule.onNodeWithText("New Morph Canvas").performClick()
        composeRule.waitUntil(timeoutMillis = 5_000L) {
            composeRule.onAllNodesWithTag("sheet_switch_app", useUnmergedTree = true)
                .fetchSemanticsNodes().isEmpty()
        }

        waitForTag("medical_template_burnable_confidant")
        composeRule.onNodeWithTag("medical_template_burnable_confidant").performClick()
        waitForTag("burnable_confidant_burn_button", scrollTo = false)
        composeRule.onNodeWithTag("burnable_confidant_burn_button").performClick()

        // Returns cleanly to Hero after burning
        waitForTag("workspace_scm_entry_card")

        val txAfter = TrafficStats.getUidTxBytes(uid)
        assertTrue(
            "Expected supported OS UID TX counter before and after test (before=$txBefore, after=$txAfter)",
            txBefore != TrafficStats.UNSUPPORTED.toLong() &&
                txAfter != TrafficStats.UNSUPPORTED.toLong() &&
                txBefore >= 0L &&
                txAfter >= txBefore
        )
        assertEquals("Expected 0 B UID TX egress delta", 0L, txAfter - txBefore)
    }
}
