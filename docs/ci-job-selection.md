# CI job selection

The CI workflow (`.github/workflows/ci.yml`) runs only the jobs that a
change can affect. A documentation-only pull request does not start the macOS,
Windows and Android validation, while a change to the shared Rust core still
runs every platform. The release workflows (`release.yml`,
`release-consumer.yml`) are not affected: they always run their full
validation.
The Docs workflow (`.github/workflows/docs.yml`) does not use the selection
either: its own `paths` filters name what the API references are built from
([api-references.md](api-references.md)).
The CodeQL workflow (`.github/workflows/codeql.yml`) uses the `swift_codeql`
group to decide whether a pull request or a push to `main` runs its Swift
analysis; every other CodeQL language, and every weekly run, ignores the
selection (see `docs/ci-toolchains.md`, "CodeQL").

The rules are in [`scripts/select_ci_jobs.py`](../scripts/select_ci_jobs.py)
(`RULES`), and their unit tests in
[`scripts/test_select_ci_jobs.py`](../scripts/test_select_ci_jobs.py) cover the
representative cases. This page explains them; when the two differ, the
script is what CI runs, and both must be updated together.

## How a run is decided

1. The `Select CI jobs` job (`changes`) lists the changed files (renames count
   as both the old and the new path).
2. Each path is matched against the rules in order; the first matching rule
   decides which job groups that path needs.
3. The selected groups are the union over all changed paths. Each group is
   one `changes` output (`true` or `false`). A job is skipped only when
   `Select CI jobs` succeeded and set its output to `false`.

The selector is conservative. It skips a job only when it can name why the
change cannot affect it. Every job runs when:

- a path matches no rule ("unclassified path"),
- the change touches the selector or its tests, `Cargo.toml`, `Cargo.lock`,
  the Cargo build script (`build.rs`, `build_support/**`) or `.gitattributes`,
- the change touches a workflow or composite action (a workflow change runs
  every CI job; the CodeQL Swift job narrows this, see below),
- the diff cannot be computed (see below), or
- the `Select CI jobs` job itself fails, even if it wrote some outputs before
  failing.

### What is compared

| Event | Compared range |
| --- | --- |
| Pull request (same repository or fork) | The PR's test merge commit against its first parent, the base branch it merges into. Every push to the PR is judged on the whole PR, not only on the last push. Fork PRs need no token for this. |
| Push to `main` | The pushed commit against `before`, the commit `main` pointed to previously. |
| First push of a branch (`before` is all zeros), `before` not in the history, or history rewritten (`before` is not an ancestor) | Nothing: every job runs. |
| Any other event | Nothing: every job runs. |

## Job groups and their inputs

| Group | Jobs (check names) |
| --- | --- |
| `msrv` | MSRV |
| `test` | Rust, Python, docs, and bindings (Rust tests, rustdoc, the release documentation set build and check, binding generation, Swift package bindings match, `scripts/test_*.py`) |
| `lint` | Formatting and Clippy |
| `coverage` | Coverage |
| `licenses` | Dependency licenses |
| `spm_manifest` | Swift package manifest is consistent |
| `apple` | Apple package and adapters validation (Xcode 26 with iOS 18, Xcode 27 with iOS latest), and the required `Apple validation` check that collects them |
| `android` | Android package and adapters validation (unit tests, the Kover unit-test coverage report, API 28 and API 35 emulator tests with their coverage reports, release AAR and Maven publication checks, and the Android sample build against the release AAR) |
| `windows` | Windows package validation, Windows 11 client consumers (x64 emulation) |
| `samples` | macOS sample authorization flow (builds the macOS sample and runs its authorization flow self-test against the local mock provider, headless) |
| `swift_codeql` | The CodeQL workflow's `Analyze (swift)` job (`.github/workflows/codeql.yml`), which a pull request or a push to `main` can skip (#422, #478) |

"Rust" below means `msrv`, `test`, `lint` and `coverage`; "packages" means
`apple`, `android` and `windows`, the jobs that build and check a release
package.

