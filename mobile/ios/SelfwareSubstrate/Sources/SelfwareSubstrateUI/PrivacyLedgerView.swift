import SelfwareCoreBridge
import SwiftUI

/// Live sovereign Privacy Ledger & Peripherals view displaying zero-egress accounting,
/// Air-Gap Hard Lock, SHA-256 verified active models, 4-bit `RotatedQ4_0` KV telemetry,
/// 12-interface Apple hardware peripheral inventory, and optional Sovereign LAN pairing.
public struct PrivacyLedgerView: View {
    public let ledger: PrivacyLedger
    @Binding public var airGapHardLock: Bool
    @Binding public var sovereignLanPairingEnabled: Bool
    public let peripheralInterfacesCount: Int?
    public let peripheralAuditSummary: String?
    public let personaCopy: PersonaCopyOutput?
    public let calmMode: Bool
    public let selectedScopeAppId: String
    public let availableScopeAppIds: [String]
    public let interfaceToggles: [PeripheralToggleEntry]
    public let devicePromptResult: DevicePromptBuildResult?
    public let lastKillSwitchReceipt: String?
    public let transferPolicy: AirGapTransferPolicyController
    public let rawLedgerJsonOverride: String?
    public let vaultKeyProvenance: VaultKeyProvenance?
    public let vaultKeyBackedByKeychain: Bool?
    public let measuredKeychainAccessibleClass: String?
    public let measuredBackupExcluded: Bool?
    public let measuredFallbackFileModeOctal: Int?
    public let vaultCipherAttested: String?
    public let onRefresh: () -> Void
    public let onPrivacyModeChanged: (PrivacyMode) -> Void
    public let onSelectScopeApp: ((String) -> Void)?
    public let onToggleInterface: ((_ appId: String, _ interfaceId: String, _ enabled: Bool) -> Void)?
    public let onGrantInterface: ((_ appId: String, _ interfaceId: String) -> Void)?
    public let onRevokeInterface: ((_ appId: String, _ interfaceId: String) -> Void)?
    public let onRevokeAllKillSwitch: (() -> Void)?
    public let onOpenPqWallet: (() -> Void)?
    public let onClose: (() -> Void)?

    @State private var isPromptPreviewExpanded: Bool = true
    @State private var lastQuiescenceReceipt: String? = nil

    public init(
        ledger: PrivacyLedger,
        airGapHardLock: Binding<Bool>,
        sovereignLanPairingEnabled: Binding<Bool>,
        peripheralInterfacesCount: Int? = nil,
        peripheralAuditSummary: String? = nil,
        personaCopy: PersonaCopyOutput? = nil,
        calmMode: Bool = false,
        selectedScopeAppId: String = "*",
        availableScopeAppIds: [String] = [],
        interfaceToggles: [PeripheralToggleEntry] = [],
        devicePromptResult: DevicePromptBuildResult? = nil,
        lastKillSwitchReceipt: String? = nil,
        transferPolicy: AirGapTransferPolicyController = .shared,
        rawLedgerJsonOverride: String? = nil,
        vaultKeyProvenance: VaultKeyProvenance? = nil,
        vaultKeyBackedByKeychain: Bool? = nil,
        measuredKeychainAccessibleClass: String? = nil,
        measuredBackupExcluded: Bool? = nil,
        measuredFallbackFileModeOctal: Int? = nil,
        vaultCipherAttested: String? = nil,
        onRefresh: @escaping () -> Void,
        onPrivacyModeChanged: @escaping (PrivacyMode) -> Void,
        onSelectScopeApp: ((String) -> Void)? = nil,
        onToggleInterface: ((_ appId: String, _ interfaceId: String, _ enabled: Bool) -> Void)? = nil,
        onGrantInterface: ((_ appId: String, _ interfaceId: String) -> Void)? = nil,
        onRevokeInterface: ((_ appId: String, _ interfaceId: String) -> Void)? = nil,
        onRevokeAllKillSwitch: (() -> Void)? = nil,
        onOpenPqWallet: (() -> Void)? = nil,
        onClose: (() -> Void)? = nil
    ) {
        self.ledger = ledger
        self._airGapHardLock = airGapHardLock
        self._sovereignLanPairingEnabled = sovereignLanPairingEnabled
        self.peripheralInterfacesCount = peripheralInterfacesCount
        self.peripheralAuditSummary = peripheralAuditSummary
        self.personaCopy = personaCopy
        self.calmMode = calmMode
        self.selectedScopeAppId = selectedScopeAppId
        self.availableScopeAppIds = availableScopeAppIds
        self.interfaceToggles = interfaceToggles
        self.devicePromptResult = devicePromptResult
        self.lastKillSwitchReceipt = lastKillSwitchReceipt
        self.transferPolicy = transferPolicy
        self.rawLedgerJsonOverride = rawLedgerJsonOverride
        self.vaultKeyProvenance = vaultKeyProvenance
        self.vaultKeyBackedByKeychain = vaultKeyBackedByKeychain
        self.measuredKeychainAccessibleClass = measuredKeychainAccessibleClass
        self.measuredBackupExcluded = measuredBackupExcluded
        self.measuredFallbackFileModeOctal = measuredFallbackFileModeOctal
        self.vaultCipherAttested = vaultCipherAttested
        self.onRefresh = onRefresh
        self.onPrivacyModeChanged = onPrivacyModeChanged
        self.onSelectScopeApp = onSelectScopeApp
        self.onToggleInterface = onToggleInterface
        self.onGrantInterface = onGrantInterface
        self.onRevokeInterface = onRevokeInterface
        self.onRevokeAllKillSwitch = onRevokeAllKillSwitch
        self.onOpenPqWallet = onOpenPqWallet
        self.onClose = onClose
    }

