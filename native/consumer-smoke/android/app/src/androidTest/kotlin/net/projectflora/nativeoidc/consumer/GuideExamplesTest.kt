package net.projectflora.nativeoidc.consumer

import android.app.Activity
import android.content.ActivityNotFoundException
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import androidx.browser.customtabs.CustomTabsIntent
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.async
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.future.future
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withTimeoutOrNull
import net.projectflora.nativeoidc.AndroidAuthorizationAdapter
import net.projectflora.nativeoidc.AndroidAuthorizationAdapterException
import net.projectflora.nativeoidc.AndroidRedirectConfiguration
import net.projectflora.nativeoidc.UrlConnectionNativeHttpTransport
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import uniffi.native_oidc.FfiAuthenticationState
import uniffi.native_oidc.FfiAuthorizationOptions
import uniffi.native_oidc.FfiCancellationHandle
import uniffi.native_oidc.FfiEndSessionOptions
import uniffi.native_oidc.FfiEndSessionSession
import uniffi.native_oidc.FfiException
import uniffi.native_oidc.FfiHttpRequest
import uniffi.native_oidc.FfiHttpResponse
import uniffi.native_oidc.FfiParameter
import uniffi.native_oidc.FfiRegistrationOptions
import uniffi.native_oidc.FfiServiceConfiguration
import uniffi.native_oidc.FfiStoreException
import uniffi.native_oidc.FfiStoredSession
import uniffi.native_oidc.FfiStoredSessionException
import uniffi.native_oidc.NativeAuthenticationStateStore
import uniffi.native_oidc.NativeHttpTransport
import uniffi.native_oidc.beginAuthorization
import uniffi.native_oidc.beginEndSession
import uniffi.native_oidc.checkStateStoreConformance
import uniffi.native_oidc.registerPublicClient
import uniffi.native_oidc.restoreStoredSession
import uniffi.native_oidc.revoke
import java.io.File
import java.io.IOException
import java.nio.ByteBuffer
import java.nio.charset.StandardCharsets
import java.security.KeyStore
import java.security.MessageDigest
import java.util.UUID
import java.util.concurrent.CompletableFuture
import java.util.concurrent.CountDownLatch
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import kotlin.time.Duration.Companion.minutes

/**
 * Executes the examples in `docs/kotlin-guide.md` against the AAR this
 * fixture is built with: the published Maven Central artifact
 * (`-PnativeOidcVersion=<version>`) or a local release AAR
 * (`scripts/check-android-release-consumer.sh`).
 *
 * Provider traffic goes through a scripted in-process transport, so the
 * tests are deterministic and perform no network I/O. The browser part of
 * authorization (Custom Tab and callback activity) is covered by the
 * library module's emulator tests; here the same core calls the adapter
 * makes (`beginAuthorization`, `parseRedirect`, `exchangeCode`) run with a
 * scripted callback URI.
 */
@RunWith(AndroidJUnit4::class)
class GuideExamplesTest {
    private val context = InstrumentationRegistry.getInstrumentation().targetContext
    private lateinit var storage: EncryptedStateStore

    @Before
    fun setUp() {
        storage = EncryptedStateStore(File(context.noBackupFilesDir, "guide-test-state.bin"), KEY_ALIAS)
        storage.delete()
    }

    @After
    fun tearDown() {
        storage.delete()
        KeyStore.getInstance("AndroidKeyStore").apply { load(null) }.deleteEntry(KEY_ALIAS)
    }

    // Guide section 3: authorization, token access and expiry.
    @Test
    fun authorizationExchangeReturnsTokensAndExpiry() = runBlocking {
        val transport = ScriptedTransport(json(200, TOKEN_RESPONSE))
        val configuration = FfiServiceConfiguration(AUTHORIZE, TOKEN)
        val options =
            FfiAuthorizationOptions(
                clientId = CLIENT_ID,
                redirectUri = REDIRECT,
                scopes = listOf("profile"),
                additionalParameters = listOf(FfiParameter("prompt", "login")),
                additionalTokenParameters = emptyList(),
            )
        val session = beginAuthorization(configuration, options, transport)
        val authorizationUrl = Uri.parse(session.authorizationUrl())
        assertEquals("login", authorizationUrl.getQueryParameter("prompt"))
        assertEquals(CLIENT_ID, authorizationUrl.getQueryParameter("client_id"))
        val state = authorizationUrl.getQueryParameter("state")!!

        val response = session.parseRedirect("$REDIRECT?code=c&state=$state")
        val before = System.currentTimeMillis() / 1000
        val authState = session.exchangeCode(response, FfiCancellationHandle())

        val tokens = authState.tokenResponse()
        assertEquals("access-1", tokens.accessToken)
        assertEquals("Bearer", tokens.tokenType)
        assertEquals("refresh-1", tokens.refreshToken)
        val expiresAt = authState.expiresAt()
        assertNotNull(expiresAt)
        assertTrue(expiresAt!!.toLong() >= before + 3600)
        assertEquals(false, authState.isExpiredAt(before.toULong()))
        assertEquals(true, authState.isExpiredAt(expiresAt))

        // Guide section 3: the signed-in user. This OAuth-only exchange
        // returns no ID Token, so there are no claims.
        val claims = authState.idTokenClaims()
        val accountKey: Pair<String, String>? = claims?.let { it.iss to it.sub }
        assertNull(accountKey)

        val exchange = transport.requests.single()
        assertEquals("POST", exchange.method)
        assertEquals(TOKEN, exchange.url)
        assertTrue(String(exchange.body, StandardCharsets.UTF_8).contains("grant_type=authorization_code"))
    }

