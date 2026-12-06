import SelfwareCoreBridge
import SwiftUI

/// Live sovereign Privacy Ledger view displaying zero-egress accounting, Air-Gap Hard Lock,
/// SHA-256 verified active models, 4-bit `RotatedQ4_0` KV telemetry, and optional Sovereign LAN pairing.
public struct PrivacyLedgerView: View {
    public let ledger: PrivacyLedger
    @Binding public var airGapHardLock: Bool
    @Binding public var sovereignLanPairingEnabled: Bool
    public let onRefresh: () -> Void
    public let onPrivacyModeChanged: (PrivacyMode) -> Void

    public init(
        ledger: PrivacyLedger,
        airGapHardLock: Binding<Bool>,
        sovereignLanPairingEnabled: Binding<Bool>,
        onRefresh: @escaping () -> Void,
        onPrivacyModeChanged: @escaping (PrivacyMode) -> Void
    ) {
        self.ledger = ledger
        self._airGapHardLock = airGapHardLock
        self._sovereignLanPairingEnabled = sovereignLanPairingEnabled
        self.onRefresh = onRefresh
        self.onPrivacyModeChanged = onPrivacyModeChanged
    }

    public var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                phiPrivacyGuardianHeader
                egressCounterCard
                airGapControlCard
                kvTelemetryCard
                verifiedModelsCard
                vaultSecurityCard
            }
            .padding(16)
        }
        .background(SelfwarePalette.canvas.ignoresSafeArea())
        .navigationTitle("Privacy Ledger")
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                Button(action: onRefresh) {
                    Label("Refresh Ledger", systemImage: "arrow.clockwise")
                }
                .accessibilityLabel("Refresh Privacy Ledger")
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
                size: 62
            )

            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 6) {
                    Circle()
                        .fill(PhiMood.guard.spec.accentColor)
                        .frame(width: 7, height: 7)
                    Text(PhiMood.guard.spec.statusText.uppercased())
                        .font(.caption.monospaced().weight(.bold))
                        .foregroundStyle(PhiMood.guard.spec.accentColor)
                }
                Text("Sovereign Air-Gap Shield")
                    .font(.headline)
                    .foregroundStyle(SelfwarePalette.textPrimary)
                Text(
                    airGapHardLock
                        ? "Zero cloud egress enforced. All voice transcripts, micro-apps, and vault records stay encrypted on-device."
                        : "Local LAN pairing enabled. Cloud egress remains permanently disabled."
                )
                .font(.caption)
                .foregroundStyle(SelfwarePalette.textSecondary)
                .fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: 0)
        }
        .padding(14)
        .background(SelfwarePalette.panel)
        .overlay(
            RoundedRectangle(cornerRadius: 14)
                .strokeBorder(PhiMood.guard.spec.accentColor.opacity(0.45), lineWidth: 1.2)
        )
        .clipShape(RoundedRectangle(cornerRadius: 14))
    }

    // MARK: - Egress Counter (AGENTS.md Rule 3: Honest Status Only)

    private var egressCounterCard: some View {
        let isZeroCloud = ledger.cloudBytesSent == 0
        let statusLabel: String
        let statusLevel: HonestStatusBadge.Level
        if isZeroCloud && airGapHardLock && ledger.lanBytesSent == 0 {
            statusLabel = "AIR-GAP VERIFIED"
            statusLevel = .verified
        } else if isZeroCloud && sovereignLanPairingEnabled {
            statusLabel = "LOCAL LAN ONLY"
            statusLevel = .info
        } else if isZeroCloud {
            statusLabel = "ZERO CLOUD EGRESS"
            statusLevel = .partial
        } else {
            statusLabel = "UNEXPECTED EGRESS"
            statusLevel = .blocked
        }

        return VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("EGRESS ACCOUNTING")
                    .font(.caption.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer()
                HonestStatusBadge(statusLabel, level: statusLevel)
            }

            HStack(alignment: .firstTextBaseline) {
                Text("Cloud Bytes Sent:")
                    .font(.headline)
                    .foregroundStyle(SelfwarePalette.textSecondary)
                Spacer()
                Text(formatBytes(ledger.cloudBytesSent))
                    .font(.title2.monospaced().weight(.bold))
                    .monospacedDigit()
                    .foregroundStyle(isZeroCloud ? SelfwarePalette.statusVerified : SelfwarePalette.statusBlocked)
            }
            .accessibilityElement(children: .combine)
            .accessibilityLabel("Cloud Bytes Sent: \(formatBytes(ledger.cloudBytesSent))")

            HStack(alignment: .firstTextBaseline) {
                Text("Private LAN Bytes Sent:")
                    .font(.subheadline)
                    .foregroundStyle(SelfwarePalette.textSecondary)
                Spacer()
                Text(formatBytes(ledger.lanBytesSent))
                    .font(.callout.monospaced().weight(.semibold))
                    .monospacedDigit()
                    .foregroundStyle(SelfwarePalette.textPrimary)
            }

            if let ts = ledger.lastAuditTimestamp {
                Text("Last Rust FFI Audit: \(ts)")
                    .font(.caption2.monospaced())
                    .foregroundStyle(SelfwarePalette.textMuted)
            }
        }
        .padding(14)
        .background(SelfwarePalette.panel)
        .overlay(
            RoundedRectangle(cornerRadius: 12)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 12))
    }

    // MARK: - Air-Gap Hard Lock & Sovereign LAN Pairing

    private var airGapControlCard: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("NETWORK ISOLATION")
                .font(.caption.monospaced().weight(.semibold))
                .foregroundStyle(SelfwarePalette.textMuted)

            Toggle(isOn: Binding(
                get: { airGapHardLock },
                set: { newValue in
                    airGapHardLock = newValue
                    if newValue {
                        sovereignLanPairingEnabled = false
                        onPrivacyModeChanged(.sovereignDeviceOnly)
                    } else {
                        onPrivacyModeChanged(sovereignLanPairingEnabled ? .allowPrivateLanPairing : .sovereignDeviceOnly)
                    }
                }
            )) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Air-Gap Hard Lock")
                        .font(.headline)
                        .foregroundStyle(SelfwarePalette.textPrimary)
                    Text("Enforces SovereignDeviceOnly (0). Disables model downloads and LAN pairing.")
                        .font(.caption)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                }
            }
            .tint(SelfwarePalette.statusVerified)

            Divider().background(SelfwarePalette.hairline)

            Toggle(isOn: Binding(
                get: { sovereignLanPairingEnabled && !airGapHardLock },
                set: { newValue in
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
                VStack(alignment: .leading, spacing: 2) {
                    Text("Sovereign LAN Pairing (Optional)")
                        .font(.headline)
                        .foregroundStyle(SelfwarePalette.textPrimary)
                    Text("Local RFC-1918 mTLS pairing with your own desktop Selfware workstation. Never uses cloud servers.")
                        .font(.caption)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                }
            }
            .disabled(airGapHardLock)
            .tint(SelfwarePalette.phiAmber)
        }
        .padding(14)
        .background(SelfwarePalette.panel)
        .overlay(
            RoundedRectangle(cornerRadius: 12)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 12))
    }

    // MARK: - 4-bit RotatedQ4_0 GPU KV Cache Telemetry

    private var kvTelemetryCard: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("METAL GPU KV TELEMETRY")
                    .font(.caption.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer()
                HonestStatusBadge(
                    ledger.kvPrecision == .rotatedQ4_0 ? "4-BIT FWHT ACTIVE" : ledger.kvPrecision.label,
                    level: ledger.kvPrecision == .rotatedQ4_0 ? .verified : .info
                )
            }

            telemetryRow("KV Precision", value: ledger.kvPrecision.label)
            telemetryRow("Allocated GPU KV", value: formatBytes(ledger.kvCacheBytes))
            telemetryRow(
                "Compression vs F16",
                value: String(format: "%.2fx (18B / 32-elem block)", ledger.kvCompressionRatio)
            )
        }
        .padding(14)
        .background(SelfwarePalette.panel)
        .overlay(
            RoundedRectangle(cornerRadius: 12)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 12))
    }

    // MARK: - Active SHA-256 Verified Models

    private var verifiedModelsCard: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("ACTIVE SHA-256 VERIFIED MODELS")
                .font(.caption.monospaced().weight(.semibold))
                .foregroundStyle(SelfwarePalette.textMuted)

            if ledger.activeModels.isEmpty {
                VStack(alignment: .leading, spacing: 6) {
                    Text("No verified GGUF weights currently loaded.")
                        .font(.subheadline)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                    Text("Install FunctionGemma 270M UD-Q6_K_XL and LFM3-1.7B GSQ-RCO IQ4_XS_RCO in the Models tab.")
                        .font(.caption)
                        .foregroundStyle(SelfwarePalette.textMuted)
                }
            } else {
                ForEach(ledger.activeModels) { model in
                    VStack(alignment: .leading, spacing: 6) {
                        HStack {
                            Text(model.name)
                                .font(.subheadline.weight(.semibold))
                                .foregroundStyle(SelfwarePalette.textPrimary)
                            Spacer()
                            HonestStatusBadge(
                                model.sha256Verified ? "SHA-256 VERIFIED" : "UNVERIFIED",
                                level: model.sha256Verified ? .verified : .blocked
                            )
                        }
                        Text("\(model.filename) · \(model.quantization) · \(formatBytes(model.sizeBytes))")
                            .font(.caption.monospaced())
                            .foregroundStyle(SelfwarePalette.textSecondary)
                        if !model.sha256.isEmpty {
                            Text("sha256: \(model.sha256.prefix(24))...")
                                .font(.caption2.monospaced())
                                .foregroundStyle(SelfwarePalette.textMuted)
                        }
                    }
                    .padding(10)
                    .background(SelfwarePalette.panelAlt)
                    .clipShape(RoundedRectangle(cornerRadius: 8))
                }
            }
        }
        .padding(14)
        .background(SelfwarePalette.panel)
        .overlay(
            RoundedRectangle(cornerRadius: 12)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 12))
    }

    // MARK: - Vault & Keychain Attestation

    private var vaultSecurityCard: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text("ENCRYPTED VAULT & KEYCHAIN")
                    .font(.caption.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer()
                HonestStatusBadge(
                    ledger.vaultEncrypted ? "AES-256-GCM" : "UNENCRYPTED",
                    level: ledger.vaultEncrypted ? .verified : .blocked
                )
            }
            telemetryRow("Keychain Protection", value: "AfterFirstUnlockThisDeviceOnly")
            telemetryRow("iCloud Keychain / Backup", value: "Disabled (Excluded)")
        }
        .padding(14)
        .background(SelfwarePalette.panel)
        .overlay(
            RoundedRectangle(cornerRadius: 12)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 12))
    }

    private func telemetryRow(_ key: String, value: String) -> some View {
        HStack {
            Text(key)
                .font(.caption)
                .foregroundStyle(SelfwarePalette.textSecondary)
            Spacer()
            Text(value)
                .font(.caption.monospaced().weight(.medium))
                .foregroundStyle(SelfwarePalette.textPrimary)
        }
    }

    private func formatBytes(_ bytes: UInt64) -> String {
        if bytes == 0 { return "0 B" }
        let formatter = ByteCountFormatter()
        formatter.allowedUnits = [.useBytes, .useKB, .useMB, .useGB]
        formatter.countStyle = .binary
        return formatter.string(fromByteCount: Int64(min(bytes, UInt64(Int64.max))))
    }
}