| Changed path | Groups | Why |
| --- | --- | --- |
| `.github/workflows/codeql.yml` | all | The CodeQL workflow. |
| `.github/actions/setup-xcode/**`, `.github/actions/setup-rust-toolchain/**`, `.github/actions/setup-cargo-tools/**` | all | Composite actions the CI jobs and the Swift CodeQL job use. |
| `.github/**` | all except `swift_codeql` | A workflow change can change any check, so it is not judged by the rules it may itself break. Changes outside the CodeQL workflow and the actions above never reach the traced Swift build, so they do not select the CodeQL Swift job (#422). |
| `scripts/select_ci_jobs.py`, `scripts/test_select_ci_jobs.py` | all | The selector itself. |
| `Cargo.toml`, `Cargo.lock` | all | Dependencies, features and version feed every build, the license notices and the Swift package manifest check. |
| `build.rs`, `build_support/**` | all | Cargo runs the build script for every target; on Windows MSVC targets it links the DLL's version resource. |
| `.gitattributes` | all | Line endings of checked-out build inputs (for example `about.hbs`). |
| `src/windows/**` | Rust, `windows` | Compiled only for Windows and for tests (`#[cfg(any(windows, test))]` in `src/lib.rs`), so it is in neither the Apple and Android libraries nor the generated bindings. |
| `src/**` (other) | Rust, packages, `swift_codeql` | The shared core every platform links, and the source of the UniFFI bindings: packaging regenerates them from the checkout, and the CodeQL Swift job's traced static-link smoke compiles the generated bindings and imports the generated FFI header. |
| `uniffi-bindgen.rs` | Rust, `apple`, `android`, `swift_codeql` | Generates the Swift and Kotlin bindings; the generated Swift bindings are inputs the CodeQL Swift job traces. |
| `tests/live-idp/**` | none | Manual live-IdP fixture; no CI job uses it. |
| `tests/**`, `examples/**` | Rust | Rust integration tests and examples. |
| `prototypes/**` | `windows` | The keyring-core state store prototype (#493): a standalone crate, not a workspace member, so the Rust jobs never build it; its tests run on the Windows runner, the only place the Credential Manager, DPAPI, and size-limit tests execute. |
| `deny.toml` | `licenses`, `test` | `cargo deny` reads it, and the release documentation set ships it. |
| `about.toml`, `about.hbs` | `licenses`, packages | Every package ships the generated third-party notices. |
| `LICENSE` | packages | Shipped in every package, and the package checks look for it. |
| `codecov.yml` | `coverage`, `apple`, `windows`, `android` | Codecov reads it when it processes the Rust upload of the coverage job, the Swift upload of the Apple lanes, the .NET wrapper upload of the Windows job, and the Kotlin unit-test report upload of the Android job (components and flags, [#448](https://github.com/ProjectFlora/NativeOIDC/issues/448), [#451](https://github.com/ProjectFlora/NativeOIDC/issues/451), [#432](https://github.com/ProjectFlora/NativeOIDC/issues/432), [#433](https://github.com/ProjectFlora/NativeOIDC/issues/433); [coverage-report.md](coverage-report.md#codecov-components)); no job reads it. |
| `Package.swift` | `apple`, `spm_manifest`, `swift_codeql` | Swift package build and manifest check; the CodeQL Swift job builds the package. |
| `Sources/NativeOIDC/native_oidc.swift` | `apple`, `test`, `swift_codeql` | Generated bindings, compared with a fresh generation. The drift diff now runs in the `test` job, so `native_oidc.swift` (the checked-in copy) selects `test` as well as `apple`. The CodeQL Swift job compiles the checked-in copy. |
| `Sources/**`, `SwiftTests/**` | `apple`, `test`, `swift_codeql` | Apple adapters, XCTest (including the tests #167 moves there). The guides link some of these files, so the release documentation set ships them. The CodeQL Swift job traces their macOS and iOS simulator builds. |
| `native/apple/MacOSAuthorizationFlowSmoke.swift` | `apple`, `test`, `swift_codeql` | The static-link smoke source, which the CodeQL Swift job compiles. |
| `native/apple/**`, `native/consumer-smoke/apple/**` | `apple`, `test` | Apple adapters, the iOS flow smoke, and the release consumer. The guides link some of these files, so the release documentation set ships them. |
| `docs/swift-xcframework.md` | `apple`, `test` | Shipped as the Apple package's README, and in the release documentation set. |
| `docs/windows-cpp-guide.md` | `windows`, `test` | The Windows C++ consumer compiles and runs the guide's `cpp` blocks; the release documentation set ships it. |
| `docs/windows-dotnet-guide.md` | `windows`, `test` | The Windows .NET guide fixture compiles and runs the guide's `csharp` blocks; the release documentation set ships it. |
| `native/android/**`, `native/consumer-smoke/android/**` | `android`, `test` | Android adapter, unit and emulator tests (including the API 35 run from #166), and the release consumer. The guides link some of these files. |
| `native/windows/**`, `native/consumer-smoke/windows/**` | `windows`, `test` | Windows header, .NET wrapper, consumers. `native/windows/README.md` is shipped in the Windows package; the header, the wrapper and the guide examples are in the release documentation set. The NuGet consumer fixture (`native/consumer-smoke/windows/nuget/**`, #469) is run only by the release workflows' NuGet jobs and ships in the release documentation set as an example source, like the other consumer fixtures. |
| `scripts/generate-bindings.sh` | `test`, `apple`, `android`, `swift_codeql` | Binding generation; an input of the bindings the CodeQL Swift job traces. |
| `scripts/generate-third-party-licenses.sh` | `test`, `licenses`, packages | License notices. |
| `scripts/check-spm-bindings.sh` | `test` | Swift bindings check, now runs inside the `test` job after binding generation reuses its output. |
| `scripts/check-action-pinning.sh` | `test` | Action pinning check (#336): the `test` job runs it as a named step; its unit tests run with every `scripts/test_*.py`. |
| `scripts/check-spm-manifest.sh`, `scripts/update-package-swift.py` | `test`, `spm_manifest` | |
| `scripts/test_normalize_zip.py` | `test`, `apple` | Its real-`ditto` tests run only on macOS. |
| Scripts the CodeQL Swift job runs (`package-apple-xcframework.sh`, `apple-phase-timing.sh`, `normalize_xcframework_plist.py`, `normalize_zip.py`, `rewrite_spm_binary_target.py`, `check-apple-static-link-smoke.sh`) | `test`, `apple`, `swift_codeql` | The packaging and the traced steps of `analyze_swift` (#422). The flow checks the packaging runs do not produce anything the traced build compiles, so they stay on the plain Apple rule. |
| Apple CI scripts (`check-apple-adapters.sh`, `check-apple-release-consumer.sh`, `check-ios-*`, `check-spm-package.sh`, `install-ios-simulator-runtime.sh`, `ios-mock-oauth-provider.py`, `select_ios_simulator.py`, `check_lcov_executed.py`) | `test`, `apple` | |
| Android CI scripts (`check-android-targets.sh`, `check-android-release-consumer.sh`, `check-android-maven-bundle.sh`) | `test`, `android` | |
| Windows CI scripts (`package-windows.ps1`, `check-windows-release-consumer.ps1`, `check-authenticode-signature.ps1`) | `test`, `windows` | |
| Release-only scripts (`check-android-maven-consumer.sh`, `check-android-maven-publication-status.sh`, `verify-android-maven-consumer.sh`, `check-gpg-keyserver.sh`, `package-nuget.ps1`, `check-nuget-consumer.ps1`), manual real-browser scripts (`check-macos-real-browser.sh`, `check-windows-real-browser.ps1`) and other `scripts/test_*.py` | `test` | The release workflows or a maintainer run them; the `test` job runs their unit tests. The NuGet pair (#469) runs only in the release workflows' NuGet jobs and has no unit tests of its own: a release candidate run is its validation gate before merge ([releasing.md](releasing.md#publishing-to-nuget)). The real-browser check sources (`native/apple/MacOSRealBrowserCheck.swift`, `native/consumer-smoke/windows/real-browser/**`) follow their platform's rule: the Apple job type-checks the Swift file, and the Windows project is kept under the Windows consumer rule. |
| `scripts/check-macos-sample-flow.sh`, `scripts/real_browser_mock_provider.py` | `test`, `samples` | The macOS sample flow check and the mock provider it runs against (the `test` job runs the provider's unit tests). |
| `scripts/mock_oauth_provider_common.py` | `test`, `apple`, `samples` | The mock provider shared by the iOS flow check, the real-browser checks, and the macOS sample flow check. |
| `scripts/build-release-docs.py`, `scripts/check-release-docs.py` | `test` | The `test` job builds and checks the release documentation set with them; the release workflows run them too. |
| `scripts/build-docs-site.py`, `scripts/build-swift-docs.sh` | `test` | The API reference site scripts ([api-references.md](api-references.md)). Only `docs.yml` runs them, and it has its own path filters; the `test` job runs the assembler's unit tests (`scripts/test_build_docs_site.py`). |
| `scripts/agent-precheck.sh`, `scripts/agent-claim.sh` | `test` | Precheck and claim script for the agent workflow automations. Only Orca runs them, and no build or package reads them; the `test` job runs their fake-GitHub tests (`scripts/test_agent_*.py`). |
| `scripts/ci_runner_retry.py` | `test` | Only `ci-runner-retry.yml` runs it, from the default branch after a CI run fails, so no job of the pull request's own run executes it; the `test` job runs its unit tests (`scripts/test_ci_runner_retry.py`). |
| `scripts/diff_coverage.py` | `coverage`, `apple` | Changed-line coverage table in the job summaries (#414, #455); the coverage job's Rust step and the Xcode 27 Apple lane's Swift changed-line step run it. |
| Any other file under `scripts/` | all | Unclassified. |
| `docs/agent-workflows/**` | none | Agent workflow notes; the documentation index does not link them, so they are not in the release documentation set. |
| `AGENTS.md` | none | Instructions that coding agents load; the documentation index does not link it, so it is not in the release documentation set. |
| `CONTRIBUTING.md` | none | The contribution and branch-management guide; the documentation index does not link it, so it is not in the release documentation set. |
| `samples/**/README.md` | `test` | A platform guide links the sample README, so the release documentation set ships it and the `test` job builds and checks the set. |
| `samples/macos/**` (except the rules above) | `samples` | macOS sample sources: the macOS sample job builds the sample and runs its authorization flow self-test (Issue #338). |
| `samples/android/**` (except the rules above) | `android` | Android sample sources: the Android job builds the sample with `assembleDebug` against the release AAR it produces in the same job (#429). |
| `samples/**` (except the rules above) | none | Sample app sources; no CI job builds or runs them (the sample README documents how to build them locally). |
| `README.md`, `ROADMAP.md`, `FEATURE_MATRIX.md`, `docs/**` (except the rules above) | `test` | The release documentation set: the `test` job builds it and checks every link. |
| `CHANGELOG.md`, `.gitignore` | none | No build, package or check reads them. |
| Anything else | all | Unclassified. |

Documentation is not excluded by file extension: a Markdown file that a
package ships (`docs/swift-xcframework.md`, `native/windows/README.md`) or a
file that a check reads (`docs/windows-cpp-guide.md`, `docs/windows-dotnet-guide.md`) is classified with the job that uses it. The unit
test `test_every_tracked_file_is_classified` fails when a tracked file
matches no rule, so a new file needs a rule (or knowingly runs everything).

The release documentation set is every file reachable by relative links
from `docs/README.md` ([`scripts/build-release-docs.py`](../scripts/build-release-docs.py)),
so the documentation and the source files it links all feed the `test`
job. The unit test `test_release_documentation_set_inputs_run_tests`
computes that set from the checkout and fails when one of its files does
not select `test`, so a guide that starts linking a new file needs its rule
updated.

## Skips, failures and required checks

GitHub reports a job skipped by its `if` condition as successful, including
for a required check. A skip is therefore safe only when it was intended,
which the workflow checks in two places:

- **`Apple validation`** (required) collects all of its matrix
  configurations (each configuration runs as its own `apple_adapters`
  job; the required check aggregates their results). It passes when all
  pass, or when the job was skipped because the selection set `apple` to
  `false`.
- **`CI result`** collects every job. It passes only when each job either
  passed or was skipped because its group was not selected. It fails, and
  names the job, when a job failed, was cancelled, or was skipped although
  selected (for example the Windows 11 client consumers when the Windows core
  job failed), and when the `Select CI jobs` job did not succeed.

Both run `scripts/select_ci_jobs.py verify` with the workflow's `needs`
context, and both run with `always()`, so a cancelled run makes them fail
instead of leaving them pending.

The CodeQL workflow has no verify job: `Analyze (swift)` reads the
`swift_codeql` output directly, and a skip by its `if` reports as successful,
so the run completes and code scanning still reports for every other language
(#422). A pull request the selection skips is still analyzed on a
Swift-relevant push to `main`, or by the weekly run.

The other required checks keep their names and are each a single job, so a
failure in one of them is reported by that check. When the selection fails,
they all run. The one remaining gap is a run cancelled while
`Select CI jobs` is still running: the jobs waiting for it are then skipped,
which GitHub shows as passed, while `CI result` and `Apple adapters
validation` fail. Requiring `CI result` in the branch protection closes that
gap; it is the only check that covers every job, including the ones that
are not required individually.

## PR report

The `PR report` comment marks each check as passed, failed, `⏭️ skipped (not
affected)` (an intended skip) or `⚠️ skipped` (any other skip), and adds the
job selection: the compared commits, each group with the reasons it was
selected, and each changed file with its groups. When the `coverage` job
succeeded, it also links the Codecov pull request report and the run's raw
LCOV artifact (`lcov-coverage`, [#413](https://github.com/ProjectFlora/NativeOIDC/issues/413),
[#455](https://github.com/ProjectFlora/NativeOIDC/issues/455),
[coverage-report.md](coverage-report.md)); a skipped or failed coverage run
adds no link. The same selection is
written to the `Select CI jobs` job summary, and each check of the run is in
the `CI result` job summary.

## Changing the rules

1. Edit `RULES` in `scripts/select_ci_jobs.py`, placing a specific rule
   before a directory-wide rule that would also match.
2. Add a test case to `scripts/test_select_ci_jobs.py`.
3. Update the table above.
4. A new job in `ci.yml` needs a group (a `changes` output and an entry in
   `JOBS`), an `if` on that output, an entry in `JOB_GROUPS`, and a place in
   the `needs` of `CI result` and `PR report`. `CI result` fails on a job it
   does not know.

## Name audit

Every workflow, job, and step name in `ci.yml`, `release.yml`,
`release-consumer.yml`, and `dependency-audit.yml`, and every script that a
workflow runs, directly or through another script (including the
`scripts/test_*.py` modules that the CI runs), was checked against what
it runs ([#253](https://github.com/ProjectFlora/NativeOIDC/issues/253)).
Scripts that no workflow runs are covered by the
[naming audit](naming-audit.md). The renames change names only: the same
jobs, steps, and commands run, and the workflow job ids (which `JOB_GROUPS`,
the `verify` checks, and [ci-toolchains.md](ci-toolchains.md) use) are
unchanged. No job or step was split: a split would add checks and runners
without verifying anything new, and a name that lists the responsibilities
describes the job just as well. Unnamed steps (`uses:` or `run:` without a
`name:`) are shown by GitHub as the action or the command itself, so they
always describe what they run.

### Workflows and jobs

| Workflow / job id | Name | Decision | What it runs |
|---|---|---|---|
| `ci.yml` | `CI` (was `Rust CI`) | Renamed | The whole project's pull request and `main` CI: Rust, Apple, Android, Windows, Python scripts, and the documentation set |
| `ci.yml` `changes` | `Select CI jobs` | Kept | `scripts/select_ci_jobs.py select` |
| `ci.yml` `msrv` | `MSRV` | Kept | `cargo test` on the minimum supported Rust version |
| `ci.yml` `test` | `Rust, Python, docs, and bindings` (was `Tests`) | Renamed | Rust tests, rustdoc, `scripts/test_*.py`, the release documentation set build and check, binding generation, and the Swift package bindings match |
| `ci.yml` `licenses` | `Dependency licenses` | Kept | `cargo deny check licenses` and the license notices generation |
| `ci.yml` `apple_adapters` | `Apple package and adapters validation (Xcode …, iOS …)` (was `Apple adapters validation (…)`) | Renamed | Adapter type-checks, the zip normalizer tests, XCFramework packaging with the macOS and iOS authorization flows, the package-consumer check, the Swift package build, tests, and iOS simulator build, and — on the Xcode 27 lane — the iOS simulator unit tests with coverage (#473) |
| `ci.yml` `apple_validation` | `Apple validation` (was `Apple adapters validation`) | Renamed | Only checks that every `apple_adapters` configuration passed or was skipped as intended; the old name was the same as the matrix jobs' |
| `ci.yml` `spm_manifest` | `Swift package manifest is consistent` | Kept | `scripts/check-spm-manifest.sh` |
| `ci.yml` `windows_core` | `Windows package validation` (was `Windows core target validation`) | Renamed | Windows-only Rust tests, the Windows package build, the .NET wrapper tests with coverage, the C++ and .NET consumers, and the Authenticode check self-test. Its package directory and artifact are `windows-package` (was `windows-audit-package`; no audit is involved) |
| `ci.yml` `windows_client` | `Windows 11 client consumers (x64 emulation)` | Kept | The C++ and .NET consumers against `windows-package` on a Windows 11 Arm64 runner |
| `ci.yml` `android_adapters` | `Android package and adapters validation` (was `Android adapters validation`) | Renamed | Unit tests, emulator tests on API 28 and API 35, the release AAR content checks, the Android sample build against the release AAR, and the local Maven publication bundle check |
| `ci.yml` `macos_sample_flow` | `macOS sample authorization flow` | Added ([#338](https://github.com/ProjectFlora/NativeOIDC/issues/338)) | Builds `samples/macos` and runs `scripts/check-macos-sample-flow.sh`: the sample's `--run-flow` self-test (success and cancellation flows) against the local mock provider, headless |
| `ci.yml` `lint` | `Formatting and Clippy` | Kept | `cargo fmt --check` and `cargo clippy` |
| `ci.yml` `coverage` | `Coverage` | Kept | `cargo llvm-cov`, its summary, the Codecov upload, and the changed-line table in the job summary ([#413](https://github.com/ProjectFlora/NativeOIDC/issues/413), [#414](https://github.com/ProjectFlora/NativeOIDC/issues/414), [#455](https://github.com/ProjectFlora/NativeOIDC/issues/455); [coverage-report.md](coverage-report.md)) |
| `ci.yml` `ci_result` | `CI result` | Kept | `scripts/select_ci_jobs.py verify` over every job |
| `ci.yml` `report` | `PR report` | Kept | Posts the run's check table to the pull request, and links the Codecov pull request report and the raw LCOV artifact when the coverage job succeeded ([#413](https://github.com/ProjectFlora/NativeOIDC/issues/413), [#455](https://github.com/ProjectFlora/NativeOIDC/issues/455)) |
| `release.yml` | `Release` | Kept | Release candidate validation and publication |
| `release.yml` `validate_version` | `Validate release version` | Kept | The version checks, and finds the previous release for the notes (a step named for it) |
| `release.yml` `keyserver` | `Check signing key at key server` | Kept | `scripts/check-gpg-keyserver.sh` |
| `release.yml` `apple` | `Build Apple release package and run its tests` (was `Build Apple release package`) | Renamed | Also runs the adapter type-checks and the macOS and iOS authorization flows |
| `release.yml` `android` | `Build Android release package and run its tests` (was `Build Android release package`) | Renamed | Also runs the unit tests, the emulator callback tests, the AAR checks, and the local bundle check |
| `release.yml` `release_docs` | `Build and validate the release documentation set` (was `Build release documentation set`) | Renamed | Builds the set and validates it with `scripts/check-release-docs.py` |
| `release.yml` `windows` | `Build Windows release package and run its tests` (was `Build Windows desktop package`) | Renamed | Also runs the MSVC `cargo test`; named like the other two package jobs |
| `release.yml` `apple_minimum_ios` | `Validate Apple release package on the iOS 18 minimum` | Added ([#360](https://github.com/ProjectFlora/NativeOIDC/issues/360)) | On `macos-26` with Xcode 26.6: `scripts/check-ios-authorization-flow.sh` and `scripts/check-apple-release-consumer.sh` on the archive the `apple` job built; `publish` needs it |
| `release.yml` `apple_consumer` | `Validate Apple release consumer` | Kept | `scripts/check-apple-release-consumer.sh` on the built archive |
| `release.yml` `android_consumer` | `Validate Android release consumer` | Kept | `scripts/check-android-release-consumer.sh` on an emulator |
| `release.yml` `windows_consumer` | `Validate Windows release consumers` | Kept | `scripts/check-windows-release-consumer.ps1` |
| `release.yml` `windows_arm64` | `Build Windows ARM64 release package and run its tests` | Added ([#434](https://github.com/ProjectFlora/NativeOIDC/issues/434)) | On `windows-11-arm`: build and test `aarch64-pc-windows-msvc` behind the Issue #68 trial lane's host and toolchain guard, `scripts/package-windows.ps1 -Architecture arm64`, and the packaged DLL's PE-machine check with its hashes in the step summary; the `release-windows-arm64` artifact |
| `release.yml` `windows_arm64_consumer` | `Validate Windows ARM64 release consumers` | Added ([#434](https://github.com/ProjectFlora/NativeOIDC/issues/434)) | `scripts/check-windows-release-consumer.ps1 -Architecture arm64` natively on `windows-11-arm`, then every built consumer executable's PE machine recorded (all must be ARM64) |
| `release.yml` `nuget_package` | `Build the NuGet package and validate its x64 consumer` | Added ([#469](https://github.com/ProjectFlora/NativeOIDC/issues/469)) | `scripts/package-nuget.ps1` builds `NativeOIDC.X.Y.Z.nupkg` from the run's two Windows ZIP artifacts (DLL PE machines and version resources against the release version, the ZIPs' notice and wrapper-source bytes, the packed entries and bytes, the nuspec identity) and runs the x64 consumer against it; the `release-nuget` artifact; `publish` needs it |
| `release.yml` `nuget_arm64_consumer` | `Validate the NuGet package ARM64 consumer` | Added ([#469](https://github.com/ProjectFlora/NativeOIDC/issues/469)) | `scripts/check-nuget-consumer.ps1 -Architecture arm64` natively on `windows-11-arm` against the downloaded `release-nuget` artifact; the check records the native DLL's and the consumer executable's PE machines in the step summary; `publish` needs it |
| `release.yml` `spm_manifest` | `Prepare and validate release Package.swift` | Kept | `scripts/update-package-swift.py`, then the manifest and package checks |
| `release.yml` `publish` | `Publish GitHub Release` | Kept | The release commit, tag, checksums, and GitHub Release; `publish` needs the NuGet package validation jobs (#469) |
| `release.yml` `publish_maven` | `Publish Android library to Maven Central` | Kept | `scripts/android_maven_central_release.py` and the signed bundle upload |
| `release.yml` `publish_nuget` | `Publish the .NET wrapper to NuGet` | Added ([#469](https://github.com/ProjectFlora/NativeOIDC/issues/469)) | Pushes the run's `release-nuget` artifact to nuget.org through Trusted Publishing (`NuGet/login`, `id-token: write`, the `nuget` environment's required reviewer, `--skip-duplicate`); only on publish runs ([releasing.md](releasing.md#publishing-to-nuget)) |
| `release.yml` `dry_run_maven` | `Dry-run the Maven Central publication` | Kept | The same bundle and state checks, without uploading |
| `release-consumer.yml` | `Published release consumer validation` | Kept | Consumers of a published release |
| `release-consumer.yml` `apple`, `spm`, `legacy_spm`, `android`, `android_maven`, `windows`, `docs` | `Validate published Apple consumer`, `Validate published SPM consumer`, `Validate SPM consumer on the former repository URL`, `Validate published Android consumer`, `Validate published Android consumer (Maven Central)`, `Validate published Windows consumers`, `Validate published documentation set` | Kept | Each validates the published artifact it names |
| `release-consumer.yml` `windows_arm64` | `Validate published Windows ARM64 consumers` | Added ([#434](https://github.com/ProjectFlora/NativeOIDC/issues/434)) | Mirrors the `windows` job: tag fixtures, the PowerShell `SHA256SUMS` rule, `scripts/check-windows-release-consumer.ps1 -Architecture arm64` on `windows-11-arm`; decides applicability from the tag's own `release.yml`: a release built by a workflow with the `windows_arm64` job must have the asset, and releases that predate the job skip |
| `release-consumer.yml` `nuget`, `nuget_arm64` | `Validate the published NuGet package (x64)`, `Validate the published NuGet package (ARM64)` | Added ([#469](https://github.com/ProjectFlora/NativeOIDC/issues/469)) | `scripts/check-nuget-consumer.ps1` restores `NativeOIDC` at the input version from nuget.org (a restore failure fails the job) and runs the consumer natively on its architecture; decides applicability from the tag's own `release.yml` like `windows_arm64`: a tag whose workflow carries `publish_nuget` must have the package, earlier tags skip |
| `dependency-audit.yml` | `Dependency audit` | Kept | The weekly and on-change RustSec check |
| `dependency-audit.yml` `advisories` | `Security advisories` | Kept | `cargo deny check advisories` |

### Steps

Every named step, with what it runs. A step is renamed when its name left
out part of what it runs; every other step was kept.

| Workflow / job | Step | Decision | What it runs |
|---|---|---|---|
| `ci.yml` `test` | `Test Python scripts` | Kept | `unittest discover` over every `scripts/test_*.py` module |
| `ci.yml` `test` | `Action pinning` | Added ([#336](https://github.com/ProjectFlora/NativeOIDC/issues/336)) | `check-action-pinning.sh` |
| `ci.yml` `test` | `Build and validate the release documentation set` | Kept | `build-release-docs.py`, then `check-release-docs.py` on the built set |
| `ci.yml` `test` | `Generate native bindings` | Kept | `generate-bindings.sh` |
| `ci.yml` `test` | `Swift package bindings match` | Kept | `check-spm-bindings.sh` |
| `ci.yml` `apple_adapters` | `Verify the selected Xcode major` | Kept | Fails unless `xcodebuild -version` reports the lane's Xcode major |
| `ci.yml` `apple_adapters` | `Install the iOS 18 simulator runtime` | Kept | `install-ios-simulator-runtime.sh 18.6` |
| `ci.yml` `apple_adapters` | `Test the zip normalizer against real ditto` | Kept | The `RealDittoTestCase` cases of `test_normalize_zip.py` |
| `ci.yml` `apple_adapters` | `Check the packaging output guard` | Kept | Requires `package-apple-xcframework.sh` to refuse an existing output directory |
| `ci.yml` `apple_adapters` | `Remove cached XCFramework package output` | Kept | `rm -rf target/apple/release-package` |
| `ci.yml` `apple_adapters` | `Package Apple XCFramework and run its macOS and iOS flow checks` (was `Package Apple XCFramework`) | Renamed | `package-apple-xcframework.sh`, which also runs the macOS static-link authorization-flow smoke and the iOS simulator authorization flow |
| `ci.yml` `apple_adapters` | `Validate current Apple package consumer` | Kept | `check-apple-release-consumer.sh` on the built archive |
| `ci.yml` `apple_adapters` | `Validate Swift package (host build, tests, iOS simulator)` | Kept | `check-spm-package.sh` on the built archive; on the Xcode 27 lane it additionally runs the iOS simulator unit tests with coverage (#473) |
| `ci.yml` `apple_validation` | `Require all matrix configurations to pass, or an intended skip` | Kept | `select_ci_jobs.py verify` over the matrix results |
| `ci.yml` `windows_core` | `Build current Windows package and validate external consumers` | Kept | `package-windows.ps1`, then `check-windows-release-consumer.ps1` |
| `ci.yml` `windows_core` | `Test the keyring-core state store prototype (Issue #493)` | Added ([#493](https://github.com/ProjectFlora/NativeOIDC/issues/493)) | Blocking `cargo test --locked --manifest-path prototypes/keyring-state-store/Cargo.toml` over the standalone prototype crate (not a workspace member); the only place the Credential Manager, DPAPI, and size-limit tests run |
| `ci.yml` `windows_core` | `Self-test the Authenticode signature check` | Kept | Requires `check-authenticode-signature.ps1` and the consumer check's `-RequireAuthenticodeSignature` to reject the unsigned DLL, and to accept a signed system file |
| `ci.yml` `windows_core` | `Pack the .NET wrapper (NuGet packaging metadata smoke)` | Added ([#469](https://github.com/ProjectFlora/NativeOIDC/issues/469)) | `dotnet pack` of `NativeOidcWindows.csproj` at the crate version into a temp directory, listing the entries and requiring `lib/netstandard2.1/NativeOidcWindows.dll`: a packaging-metadata regression fails on every pull request that touches Windows. The two-architecture package is validated by the release candidate run's `nuget_package` and `nuget_arm64_consumer` jobs; PR CI builds no ARM64 library |
| `ci.yml` `windows_core` | `Trial Windows Rust coverage (cargo-llvm-cov)` | Added ([#431](https://github.com/ProjectFlora/NativeOIDC/issues/431)) | Non-blocking: the `llvm-tools-preview` and `cargo-llvm-cov` install steps and the `windows-lcov-coverage` artifact upload (`if-no-files-found: warn`) all carry `continue-on-error`, and the trial and the upload run only when the preceding trial steps' `outcome` is `success`; `cargo llvm-cov --lib --target x86_64-pc-windows-msvc --lcov` over the job's lib test execution |
| `ci.yml` `windows_core` | `Run .NET wrapper tests with coverage` | Added ([#432](https://github.com/ProjectFlora/NativeOIDC/issues/432)) | Blocking `dotnet test` of `NativeOidcWindows.Tests` with the coverlet LCOV collector (`--collect:"XPlat Code Coverage;Format=lcov"`); the debug DLL directory goes on PATH for the DLL-gated tests, `NATIVE_OIDC_REQUIRE_NATIVE_TESTS=1` turns a failed DLL load into a test failure instead of a skip, and the run's `coverage.info` is staged as `dotnet-lcov.info` at the repository root, like the trial's `windows-lcov.info` ([coverage-report.md](coverage-report.md)) |
| `ci.yml` `windows_core` | `Upload the .NET wrapper LCOV` | Added ([#432](https://github.com/ProjectFlora/NativeOIDC/issues/432)) | The `windows-dotnet-lcov-coverage` artifact, `if-no-files-found: error`: the artifact must come from the real test run, never be assumed |
| `ci.yml` `windows_core` | `Upload .NET wrapper LCOV to Codecov` | Added ([#432](https://github.com/ProjectFlora/NativeOIDC/issues/432)) | Non-blocking upload with the `dotnet` flag, filling the `dotnet_wrapper` component ([coverage-report.md](coverage-report.md)) |
| `ci.yml` `windows_client` | `Record and verify client host` | Kept | Fails unless the runner is Windows 11 client; records the OS in the summary |
| `ci.yml` `windows_client` | `Execute x64 C++ and .NET consumers on Windows 11` | Kept | `check-windows-release-consumer.ps1` on the downloaded package |
| `ci.yml` `android_adapters` | `Generate Kotlin unit-test coverage report` | Added ([#433](https://github.com/ProjectFlora/NativeOIDC/issues/433)) | Blocking `koverXmlReportDebug`: the Kover plugin in `native/android/build.gradle.kts` instruments the unit-test run itself; this task renders its JaCoCo XML report from the collected data (the test task is up to date by then) |
| `ci.yml` `android_adapters` | `Upload the Kotlin unit-test coverage report` | Added ([#433](https://github.com/ProjectFlora/NativeOIDC/issues/433)) | The `android-kotlin-coverage` artifact, `if-no-files-found: error`: the artifact must come from the real test run, never be assumed ([coverage-report.md](coverage-report.md#kotlin-adapter-coverage)) |
| `ci.yml` `android_adapters` | `Upload Kotlin coverage to Codecov` | Added ([#433](https://github.com/ProjectFlora/NativeOIDC/issues/433)) | Non-blocking upload with the `kotlin` flag, filling the `android_adapter` component; Codecov parses the JaCoCo XML natively, so no format conversion runs ([coverage-report.md](coverage-report.md#kotlin-adapter-coverage)) |
| `ci.yml` `android_adapters`, `release.yml` `android`, `android_consumer`, `release-consumer.yml` `android`, `android_maven` | `Enable Android emulator hardware acceleration` | Kept | `chmod a+rw /dev/kvm` |
| `ci.yml` `android_adapters` | `Run Android callback and release consumer tests on an emulator (API 28)`, `Run Android callback and release consumer tests on an emulator (API 35)` (were `Run Android callback tests on an emulator (…)`) | Renamed | `connectedDebugAndroidTest` (through `createDebugAndroidTestCoverageReport -PandroidTestCoverage` since [#471](https://github.com/ProjectFlora/NativeOIDC/issues/471), which also writes the run's JaCoCo XML report and copies it per API level), then `check-android-release-consumer.sh` on the release AAR, on that API level |
| `ci.yml` `android_adapters` | `Upload the Kotlin emulator-test coverage reports` | Added ([#471](https://github.com/ProjectFlora/NativeOIDC/issues/471)) | The `android-kotlin-emulator-coverage` artifact, `if-no-files-found: warn`: a lane whose tests failed has no report ([coverage-report.md](coverage-report.md#emulator-tests)) |
| `ci.yml` `android_adapters` | `Upload Kotlin emulator-test coverage to Codecov` | Added ([#471](https://github.com/ProjectFlora/NativeOIDC/issues/471)) | Non-blocking upload of the emulator reports with the `kotlin` flag, merged with the unit-test report in the `android_adapter` component; skipped when no report exists ([coverage-report.md](coverage-report.md#emulator-tests)) |
| `ci.yml` `android_adapters` | `Verify Android native libraries in AAR` | Kept | Requires both ABI libraries in the release AAR |
| `ci.yml` `android_adapters` | `Generate a throwaway signing key` | Kept | A temporary GnuPG key for the bundle signatures |
| `ci.yml` `android_adapters`, `release.yml` `android` | `Verify the local Maven publication bundle` (was `Verify Maven Central publication contents`) | Renamed | `check-android-maven-bundle.sh`; it checks a locally staged bundle and does not look at Maven Central |
| `ci.yml` `android_adapters` | `Show the signed Central bundle` | Kept | Lists the bundle that would be uploaded to Central in the summary |
| `ci.yml` `macos_sample_flow` | `Build the sample and run its authorization flow` | Added ([#338](https://github.com/ProjectFlora/NativeOIDC/issues/338)) | `scripts/check-macos-sample-flow.sh` |
| `ci.yml` `coverage` | `Generate LCOV report` | Kept | `cargo llvm-cov --lcov` |
| `ci.yml` `coverage` | `Report coverage summary` | Kept | `cargo llvm-cov report`, written to the summary and the job outputs |
| `ci.yml` `coverage` | `Changed-line coverage` | Renamed (was `Changed-line coverage (trial)`, [#455](https://github.com/ProjectFlora/NativeOIDC/issues/455)) | `scripts/diff_coverage.py` over the job's LCOV and the pull request diff; the table goes to the job summary only, as the fallback for fork pull requests and Codecov outages ([#414](https://github.com/ProjectFlora/NativeOIDC/issues/414), [coverage-report.md](coverage-report.md)) |
| `ci.yml` `ci_result` | `Require every selected job to pass` | Kept | `select_ci_jobs.py verify` over every job |
| `release.yml` `validate_version` | `Match SemVer release version to Cargo package version` | Kept | The version format and `Cargo.toml` match; for publishing, the `main` and tag checks |
| `release.yml` `validate_version` | `Find the previous release for the release notes` | Kept | Picks the highest published release below the version |
| `release.yml` `keyserver` | `Check signing key resolves at keys.openpgp.org` | Kept | `check-gpg-keyserver.sh` |
| `release.yml` `apple`, `apple_minimum_ios`, `apple_consumer`, `spm_manifest`; `release-consumer.yml` `apple`, `spm`, `legacy_spm` | `Record toolchain versions` | Kept | Writes the Rust, Xcode, or Swift versions to the summary |
| `release.yml` `apple_minimum_ios` (was `apple`) | `Install iOS 18 simulator runtime` | Moved ([#360](https://github.com/ProjectFlora/NativeOIDC/issues/360)) | `install-ios-simulator-runtime.sh 18.6` |
| `release.yml` `apple_minimum_ios` | `Run the iOS authorization flow on the release archive` | Added ([#360](https://github.com/ProjectFlora/NativeOIDC/issues/360)) | `check-ios-authorization-flow.sh` with the archive argument |
| `release.yml` `apple_minimum_ios` | `Validate the Apple release consumer with Xcode 26` | Added ([#360](https://github.com/ProjectFlora/NativeOIDC/issues/360)) | `check-apple-release-consumer.sh` on the archive |
| `release.yml` `apple` | `Remove cached XCFramework package output` | Kept | `rm -rf target/apple/release-package` |
| `release.yml` `android` | `Run Android callback tests on an emulator` | Kept | `connectedDebugAndroidTest` on API 28 |
| `release.yml` `android` | `Verify and stage Android AAR` | Kept | Requires both ABI libraries, then copies the AAR to `dist/` |
| `release.yml` `release_docs` | `Build and validate the documentation set` | Kept | `build-release-docs.py`, then `check-release-docs.py` |
| `release.yml` `windows` | `Build and package Windows library` | Kept | `package-windows.ps1` |
| `release.yml` `windows_arm64` | `Add the ARM64 target and record host and toolchain` | Added ([#434](https://github.com/ProjectFlora/NativeOIDC/issues/434)) | `rustup target add aarch64-pc-windows-msvc`, the Issue #68 trial lane's Windows 11 client, ARM64 host, and MSVC ARM64 toolset checks, and the recorded host/toolchain versions in the step summary |
| `release.yml` `windows_arm64` | `Build and package the Windows ARM64 library` | Added ([#434](https://github.com/ProjectFlora/NativeOIDC/issues/434)) | `package-windows.ps1 -Architecture arm64` |
| `release.yml` `windows_arm64` | `Verify the packaged DLL is ARM64 and record its hashes` | Added ([#434](https://github.com/ProjectFlora/NativeOIDC/issues/434)) | The DLL's PE machine must be 0xAA64; the DLL's and the ZIP's SHA-256 go into the step summary (the trial lane's package evidence) |
| `release.yml` `windows_arm64_consumer` | `Run the native ARM64 C++ and .NET consumers` | Added ([#434](https://github.com/ProjectFlora/NativeOIDC/issues/434)) | `check-windows-release-consumer.ps1 -Architecture arm64 -KeepWorkDir` |
| `release.yml` `windows_arm64_consumer` | `Record the consumer executable architectures` | Added ([#434](https://github.com/ProjectFlora/NativeOIDC/issues/434)) | Every built consumer executable's PE machine must be 0xAA64; recorded in the step summary (the trial lane's consumer evidence) |
| `release.yml` `android_consumer`; `release-consumer.yml` `android` | `Run Android release consumer on an emulator` | Kept | `check-android-release-consumer.sh` on the release AAR |
| `release.yml` `spm_manifest` | `Point Package.swift at the release archive` | Kept | `update-package-swift.py` with the archive checksum |
| `release.yml` `publish` | `Create release commit and tag` | Kept | Commits `Package.swift`, tags it, and pushes the tag |
| `release.yml` `publish` | `Generate checksums and publish assets` | Kept | `SHA256SUMS`, then `gh release create` with every asset |
| `release.yml` `publish_maven` | `Download and check the GitHub Release AAR` | Kept | `download-release-asset.sh` with the AAR |
| `release.yml` `publish_maven` | `Classify the Maven Central state` | Kept | `android_maven_central_release.py decide` |
| `release.yml` `publish_maven`, `dry_run_maven` | `Build and check the signed Central bundle` | Kept | `check-android-maven-bundle.sh` with the release signing key; the bundle is for the Central Portal |
| `release.yml` `publish_maven` | `Upload to Maven Central` | Kept | `android_maven_central_release.py upload` |
| `release.yml` `dry_run_maven` | `Select the AAR to adopt` | Kept | The GitHub Release AAR when the release exists, otherwise this run's candidate AAR |
| `release.yml` `dry_run_maven` | `Classify the Maven Central state (read-only)` | Kept | `android_maven_central_release.py decide --read-only` |
| `release.yml` `dry_run_maven` | `Check the Central Portal credentials (read-only)` | Kept | `android_maven_central_release.py probe --read-only` |
| `release-consumer.yml` `apple`, `android` | `Download and verify Apple release archive`, `Download and verify Android release archive` | Kept | `download-release-asset.sh` |
| `release-consumer.yml` `windows` | `Download and verify Windows release archive` | Kept | `gh release download`, then the `download-release-asset.sh` rule in PowerShell (the release tag checkout may predate the script) |
| `release-consumer.yml` `windows_arm64` | `Decide ARM64 applicability from the release tag` | Added ([#434](https://github.com/ProjectFlora/NativeOIDC/issues/434)) | `gh release view` plus the tag's own `release.yml` (fetched raw): a tag whose workflow carries the `windows_arm64` job is expected to ship the ARM64 asset and fails without it; tags without the job predate #434 and skip the job, as the `docs` job skips releases without the documentation set |
| `release-consumer.yml` `windows_arm64` | `Download and verify Windows ARM64 release archive` | Added ([#434](https://github.com/ProjectFlora/NativeOIDC/issues/434)) | `gh release download`, then the `download-release-asset.sh` rule in PowerShell, as the `windows` job |
| `release-consumer.yml` `apple` | `Validate the published Apple consumer package` | Kept | `check-apple-release-consumer.sh` |
| `release-consumer.yml` `spm`, `legacy_spm` | `Create the SPM consumer package` | Kept | Writes a consumer package that depends on the published release |
| `release-consumer.yml` `spm` | `Resolve the published release tag and build for macOS` | Kept | `swift build`, which resolves the tag |
| `release-consumer.yml` `legacy_spm` | `Resolve the former-URL release tag and build for macOS` | Kept | `swift build` against the former repository URL |
| `release-consumer.yml` `spm`, `legacy_spm` | `Run the consumer smoke` | Kept | `swift run Consumer` |
| `release-consumer.yml` `spm`, `legacy_spm` | `Build for the iOS simulator` | Kept | `xcodebuild` for the iOS simulator |
| `release-consumer.yml` `android_maven` | `Fail fast if the version was never published to Maven Central` | Kept | `check-android-maven-publication-status.sh` |
| `release-consumer.yml` `android_maven` | `Run Android release consumer (Maven Central) on an emulator` | Kept | `verify-android-maven-consumer.sh` |
| `release-consumer.yml` `windows` | `Validate the published Windows consumer package` | Kept | `check-windows-release-consumer.ps1` |
| `release-consumer.yml` `windows_arm64` | `Validate the published Windows ARM64 consumer package` | Added ([#434](https://github.com/ProjectFlora/NativeOIDC/issues/434)) | `check-windows-release-consumer.ps1 -Architecture arm64` |
| `release-consumer.yml` `docs` | `Find the commit the release was built from` | Kept | Resolves the release's build commit, or skips releases that predate the set |
| `release-consumer.yml` `docs` | `Download and verify the documentation set` | Kept | `download-release-asset.sh` from a sparse checkout of the workflow revision (the build commit may predate the script) |
| `release-consumer.yml` `docs` | `Validate the published documentation set` | Kept | `check-release-docs.py` against the build commit |

Comments in `dependency-audit.yml` that still say "Rust CI" are left to
[#249](https://github.com/ProjectFlora/NativeOIDC/issues/249), which
reworks that workflow.

### Scripts that workflows run

Only `check-android-maven-publication.sh` was renamed, to
`check-android-maven-bundle.sh`: its name and that of
`check-android-maven-publication-status.sh` did not tell them apart. Every
other script was kept.

| Script | What it runs |
|---|---|
| `android_maven_central_release.py` | The resumable Maven Central upload and state classification for `publish_maven` |
| `apple-phase-timing.sh` | Phase timing helpers that the Apple packaging scripts source |
| `build-release-docs.py` | Builds the release documentation set |
| `check-action-pinning.sh` | Checks that every `uses:` reference in the workflows and composite actions is a full commit SHA pin or a self-repo reference |
| `check-android-maven-bundle.sh` (was `check-android-maven-publication.sh`) | Publishes to a throwaway local repository and checks the bundle files Central requires; does not contact Central |
| `check-android-maven-consumer.sh` | Runs the Android consumer fixture against a Maven version |
| `check-android-maven-publication-status.sh` | Checks whether a version is published on Maven Central |
| `check-android-release-consumer.sh` | Checks an AAR's contents and runs the consumer fixture against it |
| `check-apple-adapters.sh` | Type-checks the Swift adapters and their tests |
| `check-apple-release-consumer.sh` | Validates an Apple release archive's consumer |
| `check-apple-static-link-smoke.sh` | Links and runs the macOS flow smoke against the staged static library |
| `check-authenticode-signature.ps1` | Checks a PE file's Authenticode signature |
| `check-gpg-keyserver.sh` | Checks that the signing key resolves at the key server |
| `check-macos-sample-flow.sh` | Builds the macOS sample and runs its `--run-flow` authorization flow self-test against the local mock provider |
| `check-nuget-consumer.ps1` | Restores a NativeOIDC NuGet package from a feed, builds the consumer for one architecture, checks the output's assets and PE machines, and runs the consumer against the mock provider |
| `check-ios-authorization-flow.sh` | Runs the iOS authorization flow on a simulator |
| `check-release-docs.py` | Validates a built documentation set |
| `check-spm-bindings.sh` | Requires the checked-in Swift bindings to match a fresh generation |
| `check-spm-manifest.sh` | Checks that `Package.swift` matches the release state |
| `check-spm-package.sh` | Builds and tests the Swift package against a local archive |
| `check-windows-release-consumer.ps1` | Builds and runs the C++ and .NET consumers against a Windows package |
| `download-release-asset.sh` | Downloads a GitHub Release asset and checks it against exactly one exactly matching `SHA256SUMS` line |
| `generate-bindings.sh` | Generates the UniFFI bindings |
| `generate-third-party-licenses.sh` | Writes the license notices |
| `install-ios-simulator-runtime.sh` | Installs an iOS simulator runtime and device |
| `ios-mock-oauth-provider.py` | The mock OAuth provider for the iOS flow |
| `normalize_xcframework_plist.py` | Canonicalizes the XCFramework `Info.plist` |
| `normalize_zip.py` | Normalizes the Apple archive for deterministic packaging |
| `package-apple-xcframework.sh` | Builds, verifies, and archives the Apple release package |
| `package-nuget.ps1` | Builds and validates the NativeOIDC NuGet package from the two Windows release ZIPs |
| `package-windows.ps1` | Builds and packages the Windows library |
| `select_ci_jobs.py` | Selects the CI jobs and verifies their results |
| `select_ios_simulator.py` | Selects an iPhone simulator for an iOS version |
| `update-package-swift.py` | Points `Package.swift` at a release archive |
| `verify-android-maven-consumer.sh` | Verifies the published Maven Central library the way a consumer would |
| `check_lcov_executed.py` | Checks that an LCOV report has an executed-line record for each required file, and copies the report through when satisfied (#473) |

The `test` job's `Test Python scripts` step runs every `scripts/test_*.py`
module with `unittest discover`. The Apple matrix job's `Test the zip
normalizer against real ditto` step also runs
`test_normalize_zip.py`, limited to its `RealDittoTestCase`: those cases
need macOS `ditto`, so the Linux run skips them. The module names follow the script they test, so they were
kept; `test_check_android_maven_publication_status.py` tests
`check-android-maven-publication-status.sh`, which keeps its name.

| Test module | What it tests |
|---|---|
| `test_android_maven_central_release.py` | `android_maven_central_release.py` |
| `test_apple_phase_timing.py` | The `apple-phase-timing.sh` helpers |
| `test_build_release_docs.py` | `build-release-docs.py` |
| `test_check_android_maven_publication_status.py` | `check-android-maven-publication-status.sh` |
| `test_check_action_pinning.py` | `check-action-pinning.sh` |
| `test_check_gpg_keyserver.py` | `check-gpg-keyserver.sh` |
| `test_ci_runner_retry.py` | The retry decision of `ci_runner_retry.py` (see `docs/ci-simulator-performance.md`, "Runner allocation") |
| `test_check_release_docs.py` | `check-release-docs.py` |
| `test_normalize_xcframework_plist.py` | `normalize_xcframework_plist.py` |
| `test_normalize_zip.py` | `normalize_zip.py`; its real-`ditto` cases run in the Apple matrix job |
| `test_real_browser_mock_provider.py` | `real_browser_mock_provider.py`, the manual real-browser checks' mock provider (no workflow runs the provider itself) |
| `test_select_ci_jobs.py` | The rules and the `verify` checks of `select_ci_jobs.py` |
| `test_select_ios_simulator.py` | `select_ios_simulator.py` |
| `test_verify_android_maven_consumer.py` | `verify-android-maven-consumer.sh` |

### Required checks

`main` requires the checks `MSRV`, `Rust, Python, docs, and bindings`,
`Apple validation`, `Android package and adapters validation`,
`Windows package validation`, `Formatting and Clippy`, and `Coverage`.
`macOS sample authorization flow` is not among them: its failure does not
block a merge (Issue #338). When a required job is renamed, the maintainer
replaces its old name with the new
one in the branch protection before the rename merges: a job that no longer
reports the old name would leave it pending forever and block every pull
request.
