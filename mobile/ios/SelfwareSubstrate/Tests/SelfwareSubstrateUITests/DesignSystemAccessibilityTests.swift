import CryptoKit
import Darwin
import Foundation
import XCTest
@testable import SelfwareCoreBridge
@testable import SelfwareSubstrateUI

// MARK: - Deterministic Mock URLProtocol & Mock Native Substrate / Hardware Signer

private final class MockAirGapURLProtocol: URLProtocol {
    typealias Handler = @Sendable (URLRequest) throws -> (HTTPURLResponse, Data, Bool)

    private static let lock = NSLock()
    private static var handler: Handler?
    private static var capturedRequests: [URLRequest] = []
    private static var hangingClients: [(URLProtocol, URLProtocolClient)] = []

    static func install(_ newHandler: @escaping Handler) {
        lock.lock()
        handler = newHandler
        capturedRequests.removeAll()
        hangingClients.removeAll()
        lock.unlock()
    }

    static func reset() {
        lock.lock()
        handler = nil
        capturedRequests.removeAll()
        hangingClients.removeAll()
        lock.unlock()
    }

    static func requestsSnapshot() -> [URLRequest] {
        lock.lock()
        defer { lock.unlock() }
        return capturedRequests
    }

    override class func canInit(with request: URLRequest) -> Bool {
        true
    }

    override class func canonicalRequest(for request: URLRequest) -> URLRequest {
        request
    }

    private static func readBody(from request: URLRequest) -> Data? {
        if let body = request.httpBody {
            return body
        }
        guard let stream = request.httpBodyStream else {
            return nil
        }
        stream.open()
        defer { stream.close() }
        var out = Data()
        var buffer = [UInt8](repeating: 0, count: 4096)
        while stream.hasBytesAvailable {
            let count = stream.read(&buffer, maxLength: buffer.count)
            if count > 0 {
                out.append(buffer, count: count)
            } else {
                break
            }
        }
        return out
    }

    override func startLoading() {
        var normalized = request
        if normalized.httpBody == nil, let streamed = Self.readBody(from: request) {
            normalized.httpBody = streamed
        }

        let activeHandler: Handler? = {
            Self.lock.lock()
            defer { Self.lock.unlock() }
            Self.capturedRequests.append(normalized)
            return Self.handler
        }()

        guard let activeHandler, let client = self.client else {
            self.client?.urlProtocol(self, didFailWithError: URLError(.badServerResponse))
            return
        }

        do {
            let (httpResponse, data, shouldHang) = try activeHandler(normalized)
            if shouldHang {
                Self.lock.lock()
                Self.hangingClients.append((self, client))
                Self.lock.unlock()
                return
            }

            if (300..<400).contains(httpResponse.statusCode),
               let loc = httpResponse.value(forHTTPHeaderField: "Location"),
               let redirectURL = URL(string: loc)
            {
                var redirectReq = URLRequest(url: redirectURL)
                redirectReq.httpMethod = "GET"
                client.urlProtocol(self, wasRedirectedTo: redirectReq, redirectResponse: httpResponse)
                client.urlProtocol(self, didReceive: httpResponse, cacheStoragePolicy: .notAllowed)
                client.urlProtocolDidFinishLoading(self)
                return
            }

            client.urlProtocol(self, didReceive: httpResponse, cacheStoragePolicy: .notAllowed)
            if !data.isEmpty {
                let chunkSize = 65_536
                var offset = 0
                while offset < data.count {
                    let end = min(offset + chunkSize, data.count)
                    client.urlProtocol(self, didLoad: data.subdata(in: offset..<end))
                    offset = end
                }
            }
            client.urlProtocolDidFinishLoading(self)
        } catch {
            client.urlProtocol(self, didFailWithError: error)
        }
    }

    override func stopLoading() {
        Self.lock.lock()
        Self.hangingClients.removeAll { $0.0 === self }
        Self.lock.unlock()
    }
}

private final class MockBiometricSigner: BiometricAssertionSigning, @unchecked Sendable {
    let lock = NSLock()
    var enrollmentProvenance: KeyOriginProvenance = .secureEnclaveHardware
    var assertionProvenance: KeyOriginProvenance = .secureEnclaveHardware
    var shouldFailEnrollment: Bool = false
    var shouldFailAssertion: Bool = false
    var returnEmptySignature: Bool = false
    var enrollCallCount: Int = 0
    var signCallCount: Int = 0

    private let p256Key = P256.Signing.PrivateKey()

    func enrollHardwareBiometricKey(
        deviceId: String,
        timestampMs: UInt64
    ) async throws -> BiometricHardwareEnrollment {
        let (fail, prov) = withLock { () -> (Bool, KeyOriginProvenance) in
            enrollCallCount += 1
            return (shouldFailEnrollment, enrollmentProvenance)
        }
        if fail {
            throw MeshProtocolError.missingBiometricSignature("Simulated biometric enrollment cancel")
        }
        let pubHex = MeshHexCodec.encodeHex(p256Key.publicKey.x963Representation)
        let derHex = MeshHexCodec.encodeHex(p256Key.publicKey.derRepresentation)
        let nonceHex = "0102030405060708090a0b0c0d0e0f10"
        let appId = "A1B2C3D4E5.design.selfware.substrate"
        let challenge = MeshProtocolSchemas.buildBiometricEnrollmentChallengeTranscript(
            deviceId: deviceId,
            platform: "ios",
            biometricPubkeyHex: pubHex,
            challengeNonceHex: nonceHex,
            timestampMs: timestampMs
        )
        let sig = try p256Key.signature(for: Data(challenge.utf8))
        let enrollSigHex = MeshHexCodec.encodeHex(sig.derRepresentation)
        let clientDataJson = try MeshProtocolSchemas.buildAppAttestClientDataJson(
            deviceId: deviceId,
            platform: "ios",
            biometricPubkeyHex: pubHex,
            challengeNonceHex: nonceHex,
            appId: appId,
            biometricEnrollmentSignatureHex: enrollSigHex
        )
        let mockCborAttest = Data("apple-app-attest-cbor-mock-\(deviceId)".utf8).base64EncodedString()
        return BiometricHardwareEnrollment(
            keyTag: "test.se.p256",
            provenance: prov,
            p256PublicKeyX963Hex: pubHex,
            p256PublicKeyDerHex: derHex,
            attestationFormat: MeshProtocolSchemas.appleAppAttestFormat,
            biometricEnrollmentSignatureHex: enrollSigHex,
            attestationChallengeTranscript: challenge,
            biometricModality: "face_id",
            appAttestAppId: appId,
            appAttestObjectB64: mockCborAttest,
            appAttestKeyId: "mock-app-attest-key-id-01",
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
        let (fail, emptySig, prov) = withLock { () -> (Bool, Bool, KeyOriginProvenance) in
            signCallCount += 1
            return (shouldFailAssertion, returnEmptySignature, assertionProvenance)
        }
        if fail {
            throw MeshProtocolError.missingBiometricSignature("User cancelled Face ID prompt")
        }
        let transcript = MeshProtocolSchemas.buildBiometricAssertionTranscript(
            deviceId: deviceId,
            approvalId: approval.approvalId,
            biometricChallengeNonce: approval.biometricChallengeNonce,
            payloadSha256: approval.payloadSha256,
            decision: decision,
            timestampMs: timestampMs,
            biometricModality: "face_id"
        )
        let sig = try p256Key.signature(for: Data(transcript.utf8))
        let mockAssertionCbor = Data("apple-app-attest-assertion-\(approval.approvalId)".utf8).base64EncodedString()
        return BiometricHardwareAssertion(
            provenance: prov,
            biometricModality: "face_id",
            p256PublicKeyX963Hex: MeshHexCodec.encodeHex(p256Key.publicKey.x963Representation),
            p256PublicKeyDerHex: MeshHexCodec.encodeHex(p256Key.publicKey.derRepresentation),
            signatureDerHex: emptySig ? "" : MeshHexCodec.encodeHex(sig.derRepresentation),
            signatureRawHex: emptySig ? "" : MeshHexCodec.encodeHex(sig.rawRepresentation),
            transcript: transcript,
            timestampMs: timestampMs,
            appAttestAssertionB64: mockAssertionCbor
        )
    }

    private func withLock<T>(_ body: () -> T) -> T {
        lock.lock()
        defer { lock.unlock() }
        return body()
    }
}

private final class SpySubstrateClient: SelfwareSubstrateManaging, @unchecked Sendable {
    private let lock = NSLock()
    let deviceKey = Curve25519.Signing.PrivateKey()
    let desktopKey = Curve25519.Signing.PrivateKey()

