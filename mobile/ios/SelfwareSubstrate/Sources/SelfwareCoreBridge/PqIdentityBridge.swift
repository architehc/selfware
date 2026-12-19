import CSelfwareMobileABI
import CryptoKit
import Foundation
import Security

// MARK: - Audited NIST FIPS 203 (ML-KEM-768) + FIPS 204 (ML-DSA-65) Identity Models

public struct PqDeviceIdentityPublicModel: Codable, Equatable, Sendable {
    public let version: UInt8
    public let kem_algorithm: String
    public let sig_algorithm: String
    public let aead_algorithm: String
    public let recovery_fingerprint_hex: String
    public let did_swpq1: String?
    public let kem_public_key_sha256: String
    public let dsa_public_key_sha256: String
    public let kem_public_key_hex: String
    public let dsa_public_key_hex: String
    public let kem_public_key_bytes: Int
    public let dsa_public_key_bytes: Int
    public let cloud_bytes_sent: UInt64

    /// Non-secret sovereign DID derived strictly from the public recovery fingerprint
    /// (`did:swpq1:<recovery_fingerprint_hex>`). Never embeds secret `R_pq` / `swpq1` material.
    public var resolvedDid: String {
        if let did = did_swpq1?.trimmingCharacters(in: .whitespacesAndNewlines), !did.isEmpty {
            return did
        }
        return "did:swpq1:\(recovery_fingerprint_hex)"
    }

    public init(
        version: UInt8,
        kem_algorithm: String,
        sig_algorithm: String,
        aead_algorithm: String,
        recovery_fingerprint_hex: String,
        did_swpq1: String? = nil,
        kem_public_key_sha256: String,
        dsa_public_key_sha256: String,
        kem_public_key_hex: String,
        dsa_public_key_hex: String,
        kem_public_key_bytes: Int,
        dsa_public_key_bytes: Int,
        cloud_bytes_sent: UInt64
    ) {
        self.version = version
        self.kem_algorithm = kem_algorithm
        self.sig_algorithm = sig_algorithm
        self.aead_algorithm = aead_algorithm
        self.recovery_fingerprint_hex = recovery_fingerprint_hex
        self.did_swpq1 = did_swpq1
        self.kem_public_key_sha256 = kem_public_key_sha256
        self.dsa_public_key_sha256 = dsa_public_key_sha256
        self.kem_public_key_hex = kem_public_key_hex
        self.dsa_public_key_hex = dsa_public_key_hex
        self.kem_public_key_bytes = kem_public_key_bytes
        self.dsa_public_key_bytes = dsa_public_key_bytes
        self.cloud_bytes_sent = cloud_bytes_sent
    }
}

public struct PqIdentityGetOrCreateResult: Codable, Equatable, Sendable {
    public let ok: Bool
    public let created: Bool
    public let identity: PqDeviceIdentityPublicModel
    public let cloud_bytes_sent: UInt64?
    public let egress_cloud_bytes: UInt64?
}

public struct PqRecoveryKeyExportResult: Codable, Equatable, Sendable {
    public let ok: Bool
    public let recovery_key_swpq1: String
    public let recovery_fingerprint_hex: String
    public let kem_public_key_sha256: String
    public let dsa_public_key_sha256: String
    public let biometric_gate: String?
    public let egress_cloud_bytes: UInt64

    public init(
        ok: Bool,
        recovery_key_swpq1: String,
        recovery_fingerprint_hex: String,
        kem_public_key_sha256: String,
        dsa_public_key_sha256: String,
        biometric_gate: String? = nil,
        egress_cloud_bytes: UInt64
    ) {
        self.ok = ok
        self.recovery_key_swpq1 = recovery_key_swpq1
        self.recovery_fingerprint_hex = recovery_fingerprint_hex
        self.kem_public_key_sha256 = kem_public_key_sha256
        self.dsa_public_key_sha256 = dsa_public_key_sha256
        self.biometric_gate = biometric_gate
        self.egress_cloud_bytes = egress_cloud_bytes
    }
}

