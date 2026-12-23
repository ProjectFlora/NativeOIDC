#!/usr/bin/env python3
"""Convert an xccov archive JSON report to LCOV (#473).

Reads the JSON produced by `xcrun xccov view --archive --json <xcresult>` —
the iOS simulator test run's coverage export — and writes one LCOV record per
source file: `SF:` the absolute path the archive recorded, `DA:` lines with
their execution counts, and the `LF:`/`LH:` totals. Non-executable lines are
dropped, and files without executable lines produce no record.

The `--include-suffix` and `--exclude-suffix` filters (both repeatable) keep
the caller's measured surface: the CI step excludes the generated UniFFI
bindings (`--exclude-suffix native_oidc.swift`), mirroring the macOS
coverage export in `scripts/check-spm-package.sh`, and Codecov maps the
remaining absolute paths to repository files by path suffix.

  xccov_to_lcov.py archive.json --exclude-suffix native_oidc.swift > lcov.info

`archive.json` may be `-` to read the JSON from stdin. An empty or fully
filtered report is valid and produces empty output.
"""

import argparse
import json
import sys


def keep(path: str, include_suffixes: list[str], exclude_suffixes: list[str]) -> bool:
    """Whether a source path passes the include and exclude filters."""
    if include_suffixes and not any(path.endswith(s) for s in include_suffixes):
        return False
    return not any(path.endswith(s) for s in exclude_suffixes)


def lcov_records(
    report: dict[str, list[dict]],
    include_suffixes: list[str],
    exclude_suffixes: list[str],
) -> list[str]:
    """One LCOV record per kept file, sorted by path for stable output."""
    records = []
    for path in sorted(report):
        if not keep(path, include_suffixes, exclude_suffixes):
            continue
        executable = sorted(
            (entry for entry in report[path] if entry.get("isExecutable")),
            key=lambda entry: entry["line"],
        )
        if not executable:
            continue
        lines = [
            "DA:{line},{count}".format(line=entry["line"], count=entry.get("executionCount", 0))
            for entry in executable
        ]
        covered = sum(1 for entry in executable if entry.get("executionCount", 0) > 0)
        records.append(
            "\n".join(
                ["SF:" + path, *lines, "LF:%d" % len(executable), "LH:%d" % covered, "end_of_record"]
            )
        )
    return records


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Convert an xccov archive JSON report to LCOV (#473)."
    )
    parser.add_argument(
        "json", help="path to the xccov archive JSON, or - for stdin"
    )
    parser.add_argument(
        "--include-suffix",
        action="append",
        default=[],
        metavar="SUFFIX",
        help="keep only files whose path ends with SUFFIX (repeatable)",
    )
    parser.add_argument(
        "--exclude-suffix",
        action="append",
        default=[],
        metavar="SUFFIX",
        help="drop files whose path ends with SUFFIX, after the include filter "
        "(repeatable)",
    )
    args = parser.parse_args(argv)

    if args.json == "-":
        report = json.load(sys.stdin)
    else:
        with open(args.json, encoding="utf-8") as report_file:
            report = json.load(report_file)

    for record in lcov_records(report, args.include_suffix, args.exclude_suffix):
        print(record)
    return 0


if __name__ == "__main__":
    sys.exit(main())