    var pairCallCount = 0
    var pollSignCallCount = 0
    var decideCallCount = 0
    var cancelCallCount = 0
    var lastCancelledOpId: UInt64?
    var rollbackCallCount = 0
    var networkOutcomes: [NetworkSocketOutcome] = []
    var shouldFailWidgetDispatch = false
    var widgetDispatchDelayMs: UInt64 = 0
    var apps: [MicroAppBundle] = []
    var simulatedQrPinnedSession: QrPinnedMeshSession? = nil

    var vaultKeyBackedByKeychain: Bool { true }
    var vaultKeyProvenance: KeyOriginProvenance { .keychainSoftware }
    var currentQrPinnedSession: QrPinnedMeshSession? {
        withLock { simulatedQrPinnedSession }
    }

    func reloadNativePairedMeshSession() -> QrPinnedMeshSession? {
        currentQrPinnedSession
    }

    func clearQrPinnedSession() {
        withLock { simulatedQrPinnedSession = nil }
    }

    private func withLock<T>(_ body: () -> T) -> T {
        lock.lock()
        defer { lock.unlock() }
        return body()
    }

    var desktopPubHex: String {
        MeshHexCodec.encodeHex(desktopKey.publicKey.rawRepresentation)
    }

    var desktopFingerprintHex: String {
        SHA256.hash(data: desktopKey.publicKey.rawRepresentation).map { String(format: "%02x", $0) }.joined()
    }

    var devicePubHex: String {
        MeshHexCodec.encodeHex(deviceKey.publicKey.rawRepresentation)
    }

    var deviceFingerprintHex: String {
        SHA256.hash(data: deviceKey.publicKey.rawRepresentation).map { String(format: "%02x", $0) }.joined()
    }

    func probeDevice() throws -> DeviceProbeReport {
        DeviceProbeReport(
            totalRamBytes: 8 * 1024 * 1024 * 1024,
            availableRamBytes: 4 * 1024 * 1024 * 1024,
            jetsamTier: "pro",
            recommendedKvPrecision: .rotatedQ4_0,
            recommendedMaxContext: 8192,
            gpuBackend: "Metal"
        )
    }

    func loadModels(modelsDir: URL) throws -> LoadedModelsReport {
        LoadedModelsReport(ok: true, modelsDir: modelsDir.path, routerReady: false, builderReady: false, backend: "cpu")
    }

    func voiceCommand(transcript: String, activeAppId: String?, onToken: ((String) -> Void)?) throws -> VoiceCommandResult {
        if let onToken {
            for idx in 0..<8 {
                onToken("tok\(idx) ")
            }
        }
        return VoiceCommandResult(ok: true, inferenceMode: .offlineDeterministic, toolName: "noop", spokenReply: "Done")
    }

    func dispatchAction(
        appId: String,
        actionId: String,
        inputs: [String: Any],
        searchQuery: String?,
        activeTab: String?
    ) throws -> ActionDispatchResult {
        if shouldFailWidgetDispatch {
            throw SelfwareCoreError.backendError("Simulated encrypted vault dispatch failure")
        }
        return ActionDispatchResult(
            ok: true,
            appId: appId,
            actionId: actionId,
            renderedState: RenderedAppState(
                appId: appId,
                version: 2,
                stateValues: inputs.mapValues { JsonValue.fromAny($0) }
            )
        )
    }

    func dispatchFencedWidgetAction(
        appId: String,
        expectedVersion: Int,
        opGeneration: UInt64,
        actionId: String,
        inputs: [String: JsonValue],
        searchQuery: String?,
        activeTab: String?,
        widgetKind: String? = nil
    ) throws -> ActionDispatchResult {
        _ = try SelfwareSubstrateClient.buildWidgetActionJson(
            appId: appId,
            expectedVersion: expectedVersion,
            opGeneration: opGeneration,
            actionId: actionId,
            inputs: inputs,
            searchQuery: searchQuery,
            activeTab: activeTab,
            widgetKind: widgetKind
        )
        let delay = withLock { widgetDispatchDelayMs }
        if delay > 0 {
            Thread.sleep(forTimeInterval: Double(delay) / 1000.0)
        }
        let fail = withLock { shouldFailWidgetDispatch }
        if fail {
            throw SelfwareCoreError.backendError("Simulated fenced action failure")
        }
        return ActionDispatchResult(
            ok: true,
            appId: appId,
            actionId: actionId,
            renderedState: RenderedAppState(
                appId: appId,
                version: expectedVersion + 1,
                stateValues: inputs
            )
        )
    }

    func routeVoiceIntent(transcript: String) throws -> VoiceIntentResult {
        VoiceIntentResult(intent: "noop", targetAppId: nil, spokenReply: "", confidence: 1.0, routedByModel: "test")
    }

    func buildOrEditMicroApp(appId: String, voiceInstruction: String, onToken: @escaping (String) -> Bool) throws -> MicroAppBundle {
        throw SelfwareCoreError.backendError("unused")
    }

    func cancelOperation(_ operationId: UInt64) -> Int32 {
        guard operationId > 0 else { return -1 }
        withLock {
            cancelCallCount += 1
            lastCancelledOpId = operationId
        }
        return 1
    }

    func cancelActiveOperation() -> Bool {
        withLock {
            cancelCallCount += 1
            lastCancelledOpId = 0
        }
        return true
    }

    func listMicroApps() throws -> [MicroAppBundle] {
        withLock { apps }
    }

    func getMicroApp(appId: String) throws -> MicroAppBundle {
        guard let found = withLock({ apps.first(where: { $0.appId == appId }) }) else {
            throw SelfwareCoreError.backendError("missing app")
        }
        return found
    }

    func rollbackMicroApp(appId: String) throws -> MicroAppBundle {
        withLock {
            rollbackCallCount += 1
        }
        let rolled = MicroAppBundle(
            appId: appId,
            name: "Recovered App",
            version: 1,
            summary: "Rolled back snapshot",
            ui: UiNode(id: "root", kind: .text, text: "v1"),
            state: ["note": "restored_v1"]
        )
        withLock {
            apps = [rolled]
        }
        return rolled
    }

    func privacyLedger() throws -> PrivacyLedger {
        let lanSent = withLock {
            networkOutcomes.filter { !$0.blocked }.reduce(UInt64(0)) { $0 + $1.txBytes }
        }
        let blocks = withLock {
            UInt64(networkOutcomes.filter(\.blocked).count)
        }
        return PrivacyLedger(
            privacyMode: .allowPrivateLanPairing,
            airGapLocked: false,
            cloudBytesSent: 0,
            lanBytesSent: lanSent,
            egressBlocks: blocks,
            activeModels: []
        )
    }

    func jepaSuggestNextSteps(transcript: String, activeAppId: String?, topK: UInt32) throws -> JepaPredictionReport {
        JepaPredictionReport()
    }

