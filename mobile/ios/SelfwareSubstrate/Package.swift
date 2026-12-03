// swift-tools-version: 5.9
// The swift-tools-version declares the minimum version of Swift required to build this package.

import PackageDescription

let package = Package(
    name: "SelfwareSubstrate",
    defaultLocalization: "en",
    platforms: [
        .iOS(.v17),
        .macOS(.v14),
    ],
    products: [
        .library(
            name: "SelfwareCoreBridge",
            targets: ["SelfwareCoreBridge"]
        ),
        .library(
            name: "SelfwareSubstrateUI",
            targets: ["SelfwareSubstrateUI"]
        ),
    ],
    targets: [
        // C-ABI binding target referencing ../../../crates/selfware-mobile/include/selfware_mobile.h
        // via Sources/CSelfwareMobile/include/c_selfware_mobile.h.
        // When packaging for release iOS builds, link SelfwareCore.xcframework produced by
        // `.github/workflows/mobile-ci.yml` (`xcodebuild -create-xcframework`).
        .target(
            name: "CSelfwareMobile",
            path: "Sources/CSelfwareMobile",
            publicHeadersPath: "include",
            cSettings: [
                .headerSearchPath("include"),
            ]
        ),
        .target(
            name: "SelfwareCoreBridge",
            dependencies: ["CSelfwareMobile"],
            path: "Sources/SelfwareCoreBridge",
            linkerSettings: [
                .linkedFramework("Security"),
                .linkedFramework("Foundation"),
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
            ]
        ),
        .testTarget(
            name: "SelfwareSubstrateUITests",
            dependencies: ["SelfwareSubstrateUI", "SelfwareCoreBridge"],
            path: "Tests/SelfwareSubstrateUITests"
        ),
    ]
)