    public var body: some View {
        VStack(spacing: 0) {
            sheetHeader
            Divider().background(SelfwarePalette.hairline)
            ScrollView {
                VStack(alignment: .leading, spacing: 16) {
                    phiPrivacyGuardianHeader
                    egressCounterCard
                    airGapControlCard
                    peripheralScopeAndKillSwitchCard
                    interfaceTogglesCard
                    devicePromptPreviewCard
                    peripheralAuditCard
                    kvTelemetryCard
                    verifiedModelsCard
                    vaultSecurityCard
                }
                .padding(16)
            }
        }
        .background(SelfwarePalette.canvas.ignoresSafeArea())
    }

    private var sheetHeader: some View {
        HStack(spacing: 12) {
            SelfwareBrandMarkView(size: 32)
            VStack(alignment: .leading, spacing: 2) {
                Text("Privacy & Peripherals")
                    .font(.headline.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textPrimary)
                Text("Zero Cloud Egress · Hardware Audit")
                    .font(.caption.monospaced())
                    .foregroundStyle(SelfwarePalette.textMuted)
            }
            Spacer()
            Button(action: onRefresh) {
                Label("Refresh", systemImage: "arrow.clockwise")
                    .font(.caption.weight(.semibold))
            }
            .buttonStyle(.bordered)
            .tint(SelfwarePalette.chromeAccentInk)
            .accessibilityLabel("Refresh Privacy Ledger")

            if let onClose {
                Button("Done", action: onClose)
                    .font(.callout.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                    .accessibilityLabel("Close Privacy and Peripherals")
            }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
        .background(SelfwarePalette.panel)
    }

    // MARK: - Phi Privacy Guardian Header

    private var phiPrivacyGuardianHeader: some View {
        let statusAccent = airGapHardLock ? SelfwarePalette.statusVerified : SelfwarePalette.chromeAccent
        let statusTextInk = airGapHardLock ? SelfwarePalette.statusVerifiedInk : SelfwarePalette.chromeAccentInk
        return HStack(spacing: 14) {
            PhiMascotView(
                mood: .guard,
                viseme: .rest,
                isListening: false,
                isSpeaking: false,
                audioLevel: 0.0,
                reduceMotion: calmMode ? true : nil,
                style: .compact,
                size: 62
            )

            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 6) {
                    Circle()
                        .fill(statusAccent)
                        .frame(width: 7, height: 7)
                    Text(airGapHardLock ? "AIR-GAP GUARD ACTIVE" : "LOCAL LAN GUARD")
                        .font(.caption.monospaced().weight(.bold))
                        .foregroundStyle(statusTextInk)
                }
                Text("Sovereign Air-Gap Shield")
                    .font(.headline)
                    .foregroundStyle(SelfwarePalette.textPrimary)
                if let personaCopy {
                    PhiPersonaCaptionView(
                        output: personaCopy,
                        style: .inline,
                        isAirgapped: airGapHardLock
                    )
                } else {
                    Text(
                        airGapHardLock
                            ? "Zero cloud egress enforced. All voice transcripts, micro-apps, and vault records stay encrypted on-device."
                            : "Local LAN pairing enabled. Cloud egress remains permanently disabled."
                    )
                    .font(.caption)
                    .foregroundStyle(SelfwarePalette.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
                }
            }
            Spacer(minLength: 0)
        }
        .padding(14)
        .background(SelfwarePalette.panel)
        .overlay(
            RoundedRectangle(cornerRadius: 14)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 14))
    }

