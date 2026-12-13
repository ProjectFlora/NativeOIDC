package net.projectflora.nativeoidc

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.asCoroutineDispatcher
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
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean

/** Overall per-request deadline: 60 seconds, from dispatch through reading
 * the complete response body. */
private const val DEFAULT_REQUEST_DEADLINE_MILLIS = 60_000L

/**
 * `HttpURLConnection`-based UniFFI transport that does not follow redirects.
 *
 * The implementation disconnects active connections when the coroutine or
 * shared cancellation handle is cancelled. Every request is bounded by a
 * 60-second overall deadline: finite connection and read timeouts act as
 * safeguards, an independent watchdog completes the request with a transport
 * failure on expiry, and the cancellation watcher completes it with a
 * cancellation as soon as the shared handle is cancelled — either way the
 * blocked I/O worker is released, even when the worker itself is queued on
 * a saturated I/O pool and never runs, without the shared host cancellation
 * handle being touched by a deadline. Both watchers run on a dedicated
 * bookkeeping thread, not on the shared I/O pool: a body that keeps
 * delivering data holds a pool slot for the whole request, so a deadline
 * that resumed on that pool could not fire while the pool was saturated.
 * Connection cleanup is offloaded to a couple of cleanup threads because
 * `disconnect()` is a no-op while a response is still being read. The
 * result is delivered through one atomic completion path, so the deadline,
 * a worker outcome, and cancellation can race without resuming the request
 * twice. Platform HTTP caching is disabled; JWKS freshness is controlled by
 * the Rust core.
 */
