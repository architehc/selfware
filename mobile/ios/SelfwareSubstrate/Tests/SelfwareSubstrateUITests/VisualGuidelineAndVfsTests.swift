import CoreGraphics
import Foundation
@testable import SelfwareCoreBridge
@testable import SelfwareSubstrateUI
import SwiftUI
import XCTest

#if canImport(AppKit)
import AppKit
#endif

// MARK: - Deterministic Biometric Test Double

private struct HigAuditFaceIdDouble: BiometricAuthenticating {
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
            intentSha256: String(repeating: "c", count: 64),
            hsmPosture: hardwarePostureIdentifier,
            attestationPayload: "cafebabe",
            verifiedAtUnix: UInt64(Date().timeIntervalSince1970)
        )
    }
}

// MARK: - Apple HIG Automated Visual Positioning & Guideline Validator

private struct HigViewportProfile {
    let name: String
    let width: CGFloat
    let height: CGFloat
    let dynamicTypeSize: DynamicTypeSize
    let layoutDirection: LayoutDirection
    let colorScheme: ColorScheme
}

private struct HigRenderMetrics {
    let renderedWidthPt: CGFloat
    let renderedHeightPt: CGFloat
    let pixelWidth: Int
    let pixelHeight: Int
    let luminanceBuckets: Int
    let luminanceContrastRange: Int
    let hasEdgeBleed: Bool
    let leftEdgeActivity: Double
    let rightEdgeActivity: Double
}

/// Automated Apple HIG Visual Positioning & Guideline Validator executed under `swift test`:
/// - Renders SwiftUI views at 2x Retina (`ImageRenderer`) across compact/flagship/tablet,
///   `.accessibilityExtraExtraLarge`, and `.rightToLeft`.
/// - Verifies non-blank high-contrast output, zero horizontal viewport bleed (unclipped rendered
///   width must not exceed target viewport width), edge-padding preservation, WCAG 2.1 AA contrast
///   math, and live interactive `>= 44pt` touch-target frames via `NSHostingView` accessibility tree.
@MainActor
private enum AppleHigVisualValidator {
    static let minimumTouchTargetPt: CGFloat = 44.0

    nonisolated static func wcagContrastRatio(_ fg: HexColor, over bg: HexColor) -> Double {
        let l1 = max(fg.relativeLuminance, bg.relativeLuminance)
        let l2 = min(fg.relativeLuminance, bg.relativeLuminance)
        return (l1 + 0.05) / (l2 + 0.05)
    }

    nonisolated static func compositeOver(_ fg: HexColor, alpha: Double, bg: HexColor) -> HexColor {
        let a = min(max(alpha, 0.0), 1.0)
        let inv = 1.0 - a
        return HexColor(
            red: fg.red * a + bg.red * inv,
            green: fg.green * a + bg.green * inv,
            blue: fg.blue * a + bg.blue * inv,
            hex: "#COMP"
        )
    }

    static func renderAndMeasure<V: View>(
        _ view: V,
        profile: HigViewportProfile,
        label: String
    ) throws -> HigRenderMetrics {
        // Deliberately do NOT apply `.clipped()` so any overflowing child expands the rendered
        // CGImage width beyond `profile.width`, letting us detect horizontal viewport bleed.
        let hosted = view
            .frame(width: profile.width, alignment: .topLeading)
            .environment(\.dynamicTypeSize, profile.dynamicTypeSize)
            .environment(\.layoutDirection, profile.layoutDirection)
            .environment(\.colorScheme, profile.colorScheme)

        let renderer = ImageRenderer(content: hosted)
        renderer.scale = 2.0
        let cgImage = try XCTUnwrap(
            renderer.cgImage,
            "\(label) [\(profile.name)]: ImageRenderer returned nil CGImage"
        )

        let pixelW = cgImage.width
        let pixelH = cgImage.height
        let renderedWidthPt = CGFloat(pixelW) / 2.0
        let renderedHeightPt = CGFloat(pixelH) / 2.0

        // Inspect RGBA pixels for non-blank visual richness and edge-bleed checks
        let bytesPerRow = pixelW * 4
        var pixels = [UInt8](repeating: 0, count: pixelH * bytesPerRow)
        guard let ctx = CGContext(
            data: &pixels,
            width: pixelW,
            height: pixelH,
            bitsPerComponent: 8,
            bytesPerRow: bytesPerRow,
            space: CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
        ) else {
            throw NSError(domain: "AppleHigVisualValidator", code: 1, userInfo: [
                NSLocalizedDescriptionKey: "\(label): failed to allocate RGBA context",
            ])
        }
        ctx.draw(cgImage, in: CGRect(x: 0, y: 0, width: pixelW, height: pixelH))

        var buckets = Set<Int>()
        var minLum = 255
        var maxLum = 0
        let totalPixels = max(1, pixelW * pixelH)
        let strideStep = max(1, totalPixels / 6000)

        for idx in stride(from: 0, to: totalPixels, by: strideStep) {
            let off = idx * 4
            let lum = (Int(pixels[off]) * 299 + Int(pixels[off + 1]) * 587 + Int(pixels[off + 2]) * 114) / 1000
            minLum = min(minLum, lum)
            maxLum = max(maxLum, lum)
            buckets.insert(lum / 16)
        }

        // Estimate background luminance from the top-left / top-right corner pixels
        let cornerSamples = [0, max(0, (pixelW - 1) * 4), max(0, ((pixelH - 1) * pixelW) * 4)]
        let cornerLums = cornerSamples.map { off -> Int in
            (Int(pixels[off]) * 299 + Int(pixels[off + 1]) * 587 + Int(pixels[off + 2]) * 114) / 1000
        }.sorted()
        let bgLum = cornerLums[cornerLums.count / 2]

        // Measure 2px outer vertical strips across middle 80% of rendered height
        let bodyStartY = Int(Double(pixelH) * 0.10)
        let bodyEndY = max(bodyStartY + 1, Int(Double(pixelH) * 0.90))
        var leftActive = 0
        var rightActive = 0
        var rowCount = 0
        for y in bodyStartY..<bodyEndY {
            let rowOff = y * bytesPerRow
            let lLum = (Int(pixels[rowOff]) * 299 + Int(pixels[rowOff + 1]) * 587 + Int(pixels[rowOff + 2]) * 114) / 1000
            let rOff = rowOff + max(0, (pixelW - 1) * 4)
            let rLum = (Int(pixels[rOff]) * 299 + Int(pixels[rOff + 1]) * 587 + Int(pixels[rOff + 2]) * 114) / 1000
            if abs(lLum - bgLum) > 28 { leftActive += 1 }
            if abs(rLum - bgLum) > 28 { rightActive += 1 }
            rowCount += 1
        }
        let leftRatio = rowCount > 0 ? Double(leftActive) / Double(rowCount) : 0.0
        let rightRatio = rowCount > 0 ? Double(rightActive) / Double(rowCount) : 0.0

        // Unclipped rendered width exceeding proposed viewport width indicates horizontal viewport bleed
        let widthBleed = renderedWidthPt > profile.width + 1.0
        let edgeBleed = widthBleed || leftRatio > 0.35 || rightRatio > 0.35

        return HigRenderMetrics(
            renderedWidthPt: renderedWidthPt,
            renderedHeightPt: renderedHeightPt,
            pixelWidth: pixelW,
            pixelHeight: pixelH,
            luminanceBuckets: buckets.count,
            luminanceContrastRange: maxLum - minLum,
            hasEdgeBleed: edgeBleed,
            leftEdgeActivity: leftRatio,
            rightEdgeActivity: rightRatio
        )
    }

