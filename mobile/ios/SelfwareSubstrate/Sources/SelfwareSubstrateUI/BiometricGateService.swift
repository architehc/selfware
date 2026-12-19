import CryptoKit
import Foundation
import LocalAuthentication
import Security
import SelfwareCoreBridge
import SwiftUI
#if canImport(CoreImage)
import CoreImage
import CoreImage.CIFilterBuiltins
#endif
#if canImport(UIKit)
import UIKit
import UniformTypeIdentifiers
#endif
#if canImport(AppKit)
import AppKit
#endif

// MARK: - Biometric Authentication Protocol & Errors

/// Supported Apple biometric modalities surfaced honestly in confirmation sheets.
public enum BiometricModality: String, Equatable, Sendable {
    case faceID = "face_id"
    case touchID = "touch_id"
    case opticID = "optic_id"
    case unavailable = "unavailable"

    public var displayName: String {
        switch self {
        case .faceID: return "Face ID"
        case .touchID: return "Touch ID"
        case .opticID: return "Optic ID"
        case .unavailable: return "Biometrics"
        }
    }

    public var systemImageName: String {
        switch self {
        case .faceID: return "faceid"
        case .touchID: return "touchid"
        case .opticID: return "opticid"
        case .unavailable: return "lock.shield.fill"
        }
    }
}

/// Typed, fail-closed errors returned by `BiometricAuthenticating`.
public enum BiometricGateError: Error, LocalizedError, Equatable, Sendable {
    case invalidChallengeNonce
    case biometryUnavailable(String)
    case userCancelled
    case authenticationFailed(String)
    case hardwareSigningFailed(String)

    public var errorDescription: String? {
        switch self {
        case .invalidChallengeNonce:
            return "Invalid biometric challenge nonce (minimum 16 characters required)."
        case .biometryUnavailable(let detail):
            return "Hardware biometrics unavailable: \(detail)"
        case .userCancelled:
            return "Biometric confirmation was cancelled."
        case .authenticationFailed(let detail):
            return "Biometric verification failed: \(detail)"
        case .hardwareSigningFailed(let detail):
            return "Hardware attestation signing failed: \(detail)"
        }
    }
}

/// Injectable biometric confirmation protocol so release builds enforce physical
/// `LAContext` + `SecureEnclave.P256` signing while unit/UI tests can inject deterministic doubles.
public protocol BiometricAuthenticating: Sendable {
    var availableModality: BiometricModality { get }
    var hardwarePostureIdentifier: String { get }

    func authenticate(
        nonce: String,
        intentSummary: String,
        localizedReason: String,
        allowPasscodeFallback: Bool
    ) async throws -> BiometricApprovalProofModel
}

public extension BiometricAuthenticating {
    func authenticate(
        nonce: String,
        intentSummary: String,
        localizedReason: String
    ) async throws -> BiometricApprovalProofModel {
        try await authenticate(
            nonce: nonce,
            intentSummary: intentSummary,
            localizedReason: localizedReason,
            allowPasscodeFallback: false
        )
    }
}

// MARK: - Apple LAContext + SecureEnclave.P256 Implementation

/// Native Apple biometric gate backed by `LAContext` and non-exportable `SecureEnclave.P256`
/// signing on physical devices. On iOS Simulator, reports honest
/// `"ios_simulator_virtual_keychain"` posture and never spoofs `"secure_enclave"` (AGENTS.md Rule 3).
public final class AppleBiometricGateService: BiometricAuthenticating, @unchecked Sendable {
    private static let enclaveKeyService = "design.selfware.substrate.biometric.sep.v1"
    private static let enclaveKeyAccount = "biometric_approval_p256"

    public init() {}

