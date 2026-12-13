# macOS (Swift) sample: authorization with the system browser

A standalone Swift Package Manager app you can open in Xcode. It integrates the
published NativeOIDC SDK through SPM and runs the complete authorization code +
PKCE flow with the default browser and an IPv4 loopback callback, against
either:

- the repository's **local mock provider**
  ([`scripts/real_browser_mock_provider.py`](../../scripts/real_browser_mock_provider.py),
  turnkey, no account needed), or
- **your own OIDC provider**, configured in the app's UI.

The library API it demonstrates is documented in the
[Swift user guide](../../docs/swift-guide.md). This README covers the sample
itself: registration, build, launch, cancellation, and errors.

## What it demonstrates

- Provider configuration: discovery from the issuer ("My own provider" mode),
  or explicit endpoints ("Local mock provider" mode). The mock serves no
  discovery document, which is why mock mode uses explicit endpoints.
- The authorize operation
  (`MacOSAuthorizationAdapter.authorize`): the default-browser launch (via
  `NSWorkspace`), the loopback callback validation, and the code exchange all
  happen inside the SDK. The adapter binds the loopback listener on `127.0.0.1`
  with an OS-chosen port and puts that port in the redirect URI it sends.
- Explicit cancellation with the Cancel button and the host timeout (the
  authorize call waits for the callback without a timeout of its own, so the
  host always applies one).
- The SDK's `FfiError` cases and the adapter's `MacOSAuthorizationAdapterError`
  mapped to on-screen guidance.

It is a developer tool, not a reference for a production app: it does not
persist tokens or authentication state, and it never prints the token values
themselves. It keeps configuration in the standard user defaults. See the
guide's sections on secure persistence, refresh, and end-session for the
production patterns.

## Requirements

- macOS 15 or later and a Swift 6.0+ toolchain (Xcode 16+).
- The published NativeOIDC Swift package: the sample's manifest pins the
  released 0.12 line with `.upToNextMinor(from: "0.12.0")`.
- A desktop session where a browser window can open, with the default browser
  past its first-run setup.
- For "My own provider" mode: a **public client** registration at that
  provider (below).

## Register a public client

The sample is a public client: it has **no client secret**, and none must be
added to this project or committed anywhere. Register it at your provider as a
native/public client (OAuth 2.0 public client, PKCE required):