    /// Hosts `view` inside a real `NSHostingView` + offscreen `NSWindow` and collects every
    /// measured interactive control's laid-out `CGRect` via `HigTouchTargetFramesKey`.
    /// Asserts Apple HIG `>= 44pt` touch-target minimum width & height, zero horizontal viewport
    /// bleed (`[0, profile.width]`), and pairwise zero sibling overlap!
    @discardableResult
    static func auditInteractiveTargets<V: View>(
        _ view: V,
        profile: HigViewportProfile,
        label: String,
        minExpectedButtons: Int
    ) -> [String: CGRect] {
        #if canImport(AppKit)
        var capturedRects: [HigTouchTargetRect] = []
        let hosted = view
            .frame(width: profile.width, alignment: .topLeading)
            .coordinateSpace(name: "selfware_hig_audit_root")
            .onPreferenceChange(HigTouchTargetFramesKey.self) { rects in
                capturedRects = rects
            }
            .environment(\.dynamicTypeSize, profile.dynamicTypeSize)
            .environment(\.layoutDirection, profile.layoutDirection)
            .environment(\.colorScheme, profile.colorScheme)

        _ = NSApplication.shared
        let hostingView = NSHostingView(rootView: hosted)
        let measureHeight = max(profile.height, 2600)
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: profile.width, height: measureHeight),
            styleMask: [.borderless],
            backing: .buffered,
            defer: false
        )
        window.contentView = hostingView
        hostingView.frame = NSRect(x: 0, y: 0, width: profile.width, height: measureHeight)
        window.displayIfNeeded()
        window.layoutIfNeeded()
        hostingView.layoutSubtreeIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.03))

        let fitted = hostingView.fittingSize
        XCTAssertLessThanOrEqual(
            fitted.width,
            profile.width + 1.5,
            "\(label) [\(profile.name)]: SwiftUI fittingSize.width (\(fitted.width)pt) bleeds past viewport width \(profile.width)pt"
        )

        let finalHeight = max(profile.height, fitted.height + 24)
        window.setContentSize(NSSize(width: profile.width, height: finalHeight))
        hostingView.frame = NSRect(x: 0, y: 0, width: profile.width, height: finalHeight)
        window.displayIfNeeded()
        window.layoutIfNeeded()
        hostingView.layoutSubtreeIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.03))

        // Deduplicate by id (keeping latest measured frame)
        var byId: [String: CGRect] = [:]
        for item in capturedRects where item.frame.width > 0 || item.frame.height > 0 {
            byId[item.id] = item.frame
        }
        let discoveredButtons = byId.map { (id: $0.key, frame: $0.value) }.sorted { $0.id < $1.id }

        for entry in discoveredButtons {
            XCTAssertGreaterThanOrEqual(
                entry.frame.width,
                minimumTouchTargetPt - 0.5,
                "\(label) [\(profile.name)]: button '\(entry.id)' width \(entry.frame.width)pt < 44pt Apple HIG minimum (frame=\(entry.frame))"
            )
            XCTAssertGreaterThanOrEqual(
                entry.frame.height,
                minimumTouchTargetPt - 0.5,
                "\(label) [\(profile.name)]: button '\(entry.id)' height \(entry.frame.height)pt < 44pt Apple HIG minimum (frame=\(entry.frame))"
            )
            XCTAssertGreaterThanOrEqual(
                entry.frame.minX,
                -1.0,
                "\(label) [\(profile.name)]: button '\(entry.id)' bleeds past leading viewport edge (\(entry.frame.minX) < 0)"
            )
            XCTAssertLessThanOrEqual(
                entry.frame.maxX,
                profile.width + 1.0,
                "\(label) [\(profile.name)]: button '\(entry.id)' bleeds past trailing viewport edge (\(entry.frame.maxX) > \(profile.width))"
            )
        }

        // Pairwise zero sibling overlap across discovered interactive targets
        for i in 0..<discoveredButtons.count {
            for j in (i + 1)..<discoveredButtons.count {
                let a = discoveredButtons[i]
                let b = discoveredButtons[j]
                let overlaps = a.frame.minX < b.frame.maxX - 0.5
                    && a.frame.maxX > b.frame.minX + 0.5
                    && a.frame.minY < b.frame.maxY - 0.5
                    && a.frame.maxY > b.frame.minY + 0.5
                XCTAssertFalse(
                    overlaps,
                    "\(label) [\(profile.name)]: interactive sibling overlap between '\(a.id)' (\(a.frame)) and '\(b.id)' (\(b.frame))"
                )
            }
        }

        XCTAssertGreaterThanOrEqual(
            discoveredButtons.count,
            minExpectedButtons,
            "\(label) [\(profile.name)]: expected at least \(minExpectedButtons) interactive targets, found \(discoveredButtons.count)"
        )
        window.contentView = nil
        return byId
        #else
        return [:]
        #endif
    }
}

