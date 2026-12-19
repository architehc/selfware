package design.selfware.substrate

import design.selfware.substrate.ui.EndpointEnablementConstants
import design.selfware.substrate.ui.EndpointEnablementEvaluator
import design.selfware.substrate.ui.EndpointEnablementStudioState
import design.selfware.substrate.ui.EndpointPrivacyTier
import design.selfware.substrate.ui.FrontierAaaTokens
import design.selfware.substrate.ui.HonestStatusLevel
import design.selfware.substrate.ui.LocalMixCoResidencyPosture
import design.selfware.substrate.ui.LocalStackHealthStatus
import design.selfware.substrate.ui.LocalStackRuntime
import design.selfware.substrate.ui.QuantizedCheckpointProfile
import design.selfware.substrate.ui.SelfwarePalette
import design.selfware.substrate.ui.SovereignJourneyPreset
import design.selfware.substrate.ui.SovereigntyMilestones
import design.selfware.substrate.ui.WorkloadRoutingRole
import design.selfware.substrate.ui.resolveDualRingColors
import design.selfware.substrate.ui.resolveOnboardingUndoBorderColor
import design.selfware.substrate.ui.resolveOnboardingUndoLabelColor
import design.selfware.substrate.ui.wcagContrastRatio
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.BufferedReader
import java.io.File
import java.io.InputStreamReader
import java.net.InetAddress
import java.net.ServerSocket
import java.nio.file.Files
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicReference

class EndpointEnablementStudioUnitTest {

    @Test
    fun defaultProductionStateBootsUnmeasuredPlanReadyWithZeroCloudAirGapAndSixTierRadar() {
        val state = EndpointEnablementStudioState()
        assertFalse("Production default MUST have isPreviewSandbox = false", state.isPreviewSandbox)
        assertTrue(state.airGapHardLock)
        assertFalse("Unprobed state MUST NOT claim kvFourBitLocked = true", state.kvFourBitLocked)
        assertEquals("Unverified KV", state.kvQuantLockLabel)
        assertEquals(HonestStatusLevel.PARTIAL, state.postureHonestLevel)
        assertEquals(
            HonestStatusLevel.VERIFIED,
            state.copy(zeroEgressLedgerMeasured = true).postureHonestLevel
        )
        assertEquals(LocalStackHealthStatus.PLAN_READY, state.stackHealthStatus)
        assertEquals("PLAN READY · UNMEASURED", state.routingStatusBadgeLabel)
        assertEquals(0, state.scanCount)
        assertTrue(state.endpoints.all { !it.liveProbed && it.latencyMs == 0 })
        assertEquals(EndpointEnablementConstants.AIRGAP_POSTURE_BADGE, state.postureBadgeLabel)
        assertEquals(
            "lora-domain-endpoint-enablement · 3.82 MB",
            state.activeDomainLoraBadge
        )
        assertEquals(0L, state.cloudEgressBytes)
        assertEquals(6, state.endpoints.size)

        val names = state.endpoints.map { it.displayName }
        assertTrue(names.any { it.contains("In-Process Rust (:8787)") })
        assertTrue(names.any { it.contains("Ollama (:11434)") })
        assertTrue(names.any { it.contains("LM Studio (:1234)") })
        assertTrue(names.any { it.contains("llama-server / MLX (:8080)") })
        assertTrue(names.any { it.contains("LAN vLLM / SGLang (RFC1918 mTLS)") })
        assertTrue(names.any { it.contains("OpenRouter ZDR (/api/v1)") })

        val orEntry = state.endpoints.first { it.wireId == "openrouter_zdr_cloud" }
        assertFalse(orEntry.reachableInCurrentMode)
        assertEquals(EndpointPrivacyTier.CLOUD_ZDR_AIRLOCK, orEntry.privacyTier)
        assertTrue(orEntry.statusNote.contains(EndpointEnablementConstants.OPENROUTER_AIRGAP_REFUSAL))

        val rescanned = EndpointEnablementEvaluator.scanEndpoints(state)
        assertEquals(1, rescanned.scanCount)
        assertEquals(0L, rescanned.cloudEgressBytes)
    }

