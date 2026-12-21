import CryptoKit
import Foundation
import Security
import SwiftUI
import XCTest
@testable import SelfwareCoreBridge
@testable import SelfwareSubstrateUI

/// Wave 24 iOS Release-Readiness Regression Suite (`AGENTS.md` Rules 1, 3, 4, 5):
/// - Producer 2 (`PrivacyLedgerView` & `StrictPrivacyLedgerValidator`) 5-condition witness gate
///   and `rawLedgerJsonOverride` unknown/violation-blocked/degraded/non-zero-cloud -> `.blocked` invariant;
/// - Item 5 Cross-Side Desktop QR Pairing URI (`selfware://mesh/pair?v=1&ep=...&pk=...&sec=...&fp=...&tls_fp=...`)
///   and iOS `URLSession` TLS pin verification semantics (`AirGapNetworkController.evaluatePinnedLanServerTrust`).
final class Wave24ReleaseReadinessTests: XCTestCase {

    // MARK: - Item 3 (Producer 2): `PrivacyLedgerView` 5-Condition Witness Gate & `rawLedgerJsonOverride` `.blocked` Invariant

    @MainActor
    func testWave24PrivacyLedgerViewFiveConditionWitnessGateAndRawOverrideFailClosedBlocked() throws {
        let witnessedLedger = PrivacyLedger(
            privacyMode: .sovereignDeviceOnly,
            airGapLocked: true,
            cloudBytesSent: 0,
            lanBytesSent: 0,
            cloudBytesMeasured: true,
            lanBytesMeasured: true,
            securityStatus: .measured,
            activeModels: [],
            txAccountingBasis: "measured",
            osSocketPosture: "measured_zero",
            ledgerDegraded: false
        )

        let witnessedRawJson = """
        {"privacy_mode":0,"cloud_bytes_sent":0,"lan_bytes_sent":0,"air_gap_locked":true,"security_status":"measured","os_socket_posture":"measured_zero","tx_accounting_basis":"measured","ledger_degraded":false}
        """

        // 1. Positive control: ALL 5 conditions hold simultaneously (`cloudBytesSent == 0`,
        //    `osSocketPosture == "measured_zero"`, `txAccountingBasis == "measured"`, `!ledgerDegraded`, `isNativeLedgerBacked == true`)
        XCTAssertTrue(
            SovereignOsSocketEgressEvaluator.isStrictlyMeasuredZeroEgress(
                ledger: witnessedLedger,
                isNativeLedgerBacked: true
            )
        )
        let posDirectStatus = PrivacyLedgerView.resolveEgressAirGapStatus(
            ledger: witnessedLedger,
            airGapHardLock: true,
            sovereignLanPairingEnabled: false,
            isNativeLedgerBacked: true,
            uidTxBytes: 0
        )
        XCTAssertEqual(posDirectStatus.heroLevel, .verified)
        XCTAssertEqual(posDirectStatus.ledgerLevel, .verified)
        XCTAssertEqual(posDirectStatus.ledgerLabel, "AIR-GAP VERIFIED")
        XCTAssertEqual(
            PrivacyLedgerView.formatMeasuredLedgerBytes(
                0,
                measured: true,
                securityStatus: .measured,
                isNativeLedgerBacked: true,
                osSocketPosture: "measured_zero",
                txAccountingBasis: "measured",
                ledgerDegraded: false
            ),
            "Measured: 0 B"
        )

        let posOverrideStatus = PrivacyLedgerView.resolveEgressAirGapStatus(
            ledger: witnessedLedger,
            airGapHardLock: true,
            sovereignLanPairingEnabled: false,
            isNativeLedgerBacked: true,
            rawLedgerJsonOverride: witnessedRawJson
        )
        XCTAssertEqual(posOverrideStatus.heroLevel, .verified)
        XCTAssertEqual(posOverrideStatus.ledgerLevel, .verified)
        XCTAssertEqual(posOverrideStatus.ledgerLabel, "AIR-GAP VERIFIED")

        // 2. Negative witness gates: Omitting or failing ANY ONE of `isNativeLedgerBacked`,
        //    `osSocketPosture == "measured_zero"`, `txAccountingBasis == "measured"`, or `!ledgerDegraded`
        //    MUST prevent `"Measured: 0 B"`, `"AIR-GAP VERIFIED"`, and `.verified`!
        XCTAssertFalse(
            SovereignOsSocketEgressEvaluator.isStrictlyMeasuredZeroEgress(ledger: witnessedLedger),
            "Omitting isNativeLedgerBacked must default fail-closed to false"
        )

        let unbackedDirect = PrivacyLedgerView.resolveEgressAirGapStatus(
            ledger: witnessedLedger,
            airGapHardLock: true,
            sovereignLanPairingEnabled: false,
            isNativeLedgerBacked: false,
            uidTxBytes: 0
        )
        XCTAssertNotEqual(unbackedDirect.heroLevel, .verified)
        XCTAssertNotEqual(unbackedDirect.ledgerLevel, .verified)
        XCTAssertFalse(unbackedDirect.ledgerLabel.contains("VERIFIED"))

        let unbackedOverride = PrivacyLedgerView.resolveEgressAirGapStatus(
            ledger: witnessedLedger,
            airGapHardLock: true,
            sovereignLanPairingEnabled: false,
            isNativeLedgerBacked: false,
            rawLedgerJsonOverride: witnessedRawJson
        )
        XCTAssertEqual(unbackedOverride.heroLevel, .partial)
        XCTAssertEqual(unbackedOverride.ledgerLevel, .partial)
        XCTAssertFalse(unbackedOverride.ledgerLabel.contains("VERIFIED"))
        XCTAssertEqual(
            PrivacyLedgerView.displayCloudBytesText(
                for: StrictPrivacyLedgerValidator.decode(jsonString: witnessedRawJson),
                isNativeLedgerBacked: false
            ),
            SovereignOsSocketEgressEvaluator.unmeasuredIosSandboxBadge
        )

        for badPosture in ["unmeasured", "measured_active", ""] {
            let postureLedger = PrivacyLedger(
                privacyMode: .sovereignDeviceOnly,
                airGapLocked: true,
                cloudBytesSent: 0,
                lanBytesSent: 0,
                cloudBytesMeasured: true,
                lanBytesMeasured: true,
                securityStatus: .measured,
                activeModels: [],
                txAccountingBasis: "measured",
                osSocketPosture: badPosture,
                ledgerDegraded: false
            )
            let st = PrivacyLedgerView.resolveEgressAirGapStatus(
                ledger: postureLedger,
                airGapHardLock: true,
                sovereignLanPairingEnabled: false,
                isNativeLedgerBacked: true,
                uidTxBytes: 0
            )
            XCTAssertNotEqual(st.heroLevel, .verified, "Posture '\(badPosture)' must not resolve .verified")
            XCTAssertNotEqual(st.ledgerLevel, .verified)
            XCTAssertFalse(st.ledgerLabel.contains("VERIFIED"))
            XCTAssertFalse(
                PrivacyLedgerView.formatMeasuredLedgerBytes(
                    0,
                    measured: true,
                    securityStatus: .measured,
                    isNativeLedgerBacked: true,
                    osSocketPosture: badPosture,
                    txAccountingBasis: "measured",
                    ledgerDegraded: false
                ).contains("Measured:")
            )
        }

        for badBasis in ["unmeasured", "estimated", "estimated_headers_measured_body", nil] {
            let basisLedger = PrivacyLedger(
                privacyMode: .sovereignDeviceOnly,
                airGapLocked: true,
                cloudBytesSent: 0,
                lanBytesSent: 0,
                cloudBytesMeasured: true,
                lanBytesMeasured: true,
                securityStatus: .measured,
                activeModels: [],
                txAccountingBasis: badBasis,
                osSocketPosture: "measured_zero",
                ledgerDegraded: false
            )
            let st = PrivacyLedgerView.resolveEgressAirGapStatus(
                ledger: basisLedger,
                airGapHardLock: true,
                sovereignLanPairingEnabled: false,
                isNativeLedgerBacked: true,
                uidTxBytes: 0
            )
            XCTAssertNotEqual(st.heroLevel, .verified, "Basis '\(badBasis ?? "nil")' must not resolve .verified")
            XCTAssertNotEqual(st.ledgerLevel, .verified)
            XCTAssertFalse(st.ledgerLabel.contains("VERIFIED"))
            XCTAssertFalse(
                PrivacyLedgerView.formatMeasuredLedgerBytes(
                    0,
                    measured: true,
                    securityStatus: .measured,
                    isNativeLedgerBacked: true,
                    osSocketPosture: "measured_zero",
                    txAccountingBasis: badBasis,
                    ledgerDegraded: false
                ).contains("Measured:")
            )
        }

        let degradedDirect = PrivacyLedgerView.resolveEgressAirGapStatus(
            ledger: witnessedLedger.withLedgerDegraded(true),
            airGapHardLock: true,
            sovereignLanPairingEnabled: false,
            isNativeLedgerBacked: true,
            uidTxBytes: 0
        )
        XCTAssertEqual(degradedDirect.heroLevel, .blocked)
        XCTAssertEqual(degradedDirect.ledgerLevel, .blocked)

        // 3. `StrictPrivacyLedgerValidator.validate` & `rawLedgerJsonOverride` P2 fix:
        //    `"unknown_blocked"`, `"violation_blocked"`, `ledger_degraded == true`, missing fields,
        //    and `cloud_bytes_sent > 0` MUST ALWAYS classify `isFailClosedBlocked == true`
        //    and resolve `heroLevel == .blocked` & `ledgerLevel == .blocked` (NEVER `.partial`!).
        let unknownBlockedLedger = PrivacyLedger(
            privacyMode: .sovereignDeviceOnly,
            airGapLocked: true,
            cloudBytesSent: 0,
            lanBytesSent: 0,
            cloudBytesMeasured: true,
            lanBytesMeasured: true,
            securityStatus: .unknownBlocked,
            activeModels: [],
            txAccountingBasis: "measured",
            osSocketPosture: "measured_zero",
            ledgerDegraded: false
        )
        let violationBlockedLedger = PrivacyLedger(
            privacyMode: .sovereignDeviceOnly,
            airGapLocked: true,
            cloudBytesSent: 0,
            lanBytesSent: 0,
            cloudBytesMeasured: true,
            lanBytesMeasured: true,
            securityStatus: .violationBlocked,
            activeModels: [],
            txAccountingBasis: "measured",
            osSocketPosture: "measured_zero",
            ledgerDegraded: false
        )
        XCTAssertTrue(StrictPrivacyLedgerValidator.validate(ledger: unknownBlockedLedger).isFailClosedBlocked)
        XCTAssertTrue(StrictPrivacyLedgerValidator.validate(ledger: violationBlockedLedger).isFailClosedBlocked)

        for blockedLedger in [unknownBlockedLedger, violationBlockedLedger] {
            let statusWithValidOverride = PrivacyLedgerView.resolveEgressAirGapStatus(
                ledger: blockedLedger,
                airGapHardLock: true,
                sovereignLanPairingEnabled: false,
                isNativeLedgerBacked: true,
                rawLedgerJsonOverride: witnessedRawJson
            )
            XCTAssertEqual(statusWithValidOverride.heroLevel, .blocked)
            XCTAssertEqual(statusWithValidOverride.ledgerLevel, .blocked)
            XCTAssertNotEqual(statusWithValidOverride.ledgerLevel, .partial)
        }

        let blockedOverridePayloads: [(name: String, json: String)] = [
            (
                "unknown_blocked_json",
                #"{"privacy_mode":0,"cloud_bytes_sent":0,"lan_bytes_sent":0,"air_gap_locked":true,"security_status":"unknown_blocked","os_socket_posture":"measured_zero","tx_accounting_basis":"measured"}"#
            ),
            (
                "violation_blocked_json",
                #"{"privacy_mode":0,"cloud_bytes_sent":0,"lan_bytes_sent":0,"air_gap_locked":true,"security_status":"violation_blocked","os_socket_posture":"measured_zero","tx_accounting_basis":"measured"}"#
            ),
            (
                "nonzero_cloud_egress_json",
                #"{"privacy_mode":0,"cloud_bytes_sent":128,"lan_bytes_sent":0,"air_gap_locked":true,"os_socket_posture":"measured_zero","tx_accounting_basis":"measured"}"#
            ),
            (
                "degraded_override_json",
                #"{"privacy_mode":0,"cloud_bytes_sent":0,"lan_bytes_sent":0,"air_gap_locked":true,"ledger_degraded":true,"os_socket_posture":"measured_zero","tx_accounting_basis":"measured"}"#
            ),
            (
                "missing_cloud_bytes_json",
                #"{"privacy_mode":0,"lan_bytes_sent":0,"air_gap_locked":true}"#
            ),
            (
                "missing_lan_bytes_json",
                #"{"privacy_mode":0,"cloud_bytes_sent":0,"air_gap_locked":true,"os_socket_posture":"measured_zero","tx_accounting_basis":"measured"}"#
            ),
            (
                "malformed_json",
                #"{not_valid_json"#
            ),
        ]

        for payload in blockedOverridePayloads {
            let decodedValidation = StrictPrivacyLedgerValidator.decode(jsonString: payload.json)
            XCTAssertTrue(
                decodedValidation.isFailClosedBlocked,
                "Expected isFailClosedBlocked == true for \(payload.name)"
            )
            let resolved = PrivacyLedgerView.resolveEgressAirGapStatus(
                ledger: witnessedLedger,
                airGapHardLock: true,
                sovereignLanPairingEnabled: false,
                isNativeLedgerBacked: true,
                rawLedgerJsonOverride: payload.json
            )
            XCTAssertEqual(
                resolved.heroLevel,
                .blocked,
                "Expected heroLevel == .blocked (never .partial) for \(payload.name), got \(resolved.heroLevel)"
            )
            XCTAssertEqual(
                resolved.ledgerLevel,
                .blocked,
                "Expected ledgerLevel == .blocked (never .partial) for \(payload.name), got \(resolved.ledgerLevel)"
            )
        }

        var hardLock = true
        var lanPairing = false
        let rendered = ImageRenderer(
            content: PrivacyLedgerView(
                ledger: witnessedLedger,
                airGapHardLock: Binding(get: { hardLock }, set: { hardLock = $0 }),
                sovereignLanPairingEnabled: Binding(get: { lanPairing }, set: { lanPairing = $0 }),
                rawLedgerJsonOverride: blockedOverridePayloads[1].json,
                isNativeLedgerBacked: true,
                onRefresh: {},
                onPrivacyModeChanged: { _ in }
            )
            .frame(width: 390, height: 844)
        )
        XCTAssertNotNil(rendered.cgImage)
    }

