import CryptoKit
import Foundation
import LocalAuthentication
import SelfwareCoreBridge
import Speech
import SwiftUI
import UniformTypeIdentifiers
import Vision

#if canImport(Metal)
import Metal
#endif

#if canImport(UIKit)
import UIKit
#endif

#if os(iOS) && canImport(CoreNFC)
import CoreNFC
#endif

#if os(iOS) && canImport(CoreMotion)
import CoreMotion
#endif

// MARK: - 1. Sovereign Workspace Share / Zip Bundle Guard & Pre-Share Summary

/// Typed, fail-closed errors surfaced when validating or exporting a workspace `.zip` / `.swzip` bundle.
public enum WorkspaceShareError: Error, LocalizedError, Equatable, Sendable {
    case emptyPath
    case pathTraversalDetected(String)
    case outsideExportsSandbox(String)
    case forbiddenSecretFilename(String)
    case unsupportedBundleExtension(String)
    case dlpViolationBlocked(String)
    case nonZeroCloudEgressBlocked(UInt64)
    case invalidBundleSize(UInt64)
    case fileMissingOnDisk(String)
    case invalidZipSignature(String)
    case uiKitUnavailableOnHost

    public var errorDescription: String? {
        switch self {
        case .emptyPath:
            return "Workspace export bundle path cannot be empty."
        case .pathTraversalDetected(let path):
            return "Blocked unsafe path traversal or control sequence in export path: '\(path)'."
        case .outsideExportsSandbox(let path):
            return "Blocked export outside sovereign /exports/ sandbox: '\(path)'."
        case .forbiddenSecretFilename(let name):
            return "Blocked sensitive secret/credential filename from outbound share: '\(name)'."
        case .unsupportedBundleExtension(let ext):
            return "Only signed .zip or .swzip workspace bundles may be shared (got '.\(ext)')."
        case .dlpViolationBlocked(let detail):
            return "Outbound share blocked by DLP policy: \(detail)"
        case .nonZeroCloudEgressBlocked(let bytes):
            return "Sovereign local share requires 0 B cloud egress (observed \(bytes) B)."
        case .invalidBundleSize(let bytes):
            return "Workspace bundle size (\(bytes) B) is empty or exceeds the 512 MiB share safety ceiling."
        case .fileMissingOnDisk(let path):
            return "Workspace bundle does not exist on disk: '\(path)'."
        case .invalidZipSignature(let path):
            return "File at '\(path)' does not start with a valid ZIP header (PK\\x03\\x04 / PK\\x05\\x06)."
        case .uiKitUnavailableOnHost:
            return "UIActivityViewController requires iOS UIKit runtime; use SwiftUI ShareLinkPayload on macOS host."
        }
    }
}

/// Cross-platform payload descriptor consumed by SwiftUI `ShareLink` (iOS 16+ / macOS 13+)
/// and iOS `UIActivityViewController` builders (`0 B` Selfware cloud egress).
public struct WorkspaceShareLinkPayload: Equatable, Sendable {
    public let bundleURL: URL
    public let subject: String
    public let message: String
    public let previewTitle: String
    public let utTypeIdentifier: String
    public let cloudEgressBytes: UInt64

    public init(
        bundleURL: URL,
        subject: String,
        message: String,
        previewTitle: String,
        utTypeIdentifier: String,
        cloudEgressBytes: UInt64 = 0
    ) {
        self.bundleURL = bundleURL
        self.subject = subject
        self.message = message
        self.previewTitle = previewTitle
        self.utTypeIdentifier = utTypeIdentifier
        self.cloudEgressBytes = cloudEgressBytes
    }
}

/// Validated sovereign workspace `.zip` / `.swzip` export package ready for pre-share inspection
/// and native iOS Share Sheet / SwiftUI `ShareLink` handoff (`0 B` Selfware cloud egress).
public struct WorkspaceSharePackage: Equatable, Sendable {
    public static let maxAllowedBundleBytes: UInt64 = 512 * 1024 * 1024 // 512 MiB
    public static let allowedExtensions: Set<String> = ["zip", "swzip"]

    public let bundleURL: URL
    public let workspaceId: String
    public let fileCount: Int
    public let byteSize: UInt64
    public let mlDsa65SignaturePrefix: String
    public let dlpClean: Bool
    public let dlpFindingsCount: Int
    public let cloudEgressBytes: UInt64

    /// Honest pre-share DLP / zero-egress badge text (AGENTS.md Rule 3: never claims green/clean
    /// unless DLP verified clean AND cloud egress is strictly 0 B).
    public var sovereignBadgeLabel: String {
        if dlpClean && dlpFindingsCount == 0 && cloudEgressBytes == 0 {
            return "DLP Clean · 0 B Cloud Egress"
        }
        if cloudEgressBytes > 0 {
            return "BLOCKED · \(cloudEgressBytes) B CLOUD EGRESS"
        }
        return "DLP BLOCKED · \(max(1, dlpFindingsCount)) FINDING(S)"
    }

    /// Honest badge level mirroring `sovereignBadgeLabel`.
    public var sovereignBadgeLevel: HonestStatusBadge.Level {
        (dlpClean && dlpFindingsCount == 0 && cloudEgressBytes == 0) ? .verified : .blocked
    }