- Redirect URI: the portless loopback template the app uses — by default
  `http://127.0.0.1/oauth/callback` (the app's "Redirect URI" setting). The
  adapter substitutes a free port per operation, so register the portless URI,
  as [RFC 8252 section 7.3](https://www.rfc-editor.org/rfc/rfc8252#section-7.3)
  describes. `localhost`, `[::1]`, a fixed port, HTTPS, and custom schemes are
  rejected by the adapter.
- Scopes: the app sends whatever its "Scopes" setting holds (default
  `openid profile` for your provider; the mock mode pins `profile`).
- No authentication method (no secret, no private_key_jwt): PKCE alone
  authenticates the request.

## Build and launch

Open `samples/macos/Package.swift` in Xcode (File > Open...), pick a scheme and
press Run; or build from the command line:

```sh
cd samples/macos
swift build
swift run NativeOidcSample
```

The SDK dependency resolves from the published package
(`https://github.com/ProjectFlora/NativeOIDC`, 0.12.x by default). For SDK
development against a local checkout, edit `samples/macos/Package.swift` and
replace the URL dependency with a path dependency:

```swift
.package(path: "../..")
```

A plain path dependency on a repository checkout is **not** a working setup by
itself: the checkout's root manifest pins the Swift binary target to the
v0.7.0 release archive, so the checkout's newer generated Swift bindings do not
match that older binary and the build fails. The path dependency works only
when the checkout also carries a matching XCFramework — for example, a local
release build of the same version as the checkout's sources, wired into the
checkout's manifest. Until such a setup is reproducible, build the sample
against the published package (the default); the path dependency above is
documented for SDK developers who maintain that setup themselves.

## Try the flow

### Built-in local mock provider (turnkey)

The mock provider is an HTTP server on this machine's loopback interface
(`127.0.0.1`, an OS-chosen port). It serves one authorization code flow for a
loopback redirect without user interaction: it validates the authorize request,
redirects the browser to the loopback callback with a code and the request's
state, validates the code exchange, and returns a token response.

1. Start it from the repository root (Python 3, standard library only):

   ```sh
   python3 scripts/real_browser_mock_provider.py --result-file mock-result.json --timeout 300
   ```

   It prints its base URL (`http://127.0.0.1:<port>`) on the first standard
   output line, then serves exactly one flow and exits.

2. In the app, keep "Local mock provider" selected, paste the mock's base URL,
   and set the client ID to `real-browser-check` — the client ID and scope the
   mock pins (`real-browser-check` and `profile`). The mock mode pins the
   `profile` scope for you.

3. Tap **Sign in**. The default browser opens, the mock redirects to the
   loopback callback, the SDK validates the callback and exchanges the code,
   and the result shows the token response's shape (`token_type`, `expires_in`,
   `scope`, and which token fields are present; the token values themselves are
   never printed). The mock returns no ID Token: the SDK validates ID Tokens
   against an HTTPS issuer's JWKS, which a loopback provider cannot be, so the
   mock flow uses a non-OIDC scope (the same reason the
   [Android sample](../android/README.md) pins its scope).

The mock serves no discovery document, which is why mock mode uses explicit
endpoints; your own provider uses discovery from the issuer.

### Your own provider

1. Register the public client (above), then select "My own provider" and fill
   in the issuer (for example `https://issuer.example.com/`), the client ID
   from your registration, the redirect URI, and the scopes.
2. Tap **Sign in**. The app discovers the provider's endpoints from the
   issuer's `.well-known/openid-configuration`, opens the authorization URL in
   the default browser, and exchanges the code the provider sends back to the
   loopback listener.

## Cancellation

- **Cancel button**: stops the callback wait, any in-flight discovery, and the
  surrounding task; the app reports a cancellation (`FfiError.Cancelled` in the
  core). It cannot close the browser window; the tab stays open.
- **Timeout** (default 300 seconds; 0 waits without a timeout): when it
  elapses, the app cancels the wait and reports.
- macOS has no browser close notification: a closed browser window leaves the
  loopback wait running, so the app ends it with Cancel or the timeout (the
  platform behavior the [Swift guide](../../docs/swift-guide.md#cancellation-and-errors)
  documents).
- The wait lives in the app process: if the process dies while the browser is
  open, the pending authorization is lost and you start a new one.

## Errors

The core throws the `FfiError` cases (`InvalidInput`, `InvalidResponse`,
`AuthorizationServer(code, description)`, `HttpStatus`, `TransportFailure`,
`Cancelled`, `Clock`, `Randomness`, `Internal`); the adapter adds
`MacOSAuthorizationAdapterError` (session already running, browser could not be
opened, invalid authorization URL, invalid loopback redirect, malformed
loopback request). The sample maps them to on-screen hints. The guide's error
table ([Swift user guide, "Cancellation and errors"](../../docs/swift-guide.md#cancellation-and-errors))
explains every case. `InvalidInput` was named `InvalidRequest` before v0.10.0
([naming audit](../../docs/naming-audit.md), #291). Provider error descriptions are untrusted diagnostic text: the sample shows
them as-is but never acts on them.

## Verified environment

NativeOIDC 0.12.0 has not been run in this sample yet: the version pin was
updated for v0.12.0, which changes no API, without a macOS build. 0.11.0,
whose API changes need no source change here, was not run either, nor was
0.10.0 (its pin and the sources were updated
for the `InvalidInput` rename and the removed `Transport` case without a
build). The last recorded run, with NativeOIDC 0.9.0, follows.

The sample was verified with NativeOIDC 0.9.0 (the published package) on
macOS 27.2.1 (Apple silicon) with Swift 6.4.2: `swift build` completed and the
app launched and showed its window. The browser flow was verified at the SDK
level with the [real system-browser check](../../docs/real-browser-verification.md),
which runs the same `MacOSAuthorizationAdapter` path as the sample: Chrome
158, the default browser, opened the authorization endpoint of the local mock
provider, and the SDK validated the loopback callback and exchanged the code.
The run inside the app (the token summary, Cancel, and a second sign-in) has
not been recorded yet.

## Security notes

- No client secret belongs in this app or in your provider registration for
  it: public clients authenticate with PKCE alone.
- The sample never prints the token values and keeps no state; the user defaults
  hold only the provider settings (mode, mock base URL or issuer, client ID,
  redirect URI, scopes, timeout), never tokens.
- The mock provider binds `127.0.0.1` only, serves no real credentials, and
  issues one reusable authorization code; it exists to exercise the flow, not
  to approximate a real provider's security.
- Provider error descriptions are untrusted diagnostic text.