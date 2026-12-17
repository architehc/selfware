import SelfwareCoreBridge
import SwiftUI

/// Live sovereign Privacy Ledger view displaying zero-egress accounting, Air-Gap Hard Lock,
/// SHA-256 verified active models, 4-bit `RotatedQ4_0` KV telemetry, and optional Sovereign LAN pairing.
public struct PrivacyLedgerView: View {
    public let ledger: PrivacyLedger
    @Binding public var airGapHardLock: Bool
    @Binding public var sovereignLanPairingEnabled: Bool
    public let deviceConditions: DeviceConditionMonitor?
    public let isNativeLedgerBacked: Bool
    public let vaultKeyBackedByKeychain: Bool?
    public let measuredKeychainAccessibleClass: String?
    public let measuredBackupExcluded: Bool?
    public let measuredFallbackFileModeOctal: Int?
    public let vaultCipherAttested: String?
    public let socketTelemetry: SocketTelemetrySnapshot?
    public let onRefresh: () -> Void
    public let onPrivacyModeChanged: (PrivacyMode) -> Void

    public init(
        ledger: PrivacyLedger,
        airGapHardLock: Binding<Bool>,
        sovereignLanPairingEnabled: Binding<Bool>,
        deviceConditions: DeviceConditionMonitor? = nil,
        isNativeLedgerBacked: Bool = true,
        vaultKeyBackedByKeychain: Bool? = nil,
        measuredKeychainAccessibleClass: String? = nil,
        measuredBackupExcluded: Bool? = nil,
        measuredFallbackFileModeOctal: Int? = nil,
        vaultCipherAttested: String? = nil,
        socketTelemetry: SocketTelemetrySnapshot? = nil,
        onRefresh: @escaping () -> Void,
        onPrivacyModeChanged: @escaping (PrivacyMode) -> Void
    ) {
        self.ledger = ledger
        self._airGapHardLock = airGapHardLock
        self._sovereignLanPairingEnabled = sovereignLanPairingEnabled
        self.deviceConditions = deviceConditions
        self.isNativeLedgerBacked = isNativeLedgerBacked
        self.vaultKeyBackedByKeychain = vaultKeyBackedByKeychain
        self.measuredKeychainAccessibleClass = measuredKeychainAccessibleClass
        self.measuredBackupExcluded = measuredBackupExcluded
        self.measuredFallbackFileModeOctal = measuredFallbackFileModeOctal
        self.vaultCipherAttested = vaultCipherAttested
        self.socketTelemetry = socketTelemetry
        self.onRefresh = onRefresh
        self.onPrivacyModeChanged = onPrivacyModeChanged
    }

