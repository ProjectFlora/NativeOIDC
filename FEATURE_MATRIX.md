# Feature matrix

This draft compares the documented features of
[AppAuth-iOS](https://github.com/openid/AppAuth-iOS) and
[AppAuth-Android](https://github.com/openid/AppAuth-Android), used here as
reference implementations, with the proposed Rust scope. NativeOIDC is not
affiliated with the AppAuth projects or the OpenID Foundation. “Agreed” reflects decisions already made; “Proposed” still needs
confirmation.

| Feature | AppAuth-iOS | AppAuth-Android | Rust scope |
| --- | --- | --- | --- |
| Authorization Code + PKCE | Supported | Supported | Initial — agreed |
| Authorization server configuration and OIDC discovery | Supported | Supported | Initial — agreed |
| External browser authorization | System authentication session; WebViews unsupported | Custom Tabs preferred; WebViews unsupported | Initial — agreed; platform adapters handle browser/UI |
| Redirect capture and authorization response | iOS HTTPS redirects or custom scheme; macOS loopback or custom scheme | Custom scheme or HTTPS App Links | Initial — agreed: iOS HTTPS preferred/custom fallback; Android App Links preferred/custom fallback; macOS/Windows loopback; the RFC 9207 `iss` parameter is checked against the configured issuer ([#264](https://github.com/ProjectFlora/NativeOIDC/issues/264)), and explicitly configured endpoints can require it ([#319](https://github.com/ProjectFlora/NativeOIDC/issues/319)) |
| Code exchange, token responses, and refresh | Supported | Supported | Initial — agreed |
| Authorization state and fresh-token convenience | `OIDAuthState` tracks requests/responses and supports refresh | `AuthState` supports JSON persistence and fresh-token action | Initial — agreed; serialize state in core, host app owns persistence and encryption; an optional store contract lets the host supply the storage that the core calls, and no persistent storage is shipped ([#489](https://github.com/ProjectFlora/NativeOIDC/issues/489)) |
| Operation cancellation | Platform/browser cancellation is represented in flow results | Completion and cancellation use separate intents | Initial — agreed; expose explicit cancel handle and distinct cancellation result |
| OIDC ID Token | Parses claims; explicitly does not verify JWT signatures | Validates selected claims; does not verify JWT signatures | Initial — agreed; RS256/ES256 signatures, required claims, and JWKS rotation; additional audiences only when the host trusts them ([#272](https://github.com/ProjectFlora/NativeOIDC/issues/272)); refreshed ID Tokens checked against the original claims ([#260](https://github.com/ProjectFlora/NativeOIDC/issues/260)); `auth_time` checked against a requested `max_age` ([#263](https://github.com/ProjectFlora/NativeOIDC/issues/263)) |
| Additional authorization and token request parameters | Supported | Supported | Initial — agreed; constrain reserved/security-sensitive parameters |
| Additional response parameters | Exposed by token response models | Exposed by token response models | Initial — agreed; preserve unrecognized values opaquely without interpreting them |
| OIDC end-session / logout | Supported | Supported | Initial — agreed |
| OAuth 2.0 Token Revocation | Supported | Supported | Initial — explicit Rust, Swift/Kotlin, and Windows C ABI |
| Dynamic client registration | Supported | Supported | Initial — agreed for public clients; do not embed client secrets |
| Browser selection/custom user agent | Custom external user agents | Browser matching and custom-tab selection | Later — platform-specific |
| Native application API | Native Objective-C/Swift APIs | Native Java/Kotlin APIs | Initial — agreed; thin Swift/Kotlin adapters and a Windows C ABI around the Rust core. Public API languages are Swift and Kotlin only; Objective-C and Java are out of scope ([#144](https://github.com/ProjectFlora/NativeOIDC/issues/144)) |
| Rust-to-native bindings | N/A | N/A | Initial — agreed; UniFFI generates Swift/Kotlin bindings; a C ABI serves Windows C++ and .NET hosts |
| HTTP transport | Customizable URL session provider | Custom connection builder | Initial — agreed; async abstraction, caller-runtime reqwest default, native override available |
| Device Authorization Grant | Separate AppAuthTV implementation | Not part of the documented core flow | Deferred with tvOS |
| Static client secret in a native app | API can accept a client secret | Supported, but AppAuth-Android warns against static secrets | Out of scope — native clients are public clients |
| Resource Owner Password / Implicit flows | Not part of the documented recommended flow | Not part of the documented recommended flow | Out of scope — use Authorization Code + PKCE |
| UserInfo and application API calls | Caller makes API calls with tokens | Caller makes API calls with tokens | Out of scope — return tokens; callers use them with their APIs. OIDC Core §5.3 makes UserInfo optional for RPs; a caller that uses it must compare its `sub` with the validated ID Token `sub` (§5.3.2), which every surface returns ([Identify the signed-in user](docs/user-guide.md#identify-the-signed-in-user), [#262](https://github.com/ProjectFlora/NativeOIDC/issues/262)) |
| Windows browser and redirect integration | Not applicable | Not applicable | Initial — agreed for v1: external browser and loopback redirect; support Microsoft-supported Windows client versions and review at each release |
| Linux desktop integration | Not applicable | Not applicable | Deferred — Linux stays a development and CI host for 1.0.0, stated as an explicit constraint ([#252](https://github.com/ProjectFlora/NativeOIDC/issues/252)) |

## Important parity difference

The Rust client is intended to provide stronger ID Token validation than the
reference SDKs. AppAuth-iOS documents that it parses claims but does not verify
the JWT signature. AppAuth-Android validates selected claims, but its
implementation also relies on TLS to the token endpoint instead of verifying
the JWT signature. Rust validation must therefore define trusted key discovery,
allowed signing algorithms, required claim checks, and key-rotation behavior.

Dynamic registration is scoped to native public clients. A registration flow
that requires a confidential client secret is not supported in the native app.

## Provider-specific behavior

The initial release will not detect providers or add provider-specific defaults
or protocol branches. Callers can supply additional authorization and token
request parameters, subject to the core's reserved-parameter checks, and
unrecognized response parameters are exposed through the token response's
`additional_parameters` map as raw JSON values; the SDK does not interpret
them. Any later provider-specific behavior requires an explicit scope decision
and interoperability evidence.

## Binding spike notes

UniFFI 0.32.2 successfully compiled a minimal Rust API containing a record,
typed error, synchronous function, and async function. It generated both Swift
and Kotlin bindings; the Swift output type-checked with Swift 6.4, and the
generated Kotlin output compiled with Kotlin 2.4.21, JNA 5.12.0, and
`kotlinx-coroutines-core` 1.6.4. Async calls were exposed as Swift `async` and
Kotlin `suspend`.

The documented limitations to account for are that cancellation is not
built-in, UniFFI does not package the platform library, and Swift 6 support is
partial (including known `Sendable` limitations for async code). The spike did
not validate runtime cancellation or Apple/Android packaging. Since then,
platform cancellation has been implemented, and CI builds an Apple XCFramework
and an Android AAR and checks the packaged Rust libraries. CI also exercises
iOS simulator authorization, macOS loopback authorization, and Android Custom
Tab authorization flows against local mock providers. These checks do not
replace live identity-provider interoperability testing. The CI validation
artifacts expire after 14 days; versioned GitHub Release assets are the
persistent distribution channel. UniFFI is adopted for the initial
Swift/Kotlin binding approach.

Generation is pinned to UniFFI 0.33.0 and uses proc macros to define the
native-facing Rust API. The published
[v0.1.0 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v0.1.0)
contains the Apple XCFramework, Android AAR, Rust API reference, and
`SHA256SUMS`, without a Windows package. The published
[v0.2.0 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v0.2.0)
includes those assets and adds the Windows DLL/C ABI package. The published
[v0.3.0 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v0.3.0)
repackages those assets and adds token revocation to the Rust, UniFFI, and
Windows C ABI public-client APIs. The published
[v0.4.0 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v0.4.0)
repackages those assets and adds token refresh and OIDC end-session to the
Windows C ABI and .NET wrapper. The published
[v0.5.0 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v0.5.0)
repackages those assets and adds Swift Package Manager distribution for the
Apple package. The published
[v0.6.0 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v0.6.0)
repackages those assets; its Maven Central upload failed signature validation
and was never published. The published
[v0.7.0 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v0.7.0)
renames the project to NativeOIDC and publishes the Android library to Maven
Central. The published
[v0.7.1 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v0.7.1)
adds the license notices to every release package. The published
[v0.8.0 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v0.8.0)
upgrades `jsonwebtoken` and makes discovery and client registration honor
cancellation. The published
[v0.9.0 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v0.9.0)
replaces the API reference asset with the version-matched documentation set
`NativeOIDC-Docs-0.9.0.zip`. The published
[v0.10.0 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v0.10.0)
ships the pre-1.0 protocol and API changes, including the validated ID Token
claims on every surface. The published
[v0.11.0 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v0.11.0)
adds `max_age` with the `auth_time` check and the explicit `iss`
requirement. The published
[v0.12.0 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v0.12.0)
bounds HTTP requests through the supplied transports with a 60-second
deadline. The
[v1.0.0 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v1.0.0)
is the first stable release, and the
[v1.0.1 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v1.0.1)
is a patch after it. The
[v1.1.0 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v1.1.0)
adds the `logout_hint` and `ui_locales` end-session parameters, IPv6
loopback redirects on macOS and Windows, and a native ARM64 Windows package.
The
[v1.2.0 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v1.2.0)
adds the optional state store interface and is the first release that the
workflow publishes to NuGet, for the Windows .NET wrapper.
See
[Download and verify v1.2.0](README.md#download-and-verify-v120) for exact asset
names, download links, and checksum verification using the same release's
`SHA256SUMS`. The XCFramework contains the generated Swift API and Rust
library; the AAR contains the generated Kotlin API and Android Rust libraries;
each Windows package (x64 and ARM64) contains the DLL, import library, C
header, and .NET wrapper. Compiled binaries stay out of the source repository. Swift Package
Manager is available from v0.5.0, Maven Central from v0.7.0, and Carthage was
declined; see
[docs/distribution-channels.md](docs/distribution-channels.md).

## References

- [AppAuth-iOS README](https://github.com/openid/AppAuth-iOS/blob/master/README.md)
- [AppAuth-Android README](https://github.com/openid/AppAuth-Android/blob/master/README.md)
- [AppAuth-iOS `OIDIDToken.h`](https://github.com/openid/AppAuth-iOS/blob/master/Sources/AppAuthCore/OIDIDToken.h)
- [AppAuth-iOS `OIDTokenResponse.h`](https://github.com/openid/AppAuth-iOS/blob/master/Sources/AppAuthCore/OIDTokenResponse.h)
- [AppAuth-Android `IdToken.java`](https://github.com/openid/AppAuth-Android/blob/master/library/java/net/openid/appauth/IdToken.java)
- [Apple security releases](https://support.apple.com/en-us/100100)
- [Android Security Bulletin, December 2026](https://source.android.com/docs/security/bulletin/2026/2026-12-01)
- [Google Pixel software update policy](https://support.google.com/pixelphone/answer/4457705?hl=en)
- [Google Play Android device dashboard](https://developer.android.com/about/dashboards)
- [Windows 11 release information](https://learn.microsoft.com/en-us/windows/release-health/windows11-release-information)
- [RFC 8252: OAuth 2.0 for Native Apps](https://www.rfc-editor.org/rfc/rfc8252)
- [RFC 6749: Authorization Response](https://www.rfc-editor.org/rfc/rfc6749#section-4.1.2)
- [RFC 7591: OAuth 2.0 Dynamic Client Registration](https://www.rfc-editor.org/rfc/rfc7591)
- [OpenID Connect Dynamic Client Registration 1.0](https://openid.net/specs/openid-connect-registration-1_0.html)
- [OpenID Connect RP-Initiated Logout 1.0](https://openid.net/specs/openid-connect-rpinitiated-1_0.html)
- [UniFFI documentation](https://mozilla.github.io/uniffi-rs/latest/)
- [UniFFI async/Future support](https://mozilla.github.io/uniffi-rs/latest/futures.html)
- [UniFFI Swift bindings](https://mozilla.github.io/uniffi-rs/latest/swift/overview.html)
- [UniFFI async API client example](https://github.com/mozilla/uniffi-rs/tree/main/examples/async-api-client)