    /// Honest cryptographic attestation label (`ML-DSA-65` prefix or explicit `UNSIGNED`).
    public var signatureSummaryLabel: String {
        let trimmed = mlDsa65SignaturePrefix.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return "UNSIGNED (NO ML-DSA-65 ATTESTATION)" }
        let prefix = String(trimmed.prefix(16))
        return "ML-DSA-65 · \(prefix)…"
    }

    /// Human-readable formatted bundle size (e.g., `"12.4 KB"` or `"1.8 MB"`).
    public var formattedByteSize: String {
        Self.formatByteCount(byteSize)
    }

    /// Concise pre-share sovereign summary line for UI cards and share metadata.
    public var preShareSummaryText: String {
        "\(workspaceId) · \(fileCount) file\(fileCount == 1 ? "" : "s") · \(formattedByteSize) · \(signatureSummaryLabel) · \(sovereignBadgeLabel)"
    }

    /// True strictly when DLP is clean, findings == 0, and cloud egress == 0 B.
    public var isReadyToShare: Bool {
        dlpClean && dlpFindingsCount == 0 && cloudEgressBytes == 0 && byteSize > 0
    }

    /// Validates a `.zip` / `.swzip` workspace bundle path and constructs an immutable
    /// `WorkspaceSharePackage`.
    ///
    /// - Parameters:
    ///   - bundleURL: Path to the exported `.zip` or `.swzip` archive.
    ///   - workspaceId: Logical workspace identifier shown in the pre-share summary.
    ///   - fileCount: Number of workspace files sealed inside the archive.
    ///   - byteSize: Measured archive size in bytes.
    ///   - mlDsa65SignaturePrefix: Leading hex/base64 characters of the `ML-DSA-65` bundle signature.
    ///   - dlpClean: True only when local DLP scanning found zero secrets/PII leaks.
    ///   - dlpFindingsCount: Number of DLP findings (must be `0` when `dlpClean == true`).
    ///   - cloudEgressBytes: Measured cloud bytes emitted during export (must be `0`).
    ///   - exportsRootDirectory: Optional sandbox root requiring `bundleURL` to live strictly under it.
    ///   - requireExportsPathSegment: When `true` and `exportsRootDirectory == nil`, verifies the
    ///     bundle path resides under an `/exports/` directory segment.
    ///   - verifyOnDiskZipHeader: When `true`, verifies the file exists on disk and starts with ZIP magic bytes.
    public init(
        validatedBundleURL bundleURL: URL,
        workspaceId: String,
        fileCount: Int,
        byteSize: UInt64,
        mlDsa65SignaturePrefix: String,
        dlpClean: Bool = true,
        dlpFindingsCount: Int = 0,
        cloudEgressBytes: UInt64 = 0,
        exportsRootDirectory: URL? = nil,
        requireExportsPathSegment: Bool = true,
        verifyOnDiskZipHeader: Bool = false
    ) throws {
        let rawPath = bundleURL.path
        guard !rawPath.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            throw WorkspaceShareError.emptyPath
        }
        if Self.containsUnsafePathSequence(rawPath) {
            throw WorkspaceShareError.pathTraversalDetected(rawPath)
        }

        let standardized = bundleURL.standardizedFileURL
        let resolvedPath = standardized.path

        if let rootDir = exportsRootDirectory?.standardizedFileURL {
            let rootPrefix = rootDir.path.hasSuffix("/") ? rootDir.path : rootDir.path + "/"
            guard resolvedPath.hasPrefix(rootPrefix) else {
                throw WorkspaceShareError.outsideExportsSandbox(resolvedPath)
            }
        } else if requireExportsPathSegment {
            let components = standardized.pathComponents
            guard components.dropLast().contains(where: { $0.lowercased() == "exports" }) else {
                throw WorkspaceShareError.outsideExportsSandbox(resolvedPath)
            }
        }

        let filename = standardized.lastPathComponent
        if Self.isForbiddenSecretFilename(filename) {
            throw WorkspaceShareError.forbiddenSecretFilename(filename)
        }

        let ext = standardized.pathExtension.lowercased()
        guard Self.allowedExtensions.contains(ext) else {
            throw WorkspaceShareError.unsupportedBundleExtension(ext)
        }

        guard byteSize > 0, byteSize <= Self.maxAllowedBundleBytes else {
            throw WorkspaceShareError.invalidBundleSize(byteSize)
        }

        guard cloudEgressBytes == 0 else {
            throw WorkspaceShareError.nonZeroCloudEgressBlocked(cloudEgressBytes)
        }

        guard dlpClean && dlpFindingsCount == 0 else {
            throw WorkspaceShareError.dlpViolationBlocked(
                "\(max(1, dlpFindingsCount)) sensitive DLP finding(s) must be scrubbed before sharing."
            )
        }

        if verifyOnDiskZipHeader {
            guard FileManager.default.fileExists(atPath: resolvedPath) else {
                throw WorkspaceShareError.fileMissingOnDisk(resolvedPath)
            }
            let handle = try FileHandle(forReadingFrom: standardized)
            defer { try? handle.close() }
            let header = (try? handle.read(upToCount: 4)) ?? Data()
            let isLocalHeader = header.count >= 4 && header[0] == 0x50 && header[1] == 0x4B && header[2] == 0x03 && header[3] == 0x04
            let isEmptyZipHeader = header.count >= 4 && header[0] == 0x50 && header[1] == 0x4B && header[2] == 0x05 && header[3] == 0x06
            guard isLocalHeader || isEmptyZipHeader else {
                throw WorkspaceShareError.invalidZipSignature(resolvedPath)
            }
        }

        self.bundleURL = standardized
        self.workspaceId = workspaceId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            ? "workspace"
            : workspaceId.trimmingCharacters(in: .whitespacesAndNewlines)
        self.fileCount = max(0, fileCount)
        self.byteSize = byteSize
        self.mlDsa65SignaturePrefix = mlDsa65SignaturePrefix.trimmingCharacters(in: .whitespacesAndNewlines)
        self.dlpClean = dlpClean
        self.dlpFindingsCount = dlpFindingsCount
        self.cloudEgressBytes = cloudEgressBytes
    }

    /// Builds a SwiftUI `ShareLink` payload descriptor for iOS 16+ and macOS 13+.
    public func buildShareLinkPayload() throws -> WorkspaceShareLinkPayload {
        guard isReadyToShare else {
            throw WorkspaceShareError.dlpViolationBlocked("Package is not verified DLP-clean with 0 B cloud egress.")
        }
        let ext = bundleURL.pathExtension.lowercased()
        let utType = ext == "swzip" ? "design.selfware.swzip" : UTType.zip.identifier
        return WorkspaceShareLinkPayload(
            bundleURL: bundleURL,
            subject: "Selfware Workspace Bundle: \(workspaceId)",
            message: preShareSummaryText,
            previewTitle: bundleURL.lastPathComponent,
            utTypeIdentifier: utType,
            cloudEgressBytes: 0
        )
    }

    #if canImport(UIKit)
    /// Builds a configured iOS `UIActivityViewController` strictly for this validated archive.
    @MainActor
    public func makeActivityViewController(
        excludedActivityTypes: [UIActivity.ActivityType] = [
            .postToFacebook,
            .postToTwitter,
            .postToWeibo,
            .postToTencentWeibo,
            .postToFlickr,
            .postToVimeo,
            .addToReadingList,
            .assignToContact,
        ]
    ) throws -> UIActivityViewController {
        let payload = try buildShareLinkPayload()
        let controller = UIActivityViewController(
            activityItems: [payload.bundleURL],
            applicationActivities: nil
        )
        controller.setValue(payload.subject, forKey: "subject")
        controller.excludedActivityTypes = excludedActivityTypes
        return controller
    }
    #endif

    // MARK: - Static Path & Filename Guardrails

    public static func containsUnsafePathSequence(_ rawPath: String) -> Bool {
        if rawPath.isEmpty { return true }
        if rawPath.contains("\0") || rawPath.contains("\\") { return true }
        let lower = rawPath.lowercased()
        if lower.contains("%2e%2e") || lower.contains("%2f") || lower.contains("%5c") || lower.contains("%00") {
            return true
        }
        for scalar in rawPath.unicodeScalars {
            if CharacterSet.controlCharacters.contains(scalar) {
                return true
            }
        }
        let rawSegments = rawPath.split(separator: "/", omittingEmptySubsequences: false)
        for seg in rawSegments {
            if seg == ".." {
                return true
            }
        }
        return false
    }

    public static func isForbiddenSecretFilename(_ filename: String) -> Bool {
        let lower = filename.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if lower.isEmpty { return true }
        if lower == ".env" || lower.hasPrefix(".env.") || lower.contains(".env.") || lower.hasSuffix(".env") {
            return true
        }
        let forbiddenExact: Set<String> = [
            "id_rsa",
            "id_ed25519",
            "id_ecdsa",
            "id_dsa",
            ".netrc",
            ".npmrc",
            ".pypirc",
            "credentials.json",
            "secrets.json",
            "secrets.yaml",
            "secrets.yml",
            "shadow",
            "passwd",
            "vault.key",
            "master.key",
        ]
        if forbiddenExact.contains(lower) {
            return true
        }
        let forbiddenSubstrings = ["swpq1", "swpqs1", "private_key", "secret_key", "seed_phrase", "mnemonic"]
        if forbiddenSubstrings.contains(where: { lower.contains($0) }) {
            return true
        }
        let ext = URL(fileURLWithPath: lower).pathExtension
        let secretExtensions: Set<String> = ["pem", "key", "p12", "pfx", "jks", "keystore", "kdbx", "swpq1", "swpqs1"]
        return secretExtensions.contains(ext)
    }

    public static func formatByteCount(_ bytes: UInt64) -> String {
        if bytes < 1024 {
            return "\(bytes) B"
        }
        let kb = Double(bytes) / 1024.0
        if kb < 1024.0 {
            return String(format: "%.1f KB", kb)
        }
        let mb = kb / 1024.0
        if mb < 1024.0 {
            return String(format: "%.2f MB", mb)
        }
        return String(format: "%.2f GB", mb / 1024.0)
    }
}

