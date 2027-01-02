# Documentation

NativeOIDC is an independent project by ProjectFlora. It is not affiliated
with, endorsed by, or sponsored by the OpenID Foundation or the AppAuth
projects (AppAuth-iOS, AppAuth-Android). OpenID is a trademark of the OpenID
Foundation.

Start with the [shared user guide](user-guide.md) for the authentication-state
lifecycle, storage, cancellation, errors, and logout policy. The
[public API coverage matrix](api-coverage.md) identifies the operations exposed
by each language and the examples and checks available today.

| Audience | Installation and current usage | Remaining guide work |
| --- | --- | --- |
| Swift: iOS/iPadOS and macOS | [XCFramework installation](swift-xcframework.md), [Swift user guide](swift-guide.md), [Apple adapters](../README.md#apple-adapters) | — |
| Kotlin: Android | [Kotlin/Android user guide](kotlin-guide.md), [Android adapter](../README.md#android-adapter) | — |
| C++: Windows | [Windows C++ user guide](windows-cpp-guide.md), [Windows usage](../native/windows/README.md), [ABI reference](windows-api.md) | — |
| .NET: Windows | [Windows .NET user guide](windows-dotnet-guide.md), [Windows usage](../native/windows/README.md#net-interop), [wrapper contract](windows-api.md#net-wrapper) | — |
| Rust | [Manual authorization example](../examples/manual_authorization.rs), API reference below | [Coverage matrix](api-coverage.md) |
| Store authors: any platform | [State store guide](state-store-guide.md), [Windows store reference](windows-api.md#host-supplied-state-store) | — |

Each language has a complete user guide, from installation to sign-out, with
examples that are checked against the release packages; the guides state what
those checks do not cover, such as live identity providers and physical
devices. Each release after v0.8.0 publishes this documentation as a
version-matched set (see [API reference](#api-reference)). Apple and
Android public APIs target Swift and Kotlin only; Objective-C and Java hosts
should use an app-side wrapper, as described in the
[Swift guide](swift-guide.md#objective-c-interoperability) (Objective-C) or the
shared user guide for Java/Kotlin ([user-guide.md](user-guide.md)).

## Sample apps

Each sample is a standalone app that uses a published SDK release, not the
repository sources. It takes the issuer, client ID, redirect URI, and scopes
as settings (in the app's UI, or on the command line on Windows), runs the authorization code flow with PKCE in the system
browser, receives the callback, and shows the result. Every sample also runs
against a local mock provider, so you can try the flow before registering a
client with your own provider. No sample contains a client secret or other
credentials.

| Platform | Sample | Browser and callback |
| --- | --- | --- |
| iOS/iPadOS (Swift) | [`samples/ios/`](../samples/ios/README.md) | `ASWebAuthenticationSession`, custom URL scheme |
| macOS (Swift) | [`samples/macos/`](../samples/macos/README.md) | Default browser, IPv4 loopback |
| Android (Kotlin) | [`samples/android/`](../samples/android/README.md) | Custom Tab, custom URL scheme |
| Windows (C++ and .NET) | [`samples/windows/`](../samples/windows/README.md) | Default browser, IPv4 loopback |

Each sample's README gives the SDK version it uses, how to register the
callback, how to build and launch it, how cancellation and errors are handled,
and the environment it was verified in. CI does not build the samples; a
maintainer updates them to each new release (see the
[release procedure](releasing.md#update-the-sample-apps)).

## API reference

The references for Rust, Swift, Kotlin, and .NET are published at
[projectflora.github.io/NativeOIDC](https://projectflora.github.io/NativeOIDC/).
The site is rebuilt when a push to `main` changes one of its sources, and its
landing page names the version and commit it was built from. It can describe
changes that are not released yet; the documentation ZIP below always matches
its release. [API reference site](api-references.md) explains what the site
covers and how it is built.

To read the Rust reference offline, run
`cargo doc --locked --no-deps --open` from the repository. The crate index
is `target/doc/native_oidc/index.html`; its `ffi` module documents the UniFFI
types and functions used by Swift and Kotlin. The source API names in that
reference are Rust names; use the generated bindings from the same release
for Swift/Kotlin spelling and signatures.

Each release after v0.8.0 publishes `NativeOIDC-Docs-<version>.zip`, built
from the release's commit: this index and every file it links (the guides,
the coverage matrix, the references, the header, the wrapper, and the
examples, at their repository paths under `repo/`), and the Rust API
reference under `rust-api/`. After unzipping, start at
`NativeOIDC-Docs-<version>/README.md`, which names the version and the full
commit SHA and lists every file; relative links work inside the unzipped
directory. Verify the archive with the release's `SHA256SUMS`. Releases up
to v0.8.0 published the Rust API reference alone, as
`NativeOIDC-API-Docs-<version>.zip`.

The Rust API reference in the ZIP is built on Linux, so it excludes the
Windows module, which the site includes.
The [Windows ABI and .NET reference](windows-api.md), the
[C header](../native/windows/include/native_oidc_windows.h), and the
[C# wrapper](../native/windows/dotnet/NativeOidcWindows.cs) cover that public
surface without requiring Windows rustdoc. A local Windows `cargo doc` also
includes the Windows Rust module.

## Version and verification policy

Repository documentation describes the source revision being read. Use the
matching tag when installing a published release: current main's OS minimums,
API additions, and packaging fixes may postdate that release. See the
[support matrix](support-matrix.md) and [release downloads](../README.md#download-and-verify-v120).
Swift Package Manager is available from v0.5.0
([#82](https://github.com/ProjectFlora/NativeOIDC/issues/82)). Maven Central
is available from v0.7.0
([#81](https://github.com/ProjectFlora/NativeOIDC/issues/81)); earlier
versions use the documented GitHub Release installation for Android.

Maintainers publishing a version follow the [release procedure](releasing.md),
which includes the manual
[real system-browser verification](real-browser-verification.md) on macOS
and Windows. Pull request and `main` CI runs only the jobs a change can
affect; the [CI job selection](ci-job-selection.md) lists the rules.
The UniFFI version decision and the dependency security audit are recorded
in [dependency maintenance](dependency-maintenance.md).

Build checks, mock-provider tests, and real-provider/device verification are
different kinds of evidence. Consult the [coverage matrix](api-coverage.md)
and [interoperability limits](live-idp-interoperability.md) before treating an
example or CI fixture as a compatibility guarantee. The
[coverage reports](coverage-report.md) explain the Codecov coverage reports
the CI produces, and the job-summary tables and raw LCOV it keeps as
fallbacks. The
[test analytics](test-analytics.md) page records which CI test suites upload
their JUnit reports to Codecov Test Analytics and where to inspect them. The
[OIDC platform evaluation](oidc-platform-evaluation.md) records, for v0.9.0,
the feature coverage per environment, the differences from the
specifications, the release each follow-up belongs to, and which of them
v0.10.0 and v0.11.0 closed. The
[keyring-core state store evaluation](keyring-core-evaluation.md) records the
prototype and per-platform results for an optional official state store built
on the keyring-core ecosystem (#493), and its recommendation. The
[naming audit](naming-audit.md) records the names that did not match their
behavior and the release each public rename belongs to. The
[duplication and script responsibility audit](responsibility-audit.md)
records which duplicated code and script responsibilities to change, keep,
or defer, and the issues for the changes. The
[Windows ARM64 trial](windows-arm64-trial.md) records the `aarch64-pc-windows-msvc`
CI trial from #68, its packaging options analysis, and the adopt decision
with its follow-up issue.

## Implementation specifications

- [Loopback callback listener](loopback-callback.md): the shared behavior of
  the Windows (Rust) and macOS (Swift) loopback listeners, where each item is
  implemented and tested, the known differences between them, and the
  iOS/iPadOS and Android redirect matching rules.
