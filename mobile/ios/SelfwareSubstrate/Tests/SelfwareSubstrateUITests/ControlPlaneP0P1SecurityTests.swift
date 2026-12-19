import AVFoundation
import CryptoKit
import Foundation
import Network
import Security
@testable import SelfwareCoreBridge
@testable import SelfwareSubstrateUI
import SwiftUI
import XCTest

// MARK: - Custom URLProtocol Harness for Deterministic LAN & Air-Gap Tests

private final class MockSovereignLanUrlProtocol: URLProtocol {
    typealias RequestHandler = @Sendable (URLRequest) throws -> (
        response: HTTPURLResponse,
        data: Data,
        redirectRequest: URLRequest?
    )

    private static let lock = NSLock()
    private static var handler: RequestHandler?
    private static var recordedRequests: [URLRequest] = []
    private static var hangContinuations: [CheckedContinuation<Void, Never>] = []

    static func configure(handler: @escaping RequestHandler) {
        lock.lock()
        self.handler = handler
        self.recordedRequests.removeAll()
        lock.unlock()
    }

    static func reset() {
        lock.lock()
        self.handler = nil
        self.recordedRequests.removeAll()
        let waiters = self.hangContinuations
        self.hangContinuations.removeAll()
        lock.unlock()
        for waiter in waiters {
            waiter.resume()
        }
    }

    static func requestsSnapshot() -> [URLRequest] {
        lock.lock()
        defer { lock.unlock() }
        return recordedRequests
    }

    override class func canInit(with request: URLRequest) -> Bool {
        true
    }

    override class func canonicalRequest(for request: URLRequest) -> URLRequest {
        request
    }

    override func startLoading() {
        var hydrated = request
        if hydrated.httpBody == nil, let stream = hydrated.httpBodyStream {
            stream.open()
            defer { stream.close() }
            var body = Data()
            var buf = [UInt8](repeating: 0, count: 8192)
            while stream.hasBytesAvailable {
                let n = stream.read(&buf, maxLength: buf.count)
                if n > 0 {
                    body.append(buf, count: n)
                } else {
                    break
                }
            }
            hydrated.httpBody = body
        }
        Self.lock.lock()
        Self.recordedRequests.append(hydrated)
        let activeHandler = Self.handler
        Self.lock.unlock()

        guard let activeHandler else {
            client?.urlProtocol(self, didFailWithError: URLError(.badServerResponse))
            return
        }

        do {
            let result = try activeHandler(hydrated)
            if let redirectReq = result.redirectRequest {
                client?.urlProtocol(self, wasRedirectedTo: redirectReq, redirectResponse: result.response)
                client?.urlProtocolDidFinishLoading(self)
                return
            }
            client?.urlProtocol(self, didReceive: result.response, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: result.data)
            client?.urlProtocolDidFinishLoading(self)
        } catch {
            client?.urlProtocol(self, didFailWithError: error)
        }
    }

    override func stopLoading() {}
}

/// Hanging `URLProtocol` used to hold tasks genuinely `.running` in-flight until cancelled by `AirGapTransferPolicyController`.
private final class HangingTransferUrlProtocol: URLProtocol {
    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        // Deliberately keep task suspended/in-flight until `stopLoading()` or cancellation fires.
    }

    override func stopLoading() {}
}

// MARK: - P0 #2-#4, P1 #5/#7/#8/#9 & Real-iPad Visual Fixes A/B/C Test Suite

final class ControlPlaneP0P1SecurityTests: XCTestCase {
    private let testSessionSecret = Data("selfware-paired-lan-secret-32byt".utf8)
    private let testDesktopSigningKey = Curve25519.Signing.PrivateKey()
    private var testDesktopPubkeyHex: String {
        MeshHexCodec.encodeHex(testDesktopSigningKey.publicKey.rawRepresentation)
    }
    private var testDesktopFingerprintHex: String {
        SHA256.hash(data: testDesktopSigningKey.publicKey.rawRepresentation)
            .map { String(format: "%02x", $0) }
            .joined()
    }

    private func makeVerifiedDecideAckData(
        for approval: MobilePendingApproval,
        decision: String = "once",
        deviceId: String = "ios-selfware-mobile",
        toctouMode: String? = nil,
        toctouVerified: Bool = true,
        workspaceToctouVerified: Bool? = nil,
        closureToctouVerified: Bool? = nil,
        idempotentReplay: Bool = false,
        decidedAtMs: UInt64? = nil,
        includeDesktopSignature: Bool = true,
        cloudBytesSent: UInt64 = 0
    ) throws -> Data {
        let resolvedTs = decidedAtMs ?? UInt64(Date().timeIntervalSince1970 * 1000)
        let resolvedMode: String = {
            if let explicit = toctouMode { return explicit }
            if closureToctouVerified == true && workspaceToctouVerified == false { return "closure" }
            if !toctouVerified && workspaceToctouVerified != true && closureToctouVerified != true { return "none" }
            return "workspace_files"
        }()
        let wsVerified = workspaceToctouVerified ?? (resolvedMode == "workspace_files" && toctouVerified)
        let clVerified = closureToctouVerified ?? ((resolvedMode == "workspace_files" || resolvedMode == "closure") && toctouVerified)
        let desktopSigHex: String?
        if includeDesktopSignature {
            let tx = MeshProtocolSchemas.buildDecideAckTranscript(
                approvalId: approval.approvalId,
                deviceId: deviceId,
                decision: decision,
                permissionAnswer: decision,
                payloadSha256: approval.payloadSha256,
                toctouMode: resolvedMode,
                toctouVerified: toctouVerified,
                workspaceToctouVerified: wsVerified,
                closureToctouVerified: clVerified,
                idempotentReplay: idempotentReplay,
                hardwareAttestationVerified: true,
                decidedAtUnixMs: resolvedTs,
                cloudBytesSent: cloudBytesSent
            )
            let sig = try testDesktopSigningKey.signature(for: Data(tx.utf8))
            desktopSigHex = MeshHexCodec.encodeHex(sig)
        } else {
            desktopSigHex = nil
        }
        let ack = MeshDecideAckEnvelope(
            status: "decided",
            idempotentReplay: idempotentReplay,
            approvalId: approval.approvalId,
            decision: decision,
            permissionAnswer: decision,
            payloadSha256: approval.payloadSha256,
            decidedByDeviceId: deviceId,
            toctouMode: resolvedMode,
            toctouVerified: toctouVerified,
            workspaceToctouVerified: wsVerified,
            closureToctouVerified: clVerified,
            biometricKeySignatureValid: true,
            hardwareAttestationVerified: true,
            biometricVerified: true,
            serverCommitTimestampMs: resolvedTs,
            decidedAtUnixMs: resolvedTs,
            desktopPublicKeyHex: testDesktopPubkeyHex,
            desktopFingerprintHex: testDesktopFingerprintHex,
            desktopSignatureHex: desktopSigHex,
            cloudBytesSent: cloudBytesSent
        )
        return try JSONEncoder().encode(ack)
    }

    private final class PairedTransportApprovalMockClient: SelfwareSubstrateManaging, @unchecked Sendable {
        let deviceKey = Curve25519.Signing.PrivateKey()
        let endpoint: String
        let desktopPubHex: String
        let desktopFpHex: String
        var recordedOutcomes: [NetworkSocketOutcome] = []

        init(endpoint: String, desktopPubHex: String, desktopFpHex: String) {
            self.endpoint = endpoint
            self.desktopPubHex = desktopPubHex
            self.desktopFpHex = String(desktopFpHex.prefix(16))
        }

        var currentQrPinnedSession: QrPinnedMeshSession? {
            QrPinnedMeshSession(
                endpoint: endpoint,
                desktopPubkeyHex: desktopPubHex,
                desktopFingerprintHex: desktopFpHex,
                deviceId: "ios-selfware-mobile",
                pinnedAtUnixMs: 1_760_000_000_000,
                desktopAckVerified: true
            )
        }
        func reloadNativePairedMeshSession() -> QrPinnedMeshSession? { currentQrPinnedSession }
        func probeDevice() throws -> DeviceProbeReport { throw SelfwareCoreError.handleDestroyed }
        func loadModels(modelsDir: URL) throws -> LoadedModelsReport { throw SelfwareCoreError.handleDestroyed }
        func voiceCommand(transcript: String, activeAppId: String?, onToken: ((String) -> Void)?) throws -> VoiceCommandResult { throw SelfwareCoreError.handleDestroyed }
        func dispatchAction(appId: String, actionId: String, inputs: [String: Any], searchQuery: String?, activeTab: String?) throws -> ActionDispatchResult { throw SelfwareCoreError.handleDestroyed }
        func routeVoiceIntent(transcript: String) throws -> VoiceIntentResult { throw SelfwareCoreError.handleDestroyed }
        func buildOrEditMicroApp(appId: String, voiceInstruction: String, onToken: @escaping (String) -> Bool) throws -> MicroAppBundle { throw SelfwareCoreError.handleDestroyed }
        func listMicroApps() throws -> [MicroAppBundle] { [] }
        func getMicroApp(appId: String) throws -> MicroAppBundle { throw SelfwareCoreError.handleDestroyed }
        func rollbackMicroApp(appId: String) throws -> MicroAppBundle { throw SelfwareCoreError.handleDestroyed }
        func privacyLedger() throws -> PrivacyLedger {
            PrivacyLedger(privacyMode: .allowPrivateLanPairing, airGapLocked: false, cloudBytesSent: 0, lanBytesSent: 0, activeModels: [])
        }
        func onLifecycleEvent(_ event: MobileLifecycleEvent, thermalLevel: MobileThermalLevel) {}
        func signMeshPollHeaders(endpoint: String, deviceId: String, timestampMs: UInt64) throws -> MeshSignedPollHeaders {
            try MeshSignedPollHeaders.signWithEd25519(privateKey: deviceKey, deviceId: deviceId, timestampMs: timestampMs)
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
            guard let assertionB64 = hardwareAssertion.appAttestAssertionB64?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !assertionB64.isEmpty
            else {
                throw MeshProtocolError.missingBiometricSignature("Missing app_attest_assertion_b64")
            }
            let devPubHex = MeshHexCodec.encodeHex(deviceKey.publicKey.rawRepresentation)
            let sig = try deviceKey.signature(for: Data("\(approvalId):\(payloadSha256):\(decision):\(timestampMs)".utf8))
            let obj: [String: Any] = [
                "approval_id": approvalId,
                "decision": decision,
                "biometric_modality": biometricModality,
                "device_id": deviceId,
                "device_public_key_hex": devPubHex,
                "timestamp_ms": timestampMs,
                "request_body": [
                    "approval_id": approvalId,
                    "device_id": deviceId,
                    "payload_sha256": payloadSha256,
                    "decision": decision,
                    "timestamp_ms": timestampMs,
                    "biometric_modality": biometricModality,
                    "signature_hex": MeshHexCodec.encodeHex(sig),
                    "biometric_challenge_nonce": biometricChallengeNonce ?? "",
                    "app_attest_assertion_b64": assertionB64,
                    "biometric_p256_sig_der_hex": hardwareAssertion.signatureDerHex,
                ],
                "cloud_bytes_sent": 0,
            ]
            return try JSONDecoder().decode(MeshApprovalDecisionBundle.self, from: JSONSerialization.data(withJSONObject: obj))
        }
        func recordNetworkOutcome(_ outcome: NetworkSocketOutcome) throws -> PrivacyLedger? {
            recordedOutcomes.append(outcome)
            return try privacyLedger()
        }
    }

    private struct StaticTestBiometricSigner: BiometricAssertionSigning {
        let key = P256.Signing.PrivateKey()
        func enrollHardwareBiometricKey(deviceId: String, timestampMs: UInt64) async throws -> BiometricHardwareEnrollment {
            throw MeshProtocolError.appAttestUnsupported("unused in decision-only test double")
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
            let sig = try key.signature(for: Data(tx.utf8))
            return BiometricHardwareAssertion(
                provenance: .secureEnclaveHardware,
                biometricModality: "face_id",
                p256PublicKeyX963Hex: MeshHexCodec.encodeHex(key.publicKey.x963Representation),
                p256PublicKeyDerHex: MeshHexCodec.encodeHex(key.publicKey.derRepresentation),
                signatureDerHex: MeshHexCodec.encodeHex(sig.derRepresentation),
                signatureRawHex: MeshHexCodec.encodeHex(sig.rawRepresentation),
                transcript: tx,
                timestampMs: timestampMs,
                appAttestAssertionB64: Data("cbor-assertion-\(approval.approvalId)-\(decision)".utf8).base64EncodedString()
            )
        }
    }

    @MainActor
    private func attachPairedApprovalTestClient(to store: ControlPlaneStore, endpoint: String) throws {
        let mockClient = PairedTransportApprovalMockClient(
            endpoint: endpoint,
            desktopPubHex: testDesktopPubkeyHex,
            desktopFpHex: testDesktopFingerprintHex
        )
        store.configureDependencies(client: mockClient, biometricSigner: StaticTestBiometricSigner())
        try store.setVerifiedPairedSession(
            endpoint: endpoint,
            sessionSecret: testSessionSecret,
            desktopPubkeyHex: testDesktopPubkeyHex
        )
    }

    override func tearDown() {
        MockSovereignLanUrlProtocol.reset()
        super.tearDown()
    }

    // MARK: - Helpers

    private func makeSignedHardwareAssertion(
        privateKey: P256.Signing.PrivateKey,
        approval: MobilePendingApproval,
        decision: String,
        modifyNote: String? = nil,
        hardwareBacked: Bool = true,
        injectedSoftwareSeed: Bool = false
    ) throws -> HardwareApprovalAssertion {
        let challenge = HardwareApprovalAssertion.canonicalChallengeMessage(
            approvalId: approval.approvalId,
            decision: decision,
            nonce: approval.serverNonce,
            payloadSha256: approval.payloadSha256,
            modifyNote: modifyNote
        )
        let sig = try privateKey.signature(for: challenge)
        return HardwareApprovalAssertion(
            signatureBase64: sig.derRepresentation.base64EncodedString(),
            publicKeyBase64: privateKey.publicKey.x963Representation.base64EncodedString(),
            nonce: approval.serverNonce,
            payloadSha256: approval.payloadSha256,
            hardwareBacked: hardwareBacked,
            injectedSoftwareSeed: injectedSoftwareSeed
        )
    }

    private func makeValidLiveApproval(
        id: String = "appr_live_101",
        toolName: String = "shell_exec",
        diff: String = "+ cargo test --lib",
        nonce: String = "9f8e7d6c5b4a39281726354455667788"
    ) -> MobilePendingApproval {
        MobilePendingApproval(
            approvalId: id,
            toolName: toolName,
            riskLabel: "[executes command]",
            summary: "Run hermetic cargo test --lib gate",
            diffOrPreview: diff,
            payloadSha256: MobilePendingApproval.computeCanonicalPayloadSha256(
                toolName: toolName,
                diffOrPreview: diff
            ),
            serverNonce: nonce,
            isLocalPreview: false
        )
    }

    private func makeAuthenticatedHttpResponse(
        for request: URLRequest,
        statusCode: Int = 200,
        body: Data,
        secret: Data,
        overrideNonce: String? = nil,
        approvalId: String? = nil,
        decision: String? = nil,
        corruptMac: Bool = false
    ) -> HTTPURLResponse {
        let url = request.url ?? URL(string: "http://192.168.1.42:8080/")!
        let method = request.httpMethod ?? "GET"
        let path = url.path.isEmpty ? "/" : url.path
        let reqNonce = overrideNonce
            ?? request.value(forHTTPHeaderField: SovereignLanTranscriptAuthenticator.nonceHeader)
            ?? ""
        var macHex = SovereignLanTranscriptAuthenticator.computeTranscriptMacHex(
            secret: secret,
            method: method,
            path: path,
            nonce: reqNonce,
            body: body,
            approvalId: approvalId,
            decision: decision
        )
        if corruptMac {
            macHex = String(repeating: "0", count: 64)
        }
        let headers: [String: String] = [
            "Content-Type": "application/json",
            SovereignLanTranscriptAuthenticator.timestampHeader: "1765900000000",
            SovereignLanTranscriptAuthenticator.nonceHeader: reqNonce,
            SovereignLanTranscriptAuthenticator.macHeader: macHex,
        ]
        return HTTPURLResponse(
            url: url,
            statusCode: statusCode,
            httpVersion: "HTTP/1.1",
            headerFields: headers
        )!
    }

    // MARK: - 1. P1 #9: Package.swift iOS 17+ Platform Floor

    func testP1_9_PackageSwiftTargetsStrictIos17Minimum() throws {
        let packageFileURL = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .appendingPathComponent("Package.swift")
        let contents = try String(contentsOf: packageFileURL, encoding: .utf8)
        XCTAssertTrue(contents.contains(".iOS(.v17)"), "Package.swift must require .iOS(.v17)")
        XCTAssertFalse(contents.contains(".iOS(.v16)"), "Package.swift must not target .iOS(.v16)")
    }

    // MARK: - 2. Pass A: WCAG AA Contrast, Touch Targets & Transitions

    func testPassA_OledSemanticElevationContrastAndMutedTextExceed4_8To1() {
        XCTAssertEqual(SelfwarePalette.oledCanvasHex.hex, "#0D1117")
        XCTAssertEqual(SelfwarePalette.oledSurfaceHex.hex, "#161B22")
        XCTAssertEqual(SelfwarePalette.oledElevatedHex.hex, "#1C232D")
        XCTAssertEqual(SelfwarePalette.oledTextMutedHex.hex, "#8B98A8")

        // Elevation luminance strictly ascends (#0D1117 < #161B22 < #1C232D) and avoids #000000 smearing.
        XCTAssertGreaterThan(SelfwarePalette.canvasRgb.relativeLuminance, 0.003)
        XCTAssertLessThan(SelfwarePalette.canvasRgb.relativeLuminance, SelfwarePalette.panelRgb.relativeLuminance)
        XCTAssertLessThan(SelfwarePalette.panelRgb.relativeLuminance, SelfwarePalette.panelAltRgb.relativeLuminance)

        // Muted text (#8B98A8) >= 4.8:1 WCAG AA on elevated #1C232D, #161B22, and #0D1117.
        XCTAssertGreaterThanOrEqual(
            SelfwarePalette.textMutedRgb.contrastRatio(against: SelfwarePalette.panelAltRgb),
            4.8
        )
        XCTAssertGreaterThanOrEqual(
            SelfwarePalette.textSecondaryRgb.contrastRatio(against: SelfwarePalette.panelAltRgb),
            6.5
        )
        XCTAssertGreaterThanOrEqual(
            SelfwarePalette.textPrimaryRgb.contrastRatio(against: SelfwarePalette.panelAltRgb),
            12.0
        )
    }

    func testPassA_ControlPlaneStateTokensAndHig44ptMetrics() {
        XCTAssertEqual(SelfwarePalette.stateRunningHex.hex, "#58A6FF")
        XCTAssertEqual(SelfwarePalette.stateApprovalHex.hex, "#E5A93B")
        XCTAssertEqual(SelfwarePalette.stateVerifiedHex.hex, "#3FB950")
        XCTAssertEqual(SelfwarePalette.stateGuardrailHex.hex, "#F85149")

        // All 4 semantic state tokens meet >= 4.5:1 WCAG AA on OLED canvas & surface.
        for stateRgb in [
            SelfwarePalette.stateRunningRgb,
            SelfwarePalette.stateApprovalRgb,
            SelfwarePalette.stateVerifiedRgb,
            SelfwarePalette.stateGuardrailRgb,
        ] {
            XCTAssertGreaterThanOrEqual(stateRgb.contrastRatio(against: SelfwarePalette.canvasRgb), 4.5)
            XCTAssertGreaterThanOrEqual(stateRgb.contrastRatio(against: SelfwarePalette.panelRgb), 4.5)
        }

        XCTAssertGreaterThanOrEqual(SelfwareMetrics.minTouchTarget, 44)
        XCTAssertGreaterThanOrEqual(SelfwareMetrics.minBodyPointSize, 16)
        XCTAssertGreaterThanOrEqual(SelfwareMetrics.minMonoPointSize, 13)
        XCTAssertEqual(SelfwareMetrics.fastTransitionSeconds, 0.18, accuracy: 0.001)
        XCTAssertEqual(SelfwareMetrics.standardTransitionSeconds, 0.24, accuracy: 0.001)
    }

    // MARK: - 3. Real-iPad Visual Fixes A, B, and C

    @MainActor
    func testFindingA_HeroCardCentersAcross992ptIpadCanvasAndRendersCleanly() {
        let regularCardGeo = SelfwareHeroCardLayoutGeometry.resolve(
            canvasWidth: 992,
            intrinsicContentWidth: 340,
            isHeroCard: false
        )
        let heroCardGeo = SelfwareHeroCardLayoutGeometry.resolve(
            canvasWidth: 992,
            intrinsicContentWidth: 340,
            isHeroCard: true
        )

        XCTAssertEqual(regularCardGeo.horizontalAlignment, .leading)
        XCTAssertLessThan(regularCardGeo.contentCenterX, 300, "Regular leading card stays left-aligned")

        XCTAssertEqual(heroCardGeo.horizontalAlignment, .center)
        XCTAssertEqual(heroCardGeo.contentCenterX, 496.0, accuracy: 0.5, "Hero card centers on 992pt 13\" iPad")
        let leftMargin = heroCardGeo.contentOriginX
        let rightMargin = 992.0 - (heroCardGeo.contentOriginX + heroCardGeo.contentWidth)
        XCTAssertEqual(leftMargin, rightMargin, accuracy: 0.5, "Hero card has symmetric left/right margins on 992pt iPad")

        let heroBanner = SovereignCenteredHeroBannerView {
            PhiMascotView(
                mood: .idle,
                viseme: .rest,
                isListening: false,
                isSpeaking: false,
                audioLevel: 0,
                reduceMotion: true,
                style: .hero,
                size: 96
            )
        }
        .padding(16)
        .frame(width: 992, height: 300)
        .background(SelfwarePalette.oledCanvas)

        let renderer = ImageRenderer(content: heroBanner)
        renderer.scale = 1.0
        guard let cg = renderer.cgImage else {
            XCTFail("Expected centered hero banner to render on 992pt iPad canvas")
            return
        }
        XCTAssertEqual(cg.width, 992)
    }

    func testFindingB_SheetPresentationPolicyUsesPageAndLargeOnIpadAndMediumLargeOnIphone() {
        let iphoneCompact = SelfwareSheetPresentationPolicy.resolve(
            horizontalSizeClass: .compact,
            isPadIdiom: false
        )
        XCTAssertFalse(iphoneCompact.isTabletPresentation)
        XCTAssertEqual(iphoneCompact.detents, [.medium, .large])
        XCTAssertFalse(iphoneCompact.usesPagePresentationSizing)

        let ipadRegular = SelfwareSheetPresentationPolicy.resolve(
            horizontalSizeClass: .regular,
            isPadIdiom: false
        )
        XCTAssertTrue(ipadRegular.isTabletPresentation)
        XCTAssertEqual(ipadRegular.detents, [.large])
        XCTAssertTrue(ipadRegular.usesPagePresentationSizing)

        let ipadSlideOverCompact = SelfwareSheetPresentationPolicy.resolve(
            horizontalSizeClass: .compact,
            isPadIdiom: true
        )
        XCTAssertTrue(ipadSlideOverCompact.isTabletPresentation)
        XCTAssertEqual(ipadSlideOverCompact.detents, [.large])
        XCTAssertTrue(ipadSlideOverCompact.usesPagePresentationSizing)
    }

    func testFindingC_IdiomAwareJetsamTierLabelsNeverPrintLiteralIphoneOnIpad() {
        for tier in [DeviceJetsamTier.ram4GB, .ram6GB, .ram8GBPlus] {
            let ipadLabel = tier.idiomAwareLabel(horizontalSizeClass: .regular, isPadIdiom: true)
            XCTAssertTrue(ipadLabel.contains("iPad"), "Expected 'iPad' in \(ipadLabel)")
            XCTAssertFalse(ipadLabel.contains("iPhone"), "Must NEVER print literal 'iPhone' on iPad: \(ipadLabel)")

            let regularClassLabel = tier.idiomAwareLabel(horizontalSizeClass: .regular, isPadIdiom: false)
            XCTAssertTrue(regularClassLabel.contains("iPad"))
            XCTAssertFalse(regularClassLabel.contains("iPhone"))

            let iphoneLabel = tier.idiomAwareLabel(horizontalSizeClass: .compact, isPadIdiom: false)
            XCTAssertTrue(iphoneLabel.contains("iPhone"))
        }
        XCTAssertEqual(
            DeviceJetsamTier.ram8GBPlus.idiomAwareLabel(horizontalSizeClass: .regular, isPadIdiom: true),
            "8 GB+ iPad (Pro Full Cohort)"
        )
        XCTAssertEqual(
            DeviceJetsamTier.ram8GBPlus.idiomAwareLabel(horizontalSizeClass: .compact, isPadIdiom: false),
            "8 GB+ iPhone (Pro Full Cohort)"
        )
    }

    // MARK: - 4. P0 #2: Authoritative AirGapTransferPolicyController & Quiescence

    func testP0_2_AirGapTransferPolicyFailsClosedByDefaultAndForTelemetryPurposes() {
        let policy = AirGapTransferPolicyController(initialHardLocked: true)
        XCTAssertTrue(policy.airGapHardLocked)
        XCTAssertFalse(policy.downloadWindowExplicitlyUnlocked)

        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [HangingTransferUrlProtocol.self]
        let session = URLSession(configuration: config)
        defer { session.invalidateAndCancel() }

        let hfUrl = URL(string: "https://huggingface.co/unsloth/model.gguf")!

        // 1. Default hard-locked -> denied immediately
        let blockedTask1 = session.dataTask(with: hfUrl)
        XCTAssertNil(policy.registerTransfer(task: blockedTask1, purpose: .verifiedModelDownload, url: hfUrl))

        // 2. Unlock download window -> verified model download permitted, cloud telemetry STILL denied!
        let epochAfterUnlock = policy.unlockDownloadWindow()
        XCTAssertGreaterThan(epochAfterUnlock, 1)
        XCTAssertFalse(policy.airGapHardLocked)
        XCTAssertTrue(policy.downloadWindowExplicitlyUnlocked)

        for forbiddenPurpose in [
            AirGapTransferPurpose.cloudTelemetryUpload,
            .externalWebhookPost,
            .thirdPartyCrashReport,
            .remoteCloudInference,
            .unpinnedHttpFetch,
        ] {
            let forbiddenTask = session.dataTask(with: hfUrl)
            XCTAssertNil(
                policy.registerTransfer(task: forbiddenTask, purpose: forbiddenPurpose, url: hfUrl),
                "Purpose \(forbiddenPurpose) must always fail closed"
            )
        }

        // Unpinned SHA-256 download also fails closed even when window is unlocked.
        let unpinnedModelTask = session.dataTask(with: hfUrl)
        XCTAssertNil(
            policy.registerTransfer(
                task: unpinnedModelTask,
                purpose: .verifiedModelDownload,
                url: hfUrl,
                expectedSha256Pinned: false
            )
        )
    }

    func testP0_2_EngageAirGapHardLockCancelsActiveUrlSessionTasksAndQuiescesToZero() async {
        let policy = AirGapTransferPolicyController(initialHardLocked: true)
        policy.unlockDownloadWindow()

        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [HangingTransferUrlProtocol.self]
        let session = URLSession(configuration: config)
        let url = URL(string: "https://huggingface.co/unsloth/model.gguf")!

        let task1 = session.dataTask(with: url)
        let task2 = session.dataTask(with: url)
        let id1 = policy.registerTransfer(
            task: task1,
            purpose: .verifiedModelDownload,
            url: url,
            session: session,
            ownerKey: "test-session"
        )
        let id2 = policy.registerTransfer(
            task: task2,
            purpose: "verified_model_download",
            url: url
        )
        XCTAssertNotNil(id1)
        XCTAssertNotNil(id2)
        task1.resume()
        task2.resume()
        XCTAssertEqual(policy.activeTransferCount, 2)

        let snapshot = await policy.engageAirGapHardLockAndQuiesce()
        XCTAssertTrue(snapshot.locked)
        XCTAssertEqual(snapshot.cancelledTasks, 2)
        XCTAssertEqual(snapshot.activeRemaining, 0)
        XCTAssertTrue(snapshot.quiesced)
        XCTAssertTrue(policy.airGapHardLocked)
        XCTAssertFalse(policy.downloadWindowExplicitlyUnlocked)
        XCTAssertEqual(policy.activeTransferCount, 0)

        // Post-lock registration immediately fails closed.
        let postLockSession = URLSession(configuration: config)
        defer { postLockSession.invalidateAndCancel() }
        let task3 = postLockSession.dataTask(with: url)
        XCTAssertNil(policy.registerTransfer(task: task3, purpose: .verifiedModelDownload, url: url))
    }

    @MainActor
    func testP0_2_LocalModelInstallerCancelsInFlightDownloadsWhenAirGapHardLockEngages() async throws {
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-p02-installer-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let policy = AirGapTransferPolicyController(initialHardLocked: true)
        let installer = LocalModelInstaller(modelsDirectory: tempDir, transferPolicy: policy)
        let item = MobileModelCatalogItem.defaultCohort[0]

        // Locked policy blocks startOrResumeDownload even if caller erroneously passes airGapLocked: false!
        installer.startOrResumeDownload(item: item, airGapLocked: false)
        if case .failed(let reason) = installer.state(for: item) {
            XCTAssertTrue(reason.contains("Air-Gap"))
        } else {
            XCTFail("Expected download to fail closed when AirGapTransferPolicyController is locked")
        }

        // Engage hard lock quiescence cleanly.
        let snap = await policy.engageAirGapHardLockAndQuiesce()
        XCTAssertTrue(snap.locked)
        XCTAssertTrue(snap.quiesced)
    }

    // MARK: - 5. P0 #3: Transactional, Nonce-Bound, Hardware-Attested Remote Approval

    @MainActor
    func testP0_3_PreviewSandboxSegregationNeverTouchesLivePendingApprovals() async {
        let policy = AirGapTransferPolicyController(initialHardLocked: false, initialLanControlUnlocked: true)
        let store = ControlPlaneStore(transferPolicy: policy)

        let liveItem = makeValidLiveApproval()
        store.livePendingApprovals = [liveItem]
        XCTAssertEqual(store.previewApprovals.count, 1)
        XCTAssertTrue(store.previewApprovals[0].isLocalPreview)

        // Deciding preview card updates [PREVIEW ONLY] receipt and never touches livePendingApprovals.
        let previewCard = store.previewApprovals[0]
        let previewOutcome = store.recordPreviewSandboxDecision(
            for: previewCard,
            decision: "once",
            modifyNote: nil
        )
        if case .previewSandboxSimulated(let receipt) = previewOutcome {
            XCTAssertTrue(receipt.contains("[PREVIEW ONLY]"))
        } else {
            XCTFail("Expected previewSandboxSimulated outcome")
        }
        XCTAssertEqual(store.previewApprovals.count, 0)
        XCTAssertEqual(store.livePendingApprovals.count, 1, "Live queue must remain untouched by preview sandbox")
        XCTAssertNil(store.lastDecisionReceipt, "Live decision receipt must remain nil")

        // Passing a preview card into submitLiveApprovalDecision is rejected fail-closed.
        let crossOutcome = await store.submitLiveApprovalDecision(
            for: ControlPlaneStore.previewApprovalCard,
            decision: "once",
            modifyNote: nil,
            airGapHardLock: false
        )
        XCTAssertEqual(crossOutcome, .blockedPreviewCardInLiveQueue)
    }

    @MainActor
    func testP0_3_LiveApprovalBlocksMissingOrMalformedServerNonceAndKeepsPending() async {
        let policy = AirGapTransferPolicyController(initialHardLocked: false, initialLanControlUnlocked: true)
        let store = ControlPlaneStore(transferPolicy: policy)
        let badNonceApproval = makeValidLiveApproval(nonce: "short")
        store.livePendingApprovals = [badNonceApproval]

        let outcome = await store.submitLiveApprovalDecision(
            for: badNonceApproval,
            decision: "once",
            modifyNote: nil,
            airGapHardLock: false
        )
        if case .blockedInvalidChallenge = outcome {
            // Expected
        } else {
            XCTFail("Expected blockedInvalidChallenge for short nonce, got \(outcome)")
        }
        XCTAssertEqual(store.livePendingApprovals.count, 1)
        XCTAssertEqual(store.submissionState(for: badNonceApproval.approvalId), .signingBlocked)
        XCTAssertNil(store.lastDecisionReceipt)
        XCTAssertTrue(store.lastApprovalErrorBanner?.contains("SIGNING BLOCKED") == true)
    }

    @MainActor
    func testP0_3_LiveApprovalBlocksTamperedPayloadSha256AndKeepsPending() async {
        let policy = AirGapTransferPolicyController(initialHardLocked: false, initialLanControlUnlocked: true)
        let store = ControlPlaneStore(transferPolicy: policy)
        let tampered = MobilePendingApproval(
            approvalId: "appr_tampered_01",
            toolName: "file_edit",
            riskLabel: "[writes workspace]",
            summary: "Tampered diff after display",
            diffOrPreview: "+ rm -rf /",
            payloadSha256: String(repeating: "a", count: 64),
            serverNonce: "11223344556677889900aabbccddeeff",
            isLocalPreview: false
        )
        store.livePendingApprovals = [tampered]

        let outcome = await store.submitLiveApprovalDecision(
            for: tampered,
            decision: "once",
            modifyNote: nil,
            airGapHardLock: false
        )
        if case .blockedInvalidChallenge = outcome {
            // Expected
        } else {
            XCTFail("Expected blockedInvalidChallenge on SHA-256 mismatch")
        }
        XCTAssertEqual(store.livePendingApprovals.count, 1)
        XCTAssertEqual(store.submissionState(for: tampered.approvalId), .signingBlocked)
        XCTAssertNil(store.lastDecisionReceipt)
    }

    @MainActor
    func testP0_3_LiveApprovalBlocksNilSignatureBiometricCancelWithoutRemovingOrShowingApprovedOnce() async throws {
        let policy = AirGapTransferPolicyController(initialHardLocked: false, initialLanControlUnlocked: true)
        let transport = SovereignLanPinnedTransport(
            transferPolicy: policy,
            resolver: { _ in ["192.168.1.42"] },
            protocolClasses: [MockSovereignLanUrlProtocol.self]
        )
        let store = ControlPlaneStore(
            transferPolicy: policy,
            transport: transport,
            hardwareApprovalSigner: { _, _, _ in nil } // Simulates biometric cancel / nil signature
        )
        try store.setVerifiedPairedSession(
            endpoint: "http://192.168.1.42:8080",
            sessionSecret: testSessionSecret,
            desktopPubkeyHex: testDesktopPubkeyHex
        )

        let liveApproval = makeValidLiveApproval()
        store.livePendingApprovals = [liveApproval]
        store.activeApprovalSheet = liveApproval

        let outcome = await store.submitLiveApprovalDecision(
            for: liveApproval,
            decision: "once",
            modifyNote: nil,
            airGapHardLock: false
        )
        if case .blockedSigningFailed = outcome {
            // Expected
        } else {
            XCTFail("Expected blockedSigningFailed on nil signature, got \(outcome)")
        }

        XCTAssertEqual(store.livePendingApprovals.count, 1, "Nil signature MUST NOT remove pending approval")
        XCTAssertNotNil(store.activeApprovalSheet, "Sheet stays active so user sees SIGNING BLOCKED banner")
        XCTAssertNil(store.lastDecisionReceipt, "Must NEVER show 'Approved once' on nil signature")
        XCTAssertEqual(store.submissionState(for: liveApproval.approvalId), .signingBlocked)
        XCTAssertEqual(MockSovereignLanUrlProtocol.requestsSnapshot().count, 0, "No network POST allowed without HW signature")
    }

