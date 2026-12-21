import CryptoKit
import Foundation
import SelfwareCoreBridge
import SelfwareSubstrateUI
import XCTest

final class MeshFiveRouteAndQrScannerTests: XCTestCase {
    func testMeshHealthOffloadAndVaultSyncEnvelopesVerifyDesktopEd25519Signatures() throws {
        let desktopKey = Curve25519.Signing.PrivateKey()
        let desktopPkHex = MeshHexCodec.encodeHex(desktopKey.publicKey.rawRepresentation)
        let tlsPin = String(repeating: "a", count: 64)
        let hubId = "hub_sovereign_01"
        let ts: UInt64 = 1_735_000_000_000

        // 1. GET /api/mesh/health envelope verification
        let healthTx = MeshProtocolSchemas.buildMeshHealthTranscript(
            hubId: hubId,
            tlsPinned: true,
            tlsCertSha256Hex: tlsPin,
            timestampMs: ts
        )
        let healthSig = try desktopKey.signature(for: Data(healthTx.utf8))
        let health = MeshHealthEnvelope(
            ok: true,
            hubId: hubId,
            tlsPinned: true,
            tlsCertSha256Hex: tlsPin,
            desktopPublicKeyHex: desktopPkHex,
            timestampMs: ts,
            desktopSignatureHex: MeshHexCodec.encodeHex(healthSig),
            cloudBytesSent: 0
        )
        XCTAssertNoThrow(
            try health.verifyDesktopSignature(
                expectedDesktopPublicKeyHex: desktopPkHex,
                expectedHubId: hubId,
                expectedTlsCertSha256Hex: tlsPin
            )
        )
        XCTAssertThrowsError(
            try health.verifyDesktopSignature(
                expectedDesktopPublicKeyHex: desktopPkHex,
                expectedHubId: hubId,
                expectedTlsCertSha256Hex: String(repeating: "f", count: 64)
            )
        )

        // 2. POST /api/mesh/offload response verification
        let deviceId = "ios-pro-16"
        let reqId = "offload_req_9911"
        let content = "fn add(a: i32, b: i32) -> i32 { a + b }"
        let contentSha = MeshHexCodec.sha256Hex(Data(content.utf8))
        let offloadRespTx = MeshProtocolSchemas.buildOffloadResponseTranscript(
            deviceId: deviceId,
            requestId: reqId,
            contentSha256: contentSha
        )
        let offloadSig = try desktopKey.signature(for: Data(offloadRespTx.utf8))
        let offloadResp = MeshOffloadResponseEnvelope(
            status: "ok",
            requestId: reqId,
            model: "qwen3-32b-q4",
            content: content,
            contentSha256: contentSha,
            promptTokens: 42,
            completionTokens: 18,
            privacyTier: "private_lan_compute",
            cloudBytesSent: 0,
            desktopSignatureHex: MeshHexCodec.encodeHex(offloadSig)
        )
        XCTAssertNoThrow(
            try offloadResp.verifyDesktopSignature(
                expectedDeviceId: deviceId,
                expectedRequestId: reqId,
                expectedDesktopPublicKeyHex: desktopPkHex
            )
        )

        let cloudLeakResp = MeshOffloadResponseEnvelope(
            status: "ok",
            requestId: reqId,
            model: "gpt-cloud",
            content: content,
            contentSha256: contentSha,
            promptTokens: 42,
            completionTokens: 18,
            privacyTier: "external_cloud",
            cloudBytesSent: 0,
            desktopSignatureHex: MeshHexCodec.encodeHex(offloadSig)
        )
        XCTAssertThrowsError(
            try cloudLeakResp.verifyDesktopSignature(
                expectedDeviceId: deviceId,
                expectedRequestId: reqId,
                expectedDesktopPublicKeyHex: desktopPkHex
            )
        )

        // 3. POST /api/mesh/vault/sync ack verification
        let swmvBlob = Data(MeshProtocolSchemas.swmvV1HeaderBytes + Array(repeating: UInt8(0x42), count: 48))
        let blobSha = MeshHexCodec.sha256Hex(swmvBlob)
        let vaultAckTx = MeshProtocolSchemas.buildVaultSyncAckTranscript(
            deviceId: deviceId,
            appId: "notes_vault",
            artifactKind: "data",
            version: 4,
            blobSha256: blobSha
        )
        let vaultSig = try desktopKey.signature(for: Data(vaultAckTx.utf8))
        let vaultAck = MeshVaultSyncAckEnvelope(
            status: "synced",
            deviceId: deviceId,
            appId: "notes_vault",
            artifactKind: "data",
            version: 4,
            stateVersion: 9,
            storedBytes: swmvBlob.count,
            blobSha256: blobSha,
            cloudBytesSent: 0,
            desktopSignatureHex: MeshHexCodec.encodeHex(vaultSig)
        )
        XCTAssertNoThrow(
            try vaultAck.verifyDesktopSignature(
                expectedDeviceId: deviceId,
                expectedAppId: "notes_vault",
                expectedArtifactKind: "data",
                expectedVersion: 4,
                expectedBlobSha256: blobSha,
                expectedStoredBytes: swmvBlob.count,
                expectedDesktopPublicKeyHex: desktopPkHex
            )
        )
    }

