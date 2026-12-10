// swift-tools-version: 5.9
import PackageDescription
let package = Package(name: "TunaKVM", platforms: [.macOS(.v13)], products: [
    .executable(name: "tunakvm-macos-displayd", targets: ["TunaKvmDisplayd"]),
    .executable(name: "tunakvm-macos-bridge", targets: ["TunaKvmMacBridge"])
], targets: [
    .target(name: "DisplayAPI", linkerSettings: [.linkedFramework("CoreGraphics"), .linkedFramework("Foundation")]),
    .executableTarget(name: "TunaKvmDisplayd", dependencies: ["DisplayAPI"]),
    .executableTarget(name: "TunaKvmMacBridge", linkerSettings: [.linkedFramework("ScreenCaptureKit"), .linkedFramework("VideoToolbox"), .linkedFramework("IOKit"), .linkedFramework("AppKit")])
])
