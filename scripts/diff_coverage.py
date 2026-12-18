#!/usr/bin/env python3
"""Changed-line coverage from an LCOV report and a git diff (#414, #455).

Reads a raw LCOV report — the Rust coverage job's `lcov.info`, or the Swift
adapter run's `llvm-cov export` (#430) — and the lines a pull request adds or
changes (`git diff` against the merge base), and prints a Markdown table: for
every changed file that the coverage run instruments, how many of its changed
lines are executable and how many of those are covered. Files the coverage run
does not instrument (docs, workflows, other platforms' code) are listed
separately, not scored.

Codecov's PR comment is the standard PR coverage view (#455); the workflow
steps run this script on pull requests and write its table to the job summary
only, as the fallback for fork PRs and Codecov outages. It posts nothing
itself.

  diff_coverage.py --lcov lcov.info --base origin/main [--head HEAD]

`--base` and `--head` are git revisions; the changed lines are the new side
of `git diff --unified=0 BASE...HEAD`.
"""

import argparse
import re
import subprocess
import sys

HUNK_RE = re.compile(r"^@@ -\d+(?:,\d+)? \+(\d+)(?:,(\d+))? @@")


def changed_lines(base: str, head: str) -> dict[str, set[int]]:
    """New-side line numbers added or changed by BASE...HEAD, per path."""
    diff = subprocess.run(
        ["git", "diff", "--unified=0", f"{base}...{head}"],
        check=True,
        capture_output=True,
        text=True,
    ).stdout
    result: dict[str, set[int]] = {}
    path = None
    for line in diff.splitlines():
        if line.startswith("+++ "):
            target = line[4:].split("\t", 1)[0]
            # /dev/null means the file was added; b/... paths are repo-relative.
            path = None if target == "/dev/null" else target[2:]
            if path:
                result.setdefault(path, set())
        elif line.startswith("@@") and path is not None:
            match = HUNK_RE.match(line)
            if match:
                start = int(match.group(1))
                count = int(match.group(2) or 1)
                result[path].update(range(start, start + count))
    return result


def lcov_coverage(lcov_path: str) -> dict[str, dict[int, int]]:
    """Per file: line number -> hit count, for every instrumented line."""
    coverage: dict[str, dict[int, int]] = {}
    path = None
    with open(lcov_path, encoding="utf-8") as handle:
        for line in handle:
            line = line.strip()
            if line.startswith("SF:"):
                path = line[3:]
                coverage.setdefault(path, {})
            elif line.startswith("DA:") and path is not None:
                number, _, hits = line[3:].partition(",")
                coverage[path][int(number)] = int(hits)
            elif line == "end_of_record":
                path = None
    return coverage


def resolve(path: str, coverage: dict[str, dict[int, int]]) -> str | None:
    """Match a diff path against the LCOV's file keys, whatever form they use."""
    if path in coverage:
        return path
    for key in coverage:
        if key.endswith(path) or path.endswith(key):
            return key
    return None


def percent(covered: int, instrumented: int) -> str:
    return f"{100.0 * covered / instrumented:.1f}%" if instrumented else "n/a"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--lcov", required=True, help="path to lcov.info")
    parser.add_argument("--base", required=True, help="base revision, e.g. origin/main")
    parser.add_argument("--head", default="HEAD", help="head revision (default HEAD)")
    args = parser.parse_args()

    changes = changed_lines(args.base, args.head)
    coverage = lcov_coverage(args.lcov)

    rows = []
    uncovered_files = []
    total_changed = total_instrumented = total_covered = 0
    for path in sorted(changes):
        lines = changes[path]
        key = resolve(path, coverage)
        if key is None or not lines:
            uncovered_files.append(path)
            continue
        hits = coverage[key]
        instrumented = sorted(number for number in lines if number in hits)
        covered = sum(1 for number in instrumented if hits[number] > 0)
        if not instrumented:
            uncovered_files.append(path)
            continue
        total_changed += len(lines)
        total_instrumented += len(instrumented)
        total_covered += covered
        rows.append(
            f"| `{path}` | {len(lines)} | {len(instrumented)} | {covered} "
            f"| {percent(covered, len(instrumented))} |"
        )

    print("### Changed-line coverage (LCOV x git diff)")
    print()
    print(f"Base `{args.base}` to `{args.head}`, from `{args.lcov}`.")
    print()
    if rows:
        print("| File | Changed lines | Instrumented | Covered | Diff coverage |")
        print("| --- | --- | --- | --- | --- |")
        print(*rows, sep="\n")
        print(
            f"| **TOTAL** | {total_changed} | {total_instrumented} | {total_covered} "
            f"| {percent(total_covered, total_instrumented)} |"
        )
    else:
        print("No changed file in this diff has instrumented lines.")
    if uncovered_files:
        print()
        print(
            "Changed files without coverage data (not scored): "
            + ", ".join(f"`{path}`" for path in uncovered_files)
        )
    return 0


if __name__ == "__main__":
    sys.exit(main())