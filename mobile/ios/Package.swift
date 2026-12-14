// swift-tools-version: 6.0

import PackageDescription

let package = Package(
    name: "OrbynMobile",
    platforms: [
        .iOS(.v17),
        .macOS(.v14),
    ],
    products: [
        .library(
            name: "OrbynMobile",
            targets: ["OrbynMobile"]
        ),
    ],
    targets: [
        .target(
            name: "OrbynMobile",
            path: "Sources/OrbynMobile"
        ),
        .testTarget(
            name: "OrbynMobileTests",
            dependencies: ["OrbynMobile"],
            path: "Tests/OrbynMobileTests"
        ),
    ]
)
