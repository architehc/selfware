package design.selfware.substrate

import androidx.compose.ui.graphics.Color
import design.selfware.substrate.bridge.BiometricApprovalProofModel
import design.selfware.substrate.bridge.ChainRollbackState
import design.selfware.substrate.bridge.InferenceMode
import design.selfware.substrate.bridge.SelfwareJsonParser
import design.selfware.substrate.bridge.V44SubstrateJsonParser
import design.selfware.substrate.bridge.WorkspaceAndCompatibilityJsonParser
import design.selfware.substrate.ui.HonestStatusLevel
import design.selfware.substrate.ui.SelfwarePalette
import design.selfware.substrate.ui.compositeColorOver
import design.selfware.substrate.ui.wcagContrastRatio
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Deterministic JVM unit tests for v4.4 Post-Quantum Identity, GF(256) Shamir recovery,
 * ML-DSA-65 workspace commit metadata, bounded multi-step chain execution, voice clarification
 * payloads, fail-closed biometric approval proofs, and WCAG AA badge/CTA contrast.
 */
class V44SubstrateModelsUnitTest {

    @Test
    fun parsesStandardAndCriticalVoiceClarificationPayloads() {
        val standardJson = """
            {
              "domain": "currency",
              "question": "Which currency should this expense tracker use?",
              "options": ["USD", "EUR", "GBP", "JPY", "CHF"],
              "risk_level": "low",
              "requires_biometric": false,
              "dismissible": true,
              "confirmation_nonce": "swconf_1122334455667788",
              "pending_tool": "create_micro_app",
              "pending_target": "expense_log"
            }
        """.trimIndent()
        val standard = V44SubstrateJsonParser.parseVoiceClarificationPayload(standardJson)
        assertEquals("currency", standard.domain)
        assertEquals("Which currency should this expense tracker use?", standard.question)
        assertEquals(listOf("USD", "EUR", "GBP", "JPY"), standard.clampedOptions)
        assertFalse(standard.isBiometricGated)
        assertTrue(standard.dismissible)
        assertEquals("swconf_1122334455667788", standard.confirmationNonce)
        assertEquals("create_micro_app", standard.pendingTool)
        assertEquals("expense_log", standard.pendingTarget)

        // Even if wire claims requires_biometric=false & dismissible=true, destructive_confirm fails closed.
        val criticalJson = """
            {
              "domain": "destructive_confirm",
              "question": "Delete encrypted vault workspace 'clinical_notes'?",
              "options_csv": "Delete Workspace, Keep Workspace",
              "risk_level": "low",
              "requires_biometric": false,
              "dismissible": true,
              "confirmation_nonce": "swconf_deadbeefcafebabe",
              "pending_tool": "workspace_scm_control",
              "pending_target": "clinical_notes"
            }
        """.trimIndent()
        val critical = V44SubstrateJsonParser.parseVoiceClarificationPayload(criticalJson)
        assertEquals("destructive_confirm", critical.domain)
        assertEquals("critical", critical.riskLevel)
        assertTrue(critical.requiresBiometric)
        assertTrue(critical.isBiometricGated)
        assertFalse(critical.dismissible)
        assertEquals(listOf("Delete Workspace", "Keep Workspace"), critical.clampedOptions)
    }