    func pairLanNode(
        pairingUri: String,
        deviceId: String,
        deviceName: String,
        platform: String,
        timestampMs: UInt64,
        hardwareEnrollment: BiometricHardwareEnrollment
    ) throws -> MeshPairHandshakeBundle {
        withLock { pairCallCount += 1 }
        let hw = hardwareEnrollment
        if !hw.provenance.isAllowedForRemoteApprovalRelease {
            throw SelfwareCoreError.untrustedKeyProvenance(hw.provenance.rawValue)
        }
        let endpoint = "http://192.168.1.42:7777"
        let ts = timestampMs > 0 ? timestampMs : 1_760_000_000_000
        var requestBodyObj: [String: Any] = [
            "device_id": deviceId,
            "device_name": deviceName,
            "platform": platform,
            "device_public_key_hex": devicePubHex,
            "totp_code": "123456",
            "timestamp_ms": ts,
        ]
        do {
            let bindTx = MeshProtocolSchemas.buildBiometricKeyBindTranscript(
                deviceId: deviceId,
                devicePublicKeyHex: devicePubHex,
                biometricPubkeyHex: hw.p256PublicKeyX963Hex,
                timestampMs: ts
            )
            let bindSig = try deviceKey.signature(for: Data(bindTx.utf8))
            var hwObj: [String: Any] = [
                "algorithm": hw.algorithm,
                "biometric_pubkey_hex": hw.p256PublicKeyX963Hex,
                "key_provenance": hw.provenance.rawValue,
                "hardware_backed": hw.provenance.isAllowedForRemoteApprovalRelease,
                "attestation_format": hw.attestationFormat,
                "biometric_enrollment_signature_hex": hw.biometricEnrollmentSignatureHex,
            ]
            if let appId = hw.appAttestAppId { hwObj["app_attest_app_id"] = appId }
            if let objB64 = hw.appAttestObjectB64 { hwObj["app_attest_object_b64"] = objB64 }
            if let keyId = hw.appAttestKeyId { hwObj["app_attest_key_id"] = keyId }
            if let clientJson = hw.appAttestClientDataJson { hwObj["app_attest_client_data_json"] = clientJson }
            if let nonceHex = hw.challengeNonceHex { hwObj["challenge_nonce_hex"] = nonceHex }
            requestBodyObj["biometric_pubkey_hex"] = hw.p256PublicKeyX963Hex.lowercased()
            requestBodyObj["biometric_key_algorithm"] = hw.algorithm
            requestBodyObj["biometric_key_bind_sig_hex"] = MeshHexCodec.encodeHex(bindSig)
            requestBodyObj["biometric_hardware_attestation"] = hwObj
        }
        let jsonObj: [String: Any] = [
            "endpoint": endpoint,
            "pair_url": "\(endpoint)/api/mesh/pair",
            "desktop_public_key_hex": desktopPubHex,
            "desktop_fingerprint_hex": desktopFingerprintHex,
            "device_id": deviceId,
            "device_public_key_hex": devicePubHex,
            "device_fingerprint_hex": deviceFingerprintHex,
            "totp_code": "123456",
            "timestamp_ms": ts,
            "request_body": requestBodyObj,
            "cloud_bytes_sent": 0,
        ]
        let data = try JSONSerialization.data(withJSONObject: jsonObj)
        let bundle = try JSONDecoder().decode(MeshPairHandshakeBundle.self, from: data)
        withLock {
            simulatedQrPinnedSession = QrPinnedMeshSession(
                endpoint: endpoint,
                desktopPubkeyHex: desktopPubHex,
                desktopFingerprintHex: desktopFingerprintHex,
                deviceId: deviceId,
                pinnedAtUnixMs: ts,
                desktopAckVerified: false
            )
        }
        return bundle
    }

    func signMeshPollHeaders(
        endpoint: String,
        deviceId: String,
        timestampMs: UInt64
    ) throws -> MeshSignedPollHeaders {
        withLock { pollSignCallCount += 1 }
        let ts = timestampMs > 0 ? timestampMs : 1_760_000_000_500
        return try MeshSignedPollHeaders.signWithEd25519(
            privateKey: deviceKey,
            deviceId: deviceId,
            timestampMs: ts
        )
    }

    func decideRemoteApproval(
        approvalId: String,
        payloadSha256: String,
        decision: String,
        biometricModality: String,
        deviceId: String,
        endpoint: String?,
        timestampMs: UInt64,
        biometricChallengeNonce: String?,
        hardwareAssertion: BiometricHardwareAssertion
    ) throws -> MeshApprovalDecisionBundle {
        withLock { decideCallCount += 1 }
        guard let nonce = biometricChallengeNonce, !nonce.isEmpty else {
            throw MeshProtocolError.missingBiometricChallengeNonce
        }
        guard let assertionB64 = hardwareAssertion.appAttestAssertionB64?.trimmingCharacters(in: .whitespacesAndNewlines),
              !assertionB64.isEmpty
        else {
            throw MeshProtocolError.missingBiometricSignature("Missing app_attest_assertion_b64")
        }
        let ts = timestampMs > 0 ? timestampMs : 1_760_000_001_000
        let transcript = "\(approvalId):\(payloadSha256.lowercased()):\(decision.lowercased()):\(ts):\(biometricModality)"
        let sig = try deviceKey.signature(for: Data(transcript.utf8))
        let jsonObj: [String: Any] = [
            "approval_id": approvalId,
            "decision": decision,
            "biometric_modality": biometricModality,
            "device_id": deviceId,
            "device_public_key_hex": devicePubHex,
            "timestamp_ms": ts,
            "request_body": [
                "device_id": deviceId,
                "payload_sha256": payloadSha256,
                "decision": decision,
                "timestamp_ms": ts,
                "biometric_modality": biometricModality,
                "signature_hex": MeshHexCodec.encodeHex(sig),
                "biometric_challenge_nonce": nonce,
                "app_attest_assertion_b64": assertionB64,
                "biometric_p256_sig_der_hex": hardwareAssertion.signatureDerHex,
            ],
            "cloud_bytes_sent": 0,
        ]
        let data = try JSONSerialization.data(withJSONObject: jsonObj)
        return try JSONDecoder().decode(MeshApprovalDecisionBundle.self, from: data)
    }

    func recordNetworkOutcome(_ outcome: NetworkSocketOutcome) throws -> PrivacyLedger? {
        withLock {
            networkOutcomes.append(outcome)
            if (outcome.purpose == "mesh_pair" || outcome.purpose == "lan_pairing_verified"),
               !outcome.blocked,
               let status = outcome.statusCode,
               (200...299).contains(status),
               let pending = simulatedQrPinnedSession
            {
                simulatedQrPinnedSession = QrPinnedMeshSession(
                    endpoint: pending.endpoint,
                    desktopPubkeyHex: pending.desktopPubkeyHex,
                    desktopFingerprintHex: pending.desktopFingerprintHex,
                    deviceId: pending.deviceId,
                    pinnedAtUnixMs: pending.pinnedAtUnixMs,
                    desktopAckVerified: true
                )
            }
        }
        return try privacyLedger()
    }

    func onLifecycleEvent(_ event: MobileLifecycleEvent, thermalLevel: MobileThermalLevel) {}

    func buildValidPairAckData(deviceId: String, timestampMs: UInt64) throws -> Data {
        let ackTranscript = MeshProtocolSchemas.buildPairedAckTranscript(
            deviceId: deviceId,
            devicePublicKeyHex: devicePubHex,
            timestampMs: timestampMs
        )
        let desktopSig = try desktopKey.signature(for: Data(ackTranscript.utf8))
        let ack = MeshPairAckEnvelope(
            status: "paired",
            hubId: "hub_0123456789abcdef0123456789abcdef",
            deviceId: deviceId,
            deviceFingerprintHex: deviceFingerprintHex,
            desktopPublicKeyHex: desktopPubHex,
            desktopFingerprintHex: desktopFingerprintHex,
            desktopSignatureHex: MeshHexCodec.encodeHex(desktopSig),
            upstreamPrivacyTier: "sovereign_loopback",
            stateVersion: 1,
            cloudBytesSent: 0
        )
        return try JSONEncoder().encode(ack)
    }

    func buildValidPollAckData(
        deviceId: String,
        requestTimestampMs: UInt64,
        polledAtUnixMs: UInt64,
        approvals: [[String: Any]]
    ) throws -> Data {
        let cardsData = try JSONSerialization.data(withJSONObject: approvals)
        let cards: [SelfwareCoreBridge.MobilePendingApproval] = try JSONDecoder().decode(
            [SelfwareCoreBridge.MobilePendingApproval].self,
            from: cardsData
        )
        let digest = MeshProtocolSchemas.computeApprovalsDigestSha256(approvals: cards)
        let tx = MeshProtocolSchemas.buildPollAckTranscript(
            deviceId: deviceId,
            requestTimestampMs: requestTimestampMs,
            polledAtUnixMs: polledAtUnixMs,
            count: cards.count,
            approvalsDigestSha256: digest
        )
        let sig = try desktopKey.signature(for: Data(tx.utf8))
        let payload: [String: Any] = [
            "approvals": approvals,
            "count": approvals.count,
            "polled_at_ms": polledAtUnixMs,
            "polled_at_unix_ms": polledAtUnixMs,
            "approvals_digest_sha256": digest,
            "desktop_public_key_hex": desktopPubHex,
            "desktop_fingerprint_hex": desktopFingerprintHex,
            "desktop_signature_hex": MeshHexCodec.encodeHex(sig),
            "cloud_bytes_sent": 0,
        ]
        return try JSONSerialization.data(withJSONObject: payload)
    }

