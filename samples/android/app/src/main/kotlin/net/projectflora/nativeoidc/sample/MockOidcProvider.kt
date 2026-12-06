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
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.MessageDigest
import java.security.Signature
import java.security.interfaces.RSAPublicKey
import java.util.Base64
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean

/**
 * A minimal OIDC provider that runs inside this sample app.
 *
 * It binds 127.0.0.1 on an OS-chosen port, so only this app and a browser on
 * the same device can reach it; it never serves real credentials. It mimics
 * one authorization code + PKCE flow with `openid profile` end to end:
 * discovery, an auto-redirecting authorization page, a JWKS endpoint, and a
 * token endpoint that returns a signed ID Token.
 *
 * It is adapted from the in-process `MockAuthorizationServer` that the
 * library's own emulator tests use. Unlike a real provider, authorization
 * codes are reusable, so the sign-in button works on every tap.
 */
class MockOidcProvider : Closeable {
    private val serverSocket =
        ServerSocket(0, 8, InetAddress.getByName("127.0.0.1"))

    private val keyPair: KeyPair =
        KeyPairGenerator.getInstance("RSA").apply { initialize(2048) }
            .generateKeyPair()

    private val stopped = AtomicBoolean(false)
    private val lock = Any()
    private var pending: PendingAuthorization? = null
    private var flowCounter = 0

    private val connectionExecutor =
        Executors.newCachedThreadPool { runnable ->
            Thread(runnable, "mock-oidc-connection").apply { isDaemon = true }
        }
    private val serverThread =
        Thread({ serve() }, "mock-oidc-server").apply { isDaemon = true; start() }

    /** The provider base URL, for example `http://127.0.0.1:54321`. */
    val baseUrl: String = "http://127.0.0.1:${serverSocket.localPort}"

