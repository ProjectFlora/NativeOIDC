# Shared user guide

Return to the [documentation index](README.md). Language-specific entry points
and the [API coverage matrix](api-coverage.md) identify the concrete APIs.

## Supported application languages

The public API targets Swift on Apple platforms and Kotlin on Android.
Windows desktop hosts use the C ABI, callable from C++ and from .NET through
P/Invoke, and Rust callers use the core crate directly.

- Objective-C and Java applications have no library-provided entry point.
  See the [Swift guide](swift-guide.md#objective-c-interoperability) for how to
  wrap the Swift API in an `@objc` class with completion-handler methods.

Java hosts wrap the Kotlin API using callbacks or `CompletableFuture`. The pattern
is similar to Objective-C: place a small binding class in the app that manages
lifecycle, cancellation, and error reporting. The adapter is bound to the
`Activity` it was created with, so construct it with a live activity. Example:

```kotlin
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import net.projectflora.nativeoidc.AndroidAuthorizationAdapter
import net.projectflora.nativeoidc.AndroidAuthorizationAdapterException
import net.projectflora.nativeoidc.AndroidRedirectConfiguration
import net.projectflora.nativeoidc.UrlConnectionNativeHttpTransport
import uniffi.native_oidc.FfiAuthorizationOptions
import uniffi.native_oidc.FfiException
import uniffi.native_oidc.FfiServiceConfiguration

/** Java-callable result callback (a SAM interface). */
fun interface AuthorizationCallback {
    fun onResult(stateJson: String?, error: Throwable?)
}

class NativeOIDCWrapper(
    private val adapter: AndroidAuthorizationAdapter,
    // Host-owned scope tied to the screen's lifecycle; cancel it when the
    // screen goes away.
    private val scope: CoroutineScope,
) {
    fun authorize(
        configuration: FfiServiceConfiguration,
        options: FfiAuthorizationOptions,
        redirectConfiguration: AndroidRedirectConfiguration,
        callback: AuthorizationCallback,
    ) {
        scope.launch(Dispatchers.Main) {
            try {
                val state = adapter.authorize(
                    configuration = configuration,
                    options = options,
                    redirectConfiguration = redirectConfiguration,
                    transport = UrlConnectionNativeHttpTransport(),
                )
                // FfiAuthenticationState is a Kotlin class; hand the Java caller
                // the serialized state for persistence and later refresh.
                callback.onResult(state.toJson(), null)
            } catch (error: CancellationException) {
                // The host cancelled; report it as cancellation, not a provider
                // failure. Do not swallow it in a broader catch.
                callback.onResult(null, error)
            } catch (error: AndroidAuthorizationAdapterException) {
                // Browser and callback setup failures.
                callback.onResult(null, error)
            } catch (error: FfiException) {
                // Configuration, provider, and transport failures.
                callback.onResult(null, error)
            }
        }
    }

    fun cancel() {
        adapter.cancel()
    }
}
```

See [Android installation and adapter](../README.md#android-adapter) for setup details.

## Kotlin usage

For Android developers using the Kotlin API directly. The host must register
`AndroidAuthorizationCallbackActivity` and its redirect URI intent filters in
the manifest, and keep the `Activity` passed to the adapter alive for the
duration of the authorization. See
[Android installation and adapter](../README.md#android-adapter) for the
complete setup.

```kotlin
import android.app.Activity
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import net.projectflora.nativeoidc.AndroidAuthorizationAdapter
import net.projectflora.nativeoidc.AndroidRedirectConfiguration
import net.projectflora.nativeoidc.UrlConnectionNativeHttpTransport
import uniffi.native_oidc.FfiAuthorizationOptions
import uniffi.native_oidc.FfiCancellationHandle
import uniffi.native_oidc.FfiServiceConfiguration

// A host-owned scope ties the operation to the screen's lifecycle.
val scope = CoroutineScope(Dispatchers.Main + SupervisorJob())

// The adapter is bound to the live activity that opens the Custom Tab.
val adapter = AndroidAuthorizationAdapter(activity = activity)

scope.launch {
    val transport = UrlConnectionNativeHttpTransport()
    val cancellation = FfiCancellationHandle()

    // Discovers and validates the provider's OIDC metadata. For an
    // explicit-configuration provider, construct instead:
    // FfiServiceConfiguration(authorizationEndpoint, tokenEndpoint)
    val configuration = FfiServiceConfiguration.discover(
        issuer = "https://your-idp.example",
        transport = transport,
        cancellation = cancellation,
    )

    val options = FfiAuthorizationOptions(
        clientId = "native-public-client",
        // Must exactly match the redirect registered with the provider.
        redirectUri = "https://your-app.example/oidc/callback",
        scopes = listOf("openid", "profile"),
        additionalParameters = emptyList(),
        additionalTokenParameters = emptyList(),
    )

    // authorize takes the four shipped arguments: service configuration,
    // options, redirect routing, and transport.
    val state = adapter.authorize(
        configuration = configuration,
        options = options,
        redirectConfiguration = AndroidRedirectConfiguration(
            appLinkUri = "https://your-app.example/oidc/callback",
            customSchemeUri = "exampleapp://oidc/callback",
        ),
        transport = transport,
    )

    // Persist the complete state in host-managed secure storage, then use
    // state.tokenResponse() to call the resource server.
}
```

Cancelling the surrounding coroutine or calling `adapter.cancel()` stops the
callback wait and any in-flight core request. `CancellationException`
propagates out of the coroutine: report it as a cancellation rather than
swallowing it in a broad `catch (Exception)`.

### Post-authorization operations

`secureStore` below is a host-supplied abstraction (for example
`EncryptedSharedPreferences`); the application chooses the backend and its
security properties.

```kotlin
import android.net.Uri
import kotlinx.coroutines.Job
import uniffi.native_oidc.FfiAuthenticationState
import uniffi.native_oidc.FfiEndSessionOptions
import uniffi.native_oidc.FfiException
import uniffi.native_oidc.beginEndSession

// On the next launch: restore the state before any operation that needs it.
// The first launch, and the launch after sign-out, have nothing stored, so
// restore only when a value exists — the absence of state means signed-out,
// not an error.
val state = secureStore.getString("native-oidc/state")?.let {
    FfiAuthenticationState.fromJson(serialized = it)
}

// Serialize the refresh write against local sign-out so a late refresh
// cannot restore state after deletion.
val sessionLock = Any()
var signedOut = false

scope.launch {
    // Nothing to refresh when there is no restored state (first launch or
    // signed out).
    val state = state ?: return@launch
    // Refresh requires a non-empty refresh token and updates `state` in place
    // after a successful response.
    state.refresh(
        configuration = configuration,
        clientId = "native-public-client",
        additionalParameters = emptyList(),
        transport = UrlConnectionNativeHttpTransport(),
        cancellation = FfiCancellationHandle(),
    )
    // Refresh tokens may rotate; persist the updated complete state, guarded
    // by the sign-out flag.
    val stateJson = state.toJson()
    synchronized(sessionLock) {
        if (signedOut) return@launch
        secureStore.putString("native-oidc/state", stateJson)
    }
}

// Provider logout: the authorization adapter has no logout method. Register
// the app's post-logout redirect with the provider; a random state is then
// generated and validated on return.
val endSession = beginEndSession(
    configuration = configuration, // requires an end-session endpoint
    options = FfiEndSessionOptions(
        clientId = "native-public-client",
        // Optional hint: the current ID Token, read inside a coroutine with
        // state.tokenResponse().idToken.
        idTokenHint = null,
        // Must exactly match the registered post-logout redirect.
        postLogoutRedirectUri = "https://your-app.example/oidc/post-logout",
    ),
)
val logoutUrl = Uri.parse(endSession.endSessionUrl())
// Open the Custom Tab or browser with `logoutUrl`. Retain the prepared
// `endSession` until the callback returns, then validate it:
try {
    endSession.parseRedirect(callbackUri.toString())
    // The callback's state matched; the provider completed the logout.
} catch (error: FfiException) {
    // The callback did not validate (missing or mismatched state): report
    // the provider logout as unverified.
}

// Local sign-out is independent of provider cleanup: flag sign-out, cancel
// in-flight work, then clear the stored state and any in-memory copies.
synchronized(sessionLock) {
    signedOut = true
    scope.coroutineContext[Job]?.cancel()
    secureStore.remove("native-oidc/state")
}
```

With `postLogoutRedirectUri = null` there is no callback to validate:
opening the browser is not confirmation that the provider completed logout.

Dynamic registration and token revocation use the same pattern as the Swift
guide: `registerPublicClient` with `FfiRegistrationOptions`, and `revoke`
with the chosen token, type hint, transport, and a fresh
`FfiCancellationHandle`. Failures surface as `FfiException` subclasses
(`AuthorizationServer`, `ClientRegistrationServer`, `HttpStatus`,
`TransportFailure`, `Cancelled`, `InvalidInput`,
`InvalidResponse`, `Clock`, `Randomness`); the adapter adds its own
`AndroidAuthorizationAdapterException` types for browser and callback setup
failures.

The Kotlin examples above are mirrored in the release consumer app
(`native/consumer-smoke/android`): the main sources compile the wrapper, the
"Kotlin usage" flow, and the post-authorization operations, and the
instrumented tests run the representative state-update, cancellation, and
error branches (#85) with scripted transports, without a network
connection, plus the state-restoration branches (a missing stored state
restores to `null` rather than crashing) and the end-session lifecycle entry
points (the prepared session retained with its URL, and a scripted callback
derived from the generated URL, matching and mismatched). `scripts/check-android-release-consumer.sh` builds the consumer
app against the release AAR and runs the instrumented tests on an emulator,
so the examples are verified against the distributed artifact — against the
AAR built from the branch in pull request CI, and against the published
release AAR in the release consumer workflow — rather than against the
module sources. The generated bindings were additionally verified from the
`v0.8.0` tag, where the module's unit tests pass
(`./native/android/gradlew -p native/android testDebugUnitTest`). The
examples are build-verified but not exercised against a real IdP, consistent
with the repository's [live IdP interoperability](live-idp-interoperability.md)
policy.

## Configure a native public client

Register a native public client and the exact redirect URIs with your provider.
Do not embed a client secret. Discover configuration from an HTTPS issuer, or
provide explicit HTTPS endpoints. For explicit OIDC configuration, include
both issuer and JWKS URI. Requests with the `openid` scope require OIDC
validation configuration; returned ID Tokens are verified before exposure.
Optional end-session, revocation, and registration endpoints must be supported
by the provider and discovered or explicitly configured before use.

Pass the issuer identifier exactly as the provider publishes it, for example
`https://accounts.google.com` (no path) or `https://idp.example/tenant/`. The
identifier is kept as given and compared by simple string comparison with the
discovery document's `issuer` and the ID Token `iss` claim (OpenID Connect
Discovery §4.3, Core §3.1.3.7). No trailing slash is added or removed, so
`https://idp.example` and `https://idp.example/` are different issuers, and
`issuer()` returns the identifier as given. In Rust, `discover` and
`with_id_token_validation` take any `AsRef<str>`: pass a string for an
issuer without a path, because a `Url` always serializes with one.

When validating an ID Token, NativeOIDC requires its `aud` claim to contain
the client ID and rejects the token when it contains any audience the host
does not trust (OpenID Connect Core 1.0 §3.1.3.7). The trusted audiences are
configured with `with_trusted_audiences` on the configuration of every
surface, and with the `trusted_audiences` key in the Windows request JSON.
The list is empty by default, and left that way it rejects every additional
audience in an ID Token. The client ID itself is always trusted and should
not be listed. Some providers add audiences to ID Tokens, for example a
tenant or application identifier; list only audiences your application
deliberately trusts. The decision is recorded in the
[roadmap](../ROADMAP.md#confirmed-decisions)
([#272](https://github.com/ProjectFlora/NativeOIDC/issues/272)).

Authorization callbacks are checked against the RFC 9207 `iss` parameter:
with a configured issuer, a callback whose `iss` is not exactly the issuer is
rejected. A callback without `iss` is rejected only when the authorization
server is known to send it. Discovery reads this from the
`authorization_response_iss_parameter_supported` metadata. With explicitly
configured endpoints, state it yourself when your authorization server always
sends `iss`: call `with_authorization_response_iss_required()` on the
configuration (Rust and UniFFI; `withAuthorizationResponseIssRequired()` in
Swift and Kotlin), or set `"authorization_response_iss_required": true` in
the Windows authorize request JSON. Do this especially when one client talks
to more than one authorization server: an attacker who returns a response in
place of an honest server can simply leave `iss` out (a mix-up attack, RFC
9700 §4.4). The requirement needs a configured issuer, or beginning the
authorization fails with an invalid-input error, and it cannot turn off a
requirement that discovery reported. `authorization_response_iss_required()`
returns whether the configuration requires `iss`
([#319](https://github.com/ProjectFlora/NativeOIDC/issues/319)).

Explicitly configured authorization, token, and revocation endpoints may also
use loopback HTTP (`127.0.0.0/8`, `::1`, `localhost`). The issuer, JWKS,
end-session, and registration endpoints, and every discovered endpoint,
require HTTPS. OAuth requires TLS for these endpoints (RFC 6749 §3.1 and
§3.2), and RFC 7009 §2 says the client MUST verify that the revocation URL is
HTTPS. NativeOIDC accepts loopback anyway because loopback traffic never
leaves the device, and local development and the test mock providers need it.
Use loopback HTTP endpoints only for local development and testing; do not
ship a production configuration that points at one. The decision is recorded
in the [roadmap](../ROADMAP.md#confirmed-decisions)
([#269](https://github.com/ProjectFlora/NativeOIDC/issues/269)).

Rust callers supply an async transport and, for `ReqwestTransport`, a Tokio
runtime. Swift and Kotlin callers supply `NativeHttpTransport`; the supplied
URLSession and URLConnection implementations can be used. A custom transport
must return HTTP redirects without following them and propagate cancellation.
The supplied native transports disable platform HTTP caching; the core owns
JWKS freshness. Windows operations use their internal runtime and transport.
Every request through a supplied transport is also bounded by a 60-second
overall deadline on every platform, from dispatch through reading the
complete response body; a response that does not complete in time fails with
the platform's transport failure instead of waiting indefinitely (see
[Cancellation, timeouts, and errors](#cancellation-timeouts-and-errors)).

## Authorize and retain state

### Require a recent authentication with `max_age`

Rust callers pass `AuthorizationRequest::with_max_age(seconds)`; Swift and
Kotlin callers set `FfiAuthorizationOptions.maxAge` (`nil` in Swift or `null`
in Kotlin, the default, leaves it unset); Windows puts `"max_age_seconds"` in the authorize request JSON (older
DLLs ignore the key). The library sends `max_age` in the authorization
request, so the authorization server can decide whether the previous
authentication is recent enough.

After code exchange, the library checks the returned ID Token: unless it
contains an `auth_time` claim no older than `max_age` seconds, plus the
library's clock-skew leeway, the response is rejected. A token response
without an ID Token is rejected. The library sends `max_age` as a plain
authorization request parameter and does not re-run the check on refresh,
because `auth_time` keeps the original authentication time.

Start the platform callback handler or loopback listener before opening the
external browser. The adapters manage this for authorization. Use verified
HTTPS callbacks on mobile where configured, with registered custom schemes
as fallback; desktop adapters use a dynamically allocated loopback port
(IPv4 `127.0.0.1` or IPv6 `::1`).
The provider must therefore accept any port in a loopback redirect. Auth0 did
not when checked, so desktop sign-in with it cannot complete; see
[provider requirement](loopback-callback.md#provider-requirement-any-port).
The core validates the complete callback and state before code exchange.

Rust callers use `AuthorizationSession::authentication_state` after exchange
to retain the authorization nonce. UniFFI exchange and the platform adapters
already return authentication state; Windows returns its JSON serialization.
Do not reconstruct state from only an access token: expiry, refresh token,
and OIDC nonce are needed for later operations.

Read token values from state to call the resource server. Access-token expiry
is an optional Unix timestamp in seconds. An unknown expiry is not proof that
a token is valid indefinitely. The library does not automatically refresh
tokens or retry resource-server calls. ID Tokens are identity assertions;
use the access token for resource-server authorization.

The library stores the `token_type` from the token response unchanged and
never uses the access token itself, so checking the type is the host's
responsibility: before using the access token, compare `token_type`
case-insensitively with `Bearer` (RFC 6749 §5.1), and do not use a token
whose type you do not understand. Compare the value as returned; the library
does not normalize its case. If you call UserInfo, compare the response's
`sub` with the validated ID Token subject and discard the response if they
differ (Core §5.3.2); see [Identify the signed-in user](#identify-the-signed-in-user).

## Identify the signed-in user

State exposes the claims of the ID Token that the library validated, after
code exchange, after refresh, and after restoring saved state: Rust
`AuthenticationState::id_token_claims`, UniFFI
`FfiAuthenticationState.idTokenClaims()` (Swift and Kotlin), the Windows
`native_oidc_windows_id_token_claims` function with the state JSON, and .NET
`NativeOidcWindows.GetIdTokenClaims`. The record holds `iss`, `sub`, `aud`,
`exp`, and `iat`, and, when the ID Token contains them, `auth_time`, `acr`,
`amr`, `azp`, and every other claim as JSON (`additional_claims`, such as
`email` or `nonce`). It is absent when the state has no ID Token, for example
after an authorization without the `openid` scope. Hosts do not need to
decode the JWT themselves.

- Bind a local account to the issuer and subject together. `sub` is unique
  only within its issuer (OpenID Connect Core 1.0 §2), so never bind by `sub`
  alone, and not by `email` or other claims that can change or be reassigned.
- If the host calls the provider's UserInfo endpoint, it must check that the
  UserInfo `sub` equals this `sub`, and discard the response when they differ
  (Core §5.3.2). The library does not call UserInfo.
- After a refresh that returns an ID Token, `exp`, `iat`, and the additional
  claims come from the new ID Token. `auth_time` stays the original value, and
  `acr`, `amr`, and `azp` keep the original values when the new ID Token omits
  them. A refresh without an ID Token keeps the record.
- `acr` must be a string and `amr` an array of strings; an ID Token with other
  types is rejected.
- In Rust, state created with `AuthenticationState::new` from a token response
  that did not come from `exchange_code` or a refresh reports the claims of
  whatever ID Token that response contains, without validating it.

## Save, restore, and refresh

Serialize the complete state using Serde in Rust or `to_json` in UniFFI;
Windows authorization and refresh already return JSON. Persist it using
host-managed secure storage and encryption. Keep tokens, nonce, and state
JSON out of logs. Restore the full JSON using Serde, UniFFI `from_json`, or
the Windows refresh request's `state` object. Restoration does not contact
the provider or prove that previously issued tokens are still accepted.

An optional store interface lets the library own these decisions instead: the
host implements the store contract, and a stored session (`StoredSession` in
Rust, `FfiStoredSession` in Swift and Kotlin, `StoredSession` in the Windows
.NET wrapper, the Windows C ABI callbacks) saves the state after every
successful refresh and deletes it on local sign-out, so a late refresh cannot
write the deleted state back. When a refresh succeeds but saving fails, the
session keeps the new tokens and `save` retries without another refresh. The
library ships no persistent storage: the host chooses the store and remains
responsible for its security. See the [state store guide](state-store-guide.md).

The host associates stored state with the correct issuer, client ID, and
configuration; state JSON does not contain that complete configuration.
Retain the original absolute expiry instead of recalculating it from
`expires_in` on each application launch.

Refresh requires a non-empty refresh token. Rust and UniFFI update state only
after a successful response and any returned ID Token validation. Windows
returns a replacement state JSON. Persist the updated complete state after
every success, including refresh-token rotation. A missing refresh token,
scope, or ID Token in a successful refresh response retains the old value.

State keeps the claims of its ID Token under `id_token_claims` (see
[Identify the signed-in user](#identify-the-signed-in-user)). A refreshed ID
Token must have the
same `iss`, `sub`, and `aud` as the original one (OpenID Connect Core 1.0
§12.2). If it contains `auth_time`, that value must equal the original one;
a refreshed ID Token without `auth_time` is accepted and the original value
is kept. Otherwise refresh fails as for any invalid ID Token, and the state
is unchanged. State saved by v0.9.0 or earlier has no `id_token_claims`; it
takes them from its stored ID Token when it is restored, so no
reauthentication is needed. State saved with the earlier form of
`id_token_claims`, without `exp` and `iat`, keeps its `iss`, `sub`, `aud`,
`azp`, and `auth_time`, and takes the other claims from its stored ID Token.
A stored `auth_time` that is not a non-negative integer, an `acr`
that is not a string, or an `amr` that is not an array of strings, or any of
them appearing more than once, is treated as absent there; the other claims
are still kept. If that
state has no ID Token, the first ID Token validated on a later refresh
becomes the one that later refreshes are compared with.

When the state has an ID Token and the configuration has an issuer and a JWKS
endpoint, refresh loads the signing keys before it sends the refresh token. If
the JWKS request fails, refresh fails without using the refresh token, and a
retry is safe. This also applies when the provider returns no ID Token on
refresh. Cached keys are reused, so there is not always a JWKS request; the
Windows refresh functions build a new configuration on each call, and so load
the keys each time.

On failure or cancellation, the local previous state is unchanged. This does
not guarantee that the server still accepts its tokens. A provider that
rotates refresh tokens may already have invalidated the old one, and the new
tokens are dropped, when:

- the refresh reaches the server but the response is lost, or the refresh is
  cancelled before it finishes;
- the returned ID Token is invalid;
- the response has an ID Token but the configuration has no issuer or JWKS
  endpoint; or
- the JWKS request fails after the token request. Refresh makes that request
  only when the state had no ID Token, or when the ID Token is signed with a
  key that is not among the keys loaded before.

The error does not tell these cases from a failure before the token request. If
a later refresh fails with `invalid_grant`, the user must sign in again. The
host decides retry or reauthentication policy, including how to handle
`invalid_grant`. Serialize refresh and logout at the application level so a
late refresh cannot restore state after local logout. Protect the write to
persistent storage as well as the in-memory update.

## Logout, revocation, and local deletion

| Action | Effect | Host responsibility |
| --- | --- | --- |
| OIDC end-session | Opens the provider's RP-Initiated Logout URL; optionally validates a post-logout callback | Manage browser/callback lifecycle where no logout adapter exists; delete local state separately |
| OAuth token revocation | Requests invalidation of the supplied access or refresh token | Choose the token and optional type hint; own retries; delete local state even on failure or cancellation |
| Local state deletion | Removes the application's stored credentials | Clear stored and in-memory state; prevent concurrent operations from writing it back |

End-session requires an HTTPS end-session endpoint. An ID Token hint and
post-logout redirect are optional. With a redirect, retain the prepared logout
session and validate the callback/state. Without one, opening the browser is
not confirmation that the provider completed logout. Swift/Kotlin expose URL
construction and callback validation, but their existing authorization
adapters do not provide a logout method. Rust similarly leaves browser work
to the host. Windows handles the browser and optional loopback callback.

Revocation requires an HTTPS revocation endpoint; an explicitly configured
one may also use loopback HTTP, as the token endpoint can (see
[Configure a native public client](#configure-a-native-public-client)). HTTP 200
completes the operation even for an already-invalid token; it does not
delete local state.
Failure does not confirm remote invalidation. The library does not retry
automatically or expose Retry-After. If logout policy attempts network cleanup,
retain only the values needed for that attempt, and ensure local deletion
runs even if cleanup fails or is cancelled. Do not make local sign-out depend
on provider availability.

## Cancellation, timeouts, and errors

Cancellation handles are shared signals. Calling `cancel` is idempotent; a
cancelled handle stays cancelled, so use a new handle for a new operation.
The host owns authorization timeout policy. Cancellation stops active work
where supported, but cannot undo a request already processed by the provider.
macOS and Windows cannot dismiss the external browser; Android does not
promise to close the Custom Tab. iOS cancels its authentication session.

There is one library-owned timeout: every HTTP request through a supplied
transport is bounded by a 60-second overall deadline, from dispatch through
reading the complete response body, on every platform. A response that does
not complete within the deadline fails with the platform's transport failure
(Rust `Transport`; `TransportFailure` on the Swift and Kotlin UniFFI
surfaces; the same error text on Windows), and the request is not retried.
Before v0.12.0 the same request could wait indefinitely on Windows and
Android, or run up to 7 days on Apple while a response kept delivering data.
The host keeps its own timeout policy for waiting on the user during
authorization and callback waiting, a host cancellation before the deadline
returns the cancellation result, and a custom transport keeps control of its
own timeouts. The deadline is fixed at 60 seconds; a host that needs a
different bound supplies a custom transport
([#333](https://github.com/ProjectFlora/NativeOIDC/issues/333)).

What happens when the user closes the browser from inside is platform
behavior, not a library action:

- On iOS/iPadOS the operating system delivers a close notification, and the
  adapter returns it as a cancellation. The host treats that result the
  same as an explicit cancel.
- On Android closing the Custom Tab does not notify the application, so the
  callback wait continues. The host ends the wait with a cancel action that
  calls `adapter.cancel()`, or with a timeout.
- On macOS and Windows a closed external browser likewise leaves the
  loopback wait running until a callback arrives or the host cancels.

Swift Task and Kotlin coroutine cancellation are connected by the supplied
authorization adapters; direct core/UniFFI operations use their explicit
handle. Follow each language guide for lifecycle integration.

| Failure category | Rust / UniFFI | Windows / .NET |
| --- | --- | --- |
| Caller input | `InvalidInput` | Error status / `InvalidOperationException` |
| Invalid protocol response or ID Token | Specific validation errors / `InvalidResponse` | Error status / `InvalidOperationException` |
| Provider rejection | `AuthorizationServer`, `ClientRegistrationServer` with code and optional description | Error message; no structured OAuth fields |
| HTTP or network | `HttpStatus`, `TransportFailure` | Error message; no structured HTTP fields |
| Cancellation | `Cancelled` | Cancelled status / `OperationCanceledException` |
| Platform/browser/listener | Adapter-specific errors | Error status / `InvalidOperationException` |

Rust also exposes clock/randomness failures; UniFFI exposes clock/randomness
and internal failures. Rust's error enum is non-exhaustive. Preserve cancellation
as a distinct result, avoid parsing Windows error text into a protocol contract,
and present provider descriptions as untrusted diagnostic text. Apply host retry
policy to transient failures; validation errors need investigation rather than
blind retries. See the [Windows contract](windows-api.md) for exact statuses.

### Logging

The library writes no logs, but some values it returns or accepts contain
tokens or provider text, and some of their string forms print them:

| Value | Contains | What prints it |
| --- | --- | --- |
| UniFFI `FfiTokenResponse` | Access, refresh, and ID tokens | Field access; Swift `dump` and `Mirror`; Kotlin `componentN()`. `toString()`, `description`, and `debugDescription` are redacted (see below) |
| UniFFI `FfiEndSessionOptions`, `FfiRegistrationOptions` | ID Token hint, logout hint, initial access token | Same as `FfiTokenResponse` |
| End-session URL (Rust and UniFFI `end_session_url`) | ID Token hint, as the `id_token_hint` query parameter; logout hint, as the `logout_hint` query parameter | The URL itself |
| State JSON (`to_json`, Windows authorization and refresh results, the Windows refresh request) | Tokens and nonce | The JSON itself |
| Windows revocation and end-session request JSON | The token to revoke, the ID Token hint, the logout hint | The JSON itself |
| Request and response bodies in a host HTTP transport | Authorization code, PKCE verifier, tokens | The bytes themselves |
| UniFFI `FfiError` | Provider error code and description, transport text | Kotlin `FfiException.message`; Swift `dump` and `Mirror`. The other string forms print the code and transport text but not the description (see below) |
| Rust `AuthError` | Provider error code and description, transport text | `Debug` (`{:?}`) prints all of them; `Display` leaves out the provider description but prints the error code and transport text |
| Windows error text and .NET `InvalidOperationException.Message` | Provider error code, system and transport text | The text itself |

Do not log these values as whole objects. Log the failure category instead:
the error case or variant, the HTTP status of `HttpStatus`, the Windows
status, or the .NET exception type. The provider's OAuth error `code` is
useful for support, but it is untrusted text: escape it and limit its length.
Treat provider descriptions the same way, and never show them as trusted
text. Rust `TokenResponse` and `AuthenticationState` do not implement
`Debug`.

`FfiTokenResponse`, `FfiEndSessionOptions`, `FfiRegistrationOptions`, and
`FfiError` export redacting Rust `Debug` and `Display` implementations, which
UniFFI turns into Kotlin `toString()` and Swift `description` and
`debugDescription`. Swift `print`, `debugPrint`, string interpolation,
`String(reflecting:)`, and `FfiError.errorDescription` and
`localizedDescription` use them, as do Kotlin string templates and loggers
that call `toString()`. A token prints as its length, for example
`access_token: <redacted, 1043 chars>`, `additional_parameters` print their
names only, and an `FfiError` prints its `code` but not its `description`.
Each of these calls copies the value across the FFI.

These forms do not cover everything:

- Swift `dump` and `Mirror` reflect over the stored fields and print every
  value.
- Kotlin `FfiException.message` is generated from every field, so for
  `AuthorizationServer` and `ClientRegistrationServer` it includes the
  provider description. `FfiStoredSessionException.message` leaves out the
  provider description and the transport message, and prints an OAuth error
  code that is not a standard one as `unrecognized_error`. The nested
  `FfiException` in its `error` property still has a `message` of its own,
  which includes the provider description.
- Field access, Kotlin `componentN()` and `copy()`, and serialization of the
  fields by the host return the values themselves.

## Migrating from v0.11.0

v0.12.0 removes and renames no public name, and the authentication-state
JSON, the Windows C ABI, and the existing error types are unchanged. These
behavior changes can still affect existing callers. Each language guide lists
its own: the
[Swift](swift-guide.md#migrating-from-v0110),
[Kotlin](kotlin-guide.md#migrating-from-v0110),
[Windows C++](windows-cpp-guide.md#migrating-from-v0110), and
[Windows .NET](windows-dotnet-guide.md#migrating-from-v0110) guides. The
repository's `CHANGELOG.md` lists every change.

- **HTTP request deadline**: every HTTP request through a supplied transport
  is now bounded by a 60-second overall deadline, on every platform, from
  dispatch through reading the complete response body. A response that
  completes within the window is unaffected. A response that stalled before
  its headers, or a body that kept delivering data past 60 seconds, now fails
  with the existing transport failure error instead of waiting indefinitely
  on Windows and Android, or up to 7 days on Apple. The request is not
  retried, and no public configuration was added: a host that needs a
  different bound implements a custom transport. Browser authorization and
  callback waiting, and custom transports, are unchanged (see
  [Cancellation, timeouts, and errors](#cancellation-timeouts-and-errors),
  [#333](https://github.com/ProjectFlora/NativeOIDC/issues/333)).
- **Registration errors**: only a 400 or 401 registration response is read
  as the provider's OAuth error (`ClientRegistrationServer`). Any other
  non-2xx status (403, 429, or a 5xx from a proxy or gateway, for example) is
  reported as `HttpStatus` even when its body contains an `error` member, as
  token, refresh, and revocation errors already were. A host that branched on
  the provider's error code for such a response, for example to treat it as
  `invalid_client_metadata`, now sees the HTTP status instead. The Windows
  ABI has no registration, so this applies to Rust, Swift, and Kotlin
  ([#334](https://github.com/ProjectFlora/NativeOIDC/issues/334)).
- **Windows duplicate parameter names**: the Windows authorize operation
  rejects a name repeated in its additional authorization or token
  parameters, as refresh and the Apple and Android surfaces already did (see
  the Windows guides,
  [#331](https://github.com/ProjectFlora/NativeOIDC/issues/331)).

## Migrating from v0.10.0

v0.11.0 removes and renames no public name, and the authentication-state
JSON and the Windows C ABI are unchanged. The only signature changes come
from a new `max_age` argument, with a default, on the Swift and Kotlin
`FfiAuthorizationOptions` initializer (and the generated Kotlin `copy()`).
Calls compile unchanged; a Swift reference to the initializer as a
function, and a Kotlin constructor or `copy` reference inferred without an
expected function type, need updating (see the language guides). These changes can
still affect existing callers. Each language guide lists its own: the
[Swift](swift-guide.md#migrating-from-v0100),
[Kotlin](kotlin-guide.md#migrating-from-v0100),
[Windows C++](windows-cpp-guide.md#migrating-from-v0100), and
[Windows .NET](windows-dotnet-guide.md#migrating-from-v0100) guides. The
repository's `CHANGELOG.md` lists every change.

- **`max_age`**: a `max_age` entry in the authorization request's
  additional parameters is rejected as invalid input. Use the first-class
  option instead (see
  [Require a recent authentication with `max_age`](#require-a-recent-authentication-with-max_age)).
  With it, code exchange also rejects an ID Token without a recent enough
  `auth_time`, which the additional parameter never checked
  ([#263](https://github.com/ProjectFlora/NativeOIDC/issues/263)).
- **Registration errors**: a registration error response with an empty
  `error` code, a non-string `error_description`, or an unusable
  `error_uri` is reported by its HTTP status instead of as the provider's
  error, as token and callback errors already were
  ([#322](https://github.com/ProjectFlora/NativeOIDC/issues/322)).
- **Explicit endpoints and `iss`**: nothing changes by default. If your
  provider always sends the RFC 9207 `iss` parameter, you can now require it
  without discovery (see
  [Configure a native public client](#configure-a-native-public-client),
  [#319](https://github.com/ProjectFlora/NativeOIDC/issues/319)).

## Migrating from v0.9.0

v0.10.0 changes the public API, the Windows C ABI names, and which responses
are accepted. This section lists the changes that apply to every surface.
Each language guide lists its own renames and code changes: the
[Swift](swift-guide.md#migrating-from-v090),
[Kotlin](kotlin-guide.md#migrating-from-v090),
[Windows C++](windows-cpp-guide.md#migrating-from-v090), and
[Windows .NET](windows-dotnet-guide.md#migrating-from-v090) guides. The repository's `CHANGELOG.md` lists every change.

- **Saved state**: state saved by v0.9.0 is restored without
  reauthentication. It has no `id_token_claims`; v0.10.0 takes them from the
  stored ID Token (see [Save, restore, and refresh](#save-restore-and-refresh)).
  v0.9.0 ignores the new key, so state saved by v0.10.0 can still be read
  if an app is rolled back.
- **Issuer identifier**: the issuer is kept exactly as given, and no
  trailing slash is added. If you passed `https://idp.example` for a
  provider whose issuer is `https://idp.example/`, pass the provider's exact
  identifier now (see
  [Configure a native public client](#configure-a-native-public-client),
  [#261](https://github.com/ProjectFlora/NativeOIDC/issues/261)).
- **Additional ID Token audiences**: an ID Token whose `aud` contains a value
  other than the client ID is rejected unless the host lists that value as a
  trusted audience. In v0.9.0 such tokens were accepted when their `azp` was
  the client ID. If your provider adds audiences, list the ones you trust
  ([#272](https://github.com/ProjectFlora/NativeOIDC/issues/272)).
- **Refreshed ID Tokens**: a refreshed ID Token with a different `iss`,
  `sub`, or `aud` is rejected, and the state is unchanged. `auth_time` is
  compared only when both the original and the refreshed ID Token contain
  it: a different value is rejected, a refreshed ID Token without it keeps
  the original value, and one that adds it to an original without it is
  accepted ([#260](https://github.com/ProjectFlora/NativeOIDC/issues/260)).
  ID Tokens with an `auth_time` that is not a non-negative integer, an `acr`
  that is not a string, or an `amr` that is not an array of strings are
  rejected.
- **Authorization response `iss`**: with a configured issuer, a callback
  whose `iss` differs from the issuer is rejected as an invalid
  authorization response, including error callbacks. A callback without
  `iss` is rejected when discovery reports that the provider sends it. A
  validated `iss` no longer appears in the response's additional parameters
  ([#264](https://github.com/ProjectFlora/NativeOIDC/issues/264)).
- **Provider error text**: an authorization callback whose error text
  contains a control character, a non-ASCII byte, `"`, or `\` is rejected as
  an invalid authorization response, and a registration error response with
  such text is reported by its HTTP status
  ([#265](https://github.com/ProjectFlora/NativeOIDC/issues/265)).
- **Signed-in user**: the validated ID Token claims are available on every
  surface. Use them instead of decoding the JWT (see
  [Identify the signed-in user](#identify-the-signed-in-user),
  [#262](https://github.com/ProjectFlora/NativeOIDC/issues/262)).
- **Renames**: the caller-input error is `InvalidInput` on every surface
  ([#291](https://github.com/ProjectFlora/NativeOIDC/issues/291)), and
  `with_oidc_validation_endpoints` is `with_id_token_validation`
  ([#294](https://github.com/ProjectFlora/NativeOIDC/issues/294)). Match
  error variants, not error messages: the message text changed too.

## Structure for the language guides

The follow-up guides use this common sequence, with concrete imports, request
construction, and compilable examples for their language:

1. Supported versions, download/checksum, dependencies, installation and build.
2. Provider configuration, transport, callback registration and platform setup.
3. Authorization, token access and expiry.
4. Secure state persistence and restoration.
5. Explicit refresh and persistence of updated state.
6. End-session, revocation and local sign-out.
7. Dynamic registration and additional parameters where exposed.
8. Cancellation, timeout policy, errors and platform lifecycle constraints.
9. Example verification commands, evidence and known limits.

Common behavior is documented here. The language guides carry the
platform-specific setup, callbacks, and extended examples: the
[Swift guide](swift-guide.md), the [Kotlin/Android guide](kotlin-guide.md),
the [Windows C++ guide](windows-cpp-guide.md), and the
[Windows .NET guide](windows-dotnet-guide.md). The [Kotlin usage](#kotlin-usage)
section above is a short summary of the Android lifecycle. Sample storage
abstractions must say which work the application still needs to implement.
