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

`--require-executed SUFFIX` (repeatable) turns the conversion into a
requirement check for the caller's file of interest: every SUFFIX must match
a kept file with at least one executed line, or the script exits 1 without
writing LCOV. The CI step uses it for `IOSAuthorizationAdapter.swift` (#473),
so the lane fails instead of reporting success on an LCOV that does not
measure the file the issue requires.

  xccov_to_lcov.py archive.json --exclude-suffix native_oidc.swift > lcov.info

`archive.json` may be `-` to read the JSON from stdin. An empty or fully
filtered report is valid and produces empty output; an unsatisfied
`--require-executed` suffix makes the script exit 1 instead.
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


def missing_required_executed(
    report: dict[str, list[dict]],
    include_suffixes: list[str],
    exclude_suffixes: list[str],
    required_suffixes: list[str],
) -> list[str]:
    """The required suffixes with no kept file carrying an executed line.

    A file satisfies a required suffix when its path ends with the suffix,
    it passes the include and exclude filters, and at least one of its
    executable lines has an execution count above zero.
    """
    executed_paths = [
        path
        for path in report
        if keep(path, include_suffixes, exclude_suffixes)
        and any(
            entry.get("isExecutable") and entry.get("executionCount", 0) > 0
            for entry in report[path]
        )
    ]
    return [
        suffix
        for suffix in required_suffixes
        if not any(path.endswith(suffix) for path in executed_paths)
    ]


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
    parser.add_argument(
        "--require-executed",
        action="append",
        default=[],
        metavar="SUFFIX",
        help="exit 1 unless some kept file whose path ends with SUFFIX has a "
        "record with at least one executed line; every SUFFIX must be "
        "satisfied (repeatable)",
    )
    args = parser.parse_args(argv)

    if args.json == "-":
        report = json.load(sys.stdin)
    else:
        with open(args.json, encoding="utf-8") as report_file:
            report = json.load(report_file)

    missing = missing_required_executed(
        report, args.include_suffix, args.exclude_suffix, args.require_executed
    )
    if missing:
        print(
            "xccov_to_lcov: no executed lines for required file(s): "
            + ", ".join(missing),
            file=sys.stderr,
        )
        return 1

    for record in lcov_records(report, args.include_suffix, args.exclude_suffix):
        print(record)
    return 0


if __name__ == "__main__":
    sys.exit(main())