    func testMeshQrPairingPayloadValidatorAcceptsSovereignAndRejectsCleartextWanImdsAndBidi() {
        let pk = String(repeating: "c", count: 64)
        let tlsFp = String(repeating: "d", count: 64)

        let validLan = "selfware://mesh/pair?v=1&ep=https://192.168.1.42:8443&pk=\(pk)&tls_fp=\(tlsFp)"
        if case .failure(let err) = MeshQrPairingPayloadValidator.validateScannedPayload(validLan) {
            XCTFail("Expected valid RFC-1918 HTTPS QR URI, got error: \(err)")
        }

        let validLoopback = "selfware://mesh/pair?v=1&ep=http://127.0.0.1:8443&pk=\(pk)"
        if case .failure(let err) = MeshQrPairingPayloadValidator.validateScannedPayload(validLoopback) {
            XCTFail("Expected valid loopback QR URI, got error: \(err)")
        }

        XCTAssertEqual(
            MeshQrPairingPayloadValidator.validateScannedPayload("selfware://mesh/pair?v=1&ep=http://192.168.1.42:8443&pk=\(pk)"),
            .failure(.invalidOrUnroutableEndpoint)
        )
        XCTAssertEqual(
            MeshQrPairingPayloadValidator.validateScannedPayload("selfware://mesh/pair?v=1&ep=https://8.8.8.8:8443&pk=\(pk)"),
            .failure(.invalidOrUnroutableEndpoint)
        )
        XCTAssertEqual(
            MeshQrPairingPayloadValidator.validateScannedPayload("selfware://mesh/pair?v=1&ep=https://169.254.169.254:8443&pk=\(pk)"),
            .failure(.invalidOrUnroutableEndpoint)
        )
        XCTAssertEqual(
            MeshQrPairingPayloadValidator.validateScannedPayload("https://example.com/pair"),
            .failure(.invalidPairingUriPrefix)
        )
        XCTAssertEqual(
            MeshQrPairingPayloadValidator.validateScannedPayload("selfware://mesh/pair?v=1&ep=https://192.168.1.42:8443"),
            .failure(.missingPinnedDesktopPubkey)
        )
        XCTAssertEqual(
            MeshQrPairingPayloadValidator.validateScannedPayload("selfware://mesh/pair?v=1&ep=https://192.168.1.42:8443&pk=\(pk)\u{202E}"),
            .failure(.forbiddenControlOrBidiCharacters)
        )

        // Hardening checks: oversize DoS guard, parameter pollution, malformed MagicDNS, and Strict-LAN Tailnet opt-in gate
        let oversized = "selfware://mesh/pair?v=1&ep=https://192.168.1.42:8443&pk=\(pk)&pad=" + String(repeating: "x", count: 2100)
        XCTAssertEqual(
            MeshQrPairingPayloadValidator.validateScannedPayload(oversized),
            .failure(.payloadTooLarge)
        )
        XCTAssertEqual(
            MeshQrPairingPayloadValidator.validateScannedPayload(
                "selfware://mesh/pair?v=1&ep=https://192.168.1.42:8443&ep=https://8.8.8.8:8443&pk=\(pk)"
            ),
            .failure(.duplicateQueryParameter("ep"))
        )
        XCTAssertEqual(
            MeshQrPairingPayloadValidator.validateScannedPayload(
                "selfware://mesh/pair?v=1&ep=https://-bad.tailnet.ts.net:8443&pk=\(pk)"
            ),
            .failure(.invalidOrUnroutableEndpoint)
        )
        let tailscaleUri = "selfware://mesh/pair?v=1&ep=https://mac-studio.tail1234.ts.net:8443&pk=\(pk)&tls_fp=\(tlsFp)"
        let cgnatUri = "selfware://mesh/pair?v=1&ep=https://100.64.12.34:8443&pk=\(pk)&tls_fp=\(tlsFp)"
        let mappedCgnatUri = "selfware://mesh/pair?v=1&ep=https://%5B::ffff:100.64.12.34%5D:8443&pk=\(pk)&tls_fp=\(tlsFp)"

        // Default (`allowTailnet` omitted -> `false` Strict LAN Only) MUST reject *.ts.net and 100.64.0.0/10 CGNAT fail-closed!
        XCTAssertEqual(
            MeshQrPairingPayloadValidator.validateScannedPayload(tailscaleUri),
            .failure(.tailnetOptInRequired)
        )
        XCTAssertEqual(
            MeshQrPairingPayloadValidator.validateScannedPayload(cgnatUri),
            .failure(.tailnetOptInRequired)
        )
        XCTAssertEqual(
            MeshQrPairingPayloadValidator.validateScannedPayload(mappedCgnatUri),
            .failure(.tailnetOptInRequired)
        )
        XCTAssertEqual(
            MeshQrPairingPayloadValidator.validateScannedPayload(tailscaleUri, allowTailnet: false),
            .failure(.tailnetOptInRequired)
        )
        XCTAssertNil(ModelManagerView.extractAndValidatePairingEndpoint(from: tailscaleUri))
        XCTAssertNil(ModelManagerView.extractAndValidatePairingEndpoint(from: cgnatUri))

        let defaultQrSheet = MeshQrScannerSheet(onScannedValidatedUri: { _ in }, onDismiss: {})
        XCTAssertFalse(defaultQrSheet.allowTailnet, "MeshQrScannerSheet.allowTailnet must default to false (Strict LAN mode)")

        // Explicit `allowTailnet: true` opts in and permits canonical *.ts.net and 100.64.0.0/10 CGNAT over pinned HTTPS.
        if case .failure(let err) = MeshQrPairingPayloadValidator.validateScannedPayload(tailscaleUri, allowTailnet: true) {
            XCTFail("Expected Tailscale QR URI allowed when allowTailnet=true, got \(err)")
        }
        if case .failure(let err) = MeshQrPairingPayloadValidator.validateScannedPayload(cgnatUri, allowTailnet: true) {
            XCTFail("Expected Tailscale CGNAT QR URI allowed when allowTailnet=true, got \(err)")
        }
        XCTAssertEqual(
            ModelManagerView.extractAndValidatePairingEndpoint(
                from: tailscaleUri,
                allowTailnet: true,
                resolver: { _ in ["100.64.12.34"] }
            )?.absoluteString,
            "https://mac-studio.tail1234.ts.net:8443"
        )
        XCTAssertEqual(
            ModelManagerView.extractAndValidatePairingEndpoint(
                from: cgnatUri,
                allowTailnet: true
            )?.absoluteString,
            "https://100.64.12.34:8443"
        )
        if case .failure(let err) = MeshQrPairingPayloadValidator.validateScannedPayload(validLan, allowTailnet: false) {
            XCTFail("Expected RFC-1918 LAN QR URI allowed in strict LAN mode, got \(err)")
        }
    }

    func testMeshHealthReplayFreshnessGuardRejectsStaleSignedTimestamp() throws {
        let desktopKey = Curve25519.Signing.PrivateKey()
        let desktopPkHex = MeshHexCodec.encodeHex(desktopKey.publicKey.rawRepresentation)
        let tlsPin = String(repeating: "e", count: 64)
        let hubId = "hub_freshness_01"
        let staleTs: UInt64 = 1_700_000_000_000
        let nowTs: UInt64 = staleTs + 900_000 // 15 min stale (> 5 min maxClockSkewMs)

        let tx = MeshProtocolSchemas.buildMeshHealthTranscript(
            hubId: hubId,
            tlsPinned: true,
            tlsCertSha256Hex: tlsPin,
            timestampMs: staleTs
        )
        let sig = try desktopKey.signature(for: Data(tx.utf8))
        let env = MeshHealthEnvelope(
            ok: true,
            hubId: hubId,
            tlsPinned: true,
            tlsCertSha256Hex: tlsPin,
            desktopPublicKeyHex: desktopPkHex,
            timestampMs: staleTs,
            desktopSignatureHex: MeshHexCodec.encodeHex(sig),
            cloudBytesSent: 0
        )
        XCTAssertNoThrow(
            try env.verifyDesktopSignature(
                expectedDesktopPublicKeyHex: desktopPkHex,
                expectedHubId: hubId,
                expectedTlsCertSha256Hex: tlsPin,
                nowUnixMs: staleTs + 5_000
            )
        )
        XCTAssertThrowsError(
            try env.verifyDesktopSignature(
                expectedDesktopPublicKeyHex: desktopPkHex,
                expectedHubId: hubId,
                expectedTlsCertSha256Hex: tlsPin,
                nowUnixMs: nowTs
            )
        )
    }