    public var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                phiPrivacyGuardianHeader
                egressCounterCard
                airGapControlCard
                if let deviceConditions {
                    DeviceConditionsCard(monitor: deviceConditions)
                }
                kvTelemetryCard
                verifiedModelsCard
                vaultSecurityCard
            }
            .selfwareCenteredColumn(maxWidth: SelfwareMetrics.wideContentMaxWidth)
            .padding(16)
        }
        .background(SelfwarePalette.canvas.ignoresSafeArea())
        .navigationTitle("Privacy Ledger")
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                Button {
                    SelfwareHaptics.tap()
                    deviceConditions?.refresh()
                    onRefresh()
                } label: {
                    Label("Refresh Ledger", systemImage: "arrow.clockwise")
                }
                .higTouchTarget()
                .accessibilityLabel("Refresh Privacy Ledger")
                .accessibilityIdentifier("sw.privacy.refresh")
            }
        }
    }

    // MARK: - Phi Privacy Guardian Header

    private var phiPrivacyGuardianHeader: some View {
        HStack(spacing: 14) {
            PhiMascotView(
                mood: .guard,
                viseme: .rest,
                isListening: false,
                isSpeaking: false,
                audioLevel: 0.0,
                style: .compact,
                size: 56
            )

            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 6) {
                    Circle()
                        .fill(PhiMood.guard.spec.accentColor)
                        .frame(width: 8, height: 8)
                    Text(PhiMood.guard.spec.statusText)
                        .font(SelfwareTypography.monoBadge)
                        .foregroundStyle(PhiMood.guard.spec.accentColor)
                }
                Text("Sovereign Air-Gap Shield")
                    .font(SelfwareTypography.cardTitle)
                    .foregroundStyle(SelfwarePalette.textPrimary)
                Text(
                    airGapHardLock
                        ? "Zero cloud egress enforced. Voice, apps, and vault records stay encrypted on-device."
                        : "Local LAN pairing enabled. Cloud egress remains disabled."
                )
                .font(SelfwareTypography.bodySecondary)
                .foregroundStyle(SelfwarePalette.textSecondary)
                .fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: 0)
        }
        .selfwareCard(
            background: SelfwarePalette.panel,
            borderColor: PhiMood.guard.spec.accentColor.opacity(0.45),
            lineWidth: 1.2
        )
    }

    // MARK: - Egress Counter (AGENTS.md Rule 3 & P0 #4 / P1 #7: Fail-Closed & Separate OS vs App Socket Accounting)

    public static func formatMeasuredLedgerBytes(
        _ bytes: UInt64,
        measured: Bool,
        securityStatus: LedgerSecurityStatus
    ) -> String {
        guard measured, securityStatus == .measured else {
            return "UNKNOWN / BLOCKED"
        }
        return formatByteCount(bytes)
    }

    public static func resolvePreflightSecurityBadge(
        _ report: SeekerTxPreflightReport
    ) -> TelemetryBadgeResolution {
        switch report.securityVerdict {
        case .safe:
            return TelemetryBadgeResolution(label: "SAFE", level: .verified)
        case .warn:
            return TelemetryBadgeResolution(label: "WARNING", level: .partial)
        case .block:
            return TelemetryBadgeResolution(label: "BLOCKED", level: .blocked)
        case .unknownBlocked:
            return TelemetryBadgeResolution(label: "UNKNOWN / BLOCKED", level: .blocked)
        }
    }

    private var egressCounterCard: some View {
        let failClosed = ledger.isFailClosedBlocked
        let isZeroCloud = !failClosed && ledger.cloudBytesSent == 0
        let uidTxBytes = deviceConditions?.snapshot.uidTxBytes
        let airGapStatus: AirGapStatusState = {
            if failClosed {
                return AirGapStatusState(
                    heroLabel: "UNKNOWN / BLOCKED",
                    heroLevel: .blocked,
                    ledgerLabel: "UNKNOWN / BLOCKED",
                    ledgerLevel: .blocked
                )
            }
            return SubstrateAppCoordinator.resolveAirGapStatus(
                airGapHardLock: airGapHardLock,
                sovereignLanPairingEnabled: sovereignLanPairingEnabled,
                cloudBytesSent: ledger.cloudBytesSent,
                lanBytesSent: ledger.lanBytesSent + (socketTelemetry?.lanTxBytes ?? 0),
                uidTxBytes: uidTxBytes,
                hasLiveLedger: isNativeLedgerBacked
            )
        }()

        let cloudDisplay = Self.formatMeasuredLedgerBytes(
            ledger.cloudBytesSent,
            measured: ledger.cloudBytesMeasured,
            securityStatus: ledger.securityStatus
        )
        let lanDisplay = Self.formatMeasuredLedgerBytes(
            ledger.lanBytesSent,
            measured: ledger.lanBytesMeasured,
            securityStatus: ledger.securityStatus
        )

        return VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text("EGRESS ACCOUNTING")
                    .font(SelfwareTypography.sectionLabel)
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer()
                HonestStatusBadge(airGapStatus.ledgerLabel, level: airGapStatus.ledgerLevel)
                    .accessibilityIdentifier("sw.privacy.airGapBadge")
            }

            HStack(alignment: .firstTextBaseline) {
                Text("Cloud Bytes Sent")
                    .font(SelfwareTypography.body.weight(.medium))
                    .foregroundStyle(SelfwarePalette.textSecondary)
                Spacer()
                Text(cloudDisplay)
                    .font(failClosed ? SelfwareTypography.monoBadge : SelfwareTypography.monoMetric)
                    .monospacedDigit()
                    .foregroundStyle(
                        failClosed
                            ? SelfwarePalette.statusBlocked
                            : (isZeroCloud
                                ? (isNativeLedgerBacked ? SelfwarePalette.statusVerified : SelfwarePalette.statusPartial)
                                : SelfwarePalette.statusBlocked)
                    )
                    .accessibilityIdentifier("sw.privacy.cloudBytes")
            }
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("sw.privacy.cloudBytesRow")

            HStack(alignment: .firstTextBaseline) {
                Text("Core Mesh LAN Bytes")
                    .font(SelfwareTypography.bodySecondary)
                    .foregroundStyle(SelfwarePalette.textSecondary)
                Spacer()
                Text(lanDisplay)
                    .font(SelfwareTypography.monoBadge)
                    .monospacedDigit()
                    .foregroundStyle(failClosed ? SelfwarePalette.statusBlocked : SelfwarePalette.textPrimary)
            }

            if let sock = socketTelemetry {
                HStack(alignment: .firstTextBaseline) {
                    Text("App Socket LAN TX / RX")
                        .font(SelfwareTypography.bodySecondary)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                    Spacer()
                    Text("\(formatBytes(sock.lanTxBytes)) TX · \(formatBytes(sock.lanRxBytes)) RX")
                        .font(SelfwareTypography.monoCode.weight(.semibold))
                        .monospacedDigit()
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .accessibilityIdentifier("sw.privacy.socketLanBytes")
                }

                HStack(alignment: .firstTextBaseline) {
                    Text("App Model Download RX")
                        .font(SelfwareTypography.bodySecondary)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                    Spacer()
                    Text(formatBytes(sock.modelDownloadRxBytes))
                        .font(SelfwareTypography.monoCode.weight(.semibold))
                        .monospacedDigit()
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .accessibilityIdentifier("sw.privacy.socketDownloadBytes")
                }

                HStack(alignment: .firstTextBaseline) {
                    Text("App Gatekeeper Blocks")
                        .font(SelfwareTypography.bodySecondary)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                    Spacer()
                    let totalBlocks = ledger.egressBlocks + sock.blockedRequests
                    Text("\(totalBlocks) blocked · \(sock.cancelledTasks) aborted · \(sock.activeTaskCount) active")
                        .font(SelfwareTypography.monoCode)
                        .monospacedDigit()
                        .foregroundStyle(totalBlocks > 0 ? SelfwarePalette.statusPartial : SelfwarePalette.textMuted)
                        .accessibilityIdentifier("sw.privacy.socketBlocks")
                }
            }

            HStack(alignment: .firstTextBaseline) {
                Text("OS UID TX Bytes")
                    .font(SelfwareTypography.bodySecondary)
                    .foregroundStyle(SelfwarePalette.textSecondary)
                Spacer()
                if let uidTxBytes, uidTxBytes >= 0 {
                    Text(formatBytes(UInt64(uidTxBytes)))
                        .font(SelfwareTypography.monoBadge)
                        .monospacedDigit()
                        .foregroundStyle(uidTxBytes == 0 ? SelfwarePalette.statusVerified : SelfwarePalette.statusBlocked)
                        .accessibilityIdentifier("sw.privacy.uidTxBytes")
                } else {
                    Text("UNMEASURED (No iOS UID API)")
                        .font(SelfwareTypography.monoCode.weight(.semibold))
                        .foregroundStyle(SelfwarePalette.statusPartial)
                        .accessibilityIdentifier("sw.privacy.uidTxBytes")
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("sw.privacy.uidTxBytesRow")

            if let ts = ledger.lastAuditTimestamp {
                Text("Last Rust FFI Audit: \(ts)")
                    .font(SelfwareTypography.monoCode)
                    .foregroundStyle(SelfwarePalette.textMuted)
            }
        }
        .selfwareCard()
    }

    // MARK: - Air-Gap Hard Lock & Sovereign LAN Pairing

    private var airGapControlCard: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("NETWORK ISOLATION")
                .font(SelfwareTypography.sectionLabel)
                .foregroundStyle(SelfwarePalette.textMuted)

            Toggle(isOn: Binding(
                get: { airGapHardLock },
                set: { newValue in
                    SelfwareHaptics.selection()
                    airGapHardLock = newValue
                    if newValue {
                        sovereignLanPairingEnabled = false
                        onPrivacyModeChanged(.sovereignDeviceOnly)
                    } else {
                        onPrivacyModeChanged(sovereignLanPairingEnabled ? .allowPrivateLanPairing : .sovereignDeviceOnly)
                    }
                }
            )) {
                VStack(alignment: .leading, spacing: 4) {
                    Text("Air-Gap Hard Lock")
                        .font(SelfwareTypography.cardTitle)
                        .foregroundStyle(SelfwarePalette.textPrimary)
                    Text("Keeps all inference and storage strictly on-device. Disables downloads and LAN pairing.")
                        .font(SelfwareTypography.bodySecondary)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                }
            }
            .frame(minHeight: SelfwareMetrics.minTouchTarget)
            .tint(SelfwarePalette.statusVerified)
            .accessibilityIdentifier("sw.privacy.airGapToggle")

            Divider().background(SelfwarePalette.hairline)

            Toggle(isOn: Binding(
                get: { sovereignLanPairingEnabled && !airGapHardLock },
                set: { newValue in
                    SelfwareHaptics.selection()
                    if newValue {
                        airGapHardLock = false
                        sovereignLanPairingEnabled = true
                        onPrivacyModeChanged(.allowPrivateLanPairing)
                    } else {
                        sovereignLanPairingEnabled = false
                        onPrivacyModeChanged(.sovereignDeviceOnly)
                    }
                }
            )) {
                VStack(alignment: .leading, spacing: 4) {
                    Text("Sovereign LAN Pairing")
                        .font(SelfwareTypography.cardTitle)
                        .foregroundStyle(SelfwarePalette.textPrimary)
                    Text("Private RFC-1918 mTLS sync with your desktop workstation. Never uses cloud servers.")
                        .font(SelfwareTypography.bodySecondary)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                }
            }
            .frame(minHeight: SelfwareMetrics.minTouchTarget)
            .disabled(airGapHardLock)
            .tint(SelfwarePalette.phiAmber)
            .accessibilityIdentifier("sw.privacy.lanToggle")
        }
        .selfwareCard()
    }

    // MARK: - 4-bit RotatedQ4_0 GPU KV Cache Telemetry

    public struct TelemetryBadgeResolution: Equatable, Sendable {
        public let label: String
        public let level: HonestStatusBadge.Level
    }

    public static func resolveKvTelemetryBadge(_ precision: KvPrecision?) -> TelemetryBadgeResolution {
        switch precision {
        case .none:
            return TelemetryBadgeResolution(label: "KV UNMEASURED", level: .partial)
        case .some(.rotatedQ4_0):
            return TelemetryBadgeResolution(label: "4-BIT FWHT ACTIVE", level: .verified)
        case .some(.rotatedQ4K2V):
            return TelemetryBadgeResolution(label: "K4/V2 TURBOQUANT", level: .info)
        case .some(.q4_0):
            return TelemetryBadgeResolution(label: "4-BIT Q4_0", level: .info)
        case .some(.gsqQ4_0):
            return TelemetryBadgeResolution(label: "4-BIT GSQ Q4_0", level: .info)
        case .some(let prec):
            return TelemetryBadgeResolution(label: prec.label, level: .info)
        }
    }

    public static let attestedSwmvAes256Gcm = "SWMV-AES-256-GCM"

    public static func parseVaultCipherAttested(fromJson rawJson: String) -> String? {
        guard let data = rawJson.data(using: .utf8),
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        else {
            return nil
        }
        let raw = (obj["vault_cipher_attested"] as? String) ?? (obj["vaultCipherAttested"] as? String)
        let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return trimmed.isEmpty ? nil : trimmed
    }

    public static func resolveVaultSecurityBadge(
        _ vaultEncrypted: Bool?,
        vaultCipherAttested: String? = nil
    ) -> TelemetryBadgeResolution {
        switch vaultEncrypted {
        case .some(true):
            let cleaned = vaultCipherAttested?.trimmingCharacters(in: .whitespacesAndNewlines)
            if cleaned == attestedSwmvAes256Gcm {
                return TelemetryBadgeResolution(label: "AES-256-GCM", level: .verified)
            }
            return TelemetryBadgeResolution(label: "ENCRYPTED", level: .partial)
        case .some(false):
            return TelemetryBadgeResolution(label: "UNENCRYPTED", level: .blocked)
        case .none:
            return TelemetryBadgeResolution(label: "UNMEASURED", level: .partial)
        }
    }

    public static func formatKvPrecisionRow(_ precision: KvPrecision?) -> String {
        precision?.label ?? "UNMEASURED"
    }

    public static func formatKvCacheBytesRow(_ bytes: UInt64?) -> String {
        bytes.map(formatByteCount) ?? "UNMEASURED"
    }

    public static func formatKvCompressionRow(
        _ ratio: Double?,
        precision: KvPrecision? = nil
    ) -> String {
        guard let ratio, ratio.isFinite else { return "UNMEASURED" }
        switch precision {
        case .some(.rotatedQ4_0), .some(.q4_0):
            return String(format: "%.2fx (18B / 32-elem block)", ratio)
        default:
            return String(format: "%.2fx", ratio)
        }
    }

    private var kvTelemetryCard: some View {
        let kvBadge = Self.resolveKvTelemetryBadge(ledger.kvPrecision)
        return VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text("GPU KV CACHE")
                    .font(SelfwareTypography.sectionLabel)
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer()
                HonestStatusBadge(kvBadge.label, level: kvBadge.level)
            }

            telemetryRow("KV Precision", value: Self.formatKvPrecisionRow(ledger.kvPrecision))
            telemetryRow("Allocated GPU KV", value: Self.formatKvCacheBytesRow(ledger.kvCacheBytes))
            telemetryRow(
                "Compression vs F16",
                value: Self.formatKvCompressionRow(ledger.kvCompressionRatio, precision: ledger.kvPrecision)
            )
        }
        .selfwareCard()
    }

    // MARK: - Active SHA-256 Verified Models

    private var verifiedModelsCard: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("ACTIVE VERIFIED MODELS")
                .font(SelfwareTypography.sectionLabel)
                .foregroundStyle(SelfwarePalette.textMuted)

            if ledger.activeModels.isEmpty {
                VStack(alignment: .leading, spacing: 6) {
                    Text("No verified GGUF weights loaded.")
                        .font(SelfwareTypography.body)
                        .foregroundStyle(SelfwarePalette.textPrimary)
                    Text("Install local models in the Models tab to enable neural inference.")
                        .font(SelfwareTypography.bodySecondary)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                }
            } else {
                ForEach(ledger.activeModels) { model in
                    VStack(alignment: .leading, spacing: 6) {
                        HStack {
                            Text(model.name)
                                .font(SelfwareTypography.body.weight(.semibold))
                                .foregroundStyle(SelfwarePalette.textPrimary)
                            Spacer()
                            HonestStatusBadge(
                                model.sha256Verified ? "SHA-256 VERIFIED" : "UNVERIFIED",
                                level: model.sha256Verified ? .verified : .blocked
                            )
                        }
                        Text("\(model.filename) · \(model.quantization) · \(formatBytes(model.sizeBytes))")
                            .font(SelfwareTypography.monoCode)
                            .foregroundStyle(SelfwarePalette.textSecondary)
                        if !model.sha256.isEmpty {
                            Text("sha256: \(model.sha256.prefix(24))…")
                                .font(SelfwareTypography.monoCode)
                                .foregroundStyle(SelfwarePalette.textMuted)
                        }
                    }
                    .selfwareCard(background: SelfwarePalette.panelAlt, padding: 12)
                }
            }
        }
        .selfwareCard()
    }

    // MARK: - Vault & Keychain Attestation

    public static func resolveKeychainProtectionBadge(
        _ backed: Bool?,
        measuredKeychainAccessibleClass: String? = nil,
        measuredFallbackFileModeOctal: Int? = nil
    ) -> TelemetryBadgeResolution {
        switch backed {
        case .some(true):
            let cleaned = measuredKeychainAccessibleClass?
                .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            guard !cleaned.isEmpty else {
                return TelemetryBadgeResolution(label: "UNMEASURED", level: .partial)
            }
            let level: HonestStatusBadge.Level =
                cleaned == "AfterFirstUnlockThisDeviceOnly"
                || cleaned == "WhenUnlockedThisDeviceOnly"
                || cleaned == "WhenPasscodeSetThisDeviceOnly"
                ? .verified
                : .partial
            return TelemetryBadgeResolution(label: cleaned, level: level)
        case .some(false):
            guard let mode = measuredFallbackFileModeOctal else {
                return TelemetryBadgeResolution(label: "UNMEASURED", level: .partial)
            }
            let masked = mode & 0o777
            let octal = String(format: "%04o", masked)
            let level: HonestStatusBadge.Level = (masked & 0o077) == 0 ? .info : .blocked
            return TelemetryBadgeResolution(
                label: "Dev File Fallback (\(octal), Not Keychain)",
                level: level
            )
        case .none:
            return TelemetryBadgeResolution(label: "UNMEASURED", level: .partial)
        }
    }

    public static func resolveKeychainProtectionLabel(
        _ backed: Bool?,
        measuredKeychainAccessibleClass: String? = nil,
        measuredFallbackFileModeOctal: Int? = nil
    ) -> String {
        resolveKeychainProtectionBadge(
            backed,
            measuredKeychainAccessibleClass: measuredKeychainAccessibleClass,
            measuredFallbackFileModeOctal: measuredFallbackFileModeOctal
        ).label
    }

    public static func resolveBackupExclusionBadge(
        _ backed: Bool?,
        measuredBackupExcluded: Bool? = nil
    ) -> TelemetryBadgeResolution {
        guard let backed, let excluded = measuredBackupExcluded else {
            return TelemetryBadgeResolution(label: "UNMEASURED", level: .partial)
        }
        if backed {
            return excluded
                ? TelemetryBadgeResolution(label: "Disabled (Excluded)", level: .verified)
                : TelemetryBadgeResolution(label: "Enabled (Not Excluded)", level: .blocked)
        } else {
            return excluded
                ? TelemetryBadgeResolution(label: "Local File Backup Excluded", level: .info)
                : TelemetryBadgeResolution(label: "Local File NOT Backup Excluded", level: .blocked)
        }
    }

    public static func resolveBackupExclusionLabel(
        _ backed: Bool?,
        measuredBackupExcluded: Bool? = nil
    ) -> String {
        resolveBackupExclusionBadge(
            backed,
            measuredBackupExcluded: measuredBackupExcluded
        ).label
    }

    private var vaultSecurityCard: some View {
        let vaultBadge = Self.resolveVaultSecurityBadge(
            ledger.vaultEncrypted,
            vaultCipherAttested: vaultCipherAttested
        )
        let protectionBadge = Self.resolveKeychainProtectionBadge(
            vaultKeyBackedByKeychain,
            measuredKeychainAccessibleClass: measuredKeychainAccessibleClass,
            measuredFallbackFileModeOctal: measuredFallbackFileModeOctal
        )
        let backupBadge = Self.resolveBackupExclusionBadge(
            vaultKeyBackedByKeychain,
            measuredBackupExcluded: measuredBackupExcluded
        )
        return VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text("ENCRYPTED VAULT & KEYCHAIN")
                    .font(SelfwareTypography.sectionLabel)
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer()
                HonestStatusBadge(vaultBadge.label, level: vaultBadge.level)
            }
            HStack {
                Text("Keychain Protection")
                    .font(SelfwareTypography.bodySecondary)
                    .foregroundStyle(SelfwarePalette.textSecondary)
                Spacer()
                HonestStatusBadge(protectionBadge.label, level: protectionBadge.level)
                    .accessibilityIdentifier("sw.privacy.keychainProtectionBadge")
            }
            HStack {
                Text("iCloud Keychain / Backup")
                    .font(SelfwareTypography.bodySecondary)
                    .foregroundStyle(SelfwarePalette.textSecondary)
                Spacer()
                HonestStatusBadge(backupBadge.label, level: backupBadge.level)
                    .accessibilityIdentifier("sw.privacy.backupExclusionBadge")
            }
        }
        .selfwareCard()
    }

    private func telemetryRow(_ key: String, value: String) -> some View {
        HStack {
            Text(key)
                .font(SelfwareTypography.bodySecondary)
                .foregroundStyle(SelfwarePalette.textSecondary)
            Spacer()
            Text(value)
                .font(SelfwareTypography.monoCode.weight(.medium))
                .monospacedDigit()
                .foregroundStyle(SelfwarePalette.textPrimary)
        }
    }

    private func formatBytes(_ bytes: UInt64) -> String {
        Self.formatByteCount(bytes)
    }

    private static func formatByteCount(_ bytes: UInt64) -> String {
        if bytes == 0 { return "0 B" }
        let formatter = ByteCountFormatter()
        formatter.allowedUnits = [.useBytes, .useKB, .useMB, .useGB]
        formatter.countStyle = .binary
        return formatter.string(fromByteCount: Int64(min(bytes, UInt64(Int64.max))))
    }
}