    // MARK: - Item 5: Cross-Side Desktop QR Pairing URI & iOS `URLSession` TLS Pin Semantics

    /// Verifies cross-side Desktop QR pairing URI parsing (`selfware://mesh/pair?v=1&ep=https%3A%2F%2F192.168.1.42%3A8443&pk=...&sec=...&fp=...&tls_fp=<64-hex>`)
    /// and documents/asserts the exact iOS `AirGapNetworkController.evaluatePinnedLanServerTrust` pin matching contract:
    /// 1. Leaf X.509 certificate DER SHA-256 (`SecCertificateCopyData`) -> accepted;
    /// 2. Leaf X.509 `SubjectPublicKeyInfo` (SPKI) DER SHA-256 -> accepted;
    /// 3. Leaf raw ANSI X9.63 P-256 public key SHA-256 (`SecKeyCopyExternalRepresentation`, 65-byte `0x04 || X || Y`) -> accepted;
    /// 4. Mismatched / MITM / malformed / missing `tls_fp` on self-signed LAN cert -> rejected fail-closed;
    /// 5. Cleartext `http://192.168.1.42:8443` LAN pairing URI -> rejected fail-closed!
    func testWave24CrossSideDesktopQrPairingUriAndTlsPinEvaluatorSemantics() throws {
        let desktopIdentity = try Self.makeSelfSignedP256Identity(commonName: "selfware-desktop-lan")
        let mitmIdentity = try Self.makeSelfSignedP256Identity(commonName: "rogue-mitm-lan")

        let desktopSecCert = try XCTUnwrap(SecCertificateCreateWithData(nil, desktopIdentity.certDer as CFData))
        let mitmSecCert = try XCTUnwrap(SecCertificateCreateWithData(nil, mitmIdentity.certDer as CFData))

        var desktopTrustOpt: SecTrust?
        XCTAssertEqual(
            SecTrustCreateWithCertificates([desktopSecCert] as CFArray, SecPolicyCreateBasicX509(), &desktopTrustOpt),
            errSecSuccess
        )
        let desktopTrust = try XCTUnwrap(desktopTrustOpt)

        var mitmTrustOpt: SecTrust?
        XCTAssertEqual(
            SecTrustCreateWithCertificates([mitmSecCert] as CFArray, SecPolicyCreateBasicX509(), &mitmTrustOpt),
            errSecSuccess
        )
        let mitmTrust = try XCTUnwrap(mitmTrustOpt)

        // Exact 3 digest formats supported by iOS `AirGapNetworkController.evaluatePinnedLanServerTrust`:
        let certDerSha256Hex = MeshHexCodec.sha256Hex(desktopIdentity.certDer)
        let extractedSpkiDer = try XCTUnwrap(
            AirGapNetworkController.extractX509SubjectPublicKeyInfoDer(from: desktopIdentity.certDer)
        )
        XCTAssertEqual(extractedSpkiDer, desktopIdentity.spkiDer)
        let spkiDerSha256Hex = MeshHexCodec.sha256Hex(extractedSpkiDer)
        let rawP256X963Sha256Hex = MeshHexCodec.sha256Hex(desktopIdentity.rawX963PublicKey)
        XCTAssertEqual(desktopIdentity.rawX963PublicKey.count, 65, "Expected 65-byte uncompressed X9.63 P-256 public key")
        XCTAssertNotEqual(certDerSha256Hex, spkiDerSha256Hex)
        XCTAssertNotEqual(spkiDerSha256Hex, rawP256X963Sha256Hex)

        // Real Desktop MeshBootstrap QR URI parameters (`device_mesh.rs:5642-5654`):
        let desktopEd25519Key = Curve25519.Signing.PrivateKey()
        let pkBytes = desktopEd25519Key.publicKey.rawRepresentation
        let pkHex = pkBytes.map { String(format: "%02x", $0) }.joined()
        let fpHex = MeshHexCodec.sha256Hex(pkBytes)
        let secHex = String(repeating: "5a", count: 32)
        let encodedHttpsEndpoint = "https%3A%2F%2F192.168.1.42%3A8443"

        // 1. Real Desktop QR URI carrying X.509 cert DER SHA-256 `tls_fp` -> parsed & accepted
        let certPinnedQrUri =
            "selfware://mesh/pair?v=1&ep=\(encodedHttpsEndpoint)&pk=\(pkHex)&sec=\(secHex)&fp=\(fpHex)&tls_fp=\(certDerSha256Hex)"
        let parsedCertQr = try SelfwareCoreClient.parseMeshPairingUri(certPinnedQrUri, unixMs: 1_700_000_050_000)
        XCTAssertEqual(parsedCertQr.version, 1)
        XCTAssertEqual(parsedCertQr.endpoint, "https://192.168.1.42:8443")
        XCTAssertEqual(parsedCertQr.desktopPublicKeyHex, pkHex)
        XCTAssertTrue(parsedCertQr.fingerprintVerified)
        XCTAssertEqual(parsedCertQr.pinnedTlsCertSha256Hex, certDerSha256Hex)
        XCTAssertEqual(
            ModelManagerView.extractAndValidatePairingEndpoint(from: certPinnedQrUri)?.absoluteString,
            "https://192.168.1.42:8443"
        )
        XCTAssertTrue(
            AirGapNetworkController.evaluatePinnedLanServerTrust(
                desktopTrust,
                expectedHost: "192.168.1.42",
                pinnedTlsSha256Hex: parsedCertQr.pinnedTlsCertSha256Hex
            ),
            "Valid X.509 DER certificate matching cert DER SHA-256 tls_fp must be accepted"
        )

        // Also verify `SelfwareCoreClient.pairLanNode` builds a signed pairing handshake from the real Desktop `&tls_fp=` QR URI
        let fm = FileManager.default
        let pairRoot = fm.temporaryDirectory.appendingPathComponent("sw-w24-pair-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = pairRoot.appendingPathComponent("models", isDirectory: true)
        let vaultDir = pairRoot.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.test.w24pair.\(UUID().uuidString)",
            account: "vault-key"
        )
        defer {
            _ = keychain.deleteAllHardwareKeys()
            try? fm.removeItem(at: pairRoot)
        }
        let pairClient = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .allowPrivateLanPairing,
            maxContext: 4096,
            kvPrecision: .q4_0
        )
        defer { pairClient.destroy() }
        let pairBundle = try pairClient.pairLanNode(
            pairingUri: certPinnedQrUri,
            deviceId: "iphone-wave24",
            timestampMs: 1_700_000_050_000
        )
        XCTAssertEqual(pairBundle.endpoint, "https://192.168.1.42:8443")
        XCTAssertEqual(pairBundle.desktopPublicKeyHex, pkHex)
        XCTAssertEqual(pairBundle.cloudBytesSent, 0)

