# Android (Kotlin) sample: authorization with a Custom Tab

A standalone Gradle project you can open in Android Studio. It integrates the
published NativeOIDC Android SDK from Maven Central and runs the complete
authorization code + PKCE flow with a Custom Tab, against either:

- the **built-in local mock provider** that runs inside the app (turnkey, no
  account needed), or
- **your own OIDC provider**, configured in the app's UI.

The library API it demonstrates is documented in the
[Kotlin/Android user guide](../../docs/kotlin-guide.md). This README covers
the sample itself: registration, build, launch, cancellation, and errors.

## What it demonstrates

- Discovery of your provider's endpoints from its issuer, or explicit
  endpoints for the loopback mock provider.
- `AndroidAuthorizationAdapter.authorize`: the Custom Tab launch, the custom
  scheme callback through the library's callback activity, and the token
  exchange.
- Explicit cancellation with the Cancel button, and the tab-closed behavior
  (below).
- The SDK's error types mapped to guidance on screen.

It is a developer tool, not a reference for a production app: it does not
persist tokens or authentication state, and it keeps configuration in plain
SharedPreferences. See the guide's sections on secure persistence, refresh,
and end-session for the production patterns.

## Requirements

- JDK 17 and the Android SDK (API 35 platform, build-tools). Android Studio
  handles both; the project compiles with the same toolchain as the library
  (`compileSdk`/`targetSdk` 35, `minSdk` 28, AGP 9.5.3 with its built-in
  Kotlin support, Gradle 9.9.4).
- A device or emulator with a Custom Tabs-capable browser (Chrome on the
  standard emulator images). The library supports `arm64-v8a` and `x86_64`.
- For "your own provider" mode: a **public client** registration at that
  provider (below).

## Register a public client

The sample is a public client: it has **no client secret**, and none must be
added to this project or committed anywhere. Register it at your provider as a
native/public client (OAuth 2.0 public client, PKCE required):

- Redirect URI: the value the app's "Redirect URI" setting shows, by default
  `net.projectflora.nativeoidc.sample:/oauth/callback`. The scheme must match
  the one the app's manifest registers for the callback activity
  (`net.projectflora.nativeoidc.sample` in
  `app/src/main/AndroidManifest.xml`); the app warns on screen when they
  differ, and the adapter reports `CallbackActivityNotRegistered` if you
  proceed anyway. Change both together if you change the applicationId.
- Scopes: the app sends whatever its "Scopes" setting holds (default
  `openid profile` for your provider).
- No authentication method (no secret, no private_key_jwt): PKCE alone
  authenticates the request.

## Build and launch

Open the `samples/android` directory in Android Studio (or run from the
command line):

```sh
cd samples/android
./gradlew installDebug   # builds and installs on a connected device/emulator
```

The SDK dependency defaults to the published Maven Central artifact
(`net.project-flora.nativeoidc:native-oidc-android:1.2.0`). Override it with:

```sh
# Another published version:
./gradlew installDebug -PnativeOidcVersion=1.1.0

# A locally built AAR (for example native/android's assembleRelease output),
# which also declares the AAR's runtime dependencies for you:
./gradlew installDebug -PnativeOidcAar=/path/to/native-oidc-android.aar
```

Launch "NativeOIDC sample" on the device.

## Try the flow

### Built-in local mock provider (default)

The mock provider is an HTTP server on this device's loopback interface
(`127.0.0.1`, an OS-chosen port) running inside the app process. It serves
the authorize and token endpoints, validates the PKCE request, and redirects
the Custom Tab straight back to the app with a code. Tap **Sign in**: the
Custom Tab opens, returns to the app, and the token response appears. The
mock uses the `profile` scope and returns no ID Token: the SDK validates ID
Tokens against an HTTPS issuer's JWKS, which a loopback provider cannot be,
so the sample pins the mock flow to a non-OIDC scope.

The mock is what makes the sample turnkey: the SDK accepts HTTP endpoints only
on loopback hosts, so a provider on your development machine (reached from an
emulator through `10.0.2.2`) is rejected as non-loopback. Use the mock for
the flow, and your real provider for interoperability testing.

### Your own provider

1. Switch to "My own provider" and fill in the issuer (for example
   `https://issuer.example.com/`), the client ID from your registration, the
   redirect URI, and the scopes.
2. Tap **Sign in**. The app discovers the provider's endpoints from the
   issuer's `.well-known/openid-configuration`, opens the authorization URL
   in a Custom Tab, and exchanges the code the provider sends back to the
   custom scheme.

## Cancellation and closing the tab

- **Cancel button**: stops the callback wait and reports a cancellation
  (`FfiException.Cancelled` in the core; the adapter surfaces it as a
  `CancellationException` from `authorize`). The sample shows "Cancelled".
- **Closing the Custom Tab**: Android does not notify the app when the user
  closes the tab, so the wait continues until you tap Cancel or the callback
  arrives. This is platform behavior, not an SDK limitation; the sample's
  status text says so while it waits.
- The wait lives in the app process: if the process dies while the tab is
  open, the pending authorization is lost and you start a new one.

## Errors

The sample maps the SDK and adapter error types to on-screen hints
(`CallbackActivityNotRegistered`, `InvalidRedirectConfiguration`,
`BrowserUnavailable`, `AuthorizationAlreadyRunning`, and the core
`FfiException` categories). The guide's error table
([Kotlin/Android user guide, "Errors"](../../docs/kotlin-guide.md#cancellation-timeouts-and-errors))
explains every type. Provider error descriptions are untrusted diagnostic
text: the sample shows them as-is but never acts on them.

## Verified environment

The sample builds with the published NativeOIDC 1.2.0 AAR from Maven Central
(`assembleDebug` on Windows x64 with JDK 17, Temurin 17.0.21, Gradle 9.9.4, and
AGP 9.5.3), but it has not been run with it on a device or emulator yet. Its
sources needed no change from v0.10.0 through v1.2.0. It has not been run with
0.10.0, 0.11.0, 0.12.0, 1.0.0, 1.0.1, or 1.1.0 either. The last recorded run
follows.

The mock flow was verified with NativeOIDC 0.9.0 (the published Maven Central
AAR), and the sample also built against a 0.10.0 candidate AAR built from
`native/android`. The environment was an API 35 arm64 emulator (Google APIs
image) with Chrome, JDK 17 (Temurin 17.0.21), AGP 8.11.1, and Kotlin 2.2.20
(compile and target SDK 35, minSdk 28). The checks covered the Custom Tab, the
callback, and the displayed token response, and a transport error from an
unreachable issuer. The explicit cancel path is covered by the library's own
emulator test (`AndroidExplicitCancelTest`), which uses the same
`adapter.cancel()` call as the sample.

## Security notes

- No client secret belongs in this app or in your provider registration for
  it: public clients authenticate with PKCE alone.
- The mock provider binds `127.0.0.1` only, serves no real credentials, and
  issues one reusable authorization code; it exists to exercise the flow, not
  to approximate a real provider's security.
- The app stores only provider settings (issuer, client ID, redirect URI,
  scopes), never tokens. `android:usesCleartextTraffic` is enabled only for
  the loopback mock; remove it if you never use the mock provider.
- Authorization codes and state are validated by the SDK; treat any provider
  text shown by the sample as untrusted.
