#!/usr/bin/env bash
# Downloads <asset> and SHA256SUMS of the GitHub Release v<version> into
# <directory> and checks the asset against SHA256SUMS. Every job that checks
# a downloaded release asset uses this rule (Issue #367; the Windows consumer
# job applies the same rule in PowerShell):
#
#   - exactly one SHA256SUMS line has a file name field equal to <asset>
#     (a line for another asset whose name starts with <asset>, such as
#     <asset>.sig, is not selected)
#   - that line's digest is 64 lowercase hexadecimal characters
#   - the downloaded file's SHA-256 equals that digest
#
# SHA256SUMS itself is written only by release.yml. The Maven Central
# publication adopts the AAR checked here, so Central and the GitHub Release
# ship the same bytes (Issue #180). Needs GH_TOKEN; in GitHub Actions the
# repository comes from GITHUB_REPOSITORY. Runs on Linux and macOS: the
# SHA-256 comes from sha256sum, or from shasum where sha256sum is missing.
#
# Writes path=<the asset> and sha256=<its SHA-256> to GITHUB_OUTPUT when set.
set -euo pipefail

if [[ $# -ne 3 ]]; then
    echo "Usage: $0 <version> <asset> <directory>" >&2
    exit 2
fi

version=$1
asset=$2
directory=$3
repo_args=()
[[ -n "${GITHUB_REPOSITORY:-}" ]] && repo_args=(--repo "$GITHUB_REPOSITORY")

sha256_of() {
    if command -v sha256sum > /dev/null; then
        sha256sum -- "$1"
    else
        shasum -a 256 -- "$1"
    fi | cut -d' ' -f1
}

mkdir -p "$directory"
cd "$directory"
rm -f -- "$asset" SHA256SUMS
# The ${a[@]+...} form keeps an empty array from tripping `set -u` in the
# bash 3.2 that macOS ships.
gh release download "v$version" ${repo_args[@]+"${repo_args[@]}"} --pattern "$asset" --pattern SHA256SUMS

lines=$(awk -v file="$asset" '$2 == file' SHA256SUMS)
if [[ $(printf '%s' "$lines" | grep -c .) -ne 1 ]]; then
    echo "SHA256SUMS of v$version must list $asset exactly once" >&2
    exit 1
fi
expected=$(printf '%s\n' "$lines" | awk '{ print $1 }')
if [[ ! "$expected" =~ ^[0-9a-f]{64}$ ]]; then
    echo "SHA256SUMS of v$version has a malformed digest for $asset: $expected" >&2
    exit 1
fi
actual=$(sha256_of "$asset")
if [[ "$actual" != "$expected" ]]; then
    echo "$asset has SHA-256 $actual, but SHA256SUMS of v$version lists $expected" >&2
    exit 1
fi

echo "The GitHub Release asset $asset matches SHA256SUMS: $actual"
if [[ -n "${GITHUB_OUTPUT:-}" ]]; then
    {
        echo "path=$PWD/$asset"
        echo "sha256=$actual"
    } >> "$GITHUB_OUTPUT"
fi
