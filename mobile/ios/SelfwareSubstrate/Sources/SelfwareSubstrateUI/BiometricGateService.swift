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
    /// True strictly when backed by non-exportable physical Secure Enclave hardware (`"secure_enclave"`).
    /// Simulator and non-SEP software ephemeral keys always report `false` (`P0 #3`, `AGENTS.md` Rule 3).
    var isHardwareBacked: Bool {
        hardwarePostureIdentifier
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased() == AppleBiometricGateService.secureEnclavePosture
    }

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

// MARK: - PQ Critical-Intent Challenge & Signed Attestation Envelope (`P0 #3`)

/// Core-issued single-use biometric challenge returned by `sw_mobile_pq_export_recovery_key_json`,
/// `sw_mobile_pq_split_shamir_json`, `sw_mobile_pq_reconstruct_shamir_json`, and `sw_mobile_pq_shred_identity_json`
/// when `error_code == "biometric_receipt_required"`.
public struct PqBiometricIntentChallenge: Codable, Equatable, Sendable {
    public let intentKind: String
    public let challengeNonce: String
    public let payloadSha256: String
    public let issuedAtMs: UInt64?
    public let expiresAtMs: UInt64?
    public let biometricKeyEnrolled: Bool?

    public init(
        intentKind: String,
        challengeNonce: String,
        payloadSha256: String,
        issuedAtMs: UInt64? = nil,
        expiresAtMs: UInt64? = nil,
        biometricKeyEnrolled: Bool? = nil
    ) {
        self.intentKind = intentKind.trimmingCharacters(in: .whitespacesAndNewlines)
        self.challengeNonce = challengeNonce.trimmingCharacters(in: .whitespacesAndNewlines)
        self.payloadSha256 = payloadSha256.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        self.issuedAtMs = issuedAtMs
        self.expiresAtMs = expiresAtMs
        self.biometricKeyEnrolled = biometricKeyEnrolled
    }