public struct RecoveryKeyVerificationModel: Codable, Equatable, Sendable {
    public let valid: Bool
    public let recovery_fingerprint_hex: String
    public let kem_public_key_sha256: String
    public let dsa_public_key_sha256: String
}

public struct PqSignatureProofModel: Codable, Equatable, Sendable {
    public let algorithm: String
    public let recovery_fingerprint_hex: String
    public let verifying_key_hex: String
    public let message_sha256: String
    public let context: String
    public let signature_hex: String
    public let signature_bytes: Int
}

public struct PqPortableBackupEnvelopeModel: Codable, Equatable, Sendable {
    public let magic: String
    public let version: UInt8
    public let kem_algorithm: String
    public let sig_algorithm: String
    public let aead_algorithm: String
    public let aad_label: String
    public let recipient_kem_sha256: String
    public let kem_ciphertext_hex: String
    public let nonce_hex: String
    public let ciphertext_hex: String
    public let signer_verifying_key_hex: String?
    public let signature_hex: String?
    public let cloud_bytes_sent: UInt64
}

public struct PqKeyShredReceiptModel: Codable, Equatable, Sendable {
    public let ok: Bool
    public let identity_files_shredded: Int
    public let ram_zeroized: Bool
    public let requires_platform_key_delete: Bool
    public let cloud_bytes_sent: UInt64
    public let dual_custody_notice: String
}

public struct AppleHardwareRootPosture: Codable, Equatable, Sendable {
    public let isSimulator: Bool
    public let secureEnclaveAvailable: Bool
    public let hardwareRootKind: String
    public let pqAlgorithmSuite: String
}

private struct PqVerifyRecoveryEnvelope: Decodable {
    let ok: Bool
    let verification: RecoveryKeyVerificationModel
}

private struct PqRecoverEnvelope: Decodable {
    let ok: Bool
    let recovered: Bool
    let identity: PqDeviceIdentityPublicModel
}

private struct PqSignEnvelope: Decodable {
    let ok: Bool
    let proof: PqSignatureProofModel
}

private struct PqVerifySigEnvelope: Decodable {
    let ok: Bool
    let valid: Bool
}

private struct PqSealBackupEnvelope: Decodable {
    let ok: Bool
    let envelope: PqPortableBackupEnvelopeModel
}

private struct PqOpenBackupEnvelope: Decodable {
    let ok: Bool
    let plaintext_utf8: String
}

private struct PqShredEnvelope: Decodable {
    let ok: Bool
    let receipt: PqKeyShredReceiptModel
}

private struct PqSplitShamirEnvelope: Decodable {
    let ok: Bool
    let kit: ShamirRecoveryKitModel
    let cloud_egress_bytes: UInt64?
}

private struct PqDecodeShamirShareEnvelope: Decodable {
    let ok: Bool
    let share: ShamirShareMetadataModel
}

private struct PqReconstructShamirEnvelope: Decodable {
    let ok: Bool
    let persisted: Bool
    let identity: PqDeviceIdentityPublicModel
}

// MARK: - Keychain Complete Hardware Key Deletion

public extension SelfwareKeychainVaultKey {
    /// Honest hardware-root posture report (never mislabels iOS Simulator as physical Secure Enclave).
    static func probeHardwareRootPosture() -> AppleHardwareRootPosture {
        #if targetEnvironment(simulator)
        let isSim = true
        let sepAvailable = false
        let rootKind = "ios_simulator_virtual_keychain"
        #else
        let isSim = false
        let sepAvailable = SecureEnclave.isAvailable
        let rootKind = sepAvailable ? "apple_secure_enclave_keychain" : "apple_keychain_this_device_only"
        #endif
        return AppleHardwareRootPosture(
            isSimulator: isSim,
            secureEnclaveAvailable: sepAvailable,
            hardwareRootKind: rootKind,
            pqAlgorithmSuite: "NIST-FIPS-203-ML-KEM-768+NIST-FIPS-204-ML-DSA-65+AES-256-GCM"
        )
    }