    public var availableModality: BiometricModality {
        let context = LAContext()
        var authError: NSError?
        _ = context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &authError)
        switch context.biometryType {
        case .faceID:
            return .faceID
        case .touchID:
            return .touchID
        case .opticID:
            return .opticID
        case .none:
            return .unavailable
        @unknown default:
            return .unavailable
        }
    }

    public var hardwarePostureIdentifier: String {
        #if targetEnvironment(simulator)
        return "ios_simulator_virtual_keychain"
        #else
        return SecureEnclave.isAvailable ? "secure_enclave" : "software_ephemeral_p256_fallback"
        #endif
    }

    public func authenticate(
        nonce: String,
        intentSummary: String,
        localizedReason: String,
        allowPasscodeFallback: Bool = false
    ) async throws -> BiometricApprovalProofModel {
        let trimmedNonce = nonce.trimmingCharacters(in: .whitespacesAndNewlines)
        guard trimmedNonce.count >= 16 else {
            throw BiometricGateError.invalidChallengeNonce
        }

        let context = LAContext()
        context.localizedCancelTitle = "Cancel"
        if !allowPasscodeFallback {
            context.localizedFallbackTitle = ""
        }

        let policy: LAPolicy = allowPasscodeFallback
            ? .deviceOwnerAuthentication
            : .deviceOwnerAuthenticationWithBiometrics

        var preflightError: NSError?
        guard context.canEvaluatePolicy(policy, error: &preflightError) else {
            let reason = preflightError?.localizedDescription ?? "No biometric hardware enrolled."
            throw BiometricGateError.biometryUnavailable(reason)
        }

        try await evaluateBiometricPolicy(context: context, policy: policy, reason: localizedReason)

        let intentSha256 = BiometricApprovalProofModel.computeIntentSha256(
            challengeNonce: trimmedNonce,
            intentSummary: intentSummary
        )

        let (hsmPosture, signatureHex, publicKeyHex) = try signIntentDigest(
            Data(intentSha256.utf8),
            authenticationContext: context
        )
        let verifiedAtUnix = UInt64(Date().timeIntervalSince1970)

        return BiometricApprovalProofModel(
            challengeNonce: trimmedNonce,
            intentSha256: intentSha256,
            hsmPosture: hsmPosture,
            attestationPayload: signatureHex,
            verifiedAtUnix: verifiedAtUnix,
            publicKeyHex: publicKeyHex
        )
    }

    private func evaluateBiometricPolicy(
        context: LAContext,
        policy: LAPolicy,
        reason: String
    ) async throws {
        try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
            context.evaluatePolicy(policy, localizedReason: reason) { success, error in
                if success {
                    continuation.resume(returning: ())
                    return
                }
                if let laError = error as? LAError {
                    switch laError.code {
                    case .userCancel, .systemCancel, .appCancel:
                        continuation.resume(throwing: BiometricGateError.userCancelled)
                    case .biometryNotAvailable, .biometryNotEnrolled, .passcodeNotSet:
                        continuation.resume(throwing: BiometricGateError.biometryUnavailable(laError.localizedDescription))
                    default:
                        continuation.resume(throwing: BiometricGateError.authenticationFailed(laError.localizedDescription))
                    }
                } else {
                    let message = error?.localizedDescription ?? "Unknown biometric error."
                    continuation.resume(throwing: BiometricGateError.authenticationFailed(message))
                }
            }
        }
    }

    private func signIntentDigest(
        _ payload: Data,
        authenticationContext: LAContext
    ) throws -> (posture: String, signatureHex: String, publicKeyHex: String) {
        #if targetEnvironment(simulator)
        // Honest Simulator posture (AGENTS.md Rule 3): never spoof "secure_enclave".
        _ = authenticationContext
        let ephemeralKey = P256.Signing.PrivateKey()
        let sig = try ephemeralKey.signature(for: payload)
        let hex = sig.derRepresentation.map { String(format: "%02x", $0) }.joined()
        let pubHex = ephemeralKey.publicKey.x963Representation.map { String(format: "%02x", $0) }.joined()
        return ("ios_simulator_virtual_keychain", hex, pubHex)
        #else
        if SecureEnclave.isAvailable {
            do {
                let sepKey = try loadOrCreateSecureEnclaveSigningKey(authenticationContext: authenticationContext)
                let sig = try sepKey.signature(for: payload)
                let hex = sig.derRepresentation.map { String(format: "%02x", $0) }.joined()
                let pubHex = sepKey.publicKey.x963Representation.map { String(format: "%02x", $0) }.joined()
                return ("secure_enclave", hex, pubHex)
            } catch {
                throw BiometricGateError.hardwareSigningFailed(error.localizedDescription)
            }
        }
        // Physical host without Secure Enclave: NEVER claim hardware/Keychain-bound persistence for an ephemeral software key (`Mobile P1 #4`).
        let fallbackKey = P256.Signing.PrivateKey()
        let sig = try fallbackKey.signature(for: payload)
        let hex = sig.derRepresentation.map { String(format: "%02x", $0) }.joined()
        let pubHex = fallbackKey.publicKey.x963Representation.map { String(format: "%02x", $0) }.joined()
        return ("software_ephemeral_p256_fallback", hex, pubHex)
        #endif
    }

    #if !targetEnvironment(simulator)
    private func loadOrCreateSecureEnclaveSigningKey(
        authenticationContext: LAContext
    ) throws -> SecureEnclave.P256.Signing.PrivateKey {
        if let storedData = loadStoredEnclaveKeyRepresentation(),
           let restored = try? SecureEnclave.P256.Signing.PrivateKey(
               dataRepresentation: storedData,
               authenticationContext: authenticationContext
           )
        {
            return restored
        }

        // Mobile P1 #4: Require biometric enrollment binding (`.biometryCurrentSet`), falling back to `.userPresence`
        // ONLY if `.biometryCurrentSet` creation is unsupported on the device SEP. Never create an unconstrained SEP key.
        var biometryError: Unmanaged<CFError>?
        if let biometryAccessControl = SecAccessControlCreateWithFlags(
            kCFAllocatorDefault,
            kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
            [.privateKeyUsage, .biometryCurrentSet],
            &biometryError
        ), let created = try? SecureEnclave.P256.Signing.PrivateKey(
            accessControl: biometryAccessControl,
            authenticationContext: authenticationContext
        ) {
            try persistEnclaveKeyRepresentation(created.dataRepresentation)
            return created
        }

        var presenceError: Unmanaged<CFError>?
        guard let presenceAccessControl = SecAccessControlCreateWithFlags(
            kCFAllocatorDefault,
            kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
            [.privateKeyUsage, .userPresence],
            &presenceError
        ) else {
            let reason = (presenceError?.takeRetainedValue() as Error?)?.localizedDescription
                ?? "Unable to create biometric/userPresence SecAccessControl for Secure Enclave key."
            throw BiometricGateError.hardwareSigningFailed(reason)
        }
        let created = try SecureEnclave.P256.Signing.PrivateKey(
            accessControl: presenceAccessControl,
            authenticationContext: authenticationContext
        )
        try persistEnclaveKeyRepresentation(created.dataRepresentation)
        return created
    }

    private func loadStoredEnclaveKeyRepresentation() -> Data? {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: Self.enclaveKeyService,
            kSecAttrAccount as String: Self.enclaveKeyAccount,
            kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
            kSecReturnData as String: kCFBooleanTrue as Any,
            kSecMatchLimit as String: kSecMatchLimitOne,
        ]
        var result: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &result)
        guard status == errSecSuccess else { return nil }
        return result as? Data
    }

    private func persistEnclaveKeyRepresentation(_ data: Data) throws {
        // IO-4 bug-class sweep: upsert via SecItemAdd / SecItemUpdate without deleting prior key before replacement succeeds,
        // followed by mandatory SecItemCopyMatching read-back equality verification.
        let addQuery: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: Self.enclaveKeyService,
            kSecAttrAccount as String: Self.enclaveKeyAccount,
            kSecValueData as String: data,
            kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
            kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
        ]
        let addStatus = SecItemAdd(addQuery as CFDictionary, nil)
        if addStatus == errSecDuplicateItem {
            let matchQuery: [String: Any] = [
                kSecClass as String: kSecClassGenericPassword,
                kSecAttrService as String: Self.enclaveKeyService,
                kSecAttrAccount as String: Self.enclaveKeyAccount,
                kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
            ]
            let updateAttrs: [String: Any] = [
                kSecValueData as String: data,
                kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
            ]
            let updStatus = SecItemUpdate(matchQuery as CFDictionary, updateAttrs as CFDictionary)
            guard updStatus == errSecSuccess else {
                throw BiometricGateError.hardwareSigningFailed("Keychain SecItemUpdate failed (\(updStatus)).")
            }
        } else if addStatus != errSecSuccess {
            throw BiometricGateError.hardwareSigningFailed("Keychain SecItemAdd failed (\(addStatus)).")
        }
        guard let verifiedReadBack = loadStoredEnclaveKeyRepresentation(),
              verifiedReadBack == data
        else {
            throw BiometricGateError.hardwareSigningFailed("Keychain SEP key read-back equality check failed.")
        }
    }
    #endif
}