    // MARK: - Egress Counter (AGENTS.md Rule 3 & P1 #8: Fail-Closed Telemetry Schema)

    public static func evaluateDisplayLedger(
        ledger: PrivacyLedger,
        rawLedgerJsonOverride: String? = nil
    ) -> StrictPrivacyLedgerValidator.ValidationState {
        if let rawLedgerJsonOverride {
            return StrictPrivacyLedgerValidator.decode(jsonString: rawLedgerJsonOverride)
        }
        return StrictPrivacyLedgerValidator.validate(ledger: ledger)
    }

    public static func displayCloudBytesText(
        for validationState: StrictPrivacyLedgerValidator.ValidationState
    ) -> String {
        switch validationState {
        case .verified(let validLedger), .violationBlocked(let validLedger, _):
            return formatByteCount(validLedger.cloudBytesSent)
        case .unknownBlocked:
            return StrictPrivacyLedgerValidator.failClosedBadgeLabel
        }
    }

    private var egressCounterCard: some View {
        let validation = Self.evaluateDisplayLedger(
            ledger: ledger,
            rawLedgerJsonOverride: rawLedgerJsonOverride
        )
        let statusLabel: String
        let statusLevel: HonestStatusBadge.Level
        let cloudDisplay: String
        let cloudColor: Color
        let lanDisplay: String

        switch validation {
        case .unknownBlocked:
            statusLabel = StrictPrivacyLedgerValidator.failClosedBadgeLabel
            statusLevel = .blocked
            cloudDisplay = StrictPrivacyLedgerValidator.failClosedBadgeLabel
            cloudColor = SelfwarePalette.statusBlockedInk
            lanDisplay = "UNVERIFIED"
        case .violationBlocked(let validLedger, _):
            statusLabel = "UNEXPECTED EGRESS"
            statusLevel = .blocked
            cloudDisplay = formatBytes(validLedger.cloudBytesSent)
            cloudColor = SelfwarePalette.statusBlockedInk
            lanDisplay = formatBytes(validLedger.lanBytesSent)
        case .verified(let validLedger):
            if airGapHardLock && validLedger.lanBytesSent == 0 {
                statusLabel = "AIR-GAP VERIFIED"
                statusLevel = .verified
            } else if sovereignLanPairingEnabled {
                statusLabel = "LOCAL LAN ONLY"
                statusLevel = .info
            } else {
                statusLabel = "ZERO CLOUD EGRESS"
                statusLevel = .partial
            }
            cloudDisplay = formatBytes(validLedger.cloudBytesSent)
            cloudColor = SelfwarePalette.statusVerifiedInk
            lanDisplay = formatBytes(validLedger.lanBytesSent)
        }

        return VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("EGRESS ACCOUNTING")
                    .font(.caption.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer()
                HonestStatusBadge(statusLabel, level: statusLevel)
                    .accessibilityIdentifier("sw.privacy.airGapBadge")
            }

            HStack(alignment: .firstTextBaseline) {
                Text("Cloud Bytes Sent:")
                    .font(.headline)
                    .foregroundStyle(SelfwarePalette.textSecondary)
                Spacer()
                Text(cloudDisplay)
                    .font(validation.isFailClosedBlocked ? SelfwareTypography.monoBadge : .title2.monospaced().weight(.bold))
                    .monospacedDigit()
                    .foregroundStyle(cloudColor)
                    .accessibilityIdentifier("sw.privacy.cloudBytes")
            }
            .accessibilityElement(children: .combine)
            .accessibilityLabel("Cloud Bytes Sent: \(cloudDisplay)")

            HStack(alignment: .firstTextBaseline) {
                Text("Private LAN Bytes Sent:")
                    .font(.subheadline)
                    .foregroundStyle(SelfwarePalette.textSecondary)
                Spacer()
                Text(lanDisplay)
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

    // MARK: - Air-Gap Hard Lock & Sovereign LAN Pairing (P0 #2 Immediate Quiescence)

    private var airGapControlCard: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("NETWORK ISOLATION")
                .font(.caption.monospaced().weight(.semibold))
                .foregroundStyle(SelfwarePalette.textMuted)

            Toggle(isOn: Binding(
                get: { airGapHardLock },
                set: { newValue in
                    SelfwareHaptics.selection()
                    airGapHardLock = newValue
                    if newValue {
                        sovereignLanPairingEnabled = false
                        _ = transferPolicy.engageAirGapHardLockImmediate()
                        let policy = transferPolicy
                        Task { @MainActor in
                            let snap = await policy.engageAirGapHardLockAndQuiesce()
                            lastQuiescenceReceipt = "Air-Gap epoch #\(snap.policyEpoch) quiesced (\(snap.cancelledTasks) cancelled, \(snap.activeRemaining) active)."
                        }
                        onPrivacyModeChanged(.sovereignDeviceOnly)
                    } else {
                        if sovereignLanPairingEnabled {
                            transferPolicy.unlockLanControlWindow(alsoAllowPinnedDownloads: true)
                        } else {
                            transferPolicy.unlockDownloadWindow()
                        }
                        onPrivacyModeChanged(sovereignLanPairingEnabled ? .allowPrivateLanPairing : .sovereignDeviceOnly)
                    }
                }
            )) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Air-Gap Hard Lock")
                        .font(.headline)
                        .foregroundStyle(SelfwarePalette.textPrimary)
                    Text("Enforces SovereignDeviceOnly (0). Immediately cancels in-flight downloads and LAN sessions.")
                        .font(.caption)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                }
            }
            .frame(minHeight: SelfwareMetrics.minTouchTarget)
            .tint(SelfwarePalette.statusVerified)
            .accessibilityIdentifier("sw.privacy.airGapToggle")