class UrlConnectionNativeHttpTransport internal constructor(
    private val requestDeadlineMillis: Long = DEFAULT_REQUEST_DEADLINE_MILLIS,
    /**
     * Test-only synchronization point: invoked right before each attempt to
     * read the response body (see [readResponseBody]), so that once it has
     * fired, the worker is guaranteed to enter a body read — a test can
     * synchronize on that instead of guessing from server-side events.
     * Never set in production: it must not block or throw, and it adds no
     * behavior when left null.
     */
    private val onBodyReadStart: (() -> Unit)? = null,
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
        // The request's cancellation watcher and deadline watchdog run on a
        // dedicated process-wide bookkeeping thread (see
        // `bookkeepingDispatcher`), never on the shared I/O pool: that pool
        // is exactly what the blocking socket reads occupy, so a deadline
        // that had to resume on it could not fire while the pool was
        // saturated by a body that keeps delivering data.
        val cancellationScope =
            CoroutineScope(SupervisorJob() + bookkeepingDispatcher)
        // Set when reading the response body must stop: on the overall
        // deadline expiring, or on cancellation. `disconnect()` alone cannot
        // do this: it is a no-op while a response is still being read, so a
        // body that keeps delivering data would otherwise keep an I/O worker
        // blocked until its (finite) read timeout or until the deadline.
        val stopReading = CompletableDeferred<Unit>()

        return suspendCancellableCoroutine { continuation ->
            // One atomic completion path: the I/O worker, the deadline
            // watchdog, and the cancellation watcher can all race to finish
            // the request, but only the first of them may resume the
            // continuation. A second resume would throw, and the worker runs
            // on a raw dispatched runnable outside coroutine exception
            // handling, so a losing race would otherwise escape as an
            // uncaught process-level exception.
            val completed = AtomicBoolean(false)
            fun complete(result: Result<FfiHttpResponse>) {
                if (completed.compareAndSet(false, true) && continuation.isActive) {
                    continuation.resumeWith(result)
                }
            }
            val cancellationWatcher =
                cancellationScope.launch {
                    cancellation.cancelled()
                    // Claim the result before signalling the reader to stop:
                    // the worker can be woken by `stopReading` and exit its
                    // body read with the bytes received so far, and a truncated
                    // body must not win the completion CAS instead of
                    // `Cancelled`. The timeout path already claims before
                    // stopping; do the same here.
                    complete(Result.failure(FfiException.Cancelled()))
                    stopReading.complete(Unit)
                    disconnect(connection)
                }
            continuation.invokeOnCancellation {
                cancellation.cancel()
                stopReading.complete(Unit)
                disconnect(connection)
                cancellationScope.cancel()
            }
            // The overall deadline, enforced independently of the connection
            // timeouts above: the connection may keep receiving data past it
            // (each read then succeeds, so the read timeout never fires).
            // Scheduling path: `cancellationScope` runs on
            // `bookkeepingDispatcher`, a dedicated thread, so the deadline
            // fires even when every slot of the shared I/O pool is held by
            // blocking reads. Everything it does here is non-blocking; only
            // the possibly blocking `disconnect()` is offloaded, to the
            // cleanup pool.
            val deadlineWatcher =
                cancellationScope.launch {
                    delay(requestDeadlineMillis)
                    // The shared host cancellation handle is never touched: it
                    // belongs to the whole operation, and its other in-flight
                    // requests must not see a cancellation. Always deliver a
                    // result on expiry: a transport failure, or `Cancelled`
                    // if the host cancellation already won — the
                    // cancellation watcher's delivery normally takes the CAS
                    // and this is then a no-op, but the request must never
                    // be left pending past the deadline. Then signal the body
                    // reader to stop and make best-effort cleanup.
                    if (cancellation.isCancelled()) {
                        complete(Result.failure(FfiException.Cancelled()))
                    } else {
                        complete(
                            Result.failure(FfiException.TransportFailure("HTTP request timed out")),
                        )
                    }
                    stopReading.complete(Unit)
                    disconnect(connection)
                    cancellationScope.cancel()
                }
            Dispatchers.IO.dispatch(continuation.context) {
                try {
                    if (!continuation.isActive) return@dispatch
                    if (cancellation.isCancelled()) throw FfiException.Cancelled()
                    val response = executeRequest(connection, request, cancellation, stopReading)
                    complete(Result.success(response))
                } catch (error: FfiException) {
                    complete(Result.failure(error))
                } catch (error: IOException) {
                    val failure =
                        if (cancellation.isCancelled()) {
                            FfiException.Cancelled()
                        } else {
                            FfiException.TransportFailure(error.message ?: "HTTP request failed")
                        }
                    complete(Result.failure(failure))
                } catch (error: IllegalArgumentException) {
                    complete(
                        Result.failure(FfiException.InvalidInput(error.message ?: "HTTP request is invalid")),
                    )
                } catch (error: SecurityException) {
                    complete(
                        Result.failure(FfiException.TransportFailure(error.message ?: "HTTP request was denied")),
                    )
                } finally {
                    // Runs for every outcome, including one another path
                    // already delivered: cancel the request's own watchers
                    // and release the connection (offloaded, so a possibly
                    // blocking `disconnect()` never holds an I/O pool slot).
                    // The shared host cancellation handle is never touched
                    // here.
                    cancellationWatcher.cancel()
                    cancellationScope.cancel()
                    disconnect(connection)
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
        stopReading: CompletableDeferred<Unit>,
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
        val body = readResponseBody(connection, request.method, status, stopReading)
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
        stopReading: CompletableDeferred<Unit>,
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
        // Read until EOF, or until `stopReading` is set (the overall deadline
        // expiring, or cancellation). Checking after each read is what a body
        // that keeps trickling data (defeating the read timeout) cannot dodge:
        // the loop stops, the `use` block closes the stream, and the server
        // observes the connection closing.
        val output = ByteArrayOutputStream()
        stream?.use { input ->
            val buffer = ByteArray(8192)
            while (!stopReading.isCompleted) {
                // Test-only hook: fires right before each read attempt, so
                // after it has fired once the worker is guaranteed to enter
                // the body read below; a test can synchronize on that
                // instead of guessing from server-side events.
                onBodyReadStart?.invoke()
                val read = input.read(buffer)
                if (read == -1) break
                output.write(buffer, 0, read)
            }
        }
        return output.toByteArray()
    }

    companion object {
        /**
         * The cancellation watcher and the deadline watchdog of every request
         * run on this one dedicated process-wide thread instead of
         * `Dispatchers.IO`. The I/O pool is process-wide and bounded, and
         * its threads are exactly what the blocking socket reads occupy: a
         * body that keeps delivering data (defeating the read timeout) holds
         * a slot for the whole request, so a deadline that had to resume on
         * that pool could not fire while the pool was saturated, and the
         * request would hang past the overall deadline. Everything this
         * thread does is non-blocking — resuming a continuation, completing
         * a deferred, cancelling a scope, and submitting cleanup work — so
         * one thread serves every request in the process.
         */
        private val bookkeepingDispatcher =
            Executors.newSingleThreadExecutor { runnable ->
                Thread(runnable, "native-oidc-http-bookkeeping").apply { isDaemon = true }
            }.asCoroutineDispatcher()

        /**
         * `HttpURLConnection.disconnect()` is a no-op while a response is
         * still being read and can otherwise block, so connection cleanup is
         * offloaded here, to a couple of daemon threads, instead of running
         * on the bookkeeping thread or an I/O pool slot. Cleanup is best
         * effort: the request is already complete when it runs, so a failure
         * must not escape as an uncaught exception on a cleanup thread.
         */
        private val cleanupExecutor =
            Executors.newFixedThreadPool(2) { runnable ->
                Thread(runnable, "native-oidc-http-cleanup").apply { isDaemon = true }
            }

        private fun disconnect(connection: HttpURLConnection) {
            try {
                cleanupExecutor.execute {
                    try {
                        connection.disconnect()
                    } catch (_: Throwable) {
                        // Swallowed on purpose: best-effort cleanup, see above.
                    }
                }
            } catch (_: Throwable) {
                // The executor was shut down (only on JVM exit); the request
                // is already complete, so there is nothing more to do.
            }
        }
    }
}
