import Foundation
import SelfwareCoreBridge
import SwiftUI
#if canImport(CoreImage)
import CoreImage
import CoreImage.CIFilterBuiltins
#endif
#if canImport(PhotosUI)
import PhotosUI
#endif
#if canImport(UIKit)
import UIKit
#elseif canImport(AppKit)
import AppKit
#endif

// MARK: - Pure-Offline Shamir & SWPQP1 QR Codec (CIQRCodeGenerator + CIDetector, 0 B Cloud)

public enum PqOfflineQrValidationError: Error, LocalizedError, Equatable, Sendable {
    case emptyPayload
    case networkUrlForbidden
    case unrecognizedOfflinePayload
    case noQrCodeDetectedInImage

    public var errorDescription: String? {
        switch self {
        case .emptyPayload:
            return "Offline QR payload is empty."
        case .networkUrlForbidden:
            return "Blocked fail-closed: network URLs (http/https) are forbidden in air-gap QR import (0 B cloud)."
        case .unrecognizedOfflinePayload:
            return "Unrecognized offline payload. Expected swpqs1 share, selfware://shamir?share=..., SWQR1|/SWPQP1 proof, or did:swpq1."
        case .noQrCodeDetectedInImage:
            return "No QR code detected in the selected image (offline CIDetector)."
        }
    }
}

public enum PqOfflineQrDecodedPayload: Equatable, Sendable {
    case shamirShare(String)
    case swpqp1Frame(String)
    case publicDid(String)
}

/// Pure-offline QR renderer (`CIQRCodeGenerator`) and image QR decoder (`CIDetector` / `CIQRCodeFeature`)
/// for air-gapped Shamir share (`swpqs1`) and `SWPQP1` selective-disclosure proof transfer (`0 B` cloud egress).
public enum PqOfflineShamirQrCodec {
    public static func encodeShamirShareUri(_ shareBech32m: String) -> String {
        let trimmed = shareBech32m.trimmingCharacters(in: .whitespacesAndNewlines)
        return "selfware://shamir?share=\(trimmed)"
    }

    public static func renderHighContrastQrCgImage(
        payload: String,
        moduleScale: CGFloat = 10,
        quietZonePx: CGFloat = 24
    ) -> CGImage? {
        #if canImport(CoreImage)
        let trimmed = payload.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty,
              let filter = CIFilter(name: "CIQRCodeGenerator")
        else {
            return nil
        }
        filter.setValue(Data(trimmed.utf8), forKey: "inputMessage")
        filter.setValue("H", forKey: "inputCorrectionLevel")
        guard let rawOutput = filter.outputImage else { return nil }
        let safeScale = max(4, moduleScale)
        let scaled = rawOutput.transformed(by: CGAffineTransform(scaleX: safeScale, y: safeScale))
        let paddedRect = scaled.extent.insetBy(dx: -max(8, quietZonePx), dy: -max(8, quietZonePx)).integral
        let whiteBg = CIImage(color: CIColor(red: 1, green: 1, blue: 1, alpha: 1)).cropped(to: paddedRect)
        let composited = scaled.composited(over: whiteBg).cropped(to: paddedRect)
        let context = CIContext(options: [.useSoftwareRenderer: false])
        return context.createCGImage(composited, from: paddedRect)
        #else
        return nil
        #endif
    }

    public static func renderHighContrastQrImage(payload: String, size: CGFloat = 216) -> Image? {
        guard let cgImage = renderHighContrastQrCgImage(payload: payload) else { return nil }
        #if canImport(UIKit)
        return Image(uiImage: UIImage(cgImage: cgImage))
        #elseif canImport(AppKit)
        return Image(nsImage: NSImage(cgImage: cgImage, size: NSSize(width: size, height: size)))
        #else
        return nil
        #endif
    }

    public static func decodeQrStrings(from cgImage: CGImage) -> [String] {
        #if canImport(CoreImage)
        let ciImage = CIImage(cgImage: cgImage)
        return decodeQrStrings(fromCiImage: ciImage)
        #else
        return []
        #endif
    }

    public static func decodeQrStrings(from imageData: Data) -> [String] {
        #if canImport(CoreImage)
        guard !imageData.isEmpty else { return [] }
        if let ciImage = CIImage(data: imageData) {
            let direct = decodeQrStrings(fromCiImage: ciImage)
            if !direct.isEmpty {
                return direct
            }
        }
        #if canImport(UIKit)
        if let uiImg = UIImage(data: imageData), let cg = uiImg.cgImage {
            return decodeQrStrings(from: cg)
        }
        #elseif canImport(AppKit)
        if let rep = NSBitmapImageRep(data: imageData), let cg = rep.cgImage {
            return decodeQrStrings(from: cg)
        }
        #endif
        return []
        #else
        return []
        #endif
    }

    #if canImport(CoreImage)
    private static func decodeQrStrings(fromCiImage ciImage: CIImage) -> [String] {
        let context = CIContext()
        guard let detector = CIDetector(
            ofType: CIDetectorTypeQRCode,
            context: context,
            options: [CIDetectorAccuracy: CIDetectorAccuracyHigh]
        ) else {
            return []
        }
        let features = detector.features(in: ciImage)
        return features.compactMap { feature in
            (feature as? CIQRCodeFeature)?.messageString?.trimmingCharacters(in: .whitespacesAndNewlines)
        }.filter { !$0.isEmpty }
    }
    #endif

    public static func parseValidatedOfflinePayload(_ rawInput: String) throws -> PqOfflineQrDecodedPayload {
        let stripped = stripInvisibleFormattingScalars(rawInput)
            .trimmingCharacters(in: .whitespacesAndNewlines)
        guard !stripped.isEmpty else {
            throw PqOfflineQrValidationError.emptyPayload
        }

        let lower = stripped.lowercased()
        if lower.hasPrefix("http://") || lower.hasPrefix("https://") {
            throw PqOfflineQrValidationError.networkUrlForbidden
        }

        if lower.hasPrefix("swpqs1") && !lower.hasPrefix("swpqs1:") {
            return .shamirShare(stripped)
        }

        if stripped.hasPrefix("SWQR1|") || stripped.hasPrefix("SWPQP1;") {
            return .swpqp1Frame(stripped)
        }

        if lower.hasPrefix("did:swpq1:") {
            return .publicDid(stripped)
        }

        if lower.hasPrefix("selfware://") || lower.hasPrefix("swpqs1:") {
            if let comps = URLComponents(string: stripped) {
                if let shareParam = comps.queryItems?.first(where: {
                    let name = $0.name.lowercased()
                    return name == "share" || name == "swpqs1" || name == "payload"
                })?.value?.trimmingCharacters(in: .whitespacesAndNewlines),
                   !shareParam.isEmpty
                {
                    return try parseValidatedOfflinePayload(shareParam)
                }
                if let didParam = comps.queryItems?.first(where: { $0.name.lowercased() == "did" })?.value?
                    .trimmingCharacters(in: .whitespacesAndNewlines),
                   didParam.lowercased().hasPrefix("did:swpq1:")
                {
                    return .publicDid(didParam)
                }
            }
            if lower.hasPrefix("swpqs1:") {
                let candidate = String(stripped.dropFirst("swpqs1:".count))
                    .trimmingCharacters(in: CharacterSet(charactersIn: "/ "))
                if candidate.lowercased().hasPrefix("swpqs1") {
                    return .shamirShare(candidate)
                }
            }
        }

        throw PqOfflineQrValidationError.unrecognizedOfflinePayload
    }

    private static func stripInvisibleFormattingScalars(_ input: String) -> String {
        var out = String.UnicodeScalarView()
        out.reserveCapacity(input.unicodeScalars.count)
        for s in input.unicodeScalars {
            let v = s.value
            let isHidden = (0x200B...0x200F).contains(v)
                || (0x202A...0x202E).contains(v)
                || (0x2066...0x2069).contains(v)
                || (0xE0000...0xE007F).contains(v)
                || v == 0xFEFF
            if !isHidden {
                out.append(s)
            }
        }
        return String(out)
    }
}

// MARK: - Bridge Operations Contract for PQ Sovereign Wallet

/// Decoupled FFI bridge callbacks for `PqSovereignWalletView`, allowing direct wiring to
/// `SelfwareSubstrateClient` (real Rust FIPS 203/204 + GF(256) Shamir FFI) as well as
/// deterministic unit/visual test injection.
public struct PqSovereignWalletActions: Sendable {
    public let onLoadIdentity: @Sendable () throws -> PqDeviceIdentityPublicModel
    public let onExportRecoveryKey: @Sendable (BiometricApprovalProofModel) throws -> PqRecoveryKeyExportResult
    public let onSplitShamirShares: @Sendable (UInt8, UInt8, BiometricApprovalProofModel) throws -> ShamirRecoveryKitModel
    public let onDecodeShamirShare: @Sendable (String) throws -> ShamirShareMetadataModel
    public let onReconstructShamirShares: @Sendable ([String], BiometricApprovalProofModel) throws -> PqDeviceIdentityPublicModel
    public let onApprovePreparedIntent: @Sendable (PqIdentityWalletPayload, BiometricApprovalProofModel) throws -> String
    public let onToggleBurnableSession: @Sendable (Bool) throws -> VaultSecurityPayload
    public let onBurnSessionNow: @Sendable () throws -> VaultSecurityPayload
    public let onShredIdentity: @Sendable (BiometricApprovalProofModel) throws -> PqKeyShredReceiptModel

    public init(
        onLoadIdentity: @escaping @Sendable () throws -> PqDeviceIdentityPublicModel,
        onExportRecoveryKey: @escaping @Sendable (BiometricApprovalProofModel) throws -> PqRecoveryKeyExportResult,
        onSplitShamirShares: @escaping @Sendable (UInt8, UInt8, BiometricApprovalProofModel) throws -> ShamirRecoveryKitModel,
        onDecodeShamirShare: @escaping @Sendable (String) throws -> ShamirShareMetadataModel,
        onReconstructShamirShares: @escaping @Sendable ([String], BiometricApprovalProofModel) throws -> PqDeviceIdentityPublicModel,
        onApprovePreparedIntent: @escaping @Sendable (PqIdentityWalletPayload, BiometricApprovalProofModel) throws -> String,
        onToggleBurnableSession: @escaping @Sendable (Bool) throws -> VaultSecurityPayload,
        onBurnSessionNow: @escaping @Sendable () throws -> VaultSecurityPayload,
        onShredIdentity: @escaping @Sendable (BiometricApprovalProofModel) throws -> PqKeyShredReceiptModel
    ) {
        self.onLoadIdentity = onLoadIdentity
        self.onExportRecoveryKey = onExportRecoveryKey
        self.onSplitShamirShares = onSplitShamirShares
        self.onDecodeShamirShare = onDecodeShamirShare
        self.onReconstructShamirShares = onReconstructShamirShares
        self.onApprovePreparedIntent = onApprovePreparedIntent
        self.onToggleBurnableSession = onToggleBurnableSession
        self.onBurnSessionNow = onBurnSessionNow
        self.onShredIdentity = onShredIdentity
    }
}

