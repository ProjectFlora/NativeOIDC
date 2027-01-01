# iOS/iPadOS (Swift) sample: authorization with ASWebAuthenticationSession

A SwiftUI Xcode project for iPhone and iPad. It adds the published NativeOIDC
SDK through Swift Package Manager and runs the complete authorization code +
PKCE flow. The authorization page opens in an `ASWebAuthenticationSession`
sheet, and the callback comes back through a custom URL scheme. The sample
works with either of these:

- the repository's **local mock provider**
  ([`scripts/ios-mock-oauth-provider.py`](../../scripts/ios-mock-oauth-provider.py),
  the mock that the CI iOS flow check uses; no account is needed, and it runs
  in the iOS simulator only), or
- **your own OIDC provider**, configured in the app's UI (simulator or device).

The [Swift user guide](../../docs/swift-guide.md) documents the library API
that the sample uses. This README covers the sample itself: registration,
build, launch, cancellation, and errors.

## What it demonstrates

- Provider configuration: discovery from the issuer in "My own provider" mode,
  or explicit endpoints in "Local mock" mode. Mock mode uses explicit endpoints
  because the mock serves no discovery document.
- The authorize operation (`IOSAuthorizationAdapter.authorize`). Inside the
  SDK, it opens the `ASWebAuthenticationSession` sheet, receives and validates
  the callback, and exchanges the code.
- The **Private browser session** toggle, which sets
  `prefersEphemeralWebBrowserSession`. It is on by default, as in the guide's
  example.
- Cancellation in three ways: closing the sheet, the Cancel button, and a host
  timeout.
- The SDK's `FfiError` cases and the adapter's `IOSAuthorizationAdapterError`,
  mapped to on-screen guidance.

The sample is a developer tool, not a reference for a production app. It does
not persist tokens or authentication state, and it never shows token values.
It keeps its configuration in the standard user defaults. For production
patterns, see the guide's sections on secure persistence, refresh, and
end-session.

## Requirements

- Xcode 16 or later, with the iOS 18 SDK or later (the project uses the Xcode
  16 project format). The app targets iOS/iPadOS 18 or later.
- The published NativeOIDC Swift package. The project pins the released 1.2
  line ("Up to Next Minor Version" from `1.2.0`).
- For the simulator: an Apple silicon Mac. The package's simulator slice is
  arm64-only, so the project excludes `x86_64` from simulator builds.
- For a device: an Apple developer team to sign the app (below).
- For "My own provider" mode: a **public client** registered at that provider
  (below).

## Register a public client

The sample is a public client. It has **no client secret**; never add one to
this project or commit one anywhere. Register it at your provider as a
native/public client (OAuth 2.0 public client, PKCE required):

