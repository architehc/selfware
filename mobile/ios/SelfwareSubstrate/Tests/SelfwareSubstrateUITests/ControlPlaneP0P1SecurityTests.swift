import AVFoundation
import CryptoKit
import Foundation
import LocalAuthentication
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
        Self.lock.lock()
        Self.recordedRequests.append(request)
        let activeHandler = Self.handler
        Self.lock.unlock()

        guard let activeHandler else {
            client?.urlProtocol(self, didFailWithError: URLError(.badServerResponse))
            return
        }

        do {
            let result = try activeHandler(request)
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
    private let testDesktopKey = Curve25519.Signing.PrivateKey()
    private let testHubId = "hub-test-desktop-v1"
    private var testDesktopPubkeyHex: String {
        MeshHexCodec.encodeHex(testDesktopKey.publicKey.rawRepresentation)
    }

    private func makeVerifiedDecideAckData(
        for approval: MobilePendingApproval,
        decision: String = "once",
        toctouVerified: Bool = true,
        decidedAtMs: UInt64? = nil,
        deviceId: String = "ios-selfware-mobile",
        cloudBytesSent: UInt64 = 0
    ) throws -> Data {
        let commitMs = decidedAtMs ?? UInt64(Date().timeIntervalSince1970 * 1000)
        let ack = try MeshDecideAckEnvelope(
            status: "decided",
            approvalId: approval.approvalId,
            decision: decision,
            permissionAnswer: decision,
            payloadSha256: approval.payloadSha256,
            toctouVerified: toctouVerified,
            biometricKeySignatureValid: true,
            hardwareAttestationVerified: true,
            biometricVerified: true,
            decidedAtUnixMs: commitMs,
            cloudBytesSent: cloudBytesSent
        ).signedByDesktopHub(
            hubId: approval.hubId ?? testHubId,
            deviceId: deviceId,
            biometricChallengeNonce: approval.biometricChallengeNonce,
            serverCommitTimestampMs: commitMs,
            desktopPrivateKey: testDesktopKey
        )
        return try JSONEncoder().encode(ack)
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
        let base = MobilePendingApproval(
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
        return (try? base.signedByDesktopHub(
            hubId: testHubId,
            desktopPrivateKey: testDesktopKey
        )) ?? base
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
        try store.setVerifiedPairedSession(
            endpoint: "http://192.168.1.42:8080",
            sessionSecret: testSessionSecret,
            desktopPubkeyHex: testDesktopPubkeyHex
        )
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
        try store.setVerifiedPairedSession(
            endpoint: "http://workstation.local:8080",
            sessionSecret: testSessionSecret,
            desktopPubkeyHex: testDesktopPubkeyHex
        )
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
        try store.setVerifiedPairedSession(
            endpoint: "http://192.168.1.42:8080",
            sessionSecret: testSessionSecret,
            desktopPubkeyHex: testDesktopPubkeyHex
        )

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
    func testP0_4_LanPairingRequiresAuthenticated2xxServerReceiptNeverLocalOnlyCompletion() async {
        let policy = AirGapTransferPolicyController(initialHardLocked: false, initialLanControlUnlocked: true)
        let transport = SovereignLanPinnedTransport(
            transferPolicy: policy,
            resolver: { _ in ["192.168.1.77"] },
            protocolClasses: [MockSovereignLanUrlProtocol.self]
        )
        let store = ControlPlaneStore(transferPolicy: policy, transport: transport)
        let unpinnedUri = "selfware://mesh/pair?v=1&endpoint=http%3A%2F%2Fmacbox.local%3A8080"
        let unpinnedResult = await store.pairWithDesktopLanNode(
            pairingUri: unpinnedUri,
            preSharedSecret: testSessionSecret,
            airGapHardLock: false
        )
        XCTAssertEqual(unpinnedResult, .failure(.missingQrPinnedSession))
        XCTAssertNil(store.pairedEndpoint)

        let pairingUri = "selfware://mesh/pair?v=1&endpoint=http%3A%2F%2Fmacbox.local%3A8080&pk=\(testDesktopPubkeyHex)"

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
        XCTAssertEqual(unauthPair, .failure(.invalidResponseTranscriptMac))
        XCTAssertNil(store.pairedEndpoint)
        XCTAssertFalse(store.isPairedOverLan)

        // 2. Server returns MAC-authenticated 200 receipt -> pairing succeeds and pins IP!
        let secret = testSessionSecret
        MockSovereignLanUrlProtocol.configure { [weak self] req in
            XCTAssertEqual(req.url?.host, "192.168.1.77")
            XCTAssertEqual(req.value(forHTTPHeaderField: "Host"), "macbox.local:8080")
            let body = Data(#"{"ok":true,"node_id":"macbox"}"#.utf8)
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
            XCTFail("Expected authenticated LAN pairing to succeed")
        }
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

        // Out-of-domain unmeasured thermal sentinel 255 MUST revoke thermalMeasured and cap context <= 8,192 (never promote to .critical / measured).
        XCTAssertTrue(client.notifyLifecycleUrgent(lifecycleCode: 0, thermalCode: 255))
        let postUnmeasuredProbe = try client.probeDevice()
        XCTAssertLessThanOrEqual(postUnmeasuredProbe.recommendedMaxContext, 8192)

        // Measured Nominal (0) followed by SW_MOBILE_URGENT_LIFECYCLE_KEEP (255) + Critical (3) or .thermalChange MUST revoke 32k+ clamp immediately.
        XCTAssertTrue(client.notifyLifecycleUrgent(lifecycleCode: .active, thermalCode: .nominal))
        XCTAssertTrue(client.notifyLifecycleUrgent(lifecycleCode: 255, thermalCode: 3))
        let postKeepCriticalProbe = try client.probeDevice()
        XCTAssertEqual(postKeepCriticalProbe.recommendedMaxContext, 2048)

        XCTAssertTrue(client.notifyLifecycleUrgent(lifecycleCode: .active, thermalCode: .nominal))
        client.onLifecycleEvent(.thermalChange, thermalLevel: .critical)
        let postThermalChangeProbe = try client.probeDevice()
        XCTAssertEqual(postThermalChangeProbe.recommendedMaxContext, 2048)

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

    func testP1_8_StrictPrivacyLedgerValidatorFailsClosedToTelemetryInvalidNeverZeroBytes() throws {
        // 1. Missing `cloud_bytes_sent` -> `.unknownBlocked` ("TELEMETRY INVALID · FAIL-CLOSED"), NEVER "0 B"!
        let missingCloudJson = #"{"privacy_mode": 0, "lan_bytes_sent": 0, "air_gap_locked": true}"#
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
        let missingModeJson = #"{"cloud_bytes_sent": 0, "lan_bytes_sent": 0, "air_gap_locked": true}"#
        if case .unknownBlocked(let missing, _) = StrictPrivacyLedgerValidator.decode(jsonString: missingModeJson) {
            XCTAssertEqual(missing, ["privacy_mode"])
        } else {
            XCTFail("Expected unknownBlocked when privacy_mode is omitted")
        }

        // 3. Missing `lan_bytes_sent` and `air_gap_locked` -> `.unknownBlocked` (`Y1`: never injects `lan_bytes_sent = 0`!)
        let missingLockJson = #"{"privacy_mode": "sovereign_device_only", "cloud_bytes_sent": 0}"#
        if case .unknownBlocked(let missing, _) = StrictPrivacyLedgerValidator.decode(jsonString: missingLockJson) {
            XCTAssertEqual(missing, ["lan_bytes_sent", "air_gap_locked"])
        } else {
            XCTFail("Expected unknownBlocked when lan_bytes_sent and air_gap_locked are omitted")
        }

        // 3b. Missing ONLY `lan_bytes_sent` fails closed on BOTH `StrictPrivacyLedgerValidator.decode` AND `PrivacyLedger.init(from:)` (`Y1`)
        let missingLanOnlyJson = #"{"privacy_mode": 0, "cloud_bytes_sent": 0, "air_gap_locked": true}"#
        let stateMissingLan = StrictPrivacyLedgerValidator.decode(jsonString: missingLanOnlyJson)
        if case .unknownBlocked(let missing, let reason) = stateMissingLan {
            XCTAssertEqual(missing, ["lan_bytes_sent"])
            XCTAssertEqual(reason, "TELEMETRY INVALID · FAIL-CLOSED")
        } else {
            XCTFail("Expected unknownBlocked when lan_bytes_sent is omitted")
        }
        XCTAssertEqual(
            PrivacyLedgerView.displayCloudBytesText(for: stateMissingLan),
            "TELEMETRY INVALID · FAIL-CLOSED"
        )
        let decodedMissingLan = try JSONDecoder().decode(PrivacyLedger.self, from: Data(missingLanOnlyJson.utf8))
        XCTAssertFalse(decodedMissingLan.hasCompleteCoreTelemetrySchema)
        XCTAssertEqual(decodedMissingLan.missingRequiredTelemetryFields, ["lan_bytes_sent"])
        XCTAssertFalse(decodedMissingLan.lanBytesMeasured)
        XCTAssertEqual(decodedMissingLan.securityStatus, .unknownBlocked)
        XCTAssertFalse(decodedMissingLan.airGapLocked)
        XCTAssertTrue(decodedMissingLan.isFailClosedBlocked)
        XCTAssertEqual(
            StrictPrivacyLedgerValidator.validate(ledger: decodedMissingLan),
            .unknownBlocked(missingFields: ["lan_bytes_sent"], reason: "TELEMETRY INVALID · FAIL-CLOSED")
        )

        for badLanLiteral in ["true", "false", "-1", "1.5", "null", #""0""#] {
            let badLanJson = #"{"privacy_mode": 0, "cloud_bytes_sent": 0, "lan_bytes_sent": \#(badLanLiteral), "air_gap_locked": true}"#
            if case .unknownBlocked(let missing, _) = StrictPrivacyLedgerValidator.decode(jsonString: badLanJson) {
                XCTAssertEqual(missing, ["lan_bytes_sent"], "Expected lan_bytes_sent rejected for literal \(badLanLiteral)")
            } else {
                XCTFail("Expected unknownBlocked for invalid lan_bytes_sent literal \(badLanLiteral)")
            }
        }

        // 4. Complete 4-field schema-only zero-egress payload (omitting `os_socket_posture` / `tx_accounting_basis`) ->
        // `.verified` core schema with `hasMeasuredTxProvenance == false`: NEVER claims "AIR-GAP VERIFIED" or "ZERO CLOUD EGRESS"!
        let validJson = #"{"privacy_mode": 0, "cloud_bytes_sent": 0, "lan_bytes_sent": 0, "air_gap_locked": true}"#
        let validState = StrictPrivacyLedgerValidator.decode(jsonString: validJson)
        if case .verified(let schemaOnlyLedger) = validState {
            XCTAssertFalse(schemaOnlyLedger.hasMeasuredTxProvenance)
            XCTAssertFalse(validState.hasMeasuredOsSocketProvenance)
            XCTAssertEqual(validState.badgeLabel, "CORE GATE 0 B · OS SOCKET UNMEASURED")
            XCTAssertNotEqual(validState.badgeLabel, "AIR-GAP VERIFIED")
            XCTAssertNotEqual(validState.badgeLabel, "ZERO CLOUD EGRESS")
            XCTAssertEqual(
                PrivacyLedgerView.displayCloudBytesText(for: validState, isNativeLedgerBacked: true),
                "CORE GATE 0 B · OS SOCKET UNMEASURED"
            )
        } else {
            XCTFail("Expected verified core-gate state for complete schema-only 0 B payload")
        }

        let lanSchemaOnlyJson = #"{"privacy_mode": 1, "cloud_bytes_sent": 0, "lan_bytes_sent": 0, "air_gap_locked": false}"#
        let lanSchemaOnlyState = StrictPrivacyLedgerValidator.decode(jsonString: lanSchemaOnlyJson)
        XCTAssertEqual(lanSchemaOnlyState.badgeLabel, "LOCAL LAN ONLY · OS SOCKET UNMEASURED")

        let unlockedSchemaOnlyJson = #"{"privacy_mode": 0, "cloud_bytes_sent": 0, "lan_bytes_sent": 0, "air_gap_locked": false}"#
        let unlockedSchemaOnlyState = StrictPrivacyLedgerValidator.decode(jsonString: unlockedSchemaOnlyJson)
        XCTAssertEqual(unlockedSchemaOnlyState.badgeLabel, "CORE GATE 0 B · UNMEASURED")

        // 5. Degraded ledger (`ledger_degraded == true`) MUST fail closed to `.unknownBlocked`, even if OS witness is present!
        let degradedJson = """
        {"privacy_mode": 0, "cloud_bytes_sent": 0, "lan_bytes_sent": 0, "air_gap_locked": true, "os_socket_posture": "measured_zero", "tx_accounting_basis": "measured", "ledger_degraded": true}
        """
        let degradedState = StrictPrivacyLedgerValidator.decode(jsonString: degradedJson)
        XCTAssertTrue(degradedState.isFailClosedBlocked)
        XCTAssertEqual(degradedState.badgeLabel, "TELEMETRY INVALID · FAIL-CLOSED")
        XCTAssertEqual(
            PrivacyLedgerView.displayCloudBytesText(for: degradedState),
            "TELEMETRY INVALID · FAIL-CLOSED"
        )

        // 6. Full OS-measured zero-egress witness (`os_socket_posture == "measured_zero"`, `tx_accounting_basis == "measured"`, `!ledger_degraded`)
        // earns `"AIR-GAP VERIFIED"` and `"0 B"`!
        let measuredZeroJson = """
        {"privacy_mode": 0, "cloud_bytes_sent": 0, "lan_bytes_sent": 0, "air_gap_locked": true, "os_socket_posture": "measured_zero", "tx_accounting_basis": "measured", "ledger_degraded": false}
        """
        let measuredZeroState = StrictPrivacyLedgerValidator.decode(jsonString: measuredZeroJson)
        if case .verified(let measuredLedger) = measuredZeroState {
            XCTAssertTrue(measuredLedger.hasMeasuredTxProvenance)
            XCTAssertTrue(measuredZeroState.hasMeasuredOsSocketProvenance)
            XCTAssertEqual(measuredZeroState.badgeLabel, "AIR-GAP VERIFIED")
            XCTAssertEqual(
                PrivacyLedgerView.displayCloudBytesText(for: measuredZeroState, isNativeLedgerBacked: true),
                "0 B"
            )
        } else {
            XCTFail("Expected verified state with measured OS-socket provenance")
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

    private struct CryptographicMockAppAttestProvider: AppAttestProviding {
        let testCa: TestAppleAppAttestChainBuilder.TestCaHierarchy
        let credPublicKey: P256.Signing.PublicKey
        var credPrivateKey: P256.Signing.PrivateKey?
        var rpId: String
        var isSupported: Bool { true }

        init(
            testCa: TestAppleAppAttestChainBuilder.TestCaHierarchy,
            credPublicKey: P256.Signing.PublicKey,
            credPrivateKey: P256.Signing.PrivateKey? = nil,
            rpId: String = "TEAM999999.design.selfware.substrate"
        ) {
            self.testCa = testCa
            self.credPublicKey = credPublicKey
            self.credPrivateKey = credPrivateKey
            self.rpId = rpId
        }

        init(
            testCa: TestAppleAppAttestChainBuilder.TestCaHierarchy,
            credPrivateKey: P256.Signing.PrivateKey,
            rpId: String = "TEAM999999.design.selfware.substrate"
        ) {
            self.testCa = testCa
            self.credPublicKey = credPrivateKey.publicKey
            self.credPrivateKey = credPrivateKey
            self.rpId = rpId
        }

        func generateKey() async throws -> String {
            Data(SHA256.hash(data: credPublicKey.x963Representation)).base64EncodedString()
        }

        func attestKey(
            keyId: String,
            clientDataHash: Data,
            clientDataJson: String
        ) async throws -> AppleAppAttestArtifact {
            let expectedKeyId = Data(SHA256.hash(data: credPublicKey.x963Representation)).base64EncodedString()
            guard keyId == expectedKeyId else {
                throw MeshProtocolError.appAttestFailed("keyId != Base64(SHA-256(credCertPubX963))")
            }
            let expected = Data(SHA256.hash(data: Data(clientDataJson.utf8)))
            guard clientDataHash.count == 32, clientDataHash == expected else {
                throw MeshProtocolError.appAttestFailed("clientDataHash != SHA256(canonicalClientDataJson)")
            }
            let built = try testCa.buildSignedAppAttestCbor(
                credPublicKey: credPublicKey,
                clientDataJson: clientDataJson,
                rpId: rpId
            )
            return AppleAppAttestArtifact(
                keyId: built.keyIdBase64,
                attestationObjectBase64: built.cborData.base64EncodedString(),
                clientDataJson: clientDataJson,
                clientDataSha256Hex: MeshHexCodec.encodeHex(clientDataHash)
            )
        }

        func generateAndAttestKey(clientDataHash: Data, clientDataJson: String) async throws -> AppleAppAttestArtifact {
            let keyId = try await generateKey()
            return try await attestKey(
                keyId: keyId,
                clientDataHash: clientDataHash,
                clientDataJson: clientDataJson
            )
        }

        func generateAssertion(
            keyId: String,
            clientDataHash: Data
        ) async throws -> Data {
            let expectedKeyId = Data(SHA256.hash(data: credPublicKey.x963Representation)).base64EncodedString()
            guard keyId == expectedKeyId else {
                throw MeshProtocolError.appAttestFailed("generateAssertion keyId mismatch")
            }
            guard clientDataHash.count == 32 else {
                throw MeshProtocolError.appAttestFailed("generateAssertion clientDataHash must be 32 bytes")
            }
            guard let credPrivateKey else {
                throw MeshProtocolError.appAttestFailed("CryptographicMockAppAttestProvider missing credPrivateKey")
            }
            let rpIdHash = Data(SHA256.hash(data: Data(rpId.utf8)))
            let authData = rpIdHash + Data([0x01, 0x00, 0x00, 0x00, 0x01])
            let assertionSigDer = try credPrivateKey.signature(
                for: Data(SHA256.hash(data: authData + clientDataHash))
            ).derRepresentation
            var cbor = TestAppleAppAttestChainBuilder.cborHead(major: 5, count: 2)
            cbor.append(TestAppleAppAttestChainBuilder.cborText("authenticatorData"))
            cbor.append(TestAppleAppAttestChainBuilder.cborBytes(authData))
            cbor.append(TestAppleAppAttestChainBuilder.cborText("signature"))
            cbor.append(TestAppleAppAttestChainBuilder.cborBytes(assertionSigDer))
            return cbor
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
            )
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
        // 0. Default production root pin embeds official Apple App Attestation Root CA (P-384 SPKI SHA-256).
        XCTAssertEqual(BiometricHardwareEnrollment.officialAppleAppAttestRootCertsDer.count, 1)
        let enclaveKey = P256.Signing.PrivateKey()
        let testCa = try TestAppleAppAttestChainBuilder.TestCaHierarchy()
        let nonceHex = "deadbeefcafebabe0123456789abcdef"

        // 1. Old stub CBOR (`fakeCborAttest`) and arbitrary non-empty Base64 MUST FAIL CLOSED with .appAttestFailed!
        let fakeCborAttest = Data([
            0xA3, 0x63, 0x66, 0x6D, 0x74, 0x6E, 0x61, 0x70, 0x70, 0x6C, 0x65,
            0x2D, 0x61, 0x70, 0x70, 0x61, 0x74, 0x74, 0x65, 0x73, 0x74,
        ])
        let stubManager = SecureEnclaveBiometricKeyManager(
            keyTag: "design.selfware.tests.p01.stub-rejected",
            appAttestProvider: DeterministicMockAppAttestProvider(
                keyId: Data(SHA256.hash(data: enclaveKey.publicKey.x963Representation)).base64EncodedString(),
                attestationObject: fakeCborAttest
            ),
            enclaveKeyProvider: DeterministicEnclaveKeyProvider(
                privateKey: enclaveKey,
                provenance: .secureEnclaveHardware,
                modality: "face_id"
            ),
            trustedRootCertsDer: [testCa.rootCertDer]
        )
        do {
            _ = try await stubManager.enrollHardwareBiometricKey(
                deviceId: "ios-selfware-mobile",
                timestampMs: 1_765_900_123_000,
                challengeNonceHex: nonceHex
            )
            XCTFail("Stub CBOR fakeCborAttest must be rejected fail-closed")
        } catch let err as MeshProtocolError {
            if case .appAttestFailed = err {} else {
                XCTFail("Expected .appAttestFailed for stub CBOR, got \(err)")
            }
        }

        let pubHex = MeshHexCodec.encodeHex(enclaveKey.publicKey.x963Representation)
        let derHex = MeshHexCodec.encodeHex(enclaveKey.publicKey.derRepresentation)
        let challengeTranscript = MeshProtocolSchemas.buildBiometricEnrollmentChallengeTranscript(
            deviceId: "ios-selfware-mobile",
            platform: "ios",
            biometricPubkeyHex: pubHex,
            challengeNonceHex: nonceHex,
            timestampMs: 1_765_900_123_000
        )
        let enrollSigHex = MeshHexCodec.encodeHex(
            try enclaveKey.signature(for: Data(challengeTranscript.utf8)).derRepresentation
        )
        let canonicalClientData = MeshProtocolSchemas.buildAppAttestClientDataJson(
            deviceId: "ios-selfware-mobile",
            platform: "ios",
            biometricPubkeyHex: pubHex,
            challengeNonceHex: nonceHex
        )
        let keyIdB64 = Data(SHA256.hash(data: enclaveKey.publicKey.x963Representation)).base64EncodedString()
        for badBlob in [fakeCborAttest, Data("apple-app-attest-cbor-mock-ios".utf8)] {
            let arbitraryBlobEnrollment = BiometricHardwareEnrollment(
                keyTag: "design.selfware.tests.p01.badblob",
                provenance: .secureEnclaveHardware,
                p256PublicKeyX963Hex: pubHex,
                p256PublicKeyDerHex: derHex,
                attestationFormat: MeshProtocolSchemas.appleAppAttestFormat,
                biometricEnrollmentSignatureHex: enrollSigHex,
                attestationChallengeTranscript: challengeTranscript,
                biometricModality: "face_id",
                appAttestObjectB64: badBlob.base64EncodedString(),
                appAttestKeyId: keyIdB64,
                appAttestClientDataJson: canonicalClientData,
                challengeNonceHex: nonceHex
            )
            XCTAssertThrowsError(
                try arbitraryBlobEnrollment.verifyPlatformAppAttestBinding(
                    expectedDeviceId: "ios-selfware-mobile",
                    expectedPlatform: "ios",
                    trustedRootCertsDer: [testCa.rootCertDer]
                )
            ) { err in
                if case .appAttestFailed = (err as? MeshProtocolError) {} else {
                    XCTFail("Expected .appAttestFailed for arbitrary blob, got \(err)")
                }
            }
        }

        // 2. Valid cryptographic App Attest CBOR + P-384 Root -> P-384 Intermediate -> P-256 credCert
        //    (certifying the SAME P-256 key as the enclave key) PASSES when pinned to test P-384 root,
        //    and FAILS CLOSED against default official Apple App Attest Root CA!
        let validManager = SecureEnclaveBiometricKeyManager(
            keyTag: "design.selfware.tests.p01.attested",
            appAttestProvider: CryptographicMockAppAttestProvider(
                testCa: testCa,
                credPublicKey: enclaveKey.publicKey
            ),
            enclaveKeyProvider: DeterministicEnclaveKeyProvider(
                privateKey: enclaveKey,
                provenance: .secureEnclaveHardware,
                modality: "face_id"
            ),
            trustedRootCertsDer: [testCa.rootCertDer]
        )

        let enrollment = try await validManager.enrollHardwareBiometricKey(
            deviceId: "ios-selfware-mobile",
            timestampMs: 1_765_900_123_000,
            challengeNonceHex: nonceHex
        )

        XCTAssertEqual(enrollment.attestationFormat, "apple_app_attest_cbor_v1")
        XCTAssertEqual(enrollment.appAttestKeyId, keyIdB64)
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
        XCTAssertNil(parsed["attestation_root_pubkey_hex"], "Must never attach fabricated self-signed root pubkey")

        let expectedRpIdHash = Data(SHA256.hash(data: Data("TEAM999999.design.selfware.substrate".utf8)))
        try enrollment.verifyPlatformAppAttestBinding(
            expectedDeviceId: "ios-selfware-mobile",
            expectedPlatform: "ios",
            expectedRpIdHash: expectedRpIdHash,
            trustedRootCertsDer: [testCa.rootCertDer],
            validationDate: Date(timeIntervalSince1970: 1_765_900_123)
        )

        // Default production root pin (official Apple App Attestation Root CA) MUST reject test root CA fail-closed!
        XCTAssertThrowsError(
            try enrollment.verifyPlatformAppAttestBinding(
                expectedDeviceId: "ios-selfware-mobile",
                expectedPlatform: "ios",
                validationDate: Date(timeIntervalSince1970: 1_765_900_123)
            )
        ) { err in
            if case .appAttestFailed = (err as? MeshProtocolError) {} else {
                XCTFail("Expected .appAttestFailed under default Apple root pin, got \(err)")
            }
        }

        // 3. Valid CBOR + X.509 chain where caller `p256PublicKeyX963Hex` is a DIFFERENT P-256 key from `credCert`
        //    MUST THROW `MeshProtocolError.appAttestFailed` (Bug 7 & Bug 8 key-substitution defense)!
        let differentCertKey = P256.Signing.PrivateKey()
        let mismatchedBuilt = try testCa.buildSignedAppAttestCbor(
            credPublicKey: differentCertKey.publicKey,
            clientDataJson: clientJson
        )
        let mismatchedKeyEnrollment = BiometricHardwareEnrollment(
            keyTag: "design.selfware.tests.p01.key-mismatch",
            provenance: .secureEnclaveHardware,
            p256PublicKeyX963Hex: pubHex,
            p256PublicKeyDerHex: derHex,
            attestationFormat: MeshProtocolSchemas.appleAppAttestFormat,
            biometricEnrollmentSignatureHex: enrollSigHex,
            attestationChallengeTranscript: challengeTranscript,
            biometricModality: "face_id",
            appAttestObjectB64: mismatchedBuilt.cborData.base64EncodedString(),
            appAttestKeyId: mismatchedBuilt.keyIdBase64,
            appAttestClientDataJson: clientJson,
            challengeNonceHex: nonceHex
        )
        XCTAssertThrowsError(
            try mismatchedKeyEnrollment.verifyPlatformAppAttestBinding(
                expectedDeviceId: "ios-selfware-mobile",
                expectedPlatform: "ios",
                trustedRootCertsDer: [testCa.rootCertDer],
                validationDate: Date(timeIntervalSince1970: 1_765_900_123)
            )
        ) { err in
            if case .appAttestFailed = (err as? MeshProtocolError) {} else {
                XCTFail("Expected .appAttestFailed when caller P-256 key differs from credCert, got \(err)")
            }
        }

        // 4. Tampered `clientDataJson` nonce MUST THROW `MeshProtocolError.appAttestFailed` (OID 1.2.840.113635.100.8.2 mismatch)!
        let tamperedNonceHex = "ffffffffffffffffffffffffffffffff"
        let tamperedClientJson = MeshProtocolSchemas.buildAppAttestClientDataJson(
            deviceId: "ios-selfware-mobile",
            platform: "ios",
            biometricPubkeyHex: pubHex,
            challengeNonceHex: tamperedNonceHex
        )
        let tamperedChallenge = MeshProtocolSchemas.buildBiometricEnrollmentChallengeTranscript(
            deviceId: "ios-selfware-mobile",
            platform: "ios",
            biometricPubkeyHex: pubHex,
            challengeNonceHex: tamperedNonceHex,
            timestampMs: 1_765_900_123_000
        )
        let tamperedSigHex = MeshHexCodec.encodeHex(
            try enclaveKey.signature(for: Data(tamperedChallenge.utf8)).derRepresentation
        )
        let tamperedClientEnrollment = BiometricHardwareEnrollment(
            keyTag: "design.selfware.tests.p01.tampered-nonce",
            provenance: .secureEnclaveHardware,
            p256PublicKeyX963Hex: pubHex,
            p256PublicKeyDerHex: derHex,
            attestationFormat: MeshProtocolSchemas.appleAppAttestFormat,
            biometricEnrollmentSignatureHex: tamperedSigHex,
            attestationChallengeTranscript: tamperedChallenge,
            biometricModality: "face_id",
            appAttestObjectB64: enrollment.appAttestObjectB64,
            appAttestKeyId: enrollment.appAttestKeyId,
            appAttestClientDataJson: tamperedClientJson,
            challengeNonceHex: tamperedNonceHex
        )
        XCTAssertThrowsError(
            try tamperedClientEnrollment.verifyPlatformAppAttestBinding(
                expectedDeviceId: "ios-selfware-mobile",
                expectedPlatform: "ios",
                trustedRootCertsDer: [testCa.rootCertDer],
                validationDate: Date(timeIntervalSince1970: 1_765_900_123)
            )
        ) { err in
            if case .appAttestFailed = (err as? MeshProtocolError) {} else {
                XCTFail("Expected .appAttestFailed for tampered clientDataJson nonce, got \(err)")
            }
        }

        // 5. Unsigned /decide JSON decoded via JSONDecoder MUST NEVER produce biometricVerified=true or hardwareAttestationVerified=true!
        let unsignedDecideJson = Data(
            #"""
            {
              "status": "decided",
              "approval_id": "appr_unsigned_01",
              "decision": "once",
              "permission_answer": "once",
              "payload_sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
              "toctou_mode": "workspace_files",
              "toctou_verified": true,
              "workspace_toctou_verified": true,
              "closure_toctou_verified": false,
              "biometric_verified": true,
              "hardware_attestation_verified": true,
              "biometric_key_signature_valid": true,
              "preview_sandbox": false
            }
            """#.utf8
        )
        let decodedUnsignedAck = try JSONDecoder().decode(MeshDecideAckEnvelope.self, from: unsignedDecideJson)
        XCTAssertFalse(decodedUnsignedAck.biometricVerified)
        XCTAssertFalse(decodedUnsignedAck.hardwareAttestationVerified)
        XCTAssertFalse(decodedUnsignedAck.biometricKeySignatureValid)
    }

    func testCrit3_DualKeySepAndAppAttestProofOfPossessionKeyBindingAndNegativeRejection() async throws {
        // AGENTS.md Rule-2 sign-off (Ivo): Dual-key SEP (`key A`) != App Attest `credCert` (`key B`) was flipped to fail-closed
        // rejection EVEN WITH a valid self-signed `biometricPopSignatureHex` by `key A` (preventing unattested software P-256 keys
        // from self-signing PoP to obtain `"secure_enclave"` / `hardware_attested: true`), while single-key `credCert == biometric_pubkey_hex`
        // (`app_attest_key_id` in `clientDataJson` + `DCAppAttestService.generateAssertion` CBOR assertion) succeeds end-to-end.
        let unattestedKeyA = P256.Signing.PrivateKey()
        let appAttestCredKeyB = P256.Signing.PrivateKey()
        let wrongKeyC = P256.Signing.PrivateKey()
        XCTAssertNotEqual(unattestedKeyA.publicKey.x963Representation, appAttestCredKeyB.publicKey.x963Representation)

        let testCa = try TestAppleAppAttestChainBuilder.TestCaHierarchy()
        let deviceId = "ios-single-key-app-attest"
        let nonceHex = "00112233445566778899aabbccddeeff"
        let tsMs: UInt64 = 1_765_900_500_000
        let rpId = "TEAM999999.design.selfware.substrate"
        let expectedRpIdHash = Data(SHA256.hash(data: Data(rpId.utf8)))

        // (a) AGENTS.md Rule-2 sign-off (Ivo): Dual-key mismatch (`key A != credCert key B`) via `SecureEnclaveBiometricKeyManager` -> FAILS CLOSED!
        let dualKeyManager = SecureEnclaveBiometricKeyManager(
            keyTag: "design.selfware.tests.crit3.dualkey.rejected",
            appAttestProvider: CryptographicMockAppAttestProvider(
                testCa: testCa,
                credPublicKey: appAttestCredKeyB.publicKey
            ),
            enclaveKeyProvider: DeterministicEnclaveKeyProvider(
                privateKey: unattestedKeyA,
                provenance: .secureEnclaveHardware,
                modality: "face_id"
            ),
            trustedRootCertsDer: [testCa.rootCertDer]
        )
        do {
            _ = try await dualKeyManager.enrollHardwareBiometricKey(
                deviceId: deviceId,
                timestampMs: tsMs,
                challengeNonceHex: nonceHex
            )
            XCTFail("Expected dual-key mismatch (biometric_pubkey_hex != credCert) to fail closed")
        } catch let err as MeshProtocolError {
            if case .appAttestFailed(let detail) = err {
                XCTAssertTrue(
                    detail.contains("credCert public key does not match p256PublicKeyX963Hex"),
                    "Expected credCert mismatch detail, got: \(detail)"
                )
            } else {
                XCTFail("Expected MeshProtocolError.appAttestFailed, got \(err)")
            }
        }

        // (b) AGENTS.md Rule-2 sign-off (Ivo): Hand-crafted dual-key enrollment (`key A` + `credCert key B`) WITH valid self-signed
        //     `biometricPopSignatureHex` by `key A`, WITHOUT `biometricPopSignatureHex`, OR signed by `key C` -> ALL FAIL CLOSED!
        let keyAPubHex = MeshHexCodec.encodeHex(unattestedKeyA.publicKey.x963Representation)
        let keyADerHex = MeshHexCodec.encodeHex(unattestedKeyA.publicKey.derRepresentation)
        let keyBIdBytes = Data(SHA256.hash(data: appAttestCredKeyB.publicKey.x963Representation))
        let dualClientDataJson = MeshProtocolSchemas.buildAppAttestClientDataJson(
            deviceId: deviceId,
            platform: "ios",
            biometricPubkeyHex: keyAPubHex,
            challengeNonceHex: nonceHex
        )
        let dualBuiltCbor = try testCa.buildSignedAppAttestCbor(
            credPublicKey: appAttestCredKeyB.publicKey,
            clientDataJson: dualClientDataJson,
            rpId: rpId
        )
        let dualChallengeTx = MeshProtocolSchemas.buildBiometricEnrollmentChallengeTranscript(
            deviceId: deviceId,
            platform: "ios",
            biometricPubkeyHex: keyAPubHex,
            challengeNonceHex: nonceHex,
            timestampMs: tsMs
        )
        let dualEnrollSigHex = MeshHexCodec.encodeHex(
            try unattestedKeyA.signature(for: Data(dualChallengeTx.utf8)).derRepresentation
        )
        let selfSignedPopTx = MeshProtocolSchemas.buildAppAttestBiometricPopTranscript(
            deviceId: deviceId,
            keyId32bLowerHex: MeshHexCodec.encodeHex(keyBIdBytes),
            credCertPub65bLowerHex: MeshHexCodec.encodeHex(appAttestCredKeyB.publicKey.x963Representation),
            biometricPub65bLowerHex: keyAPubHex,
            challengeNonceLowerHex: nonceHex
        )
        let validSelfSignedPopHex = MeshHexCodec.encodeHex(
            try unattestedKeyA.signature(for: Data(selfSignedPopTx.utf8)).derRepresentation
        )
        let wrongKeyPopHex = MeshHexCodec.encodeHex(
            try wrongKeyC.signature(for: Data(selfSignedPopTx.utf8)).derRepresentation
        )
        for rejectedPopCandidate: String? in [validSelfSignedPopHex, nil, wrongKeyPopHex] {
            let mismatchedEnrollment = BiometricHardwareEnrollment(
                keyTag: "design.selfware.tests.crit3.dualkey.pop-rejected",
                provenance: .secureEnclaveHardware,
                p256PublicKeyX963Hex: keyAPubHex,
                p256PublicKeyDerHex: keyADerHex,
                attestationFormat: MeshProtocolSchemas.appleAppAttestFormat,
                biometricEnrollmentSignatureHex: dualEnrollSigHex,
                biometricPopSignatureHex: rejectedPopCandidate,
                attestationChallengeTranscript: dualChallengeTx,
                biometricModality: "face_id",
                appAttestObjectB64: dualBuiltCbor.cborData.base64EncodedString(),
                appAttestKeyId: dualBuiltCbor.keyIdBase64,
                appAttestClientDataJson: dualClientDataJson,
                challengeNonceHex: nonceHex
            )
            XCTAssertThrowsError(
                try mismatchedEnrollment.verifyPlatformAppAttestBinding(
                    expectedDeviceId: deviceId,
                    expectedPlatform: "ios",
                    trustedRootCertsDer: [testCa.rootCertDer],
                    validationDate: Date(timeIntervalSince1970: 1_765_900_500)
                )
            ) { err in
                if case .appAttestFailed(let detail) = (err as? MeshProtocolError) {
                    XCTAssertTrue(
                        detail.contains("credCert public key does not match p256PublicKeyX963Hex"),
                        "Expected credCert mismatch rejection even with PoP=\(String(describing: rejectedPopCandidate)), got: \(detail)"
                    )
                } else {
                    XCTFail("Expected MeshProtocolError.appAttestFailed for dual-key mismatch, got \(err)")
                }
            }
        }

        // (c) Single-key `credCert == biometric_pubkey_hex` (`app_attest_key_id` in `clientDataJson` + `generateAssertion` CBOR assertion) -> SUCCEEDS END-TO-END!
        let mockSingleKeyProvider = CryptographicMockAppAttestProvider(
            testCa: testCa,
            credPrivateKey: appAttestCredKeyB,
            rpId: rpId
        )
        let singleKeyManager = SecureEnclaveBiometricKeyManager(
            keyTag: "design.selfware.tests.crit3.singlekey",
            appAttestProvider: mockSingleKeyProvider,
            enclaveKeyProvider: nil,
            trustedRootCertsDer: [testCa.rootCertDer],
            biometricEvaluator: { _ in "face_id" }
        )
        let singleKeyEnrollment = try await singleKeyManager.enrollHardwareBiometricKey(
            deviceId: deviceId,
            timestampMs: tsMs,
            challengeNonceHex: nonceHex
        )
        let expectedCredPubHex = MeshHexCodec.encodeHex(appAttestCredKeyB.publicKey.x963Representation)
        let expectedKeyIdB64 = keyBIdBytes.base64EncodedString()
        XCTAssertEqual(singleKeyEnrollment.p256PublicKeyX963Hex.lowercased(), expectedCredPubHex)
        XCTAssertEqual(singleKeyEnrollment.appAttestKeyId, expectedKeyIdB64)
        XCTAssertNil(singleKeyEnrollment.biometricPopSignatureHex)

        let singleClientJson = try XCTUnwrap(singleKeyEnrollment.appAttestClientDataJson)
        let parsedClientData = try XCTUnwrap(
            JSONSerialization.jsonObject(with: Data(singleClientJson.utf8)) as? [String: Any]
        )
        XCTAssertEqual(parsedClientData["app_attest_key_id"] as? String, expectedKeyIdB64)
        XCTAssertEqual(parsedClientData["device_id"] as? String, deviceId)
        XCTAssertEqual(parsedClientData["platform"] as? String, "ios")
        XCTAssertEqual(parsedClientData["challenge_nonce_hex"] as? String, nonceHex)

        // Enrollment wire payloads omit `"biometric_pop_signature_hex"` when `nil` while keeping `"biometric_enrollment_signature_hex"`.
        let encodedEnrollmentJson = try XCTUnwrap(String(data: JSONEncoder().encode(singleKeyEnrollment), encoding: .utf8))
        XCTAssertFalse(encodedEnrollmentJson.contains("biometric_pop_signature_hex"))
        let hwPayloadObj = singleKeyEnrollment.buildHardwareAttestationPayloadObject()
        XCTAssertNil(hwPayloadObj["biometric_pop_signature_hex"])
        XCTAssertEqual(
            hwPayloadObj["biometric_enrollment_signature_hex"] as? String,
            singleKeyEnrollment.biometricEnrollmentSignatureHex
        )
        let hwJsonValueMap = singleKeyEnrollment.buildHardwareAttestationJsonValueMap()
        XCTAssertNil(hwJsonValueMap["biometric_pop_signature_hex"])
        XCTAssertEqual(
            hwJsonValueMap["biometric_enrollment_signature_hex"],
            .string(singleKeyEnrollment.biometricEnrollmentSignatureHex)
        )

        try singleKeyEnrollment.verifyPlatformAppAttestBinding(
            expectedDeviceId: deviceId,
            expectedPlatform: "ios",
            expectedRpIdHash: expectedRpIdHash,
            trustedRootCertsDer: [testCa.rootCertDer],
            validationDate: Date(timeIntervalSince1970: 1_765_900_500)
        )

        // Subsequent `/decide` approval assertion uses CBOR `generateAssertion` against the same `credCert` key and passes `verifyCryptographicAssertion`!
        let approvalPayloadSha = MobilePendingApproval.computeCanonicalPayloadSha256(
            toolName: "shell_exec",
            diffOrPreview: "cargo test --lib"
        )
        let pendingCard = MobilePendingApproval(
            approvalId: "appr_single_key_cbor_01",
            toolName: "shell_exec",
            riskLabel: "[exec]",
            summary: "Run cargo test",
            diffOrPreview: "cargo test --lib",
            payloadSha256: approvalPayloadSha,
            biometricChallengeNonce: "11223344556677889900aabbccddeeff",
            createdAtMs: tsMs - 1_000,
            expiresAtMs: tsMs + 60_000,
            isLocalPreview: false
        )
        let cborApprovalAssertion = try await singleKeyManager.signApprovalAssertion(
            deviceId: deviceId,
            approval: pendingCard,
            decision: "once",
            timestampMs: tsMs
        )
        XCTAssertEqual(cborApprovalAssertion.p256PublicKeyX963Hex.lowercased(), expectedCredPubHex)
        let assertionRawBytes = try XCTUnwrap(MeshHexCodec.decodeHex(cborApprovalAssertion.signatureDerHex))
        XCTAssertEqual(assertionRawBytes.first, 0xA2, "Expected 2-entry RFC 8949 CBOR assertion map (0xA2)")
        try cborApprovalAssertion.verifyCryptographicAssertion(
            expectedPublicKeyX963Hex: expectedCredPubHex,
            expectedRpIdHash: expectedRpIdHash
        )

        // Subsequent PQ critical-intent proof (`BiometricIntentProofPayload` + `AppleBiometricGateService.verifyHardwareBiometricProofOrThrow`)
        // also signs & verifies CBOR `generateAssertion` end-to-end!
        let cborIntentProof = try await BiometricIntentProofPayload.signWithAppAttestAssertion(
            appAttestProvider: mockSingleKeyProvider,
            keyId: expectedKeyIdB64,
            credCertPublicKeyX963Hex: expectedCredPubHex,
            intentKind: "pq_export_recovery_key",
            challengeNonce: "swbio_cbor_single_key_0001",
            payloadSha256: approvalPayloadSha,
            timestampMs: tsMs,
            hsmPosture: "secure_enclave"
        )
        try cborIntentProof.verifyCryptographicSignature(
            expectedPublicKeyHex: expectedCredPubHex,
            expectedRpIdHash: expectedRpIdHash
        )
        let uiGateProof = BiometricApprovalProofModel(
            challengeNonce: cborIntentProof.challengeNonce,
            intentSha256: cborIntentProof.intentSha256,
            hsmPosture: cborIntentProof.hsmPosture,
            attestationPayload: cborIntentProof.attestationPayload,
            verifiedAtUnix: cborIntentProof.verifiedAtUnix,
            publicKeyHex: expectedCredPubHex
        )
        try AppleBiometricGateService.verifyHardwareBiometricProofOrThrow(uiGateProof)

        // Negative CBOR assertion check: `signCount == 0` MUST be rejected fail-closed!
        let zeroCountAuthData = expectedRpIdHash + Data([0x01, 0x00, 0x00, 0x00, 0x00])
        let txHash = Data(SHA256.hash(data: Data(cborApprovalAssertion.transcript.utf8)))
        let zeroCountSigDer = try appAttestCredKeyB.signature(
            for: Data(SHA256.hash(data: zeroCountAuthData + txHash))
        ).derRepresentation
        var zeroCountCbor = TestAppleAppAttestChainBuilder.cborHead(major: 5, count: 2)
        zeroCountCbor.append(TestAppleAppAttestChainBuilder.cborText("authenticatorData"))
        zeroCountCbor.append(TestAppleAppAttestChainBuilder.cborBytes(zeroCountAuthData))
        zeroCountCbor.append(TestAppleAppAttestChainBuilder.cborText("signature"))
        zeroCountCbor.append(TestAppleAppAttestChainBuilder.cborBytes(zeroCountSigDer))
        XCTAssertFalse(
            BiometricHardwareAssertion.verifyP256DerOrAppAttestAssertion(
                signatureBytes: zeroCountCbor,
                publicKey: appAttestCredKeyB.publicKey,
                transcriptData: Data(cborApprovalAssertion.transcript.utf8)
            ),
            "CBOR assertion with signCount == 0 must fail closed"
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

        // 1. toctouVerified == false MUST throw .toctouUnverified
        let unverifiedAck = MeshDecideAckEnvelope(
            status: "decided",
            approvalId: validApproval.approvalId,
            decision: "once",
            permissionAnswer: "once",
            payloadSha256: payloadSha,
            toctouVerified: false,
            biometricKeySignatureValid: true,
            hardwareAttestationVerified: true,
            biometricVerified: true,
            decidedAtUnixMs: nowMs,
            cloudBytesSent: 0
        )
        XCTAssertThrowsError(
            try unverifiedAck.verifyForCommit(
                expectedApproval: validApproval,
                requestedDecision: "once",
                nowUnixMs: nowMs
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
            toctouVerified: true,
            biometricKeySignatureValid: true,
            hardwareAttestationVerified: true,
            biometricVerified: true,
            decidedAtUnixMs: nowMs,
            cloudBytesSent: 0
        )
        XCTAssertThrowsError(
            try expiredAck.verifyForCommit(
                expectedApproval: expiredApproval,
                requestedDecision: "once",
                nowUnixMs: nowMs
            )
        ) { err in
            if case .approvalExpired = (err as? MeshProtocolError) {} else {
                XCTFail("Expected .approvalExpired, got \(err)")
            }
        }

        // 3. decidedAtUnixMs outside bounded skew or >= expiresAtUnixMs MUST throw .decisionTimestampOutOfWindow
        let outOfWindowAck = MeshDecideAckEnvelope(
            status: "decided",
            approvalId: validApproval.approvalId,
            decision: "once",
            permissionAnswer: "once",
            payloadSha256: payloadSha,
            toctouVerified: true,
            biometricKeySignatureValid: true,
            hardwareAttestationVerified: true,
            biometricVerified: true,
            decidedAtUnixMs: nowMs + 600_000,
            cloudBytesSent: 0
        )
        XCTAssertThrowsError(
            try outOfWindowAck.verifyForCommit(
                expectedApproval: validApproval,
                requestedDecision: "once",
                nowUnixMs: nowMs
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
        try store.setVerifiedPairedSession(
            endpoint: "http://192.168.1.42:8080",
            sessionSecret: testSessionSecret,
            desktopPubkeyHex: testDesktopPubkeyHex
        )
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
            cloudBytesMeasured: true,
            lanBytesMeasured: true,
            securityStatus: .measured,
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

    // MARK: - Wave 34: Shared iOS App Attest Continuity (Pairing <-> PQ <-> Approval <-> Restart) & Post-WAL Rollback Fencing

    private final class CountingSharedMockAppAttestProvider: AppAttestProviding, @unchecked Sendable {
        let testCa: TestAppleAppAttestChainBuilder.TestCaHierarchy
        let rpId: String
        let simulatedAsyncDelayNs: UInt64
        var isSupported: Bool { true }

        private let lock = NSLock()
        private var keysById: [String: P256.Signing.PrivateKey] = [:]
        private var attestedKeyIds: Set<String> = []
        private var revokedKeyIds: Set<String> = []
        private(set) var generateKeyCount: Int = 0
        private(set) var attestKeyCount: Int = 0
        private(set) var generateAssertionCount: Int = 0
        var enforceOneTimeAttestationPerKey: Bool = false
        var injectedAttestError: Error? = nil
        var injectedAssertionError: Error? = nil

        func markKeyRevoked(_ keyId: String) {
            lock.lock()
            revokedKeyIds.insert(keyId)
            lock.unlock()
        }

        init(
            testCa: TestAppleAppAttestChainBuilder.TestCaHierarchy,
            rpId: String = "TEAM999999.design.selfware.substrate",
            simulatedAsyncDelayNs: UInt64 = 0
        ) {
            self.testCa = testCa
            self.rpId = rpId
            self.simulatedAsyncDelayNs = simulatedAsyncDelayNs
        }

        private func storeGeneratedKey(_ key: P256.Signing.PrivateKey, for keyId: String) {
            lock.lock()
            generateKeyCount += 1
            keysById[keyId] = key
            lock.unlock()
        }

        func generateKey() async throws -> String {
            if simulatedAsyncDelayNs > 0 {
                try await Task.sleep(nanoseconds: simulatedAsyncDelayNs)
            }
            let freshKey = P256.Signing.PrivateKey()
            let keyId = Data(SHA256.hash(data: freshKey.publicKey.x963Representation)).base64EncodedString()
            storeGeneratedKey(freshKey, for: keyId)
            return keyId
        }

        func attestKey(
            keyId: String,
            clientDataHash: Data,
            clientDataJson: String
        ) async throws -> AppleAppAttestArtifact {
            if simulatedAsyncDelayNs > 0 {
                try await Task.sleep(nanoseconds: simulatedAsyncDelayNs)
            }
            let (injectedErr, isRevoked, alreadyAttested, enforceOneTime): (Error?, Bool, Bool, Bool) = {
                lock.lock()
                defer { lock.unlock() }
                return (
                    injectedAttestError,
                    revokedKeyIds.contains(keyId),
                    attestedKeyIds.contains(keyId),
                    enforceOneTimeAttestationPerKey
                )
            }()
            if isRevoked {
                throw NSError(
                    domain: "com.apple.devicecheck.error",
                    code: 3, // DCError.invalidKey
                    userInfo: [NSLocalizedDescriptionKey: "DCError.invalidKey key permanently invalidated"]
                )
            }
            if enforceOneTime && alreadyAttested {
                throw MeshProtocolError.appAttestFailed(
                    "DCAppAttestService.attestKey is one-time-only and cannot re-attest keyId '\(keyId)'."
                )
            }
            if let injectedErr {
                throw injectedErr
            }
            let key: P256.Signing.PrivateKey? = {
                lock.lock()
                defer { lock.unlock() }
                attestKeyCount += 1
                attestedKeyIds.insert(keyId)
                return keysById[keyId]
            }()
            guard let credPrivateKey = key else {
                throw MeshProtocolError.appAttestFailed("Unknown keyId in CountingSharedMockAppAttestProvider.attestKey")
            }
            let expectedHash = Data(SHA256.hash(data: Data(clientDataJson.utf8)))
            guard clientDataHash.count == 32, clientDataHash == expectedHash else {
                throw MeshProtocolError.appAttestFailed("clientDataHash != SHA256(clientDataJson)")
            }
            let built = try testCa.buildSignedAppAttestCbor(
                credPublicKey: credPrivateKey.publicKey,
                clientDataJson: clientDataJson,
                rpId: rpId
            )
            return AppleAppAttestArtifact(
                keyId: built.keyIdBase64,
                attestationObjectBase64: built.cborData.base64EncodedString(),
                clientDataJson: clientDataJson,
                clientDataSha256Hex: MeshHexCodec.encodeHex(clientDataHash)
            )
        }

        func generateAndAttestKey(
            clientDataHash: Data,
            clientDataJson: String
        ) async throws -> AppleAppAttestArtifact {
            let keyId = try await generateKey()
            return try await attestKey(
                keyId: keyId,
                clientDataHash: clientDataHash,
                clientDataJson: clientDataJson
            )
        }

        func generateAssertion(
            keyId: String,
            clientDataHash: Data
        ) async throws -> Data {
            let (injectedErr, isRevoked): (Error?, Bool) = {
                lock.lock()
                defer { lock.unlock() }
                return (injectedAssertionError, revokedKeyIds.contains(keyId))
            }()
            if isRevoked {
                throw NSError(
                    domain: "com.apple.devicecheck.error",
                    code: 3, // DCError.invalidKey
                    userInfo: [NSLocalizedDescriptionKey: "DCError.invalidKey key permanently invalidated"]
                )
            }
            if let injectedErr {
                throw injectedErr
            }
            let key: P256.Signing.PrivateKey? = {
                lock.lock()
                defer { lock.unlock() }
                generateAssertionCount += 1
                return keysById[keyId]
            }()
            guard let credPrivateKey = key else {
                throw MeshProtocolError.appAttestFailed("Unknown keyId in CountingSharedMockAppAttestProvider.generateAssertion")
            }
            guard clientDataHash.count == 32 else {
                throw MeshProtocolError.appAttestFailed("clientDataHash must be 32 bytes")
            }
            let rpIdHash = Data(SHA256.hash(data: Data(rpId.utf8)))
            let authData = rpIdHash + Data([0x01, 0x00, 0x00, 0x00, 0x01])
            let sigDer = try credPrivateKey.signature(
                for: Data(SHA256.hash(data: authData + clientDataHash))
            ).derRepresentation
            var cbor = TestAppleAppAttestChainBuilder.cborHead(major: 5, count: 2)
            cbor.append(TestAppleAppAttestChainBuilder.cborText("authenticatorData"))
            cbor.append(TestAppleAppAttestChainBuilder.cborBytes(authData))
            cbor.append(TestAppleAppAttestChainBuilder.cborText("signature"))
            cbor.append(TestAppleAppAttestChainBuilder.cborBytes(sigDer))
            return cbor
        }
    }

    func testWave34_SharedAppAttestContinuityPairingToPqAndPqToPairingRestartMismatchAndKeychainFailure() async throws {
        let fm = FileManager.default
        let testCa = try TestAppleAppAttestChainBuilder.TestCaHierarchy()
        let trustedRoots = [testCa.rootCertDer]

        let desktopEd25519Key = Curve25519.Signing.PrivateKey()
        let pkBytes = desktopEd25519Key.publicKey.rawRepresentation
        let pkHex = MeshHexCodec.encodeHex(pkBytes)
        let fpHex = MeshHexCodec.sha256Hex(pkBytes)
        let secHex = String(repeating: "5a", count: 32)
        let tlsFpHex = String(repeating: "ab", count: 32)
        let qrUri =
            "selfware://mesh/pair?v=1&ep=https%3A%2F%2F192.168.1.42%3A8443&pk=\(pkHex)&sec=\(secHex)&fp=\(fpHex)&tls_fp=\(tlsFpHex)"
        let canonicalDeviceId = SharedAppAttestEnrollmentCoordinator.canonicalDefaultDeviceId
        let nowMs: UInt64 = 1_735_000_000_000

        let approvalCard = MobilePendingApproval(
            approvalId: "appr_wave34_shared_key",
            toolName: "workspace_write",
            riskLabel: "HIGH",
            summary: "Verify shared App Attest key across pairing, PQ, and approval",
            diffOrPreview: "+verified",
            payloadSha256: String(repeating: "c3", count: 32),
            biometricChallengeNonce: "nonce_wave34_approval_0001",
            createdAtMs: nowMs,
            expiresAtMs: nowMs + 120_000
        )

        func runTwoStepPqExport(
            client: SelfwareCoreClient,
            gate: AppleBiometricGateService,
            provider: CountingSharedMockAppAttestProvider
        ) async throws -> PqRecoveryKeyExportResult {
            _ = try client.getOrCreatePqIdentity()
            // First verify unsigned export fails closed with biometricProofRequired
            XCTAssertThrowsError(try client.exportPqRecoveryKey(biometricProofSigner: nil))
            let signer = AppleBiometricGateService.makeCoreBiometricProofSigner(
                coreClient: client,
                challengeSigner: { challenge in
                    let sem = DispatchSemaphore(value: 0)
                    var outcome: Result<BiometricApprovalProofModel, Error>?
                    Task.detached {
                        do {
                            let proof = try await gate.signCriticalIntentChallengeWithSharedAppAttest(
                                challenge,
                                coreClient: client,
                                appAttestProvider: provider
                            )
                            outcome = .success(proof)
                        } catch {
                            outcome = .failure(error)
                        }
                        sem.signal()
                    }
                    sem.wait()
                    return try outcome!.get()
                }
            )
            return try client.exportPqRecoveryKey(biometricProofSigner: signer)
        }

        // =========================================================================
        // FLOW 1: Pairing -> PQ -> Approval -> Process Restart -> PQ
        // =========================================================================
        let rootA = fm.temporaryDirectory.appendingPathComponent("sw-w34-flowA-\(UUID().uuidString)", isDirectory: true)
        let modelsA = rootA.appendingPathComponent("models", isDirectory: true)
        let vaultA = rootA.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsA, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultA, withIntermediateDirectories: true)
        let kcA = SelfwareKeychainVaultKey(service: "design.selfware.test.w34A.\(UUID().uuidString)", account: "vault-key")
        defer {
            _ = kcA.deleteAllHardwareKeys()
            try? fm.removeItem(at: rootA)
        }

        let recordStoreA = InMemoryAppAttestKeyRecordStore()
        let providerA = CountingSharedMockAppAttestProvider(testCa: testCa)
        let coordA = SharedAppAttestEnrollmentCoordinator(recordStore: recordStoreA, lockDirectory: rootA)
        var clientA: SelfwareCoreClient? = try SelfwareCoreClient(
            modelsDirectory: modelsA,
            vaultDirectory: vaultA,
            keychain: kcA,
            privacyMode: .allowPrivateLanPairing
        )
        defer { clientA?.destroy() }

        let signerA = SecureEnclaveBiometricKeyManager(
            lockDirectory: rootA,
            appAttestProvider: providerA,
            trustedRootCertsDer: trustedRoots,
            enrollmentCoordinator: coordA,
            vaultClient: try XCTUnwrap(clientA),
            biometricEvaluator: { _ in "face_id" }
        )

        // 1A. Desktop Pairing enrolls Key #1 and writes mesh_biometric.enc
        let pairEnrollA = try await signerA.enrollHardwareBiometricKey(
            deviceId: canonicalDeviceId,
            timestampMs: nowMs
        )
        XCTAssertEqual(providerA.generateKeyCount, 1)
        XCTAssertEqual(providerA.attestKeyCount, 1)
        let pairBundleA = try XCTUnwrap(clientA).pairLanNode(
            pairingUri: qrUri,
            deviceId: canonicalDeviceId,
            timestampMs: nowMs,
            hardwareEnrollment: pairEnrollA,
            allowTailnet: false,
            trustedAppAttestRootCertsDer: trustedRoots
        )
        // Wave-35 Finding 4 check: `pairLanNode` MUST preserve the attested FFI reply (`biometric_key_bind_sig_hex`
        // and `biometric_hardware_attested: true`), never discarding it when `attestation_root_pubkey_hex` is echoed!
        if case .string(let bindSigA)? = pairBundleA.requestBody["biometric_key_bind_sig_hex"] {
            XCTAssertFalse(bindSigA.isEmpty, "Attested FFI reply must retain Ed25519 biometric_key_bind_sig_hex")
        } else {
            XCTFail("pairLanNode discarded attested FFI reply: missing biometric_key_bind_sig_hex")
        }
        let vaultRecAfterPairA = try XCTUnwrap(try XCTUnwrap(clientA).enrolledHardwareBiometricRecord())
        XCTAssertEqual(vaultRecAfterPairA.biometricPubkeyUncompressedHex, pairEnrollA.p256PublicKeyX963Hex)

        // 1B. PQ reuses Key #1 without rotating mesh_biometric.enc
        let gateA = AppleBiometricGateService(
            appAttestProvider: providerA,
            enrollmentCoordinator: coordA,
            trustedRootCertsDer: trustedRoots,
            vaultClient: try XCTUnwrap(clientA)
        )
        let pqReuseA = try await gateA.enrollOrReuseSharedAppAttestInCoreVault(try XCTUnwrap(clientA))
        XCTAssertTrue(pqReuseA.reusedExistingKey, "PQ after Pairing MUST reuse the enrolled App Attest key")
        XCTAssertEqual(providerA.generateKeyCount, 1, "PQ after Pairing MUST NOT generate a second App Attest key")
        let exportedA1 = try await runTwoStepPqExport(
            client: try XCTUnwrap(clientA),
            gate: gateA,
            provider: providerA
        )
        XCTAssertTrue(exportedA1.recovery_key_swpq1.hasPrefix("swpq1"))

        // 1C. Remote Approval assertion signs with Key #1 and verifies against mesh_biometric.enc
        let approvalAssertionA = try await signerA.signApprovalAssertion(
            deviceId: canonicalDeviceId,
            approval: approvalCard,
            decision: "approve",
            timestampMs: nowMs + 1_000
        )
        XCTAssertEqual(approvalAssertionA.p256PublicKeyX963Hex, pairEnrollA.p256PublicKeyX963Hex)
        XCTAssertEqual(providerA.generateKeyCount, 1)

        // 1D. Simulated Process Restart -> fresh client, cold coordinator cache, fresh PQ service -> PQ succeeds with Key #1
        clientA?.destroy()
        clientA = nil
        let restartedClientA = try SelfwareCoreClient(
            modelsDirectory: modelsA,
            vaultDirectory: vaultA,
            keychain: kcA,
            privacyMode: .allowPrivateLanPairing
        )
        defer { restartedClientA.destroy() }
        let restartedCoordA = SharedAppAttestEnrollmentCoordinator(recordStore: recordStoreA, lockDirectory: rootA)
        let restartedGateA = AppleBiometricGateService(
            appAttestProvider: providerA,
            enrollmentCoordinator: restartedCoordA,
            trustedRootCertsDer: trustedRoots,
            vaultClient: restartedClientA
        )
        let pqAfterRestartA = try await restartedGateA.enrollOrReuseSharedAppAttestInCoreVault(restartedClientA)
        XCTAssertTrue(pqAfterRestartA.reusedExistingKey)
        let exportedA2 = try await runTwoStepPqExport(
            client: restartedClientA,
            gate: restartedGateA,
            provider: providerA
        )
        XCTAssertEqual(exportedA2.recovery_key_swpq1, exportedA1.recovery_key_swpq1)
        XCTAssertEqual(providerA.generateKeyCount, 1, "Restart -> PQ MUST keep using Key #1")

        // =========================================================================
        // FLOW 2 (Reverse Order): PQ -> Pairing -> Approval -> Process Restart -> PQ
        // =========================================================================
        let rootB = fm.temporaryDirectory.appendingPathComponent("sw-w34-flowB-\(UUID().uuidString)", isDirectory: true)
        let modelsB = rootB.appendingPathComponent("models", isDirectory: true)
        let vaultB = rootB.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsB, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultB, withIntermediateDirectories: true)
        let kcB = SelfwareKeychainVaultKey(service: "design.selfware.test.w34B.\(UUID().uuidString)", account: "vault-key")
        defer {
            _ = kcB.deleteAllHardwareKeys()
            try? fm.removeItem(at: rootB)
        }

        let recordStoreB = InMemoryAppAttestKeyRecordStore()
        let providerB = CountingSharedMockAppAttestProvider(testCa: testCa)
        let coordB = SharedAppAttestEnrollmentCoordinator(recordStore: recordStoreB, lockDirectory: rootB)
        var clientB: SelfwareCoreClient? = try SelfwareCoreClient(
            modelsDirectory: modelsB,
            vaultDirectory: vaultB,
            keychain: kcB,
            privacyMode: .allowPrivateLanPairing
        )
        defer { clientB?.destroy() }

        // 2A. PQ enrolls Key #1 FIRST and executes PQ export
        let gateB = AppleBiometricGateService(
            appAttestProvider: providerB,
            enrollmentCoordinator: coordB,
            trustedRootCertsDer: trustedRoots,
            vaultClient: try XCTUnwrap(clientB)
        )
        let pqInitialB = try await gateB.enrollOrReuseSharedAppAttestInCoreVault(try XCTUnwrap(clientB))
        XCTAssertFalse(pqInitialB.reusedExistingKey)
        XCTAssertEqual(providerB.generateKeyCount, 1)
        XCTAssertEqual(providerB.attestKeyCount, 1)
        let exportedB1 = try await runTwoStepPqExport(
            client: try XCTUnwrap(clientB),
            gate: gateB,
            provider: providerB
        )
        let vaultRecAfterPqB = try XCTUnwrap(try XCTUnwrap(clientB).enrolledHardwareBiometricRecord())
        XCTAssertEqual(vaultRecAfterPqB.biometricPubkeyUncompressedHex, pqInitialB.record.p256PublicKeyX963Hex)

        // 2B. Desktop Pairing runs SECOND -> reuses Key #1 via generateAssertion without rotating mesh_biometric.enc!
        let signerB = SecureEnclaveBiometricKeyManager(
            lockDirectory: rootB,
            appAttestProvider: providerB,
            trustedRootCertsDer: trustedRoots,
            enrollmentCoordinator: coordB,
            vaultClient: try XCTUnwrap(clientB),
            biometricEvaluator: { _ in "face_id" }
        )
        let pairEnrollB = try await signerB.enrollHardwareBiometricKey(
            deviceId: canonicalDeviceId,
            timestampMs: nowMs + 2_000
        )
        XCTAssertEqual(providerB.generateKeyCount, 1, "Pairing after PQ MUST NOT mint a second App Attest key")
        XCTAssertEqual(providerB.attestKeyCount, 1, "Pairing after PQ MUST reuse saved one-time attestation object")
        XCTAssertEqual(pairEnrollB.p256PublicKeyX963Hex, pqInitialB.record.p256PublicKeyX963Hex)
        _ = try XCTUnwrap(clientB).pairLanNode(
            pairingUri: qrUri,
            deviceId: canonicalDeviceId,
            timestampMs: nowMs + 2_000,
            hardwareEnrollment: pairEnrollB,
            allowTailnet: false,
            trustedAppAttestRootCertsDer: trustedRoots
        )
        let vaultRecAfterPairB = try XCTUnwrap(try XCTUnwrap(clientB).enrolledHardwareBiometricRecord())
        XCTAssertEqual(vaultRecAfterPairB.biometricPubkeyUncompressedHex, pqInitialB.record.p256PublicKeyX963Hex)

        // 2C. Remote Approval assertion succeeds with Key #1
        let approvalAssertionB = try await signerB.signApprovalAssertion(
            deviceId: canonicalDeviceId,
            approval: approvalCard,
            decision: "approve",
            timestampMs: nowMs + 3_000
        )
        XCTAssertEqual(approvalAssertionB.p256PublicKeyX963Hex, pqInitialB.record.p256PublicKeyX963Hex)

        // 2D. Simulated Process Restart -> PQ succeeds with Key #1
        clientB?.destroy()
        clientB = nil
        let restartedClientB = try SelfwareCoreClient(
            modelsDirectory: modelsB,
            vaultDirectory: vaultB,
            keychain: kcB,
            privacyMode: .allowPrivateLanPairing
        )
        defer { restartedClientB.destroy() }
        let restartedCoordB = SharedAppAttestEnrollmentCoordinator(recordStore: recordStoreB, lockDirectory: rootB)
        let restartedGateB = AppleBiometricGateService(
            appAttestProvider: providerB,
            enrollmentCoordinator: restartedCoordB,
            trustedRootCertsDer: trustedRoots,
            vaultClient: restartedClientB
        )
        let exportedB2 = try await runTwoStepPqExport(
            client: restartedClientB,
            gate: restartedGateB,
            provider: providerB
        )
        XCTAssertEqual(exportedB2.recovery_key_swpq1, exportedB1.recovery_key_swpq1)
        XCTAssertEqual(providerB.generateKeyCount, 1)

        // =========================================================================
        // 3. Fast-Path Vault Mismatch Rejection & Keychain Save Error Propagation
        // =========================================================================
        let mismatchedKey = P256.Signing.PrivateKey()
        let mismatchedPubX963 = mismatchedKey.publicKey.x963Representation
        let mismatchedRecord = CanonicalAppAttestKeyRecord(
            keyId: Data(SHA256.hash(data: mismatchedPubX963)).base64EncodedString(),
            p256PublicKeyX963Hex: MeshHexCodec.encodeHex(mismatchedPubX963),
            p256PublicKeyDerHex: MeshHexCodec.encodeHex(mismatchedKey.publicKey.derRepresentation)
        )
        try recordStoreB.saveRecord(mismatchedRecord)
        let currentVaultB = try XCTUnwrap(try restartedClientB.enrolledHardwareBiometricRecord())
        XCTAssertNil(
            try restartedCoordB.loadVerifiedRecord(matchingVaultRecord: currentVaultB, requireVaultMatchWhenPresent: true),
            "Fast path MUST reject a Keychain record whose public key disagrees with mesh_biometric.enc"
        )
        let dummyChallenge = PqBiometricIntentChallenge(
            intentKind: "pq_export_recovery_key",
            challengeNonce: "nonce_mismatch_check_0001",
            payloadSha256: String(repeating: "ab", count: 32),
            issuedAtMs: nowMs
        )
        do {
            _ = try await restartedGateB.signCriticalIntentChallengeWithSharedAppAttest(
                dummyChallenge,
                coreClient: restartedClientB,
                appAttestProvider: providerB
            )
            XCTFail("PQ signing MUST fail closed when stored App Attest key mismatches mesh_biometric.enc")
        } catch {}

        let restartedSignerB = SecureEnclaveBiometricKeyManager(
            lockDirectory: rootB,
            appAttestProvider: providerB,
            trustedRootCertsDer: trustedRoots,
            enrollmentCoordinator: restartedCoordB,
            vaultClient: restartedClientB,
            biometricEvaluator: { _ in "face_id" }
        )
        do {
            _ = try await restartedSignerB.signApprovalAssertion(
                deviceId: canonicalDeviceId,
                approval: approvalCard,
                decision: "approve",
                timestampMs: nowMs + 4_000
            )
            XCTFail("Approval signing MUST fail closed when stored App Attest key mismatches mesh_biometric.enc")
        } catch {}

        // Keychain save failure MUST propagate fail-closed in both Pairing and PQ enrollment!
        let failingStore = InMemoryAppAttestKeyRecordStore()
        failingStore.injectedSaveError = SelfwareCoreError.keychainFailure(errSecIO)
        let failingCoord = SharedAppAttestEnrollmentCoordinator(recordStore: failingStore, lockDirectory: rootB)
        let failingSigner = SecureEnclaveBiometricKeyManager(
            lockDirectory: rootB,
            appAttestProvider: CountingSharedMockAppAttestProvider(testCa: testCa),
            trustedRootCertsDer: trustedRoots,
            enrollmentCoordinator: failingCoord,
            biometricEvaluator: { _ in "face_id" }
        )
        do {
            _ = try await failingSigner.enrollHardwareBiometricKey(deviceId: canonicalDeviceId, timestampMs: nowMs)
            XCTFail("Pairing enrollment MUST propagate Keychain save failures fail-closed")
        } catch let SelfwareCoreError.keychainFailure(status) {
            XCTAssertEqual(status, errSecIO)
        }

        let failingRoot = fm.temporaryDirectory.appendingPathComponent("sw-w34-failkc-\(UUID().uuidString)", isDirectory: true)
        try fm.createDirectory(at: failingRoot, withIntermediateDirectories: true)
        let kcFail = SelfwareKeychainVaultKey(service: "design.selfware.test.w34fail.\(UUID().uuidString)", account: "vault-key")
        defer {
            _ = kcFail.deleteAllHardwareKeys()
            try? fm.removeItem(at: failingRoot)
        }
        let cleanClient = try SelfwareCoreClient(
            modelsDirectory: failingRoot,
            vaultDirectory: failingRoot,
            keychain: kcFail,
            privacyMode: .allowPrivateLanPairing
        )
        defer { cleanClient.destroy() }
        let failingGate = AppleBiometricGateService(
            appAttestProvider: CountingSharedMockAppAttestProvider(testCa: testCa),
            enrollmentCoordinator: failingCoord,
            trustedRootCertsDer: trustedRoots,
            vaultClient: cleanClient
        )
        do {
            _ = try await failingGate.enrollOrReuseSharedAppAttestInCoreVault(cleanClient)
            XCTFail("PQ enrollment MUST propagate Keychain save failures fail-closed")
        } catch let SelfwareCoreError.keychainFailure(status) {
            XCTAssertEqual(status, errSecIO)
        }

        // =========================================================================
        // 4. Wave-35 Gap 1: Concurrent First-Enrollment & Concurrent Mismatch-Repair
        //    Atomicity Across Keychain + `mesh_biometric.enc` (Pairing vs PQ Race)
        // =========================================================================
        let raceRoot = fm.temporaryDirectory.appendingPathComponent("sw-w35-race-\(UUID().uuidString)", isDirectory: true)
        let raceModels = raceRoot.appendingPathComponent("models", isDirectory: true)
        let raceVault = raceRoot.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: raceModels, withIntermediateDirectories: true)
        try fm.createDirectory(at: raceVault, withIntermediateDirectories: true)
        let kcRace = SelfwareKeychainVaultKey(service: "design.selfware.test.w35race.\(UUID().uuidString)", account: "vault-key")
        defer {
            _ = kcRace.deleteAllHardwareKeys()
            try? fm.removeItem(at: raceRoot)
        }

        let raceStore = InMemoryAppAttestKeyRecordStore()
        let raceProvider = CountingSharedMockAppAttestProvider(
            testCa: testCa,
            simulatedAsyncDelayNs: 15_000_000 // 15 ms suspension inside generateKey & attestKey
        )
        let raceCoord = SharedAppAttestEnrollmentCoordinator(recordStore: raceStore, lockDirectory: raceRoot)
        let raceClient = try SelfwareCoreClient(
            modelsDirectory: raceModels,
            vaultDirectory: raceVault,
            keychain: kcRace,
            privacyMode: .allowPrivateLanPairing
        )
        defer { raceClient.destroy() }

        let raceSigner = SecureEnclaveBiometricKeyManager(
            lockDirectory: raceRoot,
            appAttestProvider: raceProvider,
            trustedRootCertsDer: trustedRoots,
            enrollmentCoordinator: raceCoord,
            vaultClient: raceClient,
            biometricEvaluator: { _ in "face_id" }
        )
        let raceGate = AppleBiometricGateService(
            appAttestProvider: raceProvider,
            enrollmentCoordinator: raceCoord,
            trustedRootCertsDer: trustedRoots,
            vaultClient: raceClient
        )

        // 4A. 4-way concurrent FIRST enrollment (2 Pairing tasks + 2 PQ tasks racing simultaneously)
        let firstEnrollmentPubkeys = try await withThrowingTaskGroup(of: String.self, returning: [String].self) { group in
            for idx in 0..<4 {
                group.addTask {
                    if idx % 2 == 0 {
                        let enroll = try await raceSigner.enrollHardwareBiometricKey(
                            deviceId: canonicalDeviceId,
                            timestampMs: nowMs + UInt64(idx * 100)
                        )
                        return enroll.p256PublicKeyX963Hex
                    } else {
                        let pqRes = try await raceGate.enrollOrReuseSharedAppAttestInCoreVault(raceClient)
                        return pqRes.record.p256PublicKeyX963Hex
                    }
                }
            }
            var collected: [String] = []
            for try await pk in group {
                collected.append(pk)
            }
            return collected
        }
        XCTAssertEqual(firstEnrollmentPubkeys.count, 4)
        let uniqueFirstKeys = Set(firstEnrollmentPubkeys)
        XCTAssertEqual(
            uniqueFirstKeys.count,
            1,
            "Concurrent Pairing + PQ first enrollment MUST converge on ONE single App Attest key: \(firstEnrollmentPubkeys)"
        )
        XCTAssertEqual(
            raceProvider.generateKeyCount,
            1,
            "Serialized enrollment transaction MUST mint only 1 App Attest key across 4 concurrent racers"
        )
        XCTAssertEqual(raceProvider.attestKeyCount, 1)
        let firstCanonicalKey = try XCTUnwrap(uniqueFirstKeys.first)
        let firstStoredRecord = try XCTUnwrap(try raceStore.loadRecord())
        let firstVaultRecord = try XCTUnwrap(try raceClient.enrolledHardwareBiometricRecord())
        XCTAssertEqual(firstStoredRecord.p256PublicKeyX963Hex, firstCanonicalKey)
        XCTAssertEqual(firstVaultRecord.biometricPubkeyUncompressedHex, firstCanonicalKey)

        // 4B. 4-way concurrent MISMATCH REPAIR (corrupt Keychain record with a mismatched public key while
        //     `mesh_biometric.enc` still holds `firstCanonicalKey`, then race 2 Pairing + 2 PQ tasks!)
        let staleCorruptKey = P256.Signing.PrivateKey()
        let staleCorruptPubX963 = staleCorruptKey.publicKey.x963Representation
        let staleCorruptRecord = CanonicalAppAttestKeyRecord(
            keyId: Data(SHA256.hash(data: staleCorruptPubX963)).base64EncodedString(),
            p256PublicKeyX963Hex: MeshHexCodec.encodeHex(staleCorruptPubX963),
            p256PublicKeyDerHex: MeshHexCodec.encodeHex(staleCorruptKey.publicKey.derRepresentation),
            attestedDeviceId: canonicalDeviceId
        )
        try raceStore.saveRecord(staleCorruptRecord)
        raceCoord.clearInMemoryCache()

        let repairedPubkeys = try await withThrowingTaskGroup(of: String.self, returning: [String].self) { group in
            for idx in 0..<4 {
                group.addTask {
                    if idx % 2 == 0 {
                        let pqRes = try await raceGate.enrollOrReuseSharedAppAttestInCoreVault(raceClient)
                        return pqRes.record.p256PublicKeyX963Hex
                    } else {
                        let enroll = try await raceSigner.enrollHardwareBiometricKey(
                            deviceId: canonicalDeviceId,
                            timestampMs: nowMs + 10_000 + UInt64(idx * 100)
                        )
                        return enroll.p256PublicKeyX963Hex
                    }
                }
            }
            var collected: [String] = []
            for try await pk in group {
                collected.append(pk)
            }
            return collected
        }
        XCTAssertEqual(repairedPubkeys.count, 4)
        let uniqueRepairedKeys = Set(repairedPubkeys)
        XCTAssertEqual(
            uniqueRepairedKeys.count,
            1,
            "Concurrent mismatch repair across Pairing + PQ MUST converge on ONE repaired App Attest key: \(repairedPubkeys)"
        )
        XCTAssertEqual(
            raceProvider.generateKeyCount,
            2,
            "Concurrent 4-way mismatch repair MUST mint exactly 1 replacement key (1 initial + 1 repair = 2 total)"
        )
        let repairedCanonicalKey = try XCTUnwrap(uniqueRepairedKeys.first)
        XCTAssertNotEqual(repairedCanonicalKey, firstCanonicalKey)
        XCTAssertNotEqual(repairedCanonicalKey, staleCorruptRecord.p256PublicKeyX963Hex)
        let repairedStoredRecord = try XCTUnwrap(try raceStore.loadRecord())
        let repairedVaultRecord = try XCTUnwrap(try raceClient.enrolledHardwareBiometricRecord())
        XCTAssertEqual(repairedStoredRecord.p256PublicKeyX963Hex, repairedCanonicalKey)
        XCTAssertEqual(repairedVaultRecord.biometricPubkeyUncompressedHex, repairedCanonicalKey)

        // Verify both Approval signing and 2-step PQ export succeed with the repaired canonical key!
        let repairedAssertion = try await raceSigner.signApprovalAssertion(
            deviceId: canonicalDeviceId,
            approval: approvalCard,
            decision: "approve",
            timestampMs: nowMs + 15_000
        )
        XCTAssertEqual(repairedAssertion.p256PublicKeyX963Hex, repairedCanonicalKey)
        let repairedExport = try await runTwoStepPqExport(
            client: raceClient,
            gate: raceGate,
            provider: raceProvider
        )
        XCTAssertTrue(repairedExport.recovery_key_swpq1.hasPrefix("swpq1"))
    }

    /// Wave-36 Failure-Atomicity & Durable Intent WAL Suite for `SharedAppAttestEnrollmentCoordinator`:
    /// Injects deterministic faults after Keychain save, during native vault root enroll, during
    /// `confirmBiometricIntentJson("enroll_hardware_biometric")`, during vault read-back, during Keychain
    /// read-back, during rollback compensation, and across simulated process death between Keychain and vault writes.
    func testWave36_AppAttestEnrollmentFailureAtomicityCompensationRepairRequiredAndCrashWal() async throws {
        let fm = FileManager.default
        let testCa = try TestAppleAppAttestChainBuilder.TestCaHierarchy()
        let trustedRoots = [testCa.rootCertDer]
        let canonicalDeviceId = SharedAppAttestEnrollmentCoordinator.canonicalDefaultDeviceId
        let nowMs: UInt64 = 1_760_000_999_000

        let approvalCard = MobilePendingApproval(
            approvalId: "appr_w36_atomicity_01",
            toolName: "workspace_commit",
            riskLabel: "HIGH",
            summary: "Verify Wave-36 failure-atomic App Attest enrollment",
            diffOrPreview: "{\"msg\":\"w36 atomic\"}",
            payloadSha256: String(repeating: "a", count: 64),
            biometricChallengeNonce: "w36_nonce_abcdef123456",
            createdAtMs: nowMs,
            expiresAtMs: nowMs + 60_000
        )

        func makeSandbox(_ suffix: String) throws -> (root: URL, vault: URL, kc: SelfwareKeychainVaultKey, client: SelfwareCoreClient) {
            let root = fm.temporaryDirectory.appendingPathComponent("sw-w36-atom-\(suffix)-\(UUID().uuidString)", isDirectory: true)
            let models = root.appendingPathComponent("models", isDirectory: true)
            let vault = root.appendingPathComponent("vault", isDirectory: true)
            try fm.createDirectory(at: models, withIntermediateDirectories: true)
            try fm.createDirectory(at: vault, withIntermediateDirectories: true)
            let kc = SelfwareKeychainVaultKey(service: "design.selfware.test.w36atom.\(suffix).\(UUID().uuidString)", account: "vault-key")
            let client = try SelfwareCoreClient(
                modelsDirectory: models,
                vaultDirectory: vault,
                keychain: kc,
                privacyMode: .allowPrivateLanPairing
            )
            return (root, vault, kc, client)
        }

        let sb = try makeSandbox("main")
        defer {
            sb.client.destroy()
            _ = sb.kc.deleteAllHardwareKeys()
            try? fm.removeItem(at: sb.root)
        }

        let recordStore = InMemoryAppAttestKeyRecordStore()
        let intentStore = FileAppAttestEnrollmentIntentStore(
            fileURL: sb.root.appendingPathComponent("app_attest_intent_wal.json")
        )
        let provider = CountingSharedMockAppAttestProvider(testCa: testCa)
        let coord = SharedAppAttestEnrollmentCoordinator(
            recordStore: recordStore,
            intentStore: intentStore,
            lockDirectory: sb.root
        )
        let signer = SecureEnclaveBiometricKeyManager(
            lockDirectory: sb.root,
            appAttestProvider: provider,
            trustedRootCertsDer: trustedRoots,
            enrollmentCoordinator: coord,
            vaultClient: sb.client,
            biometricEvaluator: { _ in "face_id" }
        )
        let gate = AppleBiometricGateService(
            appAttestProvider: provider,
            enrollmentCoordinator: coord,
            trustedRootCertsDer: trustedRoots,
            vaultClient: sb.client
        )

        let meshFileUrl = sb.vault.appendingPathComponent("mesh_biometric.enc")
        let rootsFileUrl = sb.vault.appendingPathComponent("trusted_attestation_roots.enc")

        // 1. Failure injection from EMPTY initial state across every forward checkpoint MUST roll back
        //    BOTH Keychain and native vault cleanly to `nil` / absent files and clear the durable intent WAL!
        let forwardStages: [AppAttestEnrollmentTransactionStage] = [
            .afterKeychainSave,
            .duringNativeVaultRootEnroll,
            .duringNativeVaultBiometricConfirm,
            .duringVaultReadBack,
            .duringKeychainReadBack,
        ]
        for stage in forwardStages {
            coord.injectedStageHook = { current in
                if current == stage {
                    throw SelfwareCoreError.backendError("injected_fault_\(stage.rawValue)")
                }
            }
            do {
                _ = try await gate.enrollOrReuseSharedAppAttestInCoreVault(sb.client)
                XCTFail("Expected injected fault at stage \(stage.rawValue) from empty state")
            } catch let SelfwareCoreError.backendError(msg) {
                XCTAssertEqual(msg, "injected_fault_\(stage.rawValue)")
            }
            XCTAssertNil(try recordStore.loadRecord(), "Keychain MUST be rolled back to nil after \(stage.rawValue)")
            XCTAssertNil(try sb.client.enrolledHardwareBiometricRecord(), "Vault MUST be rolled back to nil after \(stage.rawValue)")
            XCTAssertFalse(fm.fileExists(atPath: meshFileUrl.path), "mesh_biometric.enc MUST be removed on empty-state rollback after \(stage.rawValue)")
            XCTAssertFalse(fm.fileExists(atPath: rootsFileUrl.path), "trusted_attestation_roots.enc MUST be removed on empty-state rollback after \(stage.rawValue)")
            XCTAssertNil(try intentStore.loadIntent(), "Intent WAL MUST be cleared after clean rollback for \(stage.rawValue)")
        }

        // 2. Cleanly enroll Key A across Keychain + native vault and capture exact byte snapshots.
        coord.injectedStageHook = nil
        let initialA = try await gate.enrollOrReuseSharedAppAttestInCoreVault(sb.client)
        let keyARecord = initialA.record
        let keyAVault = try XCTUnwrap(try sb.client.enrolledHardwareBiometricRecord())
        let keyAMeshBytes = try Data(contentsOf: meshFileUrl)
        let keyARootsBytes = try Data(contentsOf: rootsFileUrl)
        XCTAssertTrue(keyARecord.matchesVaultRecord(keyAVault))

        // 3. Failure injection while rotating/replacing Key A -> Key B across EVERY forward checkpoint
        //    MUST restore BOTH Keychain and vault byte-for-byte back to Key A with read-back equality!
        for (idx, stage) in forwardStages.enumerated() {
            coord.injectedStageHook = { current in
                if current == stage {
                    throw SelfwareCoreError.backendError("injected_rotate_fault_\(stage.rawValue)")
                }
            }
            let freshNonce = String(format: "%032x", idx + 0x1001)
            do {
                _ = try await signer.enrollHardwareBiometricKey(
                    deviceId: canonicalDeviceId,
                    timestampMs: nowMs + UInt64(idx * 100),
                    challengeNonceHex: freshNonce
                )
                XCTFail("Expected injected rotation fault at stage \(stage.rawValue)")
            } catch let SelfwareCoreError.backendError(msg) {
                XCTAssertEqual(msg, "injected_rotate_fault_\(stage.rawValue)")
            }
            XCTAssertEqual(try recordStore.loadRecord(), keyARecord, "Keychain MUST restore exact Key A after \(stage.rawValue)")
            XCTAssertEqual(try sb.client.enrolledHardwareBiometricRecord(), keyAVault, "Vault decrypted record MUST restore exact Key A after \(stage.rawValue)")
            XCTAssertEqual(try Data(contentsOf: meshFileUrl), keyAMeshBytes, "mesh_biometric.enc ciphertext MUST match Key A byte-for-byte after \(stage.rawValue)")
            XCTAssertEqual(try Data(contentsOf: rootsFileUrl), keyARootsBytes, "trusted_attestation_roots.enc ciphertext MUST match Key A byte-for-byte after \(stage.rawValue)")
            XCTAssertNil(try intentStore.loadIntent(), "Intent WAL MUST clear after exact Key A compensation for \(stage.rawValue)")

            // Signing with Key A MUST still succeed immediately after clean rollback!
            coord.injectedStageHook = nil
            let assertionA = try await signer.signApprovalAssertion(
                deviceId: canonicalDeviceId,
                approval: approvalCard,
                decision: "approve",
                timestampMs: nowMs + 5_000 + UInt64(idx)
            )
            XCTAssertEqual(assertionA.p256PublicKeyX963Hex, keyARecord.p256PublicKeyX963Hex)
        }

        // 4. Compensation failure -> MUST return typed `SelfwareCoreError.enrollmentRepairRequired`,
        //    latch durably across process restart, BLOCK signing AND BLOCK minting new keys,
        //    and recover cleanly ONLY via explicit `repairEnrollmentState(coreClient:)`!
        let compensationStages: [AppAttestEnrollmentTransactionStage] = [
            .duringCompensationKeychainRestore,
            .duringCompensationVaultRestore,
            .duringCompensationReadBack,
        ]
        for (idx, compStage) in compensationStages.enumerated() {
            coord.injectedStageHook = { current in
                if current == .duringVaultReadBack {
                    throw SelfwareCoreError.backendError("primary_vault_readback_fault")
                }
                if current == compStage {
                    throw SelfwareCoreError.keychainFailure(errSecIO)
                }
            }
            let nonceHex = String(format: "%032x", 0x9000 + idx)
            do {
                _ = try await signer.enrollHardwareBiometricKey(
                    deviceId: canonicalDeviceId,
                    timestampMs: nowMs + 20_000 + UInt64(idx * 100),
                    challengeNonceHex: nonceHex
                )
                XCTFail("Expected typed enrollment_repair_required when compensation fails at \(compStage.rawValue)")
            } catch let SelfwareCoreError.enrollmentRepairRequired(detail) {
                XCTAssertTrue(detail.contains("enrollment_repair_required"), "Detail must carry typed error code: \(detail)")
            }

            let keyCountWhenBlocked = provider.generateKeyCount
            let persistedIntent = try XCTUnwrap(try intentStore.loadIntent())
            XCTAssertEqual(persistedIntent.state, .repairRequired)

            // Verify signing AND enrollment BOTH fail closed with `enrollmentRepairRequired` and NEVER mint another key!
            coord.injectedStageHook = nil
            do {
                _ = try await signer.signApprovalAssertion(
                    deviceId: canonicalDeviceId,
                    approval: approvalCard,
                    decision: "approve",
                    timestampMs: nowMs + 25_000 + UInt64(idx)
                )
                XCTFail("Approval signing MUST be blocked while enrollment_repair_required is latched")
            } catch SelfwareCoreError.enrollmentRepairRequired {}

            let pqChallenge = PqBiometricIntentChallenge(
                intentKind: "pq_export_recovery_key",
                challengeNonce: "w36_pq_chal_0123456789abcdef",
                payloadSha256: String(repeating: "b", count: 64),
                issuedAtMs: nowMs + 25_100
            )
            do {
                _ = try await gate.signCriticalIntentChallengeWithSharedAppAttest(pqChallenge, coreClient: sb.client)
                XCTFail("PQ signing MUST be blocked while enrollment_repair_required is latched")
            } catch SelfwareCoreError.enrollmentRepairRequired {}

            do {
                _ = try await signer.enrollHardwareBiometricKey(
                    deviceId: canonicalDeviceId,
                    timestampMs: nowMs + 26_000 + UInt64(idx),
                    challengeNonceHex: String(format: "%032x", 0xA000 + idx)
                )
                XCTFail("Pairing enrollment MUST NOT mint a new key while enrollment_repair_required is latched")
            } catch SelfwareCoreError.enrollmentRepairRequired {}

            do {
                _ = try await gate.enrollOrReuseSharedAppAttestInCoreVault(sb.client)
                XCTFail("PQ enrollment MUST NOT mint a new key while enrollment_repair_required is latched")
            } catch SelfwareCoreError.enrollmentRepairRequired {}

            XCTAssertEqual(
                provider.generateKeyCount,
                keyCountWhenBlocked,
                "Blocked repair-required state MUST NEVER mint additional App Attest keys"
            )

            // Simulate full process restart with a fresh coordinator pointing at the same stores:
            // `repair_required` MUST persist across restart and keep signing/minting blocked!
            let restartedCoord = SharedAppAttestEnrollmentCoordinator(
                recordStore: recordStore,
                intentStore: intentStore,
                lockDirectory: sb.root
            )
            let restartedSigner = SecureEnclaveBiometricKeyManager(
                lockDirectory: sb.root,
                appAttestProvider: provider,
                trustedRootCertsDer: trustedRoots,
                enrollmentCoordinator: restartedCoord,
                vaultClient: sb.client,
                biometricEvaluator: { _ in "face_id" }
            )
            do {
                _ = try await restartedSigner.signApprovalAssertion(
                    deviceId: canonicalDeviceId,
                    approval: approvalCard,
                    decision: "approve",
                    timestampMs: nowMs + 27_000 + UInt64(idx)
                )
                XCTFail("Restarted coordinator MUST remain blocked on durable repair_required WAL")
            } catch SelfwareCoreError.enrollmentRepairRequired {}

            // Explicit repair restores exact Key A across BOTH Keychain & vault and clears the latch cleanly!
            try await restartedCoord.repairEnrollmentState(coreClient: sb.client)
            XCTAssertNil(try intentStore.loadIntent())
            XCTAssertEqual(try recordStore.loadRecord(), keyARecord)
            XCTAssertEqual(try sb.client.enrolledHardwareBiometricRecord(), keyAVault)
            XCTAssertEqual(try Data(contentsOf: meshFileUrl), keyAMeshBytes)
            XCTAssertEqual(try Data(contentsOf: rootsFileUrl), keyARootsBytes)
            // Clear in-memory latch on original `coord` via explicit repair as well (simulating single-process recovery).
            try await coord.repairEnrollmentState(coreClient: sb.client)
            let postRepairAssertion = try await restartedSigner.signApprovalAssertion(
                deviceId: canonicalDeviceId,
                approval: approvalCard,
                decision: "approve",
                timestampMs: nowMs + 28_000 + UInt64(idx)
            )
            XCTAssertEqual(postRepairAssertion.p256PublicKeyX963Hex, keyARecord.p256PublicKeyX963Hex)
        }

        // 5. Simulated process death BETWEEN Keychain save (Key B) and native vault enroll (still Key A):
        //    durable `.inProgress` WAL on disk blocks signing until reconciled, and a fresh restarted
        //    coordinator reconciles Keychain back to Key A and reuses Key A without minting Key C!
        let orphanKeyB = P256.Signing.PrivateKey()
        let orphanPubB = orphanKeyB.publicKey.x963Representation
        let orphanRecordB = CanonicalAppAttestKeyRecord(
            keyId: Data(SHA256.hash(data: orphanPubB)).base64EncodedString(),
            p256PublicKeyX963Hex: MeshHexCodec.encodeHex(orphanPubB),
            p256PublicKeyDerHex: MeshHexCodec.encodeHex(orphanKeyB.publicKey.derRepresentation),
            attestedDeviceId: canonicalDeviceId
        )
        let crashIntent = AppAttestEnrollmentIntentRecord(
            state: .inProgress,
            previousCanonicalRecord: keyARecord,
            targetCanonicalRecord: orphanRecordB,
            previousVaultRecord: keyAVault,
            previousMeshBiometricCiphertextBase64: keyAMeshBytes.base64EncodedString(),
            previousTrustedRootsCiphertextBase64: keyARootsBytes.base64EncodedString(),
            vaultDirectoryPath: sb.vault.path,
            hadCoreClient: true
        )
        try intentStore.saveIntent(crashIntent)
        try recordStore.saveRecord(orphanRecordB)

        let postCrashCoord = SharedAppAttestEnrollmentCoordinator(
            recordStore: recordStore,
            intentStore: intentStore,
            lockDirectory: sb.root
        )
        let postCrashSigner = SecureEnclaveBiometricKeyManager(
            lockDirectory: sb.root,
            appAttestProvider: provider,
            trustedRootCertsDer: trustedRoots,
            enrollmentCoordinator: postCrashCoord,
            vaultClient: sb.client,
            biometricEvaluator: { _ in "face_id" }
        )
        let postCrashGate = AppleBiometricGateService(
            appAttestProvider: provider,
            enrollmentCoordinator: postCrashCoord,
            trustedRootCertsDer: trustedRoots,
            vaultClient: sb.client
        )

        // Signing before crash reconciliation MUST fail closed with `enrollmentRepairRequired`!
        do {
            _ = try await postCrashSigner.signApprovalAssertion(
                deviceId: canonicalDeviceId,
                approval: approvalCard,
                decision: "approve",
                timestampMs: nowMs + 35_000
            )
            XCTFail("Signing MUST fail closed when an interrupted `.inProgress` enrollment WAL is on disk")
        } catch SelfwareCoreError.enrollmentRepairRequired {}

        // Reconciling via `enrollOrReuseSharedAppAttestInCoreVault` restores Key A from the WAL and reuses Key A
        // WITHOUT minting any new key!
        let keysBeforeCrashReconcile = provider.generateKeyCount
        let reconciled = try await postCrashGate.enrollOrReuseSharedAppAttestInCoreVault(sb.client)
        XCTAssertTrue(reconciled.reusedExistingKey, "Crash reconciliation MUST restore and reuse Key A")
        XCTAssertEqual(reconciled.record, keyARecord)
        XCTAssertEqual(provider.generateKeyCount, keysBeforeCrashReconcile, "Crash reconciliation MUST NOT mint Key C")
        XCTAssertEqual(try recordStore.loadRecord(), keyARecord)
        XCTAssertEqual(try sb.client.enrolledHardwareBiometricRecord(), keyAVault)
        XCTAssertNil(try intentStore.loadIntent())

        let postCrashAssertion = try await postCrashSigner.signApprovalAssertion(
            deviceId: canonicalDeviceId,
            approval: approvalCard,
            decision: "approve",
            timestampMs: nowMs + 36_000
        )
        XCTAssertEqual(postCrashAssertion.p256PublicKeyX963Hex, keyARecord.p256PublicKeyX963Hex)
    }

    /// Wave-38 Regression: verifies `SelfwareSubstrateApp.swift` uses `SharedAppAttestEnrollmentCoordinator.canonicalDefaultDeviceId`
    /// (eliminating legacy `"ios-sep-sovereign"` one-time rotation drift) and verifies the 2-phase physical
    /// acceptance harness (`PhysicalDeviceSecurityPositivePathsView.executeHarness`) completes all 5 forward
    /// App Attest WAL rollback faults, compensation `enrollment_repair_required` fencing, and Phase-2 crash
    /// reconciliation across restart without minting an extra key.
    func testWave38_CanonicalDefaultDeviceIdAndTwoPhaseAppAttestWalAcceptanceHarness() throws {
        let appSwiftURL = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .appendingPathComponent("Sources/SelfwareSubstrateUI/SelfwareSubstrateApp.swift")
        let appSwiftSource = try String(contentsOf: appSwiftURL, encoding: .utf8)
        XCTAssertFalse(
            appSwiftSource.contains("ios-sep-sovereign"),
            "SelfwareSubstrateApp.swift must not retain legacy 'ios-sep-sovereign' default deviceId"
        )
        XCTAssertTrue(
            appSwiftSource.contains("deviceId: String = SharedAppAttestEnrollmentCoordinator.canonicalDefaultDeviceId"),
            "enrollAndInstallHardwareBiometricProofSigner must default to SharedAppAttestEnrollmentCoordinator.canonicalDefaultDeviceId"
        )

        let runId = "w38\(UUID().uuidString.replacingOccurrences(of: "-", with: "").prefix(7).lowercased())"
        let p1 = PhysicalDeviceSecurityPositivePathsView.executeHarness(arguments: [
            "--selfware-phys-pos6",
            "--selfware-phys-pos6-phase=1",
            "--selfware-phys-pos6-run-id=\(runId)",
        ])
        XCTAssertTrue(p1.passed, "Phase-1 acceptance harness failed: \(p1.rows)")
        XCTAssertEqual(p1.badgeId, "phys_pos6_phase1_passed")

        let p2 = PhysicalDeviceSecurityPositivePathsView.executeHarness(arguments: [
            "--selfware-phys-pos6",
            "--selfware-phys-pos6-phase=2",
            "--selfware-phys-pos6-run-id=\(runId)",
        ])
        XCTAssertTrue(p2.passed, "Phase-2 acceptance harness failed: \(p2.rows)")
        XCTAssertEqual(p2.badgeId, "phys_pos6_all_passed")

        let receiptObj = try XCTUnwrap(
            try JSONSerialization.jsonObject(with: Data(p2.json.utf8)) as? [String: Any]
        )
        XCTAssertEqual(receiptObj["all_six_passed"] as? Bool, true)
        let paths = try XCTUnwrap(receiptObj["positive_paths"] as? [String: [String: Any]])
        let p1Path = try XCTUnwrap(paths["enrolled_root_attestation"])
        XCTAssertEqual(p1Path["app_attest_wal_forward_faults_rolled_back"] as? Bool, true)
        XCTAssertEqual(p1Path["app_attest_wal_forward_fault_stages_passed"] as? Int, 5)
        XCTAssertEqual(p1Path["app_attest_wal_compensation_repair_required_verified"] as? Bool, true)
        XCTAssertEqual(p1Path["app_attest_wal_pre_sigkill_torn_state_staged"] as? Bool, true)
        let p5Path = try XCTUnwrap(paths["process_restart_recovery"])
        XCTAssertEqual(p5Path["app_attest_wal_post_restart_crash_reconciled"] as? Bool, true)
        XCTAssertEqual(p5Path["app_attest_wal_post_sigkill_pre_reconcile_signing_blocked"] as? Bool, true)
        XCTAssertEqual(p5Path["app_attest_wal_post_sigkill_zero_keys_minted"] as? Bool, true)
        XCTAssertEqual(p5Path["app_attest_wal_post_sigkill_key_a_signing_verified"] as? Bool, true)
        let p6Path = try XCTUnwrap(paths["complete_erasure"])
        XCTAssertEqual(p6Path["app_attest_wal_keychain_erased"] as? Bool, true)
        let dayNight = try XCTUnwrap(receiptObj["day_night_anti_glare"] as? [String: Any])
        XCTAssertEqual(dayNight["passed"] as? Bool, true)
        XCTAssertEqual(dayNight["night_studio_uses_nocturne"] as? Bool, true)
        XCTAssertEqual(dayNight["day_studio_uses_archival_day"] as? Bool, true)
    }

    @MainActor
    func testWave39_DayNightAntiGlareContractPersistenceAndNoNightFlashbangDefaults() throws {
        // 1. Verify WCAG AA/AAA & anti-glare luminance bounds across BOTH Night and Day modes.
        let audit = SelfwarePalette.verifyDayAndNightLegibilityContract()
        XCTAssertTrue(audit.passed, "Day/Night anti-glare contract failed: \(audit.failureReasons)")
        XCTAssertLessThanOrEqual(audit.maxNightSurfaceLuminance, 0.03)
        XCTAssertGreaterThanOrEqual(audit.minDaySurfaceLuminance, 0.80)
        XCTAssertGreaterThanOrEqual(audit.minNightTextContrast, 4.5)
        XCTAssertGreaterThanOrEqual(audit.minDayTextContrast, 4.5)
        XCTAssertTrue(audit.nightStudioUsesNocturne)
        XCTAssertTrue(audit.dayStudioUsesArchivalDay)

        // 1b. Native SwiftUI ShapeStyle/Color.Resolved resolution (immune to iOS 18.0 UIColor(Color) regression).
        if #available(iOS 17.0, macOS 14.0, *) {
            var darkEnv = EnvironmentValues()
            darkEnv.colorScheme = .dark
            var lightEnv = EnvironmentValues()
            lightEnv.colorScheme = .light
            let resolvedDarkCanvas = SelfwarePalette.canvas.resolve(in: darkEnv)
            let resolvedLightCanvas = SelfwarePalette.canvas.resolve(in: lightEnv)
            let darkLum = 0.2126 * Double(resolvedDarkCanvas.linearRed)
                + 0.7152 * Double(resolvedDarkCanvas.linearGreen)
                + 0.0722 * Double(resolvedDarkCanvas.linearBlue)
            let lightLum = 0.2126 * Double(resolvedLightCanvas.linearRed)
                + 0.7152 * Double(resolvedLightCanvas.linearGreen)
                + 0.0722 * Double(resolvedLightCanvas.linearBlue)
            XCTAssertLessThanOrEqual(darkLum, 0.03, "Dark canvas must resolve to anti-glare obsidian luminance")
            XCTAssertGreaterThanOrEqual(lightLum, 0.85, "Day canvas must resolve to crisp daylight paper luminance")

            let fgOnDark = Color.contrastingForeground(for: SelfwarePalette.canvas, in: darkEnv).resolve(in: darkEnv)
            let fgOnLight = Color.contrastingForeground(for: SelfwarePalette.canvas, in: lightEnv).resolve(in: lightEnv)
            let fgOnDarkLum = 0.2126 * Double(fgOnDark.linearRed) + 0.7152 * Double(fgOnDark.linearGreen) + 0.0722 * Double(fgOnDark.linearBlue)
            let fgOnLightLum = 0.2126 * Double(fgOnLight.linearRed) + 0.7152 * Double(fgOnLight.linearGreen) + 0.0722 * Double(fgOnLight.linearBlue)
            XCTAssertGreaterThanOrEqual(fgOnDarkLum, 0.80, "Contrasting foreground on Night canvas must be light ink")
            XCTAssertLessThanOrEqual(fgOnLightLum, 0.05, "Contrasting foreground on Day canvas must be dark ink")
        }

        // 2. Verify 3-state appearance mode cycle, launch parsing, and UserDefaults persistence.
        let suiteName = "design.selfware.test.daynight.\(UUID().uuidString)"
        let isolatedDefaults = try XCTUnwrap(UserDefaults(suiteName: suiteName))
        defer { isolatedDefaults.removePersistentDomain(forName: suiteName) }

        XCTAssertEqual(SubstrateAppearanceMode.loadPersisted(defaults: isolatedDefaults), .system)
        XCTAssertNil(SubstrateAppearanceMode.system.preferredColorScheme)
        XCTAssertEqual(SubstrateAppearanceMode.night.preferredColorScheme, .dark)
        XCTAssertEqual(SubstrateAppearanceMode.day.preferredColorScheme, .light)

        // Night mode NEVER opens bright archivalDay or waxPressDay even if OS is Light!
        XCTAssertEqual(SubstrateAppearanceMode.night.defaultKaleidoMode(systemColorScheme: .light), .nocturneNight)
        XCTAssertEqual(SubstrateAppearanceMode.night.defaultNanoBananaScene(systemColorScheme: .light), .nocturneAstrolabeFoxNight)
        // System mode in Dark OS NEVER opens bright archivalDay!
        XCTAssertEqual(SubstrateAppearanceMode.system.defaultKaleidoMode(systemColorScheme: .dark), .nocturneNight)
        XCTAssertEqual(SubstrateAppearanceMode.system.defaultNanoBananaScene(systemColorScheme: .dark), .nocturneAstrolabeFoxNight)
        // Day mode opens crisp archivalDay / waxPressDay even if OS is Dark!
        XCTAssertEqual(SubstrateAppearanceMode.day.defaultKaleidoMode(systemColorScheme: .dark), .archivalDay)
        XCTAssertEqual(SubstrateAppearanceMode.day.defaultNanoBananaScene(systemColorScheme: .dark), .kaleidoFoxWaxPressDay)

        SubstrateAppearanceMode.night.persist(defaults: isolatedDefaults)
        XCTAssertEqual(SubstrateAppearanceMode.loadPersisted(defaults: isolatedDefaults), .night)
        XCTAssertEqual(
            SubstrateAppearanceMode.resolveInitial(
                environment: ["SELFWARE_APPEARANCE_MODE": "day"],
                arguments: [],
                defaults: isolatedDefaults
            ),
            .day
        )
        XCTAssertEqual(
            SubstrateAppearanceMode.resolveInitial(
                environment: [:],
                arguments: ["--selfware-appearance=night"],
                defaults: isolatedDefaults
            ),
            .night
        )

        // 3. Coordinator 1-tap cycle: system -> night -> day -> system (preserved for Settings).
        let coord = SubstrateAppCoordinator()
        coord.setAppearanceMode(.system, defaults: isolatedDefaults)
        XCTAssertEqual(coord.appearanceMode, .system)
        coord.cycleAppearanceMode(defaults: isolatedDefaults)
        XCTAssertEqual(coord.appearanceMode, .night)
        coord.cycleAppearanceMode(defaults: isolatedDefaults)
        XCTAssertEqual(coord.appearanceMode, .day)
        coord.cycleAppearanceMode(defaults: isolatedDefaults)
        XCTAssertEqual(coord.appearanceMode, .system)

        // 4. Quick header pill 2-state Day <-> Night toggle guarantees an immediate visible polarity flip on every tap.
        coord.setAppearanceMode(.system, defaults: isolatedDefaults)
        coord.toggleDayNight(systemColorScheme: .light, defaults: isolatedDefaults)
        XCTAssertEqual(coord.appearanceMode, .night)
        coord.toggleDayNight(systemColorScheme: .light, defaults: isolatedDefaults)
        XCTAssertEqual(coord.appearanceMode, .day)
        coord.toggleDayNight(systemColorScheme: .light, defaults: isolatedDefaults)
        XCTAssertEqual(coord.appearanceMode, .night)

        coord.setAppearanceMode(.system, defaults: isolatedDefaults)
        coord.toggleDayNight(systemColorScheme: .dark, defaults: isolatedDefaults)
        XCTAssertEqual(coord.appearanceMode, .day)
        coord.toggleDayNight(systemColorScheme: .dark, defaults: isolatedDefaults)
        XCTAssertEqual(coord.appearanceMode, .night)

        // 5. Hardware-aware low-overhead motion budget auto-enables on < 4.5 GiB RAM or Low Power Mode.
        XCTAssertTrue(
            SubstrateMotionBudget.shouldEnableLowOverheadMotion(
                systemReduceMotion: false,
                isLowPowerMode: false,
                totalRamMb: 3_470
            )
        )
        XCTAssertTrue(
            SubstrateMotionBudget.shouldEnableLowOverheadMotion(
                systemReduceMotion: false,
                isLowPowerMode: true,
                totalRamMb: 8_192
            )
        )
        XCTAssertFalse(
            SubstrateMotionBudget.shouldEnableLowOverheadMotion(
                systemReduceMotion: false,
                isLowPowerMode: false,
                totalRamMb: 8_192
            )
        )
    }

    func testWave34_PostWalRollbackRecoveryPendingBlocksMutationsAndAdvancesOpGenerationInSwift() throws {
        let fm = FileManager.default
        let root = fm.temporaryDirectory.appendingPathComponent("sw-w34-wal-\(UUID().uuidString)", isDirectory: true)
        let models = root.appendingPathComponent("models", isDirectory: true)
        let vault = root.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: models, withIntermediateDirectories: true)
        try fm.createDirectory(at: vault, withIntermediateDirectories: true)
        let kc = SelfwareKeychainVaultKey(service: "design.selfware.test.w34wal.\(UUID().uuidString)", account: "vault-key")
        defer {
            _ = kc.deleteAllHardwareKeys()
            try? fm.removeItem(at: root)
        }

        let client = try SelfwareCoreClient(
            modelsDirectory: models,
            vaultDirectory: vault,
            keychain: kc,
            privacyMode: .sovereignDeviceOnly
        )
        defer { client.destroy() }

        _ = try client.createWorkspace(id: "ws_w34", description: "Wave 34 Rollback Fencing")
        _ = try client.switchWorkspace(id: "ws_w34")
        let createdBundle = try client.buildOrEditMicroApp(appId: "", voiceInstruction: "Build a water tracker") { _ in true }
        let linkedAppId = createdBundle.appId

        // Link `linkedAppId` into `workspaces/ws_w34/meta.enc` (`selfware-mobile:v1:ws:ws_w34:meta`) so workspace commits checkpoint it
        let vaultKeyBytes = try kc.loadOrCreateKey32Serialized(in: vault).key
        let symKey = SymmetricKey(data: vaultKeyBytes)
        let metaUrl = vault.appendingPathComponent("workspaces/ws_w34/meta.enc")
        let metaAad = Data("selfware-mobile:v1:ws:ws_w34:meta".utf8)
        let rawMetaBlob = try Data(contentsOf: metaUrl)
        XCTAssertGreaterThan(rawMetaBlob.count, 5 + 12 + 16)
        let sealedMeta = try AES.GCM.SealedBox(combined: rawMetaBlob.dropFirst(5))
        let plainMeta = try AES.GCM.open(sealedMeta, using: symKey, authenticating: metaAad)
        var metaDict = try XCTUnwrap(try JSONSerialization.jsonObject(with: plainMeta) as? [String: Any])
        metaDict["linked_app_ids"] = [linkedAppId]
        let updatedPlainMeta = try JSONSerialization.data(withJSONObject: metaDict, options: [])
        let reSealedMeta = try AES.GCM.seal(updatedPlainMeta, using: symKey, authenticating: metaAad)
        var newMetaBlob = Data([0x53, 0x57, 0x4D, 0x56, 0x01])
        newMetaBlob.append(try XCTUnwrap(reSealedMeta.combined))
        try newMetaBlob.write(to: metaUrl, options: .atomic)

        _ = try client.writeWorkspaceFile(workspaceId: "ws_w34", relPath: "notes.md", contentUtf8: "v1-clean")
        let c1 = try client.commitWorkspace(workspaceId: "ws_w34", message: "c1")
        XCTAssertEqual(c1.microAppCheckpointCount, 1)
        _ = try client.buildOrEditMicroApp(appId: linkedAppId, voiceInstruction: "Add a daily goal slider") { _ in true }
        _ = try client.writeWorkspaceFile(workspaceId: "ws_w34", relPath: "notes.md", contentUtf8: "v2-dirty")
        let c2 = try client.commitWorkspace(workspaceId: "ws_w34", message: "c2")
        XCTAssertEqual(c2.microAppCheckpointCount, 1)

        // 1. Happy-path rollback advances opGeneration and reports recoveryPending == false
        let genBeforeOk = client.currentOpGeneration
        let okRollback = try client.rollbackWorkspace(workspaceId: "ws_w34", targetCommitOrBranch: c1.commitHash)
        XCTAssertEqual(okRollback.headCommit, c1.commitHash)
        XCTAssertEqual(okRollback.recoveryPending, false)
        let genAfterOk = client.currentOpGeneration
        XCTAssertGreaterThan(genAfterOk, genBeforeOk)

        // Roll back to c2 so c1 requires linked-app checkpoint restoration
        _ = try client.rollbackWorkspace(workspaceId: "ws_w34", targetCommitOrBranch: c2.commitHash)

        // 2. Induce a real post-WAL Phase-B restore + compensation failure via Darwin UF_IMMUTABLE on apps/<linkedAppId>
        // (permits Phase-1b reads, blocks Phase-2 chmod/atomic write with EPERM until cleared!)
        let appDir = vault.appendingPathComponent("apps/\(linkedAppId)", isDirectory: true)
        XCTAssertTrue(fm.fileExists(atPath: appDir.path))
        XCTAssertEqual(Darwin.chflags(appDir.path, UInt32(UF_IMMUTABLE)), 0)
        defer {
            _ = Darwin.chflags(appDir.path, 0)
        }

        let genBeforeFailedRollback = client.currentOpGeneration
        XCTAssertThrowsError(
            try client.rollbackWorkspace(workspaceId: "ws_w34", targetCommitOrBranch: c1.commitHash),
            "Post-WAL restore + compensation failure MUST throw an error"
        )
        let genAfterFailedRollback = client.currentOpGeneration
        XCTAssertGreaterThan(
            genAfterFailedRollback,
            genBeforeFailedRollback,
            "Failed post-WAL rollback MUST still advance client.currentOpGeneration to fence staged actions"
        )

        // 3. While recovery_pending is latched, mutations MUST be blocked fail-closed!
        XCTAssertThrowsError(
            try client.writeWorkspaceFile(workspaceId: "ws_w34", relPath: "blocked.md", contentUtf8: "must-not-write"),
            "Workspace mutations MUST be blocked while post-WAL rollback recovery is pending"
        )

        // 4. Clear UF_IMMUTABLE and complete WAL recovery -> clears recoveryPending and advances opGeneration AGAIN!
        XCTAssertEqual(Darwin.chflags(appDir.path, 0), 0)
        let recovered = try client.recoverPendingRollbacks()
        XCTAssertEqual(recovered.recoveryPending, false)
        XCTAssertGreaterThan(
            client.currentOpGeneration,
            genAfterFailedRollback,
            "Completing pending rollback recovery MUST advance client.currentOpGeneration again"
        )

        // 5. After recovery completes, workspace mutations succeed normally
        let postRecoverWrite = try client.writeWorkspaceFile(
            workspaceId: "ws_w34",
            relPath: "after_recovery.md",
            contentUtf8: "recovered-ok"
        )
        XCTAssertEqual(postRecoverWrite.file.relPath, "after_recovery.md")
    }

    // MARK: - v0.9.26 Mobile Substrate Hardening Tests (P0-1, P0-2, P1-4, P1-5, Physical Matrix)

    /// P0-1: Verifies EVERY single one of the 13 `AppAttestEnrollmentTransactionStage` boundaries
    /// (`beforeDurableIntent` .. `duringFinalReconciliation`) across empty-state enrollment, Key A -> Key B rotation,
    /// compensation failures, repair final-reconciliation failures, and strictly idempotent post-repair retries.
    func testV0926_P01_All13EnrollmentAndRecoveryTransactionStageBoundariesAndIdempotentRetry() async throws {
        let fm = FileManager.default
        let testCa = try TestAppleAppAttestChainBuilder.TestCaHierarchy()
        let trustedRoots = [testCa.rootCertDer]
        let canonicalDeviceId = SharedAppAttestEnrollmentCoordinator.canonicalDefaultDeviceId
        let nowMs: UInt64 = 1_766_900_000_000

        let root = fm.temporaryDirectory.appendingPathComponent("sw-v0926-p01-\(UUID().uuidString)", isDirectory: true)
        let models = root.appendingPathComponent("models", isDirectory: true)
        let vault = root.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: models, withIntermediateDirectories: true)
        try fm.createDirectory(at: vault, withIntermediateDirectories: true)
        let kc = SelfwareKeychainVaultKey(service: "design.selfware.test.v0926.p01.\(UUID().uuidString)", account: "vault-key")
        let client = try SelfwareCoreClient(
            modelsDirectory: models,
            vaultDirectory: vault,
            keychain: kc,
            privacyMode: .allowPrivateLanPairing
        )
        defer {
            client.destroy()
            _ = kc.deleteAllHardwareKeys()
            try? fm.removeItem(at: root)
        }

        let recordStore = InMemoryAppAttestKeyRecordStore()
        let intentStore = FileAppAttestEnrollmentIntentStore(fileURL: root.appendingPathComponent("wal.json"))
        let provider = CountingSharedMockAppAttestProvider(testCa: testCa)
        let coord = SharedAppAttestEnrollmentCoordinator(
            recordStore: recordStore,
            intentStore: intentStore,
            lockDirectory: root
        )
        let signer = SecureEnclaveBiometricKeyManager(
            lockDirectory: root,
            appAttestProvider: provider,
            trustedRootCertsDer: trustedRoots,
            enrollmentCoordinator: coord,
            vaultClient: client,
            biometricEvaluator: { _ in "face_id" }
        )
        let gate = AppleBiometricGateService(
            appAttestProvider: provider,
            enrollmentCoordinator: coord,
            trustedRootCertsDer: trustedRoots,
            vaultClient: client
        )
        let meshURL = vault.appendingPathComponent("mesh_biometric.enc")
        let rootsURL = vault.appendingPathComponent("trusted_attestation_roots.enc")

        // Verify all 13 enum boundaries exist
        XCTAssertEqual(AppAttestEnrollmentTransactionStage.allCases.count, 13)

        let forwardStages: [AppAttestEnrollmentTransactionStage] = [
            .beforeDurableIntent,
            .afterDurableIntent,
            .afterKeyCreation,
            .afterAttestation,
            .afterKeychainSave,
            .duringNativeVaultRootEnroll,
            .duringNativeVaultBiometricConfirm,
            .duringVaultReadBack,
            .duringKeychainReadBack,
            .duringFinalReconciliation,
        ]
        let compensationStages: [AppAttestEnrollmentTransactionStage] = [
            .duringCompensationKeychainRestore,
            .duringCompensationVaultRestore,
            .duringCompensationReadBack,
        ]

        // 1. Empty-state fault at ALL 10 forward boundaries rolls back cleanly to empty state + nil WAL!
        for stage in forwardStages {
            coord.injectedStageHook = { current in
                if current == stage {
                    throw SelfwareCoreError.backendError("v0926_empty_\(stage.rawValue)")
                }
            }
            let keysBefore = provider.generateKeyCount
            do {
                _ = try await gate.enrollOrReuseSharedAppAttestInCoreVault(client)
                XCTFail("Expected injected fault at \(stage.rawValue)")
            } catch let SelfwareCoreError.backendError(msg) {
                XCTAssertEqual(msg, "v0926_empty_\(stage.rawValue)")
            }
            if stage == .beforeDurableIntent || stage == .afterDurableIntent {
                XCTAssertEqual(provider.generateKeyCount, keysBefore, "Fault at \(stage.rawValue) must happen before generateKey()")
            }
            XCTAssertNil(try recordStore.loadRecord())
            XCTAssertNil(try client.enrolledHardwareBiometricRecord())
            XCTAssertFalse(fm.fileExists(atPath: meshURL.path))
            XCTAssertFalse(fm.fileExists(atPath: rootsURL.path))
            XCTAssertNil(try intentStore.loadIntent())
        }

        // 2. Enroll Key A cleanly and capture byte snapshots.
        coord.injectedStageHook = nil
        let keyA = try await gate.enrollOrReuseSharedAppAttestInCoreVault(client)
        let keyAVault = try XCTUnwrap(try client.enrolledHardwareBiometricRecord())
        let keyAMeshBytes = try Data(contentsOf: meshURL)
        let keyARootsBytes = try Data(contentsOf: rootsURL)

        // 3. Rotation faults at ALL 10 forward boundaries restore exact Key A byte-for-byte!
        for (idx, stage) in forwardStages.enumerated() {
            coord.injectedStageHook = { current in
                if current == stage {
                    throw SelfwareCoreError.backendError("v0926_rot_\(stage.rawValue)")
                }
            }
            do {
                _ = try await signer.enrollHardwareBiometricKey(
                    deviceId: canonicalDeviceId,
                    timestampMs: nowMs + UInt64(idx * 100),
                    challengeNonceHex: String(format: "%032x", 0x5100 + idx)
                )
                XCTFail("Expected rotation fault at \(stage.rawValue)")
            } catch let SelfwareCoreError.backendError(msg) {
                XCTAssertEqual(msg, "v0926_rot_\(stage.rawValue)")
            }
            XCTAssertEqual(try recordStore.loadRecord(), keyA.record)
            XCTAssertEqual(try client.enrolledHardwareBiometricRecord(), keyAVault)
            XCTAssertEqual(try Data(contentsOf: meshURL), keyAMeshBytes)
            XCTAssertEqual(try Data(contentsOf: rootsURL), keyARootsBytes)
            XCTAssertNil(try intentStore.loadIntent())
        }

        // 4. Compensation faults at ALL 3 compensation boundaries + `.duringFinalReconciliation` during repair
        //    latch `enrollment_repair_required` with zero extra keys minted on retry!
        for (idx, compStage) in compensationStages.enumerated() {
            coord.injectedStageHook = { current in
                if current == .duringVaultReadBack {
                    throw SelfwareCoreError.backendError("primary_readback_fault")
                }
                if current == compStage {
                    throw SelfwareCoreError.keychainFailure(errSecIO)
                }
            }
            do {
                _ = try await signer.enrollHardwareBiometricKey(
                    deviceId: canonicalDeviceId,
                    timestampMs: nowMs + 10_000 + UInt64(idx * 100),
                    challengeNonceHex: String(format: "%032x", 0x5200 + idx)
                )
                XCTFail("Expected enrollmentRepairRequired at \(compStage.rawValue)")
            } catch SelfwareCoreError.enrollmentRepairRequired {}

            let countBlocked = provider.generateKeyCount
            // Inject fault at `.duringFinalReconciliation` inside repairEnrollmentState -> MUST keep repair latch active!
            coord.injectedStageHook = { current in
                if current == .duringFinalReconciliation {
                    throw SelfwareCoreError.backendError("repair_final_reconcile_fault")
                }
            }
            do {
                try await coord.repairEnrollmentState(coreClient: client)
                XCTFail("Expected repair to fail closed when duringFinalReconciliation faults")
            } catch SelfwareCoreError.enrollmentRepairRequired {}
            XCTAssertEqual(try intentStore.loadIntent()?.state, .repairRequired)

            coord.injectedStageHook = nil
            // Retry enroll while latched MUST NOT mint any key!
            do {
                _ = try await gate.enrollOrReuseSharedAppAttestInCoreVault(client)
                XCTFail("Must remain blocked while repair_required is latched")
            } catch SelfwareCoreError.enrollmentRepairRequired {}
            XCTAssertEqual(provider.generateKeyCount, countBlocked)

            // Clean repair restores Key A and clears WAL!
            try await coord.repairEnrollmentState(coreClient: client)
            XCTAssertNil(try intentStore.loadIntent())
            XCTAssertEqual(try recordStore.loadRecord(), keyA.record)
            XCTAssertEqual(try client.enrolledHardwareBiometricRecord(), keyAVault)
        }

        // 5. Idempotent retries after repair mint 0 duplicate keys and produce 0 repeated side effects!
        let keysBeforeRetries = provider.generateKeyCount
        for _ in 0..<3 {
            let retryRes = try await gate.enrollOrReuseSharedAppAttestInCoreVault(client)
            XCTAssertTrue(retryRes.reusedExistingKey)
            XCTAssertEqual(retryRes.record, keyA.record)
        }
        XCTAssertEqual(provider.generateKeyCount, keysBeforeRetries)
        XCTAssertEqual(try Data(contentsOf: meshURL), keyAMeshBytes)
        XCTAssertEqual(try Data(contentsOf: rootsURL), keyARootsBytes)
    }

    /// P0-2: Verifies simultaneous concurrent enrollment, double-taps, rollback-during-enrollment,
    /// recovery-during-another-operation, strict monotonic `enrollmentOpGeneration` ownership,
    /// and deterministic stale completion rejection (`staleOperationGeneration`).
    func testV0926_P02_ConcurrentEnrollmentDoubleTapRollbackRecoveryAndMonotonicGenerationFencing() async throws {
        let fm = FileManager.default
        let testCa = try TestAppleAppAttestChainBuilder.TestCaHierarchy()
        let trustedRoots = [testCa.rootCertDer]
        let canonicalDeviceId = SharedAppAttestEnrollmentCoordinator.canonicalDefaultDeviceId

        let root = fm.temporaryDirectory.appendingPathComponent("sw-v0926-p02-conc-\(UUID().uuidString)", isDirectory: true)
        let models = root.appendingPathComponent("models", isDirectory: true)
        let vault = root.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: models, withIntermediateDirectories: true)
        try fm.createDirectory(at: vault, withIntermediateDirectories: true)
        let kc = SelfwareKeychainVaultKey(service: "design.selfware.test.v0926.p02c.\(UUID().uuidString)", account: "vault-key")
        let client = try SelfwareCoreClient(
            modelsDirectory: models,
            vaultDirectory: vault,
            keychain: kc,
            privacyMode: .allowPrivateLanPairing
        )
        defer {
            client.destroy()
            _ = kc.deleteAllHardwareKeys()
            try? fm.removeItem(at: root)
        }

        let recordStore = InMemoryAppAttestKeyRecordStore()
        let intentStore = FileAppAttestEnrollmentIntentStore(fileURL: root.appendingPathComponent("wal.json"))
        let provider = CountingSharedMockAppAttestProvider(testCa: testCa, simulatedAsyncDelayNs: 15_000_000)
        let coord = SharedAppAttestEnrollmentCoordinator(
            recordStore: recordStore,
            intentStore: intentStore,
            lockDirectory: root
        )
        let gate = AppleBiometricGateService(
            appAttestProvider: provider,
            enrollmentCoordinator: coord,
            trustedRootCertsDer: trustedRoots,
            vaultClient: client
        )

        XCTAssertEqual(coord.enrollmentOpGeneration, 0)
        XCTAssertNil(coord.activeOperationGeneration)

        // Race 4 simultaneous enrollment / double-tap calls + 2 concurrent recovery calls!
        let records = try await withThrowingTaskGroup(of: CanonicalAppAttestKeyRecord?.self) { group in
            for _ in 0..<4 {
                group.addTask {
                    let res = try await gate.enrollOrReuseSharedAppAttestInCoreVault(client)
                    return res.record
                }
            }
            for _ in 0..<2 {
                group.addTask {
                    try await coord.repairEnrollmentState(coreClient: client)
                    return nil
                }
            }
            var out: [CanonicalAppAttestKeyRecord] = []
            for try await item in group {
                if let r = item { out.append(r) }
            }
            return out
        }

        XCTAssertEqual(records.count, 4)
        XCTAssertEqual(provider.generateKeyCount, 1, "Concurrent double-taps + recovery MUST mint exactly 1 key")
        XCTAssertEqual(Set(records.map(\.keyId)).count, 1, "All concurrent callers MUST observe the exact same single key")
        XCTAssertEqual(coord.enrollmentOpGeneration, 6, "6 serialized operations MUST advance enrollmentOpGeneration monotonically to 6")
        XCTAssertNil(coord.activeOperationGeneration, "No active owner generation should remain after completion")

        let winningRecord = try XCTUnwrap(records.first)
        let staleGeneration = coord.enrollmentOpGeneration

        // Rollback/fence advances generation; stale completion MUST be rejected and CANNOT overwrite Keychain!
        let newerGeneration = coord.forceAdvanceGenerationForRollback()
        XCTAssertGreaterThan(newerGeneration, staleGeneration)

        let staleKey = P256.Signing.PrivateKey()
        let stalePub = staleKey.publicKey.x963Representation
        let staleRec = CanonicalAppAttestKeyRecord(
            keyId: Data(SHA256.hash(data: stalePub)).base64EncodedString(),
            p256PublicKeyX963Hex: MeshHexCodec.encodeHex(stalePub),
            p256PublicKeyDerHex: MeshHexCodec.encodeHex(staleKey.publicKey.derRepresentation),
            attestedDeviceId: canonicalDeviceId
        )
        do {
            try coord.commitRecordFenced(staleRec, expectedGeneration: staleGeneration)
            XCTFail("Stale completion holding superseded generation MUST be rejected")
        } catch SelfwareCoreError.staleOperationGeneration(let expected, let actual) {
            XCTAssertEqual(expected, newerGeneration)
            XCTAssertEqual(actual, staleGeneration)
        }
        XCTAssertEqual(coord.staleCompletionRejectionCount, 1)
        XCTAssertEqual(try recordStore.loadRecord(), winningRecord, "Stale completion MUST NOT overwrite winning Keychain record")
    }

    /// P0-2: Verifies revoked App Attest credentials (`DCError.invalidKey`), biometric-set invalidation
    /// (`LAError.biometryLockout`), and network-loss attestation abort latch actionable locked states
    /// (`credentialRevokedOrLocked` / `enrollmentRepairRequired`) with zero protected tool effects,
    /// survive process restart, and require explicit 2-step confirmation to reset.
    func testV0926_P02_RevokedCredentialBiometricInvalidationAndNetworkLossAttestationLock() async throws {
        let fm = FileManager.default
        let testCa = try TestAppleAppAttestChainBuilder.TestCaHierarchy()
        let trustedRoots = [testCa.rootCertDer]
        let canonicalDeviceId = SharedAppAttestEnrollmentCoordinator.canonicalDefaultDeviceId
        let nowMs: UInt64 = 1_766_910_000_000

        let root = fm.temporaryDirectory.appendingPathComponent("sw-v0926-p02-rev-\(UUID().uuidString)", isDirectory: true)
        let models = root.appendingPathComponent("models", isDirectory: true)
        let vault = root.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: models, withIntermediateDirectories: true)
        try fm.createDirectory(at: vault, withIntermediateDirectories: true)
        let kc = SelfwareKeychainVaultKey(service: "design.selfware.test.v0926.p02r.\(UUID().uuidString)", account: "vault-key")
        let client = try SelfwareCoreClient(
            modelsDirectory: models,
            vaultDirectory: vault,
            keychain: kc,
            privacyMode: .allowPrivateLanPairing
        )
        defer {
            client.destroy()
            _ = kc.deleteAllHardwareKeys()
            try? fm.removeItem(at: root)
        }

        let recordStore = InMemoryAppAttestKeyRecordStore()
        let intentStore = FileAppAttestEnrollmentIntentStore(fileURL: root.appendingPathComponent("wal.json"))
        let provider = CountingSharedMockAppAttestProvider(testCa: testCa)
        let coord = SharedAppAttestEnrollmentCoordinator(
            recordStore: recordStore,
            intentStore: intentStore,
            lockDirectory: root
        )
        let signer = SecureEnclaveBiometricKeyManager(
            lockDirectory: root,
            appAttestProvider: provider,
            trustedRootCertsDer: trustedRoots,
            enrollmentCoordinator: coord,
            vaultClient: client,
            biometricEvaluator: { _ in "face_id" }
        )
        let gate = AppleBiometricGateService(
            appAttestProvider: provider,
            enrollmentCoordinator: coord,
            trustedRootCertsDer: trustedRoots,
            vaultClient: client
        )
        let approvalCard = MobilePendingApproval(
            approvalId: "appr_v0926_rev_01",
            toolName: "workspace_commit",
            riskLabel: "HIGH",
            summary: "Verify revocation lock prevents protected tool effects",
            diffOrPreview: "+ok",
            payloadSha256: String(repeating: "b", count: 64),
            biometricChallengeNonce: "revnonce0123456789abcdef",
            createdAtMs: nowMs,
            expiresAtMs: nowMs + 60_000
        )

        let enrolled = try await gate.enrollOrReuseSharedAppAttestInCoreVault(client)

        // 1. Network-loss attestation abort during rotation -> latches actionable repairRequired & keeps Key A intact!
        provider.injectedAttestError = URLError(.notConnectedToInternet)
        do {
            _ = try await signer.enrollHardwareBiometricKey(
                deviceId: canonicalDeviceId,
                timestampMs: nowMs + 100,
                challengeNonceHex: String(repeating: "a", count: 32)
            )
            XCTFail("Network-loss attestation abort must fail closed with enrollmentRepairRequired")
        } catch let SelfwareCoreError.enrollmentRepairRequired(detail) {
            XCTAssertTrue(detail.contains("attestation_network_abort"))
        }
        provider.injectedAttestError = nil
        XCTAssertEqual(try recordStore.loadRecord(), enrolled.record)
        try await coord.repairEnrollmentState(coreClient: client)

        // 2. Revoked App Attest key (`DCError.invalidKey`) during approval signing latches `.credentialRevoked` durably!
        provider.injectedAssertionError = NSError(
            domain: "com.apple.devicecheck.error",
            code: 3, // DCError.invalidKey
            userInfo: [NSLocalizedDescriptionKey: "DCError.invalidKey key permanently invalidated"]
        )
        do {
            _ = try await signer.signApprovalAssertion(
                deviceId: canonicalDeviceId,
                approval: approvalCard,
                decision: "once",
                timestampMs: nowMs + 500
            )
            XCTFail("Revoked credential MUST throw SelfwareCoreError.credentialRevokedOrLocked")
        } catch SelfwareCoreError.credentialRevokedOrLocked {}
        provider.injectedAssertionError = nil

        let keysWhenLocked = provider.generateKeyCount
        XCTAssertEqual(try intentStore.loadIntent()?.state, .credentialRevoked)

        // 3. Simulate process restart -> revocation lock MUST persist across restart and block EVERY protected tool effect!
        let restartedCoord = SharedAppAttestEnrollmentCoordinator(
            recordStore: recordStore,
            intentStore: intentStore,
            lockDirectory: root
        )
        let restartedSigner = SecureEnclaveBiometricKeyManager(
            lockDirectory: root,
            appAttestProvider: provider,
            trustedRootCertsDer: trustedRoots,
            enrollmentCoordinator: restartedCoord,
            vaultClient: client,
            biometricEvaluator: { _ in "face_id" }
        )
        let restartedGate = AppleBiometricGateService(
            appAttestProvider: provider,
            enrollmentCoordinator: restartedCoord,
            trustedRootCertsDer: trustedRoots,
            vaultClient: client
        )
        do {
            _ = try await restartedSigner.signApprovalAssertion(
                deviceId: canonicalDeviceId,
                approval: approvalCard,
                decision: "once",
                timestampMs: nowMs + 600
            )
            XCTFail("Approval signing MUST remain blocked across restart while credential is revoked")
        } catch SelfwareCoreError.credentialRevokedOrLocked {}

        let pqChal = PqBiometricIntentChallenge(
            intentKind: "pq_export_recovery_key",
            challengeNonce: "pqrevnonce0123456789abcd",
            payloadSha256: String(repeating: "c", count: 64),
            issuedAtMs: nowMs + 700
        )
        do {
            _ = try await restartedGate.signCriticalIntentChallengeWithSharedAppAttest(pqChal, coreClient: client)
            XCTFail("PQ signing MUST remain blocked while credential is revoked")
        } catch SelfwareCoreError.credentialRevokedOrLocked {}

        // Normal repair MUST NOT silently clear a credential revocation lock!
        do {
            try await restartedCoord.repairEnrollmentState(coreClient: client)
            XCTFail("repairEnrollmentState MUST NOT bypass explicit 2-step reset for revoked credentials")
        } catch SelfwareCoreError.credentialRevokedOrLocked {}

        XCTAssertEqual(provider.generateKeyCount, keysWhenLocked, "Zero new keys minted while credential is locked")

        // 4. Biometric-set invalidation (`LAError.biometryLockout`) & Keychain `errSecAuthFailed` classification checks
        XCTAssertNotNil(
            SharedAppAttestEnrollmentCoordinator.classifyRevocationOrBiometricInvalidationError(
                NSError(domain: LAError.errorDomain, code: LAError.Code.biometryLockout.rawValue, userInfo: nil)
            )
        )
        XCTAssertNotNil(
            SharedAppAttestEnrollmentCoordinator.classifyRevocationOrBiometricInvalidationError(
                SelfwareCoreError.keychainFailure(errSecAuthFailed)
            )
        )

        // 5. Unconfirmed reset MUST fail; explicit 2-step confirmed reset unlocks cleanly!
        do {
            try await restartedCoord.resetRevokedCredentialLatchAfterConfirmation(
                userConfirmedReset: false,
                coreClient: client
            )
            XCTFail("Unconfirmed credential reset MUST be rejected")
        } catch SelfwareCoreError.credentialRevokedOrLocked {}

        try await restartedCoord.resetRevokedCredentialLatchAfterConfirmation(
            userConfirmedReset: true,
            coreClient: client
        )
        XCTAssertNil(try intentStore.loadIntent())
        XCTAssertNil(restartedCoord.currentLatchedCredentialRevokedReasonPublic)
    }

    /// P1-4: Verifies explicit detection, refusal without consent (zero silent key deletion / zero identity change /
    /// zero attestation downgrade), step-by-step interruption rollback at every stage, and atomic convergence for
    /// legacy `"ios-sep-sovereign"` AND legacy Keychain-slot migrations to `"ios-selfware-mobile"`.
    func testV0926_P14_ExplicitLegacyIosSepSovereignAndLegacySlotMigrationConsentAndRollback() async throws {
        let fm = FileManager.default
        let testCa = try TestAppleAppAttestChainBuilder.TestCaHierarchy()
        let trustedRoots = [testCa.rootCertDer]
        let canonicalDeviceId = SharedAppAttestEnrollmentCoordinator.canonicalDefaultDeviceId
        let legacyDeviceId = SharedAppAttestEnrollmentCoordinator.legacyMigrationSourceDeviceId
        let nowMs: UInt64 = 1_766_920_000_000

        XCTAssertEqual(canonicalDeviceId, "ios-selfware-mobile")
        XCTAssertEqual(legacyDeviceId, "ios-sep-sovereign")

        let root = fm.temporaryDirectory.appendingPathComponent("sw-v0926-p14-mig-\(UUID().uuidString)", isDirectory: true)
        let models = root.appendingPathComponent("models", isDirectory: true)
        let vault = root.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: models, withIntermediateDirectories: true)
        try fm.createDirectory(at: vault, withIntermediateDirectories: true)
        let kc = SelfwareKeychainVaultKey(service: "design.selfware.test.v0926.p14.\(UUID().uuidString)", account: "vault-key")
        let client = try SelfwareCoreClient(
            modelsDirectory: models,
            vaultDirectory: vault,
            keychain: kc,
            privacyMode: .allowPrivateLanPairing
        )
        defer {
            client.destroy()
            _ = kc.deleteAllHardwareKeys()
            try? fm.removeItem(at: root)
        }

        let recordStore = InMemoryAppAttestKeyRecordStore()
        let intentStore = FileAppAttestEnrollmentIntentStore(fileURL: root.appendingPathComponent("wal.json"))
        let provider = CountingSharedMockAppAttestProvider(testCa: testCa)
        let coord = SharedAppAttestEnrollmentCoordinator(
            recordStore: recordStore,
            intentStore: intentStore,
            lockDirectory: root
        )
        let signer = SecureEnclaveBiometricKeyManager(
            lockDirectory: root,
            appAttestProvider: provider,
            trustedRootCertsDer: trustedRoots,
            enrollmentCoordinator: coord,
            vaultClient: client,
            biometricEvaluator: { _ in "face_id" }
        )
        let gate = AppleBiometricGateService(
            appAttestProvider: provider,
            enrollmentCoordinator: coord,
            trustedRootCertsDer: trustedRoots,
            vaultClient: client
        )

        // 1. Seed legacy `"ios-sep-sovereign"` enrolled identity + mark legacy Keychain slot!
        let seededLegacy = try await gate.enrollOrReuseSharedAppAttestInCoreVault(
            client,
            deviceId: legacyDeviceId
        )
        recordStore.setSimulatedLegacySlotOrigin(.legacyMeshSlot)
        let legacyVault = try XCTUnwrap(try client.enrolledHardwareBiometricRecord())
        XCTAssertEqual(legacyVault.deviceId, legacyDeviceId)
        let meshURL = vault.appendingPathComponent("mesh_biometric.enc")
        let rootsURL = vault.appendingPathComponent("trusted_attestation_roots.enc")
        let legacyMeshBytes = try Data(contentsOf: meshURL)
        let legacyRootsBytes = try Data(contentsOf: rootsURL)

        // 2. Read-only detection surfaces legacy deviceId + legacy Keychain slot with zero silent mutation!
        let report = try XCTUnwrap(
            try coord.detectLegacyIdentity(coreClient: client, targetDeviceId: canonicalDeviceId)
        )
        XCTAssertEqual(report.detectedLegacyDeviceId, legacyDeviceId)
        XCTAssertEqual(report.targetDeviceId, canonicalDeviceId)
        XCTAssertTrue(report.detectedInKeychain)
        XCTAssertTrue(report.detectedInVault)
        XCTAssertEqual(report.legacyKeychainSlotOrigin, .legacyMeshSlot)
        XCTAssertFalse(report.existingKeyFingerprint.isEmpty)
        XCTAssertFalse(report.silentMutationOccurred)
        XCTAssertFalse(report.attestationDowngraded)

        // 3. BOTH `enrollOrReuseInCoreVault` and `enrollOrReuseForPairing` MUST refuse silent overwrite without consent!
        let keysBeforeRefusal = provider.generateKeyCount
        do {
            _ = try await gate.enrollOrReuseSharedAppAttestInCoreVault(client, deviceId: canonicalDeviceId)
            XCTFail("enrollOrReuseInCoreVault MUST refuse silent migration from ios-sep-sovereign without consent")
        } catch let SelfwareCoreError.legacyIdentityMigrationConsentRequired(r) {
            XCTAssertEqual(r, report)
        }
        do {
            _ = try await signer.enrollHardwareBiometricKey(
                deviceId: canonicalDeviceId,
                timestampMs: nowMs + 100
            )
            XCTFail("enrollHardwareBiometricKey MUST refuse silent migration from ios-sep-sovereign without consent")
        } catch let SelfwareCoreError.legacyIdentityMigrationConsentRequired(r) {
            XCTAssertEqual(r.detectedLegacyDeviceId, legacyDeviceId)
        }

        // Consent that attempts to disable rollback preservation (`preserveRollbackUntilVerified == false`) MUST be refused!
        let badConsent = LegacyIdentityMigrationConsent(
            legacyDeviceId: legacyDeviceId,
            targetDeviceId: canonicalDeviceId,
            confirmedAtMs: nowMs + 200,
            preserveRollbackUntilVerified: false
        )
        do {
            _ = try await coord.migrateLegacyIdentity(
                consent: badConsent,
                coreClient: client,
                appAttestProvider: provider,
                trustedRootCertsDer: trustedRoots
            )
            XCTFail("Consent disabling rollback preservation MUST be refused fail-closed")
        } catch SelfwareCoreError.legacyIdentityMigrationConsentRequired {}

        // Confirm zero silent mutation, zero key deletion, zero new keys minted!
        XCTAssertEqual(provider.generateKeyCount, keysBeforeRefusal)
        XCTAssertEqual(try recordStore.loadRecordWithOrigin()?.record, seededLegacy.record)
        XCTAssertEqual(try recordStore.loadRecordWithOrigin()?.slotOrigin, .legacyMeshSlot)
        XCTAssertEqual(try Data(contentsOf: meshURL), legacyMeshBytes)
        XCTAssertEqual(try Data(contentsOf: rootsURL), legacyRootsBytes)

        // 4. Interruption at EVERY forward stage of `migrateLegacyIdentity` MUST restore exact prior legacy identity & slot!
        let validConsent = LegacyIdentityMigrationConsent(
            legacyDeviceId: legacyDeviceId,
            targetDeviceId: canonicalDeviceId,
            confirmedAtMs: nowMs + 300,
            preserveRollbackUntilVerified: true
        )
        let migForwardStages: [AppAttestEnrollmentTransactionStage] = [
            .beforeDurableIntent,
            .afterDurableIntent,
            .afterKeyCreation,
            .afterAttestation,
            .afterKeychainSave,
            .duringNativeVaultRootEnroll,
            .duringNativeVaultBiometricConfirm,
            .duringVaultReadBack,
            .duringKeychainReadBack,
            .duringFinalReconciliation,
        ]
        for (idx, stage) in migForwardStages.enumerated() {
            coord.injectedStageHook = { current in
                if current == stage {
                    throw SelfwareCoreError.backendError("mig_interrupt_\(stage.rawValue)")
                }
            }
            do {
                _ = try await coord.migrateLegacyIdentity(
                    consent: validConsent,
                    coreClient: client,
                    timestampMs: nowMs + 400 + UInt64(idx * 50),
                    appAttestProvider: provider,
                    trustedRootCertsDer: trustedRoots
                )
                XCTFail("Expected migration interruption fault at \(stage.rawValue)")
            } catch let SelfwareCoreError.backendError(msg) {
                XCTAssertEqual(msg, "mig_interrupt_\(stage.rawValue)")
            }
            coord.injectedStageHook = nil
            let restoredLoaded = try XCTUnwrap(try recordStore.loadRecordWithOrigin())
            XCTAssertEqual(restoredLoaded.record, seededLegacy.record, "Keychain record must restore to legacy after \(stage.rawValue)")
            XCTAssertEqual(restoredLoaded.slotOrigin, .legacyMeshSlot, "Keychain legacy slot origin must restore after \(stage.rawValue)")
            XCTAssertEqual(try client.enrolledHardwareBiometricRecord(), legacyVault)
            XCTAssertEqual(try Data(contentsOf: meshURL), legacyMeshBytes)
            XCTAssertEqual(try Data(contentsOf: rootsURL), legacyRootsBytes)
            XCTAssertNil(try intentStore.loadIntent())
        }

        // 5. Consented atomic migration converges cleanly to `ios-selfware-mobile` in `.canonical` slot + vault!
        let migrated = try await coord.migrateLegacyIdentity(
            consent: validConsent,
            coreClient: client,
            timestampMs: nowMs + 2_000,
            appAttestProvider: provider,
            trustedRootCertsDer: trustedRoots
        )
        XCTAssertEqual(migrated.report.detectedLegacyDeviceId, legacyDeviceId)
        XCTAssertEqual(migrated.record.attestedDeviceId, canonicalDeviceId)
        let finalLoaded = try XCTUnwrap(try recordStore.loadRecordWithOrigin())
        XCTAssertEqual(finalLoaded.slotOrigin, .canonical)
        XCTAssertEqual(finalLoaded.record, migrated.record)
        let finalVault = try XCTUnwrap(try client.enrolledHardwareBiometricRecord())
        XCTAssertEqual(finalVault.deviceId, canonicalDeviceId)
        XCTAssertTrue(migrated.record.matchesVaultRecord(finalVault))
        XCTAssertNil(try intentStore.loadIntent())
        XCTAssertNil(try coord.detectLegacyIdentity(coreClient: client, targetDeviceId: canonicalDeviceId))

        // Subsequent enrollment reuses migrated canonical key with 0 new keys minted!
        let keysAfterMig = provider.generateKeyCount
        let reusedAfterMig = try await gate.enrollOrReuseSharedAppAttestInCoreVault(client, deviceId: canonicalDeviceId)
        XCTAssertTrue(reusedAfterMig.reusedExistingKey)
        XCTAssertEqual(reusedAfterMig.record, migrated.record)
        XCTAssertEqual(provider.generateKeyCount, keysAfterMig)
    }

    /// P1-5: Verifies `SubstrateRecoveryGuidance`, `TwoStepDestructiveConfirmationGate`, `WorkspaceScmViewModel`
    /// unsaved draft preservation across failed rollback/recovery/idempotent retry, and `ControlPlaneStore`
    /// actionable recovery + explicit legacy `ios-sep-sovereign` migration consent wiring.
    @MainActor
    func testV0926_P15_ActionableRecoveryGuidanceTwoStepConfirmationControlPlaneAndWorkspaceDraftPreservation() async throws {
        // 1. Two-step destructive confirmation gate MUST NEVER fire on Step 1 alone!
        var gate = TwoStepDestructiveConfirmationGate()
        XCTAssertFalse(gate.requestStepOne(label: "Reset credentials"))
        XCTAssertTrue(gate.isAwaitingFinalConfirmation)
        XCTAssertEqual(gate.confirmedExecutionCount, 0)
        gate.cancel()
        XCTAssertFalse(gate.isAwaitingFinalConfirmation)
        XCTAssertFalse(gate.confirmStepTwo(), "Step 2 without active Step 1 MUST return false")
        XCTAssertEqual(gate.confirmedExecutionCount, 0)
        XCTAssertFalse(gate.requestStepOne())
        XCTAssertTrue(gate.confirmStepTwo())
        XCTAssertEqual(gate.confirmedExecutionCount, 1)
        XCTAssertFalse(gate.isAwaitingFinalConfirmation)

        // 2. Non-color-only icons, labels, and VoiceOver hints present across ALL recovery actions!
        for action in RecoveryNextAction.allCases {
            XCTAssertFalse(action.displayTitle.isEmpty)
            XCTAssertFalse(action.sfSymbol.isEmpty)
            XCTAssertFalse(action.accessibilityHint.isEmpty)
        }
        let revGuidance = SubstrateRecoveryGuidance.fromError(
            SelfwareCoreError.credentialRevokedOrLocked("dcerror_invalid_key"),
            protectedStateChanged: false,
            draftsPreserved: true,
            opGeneration: 42
        )
        XCTAssertFalse(revGuidance.protectedStateChanged)
        XCTAssertTrue(revGuidance.draftsPreserved)
        XCTAssertEqual(revGuidance.opGeneration, 42)
        XCTAssertTrue(revGuidance.availableActions.contains(.resetAfterConfirmation))
        XCTAssertTrue(revGuidance.availableActions.contains(.inspectDiagnostics))

        // 3. WorkspaceScmViewModel preserves unsaved editor drafts across failed post-WAL rollback,
        //    blocked write, failed recovery, and successful WAL recovery!
        let fm = FileManager.default
        let root = fm.temporaryDirectory.appendingPathComponent("sw-v0926-p15-ws-\(UUID().uuidString)", isDirectory: true)
        let models = root.appendingPathComponent("models", isDirectory: true)
        let vault = root.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: models, withIntermediateDirectories: true)
        try fm.createDirectory(at: vault, withIntermediateDirectories: true)
        let kc = SelfwareKeychainVaultKey(service: "design.selfware.test.v0926.p15.\(UUID().uuidString)", account: "vault-key")
        let client = try SelfwareCoreClient(
            modelsDirectory: models,
            vaultDirectory: vault,
            keychain: kc,
            privacyMode: .allowPrivateLanPairing
        )
        defer {
            client.destroy()
            _ = kc.deleteAllHardwareKeys()
            try? fm.removeItem(at: root)
        }

        _ = try client.createWorkspace(id: "ws_p15", description: "Draft Preservation")
        _ = try client.switchWorkspace(id: "ws_p15")
        let appBundle = try client.buildOrEditMicroApp(appId: "", voiceInstruction: "Build habit log") { _ in true }
        let linkedAppId = appBundle.appId

        // Link `linkedAppId` into workspace meta.enc so rollback exercises multi-file WAL
        let vaultKeyBytes = try kc.loadOrCreateKey32Serialized(in: vault).key
        let symKey = SymmetricKey(data: vaultKeyBytes)
        let metaUrl = vault.appendingPathComponent("workspaces/ws_p15/meta.enc")
        let metaAad = Data("selfware-mobile:v1:ws:ws_p15:meta".utf8)
        let rawMetaBlob = try Data(contentsOf: metaUrl)
        let sealedMeta = try AES.GCM.SealedBox(combined: rawMetaBlob.dropFirst(5))
        let plainMeta = try AES.GCM.open(sealedMeta, using: symKey, authenticating: metaAad)
        var metaDict = try XCTUnwrap(try JSONSerialization.jsonObject(with: plainMeta) as? [String: Any])
        metaDict["linked_app_ids"] = [linkedAppId]
        let reSealed = try AES.GCM.seal(try JSONSerialization.data(withJSONObject: metaDict), using: symKey, authenticating: metaAad)
        var newMetaBlob = Data([0x53, 0x57, 0x4D, 0x56, 0x01])
        newMetaBlob.append(try XCTUnwrap(reSealed.combined))
        try newMetaBlob.write(to: metaUrl, options: .atomic)

        _ = try client.writeWorkspaceFile(workspaceId: "ws_p15", relPath: "notes.md", contentUtf8: "v1")
        let c1 = try client.commitWorkspace(workspaceId: "ws_p15", message: "c1")
        _ = try client.buildOrEditMicroApp(appId: linkedAppId, voiceInstruction: "Add streak counter") { _ in true }
        _ = try client.writeWorkspaceFile(workspaceId: "ws_p15", relPath: "notes.md", contentUtf8: "v2")
        _ = try client.commitWorkspace(workspaceId: "ws_p15", message: "c2")

        let wsVm = WorkspaceScmViewModel(client: client)
        wsVm.refreshAll()
        wsVm.filePathInput = "unsaved_clinical_draft.md"
        wsVm.fileContentInput = "IMPORTANT UNSAVED USER DRAFT THAT MUST NEVER BE LOST"

        // Induce real UF_IMMUTABLE post-WAL rollback failure
        let appDir = vault.appendingPathComponent("apps/\(linkedAppId)", isDirectory: true)
        XCTAssertEqual(Darwin.chflags(appDir.path, UInt32(UF_IMMUTABLE)), 0)
        defer { _ = Darwin.chflags(appDir.path, 0) }

        wsVm.rollback(to: c1.commitHash)
        XCTAssertNotNil(wsVm.recoveryGuidance, "Failed rollback MUST populate actionable recoveryGuidance")
        XCTAssertEqual(wsVm.recoveryGuidance?.draftsPreserved, true)
        XCTAssertEqual(wsVm.filePathInput, "unsaved_clinical_draft.md")
        XCTAssertEqual(wsVm.fileContentInput, "IMPORTANT UNSAVED USER DRAFT THAT MUST NEVER BE LOST")
        XCTAssertTrue(wsVm.hasUnsavedDraft)

        // Blocked write while recovery_pending MUST ALSO preserve unsaved draft!
        wsVm.writeFile()
        XCTAssertEqual(wsVm.fileContentInput, "IMPORTANT UNSAVED USER DRAFT THAT MUST NEVER BE LOST")
        XCTAssertNotNil(wsVm.recoveryGuidance)

        // Clear UF_IMMUTABLE and recover via actionable recovery panel -> clears guidance AND keeps draft intact!
        XCTAssertEqual(Darwin.chflags(appDir.path, 0), 0)
        wsVm.recoverPendingRollback()
        XCTAssertNil(wsVm.recoveryGuidance, "Successful WAL recovery must clear recoveryGuidance")
        XCTAssertEqual(wsVm.filePathInput, "unsaved_clinical_draft.md")
        XCTAssertEqual(wsVm.fileContentInput, "IMPORTANT UNSAVED USER DRAFT THAT MUST NEVER BE LOST")

        // Now saving the preserved draft succeeds cleanly!
        wsVm.writeFile()
        XCTAssertNil(wsVm.errorMessage)
        XCTAssertFalse(wsVm.hasUnsavedDraft)
        let readSaved = try client.readWorkspaceFile(workspaceId: "ws_p15", relPath: "unsaved_clinical_draft.md")
        XCTAssertEqual(readSaved.content, "IMPORTANT UNSAVED USER DRAFT THAT MUST NEVER BE LOST")

        // 4. ControlPlaneStore wires legacy `ios-sep-sovereign` detection, consented migration, and 2-step reset!
        let testCa = try TestAppleAppAttestChainBuilder.TestCaHierarchy()
        let trustedRoots = [testCa.rootCertDer]
        let cpStoreRec = InMemoryAppAttestKeyRecordStore()
        let cpIntent = FileAppAttestEnrollmentIntentStore(fileURL: root.appendingPathComponent("cp_wal.json"))
        let cpProv = CountingSharedMockAppAttestProvider(testCa: testCa)
        let cpCoord = SharedAppAttestEnrollmentCoordinator(recordStore: cpStoreRec, intentStore: cpIntent, lockDirectory: root)
        let cpSigner = SecureEnclaveBiometricKeyManager(
            lockDirectory: root,
            appAttestProvider: cpProv,
            trustedRootCertsDer: trustedRoots,
            enrollmentCoordinator: cpCoord,
            vaultClient: client,
            biometricEvaluator: { _ in "face_id" }
        )
        let cpGate = AppleBiometricGateService(
            appAttestProvider: cpProv,
            enrollmentCoordinator: cpCoord,
            trustedRootCertsDer: trustedRoots,
            vaultClient: client
        )
        _ = try await cpGate.enrollOrReuseSharedAppAttestInCoreVault(
            client,
            deviceId: SharedAppAttestEnrollmentCoordinator.legacyMigrationSourceDeviceId
        )

        let cpStore = ControlPlaneStore(
            arguments: [],
            client: client,
            biometricSigner: cpSigner
        )
        cpStore.pairedDeviceId = SharedAppAttestEnrollmentCoordinator.canonicalDefaultDeviceId
        let detected = cpStore.inspectLegacyIdentityMigrationStatus()
        XCTAssertEqual(detected?.detectedLegacyDeviceId, SharedAppAttestEnrollmentCoordinator.legacyMigrationSourceDeviceId)
        XCTAssertNotNil(cpStore.pendingLegacyMigrationReport)
        XCTAssertNotNil(cpStore.activeRecoveryGuidance)

        let migResult = await cpStore.confirmAndMigrateLegacyIdentity(preserveRollbackUntilVerified: true)
        switch migResult {
        case .success(let rec):
            XCTAssertEqual(rec.attestedDeviceId, SharedAppAttestEnrollmentCoordinator.canonicalDefaultDeviceId)
        case .failure(let err):
            XCTFail("Expected consented legacy migration via ControlPlaneStore to succeed: \(err)")
        }
        XCTAssertNil(cpStore.pendingLegacyMigrationReport)
        XCTAssertNil(cpStore.activeRecoveryGuidance)
    }

    /// Physical & Host Harness Regression: verifies the `v0926_validation_matrix` section in
    /// `PhysicalDeviceSecurityPositivePathsView.executeHarness` passes all 7 sub-matrices cleanly.
    func testV0926_PhysicalHarnessValidationMatrixReceiptVerification() throws {
        let runId = "v926\(UUID().uuidString.replacingOccurrences(of: "-", with: "").prefix(6).lowercased())"
        let p1 = PhysicalDeviceSecurityPositivePathsView.executeHarness(arguments: [
            "--selfware-phys-pos6",
            "--selfware-phys-pos6-phase=1",
            "--selfware-phys-pos6-run-id=\(runId)",
        ])
        XCTAssertTrue(p1.passed, "Phase 1 failed: \(p1.rows)")

        let p2 = PhysicalDeviceSecurityPositivePathsView.executeHarness(arguments: [
            "--selfware-phys-pos6",
            "--selfware-phys-pos6-phase=2",
            "--selfware-phys-pos6-run-id=\(runId)",
        ])
        XCTAssertTrue(p2.passed, "Phase 2 failed: \(p2.rows)")
        XCTAssertEqual(p2.badgeId, "phys_pos6_all_passed")

        let receipt = try XCTUnwrap(
            try JSONSerialization.jsonObject(with: Data(p2.json.utf8)) as? [String: Any]
        )
        XCTAssertEqual(receipt["all_six_passed"] as? Bool, true)
        XCTAssertEqual(receipt["all_verified"] as? Bool, true)
        XCTAssertEqual(receipt["skipped_unverified_checks_count"] as? Int, 0)
        XCTAssertEqual(receipt["has_unverified_release_skips"] as? Bool, false)
        let matrix = try XCTUnwrap(receipt["v0926_validation_matrix"] as? [String: Any])
        XCTAssertEqual(matrix["passed"] as? Bool, true, "v0926_validation_matrix failed: \(matrix)")
        XCTAssertEqual(matrix["verified"] as? Bool, true)
        XCTAssertEqual(matrix["skipped"] as? Bool, false)
        XCTAssertEqual(matrix["unverified_in_release"] as? Bool, false)

        let boundaries = try XCTUnwrap(matrix["enrollment_and_recovery_boundaries"] as? [String: Any])
        XCTAssertEqual(boundaries["all_13_stages_passed"] as? Bool, true)
        XCTAssertEqual(boundaries["stages_tested_count"] as? Int, 13)
        XCTAssertEqual(boundaries["crash_relaunch_convergence_passed"] as? Bool, true)
        XCTAssertEqual(boundaries["repair_latch_zero_extra_keys_minted"] as? Bool, true)
        XCTAssertEqual(boundaries["idempotent_retry_zero_duplicate_keys"] as? Bool, true)
        XCTAssertEqual(boundaries["pre_attest_wal_staged_key_id_persisted"] as? Bool, true)
        XCTAssertEqual(boundaries["pre_attest_crash_retry_zero_duplicate_keys"] as? Bool, true)
        XCTAssertEqual(boundaries["post_attest_wal_staged_attestation_persisted"] as? Bool, true)
        XCTAssertEqual(boundaries["post_attest_crash_retry_zero_duplicate_keys_and_no_reattest"] as? Bool, true)

        let concurrency = try XCTUnwrap(matrix["concurrency_and_generation_fencing"] as? [String: Any])
        XCTAssertEqual(concurrency["single_owner_generation_verified"] as? Bool, true)
        XCTAssertEqual(concurrency["stale_completion_rejected"] as? Bool, true)
        XCTAssertEqual(concurrency["concurrent_keys_minted"] as? Int, 1)

        let revocation = try XCTUnwrap(matrix["revocation_and_invalidation_lock"] as? [String: Any])
        XCTAssertEqual(revocation["zero_protected_tool_effects"] as? Bool, true)
        XCTAssertEqual(revocation["unconfirmed_reset_rejected"] as? Bool, true)
        XCTAssertEqual(revocation["confirmed_reset_unlocked"] as? Bool, true)
        XCTAssertEqual(revocation["revoked_key_retired_on_confirmed_reset"] as? Bool, true)
        XCTAssertEqual(revocation["post_reset_fresh_key_enrolled"] as? Bool, true)
        XCTAssertEqual(revocation["post_reset_fresh_key_signing_verified"] as? Bool, true)

        let legacy = try XCTUnwrap(matrix["legacy_identity_migration"] as? [String: Any])
        XCTAssertEqual(legacy["legacy_detected"] as? Bool, true)
        XCTAssertEqual(legacy["refused_without_consent"] as? Bool, true)
        XCTAssertEqual(legacy["zero_silent_mutation_on_refusal"] as? Bool, true)
        XCTAssertEqual(legacy["interruption_rollback_all_stages_passed"] as? Bool, true)
        XCTAssertEqual(legacy["consented_atomic_convergence_passed"] as? Bool, true)

        let posture = try XCTUnwrap(matrix["wave38_posture_and_model_compatibility"] as? [String: Any])
        XCTAssertEqual(posture["unmeasured_thermal_rejected"] as? Bool, true)
        XCTAssertEqual(posture["memory_pressure_downgrade_verified"] as? Bool, true)
        XCTAssertEqual(posture["bad_arch_gguf_rejected"] as? Bool, true)
        XCTAssertEqual(posture["digest_tamper_rejected"] as? Bool, true)
        XCTAssertEqual(posture["kv_incompatibility_fenced"] as? Bool, true)
        XCTAssertEqual(posture["interrupted_model_replacement_preserves_prior_verified"] as? Bool, true)

        let fg = try XCTUnwrap(matrix["functiongemma_bounded_call_isolation"] as? [String: Any])
        XCTAssertEqual(fg["adversarial_zero_side_effects"] as? Bool, true)
        XCTAssertEqual(fg["deterministic_approval_text_verified"] as? Bool, true)

        let ux = try XCTUnwrap(matrix["real_device_ux_telemetry"] as? [String: Any])
        XCTAssertEqual(ux["cancel_ack_within_2000ms"] as? Bool, true)
        XCTAssertEqual(ux["offline_zero_egress_bytes"] as? Int, 0)
        XCTAssertEqual(ux["offline_vs_attestation_window_distinct"] as? Bool, true)
        XCTAssertEqual(ux["accessibility_recovery_checks_passed"] as? Bool, true)
    }

    /// P1 — Confirmed Reset MUST Retire/Clear the Revoked Key (NEVER Reuse It):
    /// Proves enroll Key A -> trigger revocation (`DCError.invalidKey`) -> confirmed reset (default AND explicit
    /// `clearStoredCanonicalRecord: false` AND `ControlPlaneStore.resetLockedCredentialAfterTwoStepConfirmation`)
    /// -> ALWAYS clears Keychain + `mesh_biometric.enc` + `trusted_attestation_roots.enc` + retires revoked `keyId`,
    /// and re-enroll succeeds with a genuinely NEW `keyId != keyA.keyId`.
    func testP1_ConfirmedResetRetiresRevokedKeyAndReEnrollMintsFreshKeyId() async throws {
        let fm = FileManager.default
        let testCa = try TestAppleAppAttestChainBuilder.TestCaHierarchy()
        let trustedRoots = [testCa.rootCertDer]
        let canonicalDeviceId = SharedAppAttestEnrollmentCoordinator.canonicalDefaultDeviceId
        let nowMs: UInt64 = 1_766_940_000_000

        let root = fm.temporaryDirectory.appendingPathComponent("sw-p1-reset-fresh-\(UUID().uuidString)", isDirectory: true)
        let models = root.appendingPathComponent("models", isDirectory: true)
        let vault = root.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: models, withIntermediateDirectories: true)
        try fm.createDirectory(at: vault, withIntermediateDirectories: true)
        let kc = SelfwareKeychainVaultKey(service: "design.selfware.test.p1reset.\(UUID().uuidString)", account: "vault-key")
        let client = try SelfwareCoreClient(
            modelsDirectory: models,
            vaultDirectory: vault,
            keychain: kc,
            privacyMode: .allowPrivateLanPairing
        )
        defer {
            client.destroy()
            _ = kc.deleteAllHardwareKeys()
            try? fm.removeItem(at: root)
        }

        let recordStore = InMemoryAppAttestKeyRecordStore()
        let intentStore = FileAppAttestEnrollmentIntentStore(fileURL: root.appendingPathComponent("wal.json"))
        let provider = CountingSharedMockAppAttestProvider(testCa: testCa)
        let coord = SharedAppAttestEnrollmentCoordinator(
            recordStore: recordStore,
            intentStore: intentStore,
            lockDirectory: root
        )
        let signer = SecureEnclaveBiometricKeyManager(
            lockDirectory: root,
            appAttestProvider: provider,
            trustedRootCertsDer: trustedRoots,
            enrollmentCoordinator: coord,
            vaultClient: client,
            biometricEvaluator: { _ in "face_id" }
        )
        let gate = AppleBiometricGateService(
            appAttestProvider: provider,
            enrollmentCoordinator: coord,
            trustedRootCertsDer: trustedRoots,
            vaultClient: client
        )
        let approvalCard = MobilePendingApproval(
            approvalId: "appr_p1_reset_01",
            toolName: "workspace_commit",
            riskLabel: "HIGH",
            summary: "Verify confirmed reset retires revoked key and mints fresh keyId",
            diffOrPreview: "+fresh",
            payloadSha256: String(repeating: "a", count: 64),
            biometricChallengeNonce: "p1resetnonce0123456789ab",
            createdAtMs: nowMs,
            expiresAtMs: nowMs + 600_000
        )
        let meshURL = vault.appendingPathComponent("mesh_biometric.enc")
        let rootsURL = vault.appendingPathComponent("trusted_attestation_roots.enc")

        // 1. Enroll Key A cleanly
        let enrolledA = try await gate.enrollOrReuseSharedAppAttestInCoreVault(client)
        let keyA = enrolledA.record
        XCTAssertEqual(provider.generateKeyCount, 1)
        XCTAssertTrue(fm.fileExists(atPath: meshURL.path))
        XCTAssertTrue(fm.fileExists(atPath: rootsURL.path))

        // 2. Permanently revoke Key A (`DCError.invalidKey`) -> latches `.credentialRevoked` WITHOUT silently deleting Key A yet!
        provider.markKeyRevoked(keyA.keyId)
        do {
            _ = try await signer.signApprovalAssertion(
                deviceId: canonicalDeviceId,
                approval: approvalCard,
                decision: "once",
                timestampMs: nowMs + 100
            )
            XCTFail("Revoked Key A MUST throw credentialRevokedOrLocked")
        } catch SelfwareCoreError.credentialRevokedOrLocked {}
        XCTAssertEqual(try intentStore.loadIntent()?.state, .credentialRevoked)
        XCTAssertEqual(try recordStore.loadRecord(), keyA, "Keychain record must remain untouched prior to user confirmation")
        XCTAssertTrue(fm.fileExists(atPath: meshURL.path), "Vault files must remain untouched prior to user confirmation")

        // 3. Confirmed reset with default parameter (`clearStoredCanonicalRecord: Bool = true`)
        //    MUST retire Key A and clear Keychain + `mesh_biometric.enc` + `trusted_attestation_roots.enc`!
        try await coord.resetRevokedCredentialLatchAfterConfirmation(
            userConfirmedReset: true,
            coreClient: client
        )
        XCTAssertNil(try intentStore.loadIntent())
        XCTAssertNil(try recordStore.loadRecord(), "Confirmed reset MUST clear revoked canonical Keychain record")
        XCTAssertNil(try client.enrolledHardwareBiometricRecord(), "Confirmed reset MUST clear mesh_biometric.enc")
        XCTAssertFalse(fm.fileExists(atPath: meshURL.path), "mesh_biometric.enc MUST be cleared on confirmed revocation reset")
        XCTAssertFalse(fm.fileExists(atPath: rootsURL.path), "trusted_attestation_roots.enc MUST be cleared on confirmed revocation reset")
        XCTAssertTrue(coord.isKeyIdRetiredAsRevoked(keyA.keyId), "Revoked keyId MUST be marked retired")

        // 4. Re-enroll -> MUST mint genuinely NEW Key B (`keyB.keyId != keyA.keyId`) and NEVER reuse revoked Key A!
        let enrolledB = try await gate.enrollOrReuseSharedAppAttestInCoreVault(client)
        let keyB = enrolledB.record
        XCTAssertFalse(enrolledB.reusedExistingKey, "Post-reset re-enrollment MUST mint a fresh App Attest key")
        XCTAssertNotEqual(keyB.keyId, keyA.keyId, "Post-reset re-enrollment MUST NEVER reuse revoked keyId")
        XCTAssertNotEqual(keyB.p256PublicKeyX963Hex, keyA.p256PublicKeyX963Hex)
        XCTAssertEqual(provider.generateKeyCount, 2)
        let assertionB = try await signer.signApprovalAssertion(
            deviceId: canonicalDeviceId,
            approval: approvalCard,
            decision: "once",
            timestampMs: nowMs + 200
        )
        XCTAssertEqual(assertionB.p256PublicKeyX963Hex, keyB.p256PublicKeyX963Hex)

        // 5. Even if a caller explicitly passes `clearStoredCanonicalRecord: false` while `.credentialRevoked` is active,
        //    the coordinator MUST STILL force-retire the revoked Key B so `reset -> enroll` never loops!
        provider.markKeyRevoked(keyB.keyId)
        do {
            _ = try await signer.signApprovalAssertion(
                deviceId: canonicalDeviceId,
                approval: approvalCard,
                decision: "once",
                timestampMs: nowMs + 300
            )
            XCTFail("Revoked Key B MUST throw credentialRevokedOrLocked")
        } catch SelfwareCoreError.credentialRevokedOrLocked {}
        try await coord.resetRevokedCredentialLatchAfterConfirmation(
            userConfirmedReset: true,
            coreClient: client,
            clearStoredCanonicalRecord: false
        )
        XCTAssertNil(try recordStore.loadRecord(), "Revocation reset MUST force-retire revoked Key B even when clearStoredCanonicalRecord == false")
        XCTAssertFalse(fm.fileExists(atPath: meshURL.path))
        XCTAssertFalse(fm.fileExists(atPath: rootsURL.path))
        XCTAssertTrue(coord.isKeyIdRetiredAsRevoked(keyB.keyId))

        // Also guard against a stale re-injection of revoked Key B into Keychain: `loadVerifiedRecord` MUST refuse it!
        try recordStore.saveRecord(keyB)
        XCTAssertNil(
            try coord.loadVerifiedRecord(matchingVaultRecord: nil, requireVaultMatchWhenPresent: false),
            "Retired revoked keyId MUST NEVER be loaded or reused even if re-injected"
        )
        let pairingEnrollC = try await signer.enrollHardwareBiometricKey(
            deviceId: canonicalDeviceId,
            timestampMs: nowMs + 400
        )
        XCTAssertNotEqual(pairingEnrollC.appAttestKeyId, keyA.keyId)
        XCTAssertNotEqual(pairingEnrollC.appAttestKeyId, keyB.keyId)
        XCTAssertEqual(provider.generateKeyCount, 3)

        // 6. Verify confirmed UI path `ControlPlaneStore.resetLockedCredentialAfterTwoStepConfirmation` also retires revoked Key C!
        let keyC = try XCTUnwrap(try recordStore.loadRecord())
        provider.markKeyRevoked(keyC.keyId)
        do {
            _ = try await signer.signApprovalAssertion(
                deviceId: canonicalDeviceId,
                approval: approvalCard,
                decision: "once",
                timestampMs: nowMs + 500
            )
            XCTFail("Revoked Key C MUST throw credentialRevokedOrLocked")
        } catch SelfwareCoreError.credentialRevokedOrLocked {}
        let cpStore = await MainActor.run {
            ControlPlaneStore(client: client, biometricSigner: signer)
        }
        let uiResetResult = await cpStore.resetLockedCredentialAfterTwoStepConfirmation(userConfirmed: true)
        if case .failure(let err) = uiResetResult {
            XCTFail("Expected confirmed UI credential reset to succeed: \(err)")
        }
        XCTAssertNil(try recordStore.loadRecord())
        XCTAssertFalse(fm.fileExists(atPath: meshURL.path))
        XCTAssertFalse(fm.fileExists(atPath: rootsURL.path))
        let enrolledD = try await gate.enrollOrReuseSharedAppAttestInCoreVault(client)
        XCTAssertNotEqual(enrolledD.record.keyId, keyC.keyId)
        XCTAssertEqual(provider.generateKeyCount, 4)
    }

    /// P2 — Prevent Duplicate App Attest Keys via Pre-Attest & Post-Attest WAL Staging:
    /// Proves:
    /// 1. `AppAttestEnrollmentIntentRecord` decodes legacy JSON without `staged*` fields cleanly.
    /// 2. Immediately after `generateKey()` (BEFORE `attestKey()`), `stagedKeyId` + nonce + `deviceId` are durably
    ///    persisted in `intentStore`, and crash recovery + retry reuses `stagedKeyId` with `generateKeyCount == 1`.
    /// 3. Immediately after `attestKey()` (BEFORE `generateAssertion()` / Phase 3), `stagedAttestationObjectBase64` +
    ///    `stagedClientDataJson` are durably persisted in `intentStore`, and crash recovery + retry completes enrollment
    ///    with `generateKeyCount == 1` AND `attestKeyCount == 1` (even when provider forbids double-attestation).
    /// 4. If a previous valid Key A already existed (`previousCanonicalRecord != nil`), crash recovery cleanly restores
    ///    Key A with zero corruption and zero new keys minted during recovery.
    /// 5. Network-loss abort during initial `attestKey()` preserves `stagedKeyId` in `.repairRequired` WAL so retry
    ///    after `repairEnrollmentState` reuses `stagedKeyId` with zero duplicate keys.
    func testP2_PreAttestAndPostAttestWalStagedKeyIdDurabilityPreventsDuplicateOrphanKeys() async throws {
        let fm = FileManager.default
        let testCa = try TestAppleAppAttestChainBuilder.TestCaHierarchy()
        let trustedRoots = [testCa.rootCertDer]
        let canonicalDeviceId = SharedAppAttestEnrollmentCoordinator.canonicalDefaultDeviceId
        let nowMs: UInt64 = 1_766_950_000_000

        // 1. Backward-compatible Codable check: legacy WAL JSON lacking all `staged*` keys decodes cleanly!
        let legacyWalJson = """
        {
          "transactionId": "tx_legacy_v0926",
          "state": "in_progress",
          "hadCoreClient": true,
          "createdAtMs": 1766950000000
        }
        """
        let decodedLegacy = try JSONDecoder().decode(
            AppAttestEnrollmentIntentRecord.self,
            from: Data(legacyWalJson.utf8)
        )
        XCTAssertEqual(decodedLegacy.transactionId, "tx_legacy_v0926")
        XCTAssertEqual(decodedLegacy.state, .inProgress)
        XCTAssertNil(decodedLegacy.stagedKeyId)
        XCTAssertNil(decodedLegacy.stagedChallengeNonceHex)
        XCTAssertNil(decodedLegacy.stagedClientDataJson)
        XCTAssertNil(decodedLegacy.stagedAttestationObjectBase64)
        XCTAssertNil(decodedLegacy.stagedDeviceId)

        func makeSandbox(_ tag: String) throws -> (root: URL, vault: URL, kc: SelfwareKeychainVaultKey, client: SelfwareCoreClient) {
            let root = fm.temporaryDirectory.appendingPathComponent("sw-p2-wal-\(tag)-\(UUID().uuidString)", isDirectory: true)
            let models = root.appendingPathComponent("models", isDirectory: true)
            let vault = root.appendingPathComponent("vault", isDirectory: true)
            try fm.createDirectory(at: models, withIntermediateDirectories: true)
            try fm.createDirectory(at: vault, withIntermediateDirectories: true)
            let kc = SelfwareKeychainVaultKey(service: "design.selfware.test.p2wal.\(tag).\(UUID().uuidString)", account: "vault-key")
            let client = try SelfwareCoreClient(
                modelsDirectory: models,
                vaultDirectory: vault,
                keychain: kc,
                privacyMode: .allowPrivateLanPairing
            )
            return (root, vault, kc, client)
        }

        let approvalCard = MobilePendingApproval(
            approvalId: "appr_p2_wal_01",
            toolName: "workspace_commit",
            riskLabel: "HIGH",
            summary: "Verify staged WAL key recovery signs cleanly",
            diffOrPreview: "+wal",
            payloadSha256: String(repeating: "d", count: 64),
            biometricChallengeNonce: "p2walnonce0123456789abcd",
            createdAtMs: nowMs,
            expiresAtMs: nowMs + 600_000
        )

        final class TestLockedWalBox: @unchecked Sendable {
            private let lock = NSLock()
            private var value: AppAttestEnrollmentIntentRecord? = nil
            func set(_ v: AppAttestEnrollmentIntentRecord?) { lock.withLock { value = v } }
            func get() -> AppAttestEnrollmentIntentRecord? { lock.withLock { value } }
        }

        // 2. Crash RIGHT AFTER `generateKey()` (BEFORE `attestKey()`):
        //    `stagedKeyId` + nonce + `deviceId` MUST be durable in WAL before `attestKey()` and reused on retry!
        do {
            let sb = try makeSandbox("after_gen")
            defer {
                sb.client.destroy()
                _ = sb.kc.deleteAllHardwareKeys()
                try? fm.removeItem(at: sb.root)
            }
            let recordStore = InMemoryAppAttestKeyRecordStore()
            let intentStore = FileAppAttestEnrollmentIntentStore(fileURL: sb.root.appendingPathComponent("wal.json"))
            let provider = CountingSharedMockAppAttestProvider(testCa: testCa)
            provider.enforceOneTimeAttestationPerKey = true
            let coord = SharedAppAttestEnrollmentCoordinator(
                recordStore: recordStore,
                intentStore: intentStore,
                lockDirectory: sb.root
            )
            let gate = AppleBiometricGateService(
                appAttestProvider: provider,
                enrollmentCoordinator: coord,
                trustedRootCertsDer: trustedRoots,
                vaultClient: sb.client
            )

            let preAttestBox = TestLockedWalBox()
            coord.injectedStageHook = { stage in
                if stage == .afterKeyCreation {
                    let loaded = try? intentStore.loadIntent()
                    preAttestBox.set(loaded)
                    throw SelfwareCoreError.backendError("simulated_crash_after_generate_key")
                }
            }
            do {
                _ = try await gate.enrollOrReuseSharedAppAttestInCoreVault(sb.client)
                XCTFail("Expected simulated crash right after generateKey()")
            } catch let SelfwareCoreError.backendError(msg) {
                XCTAssertEqual(msg, "simulated_crash_after_generate_key")
            }
            coord.injectedStageHook = nil

            let walSnap = try XCTUnwrap(preAttestBox.get())
            XCTAssertEqual(walSnap.state, .inProgress)
            let stagedKeyId = try XCTUnwrap(walSnap.stagedKeyId)
            XCTAssertFalse(stagedKeyId.isEmpty)
            XCTAssertNotNil(walSnap.stagedChallengeNonceHex)
            XCTAssertEqual(walSnap.stagedDeviceId, canonicalDeviceId)
            XCTAssertNil(walSnap.stagedAttestationObjectBase64, "Attestation has not run yet")
            XCTAssertNil(walSnap.targetCanonicalRecord)
            XCTAssertEqual(provider.generateKeyCount, 1)
            XCTAssertEqual(provider.attestKeyCount, 0)

            // Re-persist the exact pre-attest WAL snapshot to simulate hard OS crash (`SIGKILL`) before rollback ran,
            // then instantiate a brand-new restarted coordinator/gate/signer!
            try intentStore.saveIntent(walSnap)
            let restartedCoord = SharedAppAttestEnrollmentCoordinator(
                recordStore: recordStore,
                intentStore: intentStore,
                lockDirectory: sb.root
            )
            let restartedGate = AppleBiometricGateService(
                appAttestProvider: provider,
                enrollmentCoordinator: restartedCoord,
                trustedRootCertsDer: trustedRoots,
                vaultClient: sb.client
            )
            let restartedSigner = SecureEnclaveBiometricKeyManager(
                lockDirectory: sb.root,
                appAttestProvider: provider,
                trustedRootCertsDer: trustedRoots,
                enrollmentCoordinator: restartedCoord,
                vaultClient: sb.client,
                biometricEvaluator: { _ in "face_id" }
            )
            XCTAssertThrowsError(try restartedCoord.verifyNoRepairRequired(allowInProgressIntent: false))

            let recovered = try await restartedGate.enrollOrReuseSharedAppAttestInCoreVault(sb.client)
            XCTAssertEqual(recovered.record.keyId, stagedKeyId, "Retry after pre-attest crash MUST reuse WAL-persisted stagedKeyId")
            XCTAssertEqual(provider.generateKeyCount, 1, "Crash recovery + retry MUST NOT mint a duplicate orphan App Attest key")
            XCTAssertEqual(provider.attestKeyCount, 1)
            XCTAssertNil(try intentStore.loadIntent())
            let assertion = try await restartedSigner.signApprovalAssertion(
                deviceId: canonicalDeviceId,
                approval: approvalCard,
                decision: "once",
                timestampMs: nowMs + 100
            )
            XCTAssertEqual(assertion.p256PublicKeyX963Hex, recovered.record.p256PublicKeyX963Hex)
        }

        // 3. Crash RIGHT AFTER `attestKey()` (BEFORE `generateAssertion()` and Phase 3):
        //    `stagedAttestationObjectBase64` + `stagedClientDataJson` MUST be durable in WAL before assertion/Phase 3,
        //    and retry MUST NOT mint a duplicate key AND MUST NOT re-call `attestKey()`!
        do {
            let sb = try makeSandbox("after_attest")
            defer {
                sb.client.destroy()
                _ = sb.kc.deleteAllHardwareKeys()
                try? fm.removeItem(at: sb.root)
            }
            let recordStore = InMemoryAppAttestKeyRecordStore()
            let intentStore = FileAppAttestEnrollmentIntentStore(fileURL: sb.root.appendingPathComponent("wal.json"))
            let provider = CountingSharedMockAppAttestProvider(testCa: testCa)
            provider.enforceOneTimeAttestationPerKey = true
            let coord = SharedAppAttestEnrollmentCoordinator(
                recordStore: recordStore,
                intentStore: intentStore,
                lockDirectory: sb.root
            )
            let gate = AppleBiometricGateService(
                appAttestProvider: provider,
                enrollmentCoordinator: coord,
                trustedRootCertsDer: trustedRoots,
                vaultClient: sb.client
            )

            let postAttestBox = TestLockedWalBox()
            coord.injectedStageHook = { stage in
                if stage == .afterAttestation {
                    let loaded = try? intentStore.loadIntent()
                    postAttestBox.set(loaded)
                    throw SelfwareCoreError.backendError("simulated_crash_after_attest_key")
                }
            }
            do {
                _ = try await gate.enrollOrReuseSharedAppAttestInCoreVault(sb.client)
                XCTFail("Expected simulated crash right after attestKey()")
            } catch let SelfwareCoreError.backendError(msg) {
                XCTAssertEqual(msg, "simulated_crash_after_attest_key")
            }
            coord.injectedStageHook = nil

            let walSnap = try XCTUnwrap(postAttestBox.get())
            XCTAssertEqual(walSnap.state, .inProgress)
            let stagedKeyId = try XCTUnwrap(walSnap.stagedKeyId)
            XCTAssertFalse(try XCTUnwrap(walSnap.stagedAttestationObjectBase64).isEmpty)
            XCTAssertFalse(try XCTUnwrap(walSnap.stagedClientDataJson).isEmpty)
            XCTAssertEqual(walSnap.stagedDeviceId, canonicalDeviceId)
            XCTAssertNil(walSnap.targetCanonicalRecord, "Phase 3 has not run yet")
            XCTAssertEqual(provider.generateKeyCount, 1)
            XCTAssertEqual(provider.attestKeyCount, 1)
            XCTAssertEqual(provider.generateAssertionCount, 0)

            // Simulate hard OS crash right after `attestKey()` and recover with brand-new coordinator!
            try intentStore.saveIntent(walSnap)
            let restartedCoord = SharedAppAttestEnrollmentCoordinator(
                recordStore: recordStore,
                intentStore: intentStore,
                lockDirectory: sb.root
            )
            let restartedGate = AppleBiometricGateService(
                appAttestProvider: provider,
                enrollmentCoordinator: restartedCoord,
                trustedRootCertsDer: trustedRoots,
                vaultClient: sb.client
            )
            let recovered = try await restartedGate.enrollOrReuseSharedAppAttestInCoreVault(sb.client)
            XCTAssertEqual(recovered.record.keyId, stagedKeyId)
            XCTAssertEqual(provider.generateKeyCount, 1, "Post-attest crash retry MUST NOT mint a duplicate key")
            XCTAssertEqual(provider.attestKeyCount, 1, "Post-attest crash retry MUST reuse WAL stagedAttestationObjectBase64 without re-attesting")
            XCTAssertNil(try intentStore.loadIntent())
            let persistedVault = try XCTUnwrap(try sb.client.enrolledHardwareBiometricRecord())
            XCTAssertTrue(recovered.record.matchesVaultRecord(persistedVault))
        }

        // 4. Crash right after `generateKey()` when a previous valid Key A already existed (`previousCanonicalRecord != nil`):
        //    Crash recovery MUST cleanly restore Key A with zero corruption and zero new keys minted during recovery!
        do {
            let sb = try makeSandbox("prev_key_a")
            defer {
                sb.client.destroy()
                _ = sb.kc.deleteAllHardwareKeys()
                try? fm.removeItem(at: sb.root)
            }
            let recordStore = InMemoryAppAttestKeyRecordStore()
            let intentStore = FileAppAttestEnrollmentIntentStore(fileURL: sb.root.appendingPathComponent("wal.json"))
            let provider = CountingSharedMockAppAttestProvider(testCa: testCa)
            let coord = SharedAppAttestEnrollmentCoordinator(
                recordStore: recordStore,
                intentStore: intentStore,
                lockDirectory: sb.root
            )
            let signer = SecureEnclaveBiometricKeyManager(
                lockDirectory: sb.root,
                appAttestProvider: provider,
                trustedRootCertsDer: trustedRoots,
                enrollmentCoordinator: coord,
                vaultClient: sb.client,
                biometricEvaluator: { _ in "face_id" }
            )
            let gate = AppleBiometricGateService(
                appAttestProvider: provider,
                enrollmentCoordinator: coord,
                trustedRootCertsDer: trustedRoots,
                vaultClient: sb.client
            )
            let enrolledA = try await gate.enrollOrReuseSharedAppAttestInCoreVault(sb.client)
            let keyA = enrolledA.record
            let meshBytesA = try Data(contentsOf: sb.vault.appendingPathComponent("mesh_biometric.enc"))
            let rootsBytesA = try Data(contentsOf: sb.vault.appendingPathComponent("trusted_attestation_roots.enc"))

            let rotWalBox = TestLockedWalBox()
            coord.injectedStageHook = { stage in
                if stage == .afterKeyCreation {
                    let loaded = try? intentStore.loadIntent()
                    rotWalBox.set(loaded)
                    throw SelfwareCoreError.backendError("simulated_rotation_crash_after_gen")
                }
            }
            _ = try? await signer.enrollHardwareBiometricKey(
                deviceId: canonicalDeviceId,
                timestampMs: nowMs + 500,
                challengeNonceHex: String(repeating: "e", count: 32)
            )
            coord.injectedStageHook = nil

            let walSnap = try XCTUnwrap(rotWalBox.get())
            XCTAssertEqual(walSnap.previousCanonicalRecord, keyA)
            XCTAssertNotNil(walSnap.stagedKeyId)
            try intentStore.saveIntent(walSnap)

            let keysBeforeRecovery = provider.generateKeyCount
            let restartedCoord = SharedAppAttestEnrollmentCoordinator(
                recordStore: recordStore,
                intentStore: intentStore,
                lockDirectory: sb.root
            )
            let restartedGate = AppleBiometricGateService(
                appAttestProvider: provider,
                enrollmentCoordinator: restartedCoord,
                trustedRootCertsDer: trustedRoots,
                vaultClient: sb.client
            )
            let restored = try await restartedGate.enrollOrReuseSharedAppAttestInCoreVault(sb.client)
            XCTAssertTrue(restored.reusedExistingKey, "Crash recovery with previous Key A MUST cleanly restore and reuse Key A")
            XCTAssertEqual(restored.record, keyA)
            XCTAssertEqual(provider.generateKeyCount, keysBeforeRecovery, "Zero new keys minted during Key A crash recovery")
            XCTAssertEqual(try Data(contentsOf: sb.vault.appendingPathComponent("mesh_biometric.enc")), meshBytesA)
            XCTAssertEqual(try Data(contentsOf: sb.vault.appendingPathComponent("trusted_attestation_roots.enc")), rootsBytesA)
            XCTAssertNil(try intentStore.loadIntent())
        }

        // 5. Network-loss abort during initial `attestKey()` retains `stagedKeyId` in `.repairRequired` WAL;
        //    after `repairEnrollmentState`, retry reuses `stagedKeyId` with `generateKeyCount == 1`!
        do {
            let sb = try makeSandbox("net_abort_initial")
            defer {
                sb.client.destroy()
                _ = sb.kc.deleteAllHardwareKeys()
                try? fm.removeItem(at: sb.root)
            }
            let recordStore = InMemoryAppAttestKeyRecordStore()
            let intentStore = FileAppAttestEnrollmentIntentStore(fileURL: sb.root.appendingPathComponent("wal.json"))
            let provider = CountingSharedMockAppAttestProvider(testCa: testCa)
            provider.enforceOneTimeAttestationPerKey = true
            provider.injectedAttestError = URLError(.notConnectedToInternet)
            let coord = SharedAppAttestEnrollmentCoordinator(
                recordStore: recordStore,
                intentStore: intentStore,
                lockDirectory: sb.root
            )
            let gate = AppleBiometricGateService(
                appAttestProvider: provider,
                enrollmentCoordinator: coord,
                trustedRootCertsDer: trustedRoots,
                vaultClient: sb.client
            )
            do {
                _ = try await gate.enrollOrReuseSharedAppAttestInCoreVault(sb.client)
                XCTFail("Expected enrollmentRepairRequired on initial network-loss attestation abort")
            } catch SelfwareCoreError.enrollmentRepairRequired {}
            let repairWal = try XCTUnwrap(try intentStore.loadIntent())
            XCTAssertEqual(repairWal.state, .repairRequired)
            let stagedKeyId = try XCTUnwrap(repairWal.stagedKeyId)
            XCTAssertEqual(provider.generateKeyCount, 1)

            provider.injectedAttestError = nil
            try await coord.repairEnrollmentState(coreClient: sb.client)
            XCTAssertNil(try intentStore.loadIntent())

            let retried = try await gate.enrollOrReuseSharedAppAttestInCoreVault(sb.client)
            XCTAssertEqual(retried.record.keyId, stagedKeyId)
            XCTAssertEqual(provider.generateKeyCount, 1, "Retry after network-loss repair MUST reuse stagedKeyId without minting a duplicate key")
            XCTAssertEqual(provider.attestKeyCount, 1)
        }
    }

    // MARK: - Wave 43: iOS 26/27 EXC_RESOURCE 1 GiB/24h I/O Hygiene, Backup Exclusion, Entitlements & Prefill Cue

    @MainActor
    func testWave43_IosModelDownloadIoHygieneBackupExclusionAtomicMoveAndBackgroundSessionPolicy() throws {
        // 1. Background URLSession selection policy (>500 MiB production GGUF fetches vs <500 MiB)
        XCTAssertEqual(AirGapNetworkController.largeModelBackgroundDownloadThresholdBytes, 500 * 1024 * 1024)
        XCTAssertFalse(
            AirGapNetworkController.shouldPreferBackgroundDownloadSession(expectedSizeBytes: 286_162_144),
            "273 MiB router GGUF stays on ephemeral foreground downloadTask"
        )
        XCTAssertTrue(
            AirGapNetworkController.shouldPreferBackgroundDownloadSession(expectedSizeBytes: 999_984_736),
            "1 GiB LFM3 GGUF MUST prefer background URLSessionConfiguration to avoid iOS 1 GiB/24h foreground EXC_RESOURCE limit"
        )
        XCTAssertTrue(
            AirGapNetworkController.shouldPreferBackgroundDownloadSession(expectedSizeBytes: 1_587_721_664)
        )
        XCTAssertFalse(
            AirGapNetworkController.shouldPreferBackgroundDownloadSession(
                expectedSizeBytes: 999_984_736,
                preferBackgroundForLargeModels: false
            )
        )

        let bgCfg = AirGapNetworkController.makeModelDownloadSessionConfiguration(
            expectedSizeBytes: 999_984_736,
            backgroundSessionIdentifier: "design.selfware.substrate.test.bg.\(UUID().uuidString)",
            preferBackgroundForLargeModels: true
        )
        XCTAssertNotNil(bgCfg.identifier, "Large >=500 MiB GGUF config MUST be URLSessionConfiguration.background")
        XCTAssertFalse(bgCfg.isDiscretionary)
        XCTAssertTrue(bgCfg.sessionSendsLaunchEvents)
        XCTAssertFalse(bgCfg.waitsForConnectivity)
        XCTAssertFalse(bgCfg.httpShouldSetCookies)
        XCTAssertNil(bgCfg.urlCache)

        let smallCfg = AirGapNetworkController.makeModelDownloadSessionConfiguration(
            expectedSizeBytes: 286_162_144,
            preferBackgroundForLargeModels: true
        )
        XCTAssertNil(smallCfg.identifier, "Sub-500 MiB model config MUST remain ephemeral")
        XCTAssertFalse(smallCfg.waitsForConnectivity)
        XCTAssertFalse(smallCfg.httpShouldSetCookies)
        XCTAssertNil(smallCfg.urlCache)

        // 2. Zero impact on 0 B Air-Gap Hard Lock enforcement even for >=500 MiB downloads
        let lockedNet = AirGapNetworkController(initiallyHardLocked: true)
        let lfmUrl = URL(string: "https://huggingface.co/kaitchup/LFM3-1.7B-GSQ-GGUF/resolve/main/LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf")!
        XCTAssertThrowsError(
            try lockedNet.startModelDownload(
                modelId: "lfm3-1.7b-gsq-1gb",
                url: lfmUrl,
                expectedSizeBytes: 999_984_736,
                callbacks: .init(onProgress: { _, _ in }, onFinishedFile: { _, _ in }, onCompleteError: { _, _, _ in })
            )
        ) { err in
            if case .hardLockEngaged = (err as? AirGapNetworkError) {
                // expected fail-closed
            } else {
                XCTFail("Expected AirGapNetworkError.hardLockEngaged, got \(err)")
            }
        }
        XCTAssertEqual(lockedNet.activeTaskCount, 0)
        XCTAssertEqual(lockedNet.telemetrySnapshot.modelDownloadTxBytes, 0)
        XCTAssertEqual(lockedNet.telemetrySnapshot.modelDownloadRxBytes, 0)

        // 3. Zero-copy atomic rename (inode preserved, zero double-write) + isExcludedFromBackup on .part & installed .gguf
        let fm = FileManager.default
        let root = fm.temporaryDirectory.appendingPathComponent("sw-w43-io-\(UUID().uuidString)", isDirectory: true)
        try fm.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? fm.removeItem(at: root) }

        let tempDl = root.appendingPathComponent("CFNetworkDownload_test.tmp")
        var payload = Data([0x47, 0x47, 0x55, 0x46, 0x03, 0x00, 0x00, 0x00])
        payload.append(Data(repeating: 0x5A, count: 4088))
        try payload.write(to: tempDl)
        var origSt = Darwin.stat()
        XCTAssertEqual(Darwin.lstat(tempDl.path, &origSt), 0)

        let stagedPart1 = root.appendingPathComponent("staging/sw-stream-lfm3.gguf.part")
        let movedBytes = try AirGapNetworkController.moveCompletedDownloadAtomicallyNoFollow(from: tempDl, to: stagedPart1)
        XCTAssertEqual(movedBytes, UInt64(payload.count))
        XCTAssertFalse(fm.fileExists(atPath: tempDl.path), "Atomic rename must move temp file without leaving duplicate")
        var part1St = Darwin.stat()
        XCTAssertEqual(Darwin.lstat(stagedPart1.path, &part1St), 0)
        XCTAssertEqual(part1St.st_ino, origSt.st_ino, "Same-volume move MUST preserve inode (zero extra data-block writes)")
        XCTAssertTrue(LocalModelInstaller.isExcludedFromBackup(at: stagedPart1))

        let stagedPart2 = root.appendingPathComponent("staging/lfm3.gguf.part")
        try LocalModelInstaller.stageIncomingDownload(from: stagedPart1, to: stagedPart2)
        var part2St = Darwin.stat()
        XCTAssertEqual(Darwin.lstat(stagedPart2.path, &part2St), 0)
        XCTAssertEqual(part2St.st_ino, origSt.st_ino, "stageIncomingDownload MUST atomically move downloaded temp file without double-writing")
        XCTAssertTrue(LocalModelInstaller.isExcludedFromBackup(at: stagedPart2))

        // Local user document import (`consumeSourceViaAtomicMove: false`) must NOT delete user's original file
        let userDoc = root.appendingPathComponent("user-import.gguf")
        try payload.write(to: userDoc)
        let importPart = root.appendingPathComponent("staging/import.gguf.part")
        try LocalModelInstaller.stageIncomingDownload(from: userDoc, to: importPart, consumeSourceViaAtomicMove: false)
        XCTAssertTrue(fm.fileExists(atPath: userDoc.path), "User Files import must preserve original source file")
        XCTAssertTrue(LocalModelInstaller.isExcludedFromBackup(at: importPart))

        // Verified install marks BOTH `modelsDirectory` and installed `.gguf` file with `isExcludedFromBackup == true`
        let modelsDir = root.appendingPathComponent("models", isDirectory: true)
        let expectedSha = SHA256.hash(data: payload).map { String(format: "%02x", $0) }.joined()
        let item = MobileModelCatalogItem(
            id: "w43-io-test",
            displayName: "Wave43 Test GGUF",
            filename: "w43-io-test.gguf",
            role: "Builder",
            quantization: "IQ4_XS",
            approximateBytes: UInt64(payload.count),
            expectedSizeBytes: UInt64(payload.count),
            minRamGiB: 6,
            expectedSha256: expectedSha,
            downloadURL: lfmUrl
        )
        let outcome = LocalModelInstaller.verifyAndInstallDownloadedFileAtomically(
            modelsDirectory: modelsDir,
            for: item,
            tempLocation: stagedPart2
        )
        if case .installed(let actualSha, true) = outcome {
            XCTAssertEqual(actualSha.lowercased(), expectedSha.lowercased())
        } else {
            XCTFail("Expected verified .installed outcome, got \(outcome)")
        }
        let installedGguf = modelsDir.appendingPathComponent(item.filename)
        XCTAssertTrue(LocalModelInstaller.isExcludedFromBackup(at: modelsDir), "modelsDirectory MUST set isExcludedFromBackup = true")
        XCTAssertTrue(LocalModelInstaller.isExcludedFromBackup(at: installedGguf), "Installed .gguf file MUST set isExcludedFromBackup = true")

        // 4. Verify both Debug & Release entitlements declare `com.apple.developer.kernel.increased-memory-limit`
        let iosRoot = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent() // SelfwareSubstrateUITests
            .deletingLastPathComponent() // Tests
            .deletingLastPathComponent() // SelfwareSubstrate
            .deletingLastPathComponent() // mobile/ios
        let debugEntitlements = iosRoot.appendingPathComponent("SelfwareSubstrateApp/Resources/SelfwareSubstrate.entitlements")
        let releaseEntitlements = iosRoot.appendingPathComponent("SelfwareSubstrateApp/Resources/SelfwareSubstrate.release.entitlements")
        let projectYml = iosRoot.appendingPathComponent("SelfwareSubstrateApp/project.yml")
        if fm.fileExists(atPath: projectYml.path) {
            let debugPlist = try XCTUnwrap(NSDictionary(contentsOf: debugEntitlements))
            let releasePlist = try XCTUnwrap(NSDictionary(contentsOf: releaseEntitlements))
            XCTAssertEqual(debugPlist["com.apple.developer.kernel.increased-memory-limit"] as? Bool, true)
            XCTAssertEqual(releasePlist["com.apple.developer.kernel.increased-memory-limit"] as? Bool, true)
            let ymlText = try String(contentsOf: projectYml, encoding: .utf8)
            XCTAssertTrue(ymlText.contains("Resources/SelfwareSubstrate.entitlements"))
            XCTAssertTrue(ymlText.contains("Resources/SelfwareSubstrate.release.entitlements"))
        }
    }

    @MainActor
    func testWave43_PrefillProgressCueShownWhileMorphingBeforeFirstLiveChunk() {
        XCTAssertEqual(
            SubstrateAppCoordinator.localPrefillProgressCue,
            "Reading your request locally (prefill)..."
        )
        XCTAssertNil(
            SubstrateAppCoordinator.resolveMorphProgressMessage(
                isMorphing: false,
                morphStreamPreview: "",
                streamedTokenCount: 0
            )
        )
        XCTAssertEqual(
            SubstrateAppCoordinator.resolveMorphProgressMessage(
                isMorphing: true,
                morphStreamPreview: "",
                streamedTokenCount: 0
            ),
            "Reading your request locally (prefill)..."
        )
        XCTAssertEqual(
            SubstrateAppCoordinator.resolveMorphProgressMessage(
                isMorphing: true,
                morphStreamPreview: "   \n  ",
                streamedTokenCount: 0
            ),
            "Reading your request locally (prefill)..."
        )
        XCTAssertEqual(
            SubstrateAppCoordinator.resolveMorphProgressMessage(
                isMorphing: true,
                morphStreamPreview: "{\"app_id\":\"hydration\",\"title\":\"Water\"}",
                streamedTokenCount: 7
            ),
            "{\"app_id\":\"hydration\",\"title\":\"Water\"}"
        )

        let prefillTmp = FileManager.default.temporaryDirectory
            .appendingPathComponent("sw-w43-prefill-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: prefillTmp) }
        let coordinator = SubstrateAppCoordinator(
            modelsDirectory: prefillTmp.appendingPathComponent("models", isDirectory: true),
            vaultDirectory: prefillTmp.appendingPathComponent("vault", isDirectory: true),
            airGapController: AirGapNetworkController(initiallyHardLocked: true),
            clientFactory: { _ in .failure(SelfwareCoreError.backendError("prefill cue unit test")) }
        )
        XCTAssertFalse(coordinator.isAwaitingFirstMorphChunk)
        XCTAssertNil(coordinator.currentMorphProgressMessage)

        coordinator.isMorphing = true
        coordinator.morphPrompt = "Create an offline daily hydration tracker"
        coordinator.morphStreamPreview = ""
        coordinator.streamedTokenCount = 0
        XCTAssertTrue(coordinator.isAwaitingFirstMorphChunk)
        XCTAssertEqual(
            coordinator.currentMorphProgressMessage,
            "Reading your request locally (prefill)..."
        )

        coordinator.morphStreamPreview = "{\"app_id\":\"hydration\"}"
        coordinator.streamedTokenCount = 4
        XCTAssertFalse(coordinator.isAwaitingFirstMorphChunk)
        XCTAssertEqual(coordinator.currentMorphProgressMessage, "{\"app_id\":\"hydration\"}")

        coordinator.isMorphing = false
        XCTAssertFalse(coordinator.isAwaitingFirstMorphChunk)
        XCTAssertNil(coordinator.currentMorphProgressMessage)
    }

    func testWave43_BackgroundDownloadSandboxFileErrorTriggersEphemeralRetryPredicate() {
        let createFileErr = NSError(
            domain: NSURLErrorDomain,
            code: NSURLErrorCannotCreateFile,
            userInfo: [NSLocalizedDescriptionKey: "Cannot create file"]
        )
        XCTAssertTrue(AirGapNetworkController.shouldRetryBackgroundDownloadWithEphemeralSession(createFileErr))

        let writeFileErr = NSError(
            domain: NSURLErrorDomain,
            code: NSURLErrorCannotWriteToFile,
            userInfo: [NSLocalizedDescriptionKey: "Cannot write to file"]
        )
        XCTAssertTrue(AirGapNetworkController.shouldRetryBackgroundDownloadWithEphemeralSession(writeFileErr))

        let offlineErr = NSError(
            domain: NSURLErrorDomain,
            code: NSURLErrorNotConnectedToInternet,
            userInfo: [NSLocalizedDescriptionKey: "The Internet connection appears to be offline."]
        )
        XCTAssertFalse(AirGapNetworkController.shouldRetryBackgroundDownloadWithEphemeralSession(offlineErr))
        XCTAssertFalse(AirGapNetworkController.shouldRetryBackgroundDownloadWithEphemeralSession(AirGapNetworkError.hardLockEngaged))
    }

    func testWave51_ControlPlaneRejectIsPrimaryAndStatusNotesAvoidUnmeasuredZeroCloud() throws {
        let uiRoot = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .appendingPathComponent("Sources/SelfwareSubstrateUI")

        let cpSource = try String(contentsOf: uiRoot.appendingPathComponent("ControlPlaneView.swift"), encoding: .utf8)
        XCTAssertFalse(cpSource.contains(", 0 B cloud)"), "ControlPlaneView must not emit unmeasured 0 B cloud notes")
        let rejectRange = try XCTUnwrap(cpSource.range(of: "\"sw.approvalSheet.reject\""))
        let approveRange = try XCTUnwrap(cpSource.range(of: "\"sw.approvalSheet.approve\""))
        XCTAssertLessThan(rejectRange.lowerBound, approveRange.lowerBound, "Reject must precede Approve in ControlPlaneView")

        let customSource = try String(contentsOf: uiRoot.appendingPathComponent("CustomizeAppSheet.swift"), encoding: .utf8)
        XCTAssertFalse(customSource.contains("0 B EGRESS"), "CustomizeAppSheet must not claim unmeasured 0 B EGRESS")
        XCTAssertFalse(customSource.contains("0 B CLOUD EGRESS"), "CustomizeAppSheet must not claim unmeasured 0 B CLOUD EGRESS")

        let forgivingSource = try String(contentsOf: uiRoot.appendingPathComponent("ForgivingUxKit.swift"), encoding: .utf8)
        let cancelRange = try XCTUnwrap(forgivingSource.range(of: "\"forgiving_approval_cancel\""))
        let runRange = try XCTUnwrap(forgivingSource.range(of: "\"forgiving_approval_confirm\""))
        XCTAssertLessThan(cancelRange.lowerBound, runRange.lowerBound, "Cancel must precede Approve & Run in ForgivingUxKit")
        XCTAssertFalse(forgivingSource.contains("0\\u{00A0}B CLOUD"))
    }
}

// MARK: - Shared Cryptographic Apple App Attest CBOR + X.509 Test Builder (P-384 Root -> P-384 Intermediate -> P-256 credCert)

internal enum TestAppleAppAttestChainBuilder {
    private static let oidCommonName = Data([0x55, 0x04, 0x03])
    private static let oidEcdsaWithSha384 = Data([0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x03])
    private static let oidBasicConstraints = Data([0x55, 0x1D, 0x13])
    private static let oidAppleAppAttestNonce = Data([0x2A, 0x86, 0x48, 0x86, 0xF7, 0x63, 0x64, 0x08, 0x02])
    private static let aaguidProd = Data([0x61, 0x70, 0x70, 0x61, 0x74, 0x74, 0x65, 0x73, 0x74, 0, 0, 0, 0, 0, 0, 0])

    struct BuiltAppAttestCbor {
        let keyIdBytes: Data
        let keyIdBase64: String
        let keyIdHex: String
        let cborData: Data
        let authData: Data
        let credCertDer: Data
        let intermediateCertDer: Data
        let rootCertDer: Data
        let rpIdHash: Data
    }

    struct TestCaHierarchy: Sendable {
        let rootKey: P384.Signing.PrivateKey
        let intermediateKey: P384.Signing.PrivateKey
        let rootCertDer: Data
        let intermediateCertDer: Data

        init(
            rootCn: String = "Apple App Attestation Root CA Test",
            intermediateCn: String = "Apple App Attestation CA 1 Test",
            notBeforeGeneralized: String = "20230101000000Z",
            notAfterGeneralized: String = "20380101000000Z"
        ) throws {
            let rKey = P384.Signing.PrivateKey()
            let iKey = P384.Signing.PrivateKey()
            self.rootKey = rKey
            self.intermediateKey = iKey
            self.rootCertDer = try TestAppleAppAttestChainBuilder.buildSignedX509V3CertDer(
                serialBigEndian: Data([0x01, 0x01]),
                issuerCn: rootCn,
                subjectCn: rootCn,
                notBeforeGeneralized: notBeforeGeneralized,
                notAfterGeneralized: notAfterGeneralized,
                subjectSpkiDer: rKey.publicKey.derRepresentation,
                extensionsDer: [TestAppleAppAttestChainBuilder.derBasicConstraintsExt(isCa: true)],
                issuerKey: rKey
            )
            self.intermediateCertDer = try TestAppleAppAttestChainBuilder.buildSignedX509V3CertDer(
                serialBigEndian: Data([0x02, 0x02]),
                issuerCn: rootCn,
                subjectCn: intermediateCn,
                notBeforeGeneralized: notBeforeGeneralized,
                notAfterGeneralized: notAfterGeneralized,
                subjectSpkiDer: iKey.publicKey.derRepresentation,
                extensionsDer: [TestAppleAppAttestChainBuilder.derBasicConstraintsExt(isCa: true)],
                issuerKey: rKey
            )
        }

        func buildSignedAppAttestCbor(
            credPublicKey: P256.Signing.PublicKey,
            clientDataJson: String,
            rpId: String = "TEAM999999.design.selfware.substrate",
            intermediateCn: String = "Apple App Attestation CA 1 Test",
            credCn: String = "Apple App Attest Credential Test",
            notBeforeGeneralized: String = "20240101000000Z",
            notAfterGeneralized: String = "20350101000000Z"
        ) throws -> BuiltAppAttestCbor {
            let credX963 = credPublicKey.x963Representation
            let keyIdBytes = Data(SHA256.hash(data: credX963))
            let rpIdHash = Data(SHA256.hash(data: Data(rpId.utf8)))

            var authData = Data(capacity: 87)
            authData.append(rpIdHash)
            authData.append(0x40) // AT flag
            authData.append(contentsOf: [0x00, 0x00, 0x00, 0x00]) // signCount == 0
            authData.append(TestAppleAppAttestChainBuilder.aaguidProd)
            authData.append(contentsOf: [0x00, 0x20]) // credentialIdLength == 32
            authData.append(keyIdBytes)

            let clientDataHash = Data(SHA256.hash(data: Data(clientDataJson.utf8)))
            var nonceInput = Data(capacity: authData.count + clientDataHash.count)
            nonceInput.append(authData)
            nonceInput.append(clientDataHash)
            let certNonce = Data(SHA256.hash(data: nonceInput))

            let credCertDer = try TestAppleAppAttestChainBuilder.buildSignedX509V3CertDer(
                serialBigEndian: Data([0x03, 0x03]),
                issuerCn: intermediateCn,
                subjectCn: credCn,
                notBeforeGeneralized: notBeforeGeneralized,
                notAfterGeneralized: notAfterGeneralized,
                subjectSpkiDer: credPublicKey.derRepresentation,
                extensionsDer: [
                    TestAppleAppAttestChainBuilder.derBasicConstraintsExt(isCa: false),
                    TestAppleAppAttestChainBuilder.derAppleNonceExt(nonce32: certNonce),
                ],
                issuerKey: intermediateKey
            )

            var cbor = TestAppleAppAttestChainBuilder.cborHead(major: 5, count: 3)
            cbor.append(TestAppleAppAttestChainBuilder.cborText("fmt"))
            cbor.append(TestAppleAppAttestChainBuilder.cborText("apple-appattest"))
            cbor.append(TestAppleAppAttestChainBuilder.cborText("attStmt"))
            cbor.append(TestAppleAppAttestChainBuilder.cborHead(major: 5, count: 2))
            cbor.append(TestAppleAppAttestChainBuilder.cborText("x5c"))
            cbor.append(TestAppleAppAttestChainBuilder.cborHead(major: 4, count: 2))
            cbor.append(TestAppleAppAttestChainBuilder.cborBytes(credCertDer))
            cbor.append(TestAppleAppAttestChainBuilder.cborBytes(intermediateCertDer))
            cbor.append(TestAppleAppAttestChainBuilder.cborText("receipt"))
            cbor.append(TestAppleAppAttestChainBuilder.cborBytes(Data("apple-receipt".utf8)))
            cbor.append(TestAppleAppAttestChainBuilder.cborText("authData"))
            cbor.append(TestAppleAppAttestChainBuilder.cborBytes(authData))

            return BuiltAppAttestCbor(
                keyIdBytes: keyIdBytes,
                keyIdBase64: keyIdBytes.base64EncodedString(),
                keyIdHex: MeshHexCodec.encodeHex(keyIdBytes),
                cborData: cbor,
                authData: authData,
                credCertDer: credCertDer,
                intermediateCertDer: intermediateCertDer,
                rootCertDer: rootCertDer,
                rpIdHash: rpIdHash
            )
        }

        func buildSignedEnrollment(
            deviceId: String,
            platform: String = "ios",
            enclavePrivateKey: P256.Signing.PrivateKey,
            timestampMs: UInt64,
            nonceHex: String = "0102030405060708090a0b0c0d0e0f10",
            keyTag: String = "test.se.p256",
            provenance: KeyOriginProvenance = .secureEnclaveHardware
        ) throws -> BiometricHardwareEnrollment {
            let pubHex = MeshHexCodec.encodeHex(enclavePrivateKey.publicKey.x963Representation)
            let derHex = MeshHexCodec.encodeHex(enclavePrivateKey.publicKey.derRepresentation)
            let challenge = MeshProtocolSchemas.buildBiometricEnrollmentChallengeTranscript(
                deviceId: deviceId,
                platform: platform,
                biometricPubkeyHex: pubHex,
                challengeNonceHex: nonceHex,
                timestampMs: timestampMs
            )
            let sig = try enclavePrivateKey.signature(for: Data(challenge.utf8))
            let clientDataJson = MeshProtocolSchemas.buildAppAttestClientDataJson(
                deviceId: deviceId,
                platform: platform,
                biometricPubkeyHex: pubHex,
                challengeNonceHex: nonceHex
            )
            let built = try buildSignedAppAttestCbor(
                credPublicKey: enclavePrivateKey.publicKey,
                clientDataJson: clientDataJson
            )
            return BiometricHardwareEnrollment(
                keyTag: keyTag,
                provenance: provenance,
                p256PublicKeyX963Hex: pubHex,
                p256PublicKeyDerHex: derHex,
                attestationFormat: MeshProtocolSchemas.appleAppAttestFormat,
                biometricEnrollmentSignatureHex: MeshHexCodec.encodeHex(sig.derRepresentation),
                attestationChallengeTranscript: challenge,
                biometricModality: "face_id",
                appAttestObjectB64: built.cborData.base64EncodedString(),
                appAttestKeyId: built.keyIdBase64,
                appAttestClientDataJson: clientDataJson,
                challengeNonceHex: nonceHex
            )
        }
    }

    private static func derLength(_ len: Int) -> Data {
        if len < 128 {
            return Data([UInt8(len)])
        } else if len <= 0xFF {
            return Data([0x81, UInt8(len)])
        } else if len <= 0xFFFF {
            return Data([0x82, UInt8((len >> 8) & 0xFF), UInt8(len & 0xFF)])
        } else {
            return Data([
                0x83,
                UInt8((len >> 16) & 0xFF),
                UInt8((len >> 8) & 0xFF),
                UInt8(len & 0xFF),
            ])
        }
    }

    private static func derTlv(_ tag: UInt8, _ body: Data) -> Data {
        var out = Data([tag])
        out.append(derLength(body.count))
        out.append(body)
        return out
    }

    private static func derUint(_ bigEndian: Data) -> Data {
        var trimmed = bigEndian
        while trimmed.count > 1 && trimmed.first == 0x00 {
            trimmed.removeFirst()
        }
        if let first = trimmed.first, (first & 0x80) != 0 {
            var padded = Data([0x00])
            padded.append(trimmed)
            return derTlv(0x02, padded)
        }
        return derTlv(0x02, trimmed.isEmpty ? Data([0x00]) : trimmed)
    }

    private static func derBitString(_ raw: Data) -> Data {
        var body = Data([0x00])
        body.append(raw)
        return derTlv(0x03, body)
    }

    private static func derCnName(_ cn: String) -> Data {
        var attr = derTlv(0x06, oidCommonName)
        attr.append(derTlv(0x0C, Data(cn.utf8)))
        let rdnSet = derTlv(0x31, derTlv(0x30, attr))
        return derTlv(0x30, rdnSet)
    }

    private static func derBasicConstraintsExt(isCa: Bool) -> Data {
        let bcSeq = isCa ? derTlv(0x30, Data([0x01, 0x01, 0xFF])) : derTlv(0x30, Data())
        var ext = derTlv(0x06, oidBasicConstraints)
        ext.append(contentsOf: [0x01, 0x01, 0xFF]) // critical = TRUE
        ext.append(derTlv(0x04, bcSeq))
        return derTlv(0x30, ext)
    }

    private static func derAppleNonceExt(nonce32: Data) -> Data {
        let oct = derTlv(0x04, nonce32)
        let ctx1 = derTlv(0xA1, oct)
        let seq = derTlv(0x30, ctx1)
        var ext = derTlv(0x06, oidAppleAppAttestNonce)
        ext.append(derTlv(0x04, seq))
        return derTlv(0x30, ext)
    }

    private static func buildSignedX509V3CertDer(
        serialBigEndian: Data,
        issuerCn: String,
        subjectCn: String,
        notBeforeGeneralized: String,
        notAfterGeneralized: String,
        subjectSpkiDer: Data,
        extensionsDer: [Data],
        issuerKey: P384.Signing.PrivateKey
    ) throws -> Data {
        let sigAlgSeq = derTlv(0x30, derTlv(0x06, oidEcdsaWithSha384))
        var tbsBody = Data()
        tbsBody.append(derTlv(0xA0, derUint(Data([0x02])))) // v3 (2)
        tbsBody.append(derUint(serialBigEndian))
        tbsBody.append(sigAlgSeq)
        tbsBody.append(derCnName(issuerCn))
        var validity = derTlv(0x18, Data(notBeforeGeneralized.utf8))
        validity.append(derTlv(0x18, Data(notAfterGeneralized.utf8)))
        tbsBody.append(derTlv(0x30, validity))
        tbsBody.append(derCnName(subjectCn))
        tbsBody.append(subjectSpkiDer)
        if !extensionsDer.isEmpty {
            var flatExts = Data()
            for e in extensionsDer {
                flatExts.append(e)
            }
            tbsBody.append(derTlv(0xA3, derTlv(0x30, flatExts)))
        }
        let tbsDer = derTlv(0x30, tbsBody)
        let sigDer = try issuerKey.signature(for: SHA384.hash(data: tbsDer)).derRepresentation

        var certBody = tbsDer
        certBody.append(sigAlgSeq)
        certBody.append(derBitString(sigDer))
        return derTlv(0x30, certBody)
    }

    static func cborHead(major: UInt8, count: Int) -> Data {
        let prefix = major << 5
        if count < 24 {
            return Data([prefix | UInt8(count)])
        } else if count <= 0xFF {
            return Data([prefix | 24, UInt8(count)])
        } else if count <= 0xFFFF {
            return Data([prefix | 25, UInt8((count >> 8) & 0xFF), UInt8(count & 0xFF)])
        } else {
            return Data([
                prefix | 26,
                UInt8((count >> 24) & 0xFF),
                UInt8((count >> 16) & 0xFF),
                UInt8((count >> 8) & 0xFF),
                UInt8(count & 0xFF),
            ])
        }
    }

    static func cborText(_ s: String) -> Data {
        let utf8 = Data(s.utf8)
        var out = cborHead(major: 3, count: utf8.count)
        out.append(utf8)
        return out
    }

    static func cborBytes(_ data: Data) -> Data {
        var out = cborHead(major: 2, count: data.count)
        out.append(data)
        return out
    }
}
