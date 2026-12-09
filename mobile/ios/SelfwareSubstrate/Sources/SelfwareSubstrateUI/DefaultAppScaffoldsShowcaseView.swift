import Foundation
import SelfwareCoreBridge
import SwiftUI

/// Interactive real-device showcase view for all 10 built-in Default Phone App Scaffolds
/// and their 30 composable evolution pathways (`0 B` cloud egress, hardware Keychain AES-256-GCM vault).
public struct DefaultAppScaffoldsShowcaseView: View {
    @State private var client: SelfwareCoreClient?
    @State private var scaffolds: [DefaultAppScaffoldSpec] = []
    @State private var currentIndex: Int = 0
    @State private var activeBundle: MicroAppBundle?
    @State private var activeRendered: RenderedAppState?
    @State private var activePathways: [String] = []
    @State private var appState: [String: String] = [:]
    @State private var statusBanner: String = "Initializing sovereign vault..."
    @State private var cloudEgressBytes: UInt64 = 0
    @State private var errorMessage: String?

    public init() {}

    private var currentSpec: DefaultAppScaffoldSpec? {
        guard currentIndex >= 0, currentIndex < scaffolds.count else { return nil }
        return scaffolds[currentIndex]
    }

    public var body: some View {
        VStack(spacing: 0) {
            // Compact real-device control strip with explicit accessibility identifiers for XCUITest
            VStack(spacing: 6) {
                HStack(spacing: 8) {
                    SelfwareBrandMarkView(size: 26)
                        .accessibilityIdentifier("showcase_brand_logo")
                    Text(currentSpec.map { "\($0.title)" } ?? "Default Apps Showcase")
                        .font(.subheadline.weight(.bold))
                        .lineLimit(1)
                        .accessibilityIdentifier("showcase_app_title")
                    Spacer()
                    Text("\(scaffolds.isEmpty ? 0 : currentIndex + 1)/\(scaffolds.count) · v\(activeBundle?.version ?? 0)")
                        .font(.caption.monospaced().weight(.semibold))
                        .padding(.horizontal, 8)
                        .padding(.vertical, 3)
                        .background(Color.blue.opacity(0.12))
                        .clipShape(Capsule())
                        .accessibilityIdentifier("showcase_version_badge")
                }

                HStack(spacing: 8) {
                    Text(statusBanner)
                        .font(.caption2.monospaced())
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .accessibilityIdentifier("showcase_status_label")
                    Spacer()
                    Text("Cloud: \(cloudEgressBytes) B")
                        .font(.caption2.monospaced().weight(.semibold))
                        .foregroundStyle(.green)
                        .accessibilityIdentifier("showcase_egress_label")
                }

                HStack(spacing: 8) {
                    Button("Evolve All 3") {
                        evolveAllPathwaysForCurrent()
                    }
                    .buttonStyle(.borderedProminent)
                    .controlSize(.small)
                    .disabled(activePathways.count >= 3 || activeBundle == nil)
                    .accessibilityIdentifier("showcase_evolve_all_btn")

                    Button("Undo") {
                        rollbackCurrent()
                    }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                    .disabled((activeBundle?.version ?? 1) <= 1)
                    .accessibilityIdentifier("showcase_rollback_btn")

                    Spacer()

                    Button("Next App") {
                        advanceScaffold()
                    }
                    .buttonStyle(.bordered)
                    .controlSize(.small)
                    .disabled(scaffolds.isEmpty)
                    .accessibilityIdentifier("showcase_next_app_btn")
                }
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 10)
            .background(Color(red: 0.965, green: 0.969, blue: 0.976))

            Divider()

            if let err = errorMessage {
                Text("Error: \(err)")
                    .font(.caption.monospaced())
                    .foregroundStyle(.red)
                    .padding()
                    .accessibilityIdentifier("showcase_error_label")
                Spacer()
            } else if let bundle = activeBundle {
                SubstrateRendererView(
                    bundle: bundle,
                    renderedState: activeRendered,
                    inferenceMode: .neuralLive,
                    computeBackend: "Apple Metal (FunctionGemma 270M ONNX-GQA)",
                    thermalThrottled: false,
                    viewportOverride: nil,
                    appState: $appState,
                    onDispatchAction: { actionId, inputs, searchQuery, activeTab in
                        dispatchLiveAction(
                            appId: bundle.appId,
                            actionId: actionId,
                            inputs: inputs,
                            searchQuery: searchQuery,
                            activeTab: activeTab
                        )
                    },
                    onVoicePrompt: { _ in },
                    onRollback: { _ in rollbackCurrent() }
                )
            } else {
                Spacer()
                ProgressView("Loading Sovereign Scaffolds...")
                Spacer()
            }
        }
        .preferredColorScheme(.light)
        .onAppear {
            bootstrapIfNeeded()
        }
    }

