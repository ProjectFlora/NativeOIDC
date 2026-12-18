# Release support matrix

Tracking: [#60](https://github.com/ProjectFlora/NativeOIDC/issues/60).
OS decisions: [#43](https://github.com/ProjectFlora/NativeOIDC/issues/43),
implemented by [PR #76](https://github.com/ProjectFlora/NativeOIDC/pull/76).

## Status and evidence

Source configuration reviewed on 2026-11-13, based on
`d320722930c179c046f7c2051701389155556d89` (main after PR #76), with the
iOS 18/latest selection and Windows client CI additions accompanying this document.
The Apple CI lanes were re-reviewed on 2026-11-28 for #284 (both stable
Xcode series in regular CI), and on 2026-12-10 for #360 (release and
published-consumer jobs on Xcode 27; Swift CodeQL stays on Xcode 26, see
[Xcode 26 exceptions](ci-toolchains.md#xcode-26-exceptions)); the
accompanying PRs are the source of those changes, and their runs are the
execution evidence. The OS decision
date is 2026-11-12; this source review does not renew the external
lifecycle or device-reach evidence. A preliminary lifecycle and device-reach
recheck on 2026-12-13 kept every floor; the final check on 2026-12-14 against
the release candidate `c90f5dd` (#78) kept every floor as well, and records
the Android reach from secondary data under a maintainer-approved deviation
(no dated Play snapshot was retrievable). The dated findings, the Android
device-reach evidence gap, and the review triggers are in
[Minimum OS support policy](../README.md#minimum-os-support-policy).

This records the settled development baseline and the final 1.0.0 record,
completed on 2026-12-14 (the candidate inspection and the post-publication
verification below). Published v0.4.0 assets
predate PR #76; their Android minimum must not be inferred from current main.
This document records CI configuration; successful execution evidence belongs
to the accompanying PR checks, not to the source review itself.

#60 covers this baseline, CI mapping, limitations, and verification procedure.
The release-dependent work is tracked separately:

- [#77: candidate artifact verification](https://github.com/ProjectFlora/NativeOIDC/issues/77).
- [#78: pre-tag OS support recheck and final decisions](https://github.com/ProjectFlora/NativeOIDC/issues/78).

Completing #60 does not satisfy those remaining 1.0.0 readiness gates.

## OS, distribution, and CI mapping

| Platform | Settled minimum / policy | Release targets and package | CI validation and limits |
| --- | --- | --- | --- |
| iOS / iPadOS | 18; Apple's security-update generations rechecked 2026-12-13 and 2026-12-14 (final), kept | `aarch64-apple-ios` device and `aarch64-apple-ios-sim` simulator; XCFramework; deployment target 18.0 | Build both targets and type-check adapters. Regular CI runs two configurations (#284, #360): the stable 26-series Xcode (currently 26.6) on `macos-26` with an installed iOS 18.6 runtime, and the stable 27-series Xcode (currently 27.2) on the `xcode-27` image (macOS 27) with the latest 27.x runtime. Each lane selects its stable Xcode major explicitly, and a missing series fails the job. Xcode 27's `xcodebuild -downloadPlatform` CLI finds no runtime older than iOS 26 (a known issue, reported on Apple's developer forums and reproduced on Xcode 27.2 on 2026-11-28; the same runtimes are installable from Xcode's Settings > Components GUI, but CI runs headless), so the 27-series lane validates the latest generation only in CI; the iOS 18 minimum is validated by the 26-series lane, whose CLI installs 18.6. The 26-series lane on the latest 26.x runtime was removed in #360: the minimum and the latest generation are covered by the other two lanes. The legacy 16-series lane was removed from regular CI with this change: the validation targets only the 26- and 27-series Xcode, and the macOS 15 host check is not required (#284 scope correction, 2026-11-28). Release builds use Xcode 27.2 on `xcode-27` and run the iOS flow on the latest 27.x runtime; the release and published-release consumer checks use the same Xcode. The release's iOS 18 minimum runs in a separate job on `macos-26` with Xcode 26.6 and an installed iOS 18.6 runtime, against the same candidate archive, and publishing requires it (#360). Missing requested runtimes fail; actual runtimes are logged. Latest means the newest available runtime on the hosted image, which can lag Apple's release. Package consumer links an iOS simulator library and runs on macOS, not on iOS. No exact 18.0, iPad, or physical-device execution claim. |
| macOS | 15; Apple's security-update generations rechecked 2026-12-13 and 2026-12-14 (final), kept | `aarch64-apple-darwin` and `x86_64-apple-darwin`; universal XCFramework slice; deployment target 15.0 | Apple lanes in regular CI run on the macOS 26/27 hosts their images provide (#284; the `macos-15` host is no longer used in regular CI); release builds and consumer checks run on the `xcode-27` (macOS 27) host, and the release's iOS 18 minimum check on a `macos-26` host (#360). Build both architectures, run mock loopback flow and package consumer on the host architecture (macOS 26/27 in regular CI). Building the other architecture does not verify execution on it; real system-browser flow is not automated and is checked by the manual [real system-browser verification](real-browser-verification.md). |
| Android | API 28 (Android 9); device-reach decision, not a security-patch guarantee; security bulletin and dependencies rechecked 2026-12-13 and 2026-12-14 (final), kept; the final check records secondary reach data under a maintainer-approved deviation (no dated Play snapshot retrievable; see the README policy) | `aarch64-linux-android` / `arm64-v8a` and `x86_64-linux-android` / `x86_64`; AAR; Gradle minSdk and NDK API level 28 | Ubuntu host; regular CI runs the adapter and package-consumer tests on two x86_64 `google_apis_playstore` emulators, API 28 (minSdk) and API 35 (compileSdk and consumer targetSdk), one after the other in the `Android package and adapters validation` job. Release workflows run the consumer test on API 28 only. Verify both native libraries in AAR. arm64 device execution is unverified. compileSdk 35 is a build requirement, not the runtime minimum. |
| Windows | Microsoft-supported Windows 11 client versions, reviewed each release; concrete edition/version list in README's dated policy (rechecked 2026-12-15 for v1.0.1; final 1.0.0 recheck 2026-12-14) | `x86_64-pc-windows-msvc` and `aarch64-pc-windows-msvc`; DLL, import library, C header, and .NET wrapper ZIP, one asset per architecture: `native-oidc-windows-<version>.zip` (x64, name unchanged) and `native-oidc-windows-arm64-<version>.zip` (ARM64, shipping from the release that includes [#434](https://github.com/ProjectFlora/NativeOIDC/issues/434)) | `windows-latest` Server runner builds/tests the x64 target and runs C++/.NET consumers. The release workflow builds and tests each target natively on a runner of that architecture and runs the C++/.NET consumers against the packaged DLL; the ARM64 lanes record the trial lane's PE-machine evidence — the packaged DLL and every consumer executable ([#68](https://github.com/ProjectFlora/NativeOIDC/issues/68), [windows-arm64-trial.md](windows-arm64-trial.md)). Regular CI still transfers the x64 package to `windows-11-arm` and runs the x64 consumers under emulation, verifying a Windows 11 client host and logging OS/build/image; that lane stays the baseline for the x64 distribution. Limits: native x64 client-hardware execution remains unverified; the ARM64 validation runs on hosted `windows-11-arm` runners, not physical devices; ARM64 has no coverage instrumentation (upstream rust-lang/rust#150123, tracked by [#431](https://github.com/ProjectFlora/NativeOIDC/issues/431)). Browser callbacks remain simulated in CI; real system-browser flow is checked by the manual [real system-browser verification](real-browser-verification.md). |

Linux is a development/CI host, not a supported distribution platform, and
1.0.0 states this as an explicit constraint
([#252](https://github.com/ProjectFlora/NativeOIDC/issues/252)): the Rust core
tests run on `ubuntu-latest`, but no Linux browser, callback, or application
path is built or run. tvOS is
deferred. Unverified provider and real-device coverage remains documented in
[live IdP interoperability](live-idp-interoperability.md).

Configuration evidence:

- Hosted Apple images: [Xcode 27 image](https://github.com/actions/runner-images/blob/main/images/macos/xcode-27-arm64-Readme.md)
  (generally available [2026-10-15](https://github.blog/changelog/2026-10-15-xcode-27-runner-image-generally-available/);
  the upstream README's pinned "public preview" announcement predates the GA),
  [macOS 26 image](https://github.com/actions/runner-images/blob/main/images/macos/macos-26-arm64-Readme.md)
  (named as `macos-26` by the iOS 18 lane and the release's
  `apple_minimum_ios` job since #360; the Xcode 26 exception, its evidence
  and its re-evaluation condition are in
  [CI toolchains](ci-toolchains.md#xcode-26-exceptions)). The Apple lanes select their stable Xcode major
  explicitly ([`setup-xcode`](../.github/actions/setup-xcode/action.yml),
  [CI toolchains](ci-toolchains.md#xcode-setup-xcode)), and the iOS 18
  runtime is installed with
  [`install-ios-simulator-runtime.sh`](../scripts/install-ios-simulator-runtime.sh)
  where the image ships none.
  Xcode 27's `xcodebuild -downloadPlatform` CLI finds no runtime older than
  iOS 26 (reproduced on Xcode 27.2 on 2026-11-28: `-buildVersion 18.6`
  reports "not available for download"; a known issue — the same runtimes
  are installable from the Settings > Components GUI, but CI runs headless),
  so the 27-series lane validates the latest generation only in CI. Apple's
  [Xcode system requirements](https://developer.apple.com/xcode/system-requirements)
  table is the compatibility source (checked 2026-11-28: Simulator iOS 17 or
  later for Xcode 27.x, iOS 15 or later for Xcode 26.x).
  Release builds use a stable Xcode 27.x (App Store Connect requires apps
  built with Xcode 26 or later); the `setup-xcode` action in the release
  workflows selects it (#360).
- Apple lane verification record (#284):
  [PR CI run 46075806384](https://github.com/ProjectFlora/NativeOIDC/actions/runs/46075806384)
  at `07ab8f0` (the first run of the final matrix), validated 2026-11-28.
  All three configurations passed, and each lane asserted the effective
  Xcode major before any build:
  - 26-series (`macos-latest`): image `macos-26-arm64-20261123.0526`,
    macOS 26.7.2 (25G332), Xcode 26.6 (17F113); the iOS 18.6 (installed) and
    iOS 26.5 flows.
  - 27-series (`xcode-27`): image `xcode-27-arm64-20261123.0387`,
    macOS 27.0.1 (26A434), Xcode 27.2 (27B52); the iOS 27.2 flow.
- Apple targets and deployment settings:
  [target builds, XCFramework packaging and slice assertions](../scripts/package-apple-xcframework.sh),
  [simulator selection](../scripts/check-ios-authorization-flow.sh).
- Android minimums: [library Gradle configuration](../native/android/build.gradle.kts),
  [consumer Gradle configuration](../native/consumer-smoke/android/app/build.gradle.kts),
  [NDK target builds](../scripts/check-android-targets.sh).
- CI and package checks: [regular CI](../.github/workflows/ci.yml),
  [release candidate build and consumers](../.github/workflows/release.yml),
  [published release consumers](../.github/workflows/release-consumer.yml).

The features each environment provides, and what the host must do, are
recorded per environment in the
[OIDC platform evaluation](oidc-platform-evaluation.md#feature--environment)
for v0.9.0. In particular, Windows has no standalone discovery or dynamic
registration, the Apple and Android adapters leave the logout browser to the
host. v0.9.0 exposed the validated ID Token claims on no surface; v0.10.0
exposes them on every surface
([#262](https://github.com/ProjectFlora/NativeOIDC/issues/262)), and the
evaluation's [status after v0.10.0](oidc-platform-evaluation.md#status-after-v0100)
and [status after v0.11.0](oidc-platform-evaluation.md#status-after-v0110)
list the other changes.

Alignment means that every declared distribution target is built and packaged,
runtime minimums agree across documentation and build configuration, and tests
and limitations are accurately recorded. It does not imply execution on every
supported OS, device, or architecture. Any decision to accept an execution gap
must be explicit in the final release record; an unrecorded gap is not a pass.

## Final 1.0.0 verification

Before tagging 1.0.0, complete this record against one release-candidate commit:

1. Recheck official Apple security releases, Android security bulletins and
   device-reach data, and Microsoft client lifecycles. Record source links,
   access dates, Windows editions/versions, rationale, and the next review
   trigger in README's support policy. Use the primary sources referenced by
   [FEATURE_MATRIX.md](../FEATURE_MATRIX.md#references) as starting points;
   an earlier PR's findings alone do not constitute a new lifecycle check.
2. Compare the matrix with the candidate's build scripts, both Android minSdk
   values, NDK API level, and all three workflows. Correct any drift and run
   affected checks. Record actual Apple simulator/runtime, host OS and
   architecture, Android emulator API/ABI, and Windows runner image/version.
   Resolve execution gaps by adding coverage or explicitly recording their
   accepted limits; do not describe deployment-target compilation as an
   execution test of the minimum OS.
3. Run regular CI and the release workflow in `workflow_dispatch` mode for
   the candidate version. Inspect the produced XCFramework slice metadata
   and deployment minimums, AAR manifest minimum and native ABI entries, and
   Windows binary architecture/package contents against this table. Record
   the exact asset names and SHA-256 digests, commit SHA, and successful run
   URLs. Do not substitute existing v0.4.0 assets for candidate artifacts.
4. Update README and ROADMAP to reference the completed record and settled
   release-time values. Keep historical changelog entries unchanged. Complete
   #78 after the lifecycle recheck, and record the candidate evidence and
   explicit dispositions for remaining verification limits under #77.
5. After publication, verify checksums and run the published-release consumer
   workflow for that version. Attach its run URL and confirm that the
   published assets match the candidate record; investigate any difference
   before closing #77.

| Final release record | Status |
| --- | --- |
| Candidate version and full commit SHA | `1.0.0`, `c90f5ddd8a61e52a39291afafd02c26a043c75c0`; candidate run [49176396981](https://github.com/ProjectFlora/NativeOIDC/actions/runs/49176396981) (2026-12-14, `publish: false`); [inspection record](#candidate-100-inspection-record) |
| Lifecycle/reach sources, checked date, and final OS decisions | Final check 2026-12-14 against release candidate `c90f5dd` (#78): [Minimum OS support policy](../README.md#minimum-os-support-policy); Android reach recorded from secondary data under a maintainer-approved deviation (evidence gap recorded) |
| Actual CI host/runtime versions and successful regular CI run | Regular CI [49176284598](https://github.com/ProjectFlora/NativeOIDC/actions/runs/49176284598) succeeded on the candidate (including the Windows 11 client consumers job); candidate run host/runtime versions in the [inspection record](#candidate-100-inspection-record) |
| Candidate release workflow run and consumer results | Run [49176396981](https://github.com/ProjectFlora/NativeOIDC/actions/runs/49176396981) succeeded: all build, consumer, and validation jobs passed; the publish jobs were skipped (`publish: false`); [inspection record](#candidate-100-inspection-record) |
| Inspected asset names, SHA-256 digests, targets, and minimums | Recorded in the [inspection record](#candidate-100-inspection-record); all assets match the matrix (slices, deployment minimums, minSdk, ABIs, architecture), no drift |
| Execution gaps and explicit release-time dispositions | Recorded in the [inspection record](#candidate-100-inspection-record) |
| Final confirmation date and next review trigger | 2026-12-14 (#78); [review triggers](../README.md#minimum-os-support-policy) |
| Published release checksums and consumer workflow run | v1.0.0 published 2026-12-14: all four assets match the release SHA256SUMS; published-release consumer validation run [49231492643](https://github.com/ProjectFlora/NativeOIDC/actions/runs/49231492643) succeeded, including the SPM consumer and the Maven Central consumer; the post-publication record below reconciles every difference against the candidate baseline |

Recheck Windows client support at every release. Recheck the whole matrix
immediately before 1.0.0, against the release candidate, and whenever a
lifecycle change, native dependency, toolchain, or runner change may
invalidate a minimum or its verification; the
[review triggers](../README.md#minimum-os-support-policy) recorded with the
rechecks list these changes.

## Candidate 1.0.0 inspection record

Inspected on 2026-12-14 (#77). Candidate: version `1.0.0`, commit
`c90f5ddd8a61e52a39291afafd02c26a043c75c0`. Candidate run
[49176396981](https://github.com/ProjectFlora/NativeOIDC/actions/runs/49176396981)
(dispatched from main on 2026-12-13T23:04Z, `publish: false`): all build,
consumer, and validation jobs succeeded; the publish jobs were skipped.
Regular CI on the same commit:
[49176284598](https://github.com/ProjectFlora/NativeOIDC/actions/runs/49176284598)
(succeeded; the job selection skipped the Android and Apple package jobs for
this diff).

### Assets

Downloaded from the candidate run's workflow artifacts on 2026-12-14 (14-day
retention; the publish run rebuilds from `main` at dispatch time, whose
source SHA the post-publication checks below record) and inspected against
the matrix above. The artifact names are the release asset names. No drift
from the matrix was found.

| Asset | SHA-256 | Inspected contents |
| --- | --- | --- |
| `NativeOIDC-Apple-1.0.0.zip` | `adba570f0e9e54b3aee264592ff44b69ecb7528cfb4aad6bf2fb75abebae3def` | XCFramework slices `ios-arm64` (platform IOS, minos 18.0), `ios-arm64-simulator` (platform IOSSIMULATOR, minos 18.0), `macos-arm64_x86_64` (universal; arm64 and x86_64 both minos 15.0, checked with `vtool` on extracted objects); generated Swift API and the platform adapters in `Swift/`; LICENSE, THIRD_PARTY_LICENSES.txt, the Rust standard-library copyright notice, and README |
| `native-oidc-android-1.0.0.aar` | `4a44843156f5de1122c4b1fc20edc769be95301dced0f1f97a85dec36cef8577` | `AndroidManifest.xml` with `minSdkVersion="28"`, package `net.projectflora.nativeoidc`; `jni/arm64-v8a/libnative_oidc.so` (ELF aarch64) and `jni/x86_64/libnative_oidc.so` (ELF x86-64); `classes.jar` with the adapter classes and the generated UniFFI API |
| `native-oidc-windows-1.0.0.zip` | `2cbf5b305a27d424524d286abbd780bf70d89d22de9682f019d827938d006792` | `native_oidc.dll` (PE32+ x86-64), import library, C header, .NET wrapper (`NativeOidcWindows.cs`/`.csproj`), license notices |
| `NativeOIDC-Docs-1.0.0.zip` | `1415373ed1aba8b891fff0a04054ffc51f37f57dcd100bb11a244038b3e0969e` | README naming version `1.0.0`, commit `c90f5ddd8a61e52a39291afafd02c26a043c75c0`, and rustc 1.100.0; the documentation set and the repository snapshot of that commit (304 files) |

The candidate run's `Package.swift` artifact (from the "Prepare and validate
release Package.swift" job) points its binary target at
`v1.0.0/NativeOIDC-Apple-1.0.0.zip` with checksum
`adba570f0e9e54b3aee264592ff44b69ecb7528cfb4aad6bf2fb75abebae3def`, matching
the candidate Apple archive. The release commit's `Package.swift` and the
published-release SPM consumer are confirmed after publication.

### Execution environments

From the candidate run's job logs (2026-12-13/14) and the regular CI run
above:

- Rust toolchain: 1.100.0 (0ef1bc386 2026-11-09)
- Apple build/tests and release consumer: macOS 27.0.1 (26A434), image
  `xcode-27-arm64` (20261123.0387.2), arm64, Xcode 27.2.0 (27B52); the iOS
  flow ran on the iOS 27.2 simulator runtime. The consumer smoke test runs
  on macOS with the macOS slice. A separate check links the
  `arm64-apple-ios18.0.0-simulator` slice
- Apple iOS 18 minimum check: macOS 26.7.3 (25G342), image `macos-26-arm64`,
  arm64, Xcode 26.6.0 (17F113), iOS 18.6 simulator runtime
  (`SimRuntime.iOS-18-6`)
- Android build/tests and release consumer: ubuntu-26.04, NDK 27.2.12479018,
  emulator API 28 `google_apis_playstore` x86_64
- Windows build/tests and release consumers: Windows Server 2025 (10.0.26100),
  image `windows-2025-vs2026`, MSVC x64; the consumer process and OS are X64
- Windows 11 client consumers (regular CI, x64 under emulation): Microsoft
  Windows 11 Enterprise (10.0.26200), image `windows-11-vs2026-arm64`
  (20261207.238.1)

### Execution gaps and release-time dispositions

These are the gaps the matrix above already documents; they are recorded here
as the release-time dispositions for this candidate. None is treated as
verified execution on the minimum OS or on client hardware:

- No physical iOS device execution; simulator only (accepted, documented)
- Android execution is the x86_64 API 28 emulator; the arm64-v8a library
  ships in the AAR but was not executed on an arm64 device (accepted,
  documented)
- The Windows release consumers run on Windows Server 2025 x64, not a
  supported client edition; client-edition coverage is the regular CI's
  Windows 11 client consumers job (x64 under emulation), which passed on the
  candidate tree (run 49176284598); there is no native ARM64 target (accepted,
  documented)
- The real system-browser flow is not automated; the manual per-release
  verification runs before the publish run
- The SPM consumer runs on macOS with the macOS slice; a separate check
  builds against the iOS simulator slice without running it. Execution on
  iOS itself is not verified (accepted, documented)
- Post-publication checks completed 2026-12-14. The publish run
  [49226726211](https://github.com/ProjectFlora/NativeOIDC/actions/runs/49226726211)
  dispatched from `main` source
  `b6881bafa90d45bf79c071348e7af7f3ee74627e`, recorded alongside the
  candidate SHA `c90f5ddd8a61e52a39291afafd02c26a043c75c0` in #77 before
  dispatch; the pre-publish OS check was rerun against that source
  (documentation-only diff; every floor kept, recorded in #77). The run
  created the release commit
  `3c87340c4b8f56d3b28dfdfb86a6510460c78b09` on top of that source,
  changing only `Package.swift`, and tagged it `v1.0.0`; its binary target
  URL and checksum match the published Apple archive
  (`adba570f0e9e54b3aee264592ff44b69ecb7528cfb4aad6bf2fb75abebae3def`).
  All four published assets match the release `SHA256SUMS`. Against the
  candidate baseline above: the Apple archive and the AAR are
  byte-identical; the published Windows archive differs only in the PE
  time-date stamp and the PDB debug metadata (GUID and age) — 24 bytes,
  with the `.text` section and every other section byte-identical; the
  published documentation set differs only in the commit line (naming the
  publish source `b6881ba…`, by design, since the documentation build
  embeds the dispatched source commit) and the repository snapshot's
  documentation changes, with every other file identical. The
  published-release consumer validation run
  [49231492643](https://github.com/ProjectFlora/NativeOIDC/actions/runs/49231492643)
  succeeded, including the SPM consumer and the Maven Central Android
  consumer. The Maven Central publication was verified directly: the AAR
  is byte-identical to the release asset, with the POM and Gradle module
  metadata published for
  `net.project-flora.nativeoidc:native-oidc-android:1.0.0`