/// Real-world hardware & OS condition card inspecting Biometrics, Camera, GPS, Battery/Thermal,
/// and Network Path strictly on-device with zero unsolicited permission prompts or network egress.
public struct DeviceConditionsCard: View {
    @ObservedObject public var monitor: DeviceConditionMonitor

    public init(monitor: DeviceConditionMonitor) {
        self.monitor = monitor
    }

    public var body: some View {
        let snap = monitor.snapshot
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text("DEVICE CONDITIONS")
                    .font(SelfwareTypography.sectionLabel)
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer()
                Button {
                    SelfwareHaptics.tap()
                    monitor.refresh()
                } label: {
                    Text("Refresh")
                        .font(SelfwareTypography.monoBadge)
                        .foregroundStyle(SelfwarePalette.phiAmber)
                        .padding(.horizontal, 10)
                        .higTouchTarget()
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("sw.deviceConditions.refresh")
            }

            conditionRow(
                id: "biometrics",
                title: "Biometrics",
                value: "\(snap.biometrics.biometryTypeLabel) · \(snap.biometrics.lastOutcome)",
                availability: snap.biometrics.availability,
                actionLabel: "Verify",
                action: { monitor.authenticateBiometrics() }
            )

            conditionRow(
                id: "camera",
                title: "Camera",
                value: "\(snap.camera.deviceCount) device(s) · \(snap.camera.authorizationLabel)",
                availability: snap.camera.availability,
                actionLabel: "Probe",
                action: { monitor.requestCameraProbe() }
            )

            conditionRow(
                id: "location",
                title: "GPS (On-Device)",
                value: "\(snap.location.formattedCoordinates) · \(snap.location.authorizationLabel)",
                availability: snap.location.availability,
                actionLabel: "Locate",
                action: { monitor.requestSingleLocation() }
            )

            conditionRow(
                id: "batteryThermal",
                title: "Battery & Thermal",
                value: snap.batteryThermal.formattedSummary,
                availability: snap.batteryThermal.availability,
                actionLabel: nil,
                action: nil
            )

            conditionRow(
                id: "network",
                title: "Network Path",
                value: snap.network.formattedSummary,
                availability: snap.network.availability,
                actionLabel: nil,
                action: nil
            )
        }
        .selfwareCard()
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("sw.deviceConditionsCard")
    }

    private func conditionRow(
        id: String,
        title: String,
        value: String,
        availability: DeviceConditionAvailability,
        actionLabel: String?,
        action: (() -> Void)?
    ) -> some View {
        HStack(alignment: .center, spacing: 10) {
            VStack(alignment: .leading, spacing: 3) {
                Text(title)
                    .font(SelfwareTypography.bodySecondary.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textSecondary)
                Text(value)
                    .font(SelfwareTypography.monoCode)
                    .foregroundStyle(SelfwarePalette.textPrimary)
                    .accessibilityIdentifier("sw.deviceCondition.\(id).value")
            }
            Spacer(minLength: 8)
            HonestStatusBadge(availability.badgeLabel, level: badgeLevel(for: availability))
            if let actionLabel, let action {
                Button {
                    SelfwareHaptics.tap()
                    action()
                } label: {
                    Text(actionLabel)
                        .font(SelfwareTypography.monoBadge)
                        .frame(minHeight: SelfwareMetrics.minTouchTarget - 8)
                }
                .buttonStyle(.bordered)
                .tint(SelfwarePalette.phiAmber)
                .accessibilityIdentifier("sw.deviceCondition.\(id).action")
            }
        }
        .padding(.vertical, 4)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("sw.deviceCondition.\(id)")
    }

    private func badgeLevel(for availability: DeviceConditionAvailability) -> HonestStatusBadge.Level {
        switch availability {
        case .verified: return .verified
        case .available: return .info
        case .simulated: return .info
        case .permissionRequired: return .partial
        case .unavailable, .denied: return .blocked
        }
    }
}
