// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "MkvPlayer",
    platforms: [
        .macOS(.v14)
    ],
    products: [
        .executable(name: "MkvPlayer", targets: ["MkvPlayer"])
    ],
    targets: [
        .executableTarget(
            name: "MkvPlayer",
            path: "Sources/MkvPlayer",
            linkerSettings: [
                .linkedFramework("AVFoundation"),
                .linkedFramework("AVKit"),
                .linkedFramework("AppKit"),
                .linkedFramework("SwiftUI"),
            ]
        )
    ]
)