    /// 1-tap Delete All Hardware Keys on Apple platforms: removes vault master key, PQ Keychain
    /// slots, Social Airlock BYO token slot, and any simulator/macOS fallback key file.
    @discardableResult
    func deleteAllHardwareKeys(fallbackFileURL: URL? = nil) -> Bool {
        let primaryOk = (try? deleteKey(fallbackFileURL: fallbackFileURL)) != nil
        let socialOk = SocialAirlockKeychainTokenStore().deleteAllTokens()
        let pqServices = [
            "design.selfware.substrate.pq.kem",
            "design.selfware.substrate.pq.dsa",
            "design.selfware.substrate.pq.root",
        ]
        var pqOk = true
        for svc in pqServices {
            let q: [String: Any] = [
                kSecClass as String: kSecClassGenericPassword,
                kSecAttrService as String: svc,
                kSecAttrSynchronizable as String: kCFBooleanFalse as Any,
            ]
            let status = SecItemDelete(q as CFDictionary)
            if status != errSecSuccess && status != errSecItemNotFound {
                pqOk = false
            }
        }
        return primaryOk && socialOk && pqOk
    }
}

// MARK: - SelfwareSubstrateClient Post-Quantum Identity FFI Extensions

public extension SelfwareSubstrateClient {
    /// Load or provision the persistent device-unique NIST FIPS 203 (`ML-KEM-768`) + FIPS 204
    /// (`ML-DSA-65`) identity sealed inside the hardware-backed vault (`0 B` cloud egress).
    func getOrCreatePqIdentity() throws -> PqIdentityGetOrCreateResult {
        let raw = try invokeStringOperation("sw_mobile_pq_identity_get_or_create_json") { h in
            sw_mobile_pq_identity_get_or_create_json(h)
        }
        try checkFfiError(raw)
        return try decode(
            PqIdentityGetOrCreateResult.self,
            from: raw,
            operation: "sw_mobile_pq_identity_get_or_create_json"
        )
    }

    /// Export the offline user-held BIP-350 Bech32m recovery key (`swpq1...`, `0 B` cloud escrow).
    /// When a `biometricAssertionSigner` (or `registeredBiometricTranscriptSigner` / `enrolledBiometricKeyManager`)
    /// is provided, executes the native `"__stage__"` -> `selfware-critical-intent:v1:...` P-256 ECDSA-SHA256
    /// proof -> one-shot confirm -> `sw_mobile_pq_export_recovery_key_json` hardware gate (`P0 #3`).
    func exportPqRecoveryKey(
        biometricAssertionSigner: ((_ canonicalTranscript: String) throws -> String)? = nil
    ) throws -> PqRecoveryKeyExportResult {
        let raw = try invokeCriticalBiometricGatedPqOperation(
            action: "pq_export_recovery_key",
            operationName: "sw_mobile_pq_export_recovery_key_json",
            biometricAssertionSigner: biometricAssertionSigner
        ) {
            try self.invokeStringOperation("sw_mobile_pq_export_recovery_key_json") { h in
                sw_mobile_pq_export_recovery_key_json(h)
            }
        }
        return try decode(
            PqRecoveryKeyExportResult.self,
            from: raw,
            operation: "sw_mobile_pq_export_recovery_key_json"
        )
    }

    /// Statelessly validate an offline `swpq1...` Bech32m recovery key checksum and return its fingerprint.
    static func verifyPqRecoveryKey(_ swpq1Key: String) throws -> RecoveryKeyVerificationModel {
        let raw = try invokeStatelessStringOperation("sw_mobile_pq_verify_recovery_key_json") {
            swpq1Key.withCString { cKey in
                sw_mobile_pq_verify_recovery_key_json(cKey)
            }
        }
        guard let data = raw.data(using: .utf8) else {
            throw SelfwareCoreError.decodingFailed(operation: "sw_mobile_pq_verify_recovery_key_json", detail: "UTF-8")
        }
        if let errObj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
           (errObj["ok"] as? Bool) == false
        {
            throw SelfwareCoreError.backendError((errObj["error"] as? String) ?? "Invalid swpq1 recovery key")
        }
        return try JSONDecoder().decode(PqVerifyRecoveryEnvelope.self, from: data).verification
    }

