package net.projectflora.nativeoidc

import android.net.Uri
import android.os.Build
import android.os.SystemClock
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.By
import androidx.test.uiautomator.BySelector
import androidx.test.uiautomator.StaleObjectException
import androidx.test.uiautomator.UiDevice
import androidx.test.uiautomator.Until
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.selects.select
import kotlinx.coroutines.withTimeoutOrNull
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import uniffi.native_oidc.FfiAuthorizationOptions
import uniffi.native_oidc.FfiServiceConfiguration
import java.io.BufferedInputStream
import java.io.BufferedOutputStream
import java.io.ByteArrayOutputStream
import java.io.Closeable
import java.net.HttpURLConnection
import java.net.InetAddress
import java.net.ServerSocket
import java.net.SocketTimeoutException
import java.net.URL
import java.net.URLDecoder
import java.nio.charset.StandardCharsets
import java.security.MessageDigest
import java.util.Base64
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicReference

@RunWith(AndroidJUnit4::class)
class AndroidExternalBrowserAuthorizationTest {
    @Test
    fun customTabAuthorizationReturnsThroughCallbackAndExchangesCode() = runBlocking {
        MockAuthorizationServer().use { server ->
            val device = UiDevice.getInstance(InstrumentationRegistry.getInstrumentation())
            prepareChrome(device)

            val healthConnection =
                URL("${server.baseUrl}/health").openConnection() as HttpURLConnection
            try {
                assertEquals(200, healthConnection.responseCode)
            } finally {
                healthConnection.disconnect()
            }

            val scenario = ActivityScenario.launch(AndroidAuthorizationFlowTestActivity::class.java)
            try {
                val result = CompletableDeferred<Result<uniffi.native_oidc.FfiAuthenticationState>>()
                val redirectUri = "com.example.app:/oauth/callback"
                scenario.onActivity { activity ->
                    activity.authorize(
                        configuration =
                            FfiServiceConfiguration(
                                "${server.baseUrl}/authorize",
                                "${server.baseUrl}/token",
                            ),
                        options =
                            FfiAuthorizationOptions(
                                "mock-client",
                                redirectUri,
                                listOf("profile"),
                                emptyList(),
                                emptyList(),
                            ),
                        redirects = AndroidRedirectConfiguration(null, redirectUri),
                        transport = UrlConnectionNativeHttpTransport(),
                    ) { result.complete(it) }
                }

                val authorizationParameters =
                    withTimeoutOrNull(30_000) {
                        select<Map<String, String>> {
                            server.authorizationRequest.onAwait { it }
                            result.onAwait {
                                it.getOrThrow()
                                throw AssertionError("Authorization completed without opening the mock provider")
                            }
                        }
                    } ?: throw uiFailure(device, "External browser did not open the mock provider")
                assertEquals("code", authorizationParameters["response_type"])
                assertEquals("mock-client", authorizationParameters["client_id"])
                assertEquals(redirectUri, authorizationParameters["redirect_uri"])
                assertEquals("S256", authorizationParameters["code_challenge_method"])

                if (!clickWhenAvailable(device, By.text("Authorize"), 20_000)) {
                    throw uiFailure(device, "Mock provider page did not load in the external browser")
                }
                // On the API 35 image, Chrome can drop a tap that lands right after the
                // page appears. The page retitles itself when its handler runs, so tap
                // again only while that marker, the token request and the result are absent.
                val redirectStarted = {
                    device.hasObject(By.text(REDIRECTING_TITLE)) ||
                        server.tokenRequest.isCompleted ||
                        result.isCompleted
                }
                if (!retapUntil(device, By.text("Authorize"), redirectStarted, 20_000)) {
                    throw uiFailure(device, "Authorize tap did not reach the mock provider page")
                }
                confirmExternalAppLaunch(device)

                val tokenParameters =
                    withTimeoutOrNull(30_000) {
                        select<Map<String, String>> {
                            server.tokenRequest.onAwait { it }
                            result.onAwait {
                                it.getOrThrow()
                                throw AssertionError("Authorization completed before token exchange")
                            }
                        }
                    } ?: throw uiFailure(device, "Browser callback did not reach the token endpoint")
                assertEquals("authorization_code", tokenParameters["grant_type"])
                assertEquals("mock-code", tokenParameters["code"])
                assertEquals(redirectUri, tokenParameters["redirect_uri"])
                val codeVerifier = tokenParameters["code_verifier"].orEmpty()
                assertTrue(codeVerifier.length in 43..128)
                val expectedChallenge =
                    Base64.getUrlEncoder()
                        .withoutPadding()
                        .encodeToString(
                            MessageDigest.getInstance("SHA-256")
                                .digest(codeVerifier.toByteArray(StandardCharsets.UTF_8)),
                        )
                assertEquals(authorizationParameters["code_challenge"], expectedChallenge)

                val authenticationState =
                    withTimeoutOrNull(30_000) { result.await().getOrThrow() }
                        ?: throw AssertionError("Token exchange did not complete")
                assertEquals("mock-access-token", authenticationState.tokenResponse().accessToken)
                server.throwIfFailed()
            } finally {
                scenario.close()
            }
        }
    }