    @Test
    fun ee1PerOriginKeyIsolationBlocksCrossOriginCloudKeyForwardingToLoopbackOrLan() {
        assertTrue(
            EndpointEnablementEvaluator.verifyPerOriginKeyIsolation(
                credentialEndpointUrl = "https://openrouter.ai/api/v1",
                targetEndpointUrl = "https://openrouter.ai:443/api/v1/chat/completions"
            )
        )
        assertTrue(
            EndpointEnablementEvaluator.verifyPerOriginKeyIsolation(
                credentialEndpointUrl = "http://127.0.0.1:11434/v1",
                targetEndpointUrl = "http://127.0.0.1:11434/v1/models"
            )
        )
        // Cloud StrongBox credential MUST NEVER be sent to local loopback or LAN peers
        assertFalse(
            EndpointEnablementEvaluator.verifyPerOriginKeyIsolation(
                credentialEndpointUrl = "https://openrouter.ai/api/v1",
                targetEndpointUrl = "http://127.0.0.1:8787/v1"
            )
        )
        assertFalse(
            EndpointEnablementEvaluator.verifyPerOriginKeyIsolation(
                credentialEndpointUrl = "https://openrouter.ai/api/v1",
                targetEndpointUrl = "http://127.0.0.1:11434/v1"
            )
        )
        assertFalse(
            EndpointEnablementEvaluator.verifyPerOriginKeyIsolation(
                credentialEndpointUrl = "https://openrouter.ai/api/v1",
                targetEndpointUrl = "https://192.168.10.42:8443/v1"
            )
        )
        // Different loopback ports are distinct origins
        assertFalse(
            EndpointEnablementEvaluator.verifyPerOriginKeyIsolation(
                credentialEndpointUrl = "http://127.0.0.1:8080/v1",
                targetEndpointUrl = "http://127.0.0.1:1234/v1"
            )
        )
    }

    @Test
    fun ee3LocalInferenceSpawnerEnforcesLoopbackBindRamAdmissionAndFourBitKvLock() {
        assertEquals(5, LocalStackRuntime.entries.size)
        assertEquals(4, QuantizedCheckpointProfile.entries.size)

        var state = EndpointEnablementStudioState()
        state = EndpointEnablementEvaluator.selectRuntime(state, LocalStackRuntime.LLAMA_SERVER)
        state = EndpointEnablementEvaluator.selectCheckpoint(state, QuantizedCheckpointProfile.OURO_1_4B_LOOPED)
        assertEquals(LocalStackRuntime.LLAMA_SERVER, state.selectedRuntime)
        assertEquals(QuantizedCheckpointProfile.OURO_1_4B_LOOPED, state.selectedCheckpoint)
        assertTrue(state.isRamAdmitted)

        // EE3: Wildcard 0.0.0.0 bind MUST fail closed
        val wildcardRejected = EndpointEnablementEvaluator.spawnLocalStack(state, requestedBindHost = "0.0.0.0")
        assertEquals(LocalStackHealthStatus.REFUSED_GUARD, wildcardRejected.stackHealthStatus)
        assertTrue(wildcardRejected.stackSummary.contains(EndpointEnablementConstants.SPAWNER_NON_LOOPBACK_REFUSAL))

        // RAM budget exceeded MUST fail closed
        val lowRamState = state.copy(
            selectedCheckpoint = QuantizedCheckpointProfile.QWEN4_35B_A3B_GSQ_RCO_PLE,
            ramBudgetMiB = 1024
        )
        val oomRejected = EndpointEnablementEvaluator.spawnLocalStack(lowRamState)
        assertEquals(LocalStackHealthStatus.REFUSED_GUARD, oomRejected.stackHealthStatus)
        assertTrue(oomRejected.stackSummary.contains("REFUSED[spawner_ram_admission_exceeded]"))

        // Pass-2 P0 #3 (Rule-2 Approved): Production (!isPreviewSandbox) NEVER fabricates /health READY
        // without a real loopback /health HTTP 200 probe + persisted selfware.toml receipt!
        val unprobedExternal = EndpointEnablementEvaluator.spawnLocalStack(
            state,
            loopbackHealthProbe = { _, _ -> false }
        )
        assertEquals(LocalStackHealthStatus.UNSUPPORTED_ON_ANDROID_SANDBOX, unprobedExternal.stackHealthStatus)
        assertTrue(unprobedExternal.stackSummary.contains("unsupported_on_android_sandbox"))

        val unprobedInProcess = EndpointEnablementEvaluator.spawnLocalStack(
            EndpointEnablementEvaluator.selectRuntime(state, LocalStackRuntime.IN_PROCESS_RUST),
            loopbackHealthProbe = { _, _ -> false }
        )
        assertEquals(LocalStackHealthStatus.PLAN_READY, unprobedInProcess.stackHealthStatus)
        assertTrue(unprobedInProcess.stackSummary.contains("plan_ready"))

        // With a verified persisted selfware.toml receipt + real HTTP 200 loopback /health probe, production reaches HEALTH_READY!
        val tempDir = Files.createTempDirectory("sw_ee3_prod").toFile()
        try {
            val registered = runBlocking {
                EndpointEnablementEvaluator.registerTomlProfilePersistedIo(state, tempDir)
            }
            assertNotNull(registered.persistedTomlConfigPath)
            assertTrue(File(registered.persistedTomlConfigPath!!).isFile)

            // Non-200 HTTP status codes (e.g. 204 or 503) MUST NOT fabricate HEALTH_READY ("READY · /health 200 OK")
            val non200Spawn = EndpointEnablementEvaluator.spawnLocalStack(
                registered,
                loopbackHealthStatusProbe = { _, _ -> 204 }
            )
            assertFalse(non200Spawn.stackHealthStatus == LocalStackHealthStatus.HEALTH_READY)
            assertEquals(204, non200Spawn.lastHealthHttpStatusCode)

            val spawnedProd = EndpointEnablementEvaluator.spawnLocalStack(
                registered,
                loopbackHealthProbe = { host, port -> host == "127.0.0.1" && port == 8080 }
            )
            assertEquals(LocalStackHealthStatus.HEALTH_READY, spawnedProd.stackHealthStatus)
            assertEquals("READY · /health 200 OK", spawnedProd.stackHealthStatus.badgeLabel)
            assertEquals(200, spawnedProd.lastHealthHttpStatusCode)
            assertFalse("KV lock must stay false until measured runtime/ledger metadata confirms <=4-bit", spawnedProd.kvFourBitLocked)
            val measured4Bit = spawnedProd.copy(
                measuredKvPrecisionLabel = "TurboQuantK3V2",
                kvQuantLockLabel = EndpointEnablementEvaluator.deriveKvQuantLockLabel("TurboQuantK3V2")
            )
            assertTrue(measured4Bit.kvFourBitLocked)
            assertTrue(measured4Bit.kvQuantLockLabel.contains("4-bit TurboQuant/GSQ KV"))
            assertEquals("127.0.0.1", spawnedProd.stackBindHost)
            assertTrue(spawnedProd.stackSummary.contains("/health READY"))
            assertTrue(spawnedProd.stackSummary.contains("4-bit TurboQuant/GSQ KV"))
            assertEquals(0L, spawnedProd.cloudEgressBytes)

            val stopped = EndpointEnablementEvaluator.stopLocalStack(spawnedProd)
            assertEquals(LocalStackHealthStatus.STOPPED, stopped.stackHealthStatus)
            assertTrue(stopped.stackSummary.contains("0 MiB resident"))
        } finally {
            tempDir.deleteRecursively()
        }

        // Explicitly labeled Preview Sandbox (`isPreviewSandbox = true`) isolates simulated demo behavior
        val sandboxSpawned = EndpointEnablementEvaluator.spawnLocalStack(
            EndpointEnablementEvaluator.selectRuntime(
                EndpointEnablementStudioState.previewSandbox(),
                LocalStackRuntime.LLAMA_SERVER
            )
        )
        assertEquals(LocalStackHealthStatus.HEALTH_READY, sandboxSpawned.stackHealthStatus)
        assertTrue(sandboxSpawned.stackSummary.contains("PREVIEW SANDBOX · SIMULATED"))
    }

