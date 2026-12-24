#if os(macOS)
  import Darwin
  import Foundation
  @testable import NativeOIDC
  import XCTest

  /// Loopback listener, transport, and adapter checks that need neither a
  /// browser nor a simulator. The complete authorization flow still runs in
  /// `native/apple/MacOSAuthorizationFlowSmoke.swift`.
  final class MacOSAuthorizationAdapterTests: XCTestCase {
    private var callbackSession: URLSession!

    override func setUp() {
      super.setUp()
      let configuration = URLSessionConfiguration.ephemeral
      configuration.timeoutIntervalForRequest = 2
      configuration.timeoutIntervalForResource = 3
      callbackSession = URLSession(configuration: configuration)
    }

    override func tearDown() {
      callbackSession.invalidateAndCancel()
      callbackSession = nil
      super.tearDown()
    }

    // MARK: - Loopback listener

    func testListenerDeliversCallbackDespiteStalledConnectionAndWrongPath() async throws {
      let listener = try LoopbackHTTPListener(callbackPath: "/oauth/callback")
      let port = try await listener.start()
      let callbackTask = Task {
        try await listener.waitForCallback()
      }

      let stalled = try Self.openSocket(port: port, request: "GET /oauth/callback HTTP/1.1\r\n")
      defer { Darwin.close(stalled) }

      let wrongPath = URL(string: "http://127.0.0.1:\(port)/favicon.ico")!
      let (_, wrongResponse) = try await callbackSession.data(from: wrongPath)
      XCTAssertEqual((wrongResponse as? HTTPURLResponse)?.statusCode, 404)

      let callbackURL = URL(
        string: "http://127.0.0.1:\(port)/oauth/callback?code=auth-code&state=state"
      )!
      let (_, callbackResponse) = try await callbackSession.data(from: callbackURL)
      XCTAssertEqual((callbackResponse as? HTTPURLResponse)?.statusCode, 200)

      let receivedComponents = URLComponents(string: try await callbackTask.value)
      XCTAssertEqual(receivedComponents?.path, "/oauth/callback")
      XCTAssertEqual(
        receivedComponents?.queryItems?.first { $0.name == "state" }?.value, "state")
    }

    func testCompletedListenerRefusesAnotherCallback() async throws {
      let listener = try LoopbackHTTPListener(callbackPath: "/oauth/callback")
      let port = try await listener.start()
      let callbackURL = URL(string: "http://127.0.0.1:\(port)/oauth/callback?code=c&state=s")!
      _ = try await callbackSession.data(from: callbackURL)
      _ = try await listener.waitForCallback()

      do {
        _ = try await callbackSession.data(from: callbackURL)
        XCTFail("completed listener accepted another callback")
      } catch is URLError {
      }
    }

    func testMatchingCallbackWithInvalidHostFailsTheWait() async throws {
      let listener = try LoopbackHTTPListener(callbackPath: "/oauth/callback")
      let port = try await listener.start()
      let callbackTask = Task {
        try await listener.waitForCallback()
      }
      let deadline = Date().addingTimeInterval(5)
      while !(await listener.isWaitingForCallback) {
        guard Date() < deadline else {
          await listener.cancel()
          XCTFail("listener did not start waiting for its callback")
          return
        }
        try await Task.sleep(nanoseconds: 10_000_000)
      }
      // Bounds the callback wait: if the invalid-Host branch regressed to an
      // HTTP 400 without completing the callback, the watchdog cancels the
      // listener so the test fails below instead of hanging the suite.
      let watchdog = Task {
        try? await Task.sleep(nanoseconds: 5_000_000_000)
        guard !Task.isCancelled else { return }
        await listener.cancel()
      }
      defer { watchdog.cancel() }
      do {
        // Mirrors the Windows `matching_callback_with_invalid_host_is_terminal`
        // request: the path matches the template, but the Host header does not.
        let socket = try Self.openSocket(
          port: port,
          request: "GET /oauth/callback?code=sample HTTP/1.1\r\nHost: localhost:\(port)\r\n\r\n"
        )
        defer { Darwin.close(socket) }
        let response = try Self.readResponse(from: socket)
        XCTAssertTrue(response.hasPrefix("HTTP/1.1 400"), "response was: \(response)")
      } catch {
        await listener.cancel()
        throw error
      }
      do {
        _ = try await callbackTask.value
        XCTFail("a matching request with an invalid Host delivered a callback")
      } catch MacOSAuthorizationAdapterError.malformedLoopbackRequest {
      } catch {
        XCTFail("the callback wait did not fail with a malformed loopback request: \(error)")
        throw error
      }
    }

    /// A callback whose headers carry a non-ASCII byte cannot be decoded as
    /// ASCII: the listener answers `400 Invalid request` and keeps waiting;
    /// a later matching callback still completes the wait.
    func testNonAsciiHeaderIsRejectedWith400AndTheWaitContinues() async throws {
      let listener = try LoopbackHTTPListener(callbackPath: "/oauth/callback")
      let port = try await listener.start()
      let callbackTask = Task {
        try await listener.waitForCallback()
      }
      // Bounds the callback wait so that a regression fails the test instead
      // of hanging the suite.
      let watchdog = Task {
        try? await Task.sleep(nanoseconds: 15_000_000_000)
        guard !Task.isCancelled else { return }
        await listener.cancel()
      }
      defer { watchdog.cancel() }

      do {
        // U+00E4 ("ä") encodes as two non-ASCII UTF-8 bytes in the header.
        let nonAscii = "GET /oauth/callback?code=c&state=s HTTP/1.1\r\nX-Note: \u{E4}\r\n\r\n"
        let socket = try Self.openSocket(port: port, request: nonAscii)
        defer { Darwin.close(socket) }
        let response = try Self.readResponse(from: socket)
        XCTAssertTrue(
          response.hasPrefix("HTTP/1.1 400"), "response was: \(response.prefix(80))")

        // The wait still accepts a matching callback afterwards. The follow-up
        // request and the callback assertions sit inside this do/catch, so any
        // throw cancels the listener and releases the pending wait instead of
        // leaving it bound for the rest of the suite.
        let callback =
          "GET /oauth/callback?code=after-nonascii&state=s HTTP/1.1\r\n"
          + "Host: 127.0.0.1:\(port)\r\n\r\n"
        let callbackSocket = try Self.openSocket(port: port, request: callback)
        defer { Darwin.close(callbackSocket) }
        let callbackResponse = try Self.readResponse(from: callbackSocket)
        XCTAssertTrue(
          callbackResponse.hasPrefix("HTTP/1.1 200"),
          "response was: \(callbackResponse.prefix(80))")

        let receivedComponents = URLComponents(string: try await callbackTask.value)
        XCTAssertEqual(receivedComponents?.path, "/oauth/callback")
        XCTAssertEqual(
          receivedComponents?.queryItems?.first { $0.name == "code" }?.value, "after-nonascii")
      } catch {
        await listener.cancel()
        throw error
      }
    }

    /// A request line with fewer than two fields is not an HTTP request:
    /// the listener answers `400 Invalid request` and keeps waiting.
    func testShortRequestLineIsRejectedWith400AndTheWaitContinues() async throws {
      let listener = try LoopbackHTTPListener(callbackPath: "/oauth/callback")
      let port = try await listener.start()
      let callbackTask = Task {
        try await listener.waitForCallback()
      }
      // Bounds the callback wait so that a regression fails the test instead
      // of hanging the suite.
      let watchdog = Task {
        try? await Task.sleep(nanoseconds: 15_000_000_000)
        guard !Task.isCancelled else { return }
        await listener.cancel()
      }
      defer { watchdog.cancel() }

      do {
        let socket = try Self.openSocket(port: port, request: "GET\r\n\r\n")
        defer { Darwin.close(socket) }
        let response = try Self.readResponse(from: socket)
        XCTAssertTrue(
          response.hasPrefix("HTTP/1.1 400"), "response was: \(response.prefix(80))")

        // The wait still accepts a matching callback afterwards. The follow-up
        // request and the callback assertions sit inside this do/catch, so any
        // throw cancels the listener and releases the pending wait instead of
        // leaving it bound for the rest of the suite.
        let callback =
          "GET /oauth/callback?code=after-short-line&state=s HTTP/1.1\r\n"
          + "Host: 127.0.0.1:\(port)\r\n\r\n"
        let callbackSocket = try Self.openSocket(port: port, request: callback)
        defer { Darwin.close(callbackSocket) }
        let callbackResponse = try Self.readResponse(from: callbackSocket)
        XCTAssertTrue(
          callbackResponse.hasPrefix("HTTP/1.1 200"),
          "response was: \(callbackResponse.prefix(80))")

        let receivedComponents = URLComponents(string: try await callbackTask.value)
        XCTAssertEqual(receivedComponents?.path, "/oauth/callback")
        XCTAssertEqual(
          receivedComponents?.queryItems?.first { $0.name == "code" }?.value, "after-short-line")
      } catch {
        await listener.cancel()
        throw error
      }
    }

    /// A request whose path matches but whose method or version is not a
    /// well-formed callback request (`GET` over HTTP/1.0 or HTTP/1.1) is
    /// terminal: it answers `400` and fails the wait with
    /// `malformedLoopbackRequest`.
    func testMalformedRequestMethodOrVersionFailsTheWait() async throws {
      let requestLines = [
        "POST /oauth/callback?code=c&state=s HTTP/1.1",
        "GET /oauth/callback?code=c&state=s HTTP/2",
      ]
      for requestLine in requestLines {
        let listener = try LoopbackHTTPListener(callbackPath: "/oauth/callback")
        let port = try await listener.start()
        let callbackTask = Task {
          try await listener.waitForCallback()
        }
        // Bounds the callback wait so that a regression fails the test
        // instead of hanging the suite.
        let watchdog = Task {
          try? await Task.sleep(nanoseconds: 15_000_000_000)
          guard !Task.isCancelled else { return }
          await listener.cancel()
        }
        defer { watchdog.cancel() }

        do {
          // Mirrors the Windows malformed-request checks: the path matches
          // the template, but the method or the version does not.
          let socket = try Self.openSocket(
            port: port,
            request: "\(requestLine)\r\nHost: 127.0.0.1:\(port)\r\n\r\n")
          defer { Darwin.close(socket) }
          let response = try Self.readResponse(from: socket)
          XCTAssertTrue(
            response.hasPrefix("HTTP/1.1 400"),
            "\(requestLine): response was: \(response.prefix(80))")
        } catch {
          await listener.cancel()
          throw error
        }
        do {
          _ = try await callbackTask.value
          XCTFail("\(requestLine): a malformed request delivered a callback")
        } catch MacOSAuthorizationAdapterError.malformedLoopbackRequest {
        } catch {
          XCTFail(
            "\(requestLine): the wait did not fail with a malformed loopback request: \(error)")
          throw error
        }
      }
    }

    /// RFC 8252 §7.3: an IPv6 listener binds `::1` and delivers a matching
    /// callback whose `Host` header is `[::1]:<port>`; the returned callback
    /// URL uses the bracketed form for core validation.
    func testIPv6ListenerDeliversCallbackWithBracketedHost() async throws {
      let listener = try LoopbackHTTPListener(callbackPath: "/oauth/callback", bindIPv6: true)
      let port = try await listener.start()
      let callbackTask = Task {
        try await listener.waitForCallback()
      }
      // Bounds the callback wait so that a regression fails the test instead
      // of hanging the suite.
      let watchdog = Task {
        try? await Task.sleep(nanoseconds: 15_000_000_000)
        guard !Task.isCancelled else { return }
        await listener.cancel()
      }
      defer { watchdog.cancel() }

      let socket = try Self.openSocketIPv6(
        port: port,
        request:
          "GET /oauth/callback?code=ipv6&state=state HTTP/1.1\r\nHost: [::1]:\(port)\r\n\r\n"
      )
      defer { Darwin.close(socket) }
      let response = try Self.readResponse(from: socket)
      XCTAssertTrue(response.hasPrefix("HTTP/1.1 200"), "response was: \(response)")

      let callbackURL = try await callbackTask.value
      XCTAssertEqual(
        callbackURL, "http://[::1]:\(port)/oauth/callback?code=ipv6&state=state")
    }

    /// The IPv6 side of the invalid-Host rule: an IPv4 `Host` header on a
    /// matching path of an IPv6 listener is malformed and terminal, like the
    /// IPv4 case in `testMatchingCallbackWithInvalidHostFailsTheWait`.
    func testIPv6ListenerWithIPv4HostHeaderFailsTheWait() async throws {
      let listener = try LoopbackHTTPListener(callbackPath: "/oauth/callback", bindIPv6: true)
      let port = try await listener.start()
      let callbackTask = Task {
        try await listener.waitForCallback()
      }
      let deadline = Date().addingTimeInterval(5)
      while !(await listener.isWaitingForCallback) {
        guard Date() < deadline else {
          await listener.cancel()
          XCTFail("listener did not start waiting for its callback")
          return
        }
        try await Task.sleep(nanoseconds: 10_000_000)
      }
      let watchdog = Task {
        try? await Task.sleep(nanoseconds: 5_000_000_000)
        guard !Task.isCancelled else { return }
        await listener.cancel()
      }
      defer { watchdog.cancel() }
      do {
        let socket = try Self.openSocketIPv6(
          port: port,
          request:
            "GET /oauth/callback?code=sample HTTP/1.1\r\nHost: 127.0.0.1:\(port)\r\n\r\n"
        )
        defer { Darwin.close(socket) }
        let response = try Self.readResponse(from: socket)
        XCTAssertTrue(response.hasPrefix("HTTP/1.1 400"), "response was: \(response)")
      } catch {
        await listener.cancel()
        throw error
      }
      do {
        _ = try await callbackTask.value
        XCTFail("a matching request with an invalid Host delivered a callback")
      } catch MacOSAuthorizationAdapterError.malformedLoopbackRequest {
      } catch {
        XCTFail("the callback wait did not fail with a malformed loopback request: \(error)")
        throw error
      }
    }

    func testIndependentListenersBindDifferentPortsAndCancelSeparately() async throws {
      let first = try LoopbackHTTPListener(callbackPath: "/oauth/callback")
      let second = try LoopbackHTTPListener(callbackPath: "/oauth/callback")
      let firstPort = try await first.start()
      let secondPort = try await second.start()
      XCTAssertNotEqual(firstPort, secondPort)

      // Cancelling one listener while the other is waiting leaves the other
      // able to deliver its callback.
      let secondCallbackTask = Task {
        try await second.waitForCallback()
      }
      // Creating the task does not run it, so wait until the second listener
      // has registered its pending wait before cancelling the first.
      let deadline = Date().addingTimeInterval(5)
      while !(await second.isWaitingForCallback) {
        guard Date() < deadline else {
          await second.cancel()
          XCTFail("second listener did not start waiting for its callback")
          return
        }
        try await Task.sleep(nanoseconds: 10_000_000)
      }
      await first.cancel()
      let callbackURL = URL(string: "http://127.0.0.1:\(secondPort)/oauth/callback?code=c&state=s")!
      let (_, response) = try await callbackSession.data(from: callbackURL)
      XCTAssertEqual((response as? HTTPURLResponse)?.statusCode, 200)
      let received = try await secondCallbackTask.value
      XCTAssertEqual(URLComponents(string: received)?.port, Int(secondPort))
    }

    func testCancelledListenerRefusesToStart() async throws {
      let listener = try LoopbackHTTPListener(callbackPath: "/oauth/callback")
      await listener.cancel()
      do {
        _ = try await listener.start()
        XCTFail("cancelled listener started")
      } catch FfiError.Cancelled {
      }
    }

    func testCancellingListenerFailsPendingCallbackWait() async throws {
      let listener = try LoopbackHTTPListener(callbackPath: "/oauth/callback")
      _ = try await listener.start()
      let callbackTask = Task {
        try await listener.waitForCallback()
      }
      await listener.cancel()
      do {
        _ = try await callbackTask.value
        XCTFail("cancelled listener returned a callback")
      } catch FfiError.Cancelled {
      }
    }

    func testListenerUsesTheSpecifiedHeaderTimeoutAndConnectionLimit() {
      XCTAssertEqual(LoopbackHTTPListener.defaultHeaderTimeout, .seconds(5))
      XCTAssertEqual(LoopbackHTTPListener.defaultMaximumConnections, 32)
    }

    /// A connection that has not completed its headers when the header
    /// timeout elapses is closed without a response, and a later callback
    /// still completes the wait.
    func testStalledConnectionIsClosedAfterHeaderTimeoutAndCallbackStillSucceeds() async throws {
      let listener = try LoopbackHTTPListener(
        callbackPath: "/oauth/callback",
        headerTimeout: .milliseconds(500)
      )
      let port = try await listener.start()
      let callbackTask = Task {
        try await listener.waitForCallback()
      }
      let watchdog = Task {
        try? await Task.sleep(nanoseconds: 15_000_000_000)
        guard !Task.isCancelled else { return }
        await listener.cancel()
      }
      defer { watchdog.cancel() }

      do {
        let stalled = try Self.openSocket(port: port, request: "GET /oauth/callback HTTP/1.1\r\n")
        defer { Darwin.close(stalled) }
        let started = Date()
        try Self.assertClosedWithoutResponse(stalled)
        XCTAssertGreaterThanOrEqual(Date().timeIntervalSince(started), 0.4)

        let callbackURL = URL(
          string: "http://127.0.0.1:\(port)/oauth/callback?code=after-timeout&state=s"
        )!
        let (_, response) = try await callbackSession.data(from: callbackURL)
        XCTAssertEqual((response as? HTTPURLResponse)?.statusCode, 200)
      } catch {
        await listener.cancel()
        throw error
      }

      let callback = URLComponents(string: try await callbackTask.value)
      XCTAssertEqual(callback?.queryItems?.first { $0.name == "code" }?.value, "after-timeout")
    }

    /// With every slot held by a stalled connection, further connections
    /// wait to be handled instead of being refused, and the callback is
    /// handled only after the header timeout has freed a slot.
    func testConnectionsPastTheLimitDoNotPreventTheCallback() async throws {
      let limit = LoopbackHTTPListener.defaultMaximumConnections
      let listener = try LoopbackHTTPListener(
        callbackPath: "/oauth/callback",
        headerTimeout: .seconds(2)
      )
      let port = try await listener.start()
      let callbackTask = Task {
        try await listener.waitForCallback()
      }
      let watchdog = Task {
        try? await Task.sleep(nanoseconds: 15_000_000_000)
        guard !Task.isCancelled else { return }
        await listener.cancel()
      }
      defer { watchdog.cancel() }

      var stalled: [Int32] = []
      defer {
        for socket in stalled {
          Darwin.close(socket)
        }
      }
      do {
        for _ in 0..<(limit + 4) {
          stalled.append(
            try Self.openSocket(port: port, request: "GET /oauth/callback HTTP/1.1\r\n"))
        }
        // Every slot fills, and the connections past the limit are not
        // handled.
        let deadline = Date().addingTimeInterval(5)
        while await listener.handledConnectionCount < limit {
          XCTAssertLessThan(Date(), deadline, "the listener did not fill its slots")
          guard Date() < deadline else { break }
          try await Task.sleep(nanoseconds: 10_000_000)
        }
        let handled = await listener.handledConnectionCount
        XCTAssertEqual(handled, limit)
        let socket = try Self.openSocket(
          port: port,
          request:
            "GET /oauth/callback?code=past-limit&state=s HTTP/1.1\r\nHost: 127.0.0.1:\(port)\r\n\r\n"
        )
        defer { Darwin.close(socket) }
        let response = try Self.readResponse(from: socket, timeoutSeconds: 10)
        XCTAssertTrue(response.hasPrefix("HTTP/1.1 200"), "response was: \(response.prefix(80))")
      } catch {
        await listener.cancel()
        throw error
      }

      let callback = URLComponents(string: try await callbackTask.value)
      XCTAssertEqual(callback?.queryItems?.first { $0.name == "code" }?.value, "past-limit")
      // The callback was queued behind stalled connections, so it could only
      // be handled after the header timeout freed a slot.
      let timedOut = await listener.headerTimeoutCount
      XCTAssertGreaterThan(timedOut, 0)
      try await Self.assertPortReleased(port)
    }

    /// Many connections that are accepted and finish concurrently leave no
    /// extra delivery credit behind: once the listener is saturated
    /// afterwards, it still handles exactly the limit and queues no more
    /// than the limit.
    func testRepeatedAcceptAndFinishDoesNotLetConnectionsPastTheLimit() async throws {
      let limit = LoopbackHTTPListener.defaultMaximumConnections
      let listener = try LoopbackHTTPListener(
        callbackPath: "/oauth/callback",
        headerTimeout: .seconds(10)
      )
      let port = try await listener.start()
      var stalled: [Int32] = []
      defer {
        for socket in stalled {
          Darwin.close(socket)
        }
      }
      // URLSession keeps the requests off the cooperative thread pool, which
      // blocking socket reads would exhaust before the listener could run.
      let configuration = URLSessionConfiguration.ephemeral
      configuration.httpMaximumConnectionsPerHost = limit
      configuration.timeoutIntervalForRequest = 5
      let session = URLSession(configuration: configuration)
      defer { session.invalidateAndCancel() }
      let unrelatedURL = URL(string: "http://127.0.0.1:\(port)/favicon.ico")!
      do {
        for _ in 0..<20 {
          try await withThrowingTaskGroup(of: Int?.self) { group in
            for _ in 0..<limit {
              group.addTask {
                let (_, response) = try await session.data(from: unrelatedURL)
                return (response as? HTTPURLResponse)?.statusCode
              }
            }
            for try await status in group {
              XCTAssertEqual(status, 404)
            }
          }
        }

        for _ in 0..<(limit + 8) {
          stalled.append(
            try Self.openSocket(port: port, request: "GET /oauth/callback HTTP/1.1\r\n"))
        }
        let deadline = Date().addingTimeInterval(5)
        while await listener.handledConnectionCount < limit, Date() < deadline {
          try await Task.sleep(nanoseconds: 10_000_000)
        }
        // Give any extra credit time to deliver more connections.
        try await Task.sleep(nanoseconds: 300_000_000)
        let handled = await listener.handledConnectionCount
        let waiting = await listener.waitingConnectionCount
        XCTAssertEqual(handled, limit)
        XCTAssertLessThanOrEqual(waiting, limit)
      } catch {
        await listener.cancel()
        throw error
      }
      await listener.cancel()
    }

    // MARK: - URLSessionNativeHttpTransport

    func testTransportDoesNotFollowRedirects() async throws {
      try await withProvider { provider, base in
        let response = try await URLSessionNativeHttpTransport().execute(
          request: FfiHttpRequest(
            method: "GET", url: "\(base)/transport-redirect", headers: [], body: Data()),
          cancellation: FfiCancellationHandle())
        XCTAssertEqual(response.status, 302)
        let counts = await provider.transportRequestCounts()
        XCTAssertEqual(counts.redirectTargets, 0)
      }
    }

    func testTransportBypassesSuppliedCacheWithoutChangingConfiguration() async throws {
      try await withProvider { provider, base in
        let supplied = URLSessionConfiguration.ephemeral
        let cache = URLCache(memoryCapacity: 1024 * 1024, diskCapacity: 0)
        supplied.urlCache = cache
        supplied.requestCachePolicy = .returnCacheDataElseLoad
        let transport = URLSessionNativeHttpTransport(configuration: supplied)
        XCTAssertTrue(supplied.urlCache === cache)

        let url = URL(string: "\(base)/transport-cache")!
        let cached = HTTPURLResponse(
          url: url, statusCode: 200, httpVersion: "HTTP/1.1",
          headerFields: ["Cache-Control": "max-age=300"])!
        cache.storeCachedResponse(
          CachedURLResponse(response: cached, data: Data("stale".utf8)),
          for: URLRequest(url: url))
        for version in 1...2 {
          let response = try await transport.execute(
            request: FfiHttpRequest(
              method: "GET", url: url.absoluteString, headers: [], body: Data()),
            cancellation: FfiCancellationHandle())
          XCTAssertEqual(String(data: response.body, encoding: .utf8), "version-\(version)")
        }
        let counts = await provider.transportRequestCounts()
        XCTAssertEqual(counts.cacheRequests, 2)
      }
    }

    func testTransportRejectsCancelledRequest() async throws {
      try await withProvider { _, base in
        let cancelled = FfiCancellationHandle()
        cancelled.cancel()
        do {
          _ = try await URLSessionNativeHttpTransport().execute(
            request: FfiHttpRequest(
              method: "GET", url: "\(base)/transport-redirect", headers: [], body: Data()),
            cancellation: cancelled)
          XCTFail("cancelled transport request succeeded")
        } catch FfiError.Cancelled {
        }
      }
    }

    // MARK: - MacOSAuthorizationAdapter

    @MainActor
    func testStateMismatchIsRejectedAndAdapterCanBeReused() async throws {
      try await withProvider { _, base in
        let adapter = MacOSAuthorizationAdapter { url in
          var callback = URLComponents(string: try Self.redirectURI(in: url))!
          callback.queryItems = [
            URLQueryItem(name: "code", value: "code"),
            URLQueryItem(name: "state", value: "another-operation"),
          ]
          let (_, response) = try await URLSession.shared.data(from: callback.url!)
          XCTAssertEqual((response as? HTTPURLResponse)?.statusCode, 200)
        }
        for attempt in 1...2 {
          do {
            _ = try await adapter.authorize(
              configuration: try Self.configuration(base: base), options: Self.options,
              transport: URLSessionNativeHttpTransport())
            XCTFail("attempt \(attempt): state mismatch accepted")
          } catch FfiError.InvalidResponse {
          }
        }
      }
    }

    /// The complete unit-level flow: the opener plays the browser's role and
    /// navigates to the authorization URL, the mock provider answers with the
    /// callback redirect that URLSession follows into the adapter's listener,
    /// and `authorize` exchanges the code with the provider. The smoke app
    /// runs the same flow with a real browser; this is its unit-test record.
    @MainActor
    func testAuthorizeCompletesTokenExchangeWithMockProvider() async throws {
      try await withProvider { provider, base in
        let adapter = MacOSAuthorizationAdapter { url in
          let (_, response) = try await URLSession.shared.data(from: url)
          // The final response is the listener's, after the provider's 302.
          XCTAssertEqual((response as? HTTPURLResponse)?.statusCode, 200)
        }
        // The authorization outcome gets a bounded wait: the loopback
        // handler sends its 200 before it settles the callback wait, so a
        // regression there leaves the opener successful while authorize stays
        // suspended - the header timeout has already stopped and the
        // transport's deadline only applies once the token request begins.
        // The bounded wait fails the test and cancels the attempt on timeout,
        // whose cancellation handler stops the listener, instead of stalling
        // the suite until the job times out.
        let running = SettledAuthorize(adapter, try Self.configuration(base: base))
        defer { running.cancel() }
        running.start()
        guard let outcome = await running.waitUntilSettled() else {
          XCTFail("the authorize did not finish within the bounded wait")
          return
        }
        let authenticationState: FfiAuthenticationState
        switch outcome {
        case .success(let settledState):
          authenticationState = settledState
        case .failure(let error):
          XCTFail("the authorize failed: \(error)")
          return
        }
        let tokenResponse = await authenticationState.tokenResponse()
        XCTAssertEqual(tokenResponse.accessToken, "mock-access-token")
        XCTAssertEqual(tokenResponse.scope, "profile")
        try await provider.verifyCompletedFlow()
      }
    }

    /// While an `authorize` is suspended in the browser opener, a second call
    /// on the same adapter is rejected with
    /// `authorizationSessionAlreadyRunning`; once the first operation has
    /// finished, the adapter accepts a new one.
    ///
    /// Every attempt runs as an observable task and every wait is bounded, so
    /// a regression fails this test instead of stalling the suite: an
    /// `authorize` that fails before the opener, or a guard that lets a
    /// second one through, leaves attempts suspended in the gate, and the
    /// failure paths cancel them; the `defer` releases the gate so no opener
    /// outlives the test.
    @MainActor
    func testSecondAuthorizeWhileRunningIsRejectedAndAdapterIsReusable() async throws {
      let gate = OpenerGate()
      let adapter = MacOSAuthorizationAdapter { _ in
        gate.noteEntered()
        try await gate.waitUntilReleased()
        throw MacOSAuthorizationAdapterError.browserCouldNotBeOpened
      }
      let configuration = try Self.unreachableConfiguration()
      // Every exit releases the gate, so an opener suspended in
      // `waitUntilReleased` never outlives the test.
      defer { gate.release() }

      // The first attempt must reach the opener and stay suspended there. If
      // `authorize` fails first - listener startup, for example - the bounded
      // wait below fails the test and cancels the attempt instead of the
      // suite hanging on the gate.
      let first = SettledAuthorize(adapter, configuration)
      first.start()
      guard await gate.waitUntilEntered() else {
        first.cancel()
        XCTFail("the first authorize never reached the browser opener")
        return
      }

      // While the first operation is active, a second authorize must be
      // rejected. A regressed guard lets the second opener run and suspend
      // too; the bounded wait then fails the test instead of waiting for a
      // second call that only returns after the release below.
      let second = SettledAuthorize(adapter, configuration)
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
      case .failure(MacOSAuthorizationAdapterError.authorizationSessionAlreadyRunning):
        break
      case .failure(let error):
        XCTFail("the second authorize failed with \(error)")
        return
      }

      // Releasing lets the first opener finish: it throws, and the first
      // authorize fails with `browserCouldNotBeOpened`.
      gate.release()
      guard let firstOutcome = await first.waitUntilSettled() else {
        first.cancel()
        XCTFail("the first authorize did not finish after the gate was released")
        return
      }
      switch firstOutcome {
      case .success:
        XCTFail("the released first authorize succeeded")
        return
      case .failure(MacOSAuthorizationAdapterError.browserCouldNotBeOpened):
        break
      case .failure(let error):
        XCTFail("the first authorize failed with \(error) after the release")
        return
      }

      // The adapter cleared its running state: a third authorize reaches the
      // (already released) opener again and fails the same way.
      let third = SettledAuthorize(adapter, configuration)
      third.start()
      guard let thirdOutcome = await third.waitUntilSettled() else {
        third.cancel()
        XCTFail("the reused adapter did not finish the third authorize")
        return
      }
      switch thirdOutcome {
      case .success:
        XCTFail("the third authorize succeeded although the opener refuses")
        return
      case .failure(MacOSAuthorizationAdapterError.browserCouldNotBeOpened):
        break
      case .failure(let error):
        XCTFail("the reused adapter failed the third authorize with \(error)")
        return
      }
    }

    /// `cancel()` while `authorize` waits for the callback cancels the wait
    /// with `FfiError.Cancelled`, releases the listener's port, and leaves
    /// the adapter reusable.
    @MainActor
    func testCancelWhileWaitingForCallbackReturnsCancelledAndReleasesAdapter() async throws {
      let opened = OpenedRedirects()
      let adapter = MacOSAuthorizationAdapter { url in
        opened.uris.append(try Self.redirectURI(in: url))
        if opened.uris.count > 1 {
          // The reuse check below: the second opener call fails at once.
          throw MacOSAuthorizationAdapterError.browserCouldNotBeOpened
        }
      }
      let configuration = try Self.unreachableConfiguration()
      let running = SettledAuthorize(adapter, configuration)
      running.start()
      // Wait until the opener has run: the listener is up and the callback
      // wait is pending.
      let deadline = Date().addingTimeInterval(5)
      while opened.uris.isEmpty {
        guard Date() < deadline else {
          running.cancel()
          adapter.cancel()
          XCTFail("the browser opener never ran")
          return
        }
        try await Task.sleep(nanoseconds: 10_000_000)
      }
      adapter.cancel()
      // The cancellation outcome gets a bounded wait: if `cancel()` stops
      // cancelling the loopback listener, the test fails and cancels the
      // attempt - whose cancellation handler stops the listener - instead
      // of stalling the suite on a callback nobody sends.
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
      let port = try XCTUnwrap(URLComponents(string: opened.uris.first ?? "")?.port)
      try await Self.assertPortReleased(UInt16(port))
      // The adapter cleared its state: a new authorize reaches the opener
      // again (and fails it, as set up above).
      do {
        _ = try await adapter.authorize(
          configuration: configuration, options: Self.options,
          transport: URLSessionNativeHttpTransport())
        XCTFail("the reused adapter rejected the new authorize")
      } catch MacOSAuthorizationAdapterError.browserCouldNotBeOpened {
      }
    }

    @MainActor
    func testBrowserOpenFailureReturnsErrorAndReleasesListener() async throws {
      let opened = OpenedRedirects()
      let adapter = MacOSAuthorizationAdapter { url in
        opened.uris.append(try Self.redirectURI(in: url))
        throw MacOSAuthorizationAdapterError.browserCouldNotBeOpened
      }
      let configuration = try FfiServiceConfiguration(
        authorizationEndpoint: "https://idp.example/authorize",
        tokenEndpoint: "https://idp.example/token"
      )

      // The second attempt proves the adapter cleared its running state.
      for attempt in 1...2 {
        do {
          _ = try await adapter.authorize(
            configuration: configuration, options: Self.options,
            transport: URLSessionNativeHttpTransport())
          XCTFail("attempt \(attempt): authorization succeeded without a browser")
        } catch MacOSAuthorizationAdapterError.browserCouldNotBeOpened {
        }
      }

      XCTAssertEqual(opened.uris.count, 2)
      for redirectURI in opened.uris {
        let port = try XCTUnwrap(URLComponents(string: redirectURI)?.port)
        try await Self.assertPortReleased(UInt16(port))
      }
    }

    @MainActor
    func testDefaultOpenerFalseReturnsErrorAndReleasesListener() async throws {
      let opened = OpenedRedirects()
      // The default opener's wrapper, given an opener that refuses the URL
      // the way `NSWorkspace.shared.open` does, so no browser is launched.
      let adapter = MacOSAuthorizationAdapter(
        openAuthorizationURL: MacOSAuthorizationAdapter.browserOpener { url in
          opened.uris.append((try? Self.redirectURI(in: url)) ?? "")
          return false
        })
      let configuration = try FfiServiceConfiguration(
        authorizationEndpoint: "https://idp.example/authorize",
        tokenEndpoint: "https://idp.example/token"
      )

      // The second attempt proves the adapter cleared its running state.
      for attempt in 1...2 {
        do {
          _ = try await adapter.authorize(
            configuration: configuration, options: Self.options,
            transport: URLSessionNativeHttpTransport())
          XCTFail("attempt \(attempt): authorization succeeded without a browser")
        } catch MacOSAuthorizationAdapterError.browserCouldNotBeOpened {
        }
      }

      XCTAssertEqual(opened.uris.count, 2)
      for redirectURI in opened.uris {
        let port = try XCTUnwrap(URLComponents(string: redirectURI)?.port)
        try await Self.assertPortReleased(UInt16(port))
      }
    }

    // MARK: - Redirect template validation (docs/loopback-callback.md)

    /// The accepted form `http://127.0.0.1/<path>[?<query>]`: the listener
    /// starts and the bound port is substituted into the redirect URI. The
    /// opener records that URI and then fails, so no token exchange runs.
    @MainActor
    func testRedirectTemplateAcceptsIPv4LoopbackWithoutPort() async throws {
      let cases: [(template: String, path: String, query: String?)] = [
        ("http://127.0.0.1/oauth/callback", "/oauth/callback", nil),
        // An empty path becomes `/`.
        ("http://127.0.0.1", "/", nil),
        ("http://127.0.0.1/oauth/callback?tenant=a", "/oauth/callback", "tenant=a"),
      ]
      for testCase in cases {
        let opened = OpenedRedirects()
        let adapter = MacOSAuthorizationAdapter { url in
          opened.uris.append(try Self.redirectURI(in: url))
          throw MacOSAuthorizationAdapterError.browserCouldNotBeOpened
        }
        do {
          _ = try await adapter.authorize(
            configuration: try Self.unreachableConfiguration(),
            options: Self.authorizationOptions(redirectURI: testCase.template),
            transport: URLSessionNativeHttpTransport())
          XCTFail("\(testCase.template): authorization succeeded without a browser")
        } catch MacOSAuthorizationAdapterError.browserCouldNotBeOpened {
        }
        XCTAssertEqual(opened.uris.count, 1, testCase.template)
        let redirect = try XCTUnwrap(
          opened.uris.first.flatMap(URLComponents.init(string:)), testCase.template)
        XCTAssertEqual(redirect.scheme, "http", testCase.template)
        XCTAssertEqual(redirect.host, "127.0.0.1", testCase.template)
        XCTAssertNotNil(redirect.port, testCase.template)
        XCTAssertEqual(redirect.percentEncodedPath, testCase.path, testCase.template)
        XCTAssertEqual(redirect.percentEncodedQuery, testCase.query, testCase.template)
      }
    }

    /// The accepted form `http://[::1]/<path>[?<query>]` (RFC 8252 §7.3):
    /// the listener binds `::1` and the bound port is substituted into the
    /// redirect URI in its bracketed form.
    @MainActor
    func testRedirectTemplateAcceptsIPv6LoopbackWithoutPort() async throws {
      let cases: [(template: String, path: String, query: String?)] = [
        ("http://[::1]/oauth/callback", "/oauth/callback", nil),
        // An empty path becomes `/`.
        ("http://[::1]", "/", nil),
        ("http://[::1]/oauth/callback?tenant=a", "/oauth/callback", "tenant=a"),
      ]
      for testCase in cases {
        let opened = OpenedRedirects()
        let adapter = MacOSAuthorizationAdapter { url in
          opened.uris.append(try Self.redirectURI(in: url))
          throw MacOSAuthorizationAdapterError.browserCouldNotBeOpened
        }
        do {
          _ = try await adapter.authorize(
            configuration: try Self.unreachableConfiguration(),
            options: Self.authorizationOptions(redirectURI: testCase.template),
            transport: URLSessionNativeHttpTransport())
          XCTFail("\(testCase.template): authorization succeeded without a browser")
        } catch MacOSAuthorizationAdapterError.browserCouldNotBeOpened {
        }
        XCTAssertEqual(opened.uris.count, 1, testCase.template)
        let redirect = try XCTUnwrap(
          opened.uris.first.flatMap(URLComponents.init(string:)), testCase.template)
        XCTAssertEqual(redirect.scheme, "http", testCase.template)
        XCTAssertEqual(redirect.host, "[::1]", testCase.template)
        XCTAssertNotNil(redirect.port, testCase.template)
        XCTAssertEqual(redirect.percentEncodedPath, testCase.path, testCase.template)
        XCTAssertEqual(redirect.percentEncodedQuery, testCase.query, testCase.template)
      }
    }

    /// The adapter-level IPv6 check (RFC 8252 §7.3): an `http://[::1]`
    /// template must actually bind the listener on `::1`. The browser hook
    /// connects to the advertised `[::1]:<port>` over IPv6 and sends a
    /// matching callback with a mismatched state, so `authorize` fails in
    /// the core callback validation. A binding regression (the URI
    /// advertises `[::1]` while the listener stays IPv4) makes the hook's
    /// connect fail immediately, or its bounded `readResponse` throw, so
    /// the test fails instead of hanging.
    @MainActor
    func testIPv6RedirectTemplateBindsListenerAndReachesCoreValidation() async throws {
      let adapter = MacOSAuthorizationAdapter { url in
        let redirect = try Self.redirectURI(in: url)
        let port = try XCTUnwrap(URLComponents(string: redirect)?.port)
        let socket = try Self.openSocketIPv6(
          port: UInt16(port),
          request:
            "GET /oauth/callback?code=c&state=another-operation HTTP/1.1\r\nHost: [::1]:\(port)\r\n\r\n"
        )
        defer { Darwin.close(socket) }
        let response = try Self.readResponse(from: socket)
        XCTAssertTrue(response.hasPrefix("HTTP/1.1 200"), "response was: \(response)")
      }
      do {
        _ = try await adapter.authorize(
          configuration: try Self.unreachableConfiguration(),
          options: Self.authorizationOptions(redirectURI: "http://[::1]/oauth/callback"),
          transport: URLSessionNativeHttpTransport())
        XCTFail("a state-mismatched IPv6 callback was accepted")
      } catch FfiError.InvalidResponse {
        // The callback passed through the IPv6 listener and reached the core
        // callback validation.
      } catch {
        XCTFail("expected FfiError.InvalidResponse, got \(error)")
        throw error
      }
    }

    /// The rejected forms the specification lists, plus the macOS side of
    /// D11 (explicit default port) and D12 (another spelling of 127.0.0.1).
    /// Each is rejected before the listener starts, so the browser is never
    /// opened.
    @MainActor
    func testRedirectTemplateRejectsFormsTheSpecificationRejects() async throws {
      let templates = [
        "http://localhost/oauth/callback",
        "http://127.0.0.2/oauth/callback",
        "http://192.0.2.1/oauth/callback",
        "https://127.0.0.1/oauth/callback",
        "http://127.0.0.1:8080/oauth/callback",
        "http://user@127.0.0.1/oauth/callback",
        "http://user:secret@127.0.0.1/oauth/callback",
        "http://127.0.0.1/oauth/callback#fragment",
        // D11: macOS rejects the explicit default port; Windows accepts it.
        "http://127.0.0.1:80/oauth/callback",
        // D12: macOS compares the host as written; Windows canonicalizes it.
        "http://127.1/oauth/callback",
        // The IPv6 loopback host is accepted portless only, like IPv4.
        "http://[::1]:8080/oauth/callback",
        "http://[::1]:80/oauth/callback",
        // D12 for IPv6: macOS compares the host as written, so another
        // spelling of ::1 is rejected; Windows canonicalizes it.
        "http://[0:0:0:0:0:0:0:1]/oauth/callback",
      ]
      let opened = OpenedRedirects()
      let adapter = MacOSAuthorizationAdapter { url in
        opened.uris.append((try? Self.redirectURI(in: url)) ?? url.absoluteString)
        throw MacOSAuthorizationAdapterError.browserCouldNotBeOpened
      }
      for template in templates {
        do {
          _ = try await adapter.authorize(
            configuration: try Self.unreachableConfiguration(),
            options: Self.authorizationOptions(redirectURI: template),
            transport: URLSessionNativeHttpTransport())
          XCTFail("\(template): authorization succeeded")
        } catch MacOSAuthorizationAdapterError.invalidLoopbackRedirectURI {
        } catch {
          XCTFail("\(template): expected invalidLoopbackRedirectURI, got \(error)")
        }
      }
      XCTAssertEqual(opened.uris, [], "a rejected template opened the browser")
    }

    // MARK: - Read threshold (docs/loopback-callback.md, "Routing a request")

    /// A request that reaches the 16 KiB read threshold without `\r\n\r\n`
    /// gets `400` and the wait continues, even though its path matches. The
    /// total is fixed, so the result does not depend on where TCP read
    /// boundaries fall; the wait-continues check is the delivery of a later
    /// matching callback.
    func testReadThresholdRejectsUnterminatedRequestAndTheWaitContinues() async throws {
      let threshold = 16 * 1024
      let listener = try LoopbackHTTPListener(callbackPath: "/oauth/callback")
      let port = try await listener.start()
      let callbackTask = Task {
        try await listener.waitForCallback()
      }
      // Bounds the callback wait so that a regression fails the test instead
      // of hanging the suite.
      let watchdog = Task {
        try? await Task.sleep(nanoseconds: 15_000_000_000)
        guard !Task.isCancelled else { return }
        await listener.cancel()
      }
      defer { watchdog.cancel() }

      do {
        // Exactly the threshold, so the listener reads every byte sent and
        // the close after the response does not reset the connection.
        let oversizePrefix = "GET /oauth/callback?code=oversize&state=s HTTP/1.1\r\nX-Padding: "
        let oversize =
          oversizePrefix + String(repeating: "a", count: threshold - oversizePrefix.utf8.count)
        XCTAssertEqual(oversize.utf8.count, threshold)
        XCTAssertNil(oversize.range(of: "\r\n\r\n"))
        let oversizeSocket = try Self.openSocket(port: port, request: oversize)
        defer { Darwin.close(oversizeSocket) }
        let oversizeResponse = try Self.readResponse(from: oversizeSocket)
        XCTAssertTrue(
          oversizeResponse.hasPrefix("HTTP/1.1 400"),
          "response was: \(oversizeResponse.prefix(80))")

        // The wait still accepts a matching callback afterwards.
        let callback =
          "GET /oauth/callback?code=after-threshold&state=s HTTP/1.1\r\nHost: 127.0.0.1:\(port)\r\n\r\n"
        let socket = try Self.openSocket(port: port, request: callback)
        defer { Darwin.close(socket) }
        let response = try Self.readResponse(from: socket)
        XCTAssertTrue(response.hasPrefix("HTTP/1.1 200"), "response was: \(response.prefix(80))")
      } catch {
        await listener.cancel()
        throw error
      }

      let callback = URLComponents(string: try await callbackTask.value)
      XCTAssertEqual(callback?.path, "/oauth/callback")
      XCTAssertEqual(callback?.queryItems?.first { $0.name == "code" }?.value, "after-threshold")
    }

    /// The ordering cases of the read threshold from
    /// `docs/loopback-callback.md`, "Routing a request", driven through
    /// `LoopbackHTTPListener.readDecision` with controlled chunks: no socket,
    /// no timing, and no dependence on TCP read boundaries. The maximum
    /// delivery size is `maximumRequestSize` (16 KiB), so a macOS listener
    /// can receive up to 32767 bytes before it gives up.
    func testReadDecisionDecidesThresholdAndFinalReadFromControlledChunks() {
      let threshold = 16 * 1024

      // Below the threshold without a terminator: read again.
      XCTAssertEqual(
        LoopbackHTTPListener.readDecision(
          Data(repeating: 0x61, count: threshold - 1), failed: false, isComplete: false),
        .keepReading)

      // The threshold reached without a terminator: reject. Both maximum
      // received totals.
      XCTAssertEqual(
        LoopbackHTTPListener.readDecision(
          Data(repeating: 0x61, count: threshold), failed: false, isComplete: false),
        .reject)
      XCTAssertEqual(
        LoopbackHTTPListener.readDecision(
          Data(repeating: 0x61, count: 32767), failed: false, isComplete: false),
        .reject)

      // A failed or finished peer rejects even below the threshold.
      XCTAssertEqual(
        LoopbackHTTPListener.readDecision(
          Data(repeating: 0x61, count: 10), failed: true, isComplete: false),
        .reject)
      XCTAssertEqual(
        LoopbackHTTPListener.readDecision(
          Data(repeating: 0x61, count: 10), failed: false, isComplete: true),
        .reject)

      // A terminator that arrives in the delivery taking the total past the
      // threshold: the first part stays one byte below the threshold, then a
      // single 4-byte chunk delivers the terminator (total 16387).
      var first = Data(repeating: 0x62, count: threshold - 1)
      XCTAssertEqual(
        LoopbackHTTPListener.readDecision(first, failed: false, isComplete: false),
        .keepReading)
      first.append(Data([13, 10, 13, 10]))
      XCTAssertEqual(
        LoopbackHTTPListener.readDecision(first, failed: false, isComplete: false),
        .terminatorFound(at: threshold - 1))

      // A terminator split across two deliveries is still found: the decision
      // searches everything received so far, not just the last delivery.
      var split = Data("GET /callback HTTP/1.1\r\nX-Padding: a\r\n\r".utf8)
      XCTAssertEqual(
        LoopbackHTTPListener.readDecision(split, failed: false, isComplete: false),
        .keepReading)
      split.append(10)
      XCTAssertEqual(
        LoopbackHTTPListener.readDecision(split, failed: false, isComplete: false),
        .terminatorFound(at: split.count - 4))

      // The macOS side: one 16 KiB delivery containing the terminator takes
      // the total past 16 KiB and is still parsed; bytes after the terminator
      // in the same delivery do not change the decision.
      var accumulated = Data(repeating: 0x64, count: threshold - 100)
      var delivery = Data([13, 10, 13, 10])
      delivery.append(Data(repeating: 0x64, count: threshold - 4))
      accumulated.append(delivery)
      XCTAssertEqual(delivery.count, threshold)
      XCTAssertGreaterThan(accumulated.count, threshold)
      XCTAssertEqual(
        LoopbackHTTPListener.readDecision(accumulated, failed: false, isComplete: false),
        .terminatorFound(at: threshold - 100))
    }

    // MARK: - Helpers

    @MainActor
    private final class OpenedRedirects {
      var uris: [String] = []
    }

    /// A browser-opener gate for tests: `noteEntered()` records that the
    /// opener ran, `waitUntilEntered()` polls for that within a bounded time,
    /// and the opener then suspends in `waitUntilReleased()` until
    /// `release()`. The release wait also ends when its task is cancelled, so
    /// a cancelled attempt unwinds instead of pinning the suite on a
    /// continuation. Main-actor only, like the closures that use it.
    @MainActor
    private final class OpenerGate {
      private var entered = false
      private var released = false

      func noteEntered() {
        entered = true
      }

      /// Polls until the opener has run, giving up after five seconds.
      func waitUntilEntered() async -> Bool {
        let deadline = Date().addingTimeInterval(5)
        while !entered {
          guard Date() < deadline else { return false }
          try? await Task.sleep(nanoseconds: 10_000_000)
        }
        return true
      }

      /// Suspends until `release()`, or until this task is cancelled: the
      /// cancellation ends the wait so a cancelled attempt cannot pin the
      /// suite. Throws `CancellationError` when cancelled.
      func waitUntilReleased() async throws {
        while !released {
          try Task.checkCancellation()
          try? await Task.sleep(nanoseconds: 10_000_000)
        }
      }

      func release() {
        released = true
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
      private let adapter: MacOSAuthorizationAdapter
      private let configuration: FfiServiceConfiguration
      private var task: Task<Void, Never>?
      private var settled = false
      private var outcome: Result<FfiAuthenticationState, any Error>?

      init(_ adapter: MacOSAuthorizationAdapter, _ configuration: FfiServiceConfiguration) {
        self.adapter = adapter
        self.configuration = configuration
      }

      /// Starts the attempt as a task in the current isolation.
      func start() {
        task = Task {
          do {
            let state = try await adapter.authorize(
              configuration: configuration, options: MacOSAuthorizationAdapterTests.options,
              transport: URLSessionNativeHttpTransport())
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

      /// Cancels the attempt; the gate's cancellation-aware release wait lets
      /// a suspended opener unwind.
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

    private static let options = authorizationOptions(
      redirectURI: "http://127.0.0.1/oauth/callback")

    private static func authorizationOptions(redirectURI: String) -> FfiAuthorizationOptions {
      FfiAuthorizationOptions(
        clientId: "macos-smoke-client",
        redirectUri: redirectURI,
        scopes: ["profile"],
        additionalParameters: [],
        additionalTokenParameters: []
      )
    }

    /// Endpoints that are never contacted: the template tests end before the
    /// token exchange.
    private static func unreachableConfiguration() throws -> FfiServiceConfiguration {
      try FfiServiceConfiguration(
        authorizationEndpoint: "https://idp.example/authorize",
        tokenEndpoint: "https://idp.example/token"
      )
    }

    private static func configuration(base: String) throws -> FfiServiceConfiguration {
      try FfiServiceConfiguration(
        authorizationEndpoint: "\(base)/authorize",
        tokenEndpoint: "\(base)/token"
      )
    }

    /// Runs `body` in the caller's isolation (the main actor for the adapter
    /// tests), so the Swift 6 language mode does not have to send the test
    /// case or the closure to another isolation domain.
    private func withProvider(
      isolation: isolated (any Actor)? = #isolation,
      _ body: (MacOSMockOAuthProvider, String) async throws -> Void
    ) async throws {
      let provider = try MacOSMockOAuthProvider()
      let port = try await provider.start()
      do {
        try await body(provider, "http://127.0.0.1:\(port)")
      } catch {
        await provider.stop()
        throw error
      }
      await provider.stop()
    }

    private static func redirectURI(in authorizationURL: URL) throws -> String {
      let components = URLComponents(url: authorizationURL, resolvingAgainstBaseURL: false)
      return try XCTUnwrap(components?.queryItems?.first { $0.name == "redirect_uri" }?.value)
    }

    /// Waits until nothing accepts connections on `port`. The listener is
    /// cancelled before `authorize` returns, but the socket closes on the
    /// listener's queue shortly after.
    private static func assertPortReleased(
      _ port: UInt16, file: StaticString = #filePath, line: UInt = #line
    ) async throws {
      let deadline = Date().addingTimeInterval(5)
      while Date() < deadline {
        guard let socket = try? openSocket(port: port, request: "") else {
          return
        }
        Darwin.close(socket)
        try await Task.sleep(nanoseconds: 50_000_000)
      }
      XCTFail("loopback listener on port \(port) still accepts connections", file: file, line: line)
    }

    private static func openSocket(port: UInt16, request: String) throws -> Int32 {
      let socket = Darwin.socket(AF_INET, SOCK_STREAM, 0)
      guard socket >= 0 else { throw URLError(.cannotConnectToHost) }
      var address = sockaddr_in()
      address.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
      address.sin_family = sa_family_t(AF_INET)
      address.sin_port = port.bigEndian
      address.sin_addr.s_addr = inet_addr("127.0.0.1")
      let connected = withUnsafePointer(to: &address) { pointer in
        pointer.withMemoryRebound(to: sockaddr.self, capacity: 1) {
          Darwin.connect(socket, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
        }
      }
      guard connected == 0 else {
        Darwin.close(socket)
        throw URLError(.cannotConnectToHost)
      }
      let bytes = Array(request.utf8)
      let sent = bytes.withUnsafeBytes { Darwin.send(socket, $0.baseAddress, $0.count, 0) }
      guard sent == bytes.count else {
        Darwin.close(socket)
        throw URLError(.networkConnectionLost)
      }
      return socket
    }

    /// `openSocket` for the IPv6 loopback address `::1`.
    private static func openSocketIPv6(port: UInt16, request: String) throws -> Int32 {
      let socket = Darwin.socket(AF_INET6, SOCK_STREAM, 0)
      guard socket >= 0 else { throw URLError(.cannotConnectToHost) }
      var address = sockaddr_in6()
      address.sin6_len = UInt8(MemoryLayout<sockaddr_in6>.size)
      address.sin6_family = sa_family_t(AF_INET6)
      address.sin6_port = port.bigEndian
      _ = inet_pton(AF_INET6, "::1", &address.sin6_addr)
      let connected = withUnsafePointer(to: &address) { pointer in
        pointer.withMemoryRebound(to: sockaddr.self, capacity: 1) {
          Darwin.connect(socket, $0, socklen_t(MemoryLayout<sockaddr_in6>.size))
        }
      }
      guard connected == 0 else {
        Darwin.close(socket)
        throw URLError(.cannotConnectToHost)
      }
      let bytes = Array(request.utf8)
      let sent = bytes.withUnsafeBytes { Darwin.send(socket, $0.baseAddress, $0.count, 0) }
      guard sent == bytes.count else {
        Darwin.close(socket)
        throw URLError(.networkConnectionLost)
      }
      return socket
    }

    /// Waits until the peer closes `socket`, failing if it sends any byte
    /// or keeps the connection open for 5 seconds.
    private static func assertClosedWithoutResponse(
      _ socket: Int32, file: StaticString = #filePath, line: UInt = #line
    ) throws {
      var timeout = timeval(tv_sec: 5, tv_usec: 0)
      Darwin.setsockopt(
        socket, SOL_SOCKET, SO_RCVTIMEO, &timeout,
        socklen_t(MemoryLayout<timeval>.size)
      )
      var byte: UInt8 = 0
      let count = Darwin.recv(socket, &byte, 1, 0)
      if count > 0 {
        XCTFail("the connection received a response", file: file, line: line)
      } else if count < 0, errno == EAGAIN || errno == EWOULDBLOCK {
        XCTFail("the connection was not closed", file: file, line: line)
      }
    }

    /// Reads everything the peer sends until it closes the connection,
    /// failing after a bounded time instead of hanging the suite.
    private static func readResponse(
      from socket: Int32, timeoutSeconds: Int = 5
    ) throws -> String {
      var timeout = timeval(tv_sec: timeoutSeconds, tv_usec: 0)
      Darwin.setsockopt(
        socket, SOL_SOCKET, SO_RCVTIMEO, &timeout,
        socklen_t(MemoryLayout<timeval>.size)
      )
      var data = Data()
      var buffer = [UInt8](repeating: 0, count: 4096)
      while true {
        let count = Darwin.recv(socket, &buffer, buffer.count, 0)
        guard count >= 0 else {
          throw URLError(.networkConnectionLost)
        }
        if count == 0 { break }
        data.append(contentsOf: buffer[0..<count])
      }
      return String(data: data, encoding: .utf8) ?? String(decoding: data, as: UTF8.self)
    }
  }
#endif