    /// Deterministically recover the sovereign FIPS 203/204 identity from an offline `swpq1...` key.
    func recoverPqIdentity(swpq1Key: String) throws -> PqDeviceIdentityPublicModel {
        let raw = try invokeStringOperation("sw_mobile_pq_recover_identity_json") { h in
            swpq1Key.withCString { cKey in
                sw_mobile_pq_recover_identity_json(h, cKey)
            }
        }
        try checkFfiError(raw)
        return try decode(
            PqRecoverEnvelope.self,
            from: raw,
            operation: "sw_mobile_pq_recover_identity_json"
        ).identity
    }

    /// Sign a challenge with NIST FIPS 204 `ML-DSA-65` (`3,309 B` signature).
    func signPqChallenge(message: String, context: String = "selfware-pq-challenge-v2") throws -> PqSignatureProofModel {
        let raw = try invokeStringOperation("sw_mobile_pq_sign_challenge_json") { h in
            message.withCString { cMsg in
                context.withCString { cCtx in
                    sw_mobile_pq_sign_challenge_json(h, cMsg, cCtx)
                }
            }
        }
        try checkFfiError(raw)
        return try decode(
            PqSignEnvelope.self,
            from: raw,
            operation: "sw_mobile_pq_sign_challenge_json"
        ).proof
    }

    /// Statelessly verify a NIST FIPS 204 `ML-DSA-65` signature (`0 B` cloud egress).
    static func verifyPqSignature(
        verifyingKeyHex: String,
        message: String,
        context: String = "selfware-pq-challenge-v2",
        signatureHex: String
    ) throws -> Bool {
        let raw = try invokeStatelessStringOperation("sw_mobile_pq_verify_signature_json") {
            verifyingKeyHex.withCString { cVk in
                message.withCString { cMsg in
                    context.withCString { cCtx in
                        signatureHex.withCString { cSig in
                            sw_mobile_pq_verify_signature_json(cVk, cMsg, cCtx, cSig)
                        }
                    }
                }
            }
        }
        guard let data = raw.data(using: .utf8) else {
            throw SelfwareCoreError.decodingFailed(operation: "sw_mobile_pq_verify_signature_json", detail: "UTF-8")
        }
        if let errObj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
           (errObj["ok"] as? Bool) == false
        {
            throw SelfwareCoreError.backendError((errObj["error"] as? String) ?? "PQ verification error")
        }
        return try JSONDecoder().decode(PqVerifySigEnvelope.self, from: data).valid
    }

    /// Seal a UTF-8 backup into a portable `SWMV` v2 (`ML-KEM-768` + `AES-256-GCM` + `ML-DSA-65`) envelope.
    func sealPqPortableBackup(plaintext: String, aadLabel: String = "vault-snapshot") throws -> PqPortableBackupEnvelopeModel {
        let raw = try invokeStringOperation("sw_mobile_pq_seal_backup_json") { h in
            plaintext.withCString { cPlain in
                aadLabel.withCString { cAad in
                    sw_mobile_pq_seal_backup_json(h, cPlain, cAad)
                }
            }
        }
        try checkFfiError(raw)
        return try decode(
            PqSealBackupEnvelope.self,
            from: raw,
            operation: "sw_mobile_pq_seal_backup_json"
        ).envelope
    }

    /// Verify and decrypt a portable `SWMV` v2 backup envelope using this device's active or recovered PQ identity.
    func openPqPortableBackup(_ envelope: PqPortableBackupEnvelopeModel) throws -> String {
        let encoded = try JSONEncoder().encode(envelope)
        guard let envJson = String(data: encoded, encoding: .utf8) else {
            throw SelfwareCoreError.backendError("Unable to encode PqPortableBackupEnvelopeModel")
        }
        let raw = try invokeStringOperation("sw_mobile_pq_open_backup_json") { h in
            envJson.withCString { cEnv in
                sw_mobile_pq_open_backup_json(h, cEnv)
            }
        }
        try checkFfiError(raw)
        return try decode(
            PqOpenBackupEnvelope.self,
            from: raw,
            operation: "sw_mobile_pq_open_backup_json"
        ).plaintext_utf8
    }