    @Test
    fun ee2OpenRouterZdrAirlockFailsClosedUnderAirGapAndRequiresAllFourSecurityGates() {
        var state = EndpointEnablementStudioState()
        assertEquals(EndpointEnablementConstants.OPENROUTER_AIRGAP_REFUSAL, state.openRouterRefusalCode)
        assertFalse(state.openRouterUnlocked)

        // Attempting connection while Air-Gap Hard Lock is ON fails closed
        state = EndpointEnablementEvaluator.connectOpenRouterBroker(state)
        assertFalse(state.openRouterUnlocked)
        assertEquals(EndpointEnablementConstants.OPENROUTER_AIRGAP_REFUSAL, state.openRouterRefusalCode)
        assertTrue(state.openRouterCatalog.isEmpty())

        // Switch to Hybrid Airlock Mode, then verify each of the 4 gates is individually enforced
        state = EndpointEnablementEvaluator.setAirGapHardLock(state, airGapLocked = false)
        assertFalse(state.airGapHardLock)
        assertEquals(EndpointEnablementConstants.HYBRID_ZDR_POSTURE_BADGE, state.postureBadgeLabel)

        val noZdr = EndpointEnablementEvaluator.connectOpenRouterBroker(
            EndpointEnablementEvaluator.updateOpenRouterGates(state, zdrDataCollectionDeny = false)
        )
        assertFalse(noZdr.openRouterUnlocked)
        assertEquals(EndpointEnablementConstants.OPENROUTER_ZDR_REFUSAL, noZdr.openRouterRefusalCode)

        val noStrongBox = EndpointEnablementEvaluator.connectOpenRouterBroker(
            EndpointEnablementEvaluator.updateOpenRouterGates(state, strongBoxKeystoreSealed = false)
        )
        assertFalse(noStrongBox.openRouterUnlocked)
        assertEquals(EndpointEnablementConstants.OPENROUTER_STRONGBOX_REFUSAL, noStrongBox.openRouterRefusalCode)

        val noRedaction = EndpointEnablementEvaluator.connectOpenRouterBroker(
            EndpointEnablementEvaluator.updateOpenRouterGates(state, l3PiiRedactionEnabled = false)
        )
        assertFalse(noRedaction.openRouterUnlocked)
        assertEquals(EndpointEnablementConstants.OPENROUTER_L3_REDACTION_REFUSAL, noRedaction.openRouterRefusalCode)

        // With all 4 ZDR gates satisfied, broker unlocks verified tool-capable catalog with 0 plaintext keys
        val unlocked = EndpointEnablementEvaluator.connectOpenRouterBroker(state)
        assertTrue(unlocked.openRouterUnlocked)
        assertNull(unlocked.openRouterRefusalCode)
        assertTrue(unlocked.openRouterCatalog.isNotEmpty())
        assertTrue(unlocked.openRouterCatalog.all { it.supportsFunctionCalling && it.zdrVerified })
        assertFalse(EndpointEnablementEvaluator.containsPlaintextSecret(unlocked.tomlPreview))
        assertTrue(unlocked.tomlPreview.contains("data_collection = \"deny\""))
        assertTrue(unlocked.tomlPreview.contains(EndpointEnablementConstants.STRONGBOX_KEY_REF))
        val unlockedOrEndpoint = unlocked.endpoints.first { it.wireId == "openrouter_zdr_cloud" }
        assertFalse(
            "Production (!isPreviewSandbox) must not claim live OpenRouter reachability without provisioned key + live probe",
            unlockedOrEndpoint.reachableInCurrentMode
        )
        assertFalse(unlockedOrEndpoint.liveProbed)

        // Re-sealing Air-Gap Hard Lock immediately revokes OpenRouter ZDR catalog
        val resealed = EndpointEnablementEvaluator.setAirGapHardLock(unlocked, airGapLocked = true)
        assertTrue(resealed.airGapHardLock)
        assertFalse(resealed.openRouterUnlocked)
        assertEquals(EndpointEnablementConstants.OPENROUTER_AIRGAP_REFUSAL, resealed.openRouterRefusalCode)
        assertTrue(resealed.openRouterCatalog.isEmpty())
    }

