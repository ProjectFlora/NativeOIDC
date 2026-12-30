import Foundation
import Security

// Compile-time mirror of the platform-neutral examples in
// docs/swift-guide.md: transport and cancellation, service configuration
// (discovered and explicit), authorization options, secure state persistence,
// refresh, end-session, revocation, dynamic registration, and error handling.
// scripts/check-apple-release-consumer.sh compiles the release archive's
// generated bindings and shipped sources as files alongside this one, so the
// guide examples are exercised against the distributed artifacts without an
// `import NativeOIDC` (SPM users keep that import in the guide itself).
//
// The per-platform halves (the authorization adapters, the Objective-C
// wrappers) live in GuideExamplesMacOS.swift and GuideExamplesIOS.swift.

// MARK: - Guide examples

/// The guide's "Configuration, transport, and callbacks" snippet.
func guideTransportAndCancellation()
  -> (transport: URLSessionNativeHttpTransport,
      cancellation: FfiCancellationHandle)
{
  // URLSession-based transport: returns HTTP redirects without following them
  // and disables HTTP caching so the Rust core controls JWKS freshness.
  let transport = URLSessionNativeHttpTransport()

  // Shared cancellation signal; create one per operation.
  let cancellation = FfiCancellationHandle()
  return (transport, cancellation)
}

/// The guide's discovered-configuration example.
func guideDiscoveredConfiguration(
  transport: URLSessionNativeHttpTransport,
  cancellation: FfiCancellationHandle
) async throws -> FfiServiceConfiguration {
  // Fetches and validates the OIDC discovery document.
  let configuration = try await FfiServiceConfiguration.discover(
    issuer: "https://your-idp.example",
    transport: transport,
    cancellation: cancellation
  )
  return configuration
}

/// The guide's explicit-configuration example, including the optional
/// endpoints that the end-session, revocation, and registration examples
/// require.
func guideExplicitConfiguration() throws -> FfiServiceConfiguration {
  let configuration = try FfiServiceConfiguration(
    authorizationEndpoint: "https://your-idp.example/authorize",
    tokenEndpoint: "https://your-idp.example/token"
  )
  .withIdTokenValidation(
    issuer: "https://your-idp.example",
    jwksUri: "https://your-idp.example/jwks"
  )
  // Optional endpoints are added the same way; each must be supported by the
  // provider before the operation that uses it.
  return try configuration
    .withEndSessionEndpoint(endpoint: "https://your-idp.example/session/end")
    .withRevocationEndpoint(endpoint: "https://your-idp.example/revoke")
    .withRegistrationEndpoint(endpoint: "https://your-idp.example/register")
}

/// The guide's signed-in user example.
struct GuideAccountKey: Hashable {
  // The exact UTF-8 bytes of iss and sub.
  let issuer: [UInt8]
  let subject: [UInt8]
}

func guideAccountKey(for state: FfiAuthenticationState) async -> GuideAccountKey? {
  guard let claims = await state.idTokenClaims() else { return nil }
  return GuideAccountKey(issuer: Array(claims.iss.utf8), subject: Array(claims.sub.utf8))
}

/// The guide's UserInfo subject check.
func guideUserInfoSubjectMatches(_ userinfoSubject: String, idTokenSubject: String) -> Bool {
  userinfoSubject.utf8.elementsEqual(idTokenSubject.utf8)
}

/// The guide's authorization-options example.
func guideAuthorizationOptions() -> FfiAuthorizationOptions {
  // The redirect must be the one for the platform the adapter runs on: the
  // macOS adapter requires the loopback template and rejects anything else,
  // while iOS/iPadOS uses the HTTPS associated domain.
  #if os(macOS)
    let redirectUri = "http://127.0.0.1/oauth/callback"
  #else
    let redirectUri = "https://your-app.example/oidc/callback"
  #endif
  return FfiAuthorizationOptions(
    clientId: "native-public-client",
    // Must exactly match the redirect registered with the provider.
    redirectUri: redirectUri,
    scopes: ["openid", "profile"],
    // Optional pass-through for the authorization request and token exchange.
    additionalParameters: [FfiParameter(name: "prompt", value: "consent")],
    additionalTokenParameters: []
  )
}

// Internal seams: the guide's Keychain sketch uses the fixed service
// "com.example.app" and calls `SecItemDelete` directly. The checks run the
// sketch under a dedicated per-run service, so they never read, replace, or
// delete a record a developer saved while trying the guide, and substitute a
// scripted deletion status to reach the failure branch through sign-out.
nonisolated(unsafe) var guideKeychainService = "com.example.app"
nonisolated(unsafe) var guideKeychainDelete: (CFDictionary) -> OSStatus = SecItemDelete

// Internal seam: the store-ordering check holds open the window between a
// save's failed update and its fallback add, to place a load and a delete
// inside it. Production runs leave it nil, so no operation ever suspends
// inside the store's critical section outside this check.
nonisolated(unsafe) var guideKeychainStoreAfterUpdate: ((OSStatus) async -> Void)?

// Internal seam: the restored-session save-failure check scripts the store's
// save to report a failure instead of writing it. The failure happens before
// the first Keychain mutation, like a store that is already unusable.
// Production runs leave it nil, so no save ever fails here.
nonisolated(unsafe) var guideKeychainStoreFailSave: (() -> Bool)?

// Internal seam: the restored-session delete-failure check scripts the store's
// delete to report a failure instead of deleting it. The failure happens
// before the Keychain mutation, like a store that is already unusable.
// Production runs leave it nil, so no delete ever fails here.
nonisolated(unsafe) var guideKeychainStoreFailDelete: (() -> Bool)?

/// The guide's Keychain persistence sketch.
enum GuideStateStorageError: Error {
  case update(OSStatus)
  case add(OSStatus)
  case delete(OSStatus)
  case read(OSStatus)
  case missing
}

func guideSaveState(_ json: String, account: String) throws {
  let query: [CFString: Any] = [
    kSecClass: kSecClassGenericPassword,
    kSecAttrService: guideKeychainService,
    kSecAttrAccount: account,
  ]

  // Update the existing item in place, and only add when it does not exist:
  // deleting first would lose the previous session if the write fails
  // partway through. The update dictionary carries only the value being
  // replaced — `SecItemUpdate` copies the attributes it is given, so the
  // identifying attributes stay out of it.
  let update: [CFString: Any] = [kSecValueData: Data(json.utf8)]
  switch SecItemUpdate(query as CFDictionary, update as CFDictionary) {
  case errSecSuccess:
    return
  case errSecItemNotFound:
    break // No item yet: fall through to add.
  case let status:
    throw GuideStateStorageError.update(status)
  }
  var attributes = query
  attributes[kSecValueData] = Data(json.utf8)
  let status = SecItemAdd(attributes as CFDictionary, nil)
  guard status == errSecSuccess else { throw GuideStateStorageError.add(status) }
}

func guideLoadState(account: String) throws -> String {
  let query: [CFString: Any] = [
    kSecClass: kSecClassGenericPassword,
    kSecAttrService: guideKeychainService,
    kSecAttrAccount: account,
    kSecReturnData: true,
    kSecMatchLimit: kSecMatchLimitOne,
  ]
  var item: CFTypeRef?
  let status = SecItemCopyMatching(query as CFDictionary, &item)
  guard status == errSecSuccess, let data = item as? Data else {
    // Distinguish an absent record (first launch, or after sign-out) from a
    // storage failure: only errSecItemNotFound means there is no state to
    // restore.
    if status == errSecItemNotFound {
      throw GuideStateStorageError.missing
    }
    throw GuideStateStorageError.read(status)
  }
  return String(decoding: data, as: UTF8.self)
}

/// The guide's local sign-out deletion of the stored state.
func guideDeleteState(account: String) throws {
  let query: [CFString: Any] = [
    kSecClass: kSecClassGenericPassword,
    kSecAttrService: guideKeychainService,
    kSecAttrAccount: account,
  ]
  // Accept only the two expected outcomes — the record deleted, or already
  // gone — and surface any other status: a failed deletion must not be
  // reported as a completed sign-out.
  switch guideKeychainDelete(query as CFDictionary) {
  case errSecSuccess, errSecItemNotFound:
    return
  case let status:
    throw GuideStateStorageError.delete(status)
  }
}