    /// 1-tap cryptographic shred of the local PQ identity root, Social Airlock, and optional Keychain slots.
    /// Executes the native `"__stage__"` -> `selfware-critical-intent:v1:...` P-256 ECDSA-SHA256 proof ->
    /// one-shot confirm -> `sw_mobile_pq_shred_identity_json` hardware gate when enrolled or signed (`P0 #3`).
    func shredPqIdentity(
        alsoDeletePlatformKeys: Bool = false,
        biometricAssertionSigner: ((_ canonicalTranscript: String) throws -> String)? = nil
    ) throws -> PqKeyShredReceiptModel {
        let raw = try invokeCriticalBiometricGatedPqOperation(
            action: "pq_shred_identity",
            operationName: "sw_mobile_pq_shred_identity_json",
            biometricAssertionSigner: biometricAssertionSigner
        ) {
            try self.invokeStringOperation("sw_mobile_pq_shred_identity_json") { h in
                sw_mobile_pq_shred_identity_json(h)
            }
        }
        let receipt = try decode(
            PqShredEnvelope.self,
            from: raw,
            operation: "sw_mobile_pq_shred_identity_json"
        ).receipt
        if alsoDeletePlatformKeys {
            _ = SocialAirlockKeychainTokenStore().deleteAllTokens()
        }
        return receipt
    }

    /// Split the device's 256-bit `R_pq` sovereign identity into `M`-of-`N` `swpqs1...` Bech32m
    /// `GF(256)` Shamir shares (`2 <= M <= N <= 7`, `0 B` cloud egress), executing the native
    /// `"__stage__"` -> `selfware-critical-intent:v1:...` P-256 proof -> confirm hardware gate (`P0 #3`).
    func splitPqShamirShares(
        thresholdM: UInt8,
        totalN: UInt8,
        biometricAssertionSigner: ((_ canonicalTranscript: String) throws -> String)? = nil
    ) throws -> ShamirRecoveryKitModel {
        let raw = try splitPqShamirSharesJson(
            thresholdM: thresholdM,
            totalN: totalN,
            biometricAssertionSigner: biometricAssertionSigner
        )
        let envelope = try decode(
            PqSplitShamirEnvelope.self,
            from: raw,
            operation: "sw_mobile_pq_split_shamir_json"
        )
        return ShamirRecoveryKitModel(
            thresholdM: envelope.kit.thresholdM,
            totalN: envelope.kit.totalN,
            recoveryFingerprintHex: envelope.kit.recoveryFingerprintHex,
            sharesBech32m: envelope.kit.sharesBech32m,
            cloudEgressBytes: envelope.cloud_egress_bytes ?? envelope.kit.cloudEgressBytes
        )
    }

    /// Alias for `splitPqShamirShares(thresholdM:totalN:biometricAssertionSigner:)` (`P0 #3`).
    func splitPqRecoveryShamir(
        thresholdM: UInt8,
        totalN: UInt8,
        biometricAssertionSigner: ((_ canonicalTranscript: String) throws -> String)? = nil
    ) throws -> ShamirRecoveryKitModel {
        try splitPqShamirShares(
            thresholdM: thresholdM,
            totalN: totalN,
            biometricAssertionSigner: biometricAssertionSigner
        )
    }

    /// Statelessly decode non-secret metadata (`version`, `thresholdM`, `totalN`, `shareIndex`,
    /// `rootFpPrefixHex`) from a `swpqs1...` Bech32m share (`0 B` cloud egress).
    static func decodePqShamirShare(_ share: String) throws -> ShamirShareMetadataModel {
        let raw = try decodePqShamirShareJson(share)
        guard let data = raw.data(using: .utf8) else {
            throw SelfwareCoreError.decodingFailed(operation: "sw_mobile_pq_decode_shamir_share_json", detail: "UTF-8")
        }
        if let errObj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
           (errObj["ok"] as? Bool) == false
        {
            throw SelfwareCoreError.backendError((errObj["error"] as? String) ?? "Invalid swpqs1 Shamir share")
        }
        return try JSONDecoder().decode(PqDecodeShamirShareEnvelope.self, from: data).share
    }