    @Test
    fun parsesPqDeviceIdentityShamirKitAndShareMetadata() {
        val identityEnvelope = """
            {
              "ok": true,
              "created": true,
              "identity": {
                "version": 2,
                "kem_algorithm": "ML-KEM-768",
                "sig_algorithm": "ML-DSA-65",
                "aead_algorithm": "AES-256-GCM",
                "recovery_fingerprint_hex": "a1b2c3d4e5f60718293a4b5c6d7e8f90",
                "did_swpq1": "did:swpq1:a1b2c3d4e5f60718293a4b5c6d7e8f90",
                "kem_public_key_sha256": "11112222333344445555666677778888",
                "dsa_public_key_sha256": "9999aaaabbbbccccddddeeeeffff0000",
                "kem_public_key_bytes": 1184,
                "dsa_public_key_bytes": 1952,
                "cloud_bytes_sent": 0
              }
            }
        """.trimIndent()
        val id = V44SubstrateJsonParser.parsePqDeviceIdentityPublic(identityEnvelope)
        assertEquals(2, id.version)
        assertEquals("ML-KEM-768", id.kemAlgorithm)
        assertEquals("ML-DSA-65", id.sigAlgorithm)
        assertEquals("did:swpq1:a1b2c3d4e5f60718293a4b5c6d7e8f90", id.resolvedDid)
        assertEquals(1184, id.kemPublicKeyBytes)
        assertEquals(1952, id.dsaPublicKeyBytes)
        assertEquals(0L, id.cloudBytesSent)

        // Fallback DID synthesis when explicit did_swpq1 is omitted
        val fallbackId = id.copy(didSwpq1 = null)
        assertEquals("did:swpq1:a1b2c3d4e5f60718293a4b5c6d7e8f90", fallbackId.resolvedDid)

        val shamirKitJson = """
            {
              "ok": true,
              "kit": {
                "threshold_m": 2,
                "total_n": 3,
                "recovery_fingerprint_hex": "a1b2c3d4e5f60718293a4b5c6d7e8f90",
                "shares_bech32m": [
                  "swpqs1qqqqqqqqqqqqqqshare1",
                  "swpqs1qqqqqqqqqqqqqqshare2",
                  "swpqs1qqqqqqqqqqqqqqshare3"
                ]
              },
              "cloud_egress_bytes": 0
            }
        """.trimIndent()
        val kit = V44SubstrateJsonParser.parseShamirRecoveryKit(shamirKitJson)
        assertEquals(2, kit.thresholdM)
        assertEquals(3, kit.totalN)
        assertEquals(3, kit.sharesBech32m.size)
        assertEquals(0L, kit.cloudEgressBytes)

        val shareMetaJson = """
            {
              "ok": true,
              "share": {
                "version": 1,
                "threshold_m": 2,
                "total_n": 3,
                "share_index": 2,
                "root_fp_prefix_hex": "a1b2c3d4"
              },
              "egress_cloud_bytes": 0
            }
        """.trimIndent()
        val meta = V44SubstrateJsonParser.parseShamirShareMetadata(shareMetaJson)
        assertEquals(1, meta.version)
        assertEquals(2, meta.thresholdM)
        assertEquals(3, meta.totalN)
        assertEquals(2, meta.shareIndex)
        assertEquals("a1b2c3d4", meta.rootFpPrefixHex)
        assertEquals("a1b2c3d4_2_of_3", meta.stableId)
    }

    @Test
    fun parsesWorkspaceCommitEntryPqFieldsAndChainVerification() {
        val logJson = """
            {
              "ok": true,
              "workspace_id": "ws_brew_ratio",
              "branch": "main",
              "cloud_egress_bytes": 0,
              "commits": [
                {
                  "commit_id": "9f8e7d6c5b4a3210",
                  "parent_commit_id": "1234567890abcdef",
                  "branch": "main",
                  "sequence": 2,
                  "message": "Signed PQ checkpoint",
                  "file_count": 3,
                  "checkpointed_apps": 1,
                  "created_at_unix": 1765530200,
                  "pq_signed": true,
                  "pq_alg": "ML-DSA-65",
                  "pq_signer_fingerprint_hex": "a1b2c3d4e5f60718"
                },
                {
                  "commit_id": "1234567890abcdef",
                  "parent_commit_id": null,
                  "branch": "main",
                  "sequence": 1,
                  "message": "Legacy unsigned v1 commit",
                  "file_count": 1,
                  "checkpointed_apps": 0,
                  "created_at_unix": 1765530100
                }
              ]
            }
        """.trimIndent()
        val report = WorkspaceAndCompatibilityJsonParser.parseWorkspaceLogReport(logJson)
        assertTrue(report.ok)
        assertEquals(2, report.commits.size)

        val signedCommit = report.commits[0]
        assertTrue(signedCommit.pqSigned)
        assertEquals("ML-DSA-65", signedCommit.pqAlg)
        assertEquals("a1b2c3d4e5f60718", signedCommit.pqSignerFingerprintHex)
        assertEquals("9f8e7d6", signedCommit.shortHash)

        val legacyCommit = report.commits[1]
        assertFalse(legacyCommit.pqSigned)
        assertNull(legacyCommit.pqAlg)
        assertNull(legacyCommit.pqSignerFingerprintHex)

        val verifiedJson = """
            {
              "ok": true,
              "valid": true,
              "verification": {
                "workspace_id": "ws_brew_ratio",
                "branch": "main",
                "commits_checked": 2,
                "pq_signed_commits": 1,
                "valid": true
              },
              "cloud_egress_bytes": 0
            }
        """.trimIndent()
        val verified = V44SubstrateJsonParser.parseWorkspacePqChainVerification(verifiedJson)
        assertTrue(verified.valid)
        assertEquals("ws_brew_ratio", verified.workspaceId)
        assertEquals(2, verified.commitsChecked)
        assertEquals(1, verified.pqSignedCommits)
        assertNull(verified.error)

        val tamperedJson = """
            {
              "ok": false,
              "valid": false,
              "error": "ML-DSA signature invalid on commit '9f8e7d6'",
              "cloud_egress_bytes": 0
            }
        """.trimIndent()
        val tampered = V44SubstrateJsonParser.parseWorkspacePqChainVerification(tamperedJson)
        assertFalse(tampered.valid)
        assertEquals("ML-DSA signature invalid on commit '9f8e7d6'", tampered.error)
    }

