#!/usr/bin/env python3
"""Check that an LCOV report measures the required files (#473).

Reads an LCOV report - the output of `xcrun llvm-cov export -format=lcov`, as
`scripts/check-spm-package.sh` produces for the iOS simulator test run - and
verifies that every `--require-executed SUFFIX` matches a record whose source
path ends with SUFFIX and whose `LH:` (covered lines) is above zero. On
success the report is copied to stdout unchanged. If any suffix is unsatisfied
the script names it on stderr and exits 1 without writing the report, so the
CI lane fails instead of publishing an LCOV that does not measure the file the
issue requires.

The CI step uses it for `IOSAuthorizationAdapter.swift` (#473): the simulator
run must measure the iOS adapter, which the macOS run cannot compile. An empty
or record-less report satisfies no suffix, so it fails the same way.

  check_lcov_executed.py --require-executed IOSAuthorizationAdapter.swift \
      lcov-export.info > lcov-verified.info

`--require-executed` is repeatable; every suffix must be satisfied.
"""

import argparse
import sys


def covered_by_suffix(lines: list[str], suffix: str) -> bool:
    """Whether some record's SF path ends with `suffix` and its LH is above 0.

    A record without an `LH:` line counts as uncovered: the exporter always
    writes one, so its absence means the record is malformed.
    """
    current = None
    covered = 0
    for line in lines:
        line = line.strip()
        if line.startswith("SF:"):
            current = line[len("SF:"):]
            covered = 0
        elif line.startswith("LH:") and current is not None:
            covered = int(line[len("LH:"):])
        elif line == "end_of_record":
            if current is not None and current.endswith(suffix) and covered > 0:
                return True
            current = None
    return False


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Check that an LCOV report measures required files (#473)."
    )
    parser.add_argument("lcov", help="path to the LCOV report to check")
    parser.add_argument(
        "--require-executed",
        action="append",
        default=[],
        metavar="SUFFIX",
        help="fail unless some record's source path ends with SUFFIX and its "
        "LH is above zero (repeatable)",
    )
    args = parser.parse_args(argv)

    with open(args.lcov, encoding="utf-8") as lcov_file:
        content = lcov_file.read()

    missing = [
        suffix
        for suffix in args.require_executed
        if not covered_by_suffix(content.splitlines(), suffix)
    ]
    if missing:
        print(
            "check_lcov_executed: no executed lines for required file(s): "
            + ", ".join(missing),
            file=sys.stderr,
        )
        return 1

    sys.stdout.write(content)
    return 0


if __name__ == "__main__":
    sys.exit(main())