/// Pre-share sovereign summary card rendered prior to invoking SwiftUI `ShareLink` or
/// `UIActivityViewController` (100% iOS 16+ / macOS 14+ compatible, `>= 44pt` touch targets).
public struct WorkspaceShareSummaryCard: View {
    public let package: WorkspaceSharePackage
    public let onConfirmShare: (() -> Void)?

    public init(package: WorkspaceSharePackage, onConfirmShare: (() -> Void)? = nil) {
        self.package = package
        self.onConfirmShare = onConfirmShare
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 6) {
                Text("SOVEREIGN WORKSPACE EXPORT")
                    .font(.caption.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)
                HonestStatusBadge(package.sovereignBadgeLabel, level: package.sovereignBadgeLevel)
                    .accessibilityIdentifier("workspace_share_dlp_badge")
            }

            VStack(alignment: .leading, spacing: 6) {
                summaryRow("Bundle", value: package.bundleURL.lastPathComponent)
                summaryRow("Files", value: "\(package.fileCount)")
                summaryRow("Size", value: package.formattedByteSize)
                summaryRow("Signature", value: package.signatureSummaryLabel)
            }
            .padding(10)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(SelfwarePalette.panelAlt)
            .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))

            if let onConfirmShare {
                Button(action: onConfirmShare) {
                    HStack(spacing: 8) {
                        Image(systemName: "square.and.arrow.up")
                        Text("Share Signed Bundle")
                    }
                    .font(.subheadline.weight(.bold))
                    .foregroundStyle(Color.white)
                    .padding(.horizontal, 12)
                    .frame(maxWidth: .infinity, minHeight: 48)
                    .background(SelfwarePalette.lightChromeAccentInkHex.swiftUIColor)
                    .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                }
                .buttonStyle(.plain)
                .disabled(!package.isReadyToShare)
                .reportHigTouchTarget(id: "workspace_share_confirm_btn")
                .accessibilityIdentifier("workspace_share_confirm_btn")
            } else if let payload = try? package.buildShareLinkPayload() {
                ShareLink(
                    item: payload.bundleURL,
                    subject: Text(payload.subject),
                    message: Text(payload.message)
                ) {
                    HStack(spacing: 8) {
                        Image(systemName: "square.and.arrow.up")
                        Text("Share Signed Bundle")
                    }
                    .font(.subheadline.weight(.bold))
                    .foregroundStyle(Color.white)
                    .padding(.horizontal, 12)
                    .frame(maxWidth: .infinity, minHeight: 48)
                    .background(SelfwarePalette.lightChromeAccentInkHex.swiftUIColor)
                    .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                }
                .buttonStyle(.plain)
                .reportHigTouchTarget(id: "workspace_share_link_btn")
                .accessibilityIdentifier("workspace_share_link_btn")
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(SelfwarePalette.panel)
        .overlay(
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        .accessibilityIdentifier("workspace_share_summary_card")
    }

    private func summaryRow(_ label: String, value: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(label)
                .font(.caption)
                .foregroundStyle(SelfwarePalette.textSecondary)
            Spacer(minLength: 4)
            Text(value)
                .font(.caption.monospaced().weight(.semibold))
                .foregroundStyle(SelfwarePalette.textPrimary)
                .lineLimit(2)
                .multilineTextAlignment(.trailing)
        }
    }
}

// MARK: - 2. Sovereign VFS Safe Viewer Router (3-Tier Zero-Trust Classification)

/// Security tier for Sovereign VFS file inspection.
public enum SovereignVfsSecurityTier: String, Codable, Equatable, Sendable {
    /// Tier 1: Strictly in-process native Selfware viewer (`0 B` cloud egress, JS/scripts disabled).
    case tier1NativeSovereign = "tier1_native_sovereign"
    /// Tier 2: OS QuickLook / external handoff gated behind explicit egress warning dialog.
    case tier2ExternalWithEgressWarning = "tier2_external_with_egress_warning"
    /// Tier 3: Fail-closed hard block (executables, scripts, HTML/SVG, `.env`/secrets, traversal).
    case tier3HardBlocked = "tier3_hard_blocked"
}

