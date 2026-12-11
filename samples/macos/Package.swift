// swift-tools-version: 6.0
import PackageDescription

// The macOS authorization sample: a standalone SwiftUI app that consumes the
// published NativeOIDC package through Swift Package Manager and runs the
// authorization code + PKCE flow with the system browser and a loopback
// callback. The dependency pins the released 0.11.x line; see the Swift guide's
// installation section (docs/swift-guide.md) for the version policy. For SDK
// development, replace the URL dependency with `.package(path: "../..")` to
// build against a local checkout — but only when that checkout also carries a
// matching XCFramework: a plain checkout's root manifest pins the v0.7.0
// binary, so its newer generated bindings do not match it and the build fails
// (see samples/macos/README.md, "Build and launch").
let package = Package(
    name: "NativeOidcSample",
    platforms: [
        .macOS(.v15),
    ],
    dependencies: [
        .package(
            url: "https://github.com/ProjectFlora/NativeOIDC",
            .upToNextMinor(from: "0.11.0")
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