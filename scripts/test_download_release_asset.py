"""Tests for scripts/download-release-asset.sh.

The script downloads a release asset and SHA256SUMS with `gh release
download` and checks the asset against exactly one exactly matching
SHA256SUMS line (Issue #367). The tests put a fake `gh` first on PATH that
copies the requested patterns from a local "release" directory, so no
network is used.

Run with: python3 -m unittest discover -s scripts -p 'test_*.py'
"""
import hashlib
import os
import shutil
import subprocess
import tempfile
import unittest

SCRIPTS_DIR = os.path.dirname(os.path.abspath(__file__))
SCRIPT = os.path.join(SCRIPTS_DIR, "download-release-asset.sh")
VERSION = "1.2.3"
ASSET = "native-oidc-android-%s.aar" % VERSION
CONTENT = b"release asset bytes\n"
DIGEST = hashlib.sha256(CONTENT).hexdigest()

# Copies each --pattern file from FAKE_RELEASE_DIR into the current
# directory, as `gh release download` does, and records its arguments.
FAKE_GH = """#!/usr/bin/env bash
set -euo pipefail
printf '%s\\n' "$@" > "$FAKE_GH_ARGS"
while [[ $# -gt 0 ]]; do
    if [[ "$1" == --pattern ]]; then
        cp "$FAKE_RELEASE_DIR/$2" .
        shift
    fi
    shift
done
"""


class DownloadReleaseAssetTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.tmp)
        self.bin = os.path.join(self.tmp, "bin")
        self.release = os.path.join(self.tmp, "release")
        self.out = os.path.join(self.tmp, "out")
        os.makedirs(self.bin)
        os.makedirs(self.release)
        gh = os.path.join(self.bin, "gh")
        with open(gh, "w", newline="\n") as f:
            f.write(FAKE_GH)
        os.chmod(gh, 0o755)
        self.github_output = os.path.join(self.tmp, "github_output")
        self.gh_args = os.path.join(self.tmp, "gh_args")
        with open(os.path.join(self.release, ASSET), "wb") as f:
            f.write(CONTENT)

    def write_sums(self, *lines):
        with open(os.path.join(self.release, "SHA256SUMS"), "w", newline="\n") as f:
            f.write("".join(line + "\n" for line in lines))

    def run_script(self, github_repository="test/repo"):
        env = dict(os.environ)
        env["PATH"] = self.bin + os.pathsep + env["PATH"]
        env["FAKE_RELEASE_DIR"] = self.release
        env["FAKE_GH_ARGS"] = self.gh_args
        env["GITHUB_OUTPUT"] = self.github_output
        env.pop("GITHUB_REPOSITORY", None)
        if github_repository is not None:
            env["GITHUB_REPOSITORY"] = github_repository
        return subprocess.run(
            ["bash", SCRIPT, VERSION, ASSET, self.out],
            env=env, capture_output=True, text=True, check=False)

    def test_without_github_repository_omits_repo(self):
        self.write_sums("%s  %s" % (DIGEST, ASSET))
        result = self.run_script(github_repository=None)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        with open(self.gh_args) as f:
            args = f.read().split("\n")
        self.assertEqual(args[:4], ["release", "download", "v" + VERSION, "--pattern"])

    def outputs(self):
        if not os.path.exists(self.github_output):
            return {}
        with open(self.github_output) as f:
            return dict(line.rstrip("\n").split("=", 1) for line in f if line.strip())

    def assert_fails(self, result, message):
        self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn(message, result.stderr)
        self.assertEqual(self.outputs(), {})

    def test_match_writes_path_and_sha256(self):
        self.write_sums(
            "%s  NativeOIDC-Apple-%s.zip" % ("0" * 64, VERSION),
            "%s  %s" % (DIGEST, ASSET),
        )
        result = self.run_script()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        outputs = self.outputs()
        self.assertEqual(outputs["sha256"], DIGEST)
        self.assertEqual(os.path.basename(outputs["path"]), ASSET)
        with open(self.gh_args) as f:
            args = f.read().split("\n")
        self.assertEqual(args[:5], ["release", "download", "v" + VERSION, "--repo", "test/repo"])

    def test_prefix_matching_extra_line_is_not_checked(self):
        # The .sig asset is not downloaded; a substring match would select
        # its line and fail on the missing file.
        self.write_sums(
            "%s  %s" % (DIGEST, ASSET),
            "%s  %s.sig" % ("1" * 64, ASSET),
        )
        result = self.run_script()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(self.outputs()["sha256"], DIGEST)

    def test_missing_line_fails(self):
        self.write_sums("%s  %s.sig" % (DIGEST, ASSET))
        self.assert_fails(self.run_script(), "must list %s exactly once" % ASSET)

    def test_duplicate_line_fails(self):
        self.write_sums("%s  %s" % (DIGEST, ASSET), "%s  %s" % (DIGEST, ASSET))
        self.assert_fails(self.run_script(), "must list %s exactly once" % ASSET)

    def test_mismatch_fails(self):
        self.write_sums("%s  %s" % ("2" * 64, ASSET))
        self.assert_fails(self.run_script(), "%s has SHA-256 %s" % (ASSET, DIGEST))

    def test_malformed_digest_fails(self):
        self.write_sums("%s  %s" % (DIGEST.upper(), ASSET))
        self.assert_fails(self.run_script(), "malformed digest for %s" % ASSET)


if __name__ == "__main__":
    unittest.main()