// MARK: - Test Suite

final class VisualGuidelineAndVfsTests: XCTestCase {

    // MARK: - 1. SovereignVfsSafeViewerRouter (All 3 Tiers + Traversal + .env Blocking)

    func testSovereignVfsSafeViewerRouterCoversAllThreeTiersAndBlocksUnsafePaths() {
        // Tier 1: Native In-Process Sovereign Viewers (0 B egress, JS disabled)
        let tier1Cases: [(String, SovereignVfsViewerKind, Bool)] = [
            ("src/main.rs", .codeDiffViewer, false),
            ("Sources/App.swift", .codeDiffViewer, false),
            ("patches/fix.diff", .codeDiffViewer, false),
            ("docs/README.md", .codeDiffViewer, false),
            ("data/expenses_2026.csv", .csvTableViewer, false),
            ("data/metrics.tsv", .csvTableViewer, false),
            ("reports/audit_summary.pdf", .pdfKitJsDisabledViewer, false),
            ("receipts/coffee.png", .imageExifScrubViewer, true),
            ("photos/scan.HEIC", .imageExifScrubViewer, true),
            ("photos/receipt.jpeg", .imageExifScrubViewer, true),
            ("exports/workspace_backup.zip", .safeZipInspectViewer, false),
            ("exports/signed_bundle.swzip", .safeZipInspectViewer, false),
            ("notes/voice_memo.m4a", .audioOfflineViewer, false),
            ("notes/clip.wav", .audioOfflineViewer, false),
        ]

        for (path, expectedViewer, expectedExifScrub) in tier1Cases {
            let decision = SovereignVfsSafeViewerRouter.classify(path: path)
            XCTAssertEqual(decision.viewer, expectedViewer, "Unexpected viewer for '\(path)'")
            XCTAssertEqual(decision.tier, .tier1NativeSovereign, "Expected Tier 1 for '\(path)'")
            XCTAssertTrue(decision.allowedInSandbox, "Tier 1 must be allowed in sandbox for '\(path)'")
            XCTAssertFalse(decision.requiresEgressWarning, "Tier 1 must not need external egress warning for '\(path)'")
            XCTAssertTrue(decision.javascriptDisabled, "JavaScript must always be disabled for '\(path)'")
            XCTAssertEqual(decision.exifScrubRequired, expectedExifScrub, "EXIF scrub flag mismatch for '\(path)'")
            XCTAssertNil(decision.blockedReason)
            XCTAssertEqual(decision.cloudEgressBytes, 0)
        }

        // Tier 2: Office documents -> QuickLook ONLY with explicit Egress Warning
        let tier2Cases = [
            "docs/proposal.docx",
            "finance/budget.xlsx",
            "slides/deck.pptx",
            "docs/memo.rtf",
            "apple/report.pages",
        ]
        for path in tier2Cases {
            let decision = SovereignVfsSafeViewerRouter.classify(path: path)
            XCTAssertEqual(decision.viewer, .quickLookWithEgressWarning, "Expected QuickLookWithEgressWarning for '\(path)'")
            XCTAssertEqual(decision.tier, .tier2ExternalWithEgressWarning)
            XCTAssertFalse(decision.allowedInSandbox)
            XCTAssertTrue(decision.requiresEgressWarning)
            XCTAssertNil(decision.blockedReason)
            XCTAssertEqual(decision.cloudEgressBytes, 0)
        }

        // Tier 3: Hard-Blocked executables, scripts, HTML/SVG, .env/secrets, path traversal
        let tier3Cases = [
            "builds/app.ipa",
            "builds/android.apk",
            "scripts/deploy.sh",
            "scripts/init.zsh",
            "bin/installer.exe",
            "bin/lib.dll",
            "web/index.html",
            "web/phish.htm",
            "icons/vector.svg",
            ".env",
            ".env.local",
            "config/.env.production",
            "keys/signing.pem",
            "keys/vault.key",
            "keys/id_rsa",
            "keys/recovery.swpq1",
            "../etc/passwd",
            "notes/../../secret.txt",
            "notes/%2e%2e/secret.md",
            "/etc/hosts",
            "~/.ssh/id_ed25519",
            "sub\\..\\escape.md",
            "notes/null\0byte.md",
            "",
            "mystery.unknownext",
        ]
        for path in tier3Cases {
            let decision = SovereignVfsSafeViewerRouter.classify(path: path)
            XCTAssertEqual(decision.viewer, .hardBlocked, "Expected HardBlocked for '\(path)'")
            XCTAssertEqual(decision.tier, .tier3HardBlocked)
            XCTAssertFalse(decision.allowedInSandbox)
            XCTAssertFalse(decision.requiresEgressWarning)
            XCTAssertNotNil(decision.blockedReason, "HardBlocked decision must provide a typed blockedReason for '\(path)'")
            XCTAssertEqual(decision.cloudEgressBytes, 0)
        }
    }