        // Colon-delimited uppercase SHA-256 `tls_fp` (`AA:BB:...`) also normalizes cleanly to 64-hex and is accepted
        let colonDelimitedCertPin = stride(from: 0, to: certDerSha256Hex.count, by: 2).map { idx -> String in
            let start = certDerSha256Hex.index(certDerSha256Hex.startIndex, offsetBy: idx)
            let end = certDerSha256Hex.index(start, offsetBy: 2)
            return String(certDerSha256Hex[start..<end]).uppercased()
        }.joined(separator: ":")
        let colonQrUri =
            "selfware://mesh/pair?v=1&ep=\(encodedHttpsEndpoint)&pk=\(pkHex)&sec=\(secHex)&fp=\(fpHex)&tls_fp=\(colonDelimitedCertPin)"
        let parsedColonQr = try SelfwareCoreClient.parseMeshPairingUri(colonQrUri, unixMs: 1_700_000_050_000)
        XCTAssertEqual(parsedColonQr.pinnedTlsCertSha256Hex, certDerSha256Hex)
        XCTAssertTrue(
            AirGapNetworkController.evaluatePinnedLanServerTrust(
                desktopTrust,
                expectedHost: "192.168.1.42",
                pinnedTlsSha256Hex: colonDelimitedCertPin
            )
        )