    private func bootstrapIfNeeded() {
        guard client == nil else { return }
        do {
            let fm = FileManager.default
            let docs = try fm.url(for: .documentDirectory, in: .userDomainMask, appropriateFor: nil, create: true)
            let runDir = docs.appendingPathComponent("default_apps_showcase_\(UUID().uuidString.prefix(8))", isDirectory: true)
            let modelsDir = runDir.appendingPathComponent("models", isDirectory: true)
            let vaultDir = runDir.appendingPathComponent("vault", isDirectory: true)
            try fm.createDirectory(at: modelsDir, withIntermediateDirectories: true)
            try fm.createDirectory(at: vaultDir, withIntermediateDirectories: true)

            let keychain = SelfwareKeychainVaultKey(
                service: "design.selfware.substrate.showcase",
                account: "default-apps-showcase-key"
            )
            let rt = try SelfwareCoreClient(
                modelsDirectory: modelsDir,
                vaultDirectory: vaultDir,
                keychain: keychain,
                privacyMode: .sovereignDeviceOnly,
                maxContext: 4096,
                kvPrecision: .q8_0
            )
            let catalog = try rt.listDefaultAppScaffolds()
            self.client = rt
            self.scaffolds = catalog.scaffolds
            self.cloudEgressBytes = catalog.cloudEgressBytes
            self.currentIndex = 0
            installCurrentScaffold(rt: rt)
        } catch {
            self.errorMessage = error.localizedDescription
        }
    }

    private func installCurrentScaffold(rt: SelfwareCoreClient? = nil) {
        guard let activeClient = rt ?? client, let spec = currentSpec else { return }
        do {
            let res = try activeClient.installDefaultAppScaffold(spec.scaffoldId, seedDemoData: true)
            self.activeBundle = res.bundle
            self.activeRendered = res.renderedState
            self.activePathways = res.activePathways
            self.appState = [:]
            self.cloudEgressBytes = res.cloudEgressBytes
            self.statusBanner = "v\(res.bundle.version) scaffold · \(spec.scaffoldId)"
            self.errorMessage = nil
        } catch {
            self.errorMessage = error.localizedDescription
        }
    }

    private func evolveAllPathwaysForCurrent() {
        guard let activeClient = client, let spec = currentSpec else { return }
        do {
            for pw in spec.pathways where !activePathways.contains(pw.pathwayId) {
                let evolved = try activeClient.evolveDefaultAppPathway(
                    scaffoldId: spec.scaffoldId,
                    pathwayId: pw.pathwayId
                )
                self.activeBundle = evolved.bundle
                self.activeRendered = evolved.renderedState
                self.activePathways = evolved.activePathways
                self.cloudEgressBytes = evolved.cloudEgressBytes
            }
            self.statusBanner = "v\(activeBundle?.version ?? 4) evolved (\(activePathways.count) pathways) · \(spec.scaffoldId)"
            self.errorMessage = nil
        } catch {
            self.errorMessage = error.localizedDescription
        }
    }

    private func rollbackCurrent() {
        guard let activeClient = client, let spec = currentSpec else { return }
        do {
            let rolled = try activeClient.rollbackMicroApp(appId: spec.scaffoldId)
            self.activeBundle = rolled
            self.statusBanner = "Rolled back to v\(rolled.version) · \(spec.scaffoldId)"
            self.errorMessage = nil
        } catch {
            self.errorMessage = error.localizedDescription
        }
    }

    private func advanceScaffold() {
        guard !scaffolds.isEmpty else { return }
        currentIndex = (currentIndex + 1) % scaffolds.count
        installCurrentScaffold()
    }

    private func dispatchLiveAction(
        appId: String,
        actionId: String,
        inputs: [String: Any],
        searchQuery: String?,
        activeTab: String?
    ) {
        guard let activeClient = client else { return }
        do {
            let res = try activeClient.dispatchAction(
                appId: appId,
                actionId: actionId,
                inputs: inputs,
                searchQuery: searchQuery,
                activeTab: activeTab
            )
            self.activeRendered = res.renderedState
            self.statusBanner = "Action '\(actionId)' ok · v\(res.renderedState.version)"
        } catch {
            self.statusBanner = "Guardrail: \(error.localizedDescription)"
        }
    }
}
