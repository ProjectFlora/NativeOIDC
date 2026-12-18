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

`NativeOidcWindowsCancellationHandle` and `NativeOidcWindowsResult` are
opaque. `NativeOidcWindowsRefreshResult`, `NativeOidcWindowsEndSessionResult`,
`NativeOidcWindowsRevocationResult`, and `NativeOidcWindowsIdTokenClaimsResult`
alias the result type; the same result accessors and free function apply to
all five functions that return a result.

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
