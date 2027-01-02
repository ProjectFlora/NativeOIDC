"""Tests for scripts/build-docs-site.py.

Each test stages small references in a temporary directory. The Docs workflow
runs the script on the real generator output.

Run with: python3 -m unittest discover -s scripts -p 'test_*.py'
"""
import contextlib
import importlib.util
import io
import os
import re
import tempfile
import unittest

SCRIPTS_DIR = os.path.dirname(os.path.abspath(__file__))
REPO_ROOT = os.path.dirname(SCRIPTS_DIR)
_spec = importlib.util.spec_from_file_location("build_docs_site", os.path.join(SCRIPTS_DIR, "build-docs-site.py"))
build_docs_site = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(build_docs_site)

SHA = "0123456789abcdef0123456789abcdef01234567"


class BuildSiteTest(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.input = os.path.join(temporary.name, "references")
        self.output = os.path.join(temporary.name, "site")
        for reference in build_docs_site.REFERENCES:
            for page in (reference.start,) + reference.required:
                self.write(os.path.join(self.input, reference.id, page), f"{reference.id} {page}")

    @staticmethod
    def write(path, text):
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w", encoding="utf-8") as handle:
            handle.write(text)

    def read(self, *parts):
        with open(os.path.join(self.output, *parts), encoding="utf-8") as handle:
            return handle.read()

    def build(self, commit=SHA):
        build_docs_site.build_site(self.input, self.output, "1.2.3", commit)

    def test_landing_page_states_version_and_commit(self):
        self.build()
        page = self.read("index.html")
        self.assertIn("Version 1.2.3", page)
        self.assertIn(f"{build_docs_site.REPOSITORY_URL}/commit/{SHA}", page)

    def test_every_local_link_resolves(self):
        self.build()
        pages = ["index.html"] + [f"{ref.id}/index.html" for ref in build_docs_site.REFERENCES
                                  if ref.start != "index.html"]
        followed = 0
        for page in pages:
            for target in re.findall(r'(?:href="|url=)([^"]+)"', self.read(page)):
                if target.startswith("https://"):
                    continue
                self.assertTrue(target.endswith("/"), target)
                path = os.path.join(self.output, os.path.dirname(page), target, "index.html")
                self.assertTrue(os.path.isfile(path), f"{page} links {target}")
                followed += 1
        self.assertGreaterEqual(followed, len(build_docs_site.REFERENCES))

    def test_linked_repository_files_exist(self):
        for path, _, _ in build_docs_site.REPOSITORY_FILES:
            self.assertTrue(os.path.isfile(os.path.join(REPO_ROOT, path)), path)

    def test_generated_start_page_is_kept(self):
        self.build()
        self.assertEqual(self.read("kotlin", "index.html"), "kotlin index.html")

    def test_docc_root_page_is_replaced(self):
        self.write(os.path.join(self.input, "swift", "index.html"), "blank shell")
        self.build()
        self.assertIn("url=documentation/nativeoidc/", self.read("swift", "index.html"))

    def test_missing_and_empty_pages_are_all_reported_and_keep_the_old_site(self):
        self.build()
        os.remove(os.path.join(self.input, "kotlin", "native-oidc-android", "uniffi.native_oidc", "index.html"))
        self.write(os.path.join(self.input, "dotnet", "index.html"), "")
        with self.assertRaises(build_docs_site.SiteError) as raised:
            self.build()
        self.assertIn("uniffi.native_oidc/index.html does not exist", str(raised.exception))
        self.assertIn("dotnet: index.html is empty", str(raised.exception))
        self.assertTrue(os.path.isfile(os.path.join(self.output, "index.html")))

    def test_rebuild_drops_stale_pages(self):
        self.build()
        self.write(os.path.join(self.output, "stale.html"), "old")
        self.build()
        self.assertFalse(os.path.exists(os.path.join(self.output, "stale.html")))

    def test_unrelated_output_directory_is_not_deleted(self):
        self.write(os.path.join(self.output, "notes.txt"), "mine")
        self.write(os.path.join(self.output, ".nojekyll"), "")
        with self.assertRaisesRegex(build_docs_site.SiteError, "not a site this script wrote"):
            self.build()
        self.assertEqual(self.read("notes.txt"), "mine")

    def test_overlapping_directories_are_rejected(self):
        for output in (self.input, os.path.join(self.input, "site"), os.path.dirname(self.input)):
            with self.subTest(output=output), self.assertRaisesRegex(build_docs_site.SiteError, "overlaps"):
                build_docs_site.build_site(self.input, output, "1.2.3", SHA)

    def test_short_commit_is_rejected(self):
        with self.assertRaisesRegex(build_docs_site.SiteError, "40-character"):
            self.build(commit="0123456")

    def test_command_reads_the_crate_version(self):
        with contextlib.redirect_stdout(io.StringIO()):
            code = build_docs_site.main(["--commit", SHA, "--input", self.input, "--output", self.output])
        self.assertEqual(code, 0)
        self.assertIn(f"Version {build_docs_site.read_version(REPO_ROOT)}", self.read("index.html"))

    def test_command_reports_a_missing_reference(self):
        stderr = io.StringIO()
        with contextlib.redirect_stderr(stderr):
            code = build_docs_site.main(["--commit", SHA, "--input", self.output, "--output", self.input + "-site"])
        self.assertEqual(code, 1)
        self.assertIn("rust: native_oidc/index.html does not exist", stderr.getvalue())


if __name__ == "__main__":
    unittest.main()
