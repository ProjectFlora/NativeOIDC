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
#   SWIFT_IOS_TEST_LCOV_OUT  Optional output path for the iOS simulator unit
#     test coverage LCOV (Issue #473). When set, the script additionally runs
#     the package's tests on a booted iOS simulator with
#     `xcodebuild test -enableCodeCoverage YES`, then exports the run's
#     `Build/ProfileData` coverage profile against the simulator test bundle
#     with `xcrun llvm-cov export` - the same export the macOS coverage run
#     uses - because the xcresult's own coverage report drops the package's
#     library files when the package is tested directly. The export excludes
#     the generated UniFFI bindings as the macOS export does, and
#     `scripts/check_lcov_executed.py --require-executed` requires an
#     executed-line record for `IOSAuthorizationAdapter.swift`, so the lane
#     fails instead of reporting success on an LCOV that does not measure the
#     file #473 requires. The simulator selection uses
#     `IOS_SIMULATOR_MAJOR_VERSION` like
#     `scripts/check-ios-authorization-flow.sh`; a simulator this script boots
#     is shut down on exit. When unset, the iOS tests do not run. Like the
#     macOS output, this file is the only thing the script writes outside its
#     temporary package directory.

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
# The iOS test step (#473) may boot a simulator; one this script boots is
# shut down here, before the temporary package directory is removed.
ios_simulator_id=""
ios_booted_by_script=false
cleanup() {
    if [[ -n "$ios_simulator_id" && "$ios_booted_by_script" == true ]]; then
        xcrun simctl shutdown "$ios_simulator_id" >/dev/null 2>&1 || true
    fi
    rm -rf "$work"
}
trap cleanup EXIT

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

# iOS simulator unit tests with coverage (#473): requested with
# SWIFT_IOS_TEST_LCOV_OUT, with the same lane-scoping as the macOS
# instrumentation (#455) - only the lane that uploads to Codecov pays for the
# simulator run. The test target's iOS tests run headless on a booted
# simulator; the result bundle's coverage archive is exported with xccov and
# converted to LCOV, excluding the generated UniFFI bindings as the macOS
# export does. Like the macOS export, this runs before the EXIT trap removes
# the temporary package directory.
ios_test_lcov_out=${SWIFT_IOS_TEST_LCOV_OUT:-}
if [[ -n "$ios_test_lcov_out" ]]; then
    echo "Running iOS simulator unit tests with code coverage"
    # Resolve the output path against the repository, as the macOS export
    # above does.
    if [[ "$ios_test_lcov_out" != /* ]]; then
        ios_test_lcov_out="$repo_root/$ios_test_lcov_out"
    fi
    mkdir -p -- "$(dirname -- "$ios_test_lcov_out")"
    ios_test_lcov_out="$(cd -- "$(dirname -- "$ios_test_lcov_out")" && pwd)/$(basename -- "$ios_test_lcov_out")"

    # Select a simulator the way the iOS flow check does, and boot it if
    # needed; the EXIT trap shuts down a simulator this script booted.
    ios_simulator_selection=$(
        xcrun simctl list devices available -j |
            python3 "$repo_root/scripts/select_ios_simulator.py" "${IOS_SIMULATOR_MAJOR_VERSION:-}"
    )
    IFS=$'\t' read -r ios_simulator_id ios_simulator_state ios_simulator_runtime <<< "$ios_simulator_selection"
    echo "iOS test simulator: $ios_simulator_id ($ios_simulator_runtime; $ios_simulator_state)"
    if [[ "$ios_simulator_state" != Booted ]]; then
        xcrun simctl boot "$ios_simulator_id"
        ios_booted_by_script=true
    fi

    xcodebuild \
        -scheme NativeOIDC \
        -destination "platform=iOS Simulator,id=$ios_simulator_id" \
        -derivedDataPath .derived-ios-test \
        -enableCodeCoverage YES \
        -resultBundlePath ios-tests.xcresult \
        test

    # The xcresult's own coverage report drops the package's library files
    # when the package is tested directly (Xcode 27: the generated scheme
    # gathers coverage for the test target only), but the test run leaves the
    # merged profile in Build/ProfileData, and the simulator test bundle
    # statically links the library. Export that profile against the test
    # bundle with llvm-cov - the same export the macOS coverage run above
    # uses - so the LCOV measures the library files, including
    # IOSAuthorizationAdapter.swift (#473). The SF: paths point into the
    # temporary package directory, as the macOS export's do; Codecov maps
    # them to the repository files by path suffix. The guard requires an
    # executed-line record for the iOS adapter (#473): without it the lane
    # fails here instead of reporting success on an LCOV that does not
    # measure the file.
    ios_profdata=$(find .derived-ios-test/Build -type f -name 'Coverage.profdata' -print -quit)
    if [[ -z "$ios_profdata" ]]; then
        echo "iOS test coverage profile not found under .derived-ios-test/Build/" >&2
        exit 1
    fi
    ios_test_bundle=$(find .derived-ios-test/Build/Products -type d -name 'NativeOIDCTests.xctest' -print -quit)
    ios_test_binary=""
    if [[ -n "$ios_test_bundle" ]]; then
        # A simulator test bundle is flat: the executable sits beside
        # Info.plist, not under Contents/MacOS as on macOS.
        candidate="$ios_test_bundle/NativeOIDCTests"
        if [[ -f "$candidate" && -x "$candidate" ]]; then
            ios_test_binary="$candidate"
        fi
    fi
    if [[ -z "$ios_test_binary" ]]; then
        echo "iOS test executable not found under .derived-ios-test/Build/Products/" >&2
        exit 1
    fi
    xcrun llvm-cov export \
        -format=lcov \
        "$ios_test_binary" \
        -instr-profile "$ios_profdata" \
        -ignore-filename-regex '/native_oidc\.swift$' \
        > ios-lcov-export.info
    python3 "$repo_root/scripts/check_lcov_executed.py" \
        --require-executed IOSAuthorizationAdapter.swift \
        ios-lcov-export.info \
        > "$ios_test_lcov_out"
    echo "iOS simulator test coverage LCOV written to $ios_test_lcov_out"
fi

echo "Swift package validation passed"
