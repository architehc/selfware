package design.selfware.substrate

import design.selfware.substrate.bridge.KvPrecision
import design.selfware.substrate.bridge.LedgerSecurityStatus
import design.selfware.substrate.bridge.PrivacyLedger
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.ui.EndpointEnablementConstants
import design.selfware.substrate.ui.EndpointEnablementEvaluator
import design.selfware.substrate.ui.EndpointEnablementStudioState
import design.selfware.substrate.ui.EndpointPrivacyTier
import design.selfware.substrate.ui.EndpointProbeObservation
import design.selfware.substrate.ui.FrontierAaaTokens
import design.selfware.substrate.ui.HonestStatusLevel
import design.selfware.substrate.ui.LocalMixCoResidencyPosture
import design.selfware.substrate.ui.LocalStackHealthReceipt
import design.selfware.substrate.ui.LocalStackHealthStatus
import design.selfware.substrate.ui.LocalStackRuntime
import design.selfware.substrate.ui.LoopbackHttpHealthProbeResult
import design.selfware.substrate.ui.MultimodelMixRuntimeReceipt
import design.selfware.substrate.ui.AndroidBiometricAvailability
import design.selfware.substrate.ui.BiometricGateAuthenticating
import design.selfware.substrate.ui.BiometricGateResult
import design.selfware.substrate.ui.OnDiskGgufInspection
import design.selfware.substrate.ui.OpenRouterBrokerReceipt
import design.selfware.substrate.ui.QuantizedCheckpointProfile
import design.selfware.substrate.ui.SelfwarePalette
import design.selfware.substrate.ui.SovereignJourneyPreset
import design.selfware.substrate.ui.SovereigntyMilestones
import design.selfware.substrate.ui.TomlPersistenceReceipt
import design.selfware.substrate.ui.WorkloadRoutingRole
import design.selfware.substrate.ui.executeFailClosedHealthVaultWipe
import design.selfware.substrate.ui.resolveDualRingColors
import design.selfware.substrate.ui.resolveOnboardingUndoBorderColor
import design.selfware.substrate.ui.resolveOnboardingUndoLabelColor
import design.selfware.substrate.ui.wcagContrastRatio
import java.io.File
import java.net.InetAddress
import java.net.ServerSocket
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.nio.file.Files
import java.security.MessageDigest
import java.util.concurrent.atomic.AtomicReference
import kotlin.concurrent.thread
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class EndpointEnablementStudioUnitTest {

    private fun measuredZeroByteLedger(
        kvPrecision: KvPrecision? = KvPrecision.ROTATED_Q4_0,
        airGapLocked: Boolean = true,
        cloudBytesSent: Long = 0L,
        cloudBytesMeasured: Boolean = true
    ): PrivacyLedger = PrivacyLedger(
        privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY,
        airGapLocked = airGapLocked,
        cloudBytesSent = cloudBytesSent,
        lanBytesSent = 0L,
        kvPrecision = kvPrecision,
        activeModels = emptyList(),
        cloudBytesMeasured = cloudBytesMeasured,
        lanBytesMeasured = true,
        securityStatus = LedgerSecurityStatus.MEASURED,
        txAccountingBasis = if (cloudBytesMeasured) {
            design.selfware.substrate.bridge.NetworkSocketOutcome.TX_ACCOUNTING_BASIS_MEASURED
        } else {
            design.selfware.substrate.bridge.NetworkSocketOutcome.TX_ACCOUNTING_BASIS_UNMEASURED
        },
        osSocketPosture = if (cloudBytesMeasured && cloudBytesSent == 0L) {
            PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_ZERO
        } else if (cloudBytesSent > 0L) {
            PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_CLOUD_NON_ZERO
        } else {
            PrivacyLedger.OS_SOCKET_POSTURE_UNMEASURED
        }
    )

    @Test
    fun defaultStateBootsInZeroCloudAirGapWithDomainLoraAndSixTierRadar() {
        val state = EndpointEnablementStudioState(airGapHardLock = true)
        assertTrue(state.airGapHardLock)
        // Rule 2 & Rule 3 contract update (§4.3 & Mobile P1 #8): Air-Gap boolean alone MUST NOT render VERIFIED;
        // default unprobed state renders AIRGAP_CONFIGURED_UNPROBED_BADGE at HonestStatusLevel.INFO.
        assertFalse(state.hasMeasuredZeroEgressReceipt)
        assertEquals(EndpointEnablementConstants.AIRGAP_CONFIGURED_UNPROBED_BADGE, state.postureBadgeLabel)
        assertEquals(HonestStatusLevel.INFO, state.postureHonestLevel)
        assertEquals(
            "lora-domain-endpoint-enablement · 3.82 MB",
            state.activeDomainLoraBadge
        )
        assertEquals(0L, state.cloudEgressBytes)
        assertEquals(6, state.endpoints.size)

        // None of the 6 constant catalog endpoints may claim simulated reachability before a live probe
        assertTrue(state.endpoints.none { it.reachableInCurrentMode })
        assertTrue(state.endpoints.none { it.probed })
        assertTrue(
            state.endpoints
                .filter { it.wireId != "openrouter_zdr_cloud" }
                .all { it.statusNote.contains("CONFIGURED (UNVERIFIED)") && it.latencyLabel == "UNPROBED" }
        )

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

        // Unprobed scan increments scanCount without fabricating reachability or zero-egress verification
        val rescanned = EndpointEnablementEvaluator.scanEndpoints(state)
        assertEquals(1, rescanned.scanCount)
        assertFalse(rescanned.hasMeasuredZeroEgressReceipt)
        assertEquals(HonestStatusLevel.INFO, rescanned.postureHonestLevel)
        assertTrue(rescanned.endpoints.none { it.reachableInCurrentMode })

        // Positive receipt path: real measured 0 B ledger + loopback probe promotes posture to VERIFIED
        val probedScan = EndpointEnablementEvaluator.scanEndpoints(
            current = rescanned,
            endpointProber = { entry ->
                if (entry.wireId == "ollama_11434") {
                    EndpointProbeObservation(
                        reachable = true,
                        measuredLatencyMs = 5,
                        httpStatusCode = 200,
                        statusDetail = "PROBED /health 200 OK"
                    )
                } else {
                    EndpointProbeObservation(
                        reachable = false,
                        measuredLatencyMs = 0,
                        httpStatusCode = 0,
                        statusDetail = "UNREACHABLE"
                    )
                }
            },
            measuredLedger = measuredZeroByteLedger()
        )
        assertEquals(2, probedScan.scanCount)
        assertTrue(probedScan.hasMeasuredZeroEgressReceipt)
        assertEquals(EndpointEnablementConstants.AIRGAP_POSTURE_BADGE, probedScan.postureBadgeLabel)
        assertEquals(HonestStatusLevel.VERIFIED, probedScan.postureHonestLevel)
        assertEquals(1, probedScan.endpoints.count { it.reachableInCurrentMode })
        assertTrue(probedScan.endpoints.first { it.wireId == "ollama_11434" }.reachableInCurrentMode)
        // Cloud ZDR endpoint MUST NOT even be probed while airGapHardLock == true
        assertFalse(probedScan.endpoints.first { it.wireId == "openrouter_zdr_cloud" }.probed)

        // P1 #3 negative test: subsequent scan without a fresh measuredLedger witness MUST fail closed to UNMEASURED (never sticky green)
        val unprobedFollowUp = EndpointEnablementEvaluator.scanEndpoints(
            current = probedScan,
            measuredLedger = null
        )
        assertFalse(unprobedFollowUp.hasMeasuredZeroEgressReceipt)
        assertEquals(EndpointEnablementConstants.AIRGAP_CONFIGURED_UNPROBED_BADGE, unprobedFollowUp.postureBadgeLabel)
        assertEquals(HonestStatusLevel.INFO, unprobedFollowUp.postureHonestLevel)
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

        var state = EndpointEnablementStudioState(airGapHardLock = true)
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

        // Unverified spawn without a /health receipt MUST NOT advance to HEALTH_READY
        val unverifiedSpawn = EndpointEnablementEvaluator.spawnLocalStack(state)
        assertEquals(LocalStackHealthStatus.UNVERIFIED_NO_RECEIPT, unverifiedSpawn.stackHealthStatus)
        assertFalse(unverifiedSpawn.kvFourBitConfirmed)
        assertTrue(unverifiedSpawn.stackSummary.contains("UNVERIFIED[missing_health_receipt]"))

        val errorReceiptSpawn = EndpointEnablementEvaluator.spawnLocalStack(
            state,
            healthReceipt = LocalStackHealthReceipt(
                verified = false,
                bindHost = "127.0.0.1",
                port = 8080,
                httpStatusCode = 503,
                measuredLatencyMs = 2.5,
                kvFourBitConfirmed = false,
                receiptSource = "loopback_health_probe",
                errorDetail = "Connection refused on 127.0.0.1:8080"
            )
        )
        assertEquals(LocalStackHealthStatus.UNVERIFIED_NO_RECEIPT, errorReceiptSpawn.stackHealthStatus)
        assertFalse(errorReceiptSpawn.kvFourBitConfirmed)

        // HTTP 200 WITHOUT 4-bit KV confirmation MUST fail closed (Mobile P1 #8)
        val unconfirmedKvReceipt = LocalStackHealthReceipt(
            verified = true,
            bindHost = "127.0.0.1",
            port = 8080,
            httpStatusCode = 200,
            measuredLatencyMs = 1.8,
            kvFourBitConfirmed = false,
            receiptSource = "loopback_http_200_f16_kv"
        )
        assertFalse(unconfirmedKvReceipt.isValidNonErrorReceipt)
        val unconfirmedKvSpawn = EndpointEnablementEvaluator.spawnLocalStack(state, healthReceipt = unconfirmedKvReceipt)
        assertEquals(LocalStackHealthStatus.UNVERIFIED_NO_RECEIPT, unconfirmedKvSpawn.stackHealthStatus)
        assertFalse(unconfirmedKvSpawn.kvFourBitConfirmed)

        // probeLiveLocalStackHealth requires BOTH HTTP 200 /health AND <=4-bit KV ledger confirmation
        val f16ProbeReceipt = EndpointEnablementEvaluator.probeLiveLocalStackHealth(
            runtime = LocalStackRuntime.IN_PROCESS_RUST,
            bindHost = "127.0.0.1",
            client = null,
            httpProber = { _, _ -> LoopbackHttpHealthProbeResult(httpStatusCode = 200, measuredLatencyMs = 1.2, responseBody = "{\"ok\":true}") },
            ledgerOverride = measuredZeroByteLedger(kvPrecision = KvPrecision.F16)
        )
        assertNotNull(f16ProbeReceipt)
        assertFalse(f16ProbeReceipt!!.isValidNonErrorReceipt)
        assertFalse(f16ProbeReceipt.kvFourBitConfirmed)

        val validQ4ProbeReceipt = EndpointEnablementEvaluator.probeLiveLocalStackHealth(
            runtime = LocalStackRuntime.LLAMA_SERVER,
            bindHost = "127.0.0.1",
            client = null,
            httpProber = { _, _ -> LoopbackHttpHealthProbeResult(httpStatusCode = 200, measuredLatencyMs = 2.4, responseBody = "{\"ok\":true}") },
            ledgerOverride = measuredZeroByteLedger(kvPrecision = KvPrecision.TURBOQUANT_K3V2)
        )
        assertNotNull(validQ4ProbeReceipt)
        assertTrue(validQ4ProbeReceipt!!.isValidNonErrorReceipt)
        assertTrue(validQ4ProbeReceipt.kvFourBitConfirmed)

        // Real loopback socket HTTP /health probe verification on 127.0.0.1 ephemeral port
        ServerSocket(0, 1, InetAddress.getByName("127.0.0.1")).use { server ->
            val port = server.localPort
            val responder = thread(start = true) {
                server.accept().use { sock ->
                    val out = sock.getOutputStream()
                    val body = "{\"ok\":true,\"kv_precision\":\"gsq_q4_0\"}"
                    val resp = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: ${body.length}\r\nConnection: close\r\n\r\n$body"
                    out.write(resp.toByteArray(Charsets.UTF_8))
                    out.flush()
                }
            }
            val liveHttp = EndpointEnablementEvaluator.probeLoopbackHttpHealth("127.0.0.1", port)
            responder.join(1000)
            assertEquals(200, liveHttp.httpStatusCode)
            assertNull(liveHttp.errorDetail)
            assertTrue(EndpointEnablementEvaluator.isFourBitKvConfirmed(null, liveHttp.responseBody))
        }

        // Valid 127.0.0.1 loopback boot with verified /health 200 + 4-bit KV receipt reaches /health READY
        val spawned = EndpointEnablementEvaluator.spawnLocalStack(
            state,
            healthReceipt = validQ4ProbeReceipt,
            measuredLedger = measuredZeroByteLedger(kvPrecision = KvPrecision.TURBOQUANT_K3V2)
        )
        assertEquals(LocalStackHealthStatus.HEALTH_READY, spawned.stackHealthStatus)
        assertTrue(spawned.kvFourBitConfirmed)
        assertEquals("127.0.0.1", spawned.stackBindHost)
        assertTrue(spawned.stackSummary.contains("/health 200 OK on 127.0.0.1:8080"))
        assertTrue(spawned.stackSummary.contains("4-bit TurboQuant/GSQ KV confirmed"))
        assertTrue(spawned.endpoints.first { it.wireId == "llama_mlx_8080" }.reachableInCurrentMode)

        // P1 #3 negative test: re-spawning with measuredLedger == null drops sticky hasMeasuredZeroEgressReceipt fail-closed
        val spawnedWithoutFreshLedger = EndpointEnablementEvaluator.spawnLocalStack(
            current = spawned,
            healthReceipt = validQ4ProbeReceipt,
            measuredLedger = null
        )
        assertFalse(spawnedWithoutFreshLedger.hasMeasuredZeroEgressReceipt)
        assertEquals(EndpointEnablementConstants.AIRGAP_CONFIGURED_UNPROBED_BADGE, spawnedWithoutFreshLedger.postureBadgeLabel)

        // Unprobed local stop resets studio state without claiming unverified daemon process release
        val stoppedUnprobed = EndpointEnablementEvaluator.stopLocalStack(spawned, stopConfirmed = false)
        assertEquals(LocalStackHealthStatus.STOPPED, stoppedUnprobed.stackHealthStatus)
        assertFalse(stoppedUnprobed.kvFourBitConfirmed)
        assertTrue(stoppedUnprobed.stackSummary.contains("CONFIGURED (UNVERIFIED)"))

        val stoppedConfirmed = EndpointEnablementEvaluator.stopLocalStack(spawned, stopConfirmed = true)
        assertEquals(LocalStackHealthStatus.STOPPED, stoppedConfirmed.stackHealthStatus)
        assertTrue(stoppedConfirmed.stackSummary.contains("Local stack stop confirmed"))
    }

    @Test
    fun ee2OpenRouterZdrAirlockFailsClosedUnderAirGapAndRequiresAllFourSecurityGates() {
        var state = EndpointEnablementStudioState(airGapHardLock = true)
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

        // Rule 2 & Rule 3 contract update (§4.3 & Mobile P1 #8): With all 4 local policy booleans ON but
        // no live StrongBox/broker probe receipt, draft is labeled CONFIGURED (UNVERIFIED) and endpoint stays unprobed.
        val unlockedDraft = EndpointEnablementEvaluator.connectOpenRouterBroker(state)
        assertTrue(unlockedDraft.openRouterUnlocked)
        assertFalse(unlockedDraft.openRouterBrokerVerified)
        assertNull(unlockedDraft.openRouterRefusalCode)
        assertTrue(unlockedDraft.openRouterSummary.contains("CONFIGURED (UNVERIFIED)"))
        assertFalse(unlockedDraft.endpoints.first { it.wireId == "openrouter_zdr_cloud" }.reachableInCurrentMode)
        assertTrue(unlockedDraft.openRouterCatalog.isNotEmpty())
        assertTrue(unlockedDraft.openRouterCatalog.all { it.supportsFunctionCalling && it.zdrVerified })
        assertFalse(EndpointEnablementEvaluator.containsPlaintextSecret(unlockedDraft.tomlPreview))
        assertTrue(unlockedDraft.tomlPreview.contains("data_collection = \"deny\""))
        assertTrue(unlockedDraft.tomlPreview.contains(EndpointEnablementConstants.STRONGBOX_KEY_REF))

        // Positive live broker receipt promotes OpenRouter ZDR broker to verified reachable state
        val verifiedBroker = EndpointEnablementEvaluator.connectOpenRouterBroker(
            state,
            brokerReceipt = OpenRouterBrokerReceipt(
                verified = true,
                strongBoxKeyVerified = true,
                httpStatusCode = 200,
                measuredLatencyMs = 112,
                receiptId = "or_zdr_probe_01"
            )
        )
        assertTrue(verifiedBroker.openRouterBrokerVerified)
        assertTrue(verifiedBroker.endpoints.first { it.wireId == "openrouter_zdr_cloud" }.reachableInCurrentMode)

        // Re-sealing Air-Gap Hard Lock immediately revokes OpenRouter ZDR catalog & broker verification
        val resealed = EndpointEnablementEvaluator.setAirGapHardLock(verifiedBroker, airGapLocked = true)
        assertTrue(resealed.airGapHardLock)
        assertFalse(resealed.openRouterUnlocked)
        assertFalse(resealed.openRouterBrokerVerified)
        assertEquals(EndpointEnablementConstants.OPENROUTER_AIRGAP_REFUSAL, resealed.openRouterRefusalCode)
        assertTrue(resealed.openRouterCatalog.isEmpty())
    }

    @Test
    fun ee4Ee5Ee6TomlZeroPlaintextSecretsSwcfgUndoRollbackVaultL3PinningAndFourHopFailover() {
        // Secret detector catches plaintext keys and passes StrongBox references
        assertTrue(EndpointEnablementEvaluator.containsPlaintextSecret("api_key = \"sk-or-v1-secret123456789\""))
        assertTrue(EndpointEnablementEvaluator.containsPlaintextSecret("Authorization: Bearer abcdef0123456789"))

        var state = EndpointEnablementStudioState(airGapHardLock = true)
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

        // Stage draft snapshot #1 (swcfg_undo_0001) — unpersisted in-memory draft MUST report CONFIGURED (UNVERIFIED)
        state = EndpointEnablementEvaluator.registerTomlProfile(state)
        assertEquals(1, state.undoDepth)
        assertEquals("swcfg_undo_0001", state.lastUndoReceiptId)
        assertFalse(state.tomlPersistedConfirmed)
        assertEquals("CONFIGURED (UNVERIFIED) · swcfg_undo_0001", state.routingStatusBadgeLabel)

        // Positive persistence receipt marks selfware.toml registration VERIFIED
        val persisted = EndpointEnablementEvaluator.registerTomlProfile(
            state,
            persistenceReceipt = TomlPersistenceReceipt(
                verified = true,
                persistedPath = "vault://workspaces/default/selfware.toml",
                sha256Hex = "a1b2c3d4e5f60718293a4b5c6d7e8f90"
            )
        )
        assertTrue(persisted.tomlPersistedConfirmed)
        assertEquals("VERIFIED · swcfg_undo_0002", persisted.routingStatusBadgeLabel)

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
        val rolledBack = EndpointEnablementEvaluator.undoLastTomlRegistration(state)
        assertEquals(0, rolledBack.undoDepth)
        assertEquals(initialToml, rolledBack.tomlPreview)
        assertTrue(rolledBack.routingStatusBadgeLabel.contains("ROLLED BACK · swcfg_undo_0001"))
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
        val initial = EndpointEnablementStudioState(airGapHardLock = true)
        assertFalse(initial.multimodelMixVerified)
        assertEquals(5, initial.multimodelMixLayers.size)
        val titles = initial.multimodelMixLayers.map { it.title }
        assertTrue(titles.any { it.contains("Calm-Launch + 3 DSP 233.2 MiB") })
        assertTrue(titles.any { it.contains("FG270M v7 + 16-LoRA Soup (alpha*=0.4278)") })
        assertTrue(titles.any { it.contains("Qwen3.5-0.8B Q4_K_M / Ouro-1.4B 4-bit KV") })
        assertTrue(titles.any { it.contains("Silero-VAD -> Whisper/Moonshine -> Mirage-51M Quarantine Fence") })
        assertTrue(titles.any { it.contains("9/9 Frontier & Nano Banana Kinetic Apps Ready · 0 B Cloud") })

        // 1. Rule 2 & Rule 3 contract update (§4.3 & Mobile P1 #8): Without a live runtime receipt,
        // local parameter check alone MUST remain CONFIGURED (UNVERIFIED) (multimodelMixVerified == false).
        val unprobed6Gb = EndpointEnablementEvaluator.verifyLocalMultimodelMix(initial)
        assertFalse(unprobed6Gb.multimodelMixVerified)
        assertEquals(1, unprobed6Gb.multimodelMixVerifyCount)
        assertEquals(
            LocalMixCoResidencyPosture.SIMULTANEOUS_IN_RAM,
            unprobed6Gb.multimodelMixPosture
        )
        assertEquals(781.46, unprobed6Gb.multimodelMixActiveRamMiB, 0.001)
        assertEquals(EndpointEnablementConstants.CONFIGURED_UNVERIFIED_BADGE, unprobed6Gb.multimodelMixStatusBadgeLabel)
        assertTrue(unprobed6Gb.multimodelMixReceiptText.contains("CONFIGURED (UNVERIFIED)"))

        // Positive runtime receipt with measured RAM, verified models on disk, and measured 0 B ledger -> VERIFIED
        val verified6Gb = EndpointEnablementEvaluator.verifyLocalMultimodelMix(
            initial,
            runtimeReceipt = MultimodelMixRuntimeReceipt(
                verified = true,
                measuredAvailableRamMiB = 3_200,
                verifiedModelCount = 2,
                verifiedLoraPackCount = 16,
                cloudBytesMeasuredZero = true,
                receiptSource = "jni_probe_ledger_and_compat"
            )
        )
        assertTrue(verified6Gb.multimodelMixVerified)
        assertTrue(verified6Gb.hasMeasuredZeroEgressReceipt)
        assertEquals(
            LocalMixCoResidencyPosture.SIMULTANEOUS_IN_RAM,
            verified6Gb.multimodelMixPosture
        )
        assertEquals(781.46, verified6Gb.multimodelMixActiveRamMiB, 0.001)
        assertEquals("VERIFIED · 2 MODELS · 0 B", verified6Gb.multimodelMixStatusBadgeLabel)
        assertTrue(verified6Gb.multimodelMixReceiptText.contains("781.46 MiB"))
        assertEquals(0L, verified6Gb.cloudEgressBytes)

        // P1 #3 negative test: verifyLocalMultimodelMix with cloudBytesMeasuredZero = false or null receipt clears sticky zero-egress receipt
        val mixWithoutMeasuredZero = EndpointEnablementEvaluator.verifyLocalMultimodelMix(
            verified6Gb,
            runtimeReceipt = MultimodelMixRuntimeReceipt(
                verified = true,
                measuredAvailableRamMiB = 3_200,
                verifiedModelCount = 2,
                verifiedLoraPackCount = 16,
                cloudBytesMeasuredZero = false,
                receiptSource = "jni_probe_unmeasured_ledger"
            )
        )
        assertFalse(mixWithoutMeasuredZero.hasMeasuredZeroEgressReceipt)
        assertFalse(mixWithoutMeasuredZero.multimodelMixVerified)
        assertEquals(EndpointEnablementConstants.CONFIGURED_UNVERIFIED_BADGE, mixWithoutMeasuredZero.multimodelMixStatusBadgeLabel)

        val mixUnlockedAirGap = EndpointEnablementEvaluator.verifyLocalMultimodelMix(
            verified6Gb.copy(airGapHardLock = false),
            runtimeReceipt = MultimodelMixRuntimeReceipt(
                verified = true,
                measuredAvailableRamMiB = 3_200,
                verifiedModelCount = 2,
                verifiedLoraPackCount = 16,
                cloudBytesMeasuredZero = true,
                receiptSource = "jni_probe_unlocked_mode"
            )
        )
        assertFalse(mixUnlockedAirGap.hasMeasuredZeroEgressReceipt)
        assertEquals("VERIFIED · 2 MODELS · UNMEASURED", mixUnlockedAirGap.multimodelMixStatusBadgeLabel)

        val mixAfterNullReceipt = EndpointEnablementEvaluator.verifyLocalMultimodelMix(
            verified6Gb,
            runtimeReceipt = null
        )
        assertFalse(mixAfterNullReceipt.hasMeasuredZeroEgressReceipt)

        // 2. 3-4 GB low-RAM non-NFC tablet (1400 MiB budget): unprobed -> CONFIGURED (UNVERIFIED); with receipt -> VERIFIED
        val lowRamTablet = initial.copy(ramBudgetMiB = 1_400)
        val unprobedTablet = EndpointEnablementEvaluator.verifyLocalMultimodelMix(
            lowRamTablet,
            thermalLevel = 2,
            nonNfcTablet = true
        )
        assertFalse(unprobedTablet.multimodelMixVerified)
        assertEquals(EndpointEnablementConstants.CONFIGURED_UNVERIFIED_BADGE, unprobedTablet.multimodelMixStatusBadgeLabel)
        assertTrue(unprobedTablet.multimodelMixReceiptText.contains("Tablet Optical QR Fallback"))

        val verifiedTablet = EndpointEnablementEvaluator.verifyLocalMultimodelMix(
            lowRamTablet,
            thermalLevel = 2,
            nonNfcTablet = true,
            runtimeReceipt = MultimodelMixRuntimeReceipt(
                verified = true,
                measuredAvailableRamMiB = 1_400,
                verifiedModelCount = 1,
                verifiedLoraPackCount = 4,
                cloudBytesMeasuredZero = true,
                receiptSource = "jni_tablet_probe"
            )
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
    fun m1OffMainHealthProbeRejectsMainThreadCallsRunsOnDispatchersIoAndReachesHealthReady() {
        val simulatedMainThread = Thread.currentThread()

        EndpointEnablementEvaluator.withMainThreadDetector({ Thread.currentThread() === simulatedMainThread }) {
            // 1. Accidental blocking probe on the main thread MUST fail loudly instead of swallowing NetworkOnMainThreadException
            val mainGuardErr = assertThrows(IllegalStateException::class.java) {
                EndpointEnablementEvaluator.probeLoopbackHttpHealth("127.0.0.1", 8787)
            }
            assertTrue(mainGuardErr.message.orEmpty().contains("NetworkOnMainThread guard (M1)"))

            // 2. Real ephemeral loopback ServerSocket returning HTTP/1.1 200 OK {"status":"ok"}
            var closedEphemeralPort = 0
            ServerSocket(0, 1, InetAddress.getByName("127.0.0.1")).use { server ->
                val port = server.localPort
                closedEphemeralPort = port
                val responder = thread(start = true, name = "m1-ephemeral-health-server") {
                    server.accept().use { sock ->
                        // Consume request line so socket closes cleanly on macOS/Linux
                        val reader = sock.getInputStream().bufferedReader(Charsets.UTF_8)
                        reader.readLine()
                        val out = sock.getOutputStream()
                        val body = "{\"status\":\"ok\"}"
                        val resp = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: ${body.length}\r\nConnection: close\r\n\r\n$body"
                        out.write(resp.toByteArray(Charsets.UTF_8))
                        out.flush()
                    }
                }

                val observedProbeThread = AtomicReference<Thread?>(null)
                val probeResult = runBlocking {
                    withContext(Dispatchers.IO) {
                        observedProbeThread.set(Thread.currentThread())
                        EndpointEnablementEvaluator.probeEndpointHealthAsync(
                            bindHost = "127.0.0.1",
                            port = port,
                            ioDispatcher = Dispatchers.IO
                        )
                    }
                }
                responder.join(1500)

                assertNotNull(observedProbeThread.get())
                assertNotEquals(
                    "Probe must execute on a non-main Dispatchers.IO worker thread",
                    simulatedMainThread,
                    observedProbeThread.get()
                )
                assertEquals(200, probeResult.httpStatusCode)
                assertNull(probeResult.errorDetail)
                assertEquals("{\"status\":\"ok\"}", probeResult.responseBody.trim())

                // Combine real HTTP 200 probe result with measured 4-bit KV ledger to reach HEALTH_READY cleanly
                val runtime = LocalStackRuntime.IN_PROCESS_RUST
                val liveReceipt = EndpointEnablementEvaluator.probeLiveLocalStackHealth(
                    runtime = runtime,
                    bindHost = "127.0.0.1",
                    client = null,
                    httpProber = { _, _ -> probeResult },
                    ledgerOverride = measuredZeroByteLedger(kvPrecision = KvPrecision.GSQ_Q4_0)
                )
                assertNotNull(liveReceipt)
                assertTrue(liveReceipt!!.isValidNonErrorReceipt)

                val spawnedReady = EndpointEnablementEvaluator.spawnLocalStack(
                    current = EndpointEnablementStudioState(airGapHardLock = true, selectedRuntime = runtime),
                    healthReceipt = liveReceipt,
                    measuredLedger = measuredZeroByteLedger(kvPrecision = KvPrecision.GSQ_Q4_0)
                )
                assertEquals(LocalStackHealthStatus.HEALTH_READY, spawnedReady.stackHealthStatus)
                assertTrue(spawnedReady.kvFourBitConfirmed)
                assertEquals(liveReceipt, spawnedReady.lastVerifiedSpawnReceipt)

                // Forged HEALTH_READY state without a real retained spawn receipt must NOT synthesize fake HTTP 200
                val forgedWithoutReceipt = spawnedReady.copy(lastVerifiedSpawnReceipt = null)
                val rescanned = EndpointEnablementEvaluator.scanEndpoints(forgedWithoutReceipt)
                assertFalse(
                    rescanned.endpoints.first { it.wireId == "in_process_rust_8787" }.reachableInCurrentMode
                )
            }

            // 3. Connection refusal on closed port yields honest UNVERIFIED_NO_RECEIPT + error detail
            val refusedProbe = runBlocking {
                EndpointEnablementEvaluator.probeEndpointHealthAsync(
                    bindHost = "127.0.0.1",
                    port = closedEphemeralPort,
                    connectTimeoutMs = 300,
                    readTimeoutMs = 300,
                    ioDispatcher = Dispatchers.IO
                )
            }
            assertEquals(0, refusedProbe.httpStatusCode)
            assertFalse(refusedProbe.errorDetail.isNullOrBlank())

            val refusedReceipt = EndpointEnablementEvaluator.probeLiveLocalStackHealth(
                runtime = LocalStackRuntime.IN_PROCESS_RUST,
                bindHost = "127.0.0.1",
                client = null,
                httpProber = { _, _ -> refusedProbe },
                ledgerOverride = measuredZeroByteLedger(kvPrecision = KvPrecision.GSQ_Q4_0)
            )
            assertNotNull(refusedReceipt)
            assertFalse(refusedReceipt!!.isValidNonErrorReceipt)

            val refusedSpawn = EndpointEnablementEvaluator.spawnLocalStack(
                current = EndpointEnablementStudioState(airGapHardLock = true, selectedRuntime = LocalStackRuntime.IN_PROCESS_RUST),
                healthReceipt = refusedReceipt,
                measuredLedger = measuredZeroByteLedger(kvPrecision = KvPrecision.GSQ_Q4_0)
            )
            assertEquals(LocalStackHealthStatus.UNVERIFIED_NO_RECEIPT, refusedSpawn.stackHealthStatus)
            assertFalse(refusedSpawn.kvFourBitConfirmed)
            assertNull(refusedSpawn.lastVerifiedSpawnReceipt)
            assertTrue(refusedSpawn.stackSummary.contains("UNVERIFIED[missing_health_receipt]"))
        }
    }

    @Test
    fun m8FailClosedWipeNullGateGgufMagicAndManifestLoopbackContracts() {
        // 1. M8: Null biometricGate MUST refuse wipe fail-closed instead of bypassing authentication
        val nullGateWipe = runBlocking {
            executeFailClosedHealthVaultWipe(activeClient = null, biometricGate = null)
        }.getOrThrow()
        assertFalse(nullGateWipe.ok)
        assertFalse(nullGateWipe.biometricVerified)
        assertEquals(0, nullGateWipe.filesWiped)
        assertTrue(nullGateWipe.error.orEmpty().contains("Wipe Blocked"))

        // Cancelled / failed biometricGate also refuses fail-closed
        val cancelledGate = object : BiometricGateAuthenticating {
            override fun probeAvailability(): AndroidBiometricAvailability = AndroidBiometricAvailability.READY
            override fun hardwarePostureLabel(): String = "test_strongbox_p256"
            override suspend fun authenticate(
                nonce: String,
                intentSummary: String,
                title: String,
                subtitle: String
            ): BiometricGateResult = BiometricGateResult.Cancelled("User tapped cancel")
        }
        val cancelledWipe = runBlocking {
            executeFailClosedHealthVaultWipe(activeClient = null, biometricGate = cancelledGate)
        }.getOrThrow()
        assertFalse(cancelledWipe.ok)
        assertFalse(cancelledWipe.biometricVerified)
        assertTrue(cancelledWipe.error.orEmpty().contains("User tapped cancel"))

        // 2. P0 #2 & P1/P2 #5: OnDiskGgufInspection verifies real 4-byte GGUF magic (0x46554747 v2/v3) + 64-hex SHA-256
        val tempDir = Files.createTempDirectory("sw_gguf_inspect_test").toFile()
        try {
            val validGgufBytes = ByteBuffer.allocate(32).order(ByteOrder.LITTLE_ENDIAN).apply {
                putInt(0x46554747) // 'G','G','U','F' LE
                putInt(3)          // GGUF v3
                putLong(0L)
                putLong(0L)
                putLong(0x0102030405060708L)
            }.array()
            val expectedSha = MessageDigest.getInstance("SHA-256")
                .digest(validGgufBytes)
                .joinToString("") { b -> "%02x".format(b) }

            val validFile = File(tempDir, "router-v5.gguf").apply { writeBytes(validGgufBytes) }
            val okInspect = OnDiskGgufInspection.inspect(validFile, expectedSha256Hex = expectedSha)
            assertTrue(okInspect.validGgufMagic)
            assertEquals(3, okInspect.ggufVersion)
            assertTrue(okInspect.sha256MatchesExpected)
            assertTrue(okInspect.isVerifiedGgufPayload)

            // Wrong expected SHA-256 fails closed
            val badShaInspect = OnDiskGgufInspection.inspect(validFile, expectedSha256Hex = "0".repeat(64))
            assertFalse(badShaInspect.sha256MatchesExpected)
            assertFalse(badShaInspect.isVerifiedGgufPayload)

            // A file ending in ".gguf" containing pickle / non-GGUF bytes MUST fail magic check
            val fakeSuffixFile = File(tempDir, "spoofed_pickle.gguf").apply {
                writeBytes(byteArrayOf(0x80.toByte(), 0x04, 0x95.toByte(), 0x10, 0x00, 0x00, 0x00, 0x00, 0x01, 0x02))
            }
            val fakeInspect = OnDiskGgufInspection.inspect(fakeSuffixFile)
            assertFalse(fakeInspect.validGgufMagic)
            assertFalse(fakeInspect.isVerifiedGgufPayload)
        } finally {
            tempDir.deleteRecursively()
        }

        // 3. Manifest API 29-30 BLE & M4 loopback-only cleartext network_security_config.xml
        val moduleMain = listOf(
            File("src/main"),
            File("app/src/main"),
            File("mobile/android/SelfwareSubstrate/app/src/main")
        ).firstOrNull { File(it, "AndroidManifest.xml").isFile }
        assertNotNull("Expected Android app/src/main directory", moduleMain)
        val manifestXml = File(moduleMain!!, "AndroidManifest.xml").readText(Charsets.UTF_8)
        assertTrue(manifestXml.contains("android.permission.BLUETOOTH\" android:maxSdkVersion=\"30\""))
        assertTrue(manifestXml.contains("android.permission.BLUETOOTH_ADMIN\" android:maxSdkVersion=\"30\""))
        assertTrue(manifestXml.contains("android.permission.BLUETOOTH_SCAN"))
        assertTrue(manifestXml.contains("neverForLocation"))
        assertTrue(manifestXml.contains("android.permission.BLUETOOTH_CONNECT"))
        assertFalse(manifestXml.contains("android.permission.ACCESS_FINE_LOCATION"))
        assertFalse(manifestXml.contains("android.permission.ACCESS_COARSE_LOCATION"))

        val netSecXml = File(moduleMain, "res/xml/network_security_config.xml").readText(Charsets.UTF_8)
        assertTrue(netSecXml.contains("cleartextTrafficPermitted=\"false\""))
        assertTrue(netSecXml.contains(">127.0.0.1</domain>"))
        assertTrue(netSecXml.contains(">localhost</domain>"))
        assertTrue(netSecXml.contains(">::1</domain>"))
        assertFalse(
            "M4 restricts cleartext strictly to 127.0.0.1, localhost, ::1 (no 10.0.2.2 domain)",
            netSecXml.contains(">10.0.2.2</domain>")
        )
    }

    @Test
    fun omittingAirGapHardLockDefaultsFailClosedToFalseAndCannotEarnAirGapVerifiedEvidence() {
        val unprobedDefaultState = EndpointEnablementStudioState()
        assertFalse(
            "EndpointEnablementStudioState() without explicit airGapHardLock must default fail-closed to false",
            unprobedDefaultState.airGapHardLock
        )
        assertFalse(unprobedDefaultState.hasMeasuredZeroEgressReceipt)
        assertFalse(
            EndpointEnablementEvaluator.isMeasuredZeroEgressLedger(
                ledger = measuredZeroByteLedger(),
                airGapHardLock = unprobedDefaultState.airGapHardLock
            )
        )

        val scannedWithoutHardLock = EndpointEnablementEvaluator.scanEndpoints(
            current = unprobedDefaultState,
            measuredLedger = measuredZeroByteLedger()
        )
        assertFalse(
            "Scanning with airGapHardLock = false must NEVER earn hasMeasuredZeroEgressReceipt",
            scannedWithoutHardLock.hasMeasuredZeroEgressReceipt
        )
        assertFalse(
            scannedWithoutHardLock.postureHonestLevel == HonestStatusLevel.VERIFIED
        )
    }
}
