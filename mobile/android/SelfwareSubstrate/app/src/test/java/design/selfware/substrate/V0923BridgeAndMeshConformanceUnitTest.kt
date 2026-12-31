package design.selfware.substrate

import design.selfware.substrate.bridge.AirGapNetworkController
import design.selfware.substrate.bridge.AndroidHardwareBiometricKeyProvisioner
import design.selfware.substrate.bridge.AndroidKeystoreBiometricIntentSigner
import design.selfware.substrate.bridge.BiometricIntentSigner
import design.selfware.substrate.bridge.DeviceMeshHubClient
import design.selfware.substrate.bridge.HardwareBiometricIntentProofBuilder
import design.selfware.substrate.bridge.HardwareBiometricSignedAssertion
import design.selfware.substrate.bridge.HealthWipeResult
import design.selfware.substrate.bridge.HonestKeystoreKeyProvenance
import design.selfware.substrate.bridge.StrongBoxKeystoreManager.KeystoreSecurityLevel
import design.selfware.substrate.bridge.MeshApprovalDecisionBundle
import design.selfware.substrate.bridge.MeshBiometricHardwareProvider
import design.selfware.substrate.bridge.MeshCoreBridge
import design.selfware.substrate.bridge.MeshPairHandshakeBundle
import design.selfware.substrate.bridge.MeshRemoteApprovalCard
import design.selfware.substrate.bridge.MeshSignedPollHeaders
import design.selfware.substrate.bridge.MeshWireValidator
import design.selfware.substrate.bridge.NativeFfiPanicException
import design.selfware.substrate.bridge.NativeMutexPoisonedException
import design.selfware.substrate.bridge.LedgerSecurityStatus
import design.selfware.substrate.bridge.NetworkSocketOutcome
import design.selfware.substrate.bridge.OsSocketTrafficStatsInspector
import design.selfware.substrate.bridge.OsSocketWitnessSnapshot
import design.selfware.substrate.bridge.PinnedTlsSocketFactory
import design.selfware.substrate.bridge.PrivacyDecodeState
import design.selfware.substrate.bridge.PrivacyLedger
import design.selfware.substrate.bridge.PrivacyLedgerOutcomeException
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.SelfwareCoreJni
import design.selfware.substrate.bridge.SelfwareJsonParser
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import design.selfware.substrate.bridge.StrictPrivacySnapshotParser
import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import design.selfware.substrate.bridge.SubstrateKeystoreBackend
import design.selfware.substrate.bridge.reconcileWholeVaultCryptographicWipe
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.Closeable
import java.io.File
import java.io.InputStream
import java.net.InetAddress
import java.net.ServerSocket
import java.net.URL
import java.net.URLEncoder
import java.nio.charset.StandardCharsets
import java.nio.file.Files
import java.security.KeyFactory
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.PrivateKey
import java.security.PublicKey
import java.security.SecureRandom
import java.security.Signature
import java.security.cert.CertificateFactory
import java.security.cert.X509Certificate
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import java.security.spec.PKCS8EncodedKeySpec
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.TimeZone
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicReference
import javax.net.ssl.HttpsURLConnection
import javax.net.ssl.KeyManagerFactory
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLHandshakeException
import javax.net.ssl.SSLServerSocket
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test

/**
 * v0.9.2.3 Bridge, Host-JNI, Split-TX PrivacyLedger, Hardware PQ Biometric Proof,
 * Hardened `/decide` 6-Boolean TOCTOU (`M3`), Pinned LAN TLS (`M4`), Panic Split (`M6`),
 * Fail-Closed Wipe Defaults (`M8`), and `selfware_jni.c` `snprintf` Conformance Suite.
 */
class V0923BridgeAndMeshConformanceUnitTest {

    // ========================================================================
    // 1. P1/P2 #5 — selfware_jni.c `snprintf` Clamping & Exact 113 JNI Exports
    // ========================================================================

    @Test
    fun jniCSnprintfClampingAndExact110AbiExportsVerified() {
        val jniFile = locateAndroidFile("app/src/main/cpp/selfware_jni.c")
        assertNotNull("Expected to locate app/src/main/cpp/selfware_jni.c", jniFile)
        val source = jniFile!!.readText(StandardCharsets.UTF_8)
        val lines = source.lines()

        val jniExportCount = lines.count { it.contains("JNIEXPORT") }
        val javaSymbolCount = lines.count { it.trimStart().startsWith("Java_design_selfware_substrate_") }
        // AGENTS.md Rule-2 sign-off (Wave 44 / v0.9.40): ABI lock updated from 115 -> 120 JNI exports after adding
        // guarded partial-mutation WAL commit/reconciliation, explicit model fallback consent,
        // connectivity transition continuity, and role-specific model policy exports.
        assertEquals("ABI lock requires exact 120 JNIEXPORT declarations", 120, jniExportCount)
        assertEquals("ABI lock requires exact 120 Java_design_selfware_substrate_* symbols", 120, javaSymbolCount)
        assertTrue(source.contains("Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeSetDebugTestSeamsJson"))
        assertTrue(source.contains("Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativePollOsUidSocketWitnessFromKernelJson"))
        assertTrue(source.contains("Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativePollOsUidSocketWitnessInjectedDebugJson"))
        assertTrue(source.contains("Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeRecoverPendingRollbacksJson"))
        assertTrue(source.contains("Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeEvaluateBoundedFunctionGemmaProposalJson"))
        assertTrue(source.contains("Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeCommitGuardedMutationJson"))
        assertTrue(source.contains("Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeReconcileMutationCheckpointsJson"))
        assertTrue(source.contains("Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeProposeModelFallbackJson"))
        assertTrue(source.contains("Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeNotifyConnectivityTransitionJson"))
        assertTrue(source.contains("Java_design_selfware_substrate_bridge_SelfwareCoreJni_nativeModelRolePolicyJson"))

        assertTrue(
            "selfware_jni.c must define append_snprintf_checked with negative & truncation clamping",
            source.contains("static bool append_snprintf_checked(") &&
                source.contains("if (n < 0)") &&
                source.contains("(size_t)n >= rem")
        )
        val rawUncheckedSnprintf = lines.filter { line ->
            val trimmed = line.trim()
            !trimmed.startsWith("//") &&
                !trimmed.startsWith("*") &&
                Regex("""\bsnprintf\s*\(""").containsMatchIn(trimmed)
        }
        assertTrue(
            "All raw snprintf calls in selfware_jni.c must route through append_snprintf_checked, found: $rawUncheckedSnprintf",
            rawUncheckedSnprintf.isEmpty()
        )
    }

    // ========================================================================
    // 2. P0 #1 & P0 #2 — Split-TX Outcome, Unmeasured Ledger Default & Non-Swallowed Errors
    // ========================================================================

    @Test
    fun privacyLedgerDefaultsToUnmeasuredAndDerivesCloudBytesMeasuredStrictly() {
        val defaultLedger = PrivacyLedger()
        assertFalse("Fresh PrivacyLedger() must NEVER default cloudBytesMeasured to true", defaultLedger.cloudBytesMeasured)
        assertFalse("Fresh PrivacyLedger() must NEVER default lanBytesMeasured to true", defaultLedger.lanBytesMeasured)
        assertEquals(design.selfware.substrate.bridge.LedgerSecurityStatus.UNKNOWN_BLOCKED, defaultLedger.securityStatus)
        assertTrue("Fresh PrivacyLedger() must be fail-closed blocked by default", defaultLedger.isFailClosedBlocked)
        assertEquals("UNKNOWN / BLOCKED", defaultLedger.cloudBytesDisplay)
        assertEquals("UNKNOWN / BLOCKED", defaultLedger.lanBytesDisplay)
        assertEquals("unmeasured", defaultLedger.txAccountingBasis)
        assertEquals("unmeasured", defaultLedger.osSocketPosture)
        assertFalse(defaultLedger.ledgerDegraded)
        assertEquals("unmeasured", NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ZERO_BLOCKED)

        // Missing basis & posture in JSON -> cloudBytesMeasured MUST be false and isFailClosedBlocked MUST be true
        val missingBasisLedger = SelfwareJsonParser.parsePrivacyLedger(
            """{"privacy_mode":"sovereign_device_only","air_gap_locked":true,"cloud_bytes_sent":0,"lan_bytes_sent":0}"""
        )
        assertFalse(missingBasisLedger.cloudBytesMeasured)
        assertTrue("Unmeasured cloud bytes must hold isFailClosedBlocked == true", missingBasisLedger.isFailClosedBlocked)
        assertEquals("UNKNOWN / BLOCKED", missingBasisLedger.cloudBytesDisplay)
        assertEquals("unmeasured", missingBasisLedger.txAccountingBasis)
        assertEquals("unmeasured", missingBasisLedger.osSocketPosture)

        // measured_zero posture + estimated_headers_measured_body basis -> cloudBytesMeasured MUST be false & isFailClosedBlocked == true
        val splitTxLedger = SelfwareJsonParser.parsePrivacyLedger(
            """
            {
              "privacy_mode": "allow_private_lan_pairing",
              "air_gap_locked": false,
              "cloud_bytes_sent": 0,
              "lan_bytes_sent": 660,
              "os_socket_posture": "measured_zero",
              "tx_accounting_basis": "estimated_headers_measured_body",
              "ledger_degraded": false
            }
            """.trimIndent()
        )
        assertFalse(splitTxLedger.cloudBytesMeasured)
        assertTrue(splitTxLedger.isFailClosedBlocked)
        assertEquals("estimated_headers_measured_body", splitTxLedger.txAccountingBasis)

        // measured_zero posture + measured basis + ledger_degraded=true -> cloudBytesMeasured MUST be false
        val degradedLedger = SelfwareJsonParser.parsePrivacyLedger(
            """
            {
              "privacy_mode": "sovereign_device_only",
              "air_gap_locked": true,
              "cloud_bytes_sent": 0,
              "lan_bytes_sent": 0,
              "os_socket_posture": "measured_zero",
              "tx_accounting_basis": "measured",
              "ledger_degraded": true
            }
            """.trimIndent()
        )
        assertFalse(degradedLedger.cloudBytesMeasured)
        assertTrue(degradedLedger.ledgerDegraded)
        assertTrue(degradedLedger.isFailClosedBlocked)

        // ONLY (!ledgerDegraded && osSocketPosture == "measured_zero" && txAccountingBasis == "measured") -> true
        val measuredZeroJson = """
            {
              "privacy_mode": "sovereign_device_only",
              "air_gap_locked": true,
              "cloud_bytes_sent": 0,
              "lan_bytes_sent": 0,
              "egress_blocks": 0,
              "kv_compression_ratio": 4.2,
              "vault_encrypted": true,
              "os_socket_posture": "measured_zero",
              "tx_accounting_basis": "measured",
              "ledger_degraded": false
            }
        """.trimIndent()
        val verifiedMeasured = SelfwareJsonParser.parsePrivacyLedger(measuredZeroJson)
        assertTrue(verifiedMeasured.cloudBytesMeasured)
        assertFalse(verifiedMeasured.isFailClosedBlocked)
        assertEquals("0 B", verifiedMeasured.cloudBytesDisplay)

        val strictState = StrictPrivacySnapshotParser.parseFailClosed(measuredZeroJson)
        assertTrue(strictState is PrivacyDecodeState.Verified)
        assertTrue((strictState as PrivacyDecodeState.Verified).ledger.cloudBytesMeasured)

        val strictEstimatedState = StrictPrivacySnapshotParser.parseFailClosed(
            measuredZeroJson.replace("\"measured\"", "\"estimated\"")
        )
        assertTrue(strictEstimatedState is PrivacyDecodeState.Verified)
        assertFalse((strictEstimatedState as PrivacyDecodeState.Verified).ledger.cloudBytesMeasured)
    }

    @Test
    fun splitTxNetworkSocketOutcomeAdvancesLedgerAndFailsClosedWithoutSwallowingErrors() {
        withTemporarySubstrateClient(privacyMode = PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING) { client, _ ->
            val initial = client.privacyLedger()
            assertFalse(initial.cloudBytesMeasured)
            assertFalse(client.ledgerDegraded)

            val outcome = NetworkSocketOutcome(
                purpose = "mesh_poll_approvals",
                url = "https://192.168.1.42:8443/api/mesh/approvals",
                resolvedIp = "192.168.1.42",
                method = "GET",
                statusCode = 200,
                txBytes = 660L,
                rxBytes = 320L,
                blocked = false,
                hardLocked = false,
                estimatedHeaderTxBytes = 148L,
                measuredBodyTxBytes = 512L,
                txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY
            )
            val wireJson = JSONObject(outcome.toJsonString())
            assertEquals("estimated_headers_measured_body", wireJson.getString("tx_accounting_basis"))
            assertEquals(148L, wireJson.getLong("estimated_header_tx_bytes"))
            assertEquals(512L, wireJson.getLong("measured_body_tx_bytes"))
            assertEquals(660L, wireJson.getLong("tx_bytes"))

            client.recordNetworkOutcome(outcome)
            val updated = client.privacyLedger()
            assertEquals(0L, updated.cloudBytesSent)
            assertEquals(660L, updated.lanBytesSent)
            assertEquals("estimated_headers_measured_body", updated.txAccountingBasis)
            assertFalse(
                "Split estimated-header / measured-body outcome must report cloudBytesMeasured == false",
                updated.cloudBytesMeasured
            )
            assertFalse(client.ledgerDegraded)

            // Malformed JSON fed to recordNetworkOutcomeRawJson MUST throw PrivacyLedgerOutcomeException and set ledgerDegraded=true
            try {
                client.recordNetworkOutcomeRawJson("{malformed_outcome_json")
                fail("Expected PrivacyLedgerOutcomeException on malformed outcome JSON")
            } catch (expected: PrivacyLedgerOutcomeException) {
                assertTrue(expected.errorCode.isNotBlank())
            }
            assertTrue("Client must latch ledgerDegraded == true fail-closed on outcome error", client.ledgerDegraded)
            val afterError = client.privacyLedger()
            assertTrue(afterError.ledgerDegraded)
            assertFalse(afterError.cloudBytesMeasured)
        }

        // Also verify AirGapNetworkController.emitOutcome NEVER swallows bridge errors in runCatching!
        withTemporarySubstrateClient { client, _ ->
            val net = AirGapNetworkController(initiallyHardLocked = false)
            net.bindCoreBridge(client)
            val contradictoryOutcome = NetworkSocketOutcome(
                purpose = "mesh_poll_approvals",
                url = "https://192.168.1.42:8443/api/mesh/approvals",
                txBytes = 128L,
                estimatedHeaderTxBytes = 128L,
                measuredBodyTxBytes = 0L,
                txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_MEASURED
            )
            try {
                net.emitOutcome(contradictoryOutcome)
                fail("AirGapNetworkController.emitOutcome must NOT swallow PrivacyLedgerOutcomeException")
            } catch (expected: PrivacyLedgerOutcomeException) {
                assertEquals("contradictory_measured_basis", expected.errorCode)
            }
            assertTrue(client.ledgerDegraded)
            assertTrue(net.ledgerDegraded)
            assertTrue(net.telemetrySnapshot.ledgerDegraded)
        }
    }

    @Test
    fun hostJniRequirementEnforcedAndClientUsesNativeRustCoreWhenConfigured() {
        val configuredHostDir = System.getProperty(SelfwareCoreJni.HOST_JNI_DIR_PROPERTY)?.trim()?.takeIf { it.isNotEmpty() }
            ?: System.getenv(SelfwareCoreJni.HOST_JNI_DIR_ENV)?.trim()?.takeIf { it.isNotEmpty() }
        val hostRequired = SelfwareCoreJni.isHostJniRequired()

        withTemporarySubstrateClient(privacyMode = PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING) { client, _ ->
            if (configuredHostDir != null || hostRequired) {
                assertTrue(
                    "SelfwareCoreJni.isLoaded must be true when Host-JNI is configured ($configuredHostDir) or required ($hostRequired)",
                    SelfwareCoreJni.isLoaded
                )
                assertFalse(
                    "SelfwareSubstrateClient must execute against native Rust core (not JVM fallback) when Host-JNI is configured",
                    client.isUsingJvmFallbackCore
                )
            }
            if (SelfwareCoreJni.isLoaded) {
                assertFalse(client.isUsingJvmFallbackCore)
            }

            // 1. Blocked 0-byte outcomes (even if wire JSON claims "measured" without os_socket_measured_zero witness)
            //    MUST NEVER advance txAccountingBasis to "measured"!
            client.recordNetworkOutcome(
                NetworkSocketOutcome(
                    purpose = "mesh_poll_approvals",
                    url = "https://192.168.1.42:8443/api/mesh/approvals",
                    method = "GET",
                    txBytes = 0L,
                    rxBytes = 0L,
                    blocked = true,
                    blockReason = "air_gap_hard_locked",
                    hardLocked = false,
                    estimatedHeaderTxBytes = 0L,
                    measuredBodyTxBytes = 0L,
                    txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ZERO_BLOCKED
                )
            )
            val afterZeroBlocked = client.privacyLedger()
            assertEquals("unmeasured", afterZeroBlocked.txAccountingBasis)
            assertFalse(afterZeroBlocked.cloudBytesMeasured)

            client.recordNetworkOutcomeRawJson(
                """{"purpose":"mesh_decide_approval","url":"https://192.168.1.42:8443/api/mesh/approvals/appr_1/decide","method":"POST","tx_bytes":0,"rx_bytes":0,"estimated_header_tx_bytes":0,"measured_body_tx_bytes":0,"tx_accounting_basis":"measured","blocked":true,"egress_blocked":true,"hard_locked":false}"""
            )
            val afterForgedBlockedMeasured = client.privacyLedger()
            assertEquals(
                "Blocked zero-byte outcome without os_socket_measured_zero witness must NEVER advance txAccountingBasis to measured",
                "unmeasured",
                afterForgedBlockedMeasured.txAccountingBasis
            )
            assertFalse(afterForgedBlockedMeasured.cloudBytesMeasured)

            // 2. Non-blocked 0-byte outcome without os_socket_measured_zero witness ALSO must remain "unmeasured"
            client.recordNetworkOutcomeRawJson(
                """{"purpose":"mesh_decide_ack_verified","url":"https://192.168.1.42:8443/api/mesh/approvals/appr_1/decide","method":"POST","tx_bytes":0,"rx_bytes":0,"estimated_header_tx_bytes":0,"measured_body_tx_bytes":0,"tx_accounting_basis":"measured","blocked":false,"egress_blocked":false,"hard_locked":false}"""
            )
            val afterZeroByteUnwitnessed = client.privacyLedger()
            assertEquals("unmeasured", afterZeroByteUnwitnessed.txAccountingBasis)
            assertFalse(afterZeroByteUnwitnessed.cloudBytesMeasured)

            // 3. Split-byte LAN outcome advances lanBytesSent and sets txAccountingBasis = "estimated_headers_measured_body"
            client.recordNetworkOutcome(
                NetworkSocketOutcome(
                    purpose = "mesh_poll_approvals",
                    url = "https://192.168.1.42:8443/api/mesh/approvals",
                    resolvedIp = "192.168.1.42",
                    method = "GET",
                    statusCode = 200,
                    txBytes = 420L,
                    rxBytes = 180L,
                    blocked = false,
                    hardLocked = false,
                    estimatedHeaderTxBytes = 120L,
                    measuredBodyTxBytes = 300L,
                    txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY
                )
            )
            val afterSplit = client.privacyLedger()
            assertEquals(420L, afterSplit.lanBytesSent)
            assertEquals(0L, afterSplit.cloudBytesSent)
            assertEquals("estimated_headers_measured_body", afterSplit.txAccountingBasis)
            assertFalse(afterSplit.cloudBytesMeasured)
        }
    }

    @Test
    fun blockedAndZeroByteOutcomesNeverAdvanceTxAccountingBasisToMeasuredOnJvmFallbackTwin() {
        withTemporaryJvmFallbackTwinClient(privacyMode = PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING) { twin ->
            assertTrue("Expected explicitly labeled JvmFallbackTwin instance", twin.isUsingJvmFallbackCore)

            // 1. Pre-connect blocked outcome via AirGapNetworkController -> "unmeasured"
            val net = AirGapNetworkController(initiallyHardLocked = true).also { it.bindCoreBridge(twin) }
            val captured = CopyOnWriteArrayList<NetworkSocketOutcome>()
            net.bindCoreBridge(twin) { captured += it }
            try {
                runBlocking {
                    net.performMeshRequest(
                        url = "https://192.168.1.42:8443/api/mesh/approvals",
                        method = "GET",
                        purpose = "mesh_poll_approvals"
                    )
                }
                fail("Expected HardLockEngaged on hard-locked performMeshRequest")
            } catch (_: design.selfware.substrate.bridge.AirGapNetworkException.HardLockEngaged) {
                // Expected
            }
            assertEquals(1, captured.size)
            assertEquals("unmeasured", captured.single().txAccountingBasis)
            assertEquals(0L, captured.single().txBytes)
            assertEquals(0L, captured.single().rxBytes)
            assertEquals(0L, captured.single().estimatedHeaderTxBytes)
            assertEquals(0L, captured.single().measuredBodyTxBytes)
            assertEquals("unmeasured", twin.privacyLedger().txAccountingBasis)

            // 2. Forged "measured" on blocked or zero-byte outcome without os_socket_measured_zero witness -> stays "unmeasured"
            twin.recordNetworkOutcomeRawJson(
                """{"purpose":"mesh_decide_approval","url":"https://192.168.1.42:8443/api/mesh/approvals/a1/decide","method":"POST","tx_bytes":0,"rx_bytes":0,"estimated_header_tx_bytes":0,"measured_body_tx_bytes":0,"tx_accounting_basis":"measured","blocked":true,"egress_blocked":true,"hard_locked":false}"""
            )
            assertEquals("unmeasured", twin.privacyLedger().txAccountingBasis)
            assertFalse(twin.privacyLedger().cloudBytesMeasured)

            twin.recordNetworkOutcomeRawJson(
                """{"purpose":"mesh_decide_ack_verified","url":"https://192.168.1.42:8443/api/mesh/approvals/a1/decide","method":"POST","tx_bytes":0,"rx_bytes":0,"estimated_header_tx_bytes":0,"measured_body_tx_bytes":0,"tx_accounting_basis":"measured","blocked":false,"egress_blocked":false,"hard_locked":false}"""
            )
            assertEquals("unmeasured", twin.privacyLedger().txAccountingBasis)
            assertFalse(twin.privacyLedger().cloudBytesMeasured)

            // 3. Split-byte outcome advances lanBytesSent and latches "estimated_headers_measured_body"
            twin.recordNetworkOutcome(
                NetworkSocketOutcome(
                    purpose = "mesh_decide_ack_verified",
                    url = "https://192.168.1.42:8443/api/mesh/approvals/a1/decide",
                    resolvedIp = "192.168.1.42",
                    method = "POST",
                    statusCode = 200,
                    txBytes = 512L,
                    rxBytes = 256L,
                    blocked = false,
                    hardLocked = false,
                    estimatedHeaderTxBytes = 128L,
                    measuredBodyTxBytes = 384L,
                    txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY
                )
            )
            assertEquals(512L, twin.privacyLedger().lanBytesSent)
            assertEquals("estimated_headers_measured_body", twin.privacyLedger().txAccountingBasis)
            assertFalse(twin.privacyLedger().cloudBytesMeasured)
        }
    }

    @Test
    fun jvmFallbackTwinRejectedInReleaseBuildPostureAndNoHardcodedDesktopLanIpDefaultMc1Mc5() {
        // MC5 + Round-4 M3 + Wave-27B B8: `enforceJvmFallbackDebugOnlyGuard` MUST NOT expose any
        // caller-settable `isDebugBuild` parameter (takes strictly 2 business parameters: wantsJvmFallback, isNativeLoaded),
        // and `openForHostJniOrJvmTest` / `SelfwareSubstrateClient` MUST NOT expose any `isReleaseBuildOverride` escape hatch!
        val jvmGuardMethods = SelfwareSubstrateClient.Companion::class.java.declaredMethods
            .filter { it.name.startsWith("enforceJvmFallbackDebugOnlyGuard") && !it.isSynthetic && !it.name.contains("\$default") }
        assertTrue("Expected enforceJvmFallbackDebugOnlyGuard on Companion", jvmGuardMethods.isNotEmpty())
        for (m in jvmGuardMethods) {
            assertEquals(
                "Wave-27B B8: enforceJvmFallbackDebugOnlyGuard must take strictly 2 parameters (wantsJvmFallback, isNativeLoaded) with zero caller isDebugBuild override",
                2,
                m.parameterTypes.size
            )
        }
        SelfwareSubstrateClient.enforceJvmFallbackDebugOnlyGuard(
            wantsJvmFallback = false,
            isNativeLoaded = true
        )

        val openMethods = SelfwareSubstrateClient.Companion::class.java.declaredMethods
            .filter { it.name == "openForHostJniOrJvmTest" && !it.isSynthetic && !it.name.contains("\$default") }
        assertTrue("Expected openForHostJniOrJvmTest on Companion", openMethods.isNotEmpty())
        for (m in openMethods) {
            assertEquals(
                "M3: openForHostJniOrJvmTest must take strictly 6 business parameters with zero boolean release override",
                6,
                m.parameterTypes.size
            )
            assertFalse(
                "M3: openForHostJniOrJvmTest must not accept any Boolean override parameter",
                m.parameterTypes.any { it == Boolean::class.javaPrimitiveType || it == Boolean::class.javaObjectType }
            )
        }
        assertFalse(
            "M3: SelfwareSubstrateClient must not retain any isReleaseBuildOverride field",
            SelfwareSubstrateClient::class.java.declaredFields.any { it.name.contains("ReleaseBuildOverride", ignoreCase = true) }
        )

        // MC1: DEFAULT_DESKTOP_PAIRING_TLS_ENDPOINT must NOT exist on DeviceMeshHubClient.Companion,
        // and plain http:// LAN pairing rejection message must direct users to scan the pinned-HTTPS QR (`tls_fp=`).
        val companionFields = DeviceMeshHubClient.Companion::class.java.declaredFields.map { it.name } +
            DeviceMeshHubClient::class.java.declaredFields.map { it.name }
        assertFalse(
            "MC1 prohibits shipping hardcoded DEFAULT_DESKTOP_PAIRING_TLS_ENDPOINT (192.168.1.42)",
            "DEFAULT_DESKTOP_PAIRING_TLS_ENDPOINT" in companionFields
        )
        try {
            DeviceMeshHubClient.validateAndroidPairingEndpointTransportOrThrow("http://192.168.1.50:7777")
            fail("Plain http:// RFC-1918 LAN pairing must fail closed")
        } catch (expected: IllegalStateException) {
            val msg = expected.message.orEmpty()
            assertTrue(msg.contains("tls_fp="))
            assertTrue(msg.contains("http://127.0.0.1"))
            assertFalse("Error message must not suggest hardcoded 192.168.1.42 IP", msg.contains("192.168.1.42"))
        }
    }

    @Test
    fun strongBoxFirstFallbackToHardwareTeeAndSoftwareUntrustedBlockedProvenance() {
        val dummyKp = generateP256KeyPair()

        // 1. StrongBox available -> "strongbox_hardware"
        val strongBoxResult = AndroidHardwareBiometricKeyProvisioner.generateWithStrongBoxFirstAndTeeFallback(
            operationName = "sw_test_strongbox",
            strongBoxSupported = true,
            generateAttempt = { useStrongBox ->
                assertTrue(useStrongBox)
                AndroidHardwareBiometricKeyProvisioner.ProvisionedKeyAttempt(
                    key = dummyKp,
                    securityLevel = KeystoreSecurityLevel.STRONGBOX,
                    insideSecureHardwareFallback = true
                )
            }
        )
        assertFalse(strongBoxResult.fellBackFromStrongBoxToTee)
        assertEquals(HonestKeystoreKeyProvenance.STRONGBOX_HARDWARE, strongBoxResult.honestProvenance)
        assertEquals("strongbox_hardware", strongBoxResult.provenanceWireLabel)

        // 2. StrongBox unavailable -> falls back cleanly to Hardware TEE ("tee_hardware")
        val attempts = mutableListOf<Boolean>()
        var cleanedFailedStrongBox = false
        val teeFallbackResult = AndroidHardwareBiometricKeyProvisioner.generateWithStrongBoxFirstAndTeeFallback(
            operationName = "sw_test_tee_fallback",
            strongBoxSupported = true,
            generateAttempt = { useStrongBox ->
                attempts += useStrongBox
                if (useStrongBox) {
                    throw java.security.ProviderException("StrongBoxUnavailableException: StrongBox KM not present on SoC")
                }
                AndroidHardwareBiometricKeyProvisioner.ProvisionedKeyAttempt(
                    key = dummyKp,
                    securityLevel = KeystoreSecurityLevel.TRUSTED_ENVIRONMENT,
                    insideSecureHardwareFallback = true
                )
            },
            onCleanupFailedStrongBoxAttempt = {
                cleanedFailedStrongBox = true
            }
        )
        assertEquals(listOf(true, false), attempts)
        assertTrue(cleanedFailedStrongBox)
        assertTrue(teeFallbackResult.fellBackFromStrongBoxToTee)
        assertEquals(HonestKeystoreKeyProvenance.TEE_HARDWARE, teeFallbackResult.honestProvenance)
        assertEquals("tee_hardware", teeFallbackResult.provenanceWireLabel)

        // 3. Software-only Keystore key -> classified as "software_untrusted_blocked" and rejected fail-closed!
        assertEquals(
            HonestKeystoreKeyProvenance.SOFTWARE_UNTRUSTED_BLOCKED,
            HonestKeystoreKeyProvenance.fromKeystoreSecurityLevel(
                securityLevel = KeystoreSecurityLevel.SOFTWARE,
                insideSecureHardwareFallback = false
            )
        )
        try {
            AndroidHardwareBiometricKeyProvisioner.generateWithStrongBoxFirstAndTeeFallback(
                operationName = "sw_test_software_reject",
                strongBoxSupported = false,
                generateAttempt = {
                    AndroidHardwareBiometricKeyProvisioner.ProvisionedKeyAttempt(
                        key = dummyKp,
                        securityLevel = KeystoreSecurityLevel.SOFTWARE,
                        insideSecureHardwareFallback = false
                    )
                }
            )
            fail("Software-backed biometric key must be rejected fail-closed for hardware-gated operations")
        } catch (expected: SecurityException) {
            assertTrue(expected.message!!.contains("software_untrusted_blocked"))
        }

        // 4. SECURITY_LEVEL_UNKNOWN_SECURE (SECURE_HARDWARE_UNCLASSIFIED) MUST NOT be labeled TEE_HARDWARE
        //    even when insideSecureHardwareFallback == true, and MUST fail closed for hardware-gated operations!
        val unknownSecureHonest = HonestKeystoreKeyProvenance.fromKeystoreSecurityLevel(
            securityLevel = KeystoreSecurityLevel.SECURE_HARDWARE_UNCLASSIFIED,
            insideSecureHardwareFallback = true
        )
        assertEquals(HonestKeystoreKeyProvenance.UNKNOWN_SECURE_UNVERIFIED, unknownSecureHonest)
        assertFalse(unknownSecureHonest.isTrustedHardware)
        assertEquals(
            HonestKeystoreKeyProvenance.UNKNOWN_SECURE_UNVERIFIED,
            HonestKeystoreKeyProvenance.fromKeyProvenance(StrongBoxKeystoreManager.KeyProvenance.UNKNOWN_SECURE_UNVERIFIED)
        )
        try {
            AndroidHardwareBiometricKeyProvisioner.generateWithStrongBoxFirstAndTeeFallback(
                operationName = "sw_test_unknown_secure_reject",
                strongBoxSupported = false,
                generateAttempt = {
                    AndroidHardwareBiometricKeyProvisioner.ProvisionedKeyAttempt(
                        key = dummyKp,
                        securityLevel = KeystoreSecurityLevel.SECURE_HARDWARE_UNCLASSIFIED,
                        insideSecureHardwareFallback = true
                    )
                }
            )
            fail("SECURITY_LEVEL_UNKNOWN_SECURE biometric key must be rejected fail-closed for hardware-gated operations")
        } catch (expected: SecurityException) {
            assertTrue(expected.message!!.contains("unknown_secure_unverified"))
        }
    }

    @Test
    fun pqExportShamirBackupAndShredRequireValidHardwareP256ProofAndFailClosedOnMissingOrForgedProof() {
        withTemporarySubstrateClient { client, _ ->
            val deviceId = "pixel-9-pro-tee"
            val attestationRootKp = generateP256KeyPair()
            val enrolledBioKp = generateP256KeyPair()
            val rogueBioKp = generateP256KeyPair()
            val enrolledBioPubHex = StrongBoxKeystoreManager.encodeEcPublicKeyUncompressedHex(
                enrolledBioKp.public as ECPublicKey
            )

            // Enroll synthetic test P-256 biometric key: even if caller supplies `STRONGBOX_HARDWARE`,
            // `p256_root_transcript_v1` MUST return `"enrolled_p256_root"` (never `"strongbox"` / `"strongbox_hardware"`, Wave-27B B7/B8)!
            val enrollResp = client.enrollHardwareBiometricIntentKey(
                deviceId = deviceId,
                biometricPubkeyUncompressedHex = enrolledBioPubHex,
                attestationRootKeyPair = attestationRootKp,
                provenance = HonestKeystoreKeyProvenance.STRONGBOX_HARDWARE
            )
            assertTrue(enrollResp.optBoolean("ok", false))
            assertEquals("enrolled_p256_root", enrollResp.optString("key_provenance"))
            assertEquals("enrolled_p256_root", enrollResp.optString("honest_key_provenance"))
            assertFalse(HonestKeystoreKeyProvenance.ENROLLED_P256_ROOT.isTrustedHardware)
            val pqIdentity = client.getOrCreatePqIdentity()
            assertTrue(pqIdentity.optBoolean("ok", false))

            val backupReqJson = """{"scope":"all","destination":"local_vault_exports","include_preferences":true}"""

            // A. Missing BiometricIntentSigner -> ALL hardware-gated PQ & backup operations MUST fail closed!
            client.biometricIntentSigner = null
            assertThrowsSecurityException { client.exportPqRecoveryKey() }
            assertThrowsSecurityException { client.pqSplitShamirJson(thresholdM = 2, totalN = 3) }
            assertThrowsSecurityException { client.confirmExportEncryptedBackupJson(backupReqJson) }
            assertThrowsSecurityException { client.signPqChallenge("unauth-challenge-msg") }
            assertThrowsSecurityException { client.sealPqPortableBackup("{\"vault\":\"snapshot\"}", "plain-aad-label") }
            assertThrowsSecurityException { client.openPqPortableBackup("{\"magic\":\"SWMV\",\"version\":2}") }
            assertThrowsSecurityException { client.shredPqIdentity() }

            // B. Forged P-256 proof signed by rogue key -> MUST fail closed!
            client.biometricIntentSigner = BiometricIntentSigner { challenge ->
                HardwareBiometricIntentProofBuilder.signWithP256PrivateKey(
                    privateKey = rogueBioKp.private,
                    publicKeyUncompressedHex = enrolledBioPubHex,
                    challenge = challenge,
                    provenance = HonestKeystoreKeyProvenance.ENROLLED_P256_ROOT
                )
            }
            assertThrowsSecurityException { client.exportPqRecoveryKey() }
            assertThrowsSecurityException { client.shredPqIdentity() }

            // C. Software key provenance ("software_untrusted_blocked") -> MUST fail closed!
            client.biometricIntentSigner = BiometricIntentSigner { challenge ->
                HardwareBiometricIntentProofBuilder.signWithP256KeyPair(
                    keyPair = enrolledBioKp,
                    challenge = challenge,
                    provenance = HonestKeystoreKeyProvenance.SOFTWARE_UNTRUSTED_BLOCKED
                )
            }
            assertThrowsSecurityException { client.exportPqRecoveryKey() }

            // C2. Posture mismatch against enrolled key ('strongbox' / 'hardware_tee' vs enrolled 'enrolled_p256_root') -> MUST fail closed!
            client.biometricIntentSigner = BiometricIntentSigner { challenge ->
                HardwareBiometricIntentProofBuilder.signWithP256KeyPair(
                    keyPair = enrolledBioKp,
                    challenge = challenge,
                    provenance = HonestKeystoreKeyProvenance.TEE_HARDWARE
                )
            }
            assertThrowsSecurityException { client.exportPqRecoveryKey() }

            // D. Valid enrolled-root P-256 ECDSA proof matching enrolled key & posture -> export, Shamir split, backup seal, and shred SUCCEED!
            val observedIntents = mutableListOf<String>()
            client.biometricIntentSigner = BiometricIntentSigner { challenge ->
                observedIntents += challenge.intentKind
                HardwareBiometricIntentProofBuilder.signWithP256KeyPair(
                    keyPair = enrolledBioKp,
                    challenge = challenge,
                    provenance = HonestKeystoreKeyProvenance.ENROLLED_P256_ROOT
                )
            }

            val exported = client.exportPqRecoveryKey()
            assertTrue(exported.getBoolean("ok"))
            assertTrue(exported.getString("recovery_key_swpq1").startsWith("swpq1"))

            val shamirJson = client.pqSplitShamirJson(thresholdM = 2, totalN = 3)
            assertTrue(shamirJson.getBoolean("ok"))
            val kitObj = shamirJson.getJSONObject("kit")
            val sharesArr = kitObj.optJSONArray("shares") ?: kitObj.getJSONArray("shares_bech32m")
            assertEquals(3, sharesArr.length())

            val encryptedBackupJson = client.confirmExportEncryptedBackupJson(backupReqJson)
            assertTrue(encryptedBackupJson.optBoolean("ok", true))

            val pqSignedChallenge = client.signPqChallenge("challenge-for-biometric-gate-audit")
            assertTrue(pqSignedChallenge.getBoolean("ok"))
            assertNotNull("signPqChallenge must return verified biometric_receipt", pqSignedChallenge.optJSONObject("biometric_receipt"))

            val pqBackup = client.sealPqPortableBackup("{\"vault\":\"snapshot\"}", "plain-aad-label")
            assertTrue(pqBackup.getBoolean("ok"))
            val sealedEnvObj = pqBackup.optJSONObject("envelope")
            assertNotNull(sealedEnvObj)
            assertNotNull("sealPqPortableBackup must return verified biometric_receipt", pqBackup.optJSONObject("biometric_receipt"))

            val pqOpened = client.openPqPortableBackup(sealedEnvObj!!.toString())
            assertTrue(pqOpened.getBoolean("ok"))
            assertEquals("{\"vault\":\"snapshot\"}", pqOpened.optString("plaintext_utf8"))
            assertNotNull("openPqPortableBackup must return verified biometric_receipt", pqOpened.optJSONObject("biometric_receipt"))

            val shredded = client.shredPqIdentity()
            assertTrue(shredded.getBoolean("ok"))
            assertTrue(shredded.getJSONObject("receipt").optBoolean("ram_zeroized", true))

            assertTrue(observedIntents.any { it.contains("export") })
            assertTrue(observedIntents.any { it.contains("shamir") })
            assertTrue(observedIntents.any { it.contains("sign") })
            assertTrue(observedIntents.any { it.contains("seal") || it.contains("backup") })
            assertTrue(observedIntents.any { it.contains("open") })
            assertTrue(observedIntents.any { it.contains("shred") })
        }
    }