// MARK: - Post-Quantum Sovereign Identity & Wallet View

/// Sovereign Post-Quantum Identity & Wallet surface (zero `NavigationStack`/`TabView`,
/// matching `WorkspaceScmView.swift`).
///
/// Enforces:
/// - Honest hardware-root posture badge (`SECURE ENCLAVE` vs `SIMULATOR VIRTUAL KEYCHAIN`).
/// - Biometric-gated `swpq1` recovery reveal wrapped in `ScreenCaptureShieldModifier` + 60s
///   auto-relock + local-only 60s expiring pasteboard (AirDrop & Share Sheet blocked).
/// - `swpqs1` `GF(256)` M-of-N Shamir split & reconstruct ceremony (`2 <= M <= N <= 7`).
/// - Burnable ephemeral session toggle + 1-tap cryptographic shred with `ClarificationSheetView`.
/// - Zero-egress telemetry badge (`0 B CLOUD`).
public struct PqSovereignWalletView: View {
    public let actions: PqSovereignWalletActions
    public let biometricService: any BiometricAuthenticating
    public let initialIdentity: PqDeviceIdentityPublicModel?
    public let pendingWalletIntent: PqIdentityWalletPayload?
    public let initialVaultSecurity: VaultSecurityPayload?
    public let scrollable: Bool
    public let onScanOfflineQr: ((@escaping (String) -> Void) -> Void)?
    public let onClose: (() -> Void)?

    private enum ShamirTab: String, Equatable {
        case split
        case reconstruct
    }

    public enum OfflineQrSheetTab: String, CaseIterable, Identifiable, Equatable, Sendable {
        case exportAirGapQr = "export"
        case importOfflineQr = "import"

        public var id: String { rawValue }
    }

    private struct OfflineQrSheetPresentation: Identifiable, Equatable {
        let id = UUID()
        let initialTab: OfflineQrSheetTab
    }

    private struct ValidatedShareItem: Identifiable, Equatable {
        var id: String { metadata.id }
        let rawShare: String
        let metadata: ShamirShareMetadataModel
    }

    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @State private var identity: PqDeviceIdentityPublicModel?
    @State private var hardwarePosture: AppleHardwareRootPosture = SelfwareKeychainVaultKey.probeHardwareRootPosture()
    @State private var cloudEgressBytes: UInt64 = 0

    // Prepared Wallet Intent State
    @State private var activeWalletIntent: PqIdentityWalletPayload?
    @State private var isApprovingIntent: Bool = false

    // swpq1 Recovery Key Reveal State (auto-masks after 60s)
    @State private var revealedSwpq1Key: String?
    @State private var recoverySecondsRemaining: Int = 0
    @State private var recoveryRelockTask: Task<Void, Never>?

    // swpqs1 Shamir Split & Reconstruct State
    @State private var shamirTab: ShamirTab = .split
    @State private var thresholdM: Int = 2
    @State private var totalN: Int = 3
    @State private var activeShamirKit: ShamirRecoveryKitModel?
    @State private var activeShareIndex: Int = 0
    @State private var confirmedOfflineShareIndices: Set<Int> = []
    @State private var sharePasteInput: String = ""
    @State private var collectedShares: [ValidatedShareItem] = []
    @State private var shamirErrorMessage: String?

    // Burnable Session & Vault Security State
    @State private var burnableSessionActive: Bool = false
    @State private var vaultSecurityStatus: String?

    // Shred Confirmation Sheet & Receipts
    @State private var shredConfirmationPayload: VoiceClarificationPayload?
    @State private var shredReceipt: PqKeyShredReceiptModel?

    // Built-In Offline Air-Gap QR Sheet State (0 B Cloud Egress)
    @State private var offlineQrSheetPresentation: OfflineQrSheetPresentation?

    // General Status & Errors
    @State private var isBusy: Bool = false
    @State private var statusBanner: String?
    @State private var errorBanner: String?

    private static let primaryCobaltFill = Color(red: 0.114, green: 0.306, blue: 0.847) // #1D4ED8 (7.14:1 w/ white)
    private static let criticalRoseFill = Color(red: 0.745, green: 0.071, blue: 0.235)  // #BE123C (6.36:1 w/ white)
    private static let verifiedEmeraldFill = Color(red: 0.024, green: 0.373, blue: 0.275) // #065F46 (7.8:1 w/ white)

    public init(
        actions: PqSovereignWalletActions,
        biometricService: any BiometricAuthenticating = AppleBiometricGateService(),
        initialIdentity: PqDeviceIdentityPublicModel? = nil,
        pendingWalletIntent: PqIdentityWalletPayload? = nil,
        initialVaultSecurity: VaultSecurityPayload? = nil,
        scrollable: Bool = true,
        onScanOfflineQr: ((@escaping (String) -> Void) -> Void)? = nil,
        onClose: (() -> Void)? = nil
    ) {
        self.actions = actions
        self.biometricService = biometricService
        self.initialIdentity = initialIdentity
        self.pendingWalletIntent = pendingWalletIntent
        self.initialVaultSecurity = initialVaultSecurity
        self.scrollable = scrollable
        self.onScanOfflineQr = onScanOfflineQr
        self.onClose = onClose
        self._identity = State(initialValue: initialIdentity ?? pendingWalletIntent?.pqIdentity ?? initialVaultSecurity?.pqIdentity)
        self._activeWalletIntent = State(initialValue: pendingWalletIntent)
        self._burnableSessionActive = State(initialValue: initialVaultSecurity?.burnableActive ?? false)
        self._vaultSecurityStatus = State(initialValue: initialVaultSecurity?.status)
    }

    public var body: some View {
        VStack(spacing: 0) {
            headerBar
            Divider().background(SelfwarePalette.hairline)

            if scrollable {
                ScrollView {
                    walletCardsStack
                }
            } else {
                walletCardsStack
            }
        }
        .background(SelfwarePalette.canvas.ignoresSafeArea())
        .onAppear {
            hardwarePosture = SelfwareKeychainVaultKey.probeHardwareRootPosture()
            if identity == nil {
                loadIdentity()
            }
        }
        .onDisappear {
            wipeAllVisibleSecrets()
        }
        .sheet(item: $shredConfirmationPayload) { payload in
            ClarificationSheetView(
                payload: payload,
                biometricService: biometricService,
                onSelectOption: { _, proof in
                    shredConfirmationPayload = nil
                    guard let proof else {
                        errorBanner = "Biometric hardware approval proof is required to shred vault keys."
                        return
                    }
                    executeShred(proof: proof)
                },
                onCancel: {
                    shredConfirmationPayload = nil
                }
            )
        }
        .sheet(item: $offlineQrSheetPresentation) { presentation in
            PqOfflineShamirQrSheet(
                initialTab: presentation.initialTab,
                publicDid: identity?.resolvedDid,
                shamirKit: activeShamirKit,
                initialShareIndex: activeShareIndex,
                onImportShamirShare: { importedShare in
                    shamirTab = .reconstruct
                    validateAndAddShare(importedShare)
                    if shamirErrorMessage == nil {
                        statusBanner = "Imported offline Shamir share via local QR decoder (0 B cloud)."
                    }
                },
                onSensitiveCaptureDetected: {
                    activeShamirKit = nil
                    confirmedOfflineShareIndices = []
                    offlineQrSheetPresentation = nil
                    statusBanner = "Screen capture detected — offline Shamir QR wiped from memory."
                },
                onClose: {
                    offlineQrSheetPresentation = nil
                }
            )
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("pq_sovereign_wallet_view")
    }

    private var walletCardsStack: some View {
        VStack(alignment: .leading, spacing: 14) {
            if let status = statusBanner {
                bannerView(status, isError: false)
                    .accessibilityIdentifier("pq_wallet_status_banner")
            }
            if let error = errorBanner {
                bannerView(error, isError: true)
                    .accessibilityIdentifier("pq_wallet_error_banner")
            }

            if let intent = activeWalletIntent, intent.isPrepareOperation {
                preparedIntentReviewCard(intent)
            }

            identityCard
            recoveryKeyCard
            shamirSplitAndReconstructCard
            burnableSessionCard
            shredDangerZoneCard
        }
        .padding(16)
    }

    // MARK: - Header

    private var headerBar: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .center, spacing: 10) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("PQ Identity & Wallet")
                        .font(.headline.weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .fixedSize(horizontal: false, vertical: true)
                    Text("\(SelfwareBiDi.isolateLtr("ML-DSA-65")) · \(SelfwareBiDi.isolateLtr("ML-KEM-768")) · Offline Sovereign")
                        .font(.caption.monospaced())
                        .foregroundStyle(SelfwarePalette.textMuted)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 4)
                if !dynamicTypeSize.isAccessibilitySize {
                    HonestStatusBadge(
                        "\(cloudEgressBytes) B CLOUD",
                        level: cloudEgressBytes == 0 ? .verified : .blocked
                    )
                    .accessibilityIdentifier("pq_wallet_egress_badge")
                }

                if let onClose {
                    Button(action: {
                        wipeAllVisibleSecrets()
                        onClose()
                    }) {
                        Text("Done")
                            .font(.callout.weight(.semibold))
                            .foregroundStyle(SelfwarePalette.chromeAccentInk)
                            .frame(minWidth: 44, minHeight: 44)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .reportHigTouchTarget(id: "pq_wallet_close_btn")
                    .accessibilityIdentifier("pq_wallet_close_btn")
                    .accessibilityLabel("Close Post-Quantum Wallet")
                }
            }
            if dynamicTypeSize.isAccessibilitySize {
                HonestStatusBadge(
                    "\(cloudEgressBytes) B CLOUD",
                    level: cloudEgressBytes == 0 ? .verified : .blocked
                )
                .accessibilityIdentifier("pq_wallet_egress_badge")
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .background(SelfwarePalette.panel)
    }

    // MARK: - Prepared Intent Review Card (Prepare-Only Gate)

