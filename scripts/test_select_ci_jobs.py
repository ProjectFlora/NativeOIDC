import importlib.util
import os
import re
import subprocess
import tempfile
import unittest

import select_ci_jobs
from select_ci_jobs import ALL, CI, JOBS, classify, compute, select, verify


def selected(*paths):
    return set(select(paths))


class RepresentativeChangeTests(unittest.TestCase):
    def test_unshipped_documentation_runs_nothing(self):
        self.assertEqual(selected("CHANGELOG.md", "docs/agent-workflows/issue-to-pr.md", ".gitignore"), set())
        self.assertEqual(selected("scripts/agent-precheck.sh"), {"test"})
        self.assertEqual(selected("scripts/agent-claim.sh"), {"test"})

    def test_sample_sources_run_nothing_but_the_readme_runs_tests(self):
        # No CI job builds the iOS and Windows sample apps; their
        # READMEs are linked from the platform guides, so the release
        # documentation set ships them. The macOS sample runs the `samples`
        # job and the Android sample the `android` job (the tests below).
        self.assertEqual(selected("samples/windows/cpp/CMakeLists.txt",
                                  "samples/windows/cpp/main.cpp",
                                  "samples/windows/dotnet/NativeOidcSample.csproj",
                                  "samples/windows/dotnet/Program.cs",
                                  "samples/windows/dotnet/.gitignore"), set())
        self.assertEqual(selected("samples/windows/README.md"), {"test"})
        self.assertEqual(selected("samples/ios/NativeOidcSample.xcodeproj/project.pbxproj",
                                  "samples/ios/NativeOidcSample-Info.plist",
                                  "samples/ios/NativeOidcSample/NativeOidcSampleApp.swift",
                                  "samples/ios/NativeOidcSample/ContentView.swift",
                                  "samples/ios/NativeOidcSample/SampleModel.swift",
                                  "samples/ios/NativeOidcSample/SampleSettings.swift",
                                  "samples/ios/.gitignore"), set())
        self.assertEqual(selected("samples/ios/README.md"), {"test"})

    def test_macos_sample_sources_run_the_samples_job(self):
        # The `samples` job builds the macOS sample and runs its
        # authorization flow self-test (Issue #338).
        self.assertEqual(selected("samples/macos/Package.swift",
                                  "samples/macos/Sources/NativeOidcSample/NativeOidcSampleApp.swift",
                                  "samples/macos/Sources/NativeOidcSample/ContentView.swift",
                                  "samples/macos/Sources/NativeOidcSample/SampleFlowSelfTest.swift",
                                  "samples/macos/Sources/NativeOidcSample/SampleModel.swift",
                                  "samples/macos/Sources/NativeOidcSample/SampleSettings.swift",
                                  "samples/macos/.gitignore"), {"samples"})
        # The README stays documentation: the release documentation set
        # ships it and the `test` job checks it.
        self.assertEqual(selected("samples/macos/README.md"), {"test"})

    def test_android_sample_sources_run_the_android_job(self):
        # The `android` job builds the Android sample against the release
        # AAR it produces (#429, Orca Bot review on PR #445).
        self.assertEqual(selected("samples/android/app/build.gradle.kts",
                                  "samples/android/app/src/main/AndroidManifest.xml",
                                  "samples/android/app/src/main/kotlin/net/projectflora/nativeoidc/sample/MainActivity.kt",
                                  "samples/android/gradle/wrapper/gradle-wrapper.properties"), {"android"})
        # The README stays documentation: the release documentation set
        # ships it and the `test` job checks it.
        self.assertEqual(selected("samples/android/README.md"), {"test"})

    def test_release_documentation_runs_tests(self):
        # The `test` job builds and checks the release documentation set.
        self.assertEqual(selected("README.md", "docs/user-guide.md", "ROADMAP.md", "FEATURE_MATRIX.md"), {"test"})
        self.assertEqual(selected("scripts/build-release-docs.py"), {"test"})
        self.assertEqual(selected("scripts/check-release-docs.py"), {"test"})
        self.assertEqual(selected("scripts/test_check_release_docs.py"), {"test"})

    def test_shared_rust_core_runs_every_platform(self):
        # The traced static-link smoke compiles the bindings regenerated from
        # the Rust sources, so the core also selects swift_codeql (Issue #422).
        self.assertEqual(selected("src/authorization/session.rs"),
                         ALL - {"licenses", "spm_manifest", "samples"})

    def test_windows_rust_module_runs_rust_checks_and_windows_only(self):
        self.assertEqual(selected("src/windows/loopback.rs"), {"msrv", "test", "lint", "coverage", "windows"})

    def test_swift_adapter_runs_apple_only(self):
        self.assertEqual(selected("Sources/NativeOIDC/MacOSAuthorizationAdapter.swift"),
                         {"apple", "test", "swift_codeql"})

    def test_swift_tests_run_apple(self):
        # #167 moves macOS smoke checks into SwiftTests.
        self.assertEqual(selected("SwiftTests/NativeOIDCTests/NewTests.swift"),
                         {"apple", "test", "swift_codeql"})

    def test_generated_swift_bindings_run_apple_and_binding_check(self):
        self.assertEqual(selected("Sources/NativeOIDC/native_oidc.swift"),
                         {"apple", "test", "swift_codeql"})

    def test_android_emulator_tests_run_android_only(self):
        # #166 runs these on API 28 and API 35.
        self.assertEqual(
            selected("native/android/src/androidTest/kotlin/net/projectflora/nativeoidc/AndroidExternalBrowserAuthorizationTest.kt"),
            {"android", "test"},
        )

    def test_windows_adapter_runs_windows_only(self):
        self.assertEqual(selected("native/windows/dotnet/NativeOidcWindows.cs"), {"windows", "test"})

    def test_keyring_prototype_runs_windows_only(self):
        # #493: the standalone prototype crate is tested on the Windows
        # runner, so it selects only the windows group.
        self.assertEqual(
            selected("prototypes/keyring-state-store/src/lib.rs"), {"windows"})
        self.assertEqual(
            selected("prototypes/keyring-state-store/Cargo.lock"), {"windows"})

    def test_workflow_change_runs_every_ci_job(self):
        # Workflow and action changes other than the CodeQL workflow and the
        # actions the Swift analysis job uses select every CI job, but not
        # the Swift CodeQL group (Issue #422).
        for path in (".github/workflows/ci.yml", ".github/workflows/release.yml",
                     ".github/workflows/release-consumer.yml",
                     ".github/workflows/dependency-audit.yml",
                     ".github/workflows/ci-runner-retry.yml",
                     ".github/actions/setup-android/action.yml"):
            self.assertEqual(selected(path), CI, path)

    def test_codeql_workflow_and_swift_job_actions_run_everything(self):
        self.assertEqual(selected(".github/workflows/codeql.yml"), ALL)
        for path in (".github/actions/setup-xcode/action.yml",
                     ".github/actions/setup-rust-toolchain/action.yml",
                     ".github/actions/setup-cargo-tools/action.yml"):
            self.assertEqual(selected(path), ALL, path)

    def test_swift_codeql_inputs_select_the_group(self):
        # Issue #422: what the traced Swift build compiles, and the scripts
        # and workflow behind it, select the Swift CodeQL group. Each of
        # these paths also selects `apple`, whose selection is unchanged.
        for path in ("Sources/NativeOIDC/MacOSAuthorizationAdapter.swift",
                     "Sources/NativeOIDC/native_oidc.swift",
                     "SwiftTests/NativeOIDCTests/NativeOIDCTests.swift",
                     "Package.swift",
                     "native/apple/MacOSAuthorizationFlowSmoke.swift",
                     "uniffi-bindgen.rs",
                     "src/authorization/session.rs",
                     "scripts/generate-bindings.sh",
                     "scripts/package-apple-xcframework.sh",
                     "scripts/apple-phase-timing.sh",
                     "scripts/normalize_xcframework_plist.py",
                     "scripts/normalize_zip.py",
                     "scripts/rewrite_spm_binary_target.py",
                     "scripts/check-apple-static-link-smoke.sh"):
            groups = selected(path)
            self.assertIn("swift_codeql", groups, path)
            self.assertIn("apple", groups, path)

    def test_unrelated_changes_skip_swift_codeql(self):
        # The coverage-only change set behind Issue #422, and the other
        # changes that never reach the traced Swift build.
        for path in (".github/workflows/ci.yml",
                     "docs/coverage-report.md",
                     "scripts/diff_coverage.py",
                     "src/windows/loopback.rs",
                     "samples/macos/Sources/NativeOidcSample/ContentView.swift",
                     "native/apple/MacOSRealBrowserCheck.swift",
                     "native/consumer-smoke/apple/Package.swift",
                     "scripts/check-ios-authorization-flow.sh",
                     "scripts/generate-third-party-licenses.sh",
                     "docs/swift-xcframework.md"):
            self.assertNotIn("swift_codeql", selected(path), path)

    def test_selector_change_runs_everything(self):
        self.assertEqual(selected("scripts/select_ci_jobs.py"), ALL)
        self.assertEqual(selected("scripts/test_select_ci_jobs.py"), ALL)

    def test_cargo_manifest_runs_everything(self):
        self.assertEqual(selected("Cargo.lock"), ALL)

    def test_build_script_runs_everything(self):
        self.assertEqual(selected("build.rs"), ALL)
        self.assertEqual(selected("build_support/windows_version_resource.rs"), ALL)


