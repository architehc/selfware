import Foundation
import SelfwareCoreBridge
import SwiftUI
#if canImport(AVFoundation)
import AVFoundation
#endif
#if canImport(UIKit)
import UIKit
#endif

/// Typed fail-closed validation errors for scanned `selfware://mesh/pair?...` QR payloads.
public enum MeshQrScanError: Error, LocalizedError, Equatable, Sendable {
    case emptyPayload
    case payloadTooLarge
    case forbiddenControlOrBidiCharacters
    case invalidPairingUriPrefix
    case duplicateQueryParameter(String)
    case missingPinnedDesktopPubkey
    case tailnetOptInRequired
    case invalidOrUnroutableEndpoint

    public var errorDescription: String? {
        switch self {
        case .emptyPayload:
            return "Scanned QR payload is empty."
        case .payloadTooLarge:
            return "Blocked: QR payload exceeded 2048-byte maximum pairing URI limit."
        case .forbiddenControlOrBidiCharacters:
            return "Blocked: QR payload contains control, invisible, or BiDi characters."
        case .invalidPairingUriPrefix:
            return "Blocked: QR code is not a selfware://mesh/pair?... pairing link."
        case .duplicateQueryParameter(let name):
            return "Blocked: QR pairing URI contains duplicate '\(name)' query parameter (parameter pollution)."
        case .missingPinnedDesktopPubkey:
            return "Blocked: QR pairing URI is missing a valid 64-hex desktop Ed25519 pubkey (pk=)."
        case .tailnetOptInRequired:
            return "Blocked: Tailscale overlay (100.64.0.0/10 or *.ts.net) requires Sovereign Tailnet opt-in in Control Plane."
        case .invalidOrUnroutableEndpoint:
            return "Blocked: QR pairing endpoint is malformed, cleartext non-loopback http://, or outside private LAN / loopback / Tailscale."
        }
    }
}

/// Pure-Swift validator ensuring every QR code scanned by the camera is a canonical,
/// sovereign `selfware://mesh/pair?...` URI before it ever touches pairing state (`0 B` cloud egress).
public enum MeshQrPairingPayloadValidator {
    public static let maxPayloadBytes: Int = 2048

    /// Returns `true` iff `rawEndpoint` targets a Tailscale CGNAT (`100.64.0.0/10` \ `100.100.100.200`, incl. `::ffff:`)
    /// or MagicDNS (`*.ts.net`) host.
    public static func isTailscaleEndpointUrl(_ rawEndpoint: String) -> Bool {
        AirGapNetworkController.isTailscaleEndpointUrl(rawEndpoint)
    }

    /// Enforces canonical RFC-1123 `*.ts.net` labels (`>= 3` labels, no leading/trailing hyphen, `1..=63` chars).
    public static func isCanonicalTailscaleMagicDnsHost(_ host: String) -> Bool {
        let lower = host.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard lower.hasSuffix(".ts.net"), lower.count <= 253 else { return false }
        let labels = lower.split(separator: ".", omittingEmptySubsequences: false)
        guard labels.count >= 3 else { return false }
        return labels.allSatisfy { label in
            guard !label.isEmpty, label.count <= 63,
                  label.first != "-", label.last != "-"
            else {
                return false
            }
            return label.allSatisfy { ch in
                ch.isASCII && (ch.isLetter || ch.isNumber || ch == "-")
            }
        }
    }

