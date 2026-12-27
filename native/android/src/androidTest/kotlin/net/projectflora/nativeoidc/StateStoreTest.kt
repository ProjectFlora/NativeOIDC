package net.projectflora.nativeoidc

import androidx.test.ext.junit.runners.AndroidJUnit4
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import uniffi.native_oidc.FfiAuthenticationState
import uniffi.native_oidc.FfiCancellationHandle
import uniffi.native_oidc.FfiHttpRequest
import uniffi.native_oidc.FfiHttpResponse
import uniffi.native_oidc.FfiServiceConfiguration
import uniffi.native_oidc.FfiStoreException
import uniffi.native_oidc.FfiStoredSession
import uniffi.native_oidc.FfiStoredSessionException
import uniffi.native_oidc.NativeAuthenticationStateStore
import uniffi.native_oidc.NativeHttpTransport
import uniffi.native_oidc.restoreStoredSession
import java.nio.charset.StandardCharsets

/**
 * Android-side coverage of the host-supplied authentication state store
 * across the FFI boundary (#490): the lifecycle (save, restore, refresh,
 * re-save, local sign-out), every store error variant, an unexpected host
 * exception becoming a store error without leaking the value, and the
 * sign-out ordering for an in-flight save.
 *
 * The host stores below implement the generated `NativeAuthenticationStateStore`
 * interface with `suspend` functions, the way a Kotlin host does, so these
 * tests also verify the generated API is usable with coroutines without
 * adapter code. They run on the emulator in `androidTest` because the Rust
 * library is only packaged as a native `jniLibs` entry, as in
 * `UniFfiOperationCoverageTest`. The transport is scripted, so there is no
 * network activity.
 */
@RunWith(AndroidJUnit4::class)
class StateStoreTest {
    private val stateJson =
        """{"token_response":{"access_token":"access-0","token_type":"Bearer","refresh_token":"refresh-0"}}"""

    private val rotatedTokenJson =
        """{"access_token":"access-1","token_type":"Bearer","refresh_token":"refresh-1","expires_in":60}"""

    private fun configuration() = FfiServiceConfiguration(IDP_AUTHORIZE, IDP_TOKEN)

    private fun state() = FfiAuthenticationState.fromJson(stateJson)

    // MARK: - Lifecycle

    @Test
    fun testSaveRestoreAndMissingEntry() =
        runBlocking {
            val store = InMemoryHostStore()

            // A missing entry is a normal result, not an error.
            assertNull(store.load("account"))
            assertNull(restoreStoredSession(store, "account"))

            val state = state()
            val session = FfiStoredSession.create(store, "account", state)
            try {
                assertTrue(session.hasUnsavedChanges())
                session.save()
                assertFalse(session.hasUnsavedChanges())
                assertNotNull(store.load("account"))

                // The state saved after an authorization restores through the store.
                val restored = restoreStoredSession(store, "account")
                assertNotNull(restored)
                val tokens = restored!!.tokenResponse()
                assertEquals("access-0", tokens.accessToken)
                assertEquals("refresh-0", tokens.refreshToken)
                restored!!.close()
            } finally {
                session.close()
                state.close()
            }
        }

    @Test
    fun testSignOutDeletesTheEntry() =
        runBlocking {
            val store = InMemoryHostStore()
            val state = state()
            val session = FfiStoredSession.create(store, "account", state)
            try {
                session.save()
                session.signOut()

                assertNull(store.load("account"))
                assertNull(restoreStoredSession(store, "account"))
                try {
                    session.tokenResponse()
                    throw AssertionError("expected SignedOut after sign-out")
                } catch (error: FfiStoredSessionException.SignedOut) {
                    // expected
                }
            } finally {
                session.close()
                state.close()
            }
        }

    @Test
    fun testRefreshSavesTheRotatedState() =
        runBlocking {
            val store = InMemoryHostStore()
            val state = state()
            val session = FfiStoredSession.create(store, "account", state)
            val cancellation = FfiCancellationHandle()
            try {
                session.save()
                session.refresh(
                    configuration(),
                    "c1",
                    emptyList(),
                    RotatingTransport(rotatedTokenJson),
                    cancellation,
                )

                // The refresh re-saved the rotated state, and a re-save stores
                // without refreshing again.
                assertFalse(session.hasUnsavedChanges())
                val restored = restoreStoredSession(store, "account")
                val tokens = restored!!.tokenResponse()
                assertEquals("access-1", tokens.accessToken)
                assertEquals("refresh-1", tokens.refreshToken)
                restored!!.close()

                session.save()
                assertFalse(session.hasUnsavedChanges())
            } finally {
                cancellation.close()
                session.close()
                state.close()
            }
        }

    // MARK: - Errors

