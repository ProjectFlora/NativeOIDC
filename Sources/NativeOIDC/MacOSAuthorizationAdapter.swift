#if os(macOS)
  import AppKit
  import Foundation
  import Network

  /// Errors raised while preparing or running macOS browser authorization.
  public enum MacOSAuthorizationAdapterError: Error {
    /// An authorization session is already active on this adapter.
    case authorizationSessionAlreadyRunning
    /// The configured browser-opening closure could not open the URL.
    case browserCouldNotBeOpened
    /// The generated authorization URL could not be represented as a URL.
    case invalidAuthorizationURL
    /// The callback template is not a valid loopback redirect URI.
    case invalidLoopbackRedirectURI
    /// The loopback server received a malformed callback request.
    case malformedLoopbackRequest
  }

  @MainActor
  /// Runs authorization using a loopback callback bound to a localhost
  /// address: IPv4 `127.0.0.1`, or IPv6 `::1` for an `http://[::1]` template.
  ///
  /// The adapter selects an available port and substitutes it into the
  /// configured `http://127.0.0.1/...` or `http://[::1]/...` redirect
  /// template.
  public final class MacOSAuthorizationAdapter {
    private let openAuthorizationURL: @MainActor @Sendable (URL) async throws -> Void
    private var activeCancellation: FfiCancellationHandle?
    private var activeListener: LoopbackHTTPListener?
    private var isRunning = false

    /// Creates an adapter with a browser-opening closure.
    ///
    /// The default opens the URL using `NSWorkspace`; a custom closure can be
    /// supplied by hosts that manage browser presentation themselves.
    public init(
      openAuthorizationURL: @escaping @MainActor @Sendable (URL) async throws -> Void =
        MacOSAuthorizationAdapter.browserOpener { NSWorkspace.shared.open($0) }
    ) {
      self.openAuthorizationURL = openAuthorizationURL
    }

    /// Wraps an opener that reports success as a `Bool`, such as
    /// `NSWorkspace.shared.open`, and maps `false` to `browserCouldNotBeOpened`.
    ///
    /// The default initializer argument uses it, and tests pass a fake opener
    /// so that the failure mapping runs without launching a browser.
    @usableFromInline
    nonisolated static func browserOpener(
      _ open: @escaping @MainActor @Sendable (URL) -> Bool
    ) -> @MainActor @Sendable (URL) async throws -> Void {
      { url in
        guard open(url) else {
          throw MacOSAuthorizationAdapterError.browserCouldNotBeOpened
        }
      }
    }

    /// Starts the loopback listener, opens the external browser, and exchanges the callback code.
    ///
    /// Only one operation may run on an adapter at a time. Cancelling stops
    /// the listener and any in-flight core request.
    public func authorize(
      configuration: FfiServiceConfiguration,
      options: FfiAuthorizationOptions,
      transport: NativeHttpTransport
    ) async throws -> FfiAuthenticationState {
      guard !isRunning else {
        throw MacOSAuthorizationAdapterError.authorizationSessionAlreadyRunning
      }

      let redirectComponents = try Self.loopbackRedirectComponents(options.redirectUri)
      let listener = try LoopbackHTTPListener(
        callbackPath: redirectComponents.percentEncodedPath,
        bindIPv6: redirectComponents.host == "[::1]")
      let cancellation = FfiCancellationHandle()
      activeCancellation = cancellation
      activeListener = listener
      isRunning = true

      return try await withTaskCancellationHandler {
        defer {
          activeCancellation = nil
          activeListener = nil
          isRunning = false
        }

        do {
          let port = try await listener.start()
          var options = options
          var actualRedirect = redirectComponents
          actualRedirect.port = Int(port)
          guard let actualRedirectURI = actualRedirect.string else {
            throw MacOSAuthorizationAdapterError.invalidLoopbackRedirectURI
          }
          options.redirectUri = actualRedirectURI

          let authorization = try beginAuthorization(
            configuration: configuration,
            options: options,
            transport: transport
          )
          guard let authorizationURL = URL(string: authorization.authorizationUrl()) else {
            throw MacOSAuthorizationAdapterError.invalidAuthorizationURL
          }

          let callbackTask = Task {
            try await listener.waitForCallback()
          }
          do {
            try await openAuthorizationURL(authorizationURL)
          } catch {
            callbackTask.cancel()
            throw error
          }

          let callbackURI = try await callbackTask.value
          guard !cancellation.isCancelled() else {
            throw FfiError.Cancelled
          }
          let response = try authorization.parseRedirect(redirectUri: callbackURI)
          return try await authorization.exchangeCode(
            response: response,
            cancellation: cancellation
          )
        } catch {
          await listener.cancel()
          throw error
        }
      } onCancel: {
        cancellation.cancel()
        Task {
          await listener.cancel()
        }
      }
    }

    /// Cancels the active callback wait and in-flight core request.
    public func cancel() {
      activeCancellation?.cancel()
      if let activeListener {
        Task {
          await activeListener.cancel()
        }
      }
    }

    private static func loopbackRedirectComponents(_ redirectURI: String) throws -> URLComponents {
      guard var components = URLComponents(string: redirectURI),
        components.scheme == "http",
        // `URLComponents.host` spells an IPv6 host with its brackets.
        components.host == "127.0.0.1" || components.host == "[::1]",
        components.port == nil,
        components.user == nil,
        components.password == nil,
        components.fragment == nil
      else {
        throw MacOSAuthorizationAdapterError.invalidLoopbackRedirectURI
      }
      if components.percentEncodedPath.isEmpty {
        components.percentEncodedPath = "/"
      }
      return components
    }
  }

  actor LoopbackHTTPListener {
    private static let maximumRequestSize = 16 * 1024
    private static let headerTerminator = Data([13, 10, 13, 10])
    /// How long a connection may take to send complete headers before it is
    /// closed without a response (`CALLBACK_REQUEST_TIMEOUT` on Windows).
    static let defaultHeaderTimeout: Duration = .seconds(5)
    /// How many connections are handled at a time; further connections wait
    /// to be accepted (`MAX_CALLBACK_CONNECTIONS` on Windows).
    static let defaultMaximumConnections = 32

    private let callbackPath: String
    private let headerTimeout: Duration
    private let maximumConnections: Int
    /// Whether the listener binds the IPv6 loopback address `::1` instead of
    /// the IPv4 `127.0.0.1`. Decided by the redirect template's host.
    private let bindIPv6: Bool
    private let listener: NWListener
    private let queue = DispatchQueue(label: "native-oidc.loopback-listener")
    private var readyContinuation: CheckedContinuation<UInt16, any Error>?
    private var callbackContinuation: CheckedContinuation<String, any Error>?
    private var callbackResult: Result<String, any Error>?
    private var callbackPending = false
    private var boundPort: UInt16?
    /// Connections being handled, at most `maximumConnections`.
    private var activeConnections: [NWConnection] = []
    /// Connections delivered while `maximumConnections` were already being
    /// handled, at most `maximumConnections`. `newConnectionLimit` normally
    /// keeps them in the accept queue; this only absorbs deliveries that race
    /// with `updateConnectionLimit()`.
    private var waitingConnections: [NWConnection] = []
    /// Header timeout of each handled connection whose headers are not
    /// complete yet.
    private var headerTimers: [ObjectIdentifier: Task<Void, Never>] = [:]
    private var isStopped = false
    /// Connections closed by the header timeout. Only tests read it.
    private(set) var headerTimeoutCount = 0

    init(
      callbackPath: String,
      headerTimeout: Duration = defaultHeaderTimeout,
      maximumConnections: Int = defaultMaximumConnections,
      bindIPv6: Bool = false
    ) throws {
      precondition(maximumConnections > 0)
      self.callbackPath = callbackPath
      self.headerTimeout = headerTimeout
      self.maximumConnections = maximumConnections
      self.bindIPv6 = bindIPv6

      let parameters = NWParameters.tcp
      parameters.requiredLocalEndpoint = .hostPort(
        host: bindIPv6 ? .ipv6(.loopback) : .ipv4(.loopback),
        port: .any
      )
      parameters.acceptLocalOnly = true
      listener = try NWListener(using: parameters, on: .any)
      // Network.framework decrements the limit for each delivered connection
      // and stops delivering at zero; `remove` gives the slots back.
      listener.newConnectionLimit = maximumConnections
      listener.newConnectionHandler = { [weak self] connection in
        Task {
          await self?.accept(connection)
        }
      }
      listener.stateUpdateHandler = { [weak self] state in
        Task {
          await self?.update(state)
        }
      }
    }

    func start() async throws -> UInt16 {
      guard !isStopped, !Task.isCancelled else { throw FfiError.Cancelled }
      return try await withCheckedThrowingContinuation { continuation in
        readyContinuation = continuation
        listener.start(queue: queue)
      }
    }

    func waitForCallback() async throws -> String {
      if let callbackResult {
        return try callbackResult.get()
      }
      if isStopped && !callbackPending {
        throw FfiError.Cancelled
      }
      return try await withCheckedThrowingContinuation { continuation in
        callbackContinuation = continuation
      }
    }

    /// Whether a `waitForCallback()` call is suspended waiting for the
    /// callback. Only tests read it, to act once a wait is pending.
    var isWaitingForCallback: Bool {
      callbackContinuation != nil
    }

    /// The number of connections being handled. Only tests read it.
    var handledConnectionCount: Int {
      activeConnections.count
    }

    /// The number of delivered connections waiting for a slot. Only tests
    /// read it.
    var waitingConnectionCount: Int {
      waitingConnections.count
    }

    func cancel() {
      guard !isStopped else {
        return
      }
      stopListening()
      readyContinuation?.resume(throwing: FfiError.Cancelled)
      readyContinuation = nil
      resolveCallback(.failure(FfiError.Cancelled))
    }

    private func update(_ state: NWListener.State) {
      switch state {
      case .ready:
        guard let port = listener.port?.rawValue else {
          fail(MacOSAuthorizationAdapterError.invalidLoopbackRedirectURI)
          return
        }
        boundPort = port
        readyContinuation?.resume(returning: port)
        readyContinuation = nil
      case .failed(let error):
        fail(error)
      case .cancelled:
        if !isStopped {
          fail(FfiError.Cancelled)
        }
      default:
        break
      }
    }

    private func accept(_ connection: NWConnection) {
      guard !isStopped else {
        connection.cancel()
        return
      }
      guard activeConnections.count < maximumConnections else {
        guard waitingConnections.count < maximumConnections else {
          // Unreachable while the limit holds; never let the queue grow.
          connection.cancel()
          return
        }
        waitingConnections.append(connection)
        return
      }
      handle(connection)
    }

    private func handle(_ connection: NWConnection) {
      activeConnections.append(connection)
      let timeout = headerTimeout
      headerTimers[ObjectIdentifier(connection)] = Task { [weak self] in
        try? await Task.sleep(for: timeout)
        guard !Task.isCancelled else { return }
        await self?.headerTimeoutElapsed(on: connection)
      }
      connection.start(queue: queue)
      receive(on: connection, accumulated: Data())
    }

    /// Closes a connection that has not completed its headers in time,
    /// without a response, and keeps waiting for the callback.
    private func headerTimeoutElapsed(on connection: NWConnection) {
      guard !isStopped, headerTimers[ObjectIdentifier(connection)] != nil else {
        return
      }
      headerTimeoutCount += 1
      connection.cancel()
      remove(connection)
    }

    private func stopHeaderTimer(for connection: NWConnection) {
      headerTimers.removeValue(forKey: ObjectIdentifier(connection))?.cancel()
    }

    /// The accumulation decision for one delivery on a connection whose
    /// headers are not complete yet, given everything received so far.
    /// Separated from the transport so that the ordering in the "Routing a
    /// request" section of `docs/loopback-callback.md` can be tested with
    /// controlled chunks, without depending on where TCP read boundaries
    /// fall.
    enum RequestReadDecision: Equatable {
      /// Below the read threshold and no terminator: read again.
      case keepReading
      /// Everything received so far contains `\r\n\r\n`: the bytes before
      /// the terminator (its index) are parsed, even when the delivery that
      /// brought the terminator took the total past the threshold.
      case terminatorFound(at: Data.Index)
      /// The peer failed or finished, or the read threshold
      /// (`maximumRequestSize`) was reached without a terminator: answer `400`.
      case reject
    }

    /// Applies the read threshold of `docs/loopback-callback.md`,
    /// "Routing a request": after each delivery, the terminator is searched
    /// in everything received so far, and the request is only read again
    /// while the total is below `maximumRequestSize`.
    static func readDecision(
      _ data: Data, failed: Bool, isComplete: Bool
    ) -> RequestReadDecision {
      if let terminator = data.range(of: headerTerminator) {
        return .terminatorFound(at: terminator.lowerBound)
      }
      if failed || isComplete || data.count >= maximumRequestSize {
        return .reject
      }
      return .keepReading
    }

    private func receive(on connection: NWConnection, accumulated: Data) {
      connection.receive(
        minimumIncompleteLength: 1,
        maximumLength: Self.maximumRequestSize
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
      guard !isStopped, activeConnections.contains(where: { $0 === connection }) else {
        // Stopped, or closed by the header timeout.
        connection.cancel()
        return
      }
      switch Self.readDecision(data, failed: failed, isComplete: isComplete) {
      case .terminatorFound(let terminator):
        let requestHeader = data[..<terminator]
        guard let requestHeaders = String(data: requestHeader, encoding: .ascii),
          let requestLine = requestHeaders.components(separatedBy: "\r\n").first
        else {
          respond(status: 400, body: "Invalid request", on: connection)
          return
        }
        let fields = requestLine.split(separator: " ", omittingEmptySubsequences: true)
        guard fields.count >= 2 else {
          respond(status: 400, body: "Invalid request", on: connection)
          return
        }
        let target = String(fields[1])
        let requestPath =
          target.split(separator: "?", maxSplits: 1, omittingEmptySubsequences: false)
          .first
          .map(String.init) ?? ""
        guard requestPath == callbackPath else {
          respond(status: 404, body: "Not Found", on: connection)
          return
        }
        guard fields.count == 3,
          fields[0] == "GET",
          fields[2] == "HTTP/1.0" || fields[2] == "HTTP/1.1"
        else {
          completeCallback(
            .failure(MacOSAuthorizationAdapterError.malformedLoopbackRequest),
            on: connection,
            status: 400,
            body: "Invalid request"
          )
          return
        }

        guard let boundPort else {
          fail(MacOSAuthorizationAdapterError.invalidLoopbackRedirectURI)
          return
        }
        // The bound family's authority: `127.0.0.1:<port>` or `[::1]:<port>`.
        let host = bindIPv6 ? "[::1]" : "127.0.0.1"
        let expectedHost = "\(host):\(boundPort)"
        let hostHeaders =
          requestHeaders
          .components(separatedBy: "\r\n")
          .dropFirst()
          .compactMap { line -> String? in
            guard let separator = line.firstIndex(of: ":"),
              line[..<separator].caseInsensitiveCompare("Host") == .orderedSame
            else {
              return nil
            }
            return line[line.index(after: separator)...]
              .trimmingCharacters(in: .whitespaces)
          }
        guard hostHeaders == [expectedHost] else {
          completeCallback(
            .failure(MacOSAuthorizationAdapterError.malformedLoopbackRequest),
            on: connection,
            status: 400,
            body: "Invalid request"
          )
          return
        }
        let callbackURI = "http://\(host):\(boundPort)\(target)"
        guard URLComponents(string: callbackURI)?.url != nil else {
          completeCallback(
            .failure(MacOSAuthorizationAdapterError.malformedLoopbackRequest),
            on: connection,
            status: 400,
            body: "Invalid request"
          )
          return
        }
        completeCallback(
          .success(callbackURI),
          on: connection,
          status: 200,
          body: "Authorization complete. You may close this window."
        )
      case .reject:
        respond(status: 400, body: "Invalid request", on: connection)
      case .keepReading:
        receive(on: connection, accumulated: data)
      }
    }

    private func respond(status: Int, body: String, on connection: NWConnection) {
      stopHeaderTimer(for: connection)
      sendResponse(status: status, body: body, on: connection) { [weak self] in
        Task {
          await self?.remove(connection)
        }
      }
    }

    private func completeCallback(
      _ result: Result<String, any Error>,
      on connection: NWConnection,
      status: Int,
      body: String
    ) {
      callbackPending = true
      stopListening(keeping: connection)
      sendResponse(status: status, body: body, on: connection) { [weak self] in
        Task {
          await self?.remove(connection)
          await self?.resolveCallback(result)
        }
      }
    }

    private func sendResponse(
      status: Int,
      body: String,
      on connection: NWConnection,
      completion: @escaping @Sendable () -> Void
    ) {
      let bodyData = Data(body.utf8)
      let response =
        Data(
          "HTTP/1.1 \(status) \(status == 200 ? "OK" : status == 404 ? "Not Found" : "Bad Request")\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: \(bodyData.count)\r\nConnection: close\r\n\r\n"
            .utf8
        ) + bodyData
      connection.send(
        content: response,
        completion: .contentProcessed { _ in
          connection.cancel()
          completion()
        })
    }

    private func resolveCallback(_ result: Result<String, any Error>) {
      if let callbackContinuation {
        self.callbackContinuation = nil
        callbackContinuation.resume(with: result)
      } else {
        callbackResult = result
      }
    }

    private func fail(_ error: any Error) {
      guard !isStopped else {
        return
      }
      stopListening()
      readyContinuation?.resume(throwing: error)
      readyContinuation = nil
      resolveCallback(.failure(error))
    }

    /// Stops accepting, and closes every connection except `kept` (the
    /// winning callback, which is still sending its response).
    private func stopListening(keeping kept: NWConnection? = nil) {
      isStopped = true
      listener.cancel()
      for timer in headerTimers.values {
        timer.cancel()
      }
      headerTimers.removeAll()
      for connection in activeConnections + waitingConnections where connection !== kept {
        connection.cancel()
      }
      waitingConnections.removeAll()
      activeConnections = kept.map { [$0] } ?? []
    }

    /// Ends the handling of `connection` and gives its slot to a waiting
    /// connection, or back to the listener.
    private func remove(_ connection: NWConnection) {
      stopHeaderTimer(for: connection)
      guard let index = activeConnections.firstIndex(where: { $0 === connection }) else {
        return
      }
      activeConnections.remove(at: index)
      guard !isStopped else {
        return
      }
      if !waitingConnections.isEmpty {
        handle(waitingConnections.removeFirst())
      }
      updateConnectionLimit()
    }

    /// Sets the listener's remaining deliveries from the actor's own count.
    /// Writing an absolute value, rather than incrementing, means a delivery
    /// that races with this write can leave at most that one extra credit,
    /// which the next update takes back; credits never accumulate.
    private func updateConnectionLimit() {
      listener.newConnectionLimit = max(
        0, maximumConnections - activeConnections.count - waitingConnections.count)
    }
  }
#endif
