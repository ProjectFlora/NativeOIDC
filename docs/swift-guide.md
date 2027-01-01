# Swift Guide

This guide walks through the public API on iOS/iPadOS and macOS, from
installation through post-authorization operations. Examples use the shipped
Swift package: the UniFFI-generated API, the platform adapters
(`IOSAuthorizationAdapter`, `MacOSAuthorizationAdapter`), and
`URLSessionNativeHttpTransport`. Common behavior — state persistence rules,
logout semantics, error classification, and timeout policy — is documented in
the [shared user guide](user-guide.md); this guide links to it instead of
repeating it. The [API coverage table](api-coverage.md) maps each operation to
the exact public API used below.

## Supported platforms and language mode

- iOS/iPadOS 18+ and macOS 15+. Mac Catalyst, tvOS, and watchOS are not
  included.
- A Swift 6.0+ toolchain (Xcode 16+) is required to build the package.
- The `NativeOIDC` package target compiles in **Swift 6 language mode**
  (releases up to 0.10.0 pin it to Swift 5 language mode). Your app target
  keeps its own language mode, Swift 5 or Swift 6; the two coexist in the
  same app.
- Both adapters are `@MainActor`: create them, call `authorize`, and call
  `cancel` on the main actor.

## Installation

### Swift Package Manager (recommended, v0.5.0+)

In Xcode, choose **File > Add Package Dependencies...**, enter
`https://github.com/ProjectFlora/NativeOIDC`, set **Dependency Rule** to
**Up to Next Minor Version** from `0.12.0`, and add the `NativeOIDC` library to
your app target. In a `Package.swift` manifest:

```swift
dependencies: [
    .package(
        url: "https://github.com/ProjectFlora/NativeOIDC",
        .upToNextMinor(from: "0.12.0")
    ),
],
targets: [
    .target(
        name: "MyApp",
        dependencies: [
            .product(name: "NativeOIDC", package: "NativeOIDC"),
        ]
    ),
],
```

