package net.projectflora.nativeoidc

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import uniffi.native_oidc.FfiCancellationHandle
import uniffi.native_oidc.FfiException
import uniffi.native_oidc.NoHandle

/**
 * The cancel, attach, launch, and close orderings of one authorization
 * operation. `authorize()` cannot reach some of them deterministically (a
 * `cancel()` from another thread between the callback registration and the
 * main-thread launch), so they are driven here directly (Issue #471).
 */
class AuthorizationOperationTest {
    @Test
    fun launchRunsWhileTheOperationIsActive() {
        val operation = AuthorizationOperation(RecordingCancellationHandle())
        var launched = false

        assertTrue(operation.launchIfActive { launched = true })
        assertTrue(launched)
    }

    @Test
    fun cancelBeforeLaunchSkipsTheLaunchAndCancelsTheCoreHandle() {
        val handle = RecordingCancellationHandle()
        val operation = AuthorizationOperation(handle)

        operation.cancel()
        var launched = false

        assertFalse(operation.launchIfActive { launched = true })
        assertFalse(launched)
        assertTrue(handle.isCancelled())
    }

    @Test
    fun closeBeforeLaunchSkipsTheLaunch() {
        val operation = AuthorizationOperation(RecordingCancellationHandle())

        operation.close()
        var launched = false

        assertFalse(operation.launchIfActive { launched = true })
        assertFalse(launched)
    }

    @Test
    fun cancelAfterAttachCancelsTheCallbackWait() =
        runBlocking {
            val operation = AuthorizationOperation(RecordingCancellationHandle())
            val redirect = AndroidAuthorizationCallbackRegistry.register("com.example.app:/attach-then-cancel")
            try {
                operation.attach(redirect)
                operation.cancel()

                assertAwaitFailsWith<FfiException.Cancelled>(redirect)
            } finally {
                operation.close()
                AndroidAuthorizationCallbackRegistry.unregister(redirect)
            }
        }

    @Test
    fun attachAfterCancelCancelsTheCallbackWait() =
        runBlocking {
            val operation = AuthorizationOperation(RecordingCancellationHandle())
            val redirect = AndroidAuthorizationCallbackRegistry.register("com.example.app:/cancel-then-attach")
            try {
                operation.cancel()
                operation.attach(redirect)

                assertAwaitFailsWith<FfiException.Cancelled>(redirect)
            } finally {
                operation.close()
                AndroidAuthorizationCallbackRegistry.unregister(redirect)
            }
        }

    @Test
    fun attachAfterCloseReleasesTheCallbackWait() =
        runBlocking {
            val operation = AuthorizationOperation(RecordingCancellationHandle())
            operation.close()
            val redirect = AndroidAuthorizationCallbackRegistry.register("com.example.app:/close-then-attach")
            try {
                operation.attach(redirect)

                assertAwaitFailsWith<kotlinx.coroutines.CancellationException>(redirect)
            } finally {
                AndroidAuthorizationCallbackRegistry.unregister(redirect)
            }
        }

    @Test
    fun closeUnregistersTheCallbackRouteSoTheNextOperationCanRegister() {
        val operation = AuthorizationOperation(RecordingCancellationHandle())
        val uri = "com.example.app:/close-releases-route"
        operation.attach(AndroidAuthorizationCallbackRegistry.register(uri))

        operation.close()

        val next = AndroidAuthorizationCallbackRegistry.register(uri)
        AndroidAuthorizationCallbackRegistry.unregister(next)
    }

    @Test
    fun cancelAfterCloseLeavesTheCoreHandleAlone() {
        val handle = RecordingCancellationHandle()
        val operation = AuthorizationOperation(handle)

        operation.close()
        operation.close()
        operation.cancel()

        assertFalse(handle.isCancelled())
        assertEquals(0, handle.cancelCount)
    }

    // FfiException's toString() and message call the Rust core's exported
    // Display, and JVM unit tests run without the native library, so the
    // failure message names the class only. The operation must complete the
    // wait synchronously; checking that before awaiting makes a missed
    // completion fail here instead of suspending runBlocking forever.
    private suspend inline fun <reified T : Throwable> assertAwaitFailsWith(redirect: PendingRedirect) {
        assertTrue("Expected the callback wait to complete immediately", redirect.isCompleted)
        try {
            val value = redirect.await()
            fail("Expected ${T::class.java.simpleName}, got the callback $value")
        } catch (error: Throwable) {
            assertTrue("Expected ${T::class.java.simpleName}, got ${error.javaClass.name}", error is T)
        }
    }
}

private class RecordingCancellationHandle : FfiCancellationHandle(NoHandle) {
    private val signal = CompletableDeferred<Unit>()

    @Volatile
    var cancelCount = 0
        private set

    override fun cancel() {
        cancelCount += 1
        signal.complete(Unit)
    }

    override fun isCancelled(): Boolean = signal.isCompleted

    override suspend fun cancelled() {
        signal.await()
    }
}
