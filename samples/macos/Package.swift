// swift-tools-version: 6.0
import PackageDescription

// The macOS authorization sample: a standalone SwiftUI app that consumes the
// published NativeOIDC package through Swift Package Manager and runs the
// authorization code + PKCE flow with the system browser and a loopback
// callback. The dependency pins the released 0.9.x line; see the Swift guide's
// installation section (docs/swift-guide.md) for the version policy. For SDK
// development, replace the URL dependency with `.package(path: "../..")` to
// build against a local checkout.
let package = Package(
    name: "NativeOidcSample",
    platforms: [
        .macOS(.v15),
    ],
    dependencies: [
        .package(
            url: "https://github.com/ProjectFlora/NativeOIDC",
            .upToNextMinor(from: "0.9.0")
        ),
    ],
    targets: [
        .executableTarget(
            name: "NativeOidcSample",
            dependencies: [
                .product(name: "NativeOIDC", package: "NativeOIDC"),
            ],
            // The UniFFI-generated API is not Swift 6 strict-concurrency
            // clean, so the sample target pins Swift 5 language mode, like
            // the library's own target (see the root Package.swift).
            swiftSettings: [.swiftLanguageMode(.v5)]
        ),
    ]
)