    @MainActor
    func testControlPlaneStoreStrictLanDefaultBlocksTailnetUntilOptedInAndFallsBackToLocalFg270m() async {
        // Default ControlPlaneStore boots fail-closed (Air-Gap Hard Lock active, Strict LAN Only)
        let defaultStore = ControlPlaneStore()
        XCTAssertFalse(defaultStore.sovereignTailnetOptIn, "Strict LAN Only must be default (Lean 4 LM1)")
        XCTAssertTrue(ControlPlaneStore.isTailscaleEndpoint("https://mac-studio.tail1234.ts.net:8443"))
        XCTAssertTrue(ControlPlaneStore.isTailscaleEndpoint("https://100.64.12.34:8443"))
        XCTAssertFalse(ControlPlaneStore.isTailscaleEndpoint("https://100.100.100.200:8443"))
        XCTAssertFalse(ControlPlaneStore.isTailscaleEndpoint("https://192.168.1.42:8443"))

        // Fail-closed Air-Gap Hard Lock offload falls back cleanly to local FG-270M with 0 B cloud egress.
        let lockedOutcome = await defaultStore.offloadToDesktopMesh(
            prompt: "ping",
            airGapHardLock: true,
            localFg270mFallback: { reason, _ in "local-fg270m:\(reason.rawValue)" }
        )
        XCTAssertFalse(lockedOutcome.servedByDesktop)
        XCTAssertTrue(lockedOutcome.fallbackToLocalFg270m)
        XCTAssertEqual(lockedOutcome.fallbackReason, MeshOffloadFallbackReason.airGapHardLocked)
        XCTAssertEqual(lockedOutcome.localFg270mOutput, "local-fg270m:air_gap_hard_locked")
        XCTAssertEqual(lockedOutcome.cloudBytesSent, 0)

        // Unlocked but unpaired ControlPlaneStore falls back to local FG-270M with unpaired_session.
        let unlockedNet = AirGapNetworkController(initiallyHardLocked: false)
        let store = ControlPlaneStore(networkController: unlockedNet)
        let outcome = await store.offloadToDesktopMesh(
            prompt: "ping",
            localFg270mFallback: { reason, _ in "local-fg270m:\(reason.rawValue)" }
        )
        XCTAssertFalse(outcome.servedByDesktop)
        XCTAssertTrue(outcome.fallbackToLocalFg270m)
        XCTAssertEqual(outcome.fallbackReason, MeshOffloadFallbackReason.unpairedSession)
        XCTAssertEqual(outcome.localFg270mOutput, "local-fg270m:unpaired_session")
        XCTAssertEqual(outcome.cloudBytesSent, 0)
        XCTAssertEqual(store.lastMeshOffloadOutcome, outcome)
    }

    @MainActor
    func testStrictLanDefaultBlocksTailnetPairingUntilControlPlaneToggleOptedInForMagicDnsAndCgnat() async throws {
        final class TailnetPairMockURLProtocol: URLProtocol {
            nonisolated(unsafe) static var handler: (@Sendable (URLRequest) throws -> (HTTPURLResponse, Data))?
            nonisolated(unsafe) static var requestCount: Int = 0

            override class func canInit(with request: URLRequest) -> Bool { true }
            override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

            override func startLoading() {
                Self.requestCount += 1
                var req = request
                if req.httpBody == nil, let stream = request.httpBodyStream {
                    stream.open()
                    defer { stream.close() }
                    var data = Data()
                    var buf = [UInt8](repeating: 0, count: 4096)
                    while stream.hasBytesAvailable {
                        let n = stream.read(&buf, maxLength: buf.count)
                        if n > 0 { data.append(buf, count: n) } else { break }
                    }
                    req.httpBody = data
                }
                guard let handler = Self.handler, let client = self.client else {
                    self.client?.urlProtocol(self, didFailWithError: URLError(.badServerResponse))
                    return
                }
                do {
                    let (resp, body) = try handler(req)
                    client.urlProtocol(self, didReceive: resp, cacheStoragePolicy: .notAllowed)
                    client.urlProtocol(self, didLoad: body)
                    client.urlProtocolDidFinishLoading(self)
                } catch {
                    client.urlProtocol(self, didFailWithError: error)
                }
            }

            override func stopLoading() {}
        }

        final class TailnetMockBiometricSigner: BiometricAssertionSigning, @unchecked Sendable {
            private let p256Key = P256.Signing.PrivateKey()

            func enrollHardwareBiometricKey(deviceId: String, timestampMs: UInt64) async throws -> BiometricHardwareEnrollment {
                let pubHex = MeshHexCodec.encodeHex(p256Key.publicKey.x963Representation)
                let derHex = MeshHexCodec.encodeHex(p256Key.publicKey.derRepresentation)
                let nonceHex = "0102030405060708090a0b0c0d0e0f10"
                let challenge = MeshProtocolSchemas.buildBiometricEnrollmentChallengeTranscript(
                    deviceId: deviceId,
                    platform: "ios",
                    biometricPubkeyHex: pubHex,
                    challengeNonceHex: nonceHex,
                    timestampMs: timestampMs
                )
                let sig = try p256Key.signature(for: Data(challenge.utf8))
                let clientDataJson = MeshProtocolSchemas.buildAppAttestClientDataJson(
                    deviceId: deviceId,
                    platform: "ios",
                    biometricPubkeyHex: pubHex,
                    challengeNonceHex: nonceHex
                )
                return BiometricHardwareEnrollment(
                    keyTag: "test.tailnet.se.p256",
                    provenance: .secureEnclaveHardware,
                    p256PublicKeyX963Hex: pubHex,
                    p256PublicKeyDerHex: derHex,
                    attestationFormat: MeshProtocolSchemas.appleAppAttestFormat,
                    biometricEnrollmentSignatureHex: MeshHexCodec.encodeHex(sig.derRepresentation),
                    attestationChallengeTranscript: challenge,
                    biometricModality: "face_id",
                    appAttestObjectB64: Data("apple-app-attest-cbor-tailnet-\(deviceId)".utf8).base64EncodedString(),
                    appAttestKeyId: "mock-tailnet-attest-key-01",
                    appAttestClientDataJson: clientDataJson,
                    challengeNonceHex: nonceHex
                )
            }

            func signApprovalAssertion(
                deviceId: String,
                approval: MobilePendingApproval,
                decision: String,
                timestampMs: UInt64
            ) async throws -> BiometricHardwareAssertion {
                let tx = MeshProtocolSchemas.buildBiometricAssertionTranscript(
                    deviceId: deviceId,
                    approvalId: approval.approvalId,
                    biometricChallengeNonce: approval.biometricChallengeNonce,
                    payloadSha256: approval.payloadSha256,
                    decision: decision,
                    timestampMs: timestampMs,
                    biometricModality: "face_id"
                )
                let sig = try p256Key.signature(for: Data(tx.utf8))
                return BiometricHardwareAssertion(
                    provenance: .secureEnclaveHardware,
                    biometricModality: "face_id",
                    p256PublicKeyX963Hex: MeshHexCodec.encodeHex(p256Key.publicKey.x963Representation),
                    p256PublicKeyDerHex: MeshHexCodec.encodeHex(p256Key.publicKey.derRepresentation),
                    signatureDerHex: MeshHexCodec.encodeHex(sig.derRepresentation),
                    signatureRawHex: MeshHexCodec.encodeHex(sig.rawRepresentation),
                    transcript: tx,
                    timestampMs: timestampMs
                )
            }
        }

        defer {
            TailnetPairMockURLProtocol.handler = nil
            TailnetPairMockURLProtocol.requestCount = 0
        }

        let desktopKey = Curve25519.Signing.PrivateKey()
        let desktopPkHex = MeshHexCodec.encodeHex(desktopKey.publicKey.rawRepresentation)
        let desktopFpHex = MeshHexCodec.sha256Hex(desktopKey.publicKey.rawRepresentation)
        let secretBytes = Data(repeating: 0x3A, count: 32)
        let secHex = MeshHexCodec.encodeHex(secretBytes)
        let tlsPinHex = String(repeating: "b", count: 64)

        let fm = FileManager.default
        let tempRoot = fm.temporaryDirectory.appendingPathComponent("sw-ios-tailnet-gate-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = tempRoot.appendingPathComponent("models", isDirectory: true)
        let vaultDir = tempRoot.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.test.tailnet.gate.\(UUID().uuidString)",
            account: "vault-key"
        )
        defer {
            _ = keychain.deleteAllHardwareKeys()
            try? fm.removeItem(at: tempRoot)
        }

        let coreClient = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .allowPrivateLanPairing,
            maxContext: 4096,
            kvPrecision: .q4_0
        )
        defer { coreClient.destroy() }

