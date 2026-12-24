#if os(iOS)
  import AuthenticationServices
  import Foundation
  @testable import NativeOIDC
  import XCTest

  /// Unit tests for `IOSAuthorizationAdapter` through the injectable browser
  /// session factory: a fake session and a fake token transport replace the
  /// browser and the network, so the suite runs headless as simulator tests
  /// and measures the adapter. The complete flow with the real
  /// `ASWebAuthenticationSession` stays in
  /// `scripts/check-ios-authorization-flow.sh`.
  final class IOSAuthorizationAdapterTests: XCTestCase {

    // MARK: - Tests

    /// The success path: the fake session delivers a callback URL echoing the
    /// authorization URL's state, and `authorize` exchanges the code through
    /// the injected transport.
    @MainActor
    func testAuthorizeExchangesCodeAndReturnsToken() async throws {
      let recorder = SessionRecorder()
      let transport = StubTokenTransport()
      let adapter = IOSAuthorizationAdapter(
        presentationContextProvider: StubPresentationContext(),
        prefersEphemeralWebBrowserSession: true,
        browserSessionFactory: { url, callback, completion in
          let session = FakeBrowserSession(completion: completion)
          recorder.record(url, callback, session)
          return session
        })
      let configuration = try Self.configuration()
      let options = Self.options()
      // The completion's resume gets a bounded wait: if the browser
      // completion handler stops resuming the continuation, the test fails
      // instead of stalling the suite. The deferred cleanup cancels the
      // attempt and finishes any pending session on every exit.
      let running = SettledAuthorize(adapter, configuration, options, transport)
      defer {
        running.cancel()
        recorder.completeAllPendingSessions()
      }
      running.start()
      guard await recorder.waitUntilSessionCount(1) else {
        return XCTFail("the browser session factory never created a session")
      }
      let session = recorder.sessions[0]
      // The session carries the adapter's configuration.
      XCTAssertNotNil(session.presentationContextProvider)
      XCTAssertTrue(session.prefersEphemeralWebBrowserSession)
      XCTAssertEqual(session.startCount, 1)
      // The callback matches the custom-scheme redirect URI.
      let callback = try XCTUnwrap(recorder.callbacks.first)
      XCTAssertTrue(
        callback.matchesURL(URL(string: "nativeoidc-unit-test://oauth/callback")!))
      // Complete with a callback URL echoing the generated state.
      let authorizationURL = try XCTUnwrap(recorder.authorizationURLs.first)
      let state = try XCTUnwrap(
        URLComponents(url: authorizationURL, resolvingAgainstBaseURL: false)?.queryItems?
          .first { $0.name == "state" }?.value)
      session.complete(
        url: URL(
          string: "nativeoidc-unit-test://oauth/callback?code=test-code&state=\(state)")!,
        error: nil)

      guard let outcome = await running.waitUntilSettled() else {
        XCTFail("the authorize did not finish after the browser completed")
        return
      }
      let authenticationState: FfiAuthenticationState
      switch outcome {
      case .success(let settledState):
        authenticationState = settledState
      case .failure(let error):
        XCTFail("the authorize failed after the browser completed: \(error)")
        return
      }
      let tokenResponse = await authenticationState.tokenResponse()
      XCTAssertEqual(tokenResponse.accessToken, "ios-test-access-token")
      XCTAssertEqual(tokenResponse.scope, "profile")
      // The code exchange went through the injected transport.
      let requests = await transport.recordedRequests()
      XCTAssertEqual(requests.count, 1)
      XCTAssertEqual(requests.first?.method, "POST")
      XCTAssertEqual(requests.first?.url, "https://idp.example/token")
      let body = requests.first.flatMap { String(data: $0.body, encoding: .utf8) } ?? ""
      XCTAssertTrue(body.contains("grant_type=authorization_code"), body)
      XCTAssertTrue(body.contains("code=test-code"), body)
    }

    /// An `https` redirect URI produces an HTTPS callback for its host and
    /// path, and the flow completes like the custom-scheme one.
    @MainActor
    func testHttpsCallbackRedirectIsAccepted() async throws {
      let recorder = SessionRecorder()
      let transport = StubTokenTransport()
      let adapter = IOSAuthorizationAdapter(
        presentationContextProvider: StubPresentationContext(),
        prefersEphemeralWebBrowserSession: false,
        browserSessionFactory: { url, callback, completion in
          let session = FakeBrowserSession(completion: completion)
          recorder.record(url, callback, session)
          return session
        })
      let configuration = try Self.configuration()
      let options = Self.options(redirectURI: "https://cb.example/oauth/callback")
      // The completion's resume gets a bounded wait, as in the custom-scheme
      // success test; the deferred cleanup cancels the attempt and finishes
      // any pending session on every exit.
      let running = SettledAuthorize(adapter, configuration, options, transport)
      defer {
        running.cancel()
        recorder.completeAllPendingSessions()
      }
      running.start()
      guard await recorder.waitUntilSessionCount(1) else {
        return XCTFail("the browser session factory never created a session")
      }
      let callback = try XCTUnwrap(recorder.callbacks.first)
      XCTAssertTrue(callback.matchesURL(URL(string: "https://cb.example/oauth/callback")!))
      XCTAssertFalse(
        callback.matchesURL(URL(string: "https://other.example/oauth/callback")!))
      XCTAssertFalse(recorder.sessions[0].prefersEphemeralWebBrowserSession)
      let authorizationURL = try XCTUnwrap(recorder.authorizationURLs.first)
      let state = try XCTUnwrap(
        URLComponents(url: authorizationURL, resolvingAgainstBaseURL: false)?.queryItems?
          .first { $0.name == "state" }?.value)
      recorder.sessions[0].complete(
        url: URL(string: "https://cb.example/oauth/callback?code=test-code&state=\(state)")!,
        error: nil)
      guard let outcome = await running.waitUntilSettled() else {
        XCTFail("the authorize did not finish after the browser completed")
        return
      }
      let authenticationState: FfiAuthenticationState
      switch outcome {
      case .success(let settledState):
        authenticationState = settledState
      case .failure(let error):
        XCTFail("the authorize failed after the browser completed: \(error)")
        return
      }
      let tokenResponse = await authenticationState.tokenResponse()
      XCTAssertEqual(tokenResponse.accessToken, "ios-test-access-token")
    }

    /// While an `authorize` waits for its session's completion, a second call
    /// on the same adapter is rejected with
    /// `authorizationSessionAlreadyRunning`; after the first operation ends,
    /// the adapter accepts a new one.
    ///
    /// Every attempt runs as an observable task and every wait is bounded, so
    /// a regression fails this test instead of stalling the suite: a guard
    /// that lets the second call through suspends it waiting for its session's
    /// completion, which nothing below can finish while the test awaits it,
    /// and the bounded wait reports that instead of hanging until the job
    /// times out. The cleanup on every exit finishes the created sessions, so
    /// a failed assertion leaves no authorization suspended.
    @MainActor
    func testSecondAuthorizeWhileRunningIsRejected() async throws {
      let recorder = SessionRecorder()
      let transport = StubTokenTransport()
      let adapter = IOSAuthorizationAdapter(
        presentationContextProvider: StubPresentationContext(),
        prefersEphemeralWebBrowserSession: false,
        browserSessionFactory: { url, callback, completion in
          let session = FakeBrowserSession(completion: completion)
          recorder.record(url, callback, session)
          return session
        })
      let configuration = try Self.configuration()
      let options = Self.options()
      // Finish every session the factory created on every exit, so a failed
      // assertion leaves no authorize suspended waiting for its completion.
      defer { recorder.completeAllPendingSessions() }

      // The first attempt must reach its session and stay suspended there.
      let first = SettledAuthorize(adapter, configuration, options, transport)
      first.start()
      guard await recorder.waitUntilSessionCount(1) else {
        first.cancel()
        XCTFail("the browser session factory never created a session")
        return
      }

      // While the first operation is active, a second authorize must be
      // rejected. A regressed guard lets the second call create a session and
      // suspend waiting for its completion; the bounded wait fails the test
      // instead of awaiting a call that only returns once the session
      // cleanup at the test's end finishes it.
      let second = SettledAuthorize(adapter, configuration, options, transport)
      second.start()
      guard let secondOutcome = await second.waitUntilSettled() else {
        second.cancel()
        first.cancel()
        XCTFail("the second authorize did not finish while the first was active")
        return
      }
      switch secondOutcome {
      case .success:
        XCTFail("a second authorize ran while the first was still active")
        return
      case .failure(IOSAuthorizationAdapterError.authorizationSessionAlreadyRunning):
        break
      case .failure(let error):
        XCTFail("the second authorize failed with \(error)")
        return
      }

      // End the first operation with a generic error, which must surface.
      recorder.sessions[0].complete(
        url: nil, error: NSError(domain: "nativeoidc.unit-test", code: 1, userInfo: nil))
      guard let firstOutcome = await first.waitUntilSettled() else {
        first.cancel()
        XCTFail("the first authorize did not finish after its session errored")
        return
      }
      switch firstOutcome {
      case .success:
        XCTFail("the first authorize completed despite its error")
        return
      case .failure(let error):
        let surfaced = error as NSError
        guard surfaced.domain == "nativeoidc.unit-test", surfaced.code == 1 else {
          XCTFail("the first authorize failed with \(error)")
          return
        }
      }

      // The adapter cleared its state: a new authorize reaches the factory
      // again.
      let third = SettledAuthorize(adapter, configuration, options, transport)
      third.start()
      guard await recorder.waitUntilSessionCount(2) else {
        third.cancel()
        XCTFail("the reused adapter never opened a browser session")
        return
      }
      // Finish the third operation so nothing is left suspended.
      recorder.sessions[1].complete(
        url: nil, error: ASWebAuthenticationSessionError(.canceledLogin))
      let thirdSettled = await third.waitUntilSettled()
      guard thirdSettled != nil else {
        third.cancel()
        XCTFail("the third authorize did not finish after its session completed")
        return
      }
    }

    /// Redirect URIs the callback rules reject fail before any browser
    /// session is created. The core validates the redirect URI first, inside
    /// `beginAuthorization`: URIs without a scheme, with credentials, or with
    /// a fragment fail with `FfiError.InvalidInput`. URIs that pass the core
    /// but violate the iOS callback rules — plain http, an https port other
    /// than 443 — fail with `invalidCallbackURL`.
    @MainActor
    func testInvalidCallbackUrisAreRejectedBeforeBrowserOpens() async throws {
      // The core's redirect-URI validation rejects the credential, fragment,
      // and unparseable entries; the adapter's callback rules reject the
      // plain-http and non-443-port ones.
      let cases: [(redirectURI: String, coreRejection: Bool)] = [
        ("http://127.0.0.1/cb", false),
        ("https://cb.example:8443/cb", false),
        ("https://user@cb.example/cb", true),
        ("https://cb.example/cb#fragment", true),
        ("not a uri", true),
      ]
      for (redirectURI, coreRejection) in cases {
        let recorder = SessionRecorder()
        let adapter = IOSAuthorizationAdapter(
          presentationContextProvider: StubPresentationContext(),
          prefersEphemeralWebBrowserSession: false,
          browserSessionFactory: { url, callback, completion in
            let session = FakeBrowserSession(completion: completion)
            recorder.record(url, callback, session)
            return session
          })
        // A regression that lets an invalid URI through reaches the browser
        // wait on a fake session the test never completes; the bounded wait
        // fails the test instead of stalling the suite, and the deferred
        // cleanup finishes any session the factory created.
        let running = SettledAuthorize(
          adapter, try Self.configuration(),
          Self.options(redirectURI: redirectURI), StubTokenTransport())
        defer {
          running.cancel()
          recorder.completeAllPendingSessions()
        }
        running.start()
        guard let outcome = await running.waitUntilSettled() else {
          XCTFail(
            "\(redirectURI): the authorize never finished before a browser could open")
          continue
        }
        switch outcome {
        case .success:
          XCTFail("\(redirectURI): an invalid callback URI was accepted")
        case .failure(FfiError.InvalidInput) where coreRejection:
          break
        case .failure(IOSAuthorizationAdapterError.invalidCallbackURL) where !coreRejection:
          break
        case .failure(let error):
          XCTFail("\(redirectURI): unexpected error: \(error)")
        }
        XCTAssertTrue(recorder.sessions.isEmpty, "\(redirectURI): a session was created")
      }
    }

    /// A session whose `start()` fails surfaces
    /// `authorizationSessionCouldNotStart`, and the adapter stays reusable.
    @MainActor
    func testStartFailureReturnsErrorAndReleasesAdapter() async throws {
      let recorder = SessionRecorder()
      let adapter = IOSAuthorizationAdapter(
        presentationContextProvider: StubPresentationContext(),
        prefersEphemeralWebBrowserSession: false,
        browserSessionFactory: { url, callback, completion in
          let session = FakeBrowserSession(completion: completion)
          session.startResult = false
          recorder.record(url, callback, session)
          return session
        })
      // A regression that leaves the failed start's continuation unfinished
      // suspends the attempt; the bounded wait fails the test instead of
      // stalling the suite, and the deferred cleanup finishes any pending
      // session.
      defer { recorder.completeAllPendingSessions() }
      for attempt in 1...2 {
        let running = SettledAuthorize(
          adapter, try Self.configuration(), Self.options(), StubTokenTransport())
        defer { running.cancel() }
        running.start()
        guard let outcome = await running.waitUntilSettled() else {
          XCTFail("attempt \(attempt): the authorize did not finish after the failed start")
          return
        }
        switch outcome {
        case .success:
          XCTFail("attempt \(attempt): a failed start completed")
          return
        case .failure(IOSAuthorizationAdapterError.authorizationSessionCouldNotStart):
          break
        case .failure(let error):
          XCTFail("attempt \(attempt): failed with \(error)")
          return
        }
      }
      XCTAssertEqual(recorder.sessions.count, 2, "the adapter did not stay reusable")
    }

    /// The system's canceled-login error maps to `FfiError.Cancelled`.
    @MainActor
    func testCanceledLoginMapsToFfiCancelled() async throws {
      let recorder = SessionRecorder()
      let transport = StubTokenTransport()
      let adapter = IOSAuthorizationAdapter(
        presentationContextProvider: StubPresentationContext(),
        prefersEphemeralWebBrowserSession: false,
        browserSessionFactory: { url, callback, completion in
          let session = FakeBrowserSession(completion: completion)
          recorder.record(url, callback, session)
          return session
        })
      let configuration = try Self.configuration()
      let options = Self.options()
      // The completion's resume gets a bounded wait: if the completion stops
      // resuming the continuation, the test fails instead of stalling the
      // suite. The deferred cleanup cancels the attempt and finishes any
      // pending session on every exit.
      let running = SettledAuthorize(adapter, configuration, options, transport)
      defer {
        running.cancel()
        recorder.completeAllPendingSessions()
      }
      running.start()
      guard await recorder.waitUntilSessionCount(1) else {
        return XCTFail("the browser session factory never created a session")
      }
      recorder.sessions[0].complete(
        url: nil, error: ASWebAuthenticationSessionError(.canceledLogin))
      guard let outcome = await running.waitUntilSettled() else {
        XCTFail("the authorize did not finish after the canceled login")
        return
      }
      switch outcome {
      case .success:
        XCTFail("a canceled login completed")
      case .failure(FfiError.Cancelled):
        break
      case .failure(let error):
        XCTFail("the canceled login failed with \(error)")
      }
    }

    /// Any other session error surfaces unchanged.
    @MainActor
    func testGenericSessionErrorIsPropagated() async throws {
      let recorder = SessionRecorder()
      let transport = StubTokenTransport()
      let adapter = IOSAuthorizationAdapter(
        presentationContextProvider: StubPresentationContext(),
        prefersEphemeralWebBrowserSession: false,
        browserSessionFactory: { url, callback, completion in
          let session = FakeBrowserSession(completion: completion)
          recorder.record(url, callback, session)
          return session
        })
      let configuration = try Self.configuration()
      let options = Self.options()
      // The completion's resume gets a bounded wait, as in the canceled-login
      // test; the deferred cleanup cancels the attempt and finishes any
      // pending session on every exit.
      let running = SettledAuthorize(adapter, configuration, options, transport)
      defer {
        running.cancel()
        recorder.completeAllPendingSessions()
      }
      running.start()
      guard await recorder.waitUntilSessionCount(1) else {
        return XCTFail("the browser session factory never created a session")
      }
      recorder.sessions[0].complete(
        url: nil, error: NSError(domain: "nativeoidc.unit-test", code: 42, userInfo: nil))
      guard let outcome = await running.waitUntilSettled() else {
        XCTFail("the authorize did not finish after the session error")
        return
      }
      switch outcome {
      case .success:
        XCTFail("a session error completed")
      case .failure(let error):
        let surfaced = error as NSError
        XCTAssertEqual(surfaced.domain, "nativeoidc.unit-test")
        XCTAssertEqual(surfaced.code, 42)
      }
    }

    /// A completion with neither URL nor error surfaces `missingCallbackURL`.
    @MainActor
    func testMissingCallbackUrlReturnsError() async throws {
      let recorder = SessionRecorder()
      let transport = StubTokenTransport()
      let adapter = IOSAuthorizationAdapter(
        presentationContextProvider: StubPresentationContext(),
        prefersEphemeralWebBrowserSession: false,
        browserSessionFactory: { url, callback, completion in
          let session = FakeBrowserSession(completion: completion)
          recorder.record(url, callback, session)
          return session
        })
      let configuration = try Self.configuration()
      let options = Self.options()
      // The completion's resume gets a bounded wait, as in the canceled-login
      // test; the deferred cleanup cancels the attempt and finishes any
      // pending session on every exit.
      let running = SettledAuthorize(adapter, configuration, options, transport)
      defer {
        running.cancel()
        recorder.completeAllPendingSessions()
      }
      running.start()
      guard await recorder.waitUntilSessionCount(1) else {
        return XCTFail("the browser session factory never created a session")
      }
      recorder.sessions[0].complete(url: nil, error: nil)
      guard let outcome = await running.waitUntilSettled() else {
        XCTFail("the authorize did not finish after the empty completion")
        return
      }
      switch outcome {
      case .success:
        XCTFail("a missing callback URL completed")
      case .failure(IOSAuthorizationAdapterError.missingCallbackURL):
        break
      case .failure(let error):
        XCTFail("the missing callback URL failed with \(error)")
      }
    }

    /// `cancel()` while `authorize` waits completes it with
    /// `FfiError.Cancelled` and cancels the browser session once.
    @MainActor
    func testCancelDuringWaitCancelsSession() async throws {
      let recorder = SessionRecorder()
      let transport = StubTokenTransport()
      let adapter = IOSAuthorizationAdapter(
        presentationContextProvider: StubPresentationContext(),
        prefersEphemeralWebBrowserSession: false,
        browserSessionFactory: { url, callback, completion in
          let session = FakeBrowserSession(completion: completion)
          recorder.record(url, callback, session)
          return session
        })
      let configuration = try Self.configuration()
      let options = Self.options()
      defer { recorder.completeAllPendingSessions() }
      let running = SettledAuthorize(adapter, configuration, options, transport)
      running.start()
      guard await recorder.waitUntilSessionCount(1) else {
        running.cancel()
        return XCTFail("the browser session factory never created a session")
      }
      adapter.cancel()
      // The cancellation outcome gets a bounded wait: if `cancel()` stops
      // resuming the session wait, the test fails and cancels the attempt -
      // whose cancellation handler cancels the session - instead of
      // stalling the suite on the attempt.
      guard let outcome = await running.waitUntilSettled() else {
        running.cancel()
        XCTFail("the cancelled authorize did not finish after cancel()")
        return
      }
      switch outcome {
      case .success:
        XCTFail("a cancelled authorize completed")
        return
      case .failure(FfiError.Cancelled):
        break
      case .failure(let error):
        XCTFail("the cancelled authorize failed with \(error)")
        return
      }
      XCTAssertEqual(recorder.sessions[0].cancelCount, 1)
    }

    // MARK: - Helpers

    private static func configuration() throws -> FfiServiceConfiguration {
      try FfiServiceConfiguration(
        authorizationEndpoint: "https://idp.example/authorize",
        tokenEndpoint: "https://idp.example/token")
    }

    private static func options(
      redirectURI: String = "nativeoidc-unit-test://oauth/callback"
    ) -> FfiAuthorizationOptions {
      FfiAuthorizationOptions(
        clientId: "ios-unit-test-client",
        redirectUri: redirectURI,
        scopes: ["profile"],
        additionalParameters: [],
        additionalTokenParameters: [])
    }
  }

  /// A fake browser session: records its configuration and `start()`/
  /// `cancel()` calls, and lets the test deliver results through the
  /// completion handler the adapter passed to the factory.
  @MainActor
  private final class FakeBrowserSession: IOSBrowserSession {
    var presentationContextProvider: (any ASWebAuthenticationPresentationContextProviding)?
    var prefersEphemeralWebBrowserSession = false
    /// The value `start()` returns; tests set it to `false` to fail the start.
    var startResult = true

    private(set) var startCount = 0
    private(set) var cancelCount = 0
    /// Whether a result was already delivered; the test cleanup skips
    /// completed sessions, so no completion handler runs twice.
    private(set) var isCompleted = false
    private let completion: IOSBrowserCompletion

    init(completion: @escaping IOSBrowserCompletion) {
      self.completion = completion
    }

    func start() -> Bool {
      startCount += 1
      return startResult
    }

    func cancel() {
      cancelCount += 1
    }

    /// Delivers a result the way the system would. Completing an already
    /// completed session does nothing.
    func complete(url: URL?, error: (any Error)?) {
      guard !isCompleted else { return }
      isCompleted = true
      completion(url, error)
    }
  }

  /// Records what the browser session factory created, so tests can inspect
  /// and drive the sessions. Main-actor only, like the tests that use it.
  @MainActor
  private final class SessionRecorder {
    private(set) var sessions: [FakeBrowserSession] = []
    private(set) var callbacks: [ASWebAuthenticationSession.Callback] = []
    private(set) var authorizationURLs: [URL] = []

    func record(
      _ url: URL, _ callback: ASWebAuthenticationSession.Callback,
      _ session: FakeBrowserSession
    ) {
      authorizationURLs.append(url)
      callbacks.append(callback)
      sessions.append(session)
    }

    /// Polls until the factory has created at least `count` sessions, giving
    /// up after five seconds.
    func waitUntilSessionCount(_ count: Int) async -> Bool {
      let deadline = Date().addingTimeInterval(5)
      while sessions.count < count {
        guard Date() < deadline else { return false }
        try? await Task.sleep(nanoseconds: 10_000_000)
      }
      return true
    }

    /// Completes every session that has not finished yet, so a failed
    /// assertion leaves no authorize suspended waiting for its completion.
    func completeAllPendingSessions() {
      for session in sessions where !session.isCompleted {
        session.complete(url: nil, error: ASWebAuthenticationSessionError(.canceledLogin))
      }
    }
  }

  /// One `authorize` attempt running as an observable test task: the test
  /// starts it, waits for its outcome within a bounded time, and can cancel
  /// it, so a hung attempt fails the test instead of stalling the suite on
  /// an operation that never returns. The success outcome carries the
  /// returned authentication state. Main-actor only, like the tests that
  /// use it.
  @MainActor
  private final class SettledAuthorize {
    private let adapter: IOSAuthorizationAdapter
    private let configuration: FfiServiceConfiguration
    private let options: FfiAuthorizationOptions
    private let transport: NativeHttpTransport
    private var task: Task<Void, Never>?
    private var settled = false
    private var outcome: Result<FfiAuthenticationState, any Error>?

    init(
      _ adapter: IOSAuthorizationAdapter, _ configuration: FfiServiceConfiguration,
      _ options: FfiAuthorizationOptions, _ transport: NativeHttpTransport
    ) {
      self.adapter = adapter
      self.configuration = configuration
      self.options = options
      self.transport = transport
    }

    /// Starts the attempt as a task in the current isolation.
    func start() {
      task = Task {
        do {
          let state = try await adapter.authorize(
            configuration: configuration, options: options, transport: transport)
          complete(.success(state))
        } catch {
          complete(.failure(error))
        }
      }
    }

    private func complete(_ result: Result<FfiAuthenticationState, any Error>) {
      outcome = result
      settled = true
    }

    /// Cancels the attempt: the adapter's cancellation handler finishes its
    /// suspended session wait, and the test's session cleanup completes any
    /// session still waiting for a result.
    func cancel() {
      task?.cancel()
    }

    /// Polls until the attempt finishes, giving up after five seconds:
    /// returns its outcome, or `nil` on the timeout.
    func waitUntilSettled() async -> Result<FfiAuthenticationState, any Error>? {
      let deadline = Date().addingTimeInterval(5)
      while !settled {
        guard Date() < deadline else { return nil }
        try? await Task.sleep(nanoseconds: 10_000_000)
      }
      return outcome
    }
  }

  /// A `NativeHttpTransport` that answers every request with a fixed token
  /// response and records the requests, so the code exchange runs without a
  /// network.
  private final class StubTokenTransport: NativeHttpTransport, @unchecked Sendable {
    private static let tokenJSON = #"{"access_token":"ios-test-access-token","token_type":"Bearer","expires_in":3600,"refresh_token":"ios-test-refresh-token","scope":"profile"}"#

    private let log = RequestLog()

    func execute(
      request: FfiHttpRequest, cancellation: FfiCancellationHandle
    ) async throws -> FfiHttpResponse {
      await log.record(request)
      return FfiHttpResponse(
        status: 200,
        headers: [
          FfiHttpHeader(name: "Content-Type", value: Data("application/json".utf8))
        ],
        body: Data(Self.tokenJSON.utf8))
    }

    func recordedRequests() async -> [FfiHttpRequest] {
      await log.all()
    }
  }

  /// Records the requests a `StubTokenTransport` handled.
  private actor RequestLog {
    private var requests: [FfiHttpRequest] = []

    func record(_ request: FfiHttpRequest) {
      requests.append(request)
    }

    func all() -> [FfiHttpRequest] {
      requests
    }
  }

  /// A presentation context returning a bare anchor: the fake session never
  /// presents, so the anchor is never shown. The protocol is an Objective-C
  /// protocol, so the conformance needs `NSObject`.
  @MainActor
  private final class StubPresentationContext: NSObject,
    ASWebAuthenticationPresentationContextProviding
  {
    func presentationAnchor(for session: ASWebAuthenticationSession) -> ASPresentationAnchor {
      ASPresentationAnchor()
    }
  }
#endif
