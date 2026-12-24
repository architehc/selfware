package design.selfware.substrate

import design.selfware.substrate.bridge.MedGemmaResidencyTier
import design.selfware.substrate.bridge.ModelCompatibilityStatus
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.SelfwareJsonParser
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import design.selfware.substrate.bridge.SubstrateKeystoreBackend
import design.selfware.substrate.bridge.WidgetOperationFence
import design.selfware.substrate.bridge.WorkspaceAndCompatibilityJsonParser
import java.io.File
import java.nio.file.Files
import org.junit.Assert.assertThrows
import design.selfware.substrate.peripherals.AndroidPeripheralBridge
import design.selfware.substrate.ui.HonestStatusLevel
import design.selfware.substrate.ui.MedGemmaPinnedModelCohort
import design.selfware.substrate.ui.OrbSheet
import design.selfware.substrate.ui.RadialCommandAction
import design.selfware.substrate.ui.resolveInterfaceStatusBadge
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class WorkspaceAndCompatibilityUnitTest {

    @Test
    fun radialRingRemainsSixActionsAndWorkspaceSheetExists() {
        assertEquals(6, RadialCommandAction.entries.size)
        assertTrue(OrbSheet.entries.contains(OrbSheet.WORKSPACE_SCM))
        assertEquals("sheet_workspace_scm", OrbSheet.WORKSPACE_SCM.testTag)
    }

    @Test
    fun parsesInterfaceTogglesWithMappedToolObjectsAndStringFallback() {
        val raw = """
            {
              "ok": true,
              "app_id": "pediatric_fever_board",
              "airgap_verified": false,
              "privacy_mode": "sovereign_device_only",
              "cloud_egress_bytes": 0,
              "disabled_interfaces": ["ble_gatt"],
              "interfaces": [
                {
                  "interface": "audio_mic",
                  "status": "available",
                  "user_enabled": true,
                  "granted": true,
                  "globally_disabled": false,
                  "app_disabled": false,
                  "requires_foreground": true,
                  "is_sensitive": true,
                  "platform_restriction": null,
                  "mapped_tools": [
                    {
                      "tool_name": "mic_dictate_local",
                      "category": "voice",
                      "requires_foreground": true,
                      "permission_key": "android.permission.RECORD_AUDIO",
                      "app_builder_hint": "Local ASR dictation"
                    }
                  ]
                },
                {
                  "interface": "ble_gatt",
                  "status": "disabled_by_user",
                  "user_enabled": false,
                  "granted": false,
                  "globally_disabled": true,
                  "app_disabled": false,
                  "requires_foreground": true,
                  "is_sensitive": true,
                  "platform_restriction": "BLE scan requires foreground",
                  "mapped_tools": ["ble_gatt_scan_read"]
                }
              ]
            }
        """.trimIndent()

        val report = WorkspaceAndCompatibilityJsonParser.parseInterfaceTogglesReport(raw)
        assertTrue(report.ok)
        assertFalse(report.airgapVerified)
        assertEquals("pediatric_fever_board", report.appId)

        val omittedReport = WorkspaceAndCompatibilityJsonParser.parseInterfaceTogglesReport("""{"ok":true}""")
        assertFalse(omittedReport.airgapVerified)
        assertEquals(0L, report.cloudEgressBytes)
        assertEquals(listOf("ble_gatt"), report.disabledInterfaces)
        assertEquals(2, report.interfaces.size)

        val mic = report.interfaces[0]
        assertEquals("audio_mic", mic.interfaceId)
        assertTrue(mic.userEnabled)
        assertTrue(mic.granted)
        assertEquals(listOf("mic_dictate_local"), mic.mappedToolNames)
        assertEquals("voice", mic.mappedTools.first().category)

        val ble = report.interfaces[1]
        assertEquals("ble_gatt", ble.interfaceId)
        assertFalse(ble.userEnabled)
        assertTrue(ble.globallyDisabled)
        assertEquals(listOf("ble_gatt_scan_read"), ble.mappedToolNames)
    }

    @Test
    fun parsesInterfaceToggleUpdateAndDevicePromptPreview() {
        val updateJson = """
            {
              "ok": true,
              "app_id": "clinical_lab_vault",
              "interface": "nfc_ndef",
              "enabled": false,
              "granted": false,
              "disabled_interfaces": ["nfc_ndef"],
              "cloud_egress_bytes": 0
            }
        """.trimIndent()
        val update = WorkspaceAndCompatibilityJsonParser.parseInterfaceToggleUpdateResult(updateJson)
        assertTrue(update.ok)
        assertEquals("clinical_lab_vault", update.appId)
        assertEquals("nfc_ndef", update.interfaceId)
        assertFalse(update.enabled)
        assertEquals(0L, update.cloudEgressBytes)

        val promptJson = """
            {
              "ok": true,
              "app_id": null,
              "prompt": "Selfware Mobile Phone Tooling Context\nOS: Android 16 (API 36)",
              "device_id": "android_seeker",
              "platform": "android",
              "os_type": "Android",
              "os_version": "Android 16 (API 36)",
              "api_level": 36,
              "device_model": "Seeker",
              "compute_backend": "vulkan-gpu",
              "soc_or_platform": "MT6878",
              "jetsam_ceiling_mb": null,
              "ready_count": 7,
              "permission_required_count": 3,
              "unavailable_count": 1,
              "disabled_by_user_count": 1,
              "restricted_by_airgap_count": 0,
              "cloud_egress_bytes": 0
            }
        """.trimIndent()
        val prompt = WorkspaceAndCompatibilityJsonParser.parseDevicePromptPreview(promptJson)
        assertTrue(prompt.ok)
        assertEquals("Android", prompt.osType)
        assertEquals("Android 16 (API 36)", prompt.osVersion)
        assertEquals(36, prompt.apiLevel)
        assertEquals("Seeker", prompt.deviceModel)
        assertEquals("vulkan-gpu", prompt.computeBackend)
        assertEquals("MT6878", prompt.socOrPlatform)
        assertNull(prompt.jetsamCeilingMb)
        assertEquals(7, prompt.readyCount)
        assertEquals(1, prompt.disabledByUserCount)
        assertEquals(0L, prompt.cloudEgressBytes)
    }

    @Test
    fun parsesWorkspaceScmCommitLogAndRollbackSchemas() {
        val listJson = """
            {
              "ok": true,
              "active_workspace_id": "lab_ws",
              "cloud_egress_bytes": 0,
              "workspaces": [
                {
                  "workspace_id": "lab_ws",
                  "description": "Clinical vault workspace",
                  "is_active": true,
                  "active_branch": "feature-a",
                  "head_commit": "abcdef1234567890",
                  "branches": ["main", "feature-a"],
                  "file_count": 2,
                  "dirty": false,
                  "linked_app_ids": ["clinical_lab_vault"],
                  "created_at_unix": 1700000000,
                  "updated_at_unix": 1700000100
                }
              ]
            }
        """.trimIndent()
        val list = WorkspaceAndCompatibilityJsonParser.parseWorkspaceListReport(listJson)
        assertTrue(list.ok)
        assertEquals("lab_ws", list.activeWorkspaceId)
        assertEquals(1, list.workspaces.size)
        assertEquals(listOf("main", "feature-a"), list.workspaces[0].branches)

        val commitJson = """
            {
              "ok": true,
              "workspace_id": "lab_ws",
              "commit_hash": "1122334455667788",
              "parent": "0000111122223333",
              "branch": "main",
              "file_count": 1,
              "micro_app_checkpoint_count": 1,
              "message": "Initial note",
              "cloud_egress_bytes": 0
            }
        """.trimIndent()
        val commit = WorkspaceAndCompatibilityJsonParser.parseWorkspaceCommitResult(commitJson)
        assertEquals("1122334455667788", commit.commitHash)
        assertEquals("0000111122223333", commit.parent)

        val logJson = """
            {
              "ok": true,
              "workspace_id": "lab_ws",
              "branch": "main",
              "cloud_egress_bytes": 0,
              "commits": [
                {
                  "commit_id": "1122334455667788",
                  "parent_commit_id": "0000111122223333",
                  "branch": "main",
                  "sequence": 2,
                  "message": "Initial note",
                  "file_count": 1,
                  "checkpointed_apps": 1,
                  "created_at_unix": 1700000200
                }
              ]
            }
        """.trimIndent()
        val log = WorkspaceAndCompatibilityJsonParser.parseWorkspaceLogReport(logJson)
        assertEquals(1, log.commits.size)
        assertEquals("1122334455667788", log.commits[0].commitId)
        assertEquals("1122334", log.commits[0].shortHash)

        val rollbackJson = """
            {
              "ok": true,
              "op_generation": 19,
              "workspace_id": "lab_ws",
              "branch": "main",
              "head_commit": "0000111122223333",
              "file_count": 1,
              "restored_app_count": 1,
              "cloud_egress_bytes": 0
            }
        """.trimIndent()
        val rollback = WorkspaceAndCompatibilityJsonParser.parseWorkspaceRollbackResult(rollbackJson)
        assertTrue(rollback.ok)
        assertEquals(19L, rollback.opGeneration)
        assertEquals("0000111122223333", rollback.headCommit)
        assertEquals("0000111122223333", rollback.restoredCommitHash)
    }

    @Test
    fun wave29_workspaceRollbackParsesOpGenerationAdvancesClientFenceAndBlocksStaleSameVersionWidgetActions() {
        val tempRoot = Files.createTempDirectory("sw_wave29_ws_rollback_fence").toFile()
        try {
            val modelsDir = File(tempRoot, "models").apply { mkdirs() }
            val vaultDir = File(tempRoot, "vault").apply { mkdirs() }
            val backend = object : SubstrateKeystoreBackend {
                private val key32 = ByteArray(32) { idx -> (0x31 + idx).toByte() }
                override fun loadOrCreateVaultKey32(): StrongBoxKeystoreManager.KeyProvisionResult =
                    StrongBoxKeystoreManager.KeyProvisionResult(key32 = key32.copyOf(), strongBoxBacked = true)

                override fun deleteVaultKey(): Boolean = true
                override fun deleteSocialByoToken(): Boolean = true
                override fun deleteAllHardwareKeysDetailed(): StrongBoxKeystoreManager.KeystoreWipeVerificationReport =
                    StrongBoxKeystoreManager.KeystoreWipeVerificationReport(
                        ok = true,
                        keystoreVerifiedEmpty = true,
                        remainingAliases = emptyList(),
                        remainingWrappedFiles = emptyList(),
                        failureReason = null
                    )
            }

            SelfwareSubstrateClient.openJvmFallbackTwinForTest(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreBackend = backend,
                privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY
            ).use { client ->
                val appId = "default_notes_vault"
                val installRes = client.installDefaultAppScaffoldJson(appId, seedDemoData = false)
                assertTrue(installRes.optBoolean("ok", false))
                val initialBundle = client.getMicroApp(appId)
                assertEquals("App starts at version v1", 1, initialBundle.version)

                // Record entry A at version v1 and checkpoint workspace commit c1
                val act1 = client.dispatchAction(
                    appId = appId,
                    actionId = "append_entry",
                    inputs = mapOf("note" to "checkpoint-c1-entry")
                )
                assertTrue(act1.ok)
                assertEquals(1, client.getMicroApp(appId).version)
                assertEquals(1, client.getMicroApp(appId).renderedState?.recordCounts?.get("entries"))

                val wsId = "ws_same_version_v1"
                assertTrue(client.createWorkspace(wsId, "Same-version v1 micro-app checkpoint").ok)
                client.linkWorkspaceAppForTest(wsId, appId)
                assertTrue(client.writeWorkspaceFile(wsId, "notes.md", "c1-content").ok)
                val c1 = client.commitWorkspace(wsId, "checkpoint-c1")
                assertTrue(c1.ok)
                assertEquals(1, c1.microAppCheckpointCount)

                // Mutate data on the SAME version (v1) -> now 2 entries, commit c2
                val act2 = client.dispatchAction(
                    appId = appId,
                    actionId = "append_entry",
                    inputs = mapOf("note" to "mutated-post-c1-entry")
                )
                assertTrue(act2.ok)
                val preRollbackApp = client.getMicroApp(appId)
                assertEquals("Widget mutation keeps bundle at v1", 1, preRollbackApp.version)
                assertEquals(2, preRollbackApp.renderedState?.recordCounts?.get("entries"))
                assertEquals("mutated-post-c1-entry", preRollbackApp.state["note"])
                assertNotNull("Micro-app snapshot should be cached before rollback", client.cachedMicroAppOrNull(appId))

                assertTrue(client.writeWorkspaceFile(wsId, "notes.md", "c2-content").ok)
                assertTrue(client.commitWorkspace(wsId, "checkpoint-c2").ok)

                val preRollbackGen = client.lastObservedOpGeneration
                val stalePreRollbackFence = WidgetOperationFence(
                    opGeneration = preRollbackGen,
                    appId = appId,
                    expectedVersion = 1
                )

                // Roll back workspace to c1 -> restores linked micro-app at STILL version v1 with c1's 1-entry data!
                val rb = client.workspaceRollback(wsId, c1.commitHash)
                assertTrue("workspaceRollback must succeed: ${rb.error}", rb.ok)
                assertEquals(1, rb.restoredAppCount)
                assertTrue(
                    "workspaceRollback must parse and advance op_generation (${rb.opGeneration} <= $preRollbackGen)",
                    rb.opGeneration > preRollbackGen
                )
                assertEquals(
                    "client.lastObservedOpGeneration must advance to rollback op_generation",
                    rb.opGeneration,
                    client.lastObservedOpGeneration
                )
                assertNull(
                    "workspaceRollback must invalidate cached micro-app state",
                    client.cachedMicroAppOrNull(appId)
                )

                // Stale pre-rollback fenced widget action (expectedVersion = 1, opGeneration = preRollbackGen) MUST fail closed!
                val thrown = assertThrows(IllegalStateException::class.java) {
                    client.dispatchFencedWidgetAction(
                        fence = stalePreRollbackFence,
                        actionId = "append_entry",
                        inputs = mapOf("note" to "stale-pre-rollback-write")
                    )
                }
                assertTrue(
                    "Expected stale op_generation rejection, got: ${thrown.message}",
                    thrown.message.orEmpty().contains("op_generation") ||
                        thrown.message.orEmpty().contains("action_completion_mismatch")
                )

                // Verify restored micro-app is STILL version 1 with c1's 1-entry data untouched by stale action!
                val postRollbackApp = client.getMicroApp(appId)
                assertEquals(1, postRollbackApp.version)
                assertEquals(1, postRollbackApp.renderedState?.recordCounts?.get("entries"))
                assertEquals("checkpoint-c1-entry", postRollbackApp.state["note"])
                assertEquals("c1-content", client.readWorkspaceFile(wsId, "notes.md").contentUtf8)

                // Fresh post-rollback fenced widget action at (expectedVersion = 1, opGeneration = rb.opGeneration) succeeds!
                val freshFence = WidgetOperationFence(
                    opGeneration = client.lastObservedOpGeneration,
                    appId = appId,
                    expectedVersion = 1
                )
                val postRbDispatch = client.dispatchFencedWidgetAction(
                    fence = freshFence,
                    actionId = "append_entry",
                    inputs = mapOf("note" to "fresh-post-rollback-entry")
                )
                assertTrue(postRbDispatch.ok)
                assertTrue(client.lastObservedOpGeneration > rb.opGeneration)
                assertEquals(2, postRbDispatch.renderedState.recordCounts["entries"])
            }
        } finally {
            tempRoot.deleteRecursively()
        }
    }

    @Test
    fun wave35_failedRecoveryAdvancesOpGenerationExplicitRetrySucceedsAndAutoWorkspaceReadReconcilesFence() {
        val tempRoot = Files.createTempDirectory("sw_wave35_ws_rollback_recovery").toFile()
        try {
            val modelsDir = File(tempRoot, "models").apply { mkdirs() }
            val vaultDir = File(tempRoot, "vault").apply { mkdirs() }
            val rawKey32 = ByteArray(32) { idx -> (idx + 23).toByte() }
            val backend = object : SubstrateKeystoreBackend {
                override fun loadOrCreateVaultKey32(): StrongBoxKeystoreManager.KeyProvisionResult =
                    StrongBoxKeystoreManager.KeyProvisionResult(key32 = rawKey32.copyOf(), strongBoxBacked = true)

                override fun deleteVaultKey(): Boolean = true
                override fun deleteSocialByoToken(): Boolean = true
                override fun deleteAllHardwareKeysDetailed(): StrongBoxKeystoreManager.KeystoreWipeVerificationReport =
                    StrongBoxKeystoreManager.KeystoreWipeVerificationReport(
                        ok = true,
                        keystoreVerifiedEmpty = true,
                        remainingAliases = emptyList(),
                        remainingWrappedFiles = emptyList(),
                        failureReason = null
                    )
            }

            fun sha256Hex(bytes: ByteArray): String =
                java.security.MessageDigest.getInstance("SHA-256").digest(bytes)
                    .joinToString("") { "%02x".format(it) }

            fun encryptSwmv(aad: String, plainUtf8: String): ByteArray {
                val nonce = ByteArray(12).also { java.security.SecureRandom().nextBytes(it) }
                val cipher = javax.crypto.Cipher.getInstance("AES/GCM/NoPadding")
                cipher.init(
                    javax.crypto.Cipher.ENCRYPT_MODE,
                    javax.crypto.spec.SecretKeySpec(rawKey32, "AES"),
                    javax.crypto.spec.GCMParameterSpec(128, nonce)
                )
                cipher.updateAAD(aad.toByteArray(Charsets.UTF_8))
                val ct = cipher.doFinal(plainUtf8.toByteArray(Charsets.UTF_8))
                return "SWMV".toByteArray(Charsets.US_ASCII) + byteArrayOf(1) + nonce + ct
            }

            SelfwareSubstrateClient.openForHostJniOrJvmTest(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreBackend = backend,
                privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY
            ).use { client ->
                assertFalse(
                    "Real native Host-JNI libselfware_mobile_jni must be loaded for Wave-35 rollback recovery verification",
                    client.isUsingJvmFallbackCore
                )
                val wsId = "ws_wave35_rec"
                assertTrue(client.createWorkspace(wsId, "Wave-35 rollback recovery test").ok)

                val appId = "default_health_ble"
                val installRes = client.installDefaultAppScaffoldJson(appId, seedDemoData = false)
                assertTrue(installRes.optBoolean("ok", false))
                val vitalInputs = mapOf("day" to "Sun", "systolic" to 116.0, "heart_rate" to 60.0, "temp_c" to 36.6)
                assertTrue(
                    client.dispatchAction(
                        appId = appId,
                        actionId = "log_vital",
                        inputs = vitalInputs
                    ).ok
                )
                val appVer = client.getMicroApp(appId).version
                assertTrue(client.writeWorkspaceFile(wsId, "notes.md", "c1").ok)
                val c1 = client.commitWorkspace(wsId, "commit-c1")
                assertTrue(c1.ok)

                val wsDir = File(File(vaultDir, "workspaces"), wsId)
                val metaFile = File(wsDir, "meta.enc")
                val walFile = File(wsDir, "_rollback_wal.enc")
                val metaBytes = metaFile.readBytes()
                val validWalObj = org.json.JSONObject()
                    .put("schema_version", 1)
                    .put("workspace_id", wsId)
                    .put("target_commit_id", c1.commitHash)
                    .put("pre_meta_sha256", sha256Hex(metaBytes))
                    .put("pre_meta_cipher", org.json.JSONArray(metaBytes.map { it.toInt() and 0xFF }))
                    .put("apps", org.json.JSONArray())
                    .put("created_at_unix", 1_735_000_000L)
                val validWalCipher = encryptSwmv(
                    aad = "selfware-mobile:v1:$wsId:scm_rollback_wal_v1",
                    plainUtf8 = validWalObj.toString()
                )

                val gen0 = client.lastObservedOpGeneration
                val staleBeforeFailedRec = WidgetOperationFence(
                    opGeneration = gen0,
                    appId = appId,
                    expectedVersion = appVer
                )

                // Gap 2: Stage an interrupted WAL + symlink obstruction on `meta.enc` so Pass 1 decrypts the WAL
                // and Pass 2 FAILS mid-recovery -> `recoverPendingRollbacks()` MUST keep `recoveryPending=true`
                // AND advance `opGeneration`!
                walFile.writeBytes(validWalCipher)
                assertTrue(metaFile.delete())
                Files.createSymbolicLink(metaFile.toPath(), File(tempRoot, "dangling_target").toPath())

                val failedRec = client.recoverPendingRollbacks()
                assertFalse("Obstructed recovery attempt must report ok=false", failedRec.ok)
                assertTrue("Failed recovery attempt must keep recoveryPending=true", failedRec.recoveryPending)
                assertTrue(client.isRollbackRecoveryPending)
                assertTrue(
                    "Failed recovery attempt MUST advance opGeneration (${failedRec.opGeneration} <= $gen0)",
                    failedRec.opGeneration > gen0
                )
                assertEquals(failedRec.opGeneration, client.lastObservedOpGeneration)
                val gen1 = failedRec.opGeneration

                // While pending, mutations MUST fail closed with `rollback_recovery_pending`!
                assertFalse(client.writeWorkspaceFile(wsId, "notes.md", "blocked").ok)

                // Clear symlink obstruction -> explicit `recoverPendingRollbacks()` restores `meta.enc`,
                // unlinks `_rollback_wal.enc`, clears `isRollbackRecoveryPending`, and advances `opGeneration` again!
                Files.deleteIfExists(metaFile.toPath())
                val okRec = client.recoverPendingRollbacks()
                assertTrue("Retry recovery must succeed: ${okRec.error}", okRec.ok)
                assertFalse(okRec.recoveryPending)
                assertFalse(client.isRollbackRecoveryPending)
                assertFalse(walFile.exists())
                assertEquals(1, okRec.recoveredWorkspaces)
                assertTrue(okRec.opGeneration > gen1)
                assertEquals(okRec.opGeneration, client.lastObservedOpGeneration)

                // Stale action staged before the failed recovery (`gen0`) MUST fail closed!
                assertThrows(IllegalStateException::class.java) {
                    client.dispatchFencedWidgetAction(
                        fence = staleBeforeFailedRec,
                        actionId = "log_vital",
                        inputs = vitalInputs
                    )
                }

                // Gap 3: Stage a pending WAL with symlink obstruction so `workspaceLog` fails & latches `isRollbackRecoveryPending = true`
                // while advancing `opGeneration`, then remove obstruction and verify AUTOMATIC `client.workspaceLog(wsId)`
                // reconciles `isRollbackRecoveryPending = false` and advances `opGeneration` again!
                walFile.writeBytes(validWalCipher)
                Files.deleteIfExists(metaFile.toPath())
                Files.createSymbolicLink(metaFile.toPath(), File(tempRoot, "dangling_target_2").toPath())
                val failedAutoLog = client.workspaceLog(wsId)
                assertFalse(failedAutoLog.ok)
                assertTrue(client.isRollbackRecoveryPending)
                val gen2 = client.lastObservedOpGeneration
                assertTrue(gen2 > okRec.opGeneration)

                Files.deleteIfExists(metaFile.toPath())
                val autoLog = client.workspaceLog(wsId)
                assertTrue("Automatic workspaceLog recovery must succeed: ${autoLog.error}", autoLog.ok)
                assertFalse(
                    "Automatic read recovery MUST clear client.isRollbackRecoveryPending",
                    client.isRollbackRecoveryPending
                )
                assertFalse(walFile.exists())
                assertTrue(
                    "Automatic read recovery MUST advance client.lastObservedOpGeneration (${client.lastObservedOpGeneration} <= $gen2)",
                    client.lastObservedOpGeneration > gen2
                )

                // Fresh post-auto-recovery widget action carrying `client.lastObservedOpGeneration` now succeeds!
                val freshFence = WidgetOperationFence(
                    opGeneration = client.lastObservedOpGeneration,
                    appId = appId,
                    expectedVersion = appVer
                )
                val freshDisp = client.dispatchFencedWidgetAction(
                    fence = freshFence,
                    actionId = "log_vital",
                    inputs = vitalInputs
                )
                assertTrue("Fresh post-auto-recovery mutation must succeed", freshDisp.ok)
            }
        } finally {
            tempRoot.deleteRecursively()
        }
    }

    @Test
    fun parsesTenModelCompatibilityReportAndPinnedMedGemmaDigests() {
        val modelIds = listOf(
            "functiongemma-270m-it",
            "lfm3-1.7b-gsq-1gb",
            "lfm3-1.7b-gsq-slq",
            "ternary-bonsai-2.5-27b-ptq1",
            "inkling-2-mini-gsq-rco-q2k-xl",
            "medgemma-2-e4b-it-ud-q4-k-xl",
            "medgemma-2-e4b-it-ud-q3-k-xl",
            "medgemma-2-e4b-it-ud-q2-k-xl",
            "medgemma-2-e4b-it-ud-iq2-m",
            "medgemma-2-e4b-mmproj-f16"
        )
        val modelsJson = modelIds.joinToString(",") { id ->
            val status = if (id.contains("27b") || id.contains("inkling")) "incompatible" else "compatible"
            """
                {
                  "model_id": "$id",
                  "filename": "$id.gguf",
                  "tier": "medgemma_e4b",
                  "size_bytes": 3545079008,
                  "estimated_ram_mb": 4200,
                  "storage_required_mb": 3400,
                  "status": "$status",
                  "reasons": ["Checked RAM and storage"],
                  "cached_on_disk": false,
                  "sha256_verified": false
                }
            """.trimIndent()
        }
        val raw = """
            {
              "ok": true,
              "cloud_egress_bytes": 0,
              "device_metrics": {
                "platform": "android",
                "total_ram_mb": 12288,
                "available_ram_mb": 6400,
                "jetsam_ceiling_mb": null,
                "free_storage_mb": 42000,
                "soc": "SM8750",
                "accelerators": ["aarch64-neon-dotprod", "vulkan_compute"],
                "thermal_state": "nominal",
                "medgemma_residency_tier": "FullResident"
              },
              "models": [$modelsJson]
            }
        """.trimIndent()

        val report = WorkspaceAndCompatibilityJsonParser.parseModelCompatibilityReport(raw)
        assertTrue(report.ok)
        assertEquals(10, report.models.size)
        assertEquals(MedGemmaResidencyTier.FULL_RESIDENT, report.deviceMetrics.medgemmaResidencyTier)
        assertEquals(ModelCompatibilityStatus.COMPATIBLE, report.models[5].status)
        assertEquals(ModelCompatibilityStatus.INCOMPATIBLE, report.models[3].status)

        assertEquals(5, MedGemmaPinnedModelCohort.size)
        val q4 = MedGemmaPinnedModelCohort.first { it.id == "medgemma-2-e4b-it-ud-q4-k-xl" }
        assertEquals("a197e29718b3195847f858c85063a519758ecaf4a1e4ecf549843c05c2b4e551", q4.expectedSha256)
        assertEquals(5_126_245_600L, q4.approxSizeBytes)
    }

    @Test
    fun parsesMedicalTemplatesAndClinicalMathAndBuildsProbeJson() {
        val tplRaw = """
            {
              "ok": true,
              "hai_def_disclaimer": "Educational only.",
              "cloud_egress_bytes": 0,
              "templates": [
                {
                  "template_id": "elder_eob_scam_shield",
                  "app_id": "elder_eob_scam_shield",
                  "title": "Elder EOB & Scam Shield",
                  "description": "Local EOB review with HAL firewall.",
                  "base_ram_tier": "4gb",
                  "preferred_model_tier": "medgemma2_e4b",
                  "layout_template": "focus_stage",
                  "layout_lock": true,
                  "toddler_orb_lock": false,
                  "ephemeral_burn_supported": false,
                  "default_burn_ttl_seconds": null,
                  "hal_firewall": {
                    "webview_blocked": true,
                    "qr_url_launch_blocked": true,
                    "sms_blocked": true,
                    "tel_dialer_blocked": true
                  },
                  "blocked_capabilities": ["webview", "qr_url_launch", "sms_send", "tel_dialer"],
                  "required_peripherals": ["camera_optical", "audio_mic"],
                  "deterministic_math_engine": "elder_shield_assess",
                  "hai_def_disclaimer": "Educational only.",
                  "installed_in_vault": false,
                  "effective_model_tier": {
                    "selected_tier": "4gb_fallback",
                    "fallback_to_4gb_tier": true,
                    "medgemma_e4b_supported": false,
                    "reason": "RAM below 8 GB"
                  }
                }
              ]
            }
        """.trimIndent()
        val tpls = WorkspaceAndCompatibilityJsonParser.parseMedicalTemplateListReport(tplRaw)
        assertTrue(tpls.ok)
        assertEquals(1, tpls.templates.size)
        val elder = tpls.templates[0]
        assertTrue(elder.layoutLock)
        assertTrue(elder.telDialerBlocked)
        assertTrue(elder.blockedCapabilities.contains("webview"))
        assertNotNull(elder.effectiveModelTier)
        assertTrue(elder.effectiveModelTier!!.fallbackTo4gbTier)

        assertEquals("fair", AndroidPeripheralBridge.normalizeAndroidThermalToRustState("light"))
        assertEquals("serious", AndroidPeripheralBridge.normalizeAndroidThermalToRustState("severe"))
        assertEquals("critical", AndroidPeripheralBridge.normalizeAndroidThermalToRustState("critical"))
        assertEquals("nominal", AndroidPeripheralBridge.normalizeAndroidThermalToRustState("none"))
        assertEquals("unmeasured", AndroidPeripheralBridge.normalizeAndroidThermalToRustState("unmeasured"))
        assertEquals("unmeasured", AndroidPeripheralBridge.normalizeAndroidThermalToRustState("unknown"))
        assertEquals("unmeasured", AndroidPeripheralBridge.normalizeAndroidThermalToRustState(""))

        val probe = AndroidPeripheralBridge.buildCompatibilityProbeJson(
            platform = "android",
            deviceModel = "SM-S931U",
            totalRamMb = 12288L,
            availableRamMb = 7000L,
            freeStorageMb = 45000L,
            thermalStatus = "light",
            soc = "SM8750",
            accelerators = listOf("aarch64-neon-dotprod", "vulkan_compute"),
            isSimulator = false,
            thermalMeasured = true,
            ramAvailableMeasured = true
        )
        assertEquals("fair", probe.getString("thermal_state"))
        assertTrue(probe.getBoolean("thermal_measured"))
        assertTrue(probe.getBoolean("ram_available_measured"))
        assertEquals(45000L, probe.getLong("free_storage_mb"))
        assertEquals("SM8750", probe.getString("soc"))

        val unmeasuredProbe = AndroidPeripheralBridge.buildCompatibilityProbeJson(
            platform = "android",
            deviceModel = "SM-S931U",
            totalRamMb = 12288L,
            availableRamMb = 7000L,
            freeStorageMb = 45000L,
            thermalStatus = AndroidPeripheralBridge.mapThermalStatus(-1),
            soc = "SM8750",
            isSimulator = false
        )
        assertEquals("unmeasured", unmeasuredProbe.getString("thermal_state"))
        assertEquals(false, unmeasuredProbe.getBoolean("thermal_measured"))
        assertEquals(false, unmeasuredProbe.getBoolean("ram_available_measured"))
    }

    @Test
    fun missingComputeBackendAndUnmeasuredInterfaceAvailabilityStayHonest() {
        val missingBackendPrompt = WorkspaceAndCompatibilityJsonParser.parseDevicePromptPreview(
            """{"ok":true,"device_id":"android_test","platform":"android"}"""
        )
        assertEquals("unmeasured", missingBackendPrompt.computeBackend)

        val nullBackendPrompt = WorkspaceAndCompatibilityJsonParser.parseDevicePromptPreview(
            """{"ok":true,"device_id":"android_test","compute_backend":null}"""
        )
        assertEquals("unmeasured", nullBackendPrompt.computeBackend)

        val missingBudgetBackend = SelfwareJsonParser.parseCapabilityPromptBudget(
            """{"ok":true,"tier":"tier1_balanced_8gb"}"""
        )
        assertEquals("unmeasured", missingBudgetBackend.computeBackend)

        val missingProbeGpuBackend = SelfwareJsonParser.parseDeviceProbeReport(
            """{"ok":true,"total_ram_bytes":8589934592,"available_ram_bytes":4294967296}"""
        )
        assertEquals("unmeasured", missingProbeGpuBackend.gpuBackend)

        val missingLoadedModelsBackend = SelfwareJsonParser.parseLoadedModelsReport(
            """{"ok":true,"report":{"router_loaded":false,"builder_loaded":false}}"""
        )
        assertEquals("unmeasured", missingLoadedModelsBackend.backend)

        val togglesReport = WorkspaceAndCompatibilityJsonParser.parseInterfaceTogglesReport(
            """
            {
              "ok": true,
              "interfaces": [
                {"interface": "biometric_hsm", "status": "unmeasured"},
                {"interface": "usb_host"}
              ]
            }
            """.trimIndent()
        )
        assertEquals(2, togglesReport.interfaces.size)
        assertEquals("unmeasured", togglesReport.interfaces[0].status)
        assertEquals("unmeasured", togglesReport.interfaces[1].status)

        assertEquals(
            "UNMEASURED" to HonestStatusLevel.PARTIAL,
            resolveInterfaceStatusBadge("unmeasured")
        )
        assertEquals(
            "ABSENT" to HonestStatusLevel.NEUTRAL,
            resolveInterfaceStatusBadge("hardware_absent")
        )
    }
}