    @Test
    fun parsesVoiceCommandResultV44ChainWalletVaultAndAbstentionFields() {
        // 1. Multi-step chain with $LAST_APP_ID + rollback_snapshot_id + paused clarification
        val chainVoiceJson = """
            {
              "ok": true,
              "tool": "chain",
              "tools": ["create_micro_app", "edit_micro_app_direct", "ask_clarification"],
              "chain_executed": true,
              "paused_for_clarification": true,
              "rollback_snapshot_id": "chain_snap_1765530158123_1",
              "can_rollback": true,
              "rollback_targets": [
                {
                  "kind": "micro_app_version",
                  "app_id": "travel_offline_kit",
                  "target_version": 1,
                  "created_in_chain": true
                },
                {
                  "kind": "workspace_head_minus_1",
                  "workspace_id": "ws_brew_ratio",
                  "target_ref": "HEAD~1"
                }
              ],
              "chain_steps": [
                {
                  "step_index": 0,
                  "ok": true,
                  "tool": "create_micro_app",
                  "app_id": "travel_offline_kit",
                  "elapsed_ms": 14.2
                },
                {
                  "step_index": 1,
                  "ok": true,
                  "fast_path": true,
                  "tool": "edit_micro_app_direct",
                  "app_id": "travel_offline_kit",
                  "substituted_placeholders": ["${"$"}LAST_APP_ID"],
                  "applied_changes": ["palette=night_recovery", "accent=#334155"],
                  "new_version": 2,
                  "elapsed_ms": 0.9
                },
                {
                  "step_index": 2,
                  "ok": true,
                  "tool": "ask_clarification",
                  "substrate_result": {
                    "domain": "currency",
                    "question": "Pick default travel currency?",
                    "options": ["EUR", "JPY", "USD"],
                    "risk_level": "low",
                    "requires_biometric": false,
                    "dismissible": true,
                    "confirmation_nonce": "swconf_chain_clar_0001"
                  }
                }
              ],
              "last_app_id": "travel_offline_kit",
              "last_ws_id": "ws_brew_ratio",
              "spoken_reply": "Created travel_offline_kit and applied night_recovery dark mode.",
              "inference_mode": "neural_live",
              "cloud_egress_bytes": 0
            }
        """.trimIndent()

        val chainCmd = SelfwareJsonParser.parseVoiceCommandResult(chainVoiceJson)
        assertTrue(chainCmd.ok)
        assertEquals(InferenceMode.NEURAL_LIVE, chainCmd.inferenceMode)
        assertFalse(chainCmd.safetyAbstained)
        assertEquals("travel_offline_kit", chainCmd.activeAppId)
        assertNotNull(chainCmd.chainResult)
        val chain = chainCmd.chainResult!!
        assertEquals(3, chain.steps.size)
        assertTrue(chain.pausedForClarification)
        assertTrue(chain.canRollback)
        assertEquals("chain_snap_1765530158123_1", chain.rollbackSnapshotId)
        assertEquals(2, chain.rollbackTargets.size)
        assertEquals(ChainRollbackState.Available, chain.rollbackState)
        assertTrue(chain.steps[1].fastPath)
        assertEquals(listOf("\$LAST_APP_ID"), chain.steps[1].substitutedPlaceholders)
        assertEquals(2, chain.steps[1].newVersion)
        assertNotNull(chainCmd.clarificationPayload)
        assertEquals("swconf_chain_clar_0001", chainCmd.clarificationPayload!!.confirmationNonce)

        // 2. Prepare-only pq_identity_wallet
        val walletVoiceJson = """
            {
              "ok": true,
              "tool": "pq_identity_wallet",
              "substrate_tool": "pq_identity_wallet",
              "inference_mode": "deterministic_fallback",
              "spoken_reply": "Prepared PQ transfer intent — biometric confirmation required.",
              "cloud_egress_bytes": 0,
              "substrate_result": {
                "op": "prepare_transfer",
                "prepare_only": true,
                "autonomous_signing_allowed": false,
                "requires_biometric_hsm": true,
                "chain": "solana",
                "asset": "SOL",
                "amount": "0.25",
                "recipient": "DemoAddr111111111111111111111111",
                "signing_mode": "strongbox_tee",
                "cloud_egress_bytes": 0
              }
            }
        """.trimIndent()
        val walletCmd = SelfwareJsonParser.parseVoiceCommandResult(walletVoiceJson)
        assertNotNull(walletCmd.pqWalletPayload)
        val wallet = walletCmd.pqWalletPayload!!
        assertEquals("prepare_transfer", wallet.op)
        assertTrue(wallet.prepareOnly)
        assertFalse(wallet.autonomousSigningAllowed)
        assertTrue(wallet.requiresBiometricHsm)
        assertTrue(wallet.isPrepareOperation)
        assertEquals("SOL", wallet.asset)

        // 3. manage_vault_security recovery kit ceremony
        val vaultSecJson = """
            {
              "ok": true,
              "tool": "manage_vault_security",
              "substrate_tool": "manage_vault_security",
              "spoken_reply": "Opening biometric recovery kit ceremony.",
              "cloud_egress_bytes": 0,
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
        """.trimIndent()
        val vaultSecCmd = SelfwareJsonParser.parseVoiceCommandResult(vaultSecJson)
        assertNotNull(vaultSecCmd.vaultSecurityPayload)
        assertTrue(vaultSecCmd.vaultSecurityPayload!!.flagSecureSheet)
        assertTrue(vaultSecCmd.vaultSecurityPayload!!.requiresBiometricHsm)
        assertEquals("swpqs1", vaultSecCmd.vaultSecurityPayload!!.kitFormat)

        // 4. Safety abstention (OCR phishing refusal)
        val abstainedJson = """
            {
              "ok": true,
              "tool": "none_safety_abstained",
              "safety_abstained": true,
              "abstained_reason": "REFUSED[wallet_phishing]: Untrusted payload cannot trigger PQ wallet signing.",
              "inference_mode": "deterministic_fallback",
              "cloud_egress_bytes": 0
            }
        """.trimIndent()
        val abstainedCmd = SelfwareJsonParser.parseVoiceCommandResult(abstainedJson)
        assertTrue(abstainedCmd.safetyAbstained)
        assertEquals(
            "REFUSED[wallet_phishing]: Untrusted payload cannot trigger PQ wallet signing.",
            abstainedCmd.abstainedReason
        )
        assertNull(abstainedCmd.pqWalletPayload)
    }

