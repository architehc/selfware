import CoreGraphics
import Foundation
import ImageIO
@testable import SelfwareCoreBridge
@testable import SelfwareSubstrateUI
import Speech
import SwiftUI
import UniformTypeIdentifiers
import XCTest

// MARK: - Deterministic Test Doubles

private struct StubOfflineSpeechProbe: OfflineSpeechCapabilityProbing {
    let available: Bool
    let onDeviceSupported: Bool

    func isRecognizerAvailable(for locale: Locale) -> Bool {
        available
    }

    func supportsOnDeviceRecognition(for locale: Locale) -> Bool {
        onDeviceSupported
    }
}

private struct VisualProofFaceIdBiometricDouble: BiometricAuthenticating {
    let availableModality: BiometricModality = .faceID
    let hardwarePostureIdentifier: String = "secure_enclave"

    func authenticate(
        nonce: String,
        intentSummary: String,
        localizedReason: String,
        allowPasscodeFallback: Bool
    ) async throws -> BiometricApprovalProofModel {
        BiometricApprovalProofModel(
            challengeNonce: nonce,
            intentSha256: String(repeating: "a", count: 64),
            hsmPosture: hardwarePostureIdentifier,
            attestationPayload: "deadbeef",
            verifiedAtUnix: UInt64(Date().timeIntervalSince1970)
        )
    }
}

private final class RecordingVoiceContextClient: SelfwareSubstrateManaging, @unchecked Sendable {
    private let lock = NSLock()
    private var recordedCalls: [(transcript: String, visionDigestJson: String?)] = []

    var calls: [(transcript: String, visionDigestJson: String?)] {
        lock.lock()
        defer { lock.unlock() }
        return recordedCalls
    }

    func probeDevice() throws -> DeviceProbeReport {
        throw SelfwareCoreError.backendError("unused in recording double")
    }

    func loadModels(modelsDir: URL) throws -> LoadedModelsReport {
        LoadedModelsReport(
            ok: true,
            modelsDir: modelsDir.path,
            routerReady: false,
            builderReady: false,
            backend: "Metal",
            kvPrecision: .rotatedQ4_0,
            verifiedModels: [],
            memoryMode: "co_resident",
            error: nil
        )
    }

    func voiceCommand(
        transcript: String,
        activeAppId: String?,
        onToken: ((String) -> Void)?
    ) throws -> VoiceCommandResult {
        try voiceCommandWithContext(
            transcript: transcript,
            activeAppId: activeAppId,
            activeWorkspaceId: nil,
            uxContextJson: nil,
            visionDigestJson: nil,
            onToken: onToken
        )
    }

    func voiceCommandWithContext(
        transcript: String,
        activeAppId: String?,
        activeWorkspaceId: String?,
        uxContextJson: String?,
        visionDigestJson: String?,
        onToken: ((String) -> Void)?
    ) throws -> VoiceCommandResult {
        lock.lock()
        recordedCalls.append((transcript: transcript, visionDigestJson: visionDigestJson))
        lock.unlock()

        let json = """
        {
          "ok": true,
          "tool": "list_apps",
          "inference_mode": "offline_deterministic",
          "spoken_reply": "Processed locally with zero cloud egress.",
          "cloud_egress_bytes": 0
        }
        """
        return try JSONDecoder().decode(VoiceCommandResult.self, from: Data(json.utf8))
    }

    func dispatchAction(
        appId: String,
        actionId: String,
        inputs: [String: Any],
        searchQuery: String?,
        activeTab: String?
    ) throws -> ActionDispatchResult {
        throw SelfwareCoreError.backendError("unused")
    }

    func routeVoiceIntent(transcript: String) throws -> VoiceIntentResult {
        throw SelfwareCoreError.backendError("unused")
    }

    func buildOrEditMicroApp(
        appId: String,
        voiceInstruction: String,
        onToken: @escaping (String) -> Bool
    ) throws -> MicroAppBundle {
        throw SelfwareCoreError.backendError("unused")
    }

    func listMicroApps() throws -> [MicroAppBundle] { [] }