    func testSecurityScopedReadOnlyAccessHelperExecutesCleanly() throws {
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("selfware-vfs-scope-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        let fileURL = tempDir.appendingPathComponent("notes.md")
        try Data("# Sovereign Notes".utf8).write(to: fileURL)

        let contents = try SovereignVfsSafeViewerRouter.withSecurityScopedReadOnlyAccess(url: fileURL) { url in
            try String(contentsOf: url, encoding: .utf8)
        }
        XCTAssertEqual(contents, "# Sovereign Notes")
    }

    // MARK: - 2. WorkspaceSharePackage Validation & ShareLink Payload Builder

    func testWorkspaceSharePackageValidatesBundleBuildsSummaryAndRejectsViolations() throws {
        let tempRoot = FileManager.default.temporaryDirectory
            .appendingPathComponent("selfware-share-test-\(UUID().uuidString)", isDirectory: true)
        let exportsDir = tempRoot.appendingPathComponent("exports", isDirectory: true)
        try FileManager.default.createDirectory(at: exportsDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: tempRoot) }

        // Write a real minimal ZIP header (`PK\x03\x04`) into `/exports/`
        let swzipURL = exportsDir.appendingPathComponent("travel_kit_v2.swzip")
        var zipBytes = Data([0x50, 0x4B, 0x03, 0x04])
        zipBytes.append(Data(repeating: 0x41, count: 4096))
        try zipBytes.write(to: swzipURL)

        let pkg = try WorkspaceSharePackage(
            validatedBundleURL: swzipURL,
            workspaceId: "travel_kit",
            fileCount: 7,
            byteSize: UInt64(zipBytes.count),
            mlDsa65SignaturePrefix: "a9f4c20e8811dd33ff001234",
            dlpClean: true,
            dlpFindingsCount: 0,
            cloudEgressBytes: 0,
            exportsRootDirectory: exportsDir,
            verifyOnDiskZipHeader: true
        )

        XCTAssertTrue(pkg.isReadyToShare)
        XCTAssertEqual(pkg.sovereignBadgeLabel, "DLP Clean · 0 B Cloud Egress")
        XCTAssertEqual(pkg.signatureSummaryLabel, "ML-DSA-65 · a9f4c20e8811dd33…")
        XCTAssertTrue(pkg.preShareSummaryText.contains("7 files"))
        XCTAssertTrue(pkg.preShareSummaryText.contains("ML-DSA-65"))
        XCTAssertTrue(pkg.preShareSummaryText.contains("DLP Clean · 0 B Cloud Egress"))

        let payload = try pkg.buildShareLinkPayload()
        XCTAssertEqual(payload.bundleURL, swzipURL.standardizedFileURL)
        XCTAssertEqual(payload.utTypeIdentifier, "design.selfware.swzip")
        XCTAssertEqual(payload.cloudEgressBytes, 0)
        XCTAssertTrue(payload.subject.contains("travel_kit"))

        // Reject files outside `/exports/`
        let outsideURL = tempRoot.appendingPathComponent("leak.zip")
        XCTAssertThrowsError(
            try WorkspaceSharePackage(
                validatedBundleURL: outsideURL,
                workspaceId: "leak",
                fileCount: 1,
                byteSize: 512,
                mlDsa65SignaturePrefix: "deadbeef",
                exportsRootDirectory: exportsDir
            )
        ) { err in
            guard case WorkspaceShareError.outsideExportsSandbox = err else {
                return XCTFail("Expected outsideExportsSandbox, got \(err)")
            }
        }

        // Reject path traversal
        let traversalURL = URL(fileURLWithPath: "\(exportsDir.path)/../vault/secret.zip")
        XCTAssertThrowsError(
            try WorkspaceSharePackage(
                validatedBundleURL: traversalURL,
                workspaceId: "bad",
                fileCount: 1,
                byteSize: 512,
                mlDsa65SignaturePrefix: "deadbeef"
            )
        ) { err in
            guard case WorkspaceShareError.pathTraversalDetected = err else {
                return XCTFail("Expected pathTraversalDetected, got \(err)")
            }
        }

        // Reject `.env` / secret filenames even with `.zip` suffix
        let envZipURL = exportsDir.appendingPathComponent(".env.production.zip")
        XCTAssertThrowsError(
            try WorkspaceSharePackage(
                validatedBundleURL: envZipURL,
                workspaceId: "bad",
                fileCount: 1,
                byteSize: 512,
                mlDsa65SignaturePrefix: "deadbeef",
                exportsRootDirectory: exportsDir
            )
        ) { err in
            guard case WorkspaceShareError.forbiddenSecretFilename = err else {
                return XCTFail("Expected forbiddenSecretFilename, got \(err)")
            }
        }

        // Reject non-zip extension
        let shURL = exportsDir.appendingPathComponent("run.sh")
        XCTAssertThrowsError(
            try WorkspaceSharePackage(
                validatedBundleURL: shURL,
                workspaceId: "bad",
                fileCount: 1,
                byteSize: 512,
                mlDsa65SignaturePrefix: "deadbeef",
                exportsRootDirectory: exportsDir
            )
        ) { err in
            guard case WorkspaceShareError.unsupportedBundleExtension = err else {
                return XCTFail("Expected unsupportedBundleExtension, got \(err)")
            }
        }

        // Reject DLP-dirty package
        XCTAssertThrowsError(
            try WorkspaceSharePackage(
                validatedBundleURL: swzipURL,
                workspaceId: "dirty",
                fileCount: 3,
                byteSize: 1024,
                mlDsa65SignaturePrefix: "deadbeef",
                dlpClean: false,
                dlpFindingsCount: 2,
                exportsRootDirectory: exportsDir
            )
        ) { err in
            guard case WorkspaceShareError.dlpViolationBlocked = err else {
                return XCTFail("Expected dlpViolationBlocked, got \(err)")
            }
        }

        // Reject non-zero cloud egress
        XCTAssertThrowsError(
            try WorkspaceSharePackage(
                validatedBundleURL: swzipURL,
                workspaceId: "egress",
                fileCount: 3,
                byteSize: 1024,
                mlDsa65SignaturePrefix: "deadbeef",
                dlpClean: true,
                dlpFindingsCount: 0,
                cloudEgressBytes: 128,
                exportsRootDirectory: exportsDir
            )
        ) { err in
            guard case WorkspaceShareError.nonZeroCloudEgressBlocked(128) = err else {
                return XCTFail("Expected nonZeroCloudEgressBlocked(128), got \(err)")
            }
        }

        // Reject non-ZIP bytes when verifyOnDiskZipHeader = true
        let fakeZip = exportsDir.appendingPathComponent("fake.zip")
        try Data("NOT_A_ZIP_HEADER".utf8).write(to: fakeZip)
        XCTAssertThrowsError(
            try WorkspaceSharePackage(
                validatedBundleURL: fakeZip,
                workspaceId: "fake",
                fileCount: 1,
                byteSize: 16,
                mlDsa65SignaturePrefix: "deadbeef",
                exportsRootDirectory: exportsDir,
                verifyOnDiskZipHeader: true
            )
        ) { err in
            guard case WorkspaceShareError.invalidZipSignature = err else {
                return XCTFail("Expected invalidZipSignature, got \(err)")
            }
        }
    }

