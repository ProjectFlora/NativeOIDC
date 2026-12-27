# Windows desktop adapter

NativeOIDC is an independent project by ProjectFlora. It is not affiliated
with, endorsed by, or sponsored by the OpenID Foundation or the AppAuth
projects (AppAuth-iOS, AppAuth-Android). OpenID is a trademark of the OpenID
Foundation.

The Windows adapter is a blocking C ABI over the shared Rust authorization
core. It exposes authorization, token refresh, OIDC end-session, and token
revocation. Browser flows open in the system browser, and loopback callbacks
arrive on a dynamically allocated IPv4 port. Build
the `native-oidc` `cdylib` for `x86_64-pc-windows-msvc` or
`aarch64-pc-windows-msvc` and include
[`include/native_oidc_windows.h`](include/native_oidc_windows.h) from C or C++.

Call `native_oidc_windows_authorize` on a worker thread. Its request is a
NUL-terminated UTF-8 JSON object. Use either `issuer` to discover provider
metadata, or explicit `authorization_endpoint` and `token_endpoint` values.
With explicit endpoints, supply both `issuer` and `jwks_uri` to enable OIDC ID
Token validation:

```json
{
  "issuer": "https://issuer.example",
  "client_id": "native-client",
  "redirect_uri": "http://127.0.0.1/oauth/callback",
  "scopes": ["openid", "profile"],
  "additional_parameters": [],
  "additional_token_parameters": []
}
```

Declare the redirect URI with the authorization server. The adapter replaces
the absent port with an available port and registers that complete URI in the
authorization request. `additional_parameters` and
`additional_token_parameters` are optional arrays of `{ "name", "value" }`
objects.

Create a cancellation handle before starting an operation. It can be
cancelled from another thread; keep it alive until the blocking call returns,
then free it. Free the result after copying its value. The successful
authorization result value is the serialized authentication state, which
contains sensitive tokens and must be stored securely. Non-success values are
UTF-8 error messages.

## C++ usage

```cpp
#include "native_oidc_windows.h"
#include <string>
#include <thread>

const char *requestJsonUtf8 = R"({
  "issuer": "https://issuer.example",
  "client_id": "native-client",
  "redirect_uri": "http://127.0.0.1/oauth/callback",
  "scopes": ["openid", "profile"]
})";
auto *cancellation = native_oidc_windows_cancellation_new();
int resultStatus = NATIVE_OIDC_WINDOWS_STATUS_ERROR;
std::string resultValue;
std::thread worker([&] {
    auto *result = native_oidc_windows_authorize(requestJsonUtf8, cancellation);
    resultStatus = native_oidc_windows_result_status(result);
    const auto *value = native_oidc_windows_result_value(result);
    if (value != nullptr) {
        resultValue = value;
    }
    native_oidc_windows_result_free(result);
});
// Call cancellation_cancel from another thread to cancel the operation.
worker.join();
native_oidc_windows_cancellation_free(cancellation);
```

To cancel while the call is running, invoke
`native_oidc_windows_cancellation_cancel(cancellation)` from another thread. After
joining, inspect `resultStatus` and `resultValue` on the caller thread.