    // Guide section 7: additional parameters are validated before any request.
    @Test
    fun reservedAndDuplicateAdditionalParametersAreRejected() {
        val configuration = FfiServiceConfiguration(AUTHORIZE, TOKEN)
        val transport = ScriptedTransport()
        for (parameters in listOf(
            listOf(FfiParameter("state", "x")),
            listOf(FfiParameter("prompt", "login"), FfiParameter("prompt", "consent")),
        )) {
            try {
                beginAuthorization(
                    configuration,
                    FfiAuthorizationOptions(CLIENT_ID, REDIRECT, emptyList(), parameters, emptyList()),
                    transport,
                )
                fail("Expected FfiException.InvalidInput for $parameters")
            } catch (error: FfiException.InvalidInput) {
                // Expected.
            }
        }
        assertTrue(transport.requests.isEmpty())
    }

    // Guide section 4: Keystore-protected save, restore and local deletion.
    @Test
    fun keystoreProtectedStateRoundTrips() = runBlocking {
        val original = FfiAuthenticationState.fromJson(STATE_JSON)
        storage.save(original)

        val ciphertext = storage.file.readBytes()
        assertFalse(String(ciphertext, StandardCharsets.ISO_8859_1).contains("refresh-0"))

        val restored = storage.load()
        assertNotNull(restored)
        assertEquals(original.toJson(), restored!!.toJson())

        storage.delete()
        assertNull(storage.load())
    }

    // Guide section 4 (store contract): the Keystore example store passes the
    // library's conformance check.
    @Test
    fun keystoreStateStorePassesConformance() = runBlocking {
        val directory = File(context.noBackupFilesDir, "guide-store-conformance-${UUID.randomUUID()}")
        directory.mkdirs()
        val store = KeystoreStateStore(directory, "nativeoidc-guide-store-conformance")
        try {
            checkStateStoreConformance(store, "conformance-")
        } finally {
            directory.deleteRecursively()
            KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
                .deleteEntry("nativeoidc-guide-store-conformance")
        }
    }

    // Guide section 4 (store contract): the stored-session lifecycle runs
    // against the Keystore example store: save after authorization, restore,
    // refresh re-saves the rotated state, re-save, and local sign-out deletes
    // the entry.
    @Test
    fun keystoreStateStoreStoredSessionLifecycle() = runBlocking {
        val directory = File(context.noBackupFilesDir, "guide-store-lifecycle-${UUID.randomUUID()}")
        directory.mkdirs()
        val store = KeystoreStateStore(directory, "nativeoidc-guide-store-lifecycle")
        val state = FfiAuthenticationState.fromJson(STATE_JSON)
        val configuration = FfiServiceConfiguration(AUTHORIZE, TOKEN)
        val cancellation = FfiCancellationHandle()
        try {
            val session = FfiStoredSession.create(store, "account", state)
            try {
                session.save()
                assertFalse(session.hasUnsavedChanges())

                // The state saved after authorization restores from the store.
                val restored = restoreStoredSession(store, "account")
                assertNotNull(restored)
                assertEquals("access-0", restored!!.tokenResponse().accessToken)
                restored!!.close()

                // Refresh saves the rotated state over the same entry.
                val rotating = ScriptedTransport(json(200, ROTATED_TOKEN_RESPONSE))
                session.refresh(configuration, CLIENT_ID, emptyList(), rotating, cancellation)
                val afterRefresh = restoreStoredSession(store, "account")
                assertEquals("access-2", afterRefresh!!.tokenResponse().accessToken)
                afterRefresh!!.close()

                // A re-save stores the current state without refreshing again.
                session.save()
                assertFalse(session.hasUnsavedChanges())

                // Local sign-out deletes the entry.
                session.signOut()
                assertNull(store.load("account"))
            } finally {
                session.close()
                cancellation.close()
            }
        } finally {
            directory.deleteRecursively()
            KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
                .deleteEntry("nativeoidc-guide-store-lifecycle")
        }
    }

    // Guide section 4 (store contract): the guide's resume path against a
    // restored session: a refresh whose save fails reports
    // RefreshedButNotSaved, the session keeps the new tokens, the entry keeps
    // the previous state, and the save retry stores the new state without
    // refreshing again. The lifecycle test above runs only a successful
    // refresh.
    @Test
    fun keystoreStateStoreRestoredSessionSaveFailure() = runBlocking {
        val directory =
            File(context.noBackupFilesDir, "guide-store-save-failure-${UUID.randomUUID()}")
        directory.mkdirs()
        val store = KeystoreStateStore(directory, "nativeoidc-guide-store-save-failure")
        val state = FfiAuthenticationState.fromJson(STATE_JSON)
        val configuration = FfiServiceConfiguration(AUTHORIZE, TOKEN)
        val cancellation = FfiCancellationHandle()
        try {
            val session = FfiStoredSession.create(store, "account", state)
            try {
                session.save()

                // On the next launch the entry restores: the resume path
                // works through this restored session, against a store whose
                // saves it can make fail.
                val failing = FailingStore(store)
                val restored = restoreStoredSession(failing, "account")
                assertNotNull(restored)
                val restoredSession = restored!!
                assertEquals("access-0", restoredSession.tokenResponse().accessToken)

                // A refresh whose save fails: the session keeps the new
                // tokens, and the error names the store failure.
                failing.failSaves = true
                val rotating = ScriptedTransport(json(200, ROTATED_TOKEN_RESPONSE))
                try {
                    restoredSession.refresh(
                        configuration,
                        CLIENT_ID,
                        emptyList(),
                        rotating,
                        cancellation
                    )
                    throw AssertionError("expected refresh to fail on the save")
                } catch (error: FfiStoredSessionException.RefreshedButNotSaved) {
                    assertTrue(error.error is FfiStoreException.Unavailable)
                }
                assertEquals("access-2", restoredSession.tokenResponse().accessToken)
                assertTrue(restoredSession.hasUnsavedChanges())
                assertFalse(store.load("account")!!.contains("access-2"))

                // The save retry stores the new state without refreshing
                // again.
                failing.failSaves = false
                restoredSession.save()
                assertFalse(restoredSession.hasUnsavedChanges())
                assertTrue(store.load("account")!!.contains("access-2"))

                // Local sign-out deletes the entry.
                restoredSession.signOut()
                assertNull(store.load("account"))
                restoredSession.close()
            } finally {
                session.close()
                cancellation.close()
            }
        } finally {
            directory.deleteRecursively()
            KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
                .deleteEntry("nativeoidc-guide-store-save-failure")
        }
    }