        let sessionCfg = URLSessionConfiguration.ephemeral
        sessionCfg.protocolClasses = [TailnetPairMockURLProtocol.self]
        sessionCfg.waitsForConnectivity = false

        let net = AirGapNetworkController(
            initiallyHardLocked: false,
            configuration: sessionCfg,
            dnsResolver: { host in
                switch host.lowercased() {
                case "mac-studio.tail1234.ts.net", "cgnat-node.local":
                    return ["100.64.12.34"]
                default:
                    return ["192.168.1.42"]
                }
            },
            nativeClient: coreClient
        )
        net.setLanControlAllowed(true)

        let policy = AirGapTransferPolicyController(initialHardLocked: false, initialLanControlUnlocked: true)
        let hmacTransport = SovereignLanPinnedTransport(
            transferPolicy: policy,
            resolver: { host in
                host.lowercased().hasSuffix(".ts.net") || host.lowercased() == "cgnat-node.local"
                    ? ["100.64.12.34"]
                    : ["192.168.1.42"]
            },
            protocolClasses: [TailnetPairMockURLProtocol.self]
        )

        let hmacStore = ControlPlaneStore(
            transferPolicy: policy,
            transport: hmacTransport
        )
        let store = ControlPlaneStore(
            arguments: [],
            networkController: net,
            client: coreClient,
            biometricSigner: TailnetMockBiometricSigner()
        )
        XCTAssertFalse(hmacStore.sovereignTailnetOptIn, "Control Plane Sovereign Tailnet Opt-In must default to false")
        XCTAssertFalse(store.sovereignTailnetOptIn, "Control Plane Sovereign Tailnet Opt-In must default to false")

        let magicDnsEp = "https://mac-studio.tail1234.ts.net:8443"
        let cgnatEp = "https://100.64.12.34:8443"
        let magicDnsUri =
            "selfware://mesh/pair?v=1&ep=https%3A%2F%2Fmac-studio.tail1234.ts.net%3A8443&pk=\(desktopPkHex)&sec=\(secHex)&fp=\(desktopFpHex)&tls_fp=\(tlsPinHex)"
        let cgnatUri =
            "selfware://mesh/pair?v=1&ep=https%3A%2F%2F100.64.12.34%3A8443&pk=\(desktopPkHex)&sec=\(secHex)&fp=\(desktopFpHex)&tls_fp=\(tlsPinHex)"

