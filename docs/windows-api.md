# Windows ABI and .NET reference

Return to the [documentation index](README.md). This reference supplements
the release's Linux-generated rustdoc, which excludes the Windows module.
Releases after v0.8.0 publish both, with the header and the C# wrapper, in
the release documentation set (`NativeOIDC-Docs-<version>.zip`).
Use the [Windows user guide](../native/windows/README.md) for JSON examples,
the [Windows C++ user guide](windows-cpp-guide.md) for complete C++ usage,
the [Windows .NET user guide](windows-dotnet-guide.md) for complete C# usage,
and the [public header](../native/windows/include/native_oidc_windows.h) for
declarations. This describes the source revision being read, not a new ABI.

## C ABI

All exported calls use the C calling convention. Operation input is a
NUL-terminated UTF-8 JSON object. Operations block: call them from a worker
thread, keeping input and handles alive until return. Supported distribution
architectures are `x86_64-pc-windows-msvc` and `aarch64-pc-windows-msvc`.

| Function | Contract |
| --- | --- |
| `native_oidc_windows_cancellation_new` | Returns an owned opaque cancellation handle |
| `native_oidc_windows_cancellation_cancel` | Signals cancellation; may be called from another thread; null is ignored |
| `native_oidc_windows_cancellation_free` | Releases the handle after all calls using it return; null is allowed |
| `native_oidc_windows_authorize` | Opens browser, validates loopback callback, exchanges code; returns authentication-state JSON on success |
| `native_oidc_windows_refresh` | Refreshes the supplied state; returns replacement authentication-state JSON on success |
| `native_oidc_windows_end_session` | Opens browser; with redirect waits for validated loopback callback and returns response JSON; otherwise returns an empty success value |
| `native_oidc_windows_revoke` | Revokes the supplied token; returns an empty success value |
| `native_oidc_windows_id_token_claims` | Takes state JSON, not a request, and makes no network request; returns the validated ID Token claims as a JSON object, or `null` when the state has no ID Token |
| `native_oidc_windows_result_status` | Reads status from any operation result |
| `native_oidc_windows_result_value` | Borrows a UTF-8 string owned by the result; copy it before freeing the result |
| `native_oidc_windows_result_free` | Releases any operation result; do not use its pointers afterward |

