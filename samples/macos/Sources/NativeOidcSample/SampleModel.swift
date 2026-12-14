import Foundation
import NativeOIDC

/// The result of the most recent flow run. The GUI reports the same state
/// through `statusText` and `resultText`; the `--run-flow` self-test mode
/// (see `SampleFlowSelfTest.swift`) asserts on this instead of reading the
/// strings.
enum FlowOutcome {
    case signedIn
    case cancelled
    case failed
}

/// Runs the sample's authorization flow and reports its state to the view.
///
/// The flow mirrors the Swift guide's macOS example: discovery (own provider)
/// or explicit endpoints (the local mock provider), then
/// `MacOSAuthorizationAdapter.authorize` — the loopback listener, the external
/// browser launch, and the code exchange all happen inside the SDK. The
/// adapter binds the loopback listener on `127.0.0.1` with an OS-chosen port
/// and puts that port in the redirect URI it sends.
@MainActor
final class SampleModel: ObservableObject {
    @Published private(set) var isWaiting = false
    @Published private(set) var statusText =
        "Ready. Pick a provider mode, fill in the settings, and tap Sign in."
    @Published private(set) var resultText = ""

    private let adapter: MacOSAuthorizationAdapter
    private var discoveryCancellation: FfiCancellationHandle?
    private var operationTask: Task<Void, Never>?
    private var timeoutTask: Task<Void, Never>?
    private var timedOut = false

    /// The result of the most recent flow run, nil until one finishes. The
    /// `--run-flow` self-test mode asserts on it; only tests read it.
    @Published private(set) var lastOutcome: FlowOutcome?

    /// Creates the model with the default adapter, which opens the
    /// authorization URL with the system browser.
    init() {
        adapter = MacOSAuthorizationAdapter()
    }

    /// Creates the model with a caller-built adapter. The self-test injects
    /// one with a simulated opener (see `SampleFlowSelfTest.swift`).
    init(adapter: MacOSAuthorizationAdapter) {
        self.adapter = adapter
    }

    /// Starts one authorization flow. Calls while an operation is in flight are
    /// ignored: the adapter allows only one operation per adapter.
    func signIn(with settings: SampleSettings) {
        guard !isWaiting else { return }
        guard !settings.trimmedClientID.isEmpty else {
            statusText = "Set the client ID first."
            return
        }
        if settings.useMockProvider {
            guard settings.mockBaseURLTrimmed != nil else {
                statusText =
                    "Set the mock provider's base URL first (run scripts/real_browser_mock_provider.py and paste its URL)."
                return
            }
        } else if settings.trimmedIssuer.isEmpty {
            statusText = "Set the issuer URL first (for example https://issuer.example.com/)."
            return
        }
        isWaiting = true
        resultText = ""
        lastOutcome = nil
        timedOut = false
        operationTask = Task { [weak self] in
            guard let self else { return }
            await self.runFlow(settings)
        }
    }

    /// Stops the callback wait, any in-flight discovery, and the surrounding
    /// task. It cannot close the browser window: macOS delivers no close
    /// notification, and the external browser stays open.
    func cancel() {
        adapter.cancel()
        discoveryCancellation?.cancel()
        discoveryCancellation = nil
        operationTask?.cancel()
        timeoutTask?.cancel()
        timeoutTask = nil
    }

    private func runFlow(_ settings: SampleSettings) async {
        let transport = URLSessionNativeHttpTransport()
        let cancellation = FfiCancellationHandle()
        do {
            let configuration = try await makeConfiguration(
                settings, transport: transport, cancellation: cancellation)
            statusText =
                "Configuration ready (authorize endpoint \(configuration.authorizationEndpoint())). "
                + "Opening the authorization URL in the default browser; the loopback listener "
                + "waits for the callback. Closing the browser window does not notify this app, "
                + "so the wait continues until the callback arrives, you tap Cancel, or the "
                + "timeout elapses."
            startTimeoutTask(seconds: settings.timeoutSeconds)
            let state = try await adapter.authorize(
                configuration: configuration,
                options: FfiAuthorizationOptions(
                    clientId: settings.trimmedClientID,
                    redirectUri: settings.trimmedRedirectURI,
                    scopes: settings.requestedScopes,
                    additionalParameters: [],
                    additionalTokenParameters: []
                ),
                transport: transport
            )
            timeoutTask?.cancel()
            timeoutTask = nil
            let tokens = await state.tokenResponse()
            let expiresAt = await state.expiresAt()
            statusText = "Authorization complete. Tap Sign in to run the flow again."
            resultText = renderResult(tokens: tokens, expiresAt: expiresAt)
            lastOutcome = .signedIn
        } catch {
            timeoutTask?.cancel()
            timeoutTask = nil
            discoveryCancellation = nil
            report(error)
        }
        isWaiting = false
        operationTask = nil
    }