    func getMicroApp(appId: String) throws -> MicroAppBundle {
        throw SelfwareCoreError.backendError("unused")
    }

    func rollbackMicroApp(appId: String) throws -> MicroAppBundle {
        throw SelfwareCoreError.backendError("unused")
    }

    func privacyLedger() throws -> PrivacyLedger {
        PrivacyLedger(
            privacyMode: .sovereignDeviceOnly,
            airGapLocked: true,
            cloudBytesSent: 0,
            lanBytesSent: 0,
            cloudBytesMeasured: true,
            lanBytesMeasured: true,
            securityStatus: .measured,
            kvPrecision: .rotatedQ4_0,
            kvCacheBytes: 0,
            kvCompressionRatio: 3.56,
            vaultEncrypted: true,
            activeModels: []
        )
    }

    func onLifecycleEvent(_ event: MobileLifecycleEvent, thermalLevel: MobileThermalLevel) {}

    func listPersonas() throws -> [PersonaProfile] { [] }

    func setPersona(_ personaId: PersonaId) throws -> PersonaProfile {
        SelfwarePersonaFallback.profile(for: personaId)
    }

    func renderPersonaCopy(_ context: PersonaCopyContext) throws -> PersonaCopyOutput {
        SelfwareCoreClient.renderPersonaCopyOrFallback(context, activePersona: context.personaId ?? .elaineFox)
    }
}

// MARK: - Local Vision OCR, Offline STT, and v4.4 Visual Screenshot Proof Tests

final class LocalVisionAndV44VisualTests: XCTestCase {

    private func makeIsolatedClient(label: String) throws -> (SelfwareSubstrateClient, URL, SelfwareKeychainVaultKey) {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("selfware-v44-vision-\(label)-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.test.v44.vision.\(UUID().uuidString)",
            account: "test-vault-key"
        )
        let client = try SelfwareSubstrateClient(
            modelsDirectory: dir,
            vaultDirectory: dir,
            keychain: keychain,
            privacyMode: .sovereignDeviceOnly
        )
        return (client, dir, keychain)
    }

    // MARK: - 1. Real Apple Vision Local OCR (`fast_ocr_layout`, 0 B Egress)

