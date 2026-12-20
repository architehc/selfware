import Foundation
import SelfwareCoreBridge
import SelfwareSubstrateUI
import SwiftUI
#if os(macOS)
import AppKit
#endif

/// Resolves local GGUF model and encrypted vault directories for the native macOS Live Preview app.
private enum MacPreviewPaths {
    static func resolveModelsDirectory() -> URL {
        let env = ProcessInfo.processInfo.environment
        let fm = FileManager.default

        if let explicit = env["SELFWARE_MODELS_DIR"]?.trimmingCharacters(in: .whitespacesAndNewlines),
           !explicit.isEmpty
        {
            let expanded = (explicit as NSString).expandingTildeInPath
            return URL(fileURLWithPath: expanded, isDirectory: true)
        }

        if let bootEnv = env["SELFWARE_BOOT_DIR"]?.trimmingCharacters(in: .whitespacesAndNewlines),
           !bootEnv.isEmpty
        {
            let expanded = (bootEnv as NSString).expandingTildeInPath
            return URL(fileURLWithPath: expanded, isDirectory: true)
        }

        #if os(macOS)
        let defaultBootDir = fm.homeDirectoryForCurrentUser
            .appendingPathComponent("Library/Application Support/selfware/boot", isDirectory: true)
        var isDir: ObjCBool = false
        if fm.fileExists(atPath: defaultBootDir.path, isDirectory: &isDir), isDir.boolValue {
            return defaultBootDir
        }
        #endif

        let appSupport = fm.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? fm.temporaryDirectory
        return appSupport.appendingPathComponent("SelfwareSubstrate/models", isDirectory: true)
    }

    static func resolveVaultDirectory() -> URL {
        let env = ProcessInfo.processInfo.environment
        let fm = FileManager.default

        if let explicit = env["SELFWARE_VAULT_DIR"]?.trimmingCharacters(in: .whitespacesAndNewlines),
           !explicit.isEmpty
        {
            let expanded = (explicit as NSString).expandingTildeInPath
            return URL(fileURLWithPath: expanded, isDirectory: true)
        }

        let appSupport = fm.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? fm.temporaryDirectory
        return appSupport.appendingPathComponent("SelfwareSubstrate/vault", isDirectory: true)
    }
}

#if os(macOS)
/// Promotes the bare SwiftPM executable to a regular foreground macOS app with full keyboard focus.
private final class MacPreviewAppDelegate: NSObject, NSApplicationDelegate {
    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApplication.shared.setActivationPolicy(.regular)
        NSApplication.shared.activate(ignoringOtherApps: true)
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        true
    }
}
#endif

/// Native macOS 14+ Live Preview entry point hosting the exact shared `SelfwareSubstrateRootView`
/// linked directly against `libselfware_mobile.a` (FunctionGemma 270M + LFM3-1.7B GSQ-RCO on Metal).
@main
struct SelfwareSubstrateMacApp: App {
    #if os(macOS)
    @NSApplicationDelegateAdaptor(MacPreviewAppDelegate.self) private var appDelegate
    #endif

    @StateObject private var coordinator: SubstrateAppCoordinator

    init() {
        let modelsDir = MacPreviewPaths.resolveModelsDirectory()
        let vaultDir = MacPreviewPaths.resolveVaultDirectory()
        _coordinator = StateObject(
            wrappedValue: SubstrateAppCoordinator(
                modelsDirectory: modelsDir,
                vaultDirectory: vaultDir
            )
        )
    }

    var body: some Scene {
        WindowGroup("Selfware Substrate — Voice Morph Canvas") {
            SelfwareSubstrateRootView(coordinator: coordinator)
                .frame(minWidth: 820, minHeight: 620)
        }
        #if os(macOS)
        .defaultSize(width: 1040, height: 780)
        #endif
        .commands {
            CommandMenu("Substrate") {
                Button("New Voice Morph Canvas") {
                    coordinator.showVoiceMorphCanvas()
                }
                .keyboardShortcut("n", modifiers: [.command])

                Button("Reload Local GGUF Weights") {
                    coordinator.loadLocalModels()
                }
                .keyboardShortcut("r", modifiers: [.command])

                Divider()

                Button("Refresh Encrypted Vault & Privacy Ledger") {
                    coordinator.refreshFromCore()
                }
                .keyboardShortcut("l", modifiers: [.command, .shift])
            }
        }
    }
}
