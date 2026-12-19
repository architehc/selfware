import SelfwareCoreBridge
import SwiftUI

/// Explicit transactional privacy/network-isolation transition intent (`P0 #4`).
/// Eliminates stale pre-toggle `!airGapHardLock` inversion bugs and guarantees `enablePrivateLanOnly`
/// defaults `alsoAllowPinnedDownloads` to `false` so LAN pairing never silently opens public downloads.
public enum PrivacyTransitionIntent: Equatable, Sendable {
    case engageAirGapHardLock
    case enablePrivateLanOnly(alsoAllowPinnedDownloads: Bool = false)
    case enableVerifiedDownloadWindow
    case enableLanAndDownloadWindow

    public var targetPrivacyMode: PrivacyMode {
        switch self {
        case .engageAirGapHardLock, .enableVerifiedDownloadWindow:
            return .sovereignDeviceOnly
        case .enablePrivateLanOnly, .enableLanAndDownloadWindow:
            return .allowPrivateLanPairing
        }
    }

    public var targetAirGapHardLock: Bool {
        switch self {
        case .engageAirGapHardLock:
            return true
        case .enablePrivateLanOnly, .enableVerifiedDownloadWindow, .enableLanAndDownloadWindow:
            return false
        }
    }

    public var targetLanPairingEnabled: Bool {
        switch self {
        case .engageAirGapHardLock, .enableVerifiedDownloadWindow:
            return false
        case .enablePrivateLanOnly, .enableLanAndDownloadWindow:
            return true
        }
    }

    public var allowsPublicDownloads: Bool {
        switch self {
        case .engageAirGapHardLock:
            return false
        case .enablePrivateLanOnly(let alsoAllow):
            return alsoAllow
        case .enableVerifiedDownloadWindow, .enableLanAndDownloadWindow:
            return true
        }
    }
}