    func testAppleLocalVisionOcrReadsSyntheticReceiptBitmapAndFeedsRustCore() throws {
        let engine = AppleLocalVisionOcrEngine(defaultAccuracy: .fast, usesLanguageCorrection: true)

        // Render an actual CoreGraphics bitmap strictly in-process.
        let receiptImage = try AppleLocalVisionOcrEngine.renderSyntheticReceiptImage(
            text: "TOTAL $48.50\nACME COFFEE"
        )
        XCTAssertEqual(receiptImage.width, 840)
        XCTAssertEqual(receiptImage.height, 260)

        // Warm once, then measure representative fast_ocr_layout pass (both must extract exact receipt text).
        let firstOutcome = try engine.recognizeFastOcrLayout(cgImage: receiptImage, captureKind: "receipt")
        let warmOutcome = try engine.recognizeFastOcrLayout(cgImage: receiptImage, captureKind: "receipt")

        print(
            "[AppleLocalVisionOcrEngine] cold_ms=\(firstOutcome.digest.elapsedMs) "
                + "warm_ms=\(warmOutcome.digest.elapsedMs) lines=\(warmOutcome.digest.lineCount) "
                + "summary=\"\(warmOutcome.digest.summary)\" egress=\(warmOutcome.cloudEgressBytes)B"
        )

        for outcome in [firstOutcome, warmOutcome] {
            XCTAssertEqual(outcome.digest.source, "receipt")
            XCTAssertTrue(outcome.digest.untrustedOcr, "OCR digest MUST always be tagged untrusted_ocr=true")
            XCTAssertEqual(outcome.digest.cloudEgressBytes, 0)
            XCTAssertEqual(outcome.cloudEgressBytes, 0)
            XCTAssertGreaterThanOrEqual(outcome.digest.lineCount, 1)
            XCTAssertTrue(
                outcome.digest.summary.contains("48.50"),
                "Expected Apple Vision OCR to extract '48.50', got: \(outcome.digest.summary)"
            )
            XCTAssertTrue(
                outcome.digest.summary.uppercased().contains("ACME"),
                "Expected Apple Vision OCR to extract 'ACME', got: \(outcome.digest.summary)"
            )
            XCTAssertTrue(outcome.digestJson.contains("\"untrusted_ocr\":true"))
            XCTAssertTrue(outcome.digestJson.contains("\"source\":\"receipt\""))
            XCTAssertTrue(outcome.digestJson.contains("\"elapsed_ms\":"))
            XCTAssertTrue(outcome.digestJson.contains("\"line_count\":"))
        }

        // Verify Data overload also decodes PNG bytes strictly in-process and reads identical facts.
        let pngData = try AppleLocalVisionOcrEngine.renderSyntheticReceiptPngData(
            text: "TOTAL $48.50\nACME COFFEE"
        )
        let dataOutcome = try engine.recognizeFastOcrLayout(imageData: pngData, captureKind: "receipt")
        XCTAssertTrue(dataOutcome.digest.summary.contains("48.50"))
        XCTAssertTrue(dataOutcome.digest.summary.uppercased().contains("ACME"))
        XCTAssertTrue(dataOutcome.digest.untrustedOcr)
        XCTAssertEqual(dataOutcome.cloudEgressBytes, 0)

        // Verify the exact JSON digest feeds into Rust `sw_mobile_voice_command_with_context` with 0 B cloud egress:
        // (1) Raw `untrusted_ocr: true` digest MUST be quarantined fail-closed by the Rust privacy gate (M3/M4 hardening).
        // (2) After human review (`untrusted_ocr: false`), the confirmed local receipt routes cleanly with 0 B egress.
        let (rustClient, dir, kc) = try makeIsolatedClient(label: "rust-ocr")
        defer {
            rustClient.destroy()
            _ = kc.deleteAllHardwareKeys()
            try? FileManager.default.removeItem(at: dir)
        }
        var caughtQuarantineError: Error?
        do {
            let quarantinedResult = try rustClient.voiceCommandWithContext(
                transcript: "Log this coffee expense locally",
                activeAppId: nil,
                activeWorkspaceId: nil,
                uxContextJson: nil,
                visionDigestJson: warmOutcome.digestJson
            )
            XCTAssertFalse(
                quarantinedResult.ok,
                "Raw untrusted_ocr=true digest must be quarantined fail-closed before tool routing"
            )
            XCTAssertTrue(quarantinedResult.safetyAbstained)
        } catch {
            caughtQuarantineError = error
        }
        if let err = caughtQuarantineError {
            let desc = String(describing: err).lowercased()
            XCTAssertTrue(
                desc.contains("quarantined") && desc.contains("0 b cloud egress"),
                "Expected fail-closed untrusted OCR quarantine error with 0 B egress, got: \(err)"
            )
        }

        let confirmedDigestJson = warmOutcome.digestJson.replacingOccurrences(
            of: "\"untrusted_ocr\":true",
            with: "\"untrusted_ocr\":false"
        )
        XCTAssertTrue(confirmedDigestJson.contains("\"untrusted_ocr\":false"))
        let confirmedResult = try rustClient.voiceCommandWithContext(
            transcript: "Log this coffee expense locally",
            activeAppId: nil,
            activeWorkspaceId: nil,
            uxContextJson: nil,
            visionDigestJson: confirmedDigestJson
        )
        XCTAssertTrue(confirmedResult.ok)
        let ledger = try rustClient.privacyLedger()
        XCTAssertEqual(ledger.cloudBytesSent, 0)
    }

    // MARK: - 2. Coordinator Wiring for Local Vision OCR & Offline STT

