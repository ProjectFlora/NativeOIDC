# Windows ARM64 trial record

Tracking: [#68](https://github.com/ProjectFlora/NativeOIDC/issues/68).
Follow-up implementation issue if adopted:
[#434](https://github.com/ProjectFlora/NativeOIDC/issues/434).

## Decision

**Adopt** (recorded 2026-12-16). The bounded CI trial passed end to end on
2026-12-16: the Rust library builds and tests for `aarch64-pc-windows-msvc`,
the release package builds as a native ARM64 DLL, and the C++ and .NET
consumers — including the mock-provider flows and the guide examples — run
natively as ARM64 processes against it. Runner acquisition, toolchain support,
and native execution were all reliable across the trial runs. The reasoning
and the demand assessment are below; the follow-up implementation (the native
ARM64 release package itself) is [#434](https://github.com/ProjectFlora/NativeOIDC/issues/434),
whose proposed release needs the maintainer's decision. A native ARM64
package stays outside the v1.1.0 scope unless the maintainer adds it after
reviewing this evidence.

The decision adopts the *investigation outcome*, not a distribution change:
no release asset, package layout, or support-matrix entry changes with it.
The trial lane stays dispatch-only as the revisit mechanism, and the x64
emulation check (`windows_client` in regular CI) remains the baseline for the
current x64 distribution.

## The trial

The trial is `.github/workflows/windows-arm64-trial.yml`, dispatch-only, on
the `windows-11-arm` hosted runner. It builds and tests the library for
`aarch64-pc-windows-msvc`, packages the candidate with
`scripts/package-windows.ps1 -Architecture arm64`, verifies the packaged DLL
is ARM64 from its PE header, runs
`scripts/check-windows-release-consumer.ps1 -Architecture arm64` (mock
provider, C++ consumers, .NET consumers, guide examples, all built and run
as ARM64), records every built executable's PE machine, and uploads the
package as an artifact.

Runs on 2026-12-16 from branch `issue-68-windows-arm64-trial`:

- [Run 49788263435](https://github.com/ProjectFlora/NativeOIDC/actions/runs/49788263435)
  (first attempt): everything passed except the .NET consumers, which the
  consumer fixture's architecture guard rejected ("must run as x64"). The
  guard and the `dotnet-guide` projects' hard-coded `PlatformTarget`/`RuntimeIdentifier`
  were the only fixture-side x64 assumptions; the fix (guards accept x64 or
  Arm64, the check script passes `PlatformTarget` for the selected
  architecture) is part of this change. This run is itself evidence that the
  failure was a fixture assumption, not a platform limitation.
- [Run 49789439435](https://github.com/ProjectFlora/NativeOIDC/actions/runs/49789439435)
  (final, at `03436c6`): succeeded in 6 m 47 s. The runner was acquired
  immediately (queued time zero: the run started in the second it was
  created), which together with the regular CI's existing `windows_client`
  job shows the `windows-11-arm` hosted runner is available for this
  repository. Artifact `windows-package-arm64` (the candidate package) was
  uploaded from this run.

## Evidence from the final run

Host and toolchain (recorded by the run itself):

| Item | Value |
| --- | --- |
| OS | Microsoft Windows 11 Enterprise, version 10.0.26200, build 26200 |
| Image | 20261207.238.1 |
| Host architecture | ARM64 |
| rustc | rustc 1.100.1 (20ddd0171 2026-11-25) |
| cargo | cargo 1.100.1 (3acc79c0c 2026-11-05) |
| dotnet | 11.0.100 |
| cmake | cmake version 4.5.1 |
| Visual Studio | Visual Studio Enterprise 2026; MSVC toolset 14.52.37025; ARM64 host tools (`link.exe`): present |

The image shipped between the two runs (20261213.244.1 for the first,
20261207.238.1 for the final) did not change the outcome: the MSVC ARM64
toolset, the .NET SDK, and CMake all built and ran the ARM64 chain in both.

`cargo build --locked --lib --target aarch64-pc-windows-msvc` and
`cargo test --locked --lib --target aarch64-pc-windows-msvc` both passed
(native execution on the ARM64 host; the `--lib` suite is the same one the
x64 `windows_core` job runs).

Package (from the run's own records):

| Item | Value |
| --- | --- |
| `native_oidc.dll` PE machine | `0xAA64` (ARM64) |
| `native_oidc.dll` SHA-256 | `7D6BEDB94570F876E06BE57663B1E733D40073E8A18ED0F8B6135D09941AA055` |
| `windows-package-arm64.zip` SHA-256 | `157ABB0FAE1F43C832D5FFD9A08CF5FC53D6F346B6A5A6208EA4638B03F9E978` |

Consumer executables: every executable the consumer check built was recorded
as `0xAA64` (ARM64); the full table is in the run's step summary ("Record the
consumer executable architectures"). Of those, these ran natively as ARM64
processes against the candidate package: the mock provider (whose
request-sequence checks the consumers drive), the C++ release consumer, the
C++ guide examples, the v0.9.0-style compatibility consumer, the .NET release
consumer, and the .NET guide examples. The two minimal guide applications
(`native_oidc_guide_app.exe` and `NativeOidcGuideApp.exe`) were built with
verified ARM64 PE headers but not run: they open the system browser, which
the consumer check does not drive.

## Packaging: how both architectures would ship

Today one release asset exists, `native-oidc-windows-<version>.zip`: one
`native_oidc.dll` plus its import library, C header, .NET wrapper, and license
notices at the archive root. Options for exposing ARM64:

1. **One asset per architecture (recommended).** Add
   `native-oidc-windows-arm64-<version>.zip` beside the x64 asset; the package
   layout inside is unchanged, which the trial already produces. Consumers
   pick the asset for their architecture; candidate validation
   (`release.yml`) builds and consumer-checks each architecture on a runner
   of that architecture, and published-consumer validation
   (`release-consumer.yml`) downloads and checks each asset the same way.
   `SHA256SUMS` gains one line. The only breaking decision is naming: keeping
   the current unqualified name for x64 preserves existing download URLs, or
   both assets move to architecture-qualified names (a breaking change for
   consumers' scripts and checksums). That naming decision belongs to #434.
2. **One multi-architecture archive** with `x64/` and `arm64/` subdirectories.
   One asset to download, but it changes the layout every guide, consumer
   check, and `NATIVE_OIDC_PACKAGE`/`NativeOidcPackage` reference today, and
   forces architecture selection into every consumer's build. Rejected for
   now: a larger, breaking change for a benefit (single download) that option 1
   also reaches via a manifest.
3. **Both DLLs at the archive root** is not possible: both are named
   `native_oidc.dll`.

Option 1 keeps the public packaging contract additive, and the trial shows the
build/package/consumer chain needs only the `-Architecture` parameterization
this record's change introduces.

## Demand assessment

Windows-on-ARM device share is growing but small, and enterprise adoption is
the leading edge:

- TrendForce (June 2026, reported by Itdaily on 2026-09-28) estimates the
  Windows-on-ARM share of the laptop market at 1.2% in 2025 and 3.2% in 2026,
  growing to 11.5% by 2029
  ([TrendForce](https://www.trendforce.com/presscenter/news/20260604-13081.html),
  [Itdaily](https://itdaily.com/blogs/workplace/qualcomm-snapdragon-x-pc-windows-on-arm)).
- Qualcomm at Snapdragon Summit 2026 (same Itdaily report): more than 7,300
  native apps, 170 device designs across the major OEMs, and 70+ companies
  deploying Snapdragon PCs; its earlier claim (early 2025) was that ARM models
  exceed 10% of US Windows laptops above $800.
- Microsoft's Windows developer blog (2026-08-25) reports the ecosystem
  expanding beyond Qualcomm with Nvidia RTX Spark Arm devices from Surface,
  ASUS, Dell, HP, Lenovo, and MSI, and catalogs 7,000+ verified apps at
  [Works on Windows on Arm](https://worksonwoa.com/)
  ([blog post](https://blogs.windows.com/windowsdeveloper/2026/08/25/expanding-the-windows-on-arm-app-ecosystem/)).
- GitHub's `windows-11-arm` hosted runner is generally available and already
  runs this repository's `windows_client` job, so CI-side support is proven,
  not speculative.

For a library whose Windows consumers are desktop applications, a ~3% and
growing laptop share with real enterprise deployments is enough to justify a
native package once the implementation cost is bounded — which the trial
showed it is. The final call (including the proposed release) is the
maintainer's, in #434.

## Limits of this evidence

- The trial ran on a **hosted ARM64 Windows client runner**, not on
  maintainer-owned physical devices, and not through a real system browser:
  browser callbacks stay simulated by the mock provider, as in every Windows
  CI lane. Physical-device and real-browser coverage would need the manual
  [real system-browser verification](real-browser-verification.md) flow.
- **Coverage instrumentation is not available** for `aarch64-pc-windows-msvc`:
  upstream rust-lang/rust#150123 (malformed coverage profiles on this target)
  is still open, tracked for the Windows MSVC coverage work in
  [#431](https://github.com/ProjectFlora/NativeOIDC/issues/431). This does
  not affect build, test, or consumer execution.
- The trial validates the **current** library and consumer fixtures on one
  toolchain generation (stable Rust 1.100.1, MSVC 14.52, .NET 11 SDK building
  net8.0 targets). A future Rust or MSVC generation could regress the native
  ARM64 chain; the dispatch-only lane is the mechanism to re-run it.

## Conditions for revisiting

Re-run the trial lane (and update this record) if any of these changes:

- The `windows-11-arm` runner becomes unavailable or capacity-constrained for
  this repository.
- A Rust, MSVC, or .NET update breaks the `aarch64-pc-windows-msvc` build,
  test, or consumer chain (the lane's `cargo test` and consumer steps would
  fail first).
- rust-lang/rust#150123 is fixed, which would also unblock an ARM64 coverage
  lane (#431).
- The packaging decision in #434 changes the layout this record analyzes.