    /// Reconstruct the device's sovereign NIST FIPS 203/204 Post-Quantum identity from `>= M` valid
    /// `swpqs1...` Shamir shares and optionally seal it into the encrypted vault (`0 B` cloud egress).
    func reconstructPqFromShamirShares(
        _ shares: [String],
        persistToVault: Bool = true
    ) throws -> PqDeviceIdentityPublicModel {
        let encoded = try JSONEncoder().encode(shares)
        guard let sharesJson = String(data: encoded, encoding: .utf8) else {
            throw SelfwareCoreError.backendError("Unable to encode Shamir shares array")
        }
        let raw = try reconstructPqFromShamirSharesJson(
            sharesJsonArray: sharesJson,
            persistToVault: persistToVault
        )
        return try decode(
            PqReconstructShamirEnvelope.self,
            from: raw,
            operation: "sw_mobile_pq_reconstruct_shamir_json"
        ).identity
    }

    /// Validate a single-use hardware `BiometricApprovalProofModel` against a pending critical
    /// biometric intent nonce (`0 B` cloud egress, fail-closed on expiry/replay/mismatch).
    func confirmBiometricIntent(
        nonce: String,
        selectedOption: String? = nil,
        proof: BiometricApprovalProofModel
    ) throws -> BiometricIntentConfirmationResult {
        let encoded = try JSONEncoder().encode(proof)
        guard let proofJson = String(data: encoded, encoding: .utf8) else {
            throw SelfwareCoreError.backendError("Unable to encode BiometricApprovalProofModel")
        }
        let raw = try confirmBiometricIntentJson(
            nonce: nonce,
            selectedOption: selectedOption,
            proofJson: proofJson
        )
        return try decode(
            BiometricIntentConfirmationResult.self,
            from: raw,
            operation: "sw_mobile_confirm_biometric_intent_json"
        )
    }

    // MARK: - P0 #3: Native Critical-Intent Challenge -> P-256 ECDSA-SHA256 Proof -> One-Shot Confirm Gate

    internal func invokeCriticalBiometricGatedPqOperation(
        action: String,
        operationName: String,
        biometricAssertionSigner: ((_ canonicalTranscript: String) throws -> String)?,
        executeFfi: () throws -> String
    ) throws -> String {
        if let explicitSigner = biometricAssertionSigner {
            try stageSignAndConfirmCriticalBiometricIntent(
                action: action,
                preStagedEnvelope: nil,
                signer: explicitSigner
            )
            let raw = try executeFfi()
            try throwTypedBiometricGateOrBackendError(raw: raw, action: action)
            return raw
        }

        if let registeredSigner = self.registeredBiometricTranscriptSigner {
            try stageSignAndConfirmCriticalBiometricIntent(
                action: action,
                preStagedEnvelope: nil,
                signer: { tx in try registeredSigner(tx) }
            )
            let raw = try executeFfi()
            try throwTypedBiometricGateOrBackendError(raw: raw, action: action)
            return raw
        }

        let firstRaw = try executeFfi()
        if let firstData = firstRaw.data(using: .utf8),
           let firstObj = (try? JSONSerialization.jsonObject(with: firstData)) as? [String: Any],
           (firstObj["ok"] as? Bool) == false
        {
            let errCode = ((firstObj["error"] as? String) ?? (firstObj["error_code"] as? String) ?? "")
                .trimmingCharacters(in: .whitespacesAndNewlines)
            if errCode == "hardware_biometric_assertion_required" {
                let rawDetail = ((firstObj["detail"] as? String) ?? "")
                    .trimmingCharacters(in: .whitespacesAndNewlines)
                if let keyManager = self.enrolledBiometricKeyManager {
                    do {
                        try stageSignAndConfirmCriticalBiometricIntent(
                            action: action,
                            preStagedEnvelope: firstObj,
                            signer: { tx in try keyManager.signCriticalIntentTranscript(tx) }
                        )
                    } catch let coreErr as SelfwareCoreError {
                        if case .hardwareBiometricAssertionRequired = coreErr {
                            throw coreErr
                        }
                        throw SelfwareCoreError.hardwareBiometricAssertionRequired(
                            action: action,
                            detail: "Hardware biometric P-256 authorization failed: \(coreErr.localizedDescription)"
                        )
                    } catch {
                        throw SelfwareCoreError.hardwareBiometricAssertionRequired(
                            action: action,
                            detail: "Hardware biometric P-256 authorization failed: \(error.localizedDescription)"
                        )
                    }
                    let secondRaw = try executeFfi()
                    try throwTypedBiometricGateOrBackendError(raw: secondRaw, action: action)
                    return secondRaw
                }
                let fallbackDetail = rawDetail.isEmpty
                    ? "Hardware biometric P-256 authorization is required before '\(action)' (\(operationName))."
                    : rawDetail
                throw SelfwareCoreError.hardwareBiometricAssertionRequired(
                    action: action,
                    detail: fallbackDetail
                )
            }
        }

        try throwTypedBiometricGateOrBackendError(raw: firstRaw, action: action)
        return firstRaw
    }

