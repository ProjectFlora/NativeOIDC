"""Tests for scripts/check-action-pinning.sh.

The check requires every `uses:` reference at YAML key position in the
workflows (.github/workflows/*.yml, *.yaml) and the shared composite actions
(.github/actions/*/action.yml) to be a full commit SHA pin, or a self-repo
reference ($/..., ./...) that resolves at the commit being executed
(docs/ci-toolchains.md, "Action pinning"; #320, #336). A tag pin such as
@v7 can be moved upstream, so the check fails on one.

The fixtures are temporary trees; the last test runs the check against the
real repository, so a tag pin anywhere fails the suite even if the fixtures
stay clean.
"""
import os
import subprocess
import tempfile
import unittest

SCRIPT = os.path.join(os.path.dirname(os.path.abspath(__file__)),
                      "check-action-pinning.sh")
REPO_ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

# The checkout SHA every workflow pins, as in ci.yml.
CHECKOUT_SHA = "3d3c42e5aac5ba805825da76410c181273ba90b1"
# A pinned action without a trailing version comment (dtolnay/rust-toolchain).
TOOLCHAIN_SHA = "df2a88e9fe4098bad09cb42c3dec7187f15861fc"


class CheckActionPinningTestCase(unittest.TestCase):
    def setUp(self):
        self._directory = tempfile.TemporaryDirectory()
        self.addCleanup(self._directory.cleanup)
        self.root = self._directory.name

    def write(self, relative_path, content):
        path = os.path.join(self.root, relative_path)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w", encoding="utf-8") as handle:
            handle.write(content)

    def run_check(self):
        return subprocess.run(("bash", SCRIPT, self.root),
                              capture_output=True, text=True)

    def test_pinned_and_self_repo_references_pass(self):
        self.write(".github/workflows/ci.yml", f"""
jobs:
  a:
    steps:
      - uses: actions/checkout@{CHECKOUT_SHA} # v7.0.1
      - uses: $/.github/actions/setup-rust-toolchain
      - uses: $/.github/actions/setup-cargo-tools
        with:
          tools: cargo-deny
      - run: cargo deny check advisories
""")
        result = self.run_check()
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_sha_pin_without_version_comment_passes(self):
        # dtolnay/rust-toolchain carries no version comment; the check
        # verifies the immutable SHA only.
        self.write(".github/actions/setup-rust-toolchain/action.yml", f"""
runs:
  steps:
    - uses: dtolnay/rust-toolchain@{TOOLCHAIN_SHA}
""")
        result = self.run_check()
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_comment_prose_is_not_a_step(self):
        # The prose of ci.yml contains "uses:" in a comment; it is not a
        # reference and must not fail the check.
        self.write(".github/workflows/ci.yml", """
    steps:
      # repository the BUNDLE_OUT path uses: that layout writes the .md5 and
      - run: echo done
""")
        result = self.run_check()
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_local_relative_reference_passes(self):
        self.write(".github/workflows/ci.yml", """
    steps:
      - uses: ./.github/actions/setup-rust-toolchain
""")
        result = self.run_check()
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_tag_pin_fails(self):
        self.write(".github/workflows/dependency-audit.yml", """
    steps:
      - uses: actions/checkout@v7
""")
        result = self.run_check()
        self.assertEqual(result.returncode, 1)
        self.assertIn("dependency-audit.yml", result.stderr)
        self.assertIn("actions/checkout@v7", result.stderr)

    def test_short_sha_pin_fails(self):
        self.write(".github/workflows/ci.yml", f"""
    steps:
      - uses: actions/checkout@{CHECKOUT_SHA[:12]} # v7.0.1
""")
        result = self.run_check()
        self.assertEqual(result.returncode, 1)
        self.assertIn("actions/checkout@", result.stderr)

    def test_missing_ref_fails(self):
        self.write(".github/workflows/ci.yml", """
    steps:
      - uses: actions/checkout
""")
        result = self.run_check()
        self.assertEqual(result.returncode, 1)

    def test_branch_pin_fails(self):
        self.write(".github/workflows/ci.yml", """
    steps:
      - uses: actions/checkout@main
""")
        result = self.run_check()
        self.assertEqual(result.returncode, 1)

    def test_composite_action_files_are_checked(self):
        # GitHub accepts both action.yml and action.yaml as composite-action
        # metadata; an unpinned reference in either must fail the check.
        for name in ("action.yml", "action.yaml"):
            with self.subTest(name=name):
                directory = tempfile.TemporaryDirectory()
                self.addCleanup(directory.cleanup)
                path = os.path.join(directory.name, ".github", "actions", "setup-thing")
                os.makedirs(path)
                with open(os.path.join(path, name), "w", encoding="utf-8") as handle:
                    handle.write("""
runs:
  steps:
    - uses: actions/setup-java@v6.3.0
""")
                result = subprocess.run(("bash", SCRIPT, directory.name),
                                        capture_output=True, text=True)
                self.assertEqual(result.returncode, 1, f"{name} was not scanned")
                self.assertIn("setup-java@v6.3.0", result.stderr)

    def test_quoted_sha_pin_passes(self):
        # A quoted scalar may be quoted; the quotes do not change the
        # reference, so a quoted SHA pin is a pin. The version comment
        # follows the closing quote, as in a real workflow.
        self.write(".github/workflows/ci.yml", f"""
    steps:
      - uses: "actions/checkout@{CHECKOUT_SHA}" # v7.0.1
      - uses: 'actions/checkout@{CHECKOUT_SHA}' # v7.0.1
      - uses: "$/.github/actions/setup-rust-toolchain"
""")
        result = self.run_check()
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_comment_inside_quotes_fails(self):
        # A quoted scalar is the whole reference: " # v7.0.1" inside the
        # quotes is part of it, so the value is not a valid pin.
        self.write(".github/workflows/ci.yml", f"""
    steps:
      - uses: "actions/checkout@{CHECKOUT_SHA} # v7.0.1"
""")
        result = self.run_check()
        self.assertEqual(result.returncode, 1)

    def test_quoted_tag_pin_fails(self):
        self.write(".github/workflows/ci.yml", """
    steps:
      - uses: "actions/checkout@v7"
      - uses: 'actions/checkout@v7'
""")
        result = self.run_check()
        self.assertEqual(result.returncode, 1)

    def test_yaml_extension_is_checked(self):
        self.write(".github/workflows/extra.yaml", """
    steps:
      - uses: actions/checkout@v7
""")
        result = self.run_check()
        self.assertEqual(result.returncode, 1)

    def test_real_repository_passes(self):
        # The check must pass on the repository itself: every workflow and
        # composite action is pinned (#336).
        result = subprocess.run(("bash", SCRIPT, REPO_ROOT),
                                capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)


if __name__ == "__main__":
    unittest.main()