    func buildSignedDecideAckData(
        approvalId: String,
        deviceId: String,
        decision: String,
        permissionAnswer: String,
        payloadSha256: String,
        toctouMode: String? = nil,
        toctouVerified: Bool,
        workspaceToctouVerified: Bool? = nil,
        closureToctouVerified: Bool? = nil,
        idempotentReplay: Bool = false,
        biometricKeySignatureValid: Bool = true,
        hardwareAttestationVerified: Bool,
        biometricVerified: Bool,
        decidedAtUnixMs: UInt64
    ) throws -> Data {
        let resolvedMode = toctouMode ?? (toctouVerified ? "workspace_files" : "none")
        let wsVerified = workspaceToctouVerified ?? (resolvedMode == "workspace_files" && toctouVerified)
        let clVerified = closureToctouVerified ?? ((resolvedMode == "workspace_files" || resolvedMode == "closure") && toctouVerified)
        let tx = MeshProtocolSchemas.buildDecideAckTranscript(
            approvalId: approvalId,
            deviceId: deviceId,
            decision: decision,
            permissionAnswer: permissionAnswer,
            payloadSha256: payloadSha256,
            toctouMode: resolvedMode,
            toctouVerified: toctouVerified,
            workspaceToctouVerified: wsVerified,
            closureToctouVerified: clVerified,
            idempotentReplay: idempotentReplay,
            hardwareAttestationVerified: hardwareAttestationVerified,
            decidedAtUnixMs: decidedAtUnixMs,
            cloudBytesSent: 0
        )
        let sig = try desktopKey.signature(for: Data(tx.utf8))
        let payload: [String: Any] = [
            "status": "decided",
            "idempotent_replay": idempotentReplay,
            "approval_id": approvalId,
            "decided_by_device_id": deviceId,
            "decision": decision,
            "permission_answer": permissionAnswer,
            "payload_sha256": payloadSha256,
            "toctou_mode": resolvedMode,
            "toctou_verified": toctouVerified,
            "workspace_toctou_verified": wsVerified,
            "closure_toctou_verified": clVerified,
            "biometric_key_signature_valid": biometricKeySignatureValid,
            "hardware_attestation_verified": hardwareAttestationVerified,
            "biometric_verified": biometricVerified,
            "server_commit_timestamp_ms": decidedAtUnixMs,
            "decided_at_unix_ms": decidedAtUnixMs,
            "decided_at_ms": decidedAtUnixMs,
            "desktop_public_key_hex": desktopPubHex,
            "desktop_fingerprint_hex": desktopFingerprintHex,
            "desktop_signature_hex": MeshHexCodec.encodeHex(sig),
            "cloud_bytes_sent": 0,
        ]
        return try JSONSerialization.data(withJSONObject: payload)
    }
}

// MARK: - Design System, DeviceMeshHub Protocol, Air-Gap & Fail-Closed Behavioral Suite

final class DesignSystemAccessibilityTests: XCTestCase {
    override func tearDown() {
        MockAirGapURLProtocol.reset()
        super.tearDown()
    }

    private func makeMockSessionConfiguration() -> URLSessionConfiguration {
        let cfg = URLSessionConfiguration.ephemeral
        cfg.protocolClasses = [MockAirGapURLProtocol.self]
        cfg.waitsForConnectivity = false
        return cfg
    }

    func testElevatedDarkSurfacesAvoidPureBlack() {
        XCTAssertGreaterThan(SelfwarePalette.canvasRgb.r, 0.0)
        XCTAssertGreaterThan(SelfwarePalette.canvasRgb.g, 0.0)
        XCTAssertGreaterThan(SelfwarePalette.canvasRgb.b, 0.0)
        XCTAssertLessThan(SelfwarePalette.canvasRgb.relativeLuminance, SelfwarePalette.panelRgb.relativeLuminance)
        XCTAssertLessThan(SelfwarePalette.panelRgb.relativeLuminance, SelfwarePalette.panelAltRgb.relativeLuminance)
    }

    func testAllTextAndSemanticTokensMeetWcagAAOnAllDarkSurfaces() {
        let surfaces: [(String, SelfwarePalette.Rgb)] = [
            ("canvas", SelfwarePalette.canvasRgb),
            ("panel", SelfwarePalette.panelRgb),
            ("panelAlt", SelfwarePalette.panelAltRgb),
        ]
        let foregrounds: [(String, SelfwarePalette.Rgb)] = [
            ("textPrimary", SelfwarePalette.textPrimaryRgb),
            ("textSecondary", SelfwarePalette.textSecondaryRgb),
            ("textMuted", SelfwarePalette.textMutedRgb),
            ("statusVerified", SelfwarePalette.statusVerifiedRgb),
            ("statusPartial", SelfwarePalette.statusPartialRgb),
            ("statusBlocked", SelfwarePalette.statusBlockedRgb),
            ("statusInfo", SelfwarePalette.statusInfoRgb),
        ]

        for (fgName, fg) in foregrounds {
            for (bgName, bg) in surfaces {
                let ratio = fg.contrastRatio(against: bg)
                XCTAssertGreaterThanOrEqual(
                    ratio,
                    4.5,
                    "\(fgName) on \(bgName) failed WCAG AA 4.5:1 (got \(String(format: "%.2f", ratio)):1)"
                )
            }
        }
    }

    func testErgonomicTouchTargetsTypographyAndMotionBounds() {
        XCTAssertGreaterThanOrEqual(SelfwareMetrics.minTouchTarget, 44.0)
        XCTAssertGreaterThanOrEqual(SelfwareMetrics.minBodyPointSize, 16.0)
        XCTAssertGreaterThanOrEqual(SelfwareMetrics.minMonoPointSize, 13.0)
        XCTAssertGreaterThanOrEqual(SelfwareMetrics.fastTransitionSeconds, 0.15)
        XCTAssertLessThanOrEqual(SelfwareMetrics.standardTransitionSeconds, 0.30)
    }

    func testControlPlaneDomainAndBootRecipes() {
        XCTAssertEqual(ExecutionMode.allCases.count, 4)
        XCTAssertEqual(SwarmWorkerRole.allCases.count, 5)
        XCTAssertEqual(BootRecipeCardSpec.mobileRecipes.count, 4)
        XCTAssertTrue(BootRecipeCardSpec.mobileRecipes.contains { $0.isLanOffload })
        XCTAssertEqual(DeviceJetsamTier.ram8GBPlus.displayTitle(isPad: true), "8 GB+ iPad (Pro Full Cohort)")
        XCTAssertEqual(DeviceJetsamTier.ram8GBPlus.displayTitle(isPad: false), "8 GB+ iPhone (Pro Full Cohort)")
    }

    func testSovereignLanUrlGuardRejectsPublicAndSpoofedHosts() {
        let allowed = [
            "http://127.0.0.1:7777",
            "http://localhost:7777",
            "http://192.168.1.42:7777",
            "http://10.0.0.12:8080",
            "http://172.16.5.4:8080",
            "http://100.88.12.4:7777",
            "https://mac-studio.local:7777",
        ]
        for raw in allowed {
            XCTAssertTrue(
                ControlPlaneStore.isSovereignLanUrl(URL(string: raw)!),
                "Expected sovereign LAN URL to be allowed: \(raw)"
            )
        }

        let blocked = [
            "https://example.com/api/mesh/approvals",
            "http://8.8.8.8:7777",
            "http://10.1.2.3.attacker.com:7777",
            "http://192.168.1.1.evil.com:7777",
            "http://100.100.100.200:80",
            "http://user:pass@192.168.1.42:7777",
            "file:///etc/passwd",
        ]
        for raw in blocked {
            XCTAssertFalse(
                ControlPlaneStore.isSovereignLanUrl(URL(string: raw)!),
                "Expected non-LAN / spoofed URL to be blocked: \(raw)"
            )
        }
    }

    // MARK: - P1 #8 & P1 #9 (1): Production ControlPlaneStore Defaults Empty & Unmeasured