    private fun prepareChrome(device: UiDevice) {
        // Android 13+ asks for Chrome's notification permission in a system dialog
        // that covers the page. Grant it up front so the dialog never appears.
        // Android 13+ asks for Chrome's notification permission in a system dialog
        // that covers the page. Grant it up front so the dialog never appears.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            device.executeShellCommand("pm grant com.android.chrome android.permission.POST_NOTIFICATIONS")
        }
        // The Pixel Launcher can ANR under the boot and first-launch load, and its
        // "isn't responding" dialog hides every other window from UI Automator
        // until it is dismissed (#500). Suppress error dialogs up front; the
        // dismissal in the wait below covers images that ignore the setting
        // (older than API 30) and dialogs shown before it takes effect.
        device.executeShellCommand("settings put global hide_error_dialogs 1")
        // Stop and disable the Play Store to prevent it from appearing on first boot and
        // covering the Chrome Custom Tab during the authorization flow (#215).
        device.executeShellCommand("am force-stop com.android.vending")
        device.executeShellCommand("pm disable-user com.android.vending")
        device.executeShellCommand("am start -a android.intent.action.VIEW -d about:blank -p com.android.chrome")
        // Poll instead of one wait(): while an error dialog is on screen, Chrome's
        // window stays hidden from UI Automator (#500), so dismiss the dialog's
        // "Wait" button while waiting for Chrome to appear. The timeout stays at
        // 20s: the dialog remains until dismissed, so raising it cannot help.
        val chromeDeadline = SystemClock.uptimeMillis() + 20_000
        var chromeOpen = false
        while (SystemClock.uptimeMillis() < chromeDeadline && !chromeOpen) {
            dismissErrorDialog(device)
            chromeOpen = device.hasObject(By.pkg("com.android.chrome"))
            if (!chromeOpen) {
                Thread.sleep(250)
            }
        }
        if (!chromeOpen) {
            throw uiFailure(device, "Chrome did not open before the authorization flow")
        }

        // Chrome spells its first-run buttons differently across versions: all caps
        // ("ACCEPT & CONTINUE") on 2019-era system images such as API 28, title case on
        // newer ones. uiautomator text matching is case sensitive, so match both cases.
        val setupDeadline = System.currentTimeMillis() + 15_000
        val setupLabels = listOf("Accept & continue", "No thanks", "Use without an account")
        while (System.currentTimeMillis() < setupDeadline) {
            dismissErrorDialog(device)
            setupLabels.any { label -> clickIfPresent(device, labelMatches(label)) }
            Thread.sleep(500)
        }
        if (!device.wait(Until.gone(By.res("com.android.chrome:id/fre_pager")), 10_000)) {
            throw uiFailure(device, "Chrome first-run wizard was still showing when the authorization flow started")
        }
        device.pressBack()
    }

    private fun confirmExternalAppLaunch(device: UiDevice) {
        val labels = listOf("Just once", "Open", "Continue")
        for (label in labels) {
            if (clickWhenAvailable(device, labelMatches(label), 2_000)) {
                return
            }
        }
    }

    private fun clickWhenAvailable(device: UiDevice, selector: BySelector, timeoutMillis: Long): Boolean {
        val deadline = SystemClock.uptimeMillis() + timeoutMillis
        do {
            if (clickIfPresent(device, selector)) return true
            Thread.sleep(100)
        } while (SystemClock.uptimeMillis() < deadline)
        return false
    }

    private fun retapUntil(
        device: UiDevice,
        selector: BySelector,
        done: () -> Boolean,
        timeoutMillis: Long,
    ): Boolean {
        val deadline = SystemClock.uptimeMillis() + timeoutMillis
        while (SystemClock.uptimeMillis() < deadline) {
            // Give each tap time to run the handler before tapping again.
            val settle = SystemClock.uptimeMillis() + 2_000
            while (SystemClock.uptimeMillis() < settle) {
                if (done()) return true
                Thread.sleep(100)
            }
            clickIfPresent(device, selector)
        }
        return done()
    }

    private fun clickIfPresent(device: UiDevice, selector: BySelector): Boolean =
        try {
            val button = device.findObject(selector)
            if (button == null) {
                false
            } else {
                button.click()
                true
            }
        } catch (_: StaleObjectException) {
            // Chrome can redraw between lookup and click. Reacquire the element
            // on the next bounded polling iteration; do not reuse the old node.
            false
        }

    // Clicks the "Wait" button of an app-error dialog ("<app> isn't responding"
    // or "… keeps stopping"), which hides every other window from UI Automator
    // until it is dismissed and stalled the Chrome wait in #500. "Wait" keeps
    // the app alive, unlike the dialog's "Close app" button. The id is the
    // framework resource the dialog's buttons carry on every API level seen so
    // far; a non-matching selector is a no-op through clickIfPresent.
    private fun dismissErrorDialog(device: UiDevice): Boolean =
        clickIfPresent(device, By.res("android:id/aerr_wait"))

    // Records what is on screen when the browser flow stalls, before the
    // scenario closes and the Custom Tab goes away.
    private fun uiFailure(device: UiDevice, message: String): AssertionError {
        val hierarchy = ByteArrayOutputStream()
        val dump =
            try {
                device.dumpWindowHierarchy(hierarchy)
                hierarchy.toString("UTF-8")
            } catch (error: Exception) {
                "unavailable: $error"
            }
        // Gradle prints only the first lines of a failure message, so keep the
        // on-screen summary on the first line and the full dump after it.
        val onScreen =
            Regex("""(?:text|content-desc|resource-id)="([^"]+)"""")
                .findAll(dump)
                .map { it.groupValues[1] }
                .joinToString(" | ")
        return AssertionError(
            "$message (API ${Build.VERSION.SDK_INT}, foreground package " +
                "${device.currentPackageName}; on screen: $onScreen)\nWindow hierarchy:\n$dump",
        )
    }

    private fun labelMatches(label: String): BySelector =
        By.text(Regex("(?i)^${Regex.escape(label)}$").toPattern())
}