    private func stageSignAndConfirmCriticalBiometricIntent(
        action: String,
        preStagedEnvelope: [String: Any]?,
        signer: (_ canonicalTranscript: String) throws -> String
    ) throws {
        let stageObj: [String: Any]
        if let preStagedEnvelope,
           Self.extractCriticalStagedFields(from: preStagedEnvelope, fallbackAction: action) != nil
        {
            stageObj = preStagedEnvelope
        } else {
            let stageRaw = try invokeStringOperation("sw_mobile_confirm_biometric_intent_json") { h in
                "__stage__".withCString { stagePtr in
                    action.withCString { optPtr in
                        "{}".withCString { proofPtr in
                            sw_mobile_confirm_biometric_intent_json(h, stagePtr, optPtr, proofPtr)
                        }
                    }
                }
            }
            try throwTypedBiometricGateOrBackendError(raw: stageRaw, action: action)
            guard let stageData = stageRaw.data(using: .utf8),
                  let parsed = (try? JSONSerialization.jsonObject(with: stageData)) as? [String: Any]
            else {
                throw SelfwareCoreError.decodingFailed(
                    operation: "sw_mobile_confirm_biometric_intent_json",
                    detail: "Failed decoding __stage__ response JSON"
                )
            }
            stageObj = parsed
        }

        guard let staged = Self.extractCriticalStagedFields(from: stageObj, fallbackAction: action) else {
            throw SelfwareCoreError.decodingFailed(
                operation: "sw_mobile_confirm_biometric_intent_json",
                detail: "Staged critical biometric intent missing intent_id / challenge_nonce / intent_sha256"
            )
        }

        let nowMs = UInt64(Date().timeIntervalSince1970 * 1000)
        let timestampMs = max(nowMs, staged.createdAtMs)
        let canonicalTranscript = MeshProtocolSchemas.buildCriticalIntentBiometricTranscript(
            intentId: staged.intentId,
            action: staged.action,
            challengeNonce: staged.challengeNonce,
            timestampMs: timestampMs
        )
        let signatureHexOrB64 = try signer(canonicalTranscript).trimmingCharacters(in: .whitespacesAndNewlines)
        guard !signatureHexOrB64.isEmpty else {
            throw SelfwareCoreError.biometricSignatureFailed(
                "Hardware biometric P-256 signer returned an empty signature for '\(staged.action)'."
            )
        }

        let proofObj: [String: Any] = [
            "intent_id": staged.intentId,
            "action": staged.action,
            "challenge_nonce": staged.challengeNonce,
            "intent_sha256": staged.intentSha256,
            "timestamp_ms": NSNumber(value: timestampMs),
            "verified_at_ms": NSNumber(value: timestampMs),
            "verified_at_unix": NSNumber(value: timestampMs / 1000),
            "hsm_posture": "secure_enclave",
            "biometric_assertion_sig_hex": signatureHexOrB64,
            "biometric_p256_sig_der_hex": signatureHexOrB64,
            "attestation_payload": signatureHexOrB64,
        ]
        let proofData = try JSONSerialization.data(withJSONObject: proofObj, options: [])
        guard let proofJson = String(data: proofData, encoding: .utf8) else {
            throw SelfwareCoreError.decodingFailed(
                operation: "sw_mobile_confirm_biometric_intent_json",
                detail: "Failed encoding P-256 critical-intent proof JSON"
            )
        }

        let confirmRaw = try invokeStringOperation("sw_mobile_confirm_biometric_intent_json") { h in
            staged.confirmationNonce.withCString { noncePtr in
                staged.action.withCString { optPtr in
                    proofJson.withCString { proofPtr in
                        sw_mobile_confirm_biometric_intent_json(h, noncePtr, optPtr, proofPtr)
                    }
                }
            }
        }
        try throwTypedBiometricGateOrBackendError(raw: confirmRaw, action: staged.action)
        guard let confirmData = confirmRaw.data(using: .utf8),
              let confirmObj = (try? JSONSerialization.jsonObject(with: confirmData)) as? [String: Any],
              (confirmObj["ok"] as? Bool) == true,
              (confirmObj["approved"] as? Bool) == true
        else {
            throw SelfwareCoreError.hardwareBiometricAssertionRequired(
                action: staged.action,
                detail: "sw_mobile_confirm_biometric_intent_json did not return approved == true."
            )
        }
    }