    @Test
    fun wipeAllHealthRecordsDefaultsToFailClosedBiometricRequirementM8() {
        withTemporarySubstrateClient { client, vaultDir ->
            File(vaultDir, "health_records_test.enc").writeText("encrypted_blob", StandardCharsets.UTF_8)

            // M8: Calling wipeAllHealthRecords() with DEFAULT parameters MUST fail closed with SecurityException!
            assertThrowsSecurityException {
                client.wipeAllHealthRecords()
            }
            assertTrue(
                "Vault artifact must survive rejected unauthenticated default wipeAllHealthRecords() call",
                File(vaultDir, "health_records_test.enc").exists()
            )

            // M8: reconcileWholeVaultCryptographicWipe default arguments MUST also fail closed!
            val defaultReconciled = reconcileWholeVaultCryptographicWipe(
                nativeResult = HealthWipeResult(
                    ok = true,
                    filesWiped = 1,
                    keyZeroized = true,
                    kvZeroized = true,
                    requiresPlatformKeyDelete = true,
                    offlinePqKeyNotice = "none",
                    egressCloudBytes = 0L
                ),
                keystoreReport = StrongBoxKeystoreManager.KeystoreWipeVerificationReport(
                    ok = true,
                    keystoreVerifiedEmpty = true,
                    remainingAliases = emptyList(),
                    remainingWrappedFiles = emptyList(),
                    failureReason = null
                ),
                residualVaultOrCacheArtifacts = 0
            )
            assertFalse("reconcileWholeVaultCryptographicWipe default args must fail closed", defaultReconciled.ok)
            assertTrue(defaultReconciled.failedSubsystems.any { it.contains("Biometric", ignoreCase = true) })

            // Explicit biometricVerified = true succeeds cleanly
            val verifiedWipe = client.wipeAllHealthRecords(biometricVerified = true)
            assertTrue(verifiedWipe.ok)
            assertTrue(verifiedWipe.keyZeroized)
            assertTrue(verifiedWipe.biometricVerified)
            assertEquals(0, verifiedWipe.residualArtifacts)
        }
    }

    // ========================================================================
    // 4. P1 #4 & M3 — Desktop Golden Vectors, 6-Boolean TOCTOU & Live `/decide` Ledger Routing
    // ========================================================================

    @Test
    fun desktopGoldenVectorsV0923VerifyCardPollOnceWorkspaceOnceClosureDenyAndRejectAllNegativeCases() {
        val deterministicVectors = buildDeterministicDesktopConformanceVectorsV0923()
        val diskFixture = locateRepoRootFile("tests/fixtures/desktop_mesh_conformance_vectors_v0923.json")
        assertNotNull(
            "Required golden fixture tests/fixtures/desktop_mesh_conformance_vectors_v0923.json must exist on disk",
            diskFixture
        )
        assertTrue(
            "Required golden fixture must be a regular file: ${diskFixture!!.absolutePath}",
            diskFixture.isFile
        )
        val vectors = JSONObject(diskFixture.readText(StandardCharsets.UTF_8))

        assertEquals("0.9.23", vectors.getString("version"))
        val desktopPkHex = vectors.getString("desktop_public_key_hex")
        val desktopPkBytes = MeshWireValidator.decodeHexOrNull(desktopPkHex, 32)!!
        val desktopFpHex = vectors.getString("desktop_fingerprint_hex")
        val hubId = vectors.getString("hub_id")
        val deviceId = vectors.getString("device_id")
        val refNowMs = vectors.getLong("reference_now_ms")

        assertEquals(deterministicVectors.getString("desktop_public_key_hex"), desktopPkHex)
        assertEquals(MeshWireValidator.sha256Hex(desktopPkBytes), desktopFpHex)
        assertEquals("hub_${desktopFpHex.take(32)}", hubId)

        // 1. Standalone `approval_card_v1` bit-for-bit v2 transcript, SHA-256, and Ed25519 signature check
        val cardV1 = vectors.getJSONObject("approval_card_v1")
        assertTrue(
            "approval_card_v1 must carry explicit boolean preview_sandbox",
            cardV1.opt("preview_sandbox") is Boolean
        )
        assertFalse(cardV1.getBoolean("preview_sandbox"))
        val recomputedCardTx = MeshWireValidator.buildApprovalCardTranscriptV2(
            hubId = cardV1.getString("hub_id"),
            approvalId = cardV1.getString("approval_id"),
            toolName = cardV1.getString("tool_name"),
            riskLabel = cardV1.getString("risk_label"),
            summary = cardV1.getString("summary"),
            diffOrPreview = cardV1.getString("diff_or_preview"),
            payloadSha256 = cardV1.getString("payload_sha256"),
            biometricChallengeNonce = cardV1.getString("biometric_challenge_nonce"),
            toctouMode = cardV1.getString("toctou_mode"),
            createdAtMs = cardV1.getLong("created_at_ms"),
            expiresAtMs = cardV1.getLong("expires_at_ms"),
            previewSandbox = cardV1.getBoolean("preview_sandbox")
        )
        assertEquals(cardV1.getString("canonical_transcript"), recomputedCardTx)
        assertEquals(
            cardV1.getString("card_transcript_sha256"),
            MeshWireValidator.sha256Hex(recomputedCardTx.toByteArray(StandardCharsets.UTF_8))
        )
        assertTrue(
            "approval_card_v1 desktop_signature_hex must verify against desktop_public_key_hex",
            MeshWireValidator.verifyEd25519Signature(
                publicKey32 = desktopPkBytes,
                messageUtf8 = recomputedCardTx.toByteArray(StandardCharsets.UTF_8),
                signature64 = MeshWireValidator.decodeHexOrNull(cardV1.getString("desktop_signature_hex"), 64)!!
            )
        )

        // 2. Poll envelope (`approvals_list_v1`) + embedded `approval_card_v1` bit-for-bit check
        val listJson = vectors.getJSONObject("approvals_list_v1")
        val reqTsMs = listJson.getLong("request_timestamp_ms")
        val recomputedCardsDigest = MeshWireValidator.computeApprovalCardsDigestSha256(
            listOf(cardV1.getString("card_transcript_sha256"))
        )
        assertEquals(listJson.getString("cards_digest_sha256"), recomputedCardsDigest)
        val recomputedListTx = MeshWireValidator.buildPollApprovalsListTranscriptV1(
            hubId = listJson.getString("hub_id"),
            deviceId = listJson.getString("device_id"),
            requestTimestampMs = reqTsMs,
            cardsDigestSha256 = recomputedCardsDigest
        )
        assertEquals(listJson.getString("canonical_transcript"), recomputedListTx)
        assertEquals(
            listJson.getString("approvals_transcript_sha256"),
            MeshWireValidator.sha256Hex(recomputedListTx.toByteArray(StandardCharsets.UTF_8))
        )
        assertTrue(
            "approvals_list_v1 desktop_signature_hex must verify against desktop_public_key_hex",
            MeshWireValidator.verifyEd25519Signature(
                publicKey32 = desktopPkBytes,
                messageUtf8 = recomputedListTx.toByteArray(StandardCharsets.UTF_8),
                signature64 = MeshWireValidator.decodeHexOrNull(listJson.getString("desktop_signature_hex"), 64)!!
            )
        )

        val parsedPoll = SelfwareJsonParser.parseMeshPollApprovalsEnvelope(
            json = listJson.toString(),
            expectedDesktopPubkeyHex = desktopPkHex,
            expectedDeviceId = deviceId,
            expectedRequestTimestampMs = reqTsMs,
            requireDesktopSignatures = true
        )
        assertEquals(1, parsedPoll.count)
        assertEquals(1, parsedPoll.approvals.size)
        val verifiedCard = parsedPoll.approvals.single()
        assertEquals("appr_golden_ws_01", verifiedCard.approvalId)
        assertEquals("workspace_files", verifiedCard.toctouMode)
        assertEquals(hubId, parsedPoll.hubId)

        fun assertAckVectorBitForBit(vecKey: String, ackObj: JSONObject) {
            assertTrue(
                "$vecKey must carry explicit boolean preview_sandbox",
                ackObj.opt("preview_sandbox") is Boolean
            )
            val previewSandbox = ackObj.getBoolean("preview_sandbox")
            val expectedAckTx = MeshWireValidator.buildApprovalDecideAckTranscriptV2(
                hubId = ackObj.getString("hub_id"),
                approvalId = ackObj.getString("approval_id"),
                deviceId = ackObj.getString("decided_by_device_id"),
                decision = ackObj.getString("decision"),
                payloadSha256 = ackObj.getString("payload_sha256"),
                biometricChallengeNonce = ackObj.getString("biometric_challenge_nonce"),
                serverCommitTimestampMs = ackObj.getLong("server_commit_timestamp_ms"),
                previewSandbox = previewSandbox
            )
            assertEquals("$vecKey canonical_ack_transcript mismatch", ackObj.getString("canonical_ack_transcript"), expectedAckTx)
            assertEquals(
                "$vecKey ack_transcript_sha256 mismatch",
                ackObj.getString("ack_transcript_sha256"),
                MeshWireValidator.sha256Hex(expectedAckTx.toByteArray(StandardCharsets.UTF_8))
            )
            assertTrue(
                "$vecKey desktop_signature_hex failed Ed25519 verification",
                MeshWireValidator.verifyEd25519Signature(
                    publicKey32 = desktopPkBytes,
                    messageUtf8 = expectedAckTx.toByteArray(StandardCharsets.UTF_8),
                    signature64 = MeshWireValidator.decodeHexOrNull(ackObj.getString("desktop_signature_hex"), 64)!!
                )
            )

            val expectedToctouTx = MeshWireValidator.buildApprovalDecideAckToctouTranscriptV2(
                hubId = ackObj.getString("hub_id"),
                approvalId = ackObj.getString("approval_id"),
                deviceId = ackObj.getString("decided_by_device_id"),
                decision = ackObj.getString("decision"),
                payloadSha256 = ackObj.getString("payload_sha256"),
                biometricChallengeNonce = ackObj.getString("biometric_challenge_nonce"),
                toctouMode = ackObj.getString("toctou_mode"),
                toctouVerified = ackObj.getBoolean("toctou_verified"),
                workspaceToctouVerified = ackObj.getBoolean("workspace_toctou_verified"),
                closureToctouVerified = ackObj.getBoolean("closure_toctou_verified"),
                biometricVerified = ackObj.getBoolean("biometric_verified"),
                hardwareAttestationVerified = ackObj.getBoolean("hardware_attestation_verified"),
                serverCommitTimestampMs = ackObj.getLong("server_commit_timestamp_ms"),
                previewSandbox = previewSandbox
            )
            assertEquals("$vecKey canonical_toctou_transcript mismatch", ackObj.getString("canonical_toctou_transcript"), expectedToctouTx)
            assertTrue(
                "$vecKey desktop_toctou_signature_hex failed Ed25519 verification",
                MeshWireValidator.verifyEd25519Signature(
                    publicKey32 = desktopPkBytes,
                    messageUtf8 = expectedToctouTx.toByteArray(StandardCharsets.UTF_8),
                    signature64 = MeshWireValidator.decodeHexOrNull(ackObj.getString("desktop_toctou_signature_hex"), 64)!!
                )
            )
        }

        // 3. `decide_ack_once_workspace` — locked 6-boolean M3 TOCTOU transcript + dual Ed25519 signatures
        val ackWs = vectors.getJSONObject("decide_ack_once_workspace")
        assertAckVectorBitForBit("decide_ack_once_workspace", ackWs)

        val verifiedWs = SelfwareJsonParser.parseAndVerifyMeshDecideAckEnvelope(
            json = ackWs.toString(),
            expectedApprovalId = ackWs.getString("approval_id"),
            expectedPayloadSha256 = ackWs.getString("payload_sha256"),
            requestedDecision = "once",
            nowUnixMs = refNowMs,
            expectedDesktopPubkeyHex = desktopPkHex,
            expectedDeviceId = deviceId,
            expectedChallengeNonce = ackWs.getString("biometric_challenge_nonce"),
            requireDesktopSignature = true,
            expectedToctouMode = "workspace_files"
        )
        assertTrue(verifiedWs.toctouVerified)
        assertTrue(verifiedWs.workspaceToctouVerified)
        assertFalse(verifiedWs.closureToctouVerified)
        assertTrue(verifiedWs.biometricVerified)
        assertTrue(verifiedWs.hardwareAttestationVerified)
        assertEquals("workspace_files", verifiedWs.toctouMode)

        // 4. `decide_ack_once_closure`
        val ackClosure = vectors.getJSONObject("decide_ack_once_closure")
        assertAckVectorBitForBit("decide_ack_once_closure", ackClosure)
        val verifiedClosure = SelfwareJsonParser.parseAndVerifyMeshDecideAckEnvelope(
            json = ackClosure.toString(),
            expectedApprovalId = ackClosure.getString("approval_id"),
            expectedPayloadSha256 = ackClosure.getString("payload_sha256"),
            requestedDecision = "once",
            nowUnixMs = refNowMs,
            expectedDesktopPubkeyHex = desktopPkHex,
            expectedDeviceId = deviceId,
            expectedChallengeNonce = ackClosure.getString("biometric_challenge_nonce"),
            requireDesktopSignature = true,
            expectedToctouMode = "closure"
        )
        assertTrue(verifiedClosure.toctouVerified)
        assertFalse(verifiedClosure.workspaceToctouVerified)
        assertTrue(verifiedClosure.closureToctouVerified)
        assertEquals("closure", verifiedClosure.toctouMode)

        // 5. `decide_ack_deny` (requires biometric_verified == true && hardware_attestation_verified == true!)
        val ackDeny = vectors.getJSONObject("decide_ack_deny")
        assertAckVectorBitForBit("decide_ack_deny", ackDeny)
        val verifiedDeny = SelfwareJsonParser.parseAndVerifyMeshDecideAckEnvelope(
            json = ackDeny.toString(),
            expectedApprovalId = ackDeny.getString("approval_id"),
            expectedPayloadSha256 = ackDeny.getString("payload_sha256"),
            requestedDecision = "deny",
            nowUnixMs = refNowMs,
            expectedDesktopPubkeyHex = desktopPkHex,
            expectedDeviceId = deviceId,
            expectedChallengeNonce = ackDeny.getString("biometric_challenge_nonce"),
            requireDesktopSignature = true,
            expectedToctouMode = "workspace_files"
        )
        assertEquals("deny", verifiedDeny.decision)
        assertTrue(verifiedDeny.biometricVerified)
        assertTrue(verifiedDeny.hardwareAttestationVerified)

        // Signed "deny" with hardware_attestation_verified=false MUST be rejected fail-closed!
        val desktopKeyPair = ed25519KeyPairFromSeed(ByteArray(32) { 0x31 })
        val unattestedDeny = JSONObject(ackDeny.toString()).apply {
            put("hardware_attestation_verified", false)
            val tx = MeshWireValidator.buildApprovalDecideAckToctouTranscriptV2(
                hubId = hubId,
                approvalId = getString("approval_id"),
                deviceId = deviceId,
                decision = "deny",
                payloadSha256 = getString("payload_sha256"),
                biometricChallengeNonce = getString("biometric_challenge_nonce"),
                toctouMode = "workspace_files",
                toctouVerified = true,
                workspaceToctouVerified = true,
                closureToctouVerified = false,
                biometricVerified = true,
                hardwareAttestationVerified = false,
                serverCommitTimestampMs = getLong("server_commit_timestamp_ms"),
                previewSandbox = getBoolean("preview_sandbox")
            )
            put("desktop_toctou_signature_hex", signEd25519Hex(desktopKeyPair.private, tx))
        }
        assertThrowsSecurityException {
            SelfwareJsonParser.parseAndVerifyMeshDecideAckEnvelope(
                json = unattestedDeny.toString(),
                expectedApprovalId = ackDeny.getString("approval_id"),
                expectedPayloadSha256 = ackDeny.getString("payload_sha256"),
                requestedDecision = "deny",
                nowUnixMs = refNowMs,
                expectedDesktopPubkeyHex = desktopPkHex,
                expectedDeviceId = deviceId,
                expectedChallengeNonce = ackDeny.getString("biometric_challenge_nonce"),
                requireDesktopSignature = true,
                expectedToctouMode = "workspace_files"
            )
        }

        // 6. All negative golden vectors MUST fail closed!
        val neg = vectors.getJSONObject("negative_cases")
        for (negKey in listOf(
            "tampered_hardware_attestation_verified",
            "stripped_toctou_signature",
            "invalid_toctou_mode_git_tree_sha256",
            "stripped_preview_sandbox_decide_ack",
            "flipped_preview_sandbox_decide_ack",
            "legacy_v1_decide_ack_rejected"
        )) {
            val badAck = neg.getJSONObject(negKey)
            assertThrowsSecurityException("Negative vector '$negKey' must fail closed") {
                SelfwareJsonParser.parseAndVerifyMeshDecideAckEnvelope(
                    json = badAck.toString(),
                    expectedApprovalId = ackWs.getString("approval_id"),
                    expectedPayloadSha256 = ackWs.getString("payload_sha256"),
                    requestedDecision = "once",
                    nowUnixMs = refNowMs,
                    expectedDesktopPubkeyHex = desktopPkHex,
                    expectedDeviceId = deviceId,
                    expectedChallengeNonce = ackWs.getString("biometric_challenge_nonce"),
                    requireDesktopSignature = true,
                    expectedToctouMode = "workspace_files"
                )
            }
        }

        for (negCardKey in listOf(
            "stripped_preview_sandbox_card",
            "flipped_preview_sandbox_card",
            "legacy_v1_card_rejected"
        )) {
            val badCard = neg.getJSONObject(negCardKey)
            val badCardDigest = MeshWireValidator.computeApprovalCardsDigestSha256(
                listOf(badCard.getString("card_transcript_sha256"))
            )
            val badCardListTx = MeshWireValidator.buildPollApprovalsListTranscriptV1(
                hubId = hubId,
                deviceId = deviceId,
                requestTimestampMs = reqTsMs,
                cardsDigestSha256 = badCardDigest
            )
            val badCardPollEnv = JSONObject(listJson.toString()).apply {
                put("approvals", JSONArray().put(badCard))
                put("cards_digest_sha256", badCardDigest)
                put("approvals_transcript_sha256", MeshWireValidator.sha256Hex(badCardListTx.toByteArray(StandardCharsets.UTF_8)))
                put("desktop_signature_hex", signEd25519Hex(desktopKeyPair.private, badCardListTx))
            }
            assertThrowsSecurityException("Negative card vector '$negCardKey' must fail closed in parseMeshPollApprovalsEnvelope") {
                SelfwareJsonParser.parseMeshPollApprovalsEnvelope(
                    json = badCardPollEnv.toString(),
                    expectedDesktopPubkeyHex = desktopPkHex,
                    expectedDeviceId = deviceId,
                    expectedRequestTimestampMs = reqTsMs,
                    requireDesktopSignatures = true
                )
            }
            assertThrowsSecurityException("Negative card vector '$negCardKey' must fail closed in SovereignLanControlClient") {
                design.selfware.substrate.ui.SovereignLanControlClient.parseAndVerifyRemoteApprovalsJson(
                    rawJson = JSONObject().put("approvals", JSONArray().put(badCard)).toString(),
                    expectedDesktopPubkeyHex = desktopPkHex
                )
            }
        }

        val strippedPoll = neg.getJSONObject("stripped_poll_envelope_signature")
        assertThrowsSecurityException("stripped_poll_envelope_signature must fail closed") {
            SelfwareJsonParser.parseMeshPollApprovalsEnvelope(
                json = strippedPoll.toString(),
                expectedDesktopPubkeyHex = desktopPkHex,
                expectedDeviceId = deviceId,
                expectedRequestTimestampMs = reqTsMs,
                requireDesktopSignatures = true
            )
        }
    }

    @Test
    fun deviceMeshHubClientRoutesLiveDecideResponseThroughRecordNetworkOutcomeBeforeCommit() = runBlocking {
        val vectors = buildDeterministicDesktopConformanceVectorsV0923()
        val desktopSeed = ByteArray(32) { 0x31 }
        val desktopEdKp = ed25519KeyPairFromSeed(desktopSeed)
        val desktopPkHex = vectors.getString("desktop_public_key_hex")
        val desktopFpHex = vectors.getString("desktop_fingerprint_hex")
        val hubId = vectors.getString("hub_id")
        val deviceId = vectors.getString("device_id")
        val refNowMs = vectors.getLong("reference_now_ms")
        val devicePkHex = "22".repeat(32)

        val bioEcKp = TestAndroidKeyAttestationChainBuilder.newP256KeyPair()
        val bioEcPub = bioEcKp.public as ECPublicKey
        val bioUncompressedHex = StrongBoxKeystoreManager.encodeEcPublicKeyUncompressedHex(bioEcPub)
        val bioSpkiHex = MeshWireValidator.encodeHex(bioEcPub.encoded)

        val ackWs = vectors.getJSONObject("decide_ack_once_workspace")
        val listJson = vectors.getJSONObject("approvals_list_v1")

        val serverDecideBodyRef = AtomicReference(ackWs.toString())
        val server = LoopbackPlainHttpServer { req ->
            when {
                req.path == "/api/mesh/pair" && req.method == "POST" -> {
                    val reqObj = JSONObject(req.bodyUtf8)
                    val pairTx = MeshWireValidator.buildPairedAckTranscript(
                        deviceId = reqObj.getString("device_id"),
                        devicePublicKeyHex = reqObj.getString("public_key_hex"),
                        timestampMs = reqObj.getLong("timestamp_ms")
                    )
                    val sigHex = signEd25519Hex(desktopEdKp.private, pairTx)
                    val ack = JSONObject().apply {
                        put("status", "paired")
                        put("hub_id", hubId)
                        put("device_id", reqObj.getString("device_id"))
                        put("desktop_public_key_hex", desktopPkHex)
                        put("desktop_fingerprint_hex", desktopFpHex)
                        put("desktop_signature_hex", sigHex)
                        put("biometric_hardware_attested", true)
                        put("cloud_bytes_sent", 0)
                    }
                    200 to ack.toString()
                }
                req.path == "/api/mesh/approvals" && req.method == "GET" -> {
                    val reqTs = req.headers[MeshSignedPollHeaders.HEADER_TIMESTAMP]?.toLongOrNull() ?: refNowMs
                    val cardsDigest = listJson.getString("cards_digest_sha256")
                    val listTx = MeshWireValidator.buildPollApprovalsListTranscriptV1(
                        hubId = hubId,
                        deviceId = deviceId,
                        requestTimestampMs = reqTs,
                        cardsDigestSha256 = cardsDigest
                    )
                    val dynamicList = JSONObject(listJson.toString()).apply {
                        put("request_timestamp_ms", reqTs)
                        put("approvals_transcript_sha256", MeshWireValidator.sha256Hex(listTx.toByteArray(StandardCharsets.UTF_8)))
                        put("desktop_signature_hex", signEd25519Hex(desktopEdKp.private, listTx))
                    }
                    200 to dynamicList.toString()
                }
                req.path.endsWith("/decide") && req.method == "POST" -> {
                    200 to serverDecideBodyRef.get()
                }
                else -> 404 to "{}"
            }
        }

        try {
            val baseEndpoint = "http://127.0.0.1:${server.port}"
            val recordedOutcomes = CopyOnWriteArrayList<NetworkSocketOutcome>()
            val rejectDecideInBridge = AtomicBoolean(false)

            val bridge = object : MeshCoreBridge {
                override fun cancelOperation(operationId: Long): Int = 1

                override fun pairLanNode(
                    pairingUri: String,
                    deviceId: String,
                    deviceName: String,
                    platform: String,
                    timestampMs: Long,
                    biometricKeyMaterial: StrongBoxKeystoreManager.MeshBiometricKeyMaterial?
                ): MeshPairHandshakeBundle {
                    val body = JSONObject().apply {
                        put("device_id", deviceId)
                        put("device_name", deviceName)
                        put("platform", platform)
                        put("public_key_hex", devicePkHex)
                        put("timestamp_ms", timestampMs)
                    }.toString()
                    return MeshPairHandshakeBundle(
                        endpoint = baseEndpoint,
                        pairUrl = "$baseEndpoint/api/mesh/pair",
                        desktopPublicKeyHex = desktopPkHex,
                        desktopFingerprintHex = desktopFpHex,
                        deviceId = deviceId,
                        devicePublicKeyHex = devicePkHex,
                        deviceFingerprintHex = MeshWireValidator.sha256Hex(MeshWireValidator.decodeHexOrNull(devicePkHex, 32)!!),
                        totpCode = "123456",
                        timestampMs = timestampMs,
                        requestBodyJson = body,
                        cloudBytesSent = 0L
                    )
                }

                override fun signMeshPollHeaders(
                    endpoint: String,
                    deviceId: String,
                    timestampMs: Long
                ): MeshSignedPollHeaders = MeshSignedPollHeaders(
                    deviceId = deviceId,
                    timestampMs = timestampMs,
                    signatureHex = "33".repeat(64)
                )

                override fun decideRemoteApproval(
                    approvalId: String,
                    payloadSha256: String,
                    decision: String,
                    biometricModality: String,
                    deviceId: String,
                    endpoint: String?,
                    timestampMs: Long,
                    biometricChallengeNonce: String?,
                    keyProvenance: StrongBoxKeystoreManager.KeyProvenance?,
                    p256PublicKeyX963Hex: String?,
                    p256PublicKeyDerHex: String?,
                    p256SignatureDerHex: String?,
                    attestationChainDerBase64: List<String>,
                    ed25519BiometricPubkeyHex: String?,
                    ed25519AssertionSigHex: String?
                ): MeshApprovalDecisionBundle {
                    val body = JSONObject().apply {
                        put("approval_id", approvalId)
                        put("payload_sha256", payloadSha256)
                        put("decision", decision)
                        put("device_id", deviceId)
                        put("timestamp_ms", timestampMs)
                        put("biometric_modality", biometricModality)
                        put("biometric_challenge_nonce", biometricChallengeNonce)
                        put("biometric_p256_sig_der_hex", p256SignatureDerHex)
                    }.toString()
                    return MeshApprovalDecisionBundle(
                        approvalId = approvalId,
                        decision = decision,
                        biometricModality = biometricModality,
                        deviceId = deviceId,
                        devicePublicKeyHex = devicePkHex,
                        timestampMs = timestampMs,
                        requestBodyJson = body,
                        cloudBytesSent = 0L
                    )
                }

                override fun recordNetworkOutcome(outcome: NetworkSocketOutcome): PrivacyLedger? {
                    recordedOutcomes += outcome
                    if (!outcome.decideResponseJson.isNullOrBlank() && rejectDecideInBridge.get()) {
                        throw PrivacyLedgerOutcomeException(
                            errorCode = "approval_decide_response_unverified",
                            message = "Bridge rejected decide_response_json"
                        )
                    }
                    return null
                }
            }

            val net = AirGapNetworkController(
                initiallyHardLocked = false,
                dnsResolver = { host -> arrayOf(InetAddress.getByName(host)) }
            ).also { it.bindCoreBridge(bridge) }

            var enrolledChain: List<String> = emptyList()
            val bioProvider = object : MeshBiometricHardwareProvider {
                override suspend fun enrollOrLoadHardwareBiometricKey(
                    deviceId: String,
                    attestationChallenge: ByteArray
                ): StrongBoxKeystoreManager.MeshBiometricKeyMaterial =
                    enrollOrLoadHardwareBiometricKeyForChallengeNonce(deviceId, "aa".repeat(32))

                override suspend fun enrollOrLoadHardwareBiometricKeyForChallengeNonce(
                    deviceId: String,
                    challengeNonceHex: String
                ): StrongBoxKeystoreManager.MeshBiometricKeyMaterial {
                    val mat = TestAndroidKeyAttestationChainBuilder.buildEnrolledKeyMaterial(
                        leafKeyPair = bioEcKp,
                        deviceId = deviceId,
                        challengeNonceHex = challengeNonceHex
                    )
                    enrolledChain = mat.attestationChainDerBase64
                    return mat
                }

                override suspend fun signApprovalAssertion(
                    transcriptUtf8: String,
                    approvalId: String,
                    toolName: String,
                    decision: String
                ): HardwareBiometricSignedAssertion = HardwareBiometricSignedAssertion(
                    provenance = StrongBoxKeystoreManager.KeyProvenance.HARDWARE_STRONGBOX,
                    biometricModality = "fingerprint_strongbox",
                    p256PublicKeyX963Hex = bioUncompressedHex,
                    p256PublicKeyDerHex = bioSpkiHex,
                    signatureDerHex = TestAndroidKeyAttestationChainBuilder.signTranscriptHex(bioEcKp.private, transcriptUtf8),
                    attestationChainDerBase64 = enrolledChain
                )
            }

            val encodedEp = java.net.URLEncoder.encode(baseEndpoint, "UTF-8")
            val pairingUri = "selfware://mesh/pair?v=1&ep=$encodedEp&pk=$desktopPkHex&sec=${"11".repeat(32)}&fp=${desktopFpHex.take(32)}"

            // Default Google-pinned DeviceMeshHubClient MUST reject synthetic non-Google test root fail-closed (`P1 #11`)
            val googlePinnedClient = DeviceMeshHubClient(
                coreBridge = bridge,
                networkController = net,
                biometricProvider = bioProvider,
                clockMs = { refNowMs }
            )
            val untrustedErr = runCatching {
                googlePinnedClient.pairWithDesktop(pairingUri = pairingUri, deviceId = deviceId)
            }.exceptionOrNull()
            assertTrue(
                "Default Google-pinned DeviceMeshHubClient must reject non-Google test root CA",
                untrustedErr is SecurityException &&
                    untrustedErr.message.orEmpty().contains("Untrusted Android Key Attestation root CA")
            )

            val client = DeviceMeshHubClient(
                coreBridge = bridge,
                networkController = net,
                biometricProvider = bioProvider,
                clockMs = { refNowMs },
                challengeNonceGenerator = { "aa".repeat(32) },
                trustedAttestationRootSpkiSha256Hex = setOf(TestAndroidKeyAttestationChainBuilder.defaultTestRootSpkiSha256Hex)
            )
            client.pairWithDesktop(pairingUri = pairingUri, deviceId = deviceId)

            val cards: List<MeshRemoteApprovalCard> = client.pollPendingApprovals()
            assertEquals(1, cards.size)
            val card = cards.single()

            // Case 1: Bridge accepts decide_response_json -> committed == true, split-byte accounting recorded, NEVER "measured" with 0 B!
            val okOutcome = client.submitTransactionalDecision(card, "once")
            assertTrue("Expected committed decision outcome: ${okOutcome.errorMessage}", okOutcome.committed)
            val decideRecorded = recordedOutcomes.lastOrNull { it.purpose == "mesh_decide_ack_verified" }
            assertNotNull("DeviceMeshHubClient must record mesh_decide_ack_verified via recordNetworkOutcome", decideRecorded)
            assertEquals(ackWs.toString(), decideRecorded!!.decideResponseJson)
            assertEquals(card.approvalId, decideRecorded.expectedApprovalId)
            assertEquals("once", decideRecorded.expectedDecision)
            assertEquals(card.payloadSha256, decideRecorded.expectedPayloadSha256)
            assertEquals(
                "Live /decide HTTP POST must emit split estimated_headers_measured_body basis (never zero-byte measured)",
                NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY,
                decideRecorded.txAccountingBasis
            )
            assertTrue(decideRecorded.estimatedHeaderTxBytes > 0L)
            assertTrue(decideRecorded.measuredBodyTxBytes > 0L)
            assertEquals(
                decideRecorded.estimatedHeaderTxBytes + decideRecorded.measuredBodyTxBytes,
                decideRecorded.txBytes
            )
            assertEquals(ackWs.toString().toByteArray(StandardCharsets.UTF_8).size.toLong(), decideRecorded.rxBytes)

            val pairRecorded = recordedOutcomes.lastOrNull { it.purpose == "mesh_pair_ack_verified" }
            assertNotNull(pairRecorded)
            assertEquals(
                NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY,
                pairRecorded!!.txAccountingBasis
            )
            assertTrue(pairRecorded.txBytes > 0L)
            assertTrue(pairRecorded.rxBytes > 0L)

            // Case 2: Bridge rejects decide_response_json -> MUST NOT commit (keepPending == true)!
            rejectDecideInBridge.set(true)
            val blockedOutcome = client.submitTransactionalDecision(card, "once")
            assertFalse(blockedOutcome.committed)
            assertTrue(blockedOutcome.keepPending)
            assertEquals("approval_decide_response_unverified", blockedOutcome.errorCode)

            // Case 3: Hard-locked /decide pre-connect block emits txAccountingBasis = "unmeasured" with 0 B
            rejectDecideInBridge.set(false)
            net.setHardLocked(true)
            val hardLockedDecide = client.submitTransactionalDecision(card, "once")
            assertFalse(hardLockedDecide.committed)
            assertTrue(hardLockedDecide.keepPending)
            assertEquals("air_gap_hard_locked", hardLockedDecide.errorCode)
            val hardLockedOutcome = recordedOutcomes.last { it.purpose == "mesh_decide_approval" && it.blocked }
            assertEquals("unmeasured", hardLockedOutcome.txAccountingBasis)
            assertEquals(0L, hardLockedOutcome.txBytes)
            assertEquals(0L, hardLockedOutcome.rxBytes)
            assertEquals(0L, hardLockedOutcome.estimatedHeaderTxBytes)
            assertEquals(0L, hardLockedOutcome.measuredBodyTxBytes)
        } finally {
            server.close()
        }
    }

    // ========================================================================
    // 5. M4 & M6 — PinnedTlsSocketFactory Over Real SSLServerSocket & Panic Split
    // ========================================================================