    @MainActor
    func testCoordinatorRoutesLocalVisionOcrDigestIntoVoiceCommandWithContext() async throws {
        let recordingClient = RecordingVoiceContextClient()
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("selfware-coord-ocr-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let coordinator = SubstrateAppCoordinator(
            client: recordingClient,
            modelsDirectory: tempDir.appendingPathComponent("models"),
            vaultDirectory: tempDir.appendingPathComponent("vault")
        )

        let receiptImage = try AppleLocalVisionOcrEngine.renderSyntheticReceiptImage(
            text: "TOTAL $48.50\nACME COFFEE"
        )
        let digest = try coordinator.runLocalVisionFastOcr(
            image: receiptImage,
            captureKind: "receipt",
            instruction: "Log this ACME Coffee receipt"
        )

        XCTAssertTrue(digest.untrustedOcr)
        XCTAssertEqual(digest.cloudEgressBytes, 0)
        XCTAssertTrue(digest.summary.contains("48.50"))
        XCTAssertTrue(digest.summary.uppercased().contains("ACME"))
        XCTAssertEqual(coordinator.lastVisionDigest, digest)

        // Wait briefly for the detached task in handleUserInstruction to reach voiceCommandWithContext.
        for _ in 0..<40 {
            if !recordingClient.calls.isEmpty { break }
            try await Task.sleep(for: .milliseconds(25))
        }

        let recorded = try XCTUnwrap(recordingClient.calls.first)
        XCTAssertEqual(recorded.transcript, "Log this ACME Coffee receipt")
        let passedVisionJson = try XCTUnwrap(recorded.visionDigestJson)
        let decodedDigest = try VisionContextDigest.fromJsonString(passedVisionJson)
        XCTAssertTrue(decodedDigest.untrustedOcr)
        XCTAssertTrue(decodedDigest.summary.contains("48.50"))
        XCTAssertTrue(decodedDigest.summary.uppercased().contains("ACME"))
    }

    @MainActor
    func testOfflineSpeechServiceFailsClosedWithoutOnDeviceModelAndEnforcesOnDeviceFlag() async throws {
        // 1. Fail-closed when offline model is NOT installed (NEVER falls back to cloud STT).
        let unavailableService = AppleOfflineSpeechService(
            locale: Locale(identifier: "en_US"),
            capabilityProbe: StubOfflineSpeechProbe(available: true, onDeviceSupported: false)
        )
        XCTAssertFalse(unavailableService.supportsOnDeviceRecognition)
        XCTAssertEqual(unavailableService.cloudEgressBytes, 0)

        let startResult = unavailableService.startOfflineListening()
        switch startResult {
        case .success:
            XCTFail("startOfflineListening must fail closed when offline on-device speech model is absent")
        case .failure(let error):
            XCTAssertEqual(error, .onDeviceModelUnavailable(localeIdentifier: "en_US"))
        }
        if case .unavailableOnDevice(let reason) = unavailableService.state {
            XCTAssertTrue(reason.contains("0 B egress"))
        } else {
            XCTFail("Expected .unavailableOnDevice state, got \(unavailableService.state)")
        }
        XCTAssertThrowsError(try unavailableService.makeStrictOnDeviceRecognitionRequest())

        // 2. When offline model IS installed, request ALWAYS enforces requiresOnDeviceRecognition == true.
        let supportedService = AppleOfflineSpeechService(
            locale: Locale(identifier: "en_US"),
            capabilityProbe: StubOfflineSpeechProbe(available: true, onDeviceSupported: true)
        )
        XCTAssertTrue(supportedService.supportsOnDeviceRecognition)
        let request = try supportedService.makeStrictOnDeviceRecognitionRequest()
        XCTAssertTrue(request.requiresOnDeviceRecognition)

        // 3. Offline speech transcript updates drive SubstrateAppCoordinator.handleUserInstruction locally.
        let recordingClient = RecordingVoiceContextClient()
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("selfware-coord-stt-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let coordinator = SubstrateAppCoordinator(
            client: recordingClient,
            modelsDirectory: tempDir.appendingPathComponent("models"),
            vaultDirectory: tempDir.appendingPathComponent("vault")
        )

        coordinator.offlineSpeechService.ingestOfflineTranscriptForTesting("Become a budget tracker", isFinal: false)
        XCTAssertEqual(coordinator.liveOfflineTranscript, "Become a budget tracker")
        XCTAssertTrue(recordingClient.calls.isEmpty)

        coordinator.offlineSpeechService.ingestOfflineTranscriptForTesting("Become a private budget tracker", isFinal: true)
        XCTAssertEqual(coordinator.liveOfflineTranscript, "Become a private budget tracker")

        for _ in 0..<40 {
            if !recordingClient.calls.isEmpty { break }
            try await Task.sleep(for: .milliseconds(25))
        }
        XCTAssertEqual(recordingClient.calls.first?.transcript, "Become a private budget tracker")
    }