    /// Validates `raw` and returns the canonical trimmed `selfware://mesh/pair?...` URI on success.
    /// Defaults `allowTailnet = false` to enforce strict RFC-1918 + loopback LAN-only mode (Lean 4 `LM1`),
    /// permitting `100.64.0.0/10` and `*.ts.net` only when explicitly opted in (`allowTailnet = true`).
    public static func validateScannedPayload(
        _ raw: String,
        allowTailnet: Bool = false
    ) -> Result<String, MeshQrScanError> {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            return .failure(.emptyPayload)
        }
        guard trimmed.utf8.count <= maxPayloadBytes else {
            return .failure(.payloadTooLarge)
        }
        if containsForbiddenControlOrBidi(trimmed) {
            return .failure(.forbiddenControlOrBidiCharacters)
        }
        guard let components = URLComponents(string: trimmed),
              components.scheme?.lowercased() == "selfware",
              components.host?.lowercased() == "mesh",
              components.path == "/pair",
              let items = components.queryItems,
              !items.isEmpty
        else {
            return .failure(.invalidPairingUriPrefix)
        }

        let endpointKeys: Set<String> = ["ep", "endpoint", "url"]
        let pkKeys: Set<String> = ["pk", "desktop_pubkey_hex", "desktop_public_key_hex", "pubkey"]
        let tlsFpKeys: Set<String> = ["tls_fp", "tls_cert_sha256_hex", "cert_sha256", "tls_fingerprint"]

        let endpointCount = items.filter { endpointKeys.contains($0.name.lowercased()) }.count
        if endpointCount > 1 {
            return .failure(.duplicateQueryParameter("ep"))
        }
        let pkCount = items.filter { pkKeys.contains($0.name.lowercased()) }.count
        if pkCount > 1 {
            return .failure(.duplicateQueryParameter("pk"))
        }
        let tlsFpCount = items.filter { tlsFpKeys.contains($0.name.lowercased()) }.count
        if tlsFpCount > 1 {
            return .failure(.duplicateQueryParameter("tls_fp"))
        }

        let pkValues = items.compactMap { item -> String? in
            guard pkKeys.contains(item.name.lowercased()) else { return nil }
            let val = item.value?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            return val.isEmpty ? nil : val
        }
        guard pkValues.count == 1,
              MeshHexCodec.isValidLowerOrUpperHex(pkValues[0], byteCount: 32)
        else {
            return .failure(.missingPinnedDesktopPubkey)
        }

        let endpointValues = items.compactMap { item -> String? in
            guard endpointKeys.contains(item.name.lowercased()) else { return nil }
            let val = item.value?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            return val.isEmpty ? nil : val
        }
        guard endpointValues.count == 1,
              let endpointUrl = URL(string: endpointValues[0])
        else {
            return .failure(.invalidOrUnroutableEndpoint)
        }
        let tlsFpValues = items.compactMap { item -> String? in
            guard tlsFpKeys.contains(item.name.lowercased()) else { return nil }
            let val = item.value?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            return val.isEmpty ? nil : val
        }
        for fpRaw in tlsFpValues {
            guard MeshParsedPairingUri.normalizeTlsFingerprintHex(fpRaw) != nil else {
                return .failure(.invalidOrUnroutableEndpoint)
            }
        }

        // Purely offline lexical validation (`0 B` egress, zero DNS lookups during QR scan).
        guard case .success(let lexicalHost) = SovereignLanPinningValidator.validateLexicalUrl(endpointUrl) else {
            return .failure(.invalidOrUnroutableEndpoint)
        }
        let scheme = endpointUrl.scheme?.lowercased() ?? ""
        let isLoopback = lexicalHost == "localhost"
            || lexicalHost == "::1"
            || lexicalHost.hasPrefix("127.")
        if scheme == "http" && !isLoopback {
            return .failure(.invalidOrUnroutableEndpoint)
        }
        if lexicalHost.hasSuffix(".ts.net") && !isCanonicalTailscaleMagicDnsHost(lexicalHost) {
            return .failure(.invalidOrUnroutableEndpoint)
        }
        if !allowTailnet && isTailscaleEndpointUrl(endpointUrl.absoluteString) {
            return .failure(.tailnetOptInRequired)
        }
        return .success(trimmed)
    }

    private static func containsForbiddenControlOrBidi(_ s: String) -> Bool {
        for scalar in s.unicodeScalars {
            let v = scalar.value
            if v < 0x20 || v == 0x7F { return true }
            if (0x200B...0x200F).contains(v)
                || (0x202A...0x202E).contains(v)
                || (0x2060...0x2069).contains(v)
                || v == 0xFEFF
                || (0xE0000...0xE007F).contains(v)
            {
                return true
            }
        }
        return false
    }
}

