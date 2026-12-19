package design.selfware.substrate

import design.selfware.substrate.bridge.AirGapNetworkController
import design.selfware.substrate.bridge.AirGapNetworkException
import design.selfware.substrate.bridge.AirGapTransferPolicyController
import design.selfware.substrate.bridge.DeviceMeshHubClient
import design.selfware.substrate.bridge.HardwareApprovalAssertion
import design.selfware.substrate.bridge.LanTlsServerPin
import design.selfware.substrate.bridge.MeshPairHandshakeBundle
import design.selfware.substrate.bridge.MeshProtocolVerificationException
import design.selfware.substrate.bridge.MeshWireValidator
import design.selfware.substrate.bridge.NativeInitFailureCause
import design.selfware.substrate.bridge.NetworkSocketOutcome
import design.selfware.substrate.bridge.PinnedTlsSocketFactory
import design.selfware.substrate.bridge.PrivacyLedger
import design.selfware.substrate.bridge.PrivacyMode
import design.selfware.substrate.bridge.SelfwareCoreJni
import design.selfware.substrate.bridge.SelfwareJsonParser
import design.selfware.substrate.bridge.SelfwareSubstrateClient
import design.selfware.substrate.bridge.SovereignLanChannelValidator
import design.selfware.substrate.bridge.StrongBoxKeystoreManager
import design.selfware.substrate.bridge.VerifiedLanHttpResponse
import design.selfware.substrate.ui.ApprovalTransactionOutcome
import design.selfware.substrate.ui.LiveApprovalLifecycleState
import design.selfware.substrate.ui.MobilePendingApproval
import design.selfware.substrate.ui.ModelDoctorAxisStatus
import design.selfware.substrate.ui.ModelDoctorLiveRuntimeProbe
import design.selfware.substrate.ui.ModelDoctorWeightFileVerifier
import design.selfware.substrate.ui.RemoteApprovalTransactionCoordinator
import design.selfware.substrate.ui.SovereignModelDoctorReport
import design.selfware.substrate.ui.SovereignModelTrustBadge
import java.io.BufferedReader
import java.io.File
import java.io.InputStreamReader
import java.net.InetAddress
import java.net.URL
import java.nio.charset.StandardCharsets
import java.nio.file.Files
import java.security.KeyPairGenerator
import java.security.Signature
import java.security.spec.ECGenParameterSpec
import java.util.Base64
import java.util.concurrent.Executors
import java.util.concurrent.Future
import java.util.concurrent.TimeUnit
import javax.net.ssl.HttpsURLConnection
import javax.net.ssl.SSLHandshakeException
import javax.net.ssl.SSLServerSocket
import javax.xml.parsers.DocumentBuilderFactory
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.w3c.dom.Element

/**
 * Focused regression tests for Wave 20 Agent 46 deliverables:
 * - `B-P2-17`: `network_security_config.xml` strict loopback (`127.0.0.1`, `::1`, `localhost`, NO `10.0.2.2`),
 *   `[::1]` loopback allowance, `10.0.2.2` physical-device cleartext rejection, and `PinnedTlsSocketFactory`
 *   self-signed desktop `https://<lan-ip>:<port>` certificate/SPKI `desktopFingerprintHex` pin acceptance + wrong-pin rejection.
 * - `B-P2-7`: Typed `sw_mobile_init` diagnostics surfaced via `nativePermissionGuideJson(0L, "__last_init_error__")`
 *   (`last_init_diagnostic` / `diagnostic`: `error_code`, `detail`, `recoverable` / `retryable`).
 * - `B-P2-23`: Fail-closed release signing guard in `app/build.gradle.kts` & `AndroidManifest.xml` hygiene.
 */
class Wave20Agent46SecurityAndDiagnosticUnitTest {

    private fun resolveAppFile(relPath: String): File {
        val candidates = listOf(
            File(relPath),
            File("app", relPath),
            File("mobile/android/SelfwareSubstrate/app", relPath)
        )
        return candidates.firstOrNull { it.isFile }
            ?: error("Unable to locate '$relPath' from working directory ${File(".").absolutePath}")
    }

    @Test
    fun b_p2_17_networkSecurityConfigPermitsStrictLoopbackOnlyAndExcludes10_0_2_2() {
        val xmlFile = resolveAppFile("src/main/res/xml/network_security_config.xml")
        val doc = DocumentBuilderFactory.newInstance().newDocumentBuilder().parse(xmlFile)
        doc.documentElement.normalize()

        val baseConfigs = doc.getElementsByTagName("base-config")
        assertEquals(1, baseConfigs.length)
        val baseEl = baseConfigs.item(0) as Element
        assertEquals("false", baseEl.getAttribute("cleartextTrafficPermitted"))
        val baseCerts = baseEl.getElementsByTagName("certificates")
        assertEquals(1, baseCerts.length)
        assertEquals("system", (baseCerts.item(0) as Element).getAttribute("src"))

        val domainConfigs = doc.getElementsByTagName("domain-config")
        assertEquals(1, domainConfigs.length)
        val domainConfigEl = domainConfigs.item(0) as Element
        assertEquals("true", domainConfigEl.getAttribute("cleartextTrafficPermitted"))

        val domainNodes = domainConfigEl.getElementsByTagName("domain")
        val allowedCleartextDomains = mutableSetOf<String>()
        for (i in 0 until domainNodes.length) {
            val dEl = domainNodes.item(i) as Element
            assertEquals(
                "Loopback cleartext domain must set includeSubdomains=\"false\"",
                "false",
                dEl.getAttribute("includeSubdomains")
            )
            allowedCleartextDomains += dEl.textContent.trim()
        }
        assertEquals(setOf("127.0.0.1", "::1", "localhost"), allowedCleartextDomains)
        assertFalse(
            "10.0.2.2 is a routable RFC-1918 LAN IP on real physical networks and MUST NOT appear in production network_security_config.xml",
            "10.0.2.2" in allowedCleartextDomains
        )
    }