// The mock provider page sets this title when its Authorize handler runs.
private const val REDIRECTING_TITLE = "Redirecting"

private class MockAuthorizationServer : Closeable {
    private val serverSocket =
        ServerSocket(0, 8, InetAddress.getByName("127.0.0.1"))
    private val stopped = AtomicBoolean(false)
    private val failure = AtomicReference<Throwable?>()
    private val connectionExecutor = Executors.newCachedThreadPool()
    private val serverThread =
        Thread({ serve() }, "mock-oauth-provider").apply {
            isDaemon = true
            start()
        }

    val baseUrl = "http://127.0.0.1:${serverSocket.localPort}"
    val authorizationRequest = CompletableDeferred<Map<String, String>>()
    val tokenRequest = CompletableDeferred<Map<String, String>>()

    override fun close() {
        stopped.set(true)
        serverSocket.close()
        connectionExecutor.shutdownNow()
        serverThread.join(1_000)
    }

    fun throwIfFailed() {
        failure.get()?.let { throw AssertionError("Mock OAuth server failed", it) }
    }

    private fun serve() {
        while (!stopped.get()) {
            try {
                val socket = serverSocket.accept()
                connectionExecutor.execute {
                    try {
                        socket.use { handle(it) }
                    } catch (_: SocketTimeoutException) {
                        // Browsers can open speculative connections before sending a request.
                    } catch (error: Exception) {
                        recordFailure(error)
                    }
                }
            } catch (error: Exception) {
                if (!stopped.get()) {
                    recordFailure(error)
                }
            }
        }
    }

    private fun recordFailure(error: Exception) {
        if (failure.compareAndSet(null, error)) {
            authorizationRequest.completeExceptionally(error)
            tokenRequest.completeExceptionally(error)
        }
    }

    private fun handle(socket: java.net.Socket) {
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
            "/authorize" -> {
                val parameters = parseForm(uri.encodedQuery.orEmpty())
                authorizationRequest.complete(parameters)
                val redirect = Uri.parse(parameters.getValue("redirect_uri"))
                    .buildUpon()
                    .appendQueryParameter("code", "mock-code")
                    .appendQueryParameter("state", parameters.getValue("state"))
                    .build()
                val html =
                    """<!doctype html><meta charset="utf-8"><title>Mock provider</title><button onclick="document.title='$REDIRECTING_TITLE';location.href='$redirect'">Authorize</button>"""
                respond(output, 200, "text/html; charset=utf-8", html.toByteArray())
            }
            "/token" -> {
                val parameters =
                    parseForm(String(body, StandardCharsets.UTF_8))
                tokenRequest.complete(parameters)
                val response =
                    """{"access_token":"mock-access-token","token_type":"Bearer","expires_in":3600,"refresh_token":"mock-refresh-token","scope":"profile"}"""
                respond(output, 200, "application/json", response.toByteArray())
            }
            else -> respond(output, 404, "text/plain", byteArrayOf())
        }
    }

    private fun respond(
        output: BufferedOutputStream,
        status: Int,
        contentType: String,
        body: ByteArray,
    ) {
        val reason = if (status == 200) "OK" else "Not Found"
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
}

private fun BufferedInputStream.readFully(target: ByteArray) {
    var offset = 0
    while (offset < target.size) {
        val count = read(target, offset, target.size - offset)
        if (count < 0) throw IllegalStateException("Request body ended early")
        offset += count
    }
}
