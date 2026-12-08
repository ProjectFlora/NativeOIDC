"""Tests for scripts/rewrite_spm_binary_target.py.

The rewrite swaps the committed manifest's remote binary target for a local
archive path (scripts/check-spm-package.sh, and the Swift job of
.github/workflows/codeql.yml). The tests run it on the real Package.swift and
on small manifests that it must refuse or leave partly untouched.

Run with: python3 -m unittest discover -s scripts -p 'test_*.py'
"""
import os
import pathlib
import subprocess
import sys
import tempfile
import unittest

SCRIPTS_DIR = os.path.dirname(os.path.abspath(__file__))
REPO_ROOT = os.path.dirname(SCRIPTS_DIR)
SCRIPT = os.path.join(SCRIPTS_DIR, "rewrite_spm_binary_target.py")
ARCHIVE = "NativeOIDC-Apple-0.0.0-ci.zip"

OTHER_REMOTE = '''        .binaryTarget(
            name: "OtherBinary",
            url: "https://example.com/Other.zip",
            checksum: "0000"
        ),
'''


class RewriteSpmBinaryTargetTestCase(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.manifest = pathlib.Path(self.tmp.name) / "Package.swift"

    def run_script(self, *args):
        return subprocess.run(
            [sys.executable, SCRIPT, *args],
            capture_output=True, text=True, check=False)

    def committed_manifest(self):
        return pathlib.Path(REPO_ROOT, "Package.swift").read_text()

    def test_rewrites_committed_manifest_to_local_path(self):
        self.manifest.write_text(self.committed_manifest())
        result = self.run_script(ARCHIVE, str(self.manifest))
        self.assertEqual(result.returncode, 0, result.stderr)
        text = self.manifest.read_text()
        binary = text.split('name: "NativeOIDCBinary",', 1)[1].split(")", 1)[0]
        self.assertIn(f'path: "{ARCHIVE}"', binary)
        self.assertNotIn("url:", binary)
        self.assertNotIn("checksum:", binary)
        # Everything outside the binary target block is unchanged.
        self.assertIn('name: "NativeOIDC",', text)
        self.assertIn('path: "SwiftTests/NativeOIDCTests"', text)

    def test_leaves_other_remote_binary_targets(self):
        text = self.committed_manifest().replace(
            "        .binaryTarget(\n", OTHER_REMOTE + "        .binaryTarget(\n", 1)
        self.manifest.write_text(text)
        result = self.run_script(ARCHIVE, str(self.manifest))
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(OTHER_REMOTE, self.manifest.read_text())

    def test_refuses_manifest_without_binary_target(self):
        original = "// swift-tools-version: 6.0\nlet package = Package(name: \"X\")\n"
        self.manifest.write_text(original)
        result = self.run_script(ARCHIVE, str(self.manifest))
        self.assertEqual(result.returncode, 1)
        self.assertIn("refusing to rewrite unrecognized manifest", result.stderr)
        self.assertEqual(self.manifest.read_text(), original)

    def test_refuses_already_path_based_target(self):
        self.manifest.write_text(self.committed_manifest())
        self.assertEqual(self.run_script(ARCHIVE, str(self.manifest)).returncode, 0)
        rewritten = self.manifest.read_text()
        result = self.run_script(ARCHIVE, str(self.manifest))
        self.assertEqual(result.returncode, 1)
        self.assertEqual(self.manifest.read_text(), rewritten)

    def test_usage_error(self):
        self.assertEqual(self.run_script(ARCHIVE).returncode, 2)


if __name__ == "__main__":
    unittest.main()