/// The guide's "Secure state persistence" round trip.
func guidePersistState(_ state: FfiAuthenticationState) async throws -> FfiAuthenticationState {
  // After authorization: serialize the complete state, then store it.
  let stateJson = try await state.toJson()
  try guideSaveState(stateJson, account: "native-oidc/state")

  // On the next launch: restore it before any operation that needs the state.
  return try FfiAuthenticationState.fromJson(
    serialized: try guideLoadState(account: "native-oidc/state")
  )
}

/// Hands the store's critical section to one operation at a time and
/// suspends the others, so the store contract's ordering guarantee holds:
/// calls for one key take effect in the order they start. The Keychain calls
/// themselves are synchronous; the test-only hook in `save` is the one
/// suspension inside a critical section, and production runs never set it.
private final class GuideKeychainStoreGate: @unchecked Sendable {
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
        waiters.append(continuation)
      }
      lock.unlock()
      if admitted {
        continuation.resume()
      }
    }
    defer {
      self.handOff()
    }
    return try await body()
  }

  // The critical section runs in this synchronous helper: NSLock is
  // unavailable from async contexts directly. Handing the section to the
  // next waiter keeps it occupied: a delete that started inside a save's
  // update/add sequence waits for the save to finish instead of racing it.
  private func handOff() {
    lock.lock()
    let next = waiters.isEmpty ? nil : waiters.removeFirst()
    if next == nil {
      busy = false
    }
    lock.unlock()
    next?.resume()
  }

  /// The number of operations queued behind the critical section. The
  /// store-ordering check reads this to establish the admission order of its
  /// contenders by observation; production runs never read it.
  var queuedOperations: Int {
    lock.lock()
    defer { lock.unlock() }
    return waiters.count
  }
}

/// The guide's Keychain persistence, adapted to the store contract the
/// library calls: one generic-password item per `key` under the store's
/// service, an update-first write so a failed write cannot lose the previous
/// session, a missing entry as a normal `nil`, and any other status as
/// `.Other`, so the stored value never rides in an error.
final class GuideKeychainStateStore: NativeAuthenticationStateStore, @unchecked Sendable {
  let service: String

  init(service: String) {
    self.service = service
  }

  // The store contract requires calls for one key to take effect in the order
  // they start, so the save's update/add sequence, the deletes, and the reads
  // run one at a time under this gate: a delete that starts while the update
  // has failed and the fallback add has not run takes effect after the add,
  // the add cannot resurrect the deleted state, and a load cannot observe the
  // pre-add state of a save it started after.
  private let gate = GuideKeychainStoreGate()

  // Internal seam: the store-ordering check waits for its load and delete
  // contenders to queue on the gate before it releases the save, so the
  // admission order is established by observation instead of task scheduling.
  // Production runs never read this.
  var queuedOperations: Int { gate.queuedOperations }

  private func query(for key: String) -> [CFString: Any] {
    [
      kSecClass: kSecClassGenericPassword,
      kSecAttrService: service,
      kSecAttrAccount: key,
    ]
  }

  func load(key: String) async throws -> String? {
    // The read takes effect in the order it starts like every other call, so
    // it runs under the same gate: a load that starts while a save sits
    // between its failed update and the fallback add waits for the save
    // instead of observing the pre-add state, and cannot read stale state
    // ahead of a queued delete.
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
        // An absent record is a normal result, not an error.
        return nil
      default:
        throw FfiStoreError.Other
      }
    }
  }

  func save(key: String, serializedState: String) async throws {
    try await gate.run {
      // When the caller abandons a save, the bridge sets this task's
      // cancellation flag, and the delete that follows is dispatched after the
      // drop. Checking cancellation inside the gate, before the first Keychain
      // mutation, keeps an abandoned save that reaches the store late from
      // recreating the entry the delete already removed: the call takes effect
      // nowhere, so the delete's effect stays. The check sits inside the gate
      // on purpose — outside it, a save could pass the check, queue behind the
      // delete, and mutate after it.
      try Task.checkCancellation()
      if let failSave = guideKeychainStoreFailSave, failSave() {
        // Internal seam: the save-failure check scripts a store failure
        // before the first mutation.
        throw FfiStoreError.Other
      }
      // Update the existing item in place, and only add when it does not exist:
      // deleting first would lose the previous session if the write fails
      // partway through. The update dictionary carries only the value being
      // replaced, so the identifying attributes stay out of it. The whole
      // sequence runs inside the gate, so a delete started inside it takes
      // effect after the add instead of being resurrected by it.
      let update: [CFString: Any] = [kSecValueData: Data(serializedState.utf8)]
      var status = SecItemUpdate(query(for: key) as CFDictionary, update as CFDictionary)
      if let hook = guideKeychainStoreAfterUpdate {
        // Internal seam: the ordering check holds the window between the
        // failed update and the fallback add open.
        await hook(status)
      }
      if status == errSecItemNotFound {
        var attributes = query(for: key)
        attributes[kSecValueData] = Data(serializedState.utf8)
        status = SecItemAdd(attributes as CFDictionary, nil)
      }
      guard status == errSecSuccess else { throw FfiStoreError.Other }
    }
  }

  func delete(key: String) async throws {
    // Accept only the two expected outcomes — the record deleted, or already
    // gone — and surface any other status: a failed deletion must not be
    // reported as a completed sign-out.
    try await gate.run {
      if let failDelete = guideKeychainStoreFailDelete, failDelete() {
        // Internal seam: the delete-failure check scripts a store failure
        // before the Keychain mutation.
        throw FfiStoreError.Other
      }
      switch SecItemDelete(query(for: key) as CFDictionary) {
      case errSecSuccess, errSecItemNotFound:
        return
      default:
        throw FfiStoreError.Other
      }
    }
  }
}

/// The session guard the guide's refresh write and local sign-out share:
/// one lock and one flag, so the two cannot drift apart.
final class GuideSessionGuard {
  private let lock = NSLock()
  private var signedOut = false

  /// A synchronous critical section that releases the lock even when
  /// `body` throws, so a failed Keychain write cannot deadlock sign-out.
  func withLock<T>(_ body: () throws -> T) rethrows -> T {
    lock.lock()
    defer { lock.unlock() }
    return try body()
  }

  var isSignedOut: Bool {
    withLock { signedOut }
  }

  // Internal seam: the guide's guard writes through the Keychain sketch; the
  // checks substitute a scripted write while keeping the same flag check and
  // lock path.
  var save: ((_ stateJson: String, _ account: String) throws -> Void)?

  /// Persists the state unless the session has been signed out: the flag
  /// check and the write run under one lock hold.
  func persistState(_ stateJson: String, account: String) throws {
    try withLock {
      guard !signedOut else { return }
      if let save {
        try save(stateJson, account)
      } else {
        try guideSaveState(stateJson, account: account)
      }
    }
  }

  /// Local sign-out sets the flag under the same lock, so a suspended
  /// refresh write cannot write the deleted state back.
  func markSignedOut() {
    withLock { signedOut = true }
  }
}

/// The guide's local sign-out: mark the session signed out in the shared
/// guard, then clear the stored state, checking the deletion status.
func guideSignOut(session: GuideSessionGuard) throws {
  session.markSignedOut()
  try guideDeleteState(account: "native-oidc/state")
}

/// The guide's refresh example, including re-persistence of the updated
/// complete state through the session guard shared with the guide's local
/// sign-out.
///
/// Internal seam (the guide's snippet uses `URLSessionNativeHttpTransport`):
/// the checks substitute a scripted transport while exercising the same
/// refresh-and-guard path.
func guideRefresh(
  _ state: FfiAuthenticationState,
  configuration: FfiServiceConfiguration,
  transport: any NativeHttpTransport,
  session: GuideSessionGuard
) async throws {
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
}

/// The guide's end-session example: the prepared session retained across
/// browser presentation. Returns the logout URL together with the session
/// that generated its state: validating the callback needs the original
/// session, and recreating it would generate a different state.
struct GuidePreparedEndSession {
  let logoutURL: URL
  let endSession: FfiEndSessionSession
}