    @Test
    fun ee4Ee5Ee6TomlZeroPlaintextSecretsSwcfgUndoRollbackVaultL3PinningAndFourHopFailover() {
        // Secret detector catches plaintext keys and passes StrongBox references
        assertTrue(EndpointEnablementEvaluator.containsPlaintextSecret("api_key = \"sk-or-v1-secret123456789\""))
        assertTrue(EndpointEnablementEvaluator.containsPlaintextSecret("Authorization: Bearer abcdef0123456789"))

        var state = EndpointEnablementStudioState()
        val initialToml = state.tomlPreview
        assertFalse(EndpointEnablementEvaluator.containsPlaintextSecret(initialToml))

        // EE5: Vault L3 / Warden and 270M Router MUST reject cloud targets even when ZDR is unlocked
        assertEquals(
            EndpointEnablementConstants.VAULT_L3_CLOUD_ROUTE_REFUSAL,
            EndpointEnablementEvaluator.validateRoleTargetPrivacy(
                WorkloadRoutingRole.VAULT_L3_WARDEN,
                EndpointPrivacyTier.CLOUD_ZDR_AIRLOCK
            )
        )
        assertEquals(
            EndpointEnablementConstants.VAULT_L3_CLOUD_ROUTE_REFUSAL,
            EndpointEnablementEvaluator.validateRoleTargetPrivacy(
                WorkloadRoutingRole.ROUTER_270M,
                EndpointPrivacyTier.CLOUD_ZDR_AIRLOCK
            )
        )
        assertNull(
            EndpointEnablementEvaluator.validateRoleTargetPrivacy(
                WorkloadRoutingRole.PLANNING_SYNTHESIS,
                EndpointPrivacyTier.CLOUD_ZDR_AIRLOCK
            )
        )

        // Production registerTomlProfile without persisted directory refuses to fake disk registration
        val unpersistedAttempt = EndpointEnablementEvaluator.registerTomlProfile(state, baseFilesDir = null)
        assertEquals(0, unpersistedAttempt.undoDepth)
        assertEquals("PLAN READY · UNPERSISTED", unpersistedAttempt.routingStatusBadgeLabel)

        val tempDir = Files.createTempDirectory("sw_ee4_toml").toFile()
        try {
            // Register snapshot #1 (swcfg_undo_0001) on Dispatchers.IO with verified persisted file + snapshot
            state = runBlocking {
                EndpointEnablementEvaluator.registerTomlProfilePersistedIo(state, tempDir)
            }
            assertEquals(1, state.undoDepth)
            assertEquals("swcfg_undo_0001", state.lastUndoReceiptId)
            assertTrue(state.routingStatusBadgeLabel.contains("swcfg_undo_0001"))
            val persistedTomlFile = File(tempDir, EndpointEnablementConstants.EXPORTED_TOML_RELATIVE_PATH)
            val persistedSnapFile = File(tempDir, "${EndpointEnablementConstants.TOML_SNAPSHOTS_RELATIVE_DIR}/swcfg_undo_0001.toml")
            assertTrue(persistedTomlFile.isFile && persistedTomlFile.length() > 0L)
            assertTrue(persistedSnapFile.isFile && persistedSnapFile.length() > 0L)

            // Mutate state to Hybrid ZDR unlocked + Strata + Qwen4-35B-A3B --ple
            state = EndpointEnablementEvaluator.setAirGapHardLock(state, airGapLocked = false)
            state = EndpointEnablementEvaluator.connectOpenRouterBroker(state)
            state = EndpointEnablementEvaluator.selectRuntime(state, LocalStackRuntime.STRATA)
            state = EndpointEnablementEvaluator.selectCheckpoint(
                state,
                QuantizedCheckpointProfile.QWEN4_35B_A3B_GSQ_RCO_PLE
            )
            assertFalse(EndpointEnablementEvaluator.containsPlaintextSecret(state.tomlPreview))
            assertTrue(state.tomlPreview.contains("[models.openrouter_zdr]"))

            // Even with ZDR unlocked, Vault L3 / Warden remains pinned to LOCAL_LOOPBACK (EE5)
            val vaultBinding = state.roleBindings.first { it.role == WorkloadRoutingRole.VAULT_L3_WARDEN }
            assertEquals(EndpointPrivacyTier.LOCAL_LOOPBACK, vaultBinding.privacyTier)
            assertTrue(vaultBinding.invariantTag.contains("EE5"))

            // EE6: 4-hop llm-doctor failover chain
            assertEquals(4, state.failoverChain.size)
            assertTrue(state.failoverChain[0].contains("Hop 1: In-Process Rust"))
            assertTrue(state.failoverChain[1].contains("Hop 2: Strata"))
            assertTrue(state.failoverChain[2].contains("Hop 3: Paired LAN RFC1918 mTLS"))
            assertTrue(state.failoverChain[3].contains("Hop 4: OpenRouter ZDR"))

            // EE4: 1-tap swcfg_undo_0001 rollback restores exact prior selfware.toml & bindings
            val rolledBack = EndpointEnablementEvaluator.undoLastTomlRegistration(state, tempDir)
            assertEquals(0, rolledBack.undoDepth)
            assertEquals(initialToml, rolledBack.tomlPreview)
            assertEquals(initialToml, persistedTomlFile.readText(Charsets.UTF_8).trimEnd())
            assertTrue(rolledBack.routingStatusBadgeLabel.contains("ROLLED BACK · swcfg_undo_0001"))
        } finally {
            tempDir.deleteRecursively()
        }
    }