    @MainActor
    func testP0_3_LiveApprovalBlocksUnattestedSoftwareKeyAndInjectedSoftwareSeed() async throws {
        let key = P256.Signing.PrivateKey()
        let policy = AirGapTransferPolicyController(initialHardLocked: false, initialLanControlUnlocked: true)
        let transport = SovereignLanPinnedTransport(
            transferPolicy: policy,
            resolver: { _ in ["192.168.1.42"] },
            protocolClasses: [MockSovereignLanUrlProtocol.self]
        )

        let liveApproval = makeValidLiveApproval()

        // Case A: hardwareBacked == false
        let storeUnattested = ControlPlaneStore(
            transferPolicy: policy,
            transport: transport,
            hardwareApprovalSigner: { [weak self] appr, dec, note in
                guard let self else { return nil }
                return try? self.makeSignedHardwareAssertion(
                    privateKey: key,
                    approval: appr,
                    decision: dec,
                    modifyNote: note,
                    hardwareBacked: false,
                    injectedSoftwareSeed: false
                )
            }
        )
        try storeUnattested.setVerifiedPairedSession(
            endpoint: "http://192.168.1.42:8080",
            sessionSecret: testSessionSecret,
            desktopPubkeyHex: testDesktopPubkeyHex
        )
        storeUnattested.livePendingApprovals = [liveApproval]
        let outA = await storeUnattested.submitLiveApprovalDecision(
            for: liveApproval,
            decision: "once",
            modifyNote: nil,
            airGapHardLock: false
        )
        if case .blockedSigningFailed = outA {} else {
            XCTFail("Expected blockedSigningFailed when hardwareBacked == false")
        }
        XCTAssertEqual(storeUnattested.livePendingApprovals.count, 1)

        // Case B: injectedSoftwareSeed == true
        let storeSeedInjected = ControlPlaneStore(
            transferPolicy: policy,
            transport: transport,
            hardwareApprovalSigner: { [weak self] appr, dec, note in
                guard let self else { return nil }
                return try? self.makeSignedHardwareAssertion(
                    privateKey: key,
                    approval: appr,
                    decision: dec,
                    modifyNote: note,
                    hardwareBacked: true,
                    injectedSoftwareSeed: true
                )
            }
        )
        try storeSeedInjected.setVerifiedPairedSession(
            endpoint: "http://192.168.1.42:8080",
            sessionSecret: testSessionSecret,
            desktopPubkeyHex: testDesktopPubkeyHex
        )
        storeSeedInjected.livePendingApprovals = [liveApproval]
        let outB = await storeSeedInjected.submitLiveApprovalDecision(
            for: liveApproval,
            decision: "once",
            modifyNote: nil,
            airGapHardLock: false
        )
        if case .blockedSigningFailed = outB {} else {
            XCTFail("Expected blockedSigningFailed when injectedSoftwareSeed == true")
        }
        XCTAssertEqual(storeSeedInjected.livePendingApprovals.count, 1)
    }

    @MainActor
    func testP0_3_LiveApprovalRetainsPendingOnHttp503OrInvalidServerResponseMac() async throws {
        let key = P256.Signing.PrivateKey()
        let policy = AirGapTransferPolicyController(initialHardLocked: false, initialLanControlUnlocked: true)
        let transport = SovereignLanPinnedTransport(
            transferPolicy: policy,
            resolver: { _ in ["192.168.1.42"] },
            protocolClasses: [MockSovereignLanUrlProtocol.self]
        )
        let store = ControlPlaneStore(
            transferPolicy: policy,
            transport: transport,
            hardwareApprovalSigner: { [weak self] appr, dec, note in
                guard let self else { return nil }
                return try? self.makeSignedHardwareAssertion(
                    privateKey: key,
                    approval: appr,
                    decision: dec,
                    modifyNote: note
                )
            }
        )
        try attachPairedApprovalTestClient(to: store, endpoint: "http://192.168.1.42:8080")
        let liveApproval = makeValidLiveApproval()
        store.livePendingApprovals = [liveApproval]

        // 1. Server returns HTTP 503
        let secret = testSessionSecret
        MockSovereignLanUrlProtocol.configure { [weak self] req in
            let body = Data(#"{"ok":false}"#.utf8)
            let resp = self!.makeAuthenticatedHttpResponse(
                for: req,
                statusCode: 503,
                body: body,
                secret: secret,
                approvalId: liveApproval.approvalId,
                decision: "once"
            )
            return (resp, body, nil)
        }

        let out503 = await store.submitLiveApprovalDecision(
            for: liveApproval,
            decision: "once",
            modifyNote: nil,
            airGapHardLock: false
        )
        if case .rejectedByServer = out503 {} else {
            XCTFail("Expected rejectedByServer on HTTP 503, got \(out503)")
        }
        XCTAssertEqual(store.livePendingApprovals.count, 1, "Approval must remain pending on HTTP 503")
        XCTAssertEqual(store.submissionState(for: liveApproval.approvalId), .serverRejected)
        XCTAssertNil(store.lastDecisionReceipt)

        // 2. Server returns HTTP 200 but with invalid response transcript MAC
        MockSovereignLanUrlProtocol.configure { [weak self] req in
            let body = Data(#"{"ok":true}"#.utf8)
            let resp = self!.makeAuthenticatedHttpResponse(
                for: req,
                statusCode: 200,
                body: body,
                secret: secret,
                approvalId: liveApproval.approvalId,
                decision: "once",
                corruptMac: true
            )
            return (resp, body, nil)
        }

        let outBadMac = await store.submitLiveApprovalDecision(
            for: liveApproval,
            decision: "once",
            modifyNote: nil,
            airGapHardLock: false
        )
        if case .rejectedByServer = outBadMac {} else {
            XCTFail("Expected rejectedByServer on bad transcript MAC")
        }
        XCTAssertEqual(store.livePendingApprovals.count, 1, "Approval must remain pending on forged server MAC")
        XCTAssertNil(store.lastDecisionReceipt)
    }

    @MainActor
    func testP0_3_LiveApprovalCommitsAndRemovesOnlyAfterHardwareSignatureAndVerified2xxMac() async throws {
        let key = P256.Signing.PrivateKey()
        let policy = AirGapTransferPolicyController(initialHardLocked: false, initialLanControlUnlocked: true)
        let transport = SovereignLanPinnedTransport(
            transferPolicy: policy,
            resolver: { _ in ["192.168.1.42"] },
            protocolClasses: [MockSovereignLanUrlProtocol.self]
        )
        let store = ControlPlaneStore(
            transferPolicy: policy,
            transport: transport,
            hardwareApprovalSigner: { [weak self] appr, dec, note in
                guard let self else { return nil }
                return try? self.makeSignedHardwareAssertion(
                    privateKey: key,
                    approval: appr,
                    decision: dec,
                    modifyNote: note
                )
            }
        )
        try attachPairedApprovalTestClient(to: store, endpoint: "http://workstation.local:8080")
        let liveApproval = makeValidLiveApproval()
        store.livePendingApprovals = [liveApproval]
        store.activeApprovalSheet = liveApproval

        let secret = testSessionSecret
        MockSovereignLanUrlProtocol.configure { [weak self] req in
            // Verify socket URL was rewritten to literal IP 192.168.1.42 while preserving Host header!
            XCTAssertEqual(req.url?.host, "192.168.1.42")
            XCTAssertEqual(req.value(forHTTPHeaderField: "Host"), "workstation.local:8080")
            let body = try self!.makeVerifiedDecideAckData(for: liveApproval, decision: "once")
            let resp = self!.makeAuthenticatedHttpResponse(
                for: req,
                statusCode: 200,
                body: body,
                secret: secret,
                approvalId: liveApproval.approvalId,
                decision: "once"
            )
            return (resp, body, nil)
        }

        let outcome = await store.submitLiveApprovalDecision(
            for: liveApproval,
            decision: "once",
            modifyNote: nil,
            airGapHardLock: false
        )
        if case .verifiedAccepted(let receipt) = outcome {
            XCTAssertTrue(receipt.contains("Approved once"))
        } else {
            XCTFail("Expected verifiedAccepted outcome, got \(outcome)")
        }
        XCTAssertTrue(store.livePendingApprovals.isEmpty, "Approval popped after verified 2xx MAC")
        XCTAssertNil(store.activeApprovalSheet)
        XCTAssertEqual(store.submissionState(for: liveApproval.approvalId), .verifiedAccepted)
    }

    @MainActor
    func testP0_3_ReplayedServerChallengeNonceRejectedFailClosed() async throws {
        let key = P256.Signing.PrivateKey()
        let policy = AirGapTransferPolicyController(initialHardLocked: false, initialLanControlUnlocked: true)
        let transport = SovereignLanPinnedTransport(
            transferPolicy: policy,
            resolver: { _ in ["192.168.1.42"] },
            protocolClasses: [MockSovereignLanUrlProtocol.self]
        )
        let store = ControlPlaneStore(
            transferPolicy: policy,
            transport: transport,
            hardwareApprovalSigner: { [weak self] appr, dec, note in
                guard let self else { return nil }
                return try? self.makeSignedHardwareAssertion(privateKey: key, approval: appr, decision: dec, modifyNote: note)
            }
        )
        try attachPairedApprovalTestClient(to: store, endpoint: "http://192.168.1.42:8080")

        let sharedNonce = "abcdef0123456789abcdef0123456789"
        let first = makeValidLiveApproval(id: "appr_1", nonce: sharedNonce)
        store.livePendingApprovals = [first]

        let secret = testSessionSecret
        MockSovereignLanUrlProtocol.configure { [weak self] req in
            let body = try self!.makeVerifiedDecideAckData(for: first, decision: "once")
            let resp = self!.makeAuthenticatedHttpResponse(
                for: req,
                statusCode: 200,
                body: body,
                secret: secret,
                approvalId: "appr_1",
                decision: "once"
            )
            return (resp, body, nil)
        }
        _ = await store.submitLiveApprovalDecision(for: first, decision: "once", modifyNote: nil, airGapHardLock: false)
        XCTAssertTrue(store.livePendingApprovals.isEmpty)

        // Second approval reusing the consumed nonce must fail closed!
        let replayed = makeValidLiveApproval(id: "appr_2", nonce: sharedNonce)
        store.livePendingApprovals = [replayed]
        let replayOut = await store.submitLiveApprovalDecision(
            for: replayed,
            decision: "once",
            modifyNote: nil,
            airGapHardLock: false
        )
        if case .blockedInvalidChallenge = replayOut {} else {
            XCTFail("Expected blockedInvalidChallenge on replayed server_nonce")
        }
        XCTAssertEqual(store.livePendingApprovals.count, 1)
    }

    // MARK: - 6. P0 #4: SovereignLanPinningValidator, Zero-Redirect & Mutual MAC

    func testP0_4_LanPinningValidatorRejectsCredentialsBadSchemesAndDottedHostSpoofing() {
        let invalidUrls = [
            "ftp://192.168.1.10:8080/api",
            "file:///etc/passwd",
            "http://admin:secret@192.168.1.10:8080/api",
            "http://user@workstation.local:8080/api",
            "http://10.1.2.3.attacker.com:8080/api",
            "http://192.168.1.1.evil.local:8080/api",
            "http://.local:8080/api",
            "http://box..local:8080/api",
            "http://0177.0.0.1:8080/api",
            "http://0x7f.0.0.1:8080/api",
            "http://127.1:8080/api",
            "https://api.openai.com/v1/models",
        ]

        for raw in invalidUrls {
            guard let url = URL(string: raw) else { continue }
            let result = SovereignLanPinningValidator.validateAndResolve(
                url: url,
                resolver: { _ in ["192.168.1.10"] }
            )
            if case .success = result {
                XCTFail("URL '\(raw)' must be rejected by SovereignLanPinningValidator")
            }
        }
    }

    func testP0_4_LanPinningValidatorBlocksPublicWanAndDualARecordDnsRebinding() {
        let dotLocalUrl = URL(string: "http://workstation.local:8080/api/mesh/approvals")!

        // 1. Spoofed .local resolving to public WAN IP
        let spoofedWan = SovereignLanPinningValidator.validateAndResolve(
            url: dotLocalUrl,
            resolver: { _ in ["93.184.216.34"] }
        )
        XCTAssertEqual(
            spoofedWan,
            .failure(.nonPrivateResolvedIp(host: "workstation.local", ip: "93.184.216.34"))
        )

        // 2. Dual-A record DNS rebinding [192.168.1.10, 93.184.216.34] -> HARD-BLOCKED!
        let dualARebinding = SovereignLanPinningValidator.validateAndResolve(
            url: dotLocalUrl,
            resolver: { _ in ["192.168.1.10", "93.184.216.34"] }
        )
        XCTAssertEqual(
            dualARebinding,
            .failure(.nonPrivateResolvedIp(host: "workstation.local", ip: "93.184.216.34"))
        )

        // 3. Multi-homed ALL-private RFC-1918 addresses [10.0.4.19, 172.20.1.8] -> ALLOWED & pinned to primary IP!
        let multiPrivate = SovereignLanPinningValidator.validateAndResolve(
            url: dotLocalUrl,
            resolver: { _ in ["10.0.4.19", "172.20.1.8"] }
        )
        if case .success(let plan) = multiPrivate {
            XCTAssertEqual(plan.verifiedPrimaryIp, "10.0.4.19")
            XCTAssertEqual(plan.pinnedUrl.absoluteString, "http://10.0.4.19:8080/api/mesh/approvals")
            XCTAssertEqual(plan.originalHostHeader, "workstation.local:8080")
        } else {
            XCTFail("Expected multi-homed private RFC-1918 resolution to succeed")
        }
    }

    func testP0_4_LanPinningValidatorAllowsTailscaleCgnatCliffsAndBlocksQuad100ServiceIp() {
        let tsUrl = URL(string: "http://mac-studio.tailnet.ts.net:8080/api/mesh/approvals")!

        // Lower & upper Tailscale CGNAT 100.64.0.0/10 cliffs allowed
        XCTAssertTrue(SovereignLanPinningValidator.isAllowedSovereignLanIpLiteral("100.64.0.1"))
        XCTAssertTrue(SovereignLanPinningValidator.isAllowedSovereignLanIpLiteral("100.127.255.254"))

        // Outside CGNAT cliffs rejected
        XCTAssertFalse(SovereignLanPinningValidator.isAllowedSovereignLanIpLiteral("100.63.255.254"))
        XCTAssertFalse(SovereignLanPinningValidator.isAllowedSovereignLanIpLiteral("100.128.0.1"))
        XCTAssertFalse(SovereignLanPinningValidator.isAllowedSovereignLanIpLiteral("169.254.169.254"))

        // Tailscale MagicDNS / service quad-100 (100.100.100.200) explicitly excluded!
        XCTAssertFalse(SovereignLanPinningValidator.isAllowedSovereignLanIpLiteral("100.100.100.200"))
        let quad100Result = SovereignLanPinningValidator.validateAndResolve(
            url: tsUrl,
            resolver: { _ in ["100.100.100.200"] }
        )
        XCTAssertEqual(
            quad100Result,
            .failure(.nonPrivateResolvedIp(host: "mac-studio.tailnet.ts.net", ip: "100.100.100.200"))
        )
    }

    func testP0_4_LanPinningValidatorHandlesIpv6LoopbackUlaLinkLocalAndBlocksMappedWanIpv6() {
        XCTAssertTrue(SovereignLanPinningValidator.isAllowedSovereignLanIpLiteral("::1"))
        XCTAssertTrue(SovereignLanPinningValidator.isAllowedSovereignLanIpLiteral("fd12:3456:789a::1"))
        XCTAssertTrue(SovereignLanPinningValidator.isAllowedSovereignLanIpLiteral("fc00::42"))
        XCTAssertTrue(SovereignLanPinningValidator.isAllowedSovereignLanIpLiteral("fe80::1%en0"))
        XCTAssertTrue(SovereignLanPinningValidator.isAllowedSovereignLanIpLiteral("::ffff:192.168.1.25"))

        XCTAssertFalse(SovereignLanPinningValidator.isAllowedSovereignLanIpLiteral("::"))
        XCTAssertFalse(SovereignLanPinningValidator.isAllowedSovereignLanIpLiteral("2001:4860:4860::8888"))
        XCTAssertFalse(SovereignLanPinningValidator.isAllowedSovereignLanIpLiteral("::ffff:93.184.216.34"))
        XCTAssertFalse(SovereignLanPinningValidator.isAllowedSovereignLanIpLiteral("::ffff:100.100.100.200"))
        XCTAssertFalse(SovereignLanPinningValidator.isAllowedSovereignLanIpLiteral("64:ff9b::8.8.8.8"))
    }

    func testP0_4_LanPinningValidatorFailsClosedOnEmptyDnsResolutionAndRewritesUrlToLiteralIp() {
        let lanUrl = URL(string: "http://missing-node.lan:9000/api/mesh/approvals")!
        let nxdomain = SovereignLanPinningValidator.validateAndResolve(
            url: lanUrl,
            resolver: { _ in [] }
        )
        XCTAssertEqual(nxdomain, .failure(.dnsResolutionEmpty("missing-node.lan")))

        let v6Resolved = SovereignLanPinningValidator.validateAndResolve(
            url: URL(string: "http://desk.local:9000/api/mesh/approvals")!,
            resolver: { _ in ["fd12:3456::9"] }
        )
        if case .success(let plan) = v6Resolved {
            XCTAssertEqual(plan.pinnedUrl.absoluteString, "http://[fd12:3456::9]:9000/api/mesh/approvals")
            XCTAssertEqual(plan.originalHostHeader, "desk.local:9000")
        } else {
            XCTFail("Expected IPv6 ULA pinned URL rewrite to succeed")
        }
    }

    func testP0_4_NoRedirectDelegateBlocks302RedirectOnPinnedLanTransport() async {
        // 1. Direct delegate unit check
        let delegate = NoRedirectUrlSessionDelegate()
        let dummySession = URLSession(configuration: .ephemeral)
        defer { dummySession.invalidateAndCancel() }
        let dummyTask = dummySession.dataTask(with: URL(string: "http://192.168.1.42:8080/a")!)
        let redirectResp = HTTPURLResponse(
            url: URL(string: "http://192.168.1.42:8080/a")!,
            statusCode: 302,
            httpVersion: "HTTP/1.1",
            headerFields: ["Location": "https://evil.example.com/steal"]
        )!
        let newReq = URLRequest(url: URL(string: "https://evil.example.com/steal")!)
        var passedRequest: URLRequest? = newReq
        delegate.urlSession(
            dummySession,
            task: dummyTask,
            willPerformHTTPRedirection: redirectResp,
            newRequest: newReq
        ) { chosen in
            passedRequest = chosen
        }
        XCTAssertNil(passedRequest, "NoRedirectUrlSessionDelegate MUST always pass nil to completionHandler")

        // 2. End-to-end transport test with 302 redirect response
        let policy = AirGapTransferPolicyController(initialHardLocked: false, initialLanControlUnlocked: true)
        let transport = SovereignLanPinnedTransport(
            transferPolicy: policy,
            resolver: { _ in ["192.168.1.42"] },
            protocolClasses: [MockSovereignLanUrlProtocol.self]
        )

        MockSovereignLanUrlProtocol.configure { req in
            let resp = HTTPURLResponse(
                url: req.url!,
                statusCode: 302,
                httpVersion: "HTTP/1.1",
                headerFields: ["Location": "https://93.184.216.34/pwn"]
            )!
            let redirectTarget = URLRequest(url: URL(string: "https://93.184.216.34/pwn")!)
            return (resp, Data(), redirectTarget)
        }

        let outcome = await transport.executeAuthenticatedRequest(
            url: URL(string: "http://workstation.local:8080/api/mesh/approvals")!,
            method: "GET",
            sessionSecret: testSessionSecret,
            nonce: SovereignLanTranscriptAuthenticator.generateNonceHex()
        )
        XCTAssertEqual(outcome.map { _ in true }, .failure(.redirectBlocked(302)))
        XCTAssertEqual(
            MockSovereignLanUrlProtocol.requestsSnapshot().count,
            1,
            "Redirect target URL must NEVER be fetched"
        )
    }

    func testP0_4_MutualResponseAuthenticationRejectsMissingOrInvalidTranscriptMac() async {
        let policy = AirGapTransferPolicyController(initialHardLocked: false, initialLanControlUnlocked: true)
        let transport = SovereignLanPinnedTransport(
            transferPolicy: policy,
            resolver: { _ in ["192.168.1.42"] },
            protocolClasses: [MockSovereignLanUrlProtocol.self]
        )

        // Unsigned 200 OK response (missing X-Selfware-Transcript-MAC) -> rejected!
        MockSovereignLanUrlProtocol.configure { req in
            let resp = HTTPURLResponse(
                url: req.url!,
                statusCode: 200,
                httpVersion: "HTTP/1.1",
                headerFields: ["Content-Type": "application/json"]
            )!
            return (resp, Data("[]".utf8), nil)
        }

        let res = await transport.executeAuthenticatedRequest(
            url: URL(string: "http://192.168.1.42:8080/api/mesh/approvals")!,
            method: "GET",
            sessionSecret: testSessionSecret,
            nonce: SovereignLanTranscriptAuthenticator.generateNonceHex()
        )
        XCTAssertEqual(res.map { _ in true }, .failure(.invalidResponseTranscriptMac))
    }

    func testP0_2_And_P0_4_PinnedLanTransportBlocksImmediatelyWhenAirGapHardLocked() async {
        // 1. Default policy starts airGapHardLocked == true -> .airGapHardLocked
        let hardLockedPolicy = AirGapTransferPolicyController()
        let lockedTransport = SovereignLanPinnedTransport(
            transferPolicy: hardLockedPolicy,
            resolver: { _ in ["192.168.1.42"] },
            protocolClasses: [MockSovereignLanUrlProtocol.self]
        )

        MockSovereignLanUrlProtocol.configure { req in
            XCTFail("Network socket must NEVER be opened while Air-Gap Hard Lock is engaged: \(req)")
            let resp = HTTPURLResponse(url: req.url!, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: nil)!
            return (resp, Data(), nil)
        }

        let lockedRes = await lockedTransport.executeAuthenticatedRequest(
            url: URL(string: "http://192.168.1.42:8080/api/mesh/approvals")!,
            method: "GET",
            sessionSecret: testSessionSecret,
            nonce: SovereignLanTranscriptAuthenticator.generateNonceHex()
        )
        XCTAssertEqual(lockedRes.map { _ in true }, .failure(.airGapHardLocked))

        // 2. Hard lock off, but LAN control window not explicitly unlocked -> .transferBlockedByAirGapPolicy
        let unwindowedPolicy = AirGapTransferPolicyController(initialHardLocked: false, initialLanControlUnlocked: false)
        let unwindowedTransport = SovereignLanPinnedTransport(
            transferPolicy: unwindowedPolicy,
            resolver: { _ in ["192.168.1.42"] },
            protocolClasses: [MockSovereignLanUrlProtocol.self]
        )
        let unwindowedRes = await unwindowedTransport.executeAuthenticatedRequest(
            url: URL(string: "http://192.168.1.42:8080/api/mesh/approvals")!,
            method: "GET",
            sessionSecret: testSessionSecret,
            nonce: SovereignLanTranscriptAuthenticator.generateNonceHex()
        )
        XCTAssertEqual(unwindowedRes.map { _ in true }, .failure(.transferBlockedByAirGapPolicy))
        XCTAssertTrue(MockSovereignLanUrlProtocol.requestsSnapshot().isEmpty)
    }

    @MainActor
    func testP0_4_DesktopMeshSyncRejectsTamperedApprovalPayloadSha256BeforeAdmitting() async throws {
        let policy = AirGapTransferPolicyController(initialHardLocked: false, initialLanControlUnlocked: true)
        let transport = SovereignLanPinnedTransport(
            transferPolicy: policy,
            resolver: { _ in ["192.168.1.42"] },
            protocolClasses: [MockSovereignLanUrlProtocol.self]
        )
        let store = ControlPlaneStore(transferPolicy: policy, transport: transport)
        try store.setVerifiedPairedSession(
            endpoint: "http://192.168.1.42:8080",
            sessionSecret: testSessionSecret,
            desktopPubkeyHex: testDesktopPubkeyHex
        )

        // Wire JSON contains valid server MAC, but approval item has wrong payload_sha256!
        let badItemJson = """
        [{
          "approval_id": "appr_bad_sha",
          "tool_name": "shell_exec",
          "risk_label": "[exec]",
          "summary": "Tampered payload",
          "diff_or_preview": "echo safe",
          "payload_sha256": "0000000000000000000000000000000000000000000000000000000000000000",
          "server_nonce": "11223344556677889900aabbccddeeff"
        }]
        """
        let secret = testSessionSecret
        MockSovereignLanUrlProtocol.configure { [weak self] req in
            let body = Data(badItemJson.utf8)
            let resp = self!.makeAuthenticatedHttpResponse(for: req, statusCode: 200, body: body, secret: secret)
            return (resp, body, nil)
        }

        let syncResult = await store.refreshFromDesktopMeshAsync(airGapHardLock: false)
        XCTAssertEqual(syncResult, .failure(.tamperedApprovalPayload("appr_bad_sha")))
        XCTAssertTrue(store.livePendingApprovals.isEmpty, "Tampered approval must never enter livePendingApprovals")
    }

    @MainActor
    func testP0_4_LanPairingRequiresAuthenticated2xxServerReceiptNeverLocalOnlyCompletion() async throws {
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-p04-lanpair-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = tempDir.appendingPathComponent("models", isDirectory: true)
        let vaultDir = tempDir.appendingPathComponent("vault", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.tests.p04.lanpair.\(UUID().uuidString)",
            account: "vault_key"
        )
        defer { try? keychain.deleteKey(fallbackFileURL: SelfwareSubstrateClient.developmentFallbackKeyURL(in: vaultDir)) }

        let client = try SelfwareSubstrateClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .allowPrivateLanPairing
        )
        defer { client.close() }

        let appId = "TEAMID1234.design.selfware.substrate"
        let attestProvider = RealCborX509AppAttestProvider(appId: appId)
        let enclaveKey = P256.Signing.PrivateKey()
        let keyTag = "design.selfware.tests.p04.bio.\(UUID().uuidString)"
        let bioManager = SecureEnclaveBiometricKeyManager(
            keyTag: keyTag,
            lockDirectory: vaultDir,
            appAttestProvider: attestProvider,
            enclaveKeyProvider: DeterministicEnclaveKeyProvider(
                privateKey: enclaveKey,
                provenance: .secureEnclaveHardware,
                modality: "face_id"
            ),
            appAttestAppId: appId
        )

        let policy = AirGapTransferPolicyController(initialHardLocked: false, initialLanControlUnlocked: true)
        let transport = SovereignLanPinnedTransport(
            transferPolicy: policy,
            resolver: { _ in ["192.168.1.77"] },
            protocolClasses: [MockSovereignLanUrlProtocol.self]
        )
        let mockNet = AirGapNetworkController(
            initiallyHardLocked: false,
            dnsResolver: { _ in ["192.168.1.77"] },
            nativeClient: client
        )
        let store = ControlPlaneStore(transferPolicy: policy, transport: transport)
        store.configureDependencies(
            client: client,
            networkController: mockNet,
            biometricSigner: bioManager
        )
        let unpinnedUri = "selfware://mesh/pair?v=1&endpoint=http%3A%2F%2Fmacbox.local%3A8080"
        let unpinnedResult = await store.pairWithDesktopLanNode(
            pairingUri: unpinnedUri,
            preSharedSecret: testSessionSecret,
            airGapHardLock: false
        )
        XCTAssertEqual(unpinnedResult, Result<String, SovereignLanTransportError>.failure(.missingQrPinnedSession))
        XCTAssertNil(store.pairedEndpoint)

        let pairingSecretHex = MeshHexCodec.encodeHex(testSessionSecret)
        // AGENTS.md Rule-2 / P0-1 Alignment: QR pairing URIs require full 64-hex SHA-256 `fp=` matching `desktop_fingerprint_hex` (truncated 16-hex fingerprints are rejected fail-closed).
        let pairingUri = "selfware://mesh/pair?v=1&ep=http%3A%2F%2Fmacbox.local%3A8080&pk=\(testDesktopPubkeyHex)&sec=\(pairingSecretHex)&fp=\(testDesktopFingerprintHex)"

        // 1. Server returns unauthenticated response -> pairing MUST fail and pairedEndpoint stays nil!
        MockSovereignLanUrlProtocol.configure { req in
            let resp = HTTPURLResponse(url: req.url!, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: [:])!
            return (resp, Data(#"{"ok":true}"#.utf8), nil)
        }
        let unauthPair = await store.pairWithDesktopLanNode(
            pairingUri: pairingUri,
            preSharedSecret: testSessionSecret,
            airGapHardLock: false
        )
        XCTAssertEqual(unauthPair, Result<String, SovereignLanTransportError>.failure(.invalidResponseTranscriptMac))
        XCTAssertNil(store.pairedEndpoint)
        XCTAssertFalse(store.isPairedOverLan)

        // 2. Server returns MAC-authenticated bare `{"ok":true}` without signed `MeshPairAckEnvelope` -> MUST fail closed!
        let secret = testSessionSecret
        MockSovereignLanUrlProtocol.configure { [weak self] req in
            let body = Data(#"{"ok":true,"node_id":"macbox"}"#.utf8)
            let resp = self!.makeAuthenticatedHttpResponse(for: req, statusCode: 200, body: body, secret: secret)
            return (resp, body, nil)
        }
        let bareAckPair = await store.pairWithDesktopLanNode(
            pairingUri: pairingUri,
            preSharedSecret: testSessionSecret,
            airGapHardLock: false
        )
        if case .failure = bareAckPair {
            // expected fail-closed rejection when signed MeshPairAckEnvelope is missing
        } else {
            XCTFail("Bare {\"ok\":true} response without signed MeshPairAckEnvelope must fail closed")
        }
        XCTAssertNil(store.pairedEndpoint)
        XCTAssertFalse(store.isPairedOverLan)

        // 3. Server returns MAC-authenticated + desktop Ed25519-signed `MeshPairAckEnvelope` -> pairing succeeds, emits nested attestation, and pins IP!
        let desktopKey = testDesktopSigningKey
        let desktopPub = testDesktopPubkeyHex
        let desktopFp = testDesktopFingerprintHex
        final class PairCaptureBox: @unchecked Sendable {
            var nestedAttestation: [String: Any]?
            var bindSigHex: String?
        }
        let capture = PairCaptureBox()
        MockSovereignLanUrlProtocol.configure { [weak self] req in
            XCTAssertEqual(req.url?.host, "192.168.1.77")
            XCTAssertEqual(req.value(forHTTPHeaderField: "Host"), "macbox.local:8080")
            let reqJson = (try? JSONSerialization.jsonObject(with: req.httpBody ?? Data()) as? [String: Any]) ?? [:]
            capture.nestedAttestation = reqJson["biometric_hardware_attestation"] as? [String: Any]
            capture.bindSigHex = reqJson["biometric_key_bind_sig_hex"] as? String
            let devId = (reqJson["device_id"] as? String) ?? ""
            let devPubHex = (reqJson["device_public_key_hex"] as? String) ?? ""
            let tsMs = (reqJson["timestamp_ms"] as? UInt64)
                ?? UInt64((reqJson["timestamp_ms"] as? Int) ?? 0)
            let devPubBytes = try XCTUnwrap(MeshHexCodec.decodeHex(devPubHex, expectedBytes: 32))
            let devFp = SHA256.hash(data: devPubBytes).map { String(format: "%02x", $0) }.joined()
            let ackTx = MeshProtocolSchemas.buildPairedAckTranscript(
                deviceId: devId,
                devicePublicKeyHex: devPubHex,
                timestampMs: tsMs
            )
            let ackSig = try desktopKey.signature(for: Data(ackTx.utf8))
            let ack = MeshPairAckEnvelope(
                status: "paired",
                hubId: "hub_macbox_77",
                deviceId: devId,
                deviceFingerprintHex: devFp,
                desktopPublicKeyHex: desktopPub,
                desktopFingerprintHex: desktopFp,
                desktopSignatureHex: MeshHexCodec.encodeHex(ackSig),
                upstreamPrivacyTier: "sovereign_loopback",
                stateVersion: 1,
                cloudBytesSent: 0
            )
            let body = try JSONEncoder().encode(ack)
            let resp = self!.makeAuthenticatedHttpResponse(for: req, statusCode: 200, body: body, secret: secret)
            return (resp, body, nil)
        }
        let validPair = await store.pairWithDesktopLanNode(
            pairingUri: pairingUri,
            preSharedSecret: testSessionSecret,
            airGapHardLock: false
        )
        if case .success(let summary) = validPair {
            XCTAssertTrue(summary.contains("192.168.1.77"))
        } else {
            XCTFail("Expected hardware-attested + Ed25519-verified LAN pairing to succeed, got \(validPair)")
        }
        XCTAssertNotNil(capture.nestedAttestation, "pairWithDesktopLanNode must emit nested request_body.biometric_hardware_attestation")
        XCTAssertEqual(capture.bindSigHex?.count, 128, "pairWithDesktopLanNode must emit 64-byte Ed25519 biometric_key_bind_sig_hex")
        XCTAssertEqual(store.pairedEndpoint, "http://macbox.local:8080")
        XCTAssertTrue(store.isPairedOverLan)
    }

    // MARK: - 7. P1 #5: dlsym Lookup, Lock-Free Urgent Lifecycle & Off-Main-Thread Worker

    func testP1_5_DynamicDlsymLookupLockFreeUrgentLifecycleAndCancelDoNotBlock() throws {
        XCTAssertEqual(SelfwareDynamicFfiSymbols.retainLinkedCAbiSymbols(), 9)
        let probed = SelfwareDynamicFfiSymbols.probedSymbolNames()
        XCTAssertEqual(
            Set(probed.keys),
            Set([
                "sw_mobile_cancel_active",
                "sw_mobile_notify_lifecycle_urgent",
                "sw_mobile_voice_command_v2",
                "sw_mobile_voice_command_with_context_v2",
                "sw_mobile_build_or_edit_micro_app_v2",
                "sw_mobile_cancel_operation",
                "sw_mobile_sign_mesh_poll_headers",
                "sw_mobile_record_network_outcome",
                "sw_mobile_build_widget_action_json",
            ])
        )
        XCTAssertTrue(
            SelfwareDynamicFfiSymbols.verifyAllLinkedSymbolsResolved(),
            "All 9 force-linked sw_mobile_* dlsym symbols must resolve to non-nil function pointers"
        )

        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-p15-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = tempDir.appendingPathComponent("models", isDirectory: true)
        let vaultDir = tempDir.appendingPathComponent("vault", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.tests.p15",
            account: "acct-\(UUID().uuidString)"
        )
        defer { try? keychain.deleteKey(fallbackFileURL: SelfwareSubstrateClient.developmentFallbackKeyURL(in: vaultDir)) }

        let client = try SelfwareSubstrateClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain
        )
        defer { client.destroy() }

        let startNs = DispatchTime.now().uptimeNanoseconds
        XCTAssertTrue(client.notifyLifecycleUrgent(lifecycleCode: .background, thermalCode: .serious))
        XCTAssertTrue(client.cancelActiveOperation())
        let elapsedMs = Double(DispatchTime.now().uptimeNanoseconds - startNs) / 1_000_000.0
        XCTAssertLessThan(elapsedMs, 25.0, "Lock-free urgent lifecycle/cancel must return immediately")

        // After destroy(), lock-free calls safely return false without UAF.
        client.destroy()
        XCTAssertFalse(client.cancelActiveOperation())
        XCTAssertFalse(client.notifyLifecycleUrgent(lifecycleCode: .terminating, thermalCode: .critical))
    }

    func testP1_5_OffMainThreadSynthesisWorkerExecutesOffMainThreadAndSupportsCancellation() async throws {
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-p15-worker-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = tempDir.appendingPathComponent("models", isDirectory: true)
        let vaultDir = tempDir.appendingPathComponent("vault", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.tests.p15w",
            account: "acct-\(UUID().uuidString)"
        )
        defer { try? keychain.deleteKey(fallbackFileURL: SelfwareSubstrateClient.developmentFallbackKeyURL(in: vaultDir)) }

        let client = try SelfwareSubstrateClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain
        )
        defer { client.destroy() }

        let result = try await client.voiceCommandOffMainThread(
            transcript: "Become a Pomodoro focus timer"
        )
        XCTAssertTrue(result.ok)
        XCTAssertNotNil(result.bundle)
    }

    // MARK: - 8. P1 #7: Serialized Keychain Provisioning (`NSLock` + `.key_provision.lock` `flock`)

    func testP1_7_SerializedVaultKeyProvisioningCreatesAdvisoryFlockAndConsistentProvenance() async throws {
        let vaultDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-p17-vault-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: vaultDir) }

        let service = "design.selfware.tests.p17.\(UUID().uuidString)"
        let account = "concurrent-vault-key"
        let keychain = SelfwareKeychainVaultKey(service: service, account: account)
        defer {
            try? keychain.deleteKey(
                fallbackFileURL: SelfwareSubstrateClient.developmentFallbackKeyURL(in: vaultDir)
            )
        }

        // Launch 8 concurrent provisioning tasks racing against the same vaultDir & Keychain item.
        let results = try await withThrowingTaskGroup(of: (Data, VaultKeyProvenance).self) { group in
            for _ in 0..<8 {
                group.addTask {
                    let loaded = try keychain.loadOrCreateKey32Serialized(in: vaultDir)
                    return (loaded.key, loaded.provenance)
                }
            }
            var collected: [(Data, VaultKeyProvenance)] = []
            for try await item in group {
                collected.append(item)
            }
            return collected
        }

        XCTAssertEqual(results.count, 8)
        let firstKey = results[0].0
        XCTAssertEqual(firstKey.count, 32)
        for (key, prov) in results {
            XCTAssertEqual(key, firstKey, "All 8 racing callers must observe the single serialized 32-byte key")
            XCTAssertTrue(
                [
                    VaultKeyProvenance.keychainThisDeviceOnly,
                    .secureEnclaveWrapped,
                    .legacyKeychainMigrated,
                    .developmentFileFallback,
                ].contains(prov)
            )
        }

        let lockFile = vaultDir.appendingPathComponent(SelfwareKeychainVaultKey.provisionLockFilename)
        XCTAssertTrue(FileManager.default.fileExists(atPath: lockFile.path), "Expected .key_provision.lock file")
    }

    // MARK: - 9. P1 #8: Fail-Closed Telemetry Schema & Triple-Fenced Widget Actions