/// Live sovereign Privacy Ledger & Peripherals view displaying zero-egress accounting,
/// Air-Gap Hard Lock, SHA-256 verified active models, 4-bit `RotatedQ4_0` KV telemetry,
/// 12-interface Apple hardware peripheral inventory, real-device condition monitor,
/// and optional Sovereign LAN pairing.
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
    public let networkController: AirGapNetworkController?
    public let rawLedgerJsonOverride: String?
    public let vaultKeyProvenance: VaultKeyProvenance?
    public let deviceConditions: DeviceConditionMonitor?
    public let isNativeLedgerBacked: Bool
    public let vaultKeyBackedByKeychain: Bool?
    public let measuredKeychainAccessibleClass: String?
    public let measuredBackupExcluded: Bool?
    public let measuredFallbackFileModeOctal: Int?
    public let vaultCipherAttested: String?
    public let socketTelemetry: SocketTelemetrySnapshot?
    public let lockWindowAppBytes: UInt64?
    public let onRefresh: () -> Void
    public let onPrivacyModeChanged: (PrivacyMode) -> Void
    public let onPrivacyModeTransition: ((PrivacyMode) -> Bool)?
    public let onPrivacyIntentTransition: ((PrivacyTransitionIntent) -> Bool)?
    public let onSelectScopeApp: ((String) -> Void)?
    public let onToggleInterface: ((_ appId: String, _ interfaceId: String, _ enabled: Bool) -> Void)?
    public let onGrantInterface: ((_ appId: String, _ interfaceId: String) -> Void)?
    public let onRevokeInterface: ((_ appId: String, _ interfaceId: String) -> Void)?
    public let onRevokeAllKillSwitch: (() -> Void)?
    public let onOpenPqWallet: (() -> Void)?
    public let onClose: (() -> Void)?

    @State private var isPromptPreviewExpanded: Bool = true
    @State private var lastQuiescenceReceipt: String? = nil
    @State private var lastTransitionError: String? = nil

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
        networkController: AirGapNetworkController? = nil,
        rawLedgerJsonOverride: String? = nil,
        vaultKeyProvenance: VaultKeyProvenance? = nil,
        deviceConditions: DeviceConditionMonitor? = nil,
        isNativeLedgerBacked: Bool = false,
        vaultKeyBackedByKeychain: Bool? = nil,
        measuredKeychainAccessibleClass: String? = nil,
        measuredBackupExcluded: Bool? = nil,
        measuredFallbackFileModeOctal: Int? = nil,
        vaultCipherAttested: String? = nil,
        socketTelemetry: SocketTelemetrySnapshot? = nil,
        lockWindowAppBytes: UInt64? = nil,
        onRefresh: @escaping () -> Void,
        onPrivacyModeChanged: @escaping (PrivacyMode) -> Void,
        onPrivacyModeTransition: ((PrivacyMode) -> Bool)? = nil,
        onPrivacyIntentTransition: ((PrivacyTransitionIntent) -> Bool)? = nil,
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
        self.networkController = networkController
        self.rawLedgerJsonOverride = rawLedgerJsonOverride
        self.vaultKeyProvenance = vaultKeyProvenance
        self.deviceConditions = deviceConditions
        self.isNativeLedgerBacked = isNativeLedgerBacked
        self.vaultKeyBackedByKeychain = vaultKeyBackedByKeychain
        self.measuredKeychainAccessibleClass = measuredKeychainAccessibleClass
        self.measuredBackupExcluded = measuredBackupExcluded
        self.measuredFallbackFileModeOctal = measuredFallbackFileModeOctal
        self.vaultCipherAttested = vaultCipherAttested
        self.socketTelemetry = socketTelemetry
        self.lockWindowAppBytes = lockWindowAppBytes
        self.onRefresh = onRefresh
        self.onPrivacyModeChanged = onPrivacyModeChanged
        self.onPrivacyModeTransition = onPrivacyModeTransition
        self.onPrivacyIntentTransition = onPrivacyIntentTransition
        self.onSelectScopeApp = onSelectScopeApp
        self.onToggleInterface = onToggleInterface
        self.onGrantInterface = onGrantInterface
        self.onRevokeInterface = onRevokeInterface
        self.onRevokeAllKillSwitch = onRevokeAllKillSwitch
        self.onOpenPqWallet = onOpenPqWallet
        self.onClose = onClose
    }

    public var body: some View {
        Group {
            if onClose != nil {
                VStack(spacing: 0) {
                    sheetHeader
                    Divider().background(SelfwarePalette.hairline)
                    scrollContent
                }
                .background(SelfwarePalette.canvas.ignoresSafeArea())
            } else {
                scrollContent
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
        }
    }

    private var scrollContent: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                phiPrivacyGuardianHeader
                egressCounterCard
                airGapControlCard
                if let deviceConditions {
                    DeviceConditionsCard(monitor: deviceConditions)
                }
                if hasPeripheralControls {
                    peripheralScopeAndKillSwitchCard
                    interfaceTogglesCard
                    devicePromptPreviewCard
                    peripheralAuditCard
                }
                kvTelemetryCard
                verifiedModelsCard
                vaultSecurityCard
            }
            .selfwareCenteredColumn(maxWidth: SelfwareMetrics.wideContentMaxWidth)
            .padding(16)
        }
    }

    private var hasPeripheralControls: Bool {
        onClose != nil
            || peripheralInterfacesCount != nil
            || peripheralAuditSummary != nil
            || !interfaceToggles.isEmpty
            || devicePromptResult != nil
            || onToggleInterface != nil
            || onRevokeAllKillSwitch != nil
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
            Button {
                SelfwareHaptics.tap()
                deviceConditions?.refresh()
                onRefresh()
            } label: {
                Label("Refresh", systemImage: "arrow.clockwise")
                    .font(.caption.weight(.semibold))
            }
            .buttonStyle(.bordered)
            .tint(SelfwarePalette.chromeAccentInk)
            .higTouchTarget()
            .accessibilityLabel("Refresh Privacy Ledger")
            .accessibilityIdentifier("sw.privacy.refresh")

            if let onClose {
                Button("Done", action: onClose)
                    .font(.callout.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.chromeAccentInk)
                    .higTouchTarget()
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
                size: 56
            )

            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 6) {
                    Circle()
                        .fill(statusAccent)
                        .frame(width: 8, height: 8)
                    Text(airGapHardLock ? "AIR-GAP GUARD ACTIVE" : "LOCAL LAN GUARD")
                        .font(SelfwareTypography.monoBadge)
                        .foregroundStyle(statusTextInk)
                }
                Text("Sovereign Air-Gap Shield")
                    .font(SelfwareTypography.cardTitle)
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
                    .font(SelfwareTypography.bodySecondary)
                    .foregroundStyle(SelfwarePalette.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
                }
            }
            Spacer(minLength: 0)
        }
        .selfwareCard()
    }

    // MARK: - Egress Counter (AGENTS.md Rule 3 & P0 #4 / P1 #7 / P1 #8: Fail-Closed & Separate OS vs App Socket Accounting)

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

    /// Authoritative single-source LAN TX accounting (`P1 #5`):
    /// When `isNativeLedgerBacked == true`, `AirGapNetworkController.emitOutcome` already records socket TX
    /// into `ledger.lanBytesSent` via `sw_mobile_record_network_outcome`, so we NEVER double-add `socketTelemetry.lanTxBytes`!
    public static func singleSourceLanTxBytes(
        ledger: PrivacyLedger,
        socketTelemetry: SocketTelemetrySnapshot?,
        isNativeLedgerBacked: Bool
    ) -> UInt64 {
        if isNativeLedgerBacked {
            return max(ledger.lanBytesSent, socketTelemetry?.lanTxBytes ?? 0)
        }
        return socketTelemetry?.lanTxBytes ?? ledger.lanBytesSent
    }

    /// Authoritative single-source gatekeeper egress-block count (`P1 #5`): never double-adds `ledger.egressBlocks + sock.blockedRequests`.
    public static func singleSourceEgressBlocks(
        ledger: PrivacyLedger,
        socketTelemetry: SocketTelemetrySnapshot?,
        isNativeLedgerBacked: Bool
    ) -> UInt64 {
        if isNativeLedgerBacked {
            return max(ledger.egressBlocks, socketTelemetry?.blockedRequests ?? 0)
        }
        return socketTelemetry?.blockedRequests ?? ledger.egressBlocks
    }

    public static let osKernelSocketTrafficLabel = "UNMEASURED (No iOS UID API)"

    /// Executes an atomic 4-way privacy transition (`UI`, `PrivacyMode`, `AirGapNetworkController`, `AirGapTransferPolicyController`)
    /// with full 4-way rollback on core transition failure (`P0 #4`).
    @discardableResult
    public static func applyTransactionalPrivacyIntent(
        _ intent: PrivacyTransitionIntent,
        airGapHardLock: inout Bool,
        sovereignLanPairingEnabled: inout Bool,
        transferPolicy: AirGapTransferPolicyController,
        networkController: AirGapNetworkController?,
        commitCoreTransition: (PrivacyTransitionIntent) -> Bool
    ) -> Bool {
        let prevHardLock = airGapHardLock
        let prevLanPairing = sovereignLanPairingEnabled
        let prevNetLocked = networkController?.isHardLocked
        let prevPolicySnapshot = transferPolicy.capturePolicyWindowSnapshot()

        airGapHardLock = intent.targetAirGapHardLock
        sovereignLanPairingEnabled = intent.targetLanPairingEnabled

        switch intent {
        case .engageAirGapHardLock:
            _ = transferPolicy.engageAirGapHardLockImmediate()
            networkController?.setHardLocked(true)
        case .enablePrivateLanOnly(let alsoAllowPinnedDownloads):
            networkController?.setHardLocked(false)
            transferPolicy.unlockLanControlWindow(alsoAllowPinnedDownloads: alsoAllowPinnedDownloads)
        case .enableVerifiedDownloadWindow:
            networkController?.setHardLocked(false)
            transferPolicy.unlockDownloadWindow()
        case .enableLanAndDownloadWindow:
            networkController?.setHardLocked(false)
            transferPolicy.unlockLanControlWindow(alsoAllowPinnedDownloads: true)
        }

        guard commitCoreTransition(intent) else {
            airGapHardLock = prevHardLock
            sovereignLanPairingEnabled = prevLanPairing
            if let prevNetLocked {
                networkController?.setHardLocked(prevNetLocked)
            }
            transferPolicy.restorePolicyWindowSnapshot(prevPolicySnapshot)
            return false
        }
        return true
    }

    /// Executes a transactional privacy/pairing toggle update (`P0 #4` & `P1 #8`), defaulting LAN pairing
    /// `alsoAllowPinnedDownloads` to `false` unless explicitly authorized, with full 4-way rollback on failure.
    @discardableResult
    public static func applyTransactionalPrivacyToggle(
        newHardLock: Bool,
        newLanPairingEnabled: Bool,
        alsoAllowPinnedDownloads: Bool = false,
        airGapHardLock: inout Bool,
        sovereignLanPairingEnabled: inout Bool,
        transferPolicy: AirGapTransferPolicyController,
        networkController: AirGapNetworkController?,
        commitCoreTransition: (PrivacyMode) -> Bool
    ) -> Bool {
        let effectiveLan = newHardLock ? false : newLanPairingEnabled
        let intent: PrivacyTransitionIntent
        if newHardLock {
            intent = .engageAirGapHardLock
        } else if effectiveLan {
            intent = alsoAllowPinnedDownloads
                ? .enableLanAndDownloadWindow
                : .enablePrivateLanOnly(alsoAllowPinnedDownloads: false)
        } else {
            intent = .enableVerifiedDownloadWindow
        }
        return applyTransactionalPrivacyIntent(
            intent,
            airGapHardLock: &airGapHardLock,
            sovereignLanPairingEnabled: &sovereignLanPairingEnabled,
            transferPolicy: transferPolicy,
            networkController: networkController
        ) { resolvedIntent in
            commitCoreTransition(resolvedIntent.targetPrivacyMode)
        }
    }

    private var egressCounterCard: some View {
        let validation = Self.evaluateDisplayLedger(
            ledger: ledger,
            rawLedgerJsonOverride: rawLedgerJsonOverride
        )
        let failClosed = ledger.isFailClosedBlocked || validation.isFailClosedBlocked
        let uidTxBytes = deviceConditions?.snapshot.uidTxBytes
        let authoritativeLanTx = Self.singleSourceLanTxBytes(
            ledger: ledger,
            socketTelemetry: socketTelemetry,
            isNativeLedgerBacked: isNativeLedgerBacked
        )
        let airGapStatus: AirGapStatusState = {
            if failClosed {
                let label = rawLedgerJsonOverride != nil
                    ? StrictPrivacyLedgerValidator.failClosedBadgeLabel
                    : "UNKNOWN / BLOCKED"
                return AirGapStatusState(
                    heroLabel: label,
                    heroLevel: .blocked,
                    ledgerLabel: label,
                    ledgerLevel: .blocked
                )
            }
            return SubstrateAppCoordinator.resolveAirGapStatus(
                airGapHardLock: airGapHardLock,
                sovereignLanPairingEnabled: sovereignLanPairingEnabled,
                cloudBytesSent: ledger.cloudBytesSent,
                lanBytesSent: authoritativeLanTx,
                uidTxBytes: uidTxBytes,
                hasLiveLedger: isNativeLedgerBacked
            )
        }()

        let cloudDisplay: String = {
            if rawLedgerJsonOverride != nil {
                return Self.displayCloudBytesText(for: validation)
            }
            return Self.formatMeasuredLedgerBytes(
                ledger.cloudBytesSent,
                measured: ledger.cloudBytesMeasured,
                securityStatus: ledger.securityStatus
            )
        }()
        let lanDisplay = Self.formatMeasuredLedgerBytes(
            ledger.lanBytesSent,
            measured: ledger.lanBytesMeasured,
            securityStatus: ledger.securityStatus
        )
        let isZeroCloud = !failClosed && ledger.cloudBytesSent == 0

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
                            ? SelfwarePalette.statusBlockedInk
                            : (isZeroCloud
                                ? (isNativeLedgerBacked ? SelfwarePalette.statusVerifiedInk : SelfwarePalette.statusPartialInk)
                                : SelfwarePalette.statusBlockedInk)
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
                    .foregroundStyle(failClosed ? SelfwarePalette.statusBlockedInk : SelfwarePalette.textPrimary)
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
                    Text("App Model Download TX / RX")
                        .font(SelfwareTypography.bodySecondary)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                    Spacer()
                    Text("\(formatBytes(sock.modelDownloadTxBytes)) TX · \(formatBytes(sock.modelDownloadRxBytes)) RX")
                        .font(SelfwareTypography.monoCode.weight(.semibold))
                        .monospacedDigit()
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .accessibilityIdentifier("sw.privacy.socketDownloadBytes")
                }

                HStack(alignment: .firstTextBaseline) {
                    Text("Lock-Window App Socket Bytes")
                        .font(SelfwareTypography.bodySecondary)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                    Spacer()
                    let windowBytes = lockWindowAppBytes
                        ?? (sock.lanTxBytes + sock.lanRxBytes + sock.modelDownloadTxBytes + sock.modelDownloadRxBytes)
                    Text("\(formatBytes(windowBytes)) (measured app layer)")
                        .font(SelfwareTypography.monoCode.weight(.semibold))
                        .monospacedDigit()
                        .foregroundStyle(SelfwarePalette.textPrimary)
                        .accessibilityIdentifier("sw.privacy.lockWindowAppBytes")
                }

                HStack(alignment: .firstTextBaseline) {
                    Text("TX Accounting Basis")
                        .font(SelfwareTypography.bodySecondary)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                    Spacer()
                    Text(sock.txAccountingBasis)
                        .font(SelfwareTypography.monoCode)
                        .foregroundStyle(SelfwarePalette.textMuted)
                        .accessibilityIdentifier("sw.privacy.txAccountingBasis")
                }

                HStack(alignment: .firstTextBaseline) {
                    Text("App Gatekeeper Blocks")
                        .font(SelfwareTypography.bodySecondary)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                    Spacer()
                    let totalBlocks = Self.singleSourceEgressBlocks(
                        ledger: ledger,
                        socketTelemetry: sock,
                        isNativeLedgerBacked: isNativeLedgerBacked
                    )
                    Text("\(totalBlocks) blocked · \(sock.cancelledTasks) aborted · \(sock.activeTaskCount) active")
                        .font(SelfwareTypography.monoCode)
                        .monospacedDigit()
                        .foregroundStyle(totalBlocks > 0 ? SelfwarePalette.statusPartialInk : SelfwarePalette.textMuted)
                        .accessibilityIdentifier("sw.privacy.socketBlocks")
                }
            }

            HStack(alignment: .firstTextBaseline) {
                Text("OS Kernel Socket Traffic")
                    .font(SelfwareTypography.bodySecondary)
                    .foregroundStyle(SelfwarePalette.textSecondary)
                Spacer()
                if let uidTxBytes, uidTxBytes >= 0 {
                    Text(formatBytes(UInt64(uidTxBytes)))
                        .font(SelfwareTypography.monoBadge)
                        .monospacedDigit()
                        .foregroundStyle(uidTxBytes == 0 ? SelfwarePalette.statusVerifiedInk : SelfwarePalette.statusBlockedInk)
                        .accessibilityIdentifier("sw.privacy.uidTxBytes")
                } else {
                    Text(Self.osKernelSocketTrafficLabel)
                        .font(SelfwareTypography.monoCode.weight(.semibold))
                        .foregroundStyle(SelfwarePalette.statusPartialInk)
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

    // MARK: - Air-Gap Hard Lock & Sovereign LAN Pairing (P0 #2 / P0 #4 Immediate Quiescence)

    private var airGapControlCard: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("NETWORK ISOLATION")
                .font(SelfwareTypography.sectionLabel)
                .foregroundStyle(SelfwarePalette.textMuted)

            Toggle(isOn: Binding(
                get: { airGapHardLock },
                set: { newValue in
                    SelfwareHaptics.selection()
                    var nextHardLock = airGapHardLock
                    var nextLanPairing = sovereignLanPairingEnabled
                    let intent: PrivacyTransitionIntent = newValue
                        ? .engageAirGapHardLock
                        : (sovereignLanPairingEnabled
                            ? .enablePrivateLanOnly(alsoAllowPinnedDownloads: false)
                            : .enableVerifiedDownloadWindow)
                    let committed = Self.applyTransactionalPrivacyIntent(
                        intent,
                        airGapHardLock: &nextHardLock,
                        sovereignLanPairingEnabled: &nextLanPairing,
                        transferPolicy: transferPolicy,
                        networkController: networkController
                    ) { resolvedIntent in
                        if let onPrivacyIntentTransition {
                            return onPrivacyIntentTransition(resolvedIntent)
                        }
                        if let onPrivacyModeTransition {
                            return onPrivacyModeTransition(resolvedIntent.targetPrivacyMode)
                        }
                        onPrivacyModeChanged(resolvedIntent.targetPrivacyMode)
                        return true
                    }
                    airGapHardLock = nextHardLock
                    sovereignLanPairingEnabled = nextLanPairing
                    if committed {
                        lastTransitionError = nil
                        if newValue {
                            let policy = transferPolicy
                            let netController = networkController
                            Task { @MainActor in
                                await netController?.engageHardLock()
                                let snap = await policy.engageAirGapHardLockAndQuiesce()
                                lastQuiescenceReceipt = "Air-Gap epoch #\(snap.policyEpoch) quiesced (\(snap.cancelledTasks) cancelled, \(snap.activeRemaining) active)."
                            }
                        }
                    } else {
                        SelfwareHaptics.milestoneGuardrail()
                        lastTransitionError = "Privacy mode transition failed — rolled back to previous verified isolation state."
                    }
                }
            )) {
                VStack(alignment: .leading, spacing: 4) {
                    Text("Air-Gap Hard Lock")
                        .font(SelfwareTypography.cardTitle)
                        .foregroundStyle(SelfwarePalette.textPrimary)
                    Text("Enforces SovereignDeviceOnly (0). Immediately cancels in-flight downloads and LAN sessions.")
                        .font(SelfwareTypography.bodySecondary)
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
            if let transitionErr = lastTransitionError {
                Text(transitionErr)
                    .font(SelfwareTypography.monoCode.weight(.semibold))
                    .foregroundStyle(SelfwarePalette.statusBlockedInk)
                    .accessibilityIdentifier("sw.privacy.transitionError")
            }

            Divider().background(SelfwarePalette.hairline)

            Toggle(isOn: Binding(
                get: { sovereignLanPairingEnabled && !airGapHardLock },
                set: { newValue in
                    SelfwareHaptics.selection()
                    var nextHardLock = airGapHardLock
                    var nextLanPairing = sovereignLanPairingEnabled
                    let hadExplicitDownloadConsent = transferPolicy.downloadWindowExplicitlyUnlocked && !airGapHardLock
                    let intent: PrivacyTransitionIntent
                    if newValue {
                        intent = hadExplicitDownloadConsent
                            ? .enableLanAndDownloadWindow
                            : .enablePrivateLanOnly(alsoAllowPinnedDownloads: false)
                    } else {
                        intent = hadExplicitDownloadConsent
                            ? .enableVerifiedDownloadWindow
                            : .engageAirGapHardLock
                    }
                    let committed = Self.applyTransactionalPrivacyIntent(
                        intent,
                        airGapHardLock: &nextHardLock,
                        sovereignLanPairingEnabled: &nextLanPairing,
                        transferPolicy: transferPolicy,
                        networkController: networkController
                    ) { resolvedIntent in
                        if let onPrivacyIntentTransition {
                            return onPrivacyIntentTransition(resolvedIntent)
                        }
                        if let onPrivacyModeTransition {
                            return onPrivacyModeTransition(resolvedIntent.targetPrivacyMode)
                        }
                        onPrivacyModeChanged(resolvedIntent.targetPrivacyMode)
                        return true
                    }
                    airGapHardLock = nextHardLock
                    sovereignLanPairingEnabled = nextLanPairing
                    if committed {
                        lastTransitionError = nil
                    } else {
                        SelfwareHaptics.milestoneGuardrail()
                        lastTransitionError = "LAN pairing mode transition failed — rolled back to previous isolation state."
                    }
                }
            )) {
                VStack(alignment: .leading, spacing: 4) {
                    Text("Sovereign LAN Pairing")
                        .font(SelfwareTypography.cardTitle)
                        .foregroundStyle(SelfwarePalette.textPrimary)
                    Text("RFC-1918 LAN Ed25519 + Hardware-Attested Pairing with your desktop workstation. Never uses cloud servers.")
                        .font(SelfwareTypography.bodySecondary)
                        .foregroundStyle(SelfwarePalette.textSecondary)
                }
            }
            .frame(minHeight: SelfwareMetrics.minTouchTarget)
            .disabled(airGapHardLock)
            .tint(SelfwarePalette.chromeAccent)
            .accessibilityIdentifier("sw.privacy.lanToggle")
        }
        .selfwareCard()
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
                                .frame(minHeight: SelfwareMetrics.minTouchTarget - 8)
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
                    .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget - 8)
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
        .selfwareCard()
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
                .selfwareCard(background: SelfwarePalette.panelAlt, padding: 10)
            }
        }
        .selfwareCard()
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
        .selfwareCard()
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
        .selfwareCard()
    }

    // MARK: - 4-bit RotatedQ4_0 GPU KV Cache Telemetry

    public struct TelemetryBadgeResolution: Equatable, Sendable {
        public let label: String
        public let level: HonestStatusBadge.Level

        public init(label: String, level: HonestStatusBadge.Level) {
            self.label = label
            self.level = level
        }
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
                let cleaned = measuredKeychainAccessibleClass?
                    .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                guard !cleaned.isEmpty else {
                    return TelemetryBadgeResolution(label: "UNMEASURED", level: .partial)
                }
                let level: HonestStatusBadge.Level = cleaned.hasSuffix("ThisDeviceOnly") ? .verified : .partial
                return TelemetryBadgeResolution(label: cleaned, level: level)
            case .developmentFileFallback:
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
            }
        }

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
            provenance: vaultKeyProvenance,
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
            HStack {
                Text("Export Compliance Preflight")
                    .font(SelfwareTypography.bodySecondary)
                    .foregroundStyle(SelfwarePalette.textSecondary)
                Spacer()
                HonestStatusBadge(
                    SovereignExportComplianceDiagnostics.releasePreflightStatus.uppercased(),
                    level: .partial
                )
                .accessibilityIdentifier("sw.privacy.exportComplianceBadge")
            }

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
                    .frame(maxWidth: .infinity, minHeight: SelfwareMetrics.minTouchTarget)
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
                        .foregroundStyle(SelfwarePalette.chromeAccentInk)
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
                .tint(SelfwarePalette.chromeAccentInk)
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