    // MARK: - 3. IosSubstrateApiProbe Live Execution & Canonical JSON Schema

    func testIosSubstrateApiProbeLiveExecutionReturnsCanonicalZeroEgressJson() throws {
        let report = IosSubstrateApiProbe.probeLive()
        let json = try report.toCanonicalJsonString()

        XCTAssertEqual(report.schemaVersion, 1)
        XCTAssertFalse(report.airgapVerified)
        XCTAssertEqual(report.cloudEgressBytes, 0)
        XCTAssertGreaterThan(report.probedAtUnixMs, 1_700_000_000_000)

        // OS floor probe
        XCTAssertTrue(report.os.meetsMinimumIos16Floor, "Host OS must satisfy minimum floor: \(report.os)")
        XCTAssertEqual(report.os.minimumRequiredIosVersion, "16.0")
        XCTAssertFalse(report.os.semanticVersion.isEmpty)

        // Live Vision OCR probe (VNRecognizeTextRequest)
        XCTAssertTrue(report.visionOcr.available, "Apple Vision VNRecognizeTextRequest should be available on Apple host")
        XCTAssertGreaterThan(report.visionOcr.supportedFastLanguageCount, 0)

        // Offline Speech probe (always blocks cloud fallback)
        XCTAssertTrue(report.offlineSpeech.cloudFallbackBlocked)
        XCTAssertFalse(report.offlineSpeech.currentLocaleIdentifier.isEmpty)
        XCTAssertFalse(report.offlineSpeech.status.isEmpty)

        // Metal GPU probe on Apple Silicon / macOS host
        XCTAssertTrue(report.metalGpu.available, "MTLCreateSystemDefaultDevice should resolve on macOS/iOS Apple host")
        XCTAssertFalse(report.metalGpu.deviceName.isEmpty)

        // Biometrics, CoreNFC, Barometer, Share/Bookmark honest statuses
        XCTAssertFalse(report.biometrics.status.isEmpty)
        XCTAssertFalse(report.coreNfc.status.isEmpty)
        XCTAssertFalse(report.barometer.status.isEmpty)
        XCTAssertTrue(report.shareAndBookmarks.swiftUiShareLinkSupported)
        XCTAssertTrue(report.shareAndBookmarks.securityScopedBookmarkSupported)
        XCTAssertTrue(report.shareAndBookmarks.exportsSandboxEnforced)

        // Round-trip canonical JSON decoding
        let decoded = try JSONDecoder().decode(IosSubstrateApiProbeReport.self, from: Data(json.utf8))
        XCTAssertEqual(decoded, report)
        XCTAssertTrue(json.contains("\"cloud_egress_bytes\":0"))
        XCTAssertTrue(json.contains("\"airgap_verified\":false"))
        XCTAssertTrue(json.contains("\"vision_ocr\":"))
        XCTAssertTrue(json.contains("\"offline_speech\":"))
        XCTAssertTrue(json.contains("\"metal_gpu\":"))
        XCTAssertTrue(json.contains("\"core_nfc\":"))
        XCTAssertTrue(json.contains("\"barometer\":"))
        XCTAssertTrue(json.contains("\"share_and_bookmarks\":"))

        print("[IosSubstrateApiProbe] \(json)")
    }

    // MARK: - 4. WCAG 2.1 AA Contrast Audit across SelfwarePalette (Light & Dark)

