package design.selfware.substrate

import android.net.TrafficStats
import android.os.Process
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import design.selfware.substrate.bridge.MedGemmaResidencyTier
import design.selfware.substrate.bridge.ModelCompatibilityStatus
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.SelfwareCoreJni
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import design.selfware.substrate.peripherals.AndroidPeripheralBridge
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.util.UUID

/**
 * Isolated non-Compose Android instrumented tests covering M5 JNI & hardware bridges:
 * - Per-Micro-App interface Grant / Revoke / Toggle + Panic Kill-Switch + live Device Prompt
 * - AES-256-GCM Virtual Workspace FS & SCM + StrongBox persistence / post-wipe lazy re-init
 * - Live StatFs/RAM/Thermal Model Compatibility Checker across <8GB, 8GB, 12GB+, ios_simulator
 * - All 6 Medical Mini-App Templates, deterministic clinical math, Elder HAL block, & Burnable Confidant
 *
 * Strictly ZERO `androidx.compose.*` or `androidx.test.espresso.*` imports for Android 17 (API 37) parity.
 */
@RunWith(AndroidJUnit4::class)
class WorkspaceAndCompatibilityInstrumentedTest {

    private fun newTempDirs(prefix: String): Pair<File, Pair<File, File>> {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val root = File(context.cacheDir, "$prefix-${UUID.randomUUID()}").apply { mkdirs() }
        val models = File(root, "models").apply { mkdirs() }
        val vault = File(root, "vault").apply { mkdirs() }
        return root to (models to vault)
    }

    private fun newIsolatedKeystore(): StrongBoxKeystoreManager {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val suffix = UUID.randomUUID().toString()
        return StrongBoxKeystoreManager(
            context = context,
            keyAlias = "design.selfware.substrate.vault.test.$suffix",
            wrappedKeyFilename = "selfware_test_vault_key_$suffix.gcm"
        )
    }

