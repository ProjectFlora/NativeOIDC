import Foundation

private final class NoRedirectDelegate: NSObject, URLSessionTaskDelegate, Sendable {
  func urlSession(
    _ session: URLSession,
    task: URLSessionTask,
    willPerformHTTPRedirection response: HTTPURLResponse,
    newRequest request: URLRequest,
    completionHandler: @escaping (URLRequest?) -> Void
  ) {
    completionHandler(nil)
  }
}

/// `URLSession`-based UniFFI transport that returns redirects without following them.
public final class URLSessionNativeHttpTransport: NativeHttpTransport, @unchecked Sendable {
  /// Overall per-request deadline: 60 seconds, from dispatch through reading
  /// the complete response body.
  internal static let requestDeadline: TimeInterval = 60

  private let redirectDelegate: NoRedirectDelegate
  private let session: URLSession

  /// Creates a transport with a copy of the supplied session configuration.
  /// HTTP caching is disabled so JWKS freshness is controlled by the Rust
  /// core. Every request is bounded by the 60-second overall deadline:
  /// `timeoutIntervalForResource` is set to it (as the configuration's
  /// `urlCache` and `requestCachePolicy` are), while the inactivity timeout
  /// (`timeoutIntervalForRequest`) is preserved as supplied. Hosts that need
  /// a different bound should implement `NativeHttpTransport` themselves.
  public convenience init(configuration: URLSessionConfiguration = .ephemeral) {
    self.init(
      configuration: configuration,
      requestDeadline: URLSessionNativeHttpTransport.requestDeadline
    )
  }

  internal init(
    configuration: URLSessionConfiguration,
    requestDeadline: TimeInterval
  ) {
    let redirectDelegate = NoRedirectDelegate()
    self.redirectDelegate = redirectDelegate
    let transportConfiguration = configuration.copy() as! URLSessionConfiguration
    transportConfiguration.urlCache = nil
    transportConfiguration.requestCachePolicy = .reloadIgnoringLocalCacheData
    transportConfiguration.timeoutIntervalForResource = requestDeadline
    self.session = URLSession(
      configuration: transportConfiguration,
      delegate: redirectDelegate,
      delegateQueue: nil
    )
  }

  /// Executes one HTTP request and propagates task or core cancellation.
  public func execute(
    request: FfiHttpRequest,
    cancellation: FfiCancellationHandle
  ) async throws -> FfiHttpResponse {
    guard let url = URL(string: request.url) else {
      throw FfiError.InvalidInput("HTTP request URL is invalid")
    }
    guard !cancellation.isCancelled() else {
      throw FfiError.Cancelled
    }

    var urlRequest = URLRequest(url: url)
    urlRequest.httpMethod = request.method
    urlRequest.httpBody = request.body
    for header in request.headers {
      guard let value = String(bytes: header.value, encoding: .utf8) else {
        throw FfiError.InvalidInput("HTTP header value is not valid UTF-8")
      }
      urlRequest.setValue(value, forHTTPHeaderField: header.name)
    }

    let requestTask = Task {
      try await session.data(for: urlRequest)
    }
    let cancellationTask = Task {
      await cancellation.cancelled()
      requestTask.cancel()
    }

    do {
      let (body, response) = try await withTaskCancellationHandler {
        try await requestTask.value
      } onCancel: {
        requestTask.cancel()
      }
      cancellationTask.cancel()

      guard let response = response as? HTTPURLResponse else {
        throw FfiError.TransportFailure("HTTP response is not an HTTPURLResponse")
      }
      return FfiHttpResponse(
        status: UInt16(response.statusCode),
        headers: response.allHeaderFields.map { name, value in
          FfiHttpHeader(
            name: String(describing: name),
            value: Data(String(describing: value).utf8)
          )
        },
        body: body
      )
    } catch {
      cancellationTask.cancel()
      if cancellation.isCancelled() || Task.isCancelled {
        throw FfiError.Cancelled
      }
      // URLSession cancels a load that passes `timeoutIntervalForResource`
      // and reports the cancellation even though the host never cancelled,
      // so a `.cancelled` error with no host cancellation is the deadline.
      if let urlError = error as? URLError, urlError.code == .cancelled {
        throw FfiError.TransportFailure("HTTP request timed out")
      }
      throw FfiError.TransportFailure(error.localizedDescription)
    }
  }
}
