# Changelog

Notable changes to NativeOIDC (named AppAuth-Rust up to v0.6.0) are
documented here. The 0.x series is pre-1.0: releases may be published while
interoperability testing and support policies are still evolving. Each release records its known limitations.

## [Unreleased]

### Added

- An [API reference site](https://projectflora.github.io/NativeOIDC/) for the
  Rust, Swift, Kotlin, and .NET APIs, built from `main`
  ([#507](https://github.com/ProjectFlora/NativeOIDC/issues/507)).

## [1.2.0] - 2027-01-01

A minor release that adds an optional store interface for the authentication
state on every public surface, publishes the Windows .NET wrapper to NuGet,
and makes a refresh load the JWKS before it sends the refresh token.
Existing callers need no source change: no public name, signature, or error
type is removed or renamed over v1.1.0, the Windows C ABI only gains functions
and types, and authentication-state JSON saved by v1.1.0 loads without
migration.
One behavior changes: when the state has an ID Token and the configuration has
an issuer and a JWKS endpoint, a refresh loads the JWKS before it sends the
refresh token, and fails if the JWKS is unavailable (see Fixed).

### Added

- An optional store interface for the authentication state in the Rust core
  and the Swift and Kotlin bindings. A host implements
  `AuthenticationStateStore` (`NativeAuthenticationStateStore` in Swift and
  Kotlin), and `StoredSession` (`FfiStoredSession`) restores the state, saves
  it after every refresh, and deletes it on local sign-out, so that a late
  refresh cannot bring back deleted state. When a refresh succeeds but saving
  fails, the error is `RefreshedButNotSaved`: the session keeps the new
  tokens, and `save` retries without another refresh. The library still ships
  no persistent storage; the in-memory store is for tests, and
  `check_state_store_conformance` lets store authors test an implementation.
  Hosts that use no store are not affected, and existing state JSON loads
  without migration
  ([#489](https://github.com/ProjectFlora/NativeOIDC/issues/489)).
- The same optional store interface for Windows hosts. A .NET host implements
  `IAuthenticationStateStore` and uses `StoredSession`; a C or C++ host passes
  callbacks in `NativeOidcWindowsStateStore` to the new
  `native_oidc_windows_stored_session_*` functions. The ordering rules and
  results are those of the Rust core, and `StoredSessionException` tells a
  failed refresh from a refresh that was not saved. An exception thrown by a
  .NET store becomes a store error and does not cross the native boundary.
  `CheckStateStoreConformanceAsync` and
  `native_oidc_windows_check_state_store_conformance` test an implementation.
  Existing functions, statuses, and wrapper methods are unchanged
  ([#491](https://github.com/ProjectFlora/NativeOIDC/issues/491)).
- Documentation for the optional state store: a platform-neutral guide for
  store authors (the contract, the error mapping, the concurrency
  expectations, the conformance check, and the security requirements a store
  must meet), and a store-backed alternative next to the manual persistence
  code in the Swift, Kotlin, Windows .NET, and Windows C++ guides
  ([#492](https://github.com/ProjectFlora/NativeOIDC/issues/492)).

### Fixed

- A refresh no longer loses a rotated refresh token when the JWKS is
  unavailable. If the state has an ID Token and the configuration has an
  issuer and a JWKS endpoint, the signing keys are loaded before the refresh
  token is sent, and the ID Token is validated with those keys even when the
  response was not cacheable. When the JWKS request fails, the refresh now
  fails without using the refresh token, also when the provider would have
  returned no ID Token. The user guide lists the remaining cases in which the
  new tokens can be lost
  ([#499](https://github.com/ProjectFlora/NativeOIDC/issues/499)).
- The Windows package's .NET wrapper declares `#nullable enable`, so hosts
  that compile it without a nullable annotations context — `Add-Type`, used
  by the `-InProcess` mode of the real system-browser check — no longer
  reject the `GetIdTokenClaims` annotation with CS8632. The wrapper shipped
  without the directive from v0.10.0 through v1.1.0, so `-InProcess` failed
  at its first step on every release in that range
  ([#465](https://github.com/ProjectFlora/NativeOIDC/issues/465)).

### Distribution

- Published as a regular GitHub Release, with the Apple XCFramework, Android
  AAR, the Windows DLL/C ABI packages (x64 and ARM64), the documentation set,
  and SHA-256 checksums. The Android library is published to Maven Central as
  `net.project-flora.nativeoidc:native-oidc-android:1.2.0`.
- The Windows .NET wrapper is published to NuGet as
  [`NativeOIDC`](https://www.nuget.org/packages/NativeOIDC), built per
  release from the release's own Windows binaries: the package carries the
  compiled wrapper and the matching `native_oidc.dll` for `win-x64` and
  `win-arm64` as NuGet runtime assets, so for .NET consumers a
  `PackageReference` replaces the ZIP download and NuGet copies the native
  library for the project's runtime identifier. The release workflow builds
  the package from the release ZIPs, validates it on both architectures with
  an independent .NET consumer, and publishes it to nuget.org through
  Trusted Publishing behind the `nuget` environment's required reviewer.
  The GitHub Release ZIPs remain the channel for C and C++ consumers.
  v1.2.0 is the first release that the workflow publishes there; earlier
  versions are not backfilled
  ([#469](https://github.com/ProjectFlora/NativeOIDC/issues/469)).

### Known limitations

- Live identity-provider interoperability is verified only for the
  combinations marked as passed in
  [the interoperability matrix](docs/live-idp-interoperability.md#interoperability-matrix):
  Keycloak and Microsoft Entra ID on macOS and Windows, with the v1.1.0
  packages. Mobile platforms and token revocation have not been validated
  against a live provider.
- Desktop sign-in with Auth0 does not complete, because Auth0 rejects the
  dynamic loopback ports that the adapters use
  ([#484](https://github.com/ProjectFlora/NativeOIDC/issues/484)).
- A refresh that fails or is cancelled after the refresh token was sent can
  still lose a rotated refresh token. The
  [user guide](docs/user-guide.md#save-restore-and-refresh) lists the remaining cases.
- macOS and Windows CI does not open a real system browser. The real
  system-browser flow is checked by the manual
  [real system-browser verification](docs/real-browser-verification.md), and
  its result is recorded for each release.
- The guide examples run against local mock providers or scripted
  transports, not a real identity provider, and not on physical devices.
- SPM is supported only through release tags; depending on the `main`
  branch is not supported.
- The Windows ARM64 binaries, in the ZIP and in the NuGet package, are
  validated on hosted `windows-11-arm` runners, not physical devices, and
  have no coverage instrumentation
  ([#431](https://github.com/ProjectFlora/NativeOIDC/issues/431)).

## [1.1.0] - 2026-12-20

A minor release that adds optional end-session parameters, IPv6 loopback
redirects on macOS and Windows, and a native ARM64 Windows package. Existing
callers need no change: no public name, signature, or error type is removed
or renamed over v1.0.1, the new Swift and Kotlin end-session options default
to absent, the new Windows request JSON keys are optional, and the
authentication-state JSON and the Windows C ABI function set are unchanged.

### Added

- End-session requests accept the OpenID Connect RP-Initiated Logout
  `logout_hint` and `ui_locales` parameters: `EndSessionRequest` gains
  `with_logout_hint` and `with_ui_locales` (empty values are rejected, like
  `with_id_token_hint`), `FfiEndSessionOptions` gains optional `logout_hint`
  and `ui_locales` fields for Swift and Kotlin, and the Windows end-session
  request JSON accepts optional `logout_hint` and `ui_locales` keys. Both
  names stay reserved in the end-session endpoint query, and `logout_hint`
  is redacted in the `FfiEndSessionOptions` `Debug`/`Display` forms like
  `id_token_hint`
  ([#268](https://github.com/ProjectFlora/NativeOIDC/issues/268)).
- The macOS and Windows loopback adapters accept IPv6 loopback redirect
  templates, `http://[::1]/...` (RFC 8252 section 7.3), in addition to
  `http://127.0.0.1/...`. The template's host selects the address family of
  the single listener each operation binds, and the expected `Host` header
  and the callback URL use the bound authority. Windows canonicalizes other
  IPv6 loopback spellings such as `[0:0:0:0:0:0:0:1]`; macOS compares the
  host as written and rejects them
  ([#270](https://github.com/ProjectFlora/NativeOIDC/issues/270)).

### Distribution

- Published as a regular GitHub Release, with the Apple XCFramework, Android
  AAR, the Windows DLL/C ABI packages, the documentation set, and SHA-256
  checksums. The Android library is published to Maven Central as
  `net.project-flora.nativeoidc:native-oidc-android:1.1.0`.
- A native ARM64 Windows package, `native-oidc-windows-arm64-1.1.0.zip`
  (`aarch64-pc-windows-msvc`), ships beside the x64 package, whose asset
  name is unchanged. The release workflow builds and tests it natively on a
  `windows-11-arm` runner and runs the C++ and .NET consumers against it,
  recording that the packaged DLL and every consumer executable are ARM64
  ([#434](https://github.com/ProjectFlora/NativeOIDC/issues/434)).
- The Android library is built with Gradle 9.9.4 and the Android Gradle
  Plugin 9.5.3. `minSdk` 28, `compileSdk`/`targetSdk` 35, and the
  dependencies the published POM declares are unchanged
  ([#429](https://github.com/ProjectFlora/NativeOIDC/issues/429)).

### Known limitations

- Live identity-provider interoperability has not been validated, including
  token revocation.
- macOS and Windows CI does not open a real system browser. The real
  system-browser flow is checked by the manual
  [real system-browser verification](docs/real-browser-verification.md), and
  its result is recorded for each release.
- The guide examples run against local mock providers or scripted
  transports, not a real identity provider, and not on physical devices.
- SPM is supported only through release tags; depending on the `main`
  branch is not supported.
- The Windows ARM64 package is validated on hosted `windows-11-arm`
  runners, not physical devices, and has no coverage instrumentation
  ([#431](https://github.com/ProjectFlora/NativeOIDC/issues/431)).

## [1.0.1] - 2026-12-15

A patch release after the first stable release. No public name, signature,
or error type is added, removed, or renamed over v1.0.0, and the
authentication-state JSON and the Windows C ABI are unchanged.

### Fixed

- The Windows adapter validates local input before discovery in the
  refresh, revoke, and redirect-URI template operations: an invalid request
  with an issuer no longer sends a discovery request and reports a transport
  error instead of the real input error. The checks run at the operation
  entry, matching the authorize duplicate-name check and the UniFFI
  refresh/revoke contract
  ([#408](https://github.com/ProjectFlora/NativeOIDC/issues/408)).
- Client registration response bodies with duplicate JSON member names are
  rejected instead of silently keeping the last member: an error body with a
  duplicate member is reported as an HTTP status error, and a success body
  with one fails with `InvalidClientRegistrationResponse`, matching the
  token response behavior
  ([#407](https://github.com/ProjectFlora/NativeOIDC/issues/407)).

### Distribution

- Published as a regular GitHub Release, with the Apple XCFramework, Android
  AAR, Windows DLL/C ABI package, the documentation set, and SHA-256
  checksums. The Android library is published to Maven Central as
  `net.project-flora.nativeoidc:native-oidc-android:1.0.1`.

### Known limitations

- Live identity-provider interoperability has not been validated, including
  token revocation.
- macOS and Windows CI does not open a real system browser. The real
  system-browser flow is checked by the manual
  [real system-browser verification](docs/real-browser-verification.md), and
  its result is recorded for each release.
- The guide examples run against local mock providers or scripted
  transports, not a real identity provider, and not on physical devices.
- SPM is supported only through release tags; depending on the `main`
  branch is not supported.

## [1.0.0] - 2026-12-14

The first stable release: the 0.x pre-1.0 series ends here. This release
carries the version and documentation preparation only: no public name,
signature, or error type is added, removed, or renamed, and the
authentication-state JSON and the Windows C ABI are unchanged from v0.12.0
([#398](https://github.com/ProjectFlora/NativeOIDC/issues/398)). The
deprecated Windows C ABI names from v0.10.0 (the
`NativeOidcWindowsAuthorization*` type aliases, the
`NATIVE_OIDC_WINDOWS_AUTHORIZATION_*` constants, and the
`native_oidc_windows_authorization_result_*` functions) remain available in
1.0.0; their removal is deferred past this release.

### Fixed

- The Windows ABI reference, the Windows C++ guide, the C header, and the
  Rust API reference no longer state that the deprecated v0.10.0 Windows C
  ABI aliases were removed in 1.0.0: v1.0.0 keeps them available and defers
  their removal, as stated above
  ([#400](https://github.com/ProjectFlora/NativeOIDC/issues/400)).

### Distribution

- Published as a regular GitHub Release, with the Apple XCFramework, Android
  AAR, Windows DLL/C ABI package, the documentation set, and SHA-256
  checksums. The Android library is published to Maven Central as
  `net.project-flora.nativeoidc:native-oidc-android:1.0.0`.

### Known limitations

- Live identity-provider interoperability has not been validated, including
  token revocation.
- macOS and Windows CI does not open a real system browser. The real
  system-browser flow is checked by the manual
  [real system-browser verification](docs/real-browser-verification.md), and
  its result is recorded for each release.
- The guide examples run against local mock providers or scripted
  transports, not a real identity provider, and not on physical devices.
- SPM is supported only through release tags; depending on the `main`
  branch is not supported.

## [0.12.0] - 2026-12-13

### Changed

- The built-in HTTP transports on all platforms now enforce a 60-second
  overall deadline per request, from dispatch through reading the complete
  response body. A response that does not complete within the deadline
  fails with the existing transport failure error (Rust
  `AuthError::Transport`; `TransportFailure` on the Swift and Kotlin
  UniFFI surfaces; the Windows C ABI reports the same error text through
  the Rust transport). Before, the same request waited indefinitely on
  Windows and Android, or up to 7 days on Apple. Browser authorization and
  callback waiting are unchanged (the host keeps its own timeout policy for
  waiting on the user), a host cancellation before the deadline still
  returns the existing cancellation error, custom transports keep control
  of their own timeouts, and failed requests are not retried. The deadline
  is fixed at 60 seconds; a host that needs a different bound implements a
  custom transport
  ([#333](https://github.com/ProjectFlora/NativeOIDC/issues/333)).

### Fixed

- The Windows authorize operation now rejects duplicate names in
  `additional_parameters` and `additional_token_parameters` with
  "parameter names must be unique", like the Windows refresh operation and
  the Apple/Android UniFFI path already do. Before, a repeated name was
  accepted and the last value silently won, so the same request JSON was
  rejected on one platform and accepted with a dropped value on another
  ([#331](https://github.com/ProjectFlora/NativeOIDC/issues/331)).
- Client registration reads an OAuth error body only from a 400 or 401
  response, as the token, refresh, and revocation requests already do. Any
  other non-2xx status, such as 403, 429, or a 5xx from a proxy or gateway,
  is reported as the HTTP status (Rust `AuthError::HttpStatus`; `HttpStatus`
  on the Swift and Kotlin UniFFI surfaces; the Windows ABI has no
  registration) even when its body contains an `error` member. Before, such
  a response was reported as the provider's registration error, so a
  transient server error could be mistaken for a permanent client error
  such as `invalid_client_metadata`
  ([#334](https://github.com/ProjectFlora/NativeOIDC/issues/334)).

### Distribution

- Published as a regular GitHub Release while remaining a pre-1.0 version,
  with the Apple XCFramework, Android AAR, Windows DLL/C ABI package, the
  documentation set, and SHA-256 checksums. The Android library is published
  to Maven Central as
  `net.project-flora.nativeoidc:native-oidc-android:0.12.0`.
- Compatibility: no public name, signature, or error type is added, removed,
  or renamed, and the authentication-state JSON and the Windows C ABI are
  unchanged. Behavior changes for existing callers: built-in transport
  requests that do not complete within 60 seconds fail with the transport
  error, the Windows authorize operation rejects duplicate additional
  parameter names, and a non-2xx registration response other than 400 or
  401 is reported by its HTTP status. The
  [shared user guide](docs/user-guide.md#migrating-from-v0110) and each
  language guide describe the changes for v0.11.0 users.

### Known limitations

- Live identity-provider interoperability has not been validated, including
  token revocation.
- macOS and Windows CI does not open a real system browser. The real
  system-browser flow is checked by the manual
  [real system-browser verification](docs/real-browser-verification.md), and
  its result is recorded for each release.
- The guide examples run against local mock providers or scripted
  transports, not a real identity provider, and not on physical devices.
- SPM is supported only through release tags; depending on the `main`
  branch is not supported.

## [0.11.0] - 2026-12-11

### Security

- Explicitly configured endpoints can require the RFC 9207 `iss`
  parameter in authorization callbacks, for an authorization server that
  always sends it. A callback without `iss` is then rejected as an invalid
  authorization response, as it already was when the discovery document
  reports `authorization_response_iss_parameter_supported: true`. Before,
  only discovery could turn the requirement on, so with explicit endpoints
  a response with `iss` removed was accepted (a mix-up attack). Use Rust
  `ServiceConfiguration::with_authorization_response_iss_required`,
  Swift and Kotlin `FfiServiceConfiguration.withAuthorizationResponseIssRequired`,
  or `"authorization_response_iss_required": true` in the Windows authorize
  request JSON (older DLLs ignore the key). The requirement needs a
  configured issuer, or beginning the authorization fails with an
  invalid-input error. `authorization_response_iss_required` reports it on
  the Rust and UniFFI configurations. The default is unchanged
  ([#319](https://github.com/ProjectFlora/NativeOIDC/issues/319)).
- The Swift and Kotlin string forms of `FfiTokenResponse`,
  `FfiEndSessionOptions`, `FfiRegistrationOptions`, and `FfiError` no
  longer print secrets. Kotlin `toString()` and Swift `description`,
  `debugDescription`, `errorDescription`, and `localizedDescription` (and so
  `print`, string interpolation, and `String(reflecting:)`) show each
  token, ID Token hint, and initial access token as its length
  (`<redacted, N chars>`), `additional_parameters` by name only, and an
  error's provider `code` without its `description`. The record forms
  change from the generated field list to
  `FfiTokenResponse { access_token: <redacted, N chars>, … }`. The Apple
  package and release archive add `FfiErrorStringForms.swift`; apps that
  add the archive's Swift sources by hand add it too. Swift `dump` and
  `Mirror`, Kotlin `componentN()` and `copy()`, and Kotlin
  `FfiException.message` still show the values
  ([#353](https://github.com/ProjectFlora/NativeOIDC/issues/353)).
- The macOS loopback callback listener now bounds stalled and simultaneous
  connections as the Windows listener does. A connection that has not sent
  complete request headers 5 seconds after the listener started handling it
  is closed without a response, and at most 32 connections are handled at a
  time; further connections wait to be accepted instead of being refused.
  Before, a local process could keep any number of connections open for the
  whole authorization. The callback, cancellation, and readiness behavior
  is unchanged
  ([#366](https://github.com/ProjectFlora/NativeOIDC/issues/366)).

### Added

- `max_age` is now a first-class authorization request parameter: Rust
  `AuthorizationRequest::with_max_age` and UniFFI
  `FfiAuthorizationOptions.maxAge` in Swift and Kotlin (`nil` or `null`, the
  default, leaves it unset), or
  `"max_age_seconds": 300` in the Windows authorize request JSON (older DLLs
  ignore the key). When set, the library sends `max_age` in the authorization
  request and, after code exchange, rejects the response unless the ID Token
  contains an `auth_time` claim no older than `max_age` seconds plus the
  library's clock-skew leeway. A token response without an ID Token is
  rejected. Refresh is unaffected: the check runs only on code exchange,
  because `auth_time` keeps the original authentication time across refreshes.
  Previously `max_age` could only be sent as an additional parameter, so
  passing `max_age` through `additional_parameters` is now rejected
  ([#263](https://github.com/ProjectFlora/NativeOIDC/issues/263)).

### Fixed

- A client registration error response with an empty `error` code, a
  non-string `error_description`, or an `error_uri` that is not a string or
  contains a space is no longer reported as the provider's error: `register`
  reports the HTTP status instead, as it already did for an unusable body.
  The token and authorization callback error responses already applied
  these rules; all three now share one parser
  ([#322](https://github.com/ProjectFlora/NativeOIDC/issues/322)).

### Changed

- The Swift package's `NativeOIDC` target builds in the Swift 6 language
  mode: `Package.swift` no longer pins it, or the test target, to
  `.swiftLanguageMode(.v5)`. Apps keep their own language mode, Swift 5 or
  Swift 6, and no public Swift type or protocol changes its `Sendable`
  conformance
  ([#133](https://github.com/ProjectFlora/NativeOIDC/issues/133)).
- UniFFI is upgraded from 0.32.2 to 0.33.0, and the checked-in Swift API is
  regenerated. The generated Swift and Kotlin APIs keep their names and
  types; the Swift async foreign-trait helpers now take `@Sendable`
  closures (the Swift 6 fix in
  [mozilla/uniffi-rs#2943](https://github.com/mozilla/uniffi-rs/pull/2943))
  ([#133](https://github.com/ProjectFlora/NativeOIDC/issues/133)).

### Distribution

- Published as a regular GitHub Release while remaining a pre-1.0 version,
  with the Apple XCFramework, Android AAR, Windows DLL/C ABI package, the
  documentation set, and SHA-256 checksums. The Android library is published
  to Maven Central as
  `net.project-flora.nativeoidc:native-oidc-android:0.11.0`.
- Compatibility: no public name is removed or renamed, and the
  authentication-state JSON and the Windows C ABI are unchanged. The Swift
  and Kotlin `FfiAuthorizationOptions` initializer gains a `maxAge`
  argument with a default. Calls compile unchanged. A Swift reference to
  the initializer as a function
  (`FfiAuthorizationOptions.init(clientId:redirectUri:scopes:additionalParameters:additionalTokenParameters:)`,
  or one stored as a five-argument function type) must be updated. In
  Kotlin, the constructor and the generated `copy()` gain the parameter
  too: `::FfiAuthorizationOptions` or `options::copy` passed where a
  five-argument function is expected still compiles, but a standalone
  reference now infers six arguments. Behavior changes for existing
  callers: `max_age` passed through
  `additional_parameters` is rejected, the Swift and Kotlin string forms of
  the generated types redact secrets, and the Swift package target builds in
  the Swift 6 language mode. The
  [shared user guide](docs/user-guide.md#migrating-from-v0100) and each
  language guide describe the changes for v0.10.0 users.
- The Apple release archive is built and validated with Xcode 27.2 on the
  `xcode-27` runner image. The iOS 18 deployment minimum is still validated
  against the same archive with Xcode 26.6 and an iOS 18.6 runtime, and
  publishing requires that check
  ([#360](https://github.com/ProjectFlora/NativeOIDC/issues/360)).
- The Maven Central publication and the published release consumer
  validation check every downloaded release asset against exactly one
  `SHA256SUMS` line whose file name equals the asset name
  ([#367](https://github.com/ProjectFlora/NativeOIDC/issues/367)).

### Documentation

- The shared user guide and each language guide list the values that
  contain tokens or provider text, what prints them, and what to log
  instead. The Windows request types that hold a token or an ID Token hint
  no longer derive `Debug`
  ([#266](https://github.com/ProjectFlora/NativeOIDC/issues/266)).
- The shared user guide and each language guide say that the host must
  check `token_type` case-insensitively against `Bearer` before using the
  access token, because the library stores the value unchanged and never
  uses the access token itself
  ([#267](https://github.com/ProjectFlora/NativeOIDC/issues/267)).

### Known limitations

- Live identity-provider interoperability has not been validated, including
  token revocation.
- macOS and Windows CI does not open a real system browser. The real
  system-browser flow is checked by the manual
  [real system-browser verification](docs/real-browser-verification.md), and
  its result is recorded for each release.
- The guide examples run against local mock providers or scripted
  transports, not a real identity provider, and not on physical devices.
- SPM is supported only through release tags; depending on the `main`
  branch is not supported.

## [0.10.0] - 2026-12-08

### Security

- Refresh rejects a returned ID Token whose `iss`, `sub`, or `aud` differ
  from the original ID Token, or whose `auth_time` is present and differs.
  Before, a refreshed ID Token for another subject replaced the stored one.
  Refresh responses without an ID Token, and refreshed ID Tokens without
  `auth_time`, are still accepted. This applies to Rust, UniFFI, and the
  Windows ABI
  ([#260](https://github.com/ProjectFlora/NativeOIDC/issues/260)).
- Authorization callbacks are checked against the RFC 9207 `iss`
  parameter. With a configured issuer, a callback whose `iss` is not
  exactly the issuer is rejected as an invalid authorization response,
  error callbacks included: an `error` callback with a foreign `iss` now
  fails as an invalid response instead of reporting the provider error as
  `AuthorizationServer`. A callback without `iss` is rejected when the
  discovery document reports
  `authorization_response_iss_parameter_supported: true`. Before, both
  were accepted, so a response from another authorization server could be
  processed as if it came from the configured one (a mix-up attack). The
  error is Rust `AuthError::InvalidAuthorizationResponse`, Swift
  `FfiError.InvalidResponse` and Kotlin `FfiException.InvalidResponse`,
  and on the Windows C ABI and .NET an error result whose message starts
  with `invalid authorization response:`. This applies to Rust, UniFFI,
  and the Windows ABI. A validated `iss` is consumed and no longer appears
  in Rust `AuthorizationResponse::additional_parameters` or UniFFI
  `FfiAuthorizationResponse.additionalParameters`; code that read it
  there should use the configured issuer, which the check guarantees it
  equals. Configurations without an issuer are unchanged: `iss` is not
  checked and stays in `additional_parameters`
  ([#264](https://github.com/ProjectFlora/NativeOIDC/issues/264)).
- Authorization callback and client registration errors are validated
  against the same printable-ASCII character set as token and revocation
  errors. A callback whose `error`, `error_description`, or `error_uri`
  text contains a control character, a non-ASCII byte, `"`, or `\` is
  rejected as an invalid authorization response, and a registration
  error response with such text yields the HTTP status instead of the
  provider error. Before, such text reached the error message on every
  surface and could forge lines in a host's logs
  ([#265](https://github.com/ProjectFlora/NativeOIDC/issues/265)).
- ID Token validation rejects an ID Token whose `aud` contains a value that
  is neither the client ID nor a trusted audience configured by the host,
  on code exchange and refresh. Before, additional audiences beyond the
  client ID were accepted whenever the token carried a matching `azp`,
  without checking that the client trusts them, as OpenID Connect Core 1.0
  §3.1.3.7 item 3 requires. This applies to Rust, UniFFI, and the Windows
  ABI ([#272](https://github.com/ProjectFlora/NativeOIDC/issues/272)).
- Upgrade `serde_json` from 1.0.154 to 1.0.157, so the release libraries no
  longer ship a version affected by RUSTSEC-2026-0650, RUSTSEC-2026-0649, and
  RUSTSEC-2026-0659. The first applies to NativeOIDC: it parses provider
  responses and ID Token claims into `serde_json::Value`, where a crafted
  `$serde_json::private::RawValue` member could bypass serde_json's nesting
  limit and overflow the stack. NativeOIDC reads `RawValue` only from JSON
  text, not from a `Map` (RUSTSEC-2026-0649), and has no `bool` map keys
  (RUSTSEC-2026-0659).
- Upgrade `curve25519-dalek` from 5.0.0 to 5.1.0, so the release libraries
  no longer ship a version affected by RUSTSEC-2026-0620, a scalar
  multiplication bug in the AVX-512 backend. No NativeOIDC build enables
  that backend, and the advisory's worst case is a valid EdDSA signature
  being rejected, not a forged one being accepted
  ([#317](https://github.com/ProjectFlora/NativeOIDC/issues/317)).
- The CI and release workflows run every GitHub Action pinned to a full
  commit SHA instead of a major-version tag, and Dependabot proposes the
  updates. Before, a moved or compromised upstream tag could run new code in
  the release jobs that hold the signing key and the Maven Central
  credentials, or change the published binaries
  ([#320](https://github.com/ProjectFlora/NativeOIDC/issues/320)).

### Added

- Every surface returns the claims of the validated ID Token, after code
  exchange, after refresh, and after restoring saved state, including state
  saved by v0.9.0 or earlier: Rust `AuthenticationState::id_token_claims`
  (`IdTokenClaims`), UniFFI `FfiAuthenticationState.idTokenClaims()`
  (`FfiIdTokenClaims`, Swift and Kotlin), the Windows C ABI function
  `native_oidc_windows_id_token_claims`, and .NET
  `NativeOidcWindows.GetIdTokenClaims`. The record holds `iss`, `sub`,
  `aud`, `exp`, `iat`, `auth_time`, `acr`, `amr`, `azp`, and the other
  claims as JSON. The guides show account binding with issuer and subject
  and the UserInfo `sub` comparison
  ([#262](https://github.com/ProjectFlora/NativeOIDC/issues/262)).
- `ServiceConfiguration::with_trusted_audiences` and
  `ServiceConfiguration::trusted_audiences` (Rust),
  `FfiServiceConfiguration.withTrustedAudiences` and
  `trustedAudiences` (Swift, Kotlin), and `trusted_audiences` in the
  Windows authorize and refresh request JSON configure the additional ID
  Token audiences the host trusts beyond the client ID. The list is empty
  by default, which rejects every additional audience; entries must not be
  empty or whitespace-only and are compared exactly, case-sensitively
  ([#272](https://github.com/ProjectFlora/NativeOIDC/issues/272)).

- Sample apps for iOS/iPadOS and macOS (Swift), Android (Kotlin), and
  Windows (C++ and .NET) under `samples/` use a published release to run the
  authorization code flow with PKCE in the system browser, against a local
  mock provider or the developer's own provider, with no client secret. Each
  sample's README records the SDK version and the environment it was verified
  with, and the [documentation index](docs/README.md#sample-apps) and the
  language guides link them. The samples use v0.9.0 until they are updated
  after this release; CI does not build them
  ([#286](https://github.com/ProjectFlora/NativeOIDC/issues/286)–[#290](https://github.com/ProjectFlora/NativeOIDC/issues/290)).

### Fixed

- The OIDC issuer identifier is kept exactly as the caller or the discovery
  document gives it, and compared with the discovery `issuer` and the ID Token
  `iss` claim by simple string comparison (OpenID Connect Discovery §4.3,
  Core §3.1.3.7). Issuers without a path, such as `https://accounts.google.com`,
  could not be used before, because the issuer was parsed as a URL whose
  serialization always adds a trailing slash. A trailing-slash difference is
  still rejected ([#261](https://github.com/ProjectFlora/NativeOIDC/issues/261)).

### Changed

- Compatibility: the Windows C ABI result handle, status values, and
  accessors are renamed to operation-neutral names, because every operation
  returns the same result: `NativeOidcWindowsAuthorizationResult` is
  `NativeOidcWindowsResult`, `NativeOidcWindowsAuthorizationStatus` is
  `NativeOidcWindowsStatus`, `NATIVE_OIDC_WINDOWS_AUTHORIZATION_*` is
  `NATIVE_OIDC_WINDOWS_STATUS_*`, and
  `native_oidc_windows_authorization_result_{status,value,free}` is
  `native_oidc_windows_result_{status,value,free}`. The v0.10.0 package keeps
  the old names as deprecated aliases for one release: the header keeps the
  old type names as `#define` aliases (so `struct` and `enum` tag spellings
  from v0.9.0 sources still name the new types), the old constants as
  `#define` aliases, the old function declarations marked deprecated, and the
  DLL keeps exporting the old function names, so sources and binaries built
  against v0.9.0 keep working. v1.0.0 keeps the aliases available; their
  removal is deferred past 1.0.0. The per-operation
  types, the operation functions, the cancellation handle, the .NET public
  API, and the operation JSON are unchanged. Use the new names in new code
  ([#293](https://github.com/ProjectFlora/NativeOIDC/issues/293)).
- Compatibility: the UniFFI error type no longer exposes the `Transport`
  variant: Swift `FfiError` and Kotlin `FfiException` have a single
  transport variant, `TransportFailure`. A host transport error that is not
  a `FfiError`/`FfiException` (for example a Swift `URLError` or a Kotlin
  `IllegalStateException`) surfaced as `TransportFailure` with the fixed
  text `"HTTP transport failed"` both before and after: the generated
  callback boundary maps it there directly instead of through the removed
  variant, so the form an app observes is unchanged and `TransportFailure`
  is the variant to match. In a `switch`/`when`, remove the `Transport`
  arm, or consolidate its handling into the existing `TransportFailure`
  arm; a literal replacement duplicates the `TransportFailure` case when
  both arms are present. Throw `TransportFailure(message)` from a transport
  implementation instead of the removed variant. A `TransportFailure(message)`
  a host transport throws deliberately now reaches the app with its own
  message instead of the display text prefixed with
  `"HTTP transport failed: "`; match the variant, not the message. The Rust
  core `AuthError` keeps both `Transport` and `TransportFailure`
  (`ReqwestTransport` produces the bare variant), and the Windows C ABI and
  .NET surface the `Display` text, which is unchanged
  ([#292](https://github.com/ProjectFlora/NativeOIDC/issues/292)).
- Compatibility: the caller-input error is renamed to `InvalidInput` on every
  surface: Rust `AuthError::InvalidInput` (was `InvalidConfiguration`) and
  Swift and Kotlin `FfiError` / `FfiException.InvalidInput` (was
  `InvalidRequest`). The Rust `Display` text, which the Windows C ABI and
  .NET surface as the error message, now reads `invalid input: ...`; the
  generated Swift and Kotlin bindings render the case in their own generated
  form (`InvalidInput(...)` in Swift and `v1=...` in Kotlin), so hosts should
  match the variant, not the message. The variant reports any invalid value
  the caller supplied, a call argument,
  saved state, a configuration value, or a URL, and neither old name fits all
  of it: `InvalidConfiguration` is narrower than the coverage, and
  `InvalidRequest` reads like the OAuth `invalid_request` error code the
  library reports as `AuthorizationServer`. No behavior changes; replace the
  variant name in every `switch`, `when`, and match. The Windows operation
  JSON and result statuses are unchanged
  ([#291](https://github.com/ProjectFlora/NativeOIDC/issues/291)).
- Compatibility: `with_oidc_validation_endpoints(issuer, jwks_uri)` is renamed
  `with_id_token_validation(issuer, jwks_uri)` on Rust `ServiceConfiguration`
  and UniFFI `FfiServiceConfiguration`
  (`withIdTokenValidation(issuer:jwksUri:)` in Swift and
  `withIdTokenValidation(issuer, jwksUri)` in Kotlin), because it configures ID Token
  validation and the issuer is an identifier, not an endpoint. The arguments
  and behavior are unchanged, and the old name is not kept as an alias: replace
  the method name in each call. The Windows operation JSON keys `issuer` and
  `jwks_uri` are unchanged
  ([#294](https://github.com/ProjectFlora/NativeOIDC/issues/294)).
- ID Token validation no longer requires an `azp` equal to the client ID
  from ID Tokens whose `aud` has several values; a token is accepted on
  that basis when all of its audiences are the client ID or trusted
  audiences, with or without `azp`. A present `azp` that differs from the
  client ID is still rejected, as OpenID Connect Core 1.0 §3.1.3.7 items
  4–5 require. With the default empty trust list, ID Tokens that include
  any audience other than the client ID are rejected
  ([#272](https://github.com/ProjectFlora/NativeOIDC/issues/272)).
- Authentication-state JSON has a new optional `id_token_claims` object
  (`iss`, `sub`, `aud`, `exp`, `iat`, and, when present, `auth_time`, `acr`,
  `amr`, `azp`, and `additional_claims`). State saved by earlier versions
  takes these claims from its stored ID Token when it is restored. Earlier
  versions ignore the new key when they read state saved by this version. ID
  Token validation now rejects an `auth_time` claim that is not a
  non-negative integer, as it already did for `exp` and `iat`, an `acr` that
  is not a string, an `amr` that is not an array of strings, and a claim
  nested more than 124 arrays and objects deep, because saved state holding
  it could not be read back. State restored from an ID Token that an earlier
  version accepted with such a claim leaves that claim out of
  `additional_claims` and keeps the others
  ([#260](https://github.com/ProjectFlora/NativeOIDC/issues/260),
  [#262](https://github.com/ProjectFlora/NativeOIDC/issues/262)).
- Compatibility: `FfiServiceConfiguration.issuer()` (Swift, Kotlin) and Rust
  `ServiceConfiguration::issuer()` return the identifier as given, so
  `https://idp.example` is no longer returned as `https://idp.example/`.
  Swift, Kotlin, and Windows JSON callers that passed `https://idp.example`
  for a provider whose issuer is `https://idp.example/` must pass the
  provider's exact identifier. In Rust, `ServiceConfiguration::discover` and
  `with_id_token_validation` take `impl AsRef<str>` for the issuer
  (existing `Url` arguments still compile and behave as before), and
  `ServiceConfiguration::issuer()` returns `Option<&str>` instead of
  `Option<&Url>` ([#261](https://github.com/ProjectFlora/NativeOIDC/issues/261)).
- The Windows C ABI and .NET error message for a missing or malformed
  endpoint URL reads "an endpoint URL is missing or invalid" instead of
  "authorization or token endpoint URL is invalid", because it is also
  returned for the revocation, end-session, and JWKS endpoints. The status
  is unchanged ([#254](https://github.com/ProjectFlora/NativeOIDC/issues/254)).
- CI and release workflow names describe what they run. The `Rust CI`
  workflow is `CI`; the required checks `Tests`, `Apple adapters
  validation`, `Android adapters validation`, and `Windows core target
  validation` are `Rust, Python, docs, and bindings`, `Apple validation`,
  `Android package and adapters validation`, and `Windows package
  validation`; the Apple matrix jobs are `Apple package and adapters
  validation (…)`; the release package jobs add "and run its tests"; the
  step `Verify Maven Central publication contents` is `Verify the local
  Maven publication bundle`, and the CI packaging and emulator steps name
  the flow and consumer checks they also run; `scripts/check-android-maven-publication.sh` is
  `scripts/check-android-maven-bundle.sh`; and the CI Windows package
  artifact is `windows-package`. Nothing they verify changed. Earlier
  entries keep the old names. The name audit is in
  [docs/ci-job-selection.md](docs/ci-job-selection.md#name-audit)
  ([#253](https://github.com/ProjectFlora/NativeOIDC/issues/253)).

### Distribution

- Published as a regular GitHub Release while remaining a pre-1.0 version,
  with the Apple XCFramework, Android AAR, Windows DLL/C ABI package, the
  documentation set, and SHA-256 checksums. The Android library is published
  to Maven Central as
  `net.project-flora.nativeoidc:native-oidc-android:0.10.0`.
- Compatibility: this release changes the public API (the renames and the
  removed `Transport` variant under "Changed"), the Windows C ABI names (with
  deprecated aliases for one release), and the authentication-state JSON (a
  new optional key; state saved by v0.9.0 is restored). The
  [shared user guide](docs/user-guide.md#migrating-from-v090) and each
  language guide describe the changes for v0.9.0 users.
- The Maven Central signature files (`.asc`) no longer carry an ASCII armor
  `Version` header. The header was a comment, `Version: BCPG v@RELEASE_NAME@`,
  outside the signed data, so the signatures verified before as well
  ([#169](https://github.com/ProjectFlora/NativeOIDC/issues/169)).
- The published release consumer validation builds its Swift Package
  Manager check against the v0.10.0 API
  ([#307](https://github.com/ProjectFlora/NativeOIDC/issues/307)).

- `native_oidc.dll` in the Windows package carries a version resource:
  product name `NativeOIDC`, company `ProjectFlora`, and the release version
  as its file and product version, as Windows Explorer's file properties and
  `FileVersionInfo` show them. Packaging fails when they do not match. The
  release packages are still not code signed; this prepares Authenticode
  signing ([#258](https://github.com/ProjectFlora/NativeOIDC/issues/258)).
- `scripts/check-authenticode-signature.ps1` checks that a file has a
  valid, timestamped, embedded Authenticode signature, and
  `scripts/check-windows-release-consumer.ps1 -RequireAuthenticodeSignature`
  runs it on the packaged DLL. No release workflow requires a signature yet
  ([#258](https://github.com/ProjectFlora/NativeOIDC/issues/258)).

### Documentation

- The [naming audit](docs/naming-audit.md) records the public and internal
  names that did not match their behavior, with the outcome of each. The
  public renames are planned for v0.10.0
  ([#291](https://github.com/ProjectFlora/NativeOIDC/issues/291)–[#294](https://github.com/ProjectFlora/NativeOIDC/issues/294));
  doc comments on the UniFFI records, the Windows C ABI, and the .NET wrapper
  now say what they cover
  ([#254](https://github.com/ProjectFlora/NativeOIDC/issues/254)).
- The [public API coverage matrix](docs/api-coverage.md) links each operation
  group to the Swift guide's sections and names the Apple consumer app as
  where the Swift examples run, as it already did for the Kotlin, C++, and
  .NET guides. The documentation index and the shared user guide no longer
  describe the language guides as unfinished. The v0.9.0 documentation set
  still carries the earlier text
  ([#63](https://github.com/ProjectFlora/NativeOIDC/issues/63)).
- The [roadmap](ROADMAP.md#confirmed-decisions) and the
  [shared user guide](docs/user-guide.md#configure-a-native-public-client)
  record why explicitly configured authorization, token, and revocation
  endpoints may use loopback HTTP although RFC 6749 and RFC 7009 require
  HTTPS: loopback traffic never leaves the device, and local development and
  the test mock providers need it. Production configurations should not point
  at loopback HTTP endpoints. Behavior is unchanged
  ([#269](https://github.com/ProjectFlora/NativeOIDC/issues/269)).
- The [OIDC platform evaluation](docs/oidc-platform-evaluation.md) records,
  for v0.9.0, the OpenID Connect feature coverage of each environment, the
  differences from the specifications, and the release each follow-up
  belongs to; the follow-ups for v0.10.0 are the protocol and API changes
  in this release
  ([#252](https://github.com/ProjectFlora/NativeOIDC/issues/252)).
- The shared user guide and the Swift and Kotlin guides describe what
  happens when the user closes the browser: iOS/iPadOS reports it as
  `Cancelled`, while on Android, macOS, and Windows the wait continues until
  the host cancels it or a timeout ends it. Behavior is unchanged
  ([#246](https://github.com/ProjectFlora/NativeOIDC/issues/246)).

### Known limitations

- Live identity-provider interoperability has not been validated, including
  token revocation.
- macOS and Windows CI does not open a real system browser. The real
  system-browser flow is checked by the manual
  [real system-browser verification](docs/real-browser-verification.md), and
  its result is recorded for each release.
- The guide examples run against local mock providers or scripted
  transports, not a real identity provider, and not on physical devices.
- The generated Swift API still requires the Swift 5 language mode: UniFFI
  stays at 0.32.2 until a release with the Swift 6 fix is published
  ([#133](https://github.com/ProjectFlora/NativeOIDC/issues/133)).
- With explicitly configured endpoints, an authorization callback without
  `iss` is accepted, because only a discovery document can report that the
  server sends it (`authorization_response_iss_parameter_supported`). A
  callback with a different `iss` is rejected. An option to require `iss`
  without discovery is planned for v0.11.0
  ([#319](https://github.com/ProjectFlora/NativeOIDC/issues/319)).
- SPM is supported only through release tags; depending on the `main`
  branch is not supported.

## [0.9.0] - 2026-11-27

### Security

- Upgrade `url` from 2.5.8 to 2.5.9 (with `form_urlencoded` 1.2.3), so the
  release libraries no longer ship a version affected by RUSTSEC-2026-0592,
  a stack overflow in `Url::origin()` on nested `blob:` URLs. NativeOIDC
  does not call `Url::origin()`.

### Distribution

- Each release now publishes `NativeOIDC-Docs-<version>.zip` in place of
  `NativeOIDC-API-Docs-<version>.zip`: the complete documentation set of
  the release commit, with the shared user guide, the public API coverage
  matrix, the language guides, the Rust API reference, the Windows ABI and
  .NET reference with the C header and the C# wrapper, and the examples.
  Its entry page names the version and the full commit SHA, and its links
  work without a repository checkout. CI builds and checks the set on every
  change to it, and the published release consumer validation checks the
  published asset against `SHA256SUMS` and the release commit. Releases up
  to v0.8.0 keep their `NativeOIDC-API-Docs` asset
  ([#89](https://github.com/ProjectFlora/NativeOIDC/issues/89)).
- Published as a regular GitHub Release while remaining a pre-1.0 version,
  with the Apple XCFramework, Android AAR, Windows DLL/C ABI package, the
  documentation set, and SHA-256 checksums. Each package carries `LICENSE`,
  `THIRD_PARTY_LICENSES.txt`, and `RUST_STANDARD_LIBRARY_COPYRIGHT.html`.
- The Android library is published to Maven Central as
  `net.project-flora.nativeoidc:native-oidc-android:0.9.0`. Swift Package
  Manager remains available through release tags.
- The public API and the serialized authentication state are unchanged from
  0.8.0.

### Fixed

- On Android API 28–30, `AndroidAuthorizationAdapter.authorize` no longer
  fails with `NoClassDefFoundError` when `appLinkUri` is set. Android reports
  App Link verification only from API 31 (`DomainVerificationManager`), so
  the adapter now treats the App Link as unverified on API 28–30 and uses the
  registered custom-scheme fallback, or fails with
  `InvalidRedirectConfiguration` when none is configured
  ([#224](https://github.com/ProjectFlora/NativeOIDC/issues/224)).

### Changed

- The Windows real system-browser check now reads the default browser from
  `UserChoiceLatest\ProgId` first, which newer Windows 11 builds use, and
  falls back to `UserChoice`; `check-output.txt` names the key it read
  ([#222](https://github.com/ProjectFlora/NativeOIDC/issues/222)).
- `scripts/check-windows-real-browser.ps1 -InProcess` runs the real
  system-browser check in a `pwsh` process with `Add-Type` instead of a
  locally built program, for machines where an Application Control policy
  blocks locally built files; `environment.txt` records the mode
  ([#223](https://github.com/ProjectFlora/NativeOIDC/issues/223)).
- The Android library on Maven Central is now the exact AAR attached to the
  GitHub Release (the same SHA-256 as in `SHA256SUMS`), instead of a rebuild
  from the tag. A failed Maven Central publication can be resumed with
  **Re-run failed jobs** without a rebuild: the release workflow records
  each Central Portal deployment and never uploads a version twice
  ([#180](https://github.com/ProjectFlora/NativeOIDC/issues/180)).
- The SPM bindings match check now runs inside the `Tests` job on the same
  generation (reusing `generate-bindings.sh`'s fingerprint cache), so the
  duplicate Linux binding generation is gone; `check-spm-bindings.sh` is
  unchanged and keeps working when run standalone locally
  ([#179](https://github.com/ProjectFlora/NativeOIDC/issues/179)).
- Callback query parsing, the token request form, ID Token validation, and
  the parameter-name uniqueness check are each implemented once and shared by
  the authorization, end-session, refresh, UniFFI, and Windows paths. Error
  variants, messages, check order, and the token request wire format are
  unchanged ([#157](https://github.com/ProjectFlora/NativeOIDC/issues/157)).
- The default browser opener of `MacOSAuthorizationAdapter` is tested for the
  case where `NSWorkspace` refuses the URL: `authorize` fails with
  `browserCouldNotBeOpened` and releases the loopback port. The public
  initializer is unchanged
  ([#208](https://github.com/ProjectFlora/NativeOIDC/issues/208)).
- The iOS authorization flow smoke waits up to 90 seconds for the scene to be
  foreground-active before starting the flow, and records the scene, window,
  simulator, and provider state on failure
  ([#203](https://github.com/ProjectFlora/NativeOIDC/issues/203)).
- The Android emulator tests stop and disable the Play Store before the
  callback test, so its first-boot sign-in screen no longer covers the Custom
  Tab ([#215](https://github.com/ProjectFlora/NativeOIDC/issues/215)).
- Apple packaging writes a phase timing table to the job summary, including
  the iOS simulator work. Booting the simulator in the background during the
  Rust build was measured and not adopted because it made the step slower
  ([#178](https://github.com/ProjectFlora/NativeOIDC/issues/178)); the
  remaining simulator settling wait was measured on the current runners and
  is logged with a host load sampler
  ([#235](https://github.com/ProjectFlora/NativeOIDC/issues/235)).
- CI, the Release workflow, and the published release consumer validation
  set up the Rust toolchain, the Android SDK and NDK, Xcode, and the pinned
  cargo tools through shared composite actions, and the coverage job
  installs a pinned prebuilt `cargo-llvm-cov`
  ([#181](https://github.com/ProjectFlora/NativeOIDC/issues/181)).

### Documentation

- Add the user guides for each platform, with examples that CI builds
  against the release packages and exercises with local test providers (the
  scope of each is in the guide's verification section): the
  [Swift guide](docs/swift-guide.md) for iOS/iPadOS and macOS, including
  Objective-C interoperability
  ([#85](https://github.com/ProjectFlora/NativeOIDC/issues/85)), the
  [Kotlin/Android guide](docs/kotlin-guide.md)
  ([#86](https://github.com/ProjectFlora/NativeOIDC/issues/86)), the
  [Windows C++ guide](docs/windows-cpp-guide.md)
  ([#87](https://github.com/ProjectFlora/NativeOIDC/issues/87)), and the
  [Windows .NET guide](docs/windows-dotnet-guide.md)
  ([#88](https://github.com/ProjectFlora/NativeOIDC/issues/88)).

### Known limitations

- Live identity-provider interoperability has not been validated, including
  token revocation.
- macOS and Windows CI does not open a real system browser. The real
  system-browser flow is checked by the manual
  [real system-browser verification](docs/real-browser-verification.md), and
  its result is recorded for each release.
- The guide examples run against local mock providers or scripted
  transports, not a real identity provider, and not on physical devices.
- The generated Swift API still requires the Swift 5 language mode: UniFFI
  stays at 0.32.2 until a release with the Swift 6 fix is published
  ([#133](https://github.com/ProjectFlora/NativeOIDC/issues/133)).
- The ASCII armor of the Maven Central signature files carries a
  `Version: BCPG v@RELEASE_NAME@` header. The header is a comment and the
  signatures verify
  ([#169](https://github.com/ProjectFlora/NativeOIDC/issues/169)).
- SPM is supported only through release tags; depending on the `main`
  branch is not supported.

## [0.8.0] - 2026-11-22

### Security

- Upgrade `jsonwebtoken` from 9.3.1 to 12.0.0 with the `rust_crypto`
  backend, so the release libraries no longer ship a version affected by
  GHSA-h395-gr6q-cpjc. NativeOIDC was not exploitable: ID Token validation
  already rejected time claims with the wrong type. The RustCrypto crates it
  brings include `rsa` 0.10, which is not affected by RUSTSEC-2023-0071
  ([#197](https://github.com/ProjectFlora/NativeOIDC/issues/197)). One
  behavior changes with the upgrade: a JWKS that also contains a key with an
  unknown `kty` is now accepted instead of failing as a whole; ID Tokens are
  still verified only with RSA and P-256 EC keys.

### Fixed

- OIDC discovery (`ServiceConfiguration::discover`, `FfiServiceConfiguration::discover`)
  and dynamic client registration (`ClientRegistrationRequest::register`,
  `register_public_client`) now honor cancellation even when the transport
  does not: `cancel()` returns `Cancelled` and drops the pending request, and
  an already-cancelled handle sends no request, as the token, refresh, and
  revocation requests already did. The Windows operations that discover
  their endpoints get the same behavior
  ([#183](https://github.com/ProjectFlora/NativeOIDC/issues/183)).

### Changed

- Explicitly configured token revocation endpoints now accept loopback HTTP
  (`127.0.0.0/8`, `::1`, `localhost`), matching the authorization and token
  endpoints, so a local test provider can serve revocation. The issuer,
  discovered endpoints, and the end-session, registration and JWKS endpoints
  still require HTTPS
  ([#165](https://github.com/ProjectFlora/NativeOIDC/issues/165)).
- The Windows C++ and .NET consumer fixtures now also check the success
  paths: each refreshes and revokes through the C ABI or the P/Invoke
  wrapper against a fresh local mock provider, checks the returned state
  and the empty revocation value, and the provider checks the requests it
  served. The published release consumer validation checks out the release
  tag for its Windows job, so each package is validated with its own
  fixtures ([#165](https://github.com/ProjectFlora/NativeOIDC/issues/165)).
- A new Dependency audit workflow checks the dependencies of the release
  libraries against the RustSec advisory database with
  `cargo deny check advisories`, every week and on pull requests that change
  `Cargo.toml`, `Cargo.lock`, or `deny.toml`
  ([#66](https://github.com/ProjectFlora/NativeOIDC/issues/66)).
- CI no longer builds the four Apple targets in debug before packaging. The
  XCFramework packaging step builds the same targets in release, and every
  Apple check uses those release slices or the host library
  ([#175](https://github.com/ProjectFlora/NativeOIDC/issues/175)).
- The Swift and Kotlin test suites call every UniFFI operation through the
  generated bindings against scripted transports: discovery, revocation,
  public client registration, end session, authentication state JSON, and
  cancellation of in-flight requests. They also check which Swift and Kotlin
  error each `FfiError` variant becomes. The coverage is mapped in
  [docs/api-coverage.md](docs/api-coverage.md)
  ([#164](https://github.com/ProjectFlora/NativeOIDC/issues/164)).
- The adapter error paths are tested: on Android,
  `CallbackActivityNotRegistered` and `BrowserUnavailable` (with the
  callback route released); on macOS, a browser that cannot be opened
  (with the loopback listener released). The checks of the macOS smoke that
  need no browser moved to XCTest, so `swift test` reports them one by one
  ([#167](https://github.com/ProjectFlora/NativeOIDC/issues/167)).
- CI runs the Android emulator tests on API 35 as well as API 28. The
  release workflows still use API 28
  ([#166](https://github.com/ProjectFlora/NativeOIDC/issues/166)).
- CI runs only the jobs a change can affect, following the rules in
  [docs/ci-job-selection.md](docs/ci-job-selection.md). Unclassified paths,
  workflow changes, and `Cargo.toml`/`Cargo.lock` run everything, and a
  `CI result` check fails if a selected job did not pass. The Release
  workflow still runs every check
  ([#174](https://github.com/ProjectFlora/NativeOIDC/issues/174)).
- The Android jobs of CI and the Release workflow cache the Rust build for
  the host and both Android ABIs, keyed on the NDK version and the native
  API level
  ([#177](https://github.com/ProjectFlora/NativeOIDC/issues/177)).

### Documentation

- Record the decision to keep UniFFI pinned to 0.32.2, the latest release:
  the fix for the Swift 6 `SendingClosureRisksDataRace` error in the async
  foreign-trait helpers is merged upstream but not released. The record in
  [docs/dependency-maintenance.md](docs/dependency-maintenance.md) lists the
  steps for re-evaluating the pin when a newer release is published
  ([#66](https://github.com/ProjectFlora/NativeOIDC/issues/66)).
- Add the [loopback callback listener specification](docs/loopback-callback.md):
  the address, port, and template rules, routing, malformed, slow, and
  duplicate requests, port release, and cancellation, with a map of the Rust
  and Swift implementations and their tests, the differences between the two
  listeners, and the iOS/iPadOS and Android redirect matching rules
  ([#159](https://github.com/ProjectFlora/NativeOIDC/issues/159)).
- Add a manual [real system-browser verification](docs/real-browser-verification.md)
  for macOS and Windows, run for each release from the release procedure: the
  default `MacOSAuthorizationAdapter` and the Windows `AuthorizeAsync` open
  the authorization URL in the default browser, a local mock provider
  (`scripts/real_browser_mock_provider.py`) redirects the browser to the
  loopback callback, and the code exchange completes. Add
  `scripts/check-macos-real-browser.sh` and
  `scripts/check-windows-real-browser.ps1` to run it, and a result record
  for the release tracking issue. The macOS check is type-checked in CI
  ([#65](https://github.com/ProjectFlora/NativeOIDC/issues/65)).

### Distribution

- Published as a regular GitHub Release while remaining a pre-1.0 version,
  with the Apple XCFramework, Android AAR, Windows DLL/C ABI package, API
  documentation, and SHA-256 checksums. Each package carries `LICENSE`,
  `THIRD_PARTY_LICENSES.txt`, and `RUST_STANDARD_LIBRARY_COPYRIGHT.html`.
- The Android library is published to Maven Central as
  `net.project-flora.nativeoidc:native-oidc-android:0.8.0`. Swift Package
  Manager remains available through release tags.
- The public API and the serialized authentication state are unchanged from
  0.7.1.

### Known limitations

- Live identity-provider interoperability has not been validated, including
  token revocation.
- macOS and Windows CI does not open a real system browser. The real
  system-browser flow is checked by the manual verification above, and its
  result is recorded for each release
  ([#65](https://github.com/ProjectFlora/NativeOIDC/issues/65)).
- The release consumer fixtures for the Android AAR and the Apple
  XCFramework only construct the configuration object, and the SPM consumer
  runs a host-side smoke of the generated API without an authorization flow.
  The Windows C++ and .NET fixtures check the refresh and revocation
  success paths and the refresh and end-session error paths.
- The generated Swift API still requires the Swift 5 language mode: UniFFI
  stays at 0.32.2 until a release with the Swift 6 fix is published
  ([#133](https://github.com/ProjectFlora/NativeOIDC/issues/133)).
- The iOS authorization flow smoke has failed once on the iOS 27.2
  simulator with `authorizationSessionCouldNotStart`; a re-run passed
  ([#203](https://github.com/ProjectFlora/NativeOIDC/issues/203)).
- The ASCII armor of the Maven Central signature files carries a
  `Version: BCPG v@RELEASE_NAME@` header. The header is a comment and the
  signatures verify
  ([#169](https://github.com/ProjectFlora/NativeOIDC/issues/169)).
- SPM is supported only through release tags; depending on the `main`
  branch is not supported.

## [0.7.1] - 2026-11-20

### Changed

- The Release workflow checks the signing key at the key server before any
  package is built: a new `keyserver` job, which runs on every release
  dispatch (candidate and publish), derives the fingerprint of every primary
  key in the `GPG_PRIVATE_KEY` secret and requires each to resolve at
  `keys.openpgp.org` by fingerprint, retrying to absorb key-server
  propagation lag. The parser handles both a secret and a public key block
  (a secret key packet embeds the public key, RFC 9580 section 5.5.3, and
  the check derives the fingerprint from that embedded public part), but
  material without secret key packets fails: it cannot sign, so the run
  would break only at the Maven signing step. A public key absent from the
  key server failed v0.6.0's
  Maven Central sync validation, which is why v0.6.0 was never published
  there ([#131](https://github.com/ProjectFlora/NativeOIDC/issues/131),
  [#152](https://github.com/ProjectFlora/NativeOIDC/issues/152)).
- Add a former-URL SPM consumer job to the release consumer validation
  workflow: a clean macOS runner resolves `v0.6.0` from
  `ProjectFlora/AppAuth-Rust`, downloads the binary artifact through
  GitHub's repository redirect, runs the host-side FFI smoke, and builds
  for the iOS simulator
  ([#154](https://github.com/ProjectFlora/NativeOIDC/issues/154)). The
  renamed repository's tags are immutable, so this job is the only check
  of that redirect path: it runs on every dispatch, so the redirect keeps
  being exercised as new releases are validated.

### Fixed

- Ship license notices in every release package. The Apple and Windows
  zips and the Android AAR (on GitHub Releases and Maven Central) now
  contain `LICENSE`, `THIRD_PARTY_LICENSES.txt` (the notices for the Rust
  crates in `Cargo.lock`, generated with cargo-about, and for the standard
  library's compiler-builtins and libm) and
  `RUST_STANDARD_LIBRARY_COPYRIGHT.html` (the Rust toolchain's notice file
  for the standard library); the Windows zip previously had no `LICENSE`
  either. The release workflow builds every package with the same pinned
  Rust version. In the AAR they are in `classes.jar` under
  `META-INF/native-oidc/`. CI checks the dependency licenses with
  cargo-deny (`deny.toml`), and the consumer checks require the notice
  files. v0.1.0 through v0.7.0 shipped without the notices: their GitHub
  Releases now carry the notice files, and Maven
  Central users of v0.7.0 should move to this release
  ([#161](https://github.com/ProjectFlora/NativeOIDC/issues/161)).
- Start each release's generated notes at the previous release. Release
  commits are tagged off `main`, so GitHub started the notes of every
  release since v0.5.0 at `v0.4.0`, the last release tagged on `main`; the
  notes of v0.6.0 and v0.7.0 have been corrected
  ([#151](https://github.com/ProjectFlora/NativeOIDC/issues/151)).

### Documentation

- State that the public API targets Swift and Kotlin only, that Objective-C
  and Java applications should use an app-side wrapper (for example a Swift
  `@objc` class with completion handlers, or a Kotlin function returning a
  `CompletableFuture` or accepting a callback), in the README, the feature
  matrix, the shared user guide, the documentation index, and the API
  coverage matrix. Record the decision and rationale in
  [ROADMAP.md](ROADMAP.md)
  ([#144](https://github.com/ProjectFlora/NativeOIDC/issues/144)).
- Record in the migration section that SPM consumers pinning a release up
  to v0.6.0 on the former URL continue to work: the redirect covers both
  the git dependency and the release asset that those manifests download
  their XCFramework from ([#154](https://github.com/ProjectFlora/NativeOIDC/issues/154)).

### Distribution

- Published as a regular GitHub Release while remaining a pre-1.0 version,
  with the Apple XCFramework, Android AAR, Windows DLL/C ABI package, API
  documentation, and SHA-256 checksums. Each package now carries `LICENSE`,
  `THIRD_PARTY_LICENSES.txt`, and `RUST_STANDARD_LIBRARY_COPYRIGHT.html`.
- The Android library is published to Maven Central as
  `net.project-flora.nativeoidc:native-oidc-android:0.7.1`. Swift Package
  Manager remains available through release tags.
- The public API, behavior, and serialized authentication state are
  unchanged from 0.7.0.

### Known limitations

- Live identity-provider interoperability has not been validated, including
  token revocation.
- macOS and Windows tests do not automate the real system-browser flow.
- Release consumer fixtures exercise refresh and end-session error paths in
  the Windows C++ and .NET hosts and token revocation in the Windows .NET
  host only; the Android and Apple XCFramework fixtures only construct the
  configuration object, and the SPM consumer runs a host-side smoke of the
  generated API without an authorization flow.
- The ASCII armor of the Maven Central signature files carries a
  `Version: BCPG v@RELEASE_NAME@` header, as in 0.7.0. The header is a
  comment and the signatures verify
  ([#169](https://github.com/ProjectFlora/NativeOIDC/issues/169)).
- SPM is supported only through release tags; depending on the `main`
  branch is not supported.

## [0.7.0] - 2026-11-18

### Changed

- Rename the project from AppAuth-Rust to NativeOIDC
  ([#146](https://github.com/ProjectFlora/NativeOIDC/issues/146)). The
  repository moves to `ProjectFlora/NativeOIDC`, and every consumer-facing
  identifier changes: the SPM package, product, and Swift module
  (`NativeOIDC`); the Android Maven coordinates
  (`net.project-flora.nativeoidc:native-oidc-android`) and Kotlin packages
  (`net.projectflora.nativeoidc`, `uniffi.native_oidc`); the Windows DLL
  (`native_oidc.dll`), C header (`native_oidc_windows.h`) and identifiers
  (`native_oidc_windows_*`, `NATIVE_OIDC_WINDOWS_*`, `NativeOidcWindows*`), and
  .NET wrapper (`ProjectFlora.NativeOidc.NativeOidcWindows`); the release
  asset names; and the Rust crate (`native-oidc`). The API, behavior, and
  serialized authentication state are unchanged. Releases v0.1.0 through
  v0.6.0 keep their former names, and the former Maven coordinates are never
  published. See
  [Migrating from AppAuth-Rust](README.md#migrating-from-appauth-rust) for the
  full mapping.
- `scripts/check-spm-manifest.sh` accepts the original asset URLs of releases
  up to 0.6.0, published under the former repository name, and expects
  `AppAuthRust-Apple-*.zip` archives up to 0.6.0 and `NativeOIDC-Apple-*.zip`
  archives from 0.7.0. Binding generation and Android library staging clear
  their generated-only output directories first, so outputs from a build
  under the former name are not packaged.

### Documentation

- State that AppAuth-Rust is an independent project, not affiliated with the
  OpenID Foundation or the AppAuth projects, in the README, the documentation
  index, the Apple and Windows release-asset READMEs, and the Maven POM, and
  describe AppAuth-iOS and AppAuth-Android as reference implementations
  ([#145](https://github.com/ProjectFlora/NativeOIDC/issues/145)). Record
  the decision to rename the project to NativeOIDC in v0.7.0.
- Add `authors`, `description`, `license`, and `repository` to `Cargo.toml`,
  and set `publish = false` while crates.io publication is deferred.
- Correct the v0.6.0 notes: its Maven Central upload failed Maven Central's
  signature validation because the signing key's public key was not on a key
  server Maven Central checks, so v0.6.0 was never published there
  ([#131](https://github.com/ProjectFlora/NativeOIDC/issues/131)). It will not
  be republished under the former coordinates.

### Distribution

- Published as a regular GitHub Release while remaining a pre-1.0 version.
  Release assets include Apple XCFramework, Android AAR, Windows DLL/C ABI
  package, API documentation, and SHA-256 checksums, under the NativeOIDC
  names.
- First release published to Maven Central: the Android library is
  available as `net.project-flora.nativeoidc:native-oidc-android:0.7.0`
  ([#81](https://github.com/ProjectFlora/NativeOIDC/issues/81),
  [#131](https://github.com/ProjectFlora/NativeOIDC/issues/131)). Swift
  Package Manager remains available through release tags, now from
  `https://github.com/ProjectFlora/NativeOIDC`.

### Known limitations

- Live identity-provider interoperability has not been validated, including
  token revocation.
- macOS and Windows tests do not automate the real system-browser flow.
- Release consumer fixtures exercise refresh and end-session error paths in
  the Windows C++ and .NET hosts and token revocation in the Windows .NET
  host only; the Android and Apple XCFramework fixtures only construct the
  configuration object, and the SPM consumer runs a host-side smoke of the
  generated API without an authorization flow.
- SPM is supported only through release tags; depending on the `main`
  branch is not supported.
- `release-consumer.yml` validates releases from v0.7.0 only; releases up to
  v0.6.0 used the former names.
- Platform minimums and provider interoperability policies remain subject to
  the 1.0.0 readiness criteria in `ROADMAP.md`.

## [0.6.0] - 2026-11-17

### Added

- Publish the Android library to Maven Central as
  `net.project-flora.appauth:appauth-rust-android`
  ([#81](https://github.com/ProjectFlora/AppAuth-Rust/issues/81)). A
  publishing release run builds the library from the release tag, signs it,
  and uploads it through the Central Portal after the GitHub Release is
  created. The POM declares jna (as an AAR), kotlinx-coroutines-android, and
  androidx.browser, so consumers need a single dependency line. The
  publication ships sources and javadoc jars. Pull request CI and release
  candidate runs check the publication contents with
  `scripts/check-android-maven-publication.sh`.
- Validate the published Android library from Maven Central in the release
  consumer workflow ([#131](https://github.com/ProjectFlora/AppAuth-Rust/issues/131)).
  The `android_maven` job of `release-consumer.yml` resolves
  `net.project-flora.appauth:appauth-rust-android:X.Y.Z` from
  `mavenCentral()` with a single dependency line -- the consumer fixture
  forces verification of the POM's transitive dependencies -- and runs the
  full consumer smoke on an emulator. A fail-fast publication-status check
  rejects a version that was never published to Central before the emulator
  boots, and a retry loop over the full publication (the AAR, the POM, the
  module metadata, the sources and javadoc jars, and their signatures)
  absorbs the portal -> Central sync delay
  ([#137](https://github.com/ProjectFlora/AppAuth-Rust/issues/137)).

### Documentation

- Correct how the v0.5.0 notes describe the Apple release archive. The
  release builds the archive once and computes the manifest checksum from
  that build. The packaging script's in-run self-test re-zips the staged
  tree and re-runs `create-xcframework` for the Info.plist, so it shows
  only that those steps repeat byte-identically within one run on one
  machine, not that a rebuild or a build on another machine reproduces the
  archive. Pinning the toolchain records which toolchain built the archive;
  it does not keep rebuilt bytes from drifting. Main's `Package.swift` is
  never rewritten by the release workflow: the pipeline maintains the
  manifest only in the release commit at each tag, and main keeps the binary
  target last committed to it by hand, not the previous release's. See
  [Releasing](docs/releasing.md#what-the-packaging-self-test-checks).

### Changed

- Build and validate the Apple release archive with Xcode 26.6
  ([#135](https://github.com/ProjectFlora/AppAuth-Rust/issues/135)).
  App Store Connect requires apps built with Xcode 26 or later, but the
  release `apple` job was pinned to Xcode 16.4 on `macos-15`, and the
  release and published-release consumer checks used that image's default
  Xcode 16.4, so the distributed XCFramework was never validated with an
  Xcode that App Store Connect accepts. All Apple jobs of `release.yml`
  and `release-consumer.yml` now run on `macos-26` and select the same
  Xcode through `XCODE_VERSION`; every job records `xcodebuild` and Swift
  versions in its step summary. The `macos-26` image ships no iOS 18
  simulator runtime, so the release `apple` job installs iOS 18.6 with the
  new `scripts/install-ios-simulator-runtime.sh` and keeps running the iOS
  authorization flow on the iOS 18 deployment minimum. The published SPM
  consumer no longer tracks the image's default toolchain (the
  #107 policy below); it uses the release Xcode, and a newer Swift reaches
  it only when `XCODE_VERSION` is bumped. Regular CI's `macos-15` and
  `xcode-27` lanes are unchanged.
- Make the published SPM consumer's Swift language mode explicit
  ([#107](https://github.com/ProjectFlora/AppAuth-Rust/issues/107)). The
  `spm` job of `release-consumer.yml` generates a consumer package with
  `swift-tools-version: 6.0`, so the consumer already built in the Swift 6
  language mode while the published library pins its source target to
  Swift 5, and the job pinned no Xcode version; neither choice was
  documented, so a future failure of the job could not be attributed to a
  language-mode or toolchain decision. The workflow now records the
  `xcodebuild` and Swift versions in its step summary before building, and
  comments in the workflow, a comment in the generated consumer manifest,
  and a new "Swift language mode" section in
  [docs/distribution-channels.md](docs/distribution-channels.md) record
  the policy: the consumer deliberately builds in the Swift 6 language
  mode and tracks the current toolchain, the library's Swift 5 pin is a
  fact about the generated API tracked for removal in
  [#133](https://github.com/ProjectFlora/AppAuth-Rust/issues/133), and a
  toolchain upgrade that fails the post-publication audit is triaged with
  the recorded versions, fixed with a fixture pull request, or routed to
  #133 when it reflects an API shape a real Swift 6 consumer would hit.
  The consumer package's manifest is otherwise unchanged.
- Require the whole Apple packaging output directory to be absent.
  `scripts/package-apple-xcframework.sh` refused to start only when the
  staged package directory existed, while the CI workflows remove the whole
  `target/apple/release-package` output directory before each run; the
  guard and the CI operating model disagreed on what a clean state is. The
  guard now checks the whole output directory — an existing one, even an
  empty one, stops the run with a message naming that directory and the
  removal command — matching the CI wipe. Re-running after a failure, or
  to repackage a version, therefore requires
  `rm -rf target/apple/release-package`, which also removes archives of
  earlier runs; move any archive you keep elsewhere first. The self-test
  outputs are no longer pre-removed before they are created: with the guard
  guaranteeing an absent output directory, there is nothing from an earlier
  run to remove. The EXIT trap that removes them on every exit stays, so
  the run never leaves its self-test outputs behind. The in-run self-tests
  and the release archive are unchanged.
- Accept SSH origin remotes in the SPM manifest check.
  `scripts/check-spm-manifest.sh` derived the repository URL for local
  runs from the origin remote and accepted only `https://github.com`
  URLs, so a repository cloned with an SSH remote — `git@github.com:OWNER/REPO`
  or `ssh://git@github.com/OWNER/REPO`, with or without a `.git` suffix —
  failed with "Cannot derive the repository URL from origin remote" before
  it inspected the manifest. The check now normalizes all three remote
  forms to the canonical `https://github.com/OWNER/REPO` URL it derives in
  CI from `GITHUB_REPOSITORY`, so the manifest check runs from an https or
  an SSH clone alike.
- Report missing keys in the Apple Info.plist normalizer as a validation
  error. `scripts/normalize_xcframework_plist.py` read the keys it sorts
  and compares by before validating the slice set, so a plist missing
  `AvailableLibraries`, or a slice missing `LibraryIdentifier`,
  `SupportedPlatform`, or `SupportedArchitectures` — the shape a future
  Xcode might write if it renamed or dropped a key — stopped the release
  run with a Python traceback instead of a rejection message. The
  normalizer now checks those keys before rewriting: a missing key is
  reported as a message naming the plist, the library (or its index when
  the identifier itself is missing) and the key, and the plist is left
  untouched. Valid plists canonicalize exactly as before, so the release
  archive is unchanged.
- Clean up the Apple packaging self-test's scratch outputs on every exit.
  An EXIT trap now removes the scratch XCFramework, and the determinism
  zip, whenever the script exits any other way. Previously the scratch was
  removed only when its Info.plist comparison succeeded, so a failed
  comparison or an interruption stranded it in
  `target/apple/release-package`, outside the package directory the guard
  then checked; the next run then failed in `create-xcframework`, which
  refuses an existing output path, even after the user removed the package
  directory as the guard's message then directed.
- Record no owner in the Apple release archive. The zip normalizer
  rewrites the 12-byte local-header 0x5855 (Info-ZIP "UX") subfield to
  the 8-byte shape, dropping the uid/gid word, so the archive records no
  owner at all: a zeroed word would record root:root, and the staging
  user's uid/gid is a machine-state input that must not reach the
  published archive. The normalizer accepts only the extra subfield
  `ditto` writes, a 0x5855 subfield of 8 bytes in the central directory
  or 8 or 12 bytes in a local header (the 12-byte shape is rewritten to
  8 bytes), and rejects every other subfield: no owner (such as 0x7855
  "Ux" or 0x7875 "ux"), extended attribute (0x5835 XAttr, a rejection the
  code documented but never implemented) or timestamp (0x5455) can reach
  the published archive. It also rejects extra fields whose subfields
  overrun or leave trailing bytes, and checks that every extra field in
  the rebuilt archive is already normalized. It also verifies each entry's
  record before reading the data: the payload — the compressed data plus,
  for bit-3 entries, the 16-byte data descriptor that follows it — must
  run exactly to the next record, so a malformed record is reported as a
  range problem, not a data error; a bit-3 entry's data descriptor must
  carry the `PK\x07\x08` signature and the central directory's crc,
  compressed-size, and uncompressed-size words. The extra fields of the
  removed AppleDouble sidecars are no longer normalized or checked, and the
  normalizer's summary line no longer counts their words; their records
  are still range-, data-descriptor- and CRC-checked, and a macOS-only test
  confirms that the sidecars real `ditto` writes pass those checks. The
  published archive's bytes, and the manifest checksum computed from them,
  change; the in-run determinism self-test is unchanged.
- Parse the end-of-central-directory record once in the zip normalizer:
  the central directory walk returns the central directory offset, so the
  main path no longer rescans the archive for it. The normalized archive
  bytes are unchanged.

### Distribution

- Published as a regular GitHub Release while remaining a pre-1.0 version.
  Release assets include Apple XCFramework, Android AAR, Windows DLL/C ABI
  package, API documentation, and SHA-256 checksums.
- First release published to Maven Central: the Android library is
  available as `net.project-flora.appauth:appauth-rust-android:0.6.0`
  ([#81](https://github.com/ProjectFlora/AppAuth-Rust/issues/81)). The
  publication is signed and uploaded through the Central Portal after the
  GitHub Release is created, so a version that reaches Central always has a
  GitHub Release to cross-check against. Swift Package Manager remains
  available from 0.5.0 through release tags.

### Known limitations

- Live identity-provider interoperability has not been validated, including
  token revocation.
- macOS and Windows tests do not automate the real system-browser flow.
- Release consumer fixtures exercise refresh and end-session error paths in
  the Windows C++ and .NET hosts and token revocation in the Windows .NET
  host only; the Android and Apple XCFramework fixtures only construct the
  configuration object, and the SPM consumer runs a host-side smoke of the
  generated API without an authorization flow.
- SPM is supported only through release tags; depending on the `main`
  branch is not supported.
- Platform minimums and provider interoperability policies remain subject to
  the 1.0.0 readiness criteria in `ROADMAP.md`.

## [0.5.0] - 2026-11-14

### Security

- Complete iOS browser waits directly on cancellation and accept only one
  completion for the active operation. Exercise duplicate/stale completion,
  dismissal/start errors, cancellation and reuse in the simulator smoke flow.
- Cancel native refresh while it waits for authentication-state access; cover
  reserved/duplicate parameters through native refresh and package consumers.
- Validate current Apple/Android/Windows package consumers in PR CI, including
  Android callback-activity edge cases. Exclude Apple ZIP resource forks when
  locating packages and fail Windows consumer validation on native nonzero exits.

- Process Windows loopback connections concurrently (up to 32, with per-client
  time limits), so incomplete requests do not serially block callbacks. Abort
  and drain active connection tasks when the operation completes or is cancelled.
- Route malformed matching Android callbacks to core validation instead of
  silently leaving the operation pending.
- Disable native Apple/Android HTTP caching so Rust controls JWKS freshness.
  Avoid delayed iOS cancellation affecting a newer operation, and reject
  starting an already-cancelled macOS listener or iOS browser request.

- Reject duplicate or conflicting token/revocation error objects and preserve
  their HTTP status instead of interpreting an ambiguous error. Require HTTP
  200 for token issuance and revocation success; retain unexpected/retryable
  status codes, including 429/503, even with OAuth-shaped bodies. Valid OAuth
  error objects on 400/401 remain authorization-server errors.
- Reject reserved revocation endpoint query parameters and propagate core
  cancellation even when an HTTP transport ignores its cancellation handle.

- Reject malformed percent escapes and invalid UTF-8 in authorization/logout
  callback queries, empty authorization errors, and ambiguous configured
  callback queries. Reject reserved parameters in token endpoint queries before
  code exchange or refresh sends a request.

- Serialize JWKS retrieval across configuration clones and recheck the cache
  after waiting, avoiding duplicate successful refreshes and stale overwrites.
  Preserve valid cached keys on refresh failure, reject expired-key fallback,
  and allow independent cancellation while waiting or fetching.
- Honor all JWKS Cache-Control fields, subtract Age from freshness, and disable
  caching for ambiguous or malformed freshness directives and unsupported
  Expires-only policies.

- Validate ID Token exp, iat and optional nbf against one clock reading, with
  deterministic coverage of the inclusive 60-second skew boundary. Reject
  malformed non-null nbf values and use overflow-safe time comparisons.

- Reject token success responses containing duplicate top-level JSON member
  names or an `error` member, preventing ambiguous responses from being
  accepted during code exchange or refresh.

### Changed

- Support Swift Package Manager as an Apple distribution channel: the
  release workflow computes the release archive's SHA-256 checksum, writes
  it and the archive URL into `Package.swift` as a release commit, and
  creates the version tag on top of it, so the manifest is maintained by
  the pipeline instead of by hand. The release preparation pull request
  (version, changelog, docs) is the only manual step before dispatch; see
  [Releasing](docs/releasing.md).
- Make the Apple release archive reproducible: the packaging step pins
  entry timestamps and metadata, normalizes the zip and the xcframework
  Info.plist, and requires a second in-run build to be byte-identical, so
  the checksum recorded in the manifest is stable and verifiable.
- Pin the release apple job to exact Rust and Xcode toolchain versions and
  record them in the run summary, so the archive's bytes — and the manifest
  checksum computed from them — cannot drift with a stable release or a
  runner image update.
- Published release consumer validation covers the SPM channel: an external
  consumer package resolves the release tag as a remote dependency, runs a
  host-side smoke of the generated API, and builds for the iOS simulator
  (the arm64 slice the release xcframework ships).
- CI now checks that the committed `Package.swift` binary target stays
  consistent: a canonical asset URL, a SHA-256 checksum, and a release
  version that never leads the Cargo version (main intentionally keeps the
  previous release's binary target).

### Distribution

- Published as a regular GitHub Release while remaining a pre-1.0 version.
  Release assets include Apple XCFramework, Android AAR, Windows DLL/C ABI
  package, API documentation, and SHA-256 checksums.
- First release available through Swift Package Manager: depend on
  `https://github.com/ProjectFlora/AppAuth-Rust` from `0.5.0` and use the
  `AppAuthRust` library product.

### Known limitations

- Maven Central publication of the Android AAR is not included; it is
  planned for 0.6.0 (#81). Install the AAR from the GitHub Release assets.
- SPM is supported only through release tags; depending on the `main`
  branch is not supported.
- Live identity-provider interoperability has not been validated, including
  token revocation.
- macOS and Windows tests do not automate the real system-browser flow.
- Release consumer fixtures exercise refresh and end-session error paths in
  the Windows C++ and .NET hosts and token revocation in the Windows .NET
  host only; the Android and Apple XCFramework fixtures only construct the
  configuration object, and the SPM consumer runs a host-side smoke of the
  generated API without an authorization flow.
- Platform minimums and provider interoperability policies remain subject to
  the 1.0.0 readiness criteria in `ROADMAP.md`.

## [0.4.0] - 2026-11-12

### Added

- Token refresh through the Windows C ABI `appauth_windows_refresh` and the
  .NET `AppAuthWindows.RefreshAsync` wrapper. A successful result returns the
  updated serialized authentication state, which the host must persist.
- OIDC end-session (RP-Initiated Logout) through the Windows C ABI
  `appauth_windows_end_session` and the .NET `AppAuthWindows.EndSessionAsync`
  wrapper. This brings the Windows C ABI to parity with the UniFFI operation
  surface: authorization, refresh, end-session, and revocation.

### Distribution

- Published as a regular GitHub Release while remaining a pre-1.0 version.
  Release assets include Apple XCFramework, Android AAR, Windows DLL/C ABI
  package, API documentation, and SHA-256 checksums.

### Known limitations

- Live identity-provider interoperability has not been validated, including
  token revocation.
- macOS and Windows tests do not automate the real system-browser flow.
- The Windows C ABI exposes authorization, refresh, end-session, and token
  revocation, matching the UniFFI operation surface.
- Release consumer fixtures exercise refresh and end-session error paths in
  the Windows C++ and .NET hosts and token revocation in the Windows .NET
  host only; the Apple and Android fixtures only construct the configuration
  object.
- Platform minimums and provider interoperability policies remain subject to
  the 1.0.0 readiness criteria in `ROADMAP.md`.

## [0.3.0] - 2026-11-12

### Added

- OAuth 2.0 Token Revocation (RFC 7009) through discovered or explicitly
  configured HTTPS endpoints for Rust, UniFFI, and Windows C ABI public-client
  APIs.

### Documentation

- Align distribution documentation with the published v0.3.0 assets, including
  download links, checksum verification, and the distinction between persistent
  release assets and temporary CI validation artifacts.

### Distribution

- Published as a regular GitHub Release while remaining a pre-1.0 version.
  Release assets include Apple XCFramework, Android AAR, Windows DLL/C ABI
  package, API documentation, and SHA-256 checksums.

### Known limitations

- Live identity-provider interoperability has not been validated, including
  token revocation.
- macOS and Windows tests do not automate the real system-browser flow.
- The Windows C ABI exposes authorization and token revocation, but not
  refresh or end-session.
- Release consumer fixtures exercise token revocation only in the Windows .NET
  host; the Apple and Android fixtures do not.
- Platform minimums and provider interoperability policies remain subject to
  the 1.0.0 readiness criteria in `ROADMAP.md`.

## [0.2.0] - 2026-11-10

### Added

- Windows desktop authorization through the system browser and loopback
  callback, with a cancellable C ABI and C++/.NET interop.
- Windows DLL/C ABI package generation and Windows adapter tests in CI.

### Validation

- iOS simulator and Android emulator authorization flows use local mock
  providers; macOS loopback and Windows adapter flows have mock/test coverage.

### Distribution

- Published as a regular GitHub Release while remaining a pre-1.0 version.
  Release assets include Apple XCFramework, Android AAR, Windows DLL/C ABI
  package, API documentation, and SHA-256 checksums.

### Known limitations

- Live identity-provider interoperability has not been validated.
- macOS and Windows tests do not automate the real system-browser flow.
- Platform minimums and provider interoperability policies remain subject to
  the 1.0.0 readiness criteria in `ROADMAP.md`.

## [0.1.0] - 2026-11-09

### Added

- Initial OAuth 2.0 Authorization Code + PKCE and OpenID Connect core,
  including discovery, refreshable serializable authentication state, ID Token
  validation, end-session, and public-client dynamic registration.
- UniFFI-generated Swift and Kotlin APIs and native authorization adapters for
  iOS/iPadOS, macOS, and Android.
- Initial Apple XCFramework, Android AAR, API documentation, and checksums.

### Security

- Native public clients do not embed client secrets. Authorization uses
  external browsers rather than embedded WebViews.
- ID Tokens accept RS256 and ES256 only and are checked against issuer JWKS,
  required claims, and the request nonce.