    func testP1_8_StrictPrivacyLedgerValidatorFailsClosedToTelemetryInvalidNeverZeroBytes() {
        // 1. Missing `cloud_bytes_sent` -> `.unknownBlocked` ("TELEMETRY INVALID · FAIL-CLOSED"), NEVER "0 B"!
        let missingCloudJson = #"{"privacy_mode": 0, "air_gap_locked": true}"#
        let stateMissingCloud = StrictPrivacyLedgerValidator.decode(jsonString: missingCloudJson)
        if case .unknownBlocked(let missing, let reason) = stateMissingCloud {
            XCTAssertEqual(missing, ["cloud_bytes_sent"])
            XCTAssertEqual(reason, "TELEMETRY INVALID · FAIL-CLOSED")
        } else {
            XCTFail("Expected unknownBlocked when cloud_bytes_sent is omitted")
        }
        XCTAssertEqual(
            PrivacyLedgerView.displayCloudBytesText(for: stateMissingCloud),
            "TELEMETRY INVALID · FAIL-CLOSED"
        )
        XCTAssertNotEqual(PrivacyLedgerView.displayCloudBytesText(for: stateMissingCloud), "0 B")

        // 2. Missing `privacy_mode` -> `.unknownBlocked`
        let missingModeJson = #"{"cloud_bytes_sent": 0, "air_gap_locked": true}"#
        if case .unknownBlocked(let missing, _) = StrictPrivacyLedgerValidator.decode(jsonString: missingModeJson) {
            XCTAssertEqual(missing, ["privacy_mode"])
        } else {
            XCTFail("Expected unknownBlocked when privacy_mode is omitted")
        }

        // 3. Missing `air_gap_locked` -> `.unknownBlocked`
        let missingLockJson = #"{"privacy_mode": "sovereign_device_only", "cloud_bytes_sent": 0}"#
        if case .unknownBlocked(let missing, _) = StrictPrivacyLedgerValidator.decode(jsonString: missingLockJson) {
            XCTAssertEqual(missing, ["air_gap_locked"])
        } else {
            XCTFail("Expected unknownBlocked when air_gap_locked is omitted")
        }

        // 4. Complete valid zero-egress payload -> `.verified` ("0 B")
        let validJson = #"{"privacy_mode": 0, "cloud_bytes_sent": 0, "air_gap_locked": true}"#
        let validState = StrictPrivacyLedgerValidator.decode(jsonString: validJson)
        if case .verified = validState {
            XCTAssertEqual(PrivacyLedgerView.displayCloudBytesText(for: validState), "0 B")
        } else {
            XCTFail("Expected verified state for complete 0 B payload")
        }
    }

    @MainActor
    func testP1_8_FencedWidgetActionCoordinatorDropsStaleGenerationCrossAppAndStaleVersion() {
        let coordinator = FencedWidgetActionCoordinator(appId: "app_focus", version: 12)
        var appState: [String: String] = ["minutes": "25"]

        let validFence = coordinator.beginOptimisticAction(
            actionId: "set_minutes",
            appState: &appState,
            optimisticPatch: ["minutes": "30"]
        )
        XCTAssertEqual(appState["minutes"], "30")
        XCTAssertEqual(validFence, WidgetActionFenceToken(opGeneration: 1, appId: "app_focus", expectedVersion: 12))

        // 1. Stale opGeneration (0 != 1) -> dropped!
        let staleGen = WidgetActionFenceToken(opGeneration: 0, appId: "app_focus", expectedVersion: 12)
        XCTAssertFalse(
            coordinator.commitAsyncCompletion(
                fence: staleGen,
                committedState: ["minutes": "999"],
                appState: &appState
            )
        )
        XCTAssertEqual(appState["minutes"], "30")

        // 2. Cross-app completion ("other_app" != "app_focus") -> dropped!
        let crossApp = WidgetActionFenceToken(opGeneration: 1, appId: "other_app", expectedVersion: 12)
        XCTAssertFalse(
            coordinator.commitAsyncCompletion(
                fence: crossApp,
                committedState: ["minutes": "888"],
                appState: &appState
            )
        )
        XCTAssertEqual(appState["minutes"], "30")

        // 3. Stale base version (11 != 12) -> dropped!
        let staleVer = WidgetActionFenceToken(opGeneration: 1, appId: "app_focus", expectedVersion: 11)
        XCTAssertFalse(
            coordinator.commitAsyncCompletion(
                fence: staleVer,
                committedState: ["minutes": "777"],
                appState: &appState
            )
        )
        XCTAssertEqual(appState["minutes"], "30")

        // 4. Matching triple fence commits cleanly and advances version to 13!
        XCTAssertTrue(
            coordinator.commitAsyncCompletion(
                fence: validFence,
                committedState: ["minutes": "30", "saved": "true"],
                appState: &appState
            )
        )
        XCTAssertEqual(coordinator.activeVersion, 13)
        XCTAssertEqual(appState["saved"], "true")

        // 5. Duplicate replay of validFence now fails because activeVersion is 13 != 12!
        XCTAssertFalse(
            coordinator.commitAsyncCompletion(
                fence: validFence,
                committedState: ["minutes": "0"],
                appState: &appState
            )
        )
        XCTAssertEqual(appState["minutes"], "30")
    }

    @MainActor
    func testP1_8_FencedWidgetActionCoordinatorRollsBackOptimisticWidgetStateOnAsyncFailure() async {
        let coordinator = FencedWidgetActionCoordinator(appId: "app_budget", version: 4)
        var backingState: [String: String] = ["limit": "500", "toggle_lock": "false"]
        let binding = Binding<[String: String]>(
            get: { backingState },
            set: { backingState = $0 }
        )

        let committed = await coordinator.executeFencedAsyncAction(
            actionId: "update_limit",
            optimisticPatch: ["limit": "999999", "toggle_lock": "true"],
            appState: binding
        ) { fence in
            // During in-flight execution, optimistic patch is visible:
            XCTAssertEqual(fence.expectedVersion, 4)
            throw SelfwareCoreError.backendError("SWL NumericRange guardrail tripped")
        }

        XCTAssertFalse(committed)
        XCTAssertEqual(backingState["limit"], "500", "Optimistic mutation must roll back on async failure")
        XCTAssertEqual(backingState["toggle_lock"], "false")
        XCTAssertEqual(coordinator.activeVersion, 4, "Version must not advance on failed action")
        XCTAssertEqual(coordinator.pendingSnapshotCount, 0)
        XCTAssertTrue(coordinator.lastRollbackReason?.contains("NumericRange") == true)
    }

    // MARK: - 10. Full ControlPlaneView & ModelManagerView Rendering Smoke Across iPhone & 13" iPad

    @MainActor
    func testControlPlaneAndModelManagerRenderCleanlyOnIphoneAndIpadViewports() throws {
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-render-smoke-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let policy = AirGapTransferPolicyController(initialHardLocked: true)
        let store = ControlPlaneStore(transferPolicy: policy)
        store.livePendingApprovals = [makeValidLiveApproval()]
        let installer = LocalModelInstaller(modelsDirectory: tempDir, transferPolicy: policy)

        for (width, sizeClass) in [(390.0, UserInterfaceSizeClass.compact), (992.0, UserInterfaceSizeClass.regular)] {
            let controlView = ControlPlaneModalSheetView(
                store: store,
                airGapHardLock: true,
                onClose: {}
            )
            .frame(width: width, height: 820)
            .environment(\.horizontalSizeClass, sizeClass)
            .environment(\.colorScheme, .dark)

            let controlRenderer = ImageRenderer(content: controlView)
            controlRenderer.scale = 1.0
            XCTAssertNotNil(controlRenderer.cgImage, "ControlPlaneModalSheetView failed render at width \(width)")

            let modelsView = ModelManagerView(
                installer: installer,
                airGapHardLock: true,
                jetsamTier: .ram8GBPlus,
                activeBackendLabel: "NEURAL LIVE (METAL)",
                measuredTokensPerSec: 41.8,
                onReloadModels: {},
                onClose: {}
            )
            .frame(width: width, height: 820)
            .environment(\.horizontalSizeClass, sizeClass)
            .environment(\.colorScheme, .dark)

            let modelsRenderer = ImageRenderer(content: modelsView)
            modelsRenderer.scale = 1.0
            XCTAssertNotNil(modelsRenderer.cgImage, "ModelManagerView failed render at width \(width)")
        }
    }

    // MARK: - 11. P0 #1: Real DCAppAttestService Platform Attestation & Honest Fail-Closed Behavior

    private struct UnsupportedMockAppAttestProvider: AppAttestProviding {
        var isSupported: Bool { false }
        func generateAndAttestKey(clientDataHash: Data, clientDataJson: String) async throws -> AppleAppAttestArtifact {
            throw MeshProtocolError.appAttestUnsupported("Mock runtime does not support DCAppAttestService")
        }
    }

    private struct DeterministicMockAppAttestProvider: AppAttestProviding {
        let keyId: String
        let attestationObject: Data
        var isSupported: Bool { true }

        func generateAndAttestKey(clientDataHash: Data, clientDataJson: String) async throws -> AppleAppAttestArtifact {
            let expected = Data(SHA256.hash(data: Data(clientDataJson.utf8)))
            guard clientDataHash.count == 32, clientDataHash == expected else {
                throw MeshProtocolError.appAttestFailed("clientDataHash != SHA256(canonicalClientDataJson)")
            }
            return AppleAppAttestArtifact(
                keyId: keyId,
                attestationObjectBase64: attestationObject.base64EncodedString(),
                clientDataJson: clientDataJson,
                clientDataSha256Hex: MeshHexCodec.encodeHex(clientDataHash)
            )
        }
    }

    private struct DeterministicEnclaveKeyProvider: BiometricEnclaveKeyProviding {
        let privateKey: P256.Signing.PrivateKey
        let provenance: KeyOriginProvenance
        let modality: String

        func enrollAndSignBiometricChallenge(
            reason: String,
            buildChallenge: @Sendable (String, String, String) throws -> Data
        ) async throws -> (
            provenance: KeyOriginProvenance,
            modality: String,
            p256PublicKeyX963Hex: String,
            p256PublicKeyDerHex: String,
            signatureDer: Data
        ) {
            _ = reason
            let x963Hex = MeshHexCodec.encodeHex(privateKey.publicKey.x963Representation)
            let derHex = MeshHexCodec.encodeHex(privateKey.publicKey.derRepresentation)
            let challengeData = try buildChallenge(x963Hex, derHex, modality)
            let sig = try privateKey.signature(for: challengeData)
            return (
                provenance: provenance,
                modality: modality,
                p256PublicKeyX963Hex: x963Hex,
                p256PublicKeyDerHex: derHex,
                signatureDer: sig.derRepresentation
            )
        }
    }

    func testP0_1_AppAttestUnsupportedFailsClosedHonestlyWithoutSelfSignedRootFabrication() async {
        let key = P256.Signing.PrivateKey()
        let manager = SecureEnclaveBiometricKeyManager(
            keyTag: "design.selfware.tests.p01.unsupported",
            appAttestProvider: UnsupportedMockAppAttestProvider(),
            enclaveKeyProvider: DeterministicEnclaveKeyProvider(
                privateKey: key,
                provenance: .secureEnclaveHardware,
                modality: "face_id"
            ),
            appAttestAppId: "A1B2C3D4E5.design.selfware.substrate"
        )

        do {
            _ = try await manager.enrollHardwareBiometricKey(
                deviceId: "ios-selfware-mobile",
                timestampMs: 1_765_900_000_000,
                challengeNonceHex: "0123456789abcdef0123456789abcdef"
            )
            XCTFail("Expected unsupported DCAppAttestService runtime to fail closed without self-signed root fabrication")
        } catch let err as MeshProtocolError {
            if case .appAttestUnsupported = err {
                // Expected honest fail-closed error
            } else {
                XCTFail("Expected .appAttestUnsupported, got \(err)")
            }
        } catch {
            XCTFail("Unexpected error type: \(error)")
        }

        // Legacy self-signed enrollment format must also be rejected fail-closed by verifyPlatformAppAttestBinding.
        let x963Hex = MeshHexCodec.encodeHex(key.publicKey.x963Representation)
        let derHex = MeshHexCodec.encodeHex(key.publicKey.derRepresentation)
        let transcript = "selfware-legacy-self-signed"
        let sigHex = MeshHexCodec.encodeHex((try? key.signature(for: Data(transcript.utf8)).derRepresentation) ?? Data())
        let selfSignedEnrollment = BiometricHardwareEnrollment(
            keyTag: "legacy-self-signed",
            provenance: .secureEnclaveHardware,
            p256PublicKeyX963Hex: x963Hex,
            p256PublicKeyDerHex: derHex,
            attestationFormat: "self_signed_root_v1",
            biometricEnrollmentSignatureHex: sigHex,
            attestationChallengeTranscript: transcript,
            biometricModality: "face_id"
        )
        XCTAssertThrowsError(
            try selfSignedEnrollment.verifyPlatformAppAttestBinding(
                expectedDeviceId: "ios-selfware-mobile",
                expectedPlatform: "ios"
            )
        )
    }

    func testP0_1_DeterministicAppAttestAndEnclaveProvidersBindCanonicalClientDataAndEnvelopeFields() async throws {
        let key = P256.Signing.PrivateKey()
        let fakeCborAttest = Data([0xA3, 0x63, 0x66, 0x6D, 0x74, 0x6E, 0x61, 0x70, 0x70, 0x6C, 0x65, 0x2D, 0x61, 0x70, 0x70, 0x61, 0x74, 0x74, 0x65, 0x73, 0x74])
        let manager = SecureEnclaveBiometricKeyManager(
            keyTag: "design.selfware.tests.p01.attested",
            appAttestProvider: DeterministicMockAppAttestProvider(
                keyId: "apple-app-attest-key-id-001",
                attestationObject: fakeCborAttest
            ),
            enclaveKeyProvider: DeterministicEnclaveKeyProvider(
                privateKey: key,
                provenance: .secureEnclaveHardware,
                modality: "face_id"
            ),
            appAttestAppId: "A1B2C3D4E5.design.selfware.substrate"
        )

        let nonceHex = "deadbeefcafebabe0123456789abcdef"
        let enrollment = try await manager.enrollHardwareBiometricKey(
            deviceId: "ios-selfware-mobile",
            timestampMs: 1_765_900_123_000,
            challengeNonceHex: nonceHex
        )

        XCTAssertEqual(enrollment.attestationFormat, "apple_app_attest_cbor_v1")
        XCTAssertEqual(enrollment.appAttestKeyId, "apple-app-attest-key-id-001")
        XCTAssertEqual(enrollment.appAttestObjectB64, fakeCborAttest.base64EncodedString())
        XCTAssertEqual(enrollment.challengeNonceHex, nonceHex)
        XCTAssertFalse(enrollment.biometricEnrollmentSignatureHex.isEmpty)

        let clientJson = try XCTUnwrap(enrollment.appAttestClientDataJson)
        let parsed = try XCTUnwrap(
            JSONSerialization.jsonObject(with: Data(clientJson.utf8)) as? [String: Any]
        )
        XCTAssertEqual(parsed["device_id"] as? String, "ios-selfware-mobile")
        XCTAssertEqual(parsed["platform"] as? String, "ios")
        XCTAssertEqual(parsed["biometric_pubkey_hex"] as? String, enrollment.p256PublicKeyX963Hex.lowercased())
        XCTAssertEqual(parsed["challenge_nonce_hex"] as? String, nonceHex)
        XCTAssertEqual(parsed["app_id"] as? String, enrollment.appAttestAppId)
        XCTAssertEqual(
            parsed["biometric_enrollment_signature_hex"] as? String,
            enrollment.biometricEnrollmentSignatureHex
        )
        XCTAssertNil(parsed["attestation_root_pubkey_hex"], "Must never attach fabricated self-signed root pubkey")

        try enrollment.verifyPlatformAppAttestBinding(
            expectedDeviceId: "ios-selfware-mobile",
            expectedPlatform: "ios"
        )
    }

    // MARK: - 12. P0 #2 & P0 #3: verifyForCommit (toctouVerified + Expiry), No String-Receipt Fallback, No nil Blocker

    @MainActor
    func testP0_2_VerifyForCommitRequiresToctouVerifiedAndTimeWindowAndCoordinatorHasNoNilBlocker() async throws {
        let nowMs = UInt64(Date().timeIntervalSince1970 * 1000)
        let payloadSha = MobilePendingApproval.computeCanonicalPayloadSha256(
            toolName: "shell_exec",
            diffOrPreview: "cargo test --lib"
        )
        let validApproval = MobilePendingApproval(
            approvalId: "appr_commit_01",
            toolName: "shell_exec",
            riskLabel: "[exec]",
            summary: "Run cargo test",
            diffOrPreview: "cargo test --lib",
            payloadSha256: payloadSha,
            biometricChallengeNonce: "11223344556677889900aabbccddeeff",
            createdAtMs: nowMs - 2_000,
            expiresAtMs: nowMs + 120_000,
            isLocalPreview: false
        )

        let verifyDevId = "ios-selfware-mobile"
        func signV2TestAck(
            approvalId: String,
            toctouMode: String,
            toctouVerified: Bool,
            decidedAtMs: UInt64
        ) throws -> String {
            let ws = (toctouMode == "workspace_files" && toctouVerified)
            let cl = ((toctouMode == "workspace_files" || toctouMode == "closure") && toctouVerified)
            let tx = MeshProtocolSchemas.buildDecideAckTranscript(
                approvalId: approvalId,
                deviceId: verifyDevId,
                decision: "once",
                permissionAnswer: "once",
                payloadSha256: payloadSha,
                toctouMode: toctouMode,
                toctouVerified: toctouVerified,
                workspaceToctouVerified: ws,
                closureToctouVerified: cl,
                idempotentReplay: false,
                hardwareAttestationVerified: true,
                decidedAtUnixMs: decidedAtMs,
                cloudBytesSent: 0
            )
            return MeshHexCodec.encodeHex(try testDesktopSigningKey.signature(for: Data(tx.utf8)))
        }

        // 1. toctouVerified == false MUST throw .toctouUnverified
        let unverifiedAck = MeshDecideAckEnvelope(
            status: "decided",
            approvalId: validApproval.approvalId,
            decision: "once",
            permissionAnswer: "once",
            payloadSha256: payloadSha,
            decidedByDeviceId: verifyDevId,
            toctouMode: "none",
            toctouVerified: false,
            biometricKeySignatureValid: true,
            hardwareAttestationVerified: true,
            biometricVerified: true,
            decidedAtUnixMs: nowMs,
            desktopPublicKeyHex: testDesktopPubkeyHex,
            desktopFingerprintHex: testDesktopFingerprintHex,
            desktopSignatureHex: try signV2TestAck(
                approvalId: validApproval.approvalId,
                toctouMode: "none",
                toctouVerified: false,
                decidedAtMs: nowMs
            ),
            cloudBytesSent: 0
        )
        XCTAssertThrowsError(
            try unverifiedAck.verifyForCommit(
                expectedApproval: validApproval,
                requestedDecision: "once",
                nowUnixMs: nowMs,
                expectedDesktopPubkeyHex: testDesktopPubkeyHex,
                deviceId: verifyDevId
            )
        ) { err in
            XCTAssertEqual(err as? MeshProtocolError, .toctouUnverified)
        }

        // 2. Expired approval (expiresAtMs <= nowMs) MUST throw .approvalExpired
        let expiredApproval = MobilePendingApproval(
            approvalId: "appr_expired_01",
            toolName: "shell_exec",
            riskLabel: "[exec]",
            summary: "Expired approval",
            diffOrPreview: "cargo test --lib",
            payloadSha256: payloadSha,
            biometricChallengeNonce: "ffeeddccbbaa99887766554433221100",
            createdAtMs: nowMs - 300_000,
            expiresAtMs: nowMs - 1_000,
            isLocalPreview: false
        )
        let expiredAck = MeshDecideAckEnvelope(
            status: "decided",
            approvalId: expiredApproval.approvalId,
            decision: "once",
            permissionAnswer: "once",
            payloadSha256: payloadSha,
            decidedByDeviceId: verifyDevId,
            toctouMode: "workspace_files",
            toctouVerified: true,
            biometricKeySignatureValid: true,
            hardwareAttestationVerified: true,
            biometricVerified: true,
            decidedAtUnixMs: nowMs,
            desktopPublicKeyHex: testDesktopPubkeyHex,
            desktopFingerprintHex: testDesktopFingerprintHex,
            desktopSignatureHex: try signV2TestAck(
                approvalId: expiredApproval.approvalId,
                toctouMode: "workspace_files",
                toctouVerified: true,
                decidedAtMs: nowMs
            ),
            cloudBytesSent: 0
        )
        XCTAssertThrowsError(
            try expiredAck.verifyForCommit(
                expectedApproval: expiredApproval,
                requestedDecision: "once",
                nowUnixMs: nowMs,
                expectedDesktopPubkeyHex: testDesktopPubkeyHex,
                deviceId: verifyDevId
            )
        ) { err in
            if case .approvalExpired = (err as? MeshProtocolError) {} else {
                XCTFail("Expected .approvalExpired, got \(err)")
            }
        }

        // 3. decidedAtUnixMs outside bounded skew (>= nowUnixMs + maxDecisionClockSkewMs) MUST throw .decisionTimestampOutOfWindow
        let longLivedApproval = MobilePendingApproval(
            approvalId: validApproval.approvalId,
            toolName: validApproval.toolName,
            riskLabel: validApproval.riskLabel,
            summary: validApproval.summary,
            diffOrPreview: validApproval.diffOrPreview,
            payloadSha256: payloadSha,
            biometricChallengeNonce: validApproval.biometricChallengeNonce,
            createdAtMs: nowMs - 2_000,
            expiresAtMs: nowMs + 900_000,
            isLocalPreview: false
        )
        let outOfWindowAck = MeshDecideAckEnvelope(
            status: "decided",
            approvalId: longLivedApproval.approvalId,
            decision: "once",
            permissionAnswer: "once",
            payloadSha256: payloadSha,
            decidedByDeviceId: verifyDevId,
            toctouMode: "workspace_files",
            toctouVerified: true,
            biometricKeySignatureValid: true,
            hardwareAttestationVerified: true,
            biometricVerified: true,
            decidedAtUnixMs: nowMs + 600_000,
            desktopPublicKeyHex: testDesktopPubkeyHex,
            desktopFingerprintHex: testDesktopFingerprintHex,
            desktopSignatureHex: try signV2TestAck(
                approvalId: longLivedApproval.approvalId,
                toctouMode: "workspace_files",
                toctouVerified: true,
                decidedAtMs: nowMs + 600_000
            ),
            cloudBytesSent: 0
        )
        XCTAssertThrowsError(
            try outOfWindowAck.verifyForCommit(
                expectedApproval: longLivedApproval,
                requestedDecision: "once",
                nowUnixMs: nowMs,
                expectedDesktopPubkeyHex: testDesktopPubkeyHex,
                deviceId: verifyDevId
            )
        ) { err in
            if case .decisionTimestampOutOfWindow = (err as? MeshProtocolError) {} else {
                XCTFail("Expected .decisionTimestampOutOfWindow, got \(err)")
            }
        }

        // 4. Bare {"ok":true,"status":"accepted"} or toctou_verified:false on live transport MUST NOT pop approval!
        let key = P256.Signing.PrivateKey()
        let policy = AirGapTransferPolicyController(initialHardLocked: false, initialLanControlUnlocked: true)
        let transport = SovereignLanPinnedTransport(
            transferPolicy: policy,
            resolver: { _ in ["192.168.1.42"] },
            protocolClasses: [MockSovereignLanUrlProtocol.self]
        )
        let store = ControlPlaneStore(
            transferPolicy: policy,
            transport: transport,
            hardwareApprovalSigner: { [weak self] appr, dec, note in
                try? self?.makeSignedHardwareAssertion(privateKey: key, approval: appr, decision: dec, modifyNote: note)
            }
        )
        try attachPairedApprovalTestClient(to: store, endpoint: "http://192.168.1.42:8080")
        store.livePendingApprovals = [validApproval]

        let secret = testSessionSecret
        MockSovereignLanUrlProtocol.configure { [weak self] req in
            let bareBody = Data(#"{"ok":true,"status":"accepted"}"#.utf8)
            let resp = self!.makeAuthenticatedHttpResponse(
                for: req,
                statusCode: 200,
                body: bareBody,
                secret: secret,
                approvalId: validApproval.approvalId,
                decision: "once"
            )
            return (resp, bareBody, nil)
        }
        let bareOutcome = await store.submitLiveApprovalDecision(
            for: validApproval,
            decision: "once",
            modifyNote: nil,
            airGapHardLock: false
        )
        if case .rejectedByServer = bareOutcome {} else {
            XCTFail("Bare receipt without verified MeshDecideAckEnvelope must be rejected, got \(bareOutcome)")
        }
        XCTAssertEqual(store.livePendingApprovals.count, 1, "Bare receipt must NEVER remove pending approval")
        XCTAssertNil(store.lastDecisionReceipt)

        // 5. SubstrateAppCoordinator exposes async submitRemoteApprovalDecision (no nil blocker!)
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-p02-coord-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }
        let coordinator = SubstrateAppCoordinator(
            modelsDirectory: tempDir.appendingPathComponent("models", isDirectory: true),
            vaultDirectory: tempDir.appendingPathComponent("vault", isDirectory: true),
            clientFactory: { _ in .failure(SelfwareCoreError.backendError("uninitialized test stub")) }
        )
        // Without a QR-pinned session, submitRemoteApprovalDecision reaches the real async mesh decision gate
        // and returns a typed failure (never silently dropping via a hardcoded nil closure).
        let unpinnedDecision = await coordinator.submitRemoteApprovalDecision(
            approval: validApproval,
            decision: "once"
        )
        if case .failure = unpinnedDecision {
            // Expected fail-closed error when unpinned / air-gapped
        } else {
            XCTFail("Expected fail-closed error when coordinator has no QR-pinned session")
        }
    }

    // MARK: - 13. P0 #3: Validated Per-Hop Hugging Face Redirects, Streaming expectedSizeBytes Cap & Serialized Writers

    func testP0_3_HuggingFaceRedirectValidatorEnforces3HopCapAllowlistHeaderStrippingDnsAndHardLock() throws {
        final class LockedFlag: @unchecked Sendable {
            private let lock = NSLock()
            private var value: Bool = false
            func get() -> Bool { lock.lock(); defer { lock.unlock() }; return value }
            func set(_ newValue: Bool) { lock.lock(); value = newValue; lock.unlock() }
        }
        let hardLocked = LockedFlag()
        let validator = HuggingFaceRedirectValidator(
            isHardLocked: { hardLocked.get() },
            dnsResolver: { host in
                switch host {
                case "huggingface.co":
                    return ["18.160.200.50"]
                case "cas-bridge.xethub.hf.co":
                    return ["18.160.200.51"]
                case "cdn-lfs.hf.co":
                    return ["18.160.200.52"]
                case "lfs.huggingface.co":
                    return ["18.160.200.53"]
                case "rebinding.hf.co":
                    return ["169.254.169.254"]
                case "private.hf.co":
                    return ["192.168.1.99"]
                default:
                    return ["93.184.216.34"]
                }
            }
        )

        let hop0Url = URL(string: "https://huggingface.co/unsloth/model/resolve/main/model.gguf")!
        let hop1Url = URL(string: "https://cas-bridge.xethub.hf.co/xet-bridge/12345")!
        let hop2Url = URL(string: "https://cdn-lfs.hf.co/repos/ab/cd/blob")!
        let hop3Url = URL(string: "https://lfs.huggingface.co/final/model.gguf")!
        let hop4Url = URL(string: "https://cdn-lfs-us-1.hf.co/overflow/model.gguf")!

        var req1 = URLRequest(url: hop1Url)
        req1.setValue("Bearer hf_secret_token", forHTTPHeaderField: "Authorization")
        req1.setValue("session=secret_cookie", forHTTPHeaderField: "Cookie")
        req1.setValue("secret_api_key", forHTTPHeaderField: "X-Api-Key")
        req1.setValue("mesh_secret", forHTTPHeaderField: "X-Selfware-Transcript-MAC")
        req1.setValue("huggingface.co", forHTTPHeaderField: "Host")
        req1.setValue("bytes=0-", forHTTPHeaderField: "Range")

        let resp302 = HTTPURLResponse(url: hop0Url, statusCode: 302, httpVersion: "HTTP/1.1", headerFields: nil)!
        let validated1 = try validator.validateRedirectHop(
            currentHopCount: 0,
            response: resp302,
            previousUrl: hop0Url,
            newRequest: req1
        )
        XCTAssertEqual(validated1.nextHopCount, 1)
        // Canonical HTTPS hostname preserved for TLS SNI + ServerTrust verification!
        XCTAssertEqual(validated1.sanitizedRequest.url?.host, "cas-bridge.xethub.hf.co")
        // Sensitive headers stripped across host change, non-sensitive Range header preserved!
        XCTAssertNil(validated1.sanitizedRequest.value(forHTTPHeaderField: "Authorization"))
        XCTAssertNil(validated1.sanitizedRequest.value(forHTTPHeaderField: "Cookie"))
        XCTAssertNil(validated1.sanitizedRequest.value(forHTTPHeaderField: "X-Api-Key"))
        XCTAssertNil(validated1.sanitizedRequest.value(forHTTPHeaderField: "X-Selfware-Transcript-MAC"))
        XCTAssertNil(validated1.sanitizedRequest.value(forHTTPHeaderField: "Host"))
        XCTAssertEqual(validated1.sanitizedRequest.value(forHTTPHeaderField: "Range"), "bytes=0-")

        // Hop 2 & Hop 3 succeed
        let resp307 = HTTPURLResponse(url: hop1Url, statusCode: 307, httpVersion: "HTTP/1.1", headerFields: nil)!
        let validated2 = try validator.validateRedirectHop(
            currentHopCount: validated1.nextHopCount,
            response: resp307,
            previousUrl: hop1Url,
            newRequest: URLRequest(url: hop2Url)
        )
        XCTAssertEqual(validated2.nextHopCount, 2)

        let resp308 = HTTPURLResponse(url: hop2Url, statusCode: 308, httpVersion: "HTTP/1.1", headerFields: nil)!
        let validated3 = try validator.validateRedirectHop(
            currentHopCount: validated2.nextHopCount,
            response: resp308,
            previousUrl: hop2Url,
            newRequest: URLRequest(url: hop3Url)
        )
        XCTAssertEqual(validated3.nextHopCount, 3)

        // 4th hop rejected with .tooManyRedirects(maxRedirects: 3)
        let resp4 = HTTPURLResponse(url: hop3Url, statusCode: 302, httpVersion: "HTTP/1.1", headerFields: nil)!
        XCTAssertThrowsError(
            try validator.validateRedirectHop(
                currentHopCount: validated3.nextHopCount,
                response: resp4,
                previousUrl: hop3Url,
                newRequest: URLRequest(url: hop4Url)
            )
        ) { err in
            XCTAssertEqual(err as? AirGapNetworkError, .tooManyRedirects(maxRedirects: 3))
        }

        // HTTP scheme downgrade rejected
        XCTAssertThrowsError(
            try validator.validateRedirectHop(
                currentHopCount: 0,
                response: resp302,
                previousUrl: hop0Url,
                newRequest: URLRequest(url: URL(string: "http://cdn-lfs.hf.co/model.gguf")!)
            )
        )

        // Untrusted host rejected
        XCTAssertThrowsError(
            try validator.validateRedirectHop(
                currentHopCount: 0,
                response: resp302,
                previousUrl: hop0Url,
                newRequest: URLRequest(url: URL(string: "https://evil-huggingface.co/model.gguf")!)
            )
        )

        // IMDS / RFC-1918 DNS rebinding on redirect hop rejected
        XCTAssertThrowsError(
            try validator.validateRedirectHop(
                currentHopCount: 0,
                response: resp302,
                previousUrl: hop0Url,
                newRequest: URLRequest(url: URL(string: "https://rebinding.hf.co/model.gguf")!)
            )
        ) { err in
            XCTAssertEqual(err as? AirGapNetworkError, .disallowedResolvedIp(host: "rebinding.hf.co", ip: "169.254.169.254"))
        }
        XCTAssertThrowsError(
            try validator.validateRedirectHop(
                currentHopCount: 0,
                response: resp302,
                previousUrl: hop0Url,
                newRequest: URLRequest(url: URL(string: "https://private.hf.co/model.gguf")!)
            )
        ) { err in
            XCTAssertEqual(err as? AirGapNetworkError, .disallowedResolvedIp(host: "private.hf.co", ip: "192.168.1.99"))
        }

        // Direct IP classifier checks across loopback, RFC-1918, CGNAT, IMDS, ULA, multicast, and public unicast
        for forbiddenIp in [
            "127.0.0.1", "10.0.0.1", "172.16.5.4", "192.168.1.1", "169.254.169.254",
            "100.64.0.1", "100.100.100.200", "224.0.0.1", "::1", "fc00::1", "fd00:ec2::254", "fe80::1",
        ] {
            XCTAssertFalse(
                HuggingFaceRedirectValidator.isGloballyRoutablePublicIp(forbiddenIp),
                "IP \(forbiddenIp) MUST be rejected on public HF download hops"
            )
        }
        XCTAssertTrue(HuggingFaceRedirectValidator.isGloballyRoutablePublicIp("18.160.200.50"))

        // Mid-redirect Air-Gap Hard Lock engagement rejected immediately
        hardLocked.set(true)
        XCTAssertThrowsError(
            try validator.validateRedirectHop(
                currentHopCount: 0,
                response: resp302,
                previousUrl: hop0Url,
                newRequest: URLRequest(url: hop1Url)
            )
        ) { err in
            XCTAssertEqual(err as? AirGapNetworkError, .cancelledByHardLock)
        }
    }

