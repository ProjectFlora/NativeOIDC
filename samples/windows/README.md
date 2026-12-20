# Windows (C++ and .NET) samples: authorization with the system browser

Two standalone minimal console apps you can build and run on Windows. Each
integrates the published NativeOIDC Windows SDK and runs the complete
authorization code + PKCE flow with the system browser and a loopback
callback, against either:

- the repository's **local mock provider**
  ([`scripts/real_browser_mock_provider.py`](../../scripts/real_browser_mock_provider.py),
  turnkey, no account needed), or
- **your own OIDC provider**, configured with command-line arguments.

`cpp/` is the C++ app (MSVC + CMake): it uses the package's C header, import
library, and DLL. `dotnet/` is the C# app: it compiles the package's .NET
wrapper source into the app and loads the DLL through P/Invoke. The library
API they exercise is documented in the
[Windows C++ user guide](../../docs/windows-cpp-guide.md) and the
[Windows .NET user guide](../../docs/windows-dotnet-guide.md). This README
covers the samples themselves: registration, build, launch, cancellation,
and errors.

## What they demonstrate

- Provider configuration: discovery from the issuer (`--issuer`), or explicit
  endpoints (`--authorize-endpoint` + `--token-endpoint`). The explicit
  endpoints are how the loopback mock provider is used: it serves no discovery
  document.
