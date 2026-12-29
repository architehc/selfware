// swift-tools-version: 5.9
// The swift-tools-version declares the minimum version of Swift required to build this package.

import Foundation
import PackageDescription

func resolveLinkedRustLibDir() -> String? {
    let fm = FileManager.default
    let env = ProcessInfo.processInfo.environment

    for envKey in ["SELFWARE_IOS_LIB_SEARCH_PATH", "SELFWARE_MOBILE_LIB_DIR"] {
        if let raw = env[envKey]?.trimmingCharacters(in: .whitespacesAndNewlines),
           !raw.isEmpty
        {
            let resolved = URL(fileURLWithPath: raw).standardizedFileURL.path
            let staticLib = URL(fileURLWithPath: resolved).appendingPathComponent("libselfware_mobile.a").path
            let dylib = URL(fileURLWithPath: resolved).appendingPathComponent("libselfware_mobile.dylib").path
            if fm.fileExists(atPath: staticLib) || fm.fileExists(atPath: dylib) {
                return resolved
            }
        }
    }

    // Never inject macOS `.unsafeFlags` when resolved as a package dependency inside Xcode / xcodebuild iOS builds.
    let isXcodeBuild = env["XCODE_PRODUCT_BUILD_VERSION"] != nil
        || env["__CFBundleIdentifier"] == "com.apple.dt.Xcode"
        || (env["SDKROOT"] ?? "").lowercased().contains("iphone")
    guard !isXcodeBuild else {
        return nil
    }

    let packageDir = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
    let candidateRels = ["../../../target/release", "../../../target/debug"]

    var bestDir: String?
    var bestMtime: Date = .distantPast
    for candidateRel in candidateRels {
        let candidateDir = packageDir.appendingPathComponent(candidateRel, isDirectory: true).standardizedFileURL
        let archive = candidateDir.appendingPathComponent("libselfware_mobile.a")
        guard fm.fileExists(atPath: archive.path) else { continue }
        let mtime = (try? fm.attributesOfItem(atPath: archive.path)[.modificationDate] as? Date) ?? .distantPast
        if bestDir == nil || mtime > bestMtime {
            bestDir = candidateDir.path
            bestMtime = mtime
        }
    }
    return bestDir
}

func optionalRustArchiveForceSymbolFlags(rustLibDir: String) -> [String] {
    let archiveURL = URL(fileURLWithPath: rustLibDir).appendingPathComponent("libselfware_mobile.a")
    guard let archiveBytes = try? Data(contentsOf: archiveURL, options: [.mappedIfSafe]) else {
        return []
    }
    let dynamicExports = [
        "_sw_mobile_cancel_active",
        "_sw_mobile_notify_lifecycle_urgent",
        "_sw_mobile_voice_command_v2",
        "_sw_mobile_voice_command_with_context_v2",
        "_sw_mobile_build_or_edit_micro_app_v2",
        "_sw_mobile_cancel_operation",
        "_sw_mobile_sign_mesh_poll_headers",
        "_sw_mobile_record_network_outcome",
        "_sw_mobile_build_widget_action_json",
        "_sw_mobile_set_debug_test_seams_json",
        "_sw_mobile_commit_guarded_mutation_json",
        "_sw_mobile_reconcile_mutation_checkpoints_json",
        "_sw_mobile_propose_model_fallback_json",
        "_sw_mobile_notify_connectivity_transition_json",
        "_sw_mobile_model_role_policy_json",
    ]
    var flags: [String] = ["-Xlinker", "-export_dynamic"]
    for sym in dynamicExports {
        if archiveBytes.range(of: Data(sym.utf8)) != nil {
            flags.append(contentsOf: ["-Xlinker", "-u", "-Xlinker", sym])
        }
    }
    return flags
}

let linkedRustLibDir = resolveLinkedRustLibDir()

var products: [Product] = [
    .library(
        name: "SelfwareCoreBridge",
        targets: ["SelfwareCoreBridge"]
    ),
    .library(
        name: "SelfwareSubstrateUI",
        targets: ["SelfwareSubstrateUI"]
    ),
]

