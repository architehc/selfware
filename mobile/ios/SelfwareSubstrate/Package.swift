// swift-tools-version: 5.9
// The swift-tools-version declares the minimum version of Swift required to build this package.

import Foundation
import PackageDescription

func resolveLinkedRustLibDir() -> String? {
    let env = ProcessInfo.processInfo.environment
    if let raw = env["SELFWARE_MOBILE_LIB_DIR"]?
        .trimmingCharacters(in: .whitespacesAndNewlines),
       !raw.isEmpty
    {
        let resolved = URL(fileURLWithPath: raw).standardizedFileURL.path
        let staticLib = URL(fileURLWithPath: resolved).appendingPathComponent("libselfware_mobile.a").path
        if FileManager.default.fileExists(atPath: staticLib) {
            return resolved
        }
        return nil
    }
    // Never inject macOS `.unsafeFlags` when resolved as a package dependency inside Xcode / xcodebuild iOS builds.
    let isXcodeBuild = env["XCODE_PRODUCT_BUILD_VERSION"] != nil
        || env["__CFBundleIdentifier"] == "com.apple.dt.Xcode"
        || (env["SDKROOT"] ?? "").lowercased().contains("iphone")
    guard !isXcodeBuild else {
        return nil
    }
    let packageDir = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
    for candidateRel in ["../../../target/release", "../../../target/debug"] {
        let candidateDir = packageDir.appendingPathComponent(candidateRel).standardizedFileURL
        let staticLib = candidateDir.appendingPathComponent("libselfware_mobile.a").path
        if FileManager.default.fileExists(atPath: staticLib) {
            return candidateDir.path
        }
    }
    return nil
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
        .unsafeFlags(["-L\(rustLibDir)", "\(rustLibDir)/libselfware_mobile.a"], .when(platforms: [.macOS])),
        .linkedLibrary("objc", .when(platforms: [.macOS])),
        .linkedFramework("Metal", .when(platforms: [.macOS])),
        .linkedFramework("Foundation", .when(platforms: [.macOS])),
        .linkedFramework("Security", .when(platforms: [.macOS])),
        .linkedFramework("Speech", .when(platforms: [.macOS])),
        .linkedFramework("Vision", .when(platforms: [.macOS])),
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
            .linkedFramework("AVFoundation"),
            .linkedFramework("LocalAuthentication"),
            .linkedFramework("CoreBluetooth"),
            .linkedFramework("CoreLocation"),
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
            .linkedFramework("Metal"),
            .linkedFramework("CoreML"),
            .linkedFramework("LocalAuthentication"),
            .linkedFramework("CoreImage"),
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