    @Test
    fun b_p2_17_ipv6LoopbackAllowedWhile10_0_2_2RejectedOnPhysicalDeviceMode() {
        assertTrue(SelfwareCoreJni.isStrictLoopbackHost("127.0.0.1"))
        assertTrue(SelfwareCoreJni.isStrictLoopbackHost("::1"))
        assertTrue(SelfwareCoreJni.isStrictLoopbackHost("[::1]"))
        assertTrue(SelfwareCoreJni.isStrictLoopbackHost("[0:0:0:0:0:0:0:1]"))
        assertTrue(SelfwareCoreJni.isStrictLoopbackHost("localhost"))

        assertFalse(SelfwareCoreJni.isStrictLoopbackHost("10.0.2.2"))
        assertFalse(SelfwareCoreJni.isStrictLoopbackHost("192.168.1.50"))
        assertFalse(SelfwareCoreJni.isStrictLoopbackHost("[::ffff:127.0.0.1]"))
        assertFalse(SelfwareCoreJni.isStrictLoopbackHost("[::ffff:10.0.2.2]"))
        assertFalse(SelfwareCoreJni.isStrictLoopbackHost("[::1%lo0]"))

        val loopbackResolver: (String) -> Array<InetAddress> = { host ->
            assertEquals("localhost", host)
            arrayOf(
                InetAddress.getByName("127.0.0.1"),
                InetAddress.getByName("[::1]")
            )
        }
        assertTrue(
            SelfwareCoreJni.isCleartextOrPinnedLanEndpointPermitted(
                rawUrl = "http://[::1]:8788/health",
                physicalDeviceMode = true,
                dnsResolver = loopbackResolver
            )
        )
        assertTrue(
            SelfwareCoreJni.isCleartextOrPinnedLanEndpointPermitted(
                rawUrl = "http://127.0.0.1:8788/health",
                physicalDeviceMode = true,
                dnsResolver = loopbackResolver
            )
        )
        assertTrue(
            SelfwareCoreJni.isCleartextOrPinnedLanEndpointPermitted(
                rawUrl = "http://localhost:8788/health",
                physicalDeviceMode = true,
                dnsResolver = loopbackResolver
            )
        )

        // 10.0.2.2 MUST be rejected over cleartext HTTP on physical-device mode (production default)!
        assertFalse(
            "10.0.2.2 must be rejected over cleartext HTTP in physical-device mode",
            SelfwareCoreJni.isCleartextOrPinnedLanEndpointPermitted(
                rawUrl = "http://10.0.2.2:8788/api/mesh/pair",
                physicalDeviceMode = true
            )
        )
        assertFalse(
            SelfwareCoreJni.isCleartextOrPinnedLanEndpointPermitted(
                rawUrl = "http://192.168.1.50:8788/api/mesh/pair",
                physicalDeviceMode = true
            )
        )

        // Poisoned localhost DNS rebinding to 10.0.2.2 must also fail closed over cleartext HTTP!
        assertFalse(
            SelfwareCoreJni.isCleartextOrPinnedLanEndpointPermitted(
                rawUrl = "http://localhost:8788/health",
                physicalDeviceMode = true,
                dnsResolver = { arrayOf(InetAddress.getByName("10.0.2.2")) }
            )
        )

        // AirGapNetworkController, DeviceMeshHubClient, and meshParsePairingUri allow [::1] loopback
        // while rejecting cleartext 10.0.2.2!
        val net = AirGapNetworkController(initiallyHardLocked = false)
        val pinnedV6Http = net.resolveAndPinMeshUrl("http://[::1]:8788/api/mesh/pair")
        assertEquals("http://[::1]:8788/api/mesh/pair", pinnedV6Http.pinnedUrl.toString())
        val pinnedV6Https = net.resolveAndPinMeshUrl("https://[::1]:8788/api/mesh/pair")
        assertEquals("https://[::1]:8788/api/mesh/pair", pinnedV6Https.pinnedUrl.toString())

        assertThrows(AirGapNetworkException.InvalidEndpointUrl::class.java) {
            net.resolveAndPinMeshUrl("http://10.0.2.2:8788/api/mesh/pair")
        }

        val edKp = KeyPairGenerator.getInstance("Ed25519").generateKeyPair()
        val pkBytes = edKp.public.encoded.takeLast(32).toByteArray()
        val pkHex = MeshWireValidator.encodeHex(pkBytes)
        val fpHex = MeshWireValidator.sha256Hex(pkBytes)
        val secHex = "42".repeat(32)

        val v6QrUri = "selfware://mesh/pair?v=1&ep=http%3A%2F%2F%5B%3A%3A1%5D%3A8788&pk=$pkHex&sec=$secHex&fp=$fpHex"
        val parsedV6 = SelfwareCoreJni.meshParsePairingUri(v6QrUri, 1_760_000_000_000L)
        assertEquals("sovereign_loopback", parsedV6.privacyTier)
        assertEquals("http://[::1]:8788", parsedV6.endpoint)

        val stagedV6 = DeviceMeshHubClient.parseQrPinnedPendingSessionOrThrow(v6QrUri, "seeker-v6-01")
        assertTrue(stagedV6.hasValidPinnedDesktopPubkey)
        assertEquals("http://[::1]:8788", stagedV6.endpoint)

        val cleartext10QrUri = "selfware://mesh/pair?v=1&ep=http%3A%2F%2F10.0.2.2%3A8788&pk=$pkHex&sec=$secHex&fp=$fpHex"
        assertThrows(IllegalArgumentException::class.java) {
            SelfwareCoreJni.meshParsePairingUri(cleartext10QrUri, 1_760_000_000_000L)
        }
        assertThrows(IllegalStateException::class.java) {
            DeviceMeshHubClient.parseQrPinnedPendingSessionOrThrow(cleartext10QrUri, "seeker-v6-01")
        }
    }