// MARK: - Local-Only 60s Expiring Clipboard Helper

/// Sensitive clipboard manager blocking Universal Clipboard / Handoff / AirDrop and wiping
/// copied `swpq1` / `swpqs1` secrets after 60 seconds.
public enum LocalExpiringClipboard {
    public static let defaultTtlSeconds: TimeInterval = 60

    /// Copies a secret (`swpq1...` / `swpqs1...`) strictly to the local device pasteboard with an
    /// explicit expiration timestamp and active background wipe guard.
    @discardableResult
    public static func copySecret(
        _ secret: String,
        ttlSeconds: TimeInterval = defaultTtlSeconds
    ) -> Date {
        let boundedTtl = max(5, min(ttlSeconds, 300))
        let expiresAt = Date().addingTimeInterval(boundedTtl)
        #if canImport(UIKit)
        UIPasteboard.general.setItems(
            [[UTType.plainText.identifier: secret]],
            options: [
                .localOnly: true,
                .expirationDate: expiresAt,
            ]
        )
        DispatchQueue.main.asyncAfter(deadline: .now() + boundedTtl) {
            if UIPasteboard.general.string == secret {
                UIPasteboard.general.items = []
            }
        }
        #elseif canImport(AppKit)
        let pb = NSPasteboard.general
        pb.clearContents()
        pb.setString(secret, forType: .string)
        pb.setData(Data(), forType: NSPasteboard.PasteboardType("org.nspasteboard.ConcealedType"))
        pb.setData(Data(), forType: NSPasteboard.PasteboardType("org.nspasteboard.TransientType"))
        DispatchQueue.main.asyncAfter(deadline: .now() + boundedTtl) {
            if pb.string(forType: .string) == secret {
                pb.clearContents()
            }
        }
        #endif
        return expiresAt
    }