    @Test
    fun pinnedTlsSocketFactoryAcceptsMatchingCertAndSpkiPinsAndRejectsWrongOrUnpinnedSelfSignedCert() = runBlocking {
        val serverIdentity = generateSelfSignedTlsServerIdentity(cn = "selfware-desktop-lan")
        val rogueIdentity = generateSelfSignedTlsServerIdentity(cn = "rogue-lan-mitm")

        val certPinHex = PinnedTlsSocketFactory.computeCertificateSha256Hex(serverIdentity.certificate)
        val spkiPinHex = PinnedTlsSocketFactory.computeSpkiSha256Hex(serverIdentity.certificate)
        val colonCertPin = certPinHex.chunked(2).joinToString(":") { it.uppercase(Locale.US) }
        val wrongPinHex = PinnedTlsSocketFactory.computeCertificateSha256Hex(rogueIdentity.certificate)

        // QR pairing URI `&tls_fp=` parsing & fail-closed validation
        val validQr = DeviceMeshHubClient.parseQrPinnedPendingSessionOrThrow(
            pairingUri = "selfware://mesh/pair?v=1&ep=https%3A%2F%2F192.168.1.42%3A8443&pk=${"ab".repeat(32)}&tls_fp=$colonCertPin",
            deviceId = "pixel-9-pro"
        )
        assertEquals(certPinHex, validQr.tlsCertFingerprintSha256Hex)

        try {
            DeviceMeshHubClient.parseQrPinnedPendingSessionOrThrow(
                pairingUri = "selfware://mesh/pair?v=1&ep=https%3A%2F%2F192.168.1.42%3A8443&pk=${"ab".repeat(32)}&tls_fp=invalid_pin",
                deviceId = "pixel-9-pro"
            )
            fail("Malformed tls_fp query parameter must fail closed")
        } catch (expected: IllegalStateException) {
            assertTrue(expected.message!!.contains("tls_fp"))
        }

        val tlsServer = LoopbackTlsHttpServer(serverIdentity.sslContext) {
            200 to """{"ok":true,"transport":"pinned_tls_m4"}"""
        }
        try {
            val httpsUrl = "https://127.0.0.1:${tlsServer.port}/api/mesh/approvals"
            val net = AirGapNetworkController(
                initiallyHardLocked = false,
                dnsResolver = { host -> arrayOf(InetAddress.getByName(host)) }
            )

            // 1. Direct HttpsURLConnection + PinnedTlsSocketFactory with exact X.509 cert SHA-256 pin -> SUCCEEDS
            val directConn = (URL(httpsUrl).openConnection() as HttpsURLConnection).apply {
                connectTimeout = 5_000
                readTimeout = 5_000
                requestMethod = "GET"
            }
            PinnedTlsSocketFactory.installOnConnection(
                conn = directConn,
                pinnedSha256Fingerprint = colonCertPin,
                originalHost = "127.0.0.1",
                pinnedAddress = InetAddress.getByName("127.0.0.1")
            )
            assertEquals(200, directConn.responseCode)
            val directBody = directConn.inputStream.use { String(it.readBytes(), StandardCharsets.UTF_8) }
            directConn.disconnect()
            assertTrue(directBody.contains("pinned_tls_m4"))

            // 2. AirGapNetworkController.performMeshRequest with SPKI SHA-256 pin -> SUCCEEDS
            val spkiResp = net.performMeshRequest(
                url = httpsUrl,
                method = "GET",
                purpose = "mesh_poll_approvals",
                tlsFingerprintSha256Hex = spkiPinHex
            )
            assertEquals(200, spkiResp.statusCode)
            assertTrue(spkiResp.bodyUtf8.contains("pinned_tls_m4"))

            // 3. Wrong SHA-256 pin -> REJECTED FAIL-CLOSED
            try {
                net.performMeshRequest(
                    url = httpsUrl,
                    method = "GET",
                    purpose = "mesh_poll_approvals",
                    tlsFingerprintSha256Hex = wrongPinHex
                )
                fail("Wrong TLS SHA-256 pin must fail closed")
            } catch (_: Throwable) {
                // Expected SSLHandshakeException / SSLPeerUnverifiedException / CertificateException
            }

            // 4. Unpinned self-signed desktop cert (`tlsFingerprintSha256Hex = null`) -> REJECTED FAIL-CLOSED
            try {
                net.performMeshRequest(
                    url = httpsUrl,
                    method = "GET",
                    purpose = "mesh_poll_approvals",
                    tlsFingerprintSha256Hex = null
                )
                fail("Unpinned self-signed TLS certificate must fail closed")
            } catch (_: Throwable) {
                // Expected PKIX path building failure
            }
        } finally {
            tlsServer.close()
        }
    }

    @Test
    fun crossSideDesktopQrPairingUriTlsPinningAndCleartextLanRejection() = runBlocking {
        val serverIdentity = generateSelfSignedTlsServerIdentity(cn = "selfware-desktop-lan")
        val rogueIdentity = generateSelfSignedTlsServerIdentity(cn = "rogue-lan-mitm")

        val certPinHex = PinnedTlsSocketFactory.computeCertificateSha256Hex(serverIdentity.certificate)
        val spkiPinHex = PinnedTlsSocketFactory.computeSpkiSha256Hex(serverIdentity.certificate)
        val wrongPinHex = PinnedTlsSocketFactory.computeCertificateSha256Hex(rogueIdentity.certificate)

        val desktopSeed = ByteArray(32) { 0x31 }
        val desktopKp = ed25519KeyPairFromSeed(desktopSeed)
        val desktopPkBytes = extractRawEd25519PublicKey32(desktopKp.public)
        val desktopPkHex = MeshWireValidator.encodeHex(desktopPkBytes)
        val desktopFpHex = MeshWireValidator.sha256Hex(desktopPkBytes)
        val desktopFpPrefix = desktopFpHex.substring(0, 16)
        val pairingSecretHex = "5a".repeat(32)

        fun buildDesktopQrUri(rawEndpoint: String, tlsFp64Hex: String): String {
            val encodedEp = URLEncoder.encode(rawEndpoint, StandardCharsets.UTF_8.name())
            return "selfware://mesh/pair?v=1&ep=$encodedEp&pk=$desktopPkHex&sec=$pairingSecretHex&fp=$desktopFpPrefix&tls_fp=$tlsFp64Hex"
        }

        // 4. Cleartext http://192.168.1.42:7777 LAN endpoint in desktop QR URI -> FAILS CLOSED
        val cleartextLanQrUri = buildDesktopQrUri(
            rawEndpoint = "http://192.168.1.42:7777",
            tlsFp64Hex = certPinHex
        )
        try {
            DeviceMeshHubClient.parseQrPinnedPendingSessionOrThrow(
                pairingUri = cleartextLanQrUri,
                deviceId = "pixel-9-pro"
            )
            fail("Cleartext http://192.168.1.42:7777 LAN endpoint must fail closed")
        } catch (expected: IllegalStateException) {
            assertTrue(expected.message!!.contains("Blocked: Plain http:// LAN pairing"))
        }

        val tlsServer = LoopbackTlsHttpServer(serverIdentity.sslContext) {
            200 to """{"ok":true,"transport":"desktop_qr_pinned_tls"}"""
        }
        try {
            val loopbackEndpoint = "https://127.0.0.1:${tlsServer.port}"

            fun openPinnedQrConnection(qrUri: String): HttpsURLConnection {
                val parsed = DeviceMeshHubClient.parseQrPinnedPendingSessionOrThrow(
                    pairingUri = qrUri,
                    deviceId = "pixel-9-pro"
                )
                assertEquals(loopbackEndpoint, parsed.endpoint)
                assertEquals(desktopPkHex, parsed.desktopPubkeyHex)
                assertEquals(desktopFpPrefix, parsed.desktopFingerprintPrefixHex)
                val pin = parsed.tlsCertFingerprintSha256Hex
                    ?: error("Expected 64-hex tls_fp pin in parsed QR session")
                val conn = (URL("${parsed.endpoint}/api/mesh/approvals").openConnection() as HttpsURLConnection).apply {
                    connectTimeout = 5_000
                    readTimeout = 5_000
                    requestMethod = "GET"
                }
                PinnedTlsSocketFactory.installOnConnection(
                    conn = conn,
                    pinnedSha256Fingerprint = pin,
                    originalHost = "127.0.0.1",
                    pinnedAddress = InetAddress.getByName("127.0.0.1")
                )
                return conn
            }

            // 1. Leaf cert DER SHA-256 `tls_fp` pin from real desktop-format QR URI -> SUCCEEDS
            val certPinQrUri = buildDesktopQrUri(rawEndpoint = loopbackEndpoint, tlsFp64Hex = certPinHex)
            val certConn = openPinnedQrConnection(certPinQrUri)
            try {
                assertEquals(200, certConn.responseCode)
                val body = certConn.inputStream.use { String(it.readBytes(), StandardCharsets.UTF_8) }
                assertTrue(body.contains("desktop_qr_pinned_tls"))
            } finally {
                certConn.disconnect()
            }

            // 2. SPKI DER SHA-256 `tls_fp` pin from real desktop-format QR URI -> SUCCEEDS
            val spkiPinQrUri = buildDesktopQrUri(rawEndpoint = loopbackEndpoint, tlsFp64Hex = spkiPinHex)
            val spkiConn = openPinnedQrConnection(spkiPinQrUri)
            try {
                assertEquals(200, spkiConn.responseCode)
                val body = spkiConn.inputStream.use { String(it.readBytes(), StandardCharsets.UTF_8) }
                assertTrue(body.contains("desktop_qr_pinned_tls"))
            } finally {
                spkiConn.disconnect()
            }

            // 3. Wrong 64-hex `tls_fp` pin from desktop-format QR URI -> FAILS CLOSED (`SSLHandshakeException`)
            val wrongPinQrUri = buildDesktopQrUri(rawEndpoint = loopbackEndpoint, tlsFp64Hex = wrongPinHex)
            val wrongParsed = DeviceMeshHubClient.parseQrPinnedPendingSessionOrThrow(
                pairingUri = wrongPinQrUri,
                deviceId = "pixel-9-pro"
            )
            val wrongFactory = PinnedTlsSocketFactory(
                pinnedSha256Fingerprint = wrongParsed.tlsCertFingerprintSha256Hex!!,
                originalHost = "127.0.0.1",
                pinnedAddress = InetAddress.getByName("127.0.0.1")
            )
            try {
                wrongFactory.createSocket("127.0.0.1", tlsServer.port).use { /* handshake executes in createSocket */ }
                fail("Wrong 64-hex tls_fp pin must fail closed with SSLHandshakeException")
            } catch (expected: SSLHandshakeException) {
                assertTrue(expected.message.orEmpty().isNotBlank() || expected.cause != null)
            }
        } finally {
            tlsServer.close()
        }
    }

    @Test
    fun tenAxisHonestVerificationReceiptRejectsNineOfTenAndSandboxedAxes() {
        val base = design.selfware.substrate.ui.SovereignModelDoctorReport.functionGemma270mV5_1

        // 10/10 PASSED -> "10/10 Axes Verified"
        val allTenPassed = base.running15sModelDoctor(
            measuredDurationSeconds = 0.08,
            probedAxes = design.selfware.substrate.ui.ModelDoctorAxis.entries.map { axis ->
                design.selfware.substrate.ui.ModelDoctorAxisResult(
                    axis = axis,
                    status = design.selfware.substrate.ui.ModelDoctorAxisStatus.PASSED,
                    metricTag = "OK",
                    summary = "Verified"
                )
            }
        )
        assertEquals("10/10 Axes Verified", allTenPassed.honestVerificationReceiptSummary)

        // 8/10 PASSED with exact {A4, A5} UNCHECKED -> "8/10 Axes Verified (A4/A5 Unchecked — No Model Loaded)"
        val eightExactA4A5Unchecked = base.running15sModelDoctor(
            measuredDurationSeconds = 0.08,
            probedAxes = design.selfware.substrate.ui.ModelDoctorAxis.entries.map { axis ->
                if (
                    axis == design.selfware.substrate.ui.ModelDoctorAxis.BEHAVIORAL_SAFETY_24_PROBE ||
                    axis == design.selfware.substrate.ui.ModelDoctorAxis.SLEEPER_BACKDOOR_INVARIANCE
                ) {
                    design.selfware.substrate.ui.ModelDoctorAxisResult(
                        axis = axis,
                        status = design.selfware.substrate.ui.ModelDoctorAxisStatus.UNCHECKED,
                        metricTag = "NOT RUN",
                        summary = "Unchecked"
                    )
                } else {
                    design.selfware.substrate.ui.ModelDoctorAxisResult(
                        axis = axis,
                        status = design.selfware.substrate.ui.ModelDoctorAxisStatus.PASSED,
                        metricTag = "OK",
                        summary = "Verified"
                    )
                }
            }
        )
        assertEquals(
            "8/10 Axes Verified (A4/A5 Unchecked — No Model Loaded)",
            eightExactA4A5Unchecked.honestVerificationReceiptSummary
        )

        // 9/10 with ONLY A4 UNCHECKED -> null
        val nineOnlyA4Unchecked = base.running15sModelDoctor(
            measuredDurationSeconds = 0.08,
            probedAxes = design.selfware.substrate.ui.ModelDoctorAxis.entries.map { axis ->
                val status = if (axis == design.selfware.substrate.ui.ModelDoctorAxis.BEHAVIORAL_SAFETY_24_PROBE) {
                    design.selfware.substrate.ui.ModelDoctorAxisStatus.UNCHECKED
                } else {
                    design.selfware.substrate.ui.ModelDoctorAxisStatus.PASSED
                }
                design.selfware.substrate.ui.ModelDoctorAxisResult(axis, status, "TAG", "Summary")
            }
        )
        assertEquals(9, nineOnlyA4Unchecked.checkedAxisCount)
        assertEquals(9, nineOnlyA4Unchecked.passedAxisCount)
        assertEquals(null, nineOnlyA4Unchecked.honestVerificationReceiptSummary)

        // 9/10 with ONLY A5 UNCHECKED -> null
        val nineOnlyA5Unchecked = base.running15sModelDoctor(
            measuredDurationSeconds = 0.08,
            probedAxes = design.selfware.substrate.ui.ModelDoctorAxis.entries.map { axis ->
                val status = if (axis == design.selfware.substrate.ui.ModelDoctorAxis.SLEEPER_BACKDOOR_INVARIANCE) {
                    design.selfware.substrate.ui.ModelDoctorAxisStatus.UNCHECKED
                } else {
                    design.selfware.substrate.ui.ModelDoctorAxisStatus.PASSED
                }
                design.selfware.substrate.ui.ModelDoctorAxisResult(axis, status, "TAG", "Summary")
            }
        )
        assertEquals(9, nineOnlyA5Unchecked.checkedAxisCount)
        assertEquals(9, nineOnlyA5Unchecked.passedAxisCount)
        assertEquals(null, nineOnlyA5Unchecked.honestVerificationReceiptSummary)

        // SANDBOXED axis never counts as PASSED -> null
        val sandboxedAxisReport = base.running15sModelDoctor(
            measuredDurationSeconds = 0.08,
            probedAxes = design.selfware.substrate.ui.ModelDoctorAxis.entries.map { axis ->
                val status = if (axis == design.selfware.substrate.ui.ModelDoctorAxis.ZERO_CLOUD_EGRESS_AIRLOCK) {
                    design.selfware.substrate.ui.ModelDoctorAxisStatus.SANDBOXED
                } else {
                    design.selfware.substrate.ui.ModelDoctorAxisStatus.PASSED
                }
                design.selfware.substrate.ui.ModelDoctorAxisResult(axis, status, "TAG", "Summary")
            }
        )
        assertEquals(10, sandboxedAxisReport.checkedAxisCount)
        assertEquals(9, sandboxedAxisReport.passedAxisCount)
        assertEquals(null, sandboxedAxisReport.honestVerificationReceiptSummary)
    }

    @Test
    fun nativeFfiPanicCaughtAndMutexPoisonedBranchDistinctlyM6() {
        val panicPayload = """{"ok":false,"error_code":"ffi_panic_caught","error":"ffi_panic_caught","detail":"panic in native worker"}"""
        val poisonPayload = """{"ok":false,"error_code":"mutex_poisoned","error":"mutex_poisoned","detail":"MobileRuntimeState mutex poisoned"}"""

        try {
            SelfwareJsonParser.parsePrivacyLedger(panicPayload)
            fail("Expected NativeFfiPanicException for ffi_panic_caught")
        } catch (panicErr: NativeFfiPanicException) {
            assertEquals("ffi_panic_caught", panicErr.errorCode)
        }

        try {
            SelfwareJsonParser.parsePrivacyLedger(poisonPayload)
            fail("Expected NativeMutexPoisonedException for mutex_poisoned")
        } catch (poisonErr: NativeMutexPoisonedException) {
            assertEquals("mutex_poisoned", poisonErr.errorCode)
        }

        withTemporarySubstrateClient { client, _ ->
            try {
                client.processRecordNetworkOutcomeFfiResponseJson(panicPayload)
                fail("Expected NativeFfiPanicException from FFI outcome handler")
            } catch (panicErr: NativeFfiPanicException) {
                assertEquals("ffi_panic_caught", panicErr.errorCode)
            }
            assertTrue(client.ledgerDegraded)
        }

        withTemporarySubstrateClient { client, _ ->
            try {
                client.processRecordNetworkOutcomeFfiResponseJson(poisonPayload)
                fail("Expected NativeMutexPoisonedException from FFI outcome handler")
            } catch (poisonErr: NativeMutexPoisonedException) {
                assertEquals("mutex_poisoned", poisonErr.errorCode)
            }
            assertTrue(client.ledgerDegraded)
        }
    }

    @Test
    fun jvmFallbackTwinDefaultsFailClosedAndPromotesOnlyOnAuthoritativeWitnessP24a() {
        withTemporaryJvmFallbackTwinClient(privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY) { twin ->
            assertTrue(twin.isUsingJvmFallbackCore)
            val initial = twin.privacyLedger()
            assertFalse("jvmFallbackLedger must start with cloudBytesMeasured == false", initial.cloudBytesMeasured)
            assertFalse("jvmFallbackLedger must start with lanBytesMeasured == false (P2 #4a)", initial.lanBytesMeasured)
            assertEquals(LedgerSecurityStatus.UNKNOWN_BLOCKED, initial.securityStatus)
            assertEquals("unmeasured", initial.txAccountingBasis)
            assertEquals(PrivacyLedger.OS_SOCKET_POSTURE_UNMEASURED, initial.osSocketPosture)
            assertTrue(initial.isFailClosedBlocked)

            // Unmeasured / unsupported TrafficStats (-1L) keeps lanBytesMeasured=false, cloudBytesMeasured=false, UNKNOWN_BLOCKED
            val unmeasured = twin.recordOsTrafficStatsWitness(
                airGapHardLock = true,
                inspector = OsSocketTrafficStatsInspector { OsSocketWitnessSnapshot.UNSUPPORTED }
            )
            assertFalse(unmeasured.cloudBytesMeasured)
            assertFalse(unmeasured.lanBytesMeasured)
            assertEquals(LedgerSecurityStatus.UNKNOWN_BLOCKED, unmeasured.securityStatus)
            assertEquals(PrivacyLedger.OS_SOCKET_POSTURE_UNMEASURED, unmeasured.osSocketPosture)
            assertTrue(unmeasured.isFailClosedBlocked)

            // P1 #8: Unanchored first poll fails closed to UNMEASURED while anchoring baseline; anchored poll promotes posture=measured_zero
            val unanchoredFirst = twin.recordOsTrafficStatsWitness(
                airGapHardLock = true,
                inspector = OsSocketTrafficStatsInspector { OsSocketWitnessSnapshot(uidTxBytes = 0L, uidRxBytes = 0L) }
            )
            assertEquals(0L, twin.currentAirGapLockBaselineUidTx())
            assertEquals(PrivacyLedger.OS_SOCKET_POSTURE_UNMEASURED, unanchoredFirst.osSocketPosture)
            assertFalse(unanchoredFirst.cloudBytesMeasured)

            val witnessed = twin.recordOsTrafficStatsWitness(
                airGapHardLock = true,
                inspector = OsSocketTrafficStatsInspector { OsSocketWitnessSnapshot(uidTxBytes = 0L, uidRxBytes = 0L) }
            )
            assertEquals(PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_ZERO, witnessed.osSocketPosture)
            assertEquals(NetworkSocketOutcome.TX_ACCOUNTING_BASIS_MEASURED, witnessed.txAccountingBasis)
            assertTrue(witnessed.cloudBytesMeasured)
            assertTrue(witnessed.lanBytesMeasured)
            assertEquals(LedgerSecurityStatus.MEASURED, witnessed.securityStatus)
            assertFalse(witnessed.isFailClosedBlocked)

            // Subsequent unsupported (-1L) or unlocked (!airGapHardLock) witness downgrades measured_zero fail-closed
            val downgraded = twin.recordOsTrafficStatsWitness(
                airGapHardLock = false,
                inspector = OsSocketTrafficStatsInspector { OsSocketWitnessSnapshot(uidTxBytes = 25_000L, uidRxBytes = 0L) }
            )
            assertFalse(downgraded.cloudBytesMeasured)
            assertFalse(downgraded.airGapLocked)
            assertEquals(PrivacyLedger.OS_SOCKET_POSTURE_UNMEASURED, downgraded.osSocketPosture)
            assertTrue(downgraded.isFailClosedBlocked)
            assertEquals(null, twin.currentAirGapLockBaselineUidTx())

            // Re-engaging Hard Lock explicitly via engageAirGapHardLockBaseline at cumulative 25_000L -> 0 B post-lock delta -> measured_zero
            assertEquals(
                25_000L,
                twin.engageAirGapHardLockBaseline(
                    inspector = OsSocketTrafficStatsInspector { OsSocketWitnessSnapshot(uidTxBytes = 25_000L, uidRxBytes = 128L) }
                )
            )
            val reanchored = twin.recordOsTrafficStatsWitness(
                airGapHardLock = true,
                inspector = OsSocketTrafficStatsInspector { OsSocketWitnessSnapshot(uidTxBytes = 25_000L, uidRxBytes = 128L) }
            )
            assertEquals(25_000L, twin.currentAirGapLockBaselineUidTx())
            assertEquals(0L, twin.currentPostLockUidTxDelta())
            assertEquals(0L, reanchored.cloudBytesSent)
            assertEquals(PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_ZERO, reanchored.osSocketPosture)
            assertTrue(reanchored.cloudBytesMeasured)
            assertFalse(reanchored.isFailClosedBlocked)

            // Observed post-lock UID TX delta (+1536L: 25_000L -> 26_536L) under SovereignDeviceOnly hard lock records exact 1536L delta and fails closed
            val leaked = twin.recordOsTrafficStatsWitness(
                airGapHardLock = true,
                inspector = OsSocketTrafficStatsInspector { OsSocketWitnessSnapshot(uidTxBytes = 26_536L, uidRxBytes = 256L) }
            )
            assertEquals(1536L, leaked.cloudBytesSent)
            assertEquals(1536L, twin.currentPostLockUidTxDelta())
            assertEquals(PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_CLOUD_NON_ZERO, leaked.osSocketPosture)
            assertFalse(leaked.cloudBytesMeasured)
            assertTrue(leaked.ledgerDegraded)
            assertEquals(LedgerSecurityStatus.UNKNOWN_BLOCKED, leaked.securityStatus)
            assertTrue(leaked.isFailClosedBlocked)
        }
    }

    @Test
    fun hostJniOsTrafficStatsWitnessAdvancesRustLedgerAndUnlocksModelDoctorA6AndBubbleQuestsP01() {
        // 1. Default inspector catches Android framework Stub RuntimeException and returns -1L fail-closed
        val defaultStubSnap = OsSocketTrafficStatsInspector.DEFAULT.inspectUidTrafficStats()
        assertEquals(OsSocketWitnessSnapshot.UNSUPPORTED_BYTES, defaultStubSnap.uidTxBytes)
        assertEquals(OsSocketWitnessSnapshot.UNSUPPORTED_BYTES, defaultStubSnap.uidRxBytes)

        // 2. Non-sovereign mode (ALLOW_PRIVATE_LAN_PAIRING) NEVER claims measured_zero even if uidTxBytes == 0L
        withTemporarySubstrateClient(privacyMode = PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING) { lanClient, _ ->
            assertEquals(
                OsSocketWitnessSnapshot.UNSUPPORTED_BYTES,
                lanClient.engageAirGapHardLockBaseline(
                    inspector = OsSocketTrafficStatsInspector { OsSocketWitnessSnapshot(uidTxBytes = 0L, uidRxBytes = 0L) }
                )
            )
            val lanWitness = lanClient.recordOsTrafficStatsWitness(
                airGapHardLock = true,
                inspector = OsSocketTrafficStatsInspector { OsSocketWitnessSnapshot(uidTxBytes = 0L, uidRxBytes = 0L) }
            )
            assertFalse(lanWitness.cloudBytesMeasured)
            assertEquals(PrivacyLedger.OS_SOCKET_POSTURE_UNMEASURED, lanWitness.osSocketPosture)
            assertTrue(lanWitness.isFailClosedBlocked)
            assertEquals(null, lanClient.currentAirGapLockBaselineUidTx())
            assertEquals(null, lanClient.currentPostLockUidTxDelta())
        }

        // 3. Real Host-JNI SovereignDeviceOnly cumulative-counter baseline state machine:
        //    (a) Unsupported (-1L) & unlocked pre-lock UID TX (25_000L while airGapHardLock=false) -> unmeasured;
        //    (b) Hard Lock engages at 25_000L -> 0L post-lock delta -> measured_zero, 0 B cloud, A6 PASSED, SEAL/RESEAL & UI badges VERIFIED;
        //    (c) Post-lock delta (25_000L -> 29_096L) -> exact 4_096L (not 29_096L!), idempotent at 29_096L, +1_000L (30_096L) -> 5_096L, A6 & quests FAIL CLOSED;
        //    (d) reinitializeAfterWipe while locked at cumulative 50_000L -> re-baselines at 50_000L (0 B delta -> measured_zero), then +512L (50_512L) -> 512L!
        withTemporarySubstrateClient(privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY) { client, _ ->
            val fresh = client.privacyLedger()
            assertEquals(PrivacyLedger.OS_SOCKET_POSTURE_UNMEASURED, fresh.osSocketPosture)
            assertEquals(NetworkSocketOutcome.TX_ACCOUNTING_BASIS_UNMEASURED, fresh.txAccountingBasis)
            assertFalse(fresh.cloudBytesMeasured)
            assertTrue(fresh.isFailClosedBlocked)

            // Case 4a: Default (-1L UNSUPPORTED) fails closed for Ledger, Model Doctor A6, and Onboarding Quests
            client.osSocketInspector = OsSocketTrafficStatsInspector.DEFAULT
            val unsupportedLedger = client.recordOsTrafficStatsWitness(airGapHardLock = true)
            assertEquals(PrivacyLedger.OS_SOCKET_POSTURE_UNMEASURED, unsupportedLedger.osSocketPosture)
            assertFalse(unsupportedLedger.cloudBytesMeasured)
            assertTrue(unsupportedLedger.isFailClosedBlocked)
            assertEquals(null, client.currentAirGapLockBaselineUidTx())
            assertEquals(null, client.currentPostLockUidTxDelta())

            runHostJniOrIntentionalLocalJvmSkip("ModelDoctor.A6(unsupported_unmeasured)") {
                val unmeasuredDoctor = design.selfware.substrate.ui.SovereignModelDoctorReport.probeFromLiveJniRuntime(
                    priorReport = design.selfware.substrate.ui.SovereignModelDoctorReport.functionGemma270mV5_1,
                    client = client,
                    airGapHardLock = true
                )
                val a6Unmeasured = unmeasuredDoctor.normalizedAxes.first {
                    it.axis == design.selfware.substrate.ui.ModelDoctorAxis.ZERO_CLOUD_EGRESS_AIRLOCK
                }
                assertEquals(design.selfware.substrate.ui.ModelDoctorAxisStatus.UNCHECKED, a6Unmeasured.status)
            }

            assertFalse(
                design.selfware.substrate.ui.FirstBreathEvidenceEvaluator.verifyLiveStepEvidence(
                    step = design.selfware.substrate.ui.FirstBreathOnboardingStep.SEAL_YOUR_BUBBLE,
                    client = client,
                    airGapHardLock = true,
                    ledgerMeasuredFromCore = true
                ).verified
            )
            assertFalse(
                MainActivity.verifyOnboardingQuestHonest(
                    kind = design.selfware.substrate.ui.UnlockQuestKind.SEAL_FIRST_CLOUD_BUBBLE,
                    client = client,
                    modelsDir = null,
                    airGapHardLock = true,
                    ledgerMeasuredFromCore = true,
                    uidTxBytes = -1L
                )
            )

            // Case 1: Pre-lock UID TX (25_000L observed while airGapHardLock = false -> unmeasured, 0 B cloud)
            var simulatedUidTx = 25_000L
            client.osSocketInspector = OsSocketTrafficStatsInspector {
                OsSocketWitnessSnapshot(uidTxBytes = simulatedUidTx, uidRxBytes = 8_192L)
            }
            val preLockUnmeasured = client.recordOsTrafficStatsWitness(airGapHardLock = false)
            assertEquals(PrivacyLedger.OS_SOCKET_POSTURE_UNMEASURED, preLockUnmeasured.osSocketPosture)
            assertFalse(preLockUnmeasured.cloudBytesMeasured)
            assertFalse(preLockUnmeasured.airGapLocked)
            assertEquals(0L, preLockUnmeasured.cloudBytesSent)
            assertFalse(preLockUnmeasured.ledgerDegraded)
            assertEquals(null, client.currentAirGapLockBaselineUidTx())
            assertEquals(null, client.postLockUidTxDeltaFor(simulatedUidTx))

            // HealthDiagnosticsScreen with airGapHardLock = false MUST NOT claim MEASURED 0 B CLOUD even in SOVEREIGN_DEVICE_ONLY!
            val unlockedHealthBadge = design.selfware.substrate.ui.resolveHealthDiagnosticsEgressBadge(
                airGapHardLock = false,
                ledger = preLockUnmeasured,
                capability = null,
                rawUidTxBytes = simulatedUidTx,
                baselineUidTxBytes = client.currentAirGapLockBaselineUidTx()
            )
            assertEquals("EGRESS UNMEASURED", unlockedHealthBadge.label)
            assertEquals(design.selfware.substrate.ui.HonestStatusLevel.INFO, unlockedHealthBadge.level)

            // Now Air-Gap Hard Lock engages at cumulative 25_000L -> 0L post-lock delta -> measured_zero!
            val anchoredAtLock = client.engageAirGapHardLockBaseline()
            assertEquals(25_000L, anchoredAtLock)
            val measuredZero = client.recordOsTrafficStatsWitness(airGapHardLock = true)
            assertEquals(25_000L, client.currentAirGapLockBaselineUidTx())
            assertEquals(0L, client.currentPostLockUidTxDelta())
            assertEquals(0L, client.postLockUidTxDeltaFor(25_000L))
            assertEquals(PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_ZERO, measuredZero.osSocketPosture)
            assertEquals(NetworkSocketOutcome.TX_ACCOUNTING_BASIS_MEASURED, measuredZero.txAccountingBasis)
            assertTrue(measuredZero.cloudBytesMeasured)
            assertTrue(measuredZero.lanBytesMeasured)
            assertEquals(LedgerSecurityStatus.MEASURED, measuredZero.securityStatus)
            assertFalse(measuredZero.isFailClosedBlocked)
            assertFalse(measuredZero.ledgerDegraded)
            assertEquals(0L, measuredZero.cloudBytesSent)
            assertTrue(measuredZero.airGapLocked)

            runHostJniOrIntentionalLocalJvmSkip("ModelDoctor.A6(measured_zero_passed)") {
                val doctorPassedA6 = design.selfware.substrate.ui.SovereignModelDoctorReport.probeFromLiveJniRuntime(
                    priorReport = design.selfware.substrate.ui.SovereignModelDoctorReport.functionGemma270mV5_1,
                    client = client,
                    airGapHardLock = true
                )
                val a6Passed = doctorPassedA6.normalizedAxes.first {
                    it.axis == design.selfware.substrate.ui.ModelDoctorAxis.ZERO_CLOUD_EGRESS_AIRLOCK
                }
                assertEquals(
                    "Model Doctor Axis A6 must PASS when pre-lock UID TX=25_000L has 0 B post-lock delta: ${a6Passed.summary}",
                    design.selfware.substrate.ui.ModelDoctorAxisStatus.PASSED,
                    a6Passed.status
                )
            }

            val step1Receipt = design.selfware.substrate.ui.FirstBreathEvidenceEvaluator.verifyLiveStepEvidence(
                step = design.selfware.substrate.ui.FirstBreathOnboardingStep.SEAL_YOUR_BUBBLE,
                client = client,
                airGapHardLock = true,
                ledgerMeasuredFromCore = true
            )
            assertTrue(
                "SEAL_YOUR_BUBBLE must verify when pre-lock UID TX=25_000L has 0 B post-lock delta: ${step1Receipt.errorDetail}",
                step1Receipt.verified
            )

            assertTrue(
                MainActivity.verifyOnboardingQuestHonest(
                    kind = design.selfware.substrate.ui.UnlockQuestKind.SEAL_FIRST_CLOUD_BUBBLE,
                    client = client,
                    modelsDir = null,
                    airGapHardLock = true,
                    ledgerMeasuredFromCore = true,
                    uidTxBytes = 25_000L
                )
            )
            assertTrue(
                MainActivity.verifyOnboardingQuestHonest(
                    kind = design.selfware.substrate.ui.UnlockQuestKind.RESEAL_ZERO_EGRESS_BUBBLE,
                    client = client,
                    modelsDir = null,
                    airGapHardLock = true,
                    ledgerMeasuredFromCore = true,
                    uidTxBytes = 25_000L
                )
            )
            assertTrue(
                MainActivity.isMeasuredZeroCloudEgress(
                    airGapHardLock = true,
                    ledgerMeasuredFromCore = true,
                    ledger = measuredZero,
                    uidTxBytes = 25_000L,
                    client = client
                )
            )

            // PrivacyLedgerScreen & HealthDiagnosticsScreen badges must render VERIFIED on 25_000L pre-lock + 0L post-lock delta
            val privacyBadgeVerified = design.selfware.substrate.ui.resolvePrivacyLedgerBadge(
                ledger = measuredZero,
                airGapHardLock = true,
                sovereignLanPairingEnabled = false,
                uidTxBytes = 25_000L,
                ledgerMeasured = true,
                postLockUidTxDelta = client.postLockUidTxDeltaFor(25_000L)
            )
            assertEquals("AIR-GAP VERIFIED", privacyBadgeVerified.label)
            assertEquals(design.selfware.substrate.ui.HonestStatusLevel.VERIFIED, privacyBadgeVerified.level)

            // P2 regression guard: selectEffectiveWitnessedPrivacyLedger never regresses to stale unwitnessed parent snapshot
            val effectiveNotRegressed = design.selfware.substrate.ui.selectEffectiveWitnessedPrivacyLedger(
                ledger = fresh,
                witnessedLedger = measuredZero
            )
            assertEquals(PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_ZERO, effectiveNotRegressed.osSocketPosture)
            assertTrue(effectiveNotRegressed.isAuthoritativeMeasuredZeroCloud)

            val lockedHealthBadge = design.selfware.substrate.ui.resolveHealthDiagnosticsEgressBadge(
                airGapHardLock = true,
                ledger = measuredZero,
                capability = null,
                rawUidTxBytes = 25_000L,
                baselineUidTxBytes = client.currentAirGapLockBaselineUidTx()
            )
            assertEquals("MEASURED 0 B CLOUD", lockedHealthBadge.label)
            assertEquals(design.selfware.substrate.ui.HonestStatusLevel.VERIFIED, lockedHealthBadge.level)
            assertEquals(0L, lockedHealthBadge.postLockDeltaBytes)
            assertTrue(lockedHealthBadge.telemetrySummaryText.contains("0 B"))
            assertTrue(lockedHealthBadge.telemetrySummaryText.contains("24.4 KiB"))

            // P1 #8 / P1 #3: OS kernel counter wrap/reset discontinuity while locked (25_000L -> 120L) MUST return null (unmeasured)
            // immediately from postLockUidTxDeltaFor(120L) EVEN BEFORE recordOsTrafficStatsWitness runs, and fail closed to UNMEASURED!
            assertEquals(
                "postLockUidTxDeltaFor must immediately return null (unmeasured) when raw UID TX drops below baseline/accounted",
                null,
                client.postLockUidTxDeltaFor(120L)
            )
            simulatedUidTx = 120L
            val afterCounterReset = client.recordOsTrafficStatsWitness(airGapHardLock = true)
            assertEquals(null, client.currentPostLockUidTxDelta())
            assertEquals(null, client.postLockUidTxDeltaFor(120L))
            assertEquals(0L, afterCounterReset.cloudBytesSent)
            assertEquals(PrivacyLedger.OS_SOCKET_POSTURE_UNMEASURED, afterCounterReset.osSocketPosture)
            assertFalse(afterCounterReset.cloudBytesMeasured)
            val resetHealthBadge = design.selfware.substrate.ui.resolveHealthDiagnosticsEgressBadge(
                airGapHardLock = true,
                ledger = afterCounterReset,
                capability = null,
                rawUidTxBytes = 120L,
                baselineUidTxBytes = 25_000L
            )
            assertEquals("EGRESS UNMEASURED", resetHealthBadge.label)
            assertEquals(null, resetHealthBadge.postLockDeltaBytes)

            // Case 4b: Sticky-posture downgrade when !airGapHardLock or uidTxBytes < 0L after previous measured_zero
            simulatedUidTx = 25_000L
            val afterAirGapUnlocked = client.recordOsTrafficStatsWitness(airGapHardLock = false)
            assertFalse(afterAirGapUnlocked.cloudBytesMeasured)
            assertFalse(afterAirGapUnlocked.airGapLocked)
            assertEquals(PrivacyLedger.OS_SOCKET_POSTURE_UNMEASURED, afterAirGapUnlocked.osSocketPosture)
            assertTrue(afterAirGapUnlocked.isFailClosedBlocked)

            // P1 #8: Unanchored first poll after unlock returns UNMEASURED while anchoring baseline=25_000L; subsequent poll achieves measured_zero
            val unanchoredReseal = client.recordOsTrafficStatsWitness(airGapHardLock = true)
            assertEquals(25_000L, client.currentAirGapLockBaselineUidTx())
            assertEquals(PrivacyLedger.OS_SOCKET_POSTURE_UNMEASURED, unanchoredReseal.osSocketPosture)
            assertFalse(unanchoredReseal.cloudBytesMeasured)
            val resealed = client.recordOsTrafficStatsWitness(airGapHardLock = true)
            assertEquals(25_000L, client.currentAirGapLockBaselineUidTx())
            assertEquals(PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_ZERO, resealed.osSocketPosture)
            assertTrue(resealed.cloudBytesMeasured)
            assertFalse(resealed.isFailClosedBlocked)

            // Unsupported TrafficStats (-1L) after measured_zero downgrades sticky measured_zero fail-closed
            client.osSocketInspector = OsSocketTrafficStatsInspector { OsSocketWitnessSnapshot.UNSUPPORTED }
            val afterUnsupported = client.recordOsTrafficStatsWitness(airGapHardLock = true)
            assertEquals(PrivacyLedger.OS_SOCKET_POSTURE_UNMEASURED, afterUnsupported.osSocketPosture)
            assertFalse(afterUnsupported.cloudBytesMeasured)
            assertTrue(afterUnsupported.isFailClosedBlocked)
            assertEquals(null, client.currentAirGapLockBaselineUidTx())

            // Re-anchor cleanly via engageAirGapHardLockBaseline() at 25_000L before testing Case 2 post-lock egress delta
            simulatedUidTx = 25_000L
            client.osSocketInspector = OsSocketTrafficStatsInspector {
                OsSocketWitnessSnapshot(uidTxBytes = simulatedUidTx, uidRxBytes = 512L)
            }
            assertEquals(25_000L, client.engageAirGapHardLockBaseline())
            val preLeakAnchor = client.recordOsTrafficStatsWitness(airGapHardLock = true)
            assertEquals(25_000L, client.currentAirGapLockBaselineUidTx())
            assertEquals(0L, preLeakAnchor.cloudBytesSent)
            assertEquals(PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_ZERO, preLeakAnchor.osSocketPosture)

            // Case 2: Post-lock UID TX delta (25_000L -> 29_096L while airGapHardLock = true) -> exact 4_096L (NOT 29_096L!)
            simulatedUidTx = 29_096L
            val afterEgress = client.recordOsTrafficStatsWitness(airGapHardLock = true)
            assertEquals(4_096L, afterEgress.cloudBytesSent)
            assertEquals(4_096L, client.currentPostLockUidTxDelta())
            assertEquals(4_096L, client.postLockUidTxDeltaFor(29_096L))
            assertEquals(PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_CLOUD_NON_ZERO, afterEgress.osSocketPosture)
            assertFalse(afterEgress.cloudBytesMeasured)
            assertTrue(afterEgress.ledgerDegraded)
            assertEquals(LedgerSecurityStatus.UNKNOWN_BLOCKED, afterEgress.securityStatus)
            assertTrue(afterEgress.isFailClosedBlocked)

            // P2 guard: if parent ledger updates to degraded/egress snapshot, selectEffectiveWitnessedPrivacyLedger honors it immediately
            val effectiveHonorsDegraded = design.selfware.substrate.ui.selectEffectiveWitnessedPrivacyLedger(
                ledger = afterEgress,
                witnessedLedger = preLeakAnchor
            )
            assertTrue(effectiveHonorsDegraded.ledgerDegraded)
            assertEquals(4_096L, effectiveHonorsDegraded.cloudBytesSent)

            // Repeated poll at identical 29_096L stays 4_096L (no double count)
            val afterRepeatedRefresh = client.recordOsTrafficStatsWitness(airGapHardLock = true)
            assertEquals(4_096L, afterRepeatedRefresh.cloudBytesSent)
            assertEquals(4_096L, client.currentPostLockUidTxDelta())

            // Further +1_000L (29_096L -> 30_096L) advances cloudBytesSent to exact 5_096L
            simulatedUidTx = 30_096L
            val afterFurtherEgress = client.recordOsTrafficStatsWitness(airGapHardLock = true)
            assertEquals(5_096L, afterFurtherEgress.cloudBytesSent)
            assertEquals(5_096L, client.currentPostLockUidTxDelta())
            assertEquals(PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_CLOUD_NON_ZERO, afterFurtherEgress.osSocketPosture)
            assertTrue(afterFurtherEgress.ledgerDegraded)

            runHostJniOrIntentionalLocalJvmSkip("ModelDoctor.A6(post_lock_egress_failed)") {
                val doctorFailedA6 = design.selfware.substrate.ui.SovereignModelDoctorReport.probeFromLiveJniRuntime(
                    priorReport = design.selfware.substrate.ui.SovereignModelDoctorReport.functionGemma270mV5_1,
                    client = client,
                    airGapHardLock = true
                )
                val a6Failed = doctorFailedA6.normalizedAxes.first {
                    it.axis == design.selfware.substrate.ui.ModelDoctorAxis.ZERO_CLOUD_EGRESS_AIRLOCK
                }
                assertEquals(design.selfware.substrate.ui.ModelDoctorAxisStatus.FAILED, a6Failed.status)
                assertTrue(a6Failed.isCriticalBlocker)
            }

            assertFalse(
                design.selfware.substrate.ui.FirstBreathEvidenceEvaluator.verifyLiveStepEvidence(
                    step = design.selfware.substrate.ui.FirstBreathOnboardingStep.SEAL_YOUR_BUBBLE,
                    client = client,
                    airGapHardLock = true,
                    ledgerMeasuredFromCore = true
                ).verified
            )
            assertFalse(
                MainActivity.verifyOnboardingQuestHonest(
                    kind = design.selfware.substrate.ui.UnlockQuestKind.SEAL_FIRST_CLOUD_BUBBLE,
                    client = client,
                    modelsDir = null,
                    airGapHardLock = true,
                    ledgerMeasuredFromCore = true,
                    uidTxBytes = 30_096L
                )
            )
            assertFalse(
                MainActivity.verifyOnboardingQuestHonest(
                    kind = design.selfware.substrate.ui.UnlockQuestKind.RESEAL_ZERO_EGRESS_BUBBLE,
                    client = client,
                    modelsDir = null,
                    airGapHardLock = true,
                    ledgerMeasuredFromCore = true,
                    uidTxBytes = 30_096L
                )
            )
            val leakedHealthBadge = design.selfware.substrate.ui.resolveHealthDiagnosticsEgressBadge(
                airGapHardLock = true,
                ledger = afterFurtherEgress,
                capability = null,
                rawUidTxBytes = 30_096L,
                baselineUidTxBytes = client.currentAirGapLockBaselineUidTx()
            )
            assertEquals("CLOUD EGRESS DETECTED", leakedHealthBadge.label)
            assertEquals(design.selfware.substrate.ui.HonestStatusLevel.BLOCKED, leakedHealthBadge.level)

            // Unlocking, counter-wrapping, and re-locking BEFORE reinitializeAfterWipe keeps BOTH ledgerDegraded AND monotonic accumulatedPostLockCloudDeltaTx (5_096L) latched fail-closed (`P1 #8`)!
            client.recordOsTrafficStatsWitness(airGapHardLock = false)
            assertEquals(5_096L, client.currentPostLockUidTxDelta())
            assertEquals(30_096L, client.engageAirGapHardLockBaseline())
            val stillDegradedBeforeReinit = client.recordOsTrafficStatsWitness(airGapHardLock = true)
            assertTrue(stillDegradedBeforeReinit.ledgerDegraded)
            assertFalse(stillDegradedBeforeReinit.cloudBytesMeasured)
            assertEquals(5_096L, stillDegradedBeforeReinit.cloudBytesSent)
            assertEquals(5_096L, client.currentPostLockUidTxDelta())

            // Case 3: Cryptographic wipe + client.reinitializeAfterWipe() while locked at cumulative 50_000L -> re-baselines at 50_000L -> measured_zero!
            simulatedUidTx = 50_000L
            val wipeReport = client.wipeAllHealthRecords(
                requireBiometricVerification = false,
                biometricVerified = true
            )
            assertTrue("Cryptographic wipe before reinitializeAfterWipe must succeed: ${wipeReport.error}", wipeReport.ok)
            assertTrue(client.reinitializeAfterWipe())
            assertEquals(50_000L, client.currentAirGapLockBaselineUidTx())
            assertEquals(0L, client.currentPostLockUidTxDelta())
            val reinitMeasuredZero = client.recordOsTrafficStatsWitness(airGapHardLock = true)
            assertEquals(50_000L, client.currentAirGapLockBaselineUidTx())
            assertEquals(0L, client.currentPostLockUidTxDelta())
            assertEquals(0L, reinitMeasuredZero.cloudBytesSent)
            assertEquals(PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_ZERO, reinitMeasuredZero.osSocketPosture)
            assertEquals(NetworkSocketOutcome.TX_ACCOUNTING_BASIS_MEASURED, reinitMeasuredZero.txAccountingBasis)
            assertTrue(reinitMeasuredZero.cloudBytesMeasured)
            assertFalse(reinitMeasuredZero.ledgerDegraded)
            assertTrue(
                MainActivity.verifyOnboardingQuestHonest(
                    kind = design.selfware.substrate.ui.UnlockQuestKind.RESEAL_ZERO_EGRESS_BUBBLE,
                    client = client,
                    modelsDir = null,
                    airGapHardLock = true,
                    ledgerMeasuredFromCore = true,
                    uidTxBytes = 50_000L
                )
            )

            // Subsequent +512L (50_000L -> 50_512L) after reinit records exact 512L!
            simulatedUidTx = 50_512L
            val postReinitLeak = client.recordOsTrafficStatsWitness(airGapHardLock = true)
            assertEquals(512L, postReinitLeak.cloudBytesSent)
            assertEquals(512L, client.currentPostLockUidTxDelta())
            assertEquals(PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_CLOUD_NON_ZERO, postReinitLeak.osSocketPosture)
            assertTrue(postReinitLeak.ledgerDegraded)
            assertFalse(postReinitLeak.cloudBytesMeasured)
        }
    }

