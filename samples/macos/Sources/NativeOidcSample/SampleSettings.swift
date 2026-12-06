import Foundation

/// The sample's provider configuration. The view persists the fields with
/// `@AppStorage` (the standard user defaults), so the app remembers them
/// between launches; this struct is the snapshot handed to the flow engine.
/// Only provider settings are stored — tokens and authentication state are
/// never written down (the same policy as the Android sample's preferences).
struct SampleSettings: Equatable {
    var useMockProvider: Bool
    var mockBaseURL: String
    var issuer: String
    var clientID: String
    var redirectURI: String
    var scopes: String
    var timeoutSeconds: Int

    // The local mock provider serves no ID Token, so the sample pins the mock
    // flow to a non-OIDC scope: the SDK validates ID Tokens against an HTTPS
    // issuer's JWKS, which a loopback provider cannot be.
    static let mockScopes = "profile"

    static let defaultIssuer = "https://issuer.example.com/"
    static let defaultClientID = "sample-public-client"
    static let defaultRedirectURI = "http://127.0.0.1/oauth/callback"
    static let defaultScopes = "openid profile"
    static let defaultTimeoutSeconds = 300

    /// The user-defaults keys the view binds with `@AppStorage`.
    enum Keys {
        static let useMockProvider = "useMockProvider"
        static let mockBaseURL = "mockBaseURL"
        static let issuer = "issuer"
        static let clientID = "clientID"
        static let redirectURI = "redirectURI"
        static let scopes = "scopes"
        static let timeoutSeconds = "timeoutSeconds"
    }

    /// The scopes the flow requests: the mock mode pins `profile`; the
    /// own-provider mode uses whatever the scopes field holds (comma-,
    /// space-, or tab-separated, like the Windows sample's `--scopes`).
    var requestedScopes: [String] {
        let source = useMockProvider ? Self.mockScopes : scopes
        return source
            .split(whereSeparator: { $0 == "," || $0 == " " || $0 == "\t" })
            .map(String.init)
            .filter { !$0.isEmpty }
    }

    /// The mock provider's base URL without a trailing slash, for composing
    /// the endpoints; nil when the field is empty.
    var mockBaseURLTrimmed: String? {
        let trimmed = mockBaseURL.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        return trimmed.hasSuffix("/") ? String(trimmed.dropLast()) : trimmed
    }

    /// The trimmed client ID, for the authorization options.
    var trimmedClientID: String {
        clientID.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    /// The trimmed redirect URI, for the authorization options.
    var trimmedRedirectURI: String {
        redirectURI.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    /// The trimmed issuer, for discovery.
    var trimmedIssuer: String {
        issuer.trimmingCharacters(in: .whitespacesAndNewlines)
    }
}