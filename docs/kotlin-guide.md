# Kotlin/Android user guide

Return to the [documentation index](README.md). This guide covers the
Android-specific setup and Kotlin calls. Behavior shared by every language
(state lifecycle, refresh semantics, logout policy, error categories) is
described once in the [shared user guide](user-guide.md) and is not repeated
here. The [API coverage matrix](api-coverage.md) lists every operation.

The guide targets the published **v0.12.0** release. Check the matching tag
when you install another version: requirements on current `main` can postdate
a release, and the [support matrix](support-matrix.md) records them.

Java applications have no library-provided entry point. Put a small Kotlin
wrapper in the app (see [Java hosts](#java-hosts)).

## 1. Versions, installation, and imports

| Item | v0.12.0 |
| --- | --- |
| Language | Kotlin (coroutines); Java through an app-side Kotlin wrapper |
| Minimum SDK | API 28 (Android 9). Gradle rejects an app with a lower `minSdk` when it merges the library manifest |
| ABIs | `arm64-v8a`, `x86_64` |
| Runtime dependencies | `net.java.dev.jna:jna:5.12.0@aar`, `org.jetbrains.kotlinx:kotlinx-coroutines-android:1.10.2`, `androidx.browser:browser:1.8.0` |

Both installation paths resolve the runtime dependencies from Google's Maven
repository (AndroidX Browser) and Maven Central, so declare both, for example
in `settings.gradle.kts`:

```kotlin
dependencyResolutionManagement {
    repositories {
        google()
        mavenCentral()
    }
}
```

### Maven Central (v0.7.0 and later)

With those repositories, one dependency brings in the AAR and its runtime
dependencies:

```kotlin
dependencies {
    implementation("net.project-flora.nativeoidc:native-oidc-android:0.12.0")
}
```

### GitHub Release AAR

Use this channel for releases before v0.7.0, which are not on Maven Central,
or when Maven Central is unavailable. Download the AAR and
`SHA256SUMS` from the [v0.12.0 release](https://github.com/ProjectFlora/NativeOIDC/releases/tag/v0.12.0)
and verify the checksum from the download directory:

```sh
grep -F '  native-oidc-android-0.12.0.aar' SHA256SUMS | shasum -a 256 -c -
```

Copy the AAR into the app's `libs` directory. A raw AAR has no dependency
metadata, so declare the runtime dependencies yourself:

```kotlin
dependencies {
    implementation(files("libs/native-oidc-android-0.12.0.aar"))
    implementation("net.java.dev.jna:jna:5.12.0@aar")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.10.2")
    implementation("androidx.browser:browser:1.8.0")
}
```

### Sample app

A runnable sample lives in [`samples/android/`](../samples/android/README.md):
a standalone Gradle project that integrates the published AAR, authorizes
with a Custom Tab, and returns through the custom scheme and the library
callback activity. It runs turnkey against a built-in local mock provider, or
against your own provider configured in its UI. Open the `samples/android`
directory in Android Studio and build it as described in its README; the SDK
version it consumes is the Maven Central dependency (`0.9.0` by default),
overridable with `-PnativeOidcVersion` or a local AAR with
`-PnativeOidcAar`.

### Imports

The Android adapter lives in `net.projectflora.nativeoidc`; the generated
UniFFI API lives in `uniffi.native_oidc`:

```kotlin
import net.projectflora.nativeoidc.AndroidAuthorizationAdapter
import net.projectflora.nativeoidc.AndroidAuthorizationAdapterException
import net.projectflora.nativeoidc.AndroidRedirectConfiguration
import net.projectflora.nativeoidc.UrlConnectionNativeHttpTransport
import uniffi.native_oidc.FfiAuthenticationState
import uniffi.native_oidc.FfiAuthorizationOptions
import uniffi.native_oidc.FfiCancellationHandle
import uniffi.native_oidc.FfiEndSessionOptions
import uniffi.native_oidc.FfiException
import uniffi.native_oidc.FfiParameter
import uniffi.native_oidc.FfiRegistrationOptions
import uniffi.native_oidc.FfiServiceConfiguration
import uniffi.native_oidc.FfiStoreException
import uniffi.native_oidc.FfiStoredSession
import uniffi.native_oidc.FfiStoredSessionException
import uniffi.native_oidc.NativeAuthenticationStateStore
import uniffi.native_oidc.NativeHttpTransport
import uniffi.native_oidc.beginEndSession
import uniffi.native_oidc.checkStateStoreConformance
import uniffi.native_oidc.registerPublicClient
import uniffi.native_oidc.restoreStoredSession
import uniffi.native_oidc.revoke
```

The examples below also use these Android, AndroidX, coroutine, and JDK
imports:

```kotlin
import android.app.Activity
import android.content.ActivityNotFoundException
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import androidx.browser.customtabs.CustomTabsIntent
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.future.future
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withTimeoutOrNull
import java.io.File
import java.io.IOException
import java.nio.ByteBuffer
import java.security.KeyStore
import java.security.MessageDigest
import java.util.concurrent.CompletableFuture
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import kotlin.time.Duration.Companion.minutes
import uniffi.native_oidc.FfiEndSessionSession
```

Generated objects such as `FfiServiceConfiguration` and
`FfiAuthenticationState` hold native resources. They implement
`AutoCloseable`; call `close()` (or `use { }`) when you no longer need one.

### Migrating from v0.11.0

The [shared user guide](user-guide.md#migrating-from-v0110) describes the
60-second per-request deadline, which applies on every platform, and the
registration error parsing change, which applies to Rust, Swift, and Kotlin.
In Kotlin code:

- `UrlConnectionNativeHttpTransport` bounds every request with a 60-second
  overall deadline. A stalled provider response that previously hung the
  request indefinitely now fails with `FfiException.TransportFailure` after
  60 seconds. The request is not retried, and the timeout does not mark the
  shared host cancellation handle cancelled.
- The public no-argument constructor is unchanged; a host that needs a
  different bound supplies a custom transport. Authorization and callback
  waiting, and custom transports, are unchanged.

### Migrating from v0.10.0

The changes that apply to every surface (`max_age`, registration errors, and
the optional `iss` requirement) are in the [shared user
guide](user-guide.md#migrating-from-v0100). In Kotlin code:

- `toString()` of `FfiTokenResponse`, `FfiEndSessionOptions`,
  `FfiRegistrationOptions`, and `FfiException` redacts secrets. Code that
  parsed these strings must read the fields instead. `componentN()`,
  `copy()`, and `FfiException.message` still return the values (see
  [Logging](#logging),
  [#353](https://github.com/ProjectFlora/NativeOIDC/issues/353)).
- The `FfiAuthorizationOptions` constructor and its generated `copy()` have
  a sixth parameter, `maxAge`. Existing calls still compile: the constructor
  defaults it to `null`, and `copy()` keeps the original value. So do
  references passed directly to a parameter that expects a five-argument
  function, because Kotlin supplies the default. A standalone reference,
  `val factory = ::FfiAuthorizationOptions` or `val copy = options::copy`,
  now infers six arguments; use a lambda if you need to keep its
  five-argument shape
  ([#263](https://github.com/ProjectFlora/NativeOIDC/issues/263)).
- New: the `maxAge` property of `FfiAuthorizationOptions` (default `null`)
  and `withAuthorizationResponseIssRequired()` (see
  [Provider configuration](#provider-configuration)).

### Migrating from v0.9.0

The changes that apply to every surface (saved state, the exact issuer,
additional ID Token audiences, refreshed ID Tokens, the authorization
response `iss`, and provider error text) are in the [shared user
guide](user-guide.md#migrating-from-v090). In Kotlin code:

- `FfiException.InvalidRequest` is `FfiException.InvalidInput`
  ([#291](https://github.com/ProjectFlora/NativeOIDC/issues/291)).
- `FfiException.Transport` is removed. Handle transport failures in the
  `TransportFailure` branch, and throw `FfiException.TransportFailure(message)`
  from a custom `NativeHttpTransport`
  ([#292](https://github.com/ProjectFlora/NativeOIDC/issues/292)).
- `withOidcValidationEndpoints(issuer, jwksUri)` is
  `withIdTokenValidation(issuer, jwksUri)`, with the same arguments; the old
  name is not kept
  ([#294](https://github.com/ProjectFlora/NativeOIDC/issues/294)).
- `FfiServiceConfiguration.issuer()` returns the identifier as given.
- New: `withTrustedAudiences(audiences)` (see
  [Provider configuration](#provider-configuration)) and
  `FfiAuthenticationState.idTokenClaims()` (see section 3).

## 2. Configuration, transport, and callback registration

### Provider configuration

Discover the configuration from an HTTPS issuer:

```kotlin
val transport = UrlConnectionNativeHttpTransport()
val configuration = FfiServiceConfiguration.discover(
    "https://login.example.com/",
    transport,
    FfiCancellationHandle(),
)
```

Or build it from explicit endpoints. Add ID Token validation (the issuer and
the JWKS URI) when you request `openid`, and add optional endpoints only when
the provider supports them:

```kotlin
val configuration = FfiServiceConfiguration(
    "https://login.example.com/authorize",
    "https://login.example.com/token",
)
    .withIdTokenValidation("https://login.example.com/", "https://login.example.com/jwks")
    .withEndSessionEndpoint("https://login.example.com/logout")
    .withRevocationEndpoint("https://login.example.com/revoke")
    .withRegistrationEndpoint("https://login.example.com/register")
```

Each `with…` call returns a new configuration and throws
`FfiException.InvalidInput` for an invalid URL.
`withTrustedAudiences(audiences)` sets the additional `aud` values your app
trusts in ID Tokens. Left unset, an ID Token containing any audience other
than the client ID is rejected on code exchange and refresh; the client ID
itself is always trusted. See the
[shared guide](user-guide.md#configure-a-native-public-client).
`withAuthorizationResponseIssRequired()` rejects an authorization callback
without the RFC 9207 `iss` parameter; call it with explicit endpoints when
your authorization server always sends `iss`. It needs the issuer from
`withIdTokenValidation`, and `authorizationResponseIssRequired()` reports
whether the configuration requires `iss` (see the
[shared guide](user-guide.md#configure-a-native-public-client)).

### Transport

`UrlConnectionNativeHttpTransport` is the supplied `NativeHttpTransport`. It
does not follow HTTP redirects, disables HTTP caching, and disconnects the
active request when its cancellation handle fires. It also bounds every
request with a 60-second overall deadline, from dispatch through reading the
complete response body: a response that does not complete in time fails with
`FfiException.TransportFailure`, the request is not retried, and the shared
host cancellation handle is left uncancelled. A custom transport must do the
same for redirects, caching, and cancellation (see the [shared
guide](user-guide.md#configure-a-native-public-client)); a host that needs a
different bound supplies one, because the supplied transport's deadline is
fixed.

### Callback activity, App Links, and custom-scheme fallback

Register both redirect URIs with the provider, then declare the library's
callback activity in the **host app's** manifest. The adapter checks that the
chosen URI resolves to this activity before it opens the browser; without the
declaration, authorization fails with
`AndroidAuthorizationAdapterException.CallbackActivityNotRegistered` or
`InvalidRedirectConfiguration`.

```xml
<activity
    android:name="net.projectflora.nativeoidc.AndroidAuthorizationCallbackActivity"
    android:exported="true"
    android:noHistory="true">
    <intent-filter android:autoVerify="true">
        <action android:name="android.intent.action.VIEW" />
        <category android:name="android.intent.category.DEFAULT" />
        <category android:name="android.intent.category.BROWSABLE" />
        <data
            android:scheme="https"
            android:host="login.example.com"
            android:path="/oauth/callback" />
    </intent-filter>
    <intent-filter>
        <action android:name="android.intent.action.VIEW" />
        <category android:name="android.intent.category.DEFAULT" />
        <category android:name="android.intent.category.BROWSABLE" />
        <data
            android:scheme="com.example.app"
            android:path="/oauth/callback" />
    </intent-filter>
</activity>
```

- **App Link (HTTPS)**: host `/.well-known/assetlinks.json` on the callback
  domain with your application ID and release signing-certificate SHA-256.
  The adapter uses the HTTPS URI only when Android reports the domain as
  verified for the app and the URI resolves to the callback activity. The
  [HTTPS callback domain](https-callback-domain.md) procedure shows the file
  and how to check it.
- **App Links are used on API 31 and later.** Android reports App Link
  verification only from API 31 (`DomainVerificationManager`). From v0.9.0,
  the adapter treats the App Link as unverified on API 28–30 and uses the
  custom-scheme fallback, or fails with `InvalidRedirectConfiguration` when
  none is configured. With v0.8.0 and earlier, a non-null `appLinkUri` on
  API 28–30 makes `authorize` fail with `NoClassDefFoundError`; the example
  in section 3 passes `appLinkUri = null` below API 31, which works with
  every version.
- **Custom scheme (fallback)**: a hierarchical, app-specific scheme such as
  `com.example.app:/oauth/callback`. `http`, `https`, and opaque URIs are
  rejected as `InvalidRedirectConfiguration`.
- Android ignores `android:path` in a filter that has a scheme but no host,
  so the custom-scheme filter above matches every `com.example.app:` URI.
  Use this scheme only for the callback activity. Another activity with the
  same scheme (for example a logout callback) makes the URI resolve to more
  than one activity, and the adapter then rejects the redirect.

The adapter ignores callbacks whose scheme, host, port, or path do not match
the active redirect; the Rust core validates the complete callback and state.

## 3. Authorization, tokens, and expiry

`AndroidAuthorizationAdapter.authorize` selects the redirect, opens a Custom
Tab, waits for the callback, validates it, and exchanges the code. It is a
`suspend` function and returns `FfiAuthenticationState`. Create the adapter
in the activity that starts sign-in and keep that instance, so the same
activity can cancel it (section 8):

```kotlin
suspend fun signIn(
    adapter: AndroidAuthorizationAdapter,
    configuration: FfiServiceConfiguration,
): FfiAuthenticationState =
    adapter.authorize(
        configuration,
        FfiAuthorizationOptions(
            clientId = "client",
            redirectUri = "com.example.app:/oauth/callback", // replaced by the selected redirect
            scopes = listOf("openid", "profile"),
            additionalParameters = emptyList(),
            additionalTokenParameters = emptyList(),
        ),
        AndroidRedirectConfiguration(
            // v0.9.0 falls back on API 28–30 by itself; the guard also covers v0.8.0.
            appLinkUri = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                "https://login.example.com/oauth/callback"
            } else {
                null
            },
            customSchemeUri = "com.example.app:/oauth/callback",
        ),
        UrlConnectionNativeHttpTransport(),
    )

// In the activity:
val adapter = AndroidAuthorizationAdapter(this)
val state: FfiAuthenticationState = signIn(adapter, configuration)
```

The adapter overwrites `options.redirectUri` with the URI it selects from
`AndroidRedirectConfiguration`. Only one authorization may run on an adapter
at a time; a second call fails with `AuthorizationAlreadyRunning`.

Read tokens and expiry from the state. The getters are `suspend` functions:

```kotlin
val tokens = state.tokenResponse()
val accessToken = tokens.accessToken
val refreshToken: String? = tokens.refreshToken
val idToken: String? = tokens.idToken
val expiresAt: ULong? = state.expiresAt() // Unix seconds, null when unknown
val expired: Boolean? = state.isExpiredAt((System.currentTimeMillis() / 1000).toULong())
```

A `null` expiry means "unknown", not "valid forever". The library does not
refresh tokens automatically. Before using the access token, compare
`tokenType` case-insensitively with `Bearer` (RFC 6749 §5.1); the library
stores the value as returned and does not normalize its case. If you call
UserInfo, compare the response's `sub` with the validated ID Token subject
and discard the response if they differ (Core §5.3.2).

The state also holds the claims of the validated ID Token, after a refresh
and after restoring saved state. Bind accounts to the issuer and subject
together, because `sub` is unique only within its issuer:

```kotlin
// null when the state has no ID Token (an authorization without openid).
// claims.exp, iat, authTime, acr, amr, azp, and additionalClaims (JSON text)
// are also available.
val claims = state.idTokenClaims()
val accountKey: Pair<String, String>? = claims?.let { it.iss to it.sub }
```

If the app calls the UserInfo endpoint, it must check that the UserInfo `sub`
equals `claims.sub`. See
[Identify the signed-in user](user-guide.md#identify-the-signed-in-user).

## 4. Secure persistence and restoration

`toJson()` serializes the complete state (tokens, absolute expiry, and OIDC
nonce); `FfiAuthenticationState.fromJson()` restores it. The library does not
store anything: encryption and storage are the host's job. The following
example encrypts the JSON with AES-GCM under a non-exportable Android Keystore
key and writes it to app-private, no-backup storage:

```kotlin
class EncryptedStateStore(private val file: File, private val keyAlias: String) {
    suspend fun save(state: FfiAuthenticationState) {
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, key())
        val ciphertext = cipher.doFinal(state.toJson().toByteArray(Charsets.UTF_8))
        val iv = cipher.iv
        val output = ByteBuffer.allocate(1 + iv.size + ciphertext.size)
            .put(iv.size.toByte()).put(iv).put(ciphertext)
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
        return FfiAuthenticationState.fromJson(String(cipher.doFinal(ciphertext), Charsets.UTF_8))
    }

    fun delete() {
        if (file.exists() && !file.delete()) throw IOException("Could not delete stored state")
    }

    private fun key(): SecretKey {
        val keyStore = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (keyStore.getKey(keyAlias, null) as SecretKey?)?.let { return it }
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        generator.init(
            KeyGenParameterSpec.Builder(keyAlias, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .build(),
        )
        return generator.generateKey()
    }
}

val store = EncryptedStateStore(File(context.noBackupFilesDir, "oidc-state.bin"), "oidc-state-key")
store.save(state)
val restored: FfiAuthenticationState? = store.load()
```

What the application still has to decide:

- Associate the stored state with its issuer, client ID, and configuration;
  the JSON does not contain them.
- Handle a decryption failure (for example, a key invalidated after a lock
  screen change, or a restored backup) by deleting the file and signing in
  again.
- Add key requirements that match your threat model, such as
  `setUserAuthenticationRequired`, and serialize concurrent writes.
- Keep tokens and state JSON out of logs.

Restoration does not contact the provider; it does not prove the tokens are
still accepted.

### Store-backed state (optional)

Instead of calling `save` and `load` yourself, implement
`NativeAuthenticationStateStore` and let a stored session (`FfiStoredSession`)
own the persistence: it saves the new state after every successful refresh and
deletes the entry on local sign-out, so a refresh that outlives sign-out
cannot write the deleted state back. The
[state store guide](state-store-guide.md) covers the contract, the error
mapping, the concurrency expectations, and the conformance check; the host
chooses the store and remains responsible for its security.

The store contract adapts the Keystore-protected storage above: one file per
key, encrypted with AES-GCM under a non-exportable Keystore key, a missing
entry as a normal `null`, and any other failure as `FfiStoreException.Other`,
so the stored value never rides in an error. The example below is the store
the consumer fixture checks:

```kotlin
class KeystoreStateStore(
    private val directory: File,
    private val keyAlias: String,
) : NativeAuthenticationStateStore {
    // The contract requires the calls of one key to take effect in the order
    // they start, so every operation runs one at a time under this mutex. It
    // is fair: suspended callers are resumed in request order, so the calls
    // take effect in the order they start. A mutex that admits its waiters in
    // no particular order would not satisfy the contract.
    private val lock = Mutex()

    // Keys are opaque and can contain characters a file name cannot, so the
    // file name is the hex encoding of the SHA-256 of the key's UTF-8 bytes:
    // safe, distinct, and bounded for keys of any length.
    private fun fileFor(key: String): File {
        val digest =
            MessageDigest.getInstance("SHA-256").digest(key.toByteArray(Charsets.UTF_8))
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
                String(cipher.doFinal(ciphertext), Charsets.UTF_8)
            } catch (error: Exception) {
                // A decryption failure must not carry the stored value.
                throw FfiStoreException.Other()
            }
        }

    override suspend fun save(key: String, serializedState: String) {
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
                val ciphertext = cipher.doFinal(serializedState.toByteArray(Charsets.UTF_8))
                val iv = cipher.iv
                val output =
                    ByteBuffer.allocate(1 + iv.size + ciphertext.size)
                        .put(iv.size.toByte())
                        .put(iv)
                        .put(ciphertext)
                val file = fileFor(key)
                // The store owns its directory: create it before the first
                // save, so a fresh installation needs no setup.
                if (!directory.isDirectory && !directory.mkdirs()) {
                    throw IOException("Could not create ${directory.path}")
                }
                // A unique temporary file per save, replaced in one step, so
                // a failed save keeps the previous entry.
                val temporary = File.createTempFile("${file.name}.", ".tmp", directory)
                try {
                    temporary.writeBytes(output.array())
                    if (!temporary.renameTo(file)) throw IOException("Could not replace stored state")
                } finally {
                    temporary.delete()
                }
            }
        } catch (error: CancellationException) {
            // Cancellation is not a store failure: the check above propagates
            // as cancellation, not as an error the caller retries.
            throw error
        } catch (error: Exception) {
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
```

The stored-session lifecycle, against the store above. The resume half is a
function because a failed store hands its session back to the caller: the
session holds the only copy of the new tokens when the store stays unusable,
and dropping it would lose them.

```kotlin
val store = KeystoreStateStore(File(context.noBackupFilesDir, "oidc-state-store"), "oidc-state-key")

// After authorization: bind the new state to the entry, then save it. create
// does not call the store; if the save fails, the session still holds the
// tokens and the save can be retried.
val session = FfiStoredSession.create(store, "account", state)
session.save()

// What the host should do with the session the resume path hands back. The
// two failure handoffs need different operations, and the session alone
// cannot tell them apart.
sealed interface StoredSessionRecovery {
    // The store failed to save the rotated tokens and the save retry also
    // failed: the session is live and holds the only copy of the new tokens.
    // Retry save() when the store is usable again (the save does not
    // refresh), then sign out, or discard the tokens and sign in again.
    class SaveRetry(val session: FfiStoredSession) : StoredSessionRecovery

    // Sign-out could not delete the entry and its retry also failed: the
    // session is signed out and the entry may still hold the stale tokens.
    // Retry signOut() when the store is usable again (the retry deletes the
    // entry), then close the session.
    class DeleteRetry(val session: FfiStoredSession) : StoredSessionRecovery
}

// On the next launch: restore the entry instead of creating a session, then
// refresh and sign out. Use only one session for one key at a time: this
// path runs after the previous session is gone. Returns what to do with the
// session when the store fails twice in a row: SaveRetry when the refresh
// rotated the tokens but neither the save nor its retry stored them (the
// session holds the only copy of the new tokens), DeleteRetry when the
// sign-out delete failed and its retry did too (the session is signed out
// and the entry may remain). The host owns the session from there until it
// retries the named operation, or discards the tokens and signs in again;
// close it when done with it. It returns null when there is no entry, and
// on the paths that finish here, where the session is signed out and
// closed. The session is closed on every exit that does not hand it back:
// the successful sign-out, a refresh failure the save retry below does not
// handle, and cancellation of the surrounding coroutine. Restoration does
// not contact the provider, and null means the user signs in again.
suspend fun resumeStoredSession(
    store: KeystoreStateStore,
    configuration: FfiServiceConfiguration,
    transport: NativeHttpTransport,
    cancellation: FfiCancellationHandle,
): StoredSessionRecovery? {
    val restored = restoreStoredSession(store, "account") ?: return null
    var handedBack = false
    try {
        // Refresh saves the rotated state after every success. A refresh that
        // fails leaves the state and the entry unchanged. To cancel the refresh,
        // signal `cancellation` and await the call: once the token response has
        // arrived the provider may have rotated the refresh token, and the
        // library still validates the response and attempts the save even after
        // the signal. The save can fail when the store is unavailable: the entry
        // then keeps the previous state, including a refresh token the provider
        // may have invalidated, and the call throws `RefreshedButNotSaved`. The
        // recovery below handles that case. Cancelling the surrounding coroutine
        // instead (a `withTimeout`, for example) abandons the call before that
        // save, and the helper returns no session to retry it on.
        try {
            restored.refresh(configuration, "client", emptyList(), transport, cancellation)
        } catch (error: FfiStoredSessionException.RefreshedButNotSaved) {
            // The refresh succeeded but the store failed to save the new state:
            // the session holds the new tokens, and the stored entry may hold a
            // refresh token the provider has invalidated. Retry the save; it does
            // not refresh again.
            try {
                restored.save()
            } catch (retryError: FfiStoredSessionException) {
                // The store is still unusable. Hand the session back instead of
                // closing it: the caller decides between retrying the save later
                // and discarding the tokens.
                handedBack = true
                return StoredSessionRecovery.SaveRetry(restored)
            }
        }

        // Local sign-out deletes the entry. It does not contact the provider: to
        // revoke the tokens or end the provider session, read them from the state
        // first.
        try {
            restored.signOut()
            return null
        } catch (error: FfiStoredSessionException) {
            // The session is signed out, but the delete failed and the stored
            // entry remains. Retry the delete: the session stays signed out, and
            // calling signOut() again finishes the sign-out.
            try {
                restored.signOut()
                return null
            } catch (retryError: FfiStoredSessionException) {
                // The store is still unusable. Hand the signed-out session back
                // instead of closing it: the entry still holds the stale tokens,
                // and the caller retries signOut() when the store is usable again
                // (the retry deletes the entry), then closes the session.
                handedBack = true
                return StoredSessionRecovery.DeleteRetry(restored)
            }
        }
    } finally {
        // Close the session on every exit that does not hand it back: without
        // it, the native session and its store callback wait for the Cleaner
        // until garbage collection frees them.
        if (!handedBack) restored.close()
    }
}
```

Tests of the store run the conformance check the library ships:

```kotlin
// Writes made-up values to two keys that start with the prefix, and deletes
// both entries at the end. Use a prefix that no real entry uses. The checks
// cannot show that a store persists its entries, protects them, or keeps
// values out of logs.
checkStateStoreConformance(store, "state-store-check-")
```

Use only one session for one key at a time, and create the next session for a
key only when its sign-out has succeeded. `newInMemoryStateStore()` is for
tests: it persists and encrypts nothing.

## 5. Refresh and re-save

Refresh is explicit. `refresh` updates the state in place only after a
successful response, keeps the old refresh token when the response omits one,
and leaves the state unchanged on failure or cancellation. Persist the state
after every success, including refresh-token rotation:

```kotlin
suspend fun refreshAndSave(state: FfiAuthenticationState) {
    state.refresh(
        configuration,
        "client",
        emptyList(), // additional token-request parameters
        UrlConnectionNativeHttpTransport(),
        FfiCancellationHandle(),
    )
    store.save(state)
}
```

An `FfiException.AuthorizationServer` with `code == "invalid_grant"` usually
means the refresh token is no longer accepted; the retry or re-authorization
policy is the host's. Serialize refresh and sign-out so a late refresh cannot
write state back after local deletion (see the
[shared guide](user-guide.md#save-restore-and-refresh)).

## 6. End-session, revocation, and local sign-out

The authorization adapter has **no logout method**. Sign-out combines three
separate actions; see the [shared logout policy](user-guide.md#logout-revocation-and-local-deletion).

### Provider end-session (RP-Initiated Logout)

`beginEndSession` builds the logout URL. The host opens it in a browser and
validates the post-logout callback with the same session. Keep the pending
session in one place that the callback activity can reach:

```kotlin
object PendingLogout {
    private var session: FfiEndSessionSession? = null

    @Synchronized
    fun begin(session: FfiEndSessionSession) {
        this.session?.close()
        this.session = session
    }

    /** Call when the user abandons logout, for example on returning without a callback. */
    @Synchronized
    fun abandon() {
        session?.close()
        session = null
    }

    /**
     * Returns true only when [callbackUri] is a valid callback for the pending
     * logout. Only a valid callback consumes the session: a launch without
     * data, or a stale or forged callback, leaves the current attempt waiting.
     */
    @Synchronized
    fun complete(callbackUri: String?): Boolean {
        val pending = session ?: return false
        if (callbackUri == null) return false
        return try {
            pending.parseRedirect(callbackUri) // InvalidResponse on a state mismatch
            session = null
            pending.close()
            true
        } catch (error: FfiException) {
            false
        }
    }
}

/** Returns false when the browser could not be opened; logout then did not start. */
fun startLogout(
    configuration: FfiServiceConfiguration,
    idToken: String?,
    launch: (Uri) -> Unit,
): Boolean {
    val endSession = beginEndSession(
        configuration, // requires withEndSessionEndpoint or a discovered endpoint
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
        PendingLogout.abandon() // no callback will arrive for this attempt
        false
    }
}

// In an activity:
val started = startLogout(configuration, idToken) { url ->
    CustomTabsIntent.Builder().build().launchUrl(this, url)
}

class LogoutCallbackActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val confirmed = PendingLogout.complete(intent?.dataString)
        // Report the result; local sign-out does not depend on it.
        finish()
    }
}
```

`CustomTabsIntent` comes from AndroidX Browser. The Maven Central POM declares
that library with runtime scope only, so add
`implementation("androidx.browser:browser:1.8.0")` to your app when you call it
directly. The GitHub Release AAR path already declares it.

The pending session lives in memory. If Android recreates the process while
the browser is open, the callback finds no session and `complete` returns
`false`: the provider logout is unconfirmed, and local sign-out must already
have happened independently. A launch without data, or a callback with a
mismatched state, is never treated as confirmation and does not cancel the
current attempt. Starting a new logout replaces (and closes) the previous
attempt, so a late callback from an older browser tab cannot complete it.

The library's callback activity serves authorization only. Register
`LogoutCallbackActivity` for the post-logout redirect, under a scheme that
differs from the authorization callback's (see section 2), and register the
same URI with the provider:

```xml
<activity
    android:name=".LogoutCallbackActivity"
    android:exported="true"
    android:noHistory="true">
    <intent-filter>
        <action android:name="android.intent.action.VIEW" />
        <category android:name="android.intent.category.DEFAULT" />
        <category android:name="android.intent.category.BROWSABLE" />
        <data android:scheme="com.example.app.logout" />
    </intent-filter>
</activity>
```

Without a post-logout redirect, opening the URL does not confirm that the
provider completed logout.

### Token revocation and local deletion

`revoke` asks the provider to invalidate one token. It is a separate network
call, not a browser action. Delete local state whether or not it succeeds,
and also when the stored state can no longer be decrypted or parsed:

```kotlin
suspend fun signOut() {
    try {
        // Unreadable state (invalidated key, corrupt file) has nothing to revoke.
        val state = runCatching { store.load() }.getOrNull()
        state?.use {
            it.tokenResponse().refreshToken?.let { token ->
                revoke(configuration, "client", token, "refresh_token", UrlConnectionNativeHttpTransport(), FfiCancellationHandle())
            }
        }
    } catch (error: FfiException) {
        // Revocation failure does not block local sign-out.
    } finally {
        store.delete() // throws if the file remains, so sign-out is not reported as complete
    }
}
```

The type hint is `"access_token"`, `"refresh_token"`, or `null`; any other
value is `InvalidInput`. Revocation requires a revocation endpoint.

## 7. Dynamic registration and additional parameters

Register a native public client when the provider exposes a registration
endpoint:

```kotlin
val registration = registerPublicClient(
    configuration, // requires withRegistrationEndpoint or a discovered endpoint
    FfiRegistrationOptions(
        redirectUris = listOf("https://login.example.com/oauth/callback", "com.example.app:/oauth/callback"),
        clientName = "Example",
        initialAccessToken = null,
    ),
    UrlConnectionNativeHttpTransport(),
    FfiCancellationHandle(),
)
val clientId = registration.clientId
```

A registration rejection is `FfiException.ClientRegistrationServer`, distinct
from `AuthorizationServer`.

Pass extra authorization-request and token-request parameters in
`FfiAuthorizationOptions`, and extra refresh parameters in `refresh`:

```kotlin
FfiAuthorizationOptions(
    clientId = "client",
    redirectUri = "com.example.app:/oauth/callback",
    scopes = listOf("openid", "profile", "email"),
    additionalParameters = listOf(FfiParameter("prompt", "select_account")),
    additionalTokenParameters = listOf(FfiParameter("resource", "https://api.example.com")),
)
```

Parameters that the library sets itself (for example `state`, `nonce`,
`client_id`, `redirect_uri`, `scope`) and duplicate names are rejected with
`FfiException.InvalidInput` before any request is sent.

## 8. Cancellation, errors, and lifecycle

### Cancellation and timeouts

`AndroidAuthorizationAdapter.authorize` can be cancelled in two ways, and
they surface differently:

- **Coroutine cancellation** (the calling scope is cancelled, or `withTimeout`
  expires): the adapter cleans up and rethrows the coroutine's
  `CancellationException`, for example `TimeoutCancellationException`. It is
  not converted to `FfiException.Cancelled`. Let it propagate, or catch only
  the timeout you started.
- **`adapter.cancel()`** from outside the coroutine: stops the active callback
  wait and core request, and `authorize` throws `FfiException.Cancelled`.

Launch authorization in a scope tied to the UI (for example
`lifecycleScope`). The library sets no timeout for waiting on the user; apply
your own.
`withTimeoutOrNull` returns `null` when its own timeout expires and still
propagates cancellation from the caller, including a caller's shorter
timeout:

```kotlin
val state: FfiAuthenticationState? = try {
    withTimeoutOrNull(5.minutes) { signIn(adapter, configuration) } // null: this timeout expired
} catch (error: FfiException.Cancelled) {
    null // adapter.cancel() was called
}

// A cancel button in the same activity uses the same adapter instance:
fun onCancelSignIn() = adapter.cancel()
```

Other cancellation rules:

- Direct UniFFI calls (`discover`, `refresh`, `revoke`, `registerPublicClient`)
  take an explicit `FfiCancellationHandle`. Call `cancel()` on it to stop the
  operation; the result is `FfiException.Cancelled`. A cancelled handle stays
  cancelled, so create a new one per operation.
- HTTP requests through `UrlConnectionNativeHttpTransport` are bounded by a
  60-second overall deadline, from dispatch through reading the complete
  response body. A response that does not complete in time fails with
  `FfiException.TransportFailure` and is not retried, and the timeout does
  not mark the shared host cancellation handle cancelled. That is the only
  library-owned timeout; waiting on the user during authorization is host-
  owned, and a custom transport keeps control of its own timeouts.
- Cancellation does not close the Custom Tab and cannot undo a request the
  provider already processed.
- Closing the Custom Tab from inside does not notify the application, so
  the callback wait continues until the host ends it. The usual ways to end
  it are a cancel button that calls `adapter.cancel()`, or a coroutine
  timeout such as `withTimeout`.

### Errors

| Type | Meaning |
| --- | --- |
| `FfiException.InvalidInput` | Invalid caller input or a missing endpoint; nothing was sent |
| `FfiException.InvalidResponse` | Malformed or invalid provider data, ID Token, or callback state |
| `FfiException.AuthorizationServer` | OAuth error from the provider (`code`, optional `description`) |
| `FfiException.ClientRegistrationServer` | Registration error from the provider |
| `FfiException.HttpStatus` | Unexpected HTTP status (`status`) |
| `FfiException.TransportFailure` | Network or transport failure |
| `FfiException.Cancelled` | Cancelled by an `FfiCancellationHandle` or `adapter.cancel()`; coroutine cancellation stays a `CancellationException` |
| `FfiException.Clock`, `Randomness`, `Internal` | Platform or internal failure |
| `AndroidAuthorizationAdapterException.CallbackActivityNotRegistered` | The selected URI does not resolve to the callback activity |
| `AndroidAuthorizationAdapterException.InvalidRedirectConfiguration` | Invalid redirect URIs, or an unverified App Link without a usable fallback |
| `AndroidAuthorizationAdapterException.BrowserUnavailable` | No browser could be opened, or the host activity is finishing |
| `AndroidAuthorizationAdapterException.AuthorizationAlreadyRunning` | Another authorization is active |

Treat provider descriptions as untrusted diagnostic text. The cross-language
categories are in the [shared error guide](user-guide.md#cancellation-timeouts-and-errors).

### Logging

The library writes no logs. `toString()` of the generated values that carry
secrets or provider text is redacted, but `FfiException.message` is not:

- `FfiTokenResponse`, `FfiEndSessionOptions`, and `FfiRegistrationOptions`:
  `toString()`, string templates, and loggers that call it show each token,
  the ID Token hint, and the initial access token as its length
  (`<redacted, N chars>`), and `additionalParameters` by name only.
  `componentN()`, `copy()`, and the properties still return the values.
- `FfiException`: `toString()`, which `Log.e` and stack traces print for a
  throwable, is the error text without the provider description, such as
  `authorization server returned error: invalid_grant`.
  `FfiException.AuthorizationServer.message` and
  `FfiException.ClientRegistrationServer.message` are generated by UniFFI as
  `code=…, description=…` with the provider text unchanged; the other cases'
  `message` carries their detail text, such as a transport message. Do not
  log `message`.

The URL returned by `endSessionUrl()` carries the ID Token hint as the
`id_token_hint` query parameter, so do not log the logout URL either. Do not
log these values, state JSON, or a custom transport's request and response
bodies. Log the exception class instead, the `status` of
`HttpStatus`, and if needed the provider's `code` as escaped,
length-limited untrusted text. See [Logging](user-guide.md#logging) for every
surface.

### Activity and process lifecycle

- The adapter holds the `Activity` it was created with. Create it for the
  current activity and do not keep it across configuration changes or
  activity recreation; a finishing or destroyed activity fails the launch
  with `BrowserUnavailable`.
- The callback wait lives in the app process. If the process dies while the
  Custom Tab is open, the pending authorization is lost; start a new one.
- Callbacks that arrive when no authorization is waiting are ignored.

### Java hosts

Expose the `suspend` call from a Kotlin wrapper, for example as a
`CompletableFuture` (`kotlinx-coroutines-core` provides `future`):

```kotlin
class AuthFacade(private val scope: CoroutineScope, activity: Activity) {
    private val adapter = AndroidAuthorizationAdapter(activity)

    fun signIn(configuration: FfiServiceConfiguration): CompletableFuture<FfiAuthenticationState> =
        scope.future { signIn(adapter, configuration) } // the section 3 helper

    fun cancel() = adapter.cancel()
}
```

The wrapper is also where main-thread hops, lifecycle handling, and timeout
policy belong; see [supported application languages](user-guide.md#supported-application-languages).

## 9. Verification, coverage, and known limits

### What the examples are checked against

The consumer fixture test
[`GuideExamplesTest`](../native/consumer-smoke/android/app/src/androidTest/kotlin/net/projectflora/nativeoidc/consumer/GuideExamplesTest.kt)
compiles this guide's examples and executes them against a packaged AAR,
using a scripted in-process transport (no network):

- Authorization request with additional parameters, callback validation, code
  exchange, token and expiry access (the core calls the adapter makes, with a
  scripted callback URI).
- Reserved and duplicate additional parameters rejected before any request.
- The `EncryptedStateStore` Keystore round trip and local deletion.
- The `KeystoreStateStore` store contract: it passes the library's
  conformance check, the stored-session lifecycle runs against it (save after
  authorization, restore, refresh re-saving the rotated state, re-save, local
  sign-out), opaque and long keys map to safe distinct bounded file names,
  overlapping operations on one key are serialized without torn values, and a
  save abandoned before admission takes effect nowhere — its delete stays
  effective after the save is released. The fixture's store is the same code
  with one test-only seam, a hook before the save enters the mutex, that
  stages that order by observation; the sketch above has no such hook.
- The resume path's two persistent failure sequences, exercised directly on
  the session: a refresh whose save fails leaves the session holding the new
  tokens (`RefreshedButNotSaved`) and the entry unchanged, and a save retry on
  the usable store stores them; a sign-out whose delete and delete retry both
  fail leaves the session signed out and the entry in place, and its retried
  sign-out deletes the entry once the store is usable again. The fixtures call
  the session API directly; the guide helper's handoff — returning the session
  to the host — is host code the fixtures do not execute.
- Refresh with rotation and re-save; a response without a refresh token keeps
  the old one.
- Refresh failure (`AuthorizationServer`, `HttpStatus`, `TransportFailure`),
  pre-cancelled refresh, and refresh cancelled while its request is in flight
  (`Cancelled`) leave the state unchanged.
- End-session URL construction and callback validation, including a state
  mismatch (`InvalidResponse`), and the `PendingLogout` handling of a missing
  URI, a missing session, a stale callback from an earlier attempt, a valid
  callback, and a browser launch failure.
- Revocation followed by local deletion, also when revocation fails or the
  stored state cannot be decrypted.
- Registration success and `ClientRegistrationServer`.
- The adapter's configuration errors raised before any browser opens:
  `CallbackActivityNotRegistered` for an unregistered custom scheme, and
  `InvalidRedirectConfiguration` for an `https` fallback (using a debug-only
  host activity in the fixture app).
- The successful adapter call, the error-classification `when`, and the Java
  `CompletableFuture` wrapper are compiled but not executed there: they need
  a registered callback activity, a browser, and a provider.

The Custom Tab flow, callback activity, adapter cancellation, and the
remaining redirect-selection errors run in the library module's emulator
tests against a local mock provider. Every UniFFI operation and error variant
is covered by the [Kotlin UniFFI coverage tests](api-coverage.md#kotlin-uniffi-operation-and-error-coverage).

Commands:

```sh
# Against the published Maven Central artifact
./native/android/gradlew -p native/consumer-smoke/android -PnativeOidcVersion=0.12.0 --refresh-dependencies connectedDebugAndroidTest

# Against a downloaded or locally built release AAR
scripts/check-android-release-consumer.sh native-oidc-android-0.12.0.aar

# Library module tests (unit, then emulator)
./native/android/gradlew -p native/android testDebugUnitTest
./native/android/gradlew -p native/android connectedDebugAndroidTest
```

Recorded results, by tested revision:

- `aae0cc4`, repository-built AAR: pull request CI
  (`Android adapters validation`) passed `GuideExamplesTest` and
  `ReleaseConsumerTest` (9 tests) on x86_64 `google_apis_playstore`
  emulators at API 28 and API 35
  ([run 45136595660](https://github.com/ProjectFlora/NativeOIDC/actions/runs/45136595660/job/137564286601)).
- `aae0cc4`, published GitHub Release AAR: the same 9 tests passed locally
  against `native-oidc-android-0.8.0.aar` (checksum verified) on an
  arm64-v8a API 28 emulator, run with `adb shell am instrument`.
- Later revisions add tests: the pending-logout, launch-failure, and in-flight
  refresh cancellation cases. Their results are the pull request checks for
  each head commit and the local runs listed in
  [PR #220](https://github.com/ProjectFlora/NativeOIDC/pull/220).
- Maven Central artifact (`-PnativeOidcVersion=0.8.0`): not run.
- v0.12.0: the results above are for v0.8.0 and the listed revisions. The
  published v0.9.0 results (release consumer validation, including the
  Maven Central artifact) are recorded in the release tracking issue
  [#241](https://github.com/ProjectFlora/NativeOIDC/issues/241), the
  v0.10.0 results in
  [#273](https://github.com/ProjectFlora/NativeOIDC/issues/273), the
  v0.11.0 results in
  [#380](https://github.com/ProjectFlora/NativeOIDC/issues/380), and the
  v0.12.0 results will be recorded in
  [#389](https://github.com/ProjectFlora/NativeOIDC/issues/389).

### Coverage by operation

| Operation group | Kotlin status |
| --- | --- |
| Discovery, explicit and optional endpoints | Available (`FfiServiceConfiguration`) |
| Browser authorization and callback | Available (`AndroidAuthorizationAdapter`; App Links on API 31+); manifest setup and `assetlinks.json` are host work |
| Callback validation and code exchange | Available (inside the adapter; also `beginAuthorization` for custom browsers) |
| Tokens, expiry, serialize and restore | Available (`FfiAuthenticationState`) |
| Secure persistence | Host (example above) |
| Refresh with additional parameters | Available (`refresh`); re-save is host work |
| End-session URL and callback validation | Available (`beginEndSession`, `FfiEndSessionSession`) |
| Logout browser and callback lifecycle | Host; the adapter has no logout method |
| Token revocation | Available (`revoke`) |
| Public-client registration | Available (`registerPublicClient`) |
| Additional request parameters | Available (`FfiAuthorizationOptions`, `refresh`) |
| Cancellation | Available (coroutines and `cancel()` for the adapter; `FfiCancellationHandle` for direct calls) |
| Token-based state construction | Not exposed; only `fromJson` and the exchange result |
| Local sign-out | Host |

### Known limits

- App Links work only on API 31 and later; on API 28–30 the adapter uses the
  custom-scheme redirect (section 2).
- Live identity-provider interoperability and physical-device execution are
  not verified; see [interoperability status](live-idp-interoperability.md)
  and the [support matrix](support-matrix.md). Execution on physical arm64
  devices is unverified; arm64 coverage is limited to the emulator run above.
- The fixture's scripted transport checks the library's behavior, not a
  provider's.
- The storage example is a starting point, not a complete storage layer; the
  items listed in section 4 remain the application's responsibility.
