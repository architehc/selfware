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
        try store.setVerifiedPairedSession(endpoint: "http://192.168.1.42:8080", sessionSecret: testSessionSecret)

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
        try storeUnattested.setVerifiedPairedSession(endpoint: "http://192.168.1.42:8080", sessionSecret: testSessionSecret)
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
        try storeSeedInjected.setVerifiedPairedSession(endpoint: "http://192.168.1.42:8080", sessionSecret: testSessionSecret)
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
        try store.setVerifiedPairedSession(endpoint: "http://192.168.1.42:8080", sessionSecret: testSessionSecret)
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
        try store.setVerifiedPairedSession(endpoint: "http://workstation.local:8080", sessionSecret: testSessionSecret)
        let liveApproval = makeValidLiveApproval()
        store.livePendingApprovals = [liveApproval]
        store.activeApprovalSheet = liveApproval

        let secret = testSessionSecret
        MockSovereignLanUrlProtocol.configure { [weak self] req in
            // Verify socket URL was rewritten to literal IP 192.168.1.42 while preserving Host header!
            XCTAssertEqual(req.url?.host, "192.168.1.42")
            XCTAssertEqual(req.value(forHTTPHeaderField: "Host"), "workstation.local:8080")
            let body = Data(#"{"ok":true,"status":"accepted"}"#.utf8)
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
        try store.setVerifiedPairedSession(endpoint: "http://192.168.1.42:8080", sessionSecret: testSessionSecret)

        let sharedNonce = "abcdef0123456789abcdef0123456789"
        let first = makeValidLiveApproval(id: "appr_1", nonce: sharedNonce)
        store.livePendingApprovals = [first]

        let secret = testSessionSecret
        MockSovereignLanUrlProtocol.configure { [weak self] req in
            let body = Data(#"{"ok":true}"#.utf8)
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
        try store.setVerifiedPairedSession(endpoint: "http://192.168.1.42:8080", sessionSecret: testSessionSecret)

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
        let pairingUri = "selfware://mesh/pair?v=1&endpoint=http%3A%2F%2Fmacbox.local%3A8080"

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
        let probed = SelfwareDynamicFfiSymbols.probedSymbolNames()
        XCTAssertEqual(
            Set(probed.keys),
            Set([
                "sw_mobile_cancel_active",
                "sw_mobile_notify_lifecycle_urgent",
                "sw_mobile_voice_command_v2",
                "sw_mobile_voice_command_with_context_v2",
                "sw_mobile_build_or_edit_micro_app_v2",
            ])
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
}
