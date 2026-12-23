package net.projectflora.nativeoidc

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import uniffi.native_oidc.FfiCancellationHandle
import uniffi.native_oidc.FfiException
import uniffi.native_oidc.FfiHttpHeader
import uniffi.native_oidc.FfiHttpRequest
import uniffi.native_oidc.FfiHttpResponse
import uniffi.native_oidc.NoHandle
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.net.HttpURLConnection
import java.net.InetAddress
import java.net.ServerSocket
import java.net.URL
import java.net.URLConnection
import java.net.URLStreamHandler
import java.nio.charset.StandardCharsets
import java.util.Collections
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Request encoding, error mapping, cancellation points, and response body
 * handling of [UrlConnectionNativeHttpTransport] (Issue #471). The deadline
 * and cancellation races are in [UrlConnectionNativeHttpTransportTest].
 *
 * The assertions read the variant fields (`v1`), never `toString()` or
 * `message`: those call the Rust core's exported Display, and JVM unit
 * tests run without the native library.
 */
class UrlConnectionNativeHttpTransportMappingTest {
    @Test
    fun sendsRequestHeadersAndBodyOnTheWire() =
        runBlocking {
            val server = RecordingHttpServer("HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            try {
                val body = "grant_type=authorization_code&code=abc".toByteArray(StandardCharsets.US_ASCII)
                val response =
                    execute(
                        FfiHttpRequest(
                            method = "POST",
                            url = server.url,
                            headers =
                                listOf(
                                    header("Content-Type", "application/x-www-form-urlencoded"),
                                    header("Accept", "application/json"),
                                ),
                            body = body,
                        ),
                    )

                assertEquals(200.toUShort(), response.status)
                assertArrayEquals("ok".toByteArray(), response.body)
                val request = server.request()
                assertTrue(request.head, request.head.startsWith("POST /token HTTP/1.1\r\n"))
                assertTrue(request.head, request.head.contains("\r\nContent-Type: application/x-www-form-urlencoded\r\n"))
                assertTrue(request.head, request.head.contains("\r\nAccept: application/json\r\n"))
                assertArrayEquals(body, request.body)
            } finally {
                server.close()
            }
        }

    @Test
    fun returnsResponseHeadersAsIso88591Bytes() =
        runBlocking {
            val server =
                RecordingHttpServer(
                    "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nX-Test: one\r\nX-Test: two\r\nConnection: close\r\n\r\n",
                )
            try {
                val response = execute(get(server.url))

                val values =
                    response.headers
                        .filter { it.name.equals("X-Test", ignoreCase = true) }
                        .map { String(it.value, StandardCharsets.ISO_8859_1) }
                        .sorted()
                assertEquals(listOf("one", "two"), values)
                // The status line has a null header name and is not a header.
                assertTrue(response.headers.none { it.name.startsWith("HTTP/") })
            } finally {
                server.close()
            }
        }

    @Test
    fun decodesRequestHeaderBytesAsIso88591AndEncodesResponseHeadersTheSameWay() =
        runBlocking {
            // "caf" plus 0xE9 (e acute in ISO-8859-1), a byte that is not valid UTF-8 on its own.
            val latin1 = "caf" + 0xE9.toChar()
            val url = FakeConnections.register("latin1", FakeBehavior(responseHeaders = mapOf("X-Name" to listOf(latin1))))
            val response =
                execute(
                    FfiHttpRequest(
                        method = "POST",
                        url = url,
                        headers = listOf(FfiHttpHeader("X-Name", byteArrayOf('c'.code.toByte(), 'a'.code.toByte(), 'f'.code.toByte(), 0xE9.toByte()))),
                        body = byteArrayOf(1, 2, 3),
                    ),
                )

            val sent = FakeConnections.lastConnection("latin1")
            assertEquals(listOf(latin1), sent.recordedHeaders["X-Name"])
            assertEquals("POST", sent.requestMethod)
            assertArrayEquals(byteArrayOf(1, 2, 3), sent.sentBody.toByteArray())
            val returned = response.headers.single { it.name == "X-Name" }
            assertArrayEquals(byteArrayOf('c'.code.toByte(), 'a'.code.toByte(), 'f'.code.toByte(), 0xE9.toByte()), returned.value)
        }

    @Test
    fun aRequestWithoutBodyDoesNotOpenTheOutputStream() =
        runBlocking {
            val url = FakeConnections.register("no-body", FakeBehavior())

            execute(get(url))

            assertFalse(FakeConnections.lastConnection("no-body").doOutput)
        }

    @Test
    fun invalidUrlFailsWithInvalidInput() =
        runBlocking {
            val error = executeFailure(get("not a url"))

            assertTrue("Expected InvalidInput, got ${error.javaClass.name}", error is FfiException.InvalidInput)
            assertEquals("HTTP request URL is invalid", (error as FfiException.InvalidInput).v1)
        }

    @Test
    fun nonHttpSchemeFailsWithInvalidInput() =
        runBlocking {
            val error = executeFailure(get("file:///nonexistent/native-oidc-test"))

            assertTrue("Expected InvalidInput, got ${error.javaClass.name}", error is FfiException.InvalidInput)
            assertEquals("HTTP request URL must use HTTP or HTTPS", (error as FfiException.InvalidInput).v1)
        }

    @Test
    fun securityExceptionWhileOpeningTheConnectionFailsWithTransportFailure() =
        runBlocking {
            val url =
                FakeConnections.register(
                    "open-denied",
                    FakeBehavior(onOpen = { throw SecurityException("network access denied") }),
                )

            val error = executeFailure(get(url))

            assertTrue("Expected TransportFailure, got ${error.javaClass.name}", error is FfiException.TransportFailure)
            assertTrue((error as FfiException.TransportFailure).v1.contains("network access denied"))
        }

    @Test
    fun securityExceptionDuringTheRequestFailsWithTransportFailure() =
        runBlocking {
            val url =
                FakeConnections.register(
                    "request-denied",
                    FakeBehavior(responseCode = { throw SecurityException("socket denied") }),
                )

            val error = executeFailure(get(url))

            assertTrue("Expected TransportFailure, got ${error.javaClass.name}", error is FfiException.TransportFailure)
            assertTrue((error as FfiException.TransportFailure).v1.contains("socket denied"))
        }

    @Test
    fun illegalHeaderFailsWithInvalidInput() =
        runBlocking {
            // HttpURLConnection rejects a header name with a colon with an
            // IllegalArgumentException before connecting, so nothing listens
            // on the discard port.
            val error =
                executeFailure(
                    FfiHttpRequest(
                        method = "GET",
                        url = "http://127.0.0.1:9/token",
                        headers = listOf(header("X-Bad:Name", "value")),
                        body = byteArrayOf(),
                    ),
                )

            assertTrue("Expected InvalidInput, got ${error.javaClass.name}", error is FfiException.InvalidInput)
        }

    @Test
    fun ioExceptionFailsWithTransportFailure() =
        runBlocking {
            val url = FakeConnections.register("io-fails", FakeBehavior(responseCode = { throw IOException("connection reset") }))

            val error = executeFailure(get(url))

            assertTrue("Expected TransportFailure, got ${error.javaClass.name}", error is FfiException.TransportFailure)
            assertEquals("connection reset", (error as FfiException.TransportFailure).v1)
        }

    @Test
    fun ioExceptionAfterCancellationFailsWithCancelled() =
        runBlocking {
            val cancellation = WorkerOnlyCancellationHandle()
            val url =
                FakeConnections.register(
                    "io-fails-cancelled",
                    FakeBehavior(responseCode = {
                        cancellation.cancel()
                        throw IOException("socket closed")
                    }),
                )

            val error = executeFailure(get(url), cancellation)

            assertTrue("Expected Cancelled, got ${error.javaClass.name}", error is FfiException.Cancelled)
        }

    @Test
    fun cancellationBeforeTheRequestStartsNeverConnects() =
        runBlocking {
            val connected = AtomicBoolean(false)
            val url =
                FakeConnections.register(
                    "cancelled-before-connect",
                    FakeBehavior(responseCode = {
                        connected.set(true)
                        200
                    }),
                )
            val cancellation = WorkerOnlyCancellationHandle()
            cancellation.cancel()

            val error = executeFailure(get(url), cancellation)

            assertTrue("Expected Cancelled, got ${error.javaClass.name}", error is FfiException.Cancelled)
            // The result comes from the worker, so it has finished by now.
            assertFalse("the request was sent after cancellation", connected.get())
        }

    @Test
    fun cancellationAfterTheStatusLineSkipsTheResponseBody() =
        runBlocking {
            val cancellation = WorkerOnlyCancellationHandle()
            val bodyRead = AtomicBoolean(false)
            val url =
                FakeConnections.register(
                    "cancelled-after-status",
                    FakeBehavior(
                        responseCode = {
                            cancellation.cancel()
                            200
                        },
                        inputStream = {
                            bodyRead.set(true)
                            ByteArrayInputStream("late".toByteArray())
                        },
                    ),
                )

            val error = executeFailure(get(url), cancellation)

            assertTrue("Expected Cancelled, got ${error.javaClass.name}", error is FfiException.Cancelled)
            // The worker stops right after the status line; the body is never opened.
            assertFalse("the response body was read after cancellation", bodyRead.get())
        }

    @Test
    fun headResponseHasAnEmptyBody() =
        runBlocking {
            val server = RecordingHttpServer("HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\n")
            try {
                val response = execute(FfiHttpRequest("HEAD", server.url, emptyList(), byteArrayOf()))

                assertEquals(200.toUShort(), response.status)
                assertEquals(0, response.body.size)
                assertTrue(server.request().head.startsWith("HEAD /token HTTP/1.1\r\n"))
            } finally {
                server.close()
            }
        }

    @Test
    fun noContentAndNotModifiedResponsesHaveAnEmptyBody() =
        runBlocking {
            for ((status, reason) in listOf(204 to "No Content", 304 to "Not Modified")) {
                val server = RecordingHttpServer("HTTP/1.1 $status $reason\r\nConnection: close\r\n\r\n")
                try {
                    val response = execute(get(server.url))

                    assertEquals(status.toUShort(), response.status)
                    assertEquals(0, response.body.size)
                } finally {
                    server.close()
                }
            }
        }

    @Test
    fun headNoContentAndNotModifiedNeverOpenTheResponseBody() =
        runBlocking {
            // The wire tests above cannot tell a skipped body from an empty
            // one, so the fake connection offers a body and records whether
            // the transport asked for it.
            for ((method, status) in listOf("HEAD" to 200, "GET" to 204, "GET" to 304)) {
                val bodyOpened = AtomicBoolean(false)
                val host = "no-body-${method.lowercase()}-$status"
                val url =
                    FakeConnections.register(
                        host,
                        FakeBehavior(
                            responseCode = { status },
                            inputStream = {
                                bodyOpened.set(true)
                                ByteArrayInputStream("unexpected".toByteArray())
                            },
                        ),
                    )

                val response = execute(FfiHttpRequest(method, url, emptyList(), byteArrayOf()))

                assertEquals(status.toUShort(), response.status)
                assertEquals(0, response.body.size)
                assertFalse("$method $status opened the response body", bodyOpened.get())
            }
        }

    @Test
    fun errorStatusBodyIsReadFromTheErrorStream() =
        runBlocking {
            val payload = """{"error":"invalid_grant"}"""
            val server =
                RecordingHttpServer(
                    "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: ${payload.length}\r\nConnection: close\r\n\r\n$payload",
                )
            try {
                val response = execute(get(server.url))

                assertEquals(400.toUShort(), response.status)
                assertEquals(payload, String(response.body, StandardCharsets.UTF_8))
            } finally {
                server.close()
            }
        }

    @Test
    fun aFailingInputStreamWithoutErrorStreamYieldsAnEmptyBody() =
        runBlocking {
            val url =
                FakeConnections.register(
                    "no-stream",
                    FakeBehavior(responseCode = { 500 }, inputStream = { throw IOException("no body") }),
                )

            val response = execute(get(url))

            assertEquals(500.toUShort(), response.status)
            assertEquals(0, response.body.size)
        }

    private suspend fun execute(
        request: FfiHttpRequest,
        cancellation: FfiCancellationHandle = MappingCancellationHandle(),
    ): FfiHttpResponse = withTimeout(10_000) { UrlConnectionNativeHttpTransport().execute(request, cancellation) }

    private suspend fun executeFailure(
        request: FfiHttpRequest,
        cancellation: FfiCancellationHandle = MappingCancellationHandle(),
    ): FfiException =
        try {
            val response = execute(request, cancellation)
            fail("Expected a failure, got status ${response.status}")
            throw AssertionError()
        } catch (error: FfiException) {
            error
        }

    private fun get(url: String) = FfiHttpRequest("GET", url, emptyList(), byteArrayOf())

    private fun header(
        name: String,
        value: String,
    ) = FfiHttpHeader(name, value.toByteArray(StandardCharsets.ISO_8859_1))
}

private class MappingCancellationHandle : FfiCancellationHandle(NoHandle) {
    private val signal = CompletableDeferred<Unit>()

    override fun cancel() {
        signal.complete(Unit)
    }

    override fun isCancelled(): Boolean = signal.isCompleted

    override suspend fun cancelled() {
        signal.await()
    }
}

/**
 * A cancellation handle that only the transport's I/O worker can observe:
 * [isCancelled] reflects [cancel], but [cancelled] never returns, so the
 * cancellation watcher never completes the request. The worker's own
 * cancellation checks and its `IOException` mapping then decide the result,
 * and a test that receives it knows the worker has finished. With
 * [MappingCancellationHandle], the watcher could return `Cancelled` while the
 * worker was still running and hide a missing check in the worker.
 */
private class WorkerOnlyCancellationHandle : FfiCancellationHandle(NoHandle) {
    private val cancelled = AtomicBoolean(false)

    override fun cancel() {
        cancelled.set(true)
    }

    override fun isCancelled(): Boolean = cancelled.get()

    // Suspends until the watcher itself is cancelled (when the worker finishes).
    override suspend fun cancelled(): Unit = awaitCancellation()
}

/** How a fake connection behaves; each hook runs on the transport's I/O worker. */
private class FakeBehavior(
    val onOpen: () -> Unit = {},
    val responseCode: () -> Int = { 200 },
    val inputStream: () -> InputStream = { ByteArrayInputStream(byteArrayOf()) },
    val responseHeaders: Map<String, List<String>> = emptyMap(),
)

/**
 * A private URL scheme whose connections are [FakeHttpConnection]s, for the
 * failures a real socket cannot produce on demand (a `SecurityException`, or
 * a cancellation between the status line and the body). The stream handler
 * factory can be set only once per JVM, so it is installed once, and it
 * returns `null` for every other protocol, which leaves the JDK handlers in
 * charge of `http`, `https`, and `file` for the other tests.
 */
private object FakeConnections {
    const val SCHEME = "nativeoidc-test"
    private val behaviors = ConcurrentHashMap<String, FakeBehavior>()
    private val connections = ConcurrentHashMap<String, FakeHttpConnection>()

    init {
        URL.setURLStreamHandlerFactory { protocol ->
            if (protocol == SCHEME) {
                object : URLStreamHandler() {
                    override fun openConnection(url: URL): URLConnection {
                        val behavior = behaviors.getValue(url.host)
                        behavior.onOpen()
                        return FakeHttpConnection(url, behavior).also { connections[url.host] = it }
                    }
                }
            } else {
                null
            }
        }
    }

    fun register(
        host: String,
        behavior: FakeBehavior,
    ): String {
        behaviors[host] = behavior
        return "$SCHEME://$host/token"
    }

    fun lastConnection(host: String): FakeHttpConnection = connections.getValue(host)
}

private class FakeHttpConnection(
    url: URL,
    private val behavior: FakeBehavior,
) : HttpURLConnection(url) {
    val sentBody = ByteArrayOutputStream()

    // URLConnection.getRequestProperties() refuses to answer once connected,
    // so the headers the transport added are recorded here.
    val recordedHeaders = ConcurrentHashMap<String, MutableList<String>>()

    override fun addRequestProperty(
        key: String,
        value: String,
    ) {
        recordedHeaders.getOrPut(key) { mutableListOf() }.add(value)
        super.addRequestProperty(key, value)
    }

    override fun connect() {
        connected = true
    }

    override fun disconnect() {
    }

    override fun usingProxy(): Boolean = false

    override fun getResponseCode(): Int {
        connected = true
        return behavior.responseCode()
    }

    override fun getOutputStream(): OutputStream = sentBody

    override fun getInputStream(): InputStream = behavior.inputStream()

    override fun getErrorStream(): InputStream? = null

    override fun getHeaderFields(): Map<String?, List<String>> {
        val fields = LinkedHashMap<String?, List<String>>()
        fields[null] = listOf("HTTP/1.1 200 Fake")
        fields.putAll(behavior.responseHeaders)
        return Collections.unmodifiableMap(fields)
    }
}

private class RecordedRequest(
    val head: String,
    val body: ByteArray,
)

/** Serves one canned response and records the raw request it answered. */
private class RecordingHttpServer(
    response: String,
) : AutoCloseable {
    private val server = ServerSocket(0, 1, InetAddress.getByName("127.0.0.1"))
    val url: String = "http://127.0.0.1:${server.localPort}/token"
    private val recorded = CompletableDeferred<RecordedRequest>()

    private val worker =
        Thread {
            try {
                server.accept().use { socket ->
                    val input = socket.getInputStream()
                    val head = StringBuilder()
                    while (!head.endsWith("\r\n\r\n")) {
                        val next = input.read()
                        if (next == -1) break
                        head.append(next.toChar())
                    }
                    val length =
                        // In multiline mode `$` matches before the CRLF
                        // pair, so the line end is not consumed here.
                        Regex("(?im)^Content-Length:[ \\t]*(\\d+)[ \\t]*$")
                            .find(head)
                            ?.groupValues
                            ?.get(1)
                            ?.toInt() ?: 0
                    val body = ByteArray(length)
                    var offset = 0
                    while (offset < length) {
                        val read = input.read(body, offset, length - offset)
                        if (read == -1) break
                        offset += read
                    }
                    recorded.complete(RecordedRequest(head.toString(), body))
                    socket.getOutputStream().apply {
                        write(response.toByteArray(StandardCharsets.ISO_8859_1))
                        flush()
                    }
                }
            } catch (error: IOException) {
                recorded.completeExceptionally(error)
            }
        }.apply {
            isDaemon = true
            start()
        }

    fun request(): RecordedRequest =
        runBlocking {
            withTimeout(TimeUnit.SECONDS.toMillis(5)) { recorded.await() }
        }

    override fun close() {
        server.close()
        worker.join(1_000)
    }
}