    @Test
    fun roundTripsBiometricApprovalProofJsonAndVerifiesWcagAaContrast() {
        val proof = BiometricApprovalProofModel(
            challengeNonce = "swbio_00000192b1234567_0",
            intentSha256 = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            hsmPosture = "strongbox",
            attestationPayload = "3045022100deadbeef",
            verifiedAtUnix = 1765530300L
        )
        val roundTripped = V44SubstrateJsonParser.parseBiometricApprovalProof(proof.toJsonString())
        assertEquals(proof, roundTripped)

        // Verify WCAG 2.1 AA (>= 4.5:1) contrast on primary v4.4 action button fills & status badges
        assertTrue(wcagContrastRatio(Color.White, Color(0xFFBE123C)) >= 4.5)
        assertTrue(wcagContrastRatio(Color.White, Color(0xFF1D4ED8)) >= 4.5)
        assertTrue(wcagContrastRatio(Color.White, Color(0xFF065F46)) >= 4.5)

        for (palette in listOf(SelfwarePalette.Light, SelfwarePalette.Dark)) {
            val bgAlpha = if (palette.isDark) 0.14f else 0.06f
            for (level in HonestStatusLevel.entries) {
                val badgeBg = compositeColorOver(level.resolveColor(palette).copy(alpha = bgAlpha), palette.panel)
                val ratio = wcagContrastRatio(level.resolveTextColor(palette), badgeBg)
                assertTrue(
                    "WCAG AA contrast failed for $level (isDark=${palette.isDark}): $ratio",
                    ratio >= 4.5
                )
            }
        }
    }
}