    /// Builds the service configuration: explicit endpoints for the loopback
    /// mock provider (it serves no discovery document, and the SDK accepts
    /// loopback HTTP only for the endpoints, never for discovery), or discovery
    /// from the issuer for the user's own provider.
    private func makeConfiguration(
        _ settings: SampleSettings,
        transport: URLSessionNativeHttpTransport,
        cancellation: FfiCancellationHandle
    ) async throws -> FfiServiceConfiguration {
        if settings.useMockProvider {
            guard let base = settings.mockBaseURLTrimmed else {
                throw FfiError.InvalidInput("the mock provider's base URL is empty")
            }
            statusText = "Contacting the mock provider at \(base) ..."
            return try FfiServiceConfiguration(
                authorizationEndpoint: "\(base)/authorize",
                tokenEndpoint: "\(base)/token"
            )
        }
        statusText = "Discovering the provider at \(settings.trimmedIssuer) ..."
        // Discovery is a core request, not an adapter operation: signal the
        // shared handle so a cancel while it is in flight ends it instead of
        // letting the flow proceed to open the browser.
        discoveryCancellation = cancellation
        let configuration = try await FfiServiceConfiguration.discover(
            issuer: settings.trimmedIssuer,
            transport: transport,
            cancellation: cancellation
        )
        // A Cancel tap during discovery cancels the handle; do not hand a
        // completed discovery to authorize() after the user cancelled.
        guard !cancellation.isCancelled() else { throw FfiError.Cancelled }
        discoveryCancellation = nil
        return configuration
    }

    /// The authorize call waits for the browser callback without a timeout of
    /// its own, so the host always applies one (the Windows sample does the
    /// same). Zero waits without a timeout.
    private func startTimeoutTask(seconds: Int) {
        timeoutTask?.cancel()
        timeoutTask = nil
        guard seconds > 0 else { return }
        timeoutTask = Task { [weak self] in
            do {
                // The duration-based sleep takes the seconds without converting
                // to nanoseconds by hand: a huge field value would overflow
                // UInt64 in the multiplication and trap before the sleep even
                // starts (the catch below cannot recover from that trap).
                try await Task.sleep(for: .seconds(seconds))
            } catch {
                return  // The task was cancelled: the operation ended first.
            }
            guard let self, !Task.isCancelled else { return }
            self.timedOut = true
            self.adapter.cancel()
            self.discoveryCancellation?.cancel()
            self.operationTask?.cancel()
        }
    }

    private func report(_ error: Error) {
        if timedOut {
            statusText = "Timed out: the callback wait was cancelled."
            resultText = ""
            lastOutcome = .failed
            return
        }
        if let ffiError = error as? FfiError {
            reportFfiError(ffiError)
            if case FfiError.Cancelled = ffiError {
                lastOutcome = .cancelled
            } else {
                lastOutcome = .failed
            }
            return
        }
        if error is CancellationError {
            statusText = "Cancelled: the callback wait was stopped."
            resultText = ""
            lastOutcome = .cancelled
            return
        }
        if let adapterError = error as? MacOSAuthorizationAdapterError {
            reportAdapterError(adapterError)
            lastOutcome = .failed
            return
        }
        statusText = "Failed: \(error)"
        resultText = ""
        lastOutcome = .failed
    }