    @Test
    fun responsiveDualPaneBentoActivatesAt600dpAndCollapsesUnderLargeFontScale() {
        assertFalse(EndpointEnablementEvaluator.shouldUseDualPaneBento(360f, fontScale = 1.0f))
        assertFalse(EndpointEnablementEvaluator.shouldUseDualPaneBento(412f, fontScale = 1.0f))
        assertTrue(EndpointEnablementEvaluator.shouldUseDualPaneBento(600f, fontScale = 1.0f))
        assertTrue(EndpointEnablementEvaluator.shouldUseDualPaneBento(720f, fontScale = 1.0f))
        assertTrue(EndpointEnablementEvaluator.shouldUseDualPaneBento(1024f, fontScale = 1.0f))
        assertFalse(EndpointEnablementEvaluator.shouldUseDualPaneBento(600f, fontScale = 2.0f))
    }

    @Test
    fun p2VisualPolishDualRingUnfilledTrackAndDisabledUndoClearWcagContrastInLightAndDark() {
        val palettes = listOf(SelfwarePalette.Light, SelfwarePalette.Dark)
        val sampleMilestones = listOf(
            SovereigntyMilestones(), // Lv.1 0/100
            SovereignJourneyPreset.breachCappedQuarantine.milestones, // Breach Cap <=Lv.3
            SovereignJourneyPreset.selfSingularityMaster.milestones // Lv.7 100/100
        )

        for (palette in palettes) {
            for (ms in sampleMilestones) {
                val colors = resolveDualRingColors(ms, palette)
                val outerTrackOnAlt = wcagContrastRatio(colors.outerTrack, palette.panelAlt)
                val innerTrackOnAlt = wcagContrastRatio(colors.innerTrack, palette.panelAlt)
                val outerTrackOnPanel = wcagContrastRatio(colors.outerTrack, palette.panel)
                val innerTrackOnPanel = wcagContrastRatio(colors.innerTrack, palette.panel)
                assertTrue(
                    "Outer unfilled track contrast on panelAlt (${palette.isDark}) = $outerTrackOnAlt < 3.0",
                    outerTrackOnAlt >= 3.0
                )
                assertTrue(
                    "Inner unfilled track contrast on panelAlt (${palette.isDark}) = $innerTrackOnAlt < 3.0",
                    innerTrackOnAlt >= 3.0
                )
                assertTrue(outerTrackOnPanel >= 3.0)
                assertTrue(innerTrackOnPanel >= 3.0)
                assertTrue(wcagContrastRatio(colors.outerProgress, palette.panelAlt) >= 4.5)
                assertTrue(wcagContrastRatio(colors.innerProgress, palette.panelAlt) >= 4.5)
            }

            // Disabled & enabled Undo border (>= 3.0:1) and label (>= 4.5:1) legibility
            for (enabled in listOf(false, true)) {
                val borderColor = resolveOnboardingUndoBorderColor(palette, enabled)
                val labelColor = resolveOnboardingUndoLabelColor(palette, enabled)
                val borderOnPanel = wcagContrastRatio(borderColor, palette.panel)
                val borderOnPanelAlt = wcagContrastRatio(borderColor, palette.panelAlt)
                val labelOnPanelAlt = wcagContrastRatio(labelColor, palette.panelAlt)
                assertTrue(
                    "Undo border (enabled=$enabled, dark=${palette.isDark}) = $borderOnPanel < 3.0",
                    borderOnPanel >= 3.0
                )
                assertTrue(borderOnPanelAlt >= 3.0)
                assertTrue(
                    "Undo label (enabled=$enabled, dark=${palette.isDark}) = $labelOnPanelAlt < 4.5",
                    labelOnPanelAlt >= 4.5
                )
            }
        }

        // Frontier AAA action button fills clear >= 7.0:1 with InkWhite
        for (fill in FrontierAaaTokens.allProminentFills()) {
            assertNotNull(fill)
            assertTrue(wcagContrastRatio(FrontierAaaTokens.InkWhite, fill) >= 7.0)
        }
    }