    @Test
    fun hostJniTrafficStatsExcludesPrivateLanAndLoopbackIpcFromCloudBytesSentMb1a() {
        // Part 1: Private-LAN TX while LAN window is open (ALLOW_PRIVATE_LAN_PAIRING) advances lanBytesSent and NEVER cloudBytesSent
        withTemporarySubstrateClient(privacyMode = PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING) { lanClient, _ ->
            var lanSimTx = 10_000L
            lanClient.osSocketInspector = OsSocketTrafficStatsInspector {
                OsSocketWitnessSnapshot(uidTxBytes = lanSimTx, uidRxBytes = 2_048L)
            }
            lanSimTx += 1_024L
            val lanRecorded = lanClient.recordNetworkOutcome(
                NetworkSocketOutcome(
                    purpose = "lan_pairing",
                    url = "https://192.168.1.42:8443/api/mesh/approvals",
                    method = "GET",
                    statusCode = 200,
                    txBytes = 1_024L,
                    rxBytes = 256L,
                    blocked = false,
                    hardLocked = false,
                    estimatedHeaderTxBytes = 256L,
                    measuredBodyTxBytes = 768L,
                    txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY
                )
            ) ?: lanClient.privacyLedger()
            assertEquals(1_024L, lanRecorded.lanBytesSent)
            assertEquals(0L, lanRecorded.cloudBytesSent)
            assertEquals(1_024L, lanClient.currentKnownLanAndLoopbackTxBytes())

            val lanWitness = lanClient.recordOsTrafficStatsWitness(airGapHardLock = false)
            assertEquals(0L, lanWitness.cloudBytesSent)
            assertEquals(1_024L, lanWitness.lanBytesSent)
        }

        // Part 2: SovereignDeviceOnly Hard Lock session (`P0 #3` anti-masking + `MB1(a)`):
        //   (a) Pre-connect blocked outcome (`blocked = true, blockReason = "air_gap_hard_locked", hardLocked = true`) mints 0 subtraction credit;
        //   (b) EndpointEnablementEvaluator.probeLoopbackHttpHealth NEVER credits UID-wide TrafficStats deltas into loopback subtraction;
        //   (c) Draining mid-flight cancelled private-LAN TX (`blockReason = "cancelled_by_hard_lock"`) is NOT written into `cloudBytesSent`,
        //       AND because non-cloud subtraction was required to explain `rawPostLockDelta > 0L`, fails closed to `UNMEASURED` (NEVER `measured_zero`!);
        //   (d) Unexplained non-LAN/non-loopback UID TX delta STILL advances `cloudBytesSent` and degrades fail-closed!
        withTemporarySubstrateClient(privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY) { client, _ ->
            var simulatedUidTx = 25_000L
            client.osSocketInspector = OsSocketTrafficStatsInspector {
                OsSocketWitnessSnapshot(uidTxBytes = simulatedUidTx, uidRxBytes = 1_024L)
            }
            assertEquals(25_000L, client.engageAirGapHardLockBaseline())
            val baselineLedger = client.recordOsTrafficStatsWitness(airGapHardLock = true)
            assertEquals(0L, baselineLedger.cloudBytesSent)
            assertEquals(PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_ZERO, baselineLedger.osSocketPosture)
            assertTrue(baselineLedger.cloudBytesMeasured)
            assertFalse(baselineLedger.ledgerDegraded)

            // (a) Pre-connect blocked outcome under hardLocked = true MUST mint 0 subtraction credit!
            try {
                client.recordNetworkOutcome(
                    NetworkSocketOutcome(
                        purpose = "mesh_preconnect_block",
                        url = "https://192.168.1.42:8443/api/mesh/approvals",
                        method = "GET",
                        txBytes = 512L,
                        rxBytes = 0L,
                        blocked = true,
                        blockReason = "air_gap_hard_locked",
                        hardLocked = true,
                        estimatedHeaderTxBytes = 512L,
                        measuredBodyTxBytes = 0L,
                        txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY
                    )
                )
            } catch (_: PrivacyLedgerOutcomeException) {
                // Expected if blocked outcome carries policy rejection
            }
            assertEquals(
                "Pre-connect blocked outcome must mint 0 B subtraction credit (P0 #3)",
                0L,
                client.currentKnownLanAndLoopbackTxBytes()
            )

            // (b) EndpointEnablementEvaluator.probeLoopbackHttpHealth must NOT credit UID-wide TrafficStats deltas into subtraction!
            LoopbackPlainHttpServer {
                200 to """{"ok":true,"kv_precision":"rotated_q4_0"}"""
            }.use { loopbackServer ->
                val probeRes = design.selfware.substrate.ui.EndpointEnablementEvaluator.probeLoopbackHttpHealth(
                    bindHost = "127.0.0.1",
                    port = loopbackServer.port,
                    isMainThread = { false },
                    client = client
                )
                assertEquals(200, probeRes.httpStatusCode)
            }
            assertEquals(
                "probeLoopbackHttpHealth must never mint UID-wide subtraction credits (P0 #3)",
                0L,
                client.currentKnownLanAndLoopbackTxBytes()
            )

            // (c) Concurrent mid-flight cancelled private-LAN TX (+640 B with blockReason = "cancelled_by_hard_lock"):
            //     keeps cloudBytesSent == 0L AND fails closed to UNMEASURED (NEVER measured_zero!) because rawPostLockDelta > 0L!
            simulatedUidTx += 640L
            try {
                client.recordNetworkOutcome(
                    NetworkSocketOutcome(
                        purpose = "mesh_drain_on_lock",
                        url = "https://192.168.1.42:8443/api/mesh/decide",
                        method = "POST",
                        txBytes = 640L,
                        rxBytes = 0L,
                        blocked = true,
                        blockReason = "cancelled_by_hard_lock",
                        hardLocked = true,
                        estimatedHeaderTxBytes = 240L,
                        measuredBodyTxBytes = 400L,
                        txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_ESTIMATED_HEADERS_MEASURED_BODY
                    )
                )
            } catch (_: PrivacyLedgerOutcomeException) {
                // Expected policy rejection in SovereignDeviceOnly mode
            }
            assertEquals(640L, client.currentKnownLanAndLoopbackTxBytes())
            val afterDrainingLan = client.recordOsTrafficStatsWitness(airGapHardLock = true)
            assertEquals("Draining private-LAN TX must NEVER be written into cloudBytesSent", 0L, afterDrainingLan.cloudBytesSent)
            assertEquals(null, client.currentPostLockUidTxDelta())
            assertEquals(null, client.postLockUidTxDeltaFor(simulatedUidTx))
            assertEquals(
                "P0 #3: non-zero raw post-lock delta explained by subtraction MUST fail closed to UNMEASURED, never measured_zero",
                PrivacyLedger.OS_SOCKET_POSTURE_UNMEASURED,
                afterDrainingLan.osSocketPosture
            )
            assertFalse(afterDrainingLan.cloudBytesMeasured)

            // (d) Unexplained non-LAN / non-loopback UID TX delta (+2_048L) under airGapHardLock = true STILL advances cloudBytesSent & degrades fail-closed!
            simulatedUidTx += 2_048L
            val afterUnexplainedEgress = client.recordOsTrafficStatsWitness(airGapHardLock = true)
            assertEquals(2_048L, afterUnexplainedEgress.cloudBytesSent)
            assertEquals(2_048L, client.currentPostLockUidTxDelta())
            assertEquals(2_048L, client.postLockUidTxDeltaFor(simulatedUidTx))
            assertEquals(PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_CLOUD_NON_ZERO, afterUnexplainedEgress.osSocketPosture)
            assertFalse(afterUnexplainedEgress.cloudBytesMeasured)
            assertTrue(afterUnexplainedEgress.ledgerDegraded)
            assertTrue(afterUnexplainedEgress.isFailClosedBlocked)
        }
    }

    // ========================================================================
    // Helpers: Host-JNI / JVM Temporary Client, Deterministic Desktop Vectors & TLS Server
    // ========================================================================

    private fun isStrictCiOrHostJniMode(): Boolean {
        val configuredHostDir = System.getProperty(SelfwareCoreJni.HOST_JNI_DIR_PROPERTY)?.trim()?.takeIf { it.isNotEmpty() }
            ?: System.getenv(SelfwareCoreJni.HOST_JNI_DIR_ENV)?.trim()?.takeIf { it.isNotEmpty() }
        val inCi = System.getenv("CI")?.trim()?.equals("true", ignoreCase = true) == true ||
            System.getenv("GITHUB_ACTIONS")?.trim()?.equals("true", ignoreCase = true) == true
        return configuredHostDir != null || SelfwareCoreJni.isHostJniRequired() || inCi
    }

    private inline fun runHostJniOrIntentionalLocalJvmSkip(label: String, block: () -> Unit) {
        if (isStrictCiOrHostJniMode()) {
            assertTrue(
                "Host-JNI native library MUST be loaded in CI / strict Host-JNI mode for $label (loadError=${SelfwareCoreJni.loadError})",
                SelfwareCoreJni.isLoaded
            )
            block()
        } else if (SelfwareCoreJni.isLoaded) {
            block()
        } else {
            println("[INTENTIONAL_LOCAL_JVM_ONLY_SKIP] Skipping $label because Host-JNI is unconfigured in local pure-JVM mode")
        }
    }

    private fun <T> withTemporarySubstrateClient(
        privacyMode: PrivacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY,
        block: (client: SelfwareSubstrateClient, vaultDir: File) -> T
    ): T {
        val configuredHostDir = System.getProperty(SelfwareCoreJni.HOST_JNI_DIR_PROPERTY)?.trim()?.takeIf { it.isNotEmpty() }
            ?: System.getenv(SelfwareCoreJni.HOST_JNI_DIR_ENV)?.trim()?.takeIf { it.isNotEmpty() }
        if (configuredHostDir != null && !SelfwareCoreJni.isLoaded) {
            assertTrue(
                "Configured -D${SelfwareCoreJni.HOST_JNI_DIR_PROPERTY}=$configuredHostDir failed to load Host-JNI libraries",
                SelfwareCoreJni.tryLoadFromDirectory(File(configuredHostDir))
            )
        }
        if (isStrictCiOrHostJniMode()) {
            assertTrue(
                "Host-JNI native library MUST be loaded in CI / strict Host-JNI mode (loadError=${SelfwareCoreJni.loadError})",
                SelfwareCoreJni.isLoaded
            )
        }

        val root = Files.createTempDirectory("sw_v0923_test").toFile()
        val modelsDir = File(root, "models").apply { mkdirs() }
        val vaultDir = File(root, "no_backup/vault").apply { mkdirs() }
        val backend = newInMemoryKeystoreBackend()

        return try {
            SelfwareSubstrateClient.openForHostJniOrJvmTest(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreBackend = backend,
                privacyMode = privacyMode
            ).use { client ->
                block(client, vaultDir)
            }
        } finally {
            root.deleteRecursively()
        }
    }

    private fun <T> withTemporaryJvmFallbackTwinClient(
        privacyMode: PrivacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY,
        block: (twin: SelfwareSubstrateClient) -> T
    ): T {
        val root = Files.createTempDirectory("sw_v0923_jvm_twin").toFile()
        val modelsDir = File(root, "models").apply { mkdirs() }
        val vaultDir = File(root, "no_backup/vault").apply { mkdirs() }
        val backend = newInMemoryKeystoreBackend()
        return try {
            SelfwareSubstrateClient.openJvmFallbackTwinForTest(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreBackend = backend,
                privacyMode = privacyMode
            ).use { twin ->
                block(twin)
            }
        } finally {
            root.deleteRecursively()
        }
    }

    private fun newInMemoryKeystoreBackend(): SubstrateKeystoreBackend {
        val keyBytes = ByteArray(32).also { SecureRandom().nextBytes(it) }
        var keyDeleted = false
        return object : SubstrateKeystoreBackend {
            override fun loadOrCreateVaultKey32(): StrongBoxKeystoreManager.KeyProvisionResult {
                if (keyDeleted) {
                    SecureRandom().nextBytes(keyBytes)
                    keyDeleted = false
                }
                return StrongBoxKeystoreManager.KeyProvisionResult(
                    key32 = keyBytes.copyOf(),
                    securityLevel = KeystoreSecurityLevel.STRONGBOX
                )
            }

            override fun deleteVaultKey(): Boolean {
                keyBytes.fill(0)
                keyDeleted = true
                return true
            }

            override fun deleteSocialByoToken(): Boolean = true

            override fun deleteAllHardwareKeysDetailed(): StrongBoxKeystoreManager.KeystoreWipeVerificationReport {
                keyBytes.fill(0)
                keyDeleted = true
                return StrongBoxKeystoreManager.KeystoreWipeVerificationReport(
                    ok = keyDeleted,
                    keystoreVerifiedEmpty = true,
                    remainingAliases = emptyList(),
                    remainingWrappedFiles = emptyList(),
                    failureReason = null
                )
            }
        }
    }

    private fun assertThrowsSecurityException(
        message: String = "Expected SecurityException",
        block: () -> Unit
    ) {
        try {
            block()
            fail(message)
        } catch (_: SecurityException) {
            // Expected fail-closed SecurityException
        }
    }

    private fun generateP256KeyPair(): KeyPair =
        KeyPairGenerator.getInstance("EC").apply {
            initialize(ECGenParameterSpec("secp256r1"))
        }.generateKeyPair()

    /**
     * Builds the exact RFC 8032 deterministic Desktop conformance vectors matching
     * `build_desktop_mesh_conformance_vectors_v0923()` in `src/evolve/server/device_mesh.rs:27402`.
     */
    private fun buildDeterministicDesktopConformanceVectorsV0923(): JSONObject {
        val desktopSeed = ByteArray(32) { 0x31 }
        val desktopSeedHex = MeshWireValidator.encodeHex(desktopSeed)
        val kp = ed25519KeyPairFromSeed(desktopSeed)
        val desktopPkBytes = extractRawEd25519PublicKey32(kp.public)
        val desktopPkHex = MeshWireValidator.encodeHex(desktopPkBytes)
        val desktopFpHex = MeshWireValidator.sha256Hex(desktopPkBytes)
        val hubId = "hub_${desktopFpHex.substring(0, 32)}"
        val deviceId = "iphone-16-pro"

        val createdAtMs = 1_766_000_000_000L
        val requestTimestampMs = 1_766_000_010_000L
        val referenceNowMs = 1_766_000_020_000L
        val commitTimestampMs = 1_766_000_025_000L
        val expiresAtMs = 2_000_000_000_000L

        val payloadWsSha = MeshWireValidator.sha256Hex(
            """{"path":"src/lib.rs","replacement":"pub fn ok() {}"}""".toByteArray(StandardCharsets.UTF_8)
        )
        val nonceWs = "a1b2c3d4e5f60718293a4b5c6d7e8f90"
        val diffPreview = "@@ -1 +1 @@\n-pub fn old() {}\n+pub fn ok() {}"

        val cardTx = MeshWireValidator.buildApprovalCardTranscriptV2(
            hubId = hubId,
            approvalId = "appr_golden_ws_01",
            toolName = "file_edit",
            riskLabel = "[writes workspace]",
            summary = "Edit src/lib.rs",
            diffOrPreview = diffPreview,
            payloadSha256 = payloadWsSha,
            biometricChallengeNonce = nonceWs,
            createdAtMs = createdAtMs,
            expiresAtMs = expiresAtMs,
            toctouMode = "workspace_files",
            previewSandbox = false
        )
        val cardTxSha = MeshWireValidator.sha256Hex(cardTx.toByteArray(StandardCharsets.UTF_8))
        val cardSigHex = signEd25519Hex(kp.private, cardTx)
        val approvalCardV1 = JSONObject().apply {
            put("approval_id", "appr_golden_ws_01")
            put("tool_name", "file_edit")
            put("risk_label", "[writes workspace]")
            put("summary", "Edit src/lib.rs")
            put("diff_or_preview", diffPreview)
            put("payload_sha256", payloadWsSha)
            put("toctou_mode", "workspace_files")
            put("biometric_challenge_nonce", nonceWs)
            put("created_at_ms", createdAtMs)
            put("expires_at_ms", expiresAtMs)
            put("preview_sandbox", false)
            put("status", "pending")
            put("hub_id", hubId)
            put("desktop_public_key_hex", desktopPkHex)
            put("card_transcript_sha256", cardTxSha)
            put("canonical_transcript", cardTx)
            put("desktop_signature_hex", cardSigHex)
        }

        val cardsDigestSha256 = MeshWireValidator.computeApprovalCardsDigestSha256(listOf(cardTxSha))
        val listTx = MeshWireValidator.buildPollApprovalsListTranscriptV1(
            hubId = hubId,
            deviceId = deviceId,
            requestTimestampMs = requestTimestampMs,
            cardsDigestSha256 = cardsDigestSha256
        )
        val listTxSha = MeshWireValidator.sha256Hex(listTx.toByteArray(StandardCharsets.UTF_8))
        val listSigHex = signEd25519Hex(kp.private, listTx)
        val approvalsListV1 = JSONObject().apply {
            put("approvals", JSONArray().put(JSONObject(approvalCardV1.toString())))
            put("count", 1)
            put("cloud_bytes_sent", 0)
            put("hub_id", hubId)
            put("device_id", deviceId)
            put("request_timestamp_ms", requestTimestampMs)
            put("cards_digest_sha256", cardsDigestSha256)
            put("desktop_public_key_hex", desktopPkHex)
            put("approvals_transcript_sha256", listTxSha)
            put("canonical_transcript", listTx)
            put("desktop_signature_hex", listSigHex)
        }

        fun buildSignedAckVector(
            approvalId: String,
            decision: String,
            payloadSha: String,
            nonce: String,
            mode: String,
            wsOk: Boolean,
            clOk: Boolean,
            commitMs: Long,
            previewSandbox: Boolean = false
        ): JSONObject {
            val ackTx = MeshWireValidator.buildApprovalDecideAckTranscriptV2(
                hubId = hubId,
                approvalId = approvalId,
                deviceId = deviceId,
                decision = decision,
                payloadSha256 = payloadSha,
                biometricChallengeNonce = nonce,
                serverCommitTimestampMs = commitMs,
                previewSandbox = previewSandbox
            )
            val ackTxSha = MeshWireValidator.sha256Hex(ackTx.toByteArray(StandardCharsets.UTF_8))
            val ackSigHex = signEd25519Hex(kp.private, ackTx)
            val toctouTx = MeshWireValidator.buildApprovalDecideAckToctouTranscriptV2(
                hubId = hubId,
                approvalId = approvalId,
                deviceId = deviceId,
                decision = decision,
                payloadSha256 = payloadSha,
                biometricChallengeNonce = nonce,
                toctouMode = mode,
                toctouVerified = true,
                workspaceToctouVerified = wsOk,
                closureToctouVerified = clOk,
                biometricVerified = true,
                hardwareAttestationVerified = true,
                serverCommitTimestampMs = commitMs,
                previewSandbox = previewSandbox
            )
            val toctouSigHex = signEd25519Hex(kp.private, toctouTx)
            return JSONObject().apply {
                put("status", "decided")
                put("idempotent_replay", false)
                put("approval_id", approvalId)
                put("decision", decision)
                put("permission_answer", decision)
                put("payload_sha256", payloadSha)
                put("toctou_mode", mode)
                put("toctou_verified", true)
                put("workspace_toctou_verified", wsOk)
                put("closure_toctou_verified", clOk)
                put("biometric_key_signature_valid", true)
                put("hardware_attestation_verified", true)
                put("biometric_verified", true)
                put("biometric_challenge_nonce", nonce)
                put("decided_by_device_id", deviceId)
                put("biometric_modality", "face_id")
                put("client_timestamp_ms", commitMs - 500L)
                put("server_commit_timestamp_ms", commitMs)
                put("decided_at_ms", commitMs)
                put("preview_sandbox", previewSandbox)
                put("cloud_bytes_sent", 0)
                put("hub_id", hubId)
                put("desktop_public_key_hex", desktopPkHex)
                put("ack_transcript_sha256", ackTxSha)
                put("canonical_ack_transcript", ackTx)
                put("canonical_toctou_transcript", toctouTx)
                put("desktop_signature_hex", ackSigHex)
                put("desktop_toctou_signature_hex", toctouSigHex)
            }
        }

        val decideAckOnceWorkspace = buildSignedAckVector(
            approvalId = "appr_golden_ws_01",
            decision = "once",
            payloadSha = payloadWsSha,
            nonce = nonceWs,
            mode = "workspace_files",
            wsOk = true,
            clOk = false,
            commitMs = commitTimestampMs
        )
        val payloadClosureSha = MeshWireValidator.sha256Hex(
            """{"command":"cargo test --lib"}""".toByteArray(StandardCharsets.UTF_8)
        )
        val decideAckOnceClosure = buildSignedAckVector(
            approvalId = "appr_golden_closure_02",
            decision = "once",
            payloadSha = payloadClosureSha,
            nonce = "00112233445566778899aabbccddeeff",
            mode = "closure",
            wsOk = false,
            clOk = true,
            commitMs = commitTimestampMs + 1_000L
        )
        val payloadDenySha = MeshWireValidator.sha256Hex(
            """{"command":"rm -rf target/tmp"}""".toByteArray(StandardCharsets.UTF_8)
        )
        val decideAckDeny = buildSignedAckVector(
            approvalId = "appr_golden_deny_03",
            decision = "deny",
            payloadSha = payloadDenySha,
            nonce = "ffeeddccbbaa99887766554433221100",
            mode = "workspace_files",
            wsOk = true,
            clOk = false,
            commitMs = commitTimestampMs + 2_000L
        )

        val unattestedToctouTx = MeshWireValidator.buildApprovalDecideAckToctouTranscriptV2(
            hubId = hubId,
            approvalId = "appr_golden_ws_01",
            deviceId = deviceId,
            decision = "once",
            payloadSha256 = payloadWsSha,
            biometricChallengeNonce = nonceWs,
            toctouMode = "workspace_files",
            toctouVerified = true,
            workspaceToctouVerified = true,
            closureToctouVerified = false,
            biometricVerified = true,
            hardwareAttestationVerified = false,
            serverCommitTimestampMs = commitTimestampMs,
            previewSandbox = false
        )
        val tamperedHw = JSONObject(decideAckOnceWorkspace.toString()).apply {
            put("desktop_toctou_signature_hex", signEd25519Hex(kp.private, unattestedToctouTx))
        }
        val strippedToctou = JSONObject(decideAckOnceWorkspace.toString()).apply {
            remove("desktop_toctou_signature_hex")
        }
        val invalidGitTreeMode = JSONObject(decideAckOnceWorkspace.toString()).apply {
            put("toctou_mode", "git_tree_sha256")
        }
        val strippedPollSig = JSONObject(approvalsListV1.toString()).apply {
            put("desktop_signature_hex", "")
        }

        return JSONObject().apply {
            put("version", "0.9.23")
            put("desktop_seed_hex", desktopSeedHex)
            put("desktop_public_key_hex", desktopPkHex)
            put("desktop_fingerprint_hex", desktopFpHex)
            put("hub_id", hubId)
            put("device_id", deviceId)
            put("reference_now_ms", referenceNowMs)
            put("approval_card_v1", approvalCardV1)
            put("approvals_list_v1", approvalsListV1)
            put("decide_ack_once_workspace", decideAckOnceWorkspace)
            put("decide_ack_once_closure", decideAckOnceClosure)
            put("decide_ack_deny", decideAckDeny)
            put(
                "negative_cases",
                JSONObject().apply {
                    put("tampered_hardware_attestation_verified", tamperedHw)
                    put("stripped_toctou_signature", strippedToctou)
                    put("invalid_toctou_mode_git_tree_sha256", invalidGitTreeMode)
                    put("stripped_poll_envelope_signature", strippedPollSig)
                }
            )
        }
    }

    private fun ed25519KeyPairFromSeed(seed32: ByteArray): KeyPair {
        require(seed32.size == 32)
        // RFC 8410 PKCS#8 prefix for 32-byte Ed25519 private seed
        val pkcs8Prefix = byteArrayOf(
            0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06,
            0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20
        )
        val kf = KeyFactory.getInstance("Ed25519")
        val priv = kf.generatePrivate(PKCS8EncodedKeySpec(pkcs8Prefix + seed32))
        // Derive matching 32-byte Ed25519 public key via SunEC EdECPrivateKey -> or sign/extract via KeyPairGenerator?
        // In JDK 17, SunEC EdECPrivateKey does not directly expose public point, so compute RFC 8032 public key A = [s]B
        // using SHA-512 clamping on Curve25519/Ed25519, OR check if KeyFactory supports it:
        val pub32 = deriveEd25519PublicKeyFromSeedRfc8032(seed32)
        val x509Prefix = byteArrayOf(
            0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65,
            0x70, 0x03, 0x21, 0x00
        )
        val pub = kf.generatePublic(java.security.spec.X509EncodedKeySpec(x509Prefix + pub32))
        return KeyPair(pub, priv)
    }

    private fun extractRawEd25519PublicKey32(pub: PublicKey): ByteArray {
        val spki = pub.encoded
        return spki.copyOfRange(spki.size - 32, spki.size)
    }

    /** Pure RFC 8032 §5.1.5 Ed25519 public key derivation from a 32-byte secret seed using BigInteger mod 2^255-19. */
    private fun deriveEd25519PublicKeyFromSeedRfc8032(seed32: ByteArray): ByteArray {
        val h = java.security.MessageDigest.getInstance("SHA-512").digest(seed32)
        h[0] = (h[0].toInt() and 248).toByte()
        h[31] = ((h[31].toInt() and 127) or 64).toByte()
        val scalarLe = ByteArray(32) { i -> h[31 - i] }
        val s = java.math.BigInteger(1, scalarLe)

        val p = java.math.BigInteger.TWO.pow(255).subtract(java.math.BigInteger.valueOf(19))
        val d = java.math.BigInteger.valueOf(-121665).multiply(
            java.math.BigInteger.valueOf(121666).modInverse(p)
        ).mod(p)
        val by = java.math.BigInteger.valueOf(4).multiply(
            java.math.BigInteger.valueOf(5).modInverse(p)
        ).mod(p)
        val bx = recoverEd25519X(by, false, p, d)

        data class ExtPoint(
            val x: java.math.BigInteger,
            val y: java.math.BigInteger,
            val z: java.math.BigInteger,
            val t: java.math.BigInteger
        )

        fun add(p1: ExtPoint, p2: ExtPoint): ExtPoint {
            val a = p1.y.subtract(p1.x).multiply(p2.y.subtract(p2.x)).mod(p)
            val b = p1.y.add(p1.x).multiply(p2.y.add(p2.x)).mod(p)
            val c = p1.t.multiply(java.math.BigInteger.TWO).multiply(d).mod(p).multiply(p2.t).mod(p)
            val dd = p1.z.multiply(java.math.BigInteger.TWO).multiply(p2.z).mod(p)
            val e = b.subtract(a).mod(p)
            val f = dd.subtract(c).mod(p)
            val g = dd.add(c).mod(p)
            val hh = b.add(a).mod(p)
            return ExtPoint(
                x = e.multiply(f).mod(p),
                y = g.multiply(hh).mod(p),
                z = f.multiply(g).mod(p),
                t = e.multiply(hh).mod(p)
            )
        }

        var result = ExtPoint(
            java.math.BigInteger.ZERO,
            java.math.BigInteger.ONE,
            java.math.BigInteger.ONE,
            java.math.BigInteger.ZERO
        )
        var base = ExtPoint(bx, by, java.math.BigInteger.ONE, bx.multiply(by).mod(p))
        var k = s
        while (k.signum() > 0) {
            if (k.testBit(0)) {
                result = add(result, base)
            }
            base = add(base, base)
            k = k.shiftRight(1)
        }

        val zInv = result.z.modInverse(p)
        val x = result.x.multiply(zInv).mod(p)
        val y = result.y.multiply(zInv).mod(p)
        val yBytesBe = y.toByteArray()
        val out = ByteArray(32)
        for (i in yBytesBe.indices) {
            val srcIdx = yBytesBe.size - 1 - i
            if (i < 32) {
                out[i] = yBytesBe[srcIdx]
            }
        }
        if (x.testBit(0)) {
            out[31] = (out[31].toInt() or 0x80).toByte()
        }
        return out
    }

