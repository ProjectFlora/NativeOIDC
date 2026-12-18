# CI toolchains

Where each toolchain and tool version in the CI and release workflows is
pinned, the intent behind each pin, and how to change it. The four shared
composite actions in `.github/actions/` are the single source for most of
these versions; the workflow files only name what a job needs.

The jobs that call the actions:

| Action | `ci.yml` | `release.yml` | `release-consumer.yml` | `codeql.yml` |
|---|---|---|---|---|
| `setup-rust-toolchain` | `msrv`, `test`, `licenses`, `apple_adapters`, `spm_bindings`, `windows_core`, `android_adapters`, `lint`, `coverage` | `validate_version`, `apple`, `android`, `release_docs`, `windows`, `publish_maven`, `dry_run_maven` | — | `analyze_kotlin`, `analyze_swift` |
| `setup-android` | `android_adapters` | `android`, `android_consumer`, `publish_maven`, `dry_run_maven` | `android`, `android_maven` | `analyze_kotlin` |
| `setup-xcode` | `apple_adapters` (all lanes) | `apple`, `apple_minimum_ios`, `apple_consumer`, `spm_manifest` | `apple`, `spm`, `legacy_spm` | `analyze_swift` |
| `setup-cargo-tools` | `licenses`, `apple_adapters`, `windows_core`, `android_adapters`, `coverage` | `validate_version`, `apple`, `android`, `windows` | — | `analyze_swift` |

The actions request no secrets and no permissions; they only install tools
and (for `setup-android`) export the Android environment for the steps that
follow in the same job.

## Rust toolchain (`setup-rust-toolchain`)

Installs the rustup toolchain (`dtolnay/rust-toolchain`) and the cargo cache
(`Swatinem/rust-cache`). The `dtolnay` action is pinned to an immutable
commit, not to a version tag: the versioned refs of that action are
toolchain-specific, and with one pinned ref the action's `toolchain` input
is the single source of which channel a job installs.

| Channel | Where it lives | Intent |
|---|---|---|
| `stable` | the action's default input; the `ci.yml` jobs that follow stable call it without a `toolchain` input | CI follows the current stable release: rustup resolves `stable` at run time, so a new stable release needs no workflow change |
| `1.100.0` | spelled out at each package job of `release.yml` | every package of a release links the same rustc, so the archive ties to one toolchain (the rustc version is part of its metadata hash; docs/releasing.md) |
| `1.99.1` | the `msrv` job of `ci.yml` | the minimum supported Rust |

The `components` input carries the rustup components a job needs (for
example `clippy, rustfmt` in `lint`, `llvm-tools-preview` in `coverage`);
empty for none.

**Bumping the release pin:** change the `toolchain: 1.100.0` input in the
`release.yml` package jobs together, then run a release candidate.
**Bumping the MSRV:** change the `toolchain` input of the `ci.yml` `msrv`
job. **Changing the action ref:** only when the action code itself must
change; it does not affect which channel any job installs.

## The cargo cache key

