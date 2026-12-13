// swift-tools-version: 6.0
import PackageDescription

// The binary target downloads the static XCFramework from a GitHub Release
// asset. At a version tag, the release pipeline has written the URL and
// SHA-256 checksum of that release's archive. On main the pipeline never
// updates them, so main points at an older release whose binary may not
// match the newer Swift sources; depend on a release tag, not on main
// (see docs/releasing.md: "Why CI creates the tag"). The source target
// carries the UniFFI-generated Swift API (do not edit; CI verifies it
// matches the current Rust source) and the platform adapters. Both targets
// build in the Swift 6 language mode, the default for this tools version
// (see docs/distribution-channels.md, "Swift language mode").
let package = Package(
    name: "NativeOIDC",
    platforms: [
        .iOS(.v18),
        .macOS(.v15),
    ],
    products: [
        .library(
            name: "NativeOIDC",
            targets: ["NativeOIDC"]
        ),
    ],
    targets: [
        .binaryTarget(
            name: "NativeOIDCBinary",
            url: "https://github.com/ProjectFlora/NativeOIDC/releases/download/v0.12.0/NativeOIDC-Apple-0.12.0.zip",
            checksum: "fd4f81248942566766735792a8e24af9dd0ba0c08e2697ab25049c0cf2919083"
        ),
        .target(
            name: "NativeOIDC",
            dependencies: ["NativeOIDCBinary"]
        ),
        // The repository root's `tests/` directory belongs to the Rust
        // integration tests, so the Swift tests live in `SwiftTests/` to
        // avoid a case-insensitive path collision.
        .testTarget(
            name: "NativeOIDCTests",
            dependencies: ["NativeOIDC"],
            path: "SwiftTests/NativeOIDCTests"
        ),
    ]
)
