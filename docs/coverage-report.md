# Coverage reports

Codecov is the standard coverage report for pull requests (#455): its PR
comment, the `codecov/patch` and `codecov/project` checks, the component
views, and the per-file browsing. The CI `Coverage` job measures Rust code
coverage and uploads its LCOV; the `apple_adapters` job does the same for the
Swift adapter coverage, the `windows_core` job for the .NET wrapper (#432),
and the `android_adapters` job for the Kotlin adapter (#433). Each run also
keeps local views of the same test execution — per-file and changed-line
tables in the job summary, and the raw LCOV artifact — as fallbacks for fork
pull requests and Codecov outages. This page explains how to find and read
them, what they cover, and how long they are kept.

The workflow and job structure these reports run in are described in
[CI job selection](ci-job-selection.md), and the tool versions in
[CI toolchains](ci-toolchains.md).

## What runs and what it produces

One instrumented test execution
(`cargo llvm-cov --workspace --all-targets --all-features` on `ubuntu-latest`)
produces, from the same run:

| Output | Where | What it is |
| --- | --- | --- |
| Codecov upload (`rust` flag) | Codecov, on pull requests and pushes to `main` | The raw LCOV: the PR comment, the `codecov/patch` and `codecov/project` checks, the components, and the file views ([#448](https://github.com/ProjectFlora/NativeOIDC/issues/448), [#451](https://github.com/ProjectFlora/NativeOIDC/issues/451)); see [Codecov components](#codecov-components) |
| Job summary | the `Coverage` job page of the run | A Markdown table: per-file region, function, line, and branch coverage, with the totals row; on pull requests, the changed-line table of the same run (#414) |
| `lcov-coverage` artifact | the run's artifacts | The raw LCOV file (`lcov.info`), for tools that consume it and to debug Codecov path mapping |

The artifact is kept for **14 days**, like the other CI artifacts. A run that
skipped or failed coverage produces none of them, and the PR report comment
adds no coverage link. The `apple_adapters` job adds a Swift adapter report
of its own: see [Swift adapter coverage](#swift-adapter-coverage).

## The PR view: Codecov

On a pull request whose coverage upload landed, Codecov posts a comment with
the diff coverage against the `main` baseline, and the `codecov/patch` and
`codecov/project` checks report the status. The Codecov pull request page —
linked from the PR report comment — shows the per-file and component views
and the history. Coverage stays informational: no Codecov status is a required
check, and an upload that does not land (a fork pull request,
[below](#finding-the-report-from-a-fork-pull-request); a Codecov outage) adds
nothing to the pull request — the job summary tables are the fallback.

## Finding the report from a fork pull request

The Codecov upload of a fork pull request attempts a tokenless upload under
the org's policy and may be rejected, so the Codecov comment and checks may
not appear. Follow the run itself: open the pull request's **Checks** tab,
open the `Coverage` job, and read the job summary — the per-file and
changed-line tables are always there — or download the `lcov-coverage`
artifact from its page.

## What the numbers cover

The Rust report is **measured on Linux, by the `Coverage` job alone**:

- The shared Rust core (`src/` outside `src/windows/`), its integration
  tests, and the examples, as executed by the workspace test run.
- The Windows Rust module (`src/windows/**`) is also compiled for tests
  (`#[cfg(any(windows, test))]` in `src/lib.rs`), so its shared layers
  (`data.rs`, `loopback.rs`, `ops.rs`, and `session.rs`) appear in the report
  with their Linux test runs. The C ABI layer (`abi.rs` and `store_abi.rs`) is
  compiled only for Windows; the Windows jobs test it, and a non-blocking `cargo-llvm-cov` trial in the
  `windows_core` job instruments that lib test execution into a raw LCOV
  artifact of its own — see [Windows Rust coverage trial](#windows-rust-coverage-trial)
  below — but it is not part of the `Coverage` job's report.
- The Swift adapter code is instrumented on the Apple validation lanes, in
  its own report: see [Swift adapter coverage](#swift-adapter-coverage)
  below.
- The .NET wrapper code is instrumented on the Windows package-validation
  lane, in its own report: see [.NET wrapper coverage](#net-wrapper-coverage)
  below. coverlet measures the managed wrapper only, never the Rust DLL
  behind its P/Invoke calls.
- The Kotlin adapter code is instrumented on the Android job's unit-test
  run and on its API 28 and API 35 emulator-test runs, in reports of its
  own: see [Kotlin adapter coverage](#kotlin-adapter-coverage) below.
- The C++ and C# adapter code is a separate surface with its own tests and
  is not instrumented; see the [API coverage matrix](api-coverage.md) for
  what verifies it.

A percentage is execution data from one CI run on one platform, not a
compatibility or quality guarantee; consult the
[coverage matrix](api-coverage.md) and the [support matrix](support-matrix.md)
for what each check does and does not verify.

## Swift adapter coverage

The `apple_adapters` job runs the Swift package test suite on both Apple
matrix lanes. The Xcode 27 lane instruments its macOS test run with coverage
(`swift test --enable-code-coverage` inside
`scripts/check-spm-package.sh`, requested with the `SWIFT_COVERAGE_LCOV_OUT`
environment variable) and exports a raw LCOV file with
`xcrun llvm-cov export` (#430). Since #473 the same lane also runs the
package's unit tests on a booted iOS simulator with coverage
(`xcodebuild test -enableCodeCoverage YES`, requested with
`SWIFT_IOS_TEST_LCOV_OUT`), and exports the run's `Build/ProfileData`
coverage profile against the simulator test bundle with
`xcrun llvm-cov export` to a second LCOV file — the xcresult's own coverage
report drops the package's library files when the package is tested
directly. That run is what measures the iOS-only adapter
(`IOSAuthorizationAdapter.swift`), which the macOS run cannot compile.
`scripts/check_lcov_executed.py --require-executed` requires an executed-line
record for that file, so the lane fails instead of reporting success on an
LCOV that does not measure it. Only
the Xcode 27 lane instruments (#455): both lanes run the same macOS tests on
the same macOS host, so one instrumented run covers the Codecov upload and
the local tables, and the Xcode 26 lane runs its tests uninstrumented and no
simulator tests.

The Xcode 27 lane produces:

| Output | Where | What it is |
| --- | --- | --- |
| `swift-lcov-xcode-27-ios-latest` artifact | the run's artifacts | The raw LCOV files of the lane's test runs: `lcov.info` (macOS) and `lcov-ios.info` (iOS simulator unit tests, #473) |
| Changed-line table | the job summary of the lane | `scripts/diff_coverage.py` over the lane's LCOV files and the pull request diff — the same changed-line script path as the Rust report (#414); since #473 it runs once per LCOV file |
| Codecov upload (`swift` flag) | Codecov | Both LCOV files, uploaded for the `swift_adapter` component; see [Codecov components](#codecov-components) (#451, #473) |

The artifact is kept for **14 days**, like the other CI artifacts. As with
the Rust report, the changed-line table is the fallback for fork pull
requests and Codecov outages.

The reports cover the hand-written Swift adapter code
(`Sources/NativeOIDC/*.swift`); the generated UniFFI bindings
(`Sources/NativeOIDC/native_oidc.swift`) are excluded from both LCOV files.
The Rust core inside the adapter is not measured — the package links the
prebuilt binary target — because Rust core coverage already comes from the
Linux `Coverage` job.

The iOS simulator run measures the `#if os(iOS)` adapter code that the macOS
run excludes, but its LCOV also lists the platform-shared files
(`URLSessionNativeHttpTransport.swift`, `FfiErrorStringForms.swift`) with
only the hits its own tests produced. Codecov merges the two uploads of one
flag by union of covered lines, so a line the macOS tests cover stays covered
even when the iOS tests do not reach it; the macOS file remains the
measurement of record for the shared code.

The LCOV files' `SF:` paths point into the temporary package directory of
`scripts/check-spm-package.sh` (`/private/var/folders/.../tmp.XXXX/...`);
Codecov maps each one to the repository file whose path it ends with
(`Sources/NativeOIDC/...`). The SwiftPM-generated test runner under `.build/`
matches no repository file and is dropped, and the Swift test sources
(`SwiftTests/**`) are ignored in `codecov.yml`, so only the adapter code
counts. The artifact and the changed-line table still include the test
sources.

## Windows Rust coverage trial

Issue #431 trialled `cargo-llvm-cov` on the Windows MSVC runner. The
`windows_core` job (Windows package validation) runs the trial after its
`cargo test` step, over the same lib test execution that step runs:

| Output | Where | What it is |
| --- | --- | --- |
| `windows-lcov-coverage` artifact | the run's artifacts | The raw LCOV file (`windows-lcov.info`) of the instrumented lib test run: `cargo llvm-cov --lib --target x86_64-pc-windows-msvc --lcov` |

The trial is non-blocking end to end: the `llvm-tools-preview` and
`cargo-llvm-cov` install steps and the artifact upload all carry
`continue-on-error`, and the trial and the upload run only when the
preceding trial steps succeeded. The trial verifies the pinned
cargo-llvm-cov version against the Windows runner, and no trial failure
may block the package validation. A failed or skipped trial produces no
artifact, and the upload step warns instead of failing. The artifact is kept
for **14 days**, like the other CI artifacts. The trial covers the lib test
execution only, so
it reports the `src/windows/**` module as compiled and tested on
`x86_64-pc-windows-msvc`; it is not the whole-workspace measurement of the
`Coverage` job, and it feeds no PR summary. The trial result is recorded on
#431.

## .NET wrapper coverage

The `windows_core` job runs the .NET wrapper test project
(`native/windows/dotnet/NativeOidcWindows.Tests/`) with coverlet coverage:
one instrumented `dotnet test` run
(`--collect:"XPlat Code Coverage;Format=lcov"`) produces, from the same
execution:

| Output | Where | What it is |
| --- | --- | --- |
| `windows-dotnet-lcov-coverage` artifact | the run's artifacts | The raw LCOV file (`dotnet-lcov.info`) of the instrumented test run |
| Codecov upload (`dotnet` flag) | Codecov | The same LCOV, for the `dotnet_wrapper` component (#432) |

The test run is blocking — the tests are package validation, not the #431
trial — and the artifact upload fails when the LCOV is missing, so the
artifact always comes from the run it is attached to. The Codecov upload is
non-blocking (`continue-on-error: true` and `fail_ci_if_error: false`), like
the other uploads. The artifact is kept for **14 days**, like the other CI
artifacts.

The DLL-gated tests need the `native_oidc.dll` the job builds: the CI job sets
`NATIVE_OIDC_REQUIRE_NATIVE_TESTS=1`, so a run that cannot load the DLL fails
instead of skipping, and the tests still skip on other operating systems or in
local runs without the DLL. The report covers the managed wrapper code
(`native/windows/dotnet/NativeOidcWindows.cs`) only: coverlet instruments
managed assemblies and never covers the Rust DLL behind the P/Invoke calls,
so the wrapper's correctness against the DLL stays with the consumer
checks. The test sources are not part of the report — coverlet leaves the
test assembly out.

Beyond the error and argument-validation paths, the tests drive the wrapper
through the real DLL to its result-handling branches ([#472](https://github.com/ProjectFlora/NativeOIDC/issues/472)): the success branches of refresh and revocation against an in-process test provider whose request and response shapes mirror the consumer-smoke fixtures, the `GetIdTokenClaims` mappings (claims read from a saved state's ID Token, and `null` for a state without one), cancellation of a running refresh or revocation (cancelled after the provider's request arrives), and cancellation of end-session and authorize before the call. The stored-session tests ([#491](https://github.com/ProjectFlora/NativeOIDC/issues/491)) run a store implemented in C# through the native callbacks, including thrown exceptions, a failed save after a refresh, and sign-out during a refresh or a save.

Three groups of branches stay uncovered, by decision ([#472](https://github.com/ProjectFlora/NativeOIDC/issues/472)):

- The success branches of `AuthorizeAsync` and `EndSessionAsync`, and their cancellation *during* the call. Both operations open the system browser through the C ABI before any callback can arrive — `open_system_browser` is hardcoded in `src/windows/abi.rs`, and the closure seam exists only at the Rust level — so reaching those wrapper arms in CI would mean running the real-browser path there, which [#65](https://github.com/ProjectFlora/NativeOIDC/issues/65) and [real system-browser verification](real-browser-verification.md) keep out of CI as a release-time manual procedure. The full authorize and end-session flows are verified with a simulated browser by the Rust tests in `src/windows/ops.rs`, which run in the same job.
- `GetIdTokenClaims` has no cancelled branch: neither the wrapper API nor the ABI takes a cancellation parameter for it.
- The defensive branches for a null cancellation handle, a null result pointer, and an empty result value. They fire only when a native allocation fails — `Box::into_raw` does not return null, and a live result always carries a value pointer — so the real DLL cannot produce them on demand. They stay untested defensive code; no managed-side seam restructures the shipped wrapper for them.

The path into the PR summary is Codecov, as for the Rust and Swift reports:
the changed-line view is Codecov's patch coverage, and no changed-line step
runs over this LCOV. The raw artifact keeps the `scripts/diff_coverage.py`
path available for debugging and fork runs; the script reads any LCOV.

## Kotlin adapter coverage

Both Android test suites are measured (#471), and both reports reach Codecov
under the `kotlin` flag:

| Suite | Runs | Instrumented by | Report |
| --- | --- | --- | --- |
| JVM unit tests (`testDebugUnitTest`) | once per job | Kover (#433) | `kotlin-unit-coverage.xml` |
| Emulator tests (`connectedDebugAndroidTest`) | on the API 28 and the API 35 emulator | AGP's JaCoCo instrumentation (`enableAndroidTestCoverage`, #471) | `api-28.xml` and `api-35.xml` |

Codecov merges every upload of a flag on a commit, so the `android_adapter`
component shows the lines either suite executed.

### Unit tests

The `android_adapters` job runs the Android unit tests
(`testDebugUnitTest`) with the Kover Gradle plugin (#433). Kover instruments
the JVM test run itself; the job then renders the run's JaCoCo-compatible
XML report with `koverXmlReportDebug`, from the data the run collected:

| Output | Where | What it is |
| --- | --- | --- |
| `android-kotlin-coverage` artifact | the run's artifacts | The JaCoCo XML report (`kotlin-unit-coverage.xml`) of the unit-test run |
| Codecov upload (`kotlin` flag) | Codecov | The same report, for the `android_adapter` component; Codecov parses the JaCoCo XML natively, so no format conversion runs |

The report-generating step and the artifact upload are blocking, like the
other coverage artifacts: a run that could not produce the report never
advertises it, and the upload fails when the report is missing. The Codecov
upload is non-blocking (`continue-on-error: true` and `fail_ci_if_error:
false`), like the others: no coverage upload may fail the package
validation. The artifact is kept for **14 days**, like the other CI artifacts.

The report covers the hand-written adapter code of the debug variant
(`native/android/src/main`). Kover leaves the unit-test sources out, and
two Kover filters in the build exclude code that is not adapter code: the
generated UniFFI bindings (`build/generated/uniffi/kotlin`, package
`uniffi.native_oidc`) and the debug source set's flow-test activities
(`native/android/src/debug`, `Android*FlowTestActivity`), which are
scaffolding for the emulator tests. Neither the artifact nor the Codecov
upload carries them.

### Emulator tests

Kover does not support on-device instrumented tests, so the emulator suite
uses AGP's own JaCoCo instrumentation (#471). Both emulator steps of the job
run the connected tests through
`createDebugAndroidTestCoverageReport -PandroidTestCoverage`: the
`androidTestCoverage` Gradle property sets `enableAndroidTestCoverage` on the
debug build type, so AGP instruments the debug classes, runs
`connectedDebugAndroidTest` on them, and writes the JaCoCo XML report of the
run. The property is opt-in per Gradle invocation: the unit-test run, local
builds, and the release AAR never use the offline-instrumented classes. Each
step copies its report to `build/reports/android-test-coverage/api-{level}.xml`,
with the level read from the emulator, before the next step overwrites it:

| Output | Where | What it is |
| --- | --- | --- |
| `android-kotlin-emulator-coverage` artifact | the run's artifacts | The JaCoCo XML reports (`api-28.xml`, `api-35.xml`) of the two emulator runs |
| Codecov upload (`kotlin` flag) | Codecov | The same reports, merged with the unit-test report into the `android_adapter` component |

Both levels are measured because each runs code the other cannot: API 28
alone runs the API < 31 App Link fallback, and API 35 alone the API 31
domain verification. The emulator steps stay blocking, as before, because
they are the tests; the artifact upload (`if-no-files-found: warn`) and the
Codecov upload (`continue-on-error: true`, `fail_ci_if_error: false`) are
non-blocking, and the Codecov upload runs only when a report exists. A lane
whose tests failed produces no report, and the other lane's report still
uploads. The artifact is kept for **14 days**, like the other CI artifacts.

AGP's report has no class filter. Its generated UniFFI bindings
(`uniffi/native_oidc/...`) match no repository file, so Codecov drops them,
and the flow-test activities are ignored in `codecov.yml`
(`native/android/src/debug/**`); the raw artifact still contains both.

### What the reports do not cover

Two adapter branches are verified without an end-to-end test:

- **A cancel between the callback registration and the browser launch.**
  `authorize()` runs from the registration to the launch on the main
  thread with no suspension point, so only a `cancel()` from another thread
  at that exact moment reaches the skipped launch. The unit tests drive the
  same `AuthorizationOperation` ordering directly
  (`AuthorizationOperationTest`).
- **A host activity that is destroyed but not finishing.** The emulator
  tests cover a finishing activity and a destroyed one; Android cannot
  produce a destroyed activity that is not also finishing on demand, so the
  `isDestroyed` operand alone is covered only together with `isFinishing`.

### Reading the reports

The path into the PR summary is Codecov, as for the Rust, Swift, and .NET
reports: the changed-line view is Codecov's patch coverage, and no
changed-line step runs over these reports. `scripts/diff_coverage.py` reads
LCOV, and these are the only adapter reports that are not LCOV-native; the
raw artifacts stay available for debugging and fork runs, for any JaCoCo
tool.

## Codecov components

Four CI uploads reach Codecov, on pull requests and on pushes to `main` (the
baseline for pull request comparisons):

| Flag | Uploaded by | Report |
| --- | --- | --- |
| `rust` | the `Coverage` job | The Rust LCOV (`lcov-coverage` artifact) |
| `swift` | the `apple_adapters` job, Xcode 27 lane | The Swift adapter LCOV ([Swift adapter coverage](#swift-adapter-coverage)) |
| `dotnet` | the `windows_core` job | The .NET wrapper LCOV ([.NET wrapper coverage](#net-wrapper-coverage)) |
| `kotlin` | the `android_adapters` job | The Kotlin adapter JaCoCo XML reports: the unit tests and the two emulator runs ([Kotlin adapter coverage](#kotlin-adapter-coverage)) |

These jobs are path-filtered ([CI job selection](ci-job-selection.md)), so a
commit often uploads only some of the flags. Every flag is carried forward
(`flag_management` in `codecov.yml`): a flag that a commit does not upload
keeps its report from the parent commit, so a Rust-only pull request still
shows the Swift numbers, and the other way round. A carried-forward flag is
marked as such on the Codecov pages.

The
`codecov.yml` file at the repository root groups the uploaded files by path into
[Codecov components](https://docs.codecov.com/docs/components): named views
with their own totals, shown on the Codecov pull request page (Components
tab) and in the repository's history. Components need no change to the
upload steps.

| Component (`component_id`) | Paths | Data today |
| --- | --- | --- |
| Rust core (`rust_core`) | `src/**`, except `src/ffi.rs`, `src/ffi/**`, and `src/windows/**` | Yes |
| Rust FFI (UniFFI) (`rust_ffi`) | `src/ffi.rs`, `src/ffi/**`, `uniffi-bindgen.rs` (the UniFFI binding generator) | Yes |
| Windows Rust (C ABI) (`rust_windows`) | `src/windows/**` | Partly: `data.rs`, `loopback.rs`, `ops.rs`, and `session.rs` from the Linux test run; not `abi.rs` and `store_abi.rs`, which need Windows MSVC coverage ([#431](https://github.com/ProjectFlora/NativeOIDC/issues/431)) |
| Swift adapter (`swift_adapter`) | `Sources/NativeOIDC/**`, except the generated `Sources/NativeOIDC/native_oidc.swift` | Yes, from the `swift` flag ([#451](https://github.com/ProjectFlora/NativeOIDC/issues/451)) |
| Android adapter (`android_adapter`) | `native/android/**` | Yes, from the `kotlin` flag ([Kotlin adapter coverage](#kotlin-adapter-coverage), #433) |
| .NET wrapper (`dotnet_wrapper`) | `native/windows/dotnet/**` | Yes, from the `dotnet` flag ([.NET wrapper coverage](#net-wrapper-coverage), #432) |

Every file that Codecov keeps from the uploads belongs to exactly one
component (the Swift test sources and the Android flow-test activities are
ignored, as above). The
components without data stay defined, and empty, until their coverage is
uploaded to Codecov.

Coverage stays informational: no component status is defined, so the
components add views and never add a check to a pull request. The existing
`codecov/project` and `codecov/patch` statuses are unchanged and are not
required checks.

### Adding a path or a component

- **A new file under an existing path** needs no change: the glob already
  covers it.
- **A new source path** (a new top-level Rust file, or a new adapter
  directory) goes into `codecov.yml`: add it to the `paths` of the component
  it belongs to, or add a new entry under `individual_components` with a
  `component_id`, a `name`, and its `paths`. Paths are globs relative to the
  repository root; a `!` prefix excludes a path, as for the generated Swift
  bindings.
- Keep every uploaded path in exactly one component: when a new path falls
  inside an existing glob but belongs elsewhere, exclude it there with `!`.
- Check the file with Codecov's validator before pushing:
  `curl --data-binary @codecov.yml https://codecov.io/validate`. A change to
  `codecov.yml` selects the uploading jobs — the `coverage` job, the Apple
  lanes, the Windows job, and the Android job ([CI job selection](ci-job-selection.md)) — so
  the pull request's own uploads, not carried-forward reports, show the
  result on Codecov.
- **A new upload** (for example the Windows MSVC Rust trial, if it ever
  uploads) gets its own flag on its upload step and an entry under
  `individual_flags` with its paths, so that it is carried forward like the
  others.
- Update the table above.

## Consuming the raw LCOV

Download the `lcov-coverage` artifact and use `lcov.info` with any LCOV
tool, for example `genhtml` to build a local report, or an editor's coverage
integration. The artifact and the Codecov upload come from the same test
execution, so their numbers agree.