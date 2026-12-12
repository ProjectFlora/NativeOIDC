package net.projectflora.nativeoidc

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.async
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.native_oidc.FfiCancellationHandle
import uniffi.native_oidc.FfiException
import uniffi.native_oidc.FfiHttpRequest
import uniffi.native_oidc.NoHandle
import java.io.BufferedReader
import java.io.IOException
import java.net.InetAddress
import java.net.ServerSocket
import java.nio.charset.StandardCharsets
import java.util.concurrent.ConcurrentLinkedQueue
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger

class UrlConnectionNativeHttpTransportTest {
    @Test
    fun doesNotFollowHttpRedirects() =
        runBlocking {
            val server =
                LocalHttpServer(
                    responses =
                        listOf(
                            "HTTP/1.1 302 Found\r\nLocation: /final\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        ),
                )
            try {
                val response =
                    UrlConnectionNativeHttpTransport().execute(
                        request(server.url),
                        TestCancellationHandle(),
                    )

                assertEquals(302.toUShort(), response.status)
            } finally {
                server.close()
            }
        }

    @Test
    fun bypassesPlatformResponseCache() =
        runBlocking {
            val previous = java.net.ResponseCache.getDefault()
            val lookups =
                java.util.concurrent.atomic
                    .AtomicInteger()
            val stores =
                java.util.concurrent.atomic
                    .AtomicInteger()
            val cache =
                object : java.net.ResponseCache() {
                    override fun get(
                        uri: java.net.URI,
                        method: String,
                        headers: MutableMap<String, MutableList<String>>,
                    ): java.net.CacheResponse? {
                        lookups.incrementAndGet()
                        return null
                    }

                    override fun put(
                        uri: java.net.URI,
                        connection: java.net.URLConnection,
                    ): java.net.CacheRequest? {
                        stores.incrementAndGet()
                        return null
                    }
                }
            val server =
                LocalHttpServer(
                    listOf(
                        "HTTP/1.1 200 OK\r\nCache-Control: max-age=300\r\nContent-Length: 3\r\nConnection: close\r\n\r\none",
                        "HTTP/1.1 200 OK\r\nCache-Control: max-age=300\r\nContent-Length: 3\r\nConnection: close\r\n\r\ntwo",
                    ),
                )
            try {
                java.net.ResponseCache.setDefault(cache)
                val transport = UrlConnectionNativeHttpTransport()
                assertEquals("one", String(transport.execute(request(server.url), TestCancellationHandle()).body))
                assertEquals("two", String(transport.execute(request(server.url), TestCancellationHandle()).body))
                assertEquals(0, lookups.get())
                assertEquals(0, stores.get())
            } finally {
                java.net.ResponseCache.setDefault(previous)
                server.close()
            }
        }

    @Test
    fun cancellationDisconnectsAnActiveRequest() =
        runBlocking {
            val server = LocalHttpServer(responses = listOf(null))
            val cancellation = TestCancellationHandle()
            try {
                val pendingRequest =
                    async {
                        try {
                            UrlConnectionNativeHttpTransport().execute(request(server.url), cancellation)
                        } catch (error: FfiException.Cancelled) {
                            error
                        }
                    }
                assertTrue(
                    withContext(Dispatchers.IO) {
                        server.received.await(5, TimeUnit.SECONDS)
                    },
                )
                cancellation.cancel()

                val result = withTimeout(5_000) { pendingRequest.await() }
                assertTrue(result is FfiException.Cancelled)
            } finally {
                server.close()
            }
        }

    @Test
    fun coroutineCancellationDisconnectsAnActiveRequest() =
        runBlocking {
            val server = LocalHttpServer(responses = listOf(null))
            val cancellation = TestCancellationHandle()
            try {
                val pendingRequest =
                    async {
                        UrlConnectionNativeHttpTransport().execute(request(server.url), cancellation)
                    }
                assertTrue(
                    withContext(Dispatchers.IO) {
                        server.received.await(5, TimeUnit.SECONDS)
                    },
                )

                withTimeout(5_000) {
                    pendingRequest.cancelAndJoin()
                }

                assertTrue(cancellation.isCancelled())
            } finally {
                server.close()
            }
        }

    @Test
    fun stalledResponseFailsWithTransportFailureAtTheDeadline() =
        runBlocking {
            val server = LocalHttpServer(responses = listOf(null))
            val transport = UrlConnectionNativeHttpTransport(2_000)
            val cancellation = TestCancellationHandle()
            val uncaught = ConcurrentLinkedQueue<Throwable>()
            val previousHandler = Thread.getDefaultUncaughtExceptionHandler()
            withUncaughtWorkerExceptions(uncaught, previousHandler) {
                try {
                    val pendingRequest =
                        async {
                            try {
                                transport.execute(request(server.url), cancellation)
                            } catch (error: FfiException) {
                                error
                            }
                        }
                    assertTrue(
                        withContext(Dispatchers.IO) {
                            server.received.await(5, TimeUnit.SECONDS)
                        },
                    )

                    val result = withTimeout(10_000) { pendingRequest.await() }
                    assertTrue(result is FfiException.TransportFailure)

                    // The failed request must close the connection, releasing
                    // the blocked I/O worker.
                    assertTrue(
                        "the server never observed the client disconnect",
                        withContext(Dispatchers.IO) {
                            server.disconnected.await(5, TimeUnit.SECONDS)
                        },
                    )
                    // The timeout must not mark the shared host cancellation
                    // handle.
                    assertFalse(cancellation.isCancelled())
                    assertNoUncaughtWorkerExceptions(uncaught)
                } finally {
                    server.close()
                }
            }
        }

    @Test
    fun tricklingBodyFailsWithTransportFailureAtTheDeadline() =
        runBlocking {
            // `Connection: close` keeps the JVM test deterministic: the test
            // runs against `sun.net.www`, which parks a partially-read
            // keep-alive body in its connection cache and never closes the
            // socket from `close()`/`disconnect()` alone. A `close` response
            // makes the stream close send the FIN the server can observe.
            // (On Android's `HttpURLConnection`, a partially-read body is
            // closed in either case.)
            val headersAndPartialBody =
                "HTTP/1.1 200 OK\r\nContent-Length: 1000\r\nConnection: close\r\n\r\npartial"
            val server = LocalHttpServer(responses = listOf(headersAndPartialBody), drip = true)
            val transport = UrlConnectionNativeHttpTransport(2_000)
            val cancellation = TestCancellationHandle()
            val uncaught = ConcurrentLinkedQueue<Throwable>()
            val previousHandler = Thread.getDefaultUncaughtExceptionHandler()
            withUncaughtWorkerExceptions(uncaught, previousHandler) {
                try {
                    val pendingRequest =
                        async {
                            try {
                                transport.execute(request(server.url), cancellation)
                            } catch (error: FfiException) {
                                error
                            }
                        }
                    assertTrue(
                        withContext(Dispatchers.IO) {
                            server.received.await(5, TimeUnit.SECONDS)
                        },
                    )

                    val result = withTimeout(10_000) { pendingRequest.await() }
                    assertTrue(result is FfiException.TransportFailure)

                    assertTrue(
                        "the server never observed the client disconnect",
                        withContext(Dispatchers.IO) {
                            server.disconnected.await(5, TimeUnit.SECONDS)
                        },
                    )
                    assertFalse(cancellation.isCancelled())
                    assertNoUncaughtWorkerExceptions(uncaught)
                } finally {
                    server.close()
                }
            }
        }

    @Test
    fun deadlineFiresEvenWhenTheIoPoolIsSaturated() =
        runBlocking {
            // Regression for the deadline's scheduling path: the watchdog
            // must fire even when every slot of the process-wide
            // `Dispatchers.IO` pool is held by other blocking work. The
            // pool is filled *before* the request is dispatched, so the
            // request's worker is queued and can never run, and no socket
            // is even opened; only the deadline can end the request, and
            // the deadline must not need a pool slot to fire. Against the
            // previous scheduling (the watchdog on `Dispatchers.IO`) the
            // request hung past the test bound, because its resume was
            // queued behind the saturating sleepers.
            val transport = UrlConnectionNativeHttpTransport(1_000)
            val cancellation = TestCancellationHandle()
            val uncaught = ConcurrentLinkedQueue<Throwable>()
            val previousHandler = Thread.getDefaultUncaughtExceptionHandler()
            val release = CountDownLatch(1)
            val running = AtomicInteger()
            withUncaughtWorkerExceptions(uncaught, previousHandler) {
                try {
                    val sleepers = saturateIoPool(release, running)
                    try {
                        val pendingRequest =
                            async {
                                try {
                                    transport.execute(request("http://127.0.0.1:1/start"), cancellation)
                                } catch (error: FfiException) {
                                    error
                                }
                            }
                        val result = withTimeout(10_000) { pendingRequest.await() }
                        assertTrue(result is FfiException.TransportFailure)
                        // The type alone cannot tell the watchdog's failure
                        // from a worker's (e.g. a refused connection when a
                        // slot turns over); the message identifies the
                        // watchdog's delivery.
                        assertEquals(
                            "the deadline's failure, not a worker's",
                            "HTTP request timed out",
                            (result as FfiException.TransportFailure).v1,
                        )
                        assertFalse(cancellation.isCancelled())
                    } finally {
                        // Free the pool before the remaining steps so the
                        // queued worker and the late cleanup can drain.
                        release.countDown()
                        sleepers.forEach { it.join() }
                    }
                    assertNoUncaughtWorkerExceptions(uncaught)
                } finally {
                    // Must run even on failure: the queued sleepers block
                    // their pool slots until the latch releases, and
                    // `runBlocking` waits for its children to finish.
                    release.countDown()
                }
            }
        }

    @Test
    fun hostCancellationCompletesAQueuedRequestWithoutTheIoPool() =
        runBlocking {
            // Regression for the cancellation's scheduling path: with every
            // slot of the process-wide `Dispatchers.IO` pool held, a new
            // request's worker is queued and can never run. When its shared
            // cancellation handle is then cancelled, the request must still
            // complete with `Cancelled` — delivered by the cancellation
            // watcher on the bookkeeping thread alone — instead of staying
            // pending past the deadline: the deadline path must not assume
            // the queued worker delivered the cancellation result.
            val transport = UrlConnectionNativeHttpTransport(30_000)
            val cancellation = TestCancellationHandle()
            val uncaught = ConcurrentLinkedQueue<Throwable>()
            val previousHandler = Thread.getDefaultUncaughtExceptionHandler()
            val release = CountDownLatch(1)
            val running = AtomicInteger()
            withUncaughtWorkerExceptions(uncaught, previousHandler) {
                try {
                    val sleepers = saturateIoPool(release, running)
                    try {
                        // Start the child undispatched so `execute` reaches
                        // its suspension and enqueues the I/O worker before
                        // control returns here: the cancellation below then
                        // races a worker that is genuinely queued, and the
                        // pool stays held until the assertion.
                        val pendingRequest =
                            async(start = CoroutineStart.UNDISPATCHED) {
                                try {
                                    transport.execute(request("http://127.0.0.1:1/start"), cancellation)
                                } catch (error: FfiException) {
                                    error
                                }
                            }
                        cancellation.cancel()

                        val result = withTimeout(10_000) { pendingRequest.await() }
                        assertTrue(result is FfiException.Cancelled)
                    } finally {
                        // Free the pool before the remaining steps so the
                        // queued worker and the late cleanup can drain.
                        release.countDown()
                        sleepers.forEach { it.join() }
                    }
                    assertNoUncaughtWorkerExceptions(uncaught)
                } finally {
                    // Must run even on failure: the queued sleepers block
                    // their pool slots until the latch releases, and
                    // `runBlocking` waits for its children to finish.
                    release.countDown()
                }
            }
        }

    @Test
    fun hostCancellationDuringPartialBodyReadReturnsCancelled() =
        runBlocking {
            // Regression for the cancellation's ordering: when the host
            // cancels while the worker is reading a body, the transport must
            // return `Cancelled` — never the truncated body. The server
            // holds the connection after sending the headers and first chunk,
            // so the worker is still reading when the cancel lands; the
            // watcher must claim the result before signalling the reader to
            // stop, or the worker can wake with the bytes received so far and
            // win the completion CAS with a truncated response.
            val headersAndPartialBody =
                "HTTP/1.1 200 OK\r\nContent-Length: 1000\r\nConnection: close\r\n\r\npartial"
            val server = LocalHttpServer(responses = listOf(headersAndPartialBody), gate = true)
            val transport = UrlConnectionNativeHttpTransport(30_000)
            val cancellation = TestCancellationHandle()
            val uncaught = ConcurrentLinkedQueue<Throwable>()
            val previousHandler = Thread.getDefaultUncaughtExceptionHandler()
            withUncaughtWorkerExceptions(uncaught, previousHandler) {
                try {
                    val pendingRequest =
                        async {
                            try {
                                transport.execute(request(server.url), cancellation)
                            } catch (error: FfiException) {
                                error
                            }
                        }
                    assertTrue(
                        withContext(Dispatchers.IO) {
                            server.responseSent.await(5, TimeUnit.SECONDS)
                        },
                    )
                    // Give the worker time to enter the body read loop and
                    // consume the initial bytes before canceling.
                    Thread.sleep(100)
                    // The server is now holding the connection; the worker is
                    // reading the (trickling) body. Cancel the host while it
                    // does.
                    cancellation.cancel()

                    val result = withTimeout(10_000) { pendingRequest.await() }
                    assertTrue(result is FfiException.Cancelled)

                    assertTrue(
                        "the server never observed the client disconnect",
                        withContext(Dispatchers.IO) {
                            server.disconnected.await(5, TimeUnit.SECONDS)
                        },
                    )
                    assertNoUncaughtWorkerExceptions(uncaught)
                } finally {
                    server.close()
                }
            }
        }

    private fun request(url: String) =
        FfiHttpRequest(
            method = "GET",
            url = url,
            headers = emptyList(),
            body = byteArrayOf(),
        )

    /**
     * The request's I/O worker runs on a raw dispatched runnable, outside
     * coroutine exception handling, and the transport's bookkeeping and
     * cleanup threads are plain executor threads: a regression in any of
     * them would throw from a thread that no coroutine handles. On the JVM
     * such an escape surfaces only through the thread's uncaught-exception
     * handler, so this records escapes from the coroutine I/O pool and the
     * transport's own threads for the duration of `block`.
     */
    private suspend fun withUncaughtWorkerExceptions(
        uncaught: ConcurrentLinkedQueue<Throwable>,
        previousHandler: Thread.UncaughtExceptionHandler?,
        block: suspend () -> Unit,
    ) {
        Thread.setDefaultUncaughtExceptionHandler { thread, error ->
            if (thread.name.startsWith("DefaultDispatcher-worker") ||
                thread.name.contains("native-oidc-http")
            ) {
                uncaught.add(error)
            } else {
                previousHandler?.uncaughtException(thread, error)
            }
        }
        try {
            block()
        } finally {
            Thread.setDefaultUncaughtExceptionHandler(previousHandler)
        }
    }

    private fun assertNoUncaughtWorkerExceptions(uncaught: ConcurrentLinkedQueue<Throwable>) {
        // The `disconnected` latch counts from the server side when the
        // worker closes its stream; the worker's own post-completion code
        // (the completion race under test) and the offloaded cleanup run a
        // moment later. Let them finish before asserting that nothing
        // escaped.
        Thread.sleep(500)
        assertTrue(
            "an I/O worker or transport thread threw an uncaught exception after completing the request",
            uncaught.isEmpty(),
        )
    }

    /**
     * Fills every slot of the process-wide `Dispatchers.IO` pool with
     * coroutines that block on `release` (a blocking-read stand-in that
     * never yields its slot on its own), and waits until the pool is full.
     * The caller must release the latch and join the returned jobs before
     * finishing, so the pool is free for the other tests.
     */
    private suspend fun CoroutineScope.saturateIoPool(
        release: CountDownLatch,
        running: AtomicInteger,
    ): List<Job> {
        val poolSize = maxOf(64, Runtime.getRuntime().availableProcessors())
        val sleepers =
            (1..(poolSize + 8)).map {
                async(Dispatchers.IO) {
                    running.incrementAndGet()
                    try {
                        release.await()
                    } finally {
                        running.decrementAndGet()
                    }
                }
            }
        val filledBy = System.nanoTime() + TimeUnit.SECONDS.toNanos(15)
        while (running.get() < poolSize && System.nanoTime() < filledBy) {
            Thread.sleep(25)
        }
        assertTrue(
            "the I/O pool was not fully occupied (running=$running of $poolSize slots)",
            running.get() >= poolSize,
        )
        return sleepers
    }
}

private class TestCancellationHandle : FfiCancellationHandle(NoHandle) {
    private val signal = CompletableDeferred<Unit>()