    @Test
    fun testEachStoreErrorReachesTheCaller() =
        runBlocking {
            val errors =
                listOf(
                    FfiStoreException.Unavailable() to "Unavailable",
                    FfiStoreException.AccessDenied() to "AccessDenied",
                    FfiStoreException.ValueTooLarge() to "ValueTooLarge",
                    FfiStoreException.Other() to "Other",
                )
            for ((injected, expected) in errors) {
                val store = InMemoryHostStore()
                val state = state()
                val session = FfiStoredSession.create(store, "account", state)
                val cancellation = FfiCancellationHandle()
                try {
                    store.failWith(injected)

                    // restore: the load fails.
                    try {
                        restoreStoredSession(store, "account")
                        throw AssertionError("expected restore to fail")
                    } catch (error: FfiStoredSessionException.Store) {
                        assertEquals(expected, error.error.discriminator())
                    }

                    // save: the write fails.
                    try {
                        session.save()
                        throw AssertionError("expected save to fail")
                    } catch (error: FfiStoredSessionException.Store) {
                        assertEquals(expected, error.error.discriminator())
                    }

                    // refresh: the HTTP call succeeds, so the failure is the
                    // save. The session holds the new tokens and save can retry.
                    try {
                        session.refresh(
                            configuration(),
                            "c1",
                            emptyList(),
                            RotatingTransport(rotatedTokenJson),
                            cancellation,
                        )
                        throw AssertionError("expected refresh to fail on the save")
                    } catch (error: FfiStoredSessionException.RefreshedButNotSaved) {
                        assertEquals(expected, error.error.discriminator())
                    }
                    assertEquals("access-1", session.tokenResponse().accessToken)

                    // sign-out: the delete fails.
                    try {
                        session.signOut()
                        throw AssertionError("expected sign-out to fail on the delete")
                    } catch (error: FfiStoredSessionException.Store) {
                        assertEquals(expected, error.error.discriminator())
                    }

                    // With the failure cleared, the retry succeeds and deletes.
                    store.failWith(null)
                    session.signOut()
                    assertNull(store.load("account"))
                } finally {
                    cancellation.close()
                    session.close()
                    state.close()
                }
            }
        }

    @Test
    fun testUnexpectedHostExceptionBecomesOtherWithoutLeakingTheValue() =
        runBlocking {
            // A host store that throws anything else — a diagnostic error, or
            // a CancellationException from cooperative cancellation — must
            // surface as Store(Other) without its message, without crashing,
            // and without the stored value appearing in any error text.
            val secret = "secret-refresh-token"
            val hostErrors =
                listOf(
                    IllegalStateException("the stored value is $secret"),
                    java.util.concurrent.CancellationException(),
                )
            for (hostError in hostErrors) {
                val store = ThrowingHostStore(hostError)
                val state = state()
                val session = FfiStoredSession.create(store, "account", state)
                try {
                    try {
                        session.save()
                        throw AssertionError("expected the host exception to surface")
                    } catch (error: FfiStoredSessionException.Store) {
                        assertEquals("Other", error.error.discriminator())
                        val texts =
                            listOfNotNull(
                                error.message,
                                error.localizedMessage,
                                error.toString(),
                                error.stackTraceToString(),
                            )
                        for (text in texts) {
                            assertFalse(
                                "the error text leaks the host message: $text",
                                text.contains(secret),
                            )
                        }
                    }
                } finally {
                    session.close()
                    state.close()
                }
            }
        }

    // MARK: - Ordering and cancellation

    @Test
    fun testSignOutWaitsForInFlightSaveThenDeletes() =
        runBlocking {
            // The save is inside the host store when the sign-out starts, so
            // the session must wait for it and delete afterwards: the store
            // ends empty, and a save that finished during the sign-out cannot
            // write the state back.
            val store = GatedSaveStore()
            val state = state()
            val session = FfiStoredSession.create(store, "account", state)
            try {
                val saveResult = async { runCatching { session.save() } }
                withTimeout(TIMEOUT_MS) { store.entered.await() }

                val signOutResult = async { runCatching { session.signOut() } }
                // Let the sign-out reach the point where it waits for the save.
                delay(300)
                store.release.complete(Unit)

                // The save either completed before the sign-out dropped the
                // state, in which case it succeeded, or it observed the
                // sign-out, in which case it fails with SignedOut after
                // writing. Both are correct; what must hold is that the delete
                // comes last.
                val save = withTimeout(TIMEOUT_MS) { saveResult.await() }
                save.exceptionOrNull()?.let { error ->
                    assertTrue(
                        "unexpected save error: $error",
                        error is FfiStoredSessionException.SignedOut,
                    )
                }
                val signOut = withTimeout(TIMEOUT_MS) { signOutResult.await() }
                assertTrue(
                    "sign-out failed: ${signOut.exceptionOrNull()}",
                    signOut.isSuccess,
                )

                // The deleted entry must not come back.
                assertNull(store.load("account"))
                try {
                    session.tokenResponse()
                    throw AssertionError("expected SignedOut after sign-out")
                } catch (error: FfiStoredSessionException.SignedOut) {
                    // expected
                }
            } finally {
                session.close()
                state.close()
            }
        }