    // MARK: - 3. Real SwiftUI `ImageRenderer` v4.4 Visual Proof PNGs (2x Retina)

    @MainActor
    func testRenderAllFourV44NativeUiVisualProofScreenshots() throws {
        let env = ProcessInfo.processInfo.environment
        let explicitDir = env["SELFWARE_V44_SCREENSHOT_DIR"] ?? env["SELFWARE_CAPTURE_VISUAL_DIR"]
        let shouldCleanup: Bool
        let outputDir: URL
        if let explicitDir, !explicitDir.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            outputDir = URL(fileURLWithPath: explicitDir, isDirectory: true)
            shouldCleanup = false
        } else {
            outputDir = FileManager.default.temporaryDirectory
                .appendingPathComponent("selfware-v44-screenshots-\(UUID().uuidString)", isDirectory: true)
            shouldCleanup = true
        }
        try FileManager.default.createDirectory(at: outputDir, withIntermediateDirectories: true)
        defer {
            if shouldCleanup {
                try? FileManager.default.removeItem(at: outputDir)
            }
        }

        let biometricDouble = VisualProofFaceIdBiometricDouble()

        // 1. ios_clarification_pills.png (`ClarificationSheetView` standard 1-tap pills)
        let standardPayload = VoiceClarificationPayload(
            domain: "currency",
            question: "Which default currency should your private expense tracker use?",
            options: ["USD ($)", "EUR (€)", "GBP (£)", "JPY (¥)"],
            riskLevel: "low",
            requiresBiometric: false,
            dismissible: true,
            confirmationNonce: "swconf_0123456789abcdef",
            pendingTool: "create_micro_app",
            pendingTarget: "expense_tracker"
        )
        let standardView = ClarificationSheetView(
            payload: standardPayload,
            accentColor: SelfwarePalette.lightChromeAccentHex.swiftUIColor,
            biometricService: biometricDouble,
            scrollable: false,
            onSelectOption: { _, _ in },
            onCancel: {}
        )
        .frame(width: 402)
        .background(SelfwarePalette.panel)
        .environment(\.colorScheme, .light)

        try renderAndVerifyPng(
            standardView,
            to: outputDir.appendingPathComponent("ios_clarification_pills.png"),
            label: "ios_clarification_pills",
            minHeight: 380
        )

        // 2. ios_clarification_biometric.png (`ClarificationSheetView` critical biometric confirmation)
        let criticalPayload = VoiceClarificationPayload(
            domain: "destructive_confirm",
            question: "Permanently shred the encrypted local vault and post-quantum device keys?",
            options: ["Shred Local Vault", "Export Recovery Kit First"],
            riskLevel: "critical",
            requiresBiometric: true,
            dismissible: false,
            confirmationNonce: "swbio_9f8e7d6c5b4a3210",
            pendingTool: "shred_pq_identity",
            pendingTarget: "did:swpq1:a4f9...c812"
        )
        let biometricView = ClarificationSheetView(
            payload: criticalPayload,
            accentColor: SelfwarePalette.lightStatusBlockedHex.swiftUIColor,
            biometricService: biometricDouble,
            scrollable: false,
            onSelectOption: { _, _ in },
            onCancel: {}
        )
        .frame(width: 402)
        .background(SelfwarePalette.panel)
        .environment(\.colorScheme, .light)

