// swift-tools-version: 5.9
// The swift-tools-version declares the minimum version of Swift required to build this package.

import Foundation
import PackageDescription

func resolveLinkedRustLibDir() -> String? {
    let fm = FileManager.default
    if let raw = ProcessInfo.processInfo.environment["SELFWARE_MOBILE_LIB_DIR"]?
        .trimmingCharacters(in: .whitespacesAndNewlines),
        !raw.isEmpty
    {
        let resolved = URL(fileURLWithPath: raw).standardizedFileURL.path
        let staticLib = URL(fileURLWithPath: resolved).appendingPathComponent("libselfware_mobile.a").path
        if fm.fileExists(atPath: staticLib) {
            return resolved
        }
    }

    let packageRoot = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
    let repoTargetRoot = packageRoot
        .deletingLastPathComponent()
        .deletingLastPathComponent()
        .deletingLastPathComponent()
        .appendingPathComponent("target", isDirectory: true)

    let candidateDirs = [
        repoTargetRoot.appendingPathComponent("release", isDirectory: true),
        repoTargetRoot.appendingPathComponent("debug", isDirectory: true),
    ]

    var bestDir: String?
    var bestMtime: Date = .distantPast
    for dir in candidateDirs {
        let archive = dir.appendingPathComponent("libselfware_mobile.a")
        guard fm.fileExists(atPath: archive.path) else { continue }
        let mtime = (try? fm.attributesOfItem(atPath: archive.path)[.modificationDate] as? Date) ?? .distantPast
        if bestDir == nil || mtime > bestMtime {
            bestDir = dir.standardizedFileURL.path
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
        "_sw_mobile_voice_command_v2",
        "_sw_mobile_build_or_edit_micro_app_v2",
        "_sw_mobile_cancel_operation",
        "_sw_mobile_sign_mesh_poll_headers",
        "_sw_mobile_record_network_outcome",
        "_sw_mobile_build_widget_action_json",
    ]
    var flags: [String] = []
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
    [
        .unsafeFlags(
            ["-L\(rustLibDir)", "\(rustLibDir)/libselfware_mobile.a"]
                + optionalRustArchiveForceSymbolFlags(rustLibDir: rustLibDir)
        ),
        .linkedLibrary("objc"),
        .linkedFramework("Metal", .when(platforms: [.macOS])),
        .linkedFramework("Foundation", .when(platforms: [.macOS])),
        .linkedFramework("Security", .when(platforms: [.macOS])),
        .linkedFramework("CryptoKit", .when(platforms: [.macOS])),
        .linkedFramework("LocalAuthentication", .when(platforms: [.macOS])),
        .linkedFramework("Speech", .when(platforms: [.macOS])),
        .linkedFramework("AVFoundation", .when(platforms: [.macOS])),
        .linkedFramework("AppKit", .when(platforms: [.macOS])),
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
            .linkedFramework("LocalAuthentication"),
        ]
    ),
    .target(
        name: "SelfwareSubstrateUI",
        dependencies: ["SelfwareCoreBridge"],
        path: "Sources/SelfwareSubstrateUI",
        linkerSettings: [
            .linkedFramework("SwiftUI"),
            .linkedFramework("Speech"),
            .linkedFramework("AVFoundation"),
            .linkedFramework("CryptoKit"),
            .linkedFramework("Metal"),
            .linkedFramework("LocalAuthentication"),
            .linkedFramework("CoreLocation"),
            .linkedFramework("Network"),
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