    /// Copies non-secret public identifiers (such as `did:swpq1:<fingerprint>`).
    public static func copyPublic(_ value: String) {
        #if canImport(UIKit)
        UIPasteboard.general.string = value
        #elseif canImport(AppKit)
        let pb = NSPasteboard.general
        pb.clearContents()
        pb.setString(value, forType: .string)
        #endif
    }
}

// MARK: - Screen-Capture Shield Modifier (iOS `isSecureTextEntry` + Capture Curtain)

#if canImport(UIKit)
/// Hosts SwiftUI secret content inside a non-editable `UITextField(isSecureTextEntry = true)`
/// secure canvas subview so iOS system screenshots and screen recordings blank out the layer.
private struct SecureCanvasContainerRepresentable<Content: View>: UIViewRepresentable {
    let content: Content

    func makeCoordinator() -> Coordinator {
        Coordinator(rootView: content)
    }

    func makeUIView(context: Context) -> SecureShieldHostView {
        let hostView = SecureShieldHostView()
        hostView.attachHostedView(context.coordinator.hostingController.view)
        return hostView
    }

    func updateUIView(_ uiView: SecureShieldHostView, context: Context) {
        context.coordinator.hostingController.rootView = content
        uiView.invalidateIntrinsicContentSize()
    }

    final class Coordinator {
        let hostingController: UIHostingController<Content>

        init(rootView: Content) {
            let controller = UIHostingController(rootView: rootView)
            controller.view.backgroundColor = .clear
            self.hostingController = controller
        }
    }
}

private final class SecureShieldHostView: UIView {
    private let secureTextField: UITextField = {
        let tf = UITextField()
        tf.isSecureTextEntry = true
        tf.isUserInteractionEnabled = true
        tf.backgroundColor = .clear
        tf.translatesAutoresizingMaskIntoConstraints = false
        return tf
    }()