/// Native iOS Sovereign VFS viewer targets matching the 3-tier security contract.
public enum SovereignVfsViewerKind: String, Codable, Equatable, CaseIterable, Sendable {
    case codeDiffViewer = "CodeDiffViewer"
    case csvTableViewer = "CsvTableViewer"
    case pdfKitJsDisabledViewer = "PdfKitJsDisabledViewer"
    case imageExifScrubViewer = "ImageExifScrubViewer"
    case safeZipInspectViewer = "SafeZipInspectViewer"
    case audioOfflineViewer = "AudioOfflineViewer"
    case quickLookWithEgressWarning = "QuickLookWithEgressWarning"
    case hardBlocked = "HardBlocked"

    public var securityTier: SovereignVfsSecurityTier {
        switch self {
        case .codeDiffViewer,
             .csvTableViewer,
             .pdfKitJsDisabledViewer,
             .imageExifScrubViewer,
             .safeZipInspectViewer,
             .audioOfflineViewer:
            return .tier1NativeSovereign
        case .quickLookWithEgressWarning:
            return .tier2ExternalWithEgressWarning
        case .hardBlocked:
            return .tier3HardBlocked
        }
    }
}

/// Structured, auditable routing decision emitted by `SovereignVfsSafeViewerRouter`.
public struct SovereignVfsViewerDecision: Codable, Equatable, Sendable {
    public let requestedPath: String
    public let normalizedFilename: String
    public let fileExtension: String
    public let viewer: SovereignVfsViewerKind
    public let tier: SovereignVfsSecurityTier
    public let allowedInSandbox: Bool
    public let requiresEgressWarning: Bool
    public let javascriptDisabled: Bool
    public let exifScrubRequired: Bool
    public let blockedReason: String?
    public let securityNotice: String
    public let cloudEgressBytes: UInt64

    public init(
        requestedPath: String,
        normalizedFilename: String,
        fileExtension: String,
        viewer: SovereignVfsViewerKind,
        allowedInSandbox: Bool,
        requiresEgressWarning: Bool,
        javascriptDisabled: Bool = true,
        exifScrubRequired: Bool = false,
        blockedReason: String? = nil,
        securityNotice: String,
        cloudEgressBytes: UInt64 = 0
    ) {
        self.requestedPath = requestedPath
        self.normalizedFilename = normalizedFilename
        self.fileExtension = fileExtension
        self.viewer = viewer
        self.tier = viewer.securityTier
        self.allowedInSandbox = allowedInSandbox
        self.requiresEgressWarning = requiresEgressWarning
        self.javascriptDisabled = javascriptDisabled
        self.exifScrubRequired = exifScrubRequired
        self.blockedReason = blockedReason
        self.securityNotice = securityNotice
        self.cloudEgressBytes = cloudEgressBytes
    }
}

/// Zero-trust Sovereign VFS Safe Viewer Router classifying workspace paths and extensions into
/// native iOS viewers while hard-blocking `.ipa`, `.sh`, `.exe`, `.html`, `.env`, and `..` traversal.
public enum SovereignVfsSafeViewerRouter {
    // Tier 1 Native Extensions
    public static let codeDiffExtensions: Set<String> = [
        "rs", "swift", "kt", "kts", "java", "py", "ts", "tsx", "js", "jsx", "mjs", "cjs",
        "c", "h", "cc", "cpp", "cxx", "hpp", "go", "rb", "toml", "yaml", "yml",
        "json", "jsonl", "md", "markdown", "txt", "log", "diff", "patch", "sql",
        "xml", "css", "scss", "gradle", "cmake", "proto", "graphql", "ini", "cfg", "conf",
    ]
    public static let csvTableExtensions: Set<String> = ["csv", "tsv"]
    public static let pdfExtensions: Set<String> = ["pdf"]
    public static let imageExifScrubExtensions: Set<String> = [
        "png", "jpg", "jpeg", "webp", "heic", "heif", "gif", "bmp", "tif", "tiff",
    ]
    public static let safeZipExtensions: Set<String> = ["zip", "swzip"]
    public static let audioOfflineExtensions: Set<String> = [
        "wav", "m4a", "mp3", "aac", "flac", "ogg", "opus", "caf", "aiff",
    ]

    // Tier 2 External / QuickLook with Egress Warning
    public static let quickLookOfficeExtensions: Set<String> = [
        "docx", "doc", "xlsx", "xls", "pptx", "ppt",
        "odt", "ods", "odp", "rtf", "pages", "numbers", "key", "epub",
    ]

    // Tier 3 Hard-Blocked Executables, Installers, Scripts, Web Active Docs & Secret Materials
    public static let hardBlockedExtensions: Set<String> = [
        // Mobile & desktop executables / installers
        "ipa", "apk", "aab", "dex", "app", "dmg", "pkg", "exe", "dll", "msi", "msp",
        "bat", "cmd", "ps1", "vbs", "vbe", "com", "scr", "pif", "jar", "so", "dylib",
        "elf", "wasm", "bin", "run", "deb", "rpm", "mobileconfig", "provisionprofile",
        // Shell & automation scripts
        "sh", "bash", "zsh", "fish", "csh", "ksh", "command", "applescript", "scpt",
        // Active web / scriptable documents (XSS / SSRF vectors)
        "html", "htm", "xhtml", "mhtml", "mht", "svg", "svgz", "swf", "hta", "jsp", "php", "asp", "aspx",
        // Credentials, secrets, keystores
        "env", "pem", "key", "p12", "pfx", "jks", "keystore", "kdbx", "swpq1", "swpqs1",
    ]

    /// Routes a virtual workspace path (or filename) into its deterministic `SovereignVfsViewerDecision`.
    public static func classify(path rawPath: String) -> SovereignVfsViewerDecision {
        let trimmed = rawPath.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            return blockedDecision(
                path: rawPath,
                filename: "",
                ext: "",
                reason: "empty_path",
                notice: "Blocked: empty VFS path."
            )
        }

