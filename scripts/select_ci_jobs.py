#!/usr/bin/env python3
"""Select the CI jobs that a change needs, and check their results.

The rules and the reasons behind them are in docs/ci-job-selection.md.
Every changed path is matched against RULES, first match wins, and the
selected jobs are the union over all paths. A path that matches no rule,
a diff that cannot be computed, or an event without a known base selects
every job: the selector only skips a job when it can name why the change
cannot affect it.

  select_ci_jobs.py select   reads GITHUB_EVENT_NAME, GITHUB_EVENT_PATH and
                             the checked-out history, and writes one
                             `<job>=true|false` output per job, `selection`
                             (JSON) and `report` (Markdown) to GITHUB_OUTPUT.
  select_ci_jobs.py verify   reads NEEDS_JSON (the workflow's `needs`
                             context) and fails unless every job either
                             passed, or was skipped because the selection
                             left it out.
"""

import json
import os
import re
import subprocess
import sys

# Job groups, in the order the workflow and the report list them. Each
# group is one `changes` output that one or more workflow jobs read.
JOBS = (
    "msrv",
    "test",
    "lint",
    "coverage",
    "licenses",
    "spm_manifest",
    "apple",
    "android",
    "windows",
    "samples",
    # The CodeQL workflow's Swift job (codeql.yml, analyze_swift), which a
    # pull request or a push to main can skip (Issues #422, #478).
    "swift_codeql",
)
ALL = frozenset(JOBS)
RUST = frozenset({"msrv", "test", "lint", "coverage"})
# The packaging jobs embed LICENSE and the cargo-about notices.
PACKAGES = frozenset({"apple", "android", "windows"})
# Every job ci.yml and the release workflows run. The Swift CodeQL job is
# not among them: only the swift_codeql group decides it (Issue #422).
CI = ALL - {"swift_codeql"}

