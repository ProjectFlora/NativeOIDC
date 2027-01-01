# Public API coverage

Return to the [documentation index](README.md). Initial source inventory:
`d0e4aa37acd801bb367bd533841616bd2a5ed775`. This document accompanies the source
revision being read; it is not evidence that all examples were executed.
Update the inventory when a public operation, record, error or adapter changes.
The [OIDC platform evaluation](oidc-platform-evaluation.md) rechecked this
table against v0.9.0 (`b51065e`); it adds the Linux view and the
specification differences. The table below describes v0.12.0: v0.10.0 added
the validated ID Token claims, trusted audiences, and the public renames,
v0.11.0 added `max_age` and the explicit `iss` requirement, and v0.12.0 adds
the 60-second deadline of the supplied HTTP transports. The store rows
describe the unreleased v1.2.0
([#489](https://github.com/ProjectFlora/NativeOIDC/issues/489),
[#491](https://github.com/ProjectFlora/NativeOIDC/issues/491)); Swift and
Kotlin tests of host stores belong to
[#490](https://github.com/ProjectFlora/NativeOIDC/issues/490).

On Linux, the Rust core column applies, and every "Host" cell also covers
browser launch and callback capture: there is no Linux adapter or loopback
listener, and Linux is not supported in 1.0.0 (see the
[Linux delivery decision](../ROADMAP.md#confirmed-decisions)).

## Operations by language

UniFFI names below are the Rust source names from [ffi.rs](../src/ffi.rs).
Swift and Kotlin bindings use generated language spellings. Windows C++ uses
the [ABI reference](windows-api.md); .NET uses `NativeOidcWindows` methods.
“Host” means application work is required; “not exposed” is a binding limit.
Swift and Kotlin are the only supported public API languages for Apple and
Android; Objective-C and Java are out of scope — see [supported application
languages](user-guide.md#supported-application-languages).

| Operation | Rust core | Swift / Kotlin (UniFFI) | Windows C++ | Windows .NET |
| --- | --- | --- | --- | --- |
| Discovery | `ServiceConfiguration::discover` | `FfiServiceConfiguration::discover` | `issuer` in operation JSON; no standalone call | Same JSON via operation methods |
| Explicit endpoints / OIDC | `ServiceConfiguration::new`, `with_id_token_validation`, `with_trusted_audiences`, `with_authorization_response_iss_required` | Same methods on `FfiServiceConfiguration` | Operation JSON endpoint fields, `trusted_audiences`, `authorization_response_iss_required` (authorize) | Same JSON |
| Optional endpoints | `with_end_session_endpoint`, `with_revocation_endpoint`, `with_registration_endpoint` | Same methods on `FfiServiceConfiguration` | End-session/revocation endpoint fields; registration not exposed | Same JSON; registration not exposed |
| Configuration inspection | Eight endpoint/issuer getters, plus `trusted_audiences` and `authorization_response_iss_required` | Seven getters: authorization/token/revocation endpoint, issuer, JWKS, trusted audiences, `iss` requirement | Not exposed | Not exposed |
| Prepare authorization | `AuthorizationRequest::new`, `begin` | `begin_authorization`, `FfiAuthorizationOptions` | Integrated in `native_oidc_windows_authorize` | `AuthorizeAsync` |
| Additional request parameters | `with_additional_parameter`, `with_additional_token_parameter` | Options' `additional_parameters`, `additional_token_parameters` | Same authorize JSON arrays | Same JSON |
| Authorization URL / nonce | `AuthorizationSession::authorization_url`, `nonce` | Same methods on `FfiAuthorizationSession` | Managed internally, not exposed separately | Same |
| Browser and callback lifecycle | Host | `IOSAuthorizationAdapter`, `MacOSAuthorizationAdapter`, `AndroidAuthorizationAdapter` | Integrated authorize browser/loopback | Via `AuthorizeAsync` |
| Callback validation / exchange | `parse_redirect`, `exchange_code` | Same session methods; exchange returns state | Integrated authorize | Integrated authorize |
| Response inspection | `AuthorizationResponse::{code,state,additional_parameters}` | Same getters on `FfiAuthorizationResponse` | State JSON only | State JSON only |
| Create state after exchange | `AuthorizationSession::authentication_state` | Exchange returns `FfiAuthenticationState` | Authorize returns state JSON | Authorize returns state JSON |
| Other state construction | `AuthenticationState::{new,new_with_oidc_nonce}` | Only `from_json`; no token-based constructor | No separate constructor | No separate constructor |
| Token / expiry / expiry check | `AuthenticationState::{token_response,expires_at,is_expired_at}` | Same methods on `FfiAuthenticationState` | Host reads JSON / compares timestamp | Host reads JSON / compares timestamp |
| Serialize / restore | Serde on `AuthenticationState` | `to_json`, `from_json` | Returned JSON / refresh `state` object | Same JSON |
| Secure persistence | Host | Host | Host | Host |
| Optional state store contract | `AuthenticationStateStore::{load,save,delete}`, `StoreError` | `NativeAuthenticationStateStore`, `FfiStoreError` | `NativeOidcWindowsStateStore` callbacks, `NativeOidcWindowsStoreStatus` | `IAuthenticationStateStore`, `StateStoreException` |
| Session bound to a store | `StoredSession::{create,restore,state,has_unsaved_changes,save,refresh,sign_out}` | `FfiStoredSession` with the same operations, `restore_stored_session`; the state is read with `token_response`, `id_token_claims`, `expires_at`, `is_expired_at` | `native_oidc_windows_stored_session_{create,restore,state,has_unsaved_changes,save,refresh,sign_out,free}` | `StoredSession` with the same operations; `StoredSessionException` |
| Store test support | `InMemoryStateStore`, `check_state_store_conformance` | `new_in_memory_state_store`, `check_state_store_conformance` | `native_oidc_windows_check_state_store_conformance`; no in-memory store | `CheckStateStoreConformanceAsync`; no in-memory store |
| Refresh / extra parameters | `refresh`, `refresh_with_additional_parameters` | `FfiAuthenticationState::refresh` with parameters | `native_oidc_windows_refresh`, JSON parameters | `RefreshAsync` |
| Prepare end-session | `EndSessionRequest::{new,with_id_token_hint,with_logout_hint,with_ui_locales,with_post_logout_redirect_uri,begin}` | `begin_end_session`, `FfiEndSessionOptions` | `native_oidc_windows_end_session` | `EndSessionAsync` |
| Logout URL / callback | `EndSessionSession::{end_session_url,parse_redirect}` | Same methods on `FfiEndSessionSession` | Integrated browser/loopback | Integrated browser/loopback |
| Logout browser lifecycle | Host | Host; authorization adapters have no logout method | Integrated | Integrated |
| Logout response | `EndSessionResponse::{state,additional_parameters}` | `FfiEndSessionResponse` record | Result JSON | Result JSON |
| Token revocation | `revoke_token`, `RevocationTokenType` | `revoke`, string type hint | `native_oidc_windows_revoke` | `RevokeAsync` |
| Public-client registration | `ClientRegistrationRequest::{new,with_client_name,with_initial_access_token,register}`, response `client_id` | `register_public_client`, `FfiRegistrationOptions`, response `client_id` | Not exposed | Not exposed |
| Cancellation signal | `CancellationHandle::{new,cancel,is_cancelled,cancelled}` | Same methods on `FfiCancellationHandle`; adapter `cancel` | `native_oidc_windows_cancellation_{new,cancel,free}` | `CancellationToken` |
| HTTP transport | `HttpTransport::execute`, `ReqwestTransport::new` | `NativeHttpTransport::execute`; supplied native implementations | Internal | Internal |
| Error handling | `AuthError`, `Result` | `FfiError` and adapter errors | Result status/value/free | Exceptions from wrapper |
| Local sign-out | Host, or `StoredSession::sign_out` | Host, or `FfiStoredSession::sign_out` | Host, or `native_oidc_windows_stored_session_sign_out` | Host, or `StoredSession.SignOutAsync` |
| Validated ID Token claims (issuer, subject) | `AuthenticationState::id_token_claims`, `IdTokenClaims` | `FfiAuthenticationState::id_token_claims`, `FfiIdTokenClaims` | `native_oidc_windows_id_token_claims` with state JSON | `GetIdTokenClaims` |

## Public data and support types

The operation table includes all public constructors and methods in the core
and UniFFI facade. These records and enums form their input/output contracts:

- Core `TokenResponse`: access token, type, optional lifetime/refresh token/
  scope/ID Token, and additional JSON-valued parameters. `RevocationTokenType`:
  `AccessToken` or `RefreshToken`. `AuthenticationState` implements Serde.
- Core `IdTokenClaims` and UniFFI `FfiIdTokenClaims`: `iss`, `sub`, `aud`,
  `exp`, `iat`, optional `auth_time`/`acr`/`amr`/`azp`, and the other claims
  as JSON values (`FfiJsonParameter` in UniFFI). Bind accounts to `iss` and
  `sub` together and compare a UserInfo `sub` with this `sub`; see
  [Identify the signed-in user](user-guide.md#identify-the-signed-in-user).
- Core `HttpRequest` and `HttpResponse`: method/URL or status, headers and body;
  `HttpTransport` and `ReqwestTransport` define execution. `CancellationHandle`
  is cloneable and has a default constructor.
- UniFFI HTTP records: `FfiHttpHeader` (name/value bytes), `FfiHttpRequest`
  (method/URL/headers/body), `FfiHttpResponse` (status/headers/body).
- UniFFI parameter records: `FfiParameter` (name/value strings),
  `FfiJsonParameter` (name/value_json). `FfiTokenResponse` mirrors token fields,
  with additional JSON values represented by `FfiJsonParameter`.
- UniFFI options: `FfiAuthorizationOptions` (client, redirect, scopes,
  optional `max_age` in seconds, both parameter arrays),
  `FfiRegistrationOptions` (redirects, optional client name
  and initial access token), `FfiEndSessionOptions` (client, optional ID Token
  hint and redirect). `FfiClientRegistrationResponse` exposes `client_id`;
  `FfiEndSessionResponse` exposes state and additional parameters.
- Store errors: core `StoreError`, `StoredSessionError`, and
  `StoreConformanceError`; UniFFI `FfiStoreError`, `FfiStoredSessionError`, and
  `FfiStoreConformanceError`. They are separate from `AuthError` and
  `FfiError`, which are unchanged. `RefreshedButNotSaved` means that the
  refresh succeeded and only saving failed: the session holds the new tokens,
  and `save` retries without another refresh. `FfiStoredSessionError.Auth`
  does not carry the transport's diagnostic message, and replaces an OAuth
  error code that is not a standard one with `unrecognized_error`, because
  the Kotlin `message` prints the nested error. The core error keeps both,
  and leaves them out of its `Debug` and `Display` forms.
- Errors: [core enum](../src/error.rs), [UniFFI enum](../src/ffi.rs), and
  [cross-language error categories](user-guide.md#cancellation-timeouts-and-errors).
- Native adapters: Swift authorization initializers, `authorize` and `cancel`,
  iOS presentation context and ephemeral-session option, macOS browser-opening
  closure, Android redirect configuration, adapter exceptions and callback activity. See
  [Apple source](../Sources/NativeOIDC/IOSAuthorizationAdapter.swift),
  [macOS source](../Sources/NativeOIDC/MacOSAuthorizationAdapter.swift),
  [Android source](../native/android/src/main/kotlin/net/projectflora/nativeoidc/AndroidAuthorizationAdapter.kt)
  and [internal redirect selection implementation](../native/android/src/main/kotlin/net/projectflora/nativeoidc/AndroidRedirectSelector.kt)
  (the selector is not public API).
- All Windows handles, aliases, status constants, exported functions, and
  wrapper types and methods are listed in the [Windows reference](windows-api.md).

## Swift UniFFI Operation and Error Coverage

The test IDs below live in `SwiftTests/NativeOIDCTests/NativeOIDCTests.swift` and exercise the generated UniFFI bindings through the scripted transports of [issue #164](https://github.com/ProjectFlora/NativeOIDC/issues/164). No test performs network I/O.

### Operations

| Group | Test IDs | Operation |
| --- | --- | --- |
| Discovery (D) | D1–D7 | `FfiServiceConfiguration.discover` |
| Revocation (R) | R1–R7 | `NativeOIDC.revoke` |
| Registration (G) | G1–G7 | `NativeOIDC.registerPublicClient` |
| End session (E) | E1–E6 | `NativeOIDC.beginEndSession`, `FfiEndSessionSession.parseRedirect` |
| State JSON (S) | S1–S3 | `FfiAuthenticationState.fromJson`, `FfiAuthenticationState.toJson`, `FfiAuthenticationState.idTokenClaims` |
| Cancellation (C) | C1–C5 | in-flight `FfiCancellationHandle` cancellation of `discover`, `revoke`, `registerPublicClient`, and `refresh` |

Success paths: D1, R1, R2, G1, E1, E6, S1, and S3 assert the returned values (discovery endpoints, request method/URL/body, `client_id`, end-session state and additional parameters, the end-session `logout_hint` and `ui_locales` query values, the `toJson`/`fromJson` round trip, and the ID Token claims of saved state).

### `FfiError` variants

| Variant | Test IDs | How the fixtures produce it |
| --- | --- | --- |
| `.InvalidInput` | D5, R3, R4, G5, G6, E4, E5, S2 | invalid input or a missing endpoint. D5, R3, R4, G5, and G6 also assert the transport recorded no request, so validation must happen before any request; E4, E5, and S2 are synchronous and take no transport |
| `.InvalidResponse` | D3, D4, G3, E2, E3 | malformed or semantically invalid data: non-JSON discovery body, discovery `issuer` mismatch, `client_secret` in a public registration, a mismatched end-session state (same callback URI as E1, varied state), and `parseRedirect` without a configured redirect |
| `.HttpStatus` | D2, R6, G4 | non-OAuth HTTP statuses (404, 503, 500) that must not be parsed as OAuth error bodies |
| `.AuthorizationServer` | R5 | OAuth error body on a 400 from the revocation endpoint |
| `.ClientRegistrationServer` | G2 | registration error body on a 400, asserted distinct from `.AuthorizationServer` |
| `.TransportFailure` | D6, D7, R7, G7 | a transport that throws: D6 converts a `FfiError` thrown by the transport, D7 converts an unexpected Swift error (`URLError`) to the fixed text `"HTTP transport failed"`, and R7 and G7 carry the transport's own message |
| `.Cancelled` | C1, C2, C3, C4, C5 | C1–C4 cancel a request in flight (each waits for transport entry before cancelling; C4 also asserts the token state is unchanged). C5 uses a transport that never answers after the handle fires, so the result can only come from the Rust core racing the handle rather than waiting on the transport |
| `.Clock` | — | not triggerable from these fixtures; see below |
| `.Randomness` | — | not triggerable from these fixtures; see below |
| `.Internal` | — | not triggerable from these fixtures; see below |

### Variants these fixtures cannot produce

- **`.Clock`** — produced only when `SystemTime::now()` predates the Unix epoch, during state construction in [src/authorization/state.rs](../src/authorization/state.rs) and ID Token validation in [src/id_token.rs](../src/id_token.rs). No scripted fixture can make the host clock misbehave, and the C4–C5 refreshes are cancelled before they reach state construction. Rust unit tests cover the mapping.
- **`.Randomness`** — produced only when the platform secure random generator fails (the `random_token` used for the E1 end-session state and the authorization path in [src/pkce.rs](../src/pkce.rs)). The fixtures cannot make the OS CSPRNG fail, so the variant is unreachable through the generated bindings without fault injection. Rust unit tests cover the mapping.
- **`.Internal`** — produced only if `FfiAuthenticationState.toJson` fails to serialize the state (serde, in [src/ffi.rs](../src/ffi.rs)). The state shape contains only strings, integers, and options, which serde always serializes, so the S1 round trip cannot fail this way and no fixture can force it.

## Kotlin UniFFI Operation and Error Coverage

The test IDs below live in
`native/android/src/androidTest/kotlin/net/projectflora/nativeoidc/UniFfiOperationCoverageTest.kt`
and exercise the generated UniFFI bindings through the scripted transports of
[issue #164](https://github.com/ProjectFlora/NativeOIDC/issues/164). No test
performs network I/O. The class runs in instrumented (`androidTest`)
execution on an emulator: the Rust library ships as a native `jniLibs` entry,
so the JVM unit tests cannot load it.

### Operations

| Group | Test IDs | Operation |
| --- | --- | --- |
| Discovery (D) | D1–D7 | `FfiServiceConfiguration.discover` |
| Revocation (R) | R1–R7 | `revoke` |
| Registration (G) | G1–G7 | `registerPublicClient` |
| End session (E) | E1–E6 | `beginEndSession`, `FfiEndSessionSession.parseRedirect` |
| State JSON (S) | S1–S3 | `FfiAuthenticationState.fromJson`, `FfiAuthenticationState.toJson`, `FfiAuthenticationState.idTokenClaims` |
| Cancellation (C) | C1–C5 | in-flight `FfiCancellationHandle` cancellation of `discover`, `revoke`, `registerPublicClient`, and `refresh` |

Success paths: D1, R1, R2, G1, E1, E6, S1, and S3 assert the returned values (discovery endpoints, request method/URL/body, `client_id`, end-session state and additional parameters, the end-session `logout_hint` and `ui_locales` query values, the `toJson`/`fromJson` round trip, and the ID Token claims of saved state).

### `FfiException` variants

| Variant | Test IDs | How the fixtures produce it |
| --- | --- | --- |
| `FfiException.InvalidInput` | D5, R3, R4, G5, G6, E4, E5, S2 | invalid input or a missing endpoint. D5, R3, R4, G5, and G6 also assert the transport recorded no request, so validation must happen before any request; E4, E5, and S2 are synchronous and take no transport |
| `FfiException.InvalidResponse` | D3, D4, G3, E2, E3 | malformed or semantically invalid data: non-JSON discovery body, discovery `issuer` mismatch, `client_secret` in a public registration, a mismatched end-session state (same callback URI as E1, varied state), and `parseRedirect` without a configured redirect |
| `FfiException.HttpStatus` | D2, R6, G4 | non-OAuth HTTP statuses (404, 503, 500) that must not be parsed as OAuth error bodies |
| `FfiException.AuthorizationServer` | R5 | OAuth error body on a 400 from the revocation endpoint |
| `FfiException.ClientRegistrationServer` | G2 | registration error body on a 400, asserted distinct from `FfiException.AuthorizationServer` |
| `FfiException.TransportFailure` | D6, D7, R7, G7 | a transport that throws: D6 converts a `FfiException` thrown by the transport, D7 converts an unexpected Kotlin error (`IllegalStateException`) to the fixed text `"HTTP transport failed"`, and R7 and G7 carry the transport's own message |
| `FfiException.Cancelled` | C1, C2, C3, C4, C5 | C1–C4 cancel a request in flight (each waits for transport entry before cancelling; C4 also asserts the token state is unchanged). C5 uses a transport that never answers after the handle fires, so the result can only come from the Rust core racing the handle rather than waiting on the transport |
| `FfiException.Clock` | — | not triggerable from these fixtures; see below |
| `FfiException.Randomness` | — | not triggerable from these fixtures; see below |
| `FfiException.Internal` | — | not triggerable from these fixtures; see below |

### Variants these fixtures cannot produce

- **`FfiException.Clock`** — produced only when `SystemTime::now()` predates the Unix epoch, during state construction in [src/authorization/state.rs](../src/authorization/state.rs) and ID Token validation in [src/id_token.rs](../src/id_token.rs). No scripted fixture can make the host clock misbehave, and the C4–C5 refreshes are cancelled before they reach state construction. Rust unit tests cover the mapping.
- **`FfiException.Randomness`** — produced only when the platform secure random generator fails (the `random_token` used for the E1 end-session state and the authorization path in [src/pkce.rs](../src/pkce.rs)). The fixtures cannot make the OS CSPRNG fail, so the variant is unreachable through the generated bindings without fault injection. Rust unit tests cover the mapping.
- **`FfiException.Internal`** — produced only if `FfiAuthenticationState.toJson` fails to serialize the state (serde, in [src/ffi.rs](../src/ffi.rs)). The state shape contains only strings, integers, and options, which serde always serializes, so the S1 round trip cannot fail this way and no fixture can force it.

## Documentation, examples and verification


The following is a source-to-check map, not a report of successful runs.
Run the affected commands and record the commit/run URL when updating a guide.

| Operation group | Explanation / existing example | Verification source | Language guides |
| --- | --- | --- | --- |
| Signed-in user (validated ID Token claims) | [Identify the signed-in user](user-guide.md#identify-the-signed-in-user) | Core/FFI state, refresh, and Windows ABI unit tests; Swift and Kotlin S3; Windows consumer fixtures (C++ and .NET read the claims of saved state) | Swift: [guide](swift-guide.md#signed-in-user); Kotlin: [guide](kotlin-guide.md#3-authorization-tokens-and-expiry); C++: [guide](windows-cpp-guide.md#signed-in-user); .NET: [guide](windows-dotnet-guide.md#signed-in-user) |
| Configuration, authorize, callback, exchange, nonce | [Shared guide](user-guide.md), [Rust example](../examples/manual_authorization.rs), [native notes](../README.md#native-bindings) | [Protocol integration](../tests/protocol_integration.rs), core/FFI unit tests, native flow scripts below | Swift: [configuration](swift-guide.md#configuration-transport-and-callbacks), [authorization](swift-guide.md#authorization), [tokens](swift-guide.md#token-access-and-expiry); Kotlin: [guide](kotlin-guide.md#3-authorization-tokens-and-expiry); C++: [guide](windows-cpp-guide.md#3-authorization-tokens-and-expiry); .NET: [guide](windows-dotnet-guide.md#3-authorization-tokens-and-expiry) |
| Tokens, expiry, save/restore, refresh | [State lifecycle](user-guide.md#save-restore-and-refresh), [Windows JSON example](../native/windows/README.md#token-refresh) | Core/FFI state and refresh unit tests; Windows consumer fixtures (C++ and .NET refresh success against a local mock provider) | Swift: [persistence](swift-guide.md#secure-state-persistence), [refresh](swift-guide.md#refresh); Kotlin: [guide](kotlin-guide.md#4-secure-persistence-and-restoration); C++: [guide](windows-cpp-guide.md#4-secure-persistence-and-restoration); .NET: [guide](windows-dotnet-guide.md#4-secure-persistence-and-restoration) |
| Optional state store | [Store author guide](state-store-guide.md), [Windows store reference](windows-api.md#host-supplied-state-store) | Core/FFI conformance tests; the Swift Keychain and Kotlin Keystore example stores run the conformance check and the stored-session lifecycle in the consumer fixtures; the Windows consumers run a stored session with a callback store (C++) and the DPAPI example store (.NET); the Windows guide fixtures compile the guide's store blocks | Swift: [guide](swift-guide.md#store-backed-state-optional); Kotlin: [guide](kotlin-guide.md#store-backed-state-optional); C++: [guide](windows-cpp-guide.md#store-backed-state-optional); .NET: [guide](windows-dotnet-guide.md#store-backed-state-optional) |
| End-session, revoke, local deletion | [Logout policy](user-guide.md#logout-revocation-and-local-deletion), [Windows examples](../native/windows/README.md#end-session) | Core/FFI and Windows unit tests; Windows consumer fixtures (C++ and .NET revoke success against a local mock provider; end-session error paths only) | Swift: [guide](swift-guide.md#end-session-and-revocation); Kotlin: [guide](kotlin-guide.md#6-end-session-revocation-and-local-sign-out); C++: [guide](windows-cpp-guide.md#6-end-session-revocation-and-local-sign-out); .NET: [guide](windows-dotnet-guide.md#6-end-session-revocation-and-local-sign-out) |
| Registration and additional parameters | [API reference entry points](README.md#api-reference), core/FFI source | Protocol integration and core/FFI unit tests | Swift: [registration](swift-guide.md#dynamic-registration), [authorization options](swift-guide.md#authorization-options); Kotlin: [guide](kotlin-guide.md#7-dynamic-registration-and-additional-parameters); C++: [guide and Windows limit](windows-cpp-guide.md#7-dynamic-registration-and-additional-parameters); .NET: [guide and Windows limit](windows-dotnet-guide.md#7-dynamic-registration-and-additional-parameters) |
| Cancellation, errors, transport | [Shared error guide](user-guide.md#cancellation-timeouts-and-errors), [Windows contract](windows-api.md) | Core/FFI unit tests, native lifecycle/transport tests, per-platform 60-second deadline tests (Rust, Swift, Android) | Swift: [guide](swift-guide.md#cancellation-and-errors); Kotlin: [guide](kotlin-guide.md#8-cancellation-errors-and-lifecycle); C++: [guide](windows-cpp-guide.md#8-cancellation-errors-and-lifecycle); .NET: [guide](windows-dotnet-guide.md#8-cancellation-errors-and-lifecycle) |
| Installation and public binding calls | [Language entry points](README.md) | [Consumer fixtures](../native/consumer-smoke), release consumer scripts | Swift: [guide](swift-guide.md#installation), [XCFramework](swift-xcframework.md); Kotlin: [guide](kotlin-guide.md#1-versions-installation-and-imports); C++: [guide](windows-cpp-guide.md#1-versions-installation-and-build); .NET: [guide](windows-dotnet-guide.md#1-versions-installation-and-build). Each release publishes these documents as a version-matched set ([documentation index](README.md#api-reference)) |

Repository checks:

```sh
cargo doc --locked --no-deps
cargo test --locked --doc
cargo check --locked --example manual_authorization
cargo test --locked --workspace --all-targets --all-features
```

Platform checks require their host SDKs and tools:

- Apple: `scripts/check-apple-adapters.sh`,
  `scripts/check-ios-authorization-flow.sh`,
  `scripts/check-apple-release-consumer.sh <archive>`.
- Android: `./native/android/gradlew -p native/android testDebugUnitTest`,
  `./native/android/gradlew -p native/android connectedDebugAndroidTest`,
  `scripts/check-android-release-consumer.sh <aar>`.
- Windows: `scripts/check-windows-release-consumer.ps1 -Package <archive>`;
  C++ and .NET use the same packaged DLL. Each refreshes and revokes against
  a fresh local mock provider (`native/consumer-smoke/windows/mock-provider`),
  which checks the requests it receives, and runs a stored session with a
  host-supplied store: callbacks in C++, and an example DPAPI store in .NET,
  which the NuGet consumer shares. The same script builds the
  [C++ guide](windows-cpp-guide.md)'s `cpp` blocks and runs them against the
  provider's `guide` mode, and the [.NET guide](windows-dotnet-guide.md)'s
  `csharp` blocks against its `dotnet-guide` mode. Windows unit tests
  additionally exercise mock callback and protocol behavior.

The Swift guide's examples are mirrored in the Apple release consumer app
(`native/consumer-smoke/apple`) and run by `scripts/check-apple-release-consumer.sh`;
see [its verification section](swift-guide.md#example-verification).
The Kotlin guide's examples run in the Android consumer fixture's
`GuideExamplesTest`; see [its verification section](kotlin-guide.md#9-verification-coverage-and-known-limits).
The Windows C++ guide's examples run in the Windows C++ consumer fixture; see
[its verification section](windows-cpp-guide.md#9-verification-coverage-and-known-limits).
The Windows .NET guide's examples run in the Windows .NET guide fixture; see
[its verification section](windows-dotnet-guide.md#9-verification-coverage-and-known-limits).

Consumer fixtures check only their implemented scenarios. They do not prove
every operation in this table, mobile real-device execution, or live IdP
interoperability. See [support limits](support-matrix.md) and
[interoperability status](live-idp-interoperability.md). Language-guide work
must add checks for its new examples where existing fixtures do not cover them.