class SharedInputTests(unittest.TestCase):
    def test_files_shipped_in_packages_are_not_documentation(self):
        self.assertEqual(selected("LICENSE"), {"apple", "android", "windows"})
        self.assertEqual(selected("docs/swift-xcframework.md"), {"apple", "test"})
        self.assertEqual(selected("native/windows/README.md"), {"windows", "test"})

    def test_compiled_guide_is_not_documentation(self):
        self.assertEqual(selected("docs/windows-cpp-guide.md"), {"windows", "test"})
        self.assertEqual(selected("docs/windows-dotnet-guide.md"), {"windows", "test"})

    def test_notice_template_runs_licenses_and_packages(self):
        self.assertEqual(selected("about.hbs"), {"licenses", "apple", "android", "windows"})

    def test_codecov_config_runs_the_uploading_jobs(self):
        # Codecov applies the configuration to the Rust upload of the
        # coverage job, the Swift upload of the Apple lanes (#448, #451),
        # the .NET wrapper upload of the Windows job (#432), and the Kover
        # unit-test report upload of the Android job (#433).
        self.assertEqual(
            selected("codecov.yml"),
            {"coverage", "apple", "windows", "android"},
        )

    def test_diff_coverage_script_runs_the_jobs_that_run_it(self):
        # The coverage job's Rust changed-line step and the Xcode 27 Apple
        # lane's Swift changed-line step run it (#414, #455).
        self.assertEqual(selected("scripts/diff_coverage.py"), {"coverage", "apple"})

    def test_package_manifest_runs_apple_and_manifest_check(self):
        self.assertEqual(selected("Package.swift"), {"apple", "spm_manifest", "swift_codeql"})

    def test_scripts_also_run_script_unit_tests(self):
        self.assertEqual(selected("scripts/package-windows.ps1"), {"test", "windows"})
        self.assertEqual(selected("scripts/check-authenticode-signature.ps1"), {"test", "windows"})
        self.assertEqual(selected("scripts/test_select_ios_simulator.py"), {"test"})
        self.assertEqual(selected("scripts/check-macos-real-browser.sh"), {"test"})
        self.assertEqual(selected("native/apple/MacOSRealBrowserCheck.swift"), {"apple", "test"})
        self.assertEqual(selected("scripts/generate-bindings.sh"), {"test", "apple", "android", "swift_codeql"})
        self.assertEqual(selected("scripts/apple-phase-timing.sh"), {"test", "apple", "swift_codeql"})
        self.assertEqual(selected("scripts/check-apple-static-link-smoke.sh"), {"test", "apple", "swift_codeql"})
        self.assertEqual(selected("scripts/rewrite_spm_binary_target.py"), {"test", "apple", "swift_codeql"})
        self.assertEqual(selected("scripts/test_apple_phase_timing.py"), {"test"})
        self.assertEqual(selected("scripts/ci_runner_retry.py"), {"test"})
        self.assertEqual(selected("scripts/test_ci_runner_retry.py"), {"test"})
        self.assertEqual(selected("scripts/build-docs-site.py"), {"test"})
        self.assertEqual(selected("scripts/build-swift-docs.sh"), {"test"})
        self.assertEqual(selected("scripts/check-macos-sample-flow.sh"), {"test", "samples"})
        self.assertEqual(selected("scripts/real_browser_mock_provider.py"), {"test", "samples"})
        self.assertEqual(selected("scripts/mock_oauth_provider_common.py"), {"test", "apple", "samples"})

    def test_unknown_paths_run_everything(self):
        self.assertEqual(selected("rust-toolchain.toml"), ALL)
        self.assertEqual(selected("scripts/new-script.sh"), ALL)
        self.assertEqual(selected("native/linux/adapter.c"), ALL)
        self.assertEqual(classify("rust-toolchain.toml")[1], "unclassified path")

    def test_union_of_paths(self):
        self.assertEqual(selected("README.md", "native/windows/include/native_oidc_windows.h",
                                  "native/consumer-smoke/android/app/build.gradle.kts"),
                         {"android", "windows", "test"})

    def test_release_documentation_set_inputs_run_tests(self):
        # Every repository file the release documentation set ships must
        # select the `test` job, which builds and checks the set; a guide
        # that starts linking a new file is caught here.
        root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
        spec = importlib.util.spec_from_file_location(
            "build_release_docs", os.path.join(root, "scripts", "build-release-docs.py"))
        build_release_docs = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(build_release_docs)
        missing = [path for path in build_release_docs.link_closure(root) if "test" not in classify(path)[0]]
        self.assertEqual(missing, [], "add `test` to the rule for each path (docs/ci-job-selection.md)")

    def test_every_tracked_file_is_classified(self):
        root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
        try:
            files = subprocess.run(("git", "-C", root, "ls-files", "-z"), check=True,
                                   capture_output=True, text=True).stdout.split("\0")
        except (OSError, subprocess.CalledProcessError):
            self.skipTest("not a git checkout")
        unclassified = [path for path in files if path and classify(path)[1] == "unclassified path"]
        self.assertEqual(unclassified, [], "add a rule to RULES and docs/ci-job-selection.md")