    func testWcag21AaContrastMathAcrossAllSubstrateUiTokens() {
        let lightTextPrimary = HexColor(red: 0.059, green: 0.090, blue: 0.165, hex: "#0F172A")
        let darkTextPrimary = HexColor(red: 0.945, green: 0.961, blue: 0.976, hex: "#F1F5F9")
        let white = HexColor(red: 1.0, green: 1.0, blue: 1.0, hex: "#FFFFFF")
        let criticalFill = HexColor(red: 0.745, green: 0.071, blue: 0.235, hex: "#BE123C")
        let primaryCobaltFill = HexColor(red: 0.114, green: 0.306, blue: 0.847, hex: "#1D4ED8")
        let verifiedEmeraldFill = HexColor(red: 0.024, green: 0.373, blue: 0.275, hex: "#065F46")

        let lightSurfaces = [
            ("lightCanvas", SelfwarePalette.lightCanvasHex),
            ("lightPanel", SelfwarePalette.lightPanelHex),
            ("lightPanelAlt", SelfwarePalette.lightPanelAltHex),
        ]
        for (surfaceName, bg) in lightSurfaces {
            XCTAssertGreaterThanOrEqual(
                AppleHigVisualValidator.wcagContrastRatio(lightTextPrimary, over: bg), 4.5,
                "lightTextPrimary on \(surfaceName) failed WCAG AA"
            )
            XCTAssertGreaterThanOrEqual(
                AppleHigVisualValidator.wcagContrastRatio(SelfwarePalette.lightTextMutedHex, over: bg), 4.5,
                "lightTextMutedHex on \(surfaceName) failed WCAG AA"
            )
            XCTAssertGreaterThanOrEqual(
                AppleHigVisualValidator.wcagContrastRatio(SelfwarePalette.lightChromeAccentInkHex, over: bg), 4.5,
                "lightChromeAccentInkHex on \(surfaceName) failed WCAG AA"
            )
            XCTAssertGreaterThanOrEqual(
                AppleHigVisualValidator.wcagContrastRatio(SelfwarePalette.lightStatusVerifiedInkHex, over: bg), 4.5,
                "lightStatusVerifiedInkHex on \(surfaceName) failed WCAG AA"
            )
            XCTAssertGreaterThanOrEqual(
                AppleHigVisualValidator.wcagContrastRatio(SelfwarePalette.lightStatusBlockedInkHex, over: bg), 4.5,
                "lightStatusBlockedInkHex on \(surfaceName) failed WCAG AA"
            )
            XCTAssertGreaterThanOrEqual(
                AppleHigVisualValidator.wcagContrastRatio(SelfwarePalette.lightStatusPartialInkHex, over: bg), 4.5,
                "lightStatusPartialInkHex on \(surfaceName) failed WCAG AA"
            )
        }

        // Composite 14% badge tint backgrounds in Light mode (HonestStatusBadge)
        let lightBadgePairs: [(String, HexColor, HexColor)] = [
            ("verifiedBadge", SelfwarePalette.lightStatusVerifiedInkHex, SelfwarePalette.lightStatusVerifiedHex),
            ("blockedBadge", SelfwarePalette.lightStatusBlockedInkHex, SelfwarePalette.lightStatusBlockedHex),
            ("infoBadge", SelfwarePalette.lightChromeAccentInkHex, SelfwarePalette.lightChromeAccentHex),
            ("partialBadge", SelfwarePalette.lightStatusPartialInkHex, HexColor(red: 0.851, green: 0.467, blue: 0.024, hex: "#D97706")),
        ]
        for (name, ink, tint) in lightBadgePairs {
            let compositeBg = AppleHigVisualValidator.compositeOver(tint, alpha: 0.14, bg: SelfwarePalette.lightPanelHex)
            let ratio = AppleHigVisualValidator.wcagContrastRatio(ink, over: compositeBg)
            XCTAssertGreaterThanOrEqual(ratio, 4.5, "Light \(name) failed WCAG AA on 14% tint (ratio=\(ratio))")
        }

        // Dark mode surfaces
        let darkSurfaces = [
            ("darkCanvas", SelfwarePalette.darkCanvasHex),
            ("darkPanel", SelfwarePalette.darkPanelHex),
            ("darkPanelAlt", SelfwarePalette.darkPanelAltHex),
        ]
        for (surfaceName, bg) in darkSurfaces {
            XCTAssertGreaterThanOrEqual(
                AppleHigVisualValidator.wcagContrastRatio(darkTextPrimary, over: bg), 4.5,
                "darkTextPrimary on \(surfaceName) failed WCAG AA"
            )
            XCTAssertGreaterThanOrEqual(
                AppleHigVisualValidator.wcagContrastRatio(SelfwarePalette.darkTextMutedHex, over: bg), 4.5,
                "darkTextMutedHex on \(surfaceName) failed WCAG AA"
            )
            XCTAssertGreaterThanOrEqual(
                AppleHigVisualValidator.wcagContrastRatio(SelfwarePalette.darkChromeAccentHex, over: bg), 4.5,
                "darkChromeAccentHex on \(surfaceName) failed WCAG AA"
            )
            XCTAssertGreaterThanOrEqual(
                AppleHigVisualValidator.wcagContrastRatio(SelfwarePalette.darkStatusVerifiedHex, over: bg), 4.5,
                "darkStatusVerifiedHex on \(surfaceName) failed WCAG AA"
            )
            XCTAssertGreaterThanOrEqual(
                AppleHigVisualValidator.wcagContrastRatio(SelfwarePalette.darkStatusBlockedHex, over: bg), 4.5,
                "darkStatusBlockedHex on \(surfaceName) failed WCAG AA"
            )
            XCTAssertGreaterThanOrEqual(
                AppleHigVisualValidator.wcagContrastRatio(SelfwarePalette.darkStatusPartialHex, over: bg), 4.5,
                "darkStatusPartialHex on \(surfaceName) failed WCAG AA"
            )
        }

        // Primary & destructive CTA button fills with white foreground text
        XCTAssertGreaterThanOrEqual(AppleHigVisualValidator.wcagContrastRatio(white, over: primaryCobaltFill), 4.5)
        XCTAssertGreaterThanOrEqual(AppleHigVisualValidator.wcagContrastRatio(white, over: criticalFill), 4.5)
        XCTAssertGreaterThanOrEqual(AppleHigVisualValidator.wcagContrastRatio(white, over: verifiedEmeraldFill), 4.5)
    }

    // MARK: - 5. Automated Apple HIG Visual Positioning & Guideline Audit (Compact, Flagship, Tablet, AX4, RTL)

    private var higAuditProfiles: [HigViewportProfile] {
        [
            HigViewportProfile(
                name: "compact_375x667_light",
                width: 375,
                height: 667,
                dynamicTypeSize: .large,
                layoutDirection: .leftToRight,
                colorScheme: .light
            ),
            HigViewportProfile(
                name: "flagship_393x852_dark",
                width: 393,
                height: 852,
                dynamicTypeSize: .large,
                layoutDirection: .leftToRight,
                colorScheme: .dark
            ),
            HigViewportProfile(
                name: "tablet_1024x768_light",
                width: 1024,
                height: 768,
                dynamicTypeSize: .large,
                layoutDirection: .leftToRight,
                colorScheme: .light
            ),
            HigViewportProfile(
                name: "compact_375x667_AX4_DynamicType",
                width: 375,
                height: 667,
                dynamicTypeSize: .accessibility4, // equivalent to ContentSizeCategory.accessibilityExtraExtraLarge
                layoutDirection: .leftToRight,
                colorScheme: .light
            ),
            HigViewportProfile(
                name: "compact_375x667_RTL",
                width: 375,
                height: 667,
                dynamicTypeSize: .large,
                layoutDirection: .rightToLeft,
                colorScheme: .light
            ),
        ]
    }