    private func preparedIntentReviewCard(_ intent: PqIdentityWalletPayload) -> some View {
        cardContainer(borderColor: SelfwarePalette.statusPartial.opacity(0.65)) {
            HStack(spacing: 8) {
                Text("PREPARED WALLET INTENT")
                    .font(.caption.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)
                Spacer()
                HonestStatusBadge("PREPARE ONLY · NO AUTO-SIGN", level: .partial)
                    .accessibilityIdentifier("pq_wallet_prepare_only_badge")
            }

            telemetryLine("Operation", value: intent.op)
            if let chain = intent.chain { telemetryLine("Chain", value: chain) }
            if let asset = intent.asset { telemetryLine("Asset", value: asset) }
            if let amount = intent.amount { telemetryLine("Amount", value: amount) }
            if let recipient = intent.recipient { telemetryLine("Recipient", value: recipient) }
            telemetryLine("Signing Mode", value: intent.signingMode)

            HStack(spacing: 10) {
                Button {
                    activeWalletIntent = nil
                    statusBanner = "Rejected prepared wallet intent '\(intent.op)' — zero keys signed."
                } label: {
                    Text("Reject")
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .frame(maxWidth: .infinity, minHeight: 44)
                        .background(SelfwarePalette.panelAlt)
                        .overlay(
                            RoundedRectangle(cornerRadius: 10, style: .continuous)
                                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                }
                .buttonStyle(.plain)
                .disabled(isApprovingIntent)
                .accessibilityIdentifier("pq_wallet_reject_intent_btn")

                Button {
                    approvePreparedIntent(intent)
                } label: {
                    HStack(spacing: 6) {
                        Image(systemName: biometricService.availableModality.systemImageName)
                        Text("Approve (\(biometricService.availableModality.displayName))")
                    }
                    .font(.subheadline.weight(.bold))
                    .foregroundStyle(Color.white)
                    .frame(maxWidth: .infinity, minHeight: 44)
                    .background(Self.primaryCobaltFill)
                    .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                }
                .buttonStyle(.plain)
                .disabled(isApprovingIntent)
                .accessibilityIdentifier("pq_wallet_approve_intent_btn")
            }
        }
    }

    // MARK: - 1. did:swpq1 Sovereign Identity Card

    private var identityCard: some View {
        cardContainer {
            V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 6) {
                Text("SOVEREIGN PQ IDENTITY")
                    .font(.caption.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)
                HonestStatusBadge("ML-DSA-65 + ML-KEM-768", level: .verified)
                    .accessibilityIdentifier("pq_wallet_alg_badge")
            }

            V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 6) {
                HonestStatusBadge(hardwarePostureBadgeLabel, level: hardwarePostureBadgeLevel)
                    .accessibilityIdentifier("pq_wallet_hardware_posture_badge")
                HonestStatusBadge("0 B ESCROW", level: .verified)
            }

            if let id = identity {
                VStack(alignment: .leading, spacing: 6) {
                    Text("PUBLIC SOVEREIGN DID")
                        .font(.caption2.monospaced().weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textMuted)
                    Text(SelfwareBiDi.isolateLtr(id.resolvedDid))
                        .font(.caption.monospaced().weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("pq_wallet_did_text")
                        .accessibilityLabel(id.resolvedDid)
                }
                .padding(10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(SelfwarePalette.panelAlt)
                .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))

                telemetryLine(
                    "ML-KEM-768 (\(id.kem_public_key_bytes) B)",
                    value: "\(id.kem_public_key_sha256.prefix(16))..."
                )
                telemetryLine(
                    "ML-DSA-65 (\(id.dsa_public_key_bytes) B)",
                    value: "\(id.dsa_public_key_sha256.prefix(16))..."
                )
                telemetryLine("AEAD Backup Cipher", value: id.aead_algorithm)

                Button {
                    LocalExpiringClipboard.copyPublic(id.resolvedDid)
                    statusBanner = "Copied public DID \(id.resolvedDid.prefix(24))... (non-secret)."
                } label: {
                    HStack(spacing: 6) {
                        Image(systemName: "doc.on.doc")
                        Text("Copy Public DID")
                    }
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                    .frame(maxWidth: .infinity, minHeight: 44)
                    .background(SelfwarePalette.chromeAccent.opacity(0.12))
                    .overlay(
                        RoundedRectangle(cornerRadius: 10, style: .continuous)
                            .strokeBorder(SelfwarePalette.chromeAccent.opacity(0.45), lineWidth: 1)
                    )
                    .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                }
                .buttonStyle(.plain)
                .reportHigTouchTarget(id: "pq_wallet_copy_did_btn")
                .accessibilityIdentifier("pq_wallet_copy_did_btn")
                .accessibilityLabel("Copy public post-quantum decentralized identifier")

                Button {
                    offlineQrSheetPresentation = OfflineQrSheetPresentation(initialTab: .exportAirGapQr)
                } label: {
                    HStack(spacing: 6) {
                        Image(systemName: "qrcode")
                        Text("Offline SWPQP1 Proof & Air-Gap QR")
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .padding(.horizontal, 10)
                    .padding(.vertical, 8)
                    .frame(maxWidth: .infinity, minHeight: 44)
                    .background(SelfwarePalette.panelAlt)
                    .overlay(
                        RoundedRectangle(cornerRadius: 10, style: .continuous)
                            .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
                    )
                    .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                }
                .buttonStyle(.plain)
                .reportHigTouchTarget(id: "pq_wallet_open_swpqp1_qr_btn")
                .accessibilityIdentifier("pq_wallet_open_swpqp1_qr_btn")
                .accessibilityLabel("Open offline SWPQP1 public proof and Shamir QR transfer sheet")
            } else {
                Text("Loading hardware-sealed NIST FIPS 203/204 identity...")
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.textSecondary)
                Button("Provision / Load PQ Identity") {
                    loadIdentity()
                }
                .font(.caption.weight(.semibold))
                .foregroundStyle(Color.white)
                .frame(maxWidth: .infinity, minHeight: 44)
                .background(Self.primaryCobaltFill)
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                .buttonStyle(.plain)
                .accessibilityIdentifier("pq_wallet_load_identity_btn")
            }
        }
    }

    private var hardwarePostureBadgeLabel: String {
        if hardwarePosture.isSimulator {
            return "SIMULATOR VIRTUAL KEYCHAIN"
        }
        return hardwarePosture.secureEnclaveAvailable
            ? "SECURE ENCLAVE"
            : "KEYCHAIN THIS-DEVICE-ONLY"
    }

    private var hardwarePostureBadgeLevel: HonestStatusBadge.Level {
        (!hardwarePosture.isSimulator && hardwarePosture.secureEnclaveAvailable) ? .verified : .partial
    }

    // MARK: - 2. Biometric-Gated swpq1 Recovery Kit Card

    private var recoveryKeyCard: some View {
        cardContainer {
            HStack(spacing: 8) {
                Text("OFFLINE \(SelfwareBiDi.isolateLtr("SWPQ1")) RECOVERY KEY")
                    .font(.caption.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)
                Spacer()
                if revealedSwpq1Key != nil {
                    HonestStatusBadge("AUTO-MASK \(recoverySecondsRemaining)s", level: .partial)
                        .accessibilityIdentifier("pq_wallet_relock_timer")
                } else {
                    HonestStatusBadge("LOCKED", level: .info)
                }
            }

            if let secretKey = revealedSwpq1Key {
                VStack(alignment: .leading, spacing: 10) {
                    VStack(spacing: 10) {
                        LocalQrCodeImageView(
                            payload: secretKey,
                            size: 168,
                            accessibilityText: "Offline swpq1 post-quantum recovery key QR code"
                        )
                        .accessibilityIdentifier("pq_wallet_swpq1_qr")

                        Text(SelfwareBiDi.isolateLtr(secretKey))
                            .font(.caption.monospaced().weight(.semibold))
                            .foregroundStyle(SelfwarePalette.textPrimary)
                            .fixedSize(horizontal: false, vertical: true)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(10)
                            .background(SelfwarePalette.panelAlt)
                            .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                            .accessibilityIdentifier("pq_wallet_swpq1_secret")
                            .accessibilityLabel(secretKey)
                    }
                    .screenCaptureShield(isProtected: true) {
                        maskRecoveryKey(reason: "Screen capture or backgrounding detected — swpq1 masked.")
                    }

                    HonestStatusBadge("AIRDROP & SHARE SHEET BLOCKED · 0 B CLOUD", level: .verified)

                    HStack(spacing: 8) {
                        Button {
                            LocalExpiringClipboard.copySecret(secretKey, ttlSeconds: 60)
                            statusBanner = "Copied swpq1 recovery key locally only (auto-clears in 60s)."
                        } label: {
                            HStack(spacing: 6) {
                                Image(systemName: "doc.on.clipboard")
                                Text("Copy (Local, 60s)")
                            }
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(Color.white)
                            .frame(maxWidth: .infinity, minHeight: 44)
                            .background(Self.primaryCobaltFill)
                            .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("pq_wallet_copy_swpq1_btn")

                        Button {
                            maskRecoveryKey(reason: "Recovery key masked.")
                        } label: {
                            Text("Hide Now")
                                .font(.caption.weight(.semibold))
                                .foregroundStyle(SelfwarePalette.textPrimary)
                                .padding(.horizontal, 14)
                                .frame(minWidth: 44, minHeight: 44)
                                .background(SelfwarePalette.panelAlt)
                                .overlay(
                                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                                        .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
                                )
                                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("pq_wallet_hide_swpq1_btn")
                    }
                }
            } else {
                Text("\(SelfwareBiDi.isolateLtr("swpq1")) •••• •••• •••• •••• •••• ••••")
                    .font(.caption.monospaced())
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .padding(10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(SelfwarePalette.panelAlt)
                    .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))

                Text("Biometric verification is required before revealing your offline BIP-350 recovery key. Protected by iOS screen-capture shield.")
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)

                Button {
                    unlockAndRevealRecoveryKey()
                } label: {
                    HStack(spacing: 8) {
                        Image(systemName: biometricService.availableModality.systemImageName)
                        Text("Reveal \(SelfwareBiDi.isolateLtr("swpq1")) with \(biometricService.availableModality.displayName)")
                    }
                    .font(.subheadline.weight(.bold))
                    .foregroundStyle(Color.white)
                    .frame(maxWidth: .infinity, minHeight: 48)
                    .background(Self.primaryCobaltFill)
                    .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                }
                .buttonStyle(.plain)
                .disabled(isBusy)
                .reportHigTouchTarget(id: "pq_wallet_reveal_swpq1_btn")
                .accessibilityIdentifier("pq_wallet_reveal_swpq1_btn")
            }
        }
    }

    // MARK: - 3. swpqs1 M-of-N Shamir Split & Reconstruct Ceremony

    private var shamirSplitAndReconstructCard: some View {
        cardContainer {
            HStack(spacing: 8) {
                Text("SHAMIR GF(256) M-OF-N CEREMONY")
                    .font(.caption.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)
                Spacer()
                HonestStatusBadge("SWPQS1", level: .info)
            }

            HStack(spacing: 8) {
                shamirTabButton(tab: .split, title: "Split into Shares", id: "pq_shamir_tab_split")
                shamirTabButton(tab: .reconstruct, title: "Reconstruct Identity", id: "pq_shamir_tab_reconstruct")
            }

            if shamirTab == .split {
                shamirSplitBody
            } else {
                shamirReconstructBody
            }
        }
    }

    private func shamirTabButton(tab: ShamirTab, title: String, id: String) -> some View {
        let selected = (shamirTab == tab)
        return Button {
            shamirTab = tab
            shamirErrorMessage = nil
        } label: {
            Text(title)
                .font(.caption.weight(selected ? .bold : .medium))
                .foregroundStyle(selected ? SelfwarePalette.chromeAccentInk : SelfwarePalette.textSecondary)
                .frame(maxWidth: .infinity, minHeight: 44)
                .background(selected ? SelfwarePalette.chromeAccent.opacity(0.14) : SelfwarePalette.panelAlt)
                .overlay(
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .strokeBorder(
                            selected ? SelfwarePalette.chromeAccent : SelfwarePalette.hairline,
                            lineWidth: selected ? 1.5 : 1
                        )
                )
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
        }
        .buttonStyle(.plain)
        .reportHigTouchTarget(id: id)
        .accessibilityIdentifier(id)
        .accessibilityAddTraits(selected ? [.isSelected] : [])
    }

    private var shamirSplitBody: some View {
        VStack(alignment: .leading, spacing: 10) {
            V44PillFlowLayout(horizontalSpacing: 8, verticalSpacing: 8) {
                presetChip(label: "2-of-3 Recommended", m: 2, n: 3, id: "pq_shamir_preset_2of3")
                presetChip(label: "3-of-5 Vault", m: 3, n: 5, id: "pq_shamir_preset_3of5")
            }

            V44PillFlowLayout(horizontalSpacing: 12, verticalSpacing: 8) {
                thresholdStepper(
                    title: "Need (M)",
                    value: thresholdM,
                    decrementId: "pq_shamir_m_dec",
                    incrementId: "pq_shamir_m_inc",
                    canDecrement: thresholdM > 2,
                    canIncrement: thresholdM < totalN,
                    onDecrement: { thresholdM = max(2, thresholdM - 1) },
                    onIncrement: { thresholdM = min(totalN, thresholdM + 1) }
                )
                thresholdStepper(
                    title: "Total (N)",
                    value: totalN,
                    decrementId: "pq_shamir_n_dec",
                    incrementId: "pq_shamir_n_inc",
                    canDecrement: totalN > max(2, thresholdM),
                    canIncrement: totalN < 7,
                    onDecrement: {
                        totalN = max(2, totalN - 1)
                        thresholdM = min(thresholdM, totalN)
                    },
                    onIncrement: { totalN = min(7, totalN + 1) }
                )
            }

            Button {
                executeShamirSplit()
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: biometricService.availableModality.systemImageName)
                    Text("Split into \(SelfwareBiDi.isolateLtr("\(thresholdM)-of-\(totalN) swpqs1")) Shares")
                        .fixedSize(horizontal: false, vertical: true)
                }
                .font(.subheadline.weight(.bold))
                .foregroundStyle(Color.white)
                .padding(.horizontal, 12)
                .padding(.vertical, 8)
                .frame(maxWidth: .infinity, minHeight: 48)
                .background(Self.primaryCobaltFill)
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            }
            .buttonStyle(.plain)
            .disabled(isBusy)
            .reportHigTouchTarget(id: "pq_shamir_split_btn")
            .accessibilityIdentifier("pq_shamir_split_btn")

            if let kit = activeShamirKit, !kit.sharesBech32m.isEmpty {
                let safeIdx = min(max(activeShareIndex, 0), kit.sharesBech32m.count - 1)
                let currentShare = kit.sharesBech32m[safeIdx]
                let isStored = confirmedOfflineShareIndices.contains(safeIdx)

                VStack(alignment: .leading, spacing: 10) {
                    HStack {
                        Text("SHARE \(safeIdx + 1) OF \(kit.totalN) · NEED \(kit.thresholdM)")
                            .font(.caption.monospaced().weight(.bold))
                            .foregroundStyle(SelfwarePalette.textPrimary)
                        Spacer()
                        HonestStatusBadge(
                            isStored ? "STORED OFFLINE" : "UNCONFIRMED",
                            level: isStored ? .verified : .partial
                        )
                    }

                    VStack(spacing: 8) {
                        LocalQrCodeImageView(
                            payload: currentShare,
                            size: 156,
                            accessibilityText: "Shamir share \(safeIdx + 1) of \(kit.totalN) offline QR code"
                        )
                        .accessibilityIdentifier("pq_shamir_share_qr_\(safeIdx + 1)")

                        Text(SelfwareBiDi.isolateLtr(currentShare))
                            .font(.caption2.monospaced().weight(.semibold))
                            .foregroundStyle(SelfwarePalette.textPrimary)
                            .fixedSize(horizontal: false, vertical: true)
                            .padding(8)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(SelfwarePalette.panel)
                            .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                            .accessibilityIdentifier("pq_shamir_share_text_\(safeIdx + 1)")
                            .accessibilityLabel(currentShare)
                    }
                    .screenCaptureShield(isProtected: true) {
                        activeShamirKit = nil
                        confirmedOfflineShareIndices = []
                        statusBanner = "Screen capture detected — Shamir shares cleared from memory."
                    }

                    HStack(spacing: 8) {
                        Button {
                            activeShareIndex = max(0, safeIdx - 1)
                        } label: {
                            Image(systemName: "chevron.left")
                                .frame(minWidth: 44, minHeight: 44)
                        }
                        .buttonStyle(.bordered)
                        .disabled(safeIdx == 0)
                        .accessibilityIdentifier("pq_shamir_prev_share_btn")
                        .accessibilityLabel("Previous share")

                        Button {
                            LocalExpiringClipboard.copySecret(currentShare, ttlSeconds: 60)
                            statusBanner = "Copied Share #\(safeIdx + 1) locally only (60s auto-clear)."
                        } label: {
                            Text("Copy (60s)")
                                .font(.caption.weight(.semibold))
                                .frame(maxWidth: .infinity, minHeight: 44)
                        }
                        .buttonStyle(.bordered)
                        .tint(SelfwarePalette.chromeAccentInk)
                        .accessibilityIdentifier("pq_shamir_copy_share_\(safeIdx + 1)")

                        Button {
                            if isStored {
                                confirmedOfflineShareIndices.remove(safeIdx)
                            } else {
                                confirmedOfflineShareIndices.insert(safeIdx)
                            }
                        } label: {
                            Text(isStored ? "Stored ✓" : "Mark Stored")
                                .font(.caption.weight(.semibold))
                                .frame(maxWidth: .infinity, minHeight: 44)
                        }
                        .buttonStyle(.borderedProminent)
                        .tint(isStored ? Self.verifiedEmeraldFill : Self.primaryCobaltFill)
                        .accessibilityIdentifier("pq_shamir_confirm_stored_\(safeIdx + 1)")

                        Button {
                            activeShareIndex = min(kit.sharesBech32m.count - 1, safeIdx + 1)
                        } label: {
                            Image(systemName: "chevron.right")
                                .frame(minWidth: 44, minHeight: 44)
                        }
                        .buttonStyle(.bordered)
                        .disabled(safeIdx >= kit.sharesBech32m.count - 1)
                        .accessibilityIdentifier("pq_shamir_next_share_btn")
                        .accessibilityLabel("Next share")
                    }

                    Button {
                        offlineQrSheetPresentation = OfflineQrSheetPresentation(initialTab: .exportAirGapQr)
                    } label: {
                        HStack(spacing: 6) {
                            Image(systemName: "qrcode")
                            Text("Open Air-Gap Second-Device QR Sheet")
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(SelfwarePalette.chromeAccentInk)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 8)
                        .frame(maxWidth: .infinity, minHeight: 44)
                        .background(SelfwarePalette.chromeAccent.opacity(0.12))
                        .overlay(
                            RoundedRectangle(cornerRadius: 8, style: .continuous)
                                .strokeBorder(SelfwarePalette.chromeAccent.opacity(0.45), lineWidth: 1)
                        )
                        .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("pq_shamir_open_qr_sheet_btn")

                    Button {
                        activeShamirKit = nil
                        confirmedOfflineShareIndices = []
                        statusBanner = "Cleared Shamir shares from screen memory."
                    } label: {
                        Text("Done · Clear Shares from Screen")
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(SelfwarePalette.textPrimary)
                            .frame(maxWidth: .infinity, minHeight: 44)
                            .background(SelfwarePalette.panel)
                            .overlay(
                                RoundedRectangle(cornerRadius: 8, style: .continuous)
                                    .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
                            )
                            .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("pq_shamir_wipe_screen_btn")
                }
                .padding(12)
                .background(SelfwarePalette.panelAlt)
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            }
        }
    }

    private func presetChip(label: String, m: Int, n: Int, id: String) -> some View {
        let selected = (thresholdM == m && totalN == n)
        return Button {
            thresholdM = m
            totalN = n
        } label: {
            Text(label)
                .font(.caption.monospaced().weight(selected ? .bold : .medium))
                .foregroundStyle(selected ? SelfwarePalette.chromeAccentInk : SelfwarePalette.textPrimary)
                .padding(.horizontal, 12)
                .frame(minHeight: 44)
                .background(selected ? SelfwarePalette.chromeAccent.opacity(0.14) : SelfwarePalette.panelAlt)
                .overlay(
                    Capsule()
                        .strokeBorder(
                            selected ? SelfwarePalette.chromeAccent : SelfwarePalette.hairline,
                            lineWidth: selected ? 1.5 : 1
                        )
                )
                .clipShape(Capsule())
        }
        .buttonStyle(.plain)
        .reportHigTouchTarget(id: id)
        .accessibilityIdentifier(id)
        .accessibilityAddTraits(selected ? [.isSelected] : [])
    }

    private func thresholdStepper(
        title: String,
        value: Int,
        decrementId: String,
        incrementId: String,
        canDecrement: Bool,
        canIncrement: Bool,
        onDecrement: @escaping () -> Void,
        onIncrement: @escaping () -> Void
    ) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title)
                .font(.caption2.monospaced())
                .foregroundStyle(SelfwarePalette.textMuted)
            HStack(spacing: 6) {
                Button(action: onDecrement) {
                    Image(systemName: "minus")
                        .font(.caption.weight(.bold))
                        .foregroundStyle(canDecrement ? SelfwarePalette.textPrimary : SelfwarePalette.textMuted)
                        .frame(minWidth: 44, minHeight: 44)
                        .background(SelfwarePalette.panelAlt)
                        .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                }
                .buttonStyle(.plain)
                .disabled(!canDecrement)
                .reportHigTouchTarget(id: decrementId)
                .accessibilityIdentifier(decrementId)
                .accessibilityLabel("Decrease \(title)")

                Text("\(value)")
                    .font(.subheadline.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .frame(minWidth: 24)

                Button(action: onIncrement) {
                    Image(systemName: "plus")
                        .font(.caption.weight(.bold))
                        .foregroundStyle(canIncrement ? SelfwarePalette.textPrimary : SelfwarePalette.textMuted)
                        .frame(minWidth: 44, minHeight: 44)
                        .background(SelfwarePalette.panelAlt)
                        .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                }
                .buttonStyle(.plain)
                .disabled(!canIncrement)
                .reportHigTouchTarget(id: incrementId)
                .accessibilityIdentifier(incrementId)
                .accessibilityLabel("Increase \(title)")
            }
        }
    }

    private var shamirReconstructBody: some View {
        let requiredM = Int(collectedShares.first?.metadata.thresholdM ?? 2)
        let readyToReconstruct = !collectedShares.isEmpty && collectedShares.count >= requiredM

        return VStack(alignment: .leading, spacing: 10) {
            Text("Collect M valid \(SelfwareBiDi.isolateLtr("swpqs1")) shares offline to deterministically reconstruct and seal your \(SelfwareBiDi.isolateLtr("FIPS 203/204")) identity.")
                .font(.caption)
                .foregroundStyle(SelfwarePalette.textSecondary)
                .fixedSize(horizontal: false, vertical: true)

            HStack(spacing: 8) {
                TextField("Paste swpqs1... share", text: $sharePasteInput)
                    .textFieldStyle(.roundedBorder)
                    .font(.caption.monospaced())
                    .autocorrectionDisabled(true)
                    .accessibilityIdentifier("pq_shamir_paste_input")
                    .accessibilityLabel("Paste Shamir recovery share")

                Button {
                    validateAndAddShare(sharePasteInput)
                } label: {
                    Text("Add")
                        .font(.caption.weight(.bold))
                        .foregroundStyle(Color.white)
                        .padding(.horizontal, 14)
                        .frame(minWidth: 44, minHeight: 44)
                        .background(Self.primaryCobaltFill)
                        .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                }
                .buttonStyle(.plain)
                .disabled(sharePasteInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                .accessibilityIdentifier("pq_shamir_add_share_btn")
            }

            Button {
                if let onScanOfflineQr {
                    onScanOfflineQr { scanned in
                        validateAndAddShare(scanned)
                    }
                } else {
                    offlineQrSheetPresentation = OfflineQrSheetPresentation(initialTab: .importOfflineQr)
                }
            } label: {
                HStack(spacing: 6) {
                    Image(systemName: onScanOfflineQr != nil ? "qrcode.viewfinder" : "photo.on.rectangle")
                    Text(
                        onScanOfflineQr != nil
                            ? "Scan Offline QR (Camera · \(SelfwareBiDi.isolateLtr("0 B Cloud")))"
                            : "Scan / Import Offline QR (\(SelfwareBiDi.isolateLtr("0 B Cloud")))"
                    )
                    .fixedSize(horizontal: false, vertical: true)
                }
                .font(.caption.weight(.semibold))
                .foregroundStyle(SelfwarePalette.chromeAccentInk)
                .padding(.horizontal, 10)
                .padding(.vertical, 8)
                .frame(maxWidth: .infinity, minHeight: 44)
                .background(SelfwarePalette.chromeAccent.opacity(0.12))
                .overlay(
                    RoundedRectangle(cornerRadius: 8, style: .continuous)
                        .strokeBorder(SelfwarePalette.chromeAccent.opacity(0.45), lineWidth: 1)
                )
                .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("pq_shamir_scan_qr_btn")

            if let err = shamirErrorMessage {
                Text(err)
                    .font(.caption.monospaced())
                    .foregroundStyle(SelfwarePalette.statusBlockedInk)
                    .padding(8)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(SelfwarePalette.statusBlocked.opacity(0.10))
                    .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                    .accessibilityIdentifier("pq_shamir_reconstruct_error")
            }

            if !collectedShares.isEmpty {
                HStack {
                    Text("VALIDATED SHARES (\(collectedShares.count) / \(requiredM) NEEDED)")
                        .font(.caption2.monospaced().weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textMuted)
                    Spacer()
                    HonestStatusBadge(
                        readyToReconstruct ? "QUORUM MET" : "NEED \(max(0, requiredM - collectedShares.count)) MORE",
                        level: readyToReconstruct ? .verified : .partial
                    )
                }

                ForEach(collectedShares) { item in
                    HStack(spacing: 8) {
                        Text(
                            "Share #\(item.metadata.shareIndex) of \(item.metadata.totalN) (need \(item.metadata.thresholdM)) · fp:\(item.metadata.rootFpPrefixHex)"
                        )
                        .font(.caption2.monospaced().weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        Spacer()
                        Button {
                            collectedShares.removeAll { $0.id == item.id }
                            shamirErrorMessage = nil
                        } label: {
                            Image(systemName: "trash")
                                .font(.caption)
                                .foregroundStyle(SelfwarePalette.statusBlockedInk)
                                .frame(minWidth: 44, minHeight: 44)
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("pq_shamir_remove_share_\(item.metadata.shareIndex)")
                        .accessibilityLabel("Remove share \(item.metadata.shareIndex)")
                    }
                    .padding(.horizontal, 10)
                    .background(SelfwarePalette.panelAlt)
                    .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                }
            }

            Button {
                executeShamirReconstruct()
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: biometricService.availableModality.systemImageName)
                    Text("Reconstruct & Seal Identity")
                }
                .font(.subheadline.weight(.bold))
                .foregroundStyle(Color.white)
                .frame(maxWidth: .infinity, minHeight: 48)
                .background(readyToReconstruct ? Self.verifiedEmeraldFill : SelfwarePalette.textMuted.opacity(0.45))
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            }
            .buttonStyle(.plain)
            .disabled(!readyToReconstruct || isBusy)
            .accessibilityIdentifier("pq_shamir_reconstruct_btn")
        }
    }

    // MARK: - 4. Burnable Ephemeral Session Card

    private var burnableSessionCard: some View {
        cardContainer {
            HStack {
                Text("BURNABLE EPHEMERAL SESSION")
                    .font(.caption.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .accessibilityAddTraits(.isHeader)
                Spacer()
                HonestStatusBadge(
                    burnableSessionActive ? "EPHEMERAL ACTIVE" : "PERSISTENT VAULT",
                    level: burnableSessionActive ? .partial : .info
                )
                .accessibilityIdentifier("pq_wallet_burnable_badge")
            }

            Toggle(isOn: Binding(
                get: { burnableSessionActive },
                set: { newValue in toggleBurnableSession(enabled: newValue) }
            )) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Auto-Burn Confidant Session (15m TTL)")
                        .font(.subheadline.weight(.medium))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                    Text("Zeroizes ephemeral RAM & KV cache on timeout or 1-tap burn.")
                        .font(.caption2)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                }
            }
            .toggleStyle(SelfwareCapsuleSwitchToggleStyle(activeTint: SelfwarePalette.chromeAccent))
            .frame(minHeight: 44)
            .reportHigTouchTarget(id: "pq_wallet_burnable_toggle")
            .accessibilityIdentifier("pq_wallet_burnable_toggle")

            if let vaultSecurityStatus {
                telemetryLine("Last Security Op", value: vaultSecurityStatus)
            }

            if burnableSessionActive {
                Button {
                    burnSessionNow()
                } label: {
                    HStack(spacing: 6) {
                        Image(systemName: "flame.fill")
                        Text("Burn Ephemeral Session Now")
                    }
                    .font(.caption.weight(.bold))
                    .foregroundStyle(SelfwarePalette.statusBlockedInk)
                    .frame(maxWidth: .infinity, minHeight: 44)
                    .background(SelfwarePalette.statusBlocked.opacity(0.12))
                    .overlay(
                        RoundedRectangle(cornerRadius: 10, style: .continuous)
                            .strokeBorder(SelfwarePalette.statusBlocked.opacity(0.5), lineWidth: 1)
                    )
                    .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("pq_wallet_burn_now_btn")
            }
        }
    }

    // MARK: - 5. 1-Tap Cryptographic Shred (Danger Zone)

    private var shredDangerZoneCard: some View {
        cardContainer(borderColor: SelfwarePalette.statusBlocked.opacity(0.45)) {
            HStack {
                Text("DANGER ZONE · CRYPTOGRAPHIC SHRED")
                    .font(.caption.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.statusBlockedInk)
                    .accessibilityAddTraits(.isHeader)
                Spacer()
                HonestStatusBadge("IRREVERSIBLE", level: .blocked)
            }

            Text("Zeroizes local \(SelfwareBiDi.isolateLtr("ML-KEM-768")) / \(SelfwareBiDi.isolateLtr("ML-DSA-65")) identity files, RAM material, and platform Keychain slots. Ensure your offline \(SelfwareBiDi.isolateLtr("swpq1")) or \(SelfwareBiDi.isolateLtr("swpqs1")) shares are backed up first.")
                .font(.caption)
                .foregroundStyle(SelfwarePalette.textSecondary)
                .fixedSize(horizontal: false, vertical: true)

            if let receipt = shredReceipt {
                Text(receipt.dual_custody_notice)
                    .font(.caption.monospaced())
                    .foregroundStyle(SelfwarePalette.statusPartialInk)
                    .padding(10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(SelfwarePalette.statusPartial.opacity(0.12))
                    .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                    .accessibilityIdentifier("pq_wallet_shred_receipt")
            }

            Button {
                shredConfirmationPayload = VoiceClarificationPayload(
                    domain: "destructive_confirm",
                    question: "Permanently shred this device's Post-Quantum Identity and hardware Keychain keys?",
                    options: ["Shred Identity & Keys"],
                    riskLevel: "critical",
                    requiresBiometric: true,
                    dismissible: false,
                    confirmationNonce: "swconf_shred_\(UUID().uuidString.replacingOccurrences(of: "-", with: "").prefix(16))",
                    pendingTool: "shred_pq_identity",
                    pendingTarget: identity?.resolvedDid ?? "device_pq_vault"
                )
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: "trash.slash.fill")
                    Text("1-Tap Cryptographic Shred")
                }
                .font(.subheadline.weight(.bold))
                .foregroundStyle(Color.white)
                .frame(maxWidth: .infinity, minHeight: 48)
                .background(Self.criticalRoseFill)
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            }
            .buttonStyle(.plain)
            .disabled(isBusy)
            .reportHigTouchTarget(id: "pq_wallet_shred_btn")
            .accessibilityIdentifier("pq_wallet_shred_btn")
        }
    }

    // MARK: - Actions

    private func loadIdentity() {
        errorBanner = nil
        do {
            let loaded = try actions.onLoadIdentity()
            identity = loaded
            cloudEgressBytes = max(cloudEgressBytes, loaded.cloud_bytes_sent)
        } catch {
            errorBanner = error.localizedDescription
        }
    }

    private func approvePreparedIntent(_ intent: PqIdentityWalletPayload) {
        let nonce = intent.confirmationNonce
            ?? "swconf_wallet_\(UUID().uuidString.replacingOccurrences(of: "-", with: "").prefix(16))"
        isApprovingIntent = true
        errorBanner = nil

        Task {
            do {
                let proof = try await biometricService.authenticate(
                    nonce: nonce,
                    intentSummary: "pq_wallet|\(intent.op)|\(intent.amount ?? "")|\(intent.recipient ?? "")",
                    localizedReason: "Approve post-quantum wallet operation '\(intent.op)'"
                )
                let receiptText = try actions.onApprovePreparedIntent(intent, proof)
                await MainActor.run {
                    isApprovingIntent = false
                    activeWalletIntent = nil
                    statusBanner = receiptText
                }
            } catch {
                await MainActor.run {
                    isApprovingIntent = false
                    errorBanner = error.localizedDescription
                }
            }
        }
    }

    private func unlockAndRevealRecoveryKey() {
        let nonce = "swconf_swpq1_\(UUID().uuidString.replacingOccurrences(of: "-", with: "").prefix(16))"
        isBusy = true
        errorBanner = nil

        Task {
            do {
                let proof = try await biometricService.authenticate(
                    nonce: nonce,
                    intentSummary: "export_swpq1_recovery_key|\(identity?.recovery_fingerprint_hex ?? "device")",
                    localizedReason: "Authenticate to reveal your offline swpq1 post-quantum recovery key"
                )
                let exported = try actions.onExportRecoveryKey(proof)
                await MainActor.run {
                    isBusy = false
                    cloudEgressBytes = max(cloudEgressBytes, exported.egress_cloud_bytes)
                    revealedSwpq1Key = exported.recovery_key_swpq1
                    startRecoveryRelockCountdown(seconds: 60)
                    statusBanner = "Recovery key unlocked locally (auto-masks in 60s, 0 B cloud)."
                }
            } catch {
                await MainActor.run {
                    isBusy = false
                    errorBanner = error.localizedDescription
                }
            }
        }
    }

    private func startRecoveryRelockCountdown(seconds: Int) {
        recoveryRelockTask?.cancel()
        recoverySecondsRemaining = seconds
        recoveryRelockTask = Task {
            for remaining in stride(from: seconds - 1, through: 0, by: -1) {
                try? await Task.sleep(nanoseconds: 1_000_000_000)
                if Task.isCancelled { return }
                await MainActor.run {
                    recoverySecondsRemaining = remaining
                    if remaining == 0 {
                        maskRecoveryKey(reason: "Recovery key auto-masked after 60s timeout.")
                    }
                }
            }
        }
    }

    private func maskRecoveryKey(reason: String?) {
        recoveryRelockTask?.cancel()
        recoveryRelockTask = nil
        revealedSwpq1Key = nil
        recoverySecondsRemaining = 0
        if let reason {
            statusBanner = reason
        }
    }

    private func executeShamirSplit() {
        let m = UInt8(min(max(thresholdM, 2), 7))
        let n = UInt8(min(max(totalN, Int(m)), 7))
        let nonce = "swconf_split_\(UUID().uuidString.replacingOccurrences(of: "-", with: "").prefix(16))"
        isBusy = true
        errorBanner = nil

        Task {
            do {
                let proof = try await biometricService.authenticate(
                    nonce: nonce,
                    intentSummary: "shamir_split|\(m)_of_\(n)|\(identity?.recovery_fingerprint_hex ?? "device")",
                    localizedReason: "Authenticate to split your swpq1 identity into \(m)-of-\(n) Shamir shares"
                )
                let kit = try actions.onSplitShamirShares(m, n, proof)
                await MainActor.run {
                    isBusy = false
                    activeShamirKit = kit
                    activeShareIndex = 0
                    confirmedOfflineShareIndices = []
                    cloudEgressBytes = max(cloudEgressBytes, kit.cloudEgressBytes)
                    statusBanner = "Generated \(kit.thresholdM)-of-\(kit.totalN) swpqs1 shares locally (0 B cloud)."
                }
            } catch {
                await MainActor.run {
                    isBusy = false
                    errorBanner = error.localizedDescription
                }
            }
        }
    }

    private func validateAndAddShare(_ rawInput: String) {
        let trimmed = rawInput.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        shamirErrorMessage = nil

        do {
            let meta = try actions.onDecodeShamirShare(trimmed)
            if let existing = collectedShares.first {
                if existing.metadata.rootFpPrefixHex != meta.rootFpPrefixHex {
                    shamirErrorMessage = "Share fingerprint mismatch (\(meta.rootFpPrefixHex) != \(existing.metadata.rootFpPrefixHex)). All shares must belong to the same recovery root."
                    return
                }
                if existing.metadata.thresholdM != meta.thresholdM || existing.metadata.totalN != meta.totalN {
                    shamirErrorMessage = "Share parameters mismatch (\(meta.thresholdM)-of-\(meta.totalN) != \(existing.metadata.thresholdM)-of-\(existing.metadata.totalN))."
                    return
                }
            }
            if collectedShares.contains(where: { $0.metadata.shareIndex == meta.shareIndex }) {
                shamirErrorMessage = "Duplicate Share #\(meta.shareIndex) already added."
                return
            }
            collectedShares.append(ValidatedShareItem(rawShare: trimmed, metadata: meta))
            sharePasteInput = ""
        } catch {
            shamirErrorMessage = error.localizedDescription
        }
    }

    private func executeShamirReconstruct() {
        let shares = collectedShares.map(\.rawShare)
        let nonce = "swconf_recon_\(UUID().uuidString.replacingOccurrences(of: "-", with: "").prefix(16))"
        isBusy = true
        shamirErrorMessage = nil
        errorBanner = nil

        Task {
            do {
                let proof = try await biometricService.authenticate(
                    nonce: nonce,
                    intentSummary: "shamir_reconstruct|\(shares.count)_shares",
                    localizedReason: "Authenticate to reconstruct and seal your Post-Quantum Identity from \(shares.count) shares"
                )
                let recovered = try actions.onReconstructShamirShares(shares, proof)
                await MainActor.run {
                    isBusy = false
                    identity = recovered
                    collectedShares = []
                    cloudEgressBytes = max(cloudEgressBytes, recovered.cloud_bytes_sent)
                    statusBanner = "Reconstructed & sealed sovereign identity \(recovered.resolvedDid) (0 B cloud)."
                }
            } catch {
                await MainActor.run {
                    isBusy = false
                    shamirErrorMessage = error.localizedDescription
                }
            }
        }
    }

    private func toggleBurnableSession(enabled: Bool) {
        errorBanner = nil
        do {
            let payload = try actions.onToggleBurnableSession(enabled)
            burnableSessionActive = payload.burnableActive ?? (payload.status == "burnable_session_active")
            vaultSecurityStatus = payload.status
            cloudEgressBytes = max(cloudEgressBytes, payload.cloudEgressBytes)
            statusBanner = burnableSessionActive
                ? "Burnable ephemeral session armed (0 B cloud)."
                : "Returned to encrypted persistent vault mode."
        } catch {
            errorBanner = error.localizedDescription
        }
    }

    private func burnSessionNow() {
        errorBanner = nil
        do {
            let payload = try actions.onBurnSessionNow()
            burnableSessionActive = false
            vaultSecurityStatus = payload.status
            cloudEgressBytes = max(cloudEgressBytes, payload.cloudEgressBytes)
            statusBanner = "Ephemeral session burned and KV cache zeroized (0 B cloud)."
        } catch {
            errorBanner = error.localizedDescription
        }
    }

    private func executeShred(proof: BiometricApprovalProofModel) {
        isBusy = true
        errorBanner = nil
        do {
            let receipt = try actions.onShredIdentity(proof)
            _ = SelfwareKeychainVaultKey().deleteAllHardwareKeys()
            wipeAllVisibleSecrets()
            shredReceipt = receipt
            identity = nil
            cloudEgressBytes = max(cloudEgressBytes, receipt.cloud_bytes_sent)
            statusBanner = "Shredded \(receipt.identity_files_shredded) PQ identity file(s) & platform Keychain keys."
            isBusy = false
        } catch {
            isBusy = false
            errorBanner = error.localizedDescription
        }
    }

    private func wipeAllVisibleSecrets() {
        recoveryRelockTask?.cancel()
        recoveryRelockTask = nil
        revealedSwpq1Key = nil
        recoverySecondsRemaining = 0
        activeShamirKit = nil
        confirmedOfflineShareIndices = []
        collectedShares = []
        sharePasteInput = ""
        offlineQrSheetPresentation = nil
    }

    // MARK: - Layout Helpers

    private func cardContainer<Content: View>(
        borderColor: Color = SelfwarePalette.hairline,
        @ViewBuilder content: () -> Content
    ) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            content()
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(SelfwarePalette.panel)
        .overlay(
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .strokeBorder(borderColor, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
    }

    private func telemetryLine(_ label: String, value: String) -> some View {
        let isolatedLabel = SelfwareBiDi.isolateTechnicalTokens(in: label)
        let isolatedValue = SelfwareBiDi.isolateLtr(value)
        return Group {
            if dynamicTypeSize.isAccessibilitySize {
                VStack(alignment: .leading, spacing: 2) {
                    Text(isolatedLabel)
                        .font(.caption)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                        .accessibilityLabel(label)
                    Text(isolatedValue)
                        .font(.caption.monospaced().weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityLabel(value)
                }
            } else {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Text(isolatedLabel)
                        .font(.caption)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                        .accessibilityLabel(label)
                    Spacer(minLength: 4)
                    Text(isolatedValue)
                        .font(.caption.monospaced().weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .lineLimit(1)
                        .accessibilityLabel(value)
                }
            }
        }
    }

    private func bannerView(_ text: String, isError: Bool) -> some View {
        Text(SelfwareBiDi.isolateTechnicalTokens(in: text))
            .font(.caption.monospaced())
            .foregroundStyle(isError ? SelfwarePalette.statusBlockedInk : SelfwarePalette.statusVerifiedInk)
            .fixedSize(horizontal: false, vertical: true)
            .padding(10)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background((isError ? SelfwarePalette.statusBlocked : SelfwarePalette.statusVerified).opacity(0.10))
            .overlay(
                RoundedRectangle(cornerRadius: 8, style: .continuous)
                    .strokeBorder(
                        (isError ? SelfwarePalette.statusBlocked : SelfwarePalette.statusVerified).opacity(0.4),
                        lineWidth: 1
                    )
            )
            .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
            .accessibilityLabel(text)
    }
}

/// Pure-SwiftUI capsule switch style rendering identically across iOS 16+ and macOS `ImageRenderer`.
private struct SelfwareCapsuleSwitchToggleStyle: ToggleStyle {
    let activeTint: Color

    func makeBody(configuration: Configuration) -> some View {
        HStack(alignment: .center, spacing: 12) {
            configuration.label
                .frame(maxWidth: .infinity, alignment: .leading)
            Button {
                withAnimation(.easeInOut(duration: 0.16)) {
                    configuration.isOn.toggle()
                }
            } label: {
                ZStack(alignment: configuration.isOn ? .trailing : .leading) {
                    Capsule()
                        .fill(configuration.isOn ? activeTint : SelfwarePalette.hairline)
                        .frame(width: 48, height: 28)
                    Circle()
                        .fill(Color.white)
                        .shadow(color: Color.black.opacity(0.14), radius: 2, y: 1)
                        .frame(width: 24, height: 24)
                        .padding(2)
                }
                .frame(minWidth: 48, minHeight: 44)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityAddTraits(.isButton)
            .accessibilityValue(configuration.isOn ? "On" : "Off")
        }
    }
}

// MARK: - Built-In Offline Shamir & SWPQP1 Air-Gap QR Sheet (CoreImage + PhotosPicker + CIDetector)

public struct PqOfflineShamirQrSheet: View {
    public enum ExportPayloadKind: String, CaseIterable, Identifiable, Sendable {
        case shamirShares = "shamir_shares"
        case swpqp1Proof = "swpqp1_proof"

        public var id: String { rawValue }
    }

    public let initialTab: PqSovereignWalletView.OfflineQrSheetTab
    public let publicDid: String?
    public let shamirKit: ShamirRecoveryKitModel?
    public let initialShareIndex: Int
    public let onImportShamirShare: (String) -> Void
    public let onSensitiveCaptureDetected: (() -> Void)?
    public let onClose: () -> Void

    @State private var activeTab: PqSovereignWalletView.OfflineQrSheetTab
    @State private var exportKind: ExportPayloadKind
    @State private var shareIndex: Int
    @State private var swpqp1Frames: [String]
    @State private var proofFrameIndex: Int = 0
    @State private var uriPasteInput: String = ""
    @State private var collectedSwpqp1ImportFrames: [String] = []
    @State private var importFeedbackMessage: String?
    @State private var importErrorMessage: String?
    #if canImport(PhotosUI)
    @State private var selectedPhotoItem: PhotosPickerItem?
    #endif

    private static let cobaltFill = Color(red: 0.114, green: 0.306, blue: 0.847)
    private static let emeraldFill = Color(red: 0.024, green: 0.373, blue: 0.275)

    public init(
        initialTab: PqSovereignWalletView.OfflineQrSheetTab = .exportAirGapQr,
        publicDid: String? = nil,
        shamirKit: ShamirRecoveryKitModel? = nil,
        initialShareIndex: Int = 0,
        onImportShamirShare: @escaping (String) -> Void,
        onSensitiveCaptureDetected: (() -> Void)? = nil,
        onClose: @escaping () -> Void
    ) {
        self.initialTab = initialTab
        self.publicDid = publicDid
        self.shamirKit = shamirKit
        self.initialShareIndex = initialShareIndex
        self.onImportShamirShare = onImportShamirShare
        self.onSensitiveCaptureDetected = onSensitiveCaptureDetected
        self.onClose = onClose
        self._activeTab = State(initialValue: initialTab)
        let hasShares = !(shamirKit?.sharesBech32m.isEmpty ?? true)
        self._exportKind = State(initialValue: hasShares ? .shamirShares : .swpqp1Proof)
        self._shareIndex = State(initialValue: max(0, initialShareIndex))
        self._swpqp1Frames = State(initialValue: Swpqp1MultiQrEngine.generateTenQrFrames())
    }

    public var body: some View {
        VStack(spacing: 0) {
            sheetHeader
            Divider().background(SelfwarePalette.hairline)

            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    modeSelectorBar

                    if activeTab == .exportAirGapQr {
                        exportAirGapQrCard
                    } else {
                        importOfflineQrCard
                    }
                }
                .padding(16)
            }
            .scrollDismissesKeyboard(.immediately)
        }
        .background(SelfwarePalette.canvas.ignoresSafeArea())
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("pq_offline_shamir_qr_sheet")
    }

    private var sheetHeader: some View {
        HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                Text("Offline Air-Gap QR Transfer")
                    .font(.headline.weight(.bold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)
                Text("CoreImage CIQRCodeGenerator + CIDetector · 0\u{00A0}B Cloud")
                    .font(.caption2.monospaced())
                    .foregroundStyle(SelfwarePalette.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: 4)
            HonestStatusBadge("0\u{00A0}B EGRESS", level: .verified)
            Button(action: onClose) {
                Text("Done")
                    .font(.callout.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                    .frame(minWidth: 44, minHeight: 44)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("pq_offline_qr_sheet_close_btn")
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
        .background(SelfwarePalette.panel)
    }

    private var modeSelectorBar: some View {
        HStack(spacing: 8) {
            sheetTabButton(
                tab: .exportAirGapQr,
                title: "Air-Gap Export QR",
                icon: "qrcode",
                id: "pq_offline_qr_tab_export"
            )
            sheetTabButton(
                tab: .importOfflineQr,
                title: "Import / Decode QR",
                icon: "photo.on.rectangle",
                id: "pq_offline_qr_tab_import"
            )
        }
    }

    private func sheetTabButton(
        tab: PqSovereignWalletView.OfflineQrSheetTab,
        title: String,
        icon: String,
        id: String
    ) -> some View {
        let selected = activeTab == tab
        return Button {
            activeTab = tab
            importErrorMessage = nil
        } label: {
            HStack(spacing: 6) {
                Image(systemName: icon)
                Text(title)
                    .lineLimit(1)
                    .minimumScaleFactor(0.82)
            }
            .font(.caption.weight(.bold))
            .foregroundStyle(selected ? Color.white : SelfwarePalette.textPrimary)
            .padding(.horizontal, 10)
            .frame(maxWidth: .infinity, minHeight: 44)
            .background(selected ? Self.cobaltFill : SelfwarePalette.panel)
            .overlay(
                RoundedRectangle(cornerRadius: 10, style: .continuous)
                    .strokeBorder(selected ? Self.cobaltFill : SelfwarePalette.hairline, lineWidth: 1)
            )
            .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier(id)
        .accessibilityAddTraits(selected ? [.isSelected] : [])
    }

    private var exportAirGapQrCard: some View {
        let hasShamirShares = !(shamirKit?.sharesBech32m.isEmpty ?? true)
        return VStack(alignment: .leading, spacing: 12) {
            if hasShamirShares {
                HStack(spacing: 8) {
                    exportKindChip(
                        kind: .shamirShares,
                        title: "Shamir Shares (SWPQS1)",
                        id: "pq_offline_qr_kind_shamir"
                    )
                    exportKindChip(
                        kind: .swpqp1Proof,
                        title: "SWPQP1 Public Proof",
                        id: "pq_offline_qr_kind_swpqp1"
                    )
                }
            }

            if exportKind == .shamirShares, let kit = shamirKit, !kit.sharesBech32m.isEmpty {
                let safeIdx = min(max(0, shareIndex), kit.sharesBech32m.count - 1)
                let rawShare = kit.sharesBech32m[safeIdx]
                let shareUri = PqOfflineShamirQrCodec.encodeShamirShareUri(rawShare)

                HStack {
                    Text("SHAMIR SHARE \(safeIdx + 1) OF \(kit.totalN) (NEED \(kit.thresholdM))")
                        .font(.caption.monospaced().weight(.bold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                    Spacer()
                    HonestStatusBadge("SCREEN SHIELDED", level: .partial)
                }

                VStack(spacing: 10) {
                    highContrastQrBox(
                        payload: shareUri,
                        accessibilityLabel: "Air-gap Shamir share \(safeIdx + 1) of \(kit.totalN) high-contrast QR"
                    )
                    .accessibilityIdentifier("pq_offline_sheet_shamir_qr")

                    Text(SelfwareBiDi.isolateLtr(rawShare))
                        .font(.caption2.monospaced().weight(.semibold))
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(10)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(SelfwarePalette.panelAlt)
                        .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                }
                .screenCaptureShield(isProtected: true) {
                    onSensitiveCaptureDetected?()
                }

                HStack(spacing: 8) {
                    Button {
                        shareIndex = max(0, safeIdx - 1)
                    } label: {
                        Label("Prev", systemImage: "chevron.left")
                            .font(.caption.weight(.semibold))
                            .frame(maxWidth: .infinity, minHeight: 44)
                    }
                    .buttonStyle(.bordered)
                    .disabled(safeIdx == 0)
                    .accessibilityIdentifier("pq_offline_qr_prev_share_btn")

                    Button {
                        LocalExpiringClipboard.copySecret(rawShare, ttlSeconds: 60)
                        importFeedbackMessage = "Copied Share #\(safeIdx + 1) locally (60s auto-clear)."
                    } label: {
                        Text("Copy (60s)")
                            .font(.caption.weight(.bold))
                            .frame(maxWidth: .infinity, minHeight: 44)
                    }
                    .buttonStyle(.borderedProminent)
                    .tint(Self.cobaltFill)
                    .accessibilityIdentifier("pq_offline_qr_copy_share_btn")

                    Button {
                        shareIndex = min(kit.sharesBech32m.count - 1, safeIdx + 1)
                    } label: {
                        Label("Next", systemImage: "chevron.right")
                            .font(.caption.weight(.semibold))
                            .frame(maxWidth: .infinity, minHeight: 44)
                    }
                    .buttonStyle(.bordered)
                    .disabled(safeIdx >= kit.sharesBech32m.count - 1)
                    .accessibilityIdentifier("pq_offline_qr_next_share_btn")
                }
            } else {
                let totalProofPages = swpqp1Frames.count + (publicDid != nil ? 1 : 0)
                let safePage = min(max(0, proofFrameIndex), max(0, totalProofPages - 1))
                let isDidPage = publicDid != nil && safePage == swpqp1Frames.count
                let activePayload = isDidPage
                    ? (publicDid ?? "")
                    : (swpqp1Frames.isEmpty ? "" : swpqp1Frames[min(safePage, swpqp1Frames.count - 1)])

                HStack {
                    Text(
                        isDidPage
                            ? "PUBLIC SOVEREIGN DID (NON-SECRET)"
                            : "SWPQP1 PUBLIC PROOF · FRAME \(safePage + 1) OF \(swpqp1Frames.count)"
                    )
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    Spacer()
                    HonestStatusBadge("PUBLIC · 0\u{00A0}B LEAK", level: .verified)
                }

                Text("High-contrast CoreImage QR for second-device air-gap verification. Discloses 2/8 claims (ML-DSA-65 tier & 0\u{00A0}B cloud) with 6 salted-hidden claims.")
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)

                highContrastQrBox(
                    payload: activePayload,
                    accessibilityLabel: isDidPage
                        ? "Public sovereign DID high-contrast QR code"
                        : "SWPQP1 selective-disclosure proof frame \(safePage + 1) of \(swpqp1Frames.count) QR code"
                )
                .accessibilityIdentifier("pq_offline_sheet_swpqp1_qr")

                Text(SelfwareBiDi.isolateLtr(activePayload))
                    .font(.caption2.monospaced())
                    .foregroundStyle(SelfwarePalette.textSecondary)
                    .lineLimit(3)
                    .padding(10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(SelfwarePalette.panelAlt)
                    .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))

                HStack(spacing: 8) {
                    Button {
                        proofFrameIndex = max(0, safePage - 1)
                    } label: {
                        Label("Prev", systemImage: "chevron.left")
                            .font(.caption.weight(.semibold))
                            .frame(maxWidth: .infinity, minHeight: 44)
                    }
                    .buttonStyle(.bordered)
                    .disabled(safePage == 0)
                    .accessibilityIdentifier("pq_offline_qr_prev_proof_btn")

                    Button {
                        swpqp1Frames = Swpqp1MultiQrEngine.generateTenQrFrames()
                        proofFrameIndex = 0
                    } label: {
                        Text("Fresh Nonce")
                            .font(.caption.weight(.semibold))
                            .frame(maxWidth: .infinity, minHeight: 44)
                    }
                    .buttonStyle(.bordered)
                    .accessibilityIdentifier("pq_offline_qr_refresh_proof_btn")

                    Button {
                        proofFrameIndex = min(max(0, totalProofPages - 1), safePage + 1)
                    } label: {
                        Label("Next", systemImage: "chevron.right")
                            .font(.caption.weight(.semibold))
                            .frame(maxWidth: .infinity, minHeight: 44)
                    }
                    .buttonStyle(.bordered)
                    .disabled(safePage >= totalProofPages - 1)
                    .accessibilityIdentifier("pq_offline_qr_next_proof_btn")
                }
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
    }

    private func exportKindChip(kind: ExportPayloadKind, title: String, id: String) -> some View {
        let selected = exportKind == kind
        return Button {
            exportKind = kind
        } label: {
            Text(title)
                .font(.caption2.weight(.bold))
                .lineLimit(1)
                .minimumScaleFactor(0.8)
                .foregroundStyle(selected ? SelfwarePalette.chromeAccentInk : SelfwarePalette.textSecondary)
                .padding(.horizontal, 10)
                .frame(maxWidth: .infinity, minHeight: 44)
                .background(selected ? SelfwarePalette.chromeAccent.opacity(0.14) : SelfwarePalette.panelAlt)
                .overlay(
                    RoundedRectangle(cornerRadius: 8, style: .continuous)
                        .strokeBorder(selected ? SelfwarePalette.chromeAccent : SelfwarePalette.hairline, lineWidth: 1)
                )
                .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier(id)
    }

    private var importOfflineQrCard: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text("OFFLINE QR IMAGE DECODER & URI PASTE")
                    .font(.caption.monospaced().weight(.bold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer()
                HonestStatusBadge("CIDETECTOR · 0\u{00A0}B", level: .verified)
            }

            Text("Works out-of-the-box on both real devices and simulators: pick a QR image to decode locally with CoreImage CIDetector, or paste a validated offline Shamir URI / share.")
                .font(.caption)
                .foregroundStyle(SelfwarePalette.textSecondary)
                .fixedSize(horizontal: false, vertical: true)

            #if canImport(PhotosUI)
            PhotosPicker(selection: $selectedPhotoItem, matching: .images) {
                HStack(spacing: 8) {
                    Image(systemName: "photo.on.rectangle")
                    Text("Decode QR from Photo Library (Offline)")
                        .fixedSize(horizontal: false, vertical: true)
                }
                .font(.subheadline.weight(.bold))
                .foregroundStyle(Color.white)
                .padding(.horizontal, 12)
                .padding(.vertical, 10)
                .frame(maxWidth: .infinity, minHeight: 48)
                .background(Self.cobaltFill)
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("pq_offline_qr_photos_picker")
            .onChangeCompat(of: selectedPhotoItem) { newItem in
                guard let newItem else { return }
                Task {
                    await decodeSelectedPhotoItem(newItem)
                }
            }
            #endif

            VStack(alignment: .leading, spacing: 8) {
                Text("Validated Offline URI / Payload Paste")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textPrimary)

                TextField(
                    "swpqs1... or selfware://shamir?share=swpqs1... or SWQR1|...",
                    text: $uriPasteInput,
                    axis: .vertical
                )
                .textFieldStyle(.roundedBorder)
                .font(.caption.monospaced())
                .lineLimit(2...5)
                .autocorrectionDisabled(true)
                .accessibilityIdentifier("pq_offline_qr_uri_input")

                Button {
                    processRawOfflineEntries(
                        uriPasteInput
                            .components(separatedBy: .newlines)
                            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
                            .filter { !$0.isEmpty }
                    )
                } label: {
                    HStack(spacing: 6) {
                        Image(systemName: "checkmark.shield.fill")
                        Text("Validate & Import Offline Payload")
                    }
                    .font(.caption.weight(.bold))
                    .foregroundStyle(Color.white)
                    .padding(.horizontal, 12)
                    .frame(maxWidth: .infinity, minHeight: 44)
                    .background(
                        uriPasteInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                            ? SelfwarePalette.textMuted.opacity(0.45)
                            : Self.emeraldFill
                    )
                    .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                }
                .buttonStyle(.plain)
                .disabled(uriPasteInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                .accessibilityIdentifier("pq_offline_qr_import_uri_btn")
            }

            if let feedback = importFeedbackMessage {
                Text(SelfwareBiDi.isolateTechnicalTokens(in: feedback))
                    .font(.caption.monospaced())
                    .foregroundStyle(SelfwarePalette.statusVerifiedInk)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(SelfwarePalette.statusVerified.opacity(0.12))
                    .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                    .accessibilityIdentifier("pq_offline_qr_import_feedback")
            }

            if let err = importErrorMessage {
                Text(SelfwareBiDi.isolateTechnicalTokens(in: err))
                    .font(.caption.monospaced())
                    .foregroundStyle(SelfwarePalette.statusBlockedInk)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(10)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(SelfwarePalette.statusBlocked.opacity(0.12))
                    .clipShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
                    .accessibilityIdentifier("pq_offline_qr_import_error")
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
    }

    private func highContrastQrBox(payload: String, accessibilityLabel: String) -> some View {
        HStack {
            Spacer()
            if let qrImg = PqOfflineShamirQrCodec.renderHighContrastQrImage(payload: payload, size: 208) {
                qrImg
                    .interpolation(.none)
                    .resizable()
                    .scaledToFit()
                    .frame(width: 208, height: 208)
                    .padding(10)
                    .background(Color.white)
                    .overlay(
                        RoundedRectangle(cornerRadius: 12, style: .continuous)
                            .strokeBorder(Color.black.opacity(0.18), lineWidth: 1)
                    )
                    .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    .accessibilityLabel(accessibilityLabel)
            } else {
                LocalQrCodeImageView(payload: payload, size: 208, accessibilityText: accessibilityLabel)
            }
            Spacer()
        }
    }

    #if canImport(PhotosUI)
    @MainActor
    private func decodeSelectedPhotoItem(_ item: PhotosPickerItem) async {
        importErrorMessage = nil
        importFeedbackMessage = nil
        do {
            guard let data = try await item.loadTransferable(type: Data.self), !data.isEmpty else {
                importErrorMessage = PqOfflineQrValidationError.noQrCodeDetectedInImage.localizedDescription
                return
            }
            let decodedStrings = PqOfflineShamirQrCodec.decodeQrStrings(from: data)
            guard !decodedStrings.isEmpty else {
                importErrorMessage = PqOfflineQrValidationError.noQrCodeDetectedInImage.localizedDescription
                return
            }
            processRawOfflineEntries(decodedStrings)
        } catch {
            importErrorMessage = error.localizedDescription
        }
    }
    #endif

    private func processRawOfflineEntries(_ entries: [String]) {
        importErrorMessage = nil
        importFeedbackMessage = nil
        guard !entries.isEmpty else {
            importErrorMessage = PqOfflineQrValidationError.emptyPayload.localizedDescription
            return
        }

        var importedSharesCount = 0
        var importedDid: String?

        for entry in entries {
            do {
                let parsed = try PqOfflineShamirQrCodec.parseValidatedOfflinePayload(entry)
                switch parsed {
                case .shamirShare(let share):
                    onImportShamirShare(share)
                    importedSharesCount += 1
                case .swpqp1Frame(let frame):
                    if !collectedSwpqp1ImportFrames.contains(frame) {
                        collectedSwpqp1ImportFrames.append(frame)
                    }
                case .publicDid(let did):
                    importedDid = did
                }
            } catch {
                importErrorMessage = error.localizedDescription
                return
            }
        }

        uriPasteInput = ""

        if importedSharesCount > 0 {
            importFeedbackMessage = "Validated & queued \(importedSharesCount) Shamir share(s) offline (0 B cloud)."
            onClose()
            return
        }

        if !collectedSwpqp1ImportFrames.isEmpty {
            if collectedSwpqp1ImportFrames.count >= 10 {
                let verdict = Swpqp1MultiQrEngine.verifyQrFramesOffline(Array(collectedSwpqp1ImportFrames.prefix(10)))
                collectedSwpqp1ImportFrames.removeAll()
                if verdict.verified {
                    importFeedbackMessage = verdict.summary
                } else {
                    importErrorMessage = verdict.summary
                }
            } else {
                importFeedbackMessage = "Collected \(collectedSwpqp1ImportFrames.count)/10 SWQR1 frames offline — import remaining frames to verify."
            }
            return
        }

        if let did = importedDid {
            importFeedbackMessage = "Verified offline public sovereign DID: \(did) (0 B cloud)."
        }
    }
}