/// Native strictly on-device camera QR pairing scanner sheet (`AVFoundation` on physical iOS/iPadOS
/// with clean permission-denied and Simulator/macOS manual-paste fallback, `0 B` cloud egress).
public struct MeshQrScannerSheet: View {
    public let allowTailnet: Bool
    public let onScannedValidatedUri: (String) -> Void
    public let onDismiss: () -> Void

    @State private var scanErrorMessage: String? = nil
    @State private var cameraPermissionDenied: Bool = false
    @State private var simulatorPasteInput: String = ""

    public init(
        allowTailnet: Bool = false,
        onScannedValidatedUri: @escaping (String) -> Void,
        onDismiss: @escaping () -> Void
    ) {
        self.allowTailnet = allowTailnet
        self.onScannedValidatedUri = onScannedValidatedUri
        self.onDismiss = onDismiss
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack {
                VStack(alignment: .leading, spacing: 2) {
                    Text("SCAN DESKTOP PAIR QR")
                        .font(SelfwareTypography.sectionLabel)
                        .foregroundStyle(SelfwarePalette.textMuted)
                    Text("Strictly on-device AVFoundation QR scan · 0 B cloud egress")
                        .font(SelfwareTypography.monoCode)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                }
                Spacer()
                Button("Close") {
                    onDismiss()
                }
                .font(.callout.weight(.semibold))
                .foregroundStyle(SelfwarePalette.chromeAccentInk)
                .higTouchTarget()
                .accessibilityIdentifier("sw.models.qrScannerClose")
            }

            scannerContent

            if let scanErrorMessage {
                Text(scanErrorMessage)
                    .font(SelfwareTypography.monoCode.weight(.medium))
                    .foregroundStyle(SelfwarePalette.statusBlockedInk)
                    .accessibilityIdentifier("sw.models.qrScannerError")
            }

            Spacer(minLength: 0)

            Button {
                onDismiss()
            } label: {
                Text("Use Manual Paste Instead")
                    .font(SelfwareTypography.body.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                    .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
            }
            .buttonStyle(.bordered)
            .accessibilityIdentifier("sw.models.qrScannerFallbackPaste")
        }
        .padding(SelfwareMetrics.screenPadding)
        .background(SelfwarePalette.panel.ignoresSafeArea())
    }