        TailnetPairMockURLProtocol.handler = { req in
            if let nonce = req.value(forHTTPHeaderField: SovereignLanTranscriptAuthenticator.nonceHeader) {
                let body = Data(#"{"ok":true,"desktop_public_key_hex":"\#(desktopPkHex)"}"#.utf8)
                let path = req.url?.path.isEmpty == false ? (req.url?.path ?? "/") : "/"
                let mac = SovereignLanTranscriptAuthenticator.computeTranscriptMacHex(
                    secret: secretBytes,
                    method: req.httpMethod ?? "POST",
                    path: path,
                    nonce: nonce,
                    body: body
                )
                let resp = HTTPURLResponse(
                    url: req.url!,
                    statusCode: 200,
                    httpVersion: "HTTP/1.1",
                    headerFields: [
                        SovereignLanTranscriptAuthenticator.timestampHeader: "1735500000000",
                        SovereignLanTranscriptAuthenticator.nonceHeader: nonce,
                        SovereignLanTranscriptAuthenticator.macHeader: mac,
                    ]
                )!
                return (resp, body)
            }

            let bodyObj = (try JSONSerialization.jsonObject(with: req.httpBody ?? Data()) as? [String: Any]) ?? [:]
            let devId = (bodyObj["device_id"] as? String) ?? "ios-selfware-mobile"
            let devPkHex = (bodyObj["device_public_key_hex"] as? String)
                ?? (bodyObj["public_key_hex"] as? String)
                ?? ""
            let ts = (bodyObj["timestamp_ms"] as? UInt64)
                ?? UInt64((bodyObj["timestamp_ms"] as? Int) ?? 0)
            let ackTx = MeshProtocolSchemas.buildPairedAckTranscript(
                deviceId: devId,
                devicePublicKeyHex: devPkHex,
                timestampMs: ts
            )
            let desktopSig = try desktopKey.signature(for: Data(ackTx.utf8))
            let devFp = MeshHexCodec.decodeHex(devPkHex).map { MeshHexCodec.sha256Hex($0) } ?? String(repeating: "0", count: 64)
            let ack = MeshPairAckEnvelope(
                status: "paired",
                hubId: "hub_ios_tailnet_01",
                deviceId: devId,
                deviceFingerprintHex: devFp,
                desktopPublicKeyHex: desktopPkHex,
                desktopFingerprintHex: desktopFpHex,
                desktopSignatureHex: MeshHexCodec.encodeHex(desktopSig),
                upstreamPrivacyTier: "private_lan_compute",
                stateVersion: 1,
                cloudBytesSent: 0
            )
            let resp = HTTPURLResponse(url: req.url!, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: nil)!
            return (resp, try JSONEncoder().encode(ack))
        }

        // (a) Default `sovereignTailnetOptIn == false` (Control Plane toggle OFF): BOTH *.ts.net and 100.64.0.0/10 CGNAT MUST FAIL CLOSED!
        for uri in [magicDnsUri, cgnatUri] {
            XCTAssertThrowsError(try SelfwareCoreClient.parseMeshPairingUri(uri, unixMs: 1_735_500_000_000))
            XCTAssertThrowsError(try coreClient.pairLanNode(pairingUri: uri, deviceId: "ios-strict-lan", timestampMs: 1_735_500_000_000))

            let hmacPair = await hmacStore.pairWithDesktopLanNode(
                pairingUri: uri,
                preSharedSecret: secretBytes,
                airGapHardLock: false
            )
            if case .failure(let hmacErr) = hmacPair {
                XCTAssertEqual(hmacErr, .tailnetOptInRequired)
            } else {
                XCTFail("Expected pairWithDesktopLanNode to fail with .tailnetOptInRequired in Strict LAN mode")
            }
            XCTAssertNil(hmacStore.pairedEndpoint)
            XCTAssertNil(hmacStore.qrPinnedMeshSession)

            let realPair = await store.pairDesktopNode(pairingUri: uri)
            if case .success = realPair {
                XCTFail("Expected pairDesktopNode to reject Tailnet URI in Strict LAN mode: \(uri)")
            }
            XCTAssertNil(store.pairedEndpoint)
            XCTAssertFalse(store.hasVerifiedQrPinnedSession)
        }
        // Even a `.local` hostname resolving to 100.64.12.34 CGNAT must fail closed when sovereignTailnetOptIn == false!
        let rebindCgnatUri =
            "selfware://mesh/pair?v=1&ep=https%3A%2F%2Fcgnat-node.local%3A8443&pk=\(desktopPkHex)&sec=\(secHex)&fp=\(desktopFpHex)&tls_fp=\(tlsPinHex)"
        let rebindPair = await store.pairDesktopNode(pairingUri: rebindCgnatUri)
        if case .success = rebindPair {
            XCTFail("Expected .local hostname resolving to 100.64.0.0/10 CGNAT to fail closed in Strict LAN mode")
        }
        XCTAssertNil(store.pairedEndpoint)
        XCTAssertEqual(TailnetPairMockURLProtocol.requestCount, 0, "Zero HTTP requests should fire when Strict LAN blocks Tailnet pairing")

        // (b) Explicitly toggling Control Plane `sovereignTailnetOptIn = true` allows BOTH *.ts.net and 100.64.0.0/10 CGNAT pairing cleanly!
        hmacStore.sovereignTailnetOptIn = true
        store.sovereignTailnetOptIn = true
        for (uri, expectedEp) in [(magicDnsUri, magicDnsEp), (cgnatUri, cgnatEp)] {
            let hmacOk = await hmacStore.pairWithDesktopLanNode(
                pairingUri: uri,
                preSharedSecret: secretBytes,
                airGapHardLock: false
            )
            if case .failure(let err) = hmacOk {
                XCTFail("Expected opted-in pairWithDesktopLanNode to succeed for \(expectedEp), got \(err)")
            }
            XCTAssertEqual(hmacStore.pairedEndpoint, expectedEp)

            let realOk = await store.pairDesktopNode(pairingUri: uri)
            switch realOk {
            case .success(let ack):
                XCTAssertEqual(ack.status, "paired")
                XCTAssertEqual(ack.cloudBytesSent, 0)
            case .failure(let err):
                XCTFail("Expected opted-in pairDesktopNode to succeed for \(expectedEp), got \(err)")
            }
            XCTAssertEqual(store.pairedEndpoint, expectedEp)
            XCTAssertTrue(store.hasVerifiedQrPinnedSession)
            XCTAssertFalse(store.isPairedEndpointBlockedByStrictLanPolicy)
        }

        // Turning Control Plane toggle back OFF immediately blocks post-pair polling, health, offload, and vault sync!
        store.sovereignTailnetOptIn = false
        XCTAssertTrue(store.isPairedEndpointBlockedByStrictLanPolicy)
        if case .success = await store.pollDesktopApprovals() {
            XCTFail("Expected pollDesktopApprovals blocked when sovereignTailnetOptIn turned back off")
        }
        if case .success = await store.checkDesktopMeshHealth() {
            XCTFail("Expected checkDesktopMeshHealth blocked when sovereignTailnetOptIn turned back off")
        }
        if case .success = await store.syncEncryptedVaultDeltaToDesktop(
            appId: "notes_vault",
            artifactKind: "data",
            version: 1,
            encryptedSwmvBlob: Data(MeshProtocolSchemas.swmvV1HeaderBytes + Array(repeating: 0x11, count: 32))
        ) {
            XCTFail("Expected syncEncryptedVaultDeltaToDesktop blocked when sovereignTailnetOptIn turned back off")
        }
    }

