# NativeOIDC

Rust client library for OAuth 2.0 and OpenID Connect for native apps. Its
feature scope was planned by comparison with
[AppAuth-iOS](https://github.com/openid/AppAuth-iOS) and
[AppAuth-Android](https://github.com/openid/AppAuth-Android), which serve as
reference implementations only (see [FEATURE_MATRIX.md](FEATURE_MATRIX.md)).

NativeOIDC is an independent project by ProjectFlora. It is not affiliated
with, endorsed by, or sponsored by the OpenID Foundation or the AppAuth
projects (AppAuth-iOS, AppAuth-Android). OpenID is a trademark of the OpenID
Foundation. Up to v0.6.0 the project was named AppAuth-Rust; see
[Migrating from AppAuth-Rust](#migrating-from-appauth-rust).

See the [documentation index](docs/README.md) for platform installation guides,
the shared authentication-state lifecycle, and public API coverage by language.
To try sign-in with a published release before you integrate it, start from
the [sample apps](docs/README.md#sample-apps) for iOS/iPadOS, macOS, Android,
and Windows.

## Initial scope

- Implement a shared Rust core for native applications.
- Expose the core to iOS/iPadOS and macOS through thin Swift adapters, and to
  Android through a thin Kotlin adapter generated with UniFFI. Keep browser
  launch and redirect lifecycle in these adapters.
- Start with Authorization Code + PKCE, authorization server discovery or
  explicit endpoint configuration, authorization code exchange, and token
  refresh.
- Include OpenID Connect ID Token validation in the initial release.
- Include OIDC end-session and dynamic client registration for public clients.
- Support optional OAuth 2.0 Token Revocation endpoints for public clients.
- Allow additional authorization and token request parameters.
- Preserve unrecognized response parameters as opaque values without
  interpreting provider-specific semantics.
- Model authentication state in the Rust core and make it serializable; host
  applications are responsible for persistence and encryption. A host can
  optionally supply a store that the core calls to load, save, and delete the
  state; the library ships no persistent storage.
- Expose explicit cancellation for in-flight operations, distinguish it from
  authorization-server errors, and propagate it to active work where the
  platform and transport allow.
- Use an asynchronous HTTP transport abstraction, with a Rust `reqwest`
  implementation by default and the option for native adapters to provide
  their own transport. Rust callers provide the Tokio runtime used by the
  default transport. The supplied Swift/Kotlin HTTP transports disable platform
  HTTP caching; JWKS caching and freshness are handled by the Rust core. The
  supplied transports also bound every request with a 60-second overall
  deadline, from dispatch through reading the complete response body; a
  response that does not complete in time fails with the platform's transport
  failure, and a host that needs a different bound supplies a custom
  transport.
- Use the external browser for authorization; do not embed the flow in a
  WebView.
- Keep OAuth/OIDC protocol handling in the shared Rust core.

## Support baseline

| Platform | Minimum | Initial-release support |
| --- | --- | --- |
| iOS / iPadOS | 18 | Rust core and native authorization adapter |
| macOS | 15 | Rust core and native authorization adapter |
| Android | API 28 (Android 9) | Rust core and native authorization adapter |
| Windows | Microsoft-supported Windows 11 client versions; reviewed each release | Rust core and desktop authorization adapter |
| tvOS | Not applicable | Deferred |

These are the planned 1.0.0 minimums. They were decided on 2026-11-12, and a
preliminary recheck against Apple's security releases, the Android Security
Bulletin and device distribution, and Microsoft's Windows 11 lifecycle on
2026-12-13 changed no floor. The final check against the release candidate
`c90f5dd` (2026-12-14) kept every floor and is recorded in
[#78](https://github.com/ProjectFlora/NativeOIDC/issues/78). The Apple minimums follow the oldest
security-updated generations. Android API 28 was the highest floor that still
reached at least 95% of active devices in Google's October 2026 distribution
data as recorded with the 2026-11-12 decision (97.1%; API 34 reached only
56.4%); the final check additionally records October 2026 secondary reach
data (apilevels.com, API 28+ 98.2%) because no dated Play distribution
snapshot could be retrieved, an approved deviation recorded in the policy.
The sources, the dated findings, and the evidence gap are in the
[minimum OS support policy](#minimum-os-support-policy).

## Redirect policy

- **iOS / iPadOS:** Prefer verified HTTPS redirects; allow a custom URI scheme
  fallback. HTTPS callbacks through `ASWebAuthenticationSession` require
  iOS 17.4+ and `webcredentials` domain association.
- **Android:** Prefer verified Android App Links; allow a custom URI scheme
  fallback. App Links require API 23+ and domain association.
- **macOS:** Use an HTTP loopback redirect on a dynamically allocated port,
  bound only to the loopback interface.
- **Windows:** Use the external browser and an HTTP loopback redirect, bound
  only to the loopback interface.

## Authorization callback lifecycle

- Native adapters own browser launch and callback delivery. Register the
  callback handler or start the loopback listener before launching the external
  browser. A loopback listener is per authorization operation and binds only
  to the loopback interface.
- Ignore callbacks that do not target the active operation's registered
  redirect. For loopback requests to an unexpected path, return 404 and keep
  waiting.
- A callback to the registered redirect is terminal for the listener. Validate
  the exact redirect and state; malformed or duplicate parameters, a missing
  or mismatched state, conflicting `code` and `error`, or neither result is an
  invalid authorization response. A matching OAuth error is returned as an
  authorization-server error. Stop the listener before code exchange; ignore
  any later callback.
- Explicit cancellation and user dismissal of the authorization session
  return the distinct `Cancelled` result when reported by the platform.
  Cancellation is idempotent, stops listeners and active work, and dismisses
  the browser session where the platform permits. Platform launch or listener
  failures are surfaced as platform errors, not authorization-server errors.
- Do not impose an implicit authorization timeout. The host application owns
  timeout policy and cancels through the operation's cancellation handle.

## End-session / logout

- Use the discovered `end_session_endpoint` or configure one explicitly; it
  must use HTTPS. Providers without an end-session endpoint cannot use this
  flow.
- Build an RP-Initiated Logout URL with the client ID, optional ID Token hint,
  and optional post-logout redirect URI. When a redirect URI is supplied, the
  core generates state and validates the registered callback URI and returned
  state.
- The host application launches the external browser and handles its lifecycle.

## Token revocation

- Use the discovered `revocation_endpoint` or configure one explicitly; it
  must use HTTPS. An explicitly configured endpoint may also use loopback
  HTTP (`127.0.0.0/8`, `::1`, `localhost`), as the token endpoint can.
  Providers without this optional endpoint cannot use revocation.
- Call `revoke_token` explicitly with an access or refresh token and the
  public client ID. The request never includes a client secret; callers may
  provide the optional `access_token` or `refresh_token` type hint.
- HTTP 200 completes the operation, including for an already-invalid token;
  its body is ignored as required by RFC 7009. Other status codes do not confirm
  revocation. Valid OAuth error objects on HTTP 400/401 are returned as
  authorization-server errors; malformed/ambiguous bodies and other statuses
  remain HTTP errors. HTTP 503 remains observable even with an OAuth-shaped
  body. Transport failures and explicit cancellation are also returned without
  changing local authentication state. The API does not expose Retry-After or
  retry automatically; the host owns retry policy.
- Revocation is distinct from RP-Initiated Logout and local state deletion.
  The host application must delete its local authentication state regardless
  of a revocation request's success, failure, or cancellation. It owns retry
  policy for transient failures.
- Swift and Kotlin receive this operation through the UniFFI API. The Windows
  C ABI exposes token revocation through a blocking worker-thread API.

## Dynamic client registration

- Use the discovered `registration_endpoint` or configure one explicitly; it
  must use HTTPS. The request registers a native public client with Authorization
  Code and refresh-token grants and `token_endpoint_auth_method=none`.
- A host may provide an initial access token for a protected registration
  endpoint per request; the library does not embed one.
- The response exposes only the client ID. Responses containing a client secret
  or specifying a non-native/confidential client are rejected.

## OpenID Connect ID Token validation

- Authorization requests containing `openid` require an issuer and `jwks_uri`
  from discovery or `with_id_token_validation`. The code exchange rejects
  missing ID Tokens and verifies any returned ID Token before exposing it.
- Only RS256 and ES256 signatures are accepted. Issuer, audience, subject,
  expiry, issued-at time, authorized party, and the request nonce are checked;
  time checks allow 60 seconds of clock skew.
- JWKS responses follow their `Cache-Control` directives with a maximum
  300-second cache lifetime. An unknown `kid` triggers one JWKS refresh when a
  cached set was used. Refresh responses that include a new ID Token are also
  verified before authentication state is updated.
- Create state with `AuthorizationSession::authentication_state` after code
  exchange so the request nonce is persisted and checked on refresh. The
  returned serializable state contains tokens and nonce; the host application
  remains responsible for secure storage and encryption.
- Optionally, implement `AuthenticationStateStore` and use `StoredSession` to
  restore the state, save it after every refresh, and delete it on local
  sign-out. A refresh that finishes late cannot bring back deleted state. The
  host still chooses and secures the store; `InMemoryStateStore` is for tests
  and does not persist anything.

## Native bindings

- The public API for Apple and Android targets Swift and Kotlin only. UniFFI
  generates those two languages, and the platform adapters expose their
  central operations as Swift `async` and Kotlin `suspend` with cancellation
  and error handling built around those idioms. Objective-C and Java
  applications have no library-provided entry point: place a small Swift or
  Kotlin wrapper (binding class) in the app, for example a Swift `@objc`
  class with completion handlers, or a Kotlin function returning a
  `CompletableFuture` or accepting a callback. Windows hosts use the C ABI
  (C++ and .NET) and are unaffected. The decision and rationale are recorded
  in [ROADMAP.md](ROADMAP.md)
  ([#144](https://github.com/ProjectFlora/NativeOIDC/issues/144)); the
  [shared user guide](docs/user-guide.md#supported-application-languages)
  describes the wrapper approach.
- The UniFFI 0.33.0 API is exposed through `native_oidc::ffi`. Generate Swift
  and Kotlin source with `scripts/generate-bindings.sh`; generated sources go
  under `target/uniffi` by default and should not be hand-edited.
- Native callers provide a `NativeHttpTransport` implementation. It must not
  follow redirects and receives the shared cancellation handle for every
  request. The Rust `ReqwestTransport` remains available to Rust callers that
  provide a Tokio runtime.
- Windows desktop applications use the C ABI in `native/windows/include` for
  authorization, token refresh, OIDC end-session, and token revocation. The ABI
  is callable from C++ and from .NET through P/Invoke; see
  [`native/windows/README.md`](native/windows/README.md), the
  [Windows C++ user guide](docs/windows-cpp-guide.md), and the
  [Windows .NET user guide](docs/windows-dotnet-guide.md).
- The [API reference site](https://projectflora.github.io/NativeOIDC/) covers
  Rust, Swift, Kotlin, and .NET, and follows `main`; see
  [docs/api-references.md](docs/api-references.md).
- Generate the public Rust API reference locally with
  `cargo doc --locked --no-deps`; the HTML output is written to
  `target/doc/native_oidc/index.html`.
- `examples/manual_authorization.rs` shows the shared Rust-core flow. It prints
  the authorization URL and asks the caller to paste the redirect URL; native
  applications should use the platform adapters for browser launch and
  callback delivery. Check the example with
  `cargo check --locked --example manual_authorization`.

The crate is not published on crates.io. Binary distribution uses versioned
GitHub Releases on all platforms. The package-channel evaluation recorded in
[docs/distribution-channels.md](docs/distribution-channels.md) (issue #44)
adopts Maven Central for Android, Swift Package Manager for Apple, and NuGet
for the Windows .NET wrapper, with the GitHub Release assets remaining the
fallback channel. Swift Package Manager is
available from v0.5.0 ([#82](https://github.com/ProjectFlora/NativeOIDC/issues/82));
Maven Central is available from v0.7.0
([#81](https://github.com/ProjectFlora/NativeOIDC/issues/81)); the
[`NativeOIDC` NuGet package](https://www.nuget.org/packages/NativeOIDC)
starts at the first release published through the NuGet channel
([#469](https://github.com/ProjectFlora/NativeOIDC/issues/469), see
[docs/releasing.md](docs/releasing.md#publishing-to-nuget)). Carthage
was evaluated and declined. The published [v0.1.0 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v0.1.0) contains the
Apple XCFramework, Android AAR, API reference, and checksums; it predates the
Windows adapter. The published [v0.2.0 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v0.2.0) adds the Windows DLL/C ABI package with
C/C++ and .NET interop files. The published [v0.3.0 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v0.3.0)
adds token revocation to the Rust, UniFFI, and Windows C ABI public-client
APIs. The published [v0.4.0 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v0.4.0)
adds token refresh and OIDC end-session to the Windows C ABI and .NET
wrapper. The published [v0.5.0 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v0.5.0)
is the first release distributed through Swift Package Manager. The published
[v0.6.0 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v0.6.0)
was uploaded to Maven Central, but the upload failed Maven Central's signature
validation and was never published
([#131](https://github.com/ProjectFlora/NativeOIDC/issues/131)). The published
[v0.7.0 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v0.7.0)
renames the project to NativeOIDC and is the first release whose Android
library is published to Maven Central. The published
[v0.7.1 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v0.7.1)
ships this project's license and the third-party license notices in every
release package. The published
[v0.8.0 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v0.8.0)
upgrades `jsonwebtoken` past GHSA-h395-gr6q-cpjc, makes OIDC discovery and
dynamic client registration honor cancellation even when the transport does
not, and accepts loopback HTTP revocation endpoints. The published
[v0.9.0 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v0.9.0)
publishes the complete, version-matched documentation set with the Swift,
Kotlin, Windows C++, and Windows .NET guides, makes the Android adapter use
the custom-scheme fallback instead of failing when an App Link is set on
API 28–30, and publishes the exact GitHub Release AAR to Maven Central. The
published
[v0.10.0 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v0.10.0)
ships the pre-1.0 protocol and API changes: it exposes the validated ID Token
claims on every surface, checks refreshed ID Tokens and the authorization
response `iss`, rejects untrusted additional ID Token audiences, accepts issuer
identifiers without a path, and renames public API whose names did not match
their behavior (see the
[migration notes](docs/user-guide.md#migrating-from-v090)). The published
[v0.11.0 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v0.11.0)
adds the `max_age` request parameter with the `auth_time` check, lets
explicitly configured endpoints require the authorization response `iss`,
redacts secrets in the Swift and Kotlin string forms, bounds the macOS
loopback listener's connections, and builds the Swift package in the Swift 6
language mode (see the
[migration notes](docs/user-guide.md#migrating-from-v0100)). The published
[v0.12.0 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v0.12.0)
bounds every request through the supplied HTTP transports with a 60-second
deadline, rejects duplicate additional parameter names in the Windows
authorize request, and reads a registration error body only from a 400 or
401 response (see the
[migration notes](docs/user-guide.md#migrating-from-v0110)). The
[v1.0.0 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v1.0.0)
is the first stable release and ends the 0.x pre-1.0 series: it adds,
removes, or renames no public name and changes no behavior over v0.12.0 (see
`CHANGELOG.md`). The
[v1.0.1 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v1.0.1)
is a patch after it: the Windows adapter validates local input before
discovery in the refresh, revoke, and redirect-URI template operations, and
client registration response bodies with duplicate JSON member names are
rejected, with no other change over v1.0.0. The
[v1.1.0 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v1.1.0)
adds the optional `logout_hint` and `ui_locales` end-session parameters,
accepts IPv6 loopback redirect templates (`http://[::1]/...`) on macOS and
Windows, and ships a native ARM64 Windows package; existing callers need no
change (see `CHANGELOG.md`). The
[v1.2.0 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v1.2.0)
adds an optional store interface for the authentication state on every public
surface, loads the signing keys before a refresh sends the refresh token, and
is the first release that the workflow publishes to NuGet; existing callers
need no source change (see `CHANGELOG.md`).
The release workflow is dispatched manually with a SemVer version that matches
the crate version. A run without `publish` validates and packages a release
candidate. A `publish` run must be dispatched from `main`: it writes the Apple
archive's URL and SHA-256 checksum into `Package.swift` as a release commit on
top of that `main` commit, tags it, and publishes the assets and SHA-256
checksums. See [Releasing](docs/releasing.md) for the maintainer procedure. Releases before 1.0.0 are pre-1.0 and may have
documented interoperability or support-policy gaps; see `CHANGELOG.md` and
`ROADMAP.md`.

## Migrating from AppAuth-Rust

The project was named AppAuth-Rust up to v0.6.0 and is named NativeOIDC from
v0.7.0 ([#146](https://github.com/ProjectFlora/NativeOIDC/issues/146)). The
API and behavior are unchanged by the rename, and serialized authentication
state stays compatible; only the names below change. Releases v0.1.0 through
v0.6.0 keep their original names and asset file names. The Android library
was never published to Maven Central under the former coordinates and will
not be. GitHub redirects the former repository URL, but update it anyway.
SPM consumers pinning v0.6.0 on the former URL are checked by the
`legacy_spm` job in the release consumer validation workflow, which
resolves the tag, downloads the binary artifact through GitHub's
redirect, and builds for macOS and the iOS simulator on a clean runner.
Its first run of the job
([44411052452](https://github.com/ProjectFlora/NativeOIDC/actions/runs/44411052452/job/135178975314))
passed every step, confirming that the former URL works end-to-end for
SPM consumers ([#154](https://github.com/ProjectFlora/NativeOIDC/issues/154)).

| Item | Up to v0.6.0 (AppAuth-Rust) | From v0.7.0 (NativeOIDC) |
| --- | --- | --- |
| Repository and SPM package URL | `https://github.com/ProjectFlora/AppAuth-Rust` | `https://github.com/ProjectFlora/NativeOIDC` |
| SPM product and Swift module | `AppAuthRust` (`import AppAuthRust`) | `NativeOIDC` (`import NativeOIDC`) |
| Apple release archive | `AppAuthRust-Apple-X.Y.Z.zip` with `AppAuthRust.xcframework` and `appauth_rust.swift` | `NativeOIDC-Apple-X.Y.Z.zip` with `NativeOIDC.xcframework` and `native_oidc.swift` |
| Android Maven coordinates | `net.project-flora.appauth:appauth-rust-android` (never published) | `net.project-flora.nativeoidc:native-oidc-android` |
| Android release AAR | `appauth-rust-android-X.Y.Z.aar` | `native-oidc-android-X.Y.Z.aar` |
| Kotlin packages | `net.projectflora.appauth`, `uniffi.appauth_rust` | `net.projectflora.nativeoidc`, `uniffi.native_oidc` |
| Android callback activity in the app manifest | `net.projectflora.appauth.AndroidAuthorizationCallbackActivity` | `net.projectflora.nativeoidc.AndroidAuthorizationCallbackActivity` |
| Windows release archive | `appauth-rust-windows-X.Y.Z.zip` | `native-oidc-windows-X.Y.Z.zip` |
| Windows DLL and import library | `appauth_rust.dll`, `appauth_rust.dll.lib` | `native_oidc.dll`, `native_oidc.dll.lib` |
| C header and identifiers | `appauth_windows.h`; `appauth_windows_*`, `APPAUTH_WINDOWS_*`, `AppAuthWindows*` | `native_oidc_windows.h`; `native_oidc_windows_*`, `NATIVE_OIDC_WINDOWS_*`, `NativeOidcWindows*` |
| .NET wrapper | `ProjectFlora.AppAuthRust.AppAuthWindows` in `AppAuthWindows.cs` | `ProjectFlora.NativeOidc.NativeOidcWindows` in `NativeOidcWindows.cs` |
| Rust crate | `appauth-rust` (`appauth_rust`) | `native-oidc` (`native_oidc`) |

For SPM, change the package URL and the product name together, for example
`.product(name: "NativeOIDC", package: "NativeOIDC")`. Because the 0.x minor
release is breaking, `.upToNextMinor(from: "0.6.0")` does not move to v0.7.0
on its own.

## Download and verify v1.2.0

The v1.2.0 links below work once the release workflow publishes v1.2.0
([#494](https://github.com/ProjectFlora/NativeOIDC/issues/494) tracks it).
Until then, download the latest published release,
[v1.1.0](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v1.1.0), and
replace `1.2.0` with `1.1.0` in the asset names. v1.1.0 has no NuGet package.

The following versioned assets are available from GitHub Releases, independently
of the temporary CI validation artifacts:

| Asset | Download |
| --- | --- |
| Apple XCFramework and generated Swift API | [NativeOIDC-Apple-1.2.0.zip](https://github.com/ProjectFlora/NativeOIDC/releases/download/v1.2.0/NativeOIDC-Apple-1.2.0.zip) |
| Android AAR | [native-oidc-android-1.2.0.aar](https://github.com/ProjectFlora/NativeOIDC/releases/download/v1.2.0/native-oidc-android-1.2.0.aar) |
| Windows x64 DLL/C ABI and C++/.NET interop files | [native-oidc-windows-1.2.0.zip](https://github.com/ProjectFlora/NativeOIDC/releases/download/v1.2.0/native-oidc-windows-1.2.0.zip) |
| Windows ARM64 DLL/C ABI and C++/.NET interop files | [native-oidc-windows-arm64-1.2.0.zip](https://github.com/ProjectFlora/NativeOIDC/releases/download/v1.2.0/native-oidc-windows-arm64-1.2.0.zip) |
| Documentation set: guides, references, examples, and the Rust API reference | [NativeOIDC-Docs-1.2.0.zip](https://github.com/ProjectFlora/NativeOIDC/releases/download/v1.2.0/NativeOIDC-Docs-1.2.0.zip) |
| SHA-256 checksums for all five assets | [SHA256SUMS](https://github.com/ProjectFlora/NativeOIDC/releases/download/v1.2.0/SHA256SUMS) |

.NET consumers on Windows have an alternative to the two Windows ZIPs: from
the first release published through the NuGet channel
([#469](https://github.com/ProjectFlora/NativeOIDC/issues/469)), the wrapper
and both native libraries ship as the [`NativeOIDC`](https://www.nuget.org/packages/NativeOIDC)
package on nuget.org, installed with a `PackageReference` instead of a
downloaded and verified ZIP. The ZIPs remain the channel for C and C++
consumers. See [Install from NuGet](docs/windows-dotnet-guide.md#install-from-nuget)
and [docs/releasing.md](docs/releasing.md#publishing-to-nuget).

From v0.9.0, `NativeOIDC-Docs-<version>.zip` replaces
`NativeOIDC-API-Docs-<version>.zip`, which releases up to v0.8.0 publish
with the Rust API reference alone. It is the complete documentation set of
the release: the shared user guide, the public API coverage matrix, the Swift,
Kotlin, Windows C++ and Windows .NET guides, the Rust API reference, the
Windows ABI and
.NET reference with the C header and the C# wrapper, and the examples, all
from the release's commit. Unzip it and open
`NativeOIDC-Docs-<version>/README.md`, which names the version and the full
commit SHA; its links work without a repository checkout.

Download the desired asset and `SHA256SUMS` from the same release. For example,
from the directory containing the Android AAR and checksum file:

```sh
grep -F '  native-oidc-android-1.2.0.aar' SHA256SUMS | shasum -a 256 -c -
```

Use the exact downloaded asset name when verifying another package. GitHub
Release assets are the persistent distribution channel; the CI validation
artifacts expire after 14 days.

## Third-party licenses

The NativeOIDC libraries are licensed under the Apache License, Version 2.0,
and statically include Rust crates under their own licenses (MIT, ISC,
BSD-3-Clause, Unicode-3.0, CDLA-Permissive-2.0, and MPL-2.0 for UniFFI),
plus the Rust standard library. From v0.7.1, every release package carries
this project's `LICENSE` and two notice files:
`THIRD_PARTY_LICENSES.txt`, the notices for those crates with a crates.io
source link for each, followed by the notices of the standard library's
compiler-builtins and libm from the Rust toolchain that built the package;
and `RUST_STANDARD_LIBRARY_COPYRIGHT.html`, that toolchain's own notice
file for the standard library:

| Package | Location |
| --- | --- |
| `NativeOIDC-Apple-<version>.zip` | In `NativeOIDC-Apple/` |
| `native-oidc-android-<version>.aar` (GitHub Release and Maven Central) | In `META-INF/native-oidc/` in `classes.jar`; apps keep them at that path in the APK |
| `native-oidc-windows-<version>.zip` | At the zip root |
| `native-oidc-windows-arm64-<version>.zip` | At the zip root |

An app that ships NativeOIDC distributes these dependencies too, so include
the notices with the app, for example on its open-source licenses screen.

v0.1.0 through v0.7.0 were published without these notices. Their GitHub
Releases now also carry `THIRD_PARTY_LICENSES-<version>.txt` and
`RUST_STANDARD_LIBRARY_COPYRIGHT-<version>.html`, generated afterwards from
each release's `Cargo.lock` and the Rust version that built it; each
release's `SHA256SUMS` is unchanged and does not cover them. The v0.7.0 AAR on Maven Central cannot be
replaced, so use v0.7.1 or later.

A dependency change must keep `cargo deny check licenses` passing: CI fails
when a crate linked into the libraries is not under a license that
[`deny.toml`](deny.toml) allows. See
[docs/releasing.md](docs/releasing.md#license-notices) for how the notices
are generated.

## Release consumer validation

Each release candidate is installed into minimal consumer fixtures before it
can be published. These fixtures use only the generated release archive, not
the repository's native build output:

- Apple compiles and runs a macOS Swift host, then links the same generated
  Swift API and XCFramework for the iOS simulator.
- Android installs the AAR as a local Gradle dependency and calls its Kotlin
  API on an x86_64 API 28 emulator. The release job separately verifies that
  the AAR contains both `arm64-v8a` and `x86_64` libraries.
- Windows builds and runs a C++ host linked with the import library, plus a
  .NET host that compiles the packaged P/Invoke wrapper and loads the DLL.
  Each host refreshes and revokes against a local mock provider on
  `127.0.0.1` and checks the returned values, then checks the error paths.

For a downloaded candidate, verify its SHA-256 entry before using it, then run
the corresponding consumer check on its host platform:

```sh
grep -F '  NativeOIDC-Apple-<version>.zip' SHA256SUMS | shasum -a 256 -c -
scripts/check-apple-release-consumer.sh NativeOIDC-Apple-<version>.zip
```

```sh
grep -F '  native-oidc-android-<version>.aar' SHA256SUMS | shasum -a 256 -c -
scripts/check-android-release-consumer.sh native-oidc-android-<version>.aar
```

```powershell
$expected = ((Select-String SHA256SUMS -Pattern '  native-oidc-windows-<version>\.zip$').Line -split '\s+')[0]
$actual = (Get-FileHash native-oidc-windows-<version>.zip -Algorithm SHA256).Hash.ToLowerInvariant()
if ($actual -ne $expected) { throw 'SHA-256 mismatch' }
scripts/check-windows-release-consumer.ps1 -Package native-oidc-windows-<version>.zip
```

The Windows ZIP comes in one asset per architecture: `native-oidc-windows-<version>.zip` is x64, and
`native-oidc-windows-arm64-<version>.zip` is the native ARM64 package (Issue #434),
shipping from the release that includes that issue. Pick the asset
that matches the architecture of your app; both have the same layout. Verify and
check the ARM64 asset the same way, with `-Architecture arm64`:

```powershell
$expected = ((Select-String SHA256SUMS -Pattern '  native-oidc-windows-arm64-<version>\.zip$').Line -split '\s+')[0]
$actual = (Get-FileHash native-oidc-windows-arm64-<version>.zip -Algorithm SHA256).Hash.ToLowerInvariant()
if ($actual -ne $expected) { throw 'SHA-256 mismatch' }
scripts/check-windows-release-consumer.ps1 -Package native-oidc-windows-arm64-<version>.zip -Architecture arm64
```

The PowerShell verification parses the portable `shasum`-format checksum file
and fails before running the consumer check when the value differs.

Run the **Published release consumer validation** workflow with a published
version to repeat these checks against the immutable GitHub Release assets.
It also validates the SPM channel: on a clean macOS runner, an external
consumer package resolves the release tag as a remote dependency, runs a
host-side smoke of the generated API, and builds for the iOS simulator.

## Apple adapters

- The adapters are a Swift API. Objective-C applications should wrap them
  with a small `@objc` class in the app; see the
  [shared user guide](docs/user-guide.md#supported-application-languages).
- `Sources/NativeOIDC/IOSAuthorizationAdapter.swift` runs authorization in
  `ASWebAuthenticationSession`; HTTPS callbacks use Apple's verified callback
  matcher, and custom URI schemes are supported as a fallback. The host app
  must configure a `webcredentials:<host>` associated domain or register its
  custom URL scheme, and provide an
  `ASWebAuthenticationPresentationContextProviding` implementation.
- `Sources/NativeOIDC/MacOSAuthorizationAdapter.swift` accepts a redirect
  template such as `http://127.0.0.1/oauth/callback` or
  `http://[::1]/oauth/callback`, replaces its port with a
  dynamically allocated port, and binds the listener only to the template's
  loopback address (IPv4 or IPv6).
  Unexpected paths receive 404 while the adapter continues waiting.
- Cancelling the iOS adapter or Swift task dismisses its authentication
  session; iOS-reported browser dismissal maps to `FfiError.Cancelled`.
  Cancellation on either adapter stops its callback wait and cancels
  in-flight core work. The macOS adapter cannot dismiss the external browser.
  `URLSessionNativeHttpTransport` refuses HTTP redirects and forwards
  cancellation to `URLSession`.
- Run `scripts/check-apple-adapters.sh` to regenerate the bindings, type-check
  the adapters against the iOS and macOS SDKs, and run a macOS loopback
  authorization flow against a local mock provider. CI also runs
  `scripts/check-ios-authorization-flow.sh` on an arm64 Apple host to exercise
  the iOS simulator adapter against a local mock provider.

## Apple binary package

- Build a package for a specific version with
  `scripts/package-apple-xcframework.sh 1.2.0`. It creates
  `target/apple/release-package/NativeOIDC-Apple-1.2.0.zip`, containing an
  `NativeOIDC.xcframework` with static Rust libraries for iOS device,
  iOS simulator, and universal macOS, the generated Swift API source, the
  platform adapters (the same sources the Swift package target compiles),
  and an installation guide.
  See [Swift XCFramework installation](docs/swift-xcframework.md).
  The script refuses to run while `target/apple/release-package` exists, so
  before re-running it (to repackage the same version, or to package a new
  one over an older build) remove that whole directory
  (`rm -rf target/apple/release-package`); the removal also deletes any
  previously generated archives, so move one you keep somewhere else
  first.
  The CI `apple-xcframework` artifact is for validation and expires after
  14 days. Use the published Apple archive and `SHA256SUMS` linked in
  [Download and verify v1.2.0](#download-and-verify-v120) for distribution.

## Apple Swift Package Manager (SPM)

Starting with v0.5.0, the Apple package is also available through Swift
Package Manager. SPM is the recommended installation method; it resolves the
same XCFramework published in the GitHub Release and compiles the generated
Swift API and the platform adapters as part of the `NativeOIDC` library
product. The package supports iOS/iPadOS 18 and later and macOS 15 and later.

In Xcode, choose **File > Add Package Dependencies...**, enter
`https://github.com/ProjectFlora/NativeOIDC`, set **Dependency Rule** to
**Up to Next Minor Version** from `1.2.0`, and add the `NativeOIDC` library
to your app target.

In a `Package.swift` manifest, add the package dependency and the
`NativeOIDC` product to your target:

```swift
dependencies: [
    .package(
        url: "https://github.com/ProjectFlora/NativeOIDC",
        .upToNextMinor(from: "1.2.0")
    ),
],
targets: [
    .target(
        name: "MyApp",
        dependencies: [
            .product(name: "NativeOIDC", package: "NativeOIDC"),
        ]
    ),
],
```

Pin to a minor version while the project is pre-1.0: 0.x minor releases may
contain breaking API changes (see the
[pre-1.0 release policy](ROADMAP.md#pre-10-release-policy)). Then
`import NativeOIDC` in your Swift code. With SPM, skip the manual XCFramework
and Swift source steps in
[Swift XCFramework installation](docs/swift-xcframework.md); its callback
configuration still applies.

### Advantages of using SPM

SPM resolves the prebuilt XCFramework from the GitHub Release asset and builds
the checked-in Swift API and platform adapters alongside it, so there is no
need to download the archive or copy its Swift sources into your project. Each
release tag's `Package.swift` pins the archive URL and SHA-256 checksum, which
the release pipeline writes into a release commit after building and
validating the archive. The pinned checksum is computed from that same
published asset, which SPM downloads and verifies; see
[What the packaging self-test checks](docs/releasing.md#what-the-packaging-self-test-checks)
for the scope of the packaging determinism check. Depend on a released
version rather than the `main` branch: the release workflow never updates
`main`'s `Package.swift`, so its binary target stays on an older release
that may not match the newer Swift sources.

## Android adapter

The [Kotlin/Android user guide](docs/kotlin-guide.md) walks through
installation, callback setup, authorization, secure state storage, refresh,
logout, and error handling with verified examples. This section summarizes
the adapter.

- The adapter is a Kotlin API. Java applications should wrap it with a small
  Kotlin class or function in the app; see the
  [shared user guide](docs/user-guide.md#supported-application-languages).
- `native/android` launches authorization in a Custom Tab. It uses the HTTPS
  App Link redirect only when Android reports the host as verified and the
  configured callback activity resolves for that URI; otherwise it selects
  the registered custom-scheme fallback.
- Declare both registered redirect URIs with the authorization server. The
  host app must register
  `net.projectflora.nativeoidc.AndroidAuthorizationCallbackActivity` with
  `android:exported="true"` and browsable intent filters for those URIs. Set
  `android:autoVerify="true"` on the HTTPS filter and host the matching
  `assetlinks.json` file. The adapter ignores callbacks that do not match the
  active redirect's scheme, host, port, and path; the Rust core validates the
  complete callback and state.
- For example, add these filters to the callback activity in the host app's
  manifest, replacing the sample host and scheme with the registered values:

  ```xml
  <activity
      android:name="net.projectflora.nativeoidc.AndroidAuthorizationCallbackActivity"
      android:exported="true"
      android:noHistory="true">
      <intent-filter android:autoVerify="true">
          <action android:name="android.intent.action.VIEW" />
          <category android:name="android.intent.category.DEFAULT" />
          <category android:name="android.intent.category.BROWSABLE" />
          <data
              android:scheme="https"
              android:host="login.example.com"
              android:path="/oauth/callback" />
      </intent-filter>
      <intent-filter>
          <action android:name="android.intent.action.VIEW" />
          <category android:name="android.intent.category.DEFAULT" />
          <category android:name="android.intent.category.BROWSABLE" />
          <data
              android:scheme="com.example.app"
              android:path="/oauth/callback" />
      </intent-filter>
  </activity>
  ```

- Pass both URIs in `AndroidRedirectConfiguration`; the adapter selects the
  verified HTTPS App Link when available and otherwise uses the custom scheme.
  Supply a native transport when authorizing:

  ```kotlin
  val adapter = AndroidAuthorizationAdapter(activity)
  val state = adapter.authorize(
      configuration,
      options,
      AndroidRedirectConfiguration(
          appLinkUri = "https://login.example.com/oauth/callback",
          customSchemeUri = "com.example.app:/oauth/callback",
      ),
      UrlConnectionNativeHttpTransport(),
  )
  ```

- `UrlConnectionNativeHttpTransport` does not follow HTTP redirects and
  disconnects active requests when its cancellation handle is cancelled.
  `AndroidAuthorizationAdapter.cancel()` stops the callback wait and cancels
  core work; the host remains responsible for authorization timeout policy.
- Build and run the adapter unit tests with
  `./native/android/gradlew -p native/android testDebugUnitTest`. The module
  targets the documented Android API 28 minimum and regenerates UniFFI Kotlin
  bindings under its build directory.
- Build the release AAR with
  `ANDROID_NDK_HOME=/path/to/ndk ./native/android/gradlew -p native/android assembleRelease`.
  The AAR includes Rust shared libraries for `arm64-v8a` and `x86_64`; CI
  verifies both entries and uploads the AAR as a workflow artifact. The
  current output is
  `native/android/build/outputs/aar/native-oidc-android-release.aar`.
- Starting with v0.7.0, releases are also published to Maven Central
  ([#81](https://github.com/ProjectFlora/NativeOIDC/issues/81)). With
  `mavenCentral()` in the repositories, one dependency brings in the AAR and
  its runtime dependencies (jna, kotlinx-coroutines-android, and
  androidx.browser):

  ```kotlin
  dependencies {
      implementation("net.project-flora.nativeoidc:native-oidc-android:<version>")
  }
  ```

  Earlier versions are available only as GitHub Release assets, as described
  in the next item.
- Download `native-oidc-android-1.2.0.aar` from the
  [published release](#download-and-verify-v120), verify its checksum, and copy
  it into the Android app's `libs` directory.
  Because a raw AAR has no dependency metadata, also declare the runtime
  dependencies used by this module:

  ```kotlin
  dependencies {
      implementation(files("libs/native-oidc-android-1.2.0.aar"))
      implementation("net.java.dev.jna:jna:5.12.0@aar")
      implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.10.2")
      implementation("androidx.browser:browser:1.8.0")
  }
  ```

- The CI `android-aar` artifact uses the build output name
  `native-oidc-android-release.aar` and expires after 14 days. The versioned
  GitHub Release AAR and `SHA256SUMS` are the persistent distribution artifacts.
- Android authorization through a Custom Tab, callback activity, and code
  exchange is exercised against a local mock provider on API 28 and API 35
  emulators.
  Android has not been tested against a live identity provider; see
  [live identity-provider coverage](docs/live-idp-interoperability.md).

## Windows adapter

- `native/windows` provides a blocking C ABI for C++ and .NET hosts. It
  discovers provider configuration, starts a loopback listener on
  `127.0.0.1`, opens the external browser, and validates callbacks through the
  shared Rust core. It exposes authorization, token refresh, OIDC end-session,
  and token revocation.
- The C# wrappers in `native/windows/dotnet` (`AuthorizeAsync`,
  `RefreshAsync`, `EndSessionAsync`, and `RevokeAsync`) run the blocking ABI on
  a worker and connect .NET cancellation to the native cancellation handle.
  C++ and VB.NET hosts can call the C ABI directly. From the first release
  published through the NuGet channel ([#469](https://github.com/ProjectFlora/NativeOIDC/issues/469)),
  .NET hosts can also install the compiled wrapper and the matching native
  library for both architectures as the [`NativeOIDC`](https://www.nuget.org/packages/NativeOIDC)
  package on nuget.org (see
  [Install from NuGet](docs/windows-dotnet-guide.md#install-from-nuget));
  the release ZIPs remain the channel for C and C++ hosts. The
  [Windows C++ user guide](docs/windows-cpp-guide.md) walks a C++ host from
  the release ZIP through sign-in, DPAPI-protected state, refresh, logout,
  cancellation, and error handling. The
  [Windows .NET user guide](docs/windows-dotnet-guide.md) does the same for a
  C# host through these wrappers.
- Call each operation from a worker thread. A C-compatible cancellation handle
  cancels the callback wait and in-flight HTTP operations. Successful
  authorization and refresh results contain serialized token state and must be
  stored securely.
- Build the Windows shared library and run its adapter tests with:

  ```powershell
  cargo build --locked --lib --target x86_64-pc-windows-msvc
  cargo test --locked --lib --target x86_64-pc-windows-msvc
  ```

- The adapter targets `x86_64-pc-windows-msvc` and `aarch64-pc-windows-msvc`,
  shipping one Windows release package per architecture (Issue #434). Review Microsoft's supported
  Windows client versions at each release and update the support matrix and
  validation targets.

## Platform plan

| Platform | Initial scope |
| --- | --- |
| iOS / iPadOS | Shared core and native authorization integration |
| macOS | Shared core and native authorization integration |
| Android | Shared core and native authorization integration |
| Windows | Shared core and desktop browser/redirect integration (v1 target) |
| Linux | Development and CI host only; not supported in 1.0.0 |
| tvOS | Deferred |

## Rust support

- **MSRV:** Rust 1.99.1, matching the version currently used by CI. CI tests
  both this version and stable; dependency updates must preserve this baseline
  or deliberately raise it.
- **Supported targets:**
  - iOS / iPadOS: `aarch64-apple-ios` (device),
    `aarch64-apple-ios-sim` (simulator)
  - macOS: `aarch64-apple-darwin`, `x86_64-apple-darwin`
  - Android: `aarch64-linux-android`, `x86_64-linux-android`
  - Windows: `x86_64-pc-windows-msvc`, `aarch64-pc-windows-msvc`
  - Linux: `x86_64-unknown-linux-gnu` for development and CI only. 1.0.0
    does not support Linux: there is no Linux browser or loopback
    integration and no Linux package, and the Rust API can be used there
    without a support guarantee (see the
    [Linux delivery decision](ROADMAP.md#confirmed-decisions)).
- **Cross-target CI:** Build the Rust core for every documented Apple, Android,
  and Windows release target. These checks do not package release artifacts or
  exercise authorization flows on devices.
- **Crate boundary:** Keep the protocol implementation in the single
  `native-oidc` Rust crate. Swift and Kotlin adapters are native-language
  packages; introduce a Cargo workspace only if a separate Rust crate is
  needed for bindings or distribution.

## Native bindings and initial distribution

- Define the native-facing Rust API with UniFFI proc macros, keeping the
  protocol implementation behind that API. Pin both the UniFFI runtime and
  binding generator to 0.33.0 (see
  [docs/dependency-maintenance.md](docs/dependency-maintenance.md#uniffi-version)).
  Generate Swift and Kotlin bindings reproducibly; do not hand-edit generated
  files.
- v0.5.0 publishes a versioned Apple XCFramework archive, Android AAR,
  Windows DLL/C ABI package, API reference, and `SHA256SUMS` as
  [GitHub Release assets](#download-and-verify-v120). The
  XCFramework contains the generated
  Swift API and Rust library for the documented Apple targets; the AAR contains
  the generated Kotlin API and Rust libraries for Android `arm64-v8a` and
  `x86_64`. Installation instructions cover adding the XCFramework in
  Xcode, the AAR as a local Gradle dependency, and the Windows DLL/import
  library in C++ or .NET applications. Compiled platform binaries stay out of
  the source repository.
- Maven Central, Swift Package Manager, and Carthage were evaluated as later
  distribution channels in
  [docs/distribution-channels.md](docs/distribution-channels.md): Maven
  Central (Android) and Swift Package Manager (Apple) are adopted, Carthage
  was declined; none are initial-release requirements.

## Minimum OS support policy

The [release support matrix](docs/support-matrix.md) maps these OS decisions
to package targets and CI coverage, records verification limits, and tracks
the final 1.0.0 release evidence. Its source review does not replace the
lifecycle check below.

The minimums were decided on 2026-11-12, and a preliminary recheck on
2026-12-13 kept every floor. The final 1.0.0 check ran on 2026-12-14 against
the release candidate `c90f5dd` (candidate run
[49176396981](https://github.com/ProjectFlora/NativeOIDC/actions/runs/49176396981))
and kept every floor; it is recorded in
[#78](https://github.com/ProjectFlora/NativeOIDC/issues/78).

| Platform | 1.0.0 minimum / support | Basis of the final recheck, 2026-12-14 (release candidate `c90f5dd`) |
| --- | --- | --- |
| iOS / iPadOS | 18 | Checked 2026-12-14 against the [Apple security releases](https://support.apple.com/en-us/100100) page: the latest iOS/iPadOS security releases, on 2026-11-09, are 27.2.1, 26.7.3, and [18.7.12](https://support.apple.com/en-us/149717), and no iOS/iPadOS security release has followed. No iOS 17 or iPadOS 17 security release appears after iPadOS 17.7.11 (2026-05-11). The minimum follows the oldest security-updated major generation; 18 is kept. |
| macOS | 15 (Sequoia) | Checked 2026-12-14 against the [Apple security releases](https://support.apple.com/en-us/100100) page: the latest macOS security releases, on 2026-11-09, are Golden Gate 27.2.1, Tahoe 26.7.3, and [Sequoia 15.8.3](https://support.apple.com/en-us/149720), and no macOS security release has followed. No Sonoma 14 security release appears after 14.8.9 (2026-08-06). Sequoia is in its final security-support year; see the review triggers below. 15 is kept. |
| Android | API 28 (Android 9) | The [December 2026 Android Security Bulletin](https://source.android.com/docs/security/bulletin/2026/2026-12-01) (patch level 2026-12-01, published 2026-12-07, updated 2026-12-09) patches AOSP 14, 15, 16, and 17, the same set as the preliminary check; checked 2026-12-14. The library dependencies are unchanged (jna 5.12.0, kotlinx-coroutines-android 1.10.2, androidx.browser 1.8.0), and minSdk 28 is consistent across the library, the consumer smoke app, and the CI and NDK target configuration (NDK r27.2 at API level 28, compileSdk 35). Reach, checked 2026-12-14: the secondary [apilevels.com](https://apilevels.com/) data (Statcounter web traffic, October 2026, updated 2026-11-03) puts API 28+ at 98.2% cumulative (API 29+ 96.6%, API 34+ 69.4%), and Google's October 2026 device distribution recorded with the 2026-11-12 decision (Android Studio data) put API 28+ at 97.1% and API 34+ at 56.4%; both meet the 95% reach target at API 28. **Evidence gap (approved deviation):** the final check requires a dated Google Play device distribution snapshot, but the public [Android device dashboard](https://developer.android.com/about/dashboards) no longer exposes per-API figures (its platform-version section points to the Android Studio wizard and Play Console; the dashboard data frame returned 502 on 2026-12-14), and Play Console "Reach and devices" needs an account that is not set up yet. The maintainer approved recording the secondary data instead on 2026-12-14; add a dated Play Console snapshot here if one becomes available before the publish run. |
| Windows | Microsoft-supported Windows 11 client versions (x64 and ARM64), reviewed at each release | Rechecked 2027-01-01 for v1.2.0; unchanged from the 2026-12-14 check. From the [Windows 11 release information](https://learn.microsoft.com/en-us/windows/release-health/windows11-release-information) (updated 2026-12-12) and the [Home and Pro](https://learn.microsoft.com/en-us/lifecycle/products/windows-11-home-and-pro) and [Enterprise and Education](https://learn.microsoft.com/en-us/lifecycle/products/windows-11-enterprise-and-education) lifecycles: Home/Pro editions 25H2 (until 2027-10-12), 26H1 (until 2028-03-14; new devices only), and 26H2 (until 2028-10-10); Enterprise/Education editions 24H2 (until 2027-10-12), 25H2 (until 2028-10-10), 26H1 (until 2029-03-13), and 26H2 (until 2029-10-09); Enterprise LTSC 2024 (until 2029-10-09) and IoT Enterprise LTSC 2024 (until 2034-10-10). 24H2 Home/Pro support ended 2026-10-13, and 23H2 support ended for every edition (Enterprise/Education on 2026-11-10). No fixed minimum OS version. |

The Apple versions above are a dated snapshot, not fixed promises. macOS 15
(Sequoia) is expected to leave Apple's security updates around autumn 2027,
and 1.0.0 is planned for 2026 Q4 to 2027 H1; a release that slips past the
Sequoia end of support must raise the macOS floor and re-verify the affected
targets.

Android API 28 is a device-reach floor, not a security-patch guarantee. The
December 2026 Android Security Bulletin patches AOSP 14 and later, so
devices below that level depend on their manufacturer for updates; this
floor accepts that trade-off to meet the reach target. The Android library's
dependencies (`jna` 5.12.0, `kotlinx-coroutines-android` 1.10.2, and
`androidx.browser` 1.8.0) need no higher API level, and the Rust core has no
Android-specific dependencies that would block it. Android App Links
require API 23, which every supported device meets. The final check records a
dated Google Play device distribution snapshot (Play Console Reach and devices
data, or the Android Studio distribution data) with its check date, and
confirms from it that API 28 still meets the reach target; the 2026-12-14
check could not retrieve one (the public dashboard no longer exposes per-API
figures, and Play Console is not set up), so it records the secondary reach
data and the evidence gap in the table above under a maintainer-approved
deviation, and a dated Play Console snapshot should be added there if one
becomes available before the publish run.

For Windows, review Microsoft's supported client versions at each release
and update the support matrix and validation targets; the distribution
targets are `x86_64-pc-windows-msvc` and `aarch64-pc-windows-msvc`
(Issue #434), one release package per architecture. The release workflow
builds and tests each target natively on a runner of that architecture:
x64 on `windows-latest` (a Windows Server release, which is not one of
the supported client editions), ARM64 on a `windows-11-arm` client runner,
and runs C++/.NET consumers against each package. Regular CI continues to
build and test the x64 target on hosted Windows runners, and additionally
runs the x64 C++/.NET package consumers on a `windows-11-arm` client runner
under x64 emulation and records the actual OS/build. Native x64 client-hardware execution
remains unverified, and the native ARM64 validation runs on hosted
`windows-11-arm` runners, not physical devices. CI does not open a real system browser; the manual
[real system-browser verification](docs/real-browser-verification.md) covers
it on macOS and Windows for each release. See the
[release support matrix](docs/support-matrix.md) for coverage limits and
[live identity-provider coverage](docs/live-idp-interoperability.md).

The final check ran on 2026-12-14 against release candidate `c90f5dd` and
recorded that candidate commit
([#78](https://github.com/ProjectFlora/NativeOIDC/issues/78)). The v1.0.0 tag
does not exist yet: before dispatching the publish run, compare its source SHA
with this record and rerun the check if the source changed (for example after
a dependency or floor change). The publish run tags its own release commit on
top of the dispatched source, so this record names the last in-tree checked
candidate, not the tag's commit; record the outcome of that pre-publish check
in the release verification thread
([#77](https://github.com/ProjectFlora/NativeOIDC/issues/77), or this issue
while it is open), not on this page. Repeat the check against the
then-current sources when any of these happens:

- Apple publishes a security release whose iOS/iPadOS or macOS majors no
  longer include 18 or 15.
- An Android Security Bulletin changes the set of updated AOSP versions, or
  the Android library's native or Gradle dependencies change.
- Microsoft changes the Windows 11 lifecycle dates above or adds a version.
- After 1.0.0: at each minor release, and when macOS Sequoia leaves Apple's
  security updates. Windows client support is still reviewed at every
  release.

See [FEATURE_MATRIX.md](FEATURE_MATRIX.md) for the feature-scope proposal and
[ROADMAP.md](ROADMAP.md) for remaining design decisions and work phases.