    @ViewBuilder
    private var scannerContent: some View {
        #if canImport(AVFoundation) && canImport(UIKit) && !targetEnvironment(simulator)
        if cameraPermissionDenied {
            permissionFallbackCard(
                title: "Camera Permission Denied",
                detail: "Enable Camera access for Selfware Substrate in iOS Settings to scan the desktop pairing QR code, or paste the selfware://mesh/pair?... URI manually."
            )
        } else {
            ZStack {
                MeshQrCameraPreviewRepresentable(
                    onPayloadDetected: { raw in
                        handleCandidatePayload(raw)
                    },
                    onPermissionDenied: {
                        cameraPermissionDenied = true
                    },
                    onCameraError: { detail in
                        scanErrorMessage = detail
                    }
                )
                .frame(minHeight: 280, maxHeight: 340)
                .clipShape(RoundedRectangle(cornerRadius: 14))

                RoundedRectangle(cornerRadius: 12)
                    .strokeBorder(SelfwarePalette.chromeAccent, lineWidth: 2)
                    .frame(width: 210, height: 210)
                    .allowsHitTesting(false)
            }
            .overlay(alignment: .bottom) {
                Text("Point camera at `selfware mobile pair` QR code")
                    .font(SelfwareTypography.monoCode)
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 6)
                    .background(SelfwarePalette.panel.opacity(0.88))
                    .clipShape(Capsule())
                    .padding(.bottom, 12)
            }
            .accessibilityIdentifier("sw.models.qrCameraPreview")
        }
        #else
        VStack(alignment: .leading, spacing: 10) {
            permissionFallbackCard(
                title: "Camera QR Preview Unavailable Here",
                detail: "Live AVFoundation camera capture runs on physical iOS/iPadOS hardware. Paste a selfware://mesh/pair?... URI below or return to the pairing sheet."
            )
            TextField("selfware://mesh/pair?v=1&ep=https://…&pk=…", text: $simulatorPasteInput)
                .font(SelfwareTypography.monoCode)
                .foregroundStyle(SelfwarePalette.textPrimary)
                .padding(.horizontal, 12)
                .frame(minHeight: SelfwareMetrics.minTouchTarget)
                .background(SelfwarePalette.panelAlt)
                .overlay(
                    RoundedRectangle(cornerRadius: 10)
                        .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
                )
                .clipShape(RoundedRectangle(cornerRadius: 10))
                .accessibilityIdentifier("sw.models.qrFallbackUriField")

            Button("Validate & Use URI") {
                handleCandidatePayload(simulatorPasteInput)
            }
            .buttonStyle(.borderedProminent)
            .disabled(simulatorPasteInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            .accessibilityIdentifier("sw.models.qrFallbackValidateButton")
        }
        #endif
    }

    private func permissionFallbackCard(title: String, detail: String) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title)
                .font(SelfwareTypography.cardTitle)
                .foregroundStyle(SelfwarePalette.textPrimary)
            Text(detail)
                .font(SelfwareTypography.bodySecondary)
                .foregroundStyle(SelfwarePalette.textSecondary)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .selfwareCard(background: SelfwarePalette.panelAlt, borderColor: SelfwarePalette.hairline, lineWidth: 1)
    }

    private func handleCandidatePayload(_ raw: String) {
        switch MeshQrPairingPayloadValidator.validateScannedPayload(raw, allowTailnet: allowTailnet) {
        case .success(let validatedUri):
            SelfwareHaptics.milestoneVerified()
            scanErrorMessage = nil
            onScannedValidatedUri(validatedUri)
            onDismiss()
        case .failure(let err):
            SelfwareHaptics.milestoneGuardrail()
            scanErrorMessage = err.localizedDescription
        }
    }
}

#if canImport(AVFoundation) && canImport(UIKit) && !targetEnvironment(simulator)
private struct MeshQrCameraPreviewRepresentable: UIViewControllerRepresentable {
    let onPayloadDetected: (String) -> Void
    let onPermissionDenied: () -> Void
    let onCameraError: (String) -> Void

    func makeUIViewController(context: Context) -> MeshQrCameraViewController {
        let controller = MeshQrCameraViewController()
        controller.onPayloadDetected = onPayloadDetected
        controller.onPermissionDenied = onPermissionDenied
        controller.onCameraError = onCameraError
        return controller
    }

    func updateUIViewController(_ uiViewController: MeshQrCameraViewController, context: Context) {
        uiViewController.onPayloadDetected = onPayloadDetected
        uiViewController.onPermissionDenied = onPermissionDenied
        uiViewController.onCameraError = onCameraError
    }
}

private final class MeshQrCameraViewController: UIViewController, AVCaptureMetadataOutputObjectsDelegate {
    var onPayloadDetected: ((String) -> Void)?
    var onPermissionDenied: (() -> Void)?
    var onCameraError: ((String) -> Void)?

