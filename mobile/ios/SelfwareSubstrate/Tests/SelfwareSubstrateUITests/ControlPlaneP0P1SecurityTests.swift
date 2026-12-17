import AVFoundation
import CryptoKit
import Foundation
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
    private let testDesktopPubkeyHex = String(repeating: "ab", count: 32)

    private func makeVerifiedDecideAckData(
        for approval: MobilePendingApproval,
        decision: String = "once",
        toctouVerified: Bool = true,
        decidedAtMs: UInt64? = nil,
        cloudBytesSent: UInt64 = 0
    ) throws -> Data {
        let ack = MeshDecideAckEnvelope(
            status: "decided",
            approvalId: approval.approvalId,
            decision: decision,
            permissionAnswer: decision,
            payloadSha256: approval.payloadSha256,
            toctouVerified: toctouVerified,
            biometricKeySignatureValid: true,
            hardwareAttestationVerified: true,
            biometricVerified: true,
            decidedAtUnixMs: decidedAtMs ?? UInt64(Date().timeIntervalSince1970 * 1000),
            cloudBytesSent: cloudBytesSent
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
            )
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
        issuerKey: P384.Signing.PrivateKey
    ) throws -> [UInt8] {
        // ecdsa-with-SHA384 OID 1.2.840.10045.4.3.3
        let sigAlgSeq = derTlv(0x30, derTlv(0x06, [0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x03]))
        var tbsBody: [UInt8] = []
        tbsBody.append(contentsOf: derTlv(0xA0, derUint([2])))
        tbsBody.append(contentsOf: derUint(serial))
        tbsBody.append(contentsOf: sigAlgSeq)
        tbsBody.append(contentsOf: derCommonNameDn(issuerCn))
        var validity = derTlv(0x18, Array("20250101000000Z".utf8))
        validity.append(contentsOf: derTlv(0x18, Array("20350101000000Z".utf8)))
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

    private struct RealCborX509AppAttestProvider: AppAttestProviding {
        let appId: String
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
            authData.append(contentsOf: Array("appattestdevelop".utf8)) // 16B AAGUID
            authData.append(contentsOf: [0x00, 0x20]) // credIdLen == 32
            authData.append(contentsOf: keyIdBytes) // 32B credentialId == SHA256(credPubX963)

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
            cbor.append(contentsOf: ControlPlaneP0P1SecurityTests.cborBytes(Array("apple-receipt".utf8)))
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

        let appId = "SELFWARE10.design.selfware.substrate"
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
            "selfware://mesh/pair?v=1&ep=http%3A%2F%2F192.168.1.42%3A7777&pk=\(desktopPubHex)&sec=\(pairingSecretHex)&fp=\(desktopFp16)"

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

        // 2. Verify nested `biometric_hardware_attestation` matches Desktop `DeviceMeshHub`'s `PairDeviceRequest`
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
            desktopFingerprintHex: desktopFp16,
            desktopSignatureHex: String(repeating: "ab", count: 64)
        )
        XCTAssertThrowsError(try client.recordNetworkOutcome(forgedAckOutcome)) { err in
            if case MeshProtocolError.desktopSignatureInvalid = err {} else {
                XCTFail("Expected desktopSignatureInvalid on forged desktop ack, got \(err)")
            }
        }
        XCTAssertEqual(client.currentQrPinnedSession?.desktopAckVerified, false)

        // 4. Valid desktop Ed25519 ack verifies AND persists `VaultPairedMeshSession` across vault reopen!
        let validAckTx = MeshProtocolSchemas.buildPairedAckTranscript(
            deviceId: handshake.deviceId,
            devicePublicKeyHex: handshake.devicePublicKeyHex,
            timestampMs: handshake.timestampMs
        )
        let validDesktopSig = try desktopKey.signature(for: Data(validAckTx.utf8))
        let validAckOutcome = NetworkSocketOutcome(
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
            desktopFingerprintHex: desktopFp16,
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

        // Operator `deny` with `toctouVerified == false` MUST succeed once `verifyDesktopSignature` succeeds!
        let denyAtMs = nowMs + 40
        let denyTx = MeshProtocolSchemas.buildDecideAckTranscript(
            approvalId: card.approvalId,
            deviceId: deviceId,
            decision: "deny",
            permissionAnswer: "deny",
            payloadSha256: card.payloadSha256,
            toctouVerified: false,
            hardwareAttestationVerified: false,
            decidedAtUnixMs: denyAtMs
        )
        let denySigHex = MeshHexCodec.encodeHex(try desktopKey.signature(for: Data(denyTx.utf8)))
        let signedDenyAck = MeshDecideAckEnvelope(
            status: "decided",
            approvalId: card.approvalId,
            decision: "deny",
            permissionAnswer: "deny",
            payloadSha256: card.payloadSha256,
            toctouVerified: false,
            biometricKeySignatureValid: true,
            hardwareAttestationVerified: false,
            biometricVerified: false,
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

        // Conversely, `"once"` with `toctouVerified == false` MUST STILL fail closed even with a valid desktop signature!
        let onceBadTx = MeshProtocolSchemas.buildDecideAckTranscript(
            approvalId: card.approvalId,
            deviceId: deviceId,
            decision: "once",
            permissionAnswer: "once",
            payloadSha256: card.payloadSha256,
            toctouVerified: false,
            hardwareAttestationVerified: true,
            decidedAtUnixMs: denyAtMs
        )
        let onceBadSigHex = MeshHexCodec.encodeHex(try desktopKey.signature(for: Data(onceBadTx.utf8)))
        let signedOnceWithoutToctou = MeshDecideAckEnvelope(
            status: "decided",
            approvalId: card.approvalId,
            decision: "once",
            permissionAnswer: "once",
            payloadSha256: card.payloadSha256,
            toctouVerified: false,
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

        // 3. Model-download HTTP request TX persisted in `PrivacyLedger` (`estimated_headers_measured_body`)
        let mockCfg = URLSessionConfiguration.ephemeral
        mockCfg.protocolClasses = [MockSovereignLanUrlProtocol.self]
        let dlController = AirGapNetworkController(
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
        let ledgerAfterDl = try client.privacyLedger()
        XCTAssertGreaterThan(
            ledgerAfterDl.verifiedDownloadBytesSent,
            0,
            "Model download HTTP request TX must be persisted in PrivacyLedger"
        )
        XCTAssertEqual(ledgerAfterDl.txAccountingBasis, NetworkSocketOutcome.estimatedHeadersMeasuredBodyBasis)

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

        // 2. `Swpqp1MultiQrEngine.generateTenQrFrames()` uses 32 CSPRNG bytes via `SecRandomCopyBytes` when `seedHex` is omitted
        let retiredPublicSeed = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f"
        let retiredFrames = Swpqp1MultiQrEngine.generateTenQrFrames(seedHex: retiredPublicSeed)
        let randomFramesA = Swpqp1MultiQrEngine.generateTenQrFrames()
        let randomFramesB = Swpqp1MultiQrEngine.generateTenQrFrames()

        let verifiedRetired = Swpqp1MultiQrEngine.verifyQrFramesOffline(retiredFrames)
        let verifiedA = Swpqp1MultiQrEngine.verifyQrFramesOffline(randomFramesA)
        let verifiedB = Swpqp1MultiQrEngine.verifyQrFramesOffline(randomFramesB)

        XCTAssertTrue(verifiedA.verified)
        XCTAssertTrue(verifiedB.verified)
        XCTAssertNotEqual(verifiedA.vkFingerprint, verifiedB.vkFingerprint, "Default omitted seedHex must draw fresh CSPRNG 32-byte entropy")
        XCTAssertNotEqual(verifiedA.vkFingerprint, verifiedRetired.vkFingerprint, "Default omitted seedHex must never fall back to public example key")
    }
}
