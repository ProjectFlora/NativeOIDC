import SwiftUI

/// The sample's screen: the provider settings, the flow controls, and the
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
    @AppStorage(SampleSettings.Keys.prefersEphemeralSession) private var prefersEphemeralSession =
        true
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
            prefersEphemeralSession: prefersEphemeralSession,
            timeoutSeconds: timeoutSeconds
        )
    }

    var body: some View {
        NavigationStack {
            Form {
                Section("Provider") {
                    Picker("Provider", selection: $useMockProvider) {
                        Text("Local mock").tag(true)
                        Text("My own provider").tag(false)
                    }
                    .pickerStyle(.segmented)

                    if useMockProvider {
                        TextField("Mock provider base URL", text: $mockBaseURL)
                            .urlField()
                        hint(
                            "Run scripts/ios-mock-oauth-provider.py on this Mac and enter http://127.0.0.1:<port>. The simulator shares the Mac's loopback; a device cannot reach it."
                        )
                    } else {
                        TextField("Issuer", text: $issuer)
                            .urlField()
                    }
                }

                Section("Client") {
                    if useMockProvider {
                        LabeledContent("Client ID", value: SampleSettings.mockClientID)
                        LabeledContent("Redirect URI", value: SampleSettings.mockRedirectURI)
                        LabeledContent("Scopes", value: SampleSettings.mockScopes)
                        hint(
                            "Pinned for the mock provider: it accepts only these values, and it serves no ID Token (the SDK requires an HTTPS issuer to validate one)."
                        )
                    } else {
                        TextField("Client ID", text: $clientID)
                            .urlField()
                        TextField("Redirect URI", text: $redirectURI)
                            .urlField()
                        if let warning = redirectWarning {
                            Text(warning)
                                .font(.footnote)
                                .foregroundStyle(.orange)
                        }
                        TextField("Scopes", text: $scopes)
                            .urlField()
                    }
                }

                Section("Session") {
                    Toggle("Private browser session", isOn: $prefersEphemeralSession)
                    hint(
                        "On: the sheet shares no cookies with Safari and iOS shows no consent alert. Off: iOS first asks whether the app may use the provider's website to sign in."
                    )
                    LabeledContent("Timeout (seconds)") {
                        TextField("300", value: $timeoutSeconds, format: .number)
                            .keyboardType(.numberPad)
                            .multilineTextAlignment(.trailing)
                    }
                    hint("The authorize call waits without a timeout of its own; 0 waits indefinitely.")
                }

                Section {
                    Button("Sign in") {
                        model.signIn(with: settings)
                    }
                    .disabled(model.isWaiting)
                    Button("Cancel", role: .cancel) {
                        model.cancel()
                    }
                    .disabled(!model.isWaiting)
                }

                Section("Status") {
                    Text(model.statusText)
                        .textSelection(.enabled)
                }

                if !model.resultText.isEmpty {
                    Section("Result") {
                        Text(model.resultText)
                            .textSelection(.enabled)
                            .font(.system(.footnote, design: .monospaced))
                    }
                }
            }
            .navigationTitle("NativeOIDC sample")
        }
    }

    private func hint(_ text: String) -> some View {
        Text(text)
            .font(.footnote)
            .foregroundStyle(.secondary)
    }

    /// A warning for redirect URIs the adapter rejects (`http`, or no scheme)
    /// or whose custom scheme the app's Info.plist does not register.
    private var redirectWarning: String? {
        guard let scheme = settings.redirectScheme else {
            return "The redirect URI needs a scheme, for example com.example.nativeoidcsample://oauth/callback."
        }
        if scheme == "http" {
            return "The iOS adapter rejects http redirects. Use a custom scheme or an HTTPS associated-domain redirect."
        }
        if scheme != "https" && !SampleSettings.registeredSchemes.contains(scheme) {
            return "The scheme \(scheme) is not registered in NativeOidcSample-Info.plist (CFBundleURLTypes). Add it there and rebuild."
        }
        return nil
    }
}

extension View {
    /// Text-field traits for URLs and identifiers: no autocapitalization or
    /// autocorrection.
    fileprivate func urlField() -> some View {
        self
            .textInputAutocapitalization(.never)
            .autocorrectionDisabled()
            .font(.body)
    }
}
