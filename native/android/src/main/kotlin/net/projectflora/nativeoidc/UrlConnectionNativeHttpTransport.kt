package net.projectflora.nativeoidc

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import uniffi.native_oidc.FfiCancellationHandle
import uniffi.native_oidc.FfiException
import uniffi.native_oidc.FfiHttpHeader
import uniffi.native_oidc.FfiHttpRequest
import uniffi.native_oidc.FfiHttpResponse
import uniffi.native_oidc.NativeHttpTransport
import java.io.ByteArrayOutputStream
import java.io.IOException
import java.net.HttpURLConnection
import java.net.MalformedURLException
import java.net.URL
import java.nio.charset.StandardCharsets
import kotlin.coroutines.resumeWithException

/** Overall per-request deadline: 60 seconds, from dispatch through reading
 * the complete response body. */
private const val DEFAULT_REQUEST_DEADLINE_MILLIS = 60_000L

/**
 * `HttpURLConnection`-based UniFFI transport that does not follow redirects.
 *
 * The implementation disconnects active connections when the coroutine or
 * shared cancellation handle is cancelled. Every request is bounded by a
 * 60-second overall deadline: finite connection and read timeouts act as
 * safeguards, and an independent watchdog completes the request with a
 * transport failure and disconnects the connection on expiry, releasing the
 * blocked I/O worker without touching the shared host cancellation handle.
 * Platform HTTP caching is disabled; JWKS freshness is controlled by the Rust
 * core.
 */
class UrlConnectionNativeHttpTransport internal constructor(
    private val requestDeadlineMillis: Long = DEFAULT_REQUEST_DEADLINE_MILLIS,
) : NativeHttpTransport {
    public constructor() : this(DEFAULT_REQUEST_DEADLINE_MILLIS)

    override suspend fun execute(
        request: FfiHttpRequest,
        cancellation: FfiCancellationHandle,
    ): FfiHttpResponse {
        val connection = openConnection(request.url)
        connection.instanceFollowRedirects = false
        connection.useCaches = false
        // Finite connection and read timeouts as safeguards: no worker may
        // block on a single socket operation for unbounded time.
        connection.connectTimeout = requestDeadlineMillis.toInt()
        connection.readTimeout = requestDeadlineMillis.toInt()
        val cancellationScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        val cancellationWatcher =
            cancellationScope.launch {
                cancellation.cancelled()
                connection.disconnect()
            }
        // Set when the overall deadline expires, so the body reader stops
        // early and closes the stream. `disconnect()` alone cannot do this:
        // it is a no-op while a response is still being read, so a body that
        // keeps delivering data past the deadline would otherwise keep an I/O
        // worker blocked until its (finite) read timeout.
        val deadlineHit = CompletableDeferred<Unit>()

        return suspendCancellableCoroutine { continuation ->
            continuation.invokeOnCancellation {
                cancellation.cancel()
                connection.disconnect()
                cancellationScope.cancel()
            }
            // The overall deadline, enforced independently of the connection
            // timeouts above: the connection may keep receiving data past it
            // (each read then succeeds, so the read timeout never fires).
            val deadlineWatcher =
                cancellationScope.launch {
                    delay(requestDeadlineMillis)
                    // The shared host cancellation handle is never touched: it
                    // belongs to the whole operation, and its other in-flight
                    // requests must not see a cancellation. Resume the caller
                    // with the deadline's error first, then signal the body
                    // reader to stop, then make best-effort cleanup.
                    continuation.resumeWithException(
                        FfiException.TransportFailure("HTTP request timed out"),
                    )
                    deadlineHit.complete(Unit)
                    connection.disconnect()
                    cancellationScope.cancel()
                }
            Dispatchers.IO.dispatch(continuation.context) {
                try {
                    if (!continuation.isActive) return@dispatch
                    if (cancellation.isCancelled()) throw FfiException.Cancelled()
                    val response = executeRequest(connection, request, cancellation, deadlineHit)
                    continuation.resumeWith(Result.success(response))
                } catch (error: FfiException) {
                    continuation.resumeWithException(error)
                } catch (error: IOException) {
                    val failure =
                        if (cancellation.isCancelled()) {
                            FfiException.Cancelled()
                        } else {
                            FfiException.TransportFailure(error.message ?: "HTTP request failed")
                        }
                    continuation.resumeWithException(failure)
                } catch (error: IllegalArgumentException) {
                    continuation.resumeWithException(
                        FfiException.InvalidInput(error.message ?: "HTTP request is invalid"),
                    )
                } catch (error: SecurityException) {
                    continuation.resumeWithException(
                        FfiException.TransportFailure(error.message ?: "HTTP request was denied"),
                    )
                } finally {
                    // Cancelling the scope also cancels the deadline watcher.
                    cancellationWatcher.cancel()
                    cancellationScope.cancel()
                    connection.disconnect()
                }
            }
        }
    }

    private fun openConnection(requestUrl: String): HttpURLConnection {
        val url =
            try {
                URL(requestUrl)
            } catch (_: MalformedURLException) {
                throw FfiException.InvalidInput("HTTP request URL is invalid")
            }
        return try {
            url.openConnection() as HttpURLConnection
        } catch (_: ClassCastException) {
            throw FfiException.InvalidInput("HTTP request URL must use HTTP or HTTPS")
        } catch (error: SecurityException) {
            throw FfiException.TransportFailure(error.message ?: "HTTP request was denied")
        }
    }

    private fun executeRequest(
        connection: HttpURLConnection,
        request: FfiHttpRequest,
        cancellation: FfiCancellationHandle,
        deadlineHit: CompletableDeferred<Unit>,
    ): FfiHttpResponse {
        connection.requestMethod = request.method
        request.headers.forEach { header ->
            val value = String(header.value, StandardCharsets.ISO_8859_1)
            connection.addRequestProperty(header.name, value)
        }
        if (request.body.isNotEmpty()) {
            connection.doOutput = true
            connection.outputStream.use { it.write(request.body) }
        }

        val status = connection.responseCode
        if (cancellation.isCancelled()) throw FfiException.Cancelled()
        val body = readResponseBody(connection, request.method, status, deadlineHit)
        val headers =
            connection.headerFields.flatMap { (name, values) ->
                if (name == null) {
                    emptyList()
                } else {
                    values.orEmpty().map { value ->
                        FfiHttpHeader(
                            name = name,
                            value = value.toByteArray(StandardCharsets.ISO_8859_1),
                        )
                    }
                }
            }
        if (cancellation.isCancelled()) throw FfiException.Cancelled()
        return FfiHttpResponse(status.toUShort(), headers, body)
    }

    private fun readResponseBody(
        connection: HttpURLConnection,
        method: String,
        status: Int,
        deadlineHit: CompletableDeferred<Unit>,
    ): ByteArray {
        if (method.equals("HEAD", ignoreCase = true) || status == 204 || status == 304) {
            return byteArrayOf()
        }
        val stream =
            connection.errorStream ?: try {
                connection.inputStream
            } catch (_: IOException) {
                null
            }
        // Read until EOF, or until the overall deadline expires. Checking after
        // each read is what a body that keeps trickling data (defeating the
        // read timeout) cannot dodge: the loop stops, the `use` block closes
        // the stream, and the server observes the connection closing.
        val output = ByteArrayOutputStream()
        stream?.use { input ->
            val buffer = ByteArray(8192)
            while (!deadlineHit.isCompleted) {
                val read = input.read(buffer)
                if (read == -1) break
                output.write(buffer, 0, read)
            }
        }
        return output.toByteArray()
    }
}