    @Test
    fun section5LocalMultimodelMixAnd16LoraSoupVerifierChecksCoResidencyQuarantineAndFailClosedGuards() {
        val initial = EndpointEnablementStudioState()
        assertFalse(initial.multimodelMixVerified)
        assertEquals(5, initial.multimodelMixLayers.size)
        val titles = initial.multimodelMixLayers.map { it.title }
        assertTrue(titles.any { it.contains("Calm-Launch + 3 DSP 233.2 MiB") })
        assertTrue(titles.any { it.contains("FG270M v7 + 16-LoRA Soup (alpha*=0.4278)") })
        assertTrue(titles.any { it.contains("Qwen3.5-0.8B Q4_K_M / Ouro-1.4B 4-bit KV") })
        assertTrue(titles.any { it.contains("Silero-VAD -> Whisper/Moonshine -> Mirage-51M Quarantine Fence") })
        assertTrue(titles.any { it.contains("9/9 Frontier & Nano Banana Kinetic Apps Ready · 0 B Cloud") })

        // 1. >= 6 GB device budget (4096 MiB available) -> Simultaneous 781.46 MiB + 16/16 LoRA receipt
        val verified6Gb = EndpointEnablementEvaluator.verifyLocalMultimodelMix(initial)
        assertTrue(verified6Gb.multimodelMixVerified)
        assertEquals(1, verified6Gb.multimodelMixVerifyCount)
        assertEquals(
            LocalMixCoResidencyPosture.SIMULTANEOUS_IN_RAM,
            verified6Gb.multimodelMixPosture
        )
        assertEquals(781.46, verified6Gb.multimodelMixActiveRamMiB, 0.001)
        assertEquals("VERIFIED · 16/16 LORA · 0 B", verified6Gb.multimodelMixStatusBadgeLabel)
        assertTrue(verified6Gb.multimodelMixReceiptText.contains("781.46 MiB"))
        assertTrue(verified6Gb.multimodelMixReceiptText.contains("233.17/250.00 MiB"))
        assertTrue(verified6Gb.multimodelMixReceiptText.contains("16/16 LoRA Soup alpha*=0.4278"))
        assertTrue(verified6Gb.multimodelMixReceiptText.contains("9/9 G1..G9 Ready"))
        assertEquals(0L, verified6Gb.cloudEgressBytes)

        // 2. 3-4 GB low-RAM non-NFC tablet (1400 MiB budget) -> Sequential turboquant_k3v2 595.85 MiB + Ouro L<=2 + Optical QR
        val lowRamTablet = initial.copy(ramBudgetMiB = 1_400)
        val verifiedTablet = EndpointEnablementEvaluator.verifyLocalMultimodelMix(
            lowRamTablet,
            thermalLevel = 2,
            nonNfcTablet = true
        )
        assertTrue(verifiedTablet.multimodelMixVerified)
        assertEquals(
            LocalMixCoResidencyPosture.SEQUENTIAL_DEMAND_PAGED_4BIT_KV,
            verifiedTablet.multimodelMixPosture
        )
        assertEquals(595.85, verifiedTablet.multimodelMixActiveRamMiB, 0.001)
        assertTrue(verifiedTablet.multimodelMixReceiptText.contains("turboquant_k3v2"))
        assertTrue(verifiedTablet.multimodelMixReceiptText.contains("Ouro L=2"))
        assertTrue(verifiedTablet.multimodelMixReceiptText.contains("Tablet Optical QR Fallback"))

        // 3. Fail-closed guards: Quarantined LFM3, < 48 kHz Nyquist, and < 700 MiB HWI1 floor
        val quarantinedBlocked = EndpointEnablementEvaluator.verifyLocalMultimodelMix(
            initial,
            quarantinedSlotRequested = true
        )
        assertFalse(quarantinedBlocked.multimodelMixVerified)
        assertEquals(
            LocalMixCoResidencyPosture.BLOCKED_QUARANTINED_OR_OOM,
            quarantinedBlocked.multimodelMixPosture
        )
        assertEquals(
            EndpointEnablementConstants.QUARANTINED_LFM3_REFUSAL,
            quarantinedBlocked.multimodelMixStatusBadgeLabel
        )

        val sub48kBlocked = EndpointEnablementEvaluator.verifyLocalMultimodelMix(
            initial,
            audioSampleRateHz = 16_000
        )
        assertFalse(sub48kBlocked.multimodelMixVerified)
        assertEquals(
            EndpointEnablementConstants.SUB_48KHZ_NYQUIST_REFUSAL,
            sub48kBlocked.multimodelMixStatusBadgeLabel
        )

        val oomBlocked = EndpointEnablementEvaluator.verifyLocalMultimodelMix(
            initial.copy(ramBudgetMiB = 640)
        )
        assertFalse(oomBlocked.multimodelMixVerified)
        assertEquals(
            EndpointEnablementConstants.INSUFFICIENT_MIX_RAM_REFUSAL,
            oomBlocked.multimodelMixStatusBadgeLabel
        )
    }