    // Guide section 4 (store contract): the guide's resume path for the other
    // persistent failure: the sign-out delete fails and its retry fails too,
    // so the helper hands back the signed-out session with a delete-retry
    // outcome. The session can no longer read the state, the entry remains,
    // and the retried sign-out deletes it once the store is usable again.
    // The save-failure test above covers the other handoff.
    @Test
    fun keystoreStateStoreRestoredSessionDeleteFailure() = runBlocking {
        val directory =
            File(context.noBackupFilesDir, "guide-store-delete-failure-${UUID.randomUUID()}")
        directory.mkdirs()
        val store = KeystoreStateStore(directory, "nativeoidc-guide-store-delete-failure")
        val state = FfiAuthenticationState.fromJson(STATE_JSON)
        try {
            val session = FfiStoredSession.create(store, "account", state)
            try {
                session.save()

                // On the next launch the entry restores: the resume path
                // works through this restored session, against a store whose
                // deletes it can make fail.
                val failing = FailingStore(store)
                val restored = restoreStoredSession(failing, "account")
                assertNotNull(restored)
                val restoredSession = restored!!

                // The sign-out delete fails, and its retry fails too: the
                // session is signed out, and the stored entry remains.
                failing.failDeletes = true
                try {
                    restoredSession.signOut()
                    throw AssertionError("expected the sign-out delete to fail")
                } catch (error: FfiStoredSessionException.Store) {
                    assertTrue(error.error is FfiStoreException.Unavailable)
                }
                try {
                    restoredSession.tokenResponse()
                    throw AssertionError("expected the signed-out session to refuse the state")
                } catch (error: FfiStoredSessionException.SignedOut) {
                    // The session is signed out.
                }
                try {
                    restoredSession.signOut()
                    throw AssertionError("expected the sign-out retry to fail")
                } catch (error: FfiStoredSessionException.Store) {
                    assertTrue(error.error is FfiStoreException.Unavailable)
                }
                assertNotNull(store.load("account"))

                // When the store is usable again, the caller retries the
                // sign-out on the session it was handed back: the retry
                // deletes the entry.
                failing.failDeletes = false
                restoredSession.signOut()
                assertNull(store.load("account"))
                restoredSession.close()
            } finally {
                session.close()
            }
        } finally {
            directory.deleteRecursively()
            KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
                .deleteEntry("nativeoidc-guide-store-delete-failure")
        }
    }

    // Guide section 4 (store contract): opaque keys with separators or
    // traversal segments map to safe, distinct file names: every key
    // round-trips, distinct keys stay independent, and no file escapes the
    // store directory.
    @Test
    fun keystoreStateStoreMapsOpaqueKeysToSafeDistinctFiles() = runBlocking {
        val directory = File(context.noBackupFilesDir, "guide-store-keys-${UUID.randomUUID()}")
        directory.mkdirs()
        val store = KeystoreStateStore(directory, "nativeoidc-guide-store-keys")
        try {
            val keys =
                listOf(
                    "account",
                    "a/b",
                    "../escape",
                    "..",
                    "a/../b",
                    "b",
                    "with space.state",
                    "unicode-ü",
                )
            for (key in keys) {
                store.save(key, "state-for:$key")
            }
            for (key in keys) {
                assertEquals("state-for:$key", store.load(key))
            }
            // Every key has its own file inside the directory: no key shared
            // one with another ("a/../b" and "b" would resolve to the same
            // path if the key were used as the file name directly) and none
            // escaped the directory.
            assertEquals(keys.size, directory.list()!!.size)
        } finally {
            directory.deleteRecursively()
            KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
                .deleteEntry("nativeoidc-guide-store-keys")
        }
    }

    // Guide section 4 (store contract): a key long enough that an encoding of
    // it would exceed the file-name component limit still round-trips: the
    // store maps every key to a bounded file name.
    @Test
    fun keystoreStateStoreMapsLongKeysToBoundedFileNames() = runBlocking {
        val directory = File(context.noBackupFilesDir, "guide-store-longkey-${UUID.randomUUID()}")
        directory.mkdirs()
        val store = KeystoreStateStore(directory, "nativeoidc-guide-store-longkey")
        try {
            // 200 ASCII bytes: URL-safe Base64 would need 267 characters plus
            // the `.state` suffix, over the 255-byte component limit.
            val longKey = "k".repeat(200)
            store.save(longKey, "state-for-long-key")
            assertEquals("state-for-long-key", store.load(longKey))

            // The key has its own file inside the directory, and the name
            // stays within the component limit.
            val names = directory.list()!!
            assertEquals(1, names.size)
            assertTrue(
                "file name exceeds the component limit: ${names.single()}",
                names.single().length < 255,
            )

            store.delete(longKey)
            assertNull(store.load(longKey))
            assertTrue(directory.list()!!.isEmpty())
        } finally {
            directory.deleteRecursively()
            KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
                .deleteEntry("nativeoidc-guide-store-longkey")
        }
    }

    // Guide section 4 (store contract): overlapping operations on one key are
    // serialized: every save completes with one of its full values, and a save
    // overlapping a delete leaves the entry as the full saved value or gone.
    @Test
    fun keystoreStateStoreSerializesOverlappingOperations() = runBlocking {
        val directory = File(context.noBackupFilesDir, "guide-store-overlap-${UUID.randomUUID()}")
        directory.mkdirs()
        val store = KeystoreStateStore(directory, "nativeoidc-guide-store-overlap")
        try {
            repeat(10) { round ->
                val key = "account-$round"
                // Overlapping saves for one key: both complete, and the entry
                // is one of the two full values, never a mixture.
                val first = async(Dispatchers.Default) { store.save(key, "first-state") }
                val second = async(Dispatchers.Default) { store.save(key, "second-state") }
                first.await()
                second.await()
                val stored = store.load(key)
                assertTrue(
                    "expected one full state, got $stored",
                    stored == "first-state" || stored == "second-state",
                )

                // A save overlapping a delete: both complete, and the entry is
                // the full saved value or gone — never torn, and existing only
                // when the save ran after the delete.
                val saver = async(Dispatchers.Default) { store.save(key, "third-state") }
                val deleter = async(Dispatchers.Default) { store.delete(key) }
                saver.await()
                deleter.await()
                val afterOverlap = store.load(key)
                assertTrue(
                    "expected the full state or no entry, got $afterOverlap",
                    afterOverlap == null || afterOverlap == "third-state",
                )
            }
        } finally {
            directory.deleteRecursively()
            KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
                .deleteEntry("nativeoidc-guide-store-overlap")
        }
    }