- The authorize operation (`native_oidc_windows_authorize` in C++,
  `NativeOidcWindows.AuthorizeAsync` in C#): the system browser launch, the
  loopback callback validation, and the code exchange all happen inside the
  SDK. The adapter binds the loopback listener on `127.0.0.1` with an
  OS-chosen port and puts that port in the redirect URI it sends.
- Explicit cancellation with Ctrl+C and the host timeout
  (`--timeout-seconds`).
- The ABI's three statuses (success, error, cancelled) mapped to console
  guidance.

It is a developer tool, not a reference for a production app: it does not
persist tokens or authentication state, it never prints the token values
themselves, and it keeps configuration in command-line arguments. See the
guides' sections on secure persistence, refresh, and end-session for the
production patterns.

## Requirements

- Windows x64. The apps build for x64 against the x64 package; on Windows on
  Arm they run as x64 processes under emulation. The native ARM64 package
  (`native-oidc-windows-arm64-<version>.zip`, from v1.1.0) is not wired into
  the samples.
- C++ app: MSVC with a Windows 10/11 SDK (the app uses the C++/WinRT JSON
  parser from the SDK) and CMake 3.20 or later. .NET app: the .NET SDK; the
  app targets .NET 8 and the wrapper targets .NET Standard 2.1.
- The published `native-oidc-windows` ZIP (v1.1.0) and `SHA256SUMS` from the
  [v1.1.0 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v1.1.0).
- A desktop session where a browser window can open, with the default browser
  past its first-run setup.
- For "your own provider" mode: a **public client** registration at that
  provider (below).

## Register a public client

The samples are public clients: they have **no client secret**, and none must
be added to these projects or committed anywhere. Register them at your
provider as a native/public client (OAuth 2.0 public client, PKCE required):

- Redirect URI: the portless loopback template the app uses — by default
  `http://127.0.0.1/oauth/callback` (`--redirect-uri`). The adapter
  substitutes a free port per operation, so register the portless URI, as
  [RFC 8252 section 7.3](https://www.rfc-editor.org/rfc/rfc8252#section-7.3)
  describes. `localhost`, `[::1]`, a fixed port, HTTPS, and custom schemes
  are rejected by the SDK.
- Scopes: the app sends whatever its `--scopes` setting holds (default
  `openid profile` for your provider).
- No authentication method (no secret, no private_key_jwt): PKCE alone
  authenticates the request.

## Build and launch

### Get the package (both apps)

Download and verify the ZIP from the download directory, then extract it into
the app's `third_party` directory (the ZIP has no top-level directory, so the
extracted directory is the package root):

```powershell
$asset = 'native-oidc-windows-1.1.0.zip'
$expected = ((Select-String SHA256SUMS -Pattern "  $([regex]::Escape($asset))$").Line -split '\s+')[0]
$actual = (Get-FileHash $asset -Algorithm SHA256).Hash.ToLowerInvariant()
if ($actual -ne $expected) { throw 'SHA-256 mismatch' }
Expand-Archive $asset -DestinationPath third_party/native-oidc-windows-1.1.0
```

Run this from `samples/windows/cpp` or `samples/windows/dotnet`. To build
against another extracted package, point the CMake cache variable
(`-DNATIVE_OIDC_PACKAGE=<directory>`) or the MSBuild property
(`-p:NativeOidcPackage=<directory>`) at it.

### C++ app

```powershell
cd samples/windows/cpp
cmake -S . -B build -A x64
cmake --build build --config Release
.\build\Release\native_oidc_sample.exe --help
```

### .NET app

```powershell
cd samples/windows/dotnet
dotnet build --configuration Release
dotnet run --configuration Release -- --help
```

Both apps print the same usage; every option below works the same in each.

| Option | Meaning |
| --- | --- |
| `--client-id <id>` | Required. The provider's client ID for this public client |
| `--issuer <url>` | Discover the provider's endpoints from its issuer |
| `--authorize-endpoint <url>` + `--token-endpoint <url>` | Explicit endpoints; both required together |
| `--redirect-uri <uri>` | Default: `http://127.0.0.1/oauth/callback` |
| `--scopes <list>` | Comma- or space-separated; default: `openid profile` |
| `--timeout-seconds <n>` | Default: 300; 0 waits without a timeout |

## Try the flow

### Built-in local mock provider (turnkey)

The mock provider is an HTTP server on this machine's loopback interface
(`127.0.0.1`, an OS-chosen port). It serves one authorization code flow for
a loopback redirect without user interaction: it validates the authorize
request, redirects the browser to the loopback callback with a code and the
request's state, validates the code exchange, and returns a token response.

1. Start it from the repository root (Python 3, standard library only):

   ```powershell
   python scripts/real_browser_mock_provider.py --result-file mock-result.json --timeout 300
   ```

   It prints its base URL (`http://127.0.0.1:<port>`) on the first standard
   output line, then serves exactly one flow and exits.

2. Run either app against it, with the client ID and scope the mock pins
   (`real-browser-check` and `profile`) and the mock's endpoints:

   ```powershell
   # C++ app
   .\build\Release\native_oidc_sample.exe --client-id real-browser-check --scopes profile `
       --authorize-endpoint http://127.0.0.1:<port>/authorize `
       --token-endpoint http://127.0.0.1:<port>/token

   # .NET app
   dotnet run --configuration Release -- --client-id real-browser-check --scopes profile `
       --authorize-endpoint http://127.0.0.1:<port>/authorize `
       --token-endpoint http://127.0.0.1:<port>/token
   ```

3. The browser opens, the mock redirects to the loopback callback, the SDK
   validates the callback and exchanges the code, and the app prints the token
   response's shape (`token_type`, `expires_in`, `scope`, and which token
   fields are present; the token values themselves are never printed). The
   mock uses the `profile` scope and returns no ID Token: the SDK validates ID
   Tokens against an HTTPS issuer's JWKS, which a loopback provider cannot be,
   so the mock flow uses a non-OIDC scope (the same reason the
   [Android sample](../android/README.md) pins its scope).

The mock serves no discovery document, which is why mock mode uses explicit
endpoints; your own provider uses `--issuer`.

### Your own provider

1. Register the public client (above), then run with `--issuer` (for example
   `https://issuer.example.com/`), the client ID from your registration, and
   the registered redirect URI.
2. The app discovers the provider's endpoints from the issuer's
   `.well-known/openid-configuration`, opens the authorization URL in the
   default system browser, and exchanges the code the provider sends back to
   the loopback listener.

## Cancellation

- **Ctrl+C** cancels the wait for the callback; the app reports the
  cancellation.
- **`--timeout-seconds`** (default 300): when it elapses, the app cancels the
  wait and reports.
- The authorize call waits for the browser callback **without a timeout of its
  own**, so the host always applies one. Cancellation stops the wait but
  cannot close the browser window; the tab stays open.
- The wait lives in the app process: if the process dies while the browser is
  open, the pending authorization is lost and you start a new one.

## Errors

The Windows ABI has three statuses: success, error, and cancelled. Errors
flatten configuration, validation, provider, HTTP, transport and platform
failures into diagnostic text; there is no structured error code beyond the
three statuses, and the text is untrusted — the samples show it as-is but
never act on it. The guides' sections on cancellation, errors, and lifecycle
describe the categories and the process constraints.

## Verified environment

Both apps were verified with NativeOIDC 1.1.0 (the published
`native-oidc-windows-1.1.0.zip`, checked against `SHA256SUMS`), built in
Release on Windows x64 build 26300 with MSVC 19.52, Windows SDK 10.0.26100.0,
and the .NET 8.0.34 runtime. The sources needed no change from v0.11.0
through v1.1.0. The
C++ app uses the result API names introduced in v0.10.0 and built without
compiler warnings, and the .NET app built with no warnings. Each app ran
against a fresh instance of the local mock provider: Chrome 159 opened the
authorization endpoint, the app received the loopback callback and exchanged
the code, and both apps printed `Signed in.` and exited with 0.

## Security notes

- No client secret belongs in these apps or in your provider registration for
  them: public clients authenticate with PKCE alone.
- The samples never print the token values and keep no state; the command
  line holds only the provider settings (issuer or endpoints, client ID,
  redirect URI, scopes), never tokens.
- The mock provider binds `127.0.0.1` only, serves no real credentials, and
  issues one reusable authorization code; it exists to exercise the flow, not
  to approximate a real provider's security.
- Provider error descriptions are untrusted diagnostic text.