    @Test
    fun m1_perAppGrantRevokeTogglesPanicKillSwitchAndDevicePrompt() {
        assertTrue("Native JNI must load: ${SelfwareCoreJni.loadError}", SelfwareCoreJni.isLoaded)
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val (root, dirs) = newTempDirs("m5-m1-toggles")
        val (modelsDir, vaultDir) = dirs
        val keystoreManager = newIsolatedKeystore()
        val uid = Process.myUid()
        val txBefore = TrafficStats.getUidTxBytes(uid)

        try {
            SelfwareSubstrateClient(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreManager = keystoreManager,
                privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY
            ).use { client ->
                client.syncPeripheralInventory(context)

                val appId = "pediatric_fever_board"
                val grantJson = JSONObject()
                    .put("app_id", appId)
                    .put("interface", "haptics")
                    .put("scope", JSONObject().put("kind", "foreground_session"))
                    .put("user_confirmed", true)
                    .put("granted_at_ms", System.currentTimeMillis())
                    .toString()
                val grantRes = client.authorizePeripheralGrant(grantJson)
                assertTrue("Expected grant ok=true: $grantRes", grantRes.optBoolean("ok", false))

                val cmdJson = JSONObject()
                    .put("cmd", "trigger_haptic")
                    .put("pattern", "click")
                    .put("duration_ms", 40)
                    .put("intensity", 0.5)
                    .toString()
                val allowedBefore = client.authorizePeripheralCommand(appId, cmdJson, isForeground = true)
                assertTrue("Granted haptics should be allowed initially: $allowedBefore", allowedBefore.optBoolean("allowed", false))

                // Disable interface for app via setInterfaceEnabled
                val disabledRes = client.setInterfaceEnabled(appId, "haptics", false)
                assertTrue(disabledRes.ok)
                assertFalse(disabledRes.enabled)
                assertTrue(disabledRes.disabledInterfaces.contains("haptics"))
                assertEquals(0L, disabledRes.cloudEgressBytes)

                val blockedAfterDisable = client.authorizePeripheralCommand(appId, cmdJson, isForeground = true)
                assertFalse("Disabled haptics must be blocked", blockedAfterDisable.optBoolean("allowed", true))

                val promptWhileDisabled = client.buildDevicePromptForContext(context, appId)
                assertTrue(promptWhileDisabled.ok)
                assertTrue(promptWhileDisabled.disabledByUserCount >= 1)
                assertTrue(promptWhileDisabled.osType.isNotBlank())
                assertTrue(promptWhileDisabled.osVersion.isNotBlank())
                assertTrue((promptWhileDisabled.apiLevel ?: 0) > 0)
                assertTrue(promptWhileDisabled.deviceModel.isNotBlank())
                assertTrue(promptWhileDisabled.computeBackend.isNotBlank())
                assertTrue(promptWhileDisabled.prompt.contains("0 B"))
                assertEquals(0L, promptWhileDisabled.cloudEgressBytes)

                // Re-enable then selectively take back (revoke) single interface grant
                val reEnabled = client.setInterfaceEnabled(appId, "haptics", true)
                assertTrue(reEnabled.ok && reEnabled.enabled)
                val revokeSingle = client.revokePeripheralInterface(appId, "haptics")
                assertTrue("Single-interface revoke failed: $revokeSingle", revokeSingle.optBoolean("ok", false))

                val togglesAfterSingleRevoke = client.getInterfaceToggles(appId)
                assertTrue(togglesAfterSingleRevoke.ok)
                assertEquals(12, togglesAfterSingleRevoke.interfaces.size)
                val hapticsEntry = togglesAfterSingleRevoke.interfaces.first { it.interfaceId == "haptics" }
                assertFalse("Revoked interface must show granted=false", hapticsEntry.granted)

                // Grant another interface then trigger global Panic Kill-Switch
                val grantSys = JSONObject()
                    .put("app_id", appId)
                    .put("interface", "system_telemetry")
                    .put("scope", JSONObject().put("kind", "foreground_session"))
                    .put("user_confirmed", true)
                    .put("granted_at_ms", System.currentTimeMillis())
                    .toString()
                assertTrue(client.authorizePeripheralGrant(grantSys).optBoolean("ok", false))
                val killSwitch = client.revokePeripherals(null)
                assertTrue("Kill-switch must succeed: $killSwitch", killSwitch.optBoolean("ok", false))
                val globalDisable = client.setInterfaceEnabled(null, "*", false)
                assertTrue("Global wildcard disable must succeed: ${globalDisable.error}", globalDisable.ok)
                assertFalse(globalDisable.enabled)

                val togglesAfterKill = client.getInterfaceToggles(appId)
                assertTrue(togglesAfterKill.interfaces.none { it.granted })
                assertTrue(
                    "All interfaces must be globally disabled after Kill-Switch",
                    togglesAfterKill.interfaces.all { it.globallyDisabled && !it.userEnabled }
                )

                val deniedAfterKill = client.authorizePeripheralCommand(appId, cmdJson, isForeground = true)
                assertFalse("Command must be denied after Kill-Switch", deniedAfterKill.optBoolean("allowed", true))
                assertEquals("interface_disabled_by_user", deniedAfterKill.optString("reason"))

                // Recover from Kill-Switch: clear global disable, re-enable per-app, re-grant, verify command allowed
                val globalReenable = client.setInterfaceEnabled(null, "*", true)
                assertTrue("Global wildcard re-enable must succeed: ${globalReenable.error}", globalReenable.ok)
                assertTrue(globalReenable.enabled)
                val appReenable = client.setInterfaceEnabled(appId, "haptics", true)
                assertTrue(appReenable.ok && appReenable.enabled)
                val reGrantRes = client.authorizePeripheralGrant(grantJson)
                assertTrue("Re-grant after Kill-Switch recovery must succeed: $reGrantRes", reGrantRes.optBoolean("ok", false))

                val allowedAfterRecovery = client.authorizePeripheralCommand(appId, cmdJson, isForeground = true)
                assertTrue(
                    "Command must be allowed after Kill-Switch recovery and re-grant: $allowedAfterRecovery",
                    allowedAfterRecovery.optBoolean("allowed", false)
                )
            }
        } finally {
            runCatching { keystoreManager.deleteVaultKey() }
            root.deleteRecursively()
        }

        val txAfter = TrafficStats.getUidTxBytes(uid)
        if (txBefore >= 0L && txAfter >= 0L) {
            assertEquals("Expected 0 B UID TX egress delta", 0L, txAfter - txBefore)
        }
    }