# (patterns, jobs, reason). Order matters: the first rule whose pattern
# matches a path decides that path, so specific rules come before the
# directory-wide ones that would also match.
RULES = (
    # CI definition and the selector itself: a mistake here could hide a
    # failure, so they run everything. The CodeQL workflow and the actions
    # the Swift analysis job uses also select the Swift CodeQL group; other
    # workflow and action changes never reach the traced Swift build, so
    # they select the CI jobs but not `swift_codeql` (Issue #422).
    ((".github/workflows/codeql.yml",), ALL, "CodeQL workflow"),
    ((".github/actions/setup-xcode/**", ".github/actions/setup-rust-toolchain/**",
      ".github/actions/setup-cargo-tools/**"),
     ALL, "composite action used by the CI jobs and the Swift CodeQL job"),
    ((".github/**",), CI, "CI workflow"),
    (("scripts/select_ci_jobs.py", "scripts/test_select_ci_jobs.py"), ALL, "CI job selector"),
    # Shared build inputs.
    (("Cargo.toml", "Cargo.lock"), ALL, "Cargo manifest or lockfile"),
    (("build.rs", "build_support/**"), ALL,
     "Cargo build script (runs for every target; links the Windows version resource)"),
    ((".gitattributes",), ALL, "checkout attributes (line endings of build inputs)"),
    # Rust sources. src/windows is compiled only for Windows and for tests
    # (`#[cfg(any(windows, test))]` in src/lib.rs), so Apple, Android and
    # the generated Swift bindings never contain it.
    (("src/windows/**",), RUST | {"windows"}, "Windows Rust module"),
    # The packaging runs generate-bindings.sh on the checkout, and the traced
    # static-link smoke compiles the generated bindings and imports the
    # generated FFI header, so a Rust change to an exported UniFFI type can
    # change what the CodeQL Swift job traces (Issue #422).
    (("src/**",), RUST | PACKAGES | {"swift_codeql"}, "shared Rust core"),
    (("uniffi-bindgen.rs",), RUST | {"apple", "android", "swift_codeql"},
     "UniFFI binding generator (generates the bindings the Swift CodeQL job traces)"),
    (("tests/live-idp/**",), frozenset(), "manual live-IdP fixture, not run in CI"),
    (("tests/**", "examples/**"), RUST, "Rust tests or examples"),
    # The keyring-core state store prototype (Issue #493). It is a standalone
    # crate, not a workspace member, so the Rust jobs never build it; its tests
    # run on the Windows runner, which is the only place the Credential Manager,
    # DPAPI, and size-limit tests execute.
    (("prototypes/**",), {"windows"}, "keyring-core state store prototype (tested on the Windows runner)"),
    # License inputs.
    (("deny.toml",), {"licenses", "test"}, "cargo-deny policy"),
    (("about.toml", "about.hbs"), {"licenses"} | PACKAGES, "third-party notice template"),
    (("LICENSE",), PACKAGES, "LICENSE shipped in every package"),
    # Codecov reads its configuration when it processes the uploads of the
    # coverage job (Rust), the Apple lanes (Swift), the .NET wrapper test run
    # of the Windows job, and the Kover unit-test report of the Android job;
    # no job reads it (#448, #451, #432, #433).
    (("codecov.yml",), {"coverage", "apple", "windows", "android"}, "Codecov configuration (read for the coverage uploads)"),
    # Swift package and Apple adapters. The `swift_codeql` group covers what
    # the CodeQL Swift job traces: the checked-in Swift sources and tests,
    # the generated bindings and their generator, and the package manifest
    # (Issue #422, docs/ci-job-selection.md).
    (("Package.swift",), {"apple", "spm_manifest", "swift_codeql"}, "Swift package manifest"),
    (("Sources/NativeOIDC/native_oidc.swift",), {"apple", "test", "swift_codeql"},
     "generated Swift bindings"),
    # The `test` job builds and checks the release documentation set, which
    # ships the files the documentation links (scripts/build-release-docs.py),
    # so the rules for those files also select it.
    (("Sources/**", "SwiftTests/**"), {"apple", "test", "swift_codeql"},
     "Apple adapters or tests"),
    (("native/apple/MacOSAuthorizationFlowSmoke.swift",), {"apple", "test", "swift_codeql"},
     "static-link smoke source (the Swift CodeQL job compiles it)"),
    (("native/apple/**", "native/consumer-smoke/apple/**"), {"apple", "test"},
     "Apple adapters, tests or consumer"),
    (("docs/swift-xcframework.md",), {"apple", "test"}, "README shipped in the Apple package"),
    (("docs/windows-cpp-guide.md",), {"windows", "test"}, "C++ guide compiled by the Windows consumer"),
    (("docs/windows-dotnet-guide.md",), {"windows", "test"}, ".NET guide compiled by the Windows consumer"),
    # Android and Windows adapters. native/windows/README.md is shipped in
    # the Windows package, so it is not treated as documentation.
    (("native/android/**", "native/consumer-smoke/android/**"), {"android", "test"},
     "Android adapter, tests or consumer"),
    (("native/windows/**", "native/consumer-smoke/windows/**"), {"windows", "test"}, "Windows adapter or consumer"),
    # Scripts. The `test` job runs every scripts/test_*.py, so each script
    # also selects it.
    (("scripts/generate-bindings.sh",), {"test", "apple", "android", "swift_codeql"},
     "binding generation script (input of the bindings the Swift CodeQL job traces)"),
    (("scripts/generate-third-party-licenses.sh",), {"test", "licenses"} | PACKAGES, "license notice script"),
    (("scripts/check-spm-bindings.sh",), {"test"}, "Swift bindings check"),
    (("scripts/check-action-pinning.sh",), {"test"},
     "action pinning check (the test job runs it; its unit tests run with every scripts/test_*.py)"),
    (("scripts/check-spm-manifest.sh", "scripts/update-package-swift.py"), {"test", "spm_manifest"},
     "Swift package manifest check"),
    (("scripts/test_normalize_zip.py",), {"test", "apple"}, "zip normalizer tests (real ditto runs on macOS)"),
    # The mock provider shared by the iOS flow check, the real-browser
    # checks, and the macOS sample flow check.
    (("scripts/mock_oauth_provider_common.py",), {"test", "apple", "samples"},
     "shared mock provider code"),
    # The CodeQL Swift job (codeql.yml, analyze_swift, Issue #422): packages
    # the XCFramework with package-apple-xcframework.sh (which sources
    # apple-phase-timing.sh and normalizes the archive with the normalize_*
    # scripts), points Package.swift at it with rewrite_spm_binary_target.py,
    # and then the traced builds compile the package and run
    # check-apple-static-link-smoke.sh. The packaging-run flow checks do not
    # produce anything the traced build compiles, so they stay on the plain
    # Apple rule below.
    (("scripts/package-apple-xcframework.sh", "scripts/apple-phase-timing.sh",
      "scripts/normalize_xcframework_plist.py", "scripts/normalize_zip.py",
      "scripts/rewrite_spm_binary_target.py", "scripts/check-apple-static-link-smoke.sh"),
     {"test", "apple", "swift_codeql"}, "script the Swift CodeQL job runs"),
    (("scripts/check-apple-adapters.sh",
      "scripts/check-apple-release-consumer.sh",
      "scripts/check-ios-authorization-flow.sh", "scripts/check-spm-package.sh",
      "scripts/install-ios-simulator-runtime.sh", "scripts/ios-mock-oauth-provider.py",
      "scripts/select_ios_simulator.py", "scripts/check_lcov_executed.py",
      "scripts/test_ios_mock_oauth_provider.py"),
     {"test", "apple"}, "Apple CI script"),
    (("scripts/check-android-targets.sh", "scripts/check-android-release-consumer.sh",
      "scripts/check-android-maven-bundle.sh"),
     {"test", "android"}, "Android CI script"),
    (("scripts/package-windows.ps1", "scripts/check-windows-release-consumer.ps1",
      "scripts/check-authenticode-signature.ps1"),
     {"test", "windows"}, "Windows CI script"),
    # The macOS sample flow check and the provider it runs against: the
    # `samples` job builds and runs the sample, the `test` job runs the
    # provider's unit tests.
    (("scripts/check-macos-sample-flow.sh", "scripts/real_browser_mock_provider.py"),
     {"test", "samples"}, "macOS sample flow check or its mock provider"),
    # Used only by the release workflows, which keep their full checks, or
    # by the manual real-browser verification; the `test` job runs their
    # unit tests.
    (("scripts/android_maven_central_release.py", "scripts/download-release-asset.sh",
      "scripts/check-android-maven-consumer.sh", "scripts/check-android-maven-publication-status.sh",
      "scripts/verify-android-maven-consumer.sh", "scripts/check-gpg-keyserver.sh",
      "scripts/package-nuget.ps1", "scripts/check-nuget-consumer.ps1",
      "scripts/check-macos-real-browser.sh", "scripts/check-windows-real-browser.ps1",
      "scripts/mock_oauth_provider_common.py",
      "scripts/openpgp_key.py", "scripts/test_*.py"),
     {"test"}, "release-only or manual script, or script unit test"),
    (("scripts/build-release-docs.py", "scripts/check-release-docs.py"), {"test"},
     "release documentation set scripts (run by the test job)"),
    (("scripts/build-docs-site.py", "scripts/build-swift-docs.sh"), {"test"},
     "API reference site scripts (run by docs.yml, which has its own path filters; "
     "the test job runs the assembler's unit tests)"),
    (("scripts/diff_coverage.py",), {"coverage", "apple"},
     "changed-line coverage script (#414, #455; run by the coverage job and "
     "the Xcode 27 Apple lane's Swift changed-line step)"),
    # Documentation. The documentation index and the files it links make up
    # the release documentation set, which the `test` job builds and checks.
    # Agent workflow notes and the sample sources: no CI job builds or runs
    # them, except the macOS sample, which the `samples` job builds and runs
    # (Issue #338), and the Android sample, which the `android` job builds
    # against the release AAR (#429). The sample READMEs are linked from the
    # platform guides, so the release documentation set ships them and the
    # `test` job checks them.
    (("docs/agent-workflows/**",), frozenset(), "agent workflow documentation (not in the release documentation set)"),
    (("AGENTS.md",), frozenset(), "instructions for coding agents (not in the release documentation set)"),
    (("CONTRIBUTING.md",), frozenset(), "contribution and branch-management guide (not in the release documentation set)"),
    (("scripts/agent-precheck.sh", "scripts/agent-claim.sh"), {"test"},
     "agent workflow precheck and claim script (run only by Orca automations; the test job runs their fake-GitHub tests)"),
    (("scripts/ci_runner_retry.py",), {"test"},
     "runner-acquisition retry script (run only by ci-runner-retry.yml from the default branch; the test job runs its unit tests)"),
    (("samples/**/README.md",), {"test"}, "sample README, linked from a platform guide (release documentation set)"),
    (("samples/macos/**",), {"samples"}, "macOS sample sources (the macOS sample flow job builds and runs them)"),
    (("samples/android/**",), {"android"}, "Android sample sources (the Android job builds the sample against the release AAR)"),
    (("samples/**",), frozenset(), "sample app sources (no CI job builds them)"),
    (("README.md", "ROADMAP.md", "FEATURE_MATRIX.md", "docs/**"), {"test"}, "release documentation set"),
    # Documentation that no build, package or check reads.
    (("CHANGELOG.md", ".gitignore"), frozenset(), "documentation"),
)

