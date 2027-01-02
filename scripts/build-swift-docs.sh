#!/usr/bin/env bash
# Builds the Swift API reference as a static DocC site (docs/api-references.md).
#
# Package.swift on main points at an older release binary, so the package
# cannot be built as-is. Documentation needs no binary: the module is compiled
# against the FFI header generated from this checkout, and nothing is linked.
# iOS and macOS are compiled separately, because each has its own adapter;
# DocC merges the two symbol graphs into one reference.
#
# Usage: build-swift-docs.sh <output-dir> <hosting-base-path>
#   hosting-base-path  the URL path the output is served under, for example
#                      NativeOIDC/swift

set -euo pipefail

if [[ $# -ne 2 ]]; then
    echo "Usage: $0 <output-dir> <hosting-base-path>" >&2
    exit 2
fi
mkdir -p "$(dirname -- "$1")"
output="$(cd -- "$(dirname -- "$1")" && pwd)/$(basename -- "$1")"
hosting_base_path=$2

repo_root=$(cd -- "$(dirname -- "$0")/.." && pwd)
cd "$repo_root"

# The checked-in native_oidc.swift is what the package ships; CI checks that
# it matches the generated copy.
bindings=target/uniffi
scripts/generate-bindings.sh "$bindings"

work=target/swift-docs
rm -rf "$work"

emit_symbol_graph() {
    local platform=$1 sdk=$2 target=$3
    mkdir -p "$work/symbol-graphs/$platform" "$work/modules/$platform"
    xcrun --sdk "$sdk" swiftc \
        -emit-module \
        -module-name NativeOIDC \
        -swift-version 6 \
        -target "$target" \
        -sdk "$(xcrun --sdk "$sdk" --show-sdk-path)" \
        -Xcc "-fmodule-map-file=$bindings/swift/native_oidcFFI.modulemap" \
        -emit-symbol-graph \
        -emit-symbol-graph-dir "$work/symbol-graphs/$platform" \
        -o "$work/modules/$platform/NativeOIDC.swiftmodule" \
        Sources/NativeOIDC/*.swift
}

# The deployment targets of Package.swift.
emit_symbol_graph ios iphoneos arm64-apple-ios18.0
emit_symbol_graph macos macosx arm64-apple-macosx15.0

xcrun docc convert \
    --additional-symbol-graph-dir "$work/symbol-graphs" \
    --fallback-display-name NativeOIDC \
    --fallback-bundle-identifier net.projectflora.NativeOIDC \
    --transform-for-static-hosting \
    --hosting-base-path "$hosting_base_path" \
    --output-path "$output"
