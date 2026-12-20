package design.selfware.substrate

import design.selfware.substrate.bridge.AirGapNetworkController
import design.selfware.substrate.bridge.AndroidHardwareBiometricKeyProvisioner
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
import design.selfware.substrate.bridge.NetworkSocketOutcome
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
import javax.net.ssl.SSLServerSocket
import kotlinx.coroutines.runBlocking
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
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
    // 1. P1/P2 #5 — selfware_jni.c `snprintf` Clamping & Exact 110 JNI Exports
    // ========================================================================

    @Test
    fun jniCSnprintfClampingAndExact110AbiExportsVerified() {
        val jniFile = locateAndroidFile("app/src/main/cpp/selfware_jni.c")
        assertNotNull("Expected to locate app/src/main/cpp/selfware_jni.c", jniFile)
        val source = jniFile!!.readText(StandardCharsets.UTF_8)
        val lines = source.lines()

        val jniExportCount = lines.count { it.contains("JNIEXPORT") }
        val javaSymbolCount = lines.count { it.trimStart().startsWith("Java_design_selfware_substrate_") }
        assertEquals("ABI lock requires exact 110 JNIEXPORT declarations", 110, jniExportCount)
        assertEquals("ABI lock requires exact 110 Java_design_selfware_substrate_* symbols", 110, javaSymbolCount)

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
        val root = Files.createTempDirectory("sw_mc5_release_guard").toFile()
        try {
            val modelsDir = File(root, "models").apply { mkdirs() }
            val vaultDir = File(root, "vault").apply { mkdirs() }
            val backend = newInMemoryKeystoreBackend()

            // MC5: Attempting to construct JVM fallback twin under release posture MUST fail closed with IllegalStateException!
            try {
                SelfwareSubstrateClient.openJvmFallbackTwinForTest(
                    modelsDir = modelsDir,
                    vaultDir = vaultDir,
                    keystoreBackend = backend,
                    isReleaseBuildOverride = true
                ).close()
                fail("JVM fallback core must be prohibited under release build posture")
            } catch (expected: IllegalStateException) {
                assertTrue(
                    expected.message.orEmpty().contains("JVM fallback core is prohibited in release builds")
                )
            }
        } finally {
            root.deleteRecursively()
        }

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

            // Enroll hardware P-256 biometric key (seeds SWMV trusted_attestation_roots.enc + confirms enrollment on Host-JNI & JVM)
            val enrollResp = client.enrollHardwareBiometricIntentKey(
                deviceId = deviceId,
                biometricPubkeyUncompressedHex = enrolledBioPubHex,
                attestationRootKeyPair = attestationRootKp,
                provenance = HonestKeystoreKeyProvenance.STRONGBOX_HARDWARE
            )
            assertTrue(enrollResp.optBoolean("ok", false))
            val pqIdentity = client.getOrCreatePqIdentity()
            assertTrue(pqIdentity.optBoolean("ok", false))

            val backupReqJson = """{"scope":"all","destination":"local_vault_exports","include_preferences":true}"""

            // A. Missing BiometricIntentSigner -> ALL hardware-gated PQ & backup operations MUST fail closed!
            client.biometricIntentSigner = null
            assertThrowsSecurityException { client.exportPqRecoveryKey() }
            assertThrowsSecurityException { client.pqSplitShamirJson(thresholdM = 2, totalN = 3) }
            assertThrowsSecurityException { client.confirmExportEncryptedBackupJson(backupReqJson) }
            assertThrowsSecurityException { client.sealPqPortableBackup("{\"vault\":\"snapshot\"}") }
            assertThrowsSecurityException { client.shredPqIdentity() }

            // B. Forged P-256 proof signed by rogue key -> MUST fail closed!
            client.biometricIntentSigner = BiometricIntentSigner { challenge ->
                HardwareBiometricIntentProofBuilder.signWithP256PrivateKey(
                    privateKey = rogueBioKp.private,
                    publicKeyUncompressedHex = enrolledBioPubHex,
                    challenge = challenge,
                    provenance = HonestKeystoreKeyProvenance.STRONGBOX_HARDWARE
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

            // C2. Posture mismatch against enrolled key ('hardware_tee' vs enrolled 'strongbox') -> MUST fail closed!
            client.biometricIntentSigner = BiometricIntentSigner { challenge ->
                HardwareBiometricIntentProofBuilder.signWithP256KeyPair(
                    keyPair = enrolledBioKp,
                    challenge = challenge,
                    provenance = HonestKeystoreKeyProvenance.TEE_HARDWARE
                )
            }
            assertThrowsSecurityException { client.exportPqRecoveryKey() }

            // D. Valid hardware P-256 ECDSA proof matching enrolled key & posture -> export, Shamir split, backup seal, and shred SUCCEED!
            val observedIntents = mutableListOf<String>()
            client.biometricIntentSigner = BiometricIntentSigner { challenge ->
                observedIntents += challenge.intentKind
                HardwareBiometricIntentProofBuilder.signWithP256KeyPair(
                    keyPair = enrolledBioKp,
                    challenge = challenge,
                    provenance = HonestKeystoreKeyProvenance.STRONGBOX_HARDWARE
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

            val pqBackup = client.sealPqPortableBackup("{\"vault\":\"snapshot\"}")
            assertTrue(pqBackup.getBoolean("ok"))
            assertNotNull(pqBackup.optJSONObject("envelope"))

            val shredded = client.shredPqIdentity()
            assertTrue(shredded.getBoolean("ok"))
            assertTrue(shredded.getJSONObject("receipt").optBoolean("ram_zeroized", true))

            assertTrue(observedIntents.any { it.contains("export") })
            assertTrue(observedIntents.any { it.contains("shamir") })
            assertTrue(observedIntents.any { it.contains("backup") })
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

        // 1. Standalone `approval_card_v1` bit-for-bit transcript, SHA-256, and Ed25519 signature check
        val cardV1 = vectors.getJSONObject("approval_card_v1")
        val recomputedCardTx = MeshWireValidator.buildApprovalCardTranscriptV1(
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
            expiresAtMs = cardV1.getLong("expires_at_ms")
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
            val expectedAckTx = MeshWireValidator.buildApprovalDecideAckTranscriptV1(
                hubId = ackObj.getString("hub_id"),
                approvalId = ackObj.getString("approval_id"),
                deviceId = ackObj.getString("decided_by_device_id"),
                decision = ackObj.getString("decision"),
                payloadSha256 = ackObj.getString("payload_sha256"),
                biometricChallengeNonce = ackObj.getString("biometric_challenge_nonce"),
                serverCommitTimestampMs = ackObj.getLong("server_commit_timestamp_ms")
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

            val expectedToctouTx = MeshWireValidator.buildApprovalDecideAckToctouTranscript(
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
                serverCommitTimestampMs = ackObj.getLong("server_commit_timestamp_ms")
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
            val tx = MeshWireValidator.buildApprovalDecideAckToctouTranscript(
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
                serverCommitTimestampMs = getLong("server_commit_timestamp_ms")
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
            "invalid_toctou_mode_git_tree_sha256"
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

            val client = DeviceMeshHubClient(
                coreBridge = bridge,
                networkController = net,
                biometricProvider = bioProvider,
                clockMs = { refNowMs }
            )
            val encodedEp = java.net.URLEncoder.encode(baseEndpoint, "UTF-8")
            val pairingUri = "selfware://mesh/pair?v=1&ep=$encodedEp&pk=$desktopPkHex&sec=${"11".repeat(32)}&fp=${desktopFpHex.take(32)}"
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

    // ========================================================================
    // Helpers: Host-JNI / JVM Temporary Client, Deterministic Desktop Vectors & TLS Server
    // ========================================================================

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
            override fun loadOrCreateVaultKey32(): StrongBoxKeystoreManager.KeyProvisionResult =
                StrongBoxKeystoreManager.KeyProvisionResult(
                    key32 = keyBytes.copyOf(),
                    securityLevel = KeystoreSecurityLevel.STRONGBOX
                )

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

        val cardTx = MeshWireValidator.buildApprovalCardTranscriptV1(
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
            toctouMode = "workspace_files"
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
            commitMs: Long
        ): JSONObject {
            val ackTx = MeshWireValidator.buildApprovalDecideAckTranscriptV1(
                hubId = hubId,
                approvalId = approvalId,
                deviceId = deviceId,
                decision = decision,
                payloadSha256 = payloadSha,
                biometricChallengeNonce = nonce,
                serverCommitTimestampMs = commitMs
            )
            val ackTxSha = MeshWireValidator.sha256Hex(ackTx.toByteArray(StandardCharsets.UTF_8))
            val ackSigHex = signEd25519Hex(kp.private, ackTx)
            val toctouTx = MeshWireValidator.buildApprovalDecideAckToctouTranscript(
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
                serverCommitTimestampMs = commitMs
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

        val unattestedToctouTx = MeshWireValidator.buildApprovalDecideAckToctouTranscript(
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
            serverCommitTimestampMs = commitTimestampMs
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
}

