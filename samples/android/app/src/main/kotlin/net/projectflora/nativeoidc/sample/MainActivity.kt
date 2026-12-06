package net.projectflora.nativeoidc.sample

import android.app.Activity
import android.os.Bundle
import android.view.View
import android.widget.Button
import android.widget.EditText
import android.widget.RadioGroup
import android.widget.TextView
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import net.projectflora.nativeoidc.AndroidAuthorizationAdapter
import net.projectflora.nativeoidc.AndroidAuthorizationAdapterException
import net.projectflora.nativeoidc.AndroidRedirectConfiguration
import net.projectflora.nativeoidc.UrlConnectionNativeHttpTransport
import uniffi.native_oidc.FfiAuthorizationOptions
import uniffi.native_oidc.FfiCancellationHandle
import uniffi.native_oidc.FfiException
import uniffi.native_oidc.FfiServiceConfiguration
import uniffi.native_oidc.FfiTokenResponse
import java.time.Instant
import java.time.ZoneOffset
import java.util.Base64

class MainActivity : Activity() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    private lateinit var settings: SampleSettings
    private lateinit var provider: MockOidcProvider
    private lateinit var adapter: AndroidAuthorizationAdapter

    private lateinit var providerMode: RadioGroup
    private lateinit var issuerView: EditText
    private lateinit var clientIdView: EditText
    private lateinit var redirectUriView: EditText
    private lateinit var redirectSchemeHint: TextView
    private lateinit var scopesView: EditText
    private lateinit var scopesHint: TextView
    private lateinit var signInButton: Button
    private lateinit var cancelButton: Button
    private lateinit var statusView: TextView
    private lateinit var resultView: TextView

    private var waiting = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_main)

        settings = SampleSettings(this)
        provider = MockOidcProvider()
        adapter = AndroidAuthorizationAdapter(this)

        providerMode = findViewById(R.id.providerMode)
        issuerView = findViewById(R.id.issuer)
        clientIdView = findViewById(R.id.clientId)
        redirectUriView = findViewById(R.id.redirectUri)
        redirectSchemeHint = findViewById(R.id.redirectSchemeHint)
        scopesView = findViewById(R.id.scopes)
        scopesHint = findViewById(R.id.scopesHint)
        signInButton = findViewById(R.id.signIn)
        cancelButton = findViewById(R.id.cancel)
        statusView = findViewById(R.id.status)
        resultView = findViewById(R.id.result)

        val values = settings.load()
        clientIdView.setText(values.clientId)
        redirectUriView.setText(values.redirectUri)
        providerMode.check(
            if (values.useMockProvider) R.id.mockProvider else R.id.ownProvider,
        )
        onProviderModeChanged(values)

        providerMode.setOnCheckedChangeListener { _, _ -> onProviderModeChanged() }
        signInButton.setOnClickListener { signIn() }
        cancelButton.setOnClickListener { adapter.cancel() }

        setWaiting(false)
        statusView.text =
            "Ready. The mock provider is listening on ${provider.baseUrl}." +
                " Pick a provider mode and tap Sign in."
    }

    override fun onDestroy() {
        scope.cancel()
        provider.close()
        super.onDestroy()
    }

    private fun onProviderModeChanged(values: SampleSettings.Values? = null) {
        val useMock = providerMode.checkedRadioButtonId == R.id.mockProvider
        issuerView.isEnabled = !useMock
        issuerView.setText(
            (values ?: settings.load()).let { if (useMock) provider.baseUrl else it.issuer },
        )
        if (useMock) {
            scopesView.setText(SampleSettings.MOCK_SCOPES)
            scopesView.isEnabled = false
            scopesHint.text =
                "Pinned to profile for the mock provider: it serves no ID Token, and the SDK" +
                    " requires an HTTPS issuer to validate one."
            scopesHint.visibility = View.VISIBLE
        } else {
            scopesView.isEnabled = true
            scopesHint.visibility = View.GONE
        }
        saveCurrent()
        updateRedirectSchemeHint()
    }

    private fun currentValues(): SampleSettings.Values =
        SampleSettings.Values(
            useMockProvider = providerMode.checkedRadioButtonId == R.id.mockProvider,
            issuer = issuerView.text.toString(),
            clientId = clientIdView.text.toString(),
            redirectUri = redirectUriView.text.toString(),
            scopes = scopesView.text.toString(),
        )

    private fun saveCurrent() {
        settings.save(currentValues())
    }

    private fun setWaiting(active: Boolean) {
        waiting = active
        signInButton.isEnabled = !active
        cancelButton.isEnabled = active
        if (active) {
            statusView.text =
                "Waiting for the callback in the browser." +
                    " If you close the Custom Tab, Android does not notify this app, so the wait" +
                    " continues until you tap Cancel."
        }
    }

    private fun signIn() {
        if (waiting) return
        saveCurrent()
        val values = currentValues()
        if (values.clientId.isBlank()) {
            statusView.text = "Set the client ID first."
            return
        }
        if (!values.useMockProvider && values.issuer.isBlank()) {
            statusView.text = "Set the issuer URL first (for example https://issuer.example.com/)."
            return
        }
        setWaiting(true)
        resultView.text = ""
        scope.launch {
            try {
                val transport = UrlConnectionNativeHttpTransport()
                val cancellation = FfiCancellationHandle()
                val configuration =
                    if (values.useMockProvider) {
                        // Explicit endpoints: the SDK accepts loopback HTTP only for the
                        // endpoints (never for discovery), so the local provider is used
                        // without an HTTPS issuer.
                        statusView.text =
                            "Contacting the mock provider at ${provider.baseUrl} ..."
                        FfiServiceConfiguration(
                            "${provider.baseUrl}/authorize",
                            "${provider.baseUrl}/token",
                        )
                    } else {
                        statusView.text =
                            "Discovering the provider at ${values.issuer} ..."
                        FfiServiceConfiguration.discover(
                            issuer = values.issuer,
                            transport = transport,
                            cancellation = cancellation,
                        )
                    }
                statusView.text =
                    "Configuration ready (authorize endpoint" +
                        " ${configuration.authorizationEndpoint()})." +
                        " Opening the authorization URL in a Custom Tab ..."
                val state =
                    adapter.authorize(
                        configuration,
                        FfiAuthorizationOptions(
                            clientId = values.clientId,
                            redirectUri = values.redirectUri,
                            scopes =
                                if (values.useMockProvider) {
                                    SampleSettings.MOCK_SCOPES.split(' ')
                                } else {
                                    values.scopes.split(' ')
                                }.filter(String::isNotBlank),
                            additionalParameters = emptyList(),
                            additionalTokenParameters = emptyList(),
                        ),
                        AndroidRedirectConfiguration(
                            appLinkUri = null,
                            customSchemeUri = values.redirectUri,
                        ),
                        transport,
                    )
                val tokens = state.tokenResponse()
                val expiresAt = state.expiresAt()
                statusView.text =
                    "Authorization complete. Tap Sign in to run the flow again."
                resultView.text = renderResult(tokens, expiresAt)
            } catch (error: FfiException.Cancelled) {
                statusView.text = "Cancelled: the callback wait was stopped."
                resultView.text = ""
            } catch (error: CancellationException) {
                statusView.text = "Cancelled."
                resultView.text = ""
            } catch (error: FfiException) {
                showError(error)
            } catch (error: AndroidAuthorizationAdapterException) {
                showError(error)
            } catch (error: Exception) {
                showError(error)
            } finally {
                setWaiting(false)
            }
        }
    }

    private fun showError(error: Throwable) {
        statusView.text = "Failed: ${error::class.simpleName}"
        val hint =
            when (error) {
                is AndroidAuthorizationAdapterException.CallbackActivityNotRegistered ->
                    "\nThe redirect URI's scheme must match the scheme this app registered for" +
                        " the callback activity in its manifest (see the scheme hint above)."
                is AndroidAuthorizationAdapterException.InvalidRedirectConfiguration ->
                    "\nThe redirect URI is not a usable custom-scheme URI for this app."
                is AndroidAuthorizationAdapterException.BrowserUnavailable ->
                    "\nNo Custom Tab browser could be opened. The emulator image or device" +
                        " needs a Custom Tabs-capable browser such as Chrome."
                is AndroidAuthorizationAdapterException.AuthorizationAlreadyRunning ->
                    "\nAnother authorization is still active on this screen; tap Cancel first."
                is FfiException.AuthorizationServer ->
                    "\nThe provider rejected the request or the callback; the description above" +
                        " is the provider's own (treat it as untrusted diagnostic text)."
                is FfiException.TransportFailure ->
                    "\nIf you are using your own provider, check the issuer URL and the" +
                        " device's network connection."
                is FfiException ->
                    "\nCheck the configuration values (issuer, client ID, redirect URI, scopes);" +
                        " the Kotlin guide's error table explains every SDK error type."
                else -> ""
            }
        resultView.text = (error.message ?: error.toString()) + hint
    }

    private fun renderResult(tokens: FfiTokenResponse, expiresAt: ULong?): String {
        val expiry =
            expiresAt?.let { seconds ->
                " (${Instant.ofEpochSecond(seconds.toLong()).atOffset(ZoneOffset.UTC)})"
            } ?: ""
        val lines =
            listOfNotNull(
                "Access token: ${tokens.accessToken}",
                "Token type:   ${tokens.tokenType}",
                "Expires in:   ${tokens.expiresIn?.toString() ?: "?"} seconds$expiry",
                tokens.refreshToken?.let { "Refresh token: $it" },
                tokens.scope?.let { "Scope:        $it" },
                null,
            )
        val idTokenBlock =
            tokens.idToken?.let { idToken ->
                (
                    listOf(
                        null,
                        "ID token (verified by the SDK; decoded payload shown):",
                    ) +
                        idToken.split('.')
                            .getOrNull(1)
                            ?.let { payload ->
                                listOf(
                                    try {
                                        Base64.getUrlDecoder()
                                            .decode(payload)
                                            .toString(Charsets.UTF_8)
                                    } catch (_: Exception) {
                                        "(undecodable)"
                                    }
                                )
                            } ?: listOf("(no payload)")
                )
            } ?: emptyList()
        return (lines + idTokenBlock).joinToString("\n")
    }

    private fun updateRedirectSchemeHint() {
        val values = currentValues()
        val matches = values.redirectScheme == SampleSettings.CALLBACK_SCHEME
        redirectSchemeHint.text =
            if (matches) {
                ""
            } else {
                "This app's manifest registers the callback activity for the scheme" +
                    " ${SampleSettings.CALLBACK_SCHEME}; the configured redirect URI uses" +
                    " ${values.redirectScheme}. Authorization will fail with" +
                    " CallbackActivityNotRegistered until the manifest is updated (search for" +
                    " ${SampleSettings.CALLBACK_SCHEME} in app/src/main/AndroidManifest.xml)."
            }
        redirectSchemeHint.visibility =
            if (matches) View.GONE else View.VISIBLE
    }

    override fun onPause() {
        super.onPause()
        if (!waiting) saveCurrent()
        updateRedirectSchemeHint()
    }
}
