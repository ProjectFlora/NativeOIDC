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
      let running = Task {
        try await adapter.authorize(
          configuration: configuration, options: options, transport: transport)
      }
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

      let authenticationState = try await running.value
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
      let running = Task {
        try await adapter.authorize(
          configuration: configuration, options: options, transport: transport)
      }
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
      let authenticationState = try await running.value
      let tokenResponse = await authenticationState.tokenResponse()
      XCTAssertEqual(tokenResponse.accessToken, "ios-test-access-token")
    }

    /// While an `authorize` waits for its session's completion, a second call
    /// on the same adapter is rejected with
    /// `authorizationSessionAlreadyRunning`; after the first operation ends,
    /// the adapter accepts a new one.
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
      let first = Task {
        try await adapter.authorize(
          configuration: configuration, options: options, transport: transport)
      }
      guard await recorder.waitUntilSessionCount(1) else {
        return XCTFail("the browser session factory never created a session")
      }
      do {
        _ = try await adapter.authorize(
          configuration: configuration, options: options, transport: transport)
        XCTFail("a second authorize ran while the first was still active")
      } catch IOSAuthorizationAdapterError.authorizationSessionAlreadyRunning {
      }
      // End the first operation with a generic error, which must surface.
      recorder.sessions[0].complete(
        url: nil, error: NSError(domain: "nativeoidc.unit-test", code: 1, userInfo: nil))
      do {
        _ = try await first.value
        XCTFail("the first authorize completed despite its error")
      } catch let error as NSError {
        XCTAssertEqual(error.domain, "nativeoidc.unit-test")
        XCTAssertEqual(error.code, 1)
      }
      // The adapter cleared its state: a new authorize reaches the factory
      // again.
      let second = Task {
        try await adapter.authorize(
          configuration: configuration, options: options, transport: transport)
      }
      guard await recorder.waitUntilSessionCount(2) else {
        second.cancel()
        return XCTFail("the reused adapter never opened a browser session")
      }
      // Finish the second operation so nothing is left suspended.
      recorder.sessions[1].complete(
        url: nil, error: ASWebAuthenticationSessionError(.canceledLogin))
      _ = try? await second.value
    }

    /// Redirect URIs the callback rules reject fail with
    /// `invalidCallbackURL` before any browser session is created.
    @MainActor
    func testInvalidCallbackUrisAreRejectedBeforeBrowserOpens() async throws {
      let redirectURIs = [
        "http://127.0.0.1/cb",
        "https://cb.example:8443/cb",
        "https://user@cb.example/cb",
        "https://cb.example/cb#fragment",
        "not a uri",
      ]
      for redirectURI in redirectURIs {
        let recorder = SessionRecorder()
        let adapter = IOSAuthorizationAdapter(
          presentationContextProvider: StubPresentationContext(),
          prefersEphemeralWebBrowserSession: false,
          browserSessionFactory: { url, callback, completion in
            let session = FakeBrowserSession(completion: completion)
            recorder.record(url, callback, session)
            return session
          })
        do {
          _ = try await adapter.authorize(
            configuration: try Self.configuration(),
            options: Self.options(redirectURI: redirectURI),
            transport: StubTokenTransport())
          XCTFail("\(redirectURI): an invalid callback URI was accepted")
        } catch IOSAuthorizationAdapterError.invalidCallbackURL {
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
      for attempt in 1...2 {
        do {
          _ = try await adapter.authorize(
            configuration: try Self.configuration(), options: Self.options(),
            transport: StubTokenTransport())
          XCTFail("attempt \(attempt): a failed start completed")
        } catch IOSAuthorizationAdapterError.authorizationSessionCouldNotStart {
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
      let running = Task {
        try await adapter.authorize(
          configuration: configuration, options: options, transport: transport)
      }
      guard await recorder.waitUntilSessionCount(1) else {
        return XCTFail("the browser session factory never created a session")
      }
      recorder.sessions[0].complete(
        url: nil, error: ASWebAuthenticationSessionError(.canceledLogin))
      do {
        _ = try await running.value
        XCTFail("a canceled login completed")
      } catch FfiError.Cancelled {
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
      let running = Task {
        try await adapter.authorize(
          configuration: configuration, options: options, transport: transport)
      }
      guard await recorder.waitUntilSessionCount(1) else {
        return XCTFail("the browser session factory never created a session")
      }
      recorder.sessions[0].complete(
        url: nil, error: NSError(domain: "nativeoidc.unit-test", code: 42, userInfo: nil))
      do {
        _ = try await running.value
        XCTFail("a session error completed")
      } catch let error as NSError {
        XCTAssertEqual(error.domain, "nativeoidc.unit-test")
        XCTAssertEqual(error.code, 42)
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
      let running = Task {
        try await adapter.authorize(
          configuration: configuration, options: options, transport: transport)
      }
      guard await recorder.waitUntilSessionCount(1) else {
        return XCTFail("the browser session factory never created a session")
      }
      recorder.sessions[0].complete(url: nil, error: nil)
      do {
        _ = try await running.value
        XCTFail("a missing callback URL completed")
      } catch IOSAuthorizationAdapterError.missingCallbackURL {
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
      let running = Task {
        try await adapter.authorize(
          configuration: configuration, options: options, transport: transport)
      }
      guard await recorder.waitUntilSessionCount(1) else {
        return XCTFail("the browser session factory never created a session")
      }
      adapter.cancel()
      do {
        _ = try await running.value
        XCTFail("a cancelled authorize completed")
      } catch FfiError.Cancelled {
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

    /// Delivers a result the way the system would.
    func complete(url: URL?, error: (any Error)?) {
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