ZERO_SHA = "0" * 40
# Keeps the PR report comment well under GitHub's comment size limit.
MAX_LISTED_FILES = 200


def _pattern_regex(pattern):
    parts = []
    for token in re.split(r"(\*\*|\*)", pattern):
        if token == "**":
            parts.append(".*")
        elif token == "*":
            parts.append("[^/]*")
        else:
            parts.append(re.escape(token))
    return re.compile("".join(parts))


_COMPILED = tuple(
    (tuple(_pattern_regex(pattern) for pattern in patterns), frozenset(jobs), reason)
    for patterns, jobs, reason in RULES
)


def classify(path):
    """Return (jobs, reason) for one repository-relative path."""
    for patterns, jobs, reason in _COMPILED:
        if any(pattern.fullmatch(path) for pattern in patterns):
            return jobs, reason
    return ALL, "unclassified path"


def select(paths):
    """Return {job: [reasons]} for the jobs that `paths` select."""
    selected = {}
    for path in paths:
        jobs, reason = classify(path)
        for job in jobs:
            selected.setdefault(job, [])
            if reason not in selected[job]:
                selected[job].append(reason)
    return selected


def select_all(reason):
    return {job: [reason] for job in JOBS}


def _git(*args):
    return subprocess.run(("git",) + args, check=True, capture_output=True, text=True).stdout