    @Test
    fun m2_encryptedWorkspaceFsScmAndStrongBoxPersistenceWithLazyPostWipeReinit() {
        assertTrue(SelfwareCoreJni.isLoaded)
        val (root, dirs) = newTempDirs("m5-m2-workspace")
        val (modelsDir, vaultDir) = dirs
        val keystoreManager = newIsolatedKeystore()
        val uid = Process.myUid()
        val txBefore = TrafficStats.getUidTxBytes(uid)

        try {
            SelfwareSubstrateClient(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreManager = keystoreManager,
                privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY
            ).use { client ->
                val wsId = "clinical_notes_ws"
                val created = client.createWorkspace(wsId, "Encrypted clinical notes")
                assertTrue("createWorkspace failed: ${created.error}", created.ok)

                val emptyWrite = client.writeWorkspaceFile(wsId, "empty.txt", "")
                assertTrue("Empty file write must succeed: ${emptyWrite.error}", emptyWrite.ok)
                val emptyRead = client.readWorkspaceFile(wsId, "empty.txt")
                assertTrue(emptyRead.ok)
                assertEquals("", emptyRead.contentUtf8)

                val writeV1 = client.writeWorkspaceFile(wsId, "notes/patient_prep.md", "v1 questions for clinician")
                assertTrue(writeV1.ok)
                val commitV1 = client.commitWorkspace(wsId, "Checkpoint v1")
                assertTrue("commit v1 failed: ${commitV1.error}", commitV1.ok)
                assertTrue(commitV1.commitHash.isNotBlank())

                val branchRes = client.createWorkspaceBranch(wsId, "draft-questions")
                assertTrue(branchRes.ok)
                val switchBranch = client.switchWorkspaceBranch(wsId, "draft-questions")
                assertTrue(switchBranch.ok)

                val writeV2 = client.writeWorkspaceFile(wsId, "notes/patient_prep.md", "v2 draft edits")
                assertTrue(writeV2.ok)
                val commitV2 = client.commitWorkspace(wsId, "Checkpoint v2 on branch")
                assertTrue(commitV2.ok)

                val log = client.workspaceLog(wsId)
                assertTrue(log.ok)
                assertTrue(log.commits.size >= 2)

                val rb = client.rollbackWorkspace(wsId, commitV1.commitHash)
                assertTrue("Rollback failed: ${rb.error}", rb.ok)
                val afterRb = client.readWorkspaceFile(wsId, "notes/patient_prep.md")
                assertEquals("v1 questions for clinician", afterRb.contentUtf8)
            }

            // Reopen with persisted StrongBox key and verify workspace persisted encrypted on disk
            SelfwareSubstrateClient(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreManager = keystoreManager,
                privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY
            ).use { client2 ->
                val list = client2.listWorkspaces()
                assertTrue(list.ok)
                assertTrue(list.workspaces.any { it.workspaceId == "clinical_notes_ws" })
                val persisted = client2.readWorkspaceFile("clinical_notes_ws", "notes/patient_prep.md")
                assertTrue(persisted.ok)
                assertEquals("v1 questions for clinician", persisted.contentUtf8)

                // Verify wipeAllHealthRecords() fail-closed default + authenticated wipe + lazy re-init on mutating workspace call
                assertTrue(
                    "Default unauthenticated wipeAllHealthRecords() must throw SecurityException",
                    runCatching { client2.wipeAllHealthRecords() }.exceptionOrNull() is SecurityException
                )
                val wipe = client2.wipeAllHealthRecords(
                    requireBiometricVerification = true,
                    biometricVerified = true
                )
                assertTrue(wipe.ok)
                assertTrue(client2.vaultWipedPendingReinit)
                val postWipeWs = client2.createWorkspace("post_wipe_ws", "Fresh key workspace")
                assertTrue("Mutating workspace call after wipe must lazily re-provision StrongBox key", postWipeWs.ok)
                assertFalse(client2.vaultWipedPendingReinit)
            }
        } finally {
            runCatching { keystoreManager.deleteVaultKey() }
            root.deleteRecursively()
        }

        val txAfter = TrafficStats.getUidTxBytes(uid)
        if (txBefore >= 0L && txAfter >= 0L) {
            assertEquals("Expected 0 B UID TX egress delta", 0L, txAfter - txBefore)
        }
    }

