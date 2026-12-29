import SelfwareCoreBridge
import SelfwareSubstrateUI
import SwiftUI

#if SELFWARE_IOS_APP_ENTRY
/// Minimal iOS App entry point for the XcodeGen-generated `SelfwareSubstrate` target.
/// Shares 100% of the 27-widget Voice Morph Canvas UI from `SelfwareSubstrateUI`.
@main
struct SelfwareSubstrateIOSAppEntry: App {
    @StateObject private var coordinator: SubstrateAppCoordinator
    @StateObject private var orbController: FloatingPhiOrbController
    private let initialSheet: SubstrateModalSheet?

    init() {
        SovereignBackgroundScheduler.registerStartupTasksIfNeeded()
        let coord = SubstrateAppCoordinator()
        let orb = FloatingPhiOrbController()
        var sheet: SubstrateModalSheet? = nil

        #if DEBUG
        let env = ProcessInfo.processInfo.environment
        if let rawPersona = env["SELFWARE_SIM_PERSONA"],
           let persona = PersonaId.fromWire(rawPersona)
        {
            coord.setPersona(persona)
        }
        if let rawState = env["SELFWARE_SIM_STATE"],
           let exprState = MascotExpressionState.fromWire(rawState)
        {
            coord.debugPreviewExpressionOverride = exprState
            switch exprState {
            case .activePeripheral:
                coord.activePeripheralName = "BLE Pulse Ox"
            case .skepticalError:
                coord.lastOperationError = "Validation mismatch caught locally."
            case .success:
                coord.recentSuccessActive = true
            default:
                break
            }
        }
        if env["SELFWARE_SIM_OPEN_RING"] == "1" {
            orb.openRing()
        }
        if env["SELFWARE_SIM_CALM"] == "1" {
            coord.debugForceCalmMode = true
        }
        if env["SELFWARE_SIM_SHEET"] == "privacy" {
            coord.refreshPeripheralAudit()
            sheet = .privacyPeripherals
        } else if env["SELFWARE_SIM_SHEET"] == "models" {
            coord.evaluateModelCompatibility(verifySha256: true)
            sheet = .models
        } else if env["SELFWARE_SIM_SHEET"] == "workspace" {
            sheet = .workspaceScm
        } else if env["SELFWARE_SIM_SHEET"] == "pq_wallet" {
            sheet = .pqWallet
        } else if env["SELFWARE_SIM_SHEET"] == "live_sculptor" {
            sheet = .liveSculptor
        } else if env["SELFWARE_SIM_SHEET"] == "pq_percolator_publish" {
            sheet = .pqPercolatorPublish
        } else if env["SELFWARE_SIM_SHEET"] == "hardware_setup_poh" {
            sheet = .hardwareSetupPoh
        } else if env["SELFWARE_SIM_SHEET"] == "markdown_context" {
            sheet = .markdownContext
        } else if env["SELFWARE_SIM_SHEET"] == "switch" {
            coord.refreshMedicalTemplates()
            sheet = .switchApp
        } else if env["SELFWARE_SIM_SHEET"] == "health" {
            coord.showHealthDiagnosticsSheet = true
        } else if env["SELFWARE_SIM_SHEET"] == "loading_gallery" {
            if let rawStyle = env["SELFWARE_SIM_LOADING_STYLE"] {
                coord.previewLoadingCanvasStyle = SovereignLoadingCanvasStyle.fromWireId(rawStyle)
            }
            sheet = .loadingGallery
        } else if env["SELFWARE_SIM_SHEET"] == "invisible_forces_coach" || env["SELFWARE_SIM_SHEET"] == "invisible_forces" {
            sheet = .invisibleForcesCoach
        } else if env["SELFWARE_SIM_SHEET"] == "nano_banana_wait" || env["SELFWARE_SIM_SHEET"] == "nano_banana" {
            if let rawScene = env["SELFWARE_SIM_NANO_SCENE"] {
                coord.previewNanoBananaScene = NanoBananaWaitScene.fromWireId(rawScene)
            }
            sheet = .nanoBananaWait
        }
        #endif

        // Also support BrowserStack real-device preview routes in Release builds (0 B cloud).
        let launchEnv = ProcessInfo.processInfo.environment
        if sheet == nil, let resolvedRoute = SubstrateModalSheet.fromLaunchEnvironment(launchEnv) {
            switch resolvedRoute {
            case .privacyPeripherals:
                coord.refreshPeripheralAudit()
            case .models:
                coord.evaluateModelCompatibility(verifySha256: true)
            case .switchApp:
                coord.refreshMedicalTemplates()
            case .loadingGallery:
                if let rawStyle = launchEnv["SELFWARE_SIM_LOADING_STYLE"] {
                    coord.previewLoadingCanvasStyle = SovereignLoadingCanvasStyle.fromWireId(rawStyle)
                }
            case .nanoBananaWait:
                if let rawScene = launchEnv["SELFWARE_SIM_NANO_SCENE"] {
                    coord.previewNanoBananaScene = NanoBananaWaitScene.fromWireId(rawScene)
                }
            default:
                break
            }
            sheet = resolvedRoute
        }

        self._coordinator = StateObject(wrappedValue: coord)
        self._orbController = StateObject(wrappedValue: orb)
        self.initialSheet = sheet
    }

