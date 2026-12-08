import Foundation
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

        // 3. ML-DSA-65 challenge signing, verification, and negative tamper rejection.
        let msg = "selfware-pq-attestation-challenge-2026"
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

        // Before recovery, Device B cannot open Device A's backup.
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
}
