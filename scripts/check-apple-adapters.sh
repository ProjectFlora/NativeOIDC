#!/usr/bin/env bash
set -euo pipefail

repo_root=$(cd -- "$(dirname -- "$0")/.." && pwd)
cd "$repo_root"

output_dir=target/uniffi
scripts/generate-bindings.sh "$output_dir"
xcrun swift-format lint --strict \
    Sources/NativeOIDC/IOSAuthorizationAdapter.swift \
    native/apple/IOSAuthorizationFlowSmoke.swift \
    Sources/NativeOIDC/MacOSAuthorizationAdapter.swift \
    SwiftTests/NativeOIDCTests/MacOSMockOAuthProvider.swift \
    Sources/NativeOIDC/URLSessionNativeHttpTransport.swift \
    Sources/NativeOIDC/FfiErrorStringForms.swift \
    native/apple/MacOSAuthorizationFlowSmoke.swift \
    SwiftTests/NativeOIDCTests/MacOSAuthorizationAdapterTests.swift \
    SwiftTests/NativeOIDCTests/URLSessionNativeHttpTransportTests.swift \
    native/apple/MacOSRealBrowserCheck.swift

swift_file="$output_dir/swift/native_oidc.swift"
module_map="$output_dir/swift/native_oidcFFI.modulemap"
swiftc \
    -target arm64-apple-ios18.0 \
    -sdk "$(xcrun --sdk iphoneos --show-sdk-path)" \
    -Xcc "-fmodule-map-file=$module_map" \
    -typecheck \
    "$swift_file" \
    Sources/NativeOIDC/IOSAuthorizationAdapter.swift \
    SwiftTests/NativeOIDCTests/MacOSMockOAuthProvider.swift \
    Sources/NativeOIDC/MacOSAuthorizationAdapter.swift \
    Sources/NativeOIDC/URLSessionNativeHttpTransport.swift \
    Sources/NativeOIDC/FfiErrorStringForms.swift

swiftc \
    -target arm64-apple-macosx15.0 \
    -sdk "$(xcrun --sdk macosx --show-sdk-path)" \
    -Xcc "-fmodule-map-file=$module_map" \
    -typecheck \
    "$swift_file" \
    Sources/NativeOIDC/IOSAuthorizationAdapter.swift \
    SwiftTests/NativeOIDCTests/MacOSMockOAuthProvider.swift \
    Sources/NativeOIDC/MacOSAuthorizationAdapter.swift \
    Sources/NativeOIDC/URLSessionNativeHttpTransport.swift \
    Sources/NativeOIDC/FfiErrorStringForms.swift

# The real system-browser check (docs/real-browser-verification.md) runs
# manually; type-check it here so that it keeps building.
swiftc \
    -parse-as-library \
    -target arm64-apple-macosx15.0 \
    -sdk "$(xcrun --sdk macosx --show-sdk-path)" \
    -Xcc "-fmodule-map-file=$module_map" \
    -typecheck \
    "$swift_file" \
    Sources/NativeOIDC/MacOSAuthorizationAdapter.swift \
    Sources/NativeOIDC/URLSessionNativeHttpTransport.swift \
    Sources/NativeOIDC/FfiErrorStringForms.swift \
    native/apple/MacOSRealBrowserCheck.swift

mkdir -p target/apple
case "$(uname -m)" in
    arm64) host_macos_target=arm64-apple-macosx15.0 ;;
    x86_64) host_macos_target=x86_64-apple-macosx15.0 ;;
    *)
        echo "unsupported macOS architecture for loopback smoke test" >&2
        exit 1
        ;;
esac

swiftc \
    -parse-as-library \
    -target "$host_macos_target" \
    -sdk "$(xcrun --sdk macosx --show-sdk-path)" \
    -Xcc "-fmodule-map-file=$module_map" \
    -L target/debug \
    -lnative_oidc \
    -Xlinker -rpath \
    -Xlinker "$repo_root/target/debug" \
    -o target/apple/mac-authorization-flow-smoke \
    "$swift_file" \
    SwiftTests/NativeOIDCTests/MacOSMockOAuthProvider.swift \
    Sources/NativeOIDC/MacOSAuthorizationAdapter.swift \
    Sources/NativeOIDC/URLSessionNativeHttpTransport.swift \
    Sources/NativeOIDC/FfiErrorStringForms.swift \
    native/apple/MacOSAuthorizationFlowSmoke.swift
target/apple/mac-authorization-flow-smoke
