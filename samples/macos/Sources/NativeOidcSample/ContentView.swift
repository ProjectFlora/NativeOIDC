import SwiftUI

/// The sample's window: the provider settings, the flow controls, and the
/// status/result display. The settings persist in the standard user defaults
/// via `@AppStorage`; the flow itself lives in `SampleModel`.
struct ContentView: View {
    @EnvironmentObject private var model: SampleModel

    @AppStorage(SampleSettings.Keys.useMockProvider) private var useMockProvider = true
    @AppStorage(SampleSettings.Keys.mockBaseURL) private var mockBaseURL = ""
    @AppStorage(SampleSettings.Keys.issuer) private var issuer = SampleSettings.defaultIssuer
    @AppStorage(SampleSettings.Keys.clientID) private var clientID = SampleSettings.defaultClientID
    @AppStorage(SampleSettings.Keys.redirectURI) private var redirectURI =
        SampleSettings.defaultRedirectURI
    @AppStorage(SampleSettings.Keys.scopes) private var scopes = SampleSettings.defaultScopes
    @AppStorage(SampleSettings.Keys.timeoutSeconds) private var timeoutSeconds =
        SampleSettings.defaultTimeoutSeconds

    private var settings: SampleSettings {
        SampleSettings(
            useMockProvider: useMockProvider,
            mockBaseURL: mockBaseURL,
            issuer: issuer,
            clientID: clientID,
            redirectURI: redirectURI,
            scopes: scopes,
            timeoutSeconds: timeoutSeconds
        )
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Form {
                Picker("Provider", selection: $useMockProvider) {
                    Text("Local mock provider").tag(true)
                    Text("My own provider").tag(false)
                }
                .pickerStyle(.segmented)

                if useMockProvider {
                    TextField("Mock provider base URL", text: $mockBaseURL)
                        .font(.body)
                    Text(
                        "Run scripts/real_browser_mock_provider.py from the repository root and paste its base URL (http://127.0.0.1:<port>) here. The mock serves one flow per run."
                    )
                    .font(.callout)
                    .foregroundStyle(.secondary)
                } else {
                    TextField("Issuer", text: $issuer)
                        .font(.body)
                }

                TextField("Client ID", text: $clientID)
                    .font(.body)

                TextField("Redirect URI", text: $redirectURI)
                    .font(.body)
                if !redirectURIIsLoopbackTemplate {
                    Text(
                        "The macOS adapter requires the loopback template http://127.0.0.1/oauth/callback (http scheme, 127.0.0.1 host, no port); it substitutes a free port per operation."
                    )
                    .font(.callout)
                    .foregroundStyle(.orange)
                }

                HStack {
                    TextField("Scopes", text: $scopes)
                        .font(.body)
                        .disabled(useMockProvider)
                    if useMockProvider {
                        Text(
                            "Pinned to \(SampleSettings.mockScopes) for the mock provider: it serves no ID Token, and the SDK requires an HTTPS issuer to validate one."
                        )
                        .font(.callout)
                        .foregroundStyle(.secondary)
                    }
                }

                TextField("Timeout (seconds)", value: $timeoutSeconds, format: .number)
                    .font(.body)
                Text("The authorize call waits without a timeout of its own; 0 waits indefinitely.")
                    .font(.callout)
                    .foregroundStyle(.secondary)
            }

            HStack {
                Button("Sign in") {
                    model.signIn(with: settings)
                }
                .disabled(model.isWaiting)
                Button("Cancel") {
                    model.cancel()
                }
                .disabled(!model.isWaiting)
                Spacer()
            }

            GroupBox("Status") {
                Text(model.statusText)
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }

            GroupBox("Result") {
                ScrollView {
                    Text(model.resultText)
                        .textSelection(.enabled)
                        .font(.system(.body, design: .monospaced))
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .frame(minHeight: 120)
            }
        }
        .padding()
        .frame(minWidth: 560, minHeight: 560)
    }

    /// Whether the redirect URI field holds the loopback template the macOS
    /// adapter requires; the adapter rejects anything else before the listener
    /// is created.
    private var redirectURIIsLoopbackTemplate: Bool {
        guard let components = URLComponents(string: settings.trimmedRedirectURI) else {
            return false
        }
        return components.scheme == "http"
            && components.host == "127.0.0.1"
            && components.port == nil
            && components.user == nil
            && components.password == nil
            && components.fragment == nil
    }
}