        // 1. Block path traversal, control characters, Windows separators, URL-encoded escapes, and absolute escapes.
        if WorkspaceSharePackage.containsUnsafePathSequence(trimmed)
            || trimmed.hasPrefix("/")
            || trimmed.hasPrefix("~")
        {
            return blockedDecision(
                path: rawPath,
                filename: URL(fileURLWithPath: trimmed).lastPathComponent,
                ext: URL(fileURLWithPath: trimmed).pathExtension.lowercased(),
                reason: "path_traversal_or_escape",
                notice: "Hard-blocked: path traversal ('..'), absolute root, or control sequence detected."
            )
        }

        // Check every path segment for hidden secret files (e.g. "config/.env", ".git/config", ".ssh/id_rsa")
        let segments = trimmed.split(separator: "/").map(String.init)
        for seg in segments {
            if seg == "." || seg == ".." {
                return blockedDecision(
                    path: rawPath,
                    filename: segments.last ?? trimmed,
                    ext: URL(fileURLWithPath: trimmed).pathExtension.lowercased(),
                    reason: "dot_segment_traversal",
                    notice: "Hard-blocked: relative dot-segment navigation is prohibited in Sovereign VFS."
                )
            }
            if WorkspaceSharePackage.isForbiddenSecretFilename(seg) {
                return blockedDecision(
                    path: rawPath,
                    filename: seg,
                    ext: URL(fileURLWithPath: seg).pathExtension.lowercased(),
                    reason: "secret_or_env_file",
                    notice: "Hard-blocked: secret, credential, or .env file '\(seg)' cannot be opened in viewer."
                )
            }
        }

        let filename = segments.last ?? trimmed
        let lowerFilename = filename.lowercased()
        let ext = URL(fileURLWithPath: lowerFilename).pathExtension

        // Guard compound dangerous extensions such as `payload.txt.sh` or `report.pdf.exe`
        if hardBlockedExtensions.contains(ext) {
            return blockedDecision(
                path: rawPath,
                filename: filename,
                ext: ext,
                reason: "hard_blocked_extension_\(ext)",
                notice: "Hard-blocked: '.\(ext)' files (executables, scripts, HTML/SVG, secrets) are prohibited."
            )
        }

        // Tier 1: Strictly in-process native iOS viewers (0 B cloud egress)
        if codeDiffExtensions.contains(ext) {
            return SovereignVfsViewerDecision(
                requestedPath: rawPath,
                normalizedFilename: filename,
                fileExtension: ext,
                viewer: .codeDiffViewer,
                allowedInSandbox: true,
                requiresEgressWarning: false,
                javascriptDisabled: true,
                exifScrubRequired: false,
                securityNotice: "Tier 1 Native Code/Diff Viewer (read-only UTF-8 text, 0 B cloud egress)."
            )
        }

        if csvTableExtensions.contains(ext) {
            return SovereignVfsViewerDecision(
                requestedPath: rawPath,
                normalizedFilename: filename,
                fileExtension: ext,
                viewer: .csvTableViewer,
                allowedInSandbox: true,
                requiresEgressWarning: false,
                javascriptDisabled: true,
                exifScrubRequired: false,
                securityNotice: "Tier 1 Native CSV/TSV Table Viewer (formulas neutralized, 0 B cloud egress)."
            )
        }

        if pdfExtensions.contains(ext) {
            return SovereignVfsViewerDecision(
                requestedPath: rawPath,
                normalizedFilename: filename,
                fileExtension: ext,
                viewer: .pdfKitJsDisabledViewer,
                allowedInSandbox: true,
                requiresEgressWarning: false,
                javascriptDisabled: true,
                exifScrubRequired: false,
                securityNotice: "Tier 1 Native PDFKit Viewer (JavaScript & external URI actions disabled, 0 B egress)."
            )
        }

        if imageExifScrubExtensions.contains(ext) {
            return SovereignVfsViewerDecision(
                requestedPath: rawPath,
                normalizedFilename: filename,
                fileExtension: ext,
                viewer: .imageExifScrubViewer,
                allowedInSandbox: true,
                requiresEgressWarning: false,
                javascriptDisabled: true,
                exifScrubRequired: true,
                securityNotice: "Tier 1 Native Image Viewer with in-memory EXIF/GPS metadata scrub (0 B egress)."
            )
        }

        if safeZipExtensions.contains(ext) {
            return SovereignVfsViewerDecision(
                requestedPath: rawPath,
                normalizedFilename: filename,
                fileExtension: ext,
                viewer: .safeZipInspectViewer,
                allowedInSandbox: true,
                requiresEgressWarning: false,
                javascriptDisabled: true,
                exifScrubRequired: false,
                securityNotice: "Tier 1 Safe ZIP Inspect-Before-Extract Viewer (zip-slip & bomb guarded, 0 B egress)."
            )
        }

        if audioOfflineExtensions.contains(ext) {
            return SovereignVfsViewerDecision(
                requestedPath: rawPath,
                normalizedFilename: filename,
                fileExtension: ext,
                viewer: .audioOfflineViewer,
                allowedInSandbox: true,
                requiresEgressWarning: false,
                javascriptDisabled: true,
                exifScrubRequired: false,
                securityNotice: "Tier 1 Native Offline Audio Player (local AVFoundation PCM only, 0 B egress)."
            )
        }

        // Tier 2: Office documents routed to QuickLook ONLY behind an explicit egress warning
        if quickLookOfficeExtensions.contains(ext) {
            return SovereignVfsViewerDecision(
                requestedPath: rawPath,
                normalizedFilename: filename,
                fileExtension: ext,
                viewer: .quickLookWithEgressWarning,
                allowedInSandbox: false,
                requiresEgressWarning: true,
                javascriptDisabled: true,
                exifScrubRequired: false,
                securityNotice: "Tier 2 QuickLook Preview: requires explicit confirmation before leaving the sovereign sandbox."
            )
        }

        // Fail closed for any unknown or extensionless file
        return blockedDecision(
            path: rawPath,
            filename: filename,
            ext: ext,
            reason: ext.isEmpty ? "missing_extension" : "unknown_extension_\(ext)",
            notice: "Hard-blocked (fail-closed): unrecognized file type '\(ext.isEmpty ? "<none>" : ".\(ext)")'."
        )
    }

    /// Safely accesses a user-picked iOS/macOS security-scoped file URL in read-only mode,
    /// guaranteeing `stopAccessingSecurityScopedResource()` is always paired on exit.
    public static func withSecurityScopedReadOnlyAccess<T>(
        url: URL,
        perform work: (URL) throws -> T
    ) throws -> T {
        let didStart = url.startAccessingSecurityScopedResource()
        defer {
            if didStart {
                url.stopAccessingSecurityScopedResource()
            }
        }
        return try work(url)
    }

    private static func blockedDecision(
        path: String,
        filename: String,
        ext: String,
        reason: String,
        notice: String
    ) -> SovereignVfsViewerDecision {
        SovereignVfsViewerDecision(
            requestedPath: path,
            normalizedFilename: filename,
            fileExtension: ext,
            viewer: .hardBlocked,
            allowedInSandbox: false,
            requiresEgressWarning: false,
            javascriptDisabled: true,
            exifScrubRequired: false,
            blockedReason: reason,
            securityNotice: notice,
            cloudEgressBytes: 0
        )
    }
}