    /** One recorded authorization request, to validate the token request. */
    private data class PendingAuthorization(
        val clientId: String,
        val redirectUri: String,
        val state: String,
        val nonce: String?,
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
            "/.well-known/openid-configuration" -> respond(
                output,
                200,
                "application/json",
                discoveryDocument().toByteArray(StandardCharsets.UTF_8),
            )
            "/jwks" -> respond(
                output,
                200,
                "application/json",
                jwksDocument().toByteArray(StandardCharsets.UTF_8),
            )
            "/authorize" -> handleAuthorize(output, parseForm(uri.encodedQuery.orEmpty()))
            "/token" -> handleToken(
                output,
                parseForm(String(body, StandardCharsets.UTF_8)),
            )
            else -> respond(output, 404, "text/plain", byteArrayOf())
        }
    }

    private fun discoveryDocument(): String =
        """
        {
          "issuer": "$baseUrl",
          "authorization_endpoint": "$baseUrl/authorize",
          "token_endpoint": "$baseUrl/token",
          "jwks_uri": "$baseUrl/jwks",
          "response_types": ["code"],
          "grant_types": ["authorization_code"],
          "subject_types": ["public"],
          "id_token_signing_alg_values_supported": ["RS256"],
          "code_challenge_methods": ["S256"]
        }
        """.trimIndent()

    private fun jwksDocument(): String {
        val public = keyPair.public as RSAPublicKey
        return (
            "{" +
                "\"keys\":[{" +
                "\"kty\":\"RSA\"," +
                "\"use\":\"sig\"," +
                "\"key_ops\":[\"verify\"]," +
                "\"kid\":\"$KID\"," +
                "\"n\":\"${base64Url(public.modulus)}\"," +
                "\"e\":\"${base64Url(public.publicExponent)}\"" +
                "}]" +
                "}"
            )
    }

    private fun handleAuthorize(
        output: BufferedOutputStream,
        parameters: Map<String, String>,
    ) {
        val clientId = parameters["client_id"].orEmpty()
        val redirectUri = parameters["redirect_uri"].orEmpty()
        val state = parameters["state"].orEmpty()
        val challenge = parameters["code_challenge"].orEmpty()
        if (
            parameters["response_type"] != "code" ||
            parameters["code_challenge_method"] != "S256" ||
            clientId.isEmpty() ||
            redirectUri.isEmpty() ||
            state.isEmpty() ||
            challenge.isEmpty()
        ) {
            respond(output, 400, "text/plain", "Invalid authorization request".toByteArray())
            return
        }

        synchronized(lock) {
            // The mock keeps the latest request, so the sample's sign-in
            // button works on every tap, even after a cancelled flow.
            pending = PendingAuthorization(
                clientId = clientId,
                redirectUri = redirectUri,
                state = state,
                nonce = parameters["nonce"],
                challenge = challenge,
                scope = parameters["scope"],
            )
            flowCounter += 1
        }

        val callback = Uri.parse(redirectUri)
            .buildUpon()
            .appendQueryParameter("code", "mock-code")
            .appendQueryParameter("state", state)
            .build()
            .toString()
        // A real provider shows a sign-in page; the mock redirects straight
        // away so the whole flow runs without any typing in the browser.
        val html =
            "<!doctype html><meta charset=\"utf-8\"><title>Mock provider</title>" +
                "<p>Mock provider: redirecting to the app.</p>" +
                "<script>window.location.replace(\"$callback\");</script>" +
                "<noscript><meta http-equiv=\"refresh\" content=\"0;url=$callback\">" +
                "</noscript>"
        respond(output, 200, "text/html; charset=utf-8", html.toByteArray(StandardCharsets.UTF_8))
    }

    private fun handleToken(
        output: BufferedOutputStream,
        parameters: Map<String, String>,
    ) {
        val authorization = synchronized(lock) { pending }
        val verifier = parameters["code_verifier"].orEmpty()
        val expectedChallenge = authorization?.challenge
        if (
            authorization == null ||
            parameters["grant_type"] != "authorization_code" ||
            parameters["code"] != "mock-code" ||
            parameters["client_id"] != authorization.clientId ||
            parameters["redirect_uri"] != authorization.redirectUri ||
            expectedChallenge == null ||
            s256(verifier) != expectedChallenge
        ) {
            respond(
                output,
                400,
                "application/json",
                """{"error":"invalid_grant","error_description":"The token request does not match the authorization request"}"""
                    .toByteArray(StandardCharsets.UTF_8),
            )
            return
        }

        val now = (System.currentTimeMillis() / 1000)
        val idToken =
            signIdToken(
                (
                    "{" +
                        "\"iss\":\"${jsonEscape(baseUrl)}\"," +
                        "\"sub\":\"mock-user\"," +
                        "\"aud\":\"${jsonEscape(authorization.clientId)}\"," +
                        "\"exp\":${now + 3600}," +
                        "\"iat\":$now" +
                        (authorization.nonce?.let { ",\"nonce\":${jsonEscape(it)}" } ?: "") +
                        "}"
                    ),
            )
        val response =
            "{" +
                "\"access_token\":\"mock-access-token\"," +
                "\"token_type\":\"Bearer\"," +
                "\"expires_in\":3600," +
                "\"refresh_token\":\"mock-refresh-token\"," +
                (
                    authorization.scope
                        ?.let { "\"scope\":\"${jsonEscape(it)}\"," }
                        ?: ""
                ) +
                "\"id_token\":\"$idToken\"" +
                "}"
        respond(
            output,
            200,
            "application/json",
            response.toByteArray(StandardCharsets.UTF_8),
        )
    }

    private fun signIdToken(claimsJson: String): String {
        val header = "{\"alg\":\"RS256\",\"typ\":\"JWT\",\"kid\":\"$KID\"}"
        val signingInput =
            base64Url(header.toByteArray(StandardCharsets.US_ASCII)) + "." +
                base64Url(claimsJson.toByteArray(StandardCharsets.UTF_8))
        val signature =
            Signature.getInstance("SHA256withRSA").apply {
                initSign(keyPair.private)
                update(signingInput.toByteArray(StandardCharsets.US_ASCII))
            }.sign()
        return "$signingInput." + base64Url(signature)
    }

    private fun respond(
        output: BufferedOutputStream,
        status: Int,
        contentType: String,
        body: ByteArray,
    ) {
        val reason = if (status == 200) "OK" else if (status == 400) "Bad Request" else "Not Found"
        val headers =
            "HTTP/1.1 $status $reason\r\n" +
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

    private fun base64Url(bytes: ByteArray): String =
        Base64.getUrlEncoder().withoutPadding().encodeToString(bytes)

    private fun base64Url(value: java.math.BigInteger): String =
        base64Url(value.toByteArray())

    private fun s256(verifier: String): String? {
        val digest =
            try {
                MessageDigest.getInstance("SHA-256")
                    .digest(verifier.toByteArray(StandardCharsets.US_ASCII))
            } catch (_: Exception) {
                return null
            }
        return base64Url(digest)
    }

    private companion object {
        const val KID = "mock-key-1"
    }
}