class GitRepositoryTestCase(unittest.TestCase):
    def setUp(self):
        self._directory = tempfile.TemporaryDirectory()
        self.addCleanup(self._directory.cleanup)
        self._cwd = os.getcwd()
        os.chdir(self._directory.name)
        self.addCleanup(os.chdir, self._cwd)
        self.git("init", "-q", "-b", "main")
        self.git("config", "user.email", "ci@example.invalid")
        self.git("config", "user.name", "CI")
        self.commit("README.md")

    def git(self, *args):
        return subprocess.run(("git",) + args, check=True, capture_output=True, text=True).stdout.strip()

    def commit(self, path):
        directory = os.path.dirname(path)
        if directory:
            os.makedirs(directory, exist_ok=True)
        with open(path, "a", encoding="utf-8") as handle:
            handle.write("change\n")
        self.git("add", path)
        self.git("commit", "-q", "-m", path)
        return self.git("rev-parse", "HEAD")


class DiffRangeTests(GitRepositoryTestCase):
    def test_push_compares_against_previous_commit(self):
        before = self.git("rev-parse", "HEAD")
        self.commit("docs/user-guide.md")
        self.commit("native/windows/README.md")
        jobs, context = compute("push", {"before": before})
        self.assertEqual(set(jobs), {"windows", "test"})
        self.assertEqual(context["files"], ["docs/user-guide.md", "native/windows/README.md"])

    def test_first_push_runs_everything(self):
        jobs, context = compute("push", {"before": "0" * 40})
        self.assertEqual(set(jobs), ALL)
        self.assertEqual(context["mode"], "all")

    def test_unavailable_previous_commit_runs_everything(self):
        jobs, context = compute("push", {"before": "1" * 40})
        self.assertEqual(set(jobs), ALL)
        self.assertIn("not available", context["reason"])

    def test_rewritten_history_runs_everything(self):
        self.git("checkout", "-q", "-b", "other")
        other = self.commit("docs/a.md")
        self.git("checkout", "-q", "main")
        self.commit("docs/b.md")
        jobs, context = compute("push", {"before": other})
        self.assertEqual(set(jobs), ALL)
        self.assertIn("not an ancestor", context["reason"])

    def test_pull_request_compares_merge_commit_with_base_parent(self):
        self.git("checkout", "-q", "-b", "feature")
        self.commit("Sources/NativeOIDC/IOSAuthorizationAdapter.swift")
        self.git("checkout", "-q", "main")
        self.commit("src/lib.rs")  # on the base branch: not part of the PR
        self.git("merge", "-q", "--no-ff", "-m", "merge", "feature")
        jobs, context = compute("pull_request", {})
        self.assertEqual(set(jobs), {"apple", "test", "swift_codeql"})
        self.assertEqual(context["files"], ["Sources/NativeOIDC/IOSAuthorizationAdapter.swift"])

    def test_pull_request_without_merge_commit_runs_everything(self):
        jobs, context = compute("pull_request", {})
        self.assertEqual(set(jobs), ALL)
        self.assertEqual(context["mode"], "all")

    def test_other_events_run_everything(self):
        jobs, _ = compute("workflow_dispatch", {})
        self.assertEqual(set(jobs), ALL)