    @Test
    fun b_p2_17_pinnedTlsSocketFactoryAcceptsSelfSignedDesktopCertAndSpkiPinsAndRejectsWrongPin() {
        val tlsBundle = TestAndroidKeyAttestationChainBuilder.buildSelfSignedLanTlsBundle(
            commonName = "selfware-desktop-lan",
            ipSans = listOf("192.168.1.50", "127.0.0.1", "::1")
        )
        val serverSocket = tlsBundle.serverSslContext.serverSocketFactory
            .createServerSocket(0, 8, InetAddress.getByName("127.0.0.1")) as SSLServerSocket
        val executor = Executors.newCachedThreadPool()

        fun serveSingleHttpsExchange(): Future<Unit> = executor.submit<Unit> {
            serverSocket.accept().use { client ->
                client.soTimeout = 5_000
                val reader = BufferedReader(InputStreamReader(client.getInputStream(), StandardCharsets.US_ASCII))
                // Consume HTTP request headers
                while (true) {
                    val line = reader.readLine() ?: break
                    if (line.isEmpty()) break
                }
                val body = """{"ok":true,"status":"paired"}"""
                val resp = buildString {
                    append("HTTP/1.1 200 OK\r\n")
                    append("Content-Type: application/json\r\n")
                    append("Content-Length: ${body.length}\r\n")
                    append("Connection: close\r\n\r\n")
                    append(body)
                }
                client.getOutputStream().write(resp.toByteArray(StandardCharsets.US_ASCII))
                client.getOutputStream().flush()
            }
        }

        try {
            val port = serverSocket.localPort
            val loopbackAddr = InetAddress.getByName("127.0.0.1")

            // 1. Self-signed certificate DER SHA-256 matching QR-pinned `desktopFingerprintHex`
            //    for `https://192.168.1.50:<port>` -> ACCEPTED without public CA!
            val f1 = serveSingleHttpsExchange()
            val certPinnedFactory = PinnedTlsSocketFactory(
                desktopFingerprintHex = tlsBundle.certSha256Hex,
                expectedHost = "192.168.1.50",
                pinnedAddress = loopbackAddr
            )
            certPinnedFactory.createSocket("192.168.1.50", port).use { tlsSock ->
                val req = "POST /api/mesh/pair HTTP/1.1\r\nHost: 192.168.1.50:$port\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                tlsSock.getOutputStream().write(req.toByteArray(StandardCharsets.US_ASCII))
                tlsSock.getOutputStream().flush()
                val resp = tlsSock.getInputStream().readBytes().toString(StandardCharsets.UTF_8)
                assertTrue("Expected HTTP 200 OK over pinned TLS socket, got: $resp", resp.startsWith("HTTP/1.1 200 OK"))
                assertTrue(resp.contains("\"paired\""))
            }
            f1.get(5, TimeUnit.SECONDS)

            // 2. Self-signed SPKI DER SHA-256 matching QR-pinned `desktopFingerprintHex`
            //    (via QrPinnedPendingMeshSession.lanTlsPin + HttpsURLConnection) -> ACCEPTED!
            val edKp = KeyPairGenerator.getInstance("Ed25519").generateKeyPair()
            val desktopEdPkHex = MeshWireValidator.encodeHex(edKp.public.encoded.takeLast(32).toByteArray())
            val qrUriWithSpkiFp =
                "selfware://mesh/pair?v=1&ep=https%3A%2F%2F127.0.0.1%3A$port&pk=$desktopEdPkHex&sec=${"11".repeat(32)}&fp=${tlsBundle.spkiSha256Hex}"
            val staged = DeviceMeshHubClient.parseQrPinnedPendingSessionOrThrow(qrUriWithSpkiFp, "seeker-tls-pin")

            val f2 = serveSingleHttpsExchange()
            val spkiPinnedFactory = PinnedTlsSocketFactory(
                pin = staged.lanTlsPin,
                expectedHost = "127.0.0.1",
                pinnedAddress = loopbackAddr
            )
            val conn2 = (URL("https://127.0.0.1:$port/api/mesh/pair").openConnection() as HttpsURLConnection).apply {
                spkiPinnedFactory.installOnConnection(this)
                connectTimeout = 5_000
                readTimeout = 5_000
            }
            try {
                assertEquals(200, conn2.responseCode)
                val body = conn2.inputStream.use { it.readBytes().toString(StandardCharsets.UTF_8) }
                assertTrue(body.contains("\"paired\""))
            } finally {
                conn2.disconnect()
            }
            f2.get(5, TimeUnit.SECONDS)

            // 3. Wrong `desktopFingerprintHex` pin -> REJECTED fail-closed during TLS handshake!
            val f3 = executor.submit<Unit> {
                runCatching {
                    serverSocket.accept().use { client ->
                        client.soTimeout = 3_000
                        client.getInputStream().read()
                    }
                }
            }
            val wrongPinnedFactory = PinnedTlsSocketFactory(
                desktopFingerprintHex = "aa".repeat(32),
                expectedHost = "192.168.1.50",
                pinnedAddress = loopbackAddr
            )
            assertThrows(SSLHandshakeException::class.java) {
                wrongPinnedFactory.createSocket("192.168.1.50", port).close()
            }
            runCatching { f3.get(3, TimeUnit.SECONDS) }
        } finally {
            runCatching { serverSocket.close() }
            executor.shutdownNow()
        }
    }

    @Test
    fun b_p2_7_typedSwMobileInitDiagnosticsParseRustDiagnosticAndLastInitDiagnosticEnvelopes() {
        try {
            // 1. Exact Rust `sw_mobile_permission_guide_json(0L, "__last_init_error__")` envelope (`diagnostic` nested key)
            val rustWireCases = listOf(
                Triple("weak_or_example_key", NativeInitFailureCause.WEAK_OR_EXAMPLE_KEY, false),
                Triple("key_auth_failed", NativeInitFailureCause.KEY_AUTH_FAILED, false),
                Triple("downgrade_blocked", NativeInitFailureCause.DOWNGRADE_BLOCKED, false),
                Triple("migration_failed", NativeInitFailureCause.MIGRATION_FAILED, false),
                Triple("corrupt_ledger", NativeInitFailureCause.CORRUPT_LEDGER, false),
                Triple("corrupt_vault", NativeInitFailureCause.CORRUPT_VAULT, false),
                Triple("invalid_path", NativeInitFailureCause.INVALID_PATH, true),
                Triple("internal_panic", NativeInitFailureCause.INTERNAL_PANIC, false)
            )
            for ((code, expectedCause, expectedRecoverable) in rustWireCases) {
                SelfwareCoreJni.nativeLastInitErrorProbeOverride = {
                    JSONObject()
                        .put("ok", true)
                        .put("query", "__last_init_error__")
                        .put("has_error", true)
                        .put(
                            "diagnostic",
                            JSONObject()
                                .put("error_code", code)
                                .put("failed_phase", "vault_open")
                                .put("retryable", expectedRecoverable)
                                .put("remediation", "Actionable remediation for $code")
                                .put("detail", "Detailed native failure for $code")
                        )
                        .put("error_code", code)
                        .put("failed_phase", "vault_open")
                        .put("retryable", expectedRecoverable)
                        .put("remediation", "Actionable remediation for $code")
                        .toString()
                }
                val ex = SelfwareCoreJni.queryLastNativeInitFailure()
                assertEquals(expectedCause, ex.causeKind)
                assertEquals(code, ex.errorCode)
                assertEquals("Detailed native failure for $code", ex.detail)
                assertEquals(expectedRecoverable, ex.recoverable)
                assertEquals("vault_open", ex.failedPhase)
                assertEquals("Actionable remediation for $code", ex.remediation)
                assertTrue(ex.message!!.contains("[$code]"))
                assertTrue(ex.message!!.contains("Detailed native failure for $code"))

                val diag = SelfwareCoreJni.queryLastNativeInitDiagnostic()
                assertEquals(code, diag.errorCode)
                assertEquals("Detailed native failure for $code", diag.detail)
                assertEquals(expectedRecoverable, diag.recoverable)
            }

            // 2. `last_init_diagnostic` envelope with explicit `recoverable: true`
            SelfwareCoreJni.nativeLastInitErrorProbeOverride = {
                JSONObject()
                    .put("ok", true)
                    .put(
                        "last_init_diagnostic",
                        JSONObject()
                            .put("error_code", "invalid_path")
                            .put("detail", "Vault path contains a symlink component")
                            .put("recoverable", true)
                    )
                    .toString()
            }
            val lastDiagEx = SelfwareCoreJni.queryLastNativeInitFailure()
            assertEquals(NativeInitFailureCause.INVALID_PATH, lastDiagEx.causeKind)
            assertEquals("invalid_path", lastDiagEx.errorCode)
            assertEquals("Vault path contains a symlink component", lastDiagEx.detail)
            assertTrue(lastDiagEx.recoverable)

            // 3. `has_error == false` with JSON `null` fields MUST NOT surface literal `"null"` as errorCode!
            SelfwareCoreJni.nativeLastInitErrorProbeOverride = {
                """{"ok":true,"query":"__last_init_error__","has_error":false,"diagnostic":null,"error_code":null,"failed_phase":null,"retryable":null,"remediation":null}"""
            }
            val emptyDiagEx = SelfwareCoreJni.queryLastNativeInitFailure("Fallback null handle msg")
            assertEquals(NativeInitFailureCause.UNKNOWN, emptyDiagEx.causeKind)
            assertEquals("unknown_init_error", emptyDiagEx.errorCode)
            assertEquals("Fallback null handle msg", emptyDiagEx.detail)
            assertFalse(emptyDiagEx.recoverable)
            assertNull(emptyDiagEx.failedPhase)
        } finally {
            SelfwareCoreJni.nativeLastInitErrorProbeOverride = null
        }
    }

