# Windows .NET user guide

Return to the [documentation index](README.md). This guide covers the
Windows-specific setup and the C# calls through the .NET wrapper that ships
in the Windows package. Behavior shared by every language (state lifecycle,
refresh semantics, logout policy, error categories) is described once in the
[shared user guide](user-guide.md) and is not repeated here. The wrapper
contract is in the [Windows ABI reference](windows-api.md#net-wrapper), the
request fields and their validation are in
[request and response fields](windows-api.md#request-and-response-fields),
and the JSON request examples for each operation are in the
[Windows adapter README](../native/windows/README.md). The
[Windows C++ user guide](windows-cpp-guide.md) covers the same operations
through the C ABI. The [API coverage matrix](api-coverage.md) lists every
operation.

The guide targets the published **v0.12.0** release. The .NET wrapper calls
that v0.9.0 had are unchanged; v0.10.0 added the validated ID Token claims
and trusted audiences (see [Migrating from v0.9.0](#migrating-from-v090)),
v0.11.0 added `max_age` and the `iss` requirement to the authorize
request JSON (see [Migrating from v0.10.0](#migrating-from-v0100)), and
v0.12.0 bounds every HTTP request with a 60-second deadline and rejects
duplicate additional parameter names in the authorize request JSON (see
[Migrating from v0.11.0](#migrating-from-v0110)).
Check the matching tag when you install another version.

Every `csharp` block in this guide, together with the `Program.cs` of the
[minimal application](#minimal-application), is compiled by the Windows .NET
guide fixture, which also runs the representative paths against a local mock
provider. See [section 9](#9-verification-coverage-and-known-limits).

## 1. Versions, installation, and build

| Item | v0.12.0 |
| --- | --- |
| Wrapper | C# source, `ProjectFlora.NativeOidc.NativeOidcWindows`, targeting .NET Standard 2.1 |
| Distribution | The ZIP below. From the first release published through the NuGet channel, also the `NativeOIDC` package on nuget.org (see [Install from NuGet](#install-from-nuget)) |
| Hosts | Any .NET implementation of .NET Standard 2.1 on Windows: .NET Core 3.0 or later and .NET 5 or later. .NET Framework does not implement .NET Standard 2.1 |
| Examples | C# 12 on .NET 8 (`net8.0-windows`); they use `System.Text.Json`, which is part of .NET Core 3.0 and later |
| Architecture | x64 (`x86_64-pc-windows-msvc`). The v0.12.0 process must be x64: Windows on Arm runs an x64 process under emulation; releases that include [Issue #434](https://github.com/ProjectFlora/NativeOIDC/issues/434) also ship a native ARM64 package (see [Download and verify](#download-and-verify)) |
| Toolchain | The .NET SDK. No C++ toolchain is needed |
| Windows versions | Microsoft-supported Windows client versions, reviewed each release (see the [support matrix](support-matrix.md)) |
| Runtime dependencies | The .NET runtime (or a self-contained publish). The DLL contains its HTTP client and async runtime |

### Download and verify

Download `native-oidc-windows-0.12.0.zip` and `SHA256SUMS` from the
[v0.12.0 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v0.12.0),
then verify the checksum from the download directory and extract the ZIP
next to the project file:

```powershell
$asset = 'native-oidc-windows-0.12.0.zip'
$expected = ((Select-String SHA256SUMS -Pattern "  $([regex]::Escape($asset))$").Line -split '\s+')[0]
$actual = (Get-FileHash $asset -Algorithm SHA256).Hash.ToLowerInvariant()
if ($actual -ne $expected) { throw 'SHA-256 mismatch' }
Expand-Archive $asset -DestinationPath third_party/native-oidc-windows-0.12.0
```

The v0.12.0 release ships the x64 asset only. From the release that includes
[Issue #434](https://github.com/ProjectFlora/NativeOIDC/issues/434), releases also
ship `native-oidc-windows-arm64-<version>.zip`: the same package layout built for
`aarch64-pc-windows-msvc`. Pick the asset that matches your app's architecture —
a Windows on Arm app can target ARM64 and use the ARM64 asset natively, or stay
x64 and run under emulation — and verify it against `SHA256SUMS` the same way as
above.

The ZIP has no top-level directory, so the extracted
`third_party/native-oidc-windows-0.12.0` directory is the package root. It
contains:

| File | Use |
| --- | --- |
| `dotnet/NativeOidcWindows.cs` | The .NET wrapper; compile it into the application |
| `dotnet/NativeOidcWindows.csproj` | A .NET Standard 2.1 project for the wrapper alone, for hosts that prefer a project reference; this guide compiles the source file instead |
| `native_oidc.dll` | Runtime library; ship it next to the application |
| `include/native_oidc_windows.h`, `native_oidc.dll.lib` | C header and import library (not used from .NET) |
| `README.md` | The [Windows adapter README](../native/windows/README.md) of the release |
| `LICENSE`, `THIRD_PARTY_LICENSES.txt`, `RUST_STANDARD_LIBRARY_COPYRIGHT.html` | Ship these notices with the application (see [third-party licenses](../README.md#third-party-licenses)) |

### Install from NuGet

From the first release published through the NuGet channel, the wrapper and
both native libraries are also published to nuget.org as
[`NativeOIDC`](https://www.nuget.org/packages/NativeOIDC) (see
[Releasing](releasing.md#publishing-to-nuget) for the publication procedure
and the one-time setup it needs). A .NET consumer then installs them with a
package reference instead of downloading and verifying a ZIP:

```xml
<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <TargetFramework>net8.0-windows</TargetFramework>
    <!-- Pick the architecture your app runs on: win-x64 or win-arm64. -->
    <RuntimeIdentifier>win-x64</RuntimeIdentifier>
  </PropertyGroup>
  <ItemGroup>
    <!-- Use the version the package page shows as the latest. -->
    <PackageReference Include="NativeOIDC" Version="X.Y.Z" />
  </ItemGroup>
</Project>
```

Build or publish for the RID your app runs on — `dotnet build --runtime
win-x64`, `dotnet publish -r win-arm64`, or `RuntimeIdentifier` in the
project as above. NuGet then copies the matching `native_oidc.dll` into the
output directory next to the app, and the `DllImport` finds it exactly as in
the ZIP flow. A build without a runtime identifier does not copy the native
DLL, so set a RID the same way the ZIP flow's `PlatformTarget` guidance below
does.

The package carries the same bytes as the ZIPs of its release:

| File | Use |
| --- | --- |
| `lib/netstandard2.1/NativeOidcWindows.dll` | The compiled wrapper; the `ProjectFlora.NativeOidc` namespace is the ZIP's source compiled |
| `runtimes/win-x64/native/native_oidc.dll`, `runtimes/win-arm64/native/native_oidc.dll` | The native library per architecture; NuGet selects the pair for the project's RID |
| `LICENSE`, `THIRD_PARTY_LICENSES.txt`, `RUST_STANDARD_LIBRARY_COPYRIGHT.html` | The release's notices, at the package root |

Everything after this section is identical under either installation: the
wrapper API, the request JSON, and the state lifecycle do not change. The ZIP
flow stays the channel for C and C++ consumers and the fallback when NuGet is
unavailable. The `NativeOIDC` package itself is validated after publication by
the [release consumer validation](../README.md#release-consumer-validation)
NuGet jobs, which restore it from nuget.org and run a consumer on both
architectures.

### Project file

Compile the wrapper source into the application and copy the DLL to the
output directory. The examples also use DPAPI through the
`System.Security.Cryptography.ProtectedData` package. (With the
[Install from NuGet](#install-from-nuget) package, the `PackageReference`
replaces both the source compilation and the DLL copy, and the RID setup
replaces `PlatformTarget` and `RuntimeIdentifier`.)

```xml
<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <OutputType>Exe</OutputType>
    <TargetFramework>net8.0-windows</TargetFramework>
    <Nullable>enable</Nullable>
    <!-- native_oidc.dll is x64 only. -->
    <PlatformTarget>x64</PlatformTarget>
    <RuntimeIdentifier>win-x64</RuntimeIdentifier>
    <NativeOidcPackage>$(MSBuildProjectDirectory)\third_party\native-oidc-windows-0.12.0</NativeOidcPackage>
  </PropertyGroup>
  <ItemGroup>
    <!-- Keep the package's own files out of the default **/*.cs glob. -->
    <Compile Remove="third_party\**" />
    <Compile Include="$(NativeOidcPackage)\dotnet\NativeOidcWindows.cs" Link="NativeOidc\NativeOidcWindows.cs" />
    <None Include="$(NativeOidcPackage)\native_oidc.dll" Link="native_oidc.dll" CopyToOutputDirectory="PreserveNewest" />
    <PackageReference Include="System.Security.Cryptography.ProtectedData" Version="8.0.0" />
  </ItemGroup>
</Project>
```

The project has two source files next to the project file: `AuthClient.cs`,
which holds every `csharp` block of this guide in order, and the
`Program.cs` of the [minimal application](#minimal-application). Build and
run:

```powershell
dotnet build --configuration Release
dotnet run --configuration Release
# A self-contained x64 application:
dotnet publish --configuration Release --self-contained true
```

Without `PlatformTarget` and `RuntimeIdentifier`, a project can run as an
Arm64 or x86 process, and loading `native_oidc.dll` then fails with
`BadImageFormatException`. A missing DLL fails with `DllNotFoundException`
on the first call. Both come from P/Invoke, not from NativeOIDC.

### Sample app

A runnable sample lives in [`samples/windows/`](../samples/windows/README.md):
a minimal C# console app (`samples/windows/dotnet`) that compiles the
published package's wrapper source into the app and runs the authorization
code + PKCE flow with the system browser. It runs turnkey against the
repository's local mock provider
([`scripts/real_browser_mock_provider.py`](../scripts/real_browser_mock_provider.py)),
or against your own provider configured with command-line arguments. Build
and run it as described in its README; the SDK version it consumes is the
published Windows ZIP (`0.9.0` by default), overridable with
`-p:NativeOidcPackage`. The sample also ships a C++ app
(`samples/windows/cpp`) that demonstrates the same flow through the C ABI.

### Wrapper and usings

The wrapper is one static class, `NativeOidcWindows`, with one method per
operation (`AuthorizeAsync`, `RefreshAsync`, `EndSessionAsync`,
`RevokeAsync`). It converts strings to and from UTF-8, runs the blocking
native call on a thread-pool thread, connects the `CancellationToken` to the
native cancellation handle, and frees every native handle. The host never
calls the C functions or frees anything. The examples in this guide start
with these directives:

```csharp
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Threading;
using System.Threading.Tasks;
using ProjectFlora.NativeOidc;

namespace MyApp;
```

### Migrating from v0.11.0

The .NET wrapper calls and the state JSON are unchanged. The change that
applies to every surface (the 60-second per-request deadline) is in the
[shared user guide](user-guide.md#migrating-from-v0110). In the .NET wrapper:

- HTTP requests that previously waited indefinitely on a stalled provider now
  fail after 60 seconds with the transport failure `InvalidOperationException`,
  like any HTTP or network failure. The request is not retried, and the
  timeout does not cancel the operation's cancellation. No method, exception
  type, or request JSON key changes.
- `AuthorizeAsync` throws `InvalidOperationException` ("parameter names must
  be unique") before the browser opens when a name appears more than once in
  `additional_parameters` or in `additional_token_parameters`, as
  `RefreshAsync` and the Apple and Android surfaces already did. Before, the
  last value silently won. Send each name once
  ([#331](https://github.com/ProjectFlora/NativeOIDC/issues/331)).

### Migrating from v0.10.0

The .NET wrapper calls and the state JSON are unchanged. The changes that apply to every
surface (`max_age`, registration errors, and the optional `iss`
requirement) are in the [shared user
guide](user-guide.md#migrating-from-v0100). In the request JSON:

- A `max_age` entry in `additional_parameters` is rejected. Set
  `max_age_seconds` in the authorize request JSON instead
  ([#263](https://github.com/ProjectFlora/NativeOIDC/issues/263)).
- New: `max_age_seconds` and `authorization_response_iss_required` in the
  authorize request JSON (see the
  [Windows ABI reference](windows-api.md)). v0.10.0
  DLLs ignore both keys.

### Migrating from v0.9.0

The changes that apply to every surface (saved state, the exact issuer,
additional ID Token audiences, refreshed ID Tokens, the authorization
response `iss`, and provider error text) are in the [shared user
guide](user-guide.md#migrating-from-v090). In .NET code:

- The .NET wrapper calls that v0.9.0 had are unchanged. The C ABI renames
  ([#293](https://github.com/ProjectFlora/NativeOIDC/issues/293)) are inside
  the wrapper; use the `NativeOidcWindows.cs` from the v0.10.0 package.
- Exception messages changed, for example caller-input errors start with
  `invalid input:`. Catch the exception type, not the message text.
- New: `trusted_audiences` in the authorize and refresh request JSON (see
  [Requests for each operation](#requests-for-each-operation)) and
  `NativeOidcWindows.GetIdTokenClaims`.

## 2. Configuration, JSON, and the loopback redirect

### Provider configuration

Register a native public client with the provider (no client secret) and
the loopback redirect URI, as described in the
[shared guide](user-guide.md#configure-a-native-public-client). Each
operation takes its configuration in its own JSON request, so the host keeps
the settings and builds a request per call. This record holds them; `null`
means "omit the field":

```csharp
public sealed record Parameter(string Name, string Value);

// Provider and client settings. Store them with the state: the state JSON
// does not record which provider or client it belongs to.
public sealed record ProviderConfig
{
    // Discovery: set Issuer and leave both endpoints null.
    // Explicit configuration: set both endpoints. For OIDC ID Token
    // validation also set Issuer and JwksUri together; with explicit
    // endpoints, an issuer without JwksUri is rejected.
    public string? Issuer { get; init; }
    public string? AuthorizationEndpoint { get; init; }
    public string? TokenEndpoint { get; init; }
    public string? JwksUri { get; init; }
    // Optional operation endpoints. With explicit configuration they are
    // required for end-session and revocation; with discovery they override
    // the discovered values.
    public string? EndSessionEndpoint { get; init; }
    public string? RevocationEndpoint { get; init; }

    public required string ClientId { get; init; }
    // Portless http://127.0.0.1 or http://[::1] templates; the adapter picks the port.
    public required string RedirectUri { get; init; }
    public string? PostLogoutRedirectUri { get; init; }  // null: no post-logout callback
    public IReadOnlyList<string> Scopes { get; init; } = Array.Empty<string>();
    // Authorization request.
    public IReadOnlyList<Parameter> AdditionalParameters { get; init; } = Array.Empty<Parameter>();
    // Code exchange.
    public IReadOnlyList<Parameter> AdditionalTokenParameters { get; init; } = Array.Empty<Parameter>();
}
```

For example, discovery from an issuer, or explicit endpoints with OIDC
validation for a provider without a discovery document:

```csharp
public static class Configurations
{
    public static ProviderConfig Discovered() => new()
    {
        Issuer = "https://issuer.example",
        ClientId = "native-client",
        RedirectUri = "http://127.0.0.1/oauth/callback",
        PostLogoutRedirectUri = "http://127.0.0.1/oauth/logout",
        Scopes = new[] { "openid", "profile", "offline_access" },
    };

    public static ProviderConfig Explicit() => new()
    {
        Issuer = "https://issuer.example",
        AuthorizationEndpoint = "https://issuer.example/authorize",
        TokenEndpoint = "https://issuer.example/token",
        JwksUri = "https://issuer.example/jwks",
        EndSessionEndpoint = "https://issuer.example/endsession",
        RevocationEndpoint = "https://issuer.example/revoke",
        ClientId = "native-client",
        RedirectUri = "http://127.0.0.1/oauth/callback",
        Scopes = new[] { "openid", "profile", "offline_access" },
    };
}
```

Endpoint URL rules (HTTPS, and where loopback HTTP is allowed) are listed in
the [ABI reference](windows-api.md#request-and-response-fields). Discovery
runs inside each operation that uses `Issuer`; there is no standalone
discovery call and no way to inspect the resolved endpoints.

### Requests for each operation

Every request is a JSON object in a .NET `string`. The wrapper marshals it
as UTF-8, so the host passes ordinary strings and never converts encodings.
Build requests with `System.Text.Json.Nodes` instead of concatenating
strings, so that values are escaped correctly.

State and ID Token claims can be nested more deeply than the 64 levels that
`System.Text.Json` reads by default: the library accepts additional claims
nested up to 124 levels, which the state holds three levels deep. Pass
`SdkJson.Options` whenever you parse JSON that the library returned:

```csharp
public static class SdkJson
{
    // Covers the deepest state and claims JSON the library returns (127
    // levels).
    public static readonly JsonDocumentOptions Options = new() { MaxDepth = 128 };
}

public static class Requests
{
    public static string Authorization(ProviderConfig config)
    {
        var request = ConfigurationFields(config);
        SetOptional(request, "jwks_uri", config.JwksUri);
        request["redirect_uri"] = config.RedirectUri;
        var scopes = new JsonArray();
        foreach (var scope in config.Scopes)
        {
            scopes.Add(JsonValue.Create(scope));
        }
        request["scopes"] = scopes;
        request["additional_parameters"] = ParametersJson(config.AdditionalParameters);
        request["additional_token_parameters"] = ParametersJson(config.AdditionalTokenParameters);
        return request.ToJsonString();
    }

    // The stored state goes back as stored. JsonNode.Parse keeps the source
    // text of numbers, so integers in preserved token-response fields are
    // not rounded on the way back.
    public static string Refresh(ProviderConfig config, string stateJson)
    {
        var request = ConfigurationFields(config);
        SetOptional(request, "jwks_uri", config.JwksUri);
        request["state"] = JsonNode.Parse(stateJson, documentOptions: SdkJson.Options);
        return request.ToJsonString();
    }

    // The stored-session refresh request: the same fields as Refresh, without
    // the "state" member, which the session supplies.
    public static string StoredRefresh(ProviderConfig config)
    {
        var request = ConfigurationFields(config);
        SetOptional(request, "jwks_uri", config.JwksUri);
        return request.ToJsonString();
    }

    public static string EndSession(ProviderConfig config, string? idTokenHint)
    {
        var request = ConfigurationFields(config);
        SetOptional(request, "end_session_endpoint", config.EndSessionEndpoint);
        SetOptional(request, "id_token_hint", idTokenHint);
        SetOptional(request, "post_logout_redirect_uri", config.PostLogoutRedirectUri);
        return request.ToJsonString();
    }

    public static string Revocation(ProviderConfig config, string token, string tokenTypeHint)
    {
        var request = ConfigurationFields(config);
        SetOptional(request, "revocation_endpoint", config.RevocationEndpoint);
        request["token"] = token;
        request["token_type_hint"] = tokenTypeHint;
        return request.ToJsonString();
    }

    // Fields that select the configuration, shared by every operation.
    private static JsonObject ConfigurationFields(ProviderConfig config)
    {
        var request = new JsonObject();
        SetOptional(request, "issuer", config.Issuer);
        SetOptional(request, "authorization_endpoint", config.AuthorizationEndpoint);
        SetOptional(request, "token_endpoint", config.TokenEndpoint);
        request["client_id"] = config.ClientId;
        return request;
    }

    private static void SetOptional(JsonObject request, string name, string? value)
    {
        if (value is not null)
        {
            request[name] = value;
        }
    }

    private static JsonArray ParametersJson(IEnumerable<Parameter> parameters)
    {
        var array = new JsonArray();
        foreach (var parameter in parameters)
        {
            array.Add(new JsonObject { ["name"] = parameter.Name, ["value"] = parameter.Value });
        }
        return array;
    }
}
```

The refresh request also accepts an `additional_parameters` array for the
refresh token request; the examples do not use it.

### Loopback redirect

`RedirectUri` and `PostLogoutRedirectUri` must be portless
`http://127.0.0.1/...` or `http://[::1]/...` URIs. For each operation the
adapter binds an available port on the template's loopback address, puts that
port in the URI it sends, and waits
for the browser to return to it. Register the redirect with the provider in
the form it accepts for loopback clients, usually the portless URI, as
[RFC 8252 section 7.3](https://www.rfc-editor.org/rfc/rfc8252#section-7.3)
describes. `localhost`, other addresses, a fixed port, HTTPS, and custom
schemes are rejected. The listener's behavior is specified in
[loopback callback](loopback-callback.md).

The provider must accept any port in a loopback redirect. Auth0 did not when
checked, so desktop sign-in with it cannot complete; see
[provider requirement](loopback-callback.md#provider-requirement-any-port).

## 3. Authorization, tokens, and expiry

### Results and exceptions

Each wrapper method returns a task that completes when the native call has
returned:

- Success: `AuthorizeAsync` and `RefreshAsync` return the authentication
  state JSON, `EndSessionAsync` returns the logout response JSON or an empty
  string, and `RevokeAsync` returns no value.
- Cancellation: `OperationCanceledException`.
- Any other failure: `InvalidOperationException`, whose `Message` is
  diagnostic text, not a stable format.
- A `null` request throws `ArgumentNullException` before any work starts.

Each call creates and frees its own native cancellation handle and result,
so calls are independent and need no cleanup.

### The client: state, operations, and serialization

`AuthClient` holds the configuration and the protected store
([section 4](#4-secure-persistence-and-restoration)). It serializes every
operation that reads or writes the state through an async lock, as the
[shared guide](user-guide.md#save-restore-and-refresh) requires, so a late
refresh cannot write tokens back after sign-out. Because the wrapper's
tasks complete only after the native call has returned, the lock is never
released while a native call still uses the state. Each operation takes a
host timeout and a `CancellationToken`; cancelling the token cancels the
operation whether it is running or still waiting for the lock. The class is
`partial` so that its operations can follow the sections of this guide:

```csharp
public sealed partial class AuthClient : IDisposable
{
    private readonly ProviderConfig config;
    private readonly ProtectedStateStore store;
    private readonly SemaphoreSlim stateLock = new(1, 1);  // held for each whole operation

    public AuthClient(ProviderConfig config, ProtectedStateStore store)
    {
        this.config = config;
        this.store = store;
    }

    public void Dispose() => stateLock.Dispose();

    // The tokens of the stored state, or null when signed out.
    public Task<Tokens?> StoredTokensAsync(CancellationToken cancellationToken = default) =>
        RunLockedAsync<Tokens?>(Timeout.InfiniteTimeSpan, cancellationToken, _ =>
        {
            var state = store.Load();
            return Task.FromResult(state is null ? null : Tokens.Read(state));
        });

    // Runs one operation under the state lock. The timeout starts once the
    // lock is held.
    private async Task<T> RunLockedAsync<T>(
        TimeSpan timeout,
        CancellationToken cancellationToken,
        Func<CancellationToken, Task<T>> operation)
    {
        await stateLock.WaitAsync(cancellationToken).ConfigureAwait(false);
        try
        {
            return await WithTimeoutAsync(timeout, cancellationToken, operation).ConfigureAwait(false);
        }
        finally
        {
            stateLock.Release();
        }
    }

    // Passes the operation a token that is cancelled by cancellationToken or
    // when the timeout elapses. An operation already cancelled does not start.
    private static async Task<T> WithTimeoutAsync<T>(
        TimeSpan timeout,
        CancellationToken cancellationToken,
        Func<CancellationToken, Task<T>> operation)
    {
        using var limit = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
        limit.CancelAfter(timeout);
        limit.Token.ThrowIfCancellationRequested();
        return await operation(limit.Token).ConfigureAwait(false);
    }
}
```

### Authorization

`NativeOidcWindows.AuthorizeAsync` resolves the configuration, binds the
loopback listener, opens the system browser with the authorization URL
(PKCE, state and, for `openid`, nonce are generated inside), validates the
callback, exchanges the code, validates any ID Token, and returns the
authentication-state JSON. The authorization URL and nonce are not exposed.

The call waits for the browser callback **without a timeout of its own**: if
the user closes the browser, it waits until it is cancelled. Always pass a
host timeout (or cancel from a Cancel button). Cancellation stops the wait
but cannot close the browser window.

```csharp
public sealed partial class AuthClient
{
    // Opens the system browser, waits for the callback, and saves the new
    // state. A failed or cancelled sign-in keeps any stored state.
    public Task SignInAsync(TimeSpan timeout, CancellationToken cancellationToken = default) =>
        RunLockedAsync(timeout, cancellationToken, async token =>
        {
            var state = await NativeOidcWindows.AuthorizeAsync(Requests.Authorization(config), token)
                .ConfigureAwait(false);
            store.Save(state);
            return true;
        });
}
```

### Using the client from a UI

Await the client from the UI thread in WinForms, WPF, WinUI, or MAUI: the
wrapper runs the native call on a thread-pool thread, and the `await`
returns to the UI thread. Never block the UI thread with `.Result` or
`.Wait()`. A Cancel button cancels the operation's
`CancellationTokenSource`:

```csharp
// Sign-in for a UI. Call RunAsync from an async Sign in button handler and
// Cancel from a Cancel button. Both run on the UI thread, so the field
// needs no lock.
public sealed class SignInCommand
{
    private readonly AuthClient client;
    private CancellationTokenSource? running;

    public SignInCommand(AuthClient client) => this.client = client;

    public bool IsRunning => running is not null;

    // Returns a message for the user. Diagnostic text goes to the log only.
    public async Task<string> RunAsync()
    {
        if (running is not null)
        {
            return "Sign-in is already running.";
        }
        using var cancellation = new CancellationTokenSource();
        running = cancellation;
        try
        {
            await client.SignInAsync(TimeSpan.FromMinutes(5), cancellation.Token);
            return "Signed in.";
        }
        catch (OperationCanceledException)
        {
            return "Sign-in was cancelled or timed out.";
        }
        catch (InvalidOperationException error)
        {
            Trace.TraceWarning("Sign-in failed: {0}", error.Message);
            return "Sign-in failed. Try again.";
        }
        finally
        {
            running = null;
        }
    }

    // Stops waiting for the browser. It cannot close the browser window.
    public void Cancel() => running?.Cancel();
}
```

Show the user your own messages. The diagnostic text can contain provider
descriptions, which are untrusted.

### Tokens and expiry

The successful value is the complete authentication state. Its format is
described in the
[ABI reference](windows-api.md#request-and-response-fields): `token_response`
holds the tokens, `expires_at` is the absolute access-token expiry in Unix
seconds (or `null`), and `oidc_nonce` is kept for later ID Token validation.
The wrapper has no token or expiry accessors, so the host reads the JSON:

```csharp
public sealed record Tokens(
    string AccessToken,
    string TokenType,
    string? RefreshToken,
    string? IdToken,
    long? ExpiresAt)  // Unix seconds
{
    // Throws JsonException, KeyNotFoundException, or InvalidOperationException
    // when the JSON is not a valid state.
    public static Tokens Read(string stateJson)
    {
        using var document = JsonDocument.Parse(stateJson, SdkJson.Options);
        var state = document.RootElement;
        var response = state.GetProperty("token_response");
        return new Tokens(
            response.GetProperty("access_token").GetString() ?? throw new JsonException("access_token is null"),
            response.GetProperty("token_type").GetString() ?? throw new JsonException("token_type is null"),
            OptionalString(response, "refresh_token"),
            OptionalString(response, "id_token"),
            state.TryGetProperty("expires_at", out var expiresAt) && expiresAt.ValueKind == JsonValueKind.Number
                ? expiresAt.GetInt64()
                : null);
    }

    public static long UnixNow() => DateTimeOffset.UtcNow.ToUnixTimeSeconds();

    // True when the access token expires within skewSeconds. An unknown
    // expiry returns false: use the token and refresh when the resource
    // server rejects it.
    public bool NeedsRefresh(long now, long skewSeconds = 60) =>
        ExpiresAt is long expiry && expiry <= now + skewSeconds;

    // Records print every property by default; never print the tokens.
    public override string ToString() => $"Tokens {{ TokenType = {TokenType}, ExpiresAt = {ExpiresAt} }}";

    private static string? OptionalString(JsonElement response, string name) =>
        response.TryGetProperty(name, out var value) && value.ValueKind == JsonValueKind.String
            ? value.GetString()
            : null;  // absent or null
}
```

Use the access token with its `TokenType` for resource-server calls. The ID
Token is an identity assertion, not an API credential. Before using the access
token, compare `TokenType` case-insensitively with `Bearer` (RFC 6749 §5.1);
the library stores the value as returned and does not normalize its case. If
you call UserInfo, compare the response's `sub` with the validated ID Token
subject and discard the response if they differ (Core §5.3.2). Do
not log tokens or the state JSON.

### Signed-in user

`NativeOidcWindows.GetIdTokenClaims` reads the claims of the validated ID
Token from the state JSON, also for state saved by earlier versions, without
a network request. Bind accounts to the issuer and subject together, because
`sub` is unique only within its issuer; the record's value equality compares
both:

```csharp
public sealed record SignedInUser(string Issuer, string Subject)
{
    // Null when the state has no ID Token (an authorization without openid).
    // The claims JSON also holds exp, iat, and, when present, auth_time, acr,
    // amr, azp, and additional_claims. Throws InvalidOperationException when
    // the JSON is not a valid state.
    public static SignedInUser? Read(string stateJson)
    {
        var claimsJson = NativeOidcWindows.GetIdTokenClaims(stateJson);
        if (claimsJson is null)
        {
            return null;
        }
        using var claims = JsonDocument.Parse(claimsJson, SdkJson.Options);
        return new SignedInUser(
            claims.RootElement.GetProperty("iss").GetString() ?? throw new JsonException("iss is null"),
            claims.RootElement.GetProperty("sub").GetString() ?? throw new JsonException("sub is null"));
    }
}
```

If the app calls the UserInfo endpoint, it must check that the UserInfo `sub`
equals `Subject`. See
[Identify the signed-in user](user-guide.md#identify-the-signed-in-user).

## 4. Secure persistence and restoration

The state contains the access, refresh, and ID Tokens, so the host must
protect it. This example stores it in a file encrypted with DPAPI for the
current Windows user. The file is replaced atomically, so a crash does not
leave a half-written state:

```csharp
public sealed class ProtectedStateStore
{
    // Application-specific DPAPI entropy. It ties the data to this
    // application but is not a secret: any process running as the same user
    // can read it.
    private static readonly byte[] Entropy = Encoding.UTF8.GetBytes("com.example.my-app/native-oidc-state/v1");

    private readonly string file;

    public ProtectedStateStore(string file) => this.file = Path.GetFullPath(file);

    private string TemporaryFile => file + ".tmp";

    public void Save(string stateJson)
    {
        var plaintext = Encoding.UTF8.GetBytes(stateJson);
        byte[] encrypted;
        try
        {
            encrypted = ProtectedData.Protect(plaintext, Entropy, DataProtectionScope.CurrentUser);
        }
        finally
        {
            CryptographicOperations.ZeroMemory(plaintext);
        }

        Directory.CreateDirectory(Path.GetDirectoryName(file)!);
        try
        {
            using (var stream = new FileStream(
                TemporaryFile, FileMode.Create, FileAccess.Write, FileShare.None, 4096, FileOptions.WriteThrough))
            {
                stream.Write(encrypted);
            }
            File.Move(TemporaryFile, file, overwrite: true);
        }
        catch
        {
            // Do not leave a copy of the tokens behind when the save fails.
            TryDelete(TemporaryFile);
            throw;
        }
    }

    // Returns null when no state is stored. Throws CryptographicException
    // when the file cannot be decrypted, for example after it was copied
    // from another user or machine.
    public string? Load()
    {
        byte[] encrypted;
        try
        {
            encrypted = File.ReadAllBytes(file);
        }
        catch (Exception error) when (error is FileNotFoundException or DirectoryNotFoundException)
        {
            return null;
        }
        var plaintext = ProtectedData.Unprotect(encrypted, Entropy, DataProtectionScope.CurrentUser);
        try
        {
            return Encoding.UTF8.GetString(plaintext);
        }
        finally
        {
            CryptographicOperations.ZeroMemory(plaintext);
        }
    }

    // Also removes a temporary file left by an interrupted save, which can
    // hold a newer refresh token than the stored state. Attempts both
    // deletions, then reports the first failure.
    public void Remove()
    {
        Exception? firstError = null;
        foreach (var path in new[] { file, TemporaryFile })
        {
            try
            {
                File.Delete(path);  // a missing file is not an error
            }
            catch (DirectoryNotFoundException)
            {
                // Nothing was ever saved.
            }
            catch (Exception error) when (error is IOException or UnauthorizedAccessException)
            {
                firstError ??= error;
            }
        }
        if (firstError is not null)
        {
            throw new IOException("Could not delete the protected state.", firstError);
        }
    }

    private static void TryDelete(string path)
    {
        try
        {
            File.Delete(path);
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException)
        {
        }
    }
}
```

What the host still decides:

- **Location:** a per-user directory such as one under `%LOCALAPPDATA%`
  (`Environment.SpecialFolder.LocalApplicationData`), one file per provider
  and client ID, because the state does not record its configuration.
- **Threat model:** DPAPI current-user protection stops other users and
  offline copies of the file, not malware running as the same user. Windows
  Credential Manager is an alternative, but its blob limit
  (`CRED_MAX_CREDENTIAL_BLOB_SIZE`, 2560 bytes) can be smaller than a state
  with an ID Token.
- **Plaintext copies:** the example clears its byte buffers, but .NET
  strings cannot be cleared, and the wrapper takes and returns strings. Keep
  the decrypted state short-lived.

Restoring is reading the file: there is no separate restore call. Pass the
loaded JSON to refresh unchanged. Restoration does not contact the provider,
so a restored token may already have been revoked.

### Store-backed state (optional)

Instead of calling `ProtectedStateStore` yourself, implement
`IAuthenticationStateStore` and let a stored session (`StoredSession`) own the
persistence: it saves the new state after every successful refresh and deletes
the entry on local sign-out, so a refresh that outlives sign-out cannot write
the deleted state back. The
[state store guide](state-store-guide.md) covers the contract, the error
mapping, the concurrency expectations, and the conformance check; the host
chooses the store and remains responsible for its security.

The store below adapts the protected file store above to one entry per key.
Keys are opaque and can contain characters a file name cannot, so the file
name is the hex encoding of the SHA-256 of the key's UTF-8 bytes. A store
reports a failure with `StateStoreException`; a `CryptographicException` (for
example a file copied from another user) reaches the session as
`StateStoreError.Other`, and no exception of a store crosses the native
boundary:

```csharp
public sealed class KeyedProtectedStateStore : IAuthenticationStateStore
{
    private readonly string directory;

    public KeyedProtectedStateStore(string directory) => this.directory = Path.GetFullPath(directory);

    private string FileFor(string key) => Path.Combine(
        directory, Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(key))) + ".bin");

    public Task<string?> LoadAsync(string key)
    {
        try
        {
            return Task.FromResult(new ProtectedStateStore(FileFor(key)).Load());
        }
        catch (Exception error) when (error is UnauthorizedAccessException)
        {
            throw new StateStoreException(StateStoreError.AccessDenied);
        }
        catch (Exception error) when (error is IOException)
        {
            throw new StateStoreException(StateStoreError.Unavailable);
        }
    }

    public Task SaveAsync(string key, string serializedState)
    {
        try
        {
            // The file store replaces the entry in one step, so a failed save
            // keeps the previous entry, as the contract requires.
            new ProtectedStateStore(FileFor(key)).Save(serializedState);
            return Task.CompletedTask;
        }
        catch (Exception error) when (error is UnauthorizedAccessException)
        {
            throw new StateStoreException(StateStoreError.AccessDenied);
        }
        catch (Exception error) when (error is IOException)
        {
            throw new StateStoreException(StateStoreError.Unavailable);
        }
    }

    public Task DeleteAsync(string key)
    {
        try
        {
            new ProtectedStateStore(FileFor(key)).Remove();
            return Task.CompletedTask;
        }
        catch (Exception error) when (error is UnauthorizedAccessException)
        {
            throw new StateStoreException(StateStoreError.AccessDenied);
        }
        catch (Exception error) when (error is IOException)
        {
            throw new StateStoreException(StateStoreError.Unavailable);
        }
    }
}
```

The stored-session flow, against the store above, has two paths: the sign-in
path runs after a new authorization, and the startup path runs on the next
launch and restores the entry. A returning user with only a saved entry
follows the startup path: running the sign-in path first would overwrite the
stored entry — possibly with older cached JSON — before the restore reads it.

```csharp
// What the host should do with the session the store flow hands back: the
// two failure handoffs need different operations, and the session alone
// cannot tell them apart.
public enum StoredSessionRecoveryAction
{
    // The store could not save the state the session holds: the save after
    // authorization failed, or the save of the rotated tokens after a refresh
    // failed and its retry also failed. The session is live and holds the
    // only copy of the tokens. Retry SaveAsync when the store is usable
    // again (the save does not refresh), then apply the state store guide's
    // policy for the session and the entry.
    SaveRetry,

    // Sign-out could not delete the entry and its retry also failed: the
    // session is signed out and the entry may still hold the stale tokens.
    // Retry SignOutAsync when the store is usable again (the retry deletes
    // the entry), then dispose.
    DeleteRetry,
}

// A session the store flow hands back, with the operation to retry on it.
public sealed record StoredSessionRecovery(StoredSession Session, StoredSessionRecoveryAction Action);

public static class StoreFlow
{
    // The sign-in path, after authorization: bind the new state to the
    // entry, then save it. A returning user with a saved entry does not run
    // this path: it would overwrite the stored entry before the startup
    // path below reads it. Create does not call the store; if the save
    // fails, the session still holds the tokens and the save can be retried
    // on it. Returns the recovery when the store cannot save the state:
    // SaveRetry, the caller owns the session from there, retries SaveAsync
    // when the store is usable again (the save does not refresh), then
    // applies the state store guide's policy. Returns null when the save
    // succeeded: the entry holds the new state. The session is disposed on
    // every exit that does not hand it back, including an exception outside
    // the recovery catch: the session's SafeHandle finalizer frees it on
    // garbage collection only later, and the native session and its
    // callback context wait until then.
    public static async Task<StoredSessionRecovery?> StoreFlowAsync(
        IAuthenticationStateStore store, string stateJson)
    {
        var session = StoredSession.Create(store, "account", stateJson);
        var handedBack = false;
        try
        {
            try
            {
                await session.SaveAsync();
            }
            catch (StoredSessionException)
            {
                // The store is unusable. Hand the session to the caller
                // instead of disposing it: it holds the tokens, and the
                // caller retries the save when the store is usable again.
                handedBack = true;
                return new StoredSessionRecovery(session, StoredSessionRecoveryAction.SaveRetry);
            }
        }
        finally
        {
            // Dispose unless the caller took the session over.
            if (!handedBack) session.Dispose();
        }
        return null;
    }

    // The startup path, on the next launch: restore the entry instead of
    // creating one, then refresh and sign out. Restoration does not contact
    // the provider, and a missing entry is a normal result: the path
    // returns null without writing, so the stored entry is never
    // overwritten before it is read, and the user signs in again —
    // StoreFlowAsync runs after the new authorization. Returns the recovery
    // when the store fails twice in a row: SaveRetry when the refresh
    // rotated the tokens but neither the save nor its retry stored them
    // (the session holds the only copy of the new tokens, and the caller
    // owns it from there), DeleteRetry when the sign-out delete failed and
    // its retry failed too (the session is signed out, and the caller
    // retries SignOutAsync when the store is usable again, then disposes).
    // See the state store guide for the policy of a store that cannot be
    // repaired. Returns null on the paths that finish here, where the
    // session is signed out and disposed. The session is disposed on every
    // exit that does not hand it back: the successful sign-out, an
    // exception while the refresh request is built, and an ordinary auth,
    // transport, or provider failure from the refresh.
    public static async Task<StoredSessionRecovery?> ResumeStoreFlowAsync(
        IAuthenticationStateStore store, ProviderConfig config)
    {
        var restored = await StoredSession.RestoreAsync(store, "account");
        if (restored is null)
        {
            // No entry: nothing is written, and the user signs in again.
            return null;
        }
        var handedBack = false;
        try
        {
            // Refresh saves the rotated state after every success. The request is the
            // refresh request without the "state" member, which the session supplies.
            // A refresh that fails leaves the stored state unchanged.
            var request = Requests.StoredRefresh(config);
            try
            {
                await restored.RefreshAsync(request);
            }
            catch (StoredSessionException error) when (error.Failure == StoredSessionFailure.RefreshedButNotSaved)
            {
                // The refresh succeeded but the store failed to save the new state:
                // the session holds the new tokens, and the stored entry may hold a
                // refresh token the provider has invalidated. error.StoreError names
                // the store failure. Retry the save when the store is usable again;
                // the save does not refresh.
                Trace.TraceWarning("Tokens were refreshed but not saved: {0}", error.StoreError);
                try
                {
                    await restored.SaveAsync();
                }
                catch (StoredSessionException)
                {
                    // The store is still unusable. Hand the session to the caller
                    // instead of disposing it: it holds the only copy of the new
                    // tokens. Not disposing alone would not retain it either,
                    // because the session's SafeHandle finalizer frees it on
                    // garbage collection.
                    handedBack = true;
                    return new StoredSessionRecovery(restored, StoredSessionRecoveryAction.SaveRetry);
                }
            }

            // Local sign-out deletes the entry. It does not contact the provider: to
            // revoke the tokens or end the provider session, read them with
            // GetState() first.
            try
            {
                await restored.SignOutAsync();
            }
            catch (StoredSessionException)
            {
                // The session is signed out, but the delete failed and the stored
                // entry remains. Retry the delete: the session stays signed out,
                // and calling SignOutAsync again finishes the sign-out.
                Trace.TraceWarning("Sign-out could not delete the stored entry; retrying.");
                try
                {
                    await restored.SignOutAsync();
                }
                catch (StoredSessionException)
                {
                    // The store is still unusable. Hand the signed-out session
                    // back instead of disposing it: the entry still holds the
                    // stale tokens, and the caller retries SignOutAsync when the
                    // store is usable again (the retry deletes the entry), then
                    // disposes. Discarding the session would leave the stale
                    // entry with no handle that can delete it through the
                    // session.
                    handedBack = true;
                    return new StoredSessionRecovery(restored, StoredSessionRecoveryAction.DeleteRetry);
                }
            }
            return null;
        }
        finally
        {
            // Dispose on every exit that does not hand the session back:
            // without it, the native session and its callback context wait
            // for the SafeHandle finalizer.
            if (!handedBack) restored.Dispose();
        }
    }
}
```

Tests of the store run the conformance check the library ships:

```csharp
public static class StoreChecks
{
    // Writes made-up values to two keys that start with the prefix, and deletes
    // both entries at the end. Use a prefix that no real entry uses. The checks
    // cannot show that a store persists its entries, protects them, or keeps
    // values out of logs.
    public static Task CheckStoreAsync(IAuthenticationStateStore store) =>
        NativeOidcWindows.CheckStateStoreConformanceAsync(store, "conformance-");
}
```

Use only one session for one key at a time, and create the next session for a
key only when its sign-out has succeeded.

## 5. Refresh and re-save

Refresh sends the stored refresh token and returns a replacement state.
Save it after every success, because the provider may rotate the refresh
token. On error or cancellation, keep the stored state: it is still the
latest one the host has. See the
[shared guide](user-guide.md#save-restore-and-refresh) for what that does and
does not guarantee.

The library never refreshes on its own. A typical host refreshes shortly
before expiry, then uses the new access token:

```csharp
public sealed partial class AuthClient
{
    // Saves the replacement state. On any exception the stored state is
    // unchanged.
    public Task<Tokens> RefreshAsync(TimeSpan timeout, CancellationToken cancellationToken = default) =>
        RunLockedAsync(timeout, cancellationToken, async token =>
        {
            var state = store.Load() ?? throw new InvalidOperationException("Not signed in.");
            var refreshed = await NativeOidcWindows.RefreshAsync(Requests.Refresh(config, state), token)
                .ConfigureAwait(false);
            store.Save(refreshed);
            return Tokens.Read(refreshed);
        });

    // Returns an access token for the resource server, or null when the user
    // needs to sign in (again) or the refresh did not finish in time.
    // Cancelling cancellationToken throws OperationCanceledException.
    public async Task<string?> UsableAccessTokenAsync(CancellationToken cancellationToken = default)
    {
        var tokens = await StoredTokensAsync(cancellationToken).ConfigureAwait(false);
        if (tokens is null)
        {
            return null;  // not signed in
        }
        if (!tokens.NeedsRefresh(Tokens.UnixNow()))
        {
            return tokens.AccessToken;
        }
        try
        {
            var refreshed = await RefreshAsync(TimeSpan.FromSeconds(30), cancellationToken).ConfigureAwait(false);
            return refreshed.AccessToken;
        }
        catch (OperationCanceledException) when (!cancellationToken.IsCancellationRequested)
        {
            return null;  // the timeout; the stored state is unchanged
        }
        catch (InvalidOperationException error)
        {
            // Rejected (for example invalid_grant), network, or configuration.
            // The stored state is unchanged; retry later or sign in again.
            // Provider descriptions are untrusted text. Never log tokens.
            Trace.TraceWarning("Refresh failed: {0}", error.Message);
            return null;
        }
    }
}
```

A refresh response without a new refresh token, scope, or ID Token keeps the
previous value in the returned state, so always save the returned state as a
whole.

## 6. End-session, revocation, and local sign-out

These are three separate actions, as the
[shared guide](user-guide.md#logout-revocation-and-local-deletion) explains.

### Provider end-session (RP-Initiated Logout)

`NativeOidcWindows.EndSessionAsync` opens the provider's logout page in the
system browser. Read the ID Token for `id_token_hint` before deleting the
state:

```csharp
public sealed partial class AuthClient
{
    // Does not touch the stored state.
    public Task<string> EndProviderSessionAsync(TimeSpan timeout, CancellationToken cancellationToken = default) =>
        RunLockedAsync(timeout, cancellationToken, EndSessionLockedAsync);

    // Called with the state lock held.
    private Task<string> EndSessionLockedAsync(CancellationToken token)
    {
        var state = store.Load();
        var idTokenHint = state is null ? null : Tokens.Read(state).IdToken;
        return NativeOidcWindows.EndSessionAsync(Requests.EndSession(config, idTokenHint), token);
    }
}
```

- Without `PostLogoutRedirectUri`, success means only that the browser was
  opened, with an empty string. It does not confirm the provider's logout.
- With a `PostLogoutRedirectUri` registered at the provider, the call waits
  on the loopback listener and validates the returned `state`. The success
  value is JSON with `state` and `additional_parameters`. Like
  authorization, the wait has no timeout of its own.
- End-session does not touch the stored state.

### Token revocation and local deletion

`NativeOidcWindows.RevokeAsync` asks the provider to invalidate one token.
Sign-out revokes the refresh token (or the access token when there is none),
then deletes the stored state **whatever the revocation result**: local
sign-out must not depend on the provider:

```csharp
public sealed partial class AuthClient
{
    // Returns the revocation failure, or null. The user is signed out
    // locally either way.
    public Task<Exception?> SignOutAsync(TimeSpan timeout, CancellationToken cancellationToken = default) =>
        RunLockedAsync(timeout, cancellationToken, SignOutLockedAsync);

    // Called with the state lock held.
    private async Task<Exception?> SignOutLockedAsync(CancellationToken token)
    {
        Exception? revocationError = null;
        try
        {
            if (store.Load() is { } state)
            {
                var tokens = Tokens.Read(state);
                var request = tokens.RefreshToken is { } refreshToken
                    ? Requests.Revocation(config, refreshToken, "refresh_token")
                    : Requests.Revocation(config, tokens.AccessToken, "access_token");
                await NativeOidcWindows.RevokeAsync(request, token).ConfigureAwait(false);
            }
        }
        catch (Exception error)
        {
            // Provider, network, timeout, or an unreadable state.
            revocationError = error;
        }
        store.Remove();
        return revocationError;
    }
}
```

A successful revocation has no value. HTTP 200 counts as success even for an
already-invalid token. With explicit configuration, revocation needs
`RevocationEndpoint`; with discovery, the provider must advertise one.
Without it, the call throws and sign-out still deletes the state. A host
that also wants the access token revoked makes a second call.

For a full logout, end the provider session first (it needs the ID Token),
then sign out locally. End-session can fail: the configuration may have no
end-session endpoint, the browser may not open, or the user may close it
until the timeout or a Cancel button stops the wait. Local sign-out must
still run, with its own timeout and without the cancelled token. Both steps
also run under one hold of the state lock. Otherwise a sign-in started
while the logout page is open could save a new session, and sign-out would
then revoke and delete that session instead of the one whose ID Token went
to the provider:

```csharp
// The failures of a full logout; null when that step succeeded.
public sealed record LogoutResult(Exception? EndSessionError, Exception? RevocationError);

public sealed partial class AuthClient
{
    // Ends the provider session, then signs out locally whatever the
    // end-session result. cancellationToken stops only the end-session; the
    // logout itself always runs, so it waits for the lock without a token.
    public async Task<LogoutResult> LogOutAsync(
        TimeSpan endSessionTimeout, CancellationToken cancellationToken = default)
    {
        await stateLock.WaitAsync().ConfigureAwait(false);
        try
        {
            Exception? endSessionError = null;
            try
            {
                await WithTimeoutAsync(endSessionTimeout, cancellationToken, EndSessionLockedAsync)
                    .ConfigureAwait(false);
            }
            catch (Exception error)
            {
                endSessionError = error;
            }
            var revocationError = await WithTimeoutAsync(
                TimeSpan.FromSeconds(30), CancellationToken.None, SignOutLockedAsync).ConfigureAwait(false);
            return new LogoutResult(endSessionError, revocationError);
        }
        finally
        {
            stateLock.Release();
        }
    }
}
```

Because `AuthClient` holds its state lock for each whole operation, a
refresh that started earlier finishes before sign-out deletes the state, and
cannot write it back afterwards. An operation queued behind the logout runs
after the state is deleted.

## 7. Dynamic registration and additional parameters

The Windows ABI and the .NET wrapper have **no dynamic client
registration**. Register the client with the provider beforehand, or
register it with another component and put the resulting client ID in
`ProviderConfig`. The shared core's registration API is not exposed through
the C ABI.

Additional parameters are exposed:

- `ProviderConfig.AdditionalParameters` goes into the authorization request
  (for example `prompt` or `login_hint`). Reserved names (`client_id`,
  `redirect_uri`, `response_type`, `scope`, `state`, `nonce`,
  `code_challenge`, `code_challenge_method`, `max_age`) are rejected. Set
  `max_age_seconds` in the authorize request JSON instead.
- `ProviderConfig.AdditionalTokenParameters` goes into the code exchange.
  Reserved token-request names, such as `client_secret`, `code`,
  `code_verifier`, and `grant_type`, are rejected.
- Refresh accepts its own `additional_parameters` array (not used by these
  examples).

Names must be unique in each array. A rejected parameter throws
`InvalidOperationException` before the browser opens.

## 8. Cancellation, errors, and lifecycle

### Cancellation and timeouts

- Every wrapper method registers its `CancellationToken` on a native
  cancellation handle of its own before the native call starts. A token
  that is already cancelled therefore cancels the call before it does any
  work: a sign-in throws `OperationCanceledException` without opening the
  browser.
- Cancellation makes the native call return as soon as the current step
  notices it. It cannot undo a request the provider already processed, and
  it cannot close the browser.
- The host owns the timeouts for waiting on the user. Authorization and
  end-session with a post-logout redirect wait for the browser indefinitely.
  Choose a timeout that leaves time to sign in (the examples use five
  minutes). Use a linked `CancellationTokenSource` with `CancelAfter`, as
  `AuthClient` does, so that the timeout and the user's cancellation stop
  the same call.
- HTTP requests run through the library's built-in transport, which bounds
  each request with a 60-second overall deadline, from dispatch through
  reading the complete response body. A response that does not complete in
  time fails with the transport failure `InvalidOperationException`, like
  any HTTP or network failure, and the request is not retried. A
  `CancellationToken` that fires before the deadline still throws
  `OperationCanceledException`.
- The task completes only after the native call has returned, so awaiting
  it is enough before exiting. Do not abandon a running task at shutdown;
  cancel it and await it.

### Errors

The exception type is the only structured error information. The `Message`
of an `InvalidOperationException` from the wrapper is diagnostic text for
logs and support; do not parse it or show provider descriptions as trusted
text. The [shared guide](user-guide.md#cancellation-timeouts-and-errors)
maps the failure categories.

| Exception | Typical causes | Host action |
| --- | --- | --- |
| None | — | Save the returned state (authorize, refresh); continue |
| `OperationCanceledException` | Host timeout, Cancel button, shutdown | Keep the stored state; offer to try again |
| `InvalidOperationException` | Invalid request or configuration, invalid redirect, rejected parameter, browser could not be opened, listener failure | A bug or a deployment problem: fix it rather than retrying |
| `InvalidOperationException` | Provider rejection (`invalid_grant` on refresh), HTTP or network failure, invalid response or ID Token | Keep the stored state; retry later with backoff, or sign in again |
| `ArgumentNullException` | A `null` request | A bug in the host |
| `DllNotFoundException`, `BadImageFormatException`, `EntryPointNotFoundException` | `native_oidc.dll` missing, a non-x64 process, or a DLL from another version | A deployment problem |

The wrapper does not tell the two kinds of `InvalidOperationException`
apart. A configuration error usually appears on the first call after a
deployment, while the second kind can appear at any time. Retry with a
limit, and ask the user to sign in again when refresh keeps failing. The
examples' own code adds more exceptions: `CryptographicException` from
DPAPI, `IOException` and `UnauthorizedAccessException` from file
operations, and `JsonException`, `KeyNotFoundException`, or
`InvalidOperationException` from reading an invalid state.

### Logging

The library writes no logs. Do not log request JSON or returned state as a
whole: the refresh request and the authorization and refresh results carry
the state JSON with its tokens, the revocation request carries the token to
revoke, and the end-session request carries the ID Token hint. The
compiler-generated `ToString()` of a C# record prints every property. The
`Tokens` record in [Tokens and expiry](#tokens-and-expiry) overrides it to
leave the tokens out; give any other record that holds a token the same
override. Log the operation and the exception type instead. The `Message`
of an `InvalidOperationException` from the wrapper is the native error text:
it can carry the provider's OAuth error code and system or transport text,
so log it as untrusted text, escaped and length-limited. See
[Logging](user-guide.md#logging) for every surface.

### Process and lifecycle constraints

- The DLL is loaded on the first call and stays loaded for the life of the
  process.
- Operations are independent: each binds its own loopback port and runtime.
  Still serialize the operations that change one state, as `AuthClient`
  does.
- The adapter cannot detect that the user closed the browser; only the host
  timeout or cancellation ends the wait.

### Minimal application

This `Program.cs` completes the project from [section 1](#project-file).
`AuthClient.cs` holds the `csharp` blocks above, in order. A console
application may await on its main thread; a GUI uses `SignInCommand` from
its UI thread:

```csharp Program.cs
using System;
using System.IO;
using MyApp;

// Usage: MyApp [--sign-in]
// --sign-in starts a new sign-in even when a state is stored, for example
// after the provider rejected its refresh token.
var forceSignIn = args.Length > 0 && args[0] == "--sign-in";
// The per-user state file, under %LOCALAPPDATA%.
var stateFile = Path.Combine(
    Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
    "MyApp",
    "native-oidc-state.bin");

using var client = new AuthClient(Configurations.Discovered(), new ProtectedStateStore(stateFile));
try
{
    if (forceSignIn || await client.StoredTokensAsync() is null)
    {
        Console.WriteLine("Opening the browser to sign in...");
        await client.SignInAsync(TimeSpan.FromMinutes(5));
    }
    if (await client.UsableAccessTokenAsync() is null)
    {
        // The stored state is kept, so a transient failure can succeed on
        // the next launch; a rejected refresh token needs a new sign-in.
        Console.Error.WriteLine("No usable access token. Try again later, or run with --sign-in to sign in again.");
        return 1;
    }
    Console.WriteLine("Signed in. Call the resource server with the access token.");
    return 0;
}
catch (OperationCanceledException)
{
    // A failed sign-in keeps any previously stored state.
    Console.Error.WriteLine("Sign-in did not complete in time.");
}
catch (InvalidOperationException error)
{
    Console.Error.WriteLine($"Sign-in did not complete: {error.Message}");
}
return 1;
```

## 9. Verification, coverage, and known limits

### What the examples are checked against

The .NET guide fixture in
[`native/consumer-smoke/windows/dotnet-guide`](../native/consumer-smoke/windows/dotnet-guide)
extracts every `csharp` block of this guide, in order, into `GuideClient.cs`
before each build, and compiles it with
[`GuideExamples.cs`](../native/consumer-smoke/windows/dotnet-guide/examples/GuideExamples.cs)
and the package's wrapper source, using the package items from
[section 1](#project-file). It also builds the
[minimal application](#minimal-application) from the `csharp Program.cs`
block and the same code; that program is built but not run, because it
opens a browser. Both projects build with warnings treated as errors. The
examples run against a fresh local mock provider in its `dotnet-guide` mode
([`mock-provider`](../native/consumer-smoke/windows/mock-provider/Program.cs)),
which checks every request it receives and their order, and fails when one
is missing. Its last step is one more refresh that never answers, which
holds the client's lock for the queued-logout check:

- DPAPI save, load, and removal. The stored file contains neither token in
  plain text and cannot be decrypted without the application's entropy. A
  failed replace leaves no temporary file. Removal also deletes a temporary
  file left by an interrupted save, and still deletes the state when that
  temporary file cannot be deleted.
- `UsableAccessTokenAsync` refreshes an expired state, the provider rotates
  the refresh token, and the replacement state is saved.
- A refresh rejected with `invalid_grant`, a refresh cancelled by the host
  timeout, and a refresh cancelled through a `CancellationToken` from
  another thread each throw the expected exception and leave the stored
  state unchanged.
- `SignOutAsync` revokes the refresh token and deletes the state, and still
  deletes it when revocation fails with HTTP 503.
- `LogOutAsync` still deletes the state when end-session fails (no
  end-session endpoint) or its token was cancelled, and reports both
  failures. A refresh queued behind the logout starts only after the state
  is deleted, so it sends no request.
- Errors that need no browser: a single explicit endpoint, a non-loopback
  redirect, a reserved additional parameter, end-session without its
  endpoint, refresh without a stored state, and a `null` request. Sign-in
  through `SignInCommand` also takes this path.
- A sign-in, and a direct `AuthorizeAsync` call with a valid request, whose
  token was cancelled before the call throw `OperationCanceledException`
  without opening the browser.
- The refresh request passes the stored state's numbers through unchanged,
  and `Tokens.ToString` does not print the tokens.

The store-backed examples of [section 4](#store-backed-state-optional) are
compiled with the guide like every other `csharp` block; the guide runner
does not execute them. The stored-session lifecycle against the DPAPI example
store (`DpapiStateStore`, shared with the NuGet consumer) is executed by the
Windows release consumer fixture; see the
[store reference](windows-api.md#host-supplied-state-store).

Run it with the other Windows consumers on a Windows host with Visual
Studio (C++ and CMake) and the .NET SDK:

```powershell
# A downloaded release ZIP (verify its checksum first, see section 1)
scripts/check-windows-release-consumer.ps1 -Package native-oidc-windows-0.12.0.zip
```

CI runs the same script on every change to the Windows adapter, its
fixtures, or this guide (`windows_core` on Windows Server, `windows_client`
on a Windows 11 client runner with x64 emulation), against a package built
from the branch. The `Published release consumer validation` workflow
checks out the release tag's own scripts. From v0.9.0, the tag includes
these guide examples, so the workflow runs them against the published
package; for v0.8.0 it ran only the consumers that existed at that tag.

Evidence for this guide (commit `526bcb3`, before v0.9.0; the published
v0.9.0 results are recorded in the release tracking issue
[#241](https://github.com/ProjectFlora/NativeOIDC/issues/241), the
v0.10.0 results in
[#273](https://github.com/ProjectFlora/NativeOIDC/issues/273), the
v0.11.0 results in
[#380](https://github.com/ProjectFlora/NativeOIDC/issues/380), and the
v0.12.0 results will be recorded in
[#389](https://github.com/ProjectFlora/NativeOIDC/issues/389)):

- Executed in CI: CI built a package from the branch and compiled all 13
  `csharp` blocks. It ran the 51 checks against that package, and all of
  them passed, with the provider serving all seven steps. It also built the
  minimal application. This held both on Windows Server
  ([`windows_core`](https://github.com/ProjectFlora/NativeOIDC/actions/runs/45537672696/job/138948247667))
  and on a Windows 11 client with x64 emulation
  ([`windows_client`](https://github.com/ProjectFlora/NativeOIDC/actions/runs/45537672696/job/138949404569)).
  The Windows header, ABI, wrapper, and request/response JSON are unchanged
  between v0.8.0 and that commit. The Rust sources behind the DLL differ
  only by the refactoring of shared validation in #157.
- Executed locally against the published v0.8.0 package, at commit
  `6feb065`: the ZIP's SHA-256 matched `SHA256SUMS`. Both projects were
  built with .NET SDK 11.0.100 against the package's `NativeOidcWindows.cs`,
  with warnings as errors. The 49 checks of that commit passed against the
  package's `native_oidc.dll` and the provider's `dotnet-guide` mode. The
  examples were built for .NET 8, but this run used the .NET 11 runtime,
  because that machine has no .NET 8 runtime (`DOTNET_ROLL_FORWARD=Major`).
- **Not run locally:** the four queued-logout checks as reworked in
  `526bcb3`. By then the local machine's Smart App Control blocked the
  freshly built assemblies, so these checks ran only in CI.

### Coverage by operation

| Operation | Section | Availability | Checked by |
| --- | --- | --- | --- |
| Install, build, run (x64) | [1](#1-versions-installation-and-build) | Available | Fixture build and run |
| Discovery / explicit / OIDC configuration | [2](#provider-configuration) | Available in operation JSON; no standalone discovery or inspection | Explicit: fixture; discovery: compile only |
| Authorization (browser, loopback, exchange) | [3](#authorization) | Available | Compile, early errors, and cancellation only; browser flow by the manual [real-browser verification](real-browser-verification.md), which runs through this wrapper |
| Tokens and expiry | [3](#tokens-and-expiry) | Host reads state JSON | Fixture |
| Secure persistence and restoration | [4](#4-secure-persistence-and-restoration) | Host (DPAPI example) | Fixture |
| Refresh and re-save | [5](#5-refresh-and-re-save) | Available | Fixture: success, rejection, cancellation |
| End-session | [6](#provider-end-session-rp-initiated-logout) | Available | Compile, early error, and local sign-out after its failure; browser flow by Windows unit tests with a simulated browser |
| Revocation and local deletion | [6](#token-revocation-and-local-deletion) | Revocation available; deletion is host | Fixture: success and failure |
| Dynamic registration | [7](#7-dynamic-registration-and-additional-parameters) | Not exposed | — |
| Additional parameters | [7](#7-dynamic-registration-and-additional-parameters) | Available | Fixture: rejection |
| Cancellation and timeouts | [8](#cancellation-and-timeouts) | Available; timeouts are host | Fixture |
| Structured errors | [8](#errors) | Not exposed (exception type and text only) | Fixture: exception branches |

### Known limits

- The browser steps of authorization and end-session are not run by the
  fixture; CI has no interactive browser. Real-provider interoperability is
  outside these checks; see
  [interoperability status](live-idp-interoperability.md).
- CI builds and runs the examples on .NET 8 only. The fixture does not
  build the wrapper for other .NET Standard 2.1 hosts.
- The DPAPI example protects against other users and offline copies only.
- Only x64 is distributed.