The [Windows C++ user guide](https://github.com/ProjectFlora/NativeOIDC/blob/main/docs/windows-cpp-guide.md)
builds on this with CMake setup, JSON request construction, DPAPI-protected state storage,
refresh, logout, timeouts, and error handling.

Releases after v0.8.0 also publish `NativeOIDC-Docs-<version>.zip`, the
documentation of every platform from the same commit as this package: the
Windows C++ and .NET guides, the Windows ABI and .NET reference, the Rust API
reference, and the examples. Download it with `SHA256SUMS` from the same
GitHub Release, verify it, and open `NativeOIDC-Docs-<version>/README.md`.

## .NET interop

The same C ABI can be called from C# or VB.NET using P/Invoke. Declare UTF-8
strings explicitly and use `IntPtr` for the opaque handles. For example, with
C#:

```csharp
[DllImport("native_oidc.dll", CallingConvention = CallingConvention.Cdecl,
    EntryPoint = "native_oidc_windows_authorize")]
internal static extern IntPtr Authorize(
    [MarshalAs(UnmanagedType.LPUTF8Str)] string requestJson,
    IntPtr cancellation);
```

[`dotnet/NativeOidcWindows.cs`](dotnet/NativeOidcWindows.cs) provides an async C#
wrapper that runs the blocking call on a worker and connects a
`CancellationToken` to the native cancellation handle. The wrapper project
targets .NET Standard 2.1. Add the wrapper and `native_oidc.dll` to a
compatible Windows .NET application:

```csharp
var stateJson = await NativeOidcWindows.AuthorizeAsync(requestJson, cancellationToken);
```

The [Windows .NET user guide](https://github.com/ProjectFlora/NativeOIDC/blob/main/docs/windows-dotnet-guide.md)
builds on this with project setup, JSON request construction, DPAPI-protected state storage,
refresh, logout, cancellation, and error handling.

From the first release published through the NuGet channel
([Issue #469](https://github.com/ProjectFlora/NativeOIDC/issues/469)), .NET
applications can also install the compiled wrapper and the native libraries
for `win-x64` and `win-arm64` with a `PackageReference` to
[`NativeOIDC`](https://www.nuget.org/packages/NativeOIDC) instead of adding
the wrapper source and the DLL by hand; see
[Install from NuGet](https://github.com/ProjectFlora/NativeOIDC/blob/main/docs/windows-dotnet-guide.md#install-from-nuget).
The ZIP above remains the channel for C and C++ consumers.

VB.NET can call the same C ABI with P/Invoke.

### Wrapper tests

The wrapper has an xUnit test project, `dotnet/NativeOidcWindows.Tests/`,
that runs on any operating system with `dotnet test` from the repository
root:

```text
dotnet test native/windows/dotnet/NativeOidcWindows.Tests/NativeOidcWindows.Tests.csproj
```

The argument-validation tests always run. The tests that exercise the native
library need `native_oidc.dll` next to the test assembly or on `PATH` (build
the `cdylib` first, as described above) and skip when it is missing. The CI
`windows_core` job runs the same project with coverlet coverage, sets
`NATIVE_OIDC_REQUIRE_NATIVE_TESTS=1` so the native tests fail instead of
skipping when the DLL cannot be loaded, and publishes the LCOV as the
`windows-dotnet-lcov-coverage` artifact
([coverage documentation](https://github.com/ProjectFlora/NativeOIDC/blob/main/docs/coverage-report.md#net-wrapper-coverage)).

The adapter targets the `x86_64-pc-windows-msvc` and
`aarch64-pc-windows-msvc` Rust targets, and the release packages ship one
architecture per ZIP (Issue #434). The
supported Windows client versions are those supported by Microsoft at each
release; review the matrix and validation targets for every release.

## Token refresh

Call `native_oidc_windows_refresh` on a worker thread with the same cancellation
handle lifecycle as authorization. Its JSON request uses either `issuer` to
discover provider metadata, or explicit `authorization_endpoint` and
`token_endpoint` values. With explicit endpoints, supply both `issuer` and
`jwks_uri` to validate a refreshed ID Token. `state` is the serialized
authentication state from a previous successful result:

```json
{
  "authorization_endpoint": "https://issuer.example/authorize",
  "token_endpoint": "https://issuer.example/token",
  "client_id": "native-client",
  "state": {
    "token_response": {
      "access_token": "current-access-token",
      "token_type": "Bearer",
      "refresh_token": "current-refresh-token"
    }
  },
  "additional_parameters": []
}
```

The state must contain a non-empty refresh token. `additional_parameters` is
an optional array of `{ "name", "value" }` objects added to the token request;
names must be unique. The returned status and value use
`native_oidc_windows_result_*`, and a successful result value is the
updated serialized authentication state, which must be persisted so later
refreshes present the current refresh token. A failed or cancelled refresh
leaves the previous state valid. The .NET wrapper exposes the same operation as
`NativeOidcWindows.RefreshAsync`.

## Host-supplied state store

Instead of saving the returned state itself, a host can supply a store. A
stored session then saves the new state after every refresh and deletes it on
local sign-out. C and C++ hosts pass callbacks in
`NativeOidcWindowsStateStore` to `native_oidc_windows_stored_session_create`
or `native_oidc_windows_stored_session_restore`; .NET hosts implement
`IAuthenticationStateStore` and use `StoredSession`. The library ships no
store, and the host remains responsible for protecting the tokens. The
functions, statuses, and callback rules are in the
[Windows ABI and .NET reference](https://github.com/ProjectFlora/NativeOIDC/blob/main/docs/windows-api.md#host-supplied-state-store).

## End-session

Call `native_oidc_windows_end_session` on a worker thread with the same
cancellation handle lifecycle as authorization. Its JSON request uses either
`issuer` to discover the provider's `end_session_endpoint`, or explicit
`authorization_endpoint`, `token_endpoint`, and `end_session_endpoint` values.
The endpoint must use HTTPS:

```json
{
  "authorization_endpoint": "https://issuer.example/authorize",
  "token_endpoint": "https://issuer.example/token",
  "end_session_endpoint": "https://issuer.example/endsession",
  "client_id": "native-client",
  "id_token_hint": "current-id-token",
  "logout_hint": "user@example.com",
  "ui_locales": "en-US de-DE"
}
```

`id_token_hint`, `logout_hint`, and `ui_locales` are optional. Without
`post_logout_redirect_uri`, the adapter
opens the system browser and returns success with an empty value. With a
portless `http://127.0.0.1` `post_logout_redirect_uri`, it chooses an available
port, opens the browser, and validates the returned state on a loopback
callback; the successful result value is a JSON object with the validated
`state` and any additional parameters:

```json
{
  "state": "validated-state",
  "additional_parameters": []
}
```

The returned status and value use `native_oidc_windows_result_*`.
End-session does not delete local authentication state: delete local state
separately after logout. The .NET wrapper exposes the same operation as
`NativeOidcWindows.EndSessionAsync`.

## Token revocation

Call `native_oidc_windows_revoke` on a worker thread with the same cancellation
handle lifecycle as authorization. Its JSON request uses either `issuer` to
discover the optional `revocation_endpoint`, or explicit authorization,
token, and revocation endpoints. The latter is useful when discovery is not
available. An explicit revocation endpoint uses HTTPS, or HTTP on a loopback
host such as a local test provider; a discovered one must use HTTPS:

```json
{
  "authorization_endpoint": "https://issuer.example/authorize",
  "token_endpoint": "https://issuer.example/token",
  "revocation_endpoint": "https://issuer.example/revoke",
  "client_id": "native-client",
  "token": "refresh-token",
  "token_type_hint": "refresh_token"
}
```

`token_type_hint` may be `access_token` or `refresh_token`; omit it when the
provider does not require a hint. The returned status and value use
`native_oidc_windows_result_*`, and a successful result has an empty
value. Revocation does not delete local authentication state: delete local
state even when the network request fails or is cancelled. The .NET wrapper
exposes the same operation as `NativeOidcWindows.RevokeAsync`.