    // Guide section 4 (store contract): a save abandoned before admission takes
    // effect nowhere. The seam holds the save before it enters the mutex — a
    // delay an abandoned coroutine runs through, because cancellation is only
    // observed at suspension points and save does not suspend before the lock —
    // then the caller cancels it, the delete runs and completes, and the save is
    // released. Mutex.lock's uncontended fast path admits without checking
    // cancellation, so the check inside the section is what keeps the released
    // save from writing the deleted entry back: the entry ends up gone, as the
    // ordering rule requires. Without the in-section check, the released save
    // recreates the entry and the assertions below fail.
    @Test
    fun keystoreStateStoreAbandonedSaveBeforeAdmissionStaysDeleted() = runBlocking {
        val directory = File(context.noBackupFilesDir, "guide-store-abandoned-${UUID.randomUUID()}")
        directory.mkdirs()
        val store = KeystoreStateStore(directory, "nativeoidc-guide-store-abandoned")
        val atSeam = CompletableDeferred<Unit>()
        val release = CountDownLatch(1)
        var save: Job? = null
        try {
            // An entry exists, so the delete removes a real entry and the
            // abandoned save would have to recreate it to leak.
            store.save("account", "initial-state")
            guideKeystoreStateStoreBeforeAdmission = {
                atSeam.complete(Unit)
                release.await()
            }
            var outcome: Result<Unit>? = null
            val job = launch(Dispatchers.Default) {
                outcome = runCatching { store.save("account", "abandoned-state") }
            }
            save = job
            assertTrue(
                "the save never reached the seam",
                withTimeoutOrNull(10_000) { atSeam.await() } != null,
            )

            // The caller abandons the save; the delete starts after it and
            // completes while the save is still delayed before the mutex.
            job.cancel()
            store.delete("account")

            // Release the save: the mutex is free, so its fast path admits it.
            release.countDown()
            withTimeoutOrNull(10_000) { job.join() }

            // The abandoned save did not complete, and it took effect nowhere:
            // the delete stays effective and the entry is gone.
            assertTrue("the abandoned save did not settle: $outcome", outcome != null)
            assertTrue("the abandoned save unexpectedly completed: $outcome", outcome!!.isFailure)
            assertNull(store.load("account"))
        } finally {
            guideKeystoreStateStoreBeforeAdmission = null
            release.countDown()
            withTimeoutOrNull(5_000) { save?.join() }
            directory.deleteRecursively()
            KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
                .deleteEntry("nativeoidc-guide-store-abandoned")
        }
    }

    // Guide section 5: refresh, rotation, and re-save.
    @Test
    fun refreshUpdatesStateAndKeepsUnrotatedRefreshToken() = runBlocking {
        val configuration = FfiServiceConfiguration(AUTHORIZE, TOKEN)
        val state = FfiAuthenticationState.fromJson(STATE_JSON)

        val rotating = ScriptedTransport(json(200, ROTATED_TOKEN_RESPONSE))
        refreshAndSave(state, configuration, rotating, FfiCancellationHandle())
        assertEquals("access-2", state.tokenResponse().accessToken)
        assertEquals("refresh-2", state.tokenResponse().refreshToken)
        assertTrue(String(rotating.requests.single().body, StandardCharsets.UTF_8).contains("refresh_token=refresh-0"))

        val unrotated = ScriptedTransport(json(200, """{"access_token":"access-3","token_type":"Bearer"}"""))
        refreshAndSave(state, configuration, unrotated, FfiCancellationHandle())
        val saved = storage.load()!!.tokenResponse()
        assertEquals("access-3", saved.accessToken)
        assertEquals("refresh-2", saved.refreshToken)
    }

    // Guide sections 5 and 8: failure and cancellation leave state unchanged.
    @Test
    fun refreshFailureAndCancellationLeaveStateUnchanged() = runBlocking {
        val configuration = FfiServiceConfiguration(AUTHORIZE, TOKEN)
        val state = FfiAuthenticationState.fromJson(STATE_JSON)
        val before = state.toJson()

        val rejected = ScriptedTransport(json(400, """{"error":"invalid_grant"}"""))
        try {
            state.refresh(configuration, CLIENT_ID, emptyList(), rejected, FfiCancellationHandle())
            fail("Expected FfiException.AuthorizationServer")
        } catch (error: FfiException.AuthorizationServer) {
            assertEquals("invalid_grant", error.code)
        }
        assertEquals(before, state.toJson())

        val unavailable = ScriptedTransport(json(503, ""))
        try {
            state.refresh(configuration, CLIENT_ID, emptyList(), unavailable, FfiCancellationHandle())
            fail("Expected FfiException.HttpStatus")
        } catch (error: FfiException.HttpStatus) {
            assertEquals(503.toUShort(), error.status)
        }
        assertEquals(before, state.toJson())

        val failing = ScriptedTransport(failure = IllegalStateException("offline"))
        try {
            state.refresh(configuration, CLIENT_ID, emptyList(), failing, FfiCancellationHandle())
            fail("Expected FfiException.TransportFailure")
        } catch (error: FfiException.TransportFailure) {
            // Expected.
        }
        assertEquals(before, state.toJson())

        val cancelled = FfiCancellationHandle().apply { cancel() }
        val untouched = ScriptedTransport(json(200, ROTATED_TOKEN_RESPONSE))
        try {
            state.refresh(configuration, CLIENT_ID, emptyList(), untouched, cancelled)
            fail("Expected FfiException.Cancelled")
        } catch (error: FfiException.Cancelled) {
            // Expected.
        }
        assertTrue(untouched.requests.isEmpty())
        assertEquals(before, state.toJson())

        // Cancel while the refresh request is in flight.
        val inFlight = FfiCancellationHandle()
        val blocking = BlockingTransport()
        val pending =
            async(Dispatchers.Default) {
                runCatching { state.refresh(configuration, CLIENT_ID, emptyList(), blocking, inFlight) }
            }
        val entered = withTimeoutOrNull(10_000) { blocking.started.await() } != null
        assertTrue("refresh did not reach the transport within 10 seconds", entered)
        inFlight.cancel()
        val outcome = withTimeoutOrNull(10_000) { pending.await() }
        pending.cancel()
        assertNotNull("refresh did not complete within 10 seconds after cancellation", outcome)
        assertTrue(
            "Expected FfiException.Cancelled, got ${outcome!!.exceptionOrNull()}",
            outcome.exceptionOrNull() is FfiException.Cancelled,
        )
        assertEquals(before, state.toJson())
    }