// MARK: - 3. Live Apple Substrate API Capability Probe (Canonical JSON Report)

/// Canonical live probe report across Apple OS floor, Vision OCR, offline Speech locales,
/// LAContext biometrics, Metal GPU family, CoreNFC, CMAltimeter barometer, and Share/Bookmark APIs.
public struct IosSubstrateApiProbeReport: Codable, Equatable, Sendable {
    public struct OsFloorProbe: Codable, Equatable, Sendable {
        public let platform: String
        public let osType: String
        public let semanticVersion: String
        public let majorVersion: Int
        public let minorVersion: Int
        public let patchVersion: Int
        public let meetsMinimumIos16Floor: Bool
        public let minimumRequiredIosVersion: String

        enum CodingKeys: String, CodingKey {
            case platform
            case osType = "os_type"
            case semanticVersion = "semantic_version"
            case majorVersion = "major_version"
            case minorVersion = "minor_version"
            case patchVersion = "patch_version"
            case meetsMinimumIos16Floor = "meets_minimum_ios16_floor"
            case minimumRequiredIosVersion = "minimum_required_ios_version"
        }
    }

    public struct VisionOcrProbe: Codable, Equatable, Sendable {
        public let available: Bool
        public let supportedFastLanguageCount: Int
        public let sampleLanguages: [String]
        public let revision: Int
        public let status: String

        enum CodingKeys: String, CodingKey {
            case available
            case supportedFastLanguageCount = "supported_fast_language_count"
            case sampleLanguages = "sample_languages"
            case revision
            case status
        }
    }

    public struct OfflineSpeechProbe: Codable, Equatable, Sendable {
        public let currentLocaleIdentifier: String
        public let supportsOnDeviceRecognition: Bool
        public let installedOfflineLocales: [String]
        public let authorizationStatus: String
        public let cloudFallbackBlocked: Bool
        public let status: String

        enum CodingKeys: String, CodingKey {
            case currentLocaleIdentifier = "current_locale_identifier"
            case supportsOnDeviceRecognition = "supports_on_device_recognition"
            case installedOfflineLocales = "installed_offline_locales"
            case authorizationStatus = "authorization_status"
            case cloudFallbackBlocked = "cloud_fallback_blocked"
            case status
        }
    }

    public struct BiometricsProbe: Codable, Equatable, Sendable {
        public let canEvaluateBiometrics: Bool
        public let biometryType: String
        public let secureEnclaveAvailable: Bool
        public let status: String
        public let errorCode: Int?

        enum CodingKeys: String, CodingKey {
            case canEvaluateBiometrics = "can_evaluate_biometrics"
            case biometryType = "biometry_type"
            case secureEnclaveAvailable = "secure_enclave_available"
            case status
            case errorCode = "error_code"
        }
    }

    public struct MetalGpuProbe: Codable, Equatable, Sendable {
        public let available: Bool
        public let deviceName: String
        public let gpuFamilies: [String]
        public let hasUnifiedMemory: Bool
        public let recommendedMaxWorkingSetMb: UInt64
        public let status: String

        enum CodingKeys: String, CodingKey {
            case available
            case deviceName = "device_name"
            case gpuFamilies = "gpu_families"
            case hasUnifiedMemory = "has_unified_memory"
            case recommendedMaxWorkingSetMb = "recommended_max_working_set_mb"
            case status
        }
    }

    public struct PeripheralSensorProbe: Codable, Equatable, Sendable {
        public let available: Bool
        public let status: String
        public let detail: String
    }

    public struct ShareAndBookmarkProbe: Codable, Equatable, Sendable {
        public let uiActivityViewControllerSupported: Bool
        public let swiftUiShareLinkSupported: Bool
        public let securityScopedBookmarkSupported: Bool
        public let exportsSandboxEnforced: Bool
        public let status: String

        enum CodingKeys: String, CodingKey {
            case uiActivityViewControllerSupported = "ui_activity_view_controller_supported"
            case swiftUiShareLinkSupported = "swiftui_share_link_supported"
            case securityScopedBookmarkSupported = "security_scoped_bookmark_supported"
            case exportsSandboxEnforced = "exports_sandbox_enforced"
            case status
        }
    }

    public let schemaVersion: Int
    public let probedAtUnixMs: UInt64
    public let airgapVerified: Bool
    public let cloudEgressBytes: UInt64
    public let os: OsFloorProbe
    public let visionOcr: VisionOcrProbe
    public let offlineSpeech: OfflineSpeechProbe
    public let biometrics: BiometricsProbe
    public let metalGpu: MetalGpuProbe
    public let coreNfc: PeripheralSensorProbe
    public let barometer: PeripheralSensorProbe
    public let shareAndBookmarks: ShareAndBookmarkProbe

    enum CodingKeys: String, CodingKey {
        case schemaVersion = "schema_version"
        case probedAtUnixMs = "probed_at_unix_ms"
        case airgapVerified = "airgap_verified"
        case cloudEgressBytes = "cloud_egress_bytes"
        case os
        case visionOcr = "vision_ocr"
        case offlineSpeech = "offline_speech"
        case biometrics
        case metalGpu = "metal_gpu"
        case coreNfc = "core_nfc"
        case barometer
        case shareAndBookmarks = "share_and_bookmarks"
    }

    /// Serializes the report into canonical, sorted-key UTF-8 JSON (`0 B` cloud egress).
    public func toCanonicalJsonString() throws -> String {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
        let data = try encoder.encode(self)
        guard let str = String(data: data, encoding: .utf8) else {
            throw LocalVisionOcrError.jsonEncodingFailed
        }
        return str
    }
}