    private static func extractCriticalStagedFields(
        from root: [String: Any],
        fallbackAction: String
    ) -> (intentId: String, action: String, challengeNonce: String, confirmationNonce: String, intentSha256: String, createdAtMs: UInt64)? {
        let nested = root["staged_intent"] as? [String: Any]
        let intentId = ((root["intent_id"] as? String) ?? (nested?["intent_id"] as? String) ?? "")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        let action = ((root["action"] as? String) ?? (nested?["action"] as? String) ?? fallbackAction)
            .trimmingCharacters(in: .whitespacesAndNewlines)
        let challengeNonce = ((root["challenge_nonce"] as? String) ?? (nested?["challenge_nonce"] as? String) ?? "")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        let confirmationNonce = ((root["confirmation_nonce"] as? String) ?? (nested?["confirmation_nonce"] as? String) ?? challengeNonce)
            .trimmingCharacters(in: .whitespacesAndNewlines)
        let intentSha256 = ((root["intent_sha256"] as? String) ?? (nested?["intent_sha256"] as? String) ?? "")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        let createdAtMs: UInt64 = {
            if let num = (nested?["created_at_ms"] as? NSNumber) ?? (root["created_at_ms"] as? NSNumber) {
                return num.uint64Value
            }
            return 0
        }()
        guard !intentId.isEmpty, !action.isEmpty, !challengeNonce.isEmpty, !confirmationNonce.isEmpty, !intentSha256.isEmpty else {
            return nil
        }
        return (intentId, action, challengeNonce, confirmationNonce, intentSha256, createdAtMs)
    }

    private func throwTypedBiometricGateOrBackendError(raw: String, action: String) throws {
        if let data = raw.data(using: .utf8),
           let obj = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
           (obj["ok"] as? Bool) == false
        {
            let errStr = ((obj["error"] as? String) ?? (obj["error_code"] as? String) ?? "")
                .trimmingCharacters(in: .whitespacesAndNewlines)
            let detailStr = ((obj["detail"] as? String) ?? "")
                .trimmingCharacters(in: .whitespacesAndNewlines)
            if errStr.contains("hardware_biometric_assertion_required")
                || detailStr.contains("hardware_biometric_assertion_required")
            {
                let resolvedDetail = detailStr.isEmpty ? errStr : detailStr
                throw SelfwareCoreError.hardwareBiometricAssertionRequired(
                    action: action,
                    detail: resolvedDetail
                )
            }
        }
        try checkFfiError(raw)
    }
}