    // Guide sections 2 and 8: adapter configuration errors raised before any
    // browser opens. This app does not register the callback activity.
    @Test
    fun adapterRejectsUnregisteredCallbackAndInvalidFallback() = runBlocking {
        ActivityScenario.launch(GuideHostActivity::class.java).use { scenario ->
            var host: Activity? = null
            scenario.onActivity { host = it }
            val adapter = AndroidAuthorizationAdapter(host!!)
            val configuration = FfiServiceConfiguration(AUTHORIZE, TOKEN)
            val transport = ScriptedTransport()

            suspend fun failure(customSchemeUri: String): Throwable {
                try {
                    adapter.authorize(
                        configuration,
                        FfiAuthorizationOptions(CLIENT_ID, customSchemeUri, emptyList(), emptyList(), emptyList()),
                        AndroidRedirectConfiguration(appLinkUri = null, customSchemeUri = customSchemeUri),
                        transport,
                    )
                } catch (error: Throwable) {
                    return error
                }
                throw AssertionError("Authorization unexpectedly succeeded for $customSchemeUri")
            }

            val unregistered = failure(REDIRECT)
            assertTrue(
                "Expected CallbackActivityNotRegistered, got $unregistered",
                unregistered is AndroidAuthorizationAdapterException.CallbackActivityNotRegistered,
            )
            val invalid = failure("https://login.example.com/oauth/callback")
            assertTrue(
                "Expected InvalidRedirectConfiguration, got $invalid",
                invalid is AndroidAuthorizationAdapterException.InvalidRedirectConfiguration,
            )
            assertTrue(transport.requests.isEmpty())
        }
    }

    // Guide section 6: end-session URL and post-logout callback validation.
    @Test
    fun endSessionBuildsUrlAndValidatesCallback() {
        val configuration = FfiServiceConfiguration(AUTHORIZE, TOKEN).withEndSessionEndpoint(LOGOUT)
        val session =
            beginEndSession(
                configuration,
                FfiEndSessionOptions(CLIENT_ID, idTokenHint = "id-token", postLogoutRedirectUri = LOGOUT_REDIRECT),
            )
        val url = Uri.parse(session.endSessionUrl())
        assertEquals("id-token", url.getQueryParameter("id_token_hint"))
        assertEquals(LOGOUT_REDIRECT, url.getQueryParameter("post_logout_redirect_uri"))
        val state = url.getQueryParameter("state")!!

        assertEquals(state, session.parseRedirect("$LOGOUT_REDIRECT?state=$state").state)
        try {
            session.parseRedirect("$LOGOUT_REDIRECT?state=other")
            fail("Expected FfiException.InvalidResponse")
        } catch (error: FfiException.InvalidResponse) {
            // Expected.
        }
    }

    // Guide section 6: the host's pending-logout handling in the callback activity.
    @Test
    fun pendingLogoutAcceptsOnlyAValidCallbackForTheRetainedSession() {
        val configuration = FfiServiceConfiguration(AUTHORIZE, TOKEN).withEndSessionEndpoint(LOGOUT)
        fun begin(): String {
            val session = beginEndSession(configuration, FfiEndSessionOptions(CLIENT_ID, null, LOGOUT_REDIRECT))
            PendingLogout.begin(session)
            return Uri.parse(session.endSessionUrl()).getQueryParameter("state")!!
        }

        // No session (for example after process recreation).
        PendingLogout.abandon()
        assertFalse(PendingLogout.complete("$LOGOUT_REDIRECT?state=x"))

        // A launch without data keeps the pending session.
        val state = begin()
        assertFalse(PendingLogout.complete(null))
        assertTrue(PendingLogout.complete("$LOGOUT_REDIRECT?state=$state"))
        // The session is consumed.
        assertFalse(PendingLogout.complete("$LOGOUT_REDIRECT?state=$state"))

        // A stale callback from an earlier attempt neither completes nor
        // cancels the current attempt.
        val first = begin()
        val second = begin()
        assertFalse(PendingLogout.complete("$LOGOUT_REDIRECT?state=$first"))
        assertTrue(PendingLogout.complete("$LOGOUT_REDIRECT?state=$second"))
    }

    // Guide section 6: a browser launch failure clears the pending attempt.
    @Test
    fun logoutLaunchFailureClearsThePendingSession() {
        val configuration = FfiServiceConfiguration(AUTHORIZE, TOKEN).withEndSessionEndpoint(LOGOUT)
        var launched: Uri? = null
        val started =
            startLogout(configuration, idToken = null) { url ->
                launched = url
                throw ActivityNotFoundException("no browser")
            }
        assertFalse(started)
        val state = launched!!.getQueryParameter("state")!!
        assertFalse(PendingLogout.complete("$LOGOUT_REDIRECT?state=$state"))
    }