def changes(**selection):
    outputs = {job: "true" for job in JOBS}
    outputs.update({job: str(value).lower() for job, value in selection.items()})
    return {"result": "success", "outputs": outputs}


class VerifyTests(unittest.TestCase):
    def test_passed_and_intended_skips_pass(self):
        ok, rows = verify({
            "changes": changes(windows=False),
            "test": {"result": "success"},
            "windows_core": {"result": "skipped"},
            "windows_client": {"result": "skipped"},
        })
        self.assertTrue(ok)
        self.assertIn("skipped as intended", rows[1][2])

    def test_failure_fails(self):
        ok, rows = verify({"changes": changes(), "test": {"result": "failure"}})
        self.assertFalse(ok)
        self.assertEqual(rows[0][2], "failed")

    def test_cancel_fails_and_is_named(self):
        ok, rows = verify({"changes": changes(), "apple_adapters": {"result": "cancelled"}})
        self.assertFalse(ok)
        self.assertEqual(rows[0][2], "cancelled")

    def test_skip_of_selected_job_fails(self):
        ok, rows = verify({
            "changes": changes(),
            "windows_core": {"result": "failure"},
            "windows_client": {"result": "skipped"},
        })
        self.assertFalse(ok)
        self.assertIn("skipped although selected", rows[1][2])

    def test_failed_selection_requires_every_job(self):
        ok, rows = verify({
            "changes": {"result": "failure", "outputs": {}},
            "test": {"result": "success"},
            "android_adapters": {"result": "skipped"},
        })
        self.assertFalse(ok)
        self.assertEqual(rows[0][0], "changes")
        self.assertIn("skipped although selected", rows[2][2])

    def test_missing_selection_output_requires_the_job(self):
        ok, _ = verify({"changes": {"result": "success", "outputs": {}}, "lint": {"result": "skipped"}})
        self.assertFalse(ok)

    def test_unknown_job_fails(self):
        ok, rows = verify({"changes": changes(), "new_job": {"result": "success"}})
        self.assertFalse(ok)
        self.assertIn("unknown job", rows[0][2])