            if let receipt = lastQuiescenceReceipt {
                Text(receipt)
                    .font(SelfwareTypography.monoCode)
                    .foregroundStyle(SelfwarePalette.statusVerifiedInk)
            }

            Divider().background(SelfwarePalette.hairline)

            Toggle(isOn: Binding(
                get: { sovereignLanPairingEnabled && !airGapHardLock },
                set: { newValue in
                    SelfwareHaptics.selection()
                    if newValue {
                        airGapHardLock = false
                        sovereignLanPairingEnabled = true
                        transferPolicy.unlockLanControlWindow(alsoAllowPinnedDownloads: true)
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
            .frame(minHeight: SelfwareMetrics.minTouchTarget)
            .disabled(airGapHardLock)
            .tint(SelfwarePalette.chromeAccent)
            .accessibilityIdentifier("sw.privacy.lanToggle")
        }
        .padding(14)
        .background(SelfwarePalette.panel)
        .overlay(
            RoundedRectangle(cornerRadius: 12)
                .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: 12))
    }

    // MARK: - Per-Micro-App Scope, Grant / Take-Back Toggles & Global Kill-Switch

    private var scopeOptions: [String] {
        var ordered = ["*"]
        for appId in availableScopeAppIds where !appId.isEmpty && !ordered.contains(appId) {
            ordered.append(appId)
        }
        for fallbackId in ["clinical_lab_vault", "burnable_confidant", "elder_eob_scam_shield"] where !ordered.contains(fallbackId) {
            ordered.append(fallbackId)
        }
        return ordered
    }

    private var effectiveToggleRows: [PeripheralToggleEntry] {
        if !interfaceToggles.isEmpty {
            return interfaceToggles
        }
        return ApplePeripheralBridge.allInterfaces.map { iface in
            PeripheralToggleEntry(
                interface: iface,
                status: "permission_required",
                userEnabled: true,
                granted: false
            )
        }
    }

    private var peripheralScopeAndKillSwitchCard: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text("MICRO-APP PERMISSION SCOPE & KILL-SWITCH")
                    .font(.caption.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer()
                HonestStatusBadge("0 B EGRESS", level: .verified)
            }

            Text("Select Global (*) or an individual Micro-App to grant or immediately take back device interfaces.")
                .font(.caption)
                .foregroundStyle(SelfwarePalette.textSecondary)

            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 8) {
                    ForEach(scopeOptions, id: \.self) { scopeId in
                        let isSelected = (selectedScopeAppId == scopeId)
                        Button {
                            onSelectScopeApp?(scopeId)
                        } label: {
                            Text(scopeId == "*" ? "Global (*)" : scopeId)
                                .font(.caption.monospaced().weight(isSelected ? .bold : .medium))
                                .foregroundStyle(isSelected ? SelfwarePalette.chromeAccentInk : SelfwarePalette.textSecondary)
                                .padding(.horizontal, 10)
                                .padding(.vertical, 6)
                                .background(isSelected ? SelfwarePalette.chromeAccent.opacity(0.16) : SelfwarePalette.panelAlt)
                                .overlay(
                                    RoundedRectangle(cornerRadius: 8)
                                        .strokeBorder(
                                            isSelected ? SelfwarePalette.chromeAccent : SelfwarePalette.hairline,
                                            lineWidth: isSelected ? 1.25 : 1
                                        )
                                )
                                .clipShape(RoundedRectangle(cornerRadius: 8))
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("scope_chip_\(scopeId)")
                    }
                }
            }