    private weak var hostedView: UIView?

    override init(frame: CGRect) {
        super.init(frame: frame)
        backgroundColor = .clear
        addSubview(secureTextField)
        NSLayoutConstraint.activate([
            secureTextField.leadingAnchor.constraint(equalTo: leadingAnchor),
            secureTextField.trailingAnchor.constraint(equalTo: trailingAnchor),
            secureTextField.topAnchor.constraint(equalTo: topAnchor),
            secureTextField.bottomAnchor.constraint(equalTo: bottomAnchor),
        ])
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) is not supported")
    }

    func attachHostedView(_ view: UIView) {
        hostedView = view
        view.translatesAutoresizingMaskIntoConstraints = false
        // Prefer the internal secure canvas container subview created by UITextField.
        let secureContainer = secureTextField.subviews.first ?? secureTextField
        secureContainer.isUserInteractionEnabled = true
        secureContainer.addSubview(view)
        NSLayoutConstraint.activate([
            view.leadingAnchor.constraint(equalTo: secureContainer.leadingAnchor),
            view.trailingAnchor.constraint(equalTo: secureContainer.trailingAnchor),
            view.topAnchor.constraint(equalTo: secureContainer.topAnchor),
            view.bottomAnchor.constraint(equalTo: secureContainer.bottomAnchor),
        ])
    }

    override var intrinsicContentSize: CGSize {
        hostedView?.intrinsicContentSize ?? super.intrinsicContentSize
    }

    override func sizeThatFits(_ size: CGSize) -> CGSize {
        hostedView?.sizeThatFits(size) ?? super.sizeThatFits(size)
    }
}
#endif

/// ViewModifier shielding sensitive PQ recovery keys & Shamir shares against iOS screenshots,
/// screen recordings, and app-switcher snapshots.
public struct ScreenCaptureShieldModifier: ViewModifier {
    public let isProtected: Bool
    public let onCaptureDetected: (() -> Void)?

    @Environment(\.scenePhase) private var scenePhase
    @State private var isScreenCaptured: Bool = false
    @State private var screenshotAlertActive: Bool = false

    public init(isProtected: Bool, onCaptureDetected: (() -> Void)? = nil) {
        self.isProtected = isProtected
        self.onCaptureDetected = onCaptureDetected
    }

    private var shouldMaskWithCurtain: Bool {
        guard isProtected else { return false }
        return isScreenCaptured || screenshotAlertActive || scenePhase != .active
    }

    public func body(content: Content) -> some View {
        ZStack {
            if isProtected {
                #if canImport(UIKit)
                SecureCanvasContainerRepresentable(content: content)
                    .opacity(shouldMaskWithCurtain ? 0 : 1)
                    .accessibilityHidden(shouldMaskWithCurtain)
                #else
                content
                    .opacity(shouldMaskWithCurtain ? 0 : 1)
                    .accessibilityHidden(shouldMaskWithCurtain)
                #endif
            } else {
                content
            }

            if shouldMaskWithCurtain {
                VStack(spacing: 8) {
                    Image(systemName: "eye.slash.fill")
                        .font(.title3.weight(.semibold))
                        .foregroundStyle(SelfwarePalette.statusBlockedInk)
                    Text(
                        isScreenCaptured
                            ? "Screen recording detected — secrets masked"
                            : "Capture shield active — secrets hidden"
                    )
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .multilineTextAlignment(.center)
                    .fixedSize(horizontal: false, vertical: true)

                    if screenshotAlertActive && !isScreenCaptured && scenePhase == .active {
                        Button("Dismiss Warning") {
                            screenshotAlertActive = false
                        }
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(SelfwarePalette.chromeAccentInk)
                        .frame(minWidth: 44, minHeight: 44)
                        .contentShape(Rectangle())
                        .accessibilityIdentifier("screen_shield_dismiss_warning_btn")
                    }
                }
                .padding(16)
                .frame(maxWidth: .infinity, minHeight: 112)
                .background(SelfwarePalette.panelAlt)
                .overlay(
                    RoundedRectangle(cornerRadius: 12, style: .continuous)
                        .strokeBorder(SelfwarePalette.statusBlocked.opacity(0.65), lineWidth: 1.5)
                )
                .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                .accessibilityIdentifier("screen_capture_shield_curtain")
                .accessibilityLabel("Screen capture shield active. Sensitive recovery material is masked.")
            }
        }
        .onAppear {
            refreshCaptureState()
        }
        #if canImport(UIKit)
        .onReceive(NotificationCenter.default.publisher(for: UIScreen.capturedDidChangeNotification)) { _ in
            refreshCaptureState()
            if isScreenCaptured {
                onCaptureDetected?()
            }
        }
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.userDidTakeScreenshotNotification)) { _ in
            if isProtected {
                screenshotAlertActive = true
                onCaptureDetected?()
            }
        }
        #endif
        .onChangeCompat(of: scenePhase) { newPhase in
            if isProtected && newPhase != .active {
                onCaptureDetected?()
            }
        }
    }

    private func refreshCaptureState() {
        #if canImport(UIKit)
        isScreenCaptured = UIScreen.main.isCaptured
        #else
        isScreenCaptured = false
        #endif
    }
}