    @MainActor
    func testP1_5_6_8_SwmvZeroPlaceholderRejectedHonestOffloadBlockedAndClearPairedSessionWipesCachedState() async throws {
        // 1. P1 #5: All-zero SWMV\x01 + 32x0x00 placeholder blobs MUST be rejected fail-closed while real non-zero ciphertext passes.
        let zeroPlaceholder37 = Data(MeshProtocolSchemas.swmvV1HeaderBytes + Array(repeating: UInt8(0x00), count: 32))
        let zeroPlaceholder33 = Data(MeshProtocolSchemas.swmvV1HeaderBytes + Array(repeating: UInt8(0x00), count: 28))
        XCTAssertFalse(
            MeshProtocolSchemas.isValidEncryptedSwmvBlob(zeroPlaceholder37),
            "All-zero SWMV\\x01 + 32x0x00 placeholder must be rejected fail-closed"
        )
        XCTAssertFalse(MeshProtocolSchemas.isValidEncryptedSwmvBlob(zeroPlaceholder33))
        XCTAssertFalse(MeshProtocolSchemas.isValidEncryptedSwmvBlob(Data(repeating: 0x42, count: 40)))
        XCTAssertFalse(
            MeshProtocolSchemas.isValidEncryptedSwmvBlob(
                Data(MeshProtocolSchemas.swmvV1HeaderBytes + Array(repeating: UInt8(0x42), count: 16))
            )
        )

        let validSwmvBlob = Data(MeshProtocolSchemas.swmvV1HeaderBytes + Array(repeating: UInt8(0x5A), count: 48))
        let singleTailNonZeroBlob = Data(MeshProtocolSchemas.swmvV1HeaderBytes + Array(repeating: UInt8(0x00), count: 31) + [0x01])
        XCTAssertTrue(MeshProtocolSchemas.isValidEncryptedSwmvBlob(validSwmvBlob))
        XCTAssertTrue(MeshProtocolSchemas.isValidEncryptedSwmvBlob(singleTailNonZeroBlob))

        // 2. P1 #6: offloadToDesktopMesh with localFg270mFallback = nil sets servedByDesktop=false, fallbackToLocalFg270m=false, localFg270mOutput=nil.
        let lockedStore = ControlPlaneStore()
        let lockedNoLocal = await lockedStore.offloadToDesktopMesh(
            prompt: "ping",
            airGapHardLock: true,
            localFg270mFallback: nil
        )
        XCTAssertFalse(lockedNoLocal.servedByDesktop)
        XCTAssertFalse(lockedNoLocal.fallbackToLocalFg270m)
        XCTAssertEqual(lockedNoLocal.fallbackReason, .airGapHardLocked)
        XCTAssertNil(lockedNoLocal.localFg270mOutput)
        XCTAssertTrue(lockedStore.meshStatusNote?.contains("Offload blocked") == true)
        XCTAssertTrue(lockedStore.meshStatusNote?.contains("(no local GGUF loaded)") == true)
        XCTAssertFalse(lockedStore.meshStatusNote?.contains("FG-270M") == true)

        let unlockedNet = AirGapNetworkController(initiallyHardLocked: false)
        let unpairedStore = ControlPlaneStore(networkController: unlockedNet)
        let unpairedNoLocal = await unpairedStore.offloadToDesktopMesh(
            prompt: "ping",
            localFg270mFallback: nil
        )
        XCTAssertFalse(unpairedNoLocal.servedByDesktop)
        XCTAssertFalse(unpairedNoLocal.fallbackToLocalFg270m)
        XCTAssertEqual(unpairedNoLocal.fallbackReason, .unpairedSession)
        XCTAssertNil(unpairedNoLocal.localFg270mOutput)

        let unpairedBlankLocal = await unpairedStore.offloadToDesktopMesh(
            prompt: "ping",
            localFg270mFallback: { _, _ in "   " }
        )
        XCTAssertFalse(unpairedBlankLocal.fallbackToLocalFg270m)
        XCTAssertNil(unpairedBlankLocal.localFg270mOutput)

        // Pair a full ControlPlaneStore over mock URLProtocol to test zero-blob sync rejection + clearPairedSession() full wipe.
        final class P1RemediationMockURLProtocol: URLProtocol {
            nonisolated(unsafe) static var handler: (@Sendable (URLRequest) throws -> (HTTPURLResponse, Data))?
            nonisolated(unsafe) static var vaultSyncRequests: Int = 0

            override class func canInit(with request: URLRequest) -> Bool { true }
            override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

            override func startLoading() {
                var req = request
                if req.httpBody == nil, let stream = request.httpBodyStream {
                    stream.open()
                    defer { stream.close() }
                    var data = Data()
                    var buf = [UInt8](repeating: 0, count: 4096)
                    while stream.hasBytesAvailable {
                        let n = stream.read(&buf, maxLength: buf.count)
                        if n > 0 { data.append(buf, count: n) } else { break }
                    }
                    req.httpBody = data
                }
                guard let handler = Self.handler, let client = self.client else {
                    self.client?.urlProtocol(self, didFailWithError: URLError(.badServerResponse))
                    return
                }
                do {
                    let (resp, body) = try handler(req)
                    client.urlProtocol(self, didReceive: resp, cacheStoragePolicy: .notAllowed)
                    client.urlProtocol(self, didLoad: body)
                    client.urlProtocolDidFinishLoading(self)
                } catch {
                    client.urlProtocol(self, didFailWithError: error)
                }
            }

            override func stopLoading() {}
        }

        final class P1MockBiometricSigner: BiometricAssertionSigning, @unchecked Sendable {
            private let p256Key = P256.Signing.PrivateKey()

            func enrollHardwareBiometricKey(deviceId: String, timestampMs: UInt64) async throws -> BiometricHardwareEnrollment {
                let pubHex = MeshHexCodec.encodeHex(p256Key.publicKey.x963Representation)
                let derHex = MeshHexCodec.encodeHex(p256Key.publicKey.derRepresentation)
                let nonceHex = "0102030405060708090a0b0c0d0e0f10"
                let challenge = MeshProtocolSchemas.buildBiometricEnrollmentChallengeTranscript(
                    deviceId: deviceId,
                    platform: "ios",
                    biometricPubkeyHex: pubHex,
                    challengeNonceHex: nonceHex,
                    timestampMs: timestampMs
                )
                let sig = try p256Key.signature(for: Data(challenge.utf8))
                let clientDataJson = MeshProtocolSchemas.buildAppAttestClientDataJson(
                    deviceId: deviceId,
                    platform: "ios",
                    biometricPubkeyHex: pubHex,
                    challengeNonceHex: nonceHex
                )
                return BiometricHardwareEnrollment(
                    keyTag: "test.p1.se.p256",
                    provenance: .secureEnclaveHardware,
                    p256PublicKeyX963Hex: pubHex,
                    p256PublicKeyDerHex: derHex,
                    attestationFormat: MeshProtocolSchemas.appleAppAttestFormat,
                    biometricEnrollmentSignatureHex: MeshHexCodec.encodeHex(sig.derRepresentation),
                    attestationChallengeTranscript: challenge,
                    biometricModality: "face_id",
                    appAttestObjectB64: Data("apple-app-attest-cbor-p1-\(deviceId)".utf8).base64EncodedString(),
                    appAttestKeyId: "mock-p1-attest-key-01",
                    appAttestClientDataJson: clientDataJson,
                    challengeNonceHex: nonceHex
                )
            }

            func signApprovalAssertion(
                deviceId: String,
                approval: MobilePendingApproval,
                decision: String,
                timestampMs: UInt64
            ) async throws -> BiometricHardwareAssertion {
                let tx = MeshProtocolSchemas.buildBiometricAssertionTranscript(
                    deviceId: deviceId,
                    approvalId: approval.approvalId,
                    biometricChallengeNonce: approval.biometricChallengeNonce,
                    payloadSha256: approval.payloadSha256,
                    decision: decision,
                    timestampMs: timestampMs,
                    biometricModality: "face_id"
                )
                let sig = try p256Key.signature(for: Data(tx.utf8))
                return BiometricHardwareAssertion(
                    provenance: .secureEnclaveHardware,
                    biometricModality: "face_id",
                    p256PublicKeyX963Hex: MeshHexCodec.encodeHex(p256Key.publicKey.x963Representation),
                    p256PublicKeyDerHex: MeshHexCodec.encodeHex(p256Key.publicKey.derRepresentation),
                    signatureDerHex: MeshHexCodec.encodeHex(sig.derRepresentation),
                    signatureRawHex: MeshHexCodec.encodeHex(sig.rawRepresentation),
                    transcript: tx,
                    timestampMs: timestampMs
                )
            }
        }

        defer {
            P1RemediationMockURLProtocol.handler = nil
            P1RemediationMockURLProtocol.vaultSyncRequests = 0
        }

        let desktopKey = Curve25519.Signing.PrivateKey()
        let desktopPkHex = MeshHexCodec.encodeHex(desktopKey.publicKey.rawRepresentation)
        let desktopFpHex = MeshHexCodec.sha256Hex(desktopKey.publicKey.rawRepresentation)
        let secretBytes = Data(repeating: 0x4C, count: 32)
        let secHex = MeshHexCodec.encodeHex(secretBytes)
        let tlsPinHex = String(repeating: "c", count: 64)
        let hubId = "hub_ios_p1_01"
        let endpoint = "https://192.168.1.88:8443"

        let fm = FileManager.default
        let tempRoot = fm.temporaryDirectory.appendingPathComponent("sw-ios-p1-rem-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = tempRoot.appendingPathComponent("models", isDirectory: true)
        let vaultDir = tempRoot.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.test.p1.rem.\(UUID().uuidString)",
            account: "vault-key"
        )
        defer {
            _ = keychain.deleteAllHardwareKeys()
            try? fm.removeItem(at: tempRoot)
        }

        let coreClient = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .allowPrivateLanPairing,
            maxContext: 4096,
            kvPrecision: .q4_0
        )
        defer { coreClient.destroy() }