/// Passive, zero-prompt live substrate API probe for iOS 16+ and macOS 14+ SPM hosts.
///
/// Honors AGENTS.md Rule 3: never fabricates green capabilities when running on macOS host
/// or iOS Simulator — every probe reflects real OS framework availability (`0 B` egress).
public enum IosSubstrateApiProbe {
    /// Curated candidate locales checked for offline `SFSpeechRecognizer.supportsOnDeviceRecognition`
    /// (augmented with `Locale.current` so host locale is always probed).
    private static let candidateSpeechLocales: [String] = [
        "en-US", "en-GB", "es-ES", "fr-FR", "de-DE", "ja-JP", "zh-CN", "ar-SA", "he-IL",
    ]

    /// Runs all live passive probes and returns a strongly typed `IosSubstrateApiProbeReport`.
    public static func probeLive() -> IosSubstrateApiProbeReport {
        let nowMs = UInt64(max(0, Date().timeIntervalSince1970 * 1000.0))
        return IosSubstrateApiProbeReport(
            schemaVersion: 1,
            probedAtUnixMs: nowMs,
            airgapVerified: false,
            cloudEgressBytes: 0,
            os: probeOsFloor(),
            visionOcr: probeVisionOcr(),
            offlineSpeech: probeOfflineSpeech(),
            biometrics: probeBiometrics(),
            metalGpu: probeMetalGpu(),
            coreNfc: probeCoreNfc(),
            barometer: probeBarometer(),
            shareAndBookmarks: probeShareAndBookmarks()
        )
    }

    /// Convenience wrapper returning the canonical sorted-key JSON string.
    public static func probeLiveCanonicalJson() throws -> String {
        try probeLive().toCanonicalJsonString()
    }

    // MARK: - Individual Passive Probes

    private static func probeOsFloor() -> IosSubstrateApiProbeReport.OsFloorProbe {
        let ver = ProcessInfo.processInfo.operatingSystemVersion
        let semantic = "\(ver.majorVersion).\(ver.minorVersion).\(ver.patchVersion)"
        let osMeta = ApplePeripheralBridge.probeOsVersionMetadata()

        #if os(iOS)
        #if targetEnvironment(simulator)
        let platform = "ios_simulator"
        #else
        let platform = "ios"
        #endif
        let meetsFloor = ver.majorVersion >= 16
        #else
        let platform = "macos"
        // Package.swift declares .iOS(.v16) and .macOS(.v14); macOS 14+ satisfies host parity floor.
        let meetsFloor = ver.majorVersion >= 14
        #endif

        return IosSubstrateApiProbeReport.OsFloorProbe(
            platform: platform,
            osType: osMeta.osType,
            semanticVersion: semantic,
            majorVersion: ver.majorVersion,
            minorVersion: ver.minorVersion,
            patchVersion: ver.patchVersion,
            meetsMinimumIos16Floor: meetsFloor,
            minimumRequiredIosVersion: "16.0"
        )
    }

    private static func probeVisionOcr() -> IosSubstrateApiProbeReport.VisionOcrProbe {
        let request = VNRecognizeTextRequest()
        request.recognitionLevel = .fast
        let revision = request.revision
        do {
            let langs = try request.supportedRecognitionLanguages()
            return IosSubstrateApiProbeReport.VisionOcrProbe(
                available: !langs.isEmpty,
                supportedFastLanguageCount: langs.count,
                sampleLanguages: Array(langs.prefix(8)),
                revision: revision,
                status: langs.isEmpty ? "unavailable_no_languages" : "available_on_device"
            )
        } catch {
            return IosSubstrateApiProbeReport.VisionOcrProbe(
                available: false,
                supportedFastLanguageCount: 0,
                sampleLanguages: [],
                revision: revision,
                status: "unavailable_vision_error"
            )
        }
    }

    private static func probeOfflineSpeech() -> IosSubstrateApiProbeReport.OfflineSpeechProbe {
        let currentLocale = Locale.current
        let authLabel: String = {
            switch SFSpeechRecognizer.authorizationStatus() {
            case .authorized: return "authorized"
            case .denied: return "denied"
            case .restricted: return "restricted"
            case .notDetermined: return "not_determined"
            @unknown default: return "unknown"
            }
        }()

        let currentSupportsOnDevice = SFSpeechRecognizer(locale: currentLocale)?.supportsOnDeviceRecognition ?? false

        var candidateIds = candidateSpeechLocales
        if !candidateIds.contains(currentLocale.identifier) {
            candidateIds.insert(currentLocale.identifier, at: 0)
        }

        let supportedSet = Set(SFSpeechRecognizer.supportedLocales().map {
            $0.identifier.replacingOccurrences(of: "_", with: "-").lowercased()
        })

        var installedOffline: [String] = []
        var seen = Set<String>()
        for id in candidateIds {
            let canonical = id.replacingOccurrences(of: "_", with: "-")
            let lower = canonical.lowercased()
            guard !seen.contains(lower) else { continue }
            seen.insert(lower)
            if !supportedSet.isEmpty && !supportedSet.contains(lower) {
                continue
            }
            if let rec = SFSpeechRecognizer(locale: Locale(identifier: canonical)),
               rec.supportsOnDeviceRecognition
            {
                installedOffline.append(canonical)
            }
        }
        installedOffline.sort()

        let anyOffline = currentSupportsOnDevice || !installedOffline.isEmpty
        return IosSubstrateApiProbeReport.OfflineSpeechProbe(
            currentLocaleIdentifier: currentLocale.identifier,
            supportsOnDeviceRecognition: currentSupportsOnDevice,
            installedOfflineLocales: installedOffline,
            authorizationStatus: authLabel,
            cloudFallbackBlocked: true,
            status: anyOffline ? "available_on_device" : "unavailable_no_offline_pack"
        )
    }

