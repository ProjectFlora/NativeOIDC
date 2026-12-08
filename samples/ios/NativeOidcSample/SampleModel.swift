import AuthenticationServices
import Foundation
import NativeOIDC
import UIKit

/// Runs the sample's authorization flow and reports its state to the view.
///
/// The flow mirrors the Swift guide's iOS/iPadOS example: discovery (own
/// provider) or explicit endpoints (the local mock provider), then
/// `IOSAuthorizationAdapter.authorize` — the `ASWebAuthenticationSession`
/// sheet, the custom-scheme (or HTTPS associated-domain) callback, and the
/// code exchange all happen inside the SDK.
@MainActor
final class SampleModel: ObservableObject {
    @Published private(set) var isWaiting = false
    @Published private(set) var statusText =
        "Ready. Pick a provider mode, fill in the settings, and tap Sign in."
    @Published private(set) var resultText = ""

    private let presentationProvider = PresentationProvider()
    private var adapter: IOSAuthorizationAdapter?
    private var discoveryCancellation: FfiCancellationHandle?
    private var operationTask: Task<Void, Never>?
    private var timeoutTask: Task<Void, Never>?
    private var timedOut = false
    private var cancelledByUser = false

    /// Starts one authorization flow. Calls while an operation is in flight are
    /// ignored: the adapter allows only one operation at a time.
    func signIn(with settings: SampleSettings) {
        guard !isWaiting else { return }
        if settings.useMockProvider {
            guard settings.mockBaseURLTrimmed != nil else {
                statusText =
                    "Set the mock provider's base URL first (run scripts/ios-mock-oauth-provider.py on this Mac and enter http://127.0.0.1:<port>)."
                return
            }
        } else {
            guard !settings.trimmedIssuer.isEmpty else {
                statusText = "Set the issuer URL first (for example https://issuer.example.com/)."
                return
            }
            guard !settings.effectiveClientID.isEmpty else {
                statusText = "Set the client ID first."
                return
            }
        }
        isWaiting = true
        resultText = ""
        timedOut = false
        cancelledByUser = false
        // The ephemeral-session preference is fixed per adapter, so each flow
        // creates its own adapter with the current toggle value.
        let adapter = IOSAuthorizationAdapter(
            presentationContextProvider: presentationProvider,
            prefersEphemeralWebBrowserSession: settings.prefersEphemeralSession
        )
        self.adapter = adapter
        operationTask = Task { [weak self] in
            guard let self else { return }
            await self.runFlow(settings, adapter: adapter)
        }
    }

    /// Closes the authentication sheet and stops any in-flight discovery or
    /// code exchange.
    func cancel() {
        cancelledByUser = true
        adapter?.cancel()
        discoveryCancellation?.cancel()
        discoveryCancellation = nil
        operationTask?.cancel()
        timeoutTask?.cancel()
        timeoutTask = nil
    }