    @Test
    fun m3_liveAndCrossProfileModelCompatibilityChecker() {
        assertTrue(SelfwareCoreJni.isLoaded)
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val (root, dirs) = newTempDirs("m5-m3-compat")
        val (modelsDir, vaultDir) = dirs
        val keystoreManager = newIsolatedKeystore()

        try {
            SelfwareSubstrateClient(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreManager = keystoreManager,
                privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY
            ).use { client ->
                // 1. Live Android device probe with StatFs storage
                val liveReport = client.evaluateModelCompatibility(context, modelsDir)
                assertTrue("Live compatibility report failed: ${liveReport.error}", liveReport.ok)
                assertEquals(10, liveReport.models.size)
                assertTrue(liveReport.deviceMetrics.freeStorageMb >= 0L)
                assertEquals(0L, liveReport.cloudEgressBytes)

                // 2. < 8 GB profile -> MedGemma 2 E4B incompatible
                val lowRamProbe = AndroidPeripheralBridge.buildCompatibilityProbeJson(
                    platform = "android",
                    deviceModel = "Budget-4GB",
                    totalRamMb = 4096L,
                    availableRamMb = 2200L,
                    freeStorageMb = 40_000L,
                    thermalStatus = "nominal",
                    soc = "MT6769"
                ).toString()
                val lowRamReport = client.evaluateModelCompatibility(null, modelsDir, 4096, lowRamProbe)
                assertEquals(MedGemmaResidencyTier.UNSUPPORTED_INSUFFICIENT_RAM, lowRamReport.deviceMetrics.medgemmaResidencyTier)
                val q4Low = lowRamReport.models.first { it.modelId == "medgemma-2-e4b-it-ud-q4-k-xl" }
                assertEquals(ModelCompatibilityStatus.INCOMPATIBLE, q4Low.status)

                // 3. 8 GB profile -> SingleResidentSwap, mmproj incompatible
                val midRamProbe = AndroidPeripheralBridge.buildCompatibilityProbeJson(
                    platform = "android",
                    deviceModel = "Seeker",
                    totalRamMb = 8192L,
                    availableRamMb = 4200L,
                    freeStorageMb = 40_000L,
                    thermalStatus = "nominal",
                    soc = "MT6878"
                ).toString()
                val midReport = client.evaluateModelCompatibility(null, modelsDir, 4096, midRamProbe)
                assertEquals(MedGemmaResidencyTier.SINGLE_RESIDENT_SWAP, midReport.deviceMetrics.medgemmaResidencyTier)
                val mmprojMid = midReport.models.first { it.modelId == "medgemma-2-e4b-mmproj-f16" }
                assertEquals(ModelCompatibilityStatus.INCOMPATIBLE, mmprojMid.status)

                // 4. 12 GB+ profile -> FullResident + mmproj compatible
                val highRamProbe = AndroidPeripheralBridge.buildCompatibilityProbeJson(
                    platform = "android",
                    deviceModel = "Galaxy-S25",
                    totalRamMb = 12288L,
                    availableRamMb = 7200L,
                    freeStorageMb = 60_000L,
                    thermalStatus = "nominal",
                    soc = "SM8750"
                ).toString()
                val highReport = client.evaluateModelCompatibility(null, modelsDir, 4096, highRamProbe)
                assertEquals(MedGemmaResidencyTier.FULL_RESIDENT, highReport.deviceMetrics.medgemmaResidencyTier)
                val mmprojHigh = highReport.models.first { it.modelId == "medgemma-2-e4b-mmproj-f16" }
                assertTrue(mmprojHigh.status != ModelCompatibilityStatus.INCOMPATIBLE)

                // 5. ios_simulator fail-closed refusal
                val simProbe = AndroidPeripheralBridge.buildCompatibilityProbeJson(
                    platform = "ios_simulator",
                    deviceModel = "iPhone 17 Pro Simulator",
                    totalRamMb = 16384L,
                    availableRamMb = 8192L,
                    freeStorageMb = 60_000L,
                    thermalStatus = "nominal",
                    soc = "arm64",
                    isSimulator = true
                ).toString()
                val simReport = client.evaluateModelCompatibility(null, modelsDir, 4096, simProbe)
                assertTrue(simReport.models.filter { it.modelId.contains("medgemma") }.all {
                    it.status == ModelCompatibilityStatus.INCOMPATIBLE
                })
            }
        } finally {
            runCatching { keystoreManager.deleteVaultKey() }
            root.deleteRecursively()
        }
    }

