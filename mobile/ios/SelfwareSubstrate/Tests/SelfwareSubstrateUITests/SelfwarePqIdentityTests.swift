import CryptoKit
import Foundation
import Security
@testable import SelfwareCoreBridge
import XCTest

final class SelfwarePqIdentityTests: XCTestCase {
    private func makeIsolatedClient(label: String) throws -> (SelfwareSubstrateClient, URL, SelfwareKeychainVaultKey) {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("selfware-pq-\(label)-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.test.pq.\(UUID().uuidString)",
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

    func testFips203MlKem768AndFips204MlDsa65LifecycleRecoveryAndTamperRejection() throws {
        let (clientA, dirA, kcA) = try makeIsolatedClient(label: "devA")
        let (clientB, dirB, kcB) = try makeIsolatedClient(label: "devB")
        defer {
            _ = kcA.deleteAllHardwareKeys()
            _ = kcB.deleteAllHardwareKeys()
            try? FileManager.default.removeItem(at: dirA)
            try? FileManager.default.removeItem(at: dirB)
        }

        // 1. Hardware root posture honesty (no false SEP claims on simulator/macOS).
        let posture = SelfwareKeychainVaultKey.probeHardwareRootPosture()
        XCTAssertTrue(posture.pqAlgorithmSuite.contains("ML-KEM-768"))
        XCTAssertTrue(posture.pqAlgorithmSuite.contains("ML-DSA-65"))

        // 2. Provision device-unique identities on A and B with exact FIPS 203/204 key sizes.
        let idA1 = try clientA.getOrCreatePqIdentity()
        XCTAssertTrue(idA1.created)
        XCTAssertEqual(idA1.identity.kem_algorithm, "ML-KEM-768")
        XCTAssertEqual(idA1.identity.sig_algorithm, "ML-DSA-65")
        XCTAssertEqual(idA1.identity.kem_public_key_bytes, 1184)
        XCTAssertEqual(idA1.identity.dsa_public_key_bytes, 1952)
        XCTAssertEqual(idA1.identity.cloud_bytes_sent, 0)

        // Reloading returns identical persisted identity (created == false).
        let idA2 = try clientA.getOrCreatePqIdentity()
        XCTAssertFalse(idA2.created)
        XCTAssertEqual(idA2.identity, idA1.identity)

        // Device B generates a distinct random identity (proving zero hardcoded keys).
        let idB = try clientB.getOrCreatePqIdentity()
        XCTAssertNotEqual(idA1.identity.kem_public_key_sha256, idB.identity.kem_public_key_sha256)
        XCTAssertNotEqual(idA1.identity.dsa_public_key_sha256, idB.identity.dsa_public_key_sha256)

        // 3. Fresh production-posture client defaults to `biometricProofSigner == nil` and refuses unauthenticated PQ ops fail-closed!
        XCTAssertNil(clientA.biometricProofSigner)
        XCTAssertNil(clientB.biometricProofSigner)
        let msg = "selfware-pq-attestation-challenge-2026"
        XCTAssertThrowsError(try clientA.signPqChallenge(message: msg, context: "selfware-ios-test")) { err in
            XCTAssertEqual(err as? SelfwareCoreError, .biometricProofRequired)
        }
        XCTAssertThrowsError(try clientA.exportPqRecoveryKey()) { err in
            XCTAssertEqual(err as? SelfwareCoreError, .biometricProofRequired)
        }
        XCTAssertThrowsError(try clientA.sealPqPortableBackup(plaintext: "unauth")) { err in
            XCTAssertEqual(err as? SelfwareCoreError, .biometricProofRequired)
        }
        XCTAssertFalse(FileManager.default.fileExists(atPath: dirA.appendingPathComponent("trusted_attestation_roots.enc").path))
        XCTAssertFalse(FileManager.default.fileExists(atPath: dirA.appendingPathComponent("mesh_biometric.enc").path))

        // Explicitly enroll `#if DEBUG` test signers for 2-step biometric confirmation + `biometric_receipt` verification.
        _ = try clientA.enrollBiometricP256Key()

        // ML-DSA-65 challenge signing, verification, and negative tamper rejection.
        let proof = try clientA.signPqChallenge(message: msg, context: "selfware-ios-test")
        XCTAssertEqual(proof.algorithm, "ML-DSA-65")
        XCTAssertEqual(proof.signature_bytes, 3309)

        XCTAssertTrue(
            try SelfwareSubstrateClient.verifyPqSignature(
                verifyingKeyHex: proof.verifying_key_hex,
                message: msg,
                context: "selfware-ios-test",
                signatureHex: proof.signature_hex
            )
        )
        XCTAssertFalse(
            try SelfwareSubstrateClient.verifyPqSignature(
                verifyingKeyHex: proof.verifying_key_hex,
                message: "tampered-message",
                context: "selfware-ios-test",
                signatureHex: proof.signature_hex
            )
        )
        XCTAssertFalse(
            try SelfwareSubstrateClient.verifyPqSignature(
                verifyingKeyHex: proof.verifying_key_hex,
                message: msg,
                context: "wrong-context",
                signatureHex: proof.signature_hex
            )
        )

        // 4. Export offline swpq1... Bech32m key, verify checksum, reject typo.
        let exported = try clientA.exportPqRecoveryKey()
        XCTAssertTrue(exported.recovery_key_swpq1.hasPrefix("swpq1"))
        XCTAssertEqual(exported.egress_cloud_bytes, 0)

        let verified = try SelfwareSubstrateClient.verifyPqRecoveryKey(exported.recovery_key_swpq1)
        XCTAssertTrue(verified.valid)
        XCTAssertEqual(verified.recovery_fingerprint_hex, idA1.identity.recovery_fingerprint_hex)

        let badKey = String(exported.recovery_key_swpq1.dropLast()) + (exported.recovery_key_swpq1.last == "q" ? "p" : "q")
        XCTAssertThrowsError(try SelfwareSubstrateClient.verifyPqRecoveryKey(badKey))

        // 5. Seal portable SWMV v2 backup on Device A -> recover identity on Device B -> open!
        let secretNote = "{\"timeline\":\"sovereign-health-record\",\"cloud_bytes\":0}"
        let envelope = try clientA.sealPqPortableBackup(plaintext: secretNote, aadLabel: "ios-backup-test")
        XCTAssertEqual(envelope.magic, "SWMV")
        XCTAssertEqual(envelope.version, 2)
        XCTAssertEqual(envelope.cloud_bytes_sent, 0)

        // Unauthenticated Device B (`biometricProofSigner == nil`) fails closed with `.biometricProofRequired` on openPqPortableBackup!
        XCTAssertThrowsError(try clientB.openPqPortableBackup(envelope)) { err in
            XCTAssertEqual(err as? SelfwareCoreError, .biometricProofRequired)
        }

        // Enroll `#if DEBUG` biometric signer on Device B: before PQ identity recovery, Device B still cannot open Device A's backup.
        _ = try clientB.enrollBiometricP256Key()
        XCTAssertThrowsError(try clientB.openPqPortableBackup(envelope))

        // After deterministic offline recovery with swpq1..., Device B matches A and decrypts backup!
        let recoveredOnB = try clientB.recoverPqIdentity(swpq1Key: exported.recovery_key_swpq1)
        XCTAssertEqual(recoveredOnB, idA1.identity)
        let decrypted = try clientB.openPqPortableBackup(envelope)
        XCTAssertEqual(decrypted, secretNote)

        // Tampered envelope ciphertext fails ML-DSA-65 signature check!
        var tamperedHex = envelope.ciphertext_hex
        let firstChar = tamperedHex.removeFirst()
        tamperedHex.insert(firstChar == "0" ? "f" : "0", at: tamperedHex.startIndex)
        let tamperedEnv = PqPortableBackupEnvelopeModel(
            magic: envelope.magic,
            version: envelope.version,
            kem_algorithm: envelope.kem_algorithm,
            sig_algorithm: envelope.sig_algorithm,
            aead_algorithm: envelope.aead_algorithm,
            aad_label: envelope.aad_label,
            recipient_kem_sha256: envelope.recipient_kem_sha256,
            kem_ciphertext_hex: envelope.kem_ciphertext_hex,
            nonce_hex: envelope.nonce_hex,
            ciphertext_hex: tamperedHex,
            signer_verifying_key_hex: envelope.signer_verifying_key_hex,
            signature_hex: envelope.signature_hex,
            cloud_bytes_sent: 0
        )
        XCTAssertThrowsError(try clientB.openPqPortableBackup(tamperedEnv))

        // 6. 1-tap Shred removes sealed root; subsequent getOrCreate generates brand-new identity.
        let shred = try clientA.shredPqIdentity(alsoDeletePlatformKeys: true)
        XCTAssertTrue(shred.ok)
        XCTAssertTrue(shred.ram_zeroized)
        XCTAssertEqual(shred.identity_files_shredded, 1)
        XCTAssertEqual(shred.cloud_bytes_sent, 0)

        let regenerated = try clientA.getOrCreatePqIdentity()
        XCTAssertTrue(regenerated.created)
        XCTAssertNotEqual(regenerated.identity.kem_public_key_sha256, idA1.identity.kem_public_key_sha256)
    }

    func testFreshClientFailsClosedWithoutSelfSeedingAndInvalidatesLegacyEnrolledP256RootInProductionPosture() throws {
        let (freshClient, dir, kc) = try makeIsolatedClient(label: "crit1_prod")
        let (helperClient, helperDir, helperKc) = try makeIsolatedClient(label: "crit1_helper")
        defer {
            freshClient.destroy()
            helperClient.destroy()
            _ = kc.deleteAllHardwareKeys()
            _ = helperKc.deleteAllHardwareKeys()
            try? FileManager.default.removeItem(at: dir)
            try? FileManager.default.removeItem(at: helperDir)
        }

        // Establish a sample envelope + swpq1 key on an isolated helper vault so we can test unauthenticated `openPqPortableBackup` & `recoverPqIdentity` on `freshClient`.
        _ = try helperClient.getOrCreatePqIdentity()
        _ = try helperClient.enrollBiometricP256Key()
        let sampleKey = try helperClient.exportPqRecoveryKey().recovery_key_swpq1
        let sampleShares = try helperClient.splitPqShamirShares(thresholdM: 2, totalN: 3).sharesBech32m
        let sampleEnvelope = try helperClient.sealPqPortableBackup(plaintext: "{\"probe\":1}")

        // (a) Fresh `SelfwareSubstrateClient` MUST have `biometricProofSigner == nil`, fail closed with `.biometricProofRequired`
        // across ALL sensitive PQ ops, and write NEITHER `trusted_attestation_roots.enc` NOR `enrolled_hardware_biometric.enc`!
        _ = try freshClient.getOrCreatePqIdentity()
        XCTAssertNil(freshClient.biometricProofSigner)

        XCTAssertThrowsError(try freshClient.signPqChallenge(message: "unauth-challenge")) { err in
            XCTAssertEqual(err as? SelfwareCoreError, .biometricProofRequired)
        }
        XCTAssertThrowsError(try freshClient.sealPqPortableBackup(plaintext: "unauth-plain")) { err in
            XCTAssertEqual(err as? SelfwareCoreError, .biometricProofRequired)
        }
        XCTAssertThrowsError(try freshClient.openPqPortableBackup(sampleEnvelope)) { err in
            XCTAssertEqual(err as? SelfwareCoreError, .biometricProofRequired)
        }
        XCTAssertThrowsError(try freshClient.exportPqRecoveryKey()) { err in
            XCTAssertEqual(err as? SelfwareCoreError, .biometricProofRequired)
        }
        XCTAssertThrowsError(try freshClient.splitPqShamirShares(thresholdM: 2, totalN: 3)) { err in
            XCTAssertEqual(err as? SelfwareCoreError, .biometricProofRequired)
        }
        XCTAssertThrowsError(try freshClient.reconstructPqFromShamirShares(Array(sampleShares.prefix(2)), persistToVault: true)) { err in
            XCTAssertEqual(err as? SelfwareCoreError, .biometricProofRequired)
        }
        XCTAssertThrowsError(try freshClient.recoverPqIdentity(swpq1Key: sampleKey)) { err in
            XCTAssertEqual(err as? SelfwareCoreError, .biometricProofRequired)
        }
        XCTAssertThrowsError(try freshClient.shredPqIdentity(alsoDeletePlatformKeys: false)) { err in
            XCTAssertEqual(err as? SelfwareCoreError, .biometricProofRequired)
        }
        XCTAssertThrowsError(
            try freshClient.confirmExportEncryptedBackupJson(
                requestJson: #"{"scope":"all","destination":"local_vault_exports","archive_id":"crit1_unauth"}"#
            )
        ) { err in
            XCTAssertEqual(err as? SelfwareCoreError, .biometricProofRequired)
        }

        let rootsURL = dir.appendingPathComponent("trusted_attestation_roots.enc")
        let enrolledURL = dir.appendingPathComponent("mesh_biometric.enc")
        XCTAssertFalse(
            FileManager.default.fileExists(atPath: rootsURL.path),
            "Fresh unauthenticated client MUST NOT write trusted_attestation_roots.enc"
        )
        XCTAssertFalse(
            FileManager.default.fileExists(atPath: enrolledURL.path),
            "Fresh unauthenticated client MUST NOT write mesh_biometric.enc"
        )

        // (b) Production-posture handle (`allow_debug_seams == false` by default):
        //     1. Rejects `p256_root_transcript_v1` self-enrollment (`biometric_platform_attestation_required`);
        //     2. When opening a vault containing a legacy `"enrolled_p256_root"` `mesh_biometric.enc` record,
        //        invalidates/deletes `mesh_biometric.enc` and rejects legacy `enrolled_p256_root` proof signers!
        let legacyKey = P256.Signing.PrivateKey()
        let legacyRoot = P256.Signing.PrivateKey()
        let legacySigner = try freshClient.enrollBiometricP256Key(
            privateKey: legacyKey,
            rootPrivateKey: legacyRoot,
            deviceId: "ios-legacy-root-vault",
            platform: "ios",
            hsmPosture: "enrolled_p256_root",
            installAsClientSigner: false
        )
        XCTAssertTrue(FileManager.default.fileExists(atPath: enrolledURL.path))
        freshClient.destroy()

        let reopenedProdClient = try SelfwareSubstrateClient(
            modelsDirectory: dir,
            vaultDirectory: dir,
            keychain: kc,
            privacyMode: .sovereignDeviceOnly
        )
        defer { reopenedProdClient.destroy() }
        XCTAssertNil(reopenedProdClient.biometricProofSigner)

        // Production handle (`allow_debug_seams == false`) must reject `p256_root_transcript_v1` self-enrollment!
        let bioPubHex = MeshHexCodec.encodeHex(legacyKey.publicKey.x963Representation)
        let rootPubHex = MeshHexCodec.encodeHex(legacyRoot.publicKey.x963Representation)
        let selfEnrollTx = "selfware-mesh-hw-attest:v1:ios-legacy-root-vault:ios:\(bioPubHex):hardware_backed=true"
        let selfEnrollSig = try legacyRoot.signature(for: Data(selfEnrollTx.utf8)).derRepresentation
        let selfEnrollPayload: [String: Any] = [
            "device_id": "ios-legacy-root-vault",
            "platform": "ios",
            "hardware_attestation": [
                "algorithm": "p256_ecdsa_sha256",
                "biometric_pubkey_hex": bioPubHex,
                "attestation_root_pubkey_hex": rootPubHex,
                "attestation_cert_signature_hex": MeshHexCodec.encodeHex(selfEnrollSig),
                "key_provenance": "enrolled_p256_root",
                "hardware_backed": true,
                "attestation_format": "p256_root_transcript_v1",
            ],
        ]
        let selfEnrollJson = try XCTUnwrap(
            String(data: JSONSerialization.data(withJSONObject: selfEnrollPayload), encoding: .utf8)
        )
        XCTAssertThrowsError(
            try reopenedProdClient.confirmBiometricIntentJson(
                nonce: "enroll_hardware_biometric",
                selectedOption: nil,
                proofJson: selfEnrollJson
            )
        ) { err in
            let lower = err.localizedDescription.lowercased()
            XCTAssertTrue(
                lower.contains("biometric_platform_attestation_required")
                    || lower.contains("biometric_hardware_attestation_required"),
                "Expected biometric_platform_attestation_required, got: \(err.localizedDescription)"
            )
        }

        // Using the legacy `"enrolled_p256_root"` signer on the fresh production-posture client MUST fail closed
        // and `mesh_biometric.enc` MUST already be invalidated and deleted on disk!
        XCTAssertThrowsError(
            try reopenedProdClient.exportPqRecoveryKey(biometricProofSigner: legacySigner)
        )
        XCTAssertFalse(
            FileManager.default.fileExists(atPath: enrolledURL.path),
            "Legacy enrolled_p256_root record MUST be invalidated and deleted on disk under allow_debug_seams == false"
        )
    }

    func testHealthWipeAllAndShredPqIdentityFailClosedWhenKeychainDeletionFails() throws {
        let dir1 = FileManager.default.temporaryDirectory
            .appendingPathComponent("selfware-wipe-fail1-\(UUID().uuidString)", isDirectory: true)
        let dir2 = FileManager.default.temporaryDirectory
            .appendingPathComponent("selfware-wipe-fail2-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir1, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: dir2, withIntermediateDirectories: true)
        defer {
            try? FileManager.default.removeItem(at: dir1)
            try? FileManager.default.removeItem(at: dir2)
        }

        // Mock Keychain where primary vault-key delete succeeds (`errSecItemNotFound`),
        // but platform PQ/SEP/Social Keychain slot deletion fails (`errSecIO`).
        let svc1 = "design.selfware.test.wipefail.\(UUID().uuidString)"
        let platformDeleteFailingOps = KeychainSecOperations(
            copyMatching: { _, _ in errSecMissingEntitlement },
            add: { _, _ in errSecMissingEntitlement },
            update: { _, _ in errSecMissingEntitlement },
            delete: { query in
                let dict = (query as NSDictionary) as? [String: Any] ?? [:]
                let targetSvc = dict[kSecAttrService as String] as? String
                if targetSvc == svc1 {
                    return errSecItemNotFound
                }
                return errSecIO
            }
        )
        let kc1 = SelfwareKeychainVaultKey(service: svc1, account: "vault-key", secOps: platformDeleteFailingOps)
        let client1 = try SelfwareSubstrateClient(
            modelsDirectory: dir1,
            vaultDirectory: dir1,
            keychain: kc1,
            privacyMode: .sovereignDeviceOnly
        )
        defer { client1.destroy() }

        _ = try client1.getOrCreatePqIdentity()
        _ = try client1.enrollBiometricP256Key()

        // 1. `shredPqIdentity(alsoDeletePlatformKeys: true)` MUST fail closed when platform key deletion fails!
        XCTAssertThrowsError(try client1.shredPqIdentity(alsoDeletePlatformKeys: true)) { err in
            guard case SelfwareCoreError.keychainFailure(let status) = err else {
                XCTFail("Expected SelfwareCoreError.keychainFailure, got \(err)")
                return
            }
            XCTAssertEqual(status, errSecIO)
        }

        // 2. `healthWipeAll()` MUST return `ok == false` (`keyZeroized == false`, `requiresPlatformKeyDelete == true`)
        //    and NEVER return `ok == true` when hardware key deletion fails!
        let wipeResp = try client1.healthWipeAll()
        XCTAssertFalse(wipeResp.ok, "healthWipeAll MUST NOT report ok == true when hardware key deletion fails")
        XCTAssertFalse(wipeResp.keyZeroized)
        XCTAssertTrue(wipeResp.requiresPlatformKeyDelete)

        // 3. When primary vault key deletion itself fails (`errSecInternalError`), `healthWipeAll()` throws `.keychainFailure`.
        let svc2 = "design.selfware.test.wipefail2.\(UUID().uuidString)"
        let primaryDeleteFailingOps = KeychainSecOperations(
            copyMatching: { _, _ in errSecMissingEntitlement },
            add: { _, _ in errSecMissingEntitlement },
            update: { _, _ in errSecMissingEntitlement },
            delete: { _ in errSecInternalError }
        )
        let kc2 = SelfwareKeychainVaultKey(service: svc2, account: "vault-key", secOps: primaryDeleteFailingOps)
        let client2 = try SelfwareSubstrateClient(
            modelsDirectory: dir2,
            vaultDirectory: dir2,
            keychain: kc2,
            privacyMode: .sovereignDeviceOnly
        )
        defer { client2.destroy() }
        XCTAssertThrowsError(try client2.healthWipeAll()) { err in
            XCTAssertEqual(err as? SelfwareCoreError, .keychainFailure(errSecInternalError))
        }
    }
}