        try renderAndVerifyPng(
            biometricView,
            to: outputDir.appendingPathComponent("ios_clarification_biometric.png"),
            label: "ios_clarification_biometric",
            minHeight: 520
        )

        // 3. ios_pq_sovereign_wallet.png (`PqSovereignWalletView` with real Rust `did:swpq1`, ML-KEM-768/ML-DSA-65, Shamir UI)
        let (rustClient, dir, kc) = try makeIsolatedClient(label: "wallet-render")
        defer {
            rustClient.destroy()
            _ = kc.deleteAllHardwareKeys()
            try? FileManager.default.removeItem(at: dir)
        }
        let realIdentity = try rustClient.getOrCreatePqIdentity().identity
        XCTAssertTrue(realIdentity.resolvedDid.hasPrefix("did:swpq1:"))

        let walletActions = PqSovereignWalletActions(
            onLoadIdentity: { realIdentity },
            onExportRecoveryKey: { _ in throw SelfwareCoreError.backendError("preview") },
            onSplitShamirShares: { _, _, _ in throw SelfwareCoreError.backendError("preview") },
            onDecodeShamirShare: { _ in throw SelfwareCoreError.backendError("preview") },
            onReconstructShamirShares: { _, _ in realIdentity },
            onApprovePreparedIntent: { _, _ in "ok" },
            onToggleBurnableSession: { VaultSecurityPayload(op: "security_status", burnableActive: $0) },
            onBurnSessionNow: { VaultSecurityPayload(op: "wipe_ephemeral_session", burnableActive: false) },
            onShredIdentity: { _ in throw SelfwareCoreError.backendError("preview") }
        )
        let walletView = PqSovereignWalletView(
            actions: walletActions,
            biometricService: biometricDouble,
            initialIdentity: realIdentity,
            pendingWalletIntent: nil,
            initialVaultSecurity: VaultSecurityPayload(
                op: "security_status",
                status: "security_status_ok",
                burnableActive: false,
                pqIdentity: realIdentity,
                cloudEgressBytes: 0
            ),
            scrollable: false,
            onClose: {}
        )
        .frame(width: 402)
        .background(SelfwarePalette.canvas)
        .environment(\.colorScheme, .light)

        try renderAndVerifyPng(
            walletView,
            to: outputDir.appendingPathComponent("ios_pq_sovereign_wallet.png"),
            label: "ios_pq_sovereign_wallet",
            minHeight: 1000
        )

        // 4. ios_chain_timeline_card.png (`ChainExecutionTimelineCard` with 2-step `$LAST_APP_ID` chain + `HEAD~1` rollback CTA)
        let chainResult = ChainedVoiceDispatchResult(
            ok: true,
            tools: ["create_micro_app", "edit_micro_app_direct"],
            steps: [
                ChainStepOutcome(
                    stepIndex: 0,
                    ok: true,
                    tool: "create_micro_app",
                    status: "ok",
                    fastPath: true,
                    appId: "travel_offline_kit",
                    appliedChanges: ["scaffold=travel_offline_kit"],
                    newVersion: 1,
                    elapsedMs: 1.4
                ),
                ChainStepOutcome(
                    stepIndex: 1,
                    ok: true,
                    tool: "edit_micro_app_direct",
                    status: "ok",
                    fastPath: true,
                    appId: "travel_offline_kit",
                    substitutedPlaceholders: ["$LAST_APP_ID"],
                    appliedChanges: ["ambient_curve=night_recovery", "accent_hex=#334155"],
                    newVersion: 2,
                    elapsedMs: 0.9
                ),
            ],
            pausedForClarification: false,
            lastAppId: "travel_offline_kit",
            rollbackSnapshotId: "chain_snap_1765530158123_1",
            canRollback: true,
            rollbackTargets: [
                ChainRollbackTarget(
                    kind: "micro_app_version",
                    workspaceId: nil,
                    targetRef: "HEAD~1",
                    appId: "travel_offline_kit",
                    targetVersion: 1,
                    createdInChain: true
                )
            ],
            spokenReply: "Built Travel Offline Kit and applied night recovery.",
            inferenceMode: .offlineDeterministic,
            cloudEgressBytes: 0,
            rollbackState: .available
        )
        let chainCardView = VStack(spacing: 0) {
            ChainExecutionTimelineCard(
                chain: chainResult,
                accentColor: SelfwarePalette.lightChromeAccentHex.swiftUIColor,
                onAtomicRollback: { _ in },
                onDismiss: {}
            )
            .padding(16)
        }
        .frame(width: 402)
        .background(SelfwarePalette.canvas)
        .environment(\.colorScheme, .light)