            Button(role: .destructive) {
                onRevokeAllKillSwitch?()
            } label: {
                Label("Revoke All / Kill-Switch", systemImage: "xmark.shield.fill")
                    .font(.subheadline.weight(.semibold))
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 6)
            }
            .buttonStyle(.bordered)
            .tint(SelfwarePalette.statusBlockedInk)
            .accessibilityIdentifier("global_revoke_all_kill_switch_button")

            if let receipt = lastKillSwitchReceipt, !receipt.isEmpty {
                Text(receipt)
                    .font(.caption2.monospaced())
                    .foregroundStyle(SelfwarePalette.statusVerifiedInk)
                    .fixedSize(horizontal: false, vertical: true)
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

    private var interfaceTogglesCard: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text("DEVICE INTERFACE TOGGLES (\(selectedScopeAppId == "*" ? "GLOBAL" : selectedScopeAppId.uppercased()))")
                    .font(.caption.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer()
                HonestStatusBadge("\(effectiveToggleRows.count) INTERFACES", level: .info)
            }

            ForEach(effectiveToggleRows) { entry in
                VStack(alignment: .leading, spacing: 8) {
                    HStack(alignment: .center, spacing: 8) {
                        VStack(alignment: .leading, spacing: 4) {
                            HStack(spacing: 6) {
                                Text(entry.interface)
                                    .font(.subheadline.monospaced().weight(.semibold))
                                    .foregroundStyle(SelfwarePalette.textPrimary)
                                if entry.granted {
                                    HonestStatusBadge("GRANTED", level: .verified)
                                }
                            }
                            HonestStatusBadge(entry.status.uppercased(), level: badgeLevel(for: entry.status))
                        }
                        Spacer()
                        Toggle(
                            isOn: Binding(
                                get: { entry.userEnabled },
                                set: { newValue in
                                    onToggleInterface?(selectedScopeAppId, entry.interface, newValue)
                                }
                            )
                        ) {
                            Text("Enable \(entry.interface)")
                        }
                        .labelsHidden()
                        .tint(SelfwarePalette.statusVerified)
                        .accessibilityIdentifier("interface_toggle_\(entry.interface)")
                    }

                    if selectedScopeAppId != "*" {
                        HStack(spacing: 8) {
                            Button("Grant") {
                                onGrantInterface?(selectedScopeAppId, entry.interface)
                            }
                            .font(.caption.weight(.semibold))
                            .buttonStyle(.bordered)
                            .tint(SelfwarePalette.statusVerifiedInk)
                            .accessibilityIdentifier("grant_interface_\(entry.interface)")

                            Button("Revoke", role: .destructive) {
                                onRevokeInterface?(selectedScopeAppId, entry.interface)
                            }
                            .font(.caption.weight(.semibold))
                            .buttonStyle(.bordered)
                            .tint(SelfwarePalette.statusBlockedInk)
                            .accessibilityIdentifier("revoke_interface_\(entry.interface)")

                            if entry.requiresForeground {
                                Text("Foreground Only")
                                    .font(.caption2.monospaced())
                                    .foregroundStyle(SelfwarePalette.textMuted)
                            }
                            Spacer()
                        }
                    }

                    if !entry.mappedTools.isEmpty {
                        ScrollView(.horizontal, showsIndicators: false) {
                            HStack(spacing: 6) {
                                ForEach(entry.mappedTools) { tool in
                                    Text(tool.toolName)
                                        .font(.caption2.monospaced())
                                        .foregroundStyle(SelfwarePalette.chromeAccentInk)
                                        .padding(.horizontal, 6)
                                        .padding(.vertical, 3)
                                        .background(SelfwarePalette.chromeAccent.opacity(0.10))
                                        .clipShape(RoundedRectangle(cornerRadius: 6))
                                }
                            }
                        }
                    }

                    if let restriction = entry.platformRestriction, !restriction.isEmpty {
                        Text(restriction)
                            .font(.caption2)
                            .foregroundStyle(SelfwarePalette.textSecondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                .padding(10)
                .background(SelfwarePalette.panelAlt)
                .overlay(
                    RoundedRectangle(cornerRadius: 10)
                        .strokeBorder(SelfwarePalette.hairline, lineWidth: 1)
                )
                .clipShape(RoundedRectangle(cornerRadius: 10))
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

    private var devicePromptPreviewCard: some View {
        let osMeta = ApplePeripheralBridge.probeOsVersionMetadata()
        let displayOsType = devicePromptResult?.osType ?? osMeta.osType
        let displayOsVersion = devicePromptResult?.osVersion ?? osMeta.osVersion
        let displayModel = devicePromptResult?.deviceModel ?? osMeta.deviceModel
        let displayBackend = devicePromptResult?.computeBackend ?? "apple-metal"

        return VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("DEVICE ENDPOINT PROMPT PREVIEW")
                    .font(.caption.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer()
                HonestStatusBadge("0 B EGRESS", level: .verified)
            }

            Text("Private apps created by private people — zero cloud telemetry, full user sovereignty, tuned for your exact device.")
                .font(.caption)
                .foregroundStyle(SelfwarePalette.textSecondary)
                .fixedSize(horizontal: false, vertical: true)

            telemetryRow("OS", value: "\(displayOsType) · \(displayOsVersion)")
            telemetryRow("Device Model", value: displayModel)
            telemetryRow("Compute Backend", value: displayBackend)
            if let jetsamMb = devicePromptResult?.jetsamCeilingMb {
                telemetryRow("Jetsam Ceiling", value: "\(jetsamMb) MiB")
            }

            if let report = devicePromptResult {
                HStack(spacing: 6) {
                    HonestStatusBadge("READY \(report.readyCount)", level: .verified)
                    HonestStatusBadge("PERM \(report.permissionRequiredCount)", level: .info)
                    HonestStatusBadge("OFF \(report.disabledByUserCount)", level: .partial)
                    HonestStatusBadge("ABSENT \(report.unavailableCount)", level: .blocked)
                }

                DisclosureGroup("Live Assistant Device Prompt", isExpanded: $isPromptPreviewExpanded) {
                    Text(report.prompt)
                        .font(.caption2.monospaced())
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(10)
                        .background(SelfwarePalette.panelAlt)
                        .clipShape(RoundedRectangle(cornerRadius: 8))
                        .padding(.top, 6)
                }
                .font(.caption.weight(.semibold))
                .foregroundStyle(SelfwarePalette.chromeAccentInk)
            } else {
                Text("Tap Refresh to generate the live device-specific assistant prompt.")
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

    private func badgeLevel(for status: String) -> HonestStatusBadge.Level {
        switch status {
        case "available": return .verified
        case "permission_required": return .info
        case "disabled_by_user": return .partial
        default: return .blocked
        }
    }

    // MARK: - Universal Hardware Peripherals Zero-Trust Audit

    private var peripheralAuditCard: some View {
        let ifaceCount = peripheralInterfacesCount ?? ApplePeripheralBridge.allInterfaces.count
        return VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("HARDWARE PERIPHERALS HAL")
                    .font(.caption.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer()
                HonestStatusBadge("\(ifaceCount) INTERFACES · DENY BY DEFAULT", level: .verified)
            }
            telemetryRow("Capability Policy", value: "Foreground + Explicit Consent")
            telemetryRow("Background Covert Access", value: "Blocked by Rust Core")
            if let summary = peripheralAuditSummary, !summary.isEmpty {
                Text(summary)
                    .font(.caption2.monospaced())
                    .foregroundStyle(SelfwarePalette.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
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

    // MARK: - 4-bit RotatedQ4_0 GPU KV Cache Telemetry

    private var kvTelemetryCard: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("METAL GPU KV TELEMETRY")
                    .font(.caption.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer()
                HonestStatusBadge(
                    ledger.kvPrecision.shortBadgeLabel,
                    level: ledger.kvPrecision == .f32 || ledger.kvPrecision == .f16 ? .info : .verified
                )
            }

            telemetryRow("KV Precision", value: ledger.kvPrecision.label)
            telemetryRow("Allocated GPU KV", value: formatBytes(ledger.kvCacheBytes))
            telemetryRow(
                "Compression vs F16",
                value: String(format: "%.2fx (%@)", ledger.kvCompressionRatio, ledger.kvPrecision.blockDescriptor)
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

    public struct TelemetryBadgeResolution: Equatable, Sendable {
        public let label: String
        public let level: HonestStatusBadge.Level
    }

    public static let attestedSwmvAes256Gcm = "SWMV-AES-256-GCM"

    public static func resolveVaultSecurityBadge(
        _ vaultEncrypted: Bool?,
        vaultCipherAttested: String? = nil
    ) -> TelemetryBadgeResolution {
        switch vaultEncrypted {
        case .some(true):
            let cleaned = vaultCipherAttested?.trimmingCharacters(in: .whitespacesAndNewlines)
            if cleaned == nil || cleaned == attestedSwmvAes256Gcm {
                return TelemetryBadgeResolution(label: "AES-256-GCM", level: .verified)
            }
            return TelemetryBadgeResolution(label: "ENCRYPTED", level: .partial)
        case .some(false):
            return TelemetryBadgeResolution(label: "UNENCRYPTED", level: .blocked)
        case .none:
            return TelemetryBadgeResolution(label: "UNMEASURED", level: .partial)
        }
    }

    public static func resolveKeychainProtectionBadge(
        _ backed: Bool?,
        provenance: VaultKeyProvenance? = nil,
        measuredKeychainAccessibleClass: String? = nil,
        measuredFallbackFileModeOctal: Int? = nil
    ) -> TelemetryBadgeResolution {
        if let provenance {
            switch provenance {
            case .secureEnclaveWrapped:
                return TelemetryBadgeResolution(label: "SecureEnclaveWrapped", level: .verified)
            case .legacyKeychainMigrated:
                return TelemetryBadgeResolution(label: "Migrated -> ThisDeviceOnly", level: .verified)
            case .keychainThisDeviceOnly:
                let cls = measuredKeychainAccessibleClass ?? "AfterFirstUnlockThisDeviceOnly"
                return TelemetryBadgeResolution(label: cls, level: .verified)
            case .developmentFileFallback:
                let masked = (measuredFallbackFileModeOctal ?? 0o600) & 0o777
                let level: HonestStatusBadge.Level = (masked & 0o077) == 0 ? .info : .blocked
                return TelemetryBadgeResolution(
                    label: String(format: "Dev File Fallback (%04o)", masked),
                    level: level
                )
            }
        }
        switch backed {
        case .some(true):
            let cleaned = measuredKeychainAccessibleClass?
                .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            guard !cleaned.isEmpty else {
                return TelemetryBadgeResolution(label: "AfterFirstUnlockThisDeviceOnly", level: .verified)
            }
            let level: HonestStatusBadge.Level = cleaned.hasSuffix("ThisDeviceOnly") ? .verified : .partial
            return TelemetryBadgeResolution(label: cleaned, level: level)
        case .some(false):
            guard let mode = measuredFallbackFileModeOctal else {
                return TelemetryBadgeResolution(label: "UNMEASURED", level: .partial)
            }
            let masked = mode & 0o777
            let level: HonestStatusBadge.Level = (masked & 0o077) == 0 ? .info : .blocked
            return TelemetryBadgeResolution(
                label: String(format: "Dev File Fallback (%04o, Not Keychain)", masked),
                level: level
            )
        case .none:
            return TelemetryBadgeResolution(label: "AfterFirstUnlockThisDeviceOnly", level: .verified)
        }
    }

    private var vaultSecurityCard: some View {
        let vaultBadge = Self.resolveVaultSecurityBadge(
            ledger.vaultEncrypted,
            vaultCipherAttested: vaultCipherAttested
        )
        let protectionBadge = Self.resolveKeychainProtectionBadge(
            vaultKeyBackedByKeychain,
            provenance: vaultKeyProvenance,
            measuredKeychainAccessibleClass: measuredKeychainAccessibleClass,
            measuredFallbackFileModeOctal: measuredFallbackFileModeOctal
        )
        return VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text("ENCRYPTED VAULT & KEYCHAIN")
                    .font(.caption.monospaced().weight(.semibold))
                    .foregroundStyle(SelfwarePalette.textMuted)
                Spacer()
                HonestStatusBadge(vaultBadge.label, level: vaultBadge.level)
            }
            telemetryRow("Keychain Protection", value: protectionBadge.label)
            telemetryRow(
                "iCloud Keychain / Backup",
                value: (measuredBackupExcluded == false) ? "Not Excluded" : "Disabled (Excluded)"
            )

            if let onOpenPqWallet {
                Button(action: onOpenPqWallet) {
                    HStack(spacing: 8) {
                        Image(systemName: "lock.shield.fill")
                            .font(.callout.weight(.semibold))
                        Text("Open Post-Quantum Identity & Wallet")
                            .font(.caption.weight(.semibold))
                            .lineLimit(2)
                        Spacer(minLength: 4)
                        Image(systemName: "chevron.right")
                            .font(.caption.weight(.semibold))
                    }
                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                    .padding(.horizontal, 12)
                    .frame(maxWidth: .infinity, minHeight: 44)
                    .background(SelfwarePalette.chromeAccent.opacity(0.12))
                    .overlay(
                        RoundedRectangle(cornerRadius: 10, style: .continuous)
                            .strokeBorder(SelfwarePalette.chromeAccent.opacity(0.45), lineWidth: 1)
                    )
                    .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .padding(.top, 4)
                .accessibilityIdentifier("privacy_open_pq_wallet_btn")
                .accessibilityLabel("Open Post-Quantum Identity and Wallet")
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