    // Guide section 6: revocation, then local deletion regardless of the result.
    @Test
    fun signOutRevokesAndDeletesLocalState() = runBlocking {
        val configuration = FfiServiceConfiguration(AUTHORIZE, TOKEN).withRevocationEndpoint(REVOKE)
        storage.save(FfiAuthenticationState.fromJson(STATE_JSON))

        val transport = ScriptedTransport(json(200, ""))
        signOut(configuration, transport)
        assertNull(storage.load())
        val body = String(transport.requests.single().body, StandardCharsets.UTF_8)
        assertTrue(body.contains("token=refresh-0"))
        assertTrue(body.contains("token_type_hint=refresh_token"))

        storage.save(FfiAuthenticationState.fromJson(STATE_JSON))
        signOut(configuration, ScriptedTransport(json(503, "")))
        assertNull(storage.load())

        // Corrupt ciphertext cannot be restored, but sign-out still deletes it.
        storage.file.writeBytes(byteArrayOf(12, 1, 2, 3))
        val unused = ScriptedTransport(json(200, ""))
        signOut(configuration, unused)
        assertFalse(storage.file.exists())
        assertTrue(unused.requests.isEmpty())
    }

    // Guide section 7: dynamic public-client registration.
    @Test
    fun registrationReturnsClientIdAndClassifiesErrors() = runBlocking {
        val configuration = FfiServiceConfiguration(AUTHORIZE, TOKEN).withRegistrationEndpoint(REGISTER)
        val options = FfiRegistrationOptions(listOf(REDIRECT), clientName = "Example", initialAccessToken = null)

        val registered =
            registerPublicClient(
                configuration,
                options,
                ScriptedTransport(json(201, """{"client_id":"registered","application_type":"native","token_endpoint_auth_method":"none"}""")),
                FfiCancellationHandle(),
            )
        assertEquals("registered", registered.clientId)

        try {
            registerPublicClient(
                configuration,
                options,
                ScriptedTransport(json(400, """{"error":"invalid_redirect_uri"}""")),
                FfiCancellationHandle(),
            )
            fail("Expected FfiException.ClientRegistrationServer")
        } catch (error: FfiException.ClientRegistrationServer) {
            assertEquals("invalid_redirect_uri", error.code)
        }
    }

    /** The guide's refresh-and-persist example. */
    private suspend fun refreshAndSave(
        state: FfiAuthenticationState,
        configuration: FfiServiceConfiguration,
        transport: NativeHttpTransport,
        cancellation: FfiCancellationHandle,
    ) {
        state.refresh(configuration, CLIENT_ID, emptyList(), transport, cancellation)
        storage.save(state)
    }

    /** The guide's sign-out example. */
    private suspend fun signOut(
        configuration: FfiServiceConfiguration,
        transport: NativeHttpTransport,
    ) {
        try {
            // Unreadable state (invalidated key, corrupt file) has nothing to revoke.
            val state = runCatching { storage.load() }.getOrNull()
            state?.use {
                it.tokenResponse().refreshToken?.let { token ->
                    revoke(configuration, CLIENT_ID, token, "refresh_token", transport, FfiCancellationHandle())
                }
            }
        } catch (error: FfiException) {
            // Revocation failure does not block local sign-out.
        } finally {
            storage.delete()
        }
    }

    private companion object {
        const val KEY_ALIAS = "nativeoidc-guide-test"
        const val CLIENT_ID = "client"
        const val AUTHORIZE = "https://idp.example/authorize"
        const val TOKEN = "https://idp.example/token"
        const val REVOKE = "https://idp.example/revoke"
        const val REGISTER = "https://idp.example/register"
        const val LOGOUT = "https://idp.example/logout"
        const val REDIRECT = "com.example.app:/oauth/callback"
        const val LOGOUT_REDIRECT = "com.example.app.logout:/callback"
        const val STATE_JSON =
            """{"token_response":{"access_token":"access-0","token_type":"Bearer","refresh_token":"refresh-0"}}"""
        const val TOKEN_RESPONSE =
            """{"access_token":"access-1","token_type":"Bearer","expires_in":3600,"refresh_token":"refresh-1"}"""
        const val ROTATED_TOKEN_RESPONSE =
            """{"access_token":"access-2","token_type":"Bearer","expires_in":3600,"refresh_token":"refresh-2"}"""

        fun json(
            status: Int,
            body: String,
        ) = FfiHttpResponse(status.toUShort(), emptyList(), body.toByteArray(StandardCharsets.UTF_8))
    }
}

/**
 * The guide's host-side storage example: AES-GCM with a non-exportable key
 * in Android Keystore, written to app-private storage.
 */
class EncryptedStateStore(
    val file: File,
    private val keyAlias: String,
) {
    suspend fun save(state: FfiAuthenticationState) {
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, key())
        val ciphertext = cipher.doFinal(state.toJson().toByteArray(StandardCharsets.UTF_8))
        val iv = cipher.iv
        val output = ByteBuffer.allocate(1 + iv.size + ciphertext.size).put(iv.size.toByte()).put(iv).put(ciphertext)
        val temporary = File(file.parentFile, "${file.name}.tmp")
        temporary.writeBytes(output.array())
        if (!temporary.renameTo(file)) error("Could not replace stored state")
    }

    fun load(): FfiAuthenticationState? {
        if (!file.exists()) return null
        val input = ByteBuffer.wrap(file.readBytes())
        val iv = ByteArray(input.get().toInt()).also(input::get)
        val ciphertext = ByteArray(input.remaining()).also(input::get)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, iv))
        val json = String(cipher.doFinal(ciphertext), StandardCharsets.UTF_8)
        return FfiAuthenticationState.fromJson(json)
    }

    fun delete() {
        if (file.exists() && !file.delete()) throw IOException("Could not delete stored state")
    }

    private fun key(): SecretKey {
        val keyStore = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (keyStore.getKey(keyAlias, null) as SecretKey?)?.let { return it }
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        generator.init(
            KeyGenParameterSpec
                .Builder(keyAlias, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .build(),
        )
        return generator.generateKey()
    }
}