- Redirect URI: a custom-scheme URI that the app owns, by default
  `com.example.nativeoidcsample://oauth/callback` (the "Redirect URI"
  setting). Use a reverse-DNS scheme based on a domain you control, as
  [RFC 8252 section 7.1](https://www.rfc-editor.org/rfc/rfc8252#section-7.1)
  recommends. An HTTPS redirect also works if you set up an associated domain
  for it; see
  [Configure authorization callbacks](../../docs/swift-xcframework.md#configure-authorization-callbacks).
  The adapter rejects `http` redirects.
- Scopes: the app sends the value of its "Scopes" setting (default
  `openid profile`).
- Token endpoint authentication method: `none` (no secret or `private_key_jwt`).
  PKCE binds the authorization-code exchange to the verifier created for the request.

### Register the callback scheme in the app

As the adapter's documentation says, the app registers its callback scheme.
`NativeOidcSample-Info.plist` declares two schemes in `CFBundleURLTypes`:

| Scheme | Used by |
|---|---|
| `nativeoidc-smoke` | Mock mode (`nativeoidc-smoke://oauth/callback`, the redirect the mock accepts) |
| `com.example.nativeoidcsample` | The default own-provider redirect |

If your registration uses another scheme, replace `com.example.nativeoidcsample`
in `NativeOidcSample-Info.plist` with it and rebuild. The app warns under the
redirect field when the scheme is not registered.

## Build and launch

Open `samples/ios/NativeOidcSample.xcodeproj` in Xcode. Xcode resolves the
NativeOIDC package from `https://github.com/ProjectFlora/NativeOIDC`. Pick an
iPhone or iPad simulator and press Run.

To run on a device, select the `NativeOidcSample` target, open Signing &
Capabilities, pick your team, and change the bundle identifier
(`com.example.nativeoidcsample`) to one your team can sign.

To build from the command line:

```sh
cd samples/ios
xcodebuild -project NativeOidcSample.xcodeproj -scheme NativeOidcSample \
    -destination 'generic/platform=iOS Simulator' build
```

To build against an unreleased SDK, replace the package dependency in Xcode
(Project > Package Dependencies) with a local package. As with the
[macOS sample](../macos/README.md#build-and-launch), a plain repository
checkout does not work on its own: its root manifest pins an older release
binary that does not match the checkout's generated bindings.

## Try the flow

### Local mock provider (simulator)

The mock provider is an HTTP server on the Mac's loopback interface
(`127.0.0.1`, an OS-chosen port). The iOS simulator shares that interface, so
the app reaches the mock at the same address; a device cannot. The mock runs
one authorization code flow per Sign in, without user interaction: it validates
the authorize request, redirects to `nativeoidc-smoke://oauth/callback` with a
code and the request's state, validates the code exchange, and returns a token
response.

1. Start it from the repository root (Python 3, standard library only):

   ```sh
   python3 scripts/ios-mock-oauth-provider.py --port-file /tmp/nativeoidc-mock.port
   ```

   It prints `mock OAuth provider listening on 127.0.0.1:<port>` and serves
   until you stop it with Ctrl-C.

2. In the app, keep "Local mock" selected and enter `http://127.0.0.1:<port>`.
   Mock mode pins the client ID, the redirect URI, and the scope to the only
   values the mock accepts (`ios-smoke-client`,
   `nativeoidc-smoke://oauth/callback`, and `profile`).

3. Tap **Sign in**. The sheet opens, the mock redirects to the callback, the
   SDK validates the callback and exchanges the code, and the result shows the
   shape of the token response: `token_type`, `expires_in`, `scope`, and which
   token fields are present. The token values are never shown. The mock
   returns no ID Token, because the SDK validates ID Tokens against an HTTPS
   issuer's JWKS and a loopback provider cannot be one. That is why the mock
   flow uses a non-OIDC scope, as the other samples do.

### Your own provider

1. Register the public client and the callback scheme (above). Then select "My
   own provider", and fill in the issuer (for example
   `https://issuer.example.com/`), the client ID from your registration, the
   redirect URI, and the scopes.
2. Tap **Sign in**. The app discovers the provider's endpoints from the
   issuer's `.well-known/openid-configuration` and opens the authorization
   page in the sheet. After you sign in, the provider redirects to the
   callback, and the SDK exchanges the code.

With the private browser session off, iOS first asks whether the app may use
the provider's website to sign in. Tapping Cancel in that alert ends the flow
in the same way as closing the sheet.

## Cancellation

- **Closing the sheet** (Cancel in the sheet, or swiping it down): iOS reports
  the cancellation. The adapter turns it into `FfiError.Cancelled`, and the
  app shows that the sheet was closed before the callback arrived.
- **Cancel button**: closes the sheet and stops any in-flight discovery or
  code exchange. The app reports that you cancelled.
- **Timeout** (default 300 seconds; 0 waits without a timeout): the authorize
  call has no timeout of its own, so the app applies one to the whole flow.
  When it elapses, the app cancels the flow, closes the sheet, and reports it.

## Errors

The core throws the `FfiError` cases (`InvalidInput`, `InvalidResponse`,
`AuthorizationServer(code, description)`, `HttpStatus`, `TransportFailure`,
`Cancelled`, `Clock`, `Randomness`, `Internal`). The adapter adds
`IOSAuthorizationAdapterError`: session already running, session could not
start, invalid authorization URL, invalid callback URL (for example an `http`
redirect), and missing callback URL. The sample maps each of them to an
on-screen hint. The guide's error table
([Swift user guide, "Cancellation and errors"](../../docs/swift-guide.md#cancellation-and-errors))
explains every case. `InvalidInput` was named `InvalidRequest` before v0.10.0
([naming audit](../../docs/naming-audit.md), #291). Provider error
descriptions are untrusted diagnostic text: the sample shows them as-is and
never acts on them.

## Verified environment

NativeOIDC 1.2.0 has not been run in this sample yet: the version pin was
updated for v1.2.0, whose additions need no source change here, without an
Xcode build. 1.1.0, 1.0.1, 1.0.0, 0.12.0, and 0.11.0 (whose API changes need no
source change here) were not run either, nor was 0.10.0 (its pin and the sources were updated
for the `InvalidInput` rename and the removed `Transport` case without a
build). The last recorded run, with NativeOIDC 0.9.0, follows.

The mock flow was verified with NativeOIDC 0.9.0 (the published package),
Xcode 27.2 (27B52), and an iPhone 17 simulator running iOS 27.2, on macOS 27.2.1
(Apple silicon). The checks covered the callback and the success result, closing
the system sheet with its own Cancel button, the app's Cancel button, the
timeout, and a transport error from an unreachable issuer.

## Security notes

- This app needs no client secret, and neither does your provider registration
  for it: a public client does not authenticate at the token endpoint. PKCE
  binds the code exchange to the verifier created for the request instead.
- The sample never shows token values and keeps no state. The user defaults
  hold only the provider settings (mode, mock base URL or issuer, client ID,
  redirect URI, scopes, private-session toggle, timeout), never tokens.
- A custom URL scheme is not exclusive: another app can register the same
  scheme. PKCE keeps an intercepted code from being exchanged, and the SDK
  checks the callback's `state` against the request it sent. For production, an
  HTTPS associated-domain redirect is stronger; see the guide's
  [platform callback setup](../../docs/swift-guide.md#platform-callback-setup).
- The mock provider binds `127.0.0.1` only, serves no real credentials, and
  issues a fixed authorization code. It exists to exercise the flow, not to
  approximate a real provider's security.
- Provider error descriptions are untrusted diagnostic text.