    @Test
    fun b_p2_23_buildGradleEnforcesFailClosedReleaseSigningGateAndManifestHygiene() {
        val gradleKts = resolveAppFile("build.gradle.kts").readText(StandardCharsets.UTF_8)
        assertTrue(gradleKts.contains("SELFWARE_REQUIRE_RELEASE_SIGNING"))
        assertTrue(gradleKts.contains("refs/tags/"))
        assertTrue(gradleKts.contains("SELFWARE_UPLOAD_STORE_FILE"))
        assertTrue(gradleKts.contains("GradleException"))
        assertTrue(gradleKts.contains("assembleRelease"))
        assertTrue(gradleKts.contains("bundleRelease"))
        assertTrue(gradleKts.contains("packageRelease"))

        val manifestFile = resolveAppFile("src/main/AndroidManifest.xml")
        val manifestText = manifestFile.readText(StandardCharsets.UTF_8)
        assertTrue(manifestText.contains("android:usesCleartextTraffic=\"false\""))
        assertTrue(manifestText.contains("android:networkSecurityConfig=\"@xml/network_security_config\""))
        assertTrue(manifestText.contains("android:allowBackup=\"false\""))
        assertFalse(manifestText.contains("ACCESS_FINE_LOCATION"))
        assertFalse(manifestText.contains("ACCESS_COARSE_LOCATION"))
    }

    private fun resolveRepoFixtureOrNull(relFromRepoRoot: String): File? {
        val candidates = listOf(
            File(relFromRepoRoot),
            File("..", relFromRepoRoot),
            File("../..", relFromRepoRoot),
            File("../../..", relFromRepoRoot),
            File("../../../..", relFromRepoRoot)
        )
        return candidates.firstOrNull { it.isFile }
    }