        try renderAndVerifyPng(
            chainCardView,
            to: outputDir.appendingPathComponent("ios_chain_timeline_card.png"),
            label: "ios_chain_timeline_card",
            minHeight: 380
        )
    }

    // MARK: - Helpers

    @MainActor
    private func renderAndVerifyPng<V: View>(
        _ view: V,
        to url: URL,
        label: String,
        minWidth: Int = 760,
        minHeight: Int = 360
    ) throws {
        let renderer = ImageRenderer(content: view)
        renderer.scale = 2.0
        let cgImage = try XCTUnwrap(renderer.cgImage, "\(label): ImageRenderer produced nil CGImage")

        XCTAssertGreaterThanOrEqual(cgImage.width, minWidth, "\(label): width too small (\(cgImage.width))")
        XCTAssertGreaterThanOrEqual(cgImage.height, minHeight, "\(label): height too small (\(cgImage.height))")

        // Verify real non-blank pixel contrast across the rendered bitmap on both macOS and iOS.
        let width = cgImage.width
        let height = cgImage.height
        let bytesPerRow = width * 4
        var pixels = [UInt8](repeating: 0, count: height * bytesPerRow)
        guard let ctx = CGContext(
            data: &pixels,
            width: width,
            height: height,
            bitsPerComponent: 8,
            bytesPerRow: bytesPerRow,
            space: CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
        ) else {
            XCTFail("\(label): failed to create RGBA inspection context")
            return
        }
        ctx.draw(cgImage, in: CGRect(x: 0, y: 0, width: width, height: height))

        var buckets = Set<Int>()
        var minLum = 255
        var maxLum = 0
        let strideStep = max(1, (width * height) / 6000)
        for sampleIdx in stride(from: 0, to: width * height, by: strideStep) {
            let offset = sampleIdx * 4
            let r = Int(pixels[offset])
            let g = Int(pixels[offset + 1])
            let b = Int(pixels[offset + 2])
            let lum = (r * 299 + g * 587 + b * 114) / 1000
            minLum = min(minLum, lum)
            maxLum = max(maxLum, lum)
            buckets.insert(lum / 16)
        }
        XCTAssertGreaterThanOrEqual(
            buckets.count,
            5,
            "\(label): rendered PNG appears flat/blank (only \(buckets.count) luminance buckets)"
        )
        XCTAssertGreaterThanOrEqual(
            maxLum - minLum,
            60,
            "\(label): rendered PNG has insufficient visual contrast (range \(maxLum - minLum))"
        )

        guard let dest = CGImageDestinationCreateWithURL(
            url as CFURL,
            UTType.png.identifier as CFString,
            1,
            nil
        ) else {
            XCTFail("\(label): failed to open PNG destination at \(url.path)")
            return
        }
        CGImageDestinationAddImage(dest, cgImage, nil)
        XCTAssertTrue(CGImageDestinationFinalize(dest), "\(label): failed to finalize PNG")

        let data = try Data(contentsOf: url)
        XCTAssertGreaterThan(data.count, 4096, "\(label): PNG unexpectedly tiny (\(data.count) bytes)")
        XCTAssertEqual(Array(data.prefix(4)), [0x89, 0x50, 0x4E, 0x47], "\(label): invalid PNG header")
        print("[V44VisualProof] \(label) -> \(cgImage.width)x\(cgImage.height)px (\(data.count) B, buckets=\(buckets.count), contrast=\(maxLum - minLum)) at \(url.path)")
    }
}