        let sessionCfg = URLSessionConfiguration.ephemeral
        sessionCfg.protocolClasses = [P1RemediationMockURLProtocol.self]
        sessionCfg.waitsForConnectivity = false

        let net = AirGapNetworkController(
            initiallyHardLocked: false,
            configuration: sessionCfg,
            dnsResolver: { _ in ["192.168.1.88"] },
            nativeClient: coreClient
        )
        net.setLanControlAllowed(true)

        let store = ControlPlaneStore(
            arguments: [],
            networkController: net,
            client: coreClient,
            biometricSigner: P1MockBiometricSigner()
        )
        let defaultDeviceId = store.pairedDeviceId

        P1RemediationMockURLProtocol.handler = { req in
            let path = req.url?.path ?? ""
            let nowMs = UInt64(Date().timeIntervalSince1970 * 1000)
            switch path {
            case "/api/mesh/pair":
                let bodyObj = (try JSONSerialization.jsonObject(with: req.httpBody ?? Data()) as? [String: Any]) ?? [:]
                let devId = (bodyObj["device_id"] as? String) ?? defaultDeviceId
                let devPkHex = (bodyObj["device_public_key_hex"] as? String)
                    ?? (bodyObj["public_key_hex"] as? String)
                    ?? ""
                let ts = (bodyObj["timestamp_ms"] as? UInt64) ?? UInt64((bodyObj["timestamp_ms"] as? Int) ?? 0)
                let ackTx = MeshProtocolSchemas.buildPairedAckTranscript(
                    deviceId: devId,
                    devicePublicKeyHex: devPkHex,
                    timestampMs: ts
                )
                let desktopSig = try desktopKey.signature(for: Data(ackTx.utf8))
                let devFp = MeshHexCodec.decodeHex(devPkHex).map { MeshHexCodec.sha256Hex($0) } ?? String(repeating: "0", count: 64)
                let ack = MeshPairAckEnvelope(
                    status: "paired",
                    hubId: hubId,
                    deviceId: devId,
                    deviceFingerprintHex: devFp,
                    desktopPublicKeyHex: desktopPkHex,
                    desktopFingerprintHex: desktopFpHex,
                    desktopSignatureHex: MeshHexCodec.encodeHex(desktopSig),
                    upstreamPrivacyTier: "private_lan_compute",
                    stateVersion: 1,
                    cloudBytesSent: 0
                )
                let resp = HTTPURLResponse(url: req.url!, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: nil)!
                return (resp, try JSONEncoder().encode(ack))

            case "/api/mesh/health":
                let tx = MeshProtocolSchemas.buildMeshHealthTranscript(
                    hubId: hubId,
                    tlsPinned: true,
                    tlsCertSha256Hex: tlsPinHex,
                    timestampMs: nowMs
                )
                let sig = try desktopKey.signature(for: Data(tx.utf8))
                let health = MeshHealthEnvelope(
                    ok: true,
                    hubId: hubId,
                    tlsPinned: true,
                    tlsCertSha256Hex: tlsPinHex,
                    desktopPublicKeyHex: desktopPkHex,
                    timestampMs: nowMs,
                    desktopSignatureHex: MeshHexCodec.encodeHex(sig),
                    cloudBytesSent: 0
                )
                let resp = HTTPURLResponse(url: req.url!, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: nil)!
                return (resp, try JSONEncoder().encode(health))

            case "/api/mesh/offload":
                let bodyObj = (try JSONSerialization.jsonObject(with: req.httpBody ?? Data()) as? [String: Any]) ?? [:]
                let devId = (bodyObj["device_id"] as? String) ?? defaultDeviceId
                let reqId = (bodyObj["request_id"] as? String) ?? "offload_req_01"
                let content = "sovereign ready"
                let contentSha = MeshHexCodec.sha256Hex(Data(content.utf8))
                let tx = MeshProtocolSchemas.buildOffloadResponseTranscript(
                    deviceId: devId,
                    requestId: reqId,
                    contentSha256: contentSha
                )
                let sig = try desktopKey.signature(for: Data(tx.utf8))
                let offload = MeshOffloadResponseEnvelope(
                    status: "ok",
                    requestId: reqId,
                    model: "qwen3-32b-q4",
                    content: content,
                    contentSha256: contentSha,
                    promptTokens: 12,
                    completionTokens: 4,
                    privacyTier: "private_lan_compute",
                    cloudBytesSent: 0,
                    desktopSignatureHex: MeshHexCodec.encodeHex(sig)
                )
                let resp = HTTPURLResponse(url: req.url!, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: nil)!
                return (resp, try JSONEncoder().encode(offload))

            case "/api/mesh/vault/sync":
                P1RemediationMockURLProtocol.vaultSyncRequests += 1
                let bodyObj = (try JSONSerialization.jsonObject(with: req.httpBody ?? Data()) as? [String: Any]) ?? [:]
                let devId = (bodyObj["device_id"] as? String) ?? defaultDeviceId
                let appId = (bodyObj["app_id"] as? String) ?? "notes_vault"
                let kind = (bodyObj["artifact_kind"] as? String) ?? "data"
                let ver = (bodyObj["version"] as? UInt64) ?? UInt64((bodyObj["version"] as? Int) ?? 1)
                let blobSha = (bodyObj["blob_sha256"] as? String) ?? ""
                let blobHex = (bodyObj["blob_hex"] as? String)
                    ?? (bodyObj["encrypted_blob_hex"] as? String)
                    ?? ""
                let tx = MeshProtocolSchemas.buildVaultSyncAckTranscript(
                    deviceId: devId,
                    appId: appId,
                    artifactKind: kind,
                    version: ver,
                    blobSha256: blobSha
                )
                let sig = try desktopKey.signature(for: Data(tx.utf8))
                let ack = MeshVaultSyncAckEnvelope(
                    status: "synced",
                    deviceId: devId,
                    appId: appId,
                    artifactKind: kind,
                    version: ver,
                    stateVersion: 2,
                    storedBytes: blobHex.count / 2,
                    blobSha256: blobSha,
                    cloudBytesSent: 0,
                    desktopSignatureHex: MeshHexCodec.encodeHex(sig)
                )
                let resp = HTTPURLResponse(url: req.url!, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: nil)!
                return (resp, try JSONEncoder().encode(ack))

            default:
                let resp = HTTPURLResponse(url: req.url!, statusCode: 404, httpVersion: "HTTP/1.1", headerFields: nil)!
                return (resp, Data("{}".utf8))
            }
        }