    @Test
    fun p1_5_sharedGoldenVectorV2ConformanceAndStrictToctouAndDenyAttestationRules() {
        // 1. Strict `toctou_mode` enum check: reject `git_tree_sha256` and any unknown mode!
        assertEquals("workspace_files", MeshWireValidator.requireCanonicalToctouMode("workspace_files"))
        assertEquals("closure", MeshWireValidator.requireCanonicalToctouMode("Closure"))
        assertEquals("none", MeshWireValidator.requireCanonicalToctouMode(" NONE "))
        assertThrows(IllegalArgumentException::class.java) {
            MeshWireValidator.requireCanonicalToctouMode("git_tree_sha256")
        }
        assertThrows(IllegalArgumentException::class.java) {
            MeshWireValidator.buildDecideAckTranscript(
                approvalId = "appr_12345",
                deviceId = "iphone-16-pro",
                decision = "once",
                permissionAnswer = "once",
                payloadSha256 = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
                toctouMode = "git_tree_sha256",
                toctouVerified = true,
                workspaceToctouVerified = true,
                closureToctouVerified = false,
                idempotentReplay = false,
                hardwareAttestationVerified = true,
                decidedAtUnixMs = 1_780_000_250L,
                cloudBytesSent = 0L
            )
        }

        // Exact cross-language transcript match with crates/selfware-mobile/src/ed25519_mesh.rs:8879
        val rustCanonicalClosureTx = MeshWireValidator.buildDecideAckTranscript(
            approvalId = "appr_12345",
            deviceId = "iphone-16-pro",
            decision = "Once",
            permissionAnswer = "Once",
            payloadSha256 = "0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF",
            toctouMode = "Closure",
            toctouVerified = true,
            workspaceToctouVerified = false,
            closureToctouVerified = true,
            idempotentReplay = false,
            hardwareAttestationVerified = true,
            decidedAtUnixMs = 1_780_000_250L,
            cloudBytesSent = 0L
        )
        assertEquals(
            "selfware-mesh-decide-ack:v2:appr_12345:iphone-16-pro:once:once:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef:closure:true:false:true:false:true:1780000250:0",
            rustCanonicalClosureTx
        )

        // 2. Shared cross-language golden fixture (`tests/fixtures/mesh_protocol_golden_vectors_v2.json`)
        val goldenFile = resolveRepoFixtureOrNull("tests/fixtures/mesh_protocol_golden_vectors_v2.json")
        assertNotNull(
            "Expected shared repo golden vector fixture tests/fixtures/mesh_protocol_golden_vectors_v2.json",
            goldenFile
        )
        val golden = JSONObject(goldenFile!!.readText(StandardCharsets.UTF_8))
        assertEquals("selfware_mesh_golden_vectors_v2", golden.getString("schema_version"))

        val desktopPkHex = golden.getString("desktop_public_key_hex")
        val desktopFpHex = golden.getString("desktop_fingerprint_hex")
        val deviceId = golden.getString("device_id")
        val devicePkHex = golden.getString("device_public_key_hex")
        val desktopPkBytes = requireNotNull(MeshWireValidator.decodeHexOrNull(desktopPkHex, 32))
        assertEquals(desktopFpHex, MeshWireValidator.sha256Hex(desktopPkBytes))

        // 2a. Pair Ack v1 & v2 golden vectors
        val pairV1 = golden.getJSONObject("pair_ack_v1")
        val pairV1Ts = pairV1.getLong("timestamp_ms")
        assertEquals(
            pairV1.getString("transcript"),
            MeshWireValidator.buildPairedAckTranscript(deviceId, devicePkHex, pairV1Ts)
        )
        val handshakeV1 = MeshPairHandshakeBundle(
            endpoint = "https://127.0.0.1:8788",
            pairUrl = "https://127.0.0.1:8788/api/mesh/pair",
            desktopPublicKeyHex = desktopPkHex,
            desktopFingerprintHex = desktopFpHex,
            deviceId = deviceId,
            devicePublicKeyHex = devicePkHex,
            deviceFingerprintHex = golden.getString("device_fingerprint_hex"),
            totpCode = "000000",
            timestampMs = pairV1Ts,
            requestBodyJson = "{}"
        )
        val verifiedPairV1 = SelfwareJsonParser.parseAndVerifyMeshPairServerAck(
            json = pairV1.getJSONObject("response_json").toString(),
            expectedHandshake = handshakeV1
        )
        assertEquals("paired", verifiedPairV1.status)
        assertEquals(pairV1.getString("desktop_signature_hex"), verifiedPairV1.desktopSignatureHex)

        val pairV2 = golden.getJSONObject("pair_ack_v2")
        val pairV2Ts = pairV2.getLong("timestamp_ms")
        val pairV2Nonce = pairV2.getString("request_challenge_nonce")
        assertEquals(
            pairV2.getString("transcript"),
            MeshWireValidator.buildPairedAckTranscriptV2(deviceId, devicePkHex, pairV2Ts, pairV2Nonce)
        )
        val verifiedPairV2 = SelfwareJsonParser.parseAndVerifyMeshPairServerAck(
            json = pairV2.getJSONObject("response_json").toString(),
            expectedHandshake = handshakeV1.copy(timestampMs = pairV2Ts),
            expectedRequestChallengeNonceHex = pairV2Nonce
        )
        assertEquals("paired", verifiedPairV2.status)
        assertEquals(pairV2.getString("desktop_signature_hex"), verifiedPairV2.desktopSignatureHex)

        // 2b. Poll Ack v1 golden vector
        val pollV1 = golden.getJSONObject("poll_ack_v1")
        val pollReqTs = pollV1.getLong("request_ts_ms")
        val polledAtMs = pollV1.getLong("polled_at_unix_ms")
        val verifiedPoll = SelfwareJsonParser.parseAndVerifyMeshPollApprovalsEnvelope(
            json = pollV1.getJSONObject("response_json").toString(),
            expectedDeviceId = deviceId,
            requestTimestampMs = pollReqTs,
            expectedDesktopPublicKeyHex = desktopPkHex,
            nowUnixMs = polledAtMs
        )
        assertEquals(2, verifiedPoll.count)
        assertEquals(
            pollV1.getString("approvals_digest_sha256"),
            MeshWireValidator.computeApprovalsDigestSha256Hex(verifiedPoll.approvals)
        )
        assertEquals(
            pollV1.getString("transcript"),
            MeshWireValidator.buildPollAckTranscript(
                deviceId = deviceId,
                requestTsMs = pollReqTs,
                polledAtUnixMs = polledAtMs,
                count = verifiedPoll.count,
                approvalsDigestSha256Lower = pollV1.getString("approvals_digest_sha256")
            )
        )

        // 2c. Positive `/decide` v2 golden vectors (`workspace_files`, `closure`, and `deny`)
        for (vectorKey in listOf("decide_ack_v2_once_workspace", "decide_ack_v2_once_closure", "decide_ack_v2_deny")) {
            val vec = golden.getJSONObject(vectorKey)
            val builtTx = MeshWireValidator.buildDecideAckTranscript(
                approvalId = vec.getString("approval_id"),
                deviceId = deviceId,
                decision = vec.getString("decision"),
                permissionAnswer = vec.getString("permission_answer"),
                payloadSha256 = vec.getString("payload_sha256"),
                toctouMode = vec.getString("toctou_mode"),
                toctouVerified = vec.getBoolean("toctou_verified"),
                workspaceToctouVerified = vec.getBoolean("workspace_toctou_verified"),
                closureToctouVerified = vec.getBoolean("closure_toctou_verified"),
                idempotentReplay = false,
                hardwareAttestationVerified = vec.getBoolean("hardware_attestation_verified"),
                decidedAtUnixMs = vec.getLong("decided_at_unix_ms"),
                cloudBytesSent = vec.getLong("cloud_bytes_sent")
            )
            assertEquals("Transcript mismatch for $vectorKey", vec.getString("transcript"), builtTx)

            val verifiedDecide = SelfwareJsonParser.parseAndVerifyMeshDecideAckEnvelope(
                json = vec.getJSONObject("response_json").toString(),
                expectedApprovalId = vec.getString("approval_id"),
                expectedPayloadSha256 = vec.getString("payload_sha256"),
                requestedDecision = vec.getString("decision"),
                approvalExpiresAtUnixMs = vec.getLong("expires_at_ms"),
                nowUnixMs = vec.getLong("decided_at_unix_ms") + 10L,
                expectedDeviceId = deviceId,
                expectedDesktopPublicKeyHex = desktopPkHex,
                requireDesktopSignature = true
            )
            assertEquals(vec.getString("decision"), verifiedDecide.decision)
            assertTrue(verifiedDecide.hardwareAttestationVerified)
            assertTrue(verifiedDecide.biometricVerified)
        }

        // 2d. Shared negative vectors MUST fail closed (`deny_with_false_hardware_attestation` & `invalid_toctou_mode_git_tree_sha256`)
        val neg = golden.getJSONObject("negative_vectors")
        for (negKey in listOf("deny_with_false_hardware_attestation", "invalid_toctou_mode_git_tree_sha256")) {
            val badVec = neg.getJSONObject(negKey)
            assertThrows(
                "Negative golden vector '$negKey' must fail closed",
                IllegalStateException::class.java
            ) {
                SelfwareJsonParser.parseAndVerifyMeshDecideAckEnvelope(
                    json = badVec.getJSONObject("response_json").toString(),
                    expectedApprovalId = badVec.getString("approval_id"),
                    expectedPayloadSha256 = badVec.getString("payload_sha256"),
                    requestedDecision = badVec.getString("decision"),
                    approvalExpiresAtUnixMs = badVec.getLong("expires_at_ms"),
                    nowUnixMs = badVec.getLong("decided_at_unix_ms") + 10L,
                    expectedDeviceId = deviceId,
                    expectedDesktopPublicKeyHex = desktopPkHex,
                    requireDesktopSignature = true
                )
            }
        }

        // Also reject `"deny"` when `biometric_verified == false` (or omitted) even if `hardware_attestation_verified == true`!
        val denyMissingBioJson = JSONObject(
            golden.getJSONObject("decide_ack_v2_deny").getJSONObject("response_json").toString()
        ).apply {
            put("biometric_verified", false)
        }.toString()
        val validDenyVec = golden.getJSONObject("decide_ack_v2_deny")
        assertThrows(IllegalStateException::class.java) {
            SelfwareJsonParser.parseAndVerifyMeshDecideAckEnvelope(
                json = denyMissingBioJson,
                expectedApprovalId = validDenyVec.getString("approval_id"),
                expectedPayloadSha256 = validDenyVec.getString("payload_sha256"),
                requestedDecision = "deny",
                approvalExpiresAtUnixMs = validDenyVec.getLong("expires_at_ms"),
                nowUnixMs = validDenyVec.getLong("decided_at_unix_ms") + 10L,
                expectedDeviceId = deviceId,
                expectedDesktopPublicKeyHex = desktopPkHex,
                requireDesktopSignature = true
            )
        }
    }