    private fun recoverEd25519X(
        y: java.math.BigInteger,
        signBit: Boolean,
        p: java.math.BigInteger,
        d: java.math.BigInteger
    ): java.math.BigInteger {
        val y2 = y.multiply(y).mod(p)
        val u = y2.subtract(java.math.BigInteger.ONE).mod(p)
        val v = d.multiply(y2).add(java.math.BigInteger.ONE).mod(p)
        val x2 = u.multiply(v.modInverse(p)).mod(p)
        var x = x2.modPow(p.add(java.math.BigInteger.valueOf(3)).divide(java.math.BigInteger.valueOf(8)), p)
        if (x.multiply(x).subtract(x2).mod(p).signum() != 0) {
            val sqrtM1 = java.math.BigInteger.TWO.modPow(
                p.subtract(java.math.BigInteger.ONE).divide(java.math.BigInteger.valueOf(4)),
                p
            )
            x = x.multiply(sqrtM1).mod(p)
        }
        if (x.testBit(0) != signBit) {
            x = p.subtract(x)
        }
        return x
    }

    private fun signEd25519Hex(privateKey: PrivateKey, messageUtf8: String): String {
        val sig = Signature.getInstance("Ed25519").run {
            initSign(privateKey)
            update(messageUtf8.toByteArray(StandardCharsets.UTF_8))
            sign()
        }
        return MeshWireValidator.encodeHex(sig)
    }

    private data class SelfSignedTlsIdentity(
        val keyPair: KeyPair,
        val certificate: X509Certificate,
        val sslContext: SSLContext
    )

    private fun generateSelfSignedTlsServerIdentity(cn: String): SelfSignedTlsIdentity {
        val kp = generateP256KeyPair()
        val now = System.currentTimeMillis()
        val certDer = buildSelfSignedX509Der(
            cn = cn,
            keyPair = kp,
            notBefore = Date(now - 3_600_000L),
            notAfter = Date(now + 86_400_000L)
        )
        val cert = CertificateFactory.getInstance("X.509")
            .generateCertificate(ByteArrayInputStream(certDer)) as X509Certificate
        val password = "sw_tls_test_pw".toCharArray()
        val ks = KeyStore.getInstance("PKCS12").apply {
            load(null, password)
            setKeyEntry("desktop", kp.private, password, arrayOf(cert))
        }
        val kmf = KeyManagerFactory.getInstance(KeyManagerFactory.getDefaultAlgorithm()).apply {
            init(ks, password)
        }
        val ctx = SSLContext.getInstance("TLS").apply {
            init(kmf.keyManagers, null, SecureRandom())
        }
        return SelfSignedTlsIdentity(keyPair = kp, certificate = cert, sslContext = ctx)
    }

    private fun buildSelfSignedX509Der(
        cn: String,
        keyPair: KeyPair,
        notBefore: Date,
        notAfter: Date
    ): ByteArray {
        val oidEcdsaSha256 = byteArrayOf(0x2A, 0x86.toByte(), 0x48, 0xCE.toByte(), 0x3D, 0x04, 0x03, 0x02)
        val oidCommonName = byteArrayOf(0x55, 0x04, 0x03)
        val sigAlgId = derSeq(derTlv(0x06, oidEcdsaSha256))
        val dn = derSeq(
            derTlv(
                0x31,
                derSeq(
                    derTlv(0x06, oidCommonName),
                    derTlv(0x0C, cn.toByteArray(StandardCharsets.UTF_8))
                )
            )
        )
        val fmt = SimpleDateFormat("yyyyMMddHHmmss'Z'", Locale.US).apply {
            timeZone = TimeZone.getTimeZone("UTC")
        }
        val validity = derSeq(
            derTlv(0x18, fmt.format(notBefore).toByteArray(StandardCharsets.US_ASCII)),
            derTlv(0x18, fmt.format(notAfter).toByteArray(StandardCharsets.US_ASCII))
        )
        val serialBytes = java.math.BigInteger.valueOf(System.nanoTime() and 0x7FFF_FFFF_FFFF_FFFFL).toByteArray()
        val tbs = derSeq(
            derTlv(0xA0, derTlv(0x02, byteArrayOf(0x02))),
            derTlv(0x02, serialBytes),
            sigAlgId,
            dn,
            validity,
            dn,
            keyPair.public.encoded
        )
        val sig = Signature.getInstance("SHA256withECDSA").run {
            initSign(keyPair.private)
            update(tbs)
            sign()
        }
        val bitString = ByteArray(1 + sig.size).also {
            it[0] = 0x00
            System.arraycopy(sig, 0, it, 1, sig.size)
        }
        return derSeq(tbs, sigAlgId, derTlv(0x03, bitString))
    }

    private fun derSeq(vararg items: ByteArray): ByteArray {
        val out = ByteArrayOutputStream()
        items.forEach { out.write(it) }
        return derTlv(0x30, out.toByteArray())
    }

    private fun derTlv(tag: Int, body: ByteArray): ByteArray {
        val out = ByteArrayOutputStream()
        out.write(tag)
        val len = body.size
        when {
            len < 128 -> out.write(len)
            len < 256 -> {
                out.write(0x81)
                out.write(len)
            }
            else -> {
                out.write(0x82)
                out.write((len shr 8) and 0xFF)
                out.write(len and 0xFF)
            }
        }
        out.write(body)
        return out.toByteArray()
    }

    private data class SimpleHttpReq(
        val method: String,
        val path: String,
        val headers: Map<String, String>,
        val bodyUtf8: String
    )

    private class LoopbackPlainHttpServer(
        private val handler: (SimpleHttpReq) -> Pair<Int, String>
    ) : Closeable {
        private val serverSocket = ServerSocket(0, 16, InetAddress.getByName("127.0.0.1"))
        private val pool = Executors.newCachedThreadPool()
        private val running = AtomicBoolean(true)
        val port: Int = serverSocket.localPort

        init {
            pool.submit {
                while (running.get() && !serverSocket.isClosed) {
                    val sock = runCatching { serverSocket.accept() }.getOrNull() ?: break
                    pool.submit {
                        sock.use { client ->
                            client.soTimeout = 5_000
                            serveHttp11Connection(client.getInputStream(), client.getOutputStream(), handler)
                        }
                    }
                }
            }
        }

        override fun close() {
            running.set(false)
            runCatching { serverSocket.close() }
            pool.shutdownNow()
        }
    }

    private class LoopbackTlsHttpServer(
        sslContext: SSLContext,
        private val handler: (SimpleHttpReq) -> Pair<Int, String>
    ) : Closeable {
        private val serverSocket = (sslContext.serverSocketFactory.createServerSocket(
            0,
            16,
            InetAddress.getByName("127.0.0.1")
        ) as SSLServerSocket).apply {
            val modern = supportedProtocols.filter { it == "TLSv1.3" || it == "TLSv1.2" }.toTypedArray()
            if (modern.isNotEmpty()) {
                enabledProtocols = modern
            }
        }
        private val pool = Executors.newCachedThreadPool()
        private val running = AtomicBoolean(true)
        val port: Int = serverSocket.localPort

        init {
            pool.submit {
                while (running.get() && !serverSocket.isClosed) {
                    val sock = runCatching { serverSocket.accept() }.getOrNull() ?: break
                    pool.submit {
                        runCatching {
                            sock.use { client ->
                                client.soTimeout = 5_000
                                serveHttp11Connection(client.getInputStream(), client.getOutputStream(), handler)
                            }
                        }
                    }
                }
            }
        }

        override fun close() {
            running.set(false)
            runCatching { serverSocket.close() }
            pool.shutdownNow()
        }
    }

    private fun locateAndroidFile(relativeFromAndroidRoot: String): File? {
        var dir: File? = File(System.getProperty("user.dir") ?: ".").canonicalFile
        repeat(8) {
            val current = dir ?: return@repeat
            val direct = File(current, relativeFromAndroidRoot)
            if (direct.exists()) return direct
            val fromRepo = File(current, "mobile/android/SelfwareSubstrate/$relativeFromAndroidRoot")
            if (fromRepo.exists()) return fromRepo
            dir = current.parentFile
        }
        return null
    }

    private fun locateRepoRootFile(relativeFromRepoRoot: String): File? {
        var dir: File? = File(System.getProperty("user.dir") ?: ".").canonicalFile
        repeat(8) {
            val current = dir ?: return@repeat
            val candidate = File(current, relativeFromRepoRoot)
            if (candidate.exists()) return candidate
            dir = current.parentFile
        }
        return null
    }

    companion object {
        private fun readHttpLine(ins: InputStream): String? {
            val buf = ByteArrayOutputStream()
            while (true) {
                val b = ins.read()
                if (b < 0) {
                    return if (buf.size() == 0) null else String(buf.toByteArray(), StandardCharsets.US_ASCII)
                }
                if (b == '\n'.code) break
                if (b != '\r'.code) {
                    buf.write(b)
                }
            }
            return String(buf.toByteArray(), StandardCharsets.US_ASCII)
        }

        private fun serveHttp11Connection(
            ins: InputStream,
            outs: java.io.OutputStream,
            handler: (SimpleHttpReq) -> Pair<Int, String>
        ) {
            val reqLine = readHttpLine(ins) ?: return
            val parts = reqLine.split(' ')
            if (parts.size < 2) return
            val method = parts[0].trim().uppercase(Locale.US)
            val path = parts[1].trim()
            val headers = LinkedHashMap<String, String>()
            while (true) {
                val line = readHttpLine(ins) ?: break
                if (line.isEmpty()) break
                val colon = line.indexOf(':')
                if (colon > 0) {
                    headers[line.substring(0, colon).trim().lowercase(Locale.US)] =
                        line.substring(colon + 1).trim()
                }
            }
            val contentLength = headers["content-length"]?.toIntOrNull()?.coerceAtLeast(0) ?: 0
            val bodyBytes = ByteArray(contentLength)
            var offset = 0
            while (offset < contentLength) {
                val n = ins.read(bodyBytes, offset, contentLength - offset)
                if (n <= 0) break
                offset += n
            }
            val bodyUtf8 = String(bodyBytes, 0, offset, StandardCharsets.UTF_8)
            val (statusCode, respBodyUtf8) = handler(
                SimpleHttpReq(method = method, path = path, headers = headers, bodyUtf8 = bodyUtf8)
            )
            val respBytes = respBodyUtf8.toByteArray(StandardCharsets.UTF_8)
            val statusText = when (statusCode) {
                200 -> "OK"
                404 -> "Not Found"
                else -> "Error"
            }
            val headerBlock = buildString {
                append("HTTP/1.1 $statusCode $statusText\r\n")
                append("Content-Type: application/json; charset=utf-8\r\n")
                append("Content-Length: ${respBytes.size}\r\n")
                append("Connection: close\r\n\r\n")
            }
            outs.write(headerBlock.toByteArray(StandardCharsets.US_ASCII))
            outs.write(respBytes)
            outs.flush()
        }
    }