def _commit_exists(sha):
    return subprocess.run(("git", "cat-file", "-e", f"{sha}^{{commit}}"), capture_output=True).returncode == 0


def diff_range(event_name, event):
    """Return (base, head, None) for the change to test, or (None, None, reason)."""
    if event_name == "pull_request":
        # actions/checkout checks out the PR's test merge commit, whose first
        # parent is the base branch it would merge into.
        parents = _git("rev-list", "--parents", "-n", "1", "HEAD").split()
        if len(parents) != 3:
            return None, None, "pull request checkout is not a merge commit"
        return parents[1], "HEAD", None
    if event_name == "push":
        before = event.get("before") or ""
        if not before or before == ZERO_SHA:
            return None, None, "first push of the branch (no previous commit)"
        if not _commit_exists(before):
            return None, None, f"previous commit {before} is not available"
        if subprocess.run(("git", "merge-base", "--is-ancestor", before, "HEAD"), capture_output=True).returncode:
            return None, None, f"previous commit {before} is not an ancestor (history rewritten)"
        return before, "HEAD", None
    return None, None, f"event `{event_name}` has no base to compare"


def changed_paths(base, head):
    output = _git("diff", "--name-only", "--no-renames", "-z", base, head)
    return [path for path in output.split("\0") if path]


def compute(event_name, event):
    """Return (selected, context) where context describes what was compared."""
    try:
        base, head, reason = diff_range(event_name, event)
        if reason:
            return select_all(reason), {"mode": "all", "reason": reason, "files": []}
        paths = changed_paths(base, head)
    except (subprocess.CalledProcessError, OSError) as error:
        reason = f"could not compute the diff ({error})"
        return select_all(reason), {"mode": "all", "reason": reason, "files": []}
    base_sha = _git("rev-parse", base).strip()
    head_sha = _git("rev-parse", head).strip()
    return select(paths), {"mode": "diff", "base": base_sha, "head": head_sha, "files": paths}


def report_markdown(selected, context):
    lines = ["#### Job selection", ""]
    if context["mode"] == "all":
        lines.append(f"All jobs run: {context['reason']}.")
    else:
        files = context["files"]
        lines.append(
            f"Compared `{context['base'][:12]}`..`{context['head'][:12]}`: {len(files)} changed file(s)."
        )
    lines += ["", "| Job group | Selected | Why |", "| --- | --- | --- |"]
    for job in JOBS:
        if job in selected:
            lines.append(f"| {job} | yes | {'; '.join(selected[job])} |")
        else:
            lines.append(f"| {job} | no | no changed file affects it |")
    if context["mode"] == "diff":
        lines += ["", "<details><summary>Changed files</summary>", ""]
        for path in context["files"][:MAX_LISTED_FILES]:
            jobs, reason = classify(path)
            names = ", ".join(job for job in JOBS if job in jobs) or "none"
            lines.append(f"- `{path}` → {names} ({reason})")
        if len(context["files"]) > MAX_LISTED_FILES:
            lines.append(f"- … and {len(context['files']) - MAX_LISTED_FILES} more")
        lines += ["", "</details>"]
    return "\n".join(lines)