    @Test
    fun p0_1_p0_2_and_p1_4_unmeasuredDefaultLedgerNoSwallowedOutcomeErrorsAndHardenedControlPlaneDecide() {
        val tempDir = Files.createTempDirectory("sw_ag53_p0_1_2_p1_4").toFile()
        try {
            // 1. P0 #2: Default PrivacyLedger has `cloudBytesMeasured == false`, `txAccountingBasis == "zero_egress_blocked"`,
            // `osSocketPosture == "unmeasured"`, and NEVER renders `"MEASURED 0 B"`!
            val defaultLedger = PrivacyLedger(
                privacyMode = PrivacyMode.SOVEREIGN_DEVICE_ONLY,
                airGapLocked = true,
                cloudBytesSent = 0L,
                lanBytesSent = 0L,
                activeModels = emptyList()
            )
            assertFalse(defaultLedger.cloudBytesMeasured)
            assertEquals("zero_egress_blocked", defaultLedger.txAccountingBasis)
            assertEquals("unmeasured", defaultLedger.osSocketPosture)
            assertFalse(defaultLedger.cloudBytesDisplay.contains("MEASURED 0 B", ignoreCase = true))
            assertEquals("UNMEASURED", defaultLedger.cloudBytesDisplay)

            val freshFfiLedger = SelfwareJsonParser.parsePrivacyLedger(
                """
                {
                  "ok": true,
                  "tx_accounting_basis": "zero_egress_blocked",
                  "ledger_degraded": false,
                  "ledger": {
                    "privacy_mode": "sovereign_device_only",
                    "air_gap_locked": true,
                    "cloud_bytes_sent": 0,
                    "lan_bytes_sent": 0,
                    "lan_bytes_received": 0,
                    "os_socket_posture": "unmeasured",
                    "os_socket_measurement_state": { "state": "unmeasured_platform" },
                    "tx_accounting_basis": "zero_egress_blocked",
                    "total_estimated_header_tx_bytes": 0,
                    "total_measured_body_tx_bytes": 0
                  }
                }
                """.trimIndent()
            )
            assertFalse(freshFfiLedger.isFailClosedBlocked)
            assertFalse(freshFfiLedger.cloudBytesMeasured)
            assertEquals("zero_egress_blocked", freshFfiLedger.txAccountingBasis)
            assertEquals("unmeasured", freshFfiLedger.osSocketPosture)
            assertEquals("UNMEASURED", freshFfiLedger.cloudBytesDisplay)

            val measuredLanLedger = SelfwareJsonParser.parsePrivacyLedger(
                """
                {
                  "ok": true,
                  "ledger_degraded": false,
                  "ledger": {
                    "privacy_mode": "allow_private_lan_pairing",
                    "air_gap_locked": false,
                    "cloud_bytes_sent": 0,
                    "lan_bytes_sent": 640,
                    "lan_bytes_received": 320,
                    "os_socket_posture": "measured_lan_or_pinned_only",
                    "tx_accounting_basis": "estimated_headers_measured_body",
                    "total_estimated_header_tx_bytes": 180,
                    "total_measured_body_tx_bytes": 460
                  }
                }
                """.trimIndent()
            )
            assertTrue(measuredLanLedger.cloudBytesMeasured)
            assertEquals(180L, measuredLanLedger.estimatedHeaderTxBytes)
            assertEquals(460L, measuredLanLedger.measuredBodyTxBytes)
            assertEquals("estimated_headers_measured_body", measuredLanLedger.txAccountingBasis)
            assertEquals("measured_lan_or_pinned_only", measuredLanLedger.osSocketPosture)

            // 2. P0 #1: Non-protocol serde/FFI errors in `recordNetworkOutcome` (even with `ledger_degraded: false`!)
            // MUST mark `client.ledgerDegraded = true` and NEVER be swallowed!
            val serdeFailClient = SelfwareSubstrateClient.createForJvmContractTest(
                modelsDir = File(tempDir, "serde_models"),
                vaultDir = File(tempDir, "serde_vault")
            ) { _, _ -> null }
            serdeFailClient.nativeRecordNetworkOutcomeOverride = { _, _ ->
                """{"ok":false,"error":"invalid network outcome JSON: unknown variant","ledger_degraded":false}"""
            }
            assertThrows(IllegalStateException::class.java) {
                serdeFailClient.recordNetworkOutcome(
                    NetworkSocketOutcome(
                        purpose = "mesh_poll_approvals",
                        url = "https://192.168.1.50:8788/api/mesh/approvals",
                        method = "GET"
                    )
                )
            }
            assertTrue(
                "Serde/FFI error in recordNetworkOutcome must mark ledgerDegraded = true",
                serdeFailClient.ledgerDegraded
            )

            // 3. P1 #4: ControlPlane `RemoteApprovalTransactionCoordinator` routes HTTP-200 `/decide` response
            // through `coreBridge.recordNetworkOutcome` (`decideResponseJson` + expected bindings) BEFORE removing card!
            val goldenFile = requireNotNull(resolveRepoFixtureOrNull("tests/fixtures/mesh_protocol_golden_vectors_v2.json"))
            val golden = JSONObject(goldenFile.readText(StandardCharsets.UTF_8))
            val wsVec = golden.getJSONObject("decide_ack_v2_once_workspace")
            val desktopPkHex = golden.getString("desktop_public_key_hex")
            val deviceId = golden.getString("device_id")

            val diffText = "- fn old() {}\n+ fn new() {}"
            val cardSha = SovereignLanChannelValidator.computeApprovalPayloadSha256("file_edit", diffText)
            val nowMs = 1_780_000_210_000L
            val expiresMs = nowMs + 180_000L
            val desktopEdKp = KeyPairGenerator.getInstance("Ed25519").generateKeyPair()
            val liveDesktopPkBytes = desktopEdKp.public.encoded.takeLast(32).toByteArray()
            val liveDesktopPkHex = MeshWireValidator.encodeHex(liveDesktopPkBytes)
            val liveDesktopFpHex = MeshWireValidator.sha256Hex(liveDesktopPkBytes)
            val card = MobilePendingApproval(
                approvalId = wsVec.getString("approval_id"),
                toolName = "file_edit",
                riskLabel = "[writes workspace]",
                summary = "Verify hardened ControlPlane decide FFI routing",
                diffOrPreview = diffText,
                payloadSha256 = cardSha,
                serverNonce = "11223344556677889900aabbccddeeff",
                biometricChallengeNonce = "11223344556677889900aabbccddeeff",
                createdAtMs = nowMs - 5_000L,
                expiresAtMs = expiresMs,
                isLocalPreview = false
            )
            val ecKp = KeyPairGenerator.getInstance("EC").apply {
                initialize(ECGenParameterSpec("secp256r1"))
            }.generateKeyPair()
            val approvalChallengeBytes = StrongBoxKeystoreManager.canonicalApprovalChallengeBytes(
                approvalId = card.approvalId,
                decision = "once",
                nonce = card.effectiveNonce,
                payloadSha256 = card.payloadSha256
            )
            val hwSigBytes = Signature.getInstance(StrongBoxKeystoreManager.ECDSA_SHA256_ALGORITHM).apply {
                initSign(ecKp.private)
                update(approvalChallengeBytes)
            }.sign()
            val hwAssertion = HardwareApprovalAssertion(
                signatureBase64 = Base64.getEncoder().encodeToString(hwSigBytes),
                publicKeyBase64 = Base64.getEncoder().encodeToString(ecKp.public.encoded),
                nonce = card.effectiveNonce,
                payloadSha256 = card.payloadSha256,
                provenance = StrongBoxKeystoreManager.KeyProvenance.HARDWARE_STRONGBOX,
                approvalId = card.approvalId,
                decision = "once",
                timestampMs = nowMs
            )

            val decideTx = MeshWireValidator.buildDecideAckTranscript(
                approvalId = card.approvalId,
                deviceId = deviceId,
                decision = "once",
                permissionAnswer = "once",
                payloadSha256 = cardSha,
                toctouMode = "workspace_files",
                toctouVerified = true,
                workspaceToctouVerified = true,
                closureToctouVerified = false,
                idempotentReplay = false,
                hardwareAttestationVerified = true,
                decidedAtUnixMs = nowMs,
                cloudBytesSent = 0L
            )
            val decideDesktopSigHex = MeshWireValidator.encodeHex(
                Signature.getInstance("Ed25519").apply {
                    initSign(desktopEdKp.private)
                    update(decideTx.toByteArray(StandardCharsets.UTF_8))
                }.sign()
            )
            val decideRespBody = JSONObject()
                .put("status", "decided")
                .put("approval_id", card.approvalId)
                .put("decision", "once")
                .put("permission_answer", "once")
                .put("payload_sha256", cardSha)
                .put("toctou_mode", "workspace_files")
                .put("toctou_verified", true)
                .put("workspace_toctou_verified", true)
                .put("closure_toctou_verified", false)
                .put("idempotent_replay", false)
                .put("biometric_key_signature_valid", true)
                .put("hardware_attestation_verified", true)
                .put("biometric_verified", true)
                .put("decided_by_device_id", deviceId)
                .put("server_commit_timestamp_ms", nowMs)
                .put("decided_at_unix_ms", nowMs)
                .put("desktop_public_key_hex", liveDesktopPkHex)
                .put("desktop_fingerprint_hex", liveDesktopFpHex)
                .put("desktop_signature_hex", decideDesktopSigHex)
                .put("cloud_bytes_sent", 0)
                .toString()

            val unlockedPolicy = AirGapTransferPolicyController(
                initialHardLocked = false,
                initialDownloadWindowUnlocked = true
            )
            val recordedPayloads = mutableListOf<JSONObject>()
            val ffiClient = SelfwareSubstrateClient.createForJvmContractTest(
                modelsDir = File(tempDir, "cp_models"),
                vaultDir = File(tempDir, "cp_vault")
            ) { _, _ -> null }
            val netCtrl = AirGapNetworkController(initiallyHardLocked = false).also {
                it.bindCoreBridge(ffiClient)
            }

            // 3a. When native FFI rejects `decide_response_json`, card MUST stay PENDING and NOT be removed!
            ffiClient.nativeRecordNetworkOutcomeOverride = { _, outcomeJson ->
                recordedPayloads += JSONObject(outcomeJson)
                """{"ok":false,"error":"approval_decide_response_unverified","detail":"forged decide ack","ledger_degraded":false}"""
            }
            val failCoord = RemoteApprovalTransactionCoordinator(
                initialPreviewApprovals = emptyList(),
                initialLiveApprovals = listOf(card),
                policyController = unlockedPolicy,
                pinnedDeviceId = deviceId,
                pinnedDesktopPublicKeyHex = liveDesktopPkHex,
                coreBridge = ffiClient,
                networkController = netCtrl
            )
            val rejectedOutcome = failCoord.executeDecision(
                approval = card,
                decision = "once",
                airGapHardLock = false,
                onSignHardwareApproval = { _, _ -> hwAssertion },
                onSubmitRemoteDecision = { _, _, _, _ ->
                    VerifiedLanHttpResponse(200, decideRespBody, "a".repeat(64), "b".repeat(64), "192.168.1.50")
                },
                nowUnixMs = nowMs,
                pairedEndpoint = "https://192.168.1.50:8788"
            )
            assertTrue(rejectedOutcome is ApprovalTransactionOutcome.BlockedFailClosed)
            assertEquals(1, failCoord.livePendingApprovals.size)
            assertEquals(LiveApprovalLifecycleState.PENDING, failCoord.stateFor(card.approvalId))
            assertEquals(1, recordedPayloads.size)
            assertEquals(card.approvalId, recordedPayloads[0].getString("expected_approval_id"))
            assertEquals("once", recordedPayloads[0].getString("expected_decision"))
            assertEquals(cardSha, recordedPayloads[0].getString("expected_payload_sha256"))
            assertEquals(expiresMs, recordedPayloads[0].getLong("expected_approval_expires_at_ms"))
            assertEquals(
                card.approvalId,
                recordedPayloads[0].getJSONObject("decide_response_json").getString("approval_id")
            )

            // 3b. When native FFI confirms `decide_ack_verified: true`, card commits and is removed!
            ffiClient.nativeRecordNetworkOutcomeOverride = { _, outcomeJson ->
                recordedPayloads += JSONObject(outcomeJson)
                """
                {
                  "ok": true,
                  "decide_ack_verified": true,
                  "ledger_degraded": false,
                  "ledger": {
                    "privacy_mode": "allow_private_lan_pairing",
                    "air_gap_locked": false,
                    "cloud_bytes_sent": 0,
                    "lan_bytes_sent": 512,
                    "lan_bytes_received": 256,
                    "os_socket_posture": "measured_lan_or_pinned_only",
                    "tx_accounting_basis": "estimated_headers_measured_body"
                  }
                }
                """.trimIndent()
            }
            val acceptedOutcome = failCoord.executeDecision(
                approval = card,
                decision = "once",
                airGapHardLock = false,
                onSignHardwareApproval = { _, _ -> hwAssertion },
                onSubmitRemoteDecision = { _, _, _, _ ->
                    VerifiedLanHttpResponse(200, decideRespBody, "a".repeat(64), "b".repeat(64), "192.168.1.50")
                },
                nowUnixMs = nowMs,
                pairedEndpoint = "https://192.168.1.50:8788"
            )
            assertTrue(acceptedOutcome is ApprovalTransactionOutcome.CommittedRemoteReceipt)
            assertTrue(failCoord.livePendingApprovals.isEmpty())
            assertEquals(LiveApprovalLifecycleState.APPROVED, failCoord.stateFor(card.approvalId))
            assertTrue(desktopPkHex.isNotBlank())
        } finally {
            tempDir.deleteRecursively()
        }
    }