Eleven more functions support an optional store that the host supplies; see
[Host-supplied state store](#host-supplied-state-store).

`NativeOidcWindowsCancellationHandle` and `NativeOidcWindowsResult` are
opaque. `NativeOidcWindowsRefreshResult`, `NativeOidcWindowsEndSessionResult`,
`NativeOidcWindowsRevocationResult`, and `NativeOidcWindowsIdTokenClaimsResult`
alias the result type; the same result accessors and free function apply to
every function that returns a result.

| Status constant | Value | Result value |
| --- | --- | --- |
| `NATIVE_OIDC_WINDOWS_STATUS_SUCCESS` | 0 | Operation-specific value above |
| `NATIVE_OIDC_WINDOWS_STATUS_ERROR` | 1 | Diagnostic error text |
| `NATIVE_OIDC_WINDOWS_STATUS_CANCELLED` | 2 | Cancellation message |

The result names were authorization-specific before v0.10.0. The v0.10.0
package keeps the old names (`NativeOidcWindowsAuthorizationResult`,
`NativeOidcWindowsAuthorizationStatus`, `NATIVE_OIDC_WINDOWS_AUTHORIZATION_*`,
`native_oidc_windows_authorization_result_*`) as deprecated aliases so
existing sources and binaries keep working; v1.0.0 keeps them available and
defers their removal.
The old type names are `#define` aliases, so `struct` and `enum` tag
spellings from v0.9.0 sources still name the new types. Use the names above.

Errors flatten configuration, validation, provider, HTTP, transport and
platform failures into text. There is no structured error-code/status API
beyond the three statuses; do not parse diagnostic strings as stable fields.
The stored-session functions add four statuses and a store status.

## Request and response fields

Each operation discovers configuration from `issuer`, or uses both
`authorization_endpoint` and `token_endpoint`. One explicit endpoint alone
is invalid. With explicit endpoints, authorize/refresh need both `issuer`
and `jwks_uri` when validating ID Tokens. Revocation/end-session require
their operation endpoint with explicit configuration; a supplied operation
endpoint overrides the discovered one. Endpoint URLs use HTTPS. Explicit
authorization, token and revocation endpoints may also use loopback HTTP
(`127.0.0.0/8`, `::1`, `localhost`); the issuer, discovered endpoints,
end-session and JWKS endpoints require HTTPS. The `issuer` string is used
exactly as given and must match the provider's discovery `issuer` and the ID
Token `iss` claim character for character; no trailing slash is added or
removed.

| Operation | Required operation fields | Optional fields |
| --- | --- | --- |
| Authorize | `client_id`, `redirect_uri`, `scopes` | `max_age_seconds`, `additional_parameters`, `additional_token_parameters`, `trusted_audiences`, `authorization_response_iss_required` |
| Refresh | `client_id`, `state` (JSON object, not a JSON-encoded string) | `additional_parameters`, `trusted_audiences` |
| End-session | `client_id` | `end_session_endpoint`, `id_token_hint`, `logout_hint`, `ui_locales`, `post_logout_redirect_uri` |
| Revoke | `client_id`, `token` | `revocation_endpoint`, `token_type_hint` (`access_token` or `refresh_token`) |

Parameter arrays contain `{ "name": "...", "value": "..." }` objects.
Duplicate names and reserved token-request parameters are rejected.
Authorize's redirect and end-session's optional post-logout redirect must
be portless `http://127.0.0.1/...` or `http://[::1]/...` templates. The adapter substitutes a free
port, binds to loopback and checks the callback against that operation.
End-session callback success returns `state` and `additional_parameters`.
No redirect means browser launch success, not confirmed provider logout.

`trusted_audiences` is an array of the additional `aud` values your
application trusts in ID Tokens, for authorize and refresh. Omitted or empty
means no additional audience is trusted, and an ID Token containing any
audience other than the client ID is rejected. Older DLL versions ignore the
key.

`authorization_response_iss_required` (boolean, default `false`) rejects an
authorize callback without the RFC 9207 `iss` parameter. Set it to `true`
with explicit endpoints when your authorization server always sends `iss`;
it needs `issuer`. With discovery, the callback already requires `iss` when
the metadata says the server supports it, and `false` does not turn that off.
Older DLL versions ignore the key, so the requirement does not apply with
them. See the
[user guide](user-guide.md#configure-a-native-public-client).

`max_age_seconds` (number, absent or `null` leaves `max_age` unset) sends
`max_age` in the authorization request and, after code exchange, rejects the
response unless the ID Token contains an `auth_time` claim no older than
that many seconds plus the library's clock-skew leeway. A token response
without an ID Token is rejected. Older DLL versions ignore the key. See the
[user guide](user-guide.md#require-a-recent-authentication-with-max_age).

Authentication-state JSON contains `token_response`, optional `expires_at`
(absolute Unix seconds), optional `oidc_nonce`, and optional
`id_token_claims` (the claims of the validated ID Token, which a refreshed ID
Token's identity must match). Token response contains
`access_token`, `token_type`, optional `expires_in`, `refresh_token`, `scope`,
`id_token`, and preserved additional response fields. Persist the complete
returned JSON unchanged so expiry and nonce survive restoration. The host
may inspect it with its JSON library; the ABI has no separate token or expiry
accessors. See the [state lifecycle](user-guide.md#save-restore-and-refresh).

Read the ID Token claims with `native_oidc_windows_id_token_claims` rather
than from `id_token_claims` in the JSON: state saved by v0.9.0 or earlier has
no `id_token_claims`, and the function reads them from the stored ID Token.
The claims object contains `iss`, `sub`, `aud` (an array), `exp`, `iat`, and,
when present, `auth_time`, `acr`, `amr`, `azp`, and `additional_claims` (an
object with every other claim). Bind accounts to `iss` and `sub` together;
see [Identify the signed-in user](user-guide.md#identify-the-signed-in-user).

The ABI has no standalone discovery, dynamic registration, manual
authorization-session, or expiry-predicate functions. These shared-core
features must not be presented as Windows ABI operations.

## Host-supplied state store

By default, the host saves the returned state JSON itself. Alternatively, it
can supply a store and use a *stored session*, which saves the new state after
every refresh and deletes it on local sign-out. The session has the same rules
as `StoredSession` in the Rust core, which runs behind this ABI. The library
ships no store: the host chooses one and remains responsible for its security.

| Function | Contract |
| --- | --- |
| `native_oidc_windows_stored_session_create` | Binds state JSON to a store entry and returns the session through the out parameter. Does not call the store: save next |
| `native_oidc_windows_stored_session_restore` | Loads the entry for a key. Succeeds with a null session when there is none. Accepts state JSON that a host saved without a session |
| `native_oidc_windows_stored_session_state` | Returns the current state JSON; does not wait for a running operation |
| `native_oidc_windows_stored_session_has_unsaved_changes` | Returns 1 when the session holds state that the store does not have, otherwise 0 |
| `native_oidc_windows_stored_session_save` | Saves the current state without a refresh |
| `native_oidc_windows_stored_session_refresh` | Refreshes and saves. Takes the refresh request without `state`, which is rejected; returns an empty success value |
| `native_oidc_windows_stored_session_sign_out` | Drops the tokens, interrupts a running refresh, and deletes the entry. Does not contact the provider |
| `native_oidc_windows_stored_session_free` | Releases the session after all calls using it return; does not call the store; null is allowed |
| `native_oidc_windows_loaded_value_set` | Called by the load callback to pass the value it found, which is copied |
| `native_oidc_windows_result_store_status` | Reads the store's error from a result; 0 when the store did not fail |
| `native_oidc_windows_check_state_store_conformance` | For tests of a store: checks its callbacks against the contract, and names the first failed check in the error value |

Save, refresh, and sign-out block. For each session, the token requests and
the store calls run one at a time, in any number of threads. The discovery of
a refresh with `issuer` comes before that and is not ordered: concurrent
refreshes can run discovery at the same time, and the one that finishes it
first sends its token request first. Cancelling a refresh applies until the token response
is received. After that, the new state is still validated and saved, because
the provider may have invalidated the previous refresh token. Use only one
session for a key at a time: sessions and processes that share a key are not
coordinated.

These statuses are returned only by the stored-session functions, in addition
to the three above. Error (1) means that an input was invalid or the refresh
failed, and that the state is unchanged. Error values leave out text that the
provider or the transport chose.

| Status constant (`NATIVE_OIDC_WINDOWS_STORED_SESSION_STATUS_` prefix) | Value | Meaning |
| --- | --- | --- |
| `STORE_FAILED` | 3 | The store failed to load, save, or delete; read the store status |
| `REFRESHED_BUT_NOT_SAVED` | 4 | The refresh succeeded and only saving failed. The session holds the new tokens; retry with save, which does not refresh again |
| `INVALID_STORED_STATE` | 5 | The stored value is not authentication state. The entry is kept |
| `SIGNED_OUT` | 6 | The session was signed out before or during the operation |

### Store callbacks

`NativeOidcWindowsStateStore` holds a `context` pointer and the callbacks
`load`, `save`, and `remove`. Each callback returns a store status:

| Status constant (`NATIVE_OIDC_WINDOWS_STORE_STATUS_` prefix) | Value | Meaning |
| --- | --- | --- |
| `SUCCESS` | 0 | Done. A missing entry is a success: load sets no value, and remove does nothing |
| `UNAVAILABLE` | 1 | The storage cannot be used now; a later attempt may succeed |
| `ACCESS_DENIED` | 2 | The storage refused access |
| `VALUE_TOO_LARGE` | 3 | The value exceeds the size that the storage accepts |
| `OTHER` | 4 | Any other failure; also used for an unknown status, and for a loaded value that is not UTF-8 |

- **Threading:** a callback runs on the thread that called the function,
  before that function returns. The calls of one session never overlap.
  Sessions that share a `context` can call it at the same time.
- **Memory:** the key and the state are UTF-8 strings that belong to the
  library and are valid only during the callback. No memory changes owner.
- **Lifetime:** the functions copy the structure. `context` and the callbacks
  must stay valid until `native_oidc_windows_stored_session_free` returns.
- **Errors:** no C++ exception may leave a callback; it would end the process.
  A failed save must keep the existing entry.
- **Reentrancy:** a callback must not call a blocking function of the library.
  Such a call returns an error. A callback must also not free the session, or
  wait for another thread that uses the same session.
- **Security:** the value contains tokens. Use protected storage, never log a
  value, and never fall back to unprotected storage silently.

## .NET wrapper

The [wrapper](../native/windows/dotnet/NativeOidcWindows.cs) in namespace
`ProjectFlora.NativeOidc` targets .NET Standard 2.1 and loads
`native_oidc.dll` using P/Invoke with UTF-8 strings and Cdecl. For complete
C# usage, see the [Windows .NET user guide](windows-dotnet-guide.md).

| Method | Return |
| --- | --- |
| `NativeOidcWindows.AuthorizeAsync(requestJson, cancellationToken)` | `Task<string>`: state JSON |
| `NativeOidcWindows.RefreshAsync(requestJson, cancellationToken)` | `Task<string>`: updated state JSON |
| `NativeOidcWindows.EndSessionAsync(requestJson, cancellationToken)` | `Task<string>`: callback JSON or empty string |
| `NativeOidcWindows.RevokeAsync(requestJson, cancellationToken)` | `Task`: no value |
| `NativeOidcWindows.GetIdTokenClaims(stateJson)` | `string?`: ID Token claims JSON, or `null` when the state has no ID Token; synchronous, no network request |

The asynchronous methods accept a string and optional `CancellationToken`.
They run the blocking call on a worker, register cancellation and release
native handles. `GetIdTokenClaims` runs on the calling thread.
Null input throws `ArgumentNullException`; native cancellation becomes
`OperationCanceledException`; other native errors or unusable native results
become `InvalidOperationException`. Deployment/loading errors can also surface
from P/Invoke. There are no additional typed discovery, state, registration
or expiry APIs in the wrapper.

### Host-supplied store in .NET

Implement `IAuthenticationStateStore` and use a `StoredSession`. The rules are
those of the [C ABI](#host-supplied-state-store); the wrapper handles the
callbacks and their lifetime.

| Member | Contract |
| --- | --- |
| `IAuthenticationStateStore.LoadAsync(key)` | `Task<string?>`: the saved value, or `null` when there is no entry |
| `IAuthenticationStateStore.SaveAsync(key, serializedState)`, `DeleteAsync(key)` | `Task`: replaces or deletes the entry |
| `StoredSession.Create(store, key, stateJson)` | A session for new state; call `SaveAsync` next |
| `StoredSession.RestoreAsync(store, key)` | `Task<StoredSession?>`: `null` when there is no entry |
| `GetState()`, `HasUnsavedChanges` | The current state JSON, and whether the store lacks it; synchronous |
| `SaveAsync()`, `RefreshAsync(requestJson, cancellationToken)`, `SignOutAsync()` | `Task`: the session operations |
| `Dispose()` | Releases the native session without calling the store |
| `NativeOidcWindows.CheckStateStoreConformanceAsync(store, keyPrefix)` | `Task`: for tests of a store; throws `InvalidOperationException` with the failed check |

A store reports a failure with `StateStoreException` and a `StateStoreError`
(`Unavailable`, `AccessDenied`, `ValueTooLarge`, `Other`). Any other exception
counts as `Other`. No exception of a store crosses the native boundary, and
the session does not pass it on, because its message can contain the value: a
store that needs diagnostics must record them on its own, without the value.
The methods run on a worker thread that waits for the returned task, so a
store must not wait for an operation of the session that called it.

Text crosses the C ABI as a NUL-terminated UTF-8 string. A key, key prefix,
state, or session request that contains a NUL character or an unpaired
surrogate throws `ArgumentException`, because it would arrive changed: two keys
could become the same one. A loaded value with such text counts as a store
failure (`Other`), and the entry stays.

A failed session operation throws `StoredSessionException`, which derives from
`InvalidOperationException`. Its `Failure` is `Auth`, `Store`,
`RefreshedButNotSaved`, `InvalidStoredState`, or `SignedOut`, and `StoreError`
holds the store's error, if there is one. Cancellation throws
`OperationCanceledException`.

The consumer smoke project contains an example store that encrypts each entry
with DPAPI:
[`DpapiStateStore.cs`](../native/consumer-smoke/windows/nuget/DpapiStateStore.cs).
It is not part of the published packages.
