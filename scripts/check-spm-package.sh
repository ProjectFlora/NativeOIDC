#!/usr/bin/env bash
set -euo pipefail

# Validate the in-tree Swift package against a locally built release archive.
# The committed manifest's binary target points at a published GitHub Release
# zip; a path-based binary target needs no checksum, so for validation the
# script copies the package to a temporary directory, rewrites that copy's
# binary target to the supplied local archive, then builds the copy for the
# macOS host, runs its tests, and builds it for the iOS simulator
# destination. Nothing inside the repository is written, so an unclean exit
# (SIGKILL, crash, power loss) cannot leave a modified Package.swift or a
# backup file behind in the working tree (Issue #102).
#
# Usage: scripts/check-spm-package.sh <NativeOIDC-Apple-<version>.zip>
#
# Environment:
#   SWIFT_COVERAGE_LCOV_OUT  Optional output path for a Swift coverage LCOV
#     file (Issue #430). When set, the test run below uses
#     `swift test --enable-code-coverage` and the run's profile is exported
#     with `xcrun llvm-cov export` to this path, excluding the generated
#     UniFFI bindings (`Sources/NativeOIDC/native_oidc.swift`): the measured
#     surface is the hand-written Swift adapter code. When unset, the tests
#     run uninstrumented, as before. This output file is the only thing the
#     script writes outside its temporary package directory.

if [[ $# -ne 1 ]]; then
    echo "Usage: $0 <NativeOIDC-Apple-<version>.zip>" >&2
    exit 2
fi

if [[ "$(uname -s)" != Darwin ]]; then
    echo "Swift package validation requires macOS and Xcode" >&2
    exit 1
fi

repo_root=$(cd -- "$(dirname -- "$0")/.." && pwd)
cd "$repo_root"

archive=$(cd -- "$(dirname -- "$1")" && pwd)/$(basename -- "$1")

if [[ ! -f "$archive" ]]; then
    echo "Release archive not found: $archive" >&2
    exit 1
fi

# SPM requires a local binary target path inside the package root, and the
# committed manifest must never be rewritten in place: an unclean exit would
# strand a path-based Package.swift and a .orig backup in the working tree.
# The manifest, the source and test trees, and the archive are therefore
# copied to a temporary package, which is validated and removed on exit. A
# SIGKILL can leave the temporary directory behind in the system temporary
# directory, but never anything in the repository.
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

cp Package.swift "$work/"
cp -R Sources "$work/"
cp -R SwiftTests "$work/"
cp "$archive" "$work/$(basename -- "$archive")"
cd "$work"

# Swap the binary target's release URL and checksum for the local archive.
# The archive was copied to the package root, so its path is its basename.
# The rewrite is shared with the Swift job of .github/workflows/codeql.yml.
python3 "$repo_root/scripts/rewrite_spm_binary_target.py" "$(basename -- "$archive")" Package.swift

# Prove the rewrite produced a well-formed path-based binary target.
swift package dump-package | grep -qF "$(basename -- "$archive")"

echo "Building Swift package for the macOS host"
swift build

# The coverage export needs the profile and the test bundle from the temporary
# package build directory, so it runs here, before the EXIT trap removes the
# directory. Only the exported LCOV file lands outside the temporary package.
coverage_out=${SWIFT_COVERAGE_LCOV_OUT:-}

if [[ -n "$coverage_out" ]]; then
    echo "Running Swift package tests with code coverage"
    swift test --enable-code-coverage

    # Resolve the output path against the repository, not the temporary
    # package directory (the CI caller passes a workspace path). The script
    # runs inside the temporary package, so a relative value would resolve
    # under it and the EXIT trap would remove the report with the package.
    if [[ "$coverage_out" != /* ]]; then
        coverage_out="$repo_root/$coverage_out"
    fi
    mkdir -p -- "$(dirname -- "$coverage_out")"
    coverage_out="$(cd -- "$(dirname -- "$coverage_out")" && pwd)/$(basename -- "$coverage_out")"

    # SwiftPM places the products differently across toolchain versions (for
    # example .build/<triple>/debug and .build/<triple>/codecov, versus
    # .build/out/Products/Debug with its own codecov directory), so find both
    # under the temporary package's build directory instead of globbing one
    # layout. -print -quit takes the first match without a pipe, so pipefail
    # never sees a SIGPIPE from a truncated find.
    profdata=$(find .build -type f -path '*/codecov/default.profdata' -print -quit)
    test_bundle=$(find .build -type d -name '*.xctest' -print -quit)
    test_binary=""
    if [[ -n "$test_bundle" ]]; then
        # The executable is named after the bundle, so build the path from the
        # basename instead of searching Contents/MacOS recursively: the dSYM
        # beside the executable holds non-Mach-O files there as well (a
        # relocation YAML on Xcode 26), and find could select one, which
        # llvm-cov then rejects as not a valid object file.
        test_bundle_name=${test_bundle##*/}
        candidate="$test_bundle/Contents/MacOS/${test_bundle_name%.xctest}"
        if [[ -f "$candidate" && -x "$candidate" ]]; then
            test_binary="$candidate"
        fi
    fi
    if [[ -z "$profdata" || -z "$test_binary" ]]; then
        echo "Coverage profile or test executable not found under .build/" >&2
        exit 1
    fi
    # The generated UniFFI bindings are excluded from the report: the measured
    # surface is the hand-written Swift adapter code (Issue #430).
    xcrun llvm-cov export \
        -format=lcov \
        "$test_binary" \
        -instr-profile "$profdata" \
        -ignore-filename-regex '/native_oidc\.swift$' \
        > "$coverage_out"
    echo "Swift coverage LCOV written to $coverage_out"
else
    echo "Running Swift package tests"
    swift test
fi

echo "Building Swift package for the iOS simulator destination"
xcodebuild \
    -scheme NativeOIDC \
    -destination 'generic/platform=iOS Simulator' \
    -derivedDataPath .derived \
    build

echo "Swift package validation passed"