    @MainActor
    func testAppleHigAuditForClarificationSheetStandardAndBiometricAcrossAllProfiles() throws {
        let biometric = HigAuditFaceIdDouble()

        let standardPayload = VoiceClarificationPayload(
            domain: "currency",
            question: "Which default currency should your offline expense tracker use?",
            options: ["USD ($)", "EUR (€)", "GBP (£)", "JPY (¥)"],
            riskLevel: "low",
            requiresBiometric: false,
            dismissible: true,
            confirmationNonce: "swconf_hig_0123456789",
            pendingTool: "create_micro_app",
            pendingTarget: "expense_tracker"
        )

        let criticalPayload = VoiceClarificationPayload(
            domain: "destructive_confirm",
            question: "Permanently shred the encrypted local vault and post-quantum keys?",
            options: ["Shred Local Vault", "Export Recovery Kit First"],
            riskLevel: "critical",
            requiresBiometric: true,
            dismissible: false,
            confirmationNonce: "swbio_hig_9f8e7d6c5b4a",
            pendingTool: "shred_pq_identity",
            pendingTarget: "did:swpq1:a4f9...c812"
        )

        for profile in higAuditProfiles {
            let stdView = ClarificationSheetView(
                payload: standardPayload,
                accentColor: SelfwarePalette.chromeAccent,
                biometricService: biometric,
                scrollable: false,
                onSelectOption: { _, _ in },
                onCancel: {}
            )
            .background(SelfwarePalette.panel)

            let stdMetrics = try AppleHigVisualValidator.renderAndMeasure(
                stdView,
                profile: profile,
                label: "ClarificationSheetView(standard)"
            )
            XCTAssertGreaterThanOrEqual(stdMetrics.luminanceBuckets, 4, "Standard ClarificationSheet blank on \(profile.name)")
            XCTAssertGreaterThanOrEqual(stdMetrics.luminanceContrastRange, 50, "Standard ClarificationSheet low contrast on \(profile.name)")
            XCTAssertLessThanOrEqual(stdMetrics.renderedWidthPt, profile.width + 1.0, "Standard ClarificationSheet horizontal viewport bleed on \(profile.name)")
            XCTAssertFalse(stdMetrics.hasEdgeBleed, "Standard ClarificationSheet edge bleed on \(profile.name) (L=\(stdMetrics.leftEdgeActivity), R=\(stdMetrics.rightEdgeActivity))")

            let stdTargets = AppleHigVisualValidator.auditInteractiveTargets(
                stdView,
                profile: profile,
                label: "ClarificationSheetView(standard)",
                minExpectedButtons: 5 // 4 option pills + dismiss button
            )
            if profile.name == "compact_375x667_light", let dismiss = stdTargets["v44_clarify_dismiss"] {
                XCTAssertGreaterThan(dismiss.minX, 240, "LTR dismiss button should be trailing on 375pt")
            }
            if profile.name == "compact_375x667_RTL", let dismiss = stdTargets["v44_clarify_dismiss"] {
                XCTAssertLessThan(dismiss.minX, 120, "RTL dismiss button should mirror to leading side on 375pt")
            }

            let bioView = ClarificationSheetView(
                payload: criticalPayload,
                accentColor: SelfwarePalette.statusBlocked,
                biometricService: biometric,
                scrollable: false,
                onSelectOption: { _, _ in },
                onCancel: {}
            )
            .background(SelfwarePalette.panel)

            let bioMetrics = try AppleHigVisualValidator.renderAndMeasure(
                bioView,
                profile: profile,
                label: "ClarificationSheetView(biometric)"
            )
            XCTAssertGreaterThanOrEqual(bioMetrics.luminanceBuckets, 4, "Biometric ClarificationSheet blank on \(profile.name)")
            XCTAssertGreaterThanOrEqual(bioMetrics.luminanceContrastRange, 50, "Biometric ClarificationSheet low contrast on \(profile.name)")
            XCTAssertLessThanOrEqual(bioMetrics.renderedWidthPt, profile.width + 1.0, "Biometric ClarificationSheet horizontal viewport bleed on \(profile.name)")
            XCTAssertFalse(bioMetrics.hasEdgeBleed, "Biometric ClarificationSheet edge bleed on \(profile.name) (L=\(bioMetrics.leftEdgeActivity), R=\(bioMetrics.rightEdgeActivity))")

            _ = AppleHigVisualValidator.auditInteractiveTargets(
                bioView,
                profile: profile,
                label: "ClarificationSheetView(biometric)",
                minExpectedButtons: 4 // 2 options + Cancel + Confirm
            )
        }
    }

