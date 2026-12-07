#!/usr/bin/env python3
"""Point the Swift package's binary target at a local release archive.

The committed Package.swift downloads the `NativeOIDCBinary` XCFramework from
a published GitHub Release (a `url:` plus a `checksum:`). A path-based binary
target needs no checksum, so a build against an archive produced from the
current checkout swaps those two lines for `path: "<archive>"`.

Used by scripts/check-spm-package.sh (on a temporary copy of the package) and
by the Swift job of .github/workflows/codeql.yml (on the throwaway CI
checkout, because CodeQL only analyzes files under the checkout). The archive
must be inside the package root, as SPM requires; pass its path relative to
that root.

Usage: scripts/rewrite_spm_binary_target.py <archive path> <Package.swift>
"""
import pathlib
import re
import sys

NEEDLE = 'name: "NativeOIDCBinary",'


def rewrite(text, archive):
    """Return the manifest text with the binary target pointing at archive.

    Raises ValueError for a manifest whose binary target is not the expected
    remote (`url:`) form, so an unrecognized layout is never half-rewritten.
    """
    if NEEDLE not in text:
        raise ValueError("no NativeOIDCBinary target")
    binary_block = text.split(NEEDLE, 1)[1].split(")", 1)[0]
    if "url:" not in binary_block or "path:" in binary_block:
        raise ValueError("NativeOIDCBinary is not a remote binary target")
    # Strip the url/checksum lines only inside this binary target block, so
    # any other remote binary target in the manifest is left untouched.
    block = re.sub(r'\n[ \t]+url: "[^"]+",', "", binary_block)
    block = re.sub(r'\n[ \t]+checksum: "[^"]+"', "", block)
    return text.replace(
        NEEDLE + binary_block,
        f'{NEEDLE}\n            path: "{archive}"' + block,
        1)


def main(argv):
    if len(argv) != 3:
        print(f"Usage: {argv[0]} <archive path> <Package.swift>", file=sys.stderr)
        return 2
    archive, manifest = argv[1], argv[2]
    path = pathlib.Path(manifest)
    try:
        text = rewrite(path.read_text(), archive)
    except ValueError:
        print(f"refusing to rewrite unrecognized manifest: {manifest}", file=sys.stderr)
        return 1
    path.write_text(text)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
