// swift-tools-version:6.0
import PackageDescription

let package = Package(
    name: "UseComputer",
    platforms: [.macOS(.v14)],
    targets: [
        .executableTarget(name: "UseComputer", swiftSettings: [.swiftLanguageMode(.v5)]),
        .testTarget(name: "UseComputerTests", dependencies: ["UseComputer"], swiftSettings: [.swiftLanguageMode(.v5)]),
    ]
)