    private func runFlow(_ settings: SampleSettings, adapter: IOSAuthorizationAdapter) async {
        let transport = URLSessionNativeHttpTransport()
        let cancellation = FfiCancellationHandle()
        do {
            startTimeoutTask(seconds: settings.timeoutSeconds)
            let configuration = try await makeConfiguration(
                settings, transport: transport, cancellation: cancellation)
            statusText =
                "Configuration ready (authorize endpoint \(configuration.authorizationEndpoint())). "
                + "Opening the authentication sheet; the SDK waits for the callback to "
                + "\(settings.effectiveRedirectURI). Closing the sheet cancels the flow."
            let state = try await adapter.authorize(
                configuration: configuration,
                options: FfiAuthorizationOptions(
                    clientId: settings.effectiveClientID,
                    redirectUri: settings.effectiveRedirectURI,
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
        } catch {
            timeoutTask?.cancel()
            timeoutTask = nil
            discoveryCancellation = nil
            report(error)
        }
        isWaiting = false
        operationTask = nil
        self.adapter = nil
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
                // The published 0.9.x bindings name the caller-input case
                // `InvalidRequest`; v0.10.0 renames it to `InvalidInput`
                // (docs/naming-audit.md, #291). The sample pins the 0.9
                // line, so it uses the 0.9 name; the bump updates it.
                throw FfiError.InvalidRequest("the mock provider's base URL is empty")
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
        // letting the flow proceed to open the sheet.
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

    /// The authorize call has no timeout of its own, so the host applies one
    /// (the other samples do the same). Zero waits without a timeout.
    private func startTimeoutTask(seconds: Int) {
        timeoutTask?.cancel()
        timeoutTask = nil
        guard seconds > 0 else { return }
        timeoutTask = Task { [weak self] in
            do {
                // The duration-based sleep takes the seconds without converting
                // to nanoseconds by hand, so a huge field value cannot overflow.
                try await Task.sleep(for: .seconds(seconds))
            } catch {
                return  // The task was cancelled: the operation ended first.
            }
            guard let self, !Task.isCancelled else { return }
            self.timedOut = true
            self.adapter?.cancel()
            self.discoveryCancellation?.cancel()
            self.operationTask?.cancel()
        }
    }

    private func report(_ error: Error) {
        if timedOut {
            statusText = "Timed out: the flow was cancelled and the sheet closed."
            resultText = ""
            return
        }
        if let ffiError = error as? FfiError {
            reportFfiError(ffiError)
            return
        }
        if error is CancellationError {
            reportCancellation()
            return
        }
        if let adapterError = error as? IOSAuthorizationAdapterError {
            reportAdapterError(adapterError)
            return
        }
        statusText = "Failed: \(error)"
        resultText = ""
    }

    /// The adapter reports both a Cancel tap and the user closing the sheet as
    /// `FfiError.Cancelled`; the model tells them apart by its own flag.
    private func reportCancellation() {
        statusText =
            cancelledByUser
            ? "Cancelled: you tapped Cancel; the sheet was closed."
            : "Cancelled: the authentication sheet was closed before the callback arrived."
        resultText = ""
    }

    /// Maps the core `FfiError` cases to on-screen guidance, like the other
    /// samples do. Provider descriptions are untrusted diagnostic text: shown
    /// as-is, never acted on.
    private func reportFfiError(_ error: FfiError) {
        switch error {
        case .Cancelled:
            reportCancellation()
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
        case .InvalidRequest(let message):
            // v0.10.0 renames this case to `InvalidInput`
            // (docs/naming-audit.md, #291); the sample pins the 0.9 line.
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
        case .Transport:
            // The published 0.9.x bindings carry a payload-less `Transport`
            // case; v0.10.0 merges it into `TransportFailure(String)`.
            statusText = "Failed: the HTTP transport failed."
            resultText = transportHint
        case .TransportFailure(let message):
            statusText = "Failed: the HTTP transport failed."
            resultText = "\(message)\n\(transportHint)"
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

    private var transportHint: String {
        "With the mock provider, check that it is running and that the app runs in the simulator (a device cannot reach the Mac's 127.0.0.1). With your own provider, check the issuer URL and the network connection."
    }

    /// Maps the adapter's platform errors to on-screen guidance.
    private func reportAdapterError(_ error: IOSAuthorizationAdapterError) {
        switch error {
        case .authorizationSessionAlreadyRunning:
            statusText = "Failed: another authorization is still active."
            resultText = "Tap Cancel first; the adapter allows one operation at a time."
        case .authorizationSessionCouldNotStart:
            statusText = "Failed: the authentication session could not start."
            resultText =
                "ASWebAuthenticationSession refused to start; check that the app is in the foreground with a visible window."
        case .invalidAuthorizationURL:
            statusText = "Failed: the generated authorization URL could not be represented as a URL."
            resultText = ""
        case .invalidCallbackURL:
            statusText = "Failed: the redirect URI is not a supported callback."
            resultText =
                "The iOS adapter accepts a custom-scheme redirect (for example com.example.nativeoidcsample://oauth/callback, with the scheme registered in the app's Info.plist) or an HTTPS associated-domain redirect. http redirects are rejected."
        case .missingCallbackURL:
            statusText = "Failed: the authentication session ended without a callback URL."
            resultText = ""
        }
    }

    /// Prints the token response's shape: the field names, the expiry, and
    /// which token fields are present — the token values themselves are never
    /// printed.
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

/// Supplies the presentation anchor for the authentication sheet: the key
/// window of the app's active scene (the Swift guide's iOS example).
final class PresentationProvider: NSObject, ASWebAuthenticationPresentationContextProviding {
    func presentationAnchor(for session: ASWebAuthenticationSession) -> ASPresentationAnchor {
        UIApplication.shared.connectedScenes
            .compactMap { $0 as? UIWindowScene }
            .flatMap(\.windows)
            .first(where: \.isKeyWindow) ?? ASPresentationAnchor()
    }
}
