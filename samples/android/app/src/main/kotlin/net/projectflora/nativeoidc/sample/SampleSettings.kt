package net.projectflora.nativeoidc.sample

import android.content.Context
import android.content.SharedPreferences

/**
 * The sample's configuration, persisted so the app remembers it between
 * launches. Only provider settings are stored; tokens and authentication
 * state are never written down.
 */
class SampleSettings(context: Context) {
    private val preferences: SharedPreferences =
        context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    data class Values(
        val useMockProvider: Boolean,
        val issuer: String,
        val clientId: String,
        val redirectUri: String,
        val scopes: String,
    ) {
        /** The redirect's scheme, for example `net.projectflora.nativeoidc.sample`. */
        val redirectScheme: String
            get() = redirectUri.substringBefore(':').substringBefore('/')
    }

    fun load(): Values =
        Values(
            useMockProvider = preferences.getBoolean(KEY_USE_MOCK, true),
            issuer = preferences.getString(KEY_ISSUER, DEFAULT_ISSUER) ?: DEFAULT_ISSUER,
            clientId = preferences.getString(KEY_CLIENT_ID, DEFAULT_CLIENT_ID) ?: DEFAULT_CLIENT_ID,
            redirectUri =
                preferences.getString(KEY_REDIRECT_URI, DEFAULT_REDIRECT_URI)
                    ?: DEFAULT_REDIRECT_URI,
            scopes = preferences.getString(KEY_SCOPES, DEFAULT_SCOPES) ?: DEFAULT_SCOPES,
        )

    fun save(values: Values) {
        preferences.edit()
            .putBoolean(KEY_USE_MOCK, values.useMockProvider)
            .putString(KEY_ISSUER, values.issuer)
            .putString(KEY_CLIENT_ID, values.clientId)
            .putString(KEY_REDIRECT_URI, values.redirectUri)
            .putString(KEY_SCOPES, values.scopes)
            .apply()
    }

    /**
     * The own-provider issuer and scopes, stored separately from the mock
     * display values so switching provider modes never overwrites them: the
     * mock mode shows the loopback URL and the pinned `profile` scope in the
     * shared fields, but the user's own-provider values stay here and are
     * restored when switching back.
     */
    fun loadOwnProvider(): OwnProviderValues =
        OwnProviderValues(
            issuer = preferences.getString(KEY_OWN_ISSUER, DEFAULT_ISSUER) ?: DEFAULT_ISSUER,
            scopes = preferences.getString(KEY_OWN_SCOPES, DEFAULT_SCOPES) ?: DEFAULT_SCOPES,
        )

    fun saveOwnProvider(values: OwnProviderValues) {
        preferences.edit()
            .putString(KEY_OWN_ISSUER, values.issuer)
            .putString(KEY_OWN_SCOPES, values.scopes)
            .apply()
    }

    data class OwnProviderValues(val issuer: String, val scopes: String)

    companion object {
        // The manifest registers the library callback activity for this
        // scheme; keep the two in step when the applicationId changes.
        const val CALLBACK_SCHEME = "net.projectflora.nativeoidc.sample"

        const val DEFAULT_REDIRECT_URI = "$CALLBACK_SCHEME:/oauth/callback"
        const val DEFAULT_ISSUER = "https://issuer.example.com/"
        const val DEFAULT_CLIENT_ID = "sample-public-client"
        const val DEFAULT_SCOPES = "openid profile"
        // The local mock provider serves no ID Token, so the sample pins the
        // mock flow to a non-OIDC scope (the SDK requires an HTTPS issuer to
        // validate ID Tokens, which a loopback provider cannot be).
        const val MOCK_SCOPES = "profile"

        private const val PREFS_NAME = "native-oidc-sample"
        private const val KEY_USE_MOCK = "use_mock_provider"
        private const val KEY_ISSUER = "issuer"
        private const val KEY_CLIENT_ID = "client_id"
        private const val KEY_REDIRECT_URI = "redirect_uri"
        private const val KEY_SCOPES = "scopes"
        private const val KEY_OWN_ISSUER = "own_issuer"
        private const val KEY_OWN_SCOPES = "own_scopes"
    }
}
