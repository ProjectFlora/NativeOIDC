import io
import os
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout

from check_lcov_executed import covered_by_suffix, main

# A fixture in the shape `xcrun llvm-cov export -format=lcov` produces: one
# record per file, with the DA lines, LF/LH totals, and the record terminator.
FIXTURE = """TN:
SF:/tmp/pkg/Sources/NativeOIDC/IOSAuthorizationAdapter.swift
DA:1,0
DA:2,3
LF:2
LH:1
end_of_record
SF:/tmp/pkg/Sources/NativeOIDC/native_oidc.swift
DA:10,9
LF:1
LH:1
end_of_record
SF:/tmp/pkg/Sources/NativeOIDC/Idle.swift
DA:1,0
LF:1
LH:0
end_of_record
"""


def write_lcov(content: str) -> str:
    """Writes `content` to a temporary file and returns its path."""
    handle = tempfile.NamedTemporaryFile("w", suffix=".info", delete=False)
    try:
        handle.write(content)
    finally:
        handle.close()
    return handle.name


class CoveredBySuffixTests(unittest.TestCase):
    def test_executed_record_satisfies_the_suffix(self):
        lines = FIXTURE.splitlines()
        self.assertTrue(covered_by_suffix(lines, "IOSAuthorizationAdapter.swift"))

    def test_absent_suffix_is_not_covered(self):
        lines = FIXTURE.splitlines()
        self.assertFalse(covered_by_suffix(lines, "Other.swift"))

    def test_record_without_executed_lines_does_not_satisfy(self):
        lines = FIXTURE.splitlines()
        self.assertFalse(covered_by_suffix(lines, "Idle.swift"))

    def test_record_without_lh_does_not_satisfy(self):
        # The exporter always writes LH; a record without it is malformed and
        # must not count as covered.
        lines = ["SF:/tmp/pkg/A.swift", "DA:1,3", "LF:1", "end_of_record"]
        self.assertFalse(covered_by_suffix(lines, "A.swift"))

    def test_empty_input_is_not_covered(self):
        self.assertFalse(covered_by_suffix([], "A.swift"))

    def test_suffix_must_match_the_end_of_the_path(self):
        # The suffix appears in the middle of the name but not at its end.
        lines = ["SF:/tmp/pkg/XIOSAuthorizationAdapter.swift.txt", "DA:1,1",
                 "LF:1", "LH:1", "end_of_record"]
        self.assertFalse(covered_by_suffix(lines, "IOSAuthorizationAdapter.swift"))


class MainTests(unittest.TestCase):
    def test_satisfied_requirement_copies_the_report(self):
        path = write_lcov(FIXTURE)
        try:
            with redirect_stdout(io.StringIO()) as captured:
                code = main([path, "--require-executed", "IOSAuthorizationAdapter.swift"])
            self.assertEqual(code, 0)
            self.assertEqual(captured.getvalue(), FIXTURE)
        finally:
            os.unlink(path)

    def test_unsatisfied_requirement_fails_without_writing(self):
        path = write_lcov(FIXTURE)
        try:
            with redirect_stdout(io.StringIO()) as captured:
                with redirect_stderr(io.StringIO()) as errors:
                    code = main([path, "--require-executed", "Other.swift"])
            self.assertEqual(code, 1)
            self.assertEqual(captured.getvalue(), "")
            self.assertIn("Other.swift", errors.getvalue())
        finally:
            os.unlink(path)

    def test_every_suffix_must_be_satisfied(self):
        path = write_lcov(FIXTURE)
        try:
            with redirect_stdout(io.StringIO()) as captured:
                with redirect_stderr(io.StringIO()) as errors:
                    code = main([
                        path,
                        "--require-executed", "IOSAuthorizationAdapter.swift",
                        "--require-executed", "native_oidc.swift",
                    ])
            self.assertEqual(code, 0)
            self.assertEqual(captured.getvalue(), FIXTURE)
        finally:
            os.unlink(path)

    def test_empty_report_fails(self):
        path = write_lcov("")
        try:
            with redirect_stdout(io.StringIO()) as captured:
                with redirect_stderr(io.StringIO()):
                    code = main([path, "--require-executed", "IOSAuthorizationAdapter.swift"])
            self.assertEqual(code, 1)
            self.assertEqual(captured.getvalue(), "")
        finally:
            os.unlink(path)

    def test_without_requirements_the_report_is_copied(self):
        path = write_lcov(FIXTURE)
        try:
            with redirect_stdout(io.StringIO()) as captured:
                code = main([path])
            self.assertEqual(code, 0)
            self.assertEqual(captured.getvalue(), FIXTURE)
        finally:
            os.unlink(path)


if __name__ == "__main__":
    unittest.main()