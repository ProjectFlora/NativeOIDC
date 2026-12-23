import io
import json
import os
import tempfile
import unittest
from contextlib import redirect_stdout

from xccov_to_lcov import keep, lcov_records, main

# A fixture in the shape `xcrun xccov view --archive --json` produces: one
# entry per line, executable lines carrying their execution count.
FIXTURE = {
    "/tmp/pkg/Sources/NativeOIDC/IOSAuthorizationAdapter.swift": [
        {"isExecutable": False, "line": 1},
        {"executionCount": 3, "isExecutable": True, "line": 2},
        {"isExecutable": False, "line": 3},
        {"executionCount": 0, "isExecutable": True, "line": 4},
    ],
    "/tmp/pkg/Sources/NativeOIDC/native_oidc.swift": [
        {"executionCount": 9, "isExecutable": True, "line": 10},
    ],
    "/tmp/pkg/SwiftTests/NativeOIDCTests/SomeTests.swift": [
        {"executionCount": 1, "isExecutable": True, "line": 5},
    ],
    "/tmp/pkg/Sources/NativeOIDC/Empty.swift": [],
}


def write_fixture(report) -> str:
    """Writes `report` as JSON to a temporary file and returns its path."""
    handle = tempfile.NamedTemporaryFile("w", suffix=".json", delete=False)
    try:
        json.dump(report, handle)
    finally:
        handle.close()
    return handle.name


class KeepFilterTests(unittest.TestCase):
    def test_without_filters_everything_is_kept(self):
        self.assertTrue(keep("/a/b.swift", [], []))

    def test_include_suffix_keeps_only_matches(self):
        self.assertTrue(keep("/a/b.swift", [".swift"], []))
        self.assertFalse(keep("/a/b.md", [".swift"], []))

    def test_exclude_suffix_drops_matches(self):
        self.assertFalse(keep("/a/native_oidc.swift", [], ["native_oidc.swift"]))
        self.assertTrue(keep("/a/adapter.swift", [], ["native_oidc.swift"]))

    def test_exclude_applies_after_include(self):
        # An included file is still dropped by the exclude filter.
        self.assertFalse(keep("/a/native_oidc.swift", [".swift"], ["native_oidc.swift"]))


class LcovRecordTests(unittest.TestCase):
    def test_records_cover_executable_lines_only(self):
        records = lcov_records(FIXTURE, [], [])
        # The empty file produces no record; three files remain.
        self.assertEqual(len(records), 3)
        adapter = records[0]
        self.assertTrue(
            adapter.startswith(
                "SF:/tmp/pkg/Sources/NativeOIDC/IOSAuthorizationAdapter.swift\n"))
        self.assertIn("DA:2,3\n", adapter)
        self.assertIn("DA:4,0\n", adapter)
        self.assertNotIn("DA:1", adapter)
        self.assertNotIn("DA:3", adapter)
        self.assertIn("LF:2\n", adapter)
        self.assertIn("LH:1\n", adapter)
        self.assertTrue(adapter.endswith("end_of_record"))

    def test_records_are_sorted_by_path(self):
        records = lcov_records(FIXTURE, [], [])
        paths = [record.splitlines()[0] for record in records]
        self.assertEqual(paths, sorted(paths))

    def test_exclude_suffix_drops_the_generated_bindings(self):
        records = lcov_records(FIXTURE, [], ["native_oidc.swift"])
        self.assertEqual(len(records), 2)
        self.assertFalse(any("native_oidc.swift" in record for record in records))

    def test_include_suffix_narrows_the_surface(self):
        records = lcov_records(
            FIXTURE, ["IOSAuthorizationAdapter.swift"], ["native_oidc.swift"])
        self.assertEqual(len(records), 1)

    def test_empty_report_produces_no_records(self):
        self.assertEqual(lcov_records({}, [], []), [])


class MainTests(unittest.TestCase):
    def test_writes_lcov_for_a_json_file(self):
        path = write_fixture(FIXTURE)
        try:
            with redirect_stdout(io.StringIO()) as captured:
                code = main([path, "--exclude-suffix", "native_oidc.swift"])
            self.assertEqual(code, 0)
            output = captured.getvalue()
        finally:
            os.unlink(path)
        self.assertIn(
            "SF:/tmp/pkg/Sources/NativeOIDC/IOSAuthorizationAdapter.swift", output)
        self.assertIn(
            "SF:/tmp/pkg/SwiftTests/NativeOIDCTests/SomeTests.swift", output)
        self.assertNotIn("native_oidc.swift", output)

    def test_empty_output_is_not_an_error(self):
        path = write_fixture({})
        try:
            with redirect_stdout(io.StringIO()) as captured:
                code = main([path])
            self.assertEqual(code, 0)
            self.assertEqual(captured.getvalue(), "")
        finally:
            os.unlink(path)


if __name__ == "__main__":
    unittest.main()