    func testP0_3_StreamingModelDownloadFollowsValidatedRedirectsEnforcesExpectedSizeAndSerializesWriters() async throws {
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-p03-dl-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let cfg = URLSessionConfiguration.ephemeral
        cfg.protocolClasses = [MockSovereignLanUrlProtocol.self]

        final class LockedOutcomesBox: @unchecked Sendable {
            private let lock = NSLock()
            private var items: [NetworkSocketOutcome] = []
            func append(_ outcome: NetworkSocketOutcome) {
                lock.lock(); items.append(outcome); lock.unlock()
            }
            func last() -> NetworkSocketOutcome? {
                lock.lock(); defer { lock.unlock() }; return items.last
            }
        }
        let outcomesBox = LockedOutcomesBox()
        let net = AirGapNetworkController(
            initiallyHardLocked: false,
            configuration: cfg,
            dnsResolver: { host in
                switch host {
                case "huggingface.co": return ["18.160.200.50"]
                case "cas-bridge.xethub.hf.co": return ["18.160.200.51"]
                case "cdn-lfs.hf.co": return ["18.160.200.52"]
                default: return ["18.160.200.53"]
                }
            },
            outcomeSink: { outcome in
                outcomesBox.append(outcome)
            }
        )

        let startUrl = URL(string: "https://huggingface.co/unsloth/test/resolve/main/test-q4.gguf")!
        let hop1Url = URL(string: "https://cas-bridge.xethub.hf.co/bridge/test-q4.gguf")!
        let hop2Url = URL(string: "https://cdn-lfs.hf.co/blob/test-q4.gguf")!
        let payload = Data("GGUF-VERIFIED-STREAM-PAYLOAD-32B".utf8)
        XCTAssertEqual(payload.count, 32)

        // 1. Valid 2-hop HTTPS redirect with exact expectedSizeBytes == 32 succeeds & records header-estimated TX
        MockSovereignLanUrlProtocol.configure { req in
            switch req.url?.host {
            case "huggingface.co":
                let r = HTTPURLResponse(
                    url: req.url!,
                    statusCode: 302,
                    httpVersion: "HTTP/1.1",
                    headerFields: ["Location": hop1Url.absoluteString]
                )!
                return (r, Data(), URLRequest(url: hop1Url))
            case "cas-bridge.xethub.hf.co":
                let r = HTTPURLResponse(
                    url: req.url!,
                    statusCode: 307,
                    httpVersion: "HTTP/1.1",
                    headerFields: ["Location": hop2Url.absoluteString]
                )!
                return (r, Data(), URLRequest(url: hop2Url))
            default:
                let r = HTTPURLResponse(
                    url: req.url!,
                    statusCode: 200,
                    httpVersion: "HTTP/1.1",
                    headerFields: ["Content-Length": "32"]
                )!
                return (r, payload, nil)
            }
        }

        let goodPart = tempDir.appendingPathComponent("good.gguf.part")
        let finishedData: Data = try await withCheckedThrowingContinuation { cont in
            do {
                _ = try net.startModelDownload(
                    modelId: "test-good",
                    url: startUrl,
                    expectedSizeBytes: 32,
                    partFileURL: goodPart,
                    callbacks: AirGapNetworkController.DownloadCallbacks(
                        onProgress: { _, _ in },
                        onFinishedFile: { url, rx in
                            XCTAssertEqual(rx, 32)
                            let bytes = (try? Data(contentsOf: url)) ?? Data()
                            cont.resume(returning: bytes)
                        },
                        onCompleteError: { err, _, _ in
                            cont.resume(throwing: err ?? AirGapNetworkError.transportFailed("unexpected nil error"))
                        }
                    )
                )
            } catch {
                cont.resume(throwing: error)
            }
        }
        XCTAssertEqual(finishedData, payload)
        let snap = net.telemetrySnapshot
        XCTAssertEqual(snap.modelDownloadRxBytes, 32)
        XCTAssertGreaterThan(snap.modelDownloadTxBytes, 0, "Model download HTTP request header/line TX across hops must be accounted")
        XCTAssertEqual(snap.txAccountingBasis, NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis)
        let lastOutcome = outcomesBox.last()
        XCTAssertEqual(lastOutcome?.txAccountingBasis, "estimated_headers_measured_body")

        // 2. Streaming payload exceeding expectedSizeBytes (33 > 32) immediately aborts and unlinks .part!
        let oversizedPayload = Data(repeating: 0x41, count: 64)
        MockSovereignLanUrlProtocol.configure { req in
            // Omit Content-Length so streaming chunk overflow path is exercised directly
            let r = HTTPURLResponse(url: req.url!, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: nil)!
            return (r, oversizedPayload, nil)
        }
        let overflowPart = tempDir.appendingPathComponent("overflow.gguf.part")
        let overflowErr: Error? = await withCheckedContinuation { cont in
            do {
                _ = try net.startModelDownload(
                    modelId: "test-overflow",
                    url: startUrl,
                    expectedSizeBytes: 32,
                    partFileURL: overflowPart,
                    callbacks: AirGapNetworkController.DownloadCallbacks(
                        onProgress: { _, _ in },
                        onFinishedFile: { _, _ in
                            cont.resume(returning: nil)
                        },
                        onCompleteError: { err, _, _ in
                            cont.resume(returning: err)
                        }
                    )
                )
            } catch {
                cont.resume(returning: error)
            }
        }
        XCTAssertNotNil(overflowErr, "Oversized stream MUST fail closed")
        XCTAssertFalse(
            FileManager.default.fileExists(atPath: overflowPart.path),
            "Oversized .part file MUST be immediately unlinked"
        )

        // 3. Final Content-Length mismatching expectedSizeBytes (99 != 32) immediately aborts and unlinks .part!
        MockSovereignLanUrlProtocol.configure { req in
            let r = HTTPURLResponse(
                url: req.url!,
                statusCode: 200,
                httpVersion: "HTTP/1.1",
                headerFields: ["Content-Length": "99"]
            )!
            return (r, payload, nil)
        }
        let badLenPart = tempDir.appendingPathComponent("badlen.gguf.part")
        let badLenErr: Error? = await withCheckedContinuation { cont in
            do {
                _ = try net.startModelDownload(
                    modelId: "test-badlen",
                    url: startUrl,
                    expectedSizeBytes: 32,
                    partFileURL: badLenPart,
                    callbacks: AirGapNetworkController.DownloadCallbacks(
                        onProgress: { _, _ in },
                        onFinishedFile: { _, _ in
                            cont.resume(returning: nil)
                        },
                        onCompleteError: { err, _, _ in
                            cont.resume(returning: err)
                        }
                    )
                )
            } catch {
                cont.resume(returning: error)
            }
        }
        XCTAssertNotNil(badLenErr, "Mismatched Content-Length MUST fail closed")
        XCTAssertFalse(
            FileManager.default.fileExists(atPath: badLenPart.path),
            "Mismatched Content-Length .part file MUST be immediately unlinked"
        )

        // 4. ModelInstallWriteCoordinator serializes concurrent writers targeting the same key (zero overlap)
        final class OverlapCounterBox: @unchecked Sendable {
            private let lock = NSLock()
            private var currentActive = 0
            private(set) var maxConcurrent = 0
            func enter() {
                lock.lock()
                currentActive += 1
                maxConcurrent = max(maxConcurrent, currentActive)
                lock.unlock()
            }
            func leave() {
                lock.lock()
                currentActive -= 1
                lock.unlock()
            }
        }
        let writeCoord = ModelInstallWriteCoordinator()
        let overlapBox = OverlapCounterBox()
        await withTaskGroup(of: Void.self) { group in
            for _ in 0..<4 {
                group.addTask {
                    await writeCoord.runSerialized(key: "/models/shared.gguf") {
                        overlapBox.enter()
                        try? await Task.sleep(nanoseconds: 10_000_000)
                        overlapBox.leave()
                    }
                }
            }
        }
        XCTAssertEqual(overlapBox.maxConcurrent, 1, "ModelInstallWriteCoordinator MUST strictly serialize writers on the same path")
    }

    // MARK: - 14. P1 #5: QR-Pinned Session Requirement, Single-Source Accounting, TLS SNI Preservation & Remove mTLS Claim

    @MainActor
    func testP1_5_QrPinnedSessionRequiredSingleSourceAccountingHttpsTlsSniPreservedAndMtlsClaimRemoved() async throws {
        // 1. Refuse session setup, polling, and approval decisions without QR-pinned desktopPubkeyHex
        let policy = AirGapTransferPolicyController(initialHardLocked: false, initialLanControlUnlocked: true)
        let transport = SovereignLanPinnedTransport(
            transferPolicy: policy,
            resolver: { _ in ["192.168.1.42"] },
            protocolClasses: [MockSovereignLanUrlProtocol.self]
        )
        let store = ControlPlaneStore(transferPolicy: policy, transport: transport)
        XCTAssertThrowsError(
            try store.setVerifiedPairedSession(
                endpoint: "http://192.168.1.42:8080",
                sessionSecret: testSessionSecret,
                desktopPubkeyHex: ""
            )
        ) { err in
            XCTAssertEqual(err as? SovereignLanTransportError, .missingQrPinnedSession)
        }
        let pollUnpinned = await store.refreshFromDesktopMeshAsync(airGapHardLock: false)
        XCTAssertEqual(pollUnpinned, .failure(.missingQrPinnedSession))

        // 2. Authoritative single-source LAN & egress-block accounting (never double-adds native ledger + socketTelemetry)
        let ledger = PrivacyLedger(
            privacyMode: .allowPrivateLanPairing,
            airGapLocked: false,
            cloudBytesSent: 0,
            lanBytesSent: 1_024,
            egressBlocks: 3,
            activeModels: []
        )
        let sock = SocketTelemetrySnapshot(
            lanTxBytes: 1_024,
            lanRxBytes: 2_048,
            modelDownloadTxBytes: 380,
            modelDownloadRxBytes: 4_096,
            txAccountingBasis: NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis,
            blockedRequests: 3,
            cancelledTasks: 0,
            activeTaskCount: 0,
            hardLocked: false
        )
        XCTAssertEqual(
            PrivacyLedgerView.singleSourceLanTxBytes(
                ledger: ledger,
                socketTelemetry: sock,
                isNativeLedgerBacked: true
            ),
            1_024,
            "Native-backed ledger MUST NOT double-add ledger.lanBytesSent + socketTelemetry.lanTxBytes (would be 2048)"
        )
        XCTAssertEqual(
            PrivacyLedgerView.singleSourceEgressBlocks(
                ledger: ledger,
                socketTelemetry: sock,
                isNativeLedgerBacked: true
            ),
            3,
            "Native-backed ledger MUST NOT double-add ledger.egressBlocks + socketTelemetry.blockedRequests (would be 6)"
        )

        // 3. Preserve canonical hostname in https://<hostname> URLs for TLS SNI + X.509 ServerTrust verification
        let httpsLanUrl = URL(string: "https://workstation.local:8443/api/mesh/approvals")!
        let httpsPlanResult = SovereignLanPinningValidator.validateAndResolve(
            url: httpsLanUrl,
            resolver: { _ in ["192.168.1.42"] }
        )
        guard case .success(let httpsPlan) = httpsPlanResult else {
            XCTFail("Expected https://workstation.local:8443 with RFC-1918 DNS to validate cleanly")
            return
        }
        XCTAssertEqual(
            httpsPlan.pinnedUrl.host,
            "workstation.local",
            "HTTPS URL.host MUST NEVER be rewritten to a raw IP literal so TLS SNI and X.509 hostname verification succeed"
        )
        XCTAssertEqual(httpsPlan.verifiedPrimaryIp, "192.168.1.42")
        let httpsReq = httpsPlan.makePinnedUrlRequest(method: "GET")
        XCTAssertNil(httpsReq.value(forHTTPHeaderField: "Host"), "HTTPS URLRequest relies on canonical URL authority for SNI")

        let net = AirGapNetworkController(
            initiallyHardLocked: false,
            dnsResolver: { _ in ["192.168.1.42"] }
        )
        let netResolved = try net.resolveAndPinMeshUrl(httpsLanUrl)
        XCTAssertEqual(netResolved.pinnedUrl.host, "workstation.local")
        XCTAssertEqual(netResolved.resolvedIp, "192.168.1.42")

        // 4. Unsupported "mTLS" claim removed across PrivacyMode & Info.plist
        XCTAssertFalse(PrivacyMode.allowPrivateLanPairing.displayName.localizedCaseInsensitiveContains("mTLS"))
        XCTAssertTrue(
            PrivacyMode.allowPrivateLanPairing.displayName.contains("RFC-1918 LAN Ed25519 + Hardware-Attested Pairing")
        )
        let infoPlistURL = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .appendingPathComponent("SelfwareSubstrateApp/Info.plist")
        if FileManager.default.fileExists(atPath: infoPlistURL.path) {
            let plistText = try String(contentsOf: infoPlistURL, encoding: .utf8)
            XCTAssertFalse(plistText.localizedCaseInsensitiveContains("mTLS"), "Info.plist must not claim unsupported mTLS")
            XCTAssertTrue(plistText.contains("RFC-1918 LAN Ed25519 + Hardware-Attested Pairing"))
        }
    }

    // MARK: - 15. P1/P2 #8: Transactional Privacy Rollback, Result ok/appId Validation & Voice TTS speechGeneration Fencing

    @MainActor
    func testP1_8_TransactionalPrivacyToggleRollbackMicroAppIdValidationAndVoiceSpeechGenerationFencing() {
        // 1. Transactional privacy/pairing toggle rolls back UI bindings, networkController, and transferPolicy on core failure
        let policy = AirGapTransferPolicyController(initialHardLocked: true, initialLanControlUnlocked: false)
        let net = AirGapNetworkController(initiallyHardLocked: true)
        var uiHardLock = true
        var uiLanPairing = false

        let failedCommit = PrivacyLedgerView.applyTransactionalPrivacyToggle(
            newHardLock: false,
            newLanPairingEnabled: true,
            airGapHardLock: &uiHardLock,
            sovereignLanPairingEnabled: &uiLanPairing,
            transferPolicy: policy,
            networkController: net,
            commitCoreTransition: { _ in false }
        )
        XCTAssertFalse(failedCommit)
        XCTAssertTrue(uiHardLock, "airGapHardLock MUST roll back to true when core transition fails")
        XCTAssertFalse(uiLanPairing, "sovereignLanPairingEnabled MUST roll back to false when core transition fails")
        XCTAssertTrue(net.isHardLocked, "AirGapNetworkController.isHardLocked MUST roll back to true")
        XCTAssertTrue(policy.airGapHardLocked, "AirGapTransferPolicyController.airGapHardLocked MUST roll back to true")
        XCTAssertFalse(policy.lanControlExplicitlyUnlocked)

        // Coordinator reinitializePrivacyMode also rolls back cleanly when clientFactory fails
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-p18-tx-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }
        let coordinator = SubstrateAppCoordinator(
            modelsDirectory: tempDir.appendingPathComponent("models", isDirectory: true),
            vaultDirectory: tempDir.appendingPathComponent("vault", isDirectory: true),
            airGapController: AirGapNetworkController(initiallyHardLocked: true),
            clientFactory: { _ in .failure(SelfwareCoreError.backendError("simulated core failure")) }
        )
        XCTAssertTrue(coordinator.airGapHardLock)
        XCTAssertFalse(coordinator.sovereignLanPairingEnabled)
        let transitioned = coordinator.reinitializePrivacyMode(.allowPrivateLanPairing)
        XCTAssertFalse(transitioned)
        XCTAssertTrue(coordinator.airGapHardLock, "Coordinator airGapHardLock must roll back on failed transition")
        XCTAssertFalse(coordinator.sovereignLanPairingEnabled, "Coordinator sovereignLanPairingEnabled must roll back")
        XCTAssertTrue(coordinator.airGapController.isHardLocked)

        // 2. Micro-app ID format validator rejects empty, path traversal, slashes, whitespace, leading punctuation, and >64 chars
        XCTAssertTrue(SubstrateAppCoordinator.isValidMicroAppId("app_pomodoro_01"))
        XCTAssertTrue(SubstrateAppCoordinator.isValidMicroAppId("focus-timer-v2"))
        for badId in [
            "",
            "   ",
            "../vault_escape",
            "app/../../etc",
            "-leading-dash",
            "_leading_underscore",
            "has space",
            " app_padded ",
            String(repeating: "a", count: 65),
        ] {
            XCTAssertFalse(
                SubstrateAppCoordinator.isValidMicroAppId(badId),
                "Malformed micro-app ID '\(badId)' MUST be rejected"
            )
        }

        // 3. Monotonic VoiceGuideEngine.speechGeneration fences superseded didFinish/didCancel callbacks
        let voice = VoiceGuideEngine()
        XCTAssertEqual(voice.speechGeneration, 0)

        voice.speakLocalReply("First utterance")
        let u1 = AVSpeechUtterance(string: "First utterance")
        let gen1 = voice.registerUtteranceForCurrentGeneration(u1, isFinal: true)
        XCTAssertEqual(gen1, 1)
        if case .speaking = voice.state {} else {
            XCTFail("Expected .speaking after first utterance, got \(voice.state)")
        }

        // Newer utterance supersedes utterance 1 and advances speechGeneration monotonically to 2
        voice.speakLocalReply("Second newer utterance")
        let u2 = AVSpeechUtterance(string: "Second newer utterance")
        let gen2 = voice.registerUtteranceForCurrentGeneration(u2, isFinal: true)
        XCTAssertEqual(gen2, 2)
        XCTAssertGreaterThan(gen2, gen1)

        // Late didCancel / didFinish callbacks from superseded utterance u1 MUST NOT reset .speaking of u2!
        voice.handleSpeechUtteranceDidCancel(u1)
        if case .speaking(let activeReply) = voice.state {
            XCTAssertTrue(activeReply.contains("Second newer utterance"))
        } else {
            XCTFail("Superseded didCancel MUST NOT clobber newer .speaking state, got \(voice.state)")
        }

        voice.handleSpeechUtteranceDidFinish(u1)
        if case .speaking(let activeReply) = voice.state {
            XCTAssertTrue(activeReply.contains("Second newer utterance"))
        } else {
            XCTFail("Superseded didFinish MUST NOT clobber newer .speaking state, got \(voice.state)")
        }