    private let captureSession = AVCaptureSession()
    private let sessionQueue = DispatchQueue(label: "design.selfware.mesh.qr.capture")
    private var previewLayer: AVCaptureVideoPreviewLayer?
    private var sessionConfigured = false
    private var lastDeliveredPayload: String?
    private var lastDeliveredTimestamp: Date = .distantPast

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .black
        checkPermissionAndConfigure()
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        previewLayer?.frame = view.bounds
    }

    override func viewWillAppear(_ animated: Bool) {
        super.viewWillAppear(animated)
        sessionQueue.async { [weak self] in
            guard let self, self.sessionConfigured, !self.captureSession.isRunning else { return }
            self.captureSession.startRunning()
        }
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        sessionQueue.async { [weak self] in
            guard let self, self.captureSession.isRunning else { return }
            self.captureSession.stopRunning()
        }
    }

    private func checkPermissionAndConfigure() {
        switch AVCaptureDevice.authorizationStatus(for: .video) {
        case .authorized:
            configureSession()
        case .notDetermined:
            AVCaptureDevice.requestAccess(for: .video) { [weak self] granted in
                DispatchQueue.main.async {
                    guard let self else { return }
                    if granted {
                        self.configureSession()
                    } else {
                        self.onPermissionDenied?()
                    }
                }
            }
        case .denied, .restricted:
            DispatchQueue.main.async { [weak self] in
                self?.onPermissionDenied?()
            }
        @unknown default:
            DispatchQueue.main.async { [weak self] in
                self?.onPermissionDenied?()
            }
        }
    }

    private func configureSession() {
        sessionQueue.async { [weak self] in
            guard let self, !self.sessionConfigured else { return }
            guard let videoDevice = AVCaptureDevice.default(for: .video) else {
                DispatchQueue.main.async {
                    self.onCameraError?("No video camera available on this device.")
                }
                return
            }
            do {
                let videoInput = try AVCaptureDeviceInput(device: videoDevice)
                self.captureSession.beginConfiguration()
                if self.captureSession.canAddInput(videoInput) {
                    self.captureSession.addInput(videoInput)
                } else {
                    self.captureSession.commitConfiguration()
                    DispatchQueue.main.async {
                        self.onCameraError?("Unable to attach camera input for QR scanning.")
                    }
                    return
                }

                let metadataOutput = AVCaptureMetadataOutput()
                if self.captureSession.canAddOutput(metadataOutput) {
                    self.captureSession.addOutput(metadataOutput)
                    metadataOutput.setMetadataObjectsDelegate(self, queue: DispatchQueue.main)
                    if metadataOutput.availableMetadataObjectTypes.contains(.qr) {
                        metadataOutput.metadataObjectTypes = [.qr]
                    }
                } else {
                    self.captureSession.commitConfiguration()
                    DispatchQueue.main.async {
                        self.onCameraError?("Unable to initialize QR metadata output.")
                    }
                    return
                }
                self.captureSession.commitConfiguration()
                self.sessionConfigured = true

                DispatchQueue.main.async {
                    let layer = AVCaptureVideoPreviewLayer(session: self.captureSession)
                    layer.videoGravity = .resizeAspectFill
                    layer.frame = self.view.bounds
                    self.view.layer.insertSublayer(layer, at: 0)
                    self.previewLayer = layer
                }
                self.captureSession.startRunning()
            } catch {
                DispatchQueue.main.async {
                    self.onCameraError?("Camera setup failed: \(error.localizedDescription)")
                }
            }
        }
    }

    func metadataOutput(
        _ output: AVCaptureMetadataOutput,
        didOutput metadataObjects: [AVMetadataObject],
        from connection: AVCaptureConnection
    ) {
        guard let readable = metadataObjects.first as? AVMetadataMachineReadableCodeObject,
              readable.type == .qr,
              let raw = readable.stringValue
        else {
            return
        }
        let now = Date()
        if raw == lastDeliveredPayload && now.timeIntervalSince(lastDeliveredTimestamp) < 1.5 {
            return
        }
        lastDeliveredPayload = raw
        lastDeliveredTimestamp = now
        onPayloadDetected?(raw)
    }
}
#endif