    override fun cancel() {
        signal.complete(Unit)
    }

    override fun isCancelled(): Boolean = signal.isCompleted

    override suspend fun cancelled() {
        signal.await()
    }
}

private class LocalHttpServer(
    responses: List<String?>,
    private val drip: Boolean = false,
    private val gate: Boolean = false,
) : AutoCloseable {
    private val server = ServerSocket(0, 1, InetAddress.getByName("127.0.0.1"))
    val url: String = "http://127.0.0.1:${server.localPort}/start"
    val received = CountDownLatch(1)
    val disconnected = CountDownLatch(1)
    
    /**
     * In gate mode, signals when the server has written the headers and first body chunk.
     * The test uses this to synchronize before canceling, ensuring the worker has entered
     * the body read loop.
     */
    val responseSent = CountDownLatch(1)
    
    /**
     * In gate mode, controls when the server sends more body bytes. The test holds this
     * latch closed to keep the worker's read blocked, then releases it to let the read proceed.
     */
    private val bodyGate = CountDownLatch(1)
    
    private val worker =
        Thread {
            try {
                for (response in responses) {
                    server.accept().use { socket ->
                        val reader =
                            BufferedReader(
                                socket.getInputStream().reader(StandardCharsets.ISO_8859_1),
                            )
                        while (reader.readLine()?.isNotEmpty() == true) {
                        }
                        received.countDown()
                        if (response == null) {
                            waitForClientDeparture(socket)
                        } else {
                            socket.getOutputStream().use { output ->
                                output.write(response.toByteArray(StandardCharsets.ISO_8859_1))
                                output.flush()
                                
                                if (gate) {
                                    // Signal that the initial response (headers + first chunk) has been sent.
                                    responseSent.countDown()
                                    // Wait for the test to release the gate before sending more bytes.
                                    // This keeps the worker's read blocked while the gate is held.
                                    try {
                                        bodyGate.await()
                                    } catch (_: InterruptedException) {
                                    }
                                }
                                
                                if (drip) {
                                    // One byte every 200 ms keeps the connection
                                    // and read timeouts from firing on their own;
                                    // only the overall deadline ends the request.
                                    while (true) {
                                        try {
                                            output.write('0'.code)
                                            output.flush()
                                        } catch (_: IOException) {
                                            break
                                        }
                                        Thread.sleep(200)
                                    }
                                }
                            }
                            waitForClientDeparture(socket)
                        }
                        disconnected.countDown()
                    }
                }
            } catch (_: IOException) {
            }
        }.apply {
            isDaemon = true
            start()
        }

    /**
     * Waits for the client to go away. A clean close is an EOF; a client that
     * aborts with unread data pending in its receive buffer sends a reset,
     * which surfaces as an exception and also counts as departure.
     */
    private fun waitForClientDeparture(socket: java.net.Socket) {
        try {
            while (socket.getInputStream().read() != -1) {
            }
        } catch (_: IOException) {
        }
    }

    override fun close() {
        server.close()
        worker.join(1_000)
    }
}
