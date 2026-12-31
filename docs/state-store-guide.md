# State store guide

How to use and how to implement the optional authentication-state store.

The library ships no persistent storage. A host either persists the state JSON
itself (the manual persistence code in the language guides) or supplies a
store: an implementation of the store contract that the library calls through
a stored session (`StoredSession` in Rust, `FfiStoredSession` in Swift and
Kotlin, `StoredSession` in the Windows .NET wrapper, and the
`native_oidc_windows_stored_session_*` functions in the Windows C ABI). The
session decides when the store is called: it saves the new state after every
successful refresh and deletes the entry on local sign-out, so a refresh that
finishes late cannot write the deleted state back.

**The host chooses the store and remains responsible for its security.** The
value contains tokens; see
[Security requirements](#security-requirements). This guide covers the
contract, the error mapping, the concurrency expectations, and the
conformance check that tests an implementation. The language guides show each
store in its language:
[Swift](swift-guide.md#store-backed-state-optional),
[Kotlin](kotlin-guide.md#store-backed-state-optional),
[Windows .NET](windows-dotnet-guide.md#store-backed-state-optional), and
[Windows C++](windows-cpp-guide.md#store-backed-state-optional). The Windows
ABI reference is the
[store reference](windows-api.md#host-supplied-state-store).

## When to use a store

Use a store when the host wants the library to own the persistence
decisions around the state:

- The state must be saved after every successful refresh, including
  refresh-token rotation, and deleted on local sign-out, with the ordering
  guarantees of [Ordering](#ordering).
- The host already has, or wants, a protected storage layer and only needs the
  library to call it.

Manual persistence (the language guides' persistence sections) remains a valid
choice: it gives the host full control and needs no store implementation. The
two options do not mix for one entry: once a key has a stored session, use
the session for that key.

## The contract

The store interface is the same on every platform; only the names differ:

| Platform | Store interface | Session | Conformance check | Test store |
| --- | --- | --- | --- | --- |
| Rust | `AuthenticationStateStore` | `StoredSession` | `check_state_store_conformance` | `InMemoryStateStore` |
| Swift, Kotlin | `NativeAuthenticationStateStore` | `FfiStoredSession`, `restore_stored_session` / `restoreStoredSession` | `check_state_store_conformance` / `checkStateStoreConformance` | `new_in_memory_state_store` / `newInMemoryStateStore` |
| Windows .NET | `IAuthenticationStateStore` | `StoredSession` | `NativeOidcWindows.CheckStateStoreConformanceAsync` | none (no in-memory store) |
| Windows C ABI | `NativeOidcWindowsStateStore` callbacks | `native_oidc_windows_stored_session_*` | `native_oidc_windows_check_state_store_conformance` | none (no in-memory store) |

### The operations

| Operation | Contract |
| --- | --- |
| Load | Returns the value saved for the key, or no value when there is no entry. A missing entry is a normal result, not an error |
| Save | Saves the value for the key, replacing any existing entry. When this fails, the existing entry must stay unchanged |
| Delete | Deletes the entry for the key. Succeeds when there is no entry |

### Keys and values

The key is an opaque string chosen by the host; the library never interprets
it. Two keys are different entries even when their text looks related, and
only one session may be used for one key at a time. An empty key is invalid.
On Windows, text crosses the ABI as NUL-terminated UTF-8: a key, key prefix,
state, or session request that contains a NUL character or an unpaired
surrogate is rejected (the .NET wrapper throws `ArgumentException`), because it
would arrive changed and two keys could become the same one.

The value is the serialized authentication state: the JSON that Serde
produces in Rust and that `to_json` produces and `from_json` reads in the
bindings. A store must return the value unchanged and must not
interpret it: it holds the access, refresh, and ID Tokens, the absolute
expiry, and the OIDC nonce.

### Ordering

For one key, calls must take effect in the order they start, even when the
caller abandons a call by dropping its future or cancelling its task.
Otherwise, a save that was abandoned could write the state back after a later
delete: the entry would come back after sign-out. A store whose backend can
reorder or defer writes (a queue, a batched writer, an asynchronous API) is
responsible for the ordering, not the library.

The stored session runs its own operations one at a time, so the calls it
makes for one session never overlap. A store shared between sessions, keys, or
processes is not coordinated by the library: it must tolerate concurrent calls
for different keys, and the host must not share one key between sessions or
processes.

## Error mapping

A store reports a failure with one of four error kinds. The kinds carry no
message, so a store cannot pass a stored value into an error text or a log: a
store that needs more detail for diagnostics must record it on its own,
without the value.

| Kind | Meaning | Rust | Swift | Kotlin | Windows .NET | Windows C ABI |
| --- | --- | --- | --- | --- | --- | --- |
| Unavailable | The storage cannot be used now, for example because the device is locked. A later attempt may succeed | `StoreError::Unavailable` | `FfiStoreError.Unavailable` | `FfiStoreException.Unavailable` | `StateStoreError.Unavailable` | `NATIVE_OIDC_WINDOWS_STORE_STATUS_UNAVAILABLE` |
| AccessDenied | The storage refused access, for example because of missing permission | `StoreError::AccessDenied` | `FfiStoreError.AccessDenied` | `FfiStoreException.AccessDenied` | `StateStoreError.AccessDenied` | `NATIVE_OIDC_WINDOWS_STORE_STATUS_ACCESS_DENIED` |
| ValueTooLarge | The value exceeds the size that the storage accepts | `StoreError::ValueTooLarge` | `FfiStoreError.ValueTooLarge` | `FfiStoreException.ValueTooLarge` | `StateStoreError.ValueTooLarge` | `NATIVE_OIDC_WINDOWS_STORE_STATUS_VALUE_TOO_LARGE` |
| Other | Any other failure | `StoreError::Other` | `FfiStoreError.Other` | `FfiStoreException.Other` | `StateStoreError.Other` | `NATIVE_OIDC_WINDOWS_STORE_STATUS_OTHER` |

How each platform reports the kind:

- **Rust**: `StoreError` from the trait methods; the session wraps it as
  `StoredSessionError::Store`.
- **Swift**: throw `FfiStoreError`; the session wraps it as
  `FfiStoredSessionError.Store`.
- **Kotlin**: throw `FfiStoreException` with the variant (for example
  `FfiStoreException.Other()`). Any other error or exception a store throws
  becomes `Other`, without its message. The session wraps it as
  `FfiStoredSessionException.Store`.
- **Windows .NET**: throw `StateStoreException` with a `StateStoreError`. Any
  other exception counts as `Other` and does not cross the native boundary;
  the session does not pass it on, because its message can contain the value.
  The session throws `StoredSessionException`, whose `Failure` is `Store` for
  a store failure, with `StoreError` holding the kind.
- **Windows C ABI**: a callback returns a `NativeOidcWindowsStoreStatus`; any
  other value counts as `OTHER`. The stored-session functions return
  `NATIVE_OIDC_WINDOWS_STORED_SESSION_STATUS_STORE_FAILED`, and
  `native_oidc_windows_result_store_status` reads the store's kind from the
  result. Never let a C++ exception leave a callback; it ends the process.

The session operations report more than the store's error. The session's own
failures map the same way on every platform:

| Failure | Meaning | What the host should do |
| --- | --- | --- |
| `Auth` | An input was invalid, or the refresh failed. The state is unchanged | The retry or re-authorization policy is the host's, including `invalid_grant` handling. Error text leaves out what a provider or transport chose: a non-standard code prints as `unrecognized_error`, and a transport's diagnostic message is omitted |
| `Store` | The store failed to load, save, or delete | Read the store error kind; the entry is unchanged by a failed save. For a failed sign-out delete, see [When sign-out cannot delete the entry](#when-sign-out-cannot-delete-the-entry) |
| `RefreshedButNotSaved` | The refresh succeeded, but saving the new state failed | See [When a refresh succeeds but saving fails](#when-a-refresh-succeeds-but-saving-fails) |
| `InvalidStoredState` | The stored value is not serialized authentication state. The entry is left in the store | Decide whether to delete the entry and sign in again |
| `SignedOut` | The session was signed out before or during the operation | Stop using the session; create a new one for the key only when the sign-out succeeded |

## Concurrency expectations

Per platform, what the store implementation must handle:

- **Rust**: the trait is `Send + Sync`; implementations must be safe to share
  and to call concurrently for different keys.
- **Swift, Kotlin**: the bridge calls the store from the session's operation.
  When the caller abandons a call, the platform cancels the store's task: an
  abandoned save must take effect nowhere, so check cancellation before the
  first mutation of the entry (the Swift example store checks it inside its
  serialization gate, not outside).
- **Windows .NET**: the methods run on a worker thread that waits for the
  returned task. The store must not wait for an operation of the session that
  called it, which would deadlock.
- **Windows C ABI**: a callback runs on the thread that called the
  stored-session function, before that function returns. The calls of one
  session never overlap; sessions that share a context can call it at the same
  time. The key and the state are UTF-8 strings that belong to the library and
  are valid only during the callback. The `context` and the callbacks must
  stay valid until `native_oidc_windows_stored_session_free` returns. A
  callback must not call a blocking function of the library (it returns an
  error), must not free the session, and must not wait for another thread that
  uses the same session.

Abandoning a store call is survivable — the ordering rule above and the
cancellation checks keep it from taking effect — but do not abandon the
session's refresh the same way: signal the operation's cancellation handle —
`CancellationHandle` in Rust, `FfiCancellationHandle` in Swift and Kotlin,
`NativeOidcWindowsCancellationHandle` in the Windows C ABI — and let the call
finish. The handle applies until the token response is received; the provider
may have rotated the refresh token by then, so the library still validates the
response and saves the new state after the signal, and the call returns with
the entry saved or with `RefreshedButNotSaved`. Cancelling the surrounding
Kotlin coroutine, or dropping the call's future, instead unwinds the helper as
soon as the caller stops waiting: when that happens after the rotation and
before the save, no session is handed back for a save retry, and the next
launch restores the pre-rotation token, which the provider may have
invalidated. Cancelling the surrounding Swift task does not do this: the
shipped binding awaits the Rust refresh without observing task cancellation,
so the helper runs to completion — the save included — and can still reach its
local sign-out. Signal the cancellation handle on Swift instead.

A store that admits the operations of one key one at a time **in the order
they start** satisfies the ordering rule for one key: a first-in-first-out
queue or gate, like the Swift example store's gate; a single-worker queue; or
a fair mutex that resumes its waiters in request order, like the Kotlin
example store's `Mutex`. A mutex that admits its waiters in no particular
order does not satisfy the rule: `NSLock`, for example, can admit a load that
started later ahead of a delete that started earlier, so the delete takes
effect after the load it should have preceded. Make sure the serialization
cannot deadlock: never wait inside a critical section for the session that
holds it.

## Security requirements

The stored value contains the access, refresh, and ID Tokens. The host remains
responsible for the security of the store it chooses; the library cannot
protect a store it does not control.

- **Use OS-backed protection.** Protect the value with the platform's
  protected storage: the Keychain on iOS/iPadOS and macOS, the Android Keystore
  (with app-private files) on Android, DPAPI or Credential Manager on Windows.
  The example stores in the language guides and the consumer fixtures follow
  this rule.
- **Never fall back to plaintext silently.** When protected storage fails,
  report the error (`Unavailable`, `AccessDenied`, or `Other`); do not write
  the value unencrypted "to keep working". A host that must keep going without
  protected storage is making a product decision, not a storage one.
- **Never log a value or a key.** The error kinds carry no message for this
  reason. Keep tokens, the nonce, and the state JSON out of logs and error
  reports, as the [shared logging rule](user-guide.md#logging) requires.
- **Consider device backup.** A backup or a device-to-device transfer copies
  the entry to another device or cloud storage, where the tokens may be
  decrypted by a different user or process. Exclude the state from backups and
  transfers where the platform allows it (Android: app-private, no-backup
  files; Apple: the Keychain accessibility class), and treat a restored state
  as untrusted: restoration does not prove the tokens are still accepted, and
  a restored backup can hold tokens the provider has invalidated.
- **Respect value size limits.** The state JSON grows with the ID Token and
  its claims. Some stores cap the value (Windows Credential Manager's blob
  limit is 2560 bytes; the conformance check uses a 16 KiB value as the
  "large value"). A store that cannot save a value must reject it with
  `ValueTooLarge` and leave the existing entry unchanged; never truncate it.
- **Keep decrypted copies short-lived.** Clear byte buffers when the platform
  allows it, and remember that managed strings cannot be cleared: the .NET
  wrapper and the UniFFI bindings take and return strings.

## Testing a store: the conformance check

Every platform ships a conformance check for the tests of store authors. It
checks the implementation against the contract above, with made-up values:
deleting a missing entry succeeds; a missing entry loads as no value; a saved
value loads unchanged; saving again replaces the whole value; entries with
different keys are independent; a large value is saved, or rejected as too
large without changing the entry; deleting removes only the entry for the key;
and a delete takes effect after a save that the caller abandoned.

The check writes to two keys that start with `key_prefix` and deletes both
entries at the end, also after a failed check. Use a prefix that no real entry
uses.

| Platform | Call | Failure |
| --- | --- | --- |
| Rust | `check_state_store_conformance(&store, "prefix").await` | `StoreConformanceError` names the failed check |
| Swift | `try await checkStateStoreConformance(store:keyPrefix:)` | throws `FfiStoreConformanceError` |
| Kotlin | `checkStateStoreConformance(store, "prefix")` (suspend) | throws `FfiStoreConformanceException` |
| Windows .NET | `await NativeOidcWindows.CheckStateStoreConformanceAsync(store, "prefix")` | throws `InvalidOperationException` with the failed check |
| Windows C ABI | `native_oidc_windows_check_state_store_conformance(&store, "prefix")` | the error value names the failed check |

Run it as a test of the store, in the store's own test suite, against the real
backend (a Keychain, the Keystore, DPAPI files), not only against a mock. The
Rust and UniFFI platforms also ship an in-memory store (`InMemoryStateStore`)
for tests: it does not persist or encrypt anything, so it is not a security
example.

### What the check does not prove

- **Persistence**: load an entry from a new store instance to test that the
  store persists its entries.
- **Protection and logging**: review the implementation; the checks cannot
  show that a store protects its entries or keeps values out of logs.
- **The abandoned-save ordering**: the check reads once, directly after the
  delete, so it cannot detect a write that lands later. Test that order
  separately, with a test of the backend that controls when the pending write
  completes (the example stores' test suites show the pattern).

## When a refresh succeeds but saving fails

The session saves the new state after every successful refresh. When only the
save fails, the result is `RefreshedButNotSaved` (Rust:
`StoredSessionError::RefreshedButNotSaved`; Swift:
`FfiStoredSessionError.RefreshedButNotSaved`; Kotlin:
`FfiStoredSessionException.RefreshedButNotSaved`; .NET:
`StoredSessionException` with `Failure == StoredSessionFailure.RefreshedButNotSaved`;
C ABI: `NATIVE_OIDC_WINDOWS_STORED_SESSION_STATUS_REFRESHED_BUT_NOT_SAVED`).

The state of the world at that point:

- The session holds the new state, and it can be used: the access token is
  valid, and the provider may have rotated the refresh token — a response
  without a refresh token keeps the previous one.
- The store still holds the previous state, whose refresh token the provider
  may have invalidated.
- `has_unsaved_changes` / `HasUnsavedChanges` is true: the store does not have
  the state the session holds.

What to do:

1. Retry the save: `session.save()` (Rust/UniFFI), `session.SaveAsync()`
   (.NET), or `native_oidc_windows_stored_session_save` (C ABI). The save does
   not refresh again, so it writes the tokens the session already holds.
2. If the store stays unusable, the session keeps working from memory until
   the access token expires. The next refresh may rotate the refresh token
   again, and the stored copy drifts further behind.
3. Decide the policy for a store that cannot be repaired: keep the session in
   memory for the current run, or sign out (which deletes the stale entry when
   the store is usable again). If the entry survives and restores after a
   restart, its refresh fails with `invalid_grant` only when the provider has
   invalidated the pre-rotation token; otherwise the refresh can succeed and
   the user is signed back in without reauthentication.

Do not "fix" the mismatch by writing the old state back or by re-running the
refresh: the session holds the current state, and the stored entry is already
behind it.

## When sign-out cannot delete the entry

Local sign-out drops the tokens and cancels a running refresh first, then
deletes the entry. When the delete fails (the error is `Store`), the session
is already signed out: it can no longer read or save the state, and calling
`sign_out` again retries the delete, which finishes the sign-out when the
store is usable again. The entry may still exist, and it holds the state from
before the sign-out.

What to do:

1. Do not treat the failed delete as a completed sign-out: until the entry is
   gone, its tokens are still in the store.
2. Keep the signed-out session in host-owned state and retry the sign-out
   when the store is usable again: the retry deletes the entry through the
   session. The language guides' store flows hand the signed-out session back
   with an explicit delete-retry outcome for this case.
3. If the store cannot be repaired, decide the policy for the stale entry.
   Sign-out is local and never revokes the tokens, so a leftover entry does
   not enforce reauthentication: after a restart it restores, and if the
   provider still accepts its refresh token the refresh succeeds and the
   user is signed back in. Only an entry whose refresh token the provider
   has invalidated, or that has expired, fails with `invalid_grant`. When
   the state must not come back, delete the entry directly through the
   store (the host owns the store) and sign in again.

## Moving an existing host to a store

A host that already persists the state JSON itself can move to a store
without a migration step: the store saves the same JSON that manual
persistence saves, and `restore` accepts the JSON a host saved without a
store.

1. Choose a key per account, for example the account identifier the host
   already uses. The state JSON does not record its issuer or client
   configuration; the host still associates the key with them.
2. Create the store on top of the existing protected storage (the language
   guides' persistence code is the starting point), or point the store at the
   existing entries.
3. On the next launch, restore through the session:
   `StoredSession::restore(store, key)` (Rust), `restoreStoredSession`
   (Swift/Kotlin), `StoredSession.RestoreAsync` (.NET), or
   `native_oidc_windows_stored_session_restore` (C ABI). It returns no session
   when there is no entry, and it does not contact the provider.
4. After an authorization, bind the new state with `create` and call `save`.
5. Replace the manual save/load calls with the session: refresh saves the
   rotated state after every success, and sign-out deletes the entry.

Keep the association between the key and the issuer/client configuration in
the host, as with manual persistence. `InvalidStoredState` on restore means
the entry holds something else: decide whether to delete it and sign in again.

## Example stores

The repository ships example stores (they are not part of the published
packages, and they are not endorsements; see below):

- Swift: `GuideKeychainStateStore` in
  [`native/consumer-smoke/apple/GuideExamplesCommon.swift`](../native/consumer-smoke/apple/GuideExamplesCommon.swift)
  (update-first Keychain writes, cancellation check, serialization gate), and
  `KeychainStateStore` in
  [`SwiftTests/NativeOIDCTests/StateStoreTests.swift`](../SwiftTests/NativeOIDCTests/StateStoreTests.swift).
- Kotlin: `KeystoreStateStore` in
  [`native/consumer-smoke/android/app/src/androidTest/kotlin/net/projectflora/nativeoidc/consumer/GuideExamplesTest.kt`](../native/consumer-smoke/android/app/src/androidTest/kotlin/net/projectflora/nativeoidc/consumer/GuideExamplesTest.kt)
  (AES-GCM under a non-exportable Keystore key, one file per key, cancellation
  check).
- Windows .NET: `DpapiStateStore` in
  [`native/consumer-smoke/windows/nuget/DpapiStateStore.cs`](../native/consumer-smoke/windows/nuget/DpapiStateStore.cs)
  (DPAPI current-user protection, one file per key).
- Windows C++: the callback store in
  [`native/consumer-smoke/windows/cpp/main.cpp`](../native/consumer-smoke/windows/cpp/main.cpp)
  (test-only: it keeps the entries in memory).

The Swift and Kotlin examples and the Windows consumers run the conformance
check and the stored-session lifecycle against these stores in CI.

## Third-party stores

NativeOIDC does not review, test for security, or endorse third-party store
implementations, including community packages and the stores named above. The
conformance check tests the contract, not the security of a store. The host
that chooses a store remains responsible for its security
([Security requirements](#security-requirements)).