    @Test
    fun healthProbeFailsClosedOnSimulatedMainThreadAndReachesHealthReadyOnDispatchersIoAgainstEphemeralHttpServer() {
        val healthHits = AtomicInteger(0)
        val running = AtomicBoolean(true)
        val serverSocket = ServerSocket(0, 16, InetAddress.getByName("127.0.0.1"))
        val ephemeralPort = serverSocket.localPort
        val serverThread = Thread({
            while (running.get() && !serverSocket.isClosed) {
                val client = runCatching { serverSocket.accept() }.getOrNull() ?: break
                try {
                    client.soTimeout = 1_500
                    val reader = BufferedReader(InputStreamReader(client.getInputStream(), Charsets.US_ASCII))
                    val requestLine = reader.readLine().orEmpty()
                    while (true) {
                        val header = reader.readLine() ?: break
                        if (header.isEmpty()) break
                    }
                    val isHealthGet = requestLine.startsWith("GET /health ")
                    val bodyBytes = if (isHealthGet) {
                        healthHits.incrementAndGet()
                        """{"status":"ok"}""".toByteArray(Charsets.UTF_8)
                    } else {
                        """{"status":"not_found"}""".toByteArray(Charsets.UTF_8)
                    }
                    val statusLine = if (isHealthGet) "HTTP/1.1 200 OK" else "HTTP/1.1 404 Not Found"
                    val headerBytes = (
                        "$statusLine\r\n" +
                            "Content-Type: application/json\r\n" +
                            "Content-Length: ${bodyBytes.size}\r\n" +
                            "Connection: close\r\n\r\n"
                        ).toByteArray(Charsets.US_ASCII)
                    client.getOutputStream().apply {
                        write(headerBytes)
                        write(bodyBytes)
                        flush()
                    }
                } catch (_: Throwable) {
                } finally {
                    runCatching { client.close() }
                }
            }
        }, "ephemeral-loopback-http-server").apply {
            isDaemon = true
            start()
        }
        val tempDir = Files.createTempDirectory("sw_ee3_off_main_io").toFile()

        try {
            val callerMainThread = Thread.currentThread()
            EndpointEnablementEvaluator.withAndroidMainThreadPredicate({
                Thread.currentThread() === callerMainThread
            }) {
                // (b) Invoking probeLoopbackHealthStatusCode on the simulated Android UI main thread
                // MUST fail closed immediately with IllegalStateException (never swallowed into -1!).
                val thrown = assertThrows(IllegalStateException::class.java) {
                    EndpointEnablementEvaluator.probeLoopbackHealthStatusCode("127.0.0.1", ephemeralPort)
                }
                assertTrue(
                    "Expected NetworkOnMainThreadForbidden guard message, got: ${thrown.message}",
                    thrown.message.orEmpty().contains("NetworkOnMainThreadForbidden")
                )
                assertEquals("Main-thread guard must reject before opening any socket", 0, healthHits.get())

                // Calling synchronous spawnLocalStack directly on the simulated main thread also fails closed.
                val unpersisted = EndpointEnablementStudioState()
                assertThrows(IllegalStateException::class.java) {
                    EndpointEnablementEvaluator.spawnLocalStack(
                        current = unpersisted,
                        requestedPort = ephemeralPort
                    )
                }
                assertEquals(0, healthHits.get())

                // (a) Off-main-thread probeLoopbackHealthStatusCodeOnIo and spawnLocalStackOnIo execute
                // network I/O on a Dispatchers.IO worker thread (!== callerMainThread) and reach HEALTH_READY!
                val observedProbeWorker = AtomicReference<Thread?>(null)
                val registered = runBlocking {
                    EndpointEnablementEvaluator.registerTomlProfilePersistedIo(
                        current = EndpointEnablementStudioState(),
                        baseFilesDir = tempDir,
                        ioDispatcher = Dispatchers.IO
                    )
                }
                assertNotNull(registered.persistedTomlConfigPath)

                val statusOnIo = runBlocking {
                    EndpointEnablementEvaluator.probeLoopbackHealthStatusCodeOnIo(
                        host = "127.0.0.1",
                        port = ephemeralPort,
                        ioDispatcher = Dispatchers.IO
                    )
                }
                assertEquals(200, statusOnIo)
                assertEquals(1, healthHits.get())

                // Verify worker thread identity and end-to-end real HttpURLConnection spawnLocalStackOnIo -> HEALTH_READY
                val spawnedWithRealHttpOnIo = runBlocking {
                    EndpointEnablementEvaluator.spawnLocalStackOnIo(
                        current = registered,
                        requestedPort = ephemeralPort,
                        ioDispatcher = Dispatchers.IO
                    )
                }
                assertEquals(LocalStackHealthStatus.HEALTH_READY, spawnedWithRealHttpOnIo.stackHealthStatus)
                assertEquals(200, spawnedWithRealHttpOnIo.lastHealthHttpStatusCode)
                assertEquals(2, healthHits.get())
                assertEquals(0L, spawnedWithRealHttpOnIo.cloudEgressBytes)

                val spawnedWithTrackedWorker = runBlocking {
                    EndpointEnablementEvaluator.spawnLocalStackOnIo(
                        current = registered,
                        requestedPort = ephemeralPort,
                        loopbackHealthStatusProbe = { host, port ->
                            observedProbeWorker.set(Thread.currentThread())
                            EndpointEnablementEvaluator.probeLoopbackHealthStatusCode(host, port)
                        },
                        ioDispatcher = Dispatchers.IO
                    )
                }
                assertEquals(LocalStackHealthStatus.HEALTH_READY, spawnedWithTrackedWorker.stackHealthStatus)
                assertNotNull(observedProbeWorker.get())
                assertNotEquals(
                    "HTTP /health probe MUST execute on a background Dispatchers.IO worker, never callerMainThread",
                    callerMainThread,
                    observedProbeWorker.get()
                )
                assertEquals(3, healthHits.get())
            }
        } finally {
            running.set(false)
            runCatching { serverSocket.close() }
            runCatching { serverThread.join(500) }
            tempDir.deleteRecursively()
        }
    }
}