Then `import NativeOIDC` in your Swift code. Pin to a released version, not
`main`: each release tag's `Package.swift` pins the release archive's URL and
checksum, but the release workflow never updates `main`'s manifest, so
depending on `main` mixes an older binary with newer Swift sources. See
[Apple Swift Package Manager](../README.md#apple-swift-package-manager-spm)
for the manifest rules and the pre-1.0 versioning policy.

### XCFramework archive

To integrate without SPM, download and verify the release archive from the
[GitHub Release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v0.12.0)
and add its `NativeOIDC.xcframework` and `Swift/` sources to the app target,
both from the same release. See
[Swift XCFramework installation](swift-xcframework.md).

### Sample app

A runnable sample lives in [`samples/macos/`](../samples/macos/README.md):
a standalone SPM executable that integrates the published package, authorizes
with the default browser through `MacOSAuthorizationAdapter`, and receives the
callback on an IPv4 loopback listener. It runs turnkey against the repository's
local mock provider
([`scripts/real_browser_mock_provider.py`](../scripts/real_browser_mock_provider.py)),
or against your own provider configured in its UI. Open
`samples/macos/Package.swift` in Xcode, or build it with `swift build` as
described in its README; the SDK version it consumes is the published package
(`0.9.x` by default).

An iOS/iPadOS sample lives in [`samples/ios/`](../samples/ios/README.md): an
Xcode app project for iPhone and iPad that integrates the published package,
authorizes in an `ASWebAuthenticationSession` sheet through
`IOSAuthorizationAdapter`, and receives the callback through a custom URL
scheme. In the iOS simulator it runs turnkey against the repository's iOS mock
provider
([`scripts/ios-mock-oauth-provider.py`](../scripts/ios-mock-oauth-provider.py));
on a simulator or a device it also runs against your own provider configured
in its UI. Open `samples/ios/NativeOidcSample.xcodeproj` in Xcode as described
in its README; it consumes the published package (`0.9.x` by default).

The examples below work with either installation method, except the
`import NativeOIDC` lines: the module exists only in the Swift Package
Manager installation. If you integrated the archive's Swift sources directly
into the app target, omit that import; every other line of the examples is
unchanged.

### Migrating from v0.11.0

The [shared user guide](user-guide.md#migrating-from-v0110) describes the
60-second per-request deadline, which applies on every platform, and the
registration error parsing change, which applies to Rust, Swift, and Kotlin.
In Swift code:

- `URLSessionNativeHttpTransport` bounds every request with a 60-second
  overall deadline. A body that kept delivering data past 60 seconds
  previously kept the load running until the inherited 7-day
  `timeoutIntervalForResource` (Foundation's default); it now fails with
  `FfiError.TransportFailure` after 60 seconds. The request is not retried.
- The public initializer is unchanged and the inactivity timeout
  (`timeoutIntervalForRequest`) is preserved from the supplied
  configuration; a host that needs a different overall bound implements
  `NativeHttpTransport` itself. Authorization and callback waiting, and
  custom transports, are unchanged.

### Migrating from v0.10.0

The changes that apply to every surface (`max_age`, registration errors, and
the optional `iss` requirement) are in the [shared user
guide](user-guide.md#migrating-from-v0100). In Swift code:

- The package's `NativeOIDC` target builds in the Swift 6 language mode.
  Your app keeps its own language mode, Swift 5 or Swift 6, and no public
  type changes its `Sendable` conformance
  ([#133](https://github.com/ProjectFlora/NativeOIDC/issues/133)).
- `print`, string interpolation, `description`, and `debugDescription` of
  `FfiTokenResponse`, `FfiEndSessionOptions`, `FfiRegistrationOptions`, and
  `FfiError` redact secrets, and so do `errorDescription` and
  `localizedDescription` of `FfiError`. Code that parsed these strings must read the fields instead (see
  [Logging](#logging),
  [#353](https://github.com/ProjectFlora/NativeOIDC/issues/353)).
- If you add the XCFramework archive's Swift sources to your target by hand,
  also add the new `FfiErrorStringForms.swift`.
- `FfiAuthorizationOptions.init` has a sixth argument, `maxAge`, with a
  default of `nil`, so calls compile unchanged. A reference to the
  initializer as a function, by its five argument labels or as a
  five-argument function type, does not: wrap the call in a closure, or
  add `maxAge:` to the labels and the type
  ([#263](https://github.com/ProjectFlora/NativeOIDC/issues/263)).
- New: the `maxAge` parameter of `FfiAuthorizationOptions` (default `nil`)
  and `withAuthorizationResponseIssRequired()` (see
  [Service configuration](#service-configuration)).

### Migrating from v0.9.0

The changes that apply to every surface (saved state, the exact issuer,
additional ID Token audiences, refreshed ID Tokens, the authorization
response `iss`, and provider error text) are in the [shared user
guide](user-guide.md#migrating-from-v090). In Swift code:

- `FfiError.InvalidRequest` is `FfiError.InvalidInput`
  ([#291](https://github.com/ProjectFlora/NativeOIDC/issues/291)).
- `FfiError.Transport` is removed. Handle transport failures in the
  `TransportFailure` case, and throw `FfiError.TransportFailure(message)`
  from a custom `NativeHttpTransport`
  ([#292](https://github.com/ProjectFlora/NativeOIDC/issues/292)).
- `withOidcValidationEndpoints(issuer:jwksUri:)` is
  `withIdTokenValidation(issuer:jwksUri:)`, with the same arguments; the old
  name is not kept
  ([#294](https://github.com/ProjectFlora/NativeOIDC/issues/294)).
- `FfiServiceConfiguration.issuer()` returns the identifier as given.
- New: `withTrustedAudiences(audiences:)` (see
  [Service configuration](#service-configuration)) and
  `FfiAuthenticationState.idTokenClaims()` (see
  [Signed-in user](#signed-in-user)).

## Configuration, transport, and callbacks

The operations in this guide start from two host-supplied objects:

```swift
import NativeOIDC

// URLSession-based transport: returns HTTP redirects without following them
// and disables HTTP caching so the Rust core controls JWKS freshness.
let transport = URLSessionNativeHttpTransport()

// Shared cancellation signal; create one per operation.
let cancellation = FfiCancellationHandle()
```

`NativeHttpTransport` is a callback interface, not a concrete type — instantiate
the shipped `URLSessionNativeHttpTransport` (shown above) or implement the
protocol for custom networking. A custom transport must return HTTP redirects
without following them and propagate cancellation. The shipped transport
bounds every request with a 60-second overall deadline, from dispatch through
reading the complete response body: it sets `timeoutIntervalForResource`
to the deadline (like its existing `urlCache` and cache-policy overrides) and
preserves the inactivity timeout (`timeoutIntervalForRequest`) from the
supplied configuration. A host that needs a different bound implements the
protocol itself.

### Service configuration

Discover the provider's metadata over HTTPS:

```swift
// Fetches and validates the OIDC discovery document.
let configuration = try await FfiServiceConfiguration.discover(
    issuer: "https://your-idp.example",
    transport: transport,
    cancellation: cancellation
)
```

Or construct it from explicit endpoints when the provider is not discovery
capable. Requests with the `openid` scope require ID Token validation
configuration:

```swift
let configuration = try FfiServiceConfiguration(
    authorizationEndpoint: "https://your-idp.example/authorize",
    tokenEndpoint: "https://your-idp.example/token"
)
.withIdTokenValidation(
    issuer: "https://your-idp.example",
    jwksUri: "https://your-idp.example/jwks"
)
```

Configure the additional audiences your app trusts in ID Tokens with
`withTrustedAudiences(audiences:)`, which returns the configuration to
continue building from. An ID Token whose `aud` contains any value other
than the client ID and the trusted audiences is rejected on code exchange
and refresh; the list is empty by default, which rejects every additional
audience, and the client ID itself is always trusted. See the
[user guide](user-guide.md#configure-a-native-public-client).

`withAuthorizationResponseIssRequired()` rejects an authorization callback
without the RFC 9207 `iss` parameter; call it with explicit endpoints when
your authorization server always sends `iss`. It needs the issuer from
`withIdTokenValidation(issuer:jwksUri:)`, and
`authorizationResponseIssRequired()` reports whether the configuration
requires `iss` (see the
[user guide](user-guide.md#configure-a-native-public-client)).

Optional endpoints are added the same way; each must be supported by the
provider before the operation that uses it:

```swift
let configuration = try configuration
    .withEndSessionEndpoint(endpoint: "https://your-idp.example/session/end")
    .withRevocationEndpoint(endpoint: "https://your-idp.example/revoke")
    .withRegistrationEndpoint(endpoint: "https://your-idp.example/register")
```

### Authorization options

The `redirectUri` must be the one for the platform the adapter runs on — the
macOS adapter requires the loopback template and rejects anything else, while
iOS/iPadOS uses the HTTPS associated domain. See
[Platform callback setup](#platform-callback-setup):

```swift
#if os(macOS)
  // The macOS adapter binds an ephemeral port on this loopback template.
  let redirectUri = "http://127.0.0.1/oauth/callback"
#else
  let redirectUri = "https://your-app.example/oidc/callback"
#endif

let options = FfiAuthorizationOptions(
    clientId: "native-public-client",
    // Must exactly match the redirect registered with the provider.
    redirectUri: redirectUri,
    scopes: ["openid", "profile"],
    // Optional pass-through for the authorization request and token exchange.
    additionalParameters: [FfiParameter(name: "prompt", value: "consent")],
    additionalTokenParameters: []
)
```

Provider registration — a native public client, the exact redirect URIs, and
the optional endpoints above — is documented in
[Configure a native public client](user-guide.md#configure-a-native-public-client).

### Platform callback setup

- **iOS/iPadOS**: the adapter runs the authorization in
  `ASWebAuthenticationSession` and requires a presentation context provider.
  For an HTTPS redirect, configure the `webcredentials:<host>` associated
  domain and the matching server association; for a custom-scheme fallback,
  register the scheme in the app target and with the provider. See
  [Configure authorization callbacks](swift-xcframework.md#configure-authorization-callbacks).
- **macOS**: the adapter binds an ephemeral port on the template's loopback
  address (IPv4 `127.0.0.1` or IPv6 `::1`) and opens the
  authorization URL in the external browser. Use a loopback redirect template
  such as `http://127.0.0.1/oauth/callback` or `http://[::1]/oauth/callback`
  in both the provider registration
  and `redirectUri`. See [loopback callback](loopback-callback.md). The
  provider must accept any port in a loopback redirect. Auth0 did not when
  checked, so macOS sign-in with it cannot complete; see
  [provider requirement](loopback-callback.md#provider-requirement-any-port).

## Authorization

### iOS/iPadOS

```swift
import AuthenticationServices
import NativeOIDC

/// Supplies the presentation anchor for the authentication session.
final class PresentationProvider: NSObject,
    ASWebAuthenticationPresentationContextProviding {
    func presentationAnchor(
        for session: ASWebAuthenticationSession
    ) -> ASPresentationAnchor {
        UIApplication.shared.connectedScenes
            .compactMap { $0 as? UIWindowScene }
            .flatMap(\.windows)
            .first(where: \.isKeyWindow) ?? ASPresentationAnchor()
    }
}

@MainActor
final class AuthService {
    private let adapter = IOSAuthorizationAdapter(
        // Set true to avoid sharing cookies with the user's regular browsing session.
        presentationContextProvider: PresentationProvider(),
        prefersEphemeralWebBrowserSession: true
    )

    /// Opens the authentication session and completes code exchange.
    func signIn(
        configuration: FfiServiceConfiguration,
        options: FfiAuthorizationOptions,
        transport: URLSessionNativeHttpTransport
    ) async throws -> FfiAuthenticationState {
        try await adapter.authorize(
            configuration: configuration,
            options: options,
            transport: transport
        )
    }

    /// Cancels the browser session and any in-flight core request.
    func cancel() {
        adapter.cancel()
    }
}
```

The host cancels by calling `cancel()` or by cancelling the surrounding Swift
task; both dismiss the session and stop the in-flight core work.

### macOS

```swift
import AppKit
import NativeOIDC

@MainActor
final class AuthService {
    // The default closure opens the URL in the default browser via NSWorkspace;
    // hosts that manage browser presentation themselves can supply their own.
    private let adapter = MacOSAuthorizationAdapter()

    /// Binds the loopback listener, opens the browser, and exchanges the callback code.
    func signIn(
        configuration: FfiServiceConfiguration,
        options: FfiAuthorizationOptions,
        transport: URLSessionNativeHttpTransport
    ) async throws -> FfiAuthenticationState {
        try await adapter.authorize(
            configuration: configuration,
            options: options,
            transport: transport
        )
    }

    /// Stops the listener and any in-flight core request. It cannot dismiss
    /// the external browser.
    func cancel() {
        adapter.cancel()
    }
}
```

### Using the result

Call `signIn` from any `@MainActor` context; the adapter returns
`FfiAuthenticationState`, which holds the tokens, the OIDC nonce, and the
expiry. The object is released by ARC, which frees its Rust handle.

```swift
@MainActor
func performSignIn(
    configuration: FfiServiceConfiguration,
    options: FfiAuthorizationOptions,
    transport: URLSessionNativeHttpTransport
) async throws -> FfiAuthenticationState {
    let authService = AuthService() // the platform adapter of choice
    let state = try await authService.signIn(
        configuration: configuration,
        options: options,
        transport: transport
    )
    // Return the state to the host: it holds the tokens, the OIDC nonce, and
    // the expiry that the persistence, refresh, and end-session operations
    // below require, and dropping it would leave the host with nothing to
    // act on.
    return state
}
```

Do not reconstruct state from only an access token; expiry, refresh token, and
the OIDC nonce are needed for later operations. See
[Authorize and retain state](user-guide.md#authorize-and-retain-state).

## Token access and expiry

```swift
let tokens = await state.tokenResponse()
// tokens.accessToken, tokens.tokenType ("Bearer"), tokens.expiresIn,
// tokens.refreshToken, tokens.scope, and the verified tokens.idToken

let expiresAt = await state.expiresAt() // Unix seconds, if known
let expired = await state.isExpiredAt(
    unixTimeSeconds: UInt64(Date.now.timeIntervalSince1970.rounded())
)
```

An unknown expiry is not proof that a token is valid indefinitely, and the
library does not refresh tokens automatically. Use the access token for
resource-server calls; ID Tokens are identity assertions. Before using the
access token, compare `tokenType` case-insensitively with `Bearer`
(RFC 6749 §5.1); the library stores the value as returned and does not
normalize its case. If you call UserInfo, compare the response's `sub` with
the validated ID Token subject and discard the response if they differ
(Core §5.3.2). See
[Authorize and retain state](user-guide.md#authorize-and-retain-state).

### Signed-in user

The state holds the claims of the validated ID Token, also after a refresh
and after restoring saved state. Bind accounts to the issuer and subject
together, because `sub` is unique only within its issuer. OIDC identifiers
are compared exactly, without Unicode normalization, but Swift `String`
equality treats canonically equivalent strings as equal, so compare and hash
their UTF-8 bytes:

```swift
struct AccountKey: Hashable {
    // The exact UTF-8 bytes of iss and sub.
    let issuer: [UInt8]
    let subject: [UInt8]
}

/// nil when the state has no ID Token (an authorization without `openid`).
func accountKey(for state: FfiAuthenticationState) async -> AccountKey? {
    guard let claims = await state.idTokenClaims() else { return nil }
    // claims.exp, claims.iat, claims.authTime, claims.acr, claims.amr,
    // claims.azp, and claims.additionalClaims (JSON text) are also available.
    return AccountKey(issuer: Array(claims.iss.utf8), subject: Array(claims.sub.utf8))
}
```

If the app calls the UserInfo endpoint, it must check that the UserInfo `sub`
equals `claims.sub` exactly, again by bytes rather than with `==`:

```swift
guard userinfoSubject.utf8.elementsEqual(claims.sub.utf8) else {
    // The UserInfo response is for a different user: do not use it.
    return
}
```

See [Identify the signed-in user](user-guide.md#identify-the-signed-in-user).

## Secure state persistence

Serialize the complete state and persist it in host-managed secure storage:

```swift
import Foundation
import Security

enum StateStorageError: Error {
    case update(OSStatus)
    case add(OSStatus)
    case delete(OSStatus)
    case read(OSStatus)
    case missing
}

func saveState(_ json: String, account: String) throws {
    let query: [CFString: Any] = [
        kSecClass: kSecClassGenericPassword,
        kSecAttrService: "com.example.app",
        kSecAttrAccount: account,
    ]

    // Update the existing item in place, and only add when it does not
    // exist: deleting first would lose the previous session if the write
    // fails partway through. The update dictionary carries only the value
    // being replaced — `SecItemUpdate` copies the attributes it is given, so
    // the identifying attributes stay out of it.
    let update: [CFString: Any] = [kSecValueData: Data(json.utf8)]
    switch SecItemUpdate(query as CFDictionary, update as CFDictionary) {
    case errSecSuccess:
        return
    case errSecItemNotFound:
        break // No item yet: fall through to add.
    case let status:
        throw StateStorageError.update(status)
    }
    var attributes = query
    attributes[kSecValueData] = Data(json.utf8)
    let status = SecItemAdd(attributes as CFDictionary, nil)
    guard status == errSecSuccess else { throw StateStorageError.add(status) }
}

func loadState(account: String) throws -> String {
    let query: [CFString: Any] = [
        kSecClass: kSecClassGenericPassword,
        kSecAttrService: "com.example.app",
        kSecAttrAccount: account,
        kSecReturnData: true,
        kSecMatchLimit: kSecMatchLimitOne,
    ]
    var item: CFTypeRef?
    let status = SecItemCopyMatching(query as CFDictionary, &item)
    guard status == errSecSuccess, let data = item as? Data else {
        // Distinguish an absent record (first launch, or after sign-out)
        // from a storage failure: only errSecItemNotFound means there is no
        // state to restore.
        if status == errSecItemNotFound {
            throw StateStorageError.missing
        }
        throw StateStorageError.read(status)
    }
    return String(decoding: data, as: UTF8.self)
}
```

```swift
// After authorization: serialize the complete state, then store it.
// Keep tokens, nonce, and state JSON out of logs.
let stateJson = try await state.toJson()
try saveState(stateJson, account: "native-oidc/state")

// On the next launch: restore it before any operation that needs the state.
// Restoration does not contact the provider or prove that previously issued
// tokens are still accepted.
let state = try FfiAuthenticationState.fromJson(
    serialized: try loadState(account: "native-oidc/state")
)
```

The Keychain item above is a sketch: the application still chooses the
accessibility class and scopes the item per user and issuer. The update-first
write keeps the previous session intact when a write fails partway through.
Retain the original absolute expiry instead of recalculating it from
`expires_in` on each launch. See
[Save, restore, and refresh](user-guide.md#save-restore-and-refresh).

### Store-backed state (optional)

Instead of calling save and load yourself, implement
`NativeAuthenticationStateStore` and let a stored session (`FfiStoredSession`)
own the persistence: it saves the new state after every successful refresh and
deletes the entry on local sign-out, so a refresh that outlives sign-out
cannot write the deleted state back. The
[state store guide](state-store-guide.md) covers the contract, the error
mapping, the concurrency expectations, and the conformance check; the host
chooses the store and remains responsible for its security.

The store contract adapts the Keychain persistence above: one
generic-password item per key, a missing entry as a normal `nil`, and any
other status as `FfiStoreError.Other`, so the stored value never rides in an
error:

```swift
/// Hands the store's critical section to one operation at a time, in the
/// order the operations started, and suspends the others until their turn.
/// The store contract's ordering guarantee needs that order: a plain lock
/// provides mutual exclusion but admits its waiters in no particular order,
/// so a delete that started before a load could take effect after it.
final class StoreGate: @unchecked Sendable {
    private let lock = NSLock()
    private var busy = false
    private var waiters: [CheckedContinuation<Void, Never>] = []

    func run<T>(_ body: () async throws -> T) async rethrows -> T {
        await withCheckedContinuation { (continuation: CheckedContinuation<Void, Never>) in
            lock.lock()
            let admitted = !busy
            if admitted {
                busy = true
            } else {
                // Queue behind the operations that started before this one.
                waiters.append(continuation)
            }
            lock.unlock()
            if admitted {
                continuation.resume()
            }
        }
        defer { handOff() }
        return try await body()
    }

    // Admits the next waiter in start order, and keeps the section occupied
    // until then: an operation that starts inside a running one — a delete
    // inside a save's update/add sequence — waits for it instead of racing
    // it. The lock cannot be held across the suspension, so the handoff runs
    // here, synchronously.
    private func handOff() {
        lock.lock()
        let next = waiters.isEmpty ? nil : waiters.removeFirst()
        if next == nil {
            busy = false
        }
        lock.unlock()
        next?.resume()
    }
}

final class KeychainStateStore: NativeAuthenticationStateStore, @unchecked Sendable {
    let service: String

    init(service: String) {
        self.service = service
    }

    // The store contract requires the calls of one key to take effect in the
    // order they start, so every operation runs one at a time under this
    // gate, in start order: a delete started while a save sits between its
    // failed update and the fallback add takes effect after the add, and the
    // add cannot resurrect the deleted state.
    private let gate = StoreGate()

    private func query(for key: String) -> [CFString: Any] {
        [
            kSecClass: kSecClassGenericPassword,
            kSecAttrService: service,
            kSecAttrAccount: key,
        ]
    }

    func load(key: String) async throws -> String? {
        // The read takes effect in the order it starts like every other call,
        // so it runs under the same gate: it cannot read the state ahead of a
        // save it started after, nor ahead of a delete queued behind it.
        try await gate.run {
            var query = query(for: key)
            query[kSecReturnData] = true
            query[kSecMatchLimit] = kSecMatchLimitOne
            var item: CFTypeRef?
            switch SecItemCopyMatching(query as CFDictionary, &item) {
            case errSecSuccess:
                guard let data = item as? Data else { throw FfiStoreError.Other }
                return String(decoding: data, as: UTF8.self)
            case errSecItemNotFound:
                return nil // An absent record is a normal result, not an error.
            default:
                throw FfiStoreError.Other
            }
        }
    }

    func save(key: String, serializedState: String) async throws {
        try await gate.run {
            // Check cancellation inside the section, before the first Keychain
            // mutation: an abandoned save that reaches the store late takes
            // effect nowhere, so the delete that followed stays effective.
            try Task.checkCancellation()
            // Update the existing item in place, and only add when it does not
            // exist: deleting first would lose the previous session if the
            // write fails partway through. The whole sequence runs inside the
            // section, so a delete started inside it takes effect after the
            // add instead of being resurrected by it.
            let update: [CFString: Any] = [kSecValueData: Data(serializedState.utf8)]
            var status = SecItemUpdate(query(for: key) as CFDictionary, update as CFDictionary)
            if status == errSecItemNotFound {
                var attributes = query(for: key)
                attributes[kSecValueData] = Data(serializedState.utf8)
                status = SecItemAdd(attributes as CFDictionary, nil)
            }
            guard status == errSecSuccess else { throw FfiStoreError.Other }
        }
    }

    func delete(key: String) async throws {
        try await gate.run {
            let status = SecItemDelete(query(for: key) as CFDictionary)
            // Deleting a missing entry succeeds, as the contract requires.
            guard status == errSecSuccess || status == errSecItemNotFound else {
                throw FfiStoreError.Other
            }
        }
    }
}
```

This is a sketch of the example store in
[`GuideExamplesCommon.swift`](../native/consumer-smoke/apple/GuideExamplesCommon.swift):
both admit the operations of one key through the same ordered gate, and the
save checks cancellation inside the section, before its first mutation, so
the calls of one key take effect in the order they start, a delete started
inside a save takes effect after the add instead of being resurrected by it,
and an abandoned save takes effect nowhere. The example store is the same
code with the hooks its store-ordering test needs: that test runs the store
with controlled waiters — a load and a delete queued inside a save's
update/add window, in a start order established by observation — and
confirms the gate applies them in that order.
The sketch's update-first write and error mapping are the contract's core;
see the [state store guide](state-store-guide.md#ordering) for the ordering
rule.

The stored-session lifecycle, against the store above. The resume half is a
function because a failed store hands its session back to the caller: the
session holds the only copy of the new tokens when the store stays unusable,
and dropping it would lose them; a sign-out whose delete failed needs the
signed-out session to delete the stale entry through it.

```swift
let store = KeychainStateStore(service: "com.example.app")

// After authorization: bind the new state to the entry, then save it. Create
// does not call the store; if the save fails, the session still holds the
// tokens and the save can be retried.
let state = try FfiAuthenticationState.fromJson(serialized: stateJson)
let session = try await FfiStoredSession.create(store: store, key: "account", state: state)
try await session.save()

// What the host should do with the session the resume path hands back. The
// two failure handoffs need different operations, and the session alone
// cannot tell them apart.
enum StoredSessionRecovery {
    // The store failed to save the rotated tokens and the save retry also
    // failed: the session is live and holds the only copy of the new tokens.
    // Retry `save` when the store is usable again (the save does not
    // refresh), then sign out, or discard the tokens and sign in again.
    case saveRetry(FfiStoredSession)

    // Sign-out could not delete the entry and its retry also failed: the
    // session is signed out and the entry may still hold the stale tokens.
    // Retry `signOut` when the store is usable again (the retry deletes the
    // entry), then drop the session.
    case deleteRetry(FfiStoredSession)
}

// On the next launch: restore the entry instead of creating a session, then
// refresh and sign out. Use only one session for one key at a time: this
// path runs after the previous session is gone. Returns what to do with the
// session when the store fails twice in a row: `.saveRetry` when the refresh
// rotated the tokens but neither the save nor its retry stored them (the
// session holds the only copy of the new tokens), `.deleteRetry` when the
// sign-out delete failed and its retry did too (the session is signed out
// and the entry may remain). The host owns the session from there until it
// retries the named operation, or discards the tokens and signs in again.
// It returns nil when there is no entry, and on the paths that finish here,
// where the session is signed out. Restoration does not contact the provider,
// and nil means the user signs in again.
func resumeStoredSession(
    store: KeychainStateStore,
    configuration: FfiServiceConfiguration,
    transport: NativeHttpTransport,
    cancellation: FfiCancellationHandle
) async throws -> StoredSessionRecovery? {
    guard let restored = try await restoreStoredSession(store: store, key: "account") else {
        return nil
    }

    // Refresh saves the rotated state after every success. A refresh that
    // fails leaves the state and the entry unchanged. To cancel the refresh,
    // signal `cancellation` and await the call: once the token response has
    // arrived the provider may have rotated the refresh token, and the
    // library still validates the response and attempts the save even after
    // the signal. The save can fail when the store is unavailable: the entry
    // then keeps the previous state, including a refresh token the provider
    // may have invalidated, and the call throws `RefreshedButNotSaved`. The
    // recovery below handles that case. Cancelling the surrounding Swift
    // task alone does not stop this binding from awaiting the Rust refresh,
    // so the helper can still reach local sign-out.
    do {
        try await restored.refresh(
            configuration: configuration,
            clientId: "native-public-client",
            additionalParameters: [],
            transport: transport,
            cancellation: cancellation
        )
    } catch let error as FfiStoredSessionError {
        guard case .RefreshedButNotSaved = error else { throw error }
        // The refresh succeeded but the store failed to save the new state:
        // the session holds the new tokens, and the stored entry may hold a
        // refresh token the provider has invalidated. Retry the save; it
        // does not refresh again.
        do {
            try await restored.save()
        } catch {
            // The store is still unusable. Hand the session back instead of
            // letting it go out of scope: the caller decides between
            // retrying the save later and discarding the tokens.
            return .saveRetry(restored)
        }
    }

    // Local sign-out deletes the entry. It does not contact the provider: to
    // revoke the tokens or end the provider session, read them from the state
    // first.
    do {
        try await restored.signOut()
        return nil
    } catch {
        // The session is signed out, but the delete failed and the stored
        // entry remains. Retry the delete: the session stays signed out, and
        // calling signOut again finishes the sign-out.
        do {
            try await restored.signOut()
            return nil
        } catch {
            // The store is still unusable. Hand the signed-out session back
            // instead of letting it go out of scope: the entry still holds
            // the stale tokens, and the caller retries signOut when the store
            // is usable again (the retry deletes the entry), then drops the
            // session.
            return .deleteRetry(restored)
        }
    }
}
```

Tests of the store run the conformance check the library ships:

```swift
// Writes made-up values to two keys that start with the prefix, and deletes
// both entries at the end. Use a prefix that no real entry uses. The checks
// cannot show that a store persists its entries, protects them, or keeps
// values out of logs.
try await checkStateStoreConformance(store: store, keyPrefix: "state-store-check-")
```

Use only one session for one key at a time, and create the next session for a
key only when its sign-out has succeeded. The `InMemoryStateStore`
(`newInMemoryStateStore()`) is for tests: it persists and encrypts nothing.

## Refresh

Refresh requires a non-empty refresh token and updates `state` in place only
after a successful response. A session-owned guard shared with the local
sign-out serializes the persistence write: a refresh that outlives sign-out
cannot write the deleted state back, and a failed write releases the guard's
lock instead of deadlocking a later sign-out:

```swift
// Shared with the local sign-out in "End-session and revocation": one lock
// and one flag, so the refresh write and sign-out cannot drift apart.
final class SessionGuard {
    private let lock = NSLock()
    private var signedOut = false

    /// A synchronous critical section that releases the lock even when
    /// `body` throws, so a failed Keychain write cannot deadlock sign-out.
    func withLock<T>(_ body: () throws -> T) rethrows -> T {
        lock.lock()
        defer { lock.unlock() }
        return try body()
    }

    /// Persists the state unless the session has been signed out: the flag
    /// check and the write run under one lock hold.
    func persistState(_ stateJson: String, account: String) throws {
        try withLock {
            guard !signedOut else { return }
            try saveState(stateJson, account: account)
        }
    }

    /// Local sign-out sets the flag under the same lock, so a suspended
    /// refresh write cannot write the deleted state back.
    func markSignedOut() {
        withLock { signedOut = true }
    }
}

let session = SessionGuard()

try await state.refresh(
    configuration: configuration,
    clientId: "native-public-client",
    additionalParameters: [],
    transport: transport,
    cancellation: FfiCancellationHandle()
)

// Refresh tokens may rotate; persist the updated complete state. Serialize
// the state outside the lock — `toJson` is a core request, and the lock
// must not be held across it.
let stateJson = try await state.toJson()
try session.persistState(stateJson, account: "native-oidc/state")
```

On failure or cancellation the local previous state is unchanged, which does
not guarantee that the server still accepts its tokens. See
[Save, restore, and refresh](user-guide.md#save-restore-and-refresh) for
`invalid_grant` handling and the refresh/logout serialization rule.

## End-session and revocation

The authorization adapters have **no** logout method. Provider logout uses the
UniFFI end-session API, and the host manages the browser and any post-logout
callback:

```swift
// Register the app's post-logout redirect with the provider; a random state
// is then generated and validated on return.
let endSession = try beginEndSession(
    configuration: configuration, // requires an end-session endpoint
    options: FfiEndSessionOptions(
        clientId: "native-public-client",
        idTokenHint: await state.tokenResponse().idToken,
        postLogoutRedirectUri: "https://your-app.example/oidc/post-logout"
    )
)

let logoutURL = URL(string: endSession.endSessionUrl())!
// Open `logoutURL` in the external browser: ASWebAuthenticationSession on
// iOS/iPadOS, NSWorkspace on macOS. Retain the prepared `endSession` until
// the callback returns.
// When the provider returns the app to the registered redirect, validate the
// callback it carried:
do {
    let response = try endSession.parseRedirect(redirectUri: callbackURL.absoluteString)
    // `response.state` matched the generated state; the provider completed
    // the logout.
} catch {
    // The callback did not validate (missing or mismatched state): report
    // the provider logout as unverified.
}
```

With `postLogoutRedirectUri: nil` there is no callback to validate: opening
the browser is not confirmation that the provider completed logout.

Token revocation requests invalidation of the supplied token. HTTP 200
completes the operation even for an already-invalid token; it does not delete
local state, and failure does not confirm remote invalidation:

```swift
try await revoke(
    configuration: configuration, // requires a revocation endpoint
    clientId: "native-public-client",
    token: tokens.refreshToken ?? tokens.accessToken,
    tokenTypeHint: tokens.refreshToken != nil ? "refresh_token" : "access_token",
    transport: transport,
    cancellation: FfiCancellationHandle()
)
```

Local sign-out is independent of both. Mark the session signed out in the
guard shared with the refresh write, then clear the stored state and drop
in-memory references, and run it even if provider cleanup fails or is
cancelled. Check the deletion status and surface a failure: a deletion that
is not verified as completed must not be reported as a completed sign-out.

```swift
session.markSignedOut()

let query: [CFString: Any] = [
    kSecClass: kSecClassGenericPassword,
    kSecAttrService: "com.example.app",
    kSecAttrAccount: "native-oidc/state",
]
switch SecItemDelete(query as CFDictionary) {
case errSecSuccess, errSecItemNotFound:
    break
case let status:
    throw StateStorageError.delete(status)
}
```

See
[Logout, revocation, and local deletion](user-guide.md#logout-revocation-and-local-deletion).

## Dynamic registration

```swift
let registered = try await registerPublicClient(
    configuration: configuration, // requires a registration endpoint
    options: FfiRegistrationOptions(
        // The platform redirects from the options example above: the HTTPS
        // associated domain for iOS/iPadOS and the loopback template for
        // macOS. Register the ones the client supports.
        redirectUris: [
            "https://your-app.example/oidc/callback",
            "http://127.0.0.1/oauth/callback",
        ],
        clientName: "Example App",
        initialAccessToken: nil // only for a protected registration endpoint
    ),
    transport: transport,
    cancellation: FfiCancellationHandle()
)
let clientId = registered.clientId
```

## Cancellation and errors

`cancel()` on the adapter or cancellation of the surrounding Swift task stops
active work where supported; it cannot undo a request the provider already
processed. Handles are shared signals and the host owns the timeout policy
for waiting on the user. There is one library-owned timeout: every HTTP
request through `URLSessionNativeHttpTransport` is bounded by a 60-second
overall deadline, from dispatch through reading the complete response body.
A response that does not complete within the deadline fails with
`FfiError.TransportFailure` (the request is not retried); a host
cancellation before the deadline returns `FfiError.Cancelled`. A custom
transport keeps control of its own timeouts. See
[Cancellation, timeouts, and errors](user-guide.md#cancellation-timeouts-and-errors).

Closing the browser from inside is not a library action, and the result
differs by platform. On iOS/iPadOS the operating system delivers a close
notification, and `authorize` returns it as `FfiError.Cancelled`, the same
result as an explicit `cancel()`. On macOS there is no close notification:
a closed browser window leaves the loopback wait running, so the host ends
it with `cancel()` or by cancelling the surrounding task.

Direct UniFFI operations throw the `FfiError` cases:

| Failure | `FfiError` case |
| --- | --- |
| Caller input | `InvalidInput` |
| Invalid protocol response or ID Token | `InvalidResponse` |
| Provider rejection | `AuthorizationServer(code, description)` |
| Registration rejected | `ClientRegistrationServer(code, description)` |
| Unexpected HTTP status | `HttpStatus(status)` |
| Transport failure | `TransportFailure` |
| Cancellation | `Cancelled` |
| Clock / randomness | `Clock`, `Randomness` |
| Internal | `Internal` |

The adapters additionally throw their platform errors:
`IOSAuthorizationAdapterError` (session already running, session could not
start, invalid authorization URL, invalid callback URL, missing callback) and
`MacOSAuthorizationAdapterError` (session already running, browser could not
be opened, invalid authorization URL, invalid loopback redirect, malformed
loopback request). Present provider descriptions as untrusted diagnostic text,
and apply host retry policy to transient failures rather than validation
errors.

### Logging

The library writes no logs. The string forms of the generated values that
carry secrets or provider text are redacted:

- `FfiTokenResponse`, `FfiEndSessionOptions`, and `FfiRegistrationOptions`:
  `print`, `debugPrint`, string interpolation, `description`, and
  `debugDescription` show each token, the ID Token hint, and the initial
  access token as its length (`<redacted, N chars>`), and `additional_parameters`
  by name only.
- `FfiError`: `description`, `debugDescription`, `errorDescription`, and
  `localizedDescription` include the provider's error `code` and any
  transport text, but not the provider `description`. The conformances
  come from `FfiErrorStringForms.swift`, which ships with the package.

`dump` and `Mirror` still reflect over the stored fields and print every
value, and the fields themselves hold the values.

The URL returned by `endSessionUrl()` carries the ID Token hint as the
`id_token_hint` query parameter, so do not log the logout URL either. Do not
log these values, state JSON, or a custom transport's request and response
bodies. Log the `FfiError` case or the adapter error instead, the
`status` of `HttpStatus`, and if needed the provider's `code` as escaped,
length-limited untrusted text. See [Logging](user-guide.md#logging) for every
surface.

## Objective-C interoperability

Objective-C applications have no library-provided entry point: UniFFI generates
Swift bindings only, so hosts wrap the Swift API in a small `@objc` class that
runs the async work in a Swift task. The wrapper is where main-thread hops and
lifecycle handling belong:

- The adapter initializers take **platform configuration only**:
  `IOSAuthorizationAdapter` takes a presentation context provider (plus the
  optional ephemeral-session flag), and `MacOSAuthorizationAdapter` takes an
  optional browser-opening closure. Service configuration, options, and the
  transport are supplied to `authorize(configuration:options:transport:)`.
- `NativeHttpTransport` is a callback interface, not a concrete type — supply
  the shipped `URLSessionNativeHttpTransport`.
- `FfiAuthenticationState` is a Swift class invisible to Objective-C. Pass the
  state across the boundary as the JSON from `toJson()`, and restore it in
  Swift with `FfiAuthenticationState.fromJson(serialized:)` when a later
  operation needs it.
- Both adapters are `@MainActor`. A `@objc` entry point on a `@MainActor`
  class traps when called off the main thread, so call the wrapper from the
  main thread.
- Discovery is a core request, not an adapter operation: `cancel()` on the
  adapter alone would not stop a suspended discovery, and the task would
  still open the browser when it resumes. The wrapper therefore retains the
  discovery cancellation handle and the task, signals both from `cancel()`,
  and checks for cancellation before starting the adapter.
- The wrapper claims a single in-flight slot before discovery starts. A
  second `authorize` call while an operation is in flight fails with
  `AuthorizationInProgress` instead of replacing the first operation's task
  and handle, which would leave its discovery un-cancellable and let it open
  the browser when it resumes. `cancel()` keeps the slot claimed until the
  cancelled operation finishes unwinding, so a retry right after a `cancel()`
  is rejected rather than racing the still-busy adapter; the slot is
  released when the operation ends, before its completion handler runs, so a
  retry issued directly from the completion can claim it.
- A cancellation that lands after the operation has already succeeded —
  while the task is still serializing the state for the completion — cannot
  be undone: the generated `toJson()` has no task-cancellation handler, so
  the completion can still report the serialized state. A host that cancelled
  in that window should treat the report as a completed sign-in it chose to
  abandon.

### iOS/iPadOS wrapper

```swift
import AuthenticationServices
import NativeOIDC

/// Supplies the presentation anchor for the authentication session.
final class PresentationProvider: NSObject,
    ASWebAuthenticationPresentationContextProviding {
    func presentationAnchor(
        for session: ASWebAuthenticationSession
    ) -> ASPresentationAnchor {
        UIApplication.shared.connectedScenes
            .compactMap { $0 as? UIWindowScene }
            .flatMap(\.windows)
            .first(where: \.isKeyWindow) ?? ASPresentationAnchor()
    }
}

/// An `authorize` call was rejected because an operation is already in
/// flight.
struct AuthorizationInProgress: Error {}

@MainActor
@objc public final class NativeOIDCService: NSObject {
    private let adapter: IOSAuthorizationAdapter
    private var activeCancellation: FfiCancellationHandle?
    private var activeTask: Task<Void, Never>?
    // Bumped for every claimed operation, so a superseded task cannot
    // release a slot that a newer operation owns.
    private var inFlightGeneration = 0

    @objc public override init() {
        self.adapter = IOSAuthorizationAdapter(
            presentationContextProvider: PresentationProvider(),
            prefersEphemeralWebBrowserSession: false
        )
        super.init()
    }

    /// Runs authorization in the system browser session. The completion
    /// handler reports the serialized state JSON (or `nil`) and any error.
    /// A call that arrives while an operation is in flight reports
    /// `AuthorizationInProgress` — including one that arrives right after a
    /// `cancel()`, while the cancelled operation is still unwinding. A
    /// cancellation that lands while the task is serializing the
    /// already-exchanged state is not undone — the generated `toJson()` has
    /// no task-cancellation handler — so the completion can still report
    /// the state.
    @objc public func authorize(
        issuer: String,
        clientId: String,
        redirectUri: String,
        scopes: [String],
        completion: @escaping @Sendable (String?, Error?) -> Void
    ) {
        // Claim the single in-flight slot before discovery starts: a second
        // call must be rejected here, not replace the first operation's task
        // and handle, which would leave its discovery un-cancellable.
        guard activeTask == nil else {
            completion(nil, AuthorizationInProgress())
            return
        }
        inFlightGeneration += 1
        let generation = inFlightGeneration
        let transport = URLSessionNativeHttpTransport()
        let cancellation = FfiCancellationHandle()
        let task = Task { @MainActor in
            // Release the slot before calling the completion handler, so a
            // host that retries directly from the completion can claim it.
            // The generation gate keeps a superseded task from releasing a
            // slot a newer operation owns.
            do {
                let configuration = try await FfiServiceConfiguration.discover(
                    issuer: issuer,
                    transport: transport,
                    cancellation: cancellation
                )
                // A cancel that lands between discovery and the adapter must
                // not start the session either.
                guard !cancellation.isCancelled() else {
                    throw FfiError.Cancelled
                }
                let options = FfiAuthorizationOptions(
                    clientId: clientId,
                    redirectUri: redirectUri,
                    scopes: scopes,
                    additionalParameters: [],
                    additionalTokenParameters: []
                )
                let state = try await adapter.authorize(
                    configuration: configuration,
                    options: options,
                    transport: transport
                )
                let stateJson = try await state.toJson()
                if inFlightGeneration == generation {
                    activeTask = nil
                    activeCancellation = nil
                }
                completion(stateJson, nil)
            } catch {
                if inFlightGeneration == generation {
                    activeTask = nil
                    activeCancellation = nil
                }
                completion(nil, error)
            }
        }
        activeCancellation = cancellation
        activeTask = task
    }

    /// Cancels the active browser session, any in-flight core request, and a
    /// suspended discovery request alike. The in-flight slot stays claimed
    /// until the cancelled operation finishes unwinding — the adapter may
    /// still be busy — so a retry right after a `cancel()` is rejected rather
    /// than racing it; the slot is released when the operation ends.
    @objc public func cancel() {
        adapter.cancel()
        activeCancellation?.cancel()
        activeTask?.cancel()
    }
}
```

### macOS wrapper

```swift
import AppKit
import NativeOIDC

/// An `authorize` call was rejected because an operation is already in
/// flight.
struct AuthorizationInProgress: Error {}

@MainActor
@objc public final class NativeOIDCService: NSObject {
    private let adapter: MacOSAuthorizationAdapter
    private var activeCancellation: FfiCancellationHandle?
    private var activeTask: Task<Void, Never>?
    // Bumped for every claimed operation, so a superseded task cannot
    // release a slot that a newer operation owns.
    private var inFlightGeneration = 0

    @objc public override init() {
        // The default closure opens the URL in the default browser.
        self.adapter = MacOSAuthorizationAdapter()
        super.init()
    }

    /// Binds the loopback listener and opens the external browser. The
    /// completion handler reports the serialized state JSON (or `nil`) and
    /// any error. A call that arrives while an operation is in flight reports
    /// `AuthorizationInProgress` — including one that arrives right after a
    /// `cancel()`, while the cancelled operation is still unwinding. A
    /// cancellation that lands while the task is serializing the
    /// already-exchanged state is not undone — the generated `toJson()` has
    /// no task-cancellation handler — so the completion can still report
    /// the state.
    @objc public func authorize(
        issuer: String,
        clientId: String,
        redirectUri: String,
        scopes: [String],
        completion: @escaping @Sendable (String?, Error?) -> Void
    ) {
        // Claim the single in-flight slot before discovery starts: a second
        // call must be rejected here, not replace the first operation's task
        // and handle, which would leave its discovery un-cancellable.
        guard activeTask == nil else {
            completion(nil, AuthorizationInProgress())
            return
        }
        inFlightGeneration += 1
        let generation = inFlightGeneration
        let transport = URLSessionNativeHttpTransport()
        let cancellation = FfiCancellationHandle()
        let task = Task { @MainActor in
            // Release the slot before calling the completion handler, so a
            // host that retries directly from the completion can claim it.
            // The generation gate keeps a superseded task from releasing a
            // slot a newer operation owns.
            do {
                let configuration = try await FfiServiceConfiguration.discover(
                    issuer: issuer,
                    transport: transport,
                    cancellation: cancellation
                )
                // A cancel that lands between discovery and the adapter must
                // not start the listener either.
                guard !cancellation.isCancelled() else {
                    throw FfiError.Cancelled
                }
                let options = FfiAuthorizationOptions(
                    clientId: clientId,
                    redirectUri: redirectUri,
                    scopes: scopes,
                    additionalParameters: [],
                    additionalTokenParameters: []
                )
                let state = try await adapter.authorize(
                    configuration: configuration,
                    options: options,
                    transport: transport
                )
                let stateJson = try await state.toJson()
                if inFlightGeneration == generation {
                    activeTask = nil
                    activeCancellation = nil
                }
                completion(stateJson, nil)
            } catch {
                if inFlightGeneration == generation {
                    activeTask = nil
                    activeCancellation = nil
                }
                completion(nil, error)
            }
        }
        activeCancellation = cancellation
        activeTask = task
    }

    /// Cancels the active browser session, any in-flight core request, and a
    /// suspended discovery request alike. The in-flight slot stays claimed
    /// until the cancelled operation finishes unwinding — the adapter may
    /// still be busy — so a retry right after a `cancel()` is rejected rather
    /// than racing it; the slot is released when the operation ends.
    @objc public func cancel() {
        adapter.cancel()
        activeCancellation?.cancel()
        activeTask?.cancel()
    }
}
```

## Example verification

The Swift examples in this guide are exercised at the following scope:

- **Build**: the examples are mirrored in the Apple release consumer app
  (`native/consumer-smoke/apple`, with the per-platform halves in
  `GuideExamplesMacOS.swift` and `GuideExamplesIOS.swift`).
  `scripts/check-apple-release-consumer.sh` compiles the mirror against the
  release archive's generated bindings, adapters, and XCFramework — the
  distributed artifacts, not the module sources — for a macOS host (which it
  then runs) and for the iOS simulator (linked). The release simulator slice
  is arm64-only (as in the published `v0.8.0`), so the iOS build excludes
  `x86_64`.
- **Runtime**: the macOS host runs the representative state-update,
  cancellation, and error branches the examples rely on (#85): a scripted
  refresh that updates the state in place and round-trips it through JSON, an
  in-flight discovery ended by cancellation, a provider-rejected refresh,
  malformed stored state, the post-logout callback with a registered redirect
  (a matching state validates, a mismatched one fails; both through the
  prepared-session lifecycle entry points), the Keychain sketch (run under a
  dedicated per-run service, so the check never touches a `com.example.app`
  record saved while trying the guide; a second save under one account
  replaces the existing record, a successful sign-out deletion leaves the
  record reported as missing, and a scripted unexpected `SecItemDelete`
  status surfaces as `.delete` through the normal sign-out entry point), the
  refresh/sign-out guard (a refresh held on an active session is signed out
  once while suspended, then released, and its write is suppressed; a failing
  write injected through the guard's `persistState` leaves a sign-out through
  its normal entry point free to complete), and the authorization lifecycle (two overlapping authorizations:
  the second is rejected; after a cancellation while the first discovery is in
  flight, an immediate retry is rejected while the slot stays claimed, a retry
  issued from the completion — inline on the main actor, not through a task
  hop — is accepted, the first ends cancelled, and the slot is released when
  the operation ends; a scripted success flow in which a cancellation lands as
  the task enters the final serialization still reports the serialized state,
  because the generated `toJson()` has no task-cancellation handler). The
  store-backed state example runs the same way: the Keychain example store
  (the guide's sketch adapted to the store contract, with its serialization
  gate and cancellation check) passes the library's conformance check, and the
  stored-session lifecycle — save after authorization, restore, refresh
  re-saving the rotated state, and local sign-out deleting the entry — runs
  against it under a dedicated per-run service. The resume path's two
  persistent failure sequences run against it the same way, directly on the
  session: a refresh whose save fails leaves the session holding the new
  tokens (`RefreshedButNotSaved`) and the entry unchanged, and a save retry
  on the usable store stores them; a sign-out whose delete and delete retry
  both fail leaves the session signed out and the entry in place, and its
  retried sign-out deletes the entry once the store is usable again. The
  fixtures call the session API directly; the guide helper's handoff —
  returning the session to the host instead of letting it go out of scope —
  is host code the fixtures do not execute.
  The
  authorization, callback-exchange, and cancellation paths are additionally
  exercised by the repository's Swift test suite
  (`SwiftTests/NativeOIDCTests`, a macOS loopback flow against a local mock
  provider; `swift test` at `v0.8.0` ran 44 tests with 0
  failures) and by the consumer app (see [Release consumer
  validation](../README.md#release-consumer-validation)). The refresh,
  end-session, revocation, and registration examples are not executed against
  a real IdP or on real devices, consistent with the repository's
  [live IdP interoperability](live-idp-interoperability.md) policy.
- **v0.12.0**: the `swift test` count above is for `v0.8.0`. The published
  v0.9.0 results (release consumer validation and the real system-browser
  check) are recorded in the release tracking issue
  [#241](https://github.com/ProjectFlora/NativeOIDC/issues/241), the
  v0.10.0 results in
  [#273](https://github.com/ProjectFlora/NativeOIDC/issues/273), the
  v0.11.0 results in
  [#380](https://github.com/ProjectFlora/NativeOIDC/issues/380), and the
  v0.12.0 results will be recorded in
  [#389](https://github.com/ProjectFlora/NativeOIDC/issues/389).

### Example verification commands

From a checkout that includes the consumer app, against a downloaded and
checksum-verified release archive:

```sh
scripts/check-apple-release-consumer.sh dist/NativeOIDC-Apple-0.12.0.zip
```

From a checkout at tag `v0.12.0`:

```sh
# Package build for macOS, including the generated API and both adapters.
swift build -c release

# macOS loopback authorization flow against a local mock provider.
swift test

# iOS simulator build of the package (arm64-only published slice).
xcodebuild -scheme NativeOIDC -destination 'generic/platform=iOS Simulator' \
    EXCLUDED_ARCHS=x86_64 build
```

## Apple adapter notes

See the [Apple adapter notes](../README.md#apple-adapters) for callback
behavior, cancellation, and native HTTP transport requirements.