func guidePrepareEndSession(
  _ state: FfiAuthenticationState,
  configuration: FfiServiceConfiguration
) async throws -> GuidePreparedEndSession {
  // Register the app's post-logout redirect with the provider; a random
  // state is then generated and validated on return.
  let endSession = try beginEndSession(
    configuration: configuration, // requires an end-session endpoint
    options: FfiEndSessionOptions(
      clientId: "native-public-client",
      idTokenHint: await state.tokenResponse().idToken,
      // Must exactly match the post-logout redirect registered with the
      // provider; a random state is validated on return.
      postLogoutRedirectUri: "https://your-app.example/oidc/post-logout"
    )
  )

  let logoutURL = URL(string: endSession.endSessionUrl())!
  precondition(
    logoutURL.scheme == "https",
    "the end-session URL must be the HTTPS end-session endpoint"
  )

  // Open `logoutURL` in the external browser, and retain the prepared
  // session until the callback returns.
  return GuidePreparedEndSession(logoutURL: logoutURL, endSession: endSession)
}

/// The guide's callback validation: when the provider returns the app to the
/// registered redirect, validate the callback it carried with the retained
/// session.
func guideValidateEndSessionRedirect(
  _ prepared: GuidePreparedEndSession,
  callbackURL: URL
) throws -> FfiEndSessionResponse {
  try prepared.endSession.parseRedirect(redirectUri: callbackURL.absoluteString)
}

/// The guide's revocation example.
func guideRevoke(
  _ state: FfiAuthenticationState,
  configuration: FfiServiceConfiguration,
  transport: URLSessionNativeHttpTransport
) async throws {
  let tokens = await state.tokenResponse()
  try await revoke(
    configuration: configuration, // requires a revocation endpoint
    clientId: "native-public-client",
    token: tokens.refreshToken ?? tokens.accessToken,
    tokenTypeHint: tokens.refreshToken != nil ? "refresh_token" : "access_token",
    transport: transport,
    cancellation: FfiCancellationHandle()
  )
}