    /// Maps the core `FfiError` cases to on-screen guidance, like the Android
    /// sample does. Provider descriptions are untrusted diagnostic text: shown
    /// as-is, never acted on.
    private func reportFfiError(_ error: FfiError) {
        switch error {
        case .Cancelled:
            statusText = "Cancelled: the callback wait was stopped."
            resultText = ""
        case .AuthorizationServer(let code, let description):
            statusText = "Failed: the provider rejected the request or the callback."
            resultText =
                "Provider error code: \(code)"
                + (description.map {
                    "\nProvider description (untrusted diagnostic text): \($0)"
                } ?? "")
                + "\nCheck the provider configuration and the redirect URI registered for the client."
        case .ClientRegistrationServer(let code, let description):
            statusText = "Failed: the registration server rejected the request."
            resultText =
                "Registration error code: \(code)"
                + (description.map {
                    "\nDescription (untrusted diagnostic text): \($0)"
                } ?? "")
        case .InvalidInput(let message):
            statusText = "Failed: invalid caller input."
            resultText =
                "\(message)\nCheck the configuration values (issuer, client ID, redirect URI, scopes); the Swift guide's error table explains every SDK error case."
        case .InvalidResponse(let message):
            statusText = "Failed: the server response was malformed or failed validation."
            resultText =
                "\(message)\nThe SDK validates the provider's responses; a loopback mock provider cannot supply the HTTPS issuer that ID Token validation requires, so the mock flow uses a non-OIDC scope."
        case .HttpStatus(let status):
            statusText = "Failed: an endpoint returned an unexpected status."
            resultText =
                "HTTP status \(status). Check the provider's endpoints and whether the provider is reachable."
        case .TransportFailure(let message):
            statusText = "Failed: the HTTP transport failed."
            resultText =
                "\(message)\nIf you are using your own provider, check the issuer URL and the network connection."
        case .Clock:
            statusText = "Failed: the system clock is earlier than the Unix epoch."
            resultText = ""
        case .Randomness:
            statusText = "Failed: secure random value generation failed."
            resultText = ""
        case .Internal(let message):
            statusText = "Failed: an unexpected internal error occurred."
            resultText = message
        }
    }

    /// Maps the adapter's platform errors to on-screen guidance.
    private func reportAdapterError(_ error: MacOSAuthorizationAdapterError) {
        switch error {
        case .authorizationSessionAlreadyRunning:
            statusText = "Failed: another authorization is still active."
            resultText = "Tap Cancel first; the adapter allows one operation at a time."
        case .browserCouldNotBeOpened:
            statusText = "Failed: the default browser could not be opened."
            resultText =
                "The macOS adapter opens the authorization URL with NSWorkspace; check that a default browser is set."
        case .invalidAuthorizationURL:
            statusText = "Failed: the generated authorization URL could not be represented as a URL."
            resultText = ""
        case .invalidLoopbackRedirectURI:
            statusText = "Failed: the redirect URI is not a valid loopback redirect."
            resultText =
                "The macOS adapter requires the loopback template http://127.0.0.1/oauth/callback (http scheme, 127.0.0.1 host, no port, no fragment); it substitutes a free port per operation. localhost, [::1], a fixed port, HTTPS, and custom schemes are rejected."
        case .malformedLoopbackRequest:
            statusText = "Failed: the loopback listener received a malformed callback request."
            resultText = ""
        }
    }

    /// Prints the token response's shape: the field names, the expiry, and
    /// which token fields are present — the token values themselves are never
    /// printed (the Windows sample's rule: do not log tokens or the state
    /// JSON).
    private func renderResult(tokens: FfiTokenResponse, expiresAt: UInt64?) -> String {
        var lines = [
            "Signed in.",
            "  token_type: \(tokens.tokenType)",
            "  expires_in: \(tokens.expiresIn.map { String(describing: $0) } ?? "(none)")",
            "  scope: \(tokens.scope ?? "(none)")",
            "  access_token: \(tokens.accessToken.isEmpty ? "(none)" : "(present, not shown)")",
            "  refresh_token: \(tokens.refreshToken == nil ? "(none)" : "(present, not shown)")",
            "  id_token: \(tokens.idToken == nil ? "(none)" : "(present, not shown)")",
        ]
        if let expiresAt {
            lines.append("  expires_at: \(expiresAt)")
        }
        lines.append("The sample keeps no state: run it again to sign in again.")
        return lines.joined(separator: "\n")
    }
}