        // Current-generation didFinish from u2 cleanly transitions state to .idle!
        voice.handleSpeechUtteranceDidFinish(u2)
        XCTAssertEqual(voice.state, .idle)
    }

    // MARK: - 16. P0 #1, P0 #2 & P1 #8: Real Native FFI `sw_mobile_pair_lan_node` CBOR App Attest + Key Binding + Ack Persistence

    private static func derTlv(_ tag: UInt8, _ body: [UInt8]) -> [UInt8] {
        var out: [UInt8] = [tag]
        let len = body.count
        if len < 128 {
            out.append(UInt8(len))
        } else if len <= 0xFF {
            out.append(0x81)
            out.append(UInt8(len))
        } else {
            out.append(0x82)
            out.append(UInt8((len >> 8) & 0xFF))
            out.append(UInt8(len & 0xFF))
        }
        out.append(contentsOf: body)
        return out
    }

    private static func derUint(_ be: [UInt8]) -> [UInt8] {
        let firstNz = be.firstIndex(where: { $0 != 0 }) ?? max(0, be.count - 1)
        let stripped = Array(be[firstNz...])
        var body: [UInt8] = []
        if let first = stripped.first, (first & 0x80) != 0 {
            body.append(0x00)
        }
        body.append(contentsOf: stripped)
        return derTlv(0x02, body)
    }

    private static func derBitString(_ bytes: [UInt8]) -> [UInt8] {
        var body: [UInt8] = [0x00]
        body.append(contentsOf: bytes)
        return derTlv(0x03, body)
    }

    private static func derCommonNameDn(_ cn: String) -> [UInt8] {
        var attr = derTlv(0x06, [0x55, 0x04, 0x03])
        attr.append(contentsOf: derTlv(0x0C, Array(cn.utf8)))
        let seq = derTlv(0x30, attr)
        let set = derTlv(0x31, seq)
        return derTlv(0x30, set)
    }

    private static func derBasicConstraintsExt(isCa: Bool) -> [UInt8] {
        let bc = isCa ? derTlv(0x30, [0x01, 0x01, 0xFF]) : derTlv(0x30, [])
        var ext = derTlv(0x06, [0x55, 0x1D, 0x13])
        ext.append(contentsOf: [0x01, 0x01, 0xFF])
        ext.append(contentsOf: derTlv(0x04, bc))
        return derTlv(0x30, ext)
    }

    private static func derAppleAppAttestNonceExt(_ nonce32: [UInt8]) -> [UInt8] {
        let oct = derTlv(0x04, nonce32)
        let ctx1 = derTlv(0xA1, oct)
        let seq = derTlv(0x30, ctx1)
        var ext = derTlv(0x06, [0x2A, 0x86, 0x48, 0x86, 0xF7, 0x63, 0x64, 0x08, 0x02])
        ext.append(contentsOf: derTlv(0x04, seq))
        return derTlv(0x30, ext)
    }

    private static func buildP384SignedX509CertDer(
        serial: [UInt8],
        issuerCn: String,
        subjectCn: String,
        subjectSpkiDer: Data,
        extensionsDer: [[UInt8]],
        issuerKey: P384.Signing.PrivateKey,
        notBeforeGeneralizedTime: String = "20250101000000Z",
        notAfterGeneralizedTime: String = "20350101000000Z"
    ) throws -> [UInt8] {
        // ecdsa-with-SHA384 OID 1.2.840.10045.4.3.3
        let sigAlgSeq = derTlv(0x30, derTlv(0x06, [0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x03]))
        var tbsBody: [UInt8] = []
        tbsBody.append(contentsOf: derTlv(0xA0, derUint([2])))
        tbsBody.append(contentsOf: derUint(serial))
        tbsBody.append(contentsOf: sigAlgSeq)
        tbsBody.append(contentsOf: derCommonNameDn(issuerCn))
        var validity = derTlv(0x18, Array(notBeforeGeneralizedTime.utf8))
        validity.append(contentsOf: derTlv(0x18, Array(notAfterGeneralizedTime.utf8)))
        tbsBody.append(contentsOf: derTlv(0x30, validity))
        tbsBody.append(contentsOf: derCommonNameDn(subjectCn))
        tbsBody.append(contentsOf: subjectSpkiDer)
        if !extensionsDer.isEmpty {
            let flat = extensionsDer.flatMap { $0 }
            tbsBody.append(contentsOf: derTlv(0xA3, derTlv(0x30, flat)))
        }
        let tbsDer = derTlv(0x30, tbsBody)
        let sigDer = try issuerKey.signature(for: Data(tbsDer)).derRepresentation
        var certBody = tbsDer
        certBody.append(contentsOf: sigAlgSeq)
        certBody.append(contentsOf: derBitString(Array(sigDer)))
        return derTlv(0x30, certBody)
    }

    private static func cborHead(major: UInt8, len: Int) -> [UInt8] {
        if len < 24 {
            return [(major << 5) | UInt8(len)]
        } else if len <= 0xFF {
            return [(major << 5) | 24, UInt8(len)]
        } else if len <= 0xFFFF {
            return [(major << 5) | 25, UInt8((len >> 8) & 0xFF), UInt8(len & 0xFF)]
        } else {
            return [
                (major << 5) | 26,
                UInt8((len >> 24) & 0xFF),
                UInt8((len >> 16) & 0xFF),
                UInt8((len >> 8) & 0xFF),
                UInt8(len & 0xFF),
            ]
        }
    }

    private static func cborText(_ s: String) -> [UInt8] {
        let utf8 = Array(s.utf8)
        return cborHead(major: 3, len: utf8.count) + utf8
    }

    private static func cborBytes(_ b: [UInt8]) -> [UInt8] {
        cborHead(major: 2, len: b.count) + b
    }

    /// Canonical CBOR COSE_Key (`{1: 2, 3: -7, -1: 1, -2: x_32b, -3: y_32b}`) for an uncompressed P-256 X9.63 public key (`0x04 || x || y`).
    private static func cborCoseP256PublicKey(x963: Data) -> [UInt8] {
        let bytes = Array(x963)
        precondition(bytes.count == 65 && bytes[0] == 0x04, "Expected 65-byte uncompressed P-256 X9.63 key")
        let x32 = Array(bytes[1..<33])
        let y32 = Array(bytes[33..<65])
        var out: [UInt8] = []
        out.append(contentsOf: cborHead(major: 5, len: 5)) // map(5)
        out.append(contentsOf: [0x01, 0x02]) // 1 (kty): 2 (EC2)
        out.append(contentsOf: [0x03, 0x26]) // 3 (alg): -7 (ES256)
        out.append(contentsOf: [0x20, 0x01]) // -1 (crv): 1 (P-256)
        out.append(0x21) // -2 (x)
        out.append(contentsOf: cborBytes(x32))
        out.append(0x22) // -3 (y)
        out.append(contentsOf: cborBytes(y32))
        return out
    }

    /// Valid DER CMS ContentInfo (`0x30...`) wrapping PKCS#7 `signedData` (`1.2.840.113549.1.7.2`) for Apple App Attest `receipt`.
    private static func derCmsSignedDataReceipt(appId: String) -> [UInt8] {
        let pkcs7SignedDataOid: [UInt8] = [0x06, 0x09, 0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x02]
        let pkcs7DataOid: [UInt8] = [0x06, 0x09, 0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x01]
        let payloadOctets = derTlv(0x04, Array(appId.utf8))
        var encapContentInfo = pkcs7DataOid
        encapContentInfo.append(contentsOf: derTlv(0xA0, payloadOctets))
        var signedDataBody = derTlv(0x02, [0x01]) // CMSVersion = 1 (ASN.1 INTEGER)
        signedDataBody.append(contentsOf: derTlv(0x31, [])) // digestAlgorithms SET
        signedDataBody.append(contentsOf: derTlv(0x30, encapContentInfo)) // encapContentInfo SEQUENCE
        signedDataBody.append(contentsOf: derTlv(0x31, [])) // signerInfos SET
        let signedDataSeq = derTlv(0x30, signedDataBody)
        var contentInfo = pkcs7SignedDataOid
        contentInfo.append(contentsOf: derTlv(0xA0, signedDataSeq))
        return derTlv(0x30, contentInfo)
    }

    private struct RealCborX509AppAttestProvider: AppAttestProviding {
        let appId: String
        var aaguid: [UInt8] = Array("appattest\0\0\0\0\0\0\0".utf8)
        var shouldFailAssertion: Bool = false
        var returnEmptyAssertion: Bool = false
        let credKey = P256.Signing.PrivateKey()
        let appleInterKey = P384.Signing.PrivateKey()
        let appleRootKey = P384.Signing.PrivateKey()
        var isSupported: Bool { true }

        var keyIdBytes: [UInt8] {
            Array(SHA256.hash(data: credKey.publicKey.x963Representation))
        }

        var keyIdBase64: String {
            Data(keyIdBytes).base64EncodedString()
        }

        func generateAndAttestKey(
            clientDataHash: Data,
            clientDataJson: String
        ) async throws -> AppleAppAttestArtifact {
            let expectedHash = Data(SHA256.hash(data: Data(clientDataJson.utf8)))
            guard clientDataHash.count == 32, clientDataHash == expectedHash else {
                throw MeshProtocolError.appAttestFailed("clientDataHash mismatch")
            }

            let rootCert = try ControlPlaneP0P1SecurityTests.buildP384SignedX509CertDer(
                serial: [0x01, 0x01],
                issuerCn: "Apple App Attestation Root CA",
                subjectCn: "Apple App Attestation Root CA",
                subjectSpkiDer: appleRootKey.publicKey.derRepresentation,
                extensionsDer: [ControlPlaneP0P1SecurityTests.derBasicConstraintsExt(isCa: true)],
                issuerKey: appleRootKey
            )
            let interCert = try ControlPlaneP0P1SecurityTests.buildP384SignedX509CertDer(
                serial: [0x02, 0x02],
                issuerCn: "Apple App Attestation Root CA",
                subjectCn: "Apple App Attest CA 1",
                subjectSpkiDer: appleInterKey.publicKey.derRepresentation,
                extensionsDer: [ControlPlaneP0P1SecurityTests.derBasicConstraintsExt(isCa: true)],
                issuerKey: appleRootKey
            )

            let rpIdHash = Array(SHA256.hash(data: Data(appId.utf8)))
            var authData: [UInt8] = []
            authData.append(contentsOf: rpIdHash) // 32B rpIdHash
            authData.append(0x40) // flags: AT=1
            authData.append(contentsOf: [0x00, 0x00, 0x00, 0x00]) // signCount == 0
            authData.append(contentsOf: aaguid) // 16B AAGUID (production: "appattest\0\0\0\0\0\0\0")
            authData.append(contentsOf: [0x00, 0x20]) // credIdLen == 32
            authData.append(contentsOf: keyIdBytes) // 32B credentialId == SHA256(credPubX963) (ends at byte 87)
            // authData[87..]: CBOR COSE_Key matching `credCert`'s P-256 public key!
            let coseKeyBytes = ControlPlaneP0P1SecurityTests.cborCoseP256PublicKey(
                x963: credKey.publicKey.x963Representation
            )
            authData.append(contentsOf: coseKeyBytes)

            var nonceInput = Data(authData)
            nonceInput.append(clientDataHash)
            let expectedNonce = Array(SHA256.hash(data: nonceInput))

            let credCert = try ControlPlaneP0P1SecurityTests.buildP384SignedX509CertDer(
                serial: [0x03, 0x03],
                issuerCn: "Apple App Attest CA 1",
                subjectCn: "Apple App Attest Credential",
                subjectSpkiDer: credKey.publicKey.derRepresentation,
                extensionsDer: [
                    ControlPlaneP0P1SecurityTests.derBasicConstraintsExt(isCa: false),
                    ControlPlaneP0P1SecurityTests.derAppleAppAttestNonceExt(expectedNonce),
                ],
                issuerKey: appleInterKey
            )

            let cmsReceipt = ControlPlaneP0P1SecurityTests.derCmsSignedDataReceipt(appId: appId)
            var cbor: [UInt8] = []
            cbor.append(contentsOf: ControlPlaneP0P1SecurityTests.cborHead(major: 5, len: 3))
            cbor.append(contentsOf: ControlPlaneP0P1SecurityTests.cborText("fmt"))
            cbor.append(contentsOf: ControlPlaneP0P1SecurityTests.cborText("apple-appattest"))
            cbor.append(contentsOf: ControlPlaneP0P1SecurityTests.cborText("attStmt"))
            cbor.append(contentsOf: ControlPlaneP0P1SecurityTests.cborHead(major: 5, len: 2))
            cbor.append(contentsOf: ControlPlaneP0P1SecurityTests.cborText("x5c"))
            cbor.append(contentsOf: ControlPlaneP0P1SecurityTests.cborHead(major: 4, len: 3))
            cbor.append(contentsOf: ControlPlaneP0P1SecurityTests.cborBytes(credCert))
            cbor.append(contentsOf: ControlPlaneP0P1SecurityTests.cborBytes(interCert))
            cbor.append(contentsOf: ControlPlaneP0P1SecurityTests.cborBytes(rootCert))
            cbor.append(contentsOf: ControlPlaneP0P1SecurityTests.cborText("receipt"))
            cbor.append(contentsOf: ControlPlaneP0P1SecurityTests.cborBytes(cmsReceipt))
            cbor.append(contentsOf: ControlPlaneP0P1SecurityTests.cborText("authData"))
            cbor.append(contentsOf: ControlPlaneP0P1SecurityTests.cborBytes(authData))

            return AppleAppAttestArtifact(
                keyId: keyIdBase64,
                attestationObjectBase64: Data(cbor).base64EncodedString(),
                clientDataJson: clientDataJson,
                clientDataSha256Hex: MeshHexCodec.encodeHex(clientDataHash)
            )
        }

        func generateAssertion(keyId: String, clientDataHash: Data) async throws -> Data {
            if shouldFailAssertion {
                throw MeshProtocolError.appAttestFailed("simulated DCAppAttestService.generateAssertion failure")
            }
            if returnEmptyAssertion {
                return Data()
            }
            guard keyId == keyIdBase64, clientDataHash.count == 32 else {
                throw MeshProtocolError.appAttestFailed("assertion keyId or hash invalid")
            }
            var authData = Array(SHA256.hash(data: Data(appId.utf8)))
            authData.append(0x01)
            authData.append(contentsOf: [0x00, 0x00, 0x00, 0x01]) // signCount = 1
            var nonceIn = Data(authData)
            nonceIn.append(clientDataHash)
            let nonce = Data(SHA256.hash(data: nonceIn))
            let sigDer = Array(try credKey.signature(for: nonce).derRepresentation)
            var cbor: [UInt8] = []
            cbor.append(contentsOf: ControlPlaneP0P1SecurityTests.cborHead(major: 5, len: 2))
            cbor.append(contentsOf: ControlPlaneP0P1SecurityTests.cborText("signature"))
            cbor.append(contentsOf: ControlPlaneP0P1SecurityTests.cborBytes(sigDer))
            cbor.append(contentsOf: ControlPlaneP0P1SecurityTests.cborText("authenticatorData"))
            cbor.append(contentsOf: ControlPlaneP0P1SecurityTests.cborBytes(authData))
            return Data(cbor)
        }
    }

    func testP0_1_P0_2_RealNativeFfiPairLanNodeNestedAppAttestCborAndBiometricKeyBindSigMatchesDesktopContract() async throws {
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-p01-native-ffi-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = tempDir.appendingPathComponent("models", isDirectory: true)
        let vaultDir = tempDir.appendingPathComponent("vault", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.tests.p01.native.\(UUID().uuidString)",
            account: "vault_key"
        )
        defer { try? keychain.deleteKey(fallbackFileURL: SelfwareSubstrateClient.developmentFallbackKeyURL(in: vaultDir)) }

        let client = try SelfwareSubstrateClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .allowPrivateLanPairing
        )
        defer { client.close() }
        XCTAssertEqual(client.measuredBackupExcluded, true, "Vault and models directories must measure isExcludedFromBackup == true")

        let appId = "A1B2C3D4E5.design.selfware.substrate"
        let enclaveKey = P256.Signing.PrivateKey()
        let cborProvider = RealCborX509AppAttestProvider(appId: appId)
        let bioManager = SecureEnclaveBiometricKeyManager(
            keyTag: "design.selfware.tests.p01.se.\(UUID().uuidString)",
            lockDirectory: vaultDir,
            appAttestProvider: cborProvider,
            enclaveKeyProvider: DeterministicEnclaveKeyProvider(
                privateKey: enclaveKey,
                provenance: .secureEnclaveHardware,
                modality: "face_id"
            ),
            appAttestAppId: appId
        )

        let deviceId = "iphone-16-pro-native"
        let nowMs = UInt64(Date().timeIntervalSince1970 * 1000)
        let enrollment = try await bioManager.enrollHardwareBiometricKey(
            deviceId: deviceId,
            timestampMs: nowMs,
            challengeNonceHex: "a1b2c3d4e5f60718293a4b5c6d7e8f90"
        )
        XCTAssertEqual(enrollment.appAttestAppId, appId)

        let desktopKey = Curve25519.Signing.PrivateKey()
        let desktopPubHex = MeshHexCodec.encodeHex(desktopKey.publicKey.rawRepresentation)
        let desktopFpFull = SovereignLanTranscriptAuthenticator.sha256Hex(desktopKey.publicKey.rawRepresentation)
        let desktopFp16 = String(desktopFpFull.prefix(16))
        let pairingSecretHex = String(repeating: "5c", count: 32)
        let pairingUri =
            "selfware://mesh/pair?v=1&ep=http%3A%2F%2F192.168.1.42%3A7777&pk=\(desktopPubHex)&sec=\(pairingSecretHex)&fp=\(desktopFpFull)"

        // Call REAL native `sw_mobile_pair_lan_node` FFI (not a mock!)
        let handshake = try client.pairLanNode(
            pairingUri: pairingUri,
            deviceId: deviceId,
            deviceName: "Ivo iPhone 16 Pro",
            platform: "ios",
            timestampMs: nowMs,
            hardwareEnrollment: enrollment
        )

        // 1. Verify native Rust Ed25519 `biometric_key_bind_sig_hex` over `selfware-mesh-biometric-key-bind:v1:...`
        guard case .string(let bindSigHex) = handshake.requestBody["biometric_key_bind_sig_hex"],
              let bindSigBytes = MeshHexCodec.decodeHex(bindSigHex),
              let devicePkBytes = MeshHexCodec.decodeHex(handshake.devicePublicKeyHex)
        else {
            XCTFail("Missing biometric_key_bind_sig_hex or devicePublicKeyHex in native pairLanNode output")
            return
        }
        let deviceVerifyKey = try Curve25519.Signing.PublicKey(rawRepresentation: devicePkBytes)
        let expectedBindTx = MeshProtocolSchemas.buildBiometricKeyBindTranscript(
            deviceId: deviceId,
            devicePublicKeyHex: handshake.devicePublicKeyHex,
            biometricPubkeyHex: enrollment.p256PublicKeyX963Hex,
            timestampMs: handshake.timestampMs
        )
        XCTAssertTrue(
            deviceVerifyKey.isValidSignature(bindSigBytes, for: Data(expectedBindTx.utf8)),
            "Native Rust Ed25519 biometric_key_bind_sig_hex must cryptographically verify under device transport pubkey"
        )

        // 2. Verify nested `biometric_hardware_attestation` matches Desktop `DeviceMeshHub`'s `PairDeviceRequest` (and omits legacy flattened `biometric_p256_pubkey_hex`)
        XCTAssertNil(handshake.requestBody["biometric_p256_pubkey_hex"], "pairLanNode must NOT emit flattened top-level biometric_p256_pubkey_hex")
        guard case .object(let nestedHw) = handshake.requestBody["biometric_hardware_attestation"] else {
            XCTFail("Expected nested biometric_hardware_attestation object in requestBody")
            return
        }
        XCTAssertEqual(nestedHw["attestation_format"]?.stringValue, "apple_app_attest_cbor_v1")
        XCTAssertEqual(nestedHw["app_attest_app_id"]?.stringValue, appId)
        XCTAssertEqual(nestedHw["key_provenance"]?.stringValue, "secure_enclave")
        XCTAssertEqual(nestedHw["hardware_backed"]?.boolValue, true)
        XCTAssertEqual(nestedHw["app_attest_key_id"]?.stringValue, cborProvider.keyIdBase64)
        XCTAssertEqual(nestedHw["biometric_enrollment_signature_hex"]?.stringValue, enrollment.biometricEnrollmentSignatureHex)
        let wireClientJson = try XCTUnwrap(nestedHw["app_attest_client_data_json"]?.stringValue)
        let parsedWireCd = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(wireClientJson.utf8)) as? [String: Any])
        XCTAssertEqual(parsedWireCd["app_id"] as? String, appId)
        XCTAssertEqual(
            parsedWireCd["biometric_enrollment_signature_hex"] as? String,
            enrollment.biometricEnrollmentSignatureHex
        )

        // 3. P1 #8 bullet 1: Forged desktop ack MUST fail closed in `sw_mobile_record_network_outcome` and leave `desktopAckVerified == false`
        XCTAssertEqual(client.currentQrPinnedSession?.desktopAckVerified, false)
        XCTAssertThrowsError(
            try client.signMeshPollHeaders(endpoint: "http://192.168.1.42:7777", deviceId: deviceId, timestampMs: nowMs)
        )
        let forgedAckOutcome = NetworkSocketOutcome(
            purpose: "lan_pairing_verified",
            url: handshake.pairUrl,
            resolvedIp: "192.168.1.42",
            method: "POST",
            statusCode: 200,
            txBytes: 512,
            rxBytes: 256,
            blocked: false,
            hardLocked: false,
            deviceId: handshake.deviceId,
            devicePublicKeyHex: handshake.devicePublicKeyHex,
            timestampMs: handshake.timestampMs,
            desktopPublicKeyHex: desktopPubHex,
            desktopFingerprintHex: desktopFpFull,
            desktopSignatureHex: String(repeating: "ab", count: 64)
        )
        XCTAssertThrowsError(try client.recordNetworkOutcome(forgedAckOutcome)) { err in
            if case MeshProtocolError.desktopSignatureInvalid = err {} else {
                XCTFail("Expected desktopSignatureInvalid on forged desktop ack, got \(err)")
            }
        }
        XCTAssertEqual(client.currentQrPinnedSession?.desktopAckVerified, false)

        // 3b. CM-4/6: Truncated 16-hex `desktop_fingerprint_hex` MUST also fail closed even when Ed25519 signature is valid!
        let handshakeTruncFp = try client.pairLanNode(
            pairingUri: pairingUri,
            deviceId: deviceId,
            deviceName: "Ivo iPhone 16 Pro",
            platform: "ios",
            timestampMs: nowMs + 5,
            hardwareEnrollment: enrollment
        )
        let truncAckTx = MeshProtocolSchemas.buildPairedAckTranscript(
            deviceId: handshakeTruncFp.deviceId,
            devicePublicKeyHex: handshakeTruncFp.devicePublicKeyHex,
            timestampMs: handshakeTruncFp.timestampMs
        )
        let truncValidDesktopSig = try desktopKey.signature(for: Data(truncAckTx.utf8))
        let truncatedFpAckOutcome = NetworkSocketOutcome(
            purpose: "lan_pairing_verified",
            url: handshakeTruncFp.pairUrl,
            resolvedIp: "192.168.1.42",
            method: "POST",
            statusCode: 200,
            txBytes: 512,
            rxBytes: 256,
            blocked: false,
            hardLocked: false,
            deviceId: handshakeTruncFp.deviceId,
            devicePublicKeyHex: handshakeTruncFp.devicePublicKeyHex,
            timestampMs: handshakeTruncFp.timestampMs,
            desktopPublicKeyHex: desktopPubHex,
            desktopFingerprintHex: desktopFp16,
            desktopSignatureHex: MeshHexCodec.encodeHex(truncValidDesktopSig)
        )
        XCTAssertThrowsError(try client.recordNetworkOutcome(truncatedFpAckOutcome)) { err in
            if case MeshProtocolError.desktopSignatureInvalid = err {} else {
                XCTFail("Expected desktopSignatureInvalid on truncated 16-hex desktop_fingerprint_hex, got \(err)")
            }
        }
        XCTAssertEqual(client.currentQrPinnedSession?.desktopAckVerified, false)

        // 4a. CM-3 / Urgent Addendum P1 #1: Without an enrolled trusted root anchor matching the test P-384 Root CA,
        // `sw_mobile_pair_lan_node` stages `pending_desktop_root_verification` (`biometric_hardware_attested == false`)
        // and `decideRemoteApproval` MUST fail closed (`biometric_hardware_attestation_required`)!
        let unanchoredHandshake = try client.pairLanNode(
            pairingUri: pairingUri,
            deviceId: deviceId,
            deviceName: "Ivo iPhone 16 Pro",
            platform: "ios",
            timestampMs: nowMs + 8,
            hardwareEnrollment: enrollment
        )
        let unanchoredAckTx = MeshProtocolSchemas.buildPairedAckTranscript(
            deviceId: unanchoredHandshake.deviceId,
            devicePublicKeyHex: unanchoredHandshake.devicePublicKeyHex,
            timestampMs: unanchoredHandshake.timestampMs
        )
        let unanchoredDesktopSig = try desktopKey.signature(for: Data(unanchoredAckTx.utf8))
        _ = try client.recordNetworkOutcome(
            NetworkSocketOutcome(
                purpose: "lan_pairing_verified",
                url: unanchoredHandshake.pairUrl,
                resolvedIp: "192.168.1.42",
                method: "POST",
                statusCode: 200,
                txBytes: 512,
                rxBytes: 256,
                blocked: false,
                hardLocked: false,
                deviceId: unanchoredHandshake.deviceId,
                devicePublicKeyHex: unanchoredHandshake.devicePublicKeyHex,
                timestampMs: unanchoredHandshake.timestampMs,
                desktopPublicKeyHex: desktopPubHex,
                desktopFingerprintHex: desktopFpFull,
                desktopSignatureHex: MeshHexCodec.encodeHex(unanchoredDesktopSig)
            )
        )
        let unanchoredApproval = MobilePendingApproval(
            approvalId: "appr_unanchored_01",
            toolName: "shell_exec",
            riskLabel: "[executes command]",
            summary: "cargo check",
            diffOrPreview: "cargo check",
            payloadSha256: MobilePendingApproval.computeCanonicalPayloadSha256(
                toolName: "shell_exec",
                diffOrPreview: "cargo check"
            ),
            biometricChallengeNonce: "nonce_unanchored_approval_123456",
            createdAtMs: nowMs - 500,
            expiresAtMs: nowMs + 120_000,
            isLocalPreview: false
        )
        let unanchoredAssertion = try await bioManager.signApprovalAssertion(
            deviceId: deviceId,
            approval: unanchoredApproval,
            decision: "once",
            timestampMs: nowMs + 90
        )
        XCTAssertThrowsError(
            try client.decideRemoteApproval(
                approvalId: unanchoredApproval.approvalId,
                payloadSha256: unanchoredApproval.payloadSha256,
                decision: "once",
                biometricModality: unanchoredAssertion.biometricModality,
                deviceId: deviceId,
                endpoint: "http://192.168.1.42:7777",
                timestampMs: nowMs + 90,
                biometricChallengeNonce: unanchoredApproval.biometricChallengeNonce,
                hardwareAssertion: unanchoredAssertion
            ),
            "Unenrolled self-signed App Attest root must fail closed on decideRemoteApproval"
        )

        // 4b. Pre-enroll the trusted P-384 App Attest Root CA SPKI SHA-256 anchor (`00 || sha256(spki) || sha256(spki)`)
        // into `<vault>/mesh_biometric.enc` (`SWMV` v1 AES-256-GCM), re-stage `handshake2`, and verify valid desktop
        // Ed25519 ack with full 64-hex `desktopFpFull` enrolls the hardware key and persists `VaultPairedMeshSession`!
        do {
            let rootSpkiShaHex = SovereignLanTranscriptAuthenticator.sha256Hex(
                cborProvider.appleRootKey.publicKey.derRepresentation
            )
            let taggedRoot65Hex = "00" + rootSpkiShaHex + rootSpkiShaHex
            let enrolledRootJson: [String: Any] = [
                "device_id": deviceId,
                "platform": "ios",
                "algorithm": "p256_ecdsa_sha256",
                "key_provenance": "secure_enclave",
                "biometric_pubkey_uncompressed_hex": enrollment.p256PublicKeyX963Hex.lowercased(),
                "attestation_root_pubkey_uncompressed_hex": taggedRoot65Hex,
                "enrolled_at_ms": nowMs,
                "attestation_format": "apple_app_attest_cbor_v1",
                "last_app_attest_sign_count": 0,
            ]
            let plaintext = try JSONSerialization.data(withJSONObject: enrolledRootJson, options: [])
            var rawKey = try keychain.loadOrCreateKey32Serialized(in: vaultDir).key
            defer { rawKey.resetBytes(in: 0..<rawKey.count) }
            let symKey = SymmetricKey(data: rawKey)
            let nonce = AES.GCM.Nonce()
            let aad = Data("selfware-mobile:v1:_mesh_biometric:p256_enrollment".utf8)
            let sealed = try AES.GCM.seal(plaintext, using: symKey, nonce: nonce, authenticating: aad)
            var blob = Data("SWMV".utf8)
            blob.append(0x01)
            blob.append(Data(nonce))
            blob.append(sealed.ciphertext)
            blob.append(sealed.tag)
            try blob.write(to: vaultDir.appendingPathComponent("mesh_biometric.enc"), options: .atomic)
        }

        let handshake2 = try client.pairLanNode(
            pairingUri: pairingUri,
            deviceId: deviceId,
            deviceName: "Ivo iPhone 16 Pro",
            platform: "ios",
            timestampMs: nowMs + 10,
            hardwareEnrollment: enrollment
        )
        let validAckTx = MeshProtocolSchemas.buildPairedAckTranscript(
            deviceId: handshake2.deviceId,
            devicePublicKeyHex: handshake2.devicePublicKeyHex,
            timestampMs: handshake2.timestampMs
        )
        let validDesktopSig = try desktopKey.signature(for: Data(validAckTx.utf8))
        let validAckOutcome = NetworkSocketOutcome(
            purpose: "lan_pairing_verified",
            url: handshake2.pairUrl,
            resolvedIp: "192.168.1.42",
            method: "POST",
            statusCode: 200,
            txBytes: 512,
            rxBytes: 256,
            blocked: false,
            hardLocked: false,
            deviceId: handshake2.deviceId,
            devicePublicKeyHex: handshake2.devicePublicKeyHex,
            timestampMs: handshake2.timestampMs,
            desktopPublicKeyHex: desktopPubHex,
            desktopFingerprintHex: desktopFpFull,
            desktopSignatureHex: MeshHexCodec.encodeHex(validDesktopSig)
        )
        let postPairLedger = try client.recordNetworkOutcome(validAckOutcome)
        XCTAssertNotNil(postPairLedger)
        XCTAssertEqual(client.currentQrPinnedSession?.desktopAckVerified, true)

        // Verify `decideRemoteApproval` signs with P-256 + App Attest assertion (`app_attest_assertion_b64`)
        let liveApproval = MobilePendingApproval(
            approvalId: "appr_native_01",
            toolName: "shell_exec",
            riskLabel: "[executes command]",
            summary: "cargo check",
            diffOrPreview: "cargo check",
            payloadSha256: MobilePendingApproval.computeCanonicalPayloadSha256(
                toolName: "shell_exec",
                diffOrPreview: "cargo check"
            ),
            biometricChallengeNonce: "nonce_native_approval_1234567890",
            createdAtMs: nowMs - 500,
            expiresAtMs: nowMs + 120_000,
            isLocalPreview: false
        )
        let bioAssertion = try await bioManager.signApprovalAssertion(
            deviceId: deviceId,
            approval: liveApproval,
            decision: "once",
            timestampMs: nowMs + 100
        )
        XCTAssertNotNil(bioAssertion.appAttestAssertionB64)
        let decisionBundle = try client.decideRemoteApproval(
            approvalId: liveApproval.approvalId,
            payloadSha256: liveApproval.payloadSha256,
            decision: "once",
            biometricModality: bioAssertion.biometricModality,
            deviceId: deviceId,
            endpoint: "http://192.168.1.42:7777",
            timestampMs: nowMs + 100,
            biometricChallengeNonce: liveApproval.biometricChallengeNonce,
            hardwareAssertion: bioAssertion
        )
        XCTAssertEqual(
            decisionBundle.requestBody["app_attest_assertion_b64"]?.stringValue,
            bioAssertion.appAttestAssertionB64
        )

        // Close first client and reopen a second client against the same encrypted vault: paired session must persist!
        client.close()
        let reopenedClient = try SelfwareSubstrateClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .allowPrivateLanPairing
        )
        defer { reopenedClient.close() }
        XCTAssertEqual(reopenedClient.currentQrPinnedSession?.desktopAckVerified, true)
        XCTAssertEqual(reopenedClient.currentQrPinnedSession?.endpoint, "http://192.168.1.42:7777")
        await MainActor.run {
            let reopenedStore = ControlPlaneStore(
                networkController: AirGapNetworkController(initiallyHardLocked: false, nativeClient: reopenedClient),
                client: reopenedClient
            )
            XCTAssertTrue(reopenedStore.hasVerifiedQrPinnedSession)
            XCTAssertTrue(reopenedStore.isPairedOverLan)
        }
        let signedPoll = try reopenedClient.signMeshPollHeaders(
            endpoint: "http://192.168.1.42:7777",
            deviceId: deviceId,
            timestampMs: nowMs + 200
        )
        XCTAssertEqual(signedPoll.deviceId, deviceId)
        XCTAssertEqual(signedPoll.signatureHex.count, 128)
    }

    // MARK: - 17. P0 #3 & P1 #8: Signed Poll/Decide Envelopes & Operator `deny` Commit With `toctouVerified == false`

    func testP0_3_P1_8_SignedPollAndDecideEnvelopesAndOperatorDenyWithToctouFalse() throws {
        let desktopKey = Curve25519.Signing.PrivateKey()
        let desktopPubHex = MeshHexCodec.encodeHex(desktopKey.publicKey.rawRepresentation)
        let desktopFp = String(SovereignLanTranscriptAuthenticator.sha256Hex(desktopKey.publicKey.rawRepresentation).prefix(16))
        let deviceId = "ios-selfware-mobile"
        let nowMs = UInt64(Date().timeIntervalSince1970 * 1000)

        let card = MobilePendingApproval(
            approvalId: "appr_signed_01",
            toolName: "file_edit",
            riskLabel: "[writes workspace]",
            summary: "Edit src/lib.rs",
            diffOrPreview: "+ pub fn safe() {}",
            payloadSha256: MobilePendingApproval.computeCanonicalPayloadSha256(
                toolName: "file_edit",
                diffOrPreview: "+ pub fn safe() {}"
            ),
            biometricChallengeNonce: "nonce_signed_poll_1234567890",
            createdAtMs: nowMs - 1_000,
            expiresAtMs: nowMs + 120_000,
            isLocalPreview: false
        )
        let digest = MeshProtocolSchemas.computeApprovalsDigestSha256(approvals: [card])
        let pollTx = MeshProtocolSchemas.buildPollAckTranscript(
            deviceId: deviceId,
            requestTimestampMs: nowMs,
            polledAtUnixMs: nowMs + 15,
            count: 1,
            approvalsDigestSha256: digest
        )
        let pollSigHex = MeshHexCodec.encodeHex(try desktopKey.signature(for: Data(pollTx.utf8)))

        let validPoll = try MeshApprovalsPollEnvelope(
            approvals: [card],
            count: 1,
            polledAtUnixMs: nowMs + 15,
            approvalsDigestSha256: digest,
            desktopPublicKeyHex: desktopPubHex,
            desktopFingerprintHex: desktopFp,
            desktopSignatureHex: pollSigHex
        )
        XCTAssertNoThrow(
            try validPoll.verifyDesktopSignature(
                expectedDesktopPubkeyHex: desktopPubHex,
                deviceId: deviceId,
                requestTimestampMs: nowMs
            )
        )

        // Unsigned or forged poll envelope MUST fail closed
        let unsignedPoll = try MeshApprovalsPollEnvelope(approvals: [card], count: 1)
        XCTAssertThrowsError(
            try unsignedPoll.verifyDesktopSignature(
                expectedDesktopPubkeyHex: desktopPubHex,
                deviceId: deviceId,
                requestTimestampMs: nowMs
            )
        )

        // Operator `deny` with `toctouVerified == false` (`toctouMode == "none"`) MUST succeed once `verifyDesktopSignature` + hardware attestation succeed!
        let denyAtMs = nowMs + 40
        let denyTx = MeshProtocolSchemas.buildDecideAckTranscript(
            approvalId: card.approvalId,
            deviceId: deviceId,
            decision: "deny",
            permissionAnswer: "deny",
            payloadSha256: card.payloadSha256,
            toctouMode: "none",
            toctouVerified: false,
            workspaceToctouVerified: false,
            closureToctouVerified: false,
            idempotentReplay: false,
            hardwareAttestationVerified: true,
            decidedAtUnixMs: denyAtMs,
            cloudBytesSent: 0
        )
        let denySigHex = MeshHexCodec.encodeHex(try desktopKey.signature(for: Data(denyTx.utf8)))
        let signedDenyAck = MeshDecideAckEnvelope(
            status: "decided",
            idempotentReplay: false,
            approvalId: card.approvalId,
            decision: "deny",
            permissionAnswer: "deny",
            payloadSha256: card.payloadSha256,
            decidedByDeviceId: deviceId,
            toctouMode: "none",
            toctouVerified: false,
            workspaceToctouVerified: false,
            closureToctouVerified: false,
            biometricKeySignatureValid: true,
            hardwareAttestationVerified: true,
            biometricVerified: true,
            decidedAtUnixMs: denyAtMs,
            desktopPublicKeyHex: desktopPubHex,
            desktopFingerprintHex: desktopFp,
            desktopSignatureHex: denySigHex
        )
        XCTAssertNoThrow(
            try signedDenyAck.verifyForCommit(
                expectedApproval: card,
                requestedDecision: "deny",
                nowUnixMs: denyAtMs + 5,
                expectedDesktopPubkeyHex: desktopPubHex,
                deviceId: deviceId
            )
        )

        // Conversely, `"once"` with `toctouVerified == false` (`toctouMode == "none"`) MUST STILL fail closed even with a valid desktop signature!
        let onceBadTx = MeshProtocolSchemas.buildDecideAckTranscript(
            approvalId: card.approvalId,
            deviceId: deviceId,
            decision: "once",
            permissionAnswer: "once",
            payloadSha256: card.payloadSha256,
            toctouMode: "none",
            toctouVerified: false,
            workspaceToctouVerified: false,
            closureToctouVerified: false,
            idempotentReplay: false,
            hardwareAttestationVerified: true,
            decidedAtUnixMs: denyAtMs,
            cloudBytesSent: 0
        )
        let onceBadSigHex = MeshHexCodec.encodeHex(try desktopKey.signature(for: Data(onceBadTx.utf8)))
        let signedOnceWithoutToctou = MeshDecideAckEnvelope(
            status: "decided",
            idempotentReplay: false,
            approvalId: card.approvalId,
            decision: "once",
            permissionAnswer: "once",
            payloadSha256: card.payloadSha256,
            decidedByDeviceId: deviceId,
            toctouMode: "none",
            toctouVerified: false,
            workspaceToctouVerified: false,
            closureToctouVerified: false,
            biometricKeySignatureValid: true,
            hardwareAttestationVerified: true,
            biometricVerified: true,
            decidedAtUnixMs: denyAtMs,
            desktopPublicKeyHex: desktopPubHex,
            desktopFingerprintHex: desktopFp,
            desktopSignatureHex: onceBadSigHex
        )
        XCTAssertThrowsError(
            try signedOnceWithoutToctou.verifyForCommit(
                expectedApproval: card,
                requestedDecision: "once",
                nowUnixMs: denyAtMs + 5,
                expectedDesktopPubkeyHex: desktopPubHex,
                deviceId: deviceId
            )
        )
    }

    // MARK: - 18. P1 #6 & P1 #8: `SwMobileTokenCallbackV2` `Int32`, Reentrant `client.close()`, & Unavailable Cancel Error

    @MainActor
    func testP1_6_P1_8_Int32TokenCallbackCancellationReentrantCloseAndUnavailableCancelError() throws {
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-p16-reentrant-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = tempDir.appendingPathComponent("models", isDirectory: true)
        let vaultDir = tempDir.appendingPathComponent("vault", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.tests.p16.\(UUID().uuidString)",
            account: "vault_key"
        )
        defer { try? keychain.deleteKey(fallbackFileURL: SelfwareSubstrateClient.developmentFallbackKeyURL(in: vaultDir)) }

        let client = try SelfwareSubstrateClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .sovereignDeviceOnly
        )

        // 1. Int32 `0` return from `SwMobileTokenCallbackV2` halts immediately without committing partial state to vault
        var cancelCallbackCalls = 0
        XCTAssertThrowsError(
            try client.voiceCommandCancellable(
                transcript: "Create a private budget expense tracker",
                activeAppId: nil
            ) { _ in
                cancelCallbackCalls += 1
                return false // Trampoline returns Int32(0)
            }
        ) { err in
            XCTAssertEqual(err as? SelfwareCoreError, .operationCancelled)
        }
        XCTAssertEqual(cancelCallbackCalls, 1)
        XCTAssertTrue(try client.listMicroApps().isEmpty, "Cancelled streaming synthesis must not commit to vault")

        // 2. Int32 `1` return from `SwMobileTokenCallbackV2` continues streaming and commits v1 cleanly
        var okTokens = 0
        let builtBundle = try client.buildOrEditMicroApp(
            appId: "",
            voiceInstruction: "Create a private habit streak tracker"
        ) { _ in
            okTokens += 1
            return true // Trampoline returns Int32(1)
        }
        XCTAssertGreaterThanOrEqual(okTokens, 1)
        XCTAssertEqual(builtBundle.version, 1)

        // 3. Reentrant `client.close()` inside an active streaming callback MUST NOT deadlock or UAF!
        var sawDeferredInsideCallback = false
        var postCloseProbeFailedClosed = false
        XCTAssertThrowsError(
            try client.buildOrEditMicroApp(
                appId: builtBundle.appId,
                voiceInstruction: "Add a weekly summary chart"
            ) { _ in
                client.close()
                sawDeferredInsideCallback = client.isClosingDeferred
                do {
                    _ = try client.probeDevice()
                } catch {
                    postCloseProbeFailedClosed = true
                }
                return true
            }
        )
        XCTAssertTrue(sawDeferredInsideCallback, "close() inside active token callback must defer sw_mobile_destroy until outermost FFI scope exits")
        XCTAssertTrue(postCloseProbeFailedClosed, "Touching client after reentrant close() must fail closed")
        XCTAssertTrue(client.isHandleClosed, "Deferred sw_mobile_destroy must finalize as soon as outermost FFI call unwinds")
        XCTAssertEqual(client.cancelOperation(0), -1, "Closed handle must return -1 for cancelOperation")

        // 4. Unavailable native cancellation (`client == nil` or closed handle) surfaces explicit error, NEVER green cancelled status!
        let store = ControlPlaneStore(client: nil)
        store.beginActiveOperation(id: 77)
        XCTAssertThrowsError(try store.cancelActiveNativeOperation()) { err in
            if case SelfwareCoreError.cancellationUnavailable = err {} else {
                XCTFail("Expected SelfwareCoreError.cancellationUnavailable, got \(err)")
            }
        }
        store.togglePauseKillSwitch()
        XCTAssertTrue(store.isOperationActive, "Operation must remain unconfirmed when native cancellation is unavailable")
        XCTAssertNotNil(store.lastDecisionError, "Unavailable cancellation must populate guardrail error")
    }

    // MARK: - 19. P1 #5 & P1 #8: Mode Fence, Hard-Lock Sweep, Download TX, Real Socket Peer IP, Backup Exclusion & Thermal Clamp

    @MainActor
    func testP1_5_P1_8_ModeTransitionFenceHardLockGatekeeperDownloadTxRealSocketPeerIpBackupExclusionAndThermalReadiness() async throws {
        // 1. Monotonic `modeTransitionGeneration` fences preview/live transitions
        let policy = AirGapTransferPolicyController(initialHardLocked: false, initialLanControlUnlocked: true)
        let store = ControlPlaneStore(transferPolicy: policy)
        let gen0 = store.modeTransitionGeneration
        store.setPreviewMode(true)
        XCTAssertEqual(store.modeTransitionGeneration, gen0 + 1)
        store.setPreviewMode(false)
        XCTAssertEqual(store.modeTransitionGeneration, gen0 + 2)

        // 2. Hard-Lock gatekeeper blocks `DeviceLibraryAndEndpointProbeView.probeHttpsHead` & `SocialAirlockBridge.pullAuthorizedGet`
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-p15-gate-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = tempDir.appendingPathComponent("models", isDirectory: true)
        let vaultDir = tempDir.appendingPathComponent("vault", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.tests.p15.\(UUID().uuidString)",
            account: "vault_key"
        )
        defer { try? keychain.deleteKey(fallbackFileURL: SelfwareSubstrateClient.developmentFallbackKeyURL(in: vaultDir)) }

        let client = try SelfwareSubstrateClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .sovereignDeviceOnly
        )
        defer { client.close() }

        let dedicatedPolicy = AirGapPolicyController(initialHardLocked: true, initialLanControlUnlocked: false)
        let probeBlocked = DeviceLibraryAndEndpointProbeView.probeHttpsHead(
            "https://huggingface.co",
            policyController: dedicatedPolicy,
            client: client
        )
        XCTAssertEqual(probeBlocked["reachable"] as? Bool, false)
        XCTAssertEqual(probeBlocked["blocked"] as? Bool, true)
        XCTAssertEqual(probeBlocked["error"] as? String, "air_gap_hard_locked")

        let socialBridge = SocialAirlockBridge(policyController: dedicatedPolicy)
        do {
            _ = try await socialBridge.pullAuthorizedGet(
                client: client,
                grantId: "grant_blocked",
                url: "https://huggingface.co/feed.xml"
            )
            XCTFail("SocialAirlockBridge.pullAuthorizedGet must refuse under Air-Gap Hard Lock")
        } catch {
            XCTAssertEqual(error as? AirGapNetworkError, .hardLockEngaged)
        }

        // 3a. P0 #4 / #10 Sticky Air-Gap Hard Lock (`crates/selfware-mobile/src/ffi.rs:24248`):
        // Once hard-locked in section 2 above, socket outcomes on `client` MUST NOT reopen the verified download window!
        let mockCfg = URLSessionConfiguration.ephemeral
        mockCfg.protocolClasses = [MockSovereignLanUrlProtocol.self]
        let stickyHardLockedDlController = AirGapNetworkController(
            initiallyHardLocked: false,
            configuration: mockCfg,
            dnsResolver: { _ in ["18.160.200.50"] },
            nativeClient: client
        )
        let catalogItem = MobileModelCatalogItem.defaultCohort[0]
        MockSovereignLanUrlProtocol.configure { req in
            let resp = HTTPURLResponse(url: req.url!, statusCode: 404, httpVersion: "HTTP/1.1", headerFields: nil)!
            return (resp, Data(), nil)
        }
        let stickyDlDone = expectation(description: "Sticky hard-locked handle refuses unblocked download TX accrual")
        _ = try stickyHardLockedDlController.startModelDownload(
            modelId: catalogItem.id,
            url: catalogItem.downloadURL,
            expectedSizeBytes: nil,
            callbacks: AirGapNetworkController.DownloadCallbacks(
                onProgress: { _, _ in },
                onFinishedFile: { _, _ in },
                onCompleteError: { _, _, _ in stickyDlDone.fulfill() }
            )
        )
        await fulfillment(of: [stickyDlDone], timeout: 3.0)
        let stickyHardLockedLedger = try client.privacyLedger()
        XCTAssertTrue(stickyHardLockedLedger.airGapLocked, "Sticky Air-Gap Hard Lock must remain engaged")
        XCTAssertEqual(
            stickyHardLockedLedger.verifiedDownloadBytesSent,
            0,
            "Sticky hard-locked handle must keep verifiedDownloadBytesSent == 0"
        )

        // 3b. On a separate fresh `allowPrivateLanPairing` handle (`crates/selfware-mobile/src/ffi.rs:24303`),
        // non-blocked model-download HTTP request TX is persisted in `PrivacyLedger` (`"estimated"` header-only GET basis).
        let dlVaultDir = tempDir.appendingPathComponent("vault_dl_tx", isDirectory: true)
        let dlModelsDir = tempDir.appendingPathComponent("models_dl_tx", isDirectory: true)
        let dlKeychain = SelfwareKeychainVaultKey(
            service: "design.selfware.tests.p15.dl.\(UUID().uuidString)",
            account: "vault_key"
        )
        defer { try? dlKeychain.deleteKey(fallbackFileURL: SelfwareSubstrateClient.developmentFallbackKeyURL(in: dlVaultDir)) }
        let dlClient = try SelfwareSubstrateClient(
            modelsDirectory: dlModelsDir,
            vaultDirectory: dlVaultDir,
            keychain: dlKeychain,
            privacyMode: .allowPrivateLanPairing
        )
        defer { dlClient.close() }
        let dlController = AirGapNetworkController(
            initiallyHardLocked: false,
            configuration: mockCfg,
            dnsResolver: { _ in ["18.160.200.50"] },
            nativeClient: dlClient
        )
        let dlDone = expectation(description: "Catalog model download completed with 404 after request TX persisted")
        _ = try dlController.startModelDownload(
            modelId: catalogItem.id,
            url: catalogItem.downloadURL,
            expectedSizeBytes: nil,
            callbacks: AirGapNetworkController.DownloadCallbacks(
                onProgress: { _, _ in },
                onFinishedFile: { _, _ in },
                onCompleteError: { _, _, _ in dlDone.fulfill() }
            )
        )
        await fulfillment(of: [dlDone], timeout: 3.0)
        let ledgerAfterDl = try dlClient.privacyLedger()
        XCTAssertGreaterThan(
            ledgerAfterDl.verifiedDownloadBytesSent,
            0,
            "Model download HTTP request TX must be persisted in PrivacyLedger on non-hard-locked handle"
        )
        // P1 #6: Header-only GET download (`estimated_header_tx_bytes > 0`, `measured_body_tx_bytes == 0`)
        // honestly reports `"estimated"` basis in Rust (rising to `"estimated_headers_measured_body"` when body TX > 0).
        XCTAssertEqual(ledgerAfterDl.txAccountingBasis, "estimated")

        // 4. Real TCP loopback socket `URLSessionTaskTransactionMetrics.remoteAddress` verification + mismatch fail-closed
        let listenFd = Darwin.socket(AF_INET, SOCK_STREAM, 0)
        XCTAssertGreaterThanOrEqual(listenFd, 0)
        defer { if listenFd >= 0 { _ = Darwin.close(listenFd) } }
        var reuse: Int32 = 1
        _ = Darwin.setsockopt(listenFd, SOL_SOCKET, SO_REUSEADDR, &reuse, socklen_t(MemoryLayout<Int32>.size))
        var sin = Darwin.sockaddr_in()
        sin.sin_len = UInt8(MemoryLayout<Darwin.sockaddr_in>.size)
        sin.sin_family = sa_family_t(AF_INET)
        sin.sin_port = 0
        sin.sin_addr.s_addr = Darwin.inet_addr("127.0.0.1")
        let bindRc = withUnsafePointer(to: &sin) { ptr in
            ptr.withMemoryRebound(to: Darwin.sockaddr.self, capacity: 1) { sa in
                Darwin.bind(listenFd, sa, socklen_t(MemoryLayout<Darwin.sockaddr_in>.size))
            }
        }
        XCTAssertEqual(bindRc, 0)
        XCTAssertEqual(Darwin.listen(listenFd, 4), 0)
        var boundSin = Darwin.sockaddr_in()
        var boundLen = socklen_t(MemoryLayout<Darwin.sockaddr_in>.size)
        _ = withUnsafeMutablePointer(to: &boundSin) { ptr in
            ptr.withMemoryRebound(to: Darwin.sockaddr.self, capacity: 1) { sa in
                Darwin.getsockname(listenFd, sa, &boundLen)
            }
        }
        let port = Int(UInt16(bigEndian: boundSin.sin_port))
        DispatchQueue.global(qos: .userInitiated).async {
            let clientFd = Darwin.accept(listenFd, nil, nil)
            if clientFd >= 0 {
                var reqBuf = [UInt8](repeating: 0, count: 1024)
                _ = Darwin.read(clientFd, &reqBuf, reqBuf.count)
                let httpResp = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}"
                _ = httpResp.withCString { ptr in
                    Darwin.write(clientFd, ptr, strlen(ptr))
                }
                _ = Darwin.close(clientFd)
            }
        }

        let realSocketController = AirGapNetworkController(
            initiallyHardLocked: false,
            dnsResolver: { _ in ["127.0.0.1"] }
        )
        let realResp = try await realSocketController.performMeshRequest(
            url: URL(string: "http://localhost:\(port)/api/mesh/approvals")!,
            method: "GET",
            purpose: "mesh_poll",
            recordOutcomeOnCompletion: false
        )
        XCTAssertEqual(realResp.statusCode, 200)
        XCTAssertEqual(realResp.resolvedIp, "127.0.0.1")

        // Mismatched connected peer IP (e.g. DNS preflight authorized 192.168.88.10, socket connected to 127.0.0.1 or 8.8.8.8) fails closed!
        if case .failure(let mismatchErr) = AirGapNetworkController.validateConnectedPeerIp(
            remoteAddress: "127.0.0.1",
            isRealSocketTransaction: true,
            authorizedCanonicalIps: ["192.168.88.10"],
            requireMeshBoundary: true,
            host: "desktop.local"
        ) {
            XCTAssertEqual(mismatchErr, .disallowedResolvedIp(host: "desktop.local", ip: "127.0.0.1"))
        } else {
            XCTFail("Expected mismatched connected remoteAddress to fail closed")
        }
        if case .failure = AirGapNetworkController.validateConnectedPeerIp(
            remoteAddress: "8.8.8.8",
            isRealSocketTransaction: true,
            authorizedCanonicalIps: ["8.8.8.8"],
            requireMeshBoundary: true,
            host: "desktop.local"
        ) {} else {
            XCTFail("Expected public remoteAddress on mesh request to fail closed")
        }

        // 5. Measured `isExcludedFromBackup` re-read, strict `KeyOriginProvenance`, & Critical thermal downgrade
        let probeFile = tempDir.appendingPathComponent("backup-check.bin")
        try Data([0x01, 0x02, 0x03]).write(to: probeFile)
        XCTAssertTrue(try SelfwareKeychainVaultKey.applyAndMeasureBackupExclusion(at: probeFile))

        XCTAssertTrue(KeyOriginProvenance.secureEnclaveHardware.isAllowedForRemoteApprovalRelease)
        XCTAssertFalse(KeyOriginProvenance.keychainSoftware.isAllowedForRemoteApprovalRelease)
        XCTAssertFalse(KeyOriginProvenance.legacyMigrated.isAllowedForRemoteApprovalRelease)
        XCTAssertFalse(KeyOriginProvenance.developmentFileFallback.isAllowedForRemoteApprovalRelease)
        XCTAssertFalse(KeyOriginProvenance.simulatorFallback.isAllowedForRemoteApprovalRelease)

        let coordinator = SubstrateAppCoordinator(
            client: client,
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir
        )
        coordinator.inferenceMode = .neuralLive
        XCTAssertFalse(
            coordinator.isNeuralLiveActive,
            "isNeuralLiveActive must remain false when FD-SHA256-verified builder weights are not loaded"
        )
        coordinator.handleThermalStateChange(overrideThermal: .critical)
        XCTAssertEqual(coordinator.thermalLevel, .critical)
        XCTAssertEqual(coordinator.latestDeviceProbe?.isTier1RouterOnly, true)
        XCTAssertFalse(coordinator.isNeuralLiveActive)
        XCTAssertEqual(coordinator.activeComputeBackendLabel, "OFFLINE DETERMINISTIC")
    }

    // MARK: - 20. P2 #9: Overdue FSRS-5 Retrievability Scheduling & CSPRNG 32-Byte SWPQP1 Seed

    func testP2_9_OverdueFsrs5RetrievabilitySchedulingAndCsprng32ByteSwpqp1Seed() {
        // 1. Overdue FSRS-5 review (`lastReviewDay = 10`, `dueDay = 15`, `currentDay = 25` -> `elapsedDays = 15.0`)
        let onTime = SelfwareFsrs5.reviewCard(
            stabilityDays: 5.0,
            difficulty: 5.0,
            reps: 2,
            lapses: 0,
            currentDay: 15.0,
            lastReviewDay: 10.0,
            dueDay: 15.0,
            grade: 3
        )
        let overdue = SelfwareFsrs5.reviewCard(
            stabilityDays: 5.0,
            difficulty: 5.0,
            reps: 2,
            lapses: 0,
            currentDay: 25.0,
            lastReviewDay: 10.0,
            dueDay: 15.0,
            grade: 3
        )
        XCTAssertEqual(onTime.elapsedDays, 5.0, accuracy: 1e-9)
        XCTAssertEqual(overdue.elapsedDays, 15.0, accuracy: 1e-9)
        XCTAssertLessThan(
            overdue.outcome.retrievability,
            onTime.outcome.retrievability,
            "Overdue review must have lower FSRS-5 retrievability R(15, 5) < R(5, 5)"
        )
        XCTAssertGreaterThan(
            overdue.outcome.stabilityDays,
            onTime.outcome.stabilityDays,
            "Successful recall on an overdue card must yield greater FSRS-5 stability boost than on-time recall"
        )
        XCTAssertEqual(overdue.nextDueDay, 25 + overdue.outcome.scheduledDays)

        // 2. `Swpqp1MultiQrEngine.generateTenQrFrames()` rejects retired example seeds (`P2 #10b`) and uses 32 CSPRNG bytes when `seedHex` is omitted
        let retiredPublicSeed = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f"
        let retiredFrames = Swpqp1MultiQrEngine.generateTenQrFrames(seedHex: retiredPublicSeed)
        XCTAssertTrue(retiredFrames.isEmpty, "Retired sequential example seedHex must be rejected")
        XCTAssertThrowsError(try Swpqp1MultiQrEngine.generateTenQrFramesChecked(seedHex: retiredPublicSeed))

        let highEntropyTestSeed = "9f4b7c2e8a1d6f3059c4e7b281a6d3f04c9e2b7a5d8f1c6390b4e7a2c5d8f136"
        let explicitHighEntropyFrames = Swpqp1MultiQrEngine.generateTenQrFrames(seedHex: highEntropyTestSeed)
        XCTAssertEqual(explicitHighEntropyFrames.count, 10)
        let verifiedExplicit = Swpqp1MultiQrEngine.verifyQrFramesOffline(explicitHighEntropyFrames)
        XCTAssertTrue(verifiedExplicit.verified)

        let randomFramesA = Swpqp1MultiQrEngine.generateTenQrFrames()
        let randomFramesB = Swpqp1MultiQrEngine.generateTenQrFrames()

        let verifiedA = Swpqp1MultiQrEngine.verifyQrFramesOffline(randomFramesA)
        let verifiedB = Swpqp1MultiQrEngine.verifyQrFramesOffline(randomFramesB)

        XCTAssertTrue(verifiedA.verified)
        XCTAssertTrue(verifiedB.verified)
        XCTAssertNotEqual(verifiedA.vkFingerprint, verifiedB.vkFingerprint, "Default omitted seedHex must draw fresh CSPRNG 32-byte entropy")
        XCTAssertNotEqual(verifiedA.vkFingerprint, verifiedExplicit.vkFingerprint)
    }

    // MARK: - 21. Wave 20 Blind-Spot Remediation Suite (P0 #1a/#1c, P0 #2a/#2b/#2c, P1 #6/#7/#9a-#9e, P2 #10b/#10c)

    private static func derSubjectAltNameDnsExt(_ dnsNames: [String]) -> [UInt8] {
        // GeneralNames ::= SEQUENCE OF GeneralName; dNSName [2] IA5String -> context-primitive tag 0x82
        let generalNames = dnsNames.flatMap { derTlv(0x82, Array($0.utf8)) }
        let sanSeq = derTlv(0x30, generalNames)
        // OID 2.5.29.17 (subjectAltName) -> 55 1D 11
        var ext = derTlv(0x06, [0x55, 0x1D, 0x11])
        ext.append(contentsOf: derTlv(0x04, sanSeq))
        return derTlv(0x30, ext)
    }

    private static func derKeyUsageDigitalSignatureExt() -> [UInt8] {
        // KeyUsage ::= BIT STRING { digitalSignature(0) } -> 7 unused bits, 0x80
        let bitStr = derTlv(0x03, [0x07, 0x80])
        // OID 2.5.29.15 (keyUsage) -> 55 1D 0F, critical = TRUE
        var ext = derTlv(0x06, [0x55, 0x1D, 0x0F])
        ext.append(contentsOf: [0x01, 0x01, 0xFF])
        ext.append(contentsOf: derTlv(0x04, bitStr))
        return derTlv(0x30, ext)
    }

    private static func derKeyUsageCaCertSignExt() -> [UInt8] {
        // KeyUsage ::= BIT STRING { keyCertSign(5), cRLSign(6) } -> 1 unused bit, 0x06
        let bitStr = derTlv(0x03, [0x01, 0x06])
        var ext = derTlv(0x06, [0x55, 0x1D, 0x0F])
        ext.append(contentsOf: [0x01, 0x01, 0xFF])
        ext.append(contentsOf: derTlv(0x04, bitStr))
        return derTlv(0x30, ext)
    }

    func testP0_1a_1c_ProductionAppAttestAaguidAcceptedDevelopmentRejectedDurableKeyIdPersistenceAndFailClosedAssertion() async throws {
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-w20-p01-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let appId = "TEAMID1234.design.selfware.substrate"
        let deviceId = "ios-w20-device-\(UUID().uuidString.prefix(8))"
        let keyTag = "design.selfware.tests.w20.bio.\(UUID().uuidString)"
        let enclaveKey = P256.Signing.PrivateKey()
        let enclaveProvider = DeterministicEnclaveKeyProvider(
            privateKey: enclaveKey,
            provenance: .secureEnclaveHardware,
            modality: "face_id"
        )

        // 1. Explicit NEGATIVE test: Development 16-byte AAGUID `appattestdevelop` MUST be rejected fail-closed!
        let devProvider = RealCborX509AppAttestProvider(
            appId: appId,
            aaguid: Array("appattestdevelop".utf8)
        )
        let devManager = SecureEnclaveBiometricKeyManager(
            keyTag: "\(keyTag).dev",
            lockDirectory: tempDir,
            appAttestProvider: devProvider,
            enclaveKeyProvider: enclaveProvider,
            appAttestAppId: appId
        )
        do {
            _ = try await devManager.enrollHardwareBiometricKey(
                deviceId: deviceId,
                timestampMs: 1_760_000_100_000,
                challengeNonceHex: "11223344556677889900aabbccddeeff"
            )
            XCTFail("Development AAGUID 'appattestdevelop' MUST be rejected fail-closed")
        } catch let err as MeshProtocolError {
            if case .appAttestFailed(let detail) = err {
                XCTAssertTrue(detail.contains("appattestdevelop"))
            } else {
                XCTFail("Expected .appAttestFailed for appattestdevelop, got \(err)")
            }
        }

        // 2. Positive production 16-byte AAGUID `appattest\0\0\0\0\0\0\0` enrolls and persists `enrolledAppAttestKeyId` durably!
        let prodProvider = RealCborX509AppAttestProvider(
            appId: appId,
            aaguid: Array("appattest\0\0\0\0\0\0\0".utf8)
        )
        XCTAssertEqual(prodProvider.aaguid.count, 16)
        let manager1 = SecureEnclaveBiometricKeyManager(
            keyTag: keyTag,
            lockDirectory: tempDir,
            appAttestProvider: prodProvider,
            enclaveKeyProvider: enclaveProvider,
            appAttestAppId: appId
        )
        defer {
            try? manager1.deletePersistedAppAttestKeyId(forDeviceId: deviceId)
        }

        let enrollment = try await manager1.enrollHardwareBiometricKey(
            deviceId: deviceId,
            timestampMs: 1_760_000_110_000,
            challengeNonceHex: "aabbccddeeff00112233445566778899"
        )
        XCTAssertEqual(enrollment.appAttestKeyId, prodProvider.keyIdBase64)
        XCTAssertEqual(manager1.persistedAppAttestKeyId(forDeviceId: deviceId), prodProvider.keyIdBase64)

        // 3. Simulated app relaunch: brand-new `SecureEnclaveBiometricKeyManager` instance (fresh in-memory state)
        // reloads `enrolledAppAttestKeyId` from durable Keychain/secure storage and signs CBOR App Attest assertion!
        let relaunchedManager = SecureEnclaveBiometricKeyManager(
            keyTag: keyTag,
            lockDirectory: tempDir,
            appAttestProvider: prodProvider,
            enclaveKeyProvider: enclaveProvider,
            appAttestAppId: appId
        )
        let approvalSha = String(repeating: "cd", count: 32)
        let sampleApproval = SelfwareCoreBridge.MobilePendingApproval(
            approvalId: "appr_relaunch_01",
            toolName: "shell_exec",
            riskLabel: "[exec]",
            summary: "Run test",
            diffOrPreview: "cargo test",
            payloadSha256: approvalSha,
            biometricChallengeNonce: "99887766554433221100ffeeddccbbaa",
            createdAtMs: 1_760_000_120_000,
            expiresAtMs: 1_760_000_420_000
        )
        let assertion = try await relaunchedManager.signApprovalAssertion(
            deviceId: deviceId,
            approval: sampleApproval,
            decision: "once",
            timestampMs: 1_760_000_123_000
        )
        XCTAssertNotNil(assertion.appAttestAssertionB64, "Relaunched manager must emit non-nil CBOR App Attest assertion from persisted keyId")

        // 4. Fail-closed (`try`, NEVER `try?`) when `generateAssertion` fails!
        var failingProvider = prodProvider
        failingProvider.shouldFailAssertion = true
        let failingManager = SecureEnclaveBiometricKeyManager(
            keyTag: keyTag,
            lockDirectory: tempDir,
            appAttestProvider: failingProvider,
            enclaveKeyProvider: enclaveProvider,
            appAttestAppId: appId
        )
        do {
            _ = try await failingManager.signApprovalAssertion(
                deviceId: deviceId,
                approval: sampleApproval,
                decision: "once",
                timestampMs: 1_760_000_124_000
            )
            XCTFail("signApprovalAssertion MUST fail closed when DCAppAttestService.generateAssertion throws")
        } catch {
            // expected fail-closed throw
        }

        // 5. Fail-closed when `enrolledAppAttestKeyId` is missing on an App Attest-capable device!
        try relaunchedManager.deletePersistedAppAttestKeyId(forDeviceId: deviceId)
        let missingKeyIdManager = SecureEnclaveBiometricKeyManager(
            keyTag: keyTag,
            lockDirectory: tempDir,
            appAttestProvider: prodProvider,
            enclaveKeyProvider: enclaveProvider,
            appAttestAppId: appId
        )
        do {
            _ = try await missingKeyIdManager.signApprovalAssertion(
                deviceId: deviceId,
                approval: sampleApproval,
                decision: "once",
                timestampMs: 1_760_000_125_000
            )
            XCTFail("signApprovalAssertion MUST fail closed when enrolledAppAttestKeyId is missing")
        } catch let err as MeshProtocolError {
            if case .appAttestFailed(let detail) = err {
                XCTAssertTrue(detail.contains("App Attest keyId"))
            } else {
                XCTFail("Expected .appAttestFailed for missing keyId, got \(err)")
            }
        }
    }

    @MainActor
    func testP0_2a_2b_2c_DualToctouClosureDelayedHttpAckCommitAndStrictNonDefaultedEnvelopeFields() async throws {
        let deviceId = "ios-selfware-mobile"
        let shaHex = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        let createdMs: UInt64 = 1_760_000_000_000
        let expiresMs: UInt64 = 1_760_000_010_000
        let coreCard = SelfwareCoreBridge.MobilePendingApproval(
            approvalId: "appr_w20_p02",
            toolName: "closure_commit",
            riskLabel: "[closure]",
            summary: "Commit generic closure",
            diffOrPreview: "closure_state_hash=abc",
            payloadSha256: shaHex,
            biometricChallengeNonce: "nonce_w20_p02_12345678",
            createdAtMs: createdMs,
            expiresAtMs: expiresMs
        )

        func makeSignedAck(
            toctouMode: String? = nil,
            toctouVerified: Bool,
            workspaceToctouVerified: Bool? = nil,
            closureToctouVerified: Bool? = nil,
            idempotentReplay: Bool = false,
            decidedAtMs: UInt64
        ) throws -> MeshDecideAckEnvelope {
            let resolvedMode: String = {
                if let explicit = toctouMode { return explicit }
                if closureToctouVerified == true && workspaceToctouVerified == false { return "closure" }
                if !toctouVerified && workspaceToctouVerified != true && closureToctouVerified != true { return "none" }
                return "workspace_files"
            }()
            let wsVal = workspaceToctouVerified ?? (resolvedMode == "workspace_files" && toctouVerified)
            let clVal = closureToctouVerified ?? ((resolvedMode == "workspace_files" || resolvedMode == "closure") && toctouVerified)
            let tx = MeshProtocolSchemas.buildDecideAckTranscript(
                approvalId: coreCard.approvalId,
                deviceId: deviceId,
                decision: "once",
                permissionAnswer: "once",
                payloadSha256: shaHex,
                toctouMode: resolvedMode,
                toctouVerified: toctouVerified,
                workspaceToctouVerified: wsVal,
                closureToctouVerified: clVal,
                idempotentReplay: idempotentReplay,
                hardwareAttestationVerified: true,
                decidedAtUnixMs: decidedAtMs,
                cloudBytesSent: 0
            )
            let sig = try testDesktopSigningKey.signature(for: Data(tx.utf8))
            let obj: [String: Any] = [
                "status": "decided",
                "idempotent_replay": idempotentReplay,
                "approval_id": coreCard.approvalId,
                "decided_by_device_id": deviceId,
                "decision": "once",
                "permission_answer": "once",
                "payload_sha256": shaHex,
                "toctou_mode": resolvedMode,
                "toctou_verified": toctouVerified,
                "workspace_toctou_verified": wsVal,
                "closure_toctou_verified": clVal,
                "biometric_key_signature_valid": true,
                "hardware_attestation_verified": true,
                "biometric_verified": true,
                "server_commit_timestamp_ms": decidedAtMs,
                "decided_at_unix_ms": decidedAtMs,
                "desktop_public_key_hex": testDesktopPubkeyHex,
                "desktop_fingerprint_hex": testDesktopFingerprintHex,
                "desktop_signature_hex": MeshHexCodec.encodeHex(sig),
                "cloud_bytes_sent": 0,
            ]
            let data = try JSONSerialization.data(withJSONObject: obj)
            return try JSONDecoder().decode(MeshDecideAckEnvelope.self, from: data)
        }

        // 1. P0 #2a: Generic closure commit `(toctou_verified: true, workspace_toctou_verified: false, closure_toctou_verified: true)` MUST succeed!
        let genericClosureAck = try makeSignedAck(
            toctouVerified: true,
            workspaceToctouVerified: false,
            closureToctouVerified: true,
            decidedAtMs: 1_760_000_009_500
        )
        XCTAssertTrue(genericClosureAck.hasVerifiedDualToctouProof)

        // 2. P0 #2b: Delayed HTTP arrival (`nowUnixMs = expiresMs + 30_000`, i.e., 30s AFTER expiry) MUST commit cleanly
        // because server committed at `decidedAtUnixMs = 1_760_000_009_500 < expiresMs`!
        let lateArrivalNowMs: UInt64 = expiresMs + 30_000
        XCTAssertNoThrow(
            try genericClosureAck.verifyForCommit(
                expectedApproval: coreCard,
                requestedDecision: "once",
                nowUnixMs: lateArrivalNowMs,
                expectedDesktopPubkeyHex: testDesktopPubkeyHex,
                deviceId: deviceId
            )
        )

        // Server commit AT or AFTER `expiresAtUnixMs` MUST throw `.approvalExpired`!
        let expiredServerCommitAck = try makeSignedAck(
            toctouVerified: true,
            decidedAtMs: expiresMs
        )
        XCTAssertThrowsError(
            try expiredServerCommitAck.verifyForCommit(
                expectedApproval: coreCard,
                requestedDecision: "once",
                nowUnixMs: expiresMs + 100,
                expectedDesktopPubkeyHex: testDesktopPubkeyHex,
                deviceId: deviceId
            )
        ) { err in
            XCTAssertEqual(err as? MeshProtocolError, .approvalExpired(expiresAtMs: expiresMs, nowMs: expiresMs))
        }

        // Server commit far in the future (`> nowUnixMs + maxDecisionClockSkewMs`) MUST throw `.decisionTimestampOutOfWindow`!
        let futureCard = SelfwareCoreBridge.MobilePendingApproval(
            approvalId: "appr_w20_p02",
            toolName: "closure_commit",
            riskLabel: "[closure]",
            summary: "Commit generic closure",
            diffOrPreview: "closure_state_hash=abc",
            payloadSha256: shaHex,
            biometricChallengeNonce: "nonce_w20_p02_12345678",
            createdAtMs: createdMs,
            expiresAtMs: createdMs + 900_000
        )
        let futureSkewAck = try makeSignedAck(
            toctouVerified: true,
            decidedAtMs: createdMs + MeshDecideAckEnvelope.maxDecisionClockSkewMs + 10_000
        )
        XCTAssertThrowsError(
            try futureSkewAck.verifyForCommit(
                expectedApproval: futureCard,
                requestedDecision: "once",
                nowUnixMs: createdMs,
                expectedDesktopPubkeyHex: testDesktopPubkeyHex,
                deviceId: deviceId
            )
        )

        // Reject `(toctou_verified: false, ...)` and inconsistent `(true, false, false)` on approve/once!
        let falseToctouAck = try makeSignedAck(
            toctouVerified: false,
            workspaceToctouVerified: false,
            closureToctouVerified: true,
            decidedAtMs: createdMs + 500
        )
        XCTAssertFalse(falseToctouAck.hasVerifiedDualToctouProof)
        XCTAssertThrowsError(
            try falseToctouAck.verifyForCommit(
                expectedApproval: coreCard,
                requestedDecision: "once",
                nowUnixMs: createdMs + 600,
                expectedDesktopPubkeyHex: testDesktopPubkeyHex,
                deviceId: deviceId
            )
        )
        let bothSubToctouFalseAck = try makeSignedAck(
            toctouVerified: true,
            workspaceToctouVerified: false,
            closureToctouVerified: false,
            decidedAtMs: createdMs + 500
        )
        XCTAssertFalse(bothSubToctouFalseAck.hasVerifiedDualToctouProof)
        XCTAssertThrowsError(
            try bothSubToctouFalseAck.verifyForCommit(
                expectedApproval: coreCard,
                requestedDecision: "once",
                nowUnixMs: createdMs + 600,
                expectedDesktopPubkeyHex: testDesktopPubkeyHex,
                deviceId: deviceId
            )
        )

        // 3. P0 #2c: Strict non-defaulted fields — missing permission_answer, missing/nonzero cloud_bytes_sent,
        // missing decided_by_device_id, missing/mismatched server_commit_timestamp_ms, or missing Bool flags MUST fail decode!
        let validBase: [String: Any] = [
            "status": "decided",
            "idempotent_replay": false,
            "approval_id": coreCard.approvalId,
            "decided_by_device_id": deviceId,
            "decision": "once",
            "permission_answer": "once",
            "payload_sha256": shaHex,
            "toctou_mode": "workspace_files",
            "toctou_verified": true,
            "workspace_toctou_verified": true,
            "closure_toctou_verified": true,
            "biometric_key_signature_valid": true,
            "hardware_attestation_verified": true,
            "biometric_verified": true,
            "server_commit_timestamp_ms": createdMs + 500,
            "decided_at_unix_ms": createdMs + 500,
            "cloud_bytes_sent": 0,
        ]
        for requiredKey in [
            "permission_answer",
            "cloud_bytes_sent",
            "decided_by_device_id",
            "toctou_mode",
            "toctou_verified",
            "workspace_toctou_verified",
            "closure_toctou_verified",
            "biometric_key_signature_valid",
            "hardware_attestation_verified",
            "biometric_verified",
        ] {
            var missing = validBase
            missing.removeValue(forKey: requiredKey)
            let raw = try JSONSerialization.data(withJSONObject: missing)
            XCTAssertThrowsError(
                try JSONDecoder().decode(MeshDecideAckEnvelope.self, from: raw),
                "MeshDecideAckEnvelope MUST reject missing required key '\(requiredKey)'"
            )
        }
        var missingCommitTs = validBase
        missingCommitTs.removeValue(forKey: "server_commit_timestamp_ms")
        missingCommitTs.removeValue(forKey: "decided_at_unix_ms")
        missingCommitTs["timestamp_ms"] = createdMs + 500 // Legacy timestamp_ms fallback MUST NOT be accepted!
        XCTAssertThrowsError(
            try JSONDecoder().decode(MeshDecideAckEnvelope.self, from: try JSONSerialization.data(withJSONObject: missingCommitTs))
        )

        var mismatchedCommitTs = validBase
        mismatchedCommitTs["server_commit_timestamp_ms"] = createdMs + 500
        mismatchedCommitTs["decided_at_unix_ms"] = createdMs + 501
        XCTAssertThrowsError(
            try JSONDecoder().decode(MeshDecideAckEnvelope.self, from: try JSONSerialization.data(withJSONObject: mismatchedCommitTs))
        )

        var nonzeroDecideCloud = validBase
        nonzeroDecideCloud["cloud_bytes_sent"] = 12
        XCTAssertThrowsError(
            try JSONDecoder().decode(MeshDecideAckEnvelope.self, from: try JSONSerialization.data(withJSONObject: nonzeroDecideCloud))
        )

        // Poll envelope MUST also reject missing or nonzero `cloud_bytes_sent`!
        let pollMissingCloud = Data(#"{"approvals":[],"count":0,"polled_at_unix_ms":1760000000000}"#.utf8)
        XCTAssertThrowsError(try JSONDecoder().decode(MeshApprovalsPollEnvelope.self, from: pollMissingCloud))
        let pollNonzeroCloud = Data(#"{"approvals":[],"count":0,"polled_at_unix_ms":1760000000000,"cloud_bytes_sent":1}"#.utf8)
        XCTAssertThrowsError(try JSONDecoder().decode(MeshApprovalsPollEnvelope.self, from: pollNonzeroCloud))
    }

    @MainActor
    func testP1_6_7_HeaderAndBodyTxBreakdownOmittedLanBytesDegradedLedgerAndNegativeInt32TokenCallbackV2() async throws {
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-w20-p167-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = tempDir.appendingPathComponent("models", isDirectory: true)
        let vaultDir = tempDir.appendingPathComponent("vault", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.tests.w20.p167.\(UUID().uuidString)",
            account: "vault_key"
        )
        defer { try? keychain.deleteKey(fallbackFileURL: SelfwareSubstrateClient.developmentFallbackKeyURL(in: vaultDir)) }

        let client = try SelfwareSubstrateClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .sovereignDeviceOnly
        )
        defer { client.close() }

        // 1. P1 #6: Separate `estimatedHeaderTxBytes` + `measuredBodyTxBytes` (including GET + Range header TX on model downloads)
        var rangeGetReq = URLRequest(url: URL(string: "https://huggingface.co/selfware/model.gguf")!)
        rangeGetReq.httpMethod = "GET"
        rangeGetReq.setValue("bytes=65536-", forHTTPHeaderField: "Range")
        let dlBreakdown = AirGapNetworkController.estimateHttpRequestTxBreakdown(for: rangeGetReq)
        XCTAssertGreaterThan(dlBreakdown.headerBytes, 40)
        XCTAssertEqual(dlBreakdown.bodyBytes, 0)

        var postReq = URLRequest(url: URL(string: "http://192.168.1.42:8080/api/mesh/approvals/a1/decide")!)
        postReq.httpMethod = "POST"
        let postBody = Data(#"{"decision":"once"}"#.utf8)
        postReq.httpBody = postBody
        let postBreakdown = AirGapNetworkController.estimateHttpRequestTxBreakdown(for: postReq)
        XCTAssertGreaterThan(postBreakdown.headerBytes, 40)
        XCTAssertEqual(postBreakdown.bodyBytes, UInt64(postBody.count))

        let pinnedCatalogUrl = MobileModelCatalogItem.defaultCohort[0].downloadURL.absoluteString
        let outcome = NetworkSocketOutcome(
            purpose: "verified_model_download",
            url: pinnedCatalogUrl,
            resolvedIp: "18.160.200.50",
            method: "GET",
            statusCode: 206,
            txBytes: dlBreakdown.headerBytes,
            estimatedHeaderTxBytes: dlBreakdown.headerBytes,
            measuredBodyTxBytes: dlBreakdown.bodyBytes,
            rxBytes: 1024,
            blocked: false,
            hardLocked: false,
            unlockVerifiedDownloadWindow: true
        )
        let outcomeJson = try JSONSerialization.jsonObject(with: try JSONEncoder().encode(outcome)) as? [String: Any]
        let encodedHeaderTx = (outcomeJson?["estimated_header_tx_bytes"] as? UInt64)
            ?? UInt64((outcomeJson?["estimated_header_tx_bytes"] as? Int) ?? -1)
        let encodedBodyTx = (outcomeJson?["measured_body_tx_bytes"] as? UInt64)
            ?? UInt64((outcomeJson?["measured_body_tx_bytes"] as? Int) ?? -1)
        XCTAssertEqual(encodedHeaderTx, dlBreakdown.headerBytes)
        XCTAssertEqual(encodedBodyTx, 0)

        // Non-LAN purpose (`verified_model_download`) MUST NOT credit `lanBytesSent`!
        let ledgerAfterDl = try client.recordNetworkOutcome(outcome)
        XCTAssertEqual(ledgerAfterDl?.lanBytesSent, 0)
        XCTAssertEqual(ledgerAfterDl?.verifiedDownloadBytesSent, dlBreakdown.headerBytes)
        XCTAssertFalse(client.isPrivacyLedgerDegraded)

        // Degraded ledger detection: decode `ledger_degraded: true` and verify `emitOutcomeChecked` marks `isPrivacyLedgerDegraded = true` on failure!
        let degradedSample = try JSONDecoder().decode(
            PrivacyLedger.self,
            from: Data(
                #"""
                {"privacy_mode":"SovereignDeviceOnly","air_gap_locked":true,"cloud_bytes_sent":0,"lan_bytes_sent":0,"vault_encrypted":true,"ledger_degraded":true}
                """#.utf8
            )
        )
        XCTAssertTrue(degradedSample.ledgerDegraded)

        // 2. P1 #7: Direct C-ABI `SwMobileTokenCallbackV2` returning negative `Int32` values (`-1` and `-42`)
        // MUST halt immediately on token 1 with zero partial vault state mutation!
        for negativeCode: Int32 in [-1, -42] {
            var tokenCallbacksFired = 0
            XCTAssertThrowsError(
                try client.voiceCommandCancellableV2(
                    transcript: "Create an encrypted workout tracker",
                    activeAppId: nil
                ) { _ in
                    tokenCallbacksFired += 1
                    return negativeCode
                }
            ) { err in
                XCTAssertEqual(err as? SelfwareCoreError, .operationCancelled)
            }
            XCTAssertEqual(tokenCallbacksFired, 1, "Negative Int32 (\(negativeCode)) from SwMobileTokenCallbackV2 must abort immediately")
            XCTAssertTrue(try client.listMicroApps().isEmpty, "Vault must have zero partial state mutation after \(negativeCode) callback")
        }

        var buildNegativeCalls = 0
        XCTAssertThrowsError(
            try client.buildOrEditMicroAppV2(
                appId: "",
                voiceInstruction: "Create a sleep journal micro-app"
            ) { _ in
                buildNegativeCalls += 1
                return -42
            }
        ) { err in
            XCTAssertEqual(err as? SelfwareCoreError, .operationCancelled)
        }
        XCTAssertEqual(buildNegativeCalls, 1)
        XCTAssertTrue(try client.listMicroApps().isEmpty)

        // Force `emitOutcomeChecked` failure on a closed client and verify `isPrivacyLedgerDegraded` flips to `true`!
        let failingController = AirGapNetworkController(initiallyHardLocked: false, nativeClient: client)
        client.close()
        XCTAssertThrowsError(try failingController.emitOutcomeChecked(outcome))
        XCTAssertTrue(client.isPrivacyLedgerDegraded, "Failed recordNetworkOutcome/emitOutcomeChecked must set isPrivacyLedgerDegraded = true")
    }

    @MainActor
    func testP1_9a_HardLockLoopbackGatesUnifiedSharedControllersModelDownloadCancellationAndSocialAirlockLazySession() async throws {
        // 1. Unified `.shared` Hard Lock defaults & bidirectional synchronization
        let savedPolicySnapshot = AirGapPolicyController.shared.capturePolicyWindowSnapshot()
        defer {
            AirGapPolicyController.shared.restorePolicyWindowSnapshot(savedPolicySnapshot)
            AirGapNetworkController.shared.setHardLocked(savedPolicySnapshot.airGapHardLocked)
        }
        _ = AirGapPolicyController.shared.engageAirGapHardLockImmediate()
        XCTAssertTrue(AirGapPolicyController.shared.airGapHardLocked)
        XCTAssertTrue(AirGapNetworkController.shared.isHardLocked)

        // 2. `probeLoopbackEndpointsLive` & `probeLoopback` fail immediately with `0 B` TX when Hard Locked!
        let initialStudioState = EndpointEnablementStudioState(airGapLocked: false, jetsamBudgetMb: 4096)
        let studioLocked = await EndpointEnablementEvaluator.probeLoopbackEndpointsLive(
            initialStudioState,
            policyController: AirGapPolicyController.shared
        )
        XCTAssertFalse(studioLocked.liveSocketProbePerformed)
        XCTAssertTrue(studioLocked.radarSummary.contains("Air-Gap Hard Lock"))

        let devProbeLocked = DeviceLibraryAndEndpointProbeView.probeLoopback(
            "http://127.0.0.1:65531/health",
            policyController: .shared
        )
        XCTAssertEqual(devProbeLocked["reachable"] as? Bool, false)
        XCTAssertEqual(devProbeLocked["blocked"] as? Bool, true)
        XCTAssertEqual(devProbeLocked["error"] as? String, "air_gap_hard_locked")

        // 3. Even when unlocked, non-loopback hosts and userinfo (`user@127.0.0.1`) are strictly rejected with `0 B` TX!
        let unlockedPolicy = AirGapPolicyController(
            initialHardLocked: false,
            initialDownloadWindowUnlocked: true,
            initialLanControlUnlocked: true
        )
        let badHostProbe = DeviceLibraryAndEndpointProbeView.probeLoopback(
            "http://192.168.1.44:11434/api/tags",
            policyController: unlockedPolicy
        )
        XCTAssertEqual(badHostProbe["blocked"] as? Bool, true)
        let userInfoProbe = DeviceLibraryAndEndpointProbeView.probeLoopback(
            "http://admin:secret@127.0.0.1:11434/api/tags",
            policyController: unlockedPolicy
        )
        XCTAssertEqual(userInfoProbe["blocked"] as? Bool, true)
        XCTAssertNil(EndpointEnablementEvaluator.validateStrictLoopbackHealthUrl("http://user@localhost:11434/v1/models"))
        XCTAssertNil(EndpointEnablementEvaluator.validateStrictLoopbackHealthUrl("http://192.168.1.44:11434/v1/models"))
        XCTAssertNotNil(EndpointEnablementEvaluator.validateStrictLoopbackHealthUrl("http://127.0.0.1:11434/health"))

        // 4. `ModelDownloadManager` (`LocalModelInstaller(modelsDirectory:)`) enforces transfer registration & cancels on Hard Lock!
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-w20-p19a-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let hangCfg = URLSessionConfiguration.ephemeral
        hangCfg.protocolClasses = [HangingTransferUrlProtocol.self]
        let localPolicy = AirGapPolicyController(
            initialHardLocked: false,
            initialDownloadWindowUnlocked: true,
            initialLanControlUnlocked: true
        )
        let localNet = AirGapNetworkController(
            initiallyHardLocked: false,
            configuration: hangCfg,
            dnsResolver: { _ in ["18.160.200.50"] }
        )
        let downloadManager = ModelDownloadManager(
            modelsDirectory: tempDir,
            networkController: localNet,
            transferPolicy: localPolicy
        )
        let item = MobileModelCatalogItem.defaultCohort[0]
        downloadManager.startOrResumeDownload(item: item, airGapLocked: false)
        XCTAssertEqual(localPolicy.activeTransferCount, 1, "ModelDownloadManager MUST register transfer in AirGapPolicyController")
        let quiesced = await localPolicy.engageAirGapHardLockAndQuiesce()
        XCTAssertTrue(quiesced.locked)
        XCTAssertEqual(localPolicy.activeTransferCount, 0)

        // 5. `SocialAirlockBridge` recreates its `URLSession` lazily after Hard Lock `invalidateAndCancel()` + unlock!
        let socialPolicy = AirGapPolicyController(
            initialHardLocked: false,
            initialDownloadWindowUnlocked: true,
            initialLanControlUnlocked: true
        )
        let mockSocialCfg = URLSessionConfiguration.ephemeral
        mockSocialCfg.protocolClasses = [MockSovereignLanUrlProtocol.self]
        let socialBridge = SocialAirlockBridge(
            policyController: socialPolicy,
            configuration: mockSocialCfg,
            dnsResolver: { _ in ["93.184.216.34"] }
        )
        let firstSession = try socialBridge.acquireActiveSessionAndOwner().session
        _ = socialPolicy.engageAirGapHardLockImmediate()
        XCTAssertThrowsError(try socialBridge.acquireActiveSessionAndOwner())
        socialPolicy.unlockDownloadWindow()
        let recreatedSession = try socialBridge.acquireActiveSessionAndOwner().session
        XCTAssertFalse(
            firstSession === recreatedSession,
            "SocialAirlockBridge must recreate a fresh URLSession after Hard Lock invalidates the previous session"
        )
    }

    func testP1_9b_SovereignIpPinnedHttpsUrlProtocolDirectIpConnectTlsSniX509HostnameVerifyAndSsrfPublicUnicastGuard() async throws {
        // 1. Direct IP socket connection + TLS SNI verification on the wire (`127.0.0.1` raw TCP listener, NON-EXISTENT DNS name `sovereign-mesh-nonexistent.invalid`)!
        let listenFd = Darwin.socket(AF_INET, SOCK_STREAM, 0)
        XCTAssertGreaterThanOrEqual(listenFd, 0)
        defer { if listenFd >= 0 { _ = Darwin.close(listenFd) } }
        var reuse: Int32 = 1
        _ = Darwin.setsockopt(listenFd, SOL_SOCKET, SO_REUSEADDR, &reuse, socklen_t(MemoryLayout<Int32>.size))
        var sin = Darwin.sockaddr_in()
        sin.sin_len = UInt8(MemoryLayout<Darwin.sockaddr_in>.size)
        sin.sin_family = sa_family_t(AF_INET)
        sin.sin_port = 0
        sin.sin_addr.s_addr = Darwin.inet_addr("127.0.0.1")
        let bindRc = withUnsafePointer(to: &sin) { ptr in
            ptr.withMemoryRebound(to: Darwin.sockaddr.self, capacity: 1) { sa in
                Darwin.bind(listenFd, sa, socklen_t(MemoryLayout<Darwin.sockaddr_in>.size))
            }
        }
        XCTAssertEqual(bindRc, 0)
        XCTAssertEqual(Darwin.listen(listenFd, 4), 0)
        var boundSin = Darwin.sockaddr_in()
        var boundLen = socklen_t(MemoryLayout<Darwin.sockaddr_in>.size)
        _ = withUnsafeMutablePointer(to: &boundSin) { ptr in
            ptr.withMemoryRebound(to: Darwin.sockaddr.self, capacity: 1) { sa in
                Darwin.getsockname(listenFd, sa, &boundLen)
            }
        }
        let port = Int(UInt16(bigEndian: boundSin.sin_port))

        let clientHelloExp = expectation(description: "Captured TLS ClientHello on 127.0.0.1 with original SNI hostname")
        final class CapturedBox: @unchecked Sendable {
            var bytes = Data()
        }
        let captured = CapturedBox()
        DispatchQueue.global(qos: .userInitiated).async {
            let clientFd = Darwin.accept(listenFd, nil, nil)
            if clientFd >= 0 {
                var buf = [UInt8](repeating: 0, count: 2048)
                let n = Darwin.read(clientFd, &buf, buf.count)
                if n > 0 {
                    captured.bytes = Data(buf[0..<n])
                }
                _ = Darwin.close(clientFd)
            }
            clientHelloExp.fulfill()
        }

        let sniHostname = "sovereign-mesh-nonexistent.invalid"
        let pinnedCfg = URLSessionConfiguration.ephemeral
        pinnedCfg.protocolClasses = [SovereignIpPinnedHttpsURLProtocol.self]
        let pinnedSession = URLSession(configuration: pinnedCfg)
        defer { pinnedSession.invalidateAndCancel() }

        // Default `enforceGlobalHardLock: true` blocks before 1 byte is sent when global Hard Lock is active.
        var lockedReq = URLRequest(url: URL(string: "https://\(sniHostname):\(port)/api/mesh/approvals")!)
        lockedReq.timeoutInterval = 1.5
        SovereignIpPinnedHttpsURLProtocol.pin(
            &lockedReq,
            validatedIp: "127.0.0.1",
            originalHostname: sniHostname
        )
        if AirGapTransferPolicyController.shared.airGapHardLocked {
            do {
                _ = try await pinnedSession.data(for: lockedReq)
                XCTFail("Expected default enforceGlobalHardLock: true to block while AirGapTransferPolicyController.shared is hard-locked")
            } catch {
                // Expected fail-closed block with 0 bytes sent to listener
            }
        }

        var pinnedReq = URLRequest(url: URL(string: "https://\(sniHostname):\(port)/api/mesh/approvals")!)
        pinnedReq.timeoutInterval = 3.0
        SovereignIpPinnedHttpsURLProtocol.pin(
            &pinnedReq,
            validatedIp: "127.0.0.1",
            originalHostname: sniHostname,
            enforceGlobalHardLock: false
        )
        _ = try? await pinnedSession.data(for: pinnedReq)
        await fulfillment(of: [clientHelloExp], timeout: 4.0)

        // Verify raw TLS ClientHello record (`0x16` Handshake) arrived on `127.0.0.1` AND carried `sovereign-mesh-nonexistent.invalid` in TLS SNI!
        XCTAssertGreaterThan(captured.bytes.count, sniHostname.utf8.count + 5)
        XCTAssertEqual(captured.bytes.first, 0x16, "First byte on IP-pinned socket must be TLS Handshake record (0x16)")
        XCTAssertNotNil(
            captured.bytes.range(of: Data(sniHostname.utf8)),
            "TLS ClientHello connected to 127.0.0.1 literal MUST carry originalHostname '\(sniHostname)' in TLS SNI!"
        )

        // 2. Strict X.509 SSL hostname verification (`SecPolicyCreateSSL(true, originalHostname)`):
        // Build a 2-cert CA -> Leaf chain with <=398-day leaf lifetime (Apple TLS policy requirement), SAN `dNSName = sovereign-mesh.local`,
        // `keyUsage = digitalSignature`, and `extKeyUsage = serverAuth`!
        let rootCaKey = P384.Signing.PrivateKey()
        let leafTlsKey = P384.Signing.PrivateKey()
        let rootCaDer = try Self.buildP384SignedX509CertDer(
            serial: [0x10, 0x00],
            issuerCn: "Sovereign Mesh Local Root CA",
            subjectCn: "Sovereign Mesh Local Root CA",
            subjectSpkiDer: rootCaKey.publicKey.derRepresentation,
            extensionsDer: [
                Self.derBasicConstraintsExt(isCa: true),
                Self.derKeyUsageCaCertSignExt(),
            ],
            issuerKey: rootCaKey,
            notBeforeGeneralizedTime: "20260101000000Z",
            notAfterGeneralizedTime: "20300101000000Z"
        )
        // id-kp-serverAuth 1.3.6.1.5.5.7.3.1 -> 2B 06 01 05 05 07 03 01
        let serverAuthEku = Self.derTlv(
            0x30,
            Self.derTlv(0x06, [0x55, 0x1D, 0x25])
                + Self.derTlv(0x04, Self.derTlv(0x30, Self.derTlv(0x06, [0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x03, 0x01])))
        )
        let leafCertDer = try Self.buildP384SignedX509CertDer(
            serial: [0x10, 0x01],
            issuerCn: "Sovereign Mesh Local Root CA",
            subjectCn: "sovereign-mesh.local",
            subjectSpkiDer: leafTlsKey.publicKey.derRepresentation,
            extensionsDer: [
                Self.derBasicConstraintsExt(isCa: false),
                Self.derKeyUsageDigitalSignatureExt(),
                Self.derSubjectAltNameDnsExt(["sovereign-mesh.local"]),
                serverAuthEku,
            ],
            issuerKey: rootCaKey,
            notBeforeGeneralizedTime: "20260601000000Z",
            notAfterGeneralizedTime: "20270501000000Z"
        )
        let rootSecCert = try XCTUnwrap(SecCertificateCreateWithData(nil, Data(rootCaDer) as CFData))
        let leafSecCert = try XCTUnwrap(SecCertificateCreateWithData(nil, Data(leafCertDer) as CFData))

        let matchingPolicy = SecPolicyCreateSSL(true, "sovereign-mesh.local" as CFString)
        var matchingTrustOpt: SecTrust?
        XCTAssertEqual(
            SecTrustCreateWithCertificates([leafSecCert, rootSecCert] as CFArray, matchingPolicy, &matchingTrustOpt),
            errSecSuccess
        )
        let matchingTrust = try XCTUnwrap(matchingTrustOpt)
        SecTrustSetAnchorCertificates(matchingTrust, [rootSecCert] as CFArray)
        SecTrustSetAnchorCertificatesOnly(matchingTrust, true)
        SecTrustSetVerifyDate(matchingTrust, Date(timeIntervalSince1970: 1_797_379_200) as CFDate) // 2026-12-16T00:00:00Z
        var trustErr: CFError?
        XCTAssertTrue(
            SecTrustEvaluateWithError(matchingTrust, &trustErr),
            "Matching SAN hostname must pass SecPolicyCreateSSL (err: \(String(describing: trustErr)))"
        )

        let mismatchedPolicy = SecPolicyCreateSSL(true, "wrong-host.local" as CFString)
        var mismatchedTrustOpt: SecTrust?
        XCTAssertEqual(
            SecTrustCreateWithCertificates([leafSecCert, rootSecCert] as CFArray, mismatchedPolicy, &mismatchedTrustOpt),
            errSecSuccess
        )
        let mismatchedTrust = try XCTUnwrap(mismatchedTrustOpt)
        SecTrustSetAnchorCertificates(mismatchedTrust, [rootSecCert] as CFArray)
        SecTrustSetAnchorCertificatesOnly(mismatchedTrust, true)
        SecTrustSetVerifyDate(mismatchedTrust, Date(timeIntervalSince1970: 1_797_379_200) as CFDate)
        XCTAssertFalse(SecTrustEvaluateWithError(mismatchedTrust, nil), "Mismatched X.509 hostname MUST be rejected even with trusted anchor")

        // 3. Public-unicast SSRF guards on `probeHttpsHead` and `SocialAirlockBridge` reject loopback, RFC-1918, link-local, CGNAT, and IPv6 ULA/link-local!
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-w20-p19b-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }
        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.tests.w20.p19b.\(UUID().uuidString)",
            account: "vault_key"
        )
        let vaultDir = tempDir.appendingPathComponent("vault", isDirectory: true)
        defer { try? keychain.deleteKey(fallbackFileURL: SelfwareSubstrateClient.developmentFallbackKeyURL(in: vaultDir)) }
        let client = try SelfwareSubstrateClient(
            modelsDirectory: tempDir.appendingPathComponent("models", isDirectory: true),
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .allowPrivateLanPairing
        )
        defer { client.close() }

        let openPolicy = AirGapPolicyController(
            initialHardLocked: false,
            initialDownloadWindowUnlocked: true,
            initialLanControlUnlocked: true
        )
        for forbiddenIp in ["127.0.0.1", "192.168.1.25", "10.0.0.8", "169.254.169.254", "100.64.1.1", "fd00::1", "fe80::1"] {
            XCTAssertFalse(
                HuggingFaceRedirectValidator.isGloballyRoutablePublicIp(forbiddenIp),
                "Non-public address \(forbiddenIp) MUST be rejected by public-unicast SSRF guard"
            )
            let headProbe = DeviceLibraryAndEndpointProbeView.probeHttpsHead(
                "https://rebind-target.example/feed",
                policyController: openPolicy,
                client: client,
                dnsResolver: { _ in [forbiddenIp] }
            )
            XCTAssertEqual(headProbe["blocked"] as? Bool, true, "probeHttpsHead must block \(forbiddenIp)")

            let airlock = SocialAirlockBridge(
                policyController: openPolicy,
                dnsResolver: { _ in [forbiddenIp] }
            )
            do {
                _ = try await airlock.pullAuthorizedGet(
                    client: client,
                    grantId: "g_ssrf",
                    url: "https://rebind-target.example/feed.xml"
                )
                XCTFail("SocialAirlockBridge MUST block non-public resolved IP \(forbiddenIp)")
            } catch let err as AirGapNetworkError {
                XCTAssertEqual(err, .disallowedResolvedIp(host: "rebind-target.example", ip: forbiddenIp))
            }
        }
    }

    @MainActor
    func testP1_9c_9d_SignedPollAndDecideEnforcementSessionRehydrationFailedRepairRollbackSingleOpCancelAndDeferredDestroy() async throws {
        let policy = AirGapTransferPolicyController(initialHardLocked: false, initialLanControlUnlocked: true)
        let transport = SovereignLanPinnedTransport(
            transferPolicy: policy,
            resolver: { _ in ["192.168.1.42"] },
            protocolClasses: [MockSovereignLanUrlProtocol.self]
        )
        let p256Key = P256.Signing.PrivateKey()
        let store = ControlPlaneStore(
            transferPolicy: policy,
            transport: transport,
            hardwareApprovalSigner: { [weak self] appr, dec, note in
                guard let self else { return nil }
                return try? self.makeSignedHardwareAssertion(privateKey: p256Key, approval: appr, decision: dec, modifyNote: note)
            }
        )
        try attachPairedApprovalTestClient(to: store, endpoint: "http://192.168.1.42:8080")

        // 1. P1 #9c: `refreshFromDesktopMeshAsync` MUST reject unsigned `MeshApprovalsPollEnvelope`!
        let secret = testSessionSecret
        MockSovereignLanUrlProtocol.configure { [weak self] req in
            let unsignedPoll = Data(
                #"""
                {"approvals":[],"count":0,"polled_at_unix_ms":1760000000000,"approvals_digest_sha256":"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855","cloud_bytes_sent":0}
                """#.utf8
            )
            let resp = self!.makeAuthenticatedHttpResponse(for: req, statusCode: 200, body: unsignedPoll, secret: secret)
            return (resp, unsignedPoll, nil)
        }
        let unsignedPollResult = await store.refreshFromDesktopMeshAsync(airGapHardLock: false)
        if case .failure(.networkFailure(let detail)) = unsignedPollResult {
            XCTAssertTrue(detail.lowercased().contains("signature") || detail.lowercased().contains("poll"))
        } else {
            XCTFail("Expected .networkFailure on unsigned poll response, got \(unsignedPollResult)")
        }

        // Valid desktop Ed25519-signed poll envelope succeeds!
        let desktopKey = testDesktopSigningKey
        let desktopPub = testDesktopPubkeyHex
        let desktopFp = testDesktopFingerprintHex
        let pairedDevId = store.pairedDeviceId
        MockSovereignLanUrlProtocol.configure { [weak self] req in
            let tsStr = req.value(forHTTPHeaderField: "x-selfware-mesh-ts") ?? "1760000000000"
            let reqTs = UInt64(tsStr) ?? 1_760_000_000_000
            let polledAt = reqTs + 5
            let emptyDigest = MeshProtocolSchemas.computeApprovalsDigestSha256(approvals: [])
            let tx = MeshProtocolSchemas.buildPollAckTranscript(
                deviceId: pairedDevId,
                requestTimestampMs: reqTs,
                polledAtUnixMs: polledAt,
                count: 0,
                approvalsDigestSha256: emptyDigest
            )
            let sig = try desktopKey.signature(for: Data(tx.utf8))
            let signedObj: [String: Any] = [
                "approvals": [],
                "count": 0,
                "polled_at_unix_ms": polledAt,
                "approvals_digest_sha256": emptyDigest,
                "desktop_public_key_hex": desktopPub,
                "desktop_fingerprint_hex": desktopFp,
                "desktop_signature_hex": MeshHexCodec.encodeHex(sig),
                "cloud_bytes_sent": 0,
            ]
            let body = try JSONSerialization.data(withJSONObject: signedObj)
            let resp = self!.makeAuthenticatedHttpResponse(for: req, statusCode: 200, body: body, secret: secret)
            return (resp, body, nil)
        }
        let signedPollResult = await store.refreshFromDesktopMeshAsync(airGapHardLock: false)
        XCTAssertEqual(signedPollResult, .success([]))

        // 2. P1 #9c: `submitLiveApprovalDecision` MUST reject `desktop_signature_hex == nil`!
        let liveCard = makeValidLiveApproval(id: "appr_nosig_01")
        store.livePendingApprovals = [liveCard]
        MockSovereignLanUrlProtocol.configure { [weak self] req in
            let body = try self!.makeVerifiedDecideAckData(
                for: liveCard,
                decision: "once",
                includeDesktopSignature: false
            )
            let resp = self!.makeAuthenticatedHttpResponse(
                for: req,
                statusCode: 200,
                body: body,
                secret: secret,
                approvalId: liveCard.approvalId,
                decision: "once"
            )
            return (resp, body, nil)
        }
        let nilSigDecide = await store.submitLiveApprovalDecision(
            for: liveCard,
            decision: "once",
            modifyNote: nil,
            airGapHardLock: false
        )
        if case .verifiedAccepted = nilSigDecide {
            XCTFail("submitLiveApprovalDecision MUST reject nil desktopSignatureHex")
        }
        XCTAssertEqual(store.livePendingApprovals.count, 1, "Approval must remain pending when desktopSignatureHex is nil")

        // 3. P1 #9d: Rehydration of `"paired_mesh_session"` requires `desktop_ack_verified == true` AND failed re-pair clears unverified session!
        final class RehydrationMockClient: @unchecked Sendable, SelfwareSubstrateManaging {
            var vaultKeyBackedByKeychain: Bool { true }
            var vaultKeyProvenance: KeyOriginProvenance { .keychainSoftware }
            var simulatedSession: QrPinnedMeshSession?
            var currentQrPinnedSession: QrPinnedMeshSession? {
                guard let s = simulatedSession, s.desktopAckVerified else { return nil }
                return s
            }
            func reloadNativePairedMeshSession() -> QrPinnedMeshSession? {
                currentQrPinnedSession
            }
            var cancelledIds: [UInt64] = []

            func probeDevice() throws -> DeviceProbeReport {
                DeviceProbeReport(totalRamBytes: 8_000_000_000, availableRamBytes: 4_000_000_000, jetsamTier: "pro", recommendedKvPrecision: .rotatedQ4_0, recommendedMaxContext: 4096, gpuBackend: "Metal")
            }
            func loadModels(modelsDir: URL) throws -> LoadedModelsReport {
                LoadedModelsReport(ok: true, modelsDir: modelsDir.path, routerReady: false, builderReady: false, backend: "cpu")
            }
            func voiceCommand(transcript: String, activeAppId: String?, onToken: ((String) -> Void)?) throws -> VoiceCommandResult {
                VoiceCommandResult(ok: true, inferenceMode: .offlineDeterministic, toolName: "noop", spokenReply: "")
            }
            func dispatchAction(appId: String, actionId: String, inputs: [String: Any], searchQuery: String?, activeTab: String?) throws -> ActionDispatchResult {
                throw SelfwareCoreError.backendError("unused")
            }
            func routeVoiceIntent(transcript: String) throws -> VoiceIntentResult {
                VoiceIntentResult(intent: "noop", targetAppId: nil, spokenReply: "", confidence: 1.0, routedByModel: "test")
            }
            func buildOrEditMicroApp(appId: String, voiceInstruction: String, onToken: @escaping (String) -> Bool) throws -> MicroAppBundle {
                throw SelfwareCoreError.backendError("unused")
            }
            func cancelOperation(_ operationId: UInt64) -> Int32 {
                guard operationId > 0 else { return -1 }
                cancelledIds.append(operationId)
                return 1
            }
            func listMicroApps() throws -> [MicroAppBundle] { [] }
            func getMicroApp(appId: String) throws -> MicroAppBundle { throw SelfwareCoreError.backendError("missing") }
            func rollbackMicroApp(appId: String) throws -> MicroAppBundle { throw SelfwareCoreError.backendError("missing") }
            func privacyLedger() throws -> PrivacyLedger {
                PrivacyLedger(privacyMode: .allowPrivateLanPairing, airGapLocked: false, cloudBytesSent: 0, lanBytesSent: 0, activeModels: [])
            }
            func jepaSuggestNextSteps(transcript: String, activeAppId: String?, topK: UInt32) throws -> JepaPredictionReport { JepaPredictionReport() }
            func pairLanNode(pairingUri: String, deviceId: String, deviceName: String, platform: String, timestampMs: UInt64, hardwareEnrollment: BiometricHardwareEnrollment) throws -> MeshPairHandshakeBundle {
                _ = hardwareEnrollment
                // Simulates native `pairLanNode` overwriting pending handshake (`desktopAckVerified = false`)
                simulatedSession = QrPinnedMeshSession(
                    endpoint: "http://192.168.1.99:7777",
                    desktopPubkeyHex: String(repeating: "11", count: 32),
                    desktopFingerprintHex: String(repeating: "22", count: 32),
                    deviceId: deviceId,
                    pinnedAtUnixMs: timestampMs,
                    desktopAckVerified: false
                )
                throw SelfwareCoreError.backendError("simulated re-pair transport/handshake failure after native pending state reset")
            }
            func signMeshPollHeaders(endpoint: String, deviceId: String, timestampMs: UInt64) throws -> MeshSignedPollHeaders {
                throw SelfwareCoreError.backendError("unused")
            }
            func decideRemoteApproval(approvalId: String, payloadSha256: String, decision: String, biometricModality: String, deviceId: String, endpoint: String?, timestampMs: UInt64, biometricChallengeNonce: String?, hardwareAssertion: BiometricHardwareAssertion) throws -> MeshApprovalDecisionBundle {
                _ = hardwareAssertion
                throw SelfwareCoreError.backendError("unused")
            }
            func clearQrPinnedSession() {
                simulatedSession = nil
            }
            func recordNetworkOutcome(_ outcome: NetworkSocketOutcome) throws -> PrivacyLedger? { try privacyLedger() }
            func onLifecycleEvent(_ event: MobileLifecycleEvent, thermalLevel: MobileThermalLevel) {}
        }

        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-w20-p19d-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }
        let vaultDir = tempDir.appendingPathComponent("vault", isDirectory: true)
        try FileManager.default.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        _ = Darwin.chmod(vaultDir.path, 0o700)

        let mockClient = RehydrationMockClient()
        // Unverified native session (`desktopAckVerified == false`) MUST NOT rehydrate as paired!
        mockClient.simulatedSession = QrPinnedMeshSession(
            endpoint: "http://192.168.1.50:7777",
            desktopPubkeyHex: testDesktopPubkeyHex,
            desktopFingerprintHex: testDesktopFingerprintHex,
            deviceId: "ios-rehydrate-1",
            pinnedAtUnixMs: 1_760_000_000_000,
            desktopAckVerified: false
        )
        let unverifiedStore = ControlPlaneStore(transferPolicy: policy, transport: transport)
        unverifiedStore.configureDependencies(
            client: mockClient,
            networkController: AirGapNetworkController(initiallyHardLocked: false, nativeClient: mockClient)
        )
        XCTAssertFalse(unverifiedStore.hasVerifiedQrPinnedSession)
        XCTAssertFalse(unverifiedStore.isPairedOverLan)

        // Verified native session (`desktopAckVerified == true`) rehydrates cleanly on `ControlPlaneStore.configureDependencies`!
        let repairBioManager = SecureEnclaveBiometricKeyManager(
            keyTag: "design.selfware.tests.w20.rehydrate.\(UUID().uuidString)",
            lockDirectory: vaultDir,
            appAttestProvider: RealCborX509AppAttestProvider(appId: "TEAMID1234.design.selfware.substrate"),
            enclaveKeyProvider: DeterministicEnclaveKeyProvider(
                privateKey: p256Key,
                provenance: .secureEnclaveHardware,
                modality: "face_id"
            ),
            appAttestAppId: "TEAMID1234.design.selfware.substrate"
        )
        mockClient.simulatedSession = QrPinnedMeshSession(
            endpoint: "http://192.168.1.50:7777",
            desktopPubkeyHex: testDesktopPubkeyHex,
            desktopFingerprintHex: testDesktopFingerprintHex,
            deviceId: "ios-rehydrate-1",
            pinnedAtUnixMs: 1_760_000_000_000,
            desktopAckVerified: true
        )
        let rehydratedStore = ControlPlaneStore(transferPolicy: policy, transport: transport)
        rehydratedStore.configureDependencies(
            client: mockClient,
            networkController: AirGapNetworkController(initiallyHardLocked: false, nativeClient: mockClient),
            biometricSigner: repairBioManager
        )
        XCTAssertTrue(rehydratedStore.hasVerifiedQrPinnedSession)
        XCTAssertTrue(rehydratedStore.isPairedOverLan)
        XCTAssertEqual(rehydratedStore.pairedEndpoint, "http://192.168.1.50:7777")

        // Pre-FFI URI failure (while native session STILL has `desktopAckVerified == true`) restores the previous verified session!
        let preFfiFail = await rehydratedStore.pairDesktopNode(pairingUri: "selfware://mesh/pair?v=1&bad_missing_fields=1")
        if case .success = preFfiFail {
            XCTFail("Expected malformed re-pair URI to fail")
        }
        XCTAssertTrue(rehydratedStore.hasVerifiedQrPinnedSession, "Pre-FFI failure must preserve verified session while native desktop_ack_verified == true")

        // Post-FFI failed re-pair attempt where `client.pairLanNode` reset native `"paired_mesh_session"` to `desktop_ack_verified == false`
        // MUST clear `qrPinnedSession` instead of showing stale paired UI!
        let repairSecretHex = String(repeating: "7e", count: 32)
        let failedRepair = await rehydratedStore.pairDesktopNode(
            pairingUri: "selfware://mesh/pair?v=1&ep=http%3A%2F%2F192.168.1.99%3A7777&pk=\(testDesktopPubkeyHex)&sec=\(repairSecretHex)&fp=\(testDesktopFingerprintHex)"
        )
        if case .success = failedRepair {
            XCTFail("Expected simulated re-pair failure")
        }
        XCTAssertFalse(rehydratedStore.hasVerifiedQrPinnedSession, "Failed re-pair with native desktop_ack_verified == false must clear paired state")
        XCTAssertFalse(rehydratedStore.isPairedOverLan)

        // 4. P1 #9d: Single-operation `cancelOperation(opId)` never falls back to `0`!
        rehydratedStore.beginActiveOperation(id: 901)
        XCTAssertNoThrow(try rehydratedStore.cancelActiveNativeOperation())
        XCTAssertEqual(mockClient.cancelledIds, [901])
        XCTAssertEqual(mockClient.cancelOperation(0), -1)

        // 5. P1 #9d: `SelfwareSubstrateClient.cancelOperation(0)` returns `-1` and `healthWipeAll` / `close` work cleanly without synchronous UAF!
        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.tests.w20.p19d.\(UUID().uuidString)",
            account: "vault_key"
        )
        defer { try? keychain.deleteKey(fallbackFileURL: SelfwareSubstrateClient.developmentFallbackKeyURL(in: vaultDir)) }
        let realClient = try SelfwareSubstrateClient(
            modelsDirectory: tempDir.appendingPathComponent("models", isDirectory: true),
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .sovereignDeviceOnly
        )
        defer { realClient.close() }
        XCTAssertEqual(realClient.cancelOperation(0), -1, "cancelOperation(0) MUST return -1 and never nuke unrelated operations")
        XCTAssertEqual(realClient.cancelOperation(999_999), -1, "Unknown single opId must return -1 honestly without cancel-all fallback")
    }

    @MainActor
    func testP1_9e_ByteRangeResumableDownloads206_200_416BackupRestorationAndConfiguredRuntimeBudgets() async throws {
        let fm = FileManager.default
        let tempDir = fm.temporaryDirectory
            .appendingPathComponent("sw-w20-p19e-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = tempDir.appendingPathComponent("models", isDirectory: true)
        let vaultDir = tempDir.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        defer { try? fm.removeItem(at: tempDir) }

        // Deterministic 128-byte GGUF payload (`"GGUF"` magic + 124 bytes)
        let fullPayload: Data = {
            var buf = Data([0x47, 0x47, 0x55, 0x46])
            for idx in 0..<124 {
                buf.append(UInt8((idx * 7 + 13) & 0xFF))
            }
            return buf
        }()
        let expectedSha = SHA256.hash(data: fullPayload).map { String(format: "%02x", $0) }.joined()
        let prefix64 = Data(fullPayload.prefix(64))
        let suffix64 = Data(fullPayload.suffix(64))
        final class RangeCaptureBox: @unchecked Sendable {
            var range206: String?
            var range200: String?
        }
        let rangeCapture = RangeCaptureBox()

        let dlCfg = URLSessionConfiguration.ephemeral
        dlCfg.protocolClasses = [MockSovereignLanUrlProtocol.self]
        let dlNet = AirGapNetworkController(
            initiallyHardLocked: false,
            configuration: dlCfg,
            dnsResolver: { _ in ["18.160.200.50"] }
        )
        let modelUrl = URL(string: "https://huggingface.co/selfware/test-resumable.gguf")!

        // 1. `206 Partial Content` with matching `Content-Range: bytes 64-127/128` appends from offset 64!
        let part206 = modelsDir.appendingPathComponent("sw-stream-m206.gguf.part")
        try prefix64.write(to: part206)
        MockSovereignLanUrlProtocol.configure { req in
            rangeCapture.range206 = req.value(forHTTPHeaderField: "Range")
            let resp = HTTPURLResponse(
                url: req.url!,
                statusCode: 206,
                httpVersion: "HTTP/1.1",
                headerFields: [
                    "Content-Range": "bytes 64-127/128",
                    "Content-Length": "64",
                ]
            )!
            return (resp, suffix64, nil)
        }
        let exp206 = expectation(description: "206 Partial Content resume completes")
        _ = try dlNet.startModelDownload(
            modelId: "m206",
            url: modelUrl,
            expectedSizeBytes: 128,
            expectedSha256: expectedSha,
            partFileURL: part206,
            callbacks: AirGapNetworkController.DownloadCallbacks(
                onProgress: { _, _ in },
                onFinishedFile: { loc, _ in
                    XCTAssertEqual(loc.standardizedFileURL, part206.standardizedFileURL)
                    exp206.fulfill()
                },
                onCompleteError: { err, _, _ in
                    XCTFail("Unexpected 206 error: \(String(describing: err))")
                }
            )
        )
        await fulfillment(of: [exp206], timeout: 3.0)
        XCTAssertEqual(rangeCapture.range206, "bytes=64-")
        XCTAssertEqual(try Data(contentsOf: part206), fullPayload)
        XCTAssertEqual(LocalModelInstaller.computeSha256Hex(forFileAt: part206), expectedSha)

        // 2. `200 OK` (server ignored Range) truncates `.part` to 0, resets offset, and writes full 128 bytes cleanly!
        let part200 = modelsDir.appendingPathComponent("sw-stream-m200.gguf.part")
        try Data(repeating: 0xEE, count: 48).write(to: part200)
        MockSovereignLanUrlProtocol.configure { req in
            rangeCapture.range200 = req.value(forHTTPHeaderField: "Range")
            let resp = HTTPURLResponse(
                url: req.url!,
                statusCode: 200,
                httpVersion: "HTTP/1.1",
                headerFields: ["Content-Length": "128"]
            )!
            return (resp, fullPayload, nil)
        }
        let exp200 = expectation(description: "200 OK full reset completes")
        _ = try dlNet.startModelDownload(
            modelId: "m200",
            url: modelUrl,
            expectedSizeBytes: 128,
            expectedSha256: expectedSha,
            partFileURL: part200,
            callbacks: AirGapNetworkController.DownloadCallbacks(
                onProgress: { _, _ in },
                onFinishedFile: { _, _ in exp200.fulfill() },
                onCompleteError: { err, _, _ in XCTFail("Unexpected 200 error: \(String(describing: err))") }
            )
        )
        await fulfillment(of: [exp200], timeout: 3.0)
        XCTAssertEqual(rangeCapture.range200, "bytes=48-")
        XCTAssertEqual(try Data(contentsOf: part200), fullPayload, "200 OK must ftruncate(fd, 0) so stale 48-byte prefix is never duplicated")

        // 3a. `416 Range Not Satisfiable` when `.part` size & SHA-256 ALREADY match expected artifact -> promotes cleanly!
        let part416Ok = modelsDir.appendingPathComponent("sw-stream-m416ok.gguf.part")
        try fullPayload.write(to: part416Ok)
        MockSovereignLanUrlProtocol.configure { req in
            let resp = HTTPURLResponse(url: req.url!, statusCode: 416, httpVersion: "HTTP/1.1", headerFields: nil)!
            return (resp, Data(), nil)
        }
        let exp416Ok = expectation(description: "416 matching SHA-256 promotes cleanly")
        _ = try dlNet.startModelDownload(
            modelId: "m416ok",
            url: modelUrl,
            expectedSizeBytes: 128,
            expectedSha256: expectedSha,
            partFileURL: part416Ok,
            callbacks: AirGapNetworkController.DownloadCallbacks(
                onProgress: { _, _ in },
                onFinishedFile: { _, _ in exp416Ok.fulfill() },
                onCompleteError: { err, _, _ in XCTFail("Expected 416 with matching .part to promote: \(String(describing: err))") }
            )
        )
        await fulfillment(of: [exp416Ok], timeout: 3.0)
        XCTAssertEqual(try Data(contentsOf: part416Ok), fullPayload)

        // 3b. `416 Range Not Satisfiable` when `.part` is corrupt/mismatched -> truncates `.part` to `0` bytes and fails cleanly for restart!
        let part416Bad = modelsDir.appendingPathComponent("sw-stream-m416bad.gguf.part")
        try Data(repeating: 0xAA, count: 128).write(to: part416Bad)
        let exp416Bad = expectation(description: "416 mismatched .part truncates to 0 and fails")
        _ = try dlNet.startModelDownload(
            modelId: "m416bad",
            url: modelUrl,
            expectedSizeBytes: 128,
            expectedSha256: expectedSha,
            partFileURL: part416Bad,
            callbacks: AirGapNetworkController.DownloadCallbacks(
                onProgress: { _, _ in },
                onFinishedFile: { _, _ in XCTFail("Corrupt 416 .part must not promote") },
                onCompleteError: { err, _, _ in
                    XCTAssertNotNil(err)
                    exp416Bad.fulfill()
                }
            )
        )
        await fulfillment(of: [exp416Bad], timeout: 3.0)
        XCTAssertEqual(try Data(contentsOf: part416Bad).count, 0, "Corrupt .part on HTTP 416 must be truncated to 0 bytes")

        // 4. Transient network error preserves `.part`, and explicit `purgeModel` unlinks deterministic `.part`!
        let policy = AirGapPolicyController(
            initialHardLocked: false,
            initialDownloadWindowUnlocked: true,
            initialLanControlUnlocked: true
        )
        let installer = LocalModelInstaller(modelsDirectory: modelsDir, networkController: dlNet, transferPolicy: policy)
        let catalogItem = MobileModelCatalogItem(
            id: "resumable-test",
            displayName: "Resumable Test",
            filename: "resumable-test.gguf",
            role: "Test",
            quantization: "Q4_0",
            approximateBytes: 128,
            expectedSizeBytes: 128,
            minRamGiB: 4,
            expectedSha256: expectedSha,
            downloadURL: modelUrl
        )
        let detPartURL = installer.deterministicPartFileURL(forModelId: catalogItem.id)
        XCTAssertEqual(detPartURL.lastPathComponent, "sw-stream-resumable-test.gguf.part")
        try prefix64.write(to: detPartURL)
        installer.cancelDownload(modelId: catalogItem.id)
        XCTAssertEqual(installer.existingPartBytes(forModelId: catalogItem.id), 64, "cancelDownload MUST preserve .part on disk")
        let purgedBytes = try installer.purgeModel(for: catalogItem)
        XCTAssertEqual(purgedBytes, 64)
        XCTAssertFalse(fm.fileExists(atPath: detPartURL.path), "Explicit purgeModel MUST unlink deterministic .part")

        // 5. `.bak` preserved until ALL post-relocation checks succeed, and restored if post-relocation `applyBackupExclusion` throws!
        let existingDest = modelsDir.appendingPathComponent(catalogItem.filename)
        let previousGoodWeights = Data("GGUF-previous-working-v1".utf8)
        try previousGoodWeights.write(to: existingDest)
        let stagePart = modelsDir.appendingPathComponent("sw-stream-resumable-test.gguf.part")
        try fullPayload.write(to: stagePart)
        let failedExclusionState = installer.verifyAndInstallDownloadedFile(
            for: catalogItem,
            tempLocation: stagePart,
            fsyncStagedFile: LocalModelInstaller.fsyncRegularFile(at:),
            promoteStagedItem: { staged, dest in
                _ = try fm.replaceItemAt(dest, withItemAt: staged)
            },
            fsyncModelsDirectory: LocalModelInstaller.fsyncDirectory(at:),
            applyBackupExclusion: { _ in
                throw SelfwareCoreError.keyProvisioningLockFailed("simulated post-relocation backup exclusion failure")
            }
        )
        if case .failed = failedExclusionState {} else {
            XCTFail("Expected .failed when post-relocation backup exclusion fails")
        }
        XCTAssertEqual(
            try Data(contentsOf: existingDest),
            previousGoodWeights,
            ".bak MUST be preserved until all post-relocation checks finish and MUST restore previous working GGUF on failure!"
        )

        // 6. User-configured `maxContext` and `kvPrecision` applied on `init`, `loadModels`, post-wipe reinit, and `evaluateModelCompatibility`!
        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.tests.w20.p19e.\(UUID().uuidString)",
            account: "vault_key"
        )
        defer { try? keychain.deleteKey(fallbackFileURL: SelfwareSubstrateClient.developmentFallbackKeyURL(in: vaultDir)) }
        let budgetClient = try SelfwareSubstrateClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .sovereignDeviceOnly,
            maxContext: 4096,
            kvPrecision: .gsqQ4_0
        )
        defer { budgetClient.close() }
        XCTAssertEqual(budgetClient.maxContext, 4096)
        XCTAssertEqual(budgetClient.kvPrecision, .gsqQ4_0)
        XCTAssertEqual((try budgetClient.loadModels(modelsDir: modelsDir)).kvPrecision, .gsqQ4_0)

        try budgetClient.updateRuntimeBudgets(maxContext: 6144, kvPrecision: .turboQuantK3V2)
        XCTAssertEqual(budgetClient.maxContext, 6144)
        XCTAssertEqual(budgetClient.kvPrecision, .turboQuantK3V2)

        _ = try budgetClient.healthWipeAll()
        // Post-wipe write triggers `ensureActiveVaultHandleForWriteLocked()` which re-initializes the native handle with configured budgets!
        let postWipeLoaded = try budgetClient.loadModels(modelsDir: modelsDir)
        XCTAssertEqual(postWipeLoaded.kvPrecision, .turboQuantK3V2)
        XCTAssertEqual(budgetClient.maxContext, 6144)
        XCTAssertEqual(budgetClient.kvPrecision, .turboQuantK3V2)

        let compat = try budgetClient.evaluateModelCompatibility(
            probeOverrideJson: #"{"platform":"macos","is_simulator":false,"total_ram_mb":16384,"available_ram_mb":8192,"free_storage_mb":64000,"thermal_state":"nominal"}"#,
            modelsDir: modelsDir
        )
        XCTAssertFalse(compat.models.isEmpty)
    }

    @MainActor
    func testP2_10b_10c_RejectWeakExamplePqSeedsRequiredActionVersionsWidgetKindThreadingAndCanonicalPreReviewFsrs5() async throws {
        // 1. P2 #10b: Reject weak, all-zero, repeating, and sequential example PQ seeds; accept high-entropy 32-byte key!
        let weakSeeds = [
            "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f",
            "1f1e1d1c1b1a191817161514131211100f0e0d0c0b0a09080706050403020100",
            String(repeating: "00", count: 32),
            String(repeating: "ff", count: 32),
            String(repeating: "deadbeef", count: 8),
            "020406080a0c0e10121416181a1c1e20222426282a2c2e30323436383a3c3e40", // step=2 arithmetic progression
        ]
        for weak in weakSeeds {
            XCTAssertThrowsError(
                try Swpqp1MultiQrEngine.validateHighEntropySeedHex(weak),
                "Weak/sequential/repeating seed '\(weak)' MUST be rejected"
            )
            XCTAssertTrue(Swpqp1MultiQrEngine.generateTenQrFrames(seedHex: weak).isEmpty)
        }

        let strongSeed = "7a3f9c1e5b8d2460c9e1a7f34b82d650e3c791a5f2b68d409c1e7a3b5d9f2468"
        let strongFrames = try Swpqp1MultiQrEngine.generateTenQrFramesChecked(seedHex: strongSeed)
        XCTAssertEqual(strongFrames.count, 10)
        XCTAssertTrue(Swpqp1MultiQrEngine.verifyQrFramesOffline(strongFrames).verified)

        // 2. P2 #10c: `buildWidgetActionJson` requires explicit `expectedVersion` & `opGeneration` and serializes `"widget_kind"`!
        let widgetJsonStr = try SelfwareSubstrateClient.buildWidgetActionJson(
            appId: "study_deck",
            expectedVersion: 7,
            opGeneration: 19,
            actionId: "act_review",
            inputs: [
                "id": .string("card_1"),
                "rating": .number(3),
                "prev_stability_days": .null,
                "prev_difficulty": .null,
            ],
            searchQuery: nil,
            activeTab: "tab_study",
            widgetKind: "FlashcardDeck"
        )
        let widgetJsonObj = try XCTUnwrap(
            try JSONSerialization.jsonObject(with: Data(widgetJsonStr.utf8)) as? [String: Any]
        )
        XCTAssertEqual(widgetJsonObj["expected_version"] as? Int, 7)
        XCTAssertEqual(widgetJsonObj["op_generation"] as? UInt64 ?? UInt64(widgetJsonObj["op_generation"] as? Int ?? 0), 19)
        XCTAssertEqual(widgetJsonObj["widget_kind"] as? String, "FlashcardDeck")
        let serializedInputs = try XCTUnwrap(widgetJsonObj["inputs"] as? [String: Any])
        XCTAssertEqual(serializedInputs["widget_kind"] as? String, "FlashcardDeck")
        XCTAssertNil(serializedInputs["prev_stability_days"])
        XCTAssertNil(serializedInputs["prev_difficulty"])

        // 3. P2 #10c: Canonical pre-review FSRS-5 `FlashcardDeck` payload (`buildCanonicalFlashcardReviewInputs`):
        // - Unreviewed card (`reps == 0`) omits `prev_stability_days` and `prev_difficulty` (`nil` -> `Option<f64>::None`), sends `elapsed_days: 0.0`,
        //   `current_day` from `appState`, custom `*_field` names, and ZERO pre-computed post-review stability/difficulty!
        let unreviewedRec: [String: JsonValue] = [
            "id": .string("c_unreviewed"),
            "front": .string("What is ML-DSA-65?"),
            "back": .string("FIPS 204 lattice signature"),
            "custom_s": .number(1.2),
            "custom_d": .number(5.0),
            "custom_due": .number(1),
            "custom_reps": .number(0),
            "custom_lapses": .number(0),
        ]
        let unreviewedPayload = SelfwareFsrs5.buildCanonicalFlashcardReviewInputs(
            record: unreviewedRec,
            rating: 3,
            stateCurrentDay: 12.0,
            collection: "deck_items",
            stabilityField: "custom_s",
            difficultyField: "custom_d",
            dueField: "custom_due",
            repsField: "custom_reps",
            lapsesField: "custom_lapses"
        )
        XCTAssertEqual(unreviewedPayload["widget_kind"] as? String, "FlashcardDeck")
        XCTAssertEqual(unreviewedPayload["id"] as? String, "c_unreviewed")
        XCTAssertEqual(unreviewedPayload["rating"] as? Int, 3)
        XCTAssertNil(unreviewedPayload["prev_stability_days"], "Unreviewed card MUST omit prev_stability_days (nil)")
        XCTAssertNil(unreviewedPayload["prev_difficulty"], "Unreviewed card MUST omit prev_difficulty (nil)")
        // Verify unreviewed canonical payload also round-trips cleanly through native `sw_mobile_build_widget_action_json`!
        let unreviewedActionJson = try SelfwareSubstrateClient.buildWidgetActionJson(
            appId: "study_deck",
            expectedVersion: 2,
            opGeneration: 5,
            actionId: "act_review",
            inputs: unreviewedPayload.mapValues { JsonValue.fromAny($0) },
            widgetKind: "FlashcardDeck"
        )
        XCTAssertTrue(unreviewedActionJson.contains("FlashcardDeck"))
        XCTAssertEqual(unreviewedPayload["prev_reps"] as? Int, 0)
        XCTAssertEqual(unreviewedPayload["prev_lapses"] as? Int, 0)
        XCTAssertEqual(unreviewedPayload["elapsed_days"] as? Double, 0.0)
        XCTAssertEqual(unreviewedPayload["current_day"] as? UInt64, 12)
        XCTAssertEqual(unreviewedPayload["last_review_day"] as? UInt64, 12)
        XCTAssertEqual(unreviewedPayload["stability_field"] as? String, "custom_s")
        XCTAssertEqual(unreviewedPayload["difficulty_field"] as? String, "custom_d")
        XCTAssertEqual(unreviewedPayload["due_field"] as? String, "custom_due")
        XCTAssertEqual(unreviewedPayload["reps_field"] as? String, "custom_reps")
        XCTAssertEqual(unreviewedPayload["lapses_field"] as? String, "custom_lapses")
        XCTAssertNil(unreviewedPayload["custom_s"], "Swift MUST NOT pre-compute post-review custom_s in inputs")
        XCTAssertNil(unreviewedPayload["custom_d"], "Swift MUST NOT pre-compute post-review custom_d in inputs")

        // - Reviewed card (`custom_reps == 2`, `custom_s == 4.5`, `custom_d == 6.1`, `last_review_day == 10`, `stateCurrentDay == 18`)
        //   sends exact pre-review values and `elapsed_days == 8.0`!
        let reviewedRec: [String: JsonValue] = [
            "id": .string("c_reviewed"),
            "custom_s": .number(4.5),
            "custom_d": .number(6.1),
            "custom_due": .number(15),
            "custom_reps": .number(2),
            "custom_lapses": .number(1),
            "last_review_day": .number(10),
        ]
        let reviewedPayload = SelfwareFsrs5.buildCanonicalFlashcardReviewInputs(
            record: reviewedRec,
            rating: 4,
            stateCurrentDay: 18.0,
            collection: "deck_items",
            stabilityField: "custom_s",
            difficultyField: "custom_d",
            dueField: "custom_due",
            repsField: "custom_reps",
            lapsesField: "custom_lapses"
        )
        XCTAssertEqual(reviewedPayload["prev_stability_days"] as? Double ?? -1, 4.5, accuracy: 1e-9)
        XCTAssertEqual(reviewedPayload["prev_difficulty"] as? Double ?? -1, 6.1, accuracy: 1e-9)
        XCTAssertEqual(reviewedPayload["prev_reps"] as? Int, 2)
        XCTAssertEqual(reviewedPayload["prev_lapses"] as? Int, 1)
        XCTAssertEqual(reviewedPayload["elapsed_days"] as? Double ?? -1, 8.0, accuracy: 1e-9)
        XCTAssertEqual(reviewedPayload["current_day"] as? UInt64, 18)
        XCTAssertEqual(reviewedPayload["last_review_day"] as? UInt64, 18)

        // 4. Thread `widgetKind` end-to-end through `SubstrateAppCoordinator.dispatchWidgetActionFenced` -> `SelfwareSubstrateManaging`!
        final class WidgetCaptureClient: @unchecked Sendable, SelfwareSubstrateManaging {
            var vaultKeyBackedByKeychain: Bool { true }
            var vaultKeyProvenance: KeyOriginProvenance { .keychainSoftware }
            var currentRuntimeOpGeneration: UInt64 { 33 }
            var capturedExpectedVersion: Int?
            var capturedOpGeneration: UInt64?
            var capturedWidgetKind: String?
            let seededApp = MicroAppBundle(
                appId: "flash_app",
                name: "Flashcards",
                version: 5,
                summary: "FSRS-5 deck",
                ui: UiNode(id: "deck1", kind: .flashcardDeck, repsField: "custom_reps", lapsesField: "custom_lapses"),
                renderedState: RenderedAppState(appId: "flash_app", version: 5)
            )
            func probeDevice() throws -> DeviceProbeReport {
                DeviceProbeReport(totalRamBytes: 8_000_000_000, availableRamBytes: 4_000_000_000, jetsamTier: "pro", recommendedKvPrecision: .rotatedQ4_0, recommendedMaxContext: 4096, gpuBackend: "Metal")
            }
            func loadModels(modelsDir: URL) throws -> LoadedModelsReport {
                LoadedModelsReport(ok: true, modelsDir: modelsDir.path, routerReady: false, builderReady: false, backend: "cpu")
            }
            func voiceCommand(transcript: String, activeAppId: String?, onToken: ((String) -> Void)?) throws -> VoiceCommandResult {
                VoiceCommandResult(ok: true, inferenceMode: .offlineDeterministic, toolName: "noop", spokenReply: "")
            }
            func dispatchAction(appId: String, actionId: String, inputs: [String: Any], searchQuery: String?, activeTab: String?) throws -> ActionDispatchResult {
                throw SelfwareCoreError.backendError("unversioned dispatchAction should not be called")
            }
            func dispatchFencedWidgetAction(
                appId: String,
                expectedVersion: Int,
                opGeneration: UInt64,
                actionId: String,
                inputs: [String: JsonValue],
                searchQuery: String?,
                activeTab: String?,
                widgetKind: String?
            ) throws -> ActionDispatchResult {
                capturedExpectedVersion = expectedVersion
                capturedOpGeneration = opGeneration
                capturedWidgetKind = widgetKind
                return ActionDispatchResult(
                    ok: true,
                    appId: appId,
                    actionId: actionId,
                    renderedState: RenderedAppState(appId: appId, version: expectedVersion + 1)
                )
            }
            func routeVoiceIntent(transcript: String) throws -> VoiceIntentResult {
                VoiceIntentResult(intent: "noop", targetAppId: nil, spokenReply: "", confidence: 1.0, routedByModel: "test")
            }
            func buildOrEditMicroApp(appId: String, voiceInstruction: String, onToken: @escaping (String) -> Bool) throws -> MicroAppBundle { seededApp }
            func cancelOperation(_ operationId: UInt64) -> Int32 { -1 }
            func listMicroApps() throws -> [MicroAppBundle] { [seededApp] }
            func getMicroApp(appId: String) throws -> MicroAppBundle { seededApp }
            func rollbackMicroApp(appId: String) throws -> MicroAppBundle { seededApp }
            func privacyLedger() throws -> PrivacyLedger {
                PrivacyLedger(privacyMode: .sovereignDeviceOnly, airGapLocked: true, cloudBytesSent: 0, lanBytesSent: 0, activeModels: [])
            }
            func jepaSuggestNextSteps(transcript: String, activeAppId: String?, topK: UInt32) throws -> JepaPredictionReport { JepaPredictionReport() }
            func pairLanNode(pairingUri: String, deviceId: String, deviceName: String, platform: String, timestampMs: UInt64, hardwareEnrollment: BiometricHardwareEnrollment) throws -> MeshPairHandshakeBundle {
                _ = hardwareEnrollment
                throw SelfwareCoreError.backendError("unused")
            }
            func signMeshPollHeaders(endpoint: String, deviceId: String, timestampMs: UInt64) throws -> MeshSignedPollHeaders {
                throw SelfwareCoreError.backendError("unused")
            }
            func decideRemoteApproval(approvalId: String, payloadSha256: String, decision: String, biometricModality: String, deviceId: String, endpoint: String?, timestampMs: UInt64, biometricChallengeNonce: String?, hardwareAssertion: BiometricHardwareAssertion) throws -> MeshApprovalDecisionBundle {
                _ = hardwareAssertion
                throw SelfwareCoreError.backendError("unused")
            }
            func recordNetworkOutcome(_ outcome: NetworkSocketOutcome) throws -> PrivacyLedger? { try privacyLedger() }
            func onLifecycleEvent(_ event: MobileLifecycleEvent, thermalLevel: MobileThermalLevel) {}
        }

        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-w20-p210c-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }
        let captureClient = WidgetCaptureClient()
        let coordinator = SubstrateAppCoordinator(
            client: captureClient,
            modelsDirectory: tempDir.appendingPathComponent("models", isDirectory: true),
            vaultDirectory: tempDir.appendingPathComponent("vault", isDirectory: true),
            airGapController: AirGapNetworkController(initiallyHardLocked: true)
        )
        coordinator.selectApp(captureClient.seededApp)
        let ok = await coordinator.dispatchWidgetActionFenced(
            actionId: "act_review",
            inputs: unreviewedPayload.mapValues { JsonValue.fromAny($0) },
            searchQuery: nil,
            activeTab: nil,
            widgetKind: "FlashcardDeck"
        )
        XCTAssertTrue(ok)
        XCTAssertEqual(captureClient.capturedExpectedVersion, 5)
        XCTAssertEqual(captureClient.capturedOpGeneration, 33)
        XCTAssertEqual(captureClient.capturedWidgetKind, "FlashcardDeck")
    }

    // MARK: - 25. Wave 20 Blindspots: App Attest Fail-Closed AppId, Both-Decision Assertions, v2 Dishonest TOCTOU & Poll Reconciliation, Policy Windows, If-Range Resume, & Real UTC Epoch Day FSRS

    @MainActor
    func testWave20Blindspots_AppAttestFailClosedAppIdDenyAssertionV2ReconciliationPolicyWindowsAndFsrsUtcDay() async throws {
        // 1. P0 #2: `resolveAppleAppAttestAppId` MUST fail closed when unconfigured or given unresolved `$(...)` placeholders!
        XCTAssertThrowsError(
            try MeshProtocolSchemas.resolveAppleAppAttestAppId(
                explicitAppId: nil,
                bundle: Bundle(),
                environment: [:]
            )
        )
        XCTAssertThrowsError(
            try MeshProtocolSchemas.resolveAppleAppAttestAppId(
                explicitAppId: "$(AppIdentifierPrefix)design.selfware.substrate",
                bundle: Bundle(),
                environment: [:]
            )
        )
        XCTAssertEqual(
            try MeshProtocolSchemas.resolveAppleAppAttestAppId(
                explicitAppId: "AB12.design.selfware.substrate",
                bundle: Bundle(),
                environment: [:]
            ),
            "AB12.design.selfware.substrate"
        )
        XCTAssertEqual(
            try MeshProtocolSchemas.resolveAppleAppAttestAppId(
                explicitAppId: "ABCDEFGHIJKLMNOP.design.selfware.substrate",
                bundle: Bundle(),
                environment: [:]
            ),
            "ABCDEFGHIJKLMNOP.design.selfware.substrate"
        )

        // 2. P0 #2: `SelfwareSubstrateClient.decideRemoteApproval` requires non-empty Base64 `appAttestAssertionB64` on BOTH `"once"` AND `"deny"`!
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-w20-blindspots-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = tempDir.appendingPathComponent("models", isDirectory: true)
        let vaultDir = tempDir.appendingPathComponent("vault", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }
        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.tests.w20.blindspots.\(UUID().uuidString)",
            account: "vault_key"
        )
        defer { try? keychain.deleteKey(fallbackFileURL: SelfwareSubstrateClient.developmentFallbackKeyURL(in: vaultDir)) }
        let client = try SelfwareSubstrateClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .allowPrivateLanPairing
        )
        defer { client.close() }

        let key = P256.Signing.PrivateKey()
        let sig = try key.signature(for: Data("tx".utf8))
        let missingAppAttestAssertion = BiometricHardwareAssertion(
            provenance: .secureEnclaveHardware,
            biometricModality: "face_id",
            p256PublicKeyX963Hex: MeshHexCodec.encodeHex(key.publicKey.x963Representation),
            p256PublicKeyDerHex: MeshHexCodec.encodeHex(key.publicKey.derRepresentation),
            signatureDerHex: MeshHexCodec.encodeHex(sig.derRepresentation),
            signatureRawHex: MeshHexCodec.encodeHex(sig.rawRepresentation),
            transcript: "tx",
            timestampMs: 1_760_000_000_000,
            appAttestAssertionB64: nil
        )
        for dec in ["once", "deny"] {
            XCTAssertThrowsError(
                try client.decideRemoteApproval(
                    approvalId: "appr_req_attest",
                    payloadSha256: String(repeating: "aa", count: 32),
                    decision: dec,
                    biometricModality: "face_id",
                    deviceId: "ios-selfware-mobile",
                    endpoint: "http://192.168.1.42:7777",
                    timestampMs: 1_760_000_000_000,
                    biometricChallengeNonce: "nonce_1234567890",
                    hardwareAssertion: missingAppAttestAssertion
                ),
                "decideRemoteApproval MUST require appAttestAssertionB64 on '\(dec)'"
            )
        }

        // 3. P0 #3: Dishonest `toctouMode == "closure"` + `workspaceToctouVerified == true`, or missing `expectedDesktopPubkeyHex` / `deviceId`, MUST fail closed!
        let nowMs = UInt64(Date().timeIntervalSince1970 * 1000)
        let card = makeValidLiveApproval(id: "appr_dishonest_01")
        let dishonestTx = MeshProtocolSchemas.buildDecideAckTranscript(
            approvalId: card.approvalId,
            deviceId: "ios-selfware-mobile",
            decision: "once",
            permissionAnswer: "once",
            payloadSha256: card.payloadSha256,
            toctouMode: "closure",
            toctouVerified: true,
            workspaceToctouVerified: true,
            closureToctouVerified: true,
            idempotentReplay: false,
            hardwareAttestationVerified: true,
            decidedAtUnixMs: nowMs,
            cloudBytesSent: 0
        )
        let dishonestSig = MeshHexCodec.encodeHex(try testDesktopSigningKey.signature(for: Data(dishonestTx.utf8)))
        let dishonestAck = MeshDecideAckEnvelope(
            status: "decided",
            idempotentReplay: false,
            approvalId: card.approvalId,
            decision: "once",
            permissionAnswer: "once",
            payloadSha256: card.payloadSha256,
            decidedByDeviceId: "ios-selfware-mobile",
            toctouMode: "closure",
            toctouVerified: true,
            workspaceToctouVerified: true,
            closureToctouVerified: true,
            biometricKeySignatureValid: true,
            hardwareAttestationVerified: true,
            biometricVerified: true,
            decidedAtUnixMs: nowMs,
            desktopPublicKeyHex: testDesktopPubkeyHex,
            desktopFingerprintHex: testDesktopFingerprintHex,
            desktopSignatureHex: dishonestSig
        )
        XCTAssertFalse(dishonestAck.hasVerifiedDualToctouProof)
        XCTAssertThrowsError(
            try dishonestAck.verifyForCommit(
                expectedApproval: card,
                requestedDecision: "once",
                nowUnixMs: nowMs,
                expectedDesktopPubkeyHex: testDesktopPubkeyHex,
                deviceId: "ios-selfware-mobile"
            )
        )
        XCTAssertThrowsError(
            try dishonestAck.verifyForCommit(
                expectedApproval: card,
                requestedDecision: "once",
                nowUnixMs: nowMs,
                expectedDesktopPubkeyHex: nil,
                deviceId: "ios-selfware-mobile"
            )
        )

        // 4. P0 #3: `409` / `410` / `404` and `200 (idempotentReplay == true)` on `/decide` reconcile via desktop-signed `/approvals` poll into `.reconciled`!
        let policy = AirGapTransferPolicyController(initialHardLocked: false, initialLanControlUnlocked: true)
        let transport = SovereignLanPinnedTransport(
            transferPolicy: policy,
            resolver: { _ in ["192.168.1.42"] },
            protocolClasses: [MockSovereignLanUrlProtocol.self]
        )
        let store = ControlPlaneStore(
            transferPolicy: policy,
            transport: transport,
            hardwareApprovalSigner: { [weak self] appr, dec, note in
                guard let self else { return nil }
                return try? self.makeSignedHardwareAssertion(privateKey: key, approval: appr, decision: dec, modifyNote: note)
            },
            sessionSecretKeychainService: "design.selfware.tests.w20.secret.\(UUID().uuidString)"
        )
        try attachPairedApprovalTestClient(to: store, endpoint: "http://192.168.1.42:8080")
        let card410 = makeValidLiveApproval(id: "appr_gone_410", nonce: "11112222333344445555666677778888")
        let cardReplay = makeValidLiveApproval(id: "appr_replay_200", nonce: "88887777666655554444333322221111")
        store.livePendingApprovals = [card410, cardReplay]

        let secret = testSessionSecret
        let desktopKey = testDesktopSigningKey
        let desktopPub = testDesktopPubkeyHex
        let desktopFp = testDesktopFingerprintHex
        let remainingAfter410 = [cardReplay]

        MockSovereignLanUrlProtocol.configure { [weak self] req in
            if req.url?.path.hasSuffix("/decide") == true {
                let errBody = Data(#"{"error":"approval_not_found","detail":"expired"}"#.utf8)
                let resp = self!.makeAuthenticatedHttpResponse(
                    for: req,
                    statusCode: 410,
                    body: errBody,
                    secret: secret,
                    approvalId: card410.approvalId,
                    decision: "once"
                )
                return (resp, errBody, nil)
            } else {
                let reqTs = UInt64(req.value(forHTTPHeaderField: "x-selfware-mesh-ts") ?? "1760000000000") ?? 1_760_000_000_000
                let polledAt = reqTs + 5
                let digest = MeshProtocolSchemas.computeApprovalsDigestSha256(approvals: remainingAfter410)
                let tx = MeshProtocolSchemas.buildPollAckTranscript(
                    deviceId: "ios-selfware-mobile",
                    requestTimestampMs: reqTs,
                    polledAtUnixMs: polledAt,
                    count: remainingAfter410.count,
                    approvalsDigestSha256: digest
                )
                let sig = try desktopKey.signature(for: Data(tx.utf8))
                let env = try MeshApprovalsPollEnvelope(
                    approvals: remainingAfter410,
                    count: remainingAfter410.count,
                    polledAtUnixMs: polledAt,
                    approvalsDigestSha256: digest,
                    desktopPublicKeyHex: desktopPub,
                    desktopFingerprintHex: desktopFp,
                    desktopSignatureHex: MeshHexCodec.encodeHex(sig),
                    cloudBytesSent: 0
                )
                let body = try JSONEncoder().encode(env)
                let resp = self!.makeAuthenticatedHttpResponse(for: req, statusCode: 200, body: body, secret: secret)
                return (resp, body, nil)
            }
        }
        let reconciled410 = await store.submitLiveApprovalDecision(
            for: card410,
            decision: "once",
            modifyNote: nil,
            airGapHardLock: false
        )
        if case .reconciled = reconciled410 {} else {
            XCTFail("Expected .reconciled on HTTP 410 confirmed evicted by signed poll, got \(reconciled410)")
        }
        XCTAssertEqual(store.submissionState(for: card410.approvalId), .reconciled)
        XCTAssertEqual(store.livePendingApprovals.map(\.approvalId), [cardReplay.approvalId])

        // 200 OK with `idempotentReplay == true` also reconciles via desktop-signed poll into `.reconciled`!
        MockSovereignLanUrlProtocol.configure { [weak self] req in
            if req.url?.path.hasSuffix("/decide") == true {
                let body = try self!.makeVerifiedDecideAckData(
                    for: cardReplay,
                    decision: "once",
                    idempotentReplay: true
                )
                let resp = self!.makeAuthenticatedHttpResponse(
                    for: req,
                    statusCode: 200,
                    body: body,
                    secret: secret,
                    approvalId: cardReplay.approvalId,
                    decision: "once"
                )
                return (resp, body, nil)
            } else {
                let reqTs = UInt64(req.value(forHTTPHeaderField: "x-selfware-mesh-ts") ?? "1760000000000") ?? 1_760_000_000_000
                let polledAt = reqTs + 5
                let digest = MeshProtocolSchemas.computeApprovalsDigestSha256(approvals: [])
                let tx = MeshProtocolSchemas.buildPollAckTranscript(
                    deviceId: "ios-selfware-mobile",
                    requestTimestampMs: reqTs,
                    polledAtUnixMs: polledAt,
                    count: 0,
                    approvalsDigestSha256: digest
                )
                let sig = try desktopKey.signature(for: Data(tx.utf8))
                let env = try MeshApprovalsPollEnvelope(
                    approvals: [],
                    count: 0,
                    polledAtUnixMs: polledAt,
                    approvalsDigestSha256: digest,
                    desktopPublicKeyHex: desktopPub,
                    desktopFingerprintHex: desktopFp,
                    desktopSignatureHex: MeshHexCodec.encodeHex(sig),
                    cloudBytesSent: 0
                )
                let body = try JSONEncoder().encode(env)
                let resp = self!.makeAuthenticatedHttpResponse(for: req, statusCode: 200, body: body, secret: secret)
                return (resp, body, nil)
            }
        }
        let reconciledReplay = await store.submitLiveApprovalDecision(
            for: cardReplay,
            decision: "once",
            modifyNote: nil,
            airGapHardLock: false
        )
        if case .reconciled = reconciledReplay {} else {
            XCTFail("Expected .reconciled on 200 idempotent_replay == true, got \(reconciledReplay)")
        }
        XCTAssertEqual(store.submissionState(for: cardReplay.approvalId), .reconciled)
        XCTAssertTrue(store.livePendingApprovals.isEmpty)

        // 5. P1 #7: `AirGapTransferPolicyController.canAuthorize` rejects `.authorizedSocialAirlockPull` and WAN HTTPS `.authorizedEndpointProbe`
        // when ONLY `lanControlExplicitlyUnlocked == true` (never allowing LAN unlock alone to open WAN/airlock transfers)!
        let lanOnlyPolicy = AirGapTransferPolicyController(initialHardLocked: false, initialLanControlUnlocked: true)
        XCTAssertTrue(
            lanOnlyPolicy.canAuthorize(
                purpose: .sovereignLanControl,
                url: URL(string: "http://192.168.1.42:7777/api/mesh/approvals")!
            )
        )
        XCTAssertTrue(
            lanOnlyPolicy.canAuthorize(
                purpose: .authorizedEndpointProbe,
                url: URL(string: "http://127.0.0.1:8080/health")!
            )
        )
        XCTAssertFalse(
            lanOnlyPolicy.canAuthorize(
                purpose: .authorizedSocialAirlockPull,
                url: URL(string: "https://api.selfware.design/v1/airlock/feed")!
            ),
            "LAN control window alone MUST NOT authorize .authorizedSocialAirlockPull"
        )
        XCTAssertFalse(
            lanOnlyPolicy.canAuthorize(
                purpose: .authorizedEndpointProbe,
                url: URL(string: "https://huggingface.co/models")!
            ),
            "LAN control window alone MUST NOT authorize WAN HTTPS .authorizedEndpointProbe"
        )
        lanOnlyPolicy.unlockDownloadWindow()
        XCTAssertTrue(
            lanOnlyPolicy.canAuthorize(
                purpose: .authorizedSocialAirlockPull,
                url: URL(string: "https://api.selfware.design/v1/airlock/feed")!
            )
        )
        XCTAssertTrue(
            lanOnlyPolicy.canAuthorize(
                purpose: .authorizedEndpointProbe,
                url: URL(string: "https://huggingface.co/models")!
            )
        )

        // 6. P1/P2 #8: FSRS real UTC epoch day `UInt64` (NEVER derived from `dueDay`), `last_review_day` persistence,
        // and top-level widget metadata forwarding in `buildWidgetActionJson`!
        let fixedDate = Date(timeIntervalSince1970: 20_805.0 * 86_400.0 + 3_600.0)
        XCTAssertEqual(SelfwareFsrs5.currentUtcEpochDay(now: fixedDate), 20_805)
        let cardWithSmallDueDay: [String: JsonValue] = [
            "id": .string("fc_utc_epoch"),
            "stability_days": .number(3.0),
            "difficulty": .number(5.2),
            "due_day": .number(5), // Small legacy dueDay MUST NEVER override real UTC epoch day!
            "reps": .number(1),
            "lapses": .number(0),
            "custom_last_rev": .number(20_800),
        ]
        let fsrsInputs = SelfwareFsrs5.buildCanonicalFlashcardReviewInputs(
            record: cardWithSmallDueDay,
            rating: 3,
            stateCurrentDay: nil,
            collection: "cards",
            lastReviewField: "custom_last_rev",
            now: fixedDate
        )
        XCTAssertEqual(fsrsInputs["current_day"] as? UInt64, 20_805, "current_day MUST be real UTC epoch day UInt64, never dueDay (5)!")
        XCTAssertEqual(fsrsInputs["last_review_day"] as? UInt64, 20_805)
        XCTAssertEqual(fsrsInputs["custom_last_rev"] as? UInt64, 20_805)
        XCTAssertEqual(fsrsInputs["last_review_field"] as? String, "custom_last_rev")
        XCTAssertEqual(fsrsInputs["elapsed_days"] as? Double ?? -1, 5.0, accuracy: 1e-9)

        let builtActionStr = try SelfwareSubstrateClient.buildWidgetActionJson(
            appId: "study_utc",
            expectedVersion: 3,
            opGeneration: 11,
            actionId: "act_review",
            inputs: fsrsInputs.mapValues { JsonValue.fromAny($0) },
            widgetKind: "FlashcardDeck"
        )
        XCTAssertFalse(
            builtActionStr.contains("\"current_day\":20805.0"),
            "current_day MUST serialize as exact JSON integer 20805, never float 20805.0: \(builtActionStr)"
        )
        let sliderActionStr = try SelfwareSubstrateClient.buildWidgetActionJson(
            appId: "controls_app",
            expectedVersion: 1,
            opGeneration: 2,
            actionId: "act_set_volume",
            inputs: [
                "widget_kind": .string("Slider"),
                "field": .string("volume"),
                "value": .number(7.5),
                "min": .number(0.0),
                "max": .number(10.0),
                "step": .number(0.5),
            ],
            widgetKind: "Slider"
        )
        XCTAssertTrue(sliderActionStr.contains("Slider"))
    }

    // MARK: - 26. Pass-2 P0 #2: Separate Client Operation IDs from Authoritative Core `opGeneration`

    @MainActor
    func testPass2P0_2_SequentialWidgetActionsAdvanceClientOpIdIndependentlyAndRejectPreCancelStaleCoreOpGeneration() async throws {
        final class OpGenFencingMockClient: @unchecked Sendable, SelfwareSubstrateManaging {
            var vaultKeyBackedByKeychain: Bool { true }
            var vaultKeyProvenance: KeyOriginProvenance { .keychainSoftware }
            var runtimeOpGen: UInt64 = 1
            var currentRuntimeOpGeneration: UInt64 { runtimeOpGen }
            var nextReservedOpId: UInt64 = 100
            var activeVersion: Int = 1
            var stateMutationsCount: Int = 0
            var recordedDispatches: [(clientOpId: UInt64?, opGeneration: UInt64, expectedVersion: Int)] = []

            var currentBundle: MicroAppBundle {
                MicroAppBundle(
                    appId: "fenced_counter_app",
                    name: "Fenced Counter",
                    version: activeVersion,
                    summary: "Op-generation fencing test app",
                    ui: UiNode(id: "root", kind: .card),
                    state: ["count": "\(stateMutationsCount)"],
                    renderedState: RenderedAppState(
                        appId: "fenced_counter_app",
                        version: activeVersion
                    )
                )
            }

            func reserveNativeOperation(kind: String) -> ReservedOperationReceipt {
                nextReservedOpId += 1
                return ReservedOperationReceipt(
                    opId: nextReservedOpId,
                    opGeneration: runtimeOpGen,
                    kind: kind,
                    isNativeReserved: true
                )
            }
            func probeDevice() throws -> DeviceProbeReport {
                DeviceProbeReport(totalRamBytes: 8_000_000_000, availableRamBytes: 4_000_000_000, jetsamTier: "pro", recommendedKvPrecision: .rotatedQ4_0, recommendedMaxContext: 4096, gpuBackend: "Metal")
            }
            func loadModels(modelsDir: URL) throws -> LoadedModelsReport {
                LoadedModelsReport(ok: true, modelsDir: modelsDir.path, routerReady: false, builderReady: false, backend: "cpu")
            }
            func voiceCommand(transcript: String, activeAppId: String?, onToken: ((String) -> Void)?) throws -> VoiceCommandResult {
                VoiceCommandResult(ok: true, inferenceMode: .offlineDeterministic, toolName: "noop", spokenReply: "")
            }
            func dispatchAction(appId: String, actionId: String, inputs: [String: Any], searchQuery: String?, activeTab: String?) throws -> ActionDispatchResult {
                throw SelfwareCoreError.backendError("unversioned dispatchAction forbidden")
            }
            func dispatchFencedWidgetAction(
                appId: String,
                expectedVersion: Int,
                opGeneration: UInt64,
                actionId: String,
                inputs: [String: JsonValue],
                searchQuery: String?,
                activeTab: String?,
                widgetKind: String?
            ) throws -> ActionDispatchResult {
                try dispatchFencedWidgetAction(
                    appId: appId,
                    expectedVersion: expectedVersion,
                    opGeneration: opGeneration,
                    clientOpId: nil,
                    actionId: actionId,
                    inputs: inputs,
                    searchQuery: searchQuery,
                    activeTab: activeTab,
                    widgetKind: widgetKind
                )
            }
            func dispatchFencedWidgetAction(
                appId: String,
                expectedVersion: Int,
                opGeneration: UInt64,
                clientOpId: UInt64?,
                actionId: String,
                inputs: [String: JsonValue],
                searchQuery: String?,
                activeTab: String?,
                widgetKind: String?
            ) throws -> ActionDispatchResult {
                guard opGeneration == runtimeOpGen else {
                    throw SelfwareCoreError.backendError(
                        "Stale core op_generation rejected (action op_generation=\(opGeneration), authoritative=\(runtimeOpGen))."
                    )
                }
                guard expectedVersion == activeVersion else {
                    throw SelfwareCoreError.backendError(
                        "Version mismatch (expected=\(expectedVersion), current=\(activeVersion))."
                    )
                }
                recordedDispatches.append((clientOpId: clientOpId, opGeneration: opGeneration, expectedVersion: expectedVersion))
                stateMutationsCount += 1
                activeVersion += 1
                return ActionDispatchResult(
                    ok: true,
                    appId: appId,
                    actionId: actionId,
                    renderedState: RenderedAppState(
                        appId: appId,
                        version: activeVersion
                    )
                )
            }
            func routeVoiceIntent(transcript: String) throws -> VoiceIntentResult {
                VoiceIntentResult(intent: "noop", targetAppId: nil, spokenReply: "", confidence: 1.0, routedByModel: "test")
            }
            func buildOrEditMicroApp(appId: String, voiceInstruction: String, onToken: @escaping (String) -> Bool) throws -> MicroAppBundle {
                currentBundle
            }
            func cancelOperation(_ operationId: UInt64) -> Int32 {
                // Core cancel increments authoritative core op_generation WITHOUT changing bundle.version!
                runtimeOpGen += 1
                return 0
            }
            func listMicroApps() throws -> [MicroAppBundle] { [currentBundle] }
            func getMicroApp(appId: String) throws -> MicroAppBundle { currentBundle }
            func rollbackMicroApp(appId: String) throws -> MicroAppBundle {
                runtimeOpGen += 1
                return currentBundle
            }
            func privacyLedger() throws -> PrivacyLedger {
                PrivacyLedger(privacyMode: .sovereignDeviceOnly, airGapLocked: true, cloudBytesSent: 0, lanBytesSent: 0, activeModels: [])
            }
            func jepaSuggestNextSteps(transcript: String, activeAppId: String?, topK: UInt32) throws -> JepaPredictionReport {
                JepaPredictionReport()
            }
            func pairLanNode(pairingUri: String, deviceId: String, deviceName: String, platform: String, timestampMs: UInt64, hardwareEnrollment: BiometricHardwareEnrollment) throws -> MeshPairHandshakeBundle {
                throw SelfwareCoreError.backendError("unused")
            }
            func signMeshPollHeaders(endpoint: String, deviceId: String, timestampMs: UInt64) throws -> MeshSignedPollHeaders {
                throw SelfwareCoreError.backendError("unused")
            }
            func decideRemoteApproval(approvalId: String, payloadSha256: String, decision: String, biometricModality: String, deviceId: String, endpoint: String?, timestampMs: UInt64, biometricChallengeNonce: String?, hardwareAssertion: BiometricHardwareAssertion) throws -> MeshApprovalDecisionBundle {
                throw SelfwareCoreError.backendError("unused")
            }
            func recordNetworkOutcome(_ outcome: NetworkSocketOutcome) throws -> PrivacyLedger? { try privacyLedger() }
            func onLifecycleEvent(_ event: MobileLifecycleEvent, thermalLevel: MobileThermalLevel) {}
        }

        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-p2-opgen-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let mockClient = OpGenFencingMockClient()
        let coordinator = SubstrateAppCoordinator(
            client: mockClient,
            modelsDirectory: tempDir.appendingPathComponent("models", isDirectory: true),
            vaultDirectory: tempDir.appendingPathComponent("vault", isDirectory: true),
            airGapController: AirGapNetworkController(initiallyHardLocked: true)
        )
        coordinator.selectApp(mockClient.currentBundle)

        // 1. Multiple sequential widget actions succeed cleanly: clientOperationId advances (1, 2, 3)
        // while authoritative coreOpGeneration remains 1!
        for expectedClientSeq in UInt64(1)...UInt64(3) {
            let ok = await coordinator.dispatchWidgetActionFenced(
                actionId: "increment_\(expectedClientSeq)",
                inputs: ["step": .number(1)],
                searchQuery: nil,
                activeTab: nil,
                widgetKind: "Button"
            )
            XCTAssertTrue(ok, "Sequential widget action #\(expectedClientSeq) should succeed")
        }
        XCTAssertEqual(mockClient.recordedDispatches.count, 3)
        XCTAssertEqual(mockClient.recordedDispatches.map(\.clientOpId), [1, 2, 3])
        XCTAssertEqual(mockClient.recordedDispatches.map(\.opGeneration), [1, 1, 1])
        XCTAssertEqual(mockClient.stateMutationsCount, 3)
        XCTAssertEqual(mockClient.activeVersion, 4)

        // Verify JSON wire builder also serializes `client_op_id` separately from `op_generation`
        let preCancelBundleVersion = mockClient.activeVersion // 4
        let preCancelCoreOpGen = mockClient.currentRuntimeOpGeneration // 1
        let preCancelFenceCoordinator = FencedWidgetActionCoordinator(
            appId: "fenced_counter_app",
            version: UInt64(preCancelBundleVersion),
            coreOpGeneration: preCancelCoreOpGen
        )
        var optimisticState = ["count": "3"]
        let preCancelToken = preCancelFenceCoordinator.beginOptimisticAction(
            actionId: "stale_pre_cancel_tap",
            appState: &optimisticState,
            optimisticPatch: ["count": "102"]
        )
        XCTAssertEqual(preCancelToken.clientOperationId, 1)
        XCTAssertEqual(preCancelToken.coreOpGeneration, 1)

        let builtWireJson = try SelfwareSubstrateClient.buildWidgetActionJson(
            appId: preCancelToken.appId,
            expectedVersion: Int(preCancelToken.expectedVersion),
            opGeneration: preCancelToken.coreOpGeneration,
            clientOpId: preCancelToken.clientOperationId,
            actionId: "stale_pre_cancel_tap",
            inputs: ["step": .number(99)]
        )
        XCTAssertTrue(builtWireJson.contains("\"op_generation\":1"), "Expected op_generation=1 in \(builtWireJson)")
        XCTAssertTrue(builtWireJson.contains("\"client_op_id\":1"), "Expected client_op_id=1 in \(builtWireJson)")

        // 2. Start an operation and call `coordinator.cancelActiveOperation()` while `bundle.version` is UNCHANGED (still 4)!
        _ = coordinator.operationController.beginOperation(kind: .voiceCommand, client: mockClient)
        _ = coordinator.cancelActiveOperation()
        XCTAssertEqual(mockClient.activeVersion, preCancelBundleVersion, "bundle.version must remain unchanged on cancel")
        XCTAssertEqual(mockClient.currentRuntimeOpGeneration, 2, "cancelActiveOperation() must bump coreOpGeneration 1 -> 2")

        // 3. The action created BEFORE `cancelActiveOperation()` (carrying opGeneration=1, even though expectedVersion=4 still matches!)
        // MUST be rejected by both `dispatchFencedWidgetAction` AND `FencedWidgetActionCoordinator` with ZERO state mutation!
        preCancelFenceCoordinator.syncCoreOpGeneration(mockClient.currentRuntimeOpGeneration)
        let commitAllowed = preCancelFenceCoordinator.commitAsyncCompletion(
            fence: preCancelToken,
            committedState: ["count": "102"],
            appState: &optimisticState
        )
        XCTAssertFalse(commitAllowed, "Pre-cancel widget action token MUST be rejected after coreOpGeneration bumped!")

        XCTAssertThrowsError(
            try mockClient.dispatchFencedWidgetAction(
                appId: preCancelToken.appId,
                expectedVersion: Int(preCancelToken.expectedVersion),
                opGeneration: preCancelToken.coreOpGeneration,
                clientOpId: preCancelToken.clientOperationId,
                actionId: "stale_pre_cancel_tap",
                inputs: ["step": .number(99)],
                searchQuery: nil,
                activeTab: nil,
                widgetKind: "Button"
            )
        )
        XCTAssertEqual(mockClient.stateMutationsCount, 3, "Rejected pre-cancel action MUST NOT mutate state!")
        XCTAssertEqual(mockClient.activeVersion, preCancelBundleVersion)
    }
}
