package net.projectflora.nativeoidc.sample

import android.net.Uri
import java.io.BufferedInputStream
import java.io.BufferedOutputStream
import java.io.ByteArrayOutputStream
import java.io.Closeable
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.net.SocketTimeoutException
import java.net.URLDecoder
import java.nio.charset.StandardCharsets
import java.security.MessageDigest
import java.util.Base64
import java.util.concurrent.Executors
import java.util.concurrent.RejectedExecutionException
import java.util.concurrent.atomic.AtomicBoolean

/**
 * A minimal OIDC provider that runs inside this sample app.
 *
 * It binds 127.0.0.1 on an OS-chosen port, so only this app and a browser on
 * the same device can reach it; it never serves real credentials. It serves
 * two endpoints:
 *
 * - `GET /authorize` validates the authorization code + PKCE request, accepts
 *   only the redirect URI the sample registered (an exact match with
 *   [expectedRedirectUri]), and answers a valid request with a `302` redirect
 *   to that URI with a code and the request's state, so the Custom Tab flow
 *   runs without any typing in the browser. A request with any other
 *   `redirect_uri` is rejected with `400` and no redirect, so no request
 *   parameter is ever reflected into a response body.
 * - `POST /token` validates the code, client ID, redirect URI, and PKCE
 *   verifier, and returns an access token, refresh token, and the requested
 *   scope.
 *
 * The SDK accepts HTTP endpoints only on loopback hosts, so a host-machine
 * provider is unreachable from an emulator; running the provider in the app
 * is what makes the sample turnkey. It is adapted from the in-process
 * `MockAuthorizationServer` that the library's own emulator tests use.
 *
 * The flow uses the `profile` scope: it returns no ID Token, and the sample
 * therefore builds the provider configuration from explicit endpoints rather
 * than discovery (discovery requires an HTTPS issuer). Unlike a real
 * provider, authorization codes are reusable, so the sign-in button works on
 * every tap.
 */
class MockOidcProvider : Closeable {
    private val serverSocket =
        ServerSocket(0, 8, InetAddress.getByName("127.0.0.1"))

    private val stopped = AtomicBoolean(false)
    private val lock = Any()
    private var pending: PendingAuthorization? = null

    private val connectionExecutor =
        Executors.newCachedThreadPool { runnable ->
            Thread(runnable, "mock-oidc-connection").apply { isDaemon = true }
        }
    private val serverThread =
        Thread({ serve() }, "mock-oidc-server").apply { isDaemon = true; start() }

    /** The provider base URL, for example `http://127.0.0.1:54321`. */
    val baseUrl: String = "http://127.0.0.1:${serverSocket.localPort}"

    /**
     * The redirect URI the sample registered, which `/authorize` must match
     * exactly. Before each mock sign-in, MainActivity registers the redirect
     * URI the SDK sends for the current settings: the configured value as the
     * SDK serializes it, which can differ from the raw settings string (for
     * example, a non-ASCII path arrives percent-encoded). While it is null, or
     * a request's `redirect_uri` differs from it, `/authorize` answers `400`
     * without redirecting.
     */
    @Volatile
    var expectedRedirectUri: String? = null

    /** One recorded authorization request, to validate the token request. */
    private data class PendingAuthorization(
        val clientId: String,
        val redirectUri: String,
        val state: String,
        val challenge: String,
        val scope: String?,
    )

    override fun close() {
        stopped.set(true)
        serverSocket.close()
        connectionExecutor.shutdownNow()
        serverThread.join(1_000)
    }

    private fun serve() {
        while (!stopped.get()) {
            val socket =
                try {
                    serverSocket.accept()
                } catch (_: Exception) {
                    if (stopped.get()) return
                    continue
                }
            try {
                connectionExecutor.execute {
                    try {
                        socket.use { handle(it) }
                    } catch (_: SocketTimeoutException) {
                        // Browsers open speculative connections before sending a
                        // request; nothing to serve on those.
                    } catch (_: Exception) {
                        // A dropped connection is not interesting to the sample.
                    }
                }
            } catch (_: RejectedExecutionException) {
                // close() shut the executor down between accept() and this
                // submission: close the accepted socket and end the loop.
                socket.close()
                return
            }
        }
    }

    private fun handle(socket: Socket) {
        socket.soTimeout = 10_000
        val input = BufferedInputStream(socket.getInputStream())
        val output = BufferedOutputStream(socket.getOutputStream())
        val requestLine = readLine(input) ?: return
        val headers = mutableMapOf<String, String>()
        while (true) {
            val line = readLine(input) ?: return
            if (line.isEmpty()) break
            val separator = line.indexOf(':')
            if (separator > 0) {
                headers[line.substring(0, separator).trim().lowercase()] =
                    line.substring(separator + 1).trim()
            }
        }

        val bodyLength = headers["content-length"]?.toIntOrNull() ?: 0
        val body = ByteArray(bodyLength)
        input.readFully(body)
        val requestTarget = requestLine.split(' ').getOrNull(1) ?: "/"
        val uri = Uri.parse("$baseUrl$requestTarget")

        when (uri.path) {
            "/health" -> respond(output, 200, "text/plain", "ok".toByteArray())
            "/authorize" -> handleAuthorize(output, parseForm(uri.encodedQuery.orEmpty()))
            "/token" -> handleToken(output, parseForm(String(body, StandardCharsets.UTF_8)))
            else -> respond(output, 404, "text/plain", byteArrayOf())
        }
    }