    var body: some Scene {
        WindowGroup {
            Group {
                if ProcessInfo.processInfo.arguments.contains("--selfware-phys-pos6") {
                    PhysicalDeviceSecurityPositivePathsView()
                } else if ProcessInfo.processInfo.arguments.contains("--selfware-long-horizon-gate") {
                    MobileLongHorizonAcceptanceGateView()
                } else if ProcessInfo.processInfo.arguments.contains("--selfware-tool-verify") {
                    RealDeviceToolExecutionView()
                } else if ProcessInfo.processInfo.arguments.contains("--selfware-customize-demo") {
                    CustomizeAppDemoView()
                } else if ProcessInfo.processInfo.arguments.contains("--selfware-device-probe") {
                    DeviceLibraryAndEndpointProbeView()
                } else if ProcessInfo.processInfo.arguments.contains("--selfware-default-apps-showcase") {
                    DefaultAppScaffoldsShowcaseView()
                } else if ProcessInfo.processInfo.arguments.contains("--selfware-live-sculptor") {
                    NavigationStack {
                        LiveUiSculptorCanvasView(
                            initialState: LiveUiSculptorState(hardwareIdentity: DeviceHardwareIdentity.current)
                        )
                            .navigationTitle("Live UI Sculptor")
                            .navigationBarTitleDisplayMode(.inline)
                            .toolbar(.hidden, for: .navigationBar)
                    }
                } else if ProcessInfo.processInfo.arguments.contains("--selfware-markdown-context") {
                    NavigationStack {
                        MarkdownContextWorkspaceView(
                            hardwareIdentity: DeviceHardwareIdentity.current
                        )
                            .navigationTitle("Markdown Context")
                            .navigationBarTitleDisplayMode(.inline)
                            .toolbar(.hidden, for: .navigationBar)
                    }
                } else if ProcessInfo.processInfo.arguments.contains("--selfware-pq-percolator-publish") {
                    PqWalletPercolatorAndPublishView()
                } else if ProcessInfo.processInfo.arguments.contains("--selfware-setup-poh-pq") {
                    HardwareSetupAndHumanPqView()
                } else if ProcessInfo.processInfo.arguments.contains("--selfware-loading-gallery") {
                    SovereignFlowyLoadingGalleryView(
                        initialSelectedStyle: SovereignLoadingCanvasStyle.fromWireId(
                            ProcessInfo.processInfo.environment["SELFWARE_SIM_LOADING_STYLE"]
                        ),
                        zeroEgressVerified: coordinator.isMeasuredZeroEgressActive,
                        osSocketPosture: coordinator.ledger.osSocketPosture,
                        txAccountingBasis: coordinator.ledger.txAccountingBasis,
                        ledgerDegraded: coordinator.ledger.ledgerDegraded,
                        isNativeLedgerBacked: coordinator.isNativeLedgerBacked
                    )
                } else if ProcessInfo.processInfo.arguments.contains("--selfware-invisible-forces") {
                    InvisibleForcesAndCoachView(
                        client: coordinator.healthCoreClient,
                        airGapHardLock: coordinator.airGapHardLock,
                        onClose: nil
                    )
                } else {
                    SelfwareSubstrateRootView(
                        coordinator: coordinator,
                        orbController: orbController,
                        initialSheet: initialSheet
                    )
                }
            }
            .preferredColorScheme(coordinator.appearanceMode.preferredColorScheme)
        }
    }
}
#endif