class ReportTests(unittest.TestCase):
    def test_report_lists_every_group_and_file(self):
        report = select_ci_jobs.report_markdown(
            select(["CHANGELOG.md", "native/android/build.gradle.kts"]),
            {"mode": "diff", "base": "a" * 40, "head": "b" * 40,
             "files": ["CHANGELOG.md", "native/android/build.gradle.kts"]},
        )
        for job in JOBS:
            self.assertIn(f"| {job} |", report)
        self.assertIn("| android | yes | Android adapter, tests or consumer |", report)
        self.assertIn("| windows | no |", report)
        self.assertIn("- `CHANGELOG.md` → none (documentation)", report)

    def test_report_names_why_everything_runs(self):
        report = select_ci_jobs.report_markdown(select_ci_jobs.select_all("first push"),
                                                {"mode": "all", "reason": "first push", "files": []})
        self.assertIn("All jobs run: first push.", report)


class CodeqlWorkflowTests(unittest.TestCase):
    def test_analyze_swift_references_select_the_group(self):
        # Every script and composite action the analyze_swift job references
        # must select the swift_codeql group, so the selection cannot drift
        # from the workflow (Issue #422).
        root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
        with open(os.path.join(root, ".github", "workflows", "codeql.yml"), encoding="utf-8") as handle:
            body = handle.read().split("\n  analyze_swift:\n", 1)[1]
        # Comment lines mention scripts the job does not run (for example
        # generate-third-party-licenses.sh next to setup-cargo-tools).
        job = "\n".join(line for line in body.splitlines() if not line.lstrip().startswith("#"))
        scripts = set(re.findall(r"scripts/[\w][\w.-]*", job))
        actions = set(re.findall(r"\$/\.github/actions/([\w-]+)", job))
        self.assertTrue(scripts and actions, "no references found: the test no longer parses the workflow")
        for script in sorted(scripts):
            self.assertIn("swift_codeql", classify(script)[0], script)
        for action in sorted(actions):
            path = f".github/actions/{action}/action.yml"
            self.assertIn("swift_codeql", classify(path)[0], path)


if __name__ == "__main__":
    unittest.main()