// Internal seam: the abandoned-save check holds the save here, before it is
// admitted to the store's mutex, so the check can cancel the save while it is
// delayed and complete the delete before releasing it. The latch blocks the
// save's thread without suspending — like the preemption the real store races
// through — so cancelling the job is not observed here, only at the in-section
// cancellation check. Production runs leave it nil, so no save is ever held,
// and the guide's sketch has no such seam.
var guideKeystoreStateStoreBeforeAdmission: (() -> Unit)? = null

/**
 * The guide's Keystore persistence, adapted to the store contract the library
 * calls: one AES-GCM-encrypted file per `key` under a non-exportable Android
 * Keystore key, written to app-private storage. A missing entry is a normal
 * `null`, and any other failure becomes [FfiStoreException.Other], so the
 * stored value never rides in an error. The write goes to a unique temporary
 * file and is renamed into place, so a failed save leaves the existing entry
 * unchanged.
 *
 * All operations run one at a time under [lock]: two saves for one key cannot
 * share or clobber each other's temporary data, a pending save cannot publish
 * after a delete that started after it, and the first saves for different keys
 * cannot race the creation of the shared Keystore key. The opaque key becomes
 * the file name through a SHA-256 digest, so a key with path separators stays
 * inside the store directory, the file name stays within the component limit
 * for keys of any length, and distinct keys never resolve to the same file
 * except for a cryptographically impractical digest collision.
 */
class KeystoreStateStore(
    private val directory: File,
    private val keyAlias: String,
) : NativeAuthenticationStateStore {
    private val lock = Mutex()

    /**
     * Maps a key to a safe, distinct, bounded file name: the SHA-256 hex digest
     * of the key's UTF-8 bytes, with a `.state` suffix. The name is a fixed 70
     * bytes, so it stays within the 255-byte file-name component limit for keys
     * of any length — a 200-byte key would encode to 267 Base64 characters plus
     * the suffix, over the limit. Separators or traversal segments in the key
     * cannot reach the file name. Distinct keys map to distinct files except
     * for a SHA-256 collision, which is cryptographically impractical.
     */
    private fun fileFor(key: String): File {
        val digest =
            MessageDigest.getInstance("SHA-256").digest(key.toByteArray(StandardCharsets.UTF_8))
        val encoded = digest.joinToString("") { "%02x".format(it) }
        return File(directory, "$encoded.state")
    }

    override suspend fun load(key: String): String? =
        lock.withLock {
            val file = fileFor(key)
            if (!file.exists()) return@withLock null
            try {
                val input = ByteBuffer.wrap(file.readBytes())
                val iv = ByteArray(input.get().toInt()).also(input::get)
                val ciphertext = ByteArray(input.remaining()).also(input::get)
                val cipher = Cipher.getInstance("AES/GCM/NoPadding")
                cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, iv))
                String(cipher.doFinal(ciphertext), StandardCharsets.UTF_8)
            } catch (error: Exception) {
                // A decryption failure must not carry the stored value.
                throw FfiStoreException.Other()
            }
        }

    override suspend fun save(key: String, serializedState: String) {
        // Internal seam (fixture only): the abandoned-save check holds the save
        // here, before it is admitted to the mutex. See its declaration.
        guideKeystoreStateStoreBeforeAdmission?.invoke()
        try {
            lock.withLock {
                // Check cancellation inside the section, before the first
                // mutation: Mutex.lock's uncontended fast path admits without
                // checking cancellation, so an abandoned save that reaches the
                // store late takes effect nowhere, and the delete that followed
                // stays effective.
                currentCoroutineContext().ensureActive()
                val cipher = Cipher.getInstance("AES/GCM/NoPadding")
                cipher.init(Cipher.ENCRYPT_MODE, key())
                val ciphertext = cipher.doFinal(serializedState.toByteArray(StandardCharsets.UTF_8))
                val iv = cipher.iv
                val output =
                    ByteBuffer.allocate(1 + iv.size + ciphertext.size)
                        .put(iv.size.toByte())
                        .put(iv)
                        .put(ciphertext)
                val file = fileFor(key)
                // A unique temporary file per save, so no save ever writes the
                // data of another.
                val temporary = File.createTempFile("${file.name}.", ".tmp", directory)
                try {
                    temporary.writeBytes(output.array())
                    if (!temporary.renameTo(file)) throw IOException("Could not replace stored state")
                } finally {
                    // After a successful rename the temporary path is gone and
                    // this does nothing; after a failure it removes the
                    // abandoned temporary file.
                    temporary.delete()
                }
            }
        } catch (error: CancellationException) {
            // Cancellation is not a store failure: the check above propagates
            // as cancellation, not as an error the caller retries.
            throw error
        } catch (error: Exception) {
            // The existing entry is unchanged: the write went to a temporary
            // file that only replaces it on a successful rename.
            throw FfiStoreException.Other()
        }
    }

    override suspend fun delete(key: String) {
        lock.withLock {
            val file = fileFor(key)
            // Deleting a missing entry succeeds, as the contract requires.
            if (file.exists() && !file.delete()) throw FfiStoreException.Other()
        }
    }

    private fun key(): SecretKey {
        val keyStore = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (keyStore.getKey(keyAlias, null) as SecretKey?)?.let { return it }
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        generator.init(
            KeyGenParameterSpec
                .Builder(keyAlias, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .build(),
        )
        return generator.generateKey()
    }
}

/** Signals when a request starts, then waits for cancellation, like the library coverage test. */
private class BlockingTransport : NativeHttpTransport {
    val started = CompletableDeferred<Unit>()

    override suspend fun execute(
        request: FfiHttpRequest,
        cancellation: FfiCancellationHandle,
    ): FfiHttpResponse {
        started.complete(Unit)
        cancellation.cancelled()
        throw FfiException.Cancelled()
    }
}

/**
 * Delegates to another store but fails the operations it is told to fail: the
 * failure injections the guide's resume path handles (RefreshedButNotSaved on
 * the save, and the sign-out delete that the host retries).
 */
