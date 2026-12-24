#if os(macOS)
  import Foundation
  import Network
  @testable import NativeOIDC
  import XCTest

  /// Overall-deadline behavior of `URLSessionNativeHttpTransport` against a
  /// scripted loopback server. The transport's 60-second
  /// `timeoutIntervalForResource` is shortened through the internal
  /// initializer; the inactivity timeout (`timeoutIntervalForRequest`,
  /// 60 seconds for `.ephemeral`) stays at its default, so a request that
  /// keeps receiving data past the deadline can only be ended by the
  /// overall deadline.
  final class URLSessionNativeHttpTransportTests: XCTestCase {
    private static let shortDeadline: TimeInterval = 2

    private func request(port: UInt16) -> FfiHttpRequest {
      FfiHttpRequest(
        method: "GET",
        url: "http://127.0.0.1:\(port)/",
        headers: [],
        body: Data()
      )
    }

    /// Polls `predicate` until it returns `true` or the budget of
    /// `nanoseconds` is exhausted (which then returns `false`), so a
    /// regressed assertion fails instead of the suite hanging.
    private func waitUntil(
      _ nanoseconds: UInt64,
      _ predicate: @Sendable () async -> Bool
    ) async -> Bool {
      let deadline = ContinuousClock.now.advanced(by: .microseconds(Int(nanoseconds / 1000)))
      while true {
        if await predicate() {
          return true
        }
        if ContinuousClock.now >= deadline {
          return false
        }
        try? await Task.sleep(for: .milliseconds(20))
      }
    }

    func testStalledResponseFailsWithTransportFailure() async throws {
      let server = ScriptedLoopbackServer(behavior: .stall)
      let port = try await server.start()
      defer {
        Task { await server.stop() }
      }

      let transport = URLSessionNativeHttpTransport(
        configuration: .ephemeral,
        requestDeadline: Self.shortDeadline
      )
      let cancellation = FfiCancellationHandle()
      let httpRequest = request(port: port)
      let execute = Task {
        try await transport.execute(
          request: httpRequest,
          cancellation: cancellation
        )
      }
      // Bounds the test: if the deadline regressed and the request never
      // failed, the watchdog cancels it, so the assertion below fails
      // instead of the suite hanging.
      let watchdog = Task {
        try? await Task.sleep(nanoseconds: 10_000_000_000)
        guard !Task.isCancelled else { return }
        execute.cancel()
      }
      defer { watchdog.cancel() }

      let requestReachedServer =
        await waitUntil(5_000_000_000) { await server.requestAccepted }
      XCTAssertTrue(requestReachedServer, "the server never read the request")
      do {
        _ = try await execute.value
        XCTFail("a response stalling before headers completed")
      } catch let error as FfiError {
        guard case FfiError.TransportFailure = error else {
          XCTFail("expected a transport failure, got \(error)")
          return
        }
      } catch {
        XCTFail("the stalled response failed with an unexpected error: \(error)")
        return
      }

      // The deadline must not mark the shared host cancellation handle.
      XCTAssertFalse(
        cancellation.isCancelled(),
        "the timeout marked the shared cancellation handle as cancelled"
      )
      // The failed load must close the connection, releasing the transport.
      let clientDisconnected = await waitUntil(5_000_000_000) {
        await server.connectionClosed
      }
      XCTAssertTrue(clientDisconnected, "the server never observed the client disconnect")
    }

    func testTricklingBodyFailsWithTransportFailure() async throws {
      // Headers promise 1000 bytes; only a few arrive up front, and the rest
      // trickles in a byte every 200 ms forever, so the inactivity timeout
      // never fires.
      let headersAndPartialBody = Data(
        "HTTP/1.1 200 OK\r\nContent-Length: 1000\r\nConnection: keep-alive\r\n\r\npartial"
          .utf8
      )
      let server = ScriptedLoopbackServer(behavior: .trickle(headersAndPartialBody))
      let port = try await server.start()
      defer {
        Task { await server.stop() }
      }

      let transport = URLSessionNativeHttpTransport(
        configuration: .ephemeral,
        requestDeadline: Self.shortDeadline
      )
      let httpRequest = request(port: port)
      let execute = Task {
        try await transport.execute(
          request: httpRequest,
          cancellation: FfiCancellationHandle()
        )
      }
      let watchdog = Task {
        try? await Task.sleep(nanoseconds: 10_000_000_000)
        guard !Task.isCancelled else { return }
        execute.cancel()
      }
      defer { watchdog.cancel() }

      let requestReachedServer =
        await waitUntil(5_000_000_000) { await server.requestAccepted }
      XCTAssertTrue(requestReachedServer, "the server never read the request")
      do {
        _ = try await execute.value
        XCTFail("a response body that keeps delivering data past the deadline completed")
      } catch let error as FfiError {
        guard case FfiError.TransportFailure = error else {
          XCTFail("expected a transport failure, got \(error)")
          return
        }
      } catch {
        XCTFail("the trickling response failed with an unexpected error: \(error)")
        return
      }

      let clientDisconnected = await waitUntil(5_000_000_000) {
        await server.connectionClosed
      }
      XCTAssertTrue(clientDisconnected, "the server never observed the client disconnect")
    }

    func testHostCancellationBeforeTheDeadlineReturnsCancelled() async throws {
      // A deadline far beyond the test's horizon: only the host cancellation
      // can end the request, so the result must be Cancelled, not a timeout.
      let server = ScriptedLoopbackServer(behavior: .stall)
      let port = try await server.start()
      defer {
        Task { await server.stop() }
      }
      let cancellation = FfiCancellationHandle()

      let transport = URLSessionNativeHttpTransport(
        configuration: .ephemeral,
        requestDeadline: 60
      )
      let httpRequest = request(port: port)
      let execute = Task {
        try await transport.execute(
          request: httpRequest,
          cancellation: cancellation
        )
      }

      let requestReachedServer =
        await waitUntil(5_000_000_000) { await server.requestAccepted }
      XCTAssertTrue(requestReachedServer, "the server never read the request")
      cancellation.cancel()
      do {
        _ = try await execute.value
        XCTFail("a cancelled request completed")
      } catch let error as FfiError {
        guard case FfiError.Cancelled = error else {
          XCTFail("expected a cancellation, got \(error)")
          return
        }
      } catch {
        XCTFail("the cancelled request failed with an unexpected error: \(error)")
      }
    }

    func testSuccessfulRequestCompletesWithinTheDeadline() async throws {
      let response = Data(
        "HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nabcd".utf8
      )
      let server = ScriptedLoopbackServer(behavior: .respond(response))
      let port = try await server.start()
      defer {
        Task { await server.stop() }
      }

      let transport = URLSessionNativeHttpTransport(
        configuration: .ephemeral,
        requestDeadline: Self.shortDeadline
      )
      let httpRequest = request(port: port)
      let execute = Task {
        try await transport.execute(
          request: httpRequest,
          cancellation: FfiCancellationHandle()
        )
      }
      let watchdog = Task {
        try? await Task.sleep(nanoseconds: 10_000_000_000)
        guard !Task.isCancelled else { return }
        execute.cancel()
      }
      defer { watchdog.cancel() }

      do {
        let result = try await execute.value
        XCTAssertEqual(result.status, 200)
        XCTAssertEqual(result.body, Data("abcd".utf8))
      } catch let error as FfiError {
        XCTFail("a successful request failed: \(error)")
      } catch {
        XCTFail("a successful request failed with an unexpected error: \(error)")
      }
    }

    // MARK: - Stubbed responses (URLProtocol)

    /// A transport whose session routes every request through
    /// `StubURLProtocol`: the internal initializer's configuration copy keeps
    /// `protocolClasses`, so no request reaches the network.
    private func stubbedTransport(
      requestDeadline: TimeInterval = URLSessionNativeHttpTransportTests.shortDeadline
    ) -> URLSessionNativeHttpTransport {
      let configuration = URLSessionConfiguration.ephemeral
      configuration.protocolClasses = [StubURLProtocol.self]
      configuration.timeoutIntervalForRequest = 5
      return URLSessionNativeHttpTransport(
        configuration: configuration, requestDeadline: requestDeadline)
    }

    private func stubRequest(url: String) -> FfiHttpRequest {
      FfiHttpRequest(method: "GET", url: url, headers: [], body: Data())
    }

    func testInvalidRequestUrlIsRejected() async throws {
      // The stub must never see a request: the URL fails to parse first. The
      // `.hang` script only bounds the test if that assumption regresses.
      StubURLProtocol.harness.reset(.hang)
      let transport = stubbedTransport()
      do {
        _ = try await transport.execute(
          request: stubRequest(url: "https://exa mple.invalid/"),
          cancellation: FfiCancellationHandle())
        XCTFail("an unparseable request URL was accepted")
      } catch let error as FfiError {
        guard case FfiError.InvalidInput(let message) = error else {
          XCTFail("expected an invalid input, got \(error)")
          return
        }
        XCTAssertEqual(message, "HTTP request URL is invalid")
      }
    }

    func testNonUtf8HeaderValueIsRejected() async throws {
      // 0xC3 0x28 is not valid UTF-8 (0xC3 expects a continuation byte).
      StubURLProtocol.harness.reset(.hang)
      let transport = stubbedTransport()
      do {
        _ = try await transport.execute(
          request: FfiHttpRequest(
            method: "GET", url: "https://example.invalid/",
            headers: [FfiHttpHeader(name: "X-Bad", value: Data([0xC3, 0x28]))],
            body: Data()),
          cancellation: FfiCancellationHandle())
        XCTFail("a non-UTF-8 header value was accepted")
      } catch let error as FfiError {
        guard case FfiError.InvalidInput(let message) = error else {
          XCTFail("expected an invalid input, got \(error)")
          return
        }
        XCTAssertEqual(message, "HTTP header value is not valid UTF-8")
      }
    }

    func testRequestIsSentWithHeadersAndBodyAndResponseIsMapped() async throws {
      let response = HTTPURLResponse(
        url: URL(string: "https://example.invalid/token")!,
        statusCode: 201, httpVersion: "HTTP/1.1",
        headerFields: ["Content-Type": "application/json", "X-Reply": "yes"])!
      StubURLProtocol.harness.reset(.response(response, Data("{\"ok\":true}".utf8)))
      let transport = stubbedTransport()
      let result = try await transport.execute(
        request: FfiHttpRequest(
          method: "POST", url: "https://example.invalid/token",
          headers: [
            FfiHttpHeader(
              name: "Content-Type", value: Data("application/x-www-form-urlencoded".utf8)),
            FfiHttpHeader(name: "X-Trace", value: Data("abc".utf8)),
          ],
          body: Data("grant_type=authorization_code".utf8)),
        cancellation: FfiCancellationHandle())

      // The stub received the method, URL, headers, and body. URLSession may
      // hand the body to a URLProtocol as a stream instead of `httpBody`.
      let sent = StubURLProtocol.harness.capturedRequest
      XCTAssertEqual(sent?.httpMethod, "POST")
      XCTAssertEqual(sent?.url?.absoluteString, "https://example.invalid/token")
      XCTAssertEqual(
        sent?.value(forHTTPHeaderField: "Content-Type"), "application/x-www-form-urlencoded")
      XCTAssertEqual(sent?.value(forHTTPHeaderField: "X-Trace"), "abc")
      XCTAssertEqual(Self.body(of: sent), Data("grant_type=authorization_code".utf8))

      // The response status, body, and headers map onto FfiHttpResponse.
      XCTAssertEqual(result.status, 201)
      XCTAssertEqual(result.body, Data("{\"ok\":true}".utf8))
      let reply = result.headers.first { $0.name == "X-Reply" }
      XCTAssertEqual(reply.map { String(data: $0.value, encoding: .utf8) }, "yes")
      let contentType = result.headers.first { $0.name == "Content-Type" }
      XCTAssertEqual(
        contentType.map { String(data: $0.value, encoding: .utf8) }, "application/json")
    }

    /// The body of a request as delivered to a `URLProtocol`: `httpBody` when
    /// present, otherwise the contents of `httpBodyStream`.
    private static func body(of request: URLRequest?) -> Data {
      guard let request else { return Data() }
      if let httpBody = request.httpBody {
        return httpBody
      }
      guard let stream = request.httpBodyStream else { return Data() }
      stream.open()
      defer { stream.close() }
      var data = Data()
      var buffer = [UInt8](repeating: 0, count: 4096)
      while stream.hasBytesAvailable {
        let read = stream.read(&buffer, maxLength: buffer.count)
        guard read > 0 else { break }
        data.append(contentsOf: buffer[0..<read])
      }
      return data
    }

    func testNonHttpResponseIsTransportFailure() async throws {
      StubURLProtocol.harness.reset(.nonHTTPResponse(Data("plain".utf8)))
      let transport = stubbedTransport()
      do {
        _ = try await transport.execute(
          request: stubRequest(url: "https://example.invalid/"),
          cancellation: FfiCancellationHandle())
        XCTFail("a non-HTTP response completed")
      } catch let error as FfiError {
        // The transport's non-HTTP throw sits inside its own `do`/`catch`,
        // so the message arrives double-wrapped through
        // `error.localizedDescription`; the case is what this test pins.
        guard case FfiError.TransportFailure = error else {
          XCTFail("expected a transport failure, got \(error)")
          return
        }
      }
    }

    func testCancelledUrLErrorWithoutHostCancellationMapsToTimeout() async throws {
      // URLSession reports the resource deadline as a `.cancelled` URLError
      // even though the host never cancelled; the stub fails the load the
      // same way, so the mapping runs without waiting for a deadline.
      StubURLProtocol.harness.reset(.fail(URLError(.cancelled)))
      let transport = stubbedTransport()
      let cancellation = FfiCancellationHandle()
      do {
        _ = try await transport.execute(
          request: stubRequest(url: "https://example.invalid/"),
          cancellation: cancellation)
        XCTFail("a cancelled load completed")
      } catch let error as FfiError {
        guard case FfiError.TransportFailure(let message) = error else {
          XCTFail("expected a transport failure, got \(error)")
          return
        }
        XCTAssertEqual(message, "HTTP request timed out")
      }
      XCTAssertFalse(
        cancellation.isCancelled(), "the timeout marked the host cancellation handle")
    }

    func testCancellingInFlightRequestReturnsCancelled() async throws {
      StubURLProtocol.harness.reset(.hang)
      // A deadline far beyond the test's horizon, as in
      // `testHostCancellationBeforeTheDeadlineReturnsCancelled`: only the host
      // cancellation can end the request, so the resource deadline cannot race
      // with it and end the hanging load as a timeout first.
      let transport = stubbedTransport(requestDeadline: 60)
      let cancellation = FfiCancellationHandle()
      let httpRequest = stubRequest(url: "https://example.invalid/")
      let execute = Task {
        try await transport.execute(request: httpRequest, cancellation: cancellation)
      }
      // Wait until the stub has started the request.
      let started = await waitUntil(5_000_000_000) { StubURLProtocol.harness.isStarted }
      guard started else {
        cancellation.cancel()
        XCTFail("the stub never started the request")
        return
      }
      cancellation.cancel()
      do {
        _ = try await execute.value
        XCTFail("a cancelled in-flight request completed")
      } catch FfiError.Cancelled {
      }
      // The transport does not synchronize with `URLProtocol.stopLoading()`:
      // the load fails and `execute` throws as soon as the task is cancelled,
      // while the stub's callback lands on the session's delegate queue
      // afterwards. Wait for that per-request signal with a bounded timeout
      // instead of reading the flag immediately.
      let stubObservedCancellation =
        await waitUntil(5_000_000_000) { StubURLProtocol.harness.wasCancelled }
      XCTAssertTrue(
        stubObservedCancellation, "the stub did not observe the cancellation")
    }
  }

  /// A minimal loopback HTTP server: one connection on 127.0.0.1, the
  /// request headers are read, then one scripted behavior applies:
  /// - `respond(_:)` sends the complete response and holds the connection
  ///   open until the client closes it
  /// - `stall` sends nothing and holds the connection open
  /// - `trickle(_:)` sends the headers and a partial body, then keeps
  ///   sending one byte every 200 ms until the client disconnects
  ///
  /// The server records when the request headers were read and when the
  /// client disconnected.
  private actor ScriptedLoopbackServer {
    enum Behavior {
      case respond(Data)
      case stall
      case trickle(Data)
    }

    private static let headerTerminator = Data([13, 10, 13, 10])
    private static let dripByte = Data([0x30])

    private let behavior: Behavior
    private let queue = DispatchQueue(label: "native-oidc.scripted-loopback-server")
    private var listener: NWListener?
    private var connection: NWConnection?
    private var readyContinuation: CheckedContinuation<UInt16, any Error>?
    private var trickleTask: Task<Void, Never>?

    // Read by the tests (internal, for @testable access).
    var requestAccepted = false
    var connectionClosed = false

    init(behavior: Behavior) {
      self.behavior = behavior
    }

    /// Binds the loopback listener; resolves with the port once it is ready.
    func start() async throws -> UInt16 {
      try await withCheckedThrowingContinuation {
        (continuation: CheckedContinuation<UInt16, any Error>) in
        self.readyContinuation = continuation
        do {
          let parameters = NWParameters.tcp
          parameters.requiredLocalEndpoint = .hostPort(host: .ipv4(.loopback), port: .any)
          parameters.acceptLocalOnly = true
          let listener = try NWListener(using: parameters, on: .any)
          listener.newConnectionHandler = { [weak self] connection in
            Task { await self?.accept(connection) }
          }
          listener.stateUpdateHandler = { [weak self] state in
            Task { await self?.noteListenerState(state) }
          }
          listener.start(queue: queue)
          self.listener = listener
        } catch {
          continuation.resume(throwing: error)
        }
      }
    }

    /// Cancels the listener and the connection.
    func stop() {
      noteConnectionClosed()
      connection?.cancel()
      connection = nil
      listener?.cancel()
      listener = nil
    }

    private func noteListenerState(_ state: NWListener.State) {
      switch state {
      case .ready:
        guard let port = listener?.port?.rawValue else {
          readyContinuation?.resume(throwing: ScriptedLoopbackServerError.portUnavailable)
          readyContinuation = nil
          return
        }
        readyContinuation?.resume(returning: port)
        readyContinuation = nil
      case .failed(let error):
        readyContinuation?.resume(throwing: error)
        readyContinuation = nil
      default:
        break
      }
    }

    private func accept(_ connection: NWConnection) {
      self.connection = connection
      connection.stateUpdateHandler = { [weak self] state in
        Task { await self?.noteConnectionState(state) }
      }
      connection.start(queue: queue)
      receive(on: connection, accumulated: Data())
    }

    private func noteConnectionState(_ state: NWConnection.State) {
      if case .failed = state {
        noteConnectionClosed()
      } else if case .cancelled = state {
        noteConnectionClosed()
      }
    }

    private func noteConnectionClosed() {
      connectionClosed = true
      trickleTask?.cancel()
    }

    private func receive(on connection: NWConnection, accumulated: Data) {
      connection.receive(
        minimumIncompleteLength: 1,
        maximumLength: 16 * 1024
      ) { [weak self] data, _, isComplete, error in
        let received = accumulated + (data ?? Data())
        Task {
          await self?.received(
            received,
            on: connection,
            isComplete: isComplete,
            failed: error != nil
          )
        }
      }
    }

    private func received(
      _ data: Data,
      on connection: NWConnection,
      isComplete: Bool,
      failed: Bool
    ) {
      if data.range(of: Self.headerTerminator) != nil {
        requestAccepted = true
        applyBehavior(on: connection)
        if isComplete || failed {
          noteConnectionClosed()
        } else {
          receive(on: connection, accumulated: Data())
        }
        return
      }
      if isComplete || failed {
        noteConnectionClosed()
        return
      }
      receive(on: connection, accumulated: data)
    }

    private func applyBehavior(on connection: NWConnection) {
      switch behavior {
      case .respond(let response):
        connection.send(content: response, completion: .contentProcessed { _ in })
      case .stall:
        break
      case .trickle(let partial):
        connection.send(content: partial, completion: .contentProcessed { _ in })
        startTrickle(on: connection)
      }
    }

    private func startTrickle(on connection: NWConnection) {
      trickleTask = Task { [weak self] in
        while !Task.isCancelled {
          guard let self else { return }
          if await self.connectionClosed {
            return
          }
          await self.drip(on: connection)
          try? await Task.sleep(for: .milliseconds(200))
        }
      }
    }

    private func drip(on connection: NWConnection) {
      connection.send(content: Self.dripByte, completion: .contentProcessed { _ in })
    }
  }

  private enum ScriptedLoopbackServerError: Error {
    case portUnavailable
  }

  /// The scripted behavior and recorded state of `StubURLProtocol`, behind a
  /// lock like the other shared test boxes. The tests of
  /// `URLSessionNativeHttpTransportTests` run serially, so one harness is
  /// enough.
  private final class StubHarness: @unchecked Sendable {
    enum Script {
      case response(HTTPURLResponse, Data)
      case nonHTTPResponse(Data)
      case fail(any Error)
      case hang
    }

    private let lock = NSLock()
    private var script: Script = .fail(URLError(.unknown))
    private var recordedRequest: URLRequest?
    private var startedFlag = false
    private var cancelledFlag = false

    func reset(_ newScript: Script) {
      lock.lock()
      defer { lock.unlock() }
      script = newScript
      recordedRequest = nil
      startedFlag = false
      cancelledFlag = false
    }

    func takeScript() -> Script {
      lock.lock()
      defer { lock.unlock() }
      return script
    }

    func begin(_ request: URLRequest) {
      lock.lock()
      defer { lock.unlock() }
      recordedRequest = request
      startedFlag = true
    }

    func noteCancelled() {
      lock.lock()
      defer { lock.unlock() }
      cancelledFlag = true
    }

    var capturedRequest: URLRequest? {
      lock.lock()
      defer { lock.unlock() }
      return recordedRequest
    }

    var isStarted: Bool {
      lock.lock()
      defer { lock.unlock() }
      return startedFlag
    }

    var wasCancelled: Bool {
      lock.lock()
      defer { lock.unlock() }
      return cancelledFlag
    }
  }

  /// A `URLProtocol` stub that applies `StubHarness`'s script to every
  /// request: delivers a response, delivers a non-HTTP response, fails the
  /// load, or hangs until the task is cancelled.
  private final class StubURLProtocol: URLProtocol {
    static let harness = StubHarness()

    override class func canInit(with request: URLRequest) -> Bool { true }

    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
      Self.harness.begin(request)
      switch Self.harness.takeScript() {
      case .response(let response, let body):
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: body)
        client?.urlProtocolDidFinishLoading(self)
      case .nonHTTPResponse(let body):
        let response = URLResponse(
          url: request.url ?? URL(string: "https://example.invalid/")!,
          mimeType: nil, expectedContentLength: -1, textEncodingName: nil)
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: body)
        client?.urlProtocolDidFinishLoading(self)
      case .fail(let error):
        client?.urlProtocol(self, didFailWithError: error)
      case .hang:
        break
      }
    }

    override func stopLoading() {
      Self.harness.noteCancelled()
    }
  }
#endif