    public static func extract(
        fromJson rawJson: String,
        defaultIntentKind: String
    ) -> PqBiometricIntentChallenge? {
        let trimmed = rawJson.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let braceStart = trimmed.firstIndex(of: "{"),
              let braceEnd = trimmed.lastIndex(of: "}"),
              braceStart <= braceEnd
        else {
            return nil
        }
        let slice = String(trimmed[braceStart...braceEnd])
        guard let data = slice.data(using: .utf8),
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        else {
            return nil
        }
        let errCode = (obj["error_code"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines)
        let nonce = ((obj["challenge_nonce"] as? String) ?? (obj["confirmation_nonce"] as? String))?
            .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let sha = ((obj["payload_sha256"] as? String) ?? (obj["intent_sha256"] as? String))?
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased() ?? ""
        guard nonce.count >= 16, sha.count == 64 else {
            if errCode == "biometric_confirmation_required"
                || errCode == "biometric_receipt_required"
                || errCode == "biometric_proof_required"
            {
                return nil
            }
            return nil
        }
        let kind = ((obj["intent_kind"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines))
            .flatMap { $0.isEmpty ? nil : $0 } ?? defaultIntentKind
        let issued = (obj["issued_at_ms"] as? NSNumber)?.uint64Value
        let expires = (obj["expires_at_ms"] as? NSNumber)?.uint64Value
        let enrolled = obj["biometric_key_enrolled"] as? Bool
        return PqBiometricIntentChallenge(
            intentKind: kind,
            challengeNonce: nonce,
            payloadSha256: sha,
            issuedAtMs: issued,
            expiresAtMs: expires,
            biometricKeyEnrolled: enrolled
        )
    }

    public static func extract(
        from error: Error,
        defaultIntentKind: String
    ) -> PqBiometricIntentChallenge? {
        for candidate in [error.localizedDescription, String(describing: error)] {
            if let parsed = extract(fromJson: candidate, defaultIntentKind: defaultIntentKind) {
                return parsed
            }
        }
        return extractViaMirror(Mirror(reflecting: error), defaultIntentKind: defaultIntentKind, depth: 0)
    }

    private static func extractViaMirror(
        _ mirror: Mirror,
        defaultIntentKind: String,
        depth: Int
    ) -> PqBiometricIntentChallenge? {
        guard depth <= 4 else { return nil }
        var fields: [String: Any] = [:]
        for child in mirror.children {
            if let str = child.value as? String,
               let parsed = extract(fromJson: str, defaultIntentKind: defaultIntentKind)
            {
                return parsed
            }
            if let label = child.label {
                fields[label] = child.value
            }
            let subMirror = Mirror(reflecting: child.value)
            if !subMirror.children.isEmpty,
               let nested = extractViaMirror(subMirror, defaultIntentKind: defaultIntentKind, depth: depth + 1)
            {
                return nested
            }
        }
        let nonce = ((fields["challengeNonce"] as? String)
            ?? (fields["challenge_nonce"] as? String)
            ?? (fields["confirmationNonce"] as? String)
            ?? (fields["nonce"] as? String))?
            .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let sha = ((fields["payloadSha256"] as? String)
            ?? (fields["payload_sha256"] as? String)
            ?? (fields["intentSha256"] as? String)
            ?? (fields["intent_sha256"] as? String))?
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .lowercased() ?? ""
        guard nonce.count >= 16, sha.count == 64 else { return nil }
        let kind = ((fields["intentKind"] as? String) ?? (fields["intent_kind"] as? String))?
            .trimmingCharacters(in: .whitespacesAndNewlines)
        return PqBiometricIntentChallenge(
            intentKind: (kind?.isEmpty == false) ? kind! : defaultIntentKind,
            challengeNonce: nonce,
            payloadSha256: sha,
            issuedAtMs: fields["issuedAtMs"] as? UInt64,
            expiresAtMs: fields["expiresAtMs"] as? UInt64,
            biometricKeyEnrolled: fields["biometricKeyEnrolled"] as? Bool
        )
    }
}

private struct SignedBiometricAttestationEnvelopePayload: Codable, Equatable, Sendable {
    let v: UInt8
    let algorithm: String
    let public_key_hex: String
    let intent_kind: String
    let signature_hex: String
}

// MARK: - Apple LAContext + SecureEnclave.P256 Implementation

/// Native Apple biometric gate backed by `LAContext` and non-exportable `SecureEnclave.P256`
/// signing on physical devices. On iOS Simulator and non-SEP hosts, reports honest
/// `"ios_simulator_ephemeral_unattested"` / `"software_ephemeral_unattested"` posture with
/// `isHardwareBacked == false` and never spoofs `"secure_enclave"` (`P0 #3`, `AGENTS.md` Rule 3).
public final class AppleBiometricGateService: BiometricAuthenticating, @unchecked Sendable {
    public static let secureEnclavePosture = "secure_enclave"
    public static let enrolledP256RootPosture = "enrolled_p256_root"
    public static let simulatorUnattestedPosture = "ios_simulator_ephemeral_unattested"
    public static let softwareUnattestedPosture = "software_ephemeral_unattested"

    private static let enclaveKeyService = "design.selfware.substrate.biometric.sep.v1"
    private static let enclaveKeyAccount = "biometric_approval_p256"
    private static let appAttestRecordAccount = "app_attest_single_key_v1"

    public let enrollmentCoordinator: SharedAppAttestEnrollmentCoordinator
    public let trustedRootCertsDer: [Data]
    private let injectedAppAttestProvider: (any AppAttestProviding)?
    private let boundClientLock = NSLock()
    private weak var boundVaultClient: SelfwareCoreClient?

    public init(
        appAttestProvider: (any AppAttestProviding)? = nil,
        enrollmentCoordinator: SharedAppAttestEnrollmentCoordinator = .shared,
        trustedRootCertsDer: [Data]? = nil,
        vaultClient: SelfwareCoreClient? = nil
    ) {
        self.injectedAppAttestProvider = appAttestProvider
        self.enrollmentCoordinator = enrollmentCoordinator
        self.trustedRootCertsDer = trustedRootCertsDer ?? BiometricHardwareEnrollment.officialAppleAppAttestRootCertsDer
        self.boundVaultClient = vaultClient
    }

    public func bindVaultClient(_ client: SelfwareCoreClient?) {
        boundClientLock.lock()
        boundVaultClient = client
        boundClientLock.unlock()
    }

    private func currentBoundVaultClient() -> SelfwareCoreClient? {
        boundClientLock.lock()
        defer { boundClientLock.unlock() }
        return boundVaultClient
    }

    /// Pure deterministic posture resolver for unit verification (`P0 #3`).
    public static func resolvePosture(
        isSimulator: Bool,
        secureEnclaveAvailable: Bool
    ) -> (posture: String, isHardwareBacked: Bool) {
        if isSimulator {
            return (simulatorUnattestedPosture, false)
        }
        if secureEnclaveAvailable {
            return (secureEnclavePosture, true)
        }
        return (softwareUnattestedPosture, false)
    }

    /// Pure deterministic SEP access-control flag resolver (`P0 #3`):
    /// Strictly requires `.biometryCurrentSet` whenever biometric hardware exists on the device,
    /// falling back to `.userPresence` ONLY when `.biometryCurrentSet` is hardware-unsupported.
    /// Never emits unconstrained SEP key flags.
    public static func resolveSepAccessControlFlags(
        biometryCurrentSetHardwareSupported: Bool
    ) -> SecAccessControlCreateFlags {
        if biometryCurrentSetHardwareSupported {
            return [.privateKeyUsage, .biometryCurrentSet]
        }
        return [.privateKeyUsage, .userPresence]
    }

    /// Canonical v1 biometric intent transcript (`selfware-biometric-intent:v1:{kind}:{nonce}:{digest}:{timestamp_ms}`).
    public static func buildCanonicalBiometricIntentV1Transcript(
        intentKind: String,
        challengeNonce: String,
        payloadSha256: String,
        timestampMs: UInt64
    ) -> String {
        let kind = intentKind.trimmingCharacters(in: .whitespacesAndNewlines)
        let nonce = challengeNonce.trimmingCharacters(in: .whitespacesAndNewlines)
        let digest = payloadSha256.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return "selfware-biometric-intent:v1:\(kind):\(nonce):\(digest):\(timestampMs)"
    }

    /// Canonical Rust FFI v2 biometric intent transcript (`pq_identity::build_biometric_intent_transcript`).
    public static func buildCanonicalBiometricIntentTranscript(
        intentKind: String,
        challengeNonce: String,
        payloadSha256: String,
        timestampMs: UInt64,
        hsmPosture: String
    ) -> String {
        let kind = intentKind.trimmingCharacters(in: .whitespacesAndNewlines)
        let nonce = challengeNonce.trimmingCharacters(in: .whitespacesAndNewlines)
        let digest = payloadSha256.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let posture = hsmPosture.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return "selfware-biometric-intent:v2:\(kind):\(nonce):\(digest):\(timestampMs):\(posture)"
    }

    /// Deterministically signs a core-issued `PqBiometricIntentChallenge` with a `P256.Signing.PrivateKey`
    /// producing the exact `SignedBiometricAttestationEnvelope` verified by `sw_mobile_confirm_biometric_intent_json`.
    public static func signCriticalIntentChallengeWithP256(
        privateKey: P256.Signing.PrivateKey,
        challenge: PqBiometricIntentChallenge,
        hsmPosture: String,
        timestampMs: UInt64 = UInt64(Date().timeIntervalSince1970 * 1000)
    ) throws -> BiometricApprovalProofModel {
        let cleanNonce = challenge.challengeNonce.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanSha = challenge.payloadSha256.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let cleanKind = challenge.intentKind.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanPosture = hsmPosture.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard cleanNonce.count >= 16 else {
            throw BiometricGateError.invalidChallengeNonce
        }
        guard cleanSha.count == 64, !cleanKind.isEmpty else {
            throw BiometricGateError.hardwareSigningFailed("Invalid critical-intent payload_sha256 or intent_kind.")
        }
        let effectiveTs = max(challenge.issuedAtMs ?? 0, timestampMs)
        let transcript = buildCanonicalBiometricIntentTranscript(
            intentKind: cleanKind,
            challengeNonce: cleanNonce,
            payloadSha256: cleanSha,
            timestampMs: effectiveTs,
            hsmPosture: cleanPosture
        )
        let sig = try privateKey.signature(for: Data(transcript.utf8))
        let sigHex = sig.derRepresentation.map { String(format: "%02x", $0) }.joined()
        let pubHex = privateKey.publicKey.x963Representation.map { String(format: "%02x", $0) }.joined()
        let envelope = SignedBiometricAttestationEnvelopePayload(
            v: 2,
            algorithm: "p256_ecdsa_sha256",
            public_key_hex: pubHex,
            intent_kind: cleanKind,
            signature_hex: sigHex
        )
        let envData = try JSONEncoder().encode(envelope)
        guard let envJson = String(data: envData, encoding: .utf8) else {
            throw BiometricGateError.hardwareSigningFailed("Failed to encode biometric attestation envelope JSON.")
        }
        return BiometricApprovalProofModel(
            challengeNonce: cleanNonce,
            intentSha256: cleanSha,
            hsmPosture: cleanPosture,
            attestationPayload: envJson,
            verifiedAtUnix: effectiveTs,
            publicKeyHex: pubHex
        )
    }

    /// Fail-closed hardware receipt validator required before any PQ export, Shamir split/reconstruct, or shred (`P0 #3`).
    /// Rejects non-SEP postures (`"ios_simulator_ephemeral_unattested"`, `"software_ephemeral_unattested"`, etc.)
    /// and verifies the P-256 ECDSA signature (both raw DER hex UI proofs and v2 JSON envelopes).
    public static func verifyHardwareBiometricProofOrThrow(
        _ proof: BiometricApprovalProofModel
    ) throws {
        let cleanNonce = proof.challengeNonce.trimmingCharacters(in: .whitespacesAndNewlines)
        guard cleanNonce.count >= 16 else {
            throw BiometricGateError.invalidChallengeNonce
        }
        let cleanPosture = proof.hsmPosture.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        #if DEBUG
        let postureAllowed = cleanPosture == secureEnclavePosture || cleanPosture == enrolledP256RootPosture
        #else
        let postureAllowed = cleanPosture == secureEnclavePosture
        #endif
        guard postureAllowed else {
            throw BiometricGateError.biometryUnavailable(
                "Hardware Secure Enclave posture required for PQ secret ceremony (rejected '\(proof.hsmPosture)')."
            )
        }
        let rawPayload = proof.attestationPayload.trimmingCharacters(in: .whitespacesAndNewlines)
        if rawPayload.hasPrefix("{"),
           let envData = rawPayload.data(using: .utf8),
           let env = try? JSONDecoder().decode(SignedBiometricAttestationEnvelopePayload.self, from: envData)
        {
            let pubHex = env.public_key_hex.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            guard let pubData = Self.decodeEvenHex(pubHex), pubData.count == 65,
                  let pubKey = try? P256.Signing.PublicKey(x963Representation: pubData),
                  let sigData = Self.decodeEvenHex(env.signature_hex),
                  !sigData.isEmpty
            else {
                throw BiometricGateError.authenticationFailed("Malformed P-256 key or signature/assertion hex in biometric receipt envelope.")
            }
            let cleanSha = proof.intentSha256.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            let transcript = buildCanonicalBiometricIntentTranscript(
                intentKind: env.intent_kind,
                challengeNonce: cleanNonce,
                payloadSha256: cleanSha,
                timestampMs: proof.verifiedAtUnix,
                hsmPosture: cleanPosture
            )
            guard BiometricHardwareAssertion.verifyP256DerOrAppAttestAssertion(
                signatureBytes: sigData,
                publicKey: pubKey,
                transcriptData: Data(transcript.utf8)
            ) else {
                throw BiometricGateError.authenticationFailed("Biometric v2 challenge P-256 / App Attest CBOR assertion signature invalid.")
            }
            return
        }

        try proof.verifyCryptographicSignature(
            expectedChallengeNonce: cleanNonce,
            requireHardwareEnclavePosture: true
        )
    }

    /// Production hardware Secure Enclave + `LAContext` Face ID / Touch ID `BiometricProofSigner` factory (`Crit-1`).
    /// Fails closed immediately on Simulator or non-SEP hosts (`BiometricGateError.biometryUnavailable`),
    /// never seeds a software root or falls back to an unattested software key, and prompts real `LAContext`
    /// biometric evaluation + non-exportable `.biometryCurrentSet` Secure Enclave P-256 signing on every ceremony.
    public static func makeHardwareSecureEnclaveProofSigner(
        coreClient: SelfwareCoreClient,
        localizedReason: String = "Authorize Sovereign Post-Quantum Vault Operation",
        allowPasscodeFallback: Bool = false
    ) throws -> BiometricProofSigner {
        let gate = AppleBiometricGateService()
        guard gate.isHardwareBacked else {
            throw BiometricGateError.biometryUnavailable(
                "Hardware Secure Enclave posture required for PQ secret ceremony (rejected '\(gate.hardwarePostureIdentifier)')."
            )
        }
        return { intentKind, challengeNonce, payloadSha256, timestampMs in
            let challenge = PqBiometricIntentChallenge(
                intentKind: intentKind,
                challengeNonce: challengeNonce,
                payloadSha256: payloadSha256,
                issuedAtMs: timestampMs
            )
            try gate.ensureActiveSepKeyEnrolledInCoreVault(
                coreClient,
                localizedReason: localizedReason,
                allowPasscodeFallback: allowPasscodeFallback
            )
            let signedProof = try gate.signCriticalIntentChallengePromptingLaContextSync(
                challenge,
                localizedReason: localizedReason,
                allowPasscodeFallback: allowPasscodeFallback
            )
            try verifyHardwareBiometricProofOrThrow(signedProof)
            return BiometricIntentProofPayload(
                challengeNonce: signedProof.challengeNonce,
                intentSha256: signedProof.intentSha256,
                hsmPosture: signedProof.hsmPosture,
                attestationPayload: signedProof.attestationPayload,
                verifiedAtUnix: signedProof.verifiedAtUnix
            )
        }
    }

    /// Builds a `BiometricProofSigner` compatible with `SelfwareCoreClient` / `PqIdentityBridge` (`P0 #3`).
    /// Never falls back to an unattested software key: requires either an explicit `challengeSigner` verified via
    /// `verifyHardwareBiometricProofOrThrow` or a live hardware Secure Enclave `.biometryCurrentSet` P-256 key.
    public static func makeCoreBiometricProofSigner(
        coreClient: SelfwareCoreClient? = nil,
        localizedReason: String = "Authorize Sovereign Post-Quantum Vault Operation",
        challengeSigner: (@Sendable (PqBiometricIntentChallenge) throws -> BiometricApprovalProofModel)? = nil
    ) -> BiometricProofSigner {
        return { intentKind, challengeNonce, payloadSha256, timestampMs in
            let challenge = PqBiometricIntentChallenge(
                intentKind: intentKind,
                challengeNonce: challengeNonce,
                payloadSha256: payloadSha256,
                issuedAtMs: timestampMs
            )
            let signedProof: BiometricApprovalProofModel
            if let challengeSigner {
                signedProof = try challengeSigner(challenge)
            } else {
                let gate = AppleBiometricGateService()
                guard gate.isHardwareBacked else {
                    throw BiometricGateError.biometryUnavailable(
                        "Hardware Secure Enclave posture required for PQ secret ceremony (rejected '\(gate.hardwarePostureIdentifier)')."
                    )
                }
                if let coreClient {
                    try gate.ensureActiveSepKeyEnrolledInCoreVault(
                        coreClient,
                        localizedReason: localizedReason,
                        allowPasscodeFallback: false
                    )
                }
                signedProof = try gate.signCriticalIntentChallengePromptingLaContextSync(
                    challenge,
                    localizedReason: localizedReason,
                    allowPasscodeFallback: false
                )
            }
            try verifyHardwareBiometricProofOrThrow(signedProof)
            return BiometricIntentProofPayload(
                challengeNonce: signedProof.challengeNonce,
                intentSha256: signedProof.intentSha256,
                hsmPosture: signedProof.hsmPosture,
                attestationPayload: signedProof.attestationPayload,
                verifiedAtUnix: signedProof.verifiedAtUnix
            )
        }
    }

    /// Executes the 2-step `challenge -> BiometricGateService P-256 sign -> sw_mobile_confirm_biometric_intent_json -> retry`
    /// ceremony across the C FFI boundary (`P0 #3`). Never invokes sensitive PQ flows without verified hardware biometric proof.
    public static func executeTwoStepPqFfiOperation<T>(
        coreClient: SelfwareCoreClient,
        intentKind: String,
        uiProof: BiometricApprovalProofModel,
        challengeSigner: (@Sendable (PqBiometricIntentChallenge) throws -> BiometricApprovalProofModel)? = nil,
        operation: (BiometricProofSigner?) throws -> T
    ) throws -> T {
        try verifyHardwareBiometricProofOrThrow(uiProof)
        let coreSigner: BiometricProofSigner? = makeCoreBiometricProofSigner(
            coreClient: coreClient,
            challengeSigner: challengeSigner
        )
        do {
            return try operation(coreSigner)
        } catch {
            guard let challenge = PqBiometricIntentChallenge.extract(
                from: error,
                defaultIntentKind: intentKind
            ) else {
                throw error
            }
            let signedChallengeProof: BiometricApprovalProofModel
            if let challengeSigner {
                signedChallengeProof = try challengeSigner(challenge)
            } else {
                let gate = AppleBiometricGateService()
                try gate.ensureActiveSepKeyEnrolledInCoreVault(coreClient)
                signedChallengeProof = try gate.signCriticalIntentChallengePromptingLaContextSync(
                    challenge,
                    localizedReason: "Authorize Sovereign Post-Quantum Vault Operation",
                    allowPasscodeFallback: false
                )
            }
            try verifyHardwareBiometricProofOrThrow(signedChallengeProof)
            let confirmation = try coreClient.confirmBiometricIntent(
                nonce: challenge.challengeNonce,
                selectedOption: nil,
                proof: signedChallengeProof
            )
            guard confirmation.ok && confirmation.approved else {
                throw BiometricGateError.authenticationFailed(
                    "Core rejected hardware biometric intent confirmation for '\(challenge.intentKind)'."
                )
            }
            return try operation(coreSigner)
        }
    }

    /// Executes the 2-step Shamir identity reconstruction with inline `biometric_proof` JSON envelope
    /// through `sw_mobile_pq_reconstruct_shamir_json` (`P0 #3`).
    public static func executeTwoStepPqShamirReconstruct(
        coreClient: SelfwareCoreClient,
        shares: [String],
        uiProof: BiometricApprovalProofModel,
        challengeSigner: (@Sendable (PqBiometricIntentChallenge) throws -> BiometricApprovalProofModel)? = nil
    ) throws -> PqDeviceIdentityPublicModel {
        try verifyHardwareBiometricProofOrThrow(uiProof)
        let coreSigner = makeCoreBiometricProofSigner(
            coreClient: coreClient,
            challengeSigner: challengeSigner
        )
        return try coreClient.reconstructPqFromShamirShares(
            shares,
            persistToVault: true,
            biometricProofSigner: coreSigner
        )
    }

    /// Enrolls or reuses the device's single shared Apple `DCAppAttestService` (`apple_app_attest_cbor_v1`)
    /// `credCert` P-256 public key (`credCert == biometric_pubkey_hex`) in `coreClient`'s encrypted vault
    /// (`mesh_biometric.enc`) via `SharedAppAttestEnrollmentCoordinator`.
    /// Reuses an existing key whenever its public key matches `mesh_biometric.enc`, verifies key self-consistency
    /// on every fast path, and propagates Keychain persistence failures fail-closed.
    @discardableResult
    public func enrollOrReuseSharedAppAttestInCoreVault(
        _ coreClient: SelfwareCoreClient,
        deviceId: String = SharedAppAttestEnrollmentCoordinator.canonicalDefaultDeviceId,
        modalityOverride: String? = nil,
        appAttestProvider: (any AppAttestProviding)? = nil,
        legacyMigrationConsent: LegacyIdentityMigrationConsent? = nil
    ) async throws -> (record: CanonicalAppAttestKeyRecord, enrollment: BiometricHardwareEnrollment?, reusedExistingKey: Bool) {
        bindVaultClient(coreClient)
        try enrollmentCoordinator.verifyNoRepairRequired(allowInProgressIntent: true)
        let provider = appAttestProvider ?? injectedAppAttestProvider ?? AppleDCAppAttestProvider()
        guard provider.isSupported else {
            throw BiometricGateError.biometryUnavailable(
                "DCAppAttestService.shared.isSupported is false; production SEP hardware enrollment requires Apple App Attest."
            )
        }
        let resolvedModality = modalityOverride ?? (availableModality == .unavailable ? "face_id" : availableModality.rawValue)
        return try await enrollmentCoordinator.enrollOrReuseInCoreVault(
            coreClient: coreClient,
            keyTag: "\(Self.enclaveKeyService).\(Self.appAttestRecordAccount)",
            preferredDeviceId: deviceId,
            modality: resolvedModality,
            appAttestProvider: provider,
            trustedRootCertsDer: trustedRootCertsDer,
            legacyMigrationConsent: legacyMigrationConsent
        )
    }

    /// Signs a core-issued PQ `PqBiometricIntentChallenge` using the shared canonical App Attest key verified
    /// against `coreClient`'s `mesh_biometric.enc` record.
    public func signCriticalIntentChallengeWithSharedAppAttest(
        _ challenge: PqBiometricIntentChallenge,
        coreClient: SelfwareCoreClient? = nil,
        appAttestProvider: (any AppAttestProviding)? = nil
    ) async throws -> BiometricApprovalProofModel {
        guard challenge.challengeNonce.count >= 16 else {
            throw BiometricGateError.invalidChallengeNonce
        }
        guard challenge.payloadSha256.count == 64, !challenge.intentKind.isEmpty else {
            throw BiometricGateError.hardwareSigningFailed("Invalid core biometric intent challenge digest.")
        }
        if let coreClient {
            bindVaultClient(coreClient)
        }
        try enrollmentCoordinator.verifyNoRepairRequired(allowInProgressIntent: false)
        let targetClient = coreClient ?? currentBoundVaultClient()
        let vaultRecord = try targetClient?.enrolledHardwareBiometricRecord()
        guard let record = try enrollmentCoordinator.loadVerifiedRecord(
            matchingVaultRecord: vaultRecord,
            requireVaultMatchWhenPresent: true
        ) else {
            throw BiometricGateError.authenticationFailed(
                "Canonical App Attest key is missing or mismatches the vault's enrolled hardware biometric key (mesh_biometric.enc)."
            )
        }
        let provider = appAttestProvider ?? injectedAppAttestProvider ?? AppleDCAppAttestProvider()
        guard provider.isSupported else {
            throw BiometricGateError.biometryUnavailable(
                "DCAppAttestService.shared.isSupported is false; cannot sign PQ challenge with App Attest."
            )
        }
        let credCkPub = try record.verifyCryptographicSelfConsistency()
        let nowMs = max(challenge.issuedAtMs ?? 0, UInt64(Date().timeIntervalSince1970 * 1000))
        let transcript = Self.buildCanonicalBiometricIntentTranscript(
            intentKind: challenge.intentKind,
            challengeNonce: challenge.challengeNonce,
            payloadSha256: challenge.payloadSha256,
            timestampMs: nowMs,
            hsmPosture: Self.secureEnclavePosture
        )
        let payloadData = Data(transcript.utf8)
        let clientDataHash = Data(SHA256.hash(data: payloadData))
        let assertionCbor: Data
        do {
            assertionCbor = try await provider.generateAssertion(
                keyId: record.keyId,
                clientDataHash: clientDataHash
            )
        } catch {
            if let revReason = SharedAppAttestEnrollmentCoordinator.classifyRevocationOrBiometricInvalidationError(error) {
                enrollmentCoordinator.latchCredentialRevoked(reason: revReason, coreClient: targetClient)
                throw SelfwareCoreError.credentialRevokedOrLocked(revReason)
            }
            throw error
        }
        guard BiometricHardwareAssertion.verifyP256DerOrAppAttestAssertion(
            signatureBytes: assertionCbor,
            publicKey: credCkPub,
            transcriptData: payloadData
        ) else {
            throw BiometricGateError.hardwareSigningFailed(
                "DCAppAttestService CBOR PQ assertion self-verification against enrolled credCert failed."
            )
        }
        let sigHex = assertionCbor.map { String(format: "%02x", $0) }.joined()
        let envelope = SignedBiometricAttestationEnvelopePayload(
            v: 2,
            algorithm: "p256_ecdsa_sha256",
            public_key_hex: record.p256PublicKeyX963Hex,
            intent_kind: challenge.intentKind,
            signature_hex: sigHex
        )
        let envData = try JSONEncoder().encode(envelope)
        guard let envJson = String(data: envData, encoding: .utf8) else {
            throw BiometricGateError.hardwareSigningFailed("Failed to encode biometric attestation envelope JSON.")
        }
        return BiometricApprovalProofModel(
            challengeNonce: challenge.challengeNonce,
            intentSha256: challenge.payloadSha256,
            hsmPosture: Self.secureEnclavePosture,
            attestationPayload: envJson,
            verifiedAtUnix: nowMs,
            publicKeyHex: record.p256PublicKeyX963Hex
        )
    }

    /// Enrolls (or reuses) the device's single hardware-attested Apple `DCAppAttestService` (`apple_app_attest_cbor_v1`)
    /// `credCert` P-256 public key (`credCert == biometric_pubkey_hex`) into `coreClient`'s encrypted vault
    /// (`mesh_biometric.enc`) using single-key `DCAppAttestService.generateAssertion` CBOR verification.
    /// This single-key App Attest model is distinct from the intentional legacy local `.biometryCurrentSet`
    /// `SecureEnclave.P256` signing fallback (`loadOrCreateSecureEnclaveSigningKey`) and never uses dual-key PoP
    /// or self-seeded `trusted_attestation_roots.enc` (`Crit-1` & `Crit-3`).
    @discardableResult
    public func enrollHardwareSepKeyWithAppAttestInCoreVault(
        _ coreClient: SelfwareCoreClient,
        deviceId: String = SharedAppAttestEnrollmentCoordinator.canonicalDefaultDeviceId,
        localizedReason: String = "Enroll Face ID / Touch ID Secure Enclave key for Sovereign Vault",
        allowPasscodeFallback: Bool = false,
        appAttestProvider: (any AppAttestProviding)? = nil
    ) async throws -> BiometricHardwareEnrollment {
        #if targetEnvironment(simulator)
        _ = coreClient
        _ = deviceId
        _ = localizedReason
        _ = allowPasscodeFallback
        _ = appAttestProvider
        throw BiometricGateError.biometryUnavailable(
            "Simulator posture '\(Self.simulatorUnattestedPosture)' cannot enroll a hardware Secure Enclave key."
        )
        #else
        guard SecureEnclave.isAvailable else {
            throw BiometricGateError.biometryUnavailable(
                "Host posture '\(Self.softwareUnattestedPosture)' lacks hardware Secure Enclave."
            )
        }
        bindVaultClient(coreClient)
        let provider = appAttestProvider ?? injectedAppAttestProvider ?? AppleDCAppAttestProvider()
        guard provider.isSupported else {
            throw BiometricGateError.biometryUnavailable(
                "DCAppAttestService.shared.isSupported is false; production SEP hardware enrollment requires Apple App Attest."
            )
        }
        let context = try await evaluateFreshLaContext(
            localizedReason: localizedReason,
            allowPasscodeFallback: allowPasscodeFallback
        )
        return try await completeSepKeyAppAttestEnrollmentWithEvaluatedContext(
            coreClient: coreClient,
            authenticationContext: context,
            deviceId: deviceId,
            appAttestProvider: provider
        )
        #endif
    }

    #if !targetEnvironment(simulator)
    private func completeSepKeyAppAttestEnrollmentWithEvaluatedContext(
        coreClient: SelfwareCoreClient,
        authenticationContext: LAContext,
        deviceId: String,
        appAttestProvider: any AppAttestProviding
    ) async throws -> BiometricHardwareEnrollment {
        _ = authenticationContext
        bindVaultClient(coreClient)
        let modality = availableModality == .unavailable ? "face_id" : availableModality.rawValue
        let outcome = try await enrollOrReuseSharedAppAttestInCoreVault(
            coreClient,
            deviceId: deviceId,
            modalityOverride: modality,
            appAttestProvider: appAttestProvider
        )
        if let enrollment = outcome.enrollment {
            return enrollment
        }
        // Reused already-enrolled vault + Keychain key; synthesize verified receipt metadata for caller compatibility.
        let vaultRec = try coreClient.enrolledHardwareBiometricRecord()
        let effectiveDevice = vaultRec?.deviceId ?? outcome.record.attestedDeviceId ?? deviceId
        let coordinated = try await enrollmentCoordinator.enrollOrReuseForPairing(
            keyTag: "\(Self.enclaveKeyService).\(Self.appAttestRecordAccount)",
            deviceId: effectiveDevice,
            timestampMs: UInt64(Date().timeIntervalSince1970 * 1000),
            challengeNonceHex: nil,
            modality: modality,
            appAttestProvider: appAttestProvider,
            trustedRootCertsDer: trustedRootCertsDer,
            vaultRecord: vaultRec,
            coreClient: coreClient
        )
        return coordinated.enrollment
    }
    #endif

    /// Ensures the device's single-key Apple App Attest (`credCert == biometric_pubkey_hex`) key is enrolled in
    /// `coreClient`'s encrypted vault via `apple_app_attest_cbor_v1` (`Crit-1` & `Crit-3`), verifying exact
    /// public-key continuity against `mesh_biometric.enc` on every fast path.
    public func ensureActiveSepKeyEnrolledInCoreVault(
        _ coreClient: SelfwareCoreClient,
        localizedReason: String = "Enroll Face ID / Touch ID Secure Enclave key for Sovereign Vault",
        allowPasscodeFallback: Bool = false
    ) throws {
        #if targetEnvironment(simulator)
        _ = coreClient
        _ = localizedReason
        _ = allowPasscodeFallback
        throw BiometricGateError.biometryUnavailable(
            "Simulator posture '\(Self.simulatorUnattestedPosture)' cannot enroll a hardware Secure Enclave key."
        )
        #else
        guard SecureEnclave.isAvailable else {
            throw BiometricGateError.biometryUnavailable(
                "Host posture '\(Self.softwareUnattestedPosture)' lacks hardware Secure Enclave."
            )
        }
        bindVaultClient(coreClient)
        if let vaultRecord = try coreClient.enrolledHardwareBiometricRecord(),
           let matchedRecord = try enrollmentCoordinator.loadVerifiedRecord(
               matchingVaultRecord: vaultRecord,
               requireVaultMatchWhenPresent: true
           )
        {
            _ = try matchedRecord.verifyCryptographicSelfConsistency()
            return
        }
        guard !Thread.isMainThread else {
            throw BiometricGateError.biometryUnavailable(
                "Hardware App Attest + Secure Enclave enrollment must be invoked asynchronously off the main thread."
            )
        }
        let provider = injectedAppAttestProvider ?? AppleDCAppAttestProvider()
        guard provider.isSupported else {
            throw BiometricGateError.biometryUnavailable(
                "DCAppAttestService.shared.isSupported is false; refusing software root self-seeding fail-closed."
            )
        }
        let sem = DispatchSemaphore(value: 0)
        var outcome: Result<BiometricHardwareEnrollment, Error>?
        Task.detached(priority: .userInitiated) {
            do {
                let enrolled = try await self.enrollHardwareSepKeyWithAppAttestInCoreVault(
                    coreClient,
                    localizedReason: localizedReason,
                    allowPasscodeFallback: allowPasscodeFallback,
                    appAttestProvider: provider
                )
                outcome = .success(enrolled)
            } catch {
                outcome = .failure(error)
            }
            sem.signal()
        }
        sem.wait()
        if case .failure(let error) = outcome {
            throw error
        }
        #endif
    }

    internal static func decodeEvenHex(_ raw: String) -> Data? {
        let clean = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard clean.count % 2 == 0, !clean.isEmpty else { return nil }
        var data = Data(capacity: clean.count / 2)
        var idx = clean.startIndex
        while idx < clean.endIndex {
            let next = clean.index(idx, offsetBy: 2)
            guard let byte = UInt8(clean[idx..<next], radix: 16) else { return nil }
            data.append(byte)
            idx = next
        }
        return data
    }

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
        return Self.resolvePosture(isSimulator: true, secureEnclaveAvailable: false).posture
        #else
        return Self.resolvePosture(isSimulator: false, secureEnclaveAvailable: SecureEnclave.isAvailable).posture
        #endif
    }

    public var isHardwareBacked: Bool {
        #if targetEnvironment(simulator)
        return false
        #else
        return SecureEnclave.isAvailable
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

        let context = try await evaluateFreshLaContext(
            localizedReason: localizedReason,
            allowPasscodeFallback: allowPasscodeFallback
        )

        let intentSha256 = BiometricApprovalProofModel.computeIntentSha256(
            challengeNonce: trimmedNonce,
            intentSummary: intentSummary
        )

        let (hsmPosture, signatureHex, publicKeyHex) = try await signIntentDigestAsync(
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

    /// Evaluates `LAContext` biometrics and signs a core-issued PQ critical-intent challenge
    /// (`selfware-biometric-intent:v2:...`) with the hardware App Attest `credCert` / SEP P-256 key (`P0 #3`).
    public func signCriticalIntentChallenge(
        _ challenge: PqBiometricIntentChallenge,
        localizedReason: String,
        allowPasscodeFallback: Bool = false
    ) async throws -> BiometricApprovalProofModel {
        guard challenge.challengeNonce.count >= 16 else {
            throw BiometricGateError.invalidChallengeNonce
        }
        guard challenge.payloadSha256.count == 64, !challenge.intentKind.isEmpty else {
            throw BiometricGateError.hardwareSigningFailed("Invalid core biometric intent challenge digest.")
        }
        let context = try await evaluateFreshLaContext(
            localizedReason: localizedReason,
            allowPasscodeFallback: allowPasscodeFallback
        )
        return try await signCriticalIntentChallengeWithContextAsync(challenge, authenticationContext: context)
    }

    /// Evaluates `LAContext` Face ID / Touch ID synchronously on a background thread (or signs with a fresh `LAContext`
    /// if already on the main thread) and signs a core-issued `PqBiometricIntentChallenge` with the hardware SEP P-256 key (`Crit-1`).
    public func signCriticalIntentChallengePromptingLaContextSync(
        _ challenge: PqBiometricIntentChallenge,
        localizedReason: String,
        allowPasscodeFallback: Bool = false
    ) throws -> BiometricApprovalProofModel {
        guard challenge.challengeNonce.count >= 16 else {
            throw BiometricGateError.invalidChallengeNonce
        }
        guard challenge.payloadSha256.count == 64, !challenge.intentKind.isEmpty else {
            throw BiometricGateError.hardwareSigningFailed("Invalid core biometric intent challenge digest.")
        }
        if Thread.isMainThread {
            return try signCriticalIntentChallengeUsingStoredSepKey(challenge)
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
        let sem = DispatchSemaphore(value: 0)
        var evalError: BiometricGateError?
        context.evaluatePolicy(policy, localizedReason: localizedReason) { success, error in
            if !success {
                if let laError = error as? LAError {
                    switch laError.code {
                    case .userCancel, .systemCancel, .appCancel:
                        evalError = .userCancelled
                    case .biometryNotAvailable, .biometryNotEnrolled, .passcodeNotSet:
                        evalError = .biometryUnavailable(laError.localizedDescription)
                    default:
                        evalError = .authenticationFailed(laError.localizedDescription)
                    }
                } else {
                    evalError = .authenticationFailed(error?.localizedDescription ?? "Unknown biometric error.")
                }
            }
            sem.signal()
        }
        sem.wait()
        if let evalError {
            throw evalError
        }
        return try signCriticalIntentChallengeWithContext(challenge, authenticationContext: context)
    }

    /// Signs a core-issued `PqBiometricIntentChallenge` using the device's SEP key inside an active ceremony.
    public func signCriticalIntentChallengeUsingStoredSepKey(
        _ challenge: PqBiometricIntentChallenge
    ) throws -> BiometricApprovalProofModel {
        let context = LAContext()
        context.localizedFallbackTitle = ""
        return try signCriticalIntentChallengeWithContext(challenge, authenticationContext: context)
    }

    private func signCriticalIntentChallengeWithContextAsync(
        _ challenge: PqBiometricIntentChallenge,
        authenticationContext: LAContext
    ) async throws -> BiometricApprovalProofModel {
        let nowMs = max(challenge.issuedAtMs ?? 0, UInt64(Date().timeIntervalSince1970 * 1000))
        let posture = hardwarePostureIdentifier
        let transcript = Self.buildCanonicalBiometricIntentTranscript(
            intentKind: challenge.intentKind,
            challengeNonce: challenge.challengeNonce,
            payloadSha256: challenge.payloadSha256,
            timestampMs: nowMs,
            hsmPosture: posture
        )
        let (signedPosture, sigHex, pubHex) = try await signIntentDigestAsync(
            Data(transcript.utf8),
            authenticationContext: authenticationContext
        )
        let envelope = SignedBiometricAttestationEnvelopePayload(
            v: 2,
            algorithm: "p256_ecdsa_sha256",
            public_key_hex: pubHex,
            intent_kind: challenge.intentKind,
            signature_hex: sigHex
        )
        let envData = try JSONEncoder().encode(envelope)
        guard let envJson = String(data: envData, encoding: .utf8) else {
            throw BiometricGateError.hardwareSigningFailed("Failed to encode biometric attestation envelope JSON.")
        }
        return BiometricApprovalProofModel(
            challengeNonce: challenge.challengeNonce,
            intentSha256: challenge.payloadSha256,
            hsmPosture: signedPosture,
            attestationPayload: envJson,
            verifiedAtUnix: nowMs,
            publicKeyHex: pubHex
        )
    }

    private func signCriticalIntentChallengeWithContext(
        _ challenge: PqBiometricIntentChallenge,
        authenticationContext: LAContext
    ) throws -> BiometricApprovalProofModel {
        let nowMs = max(challenge.issuedAtMs ?? 0, UInt64(Date().timeIntervalSince1970 * 1000))
        let posture = hardwarePostureIdentifier
        let transcript = Self.buildCanonicalBiometricIntentTranscript(
            intentKind: challenge.intentKind,
            challengeNonce: challenge.challengeNonce,
            payloadSha256: challenge.payloadSha256,
            timestampMs: nowMs,
            hsmPosture: posture
        )
        let (signedPosture, sigHex, pubHex) = try signIntentDigest(
            Data(transcript.utf8),
            authenticationContext: authenticationContext
        )
        let envelope = SignedBiometricAttestationEnvelopePayload(
            v: 2,
            algorithm: "p256_ecdsa_sha256",
            public_key_hex: pubHex,
            intent_kind: challenge.intentKind,
            signature_hex: sigHex
        )
        let envData = try JSONEncoder().encode(envelope)
        guard let envJson = String(data: envData, encoding: .utf8) else {
            throw BiometricGateError.hardwareSigningFailed("Failed to encode biometric attestation envelope JSON.")
        }
        return BiometricApprovalProofModel(
            challengeNonce: challenge.challengeNonce,
            intentSha256: challenge.payloadSha256,
            hsmPosture: signedPosture,
            attestationPayload: envJson,
            verifiedAtUnix: nowMs,
            publicKeyHex: pubHex
        )
    }

    /// Evaluates `LAContext` biometrics and signs arbitrary canonical UTF-8 message bytes (such as
    /// `selfware-heartbeat-l3:v1:{blueprint_id}:{nonce}:{timestamp_ms}`) with the hardware SEP / App Attest P-256 key (`M2`).
    public func signCanonicalTranscript(
        _ transcript: String,
        challengeNonce: String,
        localizedReason: String,
        allowPasscodeFallback: Bool = false
    ) async throws -> (posture: String, isHardwareBacked: Bool, signatureDerHex: String, publicKeyX963Hex: String) {
        let cleanNonce = challengeNonce.trimmingCharacters(in: .whitespacesAndNewlines)
        guard cleanNonce.count >= 16 else {
            throw BiometricGateError.invalidChallengeNonce
        }
        let context = try await evaluateFreshLaContext(
            localizedReason: localizedReason,
            allowPasscodeFallback: allowPasscodeFallback
        )
        let (posture, sigHex, pubHex) = try await signIntentDigestAsync(
            Data(transcript.utf8),
            authenticationContext: context
        )
        return (
            posture: posture,
            isHardwareBacked: posture == Self.secureEnclavePosture,
            signatureDerHex: sigHex,
            publicKeyX963Hex: pubHex
        )
    }

    private func evaluateFreshLaContext(
        localizedReason: String,
        allowPasscodeFallback: Bool
    ) async throws -> LAContext {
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
        return context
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

    private func signIntentDigestAsync(
        _ payload: Data,
        authenticationContext: LAContext
    ) async throws -> (posture: String, signatureHex: String, publicKeyHex: String) {
        try enrollmentCoordinator.verifyNoRepairRequired(allowInProgressIntent: false)
        #if !targetEnvironment(simulator)
        if SecureEnclave.isAvailable {
            let provider = injectedAppAttestProvider ?? AppleDCAppAttestProvider()
            let vaultRec = try currentBoundVaultClient()?.enrolledHardwareBiometricRecord()
            let verifiedRecord = try enrollmentCoordinator.loadVerifiedRecord(
                matchingVaultRecord: vaultRec,
                requireVaultMatchWhenPresent: true
            )
            if vaultRec != nil && verifiedRecord == nil {
                throw BiometricGateError.authenticationFailed(
                    "Canonical App Attest key is missing or mismatches the vault's enrolled hardware biometric key (mesh_biometric.enc)."
                )
            }
            if provider.isSupported, let record = verifiedRecord {
                let credCkPub = try record.verifyCryptographicSelfConsistency()
                let clientDataHash = Data(SHA256.hash(data: payload))
                let assertionCbor = try await provider.generateAssertion(
                    keyId: record.keyId,
                    clientDataHash: clientDataHash
                )
                guard BiometricHardwareAssertion.verifyP256DerOrAppAttestAssertion(
                    signatureBytes: assertionCbor,
                    publicKey: credCkPub,
                    transcriptData: payload
                ) else {
                    throw BiometricGateError.hardwareSigningFailed(
                        "DCAppAttestService CBOR assertion self-verification against enrolled credCert failed."
                    )
                }
                let hex = assertionCbor.map { String(format: "%02x", $0) }.joined()
                return (Self.secureEnclavePosture, hex, record.p256PublicKeyX963Hex)
            }
        }
        #endif
        return try signIntentDigest(payload, authenticationContext: authenticationContext)
    }

    private func signIntentDigest(
        _ payload: Data,
        authenticationContext: LAContext
    ) throws -> (posture: String, signatureHex: String, publicKeyHex: String) {
        try enrollmentCoordinator.verifyNoRepairRequired(allowInProgressIntent: false)
        #if targetEnvironment(simulator)
        // Honest Simulator posture (`P0 #3`, AGENTS.md Rule 3): ephemeral software key is NEVER hardware/Keychain-bound SEP.
        _ = authenticationContext
        let ephemeralKey = P256.Signing.PrivateKey()
        let sig = try ephemeralKey.signature(for: payload)
        let hex = sig.derRepresentation.map { String(format: "%02x", $0) }.joined()
        let pubHex = ephemeralKey.publicKey.x963Representation.map { String(format: "%02x", $0) }.joined()
        return (Self.simulatorUnattestedPosture, hex, pubHex)
        #else
        if SecureEnclave.isAvailable {
            let provider = injectedAppAttestProvider ?? AppleDCAppAttestProvider()
            let vaultRec = try currentBoundVaultClient()?.enrolledHardwareBiometricRecord()
            let verifiedRecord = try enrollmentCoordinator.loadVerifiedRecord(
                matchingVaultRecord: vaultRec,
                requireVaultMatchWhenPresent: true
            )
            if vaultRec != nil && verifiedRecord == nil {
                throw BiometricGateError.authenticationFailed(
                    "Canonical App Attest key is missing or mismatches the vault's enrolled hardware biometric key (mesh_biometric.enc)."
                )
            }
            if provider.isSupported,
               !Thread.isMainThread,
               let record = verifiedRecord
            {
                let credCkPub = try record.verifyCryptographicSelfConsistency()
                let clientDataHash = Data(SHA256.hash(data: payload))
                let sem = DispatchSemaphore(value: 0)
                var assertionOutcome: Result<Data, Error>?
                Task.detached(priority: .userInitiated) {
                    do {
                        let cbor = try await provider.generateAssertion(
                            keyId: record.keyId,
                            clientDataHash: clientDataHash
                        )
                        assertionOutcome = .success(cbor)
                    } catch {
                        assertionOutcome = .failure(error)
                    }
                    sem.signal()
                }
                sem.wait()
                switch assertionOutcome {
                case .success(let assertionCbor):
                    guard BiometricHardwareAssertion.verifyP256DerOrAppAttestAssertion(
                        signatureBytes: assertionCbor,
                        publicKey: credCkPub,
                        transcriptData: payload
                    ) else {
                        throw BiometricGateError.hardwareSigningFailed(
                            "DCAppAttestService CBOR assertion self-verification against enrolled credCert failed."
                        )
                    }
                    let hex = assertionCbor.map { String(format: "%02x", $0) }.joined()
                    return (Self.secureEnclavePosture, hex, record.p256PublicKeyX963Hex)
                case .failure(let err):
                    throw BiometricGateError.hardwareSigningFailed(err.localizedDescription)
                case .none:
                    throw BiometricGateError.hardwareSigningFailed("DCAppAttestService.generateAssertion returned no outcome.")
                }
            }

            // Intentional legacy local `.biometryCurrentSet` Secure Enclave P-256 signing fallback used only
            // when no canonical single-key App Attest record is enrolled (separate from single-key App Attest).
            do {
                let sepKey = try loadOrCreateSecureEnclaveSigningKey(authenticationContext: authenticationContext)
                let sig = try sepKey.signature(for: payload)
                let hex = sig.derRepresentation.map { String(format: "%02x", $0) }.joined()
                let pubHex = sepKey.publicKey.x963Representation.map { String(format: "%02x", $0) }.joined()
                return (Self.secureEnclavePosture, hex, pubHex)
            } catch let gateErr as BiometricGateError {
                throw gateErr
            } catch {
                throw BiometricGateError.hardwareSigningFailed(error.localizedDescription)
            }
        }
        // Physical host without Secure Enclave (`P0 #3`): NEVER claim hardware/Keychain-bound SEP for an ephemeral software key.
        let fallbackKey = P256.Signing.PrivateKey()
        let sig = try fallbackKey.signature(for: payload)
        let hex = sig.derRepresentation.map { String(format: "%02x", $0) }.joined()
        let pubHex = fallbackKey.publicKey.x963Representation.map { String(format: "%02x", $0) }.joined()
        return (Self.softwareUnattestedPosture, hex, pubHex)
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

        // P0 #3: Probe whether biometric hardware exists on this host.
        // When biometric hardware is present, strictly require `.biometryCurrentSet` (never downgrade to `.userPresence` or unconstrained).
        // Fall back to `.userPresence` ONLY when `.biometryCurrentSet` is hardware-unsupported on the device SEP.
        let probeContext = LAContext()
        var bioProbeError: NSError?
        _ = probeContext.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &bioProbeError)
        let biometryHardwareSupported: Bool = {
            if let laErr = bioProbeError as? LAError, laErr.code == .biometryNotAvailable {
                return false
            }
            return probeContext.biometryType != .none
        }()

        var biometryError: Unmanaged<CFError>?
        let biometryFlags = Self.resolveSepAccessControlFlags(biometryCurrentSetHardwareSupported: true)
        if let biometryAccessControl = SecAccessControlCreateWithFlags(
            kCFAllocatorDefault,
            kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
            biometryFlags,
            &biometryError
        ) {
            do {
                let created = try SecureEnclave.P256.Signing.PrivateKey(
                    accessControl: biometryAccessControl,
                    authenticationContext: authenticationContext
                )
                try persistEnclaveKeyRepresentation(created.dataRepresentation)
                return created
            } catch {
                if biometryHardwareSupported {
                    throw BiometricGateError.hardwareSigningFailed(
                        "Secure Enclave .biometryCurrentSet key creation failed: \(error.localizedDescription)"
                    )
                }
            }
        } else if biometryHardwareSupported {
            let reason = (biometryError?.takeRetainedValue() as Error?)?.localizedDescription
                ?? "Unable to create .biometryCurrentSet SecAccessControl for Secure Enclave key."
            throw BiometricGateError.hardwareSigningFailed(reason)
        }

        // `.userPresence` fallback ONLY when `.biometryCurrentSet` is hardware-unsupported (never unconstrained).
        var presenceError: Unmanaged<CFError>?
        let fallbackFlags = Self.resolveSepAccessControlFlags(biometryCurrentSetHardwareSupported: false)
        guard let presenceAccessControl = SecAccessControlCreateWithFlags(
            kCFAllocatorDefault,
            kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
            fallbackFlags,
            &presenceError
        ) else {
            let reason = (presenceError?.takeRetainedValue() as Error?)?.localizedDescription
                ?? "Unable to create .userPresence SecAccessControl for Secure Enclave key."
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