private class FailingStore(private val delegate: NativeAuthenticationStateStore) :
    NativeAuthenticationStateStore {
    var failSaves = false
    var failDeletes = false

    override suspend fun load(key: String): String? = delegate.load(key)

    override suspend fun save(key: String, serializedState: String) {
        if (failSaves) throw FfiStoreException.Unavailable()
        delegate.save(key, serializedState)
    }

    override suspend fun delete(key: String) {
        if (failDeletes) throw FfiStoreException.Unavailable()
        delegate.delete(key)
    }
}

/** Records requests and returns one scripted response or failure. */
private class ScriptedTransport(
    private val response: FfiHttpResponse? = null,
    private val failure: Exception? = null,
) : NativeHttpTransport {
    private val recorded = mutableListOf<FfiHttpRequest>()

    val requests: List<FfiHttpRequest>
        get() = synchronized(recorded) { recorded.toList() }

    override suspend fun execute(
        request: FfiHttpRequest,
        cancellation: FfiCancellationHandle,
    ): FfiHttpResponse {
        synchronized(recorded) { recorded.add(request) }
        failure?.let { throw it }
        return response ?: error("No scripted response")
    }
}

/*
 * Compile-only checks for the guide's adapter and Java-wrapper examples.
 * A successful authorization needs a registered callback activity, a
 * browser and a provider, so these are type-checked here; the library
 * module's emulator tests run the Custom Tab flow.
 */

@Suppress("unused")
private suspend fun guideSignIn(
    adapter: AndroidAuthorizationAdapter,
    configuration: FfiServiceConfiguration,
): FfiAuthenticationState =
    adapter.authorize(
        configuration,
        FfiAuthorizationOptions(
            clientId = "client",
            redirectUri = "com.example.app:/oauth/callback",
            scopes = listOf("openid", "profile"),
            additionalParameters = emptyList(),
            additionalTokenParameters = emptyList(),
        ),
        AndroidRedirectConfiguration(
            // v0.9.0 falls back on API 28–30 by itself; the guard also covers v0.8.0.
            appLinkUri =
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                    "https://login.example.com/oauth/callback"
                } else {
                    null
                },
            customSchemeUri = "com.example.app:/oauth/callback",
        ),
        UrlConnectionNativeHttpTransport(),
    )

@Suppress("unused")
private suspend fun guideSignInWithTimeout(
    adapter: AndroidAuthorizationAdapter,
    configuration: FfiServiceConfiguration,
): FfiAuthenticationState? =
    try {
        withTimeoutOrNull(5.minutes) { guideSignIn(adapter, configuration) }
    } catch (error: FfiException.Cancelled) {
        null
    }

@Suppress("unused")
private fun guideDescribe(error: Throwable): String =
    when (error) {
        is FfiException.Cancelled -> "cancelled"
        is FfiException.AuthorizationServer -> "provider rejected: ${error.code}"
        is FfiException.HttpStatus -> "HTTP ${error.status}"
        is FfiException.TransportFailure -> "network failure"
        is FfiException -> "protocol or configuration error"
        is AndroidAuthorizationAdapterException.CallbackActivityNotRegistered -> "callback activity missing"
        is AndroidAuthorizationAdapterException.InvalidRedirectConfiguration -> "invalid redirect configuration"
        is AndroidAuthorizationAdapterException.BrowserUnavailable -> "no browser"
        is AndroidAuthorizationAdapterException.AuthorizationAlreadyRunning -> "already running"
        else -> "unexpected"
    }

/** The guide's pending-logout holder used by the logout callback activity. */
object PendingLogout {
    private var session: FfiEndSessionSession? = null

    @Synchronized
    fun begin(session: FfiEndSessionSession) {
        this.session?.close()
        this.session = session
    }

    @Synchronized
    fun abandon() {
        session?.close()
        session = null
    }

    @Synchronized
    fun complete(callbackUri: String?): Boolean {
        val pending = session ?: return false
        if (callbackUri == null) return false
        return try {
            pending.parseRedirect(callbackUri)
            session = null
            pending.close()
            true
        } catch (error: FfiException) {
            false
        }
    }
}

/** The guide's logout start; returns false when the browser could not be opened. */
fun startLogout(
    configuration: FfiServiceConfiguration,
    idToken: String?,
    launch: (Uri) -> Unit,
): Boolean {
    val endSession =
        beginEndSession(
            configuration,
            FfiEndSessionOptions(
                clientId = "client",
                idTokenHint = idToken,
                postLogoutRedirectUri = "com.example.app.logout:/callback",
            ),
        )
    PendingLogout.begin(endSession)
    return try {
        launch(Uri.parse(endSession.endSessionUrl()))
        true
    } catch (error: ActivityNotFoundException) {
        PendingLogout.abandon()
        false
    }
}

@Suppress("unused")
private fun guideStartLogoutFromActivity(
    activity: Activity,
    configuration: FfiServiceConfiguration,
    idToken: String?,
): Boolean =
    startLogout(configuration, idToken) { url ->
        CustomTabsIntent.Builder().build().launchUrl(activity, url)
    }

/** Compile-only copy of the guide's logout callback activity (not in the manifest). */
@Suppress("unused")
class GuideLogoutCallbackActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        PendingLogout.complete(intent?.dataString)
        finish()
    }
}

@Suppress("unused")
private class GuideJavaFacade(
    private val scope: CoroutineScope,
    activity: Activity,
) {
    private val adapter = AndroidAuthorizationAdapter(activity)

    fun signIn(configuration: FfiServiceConfiguration): CompletableFuture<FfiAuthenticationState> =
        scope.future { guideSignIn(adapter, configuration) }

    fun cancel() = adapter.cancel()
}

@Suppress("unused")
private suspend fun guideDiscover(): FfiServiceConfiguration =
    FfiServiceConfiguration.discover(
        "https://login.example.com/",
        UrlConnectionNativeHttpTransport(),
        FfiCancellationHandle(),
    )
