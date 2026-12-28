package net.projectflora.nativeoidc

import androidx.test.ext.junit.runners.AndroidJUnit4
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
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
 * exception becoming a store error without leaking the value, the sign-out
 * ordering for an in-flight save, and the sign-out ordering while an
 * abandoned save's callback is still gated.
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
            // Cancelling the calling coroutine fails the abandoned save
            // instead of stranding it. Whether the store callback then
            // writes the state is the bridge's cancellation detail, and the
            // store contract allows an abandoned save to finish: the test
            // does not assert that the entry is absent. What must hold is
            // that the callback settles observably, the session stays usable
            // for a retry, and a delete started after the abandoned save
            // stays effective: the per-key serializing store applies it after
            // any late write, so the entry ends up gone either way.
            val store = SerializingGatedSaveStore()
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

                // Release the callback and wait for its settlement — an
                // explicit signal rather than a fixed delay. The write either
                // lands or the callback is cancelled, and both settle the
                // same way.
                store.release.complete(Unit)
                withTimeout(TIMEOUT_MS) { store.settled.await() }

                // The session knows the save did not complete, and a retry
                // stores the state.
                assertTrue(session.hasUnsavedChanges())
                session.save()
                assertFalse(session.hasUnsavedChanges())
                assertNotNull(store.load("account"))

                // The delete started after the abandoned save stays
                // effective: whatever the abandoned save wrote, the entry
                // ends up gone.
                session.signOut()
                assertNull(store.load("account"))
            } finally {
                store.release.complete(Unit)
                session.close()
                state.close()
            }
        }

    @Test
    fun testSignOutWhileAnAbandonedSaveIsGatedStaysEffective() =
        runBlocking {
            // A sign-out that begins while the save's callback is still gated
            // must stay effective: the session waits for the save's operation,
            // and the per-key serializing store applies the delete after the
            // save's operation settles, so the entry ends up absent. The test
            // observes the sign-out reach the signed-out state while the gate
            // is still held — the callback can still write — then abandons the
            // save by cancelling its caller, and checks the store's event
            // order, so a scheduling slip that runs the sign-out only after
            // the release cannot pass: the mutex alone enforcing the final
            // absence no longer satisfies it. It also observes the delete
            // callback's entry before the store's lock can block it, and
            // checks it has not entered while the save is held: the mutex
            // orders the delete after the save by itself, so an early dispatch
            // by the session is only observable through that entry signal.
            // The point-in-time check cannot cover the whole window up to the
            // release, so the store also records any delete entry while the
            // save is held, and the test asserts it after both calls settle.
            val store = SerializingGatedSaveStore()
            val state = state()
            val session = FfiStoredSession.create(store, "account", state)
            try {
                var outcome: Result<Unit>? = null
                val save =
                    launch {
                        outcome = runCatching { session.save() }
                    }
                withTimeout(TIMEOUT_MS) { store.entered.await() }

                // Begin the sign-out while the save's callback is still gated:
                // it waits for the save's operation instead of racing it.
                var signOut: Result<Unit>? = null
                val signOutJob =
                    launch {
                        signOut = runCatching { session.signOut() }
                    }

                // The sign-out drops the session state at once and then waits
                // for the save. Observe that it reaches the signed-out state
                // while the gate is still held, with a bounded wait: only the
                // sign-out clears the state, so observing it proves the
                // sign-out ran while the gated callback could still write.
                withTimeout(TIMEOUT_MS) {
                    while (true) {
                        try {
                            session.tokenResponse()
                        } catch (error: FfiStoredSessionException.SignedOut) {
                            break
                        }
                        delay(10)
                    }
                }
                assertFalse(
                    "the save settled before the sign-out reached the signed-out state",
                    store.settled.isCompleted,
                )
                // The session holds the delete until the save's operation
                // settles: observing the delete callback's entry here — before
                // the store's lock can block it — proves the delete was not
                // dispatched while the save was still held, which the mutex
                // alone would hide.
                assertFalse(
                    "the store ran the delete while the save was still held",
                    store.deleteEntered.isCompleted,
                )

                // Abandon the save now: cancelling the calling coroutine fails
                // the save, and the bridge settles the gated callback instead
                // of stranding it — by cancelling it, so the callback can no
                // longer write, or by letting it finish, which the release
                // below covers. The callback must settle observably either way.
                save.cancel()
                withTimeout(TIMEOUT_MS) { save.join() }
                assertTrue(
                    "the abandoned save unexpectedly completed: $outcome",
                    outcome?.isFailure == true,
                )

                // Release the gate and wait for the callback's settlement and
                // the sign-out, each with a deadline.
                store.release.complete(Unit)
                withTimeout(TIMEOUT_MS) { store.settled.await() }
                withTimeout(TIMEOUT_MS) { signOutJob.join() }
                assertTrue(
                    "sign-out failed: ${signOut?.exceptionOrNull()}",
                    signOut?.isSuccess == true,
                )

                // Both calls have settled. A delete that entered while the
                // save was held would have been delayed by the store's lock,
                // so the order and absence assertions below still pass with
                // an early dispatch; the violation recorded at the store's
                // entry catches it over the whole window, which the
                // point-in-time check above cannot.
                assertFalse(
                    "the delete entered the store while the save was still held",
                    store.deleteEnteredWhileSaveHeld,
                )

                // The store applied the delete after the save's operation
                // settled, and the entry ends up absent whether or not the
                // abandoned write landed.
                assertEquals(listOf("save", "delete"), store.recordedEvents)
                assertNull(store.load("account"))
            } finally {
                // Release the gate during cleanup, so a failed wait above
                // cannot strand the suspended callback.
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
 * A host store that keeps its entries in memory, serializes every call per key
 * (the store contract's ordering guarantee), and signals the save lifecycle
 * with explicit deferreds: [entered] when a save waits inside the store,
 * [release] to let it finish, [settled] once the save call has fully
 * returned — whether its write landed or the callback was cancelled, and
 * [deleteEntered] when a delete callback enters the store, before the
 * per-key lock can block it. A test can therefore wait for the callback's
 * settlement instead of guessing with a fixed delay. It also records the
 * order in which the calls settled or took effect ([events]), so a test can
 * verify the store applied them in start order instead of relying on the
 * final state alone. Because the per-key lock orders a delete after a held
 * save by itself, an early delete dispatch is only observable at the
 * store's entry: a delete that enters while the save is held sets
 * [deleteEnteredWhileSaveHeld], which a test asserts after both calls
 * settle.
 */
private class SerializingGatedSaveStore : NativeAuthenticationStateStore {
    /** Completed when a save waits inside the store for the release. */
    val entered = CompletableDeferred<Unit>()

    /** Completed by the test to let the in-flight save finish. */
    val release = CompletableDeferred<Unit>()

    /** Completed once the suspended save has fully settled, either way. */
    val settled = CompletableDeferred<Unit>()

    /** Completed when a delete callback enters the store, before it can block
     * on the per-key lock. The lock would order the delete after the save's
     * operation even if the session dispatched it too early, hiding that from
     * the test; the entry signal makes the early dispatch observable.
     */
    val deleteEntered = CompletableDeferred<Unit>()

    // Set when a delete enters the store while a save is still held: the save
    // has entered and not settled. The per-key lock delays such a delete
    // until the save settles, so the recorded order and the final absence
    // still look correct; the flag is the only record of the early entry.
    private var deleteEnteredWhileSaveHeldFlag = false

    /**
     * True once a delete entered the store while a save was still held
     * (entered but not settled). The per-key lock orders such a delete after
     * the save by itself, so the recorded order and the final absence still
     * look correct; asserting this flag after both calls settle is the only
     * way an early dispatch becomes observable over the whole window up to
     * the release, not just at one point in time.
     */
    val deleteEnteredWhileSaveHeld: Boolean
        get() = synchronized(guard) { deleteEnteredWhileSaveHeldFlag }

    private val guard = Any()
    private val locks = mutableMapOf<String, Mutex>()
    private val entries = mutableMapOf<String, String>()

    // The order in which the calls settled or took effect, recorded under the
    // same lock that guards the maps. A save records when its operation has
    // settled — the write landed, or the callback was cancelled while
    // suspended — and a delete records once it has removed the entry.
    private val events = mutableListOf<String>()

    /** The recorded store events, in order. */
    val recordedEvents: List<String>
        get() = synchronized(guard) { events.toList() }

    private fun record(event: String) {
        synchronized(guard) { events.add(event) }
    }

    private fun lockFor(key: String): Mutex =
        synchronized(guard) { locks.getOrPut(key) { Mutex() } }

    override suspend fun load(key: String): String? =
        lockFor(key).withLock { entries[key] }

    override suspend fun save(key: String, serializedState: String) {
        lockFor(key).withLock {
            entered.complete(Unit)
            try {
                release.await()
                entries[key] = serializedState
            } finally {
                // Settles on both outcomes: the write landed, or the callback
                // was cancelled while suspended.
                settled.complete(Unit)
                record("save")
            }
        }
    }

    override suspend fun delete(key: String) {
        // Observe the entry before the per-key lock can block it: a session
        // that dispatched the delete while a save was still held becomes
        // observable here, where the lock alone would hide it. Record a
        // violation for a delete that enters while the save is held (entered
        // but not settled): the lock delays the delete until the save
        // settles, so the order and absence assertions alone cannot see it.
        if (entered.isCompleted && !settled.isCompleted) {
            synchronized(guard) { deleteEnteredWhileSaveHeldFlag = true }
        }
        deleteEntered.complete(Unit)
        lockFor(key).withLock {
            entries.remove(key)
            record("delete")
        }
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