        // 2a. Real Desktop QR URI carrying SPKI DER SHA-256 `tls_fp` -> parsed & accepted
        let spkiPinnedQrUri =
            "selfware://mesh/pair?v=1&ep=\(encodedHttpsEndpoint)&pk=\(pkHex)&sec=\(secHex)&fp=\(fpHex)&tls_fp=\(spkiDerSha256Hex)"
        let parsedSpkiQr = try SelfwareCoreClient.parseMeshPairingUri(spkiPinnedQrUri, unixMs: 1_700_000_050_000)
        XCTAssertEqual(parsedSpkiQr.pinnedTlsCertSha256Hex, spkiDerSha256Hex)
        XCTAssertTrue(
            AirGapNetworkController.evaluatePinnedLanServerTrust(
                desktopTrust,
                expectedHost: "192.168.1.42",
                pinnedTlsSha256Hex: parsedSpkiQr.pinnedTlsCertSha256Hex
            ),
            "Valid X.509 DER certificate matching SPKI DER SHA-256 tls_fp must be accepted"
        )

        // 2b. Real Desktop QR URI carrying raw ANSI X9.63 P-256 public key SHA-256 `tls_fp` -> parsed & accepted
        let rawKeyPinnedQrUri =
            "selfware://mesh/pair?v=1&ep=\(encodedHttpsEndpoint)&pk=\(pkHex)&sec=\(secHex)&fp=\(fpHex)&tls_fp=\(rawP256X963Sha256Hex)"
        let parsedRawKeyQr = try SelfwareCoreClient.parseMeshPairingUri(rawKeyPinnedQrUri, unixMs: 1_700_000_050_000)
        XCTAssertEqual(parsedRawKeyQr.pinnedTlsCertSha256Hex, rawP256X963Sha256Hex)
        XCTAssertTrue(
            AirGapNetworkController.evaluatePinnedLanServerTrust(
                desktopTrust,
                expectedHost: "192.168.1.42",
                pinnedTlsSha256Hex: parsedRawKeyQr.pinnedTlsCertSha256Hex
            ),
            "Valid X.509 DER certificate matching raw X9.63 P-256 public key SHA-256 tls_fp must be accepted"
        )

        // 3. Mismatched `tls_fp`, MITM certificate, unpinned self-signed certificate, and malformed `tls_fp` -> rejected fail-closed!
        let wrongPinHex = MeshHexCodec.sha256Hex(mitmIdentity.certDer)
        let wrongPinnedQrUri =
            "selfware://mesh/pair?v=1&ep=\(encodedHttpsEndpoint)&pk=\(pkHex)&sec=\(secHex)&fp=\(fpHex)&tls_fp=\(wrongPinHex)"
        let parsedWrongPinQr = try SelfwareCoreClient.parseMeshPairingUri(wrongPinnedQrUri, unixMs: 1_700_000_050_000)
        XCTAssertFalse(
            AirGapNetworkController.evaluatePinnedLanServerTrust(
                desktopTrust,
                expectedHost: "192.168.1.42",
                pinnedTlsSha256Hex: parsedWrongPinQr.pinnedTlsCertSha256Hex
            ),
            "Mismatched 64-hex tls_fp must be rejected fail-closed"
        )
        for pin in [certDerSha256Hex, spkiDerSha256Hex, rawP256X963Sha256Hex] {
            XCTAssertFalse(
                AirGapNetworkController.evaluatePinnedLanServerTrust(
                    mitmTrust,
                    expectedHost: "192.168.1.42",
                    pinnedTlsSha256Hex: pin
                ),
                "MITM certificate must be rejected fail-closed against pinned tls_fp"
            )
        }
        XCTAssertFalse(
            AirGapNetworkController.evaluatePinnedLanServerTrust(
                desktopTrust,
                expectedHost: "192.168.1.42",
                pinnedTlsSha256Hex: nil
            ),
            "Unpinned self-signed LAN certificate must be rejected fail-closed"
        )
        XCTAssertFalse(
            AirGapNetworkController.evaluatePinnedLanServerTrust(
                desktopTrust,
                expectedHost: "192.168.1.42",
                pinnedTlsSha256Hex: "not_a_valid_64_hex_sha256_pin"
            )
        )
        let malformedPinQrUri =
            "selfware://mesh/pair?v=1&ep=\(encodedHttpsEndpoint)&pk=\(pkHex)&sec=\(secHex)&fp=\(fpHex)&tls_fp=invalid_pin"
        XCTAssertThrowsError(try SelfwareCoreClient.parseMeshPairingUri(malformedPinQrUri, unixMs: 1_700_000_050_000))

        // 4. Cleartext `http://192.168.1.42:8443` LAN pairing URI -> rejected fail-closed across all iOS pairing & transport validators!
        let cleartextLanQrUri =
            "selfware://mesh/pair?v=1&ep=http%3A%2F%2F192.168.1.42%3A8443&pk=\(pkHex)&sec=\(secHex)&fp=\(fpHex)&tls_fp=\(certDerSha256Hex)"
        XCTAssertThrowsError(try SelfwareCoreClient.parseMeshPairingUri(cleartextLanQrUri, unixMs: 1_700_000_050_000)) { err in
            if case .insecureCleartextLanUrl = (err as? AirGapNetworkError) {
                // expected fail-closed M4 cleartext LAN rejection
            } else if err is SelfwareCoreError {
                // native FFI also permitted to reject cleartext LAN URI fail-closed
            } else {
                XCTFail("Expected fail-closed insecureCleartextLanUrl rejection, got \(err)")
            }
        }

