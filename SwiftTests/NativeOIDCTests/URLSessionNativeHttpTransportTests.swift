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
    private let shortDeadline: TimeInterval = 2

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
        requestDeadline: shortDeadline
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
        requestDeadline: shortDeadline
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
        requestDeadline: shortDeadline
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
#endif
