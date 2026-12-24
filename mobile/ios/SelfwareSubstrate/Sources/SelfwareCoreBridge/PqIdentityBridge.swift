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
    public let egress_cloud_bytes: UInt64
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

    /// Deletes platform PQ, Secure Enclave biometric, and Social Airlock Keychain items (preserving the vault master key).
    /// Returns `nil` when all items are deleted or already absent, or the failing `OSStatus` when deletion fails.
    func deletePlatformPqAndSocialHardwareKeys() -> OSStatus? {
        let socialOk = SocialAirlockKeychainTokenStore(secOps: secOps).deleteAllTokens()
        var allowedStatuses: Set<OSStatus> = [errSecSuccess, errSecItemNotFound]
        #if os(macOS) || targetEnvironment(simulator)
        allowedStatuses.insert(errSecMissingEntitlement)
        allowedStatuses.insert(errSecNotAvailable)
        allowedStatuses.insert(errSecInteractionNotAllowed)
        allowedStatuses.insert(OSStatus(-25244)) // errSecInvalidOwnerEdit
        #if os(macOS)
        allowedStatuses.insert(errSecNoSuchKeychain)
        #endif
        #endif

        var failingStatus: OSStatus? = nil

        SharedAppAttestEnrollmentCoordinator.shared.clearInMemoryCache()
        let genericServices = [
            "design.selfware.substrate.pq.kem",
            "design.selfware.substrate.pq.dsa",
            "design.selfware.substrate.pq.root",
            "design.selfware.substrate.biometric.sep.v1",
            KeychainAppAttestKeyRecordStore.canonicalService,
            "design.selfware.substrate.mesh.app-attest-single-key.v1",
        ]
        for svc in genericServices {
            let q: [String: Any] = [
                kSecClass as String: kSecClassGenericPassword,
                kSecAttrService as String: svc,
                kSecAttrSynchronizable as String: kSecAttrSynchronizableAny,
            ]
            let status = secOps.delete(q as CFDictionary)
            if !allowedStatuses.contains(status), failingStatus == nil {
                failingStatus = status
            }
        }
        let sepKeyTags: [String] = [
            "design.selfware.substrate.biometric.sep.v1.biometric_approval_p256",
            "\(service).\(account).sep",
        ]
        for tag in sepKeyTags {
            if let tagData = tag.data(using: String.Encoding.utf8) {
                let keyQuery: [String: Any] = [
                    kSecClass as String: kSecClassKey,
                    kSecAttrApplicationTag as String: tagData,
                ]
                let keyStatus = secOps.delete(keyQuery as CFDictionary)
                if !allowedStatuses.contains(keyStatus), failingStatus == nil {
                    failingStatus = keyStatus
                }
            }
        }
        if !socialOk, failingStatus == nil {
            failingStatus = errSecInternalError
        }
        return failingStatus
    }

    /// 1-tap Delete All Hardware Keys on Apple platforms: removes vault master key, PQ Keychain
    /// slots, Social Airlock BYO token slot, and any simulator/macOS fallback key file.
    @discardableResult
    func deleteAllHardwareKeys(fallbackFileURL: URL? = nil) -> Bool {
        let primaryOk = (try? deleteKey(fallbackFileURL: fallbackFileURL)) != nil
        let platformFailure = deletePlatformPqAndSocialHardwareKeys()
        let fallbackRemoved = fallbackFileURL.map { !FileManager.default.fileExists(atPath: $0.path) } ?? true
        return primaryOk && (platformFailure == nil) && fallbackRemoved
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
        try checkFfiError(raw, operation: "sw_mobile_pq_identity_get_or_create_json")
        return try decode(
            PqIdentityGetOrCreateResult.self,
            from: raw,
            operation: "sw_mobile_pq_identity_get_or_create_json"
        )
    }

    /// Export the offline user-held BIP-350 Bech32m recovery key (`swpq1...`, `0 B` cloud escrow).
    /// Executes the full `challenge -> P-256 sign -> confirm -> export` ceremony (`P0 #3`),
    /// failing closed with `SelfwareCoreError.biometricProofRequired` when no valid signer is available.
    func exportPqRecoveryKey(
        biometricProofSigner: BiometricProofSigner? = nil
    ) throws -> PqRecoveryKeyExportResult {
        let raw = try executeBiometricGatedConfirmAndRetry(
            operation: "sw_mobile_pq_export_recovery_key_json",
            defaultIntentKind: "pq_export_recovery_key",
            signerOverride: biometricProofSigner
        ) {
            try invokeStringOperation("sw_mobile_pq_export_recovery_key_json") { h in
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
        try SelfwareSubstrateClient.mapFfiErrorIfPresent(raw, operation: "sw_mobile_pq_verify_recovery_key_json")
        return try JSONDecoder().decode(PqVerifyRecoveryEnvelope.self, from: data).verification
    }

    /// Deterministically recover the sovereign FIPS 203/204 identity from an offline `swpq1...` key (`P0 #3`).
    /// Executes `challenge -> P-256 sign -> inline biometric_proof` recovery, failing closed with `.biometricProofRequired` when unsigned.
    func recoverPqIdentity(
        swpq1Key: String,
        biometricProofSigner: BiometricProofSigner? = nil
    ) throws -> PqDeviceIdentityPublicModel {
        let firstRaw = try invokeStringOperation("sw_mobile_pq_recover_identity_json") { h in
            swpq1Key.withCString { cKey in
                sw_mobile_pq_recover_identity_json(h, cKey)
            }
        }
        let finalRaw: String
        if let challenge = Self.extractBiometricChallengeIfRequired(from: firstRaw) {
            guard let signer = biometricProofSigner ?? self.biometricProofSigner else {
                throw SelfwareCoreError.biometricProofRequired
            }
            let nowMs = UInt64(Date().timeIntervalSince1970 * 1000)
            let resolvedKind = challenge.intentKind.isEmpty ? "pq_recover_identity" : challenge.intentKind
            let proofPayload = try signer(resolvedKind, challenge.challengeNonce, challenge.payloadSha256, nowMs)
            let proofData = try JSONEncoder().encode(proofPayload)
            guard let proofObj = try? JSONSerialization.jsonObject(with: proofData) else {
                throw SelfwareCoreError.decodingFailed(
                    operation: "sw_mobile_pq_recover_identity_json",
                    detail: "Unable to encode BiometricIntentProofPayload"
                )
            }
            let inlineObj: [String: Any] = [
                "swpq_key": swpq1Key,
                "biometric_proof": proofObj,
            ]
            let inlineData = try JSONSerialization.data(withJSONObject: inlineObj, options: [])
            guard let inlineJson = String(data: inlineData, encoding: .utf8) else {
                throw SelfwareCoreError.decodingFailed(
                    operation: "sw_mobile_pq_recover_identity_json",
                    detail: "UTF-8 serialization failed"
                )
            }
            finalRaw = try invokeStringOperation("sw_mobile_pq_recover_identity_json") { h in
                inlineJson.withCString { cInline in
                    sw_mobile_pq_recover_identity_json(h, cInline)
                }
            }
            try checkFfiError(finalRaw, operation: "sw_mobile_pq_recover_identity_json")
        } else {
            try checkFfiError(firstRaw, operation: "sw_mobile_pq_recover_identity_json")
            finalRaw = firstRaw
        }
        return try decode(
            PqRecoverEnvelope.self,
            from: finalRaw,
            operation: "sw_mobile_pq_recover_identity_json"
        ).identity
    }

    private static func requireNonEmptyBiometricReceipt(in json: String, operation: String) throws {
        guard let data = json.data(using: .utf8),
              let obj = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
        else {
            throw SelfwareCoreError.decodingFailed(operation: operation, detail: "Invalid UTF-8 JSON response")
        }
        if let receiptDict = obj["biometric_receipt"] as? [String: Any], !receiptDict.isEmpty {
            return
        }
        if let receiptStr = obj["biometric_receipt"] as? String,
           !receiptStr.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        {
            return
        }
        throw SelfwareCoreError.biometricProofRequired
    }

    /// Sign a challenge with NIST FIPS 204 `ML-DSA-65` (`3,309 B` signature).
    /// Enforces mandatory 2-step `challenge -> biometricProofSigner -> confirmBiometricIntentJson -> retry` ceremony
    /// and requires a non-empty `biometric_receipt` in the response (`Crit-2`).
    func signPqChallenge(
        message: String,
        context: String = "selfware-pq-challenge-v2",
        biometricProofSigner: BiometricProofSigner? = nil
    ) throws -> PqSignatureProofModel {
        let raw = try executeBiometricGatedConfirmAndRetry(
            operation: "sw_mobile_pq_sign_challenge_json",
            defaultIntentKind: "pq_sign_challenge",
            signerOverride: biometricProofSigner
        ) {
            try invokeStringOperation("sw_mobile_pq_sign_challenge_json") { h in
                message.withCString { cMsg in
                    context.withCString { cCtx in
                        sw_mobile_pq_sign_challenge_json(h, cMsg, cCtx)
                    }
                }
            }
        }
        try Self.requireNonEmptyBiometricReceipt(in: raw, operation: "sw_mobile_pq_sign_challenge_json")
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
        try SelfwareSubstrateClient.mapFfiErrorIfPresent(raw, operation: "sw_mobile_pq_verify_signature_json")
        return try JSONDecoder().decode(PqVerifySigEnvelope.self, from: data).valid
    }

    /// Seal a UTF-8 backup into a portable `SWMV` v2 (`ML-KEM-768` + `AES-256-GCM` + `ML-DSA-65`) envelope.
    /// Enforces mandatory 2-step biometric authorization (even with plain/default AAD) and requires a non-empty `biometric_receipt` (`Crit-2`).
    func sealPqPortableBackup(
        plaintext: String,
        aadLabel: String = "vault-snapshot",
        biometricProofSigner: BiometricProofSigner? = nil
    ) throws -> PqPortableBackupEnvelopeModel {
        let raw = try executeBiometricGatedConfirmAndRetry(
            operation: "sw_mobile_pq_seal_backup_json",
            defaultIntentKind: "pq_seal_backup",
            signerOverride: biometricProofSigner
        ) {
            try invokeStringOperation("sw_mobile_pq_seal_backup_json") { h in
                plaintext.withCString { cPlain in
                    aadLabel.withCString { cAad in
                        sw_mobile_pq_seal_backup_json(h, cPlain, cAad)
                    }
                }
            }
        }
        try Self.requireNonEmptyBiometricReceipt(in: raw, operation: "sw_mobile_pq_seal_backup_json")
        return try decode(
            PqSealBackupEnvelope.self,
            from: raw,
            operation: "sw_mobile_pq_seal_backup_json"
        ).envelope
    }

    /// Verify and decrypt a portable `SWMV` v2 backup envelope using this device's active or recovered PQ identity.
    /// Enforces mandatory 2-step biometric authorization and requires a non-empty `biometric_receipt` (`Crit-2`).
    func openPqPortableBackup(
        _ envelope: PqPortableBackupEnvelopeModel,
        biometricProofSigner: BiometricProofSigner? = nil
    ) throws -> String {
        let encoded = try JSONEncoder().encode(envelope)
        guard let envJson = String(data: encoded, encoding: .utf8) else {
            throw SelfwareCoreError.backendError("Unable to encode PqPortableBackupEnvelopeModel")
        }
        let raw = try executeBiometricGatedConfirmAndRetry(
            operation: "sw_mobile_pq_open_backup_json",
            defaultIntentKind: "pq_open_backup",
            signerOverride: biometricProofSigner
        ) {
            try invokeStringOperation("sw_mobile_pq_open_backup_json") { h in
                envJson.withCString { cEnv in
                    sw_mobile_pq_open_backup_json(h, cEnv)
                }
            }
        }
        try Self.requireNonEmptyBiometricReceipt(in: raw, operation: "sw_mobile_pq_open_backup_json")
        return try decode(
            PqOpenBackupEnvelope.self,
            from: raw,
            operation: "sw_mobile_pq_open_backup_json"
        ).plaintext_utf8
    }

    /// 1-tap cryptographic shred of the local PQ identity root, Social Airlock, and optional Keychain slots (`P0 #3` / `Imp-5`).
    /// Executes `challenge -> P-256 sign -> confirm -> shred`, failing closed with `.biometricProofRequired` when unsigned
    /// and failing closed with `.keychainFailure` if `alsoDeletePlatformKeys == true` and any platform key deletion fails.
    func shredPqIdentity(
        alsoDeletePlatformKeys: Bool = false,
        biometricProofSigner: BiometricProofSigner? = nil
    ) throws -> PqKeyShredReceiptModel {
        let raw = try executeBiometricGatedConfirmAndRetry(
            operation: "sw_mobile_pq_shred_identity_json",
            defaultIntentKind: "pq_shred_identity",
            signerOverride: biometricProofSigner
        ) {
            try invokeStringOperation("sw_mobile_pq_shred_identity_json") { h in
                sw_mobile_pq_shred_identity_json(h)
            }
        }
        let receipt = try decode(
            PqShredEnvelope.self,
            from: raw,
            operation: "sw_mobile_pq_shred_identity_json"
        ).receipt
        if alsoDeletePlatformKeys {
            if let failingStatus = keychain.deletePlatformPqAndSocialHardwareKeys() {
                throw SelfwareCoreError.keychainFailure(failingStatus)
            }
        }
        return receipt
    }

    /// Split the device's 256-bit `R_pq` sovereign identity into `M`-of-`N` `swpqs1...` Bech32m
    /// `GF(256)` Shamir shares (`2 <= M <= N <= 7`, `0 B` cloud egress, `P0 #3`).
    func splitPqShamirShares(
        thresholdM: UInt8,
        totalN: UInt8,
        biometricProofSigner: BiometricProofSigner? = nil
    ) throws -> ShamirRecoveryKitModel {
        let raw = try splitPqShamirSharesJson(
            thresholdM: thresholdM,
            totalN: totalN,
            biometricProofSigner: biometricProofSigner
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

    /// Statelessly decode non-secret metadata (`version`, `thresholdM`, `totalN`, `shareIndex`,
    /// `rootFpPrefixHex`) from a `swpqs1...` Bech32m share (`0 B` cloud egress).
    static func decodePqShamirShare(_ share: String) throws -> ShamirShareMetadataModel {
        let raw = try decodePqShamirShareJson(share)
        guard let data = raw.data(using: .utf8) else {
            throw SelfwareCoreError.decodingFailed(operation: "sw_mobile_pq_decode_shamir_share_json", detail: "UTF-8")
        }
        try SelfwareSubstrateClient.mapFfiErrorIfPresent(raw, operation: "sw_mobile_pq_decode_shamir_share_json")
        return try JSONDecoder().decode(PqDecodeShamirShareEnvelope.self, from: data).share
    }

    /// Reconstruct the device's sovereign NIST FIPS 203/204 Post-Quantum identity from `>= M` valid
    /// `swpqs1...` Shamir shares and optionally seal it into the encrypted vault (`0 B` cloud egress, `P0 #3`).
    func reconstructPqFromShamirShares(
        _ shares: [String],
        persistToVault: Bool = true,
        biometricProofSigner: BiometricProofSigner? = nil
    ) throws -> PqDeviceIdentityPublicModel {
        let encoded = try JSONEncoder().encode(shares)
        guard let sharesJson = String(data: encoded, encoding: .utf8) else {
            throw SelfwareCoreError.backendError("Unable to encode Shamir shares array")
        }
        let raw = try reconstructPqFromShamirSharesJson(
            sharesJsonArray: sharesJson,
            persistToVault: persistToVault,
            biometricProofSigner: biometricProofSigner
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
}