/// The guide's dynamic-registration example.
func guideRegisterClient(
  configuration: FfiServiceConfiguration,
  transport: URLSessionNativeHttpTransport
) async throws -> FfiClientRegistrationResponse {
  try await registerPublicClient(
    configuration: configuration, // requires a registration endpoint
    options: FfiRegistrationOptions(
      // The platform redirects from the authorization-options example above:
      // the HTTPS associated domain for iOS/iPadOS and the loopback template
      // for macOS. Register the ones the client supports.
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
}

/// The guide's error-handling shape: `FfiError` carries the classification
/// the host branches on, and provider descriptions are untrusted diagnostics.
func guideCategorizeError(_ error: FfiError) -> String {
  switch error {
  case .InvalidInput: return "caller input"
  case .InvalidResponse: return "invalid protocol response"
  case .AuthorizationServer(let code, _): return "provider rejection (\(code))"
  case .ClientRegistrationServer(let code, _): return "registration rejected (\(code))"
  case .HttpStatus(let status): return "unexpected HTTP status (\(status))"
  case .TransportFailure: return "transport failure"
  case .Cancelled: return "cancelled"
  case .Clock, .Randomness: return "system failure"
  case .Internal: return "internal error"
  }
}

// MARK: - Representative runtime checks
//
// The guide's "Example verification" section records these as the
// representative state-update, cancellation, error, and authorization
// lifecycle branches (#85). They run inside the compiled macOS consumer
// binary against the release archive's binary and bindings, without a
// network connection.

private let guideStateJson =
  #"{"token_response":{"access_token":"old","token_type":"Bearer","refresh_token":"refresh"}}"#

/// A transport that returns queued responses in request order or throws a
/// queued error, and can suspend a request until the check releases it.
private final class GuideScriptedTransport: NativeHttpTransport, @unchecked Sendable {
  private let lock = NSLock()
  private var _responses: [Result<FfiHttpResponse, any Error>] = []
  private var _holdNext = false
  private var _held: CheckedContinuation<Void, Never>?
  private var _count = 0

  /// The responses `execute` returns, in request order.
  var responses: [Result<FfiHttpResponse, any Error>] {
    get {
      lock.lock()
      defer { lock.unlock() }
      return _responses
    }
    set {
      lock.lock()
      _responses = newValue
      lock.unlock()
    }
  }

  var requestCount: Int {
    lock.lock()
    defer { lock.unlock() }
    return _count
  }

  /// The check installs an outcome here; `execute` records a success once a
  /// held request is suspended and its continuation installed, so the check
  /// can interpose work without racing the suspension.
  var holdSignal: GuideOutcome?

  /// Suspends the next request it receives until `releaseHeldRequest()`
  /// runs, so the check can interleave other work with an in-flight request.
  func holdNextRequest() {
    lock.lock()
    defer { lock.unlock() }
    _holdNext = true
  }

  /// Releases a request suspended by `holdNextRequest()`.
  func releaseHeldRequest() {
    lock.lock()
    let held = _held
    _held = nil
    lock.unlock()
    held?.resume()
  }

  private func countRequest() {
    lock.lock()
    _count += 1
    lock.unlock()
  }

  private func takeNextResponse() -> (hold: Bool, response: Result<FfiHttpResponse, any Error>?) {
    lock.lock()
    defer { lock.unlock() }
    let hold = _holdNext
    if hold {
      _holdNext = false
    }
    let response = _responses.first
    if !_responses.isEmpty {
      _responses.removeFirst()
    }
    return (hold, response)
  }

  func execute(
    request: FfiHttpRequest,
    cancellation: FfiCancellationHandle
  ) async throws -> FfiHttpResponse {
    countRequest()
    let (hold, result) = takeNextResponse()
    if hold {
      await withCheckedContinuation { (continuation: CheckedContinuation<Void, Never>) in
        lock.lock()
        _held = continuation
        lock.unlock()
        holdSignal?.record(.success("held"))
      }
    }

    guard let result else {
      fatalError("guide check: no scripted response configured")
    }
    switch result {
    case .success(let response):
      return response
    case .failure(let error):
      throw error
    }
  }
}

/// A transport that suspends until the cancellation handle fires, then
/// reports `.Cancelled` like the Rust core does for a cancelled request.
private final class GuideBlockingTransport: NativeHttpTransport, @unchecked Sendable {
  private let lock = NSLock()
  private var _entered = false
  private var _requestCount = 0

  var entered: Bool {
    lock.lock()
    defer { lock.unlock() }
    return _entered
  }

  var requestCount: Int {
    lock.lock()
    defer { lock.unlock() }
    return _requestCount
  }

  private func noteEntry() {
    lock.lock()
    _entered = true
    _requestCount += 1
    lock.unlock()
  }

  func execute(
    request: FfiHttpRequest,
    cancellation: FfiCancellationHandle
  ) async throws -> FfiHttpResponse {
    noteEntry()
    await cancellation.cancelled()
    throw FfiError.Cancelled
  }
}

private func guideJSONResponse(_ status: UInt16, _ json: String) -> FfiHttpResponse {
  FfiHttpResponse(
    status: status,
    headers: [FfiHttpHeader(
      name: "content-type",
      value: Data("application/json".utf8)
    )],
    body: Data(json.utf8)
  )
}

/// A guide-example check that failed one of its assertions: the check throws
/// this instead of trapping, so its cleanup — releasing the barrier and
/// removing the fixture's records — can finish. A `fatalError` trap skips the
/// deferred cleanup and strands whatever the failed check left running.
private struct GuideCheckFailure: Error, CustomStringConvertible {
  let description: String
}

/// First-wins storage for the completion of a background operation, so the
/// checks can bound their waits the way the Swift test suite does.
private final class GuideOutcome: @unchecked Sendable {
  enum Value: Equatable {
    case success(String)
    case failure(FfiError)
  }

  private let lock = NSLock()
  private var _value: Value?

  func record(_ value: Value) {
    lock.lock()
    if _value == nil { _value = value }
    lock.unlock()
  }

  var value: Value? {
    lock.lock()
    defer { lock.unlock() }
    return _value
  }
}

/// A one-shot release barrier for the store-ordering check: the save suspends
/// on `wait()` inside the update/add window until `release()` runs, so the
/// contenders queue against an explicitly held save instead of a timed
/// window. Releasing before the save reaches the barrier is safe — the latch
/// makes the wait return at once — and the check's cleanup releases it, so a
/// failed wait cannot strand the save inside the store's critical section.
private final class GuideReleaseBarrier: @unchecked Sendable {
  private let lock = NSLock()
  private var released = false
  private var held: CheckedContinuation<Void, Never>?

  func wait() async {
    await withCheckedContinuation { (continuation: CheckedContinuation<Void, Never>) in
      lock.lock()
      if released {
        lock.unlock()
        continuation.resume()
      } else {
        held = continuation
        lock.unlock()
      }
    }
  }

  func release() {
    lock.lock()
    released = true
    let held = self.held
    self.held = nil
    lock.unlock()
    held?.resume()
  }
}

/// Polls `isReady` every 5 ms until it returns true or the deadline passes.
private func guideWait(
  _ seconds: Double,
  _ isReady: () -> Bool
) async -> Bool {
  let clock = ContinuousClock()
  let deadline = clock.now + .seconds(Int(seconds))
  while true {
    if isReady() { return true }
    if clock.now >= deadline { return false }
    do {
      try await Task.sleep(for: .milliseconds(5))
    } catch {
      return false
    }
  }
}

private func checkStateUpdate() async throws {
  // State update: restore a state, refresh it against a scripted token
  // endpoint that rotates the refresh token, and re-serialize it.
  let state = try FfiAuthenticationState.fromJson(serialized: guideStateJson)
  let configuration = try FfiServiceConfiguration(
    authorizationEndpoint: "https://idp.example/authorize",
    tokenEndpoint: "https://idp.example/token"
  )
  let transport = GuideScriptedTransport()
  transport.responses = [
    .success(
      guideJSONResponse(
        200,
        #"{"access_token":"new","token_type":"Bearer","expires_in":3600,"refresh_token":"rotated","scope":"profile"}"#
      )
    )
  ]

  try await state.refresh(
    configuration: configuration,
    clientId: "native-public-client",
    additionalParameters: [],
    transport: transport,
    cancellation: FfiCancellationHandle()
  )

  let tokens = await state.tokenResponse()
  guard tokens.accessToken == "new", tokens.refreshToken == "rotated" else {
    fatalError("guide check: refresh did not update the state in place")
  }
  guard transport.requestCount == 1 else {
    fatalError("guide check: expected exactly one token request")
  }
  // The updated complete state round-trips through JSON.
  let restored = try FfiAuthenticationState.fromJson(
    serialized: try await state.toJson()
  )
  let restoredTokens = await restored.tokenResponse()
  guard restoredTokens.refreshToken == "rotated" else {
    fatalError("guide check: re-serialized state lost the rotated refresh token")
  }
  print("guide check ok: state update (refresh rotation + JSON round trip)")

  // Signed-in user: the state above has no ID Token, and state saved before
  // the claims were recorded reads them from its ID Token, whose payload is
  // {"iss":"https://idp.example","sub":"user-123","aud":"native-public-client",
  // "exp":2000,"iat":1000}.
  guard await guideAccountKey(for: restored) == nil else {
    fatalError("guide check: state without an ID Token returned an account key")
  }
  let saved = try FfiAuthenticationState.fromJson(
    serialized: #"{"token_response":{"access_token":"a","token_type":"Bearer","id_token":"eyJhbGciOiJSUzI1NiJ9.eyJpc3MiOiJodHRwczovL2lkcC5leGFtcGxlIiwic3ViIjoidXNlci0xMjMiLCJhdWQiOiJuYXRpdmUtcHVibGljLWNsaWVudCIsImV4cCI6MjAwMCwiaWF0IjoxMDAwfQ.c2ln"},"expires_at":null}"#
  )
  guard await guideAccountKey(for: saved)
    == GuideAccountKey(
      issuer: Array("https://idp.example".utf8), subject: Array("user-123".utf8))
  else {
    fatalError("guide check: saved state did not return its issuer and subject")
  }
  // Precomposed and decomposed "café" are equal as Swift strings but are
  // different OIDC identifiers.
  let precomposed = "caf\u{E9}"
  let decomposed = "cafe\u{301}"
  guard precomposed == decomposed else {
    fatalError("guide check: Swift no longer treats canonically equivalent strings as equal")
  }
  let issuer = Array("https://idp.example".utf8)
  guard
    GuideAccountKey(issuer: issuer, subject: Array(precomposed.utf8))
      != GuideAccountKey(issuer: issuer, subject: Array(decomposed.utf8)),
    !guideUserInfoSubjectMatches(precomposed, idTokenSubject: decomposed),
    guideUserInfoSubjectMatches("user-123", idTokenSubject: "user-123")
  else {
    fatalError("guide check: OIDC identifiers were not compared exactly")
  }
  print("guide check ok: signed-in user (issuer and subject, compared exactly)")
}

private func checkCancellation() async throws {
  // Cancellation: a handle signalled while discovery is in flight must end
  // the operation with `.Cancelled`, so the host never starts the browser
  // after a cancel.
  let transport = GuideBlockingTransport()
  let cancellation = FfiCancellationHandle()
  let outcome = GuideOutcome()

  let task = Task {
    do {
      _ = try await FfiServiceConfiguration.discover(
        issuer: "https://idp.example/",
        transport: transport,
        cancellation: cancellation
      )
      outcome.record(.success("discover"))
    } catch let error as FfiError {
      outcome.record(.failure(error))
    } catch {
      outcome.record(.failure(FfiError.Internal("unexpected error: \(error)")))
    }
  }

  guard await guideWait(10, { transport.entered }) else {
    task.cancel()
    fatalError("guide check: discovery request never entered the transport")
  }
  cancellation.cancel()

  guard await guideWait(10, { outcome.value != nil }) else {
    task.cancel()
    fatalError("guide check: discovery did not complete after cancellation")
  }
  guard case .failure(.Cancelled)? = outcome.value else {
    fatalError("guide check: expected .Cancelled, got \(String(describing: outcome.value))")
  }
  print("guide check ok: in-flight cancellation (discover -> .Cancelled)")
}

private func checkErrorBranches() async throws {
  // Error branches: provider rejection on refresh, malformed state JSON, and
  // the end-session callback validation, in both directions.
  let state = try FfiAuthenticationState.fromJson(serialized: guideStateJson)
  let configuration = try FfiServiceConfiguration(
    authorizationEndpoint: "https://idp.example/authorize",
    tokenEndpoint: "https://idp.example/token"
  )
  .withEndSessionEndpoint(endpoint: "https://idp.example/logout")

  // Provider rejection surfaces as .AuthorizationServer with the OAuth code.
  let transport = GuideScriptedTransport()
  transport.responses = [
    .success(guideJSONResponse(400, #"{"error":"invalid_grant","error_description":"stale"}"#))
  ]
  do {
    try await state.refresh(
      configuration: configuration,
      clientId: "native-public-client",
      additionalParameters: [],
      transport: transport,
      cancellation: FfiCancellationHandle()
    )
    fatalError("guide check: refresh unexpectedly succeeded")
  } catch let error as FfiError {
    guard case .AuthorizationServer(let code, _) = error, code == "invalid_grant" else {
      fatalError("guide check: expected .AuthorizationServer(invalid_grant), got \(error)")
    }
  }
  print("guide check ok: provider rejection (.AuthorizationServer)")

  // Malformed stored JSON surfaces as .InvalidInput.
  do {
    _ = try FfiAuthenticationState.fromJson(serialized: "{")
    fatalError("guide check: malformed state JSON unexpectedly parsed")
  } catch let error as FfiError {
    guard case .InvalidInput = error else {
      fatalError("guide check: expected .InvalidInput, got \(error)")
    }
  }
  print("guide check ok: malformed state JSON (.InvalidInput)")

  // A registered post-logout redirect validates the returned state, through
  // the lifecycle entry points: prepare the session (which generates a
  // random state), derive the scripted callback from the generated URL, and
  // validate it with the retained session.
  let prepared = try await guidePrepareEndSession(state, configuration: configuration)
  let stateParameter = URLComponents(string: prepared.logoutURL.absoluteString)?
    .queryItems?
    .first { $0.name == "state" }?
    .value
  guard let stateParameter else {
    fatalError("guide check: end-session URL carries no state parameter")
  }
  let okResponse = try guideValidateEndSessionRedirect(
    prepared,
    callbackURL: URL(string: "https://your-app.example/oidc/post-logout?state=\(stateParameter)")!
  )
  guard okResponse.state == stateParameter else {
    fatalError("guide check: validated state was not echoed back")
  }
  print("guide check ok: end-session callback (state validated)")

  // A wrong state fails validation with .InvalidResponse.
  do {
    _ = try guideValidateEndSessionRedirect(
      prepared,
      callbackURL: URL(string: "https://your-app.example/oidc/post-logout?state=wrong_state")!
    )
    fatalError("guide check: mismatched state unexpectedly validated")
  } catch let error as FfiError {
    guard case .InvalidResponse = error else {
      fatalError("guide check: expected .InvalidResponse, got \(error)")
    }
  }
  print("guide check ok: end-session callback (mismatched state rejected)")
}

private func checkRefreshSignOutInterleaving() async throws {
  // The guide's Keychain sketch, refresh write, and local sign-out share one
  // session guard: sign-out invalidates a pending refresh write, and a
  // failing write releases the guard's lock.
  let state = try FfiAuthenticationState.fromJson(serialized: guideStateJson)
  let configuration = try FfiServiceConfiguration(
    authorizationEndpoint: "https://idp.example/authorize",
    tokenEndpoint: "https://idp.example/token"
  )
  let transport = GuideScriptedTransport()
  transport.responses = [
    .success(
      guideJSONResponse(
        200,
        #"{"access_token":"new","token_type":"Bearer","refresh_token":"rotated"}"#
      )
    ),
    .success(
      guideJSONResponse(
        200,
        #"{"access_token":"new","token_type":"Bearer","refresh_token":"rotated"}"#
      )
    ),
  ]
  let session = GuideSessionGuard()

  // Run the Keychain sketch under a dedicated per-run service: the record
  // starts absent, and the cleanup removes only what this run created.
  guideKeychainService = "com.example.app.native-oidc-guide-check.\(UUID().uuidString)"
  defer {
    guideKeychainDelete = SecItemDelete
    try? guideDeleteState(account: "native-oidc/state")
    guideKeychainService = "com.example.app"
  }

  // Save twice under one account and confirm the second value is restored:
  // the first save creates the record, the second must replace the existing
  // record in place through `SecItemUpdate`.
  try guideSaveState("first-save", account: "native-oidc/state")
  try guideSaveState("second-save", account: "native-oidc/state")
  guard (try? guideLoadState(account: "native-oidc/state")) == "second-save" else {
    fatalError("guide check: a second save did not replace the existing Keychain record")
  }
  print("guide check ok: Keychain save (second save replaces the existing record)")

  // Refresh succeeds and persists the updated state through the guard.
  try await guideRefresh(
    state,
    configuration: configuration,
    transport: transport,
    session: session
  )
  _ = try guideLoadState(account: "native-oidc/state")
  guard !session.isSignedOut else {
    fatalError("guide check: the session was signed out before sign-out ran")
  }

  // Sign-out: the flag and the checked deletion, through the same entry
  // points.
  try guideSignOut(session: session)
  guard session.isSignedOut else {
    fatalError("guide check: sign-out did not set the flag")
  }
  do {
    _ = try guideLoadState(account: "native-oidc/state")
    fatalError("guide check: sign-out left the stored state in place")
  } catch let error as GuideStateStorageError {
    guard case .missing = error else {
      fatalError("guide check: unexpected load error: \(error)")
    }
  }

  // A refresh that outlives sign-out must not write the deleted state back.
  // This runs on a fresh, active session: hold a real refresh before its
  // persistence, sign the session out while the refresh is suspended, and
  // only then release the refresh through the same persistState path — the
  // suppressed write must come from this single sign-out. The check waits
  // for the transport's held signal, which is published after the
  // continuation is installed, so the release cannot be lost.
  let heldSession = GuideSessionGuard()
  try guideDeleteState(account: "native-oidc/state")
  let heldSignal = GuideOutcome()
  transport.holdSignal = heldSignal
  transport.holdNextRequest()
  let heldRefreshDone = GuideOutcome()
  let heldRefresh = Task {
    try await guideRefresh(
      state,
      configuration: configuration,
      transport: transport,
      session: heldSession
    )
    heldRefreshDone.record(.success("released"))
  }
  guard await guideWait(10, { heldSignal.value != nil }) else {
    transport.releaseHeldRequest()
    heldRefresh.cancel()
    fatalError("guide check: the held refresh never suspended before its persistence")
  }
  try guideSignOut(session: heldSession)
  transport.releaseHeldRequest()
  guard await guideWait(30, { heldRefreshDone.value != nil }) else {
    heldRefresh.cancel()
    fatalError("guide check: the released refresh did not finish after sign-out")
  }
  do {
    try await heldRefresh.value
  } catch {
    fatalError("guide check: the released refresh threw: \(error)")
  }
  do {
    _ = try guideLoadState(account: "native-oidc/state")
    fatalError("guide check: a post-sign-out refresh wrote the state back")
  } catch let error as GuideStateStorageError {
    guard case .missing = error else {
      fatalError("guide check: unexpected load error: \(error)")
    }
  }
  print("guide check ok: refresh/sign-out interleaving (post-sign-out write suppressed)")

  // A failing write through persistState must release the guard's lock, so a
  // sign-out through its normal entry point completes instead of blocking on
  // the failed write. This runs on a fresh session that has not signed out,
  // so the write is attempted (and fails) before the sign-out.
  let freshSession = GuideSessionGuard()
  freshSession.save = { _, _ in throw GuideStateStorageError.add(errSecAuthFailed) }
  do {
    try freshSession.persistState("failing-save", account: "native-oidc/state")
    fatalError("guide check: the failing write unexpectedly succeeded")
  } catch {}
  let signOutDone = GuideOutcome()
  let signOutTask = Task {
    try guideSignOut(session: freshSession)
    signOutDone.record(.success("signed out"))
  }
  guard await guideWait(10, { signOutDone.value != nil }) else {
    signOutTask.cancel()
    fatalError("guide check: sign-out did not complete after a failing write")
  }
  print("guide check ok: failing write through persistState left sign-out free to complete")

  // A deletion that fails with an unexpected status must surface through the
  // normal sign-out entry point instead of being reported as a completed
  // sign-out. Store a record first, so the scripted status replaces a real
  // deletion, and confirm the record is still there afterwards.
  let failingDeleteSession = GuideSessionGuard()
  try guideSaveState("kept-on-failed-delete", account: "native-oidc/state")
  guideKeychainDelete = { _ in errSecAuthFailed }
  do {
    try guideSignOut(session: failingDeleteSession)
    fatalError("guide check: sign-out reported success after a failed deletion")
  } catch let error as GuideStateStorageError {
    guard case .delete(errSecAuthFailed) = error else {
      fatalError("guide check: unexpected sign-out error: \(error)")
    }
  }
  guideKeychainDelete = SecItemDelete
  guard (try? guideLoadState(account: "native-oidc/state")) == "kept-on-failed-delete" else {
    fatalError("guide check: the failed deletion test lost the stored record")
  }
  print("guide check ok: sign-out surfaces a failed Keychain deletion (.delete status)")
}

#if os(macOS)
/// Overlapping authorizations on the Objective-C wrapper: the second is
/// rejected before discovery; a cancel while the first discovery is in
/// flight ends the first operation without opening the browser, and the
/// single-flight slot stays claimed until the operation finishes — an
/// immediate retry after `cancel()` is rejected, a retry issued from the
/// completion is accepted, and the slot is released once the operation
/// ends.
@MainActor
private func checkAuthorizationLifecycle() async throws {
  let transport = GuideBlockingTransport()
  let firstOutcome = GuideOutcome()
  let secondOutcome = GuideOutcome()
  let heldRetryOutcome = GuideOutcome()
  let completionRetryOutcome = GuideOutcome()
  let thirdOutcome = GuideOutcome()

  let wrapper = GuideMacOSObjCService(
    adapter: MacOSAuthorizationAdapter(),
    transport: transport
  )

  // First call: suspended in discovery on the blocking transport.
  wrapper.authorize(
    issuer: "https://idp.example",
    clientId: "native-public-client",
    redirectUri: "http://127.0.0.1/oauth/callback",
    scopes: ["openid"]
  ) { stateJson, error in
    if let stateJson {
      firstOutcome.record(.success(stateJson))
    } else if let error, let ffiError = error as? FfiError {
      firstOutcome.record(.failure(ffiError))
    } else if let error {
      firstOutcome.record(.failure(FfiError.Internal("unexpected error: \(error)")))
    }
    // A retry issued directly from the completion must be accepted: the
    // wrapper releases the slot before calling the completion handler. The
    // completion is invoked on the main actor, so retry synchronously
    // through `MainActor.assumeIsolated` — a `Task { @MainActor in }` hop
    // would yield the main-actor job first, and the check would pass even if
    // the slot were released only after the completion call.
    MainActor.assumeIsolated {
      wrapper.authorize(
        issuer: "https://idp.example",
        clientId: "native-public-client",
        redirectUri: "http://127.0.0.1/oauth/callback",
        scopes: ["openid"]
      ) { stateJson, error in
        if let stateJson {
          completionRetryOutcome.record(.success(stateJson))
        } else if let error, let ffiError = error as? FfiError {
          completionRetryOutcome.record(.failure(ffiError))
        } else if let error {
          completionRetryOutcome.record(.failure(FfiError.Internal("unexpected error: \(error)")))
        }
      }
    }
  }

  // A second call while the first is in flight must be rejected, not
  // replace the first operation's task and handle.
  wrapper.authorize(
    issuer: "https://idp.example",
    clientId: "native-public-client",
    redirectUri: "http://127.0.0.1/oauth/callback",
    scopes: ["openid"]
  ) { stateJson, error in
    if let stateJson {
      secondOutcome.record(.success(stateJson))
    } else if let error {
      secondOutcome.record(.failure(FfiError.Internal("\(error)")))
    }
  }

  // The first discovery is suspended in the transport; cancel it through
  // the wrapper.
  guard await guideWait(10, { transport.entered }) else {
    wrapper.cancel()
    fatalError("guide check: the first discovery never entered the transport")
  }
  wrapper.cancel()

  // An immediate retry while the cancelled operation is still unwinding
  // must be rejected: the slot stays claimed during cancellation, so the
  // new operation cannot race the still-busy adapter.
  wrapper.authorize(
    issuer: "https://idp.example",
    clientId: "native-public-client",
    redirectUri: "http://127.0.0.1/oauth/callback",
    scopes: ["openid"]
  ) { stateJson, error in
    if let stateJson {
      heldRetryOutcome.record(.success(stateJson))
    } else if let error {
      heldRetryOutcome.record(.failure(FfiError.Internal("\(error)")))
    }
  }
  guard case .failure(.Internal(let message))? = heldRetryOutcome.value,
    message.contains("AuthorizationInProgress")
  else {
    wrapper.cancel()
    fatalError(
      "guide check: a retry right after cancel() was not rejected while the slot stays claimed, got \(String(describing: heldRetryOutcome.value))"
    )
  }

  // The cancelled operation ends with .Cancelled and releases the slot.
  guard await guideWait(10, { firstOutcome.value != nil }) else {
    fatalError("guide check: the first authorization did not end after cancellation")
  }
  guard case .failure(.Cancelled)? = firstOutcome.value else {
    fatalError(
      "guide check: the first authorization did not end with .Cancelled, got \(String(describing: firstOutcome.value))"
    )
  }
  guard case .failure(.Internal(let message))? = secondOutcome.value,
    message.contains("AuthorizationInProgress")
  else {
    fatalError(
      "guide check: the second authorization was not rejected with AuthorizationInProgress, got \(String(describing: secondOutcome.value))"
    )
  }

  // The retry issued from the completion must have been accepted and must
  // be suspended in its own discovery now: a rejected retry would never
  // enter the transport, so a second discovery request proves acceptance.
  guard await guideWait(10, { transport.requestCount >= 2 }) else {
    wrapper.cancel()
    fatalError(
      "guide check: the retry from the completion never entered discovery (rejected?), got \(String(describing: completionRetryOutcome.value))"
    )
  }
  wrapper.cancel()
  guard await guideWait(10, { completionRetryOutcome.value != nil }) else {
    fatalError("guide check: the completion retry did not end after cancellation")
  }
  guard case .failure(.Cancelled)? = completionRetryOutcome.value else {
    fatalError(
      "guide check: the completion retry did not end with .Cancelled, got \(String(describing: completionRetryOutcome.value))"
    )
  }

  // The slot is released once the operation has ended: an external call
  // must be accepted (it enters discovery) rather than rejected.
  wrapper.authorize(
    issuer: "https://idp.example",
    clientId: "native-public-client",
    redirectUri: "http://127.0.0.1/oauth/callback",
    scopes: ["openid"]
  ) { stateJson, error in
    if let stateJson {
      thirdOutcome.record(.success(stateJson))
    } else if let error, let ffiError = error as? FfiError {
      thirdOutcome.record(.failure(ffiError))
    } else if let error {
      thirdOutcome.record(.failure(FfiError.Internal("unexpected error: \(error)")))
    }
  }
  guard await guideWait(10, { transport.requestCount >= 3 }) else {
    wrapper.cancel()
    fatalError("guide check: the third authorization never entered discovery")
  }
  wrapper.cancel()
  guard await guideWait(10, { thirdOutcome.value != nil }) else {
    fatalError("guide check: the third authorization did not end after cancellation")
  }
  guard transport.requestCount == 3 else {
    fatalError(
      "guide check: expected three discovery requests, got \(transport.requestCount)"
    )
  }
  print(
    "guide check ok: authorization lifecycle (overlap and post-cancel retries rejected, completion retry accepted, slot released when the operation ends)"
  )

  // A scripted success flow: discovery, the loopback callback, and the code
  // exchange all complete, and the cancellation lands as the task enters the
  // final serialization — after the adapter has returned, before the success
  // report. The generated `toJson()` has no task-cancellation handler, so
  // the operation still reports the serialized state.
  let scriptedTransport = GuideScriptedTransport()
  scriptedTransport.responses = [
    .success(
      guideJSONResponse(
        200,
        #"{"issuer":"https://idp.example/","authorization_endpoint":"https://idp.example/authorize","token_endpoint":"https://idp.example/token"}"#
      )
    ),
    .success(
      guideJSONResponse(
        200,
        #"{"access_token":"new","token_type":"Bearer","refresh_token":"rotated"}"#
      )
    ),
  ]
  let successWrapper = GuideMacOSObjCService(
    adapter: MacOSAuthorizationAdapter { authorizationURL in
      // Simulates the external browser: the authorization URL it would open
      // names the loopback callback and the generated state; visit the
      // callback with them, as the provider's redirect would.
      let components = URLComponents(url: authorizationURL, resolvingAgainstBaseURL: false)
      let queryItems = components?.queryItems ?? []
      guard let redirect = queryItems.first(where: { $0.name == "redirect_uri" })?.value,
        let stateParameter = queryItems.first(where: { $0.name == "state" })?.value,
        var callback = URLComponents(string: redirect)
      else {
        throw URLError(.badURL)
      }
      callback.queryItems = [
        URLQueryItem(name: "code", value: "scripted-authorization-code"),
        URLQueryItem(name: "state", value: stateParameter),
      ]
      let (_, response) = try await URLSession.shared.data(from: callback.url!)
      guard (response as? HTTPURLResponse)?.statusCode == 200 else {
        throw URLError(.badServerResponse)
      }
    },
    transport: scriptedTransport
  )
  let successOutcome = GuideOutcome()
  successWrapper.onStateSerialized = {
    // The cancellation lands as the task enters the final serialization.
    successWrapper.cancel()
  }
  successWrapper.authorize(
    issuer: "https://idp.example/",
    clientId: "native-public-client",
    redirectUri: "http://127.0.0.1/oauth/callback",
    scopes: ["profile"]
  ) { stateJson, error in
    if let stateJson {
      successOutcome.record(.success(stateJson))
    } else if let error, let ffiError = error as? FfiError {
      successOutcome.record(.failure(ffiError))
    } else if let error {
      successOutcome.record(.failure(FfiError.Internal("unexpected error: \(error)")))
    }
  }
  guard await guideWait(30, { successOutcome.value != nil }) else {
    successWrapper.cancel()
    fatalError("guide check: the scripted authorization flow did not complete")
  }
  guard case .success(let stateJson)? = successOutcome.value else {
    fatalError(
      "guide check: a cancellation during serialization should still deliver the state, got \(String(describing: successOutcome.value))"
    )
  }
  // The delivered JSON is the exchanged state.
  let delivered = try FfiAuthenticationState.fromJson(serialized: stateJson)
  let deliveredTokens = await delivered.tokenResponse()
  guard deliveredTokens.accessToken == "new" else {
    fatalError("guide check: the delivered state was not the exchanged state")
  }
  print(
    "guide check ok: cancellation during serialization still reports the state (toJson has no task-cancellation handler)"
  )
}
#endif

/// The guide's Keychain persistence, adapted to the store contract: the
/// conformance check and the stored-session lifecycle run against the example
/// store under a dedicated per-run service.
private func checkStateStoreExample() async throws {
  let service = "com.example.app.native-oidc-state-store-check.\(UUID().uuidString)"
  let store = GuideKeychainStateStore(service: service)
  defer {
    // Remove only what this run created.
    let query: [CFString: Any] = [
      kSecClass: kSecClassGenericPassword,
      kSecAttrService: service,
    ]
    SecItemDelete(query as CFDictionary)
  }

  // The conformance check the library ships for store authors.
  try await checkStateStoreConformance(store: store, keyPrefix: "state-store-check-")
  print("guide check ok: Keychain example store passes the conformance check")

  // The stored-session lifecycle: save after authorization, restore, refresh
  // re-saves the rotated state, and local sign-out deletes the entry.
  let state = try FfiAuthenticationState.fromJson(serialized: guideStateJson)
  let configuration = try FfiServiceConfiguration(
    authorizationEndpoint: "https://idp.example/authorize",
    tokenEndpoint: "https://idp.example/token"
  )
  let transport = GuideScriptedTransport()
  transport.responses = [
    .success(
      guideJSONResponse(
        200,
        #"{"access_token":"new","token_type":"Bearer","refresh_token":"rotated"}"#
      )
    ),
  ]

  let session = try await FfiStoredSession.create(store: store, key: "account", state: state)
  try await session.save()
  guard !session.hasUnsavedChanges() else {
    fatalError("guide check: the session still had unsaved changes after save")
  }

  // The state saved after authorization restores through the store.
  let restored = try await restoreStoredSession(store: store, key: "account")
  guard let restored else {
    fatalError("guide check: the saved state did not restore")
  }
  guard try restored.tokenResponse().accessToken == "old" else {
    fatalError("guide check: the restored state was not the saved state")
  }

  // Refresh saves the rotated state over the same entry.
  try await session.refresh(
    configuration: configuration,
    clientId: "native-public-client",
    additionalParameters: [],
    transport: transport,
    cancellation: FfiCancellationHandle()
  )
  let afterRefresh = try await restoreStoredSession(store: store, key: "account")
  guard try afterRefresh?.tokenResponse().accessToken == "new" else {
    fatalError("guide check: the refresh did not save the rotated state")
  }

  // A re-save stores the current state without refreshing again.
  try await session.save()
  guard !session.hasUnsavedChanges() else {
    fatalError("guide check: the re-save left unsaved changes")
  }

  // Local sign-out deletes the entry.
  try await session.signOut()
  let remaining = try await store.load(key: "account")
  guard remaining == nil else {
    fatalError("guide check: sign-out left the stored state in place")
  }
  print("guide check ok: Keychain example store stored-session lifecycle")
}

/// The guide's resume path against the restored session: a refresh whose
/// save fails reports RefreshedButNotSaved, the session keeps the new tokens
/// (hasUnsavedChanges is true), the entry keeps the previous state, and the
/// save retry writes the new state without another refresh. This is the
/// restored-session failure path the lifecycle check above does not exercise:
/// it runs only a successful refresh, through the session it created.
private func checkRestoredSessionSaveFailure() async throws {
  let service = "com.example.app.native-oidc-save-failure.\(UUID().uuidString)"
  let store = GuideKeychainStateStore(service: service)
  defer {
    guideKeychainStoreFailSave = nil
    // Remove only what this run created.
    let query: [CFString: Any] = [
      kSecClass: kSecClassGenericPassword,
      kSecAttrService: service,
    ]
    SecItemDelete(query as CFDictionary)
  }

  let state = try FfiAuthenticationState.fromJson(serialized: guideStateJson)
  let configuration = try FfiServiceConfiguration(
    authorizationEndpoint: "https://idp.example/authorize",
    tokenEndpoint: "https://idp.example/token"
  )
  let transport = GuideScriptedTransport()
  transport.responses = [
    .success(
      guideJSONResponse(
        200,
        #"{"access_token":"after-failed-save","token_type":"Bearer","refresh_token":"after-failed-save-refresh"}"#
      )
    ),
  ]

  // After authorization: bind the state to the entry, then save it.
  let session = try await FfiStoredSession.create(store: store, key: "account", state: state)
  try await session.save()

  // On the next launch the entry restores: the resume path works through
  // this restored session.
  let restored = try await restoreStoredSession(store: store, key: "account")
  guard let restored else {
    fatalError("guide check: the saved state did not restore")
  }
  guard try restored.tokenResponse().accessToken == "old" else {
    fatalError("guide check: the restored state was not the saved state")
  }

  // Capture the stored JSON before the failing save: the check below
  // compares the entry against this exact value, so a store that removes
  // the entry on write failure cannot pass it.
  guard let storedBefore = try await store.load(key: "account") else {
    fatalError("guide check: the saved state did not load before the failed save")
  }

  // A refresh whose save fails: the session keeps the new tokens, and the
  // error names the store failure.
  guideKeychainStoreFailSave = { true }
  var refreshError: (any Error)?
  do {
    try await restored.refresh(
      configuration: configuration,
      clientId: "native-public-client",
      additionalParameters: [],
      transport: transport,
      cancellation: FfiCancellationHandle()
    )
  } catch {
    refreshError = error
  }
  guideKeychainStoreFailSave = nil
  guard
    let sessionError = refreshError as? FfiStoredSessionError,
    case .RefreshedButNotSaved = sessionError
  else {
    fatalError(
      "guide check: a refresh with a failing save did not report RefreshedButNotSaved: \(String(describing: refreshError))"
    )
  }
  guard restored.hasUnsavedChanges() else {
    fatalError("guide check: the session did not report unsaved changes after the failed save")
  }
  // The failed save keeps the previous entry exactly: it neither writes the
  // new state nor removes the entry.
  let kept = try await store.load(key: "account")
  guard kept == storedBefore else {
    fatalError("guide check: the failed save changed the stored entry")
  }

  // The save retry stores the new state without refreshing again.
  try await restored.save()
  guard !restored.hasUnsavedChanges() else {
    fatalError("guide check: the save retry left unsaved changes")
  }
  let retrySaved = try await store.load(key: "account")
  guard retrySaved?.contains("after-failed-save") == true else {
    fatalError("guide check: the save retry did not store the new state")
  }

  // Local sign-out deletes the entry.
  try await restored.signOut()
  let remaining = try await store.load(key: "account")
  guard remaining == nil else {
    fatalError("guide check: sign-out left the stored state in place")
  }
  print(
    "guide check ok: restored-session save failure (RefreshedButNotSaved, then a save retry)"
  )
}

/// The guide's resume path against the restored session, for the other
/// persistent failure: the sign-out delete fails and its retry fails too, so
/// the helper hands back the signed-out session with a delete-retry outcome.
/// The session can no longer read the state, the entry remains, and the
/// retried sign-out deletes it once the store is usable again. The
/// save-failure check above covers the other handoff.
private func checkRestoredSessionDeleteFailure() async throws {
  let service = "com.example.app.native-oidc-delete-failure.\(UUID().uuidString)"
  let store = GuideKeychainStateStore(service: service)
  defer {
    guideKeychainStoreFailDelete = nil
    // Remove only what this run created.
    let query: [CFString: Any] = [
      kSecClass: kSecClassGenericPassword,
      kSecAttrService: service,
    ]
    SecItemDelete(query as CFDictionary)
  }

  // After authorization: bind the state to the entry, then save it.
  let state = try FfiAuthenticationState.fromJson(serialized: guideStateJson)
  let session = try await FfiStoredSession.create(store: store, key: "account", state: state)
  try await session.save()

  // On the next launch the entry restores: the resume path works through
  // this restored session, against a store whose deletes it can make fail.
  let restored = try await restoreStoredSession(store: store, key: "account")
  guard let restored else {
    fatalError("guide check: the saved state did not restore")
  }

  // The sign-out delete fails, and its retry fails too: the session is
  // signed out, and the stored entry remains.
  guideKeychainStoreFailDelete = { true }
  do {
    try await restored.signOut()
    fatalError("guide check: sign-out reported success after a failed deletion")
  } catch let error as FfiStoredSessionError {
    guard case .Store = error else {
      fatalError("guide check: unexpected sign-out error: \(error)")
    }
  }
  do {
    _ = try restored.tokenResponse()
    fatalError("guide check: the session still reads the state after sign-out")
  } catch let error as FfiStoredSessionError {
    guard case .SignedOut = error else {
      fatalError("guide check: unexpected error after sign-out: \(error)")
    }
  }
  do {
    try await restored.signOut()
    fatalError("guide check: the sign-out retry reported success after a failed deletion")
  } catch let error as FfiStoredSessionError {
    guard case .Store = error else {
      fatalError("guide check: unexpected sign-out retry error: \(error)")
    }
  }
  guard try await store.load(key: "account") != nil else {
    fatalError("guide check: the failed sign-out deletes lost the stored entry")
  }

  // When the store is usable again, the caller retries the sign-out on the
  // session it was handed back: the retry deletes the entry.
  guideKeychainStoreFailDelete = nil
  try await restored.signOut()
  let remaining = try await store.load(key: "account")
  guard remaining == nil else {
    fatalError("guide check: the retried sign-out left the stored state in place")
  }
  print(
    "guide check ok: restored-session delete failure (the signed-out session retries and deletes the entry)"
  )
}

/// Ordering: a delete started while a save sits between its failed update and
/// the fallback add must stay effective — the add must not resurrect the
/// deleted state — and a load started in the same window must observe the
/// state the save wrote, because the gate applies the calls in start order.
/// The hook holds that window open on an explicit release barrier; the check
/// starts the load and waits until it queues behind the save, then starts the
/// delete and waits until it queues behind the load, so the admission order
/// is established by observation instead of task scheduling. It confirms
/// neither contender completes while the save holds the gate, then releases
/// the barrier and confirms the load sees the saved state and the entry ends
/// up gone. Without the store's gate the load completes inside the window and
/// reads the pre-add state (the entry does not exist yet), and the delete
/// finishes before the fallback add runs, which the add then undoes: both
/// assertions catch the regression.
private func checkKeychainStoreOrdering() async throws {
  let service = "com.example.app.native-oidc-store-ordering.\(UUID().uuidString)"
  let store = GuideKeychainStateStore(service: service)
  let barrier = GuideReleaseBarrier()
  defer {
    guideKeychainStoreAfterUpdate = nil
    // Release the barrier during cleanup, so a failed wait cannot strand the
    // save inside the store's critical section.
    barrier.release()
    // Remove only what this run created.
    let query: [CFString: Any] = [
      kSecClass: kSecClassGenericPassword,
      kSecAttrService: service,
    ]
    SecItemDelete(query as CFDictionary)
  }

  // The failure path of every bounded wait below: release the barrier so the
  // gated save can proceed, cancel the started tasks, and let the store's
  // calls settle before the check throws. The `defer` then removes the
  // fixture's records after every call has finished — a `fatalError` trap
  // skips the defer instead, strands the save inside the store's critical
  // section, and leaves the records behind.
  func abandon(
    _ message: String,
    _ tasks: [Task<Void, Never>],
    _ outcomes: [GuideOutcome]
  ) async throws -> Never {
    barrier.release()
    for task in tasks {
      task.cancel()
    }
    // Let the started operations settle before the defer's record cleanup: a
    // call that finishes after the cleanup could write its entry back. The
    // wait is bounded like every other wait in the check; the records carry a
    // unique service name, so even a call that never settles cannot affect
    // another run.
    _ = await guideWait(10) {
      outcomes.allSatisfy { $0.value != nil }
    }
    throw GuideCheckFailure(description: message)
  }

  // The window opens inside the save, between the failed update (the entry is
  // absent, so the update reports item-not-found) and the fallback add, and
  // stays open until the check releases the barrier.
  let windowOpen = GuideOutcome()
  guideKeychainStoreAfterUpdate = { _ in
    windowOpen.record(.success("window open"))
    await barrier.wait()
  }

  let saved = GuideOutcome()
  let saveTask = Task {
    do {
      try await store.save(key: "account", serializedState: "state-before-delete")
      saved.record(.success("saved"))
    } catch {
      saved.record(.failure(FfiError.Internal("save failed: \(error)")))
    }
  }
  guard await guideWait(10, { windowOpen.value != nil }) else {
    try await abandon("the save never reached the update window", [saveTask], [saved])
  }

  // The load starts inside the window. Starting the tasks does not establish
  // the admission order, so the check waits until the load queues behind the
  // save — the load is the only operation that can queue at this point —
  // before it starts the delete.
  let loaded = GuideOutcome()
  let loadTask = Task {
    do {
      let value = try await store.load(key: "account")
      loaded.record(.success(value ?? "<absent>"))
    } catch {
      loaded.record(.failure(FfiError.Internal("load failed: \(error)")))
    }
  }
  guard await guideWait(10, { store.queuedOperations == 1 }) else {
    try await abandon(
      "the load never queued behind the save",
      [saveTask, loadTask],
      [saved, loaded]
    )
  }

  // The delete starts only after the load is queued, so the gate's queue
  // holds the two in start order: the load first, then the delete.
  let deleted = GuideOutcome()
  let deleteTask = Task {
    do {
      try await store.delete(key: "account")
      deleted.record(.success("deleted"))
    } catch {
      deleted.record(.failure(FfiError.Internal("delete failed: \(error)")))
    }
  }
  guard await guideWait(10, { store.queuedOperations == 2 }) else {
    try await abandon(
      "the delete never queued behind the load",
      [saveTask, loadTask, deleteTask],
      [saved, loaded, deleted]
    )
  }

  // Neither contender completed early: both are queued behind the held save,
  // so the gate did not let them through while it is busy.
  guard loaded.value == nil, deleted.value == nil else {
    try await abandon(
      "a contender completed while the save held the gate",
      [saveTask, loadTask, deleteTask],
      [saved, loaded, deleted]
    )
  }

  // Release the barrier: the fallback add runs, and the gate then applies the
  // queued load and delete in order.
  barrier.release()
  guard await guideWait(10, {
    saved.value != nil && deleted.value != nil && loaded.value != nil
  }) else {
    try await abandon(
      "the save, the load, or the delete did not finish",
      [saveTask, loadTask, deleteTask],
      [saved, loaded, deleted]
    )
  }
  guard case .success? = saved.value, case .success? = deleted.value else {
    fatalError(
      "guide check: the save or the delete failed: \(String(describing: saved.value)), \(String(describing: deleted.value))"
    )
  }

  // The load started after the save and observed the state the save wrote:
  // the gate applied the calls in start order instead of letting the read
  // bypass the save's update/add window.
  guard case .success("state-before-delete")? = loaded.value else {
    fatalError(
      "guide check: the load inside the update/add window did not observe the saved state: \(String(describing: loaded.value))"
    )
  }

  // The delete started after the save and stays effective: the entry ends up
  // gone, so the fallback add did not resurrect the deleted state.
  let remaining = try await store.load(key: "account")
  guard remaining == nil else {
    fatalError("guide check: the fallback add resurrected the deleted state: \(remaining!)")
  }
  print(
    "guide check ok: Keychain store ordering (load observes the saved state and the delete inside the update/add window stays effective)"
  )
}

/// Runs the representative guide-example branches; the release consumer
/// binary calls this after the archive sanity checks.
func runGuideExampleChecks() async {
  do {
    try await checkStateUpdate()
    try await checkCancellation()
    try await checkErrorBranches()
    try await checkRefreshSignOutInterleaving()
    try await checkStateStoreExample()
    try await checkRestoredSessionSaveFailure()
    try await checkRestoredSessionDeleteFailure()
    try await checkKeychainStoreOrdering()
    #if os(macOS)
      try await checkAuthorizationLifecycle()
    #endif
  } catch {
    fatalError("guide example check failed: \(error)")
  }
}