        let net = AirGapNetworkController(
            initiallyHardLocked: false,
            dnsResolver: { _ in ["192.168.1.42"] }
        )
        net.setLanControlAllowed(true)
        XCTAssertThrowsError(try net.resolveAndPinMeshUrl(URL(string: "http://192.168.1.42:8443/api/mesh/pair")!)) { err in
            if case .insecureCleartextLanUrl = (err as? AirGapNetworkError) {} else {
                XCTFail("Expected AirGapNetworkError.insecureCleartextLanUrl, got \(err)")
            }
        }
        XCTAssertNil(
            ModelManagerView.extractAndValidatePairingEndpoint(from: cleartextLanQrUri),
            "ModelManagerView pairing validator must reject cleartext http://192.168.1.42:8443 LAN pairing URI fail-closed"
        )
    }

    @MainActor
    func testWave24PreFlightPairingEndpointValidatorBlocksSpoofedDomainBeforeHardwareEnrollment() async throws {
        let spoofedUri = "selfware://mesh/pair?v=1&endpoint=http://10.1.2.3.attacker.com:8888"
        XCTAssertNil(ModelManagerView.extractAndValidatePairingEndpoint(from: spoofedUri))

        let fm = FileManager.default
        let root = fm.temporaryDirectory.appendingPathComponent("sw-wave24-pair-preflight-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = root.appendingPathComponent("models", isDirectory: true)
        let vaultDir = root.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.test.wave24.preflight.\(UUID().uuidString)",
            account: "vault-key"
        )
        defer {
            _ = keychain.deleteAllHardwareKeys()
            try? fm.removeItem(at: root)
        }
        let client = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .allowPrivateLanPairing,
            maxContext: 4096,
            kvPrecision: .q4_0
        )
        defer { client.destroy() }
        let net = AirGapNetworkController(initiallyHardLocked: false)
        net.setLanControlAllowed(true)
        let store = ControlPlaneStore(
            arguments: [],
            networkController: net,
            client: client
        )
        let spoofResult = await store.pairDesktopNode(pairingUri: spoofedUri)
        if case .failure(let err) = spoofResult {
            XCTAssertTrue(
                err.localizedDescription.contains("Blocked: pairing URI is malformed or resolves outside private RFC-1918"),
                "Expected pre-flight RFC-1918 rejection message before Secure Enclave / FFI, got '\(err.localizedDescription)'"
            )
        } else {
            XCTFail("Expected spoofed 10.1.2.3.attacker.com URI to fail closed pre-flight")
        }
    }

    // MARK: - P1 #5 (M6): `ffi_panic_caught` vs `mutex_poisoned` Sweep Across All FFI Decoders

    func testP1_5_M6FfiErrorEnvelopeMapsPanicCaughtAndMutexPoisonedFlagsAndPreservesDetail() throws {
        let fm = FileManager.default
        let root = fm.temporaryDirectory.appendingPathComponent("sw-m6-ffi-err-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = root.appendingPathComponent("models", isDirectory: true)
        let vaultDir = root.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.test.m6.\(UUID().uuidString)",
            account: "vault-key"
        )
        defer {
            _ = keychain.deleteAllHardwareKeys()
            try? fm.removeItem(at: root)
        }
        let client = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .sovereignDeviceOnly,
            maxContext: 4096,
            kvPrecision: .q4_0
        )
        defer { client.destroy() }

        // 1. Boolean `panic_caught: true` (even with wrapped/custom `error_code`) maps to `.ffiPanicCaught` preserving `detail`
        let panicFlagJson = #"{"ok":false,"panic_caught":true,"error_code":"wrapped_health_err","detail":"medgemma kv slice out of bounds: index 9 >= len 4"}"#
        XCTAssertThrowsError(try SelfwareCoreClient.mapFfiErrorIfPresent(panicFlagJson, operation: "sw_mobile_health_interact_json")) { err in
            if case .ffiPanicCaught(let op, let detail) = (err as? SelfwareCoreError) {
                XCTAssertEqual(op, "sw_mobile_health_interact_json")
                XCTAssertEqual(detail, "medgemma kv slice out of bounds: index 9 >= len 4")
            } else {
                XCTFail("Expected .ffiPanicCaught, got \(err)")
            }
        }

        // 2. Streaming v2 & clinicalMath `client.decode(...)` ALSO catch `panic_caught: true` and `error_code: "ffi_panic_caught"` before domain struct decoding
        XCTAssertThrowsError(try client.decode(VoiceCommandResult.self, from: panicFlagJson, operation: "sw_mobile_voice_command_v2")) { err in
            if case .ffiPanicCaught(let op, let detail) = (err as? SelfwareCoreError) {
                XCTAssertEqual(op, "sw_mobile_voice_command_v2")
                XCTAssertEqual(detail, "medgemma kv slice out of bounds: index 9 >= len 4")
            } else {
                XCTFail("Expected .ffiPanicCaught on streaming v2 decode, got \(err)")
            }
        }

        let panicCodeJson = #"{"ok":false,"error_code":"ffi_panic_caught","detail":"unwrap on None in clinical_math"}"#
        XCTAssertThrowsError(try client.decode(ClinicalMathResponse.self, from: panicCodeJson, operation: "sw_mobile_clinical_math_json")) { err in
            if case .ffiPanicCaught(let op, let detail) = (err as? SelfwareCoreError) {
                XCTAssertEqual(op, "sw_mobile_clinical_math_json")
                XCTAssertEqual(detail, "unwrap on None in clinical_math")
            } else {
                XCTFail("Expected .ffiPanicCaught on clinicalMath decode, got \(err)")
            }
        }

        // 3. Boolean `mutex_poisoned: true` and `error_code: "mutex_poisoned"` map to `.mutexPoisoned` across health & streaming v2
        for poisonedJson in [
            #"{"ok":false,"mutex_poisoned":true,"error_code":"wrapped_lock_err","detail":"poisoned RwLock"}"#,
            #"{"ok":false,"error_code":"mutex_poisoned","error":"substrate handle mutex poisoned"}"#,
        ] {
            XCTAssertThrowsError(try SelfwareCoreClient.mapFfiErrorIfPresent(poisonedJson, operation: "sw_mobile_health_capability_json")) { err in
                if case .mutexPoisoned(let op) = (err as? SelfwareCoreError) {
                    XCTAssertEqual(op, "sw_mobile_health_capability_json")
                } else {
                    XCTFail("Expected .mutexPoisoned, got \(err)")
                }
            }
            XCTAssertThrowsError(try client.decode(VoiceCommandResult.self, from: poisonedJson, operation: "sw_mobile_voice_command_with_context_v2")) { err in
                if case .mutexPoisoned(let op) = (err as? SelfwareCoreError) {
                    XCTAssertEqual(op, "sw_mobile_voice_command_with_context_v2")
                } else {
                    XCTFail("Expected .mutexPoisoned on streaming v2 decode, got \(err)")
                }
            }
        }
    }

    // MARK: - P1 #12: All 6 UI Kits & Entry Surfaces Withhold Green `"0 B"` Until 5 Witness Conditions Hold

    @MainActor
    func testP1_12_AllSixStudioAndEntrySurfacesWithholdGreenZeroByteBadgesUntilFiveWitnessConditionsHold() {
        let darwinUnmeasuredLedger = PrivacyLedger(
            privacyMode: .sovereignDeviceOnly,
            airGapLocked: true,
            cloudBytesSent: 0,
            lanBytesSent: 0,
            cloudBytesMeasured: true,
            lanBytesMeasured: true,
            securityStatus: .measured,
            activeModels: [],
            txAccountingBasis: "unmeasured",
            osSocketPosture: "unmeasured",
            ledgerDegraded: false
        )
        let witnessedLedger = PrivacyLedger(
            privacyMode: .sovereignDeviceOnly,
            airGapLocked: true,
            cloudBytesSent: 0,
            lanBytesSent: 0,
            cloudBytesMeasured: true,
            lanBytesMeasured: true,
            securityStatus: .measured,
            activeModels: [],
            txAccountingBasis: "measured",
            osSocketPosture: "measured_zero",
            ledgerDegraded: false
        )
        let dummyWalletActions = PqSovereignWalletActions(
            onLoadIdentity: { throw SelfwareCoreError.handleDestroyed },
            onExportRecoveryKey: { _ in throw SelfwareCoreError.handleDestroyed },
            onSplitShamirShares: { _, _, _ in throw SelfwareCoreError.handleDestroyed },
            onDecodeShamirShare: { _ in throw SelfwareCoreError.handleDestroyed },
            onReconstructShamirShares: { _, _ in throw SelfwareCoreError.handleDestroyed },
            onApprovePreparedIntent: { _, _ in throw SelfwareCoreError.handleDestroyed },
            onToggleBurnableSession: { _ in throw SelfwareCoreError.handleDestroyed },
            onBurnSessionNow: { throw SelfwareCoreError.handleDestroyed },
            onShredIdentity: { _ in throw SelfwareCoreError.handleDestroyed }
        )

        // 1. Default unbacked / Darwin unmeasured -> NEVER `.verified` green and NEVER claims `"0 B CLOUD"` / `"0 B WAN"`!
        for (ledgerOpt, backed) in [(nil as PrivacyLedger?, false), (darwinUnmeasuredLedger, true), (witnessedLedger, false)] {
            let entryBadge = SovereignOsSocketEgressEvaluator.resolveHonestEgressBadge(
                ledger: ledgerOpt,
                isNativeLedgerBacked: backed,
                airGapHardLock: true
            )
            XCTAssertNotEqual(entryBadge.level, .verified)
            XCTAssertFalse(entryBadge.label.contains("MEASURED 0 B"))

            let sculptor = LiveUiSculptorCanvasView(ledger: ledgerOpt, isNativeLedgerBacked: backed, airGapHardLock: true)
            XCTAssertNotEqual(sculptor.resolvedEgressBadge.level, .verified)

            let meshLauncher = SovereignLanMeshLauncherCard(ledger: ledgerOpt, isNativeLedgerBacked: backed, airGapHardLock: true) {}
            XCTAssertNotEqual(meshLauncher.resolvedWanBadge.level, .verified)

            let pqWallet = PqSovereignWalletView(
                actions: dummyWalletActions,
                ledger: ledgerOpt,
                isNativeLedgerBacked: backed,
                airGapHardLock: true
            )
            XCTAssertNotEqual(pqWallet.resolvedEgressBadge.level, .verified)

            let hwSetup = HardwareSetupAndHumanPqView(ledger: ledgerOpt, isNativeLedgerBacked: backed, airGapHardLock: true)
            XCTAssertNotEqual(hwSetup.resolvedEgressBadge.level, .verified)

            let pqStudio = PqWalletPercolatorAndPublishView(ledger: ledgerOpt, isNativeLedgerBacked: backed, airGapHardLock: true)
            XCTAssertNotEqual(pqStudio.resolvedEgressBadge.level, .verified)
        }

        // 2. Degraded / non-zero cloud egress -> `.blocked` across all surfaces
        let leakedLedger = PrivacyLedger(
            privacyMode: .sovereignDeviceOnly,
            airGapLocked: true,
            cloudBytesSent: 64,
            lanBytesSent: 0,
            cloudBytesMeasured: true,
            lanBytesMeasured: true,
            securityStatus: .measured,
            activeModels: []
        )
        XCTAssertEqual(
            LiveUiSculptorCanvasView(ledger: leakedLedger, isNativeLedgerBacked: true, airGapHardLock: true).resolvedEgressBadge.level,
            .blocked
        )
        XCTAssertEqual(
            SovereignLanMeshLauncherCard(ledger: leakedLedger, isNativeLedgerBacked: true, airGapHardLock: true) {}.resolvedWanBadge.level,
            .blocked
        )

        // 3. Full 5-condition witness + airGapHardLock + ledger.airGapLocked -> `.verified` `"MEASURED 0 B..."`
        XCTAssertEqual(
            LiveUiSculptorCanvasView(ledger: witnessedLedger, isNativeLedgerBacked: true, airGapHardLock: true).resolvedEgressBadge.level,
            .verified
        )
        XCTAssertEqual(
            SovereignLanMeshLauncherCard(ledger: witnessedLedger, isNativeLedgerBacked: true, airGapHardLock: true) {}.resolvedWanBadge.level,
            .verified
        )
        XCTAssertEqual(
            PqSovereignWalletView(actions: dummyWalletActions, ledger: witnessedLedger, isNativeLedgerBacked: true, airGapHardLock: true).resolvedEgressBadge.level,
            .verified
        )
        XCTAssertEqual(
            HardwareSetupAndHumanPqView(ledger: witnessedLedger, isNativeLedgerBacked: true, airGapHardLock: true).resolvedEgressBadge.level,
            .verified
        )
        XCTAssertEqual(
            PqWalletPercolatorAndPublishView(ledger: witnessedLedger, isNativeLedgerBacked: true, airGapHardLock: true).resolvedEgressBadge.level,
            .verified
        )
    }

    // MARK: - P2 (All 6 iOS UI / TLS Parity Polish Invariants)

    @MainActor
    func testP2_AllSixIosUiAndTlsParityPolishInvariants() throws {
        let fm = FileManager.default
        let root = fm.temporaryDirectory.appendingPathComponent("sw-p2-polish-\(UUID().uuidString)", isDirectory: true)
        let modelsDir = root.appendingPathComponent("models", isDirectory: true)
        let vaultDir = root.appendingPathComponent("vault", isDirectory: true)
        try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
        try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)
        let keychain = SelfwareKeychainVaultKey(
            service: "design.selfware.test.p2polish.\(UUID().uuidString)",
            account: "vault-key"
        )
        defer {
            _ = keychain.deleteAllHardwareKeys()
            try? fm.removeItem(at: root)
        }
        let client = try SelfwareCoreClient(
            modelsDirectory: modelsDir,
            vaultDirectory: vaultDir,
            keychain: keychain,
            privacyMode: .sovereignDeviceOnly,
            maxContext: 4096,
            kvPrecision: .q4_0
        )
        defer { client.destroy() }

        // P2 #1: Empty/whitespace `pinnedTlsSha256Hex` (`""`, `"   "`) & malformed/empty `tls_fp` fail closed (never system-CA fallback!)
        let desktopIdentity = try Self.makeSelfSignedP256Identity(commonName: "192.168.1.42")
        let desktopSecCert = try XCTUnwrap(SecCertificateCreateWithData(nil, desktopIdentity.certDer as CFData))
        var trustOpt: SecTrust?
        XCTAssertEqual(
            SecTrustCreateWithCertificates([desktopSecCert] as CFArray, SecPolicyCreateBasicX509(), &trustOpt),
            errSecSuccess
        )
        let trust = try XCTUnwrap(trustOpt)
        for emptyOrBadPin in ["", "   ", "\t\n", "deadbeef"] {
            XCTAssertFalse(
                AirGapNetworkController.evaluatePinnedLanServerTrust(
                    trust,
                    expectedHost: "192.168.1.42",
                    pinnedTlsSha256Hex: emptyOrBadPin
                ),
                "Non-nil empty/malformed pinnedTlsSha256Hex '\(emptyOrBadPin)' MUST fail closed (false)"
            )
        }
        let net = AirGapNetworkController(initiallyHardLocked: false)
        net.setPinnedTlsCertSha256Hex("   ")
        XCTAssertEqual(net.pinnedTlsCertSha256Hex, "", "Whitespace pin must stay non-nil empty string so challenge handler fails closed")

        let pkHex = String(repeating: "a1", count: 32)
        let secHex = String(repeating: "b2", count: 32)
        let fpHex = String(MeshHexCodec.sha256Hex(try XCTUnwrap(MeshHexCodec.decodeHex(pkHex))).prefix(16))
        let validPin = MeshHexCodec.sha256Hex(desktopIdentity.certDer)
        for badTlsUri in [
            "selfware://mesh/pair?v=1&ep=https%3A%2F%2F192.168.1.42%3A8443&pk=\(pkHex)&sec=\(secHex)&fp=\(fpHex)&tls_fp=",
            "selfware://mesh/pair?v=1&ep=https%3A%2F%2F192.168.1.42%3A8443&pk=\(pkHex)&sec=\(secHex)&fp=\(fpHex)&tls_fp=%20%20",
            "selfware://mesh/pair?v=1&ep=https%3A%2F%2F192.168.1.42%3A8443&pk=\(pkHex)&sec=\(secHex)&fp=\(fpHex)&TLS_FP=bad",
            "selfware://mesh/pair?v=1&ep=https%3A%2F%2F192.168.1.42%3A8443&pk=\(pkHex)&sec=\(secHex)&fp=\(fpHex)&tls_fp=\(validPin)&tls_fp=\(validPin)",
        ] {
            XCTAssertThrowsError(
                try SelfwareCoreClient.parseMeshPairingUri(badTlsUri, unixMs: 1_700_000_050_000),
                "Expected fail-closed rejection for URI: \(badTlsUri)"
            )
            XCTAssertNil(ModelManagerView.extractAndValidatePairingEndpoint(from: badTlsUri))
        }

        // P2 #2: Reject duplicate `ep` / `endpoint` query params in both `ModelManagerView` and `parseMeshPairingUri`
        for dupEpUri in [
            "selfware://mesh/pair?v=1&ep=https%3A%2F%2F192.168.1.42%3A8443&ep=https%3A%2F%2F192.168.1.99%3A8443&pk=\(pkHex)&sec=\(secHex)&fp=\(fpHex)",
            "selfware://mesh/pair?v=1&ep=https%3A%2F%2F192.168.1.42%3A8443&endpoint=https%3A%2F%2F192.168.1.99%3A8443&pk=\(pkHex)&sec=\(secHex)&fp=\(fpHex)",
        ] {
            XCTAssertNil(
                ModelManagerView.extractAndValidatePairingEndpoint(from: dupEpUri),
                "Duplicate ep/endpoint parameters MUST return nil fail-closed"
            )
            XCTAssertThrowsError(try SelfwareCoreClient.parseMeshPairingUri(dupEpUri, unixMs: 1_700_000_050_000))
        }

        // P2 #3: Omitting `isNativeLedgerBacked` defaults fail-closed to `false` on `displayCloudBytesText` & `probeFromLiveFfiRuntime`
        let measuredRawJson = #"{"privacy_mode":0,"cloud_bytes_sent":0,"lan_bytes_sent":0,"air_gap_locked":true,"os_socket_posture":"measured_zero","tx_accounting_basis":"measured","ledger_degraded":false}"#
        let measuredValidation = StrictPrivacyLedgerValidator.decode(jsonString: measuredRawJson)
        XCTAssertEqual(
            PrivacyLedgerView.displayCloudBytesText(for: measuredValidation),
            SovereignOsSocketEgressEvaluator.unmeasuredIosSandboxBadge,
            "displayCloudBytesText must default isNativeLedgerBacked to false"
        )
        let defaultProbe = SovereignModelDoctorReport.probeFromLiveFfiRuntime(
            coreClient: client,
            modelsDirectory: modelsDir,
            airGapHardLock: true,
            isWardenSandboxEnforced: false,
            enforcedMaxLoopDepth: 4,
            osSocketPostureOverride: "measured_zero",
            txAccountingBasisOverride: "measured",
            ledgerDegradedOverride: false
        )
        XCTAssertFalse(defaultProbe.isNativeLedgerBacked)
        XCTAssertFalse(defaultProbe.isZeroEgressVerified)

        // P2 #4: `isMeasuredZeroCloudEgress` and `coordinator.airGapStatus` require `ledger.airGapLocked == true`
        let unlockedLedger = PrivacyLedger(
            privacyMode: .sovereignDeviceOnly,
            airGapLocked: false,
            cloudBytesSent: 0,
            lanBytesSent: 0,
            cloudBytesMeasured: true,
            lanBytesMeasured: true,
            securityStatus: .measured,
            activeModels: [],
            txAccountingBasis: "measured",
            osSocketPosture: "measured_zero",
            ledgerDegraded: false
        )
        XCTAssertFalse(
            SubstrateAppCoordinator.isMeasuredZeroCloudEgress(
                airGapHardLock: true,
                isNativeLedgerBacked: true,
                ledger: unlockedLedger
            ),
            "ledger.airGapLocked == false MUST prevent isMeasuredZeroCloudEgress"
        )

        // P2 #5: Negative `uidTxBytes` (`< 0`, e.g. `-1` sentinel) NEVER satisfies measured-zero `.verified`
        let lockedWitnessedLedger = PrivacyLedger(
            privacyMode: .sovereignDeviceOnly,
            airGapLocked: true,
            cloudBytesSent: 0,
            lanBytesSent: 0,
            cloudBytesMeasured: true,
            lanBytesMeasured: true,
            securityStatus: .measured,
            activeModels: [],
            txAccountingBasis: "measured",
            osSocketPosture: "measured_zero",
            ledgerDegraded: false
        )
        let negUidDirect = PrivacyLedgerView.resolveEgressAirGapStatus(
            ledger: lockedWitnessedLedger,
            airGapHardLock: true,
            sovereignLanPairingEnabled: false,
            isNativeLedgerBacked: true,
            uidTxBytes: -1
        )
        XCTAssertNotEqual(negUidDirect.heroLevel, .verified)
        XCTAssertNotEqual(negUidDirect.ledgerLevel, .verified)

        let negUidOverride = PrivacyLedgerView.resolveEgressAirGapStatus(
            ledger: lockedWitnessedLedger,
            airGapHardLock: true,
            sovereignLanPairingEnabled: false,
            isNativeLedgerBacked: true,
            rawLedgerJsonOverride: measuredRawJson,
            uidTxBytes: -1
        )
        XCTAssertNotEqual(negUidOverride.heroLevel, .verified)
        XCTAssertNotEqual(negUidOverride.ledgerLevel, .verified)

        // P2 #6: `SovereignSingularityOnboardingKit` `.verifyTenAxisDoctor` requires `isNativeLedgerBacked == true`
        let tenPassReport = SovereignModelDoctorReport(
            profileId: "ten_pass_synthetic",
            modelName: "Ten Pass",
            architectureTag: "Test",
            licenseLabel: "Apache-2.0",
            quantSummary: "Q4_0",
            runtimePlacement: "Local",
            axisResults: ModelDoctorAxis.allCases.map {
                ModelDoctorAxisResult(axis: $0, status: .passed, metricTag: "PASS", summary: "ok")
            },
            loopTelemetry: SovereignModelDoctorReport.functionGemma270mV5_1.loopTelemetry,
            circuitBreakerLedger: [],
            lastDoctorDurationSeconds: 0.15,
            doctorRunCount: 1,
            hasLiveProbeReceipt: true,
            osSocketPosture: "measured_zero",
            txAccountingBasis: "measured",
            ledgerDegraded: false,
            isNativeLedgerBacked: true
        )
        let unbackedQuestReceipt = FirstBreathEvidenceEvaluator.evaluateLiveQuestEvidence(
            for: .verifyTenAxisDoctor,
            client: client,
            airGapHardLock: true,
            isNativeLedgerBacked: false,
            latestModelDoctorReport: tenPassReport
        )
        XCTAssertFalse(unbackedQuestReceipt.verified)
        XCTAssertFalse(unbackedQuestReceipt.platformUnsupported)
    }

    func testDefaultFunctionGemmaRouterAndGsqRcoKvPrecisionFallback() throws {
        XCTAssertEqual(KvPrecision.defaultRouterModelId, "functiongemma-270m-it")
        XCTAssertEqual(KvPrecision.defaultGsqRcoFallback, .gsqQ4_0)

        let decoder = JSONDecoder()
        for alias in ["gsq_rco", "gsq-rco", "gsqrco", "rco_gsq", "gsq_q4_0", "GSQ_RCO"] {
            let json = Data("\"\(alias)\"".utf8)
            let decoded = try decoder.decode(KvPrecision.self, from: json)
            XCTAssertEqual(decoded, .gsqQ4_0, "Expected '\(alias)' to decode to .gsqQ4_0")
            XCTAssertEqual(KvPrecision.resolveOrGsqRcoFallback(alias), .gsqQ4_0)
        }

        XCTAssertEqual(KvPrecision.resolveOrGsqRcoFallback(nil), .gsqQ4_0)
        XCTAssertEqual(KvPrecision.resolveOrGsqRcoFallback(""), .gsqQ4_0)
        XCTAssertEqual(KvPrecision.resolveOrGsqRcoFallback("   "), .gsqQ4_0)
        XCTAssertEqual(KvPrecision.resolveOrGsqRcoFallback("unknown"), .gsqQ4_0)
        XCTAssertEqual(KvPrecision.resolveOrGsqRcoFallback("rotated_q4_0"), .rotatedQ4_0)
        XCTAssertEqual(KvPrecision.resolveOrGsqRcoFallback("turboquant_k3v2"), .turboQuantK3V2)
    }

    // MARK: - Minimal ASN.1 DER Self-Signed P-256 X.509 v3 Certificate Helper

    private static func derEncodeLength(_ length: Int) -> [UInt8] {
        if length < 0x80 {
            return [UInt8(length)]
        }
        var bytes: [UInt8] = []
        var rem = length
        while rem > 0 {
            bytes.insert(UInt8(rem & 0xFF), at: 0)
            rem >>= 8
        }
        return [0x80 | UInt8(bytes.count)] + bytes
    }

    private static func derTlv(tag: UInt8, content: [UInt8]) -> [UInt8] {
        [tag] + derEncodeLength(content.count) + content
    }

    private static func makeSelfSignedP256Identity(
        commonName: String
    ) throws -> (certDer: Data, spkiDer: Data, rawX963PublicKey: Data) {
        let key = P256.Signing.PrivateKey()
        let versionExplicit = derTlv(tag: 0xA0, content: [0x02, 0x01, 0x02]) // X.509 v3 (2)
        var serialRaw = [UInt8](repeating: 0, count: 16)
        for i in 0..<16 {
            serialRaw[i] = UInt8.random(in: 1...127)
        }
        let serialTlv = derTlv(tag: 0x02, content: serialRaw)
        // ecdsa-with-SHA256 OID 1.2.840.10045.4.3.2
        let sigAlgTlv: [UInt8] = [0x30, 0x0A, 0x06, 0x08, 0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x02]
        let cnBytes = Array(commonName.utf8)
        let cnAttrTypeAndVal = derTlv(
            tag: 0x30,
            content: [0x06, 0x03, 0x55, 0x04, 0x03] + derTlv(tag: 0x0C, content: cnBytes)
        )
        let nameTlv = derTlv(tag: 0x30, content: derTlv(tag: 0x31, content: cnAttrTypeAndVal))
        let notBefore = derTlv(tag: 0x17, content: Array("250101000000Z".utf8))
        let notAfter = derTlv(tag: 0x17, content: Array("350101000000Z".utf8))
        let validityTlv = derTlv(tag: 0x30, content: notBefore + notAfter)
        let spkiData = key.publicKey.derRepresentation
        let spkiBytes = Array(spkiData)

        let tbsBytes = derTlv(
            tag: 0x30,
            content: versionExplicit + serialTlv + sigAlgTlv + nameTlv + validityTlv + nameTlv + spkiBytes
        )
        let sigDer = Array(try key.signature(for: Data(tbsBytes)).derRepresentation)
        let sigBitString = derTlv(tag: 0x03, content: [0x00] + sigDer)
        let certBytes = derTlv(tag: 0x30, content: tbsBytes + sigAlgTlv + sigBitString)
        return (
            certDer: Data(certBytes),
            spkiDer: spkiData,
            rawX963PublicKey: key.publicKey.x963Representation
        )
    }
}