def _write_output(name, value):
    path = os.environ.get("GITHUB_OUTPUT")
    if not path:
        print(f"{name}={value}")
        return
    with open(path, "a", encoding="utf-8") as output:
        if "\n" in value:
            delimiter = "EOF_SELECT_CI_JOBS"
            output.write(f"{name}<<{delimiter}\n{value}\n{delimiter}\n")
        else:
            output.write(f"{name}={value}\n")


def command_select():
    event_name = os.environ.get("GITHUB_EVENT_NAME", "")
    event = {}
    event_path = os.environ.get("GITHUB_EVENT_PATH")
    if event_path:
        with open(event_path, encoding="utf-8") as handle:
            event = json.load(handle)
    selected, context = compute(event_name, event)
    report = report_markdown(selected, context)
    for job in JOBS:
        _write_output(job, "true" if job in selected else "false")
    _write_output("selection", json.dumps({job: job in selected for job in JOBS}))
    _write_output("report", report)
    print(report)
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary:
        with open(summary, "a", encoding="utf-8") as handle:
            handle.write(report + "\n")
    return 0


# Workflow job id -> the group whose selection decides whether it runs.
JOB_GROUPS = {
    "msrv": "msrv",
    "test": "test",
    "lint": "lint",
    "coverage": "coverage",
    "licenses": "licenses",
    "spm_manifest": "spm_manifest",
    "apple_adapters": "apple",
    "android_adapters": "android",
    "windows_core": "windows",
    "windows_client": "windows",
    "macos_sample_flow": "samples",
}


def verify(needs):
    """Return (ok, rows); rows are (job, result, verdict) for the needs given."""
    changes = needs.get("changes")
    rows = []
    ok = True
    selection_known = changes is not None and changes.get("result") == "success"
    if changes is not None and not selection_known:
        ok = False
        rows.append(("changes", changes.get("result", "missing"),
                     "job selection did not succeed, so every job was required to run"))
    outputs = changes.get("outputs", {}) if selection_known else {}
    for job, need in needs.items():
        if job == "changes":
            continue
        group = JOB_GROUPS.get(job)
        if group is None:
            ok = False
            rows.append((job, need.get("result", "missing"), "unknown job: add it to JOB_GROUPS"))
            continue
        expected = outputs.get(group) != "false" if selection_known else True
        result = need.get("result", "missing")
        if result == "success":
            rows.append((job, result, "passed"))
        elif result == "skipped" and not expected:
            rows.append((job, result, "skipped as intended: not affected by the change"))
        elif result == "skipped":
            ok = False
            rows.append((job, result, "skipped although selected (a job it needs did not pass)"))
        elif result == "cancelled":
            ok = False
            rows.append((job, result, "cancelled"))
        else:
            ok = False
            rows.append((job, result, "failed"))
    return ok, rows


def command_verify():
    needs = json.loads(os.environ.get("NEEDS_JSON") or "{}")
    if not needs:
        print("NEEDS_JSON is empty: no job results to check", file=sys.stderr)
        return 1
    ok, rows = verify(needs)
    lines = ["| Job | Result | Verdict |", "| --- | --- | --- |"]
    lines += [f"| {job} | {result} | {verdict} |" for job, result, verdict in rows]
    table = "\n".join(lines)
    print(table)
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary:
        with open(summary, "a", encoding="utf-8") as handle:
            handle.write(table + "\n")
    if not ok:
        print("::error::One or more CI jobs failed, were cancelled, or were skipped although selected.")
    return 0 if ok else 1


def main(argv):
    commands = {"select": command_select, "verify": command_verify}
    if len(argv) != 2 or argv[1] not in commands:
        print(f"usage: {argv[0]} select|verify", file=sys.stderr)
        return 2
    return commands[argv[1]]()


if __name__ == "__main__":
    sys.exit(main(sys.argv))