    @MainActor
    func testProductionControlPlaneDefaultsToEmptyAndUnmeasuredAndRealAbortRollback() async {
        let spy = SpySubstrateClient()
        let controller = AirGapNetworkController(initiallyHardLocked: true, nativeClient: spy)
        let store = ControlPlaneStore(arguments: [], networkController: controller, client: spy)

        XCTAssertFalse(store.isPreviewMode)
        XCTAssertTrue(store.pendingApprovals.isEmpty, "Production must start with 0 pendingApprovals")
        XCTAssertTrue(store.displayedApprovals.isEmpty)
        XCTAssertTrue(store.pdvrCards.isEmpty, "Production must start with 0 PDVR cards")
        XCTAssertTrue(store.filteredCards.isEmpty)
        XCTAssertTrue(store.checkpoints.isEmpty, "Production must start with 0 checkpoints")
        XCTAssertNil(store.contextUsedTokens)
        XCTAssertNil(store.contextWindowTokens)
        XCTAssertNil(store.budgetUsedPercent)
        XCTAssertNil(store.contextFraction)
        XCTAssertEqual(store.displayedContextSummary, "UNMEASURED")
        XCTAssertEqual(store.displayedBudgetSummary, "UNMEASURED")
        XCTAssertFalse(store.canAbortActiveOperation)

        // Idle abort does not invoke cancelOperation or fabricate paused state
        store.togglePauseKillSwitch()
        XCTAssertEqual(spy.cancelCallCount, 0)
        XCTAssertEqual(store.meshStatusNote, "No active operation to abort.")

        // Active operation abort invokes real cancelOperation(activeOperationId)
        store.beginActiveOperation(id: 77)
        XCTAssertTrue(store.canAbortActiveOperation)
        store.togglePauseKillSwitch()
        XCTAssertEqual(spy.cancelCallCount, 1)
        XCTAssertEqual(spy.lastCancelledOpId, 77)
        XCTAssertFalse(store.canAbortActiveOperation)

        // Production checkpoint resume calls real rollbackMicroApp(appId:)
        let ckpt = FrostCheckpointEntry(
            id: "habit_app-v1",
            label: "Habit App · Rollback to v1",
            timestamp: "2026-12-16T12:00:00Z",
            state: .verified,
            appId: "habit_app"
        )
        let recovery = await store.resumeCheckpointAsync(ckpt)
        if case .failure(let err) = recovery {
            XCTFail("Expected real vault rollback to succeed, got \(err)")
        }
        XCTAssertEqual(spy.rollbackCallCount, 1)
    }

    // MARK: - P0 #2 & P0 #3 & P1 #9 (2): Transactional Pairing, Signed Polling, & Hardware-Backed Decisions