    @Test
    fun m4_medicalTemplatesDeterministicMathClinicalRoutingElderHalAndConfidantBurn() {
        assertTrue(SelfwareCoreJni.isLoaded)
        val (root, dirs) = newTempDirs("m5-m4-medical")
        val (modelsDir, vaultDir) = dirs
        val keystoreManager = newIsolatedKeystore()
        val uid = Process.myUid()
        val txBefore = TrafficStats.getUidTxBytes(uid)

        try {
            SelfwareSubstrateClient(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreManager = keystoreManager,
                privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY
            ).use { client ->
                // 1. All 6 medical templates present
                val tpls = client.listMedicalTemplates()
                assertTrue(tpls.ok)
                assertEquals(6, tpls.templates.size)
                assertEquals(0L, tpls.cloudEgressBytes)

                // 2. Pediatric fever deterministic math
                val ped = client.calculatePediatricFeverGuidance(
                    weightKg = 14.0,
                    ageMonths = 36,
                    medication = "acetaminophen"
                )
                assertTrue("Pediatric math failed: ${ped.error}", ped.ok)
                assertTrue(ped.deterministicCompiledMath)
                assertTrue(ped.educationalOnly)
                assertNotNull(ped.referenceRangeMg)
                assertTrue(ped.haiDefDisclaimer.isNotBlank())

                // 3. Polypharmacy lockout (levothyroxine taken 60m ago -> calcium_carbonate locked out for 180m)
                val nowS = 1_700_000_000L
                val poly = client.calculatePolypharmacyLockout(
                    regimenEvents = listOf("levothyroxine" to (nowS - 3600L)),
                    candidateMed = "calcium_carbonate",
                    nowEpochS = nowS
                )
                assertTrue(poly.ok)
                assertTrue(poly.locked)
                assertTrue(poly.lockoutRemainingMin > 0L)

                // 4. Cardiometabolic unit normalization
                val norm = client.normalizeCardiometabolicUnit("glucose", 180.0, "mg/dL", "mmol/L")
                assertTrue(norm.ok)
                assertNotNull(norm.normalizedValue)
                assertEquals("mmol/L", norm.normalizedUnit)

                // 5. Elder EOB HAL Firewall hard-blocks tel: / WebView
                val blockedTel = client.assessElderEobShield(actionOrUri = "tel:555-0199")
                assertFalse(blockedTel.ok)
                assertEquals("hal_firewall_blocked", blockedTel.errorCode)

                // 6. Clinical model routing (>= 8 GB -> MedGemma2E4b, < 8 GB -> 4gb_fallback, blank platform sanitized)
                val lowTier = client.selectClinicalModelTier(
                    JSONObject()
                        .put("platform", "   ")
                        .put("total_ram_mb", 4096)
                        .put("available_ram_mb", 2000)
                        .toString()
                )
                assertTrue("Blank platform must be sanitized cleanly: ${lowTier.error}", lowTier.ok)
                assertTrue(lowTier.fallbackTo4gbTier)
                assertFalse(lowTier.medgemmaE4bSupported)

                val highTier = client.selectClinicalModelTier(
                    JSONObject()
                        .put("platform", "android")
                        .put("total_ram_mb", 12288)
                        .put("available_ram_mb", 7200)
                        .put("requires_multimodal", true)
                        .toString()
                )
                assertTrue(highTier.ok)
                assertTrue(highTier.medgemmaE4bSupported)
                assertFalse(highTier.fallbackTo4gbTier)
                assertTrue(highTier.multimodalSupported)

                // 7. Burnable Confidant immediate burn
                val burn = client.burnConfidantSession(burnNow = true)
                assertTrue(burn.ok)
                assertTrue(burn.burned)
                assertEquals(0, burn.postBurnKvTokens ?: 0)
            }
        } finally {
            runCatching { keystoreManager.deleteVaultKey() }
            root.deleteRecursively()
        }

        val txAfter = TrafficStats.getUidTxBytes(uid)
        if (txBefore >= 0L && txAfter >= 0L) {
            assertEquals("Expected 0 B UID TX egress delta", 0L, txAfter - txBefore)
        }
    }
}