    @MainActor
    func testAppleHigAuditForPqSovereignWalletViewAcrossAllProfiles() throws {
        let biometric = HigAuditFaceIdDouble()
        let identity = PqDeviceIdentityPublicModel(
            version: 2,
            kem_algorithm: "ML-KEM-768",
            sig_algorithm: "ML-DSA-65",
            aead_algorithm: "AES-256-GCM",
            recovery_fingerprint_hex: "a1b2c3d4e5f60718293a4b5c6d7e8f90",
            did_swpq1: "did:swpq1:a1b2c3d4e5f60718293a4b5c6d7e8f90",
            kem_public_key_sha256: "11223344556677889900aabbccddeeff",
            dsa_public_key_sha256: "ffeeddccbbaa00998877665544332211",
            kem_public_key_hex: "",
            dsa_public_key_hex: "",
            kem_public_key_bytes: 1184,
            dsa_public_key_bytes: 1952,
            cloud_bytes_sent: 0
        )
        let actions = PqSovereignWalletActions(
            onLoadIdentity: { identity },
            onExportRecoveryKey: { _ in throw SelfwareCoreError.backendError("stub") },
            onSplitShamirShares: { _, _, _ in throw SelfwareCoreError.backendError("stub") },
            onDecodeShamirShare: { _ in throw SelfwareCoreError.backendError("stub") },
            onReconstructShamirShares: { _, _ in identity },
            onApprovePreparedIntent: { _, _ in "ok" },
            onToggleBurnableSession: { VaultSecurityPayload(op: "security_status", burnableActive: $0) },
            onBurnSessionNow: { VaultSecurityPayload(op: "wipe_ephemeral_session", burnableActive: false) },
            onShredIdentity: { _ in throw SelfwareCoreError.backendError("stub") }
        )

        for profile in higAuditProfiles {
            let walletView = PqSovereignWalletView(
                actions: actions,
                biometricService: biometric,
                initialIdentity: identity,
                pendingWalletIntent: nil,
                initialVaultSecurity: VaultSecurityPayload(
                    op: "security_status",
                    status: "security_status_ok",
                    burnableActive: false,
                    pqIdentity: identity,
                    cloudEgressBytes: 0
                ),
                scrollable: false,
                onClose: {}
            )
            .background(SelfwarePalette.canvas)

            let metrics = try AppleHigVisualValidator.renderAndMeasure(
                walletView,
                profile: profile,
                label: "PqSovereignWalletView"
            )
            XCTAssertGreaterThanOrEqual(metrics.luminanceBuckets, 5, "PqSovereignWalletView blank on \(profile.name)")
            XCTAssertGreaterThanOrEqual(metrics.luminanceContrastRange, 60, "PqSovereignWalletView low contrast on \(profile.name)")
            XCTAssertLessThanOrEqual(metrics.renderedWidthPt, profile.width + 1.0, "PqSovereignWalletView horizontal viewport bleed on \(profile.name)")
            XCTAssertFalse(metrics.hasEdgeBleed, "PqSovereignWalletView edge bleed on \(profile.name) (L=\(metrics.leftEdgeActivity), R=\(metrics.rightEdgeActivity))")

            _ = AppleHigVisualValidator.auditInteractiveTargets(
                walletView,
                profile: profile,
                label: "PqSovereignWalletView",
                minExpectedButtons: 10 // Done, Copy DID, Reveal, 2 Shamir tabs, 2 presets, 4 steppers, Split, Toggle, Shred
            )
        }
    }

    @MainActor
    func testAppleHigAuditForChainExecutionTimelineCardAcrossAllProfiles() throws {
        let chain = ChainedVoiceDispatchResult(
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
            rollbackSnapshotId: "chain_snap_hig_001",
            canRollback: true,
            rollbackTargets: [
                ChainRollbackTarget(
                    kind: "micro_app_version",
                    workspaceId: nil,
                    targetRef: "HEAD~1",
                    appId: "travel_offline_kit",
                    targetVersion: 1,
                    createdInChain: true
                ),
            ],
            spokenReply: "Built Travel Offline Kit and applied night recovery.",
            inferenceMode: .offlineDeterministic,
            cloudEgressBytes: 0,
            rollbackState: .available
        )

        for profile in higAuditProfiles {
            let cardView = VStack(spacing: 0) {
                ChainExecutionTimelineCard(
                    chain: chain,
                    accentColor: SelfwarePalette.chromeAccent,
                    onAtomicRollback: { _ in },
                    onDismiss: {}
                )
                .padding(16)
            }
            .background(SelfwarePalette.canvas)

            let metrics = try AppleHigVisualValidator.renderAndMeasure(
                cardView,
                profile: profile,
                label: "ChainExecutionTimelineCard"
            )
            XCTAssertGreaterThanOrEqual(metrics.luminanceBuckets, 5, "ChainExecutionTimelineCard blank on \(profile.name)")
            XCTAssertGreaterThanOrEqual(metrics.luminanceContrastRange, 55, "ChainExecutionTimelineCard low contrast on \(profile.name)")
            XCTAssertLessThanOrEqual(metrics.renderedWidthPt, profile.width + 1.0, "ChainExecutionTimelineCard horizontal viewport bleed on \(profile.name)")
            XCTAssertFalse(metrics.hasEdgeBleed, "ChainExecutionTimelineCard edge bleed on \(profile.name) (L=\(metrics.leftEdgeActivity), R=\(metrics.rightEdgeActivity))")

            _ = AppleHigVisualValidator.auditInteractiveTargets(
                cardView,
                profile: profile,
                label: "ChainExecutionTimelineCard",
                minExpectedButtons: 3 // Expand/collapse, Dismiss, Atomic Rollback
            )
        }
    }

    @MainActor
    func testAppleHigAuditForWorkspaceShareSummaryCard() throws {
        let bundleURL = URL(fileURLWithPath: "/tmp/selfware/exports/travel_kit.swzip")
        let pkg = try WorkspaceSharePackage(
            validatedBundleURL: bundleURL,
            workspaceId: "travel_kit",
            fileCount: 12,
            byteSize: 48_120,
            mlDsa65SignaturePrefix: "9a8b7c6d5e4f3a2b1c0d",
            dlpClean: true,
            dlpFindingsCount: 0,
            cloudEgressBytes: 0
        )

        for profile in higAuditProfiles {
            let card = VStack(spacing: 0) {
                WorkspaceShareSummaryCard(package: pkg, onConfirmShare: {})
                    .padding(16)
            }
            .background(SelfwarePalette.canvas)

            let metrics = try AppleHigVisualValidator.renderAndMeasure(
                card,
                profile: profile,
                label: "WorkspaceShareSummaryCard"
            )
            XCTAssertGreaterThanOrEqual(metrics.luminanceBuckets, 4)
            XCTAssertLessThanOrEqual(metrics.renderedWidthPt, profile.width + 1.0)
            XCTAssertFalse(metrics.hasEdgeBleed, "WorkspaceShareSummaryCard edge bleed on \(profile.name)")
            _ = AppleHigVisualValidator.auditInteractiveTargets(
                card,
                profile: profile,
                label: "WorkspaceShareSummaryCard",
                minExpectedButtons: 1
            )
        }
    }
}