        let lanUri =
            "selfware://mesh/pair?v=1&ep=https%3A%2F%2F192.168.1.88%3A8443&pk=\(desktopPkHex)&sec=\(secHex)&fp=\(desktopFpHex)&tls_fp=\(tlsPinHex)"
        let pairRes = await store.pairDesktopNode(pairingUri: lanUri)
        if case .failure(let err) = pairRes {
            XCTFail("Expected pairDesktopNode success, got \(err)")
        }
        XCTAssertEqual(store.pairedEndpoint, endpoint)
        XCTAssertTrue(store.hasVerifiedQrPinnedSession)
        XCTAssertNotNil(coreClient.currentQrPinnedSession)

        // All-zero SWMV\x01 + 32x0x00 upload MUST fail closed at both coreClient.signMeshVaultSyncRequest and store.syncEncryptedVaultDeltaToDesktop.
        XCTAssertThrowsError(
            try coreClient.signMeshVaultSyncRequest(
                endpoint: endpoint,
                deviceId: store.pairedDeviceId,
                appId: "notes_vault",
                artifactKind: "data",
                version: 1,
                encryptedSwmvBlob: zeroPlaceholder37,
                timestampMs: 1_736_000_000_000
            )
        )
        let zeroSyncRes = await store.syncEncryptedVaultDeltaToDesktop(
            appId: "notes_vault",
            artifactKind: "data",
            version: 1,
            encryptedSwmvBlob: zeroPlaceholder37
        )
        if case .success = zeroSyncRes {
            XCTFail("Zero-byte SWMV placeholder upload must fail closed")
        }
        XCTAssertEqual(P1RemediationMockURLProtocol.vaultSyncRequests, 0, "Zero HTTP requests may fire for zero-byte SWMV placeholder")
        XCTAssertNil(store.lastVaultSyncAck)
        XCTAssertNotNil(store.lastVaultSyncError)

        // Populate pending approvals, health, offload, and real non-zero SWMV vault sync receipts.
        let sampleApproval = MobilePendingApproval(
            approvalId: "appr_p1_8_ios_01",
            toolName: "file_edit",
            riskLabel: "[writes workspace]",
            summary: "Verify clearPairedSession wipes live pending approvals",
            diffOrPreview: "+ let clean = true",
            payloadSha256: MobilePendingApproval.computeCanonicalPayloadSha256(
                toolName: "file_edit",
                diffOrPreview: "+ let clean = true"
            ),
            biometricChallengeNonce: "nonce_ios_p1_8_01",
            isLocalPreview: false
        )
        store.pendingApprovals = [sampleApproval]

        if case .failure(let err) = await store.checkDesktopMeshHealth() {
            XCTFail("Expected checkDesktopMeshHealth success, got \(err)")
        }
        let offloadOk = await store.offloadToDesktopMesh(prompt: "status", localFg270mFallback: nil)
        XCTAssertTrue(offloadOk.servedByDesktop)
        let validSyncRes = await store.syncEncryptedVaultDeltaToDesktop(
            appId: "notes_vault",
            artifactKind: "data",
            version: 2,
            encryptedSwmvBlob: validSwmvBlob
        )
        if case .failure(let err) = validSyncRes {
            XCTFail("Expected real non-zero SWMV vault sync to succeed, got \(err)")
        }
        XCTAssertEqual(P1RemediationMockURLProtocol.vaultSyncRequests, 1)
        XCTAssertEqual(store.livePendingApprovals.count, 1)
        XCTAssertNotNil(store.lastMeshHealth)
        XCTAssertNotNil(store.lastMeshOffloadOutcome)
        XCTAssertNotNil(store.lastVaultSyncAck)
        XCTAssertNil(store.lastVaultSyncError)

        // 3. P1 #8: clearPairedSession() wipes paired endpoint, pending approvals, QR-pinned session, and cached health/offload/vault-sync receipts.
        store.clearPairedSession()

        XCTAssertNil(store.pairedEndpoint)
        XCTAssertNil(store.pairedDesktopPublicKeyHex)
        XCTAssertNil(store.pairedDesktopFingerprintHex)
        XCTAssertNil(store.qrPinnedMeshSession)
        XCTAssertFalse(store.hasVerifiedQrPinnedSession)
        XCTAssertTrue(store.pendingApprovals.isEmpty)
        XCTAssertTrue(store.livePendingApprovals.isEmpty)
        XCTAssertNil(store.lastMeshHealth)
        XCTAssertNil(store.lastMeshHealthError)
        XCTAssertNil(store.lastMeshOffloadOutcome)
        XCTAssertNil(store.lastVaultSyncAck)
        XCTAssertNil(store.lastVaultSyncError)
        XCTAssertNil(store.lastDecisionReceipt)
        XCTAssertNil(store.lastDecisionError)
        XCTAssertNil(store.lastApprovalErrorBanner)
        XCTAssertNil(store.meshStatusNote)
        XCTAssertNil(coreClient.currentQrPinnedSession)
    }
}