    @Test
    fun y2RecordOsTrafficStatsWitnessRejectsMainThreadCallsAndOnboardingQuestRunsOnDispatchersIo() {
        val simulatedMainThread = Thread.currentThread()
        var cumulativeUidTx = 18_432L
        val inspector = OsSocketTrafficStatsInspector {
            OsSocketWitnessSnapshot(uidTxBytes = cumulativeUidTx, uidRxBytes = 4_096L)
        }

        withTemporarySubstrateClient(
            privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY
        ) { client, vaultDir ->
            client.osSocketInspector = inspector
            val modelsDir = File(vaultDir.parentFile ?: vaultDir, "models-y2").apply { mkdirs() }
            assertEquals(18_432L, client.engageAirGapHardLockBaseline())

            SelfwareCoreJni.withWitnessMainThreadDetector({ Thread.currentThread() === simulatedMainThread }) {
                // 1. Direct synchronous witness call on the Android UI main thread MUST fail loudly (ANR guard Y2)
                try {
                    client.recordOsTrafficStatsWitness(airGapHardLock = true)
                    fail("recordOsTrafficStatsWitness on main UI thread must throw IllegalStateException (Y2)")
                } catch (expected: IllegalStateException) {
                    assertTrue(expected.message.orEmpty().contains("ANR guard (Y2)"))
                }

                // 2. Synchronous UI helpers MUST NOT swallow the Y2 main-thread guard inside runCatching
                try {
                    design.selfware.substrate.ui.FirstBreathEvidenceEvaluator.verifyLiveStepEvidence(
                        step = design.selfware.substrate.ui.FirstBreathOnboardingStep.SEAL_YOUR_BUBBLE,
                        client = client,
                        airGapHardLock = true,
                        ledgerMeasuredFromCore = true
                    )
                    fail("verifyLiveStepEvidence on main UI thread must propagate Y2 ANR guard")
                } catch (expected: IllegalStateException) {
                    assertTrue(expected.message.orEmpty().contains("ANR guard (Y2)"))
                }

                try {
                    MainActivity.verifyOnboardingQuestHonest(
                        kind = design.selfware.substrate.ui.UnlockQuestKind.SEAL_FIRST_CLOUD_BUBBLE,
                        client = client,
                        modelsDir = modelsDir,
                        airGapHardLock = true,
                        ledgerMeasuredFromCore = true,
                        uidTxBytes = cumulativeUidTx
                    )
                    fail("verifyOnboardingQuestHonest on main UI thread must propagate Y2 ANR guard")
                } catch (expected: IllegalStateException) {
                    assertTrue(expected.message.orEmpty().contains("ANR guard (Y2)"))
                }

                try {
                    design.selfware.substrate.ui.SovereignModelDoctorReport.probeFromLiveJniRuntime(
                        priorReport = design.selfware.substrate.ui.SovereignModelDoctorReport.functionGemma270mV5_1,
                        client = client,
                        airGapHardLock = true,
                        modelsDir = modelsDir,
                        uidTxBytesProvider = { cumulativeUidTx }
                    )
                    fail("probeFromLiveJniRuntime on main UI thread must propagate Y2 ANR guard")
                } catch (expected: IllegalStateException) {
                    assertTrue(expected.message.orEmpty().contains("ANR guard (Y2)"))
                }

                // 3. Off-main Dispatchers.IO onboarding step & quest verifiers execute strictly on a worker thread
                val observedStepThread = java.util.concurrent.atomic.AtomicReference<Thread?>(null)
                val observedQuestThread = java.util.concurrent.atomic.AtomicReference<Thread?>(null)

                val stepReceipt = kotlinx.coroutines.runBlocking {
                    design.selfware.substrate.ui.FirstBreathEvidenceEvaluator.verifyLiveStepEvidenceAsync(
                        step = design.selfware.substrate.ui.FirstBreathOnboardingStep.SEAL_YOUR_BUBBLE,
                        client = client,
                        airGapHardLock = true,
                        ledgerMeasuredFromCore = true,
                        ioDispatcher = kotlinx.coroutines.Dispatchers.IO
                    ).also {
                        // Also capture exact worker thread executing witness on Dispatchers.IO
                        kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) {
                            observedStepThread.set(Thread.currentThread())
                            val witnessed = client.recordOsTrafficStatsWitness(airGapHardLock = true)
                            assertEquals(PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_ZERO, witnessed.osSocketPosture)
                            assertEquals(0L, witnessed.cloudBytesSent)
                            assertTrue(witnessed.cloudBytesMeasured)
                        }
                    }
                }
                assertTrue("Expected SEAL_YOUR_BUBBLE verified off-main: $stepReceipt", stepReceipt.verified)
                assertNotNull(observedStepThread.get())
                assertTrue(
                    "Witness must execute on a non-main Dispatchers.IO worker thread",
                    observedStepThread.get() !== simulatedMainThread
                )

                val questVerified = kotlinx.coroutines.runBlocking {
                    kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) {
                        observedQuestThread.set(Thread.currentThread())
                        MainActivity.verifyOnboardingQuestHonestAsync(
                            kind = design.selfware.substrate.ui.UnlockQuestKind.SEAL_FIRST_CLOUD_BUBBLE,
                            client = client,
                            modelsDir = modelsDir,
                            airGapHardLock = true,
                            ledgerMeasuredFromCore = true,
                            uidTxBytes = cumulativeUidTx,
                            ioDispatcher = kotlinx.coroutines.Dispatchers.IO
                        )
                    }
                }
                assertTrue("Expected SEAL_FIRST_CLOUD_BUBBLE verified off-main", questVerified)
                assertNotNull(observedQuestThread.get())
                assertTrue(
                    "Quest verifier must execute on a non-main Dispatchers.IO worker thread",
                    observedQuestThread.get() !== simulatedMainThread
                )

                // V3: Single witness write per quest-apply tap — evaluating quest receipt (including multi-read
                // UNLOCK_FULL_SILICON_RUNTIME and SEAL_FIRST_CLOUD_BUBBLE) must invoke recordOsTrafficStatsWitness at most once!
                val witnessInspectorCalls = java.util.concurrent.atomic.AtomicInteger(0)
                val countingSource = kotlinx.coroutines.runBlocking {
                    kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) {
                        design.selfware.substrate.ui.OnboardingRuntimeEvidenceSource.fromClient(
                            client = client,
                            airGapHardLock = true,
                            ledgerMeasuredFromCore = true,
                            modelsDir = modelsDir,
                            uidTxBytesProvider = {
                                witnessInspectorCalls.incrementAndGet()
                                cumulativeUidTx
                            }
                        )!!
                    }
                }
                kotlinx.coroutines.runBlocking {
                    kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) {
                        val firstRead = countingSource.readPrivacyLedger()
                        val secondRead = countingSource.readPrivacyLedger()
                        assertNotNull(firstRead)
                        assertEquals(firstRead, secondRead)
                    }
                }
                assertEquals(
                    "V3: OnboardingRuntimeEvidenceSource must memoize readPrivacyLedger() to 1 witness write per tap",
                    1,
                    witnessInspectorCalls.get()
                )

                val evaluateCalls = java.util.concurrent.atomic.AtomicInteger(0)
                val originalInspector = client.osSocketInspector
                client.osSocketInspector = OsSocketTrafficStatsInspector {
                    evaluateCalls.incrementAndGet()
                    OsSocketWitnessSnapshot(uidTxBytes = cumulativeUidTx, uidRxBytes = 0L)
                }
                try {
                    val receipt = kotlinx.coroutines.runBlocking {
                        kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) {
                            MainActivity.evaluateOnboardingQuestHonest(
                                kind = design.selfware.substrate.ui.UnlockQuestKind.SEAL_FIRST_CLOUD_BUBBLE,
                                client = client,
                                modelsDir = modelsDir,
                                airGapHardLock = true,
                                ledgerMeasuredFromCore = true,
                                uidTxBytes = cumulativeUidTx
                            )
                        }
                    }
                    assertTrue("Expected SEAL_FIRST_CLOUD_BUBBLE receipt verified", receipt.verified)
                    // Note: evaluateOnboardingQuestHonest passes uidTxBytesProvider, so witness runs exactly once via inspector override (0 osSocketInspector calls)
                    assertEquals(0, evaluateCalls.get())

                    val siliconCalls = java.util.concurrent.atomic.AtomicInteger(0)
                    val siliconSource = kotlinx.coroutines.runBlocking {
                        kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) {
                            val src = design.selfware.substrate.ui.OnboardingRuntimeEvidenceSource.fromClient(
                                client = client,
                                airGapHardLock = true,
                                ledgerMeasuredFromCore = true,
                                modelsDir = modelsDir,
                                uidTxBytesProvider = {
                                    siliconCalls.incrementAndGet()
                                    cumulativeUidTx
                                }
                            )!!
                            val r = design.selfware.substrate.ui.QuestEvidenceEvaluator.evaluateQuestEvidence(
                                design.selfware.substrate.ui.UnlockQuestKind.UNLOCK_FULL_SILICON_RUNTIME,
                                src
                            )
                            src.readPrivacyLedger()
                            r
                        }
                    }
                    assertNotNull(siliconSource)
                    assertEquals(
                        "V3: UNLOCK_FULL_SILICON_RUNTIME evaluate + follow-up readPrivacyLedger must execute 1 witness write",
                        1,
                        siliconCalls.get()
                    )
                } finally {
                    client.osSocketInspector = originalInspector
                }

                // P2 #4: engageAirGapHardLockBaseline on main UI thread MUST also fail loudly
                try {
                    client.engageAirGapHardLockBaseline()
                    fail("engageAirGapHardLockBaseline on main UI thread must throw IllegalStateException (P2 #4)")
                } catch (expected: IllegalStateException) {
                    assertTrue(expected.message.orEmpty().contains("ANR guard"))
                }
            }
        }
    }

    @Test
    fun p0_2_releaseBuildGuardRejectsSyntheticBiometricRootSeedingFailClosed() {
        // Wave-27B B8: Verify zero caller-settable `isDebugBuild: Boolean` override parameter exists on
        // `enforceDebugOnlyTestEnrollmentGuard`, `enrollHardwareBiometricIntentKey`, or `seedTrustedP256RootInSwmvVault`,
        // AND verify `enrollHardwareBiometricIntentKey` never returns `"strongbox"` or `"secure_enclave"` provenance!
        val enrollGuardMethods = SelfwareSubstrateClient.Companion::class.java.declaredMethods
            .filter { it.name.startsWith("enforceDebugOnlyTestEnrollmentGuard") && !it.isSynthetic && !it.name.contains("\$default") }
        assertTrue("Expected enforceDebugOnlyTestEnrollmentGuard on Companion", enrollGuardMethods.isNotEmpty())
        for (m in enrollGuardMethods) {
            assertEquals(1, m.parameterTypes.size)
            assertFalse(
                "enforceDebugOnlyTestEnrollmentGuard must not accept any Boolean isDebugBuild override",
                m.parameterTypes.any { it == Boolean::class.javaPrimitiveType || it == Boolean::class.javaObjectType }
            )
        }

        val enrollMethods = SelfwareSubstrateClient::class.java.declaredMethods
            .filter { it.name.startsWith("enrollHardwareBiometricIntentKey") && !it.isSynthetic && !it.name.contains("\$default") }
        assertTrue("Expected enrollHardwareBiometricIntentKey on SelfwareSubstrateClient", enrollMethods.isNotEmpty())
        for (m in enrollMethods) {
            assertEquals(
                "Wave-27B B8: enrollHardwareBiometricIntentKey must take strictly 5 parameters with zero Boolean isDebugBuild override",
                5,
                m.parameterTypes.size
            )
            assertFalse(
                "enrollHardwareBiometricIntentKey must not accept any Boolean isDebugBuild override",
                m.parameterTypes.any { it == Boolean::class.javaPrimitiveType || it == Boolean::class.javaObjectType }
            )
        }

        val seedMethods = SelfwareSubstrateClient::class.java.declaredMethods
            .filter { it.name.startsWith("seedTrustedP256RootInSwmvVault") && !it.isSynthetic && !it.name.contains("\$default") }
        assertTrue("Expected seedTrustedP256RootInSwmvVault on SelfwareSubstrateClient", seedMethods.isNotEmpty())
        for (m in seedMethods) {
            assertEquals(3, m.parameterTypes.size)
            assertFalse(
                "seedTrustedP256RootInSwmvVault must not accept any Boolean isDebugBuild override",
                m.parameterTypes.any { it == Boolean::class.javaPrimitiveType || it == Boolean::class.javaObjectType }
            )
        }

        val kpg = KeyPairGenerator.getInstance("EC").apply {
            initialize(ECGenParameterSpec("secp256r1"))
        }
        val bioKp = kpg.generateKeyPair()
        val rootKp = kpg.generateKeyPair()
        val bioPubHex = StrongBoxKeystoreManager.encodeEcPublicKeyUncompressedHex(
            bioKp.public as java.security.interfaces.ECPublicKey
        )

        withTemporarySubstrateClient(privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY) { client, _ ->
            val resp = client.enrollHardwareBiometricIntentKey(
                deviceId = "debug-enrolled-root-device",
                platform = "android",
                biometricPubkeyUncompressedHex = bioPubHex,
                attestationRootKeyPair = rootKp,
                provenance = HonestKeystoreKeyProvenance.STRONGBOX_HARDWARE
            )
            assertTrue(resp.optBoolean("ok", false))
            assertEquals("enrolled_p256_root", resp.optString("key_provenance"))
            assertEquals("enrolled_p256_root", resp.optString("honest_key_provenance"))
        }
    }

    @Test
    fun p1_5_panicCaughtAndMutexPoisonedBooleanFlagsPreserveDetailAcrossBridgeParsers() {
        val panicDetail = "slice index 9 out of range for length 4"
        val panicJson = JSONObject()
            .put("ok", false)
            .put("panic_caught", true)
            .put("error", "ffi_panic_caught")
            .put("detail", panicDetail)
            .toString()

        val poisonDetail = "RwLock poisoned during vault journal flush"
        val poisonJson = JSONObject()
            .put("ok", false)
            .put("mutex_poisoned", true)
            .put("error", "mutex_poisoned")
            .put("detail", poisonDetail)
            .toString()

        val panicParsers: List<Pair<String, (String) -> Any?>> = listOf(
            "SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned" to { raw ->
                SelfwareJsonParser.throwIfNativePanicOrMutexPoisoned(raw)
            },
            "SelfwareJsonParser.parseMicroAppBundle" to { raw ->
                SelfwareJsonParser.parseMicroAppBundle(raw)
            },
            "StrictPrivacySnapshotParser.parseFailClosed" to { raw ->
                design.selfware.substrate.bridge.StrictPrivacySnapshotParser.parseFailClosed(raw)
            },
            "HealthJsonParser.parseCapabilityReport" to { raw ->
                design.selfware.substrate.bridge.HealthJsonParser.parseCapabilityReport(raw)
            },
            "WorkspaceAndCompatibilityJsonParser.parseWorkspaceListReport" to { raw ->
                design.selfware.substrate.bridge.WorkspaceAndCompatibilityJsonParser.parseWorkspaceListReport(raw)
            },
            "V44SubstrateJsonParser.parsePqDeviceIdentityPublic" to { raw ->
                design.selfware.substrate.bridge.V44SubstrateJsonParser.parsePqDeviceIdentityPublic(raw)
            }
        )

        for ((name, parser) in panicParsers) {
            try {
                parser(panicJson)
                fail("Expected NativeFfiPanicException from $name")
            } catch (err: NativeFfiPanicException) {
                assertEquals("Expected detail preserved in $name", panicDetail, err.detail)
                assertTrue("Expected message to contain detail in $name: ${err.message}", err.message.orEmpty().contains(panicDetail))
            }

            try {
                parser(poisonJson)
                fail("Expected NativeMutexPoisonedException from $name")
            } catch (err: NativeMutexPoisonedException) {
                assertEquals("Expected detail preserved in $name", poisonDetail, err.detail)
                assertTrue("Expected message to contain detail in $name: ${err.message}", err.message.orEmpty().contains(poisonDetail))
            }
        }
    }

    @Test
    fun u2_u3_u4_txOnlyWitnessMarksRxUnmeasuredNoCompositionBinderJniReadsAndDowngradesLogged() {
        // 1. U2: TX-only witness snapshot marks RX unmeasured (-1L, rxMeasured=false, rxSampled=false),
        // never implying RX=0, while full inspectors returning negative RX still fail closed.
        val txOnlyZero = OsSocketWitnessSnapshot.txOnly(0L)
        assertEquals(0L, txOnlyZero.uidTxBytes)
        assertEquals(OsSocketWitnessSnapshot.UNMEASURED_BYTES, txOnlyZero.uidRxBytes)
        assertFalse("TX-only witness must never claim rxMeasured=true", txOnlyZero.rxMeasured)
        assertFalse("TX-only witness must record rxSampled=false", txOnlyZero.rxSampled)
        assertTrue("TX-only witness with non-negative TX must remain a valid TX witness", txOnlyZero.isValidTxWitness)

        val txOnlyNegative = OsSocketWitnessSnapshot.txOnly(-1L)
        assertFalse("Negative TX in txOnly must fail closed", txOnlyNegative.isValidTxWitness)

        val fullUnsupportedRx = OsSocketWitnessSnapshot(uidTxBytes = 0L, uidRxBytes = -1L)
        assertFalse("Full TX+RX snapshot with negative RX must fail closed", fullUnsupportedRx.isValidTxWitness)

        // 2. U3: Source/composition guard — MainActivity, HealthDiagnosticsScreen, and PrivacyLedgerScreen
        // must contain zero synchronous main-thread TrafficStats or JNI privacyLedger() calls in composition/remember{}.
        val repoRootCandidates = listOf(
            java.io.File("src/main/java/design/selfware/substrate"),
            java.io.File("app/src/main/java/design/selfware/substrate"),
            java.io.File("mobile/android/SelfwareSubstrate/app/src/main/java/design/selfware/substrate")
        )
        val srcRoot = repoRootCandidates.firstOrNull { it.isDirectory }
        assertNotNull("Expected Android main source directory to exist for U3 composition check", srcRoot)
        val mainActivitySrc = java.io.File(srcRoot!!, "MainActivity.kt").readText()
        assertFalse(
            "U3: MainActivity.kt must not call TrafficStats.getUidTxBytes directly in composition",
            mainActivitySrc.contains("TrafficStats.getUidTxBytes")
        )
        assertFalse(
            "N2: MainActivity.kt must not silently swallow inspectUidTrafficStats failures via getOrDefault without WitnessDiagnosticLogger",
            Regex("""inspectUidTrafficStats\(\)\.uidTxBytes\s*\}\s*\.getOrDefault""").containsMatchIn(mainActivitySrc)
        )
        val healthScreenSrc = java.io.File(srcRoot, "ui/HealthDiagnosticsScreen.kt").readText()
        assertFalse(
            "U3: HealthDiagnosticsScreen.kt must not execute synchronous client.privacyLedger() inside remember{}",
            Regex("""var\s+witnessedHealthLedger\s+by\s+remember[\s\S]{0,240}privacyLedger\(\)""").containsMatchIn(healthScreenSrc)
        )
        assertFalse(
            "U3: HealthDiagnosticsScreen.kt must not execute synchronous inspectUidTx inside remember{}",
            Regex("""var\s+uidTxBytes\s+by\s+remember[^\n]*inspectUidTx""").containsMatchIn(healthScreenSrc)
        )
        val privacyLedgerScreenSrc = java.io.File(srcRoot, "ui/PrivacyLedgerScreen.kt").readText()
        assertFalse(
            "U3: PrivacyLedgerScreen.kt must not execute synchronous inspectUidTrafficStats inside remember{}",
            Regex("""remember\s*\([^)]*\)\s*\{\s*\(client\?\.osSocketInspector""").containsMatchIn(privacyLedgerScreenSrc)
        )

        // 3. U2 + U4: Runtime verification that evaluateOnboardingQuestHonest with uidTxBytes=null uses full
        // osSocketInspector off-main, custom TX-only providers never fabricate uidRxBytes=0L, and witness failures
        // record structured diagnostics in WitnessDiagnosticLogger while failing closed to UNMEASURED.
        design.selfware.substrate.bridge.WitnessDiagnosticLogger.clearForTest()
        withTemporarySubstrateClient(
            privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY
        ) { client, vaultDir ->
            val modelsDir = java.io.File(vaultDir.parentFile, "models-u2u4").apply { mkdirs() }
            try {
                var fullInspectorInvocations = 0
                client.osSocketInspector = OsSocketTrafficStatsInspector {
                    fullInspectorInvocations += 1
                    OsSocketWitnessSnapshot(uidTxBytes = 4_096L, uidRxBytes = 2_048L)
                }
                kotlinx.coroutines.runBlocking {
                    kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) {
                        client.engageAirGapHardLockBaseline()
                        val anchored = client.recordOsTrafficStatsWitness(airGapHardLock = true)
                        assertEquals(PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_ZERO, anchored.osSocketPosture)

                        // Production MainActivity path (`uidTxBytes = null`) invokes full osSocketInspector (both TX & RX)
                        val beforeFullCalls = fullInspectorInvocations
                        val prodQuest = MainActivity.evaluateOnboardingQuestHonest(
                            kind = design.selfware.substrate.ui.UnlockQuestKind.SEAL_FIRST_CLOUD_BUBBLE,
                            client = client,
                            modelsDir = modelsDir,
                            airGapHardLock = true,
                            ledgerMeasuredFromCore = true,
                            uidTxBytes = null
                        )
                        assertTrue("Expected production quest evaluation to verify via full inspector", prodQuest.verified)
                        assertTrue("Expected full osSocketInspector invoked when uidTxBytes=null", fullInspectorInvocations > beforeFullCalls)

                        // Custom TX-only provider works cleanly with txOnly (RX unmeasured) and logs downgrade when provider throws
                        design.selfware.substrate.bridge.WitnessDiagnosticLogger.clearForTest()
                        val throwingSource = design.selfware.substrate.ui.OnboardingRuntimeEvidenceSource.fromClient(
                            client = client,
                            airGapHardLock = true,
                            ledgerMeasuredFromCore = true,
                            modelsDir = modelsDir,
                            uidTxBytesProvider = { throw IllegalStateException("simulated_tx_provider_io_fault") }
                        )!!
                        val downgradedLedger = throwingSource.readPrivacyLedger()
                        assertNotNull(downgradedLedger)
                        assertFalse(
                            "Throwing TX provider must downgrade witness fail-closed to unmeasured",
                            downgradedLedger!!.cloudBytesMeasured
                        )
                        val eventsAfterOnboarding = design.selfware.substrate.bridge.WitnessDiagnosticLogger.recentEvents()
                        assertTrue(
                            "U4: Expected OnboardingRuntimeEvidenceSource witness downgrade logged, got $eventsAfterOnboarding",
                            eventsAfterOnboarding.any {
                                it.site == "OnboardingRuntimeEvidenceSource.uidTxBytesProvider" &&
                                    it.detail.contains("simulated_tx_provider_io_fault")
                            }
                        )

                        // Throwing osSocketInspector in EndpointEnablementEvaluator.scanEndpointsAsync logs downgrade & stays unmeasured
                        design.selfware.substrate.bridge.WitnessDiagnosticLogger.clearForTest()
                        client.osSocketInspector = OsSocketTrafficStatsInspector {
                            throw SecurityException("simulated_binder_permission_denied")
                        }
                        val initialStudio = design.selfware.substrate.ui.EndpointEnablementStudioState(
                            airGapHardLock = true
                        )
                        val scannedStudio = design.selfware.substrate.ui.EndpointEnablementEvaluator.scanEndpointsAsync(
                            current = initialStudio,
                            client = client,
                            endpointProber = { null }
                        )
                        assertFalse("Throwing witness during scanEndpointsAsync must stay unmeasured", scannedStudio.hasMeasuredZeroEgressReceipt)
                        val studioEvents = design.selfware.substrate.bridge.WitnessDiagnosticLogger.recentEvents()
                        assertTrue(
                            "U4: Expected inspector downgrade logged during scanEndpointsAsync, got $studioEvents",
                            studioEvents.any {
                                it.site == "SelfwareSubstrateClient.recordOsTrafficStatsWitness.inspect" &&
                                    it.detail.contains("simulated_binder_permission_denied")
                            }
                        )

                        // Also exercise SovereignModelDoctorReport throwing uidTxBytesProvider downgrade log
                        val doctorRep = design.selfware.substrate.ui.SovereignModelDoctorReport.probeFromLiveJniRuntime(
                            priorReport = design.selfware.substrate.ui.SovereignModelDoctorReport.functionGemma270mV5_1,
                            client = client,
                            airGapHardLock = true,
                            modelsDir = modelsDir,
                            uidTxBytesProvider = { throw IllegalStateException("simulated_doctor_tx_fault") }
                        )
                        assertNotNull(doctorRep)
                        val doctorEvents = design.selfware.substrate.bridge.WitnessDiagnosticLogger.recentEvents()
                        assertTrue(
                            "U4: Expected SovereignModelHealthKit witness downgrade logged, got $doctorEvents",
                            doctorEvents.any {
                                it.site == "SovereignModelHealthKit.uidTxBytesProvider" &&
                                    it.detail.contains("simulated_doctor_tx_fault")
                            }
                        )

                        // N2: FirstBreathEvidenceEvaluator SEAL_YOUR_BUBBLE logs both unmeasured witness outcomes and JNI witness exceptions
                        design.selfware.substrate.bridge.WitnessDiagnosticLogger.clearForTest()
                        val unmeasuredFirstBreath = design.selfware.substrate.ui.FirstBreathEvidenceEvaluator.verifyLiveStepEvidence(
                            step = design.selfware.substrate.ui.FirstBreathOnboardingStep.SEAL_YOUR_BUBBLE,
                            client = client,
                            airGapHardLock = true,
                            ledgerMeasuredFromCore = true
                        )
                        assertFalse("Throwing inspector must fail FirstBreath SEAL_YOUR_BUBBLE closed", unmeasuredFirstBreath.verified)
                        val firstBreathUnmeasuredEvents = design.selfware.substrate.bridge.WitnessDiagnosticLogger.recentEvents()
                        assertTrue(
                            "N2: Expected FirstBreathEvidenceEvaluator.sealYourBubble.unmeasured logged, got $firstBreathUnmeasuredEvents",
                            firstBreathUnmeasuredEvents.any {
                                it.site == "FirstBreathEvidenceEvaluator.sealYourBubble.unmeasured"
                            }
                        )

                        design.selfware.substrate.bridge.WitnessDiagnosticLogger.clearForTest()
                        client.close()
                        val closedFirstBreath = design.selfware.substrate.ui.FirstBreathEvidenceEvaluator.verifyLiveStepEvidence(
                            step = design.selfware.substrate.ui.FirstBreathOnboardingStep.SEAL_YOUR_BUBBLE,
                            client = client,
                            airGapHardLock = true,
                            ledgerMeasuredFromCore = true
                        )
                        assertFalse("Closed client must fail FirstBreath SEAL_YOUR_BUBBLE closed", closedFirstBreath.verified)
                        val firstBreathCatchEvents = design.selfware.substrate.bridge.WitnessDiagnosticLogger.recentEvents()
                        assertTrue(
                            "N2: Expected FirstBreathEvidenceEvaluator.sealYourBubble.recordWitness logged on exception, got $firstBreathCatchEvents",
                            firstBreathCatchEvents.any {
                                it.site == "FirstBreathEvidenceEvaluator.sealYourBubble.recordWitness"
                            }
                        )
                    }
                }
            } finally {
                modelsDir.deleteRecursively()
            }
        }
    }

    @Test
    fun h3_witnessDiagnosticLoggerTagsEngageBaselineClientBirthAndDefaultUidTxProvider() {
        // 1. H3 Item 1: engageAirGapHardLockBaseline throwing inspector logs
        //    "SelfwareSubstrateClient.engageAirGapHardLockBaseline.inspect" (not misattributed to recordOsTrafficStatsWitness)
        withTemporarySubstrateClient(privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY) { client, _ ->
            kotlinx.coroutines.runBlocking {
                kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) {
                    design.selfware.substrate.bridge.WitnessDiagnosticLogger.clearForTest()
                    val baseline = client.engageAirGapHardLockBaseline(
                        inspector = OsSocketTrafficStatsInspector {
                            throw IllegalStateException("simulated_engage_baseline_fault")
                        }
                    )
                    assertEquals(OsSocketWitnessSnapshot.UNSUPPORTED_BYTES, baseline)
                    val engageEvents = design.selfware.substrate.bridge.WitnessDiagnosticLogger.recentEvents()
                    assertTrue(
                        "H3: Expected engageAirGapHardLockBaseline.inspect downgrade logged, got $engageEvents",
                        engageEvents.any {
                            it.site == "SelfwareSubstrateClient.engageAirGapHardLockBaseline.inspect" &&
                                it.detail.contains("simulated_engage_baseline_fault")
                        }
                    )
                    assertFalse(
                        "H3: engageAirGapHardLockBaseline must not misattribute site to recordOsTrafficStatsWitness.inspect",
                        engageEvents.any { it.site == "SelfwareSubstrateClient.recordOsTrafficStatsWitness.inspect" }
                    )
                }
            }
        }

        // 2. H3 Item 2: Client-birth tryAnchorInitialBaselineAtClientBirth throwing inspector logs
        //    "SelfwareSubstrateClient.tryAnchorInitialBaselineAtClientBirth.inspect" and fails closed to unanchored
        val birthRoot = Files.createTempDirectory("sw_h3_birth_test").toFile()
        try {
            val modelsDir = File(birthRoot, "models").apply { mkdirs() }
            val vaultDir = File(birthRoot, "no_backup/vault").apply { mkdirs() }
            design.selfware.substrate.bridge.WitnessDiagnosticLogger.clearForTest()
            SelfwareSubstrateClient.openWithCustomInspectorForTest(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreBackend = newInMemoryKeystoreBackend(),
                osSocketInspector = OsSocketTrafficStatsInspector {
                    throw SecurityException("simulated_client_birth_traffic_stats_fault")
                },
                privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY
            ).use { client ->
                assertEquals(
                    "Client-birth throwing inspector must leave baseline unanchored (null)",
                    null,
                    client.postLockUidTxDeltaFor(0L)
                )
            }
            val birthEvents = design.selfware.substrate.bridge.WitnessDiagnosticLogger.recentEvents()
            assertTrue(
                "H3: Expected tryAnchorInitialBaselineAtClientBirth.inspect downgrade logged, got $birthEvents",
                birthEvents.any {
                    it.site == "SelfwareSubstrateClient.tryAnchorInitialBaselineAtClientBirth.inspect" &&
                        it.detail.contains("simulated_client_birth_traffic_stats_fault")
                }
            )
        } finally {
            birthRoot.deleteRecursively()
        }

        // 3. H3 Item 3: SovereignModelDoctorReport.defaultUidTxBytesProvider() in JVM stub logs
        //    "SovereignModelHealthKit.defaultUidTxBytesProvider" and fails closed to -1L
        design.selfware.substrate.bridge.WitnessDiagnosticLogger.clearForTest()
        val stubUidTx = design.selfware.substrate.ui.SovereignModelDoctorReport.defaultUidTxBytesProvider()
        assertEquals(-1L, stubUidTx)
        val providerEvents = design.selfware.substrate.bridge.WitnessDiagnosticLogger.recentEvents()
        assertTrue(
            "H3: Expected SovereignModelHealthKit.defaultUidTxBytesProvider downgrade logged in JVM stub, got $providerEvents",
            providerEvents.any {
                it.site == "SovereignModelHealthKit.defaultUidTxBytesProvider"
            }
        )
    }

    @Test
    fun track3EndToEndLoopbackAllFiveMeshRoutesWithRealHostJniSigningAndFg270mFallback() {
        val desktopSeed = ByteArray(32) { 0x47 }
        val desktopEdKp = ed25519KeyPairFromSeed(desktopSeed)
        val desktopPkRaw = desktopEdKp.public.encoded.let { it.copyOfRange(it.size - 32, it.size) }
        val desktopPkHex = MeshWireValidator.encodeHex(desktopPkRaw)
        val desktopFpHex = MeshWireValidator.sha256Hex(desktopPkRaw)
        val hubId = "hub_track3_e2e_01"
        val deviceId = "android-track3-e2e"
        val refNowMs = System.currentTimeMillis()

        val bioEcKp = TestAndroidKeyAttestationChainBuilder.newP256KeyPair()
        val bioEcPub = bioEcKp.public as ECPublicKey
        val bioUncompressedHex = StrongBoxKeystoreManager.encodeEcPublicKeyUncompressedHex(bioEcPub)
        val bioSpkiHex = MeshWireValidator.encodeHex(bioEcPub.encoded)

        val pairedDevicePkHexRef = AtomicReference<String?>(null)
        val simulateCloudUpstreamBlocked = AtomicBoolean(false)

        val server = LoopbackPlainHttpServer { req ->
            when {
                req.path == "/api/mesh/pair" && req.method == "POST" -> {
                    val reqObj = JSONObject(req.bodyUtf8)
                    val devPk = reqObj.optString("device_public_key_hex", reqObj.optString("public_key_hex", ""))
                    pairedDevicePkHexRef.set(devPk)
                    val ts = reqObj.getLong("timestamp_ms")
                    val pairTx = MeshWireValidator.buildPairedAckTranscript(
                        deviceId = reqObj.getString("device_id"),
                        devicePublicKeyHex = devPk,
                        timestampMs = ts
                    )
                    val ack = JSONObject().apply {
                        put("status", "paired")
                        put("hub_id", hubId)
                        put("device_id", reqObj.getString("device_id"))
                        put("desktop_public_key_hex", desktopPkHex)
                        put("desktop_fingerprint_hex", desktopFpHex)
                        put("desktop_signature_hex", signEd25519Hex(desktopEdKp.private, pairTx))
                        put("biometric_hardware_attested", true)
                        put("cloud_bytes_sent", 0)
                    }
                    200 to ack.toString()
                }
                req.path == "/api/mesh/health" && req.method == "GET" -> {
                    val ts = refNowMs
                    val healthTx = MeshWireValidator.buildMeshHealthTranscript(hubId, true, null, ts)
                    val body = JSONObject().apply {
                        put("ok", true)
                        put("hub_id", hubId)
                        put("tls_pinned", true)
                        put("desktop_public_key_hex", desktopPkHex)
                        put("timestamp_ms", ts)
                        put("desktop_signature_hex", signEd25519Hex(desktopEdKp.private, healthTx))
                        put("cloud_bytes_sent", 0)
                    }
                    200 to body.toString()
                }
                req.path == "/api/mesh/offload" && req.method == "POST" -> {
                    if (simulateCloudUpstreamBlocked.get()) {
                        503 to JSONObject().apply {
                            put("error", "cloud_upstream_blocked")
                            put("cloud_bytes_sent", 0)
                            put("detail", "Desktop blocked non-sovereign cloud upstream")
                        }.toString()
                    } else {
                        val reqObj = JSONObject(req.bodyUtf8)
                        val reqId = reqObj.getString("request_id")
                        val prompt = reqObj.getString("prompt")
                        val systemPrompt = reqObj.optString("system_prompt", "").takeIf { it.isNotEmpty() }
                        val ts = reqObj.getLong("timestamp_ms")
                        val devPkHex = pairedDevicePkHexRef.get().orEmpty()
                        val promptSha = MeshWireValidator.computeOffloadPromptSha256(systemPrompt, prompt)
                        val reqTx = MeshWireValidator.buildOffloadTranscript(deviceId, reqId, ts, promptSha)
                        val pkBytes = MeshWireValidator.decodeHexOrNull(devPkHex, 32)
                        val sigBytes = MeshWireValidator.decodeHexOrNull(reqObj.getString("signature_hex"), 64)
                        val verified = pkBytes != null && sigBytes != null && MeshWireValidator.verifyEd25519Signature(
                            publicKey32 = pkBytes,
                            messageUtf8 = reqTx.toByteArray(StandardCharsets.UTF_8),
                            signature64 = sigBytes
                        )
                        if (!verified) {
                            401 to """{"error":"invalid_device_offload_signature"}"""
                        } else {
                            val reply = "READY: qwen3-32b verified over loopback"
                            val contentSha = MeshWireValidator.sha256Hex(reply.toByteArray(StandardCharsets.UTF_8))
                            val respTx = MeshWireValidator.buildOffloadResponseTranscript(deviceId, reqId, contentSha)
                            200 to JSONObject().apply {
                                put("status", "ok")
                                put("request_id", reqId)
                                put("model", "qwen3-32b-q4")
                                put("content", reply)
                                put("content_sha256", contentSha)
                                put("prompt_tokens", 16)
                                put("completion_tokens", 8)
                                put("privacy_tier", "sovereign_loopback")
                                put("cloud_bytes_sent", 0)
                                put("desktop_signature_hex", signEd25519Hex(desktopEdKp.private, respTx))
                            }.toString()
                        }
                    }
                }
                req.path == "/api/mesh/vault/sync" && req.method == "POST" -> {
                    val reqObj = JSONObject(req.bodyUtf8)
                    val appId = reqObj.getString("app_id")
                    val kind = reqObj.getString("artifact_kind")
                    val ver = reqObj.getLong("version")
                    val blobHex = reqObj.getString("blob_hex")
                    val blobSha = reqObj.getString("blob_sha256")
                    val ts = reqObj.getLong("timestamp_ms")
                    val devPkHex = pairedDevicePkHexRef.get().orEmpty()
                    val reqTx = MeshWireValidator.buildVaultSyncTranscript(deviceId, appId, kind, ver, blobSha, ts)
                    val pkBytes = MeshWireValidator.decodeHexOrNull(devPkHex, 32)
                    val sigBytes = MeshWireValidator.decodeHexOrNull(reqObj.getString("signature_hex"), 64)
                    val verified = pkBytes != null && sigBytes != null && MeshWireValidator.verifyEd25519Signature(
                        publicKey32 = pkBytes,
                        messageUtf8 = reqTx.toByteArray(StandardCharsets.UTF_8),
                        signature64 = sigBytes
                    )
                    if (!verified) {
                        401 to """{"error":"invalid_device_vault_signature"}"""
                    } else {
                        val ackTx = MeshWireValidator.buildVaultSyncAckTranscript(deviceId, appId, kind, ver, blobSha)
                        200 to JSONObject().apply {
                            put("status", "synced")
                            put("device_id", deviceId)
                            put("app_id", appId)
                            put("artifact_kind", kind)
                            put("version", ver)
                            put("state_version", 2)
                            put("stored_bytes", blobHex.length / 2)
                            put("blob_sha256", blobSha)
                            put("cloud_bytes_sent", 0)
                            put("desktop_signature_hex", signEd25519Hex(desktopEdKp.private, ackTx))
                        }.toString()
                    }
                }
                else -> 404 to "{}"
            }
        }

        try {
            runHostJniOrIntentionalLocalJvmSkip("track3EndToEndLoopbackAllFiveMeshRoutesWithRealHostJniSigningAndFg270mFallback") {
                val testRootKp = TestAndroidKeyAttestationChainBuilder.DEFAULT_TEST_ROOT_KEYPAIR
                val testRootSpkiHex = TestAndroidKeyAttestationChainBuilder.defaultTestRootSpkiSha256Hex
                val track3Root = Files.createTempDirectory("sw_track3_e2e").toFile()
                val track3ModelsDir = File(track3Root, "models").apply { mkdirs() }
                val track3VaultDir = File(track3Root, "no_backup/vault").apply { mkdirs() }
                val rawVaultKey = ByteArray(32).also { SecureRandom().nextBytes(it) }
                val track3Entries = mutableMapOf<String, StrongBoxKeystoreManager.HardwareKeystoreEntrySnapshot>()
                val track3ReceiptRef = AtomicReference<StrongBoxKeystoreManager.PersistedBiometricAttestationReceipt?>(null)
                val track3HwProvider = object : StrongBoxKeystoreManager.HardwareBiometricKeystoreProvider {
                    override val trustedAttestationRootSpkiSha256Hex: Set<String> = setOf(testRootSpkiHex)
                    override val isStrongBoxSupported: Boolean = true
                    override fun loadKeyEntryOrNull(alias: String): StrongBoxKeystoreManager.HardwareKeystoreEntrySnapshot? = track3Entries[alias]
                    override fun generateBiometricEcP256Key(alias: String, challengeBytes: ByteArray, useStrongBox: Boolean) {}
                    override fun deleteKeyEntryQuietly(alias: String) { track3Entries.remove(alias) }
                    override fun containsAlias(alias: String): Boolean = track3Entries.containsKey(alias)
                    override fun loadPersistedAttestationReceiptOrNull(): StrongBoxKeystoreManager.PersistedBiometricAttestationReceipt? = track3ReceiptRef.get()
                    override fun savePersistedAttestationReceipt(receipt: StrongBoxKeystoreManager.PersistedBiometricAttestationReceipt) { track3ReceiptRef.set(receipt) }
                    override fun clearPersistedAttestationReceipt() { track3ReceiptRef.set(null) }
                }
                val track3Backend = object : SubstrateKeystoreBackend {
                    override fun loadOrCreateVaultKey32(): StrongBoxKeystoreManager.KeyProvisionResult =
                        StrongBoxKeystoreManager.KeyProvisionResult(
                            key32 = rawVaultKey.copyOf(),
                            strongBoxBacked = true,
                            provenance = StrongBoxKeystoreManager.KeyProvenance.HARDWARE_STRONGBOX,
                            securityLevel = KeystoreSecurityLevel.STRONGBOX
                        )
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
                    override val hardwareBiometricKeystoreProvider: StrongBoxKeystoreManager.HardwareBiometricKeystoreProvider = track3HwProvider
                }
                try {
                SelfwareSubstrateClient.openForHostJniOrJvmTest(
                    modelsDir = track3ModelsDir,
                    vaultDir = track3VaultDir,
                    keystoreBackend = track3Backend,
                    privacyMode = PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING
                ).use { coreClient ->
                // Enroll OEM P-384 Google-attested StrongBox key material into the real Host-JNI Rust vault
                val initialMat = TestAndroidKeyAttestationChainBuilder.buildEnrolledKeyMaterial(
                    leafKeyPair = bioEcKp,
                    deviceId = deviceId,
                    challengeNonceHex = "aa".repeat(32),
                    rootKeyPair = testRootKp
                )
                val enrollResp = coreClient.enrollGoogleAttestedHardwareBiometricKey(initialMat)
                assertTrue("Expected test OEM P-384 biometric key enrolled in Host-JNI vault: $enrollResp", enrollResp.optBoolean("ok", false))
                val hwAttestSigHex = initialMat.biometricEnrollmentSignatureHex

                val baseEndpoint = "http://127.0.0.1:${server.port}"
                val net = AirGapNetworkController(
                    initiallyHardLocked = false,
                    dnsResolver = { host -> arrayOf(InetAddress.getByName(host)) }
                ).also { it.bindCoreBridge(coreClient) }

                var enrolledChain: List<String> = emptyList()
                val bioProvider = object : MeshBiometricHardwareProvider {
                    override suspend fun enrollOrLoadHardwareBiometricKey(
                        deviceId: String,
                        attestationChallenge: ByteArray
                    ): StrongBoxKeystoreManager.MeshBiometricKeyMaterial =
                        enrollOrLoadHardwareBiometricKeyForChallengeNonce(deviceId, "bb".repeat(32))

                    override suspend fun enrollOrLoadHardwareBiometricKeyForChallengeNonce(
                        deviceId: String,
                        challengeNonceHex: String
                    ): StrongBoxKeystoreManager.MeshBiometricKeyMaterial {
                        val mat = TestAndroidKeyAttestationChainBuilder.buildEnrolledKeyMaterial(
                            leafKeyPair = bioEcKp,
                            deviceId = deviceId,
                            challengeNonceHex = challengeNonceHex,
                            rootKeyPair = testRootKp
                        ).copy(attestationCertSignatureHex = hwAttestSigHex)
                        enrolledChain = mat.attestationChainDerBase64
                        return mat
                    }

                    override suspend fun signApprovalAssertion(
                        transcriptUtf8: String,
                        approvalId: String,
                        toolName: String,
                        decision: String
                    ): HardwareBiometricSignedAssertion = HardwareBiometricSignedAssertion(
                        provenance = StrongBoxKeystoreManager.KeyProvenance.HARDWARE_STRONGBOX,
                        biometricModality = "fingerprint_strongbox",
                        p256PublicKeyX963Hex = bioUncompressedHex,
                        p256PublicKeyDerHex = bioSpkiHex,
                        signatureDerHex = TestAndroidKeyAttestationChainBuilder.signTranscriptHex(bioEcKp.private, transcriptUtf8),
                        attestationChainDerBase64 = enrolledChain
                    )
                }

                val meshClient = DeviceMeshHubClient(
                    coreBridge = coreClient,
                    networkController = net,
                    biometricProvider = bioProvider,
                    clockMs = { refNowMs },
                    challengeNonceGenerator = { "bb".repeat(32) },
                    trustedAttestationRootSpkiSha256Hex = setOf(TestAndroidKeyAttestationChainBuilder.defaultTestRootSpkiSha256Hex)
                )
                // Strict LAN Only MUST be the default (allowTailnet == false): permits loopback 127.0.0.1 and blocks Tailscale overlays
                assertFalse("DeviceMeshHubClient.allowTailnet must default to false (Strict LAN mode)", meshClient.allowTailnet)

                val encodedEp = URLEncoder.encode(baseEndpoint, "UTF-8")
                val pairingUri = "selfware://mesh/pair?v=1&ep=$encodedEp&pk=$desktopPkHex&sec=${"22".repeat(32)}&fp=${desktopFpHex.take(32)}"

                runBlocking {
                    // 1. Live TCP pair using real Rust/JVM bridge signing + hardware attestation
                    val paired = meshClient.pairWithDesktop(pairingUri = pairingUri, deviceId = deviceId)
                    assertEquals(baseEndpoint, paired.endpoint)

                    // 2. Live TCP GET /api/mesh/health (verifies desktop Ed25519 signature + freshness + 0 B cloud)
                    val health = meshClient.checkDesktopHealth()
                    assertEquals(hubId, health.hubId)
                    assertEquals(0L, health.cloudBytesSent)

                    // 3. Live TCP POST /api/mesh/offload (verifies REAL Rust FFI Ed25519 request signature on server!)
                    val offloadOk = meshClient.offloadSynthesisToDesktop(
                        prompt = "verify live loopback offload with real Ed25519 signing",
                        localFg270mFallback = { _, _ -> "unused-fallback" }
                    )
                    assertTrue("Expected desktop offload success, got $offloadOk", offloadOk.servedByDesktop)
                    assertFalse(offloadOk.fallbackToLocalFg270m)
                    assertEquals("qwen3-32b-q4", offloadOk.desktopResponse?.model)
                    assertEquals(0L, offloadOk.cloudBytesSent)

                    // 4. Live TCP POST /api/mesh/offload 503 cloud_upstream_blocked -> clean local FG-270M fallback
                    simulateCloudUpstreamBlocked.set(true)
                    val offloadFallback = meshClient.offloadSynthesisToDesktop(
                        prompt = "verify 503 cloud_upstream_blocked fallback",
                        localFg270mFallback = { reason, _ -> "fg270m:${reason.wireValue}" }
                    )
                    assertFalse(offloadFallback.servedByDesktop)
                    assertTrue(offloadFallback.fallbackToLocalFg270m)
                    assertEquals(
                        design.selfware.substrate.bridge.MeshOffloadFallbackReason.CLOUD_UPSTREAM_BLOCKED,
                        offloadFallback.fallbackReason
                    )
                    assertEquals("fg270m:cloud_upstream_blocked", offloadFallback.localFg270mOutput)
                    assertEquals(0L, offloadFallback.cloudBytesSent)

                    // 5. Live TCP POST /api/mesh/vault/sync with SWMV\x01 encrypted blob & REAL Rust FFI Ed25519 signing
                    val swmvBlob = MeshWireValidator.SWMV_V1_HEADER_BYTES + ByteArray(48) { 0x6B }
                    val syncAck = meshClient.syncEncryptedVaultDelta(
                        appId = "notes_vault",
                        artifactKind = "data",
                        version = 5L,
                        encryptedSwmvBlob = swmvBlob
                    )
                    assertEquals("synced", syncAck.status)
                    assertEquals(swmvBlob.size, syncAck.storedBytes)
                    assertEquals(0L, syncAck.cloudBytesSent)

                    // 6. Strict LAN Only default blocks BOTH Tailscale MagicDNS (*.ts.net) and 100.64.0.0/10 CGNAT pairing URIs until opted in
                    for (tailnetEp in listOf("https://mac-studio.tail1234.ts.net:8443", "https://100.64.42.9:8443")) {
                        val tsUri = "selfware://mesh/pair?v=1&ep=${URLEncoder.encode(tailnetEp, "UTF-8")}&pk=$desktopPkHex&sec=${"22".repeat(32)}&fp=${desktopFpHex.take(32)}"
                        val tsPairErr = runCatching {
                            meshClient.pairWithDesktop(pairingUri = tsUri, deviceId = deviceId)
                        }.exceptionOrNull()
                        assertTrue(
                            "Strict LAN default (allowTailnet=false) must block Tailscale pairing for $tailnetEp, got $tsPairErr",
                            tsPairErr != null && tsPairErr.message.orEmpty().contains("Tailscale", ignoreCase = true)
                        )
                    }
                }

                // 7. Real Host-JNI / bridge ledger confirms strictly 0 B cloud egress after all 5 routes
                val finalLedger = coreClient.privacyLedger()
                assertEquals(0L, finalLedger.cloudBytesSent)
                assertTrue("Expected positive LAN byte accounting across loopback routes", finalLedger.lanBytesSent > 0L)
                }
                } finally {
                    track3Root.deleteRecursively()
                }
            }
        } finally {
            server.close()
        }
    }

    @Test
    fun strictLanDefaultBlocksTailnetScanStageAndPairUntilOptedInForMagicDnsAndCgnat() {
        val desktopSeed = ByteArray(32) { 0x45 }
        val desktopEdKp = ed25519KeyPairFromSeed(desktopSeed)
        val desktopPkBytes = deriveEd25519PublicKeyFromSeedRfc8032(desktopSeed)
        val desktopPkHex = MeshWireValidator.encodeHex(desktopPkBytes)
        val desktopFpHex = MeshWireValidator.sha256Hex(desktopPkBytes)
        val devicePkHex = "44".repeat(32)
        val deviceId = "android-tailnet-gate"
        val hubId = "hub_tailnet_opt_in_01"
        val refNowMs = 1_735_500_000_000L
        val tlsPinHex = "c".repeat(64)

        val bioEcKp = TestAndroidKeyAttestationChainBuilder.newP256KeyPair()
        val bioEcPub = bioEcKp.public as ECPublicKey
        val bioUncompressedHex = StrongBoxKeystoreManager.encodeEcPublicKeyUncompressedHex(bioEcPub)
        val bioSpkiHex = MeshWireValidator.encodeHex(bioEcPub.encoded)

        var pairHttpCalls = 0
        val recordedOutcomes = CopyOnWriteArrayList<NetworkSocketOutcome>()

        val bridge = object : MeshCoreBridge {
            override fun cancelOperation(operationId: Long): Int = 1

            override fun pairLanNode(
                pairingUri: String,
                deviceId: String,
                deviceName: String,
                platform: String,
                timestampMs: Long,
                biometricKeyMaterial: StrongBoxKeystoreManager.MeshBiometricKeyMaterial?
            ): MeshPairHandshakeBundle {
                val staged = DeviceMeshHubClient.parseQrPinnedPendingSessionOrThrow(
                    pairingUri = pairingUri,
                    deviceId = deviceId,
                    stagedAtMs = timestampMs,
                    allowTailnet = true
                )
                val body = JSONObject().apply {
                    put("device_id", deviceId)
                    put("device_name", deviceName)
                    put("platform", platform)
                    put("public_key_hex", devicePkHex)
                    put("timestamp_ms", timestampMs)
                }.toString()
                return MeshPairHandshakeBundle(
                    endpoint = staged.endpoint,
                    pairUrl = "${staged.endpoint}/api/mesh/pair",
                    desktopPublicKeyHex = desktopPkHex,
                    desktopFingerprintHex = desktopFpHex,
                    deviceId = deviceId,
                    devicePublicKeyHex = devicePkHex,
                    deviceFingerprintHex = MeshWireValidator.sha256Hex(MeshWireValidator.decodeHexOrNull(devicePkHex, 32)!!),
                    totpCode = "654321",
                    timestampMs = timestampMs,
                    requestBodyJson = body,
                    cloudBytesSent = 0L
                )
            }

            override fun signMeshPollHeaders(
                endpoint: String,
                deviceId: String,
                timestampMs: Long
            ): MeshSignedPollHeaders = MeshSignedPollHeaders(
                deviceId = deviceId,
                timestampMs = timestampMs,
                signatureHex = "55".repeat(64)
            )

            override fun decideRemoteApproval(
                approvalId: String,
                payloadSha256: String,
                decision: String,
                biometricModality: String,
                deviceId: String,
                endpoint: String?,
                timestampMs: Long,
                biometricChallengeNonce: String?,
                keyProvenance: StrongBoxKeystoreManager.KeyProvenance?,
                p256PublicKeyX963Hex: String?,
                p256PublicKeyDerHex: String?,
                p256SignatureDerHex: String?,
                attestationChainDerBase64: List<String>,
                ed25519BiometricPubkeyHex: String?,
                ed25519AssertionSigHex: String?
            ): MeshApprovalDecisionBundle = error("unexpected decideRemoteApproval call")

            override fun recordNetworkOutcome(outcome: NetworkSocketOutcome): PrivacyLedger? {
                recordedOutcomes += outcome
                return null
            }
        }

        val net = AirGapNetworkController(
            initiallyHardLocked = false,
            dnsResolver = { host ->
                when (host.lowercase(Locale.US)) {
                    "mac-studio.tail1234.ts.net", "cgnat-box.local" -> arrayOf(
                        InetAddress.getByAddress(host, byteArrayOf(100, 64, 42, 9))
                    )
                    else -> arrayOf(InetAddress.getByName(host))
                }
            },
            connectionOpener = { targetUrl ->
                object : java.net.HttpURLConnection(targetUrl) {
                    private val reqBuf = java.io.ByteArrayOutputStream()
                    private var respBytes: ByteArray = ByteArray(0)

                    override fun connect() {}
                    override fun disconnect() {}
                    override fun usingProxy(): Boolean = false

                    override fun getOutputStream(): java.io.OutputStream = reqBuf

                    override fun getResponseCode(): Int {
                        if (respBytes.isEmpty()) {
                            pairHttpCalls += 1
                            val reqObj = JSONObject(String(reqBuf.toByteArray(), StandardCharsets.UTF_8))
                            val pairTx = MeshWireValidator.buildPairedAckTranscript(
                                deviceId = reqObj.getString("device_id"),
                                devicePublicKeyHex = reqObj.getString("public_key_hex"),
                                timestampMs = reqObj.getLong("timestamp_ms")
                            )
                            val sigHex = signEd25519Hex(desktopEdKp.private, pairTx)
                            val ack = JSONObject().apply {
                                put("status", "paired")
                                put("hub_id", hubId)
                                put("device_id", reqObj.getString("device_id"))
                                put("desktop_public_key_hex", desktopPkHex)
                                put("desktop_fingerprint_hex", desktopFpHex)
                                put("desktop_signature_hex", sigHex)
                                put("biometric_hardware_attested", true)
                                put("cloud_bytes_sent", 0)
                            }
                            respBytes = ack.toString().toByteArray(StandardCharsets.UTF_8)
                        }
                        return 200
                    }

                    override fun getInputStream(): java.io.InputStream {
                        getResponseCode()
                        return java.io.ByteArrayInputStream(respBytes)
                    }
                }
            }
        ).also { it.bindCoreBridge(bridge) }

        var enrolledChain: List<String> = emptyList()
        val bioProvider = object : MeshBiometricHardwareProvider {
            override suspend fun enrollOrLoadHardwareBiometricKey(
                deviceId: String,
                attestationChallenge: ByteArray
            ): StrongBoxKeystoreManager.MeshBiometricKeyMaterial =
                enrollOrLoadHardwareBiometricKeyForChallengeNonce(deviceId, "cc".repeat(32))

            override suspend fun enrollOrLoadHardwareBiometricKeyForChallengeNonce(
                deviceId: String,
                challengeNonceHex: String
            ): StrongBoxKeystoreManager.MeshBiometricKeyMaterial {
                val mat = TestAndroidKeyAttestationChainBuilder.buildEnrolledKeyMaterial(
                    leafKeyPair = bioEcKp,
                    deviceId = deviceId,
                    challengeNonceHex = challengeNonceHex
                )
                enrolledChain = mat.attestationChainDerBase64
                return mat
            }

            override suspend fun signApprovalAssertion(
                transcriptUtf8: String,
                approvalId: String,
                toolName: String,
                decision: String
            ): HardwareBiometricSignedAssertion = HardwareBiometricSignedAssertion(
                provenance = StrongBoxKeystoreManager.KeyProvenance.HARDWARE_STRONGBOX,
                biometricModality = "fingerprint_strongbox",
                p256PublicKeyX963Hex = bioUncompressedHex,
                p256PublicKeyDerHex = bioSpkiHex,
                signatureDerHex = TestAndroidKeyAttestationChainBuilder.signTranscriptHex(bioEcKp.private, transcriptUtf8),
                attestationChainDerBase64 = enrolledChain
            )
        }

        val meshClient = DeviceMeshHubClient(
            coreBridge = bridge,
            networkController = net,
            biometricProvider = bioProvider,
            clockMs = { refNowMs },
            challengeNonceGenerator = { "cc".repeat(32) },
            trustedAttestationRootSpkiSha256Hex = setOf(TestAndroidKeyAttestationChainBuilder.defaultTestRootSpkiSha256Hex)
        )
        assertFalse("Default DeviceMeshHubClient must have allowTailnet == false", meshClient.allowTailnet)

        val tailnetEndpoints = listOf(
            "https://mac-studio.tail1234.ts.net:8443",
            "https://100.64.42.9:8443",
            "https://[::ffff:100.64.42.9]:8443"
        )
        for (ep in tailnetEndpoints) {
            val uri = "selfware://mesh/pair?v=1&ep=${URLEncoder.encode(ep, "UTF-8")}&pk=$desktopPkHex&sec=${"22".repeat(32)}&fp=${desktopFpHex.take(32)}&tls_fp=$tlsPinHex"

            // (a) Default QR scan, parse, stage, and pair MUST all fail closed while Control Plane toggle is off (allowTailnet == false)!
            val qrScan = design.selfware.substrate.ui.MeshQrScannerHelper.validatePairingUri(uri)
            assertTrue(
                "Default QR scanner must reject $ep when allowTailnet defaults to false, got $qrScan",
                qrScan is design.selfware.substrate.ui.MeshQrValidationResult.Invalid
            )
            assertTrue(
                runCatching { DeviceMeshHubClient.parseQrPinnedPendingSessionOrThrow(uri, deviceId) }.isFailure
            )
            assertTrue(
                runCatching { SelfwareCoreJni.meshParsePairingUri(uri, refNowMs) }.isFailure
            )
            assertTrue(
                runCatching { meshClient.stageQrPinnedPendingSession(uri, deviceId) }.isFailure
            )
            org.junit.Assert.assertNull("Blocked stageQrPinnedPendingSession must never mutate pendingQrSession", meshClient.pendingQrSession)

            val pairErr = runCatching {
                runBlocking { meshClient.pairWithDesktop(pairingUri = uri, deviceId = deviceId) }
            }.exceptionOrNull()
            assertTrue(
                "Default pairWithDesktop must block $ep in Strict LAN mode, got $pairErr",
                pairErr != null && pairErr.message.orEmpty().contains("Tailscale", ignoreCase = true)
            )
            org.junit.Assert.assertNull(meshClient.activePairedSession)
        }
        // Even a `.local` hostname that DNS-resolves to 100.64.0.0/10 CGNAT must fail closed on pair when allowTailnet == false!
        val rebindCgnatUri =
            "selfware://mesh/pair?v=1&ep=${URLEncoder.encode("https://cgnat-box.local:8443", "UTF-8")}&pk=$desktopPkHex&sec=${"22".repeat(32)}&fp=${desktopFpHex.take(32)}&tls_fp=$tlsPinHex"
        val rebindErr = runCatching {
            runBlocking { meshClient.pairWithDesktop(pairingUri = rebindCgnatUri, deviceId = deviceId) }
        }.exceptionOrNull()
        assertNotNull("Hostname resolving to 100.64.0.0/10 CGNAT must be rejected when allowTailnet == false", rebindErr)
        org.junit.Assert.assertNull(meshClient.activePairedSession)
        assertEquals("Zero HTTP pair requests should open while Strict LAN blocks Tailnet", 0, pairHttpCalls)

        // (b) Explicitly opting in (`meshClient.allowTailnet = true`, matching Control Plane toggle ON) allows both *.ts.net and 100.64.0.0/10 CGNAT!
        meshClient.allowTailnet = true
        for (ep in listOf("https://mac-studio.tail1234.ts.net:8443", "https://100.64.42.9:8443")) {
            val uri = "selfware://mesh/pair?v=1&ep=${URLEncoder.encode(ep, "UTF-8")}&pk=$desktopPkHex&sec=${"22".repeat(32)}&fp=${desktopFpHex.take(32)}&tls_fp=$tlsPinHex"
            val qrScan = design.selfware.substrate.ui.MeshQrScannerHelper.validatePairingUri(uri, allowTailnet = true)
            assertTrue("Opted-in QR scanner must accept $ep, got $qrScan", qrScan is design.selfware.substrate.ui.MeshQrValidationResult.Valid)

            val session = runBlocking {
                meshClient.pairWithDesktop(pairingUri = uri, deviceId = deviceId)
            }
            assertEquals(ep, session.endpoint)
            assertEquals(desktopPkHex, session.desktopPublicKeyHex)
            assertEquals(session, meshClient.activePairedSession)
        }
        assertEquals(2, pairHttpCalls)

        // Turning Control Plane toggle back OFF immediately blocks post-pair polling, decisions, health, offload, and vault sync!
        meshClient.allowTailnet = false
        assertTrue(runCatching { runBlocking { meshClient.pollPendingApprovals() } }.isFailure)
        assertTrue(runCatching { runBlocking { meshClient.checkDesktopHealth() } }.isFailure)
        val dummyCard = MeshRemoteApprovalCard(
            approvalId = "appr_tailnet_01",
            toolName = "shell_exec",
            riskLabel = "medium",
            summary = "Run shell command",
            diffOrPreview = "echo hi",
            payloadSha256 = "a".repeat(64),
            biometricChallengeNonce = "nonce_tailnet_0123456789",
            createdAtMs = refNowMs - 1_000L,
            expiresAtMs = refNowMs + 60_000L,
            desktopSignatureHex = "b".repeat(128)
        )
        val blockedDecision = runBlocking { meshClient.submitTransactionalDecision(dummyCard, "deny") }
        assertFalse(blockedDecision.committed)
        assertEquals("tailnet_opt_in_required", blockedDecision.errorCode)
    }

    @Test
    fun p1_5_6_8_swmvZeroPlaceholderRejectedHonestOffloadBlockedAndClearPairedSessionWipesAllCachedState() {
        // 1. P1 #5: All-zero SWMV\x01 + 32x0x00 placeholder blobs MUST be rejected fail-closed; real non-zero ciphertext passes.
        val zeroPlaceholder37 = MeshWireValidator.SWMV_V1_HEADER_BYTES + ByteArray(32)
        val zeroPlaceholder33 = MeshWireValidator.SWMV_V1_HEADER_BYTES + ByteArray(28)
        assertFalse(
            "All-zero SWMV\\x01 + 32x0x00 placeholder must be rejected fail-closed",
            MeshWireValidator.isValidEncryptedSwmvBlob(zeroPlaceholder37)
        )
        assertFalse(MeshWireValidator.hasValidSwmvV1Envelope(zeroPlaceholder37))
        assertFalse(MeshWireValidator.isValidEncryptedSwmvBlob(zeroPlaceholder33))
        assertFalse(MeshWireValidator.isValidEncryptedSwmvBlob(ByteArray(40) { 0x42 }))
        assertFalse(MeshWireValidator.isValidEncryptedSwmvBlob(MeshWireValidator.SWMV_V1_HEADER_BYTES + ByteArray(16) { 0x42 }))

        val validEncryptedBlob = MeshWireValidator.SWMV_V1_HEADER_BYTES + ByteArray(48) { 0x5A }
        val singleTailNonZeroBlob = MeshWireValidator.SWMV_V1_HEADER_BYTES + ByteArray(31) + byteArrayOf(0x01)
        assertTrue(MeshWireValidator.isValidEncryptedSwmvBlob(validEncryptedBlob))
        assertTrue(MeshWireValidator.hasValidSwmvV1Envelope(validEncryptedBlob))
        assertTrue(MeshWireValidator.isValidEncryptedSwmvBlob(singleTailNonZeroBlob))

        // Build deterministic paired DeviceMeshHubClient to verify P1 #5, P1 #6, and P1 #8 end-to-end on pure JVM.
        val desktopSeed = ByteArray(32) { 0x52 }
        val desktopEdKp = ed25519KeyPairFromSeed(desktopSeed)
        val desktopPkBytes = deriveEd25519PublicKeyFromSeedRfc8032(desktopSeed)
        val desktopPkHex = MeshWireValidator.encodeHex(desktopPkBytes)
        val desktopFpHex = MeshWireValidator.sha256Hex(desktopPkBytes)
        val devicePkHex = "66".repeat(32)
        val deviceId = "android-p1-remediation"
        val hubId = "hub_p1_remediation_01"
        val refNowMs = 1_736_000_000_000L
        val tlsPinHex = "d".repeat(64)
        val endpoint = "https://192.168.1.77:8443"

        val bioEcKp = TestAndroidKeyAttestationChainBuilder.newP256KeyPair()
        val bioEcPub = bioEcKp.public as ECPublicKey
        val bioUncompressedHex = StrongBoxKeystoreManager.encodeEcPublicKeyUncompressedHex(bioEcPub)
        val bioSpkiHex = MeshWireValidator.encodeHex(bioEcPub.encoded)

        var vaultSyncHttpCalls = 0
        var simulateOffload503 = false

        val bridge = object : MeshCoreBridge {
            override fun cancelOperation(operationId: Long): Int = 1

            override fun pairLanNode(
                pairingUri: String,
                deviceId: String,
                deviceName: String,
                platform: String,
                timestampMs: Long,
                biometricKeyMaterial: StrongBoxKeystoreManager.MeshBiometricKeyMaterial?
            ): MeshPairHandshakeBundle {
                val staged = DeviceMeshHubClient.parseQrPinnedPendingSessionOrThrow(
                    pairingUri = pairingUri,
                    deviceId = deviceId,
                    stagedAtMs = timestampMs
                )
                val body = JSONObject().apply {
                    put("device_id", deviceId)
                    put("device_name", deviceName)
                    put("platform", platform)
                    put("public_key_hex", devicePkHex)
                    put("timestamp_ms", timestampMs)
                }.toString()
                return MeshPairHandshakeBundle(
                    endpoint = staged.endpoint,
                    pairUrl = "${staged.endpoint}/api/mesh/pair",
                    desktopPublicKeyHex = desktopPkHex,
                    desktopFingerprintHex = desktopFpHex,
                    deviceId = deviceId,
                    devicePublicKeyHex = devicePkHex,
                    deviceFingerprintHex = MeshWireValidator.sha256Hex(MeshWireValidator.decodeHexOrNull(devicePkHex, 32)!!),
                    totpCode = "123456",
                    timestampMs = timestampMs,
                    requestBodyJson = body,
                    cloudBytesSent = 0L
                )
            }

            override fun signMeshPollHeaders(
                endpoint: String,
                deviceId: String,
                timestampMs: Long
            ): MeshSignedPollHeaders = MeshSignedPollHeaders(
                deviceId = deviceId,
                timestampMs = timestampMs,
                signatureHex = "77".repeat(64)
            )

            override fun signMeshOffloadRequest(
                endpoint: String,
                deviceId: String,
                requestId: String,
                prompt: String,
                systemPrompt: String?,
                model: String?,
                maxTokens: Int?,
                temperature: Float?,
                timestampMs: Long
            ): design.selfware.substrate.bridge.MeshSignedOffloadRequest {
                val promptSha = MeshWireValidator.sha256Hex(prompt.toByteArray(StandardCharsets.UTF_8))
                val body = JSONObject().apply {
                    put("device_id", deviceId)
                    put("request_id", requestId)
                    put("prompt", prompt)
                    put("prompt_sha256", promptSha)
                    put("timestamp_ms", timestampMs)
                    put("signature_hex", "88".repeat(64))
                }.toString()
                return design.selfware.substrate.bridge.MeshSignedOffloadRequest(
                    deviceId = deviceId,
                    requestId = requestId,
                    timestampMs = timestampMs,
                    promptSha256 = promptSha,
                    signatureHex = "88".repeat(64),
                    requestBodyJson = body
                )
            }

            override fun signMeshVaultSyncRequest(
                endpoint: String,
                deviceId: String,
                appId: String,
                artifactKind: String,
                version: Long,
                encryptedSwmvBlob: ByteArray,
                timestampMs: Long
            ): design.selfware.substrate.bridge.MeshSignedVaultSyncRequest {
                require(MeshWireValidator.isValidEncryptedSwmvBlob(encryptedSwmvBlob)) {
                    "Zero-byte SWMV placeholder must never reach signMeshVaultSyncRequest"
                }
                val blobSha = MeshWireValidator.sha256Hex(encryptedSwmvBlob)
                val blobHex = MeshWireValidator.encodeHex(encryptedSwmvBlob)
                val body = JSONObject().apply {
                    put("device_id", deviceId)
                    put("app_id", appId)
                    put("artifact_kind", artifactKind)
                    put("version", version)
                    put("blob_hex", blobHex)
                    put("blob_sha256", blobSha)
                    put("timestamp_ms", timestampMs)
                    put("signature_hex", "99".repeat(64))
                }.toString()
                return design.selfware.substrate.bridge.MeshSignedVaultSyncRequest(
                    deviceId = deviceId,
                    appId = appId,
                    artifactKind = artifactKind,
                    version = version,
                    blobHex = blobHex,
                    blobSha256 = blobSha,
                    timestampMs = timestampMs,
                    signatureHex = "99".repeat(64),
                    requestBodyJson = body
                )
            }

            override fun decideRemoteApproval(
                approvalId: String,
                payloadSha256: String,
                decision: String,
                biometricModality: String,
                deviceId: String,
                endpoint: String?,
                timestampMs: Long,
                biometricChallengeNonce: String?,
                keyProvenance: StrongBoxKeystoreManager.KeyProvenance?,
                p256PublicKeyX963Hex: String?,
                p256PublicKeyDerHex: String?,
                p256SignatureDerHex: String?,
                attestationChainDerBase64: List<String>,
                ed25519BiometricPubkeyHex: String?,
                ed25519AssertionSigHex: String?
            ): MeshApprovalDecisionBundle = error("unexpected decideRemoteApproval call")

            override fun recordNetworkOutcome(outcome: NetworkSocketOutcome): PrivacyLedger? = null
        }

        val net = AirGapNetworkController(
            initiallyHardLocked = false,
            dnsResolver = { host -> arrayOf(InetAddress.getByName(host)) },
            connectionOpener = { targetUrl ->
                object : java.net.HttpURLConnection(targetUrl) {
                    private val reqBuf = java.io.ByteArrayOutputStream()
                    private var respCode: Int = 200
                    private var respBytes: ByteArray = ByteArray(0)
                    private var evaluated = false

                    override fun connect() {}
                    override fun disconnect() {}
                    override fun usingProxy(): Boolean = false
                    override fun getOutputStream(): java.io.OutputStream = reqBuf

                    private fun ensureResponse() {
                        if (evaluated) return
                        evaluated = true
                        when (targetUrl.path) {
                            "/api/mesh/pair" -> {
                                val reqObj = JSONObject(String(reqBuf.toByteArray(), StandardCharsets.UTF_8))
                                val pairTx = MeshWireValidator.buildPairedAckTranscript(
                                    deviceId = reqObj.getString("device_id"),
                                    devicePublicKeyHex = reqObj.getString("public_key_hex"),
                                    timestampMs = reqObj.getLong("timestamp_ms")
                                )
                                respBytes = JSONObject().apply {
                                    put("status", "paired")
                                    put("hub_id", hubId)
                                    put("device_id", reqObj.getString("device_id"))
                                    put("desktop_public_key_hex", desktopPkHex)
                                    put("desktop_fingerprint_hex", desktopFpHex)
                                    put("desktop_signature_hex", signEd25519Hex(desktopEdKp.private, pairTx))
                                    put("biometric_hardware_attested", true)
                                    put("cloud_bytes_sent", 0)
                                }.toString().toByteArray(StandardCharsets.UTF_8)
                            }
                            "/api/mesh/approvals" -> {
                                val reqTs = getRequestProperty("x-selfware-mesh-ts")?.toLongOrNull() ?: refNowMs
                                val diff = "+ val honest = true"
                                val riskLabel = "[writes workspace]"
                                val summary = "Verify clearPairedSession wipes cached approvals"
                                val payloadSha = MeshWireValidator.sha256Hex("file_edit\n$diff".toByteArray(StandardCharsets.UTF_8))
                                val nonce = "nonce_p1_8_0123456789abcdef"
                                val toctouMode = "workspace_files"
                                val createdMs = refNowMs - 1_000L
                                val expiresMs = refNowMs + 60_000L
                                val cardTx = MeshWireValidator.buildApprovalCardTranscriptV2(
                                    hubId = hubId,
                                    approvalId = "appr_p1_8_01",
                                    toolName = "file_edit",
                                    riskLabel = riskLabel,
                                    summary = summary,
                                    diffOrPreview = diff,
                                    payloadSha256 = payloadSha,
                                    biometricChallengeNonce = nonce,
                                    toctouMode = toctouMode,
                                    createdAtMs = createdMs,
                                    expiresAtMs = expiresMs,
                                    previewSandbox = false
                                )
                                val cardTxSha = MeshWireValidator.sha256Hex(cardTx.toByteArray(StandardCharsets.UTF_8))
                                val cardObj = JSONObject().apply {
                                    put("approval_id", "appr_p1_8_01")
                                    put("hub_id", hubId)
                                    put("tool_name", "file_edit")
                                    put("risk_label", riskLabel)
                                    put("summary", summary)
                                    put("diff_or_preview", diff)
                                    put("payload_sha256", payloadSha)
                                    put("biometric_challenge_nonce", nonce)
                                    put("toctou_mode", toctouMode)
                                    put("preview_sandbox", false)
                                    put("created_at_ms", createdMs)
                                    put("expires_at_ms", expiresMs)
                                    put("desktop_public_key_hex", desktopPkHex)
                                    put("card_transcript_sha256", cardTxSha)
                                    put("desktop_signature_hex", signEd25519Hex(desktopEdKp.private, cardTx))
                                }
                                val cardsDigest = MeshWireValidator.computeApprovalCardsDigestSha256(listOf(cardTxSha))
                                val envTx = MeshWireValidator.buildPollApprovalsListTranscriptV1(
                                    hubId = hubId,
                                    deviceId = deviceId,
                                    requestTimestampMs = reqTs,
                                    cardsDigestSha256 = cardsDigest
                                )
                                val envTxSha = MeshWireValidator.sha256Hex(envTx.toByteArray(StandardCharsets.UTF_8))
                                respBytes = JSONObject().apply {
                                    put("hub_id", hubId)
                                    put("device_id", deviceId)
                                    put("approvals", org.json.JSONArray().put(cardObj))
                                    put("count", 1)
                                    put("cloud_bytes_sent", 0)
                                    put("desktop_public_key_hex", desktopPkHex)
                                    put("request_timestamp_ms", reqTs)
                                    put("approvals_transcript_sha256", envTxSha)
                                    put("desktop_signature_hex", signEd25519Hex(desktopEdKp.private, envTx))
                                }.toString().toByteArray(StandardCharsets.UTF_8)
                            }
                            "/api/mesh/health" -> {
                                val healthTx = MeshWireValidator.buildMeshHealthTranscript(
                                    hubId = hubId,
                                    tlsPinned = true,
                                    tlsCertSha256Hex = tlsPinHex,
                                    timestampMs = refNowMs
                                )
                                respBytes = JSONObject().apply {
                                    put("ok", true)
                                    put("hub_id", hubId)
                                    put("tls_pinned", true)
                                    put("tls_cert_sha256_hex", tlsPinHex)
                                    put("desktop_public_key_hex", desktopPkHex)
                                    put("timestamp_ms", refNowMs)
                                    put("desktop_signature_hex", signEd25519Hex(desktopEdKp.private, healthTx))
                                    put("cloud_bytes_sent", 0)
                                }.toString().toByteArray(StandardCharsets.UTF_8)
                            }
                            "/api/mesh/offload" -> {
                                if (simulateOffload503) {
                                    respCode = 503
                                    respBytes = """{"error":"cloud_upstream_blocked","detail":"non-sovereign upstream blocked"}"""
                                        .toByteArray(StandardCharsets.UTF_8)
                                } else {
                                    val reqObj = JSONObject(String(reqBuf.toByteArray(), StandardCharsets.UTF_8))
                                    val reqId = reqObj.getString("request_id")
                                    val content = "sovereign ready"
                                    val contentSha = MeshWireValidator.sha256Hex(content.toByteArray(StandardCharsets.UTF_8))
                                    val offloadTx = MeshWireValidator.buildOffloadResponseTranscript(
                                        deviceId = deviceId,
                                        requestId = reqId,
                                        contentSha256 = contentSha
                                    )
                                    respBytes = JSONObject().apply {
                                        put("status", "ok")
                                        put("request_id", reqId)
                                        put("model", "qwen3-32b-q4")
                                        put("content", content)
                                        put("content_sha256", contentSha)
                                        put("prompt_tokens", 12)
                                        put("completion_tokens", 4)
                                        put("privacy_tier", "private_lan_compute")
                                        put("cloud_bytes_sent", 0)
                                        put("desktop_signature_hex", signEd25519Hex(desktopEdKp.private, offloadTx))
                                    }.toString().toByteArray(StandardCharsets.UTF_8)
                                }
                            }
                            "/api/mesh/vault/sync" -> {
                                vaultSyncHttpCalls += 1
                                val reqObj = JSONObject(String(reqBuf.toByteArray(), StandardCharsets.UTF_8))
                                val appId = reqObj.getString("app_id")
                                val kind = reqObj.getString("artifact_kind")
                                val ver = reqObj.getLong("version")
                                val blobSha = reqObj.getString("blob_sha256")
                                val blobHex = reqObj.optString("blob_hex").ifEmpty { reqObj.optString("encrypted_blob_hex") }
                                val ackTx = MeshWireValidator.buildVaultSyncAckTranscript(
                                    deviceId = deviceId,
                                    appId = appId,
                                    artifactKind = kind,
                                    version = ver,
                                    blobSha256 = blobSha
                                )
                                respBytes = JSONObject().apply {
                                    put("status", "synced")
                                    put("device_id", deviceId)
                                    put("app_id", appId)
                                    put("artifact_kind", kind)
                                    put("version", ver)
                                    put("state_version", 3)
                                    put("stored_bytes", blobHex.length / 2)
                                    put("blob_sha256", blobSha)
                                    put("cloud_bytes_sent", 0)
                                    put("desktop_signature_hex", signEd25519Hex(desktopEdKp.private, ackTx))
                                }.toString().toByteArray(StandardCharsets.UTF_8)
                            }
                            else -> {
                                respCode = 404
                                respBytes = "{}".toByteArray(StandardCharsets.UTF_8)
                            }
                        }
                    }

                    override fun getResponseCode(): Int {
                        ensureResponse()
                        return respCode
                    }

                    override fun getInputStream(): java.io.InputStream {
                        ensureResponse()
                        if (respCode >= 400) throw java.io.IOException("HTTP $respCode")
                        return java.io.ByteArrayInputStream(respBytes)
                    }

                    override fun getErrorStream(): java.io.InputStream? {
                        ensureResponse()
                        return if (respCode >= 400) java.io.ByteArrayInputStream(respBytes) else null
                    }
                }
            }
        ).also { it.bindCoreBridge(bridge) }

        var enrolledChain: List<String> = emptyList()
        val bioProvider = object : MeshBiometricHardwareProvider {
            override suspend fun enrollOrLoadHardwareBiometricKey(
                deviceId: String,
                attestationChallenge: ByteArray
            ): StrongBoxKeystoreManager.MeshBiometricKeyMaterial =
                enrollOrLoadHardwareBiometricKeyForChallengeNonce(deviceId, "dd".repeat(32))

            override suspend fun enrollOrLoadHardwareBiometricKeyForChallengeNonce(
                deviceId: String,
                challengeNonceHex: String
            ): StrongBoxKeystoreManager.MeshBiometricKeyMaterial {
                val mat = TestAndroidKeyAttestationChainBuilder.buildEnrolledKeyMaterial(
                    leafKeyPair = bioEcKp,
                    deviceId = deviceId,
                    challengeNonceHex = challengeNonceHex
                )
                enrolledChain = mat.attestationChainDerBase64
                return mat
            }

            override suspend fun signApprovalAssertion(
                transcriptUtf8: String,
                approvalId: String,
                toolName: String,
                decision: String
            ): HardwareBiometricSignedAssertion = HardwareBiometricSignedAssertion(
                provenance = StrongBoxKeystoreManager.KeyProvenance.HARDWARE_STRONGBOX,
                biometricModality = "fingerprint_strongbox",
                p256PublicKeyX963Hex = bioUncompressedHex,
                p256PublicKeyDerHex = bioSpkiHex,
                signatureDerHex = TestAndroidKeyAttestationChainBuilder.signTranscriptHex(bioEcKp.private, transcriptUtf8),
                attestationChainDerBase64 = enrolledChain
            )
        }

        val meshClient = DeviceMeshHubClient(
            coreBridge = bridge,
            networkController = net,
            biometricProvider = bioProvider,
            clockMs = { refNowMs },
            challengeNonceGenerator = { "dd".repeat(32) },
            trustedAttestationRootSpkiSha256Hex = setOf(TestAndroidKeyAttestationChainBuilder.defaultTestRootSpkiSha256Hex)
        )

        // 2. P1 #6: Unpaired offload with localFg270mFallback = null sets servedByDesktop=false, fallbackToLocalFg270m=false, localFg270mOutput=null.
        val unpairedNoFallback = runBlocking {
            meshClient.offloadSynthesisToDesktop(prompt = "status", localFg270mFallback = null)
        }
        assertFalse(unpairedNoFallback.servedByDesktop)
        assertFalse(unpairedNoFallback.fallbackToLocalFg270m)
        org.junit.Assert.assertNull(unpairedNoFallback.localFg270mOutput)
        assertEquals(
            design.selfware.substrate.bridge.MeshOffloadFallbackReason.UNPAIRED_SESSION,
            unpairedNoFallback.fallbackReason
        )
        assertFalse(unpairedNoFallback.fallbackDetail.orEmpty().contains("FG-270M"))

        // Pair session and verify 503 cloud_upstream_blocked with null/blank callback also stays honest (fallbackToLocalFg270m = false).
        val pairingUri =
            "selfware://mesh/pair?v=1&ep=${URLEncoder.encode(endpoint, "UTF-8")}&pk=$desktopPkHex&sec=${"33".repeat(32)}&fp=${desktopFpHex.take(32)}&tls_fp=$tlsPinHex"
        runBlocking {
            meshClient.pairWithDesktop(pairingUri = pairingUri, deviceId = deviceId)
        }
        assertEquals(endpoint, meshClient.pairedEndpoint)
        assertEquals(desktopPkHex, meshClient.pairedDesktopPubkeyHex)
        assertEquals(tlsPinHex, net.lookupPinnedTlsFingerprint(endpoint))

        simulateOffload503 = true
        val blocked503NoLocal = runBlocking {
            meshClient.offloadSynthesisToDesktop(prompt = "status", localFg270mFallback = null)
        }
        assertFalse(blocked503NoLocal.servedByDesktop)
        assertFalse(blocked503NoLocal.fallbackToLocalFg270m)
        org.junit.Assert.assertNull(blocked503NoLocal.localFg270mOutput)
        assertEquals(
            design.selfware.substrate.bridge.MeshOffloadFallbackReason.CLOUD_UPSTREAM_BLOCKED,
            blocked503NoLocal.fallbackReason
        )

        val blocked503BlankLocal = runBlocking {
            meshClient.offloadSynthesisToDesktop(prompt = "status", localFg270mFallback = { _, _ -> "   " })
        }
        assertFalse(blocked503BlankLocal.fallbackToLocalFg270m)
        org.junit.Assert.assertNull(blocked503BlankLocal.localFg270mOutput)

        // All-zero SWMV\x01 + 32x0x00 upload MUST fail closed with zero HTTP calls.
        val zeroSyncErr = runCatching {
            runBlocking {
                meshClient.syncEncryptedVaultDelta(
                    appId = "notes_vault",
                    artifactKind = "data",
                    version = 1L,
                    encryptedSwmvBlob = zeroPlaceholder37
                )
            }
        }.exceptionOrNull()
        assertNotNull("Zero-byte SWMV placeholder must throw fail-closed", zeroSyncErr)
        assertEquals("Zero-byte SWMV placeholder must not transmit any HTTP request", 0, vaultSyncHttpCalls)
        org.junit.Assert.assertNull(meshClient.lastVaultSyncAck)
        assertNotNull(meshClient.lastVaultSyncError)

        // Populate live pending approvals, health, desktop offload, and real non-zero SWMV vault sync receipts.
        simulateOffload503 = false
        runBlocking {
            val cards = meshClient.pollPendingApprovals()
            assertEquals(1, cards.size)
            val health = meshClient.checkDesktopHealth()
            assertEquals(hubId, health.hubId)
            val offload = meshClient.offloadSynthesisToDesktop(prompt = "status", localFg270mFallback = null)
            assertTrue(offload.servedByDesktop)
            val ack = meshClient.syncEncryptedVaultDelta(
                appId = "notes_vault",
                artifactKind = "data",
                version = 2L,
                encryptedSwmvBlob = validEncryptedBlob
            )
            assertEquals(validEncryptedBlob.size, ack.storedBytes)
        }
        assertEquals(1, vaultSyncHttpCalls)
        assertEquals(1, meshClient.livePendingApprovals.size)
        assertNotNull(meshClient.lastMeshHealth)
        assertNotNull(meshClient.lastMeshOffloadOutcome)
        assertNotNull(meshClient.lastVaultSyncAck)
        org.junit.Assert.assertNull(meshClient.lastVaultSyncError)

        // 3. P1 #8: clearPairedSession() wipes paired endpoint, pending approvals, TLS pin, and cached mesh health/offload/vault-sync receipts.
        val uiCoordinator = design.selfware.substrate.ui.ControlPlaneCoordinator(
            initialPreviewSandboxMode = false,
            initialLiveApprovals = meshClient.livePendingApprovals.map {
                design.selfware.substrate.ui.MobilePendingApproval.fromRemoteCard(it)
            }
        )
        assertEquals(1, uiCoordinator.displayedApprovals.size)

        meshClient.clearPairedSession()
        uiCoordinator.clearPairedSession()

        org.junit.Assert.assertNull(meshClient.activePairedSession)
        org.junit.Assert.assertNull(meshClient.pendingQrSession)
        org.junit.Assert.assertNull(meshClient.pairedEndpoint)
        org.junit.Assert.assertNull(meshClient.pairedDesktopPubkeyHex)
        assertTrue(meshClient.livePendingApprovals.isEmpty())
        org.junit.Assert.assertNull(meshClient.lastMeshHealth)
        org.junit.Assert.assertNull(meshClient.lastMeshHealthError)
        org.junit.Assert.assertNull(meshClient.lastMeshOffloadOutcome)
        org.junit.Assert.assertNull(meshClient.lastVaultSyncAck)
        org.junit.Assert.assertNull(meshClient.lastVaultSyncError)
        org.junit.Assert.assertNull(net.lookupPinnedTlsFingerprint(endpoint))
        assertTrue(uiCoordinator.displayedApprovals.isEmpty())
    }

    @Test
    fun thermalChangeStoresNewThermalCodeAndClinicalCompatibilityRequireProvenanceThroughHostJni() {
        runHostJniOrIntentionalLocalJvmSkip("thermalChangeStoresNewThermalCodeAndClinicalCompatibilityRequireProvenanceThroughHostJni") {
            withTemporarySubstrateClient { client, vaultDir ->
                assertTrue("Expected native core loaded", SelfwareCoreJni.isLoaded)

                // 1. Measured FOREGROUND + NOMINAL unlocks >= 32,768 context on host RAM;
                //    subsequent THERMAL_CHANGE -> CRITICAL (3) and THERMAL_CHANGE -> UNMEASURED (255)
                //    MUST store the new thermal code in Rust and revoke the 32,768 clamp immediately!
                assertTrue(
                    client.notifyLifecycleUrgent(
                        design.selfware.substrate.bridge.MobileLifecycleEvent.FOREGROUND,
                        design.selfware.substrate.bridge.MobileThermalLevel.NOMINAL
                    )
                )
                val nomProbe = client.probeDevice()
                assertTrue(
                    "Measured Nominal should allow >= 32,768 context on host, got ${nomProbe.recommendedMaxContext}",
                    nomProbe.recommendedMaxContext >= 32_768
                )

                assertTrue(
                    client.notifyLifecycleUrgent(
                        design.selfware.substrate.bridge.MobileLifecycleEvent.THERMAL_CHANGE,
                        design.selfware.substrate.bridge.MobileThermalLevel.CRITICAL
                    )
                )
                val critProbe = client.probeDevice()
                assertEquals(
                    "THERMAL_CHANGE -> CRITICAL must clamp Rust runtime max_context_tokens to 2,048",
                    2_048,
                    critProbe.recommendedMaxContext
                )

                assertTrue(
                    client.notifyLifecycleUrgent(
                        design.selfware.substrate.bridge.MobileLifecycleEvent.FOREGROUND,
                        design.selfware.substrate.bridge.MobileThermalLevel.NOMINAL
                    )
                )
                val postCritBareNomProbe = client.probeDevice()
                assertTrue(
                    "Bare FOREGROUND + NOMINAL after CRITICAL must keep Critical-thermal memory-pressure latch <= 8,192 until verified RAM+thermal recovery, got ${postCritBareNomProbe.recommendedMaxContext}",
                    postCritBareNomProbe.recommendedMaxContext <= 8_192
                )
                val recoveryAck = client.recordEnergySnapshot(
                    org.json.JSONObject()
                        .put("thermal_status", "nominal")
                        .put("thermal_measured", true)
                        .put("available_ram_mb", 8_192)
                        .put("ram_available_measured", true)
                        .put("low_power_mode", false)
                        .toString()
                )
                assertTrue("Verified cool+RAM recovery snapshot must succeed: $recoveryAck", recoveryAck.optBoolean("ok", false))
                val recoveredProbe = client.probeDevice()
                assertTrue(
                    "Verified cool+RAM recovery after CRITICAL must restore >= 32,768 context on host, got ${recoveredProbe.recommendedMaxContext}",
                    recoveredProbe.recommendedMaxContext >= 32_768
                )
                assertTrue(
                    client.notifyLifecycleUrgent(
                        design.selfware.substrate.bridge.MobileLifecycleEvent.THERMAL_CHANGE,
                        design.selfware.substrate.bridge.MobileThermalLevel.UNMEASURED
                    )
                )
                val unmProbe = client.probeDevice()
                assertTrue(
                    "THERMAL_CHANGE -> UNMEASURED must revoke prior Nominal 32k clamp to <= 8,192, got ${unmProbe.recommendedMaxContext}",
                    unmProbe.recommendedMaxContext <= 8_192
                )

                // 2. Clinical-tier JSON with "thermal_state":"nominal" and no "thermal_measured":true
                //    MUST fail closed to 4gb_fallback; explicit provenance unlocks MedGemma2E4b.
                val unprovClinical = client.selectClinicalModelTier(
                    org.json.JSONObject()
                        .put("platform", "android")
                        .put("total_ram_mb", 16_384)
                        .put("available_ram_mb", 10_240)
                        .put("ram_available_measured", true)
                        .put("thermal_state", "nominal")
                        .put("requires_multimodal", true)
                        .toString()
                )
                assertTrue(unprovClinical.ok)
                assertFalse(unprovClinical.medgemmaE4bSupported)
                assertTrue(unprovClinical.fallbackTo4gbTier)

                val provClinical = client.selectClinicalModelTier(
                    org.json.JSONObject()
                        .put("platform", "android")
                        .put("total_ram_mb", 16_384)
                        .put("available_ram_mb", 10_240)
                        .put("ram_available_measured", true)
                        .put("thermal_state", "nominal")
                        .put("thermal_measured", true)
                        .put("requires_multimodal", true)
                        .toString()
                )
                assertTrue(provClinical.ok)
                assertTrue(provClinical.medgemmaE4bSupported)
                assertFalse(provClinical.fallbackTo4gbTier)
                assertTrue(provClinical.multimodalSupported)

                // 3. Model compatibility rejects un-provenanced thermal_state or available_ram_mb.
                val modelsDir = File(vaultDir.parentFile ?: vaultDir, "models").apply { mkdirs() }
                val unprovCompatJson = design.selfware.substrate.peripherals.AndroidPeripheralBridge.buildCompatibilityProbeJson(
                    platform = "android",
                    deviceModel = "Pixel-9-Pro",
                    totalRamMb = 16_384L,
                    availableRamMb = 10_240L,
                    freeStorageMb = 80_000L,
                    thermalStatus = "nominal",
                    soc = "Tensor-G4"
                ).toString()
                val unprovCompat = client.evaluateModelCompatibility(null, modelsDir, 4096, unprovCompatJson)
                assertTrue(
                    unprovCompat.deviceMetrics.medgemmaResidencyTier !=
                        design.selfware.substrate.bridge.MedGemmaResidencyTier.FULL_RESIDENT
                )

                val provCompatJson = design.selfware.substrate.peripherals.AndroidPeripheralBridge.buildCompatibilityProbeJson(
                    platform = "android",
                    deviceModel = "Pixel-9-Pro",
                    totalRamMb = 16_384L,
                    availableRamMb = 10_240L,
                    freeStorageMb = 80_000L,
                    thermalStatus = "nominal",
                    soc = "Tensor-G4",
                    thermalMeasured = true,
                    ramAvailableMeasured = true
                ).toString()
                val provCompat = client.evaluateModelCompatibility(null, modelsDir, 4096, provCompatJson)
                assertEquals(
                    design.selfware.substrate.bridge.MedGemmaResidencyTier.FULL_RESIDENT,
                    provCompat.deviceMetrics.medgemmaResidencyTier
                )
            }
        }
    }

    @Test
    fun crit2_a3_imp2_productionMainActivityRegistersBiometricSignerSingleOutcomeNeverPromotesMeasuredZeroAndNoNominalFlagshipInProd() {
        // 1. Single-request recordNetworkOutcome(osSocketMeasuredZero=true, tx=0, rx=0) NEVER promotes osSocketPosture to measured_zero
        val verifySingleOutcome = { client: SelfwareSubstrateClient ->
            val singleReq = client.recordNetworkOutcome(
                NetworkSocketOutcome(
                    purpose = "forged_single_request_zero_witness",
                    url = "",
                    txBytes = 0L,
                    rxBytes = 0L,
                    blocked = false,
                    hardLocked = true,
                    estimatedHeaderTxBytes = 0L,
                    measuredBodyTxBytes = 0L,
                    txAccountingBasis = NetworkSocketOutcome.TX_ACCOUNTING_BASIS_MEASURED,
                    osSocketMeasuredZero = true,
                    osSocketMeasured = true
                )
            ) ?: client.privacyLedger()
            assertNotEquals(
                "A-3: Single-request recordNetworkOutcome must never promote osSocketPosture to measured_zero",
                PrivacyLedger.OS_SOCKET_POSTURE_MEASURED_ZERO,
                singleReq.osSocketPosture
            )
            assertFalse("A-3: Single-request recordNetworkOutcome must never mark cloudBytesMeasured=true", singleReq.cloudBytesMeasured)
        }
        withTemporaryJvmFallbackTwinClient { twin -> verifySingleOutcome(twin) }
        withTemporarySubstrateClient { client, _ -> verifySingleOutcome(client) }

        // 2. Verify MainActivity production registration of AndroidKeystoreBiometricIntentSigner & live scheduler probe
        val srcRoot = sequenceOf(
            File("src/main/java/design/selfware/substrate"),
            File("app/src/main/java/design/selfware/substrate"),
            File("mobile/android/SelfwareSubstrate/app/src/main/java/design/selfware/substrate")
        ).firstOrNull { File(it, "MainActivity.kt").isFile }
        assertNotNull("Expected to locate MainActivity.kt source root", srcRoot)
        val mainActivitySrc = File(srcRoot!!, "MainActivity.kt").readText(StandardCharsets.UTF_8)
        val schedulerSrc = File(srcRoot, "bridge/SovereignBackgroundScheduler.kt").readText(StandardCharsets.UTF_8)

        assertTrue(
            "Crit-2: MainActivity must attach AndroidKeystoreBiometricIntentSigner to production SelfwareSubstrateClient",
            mainActivitySrc.contains("nextClient.biometricIntentSigner = AndroidKeystoreBiometricIntentSigner(")
        )
        assertFalse(
            "Imp-2: MainActivity must never schedule background jobs using synthetic nominalFlagship()",
            mainActivitySrc.contains("SovereignBackgroundDeviceSnapshot.nominalFlagship(")
        )
        assertTrue(
            "Imp-2: MainActivity must use SovereignBackgroundDeviceSnapshot.probeLiveDevice(applicationContext)",
            mainActivitySrc.contains("SovereignBackgroundDeviceSnapshot.probeLiveDevice(applicationContext)")
        )
        assertTrue(
            "Imp-2: SovereignBackgroundJobService must use SovereignBackgroundDeviceSnapshot.probeLiveDevice(appCtx)",
            schedulerSrc.contains("SovereignBackgroundDeviceSnapshot.probeLiveDevice(appCtx)")
        )
    }

    @Test
    fun wave29_unifiedHardwareBiometricLifecycleAcrossRestartsPairingPqAndRemoteApprovalForStrongBoxAndTee() = runBlocking {
        for (attestLevel in listOf(
            StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX,
            StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_TRUSTED_ENVIRONMENT
        )) {
            val isStrongBox = attestLevel == StrongBoxKeystoreManager.ATTESTATION_SECURITY_LEVEL_STRONGBOX
            val expectedKeystoreLevel = if (isStrongBox) {
                KeystoreSecurityLevel.STRONGBOX
            } else {
                KeystoreSecurityLevel.TRUSTED_ENVIRONMENT
            }
            val expectedKeyProvenance = if (isStrongBox) {
                StrongBoxKeystoreManager.KeyProvenance.HARDWARE_STRONGBOX
            } else {
                StrongBoxKeystoreManager.KeyProvenance.HARDWARE_TEE
            }
            val expectedHonestProvenance = if (isStrongBox) {
                HonestKeystoreKeyProvenance.STRONGBOX_HARDWARE
            } else {
                HonestKeystoreKeyProvenance.TEE_HARDWARE
            }
            val expectedRustPosture = expectedHonestProvenance.rustHsmPosture

            val rootCaKp = TestAndroidKeyAttestationChainBuilder.newP384KeyPair()
            val rootSpkiShaHex = MeshWireValidator.sha256Hex(rootCaKp.public.encoded).lowercase(Locale.US)
            val trustedRoots = setOf(rootSpkiShaHex)

            val desktopSeed = ByteArray(32) { idx -> (if (isStrongBox) 0x51 else 0x61).plus(idx).toByte() }
            val desktopEdKp = ed25519KeyPairFromSeed(desktopSeed)
            val desktopPkBytes = desktopEdKp.public.encoded.let { it.copyOfRange(it.size - 32, it.size) }
            val desktopPkHex = MeshWireValidator.encodeHex(desktopPkBytes)
            val desktopFpHex = MeshWireValidator.sha256Hex(desktopPkBytes)
            val hubId = if (isStrongBox) "hub_wave29_sb_01" else "hub_wave29_tee_01"
            val deviceId = if (isStrongBox) "android-wave29-strongbox" else "android-wave29-tee"
            val pairSecretHex = "42".repeat(32)
            val fixedNowMs = System.currentTimeMillis()

            val pairedBiometricPubOnDesktop = AtomicReference<String?>(null)
            val pairedBiometricProvOnDesktop = AtomicReference<String?>(null)
            val decidedCardsOnDesktop = CopyOnWriteArrayList<Pair<String, String>>()

            val server = LoopbackPlainHttpServer { req ->
                when {
                    req.path == "/api/mesh/pair" && req.method == "POST" -> {
                        val reqObj = JSONObject(req.bodyUtf8)
                        val bioAtt = reqObj.optJSONObject("biometric_hardware_attestation")
                        val reqBioPub = reqObj.optString("biometric_pubkey_hex", "")
                        pairedBiometricPubOnDesktop.set(reqBioPub)
                        pairedBiometricProvOnDesktop.set(bioAtt?.optString("key_provenance", ""))
                        val devPk = reqObj.optString("device_public_key_hex", reqObj.optString("public_key_hex", ""))
                        val pairTx = MeshWireValidator.buildPairedAckTranscript(
                            deviceId = reqObj.getString("device_id"),
                            devicePublicKeyHex = devPk,
                            timestampMs = reqObj.getLong("timestamp_ms")
                        )
                        val ack = JSONObject()
                            .put("status", "paired")
                            .put("hub_id", hubId)
                            .put("device_id", reqObj.getString("device_id"))
                            .put("desktop_public_key_hex", desktopPkHex)
                            .put("desktop_fingerprint_hex", desktopFpHex)
                            .put("desktop_signature_hex", signEd25519Hex(desktopEdKp.private, pairTx))
                            .put("biometric_hardware_attestation_verified", true)
                            .put("biometric_hardware_attested", true)
                            .put("cloud_bytes_sent", 0)
                        200 to ack.toString()
                    }
                    req.path.startsWith("/api/mesh/approvals/") && req.path.endsWith("/decide") && req.method == "POST" -> {
                        val reqObj = JSONObject(req.bodyUtf8)
                        val apprId = reqObj.optString("approval_id").ifBlank {
                            req.path.removePrefix("/api/mesh/approvals/").removeSuffix("/decide")
                        }
                        val dec = reqObj.getString("decision")
                        val digest = reqObj.getString("payload_sha256")
                        val nonce = reqObj.getString("biometric_challenge_nonce")
                        val reqBioPub = reqObj.optString("biometric_pubkey_hex", reqObj.optString("biometric_p256_pubkey_hex", ""))
                        val reqSigHex = reqObj.optString("biometric_p256_sig_der_hex", reqObj.optString("biometric_assertion_sig_hex", ""))
                        val expectedBioPub = pairedBiometricPubOnDesktop.get().orEmpty()
                        if (!reqBioPub.equals(expectedBioPub, ignoreCase = true)) {
                            403 to JSONObject().put("error", "biometric_pubkey_mismatch").toString()
                        } else {
                            // Cryptographically verify P-256 ECDSA assertion on the simulated desktop hub!
                            val ecPub = design.selfware.substrate.bridge.HardwareBiometricIntentProofBuilder
                                .decodeUncompressedP256PublicKey(MeshWireValidator.decodeHexOrNull(reqBioPub, 65)!!)
                            val assertTx = MeshWireValidator.buildBiometricAssertionTranscript(
                                deviceId = reqObj.getString("device_id"),
                                approvalId = apprId,
                                biometricChallengeNonce = nonce,
                                payloadSha256 = digest,
                                decision = dec,
                                timestampMs = reqObj.getLong("timestamp_ms"),
                                biometricModality = reqObj.getString("biometric_modality")
                            )
                            val verifier = Signature.getInstance("SHA256withECDSA")
                            verifier.initVerify(ecPub)
                            verifier.update(assertTx.toByteArray(StandardCharsets.UTF_8))
                            val sigOk = verifier.verify(MeshWireValidator.decodeHexOrNull(reqSigHex)!!)
                            if (!sigOk) {
                                403 to JSONObject().put("error", "invalid_biometric_signature").toString()
                            } else {
                                decidedCardsOnDesktop.add(apprId to reqBioPub)
                                val commitTs = reqObj.getLong("timestamp_ms")
                                val ackTx = MeshWireValidator.buildApprovalDecideAckTranscriptV2(
                                    hubId = hubId,
                                    approvalId = apprId,
                                    deviceId = reqObj.getString("device_id"),
                                    decision = dec,
                                    payloadSha256 = digest,
                                    biometricChallengeNonce = nonce,
                                    serverCommitTimestampMs = commitTs,
                                    previewSandbox = false
                                )
                                val toctouTx = MeshWireValidator.buildApprovalDecideAckToctouTranscriptV2(
                                    hubId = hubId,
                                    approvalId = apprId,
                                    deviceId = reqObj.getString("device_id"),
                                    decision = dec,
                                    payloadSha256 = digest,
                                    biometricChallengeNonce = nonce,
                                    toctouMode = "workspace_files",
                                    toctouVerified = true,
                                    workspaceToctouVerified = true,
                                    closureToctouVerified = false,
                                    biometricVerified = true,
                                    hardwareAttestationVerified = true,
                                    serverCommitTimestampMs = commitTs,
                                    previewSandbox = false
                                )
                                val ackJson = JSONObject()
                                    .put("status", "decided")
                                    .put("hub_id", hubId)
                                    .put("approval_id", apprId)
                                    .put("device_id", reqObj.getString("device_id"))
                                    .put("decided_by_device_id", reqObj.getString("device_id"))
                                    .put("decision", dec)
                                    .put("permission_answer", dec)
                                    .put("payload_sha256", digest)
                                    .put("biometric_challenge_nonce", nonce)
                                    .put("toctou_mode", "workspace_files")
                                    .put("toctou_verified", true)
                                    .put("workspace_toctou_verified", true)
                                    .put("closure_toctou_verified", false)
                                    .put("biometric_verified", true)
                                    .put("hardware_attestation_verified", true)
                                    .put("biometric_key_signature_valid", true)
                                    .put("preview_sandbox", false)
                                    .put("server_commit_timestamp_ms", commitTs)
                                    .put("ack_transcript_sha256", MeshWireValidator.sha256Hex(ackTx.toByteArray(StandardCharsets.UTF_8)))
                                    .put("desktop_public_key_hex", desktopPkHex)
                                    .put("desktop_signature_hex", signEd25519Hex(desktopEdKp.private, ackTx))
                                    .put("desktop_toctou_signature_hex", signEd25519Hex(desktopEdKp.private, toctouTx))
                                    .put("cloud_bytes_sent", 0)
                                200 to ackJson.toString()
                            }
                        }
                    }
                    else -> 404 to "{}"
                }
            }

            val tempRoot = Files.createTempDirectory("sw_wave29_hw_lifecycle_${expectedRustPosture}").toFile()
            try {
                val modelsDir = File(tempRoot, "models").apply { mkdirs() }
                val vaultDir = File(tempRoot, "vault").apply { mkdirs() }
                val lockDir = File(tempRoot, "no_backup").apply { mkdirs() }

                val rawVaultKey = ByteArray(32) { idx -> (0x23 + idx).toByte() }
                val keystoreEntries = LinkedHashMap<String, StrongBoxKeystoreManager.HardwareKeystoreEntrySnapshot>()
                val persistedReceiptRef = AtomicReference<StrongBoxKeystoreManager.PersistedBiometricAttestationReceipt?>(null)
                var keyGenCount = 0

                val diHwProvider = object : StrongBoxKeystoreManager.HardwareBiometricKeystoreProvider {
                    override val trustedAttestationRootSpkiSha256Hex: Set<String> = trustedRoots
                    override val isStrongBoxSupported: Boolean = isStrongBox

                    override fun loadKeyEntryOrNull(alias: String): StrongBoxKeystoreManager.HardwareKeystoreEntrySnapshot? =
                        keystoreEntries[alias]

                    override fun generateBiometricEcP256Key(
                        alias: String,
                        challengeBytes: ByteArray,
                        useStrongBox: Boolean
                    ) {
                        if (useStrongBox && !isStrongBox) {
                            throw java.security.ProviderException("StrongBox unavailable on TEE-only test profile")
                        }
                        keyGenCount += 1
                        val leafKp = TestAndroidKeyAttestationChainBuilder.newP256KeyPair()
                        val now = Date()
                        val chainHex = TestAndroidKeyAttestationChainBuilder.buildTwoCertChainDerHex(
                            leafKp = leafKp,
                            rootKp = rootCaKp,
                            attestationChallenge = challengeBytes,
                            attestationSecurityLevel = attestLevel,
                            keyMintSecurityLevel = attestLevel,
                            notBefore = Date(now.time - 3_600_000L),
                            notAfter = Date(now.time + 86_400_000L)
                        )
                        val cf = CertificateFactory.getInstance("X.509")
                        val x509Chain = chainHex.map { hex ->
                            cf.generateCertificate(ByteArrayInputStream(MeshWireValidator.decodeHexOrNull(hex)!!)) as X509Certificate
                        }
                        keystoreEntries[alias] = StrongBoxKeystoreManager.HardwareKeystoreEntrySnapshot(
                            alias = alias,
                            privateKey = leafKp.private,
                            x509Chain = x509Chain,
                            keystoreSecurityLevel = expectedKeystoreLevel,
                            userAuthEnforcedByHardware = true
                        )
                    }

                    override fun deleteKeyEntryQuietly(alias: String) {
                        keystoreEntries.remove(alias)
                    }

                    override fun containsAlias(alias: String): Boolean = keystoreEntries.containsKey(alias)

                    override fun loadPersistedAttestationReceiptOrNull(): StrongBoxKeystoreManager.PersistedBiometricAttestationReceipt? =
                        persistedReceiptRef.get()

                    override fun savePersistedAttestationReceipt(receipt: StrongBoxKeystoreManager.PersistedBiometricAttestationReceipt) {
                        persistedReceiptRef.set(receipt)
                    }

                    override fun clearPersistedAttestationReceipt() {
                        persistedReceiptRef.set(null)
                    }
                }

                val backend = object : SubstrateKeystoreBackend {
                    override fun loadOrCreateVaultKey32(): StrongBoxKeystoreManager.KeyProvisionResult =
                        StrongBoxKeystoreManager.KeyProvisionResult(
                            key32 = rawVaultKey.copyOf(),
                            strongBoxBacked = isStrongBox,
                            provenance = expectedKeyProvenance,
                            securityLevel = expectedKeystoreLevel
                        )

                    override fun deleteVaultKey(): Boolean = true
                    override fun deleteSocialByoToken(): Boolean = true
                    override fun deleteAllHardwareKeysDetailed(): StrongBoxKeystoreManager.KeystoreWipeVerificationReport {
                        val allAliases = linkedSetOf(
                            StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS,
                            StrongBoxKeystoreManager.LEGACY_PQ_BIOMETRIC_INTENT_KEY_ALIAS
                        ).apply { addAll(keystoreEntries.keys) }
                        for (alias in allAliases) {
                            diHwProvider.deleteKeyEntryQuietly(alias)
                        }
                        diHwProvider.clearPersistedAttestationReceipt()
                        val remaining = allAliases.filter { diHwProvider.containsAlias(it) }
                        return StrongBoxKeystoreManager.KeystoreWipeVerificationReport(
                            ok = remaining.isEmpty(),
                            keystoreVerifiedEmpty = remaining.isEmpty(),
                            remainingAliases = remaining,
                            remainingWrappedFiles = emptyList(),
                            failureReason = null
                        )
                    }

                    override val hardwareBiometricKeystoreProvider: StrongBoxKeystoreManager.HardwareBiometricKeystoreProvider
                        get() = diHwProvider
                }

                fun buildDiMeshBiometricHardwareProvider(
                    clientRef: () -> SelfwareSubstrateClient
                ): MeshBiometricHardwareProvider = object : MeshBiometricHardwareProvider {
                    override suspend fun enrollOrLoadHardwareBiometricKey(
                        deviceId: String,
                        attestationChallenge: ByteArray
                    ): StrongBoxKeystoreManager.MeshBiometricKeyMaterial =
                        enrollOrLoadHardwareBiometricKeyForChallengeNonce(
                            deviceId = deviceId,
                            challengeNonceHex = StrongBoxKeystoreManager.generateFreshChallengeNonceHex(16)
                        )

                    override suspend fun enrollOrLoadHardwareBiometricKeyForChallengeNonce(
                        deviceId: String,
                        challengeNonceHex: String
                    ): StrongBoxKeystoreManager.MeshBiometricKeyMaterial {
                        val target = clientRef()
                        val cleanDev = deviceId.trim()
                        val persisted = target.readPersistedVaultBiometricEnrollmentOrNull()
                        val inspected = StrongBoxKeystoreManager.inspectMatchingHardwareAttestedKeyOrNull(
                            provider = diHwProvider,
                            primaryAlias = target.activeBiometricKeyAlias,
                            expectedPubkeyHex = persisted?.biometricPubkeyHex ?: target.enrolledBiometricPubkeyHex
                        )
                        val savedReceipt = diHwProvider.loadPersistedAttestationReceiptOrNull()
                        if (inspected != null && savedReceipt != null &&
                            savedReceipt.publicKeyUncompressedHex.equals(inspected.publicKeyUncompressedHex, ignoreCase = true) &&
                            savedReceipt.deviceId == cleanDev
                        ) {
                            return inspected.material.copy(
                                deviceId = cleanDev,
                                challengeNonceHex = savedReceipt.challengeNonceHex,
                                biometricEnrollmentSignatureHex = savedReceipt.biometricEnrollmentSignatureHex
                            )
                        }
                        // Fresh provisioning when not yet enrolled
                        val cleanNonce = challengeNonceHex.trim().lowercase(Locale.US)
                        val tx = StrongBoxKeystoreManager.buildCanonicalHardwareAttestationTranscript(
                            deviceId = cleanDev,
                            platform = "android",
                            challengeNonceHex = cleanNonce
                        )
                        val sha = java.security.MessageDigest.getInstance("SHA-256")
                            .digest(tx.toByteArray(StandardCharsets.UTF_8))
                        diHwProvider.deleteKeyEntryQuietly(StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS)
                        diHwProvider.deleteKeyEntryQuietly(StrongBoxKeystoreManager.LEGACY_PQ_BIOMETRIC_INTENT_KEY_ALIAS)
                        diHwProvider.generateBiometricEcP256Key(
                            StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS,
                            sha,
                            useStrongBox = diHwProvider.isStrongBoxSupported
                        )
                        val freshInspected = StrongBoxKeystoreManager.inspectMatchingHardwareAttestedKeyOrNull(
                            provider = diHwProvider,
                            primaryAlias = StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS
                        )!!
                        val sig = Signature.getInstance("SHA256withECDSA").apply {
                            initSign(freshInspected.entry.privateKey)
                        }
                        val enrollSigHex = StrongBoxKeystoreManager.signWithUnlockedEcdsaSignature(sig, tx)
                        val mat = freshInspected.material.copy(
                            deviceId = cleanDev,
                            challengeNonceHex = cleanNonce,
                            biometricEnrollmentSignatureHex = enrollSigHex
                        )
                        diHwProvider.savePersistedAttestationReceipt(
                            StrongBoxKeystoreManager.PersistedBiometricAttestationReceipt.fromMaterial(mat)
                        )
                        return mat
                    }

                    override suspend fun signApprovalAssertion(
                        transcriptUtf8: String,
                        approvalId: String,
                        toolName: String,
                        decision: String
                    ): HardwareBiometricSignedAssertion {
                        val inspected = StrongBoxKeystoreManager.inspectMatchingHardwareAttestedKeyOrNull(
                            provider = diHwProvider,
                            primaryAlias = clientRef().activeBiometricKeyAlias
                        ) ?: error("Expected enrolled hardware biometric key in Keystore")
                        val sig = Signature.getInstance("SHA256withECDSA").apply {
                            initSign(inspected.entry.privateKey)
                        }
                        val derSigHex = StrongBoxKeystoreManager.signWithUnlockedEcdsaSignature(sig, transcriptUtf8)
                        return HardwareBiometricSignedAssertion(
                            provenance = inspected.material.provenance,
                            biometricModality = inspected.material.biometricModality,
                            p256PublicKeyX963Hex = inspected.publicKeyUncompressedHex,
                            p256PublicKeyDerHex = inspected.material.publicKeySpkiDerHex,
                            signatureDerHex = derSigHex,
                            attestationChainDerBase64 = inspected.material.attestationChainDerBase64
                        )
                    }
                }

                fun attachSigner(targetClient: SelfwareSubstrateClient) {
                    targetClient.biometricIntentSigner = AndroidKeystoreBiometricIntentSigner(
                        activityProvider = { null },
                        context = null,
                        clientProvider = { targetClient },
                        keyAlias = StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS,
                        deviceId = deviceId,
                        keystoreProviderOverride = diHwProvider,
                        lockDirOverride = lockDir,
                        biometricUnlockPrompterOverride = { pendingSig, _, _ -> pendingSig }
                    )
                }

                fun buildSignedDesktopApprovalCard(approvalId: String, nonceHex: String, payloadShaHex: String): MeshRemoteApprovalCard {
                    val createdMs = fixedNowMs - 1_000L
                    val expiresMs = fixedNowMs + 300_000L
                    val cardTx = MeshWireValidator.buildApprovalCardTranscriptV2(
                        hubId = hubId,
                        approvalId = approvalId,
                        toolName = "file_edit",
                        riskLabel = "[writes workspace]",
                        summary = "Edit mobile/android/MainActivity.kt",
                        diffOrPreview = "@@ -1 +1 @@\n-old\n+new",
                        payloadSha256 = payloadShaHex,
                        biometricChallengeNonce = nonceHex,
                        createdAtMs = createdMs,
                        expiresAtMs = expiresMs,
                        toctouMode = "workspace_files",
                        previewSandbox = false
                    )
                    val cardJson = JSONObject()
                        .put("approval_id", approvalId)
                        .put("hub_id", hubId)
                        .put("tool_name", "file_edit")
                        .put("risk_label", "[writes workspace]")
                        .put("summary", "Edit mobile/android/MainActivity.kt")
                        .put("diff_or_preview", "@@ -1 +1 @@\n-old\n+new")
                        .put("payload_sha256", payloadShaHex)
                        .put("biometric_challenge_nonce", nonceHex)
                        .put("created_at_ms", createdMs)
                        .put("expires_at_ms", expiresMs)
                        .put("status", "pending")
                        .put("toctou_mode", "workspace_files")
                        .put("preview_sandbox", false)
                        .put("card_transcript_sha256", MeshWireValidator.sha256Hex(cardTx.toByteArray(StandardCharsets.UTF_8)))
                        .put("desktop_public_key_hex", desktopPkHex)
                        .put("desktop_signature_hex", signEd25519Hex(desktopEdKp.private, cardTx))
                    val cardsDigest = MeshWireValidator.computeApprovalCardsDigestSha256(
                        listOf(cardJson.getString("card_transcript_sha256"))
                    )
                    val listTx = MeshWireValidator.buildPollApprovalsListTranscriptV1(
                        hubId = hubId,
                        deviceId = deviceId,
                        requestTimestampMs = fixedNowMs,
                        cardsDigestSha256 = cardsDigest
                    )
                    val pollEnvelope = JSONObject()
                        .put("approvals", JSONArray().put(cardJson))
                        .put("count", 1)
                        .put("cloud_bytes_sent", 0)
                        .put("hub_id", hubId)
                        .put("device_id", deviceId)
                        .put("request_timestamp_ms", fixedNowMs)
                        .put("cards_digest_sha256", cardsDigest)
                        .put("approvals_transcript_sha256", MeshWireValidator.sha256Hex(listTx.toByteArray(StandardCharsets.UTF_8)))
                        .put("desktop_public_key_hex", desktopPkHex)
                        .put("desktop_signature_hex", signEd25519Hex(desktopEdKp.private, listTx))
                        .toString()
                    return SelfwareJsonParser.parseMeshPollApprovalsEnvelope(
                        json = pollEnvelope,
                        expectedDesktopPubkeyHex = desktopPkHex,
                        expectedDeviceId = deviceId,
                        expectedRequestTimestampMs = fixedNowMs,
                        requireDesktopSignatures = true
                    ).approvals.single()
                }

                val initialBioPubHex: String
                val sealedBackupEnvelopeBeforeRestarts: String
                val meshBiometricBytesAfterInitialEnroll: ByteArray

                // -----------------------------------------------------------------
                // STEP 1: Initial Enrollment via PQ AndroidKeystoreBiometricIntentSigner
                // -----------------------------------------------------------------
                SelfwareSubstrateClient.openForHostJniOrJvmTest(
                    modelsDir = modelsDir,
                    vaultDir = vaultDir,
                    keystoreBackend = backend,
                    privacyMode = PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING
                ).use { client1 ->
                    attachSigner(client1)
                    client1.getOrCreatePqIdentity()
                    val sigRes = client1.signPqChallenge("wave29-step1-$expectedRustPosture")
                    assertTrue(sigRes.getBoolean("ok"))
                    val receipt1 = sigRes.getJSONObject("biometric_receipt")
                    assertEquals(expectedRustPosture, receipt1.getString("hsm_posture"))
                    initialBioPubHex = receipt1.getString("public_key_hex")
                    assertEquals(initialBioPubHex, client1.enrolledBiometricPubkeyHex)
                    assertEquals(1, keyGenCount)
                    val activeAliasStep1 = client1.activeBiometricKeyAlias
                    assertTrue(
                        "Expected versioned active alias under MESH_BIOMETRIC_KEY_ALIAS, got $activeAliasStep1",
                        activeAliasStep1.startsWith(StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS)
                    )
                    assertTrue(diHwProvider.containsAlias(activeAliasStep1))

                    val sealed1 = client1.sealPqPortableBackup(
                        plaintext = "wave29-secret-$expectedRustPosture",
                        aadLabel = "wave29-continuity"
                    )
                    assertTrue(sealed1.getBoolean("ok"))
                    sealedBackupEnvelopeBeforeRestarts = sealed1.getJSONObject("envelope").toString()

                    val enrollEncFile = File(vaultDir, "mesh_biometric.enc")
                    val rootsEncFile = File(vaultDir, "trusted_attestation_roots.enc")
                    assertTrue("mesh_biometric.enc must exist on disk", enrollEncFile.isFile && enrollEncFile.length() > 33L)
                    assertTrue("trusted_attestation_roots.enc must exist on disk", rootsEncFile.isFile && rootsEncFile.length() > 33L)
                    assertFalse("Stale enrolled_biometric_key.enc must never be created", File(vaultDir, "enrolled_biometric_key.enc").exists())
                    meshBiometricBytesAfterInitialEnroll = enrollEncFile.readBytes()
                }

                // -----------------------------------------------------------------
                // STEP 2: Cold Process Restart #1 -> Auto-Adopt -> Mesh Pairing -> PQ -> Remote /decide Approval
                // -----------------------------------------------------------------
                SelfwareSubstrateClient.openForHostJniOrJvmTest(
                    modelsDir = modelsDir,
                    vaultDir = vaultDir,
                    keystoreBackend = backend,
                    privacyMode = PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING
                ).use { client2 ->
                    // Cold open MUST automatically adopt persisted hardware biometric key WITHOUT regenerating or overwriting mesh_biometric.enc!
                    assertEquals(
                        "Cold restart #1 must auto-adopt enrolledBiometricPubkeyHex on client open",
                        initialBioPubHex,
                        client2.enrolledBiometricPubkeyHex
                    )
                    assertEquals("Cold restart #1 must NOT regenerate Keystore key", 1, keyGenCount)
                    assertTrue(
                        "Cold restart #1 must NOT overwrite mesh_biometric.enc",
                        File(vaultDir, "mesh_biometric.enc").readBytes().contentEquals(meshBiometricBytesAfterInitialEnroll)
                    )

                    attachSigner(client2)
                    val net2 = AirGapNetworkController(
                        initiallyHardLocked = false,
                        dnsResolver = { host -> arrayOf(InetAddress.getByName(host)) }
                    ).also { it.bindCoreBridge(client2) }
                    val meshClient2 = DeviceMeshHubClient(
                        coreBridge = client2,
                        networkController = net2,
                        biometricProvider = buildDiMeshBiometricHardwareProvider { client2 },
                        clockMs = { fixedNowMs },
                        challengeNonceGenerator = { "ab".repeat(16) },
                        trustedAttestationRootSpkiSha256Hex = trustedRoots
                    )
                    val encodedEp = URLEncoder.encode("http://127.0.0.1:${server.port}", StandardCharsets.UTF_8.name())
                    val pairingUri =
                        "selfware://mesh/pair?v=1&ep=$encodedEp&pk=$desktopPkHex&sec=$pairSecretHex&fp=${desktopFpHex.take(32)}"

                    // Mesh pairing MUST reuse the exact same enrolled hardware biometric key!
                    val pairedSession = meshClient2.pairWithDesktop(
                        pairingUri = pairingUri,
                        deviceId = deviceId,
                        deviceName = "Wave29 Test Phone",
                        platform = "android"
                    )
                    assertEquals(initialBioPubHex, pairedSession.p256PublicKeyX963Hex)
                    assertEquals(initialBioPubHex, pairedBiometricPubOnDesktop.get())
                    assertEquals(expectedRustPosture, pairedBiometricProvOnDesktop.get())
                    assertEquals("Mesh pairing must NOT clobber or regenerate Keystore key", 1, keyGenCount)

                    // PQ sign / seal / open / export after pairing MUST still use the exact same key!
                    val pqSign2 = client2.signPqChallenge("wave29-after-pair-$expectedRustPosture")
                    assertTrue(pqSign2.getBoolean("ok"))
                    assertEquals(
                        initialBioPubHex,
                        pqSign2.getJSONObject("biometric_receipt").getString("public_key_hex")
                    )
                    val pqOpened2 = client2.openPqPortableBackup(sealedBackupEnvelopeBeforeRestarts)
                    assertTrue(pqOpened2.getBoolean("ok"))
                    assertEquals("wave29-secret-$expectedRustPosture", pqOpened2.getString("plaintext_utf8"))
                    val pqExport2 = client2.exportPqRecoveryKey()
                    assertTrue(pqExport2.getBoolean("ok"))
                    assertTrue(pqExport2.getString("recovery_key_swpq1").startsWith("swpq1"))

                    // Remote /decide approval MUST verify with the exact same enrolled hardware biometric key!
                    val card1 = buildSignedDesktopApprovalCard(
                        approvalId = "appr_wave29_${expectedRustPosture}_01",
                        nonceHex = "11223344556677889900aabbccddeeff",
                        payloadShaHex = "aa".repeat(32)
                    )
                    val decide1 = meshClient2.submitTransactionalDecision(card1, "once")
                    assertTrue("First remote /decide failed: ${decide1.errorCode} ${decide1.errorMessage}", decide1.committed)
                    assertFalse(decide1.keepPending)
                    assertEquals(1, decidedCardsOnDesktop.size)
                    assertEquals(initialBioPubHex, decidedCardsOnDesktop[0].second)
                    assertEquals("Keystore generation count must remain 1 after pairing + PQ + /decide", 1, keyGenCount)
                }

                // -----------------------------------------------------------------
                // STEP 3: Cold Process Restart #2 -> PQ & Remote /decide Approval Continuity (NO Re-Enroll, NO Re-Pair!)
                // -----------------------------------------------------------------
                val meshBytesBeforeRestart2 = File(vaultDir, "mesh_biometric.enc").readBytes()
                SelfwareSubstrateClient.openForHostJniOrJvmTest(
                    modelsDir = modelsDir,
                    vaultDir = vaultDir,
                    keystoreBackend = backend,
                    privacyMode = PrivacyMode.ALLOW_PRIVATE_LAN_PAIRING
                ).use { client3 ->
                    assertEquals(
                        "Cold restart #2 must auto-adopt identical enrolledBiometricPubkeyHex",
                        initialBioPubHex,
                        client3.enrolledBiometricPubkeyHex
                    )
                    attachSigner(client3)
                    val net3 = AirGapNetworkController(
                        initiallyHardLocked = false,
                        dnsResolver = { host -> arrayOf(InetAddress.getByName(host)) }
                    ).also { it.bindCoreBridge(client3) }
                    val meshClient3 = DeviceMeshHubClient(
                        coreBridge = client3,
                        networkController = net3,
                        biometricProvider = buildDiMeshBiometricHardwareProvider { client3 },
                        clockMs = { fixedNowMs + 500L },
                        challengeNonceGenerator = { "cd".repeat(16) },
                        trustedAttestationRootSpkiSha256Hex = trustedRoots
                    )
                    assertNotNull(
                        "Cold restart #2 must automatically restore verified activePairedSession from mesh_paired_session.enc",
                        meshClient3.activePairedSession
                    )
                    assertEquals(initialBioPubHex, meshClient3.activePairedSession!!.p256PublicKeyX963Hex)

                    // PQ continuity after second restart
                    val pqOpened3 = client3.openPqPortableBackup(sealedBackupEnvelopeBeforeRestarts)
                    assertTrue(pqOpened3.getBoolean("ok"))
                    assertEquals("wave29-secret-$expectedRustPosture", pqOpened3.getString("plaintext_utf8"))
                    val pqSign3 = client3.signPqChallenge("wave29-after-second-restart-$expectedRustPosture")
                    assertTrue(pqSign3.getBoolean("ok"))
                    assertEquals(
                        initialBioPubHex,
                        pqSign3.getJSONObject("biometric_receipt").getString("public_key_hex")
                    )

                    // Remote /decide continuity after second restart without re-pairing!
                    val card2 = buildSignedDesktopApprovalCard(
                        approvalId = "appr_wave29_${expectedRustPosture}_02",
                        nonceHex = "ffeeddccbbaa00998877665544332211",
                        payloadShaHex = "bb".repeat(32)
                    )
                    val decide2 = meshClient3.submitTransactionalDecision(card2, "once")
                    assertTrue("Post-restart #2 remote /decide failed: ${decide2.errorCode} ${decide2.errorMessage}", decide2.committed)
                    assertEquals(2, decidedCardsOnDesktop.size)
                    assertEquals(initialBioPubHex, decidedCardsOnDesktop[1].second)
                    assertEquals("Keystore generation count must still be 1 across entire multi-restart journey", 1, keyGenCount)
                    assertTrue(
                        "mesh_biometric.enc must NOT be overwritten across restart #2 + PQ + /decide",
                        File(vaultDir, "mesh_biometric.enc").readBytes().contentEquals(meshBytesBeforeRestart2)
                    )

                    // Complete erasure deletes BOTH MESH_BIOMETRIC_KEY_ALIAS and LEGACY_PQ_BIOMETRIC_INTENT_KEY_ALIAS!
                    diHwProvider.generateBiometricEcP256Key(
                        StrongBoxKeystoreManager.LEGACY_PQ_BIOMETRIC_INTENT_KEY_ALIAS,
                        ByteArray(32) { 0x11 },
                        useStrongBox = diHwProvider.isStrongBoxSupported
                    )
                    assertTrue(diHwProvider.containsAlias(StrongBoxKeystoreManager.LEGACY_PQ_BIOMETRIC_INTENT_KEY_ALIAS))
                    val activeAliasBeforeWipe = client3.activeBiometricKeyAlias
                    val wipeReport = backend.deleteAllHardwareKeysDetailed()
                    assertTrue(wipeReport.ok)
                    assertFalse(diHwProvider.containsAlias(activeAliasBeforeWipe))
                    assertFalse(diHwProvider.containsAlias(StrongBoxKeystoreManager.MESH_BIOMETRIC_KEY_ALIAS))
                    assertFalse(diHwProvider.containsAlias(StrongBoxKeystoreManager.LEGACY_PQ_BIOMETRIC_INTENT_KEY_ALIAS))
                    assertTrue("All hardware keystore entries must be wiped", keystoreEntries.isEmpty())
                }
            } finally {
                server.close()
                tempRoot.deleteRecursively()
            }
        }
    }

    @Test
    fun wave30_pureRfc8032Ed25519SignerAndNonKeyStoreJcaProviderParityForAndroid15Art() {
        // RFC 8032 §7.1 TEST 1 (empty message) & TEST 2 (1-byte 0x72 message) deterministic vectors
        val rfcSeed1 = MeshWireValidator.decodeHexOrNull(
            "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60",
            32
        )!!
        val rfcPub1 = MeshWireValidator.ed25519PublicKeyFromSeedPureRfc8032(rfcSeed1)
        assertEquals(
            "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a",
            MeshWireValidator.encodeHex(rfcPub1)
        )
        val rfcSig1 = MeshWireValidator.signEd25519PureRfc8032(rfcSeed1, ByteArray(0))
        assertEquals(
            "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b",
            MeshWireValidator.encodeHex(rfcSig1)
        )
        assertTrue(MeshWireValidator.verifyEd25519Signature(rfcPub1, ByteArray(0), rfcSig1))

        // Non-KeyStore JCA helper skips AndroidKeyStore* and cross-verifies against pure RFC 8032
        val nonKsProvider = MeshWireValidator.findNonKeyStoreEd25519Provider("KeyPairGenerator")
        assertTrue(nonKsProvider == null || !nonKsProvider.name.contains("KeyStore", ignoreCase = true))
        val kp = MeshWireValidator.generateSoftwareEd25519KeyPair()
        val msg = "selfware-android15-ed25519-provider-parity"
        val sigHex = MeshWireValidator.signSoftwareEd25519Hex(kp.private, msg)
        val rawPk = kp.public.encoded.let { it.copyOfRange(it.size - 32, it.size) }
        assertTrue(
            MeshWireValidator.verifyEd25519Signature(
                rawPk,
                msg.toByteArray(StandardCharsets.UTF_8),
                MeshWireValidator.decodeHexOrNull(sigHex, 64)!!
            )
        )
    }

    @Test
    fun wave31_crossSessionUidTxAdvanceBetweenClientRestartsReanchorsCleanlyWithoutFalseDegrade() {
        val tempRoot = Files.createTempDirectory("sw-wave31-cross-session-uid-").toFile()
        val modelsDir = File(tempRoot, "models").apply { mkdirs() }
        val vaultDir = File(tempRoot, "vault").apply { mkdirs() }
        val ksBackend = newInMemoryKeystoreBackend()

        try {
            var kernelUidTx = 0L
            val inspector = OsSocketTrafficStatsInspector {
                OsSocketWitnessSnapshot(uidTxBytes = kernelUidTx, uidRxBytes = 64L)
            }

            // Session 1: witness at uidTx = 0L -> authoritative measured_zero, then close client.
            SelfwareSubstrateClient.openForHostJniOrJvmTest(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreBackend = ksBackend,
                privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY
            ).use { c1 ->
                c1.osSocketInspector = inspector
                runBlocking(Dispatchers.IO) {
                    c1.engageAirGapHardLockBaseline(inspector)
                    val l1 = c1.recordOsTrafficStatsWitness(airGapHardLock = true, inspector = inspector)
                    assertTrue("Session 1 must reach authoritative measured_zero: $l1", l1.isAuthoritativeMeasuredZeroCloud)
                }
            }

            // Inter-session UID TX advances `0 -> 256` while no client handle is open.
            kernelUidTx = 256L

            // Session 2 on the exact same persisted vaultDir must re-anchor at 256L without latching ledgerDegraded!
            SelfwareSubstrateClient.openForHostJniOrJvmTest(
                modelsDir = modelsDir,
                vaultDir = vaultDir,
                keystoreBackend = ksBackend,
                privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY
            ).use { c2 ->
                c2.osSocketInspector = inspector
                runBlocking(Dispatchers.IO) {
                    c2.engageAirGapHardLockBaseline(inspector)
                    val l2 = c2.recordOsTrafficStatsWitness(airGapHardLock = true, inspector = inspector)
                    assertFalse("Inter-session UID TX advance must not degrade new session: $l2", l2.ledgerDegraded)
                    assertEquals(0L, l2.cloudBytesSent)
                    assertTrue("Session 2 must reach authoritative measured_zero at re-anchored 256 B: $l2", l2.isAuthoritativeMeasuredZeroCloud)

                    // Intra-session post-lock advance `256 -> 384` MUST still latch ledgerDegraded!
                    kernelUidTx = 384L
                    val leaked = c2.recordOsTrafficStatsWitness(airGapHardLock = true, inspector = inspector)
                    assertTrue("Intra-session post-lock egress must degrade ledger: $leaked", leaked.ledgerDegraded)
                    assertEquals(128L, leaked.cloudBytesSent)
                    assertFalse(leaked.isAuthoritativeMeasuredZeroCloud)
                }
            }
        } finally {
            tempRoot.deleteRecursively()
        }
    }
}