    @Test
    fun testCancellationWhileTheStoreCallbackIsSuspended() =
        runBlocking {
            // The generated Kotlin bridge suspends on a cancellable
            // continuation: cancelling the calling coroutine fails the call
            // instead of stranding it, and dropping the Rust future cancels
            // the store callback's coroutine, so the abandoned save never
            // reaches the store. What must hold is that the cancellation
            // leaves nothing behind: the call completes, no entry is written
            // even once the callback is released, and the session stays
            // usable for a retry.
            val store = GatedSaveStore()
            val state = state()
            val session = FfiStoredSession.create(store, "account", state)
            try {
                var outcome: Result<Unit>? = null
                val save =
                    launch {
                        outcome = runCatching { session.save() }
                    }
                withTimeout(TIMEOUT_MS) { store.entered.await() }

                // Cancel the calling coroutine while the store callback is
                // suspended, and wait for the call to finish before releasing
                // the callback: the cancellation must not strand it.
                save.cancel()
                withTimeout(TIMEOUT_MS) { save.join() }

                // The abandoned save did not complete. Which error surfaces is
                // the bridge's cancellation detail, so only the failure is
                // asserted, not its type.
                assertTrue(
                    "the abandoned save unexpectedly completed: $outcome",
                    outcome?.isFailure == true,
                )

                // Release the callback and let any survivor finish. The
                // cancelled callback stays cancelled, so the abandoned save
                // cannot publish a late write.
                store.release.complete(Unit)
                delay(300)
                assertNull(store.load("account"))

                // The session knows the save did not complete, and a retry
                // stores the state.
                assertTrue(session.hasUnsavedChanges())
                session.save()
                assertFalse(session.hasUnsavedChanges())
                assertNotNull(store.load("account"))
            } finally {
                store.release.complete(Unit)
                session.close()
                state.close()
            }
        }

    private companion object {
        const val IDP_AUTHORIZE = "https://idp.example/authorize"
        const val IDP_TOKEN = "https://idp.example/token"
        const val TIMEOUT_MS = 10_000L
    }
}

/**
 * A host store that keeps its entries in memory and can be made to fail every
 * call with one of the contract's errors.
 */
private class InMemoryHostStore : NativeAuthenticationStateStore {
    private val lock = Any()
    private val entries = mutableMapOf<String, String>()
    private var injectedError: FfiStoreException? = null

    fun failWith(error: FfiStoreException?) {
        synchronized(lock) { injectedError = error }
    }

    private fun check() {
        val error = synchronized(lock) { injectedError }
        if (error != null) throw error
    }

    override suspend fun load(key: String): String? {
        check()
        return synchronized(lock) { entries[key] }
    }

    override suspend fun save(key: String, serializedState: String) {
        check()
        synchronized(lock) { entries[key] = serializedState }
    }

    override suspend fun delete(key: String) {
        check()
        synchronized(lock) { entries.remove(key) }
    }
}

/**
 * A host store whose every call throws the one exception it was created with.
 */
private class ThrowingHostStore(private val error: Throwable) : NativeAuthenticationStateStore {
    override suspend fun load(key: String): String? = throw error

    override suspend fun save(key: String, serializedState: String) {
        throw error
    }

    override suspend fun delete(key: String) {
        throw error
    }
}

/**
 * A host store whose `save` suspends until the test releases it, so a test can
 * order a sign-out against a save that is already in the store.
 */
private class GatedSaveStore : NativeAuthenticationStateStore {
    /** Completed when a save waits inside the store for the release. */
    val entered = CompletableDeferred<Unit>()

    /** Completed by the test to let the in-flight save finish. */
    val release = CompletableDeferred<Unit>()

    private val lock = Any()
    private val entries = mutableMapOf<String, String>()

    override suspend fun load(key: String): String? = synchronized(lock) { entries[key] }

    override suspend fun save(key: String, serializedState: String) {
        entered.complete(Unit)
        release.await()
        synchronized(lock) { entries[key] = serializedState }
    }

    override suspend fun delete(key: String) {
        synchronized(lock) { entries.remove(key) }
    }
}

/**
 * Returns a rotated token response for every request, like the Rust FFI tests'
 * transport.
 */
private class RotatingTransport(private val body: String) : NativeHttpTransport {
    override suspend fun execute(
        request: FfiHttpRequest,
        cancellation: FfiCancellationHandle,
    ): FfiHttpResponse =
        FfiHttpResponse(
            status = 200.toUShort(),
            headers = emptyList(),
            body = body.toByteArray(StandardCharsets.UTF_8),
        )
}

/**
 * A stable name for a `FfiStoreException` variant, so a test can compare the
 * error that crossed the FFI with the one it injected. The variants are
 * distinct classes lifted into new instances, so identity equality does not
 * hold.
 */
private fun FfiStoreException.discriminator(): String =
    when (this) {
        is FfiStoreException.Unavailable -> "Unavailable"
        is FfiStoreException.AccessDenied -> "AccessDenied"
        is FfiStoreException.ValueTooLarge -> "ValueTooLarge"
        is FfiStoreException.Other -> "Other"
    }