public extension View {
    /// Applies iOS `isSecureTextEntry` screen-capture protection + app-switcher/recording curtain.
    func screenCaptureShield(
        isProtected: Bool,
        onCaptureDetected: (() -> Void)? = nil
    ) -> some View {
        modifier(
            ScreenCaptureShieldModifier(
                isProtected: isProtected,
                onCaptureDetected: onCaptureDetected
            )
        )
    }
}

// MARK: - Pure-Offline CoreImage QR Renderer (Zero ShareLink / 0 B Cloud)

/// Pure-offline QR code renderer (`CIFilter.qrCodeGenerator`, EC level H) with crisp pixel
/// scaling and guaranteed high-contrast white quiet zone in Light & Dark modes.
public struct LocalQrCodeImageView: View {
    public let payload: String
    public let size: CGFloat
    public let accessibilityText: String

    public init(
        payload: String,
        size: CGFloat = 176,
        accessibilityText: String = "Offline post-quantum recovery QR code"
    ) {
        self.payload = payload
        self.size = size
        self.accessibilityText = accessibilityText
    }

    public var body: some View {
        Group {
            if let image = renderOfflineQrImage(payload: payload) {
                image
                    .interpolation(.none)
                    .resizable()
                    .scaledToFit()
                    .frame(width: size, height: size)
                    .padding(12)
                    .background(Color.white)
                    .overlay(
                        RoundedRectangle(cornerRadius: 12, style: .continuous)
                            .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
                    )
                    .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
            } else {
                VStack(spacing: 6) {
                    Image(systemName: "qrcode")
                        .font(.title2)
                        .foregroundStyle(SelfwarePalette.textMuted)
                    Text("Offline QR unavailable")
                        .font(.caption2.monospaced())
                        .foregroundStyle(SelfwarePalette.textMuted)
                }
                .frame(width: size, height: size)
                .background(SelfwarePalette.panelAlt)
                .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
            }
        }
        .accessibilityLabel(accessibilityText)
    }

    private func renderOfflineQrImage(payload: String) -> Image? {
        #if canImport(CoreImage)
        guard !payload.isEmpty else { return nil }
        let filter = CIFilter.qrCodeGenerator()
        filter.message = Data(payload.utf8)
        filter.correctionLevel = "H"
        guard let outputImage = filter.outputImage else { return nil }
        let scaled = outputImage.transformed(by: CGAffineTransform(scaleX: 8, y: 8))
        let ciContext = CIContext()
        guard let cgImage = ciContext.createCGImage(scaled, from: scaled.extent) else { return nil }
        #if canImport(UIKit)
        return Image(uiImage: UIImage(cgImage: cgImage))
        #elseif canImport(AppKit)
        return Image(nsImage: NSImage(cgImage: cgImage, size: NSSize(width: size, height: size)))
        #else
        return nil
        #endif
        #else
        return nil
        #endif
    }
}