    @Test
    fun p2_6_sovereignModelHealthKitRejectsSuffixOnlyFakeGgufWithoutHeaderMagicAndVerifiedSha256() {
        val modelsDir = Files.createTempDirectory("sw_ag53_model_doctor").toFile()
        try {
            val fgFilename = "functiongemma-270m-q4_k_m.gguf"
            val fakeSuffixOnlyBytes = "NOT_REAL_GGUF_PAYLOAD_JUST_FILENAME_Q4_K_M".toByteArray(StandardCharsets.UTF_8)
            val fakeFile = File(modelsDir, fgFilename).apply { writeBytes(fakeSuffixOnlyBytes) }
            val fakeSha = MeshWireValidator.sha256Hex(fakeSuffixOnlyBytes)

            assertFalse(
                "Suffix-only .gguf file without 4-byte GGUF magic must be rejected",
                ModelDoctorWeightFileVerifier.hasValidGgufHeaderMagic(fakeFile)
            )

            // Even if SHA-256 matched a catalog entry, missing GGUF header magic MUST NOT mark weights verified!
            val badMagicAudit = ModelDoctorWeightFileVerifier.inspectModelsDirectory(
                modelsDir = modelsDir,
                profileId = SovereignModelDoctorReport.functionGemma270mV5_1.profileId,
                pinnedCatalog = listOf(
                    ModelDoctorWeightFileVerifier.PinnedWeightCatalogSpec(
                        id = "functiongemma-270m-it",
                        filename = fgFilename,
                        expectedSha256 = fakeSha
                    )
                )
            )
            assertEquals(0, badMagicAudit.headerVerifiedFilesCount)
            assertFalse(badMagicAudit.matchingProfileHeaderMagicVerified)
            assertFalse(badMagicAudit.matchingProfileWeightsVerifiedSha256)

            val probeFromSuffixOnly = ModelDoctorLiveRuntimeProbe(
                deviceProbeSucceeded = true,
                totalRamMiB = 8192,
                availableRamMiB = 4096,
                recommendedKvBits = 4,
                thermalCelsius = 36.0,
                ledgerMeasured = true,
                ledgerDegraded = false,
                cloudBytesSent = 0L,
                airGapHardLock = true,
                installedWeightFilesCount = 1,
                matchingProfileWeightsVerifiedSha256 = true,
                matchingProfileHeaderMagicVerified = false
            )
            assertFalse(probeFromSuffixOnly.hasInstalledWeights)
            val suffixOnlyReport = SovereignModelDoctorReport.functionGemma270mV5_1.running15sModelDoctor(probeFromSuffixOnly)
            assertEquals(SovereignModelTrustBadge.SANDBOXED_DRAFT_ONLY, suffixOnlyReport.derivedBadge)
            assertFalse(suffixOnlyReport.derivedBadge.isGreenVerified)
            val weightAxes = suffixOnlyReport.normalizedAxes.take(5)
            assertTrue(
                "All 5 weight/AST/license/safety/sleeper axes must stay UNCHECKED without real GGUF magic",
                weightAxes.all { it.status == ModelDoctorAxisStatus.UNCHECKED && it.metricTag == "UNVERIFIED_HEADER" }
            )

            // Real GGUF v3 header magic (`GGUF` + LE uint32 `3`) + exact SHA-256 verifies FunctionGemma ONLY,
            // and MUST NOT bleed across to Ouro-1.4B!
            val validGgufBytes = byteArrayOf(0x47, 0x47, 0x55, 0x46, 0x03, 0x00, 0x00, 0x00) +
                "REAL_GGUF_TENSOR_HEADER".toByteArray(StandardCharsets.UTF_8)
            fakeFile.writeBytes(validGgufBytes)
            val validGgufSha = MeshWireValidator.sha256Hex(validGgufBytes)
            assertTrue(ModelDoctorWeightFileVerifier.hasValidGgufHeaderMagic(fakeFile))

            val catalog = listOf(
                ModelDoctorWeightFileVerifier.PinnedWeightCatalogSpec(
                    id = "functiongemma-270m-it",
                    filename = fgFilename,
                    expectedSha256 = validGgufSha
                )
            )
            val fgAudit = ModelDoctorWeightFileVerifier.inspectModelsDirectory(
                modelsDir = modelsDir,
                profileId = SovereignModelDoctorReport.functionGemma270mV5_1.profileId,
                pinnedCatalog = catalog
            )
            assertTrue(fgAudit.matchingProfileHeaderMagicVerified)
            assertTrue(fgAudit.matchingProfileWeightsVerifiedSha256)

            val ouroAudit = ModelDoctorWeightFileVerifier.inspectModelsDirectory(
                modelsDir = modelsDir,
                profileId = SovereignModelDoctorReport.ouro1_4bThinkingQatHawq.profileId,
                pinnedCatalog = catalog
            )
            assertFalse("Installed FunctionGemma file must not mark Ouro-1.4B weights verified", ouroAudit.matchingProfileHeaderMagicVerified)
            assertFalse(ouroAudit.matchingProfileWeightsVerifiedSha256)
        } finally {
            modelsDir.deleteRecursively()
        }
    }

    @Test
    fun addendum_item6_wipeAllHealthRecordsRequiresBiometricAuthByDefault() {
        val tempDir = Files.createTempDirectory("sw_ag53_wipe_default").toFile()
        try {
            val client = SelfwareSubstrateClient.createForJvmContractTest(
                modelsDir = File(tempDir, "models"),
                vaultDir = File(tempDir, "vault")
            ) { _, _ -> null }
            assertTrue(
                "requireHardwareBiometricForPanicWipe must default to true on every SelfwareSubstrateClient",
                client.requireHardwareBiometricForPanicWipe
            )
            assertThrows(
                "Calling client.wipeAllHealthRecords() with no biometricAuth must throw SecurityException by default",
                SecurityException::class.java
            ) {
                client.wipeAllHealthRecords()
            }
        } finally {
            tempDir.deleteRecursively()
        }
    }
}