    private fun handleAuthorize(
        output: BufferedOutputStream,
        parameters: Map<String, String>,
    ) {
        val clientId = parameters["client_id"].orEmpty()
        val redirectUri = parameters["redirect_uri"].orEmpty()
        val state = parameters["state"].orEmpty()
        val challenge = parameters["code_challenge"].orEmpty()
        val expected = expectedRedirectUri
        if (
            parameters["response_type"] != "code" ||
            parameters["code_challenge_method"] != "S256" ||
            clientId.isEmpty() ||
            redirectUri.isEmpty() ||
            state.isEmpty() ||
            challenge.isEmpty() ||
            expected == null ||
            redirectUri != expected
        ) {
            // Includes an unregistered redirect_uri: answer 400 without any
            // redirect, so no request parameter is reflected back (RFC 6749
            // §4.1.2.1).
            respond(output, 400, "text/plain", "Invalid authorization request".toByteArray())
            return
        }

        val callback =
            Uri.parse(redirectUri)
                .buildUpon()
                .appendQueryParameter("code", "mock-code")
                .appendQueryParameter("state", state)
                .build()
                .toString()
        if (callback.any { it.code < 0x20 || it.code > 0x7E }) {
            // The response headers are written as US-ASCII, and a control
            // character (for example a decoded CR or LF) must never reach the
            // Location header, so reject anything outside printable ASCII.
            respond(output, 400, "text/plain", "Invalid authorization request".toByteArray())
            return
        }

        synchronized(lock) {
            // The mock keeps the latest request, so the sample's sign-in
            // button works on every tap, even after a cancelled flow.
            pending =
                PendingAuthorization(
                    clientId = clientId,
                    redirectUri = redirectUri,
                    state = state,
                    challenge = challenge,
                    scope = parameters["scope"],
                )
        }

        // A 302 with a Location header carries no request parameter in a
        // response body, so there is nothing to inject; Custom Tabs follow a
        // redirect to the app's custom scheme the same way they follow the
        // in-page script this replaced.
        respond(output, 302, "text/plain", byteArrayOf(), location = callback)
    }

    private fun handleToken(
        output: BufferedOutputStream,
        parameters: Map<String, String>,
    ) {
        val authorization = synchronized(lock) { pending }
        val verifier = parameters["code_verifier"].orEmpty()
        if (
            authorization == null ||
            parameters["grant_type"] != "authorization_code" ||
            parameters["code"] != "mock-code" ||
            parameters["client_id"] != authorization.clientId ||
            parameters["redirect_uri"] != authorization.redirectUri ||
            s256(verifier) != authorization.challenge
        ) {
            respond(
                output,
                400,
                "application/json",
                (
                    """{"error":"invalid_grant","error_description":"The token request does not match the authorization request"}"""
                ).toByteArray(StandardCharsets.UTF_8),
            )
            return
        }

        val members =
            mutableListOf(
                "\"access_token\":\"mock-access-token\"",
                "\"token_type\":\"Bearer\"",
                "\"expires_in\":3600",
                "\"refresh_token\":\"mock-refresh-token\"",
            )
        authorization.scope?.let { members += "\"scope\":\"${jsonEscape(it)}\"" }
        val response = "{" + members.joinToString(",") + "}"
        respond(
            output,
            200,
            "application/json",
            response.toByteArray(StandardCharsets.UTF_8),
        )
    }

    private fun respond(
        output: BufferedOutputStream,
        status: Int,
        contentType: String,
        body: ByteArray,
        location: String? = null,
    ) {
        val reason =
            when (status) {
                200 -> "OK"
                302 -> "Found"
                400 -> "Bad Request"
                else -> "Not Found"
            }
        val headers =
            "HTTP/1.1 $status $reason\r\n" +
                location?.let { "Location: $it\r\n" }.orEmpty() +
                "Content-Type: $contentType\r\n" +
                "Content-Length: ${body.size}\r\n" +
                "Cache-Control: no-store\r\n" +
                "Connection: close\r\n\r\n"
        output.write(headers.toByteArray(StandardCharsets.US_ASCII))
        output.write(body)
        output.flush()
    }

    private fun parseForm(value: String): Map<String, String> =
        value
            .split('&')
            .filter(String::isNotEmpty)
            .associate { field ->
                val separator = field.indexOf('=')
                val name = if (separator < 0) field else field.substring(0, separator)
                val content = if (separator < 0) "" else field.substring(separator + 1)
                URLDecoder.decode(name, StandardCharsets.UTF_8.name()) to
                    URLDecoder.decode(content, StandardCharsets.UTF_8.name())
            }

    private fun readLine(input: BufferedInputStream): String? {
        val bytes = ByteArrayOutputStream()
        while (true) {
            val value = input.read()
            if (value < 0) return if (bytes.size() == 0) null else bytes.toString("US-ASCII")
            if (value == '\n'.code) break
            if (value != '\r'.code) bytes.write(value)
        }
        return bytes.toString("US-ASCII")
    }

    private fun BufferedInputStream.readFully(target: ByteArray) {
        var offset = 0
        while (offset < target.size) {
            val count = read(target, offset, target.size - offset)
            if (count < 0) throw IllegalStateException("Request body ended early")
            offset += count
        }
    }

    private fun jsonEscape(value: String): String =
        value
            .replace("\\", "\\\\")
            .replace("\"", "\\\"")
            .replace("\n", "\\n")
            .replace("\r", "\\r")
            .replace("\t", "\\t")

    private fun s256(verifier: String): String? {
        val digest =
            try {
                MessageDigest.getInstance("SHA-256")
                    .digest(verifier.toByteArray(StandardCharsets.US_ASCII))
            } catch (_: Exception) {
                return null
            }
        return Base64.getUrlEncoder().withoutPadding().encodeToString(digest)
    }
}