`setup-rust-toolchain` always installs the cargo cache. An empty `cache-key`
input is ignored by `rust-cache`, which then uses its automatic key (the
Rust environment and lockfile hashes, plus the job id) — exactly what a
plain `Swatinem/rust-cache` step does — so call sites that pass no
`cache-key` are unchanged. The Android jobs pass
`android-ndk-<NDK version>-api-<API level>` (read from the `setup-android`
action's exports), because `rust-cache` does not hash the NDK version or the
API level on its own and changing either must start a fresh cache.

The Apple lanes of `ci.yml`'s `apple_adapters` job pass
`apple-xcode-<Xcode major>` (from `matrix.xcode`): the matrix lanes otherwise
share the job's automatic key because `rust-cache` does not hash the Xcode
selected by `setup-xcode`, while `ring`'s C build script sees a different
compiler and SDK on the 27 lane and rebuilds itself and its dependents from
that shared cache (#255). The `apple` job of `release.yml` passes no key: it
uses one pinned Xcode on one runner, and its distinct job id already separates
its cache from the CI lanes.

The automatic key also hashes the job's Rust environment: the installed
toolchain versions, the lockfiles, and the environment variables that start
with `CARGO`, `CC`, `CFLAGS`, `CXX`, `CMAKE`, or `RUST`. A job whose
environment gains a new exported variable with one of those prefixes gets a
fresh key the next run it runs (a one-time cache miss, then warm again).
`ANDROID_*` variables are not among them, so the `setup-android` exports
never change a `rust-cache` key.

## Xcode (`setup-xcode`)

| Version | Where it lives | Intent |
|---|---|---|
| `27.2` (the action's `version` default) | `release.yml` `apple`, `apple_consumer`, `spm_manifest` and every Apple job of `release-consumer.yml` (`apple`, `spm`, `legacy_spm`), all on the `xcode-27` image, call the action without a `version` input | the release archive is built and validated with a stable Xcode 27.x, which the `xcode-27` image ships (installed; the image default is 27.1), so no extra download. App Store Connect requires apps built with Xcode 26 or later (Issue #135); the release moved from 26.6 on `macos-26` to 27.x in Issue #360 |
| `26.6` | `release.yml` `apple_minimum_ios` (on `macos-26`) | an Xcode 26 exception, see below: runs the iOS 18.6 flow and the Apple consumer check against the archive the `apple` job built. `publish` needs this job, so a candidate whose iOS 18 minimum was not validated cannot be published (Issue #360) |
| `26` | the iOS 18 lane of `ci.yml` `apple_adapters`, and `analyze_swift` of `codeql.yml` (both on `macos-26`) | Xcode 26 exceptions, see below: the stable 26-series Xcode (26.6 today); the CI lane installs an iOS 18.6 runtime. A bare major resolves to the newest installed stable of that series, and the step fails when the series is absent from the runner image (Issue #284) |
| `27` | the latest lane of `ci.yml` `apple_adapters` (on the `xcode-27` image) | the stable 27-series Xcode (27.2 today); the lane runs the iOS flow on the newest iOS 27.x runtime the image ships (Issues #284, #360) |

The `version` input is a semver version or range (maxim-lobanov
setup-xcode): an exact version matches itself, a bare major the newest
installed stable of that series. The step fails when no installed Xcode
matches; it never downloads one, so a missing series is a visible CI
failure by design.

### Xcode 26 exceptions

Two jobs stay on the 26 series on purpose: the iOS 18 lane of `ci.yml`
`apple_adapters` and `release.yml` `apple_minimum_ios`. Both run the iOS
authorization flow on an iOS 18.6 simulator, the deployment minimum, and an
Xcode 27 image cannot install that runtime headlessly. The former Xcode 26
lane on the latest 26.x runtime was removed in Issue #360: the iOS 18 lane
and the Xcode 27 lane cover the minimum and the latest generation, and no
support claim rests on iOS 26.x execution.

- **Constraint:** Xcode 27's `xcodebuild -downloadPlatform iOS -buildVersion
  18.6` finds no runtime older than iOS 26 (a known issue, Apple developer
  forums thread 847134; Xcode's Settings > Components GUI installs them, but
  CI runs headless). The `xcode-27` image ships iOS 27.x runtimes only.
  The Xcode 26 CLI on `macos-26` installs iOS 18.6.
- **Evidence:** reproduced on Xcode 27.2 on 2026-11-28 (#284); the
  `xcode-27` image `20261123.0387.2` lists only the iOS 27.0, 27.1 and 27.2
  simulator runtimes (checked 2026-12-10, Issue #360).
- **Re-evaluate when:** an Xcode 27.x release or a `xcode-27` image update
  lets `scripts/install-ios-simulator-runtime.sh 18.6` succeed, or the image
  ships an iOS 18 runtime; when `macos-26` no longer ships Xcode 26.6 (the
  steps fail, by design); or when the iOS deployment minimum moves past 18.
  Then move both jobs to the 27 series (folding `apple_minimum_ios` back into
  `apple`), or raise the minimum, and update this section.

`analyze_swift` of `codeql.yml` also stays on `macos-26` with Xcode 26, for
a different reason:

- **Constraint:** CodeQL's Swift build tracer does not support macOS 27 /
  Xcode 27 (Swift 6.4): those toolchains ship no Intel-compatible binaries,
  which the tracer relies on. GitHub's workaround is macOS 26 or earlier
  with Xcode 26 or earlier.
- **Evidence:** on the `xcode-27` image with Xcode 27.2 and CodeQL 2.27.6,
  the traced `swift build --build-tests` failed while launching the
  SwiftPM manifest with `Bad CPU type in executable (86)`
  ([job 148598015362](https://github.com/ProjectFlora/NativeOIDC/actions/runs/48386387572/job/148598015362),
  PR #361); upstream:
  [github/codeql#22742](https://github.com/github/codeql/issues/22742) and
  [the 2026-10-19 changelog](https://github.blog/changelog/2026-10-19-codeql-changes-for-macos-27-xcode-27-and-swift-6-4/).
- **Re-evaluate when:** CodeQL ships Swift support for Xcode 27 / Swift 6.4
  (the new cross-platform Swift extractor announced there), or when
  `macos-26` no longer ships Xcode 26.

**Bumping the release Xcode:** change the `version` input default in
`.github/actions/setup-xcode/action.yml` — the single source used by every
release call site except `apple_minimum_ios` — and update the runner label
together, after checking the
[runner-images README](https://github.com/actions/runner-images/tree/main/images/macos)
for the image's installed Xcode versions and simulator runtimes. A newer
Swift then reaches the release pipeline and the consumer audit only through
that one change.

## Android (`setup-android`)

Installs Java (Temurin), the SDK platform and build-tools, optionally the
NDK, and Gradle, and exports the Android environment for the steps that
follow.

| Input | Default | Meaning |
|---|---|---|
| `java-version` | `17` | the Gradle Java version |
| `packages` | `platform-tools` | `sdkmanager` packages (provides `adb` for the emulator steps) |
| `compile-sdk` | `android-35` | the SDK platform; the bare level is exported as `ANDROID_COMPILE_SDK` |
| `build-tools` | `36.0.0` | the SDK build-tools |
| `api-level` | `28` | the app's minSdk, exported as `ANDROID_API_LEVEL` |
| `ndk` | (unset) | the NDK version, installed when set and exported as `ANDROID_NDK_VERSION` and `ANDROID_NDK_HOME` |

Call sites pass only the `ndk` input (the jobs that build Rust for Android);
every other value comes from the action's defaults, so it lives in one
place. Every job exports `ANDROID_API_LEVEL` (the minSdk) and
`ANDROID_COMPILE_SDK` (the bare platform level) for its emulator steps, and
a job that installs the NDK additionally exports `ANDROID_NDK_VERSION` and
`ANDROID_NDK_HOME`. The emulator steps of the no-NDK consumer jobs
(`release.yml`, `release-consumer.yml`) use the exported `ANDROID_API_LEVEL`
as their api-level, so a documented minSdk bump updates those consumer tests
too.

**Bumping:** update the defaults in `.github/actions/setup-android/action.yml`
(the NDK at its two call sites). For an `api-level` or `compile-sdk` bump,
update `minSdk` or `compileSdk`, respectively, in `native/android/build.gradle.kts`.
Changing `api-level` or `ndk` changes the Android jobs' explicit
`rust-cache` key. Changing `compile-sdk` or `build-tools` alone leaves
that key unchanged.

## Cargo tools (`setup-cargo-tools`)

Installs cargo tools from prebuilt release binaries
(`taiki-e/install-action`, checksum-verified upstream). Bare tool names
resolve against the version map in the action; an explicit `name@version`
installs that version as given; a bare name missing from the map fails the
step, so a version changes only when the map is updated deliberately.

| Tool | Version | Why it is pinned |
|---|---|---|
| `cargo-deny` | `0.20.2` | a new release can change the license and advisory results (`deny.toml`) |
| `cargo-about` | `0.9.3` | a new release can change the generated `THIRD_PARTY_LICENSES.txt`; the version must match the one `scripts/generate-third-party-licenses.sh` requires |
| `cargo-llvm-cov` | `0.9.2` | installed from the prebuilt release binary instead of a source-compiled `cargo install`; the release publishes a prebuilt `x86_64-unknown-linux-gnu` for the `ubuntu-latest` coverage job, the summary step's report-format parsing is verified against this version's output, and the HTML report (`report --html`, `coverage-html` artifact, #413; [coverage-report.md](coverage-report.md)) is generated by the same installed version |

**Bumping:** edit the map in `.github/actions/setup-cargo-tools/action.yml`.
When bumping `cargo-about`, update
`scripts/generate-third-party-licenses.sh` together. When bumping
`cargo-llvm-cov`, check that the coverage job's summary step still parses
the report (its table and the PR report percentages come from the
`cargo llvm-cov report` output of the installed version), and that the
`Generate HTML coverage report` step still produces the report the
`coverage-html` artifact ships (#413,
[coverage-report.md](coverage-report.md)).

## .NET test stack (wrapper tests)

The .NET wrapper tests (`native/windows/dotnet/NativeOidcWindows.Tests/`,
#432) run in the `windows_core` job with the runner's preinstalled .NET SDK
— the same SDK the job's consumer checks already build the `net8.0`
consumers with — so no setup action pins them. The test stack is pinned in
the test project's `.csproj`:

| Package | Version | Why it is pinned |
|---|---|---|
| `Microsoft.NET.Test.Sdk` | `17.14.2` | the VSTest integration of `dotnet test`; the `--collect:` coverage machinery the CI step uses is VSTest's |
| `xunit.v3` | `3.2.2` | the newest xUnit v3 line with VSTest support: the 4.x line enables Microsoft.Testing Platform v2 by default, and its VSTest path fails on SDK 10 and later (verified); v3 also carries `Assert.Skip`, which the DLL-gated tests use when `native_oidc.dll` cannot be loaded |
| `xunit.runner.visualstudio` | `3.1.5` | the pure VSTest adapter for xUnit v3 (it depends only on `Microsoft.TestPlatform.ObjectModel`, with no Microsoft.Testing.Platform package behind it) |
| `coverlet.collector` | `10.1.1` | produces the LCOV the CI job publishes (`--collect:"XPlat Code Coverage;Format=lcov"`); the fallback if a runner SDK ever turns out to be too old for it is `6.0.4` |

**Bumping:** edit the versions in the test `.csproj`. Before moving
`xunit.v3` or `xunit.runner.visualstudio` past the `3.x` lines, check that
`dotnet test --collect:` still works on the runner's SDK; after bumping
`coverlet.collector`, check that the LCOV still carries its `SF:`/`DA:`
records and only the wrapper assembly, which is what the CI step stages and
uploads ([coverage-report.md](coverage-report.md)).

## Referencing the actions

The actions are referenced with the self-repo `$/` syntax
(`$/.github/actions/<name>`), not `./`: `$/` resolves the action in the
running repository at the commit being executed, so it works in the
`spm` and `legacy_spm` jobs of `release-consumer.yml`, which deliberately
check nothing out (the consumer must be a foreign package, like a real
SPM consumer).

## Action pinning

Every action that any workflow under `.github/workflows/` and the shared
composite actions use is pinned to a full commit SHA, with the
release it corresponds to in a trailing comment:

```yaml
uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1
```

A tag such as `@v7` can be moved upstream, so a tag pin runs whatever code
the tag points to on the day of the run. A commit SHA is the only reference
GitHub treats as immutable. The release jobs make this matter most:
`publish_maven` and `dry_run_maven` hold the GPG signing key, the Maven
Central credentials, and a `contents: write` token, and an action run in an
earlier step of the same job can change the runner (install Gradle init
scripts, replace a tool binary, register a post-job hook) before the step
that receives the secrets. GitHub-owned `actions/*` follow the same rule, so
there is one rule to check rather than a list of exceptions (#320).

`dtolnay/rust-toolchain` is also pinned to a commit but carries no version
comment, since its versioned refs are toolchain names (see "Rust toolchain"
above).

The self-repo actions (`$/.github/actions/<name>`) are not pinned: they
resolve at the commit being executed.

The pin is enforced in CI: `scripts/check-action-pinning.sh`, a step of the
`test` job in `ci.yml` (#336), fails when a workflow or composite action
uses a `uses:` reference that is neither a full commit SHA nor a
self-repo reference, so a new workflow cannot add a tag pin. It checks the
immutable SHA only; the trailing version comment is not enforced, because
`dtolnay/rust-toolchain` carries none.

**Updating:** Dependabot (`.github/dependabot.yml`) checks the workflows and
the composite actions weekly and opens one grouped pull request that moves
each SHA and its comment together; it ignores `dtolnay/rust-toolchain`. To
update a pin by hand, resolve the release tag to its commit, for example
`gh api repos/actions/checkout/commits/v7.0.1 --jq .sha`, and change the SHA
and the comment together at every call site
(`grep -rn "actions/checkout@" .github`).

## CodeQL (`codeql.yml`)

Code scanning uses CodeQL **advanced setup**: the workflow
`.github/workflows/codeql.yml`, not the repository's default setup. Default
setup cannot analyze the two adapter languages the distributed packages ship
(#340):

- **Kotlin** (`java-kotlin`): `build-mode: none` supports Java only, and
  autobuild finds no build file at the repository root (the Gradle projects
  are under `native/android`, `samples/android`, and
  `native/consumer-smoke/android`). The library's `preBuild` also needs the
  UniFFI bindings, which cargo and `uniffi-bindgen` generate, so the build
  needs the Rust toolchain.
- **Swift**: autobuild picked `samples/macos/Package.swift`, which resolves
  the published package from GitHub, so it compiled a released version
  instead of this checkout. The root `Package.swift` on `main` points at an
  older release binary (see `docs/releasing.md`), so it cannot be built as-is
  either.

Default setup must stay **disabled** (Settings > Code security > CodeQL
analysis): GitHub rejects the uploads of an advanced-setup workflow while
default setup is enabled.

| Job | Languages | Build mode | Runner | Build |
|---|---|---|---|---|
| `analyze_source` | `actions`, `c-cpp`, `csharp`, `python`, `rust` | `none` | `ubuntu-latest` | none (the same mode default setup used). The `csharp` leg first runs `native/consumer-smoke/windows/dotnet-guide/extract-guide-blocks.ps1` with `pwsh` to write the `csharp` blocks of `docs/windows-dotnet-guide.md` into `target/codeql-dotnet-guide/`: the .NET guide fixtures generate that code in an MSBuild target, which `build-mode: none` does not run, so without it the guide's `MyApp` types stay unresolved and C# analysis quality drops (#352) |
| `analyze_kotlin` | `java-kotlin` | `manual` | `ubuntu-latest` | `setup-android` (no NDK) and `setup-rust-toolchain`; the bindings are generated before CodeQL starts tracing, then `gradlew -p native/android compileDebugKotlin --no-daemon --no-build-cache` compiles `native/android/src/main`. `--no-build-cache` keeps the Gradle cache that `setup-gradle` restores from skipping the compile CodeQL must observe |
| `analyze_swift` | `swift` | `manual` | `macos-26` (Xcode 26; see [Xcode 26 exceptions](#xcode-26-exceptions)) | `scripts/package-apple-xcframework.sh --skip-ios-flow` packages the XCFramework from this checkout before CodeQL starts tracing (the iOS simulator authorization flow is omitted there, #423); `scripts/rewrite_spm_binary_target.py` points the checkout's `Package.swift` at that archive; then, traced, `swift build --build-tests` (macOS: `Sources/NativeOIDC`, `SwiftTests`), an `xcodebuild` iOS simulator build (the `#if os(iOS)` adapter), and `scripts/check-apple-static-link-smoke.sh` (`native/apple/MacOSAuthorizationFlowSmoke.swift`) |

The Swift build runs in the checkout, not in the temporary package copy that
`scripts/check-spm-package.sh` uses, because CodeQL analyzes only files under
the checkout. The packaging runs untraced, so its cargo builds stay outside
the CodeQL tracer. Its iOS simulator authorization flow check is omitted in
this job (`--skip-ios-flow`, #423): the `ci.yml` `apple_adapters` lane and
`release.yml` already run it, and its simulator boot and app removal
dominated the packaging step, while the job's traced builds do not run it.
The macOS static-link smoke check still runs both untraced in the packaging
and traced as a build step of the job.

**Checking what the manual builds cover:** the `CodeQL scanned N out of M
<language> files` line, and the code scanning tool status page, report file
coverage only for `main` (the action skips it on pull requests to save time).
To check a pull request, re-run its CodeQL run with debug logging
(`gh run rerun <run id> --debug`): the analyze step then prints the count, and
the `debug-artifacts` artifact holds the SARIF, whose
`<language>/diagnostics/successfully-extracted-files` notifications list
every extracted file. On PR #341
([run 47948736286](https://github.com/ProjectFlora/NativeOIDC/actions/runs/47948736286),
attempt 2), Swift extracted every file under `Sources/NativeOIDC` (both
adapters included), `SwiftTests`, and
`native/apple/MacOSAuthorizationFlowSmoke.swift` (9 of 21 Swift files; the
rest are samples, consumer fixtures, and the iOS and real-browser checks,
which this job does not build), and Kotlin extracted every file under
`native/android/src/main` and `src/debug` (3 of 24 Kotlin source files by the
status count; the rest are Gradle scripts, tests, the sample, and the consumer
fixture).

Every job keeps the category of the default setup analysis it replaces
(`/language:<language>`), and uses the default query suite.

**Triggers:** pushes to `main` and weekly (Monday 04:23 UTC) for every
language, and every pull request for every language except Swift, which runs
on the pull requests that can affect it (below). The repository is public, so
the runner time is free, and code is public as soon as it merges: a finding is
worth catching before the merge, next to the Copilot and Orca Bot reviews. The
workflow uses `pull_request` only, never `pull_request_target`: the Swift and
Kotlin builds run the pull request's own scripts, so a fork pull request runs
with a read-only token and no secrets. Only the analysis jobs get
`security-events: write`.

**Swift on pull requests:** `analyze_swift` runs on a pull request only when
the CI job selection (`scripts/select_ci_jobs.py`, see
`docs/ci-job-selection.md`) selects the `swift_codeql` group (#422): the
Swift sources and tests, the generated bindings and their generator,
`Package.swift`, the static-link smoke source, the packaging and traced
scripts the job runs, and `codeql.yml` and the composite actions the job
uses. The shared Rust core selects it too: packaging regenerates the UniFFI
bindings from the checkout, and the traced static-link smoke compiles the
generated bindings. Changes that never reach the traced build — other
workflow files and actions — skip it. A path that matches no rule, and a
selection that fails or is cancelled, still runs the job. Pushes to `main`
and the weekly run always analyze Swift, so a pull request the selection
skips is still analyzed once it merges.

Measured on PR #341 (2026-12-07), which introduced the workflow:

| | Time |
|---|---|
| Queue (job created to started), successful attempt | 5 min 4 s |
| Run (started to completed) | 39 min 53 s |
| of which: XCFramework packaging (untraced) | 13 min 42 s |
| of which: traced macOS build with tests | 13 min 45 s |
| of which: traced iOS simulator build | 7 min 11 s |
| of which: static-link smoke, analysis and upload | 3 min 34 s |

The first two attempts on that PR were cancelled after 20 and 15 minutes in
the queue without a runner ("The job was not acquired by Runner of type
hosted even after multiple attempts"; GitHub noted capacity constraints on
macOS arm64 runners), while the three `apple_adapters` lanes of the same
change ran (two lanes since Issue #360). At about 40 minutes of a shared macOS runner per run, the Swift
pull request trigger was narrowed as above (the
[successful job](https://github.com/ProjectFlora/NativeOIDC/actions/runs/47909843866/job/146969008720)).
If the selection proves too narrow (a Swift finding first seen on `main`),
widen it in `scripts/select_ci_jobs.py`, which `ci.yml` shares.