    @MainActor
    func testRealDeviceMeshPairingPollingAndFailedSigningOrNon2xxKeepsApprovalPending() async throws {
        let spy = SpySubstrateClient()
        let signer = MockBiometricSigner()
        let controller = AirGapNetworkController(
            initiallyHardLocked: false,
            configuration: makeMockSessionConfiguration(),
            dnsResolver: { _ in ["192.168.1.42"] },
            nativeClient: spy
        )
        let store = ControlPlaneStore(
            arguments: [],
            networkController: controller,
            client: spy,
            biometricSigner: signer
        )

        let qrPinnedUri =
            "selfware://mesh/pair?v=1&ep=http%3A%2F%2F192.168.1.42%3A7777&pk=\(spy.desktopPubHex)&sec=\(String(repeating: "a5", count: 32))&fp=\(spy.desktopFingerprintHex)"

        // 0. Unpinned QR URI (missing `ep` / `pk`) MUST fail closed before enrollment/network!
        let unpinnedPair = await store.pairDesktopNode(pairingUri: "selfware://mesh/pair?v=1")
        XCTAssertNil(store.pairedEndpoint)
        if case .success = unpinnedPair {
            XCTFail("Expected unpinned QR URI missing pk/ep to fail closed")
        }

        // 1. Legacy/software key provenance refused during pairing
        signer.enrollmentProvenance = .legacyMigrated
        let legacyPair = await store.pairDesktopNode(pairingUri: qrPinnedUri)
        XCTAssertNil(store.pairedEndpoint, "Legacy key provenance must never mark pairedEndpoint")
        if case .success = legacyPair {
            XCTFail("Expected legacy migrated biometric key to be refused")
        }
        signer.enrollmentProvenance = .secureEnclaveHardware

        // 2. HTTP 500 or forged desktop_signature_hex MUST NOT mark node paired even after local handshake builds
        MockAirGapURLProtocol.install { req in
            let resp = HTTPURLResponse(url: req.url!, statusCode: 500, httpVersion: "HTTP/1.1", headerFields: nil)!
            return (resp, Data(#"{"error":"mesh_persistence_failed","detail":"disk full"}"#.utf8), false)
        }
        let http500Pair = await store.pairDesktopNode(pairingUri: qrPinnedUri)
        XCTAssertEqual(spy.pairCallCount, 1)
        XCTAssertNil(store.pairedEndpoint, "Local pairLanNode construction must NOT mark node paired on HTTP 500")
        XCTAssertNil(store.qrPinnedMeshSession, "Pending QR-pinned session must roll back on HTTP 500")
        if case .success = http500Pair {
            XCTFail("Expected HTTP 500 pairing to fail")
        }

        // Forged Ed25519 desktop signature rejected
        MockAirGapURLProtocol.install { req in
            let forged: [String: Any] = [
                "status": "paired",
                "device_id": "ios-selfware-mobile",
                "device_fingerprint_hex": spy.deviceFingerprintHex,
                "desktop_public_key_hex": spy.desktopPubHex,
                "desktop_fingerprint_hex": spy.desktopFingerprintHex,
                "desktop_signature_hex": String(repeating: "aa", count: 64),
                "upstream_privacy_tier": "sovereign_loopback",
                "state_version": 1,
                "cloud_bytes_sent": 0,
            ]
            let data = try JSONSerialization.data(withJSONObject: forged)
            let resp = HTTPURLResponse(url: req.url!, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: nil)!
            return (resp, data, false)
        }
        let forgedPair = await store.pairDesktopNode(pairingUri: qrPinnedUri)
        XCTAssertNil(store.pairedEndpoint, "Forged desktop_signature_hex must NOT mark node paired")
        XCTAssertNil(store.qrPinnedMeshSession, "Forged ack must roll back pending QR-pinned session")
        if case .success = forgedPair {
            XCTFail("Expected forged desktop Ed25519 signature to fail")
        }

        // 3. Valid HTTP 200 + valid desktop Ed25519 signature marks pairedEndpoint & attaches nested apple_app_attest_cbor_v1 + Ed25519 key bind sig
        MockAirGapURLProtocol.install { req in
            let bodyObj = (try? JSONSerialization.jsonObject(with: req.httpBody ?? Data()) as? [String: Any]) ?? [:]
            let bindSigHex = bodyObj["biometric_key_bind_sig_hex"] as? String ?? ""
            XCTAssertEqual(bindSigHex.count, 128)
            let nestedHw = try XCTUnwrap(bodyObj["biometric_hardware_attestation"] as? [String: Any])
            XCTAssertEqual(nestedHw["attestation_format"] as? String, MeshProtocolSchemas.appleAppAttestFormat)
            XCTAssertEqual(nestedHw["app_attest_app_id"] as? String, "A1B2C3D4E5.design.selfware.substrate")
            XCTAssertNotNil(nestedHw["app_attest_object_b64"] as? String)
            XCTAssertNotNil(nestedHw["app_attest_key_id"] as? String)
            XCTAssertNotNil(nestedHw["app_attest_client_data_json"] as? String)
            XCTAssertNotNil(nestedHw["biometric_enrollment_signature_hex"] as? String)
            let ts = (bodyObj["timestamp_ms"] as? UInt64)
                ?? UInt64((bodyObj["timestamp_ms"] as? Int) ?? 0)
            let devId = (bodyObj["device_id"] as? String) ?? "ios-selfware-mobile"
            let ackData = try spy.buildValidPairAckData(deviceId: devId, timestampMs: ts)
            let resp = HTTPURLResponse(url: req.url!, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: nil)!
            return (resp, ackData, false)
        }
        let validPair = await store.pairDesktopNode(pairingUri: qrPinnedUri)
        guard case .success = validPair else {
            XCTFail("Expected valid HTTP 200 + Ed25519 ack to pair cleanly: \(validPair)")
            return
        }
        XCTAssertEqual(store.pairedEndpoint, "http://192.168.1.42:7777")
        XCTAssertTrue(store.isPairedOverLan)
        XCTAssertTrue(store.hasVerifiedQrPinnedSession)

        // 4. Signed GET /api/mesh/approvals attaches x-selfware-mesh-{device,ts,sig} and verifies Ed25519 signed poll response
        let shaHex = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        let challengeNonce = "nonce_server_challenge_9876543210"
        let pollNowMs = UInt64(Date().timeIntervalSince1970 * 1000)
        MockAirGapURLProtocol.install { req in
            let reqDev = try XCTUnwrap(req.value(forHTTPHeaderField: "x-selfware-mesh-device"))
            let reqTsStr = try XCTUnwrap(req.value(forHTTPHeaderField: "x-selfware-mesh-ts"))
            let reqTs = try XCTUnwrap(UInt64(reqTsStr))
            let sigHex = req.value(forHTTPHeaderField: "x-selfware-mesh-sig") ?? ""
            XCTAssertEqual(sigHex.count, 128)
            let data = try spy.buildValidPollAckData(
                deviceId: reqDev,
                requestTimestampMs: reqTs,
                polledAtUnixMs: reqTs + 5,
                approvals: [
                    [
                        "approval_id": "appr_live_01",
                        "tool_name": "shell_exec",
                        "risk_label": "[executes command]",
                        "summary": "Run cargo test --lib",
                        "diff_or_preview": "cargo test --lib",
                        "payload_sha256": shaHex,
                        "biometric_challenge_nonce": challengeNonce,
                        "created_at_ms": pollNowMs - 1_000,
                        "expires_at_ms": pollNowMs + 300_000,
                    ],
                ]
            )
            let resp = HTTPURLResponse(url: req.url!, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: nil)!
            return (resp, data, false)
        }

        let polled = await store.pollDesktopApprovals(airGapHardLock: false)
        guard case .success(let cards) = polled, let liveApproval = cards.first else {
            XCTFail("Expected signed approvals poll to decode { approvals, count }: \(polled)")
            return
        }
        XCTAssertEqual(store.pendingApprovals.count, 1)
        XCTAssertEqual(liveApproval.biometricChallengeNonce, challengeNonce)

        // 5a. Biometric signing cancellation / nil signature MUST keep approval pending & NEVER say "Approved once"
        signer.shouldFailAssertion = true
        let failedSig = await store.submitApprovalDecision(for: liveApproval, decision: "once")
        if case .success = failedSig {
            XCTFail("Expected biometric failure to reject decision")
        }
        XCTAssertEqual(store.pendingApprovals.count, 1, "Approval MUST remain in pendingApprovals on signing failure")
        XCTAssertNil(store.lastDecisionReceipt, "Must NEVER emit 'Approved once' on failed signing")
        XCTAssertNotNil(store.lastDecisionError)
        signer.shouldFailAssertion = false

        // 5b. Legacy synchronous recordDecision with nil callback also keeps approval pending
        store.recordDecision(for: liveApproval, decision: "once", modifyNote: nil, signDecision: { _, _ in nil })
        XCTAssertEqual(store.pendingApprovals.count, 1)
        XCTAssertNil(store.lastDecisionReceipt)

        // 5c. Non-hardware (.keychainSoftware) provenance refused for remote approval release
        signer.assertionProvenance = .keychainSoftware
        let swProvOutcome = await store.submitApprovalDecision(for: liveApproval, decision: "once")
        if case .success = swProvOutcome {
            XCTFail("Expected software key provenance to be refused")
        }
        XCTAssertEqual(store.pendingApprovals.count, 1)
        XCTAssertNil(store.lastDecisionReceipt)
        signer.assertionProvenance = .secureEnclaveHardware

        // 5d. Non-2xx HTTP (409 TOCTOU conflict) keeps approval pending
        MockAirGapURLProtocol.install { req in
            let resp = HTTPURLResponse(url: req.url!, statusCode: 409, httpVersion: "HTTP/1.1", headerFields: nil)!
            return (resp, Data(#"{"error":"approval_workspace_toctou_mismatch","detail":"file mutated"}"#.utf8), false)
        }
        let http409 = await store.submitApprovalDecision(for: liveApproval, decision: "once")
        if case .success = http409 {
            XCTFail("Expected HTTP 409 to keep approval pending")
        }
        XCTAssertEqual(store.pendingApprovals.count, 1)
        XCTAssertNil(store.lastDecisionReceipt)
        XCTAssertTrue(store.lastDecisionError?.contains("409") == true)

        // 5e. HTTP 200 with hardware_attestation_verified == false on "once" MUST fail closed & keep approval pending!
        let pairedDevId = store.pairedDeviceId
        MockAirGapURLProtocol.install { req in
            let data = try spy.buildSignedDecideAckData(
                approvalId: liveApproval.approvalId,
                deviceId: pairedDevId,
                decision: "once",
                permissionAnswer: "once",
                payloadSha256: shaHex,
                toctouVerified: true,
                hardwareAttestationVerified: false,
                biometricVerified: false,
                decidedAtUnixMs: UInt64(Date().timeIntervalSince1970 * 1000)
            )
            let resp = HTTPURLResponse(url: req.url!, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: nil)!
            return (resp, data, false)
        }
        let unattested = await store.submitApprovalDecision(for: liveApproval, decision: "once")
        if case .success = unattested {
            XCTFail("Expected hardware_attestation_verified == false on 'once' to fail closed")
        }
        XCTAssertEqual(store.pendingApprovals.count, 1, "Approval must remain pending when hardware attestation is unverified")
        XCTAssertNil(store.lastDecisionReceipt)

        // 5e-2. HTTP 200 with toctou_verified == false MUST also fail closed & keep approval pending!
        MockAirGapURLProtocol.install { req in
            let data = try spy.buildSignedDecideAckData(
                approvalId: liveApproval.approvalId,
                deviceId: pairedDevId,
                decision: "once",
                permissionAnswer: "once",
                payloadSha256: shaHex,
                toctouVerified: false,
                hardwareAttestationVerified: true,
                biometricVerified: true,
                decidedAtUnixMs: UInt64(Date().timeIntervalSince1970 * 1000)
            )
            let resp = HTTPURLResponse(url: req.url!, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: nil)!
            return (resp, data, false)
        }
        let toctouBlocked = await store.submitApprovalDecision(for: liveApproval, decision: "once")
        if case .success = toctouBlocked {
            XCTFail("Expected toctou_verified == false to fail closed before commit")
        }
        XCTAssertEqual(store.pendingApprovals.count, 1)
        XCTAssertNil(store.lastDecisionReceipt)

        // 5f. Verified HTTP 200 + signed desktop ack + toctou_verified == true + hardware_attestation_verified == true commits and removes approval
        MockAirGapURLProtocol.install { req in
            let bodyObj = (try? JSONSerialization.jsonObject(with: req.httpBody ?? Data()) as? [String: Any]) ?? [:]
            XCTAssertEqual(bodyObj["biometric_challenge_nonce"] as? String, challengeNonce)
            XCTAssertNotNil(bodyObj["biometric_p256_sig_der_hex"])
            let data = try spy.buildSignedDecideAckData(
                approvalId: liveApproval.approvalId,
                deviceId: pairedDevId,
                decision: "once",
                permissionAnswer: "once",
                payloadSha256: shaHex,
                toctouVerified: true,
                hardwareAttestationVerified: true,
                biometricVerified: true,
                decidedAtUnixMs: UInt64(Date().timeIntervalSince1970 * 1000)
            )
            let resp = HTTPURLResponse(url: req.url!, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: nil)!
            return (resp, data, false)
        }
        let committed = await store.submitApprovalDecision(for: liveApproval, decision: "once")
        guard case .success = committed else {
            XCTFail("Expected hardware-attested HTTP 200 ack to commit: \(committed)")
            return
        }
        XCTAssertTrue(store.pendingApprovals.isEmpty, "Committed approval must be removed after verified ack")
        XCTAssertNotNil(store.lastDecisionReceipt)
        XCTAssertNil(store.lastDecisionError)
        XCTAssertGreaterThan(controller.telemetrySnapshot.lanTxBytes, 0)
        XCTAssertGreaterThan(controller.telemetrySnapshot.lanRxBytes, 0)
    }

    // MARK: - P1 #8 & P1 #9 (3): Preview Sandbox Never Invokes Production FFI or Mutates Ledger

    @MainActor
    func testPreviewModeNeverInvokesProductionFfiOrIncrementsNetworkLedger() async throws {
        let spy = SpySubstrateClient()
        let signer = MockBiometricSigner()
        let controller = AirGapNetworkController(
            initiallyHardLocked: false,
            configuration: makeMockSessionConfiguration(),
            nativeClient: spy
        )
        let store = ControlPlaneStore(
            arguments: ["-SELFWARE_CONTROL_PREVIEW"],
            networkController: controller,
            client: spy,
            biometricSigner: signer
        )

        XCTAssertTrue(store.isPreviewMode)
        XCTAssertTrue(store.pendingApprovals.isEmpty, "Live pendingApprovals must stay empty in Preview Mode")
        XCTAssertEqual(store.displayedApprovals.count, 1)

        let previewCard = try XCTUnwrap(store.displayedApprovals.first)
        _ = await store.submitApprovalDecision(for: previewCard, decision: "once")
        _ = await store.pairDesktopNode(pairingUri: "selfware://mesh/pair?v=1")
        _ = await store.pollDesktopApprovals(airGapHardLock: false)
        store.togglePauseKillSwitch()
        if let demoCkpt = store.displayedCheckpoints.first {
            _ = await store.resumeCheckpointAsync(demoCkpt)
        }

        XCTAssertEqual(spy.pairCallCount, 0)
        XCTAssertEqual(spy.pollSignCallCount, 0)
        XCTAssertEqual(spy.decideCallCount, 0)
        XCTAssertEqual(spy.cancelCallCount, 0)
        XCTAssertEqual(spy.rollbackCallCount, 0)
        XCTAssertEqual(signer.enrollCallCount, 0)
        XCTAssertEqual(signer.signCallCount, 0)
        XCTAssertTrue(spy.networkOutcomes.isEmpty)
        XCTAssertEqual(controller.telemetrySnapshot.lanTxBytes, 0)
        XCTAssertEqual(controller.telemetrySnapshot.lanRxBytes, 0)
        XCTAssertTrue(MockAirGapURLProtocol.requestsSnapshot().isEmpty)
    }

    // MARK: - P0 #3, P0 #4 & P1 #9 (4): Envelope Validation, DNS Rebinding, Redirects, 1 MiB Cap, & Hard-Lock Quiescence

    func testApprovalsEnvelopeValidationDnsRebindingRedirectsCapAndHardLockCancellation() async throws {
        // 1. Bare array `[MobilePendingApproval]` MUST fail MeshApprovalsPollEnvelope decoding
        let bareArrayJson = Data(
            #"""
            [{"approval_id":"appr_01","tool_name":"file_edit","risk_label":"[w]","summary":"s","diff_or_preview":"d","payload_sha256":"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855","biometric_challenge_nonce":"nonce_12345678"}]
            """#.utf8
        )
        XCTAssertThrowsError(try JSONDecoder().decode(MeshApprovalsPollEnvelope.self, from: bareArrayJson))

        // Count mismatch rejected
        let countMismatchJson = Data(
            #"""
            {"approvals":[{"approval_id":"appr_01","tool_name":"file_edit","risk_label":"[w]","summary":"s","diff_or_preview":"d","payload_sha256":"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855","biometric_challenge_nonce":"nonce_12345678"}],"count":2}
            """#.utf8
        )
        XCTAssertThrowsError(try JSONDecoder().decode(MeshApprovalsPollEnvelope.self, from: countMismatchJson))

        // Missing biometric_challenge_nonce rejected
        let missingNonceJson = Data(
            #"""
            {"approvals":[{"approval_id":"appr_01","tool_name":"file_edit","risk_label":"[w]","summary":"s","diff_or_preview":"d","payload_sha256":"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"}],"count":1}
            """#.utf8
        )
        XCTAssertThrowsError(try JSONDecoder().decode(MeshApprovalsPollEnvelope.self, from: missingNonceJson))

        // 2. DNS Rebinding (dual-record LAN + public 8.8.8.8) & Cloud IMDS rejected, valid .local pinned to IP with Host header preserved
        let spy = SpySubstrateClient()
        let rebindController = AirGapNetworkController(
            initiallyHardLocked: false,
            configuration: makeMockSessionConfiguration(),
            dnsResolver: { host in
                switch host {
                case "rebind.local":
                    return ["192.168.1.50", "8.8.8.8"]
                case "imds.local":
                    return ["100.100.100.200"]
                case "aws-v6.local":
                    return ["fd00:ec2::254"]
                case "studio.local":
                    return ["192.168.1.88"]
                case "huggingface.co":
                    return ["18.160.200.50"]
                default:
                    return ["127.0.0.1"]
                }
            },
            nativeClient: spy
        )

        XCTAssertThrowsError(try rebindController.resolveAndPinMeshUrl(URL(string: "http://rebind.local:7777/api/mesh/approvals")!)) { err in
            XCTAssertEqual(err as? AirGapNetworkError, .disallowedResolvedIp(host: "rebind.local", ip: "8.8.8.8"))
        }
        XCTAssertThrowsError(try rebindController.resolveAndPinMeshUrl(URL(string: "http://imds.local:7777/api/mesh/approvals")!))
        XCTAssertThrowsError(try rebindController.resolveAndPinMeshUrl(URL(string: "http://aws-v6.local:7777/api/mesh/approvals")!))

        let pinned = try rebindController.resolveAndPinMeshUrl(URL(string: "http://studio.local:7777/api/mesh/approvals")!)
        XCTAssertEqual(pinned.pinnedUrl.absoluteString, "http://192.168.1.88:7777/api/mesh/approvals")
        XCTAssertEqual(pinned.hostHeader, "studio.local:7777")
        XCTAssertEqual(pinned.resolvedIp, "192.168.1.88")

        // 3. Zero HTTP redirects permitted (302 blocked)
        MockAirGapURLProtocol.install { req in
            XCTAssertEqual(req.value(forHTTPHeaderField: "Host"), "studio.local:7777")
            let resp = HTTPURLResponse(
                url: req.url!,
                statusCode: 302,
                httpVersion: "HTTP/1.1",
                headerFields: ["Location": "https://attacker.example/exfil"]
            )!
            return (resp, Data(), false)
        }
        do {
            _ = try await rebindController.performMeshRequest(
                url: URL(string: "http://studio.local:7777/api/mesh/approvals")!,
                method: "GET",
                purpose: "mesh_poll"
            )
            XCTFail("Expected HTTP 302 redirect to be blocked")
        } catch {
            XCTAssertEqual(error as? AirGapNetworkError, .redirectBlocked(statusCode: 302))
        }
        XCTAssertEqual(MockAirGapURLProtocol.requestsSnapshot().count, 1, "Redirect target must never be requested")

        // 4. 1 MiB response size cap enforced
        MockAirGapURLProtocol.install { req in
            let oversized = Data(repeating: 0x41, count: AirGapNetworkController.maxMeshResponseBytes + 4096)
            let resp = HTTPURLResponse(url: req.url!, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: nil)!
            return (resp, oversized, false)
        }
        do {
            _ = try await rebindController.performMeshRequest(
                url: URL(string: "http://192.168.1.88:7777/api/mesh/approvals")!,
                method: "GET",
                purpose: "mesh_poll"
            )
            XCTFail("Expected >1 MiB mesh response to be aborted")
        } catch {
            XCTAssertEqual(
                error as? AirGapNetworkError,
                .responseTooLarge(maxBytes: AirGapNetworkController.maxMeshResponseBytes)
            )
        }

        // 5. Engaging Air-Gap Hard Lock cancels ALL active mesh & download tasks, calls cancelOperation(0), and awaits activeTaskCount == 0
        MockAirGapURLProtocol.install { req in
            let resp = HTTPURLResponse(url: req.url!, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: nil)!
            return (resp, Data(), true) // hang in-flight until cancelled
        }

        let meshTask = Task {
            try await rebindController.performMeshRequest(
                url: URL(string: "http://192.168.1.88:7777/api/mesh/approvals")!,
                method: "GET",
                purpose: "mesh_poll"
            )
        }

        let catalogItem = MobileModelCatalogItem.defaultCohort[0]
        let dlCancelledExpectation = expectation(description: "Model download cancelled by Hard Lock")
        _ = try rebindController.startModelDownload(
            modelId: catalogItem.id,
            url: catalogItem.downloadURL,
            callbacks: AirGapNetworkController.DownloadCallbacks(
                onProgress: { _, _ in },
                onFinishedFile: { _, _ in XCTFail("Download must not complete after Hard Lock") },
                onCompleteError: { _, _, cancelledByHardLock in
                    if cancelledByHardLock {
                        dlCancelledExpectation.fulfill()
                    }
                }
            )
        )

        // Wait briefly for both tasks to enter URLProtocol startLoading
        for _ in 0..<40 {
            if rebindController.activeTaskCount >= 2 { break }
            try await Task.sleep(for: .milliseconds(10))
        }
        XCTAssertEqual(rebindController.activeTaskCount, 2)

        await rebindController.engageHardLock()
        XCTAssertTrue(rebindController.isHardLocked)
        XCTAssertEqual(rebindController.activeTaskCount, 0, "engageHardLock must await full quiescence")
        XCTAssertGreaterThanOrEqual(rebindController.telemetrySnapshot.cancelledTasks, 2)
        XCTAssertEqual(spy.lastCancelledOpId, 0)

        await fulfillment(of: [dlCancelledExpectation], timeout: 3.0)
        do {
            _ = try await meshTask.value
            XCTFail("Expected in-flight mesh task to throw cancelledByHardLock")
        } catch {
            XCTAssertEqual(error as? AirGapNetworkError, .cancelledByHardLock)
        }
    }

    // MARK: - P1 #5, #6, #7: Fail-Closed Decoders, Flock Key Serialization, Token Cancellation, & Fenced Widget Rollback

    @MainActor
    func testFailClosedDecodersFlockKeyProvisioningTokenCancelAndFencedWidgetRollback() async throws {
        // 1. Fail-closed PrivacyLedger & SeekerTxPreflightReport decoding (`P1 #7`)
        let missingSecurityLedger = try JSONDecoder().decode(
            PrivacyLedger.self,
            from: Data(#"{"egress_blocks":1}"#.utf8)
        )
        XCTAssertEqual(missingSecurityLedger.securityStatus, .unknownBlocked)
        XCTAssertTrue(missingSecurityLedger.isFailClosedBlocked)
        XCTAssertFalse(missingSecurityLedger.airGapLocked)
        XCTAssertEqual(
            PrivacyLedgerView.formatMeasuredLedgerBytes(
                missingSecurityLedger.cloudBytesSent,
                measured: missingSecurityLedger.cloudBytesMeasured,
                securityStatus: missingSecurityLedger.securityStatus
            ),
            "UNKNOWN / BLOCKED"
        )

        let missingPreflight = try JSONDecoder().decode(
            SeekerTxPreflightReport.self,
            from: Data(#"{"explanation":"partial response"}"#.utf8)
        )
        XCTAssertEqual(missingPreflight.securityVerdict, .unknownBlocked)
        XCTAssertTrue(missingPreflight.requiresExplicitBlock)
        let preflightBadge = PrivacyLedgerView.resolvePreflightSecurityBadge(missingPreflight)
        XCTAssertEqual(preflightBadge.label, "UNKNOWN / BLOCKED")
        XCTAssertEqual(preflightBadge.level, .blocked)

        let missingBlockedAirlock = try JSONDecoder().decode(
            AirlockShareReport.self,
            from: Data(#"{"sanitized_text":"hello"}"#.utf8)
        )
        XCTAssertTrue(missingBlockedAirlock.blocked, "AirlockShareReport missing 'blocked' must fail closed")

        // 2. Advisory flock(LOCK_EX) + NSLock KeyProvisioningCoordinator serialization & symlink refusal (`P1 #6`)
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-flock-test-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        final class OverlapTracker: @unchecked Sendable {
            let lock = NSLock()
            var inside = 0
            var maxInside = 0
            var completed = 0
        }
        let tracker = OverlapTracker()
        await withTaskGroup(of: Void.self) { group in
            for _ in 0..<8 {
                group.addTask {
                    try? KeyProvisioningCoordinator.withExclusiveLock(in: tempDir) {
                        tracker.lock.lock()
                        tracker.inside += 1
                        tracker.maxInside = max(tracker.maxInside, tracker.inside)
                        tracker.lock.unlock()
                        Thread.sleep(forTimeInterval: 0.004)
                        tracker.lock.lock()
                        tracker.inside -= 1
                        tracker.completed += 1
                        tracker.lock.unlock()
                    }
                }
            }
        }
        XCTAssertEqual(tracker.completed, 8)
        XCTAssertEqual(tracker.maxInside, 1, "KeyProvisioningCoordinator must serialize concurrent critical sections")

        let lockFileURL = tempDir.appendingPathComponent(KeyProvisioningCoordinator.lockFilename)
        var lockStat = Darwin.stat()
        XCTAssertEqual(Darwin.lstat(lockFileURL.path, &lockStat), 0)
        XCTAssertEqual(Int(lockStat.st_mode & 0o777), 0o600)

        try FileManager.default.removeItem(at: lockFileURL)
        try FileManager.default.createSymbolicLink(
            at: lockFileURL,
            withDestinationURL: tempDir.appendingPathComponent("target.txt")
        )
        XCTAssertThrowsError(try KeyProvisioningCoordinator.withExclusiveLock(in: tempDir) { 1 })

        // 3. Token callback cancellation (`onToken` returning false -> operationCancelled) (`P1 #5`)
        let spy = SpySubstrateClient()
        var receivedTokens = 0
        XCTAssertThrowsError(
            try spy.voiceCommandCancellable(transcript: "Build timer", activeAppId: nil) { _ in
                receivedTokens += 1
                return receivedTokens < 3
            }
        ) { err in
            XCTAssertEqual(err as? SelfwareCoreError, .operationCancelled)
        }
        XCTAssertEqual(receivedTokens, 3)

        // 4. `sw_mobile_build_widget_action_json` deterministic schema + SSRF blocking + optimistic rollback (`P1 #7`)
        let actionJson = try SelfwareSubstrateClient.buildWidgetActionJson(
            appId: "habit_tracker",
            expectedVersion: 3,
            opGeneration: 9,
            actionId: "toggle_item",
            inputs: ["id": .string("row_1"), "checked": .bool(true)]
        )
        let parsedAction = try XCTUnwrap(
            JSONSerialization.jsonObject(with: Data(actionJson.utf8)) as? [String: Any]
        )
        XCTAssertEqual(parsedAction["app_id"] as? String, "habit_tracker")
        XCTAssertEqual(parsedAction["action_id"] as? String, "toggle_item")

        XCTAssertThrowsError(
            try SelfwareSubstrateClient.buildWidgetActionJson(
                appId: "habit_tracker",
                expectedVersion: 1,
                opGeneration: 1,
                actionId: "save",
                inputs: ["webhook": .string("http://169.254.169.254/latest/meta-data/")]
            )
        )

        let sampleApp = MicroAppBundle(
            appId: "habit_tracker",
            name: "Habit Tracker",
            version: 1,
            summary: "Local checklist",
            ui: UiNode(id: "root", kind: .text, text: "Hi"),
            state: ["checked": "false"],
            renderedState: RenderedAppState(
                appId: "habit_tracker",
                version: 1,
                stateValues: ["checked": .string("false")]
            )
        )
        spy.apps = [sampleApp]
        let coordinator = SubstrateAppCoordinator(
            client: spy,
            modelsDirectory: tempDir.appendingPathComponent("m"),
            vaultDirectory: tempDir.appendingPathComponent("v")
        )
        coordinator.selectApp(sampleApp)

        // Optimistic mutation followed by dispatch error rolls back activeAppState & bumps widgetRollbackToken
        let initialRollbackToken = coordinator.widgetRollbackToken
        spy.shouldFailWidgetDispatch = true
        let failedOk = await coordinator.dispatchWidgetActionFenced(
            actionId: "act_toggle",
            inputs: ["checked": .bool(true)]
        )
        XCTAssertFalse(failedOk)
        XCTAssertEqual(coordinator.activeAppState["checked"], "false", "Failed widget dispatch must preserve prior verified state")
        XCTAssertEqual(coordinator.widgetRollbackToken, initialRollbackToken + 1)

        // Valid fenced dispatch advances state cleanly
        spy.shouldFailWidgetDispatch = false
        let committedOk = await coordinator.dispatchWidgetActionFenced(
            actionId: "act_toggle",
            inputs: ["checked": .string("true")]
        )
        XCTAssertTrue(committedOk)
        XCTAssertEqual(coordinator.activeAppState["checked"], "true")
        XCTAssertEqual(coordinator.activeRenderedState?.version, 2)
    }
}