    private static func probeBiometrics() -> IosSubstrateApiProbeReport.BiometricsProbe {
        let context = LAContext()
        var authError: NSError?
        // Strictly passive capability query — does NOT display a Face ID / Touch ID prompt.
        let canEvaluate = context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &authError)
        let biometryName: String = {
            switch context.biometryType {
            case .faceID:
                return "face_id"
            case .touchID:
                return "touch_id"
            case .none:
                return "none"
            case .opticID:
                return "optic_id"
            @unknown default:
                return "unknown"
            }
        }()
        let hasSecureEnclave = SecureEnclave.isAvailable
        let status: String
        if canEvaluate {
            status = "available"
        } else if hasSecureEnclave {
            status = "secure_enclave_only_not_enrolled"
        } else {
            status = "unavailable"
        }
        return IosSubstrateApiProbeReport.BiometricsProbe(
            canEvaluateBiometrics: canEvaluate,
            biometryType: biometryName,
            secureEnclaveAvailable: hasSecureEnclave,
            status: status,
            errorCode: authError?.code
        )
    }

    private static func probeMetalGpu() -> IosSubstrateApiProbeReport.MetalGpuProbe {
        #if canImport(Metal)
        guard let device = MTLCreateSystemDefaultDevice() else {
            return IosSubstrateApiProbeReport.MetalGpuProbe(
                available: false,
                deviceName: "none",
                gpuFamilies: [],
                hasUnifiedMemory: false,
                recommendedMaxWorkingSetMb: 0,
                status: "unavailable"
            )
        }
        var families: [String] = []
        let checks: [(MTLGPUFamily, String)] = [
            (.apple7, "apple7"),
            (.apple8, "apple8"),
            (.apple9, "apple9"),
            (.metal3, "metal3"),
            (.mac2, "mac2"),
            (.common3, "common3"),
        ]
        for (fam, name) in checks where device.supportsFamily(fam) {
            families.append(name)
        }
        let workingSetMb = device.recommendedMaxWorkingSetSize / (1024 * 1024)
        return IosSubstrateApiProbeReport.MetalGpuProbe(
            available: true,
            deviceName: device.name,
            gpuFamilies: families,
            hasUnifiedMemory: device.hasUnifiedMemory,
            recommendedMaxWorkingSetMb: workingSetMb,
            status: "available"
        )
        #else
        return IosSubstrateApiProbeReport.MetalGpuProbe(
            available: false,
            deviceName: "unavailable",
            gpuFamilies: [],
            hasUnifiedMemory: false,
            recommendedMaxWorkingSetMb: 0,
            status: "framework_absent"
        )
        #endif
    }

    private static func probeCoreNfc() -> IosSubstrateApiProbeReport.PeripheralSensorProbe {
        #if os(iOS) && canImport(CoreNFC)
        #if targetEnvironment(simulator)
        return IosSubstrateApiProbeReport.PeripheralSensorProbe(
            available: false,
            status: "unavailable_simulator",
            detail: "CoreNFC hardware is absent on iOS Simulator."
        )
        #else
        let readable = NFCNDEFReaderSession.readingAvailable
        return IosSubstrateApiProbeReport.PeripheralSensorProbe(
            available: readable,
            status: readable ? "available_modal_sheet" : "hardware_absent",
            detail: readable
                ? "NFCNDEFReaderSession available (requires foreground modal sheet)."
                : "NFC reader hardware absent on this Apple device (e.g. iPad)."
        )
        #endif
        #else
        return IosSubstrateApiProbeReport.PeripheralSensorProbe(
            available: false,
            status: "unavailable_on_macos_host",
            detail: "CoreNFC is iOS-only and unavailable on macOS SPM test hosts."
        )
        #endif
    }

    private static func probeBarometer() -> IosSubstrateApiProbeReport.PeripheralSensorProbe {
        #if os(iOS) && canImport(CoreMotion)
        #if targetEnvironment(simulator)
        return IosSubstrateApiProbeReport.PeripheralSensorProbe(
            available: false,
            status: "unavailable_simulator",
            detail: "CMAltimeter barometer hardware is absent on iOS Simulator."
        )
        #else
        let available = CMAltimeter.isRelativeAltitudeAvailable()
        return IosSubstrateApiProbeReport.PeripheralSensorProbe(
            available: available,
            status: available ? "available" : "hardware_absent",
            detail: available
                ? "CMAltimeter relative altitude and barometric pressure available."
                : "CMAltimeter barometer absent on this device."
        )
        #endif
        #else
        return IosSubstrateApiProbeReport.PeripheralSensorProbe(
            available: false,
            status: "unavailable_on_macos_host",
            detail: "CoreMotion CMAltimeter is iOS-only and unavailable on macOS SPM test hosts."
        )
        #endif
    }

    private static func probeShareAndBookmarks() -> IosSubstrateApiProbeReport.ShareAndBookmarkProbe {
        #if canImport(UIKit)
        let uiActivityAvailable = true
        let status = "available_ios_share_sheet_and_bookmarks"
        #else
        let uiActivityAvailable = false
        let status = "available_swiftui_sharelink_and_bookmarks"
        #endif
        let shareLinkAvailable = true // iOS 16+ / macOS 13+ guaranteed by Package.swift platforms
        let bookmarkSupported = true  // URL.startAccessingSecurityScopedResource() available on iOS 16+ & macOS 14+
        return IosSubstrateApiProbeReport.ShareAndBookmarkProbe(
            uiActivityViewControllerSupported: uiActivityAvailable,
            swiftUiShareLinkSupported: shareLinkAvailable,
            securityScopedBookmarkSupported: bookmarkSupported,
            exportsSandboxEnforced: true,
            status: status
        )
    }
}

// MARK: - 4. Apple HIG Touch-Target & Geometry Audit Telemetry Hook

/// Measured interactive touch-target frame in the `"selfware_hig_audit_root"` coordinate space.
public struct HigTouchTargetRect: Equatable, Sendable {
    public let id: String
    public let frame: CGRect

    public init(id: String, frame: CGRect) {
        self.id = id
        self.frame = frame
    }
}

/// SwiftUI `PreferenceKey` collecting measured interactive control bounds for automated
/// Apple HIG `>= 44pt` touch-target, zero-overlap, RTL-mirroring, and zero-viewport-bleed audits.
public struct HigTouchTargetFramesKey: PreferenceKey {
    public static var defaultValue: [HigTouchTargetRect] = []

    public static func reduce(value: inout [HigTouchTargetRect], nextValue: () -> [HigTouchTargetRect]) {
        value.append(contentsOf: nextValue())
    }
}

public extension View {
    /// Coordinate-space identifier used by automated Apple HIG visual geometry tests.
    static var higAuditCoordinateSpaceName: String { "selfware_hig_audit_root" }

    /// Reports this interactive control's laid-out bounds in `"selfware_hig_audit_root"`
    /// without altering rendering or layout sizing.
    func reportHigTouchTarget(id: String) -> some View {
        background(
            GeometryReader { proxy in
                Color.clear.preference(
                    key: HigTouchTargetFramesKey.self,
                    value: [HigTouchTargetRect(id: id, frame: proxy.frame(in: .named("selfware_hig_audit_root")))]
                )
            }
        )
    }
}