let macRustLinkerSettings: [LinkerSetting] = linkedRustLibDir.map { rustLibDir in
    let staticArchivePath = URL(fileURLWithPath: rustLibDir).appendingPathComponent("libselfware_mobile.a").path
    let rustLinkFlags: [String]
    if FileManager.default.fileExists(atPath: staticArchivePath) {
        rustLinkFlags = ["-L\(rustLibDir)", staticArchivePath]
            + optionalRustArchiveForceSymbolFlags(rustLibDir: rustLibDir)
    } else {
        rustLinkFlags = [
            "-L\(rustLibDir)",
            "-lselfware_mobile",
            "-Xlinker", "-rpath", "-Xlinker", rustLibDir,
        ]
    }
    return [
        .unsafeFlags(
            rustLinkFlags,
            .when(platforms: [.macOS])
        ),
        .linkedLibrary("objc", .when(platforms: [.macOS])),
        .linkedFramework("Metal", .when(platforms: [.macOS])),
        .linkedFramework("Foundation", .when(platforms: [.macOS])),
        .linkedFramework("Security", .when(platforms: [.macOS])),
        .linkedFramework("CryptoKit", .when(platforms: [.macOS])),
        .linkedFramework("DeviceCheck", .when(platforms: [.macOS])),
        .linkedFramework("LocalAuthentication", .when(platforms: [.macOS])),
        .linkedFramework("Speech", .when(platforms: [.macOS])),
        .linkedFramework("Vision", .when(platforms: [.macOS])),
        .linkedFramework("AVFoundation", .when(platforms: [.macOS])),
        .linkedFramework("AppKit", .when(platforms: [.macOS])),
        .linkedFramework("CoreLocation", .when(platforms: [.macOS])),
        .linkedFramework("Network", .when(platforms: [.macOS])),
        .linkedFramework("CoreBluetooth", .when(platforms: [.macOS])),
        .linkedFramework("CoreML", .when(platforms: [.macOS])),
        .linkedFramework("CoreImage", .when(platforms: [.macOS])),
    ]
} ?? []

var targets: [Target] = [
    // C-ABI binding target referencing ../../../crates/selfware-mobile/include/selfware_mobile.h
    // via Sources/CSelfwareMobile/include/c_selfware_mobile.h.
    // When packaging for release iOS builds, link SelfwareCore.xcframework produced by
    // `.github/workflows/mobile-ci.yml` (`xcodebuild -create-xcframework`).
    .target(
        name: "CSelfwareMobileABI",
        path: "Sources/CSelfwareMobile",
        publicHeadersPath: "include",
        cSettings: [
            .headerSearchPath("include"),
        ]
    ),
    .target(
        name: "SelfwareCoreBridge",
        dependencies: ["CSelfwareMobileABI"],
        path: "Sources/SelfwareCoreBridge",
        linkerSettings: [
            .linkedFramework("Security"),
            .linkedFramework("Foundation"),
            .linkedFramework("CryptoKit"),
            .linkedFramework("DeviceCheck"),
            .linkedFramework("Metal"),
            .linkedFramework("AVFoundation"),
            .linkedFramework("LocalAuthentication"),
            .linkedFramework("CoreBluetooth"),
            .linkedFramework("CoreLocation"),
            .linkedFramework("Network"),
            .linkedFramework("UIKit", .when(platforms: [.iOS])),
            .linkedFramework("CoreMotion", .when(platforms: [.iOS])),
            .linkedFramework("CoreHaptics", .when(platforms: [.iOS])),
            .linkedFramework("CoreNFC", .when(platforms: [.iOS])),
        ]
    ),
    .target(
        name: "SelfwareSubstrateUI",
        dependencies: ["SelfwareCoreBridge"],
        path: "Sources/SelfwareSubstrateUI",
        resources: [
            .process("Resources"),
        ],
        linkerSettings: [
            .linkedFramework("SwiftUI"),
            .linkedFramework("Speech"),
            .linkedFramework("Vision"),
            .linkedFramework("AVFoundation"),
            .linkedFramework("CryptoKit"),
            .linkedFramework("DeviceCheck"),
            .linkedFramework("Metal"),
            .linkedFramework("CoreML"),
            .linkedFramework("LocalAuthentication"),
            .linkedFramework("CoreImage"),
            .linkedFramework("CoreLocation"),
            .linkedFramework("Network"),
            .linkedFramework("CoreMotion", .when(platforms: [.iOS])),
            .linkedFramework("CoreHaptics", .when(platforms: [.iOS])),
            .linkedFramework("CoreNFC", .when(platforms: [.iOS])),
        ]
    ),
    .testTarget(
        name: "SelfwareSubstrateUITests",
        dependencies: ["SelfwareSubstrateUI", "SelfwareCoreBridge"],
        path: "Tests/SelfwareSubstrateUITests",
        linkerSettings: macRustLinkerSettings
    ),
]

if linkedRustLibDir != nil {
    products.append(
        .executable(
            name: "SelfwareSubstrateMacApp",
            targets: ["SelfwareSubstrateMacApp"]
        )
    )
    targets.append(
        .executableTarget(
            name: "SelfwareSubstrateMacApp",
            dependencies: ["SelfwareCoreBridge", "SelfwareSubstrateUI"],
            path: "Sources/SelfwareSubstrateMacApp",
            linkerSettings: macRustLinkerSettings
        )
    )
}

let package = Package(
    name: "SelfwareSubstrate",
    defaultLocalization: "en",
    platforms: [
        .iOS(.v17),
        .macOS(.v14),
    ],
    products: products,
    targets: targets
)
