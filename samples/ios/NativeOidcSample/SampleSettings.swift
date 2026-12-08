import Foundation

/// The sample's provider configuration. The view persists the fields with
/// `@AppStorage` (the standard user defaults), so the app remembers them
/// between launches; this struct is the snapshot handed to the flow engine.
/// Only provider settings are stored — tokens and authentication state are
/// never written down (the same policy as the macOS and Android samples).
struct SampleSettings: Equatable {
    var useMockProvider: Bool
    var mockBaseURL: String
    var issuer: String
    var clientID: String
    var redirectURI: String
    var scopes: String
    var prefersEphemeralSession: Bool
    var timeoutSeconds: Int

    // The local mock provider (scripts/ios-mock-oauth-provider.py, the same
    // mock the CI iOS flow check uses) accepts exactly one client ID, one
    // redirect URI, and one scope, so the mock flow pins all three. It serves
    // no ID Token: the SDK validates ID Tokens against an HTTPS issuer's JWKS,
    // which a loopback provider cannot be, so the scope is a non-OIDC one.
    static let mockClientID = "ios-smoke-client"
    static let mockRedirectURI = "nativeoidc-smoke://oauth/callback"
    static let mockScopes = "profile"

    static let defaultIssuer = "https://issuer.example.com/"
    static let defaultClientID = "sample-public-client"
    // The scheme is registered in NativeOidcSample-Info.plist; replace both
    // with the scheme registered for your client at your provider.
    static let defaultRedirectURI = "com.example.nativeoidcsample://oauth/callback"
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
        static let prefersEphemeralSession = "prefersEphemeralSession"
        static let timeoutSeconds = "timeoutSeconds"
    }

    /// The scopes the flow requests: the mock mode pins `profile`; the
    /// own-provider mode uses whatever the scopes field holds (comma-,
    /// space-, or tab-separated, like the other samples).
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

    /// The client ID the flow sends: pinned in the mock mode, the trimmed
    /// field otherwise.
    var effectiveClientID: String {
        useMockProvider
            ? Self.mockClientID
            : clientID.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    /// The redirect URI the flow sends: pinned in the mock mode, the trimmed
    /// field otherwise.
    var effectiveRedirectURI: String {
        useMockProvider
            ? Self.mockRedirectURI
            : redirectURI.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    /// The trimmed issuer, for discovery.
    var trimmedIssuer: String {
        issuer.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    /// The scheme of the redirect URI the flow sends, lowercased; nil when
    /// the URI has none.
    var redirectScheme: String? {
        URLComponents(string: effectiveRedirectURI)?.scheme?.lowercased()
    }

    /// The custom URL schemes registered in the app's Info.plist
    /// (`CFBundleURLTypes`), lowercased.
    static var registeredSchemes: Set<String> {
        let types =
            Bundle.main.object(forInfoDictionaryKey: "CFBundleURLTypes") as? [[String: Any]] ?? []
        return Set(
            types
                .flatMap { $0["CFBundleURLSchemes"] as? [String] ?? [] }
                .map { $0.lowercased() })
    }
}
